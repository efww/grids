use crate::*;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, RRF_RT_REG_SZ,
};
use windows::Win32::Storage::FileSystem::{CopyFileW, ReplaceFileW, REPLACE_FILE_FLAGS};
use windows::Win32::System::RestartManager::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use std::os::windows::fs::MetadataExt;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::Common::{PERCEIVED, PERCEIVED_TYPE_TEXT};
use windows::Win32::UI::Controls::{
    TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TASKDIALOG_NOTIFICATIONS, TDCBF_CANCEL_BUTTON, TDCBF_CLOSE_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION,
    TDF_POSITION_RELATIVE_TO_WINDOW, TDF_SIZE_TO_CONTENT, TDN_CREATED, TD_INFORMATION_ICON, TD_WARNING_ICON,
};

// Small shell extras: Shift+F7 new text file, "which program is using this?", Compare with WinMerge (⇄ menu).
// Ported from Samek86/maguro, re-implemented for Grids.

// ⇄ menu commands (menu-local, returned by TrackPopupMenu)
pub(crate) const ID_INUSE: usize = 1130;
pub(crate) const ID_WM_PAIR: usize = 1131;
pub(crate) const ID_WM_PANE: usize = 3100; // + pane index: compare this pane's folder with that one
const BTN_RETRY: i32 = 3140;
const BTN_SWITCH: i32 = 3141;
const BTN_CLOSE: i32 = 3142;
const RADIO: i32 = 3120; // + holder index
const LVM_GETEDITCONTROL: u32 = 0x1018;
const LVM_GETNEXTITEM: u32 = 0x100C;
const LVM_EDITLABELW: u32 = 0x1076;
const LVNI_FOCUSED: isize = 1;

// ---------- new text file ----------

// "New Text Document.txt", then "New Text Document (2).txt", … The number goes before the extension, like Explorer.
pub(crate) fn fresh_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    let (stem, ext) = match base.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (base, String::new()),
    };
    std::iter::once(base.to_string()).chain((2..10_000).map(|n| format!("{stem} ({n}){ext}"))).find(|n| !taken(n)).unwrap_or_default()
}

// file the view should select and rename once it lists it: (pane, full path, ticks left, folder and view
// the pane must still show with the focus in its list, else the rename is dropped: set for Ctrl+F7 only)
pub(crate) type NewFile = (usize, String, u8, Option<(String, usize)>);
thread_local! {
    static NEW_FILE: RefCell<Option<NewFile>> = const { RefCell::new(None) };
}

// Shift+F7: an empty text file in the active pane's folder, selected and in rename, as F7 does for folders.
// create_new: an existing file is never opened, let alone truncated.
pub(crate) unsafe fn new_text_file(i: usize) {
    let dir = app(|a| a.s.paths[i].clone());
    if stale(i) {
        fail(Fail::NewFileHere, ""); // still showing the last session's folder: not into one not on screen yet
        return;
    }
    let name = fresh_name(tr("New Text Document.txt", "새 텍스트 문서.txt"), |n| Path::new(&dir).join(n).exists());
    let full = Path::new(&dir).join(&name).to_string_lossy().into_owned();
    if !is_fs(&dir) || name.is_empty() || std::fs::OpenOptions::new().write(true).create_new(true).open(&full).is_err() {
        fail(Fail::NewFileHere, "");
        return;
    }
    let wide = HSTRING::from(full.as_str());
    SHChangeNotify(SHCNE_CREATE, SHCNF_PATHW, Some(wide.as_ptr() as _), None);
    rename_soon((i, full, 40, None));
}

// the view lists it a moment later: poll on a thread timer (no window of ours needed)
pub(crate) unsafe fn rename_soon(f: NewFile) {
    NEW_FILE.with(|n| *n.borrow_mut() = Some(f));
    SetTimer(None, 0, 50, Some(new_file_tick));
}

unsafe extern "system" fn new_file_tick(_: HWND, _: u32, id: usize, _: u32) {
    let Some((i, full, left, guard)) = NEW_FILE.with(|n| n.borrow().clone()) else {
        _ = KillTimer(None, id);
        return;
    };
    let gone = guard.as_ref().is_some_and(|(dir, view)| !rename_ok(i, dir) || view_id(i) != *view);
    if gone || select_rename(i, &full) || left == 0 {
        NEW_FILE.with(|n| *n.borrow_mut() = None);
        _ = KillTimer(None, id);
    } else {
        NEW_FILE.with(|n| *n.borrow_mut() = Some((i, full, left - 1, guard)));
    }
}

// ---------- Ctrl+F7: the selected items into a new folder ----------

// The new folder's name: one item gives its name without the extension; several give the start of the
// name they all share, once trailing ' ', '-', '_', '.' and '(' are cut, if 3 characters or more are left.
// Otherwise `fallback`, which also stands in for a name Windows reserves ("Con" from Config.ini + Console.log).
pub(crate) fn group_base(names: &[&str], fallback: &str) -> String {
    let cut = |s: &str| s.trim_end_matches([' ', '-', '_', '.', '(']).to_string();
    let base = match names {
        [] => String::new(),
        [one] => cut(match one.rsplit_once('.') {
            Some((stem, _)) if !stem.is_empty() => stem,
            _ => one,
        }),
        [first, rest @ ..] => {
            let n = rest.iter().map(|r| first.chars().zip(r.chars()).take_while(|(a, b)| a == b).count()).min().unwrap_or(0);
            Some(cut(&first.chars().take(n).collect::<String>())).filter(|b| b.chars().count() >= 3).unwrap_or_default()
        }
    };
    if base.trim().is_empty() || crate::rename_rules::reserved_name(&base) { fallback.to_string() } else { base }
}

// "Name", then "Name (2)", "Name (3)" … A folder: the number goes at the end, not before a '.'.
pub(crate) fn group_name(base: &str, k: u32) -> String {
    if k < 2 { base.to_string() } else { format!("{base} ({k})") }
}

// Only a whole selection that sits right in the pane's own (file system) folder.
pub(crate) fn group_ok(srcs: &[String], dir: &str) -> bool {
    is_fs(dir) && paste_mode(srcs, dir) == Some(true)
}

pub(crate) const ID_GROUP: usize = 1133;

// a finished grouping, for the UI thread (WM_GROUPED)
struct Grouped {
    pane: usize,
    dir: String,
    new: String,
    n: usize,
    view: usize, // the pane's view when it started: another one (navigated away and back) gets no rename
}

static GROUPED: Mutex<Vec<Grouped>> = Mutex::new(Vec::new());

// a grouping is under way: a second Ctrl+F7 or ⇄ click meanwhile only beeps (it would race the first one
// for the same items into a "Name (2)")
static GROUPING: AtomicBool = AtomicBool::new(false);

struct GroupingDone;
impl Drop for GroupingDone {
    fn drop(&mut self) {
        GROUPING.store(false, Ordering::SeqCst);
    }
}

pub(crate) fn base_of(p: &str) -> &str {
    p.trim_end_matches('\\').rsplit('\\').next().unwrap_or(p)
}

unsafe fn view_id(i: usize) -> usize {
    view_of::<IShellView>(i).map_or(0, |v| v.as_raw() as usize)
}

// The pane still shows `dir` and nothing else is being typed into: no focus in this thread (another
// program, or the move's own progress window, is in front), the focus in that pane's file list, or on
// one of its top bar buttons (the ⇄ button keeps it after its menu).
pub(crate) unsafe fn rename_ok(i: usize, dir: &str) -> bool {
    let pane = app(|a| a.panes.get(i)?.as_ref().filter(|_| i < a.s.panes() && same_dir(&a.s.paths[i], dir)).map(|p| p.hwnd));
    let (Some(pane), Some(sv)) = (pane, view_of::<IShellView>(i)) else { return false };
    let f = GetFocus();
    if f.0.is_null() || in_view_list(sv.GetWindow().unwrap_or_default(), f) {
        return true;
    }
    let mut c = [0u16; 16];
    let n = GetClassNameW(f, &mut c) as usize;
    IsChild(pane, f).as_bool() && String::from_utf16_lossy(&c[..n]).eq_ignore_ascii_case("Button")
}

// Ctrl+F7 in a file list: the pane's whole selection, as the ⇄ menu counts it.
pub(crate) unsafe fn group_key(i: usize) {
    let picked = pane_picked(i);
    group_into_folder(i, picked);
}

// Makes the folder and moves the items on a worker thread (one undoable shell move, never replacing
// anything); the rename starts only after every item is in. Ctrl+F7 and the ⇄ menu both end up here.
pub(crate) unsafe fn group_into_folder(i: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let (dir, main) = app(|a| (a.s.paths[i].clone(), a.main.0 as usize));
    let srcs = match picked {
        _ if stale(i) => return fail(Fail::GroupCant, ""), // still showing the last session's folder, not `dir`
        Ok(s) if group_ok(&s, &dir) => s,
        Err(Pick::Empty) => return fail(Fail::GroupEmpty, ""),
        Err(Pick::TooMany) => return fail(Fail::GroupTooMany, ""),
        _ => return fail(Fail::GroupCant, ""), // unreadable items, a zip or shell place, items from elsewhere
    };
    if GROUPING.swap(true, Ordering::SeqCst) {
        return fail(Fail::GroupBusy, "");
    }
    let done = GroupingDone; // released when the worker ends, or right away if it can't start
    let names: Vec<&str> = srcs.iter().map(|s| base_of(s)).collect();
    let base = group_base(&names, tr("New folder", "새 폴더"));
    let view = view_id(i);
    let busy = Busy::new();
    let job = std::thread::Builder::new().spawn(move || {
        let _busy = busy;
        let _done = done;
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        if let Some(new) = group_work(&srcs, &dir, &base) {
            GROUPED.lock().unwrap_or_else(|e| e.into_inner()).push(Grouped { pane: i, dir, new, n: srcs.len(), view });
            _ = PostMessageW(Some(HWND(main as _)), WM_GROUPED, WPARAM(0), LPARAM(0));
        } else {
            off_drop();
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

// Worker thread. The new folder's path once every item is in it; None after a failure or a cancel, with
// the folder removed again if it is still empty, and said where things are if only some got moved.
unsafe fn group_work(srcs: &[String], dir: &str, base: &str) -> Option<String> {
    let warn = |text: String| _ = MessageBoxW(None, &HSTRING::from(text), w!("Grids"), MB_ICONWARNING);
    let mut new = None;
    for k in 1..=999 {
        let p = Path::new(dir).join(group_name(base, k));
        match std::fs::create_dir(&p) {
            Ok(()) => {
                new = Some(p.to_string_lossy().into_owned());
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                warn(format!("{}{e}", tr("Couldn't make the new folder: ", "새 폴더를 만들지 못했습니다: ")));
                return None;
            }
        }
    }
    let Some(new) = new else {
        _ = MessageBeep(MB_ICONWARNING);
        return None;
    };
    let wide = HSTRING::from(new.as_str());
    SHChangeNotify(SHCNE_MKDIR, SHCNF_PATHW, Some(wide.as_ptr() as _), None);
    // FOF_RENAMEONCOLLISION: whatever turns up in the new folder meanwhile is never replaced or merged
    let op = run_op(srcs, &new, true, true);
    let aborted = op.as_ref().map_or(true, |op| op.GetAnyOperationsAborted().map_or(true, |b| b.as_bool()));
    // what actually sits in the new folder now (made empty just above), not just what left the old one
    let moved = std::fs::read_dir(&new).map_or(0, |d| until_err(d, &mut false).count()).min(srcs.len());
    let left = srcs.iter().any(|s| std::fs::symlink_metadata(s).is_ok());
    if !aborted && !left && moved == srcs.len() {
        return Some(new);
    }
    if let Err(e) = &op {
        if !is_cancel(e.code()) {
            warn(format!("{}{}", tr("Moving failed: ", "이동하지 못했습니다: "), e.message()));
        }
    }
    // remove_dir only takes an empty folder: anything that did get moved stays put
    if std::fs::remove_dir(&new).is_err() && moved > 0 {
        let text = tr("{m} of {n} items were moved into\n{new}\n\nThe rest are still in\n{dir}", "{n}개 중 {m}개만 아래 폴더로 옮겨졌습니다.\n{new}\n\n나머지는 그대로 있습니다.\n{dir}");
        warn(text.replace("{m}", &moved.to_string()).replace("{n}", &srcs.len().to_string()).replace("{new}", &new).replace("{dir}", dir));
    }
    None
}

// WM_GROUPED on the main window: says so on the status line, then selects the new folder and opens its
// rename, as F7 does, only while that pane still shows the same view of that folder and nothing else
// has the keyboard.
pub(crate) unsafe fn grouped_msg() {
    let done: Vec<Grouped> = std::mem::take(&mut *GROUPED.lock().unwrap_or_else(|e| e.into_inner()));
    let Some(g) = done.into_iter().last() else { return };
    let note = tr("Moved {n} items into “{name}”", "{n}개를 ‘{name}’ 폴더로 묶음");
    set_note(note.replace("{n}", &g.n.to_string()).replace("{name}", base_of(&g.new)));
    if rename_ok(g.pane, &g.dir) && view_id(g.pane) == g.view {
        rename_soon((g.pane, g.new, 40, Some((g.dir, g.view))));
    }
}

// ---------- Ctrl+Shift+F7: the selected folders' contents out here, the emptied folders removed ----------
// (Directory Opus' Flatten, XYplorer's "dissolve folder"; Ctrl+F7's way back)

pub(crate) const ID_UNGROUP: usize = 1177; // ⇄ menu (1176 is the view menu's ID_WHATS)

// Only folders, all right in the pane's own folder; links and junctions are not (they would pull in what
// they point at). `kinds`: each item's (is a folder, is a link) as the disk says.
pub(crate) fn ungroup_ok(srcs: &[String], dir: &str, kinds: &[(bool, bool)]) -> bool {
    group_ok(srcs, dir) && kinds.len() == srcs.len() && kinds.iter().all(|&(d, l)| d && !l)
}

// symlink_metadata: a link or junction is never followed (a cloud placeholder is a folder, not a link);
// one that can't be read is left out, so ungroup_ok's count no longer matches
fn disk_kinds(s: &[String]) -> Vec<(bool, bool)> {
    s.iter().filter_map(|p| std::fs::symlink_metadata(p).ok()).map(|m| (m.is_dir(), m.file_type().is_symlink())).collect()
}

// A folder holding an item of its own name ("Data\Data") is renamed out of the way first: the first
// "name (~grids)", "name (~grids 2)" … not taken in the folder above. None: none free, or no clash.
pub(crate) fn ungroup_temp(name: &str, inside: &[String], taken: impl Fn(&str) -> bool) -> Option<String> {
    if !inside.iter().any(|c| c.eq_ignore_ascii_case(name)) {
        return None;
    }
    (1..100).map(|k| if k < 2 { format!("{name} (~grids)") } else { format!("{name} (~grids {k})") }).find(|n| !taken(n))
}

static UNGROUPING: AtomicBool = AtomicBool::new(false);

struct UngroupingDone;
impl Drop for UngroupingDone {
    fn drop(&mut self) {
        UNGROUPING.store(false, Ordering::SeqCst);
    }
}

// a finished run for the UI thread (WM_UNGROUPED): folders asked, items taken out, folders left behind,
// the first folder's name
static UNGROUPED: Mutex<Option<(usize, usize, usize, String)>> = Mutex::new(None);

pub(crate) unsafe fn ungroup_key(i: usize) {
    let picked = pane_picked(i);
    ungroup_folders(i, picked);
}

// Ctrl+Shift+F7 and the ⇄ menu: each selected folder's items moved up into this folder on a worker thread
// (one undoable shell move each, never replacing anything), then the folder removed if it is empty.
pub(crate) unsafe fn ungroup_folders(i: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let (dir, main) = app(|a| (a.s.paths[i].clone(), a.main.0 as usize));
    let srcs = match picked {
        _ if stale(i) => return fail(Fail::UngroupCant, ""),
        Ok(s) if ungroup_ok(&s, &dir, &disk_kinds(&s)) => s,
        Err(Pick::Empty) => return fail(Fail::UngroupEmpty, ""),
        _ => return fail(Fail::UngroupCant, ""),
    };
    if UNGROUPING.swap(true, Ordering::SeqCst) {
        return fail(Fail::UngroupBusy, "");
    }
    let done = UngroupingDone;
    let busy = Busy::new();
    let job = std::thread::Builder::new().spawn(move || {
        let _busy = busy;
        let _done = done;
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let (mut out, mut left) = (0, 0);
        for s in &srcs {
            match ungroup_work(s, &dir) {
                Ok((n, kept, cancelled)) => {
                    out += n;
                    left += kept as usize;
                    if cancelled {
                        break; // the user stopped the move: the other folders are left alone
                    }
                }
                Err(text) => {
                    _ = MessageBoxW(None, &HSTRING::from(text), w!("Grids"), MB_ICONWARNING);
                    left += 1;
                }
            }
        }
        if left > 0 {
            off_drop();
        }
        *UNGROUPED.lock().unwrap_or_else(|e| e.into_inner()) = Some((srcs.len(), out, left, base_of(&srcs[0]).to_string()));
        _ = PostMessageW(Some(HWND(main as _)), WM_UNGROUPED, WPARAM(0), LPARAM(0));
        if com {
            CoUninitialize();
        }
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// Worker thread, one folder: Ok((items taken out, the folder is still there, the user cancelled the move)); Err
// with the reason when nothing was moved.
unsafe fn ungroup_work(src: &str, dir: &str) -> std::result::Result<(usize, bool, bool), String> {
    let name = base_of(src).to_string();
    // whole or an error: a listing cut off midway must not pass for an empty folder
    let read = |p: &str| -> std::io::Result<Vec<String>> { std::fs::read_dir(p)?.map(|e| Ok(e?.file_name().to_string_lossy().into_owned())).collect() };
    let inside = read(src).map_err(|e| format!("{name}: {e}"))?;
    if inside.is_empty() {
        let gone = std::fs::remove_dir(src).is_ok();
        if gone {
            SHChangeNotify(SHCNE_RMDIR, SHCNF_PATHW, Some(HSTRING::from(src).as_ptr() as _), None);
        }
        return Ok((0, !gone, false));
    }
    let taken = |n: &str| std::fs::symlink_metadata(Path::new(dir).join(n)).is_ok();
    let mut from = src.to_string();
    let temp = match ungroup_temp(&name, &inside, taken) {
        Some(t) => {
            let to = Path::new(dir).join(&t).to_string_lossy().into_owned();
            std::fs::rename(src, &to).map_err(|e| format!("{}{name}: {e}", tr("Couldn't rename it out of the way first: ", "먼저 이름을 비켜 두지 못했습니다: ")))?;
            from = to;
            true
        }
        None if inside.iter().any(|c| c.eq_ignore_ascii_case(&name)) => return Err(format!("{name}: {}", tr("no free temporary name", "임시 이름을 정하지 못했습니다"))),
        None => false,
    };
    let srcs: Vec<String> = inside.iter().map(|c| Path::new(&from).join(c).to_string_lossy().into_owned()).collect();
    // FOF_RENAMEONCOLLISION: an item next door of the same name is never replaced, the newcomer gets " (2)"
    let op = run_op(&srcs, dir, true, true);
    let cancelled = op.as_ref().is_err_and(|e| is_cancel(e.code()));
    if let Err(e) = &op {
        if !cancelled {
            _ = MessageBoxW(None, &HSTRING::from(format!("{}{}", tr("Moving failed: ", "이동하지 못했습니다: "), e.message())), w!("Grids"), MB_ICONWARNING);
        }
    }
    let still = read(&from).map_or(inside.len(), |v| v.len());
    let out = inside.len().saturating_sub(still);
    if std::fs::remove_dir(&from).is_ok() {
        SHChangeNotify(SHCNE_RMDIR, SHCNF_PATHW, Some(HSTRING::from(from.as_str()).as_ptr() as _), None);
        return Ok((out, false, cancelled));
    }
    // something stayed: the folder keeps its own name back, unless an item taken out has it now
    if temp && std::fs::symlink_metadata(src).is_err() {
        _ = std::fs::rename(&from, src);
    }
    Ok((out, true, cancelled))
}

// WM_UNGROUPED on the main window: said on the status line. No Ctrl+Z promise: the removed folder coming
// back is up to Windows' undo.
pub(crate) unsafe fn ungrouped_msg() {
    let Some((n, out, left, first)) = UNGROUPED.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    set_note(ungrouped_note(KO.load(Ordering::Relaxed), n, out, left, &first));
}

pub(crate) fn ungrouped_note(ko: bool, n: usize, out: usize, left: usize, first: &str) -> String {
    let what = match (ko, n) {
        (true, 1) => format!("‘{first}’ 폴더를 풀어 {out}개를 꺼냄"),
        (false, 1) => format!("Took {out} items out of “{first}”"),
        (true, _) => format!("폴더 {n}개를 풀어 {out}개를 꺼냄"),
        (false, _) => format!("Took {out} items out of {n} folders"),
    };
    match (ko, left) {
        (_, 0) => what,
        (true, l) => format!("{what} · 폴더 {l}개는 남음 (건너뛴 항목이 있거나 지울 수 없음)"),
        (false, l) => format!("{what} · {l} folders stay (something was skipped, or it can't be removed)"),
    }
}

// ---------- ⇄ menu +: a folder for each name in a copied list ----------
// (XYplorer's "New Items from list", Directory Opus' "several names at once" in its new folder box)

pub(crate) const ID_MKLIST: usize = 1178; // ⇄ menu (1177 is ID_UNGROUP)

// The folders a copied list names, as paths below this folder ("a\b": b inside a), in list order, one each in any
// case; and the lines skipped. One line with tabs is an Excel row: a name per cell. Several lines with tabs are a
// table: only the first column counts (not the phone numbers next to it). A line goes when any '\' or '/' piece
// is empty or '.' / '..' once its trailing '.' and ' ' are cut ("\x", "\\srv", "C:\x" by its ':', "..\x"), holds a
// character Windows refuses or a control one, or is a device name: nothing can land outside this folder.
pub(crate) fn folder_list(text: &str) -> (Vec<String>, Vec<String>) {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let cells: Vec<&str> = match lines[..] {
        [one] => one.split('\t').collect(),
        _ => lines.iter().map(|l| l.split('\t').next().unwrap_or("")).collect(),
    };
    let (mut names, mut skipped, mut seen) = (Vec::new(), Vec::new(), std::collections::HashSet::new());
    for cell in cells.iter().map(|c| c.trim()).filter(|c| !c.is_empty()) {
        if names.len() == LIST_MAX {
            break;
        }
        let pieces: Vec<&str> = cell.split(['\\', '/']).map(|p| p.trim().trim_end_matches(['.', ' '])).collect();
        let bad = |p: &&str| p.is_empty() || p.encode_utf16().count() > 255 || p.chars().any(|c| c.is_control() || NOT_IN_NAMES.contains(c)) || crate::rename_rules::reserved_name(p);
        if pieces.iter().any(bad) {
            skipped.push(cell.to_string());
        } else {
            let name = pieces.join("\\");
            if seen.insert(name.to_lowercase()) {
                names.push(name);
            }
        }
    }
    (names, skipped)
}

// "Made 12 folders · 3 already there · 1 skipped (CON: not a usable name)"
pub(crate) fn made_note(ko: bool, made: usize, there: usize, skipped: usize, why: &str) -> String {
    let mut s = match (ko, made) {
        (true, n) => format!("폴더 {n}개 만듦"),
        (false, 1) => "Made 1 folder".to_string(),
        (false, n) => format!("Made {n} folders"),
    };
    s += &made_rest(ko, there, skipped, why);
    s
}

// " · 3 already there · 1 skipped (CON: not a usable name)": the end of made_note and copied_note
fn made_rest(ko: bool, there: usize, skipped: usize, why: &str) -> String {
    let mut s = String::new();
    if there > 0 {
        s += &if ko { format!(" · {there}개는 이미 있음") } else { format!(" · {there} already there") };
    }
    if skipped > 0 {
        s += &if ko { format!(" · {skipped}개 건너뜀") } else { format!(" · {skipped} skipped") };
        if !why.is_empty() {
            s += &format!(" ({why})");
        }
    }
    s
}

fn cut40(s: &str) -> String {
    if s.chars().count() > 40 { s.chars().take(40).collect::<String>() + "…" } else { s.to_string() }
}

// a finished run, for the UI thread (WM_MADE)
struct Made {
    pane: usize,
    dir: String,
    view: usize,
    made: usize,
    there: usize,
    skipped: usize,
    why: String,
    tops: Vec<String>, // the top folders this run made (never one that was there before): selected once listed
    go: Option<MadeGo>, // asked for in the address bar: gone to
}

// The address bar's new folder (below Made's dir), how it opens, and the pane's folder when it was asked for.
struct MadeGo {
    name: String,
    how: Open,
    from: String,
}

static MADE: Mutex<Option<Made>> = Mutex::new(None);
static MAKING: AtomicBool = AtomicBool::new(false);

struct MakingDone;
impl Drop for MakingDone {
    fn drop(&mut self) {
        MAKING.store(false, Ordering::SeqCst);
    }
}

const BAD_NAME: (&str, &str) = ("not a usable name", "쓸 수 없는 이름");

// The clipboard's list read now: its names, how many lines were skipped and why the first was. None: already said,
// as `none` when there is no list, as `note` when every line was skipped.
unsafe fn list_names(main: HWND, none: &str, note: impl Fn(usize, &str) -> String) -> Option<(Vec<String>, usize, String)> {
    let text = match clip_list(main) {
        Ok(Some(ClipList::Text(t))) => t,
        Err(ClipBusy(who)) => {
            warn(clip_busy_note(KO.load(Ordering::Relaxed), &who));
            return None;
        }
        _ => String::new(), // copied files are no list of new names
    };
    let (names, skipped) = folder_list(&text);
    let why = skipped.first().map_or(String::new(), |s| format!("{}: {}", cut40(s), tr2(BAD_NAME)));
    if names.is_empty() {
        warn(if skipped.is_empty() { none.to_string() } else { note(skipped.len(), &why) });
        return None;
    }
    Some((names, skipped.len(), why))
}

// Ctrl+M, +: the clipboard's list read now, asked about when it names 2 or more, made on a worker thread.
pub(crate) unsafe fn make_from_list(i: usize) {
    let (dir, main) = app(|a| (a.s.paths[i].clone(), a.main));
    if stale(i) || !is_fs(&dir) {
        return fail(Fail::NewFolder, "");
    }
    let none = tr("No list of names on the clipboard · copy the folder names first", "클립보드에 이름 목록 없음 · 폴더 이름을 먼저 복사하세요");
    let Some((names, skipped, why)) = list_names(main, none, |n, why| made_note(KO.load(Ordering::Relaxed), 0, 0, n, why)) else { return };
    if names.len() > 1 {
        let eg: Vec<String> = names.iter().take(3).map(|n| cut40(n)).collect();
        let more = if names.len() > 3 { " …" } else { "" };
        let ask = tr("Make {n} folders here?\n\n{dir}\nFor example: {eg}{more}", "여기에 폴더 {n}개를 만들까요?\n\n{dir}\n예: {eg}{more}");
        let ask = ask.replace("{n}", &names.len().to_string()).replace("{dir}", &dir).replace("{eg}", &eg.join(", ")).replace("{more}", more);
        if !ask_do(Some(main), "Grids", &ask, tr("&Yes, make folders", "폴더 만들기(&Y)"), tr2(NO_CANCEL), false, true) {
            return;
        }
    }
    make_folders(i, dir, names, skipped, why, None);
}

// Worker thread: the folders of each name, outermost first, counted in `r`.
unsafe fn make_work(r: &mut Made, names: &[String]) {
    for name in names {
        let mut p = PathBuf::from(&r.dir);
        let mut last = Ok(true); // the last piece: made now / there already / the error
        for (k, piece) in name.split('\\').enumerate() {
            p.push(piece);
            last = match std::fs::create_dir(&p) {
                Ok(()) => {
                    SHChangeNotify(SHCNE_MKDIR, SHCNF_PATHW, Some(HSTRING::from(p.as_os_str()).as_ptr() as _), None);
                    if k == 0 {
                        r.tops.push(p.to_string_lossy().into_owned());
                    }
                    Ok(true)
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && p.is_dir() => Ok(false),
                Err(e) => Err(e),
            };
            if last.is_err() {
                break;
            }
        }
        match last {
            Ok(true) => r.made += 1,
            Ok(false) => r.there += 1,
            Err(e) => {
                r.skipped += 1;
                if r.why.is_empty() {
                    r.why = format!("{}: {e}", cut40(name));
                }
            }
        }
    }
}

// Makes `names` (as folder_list writes them) below `dir` on a worker thread; made_msg says how it went and, for the
// address bar (`go`), goes there. The copied list and the address bar both end up here.
unsafe fn make_folders(i: usize, dir: String, names: Vec<String>, skipped: usize, why: String, go: Option<MadeGo>) {
    if MAKING.swap(true, Ordering::SeqCst) {
        _ = MessageBeep(MB_ICONWARNING); // the last ones are still being made
        return;
    }
    let done = MakingDone;
    let (view, main) = (view_id(i), app(|a| a.main.0 as usize));
    let busy = Busy::new();
    let job = std::thread::Builder::new().spawn(move || {
        let (_busy, _done) = (busy, done);
        let mut r = Made { pane: i, view, made: 0, there: 0, skipped, why, tops: Vec::new(), dir, go };
        make_work(&mut r, &names);
        if r.skipped > 0 {
            off_drop();
        }
        *MADE.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
        _ = PostMessageW(Some(HWND(main as _)), WM_MADE, WPARAM(0), LPARAM(0));
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// the new top folders still to select once the view lists them: (pane, folder, view, paths, ticks left,
// something already selected)
type MadeSel = (usize, String, usize, Vec<String>, u8, bool);
// each tick runs on the UI thread, so a list of thousands only gets its first few hundred selected
const MADE_SEL_MAX: usize = 300;
thread_local! {
    static MADE_SEL: RefCell<Option<MadeSel>> = const { RefCell::new(None) };
}

// WM_MADE on the main window: said on the status line (a warning when none was made), then the new folders
// selected, only while that pane still shows the same view of that folder and nothing else has the keyboard.
pub(crate) unsafe fn made_msg() {
    let Some(mut r) = MADE.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    if let Some(go) = r.go.take().filter(|_| r.skipped == 0) {
        return made_go(&r, go);
    }
    let note = made_note(KO.load(Ordering::Relaxed), r.made, r.there, r.skipped, &r.why);
    if r.made == 0 {
        return warn(note);
    }
    set_note(note);
    select_made(r.pane, r.dir, r.view, r.tops);
}

unsafe fn select_made(pane: usize, dir: String, view: usize, mut tops: Vec<String>) {
    if !tops.is_empty() && rename_ok(pane, &dir) && view_id(pane) == view {
        tops.truncate(MADE_SEL_MAX);
        MADE_SEL.with(|m| *m.borrow_mut() = Some((pane, dir, view, tops, 30, false)));
        SetTimer(None, 0, 100, Some(made_sel_tick));
    }
}

// The address bar's folder is there now (made, or by someone else meanwhile): gone to while the pane still shows what
// it did when asked, else only told. The keyboard goes to the list only from that address bar.
unsafe fn made_go(r: &Made, go: MadeGo) {
    if r.made > 0 {
        let name = mid_cut(&go.name, 80);
        set_note(if KO.load(Ordering::Relaxed) { format!("'{name}' 폴더 만듦") } else { format!("Made folder '{name}'") });
    }
    let i = r.pane;
    if !app(|a| i < a.s.panes() && same_dir(&a.s.paths[i], &go.from)) || view_id(i) != r.view {
        return;
    }
    let edit = pane_ctl(i, ID_EDIT).filter(|&e| e == GetFocus());
    let ok = open_folder_as(i, &Path::new(&r.dir).join(&go.name).to_string_lossy(), go.how, false);
    match edit {
        Some(_) if go.how == Open::Here => focus_view(i),
        Some(e) if ok => addr_reset(i, e),
        _ => {}
    }
}

// ---------- the address bar: a folder path that isn't there yet, made on a second Enter ----------
// (Total Commander's F7 takes a\b\c; mkdir -p, then cd)

// The folder an Enter offered to make: the address bar, its text, and make_target's answer.
#[derive(Clone, PartialEq)]
pub(crate) struct MakeAsk {
    pub(crate) edit: HWND,
    pub(crate) typed: String,
    pub(crate) to: (String, String),
}

// make_target's look at the disk: Some(true) a folder, None nothing there, Some(false) anything else (a file, a broken
// link, no permission, no answer from a server).
pub(crate) fn look_dir(p: &Path) -> Option<bool> {
    match std::fs::metadata(p) {
        Ok(m) => Some(m.is_dir()),
        // ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND
        Err(e) if matches!(e.raw_os_error(), Some(2 | 3)) && std::fs::symlink_metadata(p).is_err() => None,
        Err(_) => Some(false),
    }
}

// The new folders a typed path asks for: (the deepest folder there already, what is missing below it, "a\b\c").
// None: no '\' or '/' typed, a shell place, a path Windows would take from Grids' own folder or drive ("\x", "C:x"),
// a name it refuses, a drive or share that isn't there, or a last name that looks like a file's ("report.pdf": a slip;
// "report.pdf\" is a folder).
pub(crate) fn make_target(cur: Option<&str>, typed: &str, look: impl Fn(&Path) -> Option<bool>) -> Option<(String, String)> {
    let typed = typed.trim();
    let whole = |p: &str| {
        let drive = p.starts_with(|c: char| c.is_ascii_alphabetic()) && matches!(p.get(1..3), Some(":\\" | ":/"));
        drive || p.starts_with(r"\\") && !p.starts_with(r"\\?") && !p.starts_with(r"\\.")
    };
    // %TEMP%\x isn't expanded here: never a folder named %TEMP%
    if !typed.contains(['\\', '/']) || typed.starts_with('%') {
        return None;
    }
    let path = if is_rel(typed) {
        Path::new(cur?).join(typed)
    } else if whole(typed) {
        typed.into()
    } else {
        return None;
    };
    let full = std::path::absolute(path).ok()?;
    if !whole(full.to_str()?) {
        return None; // a device: a\NUL can come back as \\.\NUL
    }
    let (stem, ext) = full.file_name()?.to_str()?.rsplit_once('.').unwrap_or_default();
    let file = !stem.is_empty() && (1..=5).contains(&ext.len()) && ext.bytes().all(|c| c.is_ascii_alphanumeric()) && ext.bytes().any(|c| c.is_ascii_alphabetic());
    if file && !typed.ends_with(['\\', '/']) {
        return None;
    }
    let (mut dir, mut names) = (full.as_path(), Vec::new());
    loop {
        match look(dir) {
            Some(true) => break,
            Some(false) => return None,
            None => names.push(dir.file_name()?.to_str()?),
        }
        dir = dir.parent()?;
    }
    names.reverse();
    let (mut ok, bad) = folder_list(&names.join("\\"));
    (ok.len() == 1 && bad.is_empty()).then(|| (dir.to_string_lossy().into_owned(), ok.remove(0)))
}

// Enter again on the same words in the same address bar, for the same new folders, in time.
pub(crate) fn make_sure(asked: Option<&(MakeAsk, Instant)>, ask: &MakeAsk, now: Instant) -> bool {
    asked.is_some_and(|(a, until)| a == ask && now < *until)
}

// Enter on a path make_target can make: the first only says what a second one within 10 s makes and opens.
pub(crate) unsafe fn make_or_ask(i: usize, edit: HWND, typed: &str, to: (String, String), how: Open) {
    app(|x| x.held = Some(VK_RETURN.0)); // the Enter still down is no second one, nor reaches the list gone to
    let ask = MakeAsk { edit, typed: typed.to_string(), to };
    let now = Instant::now();
    if make_sure(app(|a| a.make_ask.take()).as_ref(), &ask, now) {
        let ((dir, name), from) = (ask.to, app(|a| a.s.paths[i].clone()));
        return make_folders(i, dir, vec![name.clone()], 0, String::new(), Some(MadeGo { name, how, from }));
    }
    let note = fail_text(Fail::AddrMake, &mid_cut(&ask.to.1, 80), KO.load(Ordering::Relaxed));
    app(|a| a.make_ask = Some((ask, now + Duration::from_secs(10))));
    _ = MessageBeep(MB_ICONWARNING);
    warn_note(note, 10);
}

// Selects the new folders the view lists by now; stops once each was selected, after 3 s, or when the pane
// shows something else or the keyboard went elsewhere (then whatever got selected stays, nothing more).
unsafe extern "system" fn made_sel_tick(_: HWND, _: u32, id: usize, _: u32) {
    let Some((i, dir, view, mut tops, left, started)) = MADE_SEL.with(|m| m.borrow_mut().take()) else {
        _ = KillTimer(None, id);
        return;
    };
    let Some(sv) = view_of::<IShellView>(i) else {
        _ = KillTimer(None, id);
        return;
    };
    if !rename_ok(i, &dir) || view_id(i) != view {
        _ = KillTimer(None, id);
        return;
    }
    // selected names leave the list, so each later tick only retries the ones not listed yet, and only the very
    // first selection clears what was selected before (not again once the user may have changed it)
    let mut started = started;
    tops.retain(|p| {
        let mut pidl = std::ptr::null_mut();
        if SHParseDisplayName(&HSTRING::from(p.as_str()), None, &mut pidl, 0, None).is_err() {
            return true;
        }
        let first = SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0 | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0;
        let ok = sv.SelectItem(ILFindLastID(pidl), (if started { SVSI_SELECT.0 } else { first }) as u32).is_ok();
        CoTaskMemFree(Some(pidl as _));
        started |= ok;
        !ok
    });
    if tops.is_empty() || left == 0 {
        _ = KillTimer(None, id);
    } else {
        MADE_SEL.with(|m| *m.borrow_mut() = Some((i, dir, view, tops, left - 1, started)));
    }
}

// ---------- Shift+F5: dated copies of the selected items, next to them ----------
// (Total Commander's Shift+F5 copy under a new name in the same folder, XYplorer's "duplicate with date stamp")

pub(crate) const ID_STAMP: usize = 1143; // ⇄ menu (1141 / 1142 are dialog jump timers, 1138 stays unused)

// "Report.docx" → "Report (2026-11-27 14.30).docx"; k ≥ 2 → "Report (2026-11-27 14.30) (2).docx". A folder,
// or a name with no '.', only a leading one (".gitignore") or a space / ')' after the last one ("README (… 14.30)"
// stamped again, "Meeting 3.5 notes"), takes it all at the end. '.' stands in for ':'.
pub(crate) fn stamp_name(name: &str, is_dir: bool, t: &SYSTEMTIME, k: u32) -> String {
    let (stem, ext) = if is_dir { (name, "") } else { stamp_ext(name) };
    let stamp = format!("{stem} ({:04}-{:02}-{:02} {:02}.{:02})", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute);
    format!("{}{ext}", group_name(&stamp, k))
}

// A file's name cut where the stamp goes: (stem, ".docx", or "" when it all goes at the end).
pub(crate) fn stamp_ext(name: &str) -> (&str, &str) {
    match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.contains([' ', ')']) => name.split_at(s.len()),
        _ => (name, ""),
    }
}

// The first stamp_name not taken; None when 999 are.
pub(crate) fn stamp_free(name: &str, is_dir: bool, t: &SYSTEMTIME, taken: impl Fn(&str) -> bool) -> Option<String> {
    (1..1000).map(|k| stamp_name(name, is_dir, t, k)).find(|n| !taken(n))
}

// dated copies, copies_from_list's or replace_content's are under way: another run meanwhile only says so (both would
// pick the same names)
static STAMPING: AtomicBool = AtomicBool::new(false);

struct StampingDone;
impl Drop for StampingDone {
    fn drop(&mut self) {
        STAMPING.store(false, Ordering::SeqCst);
    }
}

// a finished run, for the UI thread (WM_STAMPED): items picked, the copy's name when there was one,
// and whether anything was skipped or cancelled (then no count is claimed)
static STAMPED: Mutex<Option<(usize, String, bool)>> = Mutex::new(None);

// Shift+F5 in a file list: the pane's whole selection, as the ⇄ menu counts it.
pub(crate) unsafe fn stamp_key(i: usize) {
    let picked = pane_picked(i);
    start_stamp_copy(i, picked);
}

// Copies the items into their own folder under dated names, on a worker thread: one undoable shell copy that
// never replaces anything. The selection stays on the originals. Shift+F5 and the ⇄ menu both end up here.
pub(crate) unsafe fn start_stamp_copy(i: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let (dir, main) = app(|a| (a.s.paths[i].clone(), a.main.0 as usize));
    let srcs = match picked {
        _ if stale(i) => return fail(Fail::StampCant, ""), // still showing the last session's folder, not `dir`
        Ok(s) if group_ok(&s, &dir) => s,
        Err(Pick::Empty) => return fail(Fail::StampEmpty, ""),
        Err(Pick::TooMany) => return fail(Fail::StampTooMany, ""),
        _ => return fail(Fail::StampCant, ""),
    };
    if STAMPING.swap(true, Ordering::SeqCst) {
        return fail(Fail::StampBusy, "");
    }
    let done = StampingDone;
    let busy = Busy::new();
    let job = std::thread::Builder::new().spawn(move || {
        let _busy = busy;
        let _done = done;
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let res = stamp_work(&srcs, &dir);
        if !matches!(res, Ok((_, false))) {
            off_drop();
        }
        match res {
            Ok((first, aborted)) => {
                *STAMPED.lock().unwrap_or_else(|e| e.into_inner()) = Some((srcs.len(), first, aborted));
                _ = PostMessageW(Some(HWND(main as _)), WM_STAMPED, WPARAM(0), LPARAM(0));
            }
            Err(e) => {
                if !is_cancel(e.code()) {
                    let text = HSTRING::from(format!("{}{}", tr("Copying failed: ", "복사하지 못했습니다: "), e.message()));
                    MessageBoxW(None, &text, w!("Grids"), MB_ICONWARNING);
                }
            }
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

// Worker thread: names picked here (the disk is asked off the UI thread), all with the same minute.
// Ok((first new name, anything skipped or cancelled)).
unsafe fn stamp_work(srcs: &[String], dir: &str) -> Result<(String, bool)> {
    let t = GetLocalTime();
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
    // FOF_RENAMEONCOLLISION: a name that turns up meanwhile is never replaced, the copy gets Windows' own name
    op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR | FOFX_ADDUNDORECORD | FOF_RENAMEONCOLLISION)?;
    let to: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(dir), None)?;
    let mut picked: Vec<String> = Vec::new();
    for s in srcs {
        let is_dir = std::fs::metadata(s).or_else(|_| std::fs::symlink_metadata(s)).is_ok_and(|m| m.is_dir());
        // symlink_metadata: a broken link still holds its name
        let taken = |n: &str| picked.iter().any(|p| p.eq_ignore_ascii_case(n)) || std::fs::symlink_metadata(Path::new(dir).join(n)).is_ok();
        let Some(new) = stamp_free(base_of(s), is_dir, &t, taken) else { return Err(ERROR_FILE_EXISTS.to_hresult().into()) };
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(s), None)?;
        op.CopyItem(&item, &to, &HSTRING::from(new.as_str()), None)?;
        picked.push(new);
    }
    op.PerformOperations()?;
    let aborted = op.GetAnyOperationsAborted().map_or(true, |b| b.as_bool());
    Ok((picked.into_iter().next().unwrap_or_default(), aborted))
}

// WM_STAMPED on the main window: said on the status line; the selection stays on the originals, so the next
// Enter opens the original to work on, with the dated copy kept aside.
pub(crate) unsafe fn stamped_msg() {
    let copied = COPIED.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(r) = copied {
        return copied_msg(r);
    }
    let replaced = REPLACED.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(r) = replaced {
        return replaced_msg(r);
    }
    let Some((n, first, aborted)) = STAMPED.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    note_in_front(stamped_note(KO.load(Ordering::Relaxed), n, &first, aborted));
}

unsafe fn note_in_front(note: String) {
    // a big folder may end with Grids behind or minimized: said once it is back, as a finished copy is
    let main = app(|a| a.main);
    if !app_in_front() || IsIconic(main).as_bool() || !IsWindowVisible(main).as_bool() {
        say_when_back(note);
    } else {
        set_note(note);
    }
}

pub(crate) fn stamped_note(ko: bool, n: usize, first: &str, aborted: bool) -> String {
    match (ko, aborted, n) {
        (true, true, _) => "날짜 붙인 사본 만들기 끝 (일부 건너뜀 또는 취소)".into(),
        (false, true, _) => "Dated copies ended (some skipped or cancelled)".into(),
        (true, false, 1) => format!("날짜 붙인 사본 만듦: {first}"),
        (false, false, 1) => format!("Made a dated copy: {first}"),
        (true, false, _) => format!("날짜 붙인 사본 {n}개 만듦"),
        (false, false, _) => format!("Made {n} dated copies"),
    }
}

// ---------- ⇄ menu _: a copy of one form for each name in a copied list ----------
// (Word's Mail Merge and XYplorer's "New Items from list", for a file or a folder as it is)

pub(crate) const ID_COPIES: usize = 1208; // ⇄ menu (1207 is ID_DOC_PICS)
const COPIES_MAX: usize = 1000; // copies per run

#[derive(Default)]
pub(crate) struct CopyNames {
    new: Vec<String>,
    there: usize,
    skipped: usize,
    why: String, // the first one skipped
}

// "Form.xlsx" and "Kim" → "Form_Kim.xlsx", cut where stamp_ext does; a folder takes it at the end. A name already
// there is only counted, so a list with a few more people makes just theirs. `names`: as folder_list writes them;
// one with a '\' (a folder in a folder) or giving more than `max` UTF-16 units is skipped.
pub(crate) fn copy_names(name: &str, is_dir: bool, names: &[String], max: usize, taken: impl Fn(&str) -> bool) -> CopyNames {
    let (stem, ext) = if is_dir { (name, "") } else { stamp_ext(name) };
    let mut r = CopyNames::default();
    for n in names {
        let new = format!("{stem}_{n}{ext}");
        let long = new.encode_utf16().count() > max;
        if long || n.contains('\\') {
            r.skipped += 1;
            if r.why.is_empty() {
                r.why = format!("{}: {}", cut40(n), if long { tr("the name gets too long", "이름이 너무 길어짐") } else { tr2(BAD_NAME) });
            }
        } else if taken(&new) {
            r.there += 1;
        } else {
            r.new.push(new);
        }
    }
    r
}

// The longest name that still fits in `dir`: paths up to 259 (a folder's 247), or Windows asks about each one.
pub(crate) fn name_room(dir: &str, is_dir: bool) -> usize {
    let path: usize = if is_dir { 247 } else { 259 };
    path.saturating_sub(dir.trim_end_matches('\\').encode_utf16().count() + 1).min(255)
}

// "Made 32 copies · 2 already there · 1 skipped (CON: not a usable name)"; no count of them when it was cut short
pub(crate) fn copied_note(ko: bool, made: usize, there: usize, skipped: usize, why: &str, aborted: bool) -> String {
    let what = match (ko, aborted, made) {
        (true, true, _) => "사본 만들기 끝 (일부 건너뜀 또는 취소)".to_string(),
        (false, true, _) => "Copying ended (some skipped or cancelled)".to_string(),
        (true, false, n) => format!("사본 {n}개 만듦"),
        (false, false, 1) => "Made 1 copy".to_string(),
        (false, false, n) => format!("Made {n} copies"),
    };
    what + &made_rest(ko, there, skipped, why)
}

// a finished run, for the UI thread (WM_STAMPED)
#[derive(Default)]
struct Copied {
    pane: usize,
    dir: String,
    view: usize,
    made: usize,
    there: usize,
    skipped: usize,
    why: String,
    tops: Vec<String>, // the new copies, selected once listed
    aborted: bool,
}

static COPIED: Mutex<Option<Copied>> = Mutex::new(None);

// The one selected file or folder copied beside itself for each name in the clipboard's list, asked about when it
// names 2 or more: one undoable shell copy on a worker thread that never replaces anything.
pub(crate) unsafe fn copies_from_list(i: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let (dir, main) = app(|a| (a.s.paths[i].clone(), a.main));
    let src = match picked {
        Ok(mut p) if !stale(i) && p.len() == 1 && group_ok(&p, &dir) => p.remove(0),
        _ => return warn(tr("Copies can't be made of this here", "여기서는 이 항목의 사본을 만들 수 없음").into()),
    };
    let ko = KO.load(Ordering::Relaxed);
    let none = tr("No list of names on the clipboard · copy the names first, then just select the file", "클립보드에 이름 목록 없음 · 이름을 먼저 복사하고, 파일은 선택만 하세요");
    let Some((names, skipped, why)) = list_names(main, none, |n, why| copied_note(ko, 0, 0, n, why, false)) else { return };
    if names.len() > COPIES_MAX {
        let max = group_digits(COPIES_MAX as u64);
        return warn(if ko { format!("복사한 목록의 이름이 {max}개를 넘음 · 한 번에 {max}개까지") } else { format!("Over {max} names in the copied list · up to {max} copies at a time") });
    }
    if STAMPING.swap(true, Ordering::SeqCst) {
        return fail(Fail::StampBusy, "");
    }
    let done = StampingDone;
    // a network drive isn't asked on the UI thread: the names as listed, and no size
    let look = if on_local_drive(&dir) { std::fs::metadata(&src).ok() } else { None };
    let eg = match &look {
        Some(m) => copy_names(base_of(&src), m.is_dir(), &names, name_room(&dir, m.is_dir()), |_| false).new,
        None => names.clone(),
    };
    if eg.len() > 1 {
        let n = eg.len();
        let more = if n > 3 { " …" } else { "" };
        let eg = eg.iter().take(3).map(|e| mid_cut(e, 60)).collect::<Vec<_>>().join(", ");
        let size = look.filter(|m| m.is_file()).map(|m| human(m.len().saturating_mul(n as u64)));
        let ask = if ko {
            let size = size.map_or(String::new(), |s| format!("\n모두 합쳐 최대 {s}"));
            format!("사본 {n}개를 만들까요?\n\n{dir}\n예: {eg}{more}{size}\n이미 있는 이름은 그대로 둡니다.")
        } else {
            let size = size.map_or(String::new(), |s| format!("\nUp to {s} in all"));
            format!("Make {n} copies?\n\n{dir}\nFor example: {eg}{more}{size}\nNames already there are left as they are.")
        };
        if !ask_do(Some(main), "Grids", &ask, tr("&Yes, make copies", "사본 만들기(&Y)"), tr2(NO_CANCEL), false, true) {
            return;
        }
    }
    let mut r = Copied { pane: i, view: view_id(i), dir, skipped, why, ..Default::default() };
    let (busy, main) = (Busy::new(), main.0 as usize);
    let job = std::thread::Builder::new().spawn(move || {
        let (_busy, _done) = (busy, done);
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let res = copies_work(&mut r, &src, &names, Default::default());
        if res.is_err() || r.aborted || r.skipped > 0 {
            off_drop();
        }
        match res {
            Ok(()) => {
                *COPIED.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                _ = PostMessageW(Some(HWND(main as _)), WM_STAMPED, WPARAM(0), LPARAM(0));
            }
            Err(e) => {
                let text = HSTRING::from(format!("{}{}", tr("Copying failed: ", "복사하지 못했습니다: "), e.message()));
                MessageBoxW(None, &text, w!("Grids"), MB_ICONWARNING);
            }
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

// Worker thread: the copies of `src` not there yet, counted in `r`. `extra`: more flags (the test's: no windows).
unsafe fn copies_work(r: &mut Copied, src: &str, names: &[String], extra: FILEOPERATION_FLAGS) -> Result<()> {
    let is_dir = std::fs::metadata(src).or_else(|_| std::fs::symlink_metadata(src)).is_ok_and(|m| m.is_dir());
    let dir = PathBuf::from(&r.dir);
    // symlink_metadata: a broken link still holds its name
    let plan = copy_names(base_of(src), is_dir, names, name_room(&r.dir, is_dir), |n| std::fs::symlink_metadata(dir.join(n)).is_ok());
    r.there = plan.there;
    r.skipped += plan.skipped;
    if r.why.is_empty() {
        r.why = plan.why;
    }
    if plan.new.is_empty() {
        return Ok(());
    }
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
    // FOF_RENAMEONCOLLISION: as in stamp_work, never replaced
    op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR | FOFX_ADDUNDORECORD | FOF_RENAMEONCOLLISION | extra)?;
    let to: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(r.dir.as_str()), None)?;
    for n in &plan.new {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(src), None)?;
        op.CopyItem(&item, &to, &HSTRING::from(n.as_str()), None)?;
    }
    r.aborted = match op.PerformOperations() {
        Err(e) if !is_cancel(e.code()) => return Err(e),
        Err(_) => true, // some may be made already
        Ok(()) => op.GetAnyOperationsAborted().map_or(true, |b| b.as_bool()),
    };
    r.tops = plan.new.iter().map(|n| dir.join(n)).filter(|p| !r.aborted || std::fs::symlink_metadata(p).is_ok()).map(|p| p.to_string_lossy().into_owned()).collect();
    r.made = r.tops.len();
    Ok(())
}

// Said on the status line (a warning when none was made), then the copies selected, as made_msg does.
unsafe fn copied_msg(r: Copied) {
    let note = copied_note(KO.load(Ordering::Relaxed), r.made, r.there, r.skipped, &r.why, r.aborted);
    if r.made == 0 && !r.aborted {
        return warn(note);
    }
    note_in_front(note);
    select_made(r.pane, r.dir, r.view, r.tops);
}

// ---------- ⇄ menu }: the selected file takes the copied file's content and keeps its name ----------
// (Google Drive's "Upload new version", a design app's "Replace image"; the old content stays as a dated copy)

pub(crate) const ID_REPLACE: usize = 1235; // ⇄ menu (1230–1234 are taken, some by the view menu)

#[derive(Debug, PartialEq)]
pub(crate) enum NoReplace {
    Nothing,
    Many,
    Same,
    Folder,
    Ext,
}

// The one copied file whose content `dst` can take. An extension in any case is the same one, and so are jpg and jpeg.
pub(crate) fn replace_src(mut copied: Vec<String>, dst: &str, is_dir: impl Fn(&str) -> bool) -> std::result::Result<String, NoReplace> {
    let ext = |p: &str| {
        let e = Path::new(p).extension().map(|e| e.to_string_lossy().to_lowercase());
        if e.as_deref() == Some("jpeg") { Some("jpg".into()) } else { e }
    };
    if copied.len() > 1 {
        return Err(NoReplace::Many);
    }
    let Some(src) = copied.pop() else { return Err(NoReplace::Nothing) };
    if same_dir(&src, dst) {
        Err(NoReplace::Same)
    } else if is_dir(&src) || is_dir(dst) {
        Err(NoReplace::Folder)
    } else if ext(&src) != ext(dst) {
        Err(NoReplace::Ext)
    } else {
        Ok(src)
    }
}

const REPLACE_FOLDER: (&str, &str) = ("Only a file can take a file's content, not a folder or a link", "파일끼리만 바꿀 수 있음 · 폴더나 링크는 안 됨");

// a finished run, for the UI thread (WM_STAMPED): pane, folder, view, the file's name, its old content's
type Replaced = (usize, String, usize, String, String);
static REPLACED: Mutex<Option<Replaced>> = Mutex::new(None);

// The clipboard read now, always asked about; then on a worker thread. A cut file is only copied too.
pub(crate) unsafe fn replace_content(i: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let (dir, main) = app(|a| (a.s.paths[i].clone(), a.main));
    let dst = match picked {
        Ok(mut p) if !stale(i) && p.len() == 1 && group_ok(&p, &dir) => p.remove(0),
        _ => return warn(tr("This item's content can't be replaced here", "여기서는 이 항목의 내용을 바꿀 수 없음").into()),
    };
    let ko = KO.load(Ordering::Relaxed);
    let copied = match clip_files(main) {
        Ok(c) => c,
        Err(ClipBusy(who)) => return warn(clip_busy_note(ko, &who)),
    };
    // a network drive isn't asked on the UI thread: the worker looks again
    let src = match replace_src(copied, &dst, |p| on_local_drive(p) && Path::new(p).is_dir()) {
        Ok(s) => s,
        Err(why) => {
            let why = match why {
                NoReplace::Nothing => ("No copied file · Ctrl+C the new file in Explorer or Grids, then just select the one to replace", "복사한 파일 없음 · 새 파일을 탐색기나 Grids에서 Ctrl+C로 복사하고, 바꿀 파일은 선택만 하세요"),
                NoReplace::Many => ("More than one item is copied · copy just the new file", "복사한 항목이 여러 개임 · 새 파일 하나만 복사하세요"),
                NoReplace::Same => ("The copied file is this very file · select the one to replace", "복사한 파일과 고른 파일이 같음 · 바꿀 파일을 고르세요"),
                NoReplace::Folder => REPLACE_FOLDER,
                NoReplace::Ext => ("The copied file has another extension · only the same type can be swapped in", "복사한 파일과 확장명이 다름 · 같은 종류의 파일로만 바꿀 수 있음"),
            };
            return warn(tr2(why).into());
        }
    };
    if STAMPING.swap(true, Ordering::SeqCst) {
        return fail(Fail::StampBusy, "");
    }
    let done = StampingDone;
    let name = base_of(&dst).to_string();
    let look = |p: &str| std::fs::metadata(p).ok().map(|m| (m.last_write_time(), m.len()));
    let both = if on_local_drive(&dst) && on_local_drive(&src) { look(&dst).zip(look(&src)) } else { None };
    let ask = replace_ask(ko, &name, base_of(&src), both);
    if !ask_do(Some(main), "Grids", &ask, tr("&Yes, replace", "내용 바꾸기(&Y)"), tr2(NO_CANCEL), false, false) {
        return;
    }
    let (view, busy, main) = (view_id(i), Busy::new(), main.0 as usize);
    let job = std::thread::Builder::new().spawn(move || {
        let (_busy, _done) = (busy, done);
        match replace_work(&dir, &name, &src) {
            Ok(old) => {
                SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_PATHW, Some(HSTRING::from(dir.as_str()).as_ptr() as _), None);
                *REPLACED.lock().unwrap_or_else(|e| e.into_inner()) = Some((i, dir, view, name, old));
                _ = PostMessageW(Some(HWND(main as _)), WM_STAMPED, WPARAM(0), LPARAM(0));
            }
            Err(why) => {
                off_drop();
                MessageBoxW(None, &HSTRING::from(why), w!("Grids"), MB_ICONWARNING);
            }
        }
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// The question. `both`: (date modified, size) of the file there now, then of the copied one; None: one is on a network drive.
fn replace_ask(ko: bool, name: &str, src: &str, both: Option<((u64, u64), (u64, u64))>) -> String {
    let (stem, ext) = stamp_ext(name);
    let old = format!("{} ({}){ext}", mid_cut(stem, 50), if ko { "날짜 시각" } else { "date time" });
    let (name, src) = (mid_cut(name, 60), mid_cut(src, 60));
    let mut s = if ko { format!("{name}의 내용을 {src}로 바꿀까요?\n\n") } else { format!("Replace the content of {name} with {src}?\n\n") };
    if let Some((now, new)) = both {
        let line = |(t, len): (u64, u64)| format!("{} · {}", date_min(local_date(t)), human(len));
        let (a, b) = if ko { ("지금 파일", "복사한 파일") } else { ("File there now", "Copied file") };
        s += &format!("{a}: {}\n{b}: {}\n", line(now), line(new));
        if new.0 < now.0 {
            s += if ko { "주의: 복사한 파일이 지금 파일보다 오래됐습니다.\n" } else { "Note: the copied file is older than the one there now.\n" };
        }
        s += "\n";
    }
    s + &if ko {
        format!("이름은 그대로이고, 옛 내용은 옆에 '{old}' 사본으로 남습니다.\nCtrl+Z로는 되돌릴 수 없습니다.")
    } else {
        format!("The name stays, and the old content is kept beside it as '{old}'.\nCtrl+Z can't undo this.")
    }
}

// Worker thread: `src`'s content into `name`. Ok: the name its old content is kept under; Err: why it wasn't done.
// The new content is all there under a temporary name before the file is touched, and the swap itself keeps the old one.
unsafe fn replace_work(dir: &str, name: &str, src: &str) -> std::result::Result<String, String> {
    let ko = KO.load(Ordering::Relaxed);
    let at = |n: &str| HSTRING::from(api_path(dir, n));
    let taken = |n: &str| std::fs::symlink_metadata(api_path(dir, n)).is_ok(); // a broken link still holds its name
    let not = |why: &str| if ko { format!("{name}: 내용을 바꾸지 않았습니다.\n\n{why}") } else { format!("{name} was not changed.\n\n{why}") };
    let io = |e: std::io::Error| not(&e.to_string());
    let from = api_path("", src);
    // the file itself, not followed: a link would be swapped in place of what it points to
    let old = std::fs::symlink_metadata(api_path(dir, name)).map_err(io)?;
    let new = std::fs::metadata(&from).map_err(io)?;
    if !old.is_file() || !new.is_file() {
        return Err(not(tr2(REPLACE_FOLDER)));
    }
    let tmp = fresh_name("~grids-new.tmp", taken);
    let tmp_path = api_path(dir, &tmp);
    let drop_tmp = || _ = std::fs::remove_file(&tmp_path);
    if let Err(e) = CopyFileW(&HSTRING::from(from.as_str()), &at(&tmp), true) {
        // a file given that name meanwhile isn't ours
        if ![ERROR_FILE_EXISTS, ERROR_ALREADY_EXISTS].iter().any(|c| c.to_hresult() == e.code()) {
            drop_tmp();
        }
        let why = why_text(ko, e.code(), false);
        return Err(not(&if ko { format!("{}: 복사하지 못함 ({why})", base_of(src)) } else { format!("{} could not be copied ({why})", base_of(src)) }));
    }
    // a file still being written comes out another size; a read-only one may be neither swapped in nor removed
    let whole = std::fs::metadata(&tmp_path).and_then(|m| {
        let mut p = m.permissions();
        if p.readonly() {
            p.set_readonly(false);
            std::fs::set_permissions(&tmp_path, p)?;
        }
        Ok(m.len() == new.len())
    });
    if !matches!(whole, Ok(true)) {
        drop_tmp();
        return Err(not(tr("The new file could not be copied whole. Try again.", "새 파일을 끝까지 복사하지 못했습니다. 다시 해 보세요.")));
    }
    // picked right before the swap: ReplaceFileW silently deletes a file already under the backup's name
    let Some(bak) = stamp_free(name, false, &GetLocalTime(), taken).filter(|b| b.encode_utf16().count() <= name_room(dir, false)) else {
        drop_tmp();
        return Err(not(tr("The dated name for its old content would be too long.", "옛 내용에 붙일 날짜 이름이 너무 길어집니다.")));
    };
    let Err(e) = ReplaceFileW(&at(name), &at(&tmp), &at(&bak), REPLACE_FILE_FLAGS(0), None, None) else { return Ok(bak) };
    // ERROR_UNABLE_TO_MOVE_REPLACEMENT_2: the file already has the backup's name. Back first, never over another one.
    let lost = !taken(name) && taken(&bak) && MoveFileExW(&at(&bak), &at(name), MOVE_FILE_FLAGS(0)).is_err();
    drop_tmp();
    let why = why_text(ko, e.code(), false);
    if lost {
        return Err(if ko {
            format!("{name}: 바꾸다가 실패했습니다 ({why}).\n\n원래 파일은 아래 이름으로 남아 있습니다. 이름을 되돌려 주세요.\n{bak}")
        } else {
            format!("Replacing {name} failed ({why}).\n\nThe original file is still there under the name below; please rename it back.\n{bak}")
        });
    }
    if [ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION, ERROR_USER_MAPPED_FILE].iter().any(|c| c.to_hresult() == e.code()) {
        return Err(not(tr("Another program is using it. Ctrl+M, W shows which one.", "다른 프로그램이 사용 중입니다. Ctrl+M, W로 어떤 프로그램인지 볼 수 있습니다.")));
    }
    Err(not(&why))
}

// The view may take the swap for a rename and move the selection to the old content's copy: the file is selected again.
unsafe fn replaced_msg((pane, dir, view, name, old): Replaced) {
    note_in_front(if KO.load(Ordering::Relaxed) { format!("{name} 내용을 바꿈 · 옛 내용: {old}") } else { format!("Replaced the content of {name} · old content: {old}") });
    let full = Path::new(&dir).join(&name).to_string_lossy().into_owned();
    select_made(pane, dir, view, vec![full]);
}

// ---------- Ctrl+E: the chosen files in an editor, never run ----------
// (Total Commander's F4 Edit, Directory Opus / XYplorer's Edit command; F4 is the address bar's here)

pub(crate) const EDIT_MAX: usize = 10; // files handed over per press
const EDIT_SCAN_MAX: u32 = 2000; // how far into the selection files are counted

/// How Ctrl+E opens one file. Never with its own default verb: a .bat, .reg or .vbs would run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum EditHow {
    Verb,   // its type's own "edit" verb (.bat / .cmd in Notepad, .ps1 in its editor, a picture in Paint …)
    Text,   // as a .txt: the user's text editor, else Notepad
    Binary, // not text: left alone
    Online, // online-only and not text by its type: not downloaded just to look
}

/// verb: its type has an "edit" verb; online: only in the cloud (its content is never read here); text_type: its
/// type is perceived as text; head: its first 8 KB, read only when asked. A file that can't be read goes by its type.
pub(crate) fn edit_how(verb: bool, online: bool, text_type: bool, head: impl FnOnce() -> Option<Vec<u8>>) -> EditHow {
    let text = |t: bool| if t { EditHow::Text } else { EditHow::Binary };
    if verb {
        EditHow::Verb
    } else if online {
        if text_type { EditHow::Text } else { EditHow::Online }
    } else {
        text(head().map_or(text_type, |b| looks_text(&b)))
    }
}

/// What Ctrl+E did, for the status line: `opened` handed to an editor out of `picked` sent; `total`: the files
/// chosen (None: more than were counted); `skipped`: left alone (binary, online-only) or not opened.
pub(crate) fn edited_note(ko: bool, opened: usize, picked: usize, total: Option<usize>, skipped: usize) -> String {
    let cut = total.map_or(picked >= EDIT_MAX, |t| t > picked);
    let mut note = match (ko, cut, total) {
        (true, true, Some(t)) => format!("편집기로 {opened}/{t}개만 열었습니다 (한 번에 {EDIT_MAX}개까지)"),
        (true, true, None) => format!("편집기로 {opened}개만 열었습니다 (한 번에 {EDIT_MAX}개까지)"),
        (true, false, _) => format!("편집기로 {opened}개를 열었습니다"),
        (false, true, Some(t)) => format!("Opened {opened} of {t} files in an editor ({EDIT_MAX} at a time)"),
        (false, true, None) => format!("Opened {opened} files in an editor ({EDIT_MAX} at a time)"),
        (false, false, _) => format!("Opened {opened} in an editor"),
    };
    if skipped > 0 {
        note += &if ko { format!(" · {skipped}개 건너뜀") } else { format!(" · {skipped} skipped") };
    }
    note
}

// The files Ctrl+E opens: the selected ones when the focused item is among them (or nothing has the focus), else
// the focused one, in view order. Real folders (not ZIPs) and items without a file path (This PC, inside a ZIP)
// are left out. The first `max`, and how many there were (None: the selection is longer than EDIT_SCAN_MAX).
// Alt+Shift+Enter's too.
unsafe fn edit_targets(i: usize, max: usize) -> (Vec<String>, Option<usize>) {
    let Some(fv) = view_of::<IFolderView2>(i) else { return (Vec::new(), Some(0)) };
    let file = |it: &IShellItem| {
        let attr = it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).unwrap_or_default().0;
        (!real_folder(attr)).then(|| it.GetDisplayName(SIGDN_FILESYSPATH).ok().map(|p| pwstr(p))).flatten()
    };
    let focus = fv.GetFocusedItem().ok().filter(|&k| k >= 0);
    if let Some(k) = focus.filter(|&k| is_selected(&fv, k) != Some(true)) {
        let one: Vec<String> = fv.GetItem::<IShellItem>(k).ok().and_then(|it| file(&it)).into_iter().collect();
        let n = one.len();
        return (one, Some(n));
    }
    let sel = fv.Items::<IShellItemArray>(_SVGIO(SVGIO_SELECTION.0 | SVGIO_FLAG_VIEWORDER.0)).or_else(|_| fv.GetSelection(false));
    let Ok(arr) = sel else { return (Vec::new(), Some(0)) };
    let n = arr.GetCount().unwrap_or(0);
    let (mut paths, mut count) = (Vec::new(), 0);
    for k in 0..n.min(EDIT_SCAN_MAX) {
        if let Some(p) = arr.GetItemAt(k).ok().and_then(|it| file(&it)) {
            count += 1;
            if paths.len() < max {
                paths.push(p);
            }
        }
    }
    (paths, (n <= EDIT_SCAN_MAX).then_some(count))
}

// a finished Ctrl+E, for the UI thread (WM_EDITED: boxed in its lParam)
pub(crate) struct Edited {
    picked: usize,
    total: Option<usize>,
    opened: usize,
    binary: usize,
    online: usize,
    failed: Option<String>, // the first file no editor took
}

// Ctrl+E in a file list: the files go to a worker thread (it reads their heads and waits on the shell), the
// status line hears back once.
pub(crate) unsafe fn edit_files(i: usize) {
    let (paths, total) = edit_targets(i, EDIT_MAX);
    if paths.is_empty() {
        return warn(with_habit(fail_text(Fail::EditNone, "", KO.load(Ordering::Relaxed))));
    }
    let main = app(|a| a.main.0 as usize);
    let job = std::thread::Builder::new().spawn(move || {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let mut done = Edited { picked: paths.len(), total, opened: 0, binary: 0, online: 0, failed: None };
        for p in &paths {
            match edit_one(p) {
                Some(EditHow::Binary) => done.binary += 1,
                Some(EditHow::Online) => done.online += 1,
                Some(_) => done.opened += 1,
                None => _ = done.failed.get_or_insert_with(|| base_of(p).to_string()),
            }
        }
        if com {
            CoUninitialize();
        }
        // the box comes back if the message can't be posted (the window is gone)
        let ptr = Box::into_raw(Box::new(done));
        if PostMessageW(Some(HWND(main as _)), WM_EDITED, WPARAM(0), LPARAM(ptr as isize)).is_err() {
            drop(Box::from_raw(ptr));
        }
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// One file by its path (grids-keys.txt) in its editor, as Ctrl+E opens one; a beep when no editor took it.
pub(crate) unsafe fn edit_path(path: String) {
    let job = std::thread::Builder::new().spawn(move || {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        if edit_one(&path).is_none() {
            _ = MessageBeep(MB_ICONWARNING);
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

// Worker thread: one file in its editor. Some(how it went: Verb / Text opened, Binary / Online left alone),
// None when no editor took it. Order: its "edit" verb, then as a .txt, then Notepad; each step only after the
// one before failed, and never the file's own "open".
unsafe fn edit_one(path: &str) -> Option<EditHow> {
    let ext = Path::new(path).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let dir = Path::new(path).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    let online = std::fs::metadata(path).is_ok_and(|m| held_cloud_only(m.file_attributes()));
    let verb = !ext.is_empty() && has_edit_verb(&ext);
    if verb && shell_run(w!("edit"), path, None, false, &dir) {
        return Some(EditHow::Verb);
    }
    let head = || {
        use std::io::Read;
        let mut b = Vec::new();
        std::fs::File::open(path).ok()?.take(8192).read_to_end(&mut b).ok()?;
        Some(b)
    };
    match edit_how(false, online, text_type(&ext), head) {
        EditHow::Text => {
            let notepad = format!(r"{}\System32\notepad.exe", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()));
            let ok = shell_run(w!("open"), path, None, true, &dir) || shell_run(w!("open"), &notepad, Some(&quote_arg(path)), false, &dir);
            ok.then_some(EditHow::Text)
        }
        how => Some(how),
    }
}

// ShellExecuteEx that waits for the shell to hand over (the worker ends right after) and shows no error box of
// its own. `as_text`: `file` opened as a .txt is, whatever its own type.
pub(crate) unsafe fn shell_run(verb: PCWSTR, file: &str, params: Option<&str>, as_text: bool, dir: &str) -> bool {
    let (file, dir) = (HSTRING::from(file), HSTRING::from(dir));
    let params = params.map(HSTRING::from);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI | if as_text { SEE_MASK_CLASSNAME } else { 0 },
        lpVerb: verb,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: params.as_ref().map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
        lpDirectory: if dir.is_empty() { PCWSTR::null() } else { PCWSTR(dir.as_ptr()) },
        lpClass: if as_text { w!(".txt") } else { PCWSTR::null() },
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    ShellExecuteExW(&mut info).is_ok()
}

// The command `verb` runs for files of type `ext` (".bat"), as registered.
pub(crate) unsafe fn assoc_command(ext: &str, verb: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    let hr = AssocQueryStringW(ASSOCF_INIT_IGNOREUNKNOWN | ASSOCF_NOTRUNCATE, ASSOCSTR_COMMAND, &HSTRING::from(ext), verb, Some(PWSTR(buf.as_mut_ptr())), &mut n);
    hr.is_ok().then(|| String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]))
}

// An "edit" verb of its own, not one that is its "open" again (that would run a script).
unsafe fn has_edit_verb(ext: &str) -> bool {
    assoc_command(ext, w!("edit")).is_some_and(|e| !e.trim().is_empty() && assoc_command(ext, w!("open")).is_none_or(|o| !o.eq_ignore_ascii_case(&e)))
}

// What Windows perceives the type as: text, image …; the default (unspecified) when it doesn't say.
pub(crate) unsafe fn perceived(ext: &str) -> PERCEIVED {
    let (mut kind, mut flag) = (PERCEIVED::default(), 0u32);
    let ok = !ext.is_empty() && AssocGetPerceivedType(&HSTRING::from(ext), &mut kind, &mut flag, None).is_ok();
    if ok { kind } else { PERCEIVED::default() }
}

// Windows perceives the type as text (.txt, .log, .md, .csv … however the user's editor is set up).
unsafe fn text_type(ext: &str) -> bool {
    perceived(ext) == PERCEIVED_TYPE_TEXT
}

// WM_EDITED on the main window: how many went to an editor (not whether it is up yet: that isn't known), or why
// none did, with a beep.
pub(crate) unsafe fn edited_msg(lp: LPARAM) {
    if lp.0 == 0 {
        return;
    }
    let e = *Box::from_raw(lp.0 as *mut Edited);
    match (e.opened, e.failed) {
        (0, Some(name)) => fail(Fail::AddrCantOpen, &name),
        (0, None) if e.online > 0 && e.binary == 0 => fail(Fail::EditOnline, ""),
        (0, None) => warn(with_habit(fail_text(Fail::EditNone, "", KO.load(Ordering::Relaxed)))),
        // the rest were binary, online-only or taken by no editor
        (n, _) => {
            let note = edited_note(KO.load(Ordering::Relaxed), n, e.picked, e.total, e.picked.saturating_sub(n));
            // the editor usually comes to the front and hides the bar: keep the tip for a time it can be seen
            set_note(if app_in_front() { with_habit(note) } else { note })
        }
    }
}

// Ctrl+E's note with its Explorer habit tip after it, the first time (someone after Explorer's search box lands here).
unsafe fn with_habit(note: String) -> String {
    let ko = KO.load(Ordering::Relaxed);
    match app(|a| habit_due(a, HABIT_EDIT, ko)) {
        Some(tip) => format!("{note} · {tip}"),
        None => note,
    }
}

// ---------- Alt+Shift+Enter: the chosen files in an app picked from a menu ----------
// (Finder's and Explorer's Open with; Enter is the default app's, which Grids never changes)

pub(crate) const OPEN_WITH_MAX: usize = 15; // some apps open a window per file

/// The menu's rows (text, can be picked): the apps, 1 … 9 by digit, then 0, Windows' own dialog, which takes one file.
pub(crate) fn open_with_rows(apps: &[String], files: usize, ko: bool) -> Vec<(String, bool)> {
    let mut rows: Vec<_> = apps.iter().enumerate().map(|(n, a)| (col_label(n, a), true)).collect();
    rows.push((format!("&0  {}", if ko { "다른 앱 고르기…" } else { "Choose another app…" }), files == 1));
    rows
}

pub(crate) fn open_with_note(ko: bool, app: &str, n: usize) -> String {
    match (ko, n) {
        (true, _) => format!("{app}(으)로 {n}개 열기"),
        (false, 1) => format!("Opening 1 file with {app}"),
        (false, _) => format!("Opening {n} files with {app}"),
    }
}

// An app Windows recommends for a file type. `name` (its exe's path, or an id) and `ui` find it again on the worker.
struct AssocApp {
    handler: IAssocHandler,
    name: String,
    ui: String,
}

// Those apps, in Windows' order; none for a file without an extension.
unsafe fn assoc_apps(path: &str) -> Vec<AssocApp> {
    let Some(ext) = Path::new(path).extension() else { return Vec::new() };
    let Ok(all) = SHAssocEnumHandlers(&HSTRING::from(format!(".{}", ext.to_string_lossy())), ASSOC_FILTER_RECOMMENDED) else { return Vec::new() };
    let mut apps = Vec::new();
    loop {
        let mut one = [None];
        if all.Next(&mut one, None).is_err() {
            break;
        }
        let [Some(handler)] = one else { break };
        if let (Ok(name), Ok(ui)) = (handler.GetName().map(|p| pwstr(p)), handler.GetUIName().map(|p| pwstr(p))) {
            if !ui.is_empty() {
                apps.push(AssocApp { handler, name, ui });
            }
        }
    }
    apps
}

// Its icon as a system image list index; -1 when it has none. A Store app's "@{…}" is no file: a wrong stock icon
// would come back for it.
unsafe fn assoc_icon(h: &IAssocHandler) -> i32 {
    let (mut p, mut at) = (PWSTR::null(), 0);
    if h.GetIconLocation(&mut p, &mut at).is_err() || p.is_null() {
        return -1;
    }
    let file = pwstr(p);
    if file.is_empty() || file.starts_with('@') {
        return -1;
    }
    Shell_GetCachedImageIndexW(&HSTRING::from(file), at, 0).max(-1)
}

// The apps for pane i's focused file as a menu under its address bar; the pick opens every chosen file.
pub(crate) unsafe fn open_with_menu(i: usize) {
    let Some(h) = app(|a| a.panes[i].as_ref().map(|p| p.hwnd)) else { return };
    let (paths, total) = edit_targets(i, OPEN_WITH_MAX);
    if total.is_none_or(|t| t > OPEN_WITH_MAX) {
        return fail(Fail::OpenWithTooMany, "");
    }
    let Some(first) = paths.first() else { return fail(Fail::OpenWithNone, "") };
    let focus = view_of::<IFolderView2>(i).and_then(|fv| {
        let k = fv.GetFocusedItem().ok().filter(|&k| k >= 0)?;
        fv.GetItem::<IShellItem>(k).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok().map(|p| pwstr(p))
    });
    // the focused item may be a folder among the chosen files
    let lead = focus.filter(|f| paths.contains(f)).unwrap_or_else(|| first.clone());
    let mut apps = assoc_apps(&lead);
    if apps.is_empty() && paths.len() > 1 {
        return fail(Fail::OpenWithNoApp, "");
    }
    let names: Vec<String> = apps.iter().map(|a| a.ui.clone()).collect();
    let mut icons = MenuIcons::new(app(|a| a.dpi)); // dropped after DestroyMenu
    let Ok(menu) = CreatePopupMenu() else { return };
    for (n, (label, on)) in open_with_rows(&names, paths.len(), KO.load(Ordering::Relaxed)).iter().enumerate() {
        if n > 0 && n == apps.len() {
            _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        _ = AppendMenuW(menu, if *on { MF_STRING } else { MF_STRING | MF_GRAYED }, n + 1, &HSTRING::from(label.as_str()));
        if let Some(a) = apps.get(n) {
            icons.put(menu, n + 1, assoc_icon(&a.handler));
        }
    }
    let mut rc = RECT::default();
    if let Some(e) = pane_ctl(i, ID_EDIT) {
        _ = GetWindowRect(e, &mut rc);
    }
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, rc.left, rc.bottom, None, h, None).0 as usize;
    _ = DestroyMenu(menu);
    focus_view(i);
    if pick == 0 {
        return;
    }
    // the app's two names, or none for Windows' dialog
    let to = (pick <= apps.len()).then(|| apps.swap_remove(pick - 1)).map(|a| (a.name, a.ui));
    open_with(paths, lead, to);
}

// On a worker, so an app slow to start (or the dialog) never holds the window up. A handler stays in the thread that
// made it: the worker finds the app again by its names.
unsafe fn open_with(paths: Vec<String>, lead: String, to: Option<(String, String)>) {
    let main = app(|a| a.main.0 as usize);
    let dialog = to.is_none();
    let job = std::thread::Builder::new().spawn(move || {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let ko = KO.load(Ordering::Relaxed);
        let went = match &to {
            Some((name, ui)) => invoke_app(&paths, &lead, name, ui).map(|_| Some(open_with_note(ko, ui, paths.len()))),
            None => choose_app(HWND(main as _), &lead).map(|_| None),
        };
        let said = match went {
            Ok(note) => note.map(|n| (n, false)),
            Err(e) if is_cancel(e.code()) => None,
            Err(_) => Some((fail_text(Fail::AddrCantOpen, base_of(&lead), ko), true)),
        };
        if let Some(said) = said {
            // the box comes back if the message can't be posted (the window is gone)
            let ptr = Box::into_raw(Box::new(said));
            if PostMessageW(Some(HWND(main as _)), WM_OPENED_WITH, WPARAM(0), LPARAM(ptr as isize)).is_err() {
                drop(Box::from_raw(ptr));
            }
        }
        if !dialog {
            settle_calls();
        }
        if com {
            CoUninitialize();
        }
    });
    match job {
        Ok(_) if dialog => {} // not waited for when Grids closes: the dialog may stay open
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// The shell may finish starting the app on a thread of its own, which asks this one for the files: COM calls keep
// being answered a little longer.
// shortcut: a fixed 2 s, as Invoke has no "done" to wait on; longer if a slow app ever starts without its files
unsafe fn settle_calls() {
    let Ok(ev) = CreateEventW(None, true, false, None) else { return };
    _ = CoWaitForMultipleHandles((COWAIT_DISPATCH_CALLS | COWAIT_DISPATCH_WINDOW_MESSAGES).0 as u32, 2000, &[ev]);
    _ = CloseHandle(ev);
}

// Worker thread: the files, as one bundle, to the app of those names among `lead`'s. One gone meanwhile: none is opened.
unsafe fn invoke_app(paths: &[String], lead: &str, name: &str, ui: &str) -> Result<()> {
    let to = assoc_apps(lead).into_iter().find(|a| a.name == name && a.ui == ui).ok_or_else(|| Error::from(E_FAIL))?;
    let mut ids: Vec<*const ITEMIDLIST> = Vec::new();
    let mut run = || -> Result<()> {
        for p in paths {
            let mut pidl = std::ptr::null_mut();
            SHParseDisplayName(&HSTRING::from(p.as_str()), None, &mut pidl, 0, None)?;
            ids.push(pidl);
        }
        let data: IDataObject = SHCreateShellItemArrayFromIDLists(&ids)?.BindToHandler(None, &BHID_DataObject)?;
        to.handler.Invoke(&data)
    };
    let done = run();
    for id in ids {
        CoTaskMemFree(Some(id as _));
    }
    done
}

// Worker thread: Windows' "How do you want to open this file?". OAIF_EXEC alone: no "always use this app" box, so the
// default app can't change here.
unsafe fn choose_app(main: HWND, path: &str) -> Result<()> {
    let file = HSTRING::from(path);
    SHOpenWithDialog(Some(main), &OPENASINFO { pcszFile: PCWSTR(file.as_ptr()), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_EXEC })
}

// WM_OPENED_WITH on the main window: the app was given the files (not whether it is up yet), or couldn't be.
pub(crate) unsafe fn opened_with_msg(lp: LPARAM) {
    if lp.0 == 0 {
        return;
    }
    let (note, failed) = *Box::from_raw(lp.0 as *mut (String, bool));
    if failed { warn(note) } else { set_note(note) }
}

// Select the new file, then open the list's own label edit, as F2 does; true once the box is open.
// Polled: the view lists the file only a moment later. (SVSI_EDIT and the "rename" verb select but open no box here.)
unsafe fn select_rename(i: usize, full: &str) -> bool {
    let (Some(sv), Some(fv)) = (view_of::<IShellView>(i), view_of::<IFolderView2>(i)) else { return true };
    let list = view_list(&fv);
    let editing = || !list.0.is_null() && SendMessageW(list, LVM_GETEDITCONTROL, None, None).0 != 0;
    if editing() {
        return true;
    }
    let sel = fv.GetSelection(false).ok().filter(|a| a.GetCount().is_ok_and(|n| n == 1));
    let got = sel.and_then(|a| a.GetItemAt(0).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok().map(|p| pwstr(p)));
    if !got.is_some_and(|p| p.eq_ignore_ascii_case(full)) {
        let mut pidl = std::ptr::null_mut();
        if SHParseDisplayName(&HSTRING::from(full), None, &mut pidl, 0, None).is_err() {
            return true; // gone again
        }
        // a DirectUI list has no label edit to send to: there the view's own SVSI_EDIT is all there is
        let edit = if list.0.is_null() { SVSI_EDIT.0 } else { 0 };
        let flags = edit | SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0 | SVSI_ENSUREVISIBLE.0 | SVSI_FOCUSED.0;
        _ = sv.SelectItem(ILFindLastID(pidl), flags as u32);
        CoTaskMemFree(Some(pidl as _));
        return false;
    }
    if list.0.is_null() {
        return true;
    }
    let k = SendMessageW(list, LVM_GETNEXTITEM, Some(WPARAM(usize::MAX)), Some(LPARAM(LVNI_FOCUSED))).0;
    if k >= 0 {
        _ = SetFocus(Some(list)); // LVM_EDITLABEL wants the focus in the list
        SendMessageW(list, LVM_EDITLABELW, Some(WPARAM(k as usize)), None);
    }
    editing()
}

// ---------- which program is using this? (Restart Manager) ----------

pub(crate) struct Holder {
    pub(crate) proc: RM_UNIQUE_PROCESS,
    pub(crate) name: String,
    pub(crate) kind: RM_APP_TYPE,
}

// Programs holding any of the files open; None when Restart Manager can't tell.
pub(crate) unsafe fn holders(paths: &[String]) -> Option<Vec<Holder>> {
    let (mut sess, mut key) = (0u32, [0u16; CCH_RM_SESSION_KEY as usize + 1]);
    if RmStartSession(&mut sess, None, PWSTR(key.as_mut_ptr())) != ERROR_SUCCESS {
        return None;
    }
    let wide: Vec<HSTRING> = paths.iter().map(|p| HSTRING::from(p.as_str())).collect();
    let names: Vec<PCWSTR> = wide.iter().map(|h| PCWSTR(h.as_ptr())).collect();
    let mut out = None;
    if RmRegisterResources(sess, Some(&names), None, None) == ERROR_SUCCESS {
        let mut info = vec![RM_PROCESS_INFO::default(); 8];
        for _ in 0..4 {
            let (mut need, mut n, mut why) = (0u32, info.len() as u32, 0u32);
            match RmGetList(sess, &mut need, &mut n, Some(info.as_mut_ptr()), &mut why) {
                e if e == ERROR_MORE_DATA => info.resize(need as usize + 4, RM_PROCESS_INFO::default()),
                e if e == ERROR_SUCCESS => {
                    let list = info[..n as usize].iter().map(|p| {
                        let app = String::from_utf16_lossy(&p.strAppName[..p.strAppName.iter().position(|&c| c == 0).unwrap_or(0)]);
                        let exe = exe_name(p.Process.dwProcessId);
                        Holder { proc: p.Process, name: holder_line(&app, &exe, p.Process.dwProcessId), kind: p.ApplicationType }
                    });
                    out = Some(list.collect());
                    break;
                }
                _ => break,
            }
        }
    }
    _ = RmEndSession(sess);
    out
}

pub(crate) unsafe fn exe_name(pid: u32) -> String {
    exe_path(pid).rsplit('\\').next().unwrap_or_default().to_string()
}

// A process's program file, the full path; empty when it can't be read (an elevated or protected process).
pub(crate) unsafe fn exe_path(pid: u32) -> String {
    let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
    let (mut buf, mut n) = ([0u16; 1024], 1024u32);
    let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
    _ = CloseHandle(p);
    if ok { String::from_utf16_lossy(&buf[..n as usize]) } else { String::new() }
}

// "Notepad  (notepad.exe, PID 1234)"
pub(crate) fn holder_line(app: &str, exe: &str, pid: u32) -> String {
    let app = if app.trim().is_empty() { exe } else { app.trim() };
    match exe {
        "" => format!("{app}  (PID {pid})"),
        e => format!("{app}  ({e}, PID {pid})"),
    }
}

// Never Grids itself, Explorer (the desktop and taskbar) or a critical system process.
pub(crate) fn may_close(kind: RM_APP_TYPE, pid: u32, me: u32) -> bool {
    pid != me && kind != RmExplorer && kind != RmCritical
}

// Visible top-level windows of a process, its main one first.
unsafe fn windows_of(pid: u32) -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let (pid, out) = &mut *(lp.0 as *mut (u32, Vec<HWND>));
        let mut p = 0;
        GetWindowThreadProcessId(h, Some(&mut p));
        if p == *pid && IsWindowVisible(h).as_bool() && GetWindow(h, GW_OWNER).is_err() {
            out.push(h);
        }
        true.into()
    }
    let mut st = (pid, Vec::new());
    _ = EnumWindows(Some(each), LPARAM(&mut st as *mut _ as isize));
    st.1
}

// TaskDialogIndirect only exists in common controls v6 (our manifest): looked up at run time so a
// binary without the manifest (the unit tests) still loads.
pub(crate) unsafe fn task_dialog(cfg: &TASKDIALOGCONFIG) -> Option<(i32, i32)> {
    type Tdi = unsafe extern "system" fn(*const TASKDIALOGCONFIG, *mut i32, *mut i32, *mut BOOL) -> HRESULT;
    let f = GetProcAddress(LoadLibraryW(w!("comctl32.dll")).ok()?, s!("TaskDialogIndirect"))?;
    let (mut btn, mut radio) = (0, 0);
    let f: Tdi = std::mem::transmute(f);
    f(cfg, &mut btn, &mut radio, std::ptr::null_mut()).is_ok().then_some((btn, radio))
}

// The other button of a question: N stays its key, as in the Yes / No box these questions used to be.
pub(crate) const NO_CANCEL: (&str, &str) = ("&No, cancel", "취소(&N)");

// A question's big line and the rest, cut at the first blank line; without one all of it is the question.
pub(crate) fn ask_split(text: &str) -> (&str, &str) {
    text.split_once("\n\n").unwrap_or((text, ""))
}

// A question whose buttons say what they do, in the UI language (MessageBox's Yes / No follow Windows').
// True only for `yes`: `no`, Esc and × are false. Without an owner (a worker thread, which must not block the
// main window) the box comes to the front and stays on top. Where TaskDialog fails, the plain Yes / No box asks.
pub(crate) unsafe fn ask_do(owner: Option<HWND>, title: &str, text: &str, yes: &str, no: &str, warn: bool, default_yes: bool) -> bool {
    unsafe extern "system" fn created(h: HWND, msg: TASKDIALOG_NOTIFICATIONS, _: WPARAM, _: LPARAM, alone: isize) -> HRESULT {
        if msg == TDN_CREATED && alone != 0 {
            _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            _ = SetForegroundWindow(h);
        }
        S_OK
    }
    let (head, body) = ask_split(text);
    let [title, head, body, yes_h, no_h] = [title, head, body, yes, no].map(HSTRING::from);
    let buttons = [
        TASKDIALOG_BUTTON { nButtonID: IDOK.0, pszButtonText: PCWSTR(yes_h.as_ptr()) },
        TASKDIALOG_BUTTON { nButtonID: IDCANCEL.0, pszButtonText: PCWSTR(no_h.as_ptr()) },
    ];
    let place = if owner.is_some() { TDF_POSITION_RELATIVE_TO_WINDOW } else { Default::default() };
    let mut cfg = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: owner.unwrap_or_default(),
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT | place,
        pszWindowTitle: PCWSTR(title.as_ptr()),
        pszMainInstruction: PCWSTR(head.as_ptr()),
        pszContent: PCWSTR(body.as_ptr()),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        nDefaultButton: if default_yes { IDOK.0 } else { IDCANCEL.0 },
        pfCallback: Some(created),
        lpCallbackData: owner.is_none() as isize,
        ..Default::default()
    };
    if warn {
        cfg.Anonymous1.pszMainIcon = TD_WARNING_ICON;
    }
    if let Some((pressed, _)) = task_dialog(&cfg) {
        return pressed == IDOK.0;
    }
    let mut flags = MB_YESNO | if warn { MB_ICONWARNING } else { MB_ICONQUESTION };
    if !default_yes {
        flags |= MB_DEFBUTTON2;
    }
    if owner.is_none() {
        flags |= MB_SETFOREGROUND | MB_TOPMOST;
    }
    // what Yes and No stand for: not every text ends in a question
    let plain = |s: &str| s.split("(&").next().unwrap_or(s).replace('&', "");
    let keys = tr("Yes: {yes}    No: {no}", "예: {yes}    아니요: {no}").replace("{yes}", &plain(yes)).replace("{no}", &plain(no));
    MessageBoxW(owner, &HSTRING::from(format!("{text}\n\n{keys}")), &title, flags) == IDYES
}

// "Which program is using this?" for files; also for later callers (say, after a sharing violation).
// Retry checks again, Switch brings the program forward, Close asks it politely to quit (never forced).
// Returns true when, at the end, no program holds the files any more.
pub(crate) unsafe fn who_uses(owner: HWND, paths: &[String]) -> bool {
    let title = HSTRING::from("Grids");
    let what = match paths {
        [one] => one.rsplit('\\').next().unwrap_or(one).to_string(),
        _ => tr("{n} items", "{n}개 항목").replace("{n}", &paths.len().to_string()),
    };
    let mut cfg = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: owner,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW,
        pszWindowTitle: PCWSTR(title.as_ptr()),
        ..Default::default()
    };
    let head = HSTRING::from(what);
    loop {
        let Some(list) = holders(paths) else {
            MessageBoxW(Some(owner), &HSTRING::from(tr("Windows could not tell which programs use these files.", "어떤 프로그램이 쓰는지 Windows가 알려 주지 않았습니다.")), &title, MB_ICONWARNING);
            return false;
        };
        if list.is_empty() {
            let free = HSTRING::from(tr("No program is using it.", "사용 중인 프로그램이 없습니다."));
            cfg.pszMainInstruction = PCWSTR(head.as_ptr());
            cfg.pszContent = PCWSTR(free.as_ptr());
            cfg.Anonymous1.pszMainIcon = TD_INFORMATION_ICON;
            cfg.dwCommonButtons = TDCBF_CLOSE_BUTTON;
            (cfg.cButtons, cfg.cRadioButtons) = (0, 0);
            if task_dialog(&cfg).is_none() {
                MessageBoxW(Some(owner), &HSTRING::from(format!("{head}\n\n{free}")), &title, MB_ICONINFORMATION);
            }
            return true;
        }
        let several = list.len() > 1;
        let body = match several {
            true => tr("In use by these programs (pick one for Switch / Close):", "사용 중인 프로그램 (전환·닫기할 것을 고르세요):").to_string(),
            false => format!("{}\n{}", tr("In use by:", "사용 중인 프로그램:"), list[0].name),
        };
        let body = HSTRING::from(body);
        let labels = [
            (BTN_RETRY, tr("Retry", "다시 확인")),
            (BTN_SWITCH, tr("Switch to program", "프로그램으로 전환")),
            (BTN_CLOSE, tr("Close program", "프로그램 닫기")),
        ]
        .map(|(id, t)| (id, HSTRING::from(t)));
        let buttons = labels.each_ref().map(|(id, t)| TASKDIALOG_BUTTON { nButtonID: *id, pszButtonText: PCWSTR(t.as_ptr()) });
        // with several programs, a radio button picks the one Switch / Close act on
        let names: Vec<HSTRING> = list.iter().map(|h| HSTRING::from(h.name.as_str())).collect();
        let radios: Vec<TASKDIALOG_BUTTON> = names.iter().enumerate().map(|(k, t)| TASKDIALOG_BUTTON { nButtonID: RADIO + k as i32, pszButtonText: PCWSTR(t.as_ptr()) }).collect();
        cfg.pszMainInstruction = PCWSTR(head.as_ptr());
        cfg.pszContent = PCWSTR(body.as_ptr());
        cfg.Anonymous1.pszMainIcon = TD_WARNING_ICON;
        cfg.dwCommonButtons = TDCBF_CANCEL_BUTTON;
        (cfg.cButtons, cfg.pButtons, cfg.nDefaultButton) = (3, buttons.as_ptr(), BTN_RETRY);
        (cfg.cRadioButtons, cfg.pRadioButtons) = (if several { radios.len() as u32 } else { 0 }, radios.as_ptr());
        let Some((btn, radio)) = task_dialog(&cfg) else {
            let all = list.iter().map(|h| h.name.as_str()).collect::<Vec<_>>().join("\n");
            MessageBoxW(Some(owner), &HSTRING::from(format!("{head}\n\n{body}\n{all}")), &title, MB_ICONWARNING);
            return false;
        };
        let h = &list[((radio - RADIO).max(0) as usize).min(list.len() - 1)];
        let pid = h.proc.dwProcessId;
        match btn {
            BTN_RETRY => {}
            BTN_SWITCH => {
                let Some(&w) = windows_of(pid).first() else {
                    _ = MessageBeep(MB_ICONWARNING); // no window to show (a service, a hidden helper)
                    continue;
                };
                if IsIconic(w).as_bool() {
                    _ = ShowWindow(w, SW_RESTORE);
                }
                _ = SetForegroundWindow(w);
                return false;
            }
            BTN_CLOSE => {
                if !may_close(h.kind, pid, GetCurrentProcessId()) {
                    MessageBoxW(Some(owner), &HSTRING::from(tr("Grids does not close Windows Explorer, system processes or itself.", "Grids는 Windows 탐색기, 시스템 프로세스, 자기 자신은 닫지 않습니다.")), &title, MB_ICONWARNING);
                    continue;
                }
                let ask = format!("{}\n\n{}", tr("Ask this program to close? Unsaved work there may prompt you.", "이 프로그램에 닫기를 요청할까요? 저장하지 않은 작업이 있으면 그 프로그램이 물어봅니다."), h.name);
                if !ask_do(Some(owner), "Grids", &ask, tr("&Yes, ask it to close", "닫기 요청(&Y)"), tr2(NO_CANCEL), false, false) {
                    continue;
                }
                close_politely(h);
                std::thread::sleep(Duration::from_millis(700)); // give it a moment, then the list is checked again
            }
            _ => return false,
        }
    }
}

// WM_CLOSE to its windows, as clicking × would; without windows, Restart Manager's shutdown request without the force flag.
unsafe fn close_politely(h: &Holder) {
    let wins = windows_of(h.proc.dwProcessId);
    for w in &wins {
        _ = PostMessageW(Some(*w), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    if wins.is_empty() {
        let (mut sess, mut key) = (0u32, [0u16; CCH_RM_SESSION_KEY as usize + 1]);
        if RmStartSession(&mut sess, None, PWSTR(key.as_mut_ptr())) == ERROR_SUCCESS {
            if RmRegisterResources(sess, None, Some(&[h.proc]), None) == ERROR_SUCCESS {
                _ = RmShutdown(sess, 0, None); // 0: polite; RmForceShutdown is never used
            }
            _ = RmEndSession(sess);
        }
    }
}

// ---------- Compare with WinMerge ----------

// Where WinMerge may be, in order: its registry value (per user, per machine, 32-bit machine), then the usual folders.
pub(crate) fn winmerge_candidates(reg: &[Option<String>], roots: &[String]) -> Vec<String> {
    let clean = |s: &str| s.trim().trim_matches('"').trim().to_string();
    let from_reg = reg.iter().flatten().map(|s| clean(s));
    let from_dirs = roots.iter().map(|r| r.trim_end_matches('\\')).filter(|r| !r.is_empty()).map(|r| format!(r"{r}\WinMerge\WinMergeU.exe"));
    let mut out: Vec<String> = Vec::new();
    for c in from_reg.chain(from_dirs).filter(|c| !c.is_empty()) {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&c)) {
            out.push(c);
        }
    }
    out
}

// /e: Esc closes it, /u: the paths stay out of WinMerge's recent list, /r: whole folder trees.
pub(crate) fn winmerge_args(left: &str, right: &str, folders: bool) -> String {
    format!("/e /u{} {} {}", if folders { " /r" } else { "" }, quote_arg(left), quote_arg(right))
}

unsafe fn reg_sz(root: HKEY, key: PCWSTR) -> Option<String> {
    let (mut buf, mut n) = ([0u16; 1024], 2048u32);
    RegGetValueW(root, key, w!("Executable"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut n)).ok().ok()?;
    let s = String::from_utf16_lossy(&buf[..(n as usize / 2).min(1024)]);
    Some(s.trim_end_matches('\0').to_string())
}

// Looked up each time the ⇄ menu opens (cheap), never at startup.
pub(crate) unsafe fn winmerge_exe() -> Option<String> {
    let key = w!(r"Software\Thingamahoochie\WinMerge");
    let reg = [reg_sz(HKEY_CURRENT_USER, key), reg_sz(HKEY_LOCAL_MACHINE, key), reg_sz(HKEY_LOCAL_MACHINE, w!(r"Software\WOW6432Node\Thingamahoochie\WinMerge"))];
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let roots = [env("ProgramFiles"), env("ProgramFiles(x86)"), format!(r"{}\Programs", env("LOCALAPPDATA"))];
    winmerge_candidates(&reg, &roots).into_iter().find(|p| Path::new(p).is_file())
}

unsafe fn run_winmerge(exe: &str, left: &str, right: &str) {
    let folders = Path::new(left).is_dir() && Path::new(right).is_dir();
    let r = ShellExecuteW(None, w!("open"), &HSTRING::from(exe), &HSTRING::from(winmerge_args(left, right, folders)), PCWSTR::null(), SW_SHOWNORMAL);
    if r.0 as isize <= 32 {
        _ = MessageBeep(MB_ICONWARNING);
    }
}

// ---------- "Open in Grids" in Explorer's right-click menu ----------
// Per user only (HKCU\Software\Classes): no admin rights. The registry is the only record, nothing in grids.ini.

pub(crate) const CTX_BASE: &str = r"Software\Classes";
// fixed names: only these three verbs are ever written or deleted
pub(crate) const CTX_KEYS: [&str; 3] = [r"Directory\shell\Grids", r"Directory\Background\shell\Grids", r"Drive\shell\Grids"];
// value on Grids' own keys: a "Grids" verb without it belongs to something else and is left alone
pub(crate) const CTX_MARK: &str = "GridsMenu";

/// The menu's command: folder mode (never a session), and `\.` after %V so a drive root "D:\"
/// does not end in `\"` and eat its closing quote. menu_args takes the `\.` off again.
pub(crate) fn ctx_command(exe: &str) -> String {
    format!(r#""{exe}" {FOLDER_FLAG} "%V\.""#)
}

/// True = the registered command runs this exe (paths compared without case).
pub(crate) fn ctx_owned(cmd: &str, exe: &str) -> bool {
    cmd.trim().to_lowercase() == ctx_command(exe).to_lowercase()
}

/// Arguments of a folder-mode launch lose the `\.` the menu command adds: "C:\x\." → "C:\x", "D:\\." → "D:\".
pub(crate) fn menu_args(mut args: Vec<String>) -> Vec<String> {
    if args.first().is_some_and(|a| a == FOLDER_FLAG) {
        for a in args.iter_mut().skip(1) {
            if let Some(p) = a.strip_suffix(r"\.") {
                *a = if p.len() == 2 && p.ends_with(':') { format!(r"{p}\") } else { p.to_string() };
            }
        }
    }
    args
}

pub(crate) unsafe fn reg_text(key: &str, name: Option<&str>) -> Option<String> {
    let (mut buf, mut n) = ([0u16; 1024], 2048u32);
    let name = name.map(HSTRING::from);
    let v = name.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), v, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut n)).ok().ok()?;
    Some(String::from_utf16_lossy(&buf[..(n as usize / 2).min(1024)]).trim_end_matches('\0').to_string())
}

unsafe fn reg_put(key: &str, name: Option<&str>, text: &str) -> bool {
    let data: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let name = name.map(HSTRING::from);
    let v = name.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), v, REG_SZ.0, Some(data.as_ptr() as _), (data.len() * 2) as u32).is_ok()
}

unsafe fn reg_has(key: &str) -> bool {
    let mut k = HKEY::default();
    let found = RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), None, KEY_READ, &mut k).is_ok();
    if found {
        _ = RegCloseKey(k);
    }
    found
}

// absent, or carrying Grids' mark
unsafe fn ctx_free(key: &str) -> bool {
    !reg_has(key) || reg_text(key, Some(CTX_MARK)).is_some()
}

// on = all three carry Grids' mark and run this exe (same test ctx_remove uses, so "on" can always be removed)
unsafe fn ctx_on_at(base: &str, exe: &str) -> bool {
    CTX_KEYS.iter().all(|k| {
        let key = format!(r"{base}\{k}");
        reg_text(&key, Some(CTX_MARK)).is_some() && reg_text(&format!(r"{key}\command"), None).is_some_and(|c| ctx_owned(&c, exe))
    })
}

unsafe fn ctx_write(base: &str, exe: &str, label: &str) -> bool {
    CTX_KEYS.iter().all(|k| {
        let key = format!(r"{base}\{k}");
        // the mark first, so a half-written key is still Grids' to clean up
        reg_put(&key, Some(CTX_MARK), "1")
            && reg_put(&key, None, label)
            && reg_put(&key, Some("Icon"), &format!(r#""{exe}",0"#))
            && reg_put(&format!(r"{key}\command"), None, &ctx_command(exe))
    })
}

// deletes Grids' own keys (a foreign "Grids" verb stays); true = none of Grids' is left
unsafe fn ctx_remove(base: &str) -> bool {
    CTX_KEYS.iter().fold(true, |ok, k| {
        let key = format!(r"{base}\{k}");
        let gone = !reg_has(&key) || reg_text(&key, Some(CTX_MARK)).is_none() || RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key.as_str())).is_ok();
        ok && gone
    })
}

// All three or none: a failed half is undone (on: removed again; off: written back for this exe).
unsafe fn set_ctx_at(base: &str, exe: &str, label: &str, on: bool) -> bool {
    if on {
        if !CTX_KEYS.iter().all(|k| ctx_free(&format!(r"{base}\{k}"))) {
            return false; // another program's "Grids" verb: nothing touched
        }
        if ctx_write(base, exe, label) {
            return true;
        }
        ctx_remove(base);
        false
    } else {
        if ctx_remove(base) {
            return true;
        }
        ctx_write(base, exe, label);
        false
    }
}

/// Checked in the View menu only when the menu runs this exe: after moving Grids, one click registers the new path.
pub(crate) unsafe fn ctx_menu_on() -> bool {
    this_exe().is_some_and(|e| ctx_on_at(CTX_BASE, &e))
}

/// Adds or removes the three verbs (in the UI language) and tells Explorer. False = failed, nothing half-done.
pub(crate) unsafe fn set_ctx_menu(on: bool) -> bool {
    let Some(exe) = this_exe() else { return false };
    // the default verb must never point at a verb that is gone: off goes first, and if it can't, the verbs stay
    if !on && default_on_at(CTX_BASE) && !set_default_at(CTX_BASE, &exe, ctx_label(), false) {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None); // one key may have gone back already
        return false;
    }
    let ok = set_ctx_at(CTX_BASE, &exe, ctx_label(), on);
    // a failed rewrite (language switch) removed the verbs: folders go back to Explorer rather than to nothing
    if !ok && on && default_on_at(CTX_BASE) && !CTX_KEYS.iter().all(|k| reg_has(&format!(r"{CTX_BASE}\{k}"))) {
        set_default_at(CTX_BASE, &exe, ctx_label(), false);
    }
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    ok
}

// View menu click: flips what is really registered, with a note either way.
pub(crate) unsafe fn toggle_ctx_menu() {
    let on = !ctx_menu_on();
    let was_default = default_on_at(CTX_BASE); // off also turns "open folders in Grids" off: say so
    let ok = set_ctx_menu(on);
    if !ok {
        _ = MessageBeep(MB_ICONWARNING);
    }
    let text = match (ok, on) {
        (true, true) => tr(
            "\"Open in Grids\" added to Explorer's right-click menu (Windows 11: under Show more options)",
            "탐색기 오른쪽 클릭 메뉴에 \"Grids에서 열기\"를 넣음 (Windows 11: '더 많은 옵션 표시' 안)",
        ),
        (true, false) if was_default => tr(
            "\"Open in Grids\" removed from Explorer's right-click menu · folders open in Explorer again",
            "탐색기 오른쪽 클릭 메뉴에서 \"Grids에서 열기\"를 뺌 · 폴더도 다시 탐색기로 열림",
        ),
        (true, false) => tr("\"Open in Grids\" removed from Explorer's right-click menu", "탐색기 오른쪽 클릭 메뉴에서 \"Grids에서 열기\"를 뺌"),
        (false, true) => tr("Could not add \"Open in Grids\" to Explorer's menu", "탐색기 메뉴에 \"Grids에서 열기\"를 등록하지 못함"),
        (false, false) => tr("Could not remove \"Open in Grids\" from Explorer's menu", "탐색기 메뉴에서 \"Grids에서 열기\"를 빼지 못함"),
    };
    app(|a| a.note = Some((text.into(), Instant::now() + Duration::from_secs(3))));
    update_status();
}

fn ctx_label() -> &'static str {
    tr("Open in Grids", "Grids에서 열기")
}

// ---------- folders open in Grids instead of Explorer ----------
// (Directory Opus' Explorer Replacement, XYplorer's / Total Commander's "default file manager")
// The (Default) value of HKCU's Directory\shell and Drive\shell names the verb a double-click runs: "Grids" is
// the "Open in Grids" verb above. What was there before is kept beside it in DEF_PREV and put back on off.

pub(crate) const DEF_KEYS: [&str; 2] = [r"Directory\shell", r"Drive\shell"];
const DEF_VERB: &str = "Grids";
pub(crate) const DEF_PREV: &str = "GridsPrevDefault";

/// A (Default) Grids may take: none, empty, Windows' own "none", or Grids already. Anything else is another
/// file manager's and is left alone.
pub(crate) fn default_free(cur: Option<&str>) -> bool {
    cur.map_or(true, |v| v.is_empty() || v.eq_ignore_ascii_case("none") || v.eq_ignore_ascii_case(DEF_VERB))
}

/// The program a verb's command runs: `"C:\x\grids.exe" --folder "%V\."` → `C:\x\grids.exe`.
pub(crate) fn command_exe(cmd: &str) -> Option<&str> {
    cmd.trim().strip_prefix('"')?.split('"').next().filter(|s| !s.is_empty())
}

// deletes one value (None: the key's (Default)); true = it is not there now
unsafe fn reg_unset(key: &str, name: Option<&str>) -> bool {
    let name = name.map(HSTRING::from);
    let v = name.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), v);
    r.is_ok() || r == ERROR_FILE_NOT_FOUND || !reg_has(key)
}

// on = either key's (Default) is Grids: Grids' own panes then open folders themselves, and off clears what is left
unsafe fn default_on_at(base: &str) -> bool {
    DEF_KEYS.iter().any(|k| reg_text(&format!(r"{base}\{k}"), None).is_some_and(|v| v.eq_ignore_ascii_case(DEF_VERB)))
}

// one key to Grids, the value it had kept first (a second "on" keeps the first one's record)
unsafe fn def_take(key: &str) -> bool {
    let cur = reg_text(key, None);
    let mine = cur.as_deref().is_some_and(|v| v.eq_ignore_ascii_case(DEF_VERB));
    (if mine { reg_text(key, Some(DEF_PREV)).is_some() || reg_put(key, Some(DEF_PREV), "") } else { reg_put(key, Some(DEF_PREV), cur.as_deref().unwrap_or("")) })
        && reg_put(key, None, DEF_VERB)
}

// one key back: only while it still says Grids (another program's later choice stays); nothing kept → no value
unsafe fn def_give_back(key: &str) -> bool {
    if reg_text(key, None).is_some_and(|v| v.eq_ignore_ascii_case(DEF_VERB)) {
        let back = match reg_text(key, Some(DEF_PREV)).filter(|p| !p.is_empty()) {
            Some(p) => reg_put(key, None, &p),
            None => reg_unset(key, None),
        };
        if !back {
            return false;
        }
    }
    reg_unset(key, Some(DEF_PREV))
}

// all keys or none: a half that failed is given back
unsafe fn def_take_all(keys: &[String]) -> bool {
    if keys.iter().all(|k| def_take(k)) {
        return true;
    }
    for k in keys {
        def_give_back(k);
    }
    false
}

// On: "Open in Grids" for this exe first (the verb the default names), then both (Default)s, all or nothing;
// another program's default: nothing touched. Off: both back. True = done as asked.
unsafe fn set_default_at(base: &str, exe: &str, label: &str, on: bool) -> bool {
    let keys = DEF_KEYS.map(|k| format!(r"{base}\{k}"));
    if !on {
        return keys.iter().fold(true, |ok, k| def_give_back(k) && ok);
    }
    if !keys.iter().all(|k| default_free(reg_text(k, None).as_deref())) {
        return false;
    }
    let had_menu = CTX_KEYS.iter().all(|k| reg_text(&format!(r"{base}\{k}"), Some(CTX_MARK)).is_some());
    if !set_ctx_at(base, exe, label, true) {
        return false;
    }
    if def_take_all(&keys) {
        return true;
    }
    if !had_menu {
        set_ctx_at(base, exe, label, false);
    }
    false
}

// The default names Grids, but a Grids verb is gone or runs an exe that is not there (Grids moved or deleted).
// A Grids verb that still works, even another copy's, is left alone; so is a "Grids" verb that isn't Grids'.
unsafe fn default_stale_at(base: &str, exists: impl Fn(&str) -> bool) -> bool {
    default_on_at(base)
        && CTX_KEYS.iter().any(|k| {
            let key = format!(r"{base}\{k}");
            !reg_has(&key)
                || (reg_text(&key, Some(CTX_MARK)).is_some() && !reg_text(&format!(r"{key}\command"), None).as_deref().and_then(command_exe).is_some_and(&exists))
        })
}

// None: nothing to fix. Some(true): the verbs now run this exe. Some(false): could not, so folders went back to
// what opened them before (Explorer) rather than to a command that cannot run.
unsafe fn repair_default_at(base: &str, exe: &str, label: &str, exists: impl Fn(&str) -> bool) -> Option<bool> {
    if !default_stale_at(base, exists) {
        return None;
    }
    if set_ctx_at(base, exe, label, true) {
        return Some(true);
    }
    set_default_at(base, exe, label, false);
    Some(false)
}

/// Checked in the View menu, and asked by a pane at each double-click / Enter on an item: only the (Default)
/// value, so right after Grids was moved its own panes still never launch a path that is gone.
pub(crate) unsafe fn default_open_on() -> bool {
    default_on_at(CTX_BASE)
}

unsafe fn set_default_open(on: bool) -> bool {
    let Some(exe) = this_exe() else { return false };
    let ok = set_default_at(CTX_BASE, &exe, ctx_label(), on);
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    ok
}

/// Once at start: folders set to open in Grids whose grids.exe was moved or deleted get this exe; failing that,
/// Explorer opens them again and the status line says so.
pub(crate) unsafe fn repair_default_open() {
    let Some(exe) = this_exe() else { return };
    let Some(ok) = repair_default_at(CTX_BASE, &exe, ctx_label(), |p| Path::new(p).is_file()) else { return };
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    if !ok {
        _ = MessageBeep(MB_ICONWARNING);
        let text = tr(
            "Grids was moved and could not take folder opening over again: Explorer opens folders now",
            "Grids 위치가 바뀌어 폴더 열기를 다시 맡지 못함: 지금은 탐색기가 폴더를 엶",
        );
        app(|a| put_warn(a, text.into(), 5));
    }
}

// View menu click: on asks first (what changes, the exe it points to, turn off before deleting it).
pub(crate) unsafe fn toggle_default_open(owner: HWND) {
    let on = !default_open_on();
    if on {
        let exe = this_exe().unwrap_or_default();
        let title = HSTRING::from(tr("Open folders in Grids instead of Explorer?", "폴더를 탐색기 대신 Grids로 열까요?"));
        let body = HSTRING::from(
            [
                tr(
                    "Double-clicking a folder or drive on the desktop or in Explorer opens it in the active pane of Grids, also inside Explorer windows. For an Explorer window: right-click > Open in new window.",
                    "바탕 화면이나 탐색기에서 폴더·드라이브를 더블클릭하면 탐색기 창 안에서도 Grids의 지금 패널에서 열립니다. 탐색기 창이 필요하면 오른쪽 클릭 > 새 창에서 열기.",
                ),
                tr("\"Open in Grids\" is added to the right-click menu too. It runs:", "오른쪽 클릭 메뉴에 \"Grids에서 열기\"도 함께 들어갑니다. 실행할 파일:"),
                &exe,
                tr(
                    "Turn this off before you delete or move grids.exe. If you forget, run Grids again from anywhere and it is fixed.",
                    "grids.exe를 지우거나 옮기기 전에 이 항목을 끄세요. 잊었다면 Grids를 아무 위치에서나 다시 실행하면 고쳐집니다.",
                ),
            ]
            .join("\n\n"),
        );
        if !ask(owner, &title, &body, tr("Turn on", "켜기"), tr("Cancel", "취소")) {
            return;
        }
    }
    let ok = set_default_open(on);
    if !ok {
        _ = MessageBeep(MB_ICONWARNING);
    }
    let text = match (ok, on) {
        (true, true) => tr(
            "Folders now open in Grids · for an Explorer window: right-click > Open in new window",
            "탐색기에서 폴더를 더블클릭해도 Grids로 열립니다 · 탐색기 창은 오른쪽 클릭 > 새 창에서 열기",
        ),
        (true, false) => tr("Folders open in Explorer again", "폴더가 다시 탐색기로 열립니다"),
        (false, true) => tr(
            "Could not make folders open in Grids (another program may open them already)",
            "폴더를 Grids로 열도록 바꾸지 못함 (다른 프로그램이 이미 맡고 있을 수 있음)",
        ),
        (false, false) => tr("Could not give folder opening back to Explorer", "폴더 열기를 탐색기로 되돌리지 못함"),
    };
    app(|a| a.note = Some((text.into(), Instant::now() + Duration::from_secs(5))));
    update_status();
}

// ---------- Win+E opens Grids ----------
// (Directory Opus', XYplorer's, Total Commander's "Win+E opens …", Files' "set as default file explorer")
// Win+E and the taskbar's / Start's File Explorer run this shell object's opennewwindow verb. A per-user command of
// Grids' own (no arguments: the running Grids just comes forward), with an empty DelegateExecute so HKLM's, which
// opens Explorer, is not used. The key carries CTX_MARK; one without it is another program's and is left alone.

pub(crate) const WINE_KEY: &str = r"CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow";

// on = the mark is there: the same test off uses, so a ticked item can always be turned off
unsafe fn wine_on_at(base: &str) -> bool {
    reg_text(&format!(r"{base}\{WINE_KEY}"), Some(CTX_MARK)).is_some()
}

unsafe fn wine_write(base: &str, exe: &str) -> bool {
    let (key, cmd) = (format!(r"{base}\{WINE_KEY}"), format!(r"{base}\{WINE_KEY}\command"));
    // the mark first, so a half-written key is still Grids' to clean up
    reg_put(&key, Some(CTX_MARK), "1") && reg_put(&cmd, None, &format!(r#""{exe}""#)) && reg_put(&cmd, Some("DelegateExecute"), "")
}

// On: another program's key there: nothing touched; a half write is removed again. Off: only Grids' marked key.
// True = done as asked.
unsafe fn set_wine_at(base: &str, exe: &str, on: bool) -> bool {
    let key = format!(r"{base}\{WINE_KEY}");
    let remove = || !wine_on_at(base) || RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key.as_str())).is_ok();
    if !on {
        return remove();
    }
    if !ctx_free(&key) {
        return false;
    }
    if wine_write(base, exe) {
        return true;
    }
    remove();
    false
}

// None: nothing to fix. Some(true): the command runs this exe now. Some(false): could not, so the key went and
// Win+E opens Explorer again rather than a program that is gone.
unsafe fn repair_wine_at(base: &str, exe: &str, exists: impl Fn(&str) -> bool) -> Option<bool> {
    let cmd = reg_text(&format!(r"{base}\{WINE_KEY}\command"), None);
    if !wine_on_at(base) || cmd.as_deref().and_then(command_exe).is_some_and(exists) {
        return None;
    }
    if wine_write(base, exe) {
        return Some(true);
    }
    set_wine_at(base, exe, false);
    Some(false)
}

/// Checked in the View menu: read from the registry, not a setting.
pub(crate) unsafe fn wine_on() -> bool {
    wine_on_at(CTX_BASE)
}

/// Once at start: Win+E set to open a grids.exe that was moved or deleted gets this exe; failing that, Explorer again.
pub(crate) unsafe fn repair_wine() {
    let Some(exe) = this_exe() else { return };
    let Some(ok) = repair_wine_at(CTX_BASE, &exe, |p| Path::new(p).is_file()) else { return };
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    if !ok {
        _ = MessageBeep(MB_ICONWARNING);
        let text = tr("Grids was moved and could not take Win+E over again: Win+E opens Explorer now", "Grids 위치가 바뀌어 Win+E를 다시 맡지 못함: 지금은 Win+E가 탐색기를 엶");
        app(|a| put_warn(a, text.into(), 5));
    }
}

// View menu click: on asks first (what else changes, how to get Explorer, what to delete if grids.exe goes first).
pub(crate) unsafe fn toggle_wine(owner: HWND) {
    let on = !wine_on();
    if on {
        let exe = this_exe().unwrap_or_default();
        let key = format!(r"HKEY_CURRENT_USER\{CTX_BASE}\{WINE_KEY}");
        let title = HSTRING::from(tr("Make Win+E open Grids instead of Explorer?", "Win+E로 탐색기 대신 Grids를 열까요?"));
        let body = HSTRING::from(
            [
                tr(
                    "Win+E and the File Explorer icon on the taskbar and in Start open Grids (or bring it to the front), as do apps that start Explorer without a folder. For an Explorer window: right-click any folder > Open in new window. On some Windows builds this has no effect: then turn it off again.",
                    "Win+E와 작업 표시줄·시작 메뉴의 파일 탐색기 아이콘, 폴더 없이 탐색기를 실행하는 앱도 Grids를 켜거나 앞으로 부릅니다. 탐색기 창이 필요하면 아무 폴더에서 오른쪽 클릭 > 새 창에서 열기. Windows 빌드에 따라 듣지 않을 수 있고, 그때는 다시 끄면 원래대로입니다.",
                ),
                tr("It runs:", "실행할 파일:"),
                &exe,
                tr(
                    "Turn this off before you delete or move grids.exe: otherwise Win+E and the taskbar icon show an error (with \"Open folders in Grids\" on, double-clicking a folder too) until Grids runs again from anywhere, or until you delete this key in Registry Editor:",
                    "grids.exe를 지우거나 옮기기 전에 이 항목을 끄세요. 끄지 않으면 Grids를 아무 위치에서나 다시 실행하거나 레지스트리 편집기에서 아래 키를 지울 때까지 Win+E와 작업 표시줄 아이콘이 오류를 냅니다('폴더를 탐색기 대신 Grids로 열기'도 켜져 있으면 폴더 더블클릭도):",
                ),
                &key,
            ]
            .join("\n\n"),
        );
        if !ask(owner, &title, &body, tr("Turn on", "켜기"), tr("Cancel", "취소")) {
            return;
        }
    }
    let ok = this_exe().is_some_and(|exe| set_wine_at(CTX_BASE, &exe, on));
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    if !ok {
        _ = MessageBeep(MB_ICONWARNING);
    }
    let text = match (ok, on) {
        (true, true) => tr("Win+E now opens Grids · for an Explorer window: right-click a folder > Open in new window", "이제 Win+E로 Grids가 열립니다 · 탐색기 창은 폴더 오른쪽 클릭 > 새 창에서 열기"),
        (true, false) => tr("Win+E opens Explorer again", "Win+E가 다시 탐색기를 엽니다"),
        (false, true) => tr("Could not make Win+E open Grids (another file manager may have it already)", "Win+E를 Grids로 바꾸지 못함 (다른 파일 관리자가 이미 맡고 있을 수 있음)"),
        (false, false) => tr("Could not give Win+E back to Explorer", "Win+E를 탐색기로 되돌리지 못함"),
    };
    app(|a| a.note = Some((text.into(), Instant::now() + Duration::from_secs(5))));
    update_status();
}

// ---------- .grids session files open with Grids ----------
// (VS Code's .code-workspace, Directory Opus' layout files) Per user, like "Open in Grids": a ProgID of Grids' own
// carrying CTX_MARK, and .grids pointed at it only where no other program has it (else just listed in OpenWithProgids).
// Windows' own choice (FileExts\.grids\UserChoice) is only ever read. .qdr is not registered: panes alone open those.

pub(crate) const ASSOC_PROGID: &str = "Grids.Session";
pub(crate) const ASSOC_EXT: &str = ".grids";
const USER_CHOICE: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.grids\UserChoice";

/// The open command: one argument and no --folder flag, so session_arg reads it as a session to load.
pub(crate) fn session_command(exe: &str) -> String {
    format!(r#""{exe}" "%1""#)
}

/// True = the registered command runs this exe (paths compared without case).
pub(crate) fn assoc_owned(cmd: &str, exe: &str) -> bool {
    cmd.trim().to_lowercase() == session_command(exe).to_lowercase()
}

/// A (Default) of .grids Grids may take: none, empty, or Grids' ProgID already. Another program's stays.
pub(crate) fn ext_default_free(cur: Option<&str>) -> bool {
    cur.map_or(true, |v| v.trim().is_empty() || v.trim().eq_ignore_ascii_case(ASSOC_PROGID))
}

/// Windows was told to open .grids with another app: a UserChoice ProgId that is neither Grids' ProgID nor
/// `Applications\<this exe's name>`. None or empty: no choice made.
pub(crate) fn user_choice_other(progid: Option<&str>, exe_name: &str) -> bool {
    progid.map(str::trim).is_some_and(|p| !p.is_empty() && !p.eq_ignore_ascii_case(ASSOC_PROGID) && !p.eq_ignore_ascii_case(&format!(r"Applications\{exe_name}")))
}

/// Text Grids saved as a session: a layout line (cols=, or an old grid=). An empty file or another program's
/// .qdr has none, and loading it would wipe the panes for a default layout.
pub(crate) fn looks_like_session(text: &str) -> bool {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.lines().any(|l| l.split_once('=').is_some_and(|(k, _)| k == "cols" || k == "grid"))
}

fn assoc_label() -> &'static str {
    tr("Grids session", "Grids 세션")
}

unsafe fn assoc_on_at(base: &str, exe: &str) -> bool {
    let pk = format!(r"{base}\{ASSOC_PROGID}");
    reg_text(&pk, Some(CTX_MARK)).is_some()
        && reg_text(&format!(r"{pk}\shell\open\command"), None).is_some_and(|c| assoc_owned(&c, exe))
        && reg_text(&format!(r"{base}\{ASSOC_EXT}\OpenWithProgids"), Some(ASSOC_PROGID)).is_some()
}

unsafe fn assoc_write(base: &str, exe: &str, label: &str) -> bool {
    let (pk, ek) = (format!(r"{base}\{ASSOC_PROGID}"), format!(r"{base}\{ASSOC_EXT}"));
    // the mark first, so a half-written key is still Grids' to clean up
    reg_put(&pk, Some(CTX_MARK), "1")
        && reg_put(&pk, None, label)
        && reg_put(&format!(r"{pk}\DefaultIcon"), None, &format!(r#""{exe}",0"#))
        && reg_put(&format!(r"{pk}\shell\open\command"), None, &session_command(exe))
        && reg_put(&format!(r"{ek}\OpenWithProgids"), Some(ASSOC_PROGID), "")
        && (!ext_default_free(reg_text(&ek, None).as_deref()) || reg_put(&ek, None, ASSOC_PROGID))
}

// Grids' values only: .grids' (Default) while it names Grids, the OpenWithProgids entry, the marked ProgID.
// A Grids.Session without the mark is another program's: nothing touched. True = none of Grids' is left.
unsafe fn assoc_remove(base: &str) -> bool {
    let (pk, ek) = (format!(r"{base}\{ASSOC_PROGID}"), format!(r"{base}\{ASSOC_EXT}"));
    if reg_has(&pk) && reg_text(&pk, Some(CTX_MARK)).is_none() {
        return true;
    }
    let def = !reg_text(&ek, None).is_some_and(|v| v.trim().eq_ignore_ascii_case(ASSOC_PROGID)) || reg_unset(&ek, None);
    let list = reg_unset(&format!(r"{ek}\OpenWithProgids"), Some(ASSOC_PROGID));
    let key = !reg_has(&pk) || RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(pk.as_str())).is_ok();
    def && list && key
}

// All or none: a failed half is undone (on: removed again; off: written back for this exe).
unsafe fn set_assoc_at(base: &str, exe: &str, label: &str, on: bool) -> bool {
    if on {
        if !ctx_free(&format!(r"{base}\{ASSOC_PROGID}")) {
            return false; // another program's Grids.Session: nothing touched
        }
        if assoc_write(base, exe, label) {
            return true;
        }
        assoc_remove(base);
        false
    } else {
        if assoc_remove(base) {
            return true;
        }
        assoc_write(base, exe, label);
        false
    }
}

/// Checked in the View menu only when the command runs this exe: after moving Grids, one click registers the new path.
pub(crate) unsafe fn assoc_on() -> bool {
    this_exe().is_some_and(|e| assoc_on_at(CTX_BASE, &e))
}

/// Writes or removes the association (type name in the UI language) and tells Explorer. False = failed, nothing half-done.
pub(crate) unsafe fn set_assoc(on: bool) -> bool {
    let Some(exe) = this_exe() else { return false };
    let ok = set_assoc_at(CTX_BASE, &exe, assoc_label(), on);
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    ok
}

/// A double-click on a .grids file still opens something else: Windows' UserChoice names another app, or another
/// program holds .grids' (Default).
unsafe fn assoc_elsewhere() -> bool {
    !panes_open_sessions() || !ext_default_free(reg_text(&format!(r"{CTX_BASE}\{ASSOC_EXT}"), None).as_deref())
}

/// A pane opens a session file itself unless Windows was told to open .grids with another app (Notepad, say).
pub(crate) unsafe fn panes_open_sessions() -> bool {
    let name = this_exe().and_then(|e| Path::new(&e).file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    !user_choice_other(reg_text(USER_CHOICE, Some("ProgId")).as_deref(), &name)
}

/// Once at start: Grids' own registration whose grids.exe was moved or deleted is pointed at this exe (a copy
/// that still exists keeps it). Failing that it is removed, never left pointing at nothing.
pub(crate) unsafe fn repair_assoc() {
    let Some(exe) = this_exe() else { return };
    let pk = format!(r"{CTX_BASE}\{ASSOC_PROGID}");
    if reg_text(&pk, Some(CTX_MARK)).is_none() || reg_text(&format!(r"{pk}\shell\open\command"), None).as_deref().and_then(command_exe).is_some_and(|p| Path::new(p).is_file()) {
        return;
    }
    set_assoc_at(CTX_BASE, &exe, assoc_label(), true);
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
}

/// Grids moved here from `old` (relocate.rs), which is still there, so the repairs above leave its entries alone: those
/// that run it run this exe instead, another copy's stay. The view menu items that could not.
pub(crate) unsafe fn shell_follow(old: &str) -> Vec<usize> {
    let Some(exe) = this_exe() else { return Vec::new() };
    let left = follow_at(CTX_BASE, old, &exe);
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    left
}

unsafe fn follow_at(base: &str, old: &str, exe: &str) -> Vec<usize> {
    let mut left = Vec::new();
    let other = |p: &str| !app_path_owned(p, old); // the old exe counts as gone
    let menu = ctx_on_at(base, old);
    // folders open through the right-click menu's verbs: with those moved, both are
    match repair_default_at(base, exe, ctx_label(), other) {
        Some(true) => {}
        Some(false) => left.extend([ID_CTXMENU, ID_DEFOPEN]),
        None if menu && !set_ctx_at(base, exe, ctx_label(), true) => left.push(ID_CTXMENU),
        None => {}
    }
    if repair_wine_at(base, exe, other) == Some(false) {
        left.push(ID_WINE);
    }
    if assoc_on_at(base, old) && !set_assoc_at(base, exe, assoc_label(), true) {
        left.push(ID_ASSOC);
    }
    left
}

// View menu click: flips what is really registered, with a note either way.
pub(crate) unsafe fn toggle_assoc() {
    let on = !assoc_on();
    let ok = set_assoc(on);
    if !ok {
        _ = MessageBeep(MB_ICONWARNING);
    }
    let text = match (ok, on) {
        (true, true) if assoc_elsewhere() => tr(
            "Windows already opens .grids with another app — right-click a session file > Open with > Grids",
            "Windows에서 이미 다른 앱으로 열도록 정해 둠 — 파일 오른쪽 클릭 > 연결 프로그램에서 Grids 선택",
        ),
        (true, true) => tr("Session files (.grids) now open with Grids", "세션 파일(.grids)을 이제 Grids로 엽니다"),
        (true, false) => tr("Session files (.grids) no longer open with Grids", "세션 파일(.grids)을 더 이상 Grids로 열지 않음"),
        (false, true) => tr(
            "Could not make .grids files open with Grids (another program may use the name)",
            ".grids 파일을 Grids로 열도록 등록하지 못함 (다른 프로그램이 쓰고 있을 수 있음)",
        ),
        (false, false) => tr("Could not stop .grids files opening with Grids", ".grids 파일 연결을 풀지 못함"),
    };
    app(|a| a.note = Some((text.into(), Instant::now() + Duration::from_secs(5))));
    update_status();
}

// ---------- ⇄ menu hooks ----------

// Adds "Which program is using this?" and, with WinMerge found, "Compare with WinMerge" to the ⇄ menu.
// others: (pane, menu label, folder it showed). Returns the WinMerge exe for shell_pick.
// no_dirs: none of the selected items is a folder (checksum, up to HASH_MAX, and date folders); all_dirs: each one is.
// starts: gets the places of the group titles, for menu_columns.
pub(crate) unsafe fn shell_menu(menu: HMENU, src: usize, picked: &std::result::Result<Vec<String>, Pick>, no_dirs: bool, all_dirs: bool, others: &[(usize, HSTRING, String)], starts: &mut Vec<usize>) -> Option<String> {
    menu_group(menu, G_SELECTED, starts);
    let flags = if picked.is_ok() { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_INUSE, &HSTRING::from(tr2(M_INUSE)));
    unblock_menu(menu, picked, &app(|a| a.s.paths[src].clone())); // files or folders, all in one folder
    unpack_menu(menu, src, picked, others); // here or another pane's folder
    pack_menu(menu, src, picked, others); // the same places
    skel_menu(menu, src, picked, no_dirs, others); // the folders only: another pane's folder or one chosen
    newer_menu(menu, src, picked, others); // the same places
    fastcopy_menu(menu, src, picked, others); // the same places; while one runs, the same place stops it
    keep_menu(menu, src, picked, others); // the same places; only for picks from several folders or a search
    // SHA-256: up to HASH_MAX picked files, no folders; while one runs, the same place stops it
    let (flags, label) = match hash_busy() {
        Some(pct) => (MF_STRING, tr2(M_HASH_STOP).replace("{p}", &pct.to_string())),
        None => {
            // grey while duplicates are looked for: the two would write over each other's progress
            let ok = no_dirs && picked.as_ref().is_ok_and(|p| p.len() <= HASH_MAX) && dupes_busy().is_none();
            (if ok { MF_STRING } else { MF_STRING | MF_GRAYED },tr2(M_HASH).to_string())
        }
    };
    _ = AppendMenuW(menu, flags, ID_HASH, &HSTRING::from(label));
    // before the WinMerge lookup: it ends this function early on a PC without WinMerge
    let here = app(|a| a.s.paths[src].clone());
    org_menu(menu, org_ok(picked, no_dirs, &here));
    photo_menu(menu, photo_ok(picked, no_dirs, &here), wall_photos(picked, no_dirs, &here).len(), docpics_ok(picked, no_dirs, &here), is_fs(&here), !thumb_picks(picked, no_dirs, &here).is_empty(), on_local_drive(&here));
    recode_menu(menu, recode_ok(picked, no_dirs, &here));
    merge_menu(menu, merge_ok(picked, no_dirs, &here));
    let photos = picked.as_ref().is_ok_and(|p| p.iter().any(|f| shot_ext(f)));
    touch_menu(menu, org_ok(picked, no_dirs, &here), photos, org_ok(picked, all_dirs, &here), &here);
    print_menu(menu, picked, no_dirs); // while it sends, the same place stops it
    split_menu(menu, picked.as_ref().ok().filter(|p| p.len() == 1 && no_dirs && !stale(src)).map(|p| p[0].as_str()));
    let label = match picked {
        Ok(p) if group_ok(p, &here) => {
            let t = tr2(M_GROUP_N);
            (MF_STRING, t.replace("{n}", &p.len().to_string()))
        }
        _ => (MF_STRING | MF_GRAYED, tr2(M_GROUP).to_string()),
    };
    _ = AppendMenuW(menu, label.0, ID_GROUP, &HSTRING::from(label.1));
    // folders only, as the disk says: a link or junction is not taken apart. A big selection isn't asked of the
    // disk on the UI thread here, only on the pick.
    let label = match picked {
        Ok(p) if group_ok(p, &here) && (!on_local_drive(&here) || p.len() > 100 || ungroup_ok(p, &here, &disk_kinds(p))) => (MF_STRING, tr2(M_UNGROUP_N).replace("{n}", &p.len().to_string())),
        _ => (MF_STRING | MF_GRAYED, tr2(M_UNGROUP).to_string()),
    };
    _ = AppendMenuW(menu, label.0, ID_UNGROUP, &HSTRING::from(label.1));
    let label = match picked {
        Ok(p) if group_ok(p, &here) => (MF_STRING, tr2(M_STAMP_N).replace("{n}", &p.len().to_string())),
        _ => (MF_STRING | MF_GRAYED, tr2(M_STAMP).to_string()),
    };
    _ = AppendMenuW(menu, label.0, ID_STAMP, &HSTRING::from(label.1));
    let one = picked.as_ref().is_ok_and(|p| p.len() == 1 && group_ok(p, &here));
    _ = AppendMenuW(menu, if one { MF_STRING } else { MF_STRING | MF_GRAYED }, ID_COPIES, &HSTRING::from(tr2(M_COPIES)));
    // what is copied is looked at only on the pick
    _ = AppendMenuW(menu, if one && no_dirs { MF_STRING } else { MF_STRING | MF_GRAYED }, ID_REPLACE, &HSTRING::from(tr2(M_REPLACE)));
    login_menu(menu, picked); // wherever they are; ticked when all of them are on
    menu_group(menu, G_FOLDER, starts);
    empty_menu(menu, is_fs(&here)); // whatever is selected
    extra_menu(menu, src, others); // the same, against another pane's folder: what it lacks, what it moved
    undelete_menu(menu, &here); // whatever is selected too
    unsynced_menu(menu, &here); // the same, in a cloud folder
    conflicts_menu(menu, &here); // there too
    fetch_menu(menu, &here); // there too; while it runs, the same place stops it
    freeup_menu(menu, &here); // and there
    changed_menu(menu, &here); // any folder on disk; while it looks, the same place stops it
    long_menu(menu, &here); // the same
    // duplicates: the whole folder, whatever is selected; while it runs, the same place stops it
    let stop = match dupes_kind() {
        Run::Dupes => M_DUPES_STOP,
        Run::Have => M_HAVE_STOP,
        Run::Photos => M_SAME_STOP,
    };
    let (flags, label) = match dupes_busy() {
        Some(pct) => (MF_STRING, tr2(stop).replace("{p}", &pct.to_string())),
        None if is_fs(&here) && hash_busy().is_none() => (MF_STRING, tr2(M_DUPES).to_string()),
        None => (MF_STRING | MF_GRAYED, tr2(M_DUPES).to_string()),
    };
    _ = AppendMenuW(menu, flags, ID_DUPES, &HSTRING::from(label));
    let flags = if is_fs(&here) { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_OLDVER, &HSTRING::from(tr2(M_OLDVER))); // by name and date only: no job to wait for
    let flags = if disk_folder(&here) { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_GREP, &HSTRING::from(tr2(M_GREP)));
    let flags = if is_fs(&here) { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_USAGE, &HSTRING::from(tr2(M_USAGE)));
    menu_group(menu, G_LISTS, starts);
    list_menu(menu, src); // the selection, or with none the whole view
    clip_menu(menu, picked); // before the WinMerge lookup too
    restore_menu(menu, src, picked); // only while this folder keeps another selection
    _ = AppendMenuW(menu, MF_STRING, ID_PAIRS, &HSTRING::from(tr2(M_PAIRS))); // the selection, or with none the focused file
    clipsel_menu(menu, is_fs(&here));
    diff_submenu(menu, src, ID_DIFF_TO, M_DIFF, others, true); // Shift+F2's, without WinMerge too
    // grey while a checksum, or the job it shares with the duplicate finder, runs
    diff_submenu(menu, src, ID_HAVE_TO, M_HAVE, others, dupes_busy().is_none() && hash_busy().is_none());
    menu_group(menu, G_OPEN, starts); // before the WinMerge lookup too
    explorer_menu(menu, src);
    let any = app(|a| !dialog_jump::jump_list(&a.s.paths[..a.s.panes()], src).is_empty());
    _ = AppendMenuW(menu, if any { MF_STRING } else { MF_STRING | MF_GRAYED }, ID_WT_TABS, &HSTRING::from(tr2(M_WT_TABS)));
    link_menu(menu, src); // before the WinMerge lookup too
    compare_menu(menu, picked, no_dirs); // the same, next to WinMerge's row when there is one
    let exe = winmerge_exe()?;
    match picked {
        Ok(two) if two.len() == 2 => {
            _ = AppendMenuW(menu, MF_STRING, ID_WM_PAIR, &HSTRING::from(tr2(M_WM_PAIR)));
        }
        _ => {
            let here = is_fs(&app(|a| a.s.paths[src].clone()));
            if let Ok(sub) = CreatePopupMenu() {
                for (k, label, path) in others {
                    let flags = if here && is_fs(path) { MF_STRING } else { MF_STRING | MF_GRAYED };
                    _ = AppendMenuW(sub, flags, ID_WM_PANE + k, label);
                }
                if others.is_empty() {
                    // a grey filler row (the heading is grey, so it never shows) lets the status line tell what this is
                    _ = AppendMenuW(sub, MF_STRING | MF_GRAYED, ID_WM_PANE + src, &HSTRING::from(tr2(M_WM_PANE)));
                }
                let flags = if others.is_empty() { MF_POPUP | MF_GRAYED } else { MF_POPUP };
                _ = AppendMenuW(menu, flags, sub.0 as usize, &HSTRING::from(tr2(M_WM_PANE)));
            }
        }
    }
    Some(exe)
}

// ---------- open in Explorer ----------

pub(crate) const ID_EXPLORER: usize = 1154; // ⇄ menu (1150–1153 are the view menu's, 1138 stays unused)
pub(crate) const ID_WT_TABS: usize = 1174; // ⇄ menu: every pane's folder in Windows Terminal tabs (nav.rs open_wt_tabs; 1173 is the view menu's)
pub(crate) const EXPLORER_MAX: u32 = 1000; // selected items handed over; Explorer slows down on more

// "Open in Explorer": grey only when the pane has no view yet; it says "(with the selection)" when that goes along.
unsafe fn explorer_menu(menu: HMENU, src: usize) {
    let fv = view_of::<IFolderView2>(src);
    let sel = fv.as_ref().and_then(|fv| fv.ItemCount(SVGIO_SELECTION).ok()).unwrap_or(0) > 0;
    let label = if sel && !default_open_on() { M_EXPLORER_SEL } else { M_EXPLORER };
    let flags = if fv.is_some() { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_EXPLORER, &HSTRING::from(tr2(label)));
}

// The folder the pane shows now, by its ID list (This PC, the Recycle Bin, a library, a network place too), in an
// Explorer window with the pane's selection (up to EXPLORER_MAX, in view order) selected there. Only the folder,
// by its "Open in new window" verb ("explore" failing that), when nothing is selected, when the items aren't the
// folder's own (a library, search results), or when folders are set to open in Grids: Explorer's folder default
// would bring them back here. Not from inside app(): the shell may take a moment.
pub(crate) unsafe fn reveal_in_explorer(src: usize) {
    let name = app(|a| a.panes[src].as_ref().map_or_else(|| a.s.paths[src].clone(), |p| p.disp.clone()));
    let fv = view_of::<IFolderView2>(src);
    let dir = fv.as_ref().and_then(|fv| fv.GetFolder::<IShellItem>().ok()).and_then(|f| SHGetIDListFromObject(&f).ok());
    let (Some(fv), Some(dir)) = (fv, dir) else {
        fail(Fail::ExplorerCant, &name);
        return;
    };
    let mut kids: Vec<*mut ITEMIDLIST> = Vec::new();
    if !default_open_on() {
        let sel = fv.Items::<IShellItemArray>(_SVGIO(SVGIO_SELECTION.0 | SVGIO_FLAG_VIEWORDER.0)).or_else(|_| fv.GetSelection(false));
        if let Ok(arr) = sel {
            for k in 0..arr.GetCount().unwrap_or(0).min(EXPLORER_MAX) {
                if let Some(p) = arr.GetItemAt(k).ok().and_then(|it| SHGetIDListFromObject(&it).ok()) {
                    kids.push(p);
                }
            }
        }
    }
    // never with no items: SHOpenFolderAndSelectItems would open the parent with this folder selected
    let own = !kids.is_empty() && kids.iter().all(|&p| ILIsParent(dir, p, true).as_bool());
    let shown = own && {
        let last: Vec<*const ITEMIDLIST> = kids.iter().map(|&p| ILFindLastID(p) as *const ITEMIDLIST).collect();
        SHOpenFolderAndSelectItems(dir, Some(&last), 0).is_ok()
    };
    let shown = shown
        || ["opennewwindow", "explore"].iter().any(|v| {
            let verb = HSTRING::from(*v);
            let mut sei = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask: SEE_MASK_IDLIST | SEE_MASK_FLAG_NO_UI,
                lpVerb: PCWSTR(verb.as_ptr()),
                lpIDList: dir as _,
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            ShellExecuteExW(&mut sei).is_ok()
        });
    for p in kids {
        CoTaskMemFree(Some(p as _));
    }
    CoTaskMemFree(Some(dir as _));
    if !shown {
        fail(Fail::ExplorerCant, &name);
    }
}

// ---------- a shortcut's original ----------

pub(crate) const ID_LINK: usize = 1163; // ⇄ menu (1162 is ID_CLIPSEL, 1170 a timer; 1138 stays unused)

// A link's saved target as a plain path: the \??\ and \\?\ a junction or symbolic link may carry taken off
// (\\?\UNC\srv\… is \\srv\…), a relative target read from the link's folder, `.` and `..` folded. None: nowhere a
// pane can open (a volume with no drive letter, a device).
pub(crate) fn link_plain(target: &str, link_dir: &str) -> Option<String> {
    let t = target.replace('/', "\\");
    let t = match ["\\??\\", "\\\\?\\"].iter().find_map(|p| t.strip_prefix(p)) {
        Some(rest) if rest.get(..4).is_some_and(|u| u.eq_ignore_ascii_case("UNC\\")) => format!("\\\\{}", &rest[4..]),
        Some(rest) if rest.get(1..2) == Some(":") && rest.as_bytes()[0].is_ascii_alphabetic() => rest.to_string(),
        Some(_) => return None,
        None if t.starts_with("\\\\.\\") => return None,
        None => t,
    };
    let full = if is_fs(&t) || (t.get(1..2) == Some(":") && t.len() == 2) {
        t
    } else if t.get(1..2) == Some(":") {
        return None; // "C:foo": relative to a drive's current folder, which a link can't mean
    } else if let Some(rest) = t.strip_prefix('\\') {
        format!("{}\\{rest}", link_dir.get(..2)?) // from the root of the link's own drive
    } else {
        format!("{}\\{t}", link_dir.trim_end_matches('\\'))
    };
    // the root (C: or \\srv\share), then the folders under it
    let (root, rest) = match full.strip_prefix("\\\\") {
        Some(unc) => {
            let mut it = unc.splitn(3, '\\');
            let (srv, share) = (it.next().filter(|s| !s.is_empty())?, it.next().unwrap_or(""));
            (if share.is_empty() { format!("\\\\{srv}") } else { format!("\\\\{srv}\\{share}") }, it.next().unwrap_or("").to_string())
        }
        None => (full.get(..2)?.to_string(), full.get(2..).unwrap_or("").to_string()),
    };
    let mut parts: Vec<&str> = Vec::new();
    for p in rest.split('\\') {
        match p {
            "" | "." => {}
            ".." => _ = parts.pop(),
            p => parts.push(p),
        }
    }
    Some(match (parts.is_empty(), root.starts_with("\\\\")) {
        (true, false) => format!("{root}\\"),
        (true, true) => root,
        _ => format!("{root}\\{}", parts.join("\\")),
    })
}

// Where a link's original is shown, as Explorer's "Open file location": its folder with it selected, a file or a
// folder alike; a drive's root, or a share's, opens by itself.
#[derive(Debug, PartialEq)]
pub(crate) struct Spot {
    pub(crate) dir: String,
    pub(crate) name: Option<String>,
}

pub(crate) fn target_spot(plain: &str) -> Spot {
    let bare = |p: &str| Spot { dir: p.to_string(), name: None };
    let t = plain.trim_end_matches('\\');
    if t.len() <= 2 && t.get(1..2) == Some(":") {
        return bare(&format!("{t}\\"));
    }
    // \\srv or \\srv\share: nothing above to show it in
    if let Some(unc) = t.strip_prefix("\\\\") {
        if unc.matches('\\').count() < 2 {
            return bare(t);
        }
    }
    match t.rsplit_once('\\') {
        Some((dir, name)) if !name.is_empty() => Spot { dir: if dir.len() == 2 && dir.ends_with(':') { format!("{dir}\\") } else { dir.to_string() }, name: Some(name.to_string()) },
        _ => bare(plain),
    }
}

// Where `item` itself is, for a pane on `here` that lists items of several folders (search results, a library): None
// when it is right in `here` (a plain folder, a ZIP), in the Recycle Bin, or a root. Strings only, the disk isn't read.
pub(crate) fn item_place(here: &str, item: &str) -> Option<Spot> {
    if !is_fs(item) || here.eq_ignore_ascii_case(RECYCLE_BIN) || item.to_ascii_lowercase().contains(r"\$recycle.bin\") {
        return None;
    }
    Some(target_spot(item)).filter(|s| s.name.is_some() && !same_dir(&s.dir, here))
}

// item_place for pane i; none while it still shows the last session's folder (its path is another one then).
fn pane_item_place(i: usize, item: &str) -> Option<Spot> {
    (!stale(i)).then(|| app(|a| a.s.paths[i].clone())).and_then(|here| item_place(&here, item))
}

// The last two names of a folder's path, for a note; a shorter path or a share's root whole.
pub(crate) fn dir_tail(dir: &str) -> &str {
    dir.trim_end_matches('\\').rmatch_indices('\\').nth(1).filter(|&(k, _)| k > 1).map_or(dir, |(k, _)| &dir[k + 1..])
}

// The item Ctrl+Shift+J and the ⇄ menu look at: the selected one when one is, else the focused one (Ctrl+E's way).
unsafe fn link_item(i: usize) -> Option<String> {
    let fv = view_of::<IFolderView2>(i)?;
    let one = fv.GetSelection(false).ok().filter(|a| a.GetCount().unwrap_or(0) == 1).and_then(|a| a.GetItemAt(0).ok());
    let it = match one {
        Some(it) => it,
        None => fv.GetItem::<IShellItem>(fv.GetFocusedItem().ok().filter(|&k| k >= 0)?).ok()?,
    };
    Some(pwstr(it.GetDisplayName(SIGDN_FILESYSPATH).ok()?))
}

pub(crate) fn is_lnk(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk"))
}

fn on_local_drive(path: &str) -> bool {
    path.get(1..3) == Some(":\\") && matches!(unsafe { GetDriveTypeW(&HSTRING::from(&path[..3])) }, 2 | 3) // DRIVE_REMOVABLE, DRIVE_FIXED
}

// A .lnk's saved path, never Resolve (no search, no wait on a share that is gone). Empty, as for a Control Panel
// item or an app's shortcut, which point at no file: None.
unsafe fn lnk_path(path: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
    let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
    link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(path), STGM_READ).ok()?;
    let (mut buf, mut fd) = ([0u16; 1024], WIN32_FIND_DATAW::default());
    link.GetPath(&mut buf, &mut fd, 0).ok()?;
    (buf[0] != 0).then(|| String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]))
}

// "Jump to the shortcut's original": grey unless the item is a .lnk or, on a local drive, a symbolic link or a
// junction (a cloud placeholder is a reparse point too, so not by the attribute). In a network folder the disk is
// left alone: on, and Ctrl+Shift+J's reason if it isn't one. "Jump to this item's folder" for any other item that
// isn't right in the pane's folder (item_place).
unsafe fn link_menu(menu: HMENU, src: usize) {
    let (on, label) = match link_item(src) {
        Some(p) if is_lnk(&p) || (on_local_drive(&p) && std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink())) => (true, M_LINK),
        Some(p) if pane_item_place(src, &p).is_some() => (true, M_LINK_PLACE),
        Some(p) => (!on_local_drive(&p), M_LINK),
        None => (false, M_LINK),
    };
    let flags = if on { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_LINK, &HSTRING::from(tr2(label)));
}

// Ctrl+Shift+J: pane i goes to the folder of the shortcut's (or link's) original and selects it there, as
// Explorer's "Open file location" without the Explorer window. An original gone from a local drive opens the
// nearest folder above that is; one on a share is left to show_looked, never looked for here. An item that is no
// link, in search results or a library: the folder it is in itself.
pub(crate) unsafe fn link_target(i: usize) {
    let Some(path) = link_item(i) else { return fail(Fail::NotLink, "") };
    let name = base_of(&path).to_string();
    let target = if is_lnk(&path) {
        match lnk_path(&path) {
            Some(t) => t,
            None => return fail(Fail::LinkNoPath, &name),
        }
    } else {
        match std::fs::symlink_metadata(&path).ok().filter(|m| m.file_type().is_symlink()).and_then(|_| std::fs::read_link(&path).ok()) {
            Some(t) => t.to_string_lossy().into_owned(),
            None => {
                let Some(spot) = pane_item_place(i, &path) else { return fail(Fail::NotLink, "") };
                let dir = dir_tail(&spot.dir);
                let note = match KO.load(Ordering::Relaxed) {
                    true => format!("항목이 있는 폴더: {dir} · Alt+←로 돌아가기"),
                    false => format!("The item's folder: {dir} · Alt+← goes back"),
                };
                return show_looked(i, spot.dir, spot.name, Some(note));
            }
        }
    };
    let dir = Path::new(&path).parent().map_or(String::new(), |d| d.display().to_string());
    let Some(plain) = link_plain(&target, &dir) else { return fail(Fail::FolderCantOpen, &target) };
    if on_local_drive(&plain) && std::fs::symlink_metadata(&plain).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        match near_dir(&plain, |p| std::fs::metadata(p).map(|m| m.is_dir())) {
            Some(up) => {
                warn(match KO.load(Ordering::Relaxed) {
                    true => format!("원본이 없음: {plain} · {up} 엶"),
                    false => format!("The original is gone: {plain} · opened {up}"),
                });
                show_in_pane(i, up, None);
            }
            None => fail(Fail::FolderCantOpen, &plain),
        }
        return;
    }
    let spot = target_spot(&plain);
    let note = format!("{}: {}", tr("Shortcut's original", "바로 가기 원본"), spot.name.as_deref().unwrap_or(&spot.dir));
    show_looked(i, spot.dir, spot.name, Some(note));
}

pub(crate) fn is_shell_pick(p: usize) -> bool {
    p == ID_LINK || p == ID_DOCCMP || p == ID_RECODE || p == ID_MERGE || p == ID_PRINT || p == ID_INUSE || p == ID_UNBLOCK || p == ID_WM_PAIR || p == ID_HASH || p == ID_GROUP || p == ID_UNGROUP || p == ID_STAMP || p == ID_COPIES || p == ID_REPLACE ||p == ID_LOGIN || p == ID_EMPTY || p == ID_JUNK || p == ID_COMPOSE || p == ID_UNDELETE || p == ID_UNSYNCED || p == ID_CONFLICTS || p == ID_FETCH || p == ID_FREEUP || p == ID_CHANGED || p == ID_LONGPATH || p == ID_DUPES || p == ID_OLDVER || p == ID_GREP || p == ID_USAGE || p == ID_LIST || p == ID_CLIPADD || p == ID_RESTORE || p == ID_PAIRS || p == ID_CLIPSEL || p == ID_MKLIST || p == ID_EXPLORER || p == ID_WT_TABS || is_unpack_pick(p) || is_pack_pick(p) || is_skel_pick(p) || is_newer_pick(p) || is_fastcopy_pick(p) || is_keep_pick(p) ||is_have_pick(p) || is_extra_pick(p) || is_moved_pick(p) || is_org_pick(p) || is_photo_pick(p) || p == ID_PHOTO_CLEAN || p == ID_PHOTO_PDF || p == ID_DOC_PICS || p == ID_SAME || p == ID_THUMBS || p == ID_THUMBS_NEW || is_wall_pick(p) || is_touch_pick(p) || is_split_pick(p) || (ID_WM_PANE..ID_WM_PANE + MAXP).contains(&p)
}

pub(crate) unsafe fn shell_pick(h: HWND, src: usize, p: usize, picked: std::result::Result<Vec<String>, Pick>, exe: Option<String>, others: &[(usize, HSTRING, String)]) {
    match (p, picked, exe) {
        (ID_INUSE, Ok(paths), _) => _ = who_uses(h, &paths),
        (ID_UNBLOCK, picked, _) => unblock_pick(src, picked), // checked again against the pane's folder now
        (p, picked, _) if is_unpack_pick(p) => unpack_pick(src, p - ID_UNPACK_TO, picked, others),
        (p, picked, _) if is_pack_pick(p) => pack_pick(src, p - ID_PACK_TO, picked, others),
        (p, picked, _) if is_skel_pick(p) => skel_pick(src, p, picked, others), // checked again there
        (p, picked, _) if is_newer_pick(p) => newer_pick(src, p, picked, others), // checked again there
        (p, picked, _) if is_fastcopy_pick(p) => fastcopy_pick(src, p, picked, others), // there too (or stops the run)
        (p, picked, _) if is_keep_pick(p) => keep_pick(src, p, picked, others), // checked again there
        (p, _, _) if is_have_pick(p) => have_pick(src, p - ID_HAVE_TO, others), // checked again there
        (p, _, _) if is_extra_pick(p) || is_moved_pick(p) => extra_pick(src, p, others), // there too (or stops the look)
        (ID_HASH, picked, _) => hash_pick(picked),
        // the selection the menu counted, checked again against the folder the pane shows now
        (ID_GROUP, picked, _) => group_into_folder(src, picked),
        (ID_UNGROUP, picked, _) => ungroup_folders(src, picked),
        (ID_STAMP, picked, _) => start_stamp_copy(src, picked),
        (ID_COPIES, picked, _) => copies_from_list(src, picked), // checked again there; the clipboard read now
        (ID_REPLACE, picked, _) => replace_content(src, picked), // the same
        (ID_LOGIN, picked, _) => login_pick(picked), // checked again there
        (p, picked, _) if is_org_pick(p) => organize(src, org_level(p), picked),
        (p, picked, _) if is_photo_pick(p) => shrink_photos(src, p - ID_PHOTO, picked),
        (ID_PHOTO_CLEAN, picked, _) => clean_photos(src, picked), // checked again there
        (ID_PHOTO_PDF, picked, _) => photos_to_pdf(src, picked), // checked again there
        (ID_DOC_PICS, picked, _) => pics_from_docs(src, picked), // there too
        (p, picked, _) if is_wall_pick(p) => wall_pick(src, p, picked), // and there
        (ID_SAME, _, _) => same_pick(src), // whatever is selected: the folder the pane shows now, checked again there
        (ID_THUMBS | ID_THUMBS_NEW, picked, _) => thumbs_pick(src, p, picked), // there too (or stops the run)
        (ID_RECODE, picked, _) => recode_pick(src, picked), // checked again there
        (ID_MERGE, picked, _) => merge_pick(src, picked), // there too
        (ID_PRINT, picked, _) => print_pick(src, picked), // there too (or stops the run)
        (p, picked, _) if is_touch_pick(p) => touch_pick(src, touch_kind(p), picked),
        (p, picked, _) if is_split_pick(p) => split_pick(src, p, picked), // checked again there (or stops the run)
        // no selection needed: the folder the pane shows now, checked again there
        (ID_EMPTY, _, _) => remove_empty(src),
        (ID_JUNK, _, _) => remove_junk(src),
        (ID_COMPOSE, _, _) => compose_names(src),
        (ID_UNDELETE, _, _) => undelete_pick(src),
        (ID_UNSYNCED, _, _) => unsynced_pick(src),
        (ID_CONFLICTS, _, _) => conflicts_pick(src),
        (ID_FETCH, _, _) => fetch_pick(src), // checked again there (or stops the run)
        (ID_FREEUP, _, _) => freeup_pick(src),
        (ID_CHANGED, _, _) => changed_pick(src), // checked again there (or stops the walk)
        (ID_LONGPATH, _, _) => long_pick(src), // there too
        (ID_DUPES, _, _) => dupes_pick(src), // the folder the pane shows now (or stops the run going on)
        (ID_OLDVER, _, _) => select_old_versions(src), // the folder the pane shows now, checked again there
        (ID_GREP, _, _) => open_grep(src),
        (ID_USAGE, _, _) => open_usage(src),
        (ID_LIST, _, _) => copy_list(src), // the view's selection (or all its items), read again now
        (ID_CLIPADD, picked, _) => add_to_clip(picked), // the selection the menu counted
        (ID_RESTORE, _, _) => restore_selection(src), // the menu's pane, looked up again in its folder now
        (ID_PAIRS, _, _) => select_pairs(src), // the view's selection, read again now
        (ID_CLIPSEL, _, _) => select_from_clip(src), // the clipboard and the pane's folder, read now
        (ID_MKLIST, _, _) => make_from_list(src), // the clipboard and the pane's folder, read now too
        (ID_EXPLORER, _, _) => reveal_in_explorer(src), // the pane's folder and selection, read again now
        (ID_WT_TABS, _, _) => open_wt_tabs(src), // the panes' folders, read again now
        (ID_LINK, _, _) => link_target(src), // the item read again now
        (ID_DOCCMP, picked, _) => compare_pick(picked), // the two files the menu counted
        (ID_WM_PAIR, Ok(two), Some(exe)) if two.len() == 2 => run_winmerge(&exe, &two[0], &two[1]),
        (p, _, Some(exe)) if p >= ID_WM_PANE => {
            // only the folder the menu showed for that pane
            let k = p - ID_WM_PANE;
            let (here, there) = app(|a| (a.s.paths[src].clone(), a.s.paths[k].clone()));
            match others.iter().find(|(i, ..)| *i == k) {
                Some((_, _, shown)) if *shown == there && is_fs(&here) && is_fs(&there) => run_winmerge(&exe, &here, &there),
                _ => _ = MessageBeep(MB_ICONWARNING),
            }
        }
        _ => _ = MessageBeep(MB_ICONWARNING),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A whole command line split by Windows' own CommandLineToArgvW; the first token is the program name.
    fn split(cmd: &str) -> Vec<String> {
        unsafe {
            let mut n = 0;
            let v = CommandLineToArgvW(&HSTRING::from(cmd), &mut n);
            let out: Vec<String> = (0..n as usize).map(|k| (*v.add(k)).to_string().unwrap()).collect();
            _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(v as _)));
            out
        }
    }

    #[test]
    fn ask_split_at_first_blank_line() {
        assert_eq!(ask_split("Copy?"), ("Copy?", ""));
        assert_eq!(ask_split("Copy?\n(e.g. a)"), ("Copy?\n(e.g. a)", ""));
        assert_eq!(ask_split("옮길까요?\n\nC:\\a\n예: b"), ("옮길까요?", "C:\\a\n예: b"));
        assert_eq!(ask_split("Copy?\n\none\n\ntwo"), ("Copy?", "one\n\ntwo"));
    }

    // The one quote_arg (jump list and WinMerge) read back by the real Windows rules, not a look-alike.
    #[test]
    fn quote_arg_matches_windows() {
        // "x " in front: the program name has its own rules, and an empty line returns this exe's path
        let one = |p: &str| split(&format!("x {}", quote_arg(p))).into_iter().skip(1).collect::<Vec<_>>();
        for p in [r"D:\", r"C:\a b\", r"\\srv\s", r"E:\x\\", r#"a"b"#, r#"C:\q\"x"#, "", r"C:\한글 폴더", r"C:\x\\\"] {
            assert_eq!(one(p), [p], "{p}");
        }
        assert_eq!(split(&format!("x {}", winmerge_args(r"D:\", r"C:\a b\", true)))[1..], ["/e", "/u", "/r", r"D:\", r"C:\a b\"]);
    }

    // ⇄ "every pane's folder in Windows Terminal tabs": one new window, the menu's pane first and focused last,
    // each path and name one argument after Windows' own split (wt reads `\;` back as `;`).
    #[test]
    fn wt_tabs_command_line() {
        let args = |paths: &[&str], src: usize| {
            let list = dialog_jump::jump_list(&paths.iter().map(|p| p.to_string()).collect::<Vec<_>>(), src);
            split(&format!("x {}", wt_tabs_args(&list)))[1..].to_vec()
        };
        assert_eq!(args(&[r"D:\"], 0), ["-w", "new", "-d", r"D:\", "--title=D:"]);
        let three = args(&[r"C:\a b", "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", r"\\srv\share\R&D", r"C:\x;y\-z"], 2);
        assert_eq!(
            three,
            ["-w", "new", "-d", r"\\srv\share\R&D", "--title=R&D", ";", "nt", "-d", r"C:\a b", "--title=a b", ";", "nt", "-d", r"C:\x\;y\-z", r"--title=-z", ";", "ft", "-t", "0"]
        );
        // the same folder twice opens once
        assert_eq!(args(&[r"C:\w", r"c:\W"], 1).iter().filter(|a| *a == "nt").count(), 0);
    }

    #[test]
    fn new_text_file_names() {
        assert_eq!(fresh_name("New Text Document.txt", |_| false), "New Text Document.txt");
        assert_eq!(fresh_name("New Text Document.txt", |n| n == "New Text Document.txt"), "New Text Document (2).txt");
        let taken = ["새 텍스트 문서.txt", "새 텍스트 문서 (2).txt"];
        assert_eq!(fresh_name("새 텍스트 문서.txt", |n| taken.contains(&n)), "새 텍스트 문서 (3).txt");
        assert_eq!(fresh_name("noext", |n| n == "noext"), "noext (2)");
        assert_eq!(fresh_name(".txt", |n| n == ".txt"), ".txt (2)");
        assert_eq!(fresh_name("a.txt", |_| true), ""); // all taken: nothing, never an existing name
    }

    #[test]
    fn group_folder_names() {
        let nf = "New folder";
        // one item: its name without the extension
        assert_eq!(group_base(&["Report 2026.docx"], nf), "Report 2026");
        assert_eq!(group_base(&["photos"], nf), "photos");
        assert_eq!(group_base(&["archive.tar.gz"], nf), "archive.tar");
        // several: the shared start, trailing separators cut
        assert_eq!(group_base(&["Trip - day 1.jpg", "Trip - day 2.jpg", "Trip - map.png"], nf), "Trip");
        assert_eq!(group_base(&["IMG_2031.jpg", "IMG_2045.jpg"], nf), "IMG_20");
        assert_eq!(group_base(&["invoice (1).pdf", "invoice (2).pdf"], nf), "invoice");
        // too short a start, or none: the fallback
        assert_eq!(group_base(&["ab1.txt", "ab2.txt"], nf), nf);
        assert_eq!(group_base(&["a.txt", "b.txt"], nf), nf);
        assert_eq!(group_base(&["--_.x", "--_.y"], nf), nf);
        assert_eq!(group_base(&[], nf), nf);
        // Korean names: compared by character, not byte
        assert_eq!(group_base(&["회의록 1월.hwp", "회의록 2월.hwp"], "새 폴더"), "회의록");
        assert_eq!(group_base(&["사진1.jpg", "사진2.jpg"], "새 폴더"), "새 폴더");
        // a name Windows reserves: the fallback, from one item or a shared start
        assert_eq!(group_base(&["Con.txt"], nf), nf);
        assert_eq!(group_base(&["con.a", "con.b"], nf), nf);
        assert_eq!(group_base(&["Config.ini", "Console.log"], nf), nf);
        assert_eq!(group_base(&["Console.log"], nf), "Console");
        // a taken name gets a number at the end, never before a '.'
        assert_eq!(group_name("Trip", 1), "Trip");
        assert_eq!(group_name("Trip", 2), "Trip (2)");
        assert_eq!(group_name("archive.tar", 3), "archive.tar (3)");
        // only items that sit right in the pane's folder
        let srcs = [r"C:\w\a.txt".to_string(), r"C:\w\b.txt".into()];
        assert!(group_ok(&srcs, r"C:\w") && group_ok(&srcs, r"c:\W\"));
        assert!(!group_ok(&srcs, r"C:\x") && !group_ok(&[r"C:\w\a.txt".into(), r"C:\x\b.txt".into()], r"C:\w") && !group_ok(&[], r"C:\w"));
        assert!(is_shell_pick(ID_GROUP));
    }

    #[test]
    fn ungroup_checks() {
        let srcs = [r"C:\w\a".to_string(), r"C:\w\b".into()];
        let (dir, link, file) = ((true, false), (false, true), (false, false));
        for (kinds, here, want) in [
            (vec![dir, dir], r"C:\w", true),
            (vec![dir, dir], r"c:\W\", true),
            (vec![dir, file], r"C:\w", false), // a file among them
            (vec![dir, link], r"C:\w", false), // a link or junction
            (vec![dir], r"C:\w", false),       // one couldn't be read
            (vec![dir, dir], r"C:\x", false),  // not right in the pane's folder
        ] {
            assert_eq!(ungroup_ok(&srcs, here, &kinds), want, "{kinds:?} {here}");
        }
        assert!(!ungroup_ok(&[], r"C:\w", &[]));
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let none = |_: &str| false;
        assert_eq!(ungroup_temp("Data", &s(&["a.txt", "Sub"]), none), None);
        assert_eq!(ungroup_temp("Data", &s(&["a.txt", "data"]), none).as_deref(), Some("Data (~grids)"));
        assert_eq!(ungroup_temp("Data", &s(&["Data"]), |n| n == "Data (~grids)").as_deref(), Some("Data (~grids 2)"));
        assert_eq!(ungroup_temp("Data", &s(&["Data"]), |_| true), None);
        assert_eq!(ungrouped_note(false, 1, 12, 0, "Data"), "Took 12 items out of “Data”");
        assert_eq!(ungrouped_note(true, 2, 5, 1, "Data"), "폴더 2개를 풀어 5개를 꺼냄 · 폴더 1개는 남음 (건너뛴 항목이 있거나 지울 수 없음)");
        assert!(is_shell_pick(ID_UNGROUP) && open_in_pick(ID_UNGROUP) == OpenPick::Shell);
    }

    // A path typed in the address bar: what a second Enter would make, below which folder
    #[test]
    fn typed_path_to_make() {
        // there: C:\w (the pane's), C:\w\docs, C:\Users, \\srv\share and the file C:\w\a.txt; no drive Z:
        let look = |p: &Path| match p.to_string_lossy().trim_end_matches('\\').to_lowercase().as_str() {
            r"c:" | r"c:\w" | r"c:\w\docs" | r"c:\users" | r"\\srv\share" => Some(true),
            r"c:\w\a.txt" | r"\\srv\none" => Some(false),
            _ => None,
        };
        let at = |t: &str| make_target(Some(r"C:\w"), t, look);
        for (typed, dir, name) in [
            (r"2027\01\영수증", r"C:\w", r"2027\01\영수증"),
            ("2027/01", r"C:\w", r"2027\01"),
            (r"docs\new\", r"C:\w\docs", "new"),
            (r"new\", r"C:\w", "new"),
            (r"a\\b", r"C:\w", r"a\b"),
            (r"..\x\y", r"C:\", r"x\y"),
            (r"a\..\b\c", r"C:\w", r"b\c"),
            (r"C:\Usres\me\Docs", r"C:\", r"Usres\me\Docs"), // a slip in the middle shows
            ("C:/Users/me", r"C:\Users", "me"),
            (r"\\srv\share\a\b", r"\\srv\share\", r"a\b"),
            (r"docs\2027.01", r"C:\w\docs", "2027.01"),
            (r"docs\v1.2", r"C:\w\docs", "v1.2"),
            (r"docs\report.pdf\", r"C:\w\docs", "report.pdf"),
        ] {
            let got = at(typed).unwrap_or_else(|| panic!("{typed}: nothing to make"));
            assert!(same_dir(&got.0, dir) && got.1 == name, "{typed}: {got:?}");
        }
        for typed in [
            "new", "", r"docs\", r"a\..", r"docs\report.pdf", r"a.txt\x", r"a\CON\b", r"a\NUL", r"a\b*c", r"a\b:c", "a\tb\\c", r"Z:\x\y", r"\\srv\none\x",
            r"\x\y", "/x/y", "C:x", r"C:x\y", r"\\?\C:\x\y", r"\\.\C:\x\y", r"shell:Downloads\x", r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\x", "https://a.b/c", r"%TEMP%\x",
        ] {
            assert_eq!(at(typed), None, "{typed:?}");
        }
        // This PC, inside a ZIP …: only a whole path
        assert_eq!(make_target(None, r"a\b", look), None);
        assert_eq!(make_target(None, r"C:\w\n", look).map(|t| t.1).as_deref(), Some("n"));
    }

    // Only a second Enter on the same thing makes it
    #[test]
    fn make_on_second_enter() {
        let now = Instant::now();
        let ask = |edit: usize, typed: &str, dir: &str| MakeAsk { edit: HWND(edit as _), typed: typed.into(), to: (dir.into(), r"a\b".into()) };
        let first = (ask(1, r"a\b", r"C:\w"), now + Duration::from_secs(10));
        let sure = |a: &MakeAsk, s: u64| make_sure(Some(&first), a, now + Duration::from_secs(s));
        assert!(sure(&first.0, 0) && sure(&first.0, 9));
        assert!(!sure(&first.0, 10) && !make_sure(None, &first.0, now)); // too late; never offered
        assert!(!sure(&ask(2, r"a\b", r"C:\w"), 1)); // another pane's address bar
        assert!(!sure(&ask(1, r"a\b\", r"C:\w"), 1)); // the text changed
        assert!(!sure(&ask(1, r"a\b", r"C:\x"), 1)); // the folder changed
        // the first Enter still down (held by make_or_ask) never gets this far; pressed anew it does
        assert!(held_key(Some(VK_RETURN.0), VK_RETURN.0, true).0 && !held_key(Some(VK_RETURN.0), VK_RETURN.0, false).0);
    }

    #[test]
    fn typed_path_made() {
        let root = std::env::temp_dir().join(format!("grids-make-test-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("file"), "x").unwrap();
        let cur = root.to_str().unwrap();
        let make = |dir: &str, name: &str| {
            let mut r = Made { pane: 0, dir: dir.into(), view: 0, made: 0, there: 0, skipped: 0, why: String::new(), tops: Vec::new(), go: None };
            unsafe { make_work(&mut r, &[name.to_string()]) };
            r
        };
        let (dir, name) = make_target(Some(cur), r"docs\2027\01\영수증", look_dir).unwrap();
        assert!(same_dir(&dir, root.join("docs").to_str().unwrap()) && name == r"2027\01\영수증", "{dir} {name}");
        let r = make(&dir, &name);
        assert_eq!((r.made, r.there, r.skipped), (1, 0, 0));
        assert!(root.join(r"docs\2027\01\영수증").is_dir());
        assert_eq!(make_target(Some(cur), r"docs\2027\01\영수증", look_dir), None); // there now: Enter just opens it
        let r = make(&dir, &name);
        assert_eq!((r.made, r.there, r.skipped), (0, 1, 0));
        // a file in the way: not offered, and the worker says why
        assert_eq!(make_target(Some(cur), r"file\x", look_dir), None);
        let r = make(cur, r"file\x");
        assert!(r.skipped == 1 && r.why.starts_with(r"file\x: "), "{}", r.why);
        _ = std::fs::remove_dir_all(&root);
    }

    // Ctrl+M, +: what becomes a folder, and that nothing can point outside this one
    #[test]
    fn folders_from_a_list() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let names = |t: &str| folder_list(t).0;
        assert_eq!(folder_list("Kim\r\n  Lee  \r\n\r\nkim\nPark.. \n"), (v(&["Kim", "Lee", "Park"]), v(&[])));
        assert_eq!(names("Jan\tFeb\tMar"), v(&["Jan", "Feb", "Mar"])); // one Excel row: a folder per cell
        assert_eq!(names("Kim\t010-1234\nLee\t010-5678"), v(&["Kim", "Lee"])); // a table: the first column only
        assert_eq!(names("2026\\01\n2026/02\n a \\ b "), v(&["2026\\01", "2026\\02", "a\\b"]));
        let bad = ["..", ".", "..\\x", "a\\..\\b", "C:\\x", "C:", "\\x", "/x", "\\\\srv\\share", "a\\", "a\\\\b", "CON", "com1.txt", "a\\NUL", "a*b", "a?", "x\u{1}y"];
        for b in bad {
            assert_eq!(folder_list(b), (v(&[]), v(&[b])), "{b:?}");
        }
        assert_eq!(folder_list("Ok\nCON\nBad:name"), (v(&["Ok"]), v(&["CON", "Bad:name"])));
        assert_eq!(folder_list(" \n\t\n"), (v(&[]), v(&[])));
        let long: String = (0..LIST_MAX + 5).map(|k| format!("{k}\n")).collect();
        assert_eq!(names(&long).len(), LIST_MAX);
        assert_eq!(made_note(false, 12, 3, 1, "CON: not a usable name"), "Made 12 folders · 3 already there · 1 skipped (CON: not a usable name)");
        assert_eq!(made_note(false, 1, 0, 0, ""), "Made 1 folder");
        assert_eq!(made_note(true, 12, 3, 1, "CON: 쓸 수 없는 이름"), "폴더 12개 만듦 · 3개는 이미 있음 · 1개 건너뜀 (CON: 쓸 수 없는 이름)");
        assert_eq!(made_note(true, 0, 4, 0, ""), "폴더 0개 만듦 · 4개는 이미 있음");
        assert!(is_shell_pick(ID_MKLIST) && open_in_pick(ID_MKLIST) == OpenPick::Shell);
    }

    #[test]
    fn dated_copy_names() {
        let t = SYSTEMTIME { wYear: 2026, wMonth: 11, wDay: 27, wHour: 14, wMinute: 30, wSecond: 59, ..Default::default() };
        assert_eq!(stamp_name("Report.docx", false, &t, 1), "Report (2026-11-27 14.30).docx");
        assert_eq!(stamp_name("보고서.hwp", false, &t, 1), "보고서 (2026-11-27 14.30).hwp");
        assert_eq!(stamp_name("archive.tar.gz", false, &t, 1), "archive.tar (2026-11-27 14.30).gz");
        assert_eq!(stamp_name("README", false, &t, 1), "README (2026-11-27 14.30)");
        assert_eq!(stamp_name(".gitignore", false, &t, 1), ".gitignore (2026-11-27 14.30)");
        assert_eq!(stamp_name("v1.2", true, &t, 1), "v1.2 (2026-11-27 14.30)"); // a folder's '.' is no extension
        // a dated copy stamped again, or a '.' followed by a space: never into the middle of the time
        let again = "README (2026-11-27 14.30) (2026-11-27 14.30)";
        assert_eq!(stamp_name("README (2026-11-27 14.30)", false, &t, 1), again);
        assert_eq!(stamp_name(".gitignore (2026-11-27 14.30)", false, &t, 1), ".gitignore (2026-11-27 14.30) (2026-11-27 14.30)");
        assert_eq!(stamp_name("Report (2026-11-27 14.30).docx", false, &t, 1), "Report (2026-11-27 14.30) (2026-11-27 14.30).docx");
        assert_eq!(stamp_name("회의 3.5 메모", false, &t, 1), "회의 3.5 메모 (2026-11-27 14.30)");
        assert_eq!(stamp_free("README (2026-11-27 14.30)", false, &t, |n| n == again).as_deref(), Some("README (2026-11-27 14.30) (2026-11-27 14.30) (2)"));
        // one-digit month, day, hour and minute padded; midnight is 00.00
        let early = SYSTEMTIME { wYear: 2027, wMonth: 1, wDay: 5, wHour: 0, wMinute: 0, ..Default::default() };
        assert_eq!(stamp_name("a.txt", false, &early, 1), "a (2027-01-05 00.00).txt");
        assert!(!stamp_name("a.txt", false, &t, 1).contains(':'));
        // again within the minute: the number after the stamp, before the extension; at the end otherwise
        for (name, dir, first, second) in [
            ("Report.docx", false, "Report (2026-11-27 14.30).docx", "Report (2026-11-27 14.30) (2).docx"),
            ("v1.2", true, "v1.2 (2026-11-27 14.30)", "v1.2 (2026-11-27 14.30) (2)"),
            ("README", false, "README (2026-11-27 14.30)", "README (2026-11-27 14.30) (2)"),
            (".gitignore", false, ".gitignore (2026-11-27 14.30)", ".gitignore (2026-11-27 14.30) (2)"),
        ] {
            assert_eq!(stamp_free(name, dir, &t, |n| n == first).as_deref(), Some(second), "{name}");
        }
        let two = ["a (2026-11-27 14.30).txt", "a (2026-11-27 14.30) (2).txt"];
        assert_eq!(stamp_free("a.txt", false, &t, |n| two.contains(&n)).as_deref(), Some("a (2026-11-27 14.30) (3).txt"));
        assert_eq!(stamp_free("a.txt", false, &t, |_| true), None); // all taken: nothing, never an existing name
        // the status line counts only a run with nothing skipped
        assert_eq!(stamped_note(false, 1, "a (2026-11-27 14.30).txt", false), "Made a dated copy: a (2026-11-27 14.30).txt");
        assert_eq!(stamped_note(false, 3, "x", false), "Made 3 dated copies");
        assert_eq!(stamped_note(true, 3, "x", false), "날짜 붙인 사본 3개 만듦");
        assert!(!stamped_note(false, 3, "x", true).contains('3') && !stamped_note(true, 3, "x", true).contains('3'));
        assert!(is_shell_pick(ID_STAMP) && open_in_pick(ID_STAMP) == OpenPick::Shell);
    }

    // Ctrl+M, _: what each copy is called, what is left out, and what the status line says
    #[test]
    fn copy_names_from_a_list() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        for (name, dir, want) in [
            ("평가표.xlsx", false, "평가표_홍길동.xlsx"),
            ("archive.tar.gz", false, "archive.tar_홍길동.gz"),
            ("README", false, "README_홍길동"),
            (".gitignore", false, ".gitignore_홍길동"),
            ("새 거래처", true, "새 거래처_홍길동"),
            ("v1.2", true, "v1.2_홍길동"), // a folder's '.' is no extension
        ] {
            assert_eq!(copy_names(name, dir, &v(&["홍길동"]), 255, |_| false).new, [want]);
        }
        // there already in another case: counted, never made again; a folder in a folder is no name here
        let r = copy_names("Form.docx", false, &v(&["Kim", "Lee", r"2026\01"]), 255, |n| n.eq_ignore_ascii_case("FORM_KIM.DOCX"));
        assert_eq!((r.new, r.there, r.skipped), (v(&["Form_Lee.docx"]), 1, 1));
        assert!(r.why.starts_with(r"2026\01: "), "{}", r.why);
        // "a_" + name + ".b" up to 255 units, an emoji counting as two
        let long = [format!("{}😀", "x".repeat(249)), format!("{}😀", "x".repeat(250))];
        let r = copy_names("a.b", false, &long, 255, |_| false);
        assert_eq!((r.new.len(), r.skipped), (1, 1));
        assert_eq!((name_room(r"C:\", false), name_room(r"C:\ab", false), name_room(r"C:\ab", true), name_room(&"x".repeat(300), false)), (255, 253, 241, 0));
        assert_eq!(copied_note(false, 32, 2, 1, "CON: not a usable name", false), "Made 32 copies · 2 already there · 1 skipped (CON: not a usable name)");
        assert_eq!(copied_note(true, 32, 2, 1, "CON: 쓸 수 없는 이름", false), "사본 32개 만듦 · 2개는 이미 있음 · 1개 건너뜀 (CON: 쓸 수 없는 이름)");
        assert_eq!(copied_note(false, 1, 0, 0, "", false), "Made 1 copy");
        assert!(!copied_note(false, 3, 0, 0, "", true).contains('3') && !copied_note(true, 3, 0, 0, "", true).contains('3'));
        assert!(is_shell_pick(ID_COPIES) && open_in_pick(ID_COPIES) == OpenPick::Shell);
    }

    // one file, then one folder, really copied under three names in one shell operation; one name there already
    #[test]
    fn copies_really_made() {
        let root = std::env::temp_dir().join(format!("grids-copies-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(r"틀 v1.2\안")).unwrap();
        std::fs::write(root.join(r"틀 v1.2\안\a.txt"), "inside").unwrap();
        std::fs::write(root.join("평가표.xlsx"), "form").unwrap();
        std::fs::write(root.join("평가표_박.xlsx"), "filled in").unwrap();
        let names = ["홍길동", "김영희", "Lee", "박"].map(String::from);
        let run = |src: &str, names: &[String]| {
            let mut r = Copied { dir: root.to_string_lossy().into_owned(), ..Default::default() };
            unsafe {
                let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
                copies_work(&mut r, &root.join(src).to_string_lossy(), names, FOF_NO_UI).unwrap();
                if com {
                    CoUninitialize();
                }
            }
            (r.made, r.there, r.skipped, r.aborted)
        };
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
        assert_eq!(run("평가표.xlsx", &names), (3, 1, 0, false));
        assert_eq!(run("틀 v1.2", &names[..3]), (3, 0, 0, false));
        for n in &names[..3] {
            assert_eq!((read(&format!("평가표_{n}.xlsx")), read(&format!(r"틀 v1.2_{n}\안\a.txt"))), ("form".into(), "inside".into()));
        }
        assert_eq!((read("평가표.xlsx"), read("평가표_박.xlsx")), ("form".into(), "filled in".into()));
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 9); // 2 forms, 6 copies, the one there before
        assert_eq!(run("평가표.xlsx", &names), (0, 4, 0, false)); // again: nothing more
        _ = std::fs::remove_dir_all(&root);
    }

    // Ctrl+M, }: which copied file can be taken, and what the question says
    #[test]
    fn replace_content_checks() {
        use NoReplace::*;
        let check = |copied: &[&str], dst: &str| replace_src(copied.iter().map(|s| s.to_string()).collect(), dst, |p| p.ends_with("dir.docx"));
        let doc = r"C:\w\보고서.docx";
        for (src, dst) in [(r"D:\in\보고서(3).DOCX", doc), (r"D:\b.JPEG", r"C:\w\a.jpg"), (r"D:\LICENSE", r"C:\w\README")] {
            assert_eq!(check(&[src], dst), Ok(src.to_string()));
        }
        let bad: [(&[&str], &str, NoReplace); 7] = [
            (&[], doc, Nothing),
            (&[r"D:\a.docx", r"D:\b.docx"], doc, Many),
            (&[r"c:\W\보고서.DOCX"], doc, Same),
            (&[r"D:\dir.docx"], doc, Folder),
            (&[r"D:\a.docx"], r"C:\w\dir.docx", Folder),
            (&[r"D:\보고서.pdf"], doc, Ext),
            (&[r"D:\보고서"], doc, Ext),
        ];
        for (copied, dst, why) in bad {
            assert_eq!(check(copied, dst), Err(why), "{copied:?} {dst}");
        }
        let day = 864_000_000_000u64; // in FILETIME's 100 ns
        let old = |now: u64, new: u64| replace_ask(true, "보고서.docx", "보고서(3).docx", Some(((now * day, 10), (new * day, 20)))).contains("오래됐습니다");
        assert!(old(150_001, 150_000) && !old(150_000, 150_000) && !old(150_000, 150_001));
        let net = replace_ask(true, "보고서.docx", "보고서(3).docx", None);
        assert_eq!(ask_split(&net).0, "보고서.docx의 내용을 보고서(3).docx로 바꿀까요?");
        assert!(net.contains("'보고서 (날짜 시각).docx'") && !net.contains("지금 파일"), "{net}");
        assert!(is_shell_pick(ID_REPLACE) && open_in_pick(ID_REPLACE) == OpenPick::Shell);
    }

    // real files: the name stays with the new content, the old one beside it; one in use stays as it was, nothing left over
    #[test]
    fn content_really_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = std::env::temp_dir().join(format!("grids-replace-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("in")).unwrap();
        let src = root.join(r"in\보고서(3).docx");
        std::fs::write(root.join("보고서.docx"), "old").unwrap();
        std::fs::write(root.join("잠김.docx"), "held").unwrap();
        std::fs::write(&src, "new one").unwrap();
        let read_only = |on: bool| {
            let mut p = std::fs::metadata(&src).unwrap().permissions();
            p.set_readonly(on);
            std::fs::set_permissions(&src, p).unwrap();
        };
        read_only(true); // as a mail program's temporary files are
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
        let count = || std::fs::read_dir(&root).unwrap().count();
        let run = |name: &str| unsafe { replace_work(root.to_str().unwrap(), name, src.to_str().unwrap()) };
        let first = run("보고서.docx").unwrap();
        assert!(first.starts_with("보고서 (") && first.ends_with(").docx"), "{first}");
        assert_eq!((read("보고서.docx"), read(&first), count()), ("new one".into(), "old".into(), 4));
        // again, within the minute too: the first backup is never written over
        let second = run("보고서.docx").unwrap();
        assert_ne!(first, second);
        assert_eq!((read(&first), read(&second), count()), ("old".into(), "new one".into(), 5));
        // open in a program that shares nothing; a folder; nothing there
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(root.join("잠김.docx")).unwrap();
        assert!(run("잠김.docx").is_err() && run("in").is_err() && run("없음.docx").is_err());
        drop(held);
        assert_eq!((read("잠김.docx"), count()), ("held".into(), 5));
        assert_eq!(std::fs::read_to_string(&src).unwrap(), "new one");
        read_only(false);
        _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn in_use_lines_and_close_rules() {
        assert_eq!(holder_line("Notepad", "notepad.exe", 42), "Notepad  (notepad.exe, PID 42)");
        assert_eq!(holder_line("  ", "pwsh.exe", 7), "pwsh.exe  (pwsh.exe, PID 7)");
        assert_eq!(holder_line("Svc", "", 9), "Svc  (PID 9)");
        assert!(may_close(RmMainWindow, 10, 1) && may_close(RmConsole, 10, 1) && may_close(RmService, 10, 1));
        assert!(!may_close(RmExplorer, 10, 1) && !may_close(RmCritical, 10, 1) && !may_close(RmMainWindow, 1, 1));
    }

    #[test]
    fn winmerge_lookup_order() {
        let reg = [None, Some(r#""D:\Tools\WinMerge\WinMergeU.exe""#.to_string()), Some(r"c:\program files\winmerge\winmergeu.exe".into())];
        let roots = [r"C:\Program Files".to_string(), r"C:\Program Files (x86)\".into(), String::new()];
        assert_eq!(
            winmerge_candidates(&reg, &roots),
            [r"D:\Tools\WinMerge\WinMergeU.exe", r"c:\program files\winmerge\winmergeu.exe", r"C:\Program Files (x86)\WinMerge\WinMergeU.exe"]
        );
        assert!(winmerge_candidates(&[None, None], &[]).is_empty());
    }

    #[test]
    fn explorer_menu_command() {
        let exe = r"C:\Program Files\My Tools\grids.exe";
        assert_eq!(ctx_command(exe), r#""C:\Program Files\My Tools\grids.exe" --folder "%V\.""#);
        assert!(ctx_owned(&ctx_command(exe), exe));
        assert!(ctx_owned(&format!("  {}  ", ctx_command(&exe.to_uppercase())), exe)); // case and stray spaces
        assert!(!ctx_owned(&ctx_command(r"D:\old\grids.exe"), exe)); // moved exe: not checked, one click re-registers
        assert!(!ctx_owned(r#""C:\Program Files\My Tools\grids.exe" "%V""#, exe));
        // what Explorer passes after %V is filled in, split by Windows' own rules, then cleaned and resolved
        let run = |v: &str| menu_args(split(&ctx_command(exe).replace("%V", v)).into_iter().skip(1).collect());
        assert_eq!(run(r"D:\"), [FOLDER_FLAG, r"D:\"]);
        assert_eq!(run(r"C:\Users\Public"), [FOLDER_FLAG, r"C:\Users\Public"]);
        assert_eq!(run(r"\\srv\share\a b"), [FOLDER_FLAG, r"\\srv\share\a b"]);
        assert_eq!(resolve(run(r"C:\Users\Public")[1].clone()), r"C:\Users\Public");
        assert_eq!(resolve(run(r"C:\")[1].clone()), r"C:\");
        // only folder mode is touched
        assert_eq!(menu_args(vec![r"C:\x\.".into()]), [r"C:\x\."]);
    }

    #[test]
    fn explorer_menu_registry_round_trip() {
        // a scratch branch of HKCU, never the real Software\Classes
        let (root, base) = (r"Software\GridsTest", r"Software\GridsTest\Classes");
        let exe = r"C:\Tools Dir\grids.exe";
        unsafe {
            _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(root));
            assert!(!ctx_on_at(base, exe));
            assert!(set_ctx_at(base, exe, "Open in Grids", true));
            assert!(ctx_on_at(base, exe) && !ctx_on_at(base, r"D:\other\grids.exe"));
            for k in CTX_KEYS {
                let key = format!(r"{base}\{k}");
                assert_eq!(reg_text(&key, None).as_deref(), Some("Open in Grids"));
                assert_eq!(reg_text(&key, Some("Icon")).as_deref(), Some(r#""C:\Tools Dir\grids.exe",0"#));
                assert_eq!(reg_text(&format!(r"{key}\command"), None), Some(ctx_command(exe)));
            }
            // moved exe: the marked keys are rewritten in place
            assert!(set_ctx_at(base, r"D:\new\grids.exe", "Grids에서 열기", true));
            assert!(ctx_on_at(base, r"D:\new\grids.exe") && !ctx_on_at(base, exe));
            assert!(set_ctx_at(base, exe, "x", false));
            assert!(CTX_KEYS.iter().all(|k| !reg_has(&format!(r"{base}\{k}"))));
            assert!(reg_has(&format!(r"{base}\Directory\shell"))); // only the Grids verbs go
            // someone else's "Grids" verb (no mark): neither taken over nor deleted
            let foreign = format!(r"{base}\{}", CTX_KEYS[2]);
            assert!(reg_put(&foreign, None, "theirs"));
            assert!(!set_ctx_at(base, exe, "Open in Grids", true));
            assert!(!reg_has(&format!(r"{base}\{}", CTX_KEYS[0])));
            assert!(set_ctx_at(base, exe, "x", false));
            assert_eq!(reg_text(&foreign, None).as_deref(), Some("theirs"));
            // same command but no mark: not "on" (off could not delete it either)
            for k in CTX_KEYS {
                assert!(reg_put(&format!(r"{base}\{k}\command"), None, &ctx_command(exe)));
            }
            assert!(!ctx_on_at(base, exe));
            _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(root));
        }
    }

    #[test]
    fn entries_follow_a_moved_grids() {
        let (root, base) = (r"Software\GridsTestMove", r"Software\GridsTestMove\Classes");
        let (old, new, third) = (r"C:\Users\Kim\Downloads\grids.exe", r"C:\Apps\Grids\grids.exe", r"D:\usb\grids.exe");
        unsafe {
            _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(root));
            // nothing on: nothing turned on
            assert_eq!(follow_at(base, old, new), Vec::<usize>::new());
            assert!(!ctx_on_at(base, new) && !default_on_at(base) && !wine_on_at(base) && !assoc_on_at(base, new));
            // another copy's stay its own
            assert!(set_default_at(base, third, "x", true) && set_wine_at(base, third, true) && set_assoc_at(base, third, "x", true));
            assert_eq!(follow_at(base, old, new), Vec::<usize>::new());
            let wine = || reg_text(&format!(r"{base}\{WINE_KEY}\command"), None);
            assert!(ctx_on_at(base, third) && assoc_on_at(base, third));
            assert_eq!(wine().as_deref().and_then(command_exe), Some(third));
            // the old exe's all go along, folder opening still on
            assert!(set_default_at(base, old, "x", true) && set_wine_at(base, old, true) && set_assoc_at(base, old, "x", true));
            assert_eq!(follow_at(base, old, new), Vec::<usize>::new());
            assert!(ctx_on_at(base, new) && default_on_at(base) && assoc_on_at(base, new));
            assert_eq!(wine().as_deref().and_then(command_exe), Some(new));
            // the right-click menu alone: folders are not taken over with it
            assert!(set_default_at(base, old, "x", false) && set_ctx_at(base, old, "x", true));
            assert_eq!(follow_at(base, old, new), Vec::<usize>::new());
            assert!(ctx_on_at(base, new) && !default_on_at(base));
            _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(root));
        }
    }

    #[test]
    fn session_files_open_with_grids() {
        // the command: one quoted argument, read back as a lone session file to load (not folder mode)
        let exe = r"C:\Tools Dir\grids.exe";
        assert_eq!(session_command(exe), r#""C:\Tools Dir\grids.exe" "%1""#);
        let args = split(&session_command(exe).replace("%1", r"D:\My Sessions\work.grids"));
        assert_eq!(session_arg(&args[1..]), Some(r"D:\My Sessions\work.grids"));
        assert_eq!(command_exe(&session_command(exe)), Some(exe));
        // ownership: case and spaces around do not matter, another path or a missing quote does
        assert!(assoc_owned(&session_command(exe), exe) && assoc_owned(r#"  "c:\tools dir\GRIDS.EXE" "%1" "#, exe));
        assert!(!assoc_owned(&session_command(r"D:\x\grids.exe"), exe) && !assoc_owned(r#"C:\Tools Dir\grids.exe "%1""#, exe));
        assert!(!assoc_owned(&ctx_command(exe), exe));
        // .grids' (Default): taken only when empty or Grids' own
        assert!(ext_default_free(None) && ext_default_free(Some("")) && ext_default_free(Some(" ")) && ext_default_free(Some("grids.session")));
        assert!(!ext_default_free(Some("txtfile")) && !ext_default_free(Some("Grids.Session.2")));
        // Windows' own choice: another app unless it is Grids' ProgID or this exe as an application
        assert!(!user_choice_other(None, "grids.exe") && !user_choice_other(Some(""), "grids.exe"));
        assert!(!user_choice_other(Some("Grids.Session"), "grids.exe") && !user_choice_other(Some(r"applications\GRIDS.exe"), "grids.exe"));
        assert!(user_choice_other(Some(r"Applications\notepad.exe"), "grids.exe") && user_choice_other(Some("txtfile"), "grids.exe"));
        assert!(user_choice_other(Some(r"Applications\grids.exe"), "grids-1.4.exe")); // another copy's name
        // a layout line makes a session; an empty file or another program's .qdr does not
        assert!(looks_like_session("cols=2,2\n") && looks_like_session("\u{feff}win=0,0,1,1,0\ngrid=2,2") && looks_like_session("p0=C:\\\r\ncols=1"));
        assert!(!looks_like_session("") && !looks_like_session("[Settings]\nQDir=1") && !looks_like_session("xcols=2") && !looks_like_session("cols"));
        // the registry: a scratch branch of HKCU, never the real Software\Classes
        let (root, base) = (r"Software\GridsTestAssoc", r"Software\GridsTestAssoc\Classes");
        let (pk, ek) = (format!(r"{base}\{ASSOC_PROGID}"), format!(r"{base}\{ASSOC_EXT}"));
        unsafe {
            let fresh = || _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(root));
            fresh();
            assert!(!assoc_on_at(base, exe));
            assert!(set_assoc_at(base, exe, "Grids session", true));
            assert!(assoc_on_at(base, exe) && !assoc_on_at(base, r"D:\other\grids.exe"));
            assert_eq!(reg_text(&pk, None).as_deref(), Some("Grids session"));
            assert_eq!(reg_text(&format!(r"{pk}\DefaultIcon"), None).as_deref(), Some(r#""C:\Tools Dir\grids.exe",0"#));
            assert_eq!(reg_text(&ek, None).as_deref(), Some(ASSOC_PROGID));
            // moved exe: rewritten in place
            assert!(set_assoc_at(base, r"D:\new\grids.exe", "Grids 세션", true));
            assert!(assoc_on_at(base, r"D:\new\grids.exe") && !assoc_on_at(base, exe));
            assert!(set_assoc_at(base, exe, "x", false));
            assert!(!reg_has(&pk) && reg_text(&ek, None).is_none() && reg_text(&format!(r"{ek}\OpenWithProgids"), Some(ASSOC_PROGID)).is_none());
            // another program's .grids: its (Default) and its own OpenWithProgids entry stay, Grids is only added beside
            assert!(reg_put(&ek, None, "Other.Thing") && reg_put(&format!(r"{ek}\OpenWithProgids"), Some("Other.Thing"), ""));
            assert!(set_assoc_at(base, exe, "Grids session", true) && assoc_on_at(base, exe));
            assert_eq!(reg_text(&ek, None).as_deref(), Some("Other.Thing"));
            assert!(set_assoc_at(base, exe, "x", false) && !reg_has(&pk));
            assert_eq!(reg_text(&ek, None).as_deref(), Some("Other.Thing"));
            assert!(reg_text(&format!(r"{ek}\OpenWithProgids"), Some("Other.Thing")).is_some());
            // a Grids.Session without the mark is someone else's: not taken, not deleted
            assert!(reg_put(&pk, None, "theirs"));
            assert!(!set_assoc_at(base, exe, "Grids session", true));
            assert!(set_assoc_at(base, exe, "x", false));
            assert_eq!(reg_text(&pk, None).as_deref(), Some("theirs"));
            assert_eq!(reg_text(&ek, None).as_deref(), Some("Other.Thing"));
            fresh();
        }
    }

    #[test]
    fn folders_open_in_grids_round_trip() {
        assert!(default_free(None) && default_free(Some("")) && default_free(Some("none")) && default_free(Some("grids")));
        assert!(!default_free(Some("Opus")) && !default_free(Some("open")));
        assert_eq!(command_exe(&ctx_command(r"C:\Tools Dir\grids.exe")), Some(r"C:\Tools Dir\grids.exe"));
        assert_eq!(command_exe(r#"  "D:\g.exe" x"#), Some(r"D:\g.exe"));
        assert_eq!(command_exe(r"D:\g.exe x"), None);
        assert_eq!(command_exe(r#""""#), None);
        // a scratch branch of HKCU, never the real Software\Classes
        let (root, base) = (r"Software\GridsTestDef", r"Software\GridsTestDef\Classes");
        let exe = r"C:\Tools Dir\grids.exe";
        let (dir, drive) = (format!(r"{base}\{}", DEF_KEYS[0]), format!(r"{base}\{}", DEF_KEYS[1]));
        unsafe {
            let fresh = || _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(root));
            fresh();
            // nothing there before (the usual HKCU): on, then off leaves no (Default) and no record
            assert!(!default_on_at(base));
            assert!(set_default_at(base, exe, "Open in Grids", true));
            assert!(default_on_at(base) && ctx_on_at(base, exe)); // the verb the default names is there
            for k in [&dir, &drive] {
                assert_eq!(reg_text(k, None).as_deref(), Some(DEF_VERB));
                assert_eq!(reg_text(k, Some(DEF_PREV)).as_deref(), Some(""));
            }
            assert!(set_default_at(base, exe, "Open in Grids", true)); // twice: the first record stays
            assert_eq!(reg_text(&dir, Some(DEF_PREV)).as_deref(), Some(""));
            assert!(set_default_at(base, exe, "x", false));
            assert!(!default_on_at(base));
            for k in [&dir, &drive] {
                assert!(reg_has(k)); // the shell key itself stays: other verbs live in it
                assert_eq!(reg_text(k, None), None);
                assert_eq!(reg_text(k, Some(DEF_PREV)), None);
            }
            assert!(ctx_on_at(base, exe)); // the right-click item stays until it is turned off itself
            // a value that was there ("none") comes back as it was
            fresh();
            assert!(reg_put(&dir, None, "none"));
            assert!(set_default_at(base, exe, "Open in Grids", true));
            assert!(set_default_at(base, exe, "x", false));
            assert_eq!(reg_text(&dir, None).as_deref(), Some("none"));
            assert_eq!(reg_text(&drive, None), None);
            // another file manager is the default: nothing touched, not even the right-click item
            fresh();
            assert!(reg_put(&drive, None, "Opus"));
            assert!(!set_default_at(base, exe, "Open in Grids", true));
            assert_eq!(reg_text(&drive, None).as_deref(), Some("Opus"));
            assert_eq!(reg_text(&dir, None), None);
            assert!(!reg_has(&format!(r"{base}\{}", CTX_KEYS[0])));
            // changed by another program while on: off leaves its choice and drops only the record
            fresh();
            assert!(set_default_at(base, exe, "Open in Grids", true));
            assert!(reg_put(&drive, None, "Opus"));
            assert!(set_default_at(base, exe, "x", false));
            assert_eq!(reg_text(&drive, None).as_deref(), Some("Opus"));
            assert_eq!(reg_text(&drive, Some(DEF_PREV)), None);
            assert_eq!(reg_text(&dir, None), None);
            // half done (the second key can't be written: a name over 255 characters): the first is given back
            fresh();
            assert!(reg_put(&dir, None, "none"));
            let bad = format!(r"{base}\{}", "x".repeat(300));
            assert!(!def_take_all(&[dir.clone(), bad]));
            assert_eq!(reg_text(&dir, None).as_deref(), Some("none"));
            assert_eq!(reg_text(&dir, Some(DEF_PREV)), None);
            // Grids moved and its verbs can't be written again (another "Grids" verb took one key): folders go back
            fresh();
            assert!(set_default_at(base, exe, "Open in Grids", true));
            let theirs = format!(r"{base}\{}", CTX_KEYS[1]);
            _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(theirs.as_str()));
            assert!(reg_put(&theirs, None, "theirs"));
            assert_eq!(repair_default_at(base, r"D:\new\grids.exe", "Open in Grids", |_| false), Some(false));
            assert!(!default_on_at(base) && reg_text(&dir, None).is_none());
            assert_eq!(reg_text(&theirs, None).as_deref(), Some("theirs"));
            fresh();
            assert!(set_default_at(base, exe, "Open in Grids", true));
            // Grids moved: the start rewrites the verbs for the new exe; a copy that still works is left alone
            let moved = r"D:\new\grids.exe";
            assert_eq!(repair_default_at(base, moved, "Open in Grids", |p| p == exe), None);
            assert!(ctx_on_at(base, exe));
            assert_eq!(repair_default_at(base, moved, "Open in Grids", |p| p == moved), Some(true));
            assert!(ctx_on_at(base, moved) && default_on_at(base));
            // a verb gone while the default still names it: written again
            _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(format!(r"{base}\{}", CTX_KEYS[2]).as_str()));
            assert_eq!(repair_default_at(base, moved, "Open in Grids", |_| true), Some(true));
            assert!(ctx_on_at(base, moved));
            // not on: nothing to repair
            assert!(set_default_at(base, moved, "x", false));
            assert_eq!(repair_default_at(base, exe, "Open in Grids", |_| false), None);
            assert!(ctx_on_at(base, moved));
            fresh();
        }
    }

    #[test]
    fn win_e_round_trip() {
        // a scratch branch of HKCU, never the real Software\Classes
        let (root, base) = (r"Software\GridsTestWinE", r"Software\GridsTestWinE\Classes");
        let (exe, moved) = (r"C:\Tools Dir\grids.exe", r"D:\new\grids.exe");
        let (key, cmd) = (format!(r"{base}\{WINE_KEY}"), format!(r"{base}\{WINE_KEY}\command"));
        unsafe {
            let fresh = || _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(root));
            fresh();
            assert!(!wine_on_at(base));
            assert!(set_wine_at(base, exe, true));
            assert!(wine_on_at(base));
            assert_eq!(reg_text(&cmd, None).as_deref(), Some(r#""C:\Tools Dir\grids.exe""#)); // no %1: Grids just comes forward
            assert_eq!(reg_text(&cmd, Some("DelegateExecute")).as_deref(), Some("")); // HKLM's (Explorer) not used
            assert!(set_wine_at(base, exe, false));
            assert!(!wine_on_at(base) && !reg_has(&key));
            assert!(set_wine_at(base, exe, false)); // off twice: nothing of Grids' left, fine
            // Grids moved: the start points it at the new exe; a copy that still works is left alone; not on: nothing
            assert!(set_wine_at(base, exe, true));
            assert_eq!(repair_wine_at(base, moved, |p| p == exe), None);
            assert_eq!(repair_wine_at(base, moved, |p| p == moved), Some(true));
            assert_eq!(command_exe(&reg_text(&cmd, None).unwrap()), Some(moved));
            // ticked after the move while the old exe is still there: still turned off (the mark decides)
            assert!(set_wine_at(base, exe, false) && !reg_has(&key));
            assert_eq!(repair_wine_at(base, moved, |_| false), None);
            // another file manager's command: on refuses, off keeps it, repair leaves it
            fresh();
            assert!(reg_put(&cmd, None, r#""C:\Opus\dopus.exe""#));
            assert!(!set_wine_at(base, exe, true));
            assert!(set_wine_at(base, exe, false));
            assert_eq!(repair_wine_at(base, exe, |_| false), None);
            assert_eq!(reg_text(&cmd, None).as_deref(), Some(r#""C:\Opus\dopus.exe""#));
            assert!(!wine_on_at(base));
            fresh();
        }
    }

    #[test]
    fn winmerge_command_line() {
        assert_eq!(quote_arg(r"C:\a b\x.txt"), r#""C:\a b\x.txt""#);
        assert_eq!(quote_arg(r"C:\"), r#""C:\\""#);
        assert_eq!(quote_arg(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote_arg(r#"a\"b"#), r#""a\\\"b""#);
        assert_eq!(winmerge_args(r"C:\", r"D:\x y", true), r#"/e /u /r "C:\\" "D:\x y""#);
        assert_eq!(winmerge_args("a.txt", "b.txt", false), r#"/e /u "a.txt" "b.txt""#);
        assert!(is_shell_pick(ID_INUSE) && is_shell_pick(ID_HASH) && is_shell_pick(ID_WM_PANE + 15) && !is_shell_pick(ID_WM_PANE + 16) && !is_shell_pick(301));
    }
}
