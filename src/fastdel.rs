use crate::*;
use std::fs::FileType;
use std::os::windows::fs::FileTypeExt;
use std::sync::atomic::AtomicU64;

// ---------- Ctrl+Shift+Del: the selected items deleted for good, without Explorer's engine ----------
// Explorer counts everything first, then tells its progress window and the shell of each file: minutes for a
// node_modules. This walks and deletes at once, as `rd /s /q`, Total Commander and byenow do: on a worker, one run
// at a time, the same key again stops it after the file it is on. Links and junctions go themselves; what they
// point to is never entered.

static RUNNING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static FILES: AtomicU64 = AtomicU64::new(0); // files deleted in this run
static NOW: Mutex<(usize, usize, String)> = Mutex::new((0, 0, String::new())); // items done, of, the current one's name
// (picked, left behind) of a run just over, for reselect_left on the UI thread (copy_done_msg)
pub(crate) static FASTDEL_LEFT: Mutex<Option<(Vec<String>, Vec<String>)>> = Mutex::new(None);

struct Running;
impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

pub(crate) fn fastdel_on() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

/// (items done, of) for the taskbar button; a single item has no known size: a busy bar.
pub(crate) fn fastdel_progress() -> Option<(u64, u64)> {
    fastdel_on().then(|| match *NOW.lock().unwrap_or_else(|e| e.into_inner()) {
        (k, n, _) if n > 1 => (k as u64, n as u64),
        _ => (0, 0),
    })
}

/// The status line's words while it runs.
pub(crate) fn fastdel_note(ko: bool) -> Option<String> {
    fastdel_on().then(|| {
        let now = NOW.lock().unwrap_or_else(|e| e.into_inner());
        doing_text(ko, now.0 + 1, now.1, &now.2, FILES.load(Ordering::Relaxed), STOP.load(Ordering::Relaxed))
    })
}

pub(crate) fn doing_text(ko: bool, k: usize, n: usize, name: &str, files: u64, stopping: bool) -> String {
    let name = mid_cut(name, 40);
    match (ko, stopping) {
        (false, false) => format!("Deleting for good {k}/{n} · {name} · {files} files gone · Ctrl+Shift+Del again stops"),
        (true, false) => format!("영구 삭제 중 {k}/{n} · {name} · 파일 {files}개 지움 · Ctrl+Shift+Del 다시 누르면 중지"),
        (false, true) => format!("Deleting for good {k}/{n} · {name} · {files} files gone · stopping…"),
        (true, true) => format!("영구 삭제 중 {k}/{n} · {name} · 파일 {files}개 지움 · 중지하는 중…"),
    }
}

const NONE: (&str, &str) = ("Select the files or folders to delete first", "지울 파일·폴더를 먼저 고르세요");
const MANY: (&str, &str) = ("Not deleted: over 10,000 items selected · use Shift+Del (Explorer's delete)", "지우지 않음: 1만 개 넘게 선택함 · Shift+Del 키(탐색기 삭제)를 쓰세요");
const ODD: (&str, &str) = ("Not deleted: some items aren't in a folder on disk · use Shift+Del (Explorer's delete)", "지우지 않음: 디스크 폴더에 있지 않은 항목이 있음 · Shift+Del 키(탐색기 삭제)를 쓰세요");
const ROOT: (&str, &str) = ("Not deleted: a whole drive or share is selected", "지우지 않음: 드라이브나 공유 폴더 전체가 선택됨");

// The selection in the folder `dir` (its parsing name, "" = couldn't be read), all of it or why not. This PC, Home and
// libraries only show folders that are elsewhere ("Documents", a pinned one): Explorer wouldn't delete those there. A
// search's results (search-ms:) are fine. The Recycle Bin's items do have paths, but are its own to delete.
fn check(dir: &str, picked: std::result::Result<Vec<String>, Pick>) -> std::result::Result<Vec<String>, (&'static str, &'static str)> {
    let all = picked.map_err(|p| match p {
        Pick::Empty => NONE,
        Pick::TooMany => MANY,
        Pick::Unreadable => ODD,
    })?;
    if dir.is_empty() || dir.starts_with("::") || all.iter().any(|p| !is_fs(p) || p.to_lowercase().contains(r"\$recycle.bin\")) {
        return Err(ODD);
    }
    // a drive's or share's root has no parent
    if all.iter().any(|p| Path::new(p).parent().is_none()) {
        return Err(ROOT);
    }
    Ok(all)
}

fn ask_text(ko: bool, all: &[String]) -> String {
    let n = all.len();
    // the first by its whole path: where this deletes
    let mut names: Vec<String> = all.iter().take(3).enumerate().map(|(k, p)| if k == 0 { mid_cut(p, 260) } else { mid_cut(&short_name(p), 60) }).collect();
    if n > 3 {
        names.push(if ko { format!("… 외 {}개", n - 3) } else { format!("… and {} more", n - 3) });
    }
    let head = match (ko, n) {
        (true, _) => format!("{n}개 항목을 휴지통을 거치지 않고 바로 지웁니다. 되돌릴 수 없습니다."),
        (false, 1) => "Delete 1 item for good, without the Recycle Bin? This can't be undone.".into(),
        (false, _) => format!("Delete {n} items for good, without the Recycle Bin? This can't be undone."),
    };
    format!("{head}\n\n{}", names.join("\n"))
}

type Bad = Option<(String, HRESULT)>; // the first that couldn't be deleted, from its item's name on, and why

struct Wipe<'a> {
    stop: &'a dyn Fn() -> bool,
    root: PathBuf, // the folder the current item is in
    bad: Bad,
}

impl Wipe<'_> {
    fn fail(&mut self, p: &Path, e: &std::io::Error) -> bool {
        if self.bad.is_none() {
            let code = e.raw_os_error().map_or(ERROR_GEN_FAILURE, |c| WIN32_ERROR(c as u32));
            self.bad = Some((p.strip_prefix(&self.root).unwrap_or(p).to_string_lossy().into_owned(), code.to_hresult()));
        }
        false
    }

    // `p` and all under it; what can't be deleted is passed over. True = `p` is gone. `t` is the entry's own type,
    // never what a link points to: only a real folder is entered.
    fn wipe(&mut self, p: &Path, t: FileType) -> bool {
        if (self.stop)() {
            return false;
        }
        if !t.is_dir() {
            let gone = if t.is_symlink_dir() { force(p, |p| std::fs::remove_dir(p)) } else { force(p, |p| std::fs::remove_file(p)) };
            return match gone {
                Ok(()) => {
                    FILES.fetch_add(1, Ordering::Relaxed);
                    true
                }
                Err(e) => self.fail(p, &e),
            };
        }
        let mut tries = 0;
        loop {
            let list = match std::fs::read_dir(p) {
                Ok(l) => l,
                Err(e) => return self.fail(p, &e),
            };
            let mut empty = true;
            for e in list {
                match e.and_then(|e| Ok((e.path(), e.file_type()?))) {
                    Ok((kid, t)) => empty &= self.wipe(&kid, t),
                    Err(e) => return self.fail(p, &e), // a share gone: the listing would give this error for ever
                }
            }
            if !empty {
                return false;
            }
            match force(p, |p| std::fs::remove_dir(p)) {
                Ok(()) => return true,
                // a file just deleted stays listed while a virus scanner or indexer has it open: looked at again
                Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty && tries < 5 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return self.fail(p, &e),
            }
        }
    }
}

// `rm`, and once more with the read-only mark off (FAT, exFAT, some shares refuse it otherwise); it is put back if
// that fails too. Never on a link: the mark could be its target's.
fn force(p: &Path, rm: fn(&Path) -> std::io::Result<()>) -> std::io::Result<()> {
    let e = match rm(p) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => e,
        r => return r,
    };
    let old = match std::fs::symlink_metadata(p) {
        Ok(m) if !m.is_symlink() && m.permissions().readonly() => m.permissions(),
        _ => return Err(e),
    };
    let mut open = old.clone();
    open.set_readonly(false);
    if std::fs::set_permissions(p, open).is_err() {
        return Err(e);
    }
    rm(p).inspect_err(|_| _ = std::fs::set_permissions(p, old))
}

// Every item in turn, `each` told of it first; the shell hears of an item once, not of each file in it. Gives the
// items not (wholly) deleted and the first failure.
pub(crate) fn delete_items(all: &[String], stop: &dyn Fn() -> bool, each: &mut dyn FnMut(usize, &str)) -> (Vec<String>, Bad) {
    let mut w = Wipe { stop, root: PathBuf::new(), bad: None };
    let (mut left, mut gone) = (Vec::new(), Vec::<&Path>::new());
    for (k, p) in all.iter().enumerate() {
        if stop() {
            left.push(p.clone());
            continue;
        }
        each(k, p);
        let path = PathBuf::from(api_path("", p)); // "a." is that file, not "a"
        w.root = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let t = match std::fs::symlink_metadata(&path) {
            Ok(m) => m.file_type(),
            // picked along with a folder it was in (search results)
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && gone.iter().any(|g| Path::new(p).starts_with(g)) => continue,
            Err(e) => {
                w.fail(&path, &e);
                left.push(p.clone());
                continue;
            }
        };
        let ok = w.wipe(&path, t);
        let event = match (ok, t.is_dir() || t.is_symlink_dir()) {
            (true, true) => SHCNE_RMDIR,
            (true, false) => SHCNE_DELETE,
            (false, _) => SHCNE_UPDATEDIR,
        };
        if ok || t.is_dir() {
            unsafe { SHChangeNotify(event, SHCNF_PATHW, Some(HSTRING::from(p.as_str()).as_ptr() as _), None) };
        }
        if ok {
            gone.push(Path::new(p));
        } else {
            left.push(p.clone());
        }
    }
    (left, w.bad)
}

// Why a file couldn't be deleted or copied, in a word or two where it is the usual reason.
pub(crate) fn held_text(ko: bool, hr: HRESULT) -> String {
    if [ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION].iter().any(|e| e.to_hresult() == hr) {
        if ko { "사용 중" } else { "in use" }.to_string()
    } else if hr == ERROR_ACCESS_DENIED.to_hresult() {
        // a program still running gives this too
        if ko { "사용 중이거나 권한 없음" } else { "in use or no permission" }.to_string()
    } else {
        why_text(ko, hr, false)
    }
}

// When it is over, `left` of `n` items still there.
fn done_text(ko: bool, n: usize, left: usize, bad: &Bad, stopped: bool, files: u64, secs: u64) -> String {
    let got = n - left;
    if left == 0 {
        let took = match (ko, secs) {
            (_, 0) => String::new(),
            (true, s) => format!(" ({s}초)"),
            (false, s) => format!(" ({s} s)"),
        };
        return match (ko, n) {
            (true, _) => format!("{n}개 항목을 영구 삭제함{took}"),
            (false, 1) => format!("Deleted 1 item for good{took}"),
            (false, _) => format!("Deleted {n} items for good{took}"),
        };
    }
    let mut s = match (ko, stopped) {
        (true, true) => format!("중지함: {n}개 중 {got}개 영구 삭제 (파일 {files}개 지움)"),
        (false, true) => format!("Stopped: {got} of {n} deleted for good ({files} files gone)"),
        (true, false) => format!("{n}개 중 {got}개 영구 삭제함 · {left}개는 못 지움"),
        (false, false) => format!("Deleted {got} of {n} for good · {left} not deleted"),
    };
    if let Some((name, hr)) = bad {
        let why = held_text(ko, *hr);
        s += &match (ko, stopped) {
            (true, true) => " · 못 지움",
            (false, true) => " · not deleted",
            _ => "",
        };
        s += &format!(": {} ({why})", mid_cut(name, 60));
    }
    s
}

// Ctrl+Shift+Del in a file list: asks, then deletes on a worker; while one runs, stops it.
pub(crate) unsafe fn fastdel_key(i: usize) {
    if fastdel_on() {
        STOP.store(true, Ordering::Relaxed);
        return update_status();
    }
    // read before the question: just these are deleted, whatever is selected meanwhile
    // the folder from the view itself: a.s.paths[i] can be behind it (stale)
    let dir = view_of::<IFolderView2>(i).and_then(|fv| fv.GetFolder::<IShellItem>().ok()?.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok());
    let all = match check(&dir.map(|p| pwstr(p)).unwrap_or_default(), pane_picked(i)) {
        Ok(all) => all,
        Err(why) => return warn(tr2(why).into()),
    };
    let (main, ko) = (app(|a| a.main), KO.load(Ordering::Relaxed));
    if !ask_do(Some(main), "Grids", &ask_text(ko, &all), tr2(YES_GONE), tr2(NO_CANCEL), true, false) {
        return;
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let on = Running; // let go when the worker ends, or right away if it can't start
    STOP.store(false, Ordering::Relaxed);
    FILES.store(0, Ordering::Relaxed);
    *NOW.lock().unwrap_or_else(|e| e.into_inner()) = (0, all.len(), short_name(&all[0]));
    let (busy, main) = (Busy::new(), main.0 as isize);
    // wipe calls itself per level, and a path can be thousands deep: 64 MB of stack, reserved, not taken up front
    let job = std::thread::Builder::new().stack_size(64 << 20).spawn(move || {
        let start = Instant::now();
        let stop = || STOP.load(Ordering::Relaxed);
        let (left, bad) = {
            // `on` goes last: with Busy still counted and it gone, the status line would say a copy runs
            let _on = on;
            let (_busy, _run) = (busy, CopyRun::new());
            delete_items(&all, &stop, &mut |k, p| *NOW.lock().unwrap_or_else(|e| e.into_inner()) = (k, all.len(), short_name(p)))
        };
        let text = done_text(ko, all.len(), left.len(), &bad, stop(), FILES.load(Ordering::Relaxed), start.elapsed().as_secs());
        let warn = !left.is_empty() && bad.is_some();
        if !left.is_empty() {
            off_drop();
            *FASTDEL_LEFT.lock().unwrap_or_else(|e| e.into_inner()) = Some((all, left));
        }
        // said as an unpack's is (paste.rs copy_done_msg)
        *UNPACK_DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some((text, start.elapsed(), warn));
        _ = PostMessageW(Some(HWND(main as _)), WM_COPY_DONE, WPARAM(0), LPARAM(0));
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => return warn(tr("Couldn't start deleting", "지우기를 시작하지 못함").into()),
    }
    update_status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_checked() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let c = |s: &[&str]| check(r"C:\", Ok(v(s)));
        assert_eq!(check(THIS_PC, Err(Pick::Empty)), Err(NONE));
        assert_eq!(check(r"C:\", Err(Pick::TooMany)), Err(MANY));
        assert_eq!(check(r"C:\", Err(Pick::Unreadable)), Err(ODD));
        // "Documents" in This PC, Home or a library is the real folder; a search's results are just files
        for dir in [THIS_PC, "::{F874310E-B6B7-47DC-BC84-B9E6B38F5934}", r"::{031E4825-7B94-4DC3-B131-E946B44C8DD5}\Documents.library-ms", ""] {
            assert_eq!(check(dir, Ok(v(&[r"C:\Users\me\Documents"]))), Err(ODD), "{dir}");
        }
        assert_eq!(check("search-ms:query=x", Ok(v(&[r"C:\x\a"]))), Ok(v(&[r"C:\x\a"])));
        assert_eq!(c(&[r"C:\a", "::{645FF040-5081-101B-9F08-00AA002F954E}"]), Err(ODD));
        assert_eq!(c(&[r"C:\$Recycle.Bin\S-1-5\$RABC.txt"]), Err(ODD));
        for root in [r"D:\", r"\\nas\share", r"\\nas\share\"] {
            assert_eq!(c(&[r"C:\a", root]), Err(ROOT), "{root}");
        }
        assert_eq!(c(&[r"C:\a", r"\\nas\share\b"]), Ok(v(&[r"C:\a", r"\\nas\share\b"])));
    }

    #[test]
    fn words() {
        let ask = ask_text(true, &["C:\\x\\a", "C:\\x\\b", "C:\\x\\c", "C:\\x\\d"].map(String::from));
        assert!(ask.starts_with("4개 항목을 휴지통을 거치지 않고 바로 지웁니다. 되돌릴 수 없습니다.") && ask.ends_with("\n\nC:\\x\\a\nb\nc\n… 외 1개"), "{ask}");
        assert_eq!(done_text(true, 1, 0, &None, false, 9, 12), "1개 항목을 영구 삭제함 (12초)");
        assert_eq!(done_text(false, 1, 0, &None, false, 9, 0), "Deleted 1 item for good");
        assert_eq!(done_text(false, 5, 0, &None, true, 9, 12), "Deleted 5 items for good (12 s)"); // stopped too late
        let busy = Some((r"build\app.exe".to_string(), ERROR_SHARING_VIOLATION.to_hresult()));
        assert_eq!(done_text(true, 5, 2, &busy, false, 9, 1), r"5개 중 3개 영구 삭제함 · 2개는 못 지움: build\app.exe (사용 중)");
        assert_eq!(done_text(false, 5, 2, &busy, false, 9, 1), r"Deleted 3 of 5 for good · 2 not deleted: build\app.exe (in use)");
        assert_eq!(done_text(true, 5, 4, &None, true, 9, 1), "중지함: 5개 중 1개 영구 삭제 (파일 9개 지움)");
        assert_eq!(done_text(false, 5, 4, &busy, true, 9, 1), r"Stopped: 1 of 5 deleted for good (9 files gone) · not deleted: build\app.exe (in use)");
    }

    // Real files in a temp folder. Everything is read before the folder goes, then asserted.
    #[cfg(windows)]
    #[test]
    fn deletes_real_files() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("grids-fastdel-test-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        let s = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let put = |n: &str| {
            std::fs::create_dir_all(dir.join(n).parent().unwrap()).unwrap();
            std::fs::write(dir.join(n), b"x").unwrap();
        };
        let there = |n: &str| std::fs::symlink_metadata(api_path("", &s(n))).is_ok();
        for n in ["tree\\a\\b\\ro.txt", "tree\\c.txt", "one.txt", "keep\\precious.txt", "held\\open.txt", "held\\free.txt", "late\\x.txt", "dot"] {
            put(n);
        }
        std::fs::write(api_path("", &s("dot.")), b"x").unwrap(); // not the same file as "dot"
        let ro = dir.join("tree\\a\\b\\ro.txt");
        let mut perm = std::fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&ro, perm).unwrap();
        // a junction needs no rights, unlike a symbolic link
        let linked = std::process::Command::new("cmd").args(["/c", "mklink", "/J", &s("tree\\link"), &s("keep")]).output().is_ok_and(|o| o.status.success());
        let linked = linked && there("tree\\link");
        let open = std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join("held\\open.txt")).unwrap();

        // the file in "tree" goes along with it; "held" keeps only what is open
        let all = [s("tree"), s("tree\\c.txt"), s("one.txt"), s("dot."), s("held")];
        let mut told = 0;
        let (left, bad) = delete_items(&all, &|| false, &mut |_, _| told += 1);
        let after = ["tree", "one.txt", "dot.", "dot", "keep\\precious.txt", "held\\open.txt", "held\\free.txt"].map(there);
        let (stopped, no_bad) = delete_items(&[s("late")], &|| true, &mut |_, _| {});
        let late = there("late\\x.txt");
        drop(open);
        _ = std::fs::remove_dir_all(&dir);

        assert!(linked, "no junction made");
        assert_eq!(after, [false, false, false, true, true, true, false]);
        assert_eq!((left, told), (vec![s("held")], 5));
        assert_eq!(bad, Some((r"held\open.txt".to_string(), ERROR_SHARING_VIOLATION.to_hresult())));
        assert_eq!((stopped, no_bad, late), (vec![s("late")], None, true));
    }
}
