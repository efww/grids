use crate::unsynced::UpFail; // update.rs has one too
use crate::*;
use windows::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, SetFileAttributesW, WIN32_FIND_DATAW};

// ---------- ⇄ menu: old cloud files to online-only ----------
// Explorer's "Free up space" empties a whole folder, yesterday's file too, and doesn't say how much that gives back.
// This walks the pane's folder and its subfolders by unsynced.rs' walk (no file opened), takes only the files that are
// uploaded, here on this PC and FREE_DAYS old, says how many and how big, and after one question (Cancel by default)
// marks them as Explorer and `attrib +U` do. Emptying them is the cloud app's part, so the note says "asked".
// Like Windows Storage Sense's cloud content, macOS' Optimize Mac Storage, for one folder and seen beforehand.

pub(crate) const ID_FREEUP: usize = 1204; // ⇄ menu (1203 is ID_PHOTO_PDF)
pub(crate) const FREE_DAYS: u64 = 30;
const FREE_SHOWN: usize = 3; // the biggest files, named in the question
const DAY: u64 = 86_400 * 10_000_000; // in FILETIME ticks
const PINNED: u32 = 0x8_0000; // "Always keep on this device"
const UNPINNED: u32 = 0x10_0000; // "Free up space"
// read-only, hidden, system, archive, temporary, not indexed: what SetFileAttributesW takes of a listing's bits
const KEPT: u32 = 0x1 | 0x2 | 0x4 | 0x20 | 0x100 | 0x2000;

// a run is under way: a second press only beeps
static FREEING: AtomicBool = AtomicBool::new(false);

struct FreeingDone;
impl Drop for FreeingDone {
    fn drop(&mut self) {
        FREEING.store(false, Ordering::SeqCst);
    }
}

// Which files count as old: last used (or, with `opened` false, last changed) before `before`, a UTC FILETIME.
#[derive(Clone, Copy)]
pub(crate) struct Old {
    pub(crate) before: u64,
    pub(crate) opened: bool, // Windows keeps when a file was last opened
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Free {
    Yes,
    No,     // used lately, empty, or not on this PC anyway
    NotUp,  // old, but this version isn't in the cloud yet
    Pinned, // old, but set to stay on this PC
    Asked,  // old, marked before and not emptied yet
    Unsure,
}

fn free_file(f: &Listed, old: Old) -> Free {
    // the date made too: an old photo copied in yesterday has an old date modified
    let last = f.when.max(f.made).max(if old.opened { f.opened } else { 0 });
    if f.size == 0 || cloud_only(f.attr) || last >= old.before {
        return Free::No;
    }
    match up_file(f.state, f.attr) {
        Up::Changed | Up::New => Free::NotUp,
        Up::Unsure => Free::Unsure,
        Up::Done if f.attr & PINNED != 0 => Free::Pinned,
        Up::Done if f.attr & UNPINNED != 0 => Free::Asked,
        Up::Done => Free::Yes,
    }
}

fn free_attr(attr: u32) -> u32 {
    attr & KEPT | UNPINNED
}

#[derive(Debug)]
pub(crate) struct FreeFile {
    pub(crate) path: PathBuf,
    size: u64,
    when: u64,
}

#[derive(Debug, Default)]
pub(crate) struct FreeScan {
    pub(crate) plan: Vec<FreeFile>, // biggest first
    not_up: usize,
    pinned: usize,
    asked: usize,
    unsure: usize,
    walk: CloudWalk,
}

pub(crate) unsafe fn free_scan(top: &str, cap: usize, state: StateFn, old: Old) -> FreeScan {
    let mut s = FreeScan::default();
    s.walk = cloud_walk(top, cap, state, |_| true, |dir, files| {
        for f in files.iter().filter(|f| !up_skip(&f.name, f.attr)) {
            match free_file(f, old) {
                Free::Yes => s.plan.push(FreeFile { path: dir.join(&f.name), size: f.size, when: f.when }),
                Free::No => {}
                Free::NotUp => s.not_up += 1,
                Free::Pinned => s.pinned += 1,
                Free::Asked => s.asked += 1,
                Free::Unsure => s.unsure += 1,
            }
        }
    });
    s.plan.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    s
}

// One file marked, if its listing entry still says what the scan saw; Ok(false): it doesn't, left as it is.
// On the thread that called up_api: on another one Windows may hide the state.
unsafe fn free_one(f: &FreeFile, state: StateFn, old: Old) -> Result<bool> {
    let path = HSTRING::from(long_path(&f.path.to_string_lossy()));
    let mut d = WIN32_FIND_DATAW::default();
    let Ok(find) = FindFirstFileW(&path, &mut d) else { return Ok(false) };
    _ = FindClose(find);
    let now = listed(&d, String::new(), state(&d));
    if (now.size, now.when) != (f.size, f.when) || free_file(&now, old) != Free::Yes {
        return Ok(false);
    }
    SetFileAttributesW(&path, FILE_FLAGS_AND_ATTRIBUTES(free_attr(now.attr))).map(|_| true)
}

// NtfsDisableLastAccessUpdate: with its lowest bit set, or no value to read, the date opened can't be relied on.
unsafe fn opened_kept() -> bool {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
    let (mut v, mut n) = (0u32, 4u32);
    let key = w!("SYSTEM\\CurrentControlSet\\Control\\FileSystem");
    RegGetValueW(HKEY_LOCAL_MACHINE, key, w!("NtfsDisableLastAccessUpdate"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as _), Some(&mut n)).is_ok() && v & 1 == 0
}

// Old files left as they are, and what wasn't looked at.
fn free_left(s: &FreeScan, ko: bool) -> String {
    let rows = [
        (s.not_up, "{n} not uploaded yet", "아직 안 올라간 파일 {n}개"),
        (s.pinned, "{n} set to always stay on this device", "'항상 이 장치에 유지' 파일 {n}개"),
        (s.asked, "{n} asked for before, not emptied yet", "전에 요청했지만 아직 안 비워진 파일 {n}개"),
        (s.unsure, "{n} with an unknown state", "상태를 확인 못 한 파일 {n}개"),
    ];
    let mut v: Vec<String> = rows.into_iter().filter(|r| r.0 > 0).map(|(n, en, k)| if ko { k } else { en }.replace("{n}", &n.to_string())).collect();
    v.extend(walk_gaps(s.walk.partial, s.walk.unread, ko));
    v.join(" · ")
}

// "312 files (8.4 GB)" / "파일 312개(8.4 GB)"
pub(crate) fn free_count(n: usize, bytes: u64, ko: bool) -> String {
    match (ko, n) {
        (true, _) => format!("파일 {n}개({})", human(bytes)),
        (false, 1) => format!("1 file ({})", human(bytes)),
        (false, _) => format!("{n} files ({})", human(bytes)),
    }
}

// `cloud`: the cloud app's name, as on its toolbar button.
fn free_ask_text(cloud: &str, dir: &str, s: &FreeScan, opened: bool, ko: bool) -> String {
    let what = free_count(s.plan.len(), s.plan.iter().map(|f| f.size).sum(), ko);
    let mut t = match (ko, opened) {
        (true, true) => format!("{cloud}에서 {FREE_DAYS}일 넘게 쓰지 않은 {what}를 온라인 전용으로 바꿀까요?\n\n"),
        (true, false) => format!("{cloud}에서 {FREE_DAYS}일 넘게 고치지 않은 {what}를 온라인 전용으로 바꿀까요?\n\n최근에 열어 보기만 한 파일도 포함됩니다(이 PC는 파일을 연 날짜를 기록하지 않음).\n"),
        (false, true) => format!("Make {what} in {cloud} not used for {FREE_DAYS} days online-only?\n\n"),
        (false, false) => format!("Make {what} in {cloud} not changed for {FREE_DAYS} days online-only?\n\nFiles you only opened lately are among them (this PC doesn't record when a file is opened).\n"),
    };
    t.push_str(&if ko { format!("폴더: {dir} (하위 폴더 포함)\n\n가장 큰 파일:") } else { format!("Folder: {dir} (and its subfolders)\n\nThe biggest:") });
    for f in s.plan.iter().take(FREE_SHOWN) {
        t.push_str(&format!("\n{} ({})", mid_cut(&f.path.file_name().unwrap_or_default().to_string_lossy(), 60), human(f.size)));
    }
    t.push_str(match ko {
        true => "\n\n클라우드에는 그대로 있고, 다시 열면 내려받습니다(인터넷 필요).",
        false => "\n\nThey stay in the cloud and download again when opened (needs the internet).",
    });
    let left = free_left(s, ko);
    if !left.is_empty() {
        t.push_str(&if ko { format!("\n\n그대로 두는 것: {left}") } else { format!("\n\nLeft as they are: {left}") });
    }
    t
}

fn free_none_text(dir: &str, s: &FreeScan, opened: bool, ko: bool) -> String {
    let (name, left) = (dir_name(dir), free_left(s, ko));
    let t = match (ko, opened) {
        (true, true) => format!("{name}: 이 PC에서 비울 {FREE_DAYS}일 넘게 쓰지 않은 파일이 없음"),
        (true, false) => format!("{name}: 이 PC에서 비울 {FREE_DAYS}일 넘게 고치지 않은 파일이 없음"),
        (false, true) => format!("{name}: no files to free on this PC that weren't used for {FREE_DAYS} days"),
        (false, false) => format!("{name}: no files to free on this PC that weren't changed for {FREE_DAYS} days"),
    };
    if left.is_empty() { t } else { format!("{t} · {left}") }
}

#[derive(Debug, Default)]
struct FreeDone {
    files: usize,
    bytes: u64,
    skipped: usize, // not as the scan saw them any more
    failed: usize,
}

// "Asked", never "freed": the cloud app does that, and only while it runs.
fn free_done_text(cloud: &str, d: &FreeDone, ko: bool) -> String {
    let what = free_count(d.files, d.bytes, ko);
    let mut t = match (d.files, ko) {
        (0, true) => "온라인 전용으로 바꾸도록 요청한 파일이 없음".to_string(),
        (0, false) => "No file was asked to go online-only".to_string(),
        (_, true) => format!("{what}를 비우도록 {cloud}에 요청함 · 앱이 켜져 있으면 곧 비워집니다(열려 있는 파일은 남을 수 있음)"),
        (_, false) => format!("Asked {cloud} to free {what} · done soon if the app is running (files open now may stay)"),
    };
    for (n, en, k) in [(d.skipped, "{n} changed meanwhile, skipped", "그사이 바뀐 {n}개 건너뜀"), (d.failed, "{n} failed", "실패 {n}개")] {
        if n > 0 {
            t.push_str(" · ");
            t.push_str(&if ko { k } else { en }.replace("{n}", &n.to_string()));
        }
    }
    t
}

pub(crate) unsafe fn freeup_menu(menu: HMENU, here: &str) {
    let flags = if cloud_root(here).is_some() { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_FREEUP, &HSTRING::from(tr2(M_FREEUP)));
}

// Picked from the ⇄ menu: the folder the pane shows now, looked through and marked on a worker thread.
pub(crate) unsafe fn freeup_pick(src: usize) {
    let dir = app(|a| a.s.paths[src].clone());
    let Some(root) = cloud_root(&dir).filter(|_| !FREEING.swap(true, Ordering::SeqCst)) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let done = FreeingDone; // released when the worker ends, or right away if it can't start
    set_note(tr("Looking for old files to make online-only…", "온라인 전용으로 바꿀 오래된 파일을 찾는 중…").into());
    let ko = KO.load(Ordering::Relaxed);
    let busy = Busy::new();
    let job = std::thread::Builder::new().spawn(move || {
        let _busy = busy;
        let _done = done;
        if let Some((text, bad)) = free_work(&dir, &root, ko) {
            if bad {
                _ = MessageBeep(MB_ICONWARNING);
            }
            save_note(text, bad);
        }
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// Worker thread: the walk, one question, then the marks. The status line's text and whether it is a warning; None: cancelled.
unsafe fn free_work(dir: &str, root: &CloudReg, ko: bool) -> Option<(String, bool)> {
    let Some((info, state)) = up_api() else { return Some((up_fail_text(UpFail::Blind, ko).into(), true)) };
    if !synced(info, dir) && !synced(info, &root.path) {
        return Some((up_fail_text(UpFail::Unsupported, ko).into(), true));
    }
    let old = Old { before: now_ft().saturating_sub(FREE_DAYS * DAY), opened: opened_kept() };
    let s = free_scan(dir, UNSYNCED_CAP, state, old);
    if s.plan.is_empty() {
        return Some((free_none_text(dir, &s, old.opened, ko), s.walk.partial || s.walk.unread > 0));
    }
    let ask = free_ask_text(&root.name, dir, &s, old.opened, ko);
    if !ask_do(None, "Grids", &ask, tr("&Yes, make online-only", "온라인 전용으로 바꾸기(&Y)"), tr2(NO_CANCEL), false, false) {
        return None;
    }
    let (mut d, mut shown) = (FreeDone::default(), Instant::now());
    for (k, f) in s.plan.iter().enumerate() {
        // at most once a second: each new note is read out by screen readers
        if shown.elapsed() >= Duration::from_secs(1) {
            save_note(format!("{} {k}/{}", tr("Making files online-only…", "온라인 전용으로 바꾸는 중…"), s.plan.len()), false);
            shown = Instant::now();
        }
        match free_one(f, state, old) {
            Ok(true) => (d.files, d.bytes) = (d.files + 1, d.bytes + f.size),
            Ok(false) => d.skipped += 1,
            Err(_) => d.failed += 1,
        }
    }
    Some((free_done_text(&root.name, &d, ko), d.failed > 0 || d.files == 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: u32 = 0x9; // a placeholder, in sync

    #[test]
    fn freeup_verdicts() {
        let old = Old { before: 100, opened: true };
        let f = |state: u32, attr: u32| Listed { name: "a.mp4".into(), attr, state, size: 5, when: 10, made: 20, opened: 30 };
        for (state, attr, want) in [
            (UP, 0x420, Free::Yes),
            (UP, 0x421, Free::Yes),
            (0x1, 0x420, Free::NotUp), // changed since
            (0, 0x20, Free::NotUp),    // new
            (0xFFFF_FFFF, 0x20, Free::Unsure),
            (UP, 0x40_0420, Free::No), // online-only already
            (UP, 0x420 | PINNED, Free::Pinned),
            (UP, 0x420 | UNPINNED, Free::Asked),
        ] {
            assert_eq!(free_file(&f(state, attr), old), want, "{state:#x} {attr:#x}");
        }
        assert_eq!(free_file(&Listed { size: 0, ..f(UP, 0x420) }, old), Free::No);
        // changed, copied in or opened lately
        assert_eq!(free_file(&Listed { when: 100, ..f(UP, 0x420) }, old), Free::No);
        assert_eq!(free_file(&Listed { made: 100, ..f(UP, 0x420) }, old), Free::No);
        let seen = Listed { opened: 100, ..f(UP, 0x420) };
        assert_eq!(free_file(&seen, old), Free::No);
        assert_eq!(free_file(&seen, Old { opened: false, ..old }), Free::Yes); // the date opened isn't kept

        assert_eq!(free_attr(0x1 | 0x2 | 0x4 | 0x20 | 0x2000), 0x1 | 0x2 | 0x4 | 0x20 | 0x2000 | UNPINNED);
        assert_eq!(free_attr(0x400 | 0x4_0000 | 0x40_0000 | PINNED | 0x20), 0x20 | UNPINNED);
    }

    #[test]
    fn freeup_texts() {
        let dir = r"C:\Users\me\OneDrive\Docs";
        let file = |n: &str, size: u64| FreeFile { path: PathBuf::from(format!(r"{dir}\{n}")), size, when: 1 };
        let plan = vec![file("a.mp4", 4096), file("b.mp4", 2048), file("c.mp4", 1024), file("d.mp4", 1024)];
        let s = FreeScan { plan, not_up: 3, pinned: 2, walk: CloudWalk { unread: 1, partial: true, ..Default::default() }, ..Default::default() };
        let ko = free_ask_text("OneDrive", dir, &s, true, true);
        assert_eq!(ask_split(&ko).0, "OneDrive에서 30일 넘게 쓰지 않은 파일 4개(8.0 KB)를 온라인 전용으로 바꿀까요?");
        assert!(ko.contains("\na.mp4 (4.0 KB)\nb.mp4 (2.0 KB)\nc.mp4 (1.0 KB)\n") && !ko.contains("d.mp4") && ko.contains("인터넷 필요"), "{ko}");
        assert!(ko.ends_with("그대로 두는 것: 아직 안 올라간 파일 3개 · '항상 이 장치에 유지' 파일 2개 · 앞 200,000개 항목만 확인 · 못 읽은 폴더 1개"), "{ko}");
        // without the date opened, the big line says so and the rest starts with what that means
        let ko = free_ask_text("OneDrive", dir, &s, false, true);
        assert!(ask_split(&ko).0.contains("30일 넘게 고치지 않은") && ask_split(&ko).1.starts_with("최근에 열어 보기만 한 파일도"), "{ko}");
        let en = free_ask_text("OneDrive", dir, &s, false, false);
        assert_eq!(ask_split(&en).0, "Make 4 files (8.0 KB) in OneDrive not changed for 30 days online-only?");
        assert!(ask_split(&en).1.starts_with("Files you only opened lately") && en.contains("3 not uploaded yet · 2 set to always stay"), "{en}");

        let none = FreeScan { asked: 7, ..Default::default() };
        assert_eq!(free_none_text(dir, &none, true, true), "Docs: 이 PC에서 비울 30일 넘게 쓰지 않은 파일이 없음 · 전에 요청했지만 아직 안 비워진 파일 7개");
        assert_eq!(free_none_text(dir, &FreeScan::default(), false, false), "Docs: no files to free on this PC that weren't changed for 30 days");

        let d = FreeDone { files: 312, bytes: 2048, skipped: 2, failed: 1 };
        assert_eq!(free_done_text("OneDrive", &d, true), "파일 312개(2.0 KB)를 비우도록 OneDrive에 요청함 · 앱이 켜져 있으면 곧 비워집니다(열려 있는 파일은 남을 수 있음) · 그사이 바뀐 2개 건너뜀 · 실패 1개");
        let d = FreeDone { files: 1, bytes: 2048, ..Default::default() };
        assert_eq!(free_done_text("OneDrive", &d, false), "Asked OneDrive to free 1 file (2.0 KB) · done soon if the app is running (files open now may stay)");
        assert_eq!(free_done_text("OneDrive", &FreeDone { failed: 1, ..Default::default() }, true), "온라인 전용으로 바꾸도록 요청한 파일이 없음 · 실패 1개");
    }

    // Names starting "new" play files not uploaded yet; everything else is in sync.
    unsafe extern "system" fn fake_state(d: *const WIN32_FIND_DATAW) -> u32 {
        if (*d).cFileName.starts_with(&"new".encode_utf16().collect::<Vec<_>>()) { 0 } else { UP }
    }

    // Real files on the test machine: the mark goes on, the other attributes, the date and the content stay.
    #[test]
    fn freeup_real_files() {
        use std::os::windows::fs::MetadataExt;
        let top = std::env::temp_dir().join(format!("grids-freeup-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(top.join("sub")).unwrap();
        for (f, text) in [("a.txt", "hello"), ("new.txt", "hello"), ("empty.txt", ""), ("~$a.docx", "hello"), (r"sub\b.txt", "hello, hello")] {
            std::fs::write(top.join(f), text).unwrap();
        }
        let b = top.join(r"sub\b.txt");
        let set = |a: u32| unsafe { SetFileAttributesW(&HSTRING::from(b.as_path()), FILE_FLAGS_AND_ATTRIBUTES(a)) }.unwrap();
        set(0x1 | 0x2 | 0x20 | 0x2000);
        let old = Old { before: u64::MAX, opened: false };
        unsafe {
            let s = free_scan(&top.to_string_lossy(), UNSYNCED_CAP, fake_state, old);
            let got: Vec<_> = s.plan.iter().map(|f| f.path.clone()).collect();
            assert_eq!(got, [b.clone(), top.join("a.txt")], "{s:?}"); // the bigger one first
            assert_eq!((s.not_up, s.walk.unread, s.walk.partial), (1, 0, false), "{s:?}");
            let was = std::fs::metadata(&b).unwrap();
            assert!(free_one(&s.plan[0], fake_state, old).unwrap());
            let m = std::fs::metadata(&b).unwrap();
            assert_eq!(m.file_attributes() & KEPT, 0x1 | 0x2 | 0x20 | 0x2000);
            assert_eq!((m.last_write_time(), std::fs::read(&b).unwrap()), (was.last_write_time(), b"hello, hello".to_vec()));
            if m.file_attributes() & UNPINNED == 0 {
                println!("skipped: this file system doesn't keep the mark");
            } else {
                assert!(!free_one(&s.plan[0], fake_state, old).unwrap()); // marked already
            }
            // changed since the walk, then gone: left alone
            std::fs::write(top.join("a.txt"), "hello again").unwrap();
            assert!(!free_one(&s.plan[1], fake_state, old).unwrap());
            std::fs::remove_file(top.join("a.txt")).unwrap();
            assert!(!free_one(&s.plan[1], fake_state, old).unwrap());
        }
        set(0x80);
        _ = std::fs::remove_dir_all(&top);
    }
}
