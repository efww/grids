use crate::*;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};

// ---------- Ctrl+Alt+G: another app's Open / Save dialog jumps to a folder open in Grids ----------
// The chord is registered only while such a dialog is in front (a foreground WinEvent hook says when),
// so everywhere else Ctrl+Alt+G stays with its app. Off in the View menu: no hook, no hotkey.
// Navigation types the folder into the dialog's file name box and presses Enter: the only way both the
// old and the new (IFileDialog) dialogs move and stay open. WM_SETTEXT alone leaves their state stale.
// In an Open dialog the menu also offers the one file selected in the active pane: its path goes into the box,
// without Enter, so the user looks at it and presses Open.

pub(crate) const DLG_HOTKEY_ID: i32 = 2; // 1 is Win+Alt+E
const FILENAME_ID: i32 = 0x47C; // cmb13: the new dialog's file name combo (its Edit has the same id)
const EDT1_ID: i32 = 0x480; // edt1: older dialogs
const SAVE_NAME_ID: i32 = 0x3E9; // the Save dialog's file name Edit, in an id-less ComboBox in a FloatNotifySink
pub(crate) const TIMER_DLG_RETRY: usize = 1141; // timers on main (numbers from this feature's id range)
pub(crate) const TIMER_DLG_RESTORE: usize = 1142;
const RETRIES: u8 = 5; // a dialog just shown may not have its file name box yet: look again a few times
const RESTORE_TICKS: u8 = 12;
const RESTORE_WAITS: u8 = 40; // looks the busy dialog didn't answer (one a second): it may take ~40 s to reach a slow share
const TICK_MS: u32 = 150;
const WAIT_MS: u32 = 1000;
const SEND_MS: u32 = 200; // how long Grids waits on the dialog's thread for one message

#[derive(Default)]
struct Watch {
    hook: HWINEVENTHOOK,
    live: bool,     // hotkey registered on main
    retries: u8,
    seen: HWND,     // the window the last foreground event named: GetForegroundWindow may not say so yet
    restore: Option<(HWND, String, String, u8, u8)>, // dialog, name to put back, folder typed, ticks left, waits left
}

thread_local! {
    static WATCH: RefCell<Watch> = RefCell::new(Watch::default());
}

fn with<R>(f: impl FnOnce(&mut Watch) -> R) -> R {
    WATCH.with(|w| f(&mut w.borrow_mut()))
}

/// A #32770 with a file name box, in another process (Grids' own dialogs and message boxes don't count).
pub(crate) fn looks_like_file_dialog(class: &str, self_pid: u32, pid: u32, has_name_box: bool) -> bool {
    class == "#32770" && pid != 0 && pid != self_pid && has_name_box
}

/// How good a file name box this control is (lower is better), from its class, id, parent's and grandparent's class.
/// The Save dialog's id 1001 alone means nothing (its address bar toolbar has it too), so there its place counts.
pub(crate) fn name_box_rank(class: &str, id: i32, parent: &str, grand: &str) -> Option<u8> {
    match (class, id) {
        ("Edit", FILENAME_ID | EDT1_ID) => Some(0),
        ("Edit", SAVE_NAME_ID) if parent == "ComboBox" && grand == "FloatNotifySink" => Some(1),
        (_, FILENAME_ID | EDT1_ID) => Some(2), // its combo when no Edit carries the id
        _ => None,
    }
}

/// What gets typed: backslashes, no trailing one except on a drive root.
pub(crate) fn jump_text(path: &str) -> String {
    let s = path.trim().replace('/', "\\");
    let t = s.trim_end_matches('\\');
    if t.len() == 2 && t.ends_with(':') {
        format!("{t}\\")
    } else {
        t.to_string()
    }
}

/// A typed name or filter goes back into the box afterwards; empty or a folder path does not.
pub(crate) fn should_restore(prev: &str) -> bool {
    let t = prev.trim();
    !t.is_empty() && !is_fs(t)
}

/// One look at the file name box after the jump: (put the name back now, (ticks, waits) left to look again with).
/// `now` None: the dialog didn't answer (still moving to a slow folder). That look costs a wait, not a tick.
/// The name goes back while the box is empty or still holds the folder; anything else the user typed ends it.
pub(crate) fn restore_step(now: Option<&str>, prev: &str, folder: &str, left: u8, waits: u8) -> (bool, Option<(u8, u8)>) {
    let Some(now) = now else {
        return (false, (waits > 1).then(|| (left, waits - 1)));
    };
    let ours = now.trim().is_empty() || jump_text(now).eq_ignore_ascii_case(folder);
    let next = ((now == prev || ours) && left > 1).then(|| (left - 1, waits));
    (now != prev && ours, next)
}

/// (pane, folder) for the menu: active pane first, then the rest in order; shell places skipped, each folder once.
pub(crate) fn jump_list(paths: &[String], active: usize) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let order = std::iter::once(active).chain((0..paths.len()).filter(|&k| k != active));
    for k in order.filter(|&k| k < paths.len()) {
        let p = jump_text(&paths[k]);
        if is_fs(&p) && !out.iter().any(|(_, q)| q.eq_ignore_ascii_case(&p)) {
            out.push((k, p));
        }
    }
    out
}

/// The selection the menu offers as a file: exactly one item, not a folder (a ZIP counts as a file).
pub(crate) fn one_file(count: u32, attr: u32) -> bool {
    count == 1 && !real_folder(attr)
}

/// Not the new Save dialog's box (name_box_rank 1): saving over the selected file is not what this is for.
pub(crate) fn takes_file(rank: u8) -> bool {
    rank != 1
}

/// What goes into the file name box for a file: its whole path in quotes.
pub(crate) fn fill_text(path: &str) -> String {
    format!("\"{path}\"")
}

pub(crate) fn fill_label(path: &str, ko: bool) -> String {
    let what = if ko { "Grids에서 선택한 파일 넣기(&F)" } else { "Fill in the &file selected in Grids" };
    format!("{what}: {}", mid_cut(&short_name(path), 60).replace('&', "&&"))
}

/// "Pane &2   docs<TAB>C:\work\docs" ('&' in names doubled so it isn't a mnemonic)
pub(crate) fn jump_label(k: usize, path: &str) -> String {
    let full: String = path.chars().take(120).collect();
    let more = if path.chars().count() > 120 { "…" } else { "" };
    format!("{} &{}   {}\t{full}{more}", tr("Pane", "패널"), k + 1, short_name(path)).replace('&', "&&").replacen("&&", "&", 1)
}

unsafe fn class_of(h: HWND) -> String {
    let mut b = [0u16; 64];
    let n = GetClassNameW(h, &mut b);
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

// Every message to the dialog has a time limit: its thread may be stuck moving to a slow (network) folder, and a
// plain SendMessageW would hold Grids' UI thread, every pane included, until it is done. None: no answer in time.
// No SMTO_BLOCK: while waiting, messages sent to us still get through (the dialog's thread may be joined to ours).
unsafe fn send_timeout(h: HWND, msg: u32, wp: usize, lp: isize) -> Option<isize> {
    let mut out = 0usize;
    let ok = SendMessageTimeoutW(h, msg, WPARAM(wp), LPARAM(lp), SMTO_ABORTIFHUNG, SEND_MS, Some(&mut out));
    (ok.0 != 0).then_some(out as isize)
}

// Right after send_timeout gave None: the dialog belongs to an app run as administrator and UIPI turned the
// message away at once. It isn't hung: go on as before the time limits (the message just has no effect).
unsafe fn refused() -> bool {
    GetLastError() == ERROR_ACCESS_DENIED
}

// WM_GETTEXT, not GetWindowTextW: that one gives another process' edit box its caption, not what is typed in it.
// The box is always in another process, so the system copies into our buffer only if the answer comes in time.
unsafe fn text_of(h: HWND) -> Option<String> {
    // another process answers: a path box never holds more than this, whatever it claims
    let n = (send_timeout(h, WM_GETTEXTLENGTH, 0, 0)?.max(0) as usize).min(32 * 1024);
    let mut b = vec![0u16; n + 1];
    let got = send_timeout(h, WM_GETTEXT, b.len(), b.as_mut_ptr() as isize)?.max(0) as usize;
    Some(String::from_utf16_lossy(&b[..got.min(n)]))
}

unsafe extern "system" fn each_child(h: HWND, lp: LPARAM) -> BOOL {
    (*(lp.0 as *mut Vec<HWND>)).push(h);
    TRUE
}

unsafe fn children(h: HWND) -> Vec<HWND> {
    let mut v: Vec<HWND> = Vec::new();
    _ = EnumChildWindows(Some(h), Some(each_child), LPARAM(&mut v as *mut _ as isize));
    v
}

/// The file name box: the Open dialog's Edit, the Save dialog's, or an older dialog's.
unsafe fn name_box(dlg: HWND) -> Option<HWND> {
    ranked_box(dlg).map(|(_, c)| c)
}

unsafe fn ranked_box(dlg: HWND) -> Option<(u8, HWND)> {
    let up = |c: HWND| GetParent(c).map(|p| class_of(p)).unwrap_or_default();
    let grand = |c: HWND| GetParent(c).ok().and_then(|p| GetParent(p).ok()).map(|g| class_of(g)).unwrap_or_default();
    children(dlg)
        .into_iter()
        .filter_map(|c| name_box_rank(&class_of(c), GetDlgCtrlID(c), &up(c), &grand(c)).map(|r| (r, c)))
        .min_by_key(|&(r, _)| r)
}

unsafe fn file_dialog(h: HWND) -> Option<HWND> {
    if h.is_invalid() {
        return None;
    }
    let mut pid = 0;
    GetWindowThreadProcessId(h, Some(&mut pid));
    let class = class_of(h);
    (class == "#32770" && looks_like_file_dialog(&class, GetCurrentProcessId(), pid, name_box(h).is_some())).then_some(h)
}

/// What Ctrl+Alt+G (AltGr+G) types on this keyboard layout: Some(']') on Czech, Hungarian, Croatian …, Some(empty)
/// for a dead key, None where it types nothing (US, Korean, German …) or the layout is unknown.
pub(crate) unsafe fn altgr_g(layout: HKL) -> Option<Vec<u16>> {
    if layout.is_invalid() {
        return None;
    }
    let mut keys = [0u8; 256];
    for vk in [VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RMENU] {
        keys[vk.0 as usize] = 0x80;
    }
    let mut out = [0u16; 8];
    let scan = MapVirtualKeyExW(VK_G.0 as u32, MAPVK_VK_TO_VSC, Some(layout));
    // 0x4: leave the keyboard state (a pending dead key) as it is (Windows 10 1607 and later)
    let n = ToUnicodeEx(VK_G.0 as u32, scan, &keys, &mut out, 0x4, Some(layout));
    match n {
        n if n < 0 => Some(Vec::new()),
        0 => None,
        n => {
            let got = &out[..(n as usize).min(out.len())];
            got.iter().all(|&u| u >= 0x20 && u != 0x7F).then(|| got.to_vec())
        }
    }
}

/// The keyboard layout the dialog's thread types with now (0 when that can't be told).
unsafe fn dialog_layout(h: HWND) -> HKL {
    let tid = if h.is_invalid() { 0 } else { GetWindowThreadProcessId(h, None) };
    if tid == 0 { HKL::default() } else { GetKeyboardLayout(tid) }
}

/// An Explorer window (the desktop is Progman / WorkerW, not this).
unsafe fn explorer_window(h: HWND) -> bool {
    !h.is_invalid() && class_of(h) == "CabinetWClass"
}

/// Hotkey on while a foreign file dialog (or, with explorer_grab, an Explorer window) is in front, off otherwise.
unsafe fn sync() {
    let fg = GetForegroundWindow();
    let (main, on, grab) = app(|a| (a.main, a.s.dlgjump, a.s.explorer_grab));
    let is_dlg = on && file_dialog(fg).is_some();
    // Windows sends AltGr as Ctrl+Alt: where AltGr+G types a character the key stays with the dialog.
    // Switching to such a layout with the dialog open is caught in on_hotkey; switching away from one
    // leaves the key free until a dialog next comes to the front.
    let want = (is_dlg || grab && explorer_window(fg)) && altgr_g(dialog_layout(fg)).is_none();
    let live = with(|w| w.live);
    if want && !live {
        let ok = RegisterHotKey(Some(main), DLG_HOTKEY_ID, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'G' as u32).is_ok();
        with(|w| w.live = ok);
    } else if !want && live {
        _ = UnregisterHotKey(Some(main), DLG_HOTKEY_ID);
        with(|w| w.live = false);
    }
    // a #32770 of another app that has no file name box yet: maybe it is still being built, or the event
    // named it before the foreground caught up (a dialog opened from a console window does that)
    let seen = with(|w| w.seen);
    if on && !is_dlg && (class_of(fg) == "#32770" || class_of(seen) == "#32770") && with(|w| w.retries > 0) {
        with(|w| w.retries -= 1);
        SetTimer(Some(main), TIMER_DLG_RETRY, 200, None);
    }
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
    with(|w| (w.retries, w.seen) = (RETRIES, h));
    sync();
}

/// Startup and the View menu: hook + hotkey follow the setting.
pub(crate) unsafe fn enable(on: bool) {
    let hook = with(|w| w.hook);
    if on && hook.is_invalid() {
        let hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
        with(|w| (w.hook, w.retries) = (hook, RETRIES));
    } else if !on && !hook.is_invalid() {
        _ = UnhookWinEvent(hook);
        with(|w| w.hook = HWINEVENTHOOK::default());
    }
    sync();
}

/// Main is going away: the hotkey is registered on it and the hook would outlive it.
pub(crate) unsafe fn shutdown() {
    let w = with(std::mem::take);
    if !w.hook.is_invalid() {
        _ = UnhookWinEvent(w.hook);
    }
    if w.live {
        _ = UnregisterHotKey(Some(app(|a| a.main)), DLG_HOTKEY_ID);
    }
}

pub(crate) unsafe fn on_timer(id: usize) {
    let main = app(|a| a.main);
    _ = KillTimer(Some(main), id);
    if id == TIMER_DLG_RETRY {
        sync();
    } else if id == TIMER_DLG_RESTORE {
        restore_tick(main);
    }
}

pub(crate) unsafe fn on_hotkey() {
    let fg = GetForegroundWindow();
    let (list, on, grab) = app(|a| (jump_list(&a.s.paths[..a.s.panes()], a.s.active), a.s.dlgjump, a.s.explorer_grab));
    // the layout was switched (Win+Space) with the dialog open and AltGr+G now types a character: no menu,
    // and sync() lets the key go so the next press reaches the dialog
    let types = altgr_g(dialog_layout(fg)).is_some();
    if grab && !types && explorer_window(fg) {
        grab_explorer(fg);
    } else if let (true, Some(dlg), false) = (on, file_dialog(fg), types) {
        let file = ranked_box(dlg).filter(|b| takes_file(b.0)).and_then(|_| picked_file(app(|a| a.s.active)));
        match pick(dlg, file, &list) {
            Some(Target::Folder(path)) => go(dlg, &path),
            Some(Target::File(path)) => fill(dlg, &path),
            None => {}
        }
    }
    sync();
}

// Pane i's selection when it is one file. Asks the view, so outside app(); the disk isn't read.
unsafe fn picked_file(i: usize) -> Option<String> {
    let arr = view_of::<IFolderView2>(i)?.GetSelection(false).ok()?;
    let attr = arr.GetItemAt(0).ok()?.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).ok()?;
    if !one_file(arr.GetCount().ok()?, attr.0) {
        return None;
    }
    sel_paths(Some(&arr)).ok()?.pop()
}

/// Of the shell windows' tabs, as (in the window in front, the tab in front): the one to take and whether the
/// window may close (it has no other tab). None unless exactly one tab of that window is the one in front.
pub(crate) fn grab_pick(tabs: &[(bool, bool)]) -> Option<(usize, bool)> {
    let mut front = tabs.iter().enumerate().filter(|(_, &(mine, top))| mine && top).map(|(k, _)| k);
    let k = front.next().filter(|_| front.next().is_none())?;
    Some((k, tabs.iter().filter(|t| t.0).count() == 1))
}

/// The status line after a move: closed, or left open for its other tabs.
pub(crate) fn grab_note(pane: usize, closed: bool, ko: bool) -> String {
    match (closed, ko) {
        (true, false) => format!("Explorer window moved to pane {}", pane + 1),
        (true, true) => format!("탐색기 창을 패널 {}로 옮김", pane + 1),
        (false, false) => format!("Explorer tab moved to pane {} · the window stays for its other tabs", pane + 1),
        (false, true) => format!("탐색기 탭을 패널 {}로 옮김 · 다른 탭이 있어 창은 그대로 둠", pane + 1),
    }
}

// The window's Windows 11 tabs, each a ShellTabWindowClass child (0 on a window without them).
unsafe fn shell_tabs(fg: HWND) -> usize {
    let (mut n, mut h) = (0, None);
    while let Ok(t) = FindWindowExW(Some(fg), h, w!("ShellTabWindowClass"), PCWSTR::null()) {
        (n, h) = (n + 1, Some(t));
    }
    n
}

static GRABBING: AtomicBool = AtomicBool::new(false);

// Ctrl+Alt+G in an Explorer window: its folder (and the one selected item) opens in the active pane, then the
// window closes. Calls into explorer.exe pump messages, so they stay outside app() and a second press waits.
unsafe fn grab_explorer(fg: HWND) {
    if GRABBING.swap(true, Ordering::Relaxed) {
        return;
    }
    // Windows 11 tabs share the window; the tab in front is its first ShellTabWindowClass child
    let top = FindWindowExW(Some(fg), None, w!("ShellTabWindowClass"), PCWSTR::null()).unwrap_or_default();
    let mut tabs = Vec::new();
    if let Ok(wins) = CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) {
        for i in 0..wins.Count().unwrap_or(0) {
            let sb = wins.Item(&VARIANT::from(i)).and_then(|d| d.cast::<IServiceProvider>()?.QueryService::<IShellBrowser>(&SID_STopLevelBrowser));
            let Ok(sb) = sb else { continue };
            let Ok(h) = sb.GetWindow() else { continue };
            tabs.push((sb, GetAncestor(h, GA_ROOT) == fg, h == top || h == fg));
        }
    }
    let flags: Vec<(bool, bool)> = tabs.iter().map(|t| (t.1, t.2)).collect();
    let read = |sb: &IShellBrowser| -> Result<(String, Option<String>)> {
        let fv = sb.QueryActiveShellView()?.cast::<IFolderView>()?;
        let it = fv.GetFolder::<IShellItem>()?;
        let dir = it.GetDisplayName(SIGDN_FILESYSPATH).or_else(|_| it.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING))?;
        // only one selected item can be picked again in the pane (select_quiet); none or several: just the folder
        let name = (fv.ItemCount(SVGIO_SELECTION).unwrap_or(0) == 1)
            .then(|| fv.Items::<IShellItemArray>(SVGIO_SELECTION).and_then(|a| a.GetItemAt(0)?.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)).ok())
            .flatten();
        Ok((pwstr(dir), name.map(|p| pwstr(p))))
    };
    match grab_pick(&flags) {
        None => {
            _ = MessageBeep(MB_ICONWARNING);
            warn_note(tr("Can't tell which Explorer tab is in front: nothing moved", "앞에 있는 탐색기 탭을 알 수 없어 옮기지 않음").into(), 4);
        }
        Some((k, close)) => match read(&tabs[k].0) {
            Err(_) => {
                _ = MessageBeep(MB_ICONWARNING);
                warn_note(tr("This Explorer view isn't a folder: it can't move to Grids", "이 탐색기 보기는 폴더가 아니라 옮길 수 없음").into(), 4);
            }
            Ok((dir, name)) => {
                drop(tabs); // the shell's objects let go before the window is asked to close
                let (main, i) = app(|a| (a.main, a.s.active));
                bring_front(main);
                // a save / delete box is up in Grids: the pane behind it doesn't move and the window stays
                if !IsWindowEnabled(main).as_bool() {
                    _ = MessageBeep(MB_ICONWARNING);
                    warn_note(tr("Grids has a box open: close it, then try again", "Grids에 열린 창이 있어 옮기지 않음: 닫고 다시 누르세요").into(), 4);
                // a place a pane can't open (Control Panel, a search) says so itself and the window stays
                } else if show_in_pane(i, dir, name) {
                    // tabs whose shell didn't answer were skipped above: count the window's own tabs too
                    let close = close && shell_tabs(fg) <= 1;
                    if close {
                        _ = PostMessageW(Some(fg), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                    set_note(grab_note(i, close, KO.load(Ordering::Relaxed)));
                }
            }
        },
    }
    GRABBING.store(false, Ordering::Relaxed);
}

enum Target {
    Folder(String),
    File(String),
}

unsafe fn pick(dlg: HWND, file: Option<String>, list: &[(usize, String)]) -> Option<Target> {
    if file.is_none() && list.is_empty() {
        return None;
    }
    let mut r = RECT::default();
    _ = GetWindowRect(dlg, &mut r);
    let dpi = GetDpiForWindow(dlg).max(96) as i32;
    let (x, y) = (r.left + 16 * dpi / 96, r.top + 48 * dpi / 96);
    let menu = CreatePopupMenu().ok()?;
    if let Some(f) = &file {
        _ = AppendMenuW(menu, MF_STRING, list.len() + 1, &HSTRING::from(fill_label(f, KO.load(Ordering::Relaxed))));
    }
    if !list.is_empty() {
        if file.is_some() {
            _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(tr("Go to a folder open in Grids:", "Grids에 열린 폴더로 이동:")));
        _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    }
    for (n, (k, p)) in list.iter().enumerate() {
        _ = AppendMenuW(menu, MF_STRING, n + 1, &HSTRING::from(jump_label(*k, p)));
    }
    // A tiny window of ours owns the menu: the hotkey lets it take the foreground (the menu needs that for
    // its keys) without bringing the Grids window over the dialog. The menu's dark/light follows Grids' theme.
    let host = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, w!("STATIC"), PCWSTR::null(), WS_POPUP, x, y, 1, 1, None, None, None, None).ok();
    let got = host.map(|host| {
        _ = ShowWindow(host, SW_SHOW);
        _ = SetForegroundWindow(host);
        let n = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_LEFTALIGN | TPM_TOPALIGN, x, y, None, host, None).0;
        _ = DestroyWindow(host);
        n
    });
    _ = DestroyMenu(menu);
    let k = (got.unwrap_or(0) as usize).checked_sub(1)?;
    match list.get(k) {
        Some((_, p)) => Some(Target::Folder(p.clone())),
        None => file.map(Target::File),
    }
}

fn key(vk: u16, unit: u16, up: bool) -> INPUT {
    let mut f = if vk == 0 { KEYEVENTF_UNICODE } else { KEYBD_EVENT_FLAGS(0) };
    if up {
        f |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: unit, dwFlags: f, time: 0, dwExtraInfo: 0 } },
    }
}

/// Folder typed into the file name box + Enter: the dialog moves and stays open; the name typed before comes back.
unsafe fn go(dlg: HWND, path: &str) {
    let Some(edit) = name_box(dlg).filter(|_| IsWindow(Some(dlg)).as_bool()) else { return };
    // Is the dialog answering at all? Asked first: AttachThreadInput and SetFocus wait on its thread without a limit.
    // Not answering (still moving to a slow folder, or hung): nothing joined, focused or typed; the user can retry.
    let alive = send_timeout(dlg, WM_NULL, 0, 0).is_some() || refused();
    let prev = if alive { text_of(edit).or_else(|| refused().then(String::new)) } else { None };
    let Some(prev) = prev else {
        fail(Fail::DlgBusy, "");
        return;
    };
    let text = jump_text(path);
    let (me, them) = (GetCurrentThreadId(), GetWindowThreadProcessId(dlg, None));
    let joined = AttachThreadInput(me, them, true).as_bool(); // SetFocus across threads needs the joined input
    _ = SetForegroundWindow(dlg);
    _ = SetFocus(Some(edit));
    let ok = GetForegroundWindow() == dlg;
    // the box not selectable in time: typing would add the folder to the name instead of replacing it
    let busy = ok && send_timeout(edit, EM_SETSEL, 0, -1).is_none() && !refused();
    if ok && !busy {
        let keys: Vec<INPUT> = text.encode_utf16().flat_map(|u| [key(0, u, false), key(0, u, true)]).collect();
        SendInput(&keys, size_of::<INPUT>() as i32);
        std::thread::sleep(Duration::from_millis(60)); // the characters first, then Enter
        SendInput(&[key(VK_RETURN.0, 0, false), key(VK_RETURN.0, 0, true)], size_of::<INPUT>() as i32);
    }
    if joined {
        _ = AttachThreadInput(me, them, false);
    }
    if busy {
        fail(Fail::DlgBusy, "");
    } else if !ok {
        _ = MessageBeep(MB_ICONWARNING); // nothing typed anywhere else
    } else if should_restore(&prev) {
        with(|w| w.restore = Some((dlg, prev, text, RESTORE_TICKS, RESTORE_WAITS)));
        SetTimer(Some(app(|a| a.main)), TIMER_DLG_RESTORE, TICK_MS, None);
    }
}

/// The file's path into the file name box, no Enter: the user checks it and presses Open.
unsafe fn fill(dlg: HWND, path: &str) {
    let Some(edit) = name_box(dlg).filter(|_| IsWindow(Some(dlg)).as_bool()) else { return };
    let text = HSTRING::from(fill_text(path));
    // asked first, as in go: joining and focusing wait on the dialog's thread without a limit
    if send_timeout(dlg, WM_NULL, 0, 0).is_none() || send_timeout(edit, WM_SETTEXT, 0, text.as_ptr() as isize).is_none() {
        if refused() {
            _ = MessageBeep(MB_ICONWARNING); // an administrator's app: Windows lets nothing in
        } else {
            fail(Fail::DlgBusy, "");
        }
        return;
    }
    // focus in the box, or Enter would open what is selected in the dialog's list
    let (me, them) = (GetCurrentThreadId(), GetWindowThreadProcessId(dlg, None));
    let joined = AttachThreadInput(me, them, true).as_bool();
    _ = SetForegroundWindow(dlg);
    _ = SetFocus(Some(edit));
    // the caret to the end, so a long path shows the file's name
    _ = send_timeout(edit, EM_SETSEL, 0, -1);
    _ = send_timeout(edit, EM_SCROLLCARET, 0, 0);
    let ok = GetForegroundWindow() == dlg;
    if joined {
        _ = AttachThreadInput(me, them, false);
    }
    if !ok {
        _ = MessageBeep(MB_ICONWARNING);
    }
}

// The dialog clears the box (or leaves the folder in it) once it has moved: put the name back, for a while,
// unless the user has typed something else since. While it is busy moving, look again about once a second.
unsafe fn restore_tick(main: HWND) {
    let Some((dlg, prev, folder, left, waits)) = with(|w| w.restore.take()) else { return };
    let Some(edit) = name_box(dlg).filter(|_| IsWindow(Some(dlg)).as_bool()) else { return };
    let now = text_of(edit);
    let (put, next) = restore_step(now.as_deref(), &prev, &folder, left, waits);
    if put {
        // WM_SETTEXT: SetWindowTextW can't set another process' control. Not answered in time, it still arrives
        // later; it isn't sent again: the next look decides, so whatever the user types meanwhile stays.
        let w = HSTRING::from(&prev);
        _ = send_timeout(edit, WM_SETTEXT, 0, w.as_ptr() as isize);
    }
    if let Some((left, waits)) = next {
        with(|w| w.restore = Some((dlg, prev, folder, left, waits)));
        SetTimer(Some(main), TIMER_DLG_RESTORE, if now.is_some() { TICK_MS } else { WAIT_MS }, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_detection() {
        assert!(looks_like_file_dialog("#32770", 4, 9, true));
        assert!(!looks_like_file_dialog("#32770", 4, 4, true)); // Grids' own
        assert!(!looks_like_file_dialog("#32770", 4, 9, false)); // a message box
        assert!(!looks_like_file_dialog("Notepad", 4, 9, true));
        assert!(!looks_like_file_dialog("#32770", 4, 0, true));
        // as Windows 11 builds them (seen on win): Open, Save, and look-alikes that are not the name box
        assert_eq!(name_box_rank("Edit", 0x47C, "ComboBox", "ComboBoxEx32"), Some(0));
        assert_eq!(name_box_rank("ComboBox", 0x47C, "ComboBoxEx32", "#32770"), Some(2));
        assert_eq!(name_box_rank("Edit", 0x480, "#32770", ""), Some(0));
        assert_eq!(name_box_rank("Edit", 0x3E9, "ComboBox", "FloatNotifySink"), Some(1));
        assert_eq!(name_box_rank("ToolbarWindow32", 0x3E9, "Breadcrumb Parent", "msctls_progress32"), None);
        assert_eq!(name_box_rank("Edit", 0x3E9, "#32770", ""), None);
        assert_eq!(name_box_rank("Edit", 0xA205, "ComboBox", "ComboBoxEx32"), None); // the address bar
        assert_ne!(DLG_HOTKEY_ID, HOTKEY_ID);
    }

    #[test]
    fn typed_text_and_restore() {
        assert_eq!(jump_text(r"C:\work\a\"), r"C:\work\a");
        assert_eq!(jump_text("C:/work/b/"), r"C:\work\b");
        assert_eq!(jump_text(r"C:\"), r"C:\");
        assert_eq!(jump_text("D:"), r"D:\");
        assert_eq!(jump_text(r"\\srv\share\"), r"\\srv\share");
        assert!(should_restore("notes.txt") && should_restore("*.txt"));
        assert!(!should_restore("  ") && !should_restore(r"C:\work") && !should_restore(r"\\srv\share"));
    }

    #[test]
    fn file_fill() {
        assert_eq!(fill_text(r"C:\a b\보고서 1.pdf"), "\"C:\\a b\\보고서 1.pdf\"");
        assert_eq!(fill_text(r"\\nas\share\x.txt"), "\"\\\\nas\\share\\x.txt\"");
        assert_eq!(fill_label(r"C:\d\A & B.pdf", false), "Fill in the &file selected in Grids: A && B.pdf");
        assert_eq!(fill_label(r"C:\d\보고서.pdf", true), "Grids에서 선택한 파일 넣기(&F): 보고서.pdf");
        let (dir, zip) = (SFGAO_FOLDER.0, SFGAO_FOLDER.0 | SFGAO_STREAM.0);
        assert!(one_file(1, SFGAO_STREAM.0) && one_file(1, zip));
        assert!(!one_file(1, dir) && !one_file(2, SFGAO_STREAM.0) && !one_file(0, 0));
        // the Open dialog's box takes a file, the Save dialog's doesn't
        assert!(takes_file(name_box_rank("Edit", 0x47C, "ComboBox", "ComboBoxEx32").unwrap()));
        assert!(!takes_file(name_box_rank("Edit", 0x3E9, "ComboBox", "FloatNotifySink").unwrap()));
    }

    #[test]
    fn restore_steps() {
        let (prev, folder) = ("notes.txt", r"\\nas\share");
        // the dialog answered: cleared, or the folder still in the box → the name goes back, a tick used
        assert_eq!(restore_step(Some(""), prev, folder, 12, 40), (true, Some((11, 40))));
        assert_eq!(restore_step(Some(r"\\NAS\share\"), prev, folder, 12, 40), (true, Some((11, 40))));
        assert_eq!(restore_step(Some(prev), prev, folder, 5, 40), (false, Some((4, 40))));
        assert_eq!(restore_step(Some(""), prev, folder, 1, 40), (true, None)); // last tick
        // no answer in time (moving to a slow share): ticks kept, one wait used; none left → give up
        assert_eq!(restore_step(None, prev, folder, 12, 40), (false, Some((12, 39))));
        assert_eq!(restore_step(None, prev, folder, 12, 1), (false, None));
        // the user typed something else meanwhile: leave it and stop
        assert_eq!(restore_step(Some("other.txt"), prev, folder, 12, 40), (false, None));
        assert_eq!(restore_step(Some("other.txt"), prev, folder, 12, 3), (false, None));
    }

    #[test]
    fn ini_setting() {
        assert!(Session::parse("side=300\n").dlgjump); // older ini: on
        assert!(!Session::parse("dialog_jump=0\n").dlgjump);
        for on in [false, true] {
            assert_eq!(Session::parse(&Session { dlgjump: on, ..Session::default() }.to_ini()).dlgjump, on);
        }
        // app-wide: no unsaved-layout dot, a loaded session doesn't change it
        let base = Session::default();
        assert!(!layout_differs(&Session { dlgjump: false, ..base.clone() }, &base));
        let mut cur = base.clone();
        cur.take_layout(&Session::parse("dialog_jump=0\n"));
        assert!(cur.dlgjump);
        // explorer_grab the same way, apart from dialog_jump
        assert!(Session::parse("dialog_jump=0\n").explorer_grab);
        assert!(!Session::parse("explorer_grab=0\n").explorer_grab && Session::parse("explorer_grab=0\n").dlgjump);
        for on in [false, true] {
            assert_eq!(Session::parse(&Session { explorer_grab: on, ..Session::default() }.to_ini()).explorer_grab, on);
        }
        cur.take_layout(&Session::parse("explorer_grab=0\n"));
        assert!(cur.explorer_grab);
    }

    #[test]
    fn explorer_grab_pick() {
        // (in the window in front, the tab in front)
        assert_eq!(grab_pick(&[(false, false), (true, true)]), Some((1, true))); // its only tab: the window closes
        assert_eq!(grab_pick(&[(true, false), (false, true), (true, true)]), Some((2, false))); // other tabs: it stays
        assert_eq!(grab_pick(&[(true, false), (true, false)]), None); // no tab known to be in front
        assert_eq!(grab_pick(&[(true, true), (true, true)]), None); // two: can't tell
        assert_eq!(grab_pick(&[(false, true)]), None); // another window's
        assert_eq!(grab_pick(&[]), None);
        for closed in [true, false] {
            let (en, ko) = (grab_note(1, closed, false), grab_note(1, closed, true));
            assert!(en.contains("pane 2") && ko.contains("패널 2") && en != ko);
            assert_eq!(en.contains("stays"), ko.contains("그대로"));
        }
    }

    #[test]
    fn altgr_g_layouts() {
        unsafe {
            let installed = |extra: usize| {
                let mut v = vec![HKL::default(); GetKeyboardLayoutList(None).max(0) as usize + extra];
                let n = GetKeyboardLayoutList(Some(&mut v)).max(0) as usize;
                v.truncate(n);
                v
            };
            let before = installed(0);
            let cases = [("0000040E", Some(vec![']' as u16])), ("00000405", Some(vec![']' as u16])), ("00000409", None), ("00000412", None), ("00000407", None)];
            for (klid, want) in cases {
                let lang = u16::from_str_radix(&klid[4..], 16).unwrap();
                // a layout that can't be loaded may come back as the default one: only judge the one asked for
                let Ok(hkl) = LoadKeyboardLayoutW(&HSTRING::from(klid), KLF_NOTELLSHELL) else { continue };
                if (hkl.0 as usize & 0xFFFF) as u16 == lang {
                    assert_eq!(altgr_g(hkl), want, "{klid}");
                }
                if !before.contains(&hkl) {
                    _ = UnloadKeyboardLayout(hkl);
                }
            }
            assert_eq!(altgr_g(HKL::default()), None);
        }
    }

    #[test]
    fn menu_list_and_labels() {
        let p = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let paths = p(&[r"C:\a", r"D:\b\", THIS_PC, r"c:\A", "", r"\\srv\x"]);
        let want = vec![(1, r"D:\b".to_string()), (0, r"C:\a".into()), (5, r"\\srv\x".into())];
        assert_eq!(jump_list(&paths, 1), want);
        assert_eq!(jump_list(&paths, 9)[0], (0, r"C:\a".to_string())); // stale active: plain order
        assert!(jump_list(&p(&[THIS_PC, ""]), 0).is_empty());
        assert_eq!(jump_label(1, r"C:\A & B"), "Pane &2   A && B\tC:\\A && B");
    }
}
