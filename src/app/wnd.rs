use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId};

use crate::imports::*;
use super::*;
use crate::ui::*;
use crate::pane::*;
use crate::session::*;
use crate::shell::*;
use crate::i18n::*;
use crate::settings;

// ---------- window procs ----------

pub(crate) fn xy(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xffff) as i16 as i32, ((lp.0 >> 16) & 0xffff) as i16 as i32)
}

/// Fold pointer moves already queued for this window into one point.
/// Stops at the first other message, so a button-up is not pulled out from behind a move.
/// Skipping the layout because a move is queued would freeze the strip for the whole drag.
fn latest_drag_point(h: HWND, x: i32, y: i32) -> (i32, i32) {
    let mut x = x;
    let mut y = y;
    loop {
        let mut msg = MSG::default();
        if unsafe { !PeekMessageW(&mut msg, Some(h), 0, 0, PM_NOREMOVE).as_bool() } || msg.message != WM_MOUSEMOVE {
            break;
        }
        // Remove that next message. A filtered remove could pull a later move out from behind a button-up.
        if unsafe { !PeekMessageW(&mut msg, Some(h), 0, 0, PM_REMOVE).as_bool() } || msg.message != WM_MOUSEMOVE {
            break;
        }
        (x, y) = xy(msg.lParam);
    }
    (x, y)
}

/// One status-timer pass: the bar, remembered view state, a failed save, and the preview backup.
pub(crate) unsafe fn status_tick() {
    update_status();
    check_dirty();
    retry_save();
    poll_preview();
}

const STATUS_RUNNING: isize = 1;
const STATUS_PAUSED: isize = 2;

fn status_flag(h: HWND) -> isize {
    unsafe { GetPropW(h, w!("MaguroStatusOn")).0 as isize }
}

fn this_process_foreground() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        let _ = GetWindowThreadProcessId(fg, Some(&mut pid));
        pid == std::process::id()
    }
}

/// The 300ms timer is off while the window is minimized or the app is in the background.
/// A timer that was never started stays that way, so creation size messages do not read views.
pub(crate) unsafe fn pause_status_timer(h: HWND) {
    if h.0.is_null() {
        return;
    }
    let _ = KillTimer(Some(h), TIMER_STATUS);
    if status_flag(h) == STATUS_RUNNING {
        let _ = SetPropW(h, w!("MaguroStatusOn"), Some(HANDLE(STATUS_PAUSED as *mut core::ffi::c_void)));
    }
}

/// Starts the timer unless it is already running. Does not restart the countdown.
pub(crate) unsafe fn arm_status_timer(h: HWND) {
    if h.0.is_null() || IsIconic(h).as_bool() || status_flag(h) == STATUS_RUNNING {
        return;
    }
    SetTimer(Some(h), TIMER_STATUS, 300, None);
    let _ = SetPropW(h, w!("MaguroStatusOn"), Some(HANDLE(STATUS_RUNNING as *mut core::ffi::c_void)));
}

/// Arm the timer after a minimize or an app switch, and read once so the bar is not a tick behind.
pub(crate) unsafe fn resume_status_timer(h: HWND) {
    if h.0.is_null() || IsIconic(h).as_bool() {
        return;
    }
    let paused = status_flag(h) == STATUS_PAUSED;
    arm_status_timer(h);
    if paused {
        status_tick();
    }
}

/// Marks the splitter under the pointer. Only the old and new lines are repainted.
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
    if old.is_none() && d.is_some() {
        let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
        _ = TrackMouseEvent(&mut t);
    }
}

pub(crate) unsafe fn cursor_for(h: HWND) -> Option<Hit> {
    let mut pt = POINT::default();
    _ = GetCursorPos(&mut pt);
    _ = ScreenToClient(h, &mut pt);
    app(|a| hit(&geo(a), pt.x, pt.y))
}

/// `WM_NCHITTEST` for a child that should let a plate splitter through.
/// The point is in screen pixels. It is tested in the main window's client.
/// The vertical-tab grip stays on the strip window. A nested `app()` is skipped.
pub(crate) unsafe fn nchit_passes_to_splitter(child: HWND, lp: LPARAM) -> bool {
    let mut pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
    app_try(|a| {
        if a.main.0.is_null() || !ScreenToClient(a.main, &mut pt).as_bool() {
            return false;
        }
        match hit(&geo(a), pt.x, pt.y) {
            Some(Hit::VTab) if child == a.tabs_hwnd => false,
            Some(_) => true,
            None => false,
        }
    })
    .unwrap_or(false)
}

pub(crate) extern "system" fn main_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    crate::crash::catch_wnd(std::panic::AssertUnwindSafe(|| main_proc_inner(h, msg, wp, lp)))
}
fn main_proc_inner(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        bind_hwnd(h);
        if matches!(msg, WM_IME_SETCONTEXT | WM_IME_NOTIFY | WM_IME_CONTROL | WM_IME_REQUEST | WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION | WM_IME_COMPOSITION | WM_IME_CHAR) {
            return DefWindowProcW(h, msg, wp, lp);
        }
        if window_count() == 0 {
            return DefWindowProcW(h, msg, wp, lp);
        }
        match msg {
            msg if msg == crate::harness::WM_HARNESS => {
                return crate::harness::on_ui(lp);
            }
            // While the user drags the window edge, lay the panes out once at the end (same cost reason as splitters).
            WM_SIZE => {
                let kind = wp.0 as u32;
                if kind == SIZE_MINIMIZED {
                    crate::toolbar::dismiss_for(h, crate::toolbar::TipCause::Minimize);
                }
                let sizing = app(|a| {
                    if kind != SIZE_MINIMIZED {
                        a.was_max = kind == SIZE_MAXIMIZED;
                    }
                    a.sizing
                });
                if !sizing {
                    relayout();
                    redraw_all(); // maximize / restore
                }
                // Back from minimized: WM_ACTIVATE arrived while minimized and left focus alone.
                let f = GetFocus();
                if kind != SIZE_MINIMIZED && !app(|a| a.focus_wait) && GetActiveWindow() == h && (f.is_invalid() || f == h) {
                    restore_focus();
                }
                // Minimized: stop. Restoring while this process is in front reads once.
                // A size message while the app is inactive must not start the timer again.
                if kind == SIZE_MINIMIZED {
                    pause_status_timer(h);
                } else if status_flag(h) == STATUS_PAUSED && this_process_foreground() {
                    resume_status_timer(h);
                }
                crate::pane::marks_overlay::on_main_size(kind);
            }
            WM_ENTERSIZEMOVE => {
                app(|a| a.sizing = true);
                kids_cancel(); // the '›' is about to move
                crate::pane::marks_overlay::on_enter_size();
            }
            WM_EXITSIZEMOVE => {
                app(|a| a.sizing = false);
                refresh_drives(); // one that came or went mid-resize
                relayout();
                redraw_all();
                note_save();
                crate::pane::marks_overlay::on_exit_size();
            }
            // Wake from sleep or hibernate. Both resume broadcasts arrive; the second finds
            // the probe already queued. Return immediately: the redirector is not touched here.
            msg if msg == crate::pane::WM_POWERBROADCAST => {
                if power_resume(wp.0 as u32) {
                    resume_shares(h);
                }
                return LRESULT(1);
            }
            // A drive came or went. Only queued: no disk call while the system waits on the reply,
            // and TRUE grants a removal query.
            WM_DEVICECHANGE => {
                _ = PostMessageW(Some(h), WM_DRIVES, WPARAM(0), LPARAM(0));
                return LRESULT(1);
            }
            // A network drive or subst sends no device message. Look again when Maguro comes forward.
            WM_ACTIVATEAPP => {
                crate::pane::dark_sel::on_front();
                // The chord hold ends when its vk is already up. The key-up may belong to another app.
                crate::keys::release_global_on_activate();
                if wp.0 != 0 {
                    _ = PostMessageW(Some(h), WM_DRIVES, WPARAM(0), LPARAM(0));
                    resume_status_timer(h);
                    crate::toolbar::arm_tip_leave(h);
                } else {
                    crate::toolbar::dismiss_for(h, crate::toolbar::TipCause::Inactive);
                    pause_status_timer(h);
                }
            }
            WM_DRIVES => {
                if !app(|a| a.drag.is_some() || a.sizing) && refresh_drives() {
                    relayout();
                    redraw_all();
                }
            }
            WM_PAINT => paint_main(h),
            WM_ERASEBKGND => return LRESULT(1), // paint_main covers everything
            WM_DRAWITEM => {
                draw_button(&*(lp.0 as *const DRAWITEMSTRUCT));
                return LRESULT(1);
            }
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
            WM_TIMER if wp.0 == TIMER_STATUS => status_tick(),
            WM_TIMER if wp.0 == TIMER_PREVIEW => {
                _ = KillTimer(Some(h), TIMER_PREVIEW);
                run_preview(false);
            }
            WM_TIMER if wp.0 == TIMER_SAVE => {
                _ = KillTimer(Some(h), TIMER_SAVE);
                save_session();
            }
            WM_TIMER if wp.0 == TIMER_FVIEWS => {
                _ = KillTimer(Some(h), TIMER_FVIEWS);
                crate::folderview::flush();
            }
            WM_TIMER if wp.0 == TIMER_WINS => {
                _ = KillTimer(Some(h), TIMER_WINS);
                open_stashed();
            }
            WM_TIMER if wp.0 == TIMER_CTX_WARM => crate::shell::warmup::on_timer(h),
            WM_TIMER if wp.0 == TIMER_DROP => on_tree_drop_timer(h),
            WM_TIMER if wp.0 == TIMER_TAB_HOVER => on_tab_hover_timer(h),
            WM_TIMER if wp.0 == TIMER_DLG_WATCH || wp.0 == TIMER_DLG_JUMP || wp.0 == TIMER_DLG_RETRY => crate::dialogjump::on_timer(wp.0),
            WM_TIMER if wp.0 == TIMER_LIST => crate::shell::listsync::on_timer(h),
            WM_TIMER if wp.0 == TIMER_PARK => on_park_timer(h),
            WM_TIMER if wp.0 == TIMER_SHELL => on_shell_timer(h),
            WM_TIMER if wp.0 == TIMER_TAB_SWITCH => on_tab_switch_timer(h),
            WM_TIMER if crate::pane::marks_overlay::on_timer(h, wp.0) => {}
            WM_TIMER if crate::pane::dark_sel::on_timer(h, wp.0) => {}
            crate::pane::marks_overlay::WM_STAR => crate::pane::marks_overlay::on_snapshot(h),
            crate::pane::dark_sel::WM_DARKSEL => crate::pane::dark_sel::on_ready(h),
            WM_SETCURSOR if wp.0 == h.0 as usize && (lp.0 & 0xffff) as u32 == HTCLIENT => {
                let Some(d) = app(|a| a.drag).or_else(|| cursor_for(h)) else {
                    return DefWindowProcW(h, msg, wp, lp);
                };
                let c = match d {
                    Hit::Side | Hit::Col(_) | Hit::Preview | Hit::VTab => IDC_SIZEWE,
                    Hit::Row(..) | Hit::SideSplit => IDC_SIZENS,
                };
                SetCursor(LoadCursorW(None, c).ok());
                return LRESULT(1);
            }
            WM_LBUTTONDOWN => {
                let (x, y) = xy(lp);
                if let Some(d) = app(|a| hit(&geo(a), x, y)) {
                    gap_hover(h, None);
                    app(|a| {
                        a.drag = Some(d);
                        if d == Hit::VTab {
                            let px = geo(a).vtab;
                            a.vtab_live = Some(VtabLive::begin(a.s.vertical_tabs_width, px));
                        }
                    });
                    SetCapture(h);
                    if d == Hit::VTab {
                        for b in app(|a| a.bars) {
                            _ = ShowWindow(b, SW_HIDE);
                        }
                    }
                }
            }
            WM_MOUSELEAVE => gap_hover(h, None),
            WM_MOUSEMOVE => {
                let (mut x, mut y) = xy(lp);
                if app(|a| a.drag.is_none()) {
                    gap_hover(h, app(|a| hit(&geo(a), x, y)));
                } else if app(|a| a.drag == Some(Hit::VTab)) {
                    // One layout for the burst. The side-panel splitter still sees every move.
                    (x, y) = latest_drag_point(h, x, y);
                }
                let moved = app(|a| {
                    let d = a.drag?;
                    let g = geo(a);
                    let min_w = pane_min_w(a.dpi);
                    let min_h = pane_min_h(a.dpi);
                    let mut place = false;
                    match d {
                        Hit::Side => a.s.side = side_drag_width(x, g.gap),
                        Hit::SideSplit => a.s.side_split = tree_share_at(y - g.gap / 2, g.top, g.bot - g.top, g.gap, side_min(a.dpi), a.s.fav_top),
                        Hit::Col(k) => {
                            let len = g.w - g.pad - g.gx;
                            drag_ratio(&mut a.s.colr, k, x - g.gap / 2, g.gx, len, g.gap, min_w);
                            if let Some(r) = ratios_matching_min(&a.s.colr, len, g.gap, min_w) {
                                a.s.colr = r;
                            }
                        }
                        Hit::Row(c, k) => {
                            let len = g.bot - g.top;
                            drag_ratio(&mut a.s.rowr[c], k, y - g.gap / 2, g.top, len, g.gap, min_h);
                            if let Some(r) = ratios_matching_min(&a.s.rowr[c], len, g.gap, min_h) {
                                a.s.rowr[c] = r;
                            }
                        }
                        Hit::Preview => {
                            let min_left = g.gx + pane_min_w(a.dpi);
                            let max_left = (g.w - g.pad - 1).max(min_left);
                            let left = (x + g.gap / 2).clamp(min_left, max_left);
                            let px = (g.w - g.pad - left).max(1);
                            a.s.preview_w = preview_dip(px, a.dpi);
                        }
                        Hit::VTab => {
                            // The session field stays put. `pending` is what a release will store.
                            let left = vtab_left(g.side, g.gap);
                            let cols = a.s.heights.len() as i32;
                            let room = vtab_room_px(g.w, left, g.pad, g.gap, cols, min_w);
                            let dip = vtab_drag_dip(x, left, a.dpi, g.w, room);
                            let (_, px) = vtab_and_side(true, dip, a.dpi, g.w, a.s.side_shown(), a.s.side, cols);
                            let live = a.vtab_live.unwrap_or_else(|| VtabLive::begin(a.s.vertical_tabs_width, g.vtab));
                            let (live, now) = live.moved(dip, px);
                            a.vtab_live = Some(live);
                            place = now;
                        }
                    }
                    // The strip drag must not write the side panel's temporary clamp back.
                    // A wide strip only borrows that room; narrowing it restores the panel.
                    if d != Hit::VTab {
                        a.s.side = kept_side(a.s.side_shown(), a.s.side, geo(a).side);
                    }
                    Some((d, place))
                });
                if let Some((kind, place)) = moved {
                    if drag_places_live(kind) {
                        // The strip and the panes move now. The guide bar stays hidden.
                        // Settings are written in `end_drag`, on button-up or a lost capture.
                        if place {
                            place_vtab_live();
                        }
                        SetCursor(LoadCursorW(None, IDC_SIZEWE).ok());
                    } else {
                        // Other splitters: panes stay put until release. Moving Explorer views per
                        // mouse move is ~120ms, so the guide bar tracks the new edge instead.
                        show_bars();
                    }
                }
            }
            WM_LBUTTONUP => {
                _ = ReleaseCapture();
                end_drag();
            }
            WM_CAPTURECHANGED => end_drag(),
            WM_LBUTTONDBLCLK => {
                let (x, y) = xy(lp);
                let d = app(|a| hit(&geo(a), x, y));
                app(|a| match d {
                    Some(Hit::Side) => a.s.side = 240 * a.dpi / 96,
                    Some(Hit::SideSplit) => a.s.side_split = 0.5,
                    Some(Hit::Col(_)) => a.s.colr = even(a.s.heights.len()),
                    Some(Hit::Row(c, _)) => a.s.rowr[c] = even(a.s.heights[c]),
                    Some(Hit::Preview) => a.s.preview_w = 0,
                    Some(Hit::VTab) => {
                        a.vtab_live = None;
                        a.s.vertical_tabs_width = VTAB_W;
                    }
                    None => {}
                });
                if matches!(d, Some(Hit::SideSplit)) {
                    note_save();
                }
                if matches!(d, Some(Hit::Preview | Hit::VTab)) {
                    publish_shared();
                    note_save();
                }
                relayout();
                redraw_all();
                if matches!(d, Some(Hit::Preview | Hit::VTab)) {
                    across_windows(|| {
                        relayout();
                        redraw_all();
                    });
                }
            }
            WM_COMMAND => match wp.0 & 0xffff {
                id if id == ID_TB_LAYOUT as usize => open_grid(),
                id if id == ID_TB_SAVE as usize => save_current(),
                id if id == ID_TB_LIST as usize => crate::tablist::open_toggle(),
                id if id == ID_TB_LOAD as usize => open_session_list(),
                ID_SESS_SAVE => save_current(),
                ID_SESS_OPEN => open_session_list(),
                id if workspace_command(id) => {}
                id if id == ID_TB_FAV as usize => open_fav_manager(h),
                // Same windows as the gear menu rows and Ctrl+Shift+B / Ctrl+Shift+W.
                id if id == ID_TB_BASKET as usize => crate::basket::toggle(),
                id if id == ID_TB_WATCH as usize => crate::watch::open(h),
                id if id == ID_TB_SET as usize => popup_menu(app(|a| a.view_menu), ID_TB_SET),
                id if (ID_DRIVE as usize..ID_DRIVE as usize + 26).contains(&id) => {
                    let i = app(|a| a.s.active);
                    if navigate(i, &format!("{}:\\", (b'A' + (id - ID_DRIVE as usize) as u8) as char)) {
                        focus_view(i);
                    } else {
                        _ = MessageBeep(MB_ICONWARNING); // no medium, or gone since the button was drawn
                    }
                }
                ID_HIDDEN => toggle_hidden(),
                ID_PANEL => toggle_tree(),
                ID_SIDE_FAV => crate::set_side_half(true, !app(|a| a.s.show_fav())),
                ID_SIDE_TREE => crate::set_side_half(false, !app(|a| a.s.show_tree())),
                ID_PREVIEW => toggle_preview(),
                ID_VTABS => settings::toggle_vertical_tabs(),
                ID_GATHER => gather_explorer(),
                ID_BASKET => crate::basket::toggle(),
                ID_RECENT => {
                    let i = app(|a| a.s.active);
                    crate::pane::recent::open_recent(i);
                }
                ID_REVEAL => {
                    // Not on the gear menu. The recent-files menu and Ctrl+Enter still reveal.
                    let i = app(|a| a.s.active);
                    crate::pane::recent::show_selection(i);
                }
                ID_HOTKEY => toggle_hotkey(),
                ID_FOLDER_APP => settings::toggle_default_folder_app(h),
                ID_FOLLOW => {
                    let follow = app(|a| {
                        if a.s.theme == 0 {
                            a.s.theme = if a.s.dark { 2 } else { 1 };
                            false
                        } else {
                            a.s.theme = 0;
                            true
                        }
                    });
                    publish_shared();
                    if follow {
                        _ = PostMessageW(Some(h), WM_THEME_SYNC, WPARAM(0), LPARAM(0));
                    }
                    save_session();
                    settings::redraw();
                }
                ID_THEME => {
                    let dark = app(|a| a.s.dark);
                    app(|a| a.s.theme = if dark { 1 } else { 2 });
                    apply_theme();
                    save_session();
                }
                ID_EXT => {
                    let on = app(|a| {
                        a.s.ext ^= true;
                        a.s.ext
                    });
                    apply_ext(on);
                    save_session();
                    settings::redraw();
                }
                ID_DBLUP => {
                    app(|a| a.s.dblup ^= true);
                    settings::redraw();
                }
                ID_SETTINGS => settings::open(h),
                ID_WATCH => crate::watch::open(h),
                ID_MARKS_LIST => crate::marks::open_list(h),
                ID_DISK_USAGE => crate::diskusage::open_current(h),
                ID_LANG_AUTO => set_language(Lang::Auto),
                id if (ID_LANG_FIRST..ID_LANG_FIRST + 64).contains(&id) => {
                    if let Some((lang, _)) = language_choices().get(id - ID_LANG_FIRST) {
                        set_language(*lang);
                    }
                }
                ID_HELP => open_help(),
                // Post so SendMessage(WM_COMMAND, ID_ABOUT) returns before the modal About loop runs.
                ID_ABOUT => {
                    _ = PostMessageW(Some(h), WM_ABOUT, WPARAM(0), LPARAM(0));
                }
                id @ ID_ACCENT..=1405 => set_accent(pal().accents[id - ID_ACCENT].1),
                ID_ACCENT_PICK => pick_accent(),
                ID_KEYS => toggle_keys(),
                id if crate::winmerge::gear(h, id) => {}
                id if crate::toolbar::command(h, id) => {}
                _ => {}
            },
            WM_INITMENUPOPUP => {
                let (menu, dblup, accent, lang, panel, preview, ext, hot) = app(|a| (a.view_menu, a.s.dblup, a.s.accent_now(), a.s.lang, a.s.side_shown(), a.s.preview_on, a.s.ext, a.hot_on));
                // Submenus (language, colours, WinMerge panes) also send this. Rebuilding then destroys the one that just opened.
                if HMENU(wp.0 as _) == menu {
                    crate::winmerge::sync_gear(menu);
                    sync_workspace_menu(menu);
                }
                // MF_BYCOMMAND searches submenus, so checks still reach View, Appearance, and Behavior.
                let check = |id: usize, on: bool| CheckMenuItem(menu, id as u32, (MF_BYCOMMAND | if on { MF_CHECKED } else { MF_UNCHECKED }).0);
                check(ID_HIDDEN, hidden());
                check(ID_PANEL, panel);
                check(ID_SIDE_FAV, app(|a| a.s.show_fav()));
                check(ID_SIDE_TREE, app(|a| a.s.show_tree()));
                check(ID_PREVIEW, preview);
                sync_vertical_tabs_menu(menu);
                check(ID_EXT, ext);
                check(ID_FOLLOW, app(|a| a.s.theme == 0));
                _ = ModifyMenuW(menu, ID_THEME as u32, MF_BYCOMMAND | MF_STRING, ID_THEME as usize, &HSTRING::from(theme_action_label()));
                check(ID_HOTKEY, hot);
                if let Some(i) = crate::keys::index("app.front") {
                    let label = format!("{}\t{}", tr(crate::Key::BringMaguroFrontFromAnywhere), crate::keys::chord_text(i));
                    _ = ModifyMenuW(menu, ID_HOTKEY as u32, MF_BYCOMMAND | MF_STRING, ID_HOTKEY as usize, &HSTRING::from(label));
                }
                if let Some(i) = crate::keys::index("view.panel") {
                    let label = format!("{}\t{}", tr(crate::Key::LeftPanel), crate::keys::chord_text(i));
                    _ = ModifyMenuW(menu, ID_PANEL as u32, MF_BYCOMMAND | MF_STRING, ID_PANEL as usize, &HSTRING::from(label));
                }
                if let Some(i) = crate::keys::index("view.preview") {
                    let label = format!("{}\t{}", tr(crate::Key::PreviewPane), crate::keys::chord_text(i));
                    _ = ModifyMenuW(menu, ID_PREVIEW as u32, MF_BYCOMMAND | MF_STRING, ID_PREVIEW as usize, &HSTRING::from(label));
                }
                if let Some(i) = crate::keys::index("file.basket") {
                    let label = format!("{}\t{}", tr(crate::Key::FileBasket), crate::keys::chord_text(i));
                    _ = ModifyMenuW(menu, ID_BASKET as u32, MF_BYCOMMAND | MF_STRING, ID_BASKET, &HSTRING::from(label));
                }
                check(ID_BASKET, crate::basket::alive());
                if let Some(i) = crate::keys::index("view.gather") {
                    let label = format!(
                        "{}\t{}",
                        tr(crate::Key::OpenFoldersFromExplorerWindows),
                        crate::keys::chord_text(i)
                    );
                    _ = ModifyMenuW(menu, ID_GATHER as u32, MF_BYCOMMAND | MF_STRING, ID_GATHER as usize, &HSTRING::from(label));
                }
                _ = ModifyMenuW(menu, ID_RECENT as u32, MF_BYCOMMAND | MF_STRING, ID_RECENT, &HSTRING::from(crate::pane::recent::open_label()));
                // Show in folder is not on this menu. Do not refresh ID_REVEAL here: that id used to
                // match another gear row, and a refresh would rename or gray it.
                if let Some(i) = crate::keys::index("sess.save") {
                    let label = format!("{}\t{}", tr(crate::Key::SaveThisTab), crate::keys::chord_text(i));
                    _ = ModifyMenuW(menu, ID_SESS_SAVE as u32, MF_BYCOMMAND | MF_STRING, ID_SESS_SAVE, &HSTRING::from(label));
                }
                if let Some(i) = crate::keys::index("watch.open") {
                    let label = format!("{}\t{}", tr(crate::Key::FolderWatch), crate::keys::chord_text(i));
                    _ = ModifyMenuW(menu, ID_WATCH as u32, MF_BYCOMMAND | MF_STRING, ID_WATCH, &HSTRING::from(label));
                }
                if let Some(i) = crate::keys::index("marks.list") {
                    let label = format!("{}\t{}", tr(crate::Key::ImportantList), crate::keys::chord_text(i));
                    _ = ModifyMenuW(menu, ID_MARKS_LIST as u32, MF_BYCOMMAND | MF_STRING, ID_MARKS_LIST, &HSTRING::from(label));
                }
                check(ID_MARKS_LIST, crate::marks::list_open());
                check(ID_DBLUP, dblup);
                // Same cache as Settings → General. Reload first so a change made outside this menu still checks.
                crate::folderapp::reload_shown();
                sync_default_folder_menu(menu);
                check(ID_LANG_AUTO, lang == Lang::Auto);
                for (i, (choice, _)) in language_choices().into_iter().enumerate() {
                    check(ID_LANG_FIRST + i, lang == choice);
                }
                for (k, (_, c)) in pal().accents.iter().enumerate() {
                    check(ID_ACCENT + k, *c == accent);
                }
            }
            WM_COPYDATA => {
                let cd = &*(lp.0 as *const CopyData);
                if cd.dw != COPY_ID {
                    return LRESULT(0);
                }
                // copy first: the sender's buffer is only valid during this call
                let (parent, args) = if cd.cb == 0 || cd.lp.is_null() {
                    (0, Vec::new())
                } else {
                    let text = String::from_utf16_lossy(std::slice::from_raw_parts(cd.lp as *const u16, cd.cb as usize / 2));
                    crate::folderapp::parse_handoff(&text)
                };
                open_forwarded(parent, args);
                return LRESULT(1);
            }
            WM_ACTIVATE => {
                crate::pane::dark_sel::on_front();
                // GetFocus stays on the list after deactivation. Repaint so idle grey shows.
                crate::pane::native::on_activate();
                // Back in front: refresh Explorer pins and favourite files if either group is open.
                // Debounced in request_pins. One read fills both lists.
                let (state, min) = ((wp.0 & 0xffff) as u32, (wp.0 >> 16) & 0xffff != 0);
                // A tracking tip survives deactivation: the button never sees WM_MOUSELEAVE.
                if state == WA_INACTIVE || min {
                    crate::toolbar::dismiss_for(h, if min { crate::toolbar::TipCause::Minimize } else { crate::toolbar::TipCause::Inactive });
                } else {
                    crate::toolbar::arm_tip_leave(h);
                }
                if state != WA_INACTIVE {
                    app(|a| a.last_front = a.cur);
                    request_pins(false);
                    crate::shell::warmup::on_activate();
                }
                // Keyboard activation restores focus at once. A click waits until that click is handled.
                if state == WA_INACTIVE {
                    keep_focus(h);
                    hide_addr_tip();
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
            WM_SYSCOMMAND => {
                if (wp.0 as u32) & 0xfff0 == SC_MINIMIZE {
                    crate::toolbar::dismiss_for(h, crate::toolbar::TipCause::Minimize);
                    keep_focus(h);
                }
                return DefWindowProcW(h, msg, wp, lp);
            }
            WM_KILLFOCUS => {
                crate::toolbar::note_focus_left(h, HWND(wp.0 as *mut std::ffi::c_void));
                return DefWindowProcW(h, msg, wp, lp);
            }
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
            WM_DPICHANGED => {
                kids_cancel();
                let dpi = (wp.0 & 0xffff) as i32;
                app(|a| {
                    a.s.side = a.s.side * dpi / a.dpi;
                    a.s.side_dpi = dpi;
                    a.dpi = dpi;
                });
                apply_font();
                fit_load();
                let r = &*(lp.0 as *const RECT);
                _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                crate::pane::marks_overlay::on_dpi();
                crate::pane::dark_sel::on_dpi();
            }
            // Restart or sign-out does not send WM_CLOSE. Saving here keeps the last folders.
            WM_ENDSESSION if wp.0 != 0 => {
                crate::remote::unmount_all();
                if !crate::store::saves_suppressed() {
                    flush_folder_views();
                    save_session();
                    crate::store::flush_writes();
                }
            }
            // Windows light/dark or Folder Options changed. Queued so nothing is drawn inside the broadcast.
            WM_SETTINGCHANGE => {
                if lp.0 != 0 {
                    let wide = PCWSTR(lp.0 as *const u16);
                    if let Ok(s) = wide.to_string() {
                        if s == "ImmersiveColorSet" {
                            _ = PostMessageW(Some(h), WM_THEME_SYNC, WPARAM(0), LPARAM(0));
                        } else if s == "ShellState" {
                            _ = PostMessageW(Some(h), WM_HIDDEN_SYNC, WPARAM(0), LPARAM(0));
                        }
                    }
                }
                return DefWindowProcW(h, msg, wp, lp);
            }
            WM_THEME_SYNC => theme_sync(),
            WM_HIDDEN_SYNC => crate::pane::native::on_hidden_changed(),
            WM_ENTERMENULOOP => {
                settings::menu_enter();
                crate::pane::marks_overlay::note_menu(true);
            }
            WM_EXITMENULOOP => {
                settings::menu_exit();
                crate::pane::marks_overlay::note_menu(false);
            }
            WM_ABOUT => about(h),
            WM_WATCH => crate::watch::on_ui_event(),
            WM_SHELL_CHANGE => crate::shell::listsync::on_shell(h, wp, lp),
            WM_LIST_NOW => crate::shell::listsync::on_finished(h, wp),
            WM_WATCH_OPEN => crate::watch::open_queued(),
            WM_WATCH_TOAST => crate::watch::show_fallback(),
            WM_FAST_NOTE => apply_fast_note(),
            crate::WM_ARCHIVE => crate::archive::on_ui(),
            WM_MARKS => {
                crate::update_status();
                crate::pane::marks_overlay::on_marks_changed();
                crate::marks::refresh_list();
            }
            WM_THEME_PANE => theme_pane_step(),
            WM_THEME_RELAUNCH => theme_relaunch(),
            WM_UPDATE => on_update(h, wp.0),
            crate::remote::WM_REMOTE => remote_arrived(),
            // A chord posted before capture dropped the registration must not still run.
            WM_HOTKEY if crate::keys::capture_gate(crate::keys::capturing()).block_hotkey => {}
            WM_HOTKEY if wp.0 == HOTKEY_ID as usize => hotkey_pressed(),
            WM_HOTKEY if wp.0 == crate::dialogjump::DIALOG_HOTKEY_ID as usize => crate::dialogjump::on_hotkey(),
            WM_HOTKEY if wp.0 == crate::cliphot::CLIP_HOTKEY_ID as usize => crate::cliphot::on_hotkey(),
            WM_CLOSE => {
                // The file records the tab the strip shows, not a switch that is still waiting.
                flush_pending_tab();
                _ = KillTimer(Some(h), TIMER_SAVE);
                _ = KillTimer(Some(h), TIMER_FVIEWS);
                _ = KillTimer(Some(h), TIMER_WINS);
                _ = KillTimer(Some(h), TIMER_PARK);
                _ = KillTimer(Some(h), TIMER_SHELL);
                _ = KillTimer(Some(h), TIMER_TAB_SWITCH);
                crate::shell::warmup::disarm(h);
                crate::shell::listsync::disarm(h);
                // Uninstall sets this so exit cannot recreate the settings folder after it is deleted.
                let skip_save = crate::store::saves_suppressed();
                if !skip_save {
                    flush_folder_views();
                    if app(|a| a.s.autosave) {
                        autosave_associated_tabs();
                    }
                }
                publish_shared();
                let last = window_count() <= 1;
                if last {
                    // The last window stays in the file, so the next launch restores every window that was open.
                    let shown = app(|a| crate::archive::shown_paths(&a.s));
                    crate::archive::shutdown(&shown);
                    crate::remote::unmount_all();
                    if !skip_save {
                        save_session();
                        crate::store::flush_writes();
                    }
                    _ = DestroyWindow(h);
                } else {
                    destroy_every_pane();
                    app(|a| a.tree = None);
                    let handles = drop_current_desk();
                    if !skip_save {
                        save_session();
                        crate::store::flush_writes();
                    }
                    _ = DestroyWindow(h);
                    release_desk_handles(handles.0, handles.1, handles.2, handles.3, handles.4);
                }
            }
            WM_GETMINMAXINFO => {
                let m = &mut *(lp.0 as *mut MINMAXINFO);
                let (x, y) = min_track_size(h);
                m.ptMinTrackSize.x = x;
                m.ptMinTrackSize.y = y;
                return LRESULT(0);
            }
            WM_CLIPBOARDUPDATE => crate::toolbar::note_clipboard(),
            WM_DESTROY => {
                crate::toolbar::remove_clipboard(h);
                release_hotkey_hwnd(h);
                crate::shell::listsync::disarm(h);
                crate::cliphot::release(h);
                crate::dialogjump::release(h);
                pause_status_timer(h);
                _ = KillTimer(Some(h), TIMER_SAVE);
                _ = KillTimer(Some(h), TIMER_WINS);
                _ = KillTimer(Some(h), TIMER_PARK);
                _ = KillTimer(Some(h), TIMER_SHELL);
                _ = KillTimer(Some(h), TIMER_TAB_SWITCH);
                crate::shell::warmup::disarm(h);
                // A window that was not the last one already left the desk list in WM_CLOSE.
                if bind_hwnd(h) {
                    destroy_every_pane();
                    app(|a| a.tree = None);
                    let handles = drop_current_desk();
                    release_desk_handles(handles.0, handles.1, handles.2, handles.3, handles.4);
                }
                crate::pane::dark_sel::drop_window(h);
                if window_count() == 0 {
                    crate::pane::marks_overlay::shutdown();
                    crate::pane::dark_sel::shutdown();
                    crate::watch::shutdown();
                    crate::basket::close();
                    crate::marks::close_list();
                    crate::diskusage::close();
                    crate::tablist::close();
                    crate::dialogjump::shutdown();
                    PostQuitMessage(0);
                } else {
                    crate::watch::retarget(app(|a| a.main));
                    try_register_hotkey(app(|a| a.main));
                    crate::cliphot::install(app(|a| a.main));
                    crate::dialogjump::install(app(|a| a.main));
                }
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

// Ground, the sidebar plate, and the status line. Pane plates are child windows (`paint_pane`).
pub(crate) unsafe fn paint_main(h: HWND) {
    // Caption colours follow the theme on the same paint that fills the client.
    style_dialog_caption(h);
    let (g, status, font, dpi, hot, accent, vertical) = app(|a| {
        let g = geo(a);
        let hot = a.gap_hot.filter(|_| a.drag.is_none()).and_then(|d| gap_line(&g, d, 2 * a.dpi / 96));
        (g, a.status.clone(), a.font, a.dpi, hot.map(|r| (r, a.s.accent_now())), a.s.accent_now(), a.s.vertical_tabs)
    });
    buffered(h, |dc, rc| {
        paint_window(dc, rc);
        // The top row is the toolbar once the tabs leave it. The strip used to paint this line.
        if vertical && g.top > 0 {
            fill(dc, RECT { left: 0, top: g.top - 1, right: g.w, bottom: g.top }, pal().line);
        }
        for r in crate::toolbar::separator_rects() {
            fill(dc, r, pal().line);
        }
        if g.side > 0 {
            let side = side_rect(&g);
            fill(dc, side, side_ground());
            if let Some(gap) = side_gap_rect(&g) {
                let (gap_c, line_c) = side_divider_now(accent);
                fill(dc, gap, gap_c);
                // The tree/favourites divider always shows its accent line, not only under the pointer.
                let t = (2 * dpi / 96).max(1);
                let y = gap.top + (gap.bottom - gap.top) / 2;
                fill(dc, RECT { left: gap.left, top: y - t / 2, right: gap.right, bottom: y - t / 2 + t }, line_c);
            }
            frame(dc, side, 1, pal().line);
        }
        if let Some((r, c)) = hot {
            fill(dc, r, c);
        }
        if g.bot < g.h {
            let st = status_rect(&g);
            paint_meta(dc, RECT { left: g.pad + 4 * dpi / 96, ..st }, &status, font);
        }
    });
}

unsafe fn pointer_on_num(h: HWND, x: i32, y: i32) -> bool {
    let mut rc = RECT::default();
    _ = GetClientRect(h, &mut rc);
    let dpi = app(|a| a.dpi);
    let num = pane_geo_of(h, rc.right, rc.bottom, dpi).num;
    num.right > num.left && inside(num, x, y)
}

unsafe fn cursor_on_num(h: HWND) -> bool {
    let mut pt = POINT::default();
    if GetCursorPos(&mut pt).is_err() {
        return false;
    }
    _ = ScreenToClient(h, &mut pt);
    pointer_on_num(h, pt.x, pt.y)
}

/// Repaint only this pane's number badge.
unsafe fn invalidate_num(h: HWND) {
    if h.0.is_null() || !IsWindow(Some(h)).as_bool() {
        return;
    }
    let mut rc = RECT::default();
    _ = GetClientRect(h, &mut rc);
    let dpi = app(|a| a.dpi);
    let num = pane_geo_of(h, rc.right, rc.bottom, dpi).num;
    if num.right > num.left {
        _ = InvalidateRect(Some(h), Some(&num), false);
    }
}

unsafe fn sync_num_hot(h: HWND, on: bool) {
    let changed = app(|a| {
        let next = if on {
            Some(h)
        } else if a.num_hot == Some(h) {
            None
        } else {
            a.num_hot
        };
        if next == a.num_hot {
            return None;
        }
        let prev = a.num_hot;
        a.num_hot = next;
        Some((prev, next))
    });
    let Some((prev, next)) = changed else { return };
    if let Some(old) = prev {
        invalidate_num(old);
    }
    if let Some(now) = next.filter(|&n| Some(n) != prev) {
        invalidate_num(now);
    }
}

pub(crate) extern "system" fn pane_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    crate::crash::catch_wnd(std::panic::AssertUnwindSafe(|| pane_proc_inner(h, msg, wp, lp)))
}
fn pane_proc_inner(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        bind_hwnd(h);
        // Last desk already dropped; shell/UNC callbacks may still deliver pane messages.
        if window_count() == 0 {
            return DefWindowProcW(h, msg, wp, lp);
        }
        let nav = |flags: u32| {
            if let Some(i) = pane_of(h) {
                nav_pane(i, flags);
            }
        };
        match msg {
            WM_NCHITTEST if nchit_passes_to_splitter(h, lp) => return LRESULT(HTTRANSPARENT as isize),
            WM_TIMER if wp.0 == TIMER_SETTLE => settle_cols(h),
            WM_TIMER if wp.0 == TIMER_SPIN => spin_tick(h),
            WM_TIMER if wp.0 == TIMER_DROP => on_pane_drop_timer(h),
            WM_THEME_SCROLL => apply_theme_scroll(h),
            WM_TIMER if wp.0 == TIMER_RECENT => crate::pane::recent::on_timer(h),
            WM_TIMER if wp.0 == TIMER_NEWFILE => {
                let job = PENDING_FILE.lock().ok().and_then(|mut p| {
                    let cur = p.as_mut()?;
                    if pane_of(h) != Some(cur.pane) {
                        return None;
                    }
                    cur.left = cur.left.saturating_sub(1);
                    let (pane, name, left) = (cur.pane, cur.name.clone(), cur.left);
                    if left == 0 {
                        *p = None;
                    }
                    Some((pane, name, left))
                });
                if let Some((pane, name, left)) = job {
                    if select_new_file(pane, &name) || left == 0 {
                        if let Ok(mut p) = PENDING_FILE.lock() {
                            *p = None;
                        }
                        _ = KillTimer(Some(h), TIMER_NEWFILE);
                    }
                } else {
                    _ = KillTimer(Some(h), TIMER_NEWFILE);
                }
            }
            WM_TIMER if wp.0 == TIMER_CLIPSEL => crate::cliphot::on_select_timer(h),
            WM_TIMER if wp.0 == TIMER_ARCHSEL => on_archive_select(h),
            WM_TIMER if wp.0 == TIMER_NEWF => {
                let job = PENDING_NEW.lock().ok().and_then(|mut p| {
                    let cur = p.as_mut()?;
                    if pane_of(h) != Some(cur.pane) {
                        return None;
                    }
                    cur.left = cur.left.saturating_sub(1);
                    let (pane, name, left) = (cur.pane, cur.name.clone(), cur.left);
                    if left == 0 {
                        *p = None;
                    }
                    Some((pane, name, left))
                });
                if let Some((pane, name, left)) = job {
                    if select_new_folder(pane, &name) || left == 0 {
                        if let Ok(mut p) = PENDING_NEW.lock() {
                            *p = None;
                        }
                        _ = KillTimer(Some(h), TIMER_NEWF);
                    }
                } else {
                    _ = KillTimer(Some(h), TIMER_NEWF);
                }
            }
            WM_SIZE => layout_pane(h),
            WM_MOUSEMOVE => {
                let (x, y) = xy(lp);
                pane_drag_move(h, x, y);
                let dragging = app(|a| a.pane_drag.is_some() || a.pane_tab_drag.is_some() || a.tab_drag.is_some());
                if dragging {
                    addr_tip_at(h, false);
                    hide_pane_tab_tip(h);
                } else if pane_of(h).is_some_and(|i| pane_tab_hover(h, i, x, y)) {
                    crumb_hover(h, None);
                    addr_tip_at(h, false);
                } else if app(|a| a.pane_press.is_none() && a.pane_drag.is_none()) {
                    let at = pane_of(h).and_then(|i| crumb_at(h, i, x, y)).and_then(|hit| hit.map(|(k, ..)| k));
                    crumb_hover(h, at);
                    let dpi = app(|a| a.dpi);
                    let addr = addr_rect(h, dpi);
                    addr_tip_at(h, x >= addr.left && x < addr.right && y >= addr.top && y < addr.bottom);
                } else {
                    addr_tip_at(h, false);
                }
                let pressed = app(|a| a.pane_drag.is_some() || a.pane_press.is_some() || a.pane_tab_drag.is_some() || a.tab_drag.is_some());
                let on_num = pane_num_tip_open(pointer_on_num(h, x, y), pressed);
                num_tip_at(h, on_num);
                sync_num_hot(h, on_num);
            }
            WM_MOUSELEAVE => {
                hide_pane_tab_tip(h);
                crumb_hover(h, None);
                refresh_addr_tip(h);
                hide_num_tip();
                sync_num_hot(h, false);
            }
            WM_KIDS => kids_show(h, wp.0),
            WM_NET => net_done(h, wp.0),
            WM_NET_HOLD => net_hold(h, wp.0),
            WM_TIMER if wp.0 == TIMER_NET => net_timeout(h),
            WM_TIMER if wp.0 == TIMER_RESUME => resume_tick(h),
            WM_TIMER if wp.0 == TIMER_KIDS => kids_timeout(h),
            WM_LBUTTONDOWN => {
                hide_addr_tip();
                hide_num_tip();
                sync_num_hot(h, false);
                let (x, y) = xy(lp);
                if let Some(i) = pane_of(h) {
                    if pane_drag_down(h, i, x, y) {
                        return LRESULT(0);
                    }
                    if pane_tab_mouse(h, i, x, y, false) {
                        return LRESULT(0);
                    }
                }
                let on_kind = {
                    let dpi = app(|a| a.dpi);
                    let mut rc = RECT::default();
                    _ = GetClientRect(h, &mut rc);
                    filter_icon_rect(pane_geo_of(h, rc.right, rc.bottom, dpi).filt, 24 * dpi / 96)
                        .is_some_and(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
                };
                if let Some(i) = pane_of(h) {
                    set_active(i);
                    if on_kind {
                        kind_menu(i);
                    } else {
                        crumb_click(h, i, x, y);
                    }
                }
            }
            WM_LBUTTONUP => {
                if pane_drag_up(h) {
                    return LRESULT(0);
                }
                return DefWindowProcW(h, msg, wp, lp);
            }
            WM_RBUTTONDOWN | WM_MBUTTONDOWN if app(|a| a.pane_drag.is_some() || a.pane_press.is_some() || a.pane_tab_drag.is_some()) => {
                cancel_pane_drag();
                return LRESULT(0);
            }
            WM_MBUTTONUP => {
                let (x, y) = xy(lp);
                if let Some(i) = pane_of(h) {
                    if pane_tab_mouse(h, i, x, y, true) {
                        return LRESULT(0);
                    }
                }
                return DefWindowProcW(h, msg, wp, lp);
            }
            WM_SETCURSOR if app(|a| a.pane_drag.is_some()) => {
                if let Ok(c) = LoadCursorW(None, IDC_SIZEALL) {
                    SetCursor(Some(c));
                }
                return LRESULT(1);
            }
            // The number badge is a move handle. The rest of the header keeps the arrow.
            WM_SETCURSOR if wp.0 == h.0 as usize && (lp.0 & 0xffff) as u32 == HTCLIENT && cursor_on_num(h) => {
                if let Ok(c) = LoadCursorW(None, IDC_SIZEALL) {
                    SetCursor(Some(c));
                }
                return LRESULT(1);
            }
            WM_CANCELMODE => {
                cancel_pane_drag();
                return DefWindowProcW(h, msg, wp, lp);
            }
            WM_CAPTURECHANGED => {
                if app(|a| a.pane_drag.is_some() || a.pane_press.is_some() || a.pane_tab_drag.is_some()) {
                    cancel_pane_drag();
                }
            }
            WM_LBUTTONDBLCLK => {
                let (x, y) = xy(lp);
                if let Some(i) = pane_of(h) {
                    if on_pane_strip(h, x, y) {
                        let mut rc = RECT::default();
                        _ = GetClientRect(h, &mut rc);
                        let dpi = app(|a| a.dpi);
                        let (n, locks) = app(|a| (a.s.pane_tab_list(i).len(), a.s.pane_tab_locks(i)));
                        // Empty strip: a new pane tab. A tab body renames. Close and + keep the click.
                        match pane_tab_hit(&pane_geo_of(h, rc.right, rc.bottom, dpi), n, &locks, x, y, dpi) {
                            Some(PaneTabHit::Strip) => {
                                new_pane_tab(i);
                                focus_view(i);
                            }
                            Some(PaneTabHit::Tab(k)) => {
                                set_active(i);
                                rename_pane_tab(i, k);
                                focus_view(i);
                            }
                            _ => {
                                pane_tab_mouse(h, i, x, y, false);
                            }
                        }
                        return LRESULT(0);
                    }
                }
                let dpi = app(|a| a.dpi);
                let addr = addr_rect(h, dpi);
                let on_addr = x >= addr.left && x < addr.right && y >= addr.top && y < addr.bottom;
                let on_kind = {
                    let mut rc = RECT::default();
                    _ = GetClientRect(h, &mut rc);
                    filter_icon_rect(pane_geo_of(h, rc.right, rc.bottom, dpi).filt, 24 * dpi / 96)
                        .is_some_and(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
                };
                if !on_addr && !on_kind {
                    if let Some(i) = pane_of(h) {
                        set_active(i);
                        toggle_zoom();
                    }
                }
            }
            WM_PAINT => paint_pane(h),
            // The icon's square only. The edit and the crumbs stay where they are.
            WM_PANE_ICON => {
                let (changed, dpi) = app(|a| {
                    let p = a.panes.iter_mut().flatten().find(|p| p.hwnd == h);
                    // A share wait owns the address icon. The previous folder's lookup must not put it back.
                    let new = p.and_then(|p| {
                        if p.net.is_some() {
                            return None;
                        }
                        take_icon(p.ticket, wp.0 as u32, lp.0 as i32).filter(|&n| n != p.icon).map(|n| p.icon = n)
                    });
                    (new.is_some(), a.dpi)
                });
                if let Some(r) = addr_icon(addr_rect(h, dpi), dpi).filter(|_| changed) {
                    _ = InvalidateRect(Some(h), Some(&r), false);
                }
            }
            // folder dropped on the top bar: still this pane's? then open it here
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
            WM_ERASEBKGND => return LRESULT(1), // paint_pane covers everything
            WM_DRAWITEM => {
                draw_button(&*(lp.0 as *const DRAWITEMSTRUCT));
                return LRESULT(1);
            }
            // Address and filter edits cover the pill. That fill is pal().pill, not the shared field token.
            WM_CTLCOLOREDIT => return color_edit_on(HDC(wp.0 as _), pal().pill, pal().text),
            WM_COMMAND => match ((wp.0 & 0xffff) as i32, ((wp.0 >> 16) & 0xffff) as u32) {
                // pill gets an accent outline while its edit has focus
                (ID_EDIT, EN_SETFOCUS | EN_KILLFOCUS) => sync_addr(h),
                (ID_FILTER, EN_SETFOCUS) => {
                    _ = InvalidateRect(Some(h), None, false);
                    _ = KillTimer(Some(h), TIMER_FIND);
                    if let Some(i) = pane_of(h) {
                        find_retarget(i);
                    }
                }
                (ID_FILTER, EN_KILLFOCUS) => {
                    _ = InvalidateRect(Some(h), None, false);
                    SetTimer(Some(h), TIMER_FIND, 120, None);
                }
                (ID_BACK, _) => nav(SBSP_NAVIGATEBACK),
                (ID_FWD, _) => nav(SBSP_NAVIGATEFORWARD),
                (ID_UP, _) => nav(SBSP_PARENT),
                (ID_PANE_ADD, _) => {
                    if let Some(i) = pane_of(h) {
                        set_active(i);
                        new_pane_tab(i);
                        focus_view(i);
                    }
                }
                (ID_FAV, _) => {
                    if let Some(i) = pane_of(h) {
                        toggle_fav(i);
                    }
                }
                // typing in the filter box applies after a short pause
                (ID_FILTER, EN_CHANGE) => {
                    if let Some(i) = pane_of(h) {
                        find_cancel(i);
                    }
                    _ = SetTimer(Some(h), TIMER_FILTER, 250, None);
                }
                _ => {}
            },
            WM_TIMER if wp.0 == TIMER_FILTER => {
                _ = KillTimer(Some(h), TIMER_FILTER);
                if let Some(i) = pane_of(h) {
                    apply_filter(i);
                    refresh_find(i);
                }
            }
            WM_TIMER if wp.0 == TIMER_FIND => {
                _ = KillTimer(Some(h), TIMER_FIND);
                let focus = GetFocus();
                let list = GetDlgItem(Some(h), ID_FILTER).ok();
                let on_filter = list.is_some_and(|e| e == focus);
                let on_list = focus_is_find(h, focus);
                // Quick look opened from a result takes focus off this list. Keep the rows up
                // until that preview closes, or Space just after a click would hide them.
                let peeking = pane_of(h).is_some_and(peek_shows_find);
                // The shell menu takes focus. Hiding now would drop the list before Rename can edit a hit.
                let menu = CTX_OPEN.load(Ordering::Acquire);
                if !on_filter && !on_list && !peeking && !menu {
                    if let Some(i) = pane_of(h) {
                        hide_find(i);
                    }
                }
            }
            WM_FIND => on_find_msg(h),
            // right-click on ← / →: recent folders; anywhere else as before
            WM_CONTEXTMENU if [ID_BACK, ID_FWD].iter().any(|&id| GetDlgItem(Some(h), id).is_ok_and(|b| b.0 as usize == wp.0)) => {
                if let Some(i) = pane_of(h) {
                    set_active(i);
                    recent_menu(i);
                }
            }
            // Right-click on the header itself (not its buttons or fields): view, colour, split, close.
            WM_CONTEXTMENU if wp.0 == h.0 as usize => {
                hide_num_tip();
                let mut p = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: (lp.0 >> 16 & 0xffff) as i16 as i32 };
                let screen = p;
                _ = ScreenToClient(h, &mut p);
                let mut rc = RECT::default();
                _ = GetClientRect(h, &mut rc);
                let pg = pane_geo_of(h, rc.right, rc.bottom, app(|a| a.dpi));
                // The pane-tab strip is not the header: a right-click there opens the pane-tab menu.
                if lp.0 != -1 && pg.tabs.bottom > pg.tabs.top && p.y >= pg.tabs.top && p.y < pg.tabs.bottom {
                    if let Some(i) = pane_of(h) {
                        pane_tab_menu(h, i, p.x, p.y);
                        return LRESULT(0);
                    }
                }
                let header_bottom = if pg.tabs.bottom > pg.tabs.top { pg.tabs.top } else { pg.view.top };
                match pane_of(h) {
                    Some(i) if lp.0 != -1 && p.y < header_bottom => tint_menu(h, i, screen),
                    _ => return DefWindowProcW(h, msg, wp, lp),
                }
            }
            // Back / forward from a mouse driver or a browser key. Over Remote Desktop the
            // loop handles WM_XBUTTONUP first; a mouse-sourced command for that same click
            // is claimed there and must not step history again.
            WM_APPCOMMAND => {
                if crate::keys::capture_gate(crate::keys::capturing()).block_app {
                    return LRESULT(0);
                }
                let Some((dir, path)) = appcommand_event(lp.0) else {
                    return DefWindowProcW(h, msg, wp, lp);
                };
                if side_claim(dir, path) {
                    nav(side_flags(dir));
                }
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

// ---------- Win+Shift+E, or whatever chord the keymap now has ----------
// Maguro's hotkey registration. The chord stays Win+Shift+E (`app.front`).

pub(crate) const HOTKEY_ID: i32 = 1;

fn hotkey_busy(chord: &str) -> String {
    tf(Key::HotkeyBusy, &[("chord", chord)])
}

/// Registers or drops the global hotkey. A bare key is refused: it would steal typing in every app.
pub(crate) unsafe fn set_hotkey(main: HWND, on: bool) -> bool {
    if main.0.is_null() {
        return false;
    }
    if !on {
        _ = UnregisterHotKey(Some(main), HOTKEY_ID);
        return false;
    }
    // Capture needs the chord as a normal key. Report success so the wish stays on and no toast appears.
    if !crate::keys::register_hotkey_now(crate::keys::capturing(), true) {
        _ = UnregisterHotKey(Some(main), HOTKEY_ID);
        crate::keys::set_hot_hold(true);
        return true;
    }
    let Some(chord) = crate::keys::hot_chord() else { return false };
    if chord.digits || (!chord.ctrl && !chord.alt && !chord.shift && !chord.win) {
        return false;
    }
    let mut mods = MOD_NOREPEAT;
    if chord.ctrl {
        mods |= MOD_CONTROL;
    }
    if chord.alt {
        mods |= MOD_ALT;
    }
    if chord.shift {
        mods |= MOD_SHIFT;
    }
    if chord.win {
        mods |= MOD_WIN;
    }
    RegisterHotKey(Some(main), HOTKEY_ID, mods, chord.vk as u32).is_ok()
}

/// Startup and a window taking over after the owner closes. A failure leaves the wish on.
pub(crate) unsafe fn try_register_hotkey(main: HWND) {
    if main.0.is_null() || app(|a| !a.s.hotkey || a.hot_on) {
        return;
    }
    let on = set_hotkey(main, true);
    app(|a| {
        a.hot_on = on;
        a.hot_hwnd = if on { main } else { HWND::default() };
    });
}

/// Drop Win+Shift+E, the clipboard chord, and the file-dialog chord while a shortcut is captured.
/// The on/off wishes stay. [`resume_global_hotkeys`] puts the registrations back.
pub(crate) unsafe fn suspend_global_hotkeys() {
    crate::keys::set_hot_hold(true);
    let (front, clip) = app(|a| (a.hot_hwnd, a.clip_hwnd));
    if !front.0.is_null() {
        _ = UnregisterHotKey(Some(front), HOTKEY_ID);
    }
    if !clip.0.is_null() {
        _ = UnregisterHotKey(Some(clip), crate::cliphot::CLIP_HOTKEY_ID);
    }
    crate::dialogjump::suspend_for_capture();
}

/// Register the global chords again after capture. A no-op when they were not dropped.
pub(crate) unsafe fn resume_global_hotkeys() {
    if !crate::keys::take_hot_hold() {
        return;
    }
    apply_hotkey(false);
}

/// After a rebind or a reset. The wish stays on when the new chord cannot be registered.
/// While a shortcut row is capturing, registration waits until capture ends.
pub(crate) unsafe fn apply_hotkey(notify: bool) {
    if crate::keys::capturing() {
        suspend_global_hotkeys();
        return;
    }
    crate::keys::set_hot_hold(false);
    let (want, old, main) = app(|a| (a.s.hotkey, a.hot_hwnd, a.main));
    if !old.0.is_null() {
        _ = UnregisterHotKey(Some(old), HOTKEY_ID);
    }
    let target = if old.0.is_null() { main } else { old };
    let on = want && set_hotkey(target, true);
    app(|a| {
        a.hot_on = on;
        a.hot_hwnd = if on { target } else { HWND::default() };
    });
    if notify && want && !on {
        let chord = crate::keys::index("app.front").map(crate::keys::chord_text).unwrap_or_default();
        app(|a| {
            a.note = Some((hotkey_busy(&chord), Instant::now() + std::time::Duration::from_secs(3)));
            a.status_key.clear();
        });
    }
    // A rebind can change the dialog chord and the clipboard chord too. ID 1 is left as it is.
    crate::dialogjump::sync();
    crate::cliphot::apply(notify);
}

pub(crate) unsafe fn release_hotkey_hwnd(h: HWND) {
    if app(|a| a.hot_hwnd == h) {
        _ = UnregisterHotKey(Some(h), HOTKEY_ID);
        app(|a| {
            a.hot_on = false;
            a.hot_hwnd = HWND::default();
        });
    }
}

/// The check shows what is really registered, so a failed start is unchecked and one click retries.
pub(crate) unsafe fn toggle_hotkey() {
    let (was, target) = app(|a| (a.hot_on, if a.hot_hwnd.0.is_null() { a.main } else { a.hot_hwnd }));
    let now = crate::keys::hotkey_flip(was, |on| set_hotkey(target, on));
    app(|a| {
        a.hot_on = now;
        a.hot_hwnd = if now { target } else { HWND::default() };
        a.s.hotkey = now;
        if !was && !now {
            let chord = crate::keys::index("app.front").map(crate::keys::chord_text).unwrap_or_default();
            a.note = Some((hotkey_busy(&chord), Instant::now() + std::time::Duration::from_secs(3)));
            a.status_key.clear();
        }
    });
    publish_shared();
    save_session();
}

/// Front, with the file list ready. Pressed again while Maguro is in front: minimize.
/// A dialog that has disabled its owner comes forward instead.
/// One physical press runs this once. A nested call while it is still inside a pump returns.
pub(crate) unsafe fn hotkey_pressed() {
    let vk = crate::keys::hot_chord().map(|c| c.vk).unwrap_or(0);
    let Some(_arm) = crate::keys::arm_global(vk) else { return };
    let mains = app(|a| a.desks.iter().map(|d| d.main).filter(|h| !h.0.is_null()).collect::<Vec<_>>());
    let disabled = mains.into_iter().find(|h| !IsWindowEnabled(*h).as_bool());
    if let Some(main) = disabled {
        if IsIconic(main).as_bool() {
            _ = ShowWindow(main, SW_RESTORE);
        }
        let p = GetLastActivePopup(main);
        if !p.0.is_null() && p != main {
            _ = SetForegroundWindow(p);
        }
        return;
    }
    let fg = GetForegroundWindow();
    let root = GetAncestor(fg, GA_ROOTOWNER);
    let ours = app(|a| a.desks.iter().find(|d| d.main == root || d.main == fg).map(|d| d.main));
    if let Some(main) = ours {
        if !IsIconic(main).as_bool() {
            if hotkey_when_front(app(|a| a.s.one_window)) == HotkeyWhenFront::NewTab {
                bind_hwnd(main);
                new_tab();
            } else {
                _ = ShowWindow(main, SW_MINIMIZE);
            }
            return;
        }
    }
    let main = app(|a| a.desks.get(a.last_front).map(|d| d.main).filter(|h| !h.0.is_null()).unwrap_or(a.hot_hwnd));
    activate_main(main);
}

/// Restore `main` if it is minimized and make it the foreground window.
/// Win+Shift+E ends here. A clipboard folder calls it again after the tab exists,
/// because creating the shell view can hand the foreground back.
/// `SetForegroundWindow` is tried first. If that misses, attach the foreground
/// thread, allow this process, and toggle topmost once. The topmost bit is cleared
/// before return, so the window does not stay above other apps.
pub(crate) unsafe fn activate_main(main: HWND) {
    if main.0.is_null() || !IsWindow(Some(main)).as_bool() {
        return;
    }
    if IsIconic(main).as_bool() {
        let _ = ShowWindow(main, SW_RESTORE);
    }
    let _ = AllowSetForegroundWindow(GetCurrentProcessId());
    if !foreground_now(main) {
        let fg = GetForegroundWindow();
        let fg_thread = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let mine = GetCurrentThreadId();
        let attached = fg_thread != 0 && fg_thread != mine && AttachThreadInput(fg_thread, mine, true).as_bool();
        let _ = BringWindowToTop(main);
        let _ = SetForegroundWindow(main);
        if GetForegroundWindow() != main {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
            let _ = SetWindowPos(main, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
            let _ = SetWindowPos(main, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
            let _ = SetForegroundWindow(main);
        }
        if attached {
            let _ = AttachThreadInput(fg_thread, mine, false);
        }
    }
    bind_hwnd(main);
    app(|a| a.last_front = a.cur);
    focus_view(app(|a| a.s.active));
}

unsafe fn foreground_now(main: HWND) -> bool {
    SetForegroundWindow(main).as_bool() && GetForegroundWindow() == main
}

/// F1 / Help. Opens the GitHub Pages Help in the browser. Ctrl+/ still opens the compact shortcut list.
pub(crate) unsafe fn open_help() {
    let code = app(|a| a.s.lang.resolved_code());
    let url = match code.as_str() {
        "ko" => "https://samek86.github.io/maguro/help/",
        "ja" => "https://samek86.github.io/maguro/help/ja/",
        _ => "https://samek86.github.io/maguro/help/en/",
    };
    let url = HSTRING::from(url);
    let _ = ShellExecuteW(None, w!("open"), &url, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
}

pub(crate) unsafe fn about(owner: HWND) {
    crate::settings::show_about(owner);
}

// Tab-row buttons: id, accessible name, tooltip.
pub(crate) fn toolbar_tips() -> [(i32, &'static str, String); 7] {
    [
        (ID_TB_LAYOUT, "", tr(crate::Key::LayoutClickEvenGridDragRowsPer).into()),
        (ID_TB_SAVE, tr(crate::Key::SaveThisTab), String::new()), // tooltip set by refresh_save_button
        (ID_TB_LOAD, tr(crate::Key::OpenSession), tr(crate::Key::OpenSessionAsNewTab).into()),
        (
            ID_TB_FAV,
            tr(crate::Key::Favourites),
            tr(crate::Key::FavouritesSearchEditAndOpenInActive).into(),
        ),
        (ID_TB_BASKET, tr(crate::Key::FileBasket), tip_with_chord(tr(crate::Key::FileBasket), "file.basket")),
        (ID_TB_WATCH, tr(crate::Key::FolderWatch), tip_with_chord(tr(crate::Key::FolderWatch), "watch.open")),
        (ID_TB_SET, tr(crate::Key::SettingsAndView), tr(crate::Key::SettingsAndView).into()),
    ]
}

/// "Name (Ctrl+Shift+B)" from the live key table, or the name alone when the chord is cleared.
pub(crate) fn tip_with_chord(name: &str, id: &str) -> String {
    let chord = crate::keys::index(id).map(crate::keys::chord_text).unwrap_or_default();
    if chord.is_empty() { name.to_string() } else { format!("{name} ({chord})") }
}

/// View-menu label for the hand-picked theme. It names the theme a click will turn on.
pub(crate) fn theme_action_label() -> &'static str {
    if app(|a| a.s.dark) {
        tr(crate::Key::LightTheme)
    } else {
        tr(crate::Key::DarkTheme)
    }
}

// Switches the UI language now: menus, fonts, toolbar tooltips, panes, and an open settings window.
pub(crate) unsafe fn set_language(lang: Lang) {
    app(|a| a.s.choose_lang(lang));
    apply(lang);
    // The verb's display name follows the UI language. Off does not create the verb.
    crate::folderapp::refresh_verb_label();
    // Vendor titles are chosen in the UI language. The next settings paint reads them again.
    crate::shell::ctxmenu::invalidate();
    publish_shared();
    across_windows(|| {
        let (main, old) = app(|a| (a.main, a.view_menu));
        if main.0.is_null() {
            return;
        }
        if let Ok(m) = make_menus() {
            app(|a| a.view_menu = m);
            if !old.0.is_null() {
                _ = DestroyMenu(old);
            }
        }
        for (id, _, hint) in toolbar_tips() {
            if let Ok(b) = GetDlgItem(Some(main), id) {
                tip_text(b, &hint, TTM_UPDATETIPTEXTW);
            }
        }
        refresh_tab_list_tip();
        refresh_drive_tips();
        refresh_save_button();
        rename_fields();
        app(|a| a.status_key.clear());
    });
    apply_font_all();
    apply_theme();
    crate::basket::refresh();
    save_session();
}

/// Check mark for gear → View → Vertical tabs. Reads `Session.vertical_tabs` only.
pub(crate) unsafe fn sync_vertical_tabs_menu(menu: HMENU) {
    let on = app(|a| a.s.vertical_tabs);
    let _ = CheckMenuItem(menu, ID_VTABS as u32, (MF_BYCOMMAND | if on { MF_CHECKED } else { MF_UNCHECKED }).0);
}

/// Check mark for gear → Behavior. Reads `shown_on` only, so a test can set the cache
/// without touching the registry. The menu handler reloads that cache first.
pub(crate) unsafe fn sync_default_folder_menu(menu: HMENU) {
    let on = crate::folderapp::shown_on();
    let _ = CheckMenuItem(menu, ID_FOLDER_APP as u32, (MF_BYCOMMAND | if on { MF_CHECKED } else { MF_UNCHECKED }).0);
}

// The popup opened from the gear on the tab row (no classic menu bar).
// Show in folder is not here. It stays on the recent-files menu and on Ctrl+Enter.
pub(crate) unsafe fn make_menus() -> Result<HMENU> {
    let view = CreatePopupMenu()?;
    let item = |menu: HMENU, flags: MENU_ITEM_FLAGS, id: usize, text: &str| AppendMenuW(menu, flags, id, &HSTRING::from(text));
    let sep = |menu: HMENU| AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let chord = |id: &str| crate::keys::index(id).map(crate::keys::chord_text).unwrap_or_default();
    let with_chord = |name: &str, id: &str| format!("{name}\t{}", chord(id));

    // Session.
    item(view, MF_STRING, ID_SESS_SAVE, &with_chord(tr(crate::Key::SaveThisTab), "sess.save"))?;
    item(view, MF_STRING, ID_SESS_OPEN, tr(crate::Key::OpenSession2))?;
    let workspaces = workspace_menu()?;
    item(view, MF_POPUP, workspaces.0 as usize, tr(crate::Key::Workspaces))?;
    sep(view)?;

    // Tools. WinMerge inserts after Folder watch, before the next separator.
    item(view, MF_STRING, ID_BASKET, &with_chord(tr(crate::Key::FileBasket), "file.basket"))?;
    item(view, MF_STRING, ID_RECENT, &crate::pane::recent::open_label())?;
    item(view, MF_STRING, ID_GATHER, tr(crate::Key::OpenFoldersFromExplorerWindowsCtrlShift))?;
    item(view, MF_STRING, ID_MARKS_LIST, &with_chord(tr(crate::Key::ImportantList), "marks.list"))?;
    item(view, MF_STRING, ID_WATCH, &with_chord(tr(crate::Key::FolderWatch), "watch.open"))?;
    item(view, MF_STRING, ID_DISK_USAGE, tr(crate::Key::DiskUsage))?;
    sep(view)?;

    // View.
    let sub = CreatePopupMenu()?;
    item(sub, MF_STRING, ID_HIDDEN, tr(crate::Key::ShowHiddenFilesCtrlH))?;
    item(sub, MF_STRING, ID_EXT, tr(crate::Key::ShowFileExtensions))?;
    item(sub, MF_STRING, ID_PANEL, tr(crate::Key::LeftPanelCtrlShiftE))?;
    item(sub, MF_STRING, ID_SIDE_FAV, tr(crate::Key::ShowFavouritesPanel))?;
    item(sub, MF_STRING, ID_SIDE_TREE, tr(crate::Key::ShowFolderTreePanel))?;
    item(sub, MF_STRING, ID_PREVIEW, &with_chord(tr(crate::Key::PreviewPane), "view.preview"))?;
    item(sub, MF_STRING, ID_VTABS, tr(crate::Key::VerticalTabs))?;
    item(view, MF_POPUP, sub.0 as usize, tr(crate::Key::View))?;
    sep(view)?;

    // Appearance. Theme names the theme a click will turn on.
    let sub = CreatePopupMenu()?;
    item(sub, MF_STRING, ID_THEME, theme_action_label())?;
    item(sub, MF_STRING, ID_FOLLOW, tr(crate::Key::FollowWindowsLightDark))?;
    let colors = CreatePopupMenu()?;
    for k in 0..LIGHT.accents.len() {
        item(colors, MF_STRING, ID_ACCENT + k, accent_name(k))?;
    }
    sep(colors)?;
    item(colors, MF_STRING, ID_ACCENT_PICK, tr(crate::Key::Custom))?;
    item(sub, MF_POPUP, colors.0 as usize, tr(crate::Key::SelectionColour))?;
    let langs = CreatePopupMenu()?;
    item(langs, MF_STRING, ID_LANG_AUTO, tr(crate::Key::FollowWindows))?;
    for (i, (_, name)) in language_choices().iter().enumerate() {
        item(langs, MF_STRING, ID_LANG_FIRST + i, name)?;
    }
    item(sub, MF_POPUP, langs.0 as usize, tr(crate::Key::Language))?;
    item(view, MF_POPUP, sub.0 as usize, tr(crate::Key::Appearance))?;
    sep(view)?;

    // Behavior.
    let sub = CreatePopupMenu()?;
    item(sub, MF_STRING, ID_DBLUP, tr(crate::Key::DoubleClickEmptySpaceParentFolder))?;
    item(
        sub,
        MF_STRING,
        ID_HOTKEY,
        &format!(
            "{}\t{}",
            tr(crate::Key::BringMaguroFrontFromAnywhere),
            crate::keys::chord_text(crate::keys::index("app.front").unwrap_or(0))
        ),
    )?;
    item(sub, MF_STRING, ID_FOLDER_APP, tr(crate::Key::UseAsDefaultFolderApp))?;
    item(view, MF_POPUP, sub.0 as usize, tr(crate::Key::Behavior))?;
    sep(view)?;

    item(view, MF_STRING, ID_SETTINGS, tr(crate::Key::Settings))?;
    item(view, MF_STRING, ID_KEYS, tr(crate::Key::KeyboardShortcuts))?;
    item(view, MF_STRING, ID_HELP, tr(crate::Key::HelpOnlineF1))?;
    item(view, MF_STRING, ID_ABOUT, tr(crate::Key::AboutMaguro))?;
    crate::winmerge::sync_gear(view);
    Ok(view)
}

#[cfg(test)]
mod gear_menu_tests {
    use super::*;

    struct Ui(u8);
    impl Drop for Ui {
        fn drop(&mut self) {
            crate::UI.store(self.0, Ordering::Relaxed);
        }
    }

    fn ui(v: u8) -> Ui {
        let prev = crate::UI.load(Ordering::Relaxed);
        crate::UI.store(v, Ordering::Relaxed);
        Ui(prev)
    }

    struct Shown(bool);
    impl Drop for Shown {
        fn drop(&mut self) {
            crate::folderapp::set_shown_for_test(self.0);
        }
    }

    struct Menu(HMENU);
    impl Drop for Menu {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = DestroyMenu(self.0);
                }
            }
        }
    }

    unsafe fn submenu_by_label(menu: HMENU, label: &str) -> HMENU {
        let n = GetMenuItemCount(Some(menu)).max(0) as u32;
        for i in 0..n {
            if crate::shell::ctxmenu::item_text(menu, i) == label {
                let mut info = MENUITEMINFOW {
                    cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                    fMask: MIIM_SUBMENU,
                    ..Default::default()
                };
                assert!(GetMenuItemInfoW(menu, i, true, &mut info).is_ok(), "submenu info {label}");
                assert!(!info.hSubMenu.0.is_null(), "missing submenu {label}");
                return info.hSubMenu;
            }
        }
        panic!("missing submenu {label}");
    }

    unsafe fn row_text(menu: HMENU, pos: u32) -> String {
        crate::shell::ctxmenu::item_text(menu, pos)
    }

    unsafe fn checked_at(menu: HMENU, pos: u32) -> bool {
        let mut info = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_STATE | MIIM_ID,
            ..Default::default()
        };
        assert!(GetMenuItemInfoW(menu, pos, true, &mut info).is_ok());
        assert_eq!(info.wID as usize, ID_FOLDER_APP);
        info.fState.0 & MFS_CHECKED.0 != 0
    }

    #[test]
    fn behavior_menu_ends_with_default_folder_app_in_each_language() {
        let _ui = ui(0);
        let cases = [
            (0u8, "Behavior", "Double-click empty space: parent folder", "Bring Maguro to front from anywhere", "Use as default folder app"),
            (1, "동작", "빈 곳 더블클릭: 위 폴더로", "어디서나 Maguro 불러오기", "기본 폴더 앱으로 사용"),
            (2, "動作", "空白をダブルクリック: 上のフォルダー", "どこからでも Maguro を前面に", "既定のフォルダーアプリとして使用"),
        ];
        for (slot, behavior, dbl, hot, folder) in cases {
            crate::UI.store(slot, Ordering::Relaxed);
            assert_eq!(tr(crate::Key::Behavior), behavior);
            assert_eq!(tr(crate::Key::DoubleClickEmptySpaceParentFolder), dbl);
            assert_eq!(tr(crate::Key::BringMaguroFrontFromAnywhere), hot);
            assert_eq!(tr(crate::Key::UseAsDefaultFolderApp), folder);
            unsafe {
                let menu = Menu(make_menus().expect("gear menu"));
                let sub = submenu_by_label(menu.0, behavior);
                let n = GetMenuItemCount(Some(sub)).max(0);
                assert_eq!(n, 3, "Behavior has the two existing rows, then the folder app");
                assert_eq!(GetMenuItemID(sub, 0) as usize, ID_DBLUP);
                assert_eq!(GetMenuItemID(sub, 1) as usize, ID_HOTKEY);
                assert_eq!(GetMenuItemID(sub, 2) as usize, ID_FOLDER_APP);
                assert_eq!(row_text(sub, 0), dbl);
                let hot_row = row_text(sub, 1);
                assert!(hot_row.starts_with(hot), "{hot_row}");
                assert!(hot_row.contains('\t'), "{hot_row}");
                assert_eq!(row_text(sub, 2), folder);
            }
        }
    }

    #[test]
    fn behavior_default_folder_check_follows_shown_on() {
        let _shown = Shown(crate::folderapp::shown_on());
        let _ui = ui(0);
        unsafe {
            let menu = Menu(make_menus().expect("gear menu"));
            let sub = submenu_by_label(menu.0, tr(crate::Key::Behavior));
            crate::folderapp::set_shown_for_test(false);
            sync_default_folder_menu(menu.0);
            assert!(!checked_at(sub, 2));
            crate::folderapp::set_shown_for_test(true);
            sync_default_folder_menu(menu.0);
            assert!(checked_at(sub, 2));
            crate::folderapp::set_shown_for_test(false);
            sync_default_folder_menu(menu.0);
            assert!(!checked_at(sub, 2));
        }
    }

    fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for ent in std::fs::read_dir(dir).unwrap().flatten() {
            let path = ent.path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }

    fn call_lines(name: &str) -> Vec<String> {
        let needle = [name, "("].concat();
        let mut files = Vec::new();
        rust_files(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").as_path(), &mut files);
        let mut hits = Vec::new();
        for path in files {
            let text = std::fs::read_to_string(&path).unwrap();
            for (n, line) in text.lines().enumerate() {
                let t = line.trim();
                if t.starts_with("//") || t.contains("fn ") || !t.contains(&needle) {
                    continue;
                }
                let file = path.file_name().unwrap().to_string_lossy();
                hits.push(format!("{file}:{}: {t}", n + 1));
            }
        }
        hits
    }

    #[test]
    fn default_folder_app_turns_on_only_from_the_two_user_switches() {
        let src = include_str!("wnd.rs");
        let prod = src.split("mod gear_menu_tests").next().unwrap();
        let popup = prod.find("WM_INITMENUPOPUP =>").expect("popup");
        let popup_tail = &prod[popup..];
        let popup_end = popup_tail.find("WM_COPYDATA =>").expect("copydata");
        let popup_body = &popup_tail[..popup_end];
        let reload = popup_body.find("reload_shown()").expect("reload before the check");
        let sync_at = popup_body.find("sync_default_folder_menu(").expect("check");
        assert!(reload < sync_at);

        let fn_at = prod.find("fn sync_default_folder_menu").expect("sync fn");
        let fn_tail = &prod[fn_at..];
        let fn_end = fn_tail.find("\n}").expect("end of sync");
        let sync_fn = &fn_tail[..fn_end];
        assert!(sync_fn.contains("shown_on()"));
        assert!(!sync_fn.contains("reload_shown"));
        assert!(!sync_fn.contains(&["set_registered", "("].concat()));

        let click = ["ID_FOLDER_APP => settings::toggle_default_folder_app", "(h)"].concat();
        assert!(prod.contains(&click));
        let settings = include_str!("../settings/win.rs");
        let flip = ["toggle_default_folder_app", "(hwnd())"].concat();
        assert!(settings.contains("fn toggle_default_folder_app"));
        assert!(settings.contains(&flip));

        let regs = call_lines("set_registered");
        let want = ["set_registered", "(want)"].concat();
        let off = ["set_registered", "(false)"].concat();
        let on = ["set_registered", "(true)"].concat();
        // The two user switches, plus Uninstall which only turns the registration off.
        assert_eq!(regs.len(), 3, "{regs:?}");
        assert!(regs.iter().any(|l| l.contains("win.rs") && l.contains(&want)));
        assert!(regs.iter().any(|l| l.contains("fileop.rs") && l.contains(&off)));
        assert!(regs.iter().any(|l| l.contains("uninstall.rs") && l.contains(&off)));
        assert!(regs.iter().all(|l| !l.contains(&on)));
        let lang_fn_at = prod.find("fn set_language").expect("set_language");
        let lang_tail = &prod[lang_fn_at..];
        let lang_end = lang_tail.find("\n}").expect("end of set_language");
        let lang_fn = &lang_tail[..lang_end];
        assert!(lang_fn.contains("refresh_verb_label"));
        assert!(!lang_fn.contains(&["set_registered", "("].concat()));
        let main_src = include_str!("../main.rs");
        assert!(main_src.contains("reload_shown()"));
        assert!(!main_src.contains(&["set_registered", "("].concat()));
        let toggles = call_lines("toggle_default_folder_app");
        assert_eq!(toggles.len(), 2, "{toggles:?}");
        assert!(toggles.iter().any(|l| l.contains("win.rs") && l.contains("hwnd()")));
        assert!(toggles.iter().any(|l| l.contains("wnd.rs") && l.contains("ID_FOLDER_APP")));
    }

    struct Tabs(bool);
    impl Drop for Tabs {
        fn drop(&mut self) {
            let prev = self.0;
            crate::app(|a| a.s.vertical_tabs = prev);
        }
    }

    unsafe fn command_checked(menu: HMENU, id: usize) -> bool {
        let mut info = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_STATE,
            ..Default::default()
        };
        assert!(GetMenuItemInfoW(menu, id as u32, false, &mut info).is_ok(), "item {id}");
        info.fState.0 & MFS_CHECKED.0 != 0
    }

    #[test]
    fn view_menu_ends_with_vertical_tabs_in_each_language() {
        let _ui = ui(0);
        assert_eq!(ID_VTABS, 1138);
        let cases = [
            (0u8, "View", "Vertical tabs"),
            (1, "보기", "탭을 세로로 표시"),
            (2, "表示", "タブを縦に並べる"),
        ];
        for (slot, view, tabs) in cases {
            crate::UI.store(slot, Ordering::Relaxed);
            assert_eq!(tr(crate::Key::View), view);
            assert_eq!(tr(crate::Key::VerticalTabs), tabs);
            unsafe {
                let menu = Menu(make_menus().expect("gear menu"));
                let sub = submenu_by_label(menu.0, view);
                let n = GetMenuItemCount(Some(sub)).max(0);
                assert_eq!(n, 7, "View keeps the six rows, then vertical tabs");
                let ids = [ID_HIDDEN, ID_EXT, ID_PANEL, ID_SIDE_FAV, ID_SIDE_TREE, ID_PREVIEW, ID_VTABS];
                for (i, id) in ids.iter().enumerate() {
                    assert_eq!(GetMenuItemID(sub, i as i32) as usize, *id);
                }
                let row = row_text(sub, 6);
                assert_eq!(row, tabs);
                assert!(!row.contains('\t'), "{row}");
            }
        }
        let de = include_str!("../../lang/lang.de.ini");
        let fr = include_str!("../../lang/lang.fr.ini");
        assert!(de.lines().any(|l| l == "vertical_tabs = Registerkarten vertikal"));
        assert!(fr.lines().any(|l| l == "vertical_tabs = Onglets verticaux"));
    }

    #[test]
    fn view_menu_vertical_tabs_check_follows_the_session() {
        let _ui = ui(0);
        let prev = crate::app(|a| a.s.vertical_tabs);
        let _tabs = Tabs(prev);
        unsafe {
            let menu = Menu(make_menus().expect("gear menu"));
            let sub = submenu_by_label(menu.0, tr(crate::Key::View));
            crate::app(|a| a.s.vertical_tabs = false);
            sync_vertical_tabs_menu(menu.0);
            assert!(!command_checked(sub, ID_VTABS));
            crate::app(|a| a.s.vertical_tabs = true);
            sync_vertical_tabs_menu(menu.0);
            assert!(command_checked(sub, ID_VTABS));
            crate::app(|a| a.s.vertical_tabs = false);
            sync_vertical_tabs_menu(menu.0);
            assert!(!command_checked(sub, ID_VTABS));
        }
    }

    #[test]
    fn view_menu_vertical_tabs_shares_the_settings_switch() {
        let prod = include_str!("wnd.rs").split("mod gear_menu_tests").next().unwrap();
        let click = ["ID_VTABS => settings::toggle_vertical_tabs", "()"].concat();
        assert!(prod.contains(&click));
        assert!(prod.contains("sync_vertical_tabs_menu(menu)"));
        let settings = include_str!("../settings/win.rs");
        assert!(settings.contains("fn toggle_vertical_tabs"));
        let flip = settings.find("fn flip").expect("flip");
        let arm = settings[flip..].find("TG_VTABS =>").expect("arm");
        let body = &settings[flip + arm..];
        let end = body.find("TG_DRIVES").expect("next arm");
        let arm_body = &body[..end];
        let call = ["toggle_vertical_tabs", "()"].concat();
        assert!(arm_body.contains(&call));
        assert!(!arm_body.contains("vertical_tabs ^="));
        let fn_at = settings.find("fn toggle_vertical_tabs").expect("fn");
        let fn_tail = &settings[fn_at..];
        let fn_end = fn_tail.find("\n}").expect("end of toggle");
        let fn_body = &fn_tail[..fn_end];
        assert!(fn_body.contains("vertical_tabs ^="));
        assert!(fn_body.contains("save_session()"));
        assert!(fn_body.contains("show_active_tab()"));
        assert!(fn_body.contains("relayout()"));
        assert!(fn_body.contains("redraw_all()"));
        assert!(fn_body.contains("redraw()"));
    }
}

