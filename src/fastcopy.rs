use crate::*;
use std::os::windows::fs::MetadataExt;
use std::sync::atomic::AtomicI32;
use std::sync::mpsc::{sync_channel, SendError};
use windows::Win32::Storage::FileSystem::{CopyFileExW, SetFileAttributesW, COPY_FILE_FAIL_IF_EXISTS};

// ---------- ⇄ menu: folders of many small files copied several files at a time ----------
// robocopy /MT, FastCopy: Explorer's engine opens, makes and closes one file after another, and on a NAS each step
// waits for an answer. Here one thread walks the selection and makes the folders while up to FAST_AT_ONCE others copy.
// Only ever new files: one already there is left and counted, folders of one name are merged, links are neither
// entered nor copied. Not the shell's copy, so no Ctrl+Z. Closing Grids lets it finish, as any copy.

pub(crate) const ID_FASTCOPY_TO: usize = 861; // ⇄ menu: + pane index (861–876; 841–856 are ID_EXTRA_TO's)
pub(crate) const ID_FASTCOPY_STOP: usize = 879; // ⇄ menu: in the submenu's place while one runs
pub(crate) const ID_FASTCOPY_CHOOSE: usize = 880; // ⇄ menu: "Choose another folder…" of the submenu
pub(crate) const FAST_AT_ONCE: usize = 8;
pub(crate) const FAST_BIG: u64 = 16 << 20; // from here on one by one, last: big files would only fight over the disk
const FAST_QUEUE: usize = 256; // files waiting for a thread, at most

pub(crate) fn is_fastcopy_pick(p: usize) -> bool {
    (ID_FASTCOPY_TO..ID_FASTCOPY_TO + MAXP).contains(&p) || p == ID_FASTCOPY_CHOOSE || p == ID_FASTCOPY_STOP
}

static ON: AtomicBool = AtomicBool::new(false); // one at a time, from the pick to its end
static STOP: AtomicI32 = AtomicI32::new(0); // a BOOL: CopyFileExW watches it in the middle of a file
static NOW: Mutex<Option<Arc<Mutex<Tally>>>> = Mutex::new(None); // once it copies: not while it waits its turn

struct Running;
impl Drop for Running {
    fn drop(&mut self) {
        *NOW.lock().unwrap_or_else(|e| e.into_inner()) = None;
        ON.store(false, Ordering::SeqCst);
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum End {
    #[default]
    Whole,
    Stop,
    Full, // no room left in the target
    Gone, // a drive or share no longer answers
}

#[derive(Debug, Default)]
struct Tally {
    files: u64, // copied
    bytes: u64,
    there: usize,  // already there, of the same size and date
    differ: usize, // there with another size or date: cut off half-way once, or just another version
    links: usize,
    twins: usize, // picks from several folders: the name was taken by another one
    failed: usize,
    first: Option<(String, HRESULT)>, // the first that failed
    end: End,
}

struct Job {
    from: PathBuf,
    to: PathBuf,
    size: u64,
    time: u64,
}

// What the walk still has before it: folders (source, target, attributes), and the big files for the end.
#[derive(Default)]
struct Left {
    dirs: Vec<(PathBuf, PathBuf, u32)>,
    big: Vec<Job>,
}

struct Fast<'a> {
    dst: PathBuf,
    cap: u64,  // the biggest file the target's file system takes
    fat: bool, // hours_off's
    stop: &'a AtomicI32,
    tally: &'a Mutex<Tally>,
}

fn io_hr(e: &std::io::Error) -> HRESULT {
    e.raw_os_error().map_or(ERROR_GEN_FAILURE, |c| WIN32_ERROR(c as u32)).to_hresult()
}

impl Fast<'_> {
    fn tally(&self) -> std::sync::MutexGuard<'_, Tally> {
        self.tally.lock().unwrap_or_else(|e| e.into_inner())
    }

    // Asked with something still to do: stopped, or nothing more can arrive.
    fn over(&self) -> bool {
        let mut t = self.tally();
        if t.end == End::Whole && self.stop.load(Ordering::SeqCst) != 0 {
            t.end = End::Stop;
        }
        t.end != End::Whole
    }

    // `p`: the source. A full target or a drive gone ends it all, not each file after its own time-out.
    fn fail(&self, p: &Path, hr: HRESULT) {
        let is = |all: &[WIN32_ERROR]| all.iter().any(|e| e.to_hresult() == hr);
        let end = if is(&[ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL]) {
            End::Full
        } else if is(&[ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_TOO_LARGE])
            || (self.dst.is_dir() && p.ancestors().last().is_some_and(Path::is_dir))
        {
            End::Whole // this one only
        } else {
            End::Gone
        };
        let mut t = self.tally();
        if t.end == End::Whole {
            t.end = end;
        }
        t.failed += 1;
        t.first.get_or_insert_with(|| (p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned(), hr));
    }

    fn copy(&self, j: Job) {
        if self.over() {
            return;
        }
        if j.size > self.cap {
            // Windows would call the FAT32 drive full, and that would end it all
            return self.fail(&j.from, ERROR_FILE_TOO_LARGE.to_hresult());
        }
        let (from, to) = (HSTRING::from(j.from.as_os_str()), HSTRING::from(j.to.as_os_str()));
        let Err(e) = (unsafe { CopyFileExW(&from, &to, None, None, Some(self.stop.as_ptr().cast()), COPY_FILE_FAIL_IF_EXISTS) }) else {
            let mut t = self.tally();
            t.files += 1;
            t.bytes += j.size;
            return;
        };
        let hr = e.code();
        if hr == ERROR_REQUEST_ABORTED.to_hresult() && self.over() {
            return; // Windows removed what was written of it
        }
        if [ERROR_FILE_EXISTS, ERROR_ALREADY_EXISTS].iter().any(|e| e.to_hresult() == hr) {
            if let Some(m) = std::fs::symlink_metadata(&j.to).ok().filter(|m| !m.is_dir()) {
                // the size alone tells nothing: it is set before the content comes
                let (size, time) = (m.len(), m.last_write_time());
                let near = time.abs_diff(j.time) <= DIFF_SLACK || hours_off(self.fat, (Some(j.size), Some(j.time)), (Some(size), Some(time)));
                let mut t = self.tally();
                *(if near && size == j.size { &mut t.there } else { &mut t.differ }) += 1;
                return;
            }
        }
        self.fail(&j.from, hr)
    }

    // The folder `to`, made with `from`'s marks or there already; false: nothing can go into it.
    fn make(&self, from: &Path, to: &Path, attr: u32) -> bool {
        let Err(e) = std::fs::create_dir(to) else {
            let marks = attr & 0x7; // read-only (a folder with its own icon), hidden, system
            if marks != 0 {
                _ = unsafe { SetFileAttributesW(&HSTRING::from(to.as_os_str()), FILE_FLAGS_AND_ATTRIBUTES(marks)) };
            }
            return true;
        };
        match std::fs::symlink_metadata(to) {
            Ok(m) if m.is_symlink() => self.tally().links += 1,
            Ok(m) if m.is_dir() => return true,
            _ => self.fail(from, io_hr(&e)), // a file by that name among them
        }
        false
    }

    // `m`: the item's own, never what a link points to. OneDrive's files and folders are no links here.
    fn sort(&self, from: PathBuf, to: PathBuf, m: &std::fs::Metadata, left: &mut Left, send: &dyn Fn(Job)) {
        if m.is_symlink() {
            self.tally().links += 1;
        } else if m.is_dir() {
            left.dirs.push((from, to, m.file_attributes()));
        } else {
            let j = Job { from, to, size: m.len(), time: m.last_write_time() };
            if j.size < FAST_BIG { send(j) } else { left.big.push(j) }
        }
    }

    // Makes the folders and hands the files to `send`; gives back the big ones.
    fn walk(&self, tops: &[String], send: &dyn Fn(Job)) -> Vec<Job> {
        let (mut left, mut taken) = (Left::default(), std::collections::HashSet::new());
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let into = real(&self.dst);
        for s in tops {
            if self.over() {
                return left.big;
            }
            let from = PathBuf::from(api_path("", s)); // "a." is that file, not "a"
            let Some(name) = from.file_name().map(|n| n.to_os_string()) else {
                self.fail(&from, ERROR_NOT_SUPPORTED.to_hresult()); // a whole drive has no name to go by
                continue;
            };
            if !taken.insert(name.to_string_lossy().to_lowercase()) {
                self.tally().twins += 1;
                continue;
            }
            match std::fs::symlink_metadata(&from) {
                // the target is inside it by way of a junction or subst drive, which folder_target's look at the paths
                // can't see: it would copy itself for ever. shortcut: not seen through a share of this same PC, compare
                // file ids if that matters
                Ok(m) if m.is_dir() && into.starts_with(real(&from)) => self.fail(&from, ERROR_BAD_PATHNAME.to_hresult()),
                Ok(m) => self.sort(from, self.dst.join(name), &m, &mut left, send),
                Err(e) => self.fail(&from, io_hr(&e)),
            }
        }
        while let Some((from, to, attr)) = left.dirs.pop() {
            if self.over() {
                break;
            }
            if !self.make(&from, &to, attr) {
                continue;
            }
            let list = match std::fs::read_dir(&from) {
                Ok(l) => l,
                Err(e) => {
                    self.fail(&from, io_hr(&e));
                    continue;
                }
            };
            for e in list {
                if self.over() {
                    return left.big;
                }
                match e.and_then(|e| Ok((e.path(), to.join(e.file_name()), e.metadata()?))) {
                    Ok((from, to, m)) => self.sort(from, to, &m, &mut left, send),
                    Err(e) => {
                        self.fail(&from, io_hr(&e)); // a share gone: the listing would give this error for ever
                        break;
                    }
                }
            }
        }
        left.big
    }
}

// `srcs` into `dst`, counted in `tally`; back once every thread has ended.
fn fast_copy(srcs: &[String], dst: &str, cap: u64, fat: bool, stop: &AtomicI32, tally: &Mutex<Tally>) {
    let f = Fast { dst: PathBuf::from(api_path("", dst)), cap, fat, stop, tally };
    let big = std::thread::scope(|s| {
        // both ends live in here: `tx` goes when the walk is over, and then the threads end
        let (tx, rx) = sync_channel::<Job>(FAST_QUEUE);
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..FAST_AT_ONCE {
            let (rx, f) = (rx.clone(), &f);
            // one that can't start leaves its share to the others
            _ = std::thread::Builder::new().name("grids-fastcopy".into()).spawn_scoped(s, move || {
                let next = || rx.lock().unwrap_or_else(|e| e.into_inner()).recv().ok(); // the lock let go before the copy
                while let Some(j) = next() {
                    f.copy(j);
                }
            });
        }
        drop(rx); // only the threads hold it now, so a send fails once none is left
        // no thread left to take it (none could start): copied here, so the walk never waits on a full queue for ever
        f.walk(srcs, &|j| {
            if let Err(SendError(j)) = tx.send(j) {
                f.copy(j);
            }
        })
    });
    big.into_iter().for_each(|j| f.copy(j));
}

/// Busy while it copies: how many files there are in all isn't known.
pub(crate) fn fastcopy_progress() -> Option<(u64, u64)> {
    NOW.lock().unwrap_or_else(|e| e.into_inner()).is_some().then_some((0, 0))
}

/// The status line's words while it copies.
pub(crate) fn fastcopy_note(ko: bool) -> Option<String> {
    let now = NOW.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
    let t = now.lock().unwrap_or_else(|e| e.into_inner());
    Some(fastcopy_doing(ko, t.files, t.bytes, STOP.load(Ordering::SeqCst) != 0))
}

pub(crate) fn fastcopy_doing(ko: bool, files: u64, bytes: u64, stopping: bool) -> String {
    let (n, size) = (group_digits(files), human(bytes));
    match (ko, stopping) {
        (true, false) => format!("빠르게 복사 중 · 파일 {n}개 ({size}) · Ctrl+M, ( 로 중지"),
        (true, true) => format!("빠르게 복사 중 · 파일 {n}개 ({size}) · 중지하는 중…"),
        (false, false) => format!("Fast copying · {n} files ({size}) · Ctrl+M, ( stops it"),
        (false, true) => format!("Fast copying · {n} files ({size}) · stopping…"),
    }
}

// The status line's words when it is over: (text, warn).
fn fastcopy_text(ko: bool, to: &str, t: &Tally) -> (String, bool) {
    let n = group_digits(t.files);
    let files = if t.files == 1 { "file" } else { "files" };
    let mut s = match (ko, t.end) {
        (true, End::Whole) => format!("빠르게 복사 끝: 파일 {n}개 → {to}"),
        (true, End::Stop) => format!("빠르게 복사 중지함: 파일 {n}개 → {to}"),
        (true, End::Full) => format!("대상에 남은 공간이 없어 빠르게 복사를 멈춤: 파일 {n}개 → {to}"),
        (true, End::Gone) => format!("드라이브나 공유가 끊겨 빠르게 복사를 멈춤: 파일 {n}개 → {to}"),
        (false, End::Whole) => format!("Fast copy done: {n} {files} → {to}"),
        (false, End::Stop) => format!("Fast copy stopped: {n} {files} → {to}"),
        (false, End::Full) => format!("Fast copy stopped, no room left in the target: {n} {files} → {to}"),
        (false, End::Gone) => format!("Fast copy stopped, a drive or share is gone: {n} {files} → {to}"),
    };
    let (name, why) = t.first.as_ref().map_or_else(Default::default, |(name, hr)| (mid_cut(name, 60), held_text(ko, *hr)));
    let parts: [(usize, &str, &str); 5] = [
        (t.there, "{k} already there, left as they were", "이미 있는 {k}개는 그대로"),
        // not "only new and changed files": a file cut off half-way has the later date, so that would leave it too
        (t.differ, "{k} there with another size or date left too (a normal copy can replace them)", "크기·날짜가 다른 같은 이름 {k}개도 그대로 (일반 복사로 바꿀 수 있음)"),
        (t.links, "{k} links skipped", "링크 {k}개 건너뜀"),
        (t.twins, "{k} skipped, their name was taken by another pick", "고른 것끼리 이름이 겹친 {k}개 건너뜀"),
        (t.failed, "{k} failed: {name} ({why})", "{k}개 실패: {name} ({why})"),
    ];
    for (k, en, kr) in parts.into_iter().filter(|p| p.0 > 0) {
        s += " · ";
        s += &if ko { kr } else { en }.replace("{k}", &group_digits(k as u64)).replace("{why}", &why).replace("{name}", &name);
    }
    if t.failed > 0 || t.end != End::Whole {
        s += if ko { " · 다시 실행하면 빠진 것만 복사" } else { " · run it again to copy just what is missing" };
    }
    (s, t.differ + t.links + t.twins + t.failed > 0 || matches!(t.end, End::Full | End::Gone))
}

// The ⇄ menu's entry: files or folders, to another pane's folder or one chosen; while one runs, the row that stops it.
pub(crate) unsafe fn fastcopy_menu(menu: HMENU, src: usize, picked: &std::result::Result<Vec<String>, Pick>, others: &[(usize, HSTRING, String)]) {
    if ON.load(Ordering::SeqCst) {
        _ = AppendMenuW(menu, MF_STRING, ID_FASTCOPY_STOP, &HSTRING::from(tr2(M_FASTCOPY_STOP)));
        return;
    }
    folder_sub(menu, picked.is_ok(), &app(|a| a.s.paths[src].clone()), picked, others, (ID_FASTCOPY_TO, ID_FASTCOPY_CHOOSE), M_FASTCOPY);
}

// Picked from the ⇄ menu: checked again (folder_target), then on a worker in its turn for the target's disk.
pub(crate) unsafe fn fastcopy_pick(src: usize, p: usize, picked: std::result::Result<Vec<String>, Pick>, others: &[(usize, HSTRING, String)]) {
    let beep = || _ = MessageBeep(MB_ICONWARNING);
    if p == ID_FASTCOPY_STOP {
        if !ON.load(Ordering::SeqCst) {
            return beep(); // over while the menu was up
        }
        STOP.store(1, Ordering::SeqCst);
        return set_note(tr("Stopping the fast copy…", "빠르게 복사를 멈추는 중…").to_string());
    }
    let Ok(srcs) = picked else { return beep() };
    let Some(dst) = folder_target(src, &app(|a| a.s.paths[src].clone()), p, (ID_FASTCOPY_TO, ID_FASTCOPY_CHOOSE), &srcs, others, copy_why()) else { return };
    if ON.swap(true, Ordering::SeqCst) {
        return beep();
    }
    let on = Running; // let go when the work ends, or right away if it can't start
    STOP.store(0, Ordering::SeqCst);
    let (ko, to, key) = (KO.load(Ordering::Relaxed), short_name(&dst), queue_key(&srcs, &dst, false));
    let label = turn_label(ko, ("Copy {n} fast", "빠르게 복사 {n}"), srcs.len(), &dst);
    copy_job(key, label, tr("Copying several files at a time…", "파일을 여러 개씩 복사하는 중…"), move |go| {
        let _on = on;
        if !go {
            return Err(ERROR_CANCELLED.to_hresult().into());
        }
        let _log = log_copy(&srcs, &dst); // cut off from here on: the next start offers the rest
        let tally = Arc::new(Mutex::new(Tally::default()));
        *NOW.lock().unwrap_or_else(|e| e.into_inner()) = Some(tally.clone());
        // files too big for FAT32 are failures named at the end. fat_check's question isn't for here: it says Windows
        // will ask about them, and unanswered it would hold up the copies behind this one
        let cap = fat_volume(&dst).map_or(u64::MAX, |v| v.2);
        fast_copy(&srcs, &dst, cap, fat_apart(&srcs, &dst), &STOP, &tally);
        SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_PATHW, Some(HSTRING::from(dst.as_str()).as_ptr() as _), None);
        let t = tally.lock().unwrap_or_else(|e| e.into_inner());
        if t.end != End::Whole {
            off_drop(); // a stop is no warning, which would do it
        }
        Ok(fastcopy_text(ko, &to, &t))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn fastcopy_words() {
        let locked = Some(("a.db".to_string(), ERROR_SHARING_VIOLATION.to_hresult()));
        let t = Tally { files: 12345, there: 3, failed: 2, first: locked, ..Default::default() };
        assert_eq!(fastcopy_text(true, "Backup", &t), ("빠르게 복사 끝: 파일 12,345개 → Backup · 이미 있는 3개는 그대로 · 2개 실패: a.db (사용 중) · 다시 실행하면 빠진 것만 복사".into(), true));
        assert_eq!(fastcopy_text(false, "Backup", &t), ("Fast copy done: 12,345 files → Backup · 3 already there, left as they were · 2 failed: a.db (in use) · run it again to copy just what is missing".into(), true));
        assert_eq!(fastcopy_text(false, "B", &Tally { files: 1, ..Default::default() }), ("Fast copy done: 1 file → B".into(), false));
        // stopped: the user's own act, no warning
        assert_eq!(fastcopy_text(true, "B", &Tally { files: 7, end: End::Stop, ..Default::default() }), ("빠르게 복사 중지함: 파일 7개 → B · 다시 실행하면 빠진 것만 복사".into(), false));
        // a file there but not alike is never among those "already there"
        let (s, warn) = fastcopy_text(true, "B", &Tally { there: 1, differ: 2, end: End::Gone, ..Default::default() });
        assert!(warn && s.contains("이미 있는 1개는") && s.contains("크기·날짜가 다른 같은 이름 2개도"), "{s}");
    }

    fn run(srcs: &[String], dst: &str, cap: u64, stop: &AtomicI32) -> Tally {
        let tally = Mutex::new(Tally::default());
        fast_copy(srcs, dst, cap, false, stop, &tally);
        tally.into_inner().unwrap()
    }

    // Real files in a temp folder. Everything is read before the folder goes, then asserted.
    #[test]
    fn fastcopy_real_files() {
        let root = std::env::temp_dir().join(format!("grids-fastcopy-test-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        let s = |n: &str| root.join(n).to_string_lossy().into_owned();
        let put = |n: &str, b: &[u8]| {
            std::fs::create_dir_all(root.join(n).parent().unwrap()).unwrap();
            std::fs::write(root.join(n), b).unwrap();
        };
        let link = |at: &str, to: &str| std::process::Command::new("cmd").args(["/c", "mklink", "/J", &s(at), &s(to)]).output().is_ok_and(|o| o.status.success());
        let alike = |a: &str, b: &str| {
            let time = |n: &str| std::fs::metadata(root.join(n)).and_then(|m| m.modified()).ok();
            time(a).is_some() && time(a) == time(b) && std::fs::read(root.join(a)).ok() == std::fs::read(root.join(b)).ok()
        };
        let small: Vec<String> = (0..300).map(|k| format!(r"tree\d{}\f{k}.txt", k % 7)).collect();
        for (k, n) in small.iter().enumerate() {
            put(&format!(r"src\{n}"), format!("file {k}").as_bytes());
        }
        put(r"src\tree\big.bin", &vec![7u8; FAST_BIG as usize + 5]);
        put(r"src\tree\held.db", b"held");
        put(r"src\tree\old.txt", b"the new text");
        put(r"src\tree\same.txt", b"same");
        put(r"src\tree\away\x.txt", b"x"); // a junction of that name in the target
        put(r"keep\precious.txt", b"p");
        std::fs::create_dir_all(root.join("outside")).unwrap();
        put(r"dst\tree\old.txt", b"old");
        std::fs::copy(root.join(r"src\tree\same.txt"), root.join(r"dst\tree\same.txt")).unwrap(); // keeps the date
        // junctions need no rights, unlike symbolic links
        let linked = link(r"src\tree\link", "keep") && link(r"dst\tree\away", "outside") && link("alias", r"src\tree\d0");

        let (go, tops, dst) = (AtomicI32::new(0), [s(r"src\tree")], s("dst"));
        // the target inside the source by another name: nothing is copied
        let inside = run(&tops, &s("alias"), u64::MAX, &go);
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(root.join(r"src\tree\held.db")).unwrap();
        let one = run(&tops, &dst, u64::MAX, &go);
        drop(held);
        let whole = small.iter().map(String::as_str).chain([r"tree\big.bin"]).all(|n| alike(&format!(r"src\{n}"), &format!(r"dst\{n}")));
        let old = std::fs::read(root.join(r"dst\tree\old.txt")).unwrap();
        let strayed = root.join(r"dst\tree\link").exists() || root.join(r"outside\x.txt").exists();
        // again: just what was missing
        let two = run(&tops, &dst, u64::MAX, &go);
        let held_now = alike(r"src\tree\held.db", r"dst\tree\held.db");
        // a file past the file system's limit fails alone; picks of one name: the first only
        let cap = run(&[s(r"src\tree\big.bin"), s(r"src\tree\same.txt"), s(r"keep\precious.txt"), s(r"dst\tree\same.txt")], &s("outside"), FAST_BIG, &go);
        // stopped before the start, then in the middle of a big file: whole or not there at all
        let none = run(&tops, &s("keep"), u64::MAX, &AtomicI32::new(1));
        put("huge.bin", &vec![3u8; 64 << 20]);
        std::fs::create_dir_all(root.join("mid")).unwrap();
        let mid = std::thread::scope(|sc| {
            let job = sc.spawn(|| run(&[s("huge.bin")], &s("mid"), u64::MAX, &go));
            while !job.is_finished() && !root.join(r"mid\huge.bin").exists() {
                std::hint::spin_loop();
            }
            go.store(1, Ordering::SeqCst);
            job.join().unwrap()
        });
        let (left, mid_whole) = (root.join(r"mid\huge.bin").exists(), alike("huge.bin", r"mid\huge.bin"));
        let kept = std::fs::read_dir(root.join("keep")).unwrap().count();
        _ = std::fs::remove_dir_all(&root);

        assert!(linked, "no junctions made");
        assert_eq!((inside.files, inside.failed), (0, 1), "{inside:?}");
        assert_eq!((one.files, one.there, one.differ, one.links, one.failed), (301, 1, 1, 2, 1), "{one:?}");
        assert_eq!((one.end, one.first.clone()), (End::Whole, Some(("held.db".to_string(), ERROR_SHARING_VIOLATION.to_hresult()))));
        assert!(whole && !strayed, "{whole} {strayed}");
        assert_eq!(old, b"old");
        assert_eq!((two.files, two.there, two.differ, two.failed, held_now), (1, 302, 1, 0, true), "{two:?}");
        assert_eq!((cap.files, cap.failed, cap.twins, cap.end), (2, 1, 1, End::Whole), "{cap:?}");
        assert_eq!((none.files, none.end, kept), (0, End::Stop, 1), "{none:?}");
        assert_eq!((mid.files == 1, mid.failed), (left, 0), "{mid:?}");
        assert!(!left || mid_whole, "a file cut off half-way was left");
    }
}
