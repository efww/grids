use crate::*;
use windows::Win32::Storage::FileSystem::CopyFileW;

// ---------- ⇄ menu |: open the selected items when Windows starts ----------
// (the macOS Dock's Options > Open at Login: one tick, on or off) A shortcut to each item in the user's own Startup
// folder, which is the only record. An item counts as there only when a shortcut's target and arguments are both the
// same: one an app put there for itself with other arguments is never touched. Shortcuts are read as saved, never
// resolved, so opening the menu doesn't wait on a drive or a NAS an original is on.

pub(crate) const ID_LOGIN: usize = 1210; // ⇄ menu (1209 is the view menu's ID_COLS)
pub(crate) const LOGIN_MAX: usize = 10;
// Task Manager's Startup apps on/off switch for the shortcuts in that folder, by file name (autostart.rs has Run's)
const APPROVED_FOLDER: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder";

/// Why the selection can't be opened at sign-in although it is small enough.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum NoLogin {
    Fine,
    Startup, // in the Startup folder already
    Grids,   // this grids.exe: the View menu has its own setting
}

// A shortcut in the Startup folder.
struct Entry {
    file: PathBuf,
    name: String,
    to: (String, String), // target, arguments
    off: bool,            // "Disabled" in Task Manager
}

// What makes a shortcut there a picked item's.
enum Want {
    To(String, String),    // the same target and arguments
    Same(String, Vec<u8>), // a shortcut to no file (a Store app, Control Panel): the copy of it, by name and bytes
}

impl Want {
    fn is(&self, e: &Entry) -> bool {
        match self {
            Want::To(to, args) => !to.is_empty() && same_dir(to, &e.to.0) && *args == e.to.1,
            Want::Same(stem, bytes) => e.to.0.is_empty() && is_numbered(stem, &e.name) && std::fs::read(&e.file).is_ok_and(|b| b == *bytes),
        }
    }
}

// in order: one of several that is on makes the item on
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Reg {
    Missing,
    Off, // there, but switched off in Task Manager
    On,
}

fn state(w: &Want, es: &[Entry]) -> Reg {
    es.iter().filter(|e| w.is(e)).map(|e| if e.off { Reg::Off } else { Reg::On }).max().unwrap_or(Reg::Missing)
}

// The shortcut's name without ".lnk": the item's whole name; a drive root's is its letter.
fn link_stem(path: &str) -> String {
    let name = base_of(path);
    let name = if is_lnk(path) { &name[..name.len() - 4] } else { name };
    name.replace(':', "")
}

fn numbered(stem: &str, n: usize) -> String {
    if n < 2 { format!("{stem}.lnk") } else { format!("{stem} ({n}).lnk") }
}

fn free_name(stem: &str, taken: impl Fn(&str) -> bool) -> String {
    (1..).map(|n| numbered(stem, n)).find(|n| !taken(n)).unwrap()
}

// `name` is one free_name gives for `stem`.
fn is_numbered(stem: &str, name: &str) -> bool {
    let (name, stem) = (name.to_lowercase(), stem.to_lowercase());
    let n = name.strip_prefix(&format!("{stem} (")).and_then(|r| r.strip_suffix(").lnk")).and_then(|n| n.parse().ok()).unwrap_or(1);
    name == numbered(&stem, n)
}

fn why_not(paths: &[String], dir: &str, exe: &str) -> NoLogin {
    if paths.iter().any(|p| Path::new(p).parent().is_some_and(|d| same_dir(&d.to_string_lossy(), dir))) {
        NoLogin::Startup
    } else if paths.iter().any(|p| same_dir(p, exe)) {
        NoLogin::Grids
    } else {
        NoLogin::Fine
    }
}

// The path as Windows has it registered: the folder itself isn't looked at.
unsafe fn startup_dir() -> Option<String> {
    go_path(GoTarget::Known(&FOLDERID_Startup))
}

pub(crate) unsafe fn no_login(picked: &std::result::Result<Vec<String>, Pick>) -> NoLogin {
    match picked {
        Ok(p) if p.len() <= LOGIN_MAX => why_not(p, &startup_dir().unwrap_or_default(), &this_exe().unwrap_or_default()),
        _ => NoLogin::Fine, // greyed for that already
    }
}

unsafe fn login_ok(picked: &std::result::Result<Vec<String>, Pick>) -> bool {
    picked.as_ref().is_ok_and(|p| p.len() <= LOGIN_MAX) && no_login(picked) == NoLogin::Fine
}

// None: a shortcut that can't be read.
unsafe fn want(path: &str) -> Option<Want> {
    if !is_lnk(path) {
        return Some(Want::To(path.into(), String::new()));
    }
    let (to, args) = link_read(Path::new(path))?;
    Some(if to.is_empty() { Want::Same(link_stem(path), std::fs::read(path).ok()?) } else { Want::To(to, args) })
}

unsafe fn entries(dir: &Path, key: &str) -> Vec<Entry> {
    let one = |f: std::fs::DirEntry| {
        let name = f.file_name().into_string().ok().filter(|n| is_lnk(n))?;
        let off = approved_value(key, &name).is_some_and(|d| approved_off(&d));
        Some(Entry { to: link_read(&f.path())?, file: f.path(), name, off })
    };
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(one).collect()
}

// Every item is on. A picked shortcut on a network drive isn't opened just for the menu's tick: judged when picked.
unsafe fn menu_on(paths: &[String]) -> bool {
    let Some(dir) = startup_dir().filter(|d| !remote_path(d)) else { return false };
    if paths.iter().any(|p| is_lnk(p) && remote_path(p)) {
        return false;
    }
    let es = entries(Path::new(&dir), APPROVED_FOLDER);
    paths.iter().all(|p| want(p).is_some_and(|w| state(&w, &es) == Reg::On))
}

pub(crate) unsafe fn login_menu(menu: HMENU, picked: &std::result::Result<Vec<String>, Pick>) {
    let flags = match picked {
        Ok(p) if login_ok(picked) => if menu_on(p) { MF_STRING | MF_CHECKED } else { MF_STRING },
        _ => MF_STRING | MF_GRAYED,
    };
    _ = AppendMenuW(menu, flags, ID_LOGIN, &HSTRING::from(tr2(M_LOGIN)));
}

// A new shortcut at `file`, starting in the item's own folder.
unsafe fn make_link(file: &Path, path: &str) -> Result<()> {
    let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
    link.SetPath(&HSTRING::from(path))?;
    if let Some(dir) = Path::new(path).parent() {
        link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
    }
    link.cast::<IPersistFile>()?.Save(&HSTRING::from(file.as_os_str()), true)
}

// One item on, unless it is: a shortcut switched off in Task Manager is switched on again, else a new one is made (a
// picked shortcut copied whole, so its arguments and icon stay). Nothing there is ever replaced. Err: why not.
unsafe fn turn_on(dir: &Path, key: &str, path: &str) -> std::result::Result<(), String> {
    let w = want(path).ok_or_else(|| tr("it can't be read", "읽을 수 없음").to_string())?;
    let es = entries(dir, key);
    let enable = |name: &str| match delete_value(key, name) {
        true => Ok(()),
        false => Err(tr("still disabled in Task Manager", "작업 관리자에서 '사용 안 함'인 채로 남음").to_string()),
    };
    match state(&w, &es) {
        Reg::On => return Ok(()),
        Reg::Off => return es.iter().find(|e| w.is(e)).map_or(Ok(()), |e| enable(&e.name)),
        Reg::Missing => {}
    }
    let name = free_name(&link_stem(path), |n| std::fs::symlink_metadata(dir.join(n)).is_ok());
    let file = dir.join(&name);
    if is_lnk(path) {
        CopyFileW(&HSTRING::from(path), &HSTRING::from(file.as_os_str()), true).map_err(|e| e.message())?;
    } else {
        make_link(&file, path).map_err(|e| e.message())?;
        // a path the shortcut didn't keep whole (too long) would open nothing, and never show as on
        if !link_read(&file).is_some_and(|to| same_dir(&to.0, path)) {
            _ = std::fs::remove_file(&file);
            return Err(tr("Windows can't make a shortcut to it", "Windows가 바로 가기를 만들 수 없는 경로").into());
        }
    }
    link_notify(SHCNE_CREATE, &file);
    enable(&name) // a "Disabled" left by an earlier shortcut of that name
}

fn login_note(ko: bool, on: bool, done: &[String], bad: &[(String, String)]) -> String {
    let list = |first: &str, n: usize| match (n, ko) {
        (1, _) => mid_cut(first, 40),
        (n, true) => format!("{} 외 {}개", mid_cut(first, 40), n - 1),
        (n, false) => format!("{} and {} more", mid_cut(first, 40), n - 1),
    };
    let mut s = Vec::new();
    if let Some(first) = done.first() {
        let l = list(first, done.len());
        s.push(match (on, ko) {
            (true, true) => format!("로그인할 때 자동으로 열림: {l}"),
            (true, false) => format!("Opens when you sign in: {l}"),
            (false, true) => format!("자동으로 열기 해제: {l}"),
            (false, false) => format!("No longer opens when you sign in: {l}"),
        });
    }
    if let Some((first, why)) = bad.first() {
        let (l, why) = (list(first, bad.len()), why.trim());
        s.push(match (on, ko) {
            (true, true) => format!("등록 못 함: {l} ({why})"),
            (true, false) => format!("Not added: {l} ({why})"),
            (false, true) => format!("해제 못 함: {l} ({why})"),
            (false, false) => format!("Not taken off: {l} ({why})"),
        });
    } else {
        s.push(match (on, ko) {
            (true, true) => "같은 메뉴를 다시 누르면 해제",
            (true, false) => "the same menu item again takes it off",
            (false, true) => "원본은 그대로 · Ctrl+Z로 되돌리기",
            (false, false) => "the original stays · Ctrl+Z undoes",
        }
        .into());
    }
    s.join(" · ")
}

// The menu item, judged again now: all on, their shortcuts go to the Recycle Bin (one Ctrl+Z); else the missing ones
// are added.
pub(crate) unsafe fn login_pick(picked: std::result::Result<Vec<String>, Pick>) {
    let ko = KO.load(Ordering::Relaxed);
    let (true, Ok(paths)) = (login_ok(&picked), picked) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let Some(dir) = startup_dir().map(PathBuf::from) else {
        return warn(tr("Windows doesn't say where the Startup folder is", "시작 프로그램 폴더를 찾을 수 없음").into());
    };
    _ = std::fs::create_dir_all(&dir); // failing, each item says why below
    let es = entries(&dir, APPROVED_FOLDER);
    let items: Vec<(&String, Option<Want>)> = paths.iter().map(|p| (p, want(p))).collect();
    let is_on = |w: &Option<Want>| w.as_ref().is_some_and(|w| state(w, &es) == Reg::On);
    let on = !items.iter().all(|(_, w)| is_on(w));
    let (mut done, mut bad) = (Vec::new(), Vec::new());
    let mut tell = |path: &str, r: std::result::Result<(), String>| match r {
        Ok(()) => done.push(base_of(path).to_string()),
        Err(why) => bad.push((base_of(path).to_string(), why)),
    };
    if on {
        for (p, _) in items.iter().filter(|(_, w)| !is_on(w)) {
            tell(p, turn_on(&dir, APPROVED_FOLDER, p));
        }
    } else {
        let theirs = |w: &Option<Want>, e: &Entry| w.as_ref().is_some_and(|w| w.is(e));
        // before the delete: a copied shortcut is told by its bytes
        let gone: Vec<Vec<&Entry>> = items.iter().map(|(_, w)| es.iter().filter(|e| theirs(w, e)).collect()).collect();
        let op = delete_all(es.iter().filter(|e| gone.iter().flatten().any(|g| g.file == e.file)).map(|e| e.file.as_path()));
        let why = match op {
            Err(e) if !is_cancel(e.code()) => e.message(),
            _ => tr("its shortcut is still there", "바로 가기가 그대로 있음").into(),
        };
        for ((p, _), files) in items.iter().zip(&gone) {
            let left = files.iter().any(|e| std::fs::symlink_metadata(&e.file).is_ok());
            tell(p, if left { Err(why.clone()) } else { Ok(()) });
        }
    }
    let text = login_note(ko, on, &done, &bad);
    if bad.is_empty() { set_note(text) } else { warn(text) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::{RegDeleteTreeW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_BINARY};

    fn entry(name: &str, to: &str, args: &str, off: bool) -> Entry {
        Entry { file: PathBuf::from(format!(r"C:\no-such-dir\{name}")), name: name.into(), to: (to.into(), args.into()), off }
    }

    #[test]
    fn login_names() {
        assert_eq!(link_stem(r"D:\일\매출.xlsx"), "매출.xlsx");
        assert_eq!((link_stem(r"D:\앱.LNK"), link_stem(r"D:\")), ("앱".into(), "D".into()));
        let taken = ["a.txt.lnk", "a.txt (2).lnk"];
        assert_eq!(free_name("a.txt", |n| taken.contains(&n)), "a.txt (3).lnk");
        assert_eq!(free_name("b", |n| taken.contains(&n)), "b.lnk");
        for (name, is) in [("app.lnk", true), ("APP (2).lnk", true), ("app (1).lnk", false), ("app (x).lnk", false), ("apple.lnk", false)] {
            assert_eq!(is_numbered("App", name), is, "{name}");
        }
        assert!(is_numbered("App (2)", "App (2).lnk")); // the picked one's own number
    }

    #[test]
    fn login_states() {
        let to = |t: &str, a: &str| Want::To(t.into(), a.into());
        let es = [entry("a.lnk", r"C:\App\a.exe", "", false), entry("b.lnk", r"C:\App\b.exe", "--tray", false), entry("c.lnk", r"C:\App\c.exe", "", true), entry("store.lnk", "", "", false)];
        for (w, want) in [
            (to(r"c:\app\A.EXE", ""), Reg::On),
            (to(r"C:\App\a.exe", "--x"), Reg::Missing), // other arguments: another item
            (to(r"C:\App\b.exe", ""), Reg::Missing),
            (to(r"C:\App\b.exe", "--TRAY"), Reg::Missing),
            (to(r"C:\App\b.exe", "--tray"), Reg::On),
            (to(r"C:\App\c.exe", ""), Reg::Off),
            (to("", ""), Reg::Missing), // no target is never the same as no target
        ] {
            assert_eq!(state(&w, &es), want);
        }
        // one of two on is on
        assert_eq!(state(&to("X:\\d", ""), &[entry("d.lnk", "X:\\d", "", true), entry("d (2).lnk", "X:\\d\\", "", false)]), Reg::On);
    }

    #[test]
    fn login_not_for() {
        let (dir, exe) = (r"C:\U\Startup", r"C:\T\grids.exe");
        let why = |p: &[&str]| why_not(&p.iter().map(|s| s.to_string()).collect::<Vec<_>>(), dir, exe);
        assert_eq!(why(&[r"D:\a.txt", r"D:\"]), NoLogin::Fine);
        assert_eq!(why(&[r"D:\a.txt", r"c:\u\startup\x.lnk"]), NoLogin::Startup);
        assert_eq!(why(&[r"c:\t\GRIDS.exe"]), NoLogin::Grids);
        assert_eq!(why(&[r"C:\U\Startup"]), NoLogin::Fine); // the folder itself
    }

    #[test]
    fn login_notes() {
        let v = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let bad = [("b.exe".to_string(), "거부됨\r\n".to_string())];
        assert_eq!(login_note(true, true, &v(&["매출.xlsx", "b"]), &[]), "로그인할 때 자동으로 열림: 매출.xlsx 외 1개 · 같은 메뉴를 다시 누르면 해제");
        assert_eq!(login_note(false, true, &v(&["a.xlsx"]), &[]), "Opens when you sign in: a.xlsx · the same menu item again takes it off");
        assert_eq!(login_note(true, false, &v(&["매출.xlsx"]), &[]), "자동으로 열기 해제: 매출.xlsx · 원본은 그대로 · Ctrl+Z로 되돌리기");
        assert_eq!(login_note(false, false, &v(&["a", "b", "c"]), &[]), "No longer opens when you sign in: a and 2 more · the original stays · Ctrl+Z undoes");
        assert_eq!(login_note(true, true, &v(&["a"]), &bad), "로그인할 때 자동으로 열림: a · 등록 못 함: b.exe (거부됨)");
        assert_eq!(login_note(false, false, &[], &bad), "Not taken off: b.exe (거부됨)");
    }

    // Real shortcuts in a temp folder and a scratch registry key, never the user's Startup folder.
    #[test]
    fn login_on_real_shortcuts() {
        let root = std::env::temp_dir().join(format!("grids-login-{}", std::process::id()));
        let (dir, from) = (root.join("Startup"), root.join("from"));
        _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&from).unwrap();
        let key = r"Software\GridsTestLogin";
        let count = || std::fs::read_dir(&dir).unwrap().count();
        unsafe {
            _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key));
            let disable = |name: &str| {
                let data = [3u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                assert!(RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), REG_BINARY.0, Some(data.as_ptr() as _), 12).is_ok());
            };
            let at = |p: &str| state(&want(p).unwrap(), &entries(&dir, key));
            // a file: made, read back, not made twice; switched off in Task Manager, then on again
            let pad = r"C:\Windows\notepad.exe";
            assert_eq!(at(pad), Reg::Missing);
            turn_on(&dir, key, pad).unwrap();
            assert!(same_dir(&link_read(&dir.join("notepad.exe.lnk")).unwrap().0, pad));
            turn_on(&dir, key, pad).unwrap();
            assert_eq!((at(pad), count()), (Reg::On, 1));
            disable("notepad.exe.lnk");
            assert_eq!(at(pad), Reg::Off);
            turn_on(&dir, key, pad).unwrap();
            assert_eq!((at(pad), count()), (Reg::On, 1));
            // a name taken by something else stays as it is, and an old "Disabled" for the new name goes
            std::fs::write(dir.join("System32.lnk"), "someone's").unwrap();
            disable("System32 (2).lnk");
            let sys = r"C:\Windows\System32";
            turn_on(&dir, key, sys).unwrap();
            assert_eq!((at(sys), count()), (Reg::On, 3));
            assert_eq!(std::fs::read(dir.join("System32.lnk")).unwrap(), b"someone's");
            // a shortcut with arguments: copied whole, and another item than its bare program
            let lnk = from.join("메모.lnk");
            write_link(&lnk, pad, false, "/A x.txt").unwrap();
            let lnk = lnk.to_str().unwrap();
            assert_eq!(at(lnk), Reg::Missing);
            turn_on(&dir, key, lnk).unwrap();
            assert_eq!((at(lnk), at(pad), count()), (Reg::On, Reg::On, 4));
            assert_eq!(std::fs::read(dir.join("메모.lnk")).unwrap(), std::fs::read(lnk).unwrap());
            // one with no target: only its own copy is it, not System32.lnk, which has none either
            let store = from.join("store.lnk");
            std::fs::write(&store, "no target").unwrap();
            let store = store.to_str().unwrap();
            assert_eq!(at(store), Reg::Missing);
            turn_on(&dir, key, store).unwrap();
            turn_on(&dir, key, store).unwrap();
            assert_eq!((at(store), count()), (Reg::On, 5));
            assert_eq!(entries(&dir, key).iter().filter(|e| want(store).unwrap().is(e)).count(), 1);
            _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key));
        }
        _ = std::fs::remove_dir_all(&root);
    }
}
