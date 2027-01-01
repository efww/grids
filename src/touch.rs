use crate::*;
use std::collections::HashMap;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::time::{SystemTime, UNIX_EPOCH};

// ---------- ⇄ menu: the selected files' or folders' date modified ----------
// Photos copied off a phone, a cloud folder, a mail or a ZIP carry the day they were copied as their date modified,
// so every sort by date mixes them up. This sets the date modified (only it: created and accessed stay) to each
// photo's or video's date taken, or to now (touch), after one question (Cancel by default). SetFileTime has no Explorer undo, so
// the last run is kept in memory until Grids closes: "Undo" puts back only the files still at the date Grids wrote.
// Like Directory Opus' Set date from metadata, XYplorer's Timestamp, Total Commander's Change attributes, Unix touch.
// Folders, which often carry the day they were unpacked, synced or copied, get the date of the newest file in them,
// subfolders too (NirSoft FolderTimeUpdate; what robocopy /DCOPY:T would have kept).

// ⇄ menu commands: ID_TOUCH + 0 to the date taken, + 1 to now, + 2 undo (1163 is ID_LINK, 1170 a timer)
pub(crate) const ID_TOUCH: usize = 1164;
pub(crate) const TOUCH_ITEMS: usize = 3;
pub(crate) const ID_TOUCH_DIRS: usize = 1200; // folders to their newest file's date (1167 is the view menu's, 1199 ID_PRINT)

pub(crate) fn is_touch_pick(p: usize) -> bool {
    (ID_TOUCH..ID_TOUCH + TOUCH_ITEMS).contains(&p) || p == ID_TOUCH_DIRS
}

// touch_pick's k for a command: 0 date taken, 1 now, 2 undo, 3 folders to their newest file's date.
pub(crate) fn touch_kind(p: usize) -> usize {
    if p == ID_TOUCH_DIRS { 3 } else { p - ID_TOUCH }
}

// a run (or an undo) is under way: the entries are grey meanwhile
static TOUCHING: AtomicBool = AtomicBool::new(false);
// Grids is closing: a look through the folders ends, nothing asked. Cleared by the next run.
pub(crate) static TOUCH_STOP: AtomicBool = AtomicBool::new(false);

struct TouchingDone;
impl Drop for TouchingDone {
    fn drop(&mut self) {
        TOUCHING.store(false, Ordering::SeqCst);
    }
}

// One file changed: its date modified before, and the one Grids wrote (read back: FAT32, exFAT and NAS drives round it).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stamp {
    pub(crate) path: String,
    pub(crate) before: u64,
    pub(crate) put: u64,
}

// The last run's folder, the files it changed there and whether they are folders, until Grids closes.
static LAST: Mutex<Option<(String, Vec<Stamp>, bool)>> = Mutex::new(None);

// How many files the last run changed in `here` (0: nothing to undo there).
fn undo_count(here: &str) -> usize {
    LAST.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|(d, ..)| same_dir(d, here)).map_or(0, |(_, s, _)| s.len())
}

// FILETIME (100 ns since 1601, UTC) and SystemTime both ways.
const UNIX_FT: u64 = 116_444_736_000_000_000;

pub(crate) fn ft_time(ft: u64) -> SystemTime {
    let d = |t: u64| Duration::new(t / 10_000_000, (t % 10_000_000) as u32 * 100);
    if ft >= UNIX_FT { UNIX_EPOCH + d(ft - UNIX_FT) } else { UNIX_EPOCH - d(UNIX_FT - ft) }
}

pub(crate) fn time_ft(t: SystemTime) -> u64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => UNIX_FT + d.as_secs() * 10_000_000 + d.subsec_nanos() as u64 / 100,
        Err(e) => UNIX_FT.saturating_sub(e.duration().as_secs() * 10_000_000 + e.duration().subsec_nanos() as u64 / 100),
    }
}

// Which entries are live, by touch_kind. `ok`: files only, all in one file system folder (org_ok); `photos`: one of
// them a photo; `dirs`: folders only, in one folder too; `undo`: files or folders the last run changed in this folder.
pub(crate) fn touch_live(ok: bool, photos: bool, dirs: bool, undo: usize, busy: bool) -> [bool; 4] {
    [ok && photos && !busy, ok && !busy, undo > 0 && !busy, dirs && !busy]
}

// "Change the date modified of the selected items ▸ Photos, videos: to the date taken / To now / Folders: to the newest file's
// date inside / Undo the dates just changed (34)"
pub(crate) unsafe fn touch_menu(menu: HMENU, ok: bool, photos: bool, dirs: bool, here: &str) {
    let Ok(sub) = CreatePopupMenu() else { return };
    let undo = undo_count(here);
    let live = touch_live(ok, photos, dirs, undo, TOUCHING.load(Ordering::SeqCst));
    // no letter of its own and grey; its first letter is none of P / N / F / U
    let hint = tr("Only the date modified changes, the date created stays", "수정한 날짜만 바꿈, 만든 날짜는 그대로");
    _ = AppendMenuW(sub, MF_STRING | MF_GRAYED, 0, &HSTRING::from(hint));
    _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
    let names = [
        (ID_TOUCH, tr("&Photos, videos: to the date taken", "사진·동영상은 찍은 날짜로(&P)").to_string()),
        (ID_TOUCH + 1, tr("To &now", "지금 시각으로(&N)").to_string()),
        (ID_TOUCH_DIRS, tr("&Folders: to the newest file's date inside", "폴더는 안의 최근 파일 날짜로(&F)").to_string()),
        (ID_TOUCH + 2, match (undo, KO.load(Ordering::Relaxed)) {
            (0, ko) => if ko { "방금 바꾼 날짜 되돌리기(&U)" } else { "&Undo the dates just changed" }.to_string(),
            (n, true) => format!("방금 바꾼 날짜 되돌리기(&U) ({n}개)"),
            (n, false) => format!("&Undo the dates just changed ({n})"),
        }),
    ];
    for (id, name) in names {
        let flags = if live[touch_kind(id)] { MF_STRING } else { MF_STRING | MF_GRAYED };
        _ = AppendMenuW(sub, flags, id, &HSTRING::from(name));
    }
    let flags = if live.contains(&true) { MF_POPUP } else { MF_POPUP | MF_GRAYED };
    _ = AppendMenuW(menu, flags, sub.0 as usize, &HSTRING::from(tr2(M_TOUCH)));
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct TouchCount {
    pub(crate) dirs: bool,     // folders, not files
    pub(crate) done: usize,
    pub(crate) no_date: usize, // not a photo or video, or one without a date taken
    pub(crate) online: usize,  // online-only cloud files: the date taken would download them
    pub(crate) same: usize,    // already at that date
    pub(crate) empty: usize,   // this and the next two: FolderPlan's
    pub(crate) unread: usize,
    pub(crate) links: usize,
    pub(crate) changed: usize, // undo: changed again since Grids wrote it, left alone
    pub(crate) failed: usize,  // couldn't be opened or written (in use, read-only drive, gone)
    pub(crate) first_failed: String,
}

impl TouchCount {
    fn noun(&self, n: usize) -> &'static str {
        match (self.dirs, n) {
            (true, 1) => "folder",
            (true, _) => "folders",
            (false, 1) => "file",
            (false, _) => "files",
        }
    }

    fn fail(&mut self, path: &str) {
        if self.failed == 0 {
            self.first_failed = mid_cut(path.rsplit('\\').next().unwrap_or(path), 40);
        }
        self.failed += 1;
    }
}

// The one question. `from`: the first item's name and its date now (date taken and folders), `to` the date it gets.
pub(crate) fn touch_ask_text(ko: bool, n: usize, from: Option<(&str, &str)>, to: &str, c: &TouchCount, dropped: usize) -> String {
    let mut t = match (from, ko) {
        (Some(_), true) if c.dirs => format!("폴더 {n}개(하위 폴더 포함)의 수정한 날짜를 안의 가장 최근 파일 날짜로 바꿀까요?"),
        (Some(_), false) if c.dirs => format!("Change the date modified of {n} {} (subfolders included) to the date of the newest file inside?", c.noun(n)),
        (Some(_), true) => format!("사진·동영상 {n}개의 수정한 날짜를 찍은 날짜로 바꿀까요?"),
        (Some(_), false) => format!("Change the date modified of {n} {} to the date taken?", if n == 1 { "photo or video" } else { "photos and videos" }),
        (None, true) => format!("파일 {n}개의 수정한 날짜를 지금 시각({to})으로 바꿀까요?"),
        (None, false) => format!("Change the date modified of {n} {} to now ({to})?", c.noun(n)),
    };
    if let Some((name, was)) = from {
        t.push_str(&if ko { format!("\n(예: {name}  {was} → {to})") } else { format!("\n(e.g. {name}  {was} → {to})") });
    }
    let same = match c.dirs {
        true => (c.same, "{n} folder(s) already have that date.", "이미 그 날짜인 폴더 {n}개는 그대로 둡니다."),
        false => (c.same, "{n} file(s) already have that date.", "이미 그 날짜인 파일 {n}개는 그대로 둡니다."),
    };
    let lines = [
        (c.no_date, "{n} file(s) without a date taken stay as they are.", "찍은 날짜가 없는 파일 {n}개는 그대로 둡니다."),
        (c.online, "{n} online-only cloud file(s) aren't downloaded for this and stay.", "클라우드 온라인 전용 파일 {n}개는 내려받지 않고 그대로 둡니다."),
        same,
        (c.empty, "{n} folder(s) with no file to go by stay as they are.", "기준이 될 파일이 없는 폴더 {n}개는 그대로 둡니다."),
        (c.unread, "{n} folder(s) that couldn't be read to the end (or hold one) stay.", "끝까지 읽지 못한 폴더와 그 상위 폴더 {n}개는 그대로 둡니다."),
        (c.links, "{n} selected link(s), hidden, system or online-only folder(s) stay.", "고른 것 중 링크·숨김·시스템·온라인 전용 폴더 {n}개는 그대로 둡니다."),
        (dropped, "The {n} date(s) changed earlier can't be undone after this.", "앞서 바꾼 {n}개는 이제 되돌릴 수 없게 됩니다."),
    ];
    for (i, (k, en, kr)) in lines.into_iter().filter(|l| l.0 > 0).enumerate() {
        t.push_str(if i == 0 { "\n\n" } else { "\n" });
        t.push_str(&if ko { kr } else { en }.replace("{n}", &k.to_string()));
    }
    t.push_str(match ko {
        true => "\n\n만든 날짜는 그대로입니다. Ctrl+Z로는 되돌릴 수 없고, Grids를 끄기 전까지 같은 메뉴의 ‘방금 바꾼 날짜 되돌리기’로 되돌릴 수 있습니다.",
        false => "\n\nThe date created stays. Ctrl+Z can't undo this; until Grids closes, the same menu's “Undo the dates just changed” can.",
    });
    t
}

// The status line once it is over (`undo`: the dates put back).
pub(crate) fn touch_done_text(ko: bool, undo: bool, c: &TouchCount) -> String {
    let mut t = match (ko, undo, c.done) {
        (true, false, 0) => "바꾼 날짜 없음".to_string(),
        (true, true, 0) => "되돌린 날짜 없음".to_string(),
        (true, false, n) if c.dirs => format!("폴더 {n}개의 날짜를 맞춤"),
        (true, true, n) if c.dirs => format!("폴더 {n}개의 날짜를 되돌림"),
        (true, false, n) => format!("수정한 날짜를 바꿈: {n}개"),
        (true, true, n) => format!("수정한 날짜를 되돌림: {n}개"),
        (false, false, 0) => "No date modified changed".to_string(),
        (false, true, 0) => "No date modified put back".to_string(),
        (false, false, n) => format!("Changed the date modified of {n} {}", c.noun(n)),
        (false, true, n) => format!("Put back the date modified of {n} {}", c.noun(n)),
    };
    let parts = [
        (c.no_date, "{n} skipped (no date taken)", "건너뜀 {n} (찍은 날짜 없음)"),
        (c.online, "{n} online-only, skipped", "온라인 전용 {n}"),
        (c.same, "{n} already that date", "이미 같은 날짜 {n}"),
        (c.empty, "{n} empty, left as they are", "빈 폴더 {n}개는 그대로"),
        (c.unread, "{n} not read to the end, left as they are", "못 읽은 폴더 {n}개는 그대로"),
        (c.links, "{n} links or hidden folders skipped", "링크·숨김 폴더 {n}개 건너뜀"),
        (c.changed, "{n} changed since, left as they are", "그 사이 바뀐 {n}개는 그대로"),
    ];
    for (n, en, k) in parts.into_iter().filter(|p| p.0 > 0) {
        t.push_str(" · ");
        t.push_str(&if ko { k } else { en }.replace("{n}", &n.to_string()));
    }
    if c.failed > 0 {
        let f = &c.first_failed;
        t.push_str(&if ko { format!(" · 실패 {} ({f})", c.failed) } else { format!(" · {} failed ({f})", c.failed) });
    }
    t
}

// What a file changed again gets as its "before": still at the date the last run wrote, the date from before that
// run (so two runs in a row undo to the very first); otherwise the date it has now.
pub(crate) fn carried(old: &HashMap<String, &Stamp>, path: &str, now: u64) -> Option<u64> {
    old.get(&path.to_lowercase()).filter(|s| s.put == now).map(|s| s.before)
}

// Undo puts a file back only while it still has the date Grids wrote: one edited since keeps its new date.
pub(crate) fn may_undo(s: &Stamp, now: u64) -> bool {
    s.put == now
}

// Opened for its attributes only (no read or write of the data: a read-only file goes too), shared with any reader,
// writer or deleter; the date modified written, then read back once the handle is closed (FAT32 and NAS drives
// round it only as it is stored). A folder opens only with FILE_FLAG_BACKUP_SEMANTICS; to a file it makes no difference.
pub(crate) fn write_date(path: &str, ft: u64) -> std::io::Result<u64> {
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    {
        let f = std::fs::File::options().access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path)?;
        f.set_modified(ft_time(ft))?;
    }
    Ok(read_date(path).unwrap_or(ft))
}

// The date it has now.
pub(crate) fn read_date(path: &str) -> std::io::Result<u64> {
    std::fs::metadata(path).map(|m| m.last_write_time())
}

// What folder_dates found for the selected folders and their subfolders.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct FolderPlan {
    pub(crate) list: Vec<(String, u64, u64)>, // (folder, its date now, its newest file's), the outermost first
    pub(crate) same: Vec<(String, u64)>,      // already at that date
    pub(crate) empty: usize,                  // no file to go by
    pub(crate) unread: usize,                 // not read to the end, or holding such a folder: a newer file may be in there
    pub(crate) links: usize,                  // selected, but a link, hidden, system or online-only (keep_dir)
}

// The date each folder gets: its newest file's, subfolders included. Only the listings' dates are read: no file is
// opened or downloaded. keep_dir's folders and .git aren't entered and don't count, nor do junk files, desktop.ini and
// dates in the future. None: over `cap` items, `stop` (asked at each one) said so, or the drive dropped off.
pub(crate) fn folder_dates(tops: &[String], cap: usize, stop: &mut dyn FnMut(usize) -> bool) -> Option<FolderPlan> {
    let (mut plan, mut seen, now) = (FolderPlan::default(), 0, time_ft(SystemTime::now()));
    let mut over = || {
        seen += 1;
        seen > cap || stop(seen)
    };
    for t in tops {
        match std::fs::symlink_metadata(t) {
            Ok(m) if plain_dir(m.file_attributes()) => _ = walk_dates(Path::new(t), m.last_write_time(), 0, now, &mut over, &mut plan)?,
            Ok(_) => plan.links += 1,
            Err(_) => plan.unread += 1,
        }
    }
    // something couldn't be read: not even the folder they are in means the drive or share is gone
    if plan.unread > 0 && !tops.first().and_then(|t| Path::new(t).parent()).is_some_and(|d| std::fs::read_dir(d).is_ok()) {
        return None;
    }
    plan.list.sort_by_key(|f| f.0.matches('\\').count());
    Some(plan)
}

// (the newest file's date in `dir` and below, 0 for none; whether all of it was read). `at`: the folder's own date.
fn walk_dates(dir: &Path, at: u64, depth: usize, now: u64, over: &mut dyn FnMut() -> bool, plan: &mut FolderPlan) -> Option<(u64, bool)> {
    let (mut newest, mut whole, mut cut) = (0, true, false);
    match std::fs::read_dir(dir) {
        Ok(list) if depth <= EMPTY_DEPTH => {
            for e in until_err(list, &mut cut) {
                if over() {
                    return None;
                }
                let (Ok(m), Ok(kind)) = (e.metadata(), e.file_type()) else {
                    whole = false;
                    continue;
                };
                let (attr, name, t) = (m.file_attributes(), e.file_name(), m.last_write_time());
                if attr & 0x10 != 0 {
                    if !keep_dir(attr) && !name.eq_ignore_ascii_case(".git") {
                        let (t, all) = walk_dates(&e.path(), t, depth + 1, now, over, plan)?;
                        newest = newest.max(t);
                        whole &= all;
                    }
                    continue;
                }
                // is_file: no symbolic link. A small ._ file counts as a Mac's without a look inside
                let name = name.to_string_lossy();
                if kind.is_file() && t <= now && !name.eq_ignore_ascii_case("desktop.ini") && junk_kind(&name, m.len(), || true).is_none() {
                    newest = newest.max(t);
                }
            }
        }
        _ => whole = false,
    }
    whole &= !cut;
    let path = || dir.to_string_lossy().into_owned();
    match newest {
        _ if !whole => plan.unread += 1,
        0 => plan.empty += 1,
        t if t == at => plan.same.push((path(), at)),
        t => plan.list.push((path(), at, t)),
    }
    Some((newest, whole))
}

// Picked from the ⇄ menu: k is touch_kind's. The selection it counted, checked again here; the files
// are looked at on a worker thread.
pub(crate) unsafe fn touch_pick(src: usize, k: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let here = app(|a| a.s.paths[src].clone());
    // undo: the folder of the last run, which the pane shows now
    let ok = match k {
        2 => undo_count(&here) > 0,
        _ => org_ok(&picked, true, &here) && (k != 0 ||picked.as_ref().is_ok_and(|p| p.iter().any(|f| shot_ext(f)))),
    };
    if !ok || TOUCHING.swap(true, Ordering::SeqCst) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    TOUCH_STOP.store(false, Ordering::SeqCst);
    let done = TouchingDone; // released when the worker ends, or right away if it can't start
    set_note(tr("Reading dates…", "날짜 읽는 중…").to_string());
    let ko = KO.load(Ordering::Relaxed);
    let busy = Busy::new();
    let files = picked.unwrap_or_default();
    // the files' own folder (org_ok: all in one), which is what undo looks for
    let dir = if k == 2 { here } else { common_parent(&files).unwrap_or(here) };
    let job = std::thread::Builder::new().spawn(move || {
        let _busy = busy;
        let _done = done;
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let c = if k == 2 { undo_work(ko) } else { touch_work(&files, &dir, k == 0, k == 3, ko) };
        if let Some(c) = c {
            let bad = c.failed > 0 || c.done == 0;
            if bad {
                _ = MessageBeep(MB_ICONWARNING);
            }
            save_note(touch_done_text(ko, k == 2, &c), bad);
            // the date column and a sort by date catch up at once
            let wide = HSTRING::from(dir.as_str());
            SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_PATHW, Some(wide.as_ptr() as _), None);
        }
        if com {
            CoUninitialize();
        }
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

fn progress(ko: bool, k: usize, n: usize, shown: &mut Instant) {
    // the status line at most once a second: each new note is read out by screen readers
    if k > 0 && shown.elapsed() >= Duration::from_secs(1) {
        save_note(if ko { format!("날짜 바꾸는 중… {k}/{n}") } else { format!("Changing dates… {k}/{n}") }, false);
        *shown = Instant::now();
    }
}

// Worker thread: each file's (`dirs`: folder's) new date, one question, then the dates. None: nothing done (cancelled, or nothing to do and said so).
unsafe fn touch_work(files: &[String], dir: &str, taken: bool, dirs: bool, ko: bool) -> Option<TouchCount> {
    let mut c = TouchCount { dirs, ..Default::default() };
    let mut plan: Vec<(String, u64, Option<u64>)> = Vec::new(); // (file, date modified now, date taken or the newest file's)
    let mut same: Vec<(String, u64)> = Vec::new(); // already at that date
    if dirs {
        let mut shown = Instant::now();
        let found = folder_dates(files, EMPTY_CAP, &mut |seen| {
            if shown.elapsed() >= Duration::from_secs(1) {
                shown = Instant::now();
                let n = crate::preview::group_digits(seen as u64);
                save_note(if ko { format!("폴더 안의 날짜 읽는 중… {n}개 확인") } else { format!("Reading dates in the folders… {n} checked") }, false);
            }
            TOUCH_STOP.load(Ordering::SeqCst)
        });
        if TOUCH_STOP.load(Ordering::SeqCst) {
            return None;
        }
        let Some(found) = found else {
            _ = MessageBeep(MB_ICONWARNING);
            save_note(tr("No dates changed: over 200,000 items in the folders, or the drive dropped off", "바꾼 날짜 없음: 폴더 안의 항목이 20만 개를 넘거나 드라이브 연결이 끊겼습니다").to_string(), true);
            return None;
        };
        plan = found.list.into_iter().map(|(f, now, t)| (f, now, Some(t))).collect();
        (same, c.empty, c.unread, c.links) = (found.same, found.empty, found.unread, found.links);
    }
    for f in if dirs { &[][..] } else { files } {
        let Ok(m) = std::fs::metadata(f) else {
            c.fail(f); // gone since the menu
            continue;
        };
        if m.is_dir() {
            _ = MessageBeep(MB_ICONWARNING); // became a folder since the menu: nothing is changed
            return None;
        }
        let now = m.last_write_time();
        if held_cloud_only(m.file_attributes()) {
            c.online += 1;
            continue;
        }
        if !taken {
            plan.push((f.clone(), now, None));
            continue;
        }
        match shot_ext(f).then(|| date_taken_ft(f)).flatten() {
            None => c.no_date += 1,
            Some(t) if t == now => same.push((f.clone(), now)),
            Some(t) => plan.push((f.clone(), now, Some(t))),
        }
    }
    c.same = same.len();
    if plan.is_empty() {
        let why = match (taken, c.same > 0) {
            _ if dirs => &touch_done_text(ko, false, &c), // how many were left alone, and why
            (true, true) => tr("The selected photos' and videos' date modified is already their date taken", "선택한 사진·동영상의 수정한 날짜가 이미 찍은 날짜와 같습니다"),
            (true, false) => tr("None of the selected files has a date taken", "선택한 파일 가운데 찍은 날짜가 있는 것이 없습니다"),
            (false, _) => tr("None of the selected files can be changed here", "선택한 파일 가운데 바꿀 수 있는 것이 없습니다"),
        };
        _ = MessageBeep(MB_ICONWARNING);
        save_note(why.to_string(), true);
        return None;
    }
    // the last run's files: still at the date it wrote, they keep their first "before"; the others can't be undone after this
    // (a copy: the record itself is replaced only once something was written)
    let old = LAST.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|(_, s, _)| s.clone()).unwrap_or_default();
    let by_path: HashMap<String, &Stamp> = old.iter().map(|s| (s.path.to_lowercase(), s)).collect();
    let kept = plan.iter().filter(|(f, now, _)| carried(&by_path, f, *now).is_some()).count()
        + same.iter().filter(|(f, now)| carried(&by_path, f, *now).is_some()).count();
    let (first, was, t) = &plan[0];
    let name = first.rsplit('\\').next().unwrap_or(first);
    let was = date_min(local_date(*was));
    let (from, to) = match t {
        Some(t) => (Some((name, was.as_str())), date_min(local_date(*t))),
        None => (None, date_min(local_date(time_ft(SystemTime::now())))),
    };
    let ask = touch_ask_text(ko, plan.len(), from, &to, &c, old.len().saturating_sub(kept));
    if !ask_do(None, "Grids", &ask, tr("&Yes, change dates", "날짜 바꾸기(&Y)"), tr2(NO_CANCEL), false, false) {
        return None;
    }
    let now_ft = time_ft(SystemTime::now()); // "now" is when the question was answered
    // files already at their date taken that the last run wrote stay undoable
    let mut stamps: Vec<Stamp> = same.iter().filter_map(|(f, now)| by_path.get(&f.to_lowercase()).filter(|s| s.put == *now).map(|s| (*s).clone())).collect();
    let mut shown = Instant::now();
    for (k, (f, _, t)) in plan.iter().enumerate() {
        progress(ko, k, plan.len(), &mut shown);
        // the question may have stood a while: still a file, still on this PC; a folder not a link now (its target would change)
        let m = match dirs {
            true => std::fs::symlink_metadata(f).ok().filter(|m| plain_dir(m.file_attributes())),
            false => std::fs::metadata(f).ok().filter(|m| m.is_file()),
        };
        let Some(m) = m else {
            c.fail(f);
            continue;
        };
        if held_cloud_only(m.file_attributes()) {
            c.online += 1;
            continue;
        }
        let was = m.last_write_time();
        match write_date(f, t.unwrap_or(now_ft)) {
            Ok(put) => {
                c.done += 1;
                stamps.push(Stamp { path: f.clone(), before: carried(&by_path, f, was).unwrap_or(was), put });
            }
            Err(_) => c.fail(f),
        }
    }
    // nothing written: the last run stays undoable as it was
    if c.done > 0 {
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((dir.to_string(), stamps, dirs));
    }
    Some(c)
}

// Worker thread: the last run's files back to their old date, each only while it still has the date Grids wrote.
unsafe fn undo_work(ko: bool) -> Option<TouchCount> {
    let (dir, stamps, dirs) = LAST.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    let mut c = TouchCount { dirs, ..Default::default() };
    let mut shown = Instant::now();
    let mut left: Vec<Stamp> = Vec::new(); // failed: they stay to be undone again
    for (k, s) in stamps.iter().enumerate() {
        progress(ko, k, stamps.len(), &mut shown);
        match read_date(&s.path) {
            Ok(now) if !may_undo(s, now) => c.changed += 1,
            Ok(_) => match write_date(&s.path, s.before) {
                Ok(_) => c.done += 1,
                Err(_) => {
                    c.fail(&s.path);
                    left.push(s.clone());
                }
            },
            Err(_) => {
                c.fail(&s.path);
                left.push(s.clone());
            }
        }
    }
    if !left.is_empty() {
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((dir, left, dirs));
    }
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_ids_and_menu() {
        assert!(is_touch_pick(ID_TOUCH_DIRS) && is_shell_pick(ID_TOUCH_DIRS) && open_in_pick(ID_TOUCH_DIRS) == OpenPick::Shell);
        assert_eq!([ID_TOUCH, ID_TOUCH + 1, ID_TOUCH + 2, ID_TOUCH_DIRS].map(touch_kind), [0, 1, 2, 3]);
        assert!(is_touch_pick(ID_TOUCH) &&is_touch_pick(ID_TOUCH + 2) && !is_touch_pick(ID_TOUCH + 3) && !is_touch_pick(ID_LINK));
        for k in 0..TOUCH_ITEMS {
            assert!(is_shell_pick(ID_TOUCH + k) && open_in_pick(ID_TOUCH + k) == OpenPick::Shell);
        }
        // nothing else of the ⇄ menu or the main timers on these numbers
        assert!(!is_org_pick(ID_TOUCH) && !is_photo_pick(ID_TOUCH) && ID_TOUCH > ID_LINK && ID_TOUCH + TOUCH_ITEMS <= 1170);
        // [date taken, now, undo, folders]
        assert_eq!(touch_live(true, true, false, 0, false), [true, true, false, false]);
        assert_eq!(touch_live(true, false, false, 0, false), [false, true, false, false]); // no photo selected
        assert_eq!(touch_live(false, true, false, 3, false), [false, false, true, false]); // files and folders, undo still there
        assert_eq!(touch_live(false, false, true, 0, false), [false, false, false, true]); // folders only
        assert_eq!(touch_live(true, true, true, 3, true), [false; 4]); // one runs
        assert!(!same_dir(r"C:\a", r"C:\ab") && same_dir(r"C:\Photos\", r"c:\photos") && same_dir(r"E:\", "e:"));
    }

    #[test]
    fn touch_question() {
        let c = TouchCount { no_date: 3, ..Default::default() };
        let ko = touch_ask_text(true, 37, Some(("IMG_1234.jpg", "2026-11-28 10:03")), "2024-07-14 09:12", &c, 0);
        assert!(ko.starts_with("사진·동영상 37개의 수정한 날짜를 찍은 날짜로 바꿀까요?\n(예: IMG_1234.jpg  2026-11-28 10:03 → 2024-07-14 09:12)\n\n찍은 날짜가 없는 파일 3개는 그대로 둡니다.\n\n"), "{ko}");
        assert!(ko.contains("Ctrl+Z로는 되돌릴 수 없고") && ko.contains("‘방금 바꾼 날짜 되돌리기’") && !ko.contains("앞서"));
        let en = touch_ask_text(false, 1, Some(("a.jpg", "2026-11-28 10:03")), "2024-07-14 09:12", &TouchCount::default(), 2);
        assert!(en.starts_with("Change the date modified of 1 photo or video to the date taken?\n(e.g. a.jpg  2026-11-28 10:03 → 2024-07-14 09:12)\n\nThe 2 date(s) changed earlier can't be undone after this.\n\n"), "{en}");
        assert!(en.contains("“Undo the dates just changed”") && !en.contains("without a date taken"));
        let c = TouchCount { online: 2, ..Default::default() };
        let now = touch_ask_text(false, 12, None, "2026-12-10 14:30", &c, 0);
        assert!(now.starts_with("Change the date modified of 12 files to now (2026-12-10 14:30)?\n\n2 online-only cloud file(s)"), "{now}");
        assert!(touch_ask_text(true, 12, None, "2026-12-10 14:30", &c, 0).starts_with("파일 12개의 수정한 날짜를 지금 시각(2026-12-10 14:30)으로 바꿀까요?\n\n클라우드 온라인 전용 파일 2개"));
    }

    #[test]
    fn touch_done_texts() {
        let c = TouchCount { done: 34, no_date: 3, failed: 1, first_failed: "report.docx".into(), ..Default::default() };
        assert_eq!(touch_done_text(true, false, &c), "수정한 날짜를 바꿈: 34개 · 건너뜀 3 (찍은 날짜 없음) · 실패 1 (report.docx)");
        assert_eq!(touch_done_text(false, false, &c), "Changed the date modified of 34 files · 3 skipped (no date taken) · 1 failed (report.docx)");
        let u = TouchCount { done: 30, changed: 2, ..Default::default() };
        assert_eq!(touch_done_text(true, true, &u), "수정한 날짜를 되돌림: 30개 · 그 사이 바뀐 2개는 그대로");
        assert_eq!(touch_done_text(false, true, &u), "Put back the date modified of 30 files · 2 changed since, left as they are");
        assert_eq!(touch_done_text(false, false, &TouchCount { done: 1, ..Default::default() }), "Changed the date modified of 1 file");
        assert_eq!(touch_done_text(true, true, &TouchCount::default()), "되돌린 날짜 없음");
    }

    #[test]
    fn touch_folder_texts() {
        let c = TouchCount { dirs: true, same: 4, empty: 2, unread: 1, links: 3, ..Default::default() };
        let ko = touch_ask_text(true, 37, Some(("2024 여행", "2026-12-31 10:03")), "2024-07-14 09:12", &c, 5);
        assert!(ko.starts_with("폴더 37개(하위 폴더 포함)의 수정한 날짜를 안의 가장 최근 파일 날짜로 바꿀까요?\n(예: 2024 여행  2026-12-31 10:03 → 2024-07-14 09:12)\n\n이미 그 날짜인 폴더 4개는 그대로 둡니다.\n기준이 될 파일이 없는 폴더 2개는"), "{ko}");
        assert!(ko.contains("상위 폴더 1개는") && ko.contains("온라인 전용 폴더 3개는") && ko.contains("앞서 바꾼 5개는") && !ko.contains("사진"), "{ko}");
        let en = touch_ask_text(false, 1, Some(("Trip", "2026-12-31 10:03")), "2024-07-14 09:12", &c, 0);
        assert!(en.starts_with("Change the date modified of 1 folder (subfolders included) to the date of the newest file inside?\n(e.g. Trip  2026-12-31 10:03 → 2024-07-14 09:12)\n\n4 folder(s) already have that date.\n2 folder(s) with no file to go by"), "{en}");
        let c = TouchCount { dirs: true, done: 37, empty: 2, ..Default::default() };
        assert_eq!(touch_done_text(true, false, &c), "폴더 37개의 날짜를 맞춤 · 빈 폴더 2개는 그대로");
        assert_eq!(touch_done_text(false, false, &c), "Changed the date modified of 37 folders · 2 empty, left as they are");
        let u = TouchCount { dirs: true, done: 36, changed: 1, ..Default::default() };
        assert_eq!(touch_done_text(true, true, &u), "폴더 36개의 날짜를 되돌림 · 그 사이 바뀐 1개는 그대로");
        assert_eq!(touch_done_text(false, true, &u), "Put back the date modified of 36 folders · 1 changed since, left as they are");
    }

    #[test]
    fn touch_folders_by_their_newest_file() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};
        const DAY: u64 = 864_000_000_000;
        const T: u64 = 133_000_000_000_000_000; // 2022-06
        let root = std::env::temp_dir().join(format!("grids-touch-dirs-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        let at = |p: &str| root.join(p).to_string_lossy().into_owned();
        let file = |p: &str, ft: u64| {
            std::fs::create_dir_all(root.join(p).parent().unwrap()).unwrap();
            std::fs::write(root.join(p), b"x").unwrap();
            write_date(&at(p), ft).unwrap();
        };
        file(r"a\old.txt", T);
        file(r"a\b\new.txt", T + 3 * DAY);
        file(r"a\b\c\mid.txt", T + DAY);
        // none of these count: leftovers, a repository's own files, a date in the future
        file(r"a\Thumbs.db", T + 9 * DAY);
        file(r"a\junk\desktop.ini", T + 9 * DAY);
        file(r"a\junk\.DS_Store", T + 9 * DAY);
        file(r"a\.git\index", T + 9 * DAY);
        file(r"a\later.txt", 160_000_000_000_000_000); // 2108
        file(r"hid\x.txt", T);
        std::fs::create_dir_all(root.join("e")).unwrap();
        unsafe { SetFileAttributesW(&HSTRING::from(root.join("hid").as_os_str()), FILE_ATTRIBUTE_HIDDEN).unwrap() };
        let now = T + 20 * DAY;
        for d in ["a", r"a\b", r"a\b\c"] {
            assert_eq!(write_date(&at(d), now).unwrap(), now, "{d}"); // a folder's date can be written
        }
        let tops = [at("a"), at("e"), at("hid"), at("gone")];
        let look = |cap| folder_dates(&tops, cap, &mut |_| false);
        let plan = look(EMPTY_CAP).unwrap();
        assert_eq!(plan.list, [(at("a"), now, T + 3 * DAY), (at(r"a\b"), now, T + 3 * DAY), (at(r"a\b\c"), now, T + DAY)]);
        // empty: a\junk and e; not read: gone; left out: hid
        assert_eq!((plan.same.len(), plan.empty, plan.unread, plan.links), (0, 2, 1, 1));
        // over the cap, stopped, or the folder they are in gone too: no plan at all
        assert_eq!(look(3), None);
        assert_eq!(folder_dates(&tops, EMPTY_CAP, &mut |n| n > 2), None);
        assert_eq!(folder_dates(&[at(r"no\x")], EMPTY_CAP, &mut |_| false), None);
        // written: a subfolder's new date leaves the folder above alone
        write_date(&at(r"a\b\c"), T + DAY).unwrap();
        assert_eq!((read_date(&at(r"a\b")).unwrap(), read_date(&at("a")).unwrap()), (now, now));
        write_date(&at(r"a\b"), T + 3 * DAY).unwrap();
        assert_eq!(read_date(&at("a")).unwrap(), now);
        write_date(&at("a"), T + 3 * DAY).unwrap();
        let plan = look(EMPTY_CAP).unwrap();
        assert_eq!((plan.list.len(), plan.same.len()), (0, 3));
        // and back; the files keep their dates throughout
        write_date(&at("a"), now).unwrap();
        assert_eq!((read_date(&at("a")).unwrap(), read_date(&at(r"a\old.txt")).unwrap()), (now, T));
        _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn touch_undo_choice() {
        let s = |p: &str, before: u64, put: u64| Stamp { path: p.into(), before, put };
        // only a file still at the date Grids wrote goes back; one edited since keeps its date
        assert!(may_undo(&s(r"C:\p\a.jpg", 10, 20), 20));
        assert!(!may_undo(&s(r"C:\p\a.jpg", 10, 20), 25));
        // a second run: a file still at the first run's date keeps the first "before"
        let old = [s(r"C:\p\A.jpg", 10, 20), s(r"C:\p\b.jpg", 11, 21)];
        let by: HashMap<String, &Stamp> = old.iter().map(|s| (s.path.to_lowercase(), s)).collect();
        assert_eq!(carried(&by, r"C:\p\a.JPG", 20), Some(10));
        assert_eq!(carried(&by, r"C:\p\b.jpg", 99), None); // edited since: its date now is its "before"
        assert_eq!(carried(&by, r"C:\p\c.jpg", 20), None);
    }

    #[test]
    fn touch_times_round_trip() {
        assert_eq!(ft_time(UNIX_FT), UNIX_EPOCH);
        assert_eq!(time_ft(UNIX_EPOCH), UNIX_FT);
        for ft in [UNIX_FT - 1, UNIX_FT + 1, 133_000_000_001_234_567, 100_000_000_000_000_000] {
            assert_eq!(time_ft(ft_time(ft)), ft, "{ft}");
        }
    }

    #[test]
    fn touch_writes_and_undoes_a_file() {
        let d = std::env::temp_dir().join(format!("grids-touch-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a.txt");
        std::fs::write(&f, b"x").unwrap();
        let p = f.to_string_lossy().into_owned();
        // read-only: the date still changes (attributes only), the content and the flag stay
        let mut perm = std::fs::metadata(&f).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&f, perm.clone()).unwrap();
        let before = read_date(&p).unwrap();
        let want = 133_000_000_000_000_000; // 2022-06
        let put = write_date(&p, want).unwrap();
        assert_eq!((put, read_date(&p).unwrap()), (want, want));
        assert_eq!(std::fs::read(&f).unwrap(), b"x");
        assert!(std::fs::metadata(&f).unwrap().permissions().readonly());
        write_date(&p, before).unwrap();
        assert_eq!(read_date(&p).unwrap(), before);
        perm.set_readonly(false);
        std::fs::set_permissions(&f, perm).unwrap();
        _ = std::fs::remove_dir_all(&d);
    }
}
