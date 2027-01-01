use crate::*;
use std::collections::HashMap;
use std::fs::FileType;
use std::os::windows::fs::FileTypeExt;
use std::sync::atomic::AtomicU64;

// ---------- Ctrl+Shift+Del: the selected items deleted for good, without Explorer's engine ----------
// Explorer counts everything first, then tells its progress window and the shell of each file: minutes for a
// node_modules. This walks and deletes at once, as `rd /s /q`, Total Commander and byenow do: on a worker, one run
// at a time, the same key again stops it after the files it is on. Most of a small file's delete is waiting (for a
// share's answer, the virus scanner), so a few threads share the work. Links and junctions go themselves; what they
// point to is never entered.

pub(crate) const DEL_AT_ONCE: usize = 4; // threads deleting
const BATCH: usize = 64; // files handed over together
const BEHIND: usize = 256; // with this many jobs waiting, the thread reading a folder deletes its files itself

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

// A folder being emptied, or (`up` None) the one a picked item is in, which stays: its `left` is that item alone.
struct Dir {
    up: Option<Arc<Dir>>,
    item: usize,
    path: PathBuf,
    left: AtomicUsize, // jobs and subfolders not through yet; the one that brings it to 0 deletes the folder
    kept: AtomicBool,  // something in it is still there: so is the folder
    tries: AtomicUsize,
}

impl Dir {
    fn new(up: Option<&Arc<Dir>>, item: usize, path: PathBuf) -> Arc<Dir> {
        if let Some(up) = up {
            up.left.fetch_add(1, Ordering::Relaxed);
        }
        Arc::new(Dir { up: up.cloned(), item, path, left: AtomicUsize::new(1), kept: AtomicBool::new(false), tries: AtomicUsize::new(0) })
    }

    fn keep(&self) {
        self.kept.store(true, Ordering::Relaxed);
    }

    // The folder the picked item was picked from.
    fn top(&self) -> &Dir {
        let mut d = self;
        while let Some(up) = &d.up {
            d = up;
        }
        d
    }
}

// The folders above are let go one by one, not each from within the last: a path can be thousands deep.
impl Drop for Dir {
    fn drop(&mut self) {
        let mut up = self.up.take();
        while let Some(mut d) = up.and_then(Arc::into_inner) {
            up = d.up.take();
        }
    }
}

enum Job {
    Item, // look at the picked item
    Read,
    Files(Vec<(PathBuf, FileType)>), // files and links
}

struct Queue<'a> {
    todo: Vec<(Arc<Dir>, Job)>, // the last is taken first: deep before wide
    busy: usize,
    kinds: Vec<Option<FileType>>, // the items', once looked at
    gone: Vec<Option<bool>>,      // the items', once through
    bad: Bad,
    each: &'a mut (dyn FnMut(usize, &str) + Send),
}

struct Wipe<'a> {
    all: &'a [String],
    picked: HashMap<&'a Path, usize>,
    stop: &'a (dyn Fn() -> bool + Sync),
    q: Mutex<Queue<'a>>,
    wake: Condvar,
}

// A thread is through with its job, by a panic too: the waiting ones look again.
struct Leave<'a, 'b>(&'a Wipe<'b>);
impl Drop for Leave<'_, '_> {
    fn drop(&mut self) {
        self.0.lock().busy -= 1;
        self.0.wake.notify_all();
    }
}

// A job's share of its folder's `left`, given back the same way; what a panic cut short counts as still there.
struct Share<'a, 'b>(&'a Wipe<'b>, Arc<Dir>);
impl Drop for Share<'_, '_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.1.keep();
        }
        self.0.through(self.1.clone());
    }
}

impl<'a> Wipe<'a> {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue<'a>> {
        self.q.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn add(&self, d: Arc<Dir>, job: Job) {
        self.lock().todo.push((d, job));
        self.wake.notify_one();
    }

    // These items, on up to `workers` threads, this one among them; back when all are through.
    fn run(&self, items: &[usize], workers: usize) {
        use std::panic::{catch_unwind, AssertUnwindSafe};
        for &k in items.iter().rev() {
            let path = PathBuf::from(api_path("", &self.all[k]));
            self.add(Dir::new(None, k, path.parent().map(Path::to_path_buf).unwrap_or_default()), Job::Item);
        }
        let work = || while catch_unwind(AssertUnwindSafe(|| self.work())).is_err() {};
        std::thread::scope(|s| {
            for _ in 1..workers {
                // one that can't start leaves its share to the others
                _ = std::thread::Builder::new().name("grids-delete".into()).spawn_scoped(s, work);
            }
            work();
        });
    }

    // Jobs, until none is left or can still come. Once stopped they are only let go: every item still gets its end.
    fn work(&self) {
        let mut q = self.lock();
        loop {
            if let Some((d, job)) = q.todo.pop() {
                q.busy += 1;
                drop(q);
                let leave = Leave(self);
                let share = Share(self, d);
                let d = &share.1;
                match job {
                    _ if (self.stop)() => d.keep(),
                    Job::Item => self.item(d),
                    Job::Read => self.read(d),
                    Job::Files(list) => self.files(d, list),
                }
                drop(share);
                drop(leave);
                q = self.lock();
            } else if q.busy > 0 {
                q = self.wake.wait(q).unwrap_or_else(|e| e.into_inner());
            } else {
                return;
            }
        }
    }

    // `p` (`d` or what is in it) stays, for `e`.
    fn stays(&self, d: &Dir, p: &Path, e: &std::io::Error) {
        d.keep();
        let code = e.raw_os_error().map_or(ERROR_GEN_FAILURE, |c| WIN32_ERROR(c as u32));
        self.lock().bad.get_or_insert_with(|| (p.strip_prefix(&d.top().path).unwrap_or(p).to_string_lossy().into_owned(), code.to_hresult()));
    }

    // The same, unless it is gone already. Only while the folder picked from is there: a drive pulled out or a share
    // gone says "not found" too.
    fn fail(&self, d: &Dir, p: &Path, e: &std::io::Error) {
        if e.kind() != std::io::ErrorKind::NotFound || !d.top().path.is_dir() {
            self.stays(d, p, e);
        }
    }

    fn item(&self, at: &Arc<Dir>) {
        let p = &self.all[at.item];
        let path = PathBuf::from(api_path("", p)); // "a." is that file, not "a"
        match std::fs::symlink_metadata(&path) {
            Ok(m) => {
                let t = m.file_type();
                self.lock().kinds[at.item] = Some(t);
                // the entry's own type, never what a link points to: only a real folder is entered
                if t.is_dir() {
                    self.add(Dir::new(Some(at), at.item, path), Job::Read);
                } else {
                    self.files(at, vec![(path, t)]);
                }
            }
            // picked along with a folder it was in (search results)
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && self.went_along(Path::new(p)) => {}
            Err(e) => self.stays(at, &path, &e),
        }
    }

    fn went_along(&self, p: &Path) -> bool {
        let q = self.lock();
        p.ancestors().skip(1).any(|a| self.picked.get(a).is_some_and(|&k| q.gone[k] == Some(true)))
    }

    // The listing is closed by the end, before the folder can be deleted: open, it would keep the folder's name in use.
    fn read(&self, d: &Arc<Dir>) {
        let list = match std::fs::read_dir(&d.path) {
            Ok(l) => l,
            Err(e) => return self.fail(d, &d.path, &e),
        };
        let mut files = Vec::new();
        for e in list {
            if (self.stop)() {
                return d.keep();
            }
            match e.and_then(|e| Ok((e.path(), e.file_type()?))) {
                Ok((p, t)) if t.is_dir() => self.add(Dir::new(Some(d), d.item, p), Job::Read),
                Ok(f) => files.push(f),
                Err(e) => return self.stays(d, &d.path, &e), // a share gone: the listing would give this error for ever
            }
            if files.len() == BATCH {
                let full = std::mem::take(&mut files);
                if self.lock().todo.len() < BEHIND {
                    d.left.fetch_add(1, Ordering::Relaxed);
                    self.add(d.clone(), Job::Files(full));
                } else {
                    self.files(d, full);
                }
            }
        }
        self.files(d, files);
    }

    fn files(&self, d: &Dir, list: Vec<(PathBuf, FileType)>) {
        for (p, t) in &list {
            if (self.stop)() {
                return d.keep();
            }
            let gone = if t.is_symlink_dir() { force(p, |p| std::fs::remove_dir(p)) } else { force(p, |p| std::fs::remove_file(p)) };
            match gone {
                Ok(()) => _ = FILES.fetch_add(1, Ordering::Relaxed),
                Err(e) => self.fail(d, p, &e),
            }
        }
    }

    // One share of `d` is through. The last one deletes the folder, unless something in it stays, and is then one of
    // the folder above.
    fn through(&self, mut d: Arc<Dir>) {
        while d.left.fetch_sub(1, Ordering::AcqRel) == 1 {
            let Some(up) = d.up.clone() else { return self.end(&d) };
            if !d.kept.load(Ordering::Relaxed) {
                match force(&d.path, |p| std::fs::remove_dir(p)) {
                    Ok(()) => {}
                    // a file just deleted stays listed while a virus scanner or indexer has it open: looked at again
                    Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty && (self.stop)() => d.keep(),
                    Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty && d.tries.fetch_add(1, Ordering::Relaxed) < 5 => {
                        std::thread::sleep(Duration::from_millis(50));
                        d.left.store(1, Ordering::Relaxed);
                        return self.add(d, Job::Read);
                    }
                    Err(e) => self.fail(&d, &d.path, &e),
                }
            }
            if d.kept.load(Ordering::Relaxed) {
                up.keep();
            }
            d = up;
        }
    }

    // A picked item is through: the shell hears of it once, not of each file in it.
    fn end(&self, at: &Dir) {
        let (p, ok) = (&self.all[at.item], !at.kept.load(Ordering::Relaxed));
        let kind = self.lock().kinds[at.item];
        if let Some(t) = kind.filter(|t| ok || t.is_dir()) {
            let event = match (ok, t.is_dir() || t.is_symlink_dir()) {
                (true, true) => SHCNE_RMDIR,
                (true, false) => SHCNE_DELETE,
                (false, _) => SHCNE_UPDATEDIR,
            };
            unsafe { SHChangeNotify(event, SHCNF_PATHW, Some(HSTRING::from(p.as_str()).as_ptr() as _), None) };
        }
        let stopped = (self.stop)();
        let mut q = self.lock();
        q.gone[at.item] = Some(ok);
        if !stopped {
            let done = q.gone.iter().flatten().count().min(self.all.len() - 1);
            let now = q.gone.iter().position(Option::is_none).unwrap_or(at.item);
            (q.each)(done, &self.all[now]);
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

// All the items, on up to DEL_AT_ONCE threads. `each` is told as an item is through: how many are, and the name of one
// that isn't yet. Gives the items not (wholly) deleted and the first failure.
pub(crate) fn delete_items(all: &[String], stop: &(dyn Fn() -> bool + Sync), each: &mut (dyn FnMut(usize, &str) + Send)) -> (Vec<String>, Bad) {
    delete_on(std::thread::available_parallelism().map_or(1, |n| n.get().min(DEL_AT_ONCE)), all, stop, each)
}

fn delete_on(workers: usize, all: &[String], stop: &(dyn Fn() -> bool + Sync), each: &mut (dyn FnMut(usize, &str) + Send)) -> (Vec<String>, Bad) {
    let picked: HashMap<&Path, usize> = all.iter().enumerate().map(|(k, p)| (Path::new(p), k)).collect();
    // one that is in another picked folder (search results) waits for the rest: it mostly goes along with that
    let (inner, outer): (Vec<usize>, Vec<usize>) = (0..all.len()).partition(|&k| Path::new(&all[k]).ancestors().skip(1).any(|a| picked.contains_key(a)));
    let q = Queue { todo: Vec::new(), busy: 0, kinds: vec![None; all.len()], gone: vec![None; all.len()], bad: None, each };
    let w = Wipe { all, picked, stop, q: Mutex::new(q), wake: Condvar::new() };
    w.run(&outer, workers);
    for k in inner {
        w.run(&[k], 1);
    }
    let q = w.q.into_inner().unwrap_or_else(|e| e.into_inner());
    let left = all.iter().zip(&q.gone).filter(|(_, gone)| **gone != Some(true)).map(|(p, _)| p.clone()).collect();
    (left, q.bad)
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
    let job = std::thread::Builder::new().spawn(move || {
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

    #[cfg(windows)]
    fn put(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    // Real files in a temp folder, on one thread and on several. Everything is read before the folder goes, then asserted.
    #[cfg(windows)]
    #[test]
    fn deletes_real_files() {
        deletes_on(1);
        deletes_on(DEL_AT_ONCE);
    }

    #[cfg(windows)]
    fn deletes_on(workers: usize) {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("grids-fastdel-test-{}-{workers}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        let s = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let there = |n: &str| std::fs::symlink_metadata(api_path("", &s(n))).is_ok();
        for n in ["tree\\a\\b\\ro.txt", "tree\\c.txt", "one.txt", "keep\\precious.txt", "held\\in\\open.txt", "held\\in\\free.txt", "held\\out\\x.txt", "late\\x.txt", "dot"] {
            put(&dir.join(n));
        }
        // one folder of many files, and one many levels deep
        for k in 0..500 {
            put(&dir.join(format!("tree\\flat\\{k}.txt")));
        }
        put(&dir.join(format!("tree\\{}x.txt", "d\\".repeat(40))));
        std::fs::write(api_path("", &s("dot.")), b"x").unwrap(); // not the same file as "dot"
        let ro = dir.join("tree\\a\\b\\ro.txt");
        let mut perm = std::fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&ro, perm).unwrap();
        // a junction needs no rights, unlike a symbolic link
        let linked = std::process::Command::new("cmd").args(["/c", "mklink", "/J", &s("tree\\link"), &s("keep")]).output().is_ok_and(|o| o.status.success());
        let linked = linked && there("tree\\link");
        let open = std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join("held\\in\\open.txt")).unwrap();

        // the file in "tree" goes along with it; "held" keeps only what is open and the folders over it
        let all = [s("tree\\c.txt"), s("tree"), s("one.txt"), s("dot."), s("held")];
        let mut told = Vec::new();
        let (left, bad) = delete_on(workers, &all, &|| false, &mut |k, _| told.push(k));
        let after = ["tree", "one.txt", "dot.", "dot", "keep\\precious.txt", "held\\in\\open.txt", "held\\in\\free.txt", "held\\out"].map(there);
        let (stopped, no_bad) = delete_on(workers, &[s("late")], &|| true, &mut |_, _| {});
        let late = there("late\\x.txt");
        let never = delete_on(workers, &[s("never")], &|| false, &mut |_, _| {});
        drop(open);
        _ = std::fs::remove_dir_all(&dir);

        assert!(linked, "no junction made");
        assert_eq!(after, [false, false, false, true, true, true, false, false], "{workers}");
        assert_eq!((left, told), (vec![s("held")], vec![1, 2, 3, 4, 4]), "{workers}");
        assert_eq!(bad, Some((r"held\in\open.txt".to_string(), ERROR_SHARING_VIOLATION.to_hresult())), "{workers}");
        assert_eq!((stopped, no_bad, late), (vec![s("late")], None, true), "{workers}");
        assert_eq!(never, (vec![s("never")], Some(("never".to_string(), ERROR_FILE_NOT_FOUND.to_hresult()))), "{workers}");
    }

    // Stopped midway, or a thread tripping: it ends, and says what is still there.
    #[cfg(windows)]
    #[test]
    fn ends_when_cut_short() {
        for workers in [1, DEL_AT_ONCE] {
            let dir = std::env::temp_dir().join(format!("grids-fastdel-cut-{}-{workers}", std::process::id()));
            _ = std::fs::remove_dir_all(&dir);
            for k in 0..300 {
                put(&dir.join(format!("a\\{k}.txt")));
            }
            let all = [dir.join("a").to_string_lossy().into_owned()];
            let count = || std::fs::read_dir(&all[0]).map_or(0, |l| l.count());
            // asked once per file listed and once per file deleted
            let asked = AtomicUsize::new(0);
            let stopped = delete_on(workers, &all, &|| asked.fetch_add(1, Ordering::Relaxed) >= 450, &mut |_, _| {});
            let some = count();
            asked.store(0, Ordering::Relaxed);
            let tripped = delete_on(workers, &all, &|| asked.fetch_add(1, Ordering::Relaxed) == 20 && panic!("meant to: a thread trips"), &mut |_, _| {});
            let rest = count();
            _ = std::fs::remove_dir_all(&dir);
            assert!(some > 0 && some < 300 && rest > 0, "{workers}: {some}, then {rest} left");
            assert_eq!((stopped, tripped), ((all.to_vec(), None), (all.to_vec(), None)), "{workers}");
        }
    }
}
