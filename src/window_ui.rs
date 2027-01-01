use crate::*;
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Controls::{
    TTF_ABSOLUTE, TTF_TRACK, TTF_TRANSPARENT, TTM_GETBUBBLESIZE, TTM_GETTEXTW, TTM_SETMAXTIPWIDTH, TTM_TRACKACTIVATE, TTM_TRACKPOSITION,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI};

// ---------- window procs ----------

pub(crate) fn xy(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xffff) as i16 as i32, ((lp.0 >> 16) & 0xffff) as i16 as i32)
}

pub(crate) unsafe fn cursor_for(h: HWND) -> Option<Hit> {
    let mut pt = POINT::default();
    _ = GetCursorPos(&mut pt);
    _ = ScreenToClient(h, &mut pt);
    app(|a| hit(&geo(a), pt.x, pt.y))
}

// Marks the splitter under the mouse (paint_main); only the old and new lines are repainted.
pub(crate) unsafe fn gap_hover(h: HWND, d: Option<Hit>) {
    let (old, lines) = app(|a| {
        let old = std::mem::replace(&mut a.gap_hot, d);
        let g = geo(a);
        (old, [old, d].map(|k| k.and_then(|k| gap_line(&g, k, 2 * a.dpi / 96))))
    });
    if old == d {
        return;
    }
    for r in lines.iter().flatten() {
        _ = InvalidateRect(Some(h), Some(r), false);
    }
    if old.is_none() {
        let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
        _ = TrackMouseEvent(&mut t);
    }
}

// Grids or one of its own windows (a popup, a dialog, the preview) is the foreground window.
pub(crate) unsafe fn app_in_front() -> bool {
    let fg = GetForegroundWindow();
    if fg.0.is_null() {
        return false;
    }
    let mut pid = 0;
    GetWindowThreadProcessId(fg, Some(&mut pid));
    pid == GetCurrentProcessId()
}

// Window `h`, shown and not maximized: remembers its rect when that is not rcNormalPosition (snapped to a half or
// quarter, where rcNormalPosition is the size from before), so ini_now saves where it is, also once minimized.
pub(crate) unsafe fn note_arranged(h: HWND) {
    let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    let mut r = RECT::default();
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let arranged = if GetWindowPlacement(h, &mut wp).is_ok()
        && GetWindowRect(h, &mut r).is_ok()
        && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool()
    {
        let p = placed_rect(r, mi.rcMonitor, mi.rcWork);
        (p != wp.rcNormalPosition).then_some(p)
    } else {
        None
    };
    app(|a| a.arranged = arranged);
}

// ---------- F11: full screen (Windows Explorer's, a browser's; Raymond Chen's way) ----------
// The title bar and frame come off and the window fills its monitor's whole rect, so the taskbar steps aside too.
// The window from before (placement, style, maximized, snapped rect) is kept in a.full: ini_now saves that, WM_SIZE
// leaves was_max and arranged alone, and F11 again puts it all back. Not saved: the next start is a normal window.

// F11, the view menu item, and Alt+Space's Maximize / Restore while full screen. Minimized or hidden: nothing.
pub(crate) unsafe fn toggle_full(h: HWND) {
    if IsIconic(h).as_bool() || !IsWindowVisible(h).as_bool() {
        return;
    }
    match app(|a| a.full) {
        None => full_on(h),
        Some(f) => full_off(h, f),
    }
    apply_top(h);
}

unsafe fn full_on(h: HWND) {
    let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    if GetWindowPlacement(h, &mut wp).is_err() {
        return;
    }
    let max = IsZoomed(h).as_bool();
    if !max {
        note_arranged(h); // snapped to a half or quarter: that rect, put back on the way out
    }
    let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
    let busy = app(|a| {
        a.full = Some(FullSaved { wp, style: 0, was_max: max, arranged: if max { None } else { a.arranged } });
        std::mem::replace(&mut a.full_busy, true)
    });
    if max {
        // normal first, without the restore animation: kept maximized (WS_MAXIMIZE), it would not maximize again on
        // the way out
        let mut n = wp;
        (n.showCmd, n.flags) = (SW_SHOWNORMAL.0 as u32, WINDOWPLACEMENT_FLAGS(0));
        _ = SetWindowPlacement(h, &n);
    }
    let style = GetWindowLongW(h, GWL_STYLE);
    app(|a| {
        if let Some(f) = a.full.as_mut() {
            f.style = style;
        }
    });
    // no Maximize either (Win+↑, the taskbar's menu): WM_SYSCOMMAND puts the window back first
    _ = SetWindowLongW(h, GWL_STYLE, style & !(WS_CAPTION | WS_THICKFRAME | WS_MAXIMIZEBOX).0 as i32);
    app(|a| a.full_busy = busy);
    full_fit(h, mon, true);
}

unsafe fn full_off(h: HWND, f: FullSaved) {
    app(|a| (a.full, a.was_max, a.arranged) = (None, f.was_max, f.arranged));
    _ = SetWindowLongW(h, GWL_STYLE, f.style);
    // maximized again if it was (WM_SIZE says so), else at its restore rect
    _ = SetWindowPlacement(h, &f.wp);
    _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    // snapped: the rect it showed (rcNormalPosition is the size from before the snap)
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if let (false, Some(r)) = (f.was_max, f.arranged) {
        if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
            let (dx, dy) = (mi.rcWork.left - mi.rcMonitor.left, mi.rcWork.top - mi.rcMonitor.top);
            _ = SetWindowPos(h, None, r.left + dx, r.top + dy, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            note_arranged(h);
        }
    }
}

// Full screen: the window over monitor `mon`'s whole rect. `frame`: the style just changed, so its frame is measured
// again even when the rect is already right.
pub(crate) unsafe fn full_fit(h: HWND, mon: HMONITOR, frame: bool) {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if mon.is_invalid() || !GetMonitorInfoW(mon, &mut mi).as_bool() {
        return;
    }
    if !frame {
        full_follow(mon);
    }
    let (m, mut r) = (mi.rcMonitor, RECT::default());
    if !frame && GetWindowRect(h, &mut r).is_ok() && r == m {
        return;
    }
    let busy = app(|a| std::mem::replace(&mut a.full_busy, true));
    let flags = SWP_NOZORDER | SWP_NOACTIVATE | if frame { SWP_FRAMECHANGED } else { SET_WINDOW_POS_FLAGS(0) };
    _ = SetWindowPos(h, None, m.left, m.top, m.right - m.left, m.bottom - m.top, flags);
    app(|a| a.full_busy = busy);
}

// Full screen now on monitor `to` (Win+Shift+arrow, a scale change): the window from before taken there too, as
// full_move does, so F11 does not jump back to the old monitor and grids.ini doesn't keep the old one's place.
unsafe fn full_follow(to_m: HMONITOR) {
    let Some(n) = app(|a| a.full.as_ref().map(|f| f.wp.rcNormalPosition)) else {
        return;
    };
    let from_m = MonitorFromRect(&n, MONITOR_DEFAULTTONEAREST);
    if from_m == to_m {
        return;
    }
    if let (Some(from), Some(to)) = (mon_area(from_m), mon_area(to_m)) {
        app(|a| {
            if let Some(f) = a.full.as_mut() {
                f.wp.rcNormalPosition = normal_to_monitor(f.wp.rcNormalPosition, from, to);
                f.arranged = None; // a half or quarter snap of the old monitor
            }
        });
    }
}

// Win+Alt+E to the mouse's monitor while full screen: that monitor filled, position first so WM_DPICHANGED (full_fit)
// takes its scale there; the window from before goes along, so F11 there doesn't jump back to the old monitor.
unsafe fn full_move(main: HWND, from: MonArea, to: MonArea) {
    app(|a| {
        if let Some(f) = a.full.as_mut() {
            f.wp.rcNormalPosition = normal_to_monitor(f.wp.rcNormalPosition, from, to);
            f.arranged = None; // a half or quarter snap of the old monitor
        }
    });
    let busy = app(|a| std::mem::replace(&mut a.full_busy, true));
    _ = SetWindowPos(main, None, to.mon.left, to.mon.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    app(|a| a.full_busy = busy);
    full_fit(main, MonitorFromRect(&to.mon, MONITOR_DEFAULTTONEAREST), false);
}

// The invisible resize border a snapped window's rect has past the work area (about 7 px at 100%), at monitor `mon`'s
// DPI, for fit_saved. 0 when that DPI is unknown.
pub(crate) unsafe fn snap_slack(mon: HMONITOR) -> i32 {
    let Some(x) = mon_dpi(mon) else { return 0 };
    GetSystemMetricsForDpi(SM_CXSIZEFRAME, x) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, x)
}

/// Monitor `mon`'s DPI (its scale setting); None when Windows can't say.
pub(crate) unsafe fn mon_dpi(mon: HMONITOR) -> Option<u32> {
    let (mut x, mut y) = (0, 0);
    (GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_ok() && x != 0).then_some(x)
}

// ---------- View > Windows integration > Keep Grids on top of other windows ----------
// Dragging files into a browser or mail window: clicking it no longer hides Grids behind it. Resting while maximized or
// full screen, where it would cover every other app. Windows of this process that main doesn't own (a file's Properties,
// a worker's message box) would open behind a topmost Grids: while it is on top, they are put there too.

#[derive(Default)]
struct OnTop {
    main: HWND, // null while off or resting
    kept: bool, // another app (PowerToys) had main on top already: not taken down by us
    hooks: [HWINEVENTHOOK; 2],
    raised: Vec<HWND>, // this process' other windows put on top too: back down with Grids
}

thread_local! {
    static ON_TOP: RefCell<OnTop> = RefCell::new(OnTop::default());
}

pub(crate) fn top_now(on: bool, maximized: bool, full: bool) -> bool {
    on && !maximized && !full
}

unsafe fn is_topmost(h: HWND) -> bool {
    GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0
}

// False for a window gone since, or its handle now another app's.
unsafe fn is_ours(h: HWND) -> bool {
    let mut pid = 0;
    GetWindowThreadProcessId(h, Some(&mut pid));
    pid == GetCurrentProcessId()
}

// Every top-level window of this process, shown or not, the front one first.
unsafe fn our_windows() -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        if is_ours(h) {
            (*(lp.0 as *mut Vec<HWND>)).push(h);
        }
        TRUE
    }
    let mut open: Vec<HWND> = vec![];
    _ = EnumWindows(Some(each), LPARAM(&mut open as *mut _ as isize));
    open
}

// Main on top or not, as the switch, its size and full screen have it now. It sends main messages: never inside app().
unsafe fn apply_top(main: HWND) {
    let (on, full) = app(|a| (a.on_top, a.full.is_some()));
    let want = top_now(on, IsZoomed(main).as_bool(), full);
    if want == ON_TOP.with(|t| !t.borrow().main.is_invalid()) {
        return;
    }
    let kept = if want { is_topmost(main) } else { ON_TOP.with(|t| t.borrow().kept) };
    let mut raised = vec![];
    if want {
        // two hooks: one over both events would bring every event numbered between them
        let hook = |ev: u32| SetWinEventHook(ev, ev, None, Some(top_event), GetCurrentProcessId(), 0, WINEVENT_OUTOFCONTEXT);
        let hooks = [hook(EVENT_SYSTEM_FOREGROUND), hook(EVENT_OBJECT_SHOW)];
        ON_TOP.set(OnTop { main, kept, hooks, raised: vec![] });
    } else {
        raised = top_release();
    }
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    if !kept && is_topmost(main) != want {
        _ = SetWindowPos(main, Some(if want { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, flags);
    }
    // after main, so they stay in front of it
    for h in raised {
        if is_ours(h) {
            _ = SetWindowPos(h, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags | SWP_ASYNCWINDOWPOS);
        }
    }
    // the ones open already (taken down for a rest, or opened during it) would be left behind main; the front one last
    if want {
        for h in our_windows().into_iter().rev() {
            top_event(HWINEVENTHOOK::default(), 0, h, OBJID_WINDOW.0, 0, 0, 0);
        }
    }
}

// The hooks off (also in WM_DESTROY: they would outlive main); gives back the windows they had put on top.
unsafe fn top_release() -> Vec<HWND> {
    let t = ON_TOP.take();
    for hook in t.hooks {
        if !hook.is_invalid() {
            _ = UnhookWinEvent(hook);
        }
    }
    t.raised
}

// A window of this process came to the front, or was shown behind another app (a copy failing meanwhile). Cheapest
// tests first: every control shown comes by here.
unsafe extern "system" fn top_event(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    let main = ON_TOP.with(|t| t.borrow().main);
    if main.is_invalid() || obj != OBJID_WINDOW.0 || h.is_invalid() || h == main || GetAncestor(h, GA_ROOT) != h {
        return;
    }
    if !IsWindowVisible(h).as_bool() || is_topmost(h) || GetAncestor(h, GA_ROOTOWNER) == main {
        return;
    }
    ON_TOP.with(|t| {
        let raised = &mut t.borrow_mut().raised;
        raised.retain(|&w| w != h && is_ours(w));
        raised.push(h);
    });
    // may be another thread's window, busy or not: not waited for
    _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
}

// ---------- View > Windows integration > Hide Grids from screen sharing and captures ----------
// Windows leaves the window out of what other apps capture (a black box before Windows 10 2004). Set window by window:
// popup_chrome does Grids' popups before they show, the hook the rest (menus, tooltips, Properties, a copy's progress).

thread_local! {
    static CAPTURE_HOOK: Cell<HWINEVENTHOOK> = const { Cell::new(HWINEVENTHOOK(std::ptr::null_mut())) };
}

/// Takes a top-level window of this process out of captures, or puts it back; false when Windows refuses.
pub(crate) unsafe fn capture_out(h: HWND, on: bool) -> bool {
    SetWindowDisplayAffinity(h, if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }).is_ok()
}

// Main first: refused there, nothing changes and the status line says so. The title loses or gets back its folder now,
// not at the next status tick.
unsafe fn set_capture_hidden(main: HWND, on: bool) {
    if !capture_out(main, on) {
        warn(tr("Could not change whether screen sharing shows Grids", "화면 공유·캡처에서 숨기기를 바꾸지 못함").into());
        return;
    }
    let active = app(|a| {
        a.no_capture = on;
        a.s.active
    });
    title_now(main, active);
    capture_release();
    if on {
        // its own hook: the one for Keep Grids on top rests while maximized
        let hook = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(capture_event), GetCurrentProcessId(), 0, WINEVENT_OUTOFCONTEXT);
        CAPTURE_HOOK.set(hook);
    }
    for h in our_windows() {
        capture_out(h, on);
    }
}

// Also in WM_DESTROY, as top_release.
unsafe fn capture_release() {
    let hook = CAPTURE_HOOK.take();
    if !hook.is_invalid() {
        _ = UnhookWinEvent(hook);
    }
}

// A window of this process was shown. Cheapest tests first, as top_event.
unsafe extern "system" fn capture_event(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj == OBJID_WINDOW.0 && !h.is_invalid() && !CAPTURE_HOOK.get().is_invalid() && GetAncestor(h, GA_ROOT) == h {
        capture_out(h, true);
    }
}

// Same timer id: SetTimer only changes the interval (WM_DESTROY's KillTimer still ends it).
unsafe fn set_tick(h: HWND, ms: u32) {
    app(|a| a.tick_ms = ms);
    SetTimer(Some(h), TIMER_STATUS, ms, None);
}

// Shown again after the slow minimized ticks (WM_SIZE, WM_ACTIVATEAPP): back to every 0.3 seconds, and one tick right
// away so the status line, the Everything button and (Grids in front) the save dot are current. Posted, so it runs after
// relayout, restore_focus and quiet_size (its late panes' go_near). A resize drag's WM_SIZEs find it fast already.
unsafe fn tick_wake(h: HWND) {
    if app(|a| a.tick_ms == TICK_SLOW) {
        set_tick(h, TICK_FAST);
        _ = PostMessageW(Some(h), WM_TIMER, WPARAM(TIMER_STATUS), LPARAM(0));
    }
}

pub(crate) extern "system" fn main_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        // a drive's shell menu is open: its submenus are filled and drawn by the shell
        if let Some(r) = drive_menu_msg(msg, wp, lp) {
            return r;
        }
        match msg {
            // While the user drags the window edge, lay the panes out once at the end (same cost reason as splitters).
            WM_SIZE => {
                // F11's full screen: was_max and arranged keep the window from before it (toggle_full)
                let (sizing, full) = app(|a| {
                    if wp.0 as u32 != SIZE_MINIMIZED && a.full.is_none() {
                        a.was_max = wp.0 as u32 == SIZE_MAXIMIZED;
                    }
                    (a.sizing, a.full.is_some())
                });
                if wp.0 as u32 == SIZE_RESTORED && !full {
                    note_arranged(h); // snapped and minimized right away: ini_now still saves the snapped rect
                }
                if !sizing {
                    relayout();
                    redraw_all(); // maximize / restore
                    tour_place(); // its button moved with the window
                }
                // back from minimized: WM_ACTIVATE came while still minimized and left focus alone
                let f = GetFocus();
                if wp.0 as u32 != SIZE_MINIMIZED && !app(|a| a.focus_wait) && GetActiveWindow() == h && (f.is_invalid() || f == h) {
                    restore_focus();
                }
                quiet_size(h, wp.0 as u32); // first shown after a minimized sign-in start
                if wp.0 as u32 != SIZE_MINIMIZED {
                    copy_done_back(); // restored while another Grids window had the front: no WM_ACTIVATEAPP
                    tick_wake(h); // back from minimized: the status tick fast again, one right away
                    apply_top(h); // maximized: on top rests; back to a window: on top again
                }
                // last: was_max, the minimized save and quiet_size above need this WM_SIZE as it was
                if wp.0 as u32 == SIZE_MINIMIZED {
                    hide_if_min(h);
                }
            }
            WM_TRAY => tray_msg(h, wp, lp),
            WM_TIMER if wp.0 == TIMER_TRAY => tray_retry(h),
            WM_TIMER if wp.0 == TIMER_CTRL_HINT => ctrl_hint_tick(h),
            WM_TIMER if wp.0 == TIMER_TAB_CARD => tab_card_tick(h),
            WM_TIMER if wp.0 == TIMER_DBLUP => dblup_tick(h),
            WM_TIMER if wp.0 == TIMER_UNDEL => undel_tick(h),
            WM_DBL_PRESS => dbl_press(h),
            m if m != 0 && m == taskbar_msg() => taskbar_created(h),
            m if m != 0 && m == taskbar_button_msg() => taskbar_button_created(),
            // WA_ACTIVE (Alt+Tab, taskbar, a popup closing, a second grids.exe): focus back where it was.
            // WA_CLICKACTIVE: as before, so the click lands on what was under it (crumbs stay crumbs); TIMER_FOCUS
            // looks again once that click is handled.
            WM_ACTIVATE => {
                MENU_ARM.set(None); // an Alt+Tab's Alt: let go here or elsewhere, it opens no menu
                OWN_KEY.set(None); // nor runs the user's key it was pressed with
                let (state, min) = ((wp.0 & 0xffff) as u32, wp.0 >> 16 & 0xffff != 0);
                if state == WA_INACTIVE {
                    ctrl_hint_off(); // its Ctrl let go elsewhere never comes here
                    labels_off(); // Ctrl+;'s letters take keys only while Grids has them
                    tab_card_off(); // nor a tab's hover card
                    end_nudge(); // Alt+Tab mid Ctrl+Alt+arrow: that key release never comes here
                    keep_focus(h);
                    toolbar_away();
                } else if state == WA_ACTIVE && !min {
                    restore_focus();
                    return LRESULT(0);
                } else if state == WA_CLICKACTIVE && !min {
                    app(|a| a.focus_wait = true);
                    SetTimer(Some(h), TIMER_FOCUS, 10, None);
                }
                return DefWindowProcW(h, msg, wp, lp);
            }
            WM_MOUSEACTIVATE => {
                app(|a| a.click_nc = (lp.0 & 0xffff) as u32 != HTCLIENT);
                return DefWindowProcW(h, msg, wp, lp);
            }
            // minimizing may drop focus before WA_INACTIVE comes
            WM_SYSCOMMAND => {
                let cmd = wp.0 as u32 & 0xfff0;
                if cmd == SC_MINIMIZE {
                    keep_focus(h);
                }
                // F11's full screen (Alt+Space, the taskbar's Shift+right-click): no moving or sizing it; maximize or
                // restore first puts the window back as it was before F11 (minimized, a restore stays full screen)
                if app(|a| a.full.is_some()) {
                    match cmd {
                        SC_MOVE | SC_SIZE => return LRESULT(0),
                        SC_MAXIMIZE => toggle_said(ID_FULL, false, || toggle_full(h)),
                        SC_RESTORE if !IsIconic(h).as_bool() => {
                            toggle_said(ID_FULL, false, || toggle_full(h));
                            return LRESULT(0);
                        }
                        _ => {}
                    }
                }
                // Alt or F10 alone: no menu bar to enter, so no invisible system menu mode that eats the next key
                // (pre_translate opens the view menu instead). Alt+Space (lp ' ') still opens the window menu.
                if wp.0 as u32 & 0xfff0 == SC_KEYMENU && lp.0 == 0 {
                    return LRESULT(0);
                }
                return DefWindowProcW(h, msg, wp, lp);
            }
            // a list, edit, button or the sidebar took the click: nothing to do. Title bar: back where it was;
            // empty client space (crumb gaps, top bar, status line): the active list. Waits out drags and menus.
            WM_TIMER if wp.0 == TIMER_FOCUS => {
                if !GetCapture().is_invalid() || GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 {
                    return LRESULT(0);
                }
                _ = KillTimer(Some(h), TIMER_FOCUS);
                let nc = app(|a| {
                    a.focus_wait = false;
                    std::mem::take(&mut a.click_nc)
                });
                let f = GetFocus();
                if GetActiveWindow() == h && (f.is_invalid() || f == h) {
                    if nc {
                        restore_focus();
                    } else {
                        focus_view(app(|a| a.s.active));
                    }
                }
            }
            WM_ENTERSIZEMOVE => {
                app(|a| a.sizing = true);
                kids_cancel(); // its '›' is about to move
            }
            WM_EXITSIZEMOVE => {
                app(|a| a.sizing = false);
                if !IsIconic(h).as_bool() && !IsZoomed(h).as_bool() && app(|a| a.full.is_none()) {
                    note_arranged(h);
                }
                refresh_drives(); // one that came or went mid-resize
                refresh_clouds();
                refresh_wsl();
                refresh_net();
                devices_found(); // a phone found mid-resize
                relayout();
                redraw_all();
                tour_place();
            }
            WM_PAINT => paint_main(h),
            WM_ERASEBKGND => return LRESULT(1), // paint_main covers everything
            WM_DRAWITEM => {
                let d = &*(lp.0 as *const DRAWITEMSTRUCT);
                if d.CtlID == ID_STATUS as u32 {
                    draw_status(d);
                } else {
                    draw_button(d);
                }
                return LRESULT(1);
            }
            WM_TIMER if wp.0 == TIMER_TREE_SYNC => tree_sync_tick(h),
            WM_TIMER if wp.0 == TIMER_PANE_LOAD => pane_load_tick(h),
            WM_TIMER if wp.0 == TIMER_PANE_FX => pane_fx_tick(),
            WM_TIMER if wp.0 == TIMER_REVEAL => {
                _ = KillTimer(Some(h), TIMER_REVEAL);
                reveal_tree_selection();
                let left = app(|a| {
                    a.reveal_tries = a.reveal_tries.saturating_sub(1);
                    a.reveal_tries
                });
                if left > 0 {
                    SetTimer(Some(h), TIMER_REVEAL, if left == 2 { 330 } else { 550 }, None);
                }
            }
            // A drive came or went (any kind). Only queued: no disk calls while the system waits on the reply,
            // and TRUE grants a removal query.
            WM_DEVICECHANGE => {
                eject_watch_msg(h, wp, lp); // "Safely Remove" / Explorer's Eject asks about a drive a pane shows
                _ = PostMessageW(Some(h), WM_DRIVES, WPARAM(0), LPARAM(0));
                // a phone or camera has no drive letter: looked for once the notices stop for 700 ms, and again
                // 2.5 s on (an Android phone shows up only once File transfer is picked on it)
                if matches!(wp.0 as u32, DBT_DEVNODES_CHANGED | DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE) {
                    SetTimer(Some(h), TIMER_DEVICES, 700, None);
                    SetTimer(Some(h), TIMER_DEVICES_AGAIN, 2500, None);
                }
                return LRESULT(1);
            }
            WM_TIMER if wp.0 == TIMER_DEVICES || wp.0 == TIMER_DEVICES_AGAIN => {
                _ = KillTimer(Some(h), wp.0);
                find_devices();
                recover(h); // a drive back that a batch rename was cut off on: finished now (only if one was)
                find_cut_copies(); // the same for a copy: asked about on a status tick
            }
            // asked to let a drive go: its panes step off to This PC (posted by eject_watch_msg)
            WM_EJECT_GO => {
                eject_look(wp.0 as u8, true);
                _ = release_drive(wp.0 as u8, true);
            }
            WM_EJECT_BLOCKED => eject_blocked_msg(wp.0, lp),
            WM_EJECT_SYNC => eject_watch_sync(),
            WM_TIMER if wp.0 == TIMER_EJECT => eject_tick(h),
            WM_TIMER if wp.0 == TIMER_UNLOCK => unlock_tick(),
            // mid-drag or mid-resize, end_drag / WM_EXITSIZEMOVE pick it up instead
            WM_DEVICES => {
                if !app(|a| a.drag.is_some() || a.sizing) && devices_found() {
                    relayout();
                    redraw_all();
                }
            }
            // network drives and subst send no device message: look again whenever Grids comes to the front
            WM_ACTIVATEAPP => {
                // the active pane's header, border and tab edge go quiet while another app has the keyboard
                // (Grids' own popups share this thread and send nothing here); repainted only on a change
                let away = wp.0 == 0;
                if away {
                    pane_fx_off(); // an owned popup would show over the app now in front
                    help_pick_end(); // no click in the other app taken for Shift+F1's
                }
                let (pane, changed) = app(|a| {
                    let was = std::mem::replace(&mut a.app_away, away);
                    (a.panes.get(a.s.active).and_then(|p| p.as_ref()).map(|p| p.hwnd), was != away)
                });
                if changed {
                    if let Some(p) = pane {
                        repaint_header(p);
                    }
                    redraw_tree_pill(); // and the bar on the tree's selected row
                }
                if wp.0 != 0 {
                    copy_done_back(); // a copy that ended meanwhile: on the status line now
                    _ = PostMessageW(Some(h), WM_DRIVES, WPARAM(0), LPARAM(0));
                    ask_space(true); // the drive bars: space freed or filled from another app (WM_DRIVES asks only on a change)
                    update_nudge(); // and a release check an hour or more old is due again
                    user_keys_load(true); // grids-keys.txt saved in its editor meanwhile (only when in use)
                    if !IsIconic(h).as_bool() {
                        tick_wake(h); // a taskbar restore comes here still minimized: WM_SIZE wakes it then
                    }
                }
            }
            // Windows light/dark (or the accent), or high contrast, changed. Only queued: nothing is drawn
            // inside the broadcast.
            WM_SETTINGCHANGE => {
                let area = if lp.0 != 0 { PCWSTR(lp.0 as *const u16).to_string().ok() } else { None };
                let immersive = area.as_deref() == Some("ImmersiveColorSet");
                if immersive || wp.0 == SPI_SETHIGHCONTRAST.0 as usize {
                    _ = PostMessageW(Some(h), WM_THEME_SYNC, WPARAM(0), LPARAM(0));
                }
                // Windows' text size may have moved: checked (and acted on) after the broadcast
                if metrics_note(wp.0, area.as_deref()) {
                    _ = PostMessageW(Some(h), WM_FONT_SYNC, WPARAM(0), LPARAM(0));
                }
                // Windows' notification time (Accessibility > Visual effects) may have moved: read on every change,
                // as which wParam the Settings app sends for it can't be counted on
                msg_duration_sync(false);
                // a program installed or PATH edited: installers send several in a row, read once they stop for 500 ms
                if area.as_deref() == Some("Environment") {
                    SetTimer(Some(h), TIMER_ENV, 500, None);
                }
                // one of Explorer's view settings, switched there or here
                if area.as_deref() == Some("ShellState") {
                    _ = PostMessageW(Some(h), WM_CHECKS_SYNC, WPARAM(0), LPARAM(0));
                }
                return DefWindowProcW(h, msg, wp, lp);
            }
            WM_CHECKS_SYNC => sync_item_checks(),
            // refont only when the UI font itself changed (not for a scrollbar width), the same steps as a DPI
            // change minus the DPI and window size; repeats of the note find the same font and do nothing
            WM_FONT_SYNC => {
                let (dpi, font) = app(|a| (a.dpi, a.font));
                let mut old = LOGFONTW::default();
                let got = GetObjectW(font.into(), size_of::<LOGFONTW>() as i32, Some(&mut old as *mut _ as _));
                if got == 0 || font_changed(&old, &ui_logfont(dpi)) {
                    kids_cancel();
                    close_tour(false); // measured for the old font
                    apply_font();
                    fit_load();
                } else {
                    refont_views(); // Explorer's list and tree may have gone back to Windows' font on their own
                }
            }
            // system colours changed (another contrast theme picked), or the window colour (Windows' accent)
            WM_SYSCOLORCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED => {
                _ = PostMessageW(Some(h), WM_THEME_SYNC, WPARAM(0), LPARAM(0));
                return DefWindowProcW(h, msg, wp, lp);
            }
            WM_THEME_SYNC => theme_sync(),
            // a folder was renamed or removed somewhere: only queued (shell_change), looked at by TIMER_SHELL
            WM_SHELL_CHANGE => shell_change(h, wp, lp),
            WM_TIMER if wp.0 == TIMER_SHELL => shell_tick(h),
            WM_TIMER if wp.0 == TIMER_MOVED => moved_tick(h),
            WM_TIMER if wp.0 == TIMER_BULK => bulk_tick(h),
            WM_TIMER if wp.0 == TIMER_ENV => {
                _ = KillTimer(Some(h), TIMER_ENV);
                env_sync();
            }
            // the Recycle Bin changed: counted again once the changes stop for 500 ms
            WM_BIN_CHANGE => bin_change(wp, lp),
            WM_TIMER if wp.0 == TIMER_BIN => {
                _ = KillTimer(Some(h), TIMER_BIN);
                bin_count();
                del_look();
            }
            WM_TIMER if wp.0 == TIMER_DEL => del_look(),
            WM_DEL_SEEN => del_seen(),
            WM_BIN_COUNT => bin_counted(),
            WM_UPDATE => update_msg(h, wp.0),
            WM_STAR => star_msg(wp.0 != 0),
            WM_HASH => hash_msg(h, wp.0, lp.0 != 0),
            WM_DUPES => dupes_msg(wp.0, lp.0 != 0),
            WM_GROUPED => grouped_msg(),
            WM_STAMPED => stamped_msg(),
            WM_UNGROUPED => ungrouped_msg(),
            WM_MADE => made_msg(),
            WM_EDITED => edited_msg(lp),
            WM_OPENED_WITH => opened_with_msg(lp),
            WM_COPY_DONE => copy_done_msg(h),
            WM_USAGE => usage_msg(),
            WM_UNDELETE => undelete_msg(wp.0),
            WM_UNSYNCED => unsynced_msg(wp.0),
            WM_CONFLICTS => conflicts_msg(wp.0),
            WM_CHANGED => changed_msg(wp.0, lp.0 as usize),
            WM_LONGPATH => long_msg(wp.0, lp.0 as usize),
            WM_IMAGE => open_image(h),
            WM_IMAGE_DONE => image_done(h, lp),
            WM_QUICK_PINS => quick_pins_msg(),
            WM_SIZE_DONE => update_status(), // the selection's size is in: shown now, not at the next tick
            WM_DISK_DONE => disk_done(),
            WM_NET_STAMP => net_stamped(h),
            WM_DRIVE_SPACE => space_msg(),
            WM_OPEN_ARGS => open_queued(true),
            WM_LOCK_GO => lock_follow(wp.0),
            WM_PANE_REDO => redo_stale(HWND(lp.0 as _)),
            WM_MENDED => mended(),
            WM_WSL_UP => wsl_up(wp.0, lp.0 as i32),
            WM_NET_MAPPED => net_mapped(wp.0 as u32, lp.0 as u32),
            WM_TIMER if wp.0 == TIMER_WSL => {
                _ = KillTimer(Some(h), TIMER_WSL);
                wsl_slow();
            }
            // mid-drag or mid-resize, end_drag / WM_EXITSIZEMOVE pick it up instead
            WM_DRIVES => {
                bin_count(); // also when Grids comes to the front (WM_ACTIVATEAPP posts this)
                // all looked at: a cloud folder, WSL distribution or network location can come or go with the drive
                // letters unchanged (the drives first: a share mapped to a letter keeps only that button)
                if !app(|a| a.drag.is_some() || a.sizing) && refresh_drives() | refresh_clouds() | refresh_wsl() | refresh_net() {
                    relayout();
                    redraw_all();
                }
            }
            WM_TIMER if wp.0 == TIMER_EV_SELECT => ev_pick_tick(h),
            WM_TIMER if wp.0 == TIMER_STATUS => {
                let (n, now) = app(|a| {
                    a.tick_no = a.tick_no.wrapping_add(1);
                    (a.tick_no, a.tick_ms)
                });
                let p = tick_plan(IsIconic(h).as_bool(), app_in_front(), n, now == TICK_SLOW);
                if p.ms != now {
                    set_tick(h, p.ms);
                }
                awake_tick(); // before the status line, which says when sleep is held off
                taskbar_progress(); // minimized too, where the status line isn't updated
                update_ready_tick(); // just updated and running 5 s: the old version watching stops waiting
                start_mark_tick(app(|a| !a.load_q.is_empty())); // panes open and 30 s gone: this start got all the way
                if p.status {
                    ev_watch(); // Everything started or quit: its button comes or goes
                    ini_nag_tick(); // settings can't be kept: a waiting warning goes up on this update
                    start_tip_tick(); // after it: a start's one tip, once nothing else is on the line
                    update_status();
                }
                if p.views {
                    check_dirty();
                }
                if p.save {
                    autosave();
                }
                net_tick(h); // network folders' stamps, every 5 s while on screen (behind another app too)
                shutdown_tick(h); // a refused restart's reason goes once the copy is over
                eject_watch_sync(); // a pane closed or a session opened: a USB drive no pane shows is let go
                // every tick, minimized too: a hand-over held back under a dialog or menu opens once that is gone
                if app(|a| !a.open_queue.is_empty()) {
                    open_queued(false);
                }
                // a menu's modal loop or Ctrl+Alt+Del can swallow the key release: Ctrl or Alt up ends the nudge anyway
                let up = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) >= 0;
                if app(|a| a.nudge.is_some()) && (up(VK_CONTROL) || up(VK_MENU)) {
                    end_nudge();
                }
                off_tick(h); // the PC off once everything is over, when asked for
                cut_copies_tick(h); // last: its question holds this tick up
            }
            WM_SETCURSOR if wp.0 == h.0 as usize && (lp.0 & 0xffff) as u32 == HTCLIENT => {
                // mid-nudge the splitters on screen aren't where a.s says yet, so no hit test then
                let d = match app(|a| (a.drag, a.nudge.is_some())) {
                    (Some(d), _) => Some(d),
                    (None, true) => None,
                    (None, false) => cursor_for(h),
                };
                let Some(d) = d else {
                    return DefWindowProcW(h, msg, wp, lp);
                };
                let c = match d {
                    Hit::Side | Hit::Col(_) => IDC_SIZEWE,
                    Hit::Row(..) => IDC_SIZENS,
                };
                SetCursor(LoadCursorW(None, c).ok());
                return LRESULT(1);
            }
            WM_LBUTTONDOWN => {
                end_nudge(); // a Ctrl+Alt+arrow still pending: the panes first, so the press finds the splitters on screen
                let (x, y) = xy(lp);
                if let Some(d) = app(|a| hit(&geo(a), x, y)) {
                    gap_hover(h, None);
                    app(|a| a.drag = Some(d));
                    SetCapture(h);
                } else {
                    status_click(x, y); // on the status line: its recent notes (no capture, no drag)
                }
            }
            WM_MOUSELEAVE => gap_hover(h, None),
            WM_MOUSEMOVE => {
                let (x, y) = xy(lp);
                if let Some(d) = app(|a| (a.drag.is_none() && a.nudge.is_none()).then(|| hit(&geo(a), x, y))) {
                    gap_hover(h, d);
                }
                let moved = app(|a| {
                    let d = a.drag?;
                    if !drag_fits(d, &a.s.colr, &a.s.rowr) {
                        return Some(false); // the layout changed under the held splitter
                    }
                    let g = geo(a);
                    let min = 60 * a.dpi / 96;
                    // near another column's boundary or an even split it sticks there; Shift held: anywhere
                    let spots = if wp.0 & MK_SHIFT.0 as usize == 0 { snap_spots(&g, d, min) } else { Vec::new() };
                    let reach = 6 * a.dpi / 96;
                    let to = |p: i32| snap_pos(p - g.gap / 2, &spots, reach);
                    match d {
                        Hit::Side => a.s.side = x - g.pad - g.gap / 2,
                        Hit::Col(k) => drag_ratio(&mut a.s.colr, k, to(x), g.gx, g.w - g.pad - g.gx, g.gap, min),
                        Hit::Row(c, k) => drag_ratio(&mut a.s.rowr[c], k, to(y), g.top, g.bot - g.top, g.gap, min),
                    }
                    a.s.side = kept_side(a.s.tree, a.s.side, geo(a).side);
                    Some(true)
                });
                match moved {
                    Some(true) => show_bars(), // panes stay put until release: relaying out 16 Explorer views per mouse move is ~120ms
                    Some(false) => {
                        // the drag ends there, capture and guide bars with it
                        _ = ReleaseCapture();
                        end_drag();
                    }
                    None => {}
                }
            }
            WM_LBUTTONUP => {
                _ = ReleaseCapture();
                end_drag();
            }
            WM_CAPTURECHANGED => {
                end_drag();
                app(|a| a.help_pick = false); // Shift+F1's picking ends with the capture, however it went
            }
            WM_LBUTTONDBLCLK => {
                let (x, y) = xy(lp);
                let d = app(|a| hit(&geo(a), x, y));
                app(|a| match d {
                    Some(Hit::Side) => a.s.side = 240 * a.dpi / 96,
                    Some(Hit::Col(_)) => a.s.colr = even(a.s.heights.len()),
                    Some(Hit::Row(c, _)) => a.s.rowr[c] = even(a.s.heights[c]),
                    None => {}
                });
                relayout();
                redraw_all();
            }
            WM_COMMAND => match wp.0 & 0xffff {
                id if id == ID_TB_LAYOUT as usize => open_grid(),
                id if id == ID_TB_SAVE as usize => save_current(),
                id if id == ID_TB_LOAD as usize => {
                    open_load();
                    if !app(|a| a.load).0.is_null() {
                        mouse_tip(TIP_LOAD);
                    }
                }
                // a tip only when the list did open (not when this click closed it)
                id if id == ID_TB_FAV as usize => {
                    open_favs();
                    if !app(|a| a.fav_popup).0.is_null() {
                        mouse_tip(TIP_FAVS);
                    }
                }
                id if id == ID_TB_EV as usize => {
                    open_ev();
                    if ev_popup_up() {
                        mouse_tip(TIP_EV); // "Everything is not running" is a note: no tip over it
                    }
                }
                id if id == ID_TB_UPDATE as usize => update_click(),
                ID_UPDATES => toggle_said(ID_UPDATES, false, || toggle_updates()),
                id if id == ID_TB_THEME as usize => {
                    app(|a| (a.s.dark, a.s.follow) = (!a.s.dark, false)); // picked by hand: stop following Windows
                    retheme();
                    if HC_ON.load(Ordering::Relaxed) {
                        set_note(hc_text().into()); // saved; the screen keeps the contrast theme
                    }
                }
                id if id == ID_TB_VIEW as usize => popup_menu(app(|a| a.view_menu), ID_TB_VIEW),
                id if (ID_DRIVE as usize..ID_DRIVE as usize + 26).contains(&id) => open_drive(b'A' + (id - ID_DRIVE as usize) as u8),
                id if id == ID_BIN as usize => open_bin(),
                id if id == ID_TB_MORE as usize => more_click(),
                id if (ID_CLOUD as usize..ID_CLOUD as usize + MAX_CLOUD).contains(&id) => open_cloud(id - ID_CLOUD as usize),
                id if (ID_DEVICE as usize..ID_DEVICE as usize + MAX_DEVICE).contains(&id) => open_device(id - ID_DEVICE as usize),
                id if (ID_WSL as usize..ID_WSL as usize + MAX_WSL).contains(&id) => wake_wsl(id - ID_WSL as usize, None),
                id if (ID_NET as usize..ID_NET as usize + MAX_NET).contains(&id) => wake_net(id - ID_NET as usize, None),
                // on / off switches: each says on the status line what it is now and how to undo it (toggle_said)
                id @ (ID_TREE | ID_TREE_QUICK | ID_TABS | ID_COMPACT | ID_BIG | ID_DBLUP | ID_SPOT | ID_NET_REFRESH | ID_QUEUE | ID_KEY_TIPS | ID_CTRL_HINTS | ID_TC_KEYS) => {
                    toggle_said(id, false, || flip_view(h, id))
                }
                ID_FULL => toggle_said(ID_FULL, false, || toggle_full(h)),
                ID_HIDDEN => toggle_said(ID_HIDDEN, false, || toggle_hidden()),
                ID_EXT => toggle_said(ID_EXT, false, || toggle_extensions()),
                ID_CHECKS => toggle_said(ID_CHECKS, false, || toggle_item_checks()),
                ID_EXT_TAB => toggle_said(ID_EXT_TAB, false, || app(|a| a.s.ext_tab ^= true)),
                // the pins follow at the next autosave (sync_quick_pins)
                ID_FAV_QUICK => toggle_said(ID_FAV_QUICK, false, || app(|a| a.s.fav_quick ^= true)),
                ID_KIND_INK => {
                    toggle_said(ID_KIND_INK, false, || flip_view(h, ID_KIND_INK));
                    // Windows 11's newer list (dui_list) can't be recoloured: say so rather than seem to do nothing
                    let ko = KO.load(Ordering::Relaxed);
                    if app(|a| a.s.kind_ink) && HC_ON.load(Ordering::Relaxed) {
                        set_note(match ko {
                            true => "고대비 테마에서는 종류별 색 없이 Windows 색을 그대로 씁니다".into(),
                            false => "High contrast keeps Windows' colours; type colours return with a normal theme".into(),
                        });
                    } else if app(|a| a.s.kind_ink) && !(0..MAXP).any(|i| view_of::<IShellView>(i).is_some() && !dui_list(i)) {
                        set_note(match ko {
                            true => "종류별 색은 고전 파일 목록에서만 보입니다 (Windows 11 새 목록은 자체 색 유지)".into(),
                            false => "Type colours show in the classic file list only; Windows 11's newer list keeps its own".into(),
                        });
                    }
                }
                ID_DIM_IDLE => {
                    toggle_said(ID_DIM_IDLE, false, || flip_view(h, ID_DIM_IDLE));
                    // nothing to see there either (as the type colours above): say so
                    let ko = KO.load(Ordering::Relaxed);
                    if app(|a| a.s.dim_idle) && HC_ON.load(Ordering::Relaxed) {
                        set_note(match ko {
                            true => "고대비 테마에서는 다른 패널을 흐리게 하지 않습니다".into(),
                            false => "High contrast doesn't dim panes; dimming returns with a normal theme".into(),
                        });
                    } else if app(|a| a.s.dim_idle) && !(0..MAXP).any(|i| view_of::<IShellView>(i).is_some() && !dui_list(i)) {
                        set_note(match ko {
                            true => "다른 패널 흐리게는 고전 파일 목록에서만 보입니다 (Windows 11 새 목록은 그대로)".into(),
                            false => "Dimming shows in the classic file list only; Windows 11's newer list stays as it is".into(),
                        });
                    }
                }
                ID_FIT_NAME => {
                    toggle_said(ID_FIT_NAME, false, || flip_view(h, ID_FIT_NAME));
                    if app(|a| a.s.fit_name) && !(0..MAXP).any(|i| view_of::<IShellView>(i).is_some() && !dui_list(i)) {
                        set_note(match KO.load(Ordering::Relaxed) {
                            true => "이름 열 맞추기는 고전 파일 목록에서만 됩니다 (Windows 11 새 목록은 그대로)".into(),
                            false => "The Name column fits in the classic file list only; Windows 11's newer list stays as it is".into(),
                        });
                    }
                }
                // the note says the setting, not the theme: WM_THEME_SYNC comes after (and high contrast keeps it)
                ID_FOLLOW => toggle_said(ID_FOLLOW, false, || flip_view(h, ID_FOLLOW)),
                // flips what is really registered, so after a failed start one click retries; that failure's note
                // stays (nothing changed, so toggle_said adds none)
                ID_HOTKEY => toggle_said(ID_HOTKEY, false, || {
                    let was = app(|a| a.hot_on);
                    let now = hotkey_flip(was, |on| set_hotkey(h, on));
                    app(|a| {
                        (a.hot_on, a.s.hotkey) = (now, now);
                        if !was && !now {
                            let text = tr("Win+Alt+E is already used by another app", "Win+Alt+E는 다른 앱이 이미 쓰고 있음");
                            a.note = Some((text.into(), Instant::now() + Duration::from_secs(3)));
                        }
                    });
                }),
                ID_BRING_HERE => toggle_said(ID_BRING_HERE, false, || app(|a| a.s.bring_here ^= true)),
                ID_TO_MOUSE => toggle_said(ID_TO_MOUSE, false, || app(|a| a.s.to_mouse ^= true)),
                // one hook and key serve both: it stays while either is on
                ID_DLGJUMP => toggle_said(ID_DLGJUMP, false, || {
                    let on = app(|a| {
                        a.s.dlgjump ^= true;
                        a.s.dlgjump || a.s.explorer_grab
                    });
                    dialog_jump::enable(on);
                }),
                ID_EXPLORER_GRAB => toggle_said(ID_EXPLORER_GRAB, false, || {
                    let on = app(|a| {
                        a.s.explorer_grab ^= true;
                        a.s.dlgjump || a.s.explorer_grab
                    });
                    dialog_jump::enable(on);
                }),
                // these four say how it went either way themselves (the toggle_notes test's quiet list)
                ID_CTXMENU => toggle_ctx_menu(),
                ID_DEFOPEN => toggle_default_open(h),
                ID_WINE => toggle_wine(h),
                ID_ASSOC => toggle_assoc(),
                ID_DESK_SAVE => save_desk_icons(h),
                ID_DESK_BACK => restore_desk_icons(h),
                ID_MOVE_APPS => move_to_apps(h),
                // a failure says so itself and changes nothing, so only a success gets toggle_said's note
                ID_AUTOSTART => toggle_said(ID_AUTOSTART, false, || toggle_autostart()),
                // its warning after the note: a switch off half done (shortcut gone, key left) does change the state
                ID_STARTMENU => {
                    let mut failed = None;
                    toggle_said(ID_STARTMENU, false, || failed = toggle_startmenu());
                    if let Some((why, on)) = failed {
                        startmenu_warn(why, on);
                    }
                }
                ID_SENDTO => {
                    let mut failed = None;
                    toggle_said(ID_SENDTO, false, || failed = toggle_sendto());
                    if let Some((why, on)) = failed {
                        sendto_warn(why, on);
                    }
                }
                ID_TRAY => toggle_said(ID_TRAY, false, || toggle_tray(h)),
                ID_ON_TOP => toggle_said(ID_ON_TOP, false, || {
                    app(|a| a.on_top ^= true);
                    apply_top(h);
                }),
                ID_NO_CAPTURE => toggle_said(ID_NO_CAPTURE, false, || set_capture_hidden(h, !app(|a| a.no_capture))),
                ID_LANG => set_language(!KO.load(Ordering::Relaxed)),
                ID_HELP => open_help(),
                ID_NEWS => open_news(),
                ID_WHATS => help_pick_start(),
                ID_ABOUT => about(h),
                ID_STAR => star_clicked(h),
                id @ ID_ACCENT..=1405 => set_accent(theme_pal(app(|a| a.s.dark)).accents[id - ID_ACCENT].1),
                ID_ACCENT_PICK => pick_accent(),
                ID_ACCENT_SYS => follow_sys_accent(),
                id if (ID_TONE..ID_TONE + TONE_ITEMS.len()).contains(&id) => set_tone(id - ID_TONE >= 2, (id - ID_TONE) % 2 == 1),
                id if (ID_TEXT..ID_TEXT + TEXT_SIZES.len()).contains(&id) => set_text_size(TEXT_SIZES[id - ID_TEXT]),
                ID_KEYS => open_keys(),
                ID_NOTES => open_note_log(true), // posted: the view menu is closed by now
                ID_TOUR => open_tour(),
                ID_PRACTICE => open_practice(),
                ID_VIEW_RESET => reset_view(h),
                ID_GATHER => gather_explorer(),
                ID_COLS => cols_menu(app(|a| a.s.active)),
                ID_GROUPBY => group_menu(app(|a| a.s.active)),
                ID_VIEW_ALL => view_all(app(|a| a.s.active)),
                _ => {}
            },
            WM_INITMENUPOPUP => {
                let (menu, dblup, tree, accent, hot, follow, jump, dark) =
                    app(|a| (a.view_menu, a.s.dblup, a.s.tree, a.s.accent_saved(), a.hot_on, a.s.follow, a.s.dlgjump, a.s.dark));
                let check = |id: usize, on: bool| CheckMenuItem(menu, id as u32, (MF_BYCOMMAND | if on { MF_CHECKED } else { MF_UNCHECKED }).0);
                check(ID_TREE, tree);
                check(ID_TREE_QUICK, app(|a| a.s.tree_quick));
                check(ID_FULL, app(|a| a.full.is_some()));
                check(ID_FOLLOW, follow);
                check(ID_HIDDEN, hidden());
                check(ID_EXT, extensions());
                check(ID_CHECKS, item_checks());
                check(ID_DBLUP, dblup);
                check(ID_SPOT, app(|a| a.s.spot));
                check(ID_NET_REFRESH, app(|a| a.s.net_refresh));
                check(ID_QUEUE, app(|a| a.s.queue_copies));
                check(ID_TABS, TABS_ON.load(Ordering::Relaxed));
                check(ID_COMPACT, app(|a| a.s.compact));
                check(ID_BIG, app(|a| a.s.big_buttons));
                check(ID_KIND_INK, app(|a| a.s.kind_ink));
                check(ID_DIM_IDLE, app(|a| a.s.dim_idle));
                check(ID_FIT_NAME, app(|a| a.s.fit_name));
                check(ID_HOTKEY, hot);
                check(ID_BRING_HERE, app(|a| a.s.bring_here));
                check(ID_TO_MOUSE, app(|a| a.s.to_mouse));
                check(ID_AUTOSTART, autostart_on()); // the Run value and Task Manager's switch, not a setting
                check(ID_STARTMENU, startmenu_on()); // the App Paths key and the Start menu shortcut, not a setting
                check(ID_SENDTO, sendto_on()); // the Send to shortcut, not a setting
                check(ID_FAV_QUICK, app(|a| a.s.fav_quick));
                check(ID_TRAY, app(|a| a.tray_on)); // the icon really there, as Win+Alt+E above
                check(ID_ON_TOP, app(|a| a.on_top));
                check(ID_NO_CAPTURE, app(|a| a.no_capture));
                check(ID_DLGJUMP, jump);
                check(ID_EXPLORER_GRAB, app(|a| a.s.explorer_grab));
                check(ID_CTXMENU, ctx_menu_on()); // read from the registry, not a setting
                check(ID_DEFOPEN, default_open_on()); // the same
                check(ID_WINE, wine_on()); // the same
                check(ID_EXT_TAB, app(|a| a.s.ext_tab));
                check(ID_ASSOC, assoc_on()); // the same: ticked only when it runs this exe
                check(ID_UPDATES, app(|a| a.s.updates));
                check(ID_KEY_TIPS, app(|a| a.s.key_tips));
                check(ID_CTRL_HINTS, app(|a| a.s.ctrl_hints));
                check(ID_TC_KEYS, app(|a| a.s.tc_keys));
                check(ID_LANG, KO.load(Ordering::Relaxed));
                check(ID_STAR, starred());
                // following Windows: only that item ticked (a preset of the same colour unticked too)
                let sys = app(|a| a.s.accent_sys);
                check(ID_ACCENT_SYS, sys);
                for (k, (_, c)) in theme_pal(dark).accents.iter().enumerate() {
                    check(ID_ACCENT + k, !sys && *c == accent);
                }
                let (gray, black) = app(|a| (a.s.tone_light, a.s.tone_dark));
                for (k, on) in [!gray, gray, !black, black].into_iter().enumerate() {
                    check(ID_TONE + k, on);
                }
                let size = app(|a| a.s.text_size);
                for (k, pct) in TEXT_SIZES.into_iter().enumerate() {
                    check(ID_TEXT + k, pct == size);
                }
                let sub = HMENU(wp.0 as _);
                let n = GetMenuItemCount(Some(sub));
                if n > 0 && GetMenuItemID(sub, 0) == ID_ACCENT_SYS as u32 && GetMenuItemID(sub, n - 1) == ID_ACCENT_PICK as u32 {
                    accent_chips(sub, dark);
                }
            }
            // right-click (or Shift+F10 / the menu key) on a drive, device, WSL or cloud folder button: its shell menu;
            // on the Recycle Bin button: the bin's
            WM_CONTEXTMENU => {
                let bin = GetDlgItem(Some(h), ID_BIN).ok().filter(|b| b.0 as usize == wp.0);
                let drive = app(|a| a.drives.iter().find(|d| d.2 .0 as usize == wp.0).map(|d| (d.0, d.2)));
                let cloud = app(|a| a.clouds.iter().position(|c| c.h.0 as usize == wp.0).map(|k| (k, a.clouds[k].h)));
                // name and path copied now: the button may go (WM_DEVICES) while its menu is up
                let device = app(|a| a.devices.iter().find(|d| d.h.0 as usize == wp.0).map(|d| (device_label(&d.reg.name), d.reg.parse.clone(), d.h)));
                let wsl = app(|a| a.wsls.iter().position(|w| w.h.0 as usize == wp.0).map(|k| (k, a.wsls[k].h)));
                let net = app(|a| a.nets.iter().position(|n| n.h.0 as usize == wp.0).map(|k| (k, a.nets[k].h)));
                let Some(b) = bin.or(drive.map(|d| d.1)).or(cloud.map(|c| c.1)).or(device.as_ref().map(|d| d.2)).or(wsl.map(|w| w.1)).or(net.map(|n| n.1)) else {
                    return DefWindowProcW(h, msg, wp, lp);
                };
                // where now: the button may be gone (WM_DRIVES) by the time the menu closes
                let at = match xy(lp) {
                    (-1, -1) => {
                        let mut rc = RECT::default();
                        _ = GetWindowRect(b, &mut rc);
                        POINT { x: rc.left, y: rc.bottom }
                    }
                    (x, y) => POINT { x, y },
                };
                match (drive, cloud, device, wsl, net) {
                    (Some((c, _)), ..) => drive_menu(c, at),
                    (None, Some((k, _)), ..) => cloud_menu(k, at),
                    (None, None, Some((name, parse, _)), ..) => device_menu(name, parse, at),
                    (None, None, None, Some((k, _)), _) => wake_wsl(k, Some(at)), // its menu once the distribution answers
                    (None, None, None, None, Some((k, _))) => wake_net(k, Some(at)), // its menu once the share answers
                    (None, None, None, None, None) => bin_menu(at),
                }
            }
            WM_COPYDATA => {
                let cd = &*(lp.0 as *const CopyData);
                if cd.dw != COPY_ID || cd.lp.is_null() {
                    return LRESULT(0);
                }
                // copy first: the sender's buffer is only valid during this call
                let text = String::from_utf16_lossy(std::slice::from_raw_parts(cd.lp as *const u16, cd.cb as usize / 2));
                // opened from the message loop, not inside this call: a dialog or menu may be up (open_queued);
                // should the post fail, the status tick opens it. Who is in front is looked at now, while the
                // sender still waits: it puts Grids in front only after this call.
                let own = handed_by_grids(h);
                app(|a| queue_args(&mut a.open_queue, &text, own));
                _ = PostMessageW(Some(h), WM_OPEN_ARGS, WPARAM(0), LPARAM(0));
                return LRESULT(1);
            }
            WM_MOVE => {
                ctrl_hint_off(); // moved by a program (a second start's load, a monitor change): keycaps off
                labels_off(); // and Ctrl+;'s letters
                kbd_tip_hide(); // and a toolbar button's tooltip, left behind where the button was
                pane_fx_off(); // and a gliding ring, in screen coordinates of where the window was
                // full screen taken to a monitor of the same scale (Win+Shift+arrow): no WM_DPICHANGED comes, so fill
                // that monitor here
                if app(|a| a.full.is_some() && !a.full_busy) && !IsIconic(h).as_bool() {
                    full_fit(h, MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), false);
                }
            }
            // a monitor's resolution changed: full screen fills it as it is now
            WM_DISPLAYCHANGE => {
                if app(|a| a.full.is_some()) && !IsIconic(h).as_bool() {
                    full_fit(h, MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), false);
                }
                return DefWindowProcW(h, msg, wp, lp);
            }
            WM_DPICHANGED => {
                ctrl_hint_off();
                labels_off();
                kbd_tip_hide();
                kids_cancel();
                close_tour(false); // measured for the old DPI
                let dpi = (wp.0 & 0xffff) as i32;
                app(|a| {
                    a.s.side = side_at(a.s.side, a.dpi, dpi);
                    (a.dpi, a.s.side_dpi) = (dpi, dpi);
                });
                apply_font();
                fit_load();
                let r = &*(lp.0 as *const RECT);
                if app(|a| a.full.is_some()) {
                    // full screen: the whole monitor Windows suggests, not its scaled size (half on, half off)
                    full_fit(h, MonitorFromRect(r, MONITOR_DEFAULTTONEAREST), false);
                } else {
                    _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                // the lists and the tree hear of the new DPI after this, and may take Windows' font for it
                _ = PostMessageW(Some(h), WM_FONT_SYNC, WPARAM(0), LPARAM(0));
            }
            WM_CLOSE => {
                save_session();
                _ = DestroyWindow(h);
            }
            // Windows restart / sign-out: no WM_CLOSE comes. Refused only while a copy or move of ours runs,
            // with the reason on Windows' "this app is preventing restart" screen.
            // Smaller photo copies stop after the ones being made (up to 4), so they hold the restart only that long.
            WM_QUERYENDSESSION => {
                PHOTOS_STOP.store(true, Ordering::Relaxed);
                RECODE_STOP.store(true, Ordering::Relaxed); // UTF-8 copies of text files: the same
                PRINT_STOP.store(true, Ordering::Relaxed); // documents to the printer: no more after this one
                return query_end_session(h, lp);
            }
            WM_ENDSESSION if wp.0 != 0 => {
                save_session();
                start_mark_clear(); // ended by Windows, not a start that went wrong
            }
            WM_ENDSESSION => release_shutdown(h), // the restart was cancelled
            WM_TOUR => open_tour(),
            // a second start (main.rs) asks before handing over its paths: its own process can't move this window
            m if m != 0 && m == follow_msg() => {
                // Inside another process's SendMessageTimeoutW this STA thread may not call out over COM
                // (RPC_E_CANTCALLOUT_ININPUTSYNCCALL), so the desktop check would fail and nothing would move:
                // release the sender first. It may then reach its SetForegroundWindow (main.rs) before the move
                // is done, and if the move is slow Windows can still switch to the other desktop as before.
                if InSendMessage().as_bool() {
                    _ = ReplyMessage(LRESULT(1));
                }
                come_here(h);
                return LRESULT(1);
            }
            WM_HOTKEY if wp.0 == HOTKEY_ID as usize => hotkey_pressed(h),
            WM_HOTKEY if wp.0 == dialog_jump::DLG_HOTKEY_ID as usize => dialog_jump::on_hotkey(),
            WM_TIMER if wp.0 == dialog_jump::TIMER_DLG_RETRY || wp.0 == dialog_jump::TIMER_DLG_RESTORE => dialog_jump::on_timer(wp.0),
            WM_DESTROY => {
                off_end(); // no tick watches the copies still finishing
                start_mark_clear(); // closed normally: the next start opens the saved folders as ever
                _ = KillTimer(Some(h), TIMER_STATUS);
                taskbar_release();
                _ = KillTimer(Some(h), TIMER_PANE_LOAD);
                _ = KillTimer(Some(h), TIMER_DEVICES);
                _ = KillTimer(Some(h), TIMER_DEVICES_AGAIN);
                eject_end(); // no handle left on a USB drive
                drop_status();
                unwatch_folders();
                dialog_jump::shutdown();
                top_release();
                capture_release();
                if app(|a| a.hot_on) {
                    set_hotkey(h, false);
                }
                for i in 0..MAXP {
                    destroy_pane(i);
                }
                // the drive, cloud folder and Recycle Bin buttons' drop targets, before the buttons go with this window
                let places = app(|a| a.drives.iter().map(|d| d.2).chain(a.clouds.iter().map(|c| c.h)).collect::<Vec<_>>());
                for b in places.into_iter().chain(GetDlgItem(Some(h), ID_BIN).ok()) {
                    _ = RevokeDragDrop(b);
                }
                app(|a| (a.tree, a.quick_root) = (None, None));
                tray_remove(h, false); // before the loop ends: no icon left behind
                PostQuitMessage(0);
            }
            // the view menu's lit item: its help on the status line (not the drive / Recycle Bin shell menus')
            WM_MENUSELECT => {
                menu_select(wp, lp);
                return DefWindowProcW(h, msg, wp, lp);
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

// A press on pane i's address icon, while it is drawn and the crumbs show (not the edit): the folder to drag out.
unsafe fn icon_drag_place(h: HWND, i: usize, x: i32, y: i32) -> Option<String> {
    if GetDlgItem(Some(h), ID_EDIT).is_ok_and(|e| IsWindowVisible(e).as_bool()) {
        return None;
    }
    let (dpi, icon, place) = app(|a| (a.dpi, a.panes[i].as_ref().map_or(-1, |p| p.icon), a.s.paths[i].clone()));
    (icon >= 0 && on_addr_icon(addr_rect(h, dpi), dpi, x, y)).then_some(place)
}

// Windows' own test of a press becoming a drag (the system's drag distance, before the button is let go).
// It runs a message loop while the button is down: never inside app().
unsafe fn drag_begins(h: HWND, x: i32, y: i32) -> bool {
    let mut p = POINT { x, y };
    _ = ClientToScreen(h, &mut p);
    DragDetect(h, p).as_bool()
}

pub(crate) extern "system" fn pane_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let nav = |flags: u32| -> bool {
            let Some(i) = pane_of(h) else { return false };
            set_active(i);
            let moved = browse(i, flags);
            focus_view(i);
            moved
        };
        let on_kind_icon = |x: i32, y: i32| {
            let dpi = app(|a| a.dpi);
            filter_icon_rect(pane_geo_of(h, dpi).filt, 24 * dpi / 96)
                .is_some_and(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
        };
        match msg {
            WM_TIMER if wp.0 == TIMER_SETTLE => settle_cols(h),
            WM_TIMER if wp.0 == TIMER_SPOT => spot_tick(h),
            WM_TIMER if wp.0 == TIMER_FIRST => first_tick(h),
            WM_TIMER if wp.0 == TIMER_SPIN => spin_tick(h),
            WM_TIMER if wp.0 == TIMER_LOAD => load_tick(h),
            WM_SIZE => layout_pane(h),
            WM_LBUTTONDBLCLK if pane_of(h).is_some_and(|i| on_strip(h, i, lp)) => {
                // empty strip: a new tab; on a tab it is just a second click (it picks, never closes)
                let (x, y) = ((lp.0 & 0xffff) as i16 as i32, (lp.0 >> 16 & 0xffff) as i16 as i32);
                if let Some(i) = pane_of(h) {
                    tab_mouse(h, i, x, y, TabClick::Double);
                }
            }
            WM_MBUTTONUP if pane_of(h).is_some_and(|i| on_strip(h, i, lp)) => {
                let (x, y) = ((lp.0 & 0xffff) as i16 as i32, (lp.0 >> 16 & 0xffff) as i16 as i32);
                if let Some(i) = pane_of(h) {
                    tab_mouse(h, i, x, y, TabClick::Middle);
                }
            }
            WM_LBUTTONDOWN if pane_of(h).is_some_and(|i| on_strip(h, i, lp)) => {
                let (x, y) = ((lp.0 & 0xffff) as i16 as i32, (lp.0 >> 16 & 0xffff) as i16 as i32);
                if let Some(i) = pane_of(h) {
                    tab_mouse(h, i, x, y, TabClick::Left);
                }
            }
            WM_LBUTTONDBLCLK => {
                let (x, y) = ((lp.0 & 0xffff) as i16 as i32, (lp.0 >> 16 & 0xffff) as i16 as i32);
                let addr = addr_rect(h, app(|a| a.dpi));
                let on_addr = x >= addr.left && x < addr.right && y >= addr.top && y < addr.bottom;
                if let Some(i) = pane_of(h).filter(|_| !on_addr && !on_kind_icon(x, y)) {
                    set_active(i);
                    let was = app(|a| a.zoom);
                    toggle_zoom();
                    if app(|a| a.zoom) != was {
                        mouse_tip(TIP_ZOOM);
                    }
                }
            }
            // filter icon: file types; address bar crumbs (set_active already ran in pre_translate)
            WM_LBUTTONDOWN => {
                let (x, y) = ((lp.0 & 0xffff) as i16 as i32, (lp.0 >> 16 & 0xffff) as i16 as i32);
                match pane_of(h) {
                    Some(i) if on_kind_icon(x, y) => {
                        kind_menu(i);
                        head_rehover(h); // the menu may close with the pointer elsewhere
                    }
                    // the address icon: dragged, it carries this folder out; just pressed, it types a path as before
                    Some(i) => match icon_drag_place(h, i, x, y) {
                        Some(place) if drag_begins(h, x, y) => {
                            drag_folder_out(h, &place);
                            if IsWindow(Some(h)).as_bool() {
                                head_rehover(h); // the drag held the mouse: shade what is under it now
                            }
                        }
                        Some(_) => {
                            if let Some(i) = pane_of(h) {
                                crumb_click(h, i, x, y);
                            }
                        }
                        None => crumb_click(h, i, x, y),
                    },
                    None => {}
                }
            }
            WM_MOUSEMOVE => {
                let (x, y) = ((lp.0 & 0xffff) as i16 as i32, (lp.0 >> 16 & 0xffff) as i16 as i32);
                let k = pane_of(h).and_then(|i| crumb_at(h, i, x, y)).flatten().map(|(k, ..)| k);
                crumb_hover(h, k);
                let hot = head_hot_of(h, x, y);
                let buttons = wp.0 & 0x73 != 0; // MK_LBUTTON | MK_RBUTTON | MK_MBUTTON | MK_XBUTTON1 | MK_XBUTTON2
                tab_card_hover(h, hot, buttons); // first: a shown card moves on to this tab before head_hover
                head_hover(h, hot);
            }
            // only this pane's: another pane's hot target is already that pane's
            WM_MOUSELEAVE => {
                if app(|a| a.crumb_hot.is_some_and(|(w, _)| w == h)) {
                    crumb_hover(h, None);
                }
                if app(|a| a.head_hot.is_some_and(|(w, _)| w == h)) {
                    head_hover(h, None);
                }
            }
            WM_PAINT => paint_pane(h),
            // folder dropped on the top bar: still this pane's? then open it here, as ⇄ does
            WM_DROP_OPEN => {
                let queued = app(|a| {
                    let mine = a.drop_open.as_ref().is_some_and(|(w, i, _)| *w == h && a.panes[*i].as_ref().is_some_and(|p| p.hwnd == h));
                    if mine {
                        a.drop_open.take()
                    } else {
                        None
                    }
                });
                if let Some((_, i, item)) = queued {
                    browse_item(i, &item);
                    set_active(i);
                    focus_view(i);
                }
            }
            WM_KIDS => kids_show(h, wp.0),
            WM_FIELD_SPREAD => place_head(h), // follows the focus as it is by now
            // folder icon looked up: only the icon's square is repainted, nothing moves
            // (and the tab strip: the folder's tabs keep this icon for this run, IconMemo)
            WM_PANE_ICON => {
                let (changed, stored, dpi, i, n) = app(|a| {
                    let n = a.panes.len();
                    let Some(i) = a.panes.iter().position(|p| p.as_ref().is_some_and(|p| p.hwnd == h)) else { return (false, false, a.dpi, 0, n) };
                    let Some(p) = a.panes[i].as_mut() else { return (false, false, a.dpi, 0, n) };
                    let got = take_icon(p.ticket, wp.0 as u32, lp.0 as i32);
                    let new = got.filter(|&n| n != p.icon).map(|n| p.icon = n);
                    // the ticket matched: paths[i] is that folder
                    let stored = got.is_some_and(|n| a.tab_icons.put(&a.s.paths[i], n));
                    (new.is_some(), stored, a.dpi, i, n)
                });
                if let Some(r) = addr_icon(addr_rect(h, dpi), dpi).filter(|_| changed) {
                    _ = InvalidateRect(Some(h), Some(&r), false);
                }
                if tabs_on() {
                    if stored {
                        // other panes may hold this folder as a tab that is not current
                        (0..n).for_each(|k| repaint_tabs(k));
                    } else if changed {
                        repaint_tabs(i);
                    }
                }
            }
            WM_ERASEBKGND => return LRESULT(1), // paint_pane covers everything
            WM_DRAWITEM => {
                draw_button(&*(lp.0 as *const DRAWITEMSTRUCT));
                return LRESULT(1);
            }
            WM_CTLCOLOREDIT => return edit_colors(wp),
            WM_COMMAND => match ((wp.0 & 0xffff) as i32, ((wp.0 >> 16) & 0xffff) as u32) {
                // pill gets an accent outline while its edit has focus; a folded one spreads out meanwhile
                // and the status line says what the edit takes while it's typed in
                (id @ (ID_EDIT | ID_FILTER), code @ (EN_SETFOCUS | EN_KILLFOCUS)) => {
                    field_focus(h, id);
                    show_field_help(HWND(lp.0 as _), id, code == EN_SETFOCUS);
                }
                // the buttons only: the mouse's side buttons (WM_APPCOMMAND) share nav but are a shortcut already
                (ID_BACK, _) => {
                    if nav(SBSP_NAVIGATEBACK) {
                        mouse_tip(TIP_BACK);
                    }
                }
                (ID_FWD, _) => {
                    if nav(SBSP_NAVIGATEFORWARD) {
                        mouse_tip(TIP_FWD);
                    }
                }
                (ID_UP, _) => {
                    if nav(SBSP_PARENT) {
                        mouse_tip(TIP_UP);
                    }
                }
                (ID_OPEN_IN, _) => {
                    if let Some(i) = pane_of(h) {
                        open_in_menu(h, i, false, None);
                    }
                }
                (ID_FAV, _) => {
                    if let Some(i) = pane_of(h) {
                        toggle_fav(i);
                    }
                }
                // typing in the filter box applies after a pause: short, longer in a slow folder (filter_wait)
                (ID_FILTER, EN_CHANGE) => _ = SetTimer(Some(h), TIMER_FILTER, pane_of(h).map_or(FILTER_WAIT, |i| filter_typed(i)), None),
                _ => {}
            },
            WM_TIMER if wp.0 == TIMER_FILTER => match pane_of(h) {
                Some(i) => filter_tick(h, i),
                None => _ = KillTimer(Some(h), TIMER_FILTER),
            },
            // right-click on ← / →: recent folders; anywhere else as before
            WM_CONTEXTMENU if [ID_BACK, ID_FWD].iter().any(|&id| GetDlgItem(Some(h), id).is_ok_and(|b| b.0 as usize == wp.0)) => {
                if let Some(i) = pane_of(h) {
                    set_active(i);
                    recent_menu(i);
                }
            }
            // right-click on the header itself (not its buttons or fields): colour label; on the address pill: that
            // folder's Explorer menu; on a tab: that tab's menu
            WM_CONTEXTMENU if wp.0 == h.0 as usize => {
                let mut p = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: (lp.0 >> 16 & 0xffff) as i16 as i32 };
                let screen = p;
                _ = ScreenToClient(h, &mut p);
                let mut rc = RECT::default();
                _ = GetClientRect(h, &mut rc);
                let dpi = app(|a| a.dpi);
                let pg = pane_geo(rc.right, rc.bottom, dpi);
                let tab = |i: usize| {
                    let (wants, cur) = tab_wants_of(i);
                    match tab_hit(pg.tabs, &wants, cur, p.x, p.y, dpi) {
                        Some(TabHit::Tab(k) | TabHit::Close(k)) => Some(k),
                        _ => None,
                    }
                };
                match pane_of(h).filter(|_| lp.0 != -1).map(|i| (i, tab(i))) {
                    Some((i, Some(k))) => tab_menu(h, i, k, screen),
                    // the address pill: that folder's Explorer menu (colour rows at its bottom); else the colour menu
                    Some((i, None)) if p.y < pg.view.top => {
                        if !addr_menu(h, i, p, screen) {
                            tint_menu(h, i, screen);
                        }
                    }
                    _ => return DefWindowProcW(h, msg, wp, lp),
                }
            }
            // mouse side buttons
            WM_APPCOMMAND => match (lp.0 >> 16) & 0x0fff {
                1 => _ = nav(SBSP_NAVIGATEBACK),
                2 => _ = nav(SBSP_NAVIGATEFORWARD),
                _ => return DefWindowProcW(h, msg, wp, lp),
            },
            // Ctrl+G's menu: Ctrl+letter picks as the letter does
            WM_MENUCHAR => return go_menu_char(wp, lp).unwrap_or_else(|| DefWindowProcW(h, msg, wp, lp)),
            // the ⇄ menu's lit item: its help on the status line (Ctrl+G, recent folders and filter kinds say nothing)
            WM_MENUSELECT => {
                menu_select(wp, lp);
                return DefWindowProcW(h, msg, wp, lp);
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

// ---------- Win+Alt+E: Grids to the front from any app ----------

pub(crate) const HOTKEY_ID: i32 = 1;

// The new real state after a menu click: reg(wanted) registers / unregisters and says whether it is on now.
pub(crate) fn hotkey_flip(on: bool, reg: impl FnOnce(bool) -> bool) -> bool {
    reg(!on)
}

pub(crate) unsafe fn set_hotkey(main: HWND, on: bool) -> bool {
    if on {
        RegisterHotKey(Some(main), HOTKEY_ID, MOD_WIN | MOD_ALT | MOD_NOREPEAT, 'E' as u32).is_ok()
    } else {
        _ = UnregisterHotKey(Some(main), HOTKEY_ID);
        false
    }
}

// Front with the list ready for the keyboard; pressed while Grids is already in front: minimize.
// A modal dialog owned by main (save, colour, About) has disabled it: bring that forward, never minimize.
pub(crate) unsafe fn hotkey_pressed(main: HWND) {
    if IsWindowEnabled(main).as_bool() && GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) == main && !IsIconic(main).as_bool() {
        keep_focus(main);
        _ = ShowWindow(main, SW_MINIMIZE);
    } else {
        bring_front_to(main, true);
    }
}

// Win+Alt+E and the notification area icon: restored (shown too, if it was hidden there) and in front.
pub(crate) unsafe fn bring_front(main: HWND) {
    bring_front_to(main, false);
}

// `bring_front`; `to_mouse` (Win+Alt+E only: clicking the icon or the taskbar puts the mouse on the taskbar's
// monitor, not the one being looked at) also takes it to the monitor with the mouse (mouse_monitor below).
unsafe fn bring_front_to(main: HWND, to_mouse: bool) {
    // moved first, so it isn't restored on the other desktop for a moment; hidden (notification area), it can
    // only be moved once shown, so asked again then
    come_here(main);
    let mons = if to_mouse { mouse_monitor(main) } else { None };
    if app(|a| a.full.is_some()) {
        // full screen: back full screen (its restore rect is the monitor's), then to the mouse's monitor, filling it
        if IsIconic(main).as_bool() || !IsWindowVisible(main).as_bool() {
            _ = ShowWindow(main, SW_RESTORE);
            come_here(main);
        }
        if let Some((from, to)) = mons {
            full_move(main, from, to);
        }
    } else if IsIconic(main).as_bool() || !IsWindowVisible(main).as_bool() {
        // its restore rect taken there first, so it comes back on that monitor, not on the old one for a moment
        let max = app(|a| a.was_max);
        let target = mons.and_then(|(from, to)| place_restore(main, from, to));
        _ = ShowWindow(main, SW_RESTORE);
        come_here(main);
        if let Some(t) = target {
            if max && !IsZoomed(main).as_bool() {
                _ = ShowWindow(main, SW_MAXIMIZE); // Windows dropped WPF_RESTORETOMAXIMIZED with the new placement
            }
            settle_at(main, t);
        }
    } else if let Some((from, to)) = mons {
        move_shown(main, from, to);
    }
    if !IsWindowEnabled(main).as_bool() {
        let p = GetLastActivePopup(main);
        if p != main {
            _ = SetForegroundWindow(p);
        }
    } else {
        // refused (the taskbar button flashes instead): leave focus where it is
        if SetForegroundWindow(main).as_bool() && GetForegroundWindow() == main {
            focus_view(app(|a| a.s.active));
        }
    }
}

// ---------- Win+Alt+E: to the monitor with the mouse (as Windows Terminal's quake mode, or a launcher, opens there) ----------
// Same size on screen and about the same place (geometry.rs to_monitor), maximized if it was. Every failure leaves the
// window where it was; so does a modal dialog (main disabled), which would stay behind. Never inside app(): it runs
// after come_here, whose COM may pump messages, and the moves send WM_SIZE / WM_DPICHANGED.

unsafe fn mon_area(m: HMONITOR) -> Option<MonArea> {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if m.is_invalid() || !GetMonitorInfoW(m, &mut mi).as_bool() {
        return None;
    }
    Some(MonArea { mon: mi.rcMonitor, work: mi.rcWork, dpi: mon_dpi(m)? })
}

// (main's monitor, the mouse's) when switched on, main takes input and the mouse is on another monitor.
unsafe fn mouse_monitor(main: HWND) -> Option<(MonArea, MonArea)> {
    if !app(|a| a.s.to_mouse) || !IsWindowEnabled(main).as_bool() {
        return None;
    }
    let mut p = POINT::default();
    GetCursorPos(&mut p).ok()?;
    let to = MonitorFromPoint(p, MONITOR_DEFAULTTONULL);
    let from = MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST); // minimized: the monitor it restores on
    if to.is_invalid() || to == from {
        return None;
    }
    Some((mon_area(from)?, mon_area(to)?))
}

// rcNormalPosition (workspace coordinates of `m`) in screen coordinates.
fn normal_on_screen(r: RECT, m: MonArea) -> RECT {
    let (dx, dy) = (m.work.left - m.mon.left, m.work.top - m.mon.top);
    RECT { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy }
}

// Minimized or hidden in the notification area: its restore rect moved to `to`, still minimized (SW_SHOWMINIMIZED, the
// showCmd WPF_RESTORETOMAXIMIZED is kept with; a hidden one shows minimized until SW_RESTORE right after). Returns the
// screen rect it should restore to.
unsafe fn place_restore(main: HWND, from: MonArea, to: MonArea) -> Option<RECT> {
    let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    GetWindowPlacement(main, &mut wp).ok()?;
    wp.rcNormalPosition = normal_to_monitor(wp.rcNormalPosition, from, to);
    wp.showCmd = SW_SHOWMINIMIZED.0 as u32;
    SetWindowPlacement(main, &wp).ok()?;
    app(|a| a.arranged = None); // a half or quarter snap of the old monitor
    Some(normal_on_screen(wp.rcNormalPosition, to))
}

// Shown and not maximized: at screen rect `t` again if WM_DPICHANGED put Windows' scaled size on top of it. Up to two
// tries: a restore that happened on the old monitor crosses the DPI boundary with the first SetWindowPos, whose
// WM_DPICHANGED overwrites its size once more; by the second it is at the new monitor's DPI. Then noted for the
// autosave, which opens it there next time too.
unsafe fn settle_at(main: HWND, t: RECT) {
    if IsIconic(main).as_bool() || IsZoomed(main).as_bool() {
        return;
    }
    for _ in 0..2 {
        let mut r = RECT::default();
        if GetWindowRect(main, &mut r).is_err() || r == t {
            break;
        }
        _ = SetWindowPos(main, None, t.left, t.top, t.right - t.left, t.bottom - t.top, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    note_arranged(main);
}

// Shown: moved to `to`. Maximized, it is put back normal there and maximized again (a maximized window's placement
// alone may not take it to another monitor), so un-maximized later it is there too.
unsafe fn move_shown(main: HWND, from: MonArea, to: MonArea) {
    if IsZoomed(main).as_bool() {
        let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        if GetWindowPlacement(main, &mut wp).is_err() {
            return;
        }
        wp.rcNormalPosition = normal_to_monitor(wp.rcNormalPosition, from, to);
        (wp.showCmd, wp.flags) = (SW_SHOWNORMAL.0 as u32, WINDOWPLACEMENT_FLAGS(0));
        if SetWindowPlacement(main, &wp).is_ok() {
            settle_at(main, normal_on_screen(wp.rcNormalPosition, to));
            _ = ShowWindow(main, SW_MAXIMIZE);
        }
        return;
    }
    let mut r = RECT::default();
    if GetWindowRect(main, &mut r).is_err() {
        return;
    }
    let t = to_monitor(r, from.work, to.work, from.dpi, to.dpi);
    // position only first: WM_DPICHANGED applies Windows' scaled size there, then the final rect (an already scaled
    // size here would be scaled again by WM_DPICHANGED and drawn that big for a moment)
    _ = SetWindowPos(main, None, t.left, t.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    settle_at(main, t);
}

// ---------- virtual desktops: called from another one, Grids comes to it ----------
// Without this Windows switches to the desktop Grids is on, or only flashes its taskbar button. A process may
// move only its own windows (MoveWindowToDesktop), so a second start asks the running Grids by follow_msg.
// Every failure leaves things as they were. COM may pump messages: never called inside app() (state.rs).

// The message a second start sends first (main.rs); registered, so an older Grids just ignores it. 0 = failed.
pub(crate) fn follow_msg() -> u32 {
    static MSG: AtomicU32 = AtomicU32::new(0);
    match MSG.load(Ordering::Relaxed) {
        0 => {
            let m = unsafe { RegisterWindowMessageW(w!("Grids.FollowDesktop")) };
            MSG.store(m, Ordering::Relaxed);
            m
        }
        m => m,
    }
}

// Where a window goes: None = it stays (switched off, already on this desktop or shown on all, no desktop found).
pub(crate) fn desk_target(on: bool, here: bool, found: Option<GUID>) -> Option<GUID> {
    if !on || here {
        return None;
    }
    found
}

// A reference window's desktop is taken only if it is one of the real desktops Windows lists: a window shown
// on all desktops may report a special id, and moving Grids there would pin Grids too. No list: not taken.
pub(crate) fn desk_ok(id: GUID, known: &[GUID]) -> bool {
    id != GUID::zeroed() && known.contains(&id)
}

// The registry's list of desktops (VirtualDesktopIDs): 16-byte GUIDs back to back, as in memory.
pub(crate) fn desk_ids(b: &[u8]) -> Vec<GUID> {
    b.chunks_exact(16)
        .map(|c| GUID {
            data1: u32::from_le_bytes([c[0], c[1], c[2], c[3]]),
            data2: u16::from_le_bytes([c[4], c[5]]),
            data3: u16::from_le_bytes([c[6], c[7]]),
            data4: [c[8], c[9], c[10], c[11], c[12], c[13], c[14], c[15]],
        })
        .collect()
}

unsafe fn known_desktops() -> Vec<GUID> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY};
    let (mut buf, mut n) = ([0u8; 16 * 64], 16 * 64u32);
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");
    if RegGetValueW(HKEY_CURRENT_USER, key, w!("VirtualDesktopIDs"), RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as _), Some(&mut n)).is_err() {
        return Vec::new();
    }
    desk_ids(&buf[..(n as usize).min(buf.len())])
}

// The desktop of w, if w is an ordinary window of another app on the desktop in use: not the taskbar, the
// desktop itself, a tool window or a cloaked one (Windows 11 cloaks those of other desktops).
unsafe fn ref_desktop(vdm: &IVirtualDesktopManager, w: HWND, known: &[GUID]) -> Option<GUID> {
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    if w.is_invalid() || !IsWindowVisible(w).as_bool() {
        return None;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(w, Some(&mut pid));
    if pid == GetCurrentProcessId() || GetWindowLongPtrW(w, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
        return None;
    }
    let mut cloaked = 0u32;
    if DwmGetWindowAttribute(w, DWMWA_CLOAKED, &mut cloaked as *mut u32 as _, 4).is_err() || cloaked != 0 {
        return None;
    }
    let mut c = [0u16; 32];
    let n = GetClassNameW(w, &mut c) as usize;
    if matches!(String::from_utf16_lossy(&c[..n]).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
        return None;
    }
    if !vdm.IsWindowOnCurrentVirtualDesktop(w).ok()?.as_bool() {
        return None;
    }
    vdm.GetWindowDesktopId(w).ok().filter(|id| desk_ok(*id, known))
}

// The desktop in use, read off a reference window: the one in front, else the topmost usable one.
unsafe fn current_desktop(vdm: &IVirtualDesktopManager) -> Option<GUID> {
    let known = known_desktops();
    if known.is_empty() {
        return None;
    }
    if let Some(id) = ref_desktop(vdm, GetForegroundWindow(), &known) {
        return Some(id);
    }
    struct Find<'a>(&'a IVirtualDesktopManager, &'a [GUID], Option<GUID>);
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let f = &mut *(lp.0 as *mut Find);
        f.2 = ref_desktop(f.0, h, f.1);
        BOOL::from(f.2.is_none()) // found: stop
    }
    let mut f = Find(vdm, &known, None);
    _ = EnumWindows(Some(each), LPARAM(&mut f as *mut Find as isize));
    f.2
}

// w (a top-level window of Grids) moved to the desktop in use, when switched on and it is elsewhere.
pub(crate) unsafe fn follow_desktop(w: HWND) {
    let on = app(|a| a.s.bring_here);
    if !on {
        return;
    }
    let Ok(vdm) = CoCreateInstance::<_, IVirtualDesktopManager>(&VirtualDesktopManager, None, CLSCTX_ALL) else { return };
    let here = vdm.IsWindowOnCurrentVirtualDesktop(w).map_or(true, |b| b.as_bool()); // unknown: leave it
    let found = if here { None } else { current_desktop(&vdm) };
    if let Some(id) = desk_target(on, here, found) {
        _ = vdm.MoveWindowToDesktop(w, &id);
    }
}

// Main, and the dialog in front of it while it is disabled (it may not have followed its owner).
pub(crate) unsafe fn come_here(main: HWND) {
    follow_desktop(main);
    if !IsWindowEnabled(main).as_bool() {
        let p = GetLastActivePopup(main);
        if p != main {
            follow_desktop(p);
        }
    }
}

// F1, View > Help topics: the guide (guide.rs) in the UI language, in the default browser; no network needed.
pub(crate) unsafe fn open_help() {
    let ko = KO.load(Ordering::Relaxed);
    if let Err(why) = open_page(GUIDE_FILE, &guide_html(ko, env!("CARGO_PKG_VERSION")), ko) {
        warn(format!("{}: {why}", tr("Can't open the help page", "도움말을 열 수 없음")));
    }
}

// What changed in the running version: its release page on GitHub.
unsafe fn open_news() {
    let url = release_url(env!("CARGO_PKG_VERSION"));
    let r = ShellExecuteW(None, w!("open"), &HSTRING::from(url), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    if r.0 as isize <= 32 {
        warn(tr("Couldn't open the release page in a web browser", "웹 브라우저로 릴리스 페이지를 열지 못함").into());
    }
}

pub(crate) unsafe fn about(owner: HWND) {
    let text = format!(
        "Grids {}\n{}\n\n{}\n{HOME}",
        env!("CARGO_PKG_VERSION"),
        tr("Fast multi-pane file manager for Windows", "Windows용 빠른 다중 패널 파일 관리자"),
        tr("MIT License · © 2026 efww", "MIT 라이선스 · © 2026 efww"),
    );
    if ask_do(Some(owner), tr("About Grids", "Grids 정보"), &text, tr("&Open project page", "프로젝트 페이지 열기(&O)"), tr("Close", "닫기"), false, true) {
        ShellExecuteW(None, w!("open"), &HSTRING::from(HOME), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

// Toolbar buttons: id, accessible name, tooltip.
pub(crate) fn toolbar_tips() -> [(i32, &'static str, &'static str); 8] {
    [
        (ID_TB_LAYOUT, "", tr("Layout: click = even grid, drag = rows per column", "레이아웃: 클릭 = 균등, 끌기 = 열마다 칸 수")),
        (ID_TB_SAVE, tr("Save session", "세션 저장"), ""), // tooltip set by refresh_save_button
        (ID_TB_LOAD, tr("Load", "불러오기"), tr("Load a session (Ctrl+O)", "세션 불러오기 (Ctrl+O)")),
        (ID_TB_VIEW, tr("View", "보기"), tr("View (Alt or F10): hidden files · extensions · colours · language · help", "보기 (Alt 또는 F10): 숨김 파일 · 확장명 · 선택 색 · 언어 · 도움말")),
        (ID_TB_FAV, tr("Favourites", "즐겨찾기"), tr("Favourite folders (Ctrl+B, then 1 … 9) · Ctrl+Shift+B: add / remove this folder", "즐겨찾기 폴더 (Ctrl+B, 1 … 9) · Ctrl+Shift+B: 지금 폴더 추가 / 빼기")),
        (ID_TB_THEME, tr("Theme", "테마"), theme_tip()),
        (ID_TB_EV, tr("Search with Everything", "Everything으로 검색"), tr("Search with Everything (Ctrl+Shift+F)", "Everything으로 검색 (Ctrl+Shift+F)")),
        (ID_TB_MORE, tr("More drives and places", "드라이브·장소 더 보기"), tr("Drives and places that don't fit (Alt+F1)", "도구줄에 안 들어간 드라이브·장소 (Alt+F1)")),
    ]
}

// ---------- the toolbar from the keys (F6, as Explorer's toolbar or Office's ribbon) ----------

// A button of the top toolbar: main's own owner-drawn buttons (the panes' are theirs).
pub(crate) unsafe fn is_toolbar_button(h: HWND) -> bool {
    !h.0.is_null() && GetParent(h).ok() == Some(app(|a| a.main)) && is_icon_button(h)
}

// The toolbar buttons the keys step through, left to right: hidden ones (Everything not running, no update,
// drives and the bin squeezed out of a narrow window) are skipped.
pub(crate) unsafe fn toolbar_buttons() -> Vec<HWND> {
    let main = app(|a| a.main);
    let mut v: Vec<(i32, HWND)> = Vec::new();
    let mut c = GetWindow(main, GW_CHILD).unwrap_or_default();
    while !c.0.is_null() {
        if IsWindowVisible(c).as_bool() && is_icon_button(c) {
            let mut rc = RECT::default();
            _ = GetWindowRect(c, &mut rc);
            v.push((rc.left, c));
        }
        c = GetWindow(c, GW_HWNDNEXT).unwrap_or_default();
    }
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

// ←/→ step to the next button, wrapping at the ends; Home / End go to the first / last. n > 0.
pub(crate) fn toolbar_step(n: usize, cur: usize, vk: VIRTUAL_KEY) -> usize {
    match vk {
        VK_LEFT => (cur.min(n - 1) + n - 1) % n,
        VK_RIGHT => (cur + 1) % n,
        VK_HOME => 0,
        _ => n - 1,
    }
}

// The focus on a toolbar button, its ring on (the button repaints itself as it takes the focus).
unsafe fn toolbar_focus(b: HWND) {
    let id = GetDlgCtrlID(b);
    app(|a| (a.tb_kbd, a.tb_last) = (true, id));
    _ = SetFocus(Some(b));
    _ = InvalidateRect(Some(b), None, false);
}

// F6 into the toolbar: the button last picked from the keys, or the first when that one is gone or hidden.
pub(crate) unsafe fn focus_toolbar() {
    let bs = toolbar_buttons();
    let last = app(|a| a.tb_last);
    if let Some(&b) = bs.iter().find(|&&b| GetDlgCtrlID(b) == last).or(bs.first()) {
        toolbar_focus(b);
        kbd_tip_show(b);
    }
}

// The ring off (a mouse press, or the keys leaving the toolbar), the focused button repainted without it.
pub(crate) unsafe fn toolbar_ring_off() {
    kbd_tip_hide();
    if app(|a| std::mem::take(&mut a.tb_kbd)) {
        let f = GetFocus();
        if is_toolbar_button(f) {
            _ = InvalidateRect(Some(f), None, false);
        }
    }
}

thread_local! {
    // the toolbar button Enter went down on: it is pressed when Enter is let go there (toolbar_enter_up), so a
    // held Enter can't go on into the box or menu it opens (their own loops don't come through pre_translate)
    static TB_ENTER: Cell<Option<HWND>> = const { Cell::new(None) };
}

// A key on a focused toolbar button, with no Ctrl, Alt or Shift: ←/→, Home / End pick, Enter presses (on its
// release), Esc goes back to the active list. Space, Shift+F10 and the menu key stay the button's own (its
// click, the drive / Recycle Bin menu); any other key goes on to the shortcuts as before.
pub(crate) unsafe fn toolbar_key(m: &MSG) -> Option<bool> {
    let vk = VIRTUAL_KEY(m.wParam.0 as u16);
    let repeat = m.lParam.0 & (1 << 30) != 0;
    match vk {
        VK_LEFT | VK_RIGHT | VK_HOME | VK_END => {
            let bs = toolbar_buttons();
            let cur = bs.iter().position(|&b| b == m.hwnd).unwrap_or(0);
            if let Some(&b) = bs.get(toolbar_step(bs.len().max(1), cur, vk)) {
                toolbar_focus(b);
                kbd_tip_show(b);
            }
        }
        VK_RETURN => {
            if !repeat {
                TB_ENTER.set(Some(m.hwnd));
                // a button focused by a mouse press (save, theme, view) pressed from the keys: its ring on too
                if !app(|a| a.tb_kbd) {
                    toolbar_focus(m.hwnd);
                }
            }
        }
        VK_ESCAPE => {
            toolbar_ring_off();
            focus_view(app(|a| a.s.active));
        }
        _ => return None,
    }
    Some(true)
}

// Grids' main window losing the activation (WM_ACTIVATE): an Enter held over the switch presses nothing on its
// release, and the ring goes off when the keys had already left the toolbar (Ctrl+L, Ctrl+1, a drive's Enter).
// Still on a button, it stays: restore_focus comes back to that button.
pub(crate) unsafe fn toolbar_away() {
    TB_ENTER.set(None);
    kbd_tip_hide(); // always: the focus stays on the button over an Alt+Tab, and the tooltip is topmost
    if !is_toolbar_button(GetFocus()) {
        app(|a| a.tb_kbd = false);
    }
}

// Enter let go: the button it went down on is pressed if it still has the focus. The view button opens its
// menu with the first item lit, as Alt does, so a screen reader has an item to read.
pub(crate) unsafe fn toolbar_enter_up(m: &MSG) -> bool {
    let Some(b) = TB_ENTER.take() else { return false };
    if b != m.hwnd || GetFocus() != b || !is_toolbar_button(b) {
        return false;
    }
    kbd_tip_hide(); // not over the menu or box the press opens
    if GetDlgCtrlID(b) == ID_TB_VIEW {
        view_menu_key();
    } else {
        SendMessageW(b, BM_CLICK, None, None);
    }
    true
}

// ---------- the picked toolbar button's tooltip (as WinUI's tooltips on keyboard focus, Office's ScreenTips) ----------

thread_local! {
    // the button the keyboard tooltip is up under, if it is up (main: Shift+F1's words; null: the status line's note)
    static KBD_TIP_AT: Cell<Option<HWND>> = const { Cell::new(None) };
}

// The tooltip saying the whole of a note the status line (screen rect `rc`) cuts short, under it or `above`.
pub(crate) unsafe fn note_tip_show(words: &str, rc: RECT, above: bool) {
    let mut buf: Vec<u16> = words.encode_utf16().chain([0]).collect();
    kbd_tip_text(HWND::default(), rc, above, &mut buf);
}

// Whether the tooltip is up, and if so whether it is note_tip_show's.
pub(crate) fn note_tip_up() -> Option<bool> {
    KBD_TIP_AT.get().map(|at| at.0.is_null())
}

// The keyboard tooltip's one tool: placed by Grids (track, absolute), see-through to clicks.
fn kbd_tool(main: HWND, text: PWSTR) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_TRACK | TTF_ABSOLUTE | TTF_TRANSPARENT,
        hwnd: main,
        uId: 1,
        lpszText: text,
        ..Default::default()
    }
}

// Made once with main, styled as the mouse's tooltip but shown at once (no animation, no fade). None: no tooltip.
pub(crate) unsafe fn make_kbd_tip(main: HWND) -> HWND {
    let style = WS_POPUP | WINDOW_STYLE(0x01 | 0x02 | 0x10 | 0x20); // TTS_ALWAYSTIP | TTS_NOPREFIX | TTS_NOANIMATE | TTS_NOFADE
    let Ok(t) = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, None, style, 0, 0, 0, 0, Some(main), None, None, None) else {
        return HWND::default();
    };
    let ti = kbd_tool(main, PWSTR(w!("").0 as *mut u16));
    SendMessageW(t, TTM_ADDTOOLW, None, Some(LPARAM(&ti as *const _ as isize)));
    t
}

/// Where the tooltip goes (its top-left, screen): centred under the button, above it when there is no room
/// below, kept inside the work area left to right. `size` is the tooltip's (w, h).
pub(crate) fn kbd_tip_place(btn: RECT, size: (i32, i32), work: RECT, gap: i32) -> (i32, i32) {
    let (w, h) = size;
    let x = ((btn.left + btn.right) / 2 - w / 2).min(work.right - w).max(work.left);
    let below = btn.bottom + gap;
    let y = if below + h <= work.bottom { below } else { (btn.top - gap - h).max(work.top) };
    (x, y)
}

// The tooltip under toolbar button `b`, saying what the mouse's tooltip says on it now (session name, unsaved,
// drive kind, bin contents, update): nothing is shown when that says nothing.
pub(crate) unsafe fn kbd_tip_show(b: HWND) {
    let mut rc = RECT::default();
    _ = GetWindowRect(b, &mut rc);
    match mouse_tip_of(b) {
        Some(mut buf) => kbd_tip_text(b, rc, false, &mut buf),
        None => kbd_tip_hide(),
    }
}

// What the mouse's tooltip says on control `b` (as tip_text put it there: its tool is under b's parent), with the
// closing nul; None when it says nothing.
unsafe fn mouse_tip_of(b: HWND) -> Option<Vec<u16>> {
    let tips = app(|a| a.tip);
    if tips.0.is_null() {
        return None;
    }
    let mut buf = vec![0u16; 1024];
    let mut q = TTTOOLINFOW {
        cbSize: size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_IDISHWND,
        hwnd: GetParent(b).unwrap_or_default(),
        uId: b.0 as usize,
        lpszText: PWSTR(buf.as_mut_ptr()),
        ..Default::default()
    };
    SendMessageW(tips, TTM_GETTEXTW, Some(WPARAM(buf.len())), Some(LPARAM(&mut q as *mut _ as isize)));
    (buf[0] != 0).then_some(buf)
}

// The keyboard tooltip saying `buf` (nul-ended) under screen rect `rc` (`above`: over it, room below or not), until
// the next key or click; `at` is what kbd_tip_key keeps it for (a toolbar button: ←/→ move it on).
unsafe fn kbd_tip_text(at: HWND, rc: RECT, above: bool, buf: &mut [u16]) {
    let (main, kt, dpi) = app(|a| (a.main, a.kbd_tip, a.dpi));
    if kt.0.is_null() {
        return;
    }
    // the work area of the monitor the button is on, not the primary one
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let work = if GetMonitorInfoW(MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() && mi.rcWork.right > mi.rcWork.left {
        mi.rcWork
    } else {
        RECT { left: i32::MIN / 2, top: i32::MIN / 2, right: i32::MAX / 2, bottom: i32::MAX / 2 }
    };
    let work = if above { RECT { bottom: rc.bottom, ..work } } else { work }; // no room left below
    // long drive / bin lines wrap instead of running off the screen
    let max_w = (480 * dpi / 96).min((work.right - work.left) / 10 * 9).max(1);
    SendMessageW(kt, TTM_SETMAXTIPWIDTH, None, Some(LPARAM(max_w as isize)));
    let ti = kbd_tool(main, PWSTR(buf.as_mut_ptr()));
    let tl = Some(LPARAM(&ti as *const _ as isize));
    SendMessageW(kt, TTM_UPDATETIPTEXTW, None, tl);
    let gap = 4 * dpi / 96;
    let track = |size: (i32, i32)| {
        let (x, y) = kbd_tip_place(rc, size, work, gap);
        let at = (x as u32 & 0xffff) | ((y as u32 & 0xffff) << 16);
        SendMessageW(kt, TTM_TRACKPOSITION, None, Some(LPARAM(at as isize)));
    };
    let bubble = SendMessageW(kt, TTM_GETBUBBLESIZE, None, tl).0 as u32;
    let size = ((bubble & 0xffff) as i32, (bubble >> 16 & 0xffff) as i32);
    track(size);
    SendMessageW(kt, TTM_TRACKACTIVATE, Some(WPARAM(1)), tl);
    KBD_TIP_AT.set(Some(at));
    // no size before it was shown: measured on screen, then put in its place
    if size.0 == 0 || size.1 == 0 {
        let mut tr = RECT::default();
        if GetWindowRect(kt, &mut tr).is_ok() {
            track((tr.right - tr.left, tr.bottom - tr.top));
        }
    }
}

// The keyboard tooltip gone, if it is up.
pub(crate) unsafe fn kbd_tip_hide() {
    if KBD_TIP_AT.take().is_none() {
        return;
    }
    let (main, kt) = app(|a| (a.main, a.kbd_tip));
    if !kt.0.is_null() {
        let ti = kbd_tool(main, PWSTR::null());
        SendMessageW(kt, TTM_TRACKACTIVATE, Some(WPARAM(0)), Some(LPARAM(&ti as *const _ as isize)));
    }
}

// A key going down: the tooltip stays only for ←/→, Home / End on a toolbar button with no modifier (those
// move it to the next button); any other key hides it, Space, Shift+F10 and the menu key included (their menu
// opens right under the button), as do Ctrl+L, Ctrl+1, Alt / F10 and Ctrl's keycaps.
pub(crate) unsafe fn kbd_tip_key(m: &MSG, vk: VIRTUAL_KEY, no_mods: bool) {
    if KBD_TIP_AT.get().is_some() && !(no_mods && matches!(vk, VK_LEFT | VK_RIGHT | VK_HOME | VK_END) && is_toolbar_button(m.hwnd)) {
        kbd_tip_hide();
    }
}

// ---------- Shift+F1: "What's this?" (Windows' ? button, Office's and Visual Studio's Shift+F1) ----------

// A part of the window with no tooltip of its own to say what it does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum HelpArea {
    Header,
    Address,
    Edit,
    Filter,
    Tabs,
    List,
    Tree,
    Status,
    Border,
    Toolbar,
}

/// What `area` does with the mouse and which keys do the same, one line, English or Korean.
pub(crate) fn help_text(area: HelpArea, ko: bool) -> &'static str {
    use HelpArea::*;
    let (en, k) = match area {
        Edit => return field_desc(ID_EDIT, ko),
        Filter => return field_desc(ID_FILTER, ko),
        Header => (
            "Pane header: double-click to maximize or restore this pane (Ctrl+Shift+M) · right-click: colour label · its number: Ctrl+1 … 9",
            "패널 머리줄: 더블클릭하면 이 패널 크게 보기·되돌리기 (Ctrl+Shift+M) · 오른쪽 클릭: 색 표시 · 왼쪽 번호: Ctrl+1 … 9",
        ),
        Address => (
            "Address bar: click a folder name to go there, the empty part to type a path (Ctrl+L) · right-click: the folder's menu · drag the icon: the folder out",
            "주소 칸: 폴더 이름을 누르면 그곳으로, 빈 곳을 누르면 경로 입력 (Ctrl+L) · 오른쪽 클릭: 그 폴더 메뉴 · 아이콘 끌기: 폴더를 밖으로",
        ),
        Tabs => (
            "Tabs: click to switch · double-click the empty part: new tab (Ctrl+T) · middle click: close (Ctrl+W) · right-click: the tab's menu",
            "탭: 누르면 전환 · 빈 곳 더블클릭: 새 탭 (Ctrl+T) · 가운데 클릭: 닫기 (Ctrl+W) · 오른쪽 클릭: 탭 메뉴",
        ),
        List => (
            "File list: Space or F3: preview · /: quick find · Insert: select and move on · Ctrl+M: copy or move to another pane",
            "파일 목록: Space나 F3: 미리보기 · /: 빠른 찾기 · Insert: 선택하고 다음으로 · Ctrl+M: 다른 패널로 복사·이동",
        ),
        Tree => (
            "Folder tree: click a folder to open it in the active pane · drag its right edge to widen it · Ctrl+Shift+E: hide or show",
            "폴더 트리: 폴더를 누르면 지금 패널에서 열기 · 오른쪽 가장자리를 끌어 너비 조절 · Ctrl+Shift+E: 숨기기·보이기",
        ),
        Status => (
            "Status line: what just happened · click it for the recent notifications, to cancel a waiting copy, or to turn the PC off when all are done (Ctrl+Shift+I)",
            "상태줄: 방금 일어난 일 · 누르면 최근 알림, 기다리는 복사 취소, 모두 끝나면 PC 끄기 (Ctrl+Shift+I)",
        ),
        Border => (
            "Border between panes: drag to resize (it snaps in line with other panes, hold Shift to move it freely) · double-click: back to even sizes · Ctrl+Alt+← / → / ↑ / ↓: move it from the keys · Ctrl+Alt+Enter: this pane wide, all even, as before",
            "패널 사이 경계: 끌어서 크기 조절 (가까이 가면 다른 패널과 줄이 맞게 붙음, Shift를 누르면 자유롭게) · 더블클릭: 같은 크기로 · Ctrl+Alt+← / → / ↑ / ↓: 키보드로 옮기기 · Ctrl+Alt+Enter: 지금 패널 넓게, 모두 고르게, 원래대로",
        ),
        Toolbar => (
            "Top toolbar: layout, sessions, favourites, drives and places (in a narrow window the rest behind …) · F6: reach it from the keys · Alt+F1: drives menu",
            "상단 도구줄: 레이아웃·세션·즐겨찾기·드라이브·장소 (창이 좁으면 나머지는 … 버튼 안에) · F6: 키보드로 가기 · Alt+F1: 드라이브 메뉴",
        ),
    };
    if ko {
        k
    } else {
        en
    }
}

// Which part of Grids window `w` (under screen point `pt`) is; None off the main window's client area.
unsafe fn help_area(w: HWND, pt: POINT) -> Option<HelpArea> {
    use HelpArea::*;
    let (main, tree, dpi) = app(|a| (a.main, a.tree_hwnd, a.dpi));
    if !tree.0.is_null() && (w == tree || IsChild(tree, w).as_bool()) {
        return Some(Tree);
    }
    if let Some(p) = pane_of(w).and_then(|i| app(|a| a.panes[i].as_ref().map(|p| p.hwnd))) {
        if w != p {
            let own = GetParent(w).ok() == Some(p);
            return Some(match GetDlgCtrlID(w) {
                ID_EDIT if own => Edit,
                ID_FILTER if own => Filter,
                _ => List,
            });
        }
        let mut c = pt;
        _ = ScreenToClient(p, &mut c);
        let pg = pane_geo_of(p, dpi);
        let on = |r: RECT| inside(r, c.x, c.y);
        return Some(if on(pg.tabs) {
            Tabs
        } else if on(pg.addr) {
            Address
        } else if on(pg.filt) {
            Filter
        } else if c.y < pg.view.top {
            Header
        } else {
            List
        });
    }
    let (mut c, mut cr) = (pt, RECT::default());
    _ = ScreenToClient(main, &mut c);
    _ = GetClientRect(main, &mut cr);
    if !inside(cr, c.x, c.y) {
        return None;
    }
    Some(app(|a| {
        let g = geo(a);
        if inside(status_rect(&g), c.x, c.y) {
            Status
        } else if c.y < g.top && hit(&g, c.x, c.y).is_none() {
            Toolbar
        } else {
            Border // a splitter, or the gaps around the plates
        }
    }))
}

// Shift+F1 or View > What's this?: the cursor turns to a question mark and the next click says what is there.
// Not mid splitter drag or Ctrl+Alt+arrow, nor while a dialog or another window of Grids is in front.
pub(crate) unsafe fn help_pick_start() {
    let (main, busy) = app(|a| (a.main, a.drag.is_some() || a.nudge.is_some() || a.sizing || a.help_pick));
    if busy || !IsWindowEnabled(main).as_bool() || GetActiveWindow() != main || !GetCapture().is_invalid() {
        return;
    }
    kbd_tip_hide();
    SetCapture(main); // every click of this thread's windows comes to main (another app's ends it: WM_ACTIVATEAPP)
    app(|a| a.help_pick = true);
    SetCursor(LoadCursorW(None, IDC_HELP).ok());
    set_note(tr("Click what you want explained · Enter: the focused one · Esc: cancel", "설명을 볼 곳을 누르세요 · Enter: 지금 포커스 · Esc: 취소").into());
}

// The mode off and the mouse let go, if it was on.
pub(crate) unsafe fn help_pick_end() {
    if app(|a| std::mem::take(&mut a.help_pick)) && GetCapture() == app(|a| a.main) {
        _ = ReleaseCapture();
    }
}

// What `w` is, said under screen rect `rc` (its top middle is the point looked at) and on the status line, so a
// screen reader reads it and Recent notifications keeps it: the mouse tooltip's words where it has one (toolbar
// and pane buttons), else help_text. Another window of Grids (shortcut window, preview): nothing.
unsafe fn help_explain(w: HWND, rc: RECT) {
    let main = app(|a| a.main);
    if w.0.is_null() || GetAncestor(w, GA_ROOT) != main {
        return;
    }
    let area = help_area(w, POINT { x: (rc.left + rc.right) / 2, y: rc.top });
    let ko = KO.load(Ordering::Relaxed);
    let text = match (area, mouse_tip_of(w)) {
        (Some(a @ (HelpArea::Edit | HelpArea::Filter)), _) | (Some(a), None) => help_text(a, ko).to_string(),
        (_, Some(t)) => String::from_utf16_lossy(&t[..t.iter().position(|&c| c == 0).unwrap_or(0)]),
        (None, None) => return,
    };
    let mut buf: Vec<u16> = text.encode_utf16().chain([0]).collect();
    kbd_tip_text(main, rc, false, &mut buf);
    set_note(text);
}

// pre_translate's first look at each message: while picking, a left click is explained (the capture goes with its
// release, main's WM_LBUTTONUP, so nothing under it gets that), a right or middle click or Esc cancels, Enter
// explains the focused control; any other key ends the mode and goes on as ever. True: swallowed.
pub(crate) unsafe fn help_pick_input(m: &MSG) -> bool {
    if !app(|a| a.help_pick) {
        return false;
    }
    match m.message {
        WM_MOUSEMOVE => {
            SetCursor(LoadCursorW(None, IDC_HELP).ok()); // no WM_SETCURSOR while captured
            true
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            app(|a| a.help_pick = false);
            kbd_tip_hide();
            let s = app(|a| a.dpi) / 6; // under the arrow's tip, not over it
            help_explain(WindowFromPoint(m.pt), RECT { left: m.pt.x, top: m.pt.y, right: m.pt.x, bottom: m.pt.y + s });
            true
        }
        WM_RBUTTONDOWN | WM_RBUTTONDBLCLK | WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => true,
        WM_RBUTTONUP | WM_MBUTTONUP => {
            help_pick_end();
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = VIRTUAL_KEY(m.wParam.0 as u16);
            // Shift+F1's own keys held (and their repeats), or Alt on its way to the view menu: still picking
            if m.lParam.0 & (1 << 30) != 0 || matches!(vk, VK_SHIFT | VK_CONTROL | VK_MENU) {
                return false;
            }
            help_pick_end();
            match vk {
                VK_ESCAPE => true,
                VK_RETURN => {
                    let w = GetFocus();
                    let mut rc = RECT::default();
                    _ = GetWindowRect(w, &mut rc);
                    rc.bottom = rc.bottom.min(rc.top + app(|a| a.dpi) / 3); // a list's tip near its top, not under it
                    help_explain(w, rc);
                    true
                }
                _ => false,
            }
        }
        _ => false,
    }
}

// What a screen reader calls the layout button: "Layout 2×2", not the bare grid its face shows.
pub(crate) unsafe fn layout_a11y(b: HWND) {
    a11y_name(b, Some(&format!("{} {}", tr("Layout", "레이아웃"), text_of(b))));
}

// ---------- drive buttons (top toolbar) ----------

pub(crate) fn mask_letters(mask: u32) -> Vec<u8> {
    (0..26u8).filter(|k| mask >> k & 1 != 0).map(|k| b'A' + k).collect()
}

// Drive letter of a folder path ("d:\x" -> D); UNC, shell and search locations have none.
pub(crate) fn drive_of(path: &str) -> Option<u8> {
    drive_letter(path).map(|(c, _)| c)
}

// The drive's kind only: reading a volume label can wait on a sleeping disk or a dead share. A local drive's
// free space follows its name once the space worker has it (`space`: free, total); `locked`: by BitLocker.
pub(crate) fn drive_tip(c: u8, kind: u32, space: Option<(u64, u64)>, locked: bool) -> String {
    let name = drive_kind(kind, KO.load(Ordering::Relaxed));
    if locked {
        let menu = tr("Right-click: drive menu (Eject, Properties)", "오른쪽 클릭: 드라이브 메뉴(꺼내기·속성)");
        return format!("{name} ({}:) · {} · {menu}", c as char, locked_words(KO.load(Ordering::Relaxed)));
    }
    let free = space.filter(|s| s.1 > 0).map_or(String::new(), |(f, t)| format!(" · {}", space_words(KO.load(Ordering::Relaxed), f, t)));
    format!(
        "{name} ({}:){free} — {}",
        c as char,
        tr(
            "open in the active pane · Drop files: copy / move · Right-click: drive menu (Eject, Properties)",
            "지금 패널에서 열기 · 끌어 놓기: 복사·이동 · 오른쪽 클릭: 드라이브 메뉴(꺼내기·속성)"
        )
    )
}

// What a locked drive's tooltip and Alt+F1 row say in place of its free space.
fn locked_words(ko: bool) -> &'static str {
    let (en, k) = ("Locked (BitLocker) — click to unlock", "잠김 (BitLocker) — 누르면 잠금 해제");
    if ko { k } else { en }
}

// A drive kind's name (GetDriveTypeW), for its button's tooltip and the Alt+F1 menu.
pub(crate) fn drive_kind(kind: u32, ko: bool) -> &'static str {
    let (en, k) = match kind {
        2 => ("Removable drive", "이동식 드라이브"),
        3 => ("Local disk", "로컬 디스크"),
        4 => ("Network drive", "네트워크 드라이브"),
        5 => ("CD/DVD drive", "CD/DVD 드라이브"),
        _ => ("Drive", "드라이브"),
    };
    if ko { k } else { en }
}

// ---------- Alt+F1: the top toolbar's drives and places as a menu (Total Commander's Alt+F1 drive list) ----------

// Alt+F1's rows in the toolbar's order: each drive underlined by its letter, with its kind and a local drive's free
// space (or that BitLocker has it locked, the last of a drive's four); then the phones, WSL, network locations and
// clouds (`others`' names) numbered 1 … 9, later ones with no key (a figure space first, so Windows' first-letter match can't take a missing drive's letter); then
// Map network drive… on = (no Shift, unlike +) and the Recycle Bin on 0. None: a separator.
pub(crate) fn place_rows(drives: &[(u8, u32, Option<(u64, u64)>, bool)], others: &[String], ko: bool) -> Vec<Option<String>> {
    let mut rows: Vec<Option<String>> = drives
        .iter()
        .map(|&(c, kind, space, locked)| {
            let free = if locked {
                format!("\t{}", locked_words(ko))
            } else {
                space.filter(|s| s.1 > 0).map_or(String::new(), |(f, t)| format!("\t{}", space_words(ko, f, t)))
            };
            Some(format!("&{}:  {}{free}", c as char, drive_kind(kind, ko)))
        })
        .collect();
    for (k, name) in others.iter().enumerate() {
        if k == 0 && !rows.is_empty() {
            rows.push(None);
        }
        let name = name.replace('&', "&&");
        rows.push(Some(if k < 9 { format!("&{}  {name}", k + 1) } else { format!("\u{2007}  {name}") }));
    }
    if !rows.is_empty() {
        rows.push(None);
    }
    rows.push(Some(if ko { "&=  네트워크 드라이브 연결…" } else { "&=  Map network drive…" }.into()));
    rows.push(Some(format!("&0  {}", bin_label(ko))));
    rows
}

// Where an Alt+F1 row goes. Names and paths are copies taken as the menu opens: a button may go (or the toolbar's
// lists shift) while the menu is up, and a drive gone since says so (open_drive).
enum PlaceGo {
    Drive(u8),
    Folder(String, String),      // a phone or cloud folder: name, path
    Wake(String, String, String), // a WSL distribution or network location: name, path, the "starting…" note
    Map,                          // Windows' Map network drive window (map_drive)
    Bin,
}

thread_local! {
    // when the … button's menu closed with the button pressed on it (GetTickCount): that press's click doesn't reopen it
    static MORE_CLOSED: Cell<Option<u32>> = const { Cell::new(None) };
}

// The toolbar's … button: Alt+F1's menu for the active pane, under the button.
pub(crate) unsafe fn more_click() {
    use windows::Win32::System::SystemInformation::GetTickCount;
    let Ok(b) = GetDlgItem(Some(app(|a| a.main)), ID_TB_MORE) else { return };
    if MORE_CLOSED.take().is_some_and(|t| GetTickCount().wrapping_sub(t) < 2000) {
        return;
    }
    let mut rc = RECT::default();
    _ = GetWindowRect(b, &mut rc);
    place_menu(app(|a| a.s.active), Some(POINT { x: rc.left, y: rc.bottom }));
    // a click on the button closed the menu: as it is let go it would open the menu again
    let mut pt = POINT::default();
    // the primary button is the physical right one when the mouse buttons are swapped
    let primary = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
    if GetAsyncKeyState(primary.0 as i32) < 0 && GetCursorPos(&mut pt).is_ok() && WindowFromPoint(pt) == b {
        MORE_CLOSED.set(Some(GetTickCount()));
    }
}

// Alt+F1 (pressed in pane i): the menu under the pane's address bar (or at `at`, from the toolbar's … button); the
// row picked opens in that pane, as a click on its toolbar button does. Only what is in memory: no disk, share or
// volume label is read for it.
pub(crate) unsafe fn place_menu(i: usize, at: Option<POINT>) {
    let Some(h) = app(|a| a.panes[i].as_ref().map(|p| p.hwnd)) else { return };
    let ko = KO.load(Ordering::Relaxed);
    let (dpi, here, drives, others) = app(|a| {
        let drives: Vec<_> = a.drives.iter().map(|d| (d.0, d.1, a.drive_space[(d.0 - b'A') as usize], a.locked >> (d.0 - b'A') & 1 != 0)).collect();
        let mut others: Vec<(String, PlaceGo, i32)> = Vec::new();
        for d in &a.devices {
            let name = device_label(&d.reg.name);
            others.push((name.clone(), PlaceGo::Folder(name, d.reg.parse.clone()), d.reg.ix));
        }
        for w in &a.wsls {
            let n = w.reg.name.clone();
            others.push((n.clone(), PlaceGo::Wake(n.clone(), wsl_path(&n), wsl_starting(ko, &n)), w.ix));
        }
        for n in &a.nets {
            let name = n.reg.name.clone();
            others.push((name.clone(), PlaceGo::Wake(name.clone(), n.reg.path.clone(), net_connecting(ko, &name)), drive_icon(4)));
        }
        for c in &a.clouds {
            others.push((c.reg.name.clone(), PlaceGo::Folder(c.reg.name.clone(), c.reg.path.clone()), if c.ix >= 0 { c.ix } else { folder_icon() }));
        }
        (a.dpi, drive_of(&a.s.paths[i]), drives, others)
    });
    let names: Vec<String> = others.iter().map(|o| o.0.clone()).collect();
    let rows = place_rows(&drives, &names, ko);
    // each row's place and icon, in rows' order (separators left out)
    let mut goes: Vec<(PlaceGo, i32)> = drives.iter().map(|d| (PlaceGo::Drive(d.0), drive_icon(d.1))).collect();
    goes.extend(others.into_iter().map(|o| (o.1, o.2)));
    cache_drive_icon(4); // the network drive's stock icon: asked once, no drive looked at
    goes.push((PlaceGo::Map, drive_icon(4)));
    goes.push((PlaceGo::Bin, bin_icon()));
    let mut icons = MenuIcons::new(dpi); // dropped after DestroyMenu
    let Ok(menu) = CreatePopupMenu() else { return };
    let mut k = 0;
    for r in &rows {
        let Some(label) = r else {
            _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            continue;
        };
        let mine = matches!(goes[k].0, PlaceGo::Drive(c) if Some(c) == here);
        _ = AppendMenuW(menu, if mine { MF_STRING | MF_CHECKED } else { MF_STRING }, k + 1, &HSTRING::from(label.as_str()));
        icons.put(menu, k + 1, goes[k].1);
        if mine {
            _ = SetMenuDefaultItem(menu, k as u32 + 1, 0); // bold too: with an icon the check may show only as a frame
        }
        k += 1;
    }
    let mut rc = RECT::default();
    if let Some(e) = pane_ctl(i, ID_EDIT) {
        _ = GetWindowRect(e, &mut rc);
    }
    let at = at.unwrap_or(POINT { x: rc.left, y: rc.bottom });
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, at.x, at.y, None, h, None).0;
    _ = DestroyMenu(menu);
    let Some((go, _)) = (pick > 0).then(|| goes.into_iter().nth(pick as usize - 1)).flatten() else { return };
    // the toolbar's actions open in the active pane
    if app(|a| a.s.active) != i {
        set_active(i);
    }
    match go {
        PlaceGo::Drive(c) => open_drive(c),
        PlaceGo::Folder(name, path) => open_cloud_at(&name, &path),
        PlaceGo::Wake(name, path, note) => wake_place(name, path, note, None),
        PlaceGo::Map => map_drive(i, share_root(&app(|a| a.s.paths[i].clone()))),
        PlaceGo::Bin => open_bin(),
    }
}

pub(crate) fn space_words(ko: bool, free: u64, total: u64) -> String {
    let (f, t) = (human(free), human(total));
    if ko {
        format!("남은 공간 {f} / 전체 {t}")
    } else {
        format!("{f} free of {t}")
    }
}

// ---------- how full each local drive is (the bars under the drive buttons) ----------
// Windows Explorer's This PC tiles, the Files app's sidebar and Directory Opus' drive buttons show it per drive;
// the status line only has the active pane's. One worker asks the fixed and removable drives one after another
// (a network share or a CD drive can hang the call: those get no bar), each answer posted as it comes, so a slow
// drive never holds back the bars before it. One round at a time; asked meanwhile, it goes once more.
// Asked at startup and when drive letters come or go (refresh_drives), after a copy or move Grids ran
// (copy_done_msg), and when Grids comes to the front (at most every 10 s). The status line's own answers for a
// local drive count too (disk_done). Known limit: a removable drive that never answers holds the worker, so the
// bars stop changing; the window never waits.

pub(crate) const WM_DRIVE_SPACE: u32 = WM_APP + 74; // from the space worker: the answers wait in SPACE_JOB.got

struct SpaceJob {
    want: Option<Vec<u8>>, // the letters of the next round; the worker takes them
    busy: bool,            // the worker runs
    // answers not yet taken by the window: letter, (free, total) or None = failed, locked by BitLocker
    got: Vec<(u8, Option<(u64, u64)>, bool)>,
    at: Option<Instant>, // when a round was last asked
}

static SPACE_JOB: Mutex<SpaceJob> = Mutex::new(SpaceJob { want: None, busy: false, got: Vec::new(), at: None });

fn space_job() -> std::sync::MutexGuard<'static, SpaceJob> {
    SPACE_JOB.lock().unwrap_or_else(|e| e.into_inner())
}

// `throttle`: not again within 10 s of the last round asked (Grids coming to the front).
pub(crate) unsafe fn ask_space(throttle: bool) {
    let (main, letters) = app(|a| (a.main.0 as usize, a.drives.iter().filter(|d| matches!(d.1, 2 | 3)).map(|d| d.0).collect::<Vec<_>>()));
    if letters.is_empty() {
        return;
    }
    let mut j = space_job();
    if throttle && j.at.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
        return;
    }
    j.at = Some(Instant::now());
    j.want = Some(letters);
    if std::mem::replace(&mut j.busy, true) {
        return; // the running worker takes the new round after its own
    }
    drop(j);
    if std::thread::Builder::new().spawn(move || space_worker(main)).is_err() {
        space_job().busy = false;
    }
}

fn space_worker(main: usize) {
    loop {
        let letters = {
            let mut j = space_job();
            let Some(l) = j.want.take() else {
                j.busy = false;
                return;
            };
            l
        };
        for c in letters {
            let (space, locked) = drive_room(c);
            space_job().got.push((c, space, locked));
            _ = unsafe { PostMessageW(Some(HWND(main as _)), WM_DRIVE_SPACE, WPARAM(0), LPARAM(0)) };
        }
    }
}

// Drive `c`'s (free, total), None = failed, and whether it failed as BitLocker has the drive locked. May wait on the disk.
fn drive_room(c: u8) -> (Option<(u64, u64)>, bool) {
    let (mut free, mut total) = (0, 0);
    let root = HSTRING::from(format!("{}:\\", c as char));
    match unsafe { GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut total), None) } {
        Ok(()) => (Some((free, total)), false),
        Err(e) => (None, is_locked(e.code())),
    }
}

// FVE_E_LOCKED_VOLUME: "This drive is locked by BitLocker Drive Encryption". Not ready, denied and the like are not.
pub(crate) fn is_locked(code: HRESULT) -> bool {
    code.0 as u32 == 0x8031_0000
}

// WM_DRIVE_SPACE on the main window. The one place a locked drive is seen unlocked: the panes waiting for it open it.
pub(crate) unsafe fn space_msg() {
    let got = std::mem::take(&mut space_job().got);
    for (c, v, locked) in got {
        let opens = v.is_some() && app(|a| a.locked >> (c - b'A') & 1 != 0);
        if opens {
            let main = app(|a| a.main);
            let (enabled, menu, busy) = hold_state(main);
            if defer_args(enabled, menu, busy) {
                SetTimer(Some(main), TIMER_UNLOCK, 2000, None); // still marked locked: asked again after the menu or drag
                continue;
            }
        }
        set_space(c, v, locked);
        if opens {
            drive_unlocked(c);
        }
    }
}

// What a drive button's bar shows of (free, total): the share used in tenths of a percent, and red or not.
fn bar_key(v: Option<(u64, u64)>) -> Option<(i64, bool)> {
    v.and_then(|(f, t)| drive_use(f, t)).map(|(u, w)| ((u * 1000.0).round() as i64, w))
}

// A local drive's (free, total), None = not known (failed: a card reader with no card): its button is redrawn and
// its tooltip changed only when what they show does. Network, CD and gone letters are left alone.
// `locked`: failed as BitLocker has it locked. While its unlocking is waited for, another failure (the volume coming
// up) leaves it marked locked, so the answer after that still counts as unlocked.
pub(crate) unsafe fn set_space(c: u8, v: Option<(u64, u64)>, locked: bool) {
    if !c.is_ascii_uppercase() {
        return;
    }
    let k = (c - b'A') as usize;
    let locked = locked || (v.is_none() && UNLOCK.with_borrow(|w| w.as_ref().is_some_and(|w| w.c == c)));
    let Some((h, redraw, tip)) = app(|a| {
        let &(_, kind, h) = a.drives.iter().find(|d| d.0 == c && matches!(d.1, 2 | 3))?;
        let old = std::mem::replace(&mut a.drive_space[k], v);
        let was = a.locked >> k & 1 != 0;
        a.locked = (a.locked & !(1 << k)) | ((locked as u32) << k);
        let tip = drive_tip(c, kind, v, locked);
        Some((h, bar_key(old) != bar_key(v), (drive_tip(c, kind, old, was) != tip).then_some(tip)))
    }) else {
        return;
    };
    if redraw {
        _ = InvalidateRect(Some(h), None, false);
    }
    if let Some(tip) = tip {
        tip_text(h, &tip, TTM_UPDATETIPTEXTW);
    }
}

// Left click, and Open / Explore in the drive menu: the drive in the active pane.
pub(crate) unsafe fn open_drive(c: u8) {
    open_drive_in(app(|a| a.s.active), c);
}

unsafe fn open_drive_in(i: usize, c: u8) {
    if looked(i, &format!("{}:\\", c as char), Fail::DriveCantOpen, &format!("{}:", c as char), move || open_drive_now(i, c)) {
        open_drive_now(i, c);
    }
}

unsafe fn open_drive_now(i: usize, c: u8) {
    let root = format!("{}:\\", c as char);
    let mark = app(|a| a.panes[i].as_ref().and_then(|p| p.unplugged.clone()));
    if navigate(i, &root) {
        focus_view(i);
    } else if drive_locked(&root) {
        // the failed try dropped the pane's mark (rec_event): it is still on This PC, and goes home once unlocked
        app(|a| a.panes[i].as_mut().map(|p| p.unplugged = mark));
        unlock_drive(i, c);
    } else {
        fail(Fail::DriveCantOpen, &format!("{}:", c as char)); // no medium, or gone since
    }
}

// ---------- drives locked by BitLocker ----------
// Like a double-click on one in Explorer: Windows' own unlock prompt comes up (the password never passes through
// Grids), and once the drive is unlocked the pane it was picked in opens it, if it hasn't gone elsewhere since. A pane
// whose saved folder is on a locked drive at start waits on This PC (first_nav) and gets its folder back. A drive
// unlocked in Explorer is noticed by the space worker's next round, when Grids comes to the front.

struct UnlockWait {
    c: u8,
    pane: (usize, usize), // the pane's window, and its pane_gen when the prompt came up
    at: Instant,
}

thread_local! {
    static UNLOCK: RefCell<Option<UnlockWait>> = const { RefCell::new(None) }; // the latest pick only
}

// Whether the local drive `path` is on is locked, asked now on the window's thread: only once opening it has failed.
pub(crate) unsafe fn drive_locked(path: &str) -> bool {
    let Some((c, _)) = drive_letter(path) else { return false };
    let local = matches!(GetDriveTypeW(&HSTRING::from(format!("{}:\\", c as char))), 2 | 3); // DRIVE_REMOVABLE, DRIVE_FIXED
    let locked = local && drive_room(c).1;
    if locked {
        set_space(c, None, true);
    }
    locked
}

pub(crate) fn unlock_note(ko: bool, c: u8) -> String {
    let (en, k) = ("Drive {d} is locked by BitLocker · unlock it in the Windows prompt and it opens here", "{d} 드라이브가 BitLocker로 잠겨 있음 · Windows 창에서 잠금을 풀면 여기서 엽니다");
    (if ko { k } else { en }).replace("{d}", &format!("{}:", c as char))
}

// Drive `c`, picked in pane i, is locked: Windows' unlock prompt, and every 2 s a look whether it worked.
unsafe fn unlock_drive(i: usize, c: u8) {
    let Some((main, h)) = app(|a| Some((a.main, a.panes[i].as_ref()?.hwnd))) else { return };
    let wait = UnlockWait { c, pane: (h.0 as usize, pane_gen(i)), at: Instant::now() };
    let d = format!("{}:", c as char);
    // the drive menu's own "Unlock Drive…" verb, else the program behind it
    let exe = format!(r"{}\System32\bdeunlock.exe", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()));
    if !shell_run(w!("unlock-bde"), &format!("{d}\\"), None, false, "") && !shell_run(w!("open"), &exe, Some(&d), false, "") {
        fail(Fail::DriveLocked, &d);
        return;
    }
    _ = unlock_end(); // an earlier pick's wait
    UNLOCK.set(Some(wait));
    SetTimer(Some(main), TIMER_UNLOCK, 2000, None);
    app(|a| (a.note, a.lost) = (Some((unlock_note(KO.load(Ordering::Relaxed), c), Instant::now() + Duration::from_secs(30))), 0));
    update_status();
}

// The wait is over: its timer goes, and its note if that still shows.
unsafe fn unlock_end() -> Option<UnlockWait> {
    _ = KillTimer(Some(app(|a| a.main)), TIMER_UNLOCK);
    let w = UNLOCK.take()?;
    let note = unlock_note(KO.load(Ordering::Relaxed), w.c);
    if app(|a| a.note.as_ref().is_some_and(|n| n.0 == note) && a.note.take().is_some()) {
        update_status();
    }
    Some(w)
}

// The slot of the pane that waits: the same window, with no navigation since. None: closed, or taken elsewhere.
pub(crate) fn unlock_pane(panes: &[Option<(usize, usize)>], want: (usize, usize)) -> Option<usize> {
    panes.iter().position(|p| *p == Some(want))
}

pub(crate) unsafe fn waiting_pane(want: (usize, usize)) -> Option<usize> {
    let panes: Vec<_> = app(|a| a.panes.iter().enumerate().map(|(i, p)| p.as_ref().map(|p| (p.hwnd.0 as usize, pane_gen(i)))).collect());
    unlock_pane(&panes, want)
}

// TIMER_UNLOCK: asks again, and once more as the wait ends: after 5 minutes, or the drive or the pane gone.
pub(crate) unsafe fn unlock_tick() {
    let locked = app(|a| a.locked);
    let on = UNLOCK.with_borrow(|w| {
        w.as_ref().is_some_and(|w| w.at.elapsed() < Duration::from_secs(300) && locked >> (w.c - b'A') & 1 != 0 && IsWindow(Some(HWND(w.pane.0 as _))).as_bool())
    });
    if !on {
        _ = unlock_end();
    }
    ask_space(false);
}

// Drive `c` was locked and answers now: panes marked with a folder on it go home, then the one it was picked in opens it.
unsafe fn drive_unlocked(c: u8) {
    let wait = if UNLOCK.with_borrow(|w| w.as_ref().is_some_and(|w| w.c == c)) { unlock_end() } else { None };
    drives_changed(0, 1 << (c - b'A'), true);
    let Some(w) = wait else { return };
    let Some(i) = waiting_pane(w.pane) else { return };
    if !navigate(i, &format!("{}:\\", c as char)) {
        fail(Fail::DriveCantOpen, &format!("{}:", c as char));
    } else if app(|a| a.s.active == i && a.main == GetForegroundWindow()) {
        focus_view(i);
    }
}

thread_local! {
    // the drive menu's shell handler while that menu is open, for drive_menu_msg; kept out of App (its RefCell is
    // not held across the menu's modal loop)
    static DRIVE_CM: RefCell<(Option<IContextMenu3>, Option<IContextMenu2>)> = const { RefCell::new((None, None)) };
}

// Hands the menu messages main_proc gets while a drive menu is open to its shell handler ("Share with", "Send to"
// and the like fill their submenus on opening). Only the menu's own: buttons' WM_DRAWITEM (wp = their id) still
// draw as buttons. None: not for the menu, main_proc goes on as before.
unsafe fn drive_menu_msg(msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if !matches!(msg, WM_INITMENUPOPUP | WM_MENUCHAR) && !(matches!(msg, WM_DRAWITEM | WM_MEASUREITEM) && wp.0 == 0) {
        return None;
    }
    let (cm3, cm2) = DRIVE_CM.with(|c| c.borrow().clone());
    if cm3.is_none() && cm2.is_none() {
        return None; // no drive menu open: the view menu's checks, buttons
    }
    let mut r = LRESULT(0);
    let done = match (&cm3, &cm2) {
        (Some(c), _) => c.HandleMenuMsg2(msg, wp, lp, Some(&mut r)).is_ok(),
        (None, Some(c)) if msg != WM_MENUCHAR => {
            r = LRESULT(matches!(msg, WM_DRAWITEM | WM_MEASUREITEM) as isize);
            c.HandleMenuMsg(msg, wp, lp).is_ok()
        }
        _ => false,
    };
    match msg {
        WM_MENUCHAR => done.then_some(r), // not taken: DefWindowProcW
        _ => Some(if done { r } else { LRESULT(0) }), // never the view menu's checks or a button's drawing
    }
}

// Explorer's "This PC" menu of a drive (Eject, Properties, Format, Disconnect, …) at a screen point. Open / Explore
// open it in the active pane instead of an Explorer window. Only on a right-click: making the item and filling the
// menu can wait on a dead share, as in Explorer.
// Eject first moves the panes on that drive off it (eject_held).
pub(crate) unsafe fn drive_menu(c: u8, at: POINT) {
    let item = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(format!("{}:\\", c as char)), None);
    if item.ok().and_then(|item| shell_menu_of(&item, at, &[], Some(c), |_| {}, || open_drive(c))).is_none() {
        _ = MessageBeep(MB_ICONWARNING); // gone since
    }
}

// The shell runs command `id` of `cm`'s menu, as if picked there.
unsafe fn invoke_id(cm: &IContextMenu, id: usize) {
    let ci = CMINVOKECOMMANDINFO {
        cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
        hwnd: app(|a| a.main),
        lpVerb: PCSTR(id as *const u8),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    _ = cm.InvokeCommand(&ci); // refused (in use, cancelled): the shell already said so, and eject_look names who holds a drive
}

// Eject (`id` of `cm`'s `menu`) picked on drive `c`'s button: the panes on it step off to This PC first and the
// command waits for them (TIMER_EJECT). False: nothing to wait for (no pane there, a CD/DVD, whose letter stays
// once ejected and so never brings the panes back; a disk image Grids opened does lose it, and isn't one): the caller
// runs it now.
unsafe fn eject_held(c: u8, cm: &IContextMenu, menu: HMENU, id: usize) -> bool {
    if !image_drive(c) && app(|a| a.drives.iter().any(|d| d.0 == c && d.1 == 5)) {
        return false; // DRIVE_CDROM
    }
    let panes = release_drive(c, false);
    if panes.is_empty() {
        return false;
    }
    let main = app(|a| {
        a.eject_wait = Some(EjectWait { c, cm: cm.clone(), menu, id, panes, since: Instant::now() });
        a.main
    });
    SetTimer(Some(main), TIMER_EJECT, 100, None);
    true
}

// A held Eject dropped unrun: its drive went meanwhile (`gone`: its letter's bit, or all bits), another shell menu
// opened, or Grids closes.
pub(crate) unsafe fn eject_drop(gone: u32) {
    let Some(w) = app(|a| a.eject_wait.take_if(|w| gone >> (w.c - b'A') & 1 != 0)) else { return };
    eject_look_off();
    _ = KillTimer(Some(app(|a| a.main)), TIMER_EJECT);
    _ = DestroyMenu(w.menu);
}

// TIMER_EJECT: the held Eject runs once its panes are on This PC (or 2 s on).
pub(crate) unsafe fn eject_tick(h: HWND) {
    let ready = app(|a| {
        let w = a.eject_wait.as_ref()?;
        let marks: Vec<Option<bool>> = w.panes.iter().map(|&i| a.panes.get(i)?.as_ref()?.unplugged.as_ref().map(|m| m.1)).collect();
        Some(eject_ready(&marks, w.since.elapsed()))
    });
    if ready == Some(false) {
        return;
    }
    _ = KillTimer(Some(h), TIMER_EJECT);
    if let Some(w) = app(|a| a.eject_wait.take()) {
        // 2 s on with a pane still there: Grids' own watch on the drive closes first, so the shell's eject doesn't
        // wait on this window's answer (eject_watch_sync opens it again if a pane still shows the drive)
        let mine: Vec<_> = app(|a| {
            let (go, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut a.eject_watch).into_iter().partition(|x| x.0 == w.c);
            a.eject_watch = keep;
            go
        });
        for (_, file, note, _) in mine {
            unwatch(file, note);
        }
        eject_look(w.c, false);
        invoke_id(&w.cm, w.id);
        _ = DestroyMenu(w.menu);
    }
}

// From WM_DEVICECHANGE, inside the system's call: a removal query (or its end) on a drive Grids watches. Only the
// handle is closed here and the panes' move is posted (no COM calls while the system waits on the reply).
pub(crate) unsafe fn eject_watch_msg(h: HWND, wp: WPARAM, lp: LPARAM) {
    let ev = wp.0 as u32;
    if lp.0 == 0 || !matches!(ev, DBT_DEVICEQUERYREMOVE | DBT_DEVICEQUERYREMOVEFAILED | DBT_DEVICEREMOVEPENDING | DBT_DEVICEREMOVECOMPLETE) {
        return;
    }
    if (*(lp.0 as *const DEV_BROADCAST_HDR)).dbch_devicetype != DBT_DEVTYP_HANDLE {
        return;
    }
    let note = (*(lp.0 as *const DEV_BROADCAST_HANDLE)).dbch_hdevnotify;
    let query = ev == DBT_DEVICEQUERYREMOVE;
    let Some((c, file)) = app(|a| {
        let w = a.eject_watch.iter_mut().find(|w| !w.2.is_invalid() && w.2 == note)?;
        w.3 |= !query; // refused or removed: unregistered by eject_watch_sync, out of this call
        Some((w.0, w.1.take()))
    }) else {
        return;
    };
    if let Some(f) = file {
        _ = CloseHandle(f); // first: Grids' own handle must not be what holds the drive
    }
    let (msg, wp) = if query { (WM_EJECT_GO, c as usize) } else { (WM_EJECT_SYNC, 0) };
    _ = PostMessageW(Some(h), msg, WPARAM(wp), LPARAM(0));
}

// A removable drive's handle and its removal registration, closed.
unsafe fn unwatch(file: Option<HANDLE>, note: HDEVNOTIFY) {
    if let Some(f) = file {
        _ = CloseHandle(f);
    }
    if !note.is_invalid() {
        _ = UnregisterDeviceNotification(note);
    }
}

// The removable drives a pane shows get a removal watch, those no pane shows any more (or whose removal ended)
// lose theirs. After a pane moved (WM_EJECT_SYNC), on the status tick (a pane closed, a session) and at the end.
pub(crate) unsafe fn eject_watch_sync() {
    let (main, open, close) = app(|a| {
        let mut close = Vec::new();
        a.eject_watch.retain(|w| {
            if w.3 {
                close.push((w.1, w.2));
            }
            !w.3
        });
        let watched: Vec<u8> = a.eject_watch.iter().map(|w| w.0).collect();
        let drives: Vec<(u8, u32)> = a.drives.iter().map(|d| (d.0, d.1)).collect();
        let (open, gone) = watch_plan(&watched, &live_paths(a), &drives);
        a.eject_watch.retain(|w| {
            let keep = !gone.contains(&w.0);
            if !keep {
                close.push((w.1, w.2));
            }
            keep
        });
        (a.main, open, close)
    });
    for (file, note) in close {
        unwatch(file, note);
    }
    for c in open {
        let root = HSTRING::from(format!("{}:\\", c as char));
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        let file = CreateFileW(&root, FILE_READ_ATTRIBUTES.0, share, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None).ok();
        let note = file
            .and_then(|f| {
                let filter = DEV_BROADCAST_HANDLE { dbch_size: size_of::<DEV_BROADCAST_HANDLE>() as u32, dbch_devicetype: DBT_DEVTYP_HANDLE.0, dbch_handle: f, ..Default::default() };
                RegisterDeviceNotificationW(HANDLE(main.0), &filter as *const _ as _, DEVICE_NOTIFY_WINDOW_HANDLE).ok()
            })
            .unwrap_or_default();
        // no watch (no medium, no access): the handle goes too, and the letter isn't tried again while panes stay
        let file = if note.is_invalid() {
            unwatch(file, note);
            None
        } else {
            file
        };
        app(|a| a.eject_watch.push((c, file, note, false)));
    }
}

// WM_DESTROY: every watch closed, a held Eject dropped.
pub(crate) unsafe fn eject_end() {
    eject_drop(u32::MAX);
    eject_look_off();
    for (_, file, note, _) in app(|a| std::mem::take(&mut a.eject_watch)) {
        unwatch(file, note);
    }
}

// The shell's own menu of the item with parsing name `parse` at a screen point; Open / Explore run `open` instead
// (the item in the active pane).
// The shell's canonical verb ("open", "delete" …) of a QueryContextMenu id (offset already taken off).
pub(crate) unsafe fn cm_verb(cm: &IContextMenu, id: usize) -> Option<String> {
    let mut verb = [0u16; 64];
    cm.GetCommandString(id, GCS_VERBW, None, PSTR(verb.as_mut_ptr() as *mut u8), verb.len() as u32).ok()?;
    let n = verb.iter().position(|&w| w == 0).unwrap_or(verb.len());
    Some(String::from_utf16_lossy(&verb[..n]))
}

// Takes the items with these verbs off the shell's menu, then the separators left doubled or at an end.
unsafe fn drop_verbs(menu: HMENU, cm: &IContextMenu, verbs: &[&str]) {
    for pos in (0..GetMenuItemCount(Some(menu)).max(0)).rev() {
        let id = GetMenuItemID(menu, pos);
        if id >= 1 && id != u32::MAX && cm_verb(cm, id as usize - 1).is_some_and(|v| verbs.iter().any(|x| v.eq_ignore_ascii_case(x))) {
            _ = DeleteMenu(menu, pos as u32, MF_BYPOSITION);
        }
    }
    let sep = |pos: i32| GetMenuState(menu, pos as u32, MF_BYPOSITION) & MF_SEPARATOR.0 != 0;
    let mut pos = GetMenuItemCount(Some(menu)) - 1;
    while pos >= 0 {
        let n = GetMenuItemCount(Some(menu));
        if sep(pos) && (pos == 0 || pos == n - 1 || sep(pos - 1)) {
            _ = DeleteMenu(menu, pos as u32, MF_BYPOSITION);
        }
        pos -= 1;
    }
}

// `skip`: verbs left off the menu (a cloud folder's: deleting it from a toolbar button would empty the cloud).
unsafe fn shell_menu(parse: &str, at: POINT, skip: &[&str], on_open: impl FnOnce()) {
    let item = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(parse), None);
    if item.ok().and_then(|item| shell_menu_of(&item, at, skip, None, |_| {}, on_open)).is_none() {
        _ = MessageBeep(MB_ICONWARNING); // gone since
    }
}

// Ids of the rows a caller adds after the shell's: past its 1..0x7fff, so they never reach the shell.
pub(crate) const SHELL_EXTRA: usize = 0x8000;
pub(crate) const ADDR_MAP: usize = SHELL_EXTRA + 7; // the address menu's Map network drive row, after the colours' 0..=6

// shell_menu for an item in hand. `extra` appends the caller's own rows (ids from SHELL_EXTRA) after the shell's.
// `drive`: a drive button's letter, whose Eject first moves the panes off it (eject_held).
// None: no menu could be made (nothing shown); Some(Some(id)): one of the caller's rows was picked.
unsafe fn shell_menu_of(item: &IShellItem, at: POINT, skip: &[&str], drive: Option<u8>, extra: impl FnOnce(HMENU), on_open: impl FnOnce()) -> Option<Option<usize>> {
    eject_drop(u32::MAX); // a menu opened again: an Eject still held is let go
    let main = app(|a| a.main);
    let cm = item.BindToHandler::<_, IContextMenu>(None, &BHID_SFUIObject).ok()?;
    let menu = CreatePopupMenu().ok()?;
    // CMF_NORMAL only: Rename would need a view to rename in
    if cm.QueryContextMenu(menu, 0, 1, 0x7fff, CMF_NORMAL).is_err() {
        _ = DestroyMenu(menu);
        return None;
    }
    if !skip.is_empty() {
        drop_verbs(menu, &cm, skip);
    }
    extra(menu); // after drop_verbs: its ids are no shell's to ask for verbs
    DRIVE_CM.with(|s| *s.borrow_mut() = (cm.cast().ok(), cm.cast().ok()));
    // TPM_RETURNCMD: the shell's ids 1..0x7fff must never come as WM_COMMAND (drive buttons, view menu ids)
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_TOPALIGN, at.x, at.y, None, main, None).0;
    DRIVE_CM.with(|s| *s.borrow_mut() = (None, None));
    if pick as usize >= SHELL_EXTRA {
        _ = DestroyMenu(menu);
        return Some(Some(pick as usize));
    }
    if pick > 0 {
        let id = pick as usize - 1;
        let verb = cm_verb(&cm, id).unwrap_or_default();
        let open = verb.eq_ignore_ascii_case("open") || verb.eq_ignore_ascii_case("explore");
        if open {
            on_open();
        } else {
            if let Some(c) = drive.filter(|_| verb.eq_ignore_ascii_case("eject")) {
                if eject_held(c, &cm, menu, id) {
                    return Some(None); // the menu stays until the held Eject runs
                }
                eject_look(c, false);
            }
            invoke_id(&cm, id);
        }
    }
    _ = DestroyMenu(menu);
    Some(None)
}

// Right-click on the address pill (icon, crumbs, its empty space): Explorer's menu of that folder, as XYplorer's
// and Total Commander's path bars give, with the pane colour rows in a submenu at the bottom (inside a share, Map network drive above it). Delete / Cut are left
// off (a parent crumb's would bin the pane's folder without a word); Open / Explore stay in the pane. False: not on
// the pill, or the shell made no menu for it (a search, some shell places): the caller shows the colour menu.
unsafe fn addr_menu(h: HWND, i: usize, p: POINT, screen: POINT) -> bool {
    let here = app(|a| a.s.paths[i].clone());
    let Some(target) = addr_menu_target(crumb_at(h, i, p.x, p.y).as_ref().map(|c| c.as_ref().map(|(_, _, c)| c)), &here) else {
        return false;
    };
    let item = match &target {
        // the view's own folder: a search or shell place may have no parsing name to make it from
        AddrMenu::Here => view_of::<IFolderView2>(i).and_then(|fv| fv.GetFolder::<IShellItem>().ok()),
        AddrMenu::Dir(d) => SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(d.as_str()), None).ok(),
    };
    let Some(item) = item else { return false };
    let dir = if let AddrMenu::Dir(d) = &target { d } else { &here };
    // not on the share itself: Explorer's menu of it can have its own Map network drive row
    let share = share_root(dir).filter(|s| dir.trim().trim_end_matches('\\').len() > s.len());
    set_active(i);
    let mut chips = MenuSwatches::new(app(|a| a.dpi)); // dropped after shell_menu_of's DestroyMenu
    let mut open = false;
    let colours = |menu: HMENU| {
        let Ok(sub) = CreatePopupMenu() else { return };
        tint_rows(sub, &mut chips, i, SHELL_EXTRA);
        _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        if share.is_some() {
            _ = AppendMenuW(menu, MF_STRING, ADDR_MAP, &HSTRING::from(tr("Map this share as a network drive…", "이 공유를 네트워크 드라이브로 연결…")));
        }
        _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, &HSTRING::from(tr("Pane colour", "패널 색")));
    };
    let shown = shell_menu_of(&item, screen, &["delete", "cut"], None, colours, || open = true);
    match shown {
        None => return false,
        Some(Some(ADDR_MAP)) => map_drive(i, share),
        Some(Some(id)) if id - SHELL_EXTRA <= 6 => set_tint(h, i, (id - SHELL_EXTRA) as u8),
        _ => {}
    }
    if open {
        if let AddrMenu::Dir(d) = &target {
            if !navigate(i, d) {
                fail(Fail::FolderCantOpen, d); // gone since
            }
        }
        focus_view(i);
    }
    true
}

// ---------- the Recycle Bin button ----------
// After the drive buttons, like the bin on Total Commander's and XYplorer's toolbars: a click opens the bin in the
// active pane, a right-click gives Explorer's bin menu (Empty Recycle Bin, Properties). Its icon is the desktop's,
// empty or full. Counted by a worker thread (SHQueryRecycleBinW may spin up a sleeping disk), one at a time; only
// at startup, when Grids comes back to the front, on WM_DRIVES, after the bin's menu, and 500 ms after the shell
// says the bin changed. Never on a schedule.

// System image list indexes of the empty and the full bin (i32::MIN: not asked yet, -1: failed).
static BIN_ICONS: [std::sync::atomic::AtomicI32; 2] = [const { std::sync::atomic::AtomicI32::new(i32::MIN) }; 2];

pub(crate) const WM_BIN_COUNT: u32 = WM_APP + 59; // from the worker: its count is in BIN_JOB.got

struct BinJob {
    gen: usize,                            // bumped by every request; a count of an older one is dropped
    busy: bool,                            // the worker runs
    again: bool,                           // asked meanwhile: it counts once more before it stops
    got: Option<(usize, Option<(u64, u64)>)>, // (gen, (items, bytes)); None inside: the shell couldn't say
}

static BIN_JOB: Mutex<BinJob> = Mutex::new(BinJob { gen: 0, busy: false, again: false, got: None });

fn bin_job() -> std::sync::MutexGuard<'static, BinJob> {
    BIN_JOB.lock().unwrap_or_else(|e| e.into_inner())
}

thread_local! {
    // what the button shows: None = not counted yet, Some(None) = unknown, Some(Some((items, bytes)))
    static BIN_SEEN: Cell<Option<Option<(u64, u64)>>> = const { Cell::new(None) };
}

// The button's tooltip: what is in the bin (nothing said when the count failed) and what a right-click does.
pub(crate) fn bin_tip(ko: bool, seen: Option<(u64, u64)>) -> String {
    let (name, menu) = if ko {
        ("휴지통", "파일을 끌어다 놓으면 휴지통으로(Shift: 영구 삭제) · 오른쪽 클릭: 비우기·속성")
    } else {
        ("Recycle Bin", "Drop files here to delete them (Shift: for good) · Right-click: Empty, Properties")
    };
    match seen {
        None => format!("{name} · {menu}"),
        Some((0, _)) => format!("{name} — {} · {menu}", if ko { "비어 있음" } else { "empty" }),
        Some((n, b)) if ko => format!("{name} — 항목 {n}개 · {} · {menu}", human(b)),
        Some((1, b)) => format!("{name} — 1 item · {} · {menu}", human(b)),
        Some((n, b)) => format!("{name} — {n} items · {} · {menu}", human(b)),
    }
}

fn bin_name() -> &'static str {
    bin_label(KO.load(Ordering::Relaxed))
}

fn bin_label(ko: bool) -> &'static str {
    if ko { "휴지통" } else { "Recycle Bin" }
}

// Once, at startup with the other toolbar buttons; laid out by relayout after the drive buttons.
pub(crate) unsafe fn make_bin(main: HWND) {
    cache_stock_icon(&BIN_ICONS[0], SIID_RECYCLER);
    cache_stock_icon(&BIN_ICONS[1], SIID_RECYCLERFULL);
    let name = HSTRING::from(bin_name()); // also the accessible name
    let h = child(main, w!("BUTTON"), PCWSTR(name.as_ptr()), BS_OWNERDRAW as u32, WINDOW_EX_STYLE(0), ID_BIN, HFONT::default());
    add_tip(h, &bin_tip(KO.load(Ordering::Relaxed), None));
    button_drop(h, RECYCLE_BIN.into()); // files dropped on it are deleted to the bin; WM_BIN_CHANGE recounts
    bin_count();
}

// The icon to draw: the full bin only when it is known to hold something; -1 when the shell gave none.
pub(crate) fn bin_icon() -> i32 {
    let full = BIN_SEEN.with(|s| matches!(s.get(), Some(Some((n, _))) if n > 0));
    BIN_ICONS[full as usize].load(Ordering::Relaxed).max(-1)
}

// Asks the worker for a fresh count; started if it isn't running, else it counts once more when done.
pub(crate) unsafe fn bin_count() {
    let main = app(|a| a.main).0 as usize;
    {
        let mut j = bin_job();
        j.gen = j.gen.wrapping_add(1);
        if j.busy {
            j.again = true;
            return;
        }
        j.busy = true;
    }
    if std::thread::Builder::new().spawn(move || bin_worker(main)).is_err() {
        bin_job().busy = false;
    }
}

fn bin_worker(main: usize) {
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        loop {
            let gen = bin_job().gen;
            let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
            let got = SHQueryRecycleBinW(PCWSTR::null(), &mut info).ok().map(|_| (info.i64NumItems.max(0) as u64, info.i64Size.max(0) as u64));
            bin_job().got = Some((gen, got));
            _ = PostMessageW(Some(HWND(main as _)), WM_BIN_COUNT, WPARAM(gen), LPARAM(0));
            let mut j = bin_job();
            if !std::mem::take(&mut j.again) {
                j.busy = false;
                break;
            }
        }
        if com {
            CoUninitialize();
        }
    }
}

// WM_BIN_COUNT: the worker's count, if it answers the latest request; the button and tooltip change only on a change.
pub(crate) unsafe fn bin_counted() {
    let got = {
        let mut j = bin_job();
        let gen = j.gen;
        match j.got.take() {
            Some((g, got)) if g == gen => got,
            _ => return,
        }
    };
    if BIN_SEEN.with(|s| s.replace(Some(got))) == Some(got) {
        return;
    }
    if let Ok(b) = GetDlgItem(Some(app(|a| a.main)), ID_BIN) {
        tip_text(b, &bin_tip(KO.load(Ordering::Relaxed), got), TTM_UPDATETIPTEXTW);
        _ = InvalidateRect(Some(b), None, false);
    }
}

// The bin changed (notified by the shell, or a command from its menu may still be running): count once things settle.
pub(crate) unsafe fn bin_soon() {
    SetTimer(Some(app(|a| a.main)), TIMER_BIN, 500, None);
}

// Left click: the bin in the active pane.
pub(crate) unsafe fn open_bin() {
    let i = app(|a| a.s.active);
    if navigate(i, RECYCLE_BIN) {
        focus_view(i);
    } else {
        _ = MessageBeep(MB_ICONWARNING);
    }
}

// Right-click, Shift+F10 or the menu key: Explorer's bin menu (Empty Recycle Bin asks first, by the shell itself).
pub(crate) unsafe fn bin_menu(at: POINT) {
    shell_menu(RECYCLE_BIN, at, &[], || open_bin());
    bin_soon(); // an emptying may end after InvokeCommand returns
}

// After a language switch: the accessible name and the tooltip.
unsafe fn bin_relabel(main: HWND) {
    if let Ok(b) = GetDlgItem(Some(main), ID_BIN) {
        _ = SetWindowTextW(b, &HSTRING::from(bin_name()));
        tip_text(b, &bin_tip(KO.load(Ordering::Relaxed), BIN_SEEN.with(|s| s.get()).flatten()), TTM_UPDATETIPTEXTW);
    }
}

// The stock icon of a drive kind (GetDriveTypeW); unknown kinds look like a local disk, as in Explorer.
pub(crate) fn drive_icon_id(kind: u32) -> SHSTOCKICONID {
    match kind {
        2 => SIID_DRIVEREMOVE,
        4 => SIID_DRIVENET,
        5 => SIID_DRIVECD,
        6 => SIID_DRIVERAM,
        _ => SIID_DRIVEFIXED,
    }
}

// System image list index per drive kind 0..=6 (7 = anything else): i32::MIN = not asked yet, -1 = failed.
// Filled by refresh_drives, so painting a button never calls the shell; nothing here touches a disk or a share.
static DRIVE_ICONS: [std::sync::atomic::AtomicI32; 8] = [const { std::sync::atomic::AtomicI32::new(i32::MIN) }; 8];

fn drive_icon_slot(kind: u32) -> &'static std::sync::atomic::AtomicI32 {
    &DRIVE_ICONS[(kind as usize).min(7)]
}

// The cached system image list index of a drive kind's icon, or -1.
pub(crate) fn drive_icon(kind: u32) -> i32 {
    drive_icon_slot(kind).load(Ordering::Relaxed).max(-1)
}

unsafe fn cache_drive_icon(kind: u32) {
    cache_stock_icon(drive_icon_slot(kind), drive_icon_id(kind));
}

// Asks the shell once for a stock icon's system image list index (-1: failed); later calls do nothing.
unsafe fn cache_stock_icon(slot: &std::sync::atomic::AtomicI32, id: SHSTOCKICONID) {
    if slot.load(Ordering::Relaxed) != i32::MIN {
        return;
    }
    let mut info = SHSTOCKICONINFO { cbSize: size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
    let ix = match SHGetStockIconInfo(id, SHGSI_SYSICONINDEX, &mut info) {
        Ok(()) if info.iSysImageIndex >= 0 => info.iSysImageIndex,
        _ => -1,
    };
    slot.store(ix, Ordering::Relaxed);
}

// The plain folder icon, for tabs whose own icon this run hasn't seen: asked once at startup (cache_folder_icon),
// never while painting or inside app().
static FOLDER_ICON: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(i32::MIN);

pub(crate) fn folder_icon() -> i32 {
    FOLDER_ICON.load(Ordering::Relaxed).max(-1)
}

pub(crate) unsafe fn cache_folder_icon() {
    cache_stock_icon(&FOLDER_ICON, SIID_FOLDER);
}

// This PC's icon, for the folder menus (Ctrl+G, recent folders): asked once at startup, as the plain folder's.
static PC_ICON: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(i32::MIN);

pub(crate) fn pc_icon() -> i32 {
    PC_ICON.load(Ordering::Relaxed).max(-1)
}

pub(crate) unsafe fn cache_pc_icon() {
    cache_stock_icon(&PC_ICON, SIID_DESKTOPPC);
}

// Makes / removes the buttons of drive letters that came or went; true if any did. The caller lays them out.
// Panes on a letter that went, or moved off one that came back, follow (drives_changed).
pub(crate) unsafe fn refresh_drives() -> bool {
    let mask = GetLogicalDrives();
    let Some((main, hover, gone, added, went)) = app(|a| {
        let old = std::mem::replace(&mut a.drive_mask, mask);
        if old == mask {
            return None;
        }
        let (keep, gone): (Vec<_>, Vec<_>) = a.drives.drain(..).partition(|d| mask >> (d.0 - b'A') & 1 != 0);
        a.drives = keep;
        // a letter that went or came starts with no bar: another USB stick under it is asked afresh
        for k in 0..26 {
            if (old ^ mask) >> k & 1 != 0 {
                a.drive_space[k] = None;
            }
        }
        a.locked &= !(old ^ mask);
        Some((a.main, a.hover, gone, mask_letters(mask & !old), old & !mask))
    }) else {
        return false;
    };
    let mut back = 0u32; // letters that came, removable or fixed: the panes moved off them may go home
    for (_, _, h) in gone {
        unmake_place_button(h, hover);
    }
    for c in added {
        let kind = GetDriveTypeW(&HSTRING::from(format!("{}:\\", c as char)));
        if matches!(kind, 2 | 3) {
            back |= 1 << (c - b'A'); // DRIVE_REMOVABLE, DRIVE_FIXED
        }
        cache_drive_icon(kind);
        let name = HSTRING::from(format!("{}:", c as char)); // also the accessible name
        let h = child(main, w!("BUTTON"), PCWSTR(name.as_ptr()), BS_OWNERDRAW as u32, WINDOW_EX_STYLE(0), ID_DRIVE + (c - b'A') as i32, HFONT::default());
        add_tip(h, &drive_tip(c, kind, None, false));
        button_drop(h, format!("{}:\\", c as char)); // files dropped on it go to that drive, as in Explorer
        app(|a| {
            a.drives.push((c, kind, h));
            a.drives.sort_by_key(|d| d.0);
        });
    }
    images_gone(went);
    eject_drop(went); // an Eject held for a drive gone meanwhile (pulled by hand)
    // after the buttons: panes on a letter that went open This PC, ones moved off a letter that came back go home
    if went | back != 0 {
        drives_changed(went, back, false);
    }
    ask_space(false); // the bars of the letters that came (and the rest again)
    true
}

// A drive, device or cloud button going: its tooltip, screen reader props, drop target and the focus go first.
unsafe fn unmake_place_button(h: HWND, hover: HWND) {
    if hover == h {
        set_hover(HWND::default());
    }
    tip_text(h, "", TTM_DELTOOLW);
    a11y_clear(h); // a later window may get the same HWND value
    if GetFocus() == h {
        focus_view(app(|a| a.s.active)); // the keys were on it: to the list, not to main (where F6 can't start)
    }
    _ = RevokeDragDrop(h);
    _ = DROP_BTN.compare_exchange(h.0 as usize, 0, Ordering::Relaxed, Ordering::Relaxed);
    _ = DestroyWindow(h);
}

// ---------- cloud folder buttons (top toolbar) ----------
// OneDrive, Dropbox, iCloud, Box …: the folders Explorer pins atop its navigation pane (and Files lists under
// "Cloud drives"), as square icon buttons after the drive letters. Read from their registration only, never the
// folder itself, so a provider that is offline or a slow disk is no wait; checked when the drives are.

const CLOUD_NS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Desktop\NameSpace";

// The buttons to show from the registrations: pinned to the navigation pane, on a drive path but not a drive root
// (that letter has its own button), one per folder (any case), by name, at most MAX_CLOUD.
pub(crate) fn cloud_list(raw: Vec<CloudReg>) -> Vec<CloudReg> {
    let mut v: Vec<CloudReg> = raw
        .into_iter()
        .filter(|c| c.pinned)
        .filter_map(|mut c| {
            let p = c.path.trim().trim_end_matches('\\').to_string();
            if !drive_path(&p) {
                return None; // empty, a drive root (G:\), a share, a shell place
            }
            if c.name.trim().is_empty() || c.name.starts_with('@') {
                c.name = p.rsplit('\\').next().unwrap_or(&p).to_string(); // no name, or a resource string
            }
            c.path = p;
            Some(c)
        })
        .collect();
    v.sort_by_cached_key(|c| (c.name.to_lowercase(), c.path.to_lowercase()));
    let mut seen: Vec<String> = Vec::new();
    v.retain(|c| {
        let k = c.path.to_lowercase();
        let new = !seen.contains(&k);
        seen.push(k);
        new
    });
    v.truncate(MAX_CLOUD);
    v
}

// Which cloud folder `path` is in: any case, only at a whole name ("…\OneDrive" is not in "…\OneDrive - Work"),
// the deepest when one holds another.
pub(crate) fn cloud_mark<'a>(path: &str, roots: impl IntoIterator<Item = &'a str>) -> Option<usize> {
    let under = |root: &str| {
        let mut pc = path.chars();
        root.chars().all(|r| pc.next().is_some_and(|c| c.to_lowercase().eq(r.to_lowercase()))) && matches!(pc.next(), None | Some('\\'))
    };
    roots.into_iter().enumerate().filter(|(_, r)| !r.is_empty() && under(r)).max_by_key(|(_, r)| r.chars().count()).map(|(k, _)| k)
}

pub(crate) fn cloud_tip(name: &str, path: &str) -> String {
    format!(
        "{name} — {path} · {}",
        tr("open in the active pane · Drop files: copy / move · Right-click: cloud menu", "지금 패널에서 열기 · 끌어 놓기: 복사·이동 · 오른쪽 클릭: 클라우드 메뉴")
    )
}

// A REG_SZ / REG_EXPAND_SZ under HKCU as stored (variables left for expand_vars); None = the value's default.
unsafe fn cloud_text(key: &str, name: Option<&str>) -> Option<String> {
    reg_text(windows::Win32::System::Registry::HKEY_CURRENT_USER, key, name)
}

unsafe fn reg_text(root: windows::Win32::System::Registry::HKEY, key: &str, name: Option<&str>) -> Option<String> {
    use windows::Win32::System::Registry::{RegGetValueW, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ};
    let (mut buf, mut n) = ([0u16; 1024], 2048u32);
    let name = name.map(HSTRING::from);
    let v = name.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    RegGetValueW(root, &HSTRING::from(key), v, flags, None, Some(buf.as_mut_ptr() as _), Some(&mut n)).ok().ok()?;
    Some(String::from_utf16_lossy(&buf[..(n as usize / 2).min(1024)]).trim_end_matches('\0').to_string())
}

pub(crate) unsafe fn cloud_dword(key: &str, name: &str) -> Option<u32> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let (mut v, mut n) = (0u32, 4u32);
    RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as _), Some(&mut n)).ok().ok()?;
    Some(v)
}

// The CLSIDs registered under Explorer's navigation pane root, each with what its class says.
unsafe fn cloud_regs() -> Vec<CloudReg> {
    hkcu_subkeys(CLOUD_NS).iter().filter(|id| id.starts_with('{')).map(|id| cloud_reg(id)).collect()
}

// The names of the keys right under an HKCU key (at most 64); none when it isn't there.
pub(crate) unsafe fn hkcu_subkeys(path: &str) -> Vec<String> {
    use windows::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ};
    let mut k = HKEY::default();
    if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, KEY_READ, &mut k).is_err() {
        return Vec::new();
    }
    let mut ids = Vec::new();
    for i in 0..64u32 {
        let mut buf = [0u16; 256];
        let mut n = buf.len() as u32;
        if RegEnumKeyExW(k, i, Some(PWSTR(buf.as_mut_ptr())), &mut n, None, None, None, None).is_err() {
            break; // ERROR_NO_MORE_ITEMS
        }
        ids.push(String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())]));
    }
    _ = RegCloseKey(k);
    ids
}

unsafe fn cloud_reg(id: &str) -> CloudReg {
    let key = format!(r"Software\Classes\CLSID\{id}");
    let bag = format!(r"{key}\Instance\InitPropertyBag");
    // an empty TargetFolderPath counts as none: the known folder may still name it
    let path = match cloud_text(&bag, Some("TargetFolderPath")).filter(|p| !p.trim().is_empty()) {
        Some(p) => Some(expand_vars(&p, |v| std::env::var(v).ok())),
        // DONT_VERIFY, as Ctrl+G: the folder is not probed
        None => cloud_text(&bag, Some("TargetKnownFolder")).and_then(|g| CLSIDFromString(&HSTRING::from(g.trim())).ok()).and_then(|g| {
            let p = SHGetKnownFolderPath(&g, KF_FLAG_DONT_VERIFY, None).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            s
        }),
    };
    CloudReg {
        name: cloud_text(&key, None).unwrap_or_default(),
        pinned: cloud_dword(&key, "System.IsPinnedToNameSpaceTree") == Some(1),
        path: path.unwrap_or_default(),
        icon: cloud_text(&format!(r"{key}\DefaultIcon"), None).unwrap_or_default(),
    }
}

// Its DefaultIcon as a system image list index, -1 when it has none (the folder icon is drawn instead).
unsafe fn cloud_icon(src: &str) -> i32 {
    let Some((file, at)) = icon_location(src, |v| std::env::var(v).ok()) else { return -1 };
    Shell_GetCachedImageIndexW(&HSTRING::from(file), at, 0).max(-1)
}

// Reads the registrations again and remakes the buttons when the list differs; true if it did (the caller lays
// them out). Each time Grids comes to the front, so only the registry here; icons only for a new list.
pub(crate) unsafe fn refresh_clouds() -> bool {
    let list = cloud_list(cloud_regs());
    let Some((main, hover, gone)) = app(|a| {
        let same = a.clouds.len() == list.len() && a.clouds.iter().zip(&list).all(|(c, r)| c.reg == *r);
        (!same).then(|| (a.main, a.hover, std::mem::take(&mut a.clouds)))
    }) else {
        return false;
    };
    for c in gone {
        unmake_place_button(c.h, hover);
    }
    let mut made = Vec::new();
    for (k, reg) in list.into_iter().enumerate() {
        let ix = cloud_icon(&reg.icon);
        let name = HSTRING::from(reg.name.as_str()); // also the accessible name
        let h = child(main, w!("BUTTON"), PCWSTR(name.as_ptr()), BS_OWNERDRAW as u32, WINDOW_EX_STYLE(0), ID_CLOUD + k as i32, HFONT::default());
        add_tip(h, &cloud_tip(&reg.name, &reg.path));
        button_drop(h, reg.path.clone()); // files dropped on it go to that folder, as on a drive button
        made.push(Cloud { reg, ix, h });
    }
    app(|a| a.clouds = made);
    mark_drive();
    true
}

// Left click, and Open / Explore in its menu: the folder in the active pane.
unsafe fn open_cloud_at(name: &str, path: &str) {
    let i = app(|a| a.s.active);
    if navigate(i, path) {
        focus_view(i);
    } else {
        fail(Fail::FolderCantOpen, name); // removed since, or the provider's folder is gone
    }
}

pub(crate) unsafe fn open_cloud(k: usize) {
    if let Some((name, path)) = app(|a| a.clouds.get(k).map(|c| (c.reg.name.clone(), c.reg.path.clone()))) {
        open_cloud_at(&name, &path);
    }
}

// Right-click, Shift+F10 or the menu key: the folder's shell menu (the provider's "Always keep on this device",
// "Free up space", "View online" …).
pub(crate) unsafe fn cloud_menu(k: usize, at: POINT) {
    if let Some((name, path)) = app(|a| a.clouds.get(k).map(|c| (c.reg.name.clone(), c.reg.path.clone()))) {
        // no Delete / Cut: a slip would send the whole cloud folder to the bin, and the provider syncs that
        shell_menu(&path, at, &["delete", "cut"], || open_cloud_at(&name, &path));
    }
}

// ---------- WSL distribution buttons (top toolbar) ----------
// Ubuntu, Debian … under WSL: Windows 11's Explorer and the Files app list them under "Linux" in the navigation pane,
// Directory Opus and XYplorer put such places on their drive bars. Here a square icon button between the devices and
// the cloud folders. Read from the registry only, checked when the clouds are: the first look at \\wsl$\<name>
// starts a stopped distribution (seconds), so that happens only on a click, and off the window's thread.

const LXSS: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";
// Explorer's "Linux" navigation pane item: its icon, the penguin
const LINUX_ICON: &str = r"CLSID\{B2B4A4D1-2754-4140-A2EB-9A76D9D7CDC6}\DefaultIcon";

pub(crate) const WM_WSL_UP: u32 = WM_APP + 72; // from the waker: wParam = gen, lParam = 0 the place answered / else the Windows error (wake_place: 1)
pub(crate) const TIMER_WSL: usize = 1560; // on main: a distribution still starting after a moment says so

// The buttons to show from the registrations: installed ones with a name a path can hold, not Docker Desktop's own
// (docker-desktop, docker-desktop-data), one per name (any case), the default first, then by name, at most MAX_WSL.
pub(crate) fn wsl_list(raw: Vec<WslReg>) -> Vec<WslReg> {
    let mut v: Vec<WslReg> = raw
        .into_iter()
        .filter(|w| w.ready)
        .filter_map(|mut w| {
            w.name = w.name.trim().to_string();
            let bad = w.name.is_empty() || w.name.contains(['\\', '/']) || w.name.to_lowercase().starts_with("docker-desktop");
            (!bad).then_some(w)
        })
        .collect();
    v.sort_by_cached_key(|w| (!w.default, w.name.to_lowercase()));
    let mut seen: Vec<String> = Vec::new();
    v.retain(|w| {
        let k = w.name.to_lowercase();
        let new = !seen.contains(&k);
        seen.push(k);
        new
    });
    v.truncate(MAX_WSL);
    v
}

// Where a click goes: \\wsl$ works on Windows 10 and 11 alike (\\wsl.localhost only on newer builds).
pub(crate) fn wsl_path(name: &str) -> String {
    format!(r"\\wsl$\{name}")
}

// Which distribution `path` is in, by either name Windows gives its share (a pane may have come by \\wsl.localhost).
pub(crate) fn wsl_mark<'a>(path: &str, names: impl IntoIterator<Item = &'a str>) -> Option<usize> {
    let roots: Vec<String> = names.into_iter().flat_map(|n| [wsl_path(n), format!(r"\\wsl.localhost\{n}")]).collect();
    cloud_mark(path, roots.iter().map(String::as_str)).map(|k| k / 2)
}

// The short mark each button draws after its icon when there are two or more: the first letter; for names sharing
// it, the first digit instead (Ubuntu, Ubuntu-22.04: U, 2); still not all different, the button's number.
pub(crate) fn wsl_tags<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let names: Vec<&str> = names.into_iter().collect();
    if names.len() < 2 {
        return vec![String::new(); names.len()];
    }
    let first = |n: &str| n.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default();
    let firsts: Vec<String> = names.iter().map(|n| first(n)).collect();
    let tags: Vec<String> = names
        .iter()
        .zip(&firsts)
        .map(|(n, f)| match (firsts.iter().filter(|g| *g == f).count() > 1, n.chars().find(char::is_ascii_digit)) {
            (true, Some(d)) => d.to_string(),
            _ => f.clone(),
        })
        .collect();
    let unique = tags.iter().enumerate().all(|(k, t)| !t.is_empty() && !tags[..k].contains(t));
    if unique {
        tags
    } else {
        (1..=names.len()).map(|k| k.to_string()).collect()
    }
}

pub(crate) fn wsl_tip(name: &str) -> String {
    format!(
        "{name} — {} · {}",
        wsl_path(name),
        tr("open in the active pane · Right-click: folder menu", "지금 패널에서 열기 · 오른쪽 클릭: 폴더 메뉴")
    )
}

pub(crate) fn wsl_starting(ko: bool, name: &str) -> String {
    if ko {
        format!("{name} 시작 중…")
    } else {
        format!("Starting {name}…")
    }
}

// Each distribution key under Lxss: its name, its State (1 installed; 3 installing, 4 removing), the default one.
unsafe fn wsl_regs() -> Vec<WslReg> {
    let ids = hkcu_subkeys(LXSS);
    if ids.is_empty() {
        return Vec::new();
    }
    let def = cloud_text(LXSS, Some("DefaultDistribution")).unwrap_or_default();
    ids.iter()
        .filter(|id| id.starts_with('{'))
        .map(|id| {
            let key = format!(r"{LXSS}\{id}");
            WslReg {
                name: cloud_text(&key, Some("DistributionName")).unwrap_or_default(),
                ready: cloud_dword(&key, "State").is_none_or(|s| s == 1),
                default: id.eq_ignore_ascii_case(def.trim()),
            }
        })
        .collect()
}

// Reads the registrations again and remakes the buttons when the list differs; true if it did (the caller lays
// them out). No distributions (no WSL): no buttons, the toolbar as it was.
pub(crate) unsafe fn refresh_wsl() -> bool {
    let list = wsl_list(wsl_regs());
    let Some((main, hover, gone)) = app(|a| {
        let same = a.wsls.len() == list.len() && a.wsls.iter().zip(&list).all(|(w, r)| w.reg == *r);
        (!same).then(|| (a.main, a.hover, std::mem::take(&mut a.wsls)))
    }) else {
        return false;
    };
    for w in gone {
        unmake_place_button(w.h, hover);
    }
    // the class may be HKLM's: read through HKCR; none, a prompt glyph is drawn instead
    let ix = if list.is_empty() { -1 } else { reg_text(windows::Win32::System::Registry::HKEY_CLASSES_ROOT, LINUX_ICON, None).map_or(-1, |s| cloud_icon(&s)) };
    let mut made = Vec::new();
    for (k, reg) in list.into_iter().enumerate() {
        let name = HSTRING::from(reg.name.as_str()); // also the accessible name
        let h = child(main, w!("BUTTON"), PCWSTR(name.as_ptr()), BS_OWNERDRAW as u32, WINDOW_EX_STYLE(0), ID_WSL + k as i32, HFONT::default());
        add_tip(h, &wsl_tip(&reg.name));
        made.push(Wsl { reg, ix, h });
    }
    app(|a| a.wsls = made);
    mark_drive();
    true
}

// A click (or right-click) waiting for its distribution (or network share) to answer: where the user was, what to
// do then. Also a tab, drive, file's place or other pick waiting for its server (looked: `then`).
struct WslWake {
    gen: usize,
    pane: usize,
    from: String, // that pane's folder: moved on meanwhile, the click is stale
    name: String,
    path: String, // the folder opened (or whose menu comes) once it answers
    note: String,
    menu: Option<POINT>, // the folder menu there instead of opening it
    miss: Fail, // said with `name` when it can't be reached
    then: Option<Box<dyn FnOnce()>>, // looked's: what opens it, instead of open_cloud_at
}

static WSL_GEN: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static WSL_WAKE: RefCell<Option<WslWake>> = const { RefCell::new(None) };
}

// Left click (menu None), right-click / Shift+F10 (its point): a worker looks at the distribution's folder, which
// starts it when stopped, and WM_WSL_UP carries on here; the window never waits. Still starting after 300 ms, the
// status line says so.
pub(crate) unsafe fn wake_wsl(k: usize, menu: Option<POINT>) {
    if let Some(name) = app(|a| a.wsls.get(k).map(|w| w.reg.name.clone())) {
        let (path, note) = (wsl_path(&name), wsl_starting(KO.load(Ordering::Relaxed), &name));
        wake_place(name, path, note, menu);
    }
}

// The same for a network location: a NAS that sleeps or is off takes seconds (or fails) before it answers.
pub(crate) unsafe fn wake_net(k: usize, menu: Option<POINT>) {
    if let Some((name, path)) = app(|a| a.nets.get(k).map(|n| (n.reg.name.clone(), n.reg.path.clone()))) {
        let note = net_connecting(KO.load(Ordering::Relaxed), &name);
        wake_place(name, path, note, menu);
    }
}

// A worker looks at `path` off the window's thread; WM_WSL_UP carries on in wsl_up, the note shows after 300 ms.
unsafe fn wake_place(name: String, path: String, note: String, menu: Option<POINT>) {
    let (main, pane, from) = app(|a| (a.main, a.s.active, a.s.paths[a.s.active].clone()));
    let gen = WSL_GEN.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    WSL_WAKE.with(|w| *w.borrow_mut() = Some(WslWake { gen, pane, from, name, path: path.clone(), note, menu, miss: Fail::FolderCantOpen, then: None }));
    SetTimer(Some(main), TIMER_WSL, 300, None);
    let to = main.0 as usize;
    let looked = std::thread::Builder::new().spawn(move || {
        let ok = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
        _ = PostMessageW(Some(HWND(to as _)), WM_WSL_UP, WPARAM(gen), LPARAM(!ok as isize));
    });
    if looked.is_err() {
        wsl_up(gen, 1);
    }
}

// Whether folder `path` may open in pane i now, on the window's thread: a local one always, a network one once a worker
// has had its answer within LOOK_WAIT. False: its server can't be reached (said: `miss` with `name`), or it hasn't
// answered yet: "Connecting to photos…" shows, and wsl_up runs `then` when it does, by the same rules as a click on a
// network location. Either way an earlier folder still waiting is given up: this is the user's latest pick.
pub(crate) unsafe fn looked(i: usize, path: &str, miss: Fail, name: &str, then: impl FnOnce() + 'static) -> bool {
    static BUSY: AtomicUsize = AtomicUsize::new(0);
    let main = app(|a| a.main);
    let gen = match WSL_WAKE.with(|w| w.borrow_mut().take()) {
        // picked again while it waits (Ctrl+PgDn held): the worker already out there will do
        Some(w) if w.then.is_some() && w.pane == i && same_dir(&w.path, path) => w.gen,
        old => {
            if let Some(w) = old {
                wake_quiet(&w);
            }
            let to = main.0 as usize;
            let gen = WSL_GEN.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
            let late = move |err: i32| _ = PostMessageW(Some(HWND(to as _)), WM_WSL_UP, WPARAM(gen), LPARAM(err as isize));
            match look(path, LOOK_WAIT, &BUSY, net_probe, late) {
                Look::Now => return true,
                Look::Down => {
                    fail(miss, name);
                    return false;
                }
                Look::Later => gen,
            }
        }
    };
    let from = app(|a| a.s.paths[i].clone());
    let note = net_connecting(KO.load(Ordering::Relaxed), &short_name(path));
    let wake = WslWake { gen, pane: i, from, name: name.into(), path: path.into(), note, menu: None, miss, then: Some(Box::new(then)) };
    WSL_WAKE.with(|w| *w.borrow_mut() = Some(wake));
    SetTimer(Some(main), TIMER_WSL, 150, None); // with LOOK_WAIT, 300 ms after the click, as wake_place
    false
}

// The folder still waiting for its answer, if any, is given up: the user picked something else.
pub(crate) unsafe fn wake_drop() {
    if let Some(w) = WSL_WAKE.with(|w| w.borrow_mut().take()) {
        wake_quiet(&w);
    }
}

// `w` no longer waits: its "Connecting…" note goes, or never comes.
unsafe fn wake_quiet(w: &WslWake) {
    _ = KillTimer(Some(app(|a| a.main)), TIMER_WSL);
    if app(|a| a.note.as_ref().is_some_and(|n| n.0 == w.note) && a.note.take().is_some()) {
        update_status();
    }
}

// TIMER_WSL: the distribution has not answered yet: "Starting Ubuntu…" until it does (or 30 s).
pub(crate) unsafe fn wsl_slow() {
    if let Some(note) = WSL_WAKE.with(|w| w.borrow().as_ref().map(|w| w.note.clone())) {
        app(|a| a.note = Some((note, Instant::now() + Duration::from_secs(30))));
        update_status();
    }
}

// WM_WSL_UP: the answer to the latest click only, and only while the user is still where they clicked.
// `err`: 0, or the Windows error it answered with (wake_place: 1).
pub(crate) unsafe fn wsl_up(gen: usize, err: i32) {
    let Some(w) = WSL_WAKE.with(|s| {
        let mut s = s.borrow_mut();
        if s.as_ref().is_some_and(|w| w.gen == gen) {
            s.take()
        } else {
            None
        }
    }) else {
        return;
    };
    wake_quiet(&w); // the "starting" note goes with the answer
    if !app(|a| a.s.active == w.pane && a.s.paths.get(w.pane) == Some(&w.from)) {
        return; // another pane or folder since: that is where the user is now
    }
    let down = if w.then.is_some() { net_down(err, true) } else { err != 0 };
    if down {
        fail(w.miss, &w.name); // removed since, off, or WSL refused to start it
        return;
    }
    // A dialog, another menu or a drag came up while it started (or, for the folder menu, Grids is no longer in
    // front): the click is stale, dropped quietly rather than popping a menu over it or navigating under it.
    let main = app(|a| a.main);
    let (enabled, menu, busy) = hold_state(main);
    if !enabled || menu || busy || (w.menu.is_some() && GetForegroundWindow() != main) {
        return;
    }
    if let Some(then) = w.then {
        return then();
    }
    let path = &w.path;
    match w.menu {
        // no Delete / Cut: a slip would bin the whole Linux file system's root, or the whole share
        Some(at) => shell_menu(path, at, &["delete", "cut"], || open_cloud_at(&w.name, path)),
        None => open_cloud_at(&w.name, path),
    }
}

// ---------- network location buttons (top toolbar) ----------
// A NAS or server share added with Explorer's "Add a network location" (no drive letter) shows in This PC under
// "Network locations"; Directory Opus' and XYplorer's drive bars list such places too. Here a square icon button
// between the WSL distributions and the cloud folders. Only the shortcuts under NetHood are read (their saved target,
// never Resolve), so a NAS that is off is no wait; the share itself is looked at only on a click, off the window's
// thread (wake_net). A share that already has a drive letter keeps just its drive button.

const NET_LOOK: usize = 32; // NetHood entries read at most

// The buttons to show: shares (\\server\share, or a folder in one), not a WSL distribution's (it has its own button)
// nor one inside a share mapped to a drive letter (`mapped`, its RemotePath), one per path (any case, no trailing
// '\'), by name, at most MAX_NET.
pub(crate) fn net_list(raw: Vec<NetReg>, mapped: &[String]) -> Vec<NetReg> {
    let mapped: Vec<String> = mapped.iter().map(|m| m.trim().trim_end_matches('\\').to_string()).filter(|m| m.starts_with(r"\\")).collect();
    let mut v: Vec<NetReg> = raw
        .into_iter()
        .filter_map(|mut n| {
            let p = n.path.trim().trim_end_matches('\\').to_string();
            share_root(&p)?;
            if cloud_mark(&p, mapped.iter().map(String::as_str)).is_some() {
                return None;
            }
            n.name = n.name.trim().to_string();
            if n.name.is_empty() {
                n.name = p.rsplit('\\').next().unwrap_or(&p).to_string();
            }
            n.path = p;
            Some(n)
        })
        .collect();
    v.sort_by_cached_key(|n| (n.name.to_lowercase(), n.path.to_lowercase()));
    let mut seen: Vec<String> = Vec::new();
    v.retain(|n| {
        let k = n.path.to_lowercase();
        let new = !seen.contains(&k);
        seen.push(k);
        new
    });
    v.truncate(MAX_NET);
    v
}

// The \\server\share `path` is on. None: a local path, a device path (\\?\, \\.\), a server alone, or WSL's own share.
pub(crate) fn share_root(path: &str) -> Option<String> {
    let mut parts = path.trim().strip_prefix(r"\\")?.split('\\');
    let (host, share) = (parts.next()?, parts.next()?);
    let bad = host.is_empty() || share.is_empty() || matches!(host, "?" | ".") || ["wsl$", "wsl.localhost"].iter().any(|w| host.eq_ignore_ascii_case(w));
    (!bad).then(|| format!(r"\\{host}\{share}"))
}

pub(crate) fn net_tip(name: &str, path: &str) -> String {
    format!("{name} — {path} · {}", tr("open in the active pane · Right-click: folder menu", "지금 패널에서 열기 · 오른쪽 클릭: 폴더 메뉴"))
}

pub(crate) fn net_connecting(ko: bool, name: &str) -> String {
    if ko {
        format!("{name} 연결 중…")
    } else {
        format!("Connecting to {name}…")
    }
}

thread_local! {
    // NetHood as last read: each entry's (name, shortcut's modified time), and what was read from them
    static NET_SEEN: RefCell<(Vec<(String, u64)>, Vec<NetReg>)> = const { RefCell::new((Vec::new(), Vec::new())) };
}

// A shortcut's saved target, never resolved (nothing is looked up on the network); None without a path (FTP, web).
unsafe fn link_path(p: &std::path::Path) -> Option<String> {
    use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
    let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
    link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(p.as_os_str()), STGM_READ).ok()?;
    let (mut buf, mut fd) = ([0u16; 1024], WIN32_FIND_DATAW::default());
    link.GetPath(&mut buf, &mut fd, 0).ok()?;
    let s = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]);
    (!s.trim().is_empty()).then_some(s)
}

// The network locations under NetHood: a folder holding target.lnk (what the wizard makes) by the folder's name, or
// a shortcut put there by its own name. Shortcuts are read again only when an entry's name or time changed.
unsafe fn net_regs() -> Vec<NetReg> {
    // DONT_VERIFY, as Ctrl+G: the folder is not probed
    let dir = SHGetKnownFolderPath(&FOLDERID_NetHood, KF_FLAG_DONT_VERIFY, None).ok().and_then(|p| {
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    });
    let Some(rd) = dir.and_then(|d| std::fs::read_dir(d).ok()) else { return Vec::new() };
    let mut links: Vec<(String, std::path::PathBuf, u64)> = Vec::new();
    for e in until_err(rd, &mut false).take(NET_LOOK) {
        let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
        let (link, name) = if e.file_type().is_ok_and(|t| t.is_dir()) {
            (path.join("target.lnk"), name)
        } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
            let stem = path.file_stem().map_or(name, |s| s.to_string_lossy().into_owned());
            (path, stem)
        } else {
            continue; // desktop.ini and the like
        };
        let Some(t) = std::fs::metadata(&link).ok().and_then(|m| m.modified().ok()) else { continue };
        links.push((name, link, t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)));
    }
    let stamps: Vec<(String, u64)> = links.iter().map(|(n, _, t)| (n.clone(), *t)).collect();
    if let Some(same) = NET_SEEN.with(|s| (s.borrow().0 == stamps).then(|| s.borrow().1.clone())) {
        return same;
    }
    let regs: Vec<NetReg> = links.iter().filter_map(|(name, link, _)| Some(NetReg { name: name.clone(), path: link_path(link)? })).collect();
    NET_SEEN.with(|s| *s.borrow_mut() = (stamps, regs.clone()));
    regs
}

// The shares the network drive letters stand for, from their HKCU\Network entries (registry only, no WNet call).
unsafe fn mapped_shares() -> Vec<String> {
    let letters: Vec<u8> = app(|a| a.drives.iter().filter(|d| d.1 == 4).map(|d| d.0).collect()); // DRIVE_REMOTE
    letters.into_iter().filter_map(|c| cloud_text(&format!(r"Network\{}", c as char), Some("RemotePath"))).collect()
}

// Reads NetHood again and remakes the buttons when the list differs; true if it did (the caller lays them out).
// No network locations: no buttons, the toolbar as it was.
pub(crate) unsafe fn refresh_net() -> bool {
    let list = net_list(net_regs(), &mapped_shares());
    let Some((main, hover, gone)) = app(|a| {
        let same = a.nets.len() == list.len() && a.nets.iter().zip(&list).all(|(n, r)| n.reg == *r);
        (!same).then(|| (a.main, a.hover, std::mem::take(&mut a.nets)))
    }) else {
        return false;
    };
    for n in gone {
        unmake_place_button(n.h, hover);
    }
    if !list.is_empty() {
        cache_drive_icon(4); // the network drive's stock icon, as on a mapped drive's button
    }
    let mut made = Vec::new();
    for (k, reg) in list.into_iter().enumerate() {
        let name = HSTRING::from(reg.name.as_str()); // also the accessible name
        let h = child(main, w!("BUTTON"), PCWSTR(name.as_ptr()), BS_OWNERDRAW as u32, WINDOW_EX_STYLE(0), ID_NET + k as i32, HFONT::default());
        add_tip(h, &net_tip(&reg.name, &reg.path));
        made.push(Net { reg, h });
    }
    app(|a| a.nets = made);
    mark_drive();
    true
}

// ---------- Map network drive (Alt+F1's menu, the address bar's right-click menu) ----------
// Windows' own window, as Explorer's and Total Commander's command: it takes the address, the letter, the account and
// the password; Grids only fills in the share the pane is on. On its own thread, as connecting can take long; main is
// its owner, so it stays in front of Grids and Grids waits under it.

pub(crate) const WM_NET_MAPPED: u32 = WM_APP + 85; // that window closed: wParam = its result, lParam = dwDevNum

thread_local! {
    // the pane it was asked in (its window and pane_gen) while the window is up: one at a time
    static MAPPING: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
}

#[derive(Debug, PartialEq)]
pub(crate) enum Mapped {
    Drive(u8),
    NoLetter, // connected without a drive letter
    Cancelled,
    Failed,
}

// What WNetConnectionDialog1W's result and dwDevNum (1 = A:, -1 = no letter) say.
pub(crate) fn map_outcome(code: u32, dev: u32) -> Mapped {
    match (code, dev) {
        (0, 1..=26) => Mapped::Drive(b'A' + (dev - 1) as u8),
        (0, _) => Mapped::NoLetter,
        (u32::MAX, _) => Mapped::Cancelled,
        _ => Mapped::Failed,
    }
}

unsafe fn map_drive(i: usize, share: Option<String>) {
    use windows::Win32::NetworkManagement::WNet::{WNetConnectionDialog1W, CONNDLG_USE_MRU, CONNECTDLGSTRUCTW, NETRESOURCEW, RESOURCETYPE_DISK};
    let Some((main, h)) = app(|a| Some((a.main.0 as usize, a.panes[i].as_ref()?.hwnd.0 as usize))) else { return };
    if MAPPING.get().is_some() {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    MAPPING.set(Some((h, pane_gen(i))));
    let up = std::thread::Builder::new().spawn(move || {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let mut name: Option<Vec<u16>> = share.map(|s| s.encode_utf16().chain([0]).collect());
        let mut res = NETRESOURCEW { dwType: RESOURCETYPE_DISK, ..Default::default() };
        let mut dlg = CONNECTDLGSTRUCTW { cbStructure: size_of::<CONNECTDLGSTRUCTW>() as u32, hwndOwner: HWND(main as _), ..Default::default() };
        match &mut name {
            Some(n) => res.lpRemoteName = PWSTR(n.as_mut_ptr()), // no CONNDLG_RO_PATH, so it can be edited
            None => dlg.dwFlags = CONNDLG_USE_MRU, // CONNECTDLGSTRUCTW's Remarks: no address and neither flag means CONNDLG_RO_PATH
        }
        dlg.lpConnRes = &mut res;
        let code = WNetConnectionDialog1W(&mut dlg).0;
        _ = PostMessageW(Some(HWND(main as _)), WM_NET_MAPPED, WPARAM(code as usize), LPARAM(dlg.dwDevNum as isize));
        if com {
            CoUninitialize();
        }
    });
    if up.is_err() {
        net_mapped(ERROR_NOT_ENOUGH_MEMORY.0, 0);
    }
}

// WM_NET_MAPPED: the new drive's button, and the drive in the pane it was asked in if that is still where it was.
pub(crate) unsafe fn net_mapped(code: u32, dev: u32) {
    let Some(pane) = MAPPING.take() else { return };
    let c = match map_outcome(code, dev) {
        Mapped::Cancelled => return,
        Mapped::Failed => {
            let why = why_text(KO.load(Ordering::Relaxed), HRESULT::from_win32(code), false);
            return warn(format!("{}{why}", tr("Mapping the network drive failed: ", "네트워크 드라이브를 연결하지 못했습니다: ")));
        }
        Mapped::Drive(c) => Some(c),
        Mapped::NoLetter => None,
    };
    // now, not at WM_DRIVES: that window was Grids' own, so WM_ACTIVATEAPP may not come
    if !app(|a| a.drag.is_some() || a.sizing) && refresh_drives() | refresh_clouds() | refresh_wsl() | refresh_net() {
        relayout();
        redraw_all();
    }
    let Some(c) = c else { return };
    let (enabled, menu, busy) = hold_state(app(|a| a.main));
    match waiting_pane(pane).filter(|_| !defer_args(enabled, menu, busy)) {
        Some(i) => open_drive_in(i, c),
        None => set_note(format!("{}: {}", c as char, tr("connected", "연결됨"))),
    }
}

// ---------- phone / camera buttons (top toolbar) ----------
// A phone (MTP) or camera (PTP) plugged in by USB has no drive letter, so it had no button: Windows 11's This PC and
// the Files app list it with the drives, Directory Opus' and XYplorer's drive bars show it as one. Here a square icon
// button between the drive letters and the cloud folders. Looked for by a worker thread (This PC also holds network
// drives that may not answer), one at a time: at startup, and when Windows says a device came or went
// (WM_DEVICECHANGE), not when Grids comes to the front.

pub(crate) const WM_DEVICES: u32 = WM_APP + 68; // from the worker: wParam = gen; the list stays in DEV_JOB.got

/// A device itself right under This PC: THIS_PC, '\', then a device path (\\?\usb#vid_…#{…}) with nothing below it.
/// Drives (E:\), folders inside a device (…\SID-{…}) and other shell places (::{…}) are not.
pub(crate) fn device_path(parse: &str) -> bool {
    let Some((pc, rest)) = parse.split_at_checked(THIS_PC.len() + 1) else { return false };
    pc.ends_with('\\') && pc[..THIS_PC.len()].eq_ignore_ascii_case(THIS_PC) && rest.strip_prefix(r"\\?\").is_some_and(|id| !id.is_empty() && !id.contains('\\'))
}

// The buttons to show from what This PC holds: devices only, one per path (any case), by name, at most MAX_DEVICE.
pub(crate) fn device_list(raw: Vec<DeviceReg>) -> Vec<DeviceReg> {
    let mut v: Vec<DeviceReg> = raw
        .into_iter()
        .filter(|d| device_path(&d.parse))
        .map(|mut d| {
            d.name = d.name.trim().to_string();
            d
        })
        .collect();
    v.sort_by_cached_key(|d| (d.name.to_lowercase(), d.parse.to_lowercase()));
    let mut seen: Vec<String> = Vec::new();
    v.retain(|d| {
        let k = d.parse.to_lowercase();
        let new = !seen.contains(&k);
        seen.push(k);
        new
    });
    v.truncate(MAX_DEVICE);
    v
}

// Its name, or a plain one when the device gave none (in the language of the moment, so not stored).
pub(crate) fn device_label(name: &str) -> String {
    if name.trim().is_empty() {
        tr("Portable device", "휴대용 기기").to_string()
    } else {
        name.to_string()
    }
}

pub(crate) fn device_tip(name: &str) -> String {
    format!("{} — {}", device_label(name), tr("open in the active pane · Right-click: device menu", "지금 패널에서 열기 · 오른쪽 클릭: 기기 메뉴"))
}

struct DevJob {
    gen: usize,                           // bumped by every request; a list from an older one is dropped
    busy: bool,                           // the worker runs
    again: bool,                          // asked meanwhile: it looks once more before it stops
    got: Option<(usize, Vec<DeviceReg>)>, // (gen, devices found), until the window takes it
}

static DEV_JOB: Mutex<DevJob> = Mutex::new(DevJob { gen: 0, busy: false, again: false, got: None });

fn dev_job() -> std::sync::MutexGuard<'static, DevJob> {
    DEV_JOB.lock().unwrap_or_else(|e| e.into_inner())
}

// Asks the worker to look again; started if it isn't running, else it looks once more when done.
pub(crate) unsafe fn find_devices() {
    let main = app(|a| a.main).0 as usize;
    {
        let mut j = dev_job();
        j.gen = j.gen.wrapping_add(1);
        if j.busy {
            j.again = true;
            return;
        }
        j.busy = true;
    }
    if std::thread::Builder::new().spawn(move || device_worker(main)).is_err() {
        dev_job().busy = false;
    }
}

// Known limit: a device that never answers holds this worker, so the buttons stop changing; the window never waits.
fn device_worker(main: usize) {
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        loop {
            let gen = dev_job().gen;
            let found = if com { device_list(device_scan()) } else { Vec::new() };
            dev_job().got = Some((gen, found));
            _ = PostMessageW(Some(HWND(main as _)), WM_DEVICES, WPARAM(gen), LPARAM(0));
            let mut j = dev_job();
            if !std::mem::take(&mut j.again) {
                j.busy = false;
                break;
            }
        }
        if com {
            CoUninitialize();
        }
    }
}

// This PC's items that are devices. Only the parsing name of each first: a drive's display name or icon may wait
// on a sleeping disk or a lost share, so those are asked of the devices alone.
unsafe fn device_scan() -> Vec<DeviceReg> {
    let pc: IShellItem = match SHGetKnownFolderItem(&FOLDERID_ComputerFolder, KF_FLAG_DEFAULT, None) {
        Ok(pc) => pc,
        Err(_) => return Vec::new(),
    };
    let Ok(items) = pc.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return Vec::new() };
    let mut out = Vec::new();
    for _ in 0..256 {
        let (mut one, mut n) = ([None], 0u32);
        if items.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
            break;
        }
        let Some(it) = one[0].take() else { break };
        let Ok(p) = it.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING) else { continue };
        let parse = pwstr(p);
        if !device_path(&parse) {
            continue;
        }
        let name = it.GetDisplayName(SIGDN_NORMALDISPLAY).map(|p| pwstr(p)).unwrap_or_default();
        out.push(DeviceReg { parse, name, ix: device_icon(&it) });
    }
    out
}

// Its icon as a system image list index, -1 when the shell gives none (a phone glyph is drawn instead).
unsafe fn device_icon(it: &IShellItem) -> i32 {
    let Ok(pidl) = SHGetIDListFromObject(it) else { return -1 };
    let mut sfi = SHFILEINFOW::default();
    let flags = SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_SMALLICON; // an index only: no HICON to free
    let ok = SHGetFileInfoW(PCWSTR(pidl as _), FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut sfi), size_of::<SHFILEINFOW>() as u32, flags) != 0;
    CoTaskMemFree(Some(pidl as _));
    if ok {
        sfi.iIcon.max(-1)
    } else {
        -1
    }
}

// WM_DEVICES (and after a drag or resize, which hold it back): the worker's list, if it answers the latest request,
// remakes the buttons when it differs; true if it did (the caller lays them out).
pub(crate) unsafe fn devices_found() -> bool {
    let list = {
        let mut j = dev_job();
        let gen = j.gen;
        match j.got.take() {
            Some((g, list)) if g == gen => list,
            _ => return false,
        }
    };
    let Some((main, hover, gone)) = app(|a| {
        let same = a.devices.len() == list.len() && a.devices.iter().zip(&list).all(|(d, r)| d.reg == *r);
        (!same).then(|| (a.main, a.hover, std::mem::take(&mut a.devices)))
    }) else {
        return false;
    };
    for d in gone {
        unmake_place_button(d.h, hover);
    }
    let mut made = Vec::new();
    for (k, reg) in list.into_iter().enumerate() {
        let name = HSTRING::from(device_label(&reg.name)); // also the accessible name
        let h = child(main, w!("BUTTON"), PCWSTR(name.as_ptr()), BS_OWNERDRAW as u32, WINDOW_EX_STYLE(0), ID_DEVICE + k as i32, HFONT::default());
        add_tip(h, &device_tip(&reg.name));
        made.push(Device { reg, h });
    }
    app(|a| a.devices = made);
    mark_drive();
    true
}

// Left click: the device in the active pane (one unplugged since says it can't be opened).
pub(crate) unsafe fn open_device(k: usize) {
    if let Some((name, parse)) = app(|a| a.devices.get(k).map(|d| (device_label(&d.reg.name), d.reg.parse.clone()))) {
        open_cloud_at(&name, &parse);
    }
}

// Right-click, Shift+F10 or the menu key: the device's shell menu (Import pictures and videos, Properties …).
// Name and path are copies: the button may go while the menu is up.
pub(crate) unsafe fn device_menu(name: String, parse: String, at: POINT) {
    shell_menu(&parse, at, &["delete", "cut", "format"], || open_cloud_at(&name, &parse));
}

// The underline follows the active pane's drive, or its cloud folder or device instead when it is in one: on the
// 300ms status tick, and at once on a pane switch.
pub(crate) unsafe fn mark_drive() {
    let Some(hs) = app(|a| {
        let p = &a.s.paths[a.s.active];
        let cm = cloud_mark(p, a.clouds.iter().map(|c| c.reg.path.as_str()))
            .map(|k| a.clouds[k].h)
            .or_else(|| cloud_mark(p, a.devices.iter().map(|d| d.reg.parse.as_str())).map(|k| a.devices[k].h))
            .or_else(|| wsl_mark(p, a.wsls.iter().map(|w| w.reg.name.as_str())).map(|k| a.wsls[k].h))
            .or_else(|| cloud_mark(p, a.nets.iter().map(|n| n.reg.path.as_str())).map(|k| a.nets[k].h))
            .unwrap_or_default();
        let m = if cm.0.is_null() { drive_of(p) } else { None };
        (a.drive_mark != m || a.cloud_mark != cm).then(|| {
            a.drive_mark = m;
            a.cloud_mark = cm;
            place_buttons(a)
        })
    }) else {
        return;
    };
    for h in hs {
        _ = InvalidateRect(Some(h), None, false);
    }
}

// The drive, device, WSL, network location and cloud folder buttons: the ones an underline may move between.
pub(crate) fn place_buttons(a: &App) -> Vec<HWND> {
    let wsl = a.wsls.iter().map(|w| w.h).chain(a.nets.iter().map(|n| n.h));
    let more = unsafe { GetDlgItem(Some(a.main), ID_TB_MORE) }.ok(); // underlined for a marked place it gathers
    a.drives.iter().map(|d| d.2).chain(a.devices.iter().map(|d| d.h)).chain(wsl).chain(a.clouds.iter().map(|c| c.h)).chain(more).collect()
}

// Switches the UI language now: menu, toolbar tooltips, and the panes (rebuilt with their tooltips).
pub(crate) unsafe fn set_language(ko: bool) {
    fade_begin(); // before the menu and buttons change: the photo is all of the old language (apply_theme below)
    KO.store(ko, Ordering::Relaxed);
    let (main, old) = app(|a| {
        a.s.ko = ko;
        (a.main, a.view_menu)
    });
    if let Ok(m) = make_menus() {
        app(|a| a.view_menu = m);
        _ = DestroyMenu(old);
    }
    // Explorer's menu item follows the new language; a failed rewrite is undone, so say it is gone
    if ctx_menu_on() && !set_ctx_menu(true) {
        _ = MessageBeep(MB_ICONWARNING);
        let text = tr("Could not add \"Open in Grids\" to Explorer's menu", "탐색기 메뉴에 \"Grids에서 열기\"를 등록하지 못함");
        app(|a| put_warn(a, text.into(), 3));
    }
    // the session files' type name too, only while they are Grids'; a failed rewrite removed it (its own note)
    if assoc_on() && !set_assoc(true) {
        _ = MessageBeep(MB_ICONWARNING);
        let text = tr("Could not register .grids files with Grids again", ".grids 파일 연결을 다시 등록하지 못함");
        app(|a| put_warn(a, text.into(), 3));
    }
    // a button's window text is its screen reader name, in the new language too; the layout button's (no name here)
    // is the grid label drawn on it
    for (id, name, hint) in toolbar_tips() {
        if let Ok(b) = GetDlgItem(Some(main), id) {
            if !name.is_empty() {
                _ = SetWindowTextW(b, &HSTRING::from(name));
            }
            tip_text(b, hint, TTM_UPDATETIPTEXTW);
        }
    }
    if let Ok(b) = GetDlgItem(Some(main), ID_TB_UPDATE) {
        _ = SetWindowTextW(b, &HSTRING::from(tr("Update", "업데이트")));
    }
    if let Ok(b) = GetDlgItem(Some(main), ID_TB_LAYOUT) {
        layout_a11y(b);
    }
    let locked = app(|a| a.locked);
    for (c, kind, h, space) in app(|a| a.drives.iter().map(|&(c, kind, h)| (c, kind, h, a.drive_space[(c - b'A') as usize])).collect::<Vec<_>>()) {
        tip_text(h, &drive_tip(c, kind, space, locked >> (c - b'A') & 1 != 0), TTM_UPDATETIPTEXTW);
    }
    for (tip, h) in app(|a| a.clouds.iter().map(|c| (cloud_tip(&c.reg.name, &c.reg.path), c.h)).collect::<Vec<_>>()) {
        tip_text(h, &tip, TTM_UPDATETIPTEXTW);
    }
    for (tip, h) in app(|a| a.wsls.iter().map(|w| (wsl_tip(&w.reg.name), w.h)).collect::<Vec<_>>()) {
        tip_text(h, &tip, TTM_UPDATETIPTEXTW);
    }
    for (tip, h) in app(|a| a.nets.iter().map(|n| (net_tip(&n.reg.name, &n.reg.path), n.h)).collect::<Vec<_>>()) {
        tip_text(h, &tip, TTM_UPDATETIPTEXTW);
    }
    // a device without a name of its own is called that in the new language, on screen readers too
    for (name, h) in app(|a| a.devices.iter().map(|d| (d.reg.name.clone(), d.h)).collect::<Vec<_>>()) {
        _ = SetWindowTextW(h, &HSTRING::from(device_label(&name)));
        tip_text(h, &device_tip(&name), TTM_UPDATETIPTEXTW);
    }
    bin_relabel(main);
    // the address and filter edits' names and descriptions for screen readers, in the new language
    for (i, h) in app(|a| a.panes.iter().enumerate().filter_map(|(i, p)| p.as_ref().map(|p| (i, p.hwnd))).collect::<Vec<_>>()) {
        name_fields(h, i);
    }
    // a filtered pane's empty-list words follow the new language now, not at the next browse
    for i in 0..MAXP {
        if let (true, Some(fv)) = (narrowed(i), view_of::<IFolderView2>(i)) {
            set_empty_text(&fv, i);
        }
    }
    refresh_save_button();
    update_tip();
    app(|a| a.status_key.clear());
    apply_theme();
}

// The view menu's plain items, in menu order: (command, English, Korean). VIEW_TOP comes before the
// Selection colour submenu (with VIEW_WIN's submenu before the theme item), VIEW_END after the language item. The README test (view_menu_names_in_readmes)
// and the WM_COMMAND collision test read these, so a new item is checked against both READMEs.
// Each has one underlined letter ('&'; Korean in a "(&X)" tail before the tab, the same letter), so Alt or F10
// and then that letter picks it: the view_menu_letters test keeps them apart (see there for the shared ones).
pub(crate) const VIEW_TOP: [(usize, &str, &str); 21] = [
    (ID_TREE, "Folder &tree\tCtrl+Shift+E", "폴더 트리(&T)\tCtrl+Shift+E"),
    (ID_TREE_QUICK, "Show Explorer &Quick access in the folder tree", "폴더 트리에 탐색기 빠른 액세스 표시(&Q)"),
    (ID_TABS, "Tabs in &panes", "패널 탭(&P)"),
    (ID_COMPACT, "Compact spac&ing", "촘촘한 간격(&I)"),
    (ID_BIG, "&Bigger buttons", "큰 버튼(&B)"),
    (ID_FULL, "F&ull screen\tF11", "전체 화면(&U)\tF11"),
    (ID_HIDDEN, "Show &hidden files\tCtrl+H", "숨김 파일 표시(&H)\tCtrl+H"),
    (ID_GATHER, "&Open folders from Explorer windows\tCtrl+Shift+O", "탐색기 창의 폴더 가져오기(&O)\tCtrl+Shift+O"),
    (ID_EXT, "Show file name e&xtensions", "파일 확장명 표시(&X)"),
    (ID_CHECKS, "&Item check boxes", "항목 확인란(&I)"),
    (ID_COLS, "Colu&mns in this pane…\tCtrl+Shift+K", "이 패널의 열 고르기(&M)…\tCtrl+Shift+K"),
    (ID_FIT_NAME, "&Size the Name column to fit the pane", "이름 열을 패널 폭에 맞추기(&S)"),
    (ID_GROUPBY, "Group &files by…\tCtrl+F8", "묶어 보기(&F)…\tCtrl+F8"),
    (ID_VIEW_ALL, "Sho&w all panes like this one\tCtrl+Shift+9", "모든 패널을 이 패널처럼 보기(&W)\tCtrl+Shift+9"),
    (ID_KIND_INK, "Colori&ze file names by type", "파일 이름 종류별 색(&Z)"),
    (ID_DIM_IDLE, "Dim &background panes", "다른 패널 흐리게(&B)"),
    (ID_DBLUP, "Double-click &empty space: parent folder", "빈 곳 더블클릭: 위 폴더로(&E)"),
    (ID_SPOT, "Re&visited folders: select the last item", "돌아온 폴더에서 마지막 항목 고르기(&V)"),
    (ID_NET_REFRESH, "Auto-&refresh network folders", "네트워크 폴더 자동 새로 고침(&R)"),
    (ID_QUEUE, "Copy and mo&ve one at a time per disk", "같은 디스크 복사·이동은 차례로(&V)"),
    (ID_FOLLOW, "Follow &Windows light/dark", "Windows 라이트·다크 따르기(&W)"),
];
// Settings that work with Windows rather than in Grids (calling it up, starting, the notification area, Explorer),
// set once and seldom touched again: the Windows integration submenu, just above the theme item. Its letters are all its own.
// The last three are commands, not switches: make_menus puts a separator above the desktop icons' two and above the move.
pub(crate) const VIEW_WIN_ITEM: (&str, &str) = ("Wi&ndows integration", "Windows 연동(&N)");
pub(crate) const VIEW_WIN: [(usize, &str, &str); 20] = [
    (ID_HOTKEY, "Bring Grids to &front from anywhere\tWin+Alt+E", "어디서나 Grids 불러오기(&F)\tWin+Alt+E"),
    (ID_BRING_HERE, "&Bring Grids to the desktop I'm using", "Grids를 지금 쓰는 데스크톱으로 불러오기(&B)"),
    (ID_TO_MOUSE, "Win+Alt+E brings Grids to the &monitor with the mouse", "Win+Alt+E로 부르면 마우스가 있는 모니터로(&M)"),
    (ID_AUTOSTART, "&Start with Windows (minimized)", "Windows 시작 시 실행 (최소화)(&S)"),
    (ID_STARTMENU, "Find Grids from the Start menu and &Run box", "시작 메뉴·실행 창에서 Grids 찾기(&R)"),
    (ID_TRAY, "Minimize to the &notification area", "최소화하면 알림 영역으로(&N)"),
    (ID_DLGJUMP, "&Jump to Grids folders and files from file dialogs\tCtrl+Alt+G", "파일 대화 상자에서 Grids 폴더 이동·파일 넣기(&J)\tCtrl+Alt+G"),
    (ID_EXPLORER_GRAB, "Move the Explorer &window in front to Grids\tCtrl+Alt+G", "앞에 있는 탐색기 창을 Grids로 옮기기(&W)\tCtrl+Alt+G"),
    (ID_CTXMENU, "&Add \"Open in Grids\" to Explorer's right-click menu", "탐색기 오른쪽 클릭 메뉴에 \"Grids에서 열기\" 추가(&A)"),
    (ID_SENDTO, "Add Grids to Explorer's 'Send &to' menu", "탐색기 '보내기' 메뉴에 Grids 추가(&T)"),
    (ID_FAV_QUICK, "Pin favourites to Explorer's &Quick access", "즐겨찾기를 탐색기 빠른 액세스에도 고정(&Q)"),
    (ID_DEFOPEN, "Open folders in Grids &instead of Explorer", "폴더를 탐색기 대신 Grids로 열기(&I)"),
    (ID_WINE, "Win+E opens Grids instead of &Explorer", "Win+E로 탐색기 대신 Grids 열기(&E)"),
    (ID_EXT_TAB, "Open folders from other a&pps in a new tab", "다른 앱에서 연 폴더는 새 탭으로(&P)"),
    (ID_ASSOC, "&Open session files (.grids) with Grids", "세션 파일(.grids)을 Grids로 열기(&O)"),
    (ID_ON_TOP, "&Keep Grids on top of other windows", "Grids를 항상 다른 창 위에(&K)"),
    (ID_NO_CAPTURE, "&Hide Grids from screen sharing and captures", "화면 공유·캡처에서 Grids 숨기기(&H)"),
    (ID_DESK_SAVE, "Save &desktop icon positions", "바탕 화면 아이콘 자리 저장(&D)"),
    (ID_DESK_BACK, "P&ut desktop icons back where saved", "저장한 아이콘 자리로 되돌리기(&U)"),
    (ID_MOVE_APPS, "Mo&ve Grids to my apps folder…", "Grids를 내 앱 폴더로 옮기기(&V)…"),
];
// Toolbar buttons also on the view menu, so the keyboard (Alt / F10) reaches them: the buttons' own commands.
// Change layout comes first, the theme just above Follow Windows light/dark.
pub(crate) const VIEW_BUTTONS: [(usize, &str, &str); 2] = [
    (ID_TB_LAYOUT as usize, "Change &layout…", "레이아웃 바꾸기(&L)…"),
    (ID_TB_THEME as usize, "Light / &dark theme", "라이트/다크 테마(&D)"),
];
pub(crate) const VIEW_END: [(usize, &str, &str); 14] = [
    (ID_TOUR, "&Getting started tour", "처음 사용 안내(&G)"),
    (ID_PRACTICE, "Practice folder  (&J)", "연습 폴더(&J)"), // a tail in English too: J is the only letter no other item has
    (ID_VIEW_RESET, "Re&set view settings…", "보기 설정 처음으로(&S)…"),
    (ID_NOTES, "R&ecent notifications…\tCtrl+Shift+I", "최근 알림(&E)…\tCtrl+Shift+I"),
    (ID_KEY_TIPS, "Show shortcut &tips on the status line", "상태줄에 단축키 팁 표시(&T)"),
    (ID_CTRL_HINTS, "Hold &Ctrl to show shortcut hints", "Ctrl을 길게 눌러 단축키 보기(&C)"),
    (ID_TC_KEYS, "Total Co&mmander keys", "Total Commander 키로 쓰기(&M)"),
    (ID_WHATS, "&Quick help: what's this?\tShift+F1", "이건 무엇인가요?(&Q)\tShift+F1"),
    (ID_KEYS, "Ke&yboard shortcuts\tCtrl+/", "단축키(&Y)\tCtrl+/"),
    (ID_HELP, "Help t&opics\tF1", "도움말(&O)\tF1"),
    (ID_NEWS, "Wh&at's new in this version", "이번 버전에서 달라진 점(&A)"),
    (ID_UPDATES, "Check for &updates", "업데이트 확인(&U)"),
    (ID_ABOUT, "&About Grids", "Grids 정보(&A)"),
    (ID_STAR, "★ Sta&r Grids on GitHub", "★ GitHub에 별 주기(&R)"),
];
// The rest of the view menu as make_menus puts it up, letters and all: the Selection colour heading, the
// language item (one line for both languages), and the submenu's Windows accent / Custom items and presets.
// The presets' names stay plain in ACCENT_EN and the palettes (pane colour labels use them); these add the letter.
pub(crate) const VIEW_COLOUR: (&str, &str) = ("Selection &colour", "선택 색(&C)");
pub(crate) const VIEW_LANG: &str = "한국어 (&Korean)";
pub(crate) const ACCENT_SYS_ITEM: (&str, &str) = ("&Windows accent colour", "Windows 강조 색(&W)");
pub(crate) const ACCENT_PICK_ITEM: (&str, &str) = ("&Custom...", "직접 선택(&C)...");
pub(crate) const ACCENT_ITEMS: [(&str, &str); 6] =
    [("&Sky", "하늘(&S)"), ("&Gray", "그레이(&G)"), ("&Lavender", "라벤더(&L)"), ("S&age", "세이지(&A)"), ("&Peach", "피치(&P)"), ("&Rose", "로즈(&R)")];
// The background tone submenu under it: ID_TONE + index, the light theme's two (usual one first), then the dark theme's.
pub(crate) const VIEW_TONE: (&str, &str) = ("Background tone o&f the theme", "테마 바탕 톤(&F)");
pub(crate) const TONE_ITEMS: [(&str, &str); 4] =
    [("Light: &ivory", "라이트: 아이보리(&I)"), ("Light: &gray", "라이트: 회색(&G)"), ("Dark: &charcoal", "다크: 차콜(&C)"), ("Dark: &black", "다크: 검정(&B)")];
// The text size submenu under that: ID_TEXT + index, one for each of TEXT_SIZES.
pub(crate) const VIEW_TEXT: (&str, &str) = ("Text si&ze", "글자 크기(&Z)");
pub(crate) const TEXT_ITEMS: [(&str, &str); TEXT_SIZES.len()] =
    [("&Normal 100%", "보통 100%(&N)"), ("&Large 115%", "크게 115%(&L)"), ("La&rger 130%", "더 크게 130%(&R)"), ("Lar&gest 150%", "아주 크게 150%(&G)")];

// View > Reset view settings…: the switches it puts back, each with its setting. What it leaves alone (Windows' own
// settings, Windows integration, the language, update checks) is listed in the view_reset_changes test.
pub(crate) const VIEW_RESET: [(usize, fn(&Session) -> bool); 16] = [
    (ID_TREE, |s| s.tree),
    (ID_TREE_QUICK, |s| s.tree_quick),
    (ID_TABS, |s| s.tabs_on),
    (ID_COMPACT, |s| s.compact),
    (ID_BIG, |s| s.big_buttons),
    (ID_KIND_INK, |s| s.kind_ink),
    (ID_DIM_IDLE, |s| s.dim_idle),
    (ID_FIT_NAME, |s| s.fit_name),
    (ID_DBLUP, |s| s.dblup),
    (ID_SPOT, |s| s.spot),
    (ID_NET_REFRESH, |s| s.net_refresh),
    (ID_QUEUE, |s| s.queue_copies),
    (ID_FOLLOW, |s| s.follow),
    (ID_KEY_TIPS, |s| s.key_tips),
    (ID_CTRL_HINTS, |s| s.ctrl_hints),
    (ID_TC_KEYS, |s| s.tc_keys),
];

/// The view settings that differ from a new install's, by command; ID_ACCENT_SYS stands for the selection colour as a
/// whole (both themes' colours and following Windows' accent), ID_TONE for both themes' background tones, ID_TEXT for the text size.
pub(crate) fn view_changes(s: &Session, new: &Session) -> Vec<usize> {
    let colour = |s: &Session| (s.accent, s.accent_dark, s.accent_sys);
    let mut ids: Vec<usize> = VIEW_RESET.iter().filter(|(_, on)| on(s) != on(new)).map(|r| r.0).collect();
    if colour(s) != colour(new) {
        ids.push(ID_ACCENT_SYS);
    }
    if (s.tone_light, s.tone_dark) != (new.tone_light, new.tone_dark) {
        ids.push(ID_TONE);
    }
    if s.text_size != new.text_size {
        ids.push(ID_TEXT);
    }
    ids
}

/// The question's text: a line per setting that changes, by its name on the menu, then what stays.
pub(crate) fn reset_text(s: &Session, new: &Session, ko: bool) -> String {
    let t = |en: &'static str, k: &'static str| if ko { k } else { en };
    let shown = |en: &'static str, k: &'static str| t(en, k).split(['\t', '(']).next().unwrap_or_default().replace('&', "");
    let onoff = |on: bool| if on { t("on", "켬") } else { t("off", "끔") };
    let ids = view_changes(s, new);
    let mut out = String::new();
    for (id, on) in VIEW_RESET.iter().filter(|r| ids.contains(&r.0)) {
        let Some(&(_, en, k)) = VIEW_TOP.iter().chain(&VIEW_END).find(|v| v.0 == *id) else { continue };
        out += &format!("{}: {} → {}", shown(en, k), onoff(on(s)), onoff(on(new)));
        if *id == ID_FOLLOW {
            out += t(" (light or dark may change to match Windows)", " (화면 밝기가 Windows에 맞춰 바뀔 수 있음)");
        }
        out.push('\n');
    }
    if ids.contains(&ID_ACCENT_SYS) {
        // names what is lost, a colour picked by hand above all: there is no undo
        let name = |accents: &[(&str, u32)], c: u32| match accents.iter().position(|a| a.1 == c) {
            Some(k) => t(ACCENT_EN[k], LIGHT.accents[k].0),
            None => t("your own colour", "직접 고른 색"),
        };
        let mut lost = Vec::new();
        if s.accent_sys {
            lost.push(shown(ACCENT_SYS_ITEM.0, ACCENT_SYS_ITEM.1));
        }
        if s.accent != new.accent {
            lost.push(format!("{} ({})", name(&LIGHT.accents, s.accent), t("light", "라이트")));
        }
        if s.accent_dark != new.accent_dark {
            lost.push(format!("{} ({})", name(&DARK.accents, s.accent_dark), t("dark", "다크")));
        }
        out += &format!("{}: {} → {}\n", shown(VIEW_COLOUR.0, VIEW_COLOUR.1), lost.join(", "), name(&LIGHT.accents, new.accent));
    }
    if ids.contains(&ID_TONE) {
        let changed = [(0, s.tone_light, new.tone_light), (2, s.tone_dark, new.tone_dark)].into_iter().filter(|c| c.1 != c.2);
        let item = |k: usize| shown(TONE_ITEMS[k].0, TONE_ITEMS[k].1);
        let (from, to): (Vec<_>, Vec<_>) = changed.map(|(k, was, now)| (item(k + was as usize), item(k + now as usize))).unzip();
        out += &format!("{}: {} → {}\n", shown(VIEW_TONE.0, VIEW_TONE.1), from.join(", "), to.join(", "));
    }
    if ids.contains(&ID_TEXT) {
        let item = |pct: i32| TEXT_SIZES.iter().position(|&p| p == pct).map_or(String::new(), |k| shown(TEXT_ITEMS[k].0, TEXT_ITEMS[k].1));
        out += &format!("{}: {} → {}\n", shown(VIEW_TEXT.0, VIEW_TEXT.1), item(s.text_size), item(new.text_size));
    }
    out.push('\n');
    out + t(
        "Pane folders, layout, sessions, favourites, hidden files, extensions and item check boxes, the language, update checks and Windows integration stay as they are.",
        "패널 폴더·배치·세션·즐겨찾기, 숨김 파일·확장명 표시, 항목 확인란, 언어, 업데이트 확인, Windows 연동 설정은 그대로 둡니다.",
    )
}

// View > Reset view settings…: asks with the list, then flips what still differs the way the menu does, without each
// switch's own note: one note at the end, counting what really changed (a flip can be refused mid splitter drag).
unsafe fn reset_view(h: HWND) {
    let new = Session::new_install();
    let ko = KO.load(Ordering::Relaxed);
    if app(|a| view_changes(&a.s, &new)).is_empty() {
        return set_note(tr("View settings are already as on a new install", "보기 설정이 이미 처음 상태입니다").into());
    }
    let title = HSTRING::from(tr("Put these view settings back as on a new install?", "아래 보기 설정을 처음 상태로 되돌릴까요?"));
    let body = HSTRING::from(app(|a| reset_text(&a.s, &new, ko)));
    if !ask(h, &title, &body, tr("Put back", "되돌리기"), tr("Cancel", "취소")) {
        return;
    }
    let ids = app(|a| view_changes(&a.s, &new)); // read again: the question may have been up for a while
    // the colours first: following Windows' light/dark repaints with them
    if ids.contains(&ID_ACCENT_SYS) {
        app(|a| (a.s.accent, a.s.accent_dark, a.s.accent_sys) = (new.accent, new.accent_dark, new.accent_sys));
        if !HC_ON.load(Ordering::Relaxed) {
            repaint_accent();
        }
    }
    if ids.contains(&ID_TONE) {
        put_tone(false, new.tone_light);
        put_tone(true, new.tone_dark);
    }
    if ids.contains(&ID_TEXT) {
        put_text_size(new.text_size);
    }
    for &id in ids.iter().filter(|&&id| id != ID_ACCENT_SYS) {
        flip_view(h, id);
    }
    let left = app(|a| view_changes(&a.s, &new));
    let n = ids.iter().filter(|id| !left.contains(id)).count();
    set_note(match (ko, n) {
        (true, _) => format!("{n}개 보기 설정을 처음 상태로 되돌림"),
        (false, 1) => "1 view setting put back as on a new install".into(),
        (false, _) => format!("{n} view settings put back as on a new install"),
    });
}

// Flips one of VIEW_RESET's switches with all that hangs on it, saying nothing: the menu adds the note (toggle_said).
unsafe fn flip_view(h: HWND, id: usize) {
    match id {
        ID_TREE => toggle_tree(),
        ID_TREE_QUICK => toggle_tree_quick(),
        ID_TABS => toggle_tabs(),
        ID_COMPACT => toggle_spacing(false),
        ID_BIG => toggle_spacing(true),
        ID_KIND_INK => toggle_kind_ink(),
        ID_DIM_IDLE => toggle_dim_idle(),
        ID_FIT_NAME => toggle_fit_name(),
        ID_DBLUP => app(|a| a.s.dblup ^= true),
        ID_SPOT => app(|a| a.s.spot ^= true),
        ID_NET_REFRESH => app(|a| {
            a.s.net_refresh ^= true;
            (a.net, a.net_at) = (Vec::new(), None); // turned on again: every watch starts over
        }),
        // turned off, copies waiting their turn start now (set_queue wakes them)
        ID_QUEUE => set_queue(app(|a| {
            a.s.queue_copies ^= true;
            a.s.queue_copies
        })),
        ID_FOLLOW => {
            if app(|a| {
                a.s.follow ^= true;
                a.s.follow
            }) {
                _ = PostMessageW(Some(h), WM_THEME_SYNC, WPARAM(0), LPARAM(0));
            }
        }
        ID_KEY_TIPS => app(|a| a.s.key_tips ^= true),
        ID_CTRL_HINTS => app(|a| a.s.ctrl_hints ^= true),
        ID_TC_KEYS => app(|a| a.s.tc_keys ^= true),
        _ => {}
    }
}

// The selection colour submenu opening: each preset's chip in the theme's shade (the colours its ticks compare),
// and Windows' accent colour's when known. The view menu is kept, so every item is set again each time (no chip
// where there is none now) before the last set of bitmaps goes. None under high contrast: every preset is
// Windows' highlight there. "Custom..." has none.
unsafe fn accent_chips(sub: HMENU, dark: bool) {
    let hc = HC_ON.load(Ordering::Relaxed);
    let mut items = vec![(ID_ACCENT_SYS, sys_accent(dark))];
    items.extend(theme_pal(dark).accents.iter().enumerate().map(|(k, (_, c))| (ID_ACCENT + k, Some(*c))));
    let mut chips = MenuSwatches::new(app(|a| a.dpi));
    for (id, c) in items {
        match c.filter(|_| !hc) {
            Some(c) => chips.put(sub, id, Some(c)),
            None => set_item_bitmap(sub, id, HBITMAP::default()),
        }
    }
    let old = app(|a| a.accent_chips.replace(chips));
    drop(old); // its bitmaps no longer in any item
}

// The view popup opened from the top toolbar (no classic menu bar).
pub(crate) unsafe fn make_menus() -> Result<HMENU> {
    let view = CreatePopupMenu()?;
    let item = |menu: HMENU, flags: MENU_ITEM_FLAGS, id: usize, text: &str| AppendMenuW(menu, flags, id, &HSTRING::from(text));
    let [layout, theme] = VIEW_BUTTONS;
    item(view, MF_STRING, layout.0, tr(layout.1, layout.2))?;
    AppendMenuW(view, MF_SEPARATOR, 0, PCWSTR::null())?;
    for (id, en, ko) in VIEW_TOP {
        if id == ID_FOLLOW {
            let win = CreatePopupMenu()?;
            for (id, en, ko) in VIEW_WIN {
                if id == ID_DESK_SAVE || id == ID_MOVE_APPS {
                    AppendMenuW(win, MF_SEPARATOR, 0, PCWSTR::null())?;
                }
                item(win, MF_STRING, id, tr(en, ko))?;
            }
            item(view, MF_POPUP, win.0 as usize, tr(VIEW_WIN_ITEM.0, VIEW_WIN_ITEM.1))?;
            item(view, MF_STRING, theme.0, tr(theme.1, theme.2))?;
        }
        item(view, MF_STRING, id, tr(en, ko))?;
    }
    let colors = CreatePopupMenu()?;
    item(colors, MF_STRING, ID_ACCENT_SYS, tr(ACCENT_SYS_ITEM.0, ACCENT_SYS_ITEM.1))?;
    AppendMenuW(colors, MF_SEPARATOR, 0, PCWSTR::null())?;
    for (k, (en, ko)) in ACCENT_ITEMS.iter().enumerate() {
        item(colors, MF_STRING, ID_ACCENT + k, tr(en, ko))?;
    }
    AppendMenuW(colors, MF_SEPARATOR, 0, PCWSTR::null())?;
    item(colors, MF_STRING, ID_ACCENT_PICK, tr(ACCENT_PICK_ITEM.0, ACCENT_PICK_ITEM.1))?;
    item(view, MF_POPUP, colors.0 as usize, tr(VIEW_COLOUR.0, VIEW_COLOUR.1))?;
    let tones = CreatePopupMenu()?;
    for (k, (en, ko)) in TONE_ITEMS.iter().enumerate() {
        if k == 2 {
            AppendMenuW(tones, MF_SEPARATOR, 0, PCWSTR::null())?;
        }
        item(tones, MF_STRING, ID_TONE + k, tr(en, ko))?;
    }
    item(view, MF_POPUP, tones.0 as usize, tr(VIEW_TONE.0, VIEW_TONE.1))?;
    let sizes = CreatePopupMenu()?;
    for (k, (en, ko)) in TEXT_ITEMS.iter().enumerate() {
        item(sizes, MF_STRING, ID_TEXT + k, tr(en, ko))?;
    }
    item(view, MF_POPUP, sizes.0 as usize, tr(VIEW_TEXT.0, VIEW_TEXT.1))?;
    AppendMenuW(view, MF_SEPARATOR, 0, PCWSTR::null())?;
    item(view, MF_STRING, ID_LANG, VIEW_LANG)?;
    AppendMenuW(view, MF_SEPARATOR, 0, PCWSTR::null())?;
    for (id, en, ko) in VIEW_END {
        item(view, MF_STRING, id, tr(en, ko))?;
    }
    Ok(view)
}


// Alt let go alone, or F10: the view menu under its button with its first item lit, so ↑/↓ and Enter pick at
// once and a screen reader reads that item. Not mid splitter drag, resize or Ctrl+Alt+arrow, nor while a mouse
// button is down or another window of Grids is in front.
pub(crate) unsafe fn view_menu_key() {
    let (main, busy) = app(|a| (a.main, a.drag.is_some() || a.nudge.is_some() || a.sizing));
    let pressed = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
    if busy
        || !IsWindowVisible(main).as_bool()
        || IsIconic(main).as_bool()
        || !IsWindowEnabled(main).as_bool()
        || GetActiveWindow() != main
        || !GetCapture().is_invalid()
        || pressed(VK_LBUTTON)
        || pressed(VK_RBUTTON)
        || pressed(VK_MBUTTON)
    {
        return;
    }
    // taken by the menu's own loop once it is up (a click on the button still opens it with nothing lit)
    _ = PostMessageW(Some(main), WM_KEYDOWN, WPARAM(VK_DOWN.0 as usize), LPARAM(0));
    popup_menu(app(|a| a.view_menu), ID_TB_VIEW);
}

pub(crate) unsafe fn popup_menu(menu: HMENU, id: i32) {
    let main = app(|a| a.main);
    let mut rc = RECT::default();
    if let Ok(b) = GetDlgItem(Some(main), id) {
        _ = GetWindowRect(b, &mut rc);
    }
    // its picks come as WM_COMMAND; the lit item's help shows on the status line meanwhile
    _ = with_menu_help(HelpMenu::View, || TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_TOPALIGN, rc.left, rc.bottom + 4, None, main, None));
}
