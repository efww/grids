use crate::*;
use windows::Win32::System::Memory::GlobalSize;
use windows::Win32::System::SystemServices::SFGAO_FILESYSTEM;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Controls::{HDN_DIVIDERDBLCLICKW, HDN_ENDTRACKW, HDN_ITEMCHANGEDW, LVM_DELETECOLUMN, LVM_GETVIEW, LVM_INSERTCOLUMNW, LV_VIEW_DETAILS, LV_VIEW_LIST};
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;

// ---------- navigation ----------

pub(crate) unsafe fn navigate(i: usize, path: &str) -> bool {
    try_nav(i, path).is_ok()
}

pub(crate) unsafe fn try_nav(i: usize, path: &str) -> Result<()> {
    let eb = eb_of(i).ok_or_else(|| Error::from(E_FAIL))?;
    let mut pidl = std::ptr::null_mut();
    SHParseDisplayName(&HSTRING::from(path), None, &mut pidl, 0, None)?;
    let r = eb.BrowseToIDList(pidl, SBSP_ABSOLUTE);
    CoTaskMemFree(Some(pidl as _));
    r
}

// The shell's answer for a path that isn't there; denied, offline or not ready are something else.
pub(crate) fn gone(code: HRESULT) -> bool {
    code == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0) || code == HRESULT::from_win32(ERROR_PATH_NOT_FOUND.0)
}

// Nearest folder above `path` that still exists. Stops at anything but "not found" (denied, a file).
pub(crate) fn near_dir(path: &str, probe: impl Fn(&Path) -> std::io::Result<bool>) -> Option<String> {
    for p in Path::new(path).ancestors().skip(1) {
        match probe(p) {
            Ok(true) => return Some(p.display().to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return None,
        }
    }
    None
}

#[derive(Clone, Copy)]
pub(crate) enum Nav {
    Pending,
    Complete,
    Failed,
}

// A pane's recovery (missing folder, parent being opened) through its navigation events. Returns the missing
// folder once the parent has opened; another navigation starting, or the parent failing, drops it quietly.
pub(crate) fn rec_step(rec: &mut Option<(String, String)>, ev: Nav, path: &str) -> Option<String> {
    let hit = rec.as_ref().is_some_and(|(_, t)| same_dir(t, path));
    match ev {
        Nav::Pending if !hit => *rec = None,
        Nav::Failed if hit => *rec = None,
        Nav::Complete => return rec.take().filter(|_| hit).map(|(m, _)| m),
        _ => {}
    }
    None
}

// Like Total Commander / XYplorer: a local folder that no longer exists opens its nearest existing parent,
// and the status line says so once that has opened (on_nav). Anything else fails as navigate() does.
// ponytail: local drives only, so the parent probe never blocks; shares would need a worker thread.
pub(crate) unsafe fn go_near(i: usize, path: &str) -> bool {
    let Err(e) = try_nav(i, path) else { return true };
    if !gone(e.code()) || drive_locked(path) {
        return false;
    }
    // a confirmed missing folder leaves the recent list, and the pane's move away doesn't put it back (visit)
    app(|a| {
        a.s.recent.retain(|r| !same_dir(r, path));
        if same_dir(&a.s.paths[i], path) {
            a.s.paths[i].clear();
        }
    });
    let local = path.get(1..3) == Some(":\\") && matches!(GetDriveTypeW(&HSTRING::from(&path[..3])), 2 | 3); // DRIVE_REMOVABLE, DRIVE_FIXED
    if !local {
        return false;
    }
    let Some(up) = near_dir(path, |p| std::fs::metadata(p).map(|m| m.is_dir())) else { return false };
    browse_marked(i, &up, path, false)
}

// Opens `to` in pane i with a mark (the folder it stands in for, `to`'s parsing name) on the pane: its `recover`,
// or its `follow` for a renamed folder. on_nav acts on it once `to` has opened; another navigation drops it.
pub(crate) unsafe fn browse_marked(i: usize, to: &str, from: &str, follow: bool) -> bool {
    let Some(eb) = eb_of(i) else { return false };
    let mut pidl = std::ptr::null_mut();
    if SHParseDisplayName(&HSTRING::from(to), None, &mut pidl, 0, None).is_err() {
        return false;
    }
    let target = name(pidl, SIGDN_DESKTOPABSOLUTEPARSING);
    // set before browsing: a pane's first navigation completes inside BrowseToIDList
    let rec = |set: bool| {
        app(|a| {
            if let Some(p) = a.panes[i].as_mut() {
                let m = if follow { &mut p.follow } else { &mut p.recover };
                if set {
                    *m = Some((from.to_string(), target.clone()));
                } else if m.as_ref().is_some_and(|(_, t)| *t == target) {
                    *m = None;
                }
            }
        })
    };
    rec(true);
    let ok = eb.BrowseToIDList(pidl, SBSP_ABSOLUTE).is_ok();
    if !ok {
        rec(false);
    }
    CoTaskMemFree(Some(pidl as _));
    ok
}

// "Not found: … · opened …" for 8 s; more recoveries while it shows merge into one count.
pub(crate) fn gone_note(a: &mut App, missing: &str, opened: &str) {
    let showing = note_showing(a, Instant::now());
    a.lost = lost_next(a.lost, showing);
    let text = gone_text(KO.load(Ordering::Relaxed), a.lost, missing, opened);
    a.note = Some((text, Instant::now() + Duration::from_secs(8)));
}

// The count after one more missing folder: added to the last one while its note still shows, else a fresh 1.
pub(crate) fn lost_next(lost: usize, showing: bool) -> usize {
    if lost > 0 && showing { lost + 1 } else { 1 }
}

pub(crate) fn gone_text(ko: bool, n: usize, missing: &str, opened: &str) -> String {
    match (ko, n) {
        (false, 1) => format!("Not found: {missing} · opened {opened}"),
        (true, 1) => format!("없는 폴더: {missing} · {opened} 엶"),
        (false, n) => format!("{n} saved folders were missing · opened the nearest parent folders"),
        (true, n) => format!("저장된 폴더 {n}개가 없어 가장 가까운 상위 폴더를 엶"),
    }
}

// ---------- folders renamed or removed elsewhere ----------
// Like an Explorer window (and Total Commander / XYplorer for a removal): a pane inside a folder another pane,
// Explorer or any shell app renamed opens its new name; one inside a removed folder opens the nearest parent.
// The notification only queues; TIMER_SHELL looks at the disk once, after a short pause, for the whole batch.
// ponytail: local fixed drives only (no blocking probe); renames that bypass the shell aren't seen. A drive letter
// that goes away (USB pulled) is drives_changed's.

pub(crate) const WM_SHELL_CHANGE: u32 = WM_APP + 51; // wParam = notification handle, lParam = process id (SHCNRF_NewDelivery)
pub(crate) const TIMER_SHELL: usize = 1160; // on main: the queued changes are looked at
static SHELL_REG: AtomicU32 = AtomicU32::new(0); // SHChangeNotifyRegister id, 0 = none

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Change {
    Renamed(String, String), // old, new
    Removed(String),         // also a move into the Recycle Bin
}

#[derive(Debug, PartialEq)]
pub(crate) enum Follow {
    To(String),
    Gone,
}

// What follows `dir` in `path` when `path` is `dir` or inside it: whole names only, any case.
pub(crate) fn under<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    let rest = path.get(dir.len()..)?;
    let whole = rest.is_empty() || rest.starts_with('\\') || dir.ends_with('\\');
    (!dir.is_empty() && whole && path[..dir.len()].eq_ignore_ascii_case(dir)).then_some(rest)
}

// `path` with its leading `old` swapped for `new`; None when it isn't `old` or inside it (C:\a\bc is not in C:\a\b).
pub(crate) fn remap_dir(path: &str, old: &str, new: &str) -> Option<String> {
    under(path, old).map(|rest| format!("{new}{rest}"))
}

pub(crate) fn in_bin(path: &str) -> bool {
    let l = path.get(2..).unwrap_or("").to_ascii_lowercase();
    l == r"\$recycle.bin" || l.starts_with(r"\$recycle.bin\")
}

// Where `path` ends up after `changes` in order (a rename of a rename is followed through). None: untouched, or
// unclear: another folder took its place (path reused), or a removed one came back under a new name.
pub(crate) fn follow(path: &str, changes: &[Change]) -> Option<Follow> {
    let (mut cur, mut gone) = (path.to_string(), false);
    for c in changes {
        match c {
            Change::Renamed(old, new) => {
                if under(&cur, new).is_some() && under(&cur, old).is_none() {
                    return None;
                }
                if let Some(p) = remap_dir(&cur, old, new) {
                    if gone {
                        return None;
                    }
                    cur = p;
                }
            }
            Change::Removed(old) => gone |= under(&cur, old).is_some(),
        }
    }
    if gone {
        Some(Follow::Gone)
    } else {
        (cur != path).then_some(Follow::To(cur))
    }
}

// `list` (recent folders, favourites) after `changes`: a folder renamed on disk (`on_disk`), or one inside it, takes
// its new name in place; a removed one stays (it may come back from the Recycle Bin). Names that end up the same,
// any case, keep only the first. The flag: at least one entry took a new name.
pub(crate) fn follow_list(list: &[String], changes: &[Change], on_disk: impl Fn(&str, &str) -> bool) -> (Vec<String>, bool) {
    let (mut out, mut moved) = (Vec::<String>::with_capacity(list.len()), false);
    for p in list {
        let p = match follow(p, changes) {
            Some(Follow::To(t)) if on_disk(p, &t) => {
                moved = true;
                t
            }
            _ => p.clone(),
        };
        if !out.iter().any(|s| s.eq_ignore_ascii_case(&p)) {
            out.push(p);
        }
    }
    (out, moved)
}

fn fixed_drive(path: &str) -> bool {
    path.get(1..3) == Some(":\\") && unsafe { GetDriveTypeW(&HSTRING::from(&path[..3])) } == 3 // DRIVE_FIXED
}

fn missing(path: &str) -> bool {
    std::fs::metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

// The rename really happened: `from` is gone and `to` is a folder; a change of case only shows in the name on disk.
fn moved_on_disk(from: &str, to: &str) -> bool {
    if !fixed_drive(from) {
        return false;
    }
    if from.eq_ignore_ascii_case(to) {
        return std::fs::canonicalize(to).is_ok_and(|c| c.to_str().and_then(|c| c.strip_prefix(r"\\?\")) == Some(to));
    }
    missing(from) && std::fs::metadata(to).is_ok_and(|m| m.is_dir())
}

pub(crate) unsafe fn watch_folders(h: HWND) {
    static DESKTOP: [u16; 2] = [0; 2]; // an empty ID list: the desktop, with every folder under it
    let e = SHChangeNotifyEntry { pidl: DESKTOP.as_ptr() as *mut ITEMIDLIST, fRecursive: true.into() };
    let ev = (SHCNE_RENAMEFOLDER.0 | SHCNE_RMDIR.0 | SHCNE_RENAMEITEM.0) as i32;
    SHELL_REG.store(SHChangeNotifyRegister(h, SHCNRF_ShellLevel | SHCNRF_NewDelivery, ev, WM_SHELL_CHANGE, 1, &e), Ordering::Relaxed);
}

pub(crate) unsafe fn unwatch_folders() {
    for reg in [&SHELL_REG, &BIN_REG] {
        let id = reg.swap(0, Ordering::Relaxed);
        if id != 0 {
            _ = SHChangeNotifyDeregister(id);
        }
    }
}

// The Recycle Bin's own changes (not its subfolders): the toolbar's bin button counts again 500 ms after the last
// one (bin_soon), so a big delete is counted once. Only a hint: activation and WM_DRIVES count it too.
pub(crate) const WM_BIN_CHANGE: u32 = WM_APP + 60; // wParam = notification handle, lParam = process id (SHCNRF_NewDelivery)
static BIN_REG: AtomicU32 = AtomicU32::new(0);

pub(crate) unsafe fn watch_bin(h: HWND) {
    let Ok(pidl) = SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT.0 as u32, None) else { return };
    let e = SHChangeNotifyEntry { pidl, fRecursive: false.into() };
    let ev = (SHCNE_CREATE.0 | SHCNE_DELETE.0 | SHCNE_UPDATEDIR.0 | SHCNE_UPDATEITEM.0 | SHCNE_UPDATEIMAGE.0) as i32;
    BIN_REG.store(SHChangeNotifyRegister(h, SHCNRF_ShellLevel | SHCNRF_NewDelivery, ev, WM_BIN_CHANGE, 1, &e), Ordering::Relaxed);
    // the ID list is kept for the life of the process (one, a few bytes): nothing to free while registered
}

// WM_BIN_CHANGE: the notification's shared memory is let go; what changed doesn't matter, the bin is counted again.
pub(crate) unsafe fn bin_change(wp: WPARAM, lp: LPARAM) {
    let mut pp: *mut *mut ITEMIDLIST = std::ptr::null_mut();
    let mut ev = 0i32;
    let lock = SHChangeNotification_Lock(HANDLE(wp.0 as _), lp.0 as u32, Some(&mut pp), Some(&mut ev));
    if !lock.is_invalid() {
        _ = SHChangeNotification_Unlock(lock);
    }
    bin_soon();
}

// ---------- a drag that moved files: what went where, and that Ctrl+Z undoes it ----------
// On one drive Windows moves a dropped file without a word, so a slip of the hand looks like a lost file (Gmail's
// "moved · Undo"). The shell's rename notices right after a drag (dragged_from) are gathered and told once.

struct Moved {
    name: String, // the first one's
    to: String,
    n: usize,
}

thread_local! {
    static MOVED: Cell<Option<Moved>> = const { Cell::new(None) };
}

const MOVED_CHECKED: usize = 256; // past this many the rest of the drag is only counted, its paths not read

// (name, folder it is in now) when `old` → `new` is what a drag out of `from` (None: the folder tree, folders only)
// did. Not a rename in place, nor anything in or out of the Recycle Bin.
fn drag_moved(from: Option<&str>, old: &str, new: &str, folder: bool) -> Option<(String, String)> {
    let ((was, _), (to, name)) = (split_file(old)?, split_file(new)?);
    let ours = from.map_or(folder, |f| same_dir(f, &was));
    (ours && !same_dir(&was, &to) && !in_bin(old) && !in_bin(new)).then_some((name, to))
}

unsafe fn moved_add(h: HWND, one: impl FnOnce() -> Option<(String, String)>) {
    let next = match MOVED.take() {
        Some(m) if m.n >= MOVED_CHECKED => Moved { n: m.n + 1, ..m },
        had => {
            let Some((name, to)) = one() else {
                MOVED.set(had);
                return;
            };
            match had {
                Some(m) if same_dir(&m.to, &to) => Moved { n: m.n + 1, ..m },
                _ => Moved { name, to, n: 1 },
            }
        }
    };
    MOVED.set(Some(next));
    SetTimer(Some(h), TIMER_MOVED, 500, None);
}

// TIMER_MOVED: no more for 0.5 s. Already taken back (Ctrl+Z at once): nothing said.
pub(crate) unsafe fn moved_tick(h: HWND) {
    _ = KillTimer(Some(h), TIMER_MOVED);
    let Some(m) = MOVED.take() else { return };
    if fixed_drive(&m.to) && missing(&format!("{}\\{}", m.to.trim_end_matches('\\'), m.name)) {
        return;
    }
    set_note(moved_text(&m.name, m.n, &m.to, KO.load(Ordering::Relaxed)));
}

pub(crate) fn moved_text(name: &str, n: usize, to: &str, ko: bool) -> String {
    let (name, to) = (mid_cut(name, 40), mid_cut(&place_label(to), 40));
    match (ko, n) {
        (true, 0 | 1) => format!("옮김: {name} → {to} · Ctrl+Z로 되돌리기"),
        (true, _) => format!("옮김: {name} 외 {}개 → {to} · Ctrl+Z로 되돌리기", n - 1),
        (false, 0 | 1) => format!("Moved: {name} → {to} · Ctrl+Z undoes"),
        (false, _) => format!("Moved: {name} and {} more → {to} · Ctrl+Z undoes", n - 1),
    }
}

// WM_SHELL_CHANGE: the two ID lists become paths (copied while locked), and a change that concerns a pane, a tab,
// the recent list, a favourite or an earlier queued change waits for TIMER_SHELL. No disk calls here.
pub(crate) unsafe fn shell_change(h: HWND, wp: WPARAM, lp: LPARAM) {
    let mut pp: *mut *mut ITEMIDLIST = std::ptr::null_mut();
    let mut ev = 0i32;
    let lock = SHChangeNotification_Lock(HANDLE(wp.0 as _), lp.0 as u32, Some(&mut pp), Some(&mut ev));
    if lock.is_invalid() {
        return;
    }
    let path = |k: usize| {
        let p = if pp.is_null() { std::ptr::null_mut() } else { *pp.add(k) };
        let mut buf = vec![0u16; 32768];
        if p.is_null() || !SHGetPathFromIDListEx(p, &mut buf, GPFIDL_DEFAULT).as_bool() {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)])
    };
    // a file: only for the note after a drag, else let go of unread
    if ev as u32 & SHCNE_RENAMEITEM.0 != 0 {
        if let Some(from) = dragged_from() {
            moved_add(h, || drag_moved(from.as_deref(), &path(0), &path(1), false));
        }
        _ = SHChangeNotification_Unlock(lock);
        return;
    }
    let change = if ev as u32 & SHCNE_RENAMEFOLDER.0 != 0 {
        let (old, new) = (path(0), path(1));
        if let Some(from) = dragged_from() {
            moved_add(h, || drag_moved(from.as_deref(), &old, &new, true));
        }
        // a new name that cannot be read (or one inside the Recycle Bin) counts as a removal: shell_tick still checks
        // that the pane's folder is really gone before it moves.
        if new.is_empty() || in_bin(&new) { Change::Removed(old) } else { Change::Renamed(old, new) }
    } else if ev as u32 & SHCNE_RMDIR.0 != 0 {
        Change::Removed(path(0))
    } else {
        Change::Removed(String::new())
    };
    _ = SHChangeNotification_Unlock(lock);
    let old = match &change {
        Change::Renamed(o, _) | Change::Removed(o) => o.clone(),
    };
    if old.len() < 4 || !is_fs(&old) {
        return;
    }
    let start = app(|a| {
        let s = &a.s;
        let ours = s.paths.iter().chain(s.tabs.iter().flatten()).chain(&s.recent).chain(&s.favs).any(|p| under(p, &old).is_some());
        let chained = a.shell_q.iter().any(|c| matches!(c, Change::Renamed(_, n) if under(n, &old).is_some() || under(&old, n).is_some()));
        if !(ours || chained) || a.shell_q.len() >= 256 {
            return false;
        }
        a.shell_q.push(change);
        a.shell_q.len() == 1
    });
    if start {
        SetTimer(Some(h), TIMER_SHELL, 300, None);
    }
}

// TIMER_SHELL: renames that really happened move tabs, the recent list and favourites along, and panes open the new
// name (on_nav confirms it and says so); a pane inside a removed folder opens its nearest parent (go_near).
pub(crate) unsafe fn shell_tick(h: HWND) {
    _ = KillTimer(Some(h), TIMER_SHELL);
    let (changes, paths, tabs, recent, favs, mut closed) = app(|a| {
        (std::mem::take(&mut a.shell_q), a.s.paths.clone(), a.s.tabs.clone(), a.s.recent.clone(), a.s.favs.clone(), a.closed.clone())
    });
    if changes.is_empty() {
        return;
    }
    let moved = |p: &String| match follow(p, &changes) {
        Some(Follow::To(t)) if moved_on_disk(p, &t) => t,
        _ => p.clone(),
    };
    let tabs: Vec<Vec<String>> = tabs.iter().map(|t| t.iter().map(moved).collect()).collect();
    closed.iter_mut().flat_map(Closed::paths_mut).for_each(|p| *p = moved(p));
    let (recent, _) = follow_list(&recent, &changes, moved_on_disk);
    // favourites change only when one took a new name: a case-only duplicate typed into grids.ini stays otherwise
    let favs = Some(follow_list(&favs, &changes, moved_on_disk)).filter(|f| f.1).map(|f| f.0);
    // written back from the same snapshot with no message in between, so an added or removed favourite isn't lost
    let fav_moved = favs.is_some();
    let (live, fewer, popup) = app(|a| {
        a.s.recent = recent;
        a.closed = closed;
        for (i, t) in tabs.into_iter().enumerate().take(a.s.tabs.len()) {
            a.s.tabs[i] = t;
        }
        let fewer = favs.as_ref().is_some_and(|f| f.len() < a.s.favs.len());
        if let Some(f) = favs {
            a.s.favs = f;
        }
        ((0..MAXP).filter(|&i| a.panes[i].is_some()).collect::<Vec<_>>(), fewer, a.fav_popup)
    });
    if fav_moved {
        // the ★ list, if open: fewer rows leave its row indexes and height stale, so it closes; else it repaints
        if !popup.0.is_null() {
            if fewer {
                app(|a| (a.fav_hot, a.fav_press) = (None, None));
                _ = SendMessageW(popup, WM_CLOSE, None, None);
            } else {
                _ = InvalidateRect(Some(popup), None, false);
            }
        }
        repaint_fav_buttons();
    }
    for i in live {
        let p = &paths[i];
        if is_fs(p) {
            match follow(p, &changes) {
                Some(Follow::To(t)) if moved_on_disk(p, &t) => _ = browse_marked(i, &t, p, true),
                Some(Follow::Gone) if fixed_drive(p) && missing(p) => {
                    if !go_near(i, p) {
                        app(|a| {
                            if a.s.paths[i].is_empty() {
                                a.s.paths[i] = p.clone(); // no parent opened: the pane keeps its folder
                            }
                        });
                    }
                }
                _ => {}
            }
        }
        if tabs_on() {
            repaint_tabs(i);
        }
    }
}

// "Followed renamed folder: name" for 5 s.
pub(crate) fn follow_note(a: &mut App, disp: &str) {
    a.note = Some((follow_text(KO.load(Ordering::Relaxed), disp), Instant::now() + Duration::from_secs(5)));
    a.lost = 0;
}

pub(crate) fn follow_text(ko: bool, disp: &str) -> String {
    let leaf = disp.trim_end_matches('\\').rsplit('\\').next().unwrap_or(disp);
    if ko { format!("폴더 이름이 바뀌어 따라감: {leaf}") } else { format!("Followed renamed folder: {leaf}") }
}

// Pending / Failed events of a pane with a recovery, a rename follow, a pulled drive's mark or a navigate-together hold;
// Complete goes through on_nav.
pub(crate) unsafe fn rec_event(i: usize, ev: Nav, pidl: *const ITEMIDLIST) {
    if app(|a| a.panes[i].as_ref().is_some_and(|p| p.recover.is_some() || p.follow.is_some() || p.unplugged.is_some() || p.lock_hold.is_some())) {
        let path = name(pidl, SIGDN_DESKTOPABSOLUTEPARSING);
        app(|a| {
            a.panes[i].as_mut().map(|p| {
                unplug_step(&mut p.unplugged, ev, &path);
                rec_step(&mut p.recover, ev, &path);
                rec_step(&mut p.lock_hold, ev, &path);
                rec_step(&mut p.follow, ev, &path)
            })
        });
    }
}

// ---------- drives that went or came back ----------
// Like Explorer closing its window on a pulled USB stick (Total Commander / Directory Opus move the panel away): a
// pane in a folder on a drive letter that went opens This PC, marked with that folder; when the letter comes back
// (removable or fixed only, the kinds go_near looks at) a pane still on This PC reopens it. Letters only
// (GetLogicalDrives): a letter that went is never looked at, so a cut network drive or subst can't block.
// ponytail: a card reader or CD drive keeps its letter with nothing in it, so it isn't seen here.

// A drive letter's bit (A = bit 0) for a path on it, any case: "E:\x", "e:". None for \\server, ::{GUID} and the like.
pub(crate) fn drive_bit(path: &str) -> Option<u32> {
    drive_letter(path).filter(|&(_, rest)| rest.is_empty() || rest.starts_with('\\')).map(|(c, _)| 1 << (c - b'A'))
}

// The panes a drive change moves: (to This PC: in a folder on a letter that `gone`, not marked yet; back home:
// marked with a folder on a letter now `back` and still on This PC, so a place the user picked meanwhile stays).
pub(crate) fn drive_moves(gone: u32, back: u32, paths: &[String], marks: &[Option<&str>]) -> (Vec<usize>, Vec<usize>) {
    let on = |p: &str, m: u32| drive_bit(p).is_some_and(|b| b & m != 0);
    let away = (0..paths.len().min(marks.len())).filter(|&i| marks[i].is_none() && on(&paths[i], gone)).collect();
    let home = (0..paths.len().min(marks.len())).filter(|&i| marks[i].is_some_and(|m| on(m, back)) && paths[i].eq_ignore_ascii_case(THIS_PC)).collect();
    (away, home)
}

// ---------- stepping off a drive being ejected ----------
// Windows won't eject a drive a pane shows ("in use"). Like Explorer and Total Commander, which close or move their
// window off it first, the panes on it open This PC (marked as for a pulled drive, so plugging it back in reopens
// their folders) before the drive menu's Eject runs, and when the notification area's "Safely Remove" or
// Explorer's Eject asks (DBT_DEVICEQUERYREMOVE on a handle Grids holds only while a pane shows a removable drive).

// The panes (by index) in a folder on drive letter `c`, any case: not \\server\E$, This PC or F:\E.
pub(crate) fn panes_on_drive(paths: &[String], c: u8) -> Vec<usize> {
    let bit = 1u32 << (c.to_ascii_uppercase().wrapping_sub(b'A') % 32);
    (0..paths.len()).filter(|&i| drive_bit(&paths[i]) == Some(bit)).collect()
}

// The removable drives (type 2) to watch for a removal query: those a pane shows. (to open, to close) against the
// letters watched now. Fixed drives never: a handle on an inner D: would block its format or chkdsk.
pub(crate) fn watch_plan(watched: &[u8], paths: &[String], drives: &[(u8, u32)]) -> (Vec<u8>, Vec<u8>) {
    let want: Vec<u8> = drives.iter().filter(|d| d.1 == 2 && !panes_on_drive(paths, d.0).is_empty()).map(|d| d.0).collect();
    let open = want.iter().filter(|c| !watched.contains(c)).copied().collect();
    let close = watched.iter().filter(|c| !want.contains(c)).copied().collect();
    (open, close)
}

// The held Eject runs once every pane moved off has reached This PC (Some(true)) or gone its own way (None: its mark
// dropped, or the pane closed), or after 2 s whatever they do.
pub(crate) fn eject_ready(marks: &[Option<bool>], waited: Duration) -> bool {
    waited >= Duration::from_secs(2) || marks.iter().all(|m| *m != Some(false))
}

// "Moved the pane on E: to This PC to eject the drive"; `asked`: the query came from outside (notification area,
// Explorer), answered before the panes moved, so that first try may still be refused.
pub(crate) fn eject_text(ko: bool, asked: bool, drive: &str, n: usize) -> String {
    let (en, k) = if n == 1 {
        ("Moved the pane on {d} to This PC to eject the drive", "꺼내기 위해 {d} 를 보던 패널을 내 PC로 옮김")
    } else {
        ("Moved {n} panes on {d} to This PC to eject the drive", "꺼내기 위해 {d} 를 보던 패널 {n}개를 내 PC로 옮김")
    };
    let more = if !asked {
        ""
    } else if ko {
        " · '사용 중'이라 거절되었으면 한 번 더 꺼내세요"
    } else {
        " · if Windows said it is in use, eject again"
    };
    format!("{}{more}", (if ko { k } else { en }).replace("{d}", drive).replace("{n}", &n.to_string()))
}

// Pane i (in folder `from` on a drive going away, or locked by BitLocker) opens This PC, marked with `from`: false if
// it couldn't.
pub(crate) unsafe fn step_off(i: usize, from: &str) -> bool {
    // set before browsing: the mark must be there for this navigation's own events
    app(|a| a.panes[i].as_mut().map(|p| p.unplugged = Some((from.to_string(), false))));
    let ok = navigate(i, THIS_PC);
    if !ok {
        app(|a| a.panes[i].as_mut().map(|p| p.unplugged = None));
    }
    ok
}

// ---------- folders not connected yet ----------
// Grids started (or a session loaded) before the VPN was up, the NAS awake or the USB stick in: as a browser started
// offline keeps its tabs' addresses, the pane waits on This PC with the pulled drive's mark, so the folder stays in
// grids.ini, and opens it once it is there: a share or mapped drive when net_tick's worker can read it (net_stamped),
// a USB, local or subst drive when its letter comes (drives_changed). A pane taken elsewhere meanwhile stays there.
// shortcut: a share that gives its folders no last write time never answers dir_stamp, so the pane only keeps the
// folder for the next start; needs another probe if one turns up.

/// Whether a folder that didn't open may only be out of reach for now: on a share, a mapped drive, or a drive letter
/// not there (`kind`: GetDriveTypeW's for its letter). Not a folder missing on a drive that is there, WSL's, a shell
/// place or a bare \\server.
pub(crate) fn waits_for(path: &str, kind: u32) -> bool {
    match drive_bit(path) {
        Some(_) => matches!(kind, 1 | 4), // DRIVE_NO_ROOT_DIR, DRIVE_REMOTE
        None => net_look(path),
    }
}

/// waits_for with the drive's kind as it is now (Windows' own table, not the network).
pub(crate) unsafe fn out_of_reach(path: &str) -> bool {
    let kind = drive_letter(path).map_or(0, |(c, _)| GetDriveTypeW(&HSTRING::from(format!("{}:\\", c as char))));
    waits_for(path, kind)
}

/// go_near for a folder out of reach a moment ago: still not there, it stays in the recent folders.
pub(crate) unsafe fn go_again(i: usize, path: &str) -> bool {
    let recent = app(|a| a.s.recent.clone());
    let ok = go_near(i, path);
    if !ok && out_of_reach(path) {
        app(|a| a.s.recent = recent);
    }
    ok
}

/// F5, the filter or a view switch reads pane i's folder again, which may raise a navigation's events: on This PC
/// that is no pick of the user's, so a mark there stays (unplug_step takes the next This PC as its own).
pub(crate) fn mark_reread(i: usize) {
    app(|a| a.panes[i].as_mut().and_then(|p| p.unplugged.as_mut()).map(|m| m.1 = false));
}

/// The marked folders of the panes on This PC, by pane: any mark, a pulled USB drive's too.
fn marked(a: &App) -> Vec<(usize, String)> {
    let on = |i: usize| a.s.paths.get(i).is_some_and(|p| p.eq_ignore_ascii_case(THIS_PC));
    a.panes.iter().enumerate().filter(|(i, _)| on(*i)).filter_map(|(i, p)| Some((i, p.as_ref()?.unplugged.as_ref()?.0.clone()))).collect()
}

/// The panes that wait for `dir`, readable now.
pub(crate) fn wait_hits(marked: &[(usize, String)], dir: &str) -> Vec<usize> {
    marked.iter().filter(|(_, p)| p.eq_ignore_ascii_case(dir)).map(|(i, _)| *i).collect()
}

/// "Not connected: … · reopens once connected" (5 s), one count for several panes. A warning on show (a safe start,
/// a crash last time) stays instead.
pub(crate) unsafe fn say_waiting(path: &str) {
    // every mark, not `marked`: a pane whose This PC is still opening has its old path or none (any other move drops the mark)
    let waits: Vec<String> = app(|a| a.panes.iter().flatten().filter_map(|p| Some(p.unplugged.as_ref()?.0.clone())).collect());
    let n = waits.iter().filter(|p| out_of_reach(p)).count();
    let text = offline_text(KO.load(Ordering::Relaxed), n, path);
    app(|a| {
        if !(note_showing(a, Instant::now()) && note_is_warn(a.note.as_ref(), a.note_warn)) {
            (a.note, a.lost) = (Some((text, Instant::now() + Duration::from_secs(5))), 0); // update_status shows it
        }
    });
}

pub(crate) fn offline_text(ko: bool, n: usize, path: &str) -> String {
    match (ko, n) {
        (false, 0 | 1) => format!("Not connected: {path} · reopens once connected"),
        (true, 0 | 1) => format!("연결 안 됨: {path} · 연결되면 다시 엽니다"),
        (false, n) => format!("{n} folders not connected · they reopen once connected"),
        (true, n) => format!("연결 안 된 폴더 {n}개 · 연결되면 다시 엽니다"),
    }
}

pub(crate) fn online_text(ko: bool, path: &str) -> String {
    let name = short_name(path);
    if ko { format!("연결되어 다시 엶: {name}") } else { format!("Connected · reopened {name}") }
}

/// `dir` can be read (net_stamped): the panes waiting for it on This PC open it. One that can't goes on waiting.
unsafe fn open_waiting(dir: &str) {
    for i in app(|a| wait_hits(&marked(a), dir)) {
        // looked at again as the mark is taken: opening pumps messages, and drives_changed may have been first
        let mark = app(|a| if wait_hits(&marked(a), dir).contains(&i) { a.panes[i].as_mut()?.unplugged.take() } else { None });
        let Some((p, _)) = mark else { continue };
        if go_again(i, &p) {
            set_note(online_text(KO.load(Ordering::Relaxed), &p));
            continue;
        }
        app(|a| {
            if a.s.paths[i].eq_ignore_ascii_case(THIS_PC) {
                a.panes[i].as_mut().map(|m| m.unplugged = Some((p, true)));
            }
        });
    }
}

// The folders of the live panes by index ("" for an empty slot).
pub(crate) fn live_paths(a: &App) -> Vec<String> {
    (0..a.panes.len()).map(|i| if a.panes[i].is_some() { a.s.paths.get(i).cloned().unwrap_or_default() } else { String::new() }).collect()
}

// Grids' own work that has drive `c`'s files open: a copy or move (COPYING counts them without their folders, and a
// batch rename's too, so any one counts), a checksum, a duplicate search (or for files another pane has), a folder size or usage being summed,
// a look for empty folders, junk files, split-up names, what the original lacks or moved (LOOKING, without its folder too).
fn drive_busy(c: u8) -> bool {
    if COPYING.load(Ordering::Relaxed) > 0 || LOOKING.load(Ordering::SeqCst) != 0 {
        return true;
    }
    let mut paths = hash_paths();
    paths.extend(size_summing());
    paths.extend(dupes_dirs());
    paths.extend(usage_summing());
    !panes_on_drive(&paths, c).is_empty()
}

// Drive `c` is about to be ejected: its panes step off to This PC, and a quick preview or '›' list reading it closes.
// The panes moved; a note says so. `asked`: from a removal query (see eject_text). Nothing moves while Grids' own
// work reads the drive (drive_busy): Windows refuses the eject as in use, and the panes stay where they are.
pub(crate) unsafe fn release_drive(c: u8, asked: bool) -> Vec<usize> {
    if drive_busy(c) {
        return Vec::new();
    }
    let found = found_path();
    let (on, paths, peek, kids) = app(|a| {
        let paths = live_paths(a);
        let on = panes_on_drive(&paths, c);
        let reads = match &found {
            Some(p) => !panes_on_drive(std::slice::from_ref(p), c).is_empty(),
            None => on.contains(&a.peek_pane),
        };
        let peek = (!a.peek.is_invalid() && reads).then_some(a.peek);
        let kids = a.kids.as_ref().is_some_and(|k| !panes_on_drive(std::slice::from_ref(&k.dir), c).is_empty());
        (on, paths, peek, kids)
    });
    if let Some(h) = peek {
        close_peek_all(h);
    }
    if kids {
        kids_cancel();
    }
    let moved: Vec<usize> = on.into_iter().filter(|&i| step_off(i, &paths[i])).collect();
    if !moved.is_empty() {
        let d = format!("{}:", c.to_ascii_uppercase() as char);
        set_note(eject_text(KO.load(Ordering::Relaxed), asked, &d, moved.len()));
    }
    moved
}

// A pulled drive's mark through the pane's navigation events: kept while its own This PC is opening (and once it
// has), dropped by anything else, including a later This PC (a session, the user's pick), which a drive coming
// back must not replace.
pub(crate) fn unplug_step(m: &mut Option<(String, bool)>, ev: Nav, path: &str) {
    let Some((_, reached)) = m.as_mut() else { return };
    let ours = !*reached && path.eq_ignore_ascii_case(THIS_PC);
    match ev {
        Nav::Complete if ours => *reached = true,
        Nav::Pending if ours => {}
        _ => *m = None,
    }
}

// "Drive E: was removed · moved to This PC" / "Drive E: is back · reopened its folder" (5 s); several panes, one count.
pub(crate) fn unplug_text(ko: bool, back: bool, drives: &str, n: usize) -> String {
    let (en, k) = match (back, n) {
        (false, 1) => ("Drive {drives} was removed · moved to This PC", "{drives} 드라이브가 빠져 내 PC로 옮김"),
        (false, _) => ("Drive {drives} was removed · moved {n} panes to This PC", "{drives} 드라이브가 빠져 패널 {n}개를 내 PC로 옮김"),
        (true, 1) => ("Drive {drives} is back · reopened its folder", "{drives} 드라이브가 돌아와 원래 폴더를 다시 엶"),
        (true, _) => ("Drive {drives} is back · reopened the folders of {n} panes", "{drives} 드라이브가 돌아와 패널 {n}개의 원래 폴더를 다시 엶"),
    };
    (if ko { k } else { en }).replace("{drives}", drives).replace("{n}", &n.to_string())
}

// unplug_text's "is back" for a drive BitLocker had locked.
pub(crate) fn unlocked_text(ko: bool, drives: &str, n: usize) -> String {
    let (en, k) = if n == 1 {
        ("Drive {drives} was unlocked · reopened its folder", "{drives} 드라이브의 잠금이 풀려 원래 폴더를 다시 엶")
    } else {
        ("Drive {drives} was unlocked · reopened the folders of {n} panes", "{drives} 드라이브의 잠금이 풀려 패널 {n}개의 원래 폴더를 다시 엶")
    };
    (if ko { k } else { en }).replace("{drives}", drives).replace("{n}", &n.to_string())
}

// "E:" or "E:, F:" for the letters of these paths, in order, each once.
fn drive_names<'a>(paths: impl Iterator<Item = &'a str>) -> String {
    let mask = paths.filter_map(drive_bit).fold(0, |m, b| m | b);
    mask_letters(mask).iter().map(|&c| format!("{}:", c as char)).collect::<Vec<_>>().join(", ")
}

// From refresh_drives, after the buttons came and went (also at the end of a drag or resize): `gone` letters, and
// `back` ones that are removable or fixed drives. `unlocked`: `back` never went, BitLocker had it locked (drive_unlocked).
pub(crate) unsafe fn drives_changed(gone: u32, back: u32, unlocked: bool) {
    let (away, home, paths) = app(|a| {
        let marks: Vec<Option<&str>> = a.panes.iter().map(|p| p.as_ref().and_then(|p| p.unplugged.as_ref()).map(|m| m.0.as_str())).collect();
        let paths = live_paths(a);
        let (away, home) = drive_moves(gone, back, &paths, &marks);
        (away, home, paths)
    });
    let moved: Vec<String> = away.into_iter().filter(|&i| step_off(i, &paths[i])).map(|i| paths[i].clone()).collect();
    if !moved.is_empty() {
        let text = unplug_text(KO.load(Ordering::Relaxed), false, &drive_names(moved.iter().map(String::as_str)), moved.len());
        app(|a| (a.note, a.lost) = (Some((text, Instant::now() + Duration::from_secs(5))), 0));
    }
    let homes: Vec<(usize, String)> = app(|a| home.iter().filter_map(|&i| Some((i, a.panes[i].as_mut()?.unplugged.take()?.0))).collect());
    if homes.is_empty() {
        return;
    }
    // said before opening: a folder deleted meanwhile opens its parent, and on_nav's "Not found" then replaces this
    let ko = KO.load(Ordering::Relaxed);
    let say = |drives: &str, n: usize| if unlocked { unlocked_text(ko, drives, n) } else { unplug_text(ko, true, drives, n) };
    let text = say(&drive_names(homes.iter().map(|h| h.1.as_str())), homes.len());
    app(|a| (a.note, a.lost) = (Some((text.clone(), Instant::now() + Duration::from_secs(5))), 0));
    let opened = |i: usize, p: &str| {
        let ok = go_near(i, p);
        if !ok && drive_locked(p) {
            // plugged back in locked by BitLocker: marked again, still on This PC, so unlocking it brings the folder back
            app(|a| a.panes[i].as_mut().map(|m| m.unplugged = Some((p.to_string(), true))));
        }
        ok
    };
    let back: Vec<&str> = homes.iter().filter(|(i, p)| opened(*i, p)).map(|h| h.1.as_str()).collect();
    // a drive not ready yet opens nothing: the pane stays on This PC quietly, and the note counts only what opened
    let now = (!back.is_empty()).then(|| say(&drive_names(back.iter().copied()), back.len()));
    app(|a| {
        if a.note.as_ref().is_some_and(|n| n.0 == text) {
            a.note = now.map(|t| (t, Instant::now() + Duration::from_secs(5)));
        }
    });
}

/// true when the browser accepted the move (false: no pane, or nothing to go back/forward/up to)
pub(crate) unsafe fn browse(i: usize, flags: u32) -> bool {
    let Some(eb) = eb_of(i) else { return false };
    let go = match flags {
        SBSP_NAVIGATEBACK => Go::Back,
        SBSP_NAVIGATEFORWARD => Go::Fwd,
        _ => Go::New,
    };
    // OnNavigationPending (raised inside BrowseToIDList) takes the kind from here; cleared once the call returns,
    // accepted or not, so a Pending that never came cannot hand a stale Back/Fwd to the next, unrelated move
    app(|a| a.panes.get_mut(i).and_then(|p| p.as_mut()).map(|p| p.going = Some(go)));
    let asked = Instant::now();
    let ok = eb.BrowseToIDList(std::ptr::null(), flags).is_ok();
    if !ok {
        load_end(i, Some(asked)); // a Pending raised for this refused move leaves no bar behind
        unhid_stays(i);
    }
    let fix = app(|a| {
        let p = a.panes.get_mut(i)?.as_mut()?;
        p.going = None;
        // refused: nothing that way after all, whatever was counted (the buttons follow)
        let was = p.dim();
        p.hist = p.hist.map(|(b, f)| hist_refused(b, f, go, ok));
        Some((p.hwnd, was, p.dim()))
    });
    if let Some((h, was, now)) = fix {
        redraw_nav(h, was, now);
    }
    ok
}

// ---------- faint ← / → / ↑ ----------
// Like Explorer, browsers and Finder, a pane's back / forward / up button with nowhere to go is drawn faint (draw.rs);
// clicking it still just does nothing. Grids counts the steps itself from its own events: every move goes through
// OnNavigationPending (kind from browse(), else a new folder) and OnNavigationComplete (on_nav).

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Go {
    New,
    Back,
    Fwd,
}

// Steps back and forward after a finished move; None = the pane's first folder.
pub(crate) fn hist_step(h: Option<(u32, u32)>, go: Go) -> (u32, u32) {
    match (h, go) {
        (None, _) => (0, 0),
        (Some((b, _)), Go::New) => (b + 1, 0),
        (Some((b, f)), Go::Back) => (b.saturating_sub(1), f + 1),
        (Some((b, f)), Go::Fwd) => (b + 1, f.saturating_sub(1)),
    }
}

// The counts after browse() asked to go back or forward: refused means none that way.
pub(crate) fn hist_refused(b: u32, f: u32, go: Go, ok: bool) -> (u32, u32) {
    match (go, ok) {
        (Go::Back, false) => (0, f),
        (Go::Fwd, false) => (b, 0),
        _ => (b, f),
    }
}

// Which of ←, →, ↑ to draw faint.
pub(crate) fn nav_dim(h: Option<(u32, u32)>, root: bool) -> [bool; 3] {
    let (b, f) = h.unwrap_or((0, 0));
    [b == 0, f == 0, root]
}

impl Pane {
    pub(crate) fn dim(&self) -> [bool; 3] {
        nav_dim(self.hist, self.root)
    }
}

pub(crate) fn nav_dim_of(pane: HWND, id: i32) -> bool {
    let k = [ID_BACK, ID_FWD, ID_UP].iter().position(|&x| x == id);
    k.is_some_and(|k| app(|a| a.panes.iter().flatten().find(|p| p.hwnd == pane).is_some_and(|p| p.dim()[k])))
}

unsafe fn redraw_nav(h: HWND, was: [bool; 3], now: [bool; 3]) {
    for (k, id) in [ID_BACK, ID_FWD, ID_UP].into_iter().enumerate() {
        if was[k] != now[k] {
            if let Ok(b) = GetDlgItem(Some(h), id) {
                _ = InvalidateRect(Some(b), None, false);
                a11y_say(b, &pane_button_speech(id, now[k], false, KO.load(Ordering::Relaxed)), true);
            }
        }
    }
}

// A finished move: its kind (taken at OnNavigationPending) applied to the counts; ↑ faint at the desktop (empty ID list).
unsafe fn nav_counted(i: usize, pidl: *const ITEMIDLIST) {
    let root = pidl.is_null() || (*pidl).mkid.cb == 0;
    let fix = app(|a| {
        let p = a.panes.get_mut(i)?.as_mut()?;
        let was = p.dim();
        p.hist = Some(hist_step(p.hist, p.moving.take().unwrap_or(Go::New)));
        p.root = root;
        Some((p.hwnd, was, p.dim()))
    });
    if let Some((h, was, now)) = fix {
        redraw_nav(h, was, now);
    }
}

pub(crate) unsafe fn browse_item(i: usize, si: &IShellItem) {
    let Some(eb) = eb_of(i) else { return };
    if let Ok(pidl) = SHGetIDListFromObject(si) {
        _ = eb.BrowseToIDList(pidl, SBSP_ABSOLUTE);
        CoTaskMemFree(Some(pidl as _));
    }
}

pub(crate) unsafe fn focus_view(i: usize) {
    if let Some(sv) = view_of::<IShellView>(i) {
        _ = sv.UIActivate(SVUIA_ACTIVATE_FOCUS.0 as u32);
        if let Ok(h) = sv.GetWindow() {
            _ = SetFocus(Some(h));
        }
    }
}

// Grids going to the back (another app, a popup, minimize): remember which of its controls had focus.
pub(crate) unsafe fn keep_focus(main: HWND) {
    let f = GetFocus();
    if IsChild(main, f).as_bool() {
        app(|a| a.focus_keep = f);
    }
}

// Coming back: focus where keep_focus left it if that is still the active pane's address / filter / list or the
// sidebar, else the active list. The edits keep their text, caret and selection (no EM_SETSEL).
pub(crate) unsafe fn restore_focus() {
    let (main, i, k, tree, th) = app(|a| (a.main, a.s.active, a.focus_keep, a.s.tree, a.tree_hwnd));
    let shown = app(|a| a.panes.get(i)?.as_ref().map(|p| p.hwnd)).is_some_and(|p| IsWindowVisible(p).as_bool());
    let within = |root: HWND| root == k || IsChild(root, k).as_bool();
    let ok = IsWindow(Some(k)).as_bool()
        && ((shown && (pane_ctl(i, ID_EDIT) == Some(k) || pane_ctl(i, ID_FILTER) == Some(k)))
            || view_of::<IShellView>(i).and_then(|sv| sv.GetWindow().ok()).is_some_and(within)
            || (tree && IsWindowVisible(th).as_bool() && within(th))
            // a toolbar button the keys were on (F6), still shown: the layout / load popup closing comes back there
            || (app(|a| a.tb_kbd) && IsWindowVisible(k).as_bool() && is_toolbar_button(k)));
    if ok {
        if pane_ctl(i, ID_EDIT) == Some(k) {
            _ = ShowWindow(k, SW_SHOWNA); // an idle address edit hides behind its crumbs; EN_SETFOCUS syncs it
        }
        _ = SetFocus(Some(k));
    } else {
        focus_view(i);
    }
    if GetFocus().is_invalid() {
        _ = SetFocus(Some(main)); // as before: keys reach Grids, not WM_SYSKEYDOWN
    }
}

pub(crate) unsafe fn focus_ctl(i: usize, id: i32) -> bool {
    if let Some(e) = pane_ctl(i, id) {
        _ = ShowWindow(e, SW_SHOWNA); // an idle address edit hides behind its crumbs
        _ = SetFocus(Some(e));
        SendMessageW(e, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
    }
    true
}

// Address bar input as (a path, a program and its arguments); either may be missing. Unpaired quotes: nothing.
pub(crate) fn addr_parts(raw: &str) -> Option<(Option<&str>, Option<(&str, &str)>)> {
    let quotes = raw.matches('"').count();
    if quotes % 2 == 1 {
        return None;
    }
    let path = match quotes {
        0 => Some(raw),
        2 if raw.len() > 1 && raw.starts_with('"') && raw.ends_with('"') => Some(&raw[1..raw.len() - 1]),
        _ => None,
    };
    let cmd = if let Some(q) = raw.strip_prefix('"') {
        let (prog, rest) = q.split_once('"')?;
        (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| (prog, rest.trim()))
    } else {
        let (prog, rest) = raw.split_once(char::is_whitespace).unwrap_or((raw, ""));
        (!prog.contains(['\\', '/', ':', '"'])).then(|| (prog, rest.trim()))
    };
    Some((path, cmd.filter(|(prog, _)| !prog.is_empty())))
}

// One reading of the address bar's text for Tab (cmd.exe's, PowerShell's name completion): the text keeps `keep`,
// then `head` (the folder part as typed), then a name in `dir` that starts with `partial`. `arg`: the last word of a
// command line (a name with a space is quoted); `quoted`: that word was typed after an opening quote.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TabTarget {
    pub(crate) keep: String,
    pub(crate) head: String,
    pub(crate) dir: String,
    pub(crate) partial: String,
    pub(crate) arg: bool,
    pub(crate) quoted: bool,
}

// `word` as (head, folder to list, partial): '\' or '/' parts it; a relative head is under `cur` (None: a shell
// place or no pane folder, so only an absolute one). Wildcards or a quote in the name: none.
fn tab_split(word: &str, cur: Option<&str>) -> Option<(String, String, String)> {
    let cut = word.rfind(['\\', '/']).map_or(0, |k| k + 1);
    let (head, partial) = word.split_at(cut);
    if partial.contains(['"', '*', '?']) {
        return None;
    }
    let dir = if head.is_empty() {
        cur?.to_string()
    } else if is_rel(head) {
        Path::new(cur?).join(head).to_string_lossy().into_owned()
    } else {
        head.to_string()
    };
    Some((head.to_string(), dir, partial.to_string()))
}

// The readings of `text` to try in turn, without touching the disk: the whole text as a path ("C:\Pro",
// "..\사진", "doc"), then the last word of a command line ("code READ", `code "My Fo`). Quotes are read here, not
// by addr_parts: an opening quote alone (still being typed) is fine.
pub(crate) fn complete_target(text: &str, cur: Option<&str>) -> Vec<TabTarget> {
    let mut out = Vec::new();
    if !text.contains('"') {
        if let Some((head, dir, partial)) = tab_split(text, cur) {
            out.push(TabTarget { keep: String::new(), head, dir, partial, arg: false, quoted: false });
        }
    }
    // the last word: after the last space outside quotes
    let (mut inq, mut start) = (false, 0);
    for (k, c) in text.char_indices() {
        if c == '"' {
            inq = !inq;
        } else if c.is_whitespace() && !inq {
            start = k + c.len_utf8();
        }
    }
    let word = &text[start..];
    let (quoted, w) = word.strip_prefix('"').map_or((false, word), |r| (true, r));
    if (start > 0 || quoted) && !w.contains('"') {
        if let Some((head, dir, partial)) = tab_split(w, cur) {
            out.push(TabTarget { keep: text[..start].to_string(), head, dir, partial, arg: true, quoted });
        }
    }
    out
}

// The names (with their attributes) that complete `partial`: its start, any case; hidden ones only when shown,
// hidden+system never (as the '›' list, kid_names). Folders first, each in Explorer's order ('2' before '10').
// (name, is a folder)
pub(crate) fn complete_pick(all: impl Iterator<Item = (String, u32)>, partial: &str, show_hidden: bool) -> Vec<(String, bool)> {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
    let (dir, hid, hs) = (FILE_ATTRIBUTE_DIRECTORY.0, FILE_ATTRIBUTE_HIDDEN.0, FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0);
    let low = partial.to_lowercase();
    let mut v: Vec<(HSTRING, bool)> = all
        .filter(|(n, a)| a & hs != hs && (show_hidden || a & hid == 0) && n.to_lowercase().starts_with(&low))
        .map(|(n, a)| (HSTRING::from(n), a & dir != 0))
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| unsafe { StrCmpLogicalW(&a.0, &b.0) }.cmp(&0)));
    v.into_iter().map(|(n, d)| (n.to_string_lossy(), d)).collect()
}

// The address bar's text with `name` filled in for `t`: a folder ends in '\' to go on typing; a command's argument
// with a space (or typed after a quote) is quoted, and then has no '\' before its closing quote (\" would escape it).
pub(crate) fn complete_fill(t: &TabTarget, name: &str, folder: bool) -> String {
    let body = format!("{}{name}", t.head);
    if t.arg && (t.quoted || body.contains(' ')) {
        format!("{}\"{body}\"", t.keep)
    } else {
        format!("{}{body}{}", t.keep, if folder { "\\" } else { "" })
    }
}

// Tab again: the next fill (Shift+Tab the one before), round from the last to the first.
pub(crate) fn tab_step(n: usize, len: usize, back: bool) -> usize {
    if back { (n + len - 1) % len } else { (n + 1) % len }
}

// The status line after a Tab: which of how many, and the name filled in.
pub(crate) fn tab_note(n: usize, len: usize, name: &str, ko: bool) -> String {
    match (len, ko) {
        (1, false) => format!("Tab · {name} · the only match"),
        (1, true) => format!("Tab · {name} · 맞는 항목은 이것 하나"),
        (_, false) => format!("Tab {}/{len} · {name} · Tab next, Shift+Tab back", n + 1),
        (_, true) => format!("Tab {}/{len} · {name} · Tab 다음 후보, Shift+Tab 이전 후보", n + 1),
    }
}

// The most entries a Tab looks at in one folder.
const TAB_SCAN: usize = 5000;
// A Tab's folder read still running (a share that doesn't answer): the next Tab warns at once, starts none.
static TAB_BUSY: AtomicBool = AtomicBool::new(false);
// Held by the folder read: clears TAB_BUSY however it ends, a panic too, so one bad read never stops every later Tab.
struct TabIdle;
impl Drop for TabIdle {
    fn drop(&mut self) {
        TAB_BUSY.store(false, Ordering::Release);
    }
}

// The first reading in `ts` with any match: (its index, the matches).
fn tab_list(ts: &[TabTarget], hidden: bool) -> Option<(usize, Vec<(String, bool)>)> {
    use std::os::windows::fs::MetadataExt;
    ts.iter().enumerate().find_map(|(k, t)| {
        let rd = std::fs::read_dir(&t.dir).ok()?;
        let mut cut = false;
        let named = until_err(rd, &mut cut).take(TAB_SCAN).filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), e.metadata().ok()?.file_attributes())));
        let v = complete_pick(named, &t.partial, hidden);
        (!v.is_empty()).then_some((k, v))
    })
}

// The address bar `e` gets `t`, the caret after it (no selection). Outside app(): SetWindowText sends messages.
unsafe fn addr_fill(e: HWND, t: &str) {
    let t = HSTRING::from(t);
    _ = SetWindowTextW(e, &t);
    SendMessageW(e, EM_SETSEL, Some(WPARAM(t.len())), Some(LPARAM(t.len() as isize)));
    SendMessageW(e, EM_SCROLLCARET, None, None);
}

// Tab / Shift+Tab (`back`) in pane i's address bar `e`: the name being typed is filled in from its folder, and Tab
// again steps through the other matches. Only with the caret (or a selection, Ctrl+L's) at the end; false: not
// done, the box keeps the key. The folder is read off the UI thread and waited for a second at most.
pub(crate) unsafe fn addr_complete(i: usize, e: HWND, back: bool) -> bool {
    if ime_finish(e) {
        return true; // a Korean syllable still being composed: this Tab only finishes it
    }
    let text = text_of(e);
    let (mut s, mut end) = (0u32, 0u32);
    SendMessageW(e, EM_GETSEL, Some(WPARAM(&mut s as *mut u32 as usize)), Some(LPARAM(&mut end as *mut u32 as isize)));
    if end as usize != text.encode_utf16().count() {
        return false;
    }
    let ko = KO.load(Ordering::Relaxed);
    // Tab again on the text it put there: only the shown fill moves on, the list stays where it is
    let again = app(|a| {
        let f = a.tab_fill.as_mut().filter(|f| f.edit == e && f.text == text)?;
        f.n = tab_step(f.n, f.fills.len(), back);
        f.text = f.fills[f.n].0.clone();
        Some((f.text.clone(), tab_note(f.n, f.fills.len(), &f.fills[f.n].1, ko)))
    });
    if let Some((t, note)) = again {
        addr_fill(e, &t);
        set_note(note);
        return true;
    }
    let cur = app(|a| a.s.paths[i].clone());
    let ts = complete_target(&text, is_fs(&cur).then_some(cur.as_str()));
    let said = ts.last().map(|t| t.partial.clone()).unwrap_or_else(|| text.trim().to_string());
    // nothing to fill: the name typed, or (Tab after a space in an empty folder) that the folder has none at all
    let none = || if said.is_empty() { fail(Fail::TabEmpty, "") } else { fail(Fail::TabNoMatch, &said) };
    if ts.is_empty() {
        none();
        return true;
    }
    if TAB_BUSY.swap(true, Ordering::AcqRel) {
        fail(Fail::TabSlow, "");
        return true;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let (job, hidden) = (ts.clone(), hidden());
    std::thread::spawn(move || {
        let _idle = TabIdle;
        _ = tx.send(tab_list(&job, hidden));
    });
    match rx.recv_timeout(Duration::from_secs(1)) {
        Err(_) => fail(Fail::TabSlow, ""),
        Ok(None) => none(),
        Ok(Some((k, found))) => {
            let n = if back { found.len() - 1 } else { 0 };
            let fills: Vec<(String, String)> = found.into_iter().map(|(name, d)| (complete_fill(&ts[k], &name, d), name)).collect();
            addr_fill(e, &fills[n].0);
            let note = tab_note(n, fills.len(), &fills[n].1, ko);
            app(|a| a.tab_fill = Some(TabFill { edit: e, text: fills[n].0.clone(), fills, n }));
            set_note(note);
        }
    }
    true
}

// The commands ↑ steps through from `typed` ("": all): those starting with it, any case, but not that very text.
pub(crate) fn cmd_match(hist: &[String], typed: &str) -> Vec<String> {
    let low = typed.to_lowercase();
    hist.iter().filter(|c| *c != typed && c.to_lowercase().starts_with(&low)).cloned().collect()
}

// ↑ (`older`) / ↓ on command `n` of `len`: the one to show, the oldest staying; None: back to the text typed.
pub(crate) fn cmd_step(n: usize, len: usize, older: bool) -> Option<usize> {
    if older { Some((n + 1).min(len - 1)) } else { n.checked_sub(1) }
}

// The status line after ↑ / ↓: which of how many (1 the newest).
pub(crate) fn cmd_note(n: usize, len: usize, ko: bool) -> String {
    let n = n + 1;
    if ko { format!("명령 기록 {n}/{len} · ↑ 이전, ↓ 다음, Enter 실행") } else { format!("Command history {n}/{len} · ↑ older, ↓ newer, Enter runs it") }
}

// An address bar's autocomplete list (SHAutoComplete's own top-level window) is open: ↑ / ↓ pick from it.
unsafe fn suggest_open() -> bool {
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == GetCurrentProcessId() && IsWindowVisible(h).as_bool() {
            let mut c = [0u16; 32];
            let n = GetClassNameW(h, &mut c) as usize;
            *(lp.0 as *mut bool) |= String::from_utf16_lossy(&c[..n]) == "Auto-Suggest Dropdown";
        }
        true.into()
    }
    let mut open = false;
    _ = EnumWindows(Some(each), LPARAM(&mut open as *mut bool as isize));
    open
}

// ↑ (`older`) / ↓ in pane i's address bar `e`: the commands run before, newest first; from a text typed there, only
// those starting with it. ↓ past the newest brings that text back. false: not done, the box keeps the key.
pub(crate) unsafe fn addr_hist(i: usize, e: HWND, older: bool) -> bool {
    if suggest_open() {
        return false;
    }
    if ime_finish(e) {
        return true; // a Korean syllable still being composed: this key only finishes it
    }
    let text = text_of(e);
    let (r, to) = match app(|a| a.recall.take()).filter(|r| r.edit == e && r.list[r.n] == text) {
        Some(r) => {
            let to = cmd_step(r.n, r.list.len(), older);
            (r, to)
        }
        None if !older => return false,
        None => {
            let list = app(|a| {
                let shown = a.panes[i].as_ref().is_some_and(|p| p.disp.trim() == text.trim());
                cmd_match(&a.s.cmd_hist, if shown { "" } else { text.trim() })
            });
            if list.is_empty() {
                set_note(tr("No earlier command", "이전 명령 없음").into());
                return true;
            }
            (CmdRecall { edit: e, typed: text, list, n: 0 }, Some(0))
        }
    };
    match to {
        Some(n) => {
            addr_fill(e, &r.list[n]);
            set_note(cmd_note(n, r.list.len(), KO.load(Ordering::Relaxed)));
            app(|a| a.recall = Some(CmdRecall { n, ..r }));
        }
        None => {
            addr_fill(e, &r.typed);
            app(|a| a.note = None); // "1/12" no longer holds
            update_status();
        }
    }
    true
}

// The filters ↑ steps through from `typed`: those starting with it; with one of the list still in the box, all the others.
pub(crate) fn filter_match(hist: &[String], typed: &str) -> Vec<String> {
    let used = hist.iter().any(|f| f == typed);
    cmd_match(hist, if used { "" } else { typed }).into_iter().filter(|f| f != typed).collect()
}

// The status line after ↑ in the filter: which of how many (1 the newest).
pub(crate) fn filter_note(n: usize, len: usize, ko: bool) -> String {
    let n = n + 1;
    if ko { format!("필터 기록 {n}/{len} · ↑ 이전, ↓ 목록으로") } else { format!("Filter history {n}/{len} · ↑ older, ↓ to the list") }
}

// ↑ in a pane's filter `e`: the filters used before, newest first; past the oldest, the text typed comes back. What it
// fills in applies as typing does (EN_CHANGE).
pub(crate) unsafe fn filter_hist(e: HWND) {
    if ime_finish(e) {
        return; // a Korean syllable still being composed: this key only finishes it
    }
    let text = text_of(e);
    let (r, n) = match app(|a| a.recall.take()).filter(|r| r.edit == e && r.list[r.n] == text) {
        Some(r) => {
            let n = r.n + 1;
            (r, n)
        }
        None => {
            let list = app(|a| filter_match(&a.s.filter_hist, text.trim()));
            if list.is_empty() {
                return set_note(tr("No earlier filter", "이전 필터 없음").into());
            }
            (CmdRecall { edit: e, typed: text, list, n: 0 }, 0)
        }
    };
    if n < r.list.len() {
        addr_fill(e, &r.list[n]);
        set_note(filter_note(n, r.list.len(), KO.load(Ordering::Relaxed)));
        app(|a| a.recall = Some(CmdRecall { n, ..r }));
    } else {
        addr_fill(e, &r.typed);
        app(|a| a.note = None); // "7/7" no longer holds
        update_status();
    }
}

// Pane i's filter was settled on (Enter, ↓, "same type"), not just typed on the way: into the filter history.
pub(crate) unsafe fn remember_filter(i: usize) {
    let Some(f) = pane_ctl(i, ID_FILTER) else { return };
    let text = text_of(f);
    app(|a| {
        a.recall = None; // the next ↑ starts from the new order
        remember_typed(&mut a.s.filter_hist, &text, FILTER_HIST);
    });
}

// The file names a bare command may be, as cmd.exe tries them: as typed when it has an extension, then with each of
// PATHEXT's.
fn prog_names(prog: &str, exts: &[String]) -> Vec<String> {
    let typed = prog.rsplit_once('.').is_some_and(|(s, e)| !s.is_empty() && !e.is_empty());
    typed.then(|| prog.to_string()).into_iter().chain(exts.iter().map(|e| format!("{prog}{e}"))).collect()
}

/// The first of `dirs` holding one of the names `prog` may be: its full path.
pub(crate) fn find_prog(prog: &str, dirs: &[String], exts: &[String], is_file: impl Fn(&Path) -> bool) -> Option<String> {
    let names = prog_names(prog, exts);
    dirs.iter().find_map(|d| names.iter().map(|n| Path::new(d).join(n)).find(|p| is_file(p))).map(|p| p.to_string_lossy().into_owned())
}

/// Where a bare command typed in the address bar is looked for: System32, Windows, then PATH's absolute folders.
/// Not the pane's folder, which ShellExecuteEx would otherwise search first (a PATH folder stays: it was put there).
pub(crate) fn prog_dirs(sys_root: &str, path_var: &str) -> Vec<String> {
    let root = sys_root.trim_end_matches('\\');
    let path = path_var.split(';').map(|p| p.trim().trim_matches('"').trim_end_matches('\\').to_string());
    let mut out: Vec<String> = Vec::new();
    for d in [format!(r"{root}\System32"), root.to_string()].into_iter().chain(path) {
        if !d.is_empty() && !is_rel(&d) && !out.iter().any(|o| o.eq_ignore_ascii_case(&d)) {
            out.push(d);
        }
    }
    out
}

pub(crate) fn path_exts(pathext: &str) -> Vec<String> {
    let v: Vec<String> = pathext.split(';').map(str::trim).filter(|e| e.len() > 1 && e.starts_with('.')).map(String::from).collect();
    if v.is_empty() { [".COM", ".EXE", ".BAT", ".CMD"].map(String::from).to_vec() } else { v }
}

/// What the address bar hands ShellExecuteEx for a typed command (cmd, wt, powershell, notepad ...): the full path
/// of the program found outside the pane's folder, so a same-named file planted there (cmd.bat, powershell.exe ...)
/// never runs instead. Found nowhere (an App Paths program such as chrome): the bare name as before, unless the
/// pane's folder holds a file it would match; then None, nothing runs. Opening a file there on purpose takes its
/// full name (cmd.exe), which the address bar opens as a file.
pub(crate) fn addr_program(prog: &str, cur: Option<&str>) -> Option<String> {
    let (dirs, exts) = prog_search();
    if let Some(full) = find_prog(prog, &dirs, &exts, prog_file) {
        return Some(full);
    }
    let planted = cur.is_some_and(|c| find_prog(prog, &[c.to_string()], &exts, prog_file).is_some());
    (!planted).then(|| prog.to_string())
}

// prog_dirs and path_exts from this process's environment.
fn prog_search() -> (Vec<String>, Vec<String>) {
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let root = Some(env("SystemRoot")).filter(|r| !r.is_empty()).unwrap_or_else(|| r"C:\Windows".into());
    (prog_dirs(&root, &env("PATH")), path_exts(&env("PATHEXT")))
}

// symlink_metadata: the Store's app aliases (wt.exe in WindowsApps) are reparse points metadata can't follow
fn prog_file(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| !m.is_dir())
}

/// The arguments a program run as administrator (Ctrl+Shift+Enter) gets. An elevated program may not start in
/// lpDirectory, so a shell typed without arguments is told the folder itself: cmd `pushd` (a \\server\share too),
/// Windows PowerShell `Set-Location` on a literal path in single quotes (all five quote marks it reads doubled),
/// pwsh `-WorkingDirectory`, wt `-d` (its `;` splits commands unless escaped). Anything else, or with arguments
/// typed, or no folder: the arguments as typed. Windows folder names hold no `"`, so nothing leaves the quotes.
pub(crate) fn elevated_args(prog: &str, args: &str, dir: Option<&str>) -> String {
    let Some(dir) = dir.filter(|_| args.trim().is_empty()) else { return args.to_string() };
    let base = prog.rsplit(['\\', '/']).next().unwrap_or(prog);
    let stem = base.rsplit_once('.').map_or(base, |(s, _)| s).to_ascii_lowercase();
    match stem.as_str() {
        "cmd" => format!("/k pushd \"{dir}\""),
        "powershell" => {
            let lit: String = dir.chars().flat_map(|c| if matches!(c, '\'' | '\u{2018}'..='\u{201B}') { vec![c, c] } else { vec![c] }).collect();
            format!("-NoExit -Command \"Set-Location -LiteralPath '{lit}'\"")
        }
        "pwsh" => format!("-NoExit -WorkingDirectory {}", quote_arg(dir)),
        "wt" => format!("-d {}", quote_arg(&dir.replace(';', "\\;"))),
        _ => args.to_string(),
    }
}

/// Windows Terminal's arguments for one new window (`-w new`, so tab 0 is ours whatever its "attach to" setting)
/// with a tab per (pane, folder) of jump_list, named by the folder, the first one focused at the end. `;` escaped
/// as in elevated_args; `--title=` keeps a name starting with '-' a value, not an option.
pub(crate) fn wt_tabs_args(list: &[(usize, String)]) -> String {
    let esc = |s: &str| quote_arg(&s.replace(';', "\\;"));
    let tabs: Vec<String> = list.iter().map(|(_, d)| format!("-d {} --title={}", esc(d), esc(&short_name(d)))).collect();
    let focus = if tabs.len() > 1 { " ; ft -t 0" } else { "" };
    format!("-w new {}{focus}", tabs.join(" ; nt "))
}

// ⇄ menu: every pane's folder on show (file system ones, each once) as a tab of one new Windows Terminal window,
// the menu's pane first. Read again now; none left: only the beep. wt found for real, as go_elevated does.
pub(crate) unsafe fn open_wt_tabs(src: usize) {
    let list = app(|a| dialog_jump::jump_list(&a.s.paths[..a.s.panes()], src));
    let Some((_, first)) = list.first() else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let (dirs, exts) = prog_search();
    let Some(wt) = find_prog("wt", &dirs, &exts, prog_file) else {
        fail(Fail::WtMissing, "");
        return;
    };
    let (file, args, dir) = (HSTRING::from(wt), HSTRING::from(wt_tabs_args(&list)), HSTRING::from(first.as_str()));
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        lpDirectory: PCWSTR(dir.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    if ShellExecuteExW(&mut sei).is_err() {
        fail(Fail::AddrCantOpen, "wt");
    }
}

pub(crate) fn is_rel(p: &str) -> bool {
    !p.contains(':') && !p.starts_with(['\\', '/'])
}

pub(crate) unsafe fn addr_reset(i: usize, e: HWND) {
    app(|x| {
        x.recall = None; // the same text typed again starts a new ↑ search
        x.make_ask = None;
    });
    let disp = app(|x| x.panes[i].as_ref().map(|p| p.disp.clone())).unwrap_or_default();
    _ = SetWindowTextW(e, &HSTRING::from(disp.as_str()));
    focus_view(i);
    show_path_end(e, &disp);
}

// Ctrl+Shift+Enter in the address bar, as Win+R's: a command or file runs as administrator in this pane's folder;
// a folder (the one on display too) gets an administrator terminal there: wt, else Windows PowerShell, else cmd,
// whichever is installed. Never a recent / favourite folder by name. Declined at the UAC prompt: nothing else is
// tried (no second prompt), the status line says so and the address goes back to the folder.
unsafe fn go_elevated(i: usize, e: HWND) {
    let raw = text_of(e);
    let Some((path, cmd)) = addr_parts(raw.trim()) else {
        fail(Fail::AddrQuotes, "");
        return;
    };
    let (cur, disp, main) =
        app(|a| (a.s.paths[i].clone(), a.panes[i].as_ref().map(|p| p.disp.clone()).unwrap_or_default(), a.main));
    let cur = (is_fs(&cur) && std::fs::metadata(&cur).is_ok_and(|m| m.is_dir())).then_some(cur);
    let dir = cur.as_deref().map(HSTRING::from);
    let runas = |file: &str, args: &str| {
        let (verb, file, args) = (HSTRING::from("runas"), HSTRING::from(file), HSTRING::from(args));
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI,
            // owned by the main window: the UAC prompt comes up in front of Grids, not flashing on the taskbar
            hwnd: main,
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            lpDirectory: dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        ShellExecuteExW(&mut sei).map_err(|e| e.code())
    };
    let name = path.unwrap_or(raw.trim()).to_string();
    // the folder (on display, or typed) and the file typed, file system paths only
    let unchanged = raw.trim() == disp.trim();
    let target = path.filter(|_| !unchanged).and_then(|p| match &cur {
        Some(c) if is_rel(p) => std::path::absolute(Path::new(c).join(p)).ok(),
        _ => (!is_rel(p)).then(|| p.into()),
    });
    let meta = target.as_ref().and_then(|t| std::fs::metadata(t).ok());
    let on_folder = unchanged || meta.as_ref().is_some_and(|m| m.is_dir());
    let r = if on_folder {
        let Some(folder) = (if unchanged { cur.clone() } else { target.map(|t| t.to_string_lossy().into_owned()) }) else {
            // ZIP contents, This PC …: no folder for a terminal to start in
            fail(Fail::AddrCantOpen, &name);
            return;
        };
        let (dirs, exts) = prog_search();
        let mut r = Err(HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0));
        // installed for real (an addr_program fallback would name wt with no wt); a failed one makes way for the next
        for full in ["wt", "powershell", "cmd"].iter().filter_map(|t| find_prog(t, &dirs, &exts, prog_file)) {
            r = runas(&full, &elevated_args(&full, "", Some(&folder)));
            if r.is_ok() || r == Err(ERROR_CANCELLED.to_hresult()) {
                break;
            }
        }
        r.map_err(|c| if c == ERROR_CANCELLED.to_hresult() { c } else { E_FAIL })
    } else if let Some(t) = target.filter(|_| meta.is_some()) {
        // a file: its own runas verb (programs, scripts, installers); a type without one can't be opened so
        runas(&t.to_string_lossy(), "")
    } else if let Some((prog, args)) = cmd {
        match addr_program(prog, cur.as_deref()) {
            Some(full) => runas(&full, &elevated_args(&full, args, cur.as_deref())),
            None => Err(HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0)),
        }
    } else {
        Err(HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0))
    };
    match r {
        Ok(()) => {
            if !on_folder {
                app(|a| remember_cmd(&mut a.s.cmd_hist, &raw));
            }
            addr_reset(i, e);
        }
        Err(c) if c == ERROR_CANCELLED.to_hresult() => {
            addr_reset(i, e);
            // the user's own No: said, no warning beep
            set_note(fail_text(Fail::AddrElevateCancelled, "", KO.load(Ordering::Relaxed)));
        }
        Err(c) if gone(c) => fail(Fail::AddrNotFound, &name),
        Err(_) => fail(Fail::AddrCantOpen, &name),
    }
}

// Enter in the address bar: a folder (relative to this pane's) is browsed to, a file opened, else a command
// (cmd, wt, powershell ...) runs in this pane's folder. Ctrl+Shift+Enter (`elevated`): go_elevated.
// Alt+Enter (`tab`): a folder (or a recent / favourite one by part of its name) opens in a new tab, gone to;
// a file or a command is run as Enter runs it. `fresh`: Enter or Alt+Enter just pressed, not a held key's repeat nor
// Ctrl+Enter: only that offers to make a folder that isn't there, or makes it (make_or_ask).
pub(crate) unsafe fn go_edit(i: usize, elevated: bool, tab: bool, fresh: bool) {
    let Some(e) = pane_ctl(i, ID_EDIT) else { return };
    if elevated {
        go_elevated(i, e);
        return;
    }
    go_text(i, &text_of(e), tab, "", fresh);
}

// go_edit's Enter on `raw`: the address bar's words, or a user shortcut's action (grids-keys.txt, tab false;
// `key` its name, put before a failure's note, `fresh` false).
pub(crate) unsafe fn go_text(i: usize, raw: &str, tab: bool, key: &str, fresh: bool) {
    let Some(e) = pane_ctl(i, ID_EDIT) else { return };
    let fail = |kind, arg: &str| match key {
        "" => fail(kind, arg),
        k => warn(format!("{k}: {}", fail_text(kind, arg, KO.load(Ordering::Relaxed)))),
    };
    let Some((path, cmd)) = addr_parts(raw.trim()) else {
        fail(Fail::AddrQuotes, "");
        return;
    };
    // none inside a zip or in a shell place; metadata (not GetFileAttributes) also takes a bare \\server\share
    let cur = app(|a| a.s.paths[i].clone());
    let cur = (is_fs(&cur) && std::fs::metadata(&cur).is_ok_and(|m| m.is_dir())).then_some(cur);
    let dir = cur.as_deref().map(HSTRING::from);
    let run = |mut sei: SHELLEXECUTEINFOW| {
        sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.lpDirectory = dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr()));
        sei.nShow = SW_SHOWNORMAL.0;
        ShellExecuteExW(&mut sei)
    };
    // Some(true) = browsed, Some(false) = opened or ran
    let mut resolved = false;
    // the command was there but wouldn't run (elevation declined, blocked…): not a spelling slip
    let mut ran_bad = false;
    // Alt+Enter's folder, by its parsing name (a tab keeps a path): opened once the pidl is freed
    let mut to_tab = None;
    let done = 'go: {
        if let Some(p) = path {
            // std::path::absolute is GetFullPathNameW: folds `..` and `.`
            let full = cur.as_ref().filter(|_| is_rel(p)).and_then(|c| std::path::absolute(Path::new(c).join(p)).ok());
            let target = full.filter(|f| std::fs::metadata(f).is_ok()).map_or(p.to_string(), |f| f.to_string_lossy().into_owned());
            let (mut pidl, mut sfgao) = (std::ptr::null_mut(), 0u32);
            if SHParseDisplayName(&HSTRING::from(target), None, &mut pidl, SFGAO_FOLDER.0, Some(&mut sfgao)).is_ok() {
                let at = if tab && sfgao & SFGAO_FOLDER.0 != 0 { Some(name(pidl, SIGDN_DESKTOPABSOLUTEPARSING)).filter(|p| tab_path_ok(p)) } else { None };
                let r = if at.is_some() {
                    to_tab = at;
                    Some(true)
                } else if sfgao & SFGAO_FOLDER.0 != 0 {
                    eb_of(i).is_some_and(|eb| eb.BrowseToIDList(pidl, SBSP_ABSOLUTE).is_ok()).then_some(true)
                } else {
                    run(SHELLEXECUTEINFOW { fMask: SEE_MASK_IDLIST | SEE_MASK_FLAG_NO_UI, lpIDList: pidl as _, ..Default::default() }).is_ok().then_some(false)
                };
                CoTaskMemFree(Some(pidl as _));
                resolved = true;
                break 'go r;
            }
        }
        let Some((prog, args)) = cmd else { break 'go None };
        // wt opens in its own default folder unless told; lpDirectory makes `.` this pane's
        let wt = prog.eq_ignore_ascii_case("wt") || prog.eq_ignore_ascii_case("wt.exe");
        let args = if wt && args.is_empty() && cur.is_some() { "-d ." } else { args };
        let Some(prog) = addr_program(prog, cur.as_deref()) else { break 'go None };
        let (prog, args) = (HSTRING::from(prog), HSTRING::from(args));
        let r = run(SHELLEXECUTEINFOW { fMask: SEE_MASK_FLAG_NO_UI, lpFile: PCWSTR(prog.as_ptr()), lpParameters: PCWSTR(args.as_ptr()), ..Default::default() });
        ran_bad = r.as_ref().is_err_and(|e| !gone(e.code()));
        r.is_ok().then_some(false)
    };
    // as typed, less the quotes around a whole path (the note puts its own around it)
    let name = path.unwrap_or(raw.trim());
    let new_tab = if tab { Open::Front } else { Open::Here };
    match done {
        Some(true) => match to_tab {
            // the typed address gives way to the folder on display once the new tab opened; it stays when it couldn't
            Some(p) => {
                // the shell has just been there: not looked at again
                if open_folder_now(i, &p, Open::Front, false) {
                    addr_reset(i, e);
                }
            }
            None => focus_view(i),
        },
        Some(false) => {
            // a user shortcut's action (`key`) wasn't typed here
            if key.is_empty() {
                app(|a| remember_cmd(&mut a.s.cmd_hist, raw));
            }
            addr_reset(i, e);
        }
        None if addr_jumps(done, resolved) => match app(|a| jump_pick(raw, &a.s.recent, &a.s.favs, &a.s.paths[i]).map(str::to_string)) {
            // as the recent menu and favourites open a folder
            Some(p) => {
                let ok = open_folder_as(i, &p, new_tab, false);
                if !tab {
                    focus_view(i);
                } else if ok {
                    addr_reset(i, e);
                }
            }
            None => match path.filter(|_| fresh && !ran_bad && !stale(i)).and_then(|p| make_target(cur.as_deref(), p, look_dir)) {
                Some(to) => make_or_ask(i, e, raw, to, new_tab),
                None => fail(if ran_bad { Fail::AddrCantOpen } else { Fail::AddrNotFound }, name),
            },
        },
        // a path that resolved but wouldn't browse or open
        None => fail(Fail::AddrCantOpen, name),
    }
}

/// The most files Ctrl+Enter hands one command.
pub(crate) const RUN_SEL_MAX: usize = 500;

// A program cmd.exe runs (.bat, .cmd): its command line is held to cmd's 8,191 characters, and a % in it is read
// as a variable even inside quotes.
fn is_batch(prog: &str) -> bool {
    let low = prog.to_ascii_lowercase();
    low.ends_with(".bat") || low.ends_with(".cmd")
}

/// Ctrl+Enter's arguments for `prog` (the file run): the ones typed, then each selected path quoted (quote_arg).
/// Not run: nothing to hand, over RUN_SEL_MAX files, a command line past what it takes (32,000 characters with the
/// program; a .bat or .cmd: 8,000, under cmd's 8,191) or a % a batch file would expand.
pub(crate) fn sel_args(prog: &str, typed: &str, paths: &[String]) -> std::result::Result<String, Fail> {
    if paths.is_empty() {
        return Err(Fail::RunSelNone);
    }
    if paths.len() > RUN_SEL_MAX {
        return Err(Fail::RunSelTooMany);
    }
    let batch = is_batch(prog);
    if batch && paths.iter().any(|p| p.contains('%')) {
        return Err(Fail::RunSelPercent);
    }
    let typed = typed.trim();
    let args: Vec<String> = (!typed.is_empty()).then(|| typed.to_string()).into_iter().chain(paths.iter().map(|p| quote_arg(p))).collect();
    let args = args.join(" ");
    let len = quote_arg(prog).encode_utf16().count() + 1 + args.encode_utf16().count();
    if len > if batch { 8000 } else { 32000 } { Err(Fail::RunSelTooLong) } else { Ok(args) }
}

/// A file Ctrl+Enter can hand arguments to: a program or script, by PATHEXT's extensions. A document's program
/// (report.pdf) would drop them.
pub(crate) fn takes_args(file: &str, exts: &[String]) -> bool {
    let name = file.rsplit(['\\', '/']).next().unwrap_or(file);
    name.rsplit_once('.').is_some_and(|(s, e)| !s.is_empty() && exts.iter().any(|x| x.get(1..).is_some_and(|x| x.eq_ignore_ascii_case(e))))
}

/// The status line once Ctrl+Enter ran: how many went to which program, and how many selected items had no path.
pub(crate) fn run_sel_note(prog: &str, n: usize, skipped: usize, ko: bool) -> String {
    let base = match (ko, n) {
        (true, _) => format!("{prog}에 {n}개 넘김"),
        (false, 1) => format!("Handed 1 item to {prog}"),
        (false, _) => format!("Handed {n} items to {prog}"),
    };
    match (skipped, ko) {
        (0, _) => base,
        (s, true) => format!("{base} · 가상 항목 {s}개 제외"),
        (1, false) => format!("{base} · 1 virtual item left out"),
        (s, false) => format!("{base} · {s} virtual items left out"),
    }
}

// Ctrl+Enter in the address bar (Total Commander's command line, Directory Opus' {f}): the typed program, script or
// command runs in this pane's folder on the files selected in its list, their paths after the arguments typed
// (`code`, `vlc`, `7z a backup.7z`). The folder on display or a typed folder: as Enter. A bare name found as a
// program runs even with a same-named subfolder here. Never a recent / favourite folder by name, nor as administrator.
pub(crate) unsafe fn go_edit_sel(i: usize) {
    let Some(e) = pane_ctl(i, ID_EDIT) else { return };
    let raw = text_of(e);
    let disp = app(|a| a.panes[i].as_ref().map(|p| p.disp.clone())).unwrap_or_default();
    if raw.trim() == disp.trim() {
        return go_edit(i, false, false, false);
    }
    let Some((path, cmd)) = addr_parts(raw.trim()) else {
        fail(Fail::AddrQuotes, "");
        return;
    };
    let cur = app(|a| a.s.paths[i].clone());
    let cur = (is_fs(&cur) && std::fs::metadata(&cur).is_ok_and(|m| m.is_dir())).then_some(cur);
    let (dirs, exts) = prog_search();
    let last = |p: &str| p.rsplit(['\\', '/']).next().unwrap_or(p).to_string();
    let target: Option<std::path::PathBuf> = path.and_then(|p| match &cur {
        Some(c) if is_rel(p) => std::path::absolute(Path::new(c).join(p)).ok(),
        _ => (!is_rel(p)).then(|| p.into()),
    });
    let meta = target.as_ref().and_then(|t| std::fs::metadata(t).ok());
    // (the file run, the arguments typed, its name for the status line)
    let (file, typed, shown) = if let Some((p, full, args)) = cmd.and_then(|(p, a)| find_prog(p, &dirs, &exts, prog_file).map(|f| (p, f, a))) {
        (full, args, last(p))
    } else if meta.as_ref().is_some_and(|m| m.is_dir()) {
        return go_edit(i, false, false, false);
    } else if let Some(t) = target.filter(|_| meta.is_some()) {
        let f = t.to_string_lossy().into_owned();
        let shown = last(&f);
        (f, "", shown)
    } else if let Some((p, args)) = cmd {
        // as Enter: not a same-named file planted in this folder
        let Some(full) = addr_program(p, cur.as_deref()) else {
            fail(Fail::AddrNotFound, p);
            return;
        };
        (full, args, last(p))
    } else {
        // a shell folder (shell:Downloads, ::{GUID}): as Enter
        let p = path.unwrap_or(raw.trim());
        let (mut pidl, mut sfgao) = (std::ptr::null_mut(), 0u32);
        let ok = SHParseDisplayName(&HSTRING::from(p), None, &mut pidl, SFGAO_FOLDER.0, Some(&mut sfgao)).is_ok();
        if ok {
            CoTaskMemFree(Some(pidl as _));
        }
        if ok && sfgao & SFGAO_FOLDER.0 != 0 {
            return go_edit(i, false, false, false);
        }
        fail(if ok { Fail::RunSelNotProg } else { Fail::AddrNotFound }, p);
        return;
    };
    // an App Paths name ShellExecuteEx finds itself (chrome) is a program; else only PATHEXT's kinds take arguments
    let unresolved = !file.contains(['\\', '/']);
    if !(takes_args(&file, &exts) || unresolved && !shown.contains('.')) {
        fail(Fail::RunSelNotProg, &shown);
        return;
    }
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    let n = fv.ItemCount(SVGIO_SELECTION).unwrap_or(0).max(0) as usize;
    if n > RUN_SEL_MAX {
        fail(Fail::RunSelTooMany, &shown);
        return;
    }
    let path_of = |it: IShellItem| it.GetDisplayName(SIGDN_FILESYSPATH).ok().map(|p| pwstr(p));
    let paths: Vec<String> = match fv.GetSelection(false) {
        Ok(arr) if n > 0 => (0..arr.GetCount().unwrap_or(0)).filter_map(|k| path_of(arr.GetItemAt(k).ok()?)).collect(),
        _ => Vec::new(),
    };
    if n > 0 && paths.is_empty() {
        fail(Fail::RunSelNoPath, &shown);
        return;
    }
    let args = match sel_args(&file, typed, &paths) {
        Ok(a) => a,
        Err(k) => return fail(k, &shown),
    };
    let dir = cur.as_deref().map(HSTRING::from);
    let (f, a) = (HSTRING::from(file.as_str()), HSTRING::from(args));
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(f.as_ptr()),
        lpParameters: PCWSTR(a.as_ptr()),
        lpDirectory: dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    match ShellExecuteExW(&mut sei) {
        Ok(()) => {
            app(|a| remember_cmd(&mut a.s.cmd_hist, &raw));
            addr_reset(i, e);
            set_note(run_sel_note(&shown, paths.len(), n.saturating_sub(paths.len()), KO.load(Ordering::Relaxed)));
        }
        Err(c) if gone(c.code()) => fail(Fail::AddrNotFound, &shown),
        Err(_) => fail(Fail::AddrCantOpen, &shown),
    }
}

// The selected folder (or, with none selected, the folder on display) of `src` opens in `dst`.
pub(crate) unsafe fn open_in(src: usize, dst: usize) {
    let Some(fv) = view_of::<IFolderView2>(src) else { return };
    let is_dir = |it: &IShellItem| it.GetAttributes(SFGAO_FOLDER).is_ok_and(|f| f.0 & SFGAO_FOLDER.0 != 0);
    // two or more selected folders: one per pane from dst on, in the list's order; else as it always was
    let sel = fv.Items::<IShellItemArray>(_SVGIO(SVGIO_SELECTION.0 | SVGIO_FLAG_VIEWORDER.0)).or_else(|_| fv.GetSelection(false));
    let all: Vec<IShellItem> = sel.map(|a| (0..a.GetCount().unwrap_or(0)).filter_map(|k| a.GetItemAt(k).ok()).collect()).unwrap_or_default();
    let (dirs, rest): (Vec<IShellItem>, Vec<IShellItem>) = all.into_iter().partition(is_dir);
    if dirs.len() >= 2 {
        return open_spread(src, dst, &dirs, rest.len());
    }
    let sel = fv.GetSelection(false).and_then(|a| a.GetItemAt(0)).ok().filter(is_dir);
    if let Some(item) = sel.or_else(|| fv.GetFolder::<IShellItem>().ok()) {
        // the target takes this pane's columns too (order, widths, sort): set one up, copy it around
        save_view(src);
        app(|a| {
            let cols = a.s.cols[src].clone();
            if let Some(p) = a.panes[dst].as_mut() {
                p.pending = Some(cols);
            }
        });
        // into its navigate-together partner: a fresh starting point for the pair, not a move to pass back
        if app(|a| lock_partner(a, src) == Some(dst)) {
            if let Ok(n) = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING) {
                let n = pwstr(n);
                app(|a| hold_lock(a, dst, &n));
            }
        }
        browse_item(dst, &item);
        set_active(dst);
        focus_view(dst);
    }
}

// The panes several folders opened from `src` at `dst` go to: dst, then the next live panes by number, round past the
// last to the first, src left out (the panes the ⇄ menu lists). Nothing when dst isn't one of them.
pub(crate) fn spread_slots(src: usize, dst: usize, live: &[usize]) -> Vec<usize> {
    let mut v: Vec<usize> = live.iter().copied().filter(|&k| k != src).collect();
    let Some(at) = v.iter().position(|&k| k == dst) else { return Vec::new() };
    v.rotate_left(at);
    v
}

// "Opening 3 folders in panes 2, 3, 4 · 1 not opened (not enough panes) · 2 files skipped". `panes` from 0.
pub(crate) fn spread_note(ko: bool, panes: &[usize], short: usize, files: usize) -> String {
    let (k, list) = (panes.len(), panes.iter().map(|p| (p + 1).to_string()).collect::<Vec<_>>().join(", "));
    let s = if k == 1 { "" } else { "s" };
    let mut parts = vec![if ko { format!("폴더 {k}개 열기 요청 → 패널 {list}") } else { format!("Opening {k} folder{s} in pane{s} {list}") }];
    if short > 0 {
        parts.push(if ko { format!("패널이 모자라 {short}개 안 엶") } else { format!("{short} not opened (not enough panes)") });
    }
    if files > 0 {
        let s = if files == 1 { "" } else { "s" };
        parts.push(if ko { format!("파일 {files}개 건너뜀") } else { format!("{files} file{s} skipped") });
    }
    parts.join(" · ")
}

// open_in with several folders: one per pane (spread_slots). Only dst takes src's columns, the others keep theirs;
// a receiving pane linked to src or to another receiving pane holds its move, so the pair doesn't drag it elsewhere.
unsafe fn open_spread(src: usize, dst: usize, dirs: &[IShellItem], files: usize) {
    let slots = app(|a| spread_slots(src, dst, &(0..a.s.panes()).filter(|&k| a.panes[k].is_some()).collect::<Vec<_>>()));
    let used = &slots[..slots.len().min(dirs.len())];
    if used.is_empty() {
        return;
    }
    if app(|a| a.zoom.take()).is_some() {
        relayout();
        redraw_all();
    }
    save_view(src);
    app(|a| {
        let cols = a.s.cols[src].clone();
        if let Some(p) = a.panes[dst].as_mut() {
            p.pending = Some(cols);
        }
    });
    for (&k, item) in used.iter().zip(dirs) {
        if app(|a| lock_partner(a, k).is_some_and(|p| p == src || used.contains(&p))) {
            if let Ok(n) = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING) {
                let n = pwstr(n);
                app(|a| hold_lock(a, k, &n));
            }
        }
    }
    for (&k, item) in used.iter().zip(dirs) {
        browse_item(k, item);
    }
    set_active(dst);
    focus_view(dst);
    let short = dirs.len() - used.len();
    let text = spread_note(KO.load(Ordering::Relaxed), used, short, files);
    if short > 0 {
        _ = MessageBeep(MB_ICONWARNING);
        warn_note(text, 5);
    } else {
        set_note(text);
    }
}

// ⇄ menu items (English, Korean), each with its own '&' letter so Ctrl+M then one key picks it; panes 1–9 take
// the digits. Alternatives that never show together (checksum / stop, pair / folder compare) share a letter.
// R, not P, for compare: "Pane 10" … carry no '&', and menus match an unmarked item by its first letter.
pub(crate) const M_SWAP: (&str, &str) = ("&Swap places with  (Ctrl+Alt+Shift+arrows)", "자리 바꾸기(&S)  (Ctrl+Alt+Shift+방향키)");
pub(crate) const M_COPY: (&str, &str) = ("&Copy {n} selected items to", "선택한 {n}개 복사(&C)");
pub(crate) const M_MOVE: (&str, &str) = ("&Move {n} selected items to", "선택한 {n}개 이동(&M)");
// the same two in the shortcut list (keys_window.rs), which doesn't count
pub(crate) const M_COPY_ANY: (&str, &str) = ("&Copy the selected items to", "선택한 항목 복사(&C)");
pub(crate) const M_MOVE_ANY: (&str, &str) = ("&Move the selected items to", "선택한 항목 이동(&M)");
// last in the copy / move submenus, under the pane digits and folder names
pub(crate) const M_CHOOSE: (&str, &str) = ("Choose an&other folder…", "다른 폴더 고르기…(&O)");
// The grey titles of the groups below. They start with a dash, not a letter: menus match a row without '&' by its
// first character, and every letter is taken.
pub(crate) const G_SELECTED: (&str, &str) = ("— Selected items —", "— 선택한 항목 —");
pub(crate) const G_FOLDER: (&str, &str) = ("— This whole folder —", "— 이 폴더 전체 —");
pub(crate) const G_LISTS: (&str, &str) = ("— Lists and selecting —", "— 목록·골라 선택 —");
pub(crate) const G_OPEN: (&str, &str) = ("— Open and compare —", "— 열기·비교 —");
// The submenu under "Again" (fit_rows). '»': nobody types it, and every letter is taken. No Ctrl+. here: '.' with this
// menu up is "Again", which copies or moves without asking.
pub(crate) const M_FIT: (&str, &str) = ("» What fits the selection", "» 고른 파일에 맞는 기능");
pub(crate) const M_INUSE: (&str, &str) = ("&Which program is using this?", "어떤 프로그램이 쓰고 있나요?(&W)");
pub(crate) const M_HASH: (&str, &str) = ("Chec&ksum (SHA-256) of the selected files", "선택한 파일의 체크섬(SHA-256)(&K)");
pub(crate) const M_HASH_STOP: (&str, &str) = ("Stop the chec&ksum ({p}%)", "체크섬 계산 중지(&K) ({p}%)");
pub(crate) const M_ORG: (&str, &str) = ("Sort the selected files into &date, kind, name, count or size folders", "선택한 파일을 날짜·종류·이름·개수·용량별 폴더로 정리(&D)");
pub(crate) const M_PHOTO: (&str, &str) = ("P&hotos: smaller copies, copies without GPS, one PDF, desktop background, out of documents, find the same photo, thumbnails", "사진: 크기 줄인 사본 · 위치 지운 사본 · PDF로 묶기 · 바탕 화면 배경 · 문서에서 꺼내기 · 같은 사진 찾기 · 썸네일(&H)");
// in its submenu, under S / M / L
pub(crate) const M_PHOTO_CLEAN: (&str, &str) = ("Copies without &GPS and camera data — same quality", "위치·촬영 정보 지운 사본 — 원본 화질 그대로(&G)");
pub(crate) const M_PHOTO_PDF: (&str, &str) = ("Combine into one &PDF — one photo per page, by name", "PDF 하나로 묶기 — 한 장에 한 쪽, 이름순(&P)");
pub(crate) const M_WALL: (&str, &str) = ("Set as desktop &background", "바탕 화면 배경으로(&B)");
pub(crate) const M_DOC_PICS: (&str, &str) = ("Save the pictures inside &documents", "문서에 든 사진 꺼내기(&D)");
pub(crate) const M_SAME: (&str, &str) = ("&Find the same photo in other sizes and select the smaller ones", "크기·화질만 다른 같은 사진 찾아 선택(&F)");
// one row: the whole folder, or with pictures or videos selected those
pub(crate) const M_THUMBS: (&str, &str) = ("Prepare &thumbnails for this folder — subfolders too", "이 폴더 썸네일 미리 만들기 — 하위 폴더까지(&T)");
pub(crate) const M_THUMBS_NEW: (&str, &str) = ("Make new &thumbnails for the selected files", "고른 파일 썸네일 새로 만들기(&T)");
pub(crate) const M_THUMBS_STOP: (&str, &str) = ("Stop making &thumbnails ({p}%)", "썸네일 만들기 중지(&T) ({p}%)");
// '!' in a tail: every letter and the signs the other rows use are taken
pub(crate) const M_RECODE: (&str, &str) = ("Fix garbled text files (UTF-8 copies)  (&!)", "글자 깨지는 텍스트 파일 고치기(&!) (UTF-8 사본)");
// '>' in a tail: every letter and most signs are taken. "CSV" first, to tell it from M_SPLIT, which joins one file's pieces
pub(crate) const M_MERGE: (&str, &str) = ("CSV or text files: combine the selected ones into one  (&>)", "CSV·텍스트 파일 여러 개를 하나로 합치기(&>)");
// Z, in a tail as Korean does: every letter of its words is taken (O and P by the unmarked title and pane rows)
pub(crate) const M_TOUCH: (&str, &str) = ("Change the date modified of the selected items  (&Z)", "선택한 항목의 수정한 날짜 바꾸기(&Z)");
// '@' in a tail: every letter and the other signs are taken
pub(crate) const M_PRINT: (&str, &str) = ("Print the selected documents…  (&@)", "선택한 문서 모두 인쇄…(&@)");
pub(crate) const M_PRINT_STOP: (&str, &str) = ("Stop sending to the printer  (&@)", "인쇄 보내기 중지(&@)");
// Q, in a tail too: the last letter left
pub(crate) const M_UNBLOCK: (&str, &str) = ("Unblock files downloaded from the internet  (&Q)", "인터넷에서 받은 파일 차단 해제(&Q)");
// ';' in a tail: every letter, '-' and '=' are taken. Its submenu: H here, then the pane digits.
pub(crate) const M_UNPACK: (&str, &str) = ("Unpack the selected archives  (&;)", "선택한 압축 파일 풀기(&;)");
// '[' in a tail: ';' and '.' are taken too, P by the pane rows ("Pane 10"). Its submenu: the pane digits, then O.
pub(crate) const M_SKEL: (&str, &str) = ("Copy only the selected folders' structure (no files) to  (&[)", "선택한 폴더의 구조만 복사(&[) (파일 없이)");
// '/' in a tail: every letter and '[' ']' ';' '-' '=' ',' '+' '.' ''' are taken. Its submenu: the pane digits, then O.
pub(crate) const M_NEWER: (&str, &str) = ("Copy only new and changed files to  (&/)", "선택한 항목의 새 파일·바뀐 파일만 복사(&/)");
// that submenu's first row while a comparison is under way: not in M_NEWER's place, so one more can still be started
pub(crate) const M_NEWER_STOP: (&str, &str) = ("Stop comparing with the target  (&/)", "대상과 비교 중지(&/)");
// '(' in a tail: every letter and most signs are taken. Its submenu: the pane digits, then O.
pub(crate) const M_FASTCOPY: (&str, &str) = ("Copy folders of many small files fast to  (&()", "작은 파일이 많은 폴더 빠르게 복사(&()");
pub(crate) const M_FASTCOPY_STOP: (&str, &str) = ("Stop the fast copy  (&()", "빠르게 복사 중지(&()");
// ':' in a tail: every letter and most signs are taken. Its submenu: the pane digits, then O.
pub(crate) const M_KEEP: (&str, &str) = ("Copy keeping the subfolders to  (&:)", "하위 폴더 구조째 복사(&:)");
// ']' in a tail: every letter and '[' ';' '-' '=' ',' '+' are taken
pub(crate) const M_SPLIT: (&str, &str) = ("Split a file into pieces, or join them back  (&])", "파일 나누기·합치기(&])");
pub(crate) const M_SPLIT_STOP: (&str, &str) = ("Stop splitting or joining ({p}%)  (&])", "나누기·합치기 중지(&]) ({p}%)");
pub(crate) const M_UNPACK_HERE: (&str, &str) = ("&Here, into this folder  (Alt+F9)", "여기에(&H)  (Alt+F9)");
// The apostrophe in a tail: every letter and most signs are taken. Its submenu: H here, then the pane digits.
pub(crate) const M_PACK: (&str, &str) = ("Pack the selected items into a ZIP  (&')", "선택한 항목을 ZIP으로 묶기(&')");
pub(crate) const M_PACK_HERE: (&str, &str) = ("&Here, in this folder  (Alt+F5)", "여기에(&H)  (Alt+F5)");
pub(crate) const M_GROUP_N: (&str, &str) = ("Move {n} selected items into a &new folder  (Ctrl+F7)", "선택한 {n}개를 새 폴더로 묶기(&N)  (Ctrl+F7)");
pub(crate) const M_GROUP: (&str, &str) = ("Move the selected items into a &new folder  (Ctrl+F7)", "선택한 항목을 새 폴더로 묶기(&N)  (Ctrl+F7)");
// ',' in a tail: every letter, ';', '[', '-' and '=' are taken
pub(crate) const M_UNGROUP_N: (&str, &str) = ("Take out what's in the {n} selected folders, here  (&,)  (Ctrl+Shift+F7)", "선택한 폴더 {n}개 풀기(&,) (여기로 꺼내기)  (Ctrl+Shift+F7)");
pub(crate) const M_UNGROUP: (&str, &str) = ("Take out what's in the selected folders, here  (&,)  (Ctrl+Shift+F7)", "선택한 폴더 풀기(&,) (여기로 꺼내기)  (Ctrl+Shift+F7)");
pub(crate) const M_STAMP_N: (&str, &str) = ("Make a dated &backup copy of {n} selected items  (Shift+F5)", "선택한 {n}개의 날짜 붙인 사본 만들기(&B)  (Shift+F5)");
pub(crate) const M_STAMP: (&str, &str) = ("Make a dated &backup copy of the selected items  (Shift+F5)", "선택한 항목의 날짜 붙인 사본 만들기(&B)  (Shift+F5)");
// '_' in a tail: every letter and the other signs are taken; it is also what joins the two names
pub(crate) const M_COPIES: (&str, &str) = ("Make a copy for each name in the copied list  (&_)", "복사한 목록의 이름마다 사본 만들기(&_)");
// '}' in a tail: every letter and the other signs are taken
pub(crate) const M_REPLACE: (&str, &str) = ("Replace its content with the copied file (keep the name)  (&})", "복사한 파일로 내용 바꾸기(&}) (이름은 그대로)");
// '|' in a tail: every letter and the other signs are taken
pub(crate) const M_LOGIN: (&str, &str) = ("Open the selected items when Windows starts  (&|)", "선택한 항목을 Windows 켤 때 자동으로 열기(&|)");
pub(crate) const M_EMPTY: (&str, &str) = ("Remove &empty folders in this folder…", "이 폴더 안의 빈 폴더 지우기…(&E)");
// in the place of M_EMPTY, M_JUNK and M_COMPOSE while that one looks through its folder
pub(crate) const M_EMPTY_STOP: (&str, &str) = ("Stop looking for &empty folders", "빈 폴더 찾기 중지(&E)");
pub(crate) const M_JUNK_STOP: (&str, &str) = ("Stop looking for junk files  (&\\)", "찌꺼기 파일 찾기 중지(&\\)");
pub(crate) const M_COMPOSE_STOP: (&str, &str) = ("Stop looking for split-up names  (&0)", "풀어진 이름 찾기 중지(&0)");
// '\' in a tail (the ₩ key on a Korean keyboard): every letter and the other signs are taken
pub(crate) const M_JUNK: (&str, &str) = ("Remove junk files in this folder…  (&\\)", "이 폴더의 찌꺼기 파일 지우기…(&\\)");
// '0' in a tail: every letter is taken, and the pane rows number 1–9 only
pub(crate) const M_COMPOSE: (&str, &str) = ("Join split-up letters in names from a Mac…  (&0)", "맥에서 온 풀어진 이름 고치기…(&0)");
// '"' in a tail: every letter and the other signs are taken. Its submenu: the pane digits, the original among them
pub(crate) const M_EXTRA: (&str, &str) = ("Remove what the original pane no longer has  (&\")", "이 폴더에서 원본 패널에 없는 것 지우기(&\")");
pub(crate) const M_EXTRA_STOP: (&str, &str) = ("Stop looking for what the original no longer has  (&\")", "원본에 없는 것 찾기 중지(&\")");
// ')' in a tail: every letter and most signs are taken. Its submenu: as M_EXTRA's
pub(crate) const M_MOVED: (&str, &str) = ("Move files here the way the original pane moved or renamed them  (&))", "원본 패널에서 옮기거나 이름 바꾼 파일, 여기서도 똑같이 옮기기(&))");
pub(crate) const M_MOVED_STOP: (&str, &str) = ("Stop looking for files moved in the original  (&))", "원본에서 옮긴 파일 찾기 중지(&))");
// '-' in a tail: every letter is taken; "휴지통에서" keeps it apart from T's "이전 선택 되살리기"
pub(crate) const M_UNDELETE: (&str, &str) = ("Restore items deleted from this folder…  (&-)", "이 폴더에서 지운 항목 휴지통에서 되살리기…(&-)");
// '^' in a tail: every letter and the other signs are taken
pub(crate) const M_UNSYNCED: (&str, &str) = ("Find files not uploaded to the cloud yet…  (&^)", "아직 클라우드에 올라가지 않은 파일 찾기…(&^)");
// '~' in a tail: '^' is taken too
pub(crate) const M_CONFLICTS: (&str, &str) = ("Find conflict copies in this cloud folder…  (&~)", "클라우드 충돌 사본 찾기…(&~)");
// '{' in a tail: '~' is taken too
pub(crate) const M_FETCH: (&str, &str) = ("Download online-only files now…  (&{)", "온라인 전용 파일 미리 내려받기…(&{)");
pub(crate) const M_FETCH_STOP: (&str, &str) = ("Stop downloading ({p}%)  (&{)", "내려받기 중지(&{) ({p}%)");
// '%' in a tail: '~' is taken too. "Old": not used, or where Windows doesn't keep the date opened not changed, for FREE_DAYS
pub(crate) const M_FREEUP: (&str, &str) = ("Make old cloud files online-only to free space…  (&%)", "오래된 클라우드 파일을 온라인 전용으로 바꿔 공간 비우기…(&%)");
// '$' in a tail: '~' is taken too
pub(crate) const M_CHANGED: (&str, &str) = ("Show recently changed files, subfolders too…  (&$)", "최근에 바뀐 파일 보기 (하위 폴더까지)…(&$)");
pub(crate) const M_CHANGED_STOP: (&str, &str) = ("Stop looking for recently changed files  (&$)", "최근에 바뀐 파일 찾기 중지(&$)");
// '<' in a tail: '>' is M_MERGE's
pub(crate) const M_LONGPATH: (&str, &str) = ("Find files whose path is too long…  (&<)", "경로가 너무 긴 파일 찾기…(&<)");
pub(crate) const M_LONGPATH_STOP: (&str, &str) = ("Stop looking for files whose path is too long  (&<)", "경로가 너무 긴 파일 찾기 중지(&<)");
pub(crate) const M_DUPES: (&str, &str) = ("Select duplicate &files in this folder (same content)", "이 폴더의 중복 파일 찾아 선택(&F) (내용 기준)");
pub(crate) const M_DUPES_STOP: (&str, &str) = ("Stop finding duplicate &files ({p}%)", "중복 찾기 중지(&F) ({p}%)");
// '?' in a tail: '$' is taken too
pub(crate) const M_OLDVER: (&str, &str) = ("Select older versions in this folder (keep the newest)  (&?)", "이 폴더의 옛 버전 파일 선택(&?) (최신만 남김)");
pub(crate) const M_LIST_N: (&str, &str) = ("Copy the &list of {n} selected items as a table", "선택한 {n}개 목록을 표로 복사(&L)");
pub(crate) const M_LIST: (&str, &str) = ("Copy this folder's file &list as a table (for Excel)", "이 폴더 파일 목록을 표로 복사(&L) (엑셀용)");
pub(crate) const M_CLIPADD_N: (&str, &str) = ("&Add {n} selected items to the clipboard", "선택한 {n}개를 클립보드에 더하기(&A)");
pub(crate) const M_CLIPADD: (&str, &str) = ("&Add the selected items to the clipboard", "선택한 항목을 클립보드에 더하기(&A)");
// "(with the selection)" only when it goes along: something selected and folders not set to open in Grids
pub(crate) const M_EXPLORER_SEL: (&str, &str) = ("Open in E&xplorer (with the selection)", "탐색기에서 열기(&X) (선택 그대로)");
pub(crate) const M_EXPLORER: (&str, &str) = ("Open in E&xplorer", "탐색기에서 열기(&X)");
// '=' as its key: every letter is taken
pub(crate) const M_WT_TABS: (&str, &str) = ("Open every pane's folder in Windows Terminal tabs  (&=)", "모든 패널 폴더를 터미널 탭으로 열기(&=)");
// J as its key: O is the grey title's first letter ("Open the selected folder …")
pub(crate) const M_LINK: (&str, &str) = ("&Jump to the shortcut's original  (Ctrl+Shift+J)", "바로 가기 원본 위치로 가기(&J)  (Ctrl+Shift+J)");
// the same item where the list mixes folders (search results, a library) and the item is no shortcut
pub(crate) const M_LINK_PLACE: (&str, &str) = ("&Jump to this item's folder  (Ctrl+Shift+J)", "이 항목이 있는 폴더로 가기(&J)  (Ctrl+Shift+J)");
pub(crate) const M_RESTORE: (&str, &str) = ("Res&tore the earlier selection ({n})  (Num/)", "이전 선택 {n}개 되살리기(&T)  (Num/)");
// '#' in a tail: every letter is taken, and '*' by M_DOCCMP
pub(crate) const M_PAIRS: (&str, &str) = ("Also select files with the same name  (&#)  (Alt+Num*)", "짝 파일도 함께 선택(&#)  (Alt+Num*)");
pub(crate) const M_CLIPSEL: (&str, &str) = ("Select items gi&ven in a copied list", "복사한 목록의 항목 선택(&V)");
// '+' in a tail: every letter is taken (P by the pane rows' "Pane 10"), and ';' '[' '-' '=' ','
pub(crate) const M_MKLIST: (&str, &str) = ("Make folders from the copied list  (&+)", "복사한 목록으로 폴더 만들기(&+)");
pub(crate) const M_DIFF: (&str, &str) = ("Select the files d&ifferent from  (Shift+F2)", "다른 패널과 비교해 다른 파일 선택(&I)  (Shift+F2)");
// '`' in a tail: every letter and the other signs typed without Shift are taken
pub(crate) const M_HAVE: (&str, &str) = ("Select files already in another pane (same content)  (&`)", "다른 패널에 이미 있는 파일 선택(&`) (내용 기준)");
// in M_DUPES' place while it runs
pub(crate) const M_HAVE_STOP: (&str, &str) = ("Stop looking &for files already in the other pane ({p}%)", "다른 패널에 이미 있는 파일 찾기 중지(&F) ({p}%)");
// there too
pub(crate) const M_SAME_STOP: (&str, &str) = ("Stop &finding the same photo ({p}%)", "같은 사진 찾기 중지(&F) ({p}%)");
pub(crate) const M_GREP: (&str, &str) = ("Find files b&y the text inside  (Alt+F7)", "파일 내용에서 찾기(&Y)  (Alt+F7)");
pub(crate) const M_USAGE: (&str, &str) = ("Folder &usage: what takes up space here  (Ctrl+Shift+U)", "이 폴더 용량 분석(&U)  (Ctrl+Shift+U)");
// '*' in a tail (the numeric keypad's too): every letter and the signs typed without Shift are taken
pub(crate) const M_DOCCMP: (&str, &str) = ("Compare the text of the 2 selected documents  (&*)", "선택한 두 문서의 글 비교(&*)");
pub(crate) const M_WM_PAIR: (&str, &str) = ("Compa&re the 2 selected items with WinMerge", "선택한 2개를 WinMerge로 비교(&R)");
pub(crate) const M_WM_PANE: (&str, &str) = ("Compa&re this folder with WinMerge", "이 폴더를 WinMerge로 비교(&R)");

// The rows that stop a job under way, each in its item's place with the same letter.
pub(crate) const M_STOPS: [(&str, &str); 16] =
    [M_HASH_STOP, M_DUPES_STOP, M_HAVE_STOP, M_SAME_STOP, M_SPLIT_STOP, M_EMPTY_STOP, M_JUNK_STOP, M_COMPOSE_STOP, M_EXTRA_STOP, M_MOVED_STOP, M_PRINT_STOP, M_CHANGED_STOP, M_LONGPATH_STOP, M_FETCH_STOP, M_THUMBS_STOP, M_FASTCOPY_STOP];

// A row as the menu shows it is one of those, in either language.
pub(crate) fn stop_row(text: &str) -> bool {
    M_STOPS.iter().flat_map(|t| [t.0, t.1]).any(|t| text.starts_with(t.split("{p}").next().unwrap()))
}

// The letter a menu item underlines: the char after a lone '&' ("&&" is a literal '&').
pub(crate) fn mnemonic(s: &str) -> Option<char> {
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '&' {
            match it.next() {
                Some('&') => {}
                n => return n.map(|c| c.to_ascii_uppercase()),
            }
        }
    }
    None
}

// What open_in_menu does for one item asked for by its letter (the shortcut list's ⇄ rows).
#[derive(Debug, PartialEq)]
pub(crate) enum WantAct {
    Pick,  // as if picked, no menu
    Sub,   // only its submenu
    Whole, // the whole menu: a job runs in its place, and picking the row would stop it
    Cant,  // grey or not there: why, on the status line
}

#[derive(Clone, Copy)]
pub(crate) struct WantRow {
    pub(crate) grey: bool,
    pub(crate) sub: bool,
    pub(crate) stop: bool,
}

pub(crate) fn want_act(row: Option<WantRow>) -> WantAct {
    match row {
        None | Some(WantRow { grey: true, .. }) => WantAct::Cant,
        Some(WantRow { stop: true, .. }) => WantAct::Whole,
        Some(WantRow { sub: true, .. }) => WantAct::Sub,
        Some(_) => WantAct::Pick,
    }
}

// A menu's rows in their order: the text, its state, its number and its submenu.
unsafe fn menu_rows(menu: HMENU) -> Vec<(String, WantRow, usize, HMENU)> {
    let rows = (0..GetMenuItemCount(Some(menu)).max(0) as u32).filter_map(|pos| {
        let mut buf = [0u16; 512];
        let n = GetMenuStringW(menu, pos, Some(&mut buf), MF_BYPOSITION).max(0) as usize;
        let text = String::from_utf16_lossy(&buf[..n]);
        let mut mi = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_ID | MIIM_SUBMENU | MIIM_STATE, ..Default::default() };
        GetMenuItemInfoW(menu, pos, true, &mut mi).ok()?;
        let row = WantRow { grey: mi.fState.0 & MFS_GRAYED.0 != 0, sub: !mi.hSubMenu.is_invalid(), stop: stop_row(&text) };
        Some((text, row, mi.wID as usize, mi.hSubMenu))
    });
    rows.collect()
}

// The finished ⇄ menu's top row with that letter: its state, its number and its submenu.
unsafe fn want_row(menu: HMENU, letter: char) -> Option<(WantRow, usize, HMENU)> {
    menu_rows(menu).into_iter().find(|r| mnemonic(&r.0) == Some(letter)).map(|(_, row, id, sub)| (row, id, sub))
}

// The numbers that can be picked now, on top or one submenu down: neither the row nor its heading grey, nor a row that
// stops a job.
unsafe fn live_cmds(menu: HMENU) -> Vec<usize> {
    let live = |m: HMENU| menu_rows(m).into_iter().filter(|(_, r, ..)| !r.grey && !r.stop);
    let mut out = Vec::new();
    for (_, row, id, sub) in live(menu) {
        if row.sub {
            out.extend(live(sub).filter(|(_, r, ..)| !r.sub).map(|r| r.2));
        } else {
            out.push(id);
        }
    }
    out
}

// ---------- "What fits the selection" (Ctrl+.), as VS Code's Quick Fix and Finder's Quick Actions ----------

pub(crate) const ID_FIT: usize = 1240; // ⇄ menu: that submenu's grey title, never a command: its help goes by this number

// What is selected, in words, and up to 6 ⇄ commands worth offering for it, those that move files last. By names and
// counts alone, no disk read; what can't run now is left out later (live_cmds). `src`: the menu's own pane ("here").
pub(crate) fn fit_rows(picked: &std::result::Result<Vec<String>, Pick>, no_dirs: bool, all_dirs: bool, here: &str, src: usize) -> ((&'static str, &'static str), Vec<usize>) {
    let (zip, docs) = (ID_PACK_TO + src, FILE_KINDS.iter().position(|k| k.0 == "Documents"));
    let p = match picked {
        Ok(p) => p,
        Err(Pick::Empty) => return (("Nothing selected: this folder", "고른 것 없음: 이 폴더"), vec![ID_USAGE, ID_CHANGED, ID_DUPES, ID_GREP]),
        Err(_) => return (("Selected items", "고른 항목"), vec![]),
    };
    let all = |is: &dyn Fn(&str) -> bool| p.iter().all(|f| is(f));
    let two = p.len() == 2 && all(&has_doc_text);
    let some = |rows: &[(bool, usize)]| rows.iter().filter(|r| r.0).map(|r| r.1).collect::<Vec<_>>();
    if all_dirs {
        (("Folders: {n}", "폴더 {n}개"), vec![zip, ID_UNGROUP])
    } else if !no_dirs {
        (("Files and folders: {n}", "파일·폴더 {n}개"), vec![zip, ID_GROUP])
    } else if p.len() == 1 && joined_name(base_name(&p[0])).is_some() {
        (("First piece of a split file", "나눈 파일의 첫 조각"), vec![ID_JOIN])
    } else if all(&archive_name) {
        (("Archives: {n}", "압축 파일 {n}개"), vec![ID_UNPACK_TO + src])
    } else if all(&shrink_ext) {
        (("Photos: {n}", "사진 {n}개"), vec![ID_PHOTO + 1, ID_PHOTO_PDF, zip, ID_ORG + 1])
    } else if all(&recode_ext) {
        (("Text files: {n}", "텍스트 파일 {n}개"), some(&[(merge_ok(picked, no_dirs, here), ID_MERGE), (true, ID_RECODE), (two, ID_DOCCMP), (true, ID_PRINT)]))
    } else if all(&|f| has_doc_text(f) || kind_index(f) == docs) {
        (("Documents: {n}", "문서 {n}개"), some(&[(two, ID_DOCCMP), (docpics_ok(picked, no_dirs, here), ID_DOC_PICS), (true, ID_PRINT)]))
    } else {
        let many = p.len() > 1;
        (("Files: {n}", "파일 {n}개"), some(&[(true, zip), (many, ID_GROUP), (many, ID_ORG_KIND)]))
    }
}

// fit_rows' commands by names that tell enough on their own ("Here" and "Medium — 1920 px" only do in their submenus).
pub(crate) fn fit_name(id: usize) -> Option<(&'static str, &'static str)> {
    const MONTH: usize = ID_ORG + 1;
    const MEDIUM: usize = ID_PHOTO + 1;
    Some(match id {
        MEDIUM => ("Make smaller copies (1920 px)", "크기 줄인 사본 만들기 (1920px)"),
        ID_PHOTO_PDF => ("Combine into one PDF", "PDF 하나로 묶기"),
        MONTH => ("Move into folders by month", "월별 폴더로 옮겨 정리"),
        ID_ORG_KIND => ("Move into folders by kind (Pictures, Documents, …)", "종류별 폴더로 옮겨 정리 (사진, 문서, …)"),
        ID_GROUP => ("Move into a new folder", "새 폴더로 옮겨 묶기"),
        ID_UNGROUP => ("Move what's inside out to here (the folders go)", "안에 든 것을 여기로 옮겨 꺼내기 (폴더는 없어짐)"),
        ID_JOIN => ("Join the pieces back into one file", "조각을 원래 파일 하나로 합치기"),
        ID_MERGE => ("Combine into one new file", "새 파일 하나로 합치기"),
        ID_RECODE => ("Fix garbled text (UTF-8 copies)", "글자 깨짐 고치기 (UTF-8 사본)"),
        ID_DOCCMP => ("Compare the text of the two", "두 파일의 글 비교"),
        ID_DOC_PICS => ("Save the pictures inside", "안에 든 사진 꺼내기"),
        ID_PRINT => ("Print…", "인쇄…"),
        ID_USAGE => ("What takes up space here", "용량 분석"),
        ID_CHANGED => ("Show recently changed files", "최근에 바뀐 파일 보기"),
        ID_DUPES => ("Find and select duplicate files", "중복 파일 찾아 선택"),
        ID_GREP => ("Find text inside the files", "파일 내용에서 찾기"),
        p if is_pack_pick(p) => ("Pack into a ZIP here", "여기에 ZIP으로 묶기"),
        p if is_unpack_pick(p) => ("Unpack here", "여기에 압축 풀기"),
        _ => return None,
    })
}

pub(crate) fn tr2(t: (&'static str, &'static str)) -> &'static str {
    tr(t.0, t.1)
}

// "Pane &3 (Sage)    R&&D": panes 1–9 underline their number (10–16 stay plain); '&' in a folder name stays a letter.
pub(crate) fn pane_label(word: &str, k: usize, tint: &str, disp: &str) -> String {
    let num = if k < 9 { format!("&{}", k + 1) } else { (k + 1).to_string() };
    let tag = if tint.is_empty() { String::new() } else { format!(" ({tint})") };
    format!("{word} {num}{tag}    {}", disp.replace('&', "&&"))
}

// ⇄ menu numbers for the pane rows: + pane index. The shell helpers (1130…, 3100…) and the favourite / recent
// folders (401… / 501…, paste.rs) share the menu; open_in_pick tells them apart.
pub(crate) const ID_OPEN_TO: usize = 1;
pub(crate) const ID_COPY_TO: usize = 101;
pub(crate) const ID_MOVE_TO: usize = 201;
pub(crate) const ID_SWAP_TO: usize = 301;

#[derive(Debug, PartialEq)]
pub(crate) enum OpenPick {
    Nothing,                     // menu closed
    Open(usize),                 // open in pane k
    Swap(usize),                 // swap places with pane k
    Diff(usize),                 // select the files that differ from pane k's (Shift+F2)
    Lock(usize),                 // navigate together with pane k, or stop (Ctrl+Shift+Y)
    Shell,                      // shell_pick's: which program, checksum, date folders, new folder, WinMerge
    Elsewhere,                   // send_pick's: a favourite / recent folder or "Choose another folder…"
    Send { mv: bool, k: usize }, // copy / move the selection to pane k's folder
    SendAll,                     // copy the selection to every other pane's folder (ID_COPY_ALL)
    MoveLink,                    // the folder to another drive with a link left here, or back (ID_MOVE_LINK)
    Again,                       // the selection to the folder the menu last sent one to (ID_AGAIN)
    Unknown,                     // nothing the menu puts up: a beep, never a copy / move
}

// Same order as before: pane rows, then the shell helpers, then the other folders, then copy / move. A number
// outside every range is Unknown instead of being read as a copy / move to some pane.
pub(crate) fn open_in_pick(p: usize) -> OpenPick {
    let row = |base: usize| (base..base + MAXP).contains(&p).then(|| p - base);
    if p == 0 {
        OpenPick::Nothing
    } else if p == ID_AGAIN {
        OpenPick::Again
    } else if p == ID_COPY_ALL {
        OpenPick::SendAll
    } else if p == ID_MOVE_LINK {
        OpenPick::MoveLink
    } else if let Some(k) = row(ID_OPEN_TO) {
        OpenPick::Open(k)
    } else if let Some(k) = row(ID_SWAP_TO) {
        OpenPick::Swap(k)
    } else if let Some(k) = row(ID_DIFF_TO) {
        OpenPick::Diff(k)
    } else if let Some(k) = row(ID_LOCK_TO) {
        OpenPick::Lock(k)
    } else if is_shell_pick(p) {
        OpenPick::Shell
    } else if send_pick(p).is_some() {
        OpenPick::Elsewhere
    } else if let Some(k) = row(ID_COPY_TO) {
        OpenPick::Send { mv: false, k }
    } else if let Some(k) = row(ID_MOVE_TO) {
        OpenPick::Send { mv: true, k }
    } else {
        OpenPick::Unknown
    }
}

// The ⇄ menu row's icon for command `p` (a submenu heading's: its first_cmd), as Windows 11 Explorer's context
// menu puts one before each action. None: the pane rows (their colour chip instead), titles, numbers it never puts up.
pub(crate) fn menu_glyph(p: usize) -> Option<&'static str> {
    Some(match open_in_pick(p) {
        OpenPick::Again => MI_AGAIN,
        OpenPick::Swap(_) => MI_SWAP,
        OpenPick::Diff(_) => MI_DIFF,
        OpenPick::Lock(_) => ICON_LINK,
        OpenPick::Send { mv: true, .. } | OpenPick::MoveLink => MI_MOVE,
        OpenPick::Send { mv: false, .. } | OpenPick::SendAll => MI_COPY,
        OpenPick::Elsewhere => match send_pick(p)? {
            SendPick::To(true, _) | SendPick::Choose(true) => MI_MOVE,
            SendPick::To(false, _) | SendPick::Choose(false) => MI_COPY,
        },
        OpenPick::Shell => match p {
            ID_INUSE => MI_INUSE,
            ID_UNBLOCK => MI_UNBLOCK,
            ID_HASH => MI_HASH,
            ID_GROUP => MI_GROUP,
            ID_UNGROUP => MI_UNGROUP,
            ID_STAMP => MI_STAMP,
            ID_COPIES => MI_COPY,
            ID_REPLACE => MI_SWAP, // Switch
            ID_LOGIN => MI_LOGIN,
            ID_EMPTY => MI_EMPTY,
            ID_JUNK => MI_JUNK,
            ID_COMPOSE => MI_COMPOSE,
            ID_UNDELETE => MI_UNDELETE,
            ID_UNSYNCED => MI_UNSYNCED,
            ID_CONFLICTS => MI_CONFLICTS,
            ID_FETCH => MI_FETCH,
            ID_FREEUP => MI_FREEUP,
            ID_CHANGED => MI_STAMP, // Recent
            ID_LONGPATH => MI_COMPOSE, // Rename
            ID_DUPES => MI_DUPES,
            ID_OLDVER => MI_STAMP, // Recent
            ID_GREP => ICON_SEARCH,
            ID_USAGE => MI_USAGE,
            ID_LIST | ID_MERGE => MI_LIST,
            ID_CLIPADD => MI_CLIPADD,
            ID_RESTORE => MI_RESTORE,
            ID_PAIRS => ICON_LINK,
            ID_CLIPSEL => MI_CLIPSEL,
            ID_MKLIST => MI_GROUP, // NewFolder
            ID_EXPLORER => MI_EXPLORER,
            ID_WT_TABS => MI_WT,
            ID_LINK => MI_SHORTCUT,
            ID_DOCCMP => MI_DIFF,
            ID_RECODE => MI_RECODE,
            ID_PRINT => MI_PRINT,
            p if is_unpack_pick(p) || is_pack_pick(p) => MI_UNPACK,
            p if is_skel_pick(p) => MI_SKEL,
            p if is_newer_pick(p) => MI_NEWER,
            p if is_fastcopy_pick(p) => MI_COPY,
            p if is_keep_pick(p) => MI_KEEP,
            p if is_have_pick(p) => MI_DIFF,
            p if is_extra_pick(p) => MI_EMPTY, // Delete
            p if is_moved_pick(p) => MI_MOVE,
            p if is_org_pick(p) => MI_ORG,
            p if is_photo_pick(p) || p == ID_PHOTO_CLEAN || p == ID_PHOTO_PDF || p == ID_DOC_PICS || p == ID_SAME || p == ID_THUMBS || p == ID_THUMBS_NEW || is_wall_pick(p) => MI_PHOTO,
            p if is_touch_pick(p) => MI_TOUCH,
            p if is_split_pick(p) => MI_SPLIT,
            _ => MI_WINMERGE, // ID_WM_PAIR and ID_WM_PANE's rows: is_shell_pick's last
        },
        OpenPick::Open(_) | OpenPick::Nothing | OpenPick::Unknown => return None,
    })
}

// The ⇄ menu's top rows get menu_glyph's icon, faint on a grey row; a submenu heading by its first_cmd. Not under
// high contrast: a lit row's highlight there could swallow a fixed-colour icon. `icons` lives until after DestroyMenu.
// Nor on a checked row: Windows may draw only a faint frame around the icon there instead of a ✓.
unsafe fn menu_glyphs(menu: HMENU, icons: &mut MenuGlyphs) {
    if HC_ON.load(Ordering::Relaxed) {
        return;
    }
    for pos in 0..GetMenuItemCount(Some(menu)).max(0) as u32 {
        let mut mi = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_ID | MIIM_SUBMENU | MIIM_STATE, ..Default::default() };
        if GetMenuItemInfoW(menu, pos, true, &mut mi).is_err() || mi.fState.0 & MFS_CHECKED.0 != 0 {
            continue;
        }
        let id = if mi.hSubMenu.is_invalid() { Some(mi.wID as usize).filter(|&id| id != 0) } else { first_cmd(mi.hSubMenu) };
        if let Some(g) = id.and_then(menu_glyph) {
            icons.put_at(menu, pos, g, mi.fState.0 & MFS_GRAYED.0 != 0);
        }
    }
}

// A line and a grey title above the ⇄ menu's next rows; the title's place goes into `starts`.
pub(crate) unsafe fn menu_group(menu: HMENU, title: (&'static str, &'static str), starts: &mut Vec<usize>) {
    _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    starts.push(GetMenuItemCount(Some(menu)).max(0) as usize);
    _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(tr2(title)));
}

// Where a menu of `rows` rows starts new columns so that each has at most `fit` rows: only at group titles
// (`starts`, each with a separator above it that goes away at a break). The fewest columns, then the shortest
// longest one. None: it fits as it is, or no split makes it fit.
fn menu_breaks(rows: usize, starts: &[usize], fit: usize) -> Option<Vec<usize>> {
    if rows <= fit {
        return None;
    }
    let splits = (1u32..1 << starts.len()).filter_map(|mask| {
        let at: Vec<usize> = starts.iter().enumerate().filter(|(i, _)| mask >> i & 1 == 1).map(|(_, &s)| s).collect();
        let from = std::iter::once(0).chain(at.iter().copied());
        let to = at.iter().map(|s| s - 1).chain([rows]);
        let longest = from.zip(to).map(|(a, b)| b - a).max()?;
        (longest <= fit).then_some((at.len(), longest, at))
    });
    splits.min().map(|(_, _, at)| at)
}

// Splits the finished ⇄ menu into columns when it is taller than the screen it opens on (at `at`). It takes
// separators out, so nothing may go by a row's place afterwards.
unsafe fn menu_columns(menu: HMENU, starts: &[usize], at: POINT) {
    let mon = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let Some(dpi) = mon_dpi(mon) else { return };
    if !GetMonitorInfoW(mon, &mut mi).as_bool() {
        return;
    }
    let s = |v: i32| (v * dpi as i32 + 95) / 96;
    let mut ncm = NONCLIENTMETRICSW { cbSize: size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
    if SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS.0, ncm.cbSize, Some(&mut ncm as *mut _ as _), 0, dpi).is_err() {
        return;
    }
    // an estimate: Windows measures the rows only once the menu is up. Separators count as whole rows, to be safe.
    let line = (ncm.lfMenuFont.lfHeight.abs() * 4 + 2) / 3; // a line of text is about a third taller than lfHeight
    let row = (GetSystemMetricsForDpi(SM_CYMENU, dpi) + s(2)).max(line + s(6)).max(s(16 + 6)); // or an icon's
    let rows = GetMenuItemCount(Some(menu)).max(0) as usize;
    // less the border and a row to spare: a menu in columns gets no scroll arrows, so rows past the screen are lost
    let fit = ((mi.rcWork.bottom - mi.rcWork.top - s(8)) / row - 1).max(0) as usize;
    let Some(breaks) = menu_breaks(rows, starts, fit) else { return };
    // columns wider than the screen (long folder paths) would put rows out of reach; a single one only scrolls
    let font = CreateFontIndirectW(&ncm.lfMenuFont);
    let dc = GetDC(None);
    let (mut total, mut widest) = (0, 0);
    for pos in 0..rows {
        if breaks.contains(&pos) {
            total += widest;
            widest = 0;
        }
        let mut buf = [0u16; 512];
        let n = GetMenuStringW(menu, pos as u32, Some(&mut buf), MF_BYPOSITION).max(0) as usize;
        widest = widest.max(text_w(dc, &String::from_utf16_lossy(&buf[..n]), font) + s(72)); // + icon, margins, submenu arrow
    }
    ReleaseDC(None, dc);
    _ = DeleteObject(font.into());
    if total + widest > mi.rcWork.right - mi.rcWork.left {
        return;
    }
    // from the last one: taking a separator out moves the rows below it
    for &pos in breaks.iter().rev() {
        let item = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_FTYPE, fType: MFT_MENUBARBREAK, ..Default::default() };
        if SetMenuItemInfoW(menu, pos as u32, true, &item).is_ok() {
            _ = RemoveMenu(menu, pos as u32 - 1, MF_BYPOSITION);
        }
    }
}

// `keys`: opened with Ctrl+M, so a live "Again" row comes up lit and Enter sends there (a click lights nothing).
// `want`: one top item by its letter, run without the menu where it can be (want_act).
pub(crate) unsafe fn open_in_menu(h: HWND, src: usize, keys: bool, want: Option<char>) {
    open_in_menu_as(h, src, keys, want, false)
}

// Ctrl+.: only the submenu of what fits pane src's selection. With nothing in it the status line says why; never the
// whole menu, where a second '.' would be "Again".
pub(crate) unsafe fn fit_menu(src: usize) {
    if let Some(h) = app(|a| a.panes[src].as_ref().map(|p| p.hwnd)) {
        open_in_menu_as(h, src, false, None, true)
    }
}

unsafe fn open_in_menu_as(h: HWND, src: usize, keys: bool, want: Option<char>, only_fit: bool) {
    // (pane, shown name, folder it held when the menu opened, colour label)
    let items = app(|a| {
        let live = a.panes.iter().enumerate().take(a.s.panes());
        let live = live.filter(|(k, _)| *k != src);
        live.filter_map(|(k, p)| Some((k, p.as_ref()?.disp.clone(), a.s.paths[k].clone(), a.s.tints[k]))).collect::<Vec<_>>()
    });
    // favourite and recent folders the copy / move submenus offer besides the panes (menu numbers 401… / 501…)
    let (here, targets) = app(|a| {
        let mut shown: Vec<String> = items.iter().map(|(_, _, path, _)| path.clone()).collect();
        shown.push(a.s.paths[src].clone());
        (a.s.paths[src].clone(), send_targets(&shown, &a.s.favs, &a.s.recent))
    });
    // "Pane &3 (Sage)    C:\work"
    let label = |k: usize, t: u8, disp: &str| HSTRING::from(pane_label(tr("Pane", "패널"), k, if t == 0 { "" } else { tint_name(t) }, disp));
    let arr = view_of::<IFolderView2>(src).and_then(|fv| fv.GetSelection(false).ok());
    let count = arr.as_ref().and_then(|a| a.GetCount().ok()).unwrap_or(0);
    let picked = sel_paths(arr.as_ref());
    // checksum (up to HASH_MAX, checked in shell_menu) and date folders: only a selection of files (ZIPs count
    // as files), judged from the attributes the view already holds
    let attr = |k: u32| unsafe { arr.as_ref()?.GetItemAt(k).ok()?.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).ok() };
    let no_dirs = picked.is_ok() && (0..count).all(|k| attr(k).is_some_and(|f| !real_folder(f.0)));
    // the folders' own dates: only a selection of folders
    let all_dirs = picked.is_ok() && !no_dirs && (0..count).all(|k| attr(k).is_some_and(|f| real_folder(f.0)));
    // items with no file path (a phone's, inside a ZIP): no commands that need paths, but they can be copied
    let bare = picked.as_ref().is_err_and(|why| items_ok(why, &here, || arr.as_ref().is_some_and(|a| all_copyable(a))));
    // the folder the menu last sent a selection to, as it stood now: (move, folder, can go there)
    let again = match &picked {
        Ok(srcs) => app(|a| a.last_send.clone()).and_then(|last| Some((last.0, again_row(Some(&last), &here, srcs, &src_keys(srcs))?, last.1))),
        Err(_) => None,
    };
    // the panes' folders "All other panes" copies to, as the menu shows them
    let all = picked.as_ref().map_or(Vec::new(), |srcs| all_targets(srcs, &src_keys(srcs), &here, items.iter().map(|(k, _, path, _)| (*k, path.as_str()))));
    let Ok(menu) = CreatePopupMenu() else { return };
    if let (Some((mv, live, dst)), Ok(srcs)) = (&again, &picked) {
        let text = tr2(if *mv { M_AGAIN_MOVE } else { M_AGAIN_COPY }).replace("{n}", &srcs.len().to_string()).replace("{to}", &short_name(dst).replace('&', "&&"));
        _ = AppendMenuW(menu, if *live { MF_STRING } else { MF_STRING | MF_GRAYED }, ID_AGAIN, &HSTRING::from(text));
    }
    // its heading now, so that the places shell_menu notes stay right; its rows once the rest is there to look at
    let fit_at = GetMenuItemCount(Some(menu)).max(0) as u32;
    let Ok(fit) = CreatePopupMenu() else {
        _ = DestroyMenu(menu);
        return;
    };
    _ = AppendMenuW(menu, MF_POPUP, fit.0 as usize, &HSTRING::from(tr2(M_FIT)));
    _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(tr("Open the selected folder(s) (or this one) in:", "선택한 폴더(없으면 현재 폴더)를 열 패널:")));
    _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    for (k, disp, _, t) in &items {
        _ = AppendMenuW(menu, MF_STRING, ID_OPEN_TO + k, &label(*k, *t, disp));
    }
    _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    if let Ok(sub) = CreatePopupMenu() {
        for (k, disp, _, t) in &items {
            _ = AppendMenuW(sub, MF_STRING, ID_SWAP_TO + k, &label(*k, *t, disp));
        }
        if items.is_empty() {
            // a grey filler row (the heading is grey, so it never shows) lets the status line tell what this is
            _ = AppendMenuW(sub, MF_STRING | MF_GRAYED, ID_SWAP_TO + src, &HSTRING::from(tr2(M_SWAP)));
        }
        let flags = if items.is_empty() { MF_POPUP | MF_GRAYED } else { MF_POPUP };
        _ = AppendMenuW(menu, flags, sub.0 as usize, &HSTRING::from(tr2(M_SWAP)));
    }
    if let Ok(sub) = CreatePopupMenu() {
        lock_rows(sub, src, &items);
        // grey with no row to pick: no other pane, or no pair of folders on disk (a linked pane can always unlink)
        let open = app(|a| lock_partner(a, src).is_some()) || (disk_parts(&here).is_some() && items.iter().any(|(_, _, p, _)| disk_parts(p).is_some()));
        if items.is_empty() {
            _ = AppendMenuW(sub, MF_STRING | MF_GRAYED, ID_LOCK_TO + src, &HSTRING::from(tr2(M_LOCK)));
        }
        let flags = if open { MF_POPUP } else { MF_POPUP | MF_GRAYED };
        _ = AppendMenuW(menu, flags, sub.0 as usize, &HSTRING::from(tr2(M_LOCK)));
    }
    match &picked {
        Err(why) if !bare => {
            _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(pick_text(why)));
        }
        _ => {
            let keys = picked.as_deref().map_or(Vec::new(), src_keys);
            let titles = [
                (false, ID_COPY_TO, tr2(M_COPY).replace("{n}", &count.to_string())),
                (true, ID_MOVE_TO, tr2(M_MOVE).replace("{n}", &count.to_string())),
            ];
            // no move for items with no file path: it would delete the originals on the phone
            for (mv, base, title) in titles.into_iter().filter(|t| !(bare && t.0)) {
                let Ok(sub) = CreatePopupMenu() else { continue };
                for (k, disp, path, t) in &items {
                    let ok = match &picked {
                        Ok(srcs) => is_fs(path) && send_mode(srcs, path, mv).is_some(),
                        Err(_) => items_to(&here, path),
                    };
                    let flags = if ok { MF_STRING } else { MF_STRING | MF_GRAYED };
                    _ = AppendMenuW(sub, flags, base + k, &label(*k, *t, disp));
                }
                if !mv && all.len() > 1 {
                    _ = AppendMenuW(sub, MF_STRING, ID_COPY_ALL, &HSTRING::from(tr2(M_COPY_ALL).replace("{n}", &all.len().to_string())));
                }
                // then folders no pane shows: favourites, recent folders, any other
                if !items.is_empty() {
                    _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
                }
                let first = if mv { ID_SEND_MOVE } else { ID_SEND_COPY };
                for (n, (fav, path)) in targets.iter().enumerate() {
                    if n == 0 || (!fav && targets[n - 1].0) {
                        let head = if *fav { tr("Favourites", "즐겨찾기") } else { tr("Recent folders", "최근 폴더") };
                        _ = AppendMenuW(sub, MF_STRING | MF_GRAYED, 0, &HSTRING::from(head));
                    }
                    let ok = match &picked {
                        Ok(srcs) => send_check(srcs, &keys, path, mv).is_some(),
                        Err(_) => items_to(&here, path),
                    };
                    let flags = if ok { MF_STRING } else { MF_STRING | MF_GRAYED };
                    _ = AppendMenuW(sub, flags, first + n, &HSTRING::from(folder_label(path)));
                }
                if !targets.is_empty() {
                    _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
                }
                let choose = if mv { ID_CHOOSE_MOVE } else { ID_CHOOSE_COPY };
                _ = AppendMenuW(sub, MF_STRING, choose, &HSTRING::from(tr2(M_CHOOSE)));
                if let Some(row) = picked.as_ref().ok().filter(|_| mv).and_then(|srcs| link_row(srcs, all_dirs)) {
                    _ = AppendMenuW(sub, MF_STRING, ID_MOVE_LINK, &HSTRING::from(tr2(row)));
                }
                _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, &HSTRING::from(title));
            }
        }
    }
    let others: Vec<(usize, HSTRING, String)> = items.iter().map(|(k, disp, path, t)| (*k, label(*k, *t, disp), path.clone())).collect();
    let mut starts = Vec::new();
    let wm = shell_menu(menu, src, &picked, no_dirs, all_dirs, &others, &mut starts);
    let (title, mut fits) = fit_rows(&picked, no_dirs, all_dirs, &here, src);
    let live = live_cmds(menu);
    fits.retain(|id| live.contains(id));
    // dashes around the title: one starting with a count would answer to its digit
    _ = AppendMenuW(fit, MF_STRING | MF_GRAYED, ID_FIT, &HSTRING::from(format!("— {} —", tr2(title).replace("{n}", &count.to_string()))));
    for (k, (id, name)) in fits.iter().filter_map(|&id| Some((id, fit_name(id)?))).enumerate() {
        _ = AppendMenuW(fit, MF_STRING, id, &HSTRING::from(format!("&{}  {}", k + 1, tr2(name))));
    }
    _ = AppendMenuW(fit, MF_SEPARATOR, 0, PCWSTR::null());
    _ = AppendMenuW(fit, MF_STRING | MF_GRAYED, 0, &HSTRING::from(tr("— Every item: Ctrl+M —", "— 모든 기능: Ctrl+M —")));
    if fits.is_empty() {
        _ = EnableMenuItem(menu, fit_at, MF_BYPOSITION | MF_GRAYED); // grey, not gone: the rows below keep their places
    }
    let mut icons = MenuGlyphs::new(app(|a| a.dpi)); // dropped after DestroyMenu
    menu_glyphs(menu, &mut icons);
    menu_glyphs(fit, &mut icons);
    // a labelled pane's rows (open, swap, copy, move, compare) start with its colour; found in the submenus by
    // their numbers, which the whole menu never repeats (fit_rows' do, but those are this pane's own, not in `items`)
    let mut chips = MenuSwatches::new(app(|a| a.dpi)); // dropped after DestroyMenu
    for (k, _, _, t) in &items {
        if let Some(c) = tint_color(*t) {
            for base in [ID_OPEN_TO, ID_SWAP_TO, ID_COPY_TO, ID_MOVE_TO, ID_DIFF_TO, ID_HAVE_TO, ID_LOCK_TO, ID_WM_PANE, ID_UNPACK_TO, ID_SKEL_TO, ID_PACK_TO, ID_NEWER_TO, ID_KEEP_TO, ID_EXTRA_TO, ID_MOVED_TO, ID_FASTCOPY_TO] {
                chips.put(menu, base + k, Some(c));
            }
        }
    }
    let mut rc = RECT::default();
    if let Some(b) = pane_ctl(src, ID_OPEN_IN) {
        _ = GetWindowRect(b, &mut rc);
    }
    menu_columns(menu, &starts, POINT { x: rc.left, y: rc.bottom }); // after the icons, which go by place
    // Ctrl+M with a live "Again" row: it comes up lit, so Enter sends there (as open_note_log, only with the main
    // window shown and in front: a menu that fails to open must not leave the ↓ to move the list's selection)
    let main = app(|a| a.main);
    if keys
        && again.as_ref().is_some_and(|(_, live, _)| *live)
        && IsWindowVisible(main).as_bool()
        && !IsIconic(main).as_bool()
        && IsWindowEnabled(main).as_bool()
        && GetActiveWindow() == main
    {
        _ = PostMessageW(Some(h), WM_KEYDOWN, WPARAM(VK_DOWN.0 as usize), LPARAM(0)); // taken by the menu's loop
    }
    // the lit item's help on the status line while it's up (Ctrl+M opens it here too)
    let state = OpenInState {
        picked: picked.as_ref().map(|p| p.len()).map_err(|why| *why),
        no_dirs,
        archive: picked.as_ref().is_ok_and(|p| p.iter().any(|f| archive_name(f))),
        on_disk: is_fs(&here),
        alone: items.is_empty(),
        busy: hash_busy().is_some() || dupes_busy().is_some(),
        no_unblock: zone_policy_hidden(),
        merge: merge_ok(&picked, no_dirs, &here),
        docs: docpics_ok(&picked, no_dirs, &here),
        walls: !wall_photos(&picked, no_dirs, &here).is_empty(),
        login: no_login(&picked),
    };
    let (mut shown, mut direct) = (menu, None);
    if only_fit {
        if fits.is_empty() {
            _ = DestroyMenu(menu);
            let why = grey_why(ID_FIT, true, &state, KO.load(Ordering::Relaxed)).unwrap_or(tr("Nothing here fits the selection right now", "지금 고른 것에 맞는 기능이 없음"));
            return warn(format!("{why} · {}", tr("every item: Ctrl+M", "모든 기능: Ctrl+M")));
        }
        shown = fit;
    }
    if let Some(letter) = want {
        let row = want_row(menu, letter); // only now: menu_columns moves the rows
        match (want_act(row.map(|r| r.0)), row) {
            (WantAct::Pick, Some((_, id, _))) => direct = Some(id as i32),
            (WantAct::Sub, Some((_, _, sub))) => shown = sub,
            (WantAct::Whole, _) => {}
            (_, row) => {
                let why = match (row, &picked) {
                    (Some((r, id, sub)), _) => {
                        let id = if r.sub { first_cmd(sub) } else { Some(id) };
                        id.and_then(|id| grey_why(id, r.sub, &state, KO.load(Ordering::Relaxed)))
                    }
                    // copy and move: what the menu says in the missing row's place
                    (None, Err(why)) if [M_COPY.0, M_MOVE.0].iter().any(|m| mnemonic(m) == Some(letter)) => Some(pick_text(why)),
                    (None, _) => None,
                };
                _ = DestroyMenu(menu);
                return warn(why.unwrap_or(tr("Not available right now", "지금은 쓸 수 없음")).into());
            }
        }
    }
    let track = || TrackPopupMenu(shown, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, rc.left, rc.bottom, None, h, None).0;
    let pick = direct.unwrap_or_else(|| with_menu_help(HelpMenu::OpenIn(state), track));
    // picked with Enter: its auto-repeats would open a file in the list that gets the focus next
    if GetKeyState(VK_RETURN.0 as i32) < 0 {
        app(|a| a.held = Some(VK_RETURN.0));
    }
    _ = DestroyMenu(menu);
    let p = pick as usize;
    match (open_in_pick(p), picked) {
        (OpenPick::Nothing, _) => {}
        (OpenPick::Open(k), _) => open_in(src, k),
        (OpenPick::Swap(k), _) => swap_panes(src, k),
        (OpenPick::Diff(k), _) => diff_pick(src, k, &here, &others),
        (OpenPick::Lock(k), _) => lock_pair(src, k),
        (OpenPick::Shell, picked) => shell_pick(h, src, p, picked, wm, &others),
        (OpenPick::Elsewhere, picked) => {
            let sent = match (send_pick(p), picked) {
                (Some(SendPick::To(mv, n)), Ok(srcs)) => targets.get(n).is_some_and(|(_, dst)| send_elsewhere(srcs, dst, mv)),
                (Some(SendPick::To(false, n)), Err(_)) if bare => targets.get(n).is_some_and(|(_, dst)| send_items(arr.as_ref(), &here, dst)),
                (Some(SendPick::Choose(mv)), picked) if picked.is_ok() || (bare && !mv) => {
                    let owner = app(|a| a.main);
                    let sent = match choose_folder(owner, &here, mv) {
                        Ok(None) => true, // cancelled
                        // the picker opens at this folder: confirming it at once (or an Enter repeat) would
                        // copy a "- Copy" beside the originals
                        Ok(Some(dst)) => match picked {
                            Ok(srcs) => !same_dir(&dst, &here) && send_elsewhere(srcs, &dst, mv),
                            Err(_) => send_items(arr.as_ref(), &here, &dst),
                        },
                        Err(_) => false,
                    };
                    focus_view(src);
                    sent
                }
                _ => false,
            };
            if !sent {
                fail(Fail::SendCant, "");
            }
        }
        (OpenPick::Send { mv, k }, picked) => {
            // only to the folder the menu showed, and only the whole selection it counted
            let shown = items.iter().find(|(i, ..)| *i == k).map(|(_, _, path, _)| path.clone());
            // a pane still on the last session's folder (the menu named that one) holds another in paths[k]: not there
            let Some(dst) = shown.filter(|s| *s == app(|a| a.s.paths[k].clone()) && !stale(k)) else {
                fail(Fail::SendChanged, "");
                return;
            };
            let sent = match picked {
                Ok(srcs) => send_mode(&srcs, &dst, mv).is_some_and(|rename| start_copy(srcs, dst.clone(), rename, mv)),
                Err(_) => bare && !mv && send_items(arr.as_ref(), &here, &dst),
            };
            if sent {
                app(|a| a.last_send = Some((mv, dst))); // the next ⇄ menu's "Again" row
            } else {
                fail(Fail::SendCant, "");
            }
        }
        (OpenPick::SendAll, picked) => {
            // every one of them still in its pane as the menu showed it (as Send asks of its one), or nothing goes
            if all.iter().any(|(k, dst)| app(|a| a.s.paths[*k] != *dst) || stale(*k)) {
                fail(Fail::SendChanged, "");
            } else if let Ok(srcs) = picked {
                send_all(srcs, all.into_iter().map(|t| t.1).collect());
            }
        }
        (OpenPick::MoveLink, Ok(srcs)) => move_link_pick(src, srcs),
        (OpenPick::MoveLink, Err(_)) => {}
        // the folder the row named (gone since, or not reachable: the copy says so, as any send)
        (OpenPick::Again, Ok(srcs)) => match again {
            Some((mv, true, dst)) if send_elsewhere(srcs, &dst, mv) => {}
            _ => fail(Fail::SendCant, ""),
        },
        (OpenPick::Again, Err(_)) => {}
        (OpenPick::Unknown, _) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// Right-click on a pane header: colour label from the selection colour presets, saved with the session.
pub(crate) unsafe fn tint_menu(h: HWND, i: usize, at: POINT) {
    let dpi = app(|a| a.dpi);
    let mut chips = MenuSwatches::new(dpi); // dropped after DestroyMenu
    let Ok(menu) = CreatePopupMenu() else { return };
    _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(tr("Pane colour", "패널 색")));
    _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    tint_rows(menu, &mut chips, i, 1);
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, at.x, at.y, None, h, None).0;
    _ = DestroyMenu(menu);
    if pick > 0 {
        set_tint(h, i, pick as u8 - 1);
    }
}

// Pane i's colour rows (None, then the six) with their chips and the current one checked, ids base..base + 6.
// `chips` must outlive the menu.
pub(crate) unsafe fn tint_rows(menu: HMENU, chips: &mut MenuSwatches, i: usize, base: usize) {
    let cur = app(|a| a.s.tints[i]);
    for k in 0..=6u8 {
        let flags = if k == cur { MF_STRING | MF_CHECKED } else { MF_STRING };
        let name = if k == 0 { tr("None", "없음") } else { tint_name(k) };
        _ = AppendMenuW(menu, flags, base + k as usize, &HSTRING::from(name));
        chips.put(menu, base + k as usize, tint_color(k)); // None: an empty chip
    }
}

pub(crate) unsafe fn set_tint(h: HWND, i: usize, k: u8) {
    app(|a| a.s.tints[i] = k);
    repaint_header(h);
    check_dirty();
}

// A folder menu's pick and how it opens (pick_intent): Ctrl+click behind, Ctrl+Shift+click in front. The key state
// is the menu's last message's, the pick. A Ctrl already down when the menu came up never counts: its release
// can't be seen inside TrackPopupMenu's own loop.
pub(crate) unsafe fn menu_pick(track: impl FnOnce() -> i32) -> (i32, (Open, bool)) {
    let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
    let held = down(VK_CONTROL);
    let pick = track();
    (pick, pick_intent(down(VK_CONTROL), down(VK_SHIFT), held))
}

// Alt+↓ or right-click on ← / →: folders recently visited in any pane, opened in this one (Ctrl+click: a new tab).
pub(crate) unsafe fn recent_menu(i: usize) {
    let Some(h) = app(|a| a.panes[i].as_ref().map(|p| p.hwnd)) else { return };
    let (items, ix, dpi) = app(|a| {
        let items = recent_items(&a.s.recent, &a.s.paths[i]);
        let ix: Vec<i32> = items.iter().map(|p| menu_icon_of(a, p, -1)).collect();
        (items, ix, a.dpi)
    });
    let mut icons = MenuIcons::new(dpi); // dropped after DestroyMenu
    let Ok(menu) = CreatePopupMenu() else { return };
    if items.is_empty() {
        _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(tr("No recent folders yet", "최근 폴더가 아직 없습니다")));
    }
    for (k, p) in items.iter().enumerate() {
        // "name<tab>parent"; drive roots and share roots show whole
        _ = AppendMenuW(menu, MF_STRING, k + 1, &HSTRING::from(folder_label(p)));
        icons.put(menu, k + 1, ix[k]);
    }
    let mut rc = RECT::default();
    if let Some(b) = pane_ctl(i, ID_BACK) {
        _ = GetWindowRect(b, &mut rc);
    }
    let (pick, (how, off)) = menu_pick(|| TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, rc.left, rc.bottom, None, h, None).0);
    _ = DestroyMenu(menu);
    if let Some(p) = items.get((pick as usize).wrapping_sub(1)) {
        open_folder_as(i, p, how, off); // here: go_near, as before (a gone folder: its nearest parent)
    }
    focus_view(i);
}

// ---------- Ctrl+\: the folders above (Finder's Cmd+click on the title, Explorer's folded address bar) ----------

pub(crate) struct UpRow {
    pub(crate) label: String,
    pub(crate) path: String,
    pub(crate) child: Option<String>, // the folder in it on the way down here, selected there
}

// The folders above `path`, nearest first: 1 … 9, later ones with no key (a figure space, as place_rows), the drive or
// share always on '\' and This PC on 0. Empty for shell places (This PC, the Recycle Bin, search results …).
pub(crate) fn up_rows(path: &str, ko: bool) -> Vec<UpRow> {
    let c = crumbs(path);
    if c.is_empty() {
        return Vec::new();
    }
    let mut rows: Vec<UpRow> = (0..c.len() - 1)
        .rev()
        .enumerate()
        .map(|(n, k)| {
            let name = c[k].0.replace('&', "&&");
            let label = match n {
                _ if k == 0 => format!("&\\  {name}"),
                0..=8 => format!("&{}  {name}", n + 1),
                _ => format!("\u{2007}  {name}"),
            };
            UpRow { label, path: c[k].1.clone(), child: Some(c[k + 1].0.clone()) }
        })
        .collect();
    rows.push(UpRow { label: format!("&0  {}", if ko { "내 PC" } else { "This PC" }), path: THIS_PC.into(), child: None });
    rows
}

// Ctrl+\ in pane i: its menu opens when the keys are let go (UP_KEY); a place with no folders above says so.
pub(crate) unsafe fn up_key(i: usize) {
    if app(|a| crumbs(&a.s.paths[i]).is_empty()) {
        warn(tr("No parent folders to list here", "이 위치에는 상위 폴더 목록이 없음").into());
    } else {
        UP_KEY.set(Some(i));
    }
}

// Pane i's folders above as a menu under its address bar; nothing is read from a disk or share to show it. The picked
// one opens as a recent folder does, with the folder come up from selected.
pub(crate) unsafe fn up_menu(i: usize) {
    let Some(h) = app(|a| a.panes[i].as_ref().map(|p| p.hwnd)) else { return };
    let (rows, ix, main, dpi) = app(|a| {
        let rows = up_rows(&a.s.paths[i], KO.load(Ordering::Relaxed));
        let ix: Vec<i32> = rows.iter().map(|r| menu_icon_of(a, &r.path, -1)).collect();
        (rows, ix, a.main, a.dpi)
    });
    let mut icons = MenuIcons::new(dpi); // dropped after DestroyMenu
    let Ok(menu) = CreatePopupMenu() else { return };
    for (k, r) in rows.iter().enumerate() {
        _ = AppendMenuW(menu, MF_STRING, k + 1, &HSTRING::from(r.label.as_str()));
        icons.put(menu, k + 1, ix[k]);
    }
    let mut rc = RECT::default();
    if let Some(e) = pane_ctl(i, ID_EDIT) {
        _ = GetWindowRect(e, &mut rc);
    }
    let (pick, (how, off)) = menu_pick(|| TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, rc.left, rc.bottom, None, h, None).0);
    _ = DestroyMenu(menu);
    let row = rows.get((pick as usize).wrapping_sub(1));
    let went = row.is_some_and(|r| open_folder_as(i, &r.path, how, off));
    focus_view(i);
    // only once it opened in this tab: not a new tab, nor a share that hasn't answered yet
    if let Some(UpRow { path, child: Some(name), .. }) = row.filter(|_| went && how == Open::Here) {
        pick_later(main, i, path.clone(), name.clone(), Duration::from_secs(5));
    }
}

// Ctrl+G: Windows' own folders, as Finder's Go menu or Directory Opus' Go. None in a row is a separator.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum GoTarget {
    Known(&'static GUID),
    Place(&'static str), // a parsing name, as on_nav records it (a.s.paths)
    Temp,
    OpenDocs,    // not a folder: a second menu of the documents other apps have open now
    RecentFiles, // not a folder: a second menu of the files other apps opened lately
    NewFiles,    // not a folder: a second menu of the files that came into Downloads and Screenshots last
    RunningApps, // not a folder: a second menu of the apps open on the taskbar, each shown in its program's folder
    WinFolders,  // not a folder: a second menu of Windows' own hidden folders (WIN_FOLDERS)
}

pub(crate) fn go_targets(ko: bool) -> Vec<Option<(&'static str, GoTarget)>> {
    use GoTarget::*;
    let rows: [Option<(&str, &str, GoTarget)>; 19] = [
        Some(("&Home", "홈(&H)", Known(&FOLDERID_Profile))),
        Some(("&Desktop", "바탕 화면(&D)", Known(&FOLDERID_Desktop))),
        Some(("D&ocuments", "문서(&O)", Known(&FOLDERID_Documents))),
        Some(("Down&loads", "다운로드(&L)", Known(&FOLDERID_Downloads))),
        Some(("&Pictures", "사진(&P)", Known(&FOLDERID_Pictures))),
        Some(("&Music", "음악(&M)", Known(&FOLDERID_Music))),
        Some(("&Videos", "동영상(&V)", Known(&FOLDERID_Videos))),
        None,
        Some(("This P&C", "내 PC(&C)", Place(THIS_PC))),
        Some(("&Recycle Bin", "휴지통(&R)", Place(RECYCLE_BIN))),
        None,
        Some(("&Temporary folder", "임시 폴더(&T)", Temp)),
        Some(("&AppData", "AppData(&A)", Known(&FOLDERID_RoamingAppData))),
        None,
        Some(("Docum&ents open in other apps", "다른 앱에 열린 문서(&E)", OpenDocs)),
        Some(("Recent &files", "최근 파일(&F)", RecentFiles)),
        Some(("&New downloads and screenshots", "새로 받은 파일·캡처(&N)", NewFiles)),
        Some(("Running app&s", "실행 중인 앱(&S)", RunningApps)),
        Some(("&Windows folders", "Windows 폴더(&W)", WinFolders)),
    ];
    rows.into_iter().map(|r| r.map(|(en, k, t)| (if ko { k } else { en }, t))).collect()
}

// Ctrl+G, W: folders Windows keeps out of sight (shell:startup, shell:sendto …), as Directory Opus' Go > Windows
// folders; (English, Korean, known folder), row k underlined by the digit k + 1.
pub(crate) static WIN_FOLDERS: [(&str, &str, &GUID); 9] = [
    ("Startup", "시작 프로그램", &FOLDERID_Startup),
    ("All users' startup", "모든 사용자 시작 프로그램", &FOLDERID_CommonStartup),
    ("Start menu programs", "시작 메뉴 프로그램", &FOLDERID_Programs),
    ("All users' Start menu", "모든 사용자 시작 메뉴", &FOLDERID_CommonPrograms),
    ("Send to", "보내기", &FOLDERID_SendTo),
    ("Local AppData", "로컬 AppData", &FOLDERID_LocalAppData),
    ("ProgramData", "ProgramData", &FOLDERID_ProgramData),
    ("Program Files", "Program Files", &FOLDERID_ProgramFiles),
    ("Windows", "Windows", &FOLDERID_Windows),
];

// A label's underlined letter, upper case ("Down&loads" → L).
pub(crate) fn go_letter(label: &str) -> Option<char> {
    label.split_once('&').and_then(|(_, r)| r.chars().next()).map(|c| c.to_ascii_uppercase())
}

// The menu position a typed character picks: the letter itself or, with Ctrl held, its control code (Ctrl+L = 0x0C).
// Without Ctrl a control code is a plain key (Backspace = 0x08, Tab = 0x09) and picks nothing.
pub(crate) fn go_pick_char(rows: &[Option<(&str, GoTarget)>], ch: u16, ctrl: bool) -> Option<usize> {
    let c = match ch {
        0x01..=0x1A if ctrl => char::from(b'A' + (ch - 1) as u8),
        0x00..=0x1F => return None,
        _ => char::from_u32(ch as u32)?.to_ascii_uppercase(),
    };
    rows.iter().position(|r| r.is_some_and(|(l, _)| go_letter(l) == Some(c)))
}

// A folder path without its trailing backslash, a drive root kept whole (C:\).
fn go_trim(p: &str) -> String {
    let t = p.trim_end_matches('\\');
    if t.ends_with(':') {
        format!("{t}\\")
    } else {
        t.to_string()
    }
}

pub(crate) unsafe fn go_path(t: GoTarget) -> Option<String> {
    match t {
        GoTarget::Place(p) => Some(p.to_string()),
        GoTarget::Temp => Some(go_trim(&std::env::temp_dir().to_string_lossy())).filter(|p| !p.is_empty()),
        GoTarget::OpenDocs | GoTarget::RecentFiles | GoTarget::NewFiles | GoTarget::RunningApps | GoTarget::WinFolders => None,
        // DONT_VERIFY: a folder moved to a share or OneDrive is not probed (no wait); a missing one beeps when picked
        GoTarget::Known(id) => {
            let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            s.map(|s| go_trim(&s)).filter(|s| !s.is_empty())
        }
    }
}

// A pane's folder on the very first start (first_run_paths): the known folder's path only when it is on a local
// drive and there. A folder redirected to a share or a mapped drive is not looked at (This PC instead): before the
// window is up, an unreachable server would hold the first start for seconds with nothing on screen.
pub(crate) unsafe fn first_run_dir(seed: Seed) -> Option<String> {
    let id = match seed {
        Seed::Documents => &FOLDERID_Documents,
        Seed::Downloads => &FOLDERID_Downloads,
        Seed::Desktop => &FOLDERID_Desktop,
    };
    let p = go_path(GoTarget::Known(id))?;
    (on_local_drive(&p) && Path::new(&p).is_dir()).then_some(p)
}

// A path on a fixed or removable drive letter: reading it can't wait on a server.
pub(crate) unsafe fn on_local_drive(p: &str) -> bool {
    p.get(1..3) == Some(":\\") && matches!(GetDriveTypeW(&HSTRING::from(&p[..3])), 2 | 3) // DRIVE_REMOVABLE, DRIVE_FIXED
}

// A known folder's own icon from its registered definition ("%SystemRoot%\system32\imageres.dll,-184" for Downloads),
// as a system image list index; -1 when it has none (Home, AppData) or the shell fails. Only the definition is read,
// never the folder, so one moved to a share is no wait. Asked once per folder; outside app(..).
unsafe fn known_icon(id: &GUID) -> i32 {
    thread_local! {
        static KNOWN: RefCell<Vec<(GUID, i32)>> = const { RefCell::new(Vec::new()) };
    }
    if let Some(n) = KNOWN.with(|k| k.borrow().iter().find(|e| e.0 == *id).map(|e| e.1)) {
        return n;
    }
    let n = known_icon_ask(id).unwrap_or(-1);
    KNOWN.with(|k| k.borrow_mut().push((*id, n)));
    n
}

unsafe fn known_icon_ask(id: &GUID) -> Option<i32> {
    let kfm: IKnownFolderManager = CoCreateInstance(&KnownFolderManager, None, CLSCTX_INPROC_SERVER).ok()?;
    let kf = kfm.GetFolder(id).ok()?;
    let mut d = KNOWNFOLDER_DEFINITION::default();
    let got = kf.GetFolderDefinition(&mut d).is_ok();
    let icon = (got && !d.pszIcon.is_null()).then(|| d.pszIcon.to_string().ok()).flatten();
    // FreeKnownFolderDefinitionFields is a header inline: each string the definition holds, freed here
    for s in [d.pszName, d.pszDescription, d.pszRelativePath, d.pszParsingName, d.pszTooltip, d.pszLocalizedName, d.pszIcon, d.pszSecurity] {
        if !s.is_null() {
            CoTaskMemFree(Some(s.0 as _));
        }
    }
    let (file, at) = icon_location(&icon?, |v| std::env::var(v).ok())?;
    let n = Shell_GetCachedImageIndexW(&HSTRING::from(file), at, 0);
    (n >= 0).then_some(n)
}

// A registered icon location ("%SystemRoot%\system32\imageres.dll,-184", maybe quoted, maybe without the index)
// → (its file, %NAME% expanded by `var` and left as it is when unknown, as ExpandEnvironmentStrings; the index).
pub(crate) fn icon_location(s: &str, var: impl Fn(&str) -> Option<String>) -> Option<(String, i32)> {
    let s = s.trim();
    let (file, at) = match s.rsplit_once(',').map(|(f, n)| (f, n.trim().parse::<i32>())) {
        Some((f, Ok(n))) => (f, n),
        _ => (s, 0),
    };
    let file = file.trim().trim_matches('"').trim();
    if file.is_empty() {
        return None;
    }
    Some((expand_vars(file, var), at))
}

// %NAME% expanded by `var`, left as it is when unknown (as ExpandEnvironmentStrings does).
pub(crate) fn expand_vars(file: &str, var: impl Fn(&str) -> Option<String>) -> String {
    let (mut out, mut rest) = (String::new(), file);
    while let Some(a) = rest.find('%') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        match after.find('%').filter(|&b| b > 0).and_then(|b| Some((var(&after[..b])?, b))) {
            Some((v, b)) => {
                out.push_str(&v);
                rest = &after[b + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

// Set while the Ctrl+G menu is open, for its WM_MENUCHAR (Ctrl still held while the letter is typed).
static GO_OPEN: AtomicBool = AtomicBool::new(false);
// Set while one of its second menus is open, to the control code of the letter that opened it (open documents,
// Ctrl+G, E: 0x05; recent files, F: 0x06; new files, N: 0x0E; running apps, S: 0x13; Windows folders, W: 0x17): that Ctrl+letter still held repeats there; 0 when none is open.
static SUB_OPEN: AtomicU32 = AtomicU32::new(0);

// The pane window's WM_MENUCHAR while the Ctrl+G menu is open: Ctrl+letter picks as the letter alone would.
// None: not this menu's, DefWindowProcW as before.
pub(crate) fn go_menu_char(wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let sub = SUB_OPEN.load(Ordering::Relaxed) as u16;
    if sub == 0 && !GO_OPEN.load(Ordering::Relaxed) {
        return None;
    }
    const MNC_EXECUTE: isize = 2;
    const MNC_SELECT: isize = 3;
    let ch = (wp.0 & 0xffff) as u16;
    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
    if sub == 0 {
        // only in the Ctrl+G menu itself: in a second menu its row numbers would pick that menu's rows
        if let Some(k) = go_pick_char(&go_targets(KO.load(Ordering::Relaxed)), ch, ctrl) {
            return Some(LRESULT(MNC_EXECUTE << 16 | k as isize));
        }
    }
    if ch != if sub != 0 { sub } else { 0x07 } {
        return None; // anything else beeps as in any menu
    }
    // Ctrl+G held (Ctrl+F / Ctrl+S in a second menu): its repeats keep the highlight where it is, without a beep
    let menu = HMENU(lp.0 as _);
    let n = unsafe { GetMenuItemCount(Some(menu)) }.max(0) as u32;
    let lit = (0..n).find(|&k| unsafe { GetMenuState(menu, k, MF_BYPOSITION) } & MF_HILITE.0 != 0).unwrap_or(0);
    Some(LRESULT(MNC_SELECT << 16 | lit as isize))
}

// Ctrl+G: Windows' own folders (home, desktop, documents, downloads …), opened in pane i. Each underlined
// letter picks at once, with or without Ctrl still held; the pane's own folder is checked.
pub(crate) unsafe fn go_menu(i: usize) {
    let Some(h) = app(|a| a.panes[i].as_ref().map(|p| p.hwnd)) else { return };
    let rows = go_targets(KO.load(Ordering::Relaxed));
    let (here, dpi) = app(|a| (a.s.paths[i].clone(), a.dpi));
    let paths: Vec<Option<String>> = rows.iter().map(|r| r.and_then(|(_, t)| go_path(t))).collect();
    // each place's icon: known folders' own from their definitions (asked here, outside app), the rest from the cache
    let known: Vec<i32> = rows
        .iter()
        .map(|r| match r {
            Some((_, GoTarget::Known(id))) => known_icon(id),
            Some((_, GoTarget::OpenDocs)) => type_icon("a.docx", false), // not the Documents row's icon again
            Some((_, GoTarget::RecentFiles)) => known_icon(&FOLDERID_Recent), // Explorer's Recent Items clock
            Some((_, GoTarget::NewFiles)) => known_icon(&FOLDERID_Downloads),
            Some((_, GoTarget::WinFolders)) => known_icon(&FOLDERID_Windows),
            _ => -1,
        })
        .collect();
    let ix: Vec<i32> = app(|a| paths.iter().zip(&known).map(|(p, &kn)| p.as_ref().map_or(-1, |p| menu_icon_of(a, p, kn))).collect());
    let mut icons = MenuIcons::new(dpi); // dropped after DestroyMenu
    let Ok(menu) = CreatePopupMenu() else { return };
    for (k, r) in rows.iter().enumerate() {
        let Some((label, _)) = r else {
            _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            continue;
        };
        let here_too = paths[k].as_ref().is_some_and(|p| same_dir(p, &here));
        let recent = matches!(r, Some((_, GoTarget::OpenDocs | GoTarget::RecentFiles | GoTarget::NewFiles | GoTarget::RunningApps | GoTarget::WinFolders)));
        let flags = match &paths[k] {
            None if recent => MF_STRING,
            None => MF_STRING | MF_GRAYED,
            Some(_) if here_too => MF_STRING | MF_CHECKED,
            _ => MF_STRING,
        };
        _ = AppendMenuW(menu, flags, k + 1, &HSTRING::from(*label));
        if paths[k].is_some() {
            icons.put(menu, k + 1, ix[k]);
        } else if recent {
            icons.put(menu, k + 1, known[k]);
        }
        if here_too {
            // with an icon the theme may show the check only as a frame behind it: bold too, as the '›' menu
            _ = SetMenuDefaultItem(menu, k as u32 + 1, 0);
        }
    }
    let mut rc = RECT::default();
    if let Some(e) = pane_ctl(i, ID_EDIT) {
        _ = GetWindowRect(e, &mut rc);
    }
    GO_OPEN.store(true, Ordering::Relaxed);
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, rc.left, rc.bottom, None, h, None).0;
    GO_OPEN.store(false, Ordering::Relaxed);
    _ = DestroyMenu(menu);
    // a second menu opens in the same place, as a submenu would
    match rows.get((pick as usize).wrapping_sub(1)) {
        Some(Some((_, GoTarget::OpenDocs))) => return open_docs_menu(i, h, rc.left, rc.bottom),
        Some(Some((_, GoTarget::RecentFiles))) => return recent_files_menu(i, h, rc.left, rc.bottom),
        Some(Some((_, GoTarget::NewFiles))) => return new_files_menu(i, h, rc.left, rc.bottom),
        Some(Some((_, GoTarget::RunningApps))) => return running_apps_menu(i, h, rc.left, rc.bottom),
        Some(Some((_, GoTarget::WinFolders))) => return win_folders_menu(i, h, rc.left, rc.bottom),
        _ => {}
    }
    if pick > 0 {
        let to = paths.get(pick as usize - 1).cloned().flatten();
        if !to.is_some_and(|p| go_near(i, &p)) {
            _ = MessageBeep(MB_ICONWARNING); // missing, or unreachable
        }
    }
    focus_view(i);
}

// Ctrl+G, W: WIN_FOLDERS by digit, each with its icon; the picked one opens in pane i as a Ctrl+G row does.
unsafe fn win_folders_menu(i: usize, h: HWND, x: i32, y: i32) {
    let ko = KO.load(Ordering::Relaxed);
    let here = app(|a| a.s.paths[i].clone());
    let paths: Vec<Option<String>> = WIN_FOLDERS.iter().map(|f| go_path(GoTarget::Known(f.2))).collect();
    let known: Vec<i32> = WIN_FOLDERS.iter().map(|f| known_icon(f.2)).collect(); // most have none: the folder icon
    let (ix, dpi) = app(|a| (paths.iter().zip(&known).map(|(p, &kn)| p.as_ref().map_or(-1, |p| menu_icon_of(a, p, kn))).collect::<Vec<i32>>(), a.dpi));
    let mut icons = MenuIcons::new(dpi); // dropped after DestroyMenu
    let Ok(menu) = CreatePopupMenu() else { return };
    for (k, f) in WIN_FOLDERS.iter().enumerate() {
        let here_too = paths[k].as_ref().is_some_and(|p| same_dir(p, &here));
        let flags = match &paths[k] {
            None => MF_STRING | MF_GRAYED,
            Some(_) if here_too => MF_STRING | MF_CHECKED,
            _ => MF_STRING,
        };
        _ = AppendMenuW(menu, flags, RECENT_ID + k, &HSTRING::from(format!("&{} {}", k + 1, if ko { f.1 } else { f.0 })));
        icons.put(menu, RECENT_ID + k, ix[k]);
        if here_too {
            _ = SetMenuDefaultItem(menu, (RECENT_ID + k) as u32, 0); // bold too, as in the Ctrl+G menu
        }
    }
    SUB_OPEN.store(0x17, Ordering::Relaxed); // Ctrl+W held: its repeats stay here, not closing a tab afterwards
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, x, y, None, h, None).0 as usize;
    SUB_OPEN.store(0, Ordering::Relaxed);
    _ = DestroyMenu(menu);
    if let Some(to) = pick.checked_sub(RECENT_ID).and_then(|k| paths.get(k)) {
        if !to.as_ref().is_some_and(|p| go_near(i, p)) {
            _ = MessageBeep(MB_ICONWARNING); // missing, or unreachable
        }
    }
    focus_view(i);
}

// ---------- Ctrl+G, F: recent files (Windows' Recent Items, as Finder's Recents or Explorer's Home) ----------
const RECENT_LOOK: usize = 60; // shortcuts read, newest first
const RECENT_KEEP: usize = 15; // rows shown
const RECENT_ID: usize = 100; // first row's command id

// The newest `n` of (item, modified) pairs, newest first.
pub(crate) fn newest_first<T>(mut v: Vec<(T, u64)>, n: usize) -> Vec<T> {
    v.sort_by(|a, b| b.1.cmp(&a.1));
    v.into_iter().take(n).map(|e| e.0).collect()
}

// A file path → (its folder, its name); None without a folder part or a name. A drive root keeps its backslash.
pub(crate) fn split_file(p: &str) -> Option<(String, String)> {
    let (dir, name) = p.rsplit_once('\\')?;
    if dir.is_empty() || name.is_empty() {
        return None;
    }
    Some((if dir.ends_with(':') { format!("{dir}\\") } else { dir.to_string() }, name.to_string()))
}

// Shortcut targets (path, saved as a folder), newest first → the files to list: folders, paths without a folder
// and repeats (in any case) left out, at most `n`.
pub(crate) fn recent_keep(targets: Vec<(String, bool)>, n: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (p, dir) in targets {
        if out.len() == n {
            break;
        }
        if dir || split_file(&p).is_none() || out.iter().any(|o| o.to_lowercase() == p.to_lowercase()) {
            continue;
        }
        out.push(p);
    }
    out
}

// `s` cut in the middle to at most `max` characters ("a very lo…name.docx"), so a menu stays on the screen.
pub(crate) fn mid_cut(s: &str, max: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() <= max || max < 3 {
        return s.to_string();
    }
    let tail = (max - 1) / 2;
    let head = max - 1 - tail;
    format!("{}…{}", c[..head].iter().collect::<String>(), c[c.len() - tail..].iter().collect::<String>())
}

// A recent file's menu row, "name<tab>folder": the folder by its own name (a drive root whole), & doubled so it
// shows as itself, not an underline.
pub(crate) fn recent_label(path: &str) -> Option<String> {
    let (dir, name) = split_file(path)?;
    let folder = if dir.ends_with('\\') { dir.as_str() } else { dir.rsplit('\\').next().unwrap_or(&dir) };
    Some(format!("{}\t{}", mid_cut(&name, 60), mid_cut(folder, 30)).replace('&', "&&"))
}

// Windows keeps recent files unless "Show recently opened items" is off (Start_TrackDocs = 0).
unsafe fn recent_tracked() -> bool {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let (mut v, mut n) = (1u32, 4u32);
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
    let r = RegGetValueW(HKEY_CURRENT_USER, key, w!("Start_TrackDocs"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as _), Some(&mut n));
    !r.is_ok() || v != 0
}

// The files in Recent Items, newest first. Only the shortcuts are read (their saved target, never Resolve), so a
// file on a share or a drive that is gone is no wait.
unsafe fn recent_files() -> Vec<String> {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, WIN32_FIND_DATAW};
    let Some(dir) = go_path(GoTarget::Known(&FOLDERID_Recent)) else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let links: Vec<(PathBuf, u64)> = until_err(rd, &mut false)
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| {
            let t = e.metadata().ok()?.modified().ok()?;
            Some((e.path(), t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)))
        })
        .collect();
    let targets = newest_first(links, RECENT_LOOK)
        .into_iter()
        .filter_map(|p| {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(p.as_os_str()), STGM_READ).ok()?;
            let (mut buf, mut fd) = ([0u16; 1024], WIN32_FIND_DATAW::default());
            link.GetPath(&mut buf, &mut fd, 0).ok()?;
            let s = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]);
            Some((s, fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0))
        })
        .collect();
    recent_keep(targets, RECENT_KEEP)
}

// Ctrl+G, F: files other apps opened lately, with their type's icon; the picked one is shown selected in its
// folder in pane i (a folder that is gone says so in the status line).
unsafe fn recent_files_menu(i: usize, h: HWND, x: i32, y: i32) {
    let on = recent_tracked();
    let files = if on { recent_files() } else { Vec::new() };
    let rows: Vec<(String, String, i32)> = files
        .into_iter()
        .filter_map(|p| {
            let label = recent_label(&p)?;
            let icon = type_icon(&split_file(&p)?.1, false); // by its type only: no disk access
            Some((label, p, icon))
        })
        .collect();
    let note = if on {
        tr("(No recent files)", "(최근 파일 없음)")
    } else {
        tr("Windows isn't keeping recent files", "Windows에서 최근 파일 기록이 꺼져 있음")
    };
    files_menu(i, h, x, y, &rows, note, 0x06);
}

// ---------- Ctrl+G, E: documents open in other apps (macOS' title bar document icon, Listary's open items) ----------

// A path from the running object table to list: on a drive or a share, with an extension; not Office's lock files
// (~$…), templates and add-ins, nor what an app keeps open for itself under `appdata`\Microsoft (PERSONAL.XLSB).
pub(crate) fn open_doc_ok(path: &str, appdata: &str) -> bool {
    const OWN: [&str; 13] = ["dot", "dotx", "dotm", "xlt", "xltx", "xltm", "xla", "xlam", "pot", "potx", "potm", "ppa", "ppam"];
    let Some((_, name)) = split_file(path) else { return false };
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    let own_dir = format!("{}\\microsoft\\", appdata.trim_end_matches('\\').to_lowercase());
    is_fs(path)
        && !path.starts_with(r"\\?\")
        && !path.starts_with(r"\\.\")
        && !stem.is_empty()
        && !ext.is_empty()
        && !name.starts_with("~$")
        && !OWN.iter().any(|o| ext.eq_ignore_ascii_case(o))
        && (appdata.is_empty() || !path.to_lowercase().starts_with(&own_dir))
}

// Where a OneDrive / SharePoint address may be on this PC, by the synced folders `roots` (address, local folder):
// the longest address it is or is under, compared by whole parts in any case. The caller checks which one is there.
pub(crate) fn cloud_local(url: &str, roots: &[(String, String)]) -> Vec<String> {
    // each part decoded on its own, so a %2F can't pass for a separator
    let parts = |u: &str| u.trim_end_matches('/').split('/').map(percent_decode).collect::<Option<Vec<String>>>();
    let Some(u) = parts(url.split(['?', '#']).next().unwrap_or("")) else { return Vec::new() };
    let under = |r: &[String]| r.len() <= u.len() && r.iter().zip(&u).all(|(a, b)| a.to_lowercase() == b.to_lowercase());
    let found = roots
        .iter()
        .filter(|(ns, dir)| !ns.is_empty() && !dir.is_empty())
        .filter_map(|(ns, dir)| Some((parts(ns)?, dir)))
        .filter(|(ns, _)| under(ns))
        .max_by_key(|(ns, _)| ns.len());
    let Some((ns, dir)) = found else { return Vec::new() };
    let rest = &u[ns.len()..];
    if rest.iter().any(|p| p.is_empty() || p == "." || p == ".." || p.contains(['\\', '/', ':'])) {
        return Vec::new();
    }
    let at = |p: &[String]| p.iter().fold(dir.trim_end_matches(['\\', '/']).to_string(), |d, n| d + "\\" + n);
    let mut out = vec![at(rest)];
    // a personal OneDrive registered by its host alone: its addresses have the account number first, its folder doesn't
    let personal = ns.len() == 3 && ns[2].eq_ignore_ascii_case("d.docs.live.net");
    if personal && !rest.is_empty() && rest[0].bytes().all(|b| b.is_ascii_hexdigit()) {
        out.push(at(&rest[1..]));
    }
    out
}

// cloud_local the other way: the web address of `path` in a SharePoint library or work OneDrive synced to this PC.
// The deepest synced folder decides; None in one of `scoped` (cloud_scoped: its address isn't known), in a personal
// OneDrive (d.docs.live.net is no address for a browser) and in any other folder.
pub(crate) fn cloud_url(path: &str, roots: &[(String, String)], scoped: &[String]) -> Option<String> {
    // `scoped` last: of equals cloud_mark takes the last
    let dirs: Vec<&str> = roots.iter().map(|r| &r.1).chain(scoped).map(|d| d.trim_end_matches('\\')).collect();
    let k = cloud_mark(path, dirs.iter().copied())?;
    let ns = &roots.get(k)?.0;
    if !ns.get(..8)?.eq_ignore_ascii_case("https://") {
        return None;
    }
    let mut parts = ns[8..].trim_end_matches('/').split('/');
    let host = parts.next().filter(|h| sharepoint_host(h))?;
    // the registry has the address with spaces or with %20: decoded first, so nothing is encoded twice
    let mut names = parts.map(percent_decode).collect::<Option<Vec<String>>>()?;
    let rest: String = path.chars().skip(dirs[k].chars().count()).collect();
    names.extend(rest.split('\\').filter(|n| !n.is_empty()).map(str::to_string));
    Some(names.iter().fold(format!("https://{host}"), |u, n| u + "/" + &percent_encode(n)))
}

// co.sharepoint.com, co-my.sharepoint.com, gov.sharepoint.us …
fn sharepoint_host(host: &str) -> bool {
    host.rsplit('.').nth(1).is_some_and(|d| d.eq_ignore_ascii_case("sharepoint"))
}

// A copied SharePoint / OneDrive link as the plain address cloud_local reads; None: the link doesn't say where its
// file is (/:w:/s/…, /_layouts/15/Doc.aspx?sourcedoc=…). Nothing is asked of the network.
pub(crate) fn cloud_link(url: &str) -> Option<String> {
    let url = url.split('#').next()?;
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let mut parts: Vec<&str> = path.trim_end_matches('/').split('/').collect(); // "https:", "", host, …
    // a library or OneDrive page in the browser: …?id=%2Fsites%2F… (RootFolder= in the classic view); the other %XX
    // stay for cloud_local to decode, once
    let ids = query.split('&').filter_map(|kv| kv.split_once('='));
    let ids = ids.filter(|(k, _)| k.eq_ignore_ascii_case("id") || k.eq_ignore_ascii_case("RootFolder"));
    if let Some(id) = ids.map(|(_, v)| v.replace("%2F", "/").replace("%2f", "/")).find(|v| v.starts_with('/')) {
        return Some(parts.get(..3)?.join("/") + &id);
    }
    // a sharing link with the path in it: /:w:/r/sites/…
    let kind = parts.get(3).and_then(|p| percent_decode(p)).unwrap_or_default();
    if kind.len() > 2 && kind.starts_with(':') && kind.ends_with(':') {
        if !parts.get(4)?.eq_ignore_ascii_case("r") {
            return None;
        }
        parts.drain(3..5);
    }
    let n = parts.len();
    if parts.iter().any(|p| p.eq_ignore_ascii_case("_layouts")) || (n == 4 && parts[3].eq_ignore_ascii_case("my")) {
        return None;
    }
    // a library's page without an id is its top folder
    if n > 5 && parts[n - 2].eq_ignore_ascii_case("Forms") && parts[n - 1].to_ascii_lowercase().ends_with(".aspx") {
        parts.truncate(n - 2);
    }
    Some(parts.join("/"))
}

// Where a copied link's file may be on this PC (cloud_local), else why that can't be told. The synced folders decide,
// whatever the host (sharepoint.us, .cn …); the host only picks the reason. `roots` is
// called only for a link that says where its file is, so other text reads no registry.
pub(crate) fn cloud_link_local(url: &str, roots: impl FnOnce() -> Vec<(String, String)>) -> std::result::Result<Vec<String>, Fail> {
    if !url.get(..8).is_some_and(|h| h.eq_ignore_ascii_case("https://")) {
        return Err(Fail::ClipNoPath);
    }
    let host = url[8..].split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
    let cloud = host == "d.docs.live.net" || sharepoint_host(&host);
    let link = cloud_link(url);
    let why = if link.is_none() { Fail::CloudNoPlace } else { Fail::CloudNotSynced };
    let found = link.map(|u| cloud_local(&u, &roots())).unwrap_or_default();
    if found.is_empty() {
        return Err(if cloud { why } else { Fail::ClipNoPath });
    }
    Ok(found)
}

const SYNCED: &str = r"Software\SyncEngines\Providers\OneDrive";

// The folders OneDrive syncs, as cloud_local takes them. One synced from inside a library (IsFolderScope) is left
// out: its address is the library's, so a file of the same name elsewhere in it could be taken for the open one.
pub(crate) unsafe fn cloud_roots() -> Vec<(String, String)> {
    hkcu_subkeys(SYNCED)
        .iter()
        .map(|k| format!(r"{SYNCED}\{k}"))
        .filter(|k| cloud_dword(k, "IsFolderScope") != Some(1))
        .filter_map(|k| Some((shellx::reg_text(&k, Some("UrlNamespace"))?, shellx::reg_text(&k, Some("MountPoint"))?)))
        .collect()
}

// The local folders cloud_roots leaves out: each synced from inside a library.
pub(crate) unsafe fn cloud_scoped() -> Vec<String> {
    hkcu_subkeys(SYNCED)
        .iter()
        .map(|k| format!(r"{SYNCED}\{k}"))
        .filter(|k| cloud_dword(k, "IsFolderScope") == Some(1))
        .filter_map(|k| shellx::reg_text(&k, Some("MountPoint")))
        .collect()
}

// The name a running object is registered by, only when that is a file or a web address. The object itself is never
// asked for (GetObject, BindToObject): that would wait on its app.
unsafe fn running_name(m: &IMoniker) -> Option<String> {
    const FILE_OR_URL: [u32; 2] = [2, 6]; // MKSYS_FILEMONIKER, MKSYS_URLMONIKER
    if !FILE_OR_URL.contains(&m.IsSystemMoniker().ok()?) {
        return None;
    }
    let p = m.GetDisplayName(&CreateBindCtx(0).ok()?, None).ok()?;
    let s = p.to_string().ok();
    CoTaskMemFree(Some(p.0 as _));
    s
}

// Sends the path of each document in Windows' running object table (at most 500 entries looked at).
unsafe fn send_open_docs(tx: &std::sync::mpsc::Sender<String>) -> Result<()> {
    let (roots, appdata) = (cloud_roots(), std::env::var("APPDATA").unwrap_or_default());
    let list = GetRunningObjectTable(0)?.EnumRunning()?;
    for _ in 0..500 {
        let mut m = [None];
        // only S_FALSE is the end: an entry that fails to come out leaves `m` empty and is skipped below
        if list.Next(&mut m, None) == S_FALSE {
            break;
        }
        let Some(name) = m[0].as_ref().and_then(|m| running_name(m)) else { continue };
        let web = name.get(..8).is_some_and(|h| h.eq_ignore_ascii_case("https://"));
        // attributes only, on a local drive only: nothing is downloaded, no server is waited on
        let path = if web { cloud_local(&name, &roots).into_iter().find(|p| on_local_drive(p) && Path::new(p).is_file()) } else { Some(name) };
        if let Some(p) = path.filter(|p| open_doc_ok(p, &appdata)) {
            _ = tx.send(p);
        }
    }
    Ok(())
}

// The documents apps have open now, by name (the table has no order of its own). On a thread, waited for 1 s at most:
// an app that registered a moniker of its own and hangs would hold IsSystemMoniker; what came before it is kept.
fn open_docs() -> Vec<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        _ = send_open_docs(&tx);
        drop(tx); // the list is whole: no waiting for COM to close down
        if com {
            CoUninitialize();
        }
    });
    let end = Instant::now() + Duration::from_secs(1);
    let mut found: Vec<String> = std::iter::from_fn(|| rx.recv_timeout(end.saturating_duration_since(Instant::now())).ok()).collect();
    found.sort_by_cached_key(|p| (split_file(p).map(|f| f.1.to_lowercase()), p.to_lowercase()));
    recent_keep(found.into_iter().map(|p| (p, false)).collect(), RECENT_KEEP)
}

// Ctrl+G, E: the picked document is shown selected in its folder in pane i.
unsafe fn open_docs_menu(i: usize, h: HWND, x: i32, y: i32) {
    let rows: Vec<(String, String, i32)> = open_docs()
        .into_iter()
        .filter_map(|p| {
            let label = recent_label(&p)?;
            let icon = type_icon(&split_file(&p)?.1, false); // by its type only: no disk access
            Some((label, p, icon))
        })
        .collect();
    files_menu(i, h, x, y, &rows, tr("(No open documents with a known location)", "(위치를 알 수 있는 열린 문서 없음)"), 0x05);
}

// ---------- Ctrl+G, N: new downloads and screenshots (the Dock's Downloads stack, a browser's download list) ----------

// A folder entry to list as a new file: not a folder, hidden or system (desktop.ini), nor a download still coming in.
pub(crate) fn new_file_ok(name: &str, attr: u32) -> bool {
    const PARTIAL: [&str; 6] = ["crdownload", "part", "partial", "download", "opdownload", "tmp"];
    attr & (0x10 | 0x2 | 0x4) == 0 && !name.rsplit_once('.').is_some_and(|(_, x)| PARTIAL.iter().any(|p| x.eq_ignore_ascii_case(p)))
}

// A new file's menu row, "name<tab>folder · 3 min ago".
pub(crate) fn new_file_label(path: &str, ago: &str) -> Option<String> {
    Some(format!("{} · {ago}", recent_label(path)?))
}

// The files that came into `dirs` last, newest first by creation time, each with it. Only what the folder listing
// itself carries is read, so a OneDrive file kept online is not fetched; a folder that isn't there is skipped.
fn new_files(dirs: &[String]) -> Vec<(String, std::time::SystemTime)> {
    use std::os::windows::fs::MetadataExt;
    let found = dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|rd| until_err(rd, &mut false).collect::<Vec<_>>())
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            if !new_file_ok(&e.file_name().to_string_lossy(), m.file_attributes()) {
                return None;
            }
            Some(((e.path().to_string_lossy().into_owned(), m.created().ok()?), m.creation_time()))
        })
        .collect();
    newest_first(found, RECENT_KEEP)
}

// Ctrl+G, N: the picked file is shown selected in its folder in pane i. A folder moved to a share is not read (no wait).
unsafe fn new_files_menu(i: usize, h: HWND, x: i32, y: i32) {
    let known = [&FOLDERID_Downloads, &FOLDERID_Screenshots];
    let mut dirs: Vec<String> = known.into_iter().filter_map(|id| go_path(GoTarget::Known(id))).filter(|p| on_local_drive(p)).collect();
    dirs.dedup_by(|a, b| same_dir(a, b));
    let rows: Vec<(String, String, i32)> = new_files(&dirs)
        .into_iter()
        .filter_map(|(p, t)| {
            let label = new_file_label(&p, &ago(t))?;
            let icon = type_icon(&split_file(&p)?.1, false); // by its type only: no disk access
            Some((label, p, icon))
        })
        .collect();
    let note = if dirs.is_empty() {
        tr("Not listed: the Downloads folder is on a network", "다운로드 폴더가 네트워크에 있어 표시하지 않음")
    } else {
        tr("(No new files)", "(새로 받은 파일 없음)")
    };
    files_menu(i, h, x, y, &rows, note, 0x0E);
}

// A second menu of Ctrl+G: (row, file path, icon) rows, or `note` greyed when there are none; the picked file is
// shown selected in its folder in pane i. `key`: the control code of the letter that opened it (go_menu_char).
unsafe fn files_menu(i: usize, h: HWND, x: i32, y: i32, rows: &[(String, String, i32)], note: &str, key: u32) {
    let mut icons = MenuIcons::new(app(|a| a.dpi)); // dropped after DestroyMenu
    let Ok(menu) = CreatePopupMenu() else { return };
    if rows.is_empty() {
        _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(note));
    }
    for (k, (label, _, icon)) in rows.iter().enumerate() {
        _ = AppendMenuW(menu, MF_STRING, RECENT_ID + k, &HSTRING::from(label.as_str()));
        icons.put(menu, RECENT_ID + k, *icon);
    }
    SUB_OPEN.store(key, Ordering::Relaxed);
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, x, y, None, h, None).0 as usize;
    SUB_OPEN.store(0, Ordering::Relaxed);
    _ = DestroyMenu(menu);
    match pick.checked_sub(RECENT_ID).and_then(|k| rows.get(k)).and_then(|r| split_file(&r.1)) {
        Some((dir, name)) => show_looked(i, dir, Some(name), None),
        None => focus_view(i),
    }
}

// ---------- Ctrl+G, S: running apps (Task Manager's "Open file location", Finder's "Show in Finder") ----------
const APPS_KEEP: usize = 20; // rows shown

// Windows on the taskbar, front to back, as (title, program file; empty when it can't be read): visible, unowned,
// not a tool window or one that never takes the focus, not cloaked (another desktop's, a suspended store app's),
// not the desktop or the taskbar. One program file lookup per process; the title by GetWindowTextW only, which
// never waits on a hung app.
unsafe fn running_apps() -> Vec<(String, String)> {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    unsafe extern "system" fn each(w: HWND, lp: LPARAM) -> BOOL {
        let out = &mut *(lp.0 as *mut Vec<(HWND, u32)>);
        let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
        let no_focus = ex & WS_EX_NOACTIVATE.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0;
        if !IsWindowVisible(w).as_bool() || GetWindow(w, GW_OWNER).is_ok() || ex & WS_EX_TOOLWINDOW.0 != 0 || no_focus {
            return true.into();
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(w, DWMWA_CLOAKED, &mut cloaked as *mut u32 as _, 4).is_ok() && cloaked != 0 {
            return true.into();
        }
        let mut c = [0u16; 32];
        let n = GetClassNameW(w, &mut c) as usize;
        if matches!(String::from_utf16_lossy(&c[..n]).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return true.into();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(w, Some(&mut pid));
        out.push((w, pid));
        true.into()
    }
    let mut wins: Vec<(HWND, u32)> = Vec::new();
    _ = EnumWindows(Some(each), LPARAM(&mut wins as *mut _ as isize));
    let mut exes: Vec<(u32, String)> = Vec::new();
    wins.into_iter()
        .map(|(w, pid)| {
            let path = match exes.iter().find(|e| e.0 == pid) {
                Some(e) => e.1.clone(),
                None => {
                    exes.push((pid, exe_path(pid)));
                    exes[exes.len() - 1].1.clone()
                }
            };
            let mut t = [0u16; 256];
            let n = GetWindowTextW(w, &mut t) as usize;
            (String::from_utf16_lossy(&t[..n]), path)
        })
        .collect()
}

// running_apps → the menu's rows, (label "title<tab>program", program file), front window first: no unreadable
// path, not Grids itself (`me`), Explorer, the store apps' frame host or Windows' own shell parts (under `windir`
// SystemApps, ImmersiveControlPanel), not WindowsApps (a store app's folder, closed to its user); one row per
// program file (any case), at most APPS_KEEP. A blank title shows the file name; & doubled so it shows as itself.
pub(crate) fn app_rows(raw: Vec<(String, String)>, me: &str, windir: &str) -> Vec<(String, String)> {
    let win = windir.trim_end_matches('\\').to_lowercase();
    let mut out: Vec<(String, String)> = Vec::new();
    for (title, path) in raw {
        if out.len() == APPS_KEEP {
            break;
        }
        let p = path.to_lowercase();
        let shell = !win.is_empty() && (p == format!("{win}\\explorer.exe") || p.starts_with(&format!("{win}\\systemapps\\")));
        let skip = p.is_empty()
            || p == me.to_lowercase()
            || shell
            || p.ends_with("\\applicationframehost.exe")
            || p.contains("\\windowsapps\\")
            || p.contains("\\immersivecontrolpanel\\");
        if skip || out.iter().any(|o| o.1.to_lowercase() == p) {
            continue;
        }
        let Some((_, name)) = split_file(&path) else { continue };
        let title = title.trim();
        let label = format!("{}\t{name}", mid_cut(if title.is_empty() { &name } else { title }, 50));
        out.push((label.replace('&', "&&"), path));
    }
    out
}

// A program file's own icon; one not on a local drive by its type only, so the menu doesn't wait on a server.
unsafe fn exe_icon(path: &str) -> i32 {
    if !on_local_drive(path) {
        return type_icon(path, false);
    }
    let mut fi = SHFILEINFOW::default();
    let flags = SHGFI_SYSICONINDEX | SHGFI_SMALLICON;
    if SHGetFileInfoW(&HSTRING::from(path), FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut fi), size_of::<SHFILEINFOW>() as u32, flags) == 0 {
        return type_icon(path, false);
    }
    fi.iIcon
}

// Ctrl+G, S: the apps open on the taskbar, each with its own icon; the picked one's program file is shown selected
// in its folder in pane i.
unsafe fn running_apps_menu(i: usize, h: HWND, x: i32, y: i32) {
    let me = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let windir = std::env::var("WINDIR").unwrap_or_default();
    let rows: Vec<(String, String, i32)> = app_rows(running_apps(), &me, &windir)
        .into_iter()
        .map(|(label, p)| {
            let icon = exe_icon(&p);
            (label, p, icon)
        })
        .collect();
    files_menu(i, h, x, y, &rows, tr("(No open apps)", "(열린 앱 없음)"), 0x13);
}

// ---------- the name filter's wait after typing ----------
// Every apply re-reads the whole folder (apply_filter). A quick local folder: 250 ms, as always. A slow one (it took
// LOAD_SHOW or more to open, or it holds FILTER_MANY items) or a network one not known to be quick: wait longer,
// so typing "report" re-reads it once, not once per pause between letters (VS Code's search, Everything; Directory
// Opus and XYplorer filter a network folder once typing stops). Enter / Esc / the kind menu still apply at once.
pub(crate) const FILTER_WAIT: u32 = 250;
pub(crate) const FILTER_MANY: u32 = 5000;
pub(crate) const FILTER_WAIT_MAX: u32 = 1500;
static SLOW_FILTER_SAID: AtomicBool = AtomicBool::new(false); // its status line hint, once a run

pub(crate) fn filter_slow(list_ms: Option<u32>, items: Option<u32>, remote: bool) -> bool {
    let slow = list_ms.is_some_and(|ms| ms >= LOAD_SHOW.as_millis() as u32) || items.is_some_and(|n| n >= FILTER_MANY);
    slow || remote && list_ms.is_none()
}

/// ms from the last keystroke to the apply: FILTER_WAIT, or 800..=FILTER_WAIT_MAX by how slowly the folder opened.
pub(crate) fn filter_wait(list_ms: Option<u32>, items: Option<u32>, remote: bool) -> u32 {
    if !filter_slow(list_ms, items, remote) {
        return FILTER_WAIT;
    }
    list_ms.unwrap_or(500).saturating_add(500).clamp(800, FILTER_WAIT_MAX)
}

/// The wait ran out: Some(ms) to put the apply off while the last re-read (begun `since` ms ago, guessed to take as
/// long as opening did) may still run; once only, so the newest words always apply. None = apply now.
pub(crate) fn filter_due(since: Option<u32>, list_ms: Option<u32>, slow: bool, deferred: bool) -> Option<u32> {
    if !slow || deferred {
        return None;
    }
    let left = list_ms?.saturating_sub(since?);
    (left > 0).then(|| left.min(FILTER_WAIT_MAX))
}

// A share (\\server\…) or a mapped network drive; This PC and other shell places are not. GetDriveTypeW asks
// Windows' own table, not the network.
pub(crate) fn remote_path(path: &str) -> bool {
    let unc = path.starts_with(r"\\") && !path.starts_with(r"\\?\") || path.starts_with(r"\\?\UNC\");
    unc || path.get(1..3) == Some(":\\") && unsafe { GetDriveTypeW(&HSTRING::from(&path[..3])) } == 4 // DRIVE_REMOTE
}

// ---------- network folders refreshed on their own ----------
// A Samba / NAS share with change notices off, an NFS or WebDAV drive, a share past a VPN: what another PC adds,
// deletes or renames there shows only after F5 (Total Commander's and XYplorer's auto-refresh of network drives).
// While Grids is on screen (minimized or hidden in the notification area: not), every NET_EVERY each network folder
// shown in a pane (not WSL's: wsl_share) is asked its last write time by one worker (status.rs ask_net; a folder shown twice once). A time
// that changed with the list's item count still the same at the next look too (a share whose notices do come has
// its list follow by then) reads the folder again as F5 does. Not while something is held (a dialog, a menu, a drag,
// a rename, a mouse button down) or the pane still loads: decided again at the next look; at most once per NET_GAP
// a pane (a filtered list's count never follows). Known limit: a change that leaves the folder's time alone (a
// file's contents) isn't seen.
pub(crate) const NET_EVERY: Duration = Duration::from_secs(5);
pub(crate) const NET_GAP: Duration = Duration::from_secs(10);
const NET_IDLE: u32 = 10 * 60 * 1000; // ms with no key or mouse input: looked at only every NET_IDLE_EVERY
const NET_IDLE_EVERY: Duration = Duration::from_secs(60); // (a NAS disk may sleep, a VPN may drop when idle)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NetDue {
    Skip,
    Refresh,
}

/// One look at pane's network folder: `base` the last look, `seen` a change waiting for its second look, `now` this
/// one. Returns what to do and the next `seen` (`now` becomes the base). A first look, the same time, or a list that
/// followed a change (its count moved) skips; a changed time with the count the same waits for the next look, and
/// refreshes only if the count still hasn't moved then.
pub(crate) fn net_refresh_due(base: Option<NetSample>, seen: Option<NetSample>, now: NetSample) -> (NetDue, Option<NetSample>) {
    let Some(base) = base else { return (NetDue::Skip, None) };
    match seen {
        Some(s) if s.items == now.items => (NetDue::Refresh, None),
        Some(_) => (NetDue::Skip, None), // the list caught up meanwhile
        None if now.stamp != base.stamp && now.items == base.items => (NetDue::Skip, Some(now)),
        None => (NetDue::Skip, None),
    }
}

/// A WSL distribution's share (\\wsl$\…, \\wsl.localhost\…): not watched, a look there can start a distribution
/// that was shut down (`wsl --shutdown`) and keep its VM up.
pub(crate) fn wsl_share(path: &str) -> bool {
    let rest = path.get(..8).filter(|h| h.eq_ignore_ascii_case(r"\\?\UNC\")).map_or_else(|| path.strip_prefix(r"\\"), |_| path.get(8..));
    let host = rest.map(|r| r.split('\\').next().unwrap_or(""));
    host.is_some_and(|h| h.eq_ignore_ascii_case("wsl$") || h.eq_ignore_ascii_case("wsl.localhost"))
}

// ---------- a network folder looked at before it opens ----------
// Browsing to a NAS that is off or asleep holds the window's thread for as long as Windows waits for the server. So a
// tab, a favourite, a recent folder, a drive button, the clipboard's path (window_ui.rs looked), a recent file, an
// Everything result or a shortcut's original (everything.rs show_looked) has a worker ask first, as a browser's other
// tabs go on while one site doesn't answer. So does a pane's first folder at a start, a session load or a theme switch
// (first_can_open); without an answer the pane waits on This PC.
pub(crate) const LOOK_WAIT: Duration = Duration::from_millis(150); // a share that is up answers well within it
const LOOK_MAX: usize = 8; // workers still waiting for a server at once

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Look {
    Now,   // open it, as a local folder
    Down,  // the server can't be reached
    Later, // no answer yet: `late` gets it
}

/// Folders looked at first: a share's or a mapped drive's. Not WSL's, nor a bare \\server (no folder of its own to ask).
pub(crate) fn net_look(path: &str) -> bool {
    let unc = path.strip_prefix(r"\\?\UNC\").or_else(|| path.strip_prefix(r"\\"));
    remote_path(path) && !wsl_share(path) && unc.is_none_or(|r| r.trim_end_matches('\\').contains('\\'))
}

/// Whether Windows error `err` (0: none) means the server can't be reached. Denied, a failed sign-in or a missing
/// folder is the server's own answer: the shell opens it (its sign-in window, a path inside a ZIP). A `late` answer
/// that is none of those is taken as down too: the shell would wait as long again, on the window's thread.
pub(crate) fn net_down(err: i32, late: bool) -> bool {
    match err {
        51 | 53 | 59 | 64 | 121 | 1222 | 1231 | 1232 => true,
        0 | 2 | 3 | 5 | 65 | 86 | 1219 | 1240 | 1272 | 1326..=1331 | 1385 | 1907 | 1909 => false,
        _ => late,
    }
}

// A worker's place among LOOK_MAX, given back however it ends.
struct LookSlot(&'static AtomicUsize);
impl Drop for LookSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// look's usual `probe`: the Windows error reading `path` gives, 0 for none.
pub(crate) fn net_probe(path: &str) -> i32 {
    std::fs::metadata(path).map_or_else(|e| e.raw_os_error().unwrap_or(ERROR_GEN_FAILURE.0 as i32), |_| 0)
}

/// Asks `probe` (a Windows error, 0 for none) about `path` on a worker, waiting at most `wait`; an answer after that
/// goes to `late`, on the worker. A folder net_look leaves out isn't asked about. `busy`: the workers now running.
pub(crate) fn look(path: &str, wait: Duration, busy: &'static AtomicUsize, probe: impl FnOnce(&str) -> i32 + Send + 'static, late: impl FnOnce(i32) + Send + 'static) -> Look {
    if !net_look(path) {
        return Look::Now;
    }
    if busy.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < LOOK_MAX).then_some(n + 1)).is_err() {
        return Look::Down;
    }
    let (slot, path) = (LookSlot(busy), path.to_string());
    // no buffer: a send either reaches the wait below or fails, so an answer right at its end isn't lost
    let (tx, rx) = std::sync::mpsc::sync_channel(0);
    let run = std::thread::Builder::new().spawn(move || {
        let err = probe(&path);
        drop(slot);
        if tx.send(err).is_err() {
            late(err);
        }
    });
    if run.is_err() {
        return Look::Down;
    }
    match rx.recv_timeout(wait) {
        Ok(err) if !net_down(err, false) => Look::Now,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Look::Later,
        _ => Look::Down,
    }
}

const FIRST_LOOK: Duration = Duration::from_secs(1); // longer than a click's LOOK_WAIT: a NAS or VPN just waking up
const MUTE_FOR: Duration = Duration::from_secs(10);

/// Whether a pane's first folder may open now, by what `ask` says. A share that gave no answer is kept in `mute` with
/// its time, and the next panes on it don't ask for MUTE_FOR. One that is Down isn't kept: that answer came at once,
/// or no worker was free, which says nothing about the share.
pub(crate) fn first_ok(path: &str, mute: &mut Vec<(Option<String>, Instant)>, now: Instant, ask: impl FnOnce(&str) -> Look) -> bool {
    if !net_look(path) {
        return true;
    }
    // vol_key takes every \\?\UNC\ path for one share
    let vol = path.strip_prefix(r"\\?\UNC\").map_or_else(|| vol_key(path), |u| vol_key(&format!(r"\\{u}")));
    mute.retain(|(_, t)| now.saturating_duration_since(*t) < MUTE_FOR);
    if mute.iter().any(|(v, _)| *v == vol) {
        return false;
    }
    let got = ask(path);
    if got == Look::Later {
        mute.push((vol, now));
    }
    got == Look::Now
}

/// first_ok for first_nav and quiet_wake: holds the window's thread for FIRST_LOOK at most.
pub(crate) fn first_can_open(path: &str) -> bool {
    static BUSY: AtomicUsize = AtomicUsize::new(0); // its own, as close_cur's
    static MUTE: Mutex<Vec<(Option<String>, Instant)>> = Mutex::new(Vec::new());
    let mut mute = MUTE.lock().unwrap_or_else(|e| e.into_inner());
    first_ok(path, &mut mute, Instant::now(), |p| look(p, FIRST_LOOK, &BUSY, net_probe, |_| ()))
}

/// Not refreshed again within NET_GAP of the pane's last own refresh.
pub(crate) fn net_gap_ok(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= NET_GAP)
}

/// How often to look, `idle_ms` after the last key or mouse input. Under Windows energy saver (`saver`; as
/// Chrome's and Edge's Energy Saver cut background work) only once a minute too, but a change waiting for its
/// second look (`pending`) is still looked at again after NET_EVERY.
pub(crate) fn net_every(idle_ms: u32, saver: bool, pending: bool) -> Duration {
    if idle_ms >= NET_IDLE || saver && !pending { NET_IDLE_EVERY } else { NET_EVERY }
}

// TIMER_STATUS: a round of stamps once due. Not while minimized or hidden; on screen behind another app, still.
// The folders panes wait for (first_nav) are asked too, last; with the auto-refresh off, only they are.
pub(crate) unsafe fn net_tick(h: HWND) {
    let (on, waits) = app(|a| (a.s.net_refresh, marked(a)));
    if !on && waits.is_empty() || IsIconic(h).as_bool() || !IsWindowVisible(h).as_bool() {
        return;
    }
    let mut ps = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
    let saver = windows::Win32::System::Power::GetSystemPowerStatus(&mut ps).is_ok() && ps.SystemStatusFlag == 1;
    let was = app(|a| a.saver.replace(saver));
    let mut li = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let idle = if GetLastInputInfo(&mut li).as_bool() { windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(li.dwTime) } else { 0 };
    let pending = app(|a| {
        let shown = |i: usize, w: &NetWatch| a.panes.get(i).is_some_and(|p| p.as_ref().is_some_and(|p| !p.stale)) && a.s.paths.get(i).is_some_and(|p| p.eq_ignore_ascii_case(&w.path));
        a.net.iter().enumerate().any(|(i, w)| w.seen.is_some() && shown(i, w))
    });
    let every = net_every(idle, saver, pending);
    // energy saver just switched: this tick goes ahead, so its note shows now and not up to a minute later
    if was == Some(saver) && app(|a| a.net_at.is_some_and(|t| t.elapsed() < every)) {
        return;
    }
    app(|a| a.net_at = Some(Instant::now()));
    let shown: Vec<String> = app(|a| (0..a.panes.len()).filter(|&i| on && a.panes[i].as_ref().is_some_and(|p| !p.stale)).filter_map(|i| a.s.paths.get(i).cloned()).collect());
    let mut dirs: Vec<String> = Vec::new();
    for p in shown {
        // GetDriveTypeW here on the UI thread (Windows' own table): the worker gets the paths only
        if !dirs.iter().any(|d| d.eq_ignore_ascii_case(&p)) && remote_path(&p) && !wsl_share(&p) {
            dirs.push(p);
        }
    }
    let watched = !dirs.is_empty();
    for (_, p) in waits {
        // never a local drive that is there (being ejected, or locked): drives_changed and drive_unlocked see to it
        if !dirs.iter().any(|d| d.eq_ignore_ascii_case(&p)) && out_of_reach(&p) && !net_slow(&p) {
            dirs.push(p);
        }
    }
    if dirs.is_empty() {
        return;
    }
    ask_net(dirs);
    if watched && was == Some(false) && saver {
        let text = if app(|a| a.s.tc_keys) {
            tr("Energy saver: network folders refresh once a minute · Ctrl+R refreshes now", "에너지 절약 모드: 네트워크 폴더 자동 새로 고침 1분 간격 · Ctrl+R로 바로 새로 고침")
        } else {
            tr("Energy saver: network folders refresh once a minute · F5 refreshes now", "에너지 절약 모드: 네트워크 폴더 자동 새로 고침 1분 간격 · F5로 바로 새로 고침")
        };
        app(|a| a.note = Some((text.into(), Instant::now() + Duration::from_secs(5))));
        update_status();
    }
}

// Held: a dialog, a menu, a capture, a drag or resize (hold_state), a mouse button down, or an edit box in a list or
// the tree (a rename; the address bar and the filter don't count) has the keys.
pub(crate) unsafe fn net_held(main: HWND) -> bool {
    let (enabled, menu, busy) = hold_state(main);
    let down = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
    let f = GetFocus();
    let mut b = [0u16; 16];
    let n = if f.is_invalid() { 0 } else { GetClassNameW(f, &mut b).max(0) as usize };
    let rename = String::from_utf16_lossy(&b[..n]).eq_ignore_ascii_case("Edit") && !matches!(GetDlgCtrlID(f), ID_EDIT | ID_FILTER);
    defer_args(enabled, menu, busy) || down(VK_LBUTTON) || down(VK_RBUTTON) || down(VK_MBUTTON) || rename
}

// WM_NET_STAMP: each answer counts for the panes still on that folder, not kept from another session, done loading.
// Before that, a folder that can be read now opens in the panes waiting for it (something held: at the next look).
pub(crate) unsafe fn net_stamped(main: HWND) {
    let got = std::mem::take(&mut net_job().got);
    for (_, dir, _) in got.iter().filter(|g| g.2.is_some()) {
        if !net_held(main) {
            open_waiting(dir);
        }
    }
    if got.is_empty() || !app(|a| a.s.net_refresh) {
        return;
    }
    let held = net_held(main);
    for (round, dir, stamp) in got {
        let Some(stamp) = stamp else { continue }; // no folder (a .zip), or unreadable: nothing to go by
        let on = |a: &App, i: usize| a.panes[i].as_ref().is_some_and(|p| !p.stale && p.loading.is_none()) && a.s.paths.get(i).is_some_and(|p| p.eq_ignore_ascii_case(&dir));
        for i in app(|a| (0..a.panes.len()).filter(|&i| on(a, i)).collect::<Vec<_>>()) {
            let Some(items) = view_of::<IFolderView2>(i).and_then(|fv| fv.ItemCount(SVGIO_ALLVIEW).ok()) else { continue };
            let now = Instant::now();
            let refresh = app(|a| {
                if !on(a, i) {
                    return false;
                }
                if a.net.len() < MAXP {
                    a.net.resize(MAXP, NetWatch::default());
                }
                let w = &mut a.net[i];
                if !w.path.eq_ignore_ascii_case(&dir) {
                    *w = NetWatch { path: dir.clone(), ..NetWatch::default() };
                }
                if round < w.round {
                    return false;
                }
                let sample = NetSample { stamp, items };
                let (due, seen) = net_refresh_due(w.base, w.seen, sample);
                if due == NetDue::Refresh && (held || !net_gap_ok(w.refreshed, now)) {
                    return false; // kept as it was: decided again at the next look
                }
                (w.round, w.base, w.seen) = (round, Some(sample), seen);
                if due == NetDue::Skip {
                    return false;
                }
                w.refreshed = Some(now);
                if let Some(p) = a.panes[i].as_mut() {
                    p.pace.at = Some(now); // a re-read under way, as apply_filter's (the filter's wait)
                }
                true
            });
            // as F5, but the selection's size isn't summed again over the network (no resum_sizes)
            if refresh {
                if let Some(sv) = view_of::<IShellView>(i) {
                    _ = sv.Refresh();
                }
                spin_refresh(i);
            }
        }
    }
}

// EN_CHANGE in pane i's filter: the wait to arm. The list counted while no filter is on is the whole folder.
pub(crate) unsafe fn filter_typed(i: usize) -> u32 {
    let items = if !narrowed(i) {
        view_of::<IFolderView2>(i).and_then(|fv| fv.ItemCount(SVGIO_ALLVIEW).ok()).map(|n| n.max(0) as u32)
    } else {
        None
    };
    let remote = remote_path(&app(|a| a.s.paths.get(i).cloned()).unwrap_or_default());
    app(|a| {
        let Some(p) = a.panes.get_mut(i).and_then(|p| p.as_mut()) else { return FILTER_WAIT };
        // the larger count: one taken mid re-read (just after Esc) is partial; load_start clears it per folder
        p.pace.items = items.max(p.pace.items);
        let wait = filter_wait(p.pace.list_ms, p.pace.items, remote);
        (p.pace.slow, p.pace.deferred) = (wait > FILTER_WAIT, false);
        wait
    })
}

// TIMER_FILTER on pane i's window h: apply, or wait out a re-read still going (once; one timer, re-armed).
pub(crate) unsafe fn filter_tick(h: HWND, i: usize) {
    _ = KillTimer(Some(h), TIMER_FILTER);
    let (more, slow) = app(|a| {
        let p = a.panes.get_mut(i)?.as_mut()?;
        let since = p.pace.at.map(|t| t.elapsed().as_millis().min(u32::MAX as u128) as u32);
        let more = filter_due(since, p.pace.list_ms, p.pace.slow, p.pace.deferred);
        p.pace.deferred |= more.is_some();
        Some((more, p.pace.slow))
    })
    .unwrap_or((None, false));
    if let Some(ms) = more {
        SetTimer(Some(h), TIMER_FILTER, ms, None);
        return;
    }
    apply_filter(i);
    // the first longer wait that ran out says why; another note showing or waiting to show keeps it for the next one
    if slow && !SLOW_FILTER_SAID.load(Ordering::Relaxed) && SAVED.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
        let now = Instant::now();
        let shown = app(|a| {
            if note_showing(a, now) {
                return false;
            }
            let text = tr("Slow folder: filters once you pause · Enter applies now", "느린 폴더: 다 친 뒤 거르기 · Enter로 바로 적용");
            a.note = Some((text.into(), now + Duration::from_secs(4)));
            true
        });
        if shown {
            SLOW_FILTER_SAID.store(true, Ordering::Relaxed);
            update_status();
        }
    }
}

pub(crate) unsafe fn apply_filter(i: usize) {
    let Some(f) = pane_ctl(i, ID_FILTER) else { return };
    if let Some(h) = app(|a| a.panes[i].as_ref().map(|p| p.hwnd)) {
        _ = KillTimer(Some(h), TIMER_FILTER); // Enter, Esc, the kind menu: now, with no typed wait left to apply again
    }
    let spec = filter_spec(&text_of(f));
    let changed = FILTERS.lock().map(|mut fl| std::mem::replace(&mut fl[i], spec.clone()) != spec).unwrap_or(false);
    if changed {
        // Ctrl+Shift+X read its names through the old filter: what that kept out would come back among the selected
        if hide_of(i).is_some_and(|h| h.sieved) {
            set_hide(i, None);
        }
        sieve_again(i);
        app(|a| {
            if let Some(p) = a.panes[i].as_ref().filter(|_| a.s.active == i) {
                let hold = reread_time(p.pace.list_ms);
                a.say_dir = Some(say_filtered(a.say_dir.as_ref(), i, &a.s.paths[i], a.said, hold, Instant::now()));
            }
        });
    }
}

// Ctrl+Enter in pane i's filter `e`: what is typed goes into every pane's filter; nothing typed clears them all. This
// pane applies now, the others as if typed there (EN_CHANGE), so one key doesn't read up to 16 folders in a row.
pub(crate) unsafe fn filter_all(i: usize, e: HWND) {
    ime_finish(e); // a Korean syllable being composed goes into the text read next
    let typed = text_of(e);
    let clear = filter_spec(&typed).is_empty();
    let text = HSTRING::from(if clear { "" } else { typed.as_str() });
    let mut n = 0;
    for j in 0..app(|a| a.s.panes()) {
        let Some(f) = pane_ctl(j, ID_FILTER) else { continue };
        // another pane's Windows Search results stay whole (filter_search empties the filter for them), but do clear
        let found = app(|a| a.s.paths[j].get(..10).is_some_and(|p| p.eq_ignore_ascii_case("search-ms:")));
        if j != i && found && !clear {
            continue;
        }
        n += 1;
        if j != i && text != text_of(f).as_str() {
            _ = SetWindowTextW(f, &text);
        }
    }
    remember_filter(i);
    apply_filter(i);
    focus_view(i);
    set_note(filter_all_note(&typed, n, KO.load(Ordering::Relaxed))); // last: the filter losing the focus redraws the line
}

// Pane i's name filter or Ctrl+Shift+X's hidden names changed: its list is read again through them.
pub(crate) unsafe fn sieve_again(i: usize) {
    if let Some(fv) = view_of::<IFolderView2>(i) {
        set_empty_text(&fv, i); // before the refresh, so an emptied list shows the new words
    }
    if let Some(sv) = view_of::<IShellView>(i) {
        app(|a| a.panes[i].as_mut().map(|p| p.pace.at = Some(Instant::now())));
        mark_reread(i);
        _ = sv.Refresh(); // re-enumerates, asking IncludeObject again
    }
    if let Some(pane) = app(|a| a.panes[i].as_ref().map(|p| p.hwnd)) {
        _ = InvalidateRect(Some(pane), None, false); // filter badge on/off
        // rows that stay where they are (the folders) too: their names' marks are the old filter's
        for lv in children_of(pane, "SysListView32") {
            _ = InvalidateRect(Some(lv), None, true);
        }
    }
}

// The words in the middle of pane i's list when it is empty: Ctrl+Shift+X's (the selected items moved away), the
// filter's, or (neither) Windows' own again via NULL.
pub(crate) unsafe fn set_empty_text(fv: &IFolderView2, i: usize) {
    let spec = filter_of(i);
    let words = if hide_of(i).is_some() {
        tr("Only the selected items show · Ctrl+Shift+X shows all", "선택한 항목만 보는 중 · Ctrl+Shift+X로 모두 보기").to_string()
    } else if !spec.is_empty() {
        empty_text(&spec, KO.load(Ordering::Relaxed))
    } else {
        _ = fv.SetText(FVST_EMPTYTEXT, PCWSTR::null());
        return;
    };
    _ = fv.SetText(FVST_EMPTYTEXT, &HSTRING::from(words));
}

// The kind menu's own items after FILE_KINDS (English, Korean); README.md / README.ko.md name them word for word.
pub(crate) const SAME_TYPE_ITEM: (&str, &str) = ("Same type as the selected file", "선택한 파일과 같은 형식");
pub(crate) const CLEAR_FILTER_ITEM: (&str, &str) = ("Clear filter", "필터 지우기");
pub(crate) const SEARCH_ITEM: (&str, &str) = ("Search this folder and subfolders (Windows Search)", "이 폴더와 하위 폴더 검색 (Windows 검색)");

// Where Shift+Enter in the filter can search: a folder on a disk or a share, not This PC, a library or inside a ZIP.
fn search_root(path: &str) -> bool {
    disk_folder(path) && std::fs::metadata(path).is_ok_and(|m| m.is_dir())
}

// Shift+Enter in the filter or the kind menu's search item: what is typed, searched by Windows (its index where
// there is one) in pane i's folder and every folder under it, the results in the pane as Explorer's search box
// shows them; Back comes back. The filter is emptied first, so it doesn't sieve the results, without reading the
// folder being left again; if the search can't open, the filter is put back as it was. False when no search
// started (the reason is on the status bar), so the caller can leave the focus in the filter.
pub(crate) unsafe fn filter_search(i: usize) -> bool {
    let (Some(h), Some(f)) = (app(|a| a.panes[i].as_ref().map(|p| p.hwnd)), pane_ctl(i, ID_FILTER)) else { return false };
    let (folder, ko) = (app(|a| a.s.paths[i].clone()), KO.load(Ordering::Relaxed));
    if !search_root(&folder) {
        warn(tr("Windows Search: only in a folder on a disk or a network share", "Windows 검색: 디스크나 네트워크 공유의 폴더에서만 됩니다").into());
        return false;
    }
    let Some(url) = search_ms_url(&text_of(f), &folder, ko) else {
        warn(tr("Windows Search: type what to find in the filter first", "Windows 검색: 찾을 것을 먼저 필터 칸에 치세요").into());
        return false;
    };
    _ = KillTimer(Some(h), TIMER_FILTER);
    let old = FILTERS.lock().map(|mut fl| std::mem::take(&mut fl[i])).unwrap_or_default();
    if navigate(i, &url) {
        _ = SetWindowTextW(f, w!("")); // its EN_CHANGE finds the filter already empty: nothing is read again
        _ = InvalidateRect(Some(h), None, false); // the filter badge goes
        set_note(tr("Ctrl+Shift+J: to the selected item's folder · Alt+←: back to the folder searched", "Ctrl+Shift+J: 고른 항목의 폴더로 · Alt+←: 원래 폴더로").into());
        true
    } else {
        if let Ok(mut fl) = FILTERS.lock() {
            fl[i] = old;
        }
        warn(tr("Windows Search could not open here", "여기서는 Windows 검색을 열 수 없습니다").into());
        false
    }
}

// Filter icon or Alt+↓ in the filter: show only one kind of file (folders stay), like Explorer's search "Kind".
pub(crate) unsafe fn kind_menu(i: usize) {
    let (Some(h), Some(f)) = (app(|a| a.panes[i].as_ref().map(|p| p.hwnd)), pane_ctl(i, ID_FILTER)) else { return };
    let cur = filter_of(i);
    // only an actual single selection: the focused item alone doesn't count
    let arr = view_of::<IFolderView2>(i).and_then(|fv| fv.GetSelection(false).ok()).filter(|a| a.GetCount().is_ok_and(|n| n == 1));
    let same = arr.and_then(|a| {
        let it = a.GetItemAt(0).ok()?;
        let dir = it.GetAttributes(SFGAO_FOLDER).ok()?.0 & SFGAO_FOLDER.0 != 0;
        same_type(&pwstr(it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok()?), dir)
    });
    let Ok(menu) = CreatePopupMenu() else { return };
    for (k, (en, ko, spec)) in FILE_KINDS.iter().enumerate() {
        let flags = if cur == *spec { MF_STRING | MF_CHECKED } else { MF_STRING };
        let shown = spec.split(';').take(2).collect::<Vec<_>>().join(", ");
        _ = AppendMenuW(menu, flags, k + 1, &HSTRING::from(format!("{}\t{shown}, …", tr(en, ko))));
    }
    _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let same_label = tr(SAME_TYPE_ITEM.0, SAME_TYPE_ITEM.1);
    match &same {
        Some(s) => _ = AppendMenuW(menu, MF_STRING, 100, &HSTRING::from(format!("{same_label} ({})", s.replace('&', "&&")))),
        None => _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 100, &HSTRING::from(same_label)),
    }
    // what Shift+Enter would search, after the item's name (cut as the empty list's words are)
    let typed = text_of(f);
    let typed = typed.trim();
    let search = tr(SEARCH_ITEM.0, SEARCH_ITEM.1);
    let can = !filter_spec(typed).is_empty() && app(|a| search_root(&a.s.paths[i]));
    let shown = match typed.char_indices().nth(EMPTY_SPEC_MAX) {
        Some((cut, _)) => format!("{}…", &typed[..cut]),
        None => typed.to_string(),
    };
    let label = if can { format!("{search}: “{}”\tShift+Enter", shown.replace('&', "&&")) } else { format!("{search}\tShift+Enter") };
    _ = AppendMenuW(menu, if can { MF_STRING } else { MF_STRING | MF_GRAYED }, 102, &HSTRING::from(label));
    let clear = if cur.is_empty() && text_of(f).is_empty() { MF_STRING | MF_GRAYED } else { MF_STRING };
    _ = AppendMenuW(menu, clear, 101, &HSTRING::from(tr(CLEAR_FILTER_ITEM.0, CLEAR_FILTER_ITEM.1)));
    let pg = pane_geo_of(h, app(|a| a.dpi));
    let mut at = POINT { x: pg.filt.left, y: pg.filt.bottom };
    _ = ClientToScreen(h, &mut at);
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, at.x, at.y, None, h, None).0 as usize;
    _ = DestroyMenu(menu);
    let spec = match pick {
        1..=6 => Some(FILE_KINDS[pick - 1].2.to_string()),
        100 => same,
        101 => Some(String::new()),
        // the filter's words searched, not put in the filter
        102 => {
            filter_search(i);
            None
        }
        _ => None,
    };
    if let Some(s) = spec {
        _ = SetWindowTextW(f, &HSTRING::from(s));
        if pick == 100 {
            remember_filter(i);
        }
        apply_filter(i);
    }
    focus_view(i);
}

// Pane-sticky view mode and columns (order, widths, sort): remember them before leaving a folder,
// re-apply after arriving. Columns seen in shell places (This PC ...) are theirs, not the pane's.
pub(crate) unsafe fn save_view(i: usize) {
    if app(|a| a.panes[i].as_ref().is_none_or(|p| p.pending.is_some() || p.settle.is_some())) {
        return; // columns are about to be put on, or still settling: don't overwrite them
    }
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    free_min_widths(view_list(&fv)); // a list made after the folder change gets it here
    let (mut m, mut z) = (FOLDERVIEWMODE(0), 0);
    if fv.GetViewModeAndIconSize(&mut m, &mut z).is_ok() {
        app(|a| a.s.views[i] = (m.0, z));
    }
    let lv = view_list(&fv);
    if let Some(c) = read_cols(&fv, lv).filter(|_| app(|a| is_fs(&a.s.paths[i]))) {
        app(|a| a.s.cols[i] = unfitted(c, &a.s.cols[i], lv));
    }
}

// ---------- View > Size the Name column to fit the pane (Finder's lists, Directory Opus' auto-sized columns) ----------

// Columns read from the list `lv`, whose name column may be fitted: that width as the pane keeps it (`kept`), so
// resizing a pane is no change to save and the user's own width is there again with the switch off. Windows 11's newer
// list (view_list finds none) is never fitted: as read.
fn unfitted(read: String, kept: &str, lv: HWND) -> String {
    if FIT_ON.load(Ordering::Relaxed) && !lv.0.is_null() { keep_name_w(&read, kept) } else { read }
}

// The view (LV_VIEW_*) of a list whose columns are its pane's: the classic one, in a folder on disk; else None.
unsafe fn own_cols_view(lv: HWND) -> Option<u32> {
    let own = !lv.0.is_null() && pane_of(lv).is_some_and(|i| app(|a| is_fs(&a.s.paths[i])) && !stale(i));
    own.then(|| SendMessageW(lv, LVM_GETVIEW, None, None).0 as u32)
}

// Whether that list's name column can be fitted now: in Details only.
unsafe fn fit_place(lv: HWND) -> bool {
    own_cols_view(lv) == Some(LV_VIEW_DETAILS)
}

// The width for that list's name column beside `others` px of other columns; None: it isn't fitted.
unsafe fn fit_room(lv: HWND, others: u32) -> Option<u32> {
    if !FIT_ON.load(Ordering::Relaxed) || !fit_place(lv) {
        return None;
    }
    let mut rc = RECT::default();
    _ = GetClientRect(lv, &mut rc);
    (rc.right > 0).then(|| name_col_w(rc.right, others, GetDpiForWindow(lv) as i32))
}

// Asks the list for a fit once what goes on now is over; one waiting is enough (the subclass' own data says so).
unsafe fn post_fit(lv: HWND, waits: bool) {
    if !waits && FIT_ON.load(Ordering::Relaxed) && PostMessageW(Some(lv), WM_FIT_NAME, WPARAM(0), LPARAM(0)).is_ok() {
        _ = SetWindowSubclass(lv, Some(list_floor_proc), 3, 1);
    }
}

// Fits the name column of a list to what its other columns leave; whether its width had to change. Not while the mouse
// holds the header: a border being dragged stays under it, and letting go asks again.
unsafe fn fit_name_col(lv: HWND) -> bool {
    if !FIT_ON.load(Ordering::Relaxed) || !fit_place(lv) {
        return false;
    }
    let header = HWND(SendMessageW(lv, LVM_GETHEADER, None, None).0 as _);
    if !header.0.is_null() && GetCapture() == header {
        return false;
    }
    let fv = pane_of(lv).and_then(|i| view_of::<IFolderView2>(i)).filter(|fv| view_list(fv) == lv);
    let Some(cm) = fv.and_then(|fv| fv.cast::<IColumnManager>().ok()) else { return false };
    let (name, titles) = (col_info(&cm, &SORT_KEYS[0].0).0, list_titles(lv));
    let Some(at) = titles.iter().position(|t| !name.is_empty() && *t == name) else { return false };
    let width = |c: usize| SendMessageW(lv, LVM_GETCOLUMNWIDTH, Some(WPARAM(c)), None).0.max(0) as u32;
    let others = (0..titles.len()).filter(|&c| c != at).map(width).sum();
    let Some(w) = fit_room(lv, others).filter(|&w| w != width(at)) else { return false };
    FITTING.store(true, Ordering::Relaxed);
    SendMessageW(lv, LVM_SETCOLUMNWIDTH, Some(WPARAM(at)), Some(LPARAM(w as isize)));
    FITTING.store(false, Ordering::Relaxed);
    true
}

// The switch: on, every pane's name column is fitted now; off, each goes back to the width its pane keeps.
pub(crate) unsafe fn toggle_fit_name() {
    for i in 0..MAXP {
        save_view(i); // the widths as they are, before the switch changes what is read
    }
    let on = app(|a| {
        a.s.fit_name ^= true;
        a.s.fit_name
    });
    FIT_ON.store(on, Ordering::Relaxed);
    for i in 0..MAXP {
        let Some(fv) = view_of::<IFolderView2>(i) else { continue };
        let lv = view_list(&fv);
        // off, icons too: a width fitted in Details before is still there, and save_view would keep it. Not the List
        // view: a column's width is every cell's there
        if on {
            fit_name_col(lv);
        } else if own_cols_view(lv).is_some_and(|v| v != LV_VIEW_LIST) && app(|a| a.panes[i].as_ref().is_some_and(|p| p.settle.is_none())) {
            put_widths(&fv, &app(|a| a.s.cols[i].clone()), lv); // still settling: settle_cols puts them on
        }
    }
}

// Column names in on-screen order, from the pane's list header: dragging a column to a new place
// changes only the header's order, which the view's own column list doesn't follow.
pub(crate) unsafe fn header_names(lv: HWND) -> Vec<String> {
    let n = list_titles(lv).len();
    let mut order = vec![0i32; n];
    SendMessageW(lv, LVM_GETCOLUMNORDERARRAY, Some(WPARAM(n)), Some(LPARAM(order.as_mut_ptr() as isize)));
    let titles = list_titles(lv);
    order.iter().filter_map(|&k| titles.get(k as usize).cloned()).collect()
}

// Column titles of a list, by column index.
pub(crate) unsafe fn list_titles(lv: HWND) -> Vec<String> {
    let header = HWND(SendMessageW(lv, LVM_GETHEADER, None, None).0 as _);
    let n = SendMessageW(header, HDM_GETITEMCOUNT, None, None).0.max(0) as usize;
    (0..n)
        .map(|k| {
            let mut text = [0u16; 128];
            let mut item = HDITEMW { mask: HDI_TEXT, pszText: PWSTR(text.as_mut_ptr()), cchTextMax: text.len() as i32, ..Default::default() };
            SendMessageW(header, HDM_GETITEMW, Some(WPARAM(k)), Some(LPARAM(&mut item as *mut _ as isize)));
            String::from_utf16_lossy(&text[..text.iter().position(|&c| c == 0).unwrap_or(0)])
        })
        .collect()
}

// The list inside a view. During a folder change the old view's list is still around, so it is
// found from the view itself, not by looking through the pane.
pub(crate) unsafe fn view_list(fv: &IFolderView2) -> HWND {
    let view = fv.cast::<IShellView>().and_then(|v| v.GetWindow()).unwrap_or_default();
    FindWindowExW(Some(view), None, w!("SysListView32"), PCWSTR::null()).unwrap_or_default()
}

// Whether pane i's list is a DirectUIHWND: no list message reaches it, so it can't be recoloured.
pub(crate) unsafe fn dui_list(i: usize) -> bool {
    let view = view_of::<IShellView>(i).and_then(|v| v.GetWindow().ok());
    view.is_some_and(|v| FindWindowExW(Some(v), None, w!("DirectUIHWND"), PCWSTR::null()).is_ok())
}

// Whether h is the file list of the view window. The list is a SysListView32 on some systems and a
// DirectUIHWND on others, where view_list finds nothing; both are the list when they sit inside the view.
pub(crate) unsafe fn in_view_list(view: HWND, h: HWND) -> bool {
    !view.0.is_null() && list_class(h) && (view == h || IsChild(view, h).as_bool())
}

// A file list's window class, either kind. No COM, no message: press_hook may ask.
pub(crate) unsafe fn list_class(h: HWND) -> bool {
    let mut c = [0u16; 32];
    let n = (GetClassNameW(h, &mut c).max(0) as usize).min(c.len());
    matches!(String::from_utf16_lossy(&c[..n]).as_str(), "DirectUIHWND" | "SysListView32")
}

// Explorer puts a floor under some columns (Size stops at 90 px) so numbers never get cut, and puts it
// back whenever a column changes (through an interface, not messages we could catch). In a pane the
// user decides: the floor is lowered to a sliver right before each resize, a drag on the header or a
// width set on the list.
pub(crate) unsafe fn free_min_widths(lv: HWND) {
    if lv.0.is_null() {
        return;
    }
    let mut was = 0usize;
    let first = !GetWindowSubclass(lv, Some(list_floor_proc), 3, Some(&mut was as *mut _)).as_bool();
    _ = SetWindowSubclass(lv, Some(list_floor_proc), 3, was);
    if first {
        // the view puts its floor back on the first width change a list sees, and only then: spend that
        // change here (a pixel wider and back) so the user's first drag already goes below it
        let header = HWND(SendMessageW(lv, LVM_GETHEADER, None, None).0 as _);
        for c in 0..SendMessageW(header, HDM_GETITEMCOUNT, None, None).0.max(0) as usize {
            let w = SendMessageW(lv, LVM_GETCOLUMNWIDTH, Some(WPARAM(c)), None).0;
            SendMessageW(lv, LVM_SETCOLUMNWIDTH, Some(WPARAM(c)), Some(LPARAM(w + 1)));
            SendMessageW(lv, LVM_SETCOLUMNWIDTH, Some(WPARAM(c)), Some(LPARAM(w)));
        }
        post_fit(lv, false); // a pane with no columns kept yet has none put on
    }
    // and no snapping to the floor or ideal width while dragging, no automatic sizing: the user's width
    let snap = LVS_EX_COLUMNSNAPPOINTS | LVS_EX_AUTOSIZECOLUMNS;
    if SendMessageW(lv, LVM_GETEXTENDEDLISTVIEWSTYLE, None, None).0 as usize & snap != 0 {
        SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, Some(WPARAM(snap)), Some(LPARAM(0)));
    }
}

pub(crate) unsafe fn lower_floors(lv: HWND) {
    let floor = 20 * GetDpiForWindow(lv) as i32 / 96;
    let header = HWND(SendMessageW(lv, LVM_GETHEADER, None, None).0 as _);
    for c in 0..SendMessageW(header, HDM_GETITEMCOUNT, None, None).0.max(0) as usize {
        let mut col = LVCOLUMNW { mask: LVCF_MINWIDTH, ..Default::default() };
        if SendMessageW(lv, LVM_GETCOLUMNW, Some(WPARAM(c)), Some(LPARAM(&mut col as *mut _ as isize))).0 != 0 && col.cxMin > floor {
            let lower = LVCOLUMNW { mask: LVCF_MINWIDTH, cxMin: floor, ..Default::default() };
            SendMessageW(lv, LVM_SETCOLUMNW, Some(WPARAM(c)), Some(LPARAM(&lower as *const _ as isize)));
        }
    }
}

pub(crate) unsafe extern "system" fn list_floor_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, fit_waits: usize) -> LRESULT {
    let resize = match msg {
        LVM_SETCOLUMNWIDTH => true,
        WM_NOTIFY => matches!((*(lp.0 as *const NMHDR)).code, HDN_BEGINTRACKW | HDN_TRACKW | HDN_ITEMCHANGINGW),
        _ => false,
    };
    if resize {
        lower_floors(h);
    }
    // the view stops a column coming down from above its floor at the floor (through its own channel,
    // not a message): the narrowing asked for goes on again right after, from the floor, where it isn't stopped
    // (not the fit's own change: it would cancel one still on its way)
    if msg == WM_NOTIFY && (*(lp.0 as *const NMHDR)).code == HDN_ITEMCHANGINGW && !FITTING.load(Ordering::Relaxed) {
        let nm = &*(lp.0 as *const NMHEADERW);
        if !nm.pitem.is_null() && (*nm.pitem).mask.0 & HDI_WIDTH.0 != 0 {
            let floor = 20 * GetDpiForWindow(h) as i32 / 96; // never all the way to nothing
            let (col, want) = (nm.iItem, (*nm.pitem).cxy.max(floor));
            let now = SendMessageW(h, LVM_GETCOLUMNWIDTH, Some(WPARAM(col as usize)), None).0 as i32;
            let ask = if want < now { (col as i64) << 32 | want as i64 } else { -1 };
            NARROWING.store(ask, Ordering::Relaxed); // a newer change (or a widening) cancels an older one
            if ask >= 0 {
                _ = PostMessageW(Some(h), WM_NARROW_AGAIN, WPARAM(col as usize), LPARAM(want as isize));
            }
        }
    }
    if msg == WM_NARROW_AGAIN {
        let (col, want) = (wp.0, lp.0 as i32);
        if NARROWING.load(Ordering::Relaxed) == ((col as i64) << 32 | want as i64)
            && SendMessageW(h, LVM_GETCOLUMNWIDTH, Some(WPARAM(col)), None).0 as i32 != want // stopped at the floor, or let through to nothing
        {
            NARROWING.store(-1, Ordering::Relaxed);
            SendMessageW(h, LVM_SETCOLUMNWIDTH, Some(WPARAM(col)), Some(LPARAM(want as isize)));
            post_fit(h, fit_waits != 0);
        }
        return LRESULT(0);
    }
    if msg == WM_FIT_NAME {
        if wp.0 == 0 {
            _ = SetWindowSubclass(h, Some(list_floor_proc), 3, 0);
        }
        if fit_name_col(h) && wp.0 == 1 {
            set_note(tr("The Name column fits the pane width · View menu (Alt) to turn it off", "이름 열은 패널 폭에 맞춰집니다 · 보기 메뉴(Alt)에서 끄기").into());
        }
        return LRESULT(0);
    }
    // the room or the other columns changed: resized, a scroll bar come or gone, a column added, taken out or let go
    match msg {
        WM_SIZE | LVM_INSERTCOLUMNW | LVM_DELETECOLUMN => post_fit(h, fit_waits != 0),
        WM_NOTIFY if matches!((*(lp.0 as *const NMHDR)).code, HDN_ENDTRACKW | HDN_DIVIDERDBLCLICKW) => {
            // the name's own border let go: fitted again, and the status line says why
            if (*(lp.0 as *const NMHEADERW)).iItem == 0 && FIT_ON.load(Ordering::Relaxed) {
                _ = PostMessageW(Some(h), WM_FIT_NAME, WPARAM(1), LPARAM(0));
            } else {
                post_fit(h, fit_waits != 0);
            }
        }
        _ => {}
    }
    let r = DefSubclassProc(h, msg, wp, lp);
    // a name cut in its middle (cut_row) changes all along with its column, not just at its end, where the list redraws
    let names = match msg {
        LVM_SETCOLUMNWIDTH => wp.0 == 0,
        WM_NOTIFY if (*(lp.0 as *const NMHDR)).code == HDN_ITEMCHANGEDW => {
            let nm = &*(lp.0 as *const NMHEADERW);
            nm.iItem == 0 && !nm.pitem.is_null() && (*nm.pitem).mask.0 & HDI_WIDTH.0 != 0
        }
        _ => false,
    };
    if names {
        _ = InvalidateRect(Some(h), None, true);
    }
    r
}

pub(crate) const WM_NARROW_AGAIN: u32 = WM_APP + 41;
pub(crate) const WM_FIT_NAME: u32 = WM_APP + 97; // to a list: fit_name_col; wParam 1 = its name column was just dragged
pub(crate) const WM_DROP_OPEN: u32 = WM_APP + 42;
pub(crate) const WM_PEEK_DONE: u32 = WM_APP + 43; // wParam = gen; the picture itself stays in PEEK
pub(crate) const WM_PANE_ICON: u32 = WM_APP + 44; // wParam = ticket, lParam = system image list index (-1: none)
pub(crate) const WM_DRIVES: u32 = WM_APP + 45; // drives may have come or gone: refresh_drives
pub(crate) const WM_KIDS: u32 = WM_APP + 46; // wParam = request id; the list itself stays in KIDS
pub(crate) const WM_THEME_SYNC: u32 = WM_APP + 47; // Windows light/dark may have changed: theme_sync
pub(crate) const WM_PEEK_HOSTED: u32 = WM_APP + 49; // wParam = preview generation, lParam = 1 shown / 0 failed
pub(crate) const WM_PEEK_LOST: u32 = WM_APP + 48; // the preview went inactive: close it unless it is active again
pub(crate) const WM_GROUPED: u32 = WM_APP + 52; // Ctrl+F7 moved everything in; the details stay in GROUPED
pub(crate) const WM_STAMPED: u32 = WM_APP + 61; // Shift+F5's dated copies, Ctrl+M, _'s or Ctrl+M, }'s swap are done; the details stay in STAMPED, COPIED or REPLACED
pub(crate) const WM_UNGROUPED: u32 = WM_APP + 80; // Ctrl+Shift+F7's folders are taken apart; the details stay in UNGROUPED
pub(crate) const WM_MADE: u32 = WM_APP + 81; // Ctrl+M, +'s folders are made; the details stay in MADE
pub(crate) const WM_EDITED: u32 = WM_APP + 64; // Ctrl+E's files were handed to their editors; lParam = Box<Edited>
pub(crate) const WM_OPENED_WITH: u32 = WM_APP + 94; // Alt+Shift+Enter's files were handed to the app; lParam = Box<(note, failed)>
pub(crate) const WM_FONT_SYNC: u32 = WM_APP + 58; // Windows' text size may have changed: refont if the UI font did
pub(crate) static NARROWING: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(-1); // column << 32 | width
static FITTING: AtomicBool = AtomicBool::new(false); // fit_name_col is setting its width


// The view's visible columns with widths, put in on-screen order by name, then its sort columns.
// Widths come from the list: one narrowed below the view's floor is only there (the view still says 90).
pub(crate) unsafe fn read_cols(fv: &IFolderView2, lv: HWND) -> Option<String> {
    let cm: IColumnManager = fv.cast().ok()?;
    let (titles, shown) = (list_titles(lv), header_names(lv));
    let mut keys = vec![PROPERTYKEY::default(); cm.GetColumnCount(CM_ENUM_VISIBLE).ok()? as usize];
    cm.GetColumns(CM_ENUM_VISIBLE, &mut keys).ok()?;
    let info = |k: &PROPERTYKEY| {
        let mask = (CM_MASK_WIDTH.0 | CM_MASK_NAME.0) as u32;
        let mut ci = CM_COLUMNINFO { cbSize: size_of::<CM_COLUMNINFO>() as u32, dwMask: mask, ..Default::default() };
        _ = cm.GetColumnInfo(k, &mut ci);
        let name = String::from_utf16_lossy(&ci.wszName[..ci.wszName.iter().position(|&c| c == 0).unwrap_or(0)]);
        let on_list = titles.iter().position(|t| *t == name).map(|c| SendMessageW(lv, LVM_GETCOLUMNWIDTH, Some(WPARAM(c)), None).0 as u32);
        (*k, on_list.filter(|&w| w > 0).unwrap_or(ci.uWidth), name)
    };
    let mut left: Vec<_> = keys.iter().map(info).collect();
    let mut cols = Vec::new();
    for name in &shown {
        if let Some(at) = left.iter().position(|c| c.2 == *name) {
            cols.push(left.remove(at));
        }
    }
    cols.extend(left); // any the header didn't name keep the view's order
    let cols: Vec<_> = cols.into_iter().map(|(k, w, _)| (k, w)).collect();
    let mut sort = vec![SORTCOLUMN::default(); fv.GetSortColumnCount().ok()?.max(0) as usize];
    fv.GetSortColumns(&mut sort).ok()?;
    Some(cols_text(&cols, &sort.iter().map(|c| (c.propkey, c.direction.0)).collect::<Vec<_>>()))
}

// The view keeps its own floor (Size: 90 px) under widths set through it, also when it builds a new
// folder's columns: narrower ones go straight onto the list, which lets them through (list_floor_proc).
// The name's is the fitted one where it is fitted (fit_room), so a folder change doesn't show the kept one first.
pub(crate) unsafe fn put_widths(fv: &IFolderView2, text: &str, lv: HWND) {
    let Ok(cm) = fv.cast::<IColumnManager>() else { return };
    let titles = list_titles(lv);
    for (k, w) in parse_cols(&fitted(text, lv)).0 {
        let mut ci = CM_COLUMNINFO { cbSize: size_of::<CM_COLUMNINFO>() as u32, dwMask: CM_MASK_NAME.0 as u32, ..Default::default() };
        _ = cm.GetColumnInfo(&k, &mut ci);
        let name = String::from_utf16_lossy(&ci.wszName[..ci.wszName.iter().position(|&c| c == 0).unwrap_or(0)]);
        if let Some(c) = titles.iter().position(|t| *t == name) {
            if SendMessageW(lv, LVM_GETCOLUMNWIDTH, Some(WPARAM(c)), None).0 != w as isize {
                SendMessageW(lv, LVM_SETCOLUMNWIDTH, Some(WPARAM(c)), Some(LPARAM(w as isize)));
            }
        }
    }
}

// `text` with the name's width fitted to the list; as it is where it isn't fitted.
unsafe fn fitted(text: &str, lv: HWND) -> String {
    let others = parse_cols(text).0.iter().filter(|c| c.0 != SORT_KEYS[0].0).fold(0u32, |n, c| n.saturating_add(c.1));
    fit_room(lv, others).map_or_else(|| text.to_string(), |w| with_name_w(text, w))
}

pub(crate) unsafe fn apply_cols(fv: &IFolderView2, text: &str, lv: HWND) {
    let (cols, sort) = parse_cols(&fitted(text, lv));
    if let (false, Ok(cm)) = (cols.is_empty(), fv.cast::<IColumnManager>()) {
        if cm.SetColumns(&cols.iter().map(|c| c.0).collect::<Vec<_>>()).is_ok() {
            for (k, w) in &cols {
                let ci = CM_COLUMNINFO { cbSize: size_of::<CM_COLUMNINFO>() as u32, dwMask: CM_MASK_WIDTH.0 as u32, uWidth: *w, ..Default::default() };
                _ = cm.SetColumnInfo(k, &ci);
            }
            put_widths(fv, text, lv);
        }
    }
    if !sort.is_empty() {
        _ = fv.SetSortColumns(&sort.iter().map(|&(propkey, d)| SORTCOLUMN { propkey, direction: SORTDIRECTION(d) }).collect::<Vec<_>>());
    }
}

// Ctrl+F3 / F5 / F6 (Total Commander's keys): column, first direction (size and date: largest / newest
// first, as in the Everything window), status note for the first direction, for the other one.
pub(crate) const SORT_KEYS: [(PROPERTYKEY, i32, [&str; 2], [&str; 2]); 3] = {
    use windows::Win32::Storage::EnhancedStorage::{PKEY_DateModified, PKEY_ItemNameDisplay, PKEY_Size};
    [
        (PKEY_ItemNameDisplay, 1, ["Sorted by name · A→Z", "이름순 · A→Z"], ["Sorted by name · Z→A", "이름순 · Z→A"]),
        (PKEY_DateModified, -1, ["Sorted by date modified · newest first", "수정한 날짜순 · 최신부터"], ["Sorted by date modified · oldest first", "수정한 날짜순 · 오래된 것부터"]),
        (PKEY_Size, -1, ["Sorted by size · largest first", "크기순 · 큰 것부터"], ["Sorted by size · smallest first", "크기순 · 작은 것부터"]),
    ]
};

// The column a list is sorted by first, and its direction. Ok(None) is a list with no sort column; Err is a failed
// query (not the same thing: beep, change nothing).
pub(crate) unsafe fn top_sort(fv: &IFolderView2) -> windows::core::Result<Option<(PROPERTYKEY, i32)>> {
    let mut s = vec![SORTCOLUMN::default(); fv.GetSortColumnCount()?.max(0) as usize];
    if !s.is_empty() {
        fv.GetSortColumns(&mut s)?;
    }
    Ok(s.first().map(|c| (c.propkey, c.direction.0)))
}

// Sorts pane i's list by SORT_KEYS[kind]; the pane keeps it in its columns (also while they settle, when
// save_view doesn't read them). A place without that column (or no view) only beeps.
pub(crate) unsafe fn sort_by(i: usize, kind: usize) {
    let (key, first, note_first, note_other) = SORT_KEYS[kind];
    let Some((fv, cur)) = view_of::<IFolderView2>(i).and_then(|fv| top_sort(&fv).ok().map(|c| (fv, c))) else {
        fail(Fail::SortHere, "");
        return;
    };
    let dir = sort_next(cur, key, first);
    if fv.SetSortColumns(&[SORTCOLUMN { propkey: key, direction: SORTDIRECTION(dir) }]).is_err() || top_sort(&fv).ok() != Some(Some((key, dir))) {
        fail(Fail::SortHere, "");
        return;
    }
    app(|a| {
        if is_fs(&a.s.paths[i]) {
            a.s.cols[i] = with_sort(&a.s.cols[i], key, dir);
        }
        if let Some(c) = a.panes[i].as_mut().and_then(|p| p.pending.as_mut()) {
            *c = with_sort(c, key, dir);
        }
    });
    let n = if dir == first { note_first } else { note_other };
    set_note(tr(n[0], n[1]).into());
}

// ---------- Ctrl+Shift+K: which columns pane i's list shows ----------
// Windows 10 Explorer's View > Add columns, Directory Opus' columns menu, Finder's view options: from the keys.

// Offered under the columns already shown.
pub(crate) const MORE_COLS: [PROPERTYKEY; 12] = {
    use windows::Win32::Storage::EnhancedStorage::*;
    [
        PKEY_ItemTypeText, PKEY_Size, PKEY_DateModified, PKEY_DateCreated, PKEY_FileExtension, PKEY_Image_Dimensions, PKEY_Photo_DateTaken, PKEY_Media_Duration, PKEY_Music_Artist,
        PKEY_Title, PKEY_Author, PKEY_ItemFolderPathDisplay,
    ]
};

// The menu's rows (column, its title, shown now): the shown ones in on-screen order, then the rest of MORE_COLS. One
// the view has no title for is left out.
pub(crate) fn col_rows(shown: &[PROPERTYKEY], title: impl Fn(&PROPERTYKEY) -> String) -> Vec<(PROPERTYKEY, String, bool)> {
    let more = MORE_COLS.iter().filter(|k| !shown.contains(k)).map(|k| (k, false));
    shown.iter().map(|k| (k, true)).chain(more).map(|(k, on)| (*k, title(k), on)).filter(|r| !r.1.is_empty()).collect()
}

// Row n's text: 1 … 9 pick the first nine, later ones have no key (a figure space, as up_rows).
pub(crate) fn col_label(n: usize, title: &str) -> String {
    let title = title.replace('&', "&&");
    if n < 9 { format!("&{}  {title}", n + 1) } else { format!("\u{2007}  {title}") }
}

// A new column's width from the view's default for it: a hidden one may say 0, which would add a column nobody sees.
pub(crate) fn new_col_w(w: u32, dpi: i32) -> u32 {
    let s = |v: u32| v * dpi as u32 / 96;
    if (s(40)..=s(400)).contains(&w) { w } else { s(120) }
}

// A column's title and default width.
unsafe fn col_info(cm: &IColumnManager, k: &PROPERTYKEY) -> (String, u32) {
    let mask = (CM_MASK_DEFAULTWIDTH.0 | CM_MASK_NAME.0) as u32;
    let mut ci = CM_COLUMNINFO { cbSize: size_of::<CM_COLUMNINFO>() as u32, dwMask: mask, ..Default::default() };
    if cm.GetColumnInfo(k, &mut ci).is_err() {
        return (String::new(), 0);
    }
    (String::from_utf16_lossy(&ci.wszName[..ci.wszName.iter().position(|&c| c == 0).unwrap_or(0)]), ci.uDefaultWidth)
}

// Pane i's columns now. While they settle the list isn't read: the pane's kept ones, when those are what is being put
// on (so a second column can be picked right after the first); anything else must settle first, also kept ones without
// the name column (a sort alone, from with_sort on nothing): a pick would leave the list with that one column.
unsafe fn cols_now(i: usize, fv: &IFolderView2) -> std::result::Result<String, Fail> {
    let (pending, settle, kept) = app(|a| {
        let p = a.panes[i].as_ref();
        let kept = Some(a.s.cols[i].clone()).filter(|_| is_fs(&a.s.paths[i]));
        (p.is_none_or(|p| p.pending.is_some()), p.and_then(|p| p.settle.clone()), kept)
    });
    match settle {
        _ if pending => Err(Fail::ColsBusy),
        Some((going_on, _)) => kept
            .filter(|k| parse_cols(k).0 == parse_cols(&going_on).0 && parse_cols(k).0.iter().any(|c| c.0 == SORT_KEYS[0].0))
            .ok_or(Fail::ColsBusy),
        None => {
            let lv = view_list(fv);
            read_cols(fv, lv).map(|c| unfitted(c, kept.as_deref().unwrap_or_default(), lv)).ok_or(Fail::ColsHere)
        }
    }
}

// The columns as a menu under pane i's address bar, the shown ones ticked: a pick shows or hides that one.
pub(crate) unsafe fn cols_menu(i: usize) {
    let Some(h) = app(|a| a.panes[i].as_ref().map(|p| p.hwnd)) else { return };
    let Some((fv, cm)) = view_of::<IFolderView2>(i).and_then(|fv| fv.cast::<IColumnManager>().ok().map(|cm| (fv, cm))) else {
        return fail(Fail::ColsHere, "");
    };
    let (mut m, mut z) = (FOLDERVIEWMODE(0), 0);
    if fv.GetViewModeAndIconSize(&mut m, &mut z).is_ok() && m != FVM_DETAILS {
        return fail(Fail::ColsDetails, "");
    }
    let now = match cols_now(i, &fv) {
        Ok(now) => now,
        Err(why) => return fail(why, ""),
    };
    let shown: Vec<PROPERTYKEY> = parse_cols(&now).0.iter().map(|c| c.0).collect();
    let rows = col_rows(&shown, |k| col_info(&cm, k).0);
    let Ok(menu) = CreatePopupMenu() else { return };
    for (n, (key, title, on)) in rows.iter().enumerate() {
        if n > 0 && !on && rows[n - 1].2 {
            _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        let flags = match on {
            true if *key == SORT_KEYS[0].0 => MF_STRING | MF_CHECKED | MF_GRAYED, // the name always stays
            true => MF_STRING | MF_CHECKED,
            false => MF_STRING,
        };
        _ = AppendMenuW(menu, flags, n + 1, &HSTRING::from(col_label(n, title)));
    }
    let mut rc = RECT::default();
    if let Some(e) = pane_ctl(i, ID_EDIT) {
        _ = GetWindowRect(e, &mut rc);
    }
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, rc.left, rc.bottom, None, h, None).0;
    _ = DestroyMenu(menu);
    focus_view(i);
    let Some((key, title, on)) = rows.get((pick as usize).wrapping_sub(1)) else { return };
    if let Err(why) = show_col(i, *key, !on) {
        return fail(why, "");
    }
    let note = if *on {
        tr("Column removed: {name} · Ctrl+Shift+K to put it back", "열 뺌: {name} · Ctrl+Shift+K로 다시 넣기")
    } else {
        tr("Column added: {name} · Ctrl+Shift+K to take it out", "열 추가: {name} · Ctrl+Shift+K로 다시 빼기")
    };
    set_note(note.replace("{name}", title));
}

// Shows or hides one column of pane i's list. Kept as the pane's only when the view really took it, and only in a
// folder on disk (as save_view); then held as on arrival, while the view builds its columns at its own floor.
unsafe fn show_col(i: usize, key: PROPERTYKEY, on: bool) -> std::result::Result<(), Fail> {
    // asked again: the pane may have moved on while the menu was up
    let fv = view_of::<IFolderView2>(i).ok_or(Fail::ColsHere)?;
    let now = cols_now(i, &fv)?;
    let cm = fv.cast::<IColumnManager>().map_err(|_| Fail::ColsHere)?;
    let text = with_col(&now, key, on.then(|| new_col_w(col_info(&cm, &key).1, app(|a| a.dpi))));
    let lv = view_list(&fv);
    apply_cols(&fv, &text, lv);
    if !read_cols(&fv, lv).is_some_and(|t| parse_cols(&t).0.iter().any(|c| c.0 == key) == on) {
        return Err(Fail::ColsHere);
    }
    let h = app(|a| {
        if !is_fs(&a.s.paths[i]) {
            return None;
        }
        a.s.cols[i] = text.clone();
        let p = a.panes[i].as_mut()?;
        p.settle = Some((text, 4));
        Some(p.hwnd)
    });
    if let Some(h) = h {
        SetTimer(Some(h), TIMER_SETTLE, 50, None);
    }
    Ok(())
}

// ---------- Ctrl+F8: pane i's list under group titles ----------
// Explorer's Group by, Finder's Use Groups. Not kept as the pane's: another folder opens as Windows has it.

// The menu's rows 1 … 5: column, first direction (dates and size: newest / largest first), name in English and Korean.
pub(crate) const GROUP_KEYS: [(PROPERTYKEY, i32, [&str; 2]); 5] = {
    use windows::Win32::Storage::EnhancedStorage::{PKEY_DateCreated, PKEY_DateModified, PKEY_ItemNameDisplay, PKEY_ItemTypeText, PKEY_Size};
    [
        (PKEY_ItemTypeText, 1, ["Type", "유형"]),
        (PKEY_DateModified, -1, ["Date modified", "수정한 날짜"]),
        (PKEY_Size, -1, ["Size", "크기"]),
        (PKEY_ItemNameDisplay, 1, ["Name", "이름"]),
        (PKEY_DateCreated, -1, ["Date created", "만든 날짜"]),
    ]
};

// The column a list is grouped by and its direction; Ok(None): not grouped (the shell's empty key).
pub(crate) unsafe fn top_group(fv: &IFolderView2) -> windows::core::Result<Option<(PROPERTYKEY, i32)>> {
    let (mut key, mut up) = (PROPERTYKEY::default(), windows::core::BOOL::default());
    fv.GetGroupBy(&mut key, Some(&mut up))?;
    Ok((key != PROPERTYKEY::default()).then_some((key, if up.as_bool() { 1 } else { -1 })))
}

// The menu's rows (text, ticked): GROUP_KEYS, then 0, not grouped. Grouped by some other column, none is ticked.
pub(crate) fn group_rows(cur: Option<PROPERTYKEY>, ko: bool) -> Vec<(String, bool)> {
    let mut rows: Vec<_> = GROUP_KEYS.iter().enumerate().map(|(n, g)| (col_label(n, g.2[ko as usize]), cur == Some(g.0))).collect();
    rows.push((format!("&0  {}", if ko { "묶지 않음" } else { "Not grouped" }), cur.is_none()));
    rows
}

// The status line once grouped by GROUP_KEYS[n]. Only by type is Alt+End sure to stop at each title (edge_col).
pub(crate) fn group_note(ko: bool, n: usize, reversed: bool) -> String {
    let (_, _, [en, kr]) = GROUP_KEYS[n];
    let by = if ko { format!("{kr}별로 묶음") } else { format!("Grouped by {}", en.to_lowercase()) };
    let rev = match (reversed, ko) {
        (false, _) => "",
        (true, false) => " (reverse order)",
        (true, true) => " (반대 순서)",
    };
    let next = match (n, ko) {
        (0, false) => " · Alt+End: next group",
        (0, true) => " · Alt+End 다음 묶음",
        _ => "",
    };
    format!("{by}{rev}{next}{}", if ko { " · Ctrl+F8, 0으로 풀기" } else { " · Ctrl+F8, 0 to ungroup" })
}

// The groupings as a menu under pane i's address bar, the one in use ticked.
pub(crate) unsafe fn group_menu(i: usize) {
    let Some(h) = app(|a| a.panes[i].as_ref().map(|p| p.hwnd)) else { return };
    let Some(cur) = view_of::<IFolderView2>(i).and_then(|fv| top_group(&fv).ok()) else {
        return fail(Fail::GroupByHere, "");
    };
    let rows = group_rows(cur.map(|c| c.0), KO.load(Ordering::Relaxed));
    let Ok(menu) = CreatePopupMenu() else { return };
    for (n, (label, on)) in rows.iter().enumerate() {
        if n == GROUP_KEYS.len() {
            _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        let flags = if *on { MF_STRING | MF_CHECKED } else { MF_STRING };
        _ = AppendMenuW(menu, flags, n + 1, &HSTRING::from(label.as_str()));
    }
    let mut rc = RECT::default();
    if let Some(e) = pane_ctl(i, ID_EDIT) {
        _ = GetWindowRect(e, &mut rc);
    }
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, rc.left, rc.bottom, None, h, None).0 as usize;
    _ = DestroyMenu(menu);
    focus_view(i);
    if (1..=rows.len()).contains(&pick) {
        group_by(i, pick - 1);
    }
}

// Groups pane i's list by GROUP_KEYS[n], the one in use the other way round; past the last: not grouped. Said only once
// the view reads back so.
unsafe fn group_by(i: usize, n: usize) {
    // asked again: the pane may have moved on while the menu was up
    let Some((fv, cur)) = view_of::<IFolderView2>(i).and_then(|fv| top_group(&fv).ok().map(|c| (fv, c))) else {
        return fail(Fail::GroupByHere, "");
    };
    let want = GROUP_KEYS.get(n).map(|&(key, first, _)| (key, sort_next(cur, key, first)));
    let (key, dir) = want.unwrap_or_default();
    if fv.SetGroupBy(&key, dir >= 0).is_err() || top_group(&fv).ok() != Some(want) {
        return fail(Fail::GroupByHere, "");
    }
    if want.is_none() {
        return set_note(tr("No longer grouped", "묶음을 풀었음").into());
    }
    // taken, but a view that shows no titles (Details always does); a DirectUIHWND list can't be asked
    let lv = view_list(&fv);
    let (mut m, mut z) = (FOLDERVIEWMODE(0), 0);
    let details = fv.GetViewModeAndIconSize(&mut m, &mut z).is_ok() && m == FVM_DETAILS;
    if !details && !lv.0.is_null() && SendMessageW(lv, LVM_ISGROUPVIEWENABLED, None, None).0 == 0 {
        return warn(tr("This view shows no group titles · Ctrl+Shift+6 switches to Details", "이 보기 방식에서는 묶음 제목이 안 보임 · Ctrl+Shift+6으로 자세히 보기").into());
    }
    set_note(group_note(KO.load(Ordering::Relaxed), n, dir != GROUP_KEYS[n].1));
}

// Ctrl+Shift+1 … 8 (Explorer's own keys): view mode, icon size, status note.
pub(crate) const VIEW_KEYS: [(FOLDERVIEWMODE, i32, [&str; 2]); 8] = [
    (FVM_ICON, 256, ["View: Extra large icons", "보기: 아주 큰 아이콘"]),
    (FVM_ICON, 96, ["View: Large icons", "보기: 큰 아이콘"]),
    (FVM_ICON, 48, ["View: Medium icons", "보기: 보통 아이콘"]),
    (FVM_SMALLICON, 16, ["View: Small icons", "보기: 작은 아이콘"]),
    (FVM_LIST, 16, ["View: List", "보기: 목록"]),
    (FVM_DETAILS, 16, ["View: Details", "보기: 자세히"]),
    (FVM_TILE, 48, ["View: Tiles", "보기: 타일"]),
    (FVM_CONTENT, 32, ["View: Content", "보기: 내용"]),
];

// The view read back is the one asked for; small icons may read back as icons of 16.
pub(crate) fn view_took(want: (FOLDERVIEWMODE, i32), got: (FOLDERVIEWMODE, i32)) -> bool {
    got.0 == want.0 || (want.0 == FVM_SMALLICON && got == (FVM_ICON, want.1))
}

// Shows pane i's list as VIEW_KEYS[n]; the pane keeps it, also when pressed while a folder opens (save_view
// doesn't read the view then). A place that refuses it (or no view) only says so.
pub(crate) unsafe fn set_view(i: usize, n: usize) {
    let (mode, size, note) = VIEW_KEYS[n];
    save_view(i); // the columns as they are now, before the view changes
    let (mut m, mut z) = (FOLDERVIEWMODE(0), 0);
    let took = view_of::<IFolderView2>(i).is_some_and(|fv| {
        fv.SetViewModeAndIconSize(mode, size).is_ok() && fv.GetViewModeAndIconSize(&mut m, &mut z).is_ok() && view_took((mode, size), (m, z))
    });
    if !took {
        fail(Fail::ViewHere, "");
        return;
    }
    app(|a| a.s.views[i] = (m.0, z));
    if let Some(fv) = view_of::<IFolderView2>(i) {
        fit_name_col(view_list(&fv)); // back in Details: the pane may have been resized meanwhile
    }
    set_note(tr(note[0], note[1]).into());
}

// ---------- Ctrl+Shift+9: every other pane shown as this one ----------
// Explorer's "Apply to Folders", Excel's format painter; the name filter's Ctrl+Enter does the same for filters.

// A pane's view mode and icon size, and its columns and sort (cols_text); None: those were left alone.
pub(crate) type PaneLook =((i32, i32), Option<String>);

// What Ctrl+Shift+9 did, for the same key to take back.
pub(crate) struct ViewAll {
    pub(crate) src: (HWND, PaneLook),
    pub(crate) panes: Vec<(HWND, PaneLook, PaneLook)>, // each pane changed: before, after
}

// The same view, columns in the same order and sort. Not the widths: the view moves them by a pixel or two.
pub(crate) fn same_look(a: &PaneLook, b: &PaneLook) -> bool {
    let cols = |l: &PaneLook| {
        l.1.as_deref().map(|t| {
            let (cols, sort) = parse_cols(t);
            (cols.into_iter().map(|c| c.0).collect::<Vec<_>>(), sort)
        })
    };
    let ((ma, za), (mb, zb)) = (a.0, b.0);
    ma == mb && (ma != FVM_ICON.0 || za == zb) && cols(a) == cols(b)
}

// The panes (slot, the look to go back to) the key puts back: pressed again in the same pane, itself unchanged, those
// still looking as it left them. Empty: it applies afresh. `live`: the other panes now (slot, window, view, columns).
pub(crate) fn view_undo(did: Option<&ViewAll>, src: HWND, now: &PaneLook, live: &[(usize, HWND, (i32, i32), String)]) -> Vec<(usize, PaneLook)> {
    let Some(did) = did.filter(|d| d.src.0 == src && same_look(&d.src.1, now)) else { return Vec::new() };
    let back = |(h, before, after): &(HWND, PaneLook, PaneLook)| {
        let (j, _, view, cols) = live.iter().find(|l| l.1 == *h)?;
        same_look(&(*view, after.1.is_some().then(|| cols.clone())), after).then(|| (*j, before.clone()))
    };
    did.panes.iter().filter_map(back).collect()
}

// The status line after it: `n` panes done, `bad` that wouldn't change, `cols`: columns and sort went along.
pub(crate) fn view_all_note(ko: bool, undo: bool, n: usize, bad: usize, cols: bool) -> String {
    let s = if n == 1 { "" } else { "s" };
    let mut t = match (n, bad, ko) {
        (0, 0, false) => return "Only one pane is open · no other pane to match".into(),
        (0, 0, true) => return "패널이 하나뿐 · 맞출 다른 패널이 없음".into(),
        (0, _, false) => return format!("The view couldn't be changed in the other panes ({bad})"),
        (0, _, true) => return format!("다른 패널 {bad}개의 보기를 바꾸지 못함"),
        _ if undo && ko => format!("패널 {n}개를 원래 보기로 되돌림"),
        _ if undo => format!("{n} pane{s} back to the view before"),
        (.., true) => format!("다른 패널 {n}개를 이 패널처럼 맞춤 ({})", if cols { "보기·열·정렬" } else { "보기" }),
        (.., false) => format!("{n} other pane{s} set like this one ({})", if cols { "view, columns, sort" } else { "view" }),
    };
    if bad > 0 {
        t += &if ko { format!(" · {bad}개는 못 바꿈") } else { format!(" · {bad} couldn't change") };
    }
    if !undo {
        t += if ko { " · Ctrl+Shift+9로 되돌리기" } else { " · Ctrl+Shift+9 to undo" };
    }
    t
}

// Shows pane j as `look`, kept as the pane's; the view as it reads back, None: it wouldn't change. One still opening
// its folder only has it noted: on_nav puts it on. Outside a folder on disk the columns are kept, not shown.
unsafe fn put_look(j: usize, (view, cols): &PaneLook) -> Option<(i32, i32)> {
    let waits = app(|a| {
        let pending = a.panes[j].as_mut()?.pending.as_mut()?;
        if let Some(c) = cols {
            (*pending, a.s.cols[j]) = (c.clone(), c.clone());
        }
        a.s.views[j] = *view;
        Some(*view)
    });
    if waits.is_some() {
        return waits;
    }
    let fv = view_of::<IFolderView2>(j)?;
    // no view noted yet (a new pane's): it opened in Details
    let (mode, size) = if view.0 == 0 { (FVM_DETAILS, 16) } else { (FOLDERVIEWMODE(view.0), view.1) };
    let (mut m, mut z) = (FOLDERVIEWMODE(0), 0);
    if fv.SetViewModeAndIconSize(mode, size).is_err() || fv.GetViewModeAndIconSize(&mut m, &mut z).is_err() || !view_took((mode, size), (m, z)) {
        return None;
    }
    app(|a| a.s.views[j] = (m.0, z));
    if let Some(text) = cols {
        let fs = app(|a| {
            a.s.cols[j] = text.clone();
            is_fs(&a.s.paths[j])
        });
        if fs && !text.is_empty() {
            let lv = view_list(&fv);
            free_min_widths(lv);
            apply_cols(&fv, text, lv);
            let h = app(|a| {
                let p = a.panes[j].as_mut()?;
                p.settle = Some((text.clone(), 4));
                Some(p.hwnd)
            });
            if let Some(h) = h {
                SetTimer(Some(h), TIMER_SETTLE, 50, None);
            }
        }
    }
    Some((m.0, z))
}

// Ctrl+Shift+9 in pane i: its view, columns and sort on every other open pane (also those a zoom hides); again: undone.
// Columns go only between folders on disk, as save_view keeps them. Folders, selections, filters and focus stay.
pub(crate) unsafe fn view_all(i: usize) {
    let Some((h, fs, pending)) = app(|a| a.panes[i].as_ref().map(|p| (p.hwnd, is_fs(&a.s.paths[i]), p.pending.is_some()))) else { return };
    if pending {
        return fail(Fail::ColsBusy, ""); // still opening its first folder: there may be no view to read yet
    }
    let (mut m, mut z) = (FOLDERVIEWMODE(0), 0);
    let Some(fv) = view_of::<IFolderView2>(i).filter(|fv| fv.GetViewModeAndIconSize(&mut m, &mut z).is_ok()) else {
        return fail(Fail::ViewHere, "");
    };
    let cols = match cols_now(i, &fv) {
        Err(Fail::ColsBusy) => return fail(Fail::ColsBusy, ""),
        now => now.ok().filter(|c| fs && !parse_cols(c).0.is_empty()),
    };
    let src: PaneLook =((m.0, z), cols);
    let others: Vec<usize> = app(|a| (0..a.s.panes()).filter(|&j| j != i && a.panes[j].is_some()).collect());
    for &j in &others {
        save_view(j);
    }
    let (did, live) = app(|a| {
        let now = |&j: &usize| {
            let p = a.panes[j].as_ref()?;
            let kept = &a.s.cols[j];
            // just put on by "open in": not the pane's kept ones until they have settled
            let going_on = p.settle.as_ref().map(|s| &s.0).filter(|s| parse_cols(s).0 != parse_cols(kept).0);
            Some((j, p.hwnd, a.s.views[j], p.pending.as_ref().or(going_on).unwrap_or(kept).clone()))
        };
        let live: Vec<_> = others.iter().filter_map(now).collect();
        (a.view_all.take(), live)
    });
    let back = view_undo(did.as_ref(), h, &src, &live);
    let undo = !back.is_empty();
    let (n, bad, with_cols);
    if undo {
        n = back.iter().filter(|(j, look)| put_look(*j, look).is_some()).count();
        (bad, with_cols) = (back.len() - n, false);
    } else {
        let mut panes = Vec::new();
        let all = live.len();
        for (j, hj, view, cols) in live {
            let want: PaneLook =(src.0, src.1.clone().filter(|_| app(|a| is_fs(&a.s.paths[j]))));
            if let Some(got) = put_look(j, &want) {
                panes.push((hj, (view, want.1.is_some().then_some(cols)), (got, want.1)));
            }
        }
        n = panes.len();
        (bad, with_cols) = (all - n, panes.iter().any(|p| p.2 .1.is_some()));
        app(|a| a.view_all = Some(ViewAll { src: (h, src), panes }));
    }
    let note = view_all_note(KO.load(Ordering::Relaxed), undo, n, bad, with_cols);
    if n == 0 {
        warn(note);
    } else {
        set_note(note);
    }
}

// A few passes after a folder change (50, 150, 400, 1000 ms) put narrow widths back as the view builds
// its columns at its own floor; then the pane's columns are read from the view again.
pub(crate) unsafe fn settle_cols(h: HWND) {
    _ = KillTimer(Some(h), TIMER_SETTLE);
    let Some(i) = pane_of(h) else { return };
    let Some((cols, left)) = app(|a| a.panes[i].as_ref().and_then(|p| p.settle.clone())) else { return };
    if let Some(fv) = view_of::<IFolderView2>(i) {
        let lv = view_list(&fv); // the new folder's list exists by now
        free_min_widths(lv);
        put_widths(&fv, &cols, lv);
    }
    let left = left - 1;
    app(|a| {
        if let Some(p) = a.panes[i].as_mut() {
            p.settle = (left > 0).then(|| (cols, left));
        }
    });
    if left > 0 {
        SetTimer(Some(h), TIMER_SETTLE, [1000, 400, 150][left as usize - 1], None);
    }
}

pub(crate) fn tabs_on() -> bool {
    TABS_ON.load(Ordering::Relaxed)
}

pub(crate) unsafe fn on_nav(i: usize, pidl: *const ITEMIDLIST) {
    let parse = name(pidl, SIGDN_DESKTOPABSOLUTEPARSING);
    let disp = name(pidl, SIGDN_DESKTOPABSOLUTEEDITING);
    let mut pass_on = None;
    let (mut moved, mut up, mut kept, mut glance_quit) = (false, false, false, false);
    let res = app(|a| {
        let fs = is_fs(&parse);
        let old = std::mem::replace(&mut a.s.paths[i], parse.clone());
        moved = old != parse; // not F5 or the name filter reading the same folder again
        if let Some(w) = a.net.get_mut(i).filter(|_| moved) {
            *w = NetWatch::default(); // a new folder's watch starts over (net_stamped)
        }
        up = spot_up(&old, &parse);
        // a pane kept from the last session (read before it is cleared below): a.s.paths already held the new
        // session's folder, so `moved` is false, yet the pane has just come to it from another
        kept = a.panes[i].as_ref().is_some_and(|p| p.stale);
        if let Some(p) = a.panes[i].as_mut() {
            unplug_step(&mut p.unplugged, Nav::Complete, &parse);
        }
        // a followed rename is no visit: its old name no longer exists (shell_tick fixed the recent list)
        let followed = a.panes[i].as_mut().and_then(|p| rec_step(&mut p.follow, Nav::Complete, &parse)).is_some();
        // a pane still waiting its turn (sync_panes) went somewhere first: its saved folder was never shown, so no
        // visit, and it no longer opens that one
        let waited = a.panes[i].as_mut().is_some_and(|p| std::mem::take(&mut p.wait_first));
        // navigating together: a move of the user's is passed on to the partner (lock_follow, once this callback is
        // over); one Grids made (a rename followed, a missing folder's parent, a pulled drive's This PC, a waiting
        // pane's first folder, the partner's follow, a tab change) only makes the two folders the new starting point.
        // Held outside a pair: a quick view's folder (or its way back), which is no visit either
        let held = a.panes[i].as_mut().and_then(|p| rec_step(&mut p.lock_hold, Nav::Complete, &parse));
        let glanced = held.is_some() && !a.lock.as_ref().is_some_and(|l| l.panes.contains(&i));
        if followed {
            follow_note(a, &disp);
        } else if !waited && !glanced {
            visit(&mut a.s.recent, &old, &a.s.paths[i]);
        }
        let recovered = a.panes[i].as_mut().and_then(|p| rec_step(&mut p.recover, Nav::Complete, &parse));
        if let Some(m) = &recovered {
            gone_note(a, m, &disp); // update_status shows it
        }
        let unplugged = a.panes[i].as_ref().is_some_and(|p| p.unplugged.is_some());
        // the quick view's showing pane taken elsewhere by the user: off, left there (F5 or a filter isn't a move)
        glance_quit = moved && held.is_none() && !followed && !waited && recovered.is_none() && !unplugged && a.glance.as_ref().is_some_and(|g| g.panes[1] == i);
        if let Some(l) = a.lock.as_mut().filter(|l| l.panes.contains(&i)) {
            if followed || waited || held.is_some() || unplugged || recovered.is_some() {
                l.at = l.panes.map(|k| a.s.paths[k].clone());
                // a follow pairs its arrival with the partner folder it was worked out from, not wherever the partner
                // has gone since (that move's WM_LOCK_GO is still queued and goes from here)
                if let Some(from) = held.filter(|m| !m.is_empty()) {
                    l.at[if l.panes[0] == i { 1 } else { 0 }] = from;
                }
            } else {
                pass_on = Some(a.main);
            }
        }
        let (v, own) = (a.s.views[i], a.s.cols[i].clone());
        let vol = vol_key(&a.s.paths[i]); // the icon lookup's drive or share (None = a shell place)
        a.panes[i].as_mut().map(|p| {
            p.disp = disp.clone();
            p.stale = false; // a pane kept from the last session shows the new one's folder now
            // the old folder's icon goes with its address (sync_addr below repaints the pill); a new lookup starts
            (p.icon, p.ticket) = (-1, next_ticket(&ICON_TICKET));
            // waiting columns (session, open in) first, else the pane's own; none in shell places
            let cols = p.pending.take().unwrap_or(own);
            (p.hwnd, p.eb.clone(), v, Some(cols).filter(|c| fs && !c.is_empty()), (p.ticket, vol))
        })
    });
    // posted, not browsed from here: the partner's own navigation stays out of this one's callback
    if let Some(main) = pass_on {
        _ = PostMessageW(Some(main), WM_LOCK_GO, WPARAM(i), LPARAM(0));
    }
    if glance_quit {
        glance_off(false);
    }
    // the quick find box read this pane's old folder: it closes
    if moved {
        qf_gone(Some(i));
        // onto or off a removable drive: its removal watch opens or closes (eject_watch_sync), out of this callback
        _ = PostMessageW(Some(app(|a| a.main)), WM_EJECT_SYNC, WPARAM(0), LPARAM(0));
    }
    let Some((h, eb, view, cols, (ticket, vol))) = res else {
        return;
    };
    if let Ok(e) = GetDlgItem(Some(h), ID_EDIT) {
        _ = SetWindowTextW(e, &HSTRING::from(disp.as_str()));
        sync_addr(h);
        show_path_end(e, &disp);
    }
    request_icon(h, ticket, pidl, vol);
    if tabs_on() {
        repaint_tabs(i); // the current tab's name is this folder's
    }
    if let Ok(b) = GetDlgItem(Some(h), ID_FAV) {
        _ = InvalidateRect(Some(b), None, false);
    }
    name_fav_button(h, false);
    // ← / → before nav_counted takes it: Explorer puts back their selection itself
    let go = app(|a| a.panes.get(i).and_then(|p| p.as_ref()).and_then(|p| p.moving)).unwrap_or(Go::New);
    nav_counted(i, pidl);
    if let Ok(fv) = eb.GetCurrentView::<IFolderView2>() {
        if view.0 != 0 {
            _ = fv.SetViewModeAndIconSize(FOLDERVIEWMODE(view.0), view.1);
        }
        let lv = view_list(&fv);
        free_min_widths(lv);
        keep_view_list(lv, &fv); // the names' kind colours (dark_view_proc)
        if let Some(cols) = cols {
            apply_cols(&fv, &cols, lv);
            app(|a| {
                if let Some(p) = a.panes[i].as_mut() {
                    p.settle = Some((cols, 4));
                }
            });
            SetTimer(Some(h), TIMER_SETTLE, 50, None);
        }
        // No full-row select: a drag that starts in the size/date cells draws a selection box
        // (and selects the names it covers) instead of grabbing that row's file.
        _ = fv.SetCurrentFolderFlags(FWF_FULLROWSELECT.0 as u32, 0);
        apply_item_checks(&fv);
    }
    hook_view(h); // the selection colour on the list, in either theme
    if DARK_ON.load(Ordering::Relaxed) {
        dark_list(h);
    }
    arm_spot(i, h, &parse, spot_wanted(moved || kept, go, up, picking(i), false, false));
    if app(|a| a.s.active == i) {
        request_tree_sync(); // the list first; the tree follows the last of quick moves only
    }
    // set_layout's focus for a pane made in place of the active one: once, and only if focus went nowhere else since
    if app(|a| a.focus_req == h && a.s.active == i && std::mem::take(&mut a.focus_req) == h) {
        let f = GetFocus();
        if f.0.is_null() || f == app(|a| a.main) {
            focus_view(i);
        }
    }
    // a tab key that browsed (keyboard.rs tab_said): read out now that the new view has the focus, so the
    // focus change doesn't cut it off. Only while that pane is still the active one; otherwise just drop it.
    let (tab_key, said) = app(|a| {
        let t = a.say_nav == Some(i);
        if t {
            a.say_nav = None;
        }
        (t, t && a.s.active == i)
    });
    if said {
        say_pane(i);
    }
    // any other move of the active pane's (Enter, Backspace, Alt+↑, the address bar, favourites, Ctrl+G …): its folder
    // name and item count, once the count holds still (status.rs say_dir_tick checks the focus is in the pane then)
    if moved && !tab_key {
        app(|a| {
            if a.s.active == i {
                let now = Instant::now();
                a.say_dir = Some(SayDir { pane: i, path: parse.clone(), n: None, steady: now, start: now, hold: Duration::ZERO, name: true, said: a.said });
            }
        });
    }
}

// ---------- back in a folder: its last item ----------
// Like Total Commander's and Double Commander's folder history putting the cursor back, Directory Opus keeping a
// folder's focus, and a browser's scroll position on a page opened again: leaving a folder keeps the item selected
// and focused there; coming back by any way but ← / → (Explorer's own) and ↑ (Explorer selects the folder left)
// selects it again, once the list has it. Runtime only, nothing saved; View menu switch.

pub(crate) const SPOT_MAX: usize = 500; // folders kept
const SPOT_WAIT: Duration = Duration::from_secs(2);

fn spot_key(dir: &str) -> String {
    dir.trim_end_matches('\\').to_lowercase()
}

// The item kept for `dir` replaced by `name` (None: forgotten), newest first, one per folder, SPOT_MAX at most.
pub(crate) fn remember_spot(mem: &mut Vec<(String, String)>, dir: &str, name: Option<&str>) {
    let key = spot_key(dir);
    mem.retain(|(d, _)| *d != key);
    if let Some(n) = name.filter(|n| !n.is_empty()) {
        mem.insert(0, (key, n.to_string()));
        mem.truncate(SPOT_MAX);
    }
}

pub(crate) fn spot_of<'a>(mem: &'a [(String, String)], dir: &str) -> Option<&'a str> {
    let key = spot_key(dir);
    mem.iter().find(|(d, _)| *d == key).map(|(_, n)| n.as_str())
}

// `to` is the folder right above `from`: a move up, whose selection (the folder left) Explorer makes itself. An
// ancestor further up (the address bar, a favourite, the tree) is an ordinary return and gets its last item back.
pub(crate) fn spot_up(from: &str, to: &str) -> bool {
    let (from, to) = (spot_key(from), spot_key(to));
    !to.is_empty()
        && from.len() > to.len() + 1
        && from.starts_with(&to)
        && from.as_bytes()[to.len()] == b'\\'
        && !from[to.len() + 1..].contains('\\')
}

// Whether to select a folder's last item (now, or still): a move to another folder that is not ← / → or ↑, no
// pick_later waiting to select a file in that pane, nothing selected yet, and the pane not moved again since.
pub(crate) fn spot_wanted(moved: bool, go: Go, up: bool, picking: bool, has_sel: bool, moved_on: bool) -> bool {
    moved && go == Go::New && !up && !picking && !has_sel && !moved_on
}

// OnNavigationPending: the folder being left keeps its focused item if that one is selected, else forgets it (a list
// Explorer gave a first-item focus alone would otherwise select that item on every return, and "nothing selected,
// so the folder" commands would take it). Not for shell places, nor a pane whose a.s.paths isn't what it shows yet.
pub(crate) unsafe fn note_spot(i: usize) {
    let Some(dir) = app(|a| {
        let p = a.panes.get(i)?.as_ref()?;
        (!p.stale && !p.wait_first).then(|| a.s.paths[i].clone()).filter(|d| is_fs(d))
    }) else {
        return;
    };
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    let k = fv.GetFocusedItem().unwrap_or(-1);
    let name = (k >= 0 && is_selected(&fv, k) == Some(true))
        .then(|| fv.GetItem::<IShellItem>(k).ok()?.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok().map(|p| pwstr(p)))
        .flatten();
    app(|a| remember_spot(&mut a.spots, &dir, name.as_deref()));
}

// on_nav: pane i (window h) waits to select the item kept for `dir` (spot_tick), if wanted and switched on.
unsafe fn arm_spot(i: usize, h: HWND, dir: &str, wanted: bool) {
    let name = app(|a| (a.s.spot && wanted).then(|| spot_of(&a.spots, dir).map(str::to_string)).flatten());
    let spot = name.map(|name| SpotWait { name, gen: pane_gen(i), until: Instant::now() + SPOT_WAIT });
    let armed = spot.is_some();
    app(|a| a.panes.get_mut(i).and_then(|p| p.as_mut()).map(|p| p.spot = spot));
    if armed {
        SetTimer(Some(h), TIMER_SPOT, 50, None);
    }
}

// TIMER_SPOT: selects the kept item once the list has it, without taking the focus. Stops on success, after
// SPOT_WAIT (hidden by the filter or hidden files, or gone), once anything is selected (by Explorer or the user), a
// pick_later is waiting in the pane, the pane moved again, or a key or click reached it (spot_input).
pub(crate) unsafe fn spot_tick(h: HWND) {
    let want = pane_of(h).and_then(|i| Some((i, app(|a| a.panes[i].as_ref()?.spot.clone().filter(|_| a.s.spot))?)));
    let done = match want {
        None => true,
        Some((i, s)) => {
            let sel = view_of::<IFolderView2>(i).and_then(|fv| fv.ItemCount(SVGIO_SELECTION).ok()).unwrap_or(0) > 0;
            // a name the folder doesn't parse (deleted, renamed) ends the wait at once, as a success does
            Instant::now() > s.until || !spot_wanted(true, Go::New, false, picking(i), sel, pane_gen(i) != s.gen) || select_quiet(i, &s.name) != Some(false)
        }
    };
    if done {
        if let Some(i) = pane_of(h) {
            app(|a| a.panes[i].as_mut().map(|p| p.spot = None));
        }
        _ = KillTimer(Some(h), TIMER_SPOT);
    }
}

// The message loop: a key, click or wheel in a pane ends its wait (no selection jumping in under a double-click's
// second press, no scrolling back to the item mid-scroll). Its timer then finds nothing to wait for and stops.
pub(crate) unsafe fn spot_input(m: &MSG) {
    let input = matches!(
        m.message,
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_NCLBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL
    );
    if !input || !app(|a| a.panes.iter().flatten().any(|p| p.spot.is_some())) {
        return;
    }
    if let Some(i) = pane_of(m.hwnd) {
        app(|a| a.panes[i].as_mut().map(|p| p.spot = None));
    }
}

// ---------- ↓ in the name filter: to the first item it matches ----------
// Everything's and VS Code's find box: ↓ goes on into the results. Folders stay in a filtered list whatever their
// name, so the first match can be far down it: the first item whose own name the filter takes is selected. The list
// is read again without a word on when that is done, so a short wait looks again until the pick holds.

const FIRST_WAIT: Duration = Duration::from_secs(2);
const FIRST_REREAD: Duration = Duration::from_millis(300); // a re-read is given this long, or as long as opening took

pub(crate) fn reread_time(list_ms: Option<u32>) -> Duration {
    FIRST_REREAD.max(Duration::from_millis(list_ms.unwrap_or(0) as u64))
}

// PathMatchSpec on `name` as it is; only when that fails, once more with letters a Mac stored apart joined in the name
// and the pattern (`joined`: composed(spec), None when it has none). Reads no app state: IncludeObject's thread calls it.
pub(crate) fn name_fits(name: &str, spec: &HSTRING, joined: Option<&HSTRING>) -> bool {
    let fits = |name: &str, spec: &HSTRING| unsafe { PathMatchSpecW(&HSTRING::from(name), spec).as_bool() };
    fits(name, spec) || {
        let whole = composed(name);
        (whole.is_some() || joined.is_some()) && fits(whole.as_deref().unwrap_or(name), joined.unwrap_or(spec))
    }
}

// Whether `spec` (filter_spec's, not empty) takes an item by its own name (child_name): one of its pieces does, or it
// has only '!' ones, and none of those does. `initials`: Korean initials count too (the filter; not Num+).
pub(crate) fn spec_takes(spec: &str, name: &str, initials: bool) -> bool {
    let fits = |spec: &str| name_fits(name, &HSTRING::from(spec), composed(spec).map(HSTRING::from).as_ref()) || (initials && spec_initials(spec, name));
    if !spec.contains('!') {
        return fits(spec);
    }
    let [any, not] = split_spec(spec);
    (any.is_empty() || fits(&any.join(";"))) && (not.is_empty() || !fits(&not.join(";")))
}

// The first of `items` (index, own name; None: not read), in the list's order, that `spec` takes; SEND_MAX looked at.
pub(crate) fn first_match(items: impl Iterator<Item = (i32, Option<String>)>, spec: &str) -> Option<(i32, String)> {
    items.take(SEND_MAX as usize).find_map(|(k, name)| Some((k, name.filter(|n| spec_takes(spec, n, true))?)))
}

// ↓ in pane i's filter `e`: what is typed applies now, the list takes the focus and its first match is selected.
pub(crate) unsafe fn filter_down(i: usize, e: HWND) {
    ime_finish(e); // a Korean syllable being composed goes into the text read next
    remember_filter(i);
    apply_filter(i);
    focus_view(i);
    let Some((h, dir)) = app(|a| Some((a.panes[i].as_ref()?.hwnd, a.s.paths[i].clone()))) else { return };
    if filter_of(i).is_empty() {
        return;
    }
    app(|a| a.first = Some(FirstWait { h, dir, until: Instant::now() + FIRST_WAIT, key: None, hit: None }));
    SetTimer(Some(h), TIMER_FIRST, 50, None);
    first_tick(h); // a list filtered already: selected before the next key (Enter, Space) comes
}

// TIMER_FIRST on pane window h: looks until first_look is done. Another folder (not pane_gen: the re-read itself may
// raise a navigation's events), another pane active or the user's next input (first_input) ends it too.
pub(crate) unsafe fn first_tick(h: HWND) {
    let want = pane_of(h).and_then(|i| Some((i, app(|a| a.first.clone().filter(|w| w.h == h && a.s.active == i && same_dir(&w.dir, &a.s.paths[i])))?)));
    let done = match want {
        None => true,
        Some((i, mut w)) => {
            let done = first_look(i, &mut w);
            // the shell calls may have let input in: a wait ended meanwhile stays ended
            app(|a| a.first.as_mut().filter(|x| x.h == h && x.until == w.until).map(|x| *x = w));
            done
        }
    };
    if done {
        app(|a| a.first = a.first.take().filter(|w| w.h != h));
        _ = KillTimer(Some(h), TIMER_FIRST);
    }
}

// One look for the wait `w` in pane i. true: over (the pick held through the re-read, or time is up).
unsafe fn first_look(i: usize, w: &mut FirstWait) -> bool {
    let last = Instant::now() >= w.until;
    let spec = filter_of(i);
    if spec.is_empty() {
        return true;
    }
    let Some(fv) = view_of::<IFolderView2>(i) else { return last };
    let Ok(sf) = fv.GetFolder::<IShellFolder>() else { return last };
    let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
    let reread = app(|a| {
        a.panes[i].as_ref().is_some_and(|p| {
            p.loading.is_none() && p.pace.at.is_none_or(|t| t.elapsed() >= reread_time(p.pace.list_ms))
        })
    });
    let name_at = |k: i32| {
        let pidl = fv.Item(k).ok()?;
        let name = child_name(&sf, pidl).ok();
        CoTaskMemFree(Some(pidl as _));
        name
    };
    let holds = |(k, name): &(i32, String)| {
        fv.GetFocusedItem().is_ok_and(|f| f == *k)
            && fv.ItemCount(SVGIO_SELECTION).is_ok_and(|s| s == 1)
            && is_selected(&fv, *k) == Some(true)
            && name_at(*k).as_ref() == Some(name)
    };
    let held = w.hit.as_ref().is_some_and(holds);
    // the names are read again only when the list may be another one: a slow share isn't asked every 50 ms
    if !last && w.key == Some((n, reread)) && (held || w.hit.is_none()) {
        return held && reread;
    }
    let after = |k: i32| {
        let mut next = -1;
        let hr = (Interface::vtable(&fv).GetVisibleItem)(Interface::as_raw(&fv), k, false.into(), &mut next);
        (hr == S_OK && (0..n).contains(&next)).then_some(next)
    };
    // the list's own order (groups, sort), never more than n steps
    let order = std::iter::successors(after(-1).or((n > 0).then_some(0)), |&k| after(k)).take(n as usize);
    (w.key, w.hit) = (Some((n, reread)), first_match(order.map(|k| (k, name_at(k))), &spec));
    // input let in by the calls above ended the wait: the selection is the user's now
    if app(|a| a.first.as_ref().is_none_or(|x| x.until != w.until)) {
        return false;
    }
    match &w.hit {
        Some(hit) if !holds(hit) => _ = fv.SelectItem(hit.0, (SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0 | SVSI_ENSUREVISIBLE.0 | SVSI_FOCUSED.0) as u32),
        None if last && n as u32 > SEND_MAX => set_note(tr("No match in the first 10,000 items", "앞 1만 개 안에 맞는 항목 없음").into()),
        None if last => set_note(tr("No item matches the filter", "필터에 맞는 항목 없음").into()),
        _ => {}
    }
    last
}

// Input that ends the wait: what ends a pick_later (a fresh key, not the held ↓'s repeats; a click), the wheel, or a
// press on a scroll bar.
pub(crate) fn first_cancels(msg: u32, vk: u16, lparam: isize) -> bool {
    matches!(msg, WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_NCLBUTTONDOWN) || pick_cancels(msg, vk, lparam, u128::MAX, 0)
}

// The message loop, before the key is handled: a ↓ in the filter ends the wait before it, then starts its own.
pub(crate) unsafe fn first_input(m: &MSG) {
    if first_cancels(m.message, m.wParam.0 as u16, m.lParam.0) {
        app(|a| a.first = None);
    }
}

// ---------- navigate together ----------
// Like Directory Opus' Navigation Lock, XYplorer's Sync Browse and Total Commander's synchronized directory changes:
// two panes over folders built alike (a work folder and its backup, v1 and v2, local and NAS) move together. A move
// of the user's in one is read as "up k folders, then down these names" from where the pair was last in step, and
// made the same way in the other, from its own starting folder: so a folder the partner lacks leaves it where it is,
// and coming back puts the two in step again. Ctrl+Shift+Y or the ⇄ menu links and unlinks; runtime only.

pub(crate) const WM_LOCK_GO: u32 = WM_APP + 70; // wParam = the pane whose move its partner follows
pub(crate) const ID_LOCK_TO: usize = 701; // ⇄ menu: + pane index (701–716)
pub(crate) const M_LOCK: (&str, &str) = ("Navi&gate together with  (Ctrl+Shift+Y)", "함께 이동할 패널(&G)  (Ctrl+Shift+Y)");

thread_local! {
    // Ctrl+Shift+Y with several panes to pick from: the pane it was pressed in; their list opens once Ctrl, Shift
    // and Y are all up (a Ctrl still held would make the pane digit Ctrl+1 … 9, a jump to that pane)
    pub(crate) static LOCK_KEY: Cell<Option<usize>> = const { Cell::new(None) };
}

// A folder on disk as its root ("C:" upper-cased, or \\server\share) and the folder names under it. None for shell
// places (This PC, libraries, a phone), \\?\ paths and a bare \\server.
pub(crate) fn disk_parts(p: &str) -> Option<(String, Vec<&str>)> {
    let p = p.trim_end_matches('\\');
    if let Some(unc) = p.strip_prefix(r"\\") {
        let mut it = unc.split('\\');
        let (server, share) = (it.next()?, it.next()?);
        let rest: Vec<&str> = it.collect();
        if server.is_empty() || share.is_empty() || matches!(server, "?" | ".") || rest.iter().any(|n| n.is_empty()) {
            return None;
        }
        return Some((format!(r"\\{server}\{share}"), rest));
    }
    let (c, rest) = drive_letter(p)?;
    if !(rest.is_empty() || rest.starts_with('\\')) {
        return None;
    }
    Some((format!("{}:", c as char), rest.split('\\').filter(|n| !n.is_empty()).collect()))
}

pub(crate) fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

// Where the partner goes when the other pane moved from `from` to `to` and the partner showed `there` at `from`:
// `there` taken up as many folders as the move went up past the common part of `from` and `to`, then down the same
// names. None when the move left its drive or share, any of the three is no folder on disk, or `there` has fewer
// folders to go up.
pub(crate) fn lock_target(from: &str, to: &str, there: &str) -> Option<String> {
    let ((rf, f), (rt, t), (mut out, b)) = (disk_parts(from)?, disk_parts(to)?, disk_parts(there)?);
    if !same_name(&rf, &rt) {
        return None;
    }
    let common = f.iter().zip(&t).take_while(|(x, y)| same_name(x, y)).count();
    let keep = b.len().checked_sub(f.len() - common)?;
    let names: Vec<&str> = b[..keep].iter().chain(&t[common..]).copied().collect();
    if out.starts_with(r"\\") {
        for n in names {
            out.push('\\');
            out.push_str(n);
        }
    } else {
        out.push('\\'); // a drive's root keeps its '\'
        out.push_str(&names.join("\\"));
    }
    Some(out)
}

// Whether the partner already shows that folder (a trailing '\', any case).
pub(crate) fn lock_same(a: &str, b: &str) -> bool {
    same_name(a.trim_end_matches('\\'), b.trim_end_matches('\\'))
}

// "Navigate together: panes 1, 3 linked …"; numbers from 1, the lower first.
pub(crate) fn lock_note(ko: bool, on: bool, a: usize, b: usize) -> String {
    let (a, b) = (a.min(b) + 1, a.max(b) + 1);
    let t = match (on, ko) {
        (true, false) => "Navigate together: panes {a}, {b} linked · Ctrl+Shift+Y unlinks",
        (true, true) => "함께 이동: 패널 {a}, {b} 묶음 · Ctrl+Shift+Y로 풀기",
        (false, false) => "Navigate together off: panes {a}, {b}",
        (false, true) => "함께 이동 풀림: 패널 {a}, {b}",
    };
    t.replace("{a}", &a.to_string()).replace("{b}", &b.to_string())
}

// The partner couldn't follow: it has no such folder. `k` from 0.
pub(crate) fn lock_missing_text(ko: bool, k: usize, target: &str) -> String {
    let leaf = target.trim_end_matches('\\').rsplit('\\').next().unwrap_or(target);
    let t = if ko { "함께 이동: 패널 {k}에는 '{name}' 폴더가 없음" } else { "Navigate together: pane {k} has no folder '{name}'" };
    t.replace("{k}", &(k + 1).to_string()).replace("{name}", leaf)
}

// The other pane of the pair, when pane i is in it.
pub(crate) fn lock_partner(a: &App, i: usize) -> Option<usize> {
    match a.lock.as_ref()?.panes {
        [x, y] if x == i => Some(y),
        [x, y] if y == i => Some(x),
        _ => None,
    }
}

// The move about to start in pane i (a tab change, open in from its partner) is not passed on: once it opens, the
// two folders are the new starting point. Marked as lock_browse marks a follow; another move drops it.
pub(crate) fn hold_lock(a: &mut App, i: usize, to: &str) {
    if lock_partner(a, i).is_some() {
        if let Some(p) = a.panes[i].as_mut() {
            p.lock_hold = Some((String::new(), to.to_string()));
        }
    }
}

// A new pair (or none): both old and new panes repaint, for the link mark under their number. Returns the old pair.
unsafe fn lock_set(new: Option<Lock>) -> Option<Lock> {
    let old = app(|a| std::mem::replace(&mut a.lock, new.clone()));
    let panes: Vec<usize> = old.iter().chain(new.iter()).flat_map(|l| l.panes).collect();
    for k in panes {
        if let Some(h) = app(|a| a.panes.get(k)?.as_ref().map(|p| p.hwnd)) {
            _ = InvalidateRect(Some(h), None, false);
        }
    }
    old
}

pub(crate) unsafe fn lock_off() {
    if let Some(l) = lock_set(None) {
        set_note(lock_note(KO.load(Ordering::Relaxed), false, l.panes[0], l.panes[1]));
    }
}

// Links panes src and k (both showing folders on disk), from the folders they show now; already linked, unlinks them.
pub(crate) unsafe fn lock_pair(src: usize, k: usize) {
    if app(|a| lock_partner(a, src) == Some(k)) {
        lock_off();
        return;
    }
    // navigating together wins over a quick view on either pane
    if app(|a| in_glance(a, src) || in_glance(a, k)) {
        glance_off(true);
    }
    let at = app(|a| {
        let live = |x: usize| x < a.s.panes() && a.panes[x].is_some();
        (src != k && live(src) && live(k)).then(|| [a.s.paths[src].clone(), a.s.paths[k].clone()])
    });
    match at {
        Some(at) if at.iter().all(|p| disk_parts(p).is_some()) => {
            lock_set(Some(Lock { panes: [src, k], at }));
            set_note(lock_note(KO.load(Ordering::Relaxed), true, src, k));
        }
        _ => warn(tr("Navigate together: both panes must show a folder on disk", "함께 이동: 두 패널 모두 디스크의 폴더여야 함").into()),
    }
}

// Ctrl+Shift+Y in pane src: a pair already linked comes apart; else, with one other pane on a folder on disk, the two
// link at once; with more, their list opens when the keys are let go (LOCK_KEY); with none, why not.
pub(crate) unsafe fn lock_key(src: usize) {
    if app(|a| a.lock.is_some()) {
        lock_off();
        return;
    }
    let (here, ok) = app(|a| {
        let ok: Vec<usize> = (0..a.s.panes()).filter(|&k| k != src && a.panes[k].is_some() && disk_parts(&a.s.paths[k]).is_some()).collect();
        (a.s.paths[src].clone(), ok)
    });
    match ok.as_slice() {
        _ if disk_parts(&here).is_none() => warn(tr("Navigate together: this pane doesn't show a folder on disk", "함께 이동: 이 패널은 디스크의 폴더가 아님").into()),
        [] => warn(tr("Navigate together: no other pane shows a folder on disk", "함께 이동: 디스크의 폴더를 보여 주는 다른 패널이 없음").into()),
        [k] => lock_pair(src, *k),
        _ => LOCK_KEY.set(Some(src)),
    }
}

// The pane rows of the ⇄ menu's "Navigate together with" and of Ctrl+Shift+Y's list: the partner checked (picked
// again, it unlinks), a pane not on a folder on disk (or this one not) grey.
unsafe fn lock_rows(menu: HMENU, src: usize, rows: &[(usize, String, String, u8)]) {
    let (partner, here) = app(|a| (lock_partner(a, src), disk_parts(&a.s.paths[src]).is_some()));
    for (k, disp, path, t) in rows {
        let flags = if partner == Some(*k) {
            MF_STRING | MF_CHECKED
        } else if here && disk_parts(path).is_some() {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };
        let label = pane_label(tr("Pane", "패널"), *k, if *t == 0 { "" } else { tint_name(*t) }, disp);
        _ = AppendMenuW(menu, flags, ID_LOCK_TO + k, &HSTRING::from(label));
    }
}

// Ctrl+Shift+Y's pane list, under the pane's ⇄ button as Shift+F2's opens.
pub(crate) unsafe fn lock_menu(h: HWND, src: usize) {
    let rows = app(|a| (0..a.s.panes()).filter(|&k| k != src).filter_map(|k| Some((k, a.panes[k].as_ref()?.disp.clone(), a.s.paths[k].clone(), a.s.tints[k]))).collect::<Vec<_>>());
    let Ok(menu) = CreatePopupMenu() else { return };
    _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(tr("Navigate together with (folders on disk):", "함께 이동할 패널 (디스크의 폴더):")));
    _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    lock_rows(menu, src, &rows);
    let mut chips = MenuSwatches::new(app(|a| a.dpi)); // dropped after DestroyMenu
    for (k, _, _, t) in &rows {
        if let Some(c) = tint_color(*t) {
            chips.put(menu, ID_LOCK_TO + k, Some(c));
        }
    }
    let mut rc = RECT::default();
    if let Some(b) = pane_ctl(src, ID_OPEN_IN) {
        _ = GetWindowRect(b, &mut rc);
    }
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, rc.left, rc.bottom, None, h, None).0 as usize;
    // picked with Enter: its auto-repeats would open a file in the list
    if GetKeyState(VK_RETURN.0 as i32) < 0 {
        app(|a| a.held = Some(VK_RETURN.0));
    }
    _ = DestroyMenu(menu);
    match open_in_pick(pick) {
        OpenPick::Nothing => {}
        OpenPick::Lock(k) => lock_pair(src, k),
        _ => _ = MessageBeep(MB_ICONWARNING),
    }
}

// Opens `to` in partner pane j, marked so its arrival isn't passed back (on_nav) and is paired with `from`, the
// moved pane's folder it was worked out from; the partner keeps its focus off.
unsafe fn lock_browse(j: usize, to: &str, from: &str) -> Result<()> {
    let eb = eb_of(j).ok_or_else(|| Error::from(E_FAIL))?;
    let mut pidl = std::ptr::null_mut();
    SHParseDisplayName(&HSTRING::from(to), None, &mut pidl, 0, None)?;
    let target = name(pidl, SIGDN_DESKTOPABSOLUTEPARSING);
    let mark = |set: bool| {
        app(|a| {
            if let Some(p) = a.panes[j].as_mut() {
                if set {
                    p.lock_hold = Some((from.to_string(), target.clone()));
                } else if p.lock_hold.as_ref().is_some_and(|(_, t)| *t == target) {
                    p.lock_hold = None;
                }
            }
        })
    };
    mark(true);
    let r = eb.BrowseToIDList(pidl, SBSP_ABSOLUTE);
    CoTaskMemFree(Some(pidl as _));
    if r.is_err() {
        mark(false);
    }
    r
}

// WM_LOCK_GO: pane i moved on the user's word; its partner follows from the pair's starting folders. A move that
// can't be read that way (another drive, a shell place, above the partner's root) makes the folders the two show
// now the new starting point; a folder the partner lacks leaves it where it is, and the status line says so.
pub(crate) unsafe fn lock_follow(i: usize) {
    let Some((s, j, from, there, to, now)) = app(|a| {
        let l = a.lock.as_ref()?;
        let s = l.panes.iter().position(|&k| k == i)?;
        let j = l.panes[1 - s];
        (i < a.s.panes() && j < a.s.panes() && a.panes[j].is_some()).then(|| (s, j, l.at[s].clone(), l.at[1 - s].clone(), a.s.paths[i].clone(), a.s.paths[j].clone()))
    }) else {
        return;
    };
    match lock_target(&from, &to, &there) {
        None => app(|a| {
            if let Some(l) = a.lock.as_mut().filter(|l| l.panes[s] == i) {
                l.at[s] = to;
                l.at[1 - s] = now;
            }
        }),
        Some(t) if lock_same(&t, &now) => {}
        Some(t) => {
            if let Err(e) = lock_browse(j, &t, &to) {
                if gone(e.code()) {
                    set_note(lock_missing_text(KO.load(Ordering::Relaxed), j, &t));
                }
            }
        }
    }
}

// ---------- quick view ----------
// Total Commander's quick view panel (Ctrl+Q), ranger's / yazi's preview column, Finder's column view: the folder
// focused in one pane (picked with ↑ / ↓, not gone into) shows in another. Its moves are opened as lock_browse opens a
// follow, so on_nav keeps them out of the recent folders; folders on local disks only (a network folder could hang the
// pane at every look). Ctrl+Q again puts the other pane back where it was. Runtime only.

// The pane that shows: the one used before (Ctrl+`), else the next one by number; None with no other pane.
pub(crate) fn glance_target(prev: Option<usize>, active: usize, panes: usize, live: impl Fn(usize) -> bool) -> Option<usize> {
    prev.filter(|&p| p != active && p < panes && live(p)).or_else(|| (1..panes).map(|d| (active + d) % panes).find(|&k| live(k)))
}

// "Quick view: pane 2 shows the folder picked in pane 1 …"; numbers from 1.
pub(crate) fn glance_note(ko: bool, on: bool, a: usize, b: usize) -> String {
    let t = match (on, ko) {
        (true, false) => "Quick view: pane {b} shows the folder picked in pane {a} · Ctrl+Q turns it off",
        (true, true) => "빠른 보기: 패널 {a}에서 짚은 폴더를 패널 {b}가 보여 줌 · Ctrl+Q로 끄기",
        (false, false) => "Quick view off: pane {b}",
        (false, true) => "빠른 보기 꺼짐: 패널 {b}",
    };
    t.replace("{a}", &(a + 1).to_string()).replace("{b}", &(b + 1).to_string())
}

// Whether pane i is either pane of the quick view (the eye mark under its number).
pub(crate) fn in_glance(a: &App, i: usize) -> bool {
    a.glance.as_ref().is_some_and(|g| g.panes.contains(&i))
}

// A new quick view (or none): both old and new panes repaint, for the mark under their number. Returns the old one.
unsafe fn glance_set(new: Option<Glance>) -> Option<Glance> {
    let old = app(|a| std::mem::replace(&mut a.glance, new.clone()));
    for k in old.iter().chain(new.iter()).flat_map(|g| g.panes) {
        if let Some(h) = app(|a| a.panes.get(k)?.as_ref().map(|p| p.hwnd)) {
            _ = InvalidateRect(Some(h), None, false);
        }
    }
    old
}

// Off; `restore`: the showing pane goes back to the folder it had (not after a move of the user's there).
pub(crate) unsafe fn glance_off(restore: bool) {
    let Some(g) = glance_set(None) else { return };
    let j = g.panes[1];
    if app(|a| restore && j < a.s.panes() && a.panes[j].is_some() && !g.back.is_empty() && !lock_same(&g.back, &a.s.paths[j])) {
        _ = lock_browse(j, &g.back, ""); // a folder gone since: the pane stays where it is
    }
    set_note(glance_note(KO.load(Ordering::Relaxed), false, g.panes[0], j));
}

// Ctrl+Q in pane src: on, shown in the pane used before or the next one; on already, off. Not with a pane navigating
// together (both marks would sit under one number, and the follow would fight the quick view).
pub(crate) unsafe fn glance_key(src: usize) {
    if app(|a| a.glance.is_some()) {
        glance_off(true);
        return;
    }
    let (j, locked) = app(|a| {
        let j = glance_target(a.prev_active, src, a.s.panes(), |k| a.panes[k].is_some());
        (j, a.lock.as_ref().is_some_and(|l| l.panes.contains(&src) || j.is_some_and(|j| l.panes.contains(&j))))
    });
    match j {
        None => warn(tr("Quick view: no other pane to show the folder in", "빠른 보기: 폴더를 보여 줄 다른 패널이 없음").into()),
        Some(_) if locked => warn(tr("Quick view: not with panes navigating together · Ctrl+Shift+Y unlinks", "빠른 보기: 함께 이동 중인 패널에서는 안 됨 · Ctrl+Shift+Y로 풀기").into()),
        Some(j) => {
            let back = app(|a| a.s.paths[j].clone());
            glance_set(Some(Glance { panes: [src, j], back, seen: String::new(), tried: String::new() }));
            set_note(glance_note(KO.load(Ordering::Relaxed), true, src, j));
        }
    }
}

// The focused item when it is a folder on a local disk (no file, ZIP, shell place or network folder): its path.
unsafe fn focused_folder(fv: &IFolderView2) -> Option<String> {
    let k = fv.GetFocusedItem().ok().filter(|&k| k >= 0)?;
    let it = fv.GetItem::<IShellItem>(k).ok()?;
    let attr = it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0 | SFGAO_FILESYSTEM.0)).ok()?.0;
    if !real_folder(attr) || attr & SFGAO_FILESYSTEM.0 == 0 {
        return None;
    }
    Some(pwstr(it.GetDisplayName(SIGDN_FILESYSPATH).ok()?)).filter(|p| !remote_path(p))
}

// update_status, every 0.3 s with pane i active: the quick view's folder, once the same one is focused at two looks in
// a row (a held ↓ opens only where it stops), opens in the other pane, its focus left alone. Anything else leaves that
// pane as it is; a folder that won't open (no access) is let go quietly, not tried again until another is picked.
pub(crate) unsafe fn glance_tick(i: usize, fv: &IFolderView2) {
    let Some((j, seen, tried, here)) = app(|a| a.glance.as_ref().filter(|g| g.panes[0] == i).map(|g| (g.panes[1], g.seen.clone(), g.tried.clone(), a.s.paths[i].clone()))) else {
        return;
    };
    // a network folder's items aren't asked at all
    let path = if remote_path(&here) { String::new() } else { focused_folder(fv).unwrap_or_default() };
    let go = !path.is_empty() && path == seen && path != tried;
    app(|a| {
        if let Some(g) = a.glance.as_mut() {
            g.seen = path.clone();
            if go {
                g.tried = path.clone();
            }
        }
    });
    if go && !app(|a| lock_same(&path, &a.s.paths[j])) {
        _ = lock_browse(j, &path, "");
    }
}

// ---------- address bar folder icon ----------
// Looked up off the UI thread (a slow share can take seconds). Tickets never repeat (0 = none asked), so a late
// result can't land on a newer folder, nor on a new pane that got the same HWND value.
pub(crate) static ICON_TICKET: AtomicU32 = AtomicU32::new(1);

pub(crate) fn next_ticket(t: &AtomicU32) -> u32 {
    loop {
        let n = t.fetch_add(1, Ordering::Relaxed);
        if n != 0 {
            return n;
        }
    }
}

// A result is taken only for the pane's current lookup.
pub(crate) fn take_icon(cur: u32, msg: u32, idx: i32) -> Option<i32> {
    (cur != 0 && cur == msg).then_some(idx)
}

// Lookups not started yet: (pane HWND, ticket, PIDL copy, its drive or share), at most one per pane, so at most MAXP.
// The PIDL belongs to the queue from push until a worker takes it; one replaced or removed comes back to be freed.
pub(crate) type IconReq = (isize, u32, usize, Vol);
pub(crate) static ICON_Q: Mutex<Vec<IconReq>> = Mutex::new(Vec::new());
static ICON_EV: OnceLock<Option<isize>> = OnceLock::new(); // the workers' wake event (auto-reset); None = couldn't make it

pub(crate) fn icon_q() -> std::sync::MutexGuard<'static, Vec<IconReq>> {
    ICON_Q.lock().unwrap_or_else(|e| e.into_inner())
}

fn icon_ev() -> Option<isize> {
    *ICON_EV.get_or_init(|| unsafe { CreateEventW(None, false, false, PCWSTR::null()).ok().map(|e| e.0 as isize) })
}

// The waiting lookup to take next: the oldest not on a drive or share a left-behind worker hangs on (those wait for
// it to come back; the rest go on).
pub(crate) fn next_icon(q: &[IconReq], blocked: impl Fn(&Vol) -> bool) -> Option<usize> {
    q.iter().position(|r| !blocked(&r.3))
}

// The volume a fresh worker would be for (ICON_RELAY.ensure): the oldest lookup neither held up by a left-behind
// worker nor on the volume the worker is in a call on now (another folder of a hung share would never get one past
// it, and the live drives after it would wait out the hang).
pub(crate) fn icon_want(q: &[IconReq], blocked: impl Fn(&Vol) -> bool, busy: impl Fn(&Vol) -> bool) -> Option<Vol> {
    q.iter().map(|r| &r.3).find(|v| !blocked(v) && !busy(v)).cloned()
}

// Read with the queue's lock, handed over after it (the relay takes its own lock).
pub(crate) fn icon_waiting() -> Option<Vol> {
    icon_want(&icon_q(), |v| ICON_RELAY.blocked(v), |v| ICON_RELAY.busy_for(v).is_some())
}

pub(crate) fn enqueue(q: &mut Vec<IconReq>, req: IconReq) -> Option<usize> {
    let old = unqueue(q, req.0);
    q.push(req);
    old
}

pub(crate) fn unqueue(q: &mut Vec<IconReq>, h: isize) -> Option<usize> {
    let k = q.iter().position(|r| r.0 == h)?;
    Some(q.remove(k).2)
}

pub(crate) unsafe fn request_icon(h: HWND, ticket: u32, pidl: *const ITEMIDLIST, vol: Vol) {
    let c = ILClone(pidl);
    if c.is_null() {
        return;
    }
    let Some(ev) = icon_ev() else {
        ILFree(Some(c));
        return;
    };
    let old = enqueue(&mut icon_q(), (h.0 as isize, ticket, c as usize, vol));
    if let Some(old) = old {
        ILFree(Some(old as *const ITEMIDLIST));
    }
    // the first worker, or a fresh one past a lookup stuck on a dead share (else relay_tick's next one); a thread
    // that won't start leaves the request queued for the next tick
    ICON_RELAY.ensure(icon_waiting(), icon_worker);
    _ = SetEvent(HANDLE(ev as _));
}

// Never joined (a dead share mustn't hold up closing). One lookup at a time, oldest first, skipping ones a
// left-behind worker holds up (ICON_RELAY); it sleeps when nothing can be taken, and pumps messages so COM calls
// into this apartment keep moving. Left behind, it still posts its one result (the ticket drops it if the pane has
// moved on), wakes the owner (what it held up can go now) and ends.
pub(crate) fn icon_worker(me: usize) {
    let Some(ev) = icon_ev() else { return };
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let mut m = MSG::default();
        loop {
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            let next = {
                let mut q = icon_q();
                next_icon(&q, |v| ICON_RELAY.blocked(v)).map(|k| q.remove(k))
            };
            let Some((h, ticket, pidl, vol)) = next else {
                MsgWaitForMultipleObjectsEx(Some(&[HANDLE(ev as _)]), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                continue;
            };
            ICON_RELAY.busy(me, vol.clone());
            let pidl = pidl as *const ITEMIDLIST;
            let mut sfi = SHFILEINFOW::default();
            let flags = SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_SMALLICON; // an index only: no HICON to free
            let found = com && SHGetFileInfoW(PCWSTR(pidl as _), FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut sfi), size_of::<SHFILEINFOW>() as u32, flags) != 0;
            ILFree(Some(pidl));
            let idx = if found { sfi.iIcon.max(-1) } else { -1 };
            _ = PostMessageW(Some(HWND(h as _)), WM_PANE_ICON, WPARAM(ticket as usize), LPARAM(idx as isize)); // fails if the pane is gone
            if !ICON_RELAY.done(me, &vol) {
                _ = SetEvent(HANDLE(ev as _));
                break;
            }
        }
        if com {
            CoUninitialize();
        }
    }
}

// A move to another folder starts in pane i: what Ctrl+Shift+X hid there goes now, before the new folder is read
// (the same names in it would be left out). F5 and the filter read the same folder: it stays.
unsafe fn unhide_moving(i: usize, to: *const ITEMIDLIST) {
    if hide_of(i).is_none() || same_dir(&name(to, SIGDN_DESKTOPABSOLUTEPARSING), &app(|a| a.s.paths[i].clone())) {
        return;
    }
    set_hide(i, None);
    let h = app(|a| {
        let p = a.panes.get_mut(i)?.as_mut()?;
        p.unhid = true;
        Some(p.hwnd)
    });
    if h.is_some() {
        _ = InvalidateRect(h, None, false); // the filter badge goes
    }
}

// The move failed or was refused: pane i is still in the old folder, whose hidden names unhide_moving let go, so
// its list shows them again.
unsafe fn unhid_stays(i: usize) {
    if app(|a| a.panes.get_mut(i).and_then(|p| p.as_mut()).is_some_and(|p| std::mem::take(&mut p.unhid))) {
        sieve_again(i);
    }
}

// An item's own name in its folder, extension and all: what the filter matches and Ctrl+Shift+X hides by. Lossy, not
// pwstr's "": a name that is no valid UTF-16 still matches by the rest of it.
pub(crate) unsafe fn child_name(sf: &IShellFolder, pidl: *const ITEMIDLIST) -> Result<String> {
    let mut sr = STRRET::default();
    let mut name = PWSTR::null();
    sf.GetDisplayNameOf(pidl, SHGDNF(SHGDN_INFOLDER.0 | SHGDN_FORPARSING.0), &mut sr)?;
    StrRetToStrW(&mut sr, Some(pidl), &mut name)?;
    let s = String::from_utf16_lossy(name.as_wide());
    CoTaskMemFree(Some(name.0 as _));
    Ok(s)
}

#[implement(IExplorerBrowserEvents)]
pub(crate) struct Events(pub(crate) Arc<AtomicUsize>); // the pane's slot, read at each event (panes can swap places)

impl IExplorerBrowserEvents_Impl for Events_Impl {
    fn OnNavigationPending(&self, pidl: *const ITEMIDLIST) -> Result<()> {
        NAV_GEN.fetch_add(1, Ordering::SeqCst);
        let i = self.0.load(Ordering::SeqCst);
        bump_pane(i); // this pane's double-click pair only
        // this move's kind for the faint ← / → (nav_counted): browse()'s back or forward, else a new folder
        app(|a| a.panes.get_mut(i).and_then(|p| p.as_mut()).map(|p| p.moving = Some(p.going.take().unwrap_or(Go::New))));
        unsafe {
            labels_off(); // Ctrl+;'s letters are on the files of the folder left
            rec_event(i, Nav::Pending, pidl);
            unhide_moving(i, pidl);
            note_spot(i); // not in save_view, which skips a pane whose columns are still settling
            save_view(i);
            load_start(i)
        };
        Ok(())
    }
    fn OnViewCreated(&self, sv: Ref<IShellView>) -> Result<()> {
        // each browse makes a new list: a filtered one says the filter, not "This folder is empty", when nothing shows
        let i = self.0.load(Ordering::SeqCst);
        if narrowed(i) {
            if let Some(fv) = sv.ok().ok().and_then(|v| v.cast::<IFolderView2>().ok()) {
                unsafe { set_empty_text(&fv, i) };
            }
        }
        Ok(())
    }
    fn OnNavigationComplete(&self, pidl: *const ITEMIDLIST) -> Result<()> {
        NAV_GEN.fetch_add(1, Ordering::SeqCst);
        let i = self.0.load(Ordering::SeqCst);
        bump_pane(i);
        load_timed(i);
        app(|a| a.panes.get_mut(i).and_then(|p| p.as_mut()).map(|p| p.unhid = false));
        unsafe {
            load_end(i, None); // here, not in on_nav, which returns early without its pane
            on_nav(i, pidl)
        };
        Ok(())
    }
    fn OnNavigationFailed(&self, pidl: *const ITEMIDLIST) -> Result<()> {
        NAV_GEN.fetch_add(1, Ordering::SeqCst);
        let i = self.0.load(Ordering::SeqCst);
        bump_pane(i);
        unsafe {
            load_end(i, None);
            rec_event(i, Nav::Failed, pidl)
        };
        app(|a| a.say_nav = a.say_nav.filter(|&p| p != i)); // the tab key's words go with its browse
        app(|a| a.panes.get_mut(i).and_then(|p| p.as_mut()).map(|p| p.moving = None)); // no step taken
        unsafe { post_redo(i) }; // a kept pane whose new folder didn't open is made again (not from in here)
        unsafe { unhid_stays(i) };
        Ok(())
    }
}

// The selection when it is exactly one folder on disk (no ZIP, no shell place such as a library or This PC).
unsafe fn lone_folder(sv: &IShellView) -> Option<IShellItem> {
    let arr = sv.cast::<IFolderView2>().ok()?.GetSelection(false).ok()?;
    if arr.GetCount().ok()? != 1 {
        return None;
    }
    let it = arr.GetItemAt(0).ok()?;
    let attr = it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0 | SFGAO_FILESYSTEM.0)).ok()?.0;
    (real_folder(attr) && attr & SFGAO_FILESYSTEM.0 != 0).then_some(it)
}

// The selection when it is exactly one file on disk: its path.
unsafe fn lone_file(sv: &IShellView) -> Option<String> {
    let arr = sv.cast::<IFolderView2>().ok()?.GetSelection(false).ok()?;
    if arr.GetCount().ok()? != 1 {
        return None;
    }
    let it = arr.GetItemAt(0).ok()?;
    let attr = it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0 | SFGAO_FILESYSTEM.0)).ok()?.0;
    if attr & SFGAO_FILESYSTEM.0 == 0 || attr & SFGAO_FOLDER.0 != 0 {
        return None;
    }
    Some(pwstr(it.GetDisplayName(SIGDN_FILESYSPATH).ok()?))
}

// The selection when it is exactly one disk image that Windows would mount and show in an Explorer window: its path.
unsafe fn lone_image(sv: &IShellView) -> Option<String> {
    lone_file(sv).filter(|p| mounts_here(p))
}

// The selection when it is exactly one file on disk named *.grids / *.qdr holding a Grids layout, and Windows was
// not told to open .grids with another app: its path. A folder of that name, or anything else: None (the view opens it).
unsafe fn lone_session(sv: &IShellView) -> Option<String> {
    let path = lone_file(sv)?;
    let p = Path::new(&path);
    // a big file is no session: not read on this thread
    if !is_session_file(p) || std::fs::metadata(p).ok()?.len() > 1 << 20 || !panes_open_sessions() {
        return None;
    }
    looks_like_session(&std::fs::read_to_string(p).ok()?).then_some(path)
}

// Site of each Explorer control. It asks the site for ICommDlgBrowser, whose IncludeObject is the name filter.
#[implement(IServiceProvider, ICommDlgBrowser)]
pub(crate) struct Host(pub(crate) Arc<AtomicUsize>); // the pane's slot, as in Events

impl IServiceProvider_Impl for Host_Impl {
    fn QueryService(&self, service: *const GUID, riid: *const GUID, ppv: *mut *mut core::ffi::c_void) -> Result<()> {
        unsafe {
            *ppv = std::ptr::null_mut();
            // SID_SExplorerBrowserFrame is defined as IID_ICommDlgBrowser.
            if *service == ICommDlgBrowser::IID {
                return self.to_interface::<ICommDlgBrowser>().query(riid, ppv).ok();
            }
        }
        Err(E_NOINTERFACE.into())
    }
}

impl ICommDlgBrowser_Impl for Host_Impl {
    fn OnDefaultCommand(&self, sv: Ref<IShellView>) -> Result<()> {
        // Folders set to open in Grids: the default verb would start grids.exe to hand the folder back to this
        // window, so one selected folder opens right here, as before. Anything else: the view's default action.
        // Ctrl/Shift held: the view's own variant (new window etc.) as before, not this pane.
        unsafe {
            let modded = GetKeyState(VK_CONTROL.0 as i32) < 0 || GetKeyState(VK_SHIFT.0 as i32) < 0;
            // a session file Grids saved loads here, never inside this callback: the load destroys this view
            if let Some(path) = (!modded).then(|| sv.ok().ok().and_then(|v| lone_session(v))).flatten() {
                let name = Path::new(&path).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let note = tr("Session loaded: {name}", "세션 불러옴: {name}").replace("{name}", &name);
                let main = app(|a| {
                    a.open_queue.push((vec![path], true));
                    a.note = Some((note, Instant::now() + Duration::from_secs(4))); // a failed read says so instead
                    a.main
                });
                _ = PostMessageW(Some(main), WM_OPEN_ARGS, WPARAM(0), LPARAM(0));
                return Ok(());
            }
            // a disk image: its contents in this pane; asked about and mounted outside this callback
            if let Some(path) = (!modded).then(|| sv.ok().ok().and_then(|v| lone_image(v))).flatten() {
                if pick_image(self.0.load(Ordering::SeqCst), path) {
                    return Ok(());
                }
            }
            if !modded && default_open_on() {
                if let Some(it) = sv.ok().ok().and_then(|v| lone_folder(v)) {
                    browse_item(self.0.load(Ordering::SeqCst), &it);
                    return Ok(());
                }
            }
        }
        Err(S_FALSE.into()) // let the view do its default action (open)
    }
    fn OnStateChange(&self, _: Ref<IShellView>, change: u32) -> Result<()> {
        if change == CDBOSC_SELCHANGE {
            SEL_REV[self.0.load(Ordering::SeqCst)].fetch_add(1, Ordering::Relaxed); // same count, other items: the status line still updates
        }
        Ok(())
    }
    fn IncludeObject(&self, sv: Ref<IShellView>, pidl: *const ITEMIDLIST) -> Result<()> {
        // may run on the view's own thread: the slot is read under the lock swap_panes moves it under
        let (spec, hide) = FILTERS
            .lock()
            .map(|f| {
                let i = self.0.load(Ordering::SeqCst);
                (f[i].clone(), hide_of(i))
            })
            .unwrap_or_default();
        if spec.is_empty() && hide.is_none() {
            return Ok(());
        }
        unsafe {
            let sf: IShellFolder = sv.ok()?.cast::<IFolderView>()?.GetFolder()?;
            // Ctrl+Shift+X: folders too
            if hide.is_some_and(|h| child_name(&sf, pidl).is_ok_and(|n| h.names.contains(&n))) {
                return Err(S_FALSE.into());
            }
            if spec.is_empty() {
                return Ok(());
            }
            let mut attr = SFGAO_FOLDER.0 | SFGAO_STREAM.0;
            if filter_keeps_unnamed(sf.GetAttributesOf(&[pidl], &mut attr).ok().map(|_| attr)) {
                return Ok(()); // folders stay, so a filtered pane can still be navigated
            }
            let name = child_name(&sf, pidl)?;
            if spec_takes(&spec, &name, true) {
                Ok(())
            } else {
                Err(S_FALSE.into())
            }
        }
    }
}

// A folder dropped on a pane's top bar (its fields and buttons too: OLE walks up to the pane) opens there.
// Never MOVE: a shell source deletes what it moved. LINK or COPY leaves the source alone.
pub(crate) fn drop_pick(allowed: DROPEFFECT) -> DROPEFFECT {
    [DROPEFFECT_LINK, DROPEFFECT_COPY].into_iter().find(|e| allowed.0 & e.0 != 0).unwrap_or(DROPEFFECT_NONE)
}

pub(crate) unsafe fn drop_items(d: &Ref<IDataObject>) -> Option<IShellItemArray> {
    let arr: IShellItemArray = SHCreateShellItemArrayFromDataObject(d.as_ref()?).ok()?;
    (arr.GetCount().unwrap_or(0) > 0).then_some(arr)
}

// A folder's own shell drop target (what Explorer's folder icon takes drops with): copy / move / link by
// Explorer's rules (same drive moves, Ctrl copies, Shift moves, Alt links, a right-button drag asks), with the
// shell's conflict dialog, progress and Ctrl+Z; the Recycle Bin's deletes. None: the place takes no drops.
pub(crate) unsafe fn folder_drop_target(place: &str) -> Option<IDropTarget> {
    place_item(place)?.BindToHandler(None, &BHID_SFUIObject).ok()
}

// A pane place as a shell item: a path or ::{GUID} parses; the Recycle Bin is the known folder.
unsafe fn place_item(place: &str) -> Option<IShellItem> {
    if place == RECYCLE_BIN {
        SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None).ok()
    } else {
        SHCreateItemFromParsingName(&HSTRING::from(place), None).ok()
    }
}

// The folder a pane shows, dragged out from its address bar icon as from Explorer's: the shell's own data
// object, so Explorer, the desktop, a browser's upload box, an editor, a terminal or another pane's header take
// it as that folder. Copy or link only, never move (what the pane shows stays put); link is offered as the
// preferred effect, as Explorer's address icon makes a shortcut. The drag runs its own message loop: never
// inside app(), and nothing about the pane is used again after it (the pane may have changed meanwhile).
pub(crate) unsafe fn drag_folder_out(h: HWND, place: &str) {
    let Some(data) = place_item(place).and_then(|it| it.BindToHandler::<_, IDataObject>(None, &BHID_DataObject).ok()) else {
        fail(Fail::DragCant, "");
        return;
    };
    prefer_link(&data);
    _ = SHDoDragDrop(Some(h), &data, None, DROPEFFECT_COPY | DROPEFFECT_LINK);
}

// "Preferred DropEffect" = link on a drag's data: targets that follow it (Explorer, the desktop) default to
// a shortcut; others pick for themselves. Best effort: without it the drag still works.
unsafe fn prefer_link(data: &IDataObject) {
    set_drag_data(data, w!("Preferred DropEffect"), DROPEFFECT_LINK.0);
}

unsafe fn drag_format(name: PCWSTR) -> FORMATETC {
    FORMATETC {
        cfFormat: RegisterClipboardFormatW(name) as u16,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

// Puts `v` (plain bytes) on a drag's data under the named format; a source that takes none is left as it was.
unsafe fn set_drag_data<T: Copy>(data: &IDataObject, format: PCWSTR, v: T) {
    let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, size_of::<T>()) else { return };
    let p = GlobalLock(g) as *mut T;
    if p.is_null() {
        _ = GlobalFree(Some(g));
        return;
    }
    p.write_unaligned(v);
    _ = GlobalUnlock(g);
    let med = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: g }, pUnkForRelease: std::mem::ManuallyDrop::new(None) };
    if data.SetData(&drag_format(format), &med, true).is_err() {
        _ = GlobalFree(Some(g)); // taken only when it succeeds
    }
}

// The words by the pointer while dragging, as Explorer's "Move to Documents": (picture, text with %1, what %1 is).
type DropLabel = (DROPIMAGETYPE, String, String);
const DROP_TEXT: usize = 259; // DROPDESCRIPTION's texts hold 260 UTF-16 units, the last one 0

// What a drop with `eff` does: opens a folder in pane `name` (`open`: a pane's header) or sends the files to `name`.
// None: nothing would happen.
fn drop_label(ko: bool, open: bool, name: &str, eff: DROPEFFECT) -> Option<DropLabel> {
    let is = |e: DROPEFFECT| eff.0 & e.0 != 0;
    let (image, en, k) = if !(is(DROPEFFECT_MOVE) || is(DROPEFFECT_COPY) || is(DROPEFFECT_LINK)) {
        return None;
    } else if open {
        (DROPIMAGE_LINK, "Open folder in pane %1", "패널 %1에서 폴더 열기")
    } else if is(DROPEFFECT_MOVE) {
        (DROPIMAGE_MOVE, "Move to %1", "%1(으)로 이동")
    } else if is(DROPEFFECT_COPY) {
        (DROPIMAGE_COPY, "Copy to %1", "%1(으)로 복사")
    } else {
        (DROPIMAGE_LINK, "Create link in %1", "%1에 바로 가기 만들기")
    };
    let mut units = 0;
    let cut = name.chars().take_while(|c| {
        units += c.len_utf16();
        units <= DROP_TEXT
    });
    Some((image, if ko { k } else { en }.into(), cut.collect()))
}

// None: back to Windows' own words.
unsafe fn set_drop_label(data: &IDataObject, label: Option<&DropLabel>) {
    let wide = |s: &str| {
        let mut b = [0u16; DROP_TEXT + 1];
        b[..DROP_TEXT].iter_mut().zip(s.encode_utf16()).for_each(|(to, c)| *to = c);
        b
    };
    let (image, text, name) = label.map_or((DROPIMAGE_INVALID, "", ""), |l| (l.0, l.1.as_str(), l.2.as_str()));
    set_drag_data(data, CFSTR_DROPDESCRIPTION, DROPDESCRIPTION { r#type: image, szMessage: wide(text), szInsert: wide(name) });
}

// The words now on the drag's data, whoever put them there (DROPIMAGE_INVALID: taken off again); None: never any.
unsafe fn get_drop_label(data: &IDataObject) -> Option<DropLabel> {
    let mut med = data.GetData(&drag_format(CFSTR_DROPDESCRIPTION)).ok()?;
    let mut got = None;
    if med.tymed == TYMED_HGLOBAL.0 as u32 {
        let g = med.u.hGlobal;
        let p = GlobalLock(g) as *const DROPDESCRIPTION;
        if !p.is_null() {
            if GlobalSize(g) >= size_of::<DROPDESCRIPTION>() {
                let d = p.read_unaligned();
                let text = |b: [u16; DROP_TEXT + 1]| String::from_utf16_lossy(b.split(|&c| c == 0).next().unwrap_or_default());
                got = Some((d.r#type, text(d.szMessage), text(d.szInsert)));
            }
            _ = GlobalUnlock(g);
        }
    }
    ReleaseStgMedium(&mut med);
    got
}

// A drag passed on to one folder's shell drop target at a time. Its target is made once on entering that folder
// (a lost share can take seconds), left before another is entered, and let go on leave or drop.
// Never called inside app(): the shell's dialogs run messages that come back into Grids.
#[derive(Default)]
pub(crate) struct Relay {
    data: RefCell<Option<IDataObject>>,                // DragOver brings none: kept from DragEnter for the next folder
    allowed: Cell<DROPEFFECT>,                         // what the source allows, as it came (not drop_pick's)
    to: RefCell<Option<(String, Option<IDropTarget>)>>, // the folder over, and its target (None: takes no drops)
    keys: Cell<MODIFIERKEYS_FLAGS>, // keys at the last DragEnter / DragOver: the drop's own have lost the mouse button
    eff: Cell<DROPEFFECT>,          // what the folder's target said at the last DragEnter / DragOver
    said: RefCell<Option<DropLabel>>, // Grids' own words now on the data: taken off before the drag goes elsewhere
}

impl Relay {
    pub(crate) fn begin(&self, d: &Ref<IDataObject>, allowed: DROPEFFECT) {
        *self.data.borrow_mut() = d.cloned();
        self.allowed.set(allowed);
        self.said.take(); // about the last drag's data, had its source died without a DragLeave
    }
    // Grids' words by the pointer (None: off), written only when they change. Before the drag image helper is called.
    unsafe fn say(&self, label: Option<DropLabel>) {
        if *self.said.borrow() == label {
            return;
        }
        let data = self.data.borrow().clone();
        if let Some(d) = data {
            set_drop_label(&d, label.as_ref());
        }
        *self.said.borrow_mut() = label;
    }
    // After over(): the folder's own target may have put its words there, and those stay; if not, Grids' say it.
    unsafe fn say_to(&self, place: &str, keys: MODIFIERKEYS_FLAGS, eff: DROPEFFECT) {
        let data = self.data.borrow().clone();
        let now = data.and_then(|d| get_drop_label(&d)).filter(|l| l.0 != DROPIMAGE_INVALID);
        let shells = now.is_some() && now != *self.said.borrow();
        *self.said.borrow_mut() = now.filter(|_| !shells);
        if !shells {
            // Shift on the Recycle Bin deletes for good: never "Move to Recycle Bin"
            let for_good = place == RECYCLE_BIN && keys.0 & MK_SHIFT.0 != 0;
            self.say(drop_label(KO.load(Ordering::Relaxed), false, &place_label(place), eff).filter(|_| !for_good));
        }
    }
    // Over `place` now: the effect its target gives (NONE when it has none or says no).
    pub(crate) unsafe fn over(&self, place: &str, keys: MODIFIERKEYS_FLAGS, pt: &POINTL) -> DROPEFFECT {
        self.keys.set(keys);
        let mut eff = self.allowed.get();
        let same = self.to.borrow().as_ref().is_some_and(|(p, _)| p == place);
        if same {
            let t = self.to.borrow().as_ref().and_then(|(_, t)| t.clone());
            if !t.is_some_and(|t| t.DragOver(keys, *pt, &mut eff).is_ok()) {
                eff = DROPEFFECT_NONE;
            }
            self.eff.set(eff);
            return eff;
        }
        self.leave();
        self.say(None); // the header's or the last folder's: this one's target starts clean
        let t = folder_drop_target(place);
        let data = self.data.borrow().clone();
        let entered = match (&t, &data) {
            (Some(t), Some(d)) => t.DragEnter(d, keys, *pt, &mut eff).is_ok(),
            _ => false,
        };
        *self.to.borrow_mut() = Some((place.to_string(), t.filter(|_| entered)));
        let eff = if entered { eff } else { DROPEFFECT_NONE };
        self.eff.set(eff);
        eff
    }
    // About to drop on `place`: the same folder keeps what its target said last (no DragOver with the drop's keys,
    // which have lost the mouse button and would turn a right-drag's menu off); another is entered with the last keys.
    pub(crate) unsafe fn settle(&self, place: &str, pt: &POINTL) -> DROPEFFECT {
        if self.to.borrow().as_ref().is_some_and(|(p, _)| p == place) {
            return self.eff.get();
        }
        self.over(place, self.keys.get(), pt)
    }
    // Off the folder (to another, or out of the drag): its target hears so.
    pub(crate) unsafe fn leave(&self) {
        if let Some((_, Some(t))) = self.to.take() {
            _ = t.DragLeave();
        }
    }
    // Dropped: the folder's target does the copy / move / delete itself (its dialogs may run here).
    pub(crate) unsafe fn drop_on(&self, d: &Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL) -> DROPEFFECT {
        let to = self.to.take();
        self.data.take();
        let mut eff = self.allowed.get();
        match (to, d.as_ref()) {
            (Some((_, Some(t))), Some(d)) if t.Drop(d, keys, *pt, &mut eff).is_ok() => eff,
            _ => DROPEFFECT_NONE,
        }
    }
    pub(crate) unsafe fn end(&self) {
        self.leave();
        self.say(None); // while the data is still here
        self.data.take();
    }
}

#[implement(IDropTarget)]
pub(crate) struct PaneDrop {
    pub(crate) slot: Arc<AtomicUsize>,
    pub(crate) hwnd: HWND,
    pub(crate) ok: Cell<bool>, // the data being dragged holds shell items
    pub(crate) helper: Option<IDropTargetHelper>,
    pub(crate) relay: Relay,    // over another tab: passed on to that tab's folder
    pub(crate) lit: Cell<bool>, // a tab lightened for the drop (head_hover)
}

impl PaneDrop {
    // Where screen point pt is in the header: another tab's folder, a tab that takes no drops, or (#36) open.
    unsafe fn at(&self, pt: &POINTL) -> DropAt {
        let mut p = POINT { x: pt.x, y: pt.y };
        let mut rc = RECT::default();
        if !ScreenToClient(self.hwnd, &mut p).as_bool() || GetClientRect(self.hwnd, &mut rc).is_err() {
            return DropAt::Open;
        }
        let i = self.slot.load(Ordering::SeqCst);
        let (list, dpi) = app(|a| (a.s.tab_list(i), a.dpi));
        let (wants, cur) = tab_wants_of(i);
        let hit = tab_hit(pane_geo(rc.right, rc.bottom, dpi).tabs, &wants, cur, p.x, p.y, dpi);
        drop_at(hit, cur, &list)
    }
    // Shades tab k as the mouse does (None: off again).
    unsafe fn light(&self, k: Option<usize>) {
        if k.is_some() || self.lit.get() {
            self.lit.set(k.is_some());
            head_hover(self.hwnd, k.map(HeadHot::Tab));
        }
    }
    // The effect over pt: into another tab's folder by the shell's rules, else the header's own open (#36).
    unsafe fn route(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) {
        self.relay.keys.set(keys); // also off the tabs: a drop that lands on one enters it with these
        match self.at(pt) {
            DropAt::Into(k, path) if self.ok.get() => {
                self.hover(false);
                *effect = self.relay.over(&path, keys, pt);
                self.relay.say_to(&path, keys, *effect);
                self.light((*effect != DROPEFFECT_NONE).then_some(k)); // a folder that says no isn't lit
            }
            DropAt::Into(..) | DropAt::Refuse => {
                self.relay.leave();
                self.relay.say(None);
                self.hover(false);
                self.light(None);
                *effect = DROPEFFECT_NONE;
            }
            DropAt::Open => {
                self.relay.leave();
                self.light(None);
                self.pick(effect);
                let pane = (self.slot.load(Ordering::SeqCst) + 1).to_string();
                self.relay.say(drop_label(KO.load(Ordering::Relaxed), true, &pane, *effect));
            }
        }
    }
    // sets the effect this drop would get, and tints the header only while it isn't NONE
    pub(crate) unsafe fn pick(&self, effect: *mut DROPEFFECT) {
        *effect = if self.ok.get() { drop_pick(*effect) } else { DROPEFFECT_NONE };
        self.hover(*effect != DROPEFFECT_NONE);
    }
    pub(crate) unsafe fn hover(&self, on: bool) {
        let h = self.hwnd;
        let changed = app(|a| {
            let was = a.drop_hover == h;
            if on {
                a.drop_hover = h;
            } else if was {
                a.drop_hover = HWND::default();
            }
            was != on
        });
        if changed {
            repaint_header(h);
        }
    }
    // the folder (or a file's folder) is queued, not opened: a drag from this pane's own list is still running
    pub(crate) unsafe fn queue(&self, d: &Ref<IDataObject>) -> bool {
        let Some(item) = drop_items(d).and_then(|a| a.GetItemAt(0).ok()) else { return false };
        let is_dir = item.GetAttributes(SFGAO_FOLDER).is_ok_and(|f| f.0 & SFGAO_FOLDER.0 != 0);
        let Some(folder) = (if is_dir { Some(item) } else { item.GetParent().ok() }) else { return false };
        _ = app(|a| a.drop_open.replace((self.hwnd, self.slot.load(Ordering::SeqCst), folder)));
        if PostMessageW(Some(self.hwnd), WM_DROP_OPEN, WPARAM(0), LPARAM(0)).is_ok() {
            return true;
        }
        _ = app(|a| a.drop_open.take());
        false
    }
}

impl IDropTarget_Impl for PaneDrop_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            self.ok.set(drop_items(&d).is_some());
            self.relay.begin(&d, *effect);
            self.route(keys, pt, effect);
            if let Some(hp) = &self.helper {
                _ = hp.DragEnter(self.hwnd, d.as_ref(), &POINT { x: pt.x, y: pt.y }, *effect);
            }
        }
        Ok(())
    }
    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            self.route(keys, pt, effect);
            if let Some(hp) = &self.helper {
                _ = hp.DragOver(&POINT { x: pt.x, y: pt.y }, *effect);
            }
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        unsafe {
            self.relay.end();
            self.light(None);
            self.hover(false);
            if let Some(hp) = &self.helper {
                _ = hp.DragLeave();
            }
        }
        Ok(())
    }
    fn Drop(&self, d: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            let allowed = *effect;
            *effect = DROPEFFECT_NONE;
            self.hover(false);
            self.light(None); // off before the shell's dialogs, if any
            self.relay.say(None); // before the image goes, and before drop_on lets go of the data
            let image_off = |eff: DROPEFFECT| {
                if let Some(hp) = &self.helper {
                    _ = hp.Drop(d.as_ref(), &POINT { x: pt.x, y: pt.y }, eff);
                }
            };
            match self.at(pt) {
                // into another tab's folder: the shell copies / moves; this pane stays where it is (no queue)
                DropAt::Into(_, path) if self.ok.get() => {
                    let eff = self.relay.settle(&path, pt);
                    image_off(eff); // the drag image goes before a conflict or confirm dialog can come up
                    if eff != DROPEFFECT_NONE {
                        *effect = self.relay.drop_on(&d, keys, pt);
                    }
                    self.relay.end();
                    return Ok(());
                }
                DropAt::Into(..) | DropAt::Refuse => {}
                DropAt::Open => {
                    self.relay.end();
                    let eff = drop_pick(allowed);
                    if eff != DROPEFFECT_NONE && self.queue(&d) {
                        *effect = eff;
                    }
                }
            }
            self.relay.end();
            image_off(*effect);
        }
        Ok(())
    }
}

// Pressed look of the toolbar button something is being dragged over (drive or Recycle Bin), 0: none.
pub(crate) static DROP_BTN: AtomicUsize = AtomicUsize::new(0);

unsafe fn press_drop_btn(h: HWND, on: bool) {
    let v = h.0 as usize;
    let was = if on { DROP_BTN.swap(v, Ordering::Relaxed) } else { DROP_BTN.compare_exchange(v, 0, Ordering::Relaxed, Ordering::Relaxed).unwrap_or(0) };
    if (was == v) != on {
        _ = InvalidateRect(Some(h), None, false);
    }
}

// A drive button ("X:\") or the Recycle Bin button (RECYCLE_BIN): files dropped on it go there as onto that
// folder in Explorer. Registered when the button is made, revoked before it is destroyed.
#[implement(IDropTarget)]
pub(crate) struct ButtonDrop {
    pub(crate) hwnd: HWND,
    pub(crate) place: String,
    pub(crate) relay: Relay,
    pub(crate) helper: Option<IDropTargetHelper>,
}

pub(crate) unsafe fn button_drop(h: HWND, place: String) {
    let helper = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok(); // drag image over the button
    let dt: IDropTarget = ButtonDrop { hwnd: h, place, relay: Relay::default(), helper }.into();
    _ = RegisterDragDrop(h, &dt);
}

impl ButtonDrop {
    unsafe fn over(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) {
        *effect = self.relay.over(&self.place, keys, pt);
        self.relay.say_to(&self.place, keys, *effect);
        press_drop_btn(self.hwnd, *effect != DROPEFFECT_NONE);
    }
}

impl IDropTarget_Impl for ButtonDrop_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            self.relay.begin(&d, *effect);
            self.over(keys, pt, effect);
            if let Some(hp) = &self.helper {
                _ = hp.DragEnter(self.hwnd, d.as_ref(), &POINT { x: pt.x, y: pt.y }, *effect);
            }
        }
        Ok(())
    }
    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            self.over(keys, pt, effect);
            if let Some(hp) = &self.helper {
                _ = hp.DragOver(&POINT { x: pt.x, y: pt.y }, *effect);
            }
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        unsafe {
            self.relay.end();
            press_drop_btn(self.hwnd, false);
            if let Some(hp) = &self.helper {
                _ = hp.DragLeave();
            }
        }
        Ok(())
    }
    fn Drop(&self, d: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            let eff = self.relay.settle(&self.place, pt);
            self.relay.say(None); // before the image goes, and before drop_on lets go of the data
            press_drop_btn(self.hwnd, false);
            if let Some(hp) = &self.helper {
                _ = hp.Drop(d.as_ref(), &POINT { x: pt.x, y: pt.y }, eff); // before the shell's dialogs, if any
            }
            *effect = if eff != DROPEFFECT_NONE { self.relay.drop_on(&d, keys, pt) } else { DROPEFFECT_NONE };
            self.relay.end();
        }
        Ok(())
    }
}


pub(crate) unsafe fn pwstr(p: PWSTR) -> String {
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as _));
    s
}

pub(crate) unsafe fn name(pidl: *const ITEMIDLIST, kind: SIGDN) -> String {
    SHGetNameFromIDList(pidl, kind).map(|p| pwstr(p)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_moved_only_its_own() {
        let got = |name: &str, to: &str| Some((name.to_string(), to.to_string()));
        let work = Some(r"C:\Work");
        assert_eq!(drag_moved(work, r"C:\Work\a.docx", r"C:\Pics\a.docx", false), got("a.docx", r"C:\Pics"));
        assert_eq!(drag_moved(work, r"C:\Work\sub", r"C:\Pics\sub", true), got("sub", r"C:\Pics"));
        assert_eq!(drag_moved(work, r"C:\Work\a.docx", r"C:\Work\sub\a (2).docx", false), got("a (2).docx", r"C:\Work\sub"));
        assert_eq!(drag_moved(Some(r"c:\work\"), r"C:\Work\a.docx", r"C:\Pics\a.docx", false), got("a.docx", r"C:\Pics"));
        // renamed in place (any case), or moved out of another folder
        assert_eq!(drag_moved(work, r"C:\Work\a.docx", r"C:\Work\b.docx", false), None);
        assert_eq!(drag_moved(work, r"C:\Work\a.docx", r"c:\WORK\b.docx", false), None);
        assert_eq!(drag_moved(work, r"C:\Other\a.docx", r"C:\Pics\a.docx", false), None);
        assert_eq!(drag_moved(work, r"C:\Work\sub\a.docx", r"C:\Pics\a.docx", false), None);
        // the Recycle Bin, either way
        assert_eq!(drag_moved(work, r"C:\Work\a.docx", r"C:\$Recycle.Bin\S-1\$R1.docx", false), None);
        assert_eq!(drag_moved(Some(r"C:\$Recycle.Bin\S-1"), r"C:\$Recycle.Bin\S-1\$R1.docx", r"C:\Work\a.docx", false), None);
        // drive roots, a share, a path that can't be read
        assert_eq!(drag_moved(Some(r"D:\"), r"D:\a.txt", r"D:\x\a.txt", false), got("a.txt", r"D:\x"));
        assert_eq!(drag_moved(Some(r"D:\x"), r"D:\x\a.txt", r"D:\a.txt", false), got("a.txt", r"D:\"));
        assert_eq!(drag_moved(Some(r"\\nas\p"), r"\\nas\p\a.txt", r"\\nas\p\x\a.txt", false), got("a.txt", r"\\nas\p\x"));
        assert_eq!(drag_moved(work, r"C:\Work\a.docx", "", false), None);
        // out of the folder tree: folders only, from anywhere
        assert_eq!(drag_moved(None, r"C:\Work\sub", r"C:\Pics\sub", true), got("sub", r"C:\Pics"));
        assert_eq!(drag_moved(None, r"C:\Work\sub", r"C:\Work\sub2", true), None);
        assert_eq!(drag_moved(None, r"C:\Work\a.docx", r"C:\Pics\a.docx", false), None);
    }

    #[test]
    fn moved_words() {
        assert_eq!(moved_text("보고서.docx", 1, r"C:\Me\사진", true), "옮김: 보고서.docx → 사진 · Ctrl+Z로 되돌리기");
        assert_eq!(moved_text("보고서.docx", 3, r"C:\Me\사진", true), "옮김: 보고서.docx 외 2개 → 사진 · Ctrl+Z로 되돌리기");
        assert_eq!(moved_text("Report.docx", 1, r"C:\Me\Pictures", false), "Moved: Report.docx → Pictures · Ctrl+Z undoes");
        assert_eq!(moved_text("Report.docx", 3, r"C:\Me\Pictures", false), "Moved: Report.docx and 2 more → Pictures · Ctrl+Z undoes");
        assert!(moved_text(&"a".repeat(200), 1, r"C:\x", false).contains('…'));
    }

    #[test]
    fn drop_label_words() {
        let (n, c, m, l) = (DROPEFFECT_NONE, DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_LINK);
        for (open, eff, image, en, ko) in [
            (true, l, DROPIMAGE_LINK, "Open folder in pane %1", "패널 %1에서 폴더 열기"),
            (true, c, DROPIMAGE_LINK, "Open folder in pane %1", "패널 %1에서 폴더 열기"),
            (false, m, DROPIMAGE_MOVE, "Move to %1", "%1(으)로 이동"),
            (false, c, DROPIMAGE_COPY, "Copy to %1", "%1(으)로 복사"),
            (false, l, DROPIMAGE_LINK, "Create link in %1", "%1에 바로 가기 만들기"),
        ] {
            assert_eq!(drop_label(false, open, "3", eff), Some((image, en.into(), "3".into())));
            assert_eq!(drop_label(true, open, "3", eff), Some((image, ko.into(), "3".into())));
        }
        for open in [true, false] {
            assert_eq!(drop_label(true, open, "3", n), None);
            assert_eq!(drop_label(true, open, "3", DROPEFFECT_SCROLL), None);
        }
        // cut at 259 UTF-16 units, never through a surrogate pair
        let name = |s: &str| drop_label(false, false, s, c).unwrap().2;
        assert_eq!(name(&"가".repeat(300)), "가".repeat(259));
        assert_eq!(name(&"😀".repeat(200)), "😀".repeat(129));
    }

    // On a real shell data object: written, read back, taken off; the shell's own words are left alone.
    #[test]
    fn drop_label_on_shell_data() {
        unsafe {
            _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let dir = std::env::temp_dir().to_string_lossy().into_owned();
            let data: IDataObject = place_item(&dir).unwrap().BindToHandler(None, &BHID_DataObject).unwrap();
            let off = Some((DROPIMAGE_INVALID, String::new(), String::new()));
            let long = drop_label(true, false, &"가".repeat(300), DROPEFFECT_MOVE);
            set_drop_label(&data, long.as_ref());
            assert_eq!(get_drop_label(&data), long);
            set_drop_label(&data, None);
            assert_eq!(get_drop_label(&data), off);

            let (r, none) = (Relay::default(), MODIFIERKEYS_FLAGS(0));
            *r.data.borrow_mut() = Some(data.clone());
            let now = || get_drop_label(&data).map(|l| (l.0, l.2)).unwrap();
            r.say_to(r"C:\a", none, DROPEFFECT_MOVE);
            assert_eq!(now(), (DROPIMAGE_MOVE, "a".into()));
            r.say_to(r"C:\a", none, DROPEFFECT_COPY); // Ctrl pressed: Grids' own words follow
            assert_eq!(now(), (DROPIMAGE_COPY, "a".into()));
            r.say_to(RECYCLE_BIN, MK_SHIFT, DROPEFFECT_MOVE); // for good: not "Move to Recycle Bin"
            assert_eq!(get_drop_label(&data), off);
            let shells = Some((DROPIMAGE_WARNING, "shell %1".to_string(), "x".to_string()));
            set_drop_label(&data, shells.as_ref());
            r.say_to(r"C:\a", none, DROPEFFECT_MOVE);
            r.say(None);
            assert_eq!(get_drop_label(&data), shells);
            r.say(drop_label(false, true, "2", DROPEFFECT_LINK));
            assert_eq!(now(), (DROPIMAGE_LINK, "2".into()));
            r.end();
            assert_eq!(get_drop_label(&data), off);
        }
    }

    // Ctrl+G, E: a file registered as open (as Word does) is listed until it is taken back.
    #[test]
    fn open_docs_from_running_table() {
        struct Entry(IRunningObjectTable, u32);
        impl Drop for Entry {
            fn drop(&mut self) {
                _ = unsafe { self.0.Revoke(self.1) }; // also when an assert fails
            }
        }
        unsafe {
            _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            // in long names, as COM names it back (TEMP may be C:\Users\RUNNER~1\…)
            let dir = std::fs::canonicalize(std::env::temp_dir()).unwrap().to_string_lossy().into_owned();
            let path = format!(r"{}\!grids open {}.docx", dir.trim_start_matches(r"\\?\"), std::process::id());
            let listed = || open_docs().iter().any(|p| same_dir(p, &path));
            assert!(!listed());
            let m = CreateFileMoniker(&HSTRING::from(path.as_str())).unwrap();
            let rot = GetRunningObjectTable(0).unwrap();
            let id = rot.Register(ROTFLAGS_REGISTRATIONKEEPSALIVE, &m, &m).unwrap(); // the moniker stands in for the document
            let entry = Entry(rot, id);
            assert!(listed(), "{path} not in {:?}", open_docs());
            drop(entry);
            assert!(!listed());
        }
    }

    #[test]
    fn menu_breaks_at_groups() {
        // the ⇄ menu with `others` other panes, all rows showing: (rows, places of the four titles)
        let menu = |others: usize| {
            let first = 10 + others;
            (first + 56, [first, first + 23, first + 40, first + 50])
        };
        for panes in [1, 4, 16] {
            let (rows, starts) = menu(panes - 1);
            assert_eq!(menu_breaks(rows, &starts, rows), None); // fits
            for fit in 0..rows {
                let Some(at) = menu_breaks(rows, &starts, fit) else { continue };
                assert!(!at.is_empty() && at.iter().all(|p| starts.contains(p)), "{panes} panes, {fit}");
                let ends: Vec<usize> = at.iter().map(|p| p - 1).chain([rows]).collect();
                assert!([0].iter().chain(&at).zip(ends).all(|(a, b)| b - a <= fit), "{panes} panes, {fit}");
            }
        }
        // a screen of 45 rows (1080p): two columns, and three with 16 panes
        let at = |panes: usize, fit: usize| menu_breaks(menu(panes - 1).0, &menu(panes - 1).1, fit);
        assert_eq!(at(1, 45), Some(vec![33]));
        assert_eq!(at(4, 45), Some(vec![36]));
        assert_eq!(at(16, 45), Some(vec![25, 48]));
        assert_eq!(at(16, 64), Some(vec![48])); // the shortest of the splits that fit
        assert_eq!(at(4, 16), None); // the first group alone is taller: one column that scrolls
        assert_eq!(menu_breaks(40, &[], 30), None);
        assert_eq!(menu_breaks(10, &[9], 8), Some(vec![9])); // a group of one row
        assert_eq!(menu_breaks(1, &[], 0), None);
    }

    #[test]
    fn spot_memory() {
        let mut m = Vec::new();
        remember_spot(&mut m, r"C:\Work", Some("a.txt"));
        remember_spot(&mut m, r"D:\Photos\", Some("IMG_01.jpg"));
        // any case, a trailing '\'
        for (dir, want) in [(r"c:\work", Some("a.txt")), (r"C:\Work\", Some("a.txt")), (r"D:\PHOTOS", Some("IMG_01.jpg")), (r"C:\Other", None), (r"C:\", None)] {
            assert_eq!(spot_of(&m, dir), want, "{dir}");
        }
        // one per folder, the newest first; None or an empty name forgets it
        remember_spot(&mut m, r"C:\WORK", Some("b.txt"));
        assert_eq!((m.len(), m[0].1.as_str(), spot_of(&m, r"C:\Work")), (2, "b.txt", Some("b.txt")));
        remember_spot(&mut m, r"C:\Work", None);
        assert_eq!((m.len(), spot_of(&m, r"C:\Work")), (1, None));
        remember_spot(&mut m, r"D:\Photos", Some(""));
        assert!(m.is_empty());
        // a drive's root is a folder like any other
        remember_spot(&mut m, r"C:\", Some("Users"));
        assert_eq!(spot_of(&m, "c:"), Some("Users"));
        // SPOT_MAX at most: the oldest goes
        for k in 0..SPOT_MAX + 5 {
            remember_spot(&mut m, &format!(r"E:\d{k}"), Some("x"));
        }
        assert_eq!(m.len(), SPOT_MAX);
        assert_eq!((spot_of(&m, r"C:\"), spot_of(&m, r"E:\d4"), spot_of(&m, r"E:\d5")), (None, None, Some("x")));
        assert_eq!(m[0].0, format!(r"e:\d{}", SPOT_MAX + 4));
    }

    #[test]
    fn spot_up_is_a_folder_above() {
        for (from, to, want) in [
            (r"C:\a\b", r"C:\a", true),
            (r"C:\a\b", r"c:\A\", true),
            (r"C:\a\b\c", r"C:\a", false), // an ancestor further up: its last item comes back
            (r"C:\a", r"C:\", true),
            (r"\\nas\share\x", r"\\nas\share", true),
            (r"C:\ab", r"C:\a", false), // a look-alike name, not its parent
            (r"C:\a", r"C:\a\b", false), // down
            (r"C:\a", r"C:\a", false),
            (r"C:\a", r"D:\", false),
            (r"C:\a", "", false),
        ] {
            assert_eq!(spot_up(from, to), want, "{from} -> {to}");
        }
    }

    #[test]
    fn spot_wanted_table() {
        use Go::*;
        // (moved, go, up, picking, has_sel, moved_on) -> select the kept item
        let rows = [
            ((true, New, false, false, false, false), true),
            ((false, New, false, false, false, false), false), // F5 / the name filter: the same folder
            ((true, Back, false, false, false, false), false), // Explorer puts ← / → back itself
            ((true, Fwd, false, false, false, false), false),
            ((true, New, true, false, false, false), false),   // ↑: Explorer selects the folder left
            ((true, New, false, true, false, false), false),   // a search result, /select, … picks its file
            ((true, New, false, false, true, false), false),   // something is selected already
            ((true, New, false, false, false, true), false),   // the pane moved again
        ];
        for ((m, g, u, p, s, o), want) in rows {
            assert_eq!(spot_wanted(m, g, u, p, s, o), want, "{m} {g:?} {u} {p} {s} {o}");
        }
    }

    #[test]
    fn follow_list_moves_renamed_folders() {
        let r = |o: &str, n: &str| Change::Renamed(o.into(), n.into());
        let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let yes = |_: &str, _: &str| true;
        let list = v(&[r"C:\a\b", r"C:\a\bc", r"D:\z", r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", r"\\nas\share"]);
        // the folder itself; a look-alike name, a shell folder and a share stay
        let out = v(&[r"C:\a\x", r"C:\a\bc", r"D:\z", r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", r"\\nas\share"]);
        assert_eq!(follow_list(&list, &[r(r"C:\a\b", r"C:\a\x")], yes), (out, true));
        // a parent renamed: C:\a\b under C:\a → C:\x
        assert_eq!(follow_list(&v(&[r"C:\a\b"]), &[r(r"C:\a", r"C:\x")], yes), (v(&[r"C:\x\b"]), true));
        // two renames in a row
        assert_eq!(follow_list(&v(&[r"C:\a\b"]), &[r(r"C:\a\b", r"C:\a\c"), r(r"C:\a", r"C:\x")], yes), (v(&[r"C:\x\c"]), true));
        // not confirmed on disk, or removed (it may come back from the Recycle Bin): unchanged
        assert_eq!(follow_list(&v(&[r"C:\a\b"]), &[r(r"C:\a\b", r"C:\a\x")], |_, _| false), (v(&[r"C:\a\b"]), false));
        assert_eq!(follow_list(&v(&[r"C:\a\b"]), &[Change::Removed(r"C:\a".into())], yes), (v(&[r"C:\a\b"]), false));
        // the new name was already listed: the first stays, order kept
        let list = v(&[r"C:\p", r"C:\a\x", r"C:\q", r"C:\a\b"]);
        assert_eq!(follow_list(&list, &[r(r"C:\a\b", r"C:\a\x")], yes), (v(&[r"C:\p", r"C:\a\x", r"C:\q"]), true));
        let list = v(&[r"C:\p", r"C:\a\b", r"C:\q", r"C:\A\X"]);
        assert_eq!(follow_list(&list, &[r(r"C:\a\b", r"C:\a\x")], yes), (v(&[r"C:\p", r"C:\a\x", r"C:\q"]), true));
        // nothing moved: duplicates still drop (the recent list as before), and the flag says nothing moved,
        // so favourites keep a case-only duplicate
        let list = v(&[r"C:\p", r"C:\P", r"C:\q"]);
        assert_eq!(follow_list(&list, &[r(r"C:\a", r"C:\b")], yes), (v(&[r"C:\p", r"C:\q"]), false));
    }

    #[test]
    fn net_refresh_table() {
        use NetDue::*;
        let s = |stamp: u64, items: i32| NetSample { stamp, items };
        let rows = [
            // base, seen, now => due, next seen
            (None, None, s(5, 10), Skip, None),                 // first look: nothing to go by
            (Some(s(5, 10)), None, s(5, 10), Skip, None),       // same time
            (Some(s(5, 10)), None, s(5, 12), Skip, None),       // count moved alone (a local change, the filter)
            (Some(s(5, 10)), None, s(6, 11), Skip, None),       // changed, the list followed: notices come
            (Some(s(5, 10)), None, s(6, 10), Skip, Some(s(6, 10))), // changed, list the same: wait one look
            (Some(s(6, 10)), Some(s(6, 10)), s(6, 10), Refresh, None), // still the same a look later
            (Some(s(6, 10)), Some(s(6, 10)), s(7, 10), Refresh, None), // changed again meanwhile: the same
            (Some(s(6, 10)), Some(s(6, 10)), s(6, 9), Skip, None), // the list caught up late: no refresh
        ];
        for (base, seen, now, due, next) in rows {
            assert_eq!(net_refresh_due(base, seen, now), (due, next), "{base:?} {seen:?} {now:?}");
        }
        // a list that followed once is still watched: a later change with no notice refreshes all the same
        let (_, seen) = net_refresh_due(Some(s(5, 10)), None, s(6, 11));
        let (_, seen) = net_refresh_due(Some(s(6, 11)), seen, s(7, 11));
        assert_eq!(net_refresh_due(Some(s(7, 11)), seen, s(7, 11)).0, Refresh);
    }

    #[test]
    fn net_refresh_paced() {
        let t = Instant::now();
        assert!(net_gap_ok(None, t));
        assert!(!net_gap_ok(Some(t), t + NET_GAP - Duration::from_millis(1)));
        assert!(net_gap_ok(Some(t), t + NET_GAP));
        // a filtered list's count never follows: each change would refresh, NET_GAP is all that paces it. Looks
        // every 3 s (answers can come faster than NET_EVERY), the folder written before each: refreshed at most once
        // per NET_GAP, a refresh held back taken at a later look
        let step = Duration::from_secs(3);
        let mut w = NetWatch::default();
        let mut done = Vec::new();
        for k in 0..20u32 {
            let now = t + step * k;
            let (due, seen) = net_refresh_due(w.base, w.seen, NetSample { stamp: k as u64 + 1, items: 3 });
            if due == NetDue::Refresh && !net_gap_ok(w.refreshed, now) {
                continue; // kept: decided again at the next look
            }
            (w.base, w.seen) = (Some(NetSample { stamp: k as u64 + 1, items: 3 }), seen);
            if due == NetDue::Refresh {
                w.refreshed = Some(now);
                done.push(k);
            }
        }
        assert!(done.len() >= 4, "{done:?}");
        assert!(done.windows(2).all(|p| step * (p[1] - p[0]) >= NET_GAP), "{done:?}");
        assert!(done.windows(2).any(|p| p[1] - p[0] > 2), "the gap never held one back: {done:?}");
        // looked at less often after a long time with no input
        // (idle ms, energy saver, a change waiting for its second look) -> how often
        let (busy, idle) = (9 * 60 * 1000, 10 * 60 * 1000);
        for (idle_ms, saver, pending, want) in [
            (0, false, false, NET_EVERY),
            (busy, false, false, NET_EVERY),
            (idle, false, false, NET_IDLE_EVERY),
            (idle, false, true, NET_IDLE_EVERY),
            // energy saver: once a minute, but a seen change is looked at again soon
            (0, true, false, NET_IDLE_EVERY),
            (busy, true, false, NET_IDLE_EVERY),
            (0, true, true, NET_EVERY),
            (idle, true, false, NET_IDLE_EVERY),
            (idle, true, true, NET_IDLE_EVERY),
        ] {
            assert_eq!(net_every(idle_ms, saver, pending), want, "idle {idle_ms} ms, saver {saver}, pending {pending}");
        }
        assert!(NET_IDLE_EVERY > NET_EVERY);
    }

    #[test]
    fn net_watch_only_network_folders() {
        for p in [r"C:\", r"C:\Users\Public", "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", r"C:\x\a.zip\in", r"\\?\C:\Temp", ""] {
            assert!(!remote_path(p), "{p}");
        }
        for p in [r"\\nas\share", r"\\nas\share\a.zip", r"\\?\UNC\nas\share\sub"] {
            assert!(remote_path(p), "{p}");
        }
        // WSL's shares are left alone (a look may start a distribution that was shut down)
        for p in [r"\\wsl$\Ubuntu", r"\\WSL.LOCALHOST\Ubuntu\home", r"\\?\UNC\wsl$\Debian\etc", r"\\wsl$"] {
            assert!(wsl_share(p), "{p}");
        }
        for p in [r"\\nas\share", r"\\nas\wsl$", r"\\?\UNC\nas\share", r"\\wslbox\share", r"C:\wsl$", r"\\?\C:\Temp", ""] {
            assert!(!wsl_share(p), "{p}");
        }
    }

    #[test]
    fn folders_waited_for() {
        // GetDriveTypeW: 1 no such letter, 2 removable, 3 fixed, 4 network, 5 CD
        for (path, kind, want) in [
            (r"Z:\사진", 4, true),
            (r"E:\a", 1, true),
            ("e:", 1, true),
            (r"E:\a", 2, false), // there: only the folder is missing, or no card is in the reader
            (r"C:\gone", 3, false),
            (r"D:\", 5, false),
            (r"\\nas\photos", 0, true),
            (r"\\?\UNC\nas\photos\2026", 0, true),
            (r"\\nas", 0, false),
            (r"\\nas\", 0, false),
            (r"\\wsl$\Ubuntu\home", 0, false),
            (r"\\wsl.localhost\Ubuntu", 0, false),
            (THIS_PC, 0, false),
            ("shell:Downloads", 0, false),
            ("", 0, false),
        ] {
            assert_eq!(waits_for(path, kind), want, "{path} {kind}");
        }
        // the panes an answer opens: every one waiting for that folder, any case (`marked` lists only panes on This PC)
        let on = [(0, r"\\NAS\Photos".to_string()), (3, r"Z:\x".to_string()), (5, r"\\nas\photos".to_string())];
        assert_eq!(wait_hits(&on, r"\\nas\photos"), [0, 5]);
        assert_eq!(wait_hits(&on, r"z:\X"), [3]);
        assert!(wait_hits(&on, r"\\nas\photos\2026").is_empty());
        assert_eq!(offline_text(false, 1, r"\\nas\photos"), r"Not connected: \\nas\photos · reopens once connected");
        assert_eq!(offline_text(true, 1, r"\\nas\photos"), r"연결 안 됨: \\nas\photos · 연결되면 다시 엽니다");
        assert_eq!(offline_text(false, 3, ""), "3 folders not connected · they reopen once connected");
        assert_eq!(offline_text(true, 3, ""), "연결 안 된 폴더 3개 · 연결되면 다시 엽니다");
        assert_eq!(online_text(false, r"\\nas\photos"), "Connected · reopened photos");
        assert_eq!(online_text(true, r"Z:\사진\"), "연결되어 다시 엶: 사진");
    }

    #[test]
    fn net_down_codes() {
        // the server can't be reached
        for err in [51, 53, 59, 64, 121, 1222, 1231, 1232] {
            assert!(net_down(err, false) && net_down(err, true), "{err}");
        }
        // there, or its own answer: no such folder, denied, sign-in
        for err in [0, 2, 3, 5, 86, 1326, 1331, 1909] {
            assert!(!net_down(err, false) && !net_down(err, true), "{err}");
        }
        // anything else goes to the shell only when it came at once
        for err in [67, 85, 1201, 1203, 2250] {
            assert!(!net_down(err, false) && net_down(err, true), "{err}");
        }
    }

    #[test]
    fn look_answers_now_down_or_later() {
        static BUSY: AtomicUsize = AtomicUsize::new(0);
        let long = Duration::from_secs(30);
        for (err, want) in [(0, Look::Now), (5, Look::Now), (3, Look::Now), (53, Look::Down)] {
            assert_eq!(look(r"\\nas\share", long, &BUSY, move |_| err, |_| ()), want, "{err}");
        }
        // no answer yet: the window goes on, and the answer comes to `late`
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (tx, rx) = std::sync::mpsc::channel();
        let probe = move |_: &str| {
            _ = wait.recv();
            64
        };
        assert_eq!(look(r"\\nas\share\x", Duration::from_millis(20), &BUSY, probe, move |err| _ = tx.send(err)), Look::Later);
        assert!(rx.try_recv().is_err());
        go.send(()).unwrap();
        assert_eq!(rx.recv_timeout(long), Ok(64));
        assert_eq!(BUSY.load(Ordering::Acquire), 0);
    }

    #[test]
    fn look_asks_only_shares() {
        static BUSY: AtomicUsize = AtomicUsize::new(0);
        for p in [r"C:\Users", r"\\wsl$\Ubuntu", r"\\wsl.localhost\Ubuntu\home", r"\\nas", r"\\nas\", r"\\?\UNC\nas", "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", ""] {
            // asked, it would be Down
            assert_eq!(look(p, Duration::from_secs(30), &BUSY, |_| 53, |_| ()), Look::Now, "{p}");
        }
        assert!(net_look(r"\\nas\share") && net_look(r"\\?\UNC\nas\share"));
    }

    #[test]
    fn first_folder_asks_a_mute_share_once() {
        let t = Instant::now();
        let mut mute = Vec::new();
        // (path, seconds in, the answer, may open, asked)
        for (path, s, answer, open, asked) in [
            (r"\\nas\share\a", 0, Look::Later, false, true),
            (r"\\NAS\Share\b", 1, Look::Now, false, false), // the same share: not asked again
            (r"\\?\UNC\nas\share\c", 2, Look::Now, false, false),
            (r"\\?\UNC\nas\other", 2, Look::Now, true, true), // another share is
            (r"\\live\share", 2, Look::Now, true, true),
            (r"\\live\share", 3, Look::Now, true, true), // one that answered isn't kept
            (r"\\off\share", 3, Look::Down, false, true),
            (r"\\off\share", 3, Look::Now, true, true), // nor one that is down, or had no free worker
            (r"\\nas\share\a", 9, Look::Now, false, false),
            (r"\\nas\share\a", 10, Look::Now, true, true), // asked again after MUTE_FOR
            // no share's folder: opens unasked
            (r"C:\Users", 10, Look::Later, true, false),
            (r"\\wsl$\Ubuntu", 10, Look::Later, true, false),
            (r"\\nas", 10, Look::Later, true, false),
            (THIS_PC, 10, Look::Later, true, false),
        ] {
            let mut n = 0;
            let ask = |_: &str| {
                n += 1;
                answer
            };
            assert_eq!(first_ok(path, &mut mute, t + Duration::from_secs(s), ask), open, "{path} {s}");
            assert_eq!(n == 1, asked, "{path} {s}");
        }
        assert!(mute.is_empty());
    }

    #[test]
    fn look_keeps_few_workers() {
        static BUSY: AtomicUsize = AtomicUsize::new(0);
        let long = Duration::from_secs(30);
        let (tx, rx) = std::sync::mpsc::channel();
        let mut stuck = Vec::new();
        for k in 0..LOOK_MAX {
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let tx = tx.clone();
            let probe = move |_: &str| {
                _ = wait.recv();
                0
            };
            assert_eq!(look(r"\\off\share", Duration::ZERO, &BUSY, probe, move |err| _ = tx.send(err)), Look::Later, "{k}");
            stuck.push(go);
        }
        // full: down at once, nothing asked (it would answer Now)
        assert_eq!(look(r"\\nas\share", long, &BUSY, |_| 0, |_| ()), Look::Down);
        drop(stuck); // they all end, and give their places back
        for _ in 0..LOOK_MAX {
            assert_eq!(rx.recv_timeout(long), Ok(0));
        }
        assert_eq!(BUSY.load(Ordering::Acquire), 0);
        assert_eq!(look(r"\\nas\share", long, &BUSY, |_| 0, |_| ()), Look::Now);
    }
}
