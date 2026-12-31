use crate::*;
use windows::Win32::Security::{TOKEN_DUPLICATE, TOKEN_QUERY};
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock, SetEnvironmentVariableW};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

// ---------- environment variables changed while Grids runs ----------
// A program installed (Git, Node, Python) or PATH edited while Grids is open: Windows says so with WM_SETTINGCHANGE
// "Environment", and Explorer reads its environment again, so what it starts knows the new PATH. The same here: what
// differs from the last look is put into this process, which every terminal and program Grids starts inherits.
// A value given to Grids itself (set in the terminal it was started from) is left as it is; PATH takes the folders.

type Vars = Vec<(String, String)>;

// what Windows gave new programs at the last look; None until the first one, which changes nothing
static BASE: Mutex<Option<Vars>> = Mutex::new(None);

/// Look at the environment Windows gives new programs, on a worker: once the window is up (the start of the
/// comparison), then TIMER_ENV after each change. Not readable: the environment and the last look stay as they were.
pub(crate) fn env_sync() {
    _ = std::thread::Builder::new().name("grids-env".into()).spawn(|| {
        let Ok(mut base) = BASE.lock() else { return };
        let Some(new) = windows_env() else { return };
        if let Some(was) = &*base {
            let now: Vars = std::env::vars_os().map(|(k, v)| (k.to_string_lossy().into(), v.to_string_lossy().into())).collect();
            for (name, value) in env_changes(was, &new, &now) {
                let value = value.map(HSTRING::from);
                let value = value.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
                // not std's set_var, which panics on what Windows refuses (a PATH too long): that one stays as it was
                unsafe { _ = SetEnvironmentVariableW(&HSTRING::from(name), value) };
            }
        }
        *base = Some(new);
    });
}

// The environment a program started now would get from Windows (nothing of this process's own).
fn windows_env() -> Option<Vars> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &mut token).ok()?;
        let mut block = std::ptr::null_mut();
        let made = CreateEnvironmentBlock(&mut block, Some(token), false);
        _ = CloseHandle(token);
        made.ok()?;
        let (p, mut n) = (block as *const u16, 0);
        // strings one after another, each with its NUL, then one more NUL
        while *p.add(n) != 0 {
            while *p.add(n) != 0 {
                n += 1;
            }
            n += 1;
        }
        let vars = parse_block(std::slice::from_raw_parts(p, n));
        _ = DestroyEnvironmentBlock(block);
        Some(vars).filter(|v| !v.is_empty())
    }
}

// "name=value" strings; the hidden "=C:=C:\dir" ones (no name before the first =) are left out.
fn parse_block(block: &[u16]) -> Vars {
    let var = |s: &[u16]| {
        let s = String::from_utf16_lossy(s);
        s.split_once('=').filter(|(name, _)| !name.is_empty()).map(|(name, value)| (name.to_string(), value.to_string()))
    };
    block.split(|&c| c == 0).filter_map(var).collect()
}

fn env_get<'a>(vars: &'a Vars, name: &str) -> Option<&'a str> {
    vars.iter().find(|(n, _)| same_name(n, name)).map(|(_, v)| v.as_str())
}

// What to set (Some) or remove (None) in this process, whose variables are `now`, as Windows' went from `was` to
// `new`. A variable in neither (Grids' own for its updates) is never named here.
fn env_changes(was: &Vars, new: &Vars, now: &Vars) -> Vec<(String, Option<String>)> {
    let gone = was.iter().filter(|(name, _)| env_get(new, name).is_none());
    let change = |(name, _): &(String, String)| {
        let (old, to, mine) = (env_get(was, name), env_get(new, name), env_get(now, name));
        let to = if mine == old {
            to.map(str::to_string)
        } else if same_name(name, "PATH") {
            Some(merge_path(old.unwrap_or(""), to.unwrap_or(""), mine.unwrap_or("")))
        } else {
            return None; // given to Grids itself
        };
        (to.as_deref() != mine).then(|| (name.clone(), to))
    };
    new.iter().chain(gone).filter_map(change).collect()
}

// `mine` in its order and spelling, less the folders that left Windows' PATH, then those of `new` it hasn't got.
fn merge_path(was: &str, new: &str, mine: &str) -> String {
    let key = |d: &str| d.replace('"', "").trim().trim_end_matches('\\').to_lowercase();
    let keys = |p: &str| path_folders(p).map(key).collect::<Vec<_>>();
    let (old, kept) = (keys(was), keys(new));
    let mut out: Vec<&str> = path_folders(mine).filter(|d| !old.contains(&key(d)) || kept.contains(&key(d))).collect();
    for d in path_folders(new) {
        if !out.iter().any(|o| key(o) == key(d)) {
            out.push(d);
        }
    }
    out.join(";")
}

// a ; inside quotes is part of the folder's name
fn path_folders(path: &str) -> impl Iterator<Item = &str> + '_ {
    let mut quoted = false;
    let cut = move |c: char| {
        quoted ^= c == '"';
        c == ';' && !quoted
    };
    path.split(cut).filter(|d| !d.trim().is_empty())
}

// Nothing here changes the test process's own environment: other tests read it at the same time.
#[cfg(test)]
mod tests {
    use super::*;

    fn vars(list: &[(&str, &str)]) -> Vars {
        list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }

    fn set(name: &str, value: &str) -> (String, Option<String>) {
        (name.to_string(), Some(value.to_string()))
    }

    #[test]
    fn env_block_parsed() {
        let block: Vec<u16> = "=C:=C:\\work\0A=1\0Opts=x=y;z=\0Empty=\0junk\0".encode_utf16().collect();
        assert_eq!(parse_block(&block), vars(&[("A", "1"), ("Opts", "x=y;z="), ("Empty", "")]));
        assert_eq!(parse_block(&[]), vars(&[]));
        assert_eq!(parse_block(&[0, 0]), vars(&[]));
    }

    #[test]
    fn env_added_changed_removed() {
        let was = vars(&[("Path", r"C:\a"), ("JAVA_HOME", r"C:\j8"), ("OLD", "1"), ("SAME", "s")]);
        let new = vars(&[("PATH", r"C:\new;C:\a"), ("Java_Home", r"C:\j21"), ("SAME", "s"), ("NODE", "n")]);
        // Grids' own, in neither list, is left alone
        let own = ("GRIDS_UPDATE_ROLLED_BACK".to_string(), "0.7.9".to_string());
        let mut now = was.clone();
        now.push(own.clone());
        let want = vec![set("PATH", r"C:\new;C:\a"), set("Java_Home", r"C:\j21"), set("NODE", "n"), ("OLD".to_string(), None)];
        assert_eq!(env_changes(&was, &new, &now), want);
        // put in, the same look again changes nothing
        let mut done = new.clone();
        done.push(own);
        assert_eq!(env_changes(&new, &new, &done), vec![]);
    }

    #[test]
    fn env_own_values_kept() {
        let was = vars(&[("A", "1"), ("B", "1"), ("C", "1")]);
        let new = vars(&[("A", "2"), ("C", "2"), ("D", "2")]);
        // A and B set by hand, C taken out by hand, D already there with another value
        let now = vars(&[("A", "mine"), ("b", "mine"), ("D", "mine")]);
        assert_eq!(env_changes(&was, &new, &now), vec![]);
    }

    #[test]
    fn env_path_merged() {
        let (was, new) = (r"C:\Win;C:\Old\;C:\Git", r#"C:\Win;C:\git\;"C:\Node;js";C:\Py;c:\py\"#);
        let mine = r#"D:\venv;c:\win\;"C:\old";C:\Git;"#;
        let want = r#"D:\venv;c:\win\;C:\Git;"C:\Node;js";C:\Py"#;
        assert_eq!(merge_path(was, new, mine), want);
        assert_eq!(merge_path(new, new, want), want);
        // the same through env_changes, twice
        let at = |p: &str| vars(&[("Path", p)]);
        assert_eq!(env_changes(&at(was), &at(new), &at(mine)), vec![set("Path", want)]);
        assert_eq!(env_changes(&at(new), &at(new), &at(want)), vec![]);
        // started with an environment already out of date: a folder Windows had all along is added too
        assert_eq!(merge_path(r"C:\Win;C:\Git", r"C:\Win;C:\Git", r"C:\Win"), r"C:\Win;C:\Git");
    }

    #[test]
    fn env_read_from_windows() {
        let env = windows_env().expect("CreateEnvironmentBlock");
        for name in ["SystemRoot", "PATH"] {
            assert!(env_get(&env, name).is_some_and(|v| !v.is_empty()), "{name}");
        }
    }
}
