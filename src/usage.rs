use crate::*;
use std::collections::BTreeMap;
use std::os::windows::fs::MetadataExt;
use std::sync::atomic::AtomicU64;
use windows::Win32::System::Threading::GetCurrentThreadId;

// ---------- folder usage: Ctrl+Shift+U, or the ⇄ menu ----------
// What takes up the space in a folder (ncdu, WinDirStat, TreeSize): its items biggest first, with a bar and a share
// of the whole, filled in while a worker and its helpers, up to 4 threads, sum the subfolders (usage_walk, by the
// status line's rules). Online-only files take no space on this PC: their size is told apart (cloud), never in the
// order, the bars or the shares. → goes into a folder, ← back up, Enter selects the item in the pane. Nothing is
// changed on disk from here.

pub(crate) const ID_USAGE: usize = 1139; // ⇄ menu
pub(crate) const WM_USAGE: u32 = WM_APP + 57; // to main from the worker: wParam = gen; the rows stay in JOB
const USAGE_MAX: usize = 2000; // rows listed; the smallest of the rest go into one "n more" row
const USAGE_KNOWN: usize = 50_000; // sizes kept; past it only the rows' and those of the folders right in a row
const USAGE_EVERY: Duration = Duration::from_millis(150); // the window is told at most this often while counting
const RH: i32 = 26; // row height at 96 dpi; 16 rows on screen, fewer on a short screen

// bytes: on this PC, cloud: online-only, both so far while a folder is being summed; partial: some part unreadable;
// more > 0: the n smallest items together
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct URow { name: String, folder: bool, bytes: u64, cloud: u64, done: bool, partial: bool, more: usize }

// ---------- pure parts (tested) ----------

/// Biggest first, the same size by what is online-only, then by name (any case); past `max` rows the smallest go
/// into one "n more" row.
pub(crate) fn usage_list(mut rows: Vec<URow>, max: usize) -> Vec<URow> {
    rows.sort_by_cached_key(|r| (std::cmp::Reverse((r.bytes, r.cloud)), r.name.to_lowercase())); // one lower-case name per row
    if rows.len() > max {
        let rest = rows.split_off(max.saturating_sub(1));
        let (done, partial) = (rest.iter().all(|r| r.done), rest.iter().any(|r| r.partial));
        let (bytes, cloud) = (rest.iter().map(|r| r.bytes).sum(), rest.iter().map(|r| r.cloud).sum());
        rows.push(URow { bytes, cloud, done, partial, more: rest.len(), ..Default::default() });
    }
    rows
}

/// Where the row named `name` is now (the selection follows its item when sizes change the order).
pub(crate) fn usage_pick(rows: &[URow], name: &str) -> Option<usize> {
    rows.iter().position(|r| r.more == 0 && r.name == name)
}

/// The share of the whole: "42%", "<1%" for a sliver, "0%" for nothing (or an empty whole).
pub(crate) fn usage_pct(bytes: u64, total: u64) -> String {
    if total == 0 || bytes == 0 { return "0%".into() }
    let p = ((bytes as u128 * 100 + total as u128 / 2) / total as u128).min(100);
    if p == 0 { "<1%".into() } else { format!("{p}%") }
}

/// A bar's length out of `w` px: as long as the biggest row is, at least 1 px for anything over 0 bytes.
pub(crate) fn usage_bar(bytes: u64, max: u64, w: i32) -> i32 {
    if max == 0 || bytes == 0 || w <= 0 { return 0 }
    ((bytes.min(max) as u128 * w as u128 / max as u128) as i32).max(1)
}

/// The whole as one strip of `width` px, a cell (left, right) per size in the order given, `gap` px apart. From the
/// first that would be under `min` px on, all that is left of `total` is one last cell: true when there is one.
pub(crate) fn usage_strip(sizes: impl IntoIterator<Item = u64>, total: u64, width: i32, min: i32, gap: i32) -> (Vec<(i32, i32)>, bool) {
    let (mut cells, mut at, mut sum) = (Vec::new(), 0, 0u64);
    if total == 0 || width <= 0 { return (cells, false) }
    for b in sizes {
        let next = sum.saturating_add(b);
        // room for the last cell is kept until the whole is reached
        let (right, end) = if next >= total { (width, width) } else {
            let end = ((next as u128 * width as u128 / total as u128) as i32).min(width - min);
            (end - gap, end)
        };
        if right - at < min { break }
        cells.push((at, right));
        (at, sum) = (end, next);
    }
    if sum < total { cells.push((at, width)) }
    (cells, sum < total)
}

/// The strip's colours: the picked cell, the one under the mouse, the others, the rest. High contrast never mixes:
/// the highlight, the grey text, and the text colour for both others.
fn strip_inks(p: &Palette, accent: u32, hc: bool) -> [u32; 4] {
    if hc { return [accent, p.sub, p.text, p.text] }
    let base = bar_fill(p, accent, false);
    [0.0, 0.3, 0.55, 0.8].map(|t| blend(base, p.card, t))
}

/// The folder above: "C:\a" -> "C:\", "\\srv\share\a" -> "\\srv\share". None at a drive or share's root.
pub(crate) fn usage_parent(p: &str) -> Option<String> {
    let t = p.trim_end_matches('\\');
    let head = &t[..t.rfind('\\')?];
    if head.len() == 2 && head.ends_with(':') { return Some(format!("{head}\\")) }
    let share_root = t.starts_with(r"\\") && head.get(2..).is_none_or(|h| !h.contains('\\'));
    (!head.is_empty() && !share_root).then(|| head.to_string())
}

pub(crate) fn usage_child(dir: &str, name: &str) -> String {
    if dir.ends_with('\\') { format!("{dir}{name}") } else { format!("{dir}\\{name}") }
}

/// The line over the rows: the total, what is online-only beside it (next to it, so that a cut-off end never takes
/// it), how far the folders are, and whether some part couldn't be read.
pub(crate) fn usage_head(ko: bool, rows: &[URow], done: bool) -> String {
    let dirs = rows.iter().filter(|r| r.folder).count();
    let counted = rows.iter().filter(|r| r.folder && r.done).count();
    let mut t = human(rows.iter().map(|r| r.bytes).sum());
    let cloud: u64 = rows.iter().map(|r| r.cloud).sum();
    if cloud > 0 { t += &if ko { format!(" · 온라인 전용 {} 별도", human(cloud)) } else { format!(" · {} online-only not counted", human(cloud)) } }
    t += &match (done, ko) {
        (true, true) => " · 다 계산함".to_string(),
        (true, false) => " · all counted".to_string(),
        (false, true) => format!(" · 하위 폴더 {counted}/{dirs} 계산됨"),
        (false, false) => format!(" · {counted} of {dirs} folders counted"),
    };
    if rows.iter().any(|r| r.partial) { t += if ko { " · 일부만" } else { " · partial" } }
    t
}

/// A row's note as drawn. "+ online": some of it is on this PC, some online-only (deleting it deletes that too).
fn usage_note(r: &URow, ko: bool) -> &'static str {
    let (en, kor) = match r {
        URow { done: false, .. } => ("calculating…", "계산 중…"),
        URow { partial: true, .. } => ("partial", "일부만"),
        URow { cloud: 0, .. } => ("", ""),
        URow { bytes: 0, .. } => ("online-only", "온라인 전용"),
        _ => ("+ online", "+ 온라인"),
    };
    if ko { kor } else { en }
}

/// A row as a screen reader says it, with the same words and rules as drawn: "Downloads, folder, 12.3 GB, 42%, 2/18".
/// Size and share once known, then the size of what is online-only; "calculating" / "partial" as the row's note; the "n more" row by its count.
pub(crate) fn usage_row_speech(r: &URow, total: u64, k: usize, n: usize, ko: bool) -> String {
    let mut t = match (r.more, ko) {
        (0, _) => r.name.clone(),
        (m, true) => format!("그 밖의 항목 {}개", group_digits(m as u64)),
        (m, false) => format!("{} more items", group_digits(m as u64)),
    };
    if r.more == 0 && r.folder { t += if ko { ", 폴더" } else { ", folder" } }
    if r.done || r.bytes > 0 { t += &format!(", {}, {}", human(r.bytes), usage_pct(r.bytes, total)) }
    if r.cloud > 0 { t += &if ko { format!(", 온라인 전용 {}", human(r.cloud)) } else { format!(", {} online-only", human(r.cloud)) } }
    if !r.done { t += if ko { ", 계산 중" } else { ", calculating" } } else if r.partial { t += if ko { ", 일부만" } else { ", partial" } }
    t + &format!(", {}/{n}", k + 1)
}

/// The folder's own name as read ("C:\" stays "C:", a share's root its share).
pub(crate) fn usage_dir_name(dir: &str) -> &str {
    let t = dir.trim_end_matches('\\');
    t.rsplit('\\').next().filter(|s| !s.is_empty()).unwrap_or(dir)
}

/// The window's name for a reader: the picked row, after the folder and how far the count is when `whole`.
pub(crate) fn usage_list_speech(dir: &str, head: &str, pick: Option<&str>, whole: bool, ko: bool) -> String {
    let what = if ko { "용량 분석" } else { "Folder usage" };
    match pick {
        Some(p) if !whole => p.to_string(),
        Some(p) => format!("{what}, {dir} · {head} · {p}"),
        None => format!("{what}, {dir} · {head}"),
    }
}

/// What the empty list shows while its folder is read: `hung` = its drive or share has stopped answering.
pub(crate) fn usage_reading(hung: bool, ko: bool) -> &'static str {
    match (hung, ko) {
        (false, false) => "Reading…",
        (false, true) => "읽는 중…",
        (true, false) => "This place isn't answering — waiting…",
        (true, true) => "이 위치가 응답하지 않음 — 기다리는 중…",
    }
}

/// What the head says out loud: the total line, or what the empty list shows instead (as drawn).
pub(crate) fn usage_say_head(head: &str, empty: bool, done: bool, failed: bool, hung: bool, ko: bool) -> String {
    let lang = |e: &str, k: &str| if ko { k.to_string() } else { e.to_string() };
    match (failed, empty, done) {
        (true, ..) => lang("Can't read this folder", "이 폴더를 읽을 수 없음"),
        (_, true, true) => lang("Empty folder", "빈 폴더"),
        (_, true, false) => usage_reading(hung, ko).to_string(),
        _ => head.to_string(),
    }
}

/// The folder's place is hung: a worker left behind hangs there, or the one reading it has shown no life for
/// over STUCK_MS (a big folder still being walked beats on every entry, so it never counts).
pub(crate) fn usage_hung(blocked: bool, busy_ms: Option<u64>) -> bool {
    blocked || busy_ms.is_some_and(|t| t > STUCK_MS)
}

/// A file's size as (on this PC, online-only).
fn here_or_cloud(len: u64, online: bool) -> (u64, u64) {
    if online { (0, len) } else { (len, 0) }
}

/// A folder's own items: files with their size, folders to be summed, links and junctions as 0 bytes (not
/// followed, as usage_walk). None: the folder can't be read, or `stop`.
pub(crate) fn usage_entries(dir: &Path, stop: &dyn Fn() -> bool) -> Option<Vec<URow>> {
    let mut rows = Vec::new();
    for e in std::fs::read_dir(dir).ok()? {
        if stop() { return None }
        let e = e.ok()?; // cut off midway (until_err): never shown as the whole folder
        let mut r = URow { name: e.file_name().to_string_lossy().into_owned(), done: true, ..Default::default() };
        match e.file_type() {
            Ok(t) if t.is_dir() => (r.folder, r.done) = (true, false),
            Ok(t) if t.is_file() => match e.metadata() {
                Ok(m) => (r.bytes, r.cloud) = here_or_cloud(m.len(), cloud_only(m.file_attributes())),
                Err(_) => r.partial = true,
            },
            Ok(_) => {}
            Err(_) => r.partial = true,
        }
        rows.push(r);
    }
    Some(rows)
}

// Sizes counted while the window is open: path (lower case, as usage_child makes it) -> (bytes, cloud, partial).
type Known = BTreeMap<String, (u64, u64, bool)>;

/// The folder rows whose size is known already are done.
fn usage_recall(dir: &str, rows: &mut [URow], known: &Known) {
    for r in rows.iter_mut().filter(|r| r.folder) {
        if let Some(&(b, c, p)) = known.get(&usage_child(dir, &r.name).to_lowercase()) {
            (r.bytes, r.cloud, r.done, r.partial) = (b, c, true, p);
        }
    }
}

/// Keeps a deeper folder's size while there is room; one right in a row (`near`) always: → shows it next.
fn usage_keep(known: &mut Known, key: String, bytes: u64, cloud: u64, near: bool, max: usize) {
    if near || known.len() < max { known.insert(key, (bytes, cloud, false)); }
}

// A folder being summed, somewhere in the row `row` (up: None = the row itself). The numbers change only under the
// queue's lock. left: its subfolders not summed yet, and itself until it is read.
struct Dir { up: Option<Arc<Dir>>, path: PathBuf, row: usize, bytes: AtomicU64, cloud: AtomicU64, bad: AtomicUsize, left: AtomicUsize }

impl Dir {
    fn new(up: Option<Arc<Dir>>, path: PathBuf, row: usize) -> Arc<Dir> {
        Arc::new(Dir { up, path, row, bytes: AtomicU64::new(0), cloud: AtomicU64::new(0), bad: AtomicUsize::new(0), left: AtomicUsize::new(1) })
    }
}

// What the threads share. busy: threads reading a folder, which may still add to `todo`.
struct Queue<'a> { todo: Vec<Arc<Dir>>, busy: usize, stopped: bool, rows: &'a mut [URow], note: &'a mut (dyn FnMut(String, u64, u64, bool) + Send), update: &'a mut (dyn FnMut(usize, &URow) + Send) }

impl Queue<'_> {
    // Bytes and unread parts found right in `d`, shown in its row: not done yet, as `d` isn't.
    fn add(&mut self, d: &Dir, bytes: u64, cloud: u64, bad: usize) {
        d.bytes.fetch_add(bytes, Ordering::Relaxed);
        d.cloud.fetch_add(cloud, Ordering::Relaxed);
        d.bad.fetch_add(bad, Ordering::Relaxed);
        let r = &mut self.rows[d.row];
        r.bytes += bytes;
        r.cloud += cloud;
        r.partial |= bad > 0;
        (self.update)(d.row, r);
    }

    // `d` is read: its subfolders come next (the last one first). A folder with nothing left goes into the one above.
    fn read(&mut self, d: Arc<Dir>, subs: Vec<PathBuf>) {
        d.left.fetch_add(subs.len(), Ordering::Relaxed);
        self.todo.extend(subs.into_iter().map(|p| Dir::new(Some(d.clone()), p, d.row)));
        let mut at = Some(d);
        while let Some(d) = at.filter(|d| d.left.fetch_sub(1, Ordering::Relaxed) == 1) {
            let (bytes, cloud, bad) = (d.bytes.load(Ordering::Relaxed), d.cloud.load(Ordering::Relaxed), d.bad.load(Ordering::Relaxed));
            if let Some(up) = &d.up {
                if bad == 0 { (self.note)(known_key(&d.path), bytes, cloud, up.up.is_none()) }
                up.bytes.fetch_add(bytes, Ordering::Relaxed);
                up.cloud.fetch_add(cloud, Ordering::Relaxed);
                up.bad.fetch_add(bad, Ordering::Relaxed);
            } else {
                self.end(d.row);
            }
            at = d.up.clone();
        }
    }

    fn end(&mut self, row: usize) {
        let r = &mut self.rows[row];
        r.done = true;
        (self.update)(row, r);
    }
}

struct Fill<'a> { q: Mutex<Queue<'a>>, wake: Condvar, stop: &'a (dyn Fn() -> bool + Sync), paused: &'a (dyn Fn() -> bool + Sync), known: &'a (dyn Fn(&str) -> Option<(u64, u64, bool)> + Sync) }

impl<'a> Fill<'a> {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue<'a>> {
        self.q.lock().unwrap_or_else(|e| e.into_inner())
    }
}

// A thread is through with its folder, by a panic too: the waiting ones look again.
struct Leave<'a, 'b>(&'a Fill<'b>);

impl Drop for Leave<'_, '_> {
    fn drop(&mut self) {
        self.0.lock().busy -= 1;
        self.0.wake.notify_all();
    }
}

fn known_key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

/// One thread of usage_fill: reads folders until none is left, by dir_bytes_cloud's rules (links and junctions not
/// followed, `stop` and `paused` looked at before each folder and entry). No lock is held across a file system call,
/// and a thread waiting for work never calls `stop`: that look is the sign of life of the ones reading.
fn usage_walk(f: &Fill) {
    let mut q = f.lock();
    while !q.stopped {
        if let Some(d) = q.todo.pop() {
            q.busy += 1;
            drop(q);
            let leave = Leave(f);
            if !usage_read(f, d) { f.lock().stopped = true }
            drop(leave);
            q = f.lock();
        } else if q.busy > 0 {
            q = f.wake.wait(q).unwrap_or_else(|e| e.into_inner());
        } else {
            return;
        }
    }
}

// Reads one folder to its end before its subfolders are taken: no handle stays open per level. False: stopped.
fn usage_read(f: &Fill, d: Arc<Dir>) -> bool {
    let go = || {
        while (f.paused)() && !(f.stop)() {
            std::thread::sleep(Duration::from_millis(100));
        }
        !(f.stop)()
    };
    if !go() { return false }
    let (mut sum, mut cloud, mut bad, mut n, mut last, mut subs) = (0u64, 0u64, 0usize, 0usize, Instant::now(), Vec::new()); // bad: parts not read
    // a row may be gone, or a file by now
    let row = d.up.is_none().then(|| std::fs::symlink_metadata(&d.path));
    match row {
        Some(Err(_)) => bad += 1,
        Some(Ok(m)) if !m.is_dir() => {
            if m.is_file() { (sum, cloud) = here_or_cloud(m.len(), held_cloud_only(m.file_attributes())) }
        }
        _ => match std::fs::read_dir(&d.path) {
            Err(_) => bad += 1,
            Ok(rd) => {
                for e in rd {
                    if !go() { return false }
                    let Ok(e) = e else {
                        bad += 1;
                        break; // as until_err
                    };
                    match e.file_type() {
                        Ok(t) if t.is_dir() => subs.push(e.path()),
                        Ok(t) if t.is_file() => match e.metadata() {
                            Ok(m) => {
                                let (b, c) = here_or_cloud(m.len(), cloud_only(m.file_attributes()));
                                sum += b;
                                cloud += c;
                            }
                            Err(_) => bad += 1,
                        },
                        Ok(_) => {} // a link or junction
                        Err(_) => bad += 1,
                    }
                    n += 1;
                    if n % 2000 == 0 || last.elapsed().as_millis() >= 200 {
                        f.lock().add(&d, std::mem::take(&mut sum), std::mem::take(&mut cloud), std::mem::take(&mut bad));
                        last = Instant::now();
                    }
                }
            }
        },
    }
    let mut q = f.lock();
    subs.retain(|p| {
        let Some((b, c, partial)) = (f.known)(&known_key(p)) else { return true };
        sum += b;
        cloud += c;
        bad += partial as usize;
        false
    });
    q.add(&d, sum, cloud, bad);
    q.read(d, subs);
    true
}

/// Sums the folder rows not done yet on up to `workers` threads, this one among them, which share out the folders
/// under all rows; `update(k, row)` as each row goes. Each folder below a row read whole goes to
/// `note(key, bytes, cloud, right in the row)` as it ends; one that `known` has is added without reading it. The three are
/// called one at a time. False: `stop` turned true.
fn usage_fill(dir: &str, rows: &mut [URow], workers: usize, stop: &(dyn Fn() -> bool + Sync), paused: &(dyn Fn() -> bool + Sync), known: &(dyn Fn(&str) -> Option<(u64, u64, bool)> + Sync), note: &mut (dyn FnMut(String, u64, u64, bool) + Send), update: &mut (dyn FnMut(usize, &URow) + Send)) -> bool {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    // the last is taken first: the rows go from the top
    let todo: Vec<Arc<Dir>> = (0..rows.len()).rev().filter(|&k| rows[k].folder && !rows[k].done).map(|k| Dir::new(None, usage_child(dir, &rows[k].name).into(), k)).collect();
    if todo.is_empty() { return true }
    let f = Fill { q: Mutex::new(Queue { todo, busy: 0, stopped: false, rows, note, update }), wake: Condvar::new(), stop, paused, known };
    // a folder that trips its reader is given up (its row ends below), the thread goes on with the next
    let work = || while catch_unwind(AssertUnwindSafe(|| usage_walk(&f))).is_err() {};
    std::thread::scope(|s| {
        for _ in 1..workers {
            // one that can't start leaves its share to the others
            _ = std::thread::Builder::new().name("grids-usage".into()).spawn_scoped(s, work);
        }
        work();
    });
    let mut q = f.lock();
    if q.stopped { return false }
    for k in 0..q.rows.len() {
        if !q.rows[k].done {
            q.rows[k].partial = true;
            q.end(k);
        }
    }
    true
}

// ---------- the worker ----------

// known: the rows summed while the window is open and the folders under them; told: the last WM_USAGE sent
struct UsageJob { gen: usize, dir: String, main: usize, rows: Vec<URow>, done: bool, failed: bool, known: Known, told: Option<Instant> }

static JOB: Mutex<UsageJob> = Mutex::new(UsageJob { gen: 0, dir: String::new(), main: 0, rows: Vec::new(), done: false, failed: false, known: BTreeMap::new(), told: None });
static WAKE: Condvar = Condvar::new();
static GEN: AtomicUsize = AtomicUsize::new(0); // JOB.gen, read without the lock
static POSTED: AtomicBool = AtomicBool::new(false); // a WM_USAGE is on its way: no need for another
static HUNG: AtomicBool = AtomicBool::new(false); // the folder's place isn't answering, as last seen by relay_tick

fn job() -> std::sync::MutexGuard<'static, UsageJob> {
    JOB.lock().unwrap_or_else(|e| e.into_inner())
}

// A new folder for the worker (None: stop, and forget the sizes). Returns its gen.
fn usage_start(dir: Option<&str>, main: HWND) -> usize {
    let gen = {
        let mut j = job();
        j.gen += 1;
        (j.dir, j.main, j.done, j.failed) = (dir.unwrap_or_default().to_string(), main.0 as usize, false, false);
        j.rows.clear();
        GEN.store(j.gen, Ordering::Relaxed);
        if dir.is_none() {
            j.known.clear();
        }
        j.gen
    };
    // the job's lock is let go first: a fresh worker's first look is at the job
    if let Some(d) = dir {
        USAGE_RELAY.ensure(Some(vol_key(d)), usage_worker);
        WAKE.notify_one();
    }
    gen
}

// The volume of the folder still being read or summed (relay_tick: a fresh worker past one stuck elsewhere).
pub(crate) fn usage_waiting() -> Option<Vol> {
    let j = job();
    (!j.dir.is_empty() && !j.done).then(|| vol_key(&j.dir))
}

// relay_tick: the window is told once its folder's place stops (or starts again) answering.
pub(crate) unsafe fn usage_hung_tick(hung: bool) {
    if HUNG.swap(hung, Ordering::Relaxed) == hung { return }
    let h = usage_hwnd();
    if h.0.is_null() { return }
    usage_tell(false, ui(|u| u.whole)); // quietly, the name as it stood (a row the keys picked stays alone)
    _ = InvalidateRect(Some(h), None, false);
}

// Changes the job if it is still `gen`'s and `me` still takes the requests (a worker left behind posts nothing),
// then tells the main window: once until it has looked, and while counting (not `now`) at most every USAGE_EVERY,
// so thousands of small folders don't flood it (input and painting go first).
fn publish(me: usize, gen: usize, now: bool, f: impl FnOnce(&mut UsageJob)) {
    let main = {
        let mut j = job();
        if j.gen != gen || !USAGE_RELAY.alive(me) { return }
        f(&mut j);
        if !(now || j.told.is_none_or(|t| t.elapsed() >= USAGE_EVERY)) || POSTED.swap(true, Ordering::Relaxed) { return }
        j.told = Some(Instant::now());
        j.main
    };
    if unsafe { PostMessageW(Some(HWND(main as _)), WM_USAGE, WPARAM(gen), LPARAM(0)) }.is_err() {
        POSTED.store(false, Ordering::Relaxed); // not on its way after all: the next change tries again
    }
}

// Lives until the process ends, or until USAGE_RELAY leaves it behind on a dead share (then it posts nothing and
// ends once its call and its helpers' return). The lock is never held across file system calls. Stuck = no stop()
// look by any of its threads (one per entry, also while a copy pauses the walk) for STUCK_MS.
pub(crate) fn usage_worker(me: usize) {
    let mut seen = 0;
    loop {
        let (gen, dir) = {
            let mut j = job();
            while j.dir.is_empty() || j.gen == seen || USAGE_RELAY.blocked(&vol_key(&j.dir)) {
                j = WAKE.wait(j).unwrap_or_else(|e| e.into_inner());
            }
            (j.gen, j.dir.clone())
        };
        seen = gen;
        let vol = vol_key(&dir);
        USAGE_RELAY.busy(me, vol.clone());
        let stop = || !USAGE_RELAY.alive(me) || GEN.load(Ordering::Relaxed) != gen;
        let Some(mut rows) = usage_entries(Path::new(&dir), &stop) else {
            if !USAGE_RELAY.done(me, &vol) {
                wake_owner(&JOB, &WAKE);
                return;
            }
            publish(me, gen, true, |j| (j.done, j.failed) = (true, true));
            continue;
        };
        let key = |name: &str| usage_child(&dir, name).to_lowercase();
        usage_recall(&dir, &mut rows, &job().known);
        publish(me, gen, true, |j| j.rows = rows.clone());
        // a copy only pauses the walk (usage_walk), as for the status line's folder size
        let paused = || COPYING.load(Ordering::Relaxed) > 0;
        let mut update = |k: usize, now: &URow| {
            let (b, c, done, p) = (now.bytes, now.cloud, now.done, now.partial);
            // shared with the status line, whose sizes include what is online-only; outside the job's lock; right even
            // if another folder was opened meanwhile
            if done { size_memo().put(&usage_child(&dir, &now.name), b + c, p) }
            publish(me, gen, false, |j| {
                if let Some(r) = j.rows.get_mut(k) { (r.bytes, r.cloud, r.done, r.partial) = (b, c, done, p) }
                if done { j.known.insert(key(&now.name), (b, c, p)); }
            })
        };
        let known = |k: &str| job().known.get(k).copied();
        // publish's check: a folder ending late must not come back once the window closed and forgot the sizes.
        // No row changed, so the window isn't told.
        let mut note = |k, b, c, near| {
            let mut j = job();
            if j.gen == gen && USAGE_RELAY.alive(me) { usage_keep(&mut j.known, k, b, c, near, USAGE_KNOWN) }
        };
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
        let filled = usage_fill(&dir, &mut rows, workers, &stop, &paused, &known, &mut note, &mut update);
        if !USAGE_RELAY.done(me, &vol) {
            wake_owner(&JOB, &WAKE);
            return;
        }
        if filled {
            publish(me, gen, true, |j| j.done = true);
        }
    }
}

// ---------- the window ----------

// prev: focus before it opened (Esc goes back there); want: the row to select once the rows come (the folder ←
// came up from); list: sorted, as shown; rows: rows on screen; said: the name a screen reader was last given
// (a new folder starts without one, so it is named again); whole: the name keeps the folder and its total first
// (set once they were read out, until a key or a click picks a row; a new folder starts without it); mouse: where it
// is over the window (what is under it is asked at each paint, so scrolling and sorting need no second look)
#[derive(Default)]
struct UsageUi { h: HWND, prev: HWND, pane: usize, gen: usize, dir: String, want: Option<String>, list: Vec<URow>, head: String, max: u64, total: u64, done: bool, failed: bool, sel: Option<usize>, top: usize, rows: usize, w: i32, wheel: i32, said: Option<String>, whole: bool, mouse: Option<(i32, i32)> }

impl UsageUi {
    // The strip's cells, from its left end: cell k is row k's; the last may be the rest (usage_strip), which always
    // takes the "n more" row.
    fn strip(&self, g: &Geo, dpi: i32) -> (Vec<(i32, i32)>, bool) {
        usage_strip(self.list.iter().filter(|r| r.more == 0).map(|r| r.bytes), self.total, g.strip.right - g.strip.left, 3 * dpi / 96, 1)
    }

    // The row at a point: one on screen, or the one whose cell of the strip it is (the rest: the first in it).
    fn at(&self, g: &Geo, dpi: i32, (x, y): (i32, i32)) -> Option<usize> {
        let k = if inside(g.strip, x, y) { self.strip(g, dpi).0.iter().rposition(|c| x - g.strip.left >= c.0) } else {
            g.rows.iter().position(|r| inside(*r, x, y)).map(|j| self.top + j)
        };
        k.filter(|&k| k < self.list.len())
    }
}

thread_local! {
    static UI: RefCell<UsageUi> = RefCell::new(UsageUi::default());
}

// Same rule as app(): no Win32 call that can come back into usage_proc while inside.
fn ui<R>(f: impl FnOnce(&mut UsageUi) -> R) -> R {
    UI.with(|u| f(&mut u.borrow_mut()))
}

pub(crate) fn usage_hwnd() -> HWND {
    ui(|u| u.h)
}

// The folder the open usage window is still summing (none when closed or done).
pub(crate) fn usage_summing() -> Option<String> {
    ui(|u| (!u.h.0.is_null() && !u.done && !u.failed).then(|| u.dir.clone()))
}

struct Geo { h: i32, head: RECT, strip: RECT, rows: Vec<RECT>, foot: RECT }

fn geo(dpi: i32, n: usize, w: i32) -> Geo {
    let s = |v: i32| v * dpi / 96;
    let (pad, rh) = (s(6), s(RH));
    let head = RECT { left: pad, top: pad, right: w - pad, bottom: pad + s(30) };
    let strip = RECT { left: pad + s(8), top: head.bottom + s(2), right: w - pad - s(8), bottom: head.bottom + s(12) };
    let top = strip.bottom + s(8);
    let rows = (0..n as i32).map(|k| RECT { left: pad, top: top + k * rh, right: w - pad, bottom: top + (k + 1) * rh }).collect();
    let foot = RECT { left: pad, top: top + n as i32 * rh + s(2), right: w - pad, bottom: top + n as i32 * rh + s(26) };
    Geo { h: foot.bottom + pad, head, strip, rows, foot }
}

// A row's cells: icon, name, note (usage_note), size, share, bar.
fn cells(r: RECT, dpi: i32) -> [RECT; 6] {
    let s = |v: i32| v * dpi / 96;
    let cell = |l: i32, rt: i32| RECT { left: l, right: rt, ..r };
    let bar = cell(r.right - s(148), r.right - s(8));
    let pct = cell(bar.left - s(52), bar.left - s(8));
    let size = cell(pct.left - s(86), pct.left - s(6));
    let note = cell(size.left - s(78), size.left - s(6));
    let icon = RECT { left: r.left + s(8), top: r.top + (r.bottom - r.top - s(16)) / 2, right: r.left + s(24), bottom: 0 };
    [icon, cell(icon.right + s(8), note.left - s(6)), note, size, pct, bar]
}

// Where a11y_caret goes: from the start of the picked row's name. None: nothing picked, or scrolled out of view.
fn usage_caret(g: &Geo, sel: Option<usize>, top: usize, dpi: i32) -> Option<RECT> {
    let row = *g.rows.get(sel?.checked_sub(top)?)?;
    Some(RECT { left: cells(row, dpi)[1].left, ..row })
}

unsafe fn usage_place_caret(h: HWND) {
    let dpi = app(|a| a.dpi);
    let at = ui(|u| usage_caret(&geo(dpi, u.rows, u.w), u.sel, u.top, dpi));
    a11y_caret(h, at);
}

pub(crate) unsafe fn open_usage(i: usize) {
    let path = app(|a| a.s.paths[i].clone());
    if !is_fs(&path) {
        warn(tr("Folder usage works in a folder on a disk or a share", "용량 분석은 디스크나 공유 폴더에서만 쓸 수 있음").into());
        return;
    }
    let prev = GetFocus();
    usage_close(false);
    let (main, dpi, pane) = app(|a| (a.main, a.dpi, a.panes[i].as_ref().map(|p| p.hwnd)));
    let mut rc = RECT::default();
    _ = GetWindowRect(pane.unwrap_or(main), &mut rc);
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    _ = GetMonitorInfoW(MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST), &mut mi);
    let work = mi.rcWork;
    let w = (760 * dpi / 96).min(work.right - work.left - 12 * dpi / 96).max(560 * dpi / 96);
    let rows = ((work.bottom - work.top - geo(dpi, 0, w).h - 24 * dpi / 96) / (RH * dpi / 96)).clamp(3, 16) as usize;
    let gh = geo(dpi, rows, w).h;
    let (cx, cy) = ((rc.left + rc.right - w) / 2, (rc.top + rc.bottom - gh) / 2);
    let at = fit(RECT { left: cx, top: cy, right: cx + w, bottom: cy + gh }, work);
    // hidden until a screen reader has its role, name and keys, so the first thing it reads is the list
    let style = WS_POPUP;
    let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, w!("GridsUsage"), w!(""), style, at.left, at.top, w, gh, Some(main), None, None, None) else { return };
    popup_chrome(h);
    ui(|u| *u = UsageUi { h, prev, pane: i, rows, w, ..Default::default() });
    a11y_role(h, ROLE_SYSTEM_LIST);
    let keys_help = tr(
        "↑/↓, PgUp/PgDn, Home/End to pick, → into a folder, ← up, Enter: select it in the pane, Ctrl+Enter: open the folder, Esc: close",
        "↑/↓·PgUp/PgDn·Home/End로 고르기, → 폴더 안으로, ← 위로, Enter: 패널에서 선택, Ctrl+Enter: 폴더 열기, Esc: 닫기",
    );
    a11y_desc(h, Some(keys_help));
    usage_go(path, None);
    _ = ShowWindow(h, SW_SHOW);
    _ = SetFocus(Some(h)); // usage_key takes only the keys sent to it
}

// Shows `dir` (sizes known from this window come back at once), selecting `want` when it is there.
unsafe fn usage_go(dir: String, want: Option<String>) {
    let (h, main) = (ui(|u| u.h), app(|a| a.main));
    let gen = usage_start(Some(&dir), main);
    HUNG.store(false, Ordering::Relaxed); // the last folder's place: relay_tick looks at this one's next
    ui(|u| *u = UsageUi { gen, dir, want, h: u.h, prev: u.prev, pane: u.pane, rows: u.rows, w: u.w, mouse: u.mouse, ..Default::default() });
    usage_tell(false, true); // quietly "Folder usage, <folder> · Reading…": the last folder's name doesn't linger
    usage_place_caret(h); // no row yet: off until usage_msg brings some
    _ = InvalidateRect(Some(h), None, false);
}

// Names the window after its picked row (with the folder and its total first when `whole`); said out loud only
// when `say`. Unchanged and quiet: nothing to do. Outside ui() and app(): the reader may call straight back in.
unsafe fn usage_tell(say: bool, whole: bool) {
    let ko = KO.load(Ordering::Relaxed);
    let (h, speech, new) = ui(|u| {
        let n = u.list.len();
        let pick = u.sel.and_then(|k| u.list.get(k).map(|r| usage_row_speech(r, u.total, k, n, ko)));
        let head = usage_say_head(&u.head, u.list.is_empty(), u.done, u.failed, HUNG.load(Ordering::Relaxed), ko);
        let speech = usage_list_speech(usage_dir_name(&u.dir), &head, pick.as_deref(), whole, ko);
        let new = u.said.as_ref() != Some(&speech);
        if new {
            u.said = Some(speech.clone());
        }
        (u.h, speech, new)
    });
    if !h.0.is_null() && (say || new) {
        a11y_say(h, &speech, say);
    }
}

// WM_USAGE on the main window: the worker's rows, sorted again; the selection stays on its item.
pub(crate) unsafe fn usage_msg() {
    POSTED.store(false, Ordering::Relaxed);
    let (h, gen) = ui(|u| (u.h, u.gen));
    let snap = {
        let j = job();
        (j.gen == gen && !h.0.is_null()).then(|| (j.rows.clone(), j.done, j.failed))
    };
    let Some((raw, done, failed)) = snap else { return };
    let head = if failed { tr("Can't read this folder", "이 폴더를 읽을 수 없음").to_string() } else { usage_head(KO.load(Ordering::Relaxed), &raw, done) };
    let total = raw.iter().map(|r| r.bytes).sum();
    let list = usage_list(raw, USAGE_MAX);
    // read out only when the rows first come or the count ends (together: once; an empty folder only ends), never
    // every USAGE_EVERY while counting: then the name just keeps up quietly
    let (say, whole, moved) = ui(|u| {
        let say = (u.list.is_empty() && !list.is_empty()) || (!u.done && done);
        // what was read out stays whole while the counts come in: a reader that takes the name late still gets
        // the folder and its total, not just the row
        u.whole |= say;
        // the item selected before (the "n more" row as "")
        let keep = u.want.take().or_else(|| u.sel.and_then(|k| u.list.get(k)).map(|r| if r.more > 0 { String::new() } else { r.name.clone() }));
        let sel = match keep {
            Some(n) if n.is_empty() => list.len().checked_sub(1).filter(|&k| list[k].more > 0),
            Some(n) => usage_pick(&list, &n),
            None => None,
        };
        let was = u.sel;
        u.sel = sel.or((!list.is_empty()).then_some(0));
        u.max = list.iter().map(|r| r.bytes).max().unwrap_or(0);
        (u.list, u.head, u.total, u.done, u.failed) = (list, head, total, done, failed);
        // only when the selected row moved: a list scrolled with the wheel stays put while the counts come in
        if u.sel != was {
            u.top = u.sel.map_or(0, |k| ev_scroll(u.top, k, u.rows));
        }
        (say, u.whole, u.sel != was)
    });
    usage_tell(say, whole);
    if moved {
        usage_place_caret(h); // not at every count: after a wheel scroll it would pull Magnifier back
    }
    _ = InvalidateRect(Some(h), None, false);
}

pub(crate) unsafe fn usage_close(back: bool) {
    let (h, prev, pane) = ui(|u| (u.h, u.prev, u.pane));
    if h.0.is_null() { return }
    _ = DestroyWindow(h);
    if back && !prev.0.is_null() && IsWindow(Some(prev)).as_bool() && IsWindowVisible(prev).as_bool() {
        _ = SetFocus(Some(prev));
    } else if back {
        focus_view(pane.min(app(|a| a.s.panes()) - 1));
    }
}

// A click anywhere else in Grids closes it (another app may take the focus meanwhile: the counts go on).
pub(crate) unsafe fn usage_click_away(at: HWND) {
    if ui(|u| !u.h.0.is_null() && at != u.h) { usage_close(false) }
}

// The row the keys moved to is read out (not again when held at an end of the list).
unsafe fn usage_move(d: i32) {
    let (h, moved) = ui(|u| {
        let was = u.sel;
        u.sel = ev_step(u.sel, u.list.len(), d);
        u.top = u.sel.map_or(u.top, |k| ev_scroll(u.top, k, u.rows));
        let moved = u.sel != was;
        if moved {
            u.whole = false;
        }
        (u.h, moved)
    });
    if moved {
        usage_tell(true, false);
    }
    usage_place_caret(h);
    _ = InvalidateRect(Some(h), None, false);
}

fn picked() -> Option<URow> {
    ui(|u| u.sel.and_then(|k| u.list.get(k).cloned()).filter(|r| r.more == 0))
}

// → / double-click: into the selected folder.
unsafe fn usage_into() {
    match picked() {
        Some(r) if r.folder => usage_go(usage_child(&ui(|u| u.dir.clone()), &r.name), None),
        _ => _ = MessageBeep(MB_ICONWARNING),
    }
}

// ← / Backspace: the folder above (also above the one it opened at), with the one just left selected.
unsafe fn usage_back() {
    let dir = ui(|u| u.dir.clone());
    match usage_parent(&dir) {
        Some(up) => usage_go(up, dir.trim_end_matches('\\').rsplit('\\').next().map(str::to_string)),
        None => _ = MessageBeep(MB_ICONWARNING),
    }
}

// Enter: the pane shows the item selected (in its folder, once it shows: TIMER_EV_SELECT); Ctrl+Enter opens a folder.
unsafe fn usage_show(open: bool) {
    let Some(r) = picked() else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let (dir, pane) = ui(|u| (u.dir.clone(), u.pane));
    let i = app(|a| if pane < a.s.panes() { pane } else { a.s.active });
    usage_close(false);
    let (to, name) = if open && r.folder { (usage_child(&dir, &r.name), None) } else { (dir, Some(r.name)) };
    show_in_pane(i, to, name);
}

// Every key while it has the focus is its own (no Ctrl+W, Alt+← … on the pane behind). Alt keys go to the window
// itself, still not to the pane: Alt+F4 closes it.
pub(crate) unsafe fn usage_key(m: &MSG) -> Option<bool> {
    let (h, page) = ui(|u| (u.h, u.rows as i32));
    if h.0.is_null() || m.hwnd != h { return None }
    if m.message == WM_SYSKEYDOWN || m.message == WM_SYSKEYUP { return Some(false) }
    match VIRTUAL_KEY(m.wParam.0 as u16) {
        VK_ESCAPE => usage_close(true),
        VK_UP => usage_move(-1),
        VK_DOWN => usage_move(1),
        VK_PRIOR => usage_move(-page),
        VK_NEXT => usage_move(page),
        VK_HOME => usage_move(-(USAGE_MAX as i32)),
        VK_END => usage_move(USAGE_MAX as i32),
        VK_RIGHT => usage_into(),
        VK_LEFT | VK_BACK => usage_back(),
        VK_RETURN => {
            app(|a| a.held = Some(VK_RETURN.0)); // its repeats must not open the item in the list after
            usage_show(GetKeyState(VK_CONTROL.0 as i32) < 0);
        }
        _ => {}
    }
    Some(true)
}

unsafe fn paint_usage(h: HWND) {
    let (dpi, font, small, accent) = app(|a| (a.dpi, a.font, a.small_font, a.s.accent_now()));
    let (n, w, top, sel, len) = ui(|u| (u.rows, u.w, u.top, u.sel, u.list.len()));
    let g = geo(dpi, n, w);
    let (dir, head, rows, max, total, done, failed) =
        ui(|u| (u.dir.clone(), u.head.clone(), u.list[top.min(len)..(top + n).min(len)].to_vec(), u.max, u.total, u.done, u.failed));
    let ((cells_x, rest), hot) = ui(|u| (u.strip(&g, dpi), u.mouse.and_then(|m| u.at(&g, dpi, m))));
    let (ilist, p, s) = (small_ilist(), pal(), |v: i32| v * dpi / 96);
    buffered(h, |dc, rc| {
        fill(dc, rc, p.card);
        frame(dc, rc, 1, p.line);
        // as wide as its text needs, with room left for the path
        let head_w = if head.is_empty() { 0 } else { text_w(dc, &head, small) }; // never an empty text to GDI
        let sum_w = (head_w + s(16)).min(g.head.right - g.head.left - s(140)).max(s(300));
        text(dc, RECT { left: g.head.left + s(8), right: g.head.right - sum_w, ..g.head }, &dir, font, p.text, DT_LEFT | DT_PATH_ELLIPSIS);
        text(dc, RECT { left: g.head.right - sum_w + s(8), right: g.head.right - s(8), ..g.head }, &head, small, p.sub, DT_RIGHT);
        // the whole, shared out: the picked row's cell and the one under the mouse stand out
        if cells_x.is_empty() { round_fill(dc, g.strip, s(3), p.line, p.card) }
        let (inks, last) = (strip_inks(&p, accent, hc_colors().is_some()), cells_x.len().saturating_sub(1));
        let cell_of = |k: Option<usize>| if rest { k.map(|k| k.min(last)) } else { k };
        for (k, &(l, r)) in cells_x.iter().enumerate() {
            let ink = inks[if cell_of(sel) == Some(k) { 0 } else if cell_of(hot) == Some(k) { 1 } else if rest && k == last { 3 } else { 2 }];
            let (c, half) = (RECT { left: g.strip.left + l, right: g.strip.left + r, ..g.strip }, (r - l) / 2);
            round_fill(dc, c, s(3), ink, p.card);
            // only the strip's own ends stay round
            if k > 0 { fill(dc, RECT { right: c.right - half, ..c }, ink) }
            if k < last { fill(dc, RECT { left: c.left + half, ..c }, ink) }
        }
        fill(dc, RECT { top: g.strip.bottom + s(5), bottom: g.strip.bottom + s(6), ..g.head }, p.line);
        if rows.is_empty() {
            let msg = if failed { tr("Can't read this folder", "이 폴더를 읽을 수 없음") } else if done { tr("Empty folder", "빈 폴더") } else { usage_reading(HUNG.load(Ordering::Relaxed), KO.load(Ordering::Relaxed)) };
            text(dc, RECT { top: g.strip.bottom + s(8), bottom: g.strip.bottom + s(88), ..g.head }, msg, font, p.sub, DT_CENTER);
        }
        for (j, (r, row)) in rows.iter().zip(&g.rows).enumerate() {
            let on = sel == Some(top + j);
            let (ink, sub) = if on { (on_color(accent), picked_sub(accent)) } else { (p.text, p.sub) };
            if on || hot == Some(top + j) { round_fill(dc, *row, s(4), if on { accent } else { p.pill }, p.card) }
            let [icon, name, note, size, pct, bar] = cells(*row, dpi);
            let ix = if r.more > 0 { -1 } else { type_icon(&r.name, r.folder) };
            if let Some(il) = ilist.as_ref().filter(|_| ix >= 0) {
                shell_icon(dc, il, ix, RECT { right: icon.left + s(16), bottom: icon.top + s(16), ..icon });
            }
            let label = match (r.more, KO.load(Ordering::Relaxed)) {
                (0, _) => r.name.clone(),
                (k, true) => format!("그 밖의 항목 {}개", group_digits(k as u64)),
                (k, false) => format!("{} more items", group_digits(k as u64)),
            };
            text(dc, name, &label, font, if r.more > 0 { sub } else { ink }, DT_LEFT);
            text(dc, note, usage_note(r, KO.load(Ordering::Relaxed)), small, sub, DT_RIGHT);
            if r.done || r.bytes > 0 {
                text(dc, size, &human(r.bytes), small, if r.done { ink } else { sub }, DT_RIGHT);
                text(dc, pct, &usage_pct(r.bytes, total), small, sub, DT_RIGHT);
            }
            // the bar: as long as the biggest row's; a folder still being summed in a paler shade
            let mid = (bar.top + bar.bottom) / 2;
            let track = RECT { top: mid - s(4), bottom: mid + s(4), ..bar };
            let (back, ink_bar) = if on { (blend(on_color(accent), accent, 0.75), on_color(accent)) } else { (p.line, bar_fill(&p, accent, false)) };
            fill(dc, track, back);
            let len = usage_bar(r.bytes, max, bar.right - bar.left);
            if len > 0 {
                fill(dc, RECT { right: bar.left + len, ..track }, if r.done { ink_bar } else { blend(ink_bar, back, 0.5) });
            }
        }
        // where the rows on screen sit in the whole list, in the right margin as in the favourites list
        if len > n {
            let (t, b) = thumb(g.strip.bottom + s(8), g.foot.top - s(2), n as i32, len as i32, top as i32, s(16));
            fill(dc, RECT { left: w - s(5), top: t, right: w - s(2), bottom: b }, p.line);
        }
        fill(dc, RECT { top: g.foot.top, bottom: g.foot.top + s(1), ..g.foot }, p.line);
        let hint = tr("→ into a folder · ← up · Enter: select it in the pane · Ctrl+Enter: open the folder · Esc: close", "→ 폴더 안으로 · ← 위로 · Enter: 패널에서 선택 · Ctrl+Enter: 폴더 열기 · Esc: 닫기");
        text(dc, g.foot, hint, small, p.sub, DT_CENTER);
    });
}

pub(crate) extern "system" fn usage_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => paint_usage(h),
            WM_SETFOCUS => usage_place_caret(h),
            WM_KILLFOCUS => a11y_caret_off(),
            WM_ERASEBKGND => return LRESULT(1),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let ((x, y), dpi) = (xy(lp), app(|a| a.dpi));
                let g = ui(|u| geo(dpi, u.rows, u.w));
                if let Some(k) = ui(|u| u.at(&g, dpi, (x, y))) {
                    // a cell of the strip may be a row off screen
                    ui(|u| (u.sel, u.whole, u.top) = (Some(k), false, ev_scroll(u.top, k, u.rows)));
                    usage_tell(false, false); // the mouse's pick keeps the name right, unsaid
                    _ = InvalidateRect(Some(h), None, false);
                    // the strip only picks: its rest is no one folder to go into
                    if msg == WM_LBUTTONDBLCLK && !inside(g.strip, x, y) {
                        usage_into();
                    }
                }
            }
            WM_MOUSEMOVE => {
                let (at, dpi) = (xy(lp), app(|a| a.dpi));
                let (entered, moved) = ui(|u| {
                    let g = geo(dpi, u.rows, u.w);
                    let was = u.mouse.replace(at);
                    (was.is_none(), was.and_then(|m| u.at(&g, dpi, m)) != u.at(&g, dpi, at))
                });
                if entered {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    _ = TrackMouseEvent(&mut t);
                }
                if moved {
                    _ = InvalidateRect(Some(h), None, false);
                }
            }
            WM_MOUSELEAVE => {
                ui(|u| u.mouse = None);
                _ = InvalidateRect(Some(h), None, false);
            }
            WM_MOUSEWHEEL => {
                // touchpads send less than a notch at a time: the rest waits in u.wheel
                let d = ui(|u| -wheel_notches(&mut u.wheel, (wp.0 >> 16) as i16 as i32) * 3);
                if d != 0 {
                    ui(|u| u.top = (u.top as i32 + d).clamp(0, u.list.len().saturating_sub(u.rows) as i32) as usize);
                    _ = InvalidateRect(Some(h), None, false);
                }
            }
            // another Grids window took over: close; another app: stay, the counting goes on
            WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => {
                let to = HWND(lp.0 as _);
                if !to.0.is_null() && GetWindowThreadProcessId(to, None) == GetCurrentThreadId() {
                    _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            WM_DESTROY => {
                ui(|u| *u = UsageUi::default());
                a11y_clear(h); // outside ui(): a reused HWND value doesn't inherit the name
                usage_start(None, HWND::default()); // stops the worker and forgets the sizes
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, bytes: u64) -> URow {
        URow { name: name.into(), bytes, done: true, ..Default::default() }
    }

    #[test]
    fn usage_sorting_and_text() {
        let names = |v: &[URow]| v.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        let rows = vec![row("b", 5), row("A", 5), row("big", 900), row("c", 0)];
        let l = usage_list(rows.clone(), 10);
        assert_eq!(names(&l), ["big", "A", "b", "c"]); // biggest first, the same size by name in any case
        // sizes change: the selected item is found again where it went
        let mut grown = rows.clone();
        grown[0].bytes = 1000;
        let l2 = usage_list(grown, 10);
        assert_eq!((usage_pick(&l, "b"), usage_pick(&l2, "b"), usage_pick(&l2, "gone")), (Some(2), Some(0), None));
        // past the cap: the smallest together in one last row, never picked by name
        let capped = usage_list(rows, 3);
        assert_eq!((capped.len(), capped[2].more, capped[2].bytes, capped[2].name.as_str(), usage_pick(&capped, "")), (3, 2, 5, "", None));
        // shares and bars, an empty whole and 0 bytes included
        assert_eq!([usage_pct(50, 200), usage_pct(1, 1000), usage_pct(0, 10), usage_pct(5, 0), usage_pct(10, 10)], ["25%", "<1%", "0%", "0%", "100%"]);
        assert_eq!([usage_bar(50, 100, 140), usage_bar(1, 1 << 40, 140), usage_bar(0, 100, 140), usage_bar(5, 0, 140), usage_bar(100, 100, 140)], [70, 1, 0, 0, 140]);
        let mut half = vec![row("a", 1024), URow { name: "d".into(), folder: true, bytes: 1024, ..Default::default() }];
        assert_eq!(usage_head(false, &half, false), "2.0 KB · 0 of 1 folders counted");
        assert_eq!(usage_head(true, &half, false), "2.0 KB · 하위 폴더 0/1 계산됨");
        (half[1].done, half[1].partial) = (true, true);
        assert_eq!(usage_head(false, &half, true), "2.0 KB · all counted · partial");
        // online-only: told right after the total, never in it
        half[1].cloud = 3 << 30;
        assert_eq!(usage_head(false, &half, true), "2.0 KB · 3.0 GB online-only not counted · all counted · partial");
        assert_eq!(usage_head(true, &half, true), "2.0 KB · 온라인 전용 3.0 GB 별도 · 다 계산함 · 일부만");
        // it orders only rows of the same size here, and stays with the rows put together
        let on = |name: &str, bytes, cloud| URow { cloud, ..row(name, bytes) };
        let l = usage_list(vec![on("a", 0, 0), on("b", 0, 7), on("c", 0, 900), on("d", 1, 0)], 10);
        assert_eq!(names(&l), ["d", "c", "b", "a"]);
        let capped = usage_list(l, 2);
        assert_eq!((capped[1].more, capped[1].bytes, capped[1].cloud), (3, 0, 907));
        // the note: still counting and partial go first
        let note = |r: &URow| [usage_note(r, false), usage_note(r, true)];
        assert_eq!([note(&on("a", 5, 0)), note(&on("a", 0, 5)), note(&on("a", 5, 5))], [["", ""], ["online-only", "온라인 전용"], ["+ online", "+ 온라인"]]);
        assert_eq!(note(&URow { partial: true, ..on("a", 0, 5) }), ["partial", "일부만"]);
        assert_eq!(note(&URow { done: false, ..on("a", 0, 5) }), ["calculating…", "계산 중…"]);
    }

    #[test]
    fn usage_strip_cells() {
        let strip = |sizes: &[u64], total, w| usage_strip(sizes.iter().copied(), total, w, 3, 1);
        assert_eq!(strip(&[50, 30, 20], 100, 100), (vec![(0, 49), (50, 79), (80, 100)], false));
        assert_eq!((strip(&[], 0, 100), strip(&[0, 0], 0, 100), strip(&[5], 5, 0)), ((vec![], false), (vec![], false), (vec![], false)));
        assert_eq!(strip(&[7, 0], 7, 100), (vec![(0, 100)], false)); // one item; one of 0 bytes has no cell
        assert_eq!(strip(&[99, 1], 100, 100), (vec![(0, 96), (97, 100)], false)); // a sliver at the end can still be seen
        // slivers go together, and so does what isn't among the sizes (the "n more" row)
        assert_eq!(strip(&[1; 2000], 2000, 700), (vec![(0, 700)], true));
        assert_eq!(strip(&[60, 10], 100, 100), (vec![(0, 59), (60, 69), (70, 100)], true));
        assert_eq!(strip(&[u64::MAX / 2; 2], u64::MAX - 1, 1400), (vec![(0, 699), (700, 1400)], false));
        // side by side from end to end, whatever the sizes and the width
        for sizes in [vec![1000, 400, 90, 5, 5, 1], vec![1; 300], vec![u64::MAX / 4; 4], vec![1 << 60, 1, 1]] {
            for more in [0, 1, 1 << 50] {
                for w in 1..900 {
                    let (cells, _) = strip(&sizes, sizes.iter().sum::<u64>().saturating_add(more), w);
                    assert!(cells[0].0 == 0 && cells[cells.len() - 1].1 == w, "{w}: {cells:?}");
                    assert!(cells.iter().all(|c| c.0 < c.1) && cells.windows(2).all(|c| c[0].1 < c[1].0), "{w}: {cells:?}");
                }
            }
        }
    }

    // A point on the strip and one on a row give the same item; the rest gives the first in it.
    #[test]
    fn usage_under_the_mouse() {
        let more = URow { bytes: 100, done: true, more: 5, ..Default::default() };
        let u = UsageUi { list: vec![row("a", 600), row("b", 300), more], total: 1000, top: 1, ..Default::default() };
        for dpi in [96, 144, 192] {
            let g = geo(dpi, 3, 760 * dpi / 96);
            assert!(g.head.bottom <= g.strip.top && g.strip.bottom < g.rows[0].top);
            let (cells, rest) = u.strip(&g, dpi);
            assert_eq!((cells.len(), rest), (3, true));
            for (k, c) in cells.iter().enumerate() {
                assert_eq!([c.0, c.1 - 1].map(|x| u.at(&g, dpi, (g.strip.left + x, g.strip.top))), [Some(k); 2]);
            }
            assert_eq!([0, 1, 2].map(|j| u.at(&g, dpi, (g.rows[j].left, g.rows[j].top))), [Some(1), Some(2), None]);
            assert_eq!(u.at(&g, dpi, (g.head.left, g.head.top)), None);
        }
    }

    #[test]
    fn usage_caret_on_the_picked_row() {
        for dpi in [96, 192] {
            let g = geo(dpi, 3, 760 * dpi / 96);
            for k in [10, 12] {
                let (c, row) = (usage_caret(&g, Some(k), 10, dpi).unwrap(), g.rows[k - 10]);
                assert_eq!((c.left, c.top, c.bottom), (cells(row, dpi)[1].left, row.top, row.bottom));
            }
            // scrolled out above and below, nothing picked (an empty list)
            assert_eq!([Some(9), Some(13), None].map(|k| usage_caret(&g, k, 10, dpi)), [None; 3]);
        }
    }

    // Each kind of cell is told from the next paler one and the palest from the plate, for every selection colour;
    // in high contrast the picked one from the others, and all from the plate.
    #[test]
    fn usage_strip_colours() {
        for p in [&LIGHT, &DARK] {
            for (name, a) in p.accents {
                let [on, hot, cell, rest] = strip_inks(p, a, false);
                for (x, y) in [(on, hot), (hot, cell), (cell, rest), (rest, p.card)] {
                    assert!(contrast(x, y) >= 1.1, "{name}: {x:06X} by {y:06X} {:.2}", contrast(x, y));
                }
            }
        }
        for (window, window_text, gray, hl) in [(0x202020, 0xFFFFFF, 0xA6A6A6, 0x8EE3F0), (0x000000, 0xFFFFFF, 0x3FF23F, 0x1AEBFF), (0xFFFFFF, 0x000000, 0x600000, 0x37006E)] {
            let p = hc_palette(&SysColors { face: window, face_text: window_text, window, window_text, gray, hl, hl_text: window });
            let inks = strip_inks(&p, hl, true);
            assert!(inks.iter().all(|&c| [window_text, gray, hl].contains(&c) && contrast(c, p.card) >= 4.5), "{inks:06X?}");
            assert!(contrast(inks[0], inks[2]) >= 1.3 && inks[0] != inks[1], "{inks:06X?}");
        }
    }

    // What a screen reader is given: the row as drawn, and the window's name with the folder and its total.
    #[test]
    fn usage_speech() {
        let dir = |name: &str, bytes, done, partial| URow { name: name.into(), folder: true, bytes, done, partial, ..Default::default() };
        let gb = 1u64 << 30;
        assert_eq!(usage_row_speech(&dir("Downloads", 2 * gb, true, false), 8 * gb, 1, 18, false), "Downloads, folder, 2.0 GB, 25%, 2/18");
        assert_eq!(usage_row_speech(&dir("Downloads", 2 * gb, true, false), 8 * gb, 1, 18, true), "Downloads, 폴더, 2.0 GB, 25%, 2/18");
        // still being summed: what's counted so far once there is some, then "calculating"; nothing yet: no size
        assert_eq!(usage_row_speech(&dir("a", 2048, false, false), 4096, 0, 3, false), "a, folder, 2.0 KB, 50%, calculating, 1/3");
        assert_eq!(usage_row_speech(&dir("a", 0, false, false), 4096, 0, 3, true), "a, 폴더, 계산 중, 1/3");
        assert_eq!(usage_row_speech(&dir("a", 2048, true, true), 4096, 0, 3, true), "a, 폴더, 2.0 KB, 50%, 일부만, 1/3");
        assert_eq!(usage_row_speech(&row("f.txt", 0), 4096, 2, 3, false), "f.txt, 0 B, 0%, 3/3"); // a file: no kind
        let more = URow { bytes: 2048, done: true, more: 1234, ..Default::default() };
        assert_eq!(usage_row_speech(&more, 4096, 2, 3, false), "1,234 more items, 2.0 KB, 50%, 3/3");
        assert_eq!(usage_row_speech(&more, 4096, 2, 3, true), "그 밖의 항목 1,234개, 2.0 KB, 50%, 3/3");
        // online-only files: their size after what is on this PC, on a row of both kinds too
        let cloudy = URow { cloud: 3 * gb, ..dir("Videos", 2 * gb, true, false) };
        assert_eq!(usage_row_speech(&cloudy, 8 * gb, 1, 18, false), "Videos, folder, 2.0 GB, 25%, 3.0 GB online-only, 2/18");
        assert_eq!(usage_row_speech(&cloudy, 8 * gb, 1, 18, true), "Videos, 폴더, 2.0 GB, 25%, 온라인 전용 3.0 GB, 2/18");
        assert_eq!(usage_row_speech(&URow { cloud: gb, ..dir("a", 0, false, false) }, 0, 0, 3, false), "a, folder, 1.0 GB online-only, calculating, 1/3");
        // the folder's name, never empty at a root
        assert_eq!([usage_dir_name(r"C:\Windows"), usage_dir_name("C:\\"), usage_dir_name(r"\\nas\share"), usage_dir_name(r"C:\a\")], ["Windows", "C:", "share", "a"]);
        // on opening, the first rows and the end: folder, total and pick; keys: the pick alone
        let head = "8.0 GB · 3 of 18 folders counted";
        assert_eq!(usage_list_speech("Windows", head, Some("x, 1/18"), true, false), "Folder usage, Windows · 8.0 GB · 3 of 18 folders counted · x, 1/18");
        assert_eq!(usage_list_speech("Windows", head, Some("x, 1/18"), false, false), "x, 1/18");
        assert_eq!(usage_list_speech("C:", "읽는 중…", None, false, true), "용량 분석, C: · 읽는 중…");
        // an empty list says what the window shows instead of "0 B"
        assert_eq!(usage_say_head("0 B · all counted", true, true, false, false, false), "Empty folder");
        assert_eq!(usage_say_head("", true, false, false, false, true), "읽는 중…");
        assert_eq!(usage_say_head("이 폴더를 읽을 수 없음", true, true, true, false, true), "이 폴더를 읽을 수 없음");
        assert_eq!(usage_say_head(head, false, false, false, false, false), head);
        // its place has stopped answering: said instead of "Reading…", only while nothing is listed yet
        assert_eq!(usage_say_head("", true, false, false, true, false), "This place isn't answering — waiting…");
        assert_eq!(usage_say_head("", true, false, false, true, true), "이 위치가 응답하지 않음 — 기다리는 중…");
        assert_eq!(usage_say_head(head, false, false, false, true, false), head);
        assert_eq!(usage_say_head("", true, true, true, true, false), "Can't read this folder");
    }

    // A dead share hangs the worker in one call: a folder on another drive asked for later gets a fresh worker
    // (at once or at relay_tick's next look, once STUCK_MS has passed), the hung share's own requests don't, and
    // the window says it waits. A relay of its own: the app's USAGE_RELAY isn't touched.
    #[test]
    fn usage_relay_past_a_dead_share() {
        static R: WorkerRelay = WorkerRelay::new();
        fn nop(_: usize) {}
        let (nas, c) = (vol_key(r"\\nas\share\photos"), vol_key(r"C:\Users"));
        assert_ne!(nas, c);
        assert!(R.ensure_at(0, Some(nas.clone()), nop)); // the window opens on the share: worker 1
        R.busy(1, nas.clone()); // ... whose read_dir hangs there
        assert!(!R.ensure_at(relay_ms() + STUCK_MS + 1, Some(nas.clone()), nop), "the share again while worker 1 owns it: no fresh worker");
        assert!(!R.ensure_at(relay_ms(), Some(c.clone()), nop), "C: asked at once: not stuck long enough yet");
        assert!(!usage_hung(R.blocked(&nas), R.busy_for(&nas)), "a moment's wait is no hang");
        assert!(usage_hung(false, Some(STUCK_MS + 1)) && !usage_hung(false, Some(STUCK_MS)) && !usage_hung(false, None));
        assert!(R.ensure_at(relay_ms() + STUCK_MS + 1, Some(c.clone()), nop), "relay_tick: worker 2 takes C:");
        assert!(R.alive(2) && !R.alive(1), "worker 1 is left behind: it posts nothing");
        assert!(R.blocked(&nas) && usage_hung(R.blocked(&nas), R.busy_for(&nas)), "the share again: 'not answering'");
        assert!(!R.blocked(&c) && !usage_hung(R.blocked(&c), R.busy_for(&c)));
        R.busy(2, c.clone()); // worker 2 reads C: (long past STUCK_MS below): only the stuck rule keeps the share out
        assert!(!R.ensure_at(relay_ms() + 99_000, Some(nas.clone()), nop), "no fresh thread for the hung share");
        assert!(!R.done(1, &nas) && !R.blocked(&nas), "the share answers: worker 1 ends, the share is free again");
    }

    #[test]
    fn usage_paths() {
        let up = |p: &str| usage_parent(p);
        assert_eq!([up(r"C:\a\b"), up(r"C:\a\"), up(r"\\nas\share\x")], [Some(r"C:\a".into()), Some("C:\\".into()), Some(r"\\nas\share".into())]);
        assert_eq!([up("C:\\"), up(r"\\nas\share"), up(r"\\nas")], [None, None, None]); // a drive or share's root: as far up as it goes
        assert_eq!((usage_child("C:\\", "a"), usage_child(r"C:\a", "b")), (r"C:\a".to_string(), r"C:\a\b".to_string()));
    }

    // A small tree: the rows add up to the real bytes, folders summed whole, the files as they are.
    #[test]
    fn usage_worker_sums() {
        let root = std::env::temp_dir().join(format!("grids_usage_{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        for (p, n) in [("a.bin", 10), (r"sub\x.bin", 5), (r"sub\deep\y.bin", 7)] {
            let f = root.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, vec![0u8; n]).unwrap();
        }
        std::fs::create_dir_all(root.join("empty")).unwrap();
        let dir = root.to_str().unwrap();
        for w in [1, 4] {
            let mut rows = usage_entries(&root, &|| false).unwrap();
            let mut told = Vec::new();
            assert!(usage_fill(dir, &mut rows, w, &|| false, &|| false, &|_| None, &mut |_, _, _, _| {}, &mut |k, r| told.push((k, r.bytes, r.done))));
            let l = usage_list(rows.clone(), USAGE_MAX);
            let got: Vec<(&str, u64, bool, bool)> = l.iter().map(|r| (r.name.as_str(), r.bytes, r.folder, r.done)).collect();
            assert_eq!(got, [("sub", 12, true, true), ("a.bin", 10, false, true), ("empty", 0, true, true)]);
            // each folder row ends once, and nothing comes after its end
            for (k, r) in rows.iter().enumerate().filter(|(_, r)| r.folder) {
                let ends: Vec<_> = told.iter().filter(|t| t.0 == k).skip_while(|t| !t.2).collect();
                assert_eq!(ends, [&(k, r.bytes, true)], "{w} threads");
            }
            assert!(usage_fill(dir, &mut rows, w, &|| true, &|| false, &|_| None, &mut |_, _, _, _| {}, &mut |_, _| panic!("done already")));
            let mut fresh = usage_entries(&root, &|| false).unwrap();
            assert!(!usage_fill(dir, &mut fresh, w, &|| true, &|| false, &|_| None, &mut |_, _, _, _| {}, &mut |_, _| {})); // stopped
            // a folder that trips its reader: its row ends as partial, the other is summed
            let trip = |k: &str| if k.ends_with("deep") { panic!("this test's own") } else { None };
            let mut rows = usage_entries(&root, &|| false).unwrap();
            assert!(usage_fill(dir, &mut rows, w, &|| false, &|| false, &trip, &mut |_, _, _, _| {}, &mut |_, _| {}));
            assert!(rows.iter().all(|r| r.done && r.partial == (r.name == "sub")), "{rows:?}");
        }
        assert!(usage_entries(&root.join("gone"), &|| false).is_none());
        _ = std::fs::remove_dir_all(root);
    }

    // One row with two folders in it: two threads read them at the same time, and while the first thread is held up
    // the other waits without a `stop` look (it would pass for a sign of life on a share that hangs).
    #[test]
    fn usage_threads() {
        let root = std::env::temp_dir().join(format!("grids_usage_threads_{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        for d in ["One", "Two"] { std::fs::create_dir_all(root.join("Top").join(d)).unwrap() }
        let [listed, inside, looks, held] = [0; 4].map(AtomicUsize::new);
        let known = |_: &str| { listed.fetch_add(1, Ordering::SeqCst); None };
        let stop = || {
            if looks.fetch_add(1, Ordering::SeqCst) == 0 {
                std::thread::sleep(Duration::from_millis(300));
                held.store(looks.load(Ordering::SeqCst), Ordering::SeqCst);
            }
            // Top is read: each of its two folders is looked at once, before it is read
            if listed.load(Ordering::SeqCst) == 2 {
                inside.fetch_add(1, Ordering::SeqCst);
                let t = Instant::now();
                while inside.load(Ordering::SeqCst) < 2 {
                    if t.elapsed() > Duration::from_secs(10) { return true }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            false
        };
        let mut rows = usage_entries(&root, &|| false).unwrap();
        assert!(usage_fill(root.to_str().unwrap(), &mut rows, 2, &stop, &|| false, &known, &mut |_, _, _, _| {}, &mut |_, _| {}), "never two at once");
        assert_eq!(held.load(Ordering::SeqCst), 1);
        _ = std::fs::remove_dir_all(root);
    }

    // The rows of `dir` as `w` threads fill them, with `known` in place of the job's and room for `max` sizes.
    fn count(dir: &Path, w: usize, known: &Mutex<Known>, max: usize, stop: &(dyn Fn() -> bool + Sync)) -> Option<Vec<URow>> {
        let (mut rows, dir) = (usage_entries(dir, &|| false).unwrap(), dir.to_str().unwrap());
        usage_recall(dir, &mut rows, &known.lock().unwrap());
        let look = |k: &str| known.lock().unwrap().get(k).copied();
        let mut note = |k, b, c, near| usage_keep(&mut known.lock().unwrap(), k, b, c, near, max);
        usage_fill(dir, &mut rows, w, stop, &|| false, &look, &mut note, &mut |_, _| {}).then_some(rows)
    }

    // Online-only files, right in the folder and deep below, take no space here: a small local folder comes before a
    // big one of theirs, whatever the threads, and their size is kept with the folders counted once.
    #[test]
    fn usage_online_only() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_OFFLINE};
        let root = std::env::temp_dir().join(format!("grids_usage_cloud_{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        let top = root.join("Top");
        for (p, n, online) in [(r"Big\cold.bin", 5000, true), (r"Big\In\Deep\cold.bin", 3000, true), (r"Mix\cold.bin", 400, true), (r"Mix\warm.bin", 5, false), (r"Small\warm.bin", 10, false), ("cold.bin", 700, true), ("warm.bin", 3, false)] {
            let f = top.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, vec![0u8; n]).unwrap();
            if online { unsafe { SetFileAttributesW(&HSTRING::from(f.as_os_str()), FILE_ATTRIBUTE_OFFLINE) }.unwrap() }
        }
        let never = || false;
        let want = [("Small", 10, 0), ("Mix", 5, 400), ("warm.bin", 3, 0), ("Big", 0, 8000), ("cold.bin", 0, 700)].map(|(n, b, c)| (n.to_string(), b, c, true));
        let shown = |rows: Vec<URow>| usage_list(rows, USAGE_MAX).into_iter().map(|r| (r.name, r.bytes, r.cloud, r.done)).collect::<Vec<_>>();
        for w in [1, 4] {
            assert_eq!(shown(count(&top, w, &Mutex::new(Known::new()), 100, &never).unwrap()), want, "{w} threads");
            // from the folder above, then into it: known by then, not one folder left to read
            let known = Mutex::new(Known::new());
            let rows = count(&root, w, &known, 100, &never).unwrap();
            assert_eq!((rows[0].bytes, rows[0].cloud), (18, 9100), "{w} threads");
            let mut rows = usage_entries(&top, &never).unwrap();
            usage_recall(top.to_str().unwrap(), &mut rows, &known.lock().unwrap());
            assert_eq!(shown(rows), want, "{w} threads");
            // and back up: the folders in it are added as known, without reading them
            assert_eq!(count(&root, w, &known, 100, &never).unwrap()[0].cloud, 9100);
        }
        // the status line's sum has both
        assert_eq!(dir_bytes_cloud(&top, &never, &never, &mut |_, _| {}), Some((18 + 9100, false, 9100)));
        // a row that is an online-only file by now
        let mut rows = [URow { name: "cold.bin".into(), folder: true, ..Default::default() }];
        assert!(usage_fill(top.to_str().unwrap(), &mut rows, 1, &never, &never, &|_| None, &mut |_, _, _, _| {}, &mut |_, _| {}));
        assert_eq!((rows[0].bytes, rows[0].cloud, rows[0].done), (0, 700, true));
        _ = std::fs::remove_dir_all(root);
    }

    // Folders counted once aren't read again: going into one, after a stop midway, and past the cap.
    #[test]
    fn usage_known_folders() {
        known_folders(1);
        known_folders(4);
    }

    fn known_folders(w: usize) {
        let root = std::env::temp_dir().join(format!("grids_usage_Known{w}_{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        for (p, n) in [(r"Top\a.bin", 1), (r"Top\One\b.bin", 20), (r"Top\One\Deep\c.bin", 300), (r"Top\Two\d.bin", 4000), (r"Top\Two\In\More\e.bin", 50000)] {
            let f = root.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, vec![0u8; n]).unwrap();
        }
        // a junction back up is neither followed nor kept
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(root.join(r"Top\One\loop")).arg(&root).output();
        assert!(made.is_ok_and(|o| o.status.success()));
        let key = |p: &str| root.join(p).to_str().unwrap().to_lowercase();
        let (never, top) = (|| false, root.join("Top"));
        let whole = dir_bytes(&top, &never, &never, &mut |_, _| {}).unwrap();
        assert_eq!(whole, (54321, false));

        // the whole tree once: the same sum, and every folder below the row is kept
        let known = Mutex::new(Known::new());
        let rows = count(&root, w, &known, 100, &never).unwrap();
        assert_eq!((rows.len(), rows[0].bytes, rows[0].done, rows[0].partial), (1, whole.0, true, false));
        let all: Known = [(r"Top\One", 320), (r"Top\One\Deep", 300), (r"Top\Two", 54000), (r"Top\Two\In", 50000), (r"Top\Two\In\More", 50000)]
            .into_iter()
            .map(|(p, b)| (key(p), (b, 0, false)))
            .collect();
        assert_eq!(*known.lock().unwrap(), all);
        // into it: every folder is done before anything is walked
        for d in ["Top", r"Top\One", r"Top\Two", r"Top\Two\In"] {
            let mut rows = usage_entries(&root.join(d), &never).unwrap();
            usage_recall(root.join(d).to_str().unwrap(), &mut rows, &known.lock().unwrap());
            assert!(rows.iter().all(|r| r.done), "{d}");
        }

        // past the cap: only the folders right in the row are kept, the sum stays right
        let few = Mutex::new(Known::new());
        assert_eq!(count(&root, w, &few, 0, &never).unwrap()[0].bytes, whole.0);
        assert_eq!(few.lock().unwrap().keys().cloned().collect::<Vec<_>>(), [key(r"Top\One"), key(r"Top\Two")]);

        // stopped once some folder has ended: it stays known and isn't read again (a file added to it goes unseen)
        let part = Mutex::new(Known::new());
        let cut = count(&root, w, &part, 100, &|| !part.lock().unwrap().is_empty());
        let ended: Vec<String> = part.lock().unwrap().keys().cloned().collect();
        assert!(!ended.is_empty(), "{w} threads");
        // with more threads the rest may have ended by then
        if w == 1 { assert!(cut.is_none() && ended.len() < all.len(), "{ended:?}") }
        std::fs::write(Path::new(&ended[0]).join("new.bin"), [0u8; 7]).unwrap();
        assert_eq!(count(&root, w, &part, 100, &never).unwrap()[0].bytes, whole.0);
        assert_eq!(count(&root, w, &Mutex::new(Known::new()), 100, &never).unwrap()[0].bytes, whole.0 + 7);

        // a known size that was partial makes the sum partial too
        let half = Mutex::new(Known::from([(key(r"Top\One"), (5, 0, true))]));
        assert!(count(&root, w, &half, 100, &never).unwrap()[0].partial);
        // a folder gone once it was listed can't be read: it and those above it are partial and not kept, the rest is
        let mut kept = Vec::new();
        let gone = |k: &str| {
            if k == key(r"Top\Two\In") { std::fs::remove_dir_all(root.join(r"Top\Two\In")).unwrap() }
            None
        };
        let mut rows = usage_entries(&root, &never).unwrap();
        assert!(usage_fill(root.to_str().unwrap(), &mut rows, w, &never, &never, &gone, &mut |k, _, _, _| kept.push(k), &mut |_, _| {}));
        assert!(rows[0].done && rows[0].partial);
        kept.sort();
        assert_eq!(kept, [key(r"Top\One"), key(r"Top\One\Deep")]);
        // the row itself gone, or a file by now
        let mut rows = ["gone", "a.bin"].map(|n| URow { name: n.into(), folder: true, ..Default::default() });
        assert!(usage_fill(top.to_str().unwrap(), &mut rows, w, &never, &never, &|_| None, &mut |_, _, _, _| {}, &mut |_, _| {}));
        assert_eq!(rows.map(|r| (r.bytes, r.done, r.partial)), [(0, true, true), (1, true, false)]);
        _ = std::fs::remove_dir_all(root);
    }
}
