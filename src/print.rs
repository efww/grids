use crate::*;
use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use windows::Win32::UI::Shell::Common::PERCEIVED_TYPE_IMAGE;

// ---------- ⇄ menu: the selected documents to the default printer ----------
// Windows leaves "Print" out of the right-click menu once more than 15 files are selected. Here each file's own
// program prints it by the type's "print" verb, one after the other in the order the pane lists them, after one
// question. Only handed over: whether paper came out isn't known, so it never says "printed".
// Like Directory Opus' print command for several files.

pub(crate) const ID_PRINT: usize = 1199; // ⇄ menu (1198 is ID_SAME)
pub(crate) const PRINT_MAX: usize = 200;
const WAIT_MAX: Duration = Duration::from_secs(20); // for one file's program to end: some PDF readers stay open
const NO_PROCESS_WAIT: Duration = Duration::from_secs(1); // the program was running already: nothing to wait on
// types that run or lead elsewhere, whatever their "print" verb does
const NEVER: [&str; 20] = [
    ".exe", ".com", ".scr", ".bat", ".cmd", ".ps1", ".vbs", ".vbe", ".js", ".jse", ".wsf", ".wsh", ".hta", ".msc", ".msi", ".cpl", ".reg", ".pif", ".lnk", ".url",
];

// a run is under way: its menu row stops it meanwhile
static PRINTING: AtomicBool = AtomicBool::new(false);
// The Stop row, Grids closing, or Windows asking to restart / sign out: the file just handed over is the last.
// Cleared by the next run.
pub(crate) static PRINT_STOP: AtomicBool = AtomicBool::new(false);

struct PrintingDone;
impl Drop for PrintingDone {
    fn drop(&mut self) {
        PRINTING.store(false, Ordering::SeqCst);
    }
}

// ".hwp", or "" without one
fn ext_of(path: &str) -> String {
    Path::new(path).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default()
}

// Whether files of type `ext` go to the printer: `print` and `open` are its verbs' commands. No pictures: Windows'
// photo wizard would come up for each. A print command that is the open one would open or run the file instead; one
// that doesn't name the file (no '%') gets it by DDE (older Office), where the two may well be the same.
fn can_print(ext: &str, image: bool, print: Option<&str>, open: Option<&str>) -> bool {
    let print = print.map_or("", str::trim);
    let opens = print.contains('%') && open.is_some_and(|o| o.trim().eq_ignore_ascii_case(print));
    !ext.is_empty() && !NEVER.contains(&ext) && !image && !print.is_empty() && !opens
}

// (files that can be printed, the rest), both in the order given; `can` is asked once per type.
fn split_printable(files: Vec<String>, can: impl Fn(&str) -> bool) -> (Vec<String>, Vec<String>) {
    let mut known = HashMap::new();
    files.into_iter().partition(|p| *known.entry(ext_of(p)).or_insert_with_key(|e| can(e)))
}

// The picked files in the order the view lists them; one the view no longer names goes last.
fn in_view_order(mut picked: Vec<String>, view: &[String]) -> Vec<String> {
    picked.sort_by_key(|p| view.iter().position(|v| v == p).unwrap_or(usize::MAX));
    picked
}

// The default printer in Windows' "Device" value: "HP LaserJet,winspool,Ne00:".
fn printer_name(device: &str) -> Option<&str> {
    device.split(',').next().map(str::trim).filter(|n| !n.is_empty())
}

// Live for 1 to PRINT_MAX files on disk, no folders.
fn print_ok(picked: &std::result::Result<Vec<String>, Pick>, no_dirs: bool) -> bool {
    no_dirs && picked.as_ref().is_ok_and(|p| (1..=PRINT_MAX).contains(&p.len()) && p.iter().all(|f| is_fs(f)))
}

// "a.jpg", "a.jpg …" when there are more
fn first_name(path: &str, n: usize) -> String {
    format!("{}{}", mid_cut(base_name(path), 40), if n > 1 { " …" } else { "" })
}

pub(crate) fn ask_text(ko: bool, n: usize, printer: &str, left_out: &[String]) -> String {
    let mut t = match (ko, n) {
        (true, _) => format!("문서 {n}개를 인쇄할까요?\n\n프린터: {printer}\n목록 순서대로 하나씩 보냅니다."),
        (false, 1) => format!("Print 1 document on {printer}?\n\nIts own program prints it."),
        (false, _) => format!("Print {n} documents on {printer}?\n\nOne after the other, in the order of the list."),
    };
    if let Some(first) = left_out.first() {
        let (k, first) = (left_out.len(), first_name(first, left_out.len()));
        t += &if ko { format!("\n인쇄할 수 없는 {k}개는 뺍니다 ({first})") } else { format!("\nLeft out, can't be printed: {k} ({first})") };
    }
    t
}

fn progress_text(ko: bool, k: usize, n: usize) -> String {
    if ko { format!("인쇄 보내는 중 {k}/{n}…") } else { format!("Sending to the printer {k}/{n}…") }
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct PrintCount {
    pub(crate) sent: usize,
    pub(crate) online: usize, // online-only cloud files: never downloaded for this
    pub(crate) failed: usize, // gone, or no program took it
    pub(crate) first_failed: String,
    pub(crate) left: usize, // not reached: stopped
}

// The status line once the run is over.
pub(crate) fn done_text(ko: bool, c: &PrintCount) -> String {
    let mut t = match (ko, c.sent) {
        (true, 0) => "프린터로 보낸 문서가 없습니다".to_string(),
        (true, n) => format!("문서 {n}개를 프린터로 보냄"),
        (false, 0) => "No documents sent to the printer".to_string(),
        (false, 1) => "Sent 1 document to the printer".to_string(),
        (false, n) => format!("Sent {n} documents to the printer"),
    };
    if c.online > 0 {
        t += &if ko { format!(" · 온라인 전용이라 건너뜀 {}", c.online) } else { format!(" · {} online-only, not downloaded", c.online) };
    }
    if c.failed > 0 {
        let first = first_name(&c.first_failed, c.failed);
        t += &if ko { format!(" · {}개는 열지 못함: {first}", c.failed) } else { format!(" · {} couldn't be opened: {first}", c.failed) };
    }
    if c.left > 0 {
        t += &if ko { format!(" · 중지함, {}개 안 보냄", c.left) } else { format!(" · stopped, {} not sent", c.left) };
    }
    t
}

pub(crate) unsafe fn print_menu(menu: HMENU, picked: &std::result::Result<Vec<String>, Pick>, no_dirs: bool) {
    let (live, label) = if PRINTING.load(Ordering::SeqCst) { (true, M_PRINT_STOP) } else { (print_ok(picked, no_dirs), M_PRINT) };
    _ = AppendMenuW(menu, if live { MF_STRING } else { MF_STRING | MF_GRAYED }, ID_PRINT, &HSTRING::from(tr2(label)));
}

// Picked from the ⇄ menu: stops the run going on, else asks about the selection the menu counted (folders were
// greyed out there) and hands the files over on a worker thread.
pub(crate) unsafe fn print_pick(src: usize, picked: std::result::Result<Vec<String>, Pick>) {
    if PRINTING.load(Ordering::SeqCst) {
        return PRINT_STOP.store(true, Ordering::Relaxed);
    }
    let Some(picked) = Some(picked).filter(|p| print_ok(p, true)).and_then(|p| p.ok()) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let view = view_of::<IFolderView2>(src).and_then(|fv| fv.Items::<IShellItemArray>(_SVGIO(SVGIO_SELECTION.0 | SVGIO_FLAG_VIEWORDER.0)).ok());
    let files = in_view_order(picked, &sel_paths(view.as_ref()).unwrap_or_default());
    let (files, left_out) = split_printable(files, |ext| {
        let (print, open) = (assoc_command(ext, w!("print")), assoc_command(ext, w!("open")));
        can_print(ext, perceived(ext) == PERCEIVED_TYPE_IMAGE, print.as_deref(), open.as_deref())
    });
    if files.is_empty() {
        return warn(tr("None of the selected files can be printed from here", "선택한 파일 중 여기서 인쇄할 수 있는 것이 없습니다").into());
    }
    let device = reg_text(r"Software\Microsoft\Windows NT\CurrentVersion\Windows", Some("Device")).unwrap_or_default();
    let Some(printer) = printer_name(&device) else {
        return warn(tr("Windows has no default printer set", "Windows에 기본 프린터가 없습니다").into());
    };
    let (main, ko) = (app(|a| a.main), KO.load(Ordering::Relaxed));
    if !ask_do(Some(main), "Grids", &ask_text(ko, files.len(), printer, &left_out), tr("&Yes, print", "인쇄(&Y)"), tr2(NO_CANCEL), false, false) {
        return;
    }
    if PRINTING.swap(true, Ordering::SeqCst) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let done = PrintingDone; // released when the worker ends, or right away if it can't start
    PRINT_STOP.store(false, Ordering::Relaxed); // a cancelled restart may have left it up
    set_note(progress_text(ko, 1, files.len()));
    // not Busy: it writes nothing, so a restart needn't wait for it
    let job = std::thread::Builder::new().spawn(move || {
        let _done = done;
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let c = print_all(&files, ko);
        save_note(done_text(ko, &c), c.failed > 0);
        if com {
            CoUninitialize();
        }
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// Worker thread: one file after the other; a failure only counts against that file.
unsafe fn print_all(files: &[String], ko: bool) -> PrintCount {
    let (mut c, n) = (PrintCount::default(), files.len());
    let mut shown = Instant::now();
    for (k, p) in files.iter().enumerate() {
        if PRINT_STOP.load(Ordering::Relaxed) {
            c.left = n - k;
            break;
        }
        // the status line at most once a second: each new note is read out by screen readers
        if k > 0 && shown.elapsed() >= Duration::from_secs(1) {
            save_note(progress_text(ko, k + 1, n), false);
            shown = Instant::now();
        }
        let meta = std::fs::metadata(p);
        if meta.as_ref().is_ok_and(|m| held_cloud_only(m.file_attributes())) {
            c.online += 1;
            continue;
        }
        let Some(process) = meta.ok().and_then(|_| print_one(p)) else {
            c.failed += 1;
            if c.failed == 1 {
                c.first_failed = p.clone();
            }
            continue;
        };
        c.sent += 1;
        // nothing comes after the last one: no wait
        let wait = if k + 1 == n { Duration::ZERO } else if process.is_invalid() { NO_PROCESS_WAIT } else { WAIT_MAX };
        let start = Instant::now();
        while start.elapsed() < wait && !PRINT_STOP.load(Ordering::Relaxed) {
            if process.is_invalid() {
                std::thread::sleep(Duration::from_millis(200));
            } else if WaitForSingleObject(process, 200) != WAIT_TIMEOUT {
                break;
            }
            // a note lasts 5 s: put up again while a slow program keeps this one waiting
            if shown.elapsed() >= Duration::from_secs(4) {
                save_note(progress_text(ko, k + 1, n), false);
                shown = Instant::now();
            }
        }
        if !process.is_invalid() {
            _ = CloseHandle(process);
        }
    }
    c
}

// One file to its type's "print" verb; the process started for it (invalid: none, a running program took it),
// None when nothing took it. The caller closes the handle.
unsafe fn print_one(path: &str) -> Option<HANDLE> {
    let dir = Path::new(path).parent().map(|d| HSTRING::from(d.as_os_str())).unwrap_or_default();
    let file = HSTRING::from(path);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("print"),
        lpFile: PCWSTR(file.as_ptr()),
        lpDirectory: PCWSTR(dir.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    ShellExecuteExW(&mut info).ok().map(|_| info.hProcess)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| format!(r"C:\d\{n}")).collect()
    }

    #[test]
    fn print_types() {
        let (print, open) = (Some(r#""C:\Hwp.exe" /p "%1""#), Some(r#""C:\Hwp.exe" "%1""#));
        assert!(can_print(".hwp", false, print, open) && can_print(".hwp", false, print, None));
        assert!(!can_print(".jpg", true, print, open)); // a picture
        assert!(!can_print(".pdf", false, None, open) && !can_print(".pdf", false, Some(" "), open)); // no print verb
        assert!(!can_print(".xyz", false, open, open)); // "print" would only open it
        assert!(can_print(".xls", false, Some("EXCEL.EXE /dde"), Some("EXCEL.EXE /dde"))); // the file goes by DDE
        assert!(!can_print("", false, print, open));
        for ext in NEVER {
            assert!(!can_print(ext, false, print, open), "{ext}");
        }
        assert_eq!((ext_of(r"C:\a.b\Report.HWP"), ext_of(r"C:\a.b\README")), (".hwp".into(), String::new()));
    }

    #[test]
    fn print_split_keeps_order() {
        let asked = RefCell::new(Vec::new());
        let can = |e: &str| {
            asked.borrow_mut().push(e.to_string());
            can_print(e, false, (e != ".pdf").then_some("app /p %1"), Some("app %1"))
        };
        let (yes, no) = split_printable(v(&["b.docx", "x.pdf", "a.DOCX", "run.bat", "c.hwp", "y.pdf", "none"]), can);
        assert_eq!(yes, v(&["b.docx", "a.DOCX", "c.hwp"]));
        assert_eq!(no, v(&["x.pdf", "run.bat", "y.pdf", "none"]));
        assert_eq!(asked.into_inner(), [".docx", ".pdf", ".bat", ".hwp", ""]); // once per type
        // the view's order, whatever order the selection came in; one it doesn't name last
        assert_eq!(in_view_order(v(&["c", "gone", "a", "b"]), &v(&["b", "a", "c"])), v(&["b", "a", "c", "gone"]));
        assert_eq!(in_view_order(v(&["c", "a"]), &[]), v(&["c", "a"]));
    }

    #[test]
    fn print_limits() {
        let many = |n: usize| Ok((0..n).map(|k| format!(r"C:\d\{k}.docx")).collect::<Vec<_>>());
        assert!(print_ok(&many(1), true) && print_ok(&many(PRINT_MAX), true));
        assert!(!print_ok(&many(0), true) && !print_ok(&many(PRINT_MAX + 1), true));
        assert!(!print_ok(&many(2), false) && !print_ok(&Err(Pick::Empty), true)); // a folder among them; nothing selected
        assert!(!print_ok(&Ok(vec!["::{645FF040}".into()]), true));
        assert_eq!(printer_name("HP LaserJet,winspool,Ne00:"), Some("HP LaserJet"));
        assert_eq!((printer_name(""), printer_name(",winspool,")), (None, None));
        assert!(is_shell_pick(ID_PRINT) && open_in_pick(ID_PRINT) == OpenPick::Shell);
    }

    #[test]
    fn print_texts() {
        assert_eq!(ask_text(false, 24, "HP", &[]), "Print 24 documents on HP?\n\nOne after the other, in the order of the list.");
        assert_eq!(ask_text(true, 24, "HP", &v(&["a.jpg", "b", "c"])), "문서 24개를 인쇄할까요?\n\n프린터: HP\n목록 순서대로 하나씩 보냅니다.\n인쇄할 수 없는 3개는 뺍니다 (a.jpg …)");
        assert_eq!(ask_text(false, 1, "HP", &v(&["a.jpg"])), "Print 1 document on HP?\n\nIts own program prints it.\nLeft out, can't be printed: 1 (a.jpg)");
        let c = PrintCount { sent: 24, failed: 2, first_failed: r"C:\d\b.hwp".into(), ..Default::default() };
        assert_eq!(done_text(true, &c), "문서 24개를 프린터로 보냄 · 2개는 열지 못함: b.hwp …");
        assert_eq!(done_text(false, &c), "Sent 24 documents to the printer · 2 couldn't be opened: b.hwp …");
        let c = PrintCount { sent: 1, online: 1, left: 3, ..Default::default() };
        assert_eq!(done_text(true, &c), "문서 1개를 프린터로 보냄 · 온라인 전용이라 건너뜀 1 · 중지함, 3개 안 보냄");
        assert_eq!(done_text(false, &c), "Sent 1 document to the printer · 1 online-only, not downloaded · stopped, 3 not sent");
        assert_eq!(done_text(true, &PrintCount::default()), "프린터로 보낸 문서가 없습니다");
        assert_eq!(progress_text(true, 5, 24), "인쇄 보내는 중 5/24…");
    }
}
