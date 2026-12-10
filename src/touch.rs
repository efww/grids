use crate::*;
use std::collections::HashMap;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::time::{SystemTime, UNIX_EPOCH};

// ---------- ⇄ menu: the selected files' date modified ----------
// Photos copied off a phone, a cloud folder, a mail or a ZIP carry the day they were copied as their date modified,
// so every sort by date mixes them up. This sets the date modified (only it: created and accessed stay) to each
// photo's date taken, or to now (touch), after one question (No by default). SetFileTime has no Explorer undo, so
// the last run is kept in memory until Grids closes: "Undo" puts back only the files still at the date Grids wrote.
// Like Directory Opus' Set date from metadata, XYplorer's Timestamp, Total Commander's Change attributes, Unix touch.

// ⇄ menu commands: ID_TOUCH + 0 to the date taken, + 1 to now, + 2 undo (1163 is ID_LINK, 1170 a timer)
pub(crate) const ID_TOUCH: usize = 1164;
pub(crate) const TOUCH_ITEMS: usize = 3;

pub(crate) fn is_touch_pick(p: usize) -> bool {
    (ID_TOUCH..ID_TOUCH + TOUCH_ITEMS).contains(&p)
}

// a run (or an undo) is under way: the entries are grey meanwhile
static TOUCHING: AtomicBool = AtomicBool::new(false);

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

// The last run's files and their folder, until Grids closes.
static LAST: Mutex<Option<(String, Vec<Stamp>)>> = Mutex::new(None);

fn same_dir(a: &str, b: &str) -> bool {
    a.trim_end_matches('\\').to_lowercase() == b.trim_end_matches('\\').to_lowercase()
}

// How many files the last run changed in `here` (0: nothing to undo there).
fn undo_count(here: &str) -> usize {
    LAST.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|(d, _)| same_dir(d, here)).map_or(0, |(_, s)| s.len())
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

// Which entries are live: [to the date taken, to now, undo]. `ok`: files only, all in one file system folder
// (org_ok); `photos`: one of them a photo; `undo`: files the last run changed in this folder.
pub(crate) fn touch_live(ok: bool, photos: bool, undo: usize, busy: bool) -> [bool; 3] {
    [ok && photos && !busy, ok && !busy, undo > 0 && !busy]
}

// "Change the date modified of the selected files ▸ Photos: to the date taken / To now / Undo the dates just changed (34)"
pub(crate) unsafe fn touch_menu(menu: HMENU, ok: bool, photos: bool, here: &str) {
    let Ok(sub) = CreatePopupMenu() else { return };
    let undo = undo_count(here);
    let live = touch_live(ok, photos, undo, TOUCHING.load(Ordering::SeqCst));
    // no letter of its own and grey; its first letter is none of P / N / U
    let hint = tr("Only the date modified changes, the date created stays", "수정한 날짜만 바꿈, 만든 날짜는 그대로");
    _ = AppendMenuW(sub, MF_STRING | MF_GRAYED, 0, &HSTRING::from(hint));
    _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
    let names = [
        tr("&Photos: to the date taken", "사진은 찍은 날짜로(&P)").to_string(),
        tr("To &now", "지금 시각으로(&N)").to_string(),
        match (undo, KO.load(Ordering::Relaxed)) {
            (0, ko) => if ko { "방금 바꾼 날짜 되돌리기(&U)" } else { "&Undo the dates just changed" }.to_string(),
            (n, true) => format!("방금 바꾼 날짜 되돌리기(&U) ({n}개)"),
            (n, false) => format!("&Undo the dates just changed ({n})"),
        },
    ];
    for (k, name) in names.into_iter().enumerate() {
        let flags = if live[k] { MF_STRING } else { MF_STRING | MF_GRAYED };
        _ = AppendMenuW(sub, flags, ID_TOUCH + k, &HSTRING::from(name));
    }
    let flags = if live.contains(&true) { MF_POPUP } else { MF_POPUP | MF_GRAYED };
    _ = AppendMenuW(menu, flags, sub.0 as usize, &HSTRING::from(tr2(M_TOUCH)));
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct TouchCount {
    pub(crate) done: usize,
    pub(crate) no_date: usize, // not a photo, or one without a date taken
    pub(crate) online: usize,  // online-only cloud files: the date taken would download them
    pub(crate) same: usize,    // already at that date
    pub(crate) changed: usize, // undo: changed again since Grids wrote it, left alone
    pub(crate) failed: usize,  // couldn't be opened or written (in use, read-only drive, gone)
    pub(crate) first_failed: String,
}

impl TouchCount {
    fn fail(&mut self, path: &str) {
        if self.failed == 0 {
            self.first_failed = mid_cut(path.rsplit('\\').next().unwrap_or(path), 40);
        }
        self.failed += 1;
    }
}

// The one question. `from`: the first file's name and its date now (date taken mode), `to` the date it gets.
pub(crate) fn touch_ask_text(ko: bool, n: usize, from: Option<(&str, &str)>, to: &str, c: &TouchCount, dropped: usize) -> String {
    let mut t = match (from, ko) {
        (Some(_), true) => format!("사진 {n}개의 수정한 날짜를 찍은 날짜로 바꿀까요?"),
        (Some(_), false) => format!("Change the date modified of {n} {} to the date taken?", if n == 1 { "photo" } else { "photos" }),
        (None, true) => format!("파일 {n}개의 수정한 날짜를 지금 시각({to})으로 바꿀까요?"),
        (None, false) => format!("Change the date modified of {n} {} to now ({to})?", if n == 1 { "file" } else { "files" }),
    };
    if let Some((name, was)) = from {
        t.push_str(&if ko { format!("\n(예: {name}  {was} → {to})") } else { format!("\n(e.g. {name}  {was} → {to})") });
    }
    let lines = [
        (c.no_date, "{n} file(s) without a date taken stay as they are.", "찍은 날짜가 없는 파일 {n}개는 그대로 둡니다."),
        (c.online, "{n} online-only cloud file(s) aren't downloaded for this and stay.", "클라우드 온라인 전용 파일 {n}개는 내려받지 않고 그대로 둡니다."),
        (c.same, "{n} file(s) already have that date.", "이미 그 날짜인 파일 {n}개는 그대로 둡니다."),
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
        (true, false, n) => format!("수정한 날짜를 바꿈: {n}개"),
        (true, true, n) => format!("수정한 날짜를 되돌림: {n}개"),
        (false, false, 0) => "No date modified changed".to_string(),
        (false, true, 0) => "No date modified put back".to_string(),
        (false, false, n) => format!("Changed the date modified of {n} {}", if n == 1 { "file" } else { "files" }),
        (false, true, n) => format!("Put back the date modified of {n} {}", if n == 1 { "file" } else { "files" }),
    };
    let parts = [
        (c.no_date, "{n} skipped (no date taken)", "건너뜀 {n} (찍은 날짜 없음)"),
        (c.online, "{n} online-only, skipped", "온라인 전용 {n}"),
        (c.same, "{n} already that date", "이미 같은 날짜 {n}"),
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
// round it only as it is stored).
pub(crate) fn write_date(path: &str, ft: u64) -> std::io::Result<u64> {
    const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
    {
        let f = std::fs::File::options().access_mode(FILE_WRITE_ATTRIBUTES).open(path)?;
        f.set_modified(ft_time(ft))?;
    }
    Ok(read_date(path).unwrap_or(ft))
}

// The date it has now.
pub(crate) fn read_date(path: &str) -> std::io::Result<u64> {
    std::fs::metadata(path).map(|m| m.last_write_time())
}

// Picked from the ⇄ menu: k 0 date taken, 1 now, 2 undo. The selection it counted, checked again here; the files
// are looked at on a worker thread.
pub(crate) unsafe fn touch_pick(src: usize, k: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let here = app(|a| a.s.paths[src].clone());
    // undo: the folder of the last run, which the pane shows now
    let ok = match k {
        2 => undo_count(&here) > 0,
        _ => org_ok(&picked, true, &here) && (k == 1 || picked.as_ref().is_ok_and(|p| p.iter().any(|f| photo_ext(f)))),
    };
    if !ok || TOUCHING.swap(true, Ordering::SeqCst) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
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
        let c = if k == 2 { undo_work(ko) } else { touch_work(&files, &dir, k == 0, ko) };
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

// Worker thread: each file's new date, one question, then the dates. None: nothing done (No, or nothing to do and said so).
unsafe fn touch_work(files: &[String], dir: &str, taken: bool, ko: bool) -> Option<TouchCount> {
    let mut c = TouchCount::default();
    let mut plan: Vec<(&String, u64, Option<u64>)> = Vec::new(); // (file, date modified now, date taken)
    let mut same: Vec<(&String, u64)> = Vec::new(); // already at their date taken
    for f in files {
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
            plan.push((f, now, None));
            continue;
        }
        match photo_ext(f).then(|| date_taken_ft(f)).flatten() {
            None => c.no_date += 1,
            Some(t) if t == now => same.push((f, now)),
            Some(t) => plan.push((f, now, Some(t))),
        }
    }
    c.same = same.len();
    if plan.is_empty() {
        let why = match (taken, c.same > 0) {
            (true, true) => tr("The selected photos' date modified is already their date taken", "선택한 사진의 수정한 날짜가 이미 찍은 날짜와 같습니다"),
            (true, false) => tr("None of the selected files has a date taken", "선택한 파일 가운데 찍은 날짜가 있는 것이 없습니다"),
            (false, _) => tr("None of the selected files can be changed here", "선택한 파일 가운데 바꿀 수 있는 것이 없습니다"),
        };
        _ = MessageBeep(MB_ICONWARNING);
        save_note(why.to_string(), true);
        return None;
    }
    // the last run's files: still at the date it wrote, they keep their first "before"; the others can't be undone after this
    // (a copy: the record itself is replaced only once something was written)
    let old = LAST.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|(_, s)| s.clone()).unwrap_or_default();
    let by_path: HashMap<String, &Stamp> = old.iter().map(|s| (s.path.to_lowercase(), s)).collect();
    let kept = plan.iter().filter(|(f, now, _)| carried(&by_path, f, *now).is_some()).count()
        + same.iter().filter(|(f, now)| carried(&by_path, f, *now).is_some()).count();
    let (first, was, t) = plan[0];
    let name = first.rsplit('\\').next().unwrap_or(first);
    let was = date_min(local_date(was));
    let (from, to) = match t {
        Some(t) => (Some((name, was.as_str())), date_min(local_date(t))),
        None => (None, date_min(local_date(time_ft(SystemTime::now())))),
    };
    let ask = touch_ask_text(ko, plan.len(), from, &to, &c, old.len().saturating_sub(kept));
    let flags = MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST;
    if MessageBoxW(None, &HSTRING::from(ask), w!("Grids"), flags) != IDYES {
        return None;
    }
    let now_ft = time_ft(SystemTime::now()); // "now" is when Yes was pressed
    // files already at their date taken that the last run wrote stay undoable
    let mut stamps: Vec<Stamp> = same.iter().filter_map(|(f, now)| by_path.get(&f.to_lowercase()).filter(|s| s.put == *now).map(|s| (*s).clone())).collect();
    let mut shown = Instant::now();
    for (k, &(f, _, t)) in plan.iter().enumerate() {
        progress(ko, k, plan.len(), &mut shown);
        // the question may have stood a while: still a file, still on this PC
        let Some(m) = std::fs::metadata(f).ok().filter(|m| m.is_file()) else {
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
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((dir.to_string(), stamps));
    }
    Some(c)
}

// Worker thread: the last run's files back to their old date, each only while it still has the date Grids wrote.
unsafe fn undo_work(ko: bool) -> Option<TouchCount> {
    let (dir, stamps) = LAST.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    let mut c = TouchCount::default();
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
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((dir, left));
    }
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_ids_and_menu() {
        assert!(is_touch_pick(ID_TOUCH) && is_touch_pick(ID_TOUCH + 2) && !is_touch_pick(ID_TOUCH + 3) && !is_touch_pick(ID_LINK));
        for k in 0..TOUCH_ITEMS {
            assert!(is_shell_pick(ID_TOUCH + k) && open_in_pick(ID_TOUCH + k) == OpenPick::Shell);
        }
        // nothing else of the ⇄ menu or the main timers on these numbers
        assert!(!is_org_pick(ID_TOUCH) && !is_photo_pick(ID_TOUCH) && ID_TOUCH > ID_LINK && ID_TOUCH + TOUCH_ITEMS <= 1170);
        // [date taken, now, undo]
        assert_eq!(touch_live(true, true, 0, false), [true, true, false]);
        assert_eq!(touch_live(true, false, 0, false), [false, true, false]); // no photo selected
        assert_eq!(touch_live(false, true, 3, false), [false, false, true]); // a folder selected, undo still there
        assert_eq!(touch_live(true, true, 3, true), [false, false, false]); // one runs
        assert!(!same_dir(r"C:\a", r"C:\ab") && same_dir(r"C:\Photos\", r"c:\photos") && same_dir(r"E:\", "e:"));
    }

    #[test]
    fn touch_question() {
        let c = TouchCount { no_date: 3, ..Default::default() };
        let ko = touch_ask_text(true, 37, Some(("IMG_1234.jpg", "2026-11-28 10:03")), "2024-07-14 09:12", &c, 0);
        assert!(ko.starts_with("사진 37개의 수정한 날짜를 찍은 날짜로 바꿀까요?\n(예: IMG_1234.jpg  2026-11-28 10:03 → 2024-07-14 09:12)\n\n찍은 날짜가 없는 파일 3개는 그대로 둡니다.\n\n"), "{ko}");
        assert!(ko.contains("Ctrl+Z로는 되돌릴 수 없고") && ko.contains("‘방금 바꾼 날짜 되돌리기’") && !ko.contains("앞서"));
        let en = touch_ask_text(false, 1, Some(("a.jpg", "2026-11-28 10:03")), "2024-07-14 09:12", &TouchCount::default(), 2);
        assert!(en.starts_with("Change the date modified of 1 photo to the date taken?\n(e.g. a.jpg  2026-11-28 10:03 → 2024-07-14 09:12)\n\nThe 2 date(s) changed earlier can't be undone after this.\n\n"), "{en}");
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
