use crate::unsynced::UpFail; // update.rs has one too
use crate::*;
use std::io::Read;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::AtomicU64;
use windows::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
use windows::Win32::System::Threading::{OpenThread, THREAD_TERMINATE};
use windows::Win32::System::IO::CancelSynchronousIo;

// ---------- ⇄ menu: a cloud folder's online-only files onto this PC, before going offline ----------
// Explorer's "Always keep on this device" only leaves a mark: not how much is to come, whether it fits, when it is all
// here or what failed. This lists the online-only files of the pane's folder and its subfolders by unsynced.rs' walk,
// asks once with their size, then reads each to its end: the cloud app fills in what is read. A file counts as here only
// once its listing says so. Nothing is written or pinned. Like "Make available offline" in Dropbox and Drive.

pub(crate) const ID_FETCH: usize = 1230; // ⇄ menu; while it runs the same row stops it (1220–1229 are ID_WALL's)
const FETCH_ROOM: u64 = 1 << 30; // left free on the drive, at least
const FETCH_ROW: usize = 5; // failures in a row: the internet or the cloud app, not the files
pub(crate) const FETCH_SMALL: u64 = 16 << 20; // under it most of the wait is for the cloud app's answer, not the line
pub(crate) const FETCH_AT_ONCE: usize = 4; // of the small ones
const FETCH_BUF: usize = 1 << 20;
const FETCH_SHOWN: usize = 3; // the biggest files, named in the question

static FETCHING: AtomicBool = AtomicBool::new(false);
static FETCH_STOP: AtomicBool = AtomicBool::new(false);
static DONE: AtomicU64 = AtomicU64::new(0);
static TOTAL: AtomicU64 = AtomicU64::new(0);
// The threads that read, for fetch_stop. Not in JOBS: they only read, so closing Grids doesn't wait for them.
static READERS: Mutex<Vec<(u32, OwnedHandle)>> = Mutex::new(Vec::new());

fn readers() -> std::sync::MutexGuard<'static, Vec<(u32, OwnedHandle)>> {
    READERS.lock().unwrap_or_else(|e| e.into_inner())
}

// This thread's place in READERS, by its id; dropped, it is off the list and the handle closed.
struct Reader(u32);
impl Reader {
    fn new() -> Option<Reader> {
        let id = unsafe { GetCurrentThreadId() };
        let me = unsafe { OwnedHandle::from_raw_handle(OpenThread(THREAD_TERMINATE, false, id).ok()?.0) };
        readers().push((id, me));
        Some(Reader(id))
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        readers().retain(|r| r.0 != self.0);
    }
}

struct FetchingDone;
impl Drop for FetchingDone {
    fn drop(&mut self) {
        FETCHING.store(false, Ordering::SeqCst);
    }
}

/// (bytes read, of) while files are looked for or downloaded, for the taskbar button and the status line's bar.
pub(crate) fn fetch_progress() -> Option<(u64, u64)> {
    FETCHING.load(Ordering::SeqCst).then(|| (DONE.load(Ordering::Relaxed), TOTAL.load(Ordering::Relaxed)))
}

/// Its Stop row, or Grids closing. Reads waiting for the cloud app are called off too, where the app lets them.
pub(crate) fn fetch_stop() {
    FETCH_STOP.store(true, Ordering::SeqCst);
    for (_, thread) in &*readers() {
        _ = unsafe { CancelSynchronousIo(HANDLE(thread.as_raw_handle())) };
    }
}

#[derive(Debug)]
struct FetchFile {
    path: PathBuf,
    size: u64,
}

#[derive(Debug, Default)]
struct FetchScan {
    plan: Vec<FetchFile>, // smallest first
    walk: CloudWalk,
}

// An empty file has nothing to download.
fn fetch_file(name: &str, attr: u32, size: u64) -> bool {
    cloud_only(attr) && size > 0 && !up_skip(name, attr)
}

unsafe fn fetch_scan(dir: &str, cap: usize, state: StateFn, stop: &dyn Fn() -> bool) -> FetchScan {
    let mut plan = Vec::new();
    let walk = cloud_walk(dir, cap, state, |_| !stop(), |at, files| {
        let online = files.iter().filter(|f| fetch_file(&f.name, f.attr, f.size));
        plan.extend(online.map(|f| FetchFile { path: at.join(&f.name), size: f.size }));
    });
    plan.sort_by(|a, b| a.size.cmp(&b.size).then_with(|| a.path.cmp(&b.path)));
    FetchScan { plan, walk }
}

// None: Windows doesn't say; then it is tried.
fn fits(free: Option<u64>, need: u64) -> bool {
    free.map_or(true, |f| f >= need.saturating_add(FETCH_ROOM))
}

pub(crate) fn free_on(dir: &Path) -> Option<u64> {
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(long_path(&dir.to_string_lossy())), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

// Whether the file is still online-only, by its listing (it isn't opened); None: it is gone.
fn still_online(path: &Path) -> Result<Option<bool>> {
    let mut d = WIN32_FIND_DATAW::default();
    match unsafe { FindFirstFileW(&HSTRING::from(long_path(&path.to_string_lossy())), &mut d) } {
        Ok(find) => {
            _ = unsafe { FindClose(find) };
            Ok(Some(cloud_only(d.dwFileAttributes)))
        }
        Err(e) if [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND].iter().any(|c| c.to_hresult() == e.code()) => Ok(None),
        Err(e) => Err(e),
    }
}

// To its end, thrown away; `each` gets the bytes so far. Ok(false): stopped.
fn read_through(path: &Path, buf: &mut [u8], stop: &dyn Fn() -> bool, each: &mut dyn FnMut(u64)) -> std::io::Result<bool> {
    let mut f = std::fs::File::open(long_path(&path.to_string_lossy()))?;
    let mut n = 0;
    while !stop() {
        match f.read(buf) {
            Ok(0) => return Ok(true),
            Ok(k) => {
                n += k as u64;
                each(n);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(false)
}

#[derive(Debug, Default, PartialEq)]
enum End {
    #[default]
    Whole,
    Stop,
    Space,
    Row, // FETCH_ROW failures in a row
}

#[derive(Debug, Default)]
struct FetchDone {
    files: usize, // read, and their listing says they are here
    bytes: u64,
    gone: usize,
    failed: usize,
    first: String, // the first that failed
    unkept: usize, // read to the end, but still online-only
    left: usize,   // not got to
    end: End,
    row: usize, // failures in a row, so far
    over: u64,  // bytes of every file no longer left, for the bar
}

// How one file went.
enum Got {
    Here,
    Already,    // on this PC before it was read
    Gone(bool), // true: only after it was read
    Unkept,
    Failed,
    Space, // not begun: it doesn't fit
    Stop,
}

impl FetchDone {
    // Counts one file; false: it is still left. Once `end` isn't Whole no more are begun, but those under way still count.
    fn add(&mut self, f: &FetchFile, got: Got) -> bool {
        match got {
            Got::Here => (self.files, self.bytes, self.row) = (self.files + 1, self.bytes + f.size, 0),
            Got::Already => {}
            Got::Gone(read) => (self.gone, self.row) = (self.gone + 1, if read { 0 } else { self.row }),
            Got::Unkept => (self.unkept, self.row) = (self.unkept + 1, 0),
            Got::Failed => {
                if self.failed == 0 {
                    self.first = f.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                }
                (self.failed, self.row) = (self.failed + 1, self.row + 1);
            }
            Got::Space => {
                if self.end == End::Whole {
                    self.end = End::Space;
                }
                return false;
            }
            Got::Stop => {
                self.end = End::Stop;
                return false;
            }
        }
        (self.left, self.over) = (self.left - 1, self.over + f.size);
        if self.row == FETCH_ROW && self.end == End::Whole {
            self.end = End::Row;
        }
        true
    }
}

type Look<'a> = &'a dyn Fn(&Path) -> Result<Option<bool>>;
type ReadFn<'a> = &'a mut dyn FnMut(&Path, &mut dyn FnMut(u64)) -> std::io::Result<bool>;

// One file. `look`: still_online, `room`: whether that many bytes fit, `read`: read_through on it.
fn fetch_one(f: &FetchFile, look: Look, room: &dyn Fn(&Path, u64) -> bool, read: &mut dyn FnMut() -> std::io::Result<bool>, stop: &dyn Fn() -> bool) -> Got {
    // the question may have stood a while: looked at again right before it is opened
    match look(&f.path) {
        Ok(Some(true)) if !room(&f.path, f.size) => return Got::Space, // the rest are no smaller
        Ok(Some(true)) => {}
        Ok(Some(false)) => return Got::Already,
        Ok(None) => return Got::Gone(false),
        Err(_) => return if stop() { Got::Stop } else { Got::Failed },
    }
    match read() {
        Ok(true) => match look(&f.path) {
            Ok(Some(false)) => Got::Here,
            Ok(None) => Got::Gone(true),
            // fetch_stop calls this look off too: whether it was kept isn't known
            Err(_) if stop() => Got::Stop,
            _ => Got::Unkept,
        },
        Err(_) if !stop() => Got::Failed,
        // a read called off by fetch_stop is a stop, not a failure
        Ok(false) | Err(_) => Got::Stop,
    }
}

// One by one, on from where `d` is in the plan. `each`: files over, bytes.
fn fetch_rest(mut d: FetchDone, plan: &[FetchFile], look: Look, room: &dyn Fn(&Path, u64) -> bool, read: ReadFn, stop: &dyn Fn() -> bool, each: &mut dyn FnMut(usize, u64)) -> FetchDone {
    for (k, f) in plan.iter().enumerate().skip(plan.len() - d.left) {
        if stop() {
            d.end = End::Stop;
            break;
        }
        let base = d.over;
        let got = fetch_one(f, look, room, &mut || read(&f.path, &mut |n| each(k, base + n.min(f.size))), stop);
        if d.add(f, got) {
            each(k + 1, d.over);
        }
        if d.end != End::Whole {
            break;
        }
    }
    d
}

// The files under FETCH_SMALL on up to `workers` threads, this one among them, then the big ones one by one: there the
// line is the limit. `enter`: readies a helper thread; None: it takes no file and the others go on.
// shortcut: `room` doesn't count what the other threads are reading, under 4 × 16 MB of the 1 GB kept free; count it if
// either limit grows much.
fn fetch_all(
    plan: &[FetchFile],
    workers: usize,
    enter: &(dyn Fn() -> Option<Reader> + Sync),
    look: &(dyn Fn(&Path) -> Result<Option<bool>> + Sync),
    room: &(dyn Fn(&Path, u64) -> bool + Sync),
    read: &(dyn Fn(&Path, &mut [u8], &mut dyn FnMut(u64)) -> std::io::Result<bool> + Sync),
    stop: &(dyn Fn() -> bool + Sync),
    each: &mut (dyn FnMut(usize, u64) + Send),
) -> FetchDone {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    let small = plan.partition_point(|f| f.size < FETCH_SMALL);
    // what is done, the next file, and `each`: called under the lock, so the bar never goes back
    let at = Mutex::new((FetchDone { left: plan.len(), ..Default::default() }, 0, &mut *each));
    let lock = || at.lock().unwrap_or_else(|e| e.into_inner());
    let work = |buf: &mut [u8]| loop {
        let f = {
            let mut at = lock();
            if at.1 == small || at.0.end != End::Whole {
                break;
            }
            if stop() {
                at.0.end = End::Stop;
                break;
            }
            at.1 += 1;
            &plan[at.1 - 1]
        };
        // caught here: scope would pass a helper's panic on and end the download
        let got = catch_unwind(AssertUnwindSafe(|| fetch_one(f, look, room, &mut || read(&f.path, buf, &mut |_| {}), stop))).unwrap_or(Got::Failed);
        let mut at = lock();
        let (d, _, each) = &mut *at;
        if d.add(f, got) {
            each(plan.len() - d.left, d.over);
        }
    };
    let mut buf = vec![0u8; FETCH_BUF];
    std::thread::scope(|s| {
        for _ in 1..workers.min(small) {
            // one that can't start leaves its share to the others
            _ = std::thread::Builder::new().name("grids-fetch".into()).spawn_scoped(s, || {
                if let Some(_me) = enter() {
                    work(&mut vec![0u8; FETCH_BUF]);
                }
            });
        }
        work(&mut buf);
    });
    let (d, ..) = at.into_inner().unwrap_or_else(|e| e.into_inner());
    if d.end != End::Whole {
        return d;
    }
    fetch_rest(d, plan, look, room, &mut |p, each| read(p, &mut buf, each), stop, each)
}

fn fetch_none_text(dir: &str, gaps: &str, ko: bool) -> String {
    let name = dir_name(dir);
    match (gaps.is_empty(), ko) {
        (true, true) => format!("{name}: 모두 이 PC에 있음"),
        (true, false) => format!("{name}: everything is on this PC"),
        (false, true) => format!("{name}: 내려받을 파일을 못 찾았지만 다 확인하지는 못함{gaps}"),
        (false, false) => format!("{name}: found nothing to download, but not everything was checked{gaps}"),
    }
}

fn fetch_space_text(need: u64, free: u64, ko: bool) -> String {
    let (need, free, room) = (human(need), human(free), human(FETCH_ROOM));
    if ko {
        format!("내려받지 않음: {need}가 필요한데 남은 공간이 {free}임({room}는 비워 둠)")
    } else {
        format!("Not downloaded: {need} needed, {free} free ({room} is kept free)")
    }
}

// `cloud`: the cloud app's name, as on its toolbar button. `gaps`: clash_gaps'.
fn fetch_ask_text(cloud: &str, dir: &str, plan: &[FetchFile], free: Option<u64>, gaps: &str, ko: bool) -> String {
    let what = free_count(plan.len(), plan.iter().map(|f| f.size).sum(), ko);
    let mut t = if ko {
        format!("{cloud}의 온라인 전용 {what}를 이 PC에 내려받을까요?\n\n폴더: {dir} (하위 폴더 포함)")
    } else {
        format!("Download {what} from {cloud} onto this PC?\n\nFolder: {dir} (and its subfolders)")
    };
    if let Some(b) = free {
        t += &if ko { format!("\n드라이브의 남은 공간: {}", human(b)) } else { format!("\nFree on the drive: {}", human(b)) };
    }
    t += if ko { "\n\n가장 큰 파일:" } else { "\n\nThe biggest:" };
    for f in plan.iter().rev().take(FETCH_SHOWN) {
        t += &format!("\n{} ({})", mid_cut(&f.path.file_name().unwrap_or_default().to_string_lossy(), 60), human(f.size));
    }
    t += match ko {
        true => "\n\n그만큼 인터넷 데이터를 씁니다. 도중에 Ctrl+M, {로 멈출 수 있습니다.",
        false => "\n\nThis uses that much internet data. Ctrl+M, { stops it on the way.",
    };
    if let Some(gaps) = gaps.strip_prefix(" · ") {
        t += &if ko { format!("\n\n확인 못 한 것: {gaps}") } else { format!("\n\nNot checked: {gaps}") };
    }
    t
}

fn fetch_doing(pct: u64, k: usize, n: usize, ko: bool) -> String {
    if ko {
        format!("온라인 전용 파일 내려받는 중… {pct}% ({k}/{n}) · Ctrl+M, {{로 중지")
    } else {
        format!("Downloading online-only files… {pct}% ({k}/{n}) · Ctrl+M, {{ stops it")
    }
}

// The result and whether it is a warning. "Open without the internet" only when nothing at all is missing.
fn fetch_done_text(d: &FetchDone, gaps: &str, ko: bool) -> (String, bool) {
    let bad = d.failed > 0 || d.unkept > 0 || matches!(d.end, End::Space | End::Row) || !gaps.is_empty();
    let whole = !bad && d.end == End::Whole;
    let got = free_count(d.files, d.bytes, ko);
    let mut t = match (d.files, whole, ko) {
        (0, true, true) => "모두 이 PC에 있음".to_string(),
        (0, true, false) => "Everything is on this PC".to_string(),
        (0, false, true) => "내려받은 파일 없음".to_string(),
        (0, false, false) => "No file downloaded".to_string(),
        (_, true, true) => format!("내려받음: {got} · 이제 인터넷 없이 열 수 있음"),
        (_, true, false) => format!("Downloaded {got} · they open without the internet now"),
        (_, false, true) => format!("내려받음: {got}"),
        (_, false, false) => format!("Downloaded {got}"),
    };
    t += match (&d.end, ko) {
        (End::Whole, _) => "",
        (End::Stop, true) => " · 멈춤",
        (End::Stop, false) => " · stopped",
        (End::Space, true) => " · 디스크 공간이 모자라 멈춤",
        (End::Space, false) => " · stopped: the drive is nearly full",
        (End::Row, true) => " · 연달아 실패해 멈춤: 인터넷과 클라우드 앱을 확인하세요",
        (End::Row, false) => " · stopped after failures in a row: check the internet and the cloud app",
    };
    let rows = [
        (d.left, "{n} not got to", "남은 파일 {n}개"),
        (d.failed, "{n} failed (e.g. {name})", "못 받은 파일 {n}개(예: {name})"),
        (d.unkept, "{n} read but not kept on this PC", "읽었지만 이 PC에 남지 않은 파일 {n}개"),
        (d.gone, "{n} gone meanwhile", "그사이 없어진 파일 {n}개"),
    ];
    for (n, en, k) in rows.into_iter().filter(|r| r.0 > 0) {
        t += " · ";
        t += &if ko { k } else { en }.replace("{n}", &n.to_string()).replace("{name}", &mid_cut(&d.first, 40));
    }
    (t + gaps, bad)
}

// Live in a cloud folder; while it runs, the same row stops it.
pub(crate) unsafe fn fetch_menu(menu: HMENU, here: &str) {
    let (flags, label) = match fetch_progress() {
        Some((d, t)) => (MF_STRING, tr2(M_FETCH_STOP).replace("{p}", &(d * 100 / t.max(1)).min(99).to_string())),
        None if cloud_root(here).is_some() => (MF_STRING, tr2(M_FETCH).to_string()),
        None => (MF_STRING | MF_GRAYED, tr2(M_FETCH).to_string()),
    };
    _ = AppendMenuW(menu, flags, ID_FETCH, &HSTRING::from(label));
}

// Picked from the ⇄ menu: the folder the pane shows now, looked through and downloaded on a worker thread.
pub(crate) unsafe fn fetch_pick(src: usize) {
    if FETCHING.load(Ordering::SeqCst) {
        fetch_stop();
        return set_note(tr("Stopping the download… a big file may have to finish first", "내려받기를 멈추는 중… 큰 파일은 지금 파일까지 받고 멈출 수 있음").into());
    }
    let dir = app(|a| a.s.paths[src].clone());
    let Some(root) = cloud_root(&dir) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    FETCHING.store(true, Ordering::SeqCst); // set on this thread only
    let done = FetchingDone; // released when the worker ends, or right away if it can't start
    FETCH_STOP.store(false, Ordering::SeqCst);
    DONE.store(0, Ordering::Relaxed);
    TOTAL.store(0, Ordering::Relaxed);
    set_note(tr("Looking for online-only files…", "온라인 전용 파일을 찾는 중…").into());
    let ko = KO.load(Ordering::Relaxed);
    let job = std::thread::Builder::new().spawn(move || {
        let _done = done;
        let _me = Reader::new();
        let said = fetch_work(&dir, &root, ko);
        if said.is_none() || FETCH_STOP.load(Ordering::SeqCst) {
            off_drop(); // cancelled or stopped: no warning, but not finished either
        }
        if let Some((text, bad)) = said {
            if bad {
                _ = MessageBeep(MB_ICONWARNING);
            }
            save_note(text, bad);
        }
    });
    if job.is_err() {
        _ = MessageBeep(MB_ICONWARNING);
    }
}

// Worker thread: the walk, one question, then the reads, all on threads that called up_api: on another one Windows may
// hide the state. The status line's text and whether it is a warning; None: cancelled.
unsafe fn fetch_work(dir: &str, root: &CloudReg, ko: bool) -> Option<(String, bool)> {
    let Some((info, state)) = up_api() else { return Some((up_fail_text(UpFail::Blind, ko).into(), true)) };
    if !synced(info, dir) && !synced(info, &root.path) {
        return Some((up_fail_text(UpFail::Unsupported, ko).into(), true));
    }
    let stop = || FETCH_STOP.load(Ordering::SeqCst);
    let FetchScan { plan, walk } = fetch_scan(dir, UNSYNCED_CAP, state, &stop);
    if stop() {
        return Some((tr("Stopped looking for online-only files", "온라인 전용 파일 찾기를 멈춤").into(), false));
    }
    let gaps = clash_gaps(&walk, ko);
    if plan.is_empty() {
        return Some((fetch_none_text(dir, &gaps, ko), !gaps.is_empty()));
    }
    let (total, free) = (plan.iter().map(|f| f.size).sum::<u64>(), free_on(Path::new(dir)));
    if let Some(b) = free.filter(|_| !fits(free, total)) {
        return Some((fetch_space_text(total, b, ko), true));
    }
    let ask = fetch_ask_text(&root.name, dir, &plan, free, &gaps, ko);
    let yes = ask_do(None, "Grids", &ask, tr("&Yes, download", "내려받기(&Y)"), tr2(NO_CANCEL), false, false);
    // its Stop row works while the question stands
    if stop() {
        return Some((tr("Download stopped before it began", "내려받기를 시작하기 전에 멈춤").into(), false));
    }
    if !yes {
        return None;
    }
    TOTAL.store(total, Ordering::Relaxed);
    // not Busy: for hours it would refuse a sign-out as "copying" and hold the status line's sizes; nothing is written here
    let _awake = CopyRun::new();
    low_mem_priority();
    let (mut shown, mut last) = (Instant::now(), u64::MAX);
    let mut each = |k: usize, bytes: u64| {
        DONE.store(bytes, Ordering::Relaxed);
        let pct = (bytes * 100 / total.max(1)).min(99);
        // at most once a second, and only another percent: each new note is read out by screen readers
        if pct != last && shown.elapsed() >= Duration::from_secs(1) && !stop() {
            save_note(fetch_doing(pct, k, plan.len(), ko), false);
            (shown, last) = (Instant::now(), pct);
        }
    };
    let room = |p: &Path, need: u64| fits(p.parent().and_then(free_on), need);
    let enter = || {
        let me = Reader::new()?;
        low_mem_priority();
        up_api().map(|_| me)
    };
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(FETCH_AT_ONCE));
    let d = fetch_all(&plan, workers, &enter, &still_online, &room, &|p, buf, each| read_through(p, buf, &stop, each), &stop, &mut each);
    if d.files > 0 {
        size_recount(); // the selection's "online-only" part is less now
    }
    Some(fetch_done_text(&d, &gaps, ko))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Storage::FileSystem::SetFileAttributesW;

    const GB: u64 = 1 << 30;

    fn plan(sizes: &[u64]) -> Vec<FetchFile> {
        sizes.iter().enumerate().map(|(k, &size)| FetchFile { path: PathBuf::from(format!(r"C:\c\{k}.mp4")), size }).collect()
    }

    #[test]
    fn fetch_targets() {
        for (name, attr, size, want) in [
            ("a.mp4", 0x40_0420, 5, true),
            ("a.mp4", 0x1020, 5, true),
            ("a.mp4", 0x4_0020, 5, true),
            ("a.mp4", 0x420, 5, false),     // on this PC already
            ("a.mp4", 0x40_0420, 0, false), // nothing in it
            ("sub", 0x40_0410, 5, false),   // a folder
            ("desktop.ini", 0x40_0420, 5, false),
            ("~$a.docx", 0x40_0420, 5, false),
            ("a.TMP", 0x40_0420, 5, false),
        ] {
            assert_eq!(fetch_file(name, attr, size), want, "{name} {attr:#x} {size}");
        }
        // 1 GB stays free, to the byte
        assert!(fits(Some(6 * GB), 5 * GB) && !fits(Some(6 * GB - 1), 5 * GB) && fits(None, 5 * GB));
    }

    fn fetch_run(plan: &[FetchFile], look: Look, room: &dyn Fn(&Path, u64) -> bool, read: ReadFn, stop: &dyn Fn() -> bool, each: &mut dyn FnMut(usize, u64)) -> FetchDone {
        fetch_rest(FetchDone { left: plan.len(), ..Default::default() }, plan, look, room, read, stop, each)
    }

    // Files by their place in the plan: on this PC already, gone, whose read fails, read but still online-only.
    #[test]
    fn fetch_runs() {
        let run = |sizes: &[u64], [here, gone, bad, unkept]: [&[usize]; 4], free: u64, stop_at: usize| {
            let plan = plan(sizes);
            let at = |p: &Path| plan.iter().position(|f| f.path == p).unwrap();
            let read = RefCell::new(here.to_vec());
            let look = |p: &Path| Ok((!gone.contains(&at(p))).then(|| !read.borrow().contains(&at(p))));
            let stop = || read.borrow().len() >= stop_at;
            let mut fake = |p: &Path, each: &mut dyn FnMut(u64)| {
                each(1);
                if bad.contains(&at(p)) {
                    return Err(std::io::ErrorKind::TimedOut.into());
                }
                if !unkept.contains(&at(p)) {
                    read.borrow_mut().push(at(p));
                }
                Ok(true)
            };
            let mut seen = Vec::new();
            let d = fetch_run(&plan, &look, &|_, need| fits(Some(free), need), &mut fake, &stop, &mut |k, b| seen.push((k, b)));
            assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}"); // the bar never goes back
            ((d.files, d.bytes, d.gone, d.failed, d.unkept, d.left), d.end)
        };
        let no = usize::MAX;
        assert_eq!(run(&[1, 2, 3, 4], [&[1], &[2], &[], &[]], 9 * GB, no), ((2, 5, 1, 0, 0, 0), End::Whole));
        assert_eq!(run(&[1; 8], [&[], &[], &[1, 2, 3, 4, 5, 6], &[]], 9 * GB, no), ((1, 1, 0, 5, 0, 2), End::Row));
        // one read but not kept is no failure, and starts the count over
        assert_eq!(run(&[1; 11], [&[], &[], &[0, 1, 2, 3, 5, 6, 7, 8], &[4]], 9 * GB, no), ((2, 2, 0, 8, 1, 0), End::Whole));
        assert_eq!(run(&[1; 7], [&[], &[], &[], &[0, 1, 2, 3, 4, 5, 6]], 9 * GB, no), ((0, 0, 0, 0, 7, 0), End::Whole));
        assert_eq!(run(&[1, GB, 2 * GB], [&[]; 4], 2 * GB, no), ((2, GB + 1, 0, 0, 0, 1), End::Space));
        assert_eq!(run(&[1, 2, 3], [&[]; 4], 9 * GB, 1), ((1, 1, 0, 0, 0, 2), End::Stop));
        // a read that breaks off because of the stop is no failure
        let stop = Cell::new(false);
        let mut cut = |_: &Path, _: &mut dyn FnMut(u64)| {
            stop.set(true);
            Err(std::io::ErrorKind::Other.into())
        };
        let d = fetch_run(&plan(&[1, 2]), &|_| Ok(Some(true)), &|_, _| true, &mut cut, &|| stop.get(), &mut |_, _| {});
        assert_eq!((d.failed, d.left, d.end), (0, 2, End::Stop));
        // the look after a read fails: not kept, unless the stop called it off
        for (stopped, want) in [(true, (0, 0, 1, End::Stop)), (false, (0, 1, 0, End::Whole))] {
            let over = Cell::new(false);
            let look = |_: &Path| if over.get() { Err(E_FAIL.into()) } else { Ok(Some(true)) };
            let mut read = |_: &Path, _: &mut dyn FnMut(u64)| {
                over.set(true);
                Ok(true)
            };
            let d = fetch_run(&plan(&[1]), &look, &|_, _| true, &mut read, &|| stopped && over.get(), &mut |_, _| {});
            assert_eq!((d.failed, d.unkept, d.left, d.end), want);
        }
    }

    // On 1 and 4 threads: each file read once, small ones side by side, big ones alone, the same sums, and what is left
    // right however it ends. `bad`: the files whose read fails, the first of them by a panic.
    #[test]
    fn fetch_small_at_once() {
        let run = |sizes: &[u64], workers: usize, enter: &(dyn Fn() -> Option<Reader> + Sync), bad: std::ops::Range<usize>, free: u64, stop_at: usize| {
            let plan = plan(sizes);
            let at = |p: &Path| p.file_stem().unwrap().to_string_lossy().parse::<usize>().unwrap();
            let reads: Vec<AtomicUsize> = sizes.iter().map(|_| AtomicUsize::new(0)).collect();
            let (begun, now, most) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
            let read = |p: &Path, _: &mut [u8], each: &mut dyn FnMut(u64)| {
                let k = at(p);
                begun.fetch_add(1, Ordering::SeqCst);
                let n = now.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(n, Ordering::SeqCst);
                assert!(n == 1 || sizes[k] < FETCH_SMALL, "{k} isn't alone");
                // in the long plan the first waits for company, so an overlap doesn't hang on the machine's speed
                let t = Instant::now();
                while k == 0 && workers > 1 && sizes.len() > 9 && most.load(Ordering::SeqCst) < 2 && t.elapsed() < Duration::from_secs(5) {
                    std::thread::yield_now();
                }
                each(1);
                now.fetch_sub(1, Ordering::SeqCst);
                if bad.contains(&k) {
                    assert!(k != bad.start, "a read that panics, on purpose");
                    return Err(std::io::ErrorKind::TimedOut.into());
                }
                reads[k].fetch_add(1, Ordering::SeqCst);
                Ok(true)
            };
            let look = |p: &Path| Ok(Some(reads[at(p)].load(Ordering::SeqCst) == 0));
            let stop = || begun.load(Ordering::SeqCst) >= stop_at;
            let mut seen = Vec::new();
            let d = fetch_all(&plan, workers, enter, &look, &|_, need| fits(Some(free), need), &read, &stop, &mut |k, b| seen.push((k, b)));
            assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}"); // the bar never goes back
            assert_eq!(seen.last().map_or(0, |s| s.0), sizes.len() - d.left);
            assert!(reads.iter().all(|n| n.load(Ordering::SeqCst) <= 1)); // never twice
            assert_eq!(d.files, reads.iter().filter(|n| n.load(Ordering::SeqCst) == 1).count());
            assert_eq!(d.files + d.failed + d.left, sizes.len(), "{d:?}");
            (d, most.load(Ordering::SeqCst))
        };
        let no = usize::MAX;
        let mixed = [[1; 40].as_slice(), &[FETCH_SMALL; 3]].concat();
        for workers in [1, 4] {
            let (d, most) = run(&mixed, workers, &Reader::new, 0..0, 9 * GB, no);
            assert_eq!((d.files, d.bytes, d.left, d.end), (43, 40 + 3 * FETCH_SMALL, 0, End::Whole));
            assert_eq!(most > 1, workers > 1, "{most} at once");
            // those under way when the fifth fails are counted too, and no big one is begun
            let (d, _) = run(&mixed, workers, &Reader::new, 0..43, 9 * GB, no);
            assert!((5..5 + workers).contains(&d.failed) && d.first.ends_with(".mp4") && d.end == End::Row, "{d:?}");
            // the failures in a row count on from the small ones to the big ones
            let (d, _) = run(&[1, 1, 1, FETCH_SMALL, FETCH_SMALL, FETCH_SMALL], workers, &Reader::new, 0..6, 9 * GB, no);
            assert_eq!((d.failed, d.left, d.end), (5, 1, End::Row));
            let (d, _) = run(&[1, 1, 2, 3, 4, FETCH_SMALL], workers, &Reader::new, 0..0, GB + 1, no);
            assert_eq!((d.files, d.left, d.end), (2, 4, End::Space));
            let (d, _) = run(&mixed, workers, &Reader::new, 0..0, 9 * GB, 3);
            assert!((3..3 + workers).contains(&d.files) && d.end == End::Stop, "{d:?}");
        }
        // no helper can be readied: this thread reads them all
        let (d, most) = run(&[1; 9], 4, &|| None, 0..0, 9 * GB, no);
        assert_eq!((d.files, d.end, most), (9, End::Whole, 1));
    }

    // fetch_stop reaches a read that waits on another thread, and a thread that ended is off the list.
    #[test]
    fn fetch_stop_reaches_readers() {
        let (mut from, to) = std::io::pipe().unwrap();
        let job = std::thread::spawn(move || {
            let me = Reader::new().unwrap();
            let (id, cut) = (me.0, from.read(&mut [0u8; 1]).is_err());
            drop(me);
            // looked at before the thread ends: after that, Windows may give its id to another test's reader
            assert!(readers().iter().all(|r| r.0 != id));
            cut
        });
        let t = Instant::now();
        // again and again: the read may not have begun at the first
        while !job.is_finished() && t.elapsed() < Duration::from_secs(10) {
            fetch_stop();
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(to); // ends a read that wasn't called off, as Ok(0)
        assert!(job.join().unwrap(), "the read wasn't called off");
    }

    #[test]
    fn fetch_texts() {
        let ok = || FetchDone { files: 128, bytes: 2048, ..Default::default() };
        assert_eq!(fetch_done_text(&ok(), "", true), ("내려받음: 파일 128개(2.0 KB) · 이제 인터넷 없이 열 수 있음".into(), false));
        assert_eq!(fetch_done_text(&ok(), "", false), ("Downloaded 128 files (2.0 KB) · they open without the internet now".into(), false));
        assert_eq!(fetch_done_text(&FetchDone::default(), "", true), ("모두 이 PC에 있음".into(), false));
        let d = FetchDone { failed: 3, first: "영상.mp4".into(), unkept: 1, ..ok() };
        assert_eq!(fetch_done_text(&d, "", true), ("내려받음: 파일 128개(2.0 KB) · 못 받은 파일 3개(예: 영상.mp4) · 읽었지만 이 PC에 남지 않은 파일 1개".into(), true));
        assert_eq!(fetch_done_text(&FetchDone { left: 4, end: End::Stop, ..ok() }, "", true), ("내려받음: 파일 128개(2.0 KB) · 멈춤 · 남은 파일 4개".into(), false));
        // "without the internet" is never said with anything missing or unseen
        let walks = [CloudWalk { unread: 1, ..Default::default() }, CloudWalk { unlisted: 2, ..Default::default() }, CloudWalk { partial: true, ..Default::default() }];
        let ends = [End::Stop, End::Space, End::Row].map(|end| (FetchDone { end, ..ok() }, String::new()));
        for (d, gaps) in walks.iter().map(|w| (ok(), clash_gaps(w, true))).chain(ends) {
            for ko in [false, true] {
                let (t, _) = fetch_done_text(&d, &gaps, ko);
                assert!(!t.contains("without") && !t.contains("인터넷 없이"), "{t}");
            }
            assert!(gaps.is_empty() || fetch_none_text("Docs", &gaps, true).contains("다 확인하지는 못함"), "{gaps}");
        }
        let dir = r"C:\Users\me\OneDrive\Docs";
        assert_eq!(fetch_none_text(dir, "", true), "Docs: 모두 이 PC에 있음");

        let plan = plan(&[1024, 2048, 3072, 4096]);
        let ko = fetch_ask_text("OneDrive", dir, &plan, Some(5 * GB), &clash_gaps(&walks[1], true), true);
        assert_eq!(ask_split(&ko).0, "OneDrive의 온라인 전용 파일 4개(10.0 KB)를 이 PC에 내려받을까요?");
        assert!(ko.contains("\n3.mp4 (4.0 KB)\n2.mp4 (3.0 KB)\n1.mp4 (2.0 KB)\n") && !ko.contains("0.mp4") && ko.contains("남은 공간: 5.0 GB"), "{ko}");
        assert!(ko.ends_with("확인 못 한 것: 이 PC에 목록이 없는 폴더 2개는 안 봄"), "{ko}");
        // the key they name is the menu item's own
        for ko in [false, true] {
            for text in [fetch_doing(37, 48, 128, ko), fetch_ask_text("OneDrive", dir, &plan, None, "", ko)] {
                assert!(text.contains("Ctrl+M, {") && !text.contains("{{"), "{text}");
            }
            for l in [M_FETCH, M_FETCH_STOP] {
                assert!((if ko { l.1 } else { l.0 }).contains("(&{)"), "{l:?}");
            }
        }
    }

    unsafe extern "system" fn in_sync(_: *const WIN32_FIND_DATAW) -> u32 {
        0x9
    }

    // Real files on the test machine, marked offline as cold storage does: listed, read to the end, stopped, gone.
    #[test]
    fn fetch_real_files() {
        let top = std::env::temp_dir().join(format!("grids-fetch-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(top.join("sub")).unwrap();
        let set = |f: &Path, a: u32| unsafe { SetFileAttributesW(&HSTRING::from(f), FILE_FLAGS_AND_ATTRIBUTES(a)) }.unwrap();
        for (f, len, attr) in [("here.txt", 9, 0x20), ("a.txt", 3, 0x1020), ("~$a.docx", 3, 0x1020), (r"sub\b.bin", (1 << 20) + 7, 0x1020)] {
            std::fs::write(top.join(f), vec![7u8; len]).unwrap();
            set(&top.join(f), attr);
        }
        let (a, b) = (top.join("a.txt"), top.join(r"sub\b.bin"));
        if still_online(&a).unwrap() != Some(true) {
            _ = std::fs::remove_dir_all(&top);
            return println!("skipped: this file system doesn't keep the mark");
        }
        let all = unsafe { fetch_scan(&top.to_string_lossy(), UNSYNCED_CAP, in_sync, &|| false) };
        assert_eq!(all.plan.iter().map(|f| f.path.clone()).collect::<Vec<_>>(), [a.clone(), b.clone()], "{all:?}"); // the smaller one first

        let (mut buf, mut got) = (vec![0u8; 1 << 20], Vec::new());
        assert!(read_through(&b, &mut buf, &|| false, &mut |n| got.push(n)).unwrap());
        assert_eq!(got.last(), Some(&((1 << 20) + 7)));
        assert!(!read_through(&b, &mut buf, &|| true, &mut |_| panic!("read on")).unwrap());
        // only the one whose mark is gone after the read counts as here
        let mut read = |p: &Path, each: &mut dyn FnMut(u64)| {
            let r = read_through(p, &mut buf, &|| false, each);
            if p == a {
                set(p, 0x20);
            }
            r
        };
        let d = fetch_run(&all.plan, &still_online, &|_, _| true, &mut read, &|| false, &mut |_, _| {});
        assert_eq!((d.files, d.bytes, d.unkept, d.failed), (1, 3, 1, 0), "{d:?}");
        std::fs::remove_file(&b).unwrap();
        assert!(matches!(still_online(&b), Ok(None)));
        _ = std::fs::remove_dir_all(&top);
    }
}
