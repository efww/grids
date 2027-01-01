// Grids: multi-pane file manager. Shell tree on the left, up to 4 columns of up to 4 Explorer views on the right.
// Each pane hosts the real Explorer control (IExplorerBrowser), so context menus, drag & drop, rename,
// thumbnails, columns etc. come from Windows itself.
#![cfg_attr(not(test), windows_subsystem = "windows")]

use std::cell::{Cell, RefCell};
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUNDSMALL, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, MoveFileExW, FILE_FLAGS_AND_ATTRIBUTES, MOVE_FILE_FLAGS};
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
use windows::Win32::System::Diagnostics::Debug::{GetErrorMode, MessageBeep, SetErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_SHIFT, MODIFIERKEYS_FLAGS, SFGAO_FLAGS, SFGAO_FOLDER, SFGAO_STREAM};
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, GetCurrentThreadId, ReleaseMutex, WaitForSingleObject, SetEvent, OpenProcess, INFINITE,QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::{
    AccessibleObjectFromPoint, LiveSetting_Property_GUID, NotifyWinEvent, Polite, CLSID_AccPropServices, IAccPropServices, IAccessible, PROPID_ACC_DESCRIPTION, PROPID_ACC_NAME, PROPID_ACC_ROLE,
    ROLE_SYSTEM_DIALOG, ROLE_SYSTEM_LIST, ROLE_SYSTEM_STATUSBAR,
};
use windows::Win32::UI::Controls::Dialogs::{ChooseColorW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW};
use windows::Win32::UI::Controls::{
    SetWindowTheme, BeginBufferedPaint, BufferedPaintInit, EndBufferedPaint, BPBF_TOPDOWNDIB, DRAWITEMSTRUCT, ODS_SELECTED, TOOLTIPS_CLASSW,
    CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDDS_SUBITEM, CDIS_FOCUS, CDIS_HOT, CDIS_SELECTED, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYSUBITEMDRAW, CDRF_SKIPDEFAULT,
    LVCDI_GROUP, LVGA_HEADER_CENTER, LVGA_HEADER_RIGHT, LVGF_ALIGN, LVGF_EXTENDEDIMAGE, LVGF_HEADER, LVGF_STATE, LVGF_TITLEIMAGE, LVGGR_HEADER,
    LVGROUP, LVGROUP_MASK, LVGS_COLLAPSED, LVGS_COLLAPSIBLE,
    LVGS_FOCUSED, LVGS_SELECTED, LVGS_SUBSETED, LIST_VIEW_GROUP_STATE_FLAGS, LVM_GETGROUPINFO, LVM_GETGROUPRECT, LVM_GETIMAGELIST, LVSIL_GROUPHEADER,
    HDF_CENTER, HDF_RIGHT, HDF_SORTDOWN, HDF_SORTUP, HDITEMW, HDI_FORMAT, HDI_TEXT, HDM_GETITEMW, HDN_BEGINTRACKW, HDN_ITEMCHANGINGW, HDN_TRACKW, HDI_WIDTH, NMHEADERW, LVCF_MINWIDTH, LVCOLUMNW, LVM_GETCOLUMNW, LVM_SETCOLUMNW,
    LVM_GETCOLUMNWIDTH, LVM_SETCOLUMNWIDTH, EM_GETMARGINS, NMCUSTOMDRAW, NMHDR, NMLVCUSTOMDRAW, NM_CUSTOMDRAW,
    TTF_IDISHWND, TTF_SUBCLASS, TTM_ADDTOOLW, TTM_DELTOOLW, TTM_SETDELAYTIME, TTM_UPDATETIPTEXTW, TTDT_AUTOPOP, TTTOOLINFOW, WM_MOUSELEAVE, IImageList, ILD_NORMAL,
    LVCDI_ITEM, CDIS_DROPHILITED, NMCUSTOMDRAW_DRAW_STATE_FLAGS, LVIS_SELECTED, LVIS_DROPHILITED, LVIS_FOCUSED, LVM_GETITEMSTATE, LVM_GETEDITCONTROL, LVM_GETITEMRECT, LVIR_SELECTBOUNDS, LVM_GETTEXTBKCOLOR,
};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SystemParametersInfoForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::Common::{COMDLG_FILTERSPEC, ITEMIDLIST, STRRET};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;


mod ui_defs;
mod session;
mod geometry;
mod state;
mod fonts;
mod draw;
mod nav;
mod tree;
mod panes;
mod sessions_ui;
mod status;
mod paint;
mod layout_picker;
mod load_popup;
mod favourites;
mod docparse;
mod pdftext;
mod preview;
mod hwpdoc;
mod peek;
mod keys_window;
mod paste;
mod select_pattern;
mod rename_rules;
mod rename;
mod keyboard;
mod tabs;
mod window_ui;
mod dialog_jump;
mod shellx;
mod everything;
mod update;
mod star;
mod hashsum;
mod organize;
mod jumplist;
mod autostart;
mod tour;
mod tray;
mod usage;
mod listing;
mod clipadd;
mod switcher;
mod grep;
mod subfolder;
mod photos;
mod photoclean;
mod photopdf;
mod docpics;
mod recode;
mod merge;
mod print;
mod dupes;
mod touch;
mod unblock;
mod unpack;
mod pack;
mod quickfind;
mod undelete;
mod unsynced;
mod conflicts;
mod recent_changes;
mod long_paths;
mod fetch;
mod thumbs;
mod freeup;
mod split;
mod fastdel;
mod fastcopy;
mod moved;
mod doccmp;
mod syntax;
mod diskimage;
mod guide;
mod envsync;
mod openatlogin;
mod desk_icons;
mod speak;
mod wallpaper;
mod practice;
mod relocate;
mod eject_block;
mod movelink;
mod labels;

use ui_defs::*;
// explicit, so it wins over the same name glob-imported from windows (a glob clash would turn match patterns into bindings)
use ui_defs::EN_CHANGE;
use session::*;
use geometry::*;
use state::*;
use fonts::*;
use draw::*;
use nav::*;
use tree::*;
use panes::*;
use sessions_ui::*;
use status::*;
use paint::*;
use layout_picker::*;
use load_popup::*;
use favourites::*;
use docparse::*;
use preview::*;
use peek::*;
use keys_window::*;
use paste::*;
use select_pattern::*;
use rename::*;
use keyboard::*;
use tabs::*;
use window_ui::*;
use shellx::*;
use everything::*;
use update::*;
use star::*;
use hashsum::*;
use organize::*;
use jumplist::*;
use autostart::*;
use tour::*;
use tray::*;
use usage::*;
use listing::*;
use clipadd::*;
use switcher::*;
use grep::*;
use subfolder::*;
use photos::*;
use photoclean::*;
use photopdf::*;
use docpics::*;
use recode::*;
use merge::*;
use print::*;
use dupes::*;
use touch::*;
use unblock::*;
use unpack::*;
use pack::*;
use quickfind::*;
use undelete::*;
use unsynced::*;
use conflicts::*;
use recent_changes::*;
use long_paths::*;
use fetch::*;
use thumbs::*;
use freeup::*;
use split::*;
use fastdel::*;
use fastcopy::*;
use moved::*;
use doccmp::*;
use diskimage::*;
use guide::*;
use envsync::*;
use openatlogin::*;
use desk_icons::*;
use speak::*;
use wallpaper::*;
use practice::*;
use relocate::*;
use eject_block::*;
use movelink::*;
use labels::*;

/// Let a drive with no disk (empty card reader slot, DVD drive, pulled USB stick) just fail the file call,
/// instead of Windows' "No Disk" system box freezing the calling thread until it is answered.
/// Set once before any thread starts, so every thread follows it; bits already set are kept,
/// and the GP-fault box is left alone (crash reporting stays as it was).
fn quiet_critical_errors() {
    unsafe {
        SetErrorMode(THREAD_ERROR_MODE(GetErrorMode()) | SEM_FAILCRITICALERRORS);
    }
}

/// The folder Grids works in once it is the one running: grids.exe's own folder (a drive root and a UNC share
/// are fine). Not the folder it was started in: Windows won't eject a drive a process has as its working folder,
/// and "Open in Grids" from a USB folder, or a USB drive opened with Grids as the folder handler, start it there.
/// None for a bare name with no folder ("grids.exe" → "") or nothing at all: then the working folder stays.
pub(crate) fn work_dir(exe: &Path) -> Option<PathBuf> {
    exe.parent().filter(|d| !d.as_os_str().is_empty()).map(Path::to_path_buf)
}

fn main() -> Result<()> {
    quiet_critical_errors();
    crash_hook(ini_path().parent().unwrap_or(Path::new(".")).to_path_buf()); // told at the next start (crash_take)
    take_update_env(); // before any thread: started by an update (or its roll-back)
    take_move_env(); // the same: started by a move to the apps folder
    unsafe {
        let mut raw: Vec<String> = std::env::args().skip(1).collect();
        let startup = take_startup_flag(&mut raw); // the Run value at sign-in: minimized, no focus taken
        // full paths; a file (dropped on a shortcut, Explorer's /select,) marked to show selected in its folder
        let args = file_args(menu_args(raw), |p| {
            let full = resolve(p.to_string());
            let kind = std::fs::metadata(&full).ok().map(|m| m.is_dir());
            (full, kind)
        });
        // One start at a time, held until the message loop runs (released there, or on any early return).
        let Some(mut start) = StartLock::take() else {
            // another start has held it for 10 s (slow drive, a dialog): going on would open a second window.
            // At sign-in (--startup) leave quietly: no box popping up on the fresh desktop.
            if startup {
                return Ok(());
            }
            MessageBoxW(
                None,
                w!("Grids is still starting. Try again once its window is open.\n\nGrids가 아직 시작하는 중입니다. 창이 열린 뒤 다시 실행해 주세요."),
                w!("Grids"),
                MB_OK | MB_ICONINFORMATION,
            );
            return Ok(());
        };
        // Single instance: hand the arguments to the running window and leave. A running Grids that no longer
        // answers is asked about first (end it and start afresh?); the start lock stays held while asking.
        let quiet = startup && args.is_empty();
        let mut hang_restart = false; // the Grids before was ended here: its network panes don't open again at once (below)
        let prev = match running_instance() {
            None => None,
            Some(found) => match hang_plan(quiet, || probe_hung(found)) {
                Handoff::Leave => return Ok(()), // sign-in start with Grids already open: leave it where it is
                Handoff::Send => Some(found),
                Handoff::AskRestart => match ask_restart(found) {
                    Restart::HandOver(w) => Some(w),
                    Restart::Ended => {
                        hang_restart = true;
                        None // gone: this start goes on as the Grids that stays, its arguments opened below
                    }
                    Restart::Quit => return Ok(()),
                },
            },
        };
        if let Some(prev) = prev {
            start.release();
            // Grids on another virtual desktop comes to this one (only its own process can move it): asked before
            // the paths, which may focus a pane or open a dialog. (Not at sign-in with nothing to open: left above.)
            let follow = || {
                let mut r = 0usize;
                _ = SendMessageTimeoutW(prev, follow_msg(), WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 2000, Some(&mut r));
            };
            follow();
            if !args.is_empty() {
                let data: Vec<u16> = args.join("\n").encode_utf16().collect();
                let cd = CopyData { dw: COPY_ID, cb: (data.len() * 2) as u32, lp: data.as_ptr() as _ };
                let lp = LPARAM(&cd as *const CopyData as isize);
                let mut reply = 0usize;
                let sent = SendMessageTimeoutW(prev, WM_COPYDATA, WPARAM(0), lp, SMTO_ABORTIFHUNG, 5000, Some(&mut reply));
                // the window answers 1 once it has the paths; a hung or busy Grids must not lose them silently
                if sent.0 == 0 || reply != 1 {
                    let shown = args.iter().filter(|a| *a != FOLDER_FLAG && *a != SEND_FLAG).map(|a| strip_ci(a, SELECT).unwrap_or(a)).collect::<Vec<_>>().join("\n");
                    let text = HSTRING::from(if args[0] == SEND_FLAG {
                        format!(
                            "Grids is running but answered late, so this may not have been copied:\n{shown}\n\n\
                             Grids가 실행 중이지만 응답이 늦어 다음이 복사되지 않았을 수 있습니다:\n{shown}"
                        )
                    } else {
                        format!(
                            "Grids is running but answered late, so this may not have opened:\n{shown}\n\n\
                             Grids가 실행 중이지만 응답이 늦어 다음이 열리지 않았을 수 있습니다:\n{shown}"
                        )
                    });
                    MessageBoxW(None, &text, w!("Grids"), MB_OK | MB_ICONWARNING);
                }
            }
            if IsIconic(prev).as_bool() {
                _ = ShowWindow(prev, SW_RESTORE);
                follow(); // hidden in the notification area it could only move once shown
            }
            _ = SetForegroundWindow(prev);
            return Ok(());
        }
        // Send to > Grids with no Grids running: no pane shows a folder the user chose, so nothing is copied; Grids
        // starts as saved and says so (below). Its files are never folders to open or a session to load.
        let send_lost = args.first().is_some_and(|a| a == SEND_FLAG);
        let args = if send_lost { Vec::new() } else { args };

        // This is the Grids that stays: leave the folder it was started in (often the drive it was opened on), so
        // that drive can be ejected once no pane is on it. The arguments are full paths already (resolve above);
        // once only, before any thread starts. Failing leaves it as it was.
        if let Some(dir) = std::env::current_exe().ok().as_deref().and_then(work_dir) {
            _ = std::env::set_current_dir(dir);
        }
        OleInitialize(None)?; // OLE (not just COM) for drag & drop
        let shell_refs = hold_shell_refs(); // Windows' own copies count on it; waited for after the message loop
        // A grids.ini that is there but unreadable (locked, no access) must not be overwritten with defaults:
        // retry, or quit before anything could save. The language is not known yet, so both.
        // `restored`: it was damaged and its last backup is used, told once the window is up.
        let (ini, restored) = loop {
            match load_ini_or_bak(ini_path().parent().unwrap_or(Path::new("."))) {
                Ok(t) => break t,
                Err(e) => {
                    let text = HSTRING::from(format!(
                        "Grids could not read its settings file (grids.ini): {e}. Retry, or Cancel to quit without changing it.\n\n\
                         Grids 설정 파일(grids.ini)을 읽지 못했습니다: {e}. 다시 시도하거나, 취소하면 파일을 바꾸지 않고 종료합니다."
                    ));
                    if MessageBoxW(None, &text, w!("Grids"), MB_RETRYCANCEL | MB_ICONWARNING) != IDRETRY {
                        return Ok(());
                    }
                }
            }
        };
        // this start counted in grids.starting (after the hand-over and a cancelled read above, which aren't starts);
        // the starts before it that never got all the way decide a safe start below
        let failed = start_mark_take(ini_path().parent().unwrap_or(Path::new(".")));
        let fresh = ini.is_none(); // a new install: the getting started tour once the window is up
        // a new install (no settings yet) follows Windows' light/dark and starts in Windows' display language
        // (Korean if Korean, else English); an existing grids.ini keeps its own (no lang= line: English)
        let mut s = ini.map(|t| Session::parse(&t)).unwrap_or_else(|| Session {
            ko: ui_lang_is_ko(windows::Win32::Globalization::GetUserDefaultUILanguage()),
            ..Session::new_install()
        });
        if let Some(d) = theme_target(s.follow, system_dark(), s.dark) {
            s.dark = d;
        }
        refresh_sys_accent(); // Windows' accent colour, when followed, from the first paint
        let bare = args.is_empty(); // no folder or session given
        // a session file becomes the save target; one that can't be read or isn't a session is named on the status line once the window is up
        let named = session_arg(&args).map(PathBuf::from);
        let saved_layout = bare || named.is_some(); // the panes' folders are the saved ones, none given
        // the last starts closed before getting all the way (a folder whose shell extension takes Grids down):
        // the panes open This PC, their folders kept as tabs to open one at a time (below, after the arguments)
        let safe_due = saved_layout && !fresh && failed.is_some_and(safe_start_due);
        // Grids ended as it hung (a NAS or share not answering, most likely): the saved panes on a network folder open
        // This PC, that folder kept as a tab, so the new window doesn't hang on it again (Firefox / Chrome restoring
        // tabs on demand after a crash). Before the arguments: a folder given this time opens even if on the network.
        // shortcut: more folders given than panes grow the grid (apply_args), and a hidden slot's saved network folder
        // then opens; rare, would need this pass again on the slots the arguments didn't fill.
        let mut hung = match hang_restart && !fresh && !safe_due {
            true => safe_start_where(&mut s, |p| remote_path(p) && !wsl_share(p)),
            false => 0,
        };
        // folders from "Open in Grids" fill panes 1.. (apply_args); more selected folders, each its own start, go on after them.
        // With pane tabs and View > Open folders from other apps in a new tab on, the saved panes stay and they are
        // new tabs of the active pane (startup_tabs); the next starts' folders go on behind them (ext_open_plan).
        let tabbed = startup_tabs(&mut s, &args);
        let burst = match tabbed {
            Some((placed, next)) => Some(Burst { at: Instant::now(), first: s.active, placed, missed: 0, tab: Some(next) }),
            None => Some(args.len().saturating_sub(1).min(MAXP))
                .filter(|&k| k > 0 && args[0] == FOLDER_FLAG)
                .map(|placed| Burst { at: Instant::now(), first: 0, placed, missed: 0, tab: None }),
        };
        let (opened, pick) = match tabbed {
            Some(_) => (true, None),
            None => startup_args(&mut s, args, |f| std::fs::read_to_string(f).ok()),
        };
        if named.is_some() && opened {
            hung = 0; // the session file's panes took the place of the saved ones changed above
        }
        let unread = named.filter(|_| !opened);
        // a new install started by hand with nothing to open: its panes on Documents, Downloads, Desktop, This PC
        // instead of This PC four times (an existing grids.ini, folders or a session given, the sign-in start: as saved)
        if fresh && bare && !startup {
            let seeds = first_run_paths(s.panes(), |k| first_run_dir(k));
            for (p, f) in s.paths.iter_mut().zip(seeds) {
                if p.is_empty() {
                    *p = f;
                }
            }
        }
        let safe = safe_due && safe_start(&mut s) > 0;
        // Grids closed after an error last time: told once the window is up
        let crashed = crash_take(ini_path().parent().unwrap_or(Path::new(".")), s.ko);

        _ = BufferedPaintInit();

        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let arrow = LoadCursorW(None, IDC_ARROW)?;
        RegisterClassW(&WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(main_proc),
            hInstance: hinst,
            hCursor: arrow,
            hIcon: LoadIconW(Some(hinst), PCWSTR(1 as _)).unwrap_or_default(), // app.ico, group id 1
            lpszClassName: w!("GridsMain"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS, // the plate is drawn to the window size
            lpfnWndProc: Some(pane_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsPane"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(bar_proc),
            hInstance: hinst,
            lpszClassName: w!("GridsBar"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(flash_proc),
            hInstance: hinst,
            lpszClassName: w!("GridsFlash"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(fade_proc), // the old screen laid over a theme or language switch (fade_begin)
            hInstance: hinst,
            lpszClassName: w!("GridsFade"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(card_proc), // a tab's hover card (tabs.rs tab_card_show)
            hInstance: hinst,
            lpszClassName: w!("GridsTabCard"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(fav_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsFav"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(keys_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsKeys"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(tour_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsTour"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(load_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsLoad"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(grid_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsPicker"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(match_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsMatch"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(qf_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsFind"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(peek_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsPeek"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(peek_host_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsPeekHost"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(rename_proc),
            hInstance: hinst,
            hCursor: arrow,
            hIcon: LoadIconW(Some(hinst), PCWSTR(1 as _)).unwrap_or_default(),
            lpszClassName: w!("GridsRename"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW | CS_DBLCLKS, // double-click a column border: default widths
            lpfnWndProc: Some(ev_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsEv"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW | CS_DBLCLKS, // double-click a folder row: into it
            lpfnWndProc: Some(usage_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsUsage"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(sw_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsSwitch"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(gr_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsGrep"),
            ..Default::default()
        });
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(sf_proc),
            hInstance: hinst,
            hCursor: arrow,
            lpszClassName: w!("GridsSubfolder"),
            ..Default::default()
        });
        KO.store(s.ko, Ordering::Relaxed);
        TABS_ON.store(s.tabs_on, Ordering::Relaxed);
        DENSE_ON.store(s.compact, Ordering::Relaxed); // with the gaps geo() reads from s, before any pane is laid out
        BIG_ON.store(s.big_buttons, Ordering::Relaxed); // the same
        QUEUE_ON.store(s.queue_copies, Ordering::Relaxed);
        KIND_ON.store(s.kind_ink, Ordering::Relaxed);
        DIM_ON.store(s.dim_idle, Ordering::Relaxed);
        FIT_ON.store(s.fit_name, Ordering::Relaxed);
        TONE_ON[0].store(s.tone_light, Ordering::Relaxed); // before set_caption below
        TONE_ON[1].store(s.tone_dark, Ordering::Relaxed);
        refresh_hc(); // a contrast theme already on: its colours from the first paint
        let view_menu = make_menus()?;
        let main = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("GridsMain"),
            w!("Grids"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1400,
            900,
            None,
            None,
            Some(hinst),
            None,
        )?;
        set_caption(main);
        let square = DWMWCP_DONOTROUND;
        _ = DwmSetWindowAttribute(main, DWMWA_WINDOW_CORNER_PREFERENCE, &square as *const _ as _, 4);
        let dpi = GetDpiForWindow(main) as i32;
        // grids.ini's tree width is at the DPI it was saved at, and the window is made on the primary monitor first:
        // taken to this DPI here, the hidden move to its saved place below (WM_DPICHANGED) brings it back exactly
        let win_dpi = || {
            let [l, t, r, b, _] = s.win?;
            mon_dpi(MonitorFromRect(&RECT { left: l, top: t, right: r, bottom: b }, MONITOR_DEFAULTTONEAREST)).map(|d| d as i32)
        };
        let from = side_from(s.side_dpi, win_dpi());
        (s.side, s.side_dpi) = (start_side(s.side, from, dpi), dpi);
        // the place last used with the monitors connected now, else the last place; either goes through fit_saved below
        let sig = monitor_sig();
        let win = pick_place(&s.places, sig.as_deref(), s.win);
        let tip_style = WS_POPUP | WINDOW_STYLE(0x01 | 0x02); // TTS_ALWAYSTIP | TTS_NOPREFIX
        let tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, None, tip_style, 0, 0, 0, 0, Some(main), None, None, None)?;
        let kbd_tip = make_kbd_tip(main); // the toolbar's tooltip from the keys (F6, ←/→)
        app(|a| (a.s, a.main, a.dpi, a.view_menu, a.tip, a.kbd_tip) = (s, main, dpi, view_menu, tip, kbd_tip));
        msg_duration_sync(true); // Windows' notification time: notes and button tooltips stay that long
        // Grids places the window itself below, so the first save is not a setup change to hold for
        app(|a| a.place_sig = sig.unwrap_or_default());
        if startup {
            // from here panes whose folder is not reachable yet are noted for a retry (sync_panes)
            app(|a| (a.quiet, a.quiet_max) = (Quiet::Placing, matches!(win, Some([.., m]) if m != 0)));
        }
        let bar_ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let mut bars = [HWND::default(); 2];
        for b in &mut bars {
            *b = CreateWindowExW(bar_ex, w!("GridsBar"), w!(""), WS_POPUP, 0, 0, 0, 0, Some(main), None, None, None)?;
        }
        // the ring flash_pane puts round a pane picked from the keyboard: see-through, as the bars; none, no ring
        let flash = CreateWindowExW(bar_ex, w!("GridsFlash"), w!(""), WS_POPUP, 0, 0, 0, 0, Some(main), None, None, None).unwrap_or_default();
        // two more of them glide from a zoomed or swapped pane's old cell to its new one (pane_fx_start)
        let fx = [(); 2].map(|_| CreateWindowExW(bar_ex, w!("GridsFlash"), w!(""), WS_POPUP, 0, 0, 0, 0, Some(main), None, None, None).unwrap_or_default());
        app(|a| (a.bars, a.flash, a.fx) = (bars, flash, fx));
        for (id, label, hint) in toolbar_tips() {
            add_tip(child(main, w!("BUTTON"), PCWSTR(HSTRING::from(label).as_ptr()), BS_OWNERDRAW as u32, WINDOW_EX_STYLE(0), id, HFONT::default()), hint);
        }
        make_bin(main); // after the drive buttons; made once here, never by refresh_drives
        create_status(main);
        if let Ok((t, th)) = create_tree(main) {
            app(|a| (a.tree, a.tree_hwnd) = (Some(t), th));
            _ = SetWindowSubclass(th, Some(tree_host_proc), 1, 0); // the selection colour's bar on the selected row
        }
        apply_theme();
        apply_font();
        refresh_drives(); // laid out by the relayout below
        refresh_clouds(); // after them, before the bin
        refresh_wsl(); // WSL distributions: the registry only, nothing woken
        refresh_net(); // network locations: their shortcuts only, no share looked at
        find_devices(); // phones / cameras: a worker looks, the buttons come with its answer
        cache_folder_icon(); // tabs of folders not opened yet this run
        cache_pc_icon(); // This PC in the Ctrl+G and recent folder menus
        if app(|a| a.s.updates) {
            check_star(); // ticks View > Star once gh says so; network, so only with updates on
        }
        start_updates(main); // its button, hidden until a newer release turns up
        // keep the whole window on the work area, whatever screen it was saved on
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        match win {
            Some([l, t, r, b, max]) => {
                let saved = RECT { left: l, top: t, right: r, bottom: b };
                let mut fixed = saved;
                let mon = MonitorFromRect(&saved, MONITOR_DEFAULTTONEAREST);
                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                    // a rect saved snapped to a half or quarter comes back as it was, its invisible border included
                    // (also when maximized: its restore rect may be such a snap rect, reopened there earlier)
                    fixed = fit_saved(saved, mi.rcMonitor, mi.rcWork, snap_slack(mon));
                    // still hidden: move onto the target monitor first, so a DPI change happens here and not after
                    // the placement below (WM_DPICHANGED would apply Windows' scaled size on top of it)
                    let (dx, dy) = (mi.rcWork.left - mi.rcMonitor.left, mi.rcWork.top - mi.rcMonitor.top);
                    let (w, h) = (fixed.right - fixed.left, fixed.bottom - fixed.top);
                    _ = SetWindowPos(main, None, fixed.left + dx, fixed.top + dy, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                let mut wp = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    showCmd: if max != 0 { SW_SHOWMAXIMIZED.0 as u32 } else { SW_SHOWNORMAL.0 as u32 },
                    rcNormalPosition: fixed,
                    ..Default::default()
                };
                if startup {
                    // minimized without taking the focus; restored, it comes back maximized if it was
                    // (quiet_wake maximizes it should Windows ignore the flag with this showCmd)
                    wp.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
                    if max != 0 {
                        wp.flags = WPF_RESTORETOMAXIMIZED;
                    }
                }
                _ = SetWindowPlacement(main, &wp);
                if startup {
                    app(|a| a.was_max = max != 0); // no WM_SIZE says so while minimized; autosave keeps it
                }
            }
            None => {
                let mut r = RECT::default();
                _ = GetWindowRect(main, &mut r);
                let ok = GetMonitorInfoW(MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool();
                let f = fit(r, mi.rcWork);
                if ok && f != r {
                    _ = SetWindowPos(main, None, f.left, f.top, f.right - f.left, f.bottom - f.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                _ = ShowWindow(main, if startup { SW_SHOWMINNOACTIVE } else { SW_SHOWNORMAL });
            }
        }
        relayout();
        if startup {
            quiet_placed(main); // focus comes with the first restore (WM_SIZE → restore_focus)
        } else {
            focus_view(app(|a| a.s.active));
            if fresh && bare {
                _ = PostMessageW(Some(main), WM_TOUR, WPARAM(0), LPARAM(0)); // after the first paint
            }
        }
        user_keys_load(false); // grids-keys.txt, if there: its lines left out said (the notes below come over it)
        let file = app(|a| a.s.file.clone());
        let saved = std::fs::read_to_string(&file).ok();
        app(|a| a.base = Some(startup_base(&a.s, saved.as_deref())));
        refresh_save_button();
        // not there, locked, or there but not a Grids session (startup_args left grids.ini's state for it)
        let unread = unread.map(|path| session_unopened_note(KO.load(Ordering::Relaxed), &path));
        let unread = unread.or_else(|| send_lost.then(|| tr(SEND_LOST.0, SEND_LOST.1).to_string()));
        // one start tip (start_tip_tick) once the window is in front; not on a new install (the tour has the stage),
        // a safe start, a crash last time, settings restored from the backup or a session file that didn't open (their
        // notes matter more, a minimized one's comes later)
        app(|a| a.start_tip_due = !fresh && !safe && hung == 0 && crashed.is_none() && !restored && unread.is_none());
        if safe || hung > 0 || crashed.is_some() || restored {
            // one note for all, so the last one doesn't hide the others (the crash, the backup, the session file that
            // didn't open, the network folders left as tabs, the safe start); a sign-in start still minimized: once it is first shown
            let hang = (hung > 0).then(|| app(|a| hang_note(a.s.ko, hung, a.s.tabs_on)));
            let restored = restored.then(|| {
                tr("The settings file was damaged · restored from the last backup (grids.ini.bak)", "설정 파일이 손상되어 마지막 백업으로 되돌렸습니다 (grids.ini.bak)").to_string()
            });
            let first = [crashed, restored, unread, hang].into_iter().flatten().reduce(|c, u| safe_note_after(Some(&c), u));
            start_note(app(|a| a.quiet != Quiet::No), safe, first);
        } else if let Some(text) = unread {
            warn(text); // a warning: a pane's "Not connected" doesn't replace it (say_waiting)
        }
        // a file given to show selected: picked in the active pane (its folder, from apply_args) once the list has it;
        // longer than a search result's wait, as the panes open one by one at start
        if let Some((dir, name)) = pick {
            pick_later(main, app(|a| a.s.active), dir, name, Duration::from_secs(15));
        }
        if exe_in_temp() {
            app(|a| a.ini_nag.queue(IniWarn::Temp)); // shown by the status tick once the tour and notes are gone
        } else if fresh && exe_in_downloads() {
            app(|a| a.ini_nag.queue(IniWarn::Downloads)); // the same, on a new install's first start only
        }
        SetTimer(Some(main), TIMER_STATUS, TICK_FAST, None); // a minimized start slows it on its first tick
        watch_folders(main); // folders renamed / removed elsewhere (shell_change)
        _ = std::fs::remove_file(std::env::temp_dir().join(COMPARE_FILE)); // the last comparison's page: documents' text
        sweep_unzip(); // ZIP copies an unpack couldn't delete
        recover_at_start(main); // a batch rename cut off last time (power gone, drive pulled): finished on a worker
        find_cut_copies(); // a copy cut off last time: asked about once the window is in front
        watch_bin(main); // the Recycle Bin button's icon follows the bin (bin_change)
        // taken by another app: the menu shows it off, s.hotkey stays on so the next start tries again
        if app(|a| a.s.hotkey) {
            let on = set_hotkey(main, true);
            app(|a| a.hot_on = on);
        }
        if app(|a| a.s.dlgjump || a.s.explorer_grab) {
            dialog_jump::enable(true);
        }
        repair_default_open(); // folders set to open in Grids, and Grids moved: they follow this exe
        repair_assoc(); // the same for .grids session files
        repair_wine(); // and for Win+E
        // no taskbar yet at sign-in: s.tray stays on, a few timed retries and TaskbarCreated try again
        tray_init(main);
        if app(|a| a.s.tray) {
            tray_start(main); // a minimized sign-in start leaves the taskbar once the icon is there
        }
        refresh_jump_list(true); // taskbar / Start jump list: sessions, favourites, recent folders
        if let Some(b) = burst {
            app(|a| a.menu_burst = Some(Burst { at: Instant::now(), ..b }));
        }
        start.release(); // panes are up: the next start finds this window and hands it its folders
        env_sync(); // what Windows gives new programs now: later changes are told from it
        register_restart(); // a Windows update reboot opens it again, quietly (--startup)
        moved_start(); // just moved to the apps folder: what ran the old exe runs this one

        // double-click on empty space: presses are seen by any loop that takes them (press_hook), judged once let go
        let press_watch = SetWindowsHookExW(WH_GETMESSAGE, Some(press_hook), None, GetCurrentThreadId()).ok();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            spot_input(&msg); // a key or click in a pane ends its wait to select the folder's last item
            first_input(&msg); // and any ends the wait of ↓ in the filter to select its first match
            if !pre_translate(&msg) {
                _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if let Some(h) = press_watch {
            _ = UnhookWindowsHookEx(h);
        }
        unregister_restart(); // closed by the user: not to come back after a reboot
        clip_hand_over(); // files copied in a pane can still be pasted once Grids is gone, or restarted by an update
        // The window is gone; copies still running finish first. Waiting keeps COM calls and messages
        // moving, in case a shell extension calls back into this apartment.
        PHOTOS_STOP.store(true, Ordering::Relaxed); // smaller photo copies: the ones being made (up to 4) are the last; a PDF of photos: stopped and removed
        RECODE_STOP.store(true, Ordering::Relaxed); // UTF-8 copies of text files: the same
        PRINT_STOP.store(true, Ordering::Relaxed); // documents to the printer: the one just handed over is the last
        PACK_STOP.store(true, Ordering::Relaxed); // a ZIP being written: stopped and removed
        SPLIT_STOP.store(true, Ordering::Relaxed); // a file being split or joined: stopped, its new files removed
        fetch_stop(); // online-only files being downloaded: it only reads, so it isn't waited for
        THUMBS_STOP.store(true, Ordering::SeqCst); // thumbnails being made: the same
        TIDY_STOP.store(true, Ordering::SeqCst); // a look for empty folders, junk files, split-up names, what the original lacks or moved: ended, nothing asked
        TOUCH_STOP.store(true, Ordering::SeqCst); // a look for the folders' newest files: the same
        for job in JOBS.take() {
            if !job.is_finished() {
                let h = HANDLE(std::os::windows::io::AsRawHandle::as_raw_handle(&job));
                _ = CoWaitForMultipleHandles((COWAIT_DISPATCH_CALLS | COWAIT_DISPATCH_WINDOW_MESSAGES).0 as u32, INFINITE, &[h]);
            }
            _ = job.join();
        }
        restart_updated(); // an update was just put in place: the new exe takes over
        restart_moved(); // or the copy in the apps folder does
        // then Windows' own copies (cut + paste, drags between panes) run to the end, as Explorer's do
        wait_shell_ops(shell_refs);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // ⇄ menu, a pane number with several folders selected: dst first, then on by number, round, src left out
    #[test]
    fn open_in_spreads_folders() {
        let live = [0, 1, 2, 4, 5]; // pane 4 (index 3) empty
        assert_eq!(spread_slots(1, 4, &live), [4, 5, 0, 2]);
        assert_eq!(spread_slots(0, 5, &live), [5, 1, 2, 4]); // the last pane: round to the first, src skipped
        assert_eq!(spread_slots(0, 3, &live), Vec::<usize>::new()); // an empty pane isn't a target
        assert_eq!(spread_slots(0, 0, &live), Vec::<usize>::new());
        assert_eq!(spread_note(false, &[1, 2, 3], 0, 0), "Opening 3 folders in panes 2, 3, 4");
        // the usual two-pane layout: only one pane takes them
        assert_eq!(spread_slots(0, 1, &[0, 1]), [1]);
        assert_eq!(spread_note(false, &[1], 2, 0), "Opening 1 folder in pane 2 · 2 not opened (not enough panes)");
        assert_eq!(spread_note(false, &[4, 5, 0, 2], 2, 1), "Opening 4 folders in panes 5, 6, 1, 3 · 2 not opened (not enough panes) · 1 file skipped");
        assert_eq!(spread_note(true, &[1, 2], 1, 3), "폴더 2개 열기 요청 → 패널 2, 3 · 패널이 모자라 1개 안 엶 · 파일 3개 건너뜀");
    }

    // The pure part only: set_current_dir is process-wide and would upset tests running alongside.
    #[test]
    fn work_dir_is_the_exe_folder() {
        let wd = |p: &str| work_dir(Path::new(p)).map(|d| d.to_string_lossy().into_owned());
        assert_eq!(wd(r"C:\Tools\Grids\grids.exe").as_deref(), Some(r"C:\Tools\Grids"));
        assert_eq!(wd(r"E:\grids.exe").as_deref(), Some(r"E:\"));
        assert_eq!(wd(r"\\server\share\apps\grids.exe").as_deref(), Some(r"\\server\share\apps"));
        assert_eq!(wd(r"\\server\share\grids.exe").as_deref(), Some(r"\\server\share\"));
        assert_eq!(wd("grids.exe"), None);
        assert_eq!(wd(""), None);
        assert_eq!(wd(r"C:\"), None);
    }

    // Three separate number spaces: the ⇄ menu (TPM_RETURNCMD, read by open_in_pick), main_proc's WM_COMMAND,
    // and each window's timers. The lists are written by hand: a new constant left out of them is not checked;
    // open_in_pick turning a stray number into Unknown (never a copy / move) holds whatever the lists say.
    #[test]
    fn command_ids_dont_collide() {
        use std::collections::HashSet;
        fn distinct(what: &str, ids: &[usize]) {
            let mut seen = HashSet::new();
            for id in ids {
                assert!(seen.insert(*id), "{what}: {id} used twice");
            }
        }
        // (a) ⇄ menu: every number it puts up reads back as its own action
        let mut menu = vec![];
        for k in 0..MAXP {
            assert_eq!(open_in_pick(ID_OPEN_TO + k), OpenPick::Open(k));
            assert_eq!(open_in_pick(ID_COPY_TO + k), OpenPick::Send { mv: false, k });
            assert_eq!(open_in_pick(ID_MOVE_TO + k), OpenPick::Send { mv: true, k });
            assert_eq!(open_in_pick(ID_SWAP_TO + k), OpenPick::Swap(k));
            assert_eq!(open_in_pick(ID_WM_PANE + k), OpenPick::Shell);
            assert_eq!(open_in_pick(ID_DIFF_TO + k), OpenPick::Diff(k));
            assert_eq!(open_in_pick(ID_LOCK_TO + k), OpenPick::Lock(k));
            assert_eq!(open_in_pick(ID_UNPACK_TO + k), OpenPick::Shell);
            assert_eq!(open_in_pick(ID_SKEL_TO + k), OpenPick::Shell);
            assert_eq!(open_in_pick(ID_PACK_TO + k), OpenPick::Shell);
            assert_eq!(open_in_pick(ID_NEWER_TO + k), OpenPick::Shell);
            assert_eq!(open_in_pick(ID_KEEP_TO + k), OpenPick::Shell);
            assert_eq!(open_in_pick(ID_HAVE_TO + k), OpenPick::Shell);
            assert_eq!(open_in_pick(ID_EXTRA_TO + k), OpenPick::Shell);
            assert_eq!(open_in_pick(ID_MOVED_TO + k), OpenPick::Shell);
            assert_eq!(open_in_pick(ID_FASTCOPY_TO + k), OpenPick::Shell);
            menu.extend([ID_OPEN_TO + k, ID_COPY_TO + k, ID_MOVE_TO + k, ID_SWAP_TO + k, ID_WM_PANE + k, ID_DIFF_TO + k, ID_LOCK_TO + k, ID_UNPACK_TO + k, ID_SKEL_TO + k, ID_PACK_TO + k, ID_NEWER_TO + k, ID_KEEP_TO + k, ID_HAVE_TO + k, ID_EXTRA_TO + k, ID_MOVED_TO + k, ID_FASTCOPY_TO + k]);
        }
        let shell = [ID_INUSE, ID_WM_PAIR, ID_DOCCMP, ID_RECODE, ID_MERGE, ID_PRINT, ID_HASH, ID_GROUP, ID_UNGROUP, ID_STAMP, ID_COPIES, ID_REPLACE, ID_LOGIN, ID_ORG,ID_ORG + 1, ID_ORG + 2, ID_ORG_KIND, ID_ORG_NAME, ID_ORG_MATCH, ID_ORG_PART,ID_ORG_PART + 1, ID_ORG_PART + 2, ID_ORG_PART + 3, ID_ORG_PART + 4, ID_EMPTY, ID_JUNK, ID_COMPOSE, ID_USAGE, ID_LIST, ID_CLIPADD, ID_RESTORE, ID_PAIRS, ID_CLIPSEL, ID_MKLIST, ID_EXPLORER, ID_WT_TABS, ID_LINK, ID_PHOTO, ID_PHOTO + 1, ID_PHOTO + 2, ID_PHOTO_CLEAN, ID_PHOTO_PDF, ID_DOC_PICS, ID_SAME, ID_THUMBS, ID_THUMBS_NEW, ID_DUPES, ID_OLDVER, ID_GREP, ID_TOUCH, ID_TOUCH + 1, ID_TOUCH + 2, ID_TOUCH_DIRS, ID_UNBLOCK, ID_UNDELETE, ID_UNSYNCED, ID_CONFLICTS, ID_FETCH, ID_FREEUP, ID_CHANGED, ID_LONGPATH, ID_SKEL_CHOOSE, ID_NEWER_CHOOSE, ID_NEWER_STOP, ID_FASTCOPY_CHOOSE, ID_FASTCOPY_STOP, ID_KEEP_CHOOSE, ID_SPLIT, ID_SPLIT + 4, ID_JOIN, ID_SPLIT_STOP];
        for p in shell.into_iter().chain(ID_WALL..ID_WALL + WALL_ROWS) {
            assert_eq!(open_in_pick(p), OpenPick::Shell, "{p}");
            menu.push(p);
        }
        for n in 0..SEND_SLOTS {
            assert_eq!(open_in_pick(ID_SEND_COPY + n), OpenPick::Elsewhere);
            assert_eq!(open_in_pick(ID_SEND_MOVE + n), OpenPick::Elsewhere);
            menu.extend([ID_SEND_COPY + n, ID_SEND_MOVE + n]);
        }
        for p in [ID_CHOOSE_COPY, ID_CHOOSE_MOVE] {
            assert_eq!(open_in_pick(p), OpenPick::Elsewhere);
        }
        menu.extend([ID_CHOOSE_COPY, ID_CHOOSE_MOVE]);
        assert_eq!(open_in_pick(ID_AGAIN), OpenPick::Again);
        assert_eq!(send_pick(ID_AGAIN), None);
        menu.push(ID_AGAIN);
        assert_eq!((open_in_pick(ID_COPY_ALL), send_pick(ID_COPY_ALL)), (OpenPick::SendAll, None));
        menu.push(ID_COPY_ALL);
        assert_eq!((open_in_pick(ID_MOVE_LINK), send_pick(ID_MOVE_LINK)), (OpenPick::MoveLink, None));
        menu.push(ID_MOVE_LINK);
        distinct("⇄ menu", &menu);
        // every row but the pane rows (a colour chip there) has its icon, a submenu heading by its rows' numbers
        for &p in &menu {
            assert_eq!(menu_glyph(p).is_some(), !matches!(open_in_pick(p), OpenPick::Open(_)), "{p}: icon");
        }
        assert_eq!(open_in_pick(0), OpenPick::Nothing);
        // just past each range: never an open in, or a copy / move to, a pane
        for p in [17, 100, 117, 200, 217, 317, 441, 600, 617, 700, 717, 737, 800, 817, 834, 839, 857, 860, 877, 881, 898, 900, 917, 949, 967, 970, 987, 989, 991, 1129, 1138, 3116, 5000] {
            assert_eq!(open_in_pick(p), OpenPick::Unknown, "{p}");
        }
        for p in 0..5000 {
            if let OpenPick::Send { k, .. } | OpenPick::Open(k) | OpenPick::Swap(k) | OpenPick::Diff(k) | OpenPick::Lock(k) = open_in_pick(p) {
                assert!(k < MAXP && menu.contains(&p), "{p}");
            }
        }
        // (b) main_proc's WM_COMMAND: toolbar and status line children, drive buttons, view menu, selection colours
        let mut main = [ID_TB_LAYOUT, ID_TB_SAVE, ID_TB_VIEW, ID_TB_LOAD, ID_TB_THEME, ID_TB_FAV, ID_TB_EV, ID_TB_UPDATE, ID_TB_MORE, ID_STATUS, ID_STATUS_NOTE]
            .map(|id| id as usize)
            .to_vec();
        main.extend((0..26).map(|d| ID_DRIVE as usize + d));
        main.push(ID_BIN as usize);
        main.extend((0..MAX_CLOUD).map(|k| ID_CLOUD as usize + k));
        main.extend((0..MAX_DEVICE).map(|k| ID_DEVICE as usize + k));
        main.extend((0..MAX_WSL).map(|k| ID_WSL as usize + k));
        main.extend((0..MAX_NET).map(|k| ID_NET as usize + k));
        main.extend(VIEW_TOP.iter().chain(&VIEW_WIN).chain(&VIEW_END).map(|v| v.0));
        main.push(ID_LANG);
        main.extend((0..LIGHT.accents.len()).map(|k| ID_ACCENT + k));
        main.extend([ID_ACCENT_PICK, ID_ACCENT_SYS]);
        main.extend((0..TONE_ITEMS.len()).map(|k| ID_TONE + k));
        main.extend((0..TEXT_ITEMS.len()).map(|k| ID_TEXT + k));
        distinct("main WM_COMMAND", &main);
        // the view menu's copies of toolbar buttons send those buttons' commands, already counted once above
        assert!(VIEW_BUTTONS.iter().all(|v| main.iter().filter(|&&id| id == v.0).count() == 1));
        // (c) timers, per window: SetTimer with a number already running replaces that timer
        distinct("main timers", &[TIMER_STATUS, TIMER_REVEAL, TIMER_FOCUS, dialog_jump::TIMER_DLG_RETRY, dialog_jump::TIMER_DLG_RESTORE, TIMER_SHELL, TIMER_EV_SELECT, TIMER_BIN, TIMER_TREE_SYNC, TIMER_PANE_LOAD, TIMER_CTRL_HINT, TIMER_DEVICES, TIMER_DEVICES_AGAIN, TIMER_PANE_FX, TIMER_WSL, TIMER_EJECT, TIMER_UNLOCK, TIMER_TAB_CARD, TIMER_DBLUP, TIMER_UNDEL, TIMER_ENV, TIMER_DEL, TIMER_MOVED, TIMER_BULK]);
        distinct("pane timers", &[TIMER_FILTER, TIMER_SETTLE, TIMER_SPIN, TIMER_LOAD, TIMER_SPOT, TIMER_FIRST]);
        // (d) WM_APP messages main_proc handles (not other windows' own: WM_TOUR_END, WM_RENAMED, the switcher's)
        let msgs = [
            WM_NARROW_AGAIN, WM_DROP_OPEN, WM_PEEK_DONE, WM_PANE_ICON, WM_DRIVES, WM_KIDS, WM_THEME_SYNC, WM_PEEK_LOST, WM_PEEK_HOSTED,
            WM_HASH, WM_SHELL_CHANGE, WM_GROUPED, WM_TOUR, WM_TRAY, WM_COPY_DONE, WM_USAGE, WM_FONT_SYNC, WM_BIN_COUNT, WM_BIN_CHANGE,
            WM_STAMPED, WM_SIZE_DONE, WM_DISK_DONE, WM_EDITED, WM_OPENED_WITH, WM_OPEN_ARGS, WM_UPDATE, WM_STAR, WM_DUPES, WM_DEVICES, WM_LOCK_GO,
            WM_MENDED, WM_WSL_UP, WM_PANE_REDO, WM_DRIVE_SPACE, WM_NET_STAMP, WM_EJECT_GO, WM_EJECT_SYNC, WM_UNDELETE, WM_DBL_PRESS,
            WM_UNGROUPED, WM_MADE, WM_QUICK_PINS, WM_UNSYNCED, WM_CONFLICTS, WM_NET_MAPPED, WM_CHANGED, WM_LONGPATH,
            WM_IMAGE, WM_IMAGE_DONE, WM_DEL_SEEN, WM_EJECT_BLOCKED, WM_CHECKS_SYNC, WM_FIT_NAME,
        ];
        distinct("main WM_APP messages", &msgs.map(|m| m as usize));
        // (e) the recent notes menu (TPM_RETURNCMD, its own space): never 0 (closed), Clear past every entry
        let mut log: Vec<usize> = (0..NOTE_LOG_MAX).map(|k| ID_LOG_ITEM + k).collect();
        log.extend([ID_LOG_CLEAR, ID_LOG_OFF, ID_LOG_CANCEL_ALL]);
        log.extend((0..LOG_CANCEL_MAX).map(|k| ID_LOG_CANCEL + k));
        distinct("recent notes menu", &log);
        assert!(!log.contains(&0) && ID_LOG_CLEAR >= ID_LOG_ITEM + NOTE_LOG_MAX);
    }

    // A tab's hover card: under the tab from its left edge, moved inside the work area at its right and bottom
    // ends without covering the tab, at 96, 144 and 192 DPI.
    #[test]
    fn tab_card_place() {
        let work = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        let meets = |a: RECT, b: RECT| a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
        let within = |r: RECT| r.left >= work.left && r.top >= work.top && r.right <= work.right && r.bottom <= work.bottom;
        for dpi in [96, 144, 192] {
            let s = |v: i32| v * dpi / 96;
            let size = (s(300), s(70));
            let tab = RECT { left: s(200), top: s(100), right: s(320), bottom: s(128) };
            let r = tab_card_rect(tab, work, size, dpi);
            assert_eq!(r, RECT { left: tab.left, top: tab.bottom + s(4), right: tab.left + size.0, bottom: tab.bottom + s(4) + size.1 }, "dpi {dpi}");
            // the right end: pulled left, still under the tab
            let tab = RECT { left: 1900, top: s(100), right: 1920, bottom: s(128) };
            let r = tab_card_rect(tab, work, size, dpi);
            assert!(within(r) && r.right == work.right && r.top == tab.bottom + s(4) && !meets(r, tab), "dpi {dpi}: {r:?}");
            // the bottom end: above the tab instead
            let tab = RECT { left: s(10), top: 1040 - s(30), right: s(120), bottom: 1040 - s(2) };
            let r = tab_card_rect(tab, work, size, dpi);
            assert!(within(r) && r.bottom == tab.top - s(4) && !meets(r, tab), "dpi {dpi}: {r:?}");
            // off the work area's left: pulled in
            let tab = RECT { left: -50, top: s(100), right: s(40), bottom: s(128) };
            assert_eq!(tab_card_rect(tab, work, size, dpi).left, 0, "dpi {dpi}");
            // wider and taller than the work area: cut to it
            let r = tab_card_rect(RECT { left: 10, top: 10, right: 50, bottom: 40 }, work, (5000, 5000), dpi);
            assert!(within(r) && r.right - r.left == 1920 && r.bottom - r.top == 1040, "dpi {dpi}: {r:?}");
        }
    }

    // The card's path: whole when it fits, else two lines broken after a '\', the second cut in its middle with '…'
    // (keeping the folder's own name), never wider than allowed.
    #[test]
    fn tab_card_path() {
        let w = |s: &str| s.chars().count() as i32 * 10;
        assert_eq!(card_path_lines("C:\\Users\\Public", 300, w), vec!["C:\\Users\\Public"]);
        assert!(card_path_lines("", 300, w).is_empty());
        assert_eq!(card_path_lines("C:\\Users\\Public\\Documents", 160, w), vec!["C:\\Users\\Public\\", "Documents"]);
        let long = "D:\\Projects\\2026\\clients\\very-long-client-name\\deliverables\\final\\Documents";
        let lines = card_path_lines(long, 200, w);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with('\\') && long.starts_with(&lines[0]), "{lines:?}");
        assert!(lines.iter().all(|l| w(l) <= 200), "{lines:?}");
        assert!(lines[1].contains('…') && lines[1].ends_with("Documents"), "{lines:?}");
        // a first folder longer than a line: broken by characters
        let lines = card_path_lines("\\\\server-with-a-very-long-name\\share", 100, w);
        assert_eq!(lines[0], "\\\\server-w");
        assert!(lines.iter().all(|l| w(l) <= 100), "{lines:?}");
        // Korean names count as characters, never split inside one
        let lines = card_path_lines("C:\\사용자\\문서\\아주긴폴더이름입니다정말로깁니다", 80, w);
        assert!(lines.len() == 2 && lines.iter().all(|l| w(l) <= 80), "{lines:?}");
        assert_eq!(mid_cut_w("abcdefghij", 50, &w), "a…hij");
        assert_eq!(mid_cut_w("abc", 50, &w), "abc");
    }

    // The recent notes (a status line click, Ctrl+Shift+I): numbers-only changes update the last line in place, at
    // most NOTE_LOG_MAX kept, newest first on the menu with ⚠, & doubled, one line, and how long ago in both languages.
    #[test]
    fn note_log() {
        use std::time::UNIX_EPOCH;
        assert!(same_but_digits("Resizing photos 3/50", "Resizing photos 4/50"));
        assert!(same_but_digits("사진 줄이는 중 9/50", "사진 줄이는 중 10/50"));
        assert!(same_but_digits("Path copied", "Path copied"));
        assert!(!same_but_digits("Resizing photos 3/50", "Resizing photos 3/50 done"));
        assert!(!same_but_digits("Copied 3", "Copied x"));
        assert!(!same_but_digits("1 item", "1 items"));
        let t = |s: u64| UNIX_EPOCH + Duration::from_secs(s);
        let mut log = RecentNotes::new();
        log_note(&mut log, "Not found: X".into(), t(0), true);
        log_note(&mut log, "Resizing 1/50".into(), t(10), false);
        log_note(&mut log, "Resizing 2/50".into(), t(20), false);
        assert_eq!(log.len(), 2);
        assert_eq!(log[1], ("Resizing 2/50".to_string(), t(20), false));
        // only the last line is updated: the same words after another note are a line of their own
        log_note(&mut log, "Not found: X".into(), t(30), false);
        log_note(&mut log, "Not found: X".into(), t(40), true); // said again: one line, its newest time and mark
        assert_eq!(log.len(), 3);
        assert_eq!(log[2], ("Not found: X".to_string(), t(40), true));
        for k in 0..40 {
            log_note(&mut log, format!("Note {k}{}", "!".repeat(k)), t(100 + k as u64), false);
        }
        assert_eq!(log.len(), NOTE_LOG_MAX);
        let now = t(39 + 100 + 180);
        let items = note_log_items(&log, now, false);
        assert_eq!(items.len(), NOTE_LOG_MAX);
        assert!(items[0].starts_with("Note 39!") && items[NOTE_LOG_MAX - 1].starts_with(&format!("Note {}!", 40 - NOTE_LOG_MAX)));
        assert!(items[0].ends_with("\t3 min ago"), "{}", items[0]);
        let mut one = RecentNotes::new();
        log_note(&mut one, "Can't open R&D\tfolder\nnow".into(), t(0), true);
        assert_eq!(note_log_items(&one, t(30), false), ["⚠ Can't open R&&D folder now\tjust now"]);
        assert_eq!(note_log_items(&one, t(7200), true), ["⚠ Can't open R&&D folder now\t2시간 전"]);
        assert_eq!(note_log_items(&one, t(0) - Duration::from_secs(5), false)[0].split('\t').nth(1), Some("just now")); // clock set back
        let long = "a".repeat(200);
        log_note(&mut one, long.clone(), t(1), false);
        let cut = note_log_items(&one, t(1), false).remove(0);
        assert_eq!(cut.split('\t').next().unwrap().chars().count(), 80);
        assert_eq!(one[1].0, long); // the clipboard gets the whole words
        assert_ne!(NOTE_LOG_EMPTY.0, NOTE_LOG_EMPTY.1);
        assert!(NOTE_LOG_CLEAR.1.chars().any(hangul) && NOTE_LOG_EMPTY.1.chars().any(hangul));
        assert_eq!((mnemonic(NOTE_LOG_CLEAR.0), mnemonic(NOTE_LOG_CLEAR.1)), (Some('C'), Some('C')));
    }

    // The name filter's wait: a quick local folder keeps 250 ms; a slow, big or unknown network one waits 800..=1500.
    #[test]
    fn filter_wait_by_folder() {
        // (opened in ms, items, network) -> wait
        let cases = [
            (Some(40), Some(120), false, 250),
            (None, None, false, 250),           // not timed (a pane's first folder): as before
            (Some(299), Some(4999), false, 250),
            (Some(80), Some(200), true, 250),   // a small share that opened quickly: as before
            (None, None, true, 1000),           // a share not timed yet
            (Some(300), None, false, 800),      // the lower bound
            (Some(600), None, true, 1100),
            (Some(1000), None, false, 1500),
            (Some(60_000), None, true, 1500),   // given up on (LOAD_GIVE_UP): the upper bound
            (Some(50), Some(5000), false, 800), // tens of thousands of items, even on a quick disk
            (Some(50), Some(40_000), true, 800),
        ];
        for (ms, items, remote, want) in cases {
            assert_eq!(filter_wait(ms, items, remote), want, "{ms:?} {items:?} {remote}");
            assert_eq!(filter_slow(ms, items, remote), want > FILTER_WAIT, "{ms:?} {items:?} {remote}");
        }
    }

    // The wait ran out: a re-read guessed still going puts the apply off once, never past 1.5 s; else apply now.
    #[test]
    fn filter_due_waits_once() {
        // (re-read began ms ago, opened in ms, slow, already put off) -> more ms
        let cases = [
            (Some(200), Some(1000), true, false, Some(800)),
            (Some(100), Some(60_000), true, false, Some(1500)),
            (Some(1000), Some(1000), true, false, None), // its time is up
            (Some(1200), Some(1000), true, false, None),
            (Some(200), Some(1000), true, true, None),   // once only: the newest words apply
            (Some(100), Some(200), false, false, None),  // a quick folder never waits more
            (None, Some(1000), true, false, None),       // no re-read yet
            (Some(100), None, true, false, None),        // no time to guess by
        ];
        for (since, ms, slow, deferred, want) in cases {
            assert_eq!(filter_due(since, ms, slow, deferred), want, "{since:?} {ms:?} {slow} {deferred}");
        }
    }

    // A slow folder's bar: nothing for a quick move, then a run inside the list's width that flows and repeats.
    #[test]
    fn load_bar_flows() {
        let ms = Duration::from_millis;
        for e in [0, 100, 299] {
            assert_eq!(load_bar(400, ms(e), true), None, "{e} ms");
            assert_eq!(load_bar(400, ms(e), false), None, "{e} ms");
        }
        for w in [1, 2, 7, 400, 3000] {
            for e in (300..5000).step_by(17) {
                let (l, r) = load_bar(w, ms(e), true).unwrap();
                assert!(0 <= l && l <= r && r <= w, "{w} px {e} ms: {l}..{r}");
                assert!(r - l <= (w * 3 / 10).max(1), "{w} px {e} ms: {l}..{r}");
            }
        }
        // left to right within a cycle, then again from the left
        let at = |e| load_bar(400, ms(e), true).unwrap();
        assert!(at(500).1 < at(800).1 && at(800).1 < at(1100).1);
        assert!(at(500).0 < at(1100).0);
        for e in [300, 450, 900, 1400] {
            assert_eq!(at(e), at(e + 1200), "{e} ms");
            assert_eq!(at(e), at(e + 3600), "{e} ms");
        }
        // somewhere in each cycle the run is whole on screen
        assert!((300..1500).any(|e| at(e).1 - at(e).0 == 120));
        // animation effects off: still, full width
        for e in [300, 777, 5000] {
            assert_eq!(load_bar(400, ms(e), false), Some((0, 400)));
        }
        // no width, or a move that never ended: nothing
        for w in [0, -5] {
            assert_eq!(load_bar(w, ms(800), true), None);
            assert_eq!(load_bar(w, ms(800), false), None);
        }
        assert_eq!(load_bar(400, Duration::from_secs(60), true), None);
        assert_eq!(load_bar(400, Duration::from_secs(3600), false), None);
    }

    // A second instance's hand-over waits under a modal dialog, a menu or a drag / resize, and opens otherwise.
    #[test]
    fn open_args_wait_for_dialogs() {
        for enabled in [false, true] {
            for menu in [false, true] {
                for busy in [false, true] {
                    assert_eq!(defer_args(enabled, menu, busy), !enabled || menu || busy, "{enabled} {menu} {busy}");
                }
            }
        }
        assert!(!defer_args(true, false, false));
        // each hand-over stays one entry, in arrival order, its arguments as sent
        let mut q = Vec::new();
        queue_args(&mut q, r"C:\a.grids", false);
        queue_args(&mut q, &format!("{FOLDER_FLAG}\nC:\\x\nD:\\y"), true);
        assert_eq!(q, [(vec![r"C:\a.grids".to_string()], false), (vec![FOLDER_FLAG.to_string(), r"C:\x".into(), r"D:\y".into()], true)]);
        assert_eq!(q.remove(0), (vec![r"C:\a.grids".to_string()], false));
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn start_lock_name_per_exe() {
        let a = start_lock_name(r"C:\Tools\Grids\grids.exe");
        // case does not matter on Windows paths; the same path always gives the same name
        assert_eq!(a, start_lock_name(r"c:\tools\GRIDS\Grids.EXE"));
        assert_eq!(a, start_lock_name(r"C:\Tools\Grids\grids.exe"));
        assert_ne!(a, start_lock_name(r"D:\Portable\grids.exe"));
        // only the namespace prefix has a '\'
        let rest = a.strip_prefix("Local\\").unwrap();
        assert!(!rest.contains('\\'), "{a}");
        assert!(rest.starts_with("Grids.Start.") && rest.len() == "Grids.Start.".len() + 16, "{a}");
    }

    #[test]
    fn start_turn_got_or_not() {
        assert_eq!(start_turn(WAIT_OBJECT_0), StartTurn::Ours);
        assert_eq!(start_turn(WAIT_ABANDONED), StartTurn::Ours); // the last owner died holding it
        assert_eq!(start_turn(WAIT_TIMEOUT), StartTurn::Busy); // told and quits
        assert_eq!(start_turn(WAIT_FAILED), StartTurn::Failed); // starts unlocked, as before
    }

    #[test]
    fn hung_grids_asked_only_when_hung() {
        // sign-in start with nothing to open: never probes, asks or ends anything
        assert_eq!(hang_plan(true, || panic!("probed at sign-in")), Handoff::Leave);
        assert_eq!(hang_plan(false, || false), Handoff::Send); // answers: hand over as always
        assert_eq!(hang_plan(false, || true), Handoff::AskRestart);
        // only running out of time (or the system's own hung mark) is a hang
        assert!(!hung_reply(true, ERROR_SUCCESS, false)); // answered
        assert!(!hung_reply(true, ERROR_TIMEOUT, true)); // answered after all: a stale error or mark means nothing
        assert!(hung_reply(false, ERROR_TIMEOUT, false)); // 5 s without an answer
        assert!(hung_reply(false, ERROR_SUCCESS, true)); // ABORTIFHUNG gave up on a window marked hung
        assert!(!hung_reply(false, ERROR_ACCESS_DENIED, false)); // UIPI: a Grids run as administrator, not hung
        assert!(!hung_reply(false, ERROR_ACCESS_DENIED, true));
        assert!(!hung_reply(false, ERROR_INVALID_WINDOW_HANDLE, false)); // closed in between: left to the hand-over
    }

    /// The error mode is process-wide, so the check runs in a child copy of this test binary
    /// that runs only this test; the shared test process keeps its own mode untouched.
    #[test]
    fn critical_error_box_off() {
        const CHILD: &str = "GRIDS_ERRMODE_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let before = unsafe { GetErrorMode() };
            quiet_critical_errors();
            let after = unsafe { GetErrorMode() };
            // the "No Disk" box is off; every other bit (the GP-fault box included) is as it was
            assert_eq!(after, before | SEM_FAILCRITICALERRORS.0);
            quiet_critical_errors();
            assert_eq!(unsafe { GetErrorMode() }, after);
            return;
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::critical_error_box_off", "--test-threads=1", "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "child failed:\n{text}\n{}", String::from_utf8_lossy(&out.stderr));
        assert!(text.contains("1 passed"), "child did not run the test:\n{text}");
    }

    #[test]
    fn peek_speech_reads_name_then_facts() {
        let meta: Vec<String> = ["PDF document", "12 pages", "2.3 MB", "2026-11-20"].map(String::from).to_vec();
        assert_eq!(peek_speech("report.pdf", &meta, false, false), "report.pdf, Preview, PDF document, 12 pages, 2.3 MB, 2026-11-20");
        let ko: Vec<String> = ["PDF 문서", "12쪽", "2.3 MB"].map(String::from).to_vec();
        assert_eq!(peek_speech("보고서.pdf", &ko, false, true), "보고서.pdf, 미리보기, PDF 문서, 12쪽, 2.3 MB");
        // before the facts come, or with none; nothing at all to show
        assert_eq!(peek_speech("notes.txt", &[], false, false), "notes.txt, Preview");
        assert_eq!(peek_speech("", &[], false, true), "미리보기");
        // an online-only card: the facts already say so, the tail says how to fetch it
        let cloud: Vec<String> = ["Online-only".into(), "4 MB".into()].to_vec();
        assert_eq!(peek_speech("a.mp4", &cloud, true, false), "a.mp4, Preview, Online-only, 4 MB, Enter: download");
        assert_eq!(peek_speech("a.mp4", &[], true, true), "a.mp4, 미리보기, Enter로 내려받기");
        // a comma in the name stays as it is
        assert_eq!(peek_speech("Smith, J. - CV.docx", &[], false, false), "Smith, J. - CV.docx, Preview");
    }

    #[test]
    fn fav_speech_names() {
        // the whole list: count and keys, or the empty list's note as drawn and what its Enter does
        assert_eq!(fav_list_speech(5, false), "Favourites, 5 folders · ↑/↓ to pick, Enter opens, 1 … 9 opens that one, Del removes");
        assert_eq!(fav_list_speech(1, false), "Favourites, 1 folder · ↑/↓ to pick, Enter opens, 1 … 9 opens that one, Del removes");
        assert_eq!(fav_list_speech(5, true), "즐겨찾기, 5개 · ↑/↓로 고르기, Enter 열기, 1~9 바로 열기, Del 빼기");
        assert_eq!(fav_list_speech(0, false), format!("{} · Enter imports the folders in Explorer's Quick access", FAV_EMPTY.0));
        assert_eq!(fav_list_speech(0, true), format!("{} · Enter로 탐색기 빠른 액세스의 폴더 가져오기", FAV_EMPTY.1));
        // importing: in order, trailing \ off (a root keeps it), no line breaks, nothing already there by same_dir
        let mut f = vec!["C:\\Work".to_string()];
        let found = ["c:\\work\\", "D:\\", "C:\\Users\\me\\Desktop\\", "C:\\a\nb", "", "C:\\Users\\me\\Desktop", "E:\\Photos"];
        assert_eq!(add_favs(&mut f, found.map(String::from).to_vec()), 3);
        assert_eq!(f, ["C:\\Work", "D:\\", "C:\\Users\\me\\Desktop", "E:\\Photos"]);
        assert_eq!(add_favs(&mut f, vec!["d:\\".into(), "e:\\photos".into()]), 0);
        // one row: folder name, whole path, place in the list; a shell place by its name, not "::{GUID}"
        let docs = "C:\\Users\\me\\Documents";
        assert_eq!(fav_speech(docs, 1, 5, false), "Documents, C:\\Users\\me\\Documents, 2/5");
        assert_eq!(fav_speech(docs, 1, 5, true), "Documents, C:\\Users\\me\\Documents, 2/5");
        assert_eq!(fav_speech("D:\\", 0, 1, false), "D:, D:\\, 1/1");
        let bin = "::{645FF040-5081-101B-9F08-00AA002F954E}";
        assert_eq!((fav_speech(bin, 0, 1, false), fav_speech(bin, 0, 1, true)), ("Recycle Bin, 1/1".into(), "휴지통, 1/1".into()));
        let pc = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
        assert_eq!(fav_speech(pc, 0, 3, false), format!("{}, 1/3", short_name(pc)));
    }

    #[test]
    fn fav_here_marks_the_active_folder() {
        let favs: Vec<String> = [r"D:\Work", r"C:\Users\Me\Documents\", r"c:\users\me\documents", "D:\\"].map(String::from).to_vec();
        // any case, a trailing backslash on either side; listed twice: the first
        assert_eq!(fav_here(&favs, r"C:\USERS\me\Documents"), Some(1));
        assert_eq!(fav_here(&favs, r"d:\work\"), Some(0));
        assert_eq!(fav_here(&favs, "D:"), Some(3));
        assert_eq!(fav_here(&favs, r"D:\Work\Old"), None);
        assert_eq!(fav_here(&favs, ""), None);
        assert_eq!(fav_here(&[], r"D:\Work"), None);
        // said after the row in both languages, the same shape
        let (en, ko) = FAV_HERE_NOTE;
        assert!(en.starts_with(", ") && ko.starts_with(", ") && en.contains("current") && ko.contains("지금 폴더"));
    }

    #[test]
    fn fav_row_icon_and_bar_fit() {
        for dpi in [96, 120, 144, 192, 288] {
            let s = |v: i32| v * dpi / 96;
            let g = fav_geo(3, 0, i32::MAX, dpi);
            for (row, remove) in &g.rows {
                let cell = RECT { left: row.left + s(15), right: row.left + s(37), ..*row };
                let sq = fav_icon_rect(cell, s(16));
                assert_eq!((sq.right - sq.left, sq.bottom - sq.top), (s(16), s(16)));
                assert!(sq.left >= cell.left && sq.right <= cell.right && sq.top >= row.top && sq.bottom <= row.bottom);
                assert!(sq.right + s(6) <= remove.left);
                // the bar: in the margin, off the 1 px border, inside the row's height
                let bar = fav_here_bar(*row, dpi);
                assert!(bar.left > 0 && bar.right <= row.left && bar.right > bar.left);
                assert!(bar.top >= row.top && bar.bottom <= row.bottom && (bar.top - row.top - (row.bottom - bar.bottom)).abs() <= 1);
            }
        }
    }

    #[test]
    fn load_speech_names() {
        // one card: name, panes, when, place in the list, and the session you're in
        assert_eq!(load_speech("Work", 6, "5 min ago", 1, 4, false, false), "Work, 6 panes, 5 min ago, 2/4");
        assert_eq!(load_speech("업무", 6, "5분 전", 1, 4, true, true), "업무, 패널 6개, 5분 전, 2/4, 지금 세션");
        assert_eq!(load_speech("Solo", 1, "just now", 0, 1, true, false), "Solo, 1 pane, just now, 1/1, current session");
        assert_eq!(load_speech("Last", 16, "2 d ago", 8, LOAD_MAX, false, false), "Last, 16 panes, 2 d ago, 9/9");
        // English and Korean carry the same numbers, in the same order
        let nums = |s: String| s.split(|c: char| !c.is_ascii_digit()).filter(|t| !t.is_empty()).map(String::from).collect::<Vec<_>>();
        for (p, k, n, cur) in [(1, 0, 1, false), (6, 1, 4, true), (16, 8, 9, false)] {
            assert_eq!(nums(load_speech("a", p, "", k, n, cur, false)), nums(load_speech("a", p, "", k, n, cur, true)));
            assert_eq!(nums(load_popup_speech(n, None, true, false)), nums(load_popup_speech(n, None, true, true)));
        }
        // the whole popup: the count, then the pick on opening; the pick alone after that
        assert_eq!(load_popup_speech(3, None, true, false), "Sessions, 3 saved");
        assert_eq!(load_popup_speech(1, None, false, false), "Sessions, 1 saved");
        assert_eq!(load_popup_speech(3, Some("업무, 패널 6개, 5분 전, 2/3"), true, true), "세션, 3개 · 업무, 패널 6개, 5분 전, 2/3");
        assert_eq!(load_popup_speech(3, Some("Work, 6 panes, 5 min ago, 2/3"), false, false), "Work, 6 panes, 5 min ago, 2/3");
        // the two links read as drawn
        assert_eq!(load_popup_speech(2, Some(LOAD_FOLDER_LABEL.0), false, false), "Open sessions folder");
        assert_eq!(load_popup_speech(2, Some(LOAD_SAVE_LABEL.1), true, true), "세션, 2개 · + 새 이름으로 저장");
        // no cards: the empty note as drawn and the way on, never said twice
        assert_eq!(load_popup_speech(0, None, true, false), "No saved sessions · + Save as new");
        assert_eq!(load_popup_speech(0, Some(LOAD_SAVE_LABEL.1), true, true), "저장된 세션이 없습니다 · + 새 이름으로 저장");
        assert_eq!(load_popup_speech(0, Some(LOAD_FOLDER_LABEL.0), false, false), "No saved sessions · Open sessions folder");
    }

    #[test]
    fn fav_reorder() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // gaps are 0..=n; a row's own two gaps leave it in place
        let mut f = v(&["a", "b", "c"]);
        assert_eq!((move_fav(&mut f, 0, 3), f.clone()), (Some(2), v(&["b", "c", "a"])));
        assert_eq!((move_fav(&mut f, 2, 0), f.clone()), (Some(0), v(&["a", "b", "c"])));
        for (from, slot) in [(1, 1), (1, 2)] {
            assert_eq!((move_fav(&mut f, from, slot), f.clone()), (Some(1), v(&["a", "b", "c"])));
        }
        assert_eq!((move_fav(&mut f, 3, 0), move_fav(&mut f, 0, 4), move_fav(&mut vec![], 0, 0)), (None, None, None));
        assert_eq!(f, v(&["a", "b", "c"]));

        // drop gap: rows whose middle is above y
        let g = fav_geo(3, 0, i32::MAX, 96);
        let r = |k: usize| g.rows[k].0;
        assert_eq!((fav_slot(&g, r(0).top - 1), fav_slot(&g, r(2).bottom + 5), fav_slot(&fav_geo(0, 0, i32::MAX, 96), 50)), (0, 3, 0));
        for k in 0..3 {
            assert_eq!((fav_slot(&g, r(k).top + 2), fav_slot(&g, r(k).bottom - 2)), (k, k + 1));
        }

        // release: outside cancels, a drag drops at the release y, a click must start and end on the same spot
        let p = |from, on_x, live, slot| Some(FavPress { from, on_x, x0: 0, y0: 0, live, slot });
        assert_eq!(fav_release(p(0, false, true, Some(2)), false, None, 0), Release::None);
        let y = r(2).bottom - 2;
        assert_eq!(fav_release(p(0, false, true, Some(0)), true, fav_hit(&g, 20, y), fav_slot(&g, y)), Release::Move(0, 3));
        assert_eq!(fav_release(None, true, Some((1, false)), 1), Release::None);
        assert_eq!(fav_release(p(1, true, false, None), true, Some((1, true)), 1), Release::Remove(1));
        assert_eq!(fav_release(p(1, false, false, None), true, Some((1, false)), 1), Release::Open(1));
        assert_eq!(fav_release(p(1, false, false, None), true, Some((2, false)), 2), Release::None);
        assert_eq!(fav_release(p(1, false, false, None), true, Some((1, true)), 1), Release::None);

        // a list taller than the room: only whole rows that fit, a thumb in the right margin, every index in the whole list
        let g = fav_geo(30, 10, 300, 96);
        let r = |k: usize| g.rows[k].0;
        assert!(g.h <= 300);
        assert_eq!((g.rows.len(), g.first, g.n), (7, 10, 30));
        let bar = g.bar.unwrap();
        assert!(bar.left >= r(0).right && bar.right < g.w && bar.top >= r(0).top && bar.bottom <= r(6).bottom);
        assert_eq!((fav_hit(&g, 20, r(0).top + 1), fav_hit(&g, r(0).right - 1, r(0).top + 1)), (Some((10, false)), Some((10, true))));
        assert_eq!((fav_slot(&g, r(0).top - 1), fav_slot(&g, r(0).bottom - 2), fav_slot(&g, r(6).bottom + 5)), (10, 11, 17));
        let y = r(6).bottom - 2;
        assert_eq!(fav_release(p(12, false, true, Some(0)), true, fav_hit(&g, 20, y), fav_slot(&g, y)), Release::Move(12, 17));
        assert_eq!(fav_release(p(16, false, false, None), true, fav_hit(&g, 20, y), fav_slot(&g, y)), Release::Open(16));
        // the thumb runs from the top to the bottom; a top past the end leaves no row empty; always one row
        let (t0, tn) = (fav_geo(30, 0, 300, 96), fav_geo(30, 99, 300, 96));
        assert_eq!((t0.bar.unwrap().top, tn.first, tn.bar.unwrap().bottom), (t0.rows[0].0.top, 23, tn.rows[6].0.bottom));
        assert_eq!((fav_geo(30, 0, 0, 96).rows.len(), fav_geo(30, 0, 0, 96).h), (1, fav_geo(1, 0, i32::MAX, 96).h));
        assert_eq!(fav_geo(29, 23, 300, 96).first, 22); // Del of the last row pulls the view back

        // scroll the least to show k
        assert_eq!((fav_scroll_to(0, 6, 7, 30), fav_scroll_to(0, 7, 7, 30), fav_scroll_to(10, 3, 7, 30)), (0, 1, 3));
        assert_eq!((fav_scroll_to(10, 29, 7, 30), fav_scroll_to(23, 0, 7, 30), fav_scroll_to(5, 2, 7, 4)), (23, 0, 0));
        assert_eq!(fav_scroll_to(23, 28, 7, 29), 22);

        // below ★ unless it doesn't fit there, below is under three rows and above is roomier
        assert_eq!((fav_room(200, 500, 900, 132), fav_room(1000, 400, 900, 132)), ((500, false), (400, false)));
        assert_eq!((fav_room(1000, 100, 900, 132), fav_room(1000, 100, 50, 132)), ((900, true), (100, false)));

        // only plain Alt+↑/↓
        assert_eq!((fav_step(VK_UP, false, true, false), fav_step(VK_DOWN, false, true, false)), (Some(-1), Some(1)));
        for (c, a, s) in [(true, true, false), (false, true, true), (true, true, true), (false, false, false)] {
            assert_eq!((fav_step(VK_UP, c, a, s), fav_step(VK_DOWN, c, a, s)), (None, None));
        }
        assert_eq!((fav_step(VK_LEFT, false, true, false), fav_step(VK_F4, false, true, false)), (None, None));

        // plain 1 … 9 (number pad too) open that row; past the list, 0, other keys or any modifier: nothing
        assert_eq!((fav_digit(VK_1, 5, false, false, false), fav_digit(VK_9, 9, false, false, false)), (Some(0), Some(8)));
        assert_eq!((fav_digit(VK_NUMPAD1, 5, false, false, false), fav_digit(VK_NUMPAD5, 5, false, false, false)), (Some(0), Some(4)));
        assert_eq!((fav_digit(VK_6, 5, false, false, false), fav_digit(VK_NUMPAD9, 3, false, false, false)), (None, None));
        assert_eq!((fav_digit(VK_1, 0, false, false, false), fav_digit(VK_0, 30, false, false, false), fav_digit(VK_NUMPAD0, 30, false, false, false)), (None, None, None));
        assert_eq!((fav_digit(VK_B, 30, false, false, false), fav_digit(VK_HOME, 30, false, false, false)), (None, None));
        for (c, a, s) in [(true, false, false), (false, true, false), (false, false, true), (true, true, false)] {
            assert_eq!((fav_digit(VK_3, 30, c, a, s), fav_digit(VK_NUMPAD3, 30, c, a, s)), (None, None));
        }
    }

    #[test]
    fn gather() {
        let s = |v: &[&str]| v.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        let o = |v: &[(usize, &str)]| v.iter().map(|&(i, p)| (i, p.to_string())).collect::<Vec<_>>();
        let plan = |found: &[&str], open: &[(usize, &str)], active, n| gather_plan(&s(found), &o(open), active, n);
        // A stays in pane 0; E takes the next pane, and a second run finds nothing to do
        assert_eq!(plan(&["A", "E"], &[(0, "A"), (1, "B"), (2, "C"), (3, "D")], 0, 4), (o(&[(1, "E")]), 0));
        assert_eq!(plan(&["A", "E"], &[(0, "A"), (1, "E"), (2, "C"), (3, "D")], 0, 4), (vec![], 0));
        // case and a trailing \ don't matter
        assert_eq!(plan(&["C:\\A", "c:\\a\\", "D:\\X"], &[(0, "C:\\A"), (1, "B")], 0, 2), (o(&[(1, "D:\\X")]), 0));
        assert_eq!(plan(&["C:\\A", "c:\\a\\"], &[(0, "B"), (1, "B")], 0, 2), (o(&[(0, "C:\\A")]), 0));
        // the same folder in two panes keeps one of them
        assert_eq!(plan(&["A", "E"], &[(0, "A"), (1, "A")], 0, 2), (o(&[(1, "E")]), 0));
        // from the active pane on, wrapping round
        assert_eq!(plan(&["E", "F", "G"], &[(0, "A"), (1, "B"), (2, "C"), (3, "D")], 3, 4), (o(&[(3, "E"), (0, "F"), (1, "G")]), 0));
        // too few panes
        assert_eq!(plan(&["A", "E", "F", "G"], &[(0, "A"), (1, "B")], 0, 2), (o(&[(1, "E")]), 2));
        assert_eq!(plan(&["A", "B", "C"], &[(0, "A"), (1, "B")], 0, 2), (vec![], 1));
        // slots without a live pane are neither kept nor filled
        assert_eq!(plan(&["A", "E"], &[(0, "B"), (2, "C")], 0, 3), (o(&[(0, "A"), (2, "E")]), 0));
        // a folder named like a session file is just a folder here
        assert_eq!(plan(&["D:\\Backup.grids"], &[(0, "A")], 0, 1), (o(&[(0, "D:\\Backup.grids")]), 0));
        assert_eq!(plan(&[], &[(0, "A")], 0, 1), (vec![], 0));
    }

    // a pane key carries a zoom to a live pane; any other switch, or an empty slot, ends it
    #[test]
    fn zoom_follows_pane_keys() {
        assert_eq!(zoom_after(None, 2, true, true), None);
        assert_eq!(zoom_after(Some(0), 2, true, true), Some(2));
        assert_eq!(zoom_after(Some(0), 2, false, true), None);
        assert_eq!(zoom_after(Some(0), 2, true, false), None);
    }

    #[test]
    fn neighbours() {
        let r = |left, top, right, bottom| RECT { left, top, right, bottom };
        // 2×2 with an 8px gap: slots run down each column
        let grid = [(0, r(0, 0, 100, 100)), (1, r(0, 108, 100, 208)), (2, r(108, 0, 208, 100)), (3, r(108, 108, 208, 208))];
        let n = |cells: &[(usize, RECT)], cur, dx, dy| neighbour(cells, cur, dx, dy);
        assert_eq!([n(&grid, 3, 0, -1), n(&grid, 3, -1, 0), n(&grid, 0, 1, 0), n(&grid, 0, 0, 1)], [Some(2), Some(1), Some(2), Some(1)]);
        // edges
        assert_eq!([n(&grid, 0, -1, 0), n(&grid, 0, 0, -1), n(&grid, 3, 1, 0), n(&grid, 3, 0, 1)], [None; 4]);
        // [1,3]: one tall cell on the left, three on the right
        let tall = [(0, r(0, 0, 100, 316)), (1, r(108, 0, 208, 100)), (2, r(108, 108, 208, 208)), (3, r(108, 216, 208, 316))];
        assert_eq!([n(&tall, 0, 1, 0), n(&tall, 3, -1, 0), n(&tall, 2, 0, -1), n(&tall, 2, 0, 1)], [Some(2), Some(0), Some(1), Some(3)]);
        assert_eq!(n(&tall, 1, 0, -1), None); // stays in its column
        // a pane that failed to open: neither it nor the diagonal one is picked
        let gone = [grid[0], grid[2], grid[3]];
        assert_eq!([n(&gone, 0, 0, 1), n(&gone, 3, -1, 0), n(&gone, 2, 0, 1)], [None, None, Some(3)]);
        assert_eq!(n(&grid, 7, 1, 0), None);
    }

    #[test]
    fn drives() {
        assert_eq!(mask_letters(0b1100), b"CD");
        assert_eq!(mask_letters(1 | 1 << 25), b"AZ");
        assert!(mask_letters(0).is_empty());
        assert_eq!([drive_of(r"c:\x"), drive_of(r"D:\"), drive_of("e:")], [Some(b'C'), Some(b'D'), Some(b'E')]);
        for p in [r"\\server\share", THIS_PC, "search-ms:query=x", ""] {
            assert_eq!(drive_of(p), None, "{p}");
        }
        // GetDriveTypeW kinds: removable, fixed, remote, CD-ROM, RAM disk; unknown / no root / out of range = fixed
        let icons = [2, 3, 4, 5, 6].map(drive_icon_id);
        assert_eq!(icons, [SIID_DRIVEREMOVE, SIID_DRIVEFIXED, SIID_DRIVENET, SIID_DRIVECD, SIID_DRIVERAM]);
        for k in [0, 1, 7, u32::MAX] {
            assert_eq!(drive_icon_id(k), SIID_DRIVEFIXED, "{k}");
            assert_eq!(drive_icon(k), -1, "{k}"); // never asked: no icon, the letter alone
        }
    }

    // Cloud folder buttons: only pinned ones on a drive path, not a drive root, one per folder, by name, at most 8.
    #[test]
    fn cloud_buttons() {
        let reg = |name: &str, pinned: bool, path: &str| CloudReg { name: name.into(), pinned, path: path.into(), icon: String::new() };
        let got = cloud_list(vec![
            reg("OneDrive - Personal", true, r"C:\Users\a\OneDrive\"),
            reg("Dropbox", true, r"C:\Users\a\Dropbox"),
            reg("Hidden", false, r"C:\Users\a\Hidden"),          // not pinned to the navigation pane
            reg("Google Drive", true, r"G:\"),                   // a drive root: G: has its own button
            reg("Empty", true, ""),                              // no folder registered
            reg("Share", true, r"\\server\share"),               // not a drive path
            reg("Shell", true, "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"),
            reg("dropbox again", true, r"c:\users\A\DROPBOX"),   // the same folder in another case
            reg("", true, r"D:\Box"),                            // no name: its folder's
            reg("@shell32.dll,-1", true, r"D:\iCloud Drive"),    // a resource string: its folder's
        ]);
        let names: Vec<&str> = got.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Box", "Dropbox", "iCloud Drive", "OneDrive - Personal"]);
        assert_eq!(got[3].path, r"C:\Users\a\OneDrive"); // trailing backslash off
        let many: Vec<CloudReg> = (0..12).rev().map(|k| reg(&format!("c{k:02}"), true, &format!(r"C:\c{k}"))).collect();
        let got = cloud_list(many);
        assert_eq!(got.len(), MAX_CLOUD);
        assert_eq!((got[0].name.as_str(), got[7].name.as_str()), ("c00", "c07"));
        assert!(cloud_list(Vec::new()).is_empty());
        // the underline: whole names only, any case, the deepest of nested ones
        let roots = [r"C:\Users\a\OneDrive", r"C:\Users\a\OneDrive - Work", r"C:\Users\a\OneDrive\Sub"];
        let at = |p: &str| cloud_mark(p, roots);
        assert_eq!(at(r"C:\Users\a\OneDrive"), Some(0));
        assert_eq!(at(r"c:\users\A\onedrive\Docs"), Some(0));
        assert_eq!(at(r"C:\Users\a\OneDrive - Work\x"), Some(1));
        assert_eq!(at(r"C:\Users\a\OneDrive2"), None);
        assert_eq!(at(r"C:\Users\a\OneDrive\Sub\deep"), Some(2));
        assert_eq!(at(r"C:\Users\a"), None);
        assert_eq!(at(THIS_PC), None);
        assert_eq!(cloud_mark(r"C:\x", [""]), None);
    }

    // Phone / camera buttons: only a device right under This PC (not a drive, a folder inside one or another shell
    // place), one per path (any case), by name, at most 4; a device without a name gets a plain one when shown.
    #[test]
    fn device_buttons() {
        let phone = r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#vid_04e8&pid_6860#r58m#{6ac27878-a6fa-4155-ba85-f98f491d4f33}";
        assert!(device_path(phone));
        assert!(device_path(&phone.to_lowercase())); // This PC in any case
        assert!(!device_path(&format!(r"{phone}\SID-{{10001,,123}}"))); // a folder inside the phone
        assert!(!device_path(r"E:\"));
        assert!(!device_path(r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}"));
        assert!(!device_path(r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\C:\"));
        assert!(!device_path(r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\"));
        assert!(!device_path(r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"));
        assert!(!device_path(r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\server\share"));
        assert!(!device_path(r"::{645FF040-5081-101B-9F08-00AA002F954E}\\\?\usb#x"));
        assert!(!device_path(""));
        let reg = |name: &str, parse: &str| DeviceReg { parse: parse.into(), name: name.into(), ix: -1 };
        let cam = r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#vid_04a9&pid_32d4#1#{6ac27878-a6fa-4155-ba85-f98f491d4f33}";
        let got = device_list(vec![
            reg("Galaxy S24 ", phone),
            reg("EOS R6", cam),
            reg("USB Drive (E:)", r"E:\"),
            reg("DCIM", &format!(r"{phone}\SID-{{10001,,123}}\DCIM")),
            reg("Network", r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}"),
            reg("phone again", &phone.to_uppercase()), // the same device in another case: the first by name stays
            reg("", r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#vid_05ac&pid_12a8#a#{6ac27878}"),
        ]);
        let names: Vec<&str> = got.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["", "EOS R6", "Galaxy S24"]); // trimmed, by name; the nameless first
        assert_eq!(got[2].parse, phone);
        assert_eq!(device_label(&got[0].name), "Portable device");
        assert_eq!(device_label(&got[1].name), "EOS R6");
        assert!(device_tip("EOS R6").starts_with("EOS R6 — open in the active pane"));
        let many: Vec<DeviceReg> = (0..9).rev().map(|k| reg(&format!("d{k}"), &format!(r"{THIS_PC}\\\?\usb#{k}"))).collect();
        let got = device_list(many);
        assert_eq!(got.len(), MAX_DEVICE);
        assert_eq!((got[0].name.as_str(), got[3].name.as_str()), ("d0", "d3"));
        assert!(device_list(Vec::new()).is_empty());
        // the underline: a pane inside the phone marks its button, another device's or This PC doesn't
        let roots = [phone, cam];
        assert_eq!(cloud_mark(&format!(r"{phone}\SID-{{10001,,123}}\DCIM"), roots), Some(0));
        assert_eq!(cloud_mark(cam, roots), Some(1));
        assert_eq!(cloud_mark(THIS_PC, roots), None);
        assert_eq!(cloud_mark(&format!("{phone}x"), roots), None);
    }

    // WSL distribution buttons: installed ones with a usable name, not Docker Desktop's, one per name (any case), the
    // default first then by name, at most 4; opened by \\wsl$, underlined by either share name Windows gives.
    #[test]
    fn wsl_buttons() {
        let reg = |name: &str, ready: bool, default: bool| WslReg { name: name.into(), ready, default };
        let got = wsl_list(vec![
            reg("Ubuntu-22.04", true, false),
            reg("Debian", true, false),
            reg("Arch", false, false),               // still installing (State 3) or being removed
            reg("  ", true, false),                  // no name
            reg("docker-desktop", true, false),      // Docker Desktop's own
            reg("Docker-Desktop-Data", true, false), // in any case
            reg("a\\b", true, false),                // a name no path can hold
            reg("ubuntu-22.04", true, false),        // the same name in another case
            reg(" Ubuntu ", true, true),             // the default: first, trimmed
        ]);
        let names: Vec<&str> = got.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["Ubuntu", "Debian", "Ubuntu-22.04"]);
        assert!(got[0].default && !got[1].default);
        // a duplicate of the default keeps the default one
        let got = wsl_list(vec![reg("ubuntu", true, false), reg("Ubuntu", true, true)]);
        assert_eq!((got.len(), got[0].name.as_str(), got[0].default), (1, "Ubuntu", true));
        let many: Vec<WslReg> = (0..7).rev().map(|k| reg(&format!("d{k}"), true, k == 5)).collect();
        let got = wsl_list(many);
        assert_eq!(got.len(), MAX_WSL);
        let names: Vec<&str> = got.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["d5", "d0", "d1", "d2"]);
        assert!(wsl_list(Vec::new()).is_empty());
        // the path: \\wsl$ on Windows 10 and 11 alike
        assert_eq!(wsl_path("Ubuntu"), r"\\wsl$\Ubuntu");
        assert!(wsl_tip("Ubuntu").starts_with(r"Ubuntu — \\wsl$\Ubuntu · open in the active pane"));
        // the underline: either share name, any case, whole names only
        let names = ["Ubuntu", "Ubuntu-22.04", "Debian"];
        let at = |p: &str| wsl_mark(p, names);
        assert_eq!(at(r"\\wsl$\Ubuntu"), Some(0));
        assert_eq!(at(r"\\wsl$\Ubuntu\home\me"), Some(0));
        assert_eq!(at(r"\\wsl.localhost\Ubuntu\home\me"), Some(0));
        assert_eq!(at(r"\\WSL.LOCALHOST\ubuntu-22.04\etc"), Some(1));
        assert_eq!(at(r"\\wsl$\Debian"), Some(2));
        assert_eq!(at(r"\\wsl$\Ubuntu2"), None);
        assert_eq!(at(r"\\wsl$"), None);
        assert_eq!(at(r"\\server\Ubuntu"), None);
        assert_eq!(at(r"C:\Users"), None);
        // the mark after the icon: none alone, first letters, a digit where they share one, else numbers
        assert_eq!(wsl_tags(["Ubuntu"]), [""]);
        assert_eq!(wsl_tags(["Ubuntu", "debian"]), ["U", "D"]);
        assert_eq!(wsl_tags(["Ubuntu", "Ubuntu-22.04", "Debian"]), ["U", "2", "D"]);
        assert_eq!(wsl_tags(["Ubuntu-20.04", "Ubuntu-22.04"]), ["1", "2"]);
        assert_eq!(wsl_tags(["Ubuntu", "ubuntu2"]), ["U", "2"]);
        assert_eq!(wsl_mark(r"\\wsl$\Ubuntu", []), None);
    }

    // Network location buttons: shares only (or a folder in one), not WSL's nor one a drive letter already stands for,
    // one per path (any case, trailing '\' ignored), by name, at most 4; underlined only inside that very share.
    #[test]
    fn net_buttons() {
        let reg = |name: &str, path: &str| NetReg { name: name.into(), path: path.into() };
        let got = net_list(
            vec![
                reg("photos (nas)", r"\\nas\photos\"),
                reg("Backup", r"\\SERVER\backup"),
                reg("again", r"\\server\Backup\"),                // the same share, another case: once, the first by name
                reg("", r"\\nas\music\2024"),                     // a folder in a share, no name: its own
                reg("site", ""),                                  // FTP / web: no path
                reg("local", r"C:\Users"),                        // not a share
                reg("host", r"\\nas"),                            // a server alone
                reg("ubuntu", r"\\wsl$\Ubuntu"),                  // WSL: its own button
                reg("ubuntu2", r"\\WSL.LOCALHOST\Ubuntu\home"),   // the same
                reg("dev", r"\\?\C:\x"),                          // a device path
                reg("mapped", r"\\nas\Docs\work"),                // inside a share mapped to a letter
            ],
            &[r"\\NAS\docs\".to_string(), r"D:\not-a-share".to_string()],
        );
        let names: Vec<&str> = got.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["2024", "again", "photos (nas)"]);
        assert_eq!(got[1].path, r"\\server\Backup");
        assert_eq!(got[2].path, r"\\nas\photos");
        let many: Vec<NetReg> = (0..9).rev().map(|k| reg(&format!("s{k}"), &format!(r"\\nas\s{k}"))).collect();
        let got = net_list(many, &[]);
        assert_eq!(got.len(), MAX_NET);
        assert_eq!(got[0].name, "s0");
        assert!(net_list(Vec::new(), &[]).is_empty());
        // the underline: inside that share only, by whole names
        let roots = [r"\\nas\share", r"\\nas\share\deep"];
        assert_eq!(cloud_mark(r"\\NAS\Share\a", roots), Some(0));
        assert_eq!(cloud_mark(r"\\nas\share\deep\x", roots), Some(1));
        assert_eq!(cloud_mark(r"\\nas\share2", roots), None);
        assert_eq!(cloud_mark(r"\\nas", roots), None);
        assert!(net_tip("photos", r"\\nas\photos").starts_with(r"photos — \\nas\photos · open in the active pane"));
    }

    // Every drive check on one path, side by side, all built on drive_letter: what may follow "X:" is each one's
    // own (drive_root: "\" alone; drive_of: anything; drive_bit: nothing or "\"; vol_key: anything; drive_path,
    // disk_folder, clip_paths: "\…"). is_fs keeps its own looser test ("1:\" and "\\?\" pass, "C:" doesn't).
    #[test]
    fn drive_rules_one_table() {
        const C: Option<u32> = Some(1 << 2);
        type Row<'a> = (Option<(u8, &'a str)>, Option<u8>, Option<u8>, Option<u32>, Option<&'a str>, bool, bool, bool, Vec<&'a str>);
        #[rustfmt::skip]
        let table: [(&str, Row); 16] = [
            //  input                letter              root       of         bit   vol_key           path   disk   is_fs  clip_paths
            (r"C:\",          (Some((b'C', r"\")),      Some(b'C'), Some(b'C'), C,    Some("c:"),          true,  true,  true,  vec![r"C:\"])),
            (r"c:\Users",     (Some((b'C', r"\Users")), None,       Some(b'C'), C,    Some("c:"),          true,  true,  true,  vec![r"c:\Users"])),
            ("C:",            (Some((b'C', "")),        None,       Some(b'C'), C,    Some("c:"),          false, false, false, vec![r"C:\"])),
            ("c:",            (Some((b'C', "")),        None,       Some(b'C'), C,    Some("c:"),          false, false, false, vec![r"c:\"])),
            ("C:x",           (Some((b'C', "x")),       None,       Some(b'C'), None, Some("c:"),          false, false, false, vec![])),
            ("C:/x",          (Some((b'C', "/x")),      None,       Some(b'C'), None, Some("c:"),          false, false, false, vec![r"C:\x"])),
            (r"\\srv\share",  (None,                    None,       None,       None, Some(r"\\srv\share"), false, true,  true,  vec![r"\\srv\share"])),
            (r"\\srv",        (None,                    None,       None,       None, Some(r"\\srv\"),     false, true,  true,  vec![r"\\srv"])),
            (r"\\?\C:\x",     (None,                    None,       None,       None, Some(r"\\?\c:"),     false, false, true,  vec![])),
            (THIS_PC,         (None,                    None,       None,       None, None,                false, false, false, vec![])),
            ("search-ms:q",   (None,                    None,       None,       None, None,                false, false, false, vec![])),
            ("shell:Downloads", (None,                  None,       None,       None, None,                false, false, false, vec![])),
            (r"1:\",          (None,                    None,       None,       None, None,                false, false, true,  vec![])),
            (r"가:\",         (None,                    None,       None,       None, None,                false, false, false, vec![])),
            ("",              (None,                    None,       None,       None, None,                false, false, false, vec![])),
            ("C",             (None,                    None,       None,       None, None,                false, false, false, vec!["C"])),
        ];
        for (p, want) in table {
            let clip = clip_paths(p, |_| None);
            let vol = vol_key(p);
            let got: Row = (
                drive_letter(p),
                drive_root(p),
                drive_of(p),
                drive_bit(p),
                vol.as_deref(),
                drive_path(p),
                disk_folder(p),
                is_fs(p),
                clip.iter().map(String::as_str).collect(),
            );
            assert_eq!(got, want, "{p:?}");
        }
    }

    #[test]
    fn address_crumbs() {
        let c = |p: &str| crumbs(p).into_iter().map(|(n, g)| format!("{n}={g}")).collect::<Vec<_>>();
        assert_eq!(c("C:\\"), [r"C:=C:\"]);
        assert_eq!(c(r"C:\Users\Public\"), [r"C:=C:\", r"Users=C:\Users", r"Public=C:\Users\Public"]);
        assert_eq!(c(r"\\srv\share\a"), [r"\\srv\share=\\srv\share", r"a=\\srv\share\a"]);
        assert!(crumbs(THIS_PC).is_empty());
        let p = r"D:\x\y y\z";
        assert!(crumbs(p).iter().all(|(_, g)| p.starts_with(g.as_str())));
    }

    #[test]
    fn crumb_fits() {
        let f = |w: &[i32], avail| crumb_fit(w, avail, 4, 20, 16);
        assert_eq!(f(&[30, 40, 50], 500), (0, false, 50));
        assert_eq!(f(&[14, 15, 15], 52), (0, false, 15)); // exactly fits: nothing folded
        assert_eq!(f(&[14, 15, 15], 51), (2, true, 15));
        assert_eq!(f(&[10, 200], 100), (1, false, 100)); // current folder longer than the field
        assert_eq!(f(&[30, 10, 50], 70), (2, false, 50)); // no room left for '…'
        assert_eq!(f(&[30, 10, 50], 78), (2, true, 50));
        assert_eq!(f(&[30, 40], 15), (2, false, 0));
        assert_eq!(f(&[30, 40], 0), (2, false, 0));
        assert_eq!(f(&[], 100), (0, false, 0));
    }

    #[test]
    fn crumb_tail_room() {
        let f = |avail, fs| crumb_fit_tail(&[30, 40], avail, 4, 20, 16, fs);
        assert_eq!(f(16, true), (1, false, 16, false)); // too narrow for the '›': current folder still shown
        assert_eq!(f(19, true), (1, false, 19, false));
        assert_eq!(f(20, true), (1, false, 16, true));
        assert_eq!(f(500, true), (0, false, 40, true));
        assert!(!f(500, false).3); // shell place: never
        assert!(!f(16, false).3);
    }

    #[test]
    fn kid_name_rules() {
        use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
        let (d, h, sy) = (FILE_ATTRIBUTE_DIRECTORY.0, FILE_ATTRIBUTE_HIDDEN.0, FILE_ATTRIBUTE_SYSTEM.0);
        let all = || [("10", d), ("2", d), ("file.txt", FILE_ATTRIBUTE_ARCHIVE.0), ("Secret", d | h), ("Config.Msi", d | h | sy), ("a", d | sy)];
        let names = |show| kid_names(all().into_iter().map(|(n, a)| (n.to_string(), a)), show, KIDS_MAX);
        assert_eq!(names(false), (vec!["2".to_string(), "10".into(), "a".into()], false));
        assert_eq!(names(true), (vec!["2".to_string(), "10".into(), "a".into(), "Secret".into()], false));
        // the '›' menu keeps KIDS_MAX; Alt+PgDn / Alt+PgUp asks for all
        let (v, cut) = kid_names((0..501).map(|k| (format!("f{k}"), d)), false, KIDS_MAX);
        assert_eq!((v.len(), cut, v[0].as_str(), v[499].as_str()), (500, true, "f0", "f499"));
        assert_eq!(kid_names((0..500).map(|k| (format!("f{k}"), d)), false, KIDS_MAX).1, false);
        let (v, cut) = kid_names((0..1200).map(|k| (format!("f{k}"), d)), false, usize::MAX);
        assert_eq!((v.len(), cut, v[733].as_str(), v[1199].as_str()), (1200, false, "f733", "f1199"));
    }

    #[test]
    fn kids_late_results_dropped() {
        let mut j = KidsJob { id: 0, hwnd: 0, dir: String::new(), hidden: false, cap: KIDS_MAX, result: None };
        let a = j.ask(1, r"C:\Users", false, KIDS_MAX);
        assert!(j.publish(a, Ok((vec!["A".into()], false))));
        let b = j.ask(1, r"C:\", false, usize::MAX);
        assert_eq!(j.cap, usize::MAX);
        assert!(!j.publish(a, Ok((vec!["A".into()], false))));
        assert!(j.take(a).is_none() && j.take(b).is_none());
        assert!(j.publish(b, Err(())));
        assert!(j.take(b).is_some() && j.take(b).is_none());
        // A's late WM_KIDS while B waits: not B's owner, so it leaves B alone
        let w = HWND(1 as _);
        let ask = KidsAsk { id: b, hwnd: w, i: 0, path: r"C:\Users\Public".into(), gen: 0, dir: r"C:\".into(), next: None, step: 0 };
        assert!(!ask.owns(a, w) && ask.owns(b, w) && !ask.owns(b, HWND(2 as _)));
        j.cancel();
        assert!(!j.publish(b, Err(())) && j.dir.is_empty());
    }

    #[test]
    fn sibling_steps() {
        let v = |s: &[&str]| s.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let names = v(&["1", "2", "10", "b"]);
        // Explorer's order ('2' before '10'), any case
        assert_eq!(pick_sibling(&names, "2", 1, false), Sibling::Go(2));
        assert_eq!(pick_sibling(&names, "10", -1, false), Sibling::Go(1));
        assert_eq!(pick_sibling(&names, "B", -1, false), Sibling::Go(2));
        // first / last
        assert_eq!(pick_sibling(&names, "1", -1, false), Sibling::First);
        assert_eq!(pick_sibling(&names, "b", 1, false), Sibling::Last);
        // a hidden current folder (not listed) is placed among the rest
        assert_eq!(pick_sibling(&names, "3", 1, false), Sibling::Go(2));
        assert_eq!(pick_sibling(&names, "3", -1, false), Sibling::Go(1));
        assert_eq!(pick_sibling(&names, "0", -1, false), Sibling::First);
        // nothing else there
        assert_eq!(pick_sibling(&[], "a", 1, false), Sibling::Last);
        assert_eq!(pick_sibling(&[], "a", -1, false), Sibling::First);
        // a list cut short: past its end is unknown, not the last
        assert_eq!(pick_sibling(&names, "b", 1, true), Sibling::Unknown);
        assert_eq!(pick_sibling(&names, "c", -1, true), Sibling::Unknown);
        assert_eq!(pick_sibling(&names, "b", -1, true), Sibling::Go(2));
        // more folders than the '›' menu shows: Alt+PgDn / Alt+PgUp lists them all, so every one steps
        let many = (0..1200).map(|k| format!("f{k}")).collect::<Vec<_>>();
        assert_eq!(pick_sibling(&many, "f733", 1, false), Sibling::Go(734));
        assert_eq!(pick_sibling(&many, "f733", -1, false), Sibling::Go(732));
        assert_eq!(pick_sibling(&many, "f1199", 1, false), Sibling::Last);
        assert_eq!(sibling_of(r"C:\Users\Public"), Some((r"C:\Users".into(), "Public".into())));
        assert_eq!(sibling_of(r"C:\Users"), Some((r"C:\".into(), "Users".into())));
        assert_eq!(sibling_of(r"C:\"), None);
        assert_eq!(sibling_of("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), None);
    }

    #[test]
    fn kids_anchor_follows_layout() {
        let r = |l| RECT { left: l, top: 0, right: l + 10, bottom: 20 };
        let kids = |d: &str| Crumb::Kids(d.into(), None);
        let wide = vec![(r(0), "C:".into(), Crumb::Go(r"C:\".into())), (r(10), "›".into(), kids(r"C:\")), (r(20), "Users".into(), Crumb::Here)];
        assert_eq!(kids_anchor(&wide, r"C:\"), Some(r(10)));
        let folded = vec![(r(0), "…".into(), Crumb::More(Vec::new())), (r(30), "›".into(), kids(r"C:\Users")), (r(40), "Users".into(), Crumb::Here)];
        assert_eq!(kids_anchor(&folded, r"C:\"), None);
    }

    #[test]
    fn addr_menu_targets() {
        let here = r"C:\Users\Public";
        let t = |hit: Option<Option<Crumb>>| addr_menu_target(hit.as_ref().map(|c| c.as_ref()), here);
        let dir = |d: &str| Some(AddrMenu::Dir(d.into()));
        // the icon and the pill's empty space (crumb_at's Some(None)), the folder's own crumb, '…': this folder
        assert_eq!(t(Some(None)), Some(AddrMenu::Here));
        assert_eq!(t(Some(Some(Crumb::Here))), Some(AddrMenu::Here));
        assert_eq!(t(Some(Some(Crumb::More(vec![("C:".into(), r"C:\".into())])))), Some(AddrMenu::Here));
        // a parent crumb, a '›' between parents: that folder
        assert_eq!(t(Some(Some(Crumb::Go(r"C:\Users".into())))), dir(r"C:\Users"));
        assert_eq!(t(Some(Some(Crumb::Kids(r"C:\".into(), Some("Users".into()))))), dir(r"C:\"));
        // the '›' after this folder's own crumb is this folder (any case, a trailing slash)
        assert_eq!(t(Some(Some(Crumb::Kids(r"c:\users\public\".into(), None)))), Some(AddrMenu::Here));
        // edit showing or off the pill: the colour menu as before
        assert_eq!(t(None), None);
        // the rows added to a shell menu (the colours: None + six, then Map network drive) stay past the shell's ids and within a menu id
        assert!(SHELL_EXTRA > 0x7fff && ADDR_MAP > SHELL_EXTRA + 6 && ADDR_MAP <= 0xffff);
    }

    #[test]
    fn focus_rings() {
        // list → address → filter → tree → toolbar → list; Shift+F6 the other way
        let walk = |back, tree| (0..5).map(|p| focus_ring(p, back, tree)).collect::<Vec<_>>();
        assert_eq!(walk(false, true), [1, 2, 3, 4, 0]);
        assert_eq!(walk(true, true), [4, 0, 1, 2, 3]);
        // no tree: skipped both ways (the tree's place, its window gone, counts as the filter)
        assert_eq!(walk(false, false), [1, 2, 4, 4, 0]);
        assert_eq!(walk(true, false), [4, 0, 1, 1, 2]);
        // the toolbar's ←/→ wrap at the ends, Home / End go to the ends
        assert_eq!([0, 1, 4].map(|c| toolbar_step(5, c, VK_RIGHT)), [1, 2, 0]);
        assert_eq!([0, 1, 4].map(|c| toolbar_step(5, c, VK_LEFT)), [4, 0, 3]);
        assert_eq!((toolbar_step(5, 3, VK_HOME), toolbar_step(5, 1, VK_END)), (0, 4));
        assert_eq!(toolbar_step(1, 0, VK_RIGHT), 0);
    }

    #[test]
    fn kbd_tip_places() {
        let r = |left, top, right, bottom| RECT { left, top, right, bottom };
        let work = r(0, 0, 1920, 1040);
        // centred under the button, the gap below it
        assert_eq!(kbd_tip_place(r(100, 10, 140, 40), (200, 30), work, 4), (20, 44));
        // at the screen's right end: kept inside, its right edge on the work area's
        assert_eq!(kbd_tip_place(r(1880, 10, 1920, 40), (200, 30), work, 4), (1720, 44));
        // at the left end of a monitor to the right of the primary one: not left of it
        assert_eq!(kbd_tip_place(r(1920, 10, 1960, 40), (200, 30), r(1920, 0, 3840, 1040), 4), (1920, 44));
        // no room below (a window at the bottom of the screen): above the button
        assert_eq!(kbd_tip_place(r(100, 1000, 140, 1030), (200, 30), work, 4), (20, 966));
        // a work area too small either way: its top-left corner, never off it
        assert_eq!(kbd_tip_place(r(10, 10, 50, 40), (300, 60), r(0, 0, 200, 80), 4), (0, 0));
    }

    #[test]
    fn new_panes_open_active_first() {
        // a 16-pane start with pane 5 active: 5 now, the rest in slot order
        let all: Vec<usize> = (0..16).collect();
        let (now, later) = load_order(5, &all);
        assert_eq!(now, vec![5]);
        assert_eq!(later, all.iter().copied().filter(|&i| i != 5).collect::<Vec<_>>());
        // the layout grown from 1 to 4 (pane 0 active, not new): the first new one now
        assert_eq!(load_order(0, &[1, 2, 3]), (vec![1], vec![2, 3]));
        // one new pane, or none: nothing waits
        assert_eq!(load_order(3, &[2]), (vec![2], vec![]));
        assert_eq!(load_order(0, &[]), (vec![], vec![]));
    }

    #[test]
    fn session_switch_keeps_panes_in_place() {
        let has = |n: usize| (0..MAXP).map(|i| i < n).collect::<Vec<_>>();
        let r = |a: &[usize]| a.to_vec();
        let all = |n: usize| (0..n).collect::<Vec<_>>();
        // 1 → 16: pane 0 stays, 15 are made; the active pane 7 (a new one) opens now, the rest in slot order
        let p = session_reuse_plan(&has(1), 16, 7);
        assert_eq!((p.keep, p.gone, p.made.clone()), (r(&[0]), r(&[]), (1..16).collect::<Vec<_>>()));
        assert_eq!((p.now, p.later), (r(&[7]), all(16).into_iter().filter(|&i| i != 7).collect::<Vec<_>>()));
        // 16 → 1: pane 0 stays and opens now, 15 go, none made
        let p = session_reuse_plan(&has(16), 1, 0);
        assert_eq!((p.keep, p.gone, p.made, p.now, p.later), (r(&[0]), (1..16).collect(), r(&[]), r(&[0]), r(&[])));
        // the same count: nothing goes or is made, every pane opens its new folder, the active one first
        let p = session_reuse_plan(&has(4), 4, 2);
        assert_eq!((p.keep, p.gone, p.made, p.now, p.later), (all(4), r(&[]), r(&[]), r(&[2]), r(&[0, 1, 3])));
        // fewer: the slots past the new count go
        let p = session_reuse_plan(&has(6), 4, 3);
        assert_eq!((p.keep, p.gone, p.made, p.now, p.later), (all(4), r(&[4, 5]), r(&[]), r(&[3]), r(&[0, 1, 2])));
        // more, the active pane a new one: it opens first, kept and made panes then in slot order
        let p = session_reuse_plan(&has(2), 4, 3);
        assert_eq!((p.keep, p.gone, p.made, p.now, p.later), (r(&[0, 1]), r(&[]), r(&[2, 3]), r(&[3]), r(&[0, 1, 2])));
        // a slot whose pane couldn't be made last time: made now, the others kept
        let mut gap = has(3);
        gap[1] = false;
        let p = session_reuse_plan(&gap, 3, 0);
        assert_eq!((p.keep, p.gone, p.made), (r(&[0, 2]), r(&[]), r(&[1])));
        // no panes at all (a start before the first layout): every one made, as sync_panes always did
        let p = session_reuse_plan(&has(0), 2, 0);
        assert_eq!((p.keep, p.made, p.now, p.later), (r(&[]), r(&[0, 1]), r(&[0]), r(&[1])));
    }

    #[test]
    fn hidden_tree_keeps_its_width() {
        // hidden, narrow window, column drag: the clamped 536 must not replace 600
        assert_eq!(kept_side(false, 600, 536), 600);
        assert_eq!(kept_side(true, 600, 536), 536); // shown: as before
        let s = Session::parse(&Session { tree: false, side: 600, ..Session::default() }.to_ini());
        assert_eq!((s.tree, s.side), (false, 600));
        assert!(Session::parse("side=300\ndblup=1\n").tree); // older ini: shown
        // a folder name with a line break never turns into keys of its own
        let mut evil = Session::default();
        evil.paths[0] = "C:\\x\nsession=C:\\victim.txt".into();
        evil.recent = vec!["D:\\ok".into(), "\\\\h\\s\np1=\\\\evil\\x".into()];
        let ini = evil.to_ini();
        let back = Session::parse(&ini);
        assert!(back.file.is_empty() && back.paths[0].is_empty() && back.paths[1].is_empty(), "{ini}");
        assert_eq!(back.recent, ["D:\\ok"]);
        // grid starting at pad: the old sidebar splitter is no longer a splitter
        let g = Geo { w: 1000, h: 600, top: 34, bot: 576, pad: 8, gap: 8, side: 240, tree: false, gx: 8, xs: vec![(8, 992)], ys: vec![vec![(34, 576)]], zoom: false };
        assert!((240..264).all(|x| !matches!(hit(&g, x, 100), Some(Hit::Side))));
    }

    #[test]
    fn follow_theme_setting() {
        assert!(!Session::parse("side=300\ndark=1\n").follow); // older ini: off
        let s = Session::parse(&Session { follow: true, ..Session::default() }.to_ini());
        assert!(s.follow);
        assert_eq!(theme_target(false, Some(true), false), None); // not following
        assert_eq!(theme_target(true, None, false), None); // Windows doesn't say
        assert_eq!(theme_target(true, Some(true), true), None); // already there
        assert_eq!(theme_target(true, Some(true), false), Some(true));
        assert_eq!(theme_target(true, Some(false), true), Some(false));
    }

    #[test]
    fn first_run_language() {
        assert!(ui_lang_is_ko(0x0412)); // Korean (Korea)
        assert!(ui_lang_is_ko(0x0812)); // Korean, other sublanguage
        assert!(!ui_lang_is_ko(0x0409)); // English (US)
        assert!(!ui_lang_is_ko(0x0411)); // Japanese
        assert!(!ui_lang_is_ko(0x0809)); // English (UK)
        // an existing grids.ini without a lang= line stays English
        assert!(!Session::parse("side=300\ndark=1\n").ko);
        assert!(!Session::default().ko);
    }

    #[test]
    fn hotkey_setting() {
        assert!(Session::parse("side=300\ndblup=1\n").hotkey); // older ini: on
        assert!(!Session::parse("hotkey=0\n").hotkey);
        for on in [true, false] {
            assert_eq!(Session::parse(&Session { hotkey: on, ..Session::default() }.to_ini()).hotkey, on);
        }
        assert!(hotkey_flip(false, |w| w)); // failed at start, the menu click retries and succeeds
        assert!(!hotkey_flip(false, |_| false)); // retry fails again
        assert!(!hotkey_flip(true, |w| {
            assert!(!w);
            false
        })); // turned off
        // app-wide: no unsaved-layout dot, a loaded session doesn't change it
        let base = Session::default();
        assert!(!layout_differs(&Session { hotkey: false, ..base.clone() }, &base));
        let mut cur = Session::default();
        cur.take_layout(&Session::parse("hotkey=0\n"));
        assert!(cur.hotkey);
    }

    #[test]
    fn bring_here_moves_only_when_elsewhere() {
        let d = GUID::from_u128(0x1111_2222_3333_4444_5555_6666_7777_8888);
        let pinned = GUID::from_u128(0xbb64_d5b7_4de3_4ab2_a87c_db76_01ae_a7dc); // not in Windows' list
        // switched off, already on this desktop (or shown on all), or nothing found: stays
        assert_eq!(desk_target(false, false, Some(d)), None);
        assert_eq!(desk_target(true, true, Some(d)), None);
        assert_eq!(desk_target(true, false, None), None);
        assert_eq!(desk_target(true, false, Some(d)), Some(d));
        // a reference desktop counts only if it is one Windows lists
        assert!(desk_ok(d, &[pinned, d]));
        assert!(!desk_ok(pinned, &[d]));
        assert!(!desk_ok(d, &[]));
        assert!(!desk_ok(GUID::zeroed(), &[GUID::zeroed()]));
        // VirtualDesktopIDs: GUIDs as in memory, back to back; a cut-off tail is dropped
        let mut b = Vec::new();
        for g in [d, pinned] {
            b.extend(g.data1.to_le_bytes());
            b.extend(g.data2.to_le_bytes());
            b.extend(g.data3.to_le_bytes());
            b.extend(g.data4);
        }
        assert_eq!(desk_ids(&b), vec![d, pinned]);
        assert_eq!(desk_ids(&b[..20]), vec![d]);
        assert_eq!(desk_ids(&[]), vec![]);
        assert_eq!(desk_ids(&[0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0x99, 0, 0, 0, 0, 0, 0, 0])[0].data1, 0x5566_7788);
        // the setting: older ini on, saved either way, app-wide (a loaded session keeps it)
        assert!(Session::parse("side=300\n").bring_here);
        assert!(!Session::parse("follow_desktop=0\n").bring_here);
        for on in [true, false] {
            assert_eq!(Session::parse(&Session { bring_here: on, ..Session::default() }.to_ini()).bring_here, on);
        }
        let mut cur = Session::default();
        cur.take_layout(&Session::parse("follow_desktop=0\n"));
        assert!(cur.bring_here);
    }

    #[test]
    fn tree_input_kept_only_for_tree_keys() {
        assert!(tree_input_after(false, true, false)); // arrow in the tree
        assert!(!tree_input_after(true, true, true)); // Ctrl+Tab / F6 in the tree
        assert!(!tree_input_after(true, false, false) && !tree_input_after(false, false, false)); // elsewhere: cleared
    }

    #[test]
    fn tree_input_clicks() {
        assert!(!tree_input_click(true, false, true) && !tree_input_click(true, false, false)); // another pane: cleared
        assert!(tree_input_click(false, true, true)); // left click in the tree
        assert!(tree_input_click(true, true, false) && !tree_input_click(false, true, false)); // right click in the tree: unchanged
    }

    #[test]
    fn sort_keys() {
        let k = |pid| PROPERTYKEY { fmtid: GUID::from_u128(0xB725F130_47EF_101A_A5F1_02608C9EEBAC), pid };
        // the same column on top flips; another column, or no sort, takes the key's first direction
        assert_eq!([sort_next(Some((k(14), -1)), k(14), -1), sort_next(Some((k(14), 1)), k(14), -1)], [1, -1]);
        assert_eq!([sort_next(Some((k(12), -1)), k(10), 1), sort_next(Some((k(12), 1)), k(14), -1)], [1, -1]);
        assert_eq!(sort_next(None, k(12), -1), -1);
        // only the sort half changes: columns and widths stay character for character
        let text = cols_text(&[(k(10), 220), (k(12), 80)], &[(k(12), -1), (k(10), 1)]);
        let new = with_sort(&text, k(14), -1);
        assert_eq!(new.split_once(';').unwrap().0, text.split_once(';').unwrap().0);
        assert_eq!(parse_cols(&new), (vec![(k(10), 220), (k(12), 80)], vec![(k(14), -1)]));
        assert_eq!(parse_cols(&with_sort("", k(10), 1)), (vec![], vec![(k(10), 1)]));
        assert!(with_sort("", k(10), 1).starts_with(';'));
        // name, date modified, size: A→Z, newest, largest first
        assert_eq!(nav::SORT_KEYS.map(|s| s.1), [1, -1, -1]);
    }

    // Ctrl+Shift+K: one column put last or taken out, everything else as it was; the menu's rows and a new one's width.
    #[test]
    fn pick_columns() {
        let k = |pid| PROPERTYKEY { fmtid: GUID::from_u128(0xB725F130_47EF_101A_A5F1_02608C9EEBAC), pid };
        let (name, kind, size, date, made) = (k(10), k(4), k(12), k(14), k(15));
        let text = cols_text(&[(size, 60), (name, 220), (date, 130)], &[(size, -1), (name, 1)]);
        let sort = vec![(size, -1), (name, 1)];
        let more = with_col(&text, made, Some(120));
        assert_eq!(parse_cols(&more), (vec![(size, 60), (name, 220), (date, 130), (made, 120)], sort.clone()));
        assert_eq!(with_col(&more, made, Some(90)), more); // there already: not twice, its width kept
        assert_eq!(with_col(&more, made, None), text);
        assert_eq!(parse_cols(&with_col(&text, size, None)), (vec![(name, 220), (date, 130)], sort)); // the sort stays
        assert_eq!((with_col(&text, name, None), with_col(&text, made, None)), (text.clone(), text.clone()));
        // the rows: shown ones first in their order, each column once, none without a title
        let rows = col_rows(&[size, name, date], |c| if *c == kind { String::new() } else { format!("t{}", c.pid) });
        assert_eq!(rows[..4].iter().map(|r| (r.0, r.2)).collect::<Vec<_>>(), [(size, true), (name, true), (date, true), (made, false)]);
        assert_eq!(rows.len(), MORE_COLS.len()); // the name more, the untitled one less
        assert!(rows.iter().enumerate().all(|(n, r)| r.0 != kind && rows[..n].iter().all(|q| q.0 != r.0)));
        assert_eq!([col_label(0, "R&D"), col_label(8, "x"), col_label(9, "x")], ["&1  R&&D", "&9  x", "\u{2007}  x"]);
        assert_eq!([(0, 96), (39, 96), (150, 96), (5000, 96), (0, 144), (150, 144)].map(|(w, dpi)| new_col_w(w, dpi)), [120, 120, 150, 120, 180, 150]);
    }

    // Ctrl+F8: the menu's rows and ticks, the same one picked again turned round, and what the status line says.
    #[test]
    fn group_keys() {
        let [kind, date, size, name, made] = nav::GROUP_KEYS.map(|g| g.0);
        let ticked = |cur| nav::group_rows(cur, false).iter().map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(nav::group_rows(None, true).iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["&1  유형", "&2  수정한 날짜", "&3  크기", "&4  이름", "&5  만든 날짜", "&0  묶지 않음"]);
        assert_eq!((ticked(Some(size)), ticked(None)), (vec![false, false, true, false, false, false], vec![false, false, false, false, false, true]));
        // grouped from the shell's own menu by a column that isn't here: no tick
        assert!(!ticked(Some(PROPERTYKEY { pid: 99, ..kind })).contains(&true));
        // type and name A→Z, dates and size newest / largest first; the one in use flips, another one starts afresh
        assert_eq!(nav::GROUP_KEYS.map(|g| g.1), [1, -1, -1, 1, -1]);
        assert_eq!([sort_next(Some((date, -1)), date, -1), sort_next(Some((date, 1)), date, -1), sort_next(Some((name, 1)), made, -1)], [1, -1, -1]);
        assert_eq!(nav::group_note(true, 0, false), "유형별로 묶음 · Alt+End 다음 묶음 · Ctrl+F8, 0으로 풀기");
        assert_eq!(nav::group_note(false, 1, true), "Grouped by date modified (reverse order) · Ctrl+F8, 0 to ungroup");
    }

    // Ctrl+Shift+9: pressed again it puts back only the panes still as it left them, else it applies afresh.
    #[test]
    fn view_all_undo() {
        let k = |pid| PROPERTYKEY { fmtid: GUID::from_u128(0xB725F130_47EF_101A_A5F1_02608C9EEBAC), pid };
        let w = |n: usize| HWND(n as _);
        let text = |wide, dir| cols_text(&[(k(10), wide), (k(14), 130)], &[(k(14), dir)]);
        let (details, icons) = ((4, 16), (1, 96));
        let old = cols_text(&[(k(10), 300)], &[(k(10), 1)]);
        let src: PaneLook =(details, Some(text(220, -1)));
        // pane 2 on a disk, pane 3 on This PC (its view only)
        let did = ViewAll { src: (w(1), src.clone()), panes: vec![(w(2), (icons, Some(old.clone())), src.clone()), (w(3), (icons, None), (details, None))] };
        let undo = |h, now: &PaneLook, live: &[_]| view_undo(Some(&did), h, now, live);
        let (two, three) = ((1, w(2), details, text(221, -1)), (2, w(3), details, old.clone()));
        let (back2, back3) = ((1, (icons, Some(old.clone()))), (2, (icons, None)));
        // a width that settled a pixel off is no change; a pane that swapped places is found by its window
        assert_eq!(undo(w(1), &src, &[two.clone(), three.clone()]), [back2.clone(), back3.clone()]);
        assert_eq!(undo(w(1), &(details, Some(text(90, -1))), &[(5, two.1, two.2, two.3.clone())]), [(5, back2.1)]);
        // sorted or viewed otherwise since: that pane stays; a closed one is passed over; none left: afresh
        assert_eq!(undo(w(1), &src, &[(1, w(2), details, text(220, 1)), three.clone()]), [back3]);
        assert_eq!(undo(w(1), &src, &[(1, w(2), icons, text(220, -1))]), []);
        // another pane, or this one changed since (view, sort, off the disk), or nothing done yet: afresh
        assert_eq!(undo(w(2), &src, &[two.clone(), three.clone()]), []);
        for now in [(icons, src.1.clone()), (details, Some(text(220, 1))), (details, None)] {
            assert_eq!(undo(w(1), &now, &[two.clone(), three.clone()]), []);
        }
        assert_eq!(view_undo(None, w(1), &src, &[two]), []);
        // the icon size tells large from medium icons, and nothing in the other views
        assert!(!same_look(&((1, 96), None), &((1, 48), None)) && same_look(&((4, 16), None), &((4, 0), None)));
    }

    #[test]
    fn view_all_notes() {
        assert_eq!(view_all_note(true, false, 5, 0, true), "다른 패널 5개를 이 패널처럼 맞춤 (보기·열·정렬) · Ctrl+Shift+9로 되돌리기");
        assert_eq!(view_all_note(false, false, 1, 2, false), "1 other pane set like this one (view) · 2 couldn't change · Ctrl+Shift+9 to undo");
        assert_eq!(view_all_note(true, true, 3, 1, false), "패널 3개를 원래 보기로 되돌림 · 1개는 못 바꿈");
        assert_eq!(view_all_note(false, true, 2, 0, false), "2 panes back to the view before");
        assert!(view_all_note(true, false, 0, 0, false).starts_with("패널이 하나뿐") && view_all_note(false, false, 0, 0, false).starts_with("Only one pane"));
        assert!(view_all_note(true, false, 0, 2, false).contains("2개") && view_all_note(false, false, 0, 2, false).contains("(2)"));
    }

    #[test]
    fn columns() {
        let k = |pid| PROPERTYKEY { fmtid: GUID::from_u128(0xB725F130_47EF_101A_A5F1_02608C9EEBAC), pid };
        let text = cols_text(&[(k(10), 220), (k(12), 80)], &[(k(12), -1)]);
        assert_eq!(parse_cols(&text), (vec![(k(10), 220), (k(12), 80)], vec![(k(12), -1)]));
        assert_eq!(parse_cols("junk;"), (vec![], vec![]));
        // kept in the session; a change counts wherever the pane is (columns are a pane setting)
        let mut base = Session { paths: vec![r"C:\a".into(); MAXP], ..Default::default() };
        base.cols[0] = text.clone();
        let base = Session::parse(&base.to_ini());
        assert_eq!(base.cols[0], text);
        let mut cur = base.clone();
        cur.cols[0] = cols_text(&[(k(12), 80), (k(10), 220)], &[(k(12), -1)]);
        assert!(layout_differs(&cur, &base));
        cur.paths[0] = r"C:\b".into();
        assert!(layout_differs(&cur, &base));
        assert!(is_fs(r"C:\") && is_fs(r"\\srv\share") && !is_fs("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"));
        let titles = [r"C:\Users\x\Downloads", "", r"C:\"].map(window_title);
        assert_eq!(titles, ["Downloads - Grids", "Grids", "C: - Grids"]);
        // "Users - Grids" is what the runner's double-click-for-parent test waits for
        let titles = [r"C:\Users", r"C:\Users\", r"C:\Users\Public", r"\\srv\share"].map(window_title);
        assert_eq!(titles, ["Users - Grids", "Users - Grids", "Public - Grids", "share - Grids"]);
    }

    #[test]
    fn dblclick_up() {
        let c = |time, x, y| Click { win: 7, gen: 1, time, x, y };
        let next = |prev, now, bg| next_click(prev, now, bg, 500, 4, 4);
        // background, then background in time and box: up, and the pair is consumed
        let (rec, up) = next(None, c(100, 10, 10), true);
        assert!(rec == Some(c(100, 10, 10)) && !up);
        let (rec, up) = next(rec, c(400, 12, 8), true);
        assert!(rec.is_none() && up);
        assert!(!next(rec, c(450, 12, 8), true).1); // third click
        // first press on an item: the next one only records
        let (rec, up) = next(None, c(100, 10, 10), false);
        assert!(rec.is_none() && !up);
        assert!(!next(rec, c(200, 10, 10), true).1);
        // out of time, x, y
        let p = Some(c(100, 10, 10));
        assert!(!next(p, c(601, 10, 10), true).1);
        assert!(!next(p, c(200, 13, 10), true).1);
        assert!(!next(p, c(200, 10, 7), true).1);
        // MSG.time wraps
        assert!(next(Some(c(u32::MAX - 10, 10, 10)), c(20, 10, 10), true).1);
        // a navigation between the clicks
        assert!(!next(p, Click { gen: 2, ..c(200, 10, 10) }, true).1);

        assert!(bg_role(33, 917, 917) && bg_role(34, 19, 917));
        assert!([20, 43, 25, 3, 62, 64, 21, 44].iter().all(|&r| !bg_role(r, 917, 917)));
        assert!(!bg_role(33, 25, 917)); // the column header bar (its dividers and gaps)
        assert!(bg_role(33, 0, 917)); // a list of unknown height is not taken for the header bar
        // client, pane, static text (what else Windows may call the space under the rows): background
        assert!([10, 16, 41].iter().all(|&r| bg_role(r, 917, 917)));

        // one generation per pane: another pane opening a folder keeps the pair, this pane's own move drops it
        let p = Some(Click { gen: pane_gen(3), ..c(100, 10, 10) });
        bump_pane(5);
        bump_pane(MAXP); // out of range: nothing
        assert!(next(p, Click { gen: pane_gen(3), ..c(200, 10, 10) }, true).1);
        bump_pane(3);
        assert!(!next(p, Click { gen: pane_gen(3), ..c(200, 10, 10) }, true).1);
        // ... and after the press: nothing selected, same view, this pane not moved
        let g0 = pane_gen(6);
        bump_pane(7);
        assert!(confirm((g0, 9), || (Some(9), Some(0)), || pane_gen(6)));
        assert!(!confirm((g0, 9), || { bump_pane(6); (Some(9), Some(0)) }, || pane_gen(6)));

        // a navigation during the probe voids it; g0 is the value before
        let g = Cell::new(5);
        assert_eq!(bg_probe(|| g.get(), || { g.set(6); true }), (5, false));
        assert_eq!(bg_probe(|| g.get(), || true), (6, true));

        // the generation is read after the queries (sol regression)
        let g = Cell::new(5);
        assert!(!confirm((5, 9), || { g.set(6); (Some(9), Some(0)) }, || g.get()));
        let g = || 5;
        assert!(!confirm((5, 9), || (Some(8), Some(0)), g));
        assert!(!confirm((5, 9), || (Some(9), Some(1)), g));
        assert!(!confirm((5, 9), || (Some(9), None), g));
        assert!(!confirm((5, 9), || (None, Some(0)), g));
        assert!(confirm((5, 9), || (Some(9), Some(0)), g));
    }

    // press_hook → WM_DBL_PRESS → TIMER_DBLUP, in that order: the hook pairs the presses wherever they are handled,
    // the timer waits for the button and has the last word
    #[test]
    fn dblclick_up_order() {
        let ms = Duration::from_millis;
        // what the hook does with a press, whichever loop takes it off the queue
        let hook = |rec: &mut Option<Click>, c: Click, plain: bool| {
            let (next, up) = next_click(*rec, c, plain, 500, 4, 4);
            *rec = next;
            up
        };
        let g0 = pane_gen(9);
        let c = |time| Click { win: 7, gen: pane_gen(9), time, x: 10, y: 10 };
        // the second press handled inside the list's own loop (no main loop turn between): still a pair
        let mut rec = None;
        assert!(!hook(&mut rec, c(100), true));
        assert!(hook(&mut rec, c(180), true));
        // the third press starts over: no second trip up
        assert!(!hook(&mut rec, c(260), true));
        // Ctrl / Shift or a press outside the list breaks the pair
        let mut rec = None;
        assert!(!hook(&mut rec, c(100), true));
        assert!(!hook(&mut rec, c(180), false));
        assert!(rec.is_none());
        // the timer: button still down waits (a person lets go 50-100 ms later), let go judges
        assert_eq!(dbl_step(g0, pane_gen(9), true, ms(10)), DblStep::Wait);
        assert_eq!(dbl_step(g0, pane_gen(9), true, ms(90)), DblStep::Wait);
        assert_eq!(dbl_step(g0, pane_gen(9), false, ms(100)), DblStep::Judge);
        // held too long (a drag): dropped
        assert_eq!(dbl_step(g0, pane_gen(9), true, DBL_HOLD_MAX), DblStep::Drop);
        // another pane moving keeps it; this pane moving before the timer (a name's double-click opened it, the
        // pane closed or swapped) drops it, held or not
        bump_pane(10);
        assert_eq!(dbl_step(g0, pane_gen(9), false, ms(20)), DblStep::Judge);
        bump_pane(9);
        assert_eq!(dbl_step(g0, pane_gen(9), false, ms(20)), DblStep::Drop);
        assert_eq!(dbl_step(g0, pane_gen(9), true, ms(20)), DblStep::Drop);
        // let go where it was pressed (4 × 4 box: ±2 px) judges; dragged out of the box (a marquee) does not
        assert!(in_dbl_box(10, 10, 12, 8, 4, 4));
        assert!(!in_dbl_box(10, 10, 13, 10, 4, 4));
        assert!(!in_dbl_box(10, 10, 10, 40, 4, 4));
    }

    #[test]
    fn addr() {
        let x = r"C:\Program Files\x.exe";
        assert_eq!(addr_parts("cmd"), Some((Some("cmd"), Some(("cmd", "")))));
        assert_eq!(addr_parts("powershell -NoExit").unwrap().1, Some(("powershell", "-NoExit")));
        assert_eq!(addr_parts(r#""C:\Program Files\x.exe" -a"#), Some((None, Some((x, "-a")))));
        assert_eq!(addr_parts(r#""C:\Program Files\x.exe""#), Some((Some(x), Some((x, "")))));
        assert_eq!(addr_parts(r#""C:\Windows\notepad.exe"#), None);
        assert_eq!(addr_parts(r"C:\Program Files\x.exe -a").unwrap().1, None);
        assert_eq!(addr_parts(r#"cmd /k "echo hi""#), Some((None, Some(("cmd", r#"/k "echo hi""#)))));
        assert_eq!(addr_parts(r#""a"b"#), Some((None, None)));
        assert!(is_rel("..") && is_rel(r"sub\x"));
        assert!(!is_rel(r"C:\") && !is_rel(r"\\srv\s") && !is_rel("shell:Downloads") && !is_rel("::{GUID}"));
    }

    #[test]
    fn addr_program_lookup() {
        let exts = path_exts(".COM;.EXE;.BAT;.CMD");
        assert_eq!(path_exts(""), exts);
        assert_eq!(path_exts(" .exe ; ;x;.BAT"), [".exe", ".BAT"]);
        // relative entries (. too) and repeats are left out; System32 and Windows come first
        let dirs = prog_dirs(r"C:\Windows\", r#"C:\Tools;.;bin;"C:\Program Files\Git\cmd\";c:\windows\system32;;"#);
        assert_eq!(dirs, [r"C:\Windows\System32", r"C:\Windows", r"C:\Tools", r"C:\Program Files\Git\cmd"]);
        let files = [r"C:\Windows\System32\cmd.exe", r"C:\Tools\code.cmd", r"C:\Windows\notepad.exe"];
        // the file system ignores case (PATHEXT gives .EXE, the file is cmd.exe)
        let is_file = |p: &Path| files.iter().any(|f| f.eq_ignore_ascii_case(&p.to_string_lossy()));
        let found = |p: &str| find_prog(p, &dirs, &exts, is_file).map(|f| f.to_ascii_lowercase());
        for (typed, file) in [("cmd", files[0]), ("cmd.exe", files[0]), ("code", files[1]), ("notepad", files[2])] {
            assert_eq!(found(typed), Some(file.to_ascii_lowercase()), "{typed}");
        }
        assert_eq!(found("chrome"), None);
        assert_eq!(find_prog(".exe", &dirs, &exts, |_| false), None);
    }

    // Ctrl+Enter in the address bar: the typed arguments, then each selected path quoted so Windows reads it back
    // whole (spaces, a trailing \, a folder); nothing selected, too many, too long or a % for a batch file: not run.
    #[test]
    fn run_sel_args() {
        let v = |ps: &[&str]| ps.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        let code = r"C:\Tools\code.cmd";
        let vlc = r"C:\Program Files\VideoLAN\VLC\vlc.exe";
        let table: [(&str, &str, Vec<String>, std::result::Result<&str, Fail>); 7] = [
            (code, "", v(&[r"C:\a.rs"]), Ok(r#""C:\a.rs""#)),
            (vlc, " --fullscreen ", v(&[r"D:\My Videos\a b.mp4", r"D:\x.mkv"]), Ok(r#"--fullscreen "D:\My Videos\a b.mp4" "D:\x.mkv""#)),
            (r"C:\7z\7z.exe", r#"a "묶음 1.7z""#, v(&[r"C:\사진\", r"E:\"]), Ok(r#"a "묶음 1.7z" "C:\사진\\" "E:\\""#)),
            (vlc, "", v(&[]), Err(Fail::RunSelNone)),
            (code, "", v(&[r"C:\100%\a.txt"]), Err(Fail::RunSelPercent)),
            (vlc, "", v(&[r"C:\100%\a.txt"]), Ok(r#""C:\100%\a.txt""#)),
            ("chrome", "", v(&[r"C:\a.html"]), Ok(r#""C:\a.html""#)),
        ];
        for (prog, typed, paths, want) in table {
            assert_eq!(sel_args(prog, typed, &paths).as_deref().map_err(|k| *k), want, "{prog} {typed} {paths:?}");
        }
        // every path comes back as one argument, as a program's command line parser reads it
        let paths = v(&[r"C:\a b\", r"D:\x  y.txt", r"\\srv\share\c d"]);
        let args = sel_args(vlc, "", &paths).unwrap();
        let mut back = Vec::new();
        let (mut cur, mut inq, mut bs) = (String::new(), false, 0);
        for c in args.chars() {
            match c {
                '\\' => bs += 1,
                '"' => {
                    cur.push_str(&"\\".repeat(bs / 2));
                    if bs % 2 == 1 { cur.push('"') } else { inq = !inq }
                    bs = 0;
                }
                ' ' if !inq => {
                    cur.push_str(&"\\".repeat(bs));
                    bs = 0;
                    if !cur.is_empty() {
                        back.push(std::mem::take(&mut cur));
                    }
                }
                _ => {
                    cur.push_str(&"\\".repeat(bs));
                    bs = 0;
                    cur.push(c);
                }
            }
        }
        cur.push_str(&"\\".repeat(bs));
        back.push(cur);
        assert_eq!(back, paths);
        // the count and the length: 500 short files go, 501 don't; a batch file's line stops near cmd's 8,191
        let many = |n: usize, len: usize| (0..n).map(|k| format!(r"C:\{k:0len$}")).collect::<Vec<_>>();
        assert!(sel_args(vlc, "", &many(RUN_SEL_MAX, 8)).is_ok());
        assert_eq!(sel_args(vlc, "", &many(RUN_SEL_MAX + 1, 8)), Err(Fail::RunSelTooMany));
        assert_eq!(sel_args(vlc, "", &many(200, 200)), Err(Fail::RunSelTooLong));
        assert!(sel_args(vlc, "", &many(100, 200)).is_ok());
        assert_eq!(sel_args(code, "", &many(100, 100)), Err(Fail::RunSelTooLong));
        assert!(sel_args(code, "", &many(50, 100)).is_ok());
        assert_eq!(sel_args(r"C:\x\RUN.BAT", "", &many(100, 100)), Err(Fail::RunSelTooLong));
        // programs and scripts take arguments; a document's program would drop them
        let exts = path_exts(".COM;.EXE;.BAT;.CMD;.VBS;.PS1");
        for (file, takes) in [(vlc, true), (code, true), (r"C:\s\x.vbs", true), (r"C:\d\report.pdf", false), (r"C:\d.v2\readme", false), ("chrome", false), (r"C:\d\.exe", false)] {
            assert_eq!(takes_args(file, &exts), takes, "{file}");
        }
        assert_eq!(run_sel_note("code", 3, 0, true), "code에 3개 넘김");
        assert_eq!(run_sel_note("code", 3, 2, true), "code에 3개 넘김 · 가상 항목 2개 제외");
        assert_eq!(run_sel_note("vlc", 1, 1, false), "Handed 1 item to vlc · 1 virtual item left out");
        assert_eq!(run_sel_note("vlc", 2, 0, false), "Handed 2 items to vlc");
    }

    // Ctrl+Shift+Enter's shells are told the folder in their own quoting: the folder comes back whole (spaces in a
    // row, a trailing \, & % ' ’ $ ;) and nothing in it gets out of the quotes to run as a command.
    #[test]
    fn elevated_shell_args() {
        let ps = |d: &str| format!("-NoExit -Command \"Set-Location -LiteralPath '{d}'\"");
        let table = [
            ("cmd", r"C:\Users\Public", r#"/k pushd "C:\Users\Public""#.to_string()),
            (r"C:\Windows\System32\cmd.exe", r"D:\", r#"/k pushd "D:\""#.to_string()),
            ("cmd.exe", r"\\srv\share\a b", r#"/k pushd "\\srv\share\a b""#.to_string()),
            ("CMD", r"C:\R&D %PATH% ^x", r#"/k pushd "C:\R&D %PATH% ^x""#.to_string()),
            ("powershell", r"C:\a  b", ps(r"C:\a  b")),
            (r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", r"D:\", ps(r"D:\")),
            ("powershell", r"C:\it's", ps(r"C:\it''s")),
            ("powershell", "C:\\it\u{2019}s \u{2018}x\u{201A}\u{201B}", ps("C:\\it\u{2019}\u{2019}s \u{2018}\u{2018}x\u{201A}\u{201A}\u{201B}\u{201B}")),
            ("powershell", r"C:\$env;`x", ps(r"C:\$env;`x")),
            ("pwsh", r"C:\Program Files\", r#"-NoExit -WorkingDirectory "C:\Program Files\\""#.to_string()),
            ("wt", r"D:\", r#"-d "D:\\""#.to_string()),
            (r"C:\Users\u\AppData\Local\Microsoft\WindowsApps\wt.exe", r"C:\a b;c", r#"-d "C:\a b\;c""#.to_string()),
        ];
        for (prog, dir, want) in table {
            assert_eq!(elevated_args(prog, "", Some(dir)), want, "{prog} {dir}");
        }
        // cmd: the folder is all there is between the only two quotes
        for d in [r"C:\a&b", r"C:\x ^& y\", r"C:\%a%\!b!"] {
            let a = elevated_args("cmd", "", Some(d));
            assert_eq!((a.matches('"').count(), a.split('"').nth(1)), (2, Some(d)), "{a}");
        }
        // PowerShell: no lone quote mark inside the literal, and un-doubling gives the folder back
        let q = |c: char| matches!(c, '\'' | '\u{2018}'..='\u{201B}');
        for d in ["C:\\'; calc; '", "C:\\\u{2019}; calc #", r"C:\''"] {
            let a = elevated_args("powershell", "", Some(d));
            let lit = a.strip_prefix("-NoExit -Command \"Set-Location -LiteralPath '").and_then(|r| r.strip_suffix("'\"")).unwrap();
            let cs: Vec<char> = lit.chars().collect();
            let (mut back, mut k) = (String::new(), 0);
            while k < cs.len() {
                if q(cs[k]) {
                    assert_eq!(cs.get(k + 1), Some(&cs[k]), "{a}");
                    k += 1;
                }
                back.push(cs[k]);
                k += 1;
            }
            assert_eq!(back, d);
        }
        // arguments typed, another program, or no folder (a shell place): as typed
        assert_eq!(elevated_args("cmd", "/k ver", Some(r"C:\x")), "/k ver");
        assert_eq!(elevated_args("wt", "-p Ubuntu", Some(r"C:\x")), "-p Ubuntu");
        assert_eq!(elevated_args("notepad", "", Some(r"C:\x")), "");
        assert_eq!(elevated_args("regedit.exe", "", Some(r"C:\x")), "");
        assert_eq!(elevated_args("cmd", "", None), "");
        assert_eq!(elevated_args("powershell", "  ", Some(r"C:\x")), ps(r"C:\x"));
    }

    // "Star on GitHub" runs gh by full path from System32, Windows or PATH's absolute folders: never one next to
    // Grids or in a relative PATH entry, and nothing (the page opens) when there is none.
    #[test]
    fn gh_by_full_path() {
        let path = r#".;bin;"C:\Program Files\GitHub CLI\";C:\Other"#;
        let files = [r"C:\Program Files\GitHub CLI\gh.exe", r"C:\Other\gh.exe", r"bin\gh.exe", r".\gh.exe", r"C:\Tools\gh.cmd"];
        let is_file = |p: &Path| files.iter().any(|f| f.eq_ignore_ascii_case(&p.to_string_lossy()));
        assert_eq!(gh_path(r"C:\Windows", path, is_file).as_deref(), Some(files[0]));
        assert_eq!(gh_path(r"C:\Windows", r".;bin;C:\Tools", is_file), None);
        assert_eq!(gh_path(r"C:\Windows", "", |_| false), None);
    }

    // Repro: a bare command typed in the address bar must never run a same-named file planted in the pane's folder.
    // A cmd.bat that leaves hit.txt sits in the folder; the address bar's launch of "cmd /c exit" there must not run it.
    #[test]
    fn addr_command_ignores_planted_file() {
        use windows::Win32::System::Threading::WaitForSingleObject;
        let d = std::env::temp_dir().join(format!("grids-plant-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("cmd.bat"), "@echo planted> \"%~dp0hit.txt\"\r\n").unwrap();
        let dir = HSTRING::from(d.as_os_str());
        let (prog, args) = (HSTRING::from(addr_program("cmd", Some(&d.to_string_lossy())).unwrap()), HSTRING::from("/c exit"));
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOCLOSEPROCESS,
            lpFile: PCWSTR(prog.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            lpDirectory: PCWSTR(dir.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        unsafe {
            ShellExecuteExW(&mut sei).unwrap();
            if !sei.hProcess.is_invalid() {
                WaitForSingleObject(sei.hProcess, 10_000);
                _ = CloseHandle(sei.hProcess);
            }
        }
        let hit = d.join("hit.txt").exists();
        _ = std::fs::remove_dir_all(&d);
        assert!(!hit, "the planted cmd.bat in the pane's folder ran");
    }

    #[test]
    fn shell_ops_outlive_window() {
        // restart / sign-out: refused only while a copy of ours runs (ours, or the shell's progress window in this process)
        assert!(!block_shutdown(0, false));
        assert!(block_shutdown(1, false));
        assert!(block_shutdown(0, true));
        // after the window: wait while a shell thread holds a reference, unless no window of ours showed for 30 s
        assert!(keep_waiting(1, Duration::ZERO));
        assert!(keep_waiting(1, Duration::from_secs(29)));
        assert!(!keep_waiting(1, Duration::from_secs(30)));
        assert!(!keep_waiting(0, Duration::ZERO));
        assert!(!keep_waiting(-1, Duration::ZERO));

        // the real thing: a shell thread made with CTF_PROCESS_REF (as the copy engine's are) holds the count up
        // while it runs, and wait_shell_ops returns once it ends, with nothing left
        unsafe extern "system" fn work(p: *mut std::ffi::c_void) -> u32 {
            WaitForSingleObject(HANDLE(p), 10_000);
            0
        }
        unsafe {
            _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let held = hold_shell_refs().expect("SHCreateThreadRef");
            let base = SHELL_REFS.load(Ordering::SeqCst);
            assert!(base >= 1, "{base}");
            let go = CreateEventW(None, true, false, None).unwrap();
            SHCreateThread(Some(work), Some(go.0 as *const _), CTF_PROCESS_REF as u32, None).unwrap();
            let t = Instant::now();
            while SHELL_REFS.load(Ordering::SeqCst) <= base && t.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(SHELL_REFS.load(Ordering::SeqCst) > base, "the shell thread took no reference");
            _ = SetEvent(go);
            let t = Instant::now();
            wait_shell_ops(Some(held));
            assert_eq!(SHELL_REFS.load(Ordering::SeqCst), 0);
            assert!(t.elapsed() < Duration::from_secs(10), "waited out the give-up instead: {:?}", t.elapsed());
            _ = CloseHandle(go);
            CoUninitialize();
        }
    }

    #[test]
    fn no_idle_sleep_while_copying() {
        // the same rule as a refused restart: a copy of ours, or the shell's progress window
        assert!(!block_shutdown(0, false));
        assert!(block_shutdown(2, false));
        assert!(block_shutdown(0, true));
        // the progress window is only looked for while the shell holds a reference beyond ours
        assert!(!shell_op_maybe(1, 1));
        assert!(shell_op_maybe(2, 1));
        assert!(!shell_op_maybe(5, i32::MAX)); // hold_shell_refs failed: never
        // the status line says so only when the request is really set, in both languages
        assert_eq!(copy_note(false, false, 0), "Copying / moving…");
        assert_eq!(copy_note(true, false, 0), "복사·이동 중…");
        assert!(copy_note(false, true, 0).starts_with(&copy_note(false, false, 0)) && copy_note(false, true, 0).ends_with("sleep held off"));
        assert!(copy_note(true, true, 0).starts_with(&copy_note(true, false, 0)) && copy_note(true, true, 0).ends_with("절전 안 함"));
        // copies waiting their turn for a disk are counted, before the sleep part
        assert_eq!(copy_note(false, true, 2), "Copying / moving… · 2 waiting · sleep held off");
        assert_eq!(copy_note(true, false, 1), "복사·이동 중… · 대기 1개");
        // Set / Clear only on a change, in pairs; the guard counts a run while it lives
        unsafe {
            stay_awake(true);
            assert!(AWAKE.load(Ordering::Relaxed), "PowerSetRequest failed");
            stay_awake(true);
            stay_awake(false);
            assert!(!AWAKE.load(Ordering::Relaxed));
            stay_awake(false);
        }
        let before = COPY_RUNS.load(Ordering::Relaxed);
        {
            let _run = CopyRun::new();
            assert_eq!(COPY_RUNS.load(Ordering::Relaxed), before + 1);
        }
        assert_eq!(COPY_RUNS.load(Ordering::Relaxed), before);
    }

    // A copy to a FAT32 drive (fat_check): FAT32 alone is capped, at 4 GiB − 1; what the drive holds already and
    // shell places aren't looked through; picked files over the cap are left out, those in folders only named;
    // the English and Korean texts carry the same numbers.
    #[test]
    fn fat32_too_big() {
        assert_eq!(FAT32_MAX, 4 * 1024 * 1024 * 1024 - 1);
        assert_eq!(fs_file_cap("FAT32"), Some(FAT32_MAX));
        assert_eq!(fs_file_cap("fat32"), Some(FAT32_MAX));
        for fs in ["exFAT", "NTFS", "ReFS", "FAT", "CDFS", "UDF", ""] {
            assert_eq!(fs_file_cap(fs), None, "{fs}");
        }
        assert!(!over_cap(FAT32_MAX, FAT32_MAX)); // 4 GiB − 1 fits
        assert!(over_cap(FAT32_MAX + 1, FAT32_MAX)); // 4 GiB doesn't
        let v = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // looked through: not the FAT32 drive's own items (a move there is a rename), not shell places
        let srcs = v(&[r"E:\a", r"e:\b", r"C:\x", r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", r"\\nas\s\f"]);
        let look = |dst: &str, root: &str| fat_look(&srcs, dst, root).into_iter().cloned().collect::<Vec<_>>();
        assert_eq!(look(r"E:\USB", r"E:\"), v(&[r"C:\x", r"\\nas\s\f"]));
        // a FAT32 volume in a folder of C: is not C: itself
        assert_eq!(look(r"C:\mnt\usb\x", r"C:\mnt\usb\"), v(&[r"E:\a", r"e:\b", r"C:\x", r"\\nas\s\f"]));
        let big = |p: &str, size: u64, top: bool| TooBig { path: p.to_string(), size, top };
        let srcs = v(&[r"C:\v\movie.mkv", r"C:\v\notes.txt", r"C:\v\Season"]);
        let found = [big(r"C:\v\movie.mkv", 6_657_199_308, true), big(r"C:\v\Season\ep1.mkv", 5 << 30, false)];
        let digits = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>();
        for mv in [false, true] {
            // nothing over: as before, even when only partly checked
            assert_eq!(fat_plan(false, mv, &srcs, &[], true, "E:", "FAT32"), FatPlan::Go);
            let ask = |ko: bool, big: &[TooBig], partial: bool| match fat_plan(ko, mv, &srcs, big, partial, "E:", "FAT32") {
                FatPlan::Ask(text, rest) => (text, rest),
                p => panic!("{p:?}"),
            };
            let (en, rest) = ask(false, &found, true);
            let (ko, rest_ko) = ask(true, &found, true);
            assert_eq!(rest, v(&[r"C:\v\notes.txt", r"C:\v\Season"])); // the picked one left out, the folder kept
            assert_eq!(rest, rest_ko);
            for t in [&en, &ko] {
                assert!(t.contains("E: (FAT32)") && t.contains("movie.mkv (6.2 GB)") && t.contains("exFAT") && t.contains("NTFS"), "{t}");
            }
            assert!(en.contains(if mv { "Move the rest without this file?" } else { "Copy the rest without this file?" }), "{en}");
            assert!(ko.contains(if mv { "이 파일을 빼고 나머지를 이동할까요?" } else { "이 파일을 빼고 나머지를 복사할까요?" }), "{ko}");
            assert!(en.contains("and 1 more") && en.contains("Files inside folders (1)") && en.contains("only part"), "{en}");
            assert!(ko.contains("외 1개") && ko.contains("폴더 안 파일 1개") && ko.contains("일부만"), "{ko}");
            assert_eq!(digits(&en), digits(&ko), "{en}\n{ko}");
            // only files inside folders: nothing to leave out, asked whether to go on anyway
            let (en, rest) = ask(false, &found[1..], false);
            let (ko, _) = ask(true, &found[1..], false);
            assert_eq!(rest, srcs);
            assert!(en.contains(if mv { "Move anyway?" } else { "Copy anyway?" }) && !en.contains("only part"), "{en}");
            assert!(ko.contains(if mv { "그래도 이동할까요?" } else { "그래도 복사할까요?" }), "{ko}");
            assert_eq!(digits(&en), digits(&ko), "{en}\n{ko}");
            // two picked files over the cap
            let two = [found[0].clone(), big(r"C:\v\notes.txt", 1 << 33, true)];
            let ((en, rest), (ko, _)) = (ask(false, &two, false), ask(true, &two, false));
            assert_eq!(rest, v(&[r"C:\v\Season"]));
            assert!(en.contains("without these 2 files?") && ko.contains("이 파일 2개를 빼고"), "{en}\n{ko}");
            assert_eq!(digits(&en), digits(&ko), "{en}\n{ko}");
            // every item picked is such a file: nothing starts, the status line says why
            let one = v(&[r"C:\v\movie.mkv"]);
            let none = |ko: bool| match fat_plan(ko, mv, &one, &found[..1], false, "E:", "FAT32") {
                FatPlan::NoneLeft(t) => t,
                p => panic!("{p:?}"),
            };
            let (en, ko) = (none(false), none(true));
            assert!(en.starts_with(if mv { "Nothing moved: E: (FAT32)" } else { "Nothing copied: E: (FAT32)" }), "{en}");
            assert!(ko.starts_with(if mv { "이동하지 않음: E: (FAT32)" } else { "복사하지 않음: E: (FAT32)" }), "{ko}");
            assert_eq!(digits(&en), digits(&ko), "{en}\n{ko}");
        }
    }

    // Copies to one disk wait their turn (queue_copies): the key is the drive or share written to, a move within
    // one volume (a rename) never waits, and only one asked for earlier with the same key holds a copy up.
    #[test]
    fn copy_queue() {
        let v = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let key = |srcs: &[&str], dst: &str, mv: bool| queue_key(&v(srcs), dst, mv);
        // the target's drive or share, lower case
        assert_eq!(key(&[r"C:\a"], r"E:\Photos", false).as_deref(), Some("e:"));
        assert_eq!(key(&[r"C:\a"], r"\\NAS\Share\Photos", false).as_deref(), Some(r"\\nas\share"));
        assert_eq!(key(&[r"C:\a"], r"\\nas\share", false), key(&[r"D:\b"], r"\\Nas\SHARE\x", false)); // UNC case
        // a move on one volume is a rename: no wait; across volumes, or a copy, it waits like any other
        assert_eq!(key(&[r"E:\a", r"e:\b"], r"E:\x", true), None);
        assert_eq!(key(&[r"E:\a", r"C:\b"], r"E:\x", true).as_deref(), Some("e:"));
        assert_eq!(key(&[r"E:\a"], r"E:\x", false).as_deref(), Some("e:"));
        assert_eq!(key(&[r"C:\a"], THIS_PC, false), None); // not a drive or share
        // only the target counts: the same source to another disk runs alongside
        let line = |ks: &[&str]| ks.iter().enumerate().map(|(k, s)| Queued { id: k as u64, key: s.to_string(), started: false, label: String::new() }).collect::<Vec<_>>();
        assert!(must_wait(&line(&["e:"]), "e:"));
        assert!(!must_wait(&line(&["d:"]), "e:"));
        assert!(!must_wait(&line(&[]), "e:"));
        assert!(must_wait(&line(&["d:", r"\\nas\share"]), r"\\nas\share"));
        // waiting: each one behind another to its disk; none with the switch off
        let l = line(&["e:", "d:", "e:", "e:", "f:"]);
        assert_eq!(queued_in(&l, true), 2);
        assert_eq!(queued_in(&l, false), 0);
        assert_eq!(queued_in(&line(&["c:", "d:"]), true), 0);
        // one let through while the switch was off, still running when it comes back on: not counted as waiting
        let mut l = line(&["e:", "e:", "e:"]);
        l[1].started = true;
        assert_eq!(queued_in(&l, true), 1);
        // the note while one waits, in both languages
        assert!(wait_text(1).ends_with(" · 1 waiting · cancel: Ctrl+Shift+I") || wait_text(1).ends_with(" · 대기 1개 · 취소: Ctrl+Shift+I"));
        // cancelled: only those waiting, never one started, first to its disk or unknown; none with the switch off
        let left = |l: &[Queued]| l.iter().map(|j| j.id).collect::<Vec<_>>();
        assert_eq!((cancel_in(&mut l, true, &[0, 1, 9]), left(&l)), (0, vec![0, 1, 2]));
        assert_eq!((cancel_in(&mut l, false, &[2]), left(&l)), (0, vec![0, 1, 2]));
        assert_eq!((cancel_in(&mut l, true, &[2]), left(&l)), (1, vec![0, 1]));
        let mut l = line(&["e:", "d:", "e:", "e:", "d:"]);
        assert_eq!((cancel_in(&mut l, true, &[0, 1, 2, 3, 4]), left(&l)), (3, vec![0, 1])); // all of them
    }

    // The recent notes menu's lines for the waiting jobs, what each stands for, and what is said after.
    #[test]
    fn cancel_menu() {
        let copy = ("Copy {n}", "복사 {n}");
        assert_eq!(turn_label(false, copy, 12, r"E:\Backup"), "Copy 12 items → Backup");
        assert_eq!(turn_label(false, copy, 1, r"E:\"), "Copy 1 item → E:");
        assert_eq!(turn_label(true, copy, 12, r"E:\Backup"), "복사 12개 → Backup");
        let jobs = |n: u64| (0..n).map(|k| (70 + k, format!("Copy {k} → R&D"))).collect::<Vec<_>>();
        let (one, many) = (jobs(1), jobs(12));
        assert!(cancel_items(false, &[]).is_empty());
        assert_eq!(cancel_items(false, &one), [(ID_LOG_CANCEL, "Cancel waiting: Copy 0 → R&&D".to_string())]);
        assert_eq!(cancel_items(true, &one), [(ID_LOG_CANCEL, "대기 취소: Copy 0 → R&&D".to_string())]);
        let items = cancel_items(true, &many);
        assert_eq!(items.len(), LOG_CANCEL_MAX + 1);
        assert_eq!(items[LOG_CANCEL_MAX], (ID_LOG_CANCEL_ALL, "기다리는 작업 모두 취소 (12개)(&A)".to_string()));
        assert_eq!(cancel_picked(ID_LOG_CANCEL + 3, &many), &many[3..4]);
        assert_eq!(cancel_picked(ID_LOG_CANCEL_ALL, &many), &many[..]);
        assert!([0, ID_LOG_ITEM, ID_LOG_CLEAR, ID_LOG_OFF].iter().all(|&k| cancel_picked(k, &many).is_empty()));
        assert_eq!(cancelled_text(false, &one, 1), "Cancelled while waiting: Copy 0 → R&D");
        assert_eq!(cancelled_text(true, &one, 1), "대기 취소함: Copy 0 → R&D");
        assert_eq!(cancelled_text(false, &one, 0), "Already started · cancel it in its progress window");
        assert_eq!(cancelled_text(true, &one, 0), "이미 시작했습니다 · 진행 창에서 취소하세요");
        assert_eq!(cancelled_text(false, &many, 11), "Cancelled while waiting: 11 of 12 jobs");
        assert_eq!(cancelled_text(true, &many, 12), "대기 취소함: 작업 12개 중 12개");
    }

    #[test]
    fn paste() {
        let v = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(paste_mode(&v(&[r"C:\a.txt"]), r"C:\"), Some(true));
        assert_eq!(paste_mode(&v(&[r"c:\X\a.txt", r"C:\x\b\"]), r"C:\X\"), Some(true));
        assert_eq!(paste_mode(&v(&[r"C:\a.txt"]), r"D:\x"), Some(false));
        assert_eq!(paste_mode(&v(&[r"\\srv\share\a.txt"]), r"\\SRV\share"), Some(true));
        assert_eq!(paste_mode(&v(&[r"\\srv\share\a.txt"]), r"C:\x"), Some(false));
        assert_eq!(paste_mode(&v(&[r"C:\a.txt", r"D:\b.txt"]), r"C:\"), None); // mixed
        assert_eq!(paste_mode(&[], r"C:\"), None);
        assert_eq!(paste_mode(&v(&["::{x}", r"C:\a"]), r"D:\"), None);
        assert_eq!(paste_mode(&v(&[r"C:\"]), r"D:\"), None); // a drive itself has no parent

        // (tries, shell): first press starts one copy, no shell; a held key's repeat: neither; unsupported: shell
        let run = |repeat: bool, ok: bool| {
            let mut tries = 0;
            let handled = paste_key(repeat, || {
                tries += 1;
                ok
            });
            (tries, !handled)
        };
        assert_eq!(run(false, true), (1, false));
        assert_eq!(run(true, true), (0, false));
        assert_eq!(run(false, false), (1, true));

        // ⇄ copy / move: a move into the same folder and mixed paths are refused
        assert_eq!(send_mode(&v(&[r"C:\x\a.txt"]), r"C:\x", false), Some(true));
        assert_eq!(send_mode(&v(&[r"C:\x\a.txt"]), r"C:\x", true), None);
        assert_eq!(send_mode(&v(&[r"C:\x\a.txt"]), r"D:\y", true), Some(false));
        assert_eq!(send_mode(&v(&[r"C:\x\a.txt", r"D:\y\b.txt"]), r"D:\y", false), None);

        // ⇄ copy / move to a favourite or recent folder: menu numbers never reach the pane rows' ranges
        for p in 0..5000 {
            let pane_row = (1..=100).contains(&p) || (101..=116).contains(&p) || (201..=216).contains(&p) || (301..=316).contains(&p);
            assert!(!(pane_row || is_shell_pick(p)) || send_pick(p).is_none(), "{p}");
        }
        assert_eq!(send_pick(401), Some(SendPick::To(false, 0)));
        assert_eq!(send_pick(440), Some(SendPick::To(false, 39)));
        assert_eq!(send_pick(501), Some(SendPick::To(true, 0)));
        assert_eq!(send_pick(540), Some(SendPick::To(true, 39)));
        assert_eq!(send_pick(450), Some(SendPick::Choose(false)));
        assert_eq!(send_pick(550), Some(SendPick::Choose(true)));
        assert_eq!(send_pick(441), None);
        assert_eq!(send_pick(216), None);
        assert!(SEND_FAVS + SEND_RECENT <= SEND_SLOTS && ID_SEND_COPY + SEND_SLOTS <= ID_CHOOSE_COPY && ID_SEND_MOVE + SEND_SLOTS <= ID_CHOOSE_MOVE);
        // favourites first, then recent; no shell places, nothing a pane shows, nothing twice (any case, trailing \)
        let shown = v(&[r"C:\Here", r"D:\pane2"]);
        let favs = v(&[r"c:\here\", r"E:\Backup", "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", r"\\nas\share"]);
        let recent = v(&[r"e:\backup", r"D:\PANE2", r"F:\Photos", r"C:\"]);
        let want = vec![(true, r"E:\Backup".to_string()), (true, r"\\nas\share".to_string()), (false, r"F:\Photos".to_string()), (false, r"C:\".to_string())];
        assert_eq!(send_targets(&shown, &favs, &recent), want);
        // capped: 12 favourites, 8 recent
        let many = |c: char| (0..30).map(|k| format!(r"{c}:\f{k}")).collect::<Vec<_>>();
        let got = send_targets(&[], &many('E'), &many('F'));
        assert_eq!((got.iter().filter(|t| t.0).count(), got.iter().filter(|t| !t.0).count()), (SEND_FAVS, SEND_RECENT));
        assert_eq!(got[SEND_FAVS].1, r"F:\f0");
        // a selected folder into itself or below it is refused; a sibling with the same start is not
        let sel = v(&[r"C:\x\Docs", r"C:\x\a.txt"]);
        let keys = src_keys(&sel);
        assert_eq!(send_check(&sel, &keys, r"c:\x\docs", false), None);
        assert_eq!(send_check(&sel, &keys, r"C:\x\Docs\sub", true), None);
        assert_eq!(send_check(&sel, &keys, r"C:\x\Docs2", false), Some(false));
        assert_eq!(send_check(&sel, &keys, r"C:\x", true), None); // a move where they already are
        assert_eq!(send_check(&sel, &keys, r"C:\x", false), Some(true));
        assert_eq!(send_check(&sel, &keys, "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", false), None);
        // the folder picker answering with its starting folder is not sent
        assert!(same_dir(r"C:\x\", r"c:\X") && !same_dir(r"C:\x", r"C:\x2"));
        // shown as the recent folders menu does
        assert_eq!(folder_label(r"D:\R&D\Specs"), "Specs\tD:\\R&&D");
        assert_eq!(folder_label(r"D:\"), "D:\\\t");
        assert_eq!(mnemonic(M_CHOOSE.0), Some('O'));
        assert!(M_CHOOSE.1.contains("(&O)"));
        // the copy submenu's other letter: not O, a pane's digit, nor the P of "Pane 10"
        assert_eq!((mnemonic(M_COPY_ALL.0), mnemonic(M_COPY_ALL.1)), (Some('A'), Some('A')));
        assert!(M_COPY_ALL.1.ends_with("(&A)"));
        // the move submenu's: not O either
        for m in [M_MOVE_LINK, M_LINK_BACK] {
            assert_eq!((mnemonic(m.0), mnemonic(m.1)), (Some('L'), Some('L')));
        }
        // the ⇄ menu's "Again" row: hidden with nothing sent yet, to a shell place, or to the folder shown here;
        // grey for a folder into itself or a move where the items already are. Strings only, no disk.
        let again = |last: Option<(bool, &str)>, here: &str| again_row(last.map(|(m, d)| (m, d.to_string())).as_ref(), here, &sel, &keys);
        assert_eq!(again(None, r"C:\x"), None);
        assert_eq!(again(Some((false, r"E:\Rejects")), r"C:\x"), Some(true));
        assert_eq!(again(Some((true, r"\\nas\share\Keep")), r"C:\x"), Some(true));
        assert_eq!(again(Some((true, r"e:\rejects\")), r"E:\Rejects"), None); // that folder is the one shown
        assert_eq!(again(Some((false, "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}")), r"C:\x"), None);
        assert_eq!(again(Some((true, r"C:\x\Docs\sub")), r"D:\y"), Some(false)); // into itself
        assert_eq!(again(Some((true, r"C:\x")), r"D:\y"), Some(false)); // a move where they already are
        assert_eq!(again(Some((false, r"C:\x")), r"D:\y"), Some(true)); // a copy there makes "- Copy"s
        assert_eq!(again_row(Some(&(false, r"E:\R".to_string())), r"C:\x", &[], &[]), None); // nothing selected

        // the whole selection or nothing
        let mut calls = 0;
        let all = collect_all(10_000, |k| {
            calls += 1;
            Some(k.to_string())
        });
        assert_eq!((all.map(|v| v.len()), calls), (Ok(10_000), 10_000));
        let mut calls = 0;
        let many = collect_all(10_001, |k| {
            calls += 1;
            Some(k.to_string())
        });
        assert_eq!((many, calls), (Err(Pick::TooMany), 0));
        assert_eq!(collect_all(0, |_| Some(String::new())), Err(Pick::Empty));
        assert_eq!(collect_all(5, |k| (k != 2).then(|| k.to_string())), Err(Pick::Unreadable));
    }

    #[test]
    fn paste_picture() {
        // a BITMAPINFOHEADER (size, bit count, compression, colours used) and `extra` bytes after it
        let dib = |size: u32, bits: u16, comp: u32, used: u32, extra: usize| {
            let mut d = vec![0u8; size as usize + extra];
            d[0..4].copy_from_slice(&size.to_le_bytes());
            d[14..16].copy_from_slice(&bits.to_le_bytes());
            d[16..20].copy_from_slice(&comp.to_le_bytes());
            d[32..36].copy_from_slice(&used.to_le_bytes());
            d
        };
        let off = |b: Vec<u8>| (u32::from_le_bytes(b[2..6].try_into().unwrap()), u32::from_le_bytes(b[10..14].try_into().unwrap()), b[..2].to_vec());
        assert_eq!(dib_to_bmp(&dib(40, 24, 0, 0, 12)).map(off), Some((66, 54, b"BM".to_vec())));
        assert_eq!(dib_to_bmp(&dib(40, 32, 3, 0, 16)).map(off), Some((70, 66, b"BM".to_vec()))); // BI_BITFIELDS masks
        assert_eq!(dib_to_bmp(&dib(124, 32, 3, 0, 16)).map(|b| off(b).1), Some(138)); // V5: masks inside the header
        assert_eq!(dib_to_bmp(&dib(40, 8, 0, 0, 1024 + 4)).map(|b| off(b).1), Some(1078)); // 256-colour palette
        assert_eq!(dib_to_bmp(&dib(40, 8, 0, 2, 8 + 4)).map(|b| off(b).1), Some(62));
        assert_eq!(dib_to_bmp(&dib(40, 8, 0, 0, 1024)), None); // palette but no pixels
        assert_eq!(dib_to_bmp(&dib(40, 24, 0, 0, 0)), None);
        assert_eq!(dib_to_bmp(&dib(40, 24, 0, 0, 4)[..20]), None);
        assert_eq!(dib_to_bmp(&[]), None);

        assert!(picture_only(false, false, false, false));
        for k in 0..4 {
            assert!(!picture_only(k == 0, k == 1, k == 2, k == 3));
        }

        let t = SYSTEMTIME { wYear: 2026, wMonth: 10, wDay: 21, wHour: 15, wMinute: 30, wSecond: 2, ..Default::default() };
        assert_eq!(image_name(false, &t, 1), "Clipboard image 2026-10-21 153002.png");
        assert_eq!(image_name(true, &t, 2), "클립보드 이미지 2026-10-21 153002 (2).png");

        // text_only(hdrop items, idlist, fgd, text, private): text alone, a picture beside it doesn't count
        assert!(text_only(false, false, false, true, false));
        assert!(!text_only(false, false, false, false, false));
        for k in 0..4 {
            assert!(!text_only(k == 0, k == 1, k == 2, true, k == 3));
        }

        let name = |text: &str, k: u32| text_name(false, text, &t, k);
        assert_eq!(name("Hello world\r\nsecond line", 1), "Hello world.txt");
        assert_eq!(name("\r\n  \n\t  Meeting notes  \nrest", 1), "Meeting notes.txt");
        assert_eq!(name("a/b\\c:d*e?f\"g<h>i|j", 1), "a b c d e f g h i j.txt");
        assert_eq!(name("tab\there   and  \u{1}ctl", 1), "tab here and ctl.txt");
        assert_eq!(name("Ends with dots...", 1), "Ends with dots.txt");
        assert_eq!(name(&"x".repeat(50), 1), format!("{}.txt", "x".repeat(40)));
        assert_eq!(name(&format!("{}. {}", "y".repeat(38), "z".repeat(9)), 1), format!("{}.txt", "y".repeat(38))); // cut at 40, then ". " goes
        assert_eq!(name(&"가".repeat(45), 1), format!("{}.txt", "가".repeat(40)));
        assert_eq!(name("Hello", 3), "Hello (3).txt");
        for dev in ["CON", "con", "Nul", "aux.cert", "com1", "LPT9.txt", "con .x", "CONOUT$"] {
            assert_eq!(name(dev, 1), "Clipboard text 2026-10-21 153002.txt", "{dev}");
        }
        for ok in ["COM0", "COM10", "Console", "conx"] {
            assert_eq!(name(ok, 1), format!("{ok}.txt"));
        }
        assert_eq!(name("  \r\n ... \n", 2), "Clipboard text 2026-10-21 153002 (2).txt");
        assert_eq!(name("???", 1), "Clipboard text 2026-10-21 153002.txt");
        assert_eq!(text_name(true, "", &t, 1), "클립보드 텍스트 2026-10-21 153002.txt");

        let dir = tree("picture", &[("a.png".into(), 3)]);
        let name = |k: u32| if k == 1 { "a.png".to_string() } else { format!("a ({k}).png") };
        assert_eq!(save_unique(&dir, name, b"new").unwrap(), "a (2).png");
        assert_eq!((std::fs::read(dir.join("a.png")).unwrap(), std::fs::read(dir.join("a (2).png")).unwrap()), (vec![0; 3], b"new".to_vec()));
        assert_eq!(save_unique(&dir, name, b"x").unwrap(), "a (3).png");
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_layout_args() {
        let mut s = Session { side: 200, active: 3, ..Default::default() };
        s.set_heights(vec![1, 3]);
        (s.colr, s.rowr[1]) = (vec![0.25, 0.75], vec![0.5, 0.25, 0.25]);
        s.win = Some([1, 2, 300, 400, 1]);
        s.paths[1] = r"C:\a=b\폴더".into();
        s.views[1] = (4, 16);
        assert_eq!(Session::parse(&s.to_ini()), s);
        // garbage in the ini falls back to sane values
        let bad = Session::parse("cols=9,0,2\ncolr=1,-1\nrowr=x|1|1,1\nactive=99\nv3=x\np99=C:\\");
        assert_eq!((bad.heights.clone(), bad.colr.clone(), bad.active), (vec![4, 1, 2], even(3), 0));
        assert_eq!(bad.rowr, vec![even(4), vec![1.0], even(2)]);
        // an older even-grid ini still loads: rows x cols, one row-ratio group for every column
        let old = Session::parse("grid=3,2\nrowr=0.5,0.25,0.25");
        assert_eq!((old.heights.clone(), old.rowr[1].clone()), (vec![3, 3], vec![0.5, 0.25, 0.25]));
        // a named session brings grid + folders but not the window
        let mut cur = Session { side: 300, win: Some([0, 0, 9, 9, 0]), ..Default::default() };
        cur.take_layout(&s);
        assert_eq!((cur.heights.clone(), cur.paths[1].as_str(), cur.side, cur.win), (vec![1, 3], s.paths[1].as_str(), 300, Some([0, 0, 9, 9, 0])));

        // panes are numbered down each column; the picker drag sets one column at a time
        assert_eq!([slot(&[1, 3], 0), slot(&[1, 3], 1), slot(&[1, 3], 3)], [(0, 0), (1, 0), (1, 2)]);
        assert_eq!(drag_heights(drag_heights(vec![1], 0, 1), 2, 1), vec![1, 3]); // left 1, then right column down to row 3
        assert_eq!(drag_heights(vec![2, 2, 2], 1, 0), vec![2]); // moving back left drops columns
        assert_eq!((layout_label(&[2, 2]), layout_label(&[1, 3])), ("2 × 2".into(), "1 | 3".into()));
        // the picker's label and what a screen reader hears: the same words, then the pane count
        assert_eq!((grid_label(&[2, 2, 2], false), grid_label(&[2, 2, 2], true)), ("2 × 3".into(), "2행 × 3열".into()));
        assert_eq!((grid_label(&[2, 1], false), grid_label(&[2, 1], true)), ("Per column  2 | 1".into(), "열마다  2 | 1".into()));
        assert_eq!((grid_speech(&[2, 2, 2], false), grid_speech(&[2, 2, 2], true)), ("2 × 3, 6 panes".into(), "2행 × 3열, 패널 6개".into()));
        assert_eq!((grid_speech(&[1], false), grid_speech(&[1], true)), ("1 × 1, 1 pane".into(), "1행 × 1열, 패널 1개".into()));
        assert_eq!(grid_intro(&[2, 1], false), "Layout, now Per column  2 | 1, 3 panes · arrow keys pick, Enter applies · 1–6 for ready-made layouts, Shift+arrows per column");
        assert_eq!(grid_intro(&[2, 2], true), "레이아웃, 지금 2행 × 2열, 패널 4개 · 방향키로 고르고 Enter로 적용 · 1~6은 준비된 배치, Shift+방향키는 열마다");
        assert_eq!(grid_label(&[], false), "");

        // green dot: layout, ratios and view modes count; folders and unknown (0) baseline views don't
        let base = s.clone();
        let mut cur = s.clone();
        (cur.paths[0], cur.views[2]) = ("D:\\".into(), (1, 48));
        assert!(!layout_differs(&cur, &base));
        cur.colr = vec![0.3, 0.7];
        assert!(layout_differs(&cur, &base));
        assert!(!s.snapshot().contains("win=") && !s.snapshot().contains("session="));
        // colour labels: round trip, garbage and older ini -> none; a label change alone counts; named sessions keep them
        let mut t = s.clone();
        t.tints[3] = 4;
        assert_eq!(Session::parse(&t.to_ini()).tints[3], 4);
        assert!(t.snapshot().contains("t3=4\n") && !s.to_ini().contains("t3="));
        assert_eq!(Session::parse("t5=9\nt6=x\nt99=2").tints, vec![0; MAXP]);
        assert_eq!(Session::parse(&s.to_ini()).tints, vec![0; MAXP]);
        assert!(layout_differs(&t, &s));
        // the label strip sits inside the border and above the buttons and fields
        for dpi in [96, 120, 144, 192] {
            for w in [120, 400] {
                for active in [false, true] {
                    let (b, top) = (tint_band(w, dpi, active, false), pane_geo(w, 300, dpi).num.top);
                    let border = if active { 2 * dpi / 96 } else { 1 };
                    assert!(b.top >= border && b.bottom <= top && b.bottom - b.top >= 2, "{dpi} {w} {active}");
                }
            }
        }
        // the drawn star: solid middle and empty corners when filled; hollow middle as an outline
        let (full, ring) = (star_coverage(15, Star::Filled), star_coverage(15, Star::Outline));
        assert_eq!((full[7 * 15 + 7], full[0], full[14 * 15 + 14]), (255, 0, 0));
        assert!(ring[8 * 15 + 7] == 0 && ring.iter().any(|&a| a == 255));
        for n in [15, 22] {
            // the + (what Plus adds to the outline) sits exactly on the box centre in both directions
            let (plus, ring) = (star_coverage(n, Star::Plus), star_coverage(n, Star::Outline));
            let added: Vec<(i32, i32)> = (0..n * n).filter(|&k| plus[k as usize] != ring[k as usize]).map(|k| (k % n, k / n)).collect();
            let span = |f: fn(&(i32, i32)) -> i32| added.iter().map(f).min().unwrap() + added.iter().map(f).max().unwrap();
            assert_eq!((span(|p| p.0), span(|p| p.1)), (n - 1, n - 1), "{n}");
        }
        // the F5 ↻ turns about the box centre exactly: a quarter turn is the rest image rotated 90° clockwise,
        // and the ink stays the same however far round it is (no shake, no breathing)
        for n in [16, 24, 32] {
            let rest = refresh_coverage(n, 0.0);
            let quarter = refresh_coverage(n, 0.25);
            for j in 0..n {
                for i in 0..n {
                    let (a, b) = (quarter[(j * n + i) as usize] as i32, rest[((n - 1 - i) * n + j) as usize] as i32);
                    assert!((a - b).abs() <= 1, "{n} ({i},{j}) {a} vs {b}");
                }
            }
            let ink = |t: f32| refresh_coverage(n, t).iter().map(|&a| a as f32).sum::<f32>();
            for t in [0.07, 0.13, 0.31, 0.5, 0.77] {
                assert!((ink(t) / ink(0.0) - 1.0).abs() < 0.04, "{n} {t}");
            }
            assert!(rest.iter().any(|&a| a >= 200) && rest[(n / 2 * n + n / 2) as usize] == 0, "{n}: a ring, hollow middle");
        }
        // favourites: kept in grids.ini, case-insensitive, never in a named session
        let mut f = Session { favs: vec![r"C:\Work".into(), r"D:\".into()], ..Default::default() };
        f = Session::parse(&f.to_ini());
        assert!(f.is_fav(r"c:\work") && !f.is_fav(r"C:\Work\x") && !f.is_fav(""));
        assert!(!f.snapshot().contains("fav="));
        assert_eq!((short_name(r"C:\Users\x\"), short_name("C:\\"), short_name(THIS_PC)), ("x".into(), "C:".into(), "This PC".into()));
    }

    // What a screen reader hears on Ctrl+Tab, Ctrl+1 … 9, Alt+Shift+arrows and the tab keys
    #[test]
    fn pane_speech_words() {
        assert_eq!(pane_speech(false, 2, 4, "Documents", 1, 3, true), "Pane 3 of 4 · Documents · tab 2 of 3");
        assert_eq!(pane_speech(true, 2, 4, "문서", 1, 3, true), "패널 3/4 · 문서 · 탭 2/3");
        // one tab, or tabs off: no tab part
        assert_eq!(pane_speech(false, 0, 2, "Downloads", 0, 1, true), "Pane 1 of 2 · Downloads");
        assert_eq!(pane_speech(true, 0, 2, "Downloads", 2, 3, false), "패널 1/2 · Downloads");
        // no folder yet: no folder part
        assert_eq!(pane_speech(false, 1, 2, "", 0, 2, true), "Pane 2 of 2 · tab 1 of 2");
        assert_eq!(pane_speech(true, 1, 2, "", 0, 1, true), "패널 2/2");
        // ten panes and more count in full
        assert_eq!(pane_speech(false, 11, 16, "x", 9, 12, true), "Pane 12 of 16 · x · tab 10 of 12");
        assert_eq!(pane_speech(true, 15, 16, "x", 0, 1, true), "패널 16/16 · x");
        // a drive root and shell places by their tab strip names, not "::{GUID}"
        assert_eq!(pane_speech(false, 0, 1, &short_name("C:\\"), 0, 1, true), "Pane 1 of 1 · C:");
        let bin = "::{645FF040-5081-101B-9F08-00AA002F954E}";
        assert_eq!(pane_speech(true, 0, 3, &shell_place(bin, true).unwrap(), 0, 1, true), "패널 1/3 · 휴지통");
        assert_eq!(pane_speech(false, 0, 3, &shell_place(bin, false).unwrap(), 1, 2, true), "Pane 1 of 3 · Recycle Bin · tab 2 of 2");
        assert_eq!(pane_speech(false, 0, 1, &short_name(THIS_PC), 0, 1, true), "Pane 1 of 1 · This PC");
    }

    #[test]
    fn shell_place_names() {
        let lib = "::{031E4825-7B94-4DC3-B131-E946B44C8DD5}";
        for (path, en, ko) in [
            ("::{645FF040-5081-101B-9F08-00AA002F954E}", "Recycle Bin", "휴지통"),
            ("::{f02c1a0d-be21-4350-88b0-7367fc96ef3c}", "Network", "네트워크"),
            (r"::{26EE0668-A00A-44D7-9371-BEB064C98683}\0", "Control Panel", "제어판"),
            ("::{21EC2020-3AEA-1069-A2DD-08002B30309D}", "Control Panel", "제어판"),
            (lib, "Libraries", "라이브러리"),
            (&format!(r"{lib}\Documents.library-ms"), "Documents", "문서"),
            (&format!(r"{lib}\Work.LIBRARY-MS"), "Work", "Work"),
            ("::{f874310e-b6b7-47dc-bc84-b9e6b38f5934}", "Home", "홈"),
            ("::{679f85cb-0220-4080-b29b-5540cc05aab6}", "Quick access", "빠른 액세스"),
            ("::{e88865ea-0e1c-4e20-9aa6-edcd0212c87c}", "Gallery", "갤러리"),
            ("search-ms:query=x", "Search: x", "검색: x"),
            ("search-ms:displayname=Search%20Results&crumb=System.Generic.String%3A%EB%B3%B4%EA%B3%A0%20%EC%84%9C&crumb=location:C%3A%5Cx", "Search: 보고 서", "검색: 보고 서"),
        ] {
            assert_eq!(shell_place(path, false).as_deref(), Some(en), "{path}");
            assert_eq!(shell_place(path, true).as_deref(), Some(ko), "{path}");
        }
        // folders, UNC, This PC, unknown GUIDs, other library forms and searches without a term keep short_name's label
        let unknown = "::{11111111-2222-3333-4444-555555555555}";
        for (path, label) in [
            (r"C:\Users\x\", "x"), ("C:\\", "C:"), (r"\\srv\share", "share"), (THIS_PC, "This PC"),
            (r"C:\Libraries\Documents.library-ms", "Documents.library-ms"), (unknown, unknown),
            (r"::{645FF040-5081-101B-9F08-00AA002F954E}\0", "0"), (&format!(r"{lib}\a.library-ms\b"), "b"),
            (r"::{26EE0668-A00A-44D7-9371-BEB064C98683}\123", "123"), ("search-ms:query=%FF", "search-ms:query=%FF"),
            ("search-ms:displayname=Found&crumb=location:C%3A%5Cx", "search-ms:displayname=Found&crumb=location:C%3A%5Cx"),
        ] {
            assert_eq!(shell_place(path, false), None, "{path}");
            assert_eq!(place_label(path), short_name(path), "{path}");
            assert_eq!(short_name(path), label, "{path}");
        }

        // cells tile the length exactly, with `gap` between neighbours
        let c = cells(10, 305, &[0.25, 0.25, 0.5], 5);
        assert_eq!((c[0].0, c[2].1), (10, 315));
        assert!(c.windows(2).all(|w| w[0].1 + 5 == w[1].0));

        // dragging respects the minimum size and keeps the pair's total
        let mut r = vec![0.5, 0.5];
        drag_ratio(&mut r, 0, -1000, 0, 205, 5, 20);
        assert_eq!(r[0], 0.1);
        assert!((r[0] + r[1] - 1.0).abs() < 1e-12);

        let mut s = Session::default();
        apply_args(&mut s, (0..5).map(|i| format!("::{{x{i}}}")).collect());
        assert_eq!((s.heights.clone(), s.paths[4].as_str()), (vec![2, 2, 2], "::{x4}"));
        assert_eq!((session_arg(&["a.GRIDS".into()]), session_arg(&["old.qdr".into()])), (Some("a.GRIDS"), Some("old.qdr")));
        assert_eq!(session_arg(&["a.grids".into(), "b".into()]), None);

        assert_eq!(filter_spec(" pdf; *.TXT ;"), "*pdf*;*.TXT");
        assert_eq!(filter_spec("*.pdf;!초안; ! old ;!*.tmp;!!x;!; ! "), "*.pdf;!*초안*;!*old*;!*.tmp;!*!x*");
        assert_eq!((filter_spec("!"), filter_spec("a!;*!*")), (String::new(), "*a!*;*!*".to_string()));
        // filter / Num+: ZIPs (FOLDER|STREAM) match by name like files; an unreadable item stays in the filtered list
        let (f, s) = (SFGAO_FOLDER.0, SFGAO_STREAM.0);
        assert_eq!([real_folder(f), real_folder(f | s), real_folder(s), real_folder(0)], [true, false, false, false]);
        let keeps = [None, Some(f), Some(f | s), Some(0)].map(filter_keeps_unnamed);
        assert_eq!(keeps, [true, true, false, false]);
        assert_eq!((human(10), human(1536), human(5 << 30)), ("10 B".into(), "1.5 KB".into(), "5.0 GB".into()));
        // the Recycle Bin button's tooltip: a failed count says nothing about the contents (never "empty")
        // (and says files dropped on it are deleted to it)
        let (en, ko) = ("Drop files here to delete them (Shift: for good) · Right-click: Empty, Properties", "파일을 끌어다 놓으면 휴지통으로(Shift: 영구 삭제) · 오른쪽 클릭: 비우기·속성");
        assert_eq!(bin_tip(false, None), format!("Recycle Bin · {en}"));
        assert_eq!(bin_tip(true, None), format!("휴지통 · {ko}"));
        assert_eq!(bin_tip(false, Some((0, 0))), format!("Recycle Bin — empty · {en}"));
        assert_eq!(bin_tip(true, Some((0, 0))), format!("휴지통 — 비어 있음 · {ko}"));
        assert_eq!(bin_tip(false, Some((1, 10))), format!("Recycle Bin — 1 item · 10 B · {en}"));
        assert_eq!(bin_tip(false, Some((12, 5 << 30))), format!("Recycle Bin — 12 items · 5.0 GB · {en}"));
        assert_eq!(bin_tip(true, Some((12, 1536))), format!("휴지통 — 항목 12개 · 1.5 KB · {ko}"));

        // pane top bar: number, back, fwd, up, address, ⇄, filter left to right, nothing overlapping, inside the plate
        for (w, dpi) in [(800, 96), (260, 96), (1200, 144)] {
            let p = pane_geo(w, 500, dpi);
            let row = [p.num, p.btn[0], p.btn[1], p.btn[2], p.addr, p.btn[3], p.filt, p.fav];
            assert!(row.windows(2).all(|x| x[0].right <= x[1].left), "{w}@{dpi}");
            assert!(p.num.right > p.num.left && p.fav.right <= w && p.view.top >= p.btn[0].bottom);
        }
        // the number only shows while the address edit keeps s(32), and then nothing in the bar is folded away;
        // otherwise the bar starts at the edge, the address (if any is left) just after up
        for dpi in [96, 144] {
            let s = |v: i32| v * dpi / 96;
            for w in 60..=600 {
                let p = pane_geo(w, 500, dpi);
                if p.num.right > p.num.left {
                    let row = [p.num, p.btn[0], p.btn[1], p.btn[2], p.addr, p.btn[3], p.filt, p.fav];
                    assert!(row.windows(2).all(|x| x[0].right <= x[1].left), "{w}@{dpi}");
                    assert!(row.iter().all(|r| r.right > r.left), "{w}@{dpi}");
                    assert!((p.addr.right - s(6)) - (p.addr.left + s(8)) >= s(32), "{w}@{dpi}");
                } else {
                    assert!(p.btn[0].left == s(4), "{w}@{dpi}");
                    assert!(p.addr.right == p.addr.left || p.addr.left == p.btn[2].right + s(4), "{w}@{dpi}");
                }
            }
        }
        let shown = |w, dpi| {
            let p = pane_geo(w, 500, dpi);
            p.num.right > p.num.left
        };
        assert!(!shown(240, 96) && shown(241, 96) && !shown(361, 144) && shown(362, 144));
    }

    #[test]
    fn missing_folders() {
        assert!(gone(HRESULT::from_win32(2)) && gone(HRESULT::from_win32(3)));
        for c in [E_ACCESSDENIED, HRESULT(0x80070035u32 as i32), HRESULT(0x80070015u32 as i32)] {
            assert!(!gone(c)); // denied, bad network path, not ready
        }
        use std::io::{Error as E, ErrorKind as K};
        let only_a = |p: &Path| if p == Path::new(r"C:\a") { Ok(true) } else { Err(E::from(K::NotFound)) };
        assert_eq!(near_dir(r"C:\a\b\c", only_a).as_deref(), Some(r"C:\a"));
        let denied = |p: &Path| if p == Path::new(r"C:\a\b") { Err(E::from(K::PermissionDenied)) } else { Ok(true) };
        assert_eq!(near_dir(r"C:\a\b\c", denied), None);
        assert_eq!(near_dir(r"C:\a\b\c", |_| Err(E::from(K::NotFound))), None);
        assert_eq!(near_dir(r"C:\a\b\c", |_| Ok(false)), None); // a file in the way

        let (m, t) = (r"C:\a\b".to_string(), r"C:\a".to_string());
        let start = || Some((m.clone(), t.clone()));
        let mut r = start(); // first navigation, synchronous
        assert_eq!(rec_step(&mut r, Nav::Pending, &t), None);
        assert_eq!(rec_step(&mut r, Nav::Complete, r"c:\A"), Some(m.clone())); // case only differs
        assert!(r.is_none());
        let mut r = start(); // another navigation took over
        rec_step(&mut r, Nav::Pending, &t);
        rec_step(&mut r, Nav::Pending, r"C:\x");
        assert!(r.is_none() && rec_step(&mut r, Nav::Complete, r"C:\x").is_none());
        let mut r = start(); // an earlier navigation's failure
        rec_step(&mut r, Nav::Failed, r"C:\y");
        assert_eq!(rec_step(&mut r, Nav::Complete, &t), Some(m.clone()));
        let mut r = start(); // the parent itself failed
        rec_step(&mut r, Nav::Failed, &t);
        assert!(r.is_none());
        let mut r = start(); // some other folder completed
        assert!(rec_step(&mut r, Nav::Complete, r"C:\x").is_none() && r.is_none());
    }

    #[test]
    fn renamed_folders() {
        // whole names only, any case
        assert_eq!(remap_dir(r"C:\a\b", r"C:\a\b", r"C:\a\z").as_deref(), Some(r"C:\a\z"));
        assert_eq!(remap_dir(r"c:\A\B\x\y", r"C:\a\b", r"C:\a\z").as_deref(), Some(r"C:\a\z\x\y"));
        assert_eq!(remap_dir(r"C:\a\bc", r"C:\a\b", r"C:\a\z"), None);
        assert_eq!(remap_dir(r"C:\a", r"C:\a\b", r"C:\a\z"), None);
        assert_eq!(remap_dir(r"C:\a\b", "", r"C:\z"), None);
        assert_eq!(remap_dir(r"C:\한글\b", r"C:\한", r"C:\z"), None); // a longer name, any script
        assert_eq!(remap_dir(r"C:\한", r"C:\한글", r"C:\z"), None);
        assert!(in_bin(r"D:\$Recycle.Bin\S-1-5-21\$RX1") && in_bin(r"d:\$RECYCLE.BIN") && !in_bin(r"D:\$Recycle.Binder"));

        use Change::{Removed as D, Renamed as R};
        let r = |o: &str, n: &str| R(o.into(), n.into());
        let to = |p: &str| Some(Follow::To(p.into()));
        assert_eq!(follow(r"C:\w\a\x", &[r(r"C:\w\a", r"C:\w\b")]), to(r"C:\w\b\x"));
        assert_eq!(follow(r"C:\w\ab", &[r(r"C:\w\a", r"C:\w\b")]), None); // a look-alike name
        // a rename of a rename, in any order of parent and child
        assert_eq!(follow(r"C:\w\a\x", &[r(r"C:\w\a", r"C:\w\b"), r(r"C:\w\b", r"C:\w\c")]), to(r"C:\w\c\x"));
        assert_eq!(follow(r"C:\w\a\x", &[r(r"C:\w\a\x", r"C:\w\a\y"), r(r"C:\w\a", r"C:\w\b")]), to(r"C:\w\b\y"));
        assert_eq!(follow(r"C:\w\a", &[r(r"C:\w\a", r"C:\w\b"), r(r"C:\w\b", r"C:\w\a")]), None); // back where it was
        assert_eq!(follow(r"C:\w\Foo", &[r(r"C:\w\Foo", r"C:\w\foo")]), to(r"C:\w\foo")); // case only
        // removed, or moved into the Recycle Bin (shell_change makes that a removal)
        assert_eq!(follow(r"C:\w\a\x", &[D(r"C:\w\a".into())]), Some(Follow::Gone));
        assert_eq!(follow(r"C:\w\a\x", &[r(r"C:\w\a", r"C:\w\b"), D(r"C:\w\b".into())]), Some(Follow::Gone));
        assert_eq!(follow(r"C:\w\ab", &[D(r"C:\w\a".into())]), None);
        // path reused: another folder took its name, or a removed one came back renamed: hold off
        assert_eq!(follow(r"C:\w\a", &[r(r"C:\w\n", r"C:\w\a"), r(r"C:\w\a", r"C:\w\b")]), None);
        assert_eq!(follow(r"C:\w\a", &[D(r"C:\w\a".into()), r(r"C:\w\a", r"C:\w\b")]), None);
        // the pane already shows the new name (the view followed by itself): nothing to do
        assert_eq!(follow(r"C:\w\b", &[r(r"C:\w\a", r"C:\w\b")]), None);

        // the follow mark ends like a recovery: only the new name completing confirms it
        let mut f = Some((r"C:\w\a".to_string(), r"C:\w\b".to_string()));
        rec_step(&mut f, Nav::Pending, r"C:\elsewhere"); // the user went somewhere else first
        assert!(f.is_none());
        let mut f = Some((r"C:\w\a".to_string(), r"C:\w\b".to_string()));
        rec_step(&mut f, Nav::Failed, r"C:\w\b");
        assert!(f.is_none());
    }

    // A drive letter that goes moves the panes on it to This PC; when it comes back, the ones still there go home.
    #[test]
    fn pulled_drive_panes() {
        const E: u32 = 1 << 4;
        assert_eq!([drive_bit(r"E:\x"), drive_bit("e:"), drive_bit(r"c:\")], [Some(E), Some(E), Some(1 << 2)]);
        for p in [r"\\srv\E$", r"\\?\E:\x", THIS_PC, "::{X}", "E:x", "", "E", r"1:\x"] {
            assert_eq!(drive_bit(p), None, "{p}");
        }
        let v = |s: &[&str]| s.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        // E: went: its panes (any case) move; F:\E:, a share, This PC, an empty slot and a marked pane stay
        let paths = v(&[r"E:\사진\2026", r"F:\E", r"\\nas\E", THIS_PC, "", r"e:\", r"E:\a"]);
        let marks = [None, None, None, None, None, None, Some(r"E:\b")];
        assert_eq!(drive_moves(E, 0, &paths, &marks), (vec![0, 5], vec![]));
        assert_eq!(drive_moves(1 << 5, 0, &paths, &marks).0, [1]);
        // E: back: only marked panes on E: still on This PC (a pane the user moved on keeps its place)
        let paths = v(&[THIS_PC, r"C:\Users", &THIS_PC.to_lowercase(), THIS_PC, THIS_PC]);
        let marks = [Some(r"E:\사진"), Some(r"E:\a"), Some(r"e:\b"), Some(r"F:\c"), None];
        assert_eq!(drive_moves(0, E, &paths, &marks), (vec![], vec![0, 2]));
        assert_eq!(drive_moves(0, 0, &paths, &marks), (vec![], vec![]));
        // the mark lives through its own This PC opening, and any later navigation (This PC too) drops it
        let mut m = Some((r"E:\x".to_string(), false));
        unplug_step(&mut m, Nav::Pending, THIS_PC);
        unplug_step(&mut m, Nav::Complete, &THIS_PC.to_lowercase());
        assert_eq!(m, Some((r"E:\x".to_string(), true)));
        unplug_step(&mut m, Nav::Pending, THIS_PC); // the user (or a session) opens This PC again
        assert_eq!(m, None);
        for (ev, to) in [(Nav::Failed, THIS_PC), (Nav::Pending, r"C:\"), (Nav::Complete, r"D:\")] {
            let mut m = Some((r"E:\x".to_string(), false));
            unplug_step(&mut m, ev, to);
            assert_eq!(m, None);
        }
        // the note: letters once each, one count for several panes
        assert_eq!(unplug_text(false, false, "E:", 1), "Drive E: was removed · moved to This PC");
        assert_eq!(unplug_text(true, false, "E:, F:", 3), "E:, F: 드라이브가 빠져 패널 3개를 내 PC로 옮김");
        assert_eq!(unplug_text(false, true, "E:", 2), "Drive E: is back · reopened the folders of 2 panes");
        assert_eq!(unplug_text(true, true, "E:", 1), "E: 드라이브가 돌아와 원래 폴더를 다시 엶");
    }

    // Ejecting a drive a pane shows: which panes step off, which removable drives are watched, when the held Eject runs.
    #[test]
    fn eject_steps_off() {
        let v = |s: &[&str]| s.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        // E: in any case; not F:\E, a share named E$, This PC, an empty slot or "E:x"
        let paths = v(&[r"E:\사진", r"F:\E", r"\\srv\E$", THIS_PC, "", r"e:\", "E:x", r"E:\a\b"]);
        assert_eq!(panes_on_drive(&paths, b'E'), [0, 5, 7]);
        assert_eq!(panes_on_drive(&paths, b'e'), [0, 5, 7]);
        assert_eq!(panes_on_drive(&paths, b'F'), [1]);
        assert!(panes_on_drive(&paths, b'G').is_empty());
        // removable E: and F: shown, fixed D: shown too (never watched), removable G: shown by none
        let drives = [(b'D', 3), (b'E', 2), (b'F', 2), (b'G', 2)];
        let paths = v(&[r"D:\x", r"E:\a", r"f:\", THIS_PC]);
        assert_eq!(watch_plan(&[], &paths, &drives), (vec![b'E', b'F'], vec![]));
        assert_eq!(watch_plan(&[b'E', b'G'], &paths, &drives), (vec![b'F'], vec![b'G']));
        assert_eq!(watch_plan(&[b'E', b'F'], &v(&[THIS_PC, r"C:\"]), &drives), (vec![], vec![b'E', b'F']));
        // a letter gone from the drive list is let go even with a pane still on it
        assert_eq!(watch_plan(&[b'E'], &paths, &[(b'F', 2)]), (vec![b'F'], vec![b'E']));
        // the held Eject: every moved pane on This PC (or gone its own way), else 2 s
        let ms = Duration::from_millis;
        assert!(eject_ready(&[Some(true), None], ms(100)));
        assert!(!eject_ready(&[Some(true), Some(false)], ms(1900)));
        assert!(eject_ready(&[Some(false)], ms(2000)));
        assert!(eject_ready(&[], ms(0)));
        assert_eq!(eject_text(false, false, "E:", 1), "Moved the pane on E: to This PC to eject the drive");
        assert_eq!(eject_text(true, false, "E:", 2), "꺼내기 위해 E: 를 보던 패널 2개를 내 PC로 옮김");
        assert_eq!(eject_text(false, true, "E:", 1), "Moved the pane on E: to This PC to eject the drive · if Windows said it is in use, eject again");
        assert_eq!(eject_text(true, true, "E:", 1), "꺼내기 위해 E: 를 보던 패널을 내 PC로 옮김 · '사용 중'이라 거절되었으면 한 번 더 꺼내세요");
    }

    #[test]
    fn status_notes() {
        // more missing folders while the note still shows add up; else the count starts again
        assert_eq!([lost_next(0, true), lost_next(1, true), lost_next(3, false), lost_next(0, false)], [1, 2, 1, 1]);
        assert_eq!(gone_text(true, 1, r"C:\a\b", r"C:\a"), r"없는 폴더: C:\a\b · C:\a 엶");
        assert_eq!(gone_text(false, 1, r"C:\a\b", r"C:\a"), r"Not found: C:\a\b · opened C:\a");
        assert_eq!(gone_text(false, 3, r"C:\a\b", r"C:\a"), "3 saved folders were missing · opened the nearest parent folders");
        assert_eq!(gone_text(true, 3, r"C:\a\b", r"C:\a"), "저장된 폴더 3개가 없어 가장 가까운 상위 폴더를 엶");
        // the renamed folder's own name: trailing backslash, drive root, share
        assert_eq!(follow_text(false, r"C:\Work\Report 2026\"), "Followed renamed folder: Report 2026");
        assert_eq!(follow_text(true, r"C:\Work\Report 2026\"), "폴더 이름이 바뀌어 따라감: Report 2026");
        assert_eq!(follow_text(false, r"D:\"), "Followed renamed folder: D:");
        assert_eq!(follow_text(true, r"\\srv\share\new"), "폴더 이름이 바뀌어 따라감: new");
    }

    #[test]
    fn jump_picks() {
        let v = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let recent = v(&[r"C:\Users\me\Downloads", r"C:\Work\down", r"D:\Old Downloads", r"D:\문서\보고서 2026", THIS_PC]);
        let favs = v(&[r"E:\Down", r"\\srv\share", r"C:\"]);
        let pick = |q: &str, cur: &str| jump_pick(q, &recent, &favs, cur);
        // exact beats prefix beats inside; ties go to recent before favourites, newer before older
        assert_eq!(pick("down", ""), Some(r"C:\Work\down"));
        assert_eq!(pick("DOWNL", ""), Some(r"C:\Users\me\Downloads"));
        assert_eq!(pick("loads", ""), Some(r"C:\Users\me\Downloads"));
        assert_eq!(pick("  down  ", r"c:\work\DOWN"), Some(r"E:\Down")); // the folder on display is skipped
        assert_eq!(pick("보고", ""), Some(r"D:\문서\보고서 2026"));
        assert_eq!(pick("share", ""), Some(r"\\srv\share"));
        assert_eq!(pick("c", ""), Some(r"C:\")); // a drive root is named C:
        assert_eq!(pick("this", ""), None); // shell places aren't candidates
        for q in ["", "   ", r"down\x", "a/b", "c:", "\"down\"", "nothing"] {
            assert_eq!(pick(q, ""), None, "{q:?}");
        }
        // only text that named no path falls to a jump; a resolved path that won't open just beeps
        assert!(addr_jumps(None, false));
        assert!(!addr_jumps(None, true));
        assert!(!addr_jumps(Some(true), false) && !addr_jumps(Some(false), false));
    }

    #[test]
    fn recent_visits() {
        let v = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut r = Vec::new();
        visit(&mut r, r"C:\a", r"C:\b");
        assert_eq!(r, v(&[r"C:\b", r"C:\a"]));
        visit(&mut r, r"C:\b", r"c:\A"); // case-insensitive: moves up, no duplicate
        assert_eq!(r, v(&[r"c:\A", r"C:\b"]));
        let before = r.clone();
        for (old, new) in [(r"C:\b", r"c:\B"), ("", r"C:\x"), (r"C:\b", THIS_PC)] {
            visit(&mut r, old, new); // refresh / restore, fresh pane, shell place: no visit
        }
        assert_eq!(r, before);
        visit(&mut r, THIS_PC, r"D:\"); // leaving a shell place records only the folder
        assert_eq!(r[0], r"D:\");
        assert!(!r.iter().any(|p| p == THIS_PC));
        for k in 0..30 {
            visit(&mut r, r"C:\b", &format!(r"C:\n{k}"));
        }
        assert_eq!((r.len(), r[0].as_str(), r[1].as_str()), (RECENT, r"C:\n29", r"C:\b"));
    }

    // One rule for "the same folder": same_dir and its key form dir_key agree on every pair, and so do ★, the
    // favourites list's mark and the recent list, however the folder was written.
    #[test]
    fn same_folder_one_rule() {
        let pairs = [
            (r"C:\x\", r"c:\X", true),
            (r"E:\", "e:", true),
            (r"C:\a", r"C:\ab", false),
            (r"C:\x", r"C:\x2", false),
            (r"C:\Música", r"c:\MÚSICA", true),
            (r"C:\ΟΔΟΣ", r"c:\οδοσ", true),
            (r"\\nas\Share\", r"\\NAS\share", true),
            ("", "", true),
        ];
        for (a, b, same) in pairs {
            assert_eq!(same_dir(a, b), same, "{a} / {b}");
        }
        let all: Vec<&str> = pairs.iter().flat_map(|p| [p.0, p.1]).collect();
        for a in &all {
            for b in &all {
                assert_eq!(same_dir(a, b), dir_key(a) == dir_key(b), "{a} / {b}");
            }
        }
        // favourites saved with a trailing \ or as a bare drive: ★ and the list's "current folder" say the same
        let s = Session { favs: vec![r"D:\Work\".into(), "D:".into()], ..Default::default() };
        for (here, fav) in [(r"d:\work", true), (r"D:\Work\", true), (r"D:\", true), ("D:", true), (r"D:\Work\Old", false), (r"E:\", false), ("", false)] {
            assert_eq!((s.is_fav(here), fav_here(&s.favs, here).is_some()), (fav, fav), "{here}");
        }
        // toggle_fav's retain: a folder listed twice, written two ways, goes in one press
        let mut favs = vec![r"C:\Work".to_string(), r"c:\work\".into(), r"C:\Work2".into()];
        favs.retain(|f| !same_dir(f, r"C:\Work"));
        assert_eq!(favs, [r"C:\Work2"]);
        // recent folders: no visit to where the pane already is, no second entry
        let mut r = vec![r"C:\Música".to_string()];
        visit(&mut r, r"C:\a", r"C:\a\");
        assert_eq!(r, [r"C:\Música"]);
        visit(&mut r, r"C:\a", r"c:\MÚSICA\");
        assert_eq!(r, [r"c:\MÚSICA\", r"C:\a"]);
        assert_eq!(recent_items(&r, r"C:\Música"), [r"C:\a"]);
    }

    #[test]
    fn recent_survives_restore() {
        let full: Vec<String> = (0..RECENT).map(|k| format!(r"C:\f{k}")).collect();
        let mut r = full.clone();
        // 16 panes come back to their folders, twice (start-up, then a theme / language rebuild)
        for _ in 0..2 {
            for p in &full[..16] {
                visit(&mut r, p, p);
            }
        }
        assert_eq!(r, full);
        let items = recent_items(&r, r"c:\F0");
        assert_eq!(items.len(), RECENT - 1);
        assert_eq!(items.last(), full.last()); // the oldest is still offered
    }

    #[test]
    fn recent_ini() {
        let mut s = Session { recent: vec![r"C:\b".into(), r"\\srv\share".into(), r"C:\a".into()], ..Default::default() };
        s = Session::parse(&s.to_ini());
        assert_eq!(s.recent, [r"C:\b", r"\\srv\share", r"C:\a"]);
        assert!(!s.snapshot().contains("recent="));
        let many: String = (0..30).map(|k| format!("recent=C:\\{k}\n")).collect();
        assert_eq!(Session::parse(&many).recent.len(), RECENT);
    }

    #[test]
    fn ini_write_and_load() {
        let dir = tree("ini", &[]);
        let ini = dir.join("grids.ini");
        let tmp = dir.join("grids.ini.tmp");
        // nothing there: defaults; only qdir.ini: that one
        assert!(load_ini(&dir).unwrap().is_none());
        std::fs::write(dir.join("qdir.ini"), "dark=1\n").unwrap();
        assert_eq!(load_ini(&dir).unwrap().as_deref(), Some("dark=1\n"));
        // the second write wins, round-trips, and leaves no .tmp
        let s = Session { recent: vec![r"C:\a".into()], ..Default::default() };
        write_ini(&ini, "dark=0\n").unwrap();
        write_ini(&ini, &s.to_ini()).unwrap();
        let back = load_ini(&dir).unwrap().unwrap();
        assert_eq!(back, s.to_ini());
        assert_eq!(Session::parse(&back).to_ini(), s.to_ini());
        assert!(!tmp.exists());
        // a grids.ini that cannot be read is an error, not a fall back to qdir.ini / defaults
        std::fs::remove_file(&ini).unwrap();
        std::fs::create_dir(&ini).unwrap();
        assert!(load_ini(&dir).is_err());
        // and a swap that fails reports it and cleans up
        assert!(write_ini(&ini, "dark=1\n").is_err());
        assert!(!tmp.exists() && ini.is_dir());
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_file_write() {
        let dir = tree("sess", &[]);
        let f = dir.join("Work.grids");
        let tmp = dir.join("Work.grids.tmp");
        write_session_file(&f, "panes=1\n").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "panes=1\n");
        assert!(!tmp.exists());
        // something held open without sharing: the swap fails, says so, and the saved file keeps every byte
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
            let (kept, _) = write_session_file(&f, "panes=2\n").unwrap_err();
            drop(held);
            assert!(kept && !tmp.exists());
            assert_eq!(std::fs::read(&f).unwrap(), b"panes=1\n");
        }
        // no new file can be made there (the .tmp name is taken): written in place, as before
        std::fs::create_dir(&tmp).unwrap();
        write_session_file(&f, "panes=3\n").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "panes=3\n");
        std::fs::remove_dir(&tmp).unwrap();
        // a folder in the way: an error, nothing left behind, and not "the saved file is unchanged"
        let d = dir.join("Dir.grids");
        std::fs::create_dir(&d).unwrap();
        assert!(matches!(write_session_file(&d, "x"), Err((false, _))));
        assert!(d.is_dir() && !dir.join("Dir.grids.tmp").exists());
        _ = std::fs::remove_dir_all(&dir);
    }

    // A fresh folder under %TEMP% holding `files` (relative path, size).
    fn tree(name: &str, files: &[(String, usize)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("grids-test-{}-{name}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        for (f, n) in files {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, vec![0u8; *n]).unwrap();
        }
        root
    }

    fn many(prefix: &str, count: usize, size: usize) -> Vec<(String, usize)> {
        (0..count).map(|k| (format!("{prefix}{k}.bin"), size)).collect()
    }

    #[test]
    fn folder_size_walk() {
        use std::cell::Cell;
        let never = || false;
        let mut quiet = |_, _| {};
        let root = tree("walk", &[("a.bin".into(), 100), (r"sub\b.bin".into(), 20), (r"sub\deep\c.bin".into(), 3)]);
        assert_eq!(dir_bytes(&root, &never, &never, &mut quiet), Some((123, false)));
        assert_eq!(dir_bytes(&root.join("missing"), &never, &never, &mut quiet), Some((0, true)));
        // a junction pointing back up is not followed
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(root.join(r"sub\loop")).arg(&root).output();
        assert!(made.is_ok_and(|o| o.status.success()) && root.join(r"sub\loop\a.bin").exists());
        assert_eq!(dir_bytes(&root, &never, &never, &mut quiet), Some((123, false)));
        // a stop mid-walk gives no total
        let calls = Cell::new(0);
        let later = || {
            calls.set(calls.get() + 1);
            calls.get() > 2
        };
        assert_eq!(dir_bytes(&root, &later, &never, &mut quiet), None);

        // many files, no subfolders: a copy that starts and ends between status ticks only pauses the walk
        let flat = tree("flat", &many("f", 300, 2));
        let seen = Cell::new(0);
        let copying = || {
            seen.set(seen.get() + 1);
            (100..103).contains(&seen.get())
        };
        assert_eq!(dir_bytes(&flat, &never, &copying, &mut quiet), Some((600, false)));
        assert!(seen.get() > 300);
        // a cancel still gets through while paused
        let paused = Cell::new(0);
        let copy_on = || {
            paused.set(paused.get() + 1);
            paused.get() > 50
        };
        let cancel = || paused.get() > 52;
        assert_eq!(dir_bytes(&flat, &cancel, &copy_on, &mut quiet), None);
        assert!(paused.get() < 60);
        // progress comes with the running total
        let big = tree("big", &many("g", 2100, 1));
        let mut last = 0;
        let mut progress = |b, _| last = b;
        assert_eq!(dir_bytes(&big, &never, &never, &mut progress), Some((2100, false)));
        assert!(last >= 2000);

        // F5 after a file was added: the same selection is summed again
        let mut job = SizeJob::default();
        let target = vec![flat.to_string_lossy().into_owned()];
        assert!(job.want(&target, false));
        assert!(job.publish(job.gen, 600, true, false, 0));
        std::fs::write(flat.join("new.bin"), [0u8; 50]).unwrap();
        assert!(!job.want(&target, false));
        job.want(&[], true); // what resum_sizes does
        assert!(job.want(&target, false) && !job.done);
        assert_eq!(dir_bytes(&flat, &never, &never, &mut quiet), Some((650, false)));
        for r in [root, flat, big] {
            _ = std::fs::remove_dir_all(r);
        }
    }

    #[test]
    fn selection_paths_step() {
        let ms = Duration::from_millis;
        // the same selection (only the item count, filter or a copy changed): no shell calls
        let big = BIG_SEL as i32 + 1;
        assert_eq!(sel_step(true, 50_000, None), SelStep::Reuse);
        assert_eq!(sel_step(true, 5, Some(ms(0))), SelStep::Reuse);
        // up to BIG_SEL (2000) items: gathered at once, as before
        assert_eq!(sel_step(false, 1, None), SelStep::Collect);
        assert_eq!(sel_step(false, 2000, None), SelStep::Collect);
        // a bigger one (2001+) that just changed waits until the same key stayed for SEL_REST
        assert_eq!(sel_step(false, 2001, None), SelStep::Wait);
        assert_eq!(sel_step(false, big, Some(ms(249))), SelStep::Wait);
        assert_eq!(sel_step(false, big, Some(SEL_REST)), SelStep::Collect);
        assert_eq!(sel_step(false, big, Some(ms(300))), SelStep::Collect);
    }

    #[test]
    fn folder_size_job() {
        let (a, b) = (vec![r"C:\a".to_string()], vec![r"C:\b".to_string()]);
        let mut j = SizeJob::default();
        assert!(j.want(&a, false));
        let g = j.gen;
        assert!(!j.want(&a, false)); // same target: keeps running
        assert!(j.publish(g, 10, true, false, 4) && j.done && j.cloud == 4);
        assert!(!j.want(&a, false) && j.done && j.bytes == 10 && j.cloud == 4); // and keeps its result
        assert!(!j.want(&a, true)); // a copy starts: cancelled
        assert!(!j.publish(g, 99, true, false, 99) && j.bytes == 10 && j.cloud == 4); // the old walk's result is dropped
        assert!(j.want(&a, false) && j.bytes == 0 && j.cloud == 0 && !j.done); // the copy ended: summed again
        assert!(!j.want(&[], false) && j.target.is_empty()); // no folders: cancelled
        assert!(j.want(&a, false));
        let g = j.gen;
        assert!(j.want(&b, false) && j.gen != g);
        assert!(!j.publish(g, 5, false, false, 0));
        assert!(j.publish(j.gen, 5, false, true, 0) && j.partial);
    }

    // Selected files are checked again without a blink: the last size stays until a whole new one is in.
    #[test]
    fn file_size_again() {
        let local = |_: &str| true;
        let later = || Instant::now() + SIZE_AGAIN;
        let files = |n: usize| (0..n).map(|k| format!(r"C:\{k}.mp4")).collect::<Vec<_>>();
        let counted = |n: usize| {
            let mut j = SizeJob::default();
            j.want(&files(n), false);
            j.publish(j.gen, 10, true, false, 4);
            j
        };
        assert!(!SizeJob::default().again(later(), local)); // nothing selected
        let mut j = SizeJob::default();
        j.want(&files(1), false);
        assert!(!j.again(later(), local)); // still being counted
        assert!(!counted(1).again(Instant::now(), local)); // counted just now
        assert!(!counted(SIZE_AGAIN_MAX + 1).again(later(), local) && counted(SIZE_AGAIN_MAX).again(later(), local));
        assert!(!counted(2).again(later(), |p| p != r"C:\1.mp4")); // one of them on a share
        let mut j = counted(1);
        j.dirs = true;
        assert!(!j.again(later(), local)); // a folder

        let mut j = counted(1);
        assert!(j.again(later(), local) && j.quiet);
        assert!(j.done && (j.bytes, j.cloud) == (10, 4)); // the size stays shown
        let g = j.gen;
        assert!(!j.again(later() + SIZE_AGAIN, local) && j.gen == g); // one check at a time, however slow
        assert!(!j.publish(g, 3, false, false, 0) && j.done && j.bytes == 10); // its progress isn't shown
        assert!(j.publish(g, 25, true, false, 0) && j.done && !j.quiet && (j.bytes, j.cloud) == (25, 0));
        // the file can't be read for a moment: the whole size stays, and the next check still comes
        assert!(!j.again(Instant::now(), local) && j.again(later(), local));
        assert!(!j.publish(j.gen, 0, true, true, 0) && !j.quiet && !j.partial && j.bytes == 25);
        assert!(!j.again(Instant::now(), local) && j.again(later(), local));
        // another selection, or a copy, while a check runs: its result is dropped
        let g = j.gen;
        assert!(j.want(&files(2), false) && !j.quiet && !j.done);
        assert!(!j.publish(g, 99, true, false, 0) && j.bytes == 0);
        let mut j = counted(1);
        assert!(j.again(later(), local));
        let g = j.gen;
        assert!(!j.want(&files(1), true) && !j.quiet && j.at.is_none());
        assert!(!j.publish(g, 99, true, false, 0) && j.bytes == 10);
    }

    #[test]
    fn peek_newest_only() {
        let req = |p: &str| Some(PeekReq { path: p.into(), w: 10, h: 10, hwnd: 0, plain: false, fetch: false, tail: false });
        let pix = || Peeked { body: Body::Pic(Pix { w: 1, h: 1, bgra: vec![0; 4] }), icon: -1, meta: Vec::new(), cloud: false };
        let card = || Peeked { body: Body::Card { icon: None, rows: Vec::new() }, icon: -1, meta: Vec::new(), cloud: false };
        let mut j = PeekJob::new();
        j.want(req("a"));
        let a = j.gen;
        j.want(req("b")); // arrow pressed before a's picture came
        assert!(!j.publish(a, pix()) && j.done.is_none()); // a's picture is dropped
        assert!(j.publish(j.gen, card()) && matches!(j.done, Some(Peeked { body: Body::Card { .. }, .. }))); // b: the facts only
        let b = j.gen;
        j.want(None); // closed
        assert!(j.gen != b && j.req.is_none() && j.done.is_none());
        assert!(!j.publish(b, pix()) && j.done.is_none());
        // a zoom's sharper pictures belong to the item they were made for
        j.want(req("c"));
        let z = Sharp { gen: j.gen, pdf: false, pages: vec![0], w: 20, h: 20 };
        j.want_sharp(Some(z.clone()));
        let seq = j.zseq;
        assert_eq!(j.zoom, Some((seq, z)));
        j.sharp.push((0, Pix { w: 1, h: 1, bgra: vec![0; 4] }));
        j.want_sharp(None); // back to fit
        assert!(j.zseq != seq && j.zoom.is_none() && j.sharp.is_empty());
        j.sharp.push((0, Pix { w: 1, h: 1, bgra: vec![0; 4] }));
        j.sheet = true; // a video's scenes were up
        j.want(req("d"));
        assert!(j.zoom.is_none() && j.sharp.is_empty() && !j.sheet);
    }

    #[test]
    fn peek_alpha() {
        let mut photo = [10u8, 20, 30, 0, 40, 50, 60, 0];
        fix_alpha(&mut photo);
        assert_eq!(photo, [10u8, 20, 30, 255, 40, 50, 60, 255]);
        let mut icon = [0u8, 0, 0, 0, 40, 50, 60, 128];
        fix_alpha(&mut icon);
        assert_eq!(icon, [0u8, 0, 0, 0, 40, 50, 60, 128]); // real alpha: kept, transparent corners too
    }

    #[test]
    fn peek_checker_squares() {
        for c in CHECKER {
            assert!(contrast(c, 0x000000) >= 3.0 && contrast(c, 0xFFFFFF) >= 3.0, "{c:06X}");
        }
        for cell in [1, 8, 12] {
            let p = checker_pix(cell);
            assert_eq!((p.w, p.h, p.bgra.len()), (cell * 2, cell * 2, (cell * cell * 16) as usize));
            for (i, q) in p.bgra.chunks_exact(4).enumerate() {
                let (x, y) = (i as i32 % p.w, i as i32 / p.w);
                let c = CHECKER[((x / cell + y / cell) % 2) as usize];
                assert_eq!(q, [c as u8, (c >> 8) as u8, (c >> 16) as u8, 255], "{cell}: {x},{y}");
            }
        }
    }

    // A picture 16 px each of clear, half-clear white and solid colour: the squares show through the first two only,
    // from the picture's corner wherever the buffer starts (all of the window, or just the stage for a GIF's frame).
    #[test]
    fn peek_checker_behind_clear_parts() {
        let (cell, bg, solid) = (8, 0x1C1D20, 0x3050C0u32);
        let row = |x: i32| match x / 16 {
            0 => [0u8; 4],
            1 => [128; 4],
            _ => (solid | 0xFF00_0000).to_le_bytes(),
        };
        let pic = Pix { w: 48, h: 32, bgra: (0..48 * 32).flat_map(|i| row(i % 48)).collect() };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bmp = pix_bitmap(&Pix { w: 128, h: 128, bgra: vec![0; 128 * 128 * 4] }).expect("DIB");
            let old = SelectObject(dc, bmp.into());
            let stage = RECT { left: 56, top: 40, right: 120, bottom: 100 };
            for org in [(0, 0), (48, 32), (51, 37)] {
                _ = SetWindowOrgEx(dc, org.0, org.1, None);
                for (left, top) in [(60, 45), (41, 27)] {
                    fill(dc, RECT { left: org.0, top: org.1, right: org.0 + 128, bottom: org.1 + 128 }, bg);
                    let to = RECT { left, top, right: left + pic.w, bottom: top + pic.h };
                    let (x0, y0) = (stage.left.max(left), stage.top.max(top));
                    _ = SetBrushOrgEx(dc, 3, 5, None);
                    checker(dc, to, stage, cell);
                    let mut kept = POINT::default();
                    _ = SetBrushOrgEx(dc, 0, 0, Some(&mut kept));
                    assert_eq!((kept.x, kept.y), (3, 5)); // put back
                    for (x, y) in [(x0 - 1, y0), (x0, y0 - 1), (to.right, y0), (x0, to.bottom)] {
                        assert_eq!(GetPixel(dc, x, y), cref(bg), "{org:?} {x},{y}"); // nothing outside
                    }
                    draw_pix(dc, to, to, &pic);
                    for y in y0..to.bottom {
                        for x in x0..to.right {
                            let (u, v) = (x - left, y - top);
                            let square = CHECKER[((u / cell + v / cell) % 2) as usize];
                            let got = GetPixel(dc, x, y);
                            match u / 16 {
                                0 => assert_eq!(got, cref(square), "{org:?} {u},{v}"),
                                1 => {
                                    let want = 128 + (square & 0xFF) * 127 / 255;
                                    assert!((got.0 & 0xFF).abs_diff(want) <= 2, "{org:?} {u},{v}: {:06X}", got.0);
                                }
                                _ => assert_eq!(got, cref(solid), "{org:?} {u},{v}"),
                            }
                        }
                    }
                }
            }
            // no width, or wholly off the stage: nothing is painted
            fill(dc, stage, bg);
            checker(dc, RECT { left: 70, top: 50, right: 70, bottom: 60 }, stage, cell);
            checker(dc, RECT { left: 51, top: 37, right: 56, bottom: 60 }, stage, cell);
            assert_eq!((GetPixel(dc, 70, 55), GetPixel(dc, 56, 45)), (cref(bg), cref(bg)));
            SelectObject(dc, old);
            _ = DeleteObject(bmp.into());
            _ = DeleteDC(dc);
        }
    }

    #[test]
    fn human_unit_boundaries() {
        // just under the next unit shows as "1.0" of it, never "1024.0" of the one below
        let table: [(u64, &str); 12] = [
            (0, "0 B"),
            (1023, "1023 B"),
            (1024, "1.0 KB"),
            (1_048_524, "1023.9 KB"),
            (1_048_525, "1.0 MB"),
            (1_048_575, "1.0 MB"),
            (1_073_689_395, "1023.9 MB"),
            (1_073_689_396, "1.0 GB"),
            ((1 << 30) - 1, "1.0 GB"),
            ((1 << 40) - 1, "1.0 TB"),
            (1 << 40, "1.0 TB"),
            (5 << 40, "5.0 TB"),
        ];
        for (b, want) in table {
            assert_eq!(human(b), want, "{b}");
        }
        assert!(human(u64::MAX).ends_with(" TB")); // TB is the top unit, no panic

        // property: sizes up to 2^50 around every unit edge and at random never print "1024.0 X" below TB,
        // and a bigger size never gets a smaller unit
        let units = ["B", "KB", "MB", "GB", "TB"];
        let mut sizes: Vec<u64> = Vec::new();
        for e in 10..=50 {
            let edge = 1u64 << e;
            sizes.extend((0..64).flat_map(|d| [edge - d, edge + d]));
        }
        for k in 1..=3 {
            let t = (1023.95 * 1024f64.powi(k)) as u64;
            sizes.extend(t - 3..=t + 3);
        }
        let mut x = 0x9E37_79B9_7F4A_7C15u64; // fixed-seed xorshift
        for _ in 0..5000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            // 50 random bits shifted down 0..=40 places, so B..TB all get random sizes (not ~all TB)
            sizes.push((x >> 14) >> (x % 41));
        }
        sizes.sort_unstable();
        sizes.dedup();
        let mut last = 0;
        for b in sizes {
            let s = human(b);
            let (num, unit) = s.rsplit_once(' ').unwrap();
            let u = units.iter().position(|&n| n == unit).unwrap();
            assert!(u == 4 || !num.starts_with("1024.0"), "{b} -> {s}");
            assert!(u >= last, "{b} -> {s}");
            last = u;
        }
    }

    #[test]
    fn folder_size_text() {
        let kb = human(1024);
        // running: a folder met shows "calculating", bytes so far show with "…"
        assert_eq!(size_text(false, Some((0, false, false, true)), false, None, 0), " (calculating…)");
        assert_eq!(size_text(true, Some((0, false, false, true)), false, None, 0), " (계산 중…)");
        assert_eq!(size_text(false, Some((2048, false, false, true)), false, None, 0), format!(" ({}…)", human(2048)));
        assert_eq!(size_text(false, Some((2048, false, false, false)), false, None, 0), format!(" ({}…)", human(2048)));
        // files only, nothing summed yet: nothing shows (no blink on a local disk)
        assert_eq!(size_text(false, Some((0, false, false, false)), false, None, 0), "");
        assert_eq!(size_text(false, Some((0, false, false, false)), true, None, 0), "");
        // done
        assert_eq!(size_text(false, Some((1024, true, false, true)), false, None, 0), format!(" ({kb})"));
        assert_eq!(size_text(false, Some((1024, true, true, true)), false, None, 0), format!(" ({kb}, partial)"));
        assert_eq!(size_text(false, Some((0, true, false, true)), false, None, 0), format!(" ({})", human(0)));
        // something missed while collecting the selection isn't shown as a full total
        assert_eq!(size_text(false, Some((1024, true, false, true)), true, None, 0), format!(" ({kb}, partial)"));
        assert_eq!(size_text(true, Some((1024, true, false, true)), true, None, 0), format!(" ({kb}, 일부만)"));
        assert_eq!(size_text(false, Some((1024, true, false, false)), false, None, 0), format!(" ({kb})"));
        assert_eq!(size_text(false, Some((1024, true, false, false)), true, None, 0), format!(" ({kb}, partial)"));
        assert_eq!(size_text(false, Some((0, true, false, false)), false, None, 0), "");
        assert_eq!(size_text(false, Some((0, true, true, false)), false, None, 0), " (size unknown)");
        // no file system path at all (This PC, the bin, inside a zip): no job, done at once
        assert_eq!(size_text(false, None, true, None, 0), " (size unknown)");
        assert_eq!(size_text(true, None, true, None, 0), " (크기 모름)");
        assert_eq!(size_text(false, None, false, None, 0), "");
    }

    #[test]
    fn folder_size_text_cloud() {
        let (gb, mb) = (human(3 << 30), human(900 << 20));
        // counted to the end: the online-only part follows the total
        assert_eq!(size_text(false, Some((3 << 30, true, false, true)), false, None, 900 << 20), format!(" ({gb} · {mb} online-only)"));
        assert_eq!(size_text(true, Some((3 << 30, true, false, false)), false, None, 900 << 20), format!(" ({gb} · {mb} 온라인 전용)"));
        assert_eq!(size_text(false, Some((3 << 30, true, false, true)), false, None, 3 << 30), format!(" ({gb} · all online-only)"));
        assert_eq!(size_text(true, Some((3 << 30, true, false, true)), false, None, 3 << 30), format!(" ({gb} · 모두 온라인 전용)"));
        // partial: never "all", the amount and "partial" both show
        assert_eq!(size_text(false, Some((3 << 30, true, true, true)), false, None, 3 << 30), format!(" ({gb} · {gb} online-only, partial)"));
        assert_eq!(size_text(true, Some((3 << 30, true, false, true)), true, None, 900 << 20), format!(" ({gb} · {mb} 온라인 전용, 일부만)"));
        // while counting, and while recounting a folder known before: as before, no cloud part
        assert_eq!(size_text(false, Some((2048, false, false, true)), false, None, 1024), format!(" ({}…)", human(2048)));
        assert_eq!(size_text(true, Some((0, false, false, true)), false, Some(5 << 30), 1024), format!(" (지난번 {} · 다시 세는 중…)", human(5 << 30)));
    }

    #[test]
    fn folder_size_text_last() {
        let gb = human(5 << 30);
        // counted again: the last full count shows as is, from the first look (no folder met yet, nothing summed)
        assert_eq!(size_text(false, Some((0, false, false, false)), false, Some(5 << 30), 0), format!(" (last {gb} · recounting…)"));
        assert_eq!(size_text(true, Some((0, false, false, true)), false, Some(5 << 30), 0), format!(" (지난번 {gb} · 다시 세는 중…)"));
        // bytes so far don't replace it, even past it (the folder grew): it stays the last count
        assert_eq!(size_text(false, Some((6 << 30, false, false, true)), false, Some(5 << 30), 0), format!(" (last {gb} · recounting…)"));
        // done: the new count only
        assert_eq!(size_text(false, Some((1024, true, false, true)), false, Some(5 << 30), 0), format!(" ({})", human(1024)));
        assert_eq!(size_text(true, Some((1024, true, true, true)), false, Some(5 << 30), 0), format!(" ({}, 일부만)", human(1024)));
        assert_eq!(size_text(false, None, false, Some(5 << 30), 0), "");
    }

    #[test]
    fn size_memo_keeps_the_newest() {
        let mut m = SizeMemo::new();
        m.put(r"C:\Data\Big", 100, false);
        // any case finds it; a new count replaces it
        assert_eq!(m.get(r"c:\data\BIG"), Some((100, false)));
        m.put(r"c:\data\big", 200, true);
        assert_eq!(m.get(r"C:\Data\Big"), Some((200, true)));
        // past the cap the oldest goes; one noted again moved to the back and stays
        for k in 0..SIZE_MEMO_MAX {
            m.put(&format!(r"C:\f{k}"), k as u64, false);
            if k == 0 {
                m.put(r"C:\Data\Big", 300, false);
            }
        }
        assert_eq!(m.get(r"C:\f0"), None);
        assert_eq!(m.get(r"C:\Data\Big"), Some((300, false)));
        assert_eq!(m.get(r"C:\f1"), Some((1, false)));
        assert_eq!(m.get(&format!(r"C:\f{}", SIZE_MEMO_MAX - 1)), Some((SIZE_MEMO_MAX as u64 - 1, false)));
        // now Big is the oldest: f1 noted again and one more push it out
        m.put(r"C:\f1", 11, false);
        m.put(r"C:\new", 1, false);
        assert_eq!(m.get(r"C:\Data\Big"), None);
        assert_eq!(m.get(r"C:\f1"), Some((11, false)));
        assert_eq!(m.get(r"C:\f2"), Some((2, false)));
        m.clear();
        assert_eq!(m.get(r"C:\f1"), None);
    }

    #[test]
    fn size_memo_from_the_worker() {
        let mut m = SizeMemo::new();
        let one = [r"C:\Data".to_string()];
        // one folder counted to the end is noted
        memo_result(&mut m, &one, 42, false, true);
        assert_eq!(m.get(r"c:\data"), Some((42, false)));
        // more than one item: nothing noted, nothing dropped
        memo_result(&mut m, &[r"C:\Data".to_string(), r"C:\x".to_string()], 7, false, true);
        assert_eq!(m.get(r"C:\Data"), Some((42, false)));
        memo_result(&mut m, &[], 0, false, false);
        assert_eq!(m.get(r"C:\Data"), Some((42, false)));
        // no longer a folder (gone, a file of that name, unreadable): what was noted goes
        memo_result(&mut m, &one, 0, true, false);
        assert_eq!(m.get(r"C:\Data"), None);
    }

    #[test]
    fn free_space_volume() {
        assert_eq!(vol_key(r"C:\Users\Public").as_deref(), Some("c:"));
        assert_eq!(vol_key(r"c:\").as_deref(), Some("c:"));
        assert_eq!(vol_key(r"\\NAS\Share\docs").as_deref(), Some(r"\\nas\share"));
        assert_eq!(vol_key(r"\\nas\share"), vol_key(r"\\NAS\SHARE\x\y"));
        assert_ne!(vol_key(r"\\nas\a\x"), vol_key(r"\\nas\b\x"));
        assert_eq!(vol_key("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), None);
        assert_eq!(vol_key(""), None);
    }

    // Status line zones: the middle zone gives way first, then the items zone (down to min_head), then the
    // drive loses its bar, then its total; the note chip stays in front, at most half the line.
    #[test]
    fn status_line_fit() {
        let fit = |right, note, mid| status_fit(0, right, 12, 60, note, 200, mid, &[250, 180, 120]);
        // wide: everything at full width, the drive at the right end with its bar
        let f = fit(1000, Some(100), Some(150));
        assert_eq!(f, StatusFit { note: Some((0, 100)), head: (112, 312), mid: Some((324, 474)), drive: Some((750, 1000, 0)) });
        // narrower: the middle zone goes, the items zone is cut, the bar stays
        let f = fit(500, Some(100), Some(150));
        assert_eq!(f, StatusFit { note: Some((0, 100)), head: (112, 238), mid: None, drive: Some((250, 500, 0)) });
        // a middle zone cut short but still readable
        assert_eq!(fit(562, None, Some(150)).mid, Some((212, 300)));
        // narrow: no bar
        let f = fit(300, None, Some(150));
        assert_eq!(f, StatusFit { note: None, head: (0, 108), mid: None, drive: Some((120, 300, 1)) });
        // very narrow: the short form, cut to half of the room
        let f = fit(150, None, None);
        assert_eq!(f, StatusFit { note: None, head: (0, 75), mid: None, drive: Some((87, 150, 2)) });
        // nothing left: no drive, nothing negative
        let f = fit(10, None, Some(50));
        assert_eq!(f, StatusFit { note: None, head: (0, 10), mid: None, drive: None });
        // a long note (a missing folder's path) takes what the items and the full drive zone leave over
        let f = fit(1000, Some(900), None);
        assert_eq!(f, StatusFit { note: Some((0, 526)), head: (538, 738), mid: None, drive: Some((750, 1000, 0)) });
        // ... but at least half the line when they need more
        assert_eq!(fit(600, Some(900), None).note, Some((0, 300)));
        // no drive zone (copying, a shell place): the items zone runs to the end
        assert_eq!(status_fit(0, 1000, 12, 60, None, 2000, Some(100), &[]), StatusFit { note: None, head: (0, 1000), mid: None, drive: None });
        // a short items text never pushes the drive into a smaller form
        assert_eq!(status_fit(0, 300, 12, 60, None, 40, None, &[248]).drive, Some((52, 300, 0)));
        // an edit's hint gets only what the items, middle and full drive zones leave: 1000 - 12 - (200 + 162 + 262)
        let room = hint_room(0, 1000, 12, 200, Some(150), Some(250));
        assert_eq!(room, 364);
        let f = fit(1000, Some(room), Some(150));
        assert_eq!((f.head.1 - f.head.0, f.mid.map(|m| m.1 - m.0), f.drive.map(|d| d.2)), (200, Some(150), Some(0)), "nothing cut");
        assert_eq!(hint_room(0, 400, 12, 200, Some(150), Some(250)), 0); // no room: no hint
    }

    // The bubble with the whole note: only for one cut short, under the mouse or by itself for a failure, and once
    // closed it stays away until the mouse comes back or another failure is said.
    #[test]
    fn cut_note_bubble() {
        // cut by width: all of it, a px short, left out
        assert_eq!([Some((4, 104)), Some((4, 103)), None].map(|got| note_cut(100, got)), [false, true, true]);
        // a long note at half the line (status_line_fit)
        assert!(note_cut(900, status_fit(0, 600, 12, 60, Some(900), 200, None, &[250]).note));

        let t = Instant::now();
        let (fail, next) = (Some(t), Some(t + Duration::from_secs(1)));
        let idle = NoteLook { cut: true, hovered: false, warn: None, up: None, held: false };
        let mouse = NoteLook { hovered: true, ..idle };
        let warn = NoteLook { warn: fail, ..idle };
        let first = |look| note_tip_step(&mut NoteTip::default(), look);
        assert!(!first(idle)); // a plain note waits for the mouse
        assert!(first(mouse) && first(warn));
        for look in [mouse, warn] {
            assert!(!first(NoteLook { cut: false, ..look })); // all of it on the line
            assert!(!first(NoteLook { held: true, ..look })); // a menu open
            assert!(!first(NoteLook { up: Some(false), ..look })); // another bubble up
        }

        // stays while the mouse does, goes with it, comes back with it
        let mut tip = NoteTip::default();
        let up = Some(true);
        assert!(note_tip_step(&mut tip, mouse));
        assert!(note_tip_step(&mut tip, NoteLook { up, ..mouse }));
        assert!(!note_tip_step(&mut tip, NoteLook { up, ..idle }));
        assert!(note_tip_step(&mut tip, mouse));
        // closed by a click (its menu opens) or a key: not again until the mouse has left
        assert!(!note_tip_step(&mut tip, NoteLook { held: true, ..mouse }));
        assert!(!note_tip_step(&mut tip, mouse));
        assert!(!note_tip_step(&mut tip, idle));
        assert!(note_tip_step(&mut tip, mouse));

        // a failure's closed: not for the same note, for the mouse or the next failure yes
        let mut tip = NoteTip::default();
        assert!(note_tip_step(&mut tip, warn));
        assert!(!note_tip_step(&mut tip, warn));
        assert!(!note_tip_step(&mut tip, warn));
        assert!(note_tip_step(&mut tip, NoteLook { hovered: true, ..warn }));
        assert!(!note_tip_step(&mut tip, NoteLook { up, ..warn }));
        assert!(note_tip_step(&mut tip, NoteLook { warn: next, ..idle }));
        // closed by the very key that failed anew: the new one shows
        assert!(note_tip_step(&mut tip, warn));
        // hidden by a menu, not closed: back after it
        assert!(!note_tip_step(&mut tip, NoteLook { up, held: true, ..warn }));
        assert!(note_tip_step(&mut tip, warn));
    }

    #[test]
    fn status_line_for_screen_readers() {
        let st = StatusLine {
            note: Some("No match: *.tmp".into()),
            hint: false,
            warn: true,
            head: format!("12 items{ZONE_DOT}3 selected"),
            mid: vec!["Filter pdf".into()],
            drive: Some(("C:".into(), 1 << 30, 4 << 30)),
        };
        let words = status_speech(&st);
        assert!(words.starts_with("No match: *.tmp, 12 items, 3 selected, Filter pdf, C: "), "{words}"); // the note is heard first
        assert!(words.contains("1.0 GB") && words.contains("4.0 GB") && !words.contains('·'), "{words}");
        // no note, nothing in the middle, no drive: no empty pieces
        let st = StatusLine { head: "0 items".into(), ..Default::default() };
        assert_eq!(status_speech(&st), "0 items");
    }

    // A failure's note is marked by its end time: a note set since, an expired one or none is plain.
    #[test]
    fn warning_note_mark() {
        let t = Instant::now() + Duration::from_secs(5);
        let note = ("No match: *.tmp".to_string(), t);
        assert!(note_is_warn(Some(&note), Some(t)));
        let later = ("Path copied".to_string(), t + Duration::from_millis(1)); // set over it (Key Promoter tip, copy)
        assert!(!note_is_warn(Some(&later), Some(t)));
        assert!(!note_is_warn(None, Some(t))); // expired: update_status dropped it
        assert!(!note_is_warn(Some(&note), None)); // a plain note (set_note)
    }

    // The note chip: its words read on it, its ⚠ shows on it, and in the light and dark themes a failure's chip
    // differs from every plain one; under high contrast the ⚠ alone may tell them apart.
    #[test]
    fn warning_note_chip() {
        let sys = |face, face_text, window, window_text, gray, hl, hl_text| SysColors { face, face_text, window, window_text, gray, hl, hl_text };
        let hc = [
            sys(0x202020, 0xFFFFFF, 0x202020, 0xFFFFFF, 0xA6A6A6, 0x8EE3F0, 0x263B50), // aquatic
            sys(0xFFFAEF, 0x3D3D3D, 0xFFFAEF, 0x3D3D3D, 0x676767, 0x903909, 0xFFF5E3), // desert
            sys(0x000000, 0xFFFFFF, 0x000000, 0xFFFFFF, 0x3FF23F, 0x1AEBFF, 0x000000), // hc black
            sys(0xFFFFFF, 0x000000, 0xFFFFFF, 0x000000, 0x600000, 0x37006E, 0xFFFFFF), // hc white
            sys(0x000000, 0xFFFFFF, 0x000000, 0xFFFFFF, 0xA6A6A6, 0x0000C0, 0xFFFFFF), // made up: a dark blue highlight on black
        ];
        let mut pals: Vec<Palette> = THEMES.map(|t| *t.1).to_vec();
        pals.extend(hc.iter().map(hc_palette));
        for (k, p) in pals.iter().enumerate() {
            for (name, c) in p.accents {
                for warn in [false, true] {
                    let (fill, ink) = note_chip_colors(p, c, warn);
                    assert!(contrast(p.text, fill) >= 4.5, "{k} {name} {warn}: text on {fill:06X}");
                    assert!(contrast(ink, fill) >= 3.0, "{k} {name} {warn}: ⚠ {ink:06X} on {fill:06X}");
                }
                if k < THEMES.len() {
                    assert_ne!(note_chip_colors(p, c, true).0, note_chip_colors(p, c, false).0, "{k} {name}");
                }
            }
        }
        // where the highlight fades into the chip the ⚠ takes the text colour
        let p = hc_palette(&hc[4]);
        assert_eq!(note_chip_colors(&p, p.warn, true).1, p.text);
        assert_eq!(note_chip_colors(&LIGHT, LIGHT.accents[0].1, true).1, LIGHT.warn);
    }

    #[test]
    fn drive_usage_bar() {
        assert_eq!(drive_use(500, 0), None); // no total: no bar
        assert_eq!(drive_use(0, 0), None);
        assert_eq!(drive_use(101, 1000), Some((0.899, false))); // 89.9% used
        assert_eq!(drive_use(100, 1000), Some((0.9, true))); // 90%
        assert_eq!(drive_use(0, 1000), Some((1.0, true)));
        assert_eq!(drive_use(1000, 1000), Some((0.0, false)));
        assert_eq!(drive_use(2000, 1000), Some((0.0, false))); // more free than total (quota): empty, not negative
        let tb = 1u64 << 40;
        assert_eq!(drive_use(tb / 10, tb).map(|u| u.1), Some(true));
        assert_eq!(drive_use(tb / 10 + 1, tb).map(|u| u.1), Some(false));
        // the bar reads on its track in every theme and colour; a full drive is the theme's red
        for (_, p, _) in THEMES {
            for (name, c) in p.accents {
                assert!(contrast(bar_fill(p, c, false), p.line) >= 1.5, "{name}");
                assert_eq!(bar_fill(p, c, true), p.warn);
            }
            assert_eq!(bar_fill(p, p.line, false), p.sub); // a custom colour equal to the track
            assert_eq!(bar_fill(p, p.warn, false), p.sub); // a custom colour equal to the warning red
        }
    }

    // The bars under the drive buttons: their length (shared with the status line), colours and tooltip words.
    #[test]
    fn drive_button_bar() {
        let len = |free, total| drive_use(free, total).map(|(u, _)| bar_len(40, u));
        assert_eq!(len(1000, 1000), Some(0)); // empty
        assert_eq!(len(999_999, 1_000_000), Some(1)); // one byte used: still 1 px
        assert_eq!(len(500, 1000), Some(20));
        assert_eq!(len(0, 1000), Some(40)); // full
        assert_eq!(len(0, 0), None); // no total: no bar, the button as before
        assert_eq!((bar_len(0, 0.5), bar_len(-3, 1.0), bar_len(10, 0.0)), (0, 0, 0)); // a button too narrow: nothing
        // 90% used is red, just under it is not, on the active drive and the others alike
        for marked in [false, true] {
            let fill = |free| drive_bar_colors(&LIGHT, LIGHT.accents[0].1, marked, drive_use(free, 1000).unwrap().1).1;
            assert_eq!(fill(100), LIGHT.warn);
            assert_ne!(fill(101), LIGHT.warn);
        }
        for (_, p, _) in THEMES {
            for (name, c) in p.accents {
                let (track, ink) = drive_bar_colors(p, c, true, false);
                assert!(contrast(ink, track) >= 1.5, "{name}"); // the fill reads on the tinted track
                assert_ne!(track, p.line, "{name}"); // and the active drive's track is not the others'
            }
            assert_eq!(drive_bar_colors(p, p.accents[0].1, true, false).1, p.accents[0].1); // Sky: the selection colour itself
            let (track, ink) = drive_bar_colors(p, p.accents[0].1, false, false);
            assert_eq!((track, ink), (p.line, p.sub)); // the others: grey on the line
        }
        // high contrast: the selection colour is the warning one, so the active drive's usual fill is not red
        let hc = hc_palette(&SysColors { face: 0, face_text: 0xFFFFFF, window: 0, window_text: 0xFFFFFF, gray: 0x3FF23F, hl: 0x1AEBFF, hl_text: 0 });
        assert_ne!(drive_bar_colors(&hc, hc.warn, true, false).1, drive_bar_colors(&hc, hc.warn, true, true).1);
        let (gb, tb) = (120u64 << 30, 512u64 << 30);
        assert_eq!(space_words(false, gb, tb), "120.0 GB free of 512.0 GB");
        assert_eq!(space_words(true, gb, tb), "남은 공간 120.0 GB / 전체 512.0 GB");
        let tip = drive_tip(b'C', 3, Some((gb, tb)), false);
        assert!(tip.starts_with(&format!("{} (C:) · ", tr("Local disk", "로컬 디스크"))) && tip.contains(" — "), "{tip}");
        assert_eq!(drive_tip(b'C', 3, Some((gb, 0)), false), drive_tip(b'C', 3, None, false)); // no total: no words
        let tip = drive_tip(b'E', 2, None, true);
        assert!(tip.contains(tr("(E:) · Locked (BitLocker) — click to unlock", "(E:) · 잠김 (BitLocker) — 누르면 잠금 해제")), "{tip}");
    }

    // A drive locked by BitLocker: told from one not ready or denied, and once unlocked it opens only in the pane it
    // was picked in, still where it was.
    #[test]
    fn locked_drive() {
        assert!(is_locked(HRESULT::from_win32(0x8031_0000))); // as GetLastError gives it
        for code in [21, 5, 0] {
            assert!(!is_locked(HRESULT::from_win32(code)), "{code}"); // not ready, denied, fine
        }
        let want = (0x20, 7);
        assert_eq!(unlock_pane(&[Some((0x10, 7)), None, Some((0x20, 7))], want), Some(2)); // still there
        assert_eq!(unlock_pane(&[Some((0x10, 7)), None, Some((0x20, 8))], want), None); // went elsewhere
        assert_eq!(unlock_pane(&[Some((0x10, 7)), None, None], want), None); // closed
        assert_eq!(unlock_note(true, b'E'), "E: 드라이브가 BitLocker로 잠겨 있음 · Windows 창에서 잠금을 풀면 여기서 엽니다");
        assert_eq!(unlocked_text(false, "E:", 1), "Drive E: was unlocked · reopened its folder");
        assert_eq!(unlocked_text(true, "E:", 2), "E: 드라이브의 잠금이 풀려 패널 2개의 원래 폴더를 다시 엶");
    }

    // Every text-on-fill pair painted from a palette, in CONTRAST_FLOOR's order.
    fn contrast_pairs(p: &Palette) -> Vec<(String, f64)> {
        let mut v = vec![];
        let mut add = |what: String, fg: u32, bg: u32| v.push((what, contrast(fg, bg)));
        for (f, fname) in [(p.text, "text"), (p.sub, "sub")] {
            for (b, bname) in [(p.bg, "bg"), (p.card, "card"), (p.pill, "pill")] {
                add(format!("{fname} on {bname}"), f, b);
            }
        }
        // selection colours (active header, colour label number, filter badge): plain, then hot/pressed header button
        for (name, c) in p.accents {
            let ink = on_color(c);
            add(name.to_string(), ink, c);
            add(format!("{name} hot"), ink, blend(c, ink, press_tint(true, false)));
            add(format!("{name} pressed"), ink, blend(c, ink, press_tint(true, true)));
        }
        // uncoloured buttons: toolbar on bg, inactive header on card
        for (b, bname) in [(p.bg, "bg"), (p.card, "card")] {
            add(format!("text on {bname} hot"), p.text, blend(b, p.text, press_tint(false, false)));
            add(format!("text on {bname} pressed"), p.text, blend(b, p.text, press_tint(false, true)));
        }
        // a filled ★ in an inactive header stays sub, also while hot/pressed
        add("star".into(), p.sub, p.card);
        add("star hot".into(), p.sub, blend(p.card, p.text, press_tint(false, false)));
        add("star pressed".into(), p.sub, blend(p.card, p.text, press_tint(false, true)));
        // a nearly full drive's bar on its track, and next to it on the status line
        add("warn on line".into(), p.warn, p.line);
        add("warn on bg".into(), p.warn, p.bg);
        v
    }

    // Today's contrast of each pair, rounded down. A change may raise these; lowering one means fixing the
    // colour or saying in review why that pair may get harder to read, then lowering just that value.
    #[rustfmt::skip]
    const CONTRAST_FLOOR: [[f64; 33]; 2] = [
        [
            13.02, 14.69, 13.14, 5.04, 5.68, 5.08, // text, sub on bg/card/pill
            6.93, 5.18, 4.18, // Sky: plain, hot, pressed
            8.51, 6.24, 4.97, // Gray
            5.91, 4.46, 3.68, // Lavender
            7.46, 5.53, 4.44, // Sage
            7.79, 5.76, 4.61, // Peach
            7.11, 5.27, 4.26, // Rose
            11.46, 10.22, 12.89, 11.45, // text on bg hot/pressed, card hot/pressed
            5.68, 4.99, 4.43, // star: plain, hot, pressed
            4.3, 5.0, // drive bar red on line, on bg
        ],
        [
            13.72, 12.02, 10.32, 6.39, 5.60, 4.81,
            5.06, 3.55, 2.85,
            8.72, 5.32, 3.89,
            5.76, 3.90, 3.06,
            4.30, 3.15, 2.60,
            4.65, 3.36, 2.74,
            4.82, 3.45, 2.78,
            11.53, 9.69, 10.00, 8.33,
            5.60, 4.66, 3.88,
            4.1, 6.0,
        ],
    ];

    #[test]
    fn palette_contrast() {
        // THEMES goes light, dark, light, dark: each background tone is held to its theme's floor
        for ((theme, p, _), floor) in THEMES.into_iter().zip(CONTRAST_FLOOR.iter().cycle()) {
            let got = contrast_pairs(p);
            assert_eq!(got.len(), floor.len());
            for ((what, c), min) in got.iter().zip(floor) {
                assert!(c >= min, "{theme} {what}: contrast {c:.2} < {min}");
            }
            // on_color picks whichever of INK and white reads better
            for (name, c) in p.accents {
                let ink = on_color(c);
                let other = if ink == INK { 0xFFFFFF } else { INK };
                assert!(contrast(ink, c) >= contrast(other, c), "{theme} {name}");
            }
        }
        assert_eq!(blend(0x123456, 0xABCDEF, 0.0), 0x123456);
        assert_eq!(blend(0x123456, 0xABCDEF, 1.0), 0xABCDEF);
    }

    // While another app has the keyboard the active header takes a quiet grey: its ink still reads, it still
    // stands apart from an inactive header (card), and it differs from the selection colour (Gray included).
    #[test]
    fn quiet_accent_reads() {
        for (theme, p, _) in THEMES {
            for (name, c) in p.accents {
                let q = quiet_accent(c, p.card);
                assert!(contrast(on_color(q), q) >= 4.5, "{theme} {name}: ink {:.2}", contrast(on_color(q), q));
                assert!(contrast(q, p.card) >= 1.2, "{theme} {name}: card {:.2}", contrast(q, p.card));
                assert_ne!(q, c, "{theme} {name}");
            }
        }
    }

    // The file list's selected names in the active pane: the text reads at 4.5:1, the row stands off the plate
    // and keeps the colour's hue; a deep accent is paled until the text reads.
    #[test]
    fn sel_tint_reads() {
        for (theme, p, dark) in THEMES {
            for (name, c) in p.accents.iter().copied().chain([("deep", 0x003E92), ("black", 0x000000), ("white", 0xFFFFFF)]) {
                let t = sel_tint(c, p.card, p.text, dark);
                assert!(contrast(p.text, t) >= 4.5, "{theme} {name}: text {:.2}", contrast(p.text, t));
                // white on the light plates and black on the darkest one hardly show: a colour picked by hand, kept as it is
                if (name != "white" || dark) && (name != "black" || theme != "dark black") {
                    assert!(contrast(t, p.card) >= 1.15, "{theme} {name}: card {:.2}", contrast(t, p.card));
                }
            }
            let sky = sel_tint(p.accents[0].1, p.card, p.text, dark);
            assert!((sky & 0xFF) > (sky >> 16 & 0xFF), "{theme}: sky stays blue {sky:06X}");
        }
    }

    // The selection colour as words (links, card numbers) reads at 4.5:1 on plates and fields, a card's number in one
    // colour on both; a picked row's secondary words read at 4.5:1, or as well as its name where that is under 4.5.
    #[test]
    fn accent_words_read() {
        for (theme, p, _) in THEMES {
            for (name, c) in p.accents.iter().copied().chain([("deep", 0x003E92), ("black", 0x000000), ("white", 0xFFFFFF)]) {
                let (card, pill) = (accent_ink(c, p.card, p.text), accent_ink(c, p.pill, p.text));
                for (ink, ground) in [(card, p.card), (pill, p.pill), (pill, p.card)] {
                    assert!(contrast(ink, ground) >= 4.5, "{theme} {name}: {ink:06X} on {ground:06X} {:.2}", contrast(ink, ground));
                }
                let (sub, best) = (contrast(picked_sub(c), c), contrast(on_color(c), c));
                assert!(sub >= best.min(4.5), "{theme} {name}: picked {sub:.2}, its name {best:.2}");
            }
        }
        assert_eq!(accent_ink(0x003E92, LIGHT.card, LIGHT.text), 0x003E92); // reads already: left alone
        assert_eq!(picked_sub(0x000000), blend(0xFFFFFF, 0x000000, 0.3)); // reads at the usual 30 %
    }

    // The finders' chip under matched letters: the text reads at 4.5:1 on it, and on the picked row no worse than on
    // the row itself; it stands off the row with the six colours.
    #[test]
    fn match_chip_reads() {
        for (theme, p, dark) in THEMES {
            for (name, c) in p.accents {
                let (chip, on) = (match_chip(c, p.card, p.text, dark, false), match_chip(c, p.card, p.text, dark, true));
                assert!(contrast(p.text, chip) >= 4.5, "{theme} {name}: {:.2}", contrast(p.text, chip));
                assert!(contrast(chip, p.card) >= 1.15, "{theme} {name}: plate {:.2}", contrast(chip, p.card));
                let ink = on_color(c);
                assert!(contrast(ink, on) >= contrast(ink, c), "{theme} {name}: picked {:.2} < {:.2}", contrast(ink, on), contrast(ink, c));
                assert!(contrast(on, c) >= 1.15, "{theme} {name}: picked row {:.2}", contrast(on, c));
            }
        }
    }

    // The row under the mouse: its text and kind colours read at 4.5:1, paler than a selection yet off the
    // plate; a selected row under the mouse reads too and differs from a plain selected one (the six colours).
    #[test]
    fn hover_tint_reads() {
        for (theme, p, dark) in THEMES {
            let palette: Vec<_> = p.accents.iter().map(|a| a.1).collect();
            for (name, c) in p.accents.iter().copied().chain([("deep", 0x003E92), ("black", 0x000000), ("white", 0xFFFFFF)]) {
                let (h, s, hot) = (hover_tint(c, p.card, p.text, dark), sel_tint(c, p.card, p.text, dark), sel_hot_tint(c, p.card, p.text, dark));
                for ink in KIND_INK[dark as usize].iter().chain([&p.text]) {
                    assert!(contrast(*ink, h) >= 4.5, "{theme} {name}: {ink:06X} on hover {:.2}", contrast(*ink, h));
                }
                assert!(contrast(p.text, hot) >= 4.5, "{theme} {name}: text on hot {:.2}", contrast(p.text, hot));
                assert!(contrast(h, p.card) <= contrast(s, p.card), "{theme} {name}: hover not paler than selection");
                if name != "white" || dark {
                    assert!(contrast(h, p.card) > 1.0, "{theme} {name}: hover {h:06X} is the plate");
                }
                if palette.contains(&c) {
                    assert_ne!(hot, s, "{theme} {name}");
                    assert!(contrast(h, s) > 1.0, "{theme} {name}: hover {h:06X} = selection");
                }
            }
        }
    }

    // The kinds' name colours read on their list: white in the light theme (the system window colour the list
    // keeps), the dark card in the dark one. Kept apart from palette_contrast's fixed table.
    #[test]
    fn kind_ink_reads() {
        for (_, p, dark) in THEMES {
            let bg = if dark { p.card } else { 0xFFFFFF };
            for c in &KIND_INK[dark as usize] {
                assert!(contrast(*c, bg) >= 4.5, "{c:06X} on {bg:06X}: {:.2}", contrast(*c, bg));
            }
        }
    }

    // A pane's faint ← / → / ↑ reads less than a usable one, on an inactive header (sub on card) and on every
    // selection colour's header (its ink), but still at 1.5:1 or better.
    #[test]
    fn faint_nav_reads() {
        for (theme, p, _) in THEMES {
            let heads = std::iter::once(("card", p.card, p.sub)).chain(p.accents.iter().map(|&(n, c)| (n, c, on_color(c))));
            for (name, bg, fg) in heads {
                let (faint, usual) = (contrast(faint_ink(bg, fg), bg), contrast(fg, bg));
                assert!(faint >= 1.5 && faint < usual, "{theme} {name}: faint {faint:.2}, usual {usual:.2}");
            }
        }
    }

    // Steps back / forward Grids counts for the faint buttons, and which buttons go faint.
    #[test]
    fn nav_dim_counts() {
        // the first folder: nothing either way, whatever the kind
        assert_eq!(hist_step(None, Go::New), (0, 0));
        assert_eq!(hist_step(None, Go::Back), (0, 0));
        assert_eq!(nav_dim(None, false), [true, true, false]);
        // a new folder: one more back, forward gone
        assert_eq!(hist_step(Some((0, 0)), Go::New), (1, 0));
        assert_eq!(hist_step(Some((2, 3)), Go::New), (3, 0));
        // back and forward trade a step; never below 0 when the count was short
        assert_eq!(hist_step(Some((1, 0)), Go::Back), (0, 1));
        assert_eq!(hist_step(Some((0, 1)), Go::Fwd), (1, 0));
        assert_eq!(hist_step(Some((0, 0)), Go::Back), (0, 1));
        assert_eq!(hist_step(Some((2, 0)), Go::Fwd), (3, 0));
        // refused back / forward: none that way; accepted or another kind: unchanged
        assert_eq!(hist_refused(3, 2, Go::Back, false), (0, 2));
        assert_eq!(hist_refused(3, 2, Go::Fwd, false), (3, 0));
        assert_eq!(hist_refused(3, 2, Go::Back, true), (3, 2));
        assert_eq!(hist_refused(3, 2, Go::New, false), (3, 2));
        // 0 = faint, 1 or more = usual; ↑ faint at the desktop only
        assert_eq!(nav_dim(Some((0, 0)), false), [true, true, false]);
        assert_eq!(nav_dim(Some((1, 0)), false), [false, true, false]);
        assert_eq!(nav_dim(Some((0, 2)), true), [true, false, true]);
    }

    // Windows' contrast themes (white and black ground among them): every text in Grids' own chrome reads
    // at 4.5:1 or better, and every selection colour is the theme's highlight.
    #[test]
    fn high_contrast_palette() {
        let sys = |face, face_text, window, window_text, gray, hl, hl_text| SysColors { face, face_text, window, window_text, gray, hl, hl_text };
        let themes = [
            ("aquatic", sys(0x202020, 0xFFFFFF, 0x202020, 0xFFFFFF, 0xA6A6A6, 0x8EE3F0, 0x263B50)),
            ("desert", sys(0xFFFAEF, 0x3D3D3D, 0xFFFAEF, 0x3D3D3D, 0x676767, 0x903909, 0xFFF5E3)),
            ("dusk", sys(0x2D3236, 0xB6F6F0, 0x2D3236, 0xB6F6F0, 0xA6A6A6, 0xA1BFDE, 0x212D3B)),
            ("night sky", sys(0x000000, 0xFFFFFF, 0x000000, 0xFFFFFF, 0xA6A6A6, 0xD6B4FD, 0x2B2B2B)),
            ("hc black", sys(0x000000, 0xFFFFFF, 0x000000, 0xFFFFFF, 0x3FF23F, 0x1AEBFF, 0x000000)),
            ("hc white", sys(0xFFFFFF, 0x000000, 0xFFFFFF, 0x000000, 0x600000, 0x37006E, 0xFFFFFF)),
            // made up: a face whose own text differs, and a grey too faint to read
            ("odd", sys(0x404040, 0xFFFFFF, 0xFFFFFF, 0x000000, 0xC8C8C8, 0x0050A0, 0xFFFFFF)),
        ];
        for (name, c) in themes {
            let p = hc_palette(&c);
            for f in [p.text, p.sub] {
                for b in [p.bg, p.card, p.pill] {
                    assert!(contrast(f, b) >= 4.5, "{name}: {f:06X} on {b:06X}");
                }
            }
            assert!(p.accents.iter().all(|&(_, a)| a == c.hl), "{name}");
            // the drive bar: a full drive (the highlight) still differs from the usual fill, which reads on its track
            let usual = bar_fill(&p, c.hl, false);
            assert!(usual != bar_fill(&p, c.hl, true) && contrast(usual, p.line) >= 1.5, "{name}: {usual:06X}");
            assert_eq!(p.accents.map(|(n, _)| n), LIGHT.accents.map(|(n, _)| n));
        }
        let odd = hc_palette(&themes[6].1);
        assert_eq!((odd.bg, odd.sub), (0xFFFFFF, 0x000000)); // the window ground and its text instead
        let desert = hc_palette(&themes[1].1);
        assert_eq!((desert.bg, desert.sub), (0xFFFAEF, 0x676767));
    }

    // High contrast shows Windows' highlight but never writes it (or a theme) into grids.ini.
    #[test]
    fn high_contrast_keeps_saved_colours() {
        for dark in [false, true] {
            let s = Session { dark, accent: 0x8DB5E8, accent_dark: 0x4C6FA8, ..Default::default() };
            let before = s.to_ini();
            assert_eq!(s.accent_in(Some(0x1AEBFF)), 0x1AEBFF);
            assert_eq!(s.accent_in(None), if dark { 0x4C6FA8 } else { 0x8DB5E8 });
            assert_eq!(s.accent_saved(), s.accent_in(None));
            assert_eq!(s.to_ini(), before);
        }
    }

    // Windows' accent colour: a shade per theme near the Sky preset whose text reads; high contrast still wins.
    #[test]
    fn windows_accent_shades() {
        // Windows 10's default blue, R G B A per colour; the 8th (orange) is never a candidate
        let blue = [0xA6, 0xD8, 0xFF, 0, 0x76, 0xB9, 0xED, 0, 0x42, 0x9C, 0xE3, 0, 0x00, 0x78, 0xD7, 0, 0x00, 0x5A, 0x9E, 0, 0x00, 0x42, 0x75, 0, 0x00, 0x26, 0x42, 0, 0xF7, 0x63, 0x0C, 0];
        let shades = accent_palette(&blue).unwrap();
        assert_eq!(shades, [0xA6D8FF, 0x76B9ED, 0x429CE3, 0x0078D7, 0x005A9E, 0x004275, 0x002642]);
        assert_eq!(accent_palette(&blue[..28]), None);
        let mut long = blue.to_vec();
        long.extend([0; 4]);
        assert_eq!(accent_palette(&long), None);
        // a yellow and a green palette too (yellows are light, their middle shades read with neither ink)
        let yellow = [0xFFF4B0, 0xFFE680, 0xFFD43B, 0xE6B800, 0xB38F00, 0x806600, 0x4D3D00];
        let green = [0x9EF0B5, 0x6ADB8C, 0x3CC46A, 0x16A34A, 0x0F7A37, 0x0A5527, 0x053317];
        for p in [&shades[..], &yellow, &green, &shades_of(0x0078D7), &shades_of(0xFFB900)] {
            for dark in [false, true] {
                let c = sys_accent_shade(p, dark).unwrap();
                assert!(p.contains(&c));
                assert!(contrast(on_color(c), c) >= 4.5, "{c:06X} dark={dark}");
                // the nearest legible shade to Sky in lightness
                let sky = rel_lum(theme_pal(dark).accents[0].1);
                let gap = |x: u32| (rel_lum(x) - sky).abs();
                assert!(p.iter().filter(|&&x| contrast(on_color(x), x) >= 4.5).all(|&x| gap(c) <= gap(x)));
            }
        }
        assert_eq!(sys_accent_shade(&shades, false), Some(0x76B9ED));
        assert_eq!(sys_accent_shade(&shades, true), Some(0x005A9E));
        assert_eq!(sys_accent_shade(&[], false), None);
        // none legible: the most legible one
        assert_eq!(sys_accent_shade(&[0x808080, 0x8A8A8A], false), Some(0x808080));
        assert_eq!(shades_of(0x0078D7)[3], 0x0078D7);
        // high contrast, then Windows' accent, then the saved colour; turning it off brings the saved one back
        assert_eq!(accent_pick(Some(0x1AEBFF), Some(0x76B9ED), 0x8DB5E8), 0x1AEBFF);
        assert_eq!(accent_pick(None, Some(0x76B9ED), 0x8DB5E8), 0x76B9ED);
        assert_eq!(accent_pick(None, Some(0x000000), 0x8DB5E8), 0x000000); // black is a colour
        assert_eq!(accent_pick(None, None, 0x8DB5E8), 0x8DB5E8);
        // saved as accent_sys=, read back; only 1 is on, an older file is off
        let s = Session { accent_sys: true, ..Session::default() };
        assert!(Session::parse(&s.to_ini()).accent_sys);
        for v in ["accent_sys=0\n", "accent_sys=\n", "accent_sys=yes\n", "dark=1\n"] {
            assert!(!Session::parse(v).accent_sys, "{v:?}");
        }
        // a session file carries it, but loading one keeps the app's own setting
        let mut cur = Session::default();
        cur.take_layout(&Session::parse(&s.snapshot()));
        assert!(!cur.accent_sys);
    }

    #[test]
    fn accent_names_line_up() {
        let want = [("Sky", "하늘"), ("Gray", "그레이"), ("Lavender", "라벤더"), ("Sage", "세이지"), ("Peach", "피치"), ("Rose", "로즈")];
        for (k, (en, ko)) in want.into_iter().enumerate() {
            assert_eq!((ACCENT_EN[k], LIGHT.accents[k].0, DARK.accents[k].0), (en, ko, ko));
        }
        // the view menu's range ends at the literal 1405, below Custom...
        assert_eq!(ID_ACCENT + want.len() - 1, 1405);
        assert!(1405 < ID_ACCENT_PICK);
        let s = Session::default();
        assert_eq!((s.accent, s.accent_dark), (LIGHT.accents[1].1, DARK.accents[1].1));
        assert_eq!(LIGHT.accents[1].0, "그레이");
    }

    #[test]
    fn session_card_age() {
        let cases = [
            (0, "just now", "방금"),
            (1, "1 min ago", "1분 전"),
            (59, "59 min ago", "59분 전"),
            (60, "1 h ago", "1시간 전"),
            (1439, "23 h ago", "23시간 전"),
            (1440, "1 d ago", "1일 전"),
            (10080, "7 d ago", "7일 전"),
        ];
        for (m, en, ko) in cases {
            assert_eq!((ago_text(m, false).as_str(), ago_text(m, true).as_str()), (en, ko), "{m} min");
        }
    }

    #[test]
    fn folder_size_collect() {
        let root = tree("collect", &[("f.bin".into(), 7), (r"d\x.bin".into(), 1)]);
        let path = |p: &str| root.join(p).to_string_lossy().into_owned();
        let (f, d, gone) = (path("f.bin"), path("d"), path("gone"));
        // the UI thread only gathers paths: a gone one is kept for the worker, nothing is read here
        let none = Sel { paths: vec![], partial: true };
        assert_eq!(collect_sel(None, |_| None), none); // GetSelection / GetCount failed
        assert_eq!(collect_sel(Some(1), |_| None), none); // GetItemAt / no file system path
        assert_eq!(collect_sel(Some(1), |_| Some(gone.clone())), Sel { paths: vec![gone.clone()], partial: false });
        let both = [f.clone(), d.clone()];
        assert_eq!(collect_sel(Some(2), |k| Some(both[k as usize].clone())), Sel { paths: both.to_vec(), partial: false });
        let calls = std::cell::Cell::new(0);
        let s = collect_sel(Some(10_001), |_| {
            calls.set(calls.get() + 1);
            Some(f.clone())
        });
        assert_eq!((s.paths.len(), s.partial, calls.get()), (10_000, true, 10_000));

        // the worker sorts them: a file by its size, a folder walked, a root or a gone path partial
        assert_eq!(sel_kind(&f), SelKind::File(7, false));
        assert_eq!(sel_kind(&d), SelKind::Dir);
        assert_eq!(sel_kind(r"C:\"), SelKind::Unknown); // a drive root isn't walked
        assert_eq!(sel_kind(&gone), SelKind::Unknown);
        let never = || false;
        let mut quiet = |_, _, _| {};
        let sum = |t: &[String], quiet: &mut dyn FnMut(u64, bool, bool)| sel_bytes(t, &never, &never, quiet);
        assert_eq!(sum(&[f.clone()], &mut quiet), Some((7, false, false, 0)));
        assert_eq!(sum(&both, &mut quiet), Some((8, false, true, 0)));
        assert_eq!(sum(&[f.clone(), gone.clone()], &mut quiet), Some((7, true, false, 0)));
        assert_eq!(sum(&[r"C:\".into()], &mut quiet), Some((0, true, false, 0)));
        // many files: progress comes with the running total, and a new selection stops the old sum
        let files = vec![f.clone(); 2100];
        let mut last = 0;
        assert_eq!(sum(&files, &mut |b, _, _| last = b), Some((14_700, false, false, 0)));
        assert!(last >= 14_000);
        let n = std::cell::Cell::new(0);
        let later = || {
            n.set(n.get() + 1);
            n.get() > 5
        };
        assert_eq!(sel_bytes(&files, &later, &never, &mut quiet), None);
        assert!(n.get() < 10);
        // a copy only pauses it; a cancel still gets through while paused
        let seen = std::cell::Cell::new(0);
        let copying = || {
            seen.set(seen.get() + 1);
            (10..13).contains(&seen.get())
        };
        assert_eq!(sel_bytes(&files[..50], &never, &copying, &mut quiet), Some((350, false, false, 0)));
        let held = std::cell::Cell::new(0);
        let copy_on = || {
            held.set(held.get() + 1);
            held.get() > 5
        };
        let cancel = || held.get() > 7;
        assert_eq!(sel_bytes(&files, &cancel, &copy_on, &mut quiet), None);
        _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn shortcut_rows() {
        let (en, ko) = (key_rows(KEYS_EN), key_rows(KEYS_KO));
        assert_eq!([en[0].len(), en[1].len()], [ko[0].len(), ko[1].len()]);
        assert!(en[0].len() >= 10 && en[1].len() >= 5);
        for r in en.iter().chain(&ko).flatten() {
            assert!(!r.desc.is_empty() && !r.keys.is_empty() && r.keys.iter().all(|k| !k.is_empty()));
        }
        let caps = |k: &str| en[0].iter().find(|r| r.keys.join(", ").starts_with(k)).map(|r| r.keys.len());
        assert_eq!([caps("Ctrl+L"), caps("F2"), caps("Ctrl+1"), caps("Ctrl+/")], [Some(3), Some(4), Some(1), Some(1)]);
        assert_eq!(en[0].iter().find(|r| r.keys[0] == "F2").unwrap().keys, ["F2", "Del", "Ctrl+C/X/V", "F5"]);
        // the last mouse line has no "name: " and continues the one above
        assert!(en[1].last().unwrap().desc.ends_with("If Grids is already running, they open in that window."));
        assert!(ko[1].last().unwrap().desc.ends_with("이미 실행 중이면 그 창에서 엽니다."));
    }

    // Folder menus' icons: the shell place's own → seen this run (any case) → drive kind → known folder → plain folder.
    #[test]
    fn menu_icon_order() {
        assert_eq!(menu_icon_pick(7, Some(3), 4, 5, 6), 7); // the bin as its button shows it now, not as visited
        assert_eq!(menu_icon_pick(-1, Some(3), 4, 5, 6), 3);
        assert_eq!(menu_icon_pick(-1, None, 4, 5, 6), 4);
        assert_eq!(menu_icon_pick(-1, Some(-1), -1, 5, 6), 5);
        assert_eq!(menu_icon_pick(-1, None, -1, -1, 6), 6);
        assert_eq!(menu_icon_pick(-1, None, -1, -1, -1), -1); // text alone
        let mut seen = IconMemo::default();
        seen.put(r"C:\Users\Me\Downloads", 42);
        assert_eq!(menu_icon_pick(-1, seen.get(r"c:\users\me\DOWNLOADS"), -1, 5, 6), 42);
        assert_eq!(menu_icon_pick(-1, seen.get(r"C:\Users\Me\Music"), -1, 5, 6), 5);
    }

    // A known folder's registered icon location → (file, index), %NAME% expanded, unknown names left as they are.
    #[test]
    fn icon_locations() {
        let var = |v: &str| (v.eq_ignore_ascii_case("SystemRoot")).then(|| r"C:\Windows".to_string());
        let sys = r"C:\Windows\system32\imageres.dll";
        assert_eq!(icon_location(r"%SystemRoot%\system32\imageres.dll,-184", var), Some((sys.into(), -184)));
        assert_eq!(icon_location(r#""%SystemRoot%\system32\imageres.dll", -183"#, var), Some((sys.into(), -183)));
        assert_eq!(icon_location(r"%SystemRoot%\system32\imageres.dll", var), Some((sys.into(), 0)));
        assert_eq!(icon_location(r"imageres.dll,3", var), Some(("imageres.dll".into(), 3)));
        assert_eq!(icon_location(r"%NOPE%\a,b.dll", var), Some((r"%NOPE%\a,b.dll".into(), 0)));
        assert_eq!(icon_location(r"50%%\x.dll,1", var), Some((r"50%%\x.dll".into(), 1)));
        assert_eq!(icon_location("", var), None);
        assert_eq!(icon_location(r#""" ,-1"#, var), None);
    }

    // A menu icon: centred on an s(16) square at every scale, and its DIB holds the premultiplied pixels unchanged.
    #[test]
    fn menu_icon_bitmaps() {
        for dpi in [72, 96, 144, 192] {
            let px = MenuIcons::new(dpi).px;
            assert_eq!(px, 16 * dpi / 96);
            let small = Pix { w: px / 2, h: px / 4, bgra: vec![200; (px / 2 * (px / 4) * 4) as usize] };
            let c = menu_canvas(&small, px).expect("fits");
            assert_eq!((c.w, c.h, c.bgra.len()), (px, px, (px * px * 4) as usize));
            let at = |x: i32, y: i32| c.bgra[((y * px + x) * 4) as usize];
            assert_eq!((at(0, 0), at(px / 4, px * 3 / 8), at(px - 1, px - 1)), (0, 200, 0)); // in the middle
            assert!(menu_canvas(&Pix { w: px + 1, h: px, bgra: vec![0; ((px + 1) * px * 4) as usize] }, px).is_none());
            let mut p = Pix { w: px, h: px, bgra: (0..px * px * 4).map(|k| (k * 7 % 256) as u8).collect() };
            p.bgra.chunks_exact_mut(4).for_each(|q| q[3] = q[0].max(q[1]).max(q[2])); // premultiplied
            unsafe {
                let b = pix_bitmap(&p).expect("DIB");
                let back = bitmap_raw(b);
                _ = DeleteObject(b.into());
                let back = back.expect("read back");
                assert_eq!((back.w, back.h), (px, px));
                assert!(back.bgra == p.bgra, "{dpi}");
            }
        }
    }

    // Ctrl+G's menu: one underlined letter per row, the same rows and letters in both languages, and Ctrl+letter
    // (its control code, as WM_MENUCHAR gets it) picking the row the letter does.
    #[test]
    fn go_menu_letters() {
        let (en, ko) = (go_targets(false), go_targets(true));
        assert_eq!(en.len(), ko.len());
        let letters = |rows: &[Option<(&str, GoTarget)>]| rows.iter().map(|r| r.map(|(l, _)| go_letter(l).unwrap())).collect::<Vec<_>>();
        assert_eq!(letters(&en), letters(&ko));
        for (e, k) in en.iter().zip(&ko) {
            assert_eq!(e.map(|r| r.1), k.map(|r| r.1));
        }
        let mut seen: Vec<char> = letters(&en).into_iter().flatten().collect();
        let n = seen.len();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), n, "a letter is used twice");
        assert!(!seen.contains(&'G')); // Ctrl+G held: its repeats pick nothing
        assert_eq!(go_letter("Down&loads"), Some('L'));
        let at = |rows: &[Option<(&str, GoTarget)>], ch: u16| go_pick_char(rows, ch, true).map(|k| go_letter(rows[k].unwrap().0).unwrap());
        for rows in [&en, &ko] {
            assert_eq!((at(rows, 0x0C), at(rows, 'L' as u16), at(rows, 'l' as u16)), (Some('L'), Some('L'), Some('L')));
            assert_eq!((at(rows, 0x08), at(rows, 0x01), at(rows, 0x14)), (Some('H'), Some('A'), Some('T')));
            assert_eq!((at(rows, 0x07), at(rows, 'Z' as u16), at(rows, '1' as u16)), (None, None, None));
            assert!(go_pick_char(rows, 0x0C, true).is_some_and(|k| rows[k].is_some_and(|r| r.1 == GoTarget::Known(&FOLDERID_Downloads))));
            // without Ctrl, Backspace (0x08) and Tab (0x09) are not Ctrl+H / Ctrl+I; letters still pick
            assert_eq!((go_pick_char(rows, 0x08, false), go_pick_char(rows, 0x09, false)), (None, None));
            assert!(go_pick_char(rows, 'l' as u16, false).is_some());
        }
        let places: Vec<GoTarget> = en.iter().flatten().map(|r| r.1).collect();
        assert!(places.contains(&GoTarget::Place(THIS_PC)) && places.contains(&GoTarget::Place(RECYCLE_BIN)));
        // F (Ctrl+F) is the recent files row, the second menu
        for rows in [&en, &ko] {
            // E (Ctrl+E) is the documents open in other apps row, a second menu too
            assert!(go_pick_char(rows, 0x05, true).is_some_and(|k| rows[k].is_some_and(|r| r.1 == GoTarget::OpenDocs)));
            assert!(go_pick_char(rows, 'e' as u16, false).is_some_and(|k| rows[k].is_some_and(|r| r.1 == GoTarget::OpenDocs)));
            assert!(go_pick_char(rows, 0x06, true).is_some_and(|k| rows[k].is_some_and(|r| r.1 == GoTarget::RecentFiles)));
            assert_eq!(at(rows, 'f' as u16), Some('F'));
            // N (Ctrl+N) is the new downloads and screenshots row, a second menu too
            assert!(go_pick_char(rows, 0x0E, true).is_some_and(|k| rows[k].is_some_and(|r| r.1 == GoTarget::NewFiles)));
            assert!(go_pick_char(rows, 'n' as u16, false).is_some_and(|k| rows[k].is_some_and(|r| r.1 == GoTarget::NewFiles)));
            // S (Ctrl+S) is the running apps row, a second menu too
            assert!(go_pick_char(rows, 0x13, true).is_some_and(|k| rows[k].is_some_and(|r| r.1 == GoTarget::RunningApps)));
            assert!(go_pick_char(rows, 's' as u16, false).is_some_and(|k| rows[k].is_some_and(|r| r.1 == GoTarget::RunningApps)));
            // W (Ctrl+W) is the Windows folders row, a second menu too
            assert!(go_pick_char(rows, 0x17, true).is_some_and(|k| rows[k].is_some_and(|r| r.1 == GoTarget::WinFolders)));
            assert!(go_pick_char(rows, 'w' as u16, false).is_some_and(|k| rows[k].is_some_and(|r| r.1 == GoTarget::WinFolders)));
        }
    }

    // Ctrl+G, S: one row per program file (the front window's), Grids, Explorer, the store apps' host and Windows'
    // shell parts left out, at most 20, & shown as itself, a blank title by the file name.
    #[test]
    fn running_app_rows() {
        let r = |t: &str, p: &str| (t.to_string(), p.to_string());
        let raw = vec![
            r("Notes - R&D", r"C:\Tools\Notepad2\Notepad2.exe"),
            r("Other note", r"c:\tools\notepad2\NOTEPAD2.EXE"),
            r("Grids", r"D:\Apps\grids.exe"),
            r("File Explorer", r"C:\Windows\explorer.exe"),
            r("Settings", r"C:\Windows\System32\ApplicationFrameHost.exe"),
            r("Calculator", r"C:\Program Files\WindowsApps\Microsoft.WindowsCalculator_1\CalculatorApp.exe"),
            r("Start", r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe"),
            r("Settings", r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe"),
            r("Elevated", ""),
            r("", r"\\srv\tools\tool.exe"),
            r("Paint", r"C:\Windows\System32\mspaint.exe"),
        ];
        let got = app_rows(raw, r"d:\apps\Grids.exe", r"C:\Windows\");
        assert_eq!(
            got,
            vec![
                r("Notes - R&&D\tNotepad2.exe", r"C:\Tools\Notepad2\Notepad2.exe"),
                r("tool.exe\ttool.exe", r"\\srv\tools\tool.exe"),
                r("Paint\tmspaint.exe", r"C:\Windows\System32\mspaint.exe"),
            ]
        );
        let many: Vec<(String, String)> = (0..30).map(|k| r(&format!("App {k}"), &format!(r"C:\A{k}\a.exe"))).collect();
        let rows = app_rows(many, "", "");
        assert_eq!((rows.len(), rows[0].0.as_str()), (20, "App 0\ta.exe"));
    }

    // Alt+F1's menu: drive letters and place numbers never share a key, a name's & shows as itself, and a row with
    // no key (past 9 places) can't be picked by Windows' first-letter match on a drive letter.
    #[test]
    fn place_menu_rows() {
        let drives = [(b'C', 3, Some((120 << 30, 500 << 30)), false), (b'E', 2, None, false), (b'Z', 4, Some((0, 0)), false)];
        let mut others: Vec<String> = (1..=11).map(|k| format!("Place {k}")).collect();
        others[0] = "R&D share".into();
        for ko in [false, true] {
            let rows = place_rows(&drives, &others, ko);
            assert_eq!(rows.len(), 3 + 1 + 11 + 1 + 2);
            let keys: Vec<Option<char>> = rows.iter().flatten().map(|r| go_letter(&r.replace("&&", ""))).collect();
            let mut seen: Vec<char> = keys.iter().flatten().copied().collect();
            let n = seen.len();
            seen.sort();
            seen.dedup();
            assert_eq!(n, seen.len(), "a key is used twice");
            assert_eq!(seen, ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '=', 'C', 'E', 'Z']);
            for r in rows.iter().flatten().filter(|r| go_letter(&r.replace("&&", "")).is_none()) {
                assert!(!r.chars().next().unwrap().is_alphanumeric(), "{r}");
            }
            assert_eq!((rows[3].as_deref(), rows[15].as_deref()), (None, None));
            assert_eq!(rows[16].as_deref(), Some(if ko { "&=  네트워크 드라이브 연결…" } else { "&=  Map network drive…" }));
            assert_eq!(rows[17].as_deref(), Some(if ko { "&0  휴지통" } else { "&0  Recycle Bin" }));
        }
        let en = place_rows(&drives, &others, false);
        assert_eq!(en[0].as_deref(), Some("&C:  Local disk\t120.0 GB free of 500.0 GB"));
        assert_eq!((en[1].as_deref(), en[2].as_deref()), (Some("&E:  Removable drive"), Some("&Z:  Network drive")));
        assert_eq!((en[4].as_deref(), en[12].as_deref()), (Some("&1  R&&D share"), Some("&9  Place 9")));
        assert_eq!(en[13].as_deref(), Some("\u{2007}  Place 10"));
        let locked = |ko| place_rows(&[(b'E', 2, None, true)], &[], ko)[0].clone().unwrap();
        assert_eq!(locked(false), "&E:  Removable drive\tLocked (BitLocker) — click to unlock");
        assert_eq!(locked(true), "&E:  이동식 드라이브\t잠김 (BitLocker) — 누르면 잠금 해제");
        // no drives or places: no stray separator
        assert_eq!(place_rows(&[], &[], false), vec![Some("&=  Map network drive…".to_string()), Some("&0  Recycle Bin".to_string())]);
    }

    // Map network drive: the share filled in for the pane's folder, and what Windows' window answers.
    #[test]
    fn map_network_drive() {
        for (path, root) in [
            (r"\\nas\photos", Some(r"\\nas\photos")),
            (r"\\nas\photos\2024\May", Some(r"\\nas\photos")),
            (r"\\nas\photos\", Some(r"\\nas\photos")),
            (r"\\nas", None),
            (r"\\nas\", None),
            (r"\\wsl$\Ubuntu\home", None),
            (r"\\WSL.localhost\Ubuntu", None),
            (r"\\?\C:\Users", None),
            (r"\\.\pipe\x", None),
            (r"C:\Users", None),
            ("", None),
        ] {
            assert_eq!(share_root(path).as_deref(), root, "{path}");
        }
        assert_eq!((map_outcome(0, 1), map_outcome(0, 26)), (Mapped::Drive(b'A'), Mapped::Drive(b'Z')));
        for dev in [0, 27, u32::MAX] {
            assert_eq!(map_outcome(0, dev), Mapped::NoLetter, "{dev}");
        }
        assert_eq!(map_outcome(u32::MAX, 0), Mapped::Cancelled);
        assert_eq!((map_outcome(53, 0), map_outcome(86, 26)), (Mapped::Failed, Mapped::Failed)); // no such server, wrong password
    }

    // Ctrl+\'s menu: nearest first on 1 … 9, the drive or share always on '\', This PC on 0; each row with the folder
    // on the way down, selected there.
    #[test]
    fn up_menu_rows() {
        let rows = |p: &str| up_rows(p, false).into_iter().map(|r| format!("{}|{}|{}", r.label, r.path, r.child.unwrap_or_default())).collect::<Vec<_>>();
        let pc = format!("&0  This PC|{THIS_PC}|");
        let pc = pc.as_str();
        assert_eq!(rows(r"D:\Work\R&D\A\draft"), [r"&1  A|D:\Work\R&D\A|draft", r"&2  R&&D|D:\Work\R&D|A", r"&3  Work|D:\Work|R&D", r"&\  D:|D:\|Work", pc]);
        assert_eq!(rows(r"D:\Work"), [r"&\  D:|D:\|Work", pc]);
        assert_eq!(rows("D:\\"), [pc]);
        assert_eq!(rows(r"\\srv\share\a\b"), [r"&1  a|\\srv\share\a|b", r"&\  \\srv\share|\\srv\share|a", pc]);
        assert_eq!(rows(r"\\srv\share"), [pc]);
        assert!(up_rows(THIS_PC, false).is_empty() && up_rows(RECYCLE_BIN, true).is_empty());
        // 11 folders above: past 9 no key, the drive still on '\'
        let deep = up_rows(r"C:\a\b\c\d\e\f\g\h\i\j\k", true);
        let labels: Vec<&str> = deep.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels[7..], ["&8  c", "&9  b", "\u{2007}  a", r"&\  C:", "&0  내 PC"]);
    }

    // Ctrl+G, F: Recent Items' shortcuts read newest first; folders, paths without a folder and repeats left out.
    #[test]
    fn recent_files_list() {
        let v = vec![("old", 5u64), ("new", 9), ("mid", 7), ("older", 1)];
        assert_eq!(newest_first(v.clone(), 3), vec!["new", "mid", "old"]);
        assert_eq!(newest_first(v, 10).len(), 4);
        let t = |p: &str, dir: bool| (p.to_string(), dir);
        let got = recent_keep(
            vec![
                t(r"C:\Docs\a.docx", false),
                t(r"C:\Docs", true),
                t(r"c:\docs\A.DOCX", false),
                t("", false),
                t("nofolder.txt", false),
                t(r"D:\b.pdf", false),
                t(r"\\srv\share\c.hwp", false),
                t(r"C:\e.txt", false),
            ],
            3,
        );
        assert_eq!(got, vec![r"C:\Docs\a.docx", r"D:\b.pdf", r"\\srv\share\c.hwp"]);
        assert_eq!(split_file(r"D:\b.pdf"), Some((r"D:\".into(), "b.pdf".into())));
        assert_eq!(split_file(r"C:\Docs\a.docx"), Some((r"C:\Docs".into(), "a.docx".into())));
        assert_eq!((split_file(r"C:\Docs\"), split_file("a.txt")), (None, None));
        assert_eq!(recent_label(r"C:\Work\R&D\plan.docx").as_deref(), Some("plan.docx\tR&&D"));
        assert_eq!(recent_label(r"D:\b.pdf").as_deref(), Some("b.pdf\tD:\\"));
        assert_eq!(mid_cut("abcdefghij", 5), "ab…ij");
        assert_eq!(mid_cut("가나다라마바", 4), "가나…바");
        assert_eq!(mid_cut("short", 60), "short");
    }

    // Ctrl+G, E: documents only, not lock files, templates, add-ins or what Office keeps open for itself.
    #[test]
    fn open_doc_paths() {
        let appdata = r"C:\Users\me\AppData\Roaming";
        for (p, ok) in [
            (r"C:\Work\plan.docx", true),
            (r"\\nas\share\표.xlsx", true),
            (r"C:\Users\me\AppData\Roaming\Other\a.txt", true),
            (r"C:\Users\me\AppData\Roaming\MicrosoftX\a.txt", true),
            (r"c:\users\me\appdata\roaming\microsoft\Excel\XLSTART\PERSONAL.XLSB", false),
            (r"C:\Work\~$plan.docx", false),
            (r"C:\Work\letter.DOTM", false),
            (r"C:\Work\tools.xlam", false),
            (r"C:\Work\tools.ppam", false),
            (r"C:\Work\noext", false),
            (r"C:\Work\.docx", false),
            (r"C:\Work\a.", false),
            (r"\\?\C:\Work\a.docx", false),
            ("Document1", false),
            ("https://x.sharepoint.com/a.docx", false),
        ] {
            assert_eq!(open_doc_ok(p, appdata), ok, "{p}");
        }
        assert!(open_doc_ok(r"C:\microsoft\a.docx", "")); // no %APPDATA%: nothing left out by it
    }

    // A OneDrive / SharePoint address → its place on this PC: whole parts in any case, the longest synced folder.
    #[test]
    fn cloud_address_to_local() {
        let r = |a: &str, b: &str| (a.to_string(), b.to_string());
        let roots = [
            r("https://co.sharepoint.com/sites/Team/Shared Documents/", r"C:\Co\Team\"),
            r("https://co.sharepoint.com/sites/Team/Shared%20Documents/Deep", r"D:\Deep"),
            r("https://co-my.sharepoint.com/personal/me/Documents", r"C:\Users\me\OneDrive - Co"),
            r("https://d.docs.live.net", r"C:\Users\me\OneDrive"),
            r("", r"C:\None"),
        ];
        let none: [&str; 0] = [];
        let at = |u: &str| cloud_local(u, &roots);
        assert_eq!(at("https://co.sharepoint.com/sites/team/Shared%20Documents/%EB%B3%B4%EA%B3%A0.docx?web=1#x"), [r"C:\Co\Team\보고.docx"]);
        assert_eq!(at("https://co.sharepoint.com/sites/Team/Shared Documents/deep/a/b.xlsx"), [r"D:\Deep\a\b.xlsx"]); // the longest
        assert_eq!(at("https://co.sharepoint.com/sites/Team/Shared%20Documents/Deeper/b.xlsx"), [r"C:\Co\Team\Deeper\b.xlsx"]); // not "Deep"
        assert_eq!(at("https://co-my.sharepoint.com/personal/me/Documents2/a.docx"), none);
        assert_eq!(at("https://co-my.sharepoint.com/personal/me/Documents"), [r"C:\Users\me\OneDrive - Co"]); // the folder itself
        assert_eq!(at("https://co.sharepoint.com/sites/Team/Shared%20Documents/"), [r"C:\Co\Team"]); // no '\' left at its end
        assert_eq!(at("https://d.docs.live.net/12ab34cd"), [r"C:\Users\me\OneDrive\12ab34cd", r"C:\Users\me\OneDrive"]);
        // only a personal OneDrive drops the account number
        assert_eq!(at("https://d.docs.live.net/12ab34cd/Docs/a.docx"), [r"C:\Users\me\OneDrive\12ab34cd\Docs\a.docx", r"C:\Users\me\OneDrive\Docs\a.docx"]);
        assert_eq!(at("https://co-my.sharepoint.com/personal/me/Documents/12ab/a.docx"), [r"C:\Users\me\OneDrive - Co\12ab\a.docx"]);
        for bad in ["../a.docx", "%2e%2e/a.docx", "x%5C..%5Ca.docx", "x%2Fa.docx", "x//a.docx", "%FF.docx", "a.docx:s"] {
            assert_eq!(at(&format!("https://co-my.sharepoint.com/personal/me/Documents/{bad}")), none, "{bad}");
        }
        assert_eq!(cloud_local("https://co.sharepoint.com/a.docx", &[]), none);
    }

    // A path in a synced folder → its web address, and back to the same path by cloud_local.
    #[test]
    fn cloud_path_to_url() {
        let r = |a: &str, b: &str| (a.to_string(), b.to_string());
        let roots = [
            r("https://co.sharepoint.com/sites/Team/Shared Documents/", r"C:\Co\팀 - 문서\"),
            r("https://co.sharepoint.com/sites/Deep/Shared%20Documents", r"C:\Co\팀 - 문서\Deep"),
            r("https://co-my.sharepoint.com/personal/me_co_com/Documents", r"C:\Users\me\OneDrive - Co"),
            r("https://d.docs.live.net/12ab34cd", r"C:\Users\me\OneDrive"),
            r("https://co.sharepoint.com.evil.example/x", r"C:\Evil"),
            r("http://co.sharepoint.com/x", r"C:\Http"),
            r("https://co.sharepoint.com/sites/Same", r"C:\Same"),
            r("", r"C:\None"),
        ];
        let scoped = [r"C:\Co\팀 - 문서\Part\".to_string(), r"C:\Same".to_string()];
        let at = |p: &str| cloud_url(p, &roots, &scoped);
        for (path, want) in [
            (r"C:\Co\팀 - 문서\보고 #1 50%25.docx", "https://co.sharepoint.com/sites/Team/Shared%20Documents/%EB%B3%B4%EA%B3%A0%20%231%2050%2525.docx"),
            (r"C:\Co\팀 - 문서", "https://co.sharepoint.com/sites/Team/Shared%20Documents"), // the library itself
            (r"C:\Co\팀 - 문서\Deep\a+b&c.txt", "https://co.sharepoint.com/sites/Deep/Shared%20Documents/a%2Bb%26c.txt"), // the deepest
            (r"C:\Co\팀 - 문서\Deeper\a.txt", "https://co.sharepoint.com/sites/Team/Shared%20Documents/Deeper/a.txt"), // not "Deep"
            (r"C:\Co\팀 - 문서\Party", "https://co.sharepoint.com/sites/Team/Shared%20Documents/Party"), // not "Part"
            (r"C:\Users\me\OneDrive - Co\x\y.txt", "https://co-my.sharepoint.com/personal/me_co_com/Documents/x/y.txt"),
        ] {
            assert_eq!(at(path).as_deref(), Some(want), "{path}");
            assert_eq!(cloud_local(want, &roots), [path], "{want}");
        }
        // any case, a '\' at the end
        assert_eq!(at(r"c:\co\팀 - 문서\A.txt").as_deref(), Some("https://co.sharepoint.com/sites/Team/Shared%20Documents/A.txt"));
        assert_eq!(at(r"C:\Co\팀 - 문서\").as_deref(), Some("https://co.sharepoint.com/sites/Team/Shared%20Documents"));
        for p in [
            // synced from inside a library
            r"C:\Co\팀 - 문서\Part",
            r"C:\Co\팀 - 문서\part\a.txt",
            r"C:\Same\a.txt",
            // in no synced folder
            r"C:\Co\팀 - 문서2\a.txt",
            r"C:\Co",
            r"C:\Work\a.txt",
            // no SharePoint address
            r"C:\Users\me\OneDrive\a.txt",
            r"C:\Evil\a.txt",
            r"C:\Http\a.txt",
            r"C:\None\a.txt",
        ] {
            assert_eq!(at(p), None, "{p}");
        }
    }

    // Ctrl+Shift+V with a SharePoint / OneDrive link: each kind of link to its place on this PC, or the reason.
    #[test]
    fn cloud_links_to_local() {
        let r = |a: &str, b: &str| (a.to_string(), b.to_string());
        let roots = [
            r("https://co.sharepoint.com/sites/Team/Shared Documents/", r"C:\Co\Team"),
            r("https://co-my.sharepoint.com/personal/me_co_com/Documents/", r"C:\Users\me\OneDrive - Co"),
            r("https://gov.sharepoint.us/sites/T/Docs", r"C:\Gov"),
            r("https://d.docs.live.net", r"C:\Users\me\OneDrive"),
        ];
        let at = |u: &str| cloud_link_local(clip_line(u), || roots.to_vec());
        for (url, want) in [
            // sharing links with the path in them
            ("https://co.sharepoint.com/:w:/r/sites/Team/Shared%20Documents/a.docx?d=w12ab&csf=1&web=1&e=x", r"C:\Co\Team\a.docx"),
            ("<https://co.sharepoint.com/:fl:/r/sites/Team/Shared%20Documents/b.loop>", r"C:\Co\Team\b.loop"),
            ("\"https://co.sharepoint.com/%3Af%3A/r/sites/Team/Shared%20Documents/%EB%B3%B4%EA%B3%A0?e=x\"", r"C:\Co\Team\보고"),
            ("https://co.sharepoint.com/:f:/r/sites/Team/Shared%20Documents", r"C:\Co\Team"),
            // pages in the browser
            ("https://co.sharepoint.com/sites/Team/Shared%20Documents/Forms/AllItems.aspx?id=%2Fsites%2FTeam%2FShared%20Documents%2F%EA%B2%AC%EC%A0%81%2Fx&viewid=1", r"C:\Co\Team\견적\x"),
            ("https://co.sharepoint.com/sites/Team/Shared%20Documents/Forms/AllItems.aspx?viewid=%2Fx", r"C:\Co\Team"),
            ("https://co.sharepoint.com/sites/Team/Shared%20Documents/Forms/AllItems.aspx?id=x", r"C:\Co\Team"), // no path: dropped
            ("https://co.sharepoint.com/sites/Team/Shared%20Documents/Forms/AllItems.aspx?RootFolder=%2Fsites%2FTeam%2FShared%20Documents%2Fx&FolderCTID=0x0120", r"C:\Co\Team\x"),
            ("https://co-my.sharepoint.com/my?ID=%2fpersonal%2fme_co_com%2fDocuments%2fa#top", r"C:\Users\me\OneDrive - Co\a"),
            ("https://co-my.sharepoint.com/personal/me_co_com/_layouts/15/onedrive.aspx?ga=1&id=%2Fpersonal%2Fme_co_com%2FDocuments%2Fa", r"C:\Users\me\OneDrive - Co\a"),
            // a name with % and # in it, decoded once
            ("https://co-my.sharepoint.com/my?id=%2Fpersonal%2Fme_co_com%2FDocuments%2F50%2525%20%2520%231.txt", r"C:\Users\me\OneDrive - Co\50%25 %20#1.txt"),
            // direct addresses, any tenant that is synced
            ("HTTPS://co.sharepoint.com/sites/team/Shared Documents/a.docx?web=1", r"C:\Co\Team\a.docx"),
            ("https://gov.sharepoint.us/:x:/r/sites/T/Docs/a.xlsx", r"C:\Gov\a.xlsx"),
        ] {
            assert_eq!(at(url), Ok(vec![want.to_string()]), "{url}");
        }
        assert_eq!(at("https://d.docs.live.net/12ab/a.docx").map(|p| p.len()), Ok(2));
        // text that is no web address never asks for the synced folders
        assert_eq!(cloud_link_local("Note: see the log", || panic!("registry read")), Err(Fail::ClipNoPath));
        for (url, why) in [
            ("https://co.sharepoint.com/:w:/s/Team/EaBcD?e=x", Fail::CloudNoPlace),
            ("https://co-my.sharepoint.com/:w:/g/personal/me_co_com/EaBcD", Fail::CloudNoPlace),
            ("https://co.sharepoint.com/:w:/r/sites/Team/_layouts/15/Doc.aspx?sourcedoc=%7B1%7D&file=a.docx", Fail::CloudNoPlace),
            ("https://co-my.sharepoint.com/my", Fail::CloudNoPlace),
            ("https://co.sharepoint.com/:w:", Fail::CloudNoPlace),
            ("https://co.sharepoint.com/sites/Other/Shared%20Documents/a.docx", Fail::CloudNotSynced),
            ("https://co.sharepoint.com/", Fail::CloudNotSynced),
            ("https://co.sharepoint.com/my?id=%2Fsites%2FTeam%2FShared%20Documents%2F..%2F..%2Fa", Fail::CloudNotSynced),
            ("https://co.sharepoint.com/my?id=%2Fsites%2FTeam%2FShared%20Documents%2F..%5Ca", Fail::CloudNotSynced),
            ("https://co.sharepoint.com.evil.example/sites/Team/Shared%20Documents/a.docx", Fail::ClipNoPath),
            ("https://evil.example/:w:/s/x", Fail::ClipNoPath),
            ("https://example.com/a.txt", Fail::ClipNoPath),
            ("https://", Fail::ClipNoPath),
            ("Note: see the log", Fail::ClipNoPath),
            ("", Fail::ClipNoPath),
        ] {
            assert_eq!(at(url), Err(why), "{url}");
        }
    }

    // Ctrl+G, N: folders, hidden and system files and downloads still coming in left out; the row says how long ago.
    #[test]
    fn new_files_list() {
        for (name, attr, ok) in [
            ("report.pdf", 0x20, true),
            ("Screenshot 1.PNG", 0x20, true),
            ("online.docx", 0x40_0020, true), // OneDrive, online only
            ("part", 0x80, true),             // a name, not an ending
            ("part.zip", 0x20, true),
            ("Folder", 0x10, false),
            ("desktop.ini", 0x26, false),
            ("hidden.txt", 0x22, false),
            ("Unconfirmed 1234.crdownload", 0x20, false),
            ("movie.mp4.PART", 0x20, false),
            ("a.partial", 0x20, false),
            ("a.Download", 0x20, false),
            ("a.opdownload", 0x20, false),
            ("a.tmp", 0x20, false),
        ] {
            assert_eq!(new_file_ok(name, attr), ok, "{name}");
        }
        let p = r"C:\Users\me\Downloads\R&D.pdf";
        assert_eq!(new_file_label(p, &ago_text(3, true)).as_deref(), Some("R&&D.pdf\tDownloads · 3분 전"));
        assert_eq!(new_file_label(p, &ago_text(0, false)).as_deref(), Some("R&&D.pdf\tDownloads · just now"));
        let t = |s: u64| std::time::UNIX_EPOCH + Duration::from_secs(s);
        let v = vec![(("a.pdf", t(5)), 5), (("b.png", t(9)), 9), (("c.zip", t(7)), 7)];
        assert_eq!(newest_first(v, 2), vec![("b.png", t(9)), ("c.zip", t(7))]);
    }

    // The shortcut window is the in-app manual: mouse-only actions (menus on right-click, drops, the session
    // card's ✕) must stay described there in both languages, not only the keys the README tables check.
    // A Korean row is taken at the English row's index, as shortcut_rows and the find box pair them.
    #[test]
    fn mouse_help_lists_mouse_actions() {
        let (en, ko) = (key_rows(KEYS_EN), key_rows(KEYS_KO));
        let check = |sec: usize, pick: &dyn Fn(&KeyRow) -> bool, en_words: &[&str], ko_words: &[&str]| {
            let i = en[sec].iter().position(pick).expect("row not found");
            let (e, k) = (&en[sec][i], &ko[sec][i]);
            for w in en_words {
                assert!(e.desc.contains(w), "{:?} lacks {w:?}: {}", e.keys, e.desc);
            }
            for w in ko_words {
                assert!(k.desc.contains(w), "{:?} lacks {w:?}: {}", k.keys, k.desc);
            }
        };
        let name = |n: &'static str| move |r: &KeyRow| r.keys[0].starts_with(n);
        check(1, &name("Tabs"), &["right-click", "move left / right"], &["오른쪽 클릭", "옮기기"]);
        check(1, &name("Drive buttons"), &["right-click", "Eject"], &["오른쪽 클릭", "꺼내기"]);
        check(1, &name("Load"), &["✕", "rename", "shortcut"], &["✕", "이름 바꾸기", "바로 가기"]);
        check(1, &name("Pane header"), &["right-click", "double-click", "drop a folder"], &["오른쪽 클릭", "더블클릭", "끌어다 놓"]);
        let key = |k: &'static str| move |r: &KeyRow| r.keys[0] == k;
        check(0, &key("Alt+↓"), &["right-click"], &["오른쪽 클릭"]);
        check(0, &key("F3"), &["Enter", "online-only"], &["Enter", "온라인 전용"]);
        // a mouse row's name ends at its first ": ", so a ": " inside its brackets cuts it ("Drive buttons (C: D: …)" did)
        for r in en[1].iter().chain(&ko[1]) {
            assert_eq!(r.keys[0].matches('(').count(), r.keys[0].matches(')').count(), "name cut short: {:?}", r.keys);
        }
    }

    // One row's keycaps as "context:key", context "" (anywhere), "filter" or "preview", so that losing
    // the filter's Alt+↓ or the preview's F2 / Del shows even while the plain one is still listed.
    // Keys break at ", " and " / " as key_rows does; a bare arrow keeps the modifiers before it
    // ("Alt+Shift+← / →" is Alt+Shift+→) so the two pane-arrow rows stay apart.
    fn doc_caps(ctx: &str, keys: &str) -> Vec<String> {
        let keys = keys.replace("Ctrl+C / X / V", "Ctrl+C/X/V").replace('휠', "wheel");
        let mut caps: Vec<String> = Vec::new();
        for k in keys.split(", ").flat_map(|p| p.split(" / ")) {
            let k = match caps.last() {
                Some(prev) if ["←", "→", "↑", "↓"].contains(&k) => format!("{}{k}", &prev[..prev.rfind('+').map_or(0, |i| i + 1)]),
                _ => k.to_string(),
            };
            caps.push(k);
        }
        caps.into_iter().map(|k| format!("{ctx}:{k}")).collect()
    }

    // The in-app list (KEYS_EN / KEYS_KO): the keyboard section, plus the Save button's line in the
    // mouse & buttons section, "Save (Ctrl+S)" / "저장 (Ctrl+S)", which the READMEs list as a key.
    fn app_key_rows(text: &str) -> Vec<Vec<String>> {
        let [kb, mouse] = key_rows(text);
        let mut rows: Vec<Vec<String>> = kb
            .iter()
            .map(|r| {
                let k = r.keys.join(" / ");
                let ctx = if r.desc.starts_with("In the preview:") || r.desc.starts_with("미리보기에서:") || k.contains(" in the preview") || k.contains("미리보기에서 ") {
                    "preview"
                } else if r.desc.starts_with("While renaming in a pane:") || r.desc.starts_with("패널에서 이름 바꾸는 중:") {
                    "rename"
                } else if k.contains(" in the filter") || k.contains("필터 칸에서 ") {
                    "filter"
                } else {
                    ""
                };
                let bare = [" in the filter", "필터 칸에서 ", " in the preview", "미리보기에서 "].iter().fold(k, |k, at| k.replace(at, ""));
                doc_caps(ctx, &bare)
            })
            .collect();
        rows.extend(mouse.iter().filter_map(|r| r.keys[0].split_once(" (Ctrl+")).map(|(_, k)| doc_caps("", &format!("Ctrl+{}", k.trim_end_matches(')')))));
        rows
    }

    // The first column of the table under `heading`, "(preview)" / "(in the filter)" tails as the context.
    fn readme_key_rows(md: &str, heading: &str) -> Vec<Vec<String>> {
        let table = md.split_once(heading).unwrap_or_else(|| panic!("no {heading:?} heading")).1;
        let tails = [(" (in the filter)", "filter"), (" (필터 칸에서)", "filter"), (" (preview)", "preview"), (" (미리보기)", "preview"), (" (while renaming)", "rename"), (" (이름 바꾸는 중)", "rename")];
        let rows = table.lines().skip_while(|l| !l.starts_with('|')).skip(2).take_while(|l| l.starts_with('|'));
        rows.map(|l| {
            let k = l[1..].split(" | ").next().unwrap().trim();
            let (k, ctx) = tails.iter().find_map(|(tail, ctx)| k.strip_suffix(tail).map(|k| (k, *ctx))).unwrap_or((k, ""));
            doc_caps(ctx, k)
        })
        .collect()
    }

    // The keys in the app's shortcut window (English and Korean) and in the README.md / README.ko.md
    // tables must agree, so a new shortcut can't ship missing from one of the four.
    #[test]
    fn shortcut_docs_match() {
        let same_rows = |what: &str, a: &[Vec<String>], b: &[Vec<String>]| {
            if let Some(i) = (0..a.len().max(b.len())).find(|&i| a.get(i) != b.get(i)) {
                panic!("{what}: row {} differs: {:?} vs {:?}", i + 1, a.get(i), b.get(i));
            }
        };
        let (en, ko) = (app_key_rows(KEYS_EN), app_key_rows(KEYS_KO));
        let md = readme_key_rows(include_str!("../README.md"), "\n## Keyboard shortcuts\n");
        let md_ko = readme_key_rows(include_str!("../README.ko.md"), "\n## 단축키\n");
        assert!(en.len() >= 40 && md.len() >= 40, "{} app rows, {} README rows", en.len(), md.len());
        same_rows("KEYS_EN vs KEYS_KO", &en, &ko);
        same_rows("README.md vs README.ko.md", &md, &md_ko);
        let set = |rows: &[Vec<String>]| rows.iter().flatten().cloned().collect::<std::collections::BTreeSet<_>>();
        let (app, doc) = (set(&en), set(&md));
        let only_app: Vec<_> = app.difference(&doc).collect();
        let only_doc: Vec<_> = doc.difference(&app).collect();
        assert!(
            only_app.is_empty() && only_doc.is_empty(),
            "in the app's shortcut list but not the README tables: {only_app:?}; in the README tables but not the app's list: {only_doc:?}"
        );
        for k in [":F1", ":Ctrl+S", "filter:Alt+↓", "preview:F2", "preview:Del", "rename:F2", ":Ctrl+Alt+Shift+→", ":Ctrl+C/X/V"] {
            assert!(app.contains(k), "{k}");
        }
    }

    // Every view menu item is named in README.md / README.ko.md as "View > <its name>" / "보기 > <이름>",
    // word for word as on the menu, so a reader can find it there (and a renamed item can't leave the docs behind).
    #[test]
    fn view_menu_names_in_readmes() {
        let (md, md_ko) = (include_str!("../README.md"), include_str!("../README.ko.md"));
        // Help is the F1 row of the shortcut table and About only shows the version: neither is a setting to find.
        // The language item ("한국어 (Korean)") is not in these tables; the READMEs name it as English or Korean.
        let skip = [ID_HELP, ID_ABOUT];
        let mut names: Vec<(&str, &str)> = VIEW_TOP.iter().chain(&VIEW_END).chain(&VIEW_BUTTONS).filter(|v| !skip.contains(&v.0)).map(|v| (v.1, v.2)).collect();
        names.extend([VIEW_COLOUR, VIEW_TONE, VIEW_TEXT]);
        // the Windows integration submenu's items by their path: "View > Windows integration > <name>"
        let names = names.into_iter().map(|n| ("", n)).chain(VIEW_WIN.iter().map(|v| (" > ", (v.1, v.2))));
        let missing: Vec<String> = names
            .flat_map(|(sub, (en, ko))| {
                let (sub_en, sub_ko) = if sub.is_empty() { (String::new(), String::new()) } else { (menu_shown(VIEW_WIN_ITEM.0) + sub, menu_shown(VIEW_WIN_ITEM.1) + sub) };
                let en = format!("View > {sub_en}{}", menu_shown(en));
                let ko = format!("보기 > {sub_ko}{}", menu_shown(ko));
                [(md, en, "README.md"), (md_ko, ko, "README.ko.md")]
            })
            .filter(|(doc, want, _)| !doc.contains(want.as_str()))
            .map(|(_, want, file)| format!("{file}: {want:?}"))
            .collect();
        assert!(missing.is_empty(), "view menu items the READMEs don't name as on the menu:\n{}", missing.join("\n"));
    }

    // The other way round: every "View > …" / "보기 > …" in the READMEs starts with a real view menu item, and a
    // submenu followed by " > " goes on with one of that submenu's items. Explorer's own View menu is skipped.
    // shortcut: only the start of the name is checked, so "보기 > 폴더 트리<stray tail>" still passes.
    #[test]
    fn readme_view_paths_exist() {
        let pick = |ko: bool| move |v: &(&str, &str)| menu_shown(if ko { v.1 } else { v.0 });
        let mut bad = Vec::new();
        // the F1 guide's paths too
        let guide = [false, true].map(|ko| guide_lines(ko).join("\n"));
        assert!(guide[0].contains("View > ") && guide[1].contains("보기 > "));
        for (file, doc, ko, head, skip) in [
            ("README.md", include_str!("../README.md"), false, "View > ", "Explorer's "),
            ("README.ko.md", include_str!("../README.ko.md"), true, "보기 > ", "탐색기 '"),
            ("F1 guide", guide[0].as_str(), false, "View > ", "Explorer's "),
            ("F1 guide (Korean)", guide[1].as_str(), true, "보기 > ", "탐색기 '"),
        ] {
            let p = pick(ko);
            let subs = [
                (p(&VIEW_WIN_ITEM), VIEW_WIN.iter().map(|v| p(&(v.1, v.2))).collect::<Vec<_>>()),
                (p(&VIEW_COLOUR), [ACCENT_SYS_ITEM, ACCENT_PICK_ITEM].iter().chain(&ACCENT_ITEMS).map(&p).collect()),
                (p(&VIEW_TONE), TONE_ITEMS.iter().map(&p).collect()),
                (p(&VIEW_TEXT), TEXT_ITEMS.iter().map(&p).collect()),
            ];
            let mut top: Vec<String> = VIEW_TOP.iter().chain(&VIEW_BUTTONS).chain(&VIEW_END).map(|v| p(&(v.1, v.2))).collect();
            top.extend(subs.iter().map(|s| s.0.clone()));
            top.push(menu_shown(VIEW_LANG));
            for (n, line) in doc.lines().enumerate() {
                for (i, _) in line.match_indices(head) {
                    if line[..i].ends_with(skip) {
                        continue;
                    }
                    let rest = &line[i + head.len()..];
                    let ok = match subs.iter().find(|(s, _)| rest.starts_with(&format!("{s} > "))) {
                        Some((s, items)) => items.iter().any(|it| rest[s.len() + 3..].starts_with(it.as_str())),
                        None => top.iter().any(|t| rest.starts_with(t.as_str())),
                    };
                    if !ok {
                        bad.push(format!("{file}:{}: {}{rest}", n + 1, head));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "README view menu paths not on the menu:\n{}", bad.join("\n"));
    }

    // The view menu's underlined letters (Alt or F10, let go, then the letter): one '&' per item, the same letter
    // in English and Korean (Korean in a "(&X)" tail before the key). Windows picks an item whose letter is its own
    // at once and only steps between items sharing one (Enter picks), so no letter is shared by three and the
    // everyday settings have theirs alone. The Selection colour submenu's letters are all its own.
    #[test]
    fn view_menu_letters() {
        let letter = |en: &str, ko: &str| -> char {
            assert_eq!((en.matches('&').count(), ko.matches('&').count()), (1, 1), "{en} / {ko}");
            let c = mnemonic(en).unwrap_or_else(|| panic!("no letter: {en}"));
            assert!(c.is_ascii_uppercase(), "{en}");
            assert_eq!(mnemonic(ko), Some(c), "{en} / {ko}");
            // the language item is one line for both languages
            assert!(ko == en || ko.split('\t').next().unwrap().contains(&format!("(&{c})")), "{ko}");
            c
        };
        // the top level as make_menus puts it up (Selection colour's heading as 0, Windows integration's as 1, the background tone's as 2, the text size's as 3)
        let mut top = vec![VIEW_BUTTONS[0]];
        for v in VIEW_TOP {
            if v.0 == ID_FOLLOW {
                top.extend([(1, VIEW_WIN_ITEM.0, VIEW_WIN_ITEM.1), VIEW_BUTTONS[1]]);
            }
            top.push(v);
        }
        top.extend([(0, VIEW_COLOUR.0, VIEW_COLOUR.1), (2, VIEW_TONE.0, VIEW_TONE.1), (3, VIEW_TEXT.0, VIEW_TEXT.1), (ID_LANG, VIEW_LANG, VIEW_LANG)]);
        top.extend(VIEW_END);
        let of: std::collections::HashMap<usize, char> = top.iter().map(|&(id, en, ko)| (id, letter(en, ko))).collect();
        assert_eq!(of.len(), top.len());
        let users = |c: char| of.values().filter(|&&l| l == c).count();
        for (id, en, _) in &top {
            assert!(users(of[id]) <= 2, "{} is shared by three or more ({en})", of[id]);
        }
        for id in [ID_TB_LAYOUT as usize, ID_HIDDEN, ID_EXT, ID_TB_THEME as usize, ID_LANG, ID_TOUR, ID_KEYS, ID_TABS, 1] {
            assert_eq!(users(of[&id]), 1, "{id}: its letter {} is shared", of[&id]);
        }
        // the Windows integration submenu: its own letters (Alt, N, then S starts with Windows, N the notification area)
        let mut win: Vec<char> = VIEW_WIN.iter().map(|&(_, en, ko)| letter(en, ko)).collect();
        let n = win.len();
        win.sort();
        win.dedup();
        assert_eq!(win.len(), n, "a Windows integration letter is used twice");
        // the letters the READMEs name (X, K, L) and H
        assert_eq!((of[&ID_EXT], of[&ID_HIDDEN], of[&ID_LANG], of[&(ID_TB_LAYOUT as usize)]), ('X', 'H', 'K', 'L'));
        assert_eq!(menu_shown(VIEW_LANG), "한국어 (Korean)");
        // the Selection colour submenu: its own letters; the presets' names as the pane colour labels have them
        let mut sub = vec![letter(ACCENT_SYS_ITEM.0, ACCENT_SYS_ITEM.1), letter(ACCENT_PICK_ITEM.0, ACCENT_PICK_ITEM.1)];
        for (k, (en, ko)) in ACCENT_ITEMS.iter().enumerate() {
            sub.push(letter(en, ko));
            assert_eq!((menu_shown(en), menu_shown(ko)), (ACCENT_EN[k].to_string(), LIGHT.accents[k].0.to_string()));
        }
        let n = sub.len();
        sub.sort();
        sub.dedup();
        assert_eq!(sub.len(), n, "a Selection colour letter is used twice");
        let tones: std::collections::HashSet<char> = TONE_ITEMS.iter().map(|&(en, ko)| letter(en, ko)).collect();
        assert_eq!(tones.len(), TONE_ITEMS.len(), "a background tone letter is used twice");
        let sizes: std::collections::HashSet<char> = TEXT_ITEMS.iter().map(|&(en, ko)| letter(en, ko)).collect();
        assert_eq!(sizes.len(), TEXT_ITEMS.len(), "a text size letter is used twice");
        for ((en, ko), pct) in TEXT_ITEMS.iter().zip(TEXT_SIZES) {
            assert!(menu_shown(en).ends_with(&format!(" {pct}%")) && menu_shown(ko).ends_with(&format!(" {pct}%")), "{en} / {ko}");
        }
        // the shortcut window's and both READMEs' Alt / F10 row give an example that picks at once: X
        let ext = VIEW_TOP.iter().find(|v| v.0 == ID_EXT).unwrap();
        let docs = [
            (KEYS_EN, "Alt / F10\t", menu_shown(ext.1)),
            (KEYS_KO, "Alt / F10\t", menu_shown(ext.2)),
            (include_str!("../README.md"), "| Alt / F10 |", menu_shown(ext.1)),
            (include_str!("../README.ko.md"), "| Alt / F10 |", menu_shown(ext.2)),
        ];
        for (text, start, name) in docs {
            let row = text.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no {start:?} row"));
            assert!(row.contains(&format!("X: {name}")), "{row}");
        }
    }

    // The keys View > Total Commander keys changes that key_words sees (not Tab).
    const TC_KEY_CAPS: &str = "F4 F5 F6 F8 Ctrl+R";

    // Menu help on the status line: every view menu item and every fixed ⇄ menu command (and each of their
    // submenu headings) has an English and a Korean line, short enough for the note's chip, with no '&' (drawn
    // with DT_NOPREFIX) or {n}; a key it names (Ctrl+Z, Windows' undo, aside) is the menu item's own. The two menus
    // are checked apart: their numbers overlap (201, 205 …).
    #[test]
    fn menu_help_lines() {
        let wide = |s: &str| s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>();
        let check = |what: String, label: (&str, &str), help: &dyn Fn(bool) -> Option<&'static str>| {
            let (en, ko) = (help(false).unwrap_or_else(|| panic!("{what}: no English help")), help(true).unwrap_or_else(|| panic!("{what}: no Korean help")));
            assert_ne!(en, ko, "{what}");
            assert!(ko.chars().any(hangul), "{what}: {ko}");
            for (text, label) in [(en, label.0), (ko, label.1)] {
                assert!(!text.contains(['&', '{', '\t']), "{what}: {text}");
                assert!(wide(text) <= 80, "{what}: too long for the note's chip ({}): {text}", wide(text));
                let keys = |s: &str| key_words(s).into_iter().collect::<std::collections::BTreeSet<_>>();
                let mut said = keys(text);
                said.remove("Ctrl+Z");
                assert!(said.is_empty() || said == keys(label), "{what}: {text:?} names other keys than {label:?}");
            }
        };
        // the view menu, as make_menus puts it up, and the Selection colour heading (its first item)
        let mut view: Vec<(usize, &str, &str)> = VIEW_TOP.iter().chain(&VIEW_WIN).chain(&VIEW_END).chain(&VIEW_BUTTONS).copied().collect();
        view.push((ID_LANG, "", ""));
        view.extend([(ID_ACCENT_SYS, "", ""), (ID_ACCENT_PICK, "", "")]);
        view.extend((0..LIGHT.accents.len()).map(|k| (ID_ACCENT + k, "", "")));
        view.extend((0..TONE_ITEMS.len()).map(|k| (ID_TONE + k, "", "")));
        view.extend((0..TEXT_ITEMS.len()).map(|k| (ID_TEXT + k, "", "")));
        for (id, en, ko) in view {
            // this one's help is the keys it turns on
            let (en, ko) = if id == ID_TC_KEYS { (TC_KEY_CAPS, TC_KEY_CAPS) } else { (en, ko) };
            check(format!("view {id}"), (en, ko), &|ko| view_help(id, false, ko));
        }
        check("view: Selection colour".into(), ("", ""), &|ko| view_help(ID_ACCENT_SYS, true, ko));
        check("view: background tone".into(), ("", ""), &|ko| view_help(ID_TONE, true, ko));
        check("view: text size".into(), ("", ""), &|ko| view_help(ID_TEXT, true, ko));
        check("view: Windows integration".into(), ("", ""), &|ko| view_help(VIEW_WIN[0].0, true, ko));
        assert_eq!(view_help(0, false, false), None);
        // the ⇄ menu: pane rows, other folders, the shell helpers; (number, label, also a submenu's first item)
        let mut open: Vec<(usize, (&str, &str), bool)> = vec![];
        for k in [0, MAXP - 1] {
            open.extend([(ID_OPEN_TO + k, ("", ""), false), (ID_SWAP_TO + k, M_SWAP, true), (ID_COPY_TO + k, M_COPY, true), (ID_MOVE_TO + k, M_MOVE, true)]);
            open.extend([(ID_DIFF_TO + k, M_DIFF, true), (ID_LOCK_TO + k, M_LOCK, true), (ID_WM_PANE + k, M_WM_PANE, true), (ID_UNPACK_TO + k, M_UNPACK, true)]);
            open.extend([(ID_SKEL_TO + k, M_SKEL, true), (ID_PACK_TO + k, M_PACK, true), (ID_NEWER_TO + k, M_NEWER, true), (ID_KEEP_TO + k, M_KEEP, true), (ID_HAVE_TO + k, M_HAVE, true)]);
            open.extend([(ID_EXTRA_TO + k, M_EXTRA, true), (ID_EXTRA_TO + k, M_EXTRA_STOP, false), (ID_FASTCOPY_TO + k, M_FASTCOPY, true)]);
            open.extend([(ID_MOVED_TO + k, M_MOVED, true), (ID_MOVED_TO + k, M_MOVED_STOP, false)]);
        }
        open.push((ID_SKEL_CHOOSE, M_SKEL, true)); // the submenu's first row with no other pane
        open.push((ID_NEWER_CHOOSE, M_NEWER, true));
        open.push((ID_KEEP_CHOOSE, M_KEEP, true));
        open.extend([(ID_FASTCOPY_CHOOSE, M_FASTCOPY, true), (ID_FASTCOPY_STOP, M_FASTCOPY_STOP, false)]);
        for n in [0, SEND_SLOTS - 1] {
            open.extend([(ID_SEND_COPY + n, M_COPY, true), (ID_SEND_MOVE + n, M_MOVE, true)]);
        }
        open.extend([(ID_CHOOSE_COPY, M_CHOOSE, true), (ID_CHOOSE_MOVE, M_CHOOSE, true)]);
        open.extend([(ID_AGAIN, M_AGAIN_COPY, false), (ID_AGAIN, M_AGAIN_MOVE, false), (ID_COPY_ALL, M_COPY_ALL, false), (ID_MOVE_LINK, M_MOVE_LINK, false), (ID_MOVE_LINK, M_LINK_BACK, false)]);
        let shell = [
            (ID_INUSE, M_INUSE), (ID_WM_PAIR, M_WM_PAIR), (ID_HASH, M_HASH), (ID_HASH, M_HASH_STOP), (ID_GROUP, M_GROUP), (ID_GROUP, M_GROUP_N),
            (ID_UNGROUP, M_UNGROUP), (ID_UNGROUP, M_UNGROUP_N),
            (ID_STAMP, M_STAMP), (ID_STAMP, M_STAMP_N), (ID_COPIES, M_COPIES), (ID_REPLACE, M_REPLACE), (ID_LOGIN, M_LOGIN), (ID_EMPTY, M_EMPTY), (ID_EMPTY, M_EMPTY_STOP), (ID_JUNK, M_JUNK), (ID_JUNK, M_JUNK_STOP), (ID_COMPOSE, M_COMPOSE), (ID_COMPOSE, M_COMPOSE_STOP), (ID_DUPES, M_DUPES), (ID_DUPES, M_DUPES_STOP), (ID_DUPES, M_HAVE_STOP), (ID_DUPES, M_SAME_STOP), (ID_SAME, M_SAME), (ID_THUMBS, M_THUMBS), (ID_THUMBS, M_THUMBS_STOP), (ID_THUMBS_NEW, M_THUMBS_NEW), (ID_OLDVER, M_OLDVER), (ID_GREP, M_GREP), (ID_USAGE, M_USAGE),
            (ID_LIST, M_LIST), (ID_LIST, M_LIST_N), (ID_CLIPADD, M_CLIPADD), (ID_CLIPADD, M_CLIPADD_N), (ID_RESTORE, M_RESTORE), (ID_PAIRS, M_PAIRS), (ID_CLIPSEL, M_CLIPSEL), (ID_MKLIST, M_MKLIST),
            (ID_EXPLORER, M_EXPLORER), (ID_EXPLORER, M_EXPLORER_SEL), (ID_WT_TABS, M_WT_TABS), (ID_LINK, M_LINK), (ID_LINK, M_LINK_PLACE), (ID_UNBLOCK, M_UNBLOCK), (ID_UNDELETE, M_UNDELETE), (ID_UNSYNCED, M_UNSYNCED), (ID_CONFLICTS, M_CONFLICTS), (ID_FETCH, M_FETCH), (ID_FETCH, M_FETCH_STOP), (ID_FREEUP, M_FREEUP), (ID_CHANGED, M_CHANGED), (ID_CHANGED, M_CHANGED_STOP), (ID_LONGPATH, M_LONGPATH), (ID_LONGPATH, M_LONGPATH_STOP),
            (ID_NEWER_STOP, M_NEWER_STOP), (ID_SPLIT_STOP, M_SPLIT_STOP), (ID_DOCCMP, M_DOCCMP), (ID_RECODE, M_RECODE), (ID_MERGE, M_MERGE), (ID_PRINT, M_PRINT), (ID_PRINT, M_PRINT_STOP),
        ];
        open.extend(shell.map(|(id, l)| (id, l, false)));
        open.extend((0..3).flat_map(|k| [(ID_ORG + k, M_ORG, true), (ID_PHOTO + k, M_PHOTO, true), (ID_TOUCH + k, M_TOUCH, true)]));
        open.extend([(ID_PHOTO_CLEAN, M_PHOTO_CLEAN, false), (ID_PHOTO_PDF, M_PHOTO, true), (ID_DOC_PICS, M_DOC_PICS, false), (ID_ORG_KIND, M_ORG, true), (ID_ORG_NAME, M_ORG, true), (ID_ORG_MATCH, M_ORG, true),(ID_TOUCH_DIRS, M_TOUCH, true)]);
        open.extend((0..PARTS.len()).map(|k| (ID_ORG_PART + k, M_ORG, true)));
        open.extend((ID_SPLIT..=ID_JOIN).map(|id| (id, M_SPLIT, true)));
        open.extend((ID_WALL..ID_WALL + WALL_ROWS).map(|id| (id, M_WALL, true)));
        for (id, label, sub) in open {
            check(format!("⇄ {id}"), label, &|ko| open_in_help(id, false, ko));
            if sub {
                check(format!("⇄ {id} heading"), label, &|ko| open_in_help(id, true, ko));
            }
        }
        for head in [false, true] {
            check("⇄ what fits the selection".into(), M_FIT, &|ko| open_in_help(ID_FIT, head, ko));
        }
        // title rows and numbers the menu never puts up say nothing
        for p in [0, 17, 441, 1138, 5000] {
            assert_eq!(open_in_help(p, false, false), None, "{p}");
        }
    }

    // A grey ⇄ item says what is missing now, in the order its menu function asks; where the state doesn't tell for
    // sure it says nothing (open_in_help's line stays). Every line keeps the menu help's rules.
    #[test]
    fn grey_reasons() {
        let fine = OpenInState { picked: Ok(1), no_dirs: true, archive: true, on_disk: true, alone: false, busy: false, no_unblock: false, merge: true, docs: true, walls: true, login: NoLogin::Fine };
        let none = OpenInState { picked: Err(Pick::Empty), no_dirs: false, archive: false, ..fine };
        let ko = |id: usize, head: bool, s: OpenInState| grey_why(id, head, &s, true).unwrap_or("");
        // nothing selected: every item that needs a selection says so, headings too
        let needs = [
            (ID_FIT, true), (ID_INUSE, false), (ID_CLIPADD, false), (ID_PRINT, false), (ID_HASH, false), (ID_DOCCMP, false), (ID_UNBLOCK, false), (ID_RECODE, false), (ID_MERGE, false),
            (ID_GROUP, false), (ID_UNGROUP, false), (ID_STAMP, false), (ID_COPIES, false), (ID_REPLACE, false), (ID_LOGIN, false), (ID_PACK_TO, true), (ID_UNPACK_TO, true), (ID_SKEL_CHOOSE, true), (ID_NEWER_CHOOSE, true), (ID_FASTCOPY_CHOOSE, true),
            (ID_SPLIT, true), (ID_ORG, true), (ID_TOUCH, true), (ID_TOUCH, false), (ID_TOUCH_DIRS, false), (ID_PHOTO, false), (ID_PHOTO_CLEAN, false), (ID_PHOTO_PDF, false), (ID_DOC_PICS, false), (ID_WALL, true),
        ];
        for (id, head) in needs {
            assert!(ko(id, head, none).starts_with("지금은 고른 항목이 없음"), "{id}");
            assert!(ko(id, head, OpenInState { picked: Err(Pick::TooMany), ..none }).contains("1만 개"), "{id}");
            assert!(ko(id, head, OpenInState { picked: Err(Pick::Unreadable), ..none }).contains("디스크 파일이 아닌"), "{id}");
            // grey for a reason the state doesn't hold
            if ![ID_DOCCMP, ID_SKEL_CHOOSE, ID_MERGE].contains(&id) {
                assert_eq!(ko(id, head, fine), "", "{id}");
            }
        }
        // the checksum: folders, then the count, then the job under way
        let many = OpenInState { picked: Ok(HASH_MAX + 1), busy: true, ..fine };
        assert!(ko(ID_HASH, false, OpenInState { no_dirs: false, ..many }).starts_with("폴더가 섞여"));
        assert!(ko(ID_HASH, false, many).contains(&format!("{HASH_MAX}개까지")));
        assert!(grey_why(ID_HASH, false, &many, false).unwrap().contains(&format!("up to {HASH_MAX}")));
        assert!(ko(ID_HASH, false, OpenInState { picked: Ok(HASH_MAX), ..many }).contains("도는 중"));
        // 2 documents: with 2 selected it is their kind, or a comparison under way
        assert!(ko(ID_DOCCMP, false, OpenInState { picked: Ok(3), ..fine }).contains("정확히 2개"));
        assert_eq!(ko(ID_DOCCMP, false, OpenInState { picked: Ok(2), ..fine }), "");
        // files to combine: a folder among them, one alone, then other types; with nothing wrong a run is under way
        let two = OpenInState { picked: Ok(2), ..fine };
        assert!(ko(ID_MERGE, false, OpenInState { no_dirs: false, merge: false, ..two }).starts_with("폴더가 섞여"));
        assert!(ko(ID_MERGE, false, OpenInState { merge: false, ..fine }).contains("2개 이상"));
        assert!(ko(ID_MERGE, false, OpenInState { merge: false, ..two }).contains(&format!("{}개까지", group_digits(MERGE_MAX as u64))));
        assert_eq!(ko(ID_MERGE, false, two), "");
        // pictures out of documents: a folder among them, then no document
        assert!(ko(ID_DOC_PICS, false, OpenInState { no_dirs: false, docs: false, ..fine }).starts_with("폴더가 섞여"));
        assert!(ko(ID_DOC_PICS, false, OpenInState { docs: false, ..fine }).starts_with("고른 문서가 없음"));
        // the desktop background: a folder among them, then no photo of its kinds
        assert!(ko(ID_WALL, true, OpenInState { no_dirs: false, walls: false, ..fine }).starts_with("폴더가 섞여"));
        assert!(ko(ID_WALL, true, OpenInState { walls: false, ..fine }).contains("JPG·PNG·BMP·TIFF"));
        assert!(ko(ID_UNPACK_TO, true, OpenInState { archive: false, ..fine }).contains("ZIP·7z·RAR"));
        assert!(ko(ID_SPLIT, true, OpenInState { picked: Ok(2), ..fine }).contains("하나만"));
        assert!(ko(ID_SPLIT, true, OpenInState { no_dirs: false, ..fine }).contains("하나만"));
        assert!(ko(ID_COPIES, false, OpenInState { picked: Ok(2), ..fine }).contains("하나만"));
        assert_eq!(ko(ID_COPIES, false, OpenInState { no_dirs: false, ..fine }), "");
        for s in [OpenInState { picked: Ok(2), ..fine }, OpenInState { no_dirs: false, ..fine }] {
            assert!(ko(ID_REPLACE, false, s).contains("하나만"));
        }
        // to open at sign-in: up to 10, none in the Startup folder already, and Grids has its own setting
        assert!(ko(ID_LOGIN, false, OpenInState { picked: Ok(LOGIN_MAX + 1), ..fine }).contains(&format!("{LOGIN_MAX}개까지")));
        assert_eq!(ko(ID_LOGIN, false, OpenInState { picked: Ok(LOGIN_MAX), on_disk: false, ..fine }), "");
        assert!(ko(ID_LOGIN, false, OpenInState { login: NoLogin::Startup, ..fine }).contains("시작 프로그램 폴더"));
        assert!(ko(ID_LOGIN, false, OpenInState { login: NoLogin::Grids, ..fine }).contains("Windows 연동"));
        // only the folder structure needs a folder
        assert!(ko(ID_SKEL_CHOOSE, true, fine).contains("폴더를 고르세요"));
        assert_eq!(ko(ID_SKEL_CHOOSE, true, OpenInState { no_dirs: false, ..fine }), "");
        // This PC, the Recycle Bin: the place comes before the selection, but not where only the selection counts
        let away = OpenInState { on_disk: false, ..none };
        for id in [ID_EMPTY, ID_JUNK, ID_COMPOSE, ID_UNDELETE, ID_CHANGED, ID_LONGPATH, ID_OLDVER, ID_GREP, ID_USAGE, ID_CLIPSEL, ID_MKLIST, ID_DUPES, ID_SAME, ID_THUMBS, ID_GROUP, ID_UNBLOCK] {
            assert!(ko(id, false, away).starts_with("여기서는 못 씀"), "{id}");
        }
        assert!(ko(ID_THUMBS, false, fine).contains("네트워크 폴더는 안 됨"));
        assert!(ko(ID_PHOTO, true, away).starts_with("여기서는 못 씀"));
        assert!(ko(ID_INUSE, false, away).starts_with("지금은 고른 항목이 없음"));
        // the other pane: only the headings, a grey row inside keeps its own line
        let alone = OpenInState { alone: true, on_disk: false, busy: true, ..fine };
        for id in [ID_SWAP_TO, ID_LOCK_TO, ID_DIFF_TO, ID_HAVE_TO, ID_EXTRA_TO, ID_MOVED_TO, ID_WM_PANE] {
            assert!(ko(id, true, alone).starts_with("패널이 하나뿐"), "{id}");
            assert_eq!((ko(id, false, alone), ko(id, true, fine)), ("", ""), "{id}");
        }
        let busy = OpenInState { busy: true, ..none };
        for (id, head) in [(ID_DUPES, false), (ID_SAME, false), (ID_HAVE_TO, true)] {
            assert!(ko(id, head, busy).contains("도는 중"), "{id}");
        }
        // left to open_in_help on purpose, and title rows
        let worst = OpenInState { alone: true, on_disk: false, busy: true, no_unblock: true, ..none };
        for id in [0, ID_AGAIN, ID_OPEN_TO, ID_COPY_TO, ID_MOVE_TO, ID_UNSYNCED, ID_CONFLICTS, ID_FETCH, ID_FREEUP, ID_LINK, ID_EXPLORER, ID_WT_TABS, ID_LIST, ID_RESTORE, ID_KEEP_CHOOSE, ID_UNBLOCK, ID_TOUCH + 2] {
            assert_eq!(ko(id, false, worst), "", "{id}");
        }
        // every line there is, in both languages
        let wide = |s: &str| s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>();
        let mut seen = std::collections::BTreeSet::new();
        for picked in [Err(Pick::Empty), Err(Pick::TooMany), Err(Pick::Unreadable), Ok(1), Ok(HASH_MAX + 1)] {
            for bits in 0..256 {
                let on = |b: usize| bits >> b & 1 == 1;
                let s = OpenInState { picked, no_dirs: on(0), archive: on(1), on_disk: on(2), alone: on(3), busy: on(4), no_unblock: false, merge: on(5), docs: on(6), walls: on(7), login: [NoLogin::Fine, NoLogin::Startup, NoLogin::Grids][bits % 3] };
                for (id, head) in (0..2000).flat_map(|id| [(id, false), (id, true)]) {
                    let (en, ko) = (grey_why(id, head, &s, false), grey_why(id, head, &s, true));
                    assert_eq!(en.is_some(), ko.is_some(), "{id}");
                    seen.extend(en.zip(ko));
                }
            }
        }
        assert_eq!(seen.len(), 21);
        for (en, ko) in seen {
            assert!(!en.chars().any(hangul) && ko.chars().any(hangul), "{en} / {ko}");
            for text in [en, ko] {
                assert!(!text.contains(['&', '{', '\t']) && wide(text) <= 80, "{} {text}", wide(text));
            }
        }
    }

    // Shift+F1's explanations: every part has an English and a Korean line naming the same keys, each key in the
    // shortcut window's list.
    #[test]
    fn help_texts() {
        use HelpArea::*;
        let keys = |s: &str| key_words(s).into_iter().collect::<std::collections::BTreeSet<_>>();
        let listed: std::collections::BTreeSet<String> = app_key_rows(KEYS_EN).iter().flatten().flat_map(|k| key_words(&k[k.find(':').unwrap() + 1..])).collect();
        for a in [Header, Address, Edit, Filter, Tabs, List, Tree, Status, Border, Toolbar] {
            let (en, ko) = (help_text(a, false), help_text(a, true));
            assert!(!en.is_empty() && !en.chars().any(hangul) && ko.chars().any(hangul), "{a:?}: {en} / {ko}");
            assert_eq!(keys(en), keys(ko), "{a:?}: {en} / {ko}");
            // the boxes' lines are field_desc's, checked with their hints
            for k in keys(en).into_iter().filter(|_| !matches!(a, Edit | Filter)) {
                assert!(listed.contains(&k), "{a:?}: {k} is not in the shortcut list");
            }
        }
    }

    // The F1 guide's text in one language: each task and its steps, then the lines under them.
    fn guide_lines(ko: bool) -> Vec<&'static str> {
        GUIDE.iter().flat_map(|(task, steps)| std::iter::once(task).chain(*steps)).chain(&GUIDE_MORE).map(|p| if ko { p.1 } else { p.0 }).collect()
    }

    // The F1 guide: 2 to 4 steps a task, the same `keys` in both languages, each shortcut in the shortcut window's list
    // (Ctrl+Z, Windows' undo, aside), and a page with nothing loaded from outside, each task's link with its place.
    #[test]
    fn guide_page() {
        let listed: std::collections::BTreeSet<String> = app_key_rows(KEYS_EN).iter().flatten().flat_map(|k| key_words(&k[k.find(':').unwrap() + 1..])).collect();
        let marked = |s: &str| {
            assert_eq!(s.matches('`').count() % 2, 0, "{s}");
            let mut v: Vec<String> = s.split('`').skip(1).step_by(2).map(String::from).collect();
            v.sort(); // the two languages may name them in another order
            v
        };
        for (task, steps) in &GUIDE {
            assert!((2..=4).contains(&steps.len()), "{}", task.0);
        }
        let (en, ko) = (guide_lines(false), guide_lines(true));
        for (e, k) in en.iter().zip(&ko) {
            assert!(k.chars().any(hangul), "{k}");
            assert_eq!(marked(e), marked(k), "{e} / {k}");
            for key in marked(e).iter().flat_map(|m| key_words(m)) {
                assert!(key == "Ctrl+Z" || listed.contains(&key), "{e}: {key} is not in the shortcut list");
            }
            // no shortcut left without its marks, unchecked and plain on the page
            for s in [e, k] {
                let plain = s.split('`').step_by(2).collect::<Vec<_>>().join(" ");
                assert!(key_words(&plain).is_empty(), "{s}");
            }
        }
        assert!(en.iter().any(|l| l.contains(LOAD_SAVE_LABEL.0)) && ko.iter().any(|l| l.contains(LOAD_SAVE_LABEL.1)));
        for (is_ko, readme) in [(false, "/README.md\""), (true, "/README.ko.md\"")] {
            let h = guide_html(is_ko, "9.9.9");
            assert!(h.starts_with("<!doctype html>") && h.contains("<meta charset=\"utf-8\">") && h.contains("9.9.9</h1>"));
            for out in ["<script", "<link", "<img", "src=", "@import", "url("] {
                assert!(!h.contains(out), "{out}");
            }
            assert!(!h.contains('`') && h.contains("<kbd>Ctrl+M</kbd>") && h.contains(" &gt; "));
            assert_eq!(h.matches("<ol>").count(), GUIDE.len());
            for i in 0..GUIDE.len() {
                assert!(h.contains(&format!("<a href=\"#t{i}\">")) && h.contains(&format!("<h2 id=\"t{i}\">")), "{i}");
            }
            // the one address outside: the README in this language
            assert_eq!((h.matches("href=\"http").count(), h.matches(readme).count()), (1, 1));
        }
    }

    // The practice folder's files (View > Practice folder): both languages name the same keys, each in the shortcut
    // window's list (Ctrl+Z, Windows' undo, aside).
    #[test]
    fn practice_keys() {
        let listed: std::collections::BTreeSet<String> = app_key_rows(KEYS_EN).iter().flatten().flat_map(|k| key_words(&k[k.find(':').unwrap() + 1..])).collect();
        let keys = |s: &str| key_words(s).into_iter().collect::<std::collections::BTreeSet<_>>();
        for (en, ko) in FILES.iter().flat_map(|(name, text)| [name, text]) {
            assert!(!en.chars().any(hangul) && ko.chars().any(hangul), "{en} / {ko}");
            assert_eq!(keys(en), keys(ko), "{en} / {ko}");
            for key in keys(en) {
                assert!(key == "Ctrl+Z" || listed.contains(&key), "{en}: {key} is not in the shortcut list");
            }
        }
        for key in ["Ctrl+M", "Shift+F2", "Alt+F7", "Ctrl+Shift+R", "Ctrl+Z"] {
            assert!(FILES.iter().any(|(_, text)| keys(text.0).contains(key)), "{key}");
        }
    }

    // A view menu switch flipped by hand says what it is now and how to undo it (toggle_note): every view menu item
    // has an English and a Korean line for on and for off, or is on the list of ones left out on purpose (so a new
    // item can't be missed). Each line keeps the menu help's rules (chip width, no '&', '{' or tab), names the menu
    // item's own key (in both shortcut tables) or else the view menu (Alt), and a "> name" is the item's name as shown.
    #[test]
    fn toggle_notes() {
        // not switches, or switches that say how it went either way themselves (src/shellx.rs)
        let quiet = [ID_GATHER, ID_COLS, ID_GROUPBY, ID_VIEW_ALL, ID_TOUR, ID_PRACTICE, ID_VIEW_RESET, ID_NOTES, ID_KEYS, ID_WHATS, ID_HELP, ID_NEWS, ID_ABOUT, ID_STAR, ID_CTXMENU, ID_DEFOPEN, ID_WINE, ID_ASSOC, ID_DESK_SAVE, ID_DESK_BACK, ID_MOVE_APPS];
        let wide = |s: &str| s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>();
        let keys = |s: &str| key_words(s).into_iter().collect::<std::collections::BTreeSet<_>>();
        let listed = |table: &str| -> std::collections::BTreeSet<String> {
            app_key_rows(table).iter().flatten().flat_map(|k| key_words(&k[k.find(':').unwrap() + 1..])).collect()
        };
        let (listed_en, listed_ko) = (listed(KEYS_EN), listed(KEYS_KO));
        let mut said = 0;
        for &(id, en_label, ko_label) in VIEW_TOP.iter().chain(&VIEW_WIN).chain(&VIEW_END) {
            if quiet.contains(&id) {
                for (on, ko) in [(true, false), (true, true), (false, false), (false, true)] {
                    assert_eq!(toggle_note(id, on, ko), None, "{en_label}: on the quiet list but has a note");
                }
                continue;
            }
            let mut lines = vec![];
            for on in [true, false] {
                let (en, ko) = (toggle_note(id, on, false), toggle_note(id, on, true));
                let (en, ko) = (en.unwrap_or_else(|| panic!("{en_label} {on}: no English note")), ko.unwrap_or_else(|| panic!("{en_label} {on}: no Korean note")));
                assert_ne!(en, ko, "{en_label}");
                assert!(ko.chars().any(hangul) && !en.chars().any(hangul), "{en} / {ko}");
                assert_eq!(keys(en), keys(ko), "{en} / {ko}: not the same keys");
                let pairs = [(en, en_label, "View menu (Alt)", &listed_en), (ko, ko_label, "보기 메뉴(Alt)", &listed_ko)];
                for (text, label, menu, listed) in pairs {
                    assert!(!text.contains(['&', '{', '\t']), "{text}");
                    assert!(wide(text) <= 80, "too long for the note's chip ({}): {text}", wide(text));
                    let (k, own) = (keys(text), keys(label));
                    // the item's own key, or no key and the view menu; Total Commander keys turned on: those keys
                    if id == ID_TC_KEYS && on {
                        assert_eq!(k, keys(TC_KEY_CAPS), "{text}");
                    } else if own.is_empty() {
                        assert!(k.is_empty() && text.contains(menu), "{text}: no key of its own, so the view menu");
                    } else {
                        assert_eq!(k, own, "{text}: names other keys than {label:?}");
                    }
                    for key in &k {
                        assert!(listed.contains(key), "{text}: {key} is not in the shortcut list");
                    }
                    if let Some((_, name)) = text.split_once(&format!("{menu} > ")) {
                        assert_eq!(name, menu_shown(label), "{text}: not the item's name on the menu");
                    }
                    lines.push(text);
                }
            }
            assert!(lines[0] != lines[2] && lines[1] != lines[3], "{en_label}: on and off say the same");
            said += 1;
        }
        assert_eq!(said + quiet.len(), VIEW_TOP.len() + VIEW_WIN.len() + VIEW_END.len());
        // the examples the READMEs give, word for word
        assert_eq!(toggle_note(ID_TREE, false, true), Some("폴더 트리 숨김 · Ctrl+Shift+E로 다시 보이기"));
        assert_eq!(toggle_note(ID_TREE, false, false), Some("Folder tree hidden · Ctrl+Shift+E to show it again"));
        assert!(toggle_note(ID_HIDDEN, true, true).unwrap().contains("탐색기에도 적용"));
        assert_eq!(toggle_note(ID_LANG, true, false), None);
    }

    // View > Reset view settings…: nothing to do on a new install, each switch changed alone is the only one listed, the
    // two themes' colours and Windows' accent make one line, and every view menu item is either put back or left out
    // on purpose (so a new setting can't be missed).
    #[test]
    fn view_reset_changes() {
        let new = Session::new_install();
        assert!(new.follow && view_changes(&new, &new).is_empty());
        let flips: [(usize, fn(&mut Session)); 16] = [
            (ID_TREE, |s| s.tree ^= true),
            (ID_TREE_QUICK, |s| s.tree_quick ^= true),
            (ID_TABS, |s| s.tabs_on ^= true),
            (ID_COMPACT, |s| s.compact ^= true),
            (ID_BIG, |s| s.big_buttons ^= true),
            (ID_KIND_INK, |s| s.kind_ink ^= true),
            (ID_DIM_IDLE, |s| s.dim_idle ^= true),
            (ID_FIT_NAME, |s| s.fit_name ^= true),
            (ID_DBLUP, |s| s.dblup ^= true),
            (ID_SPOT, |s| s.spot ^= true),
            (ID_NET_REFRESH, |s| s.net_refresh ^= true),
            (ID_QUEUE, |s| s.queue_copies ^= true),
            (ID_FOLLOW, |s| s.follow ^= true),
            (ID_KEY_TIPS, |s| s.key_tips ^= true),
            (ID_CTRL_HINTS, |s| s.ctrl_hints ^= true),
            (ID_TC_KEYS, |s| s.tc_keys ^= true),
        ];
        assert_eq!(flips.map(|f| f.0), VIEW_RESET.map(|r| r.0));
        for ((id, flip), (_, get)) in flips.into_iter().zip(VIEW_RESET) {
            let mut s = new.clone();
            flip(&mut s);
            assert_eq!(view_changes(&s, &new), [id]);
            // one line, by the item's name on the menu
            let &(_, en, ko) = VIEW_TOP.iter().chain(&VIEW_END).find(|v| v.0 == id).unwrap();
            for (ko, label, off, on) in [(false, en, "off", "on"), (true, ko, "끔", "켬")] {
                let text = reset_text(&s, &new, ko);
                let (from, to) = if get(&new) { (off, on) } else { (on, off) };
                assert!(text.starts_with(&format!("{}: {from} → {to}", menu_shown(label))), "{text}");
                assert_eq!(text.split("\n\n").next().unwrap().lines().count(), 1, "{text}");
            }
        }
        let left = [ID_FULL, ID_HIDDEN, ID_GATHER, ID_COLS, ID_GROUPBY, ID_VIEW_ALL, ID_EXT, ID_CHECKS, ID_TOUR, ID_PRACTICE, ID_VIEW_RESET, ID_NOTES, ID_WHATS, ID_KEYS, ID_HELP, ID_NEWS, ID_UPDATES, ID_ABOUT, ID_STAR];
        for (id, en, _) in VIEW_TOP.iter().chain(&VIEW_END) {
            assert!(left.contains(id) != VIEW_RESET.iter().any(|r| r.0 == *id), "{en}: put back or left out?");
        }
        // the selection colour: one line whatever changed, saying what is lost
        let mut s = Session { accent: LIGHT.accents[2].1, ..new.clone() };
        assert_eq!(view_changes(&s, &new), [ID_ACCENT_SYS]);
        assert!(reset_text(&s, &new, true).starts_with("선택 색: 라벤더 (라이트) → 그레이\n\n"));
        (s.accent_dark, s.accent_sys) = (0x123456, true);
        assert_eq!(view_changes(&s, &new), [ID_ACCENT_SYS]);
        assert!(reset_text(&s, &new, true).starts_with("선택 색: Windows 강조 색, 라벤더 (라이트), 직접 고른 색 (다크) → 그레이\n\n"));
        assert!(reset_text(&s, &new, false).starts_with("Selection colour: Windows accent colour, Lavender (light), your own colour (dark) → Gray\n\n"));
        // the background tones: one line, naming only the themes that change
        let mut s = Session { tone_dark: true, ..new.clone() };
        assert_eq!(view_changes(&s, &new), [ID_TONE]);
        assert!(reset_text(&s, &new, true).starts_with("테마 바탕 톤: 다크: 검정 → 다크: 차콜\n\n"));
        s.tone_light = true;
        assert_eq!(view_changes(&s, &new), [ID_TONE]);
        assert!(reset_text(&s, &new, false).starts_with("Background tone of the theme: Light: gray, Dark: black → Light: ivory, Dark: charcoal\n\n"));
        // the text size: from the size picked to Windows' own
        let s = Session { text_size: 150, ..new.clone() };
        assert_eq!(view_changes(&s, &new), [ID_TEXT]);
        assert!(reset_text(&s, &new, true).starts_with("글자 크기: 아주 크게 150% → 보통 100%\n\n"));
        assert!(reset_text(&s, &new, false).starts_with("Text size: Largest 150% → Normal 100%\n\n"));
        // favourites, the language, Windows integration, update checks and what the tips learned aren't view settings
        let s = Session { favs: vec!["C:".into()], ko: true, ext_tab: false, hotkey: false, updates: false, dark: true, key_tips_seen: [1; TIP_N], ..new.clone() };
        assert!(view_changes(&s, &new).is_empty());
    }

    // The address / filter edit's hint (status line) and description (screen readers): English and Korean name the
    // same keys and commands, and each key is in its own row of both READMEs' shortcut table.
    #[test]
    fn field_help_lines() {
        let (md, md_ko) = (include_str!("../README.md"), include_str!("../README.ko.md"));
        let row = |text: &str, start: &str| text.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no {start:?} row")).to_string();
        let (go, addr) = (("| Enter / Esc |", "| Enter / Esc |"), ("| Ctrl+L, Alt+D, F4 |", "| Ctrl+L, Alt+D, F4 |"));
        let arrows = ("| ↓ / ↑ (in the filter) |", "| ↓ / ↑ (필터 칸에서) |");
        let kinds = ("| Alt+↓ (in the filter) |", "| Alt+↓ (필터 칸에서) |");
        let search = ("| Shift+Enter (in the filter) |", "| Shift+Enter (필터 칸에서) |");
        let all = ("| Ctrl+Enter (in the filter) |", "| Ctrl+Enter (필터 칸에서) |");
        let fields = [
            (ID_EDIT, vec![("Enter", go), ("Esc", go), ("Ctrl+Shift+Enter", addr), ("Ctrl+Enter", addr), ("↑", addr), ("cmd", addr), ("wt", addr), ("powershell", addr)]),
            (ID_FILTER, vec![("Enter", go), ("Esc", go), ("↑", arrows), ("Alt+↓", kinds), ("Shift+Enter", search), ("Ctrl+Enter", all)]),
        ];
        for (id, keys) in fields {
            for ko in [false, true] {
                let (help, desc) = (field_help_text(id, ko), field_desc(id, ko));
                assert_eq!(ko, help.chars().any(hangul), "{help}");
                assert_eq!(ko, desc.chars().any(hangul), "{desc}");
                for (key, rows) in &keys {
                    assert!(help.contains(key), "{id}: {help:?} lacks {key}");
                    assert!(desc.contains(key), "{id}: {desc:?} lacks {key}");
                    let r = if ko { row(md_ko, rows.1) } else { row(md, rows.0) };
                    assert!(r.contains(key), "README row {r:?} lacks {key}");
                }
            }
            // the filter's example pattern in both languages
            if id == ID_FILTER {
                assert!(field_help_text(id, false).contains("*.pdf;*.txt") && field_help_text(id, true).contains("*.pdf;*.txt"));
            }
        }
        // both READMEs say the hint shows and is read out
        assert!(row(md, "| Ctrl+L, Alt+D, F4 |").contains("status line shows what it takes"));
        assert!(row(md_ko, "| Ctrl+L, Alt+D, F4 |").contains("상태줄에 칠 수 있는 것"));
    }

    // Every ⇄ menu item, and every item of a tab's and a session card's right-click menu, is named in README.md /
    // README.ko.md word for word as the menu shows it, so a reader can find it there (and a renamed item can't
    // leave the docs behind). A ⇄ slot's "{n} selected" variant and the Stop items stand for the plain
    // one; the tab and card items are looked for in the Tabs / Sessions line only ("Delete" is found anywhere).
    #[test]
    fn menu_names_in_readmes() {
        assert_eq!(menu_shown(M_SWAP.0), "Swap places with");
        assert_eq!(menu_shown(M_SWAP.1), "자리 바꾸기");
        assert_eq!(menu_shown(M_COPY.1), "선택한 N개 복사");
        assert_eq!(menu_shown(M_LIST.1), "이 폴더 파일 목록을 표로 복사 (엑셀용)");
        assert_eq!(menu_shown(M_HASH.1), "선택한 파일의 체크섬(SHA-256)");
        assert_eq!(menu_shown("Duplicate tab\tCtrl+K"), "Duplicate tab");
        assert_eq!(menu_shown("R&&D (&X)"), "R&D ");
        // the menus' own ids, which their pick match reads
        let ids = |v: Vec<usize>| -> Vec<usize> {
            let mut v = v;
            v.sort();
            v
        };
        assert_eq!(ids(TAB_MENU.iter().map(|m| m.0).collect()), [1, 2, 3, 4, 5]);
        assert_eq!(ids(CARD_MENU.iter().map(|m| m.0).collect()), [1, 2, 3]);

        let (md, md_ko) = (include_str!("../README.md"), include_str!("../README.ko.md"));
        let line = |doc: &'static str, start: &str| -> &'static str { doc.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no {start:?} line")) };
        let mut open_in = vec![M_FIT, M_CHOOSE, M_SAME, M_THUMBS, M_THUMBS_NEW, M_PHOTO_CLEAN, M_PHOTO_PDF, M_WALL, M_DOC_PICS, M_COPY_ALL, M_MOVE_LINK, M_LINK_BACK];
        for slot in menu_slots() {
            let plain: Vec<_> = slot.iter().filter(|t| !M_STOPS.contains(t) && !t.0.contains("{n}")).copied().collect();
            open_in.extend(if plain.is_empty() { slot.to_vec() } else { plain });
        }
        let groups = [
            ("⇄ menu", open_in, md, md_ko),
            ("tab menu", TAB_MENU.iter().map(|m| (m.1, m.2)).collect(), line(md, "- **Tabs**"), line(md_ko, "- **탭**")),
            ("session card menu", CARD_MENU.iter().map(|m| (m.1, m.2)).collect(), line(md, "- **Sessions**"), line(md_ko, "- **세션**")),
        ];
        let mut missing = Vec::new();
        for (what, items, en_doc, ko_doc) in &groups {
            for (en, ko) in items {
                for (doc, name, file) in [(en_doc, menu_shown(en), "README.md"), (ko_doc, menu_shown(ko), "README.ko.md")] {
                    if !doc.contains(name.as_str()) {
                        missing.push(format!("{file}, {what}: {name:?}"));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "menu items the READMEs don't name as on the menu:\n{}", missing.join("\n"));
    }

    // The other menus Grids builds itself are named in the READMEs word for word too: every Ctrl+G place in the
    // Ctrl+G row, the filter's kind menu in the name filter part of the toolbar line (not the whole line, where
    // the screen reader example says "Documents" anyway), and the notification area icon's menu, quoted, in its
    // feature line.
    #[test]
    fn more_menu_names_in_readmes() {
        assert_eq!(menu_shown("홈(&H)"), "홈");
        assert_eq!(menu_shown("&Temporary folder"), "Temporary folder");
        let (md, md_ko) = (include_str!("../README.md"), include_str!("../README.ko.md"));
        let line = |doc: &'static str, start: &str| -> &'static str { doc.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no line starting {start:?}")) };
        let part = |l: &'static str, from: &str, to: &str| -> &'static str {
            let rest = &l[l.find(from).unwrap_or_else(|| panic!("no {from:?} in the toolbar line"))..];
            &rest[..rest.find(to).unwrap_or_else(|| panic!("no {to:?} after {from:?}"))]
        };
        let pair = |r: Option<(&'static str, GoTarget)>, k: Option<(&'static str, GoTarget)>| Some((r?.0, k?.0));
        let go: Vec<(&str, &str)> = go_targets(false).into_iter().zip(go_targets(true)).filter_map(|(e, k)| pair(e, k)).collect();
        assert_eq!(go.len(), 16);
        let go: Vec<(&str, &str)> = go.into_iter().chain(WIN_FOLDERS.iter().map(|f| (f.0, f.1))).collect(); // Ctrl+G, W's rows too
        let mut kinds: Vec<(&str, &str)> = FILE_KINDS.iter().map(|k| (k.0, k.1)).collect();
        kinds.extend([SAME_TYPE_ITEM, SEARCH_ITEM, CLEAR_FILTER_ITEM]);
        let toolbar = (line(md, "- **Per-pane toolbar**"), line(md_ko, "- **패널별 도구줄**"));
        let groups = [
            ("Ctrl+G menu", go, line(md, "| Ctrl+G |"), line(md_ko, "| Ctrl+G |"), ("", "")),
            ("filter kind menu", kinds, part(toolbar.0, "name filter (", ", open the selected folder"), part(toolbar.1, "이름 필터(", ", 선택한 폴더를 다른 패널에서 열기"), ("", "")),
            (
                "notification area icon menu",
                vec![TRAY_OPEN_ITEM, TRAY_FAVS_ITEM, TRAY_QUIT_ITEM],
                line(md, "- **Minimize to the notification area**"),
                line(md_ko, "- **최소화하면 알림 영역으로**"),
                ("\"", "'"),
            ),
        ];
        let mut missing = Vec::new();
        for (what, items, en_doc, ko_doc, (q_en, q_ko)) in &groups {
            for (en, ko) in items {
                for (doc, name, file) in [(en_doc, format!("{q_en}{}{q_en}", menu_shown(en)), "README.md"), (ko_doc, format!("{q_ko}{}{q_ko}", menu_shown(ko)), "README.ko.md")] {
                    if !doc.contains(name.as_str()) {
                        missing.push(format!("{file}, {what}: {name}"));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "menu items the READMEs don't name as on the menu:\n{}", missing.join("\n"));
    }

    // README.md's and README.ko.md's feature lists ("- **" lines) pair up line for line: as many on each side, and
    // each pair names the same keys, so a line added on one side only, or out of order, shows up here.
    #[test]
    fn readme_feature_pairs() {
        let lines = |md: &'static str, heading: &str| -> Vec<&'static str> {
            let sec = md.split_once(heading).unwrap_or_else(|| panic!("no {heading:?} heading")).1;
            sec.split("\n## ").next().unwrap().lines().filter(|l| l.starts_with("- **")).collect()
        };
        let en = lines(include_str!("../README.md"), "\n## Features\n");
        let ko = lines(include_str!("../README.ko.md"), "\n## 기능\n");
        assert!(en.len() >= 40, "{} feature lines", en.len());
        assert_eq!(en.len(), ko.len(), "README.md has {} feature lines, README.ko.md {}", en.len(), ko.len());
        // key_words as for the UI pairs, then the prose around keys evened out: a '·' or '(' run on in Korean,
        // 클릭 / 화살표 spelled out, and mouse words (Ctrl+click, Shift+drop) that only one side may name
        let keys = |l: &str| -> std::collections::BTreeSet<String> {
            key_words(&l.replace("화살표", "arrow").replace("클릭", "click"))
                .into_iter()
                .map(|w| w.split(['·', '(']).next().unwrap().to_string())
                .filter(|w| !w.ends_with('+') && !["click", "drop", "wheel"].iter().any(|m| w.ends_with(m)))
                .collect()
        };
        for (i, (e, k)) in en.iter().zip(&ko).enumerate() {
            assert_eq!(keys(e), keys(k), "feature line {} differs in keys:\n{e}\n{k}", i + 1);
        }
    }

    // The numbers a README line gives, as written: runs of two or more characters ("16", "0001", "0.5"; a lone
    // digit is often a word on the other side: "one pane" / "1개"), "10,000" without its commas, a Korean "N만" as
    // N × 10,000, and a sentence's closing '.' left off. Shortcut words (F11, Ctrl+1 … 9) are taken out first.
    fn readme_numbers(line: &str) -> std::collections::BTreeSet<String> {
        let mut s = line.replace("방향키", "arrows").replace('휠', "wheel");
        let mut keys = key_words(&s);
        keys.sort_by_key(|k| std::cmp::Reverse(k.len())); // F12 before F1, which would cut it short
        for k in keys {
            s = s.replace(&k, " ");
        }
        let b = s.as_bytes();
        let digit = |j: usize| b.get(j).is_some_and(u8::is_ascii_digit);
        let (mut out, mut i) = (std::collections::BTreeSet::new(), 0);
        while i < b.len() {
            if !digit(i) {
                i += 1;
                continue;
            }
            let start = i;
            while digit(i) {
                i += 1;
            }
            while b.get(i) == Some(&b',') && (i + 1..i + 4).all(digit) && !digit(i + 4) {
                i += 4;
            }
            if b.get(i) == Some(&b'.') && digit(i + 1) {
                i += 1;
                while digit(i) {
                    i += 1;
                }
            }
            let mut n = s[start..i].replace(',', "");
            if s[i..].starts_with('만') {
                n = format!("{}", n.parse::<f64>().unwrap() * 10000.0);
            }
            if n.len() >= 2 {
                out.insert(n);
            }
        }
        out
    }

    // README.md and README.ko.md pair up line for line, and each pair gives the same numbers (counts, times,
    // sizes, examples), so a number changed, added or left out on one side only fails here. A Korean '만' can
    // also mean "only" ("패널 12만 남기고"): if that or another spelling trips this, write the README line with
    // digits rather than adding an exception.
    #[test]
    fn readme_numbers_match() {
        for (s, want) in [
            ("최대 1만개까지", &["10000"][..]),
            ("up to 10,000, then 12.", &["10000", "12"]),
            ("(\"120.0 GB free of 512.0 GB\")", &["120.0", "512.0"]),
            ("Ctrl+1 … 9, F11로, F12 or F1", &[]),
            ("0001, 09:05 and 1 pane", &["0001", "05", "09"]),
            ("0.5초쯤, 5만", &["0.5", "50000"]),
        ] {
            assert_eq!(readme_numbers(s).into_iter().collect::<Vec<_>>(), want, "{s:?}");
        }
        let en: Vec<&str> = include_str!("../README.md").lines().collect();
        let ko: Vec<&str> = include_str!("../README.ko.md").lines().collect();
        assert_eq!(en.len(), ko.len(), "README.md has {} lines, README.ko.md {}: keep them paired line for line", en.len(), ko.len());
        let (mut with_numbers, mut bad) = (0, Vec::new());
        for (i, (e, k)) in en.iter().zip(&ko).enumerate() {
            let (a, b) = (readme_numbers(e), readme_numbers(k));
            with_numbers += usize::from(!a.is_empty());
            if a != b {
                bad.push(format!("line {}: README.md only {:?}, README.ko.md only {:?}", i + 1, a.difference(&b).collect::<Vec<_>>(), b.difference(&a).collect::<Vec<_>>()));
            }
        }
        assert!(with_numbers >= 50, "only {with_numbers} README lines with numbers: is readme_numbers finding them?");
        assert!(bad.is_empty(), "README lines whose numbers differ:\n{}", bad.join("\n"));
    }

    // The limits the READMEs promise (how many, how big, how long) are the constants' values: each row builds the
    // phrase from the constant as each README writes it (10,000 vs 1만, 16 MB vs 16MB) and looks for it on the line
    // starting with that feature's name, so changing a constant without both READMEs fails here.
    #[test]
    fn readme_limits_match_the_code() {
        let commas = |n: u64| -> String {
            let s = n.to_string();
            let mut out = String::new();
            for (k, c) in s.chars().enumerate() {
                if k > 0 && (s.len() - k) % 3 == 0 {
                    out.push(',');
                }
                out.push(c);
            }
            out
        };
        let exact = |n: u64, unit: u64, what: &str| -> u64 {
            assert_eq!(n % unit, 0, "{what}={n} isn't a whole number of README units ({unit})");
            n / unit
        };
        let man = |n: u64| format!("{}만", exact(n, 10_000, "a 만 count"));
        let word = |n: usize| -> (&'static str, &'static str) {
            let en = ["no", "one", "two", "three", "four"];
            let ko = ["", "한", "두", "세", "네"];
            (en.get(n).copied().unwrap_or_else(|| panic!("no word for {n}")), ko[n])
        };
        let (prev_en, prev_ko) = word(PREV_PER_DIR);
        let (tool_en, tool_ko) = ("- **Per-pane toolbar**", "- **패널별 도구줄**");
        let (peek_en, peek_ko) = ("- **Quick preview (F3 or Space)**", "- **빠른 미리보기 (F3 또는 스페이스)**");
        let (drive_en, drive_ko) = ("- **Drive buttons**", "- **드라이브 버튼**");
        let (prev_at_en, prev_at_ko) = ("- **Restore the earlier selection**", "- **이전 선택 되살리기**");
        let (list_en, list_ko) = ("- **Select from a copied list**", "- **복사한 목록대로 선택**");
        let (cmp_en, cmp_ko) = ("- **Compare two panes**", "- **두 패널 비교**");
        let (dup_en, dup_ko) = ("- **Find duplicate files**", "- **중복 파일 찾기**");
        let (grep_en, grep_ko) = ("- **Find text in files**", "- **파일 내용에서 찾기**");
        let (undel_en, undel_ko) = ("- **Restore items deleted from this folder**", "- **이 폴더에서 지운 항목 되살리기**");
        let (fat_en, fat_ko) = ("- **Files too big for a FAT32 drive", "- **FAT32 드라이브에 안 들어가는 파일");
        // 4 GiB − 1: the README's "4 GB or more" is the first size that doesn't fit
        let fat_gb = exact(FAT32_MAX + 1, 1 << 30, "FAT32_MAX + 1");
        let send = SEND_MAX as u64;
        let heavy_mb = exact(HEAVY_MAX, 1 << 20, "HEAVY_MAX");
        // the wait itself, then filter_due may put the apply off once more by up to the same again
        let wait_s = exact(2 * FILTER_WAIT_MAX as u64, 1000, "2 × FILTER_WAIT_MAX");
        // (constant = value, line start in README.md, phrase there, line start in README.ko.md, phrase there)
        let rows: Vec<(String, &str, String, &str, String)> = vec![
            (format!("FILTER_MANY={FILTER_MANY}"), tool_en, format!("holds {} items or more", commas(FILTER_MANY as u64)), tool_ko, format!("항목이 {}개 넘는", commas(FILTER_MANY as u64))),
            (format!("FILTER_WAIT_MAX={FILTER_WAIT_MAX}"), tool_en, format!("pause typing (up to {wait_s} s)"), tool_ko, format!("입력을 멈춘 뒤(최대 {wait_s}초)")),
            (format!("SEND_MAX={send}"), tool_en, format!("; up to {}; the same submenus", commas(send)), tool_ko, format!("최대 {}개. 같은 하위 메뉴", commas(send))),
            (format!("SEND_FAVS={SEND_FAVS}, SEND_RECENT={SEND_RECENT}"), tool_en, format!("up to {SEND_FAVS} favourite folders and {SEND_RECENT} recent folders"), tool_ko, format!("즐겨찾기 폴더 {SEND_FAVS}개와 최근 폴더 {SEND_RECENT}개까지")),
            (format!("PDF_MAX={PDF_MAX}"), peek_en, format!("(up to {PDF_MAX} pages, one at a time"), peek_ko, format!("{PDF_MAX}쪽까지 한 쪽씩")),
            (format!("PDF_MAX={PDF_MAX}"), peek_en, format!("only the first {PDF_MAX} are previewed"), peek_ko, format!("'앞 {PDF_MAX}쪽만 미리보기'")),
            (format!("HEAVY_MAX={HEAVY_MAX}"), peek_en, format!("Documents over {heavy_mb} MB are skipped"), peek_ko, format!("{heavy_mb} MB가 넘는 문서")),
            (format!("HEAVY_MAX={HEAVY_MAX}"), "| F3 / Space |", format!("(files up to {heavy_mb} MB)"), "| F3 / Space |", format!("메일({heavy_mb} MB까지)")),
            (format!("CMD_HIST={CMD_HIST}"), "| Ctrl+L, Alt+D, F4 |", format!("the last {CMD_HIST} commands"), "| Ctrl+L, Alt+D, F4 |", format!("최근 명령 {CMD_HIST}개를")),
            (format!("FILTER_HIST={FILTER_HIST}"), "| ↓ / ↑ (in the filter) |", format!("the last {FILTER_HIST} filters"), "| ↓ / ↑ (필터 칸에서) |", format!("최근 필터 {FILTER_HIST}개를")),
            (format!("CLOSED_TABS_MAX={CLOSED_TABS_MAX}"), "- **Tabs**", format!("(up to {CLOSED_TABS_MAX} closed in this run"), "- **탭**", format!("(이번 실행에서 닫은 {CLOSED_TABS_MAX}개까지")),
            (format!("CLOSED_TABS_MAX={CLOSED_TABS_MAX}"), "| Ctrl+Shift+T |", format!("(up to {CLOSED_TABS_MAX} this run"), "| Ctrl+Shift+T |", format!("(이번 실행에서 {CLOSED_TABS_MAX}개까지")),
            (format!("OPEN_TABS_MAX={OPEN_TABS_MAX}"), "| Ctrl+Enter / Ctrl+Shift+Enter |", format!("up to {OPEN_TABS_MAX} at a time"), "| Ctrl+Enter / Ctrl+Shift+Enter |", format!("(한 번에 {OPEN_TABS_MAX}개까지)")),
            (format!("MAX_CLOUD={MAX_CLOUD}"), drive_en, format!("(up to {MAX_CLOUD}, by name; the tooltip"), drive_ko, format!("(이름순 최대 {MAX_CLOUD}개, 툴팁")),
            (format!("MAX_DEVICE={MAX_DEVICE}"), drive_en, format!("(up to {MAX_DEVICE}, by name; it comes when"), drive_ko, format!("(이름순 최대 {MAX_DEVICE}개, Windows가 기기를")),
            (format!("MAX_WSL={MAX_WSL}"), drive_en, format!("(up to {MAX_WSL}, the default one first"), drive_ko, format!("(최대 {MAX_WSL}개, 기본 배포판")),
            (format!("MAX_NET={MAX_NET}"), drive_en, format!("(up to {MAX_NET}, by name; a share that"), drive_ko, format!("(이름순 최대 {MAX_NET}개, 이미 드라이브")),
            (format!("SESSIONS_MAX={SESSIONS_MAX}"), "- **Jump list**", format!("(the newest {SESSIONS_MAX} in the `sessions` folder)"), "- **점프 목록**", format!("`sessions` 폴더의 최근 {SESSIONS_MAX}개)")),
            (format!("WIN_PLACES={WIN_PLACES}"), "- **Window place per monitor setup**", format!("the last {WIN_PLACES} setups"), "- **모니터 구성별 창 위치**", format!("(최근 {WIN_PLACES}개 구성)")),
            (format!("DESK_SETS={DESK_SETS}"), "- **Desktop icons back in place**", format!("(the last {DESK_SETS} saved)"), "- **바탕 화면 아이콘 자리 되돌리기**", format!("(최근에 저장한 {DESK_SETS}개까지)")),
            (format!("SEND_MAX={send}"), "- **File list as a table**", format!("Up to {} items.", commas(send)), "- **파일 목록을 표로 복사**", format!("최대 {}개.", commas(send))),
            (format!("SEND_MAX={send}"), "- **Add to the clipboard**", format!("Up to {} items.", commas(send)), "- **클립보드에 더하기**", format!("최대 {}개.", commas(send))),
            (format!("EXPLORER_MAX={EXPLORER_MAX}"), "- **Open in Explorer**", format!("(up to {})", commas(EXPLORER_MAX as u64)), "- **탐색기에서 열기**", format!("(최대 {}개)", commas(EXPLORER_MAX as u64))),
            (format!("PREV_PER_DIR={PREV_PER_DIR}"), prev_at_en, format!("the last {prev_en} selections"), prev_at_ko, format!("폴더마다 최근 {prev_ko} 개(")),
            (format!("PREV_DIRS={PREV_DIRS}"), prev_at_en, format!("per folder ({PREV_DIRS} folders)"), prev_at_ko, format!("(폴더 {PREV_DIRS}개까지)")),
            (format!("PREV_PER_DIR={PREV_PER_DIR}"), "| Num/ |", format!("{prev_en} per folder"), "| Num/ |", format!("폴더마다 {prev_ko} 개까지")),
            (format!("LIST_MAX={LIST_MAX}"), list_en, format!("Up to {} names", commas(LIST_MAX as u64)), list_ko, format!("이름 {} 개,", man(LIST_MAX as u64))),
            (format!("SEND_MAX={send}"), list_en, format!("folders of up to {} items", commas(send)), list_ko, format!("항목 {} 개 폴더", man(send))),
            (format!("DIFF_SLACK={DIFF_SLACK}"), cmp_en, format!("(more than {} seconds", exact(DIFF_SLACK, 10_000_000, "DIFF_SLACK")), cmp_ko, format!("새로운({}초 넘게", DIFF_SLACK / 10_000_000)),
            (format!("SEND_MAX={send}"), cmp_en, format!("Up to {} items per pane", commas(send)), cmp_ko, format!("패널마다 {}개까지", commas(send))),
            (format!("dupes::HEAD={}", dupes::HEAD), dup_en, format!("their first {} KiB", exact(dupes::HEAD, 1024, "dupes::HEAD")), dup_ko, format!("앞 {}KiB", dupes::HEAD / 1024)),
            (format!("HAVE_CAP={HAVE_CAP}"), "- **Files already in another pane**", format!("past {} items", commas(HAVE_CAP as u64)), "- **다른 패널에 이미 있는 파일**", format!("항목이 {}개를 넘거나", commas(HAVE_CAP as u64))),
            (format!("SEND_MAX={send}"), dup_en, format!("Up to {} items. Like", commas(send)), dup_ko, format!("{}개까지. Directory", commas(send))),
            (format!("SEND_MAX={send}"), "| Num+ / Ctrl+Shift+A |", format!("more than {} items", commas(send)), "| Num+ / Ctrl+Shift+A |", format!("{} 개를 넘는", man(send))),
            (format!("SEND_MAX={send}"), "| Alt+Num+ / Alt+Num− |", format!("more than {} items", commas(send)), "| Alt+Num+ / Alt+Num− |", format!("{} 개를 넘는", man(send))),
            (format!("SEND_MAX={send}"), "| F8 / Shift+F8 |", format!("more than {} items", commas(send)), "| F8 / Shift+F8 |", format!("{} 개를 넘는", man(send))),
            (format!("SEND_MAX={send}"), "| Alt+End / Alt+Home |", format!("more than {} items", commas(send)), "| Alt+End / Alt+Home |", format!("{} 개를 넘는", man(send))),
            (format!("UNPACK_MAX={UNPACK_MAX}"), "- **Unpack archives**", format!("Up to {UNPACK_MAX} archives at once"), "- **압축 파일 풀기**", format!("한 번에 {UNPACK_MAX}개까지")),
            (format!("HASH_MAX={HASH_MAX}"), "- **Checksum check**", format!("(up to {HASH_MAX})"), "- **체크섬 확인**", format!("(최대 {HASH_MAX}개)")),
            (format!("TRAY_FAVS={TRAY_FAVS}"), "- **Minimize to the notification area**", format!("one of up to {TRAY_FAVS} favourite folders"), "- **최소화하면 알림 영역으로**", format!("즐겨찾기 폴더 {TRAY_FAVS}개까지")),
            (format!("GR_FILE_MAX={GR_FILE_MAX}"), grep_en, format!("Texts over {} MB", exact(GR_FILE_MAX, 1 << 20, "GR_FILE_MAX")), grep_ko, format!("{}MB 넘는 글 파일", GR_FILE_MAX >> 20)),
            (format!("GR_FILE_MAX={GR_FILE_MAX}"), grep_en, format!("a line over {} MB", GR_FILE_MAX >> 20), grep_ko, format!("{}MB 넘는 줄", GR_FILE_MAX >> 20)),
            (format!("GR_HUGE_MAX={GR_HUGE_MAX}"), grep_en, format!("files over {} GB", exact(GR_HUGE_MAX, 1 << 30, "GR_HUGE_MAX")), grep_ko, format!("{}GB 넘는 파일", GR_HUGE_MAX >> 30)),
            (format!("GR_FILES_MAX={GR_FILES_MAX}, GR_HITS_MAX={GR_HITS_MAX}"), grep_en, format!("after {} files or {GR_HITS_MAX} results", commas(GR_FILES_MAX as u64)), grep_ko, format!("파일 {} 개나 결과 {GR_HITS_MAX}개", man(GR_FILES_MAX as u64))),
            (format!("WORDS_ROWS={WORDS_ROWS}, WORDS_COLS={WORDS_COLS}"), grep_en, format!("first {} rows and {WORDS_COLS} columns", commas(WORDS_ROWS as u64)), grep_ko, format!("앞 {}행·{WORDS_COLS}열", commas(WORDS_ROWS as u64))),
            (format!("EDIT_MAX={EDIT_MAX}"), "| Ctrl+E |", format!("Up to {EDIT_MAX} at a time"), "| Ctrl+E |", format!("한 번에 {EDIT_MAX}개까지")),
            (format!("OPEN_WITH_MAX={OPEN_WITH_MAX}"), "| Alt+Shift+Enter |", format!("Up to {OPEN_WITH_MAX} files at a time"), "| Alt+Shift+Enter |", format!("한 번에 {OPEN_WITH_MAX}개까지")),
            (format!("TIP_MAX={TIP_MAX}"), "Shortcut tips:", format!("at most {TIP_MAX} times in all"), "단축키 팁:", format!("모두 합쳐 {TIP_MAX}번까지")),
            (format!("START_N={START_N}"), "Start tips:", format!("one of {START_N} keys that have no button ({})", START_TIPS.map(|t| t.0).join(", ")),
                "시작 팁:", format!("단축키 {START_N}개({})", START_TIPS.map(|t| t.0).join(", "))),
            (format!("SPOT_MAX={SPOT_MAX}"), "Coming back to a folder", format!("the last {SPOT_MAX} folders while it runs"), "아까 있던 폴더로", format!("최근 폴더 {SPOT_MAX}개를 기억")),
            (format!("NET_EVERY={NET_EVERY:?}"), "- **Network folders refresh", format!("every {} seconds each network folder", NET_EVERY.as_secs()), "- **네트워크 폴더 자동", format!("{}초마다 패널에 띄운", NET_EVERY.as_secs())),
            (format!("NET_GAP={NET_GAP:?}"), "- **Network folders refresh", format!("at most once per {} seconds a pane", NET_GAP.as_secs()), "- **네트워크 폴더 자동", format!("한 패널은 {}초에 한 번까지", NET_GAP.as_secs())),
            (format!("SIZE_AGAIN_MAX={SIZE_AGAIN_MAX}"), "- **Folder sizes**", format!("(up to {SIZE_AGAIN_MAX}, on this PC's drives)"), "- **폴더 크기**", format!("({SIZE_AGAIN_MAX}개까지, 이 PC의 드라이브)")),
            (format!("MSG_DEFAULT={MSG_DEFAULT:?}"), "- **Status line**", format!("longer than the usual {} s,", MSG_DEFAULT.as_secs()), "- **상태줄**", format!("기본 {}초보다 길게", MSG_DEFAULT.as_secs())),
            (format!("NOTE_LEAVE={NOTE_LEAVE:?}"), "- **Status line**", format!("going {} s after the mouse leaves", NOTE_LEAVE.as_secs()), "- **상태줄**", format!("마우스를 치우면 {}초 뒤", NOTE_LEAVE.as_secs())),
            (format!("TIP_POP_MAX={TIP_POP_MAX}"), "- **Status line**", format!("(up to about {} s)", TIP_POP_MAX / 1000), "- **상태줄**", format!("(최대 약 {}초)", TIP_POP_MAX / 1000)),
            (format!("UNDELETE_SHOWN={UNDELETE_SHOWN}"), undel_en, format!("the newest {UNDELETE_SHOWN} first"), undel_ko, format!("최근 지운 순으로 {UNDELETE_SHOWN}개까지")),
            (format!("FAT32_MAX={FAT32_MAX}"), fat_en, format!("can't hold files of {fat_gb} GB or more"), fat_ko, format!("{fat_gb}GB 이상 파일을 넣을 수 없습니다")),
            (format!("FAT_SCAN_MAX={FAT_SCAN_MAX}, FAT_SCAN_SECS={FAT_SCAN_SECS}"), fat_en, format!("up to {} items or {FAT_SCAN_SECS} seconds", commas(FAT_SCAN_MAX as u64)), fat_ko, format!("항목 {} 개나 {FAT_SCAN_SECS}초까지", man(FAT_SCAN_MAX as u64))),
            (format!("UNSYNCED_SHOWN={UNSYNCED_SHOWN}"), "- **Files not uploaded to the cloud yet**", format!("the {UNSYNCED_SHOWN} last changed"), "- **아직 클라우드에 안 올라간 파일**", format!("최근에 고친 순으로 {UNSYNCED_SHOWN}개까지")),
            (format!("UNSYNCED_CAP={UNSYNCED_CAP}"), "- **Files not uploaded to the cloud yet**", format!("after {} items", commas(UNSYNCED_CAP as u64)), "- **아직 클라우드에 안 올라간 파일**", format!("항목 {} 개에서", man(UNSYNCED_CAP as u64))),
            (format!("UNSYNCED_SHOWN={UNSYNCED_SHOWN}"), "- **Conflict copies in a cloud folder**", format!("the {UNSYNCED_SHOWN} last changed"), "- **클라우드 충돌 사본 찾기**", format!("최근에 고친 순으로 {UNSYNCED_SHOWN}개까지")),
            (format!("UNSYNCED_CAP={UNSYNCED_CAP}"), "- **Conflict copies in a cloud folder**", format!("after {} items", commas(UNSYNCED_CAP as u64)), "- **클라우드 충돌 사본 찾기**", format!("항목 {} 개에서", man(UNSYNCED_CAP as u64))),
            (format!("FETCH_SMALL={FETCH_SMALL}, FETCH_AT_ONCE={FETCH_AT_ONCE}"), "- **Download a cloud folder", format!("files under {} MB up to {FETCH_AT_ONCE} at a time", exact(FETCH_SMALL, 1 << 20, "FETCH_SMALL")), "- **클라우드 폴더 미리 내려받기**", format!("{}MB 미만은", FETCH_SMALL >> 20)),
            (format!("FETCH_AT_ONCE={FETCH_AT_ONCE}"), "- **Download a cloud folder", format!("up to {FETCH_AT_ONCE} at a time"), "- **클라우드 폴더 미리 내려받기**", format!("최대 {FETCH_AT_ONCE}개씩 동시에")),
            (format!("FAST_AT_ONCE={FAST_AT_ONCE}"), "- **Copy folders of many small files fast**", format!("up to {FAST_AT_ONCE} files at a time"), "- **작은 파일이 많은 폴더 빠르게 복사**", format!("최대 {FAST_AT_ONCE}개씩 동시에")),
            (format!("DEL_AT_ONCE={DEL_AT_ONCE}"), "- **Fast permanent delete**", format!("up to {DEL_AT_ONCE} files at a time"), "- **빠른 영구 삭제**", format!("최대 {DEL_AT_ONCE}개씩 동시에")),
            (format!("FAST_BIG={FAST_BIG}"), "- **Copy folders of many small files fast**", format!("Files of {} MB or more", exact(FAST_BIG, 1 << 20, "FAST_BIG")), "- **작은 파일이 많은 폴더 빠르게 복사**", format!("{}MB 이상인 파일", FAST_BIG >> 20)),
            (format!("FREE_DAYS={FREE_DAYS}"),"- **Free space in a cloud folder**", format!("for {FREE_DAYS} days"), "- **클라우드 폴더에서 PC 공간 비우기**", format!("{FREE_DAYS}일 넘게")),
            (format!("UNSYNCED_CAP={UNSYNCED_CAP}"), "- **Free space in a cloud folder**", format!("after {} items", commas(UNSYNCED_CAP as u64)), "- **클라우드 폴더에서 PC 공간 비우기**", format!("항목 {} 개에서", man(UNSYNCED_CAP as u64))),
            (format!("UNSYNCED_SHOWN={UNSYNCED_SHOWN}"), "- **Recently changed files**", format!("the {UNSYNCED_SHOWN} changed last"), "- **최근에 바뀐 파일 보기**", format!("최신순으로 {UNSYNCED_SHOWN}개까지")),
            (format!("UNSYNCED_CAP={UNSYNCED_CAP}"), "- **Recently changed files**", format!("after {} items", commas(UNSYNCED_CAP as u64)), "- **최근에 바뀐 파일 보기**", format!("항목 {} 개에서", man(UNSYNCED_CAP as u64))),
            (format!("PATH_LIMIT={PATH_LIMIT}, XLS_LIMIT={XLS_LIMIT}"), "- **Files whose path is too long**", format!("over {PATH_LIMIT} characters, or {XLS_LIMIT} for an Excel file"), "- **경로가 너무 긴 파일 찾기**", format!("{PATH_LIMIT}자(엑셀 파일은 {XLS_LIMIT}자)를 넘는")),
            (format!("UNSYNCED_SHOWN={UNSYNCED_SHOWN}"), "- **Files whose path is too long**", format!("up to {UNSYNCED_SHOWN} folders"), "- **경로가 너무 긴 파일 찾기**", format!("폴더 {UNSYNCED_SHOWN}곳까지")),
            (format!("UNSYNCED_CAP={UNSYNCED_CAP}"), "- **Files whose path is too long**", format!("after {} items", commas(UNSYNCED_CAP as u64)), "- **경로가 너무 긴 파일 찾기**", format!("항목 {} 개에서", man(UNSYNCED_CAP as u64))),
            (format!("UNSYNCED_CAP={UNSYNCED_CAP}"), "- **Thumbnails made ahead**", format!("after {} items", commas(UNSYNCED_CAP as u64)), "- **썸네일 미리 만들기**", format!("항목 {} 개에서", man(UNSYNCED_CAP as u64))),
            (format!("RECODE_MAX={RECODE_MAX}"), "- **Fix garbled text files**", format!("files over {} MB", exact(RECODE_MAX, 1 << 20, "RECODE_MAX")), "- **글자 깨지는 텍스트 파일 고치기**", format!("{}MB가 넘는 파일", RECODE_MAX >> 20)),
            (format!("MERGE_MAX={MERGE_MAX}"), "- **Combine CSV or text files**", format!("up to {} files", commas(MERGE_MAX as u64)), "- **CSV·텍스트 파일 하나로 합치기**", format!("파일 {}개까지", commas(MERGE_MAX as u64))),
            (format!("RECODE_MAX={RECODE_MAX}, MERGE_TOTAL={MERGE_TOTAL}"), "- **Combine CSV or text files**", format!("over {} MB, or {} MB together", RECODE_MAX >> 20, exact(MERGE_TOTAL, 1 << 20, "MERGE_TOTAL")), "- **CSV·텍스트 파일 하나로 합치기**", format!("하나가 {}MB, 합계 {}MB를 넘으면", RECODE_MAX >> 20, MERGE_TOTAL >> 20)),
            (format!("PRINT_MAX={PRINT_MAX}"), "- **Print many documents at once**", format!("up to {PRINT_MAX} files"), "- **문서 여러 개 한 번에 인쇄**", format!("파일을 {PRINT_MAX}개까지")),
            (format!("UNDELETE_SCAN={UNDELETE_SCAN}"), undel_en, format!("Up to the first {} items of the bin", commas(UNDELETE_SCAN as u64)), undel_ko, format!("휴지통 앞 {}개까지", commas(UNDELETE_SCAN as u64))),
        ];
        let docs = [("README.md", include_str!("../README.md")), ("README.ko.md", include_str!("../README.ko.md"))];
        let mut wrong = Vec::new();
        for (what, en_at, en, ko_at, ko) in &rows {
            for ((file, md), (at, phrase)) in docs.iter().zip([(en_at, en), (ko_at, ko)]) {
                match md.lines().enumerate().find(|(_, l)| l.starts_with(*at)) {
                    None => wrong.push(format!("{what}: {file} has no line starting {at:?}")),
                    Some((n, l)) if !l.contains(phrase.as_str()) => wrong.push(format!("{what}: {file} line {} ({at:?}) doesn't say {phrase:?}", n + 1)),
                    _ => {}
                }
            }
        }
        assert!(wrong.is_empty(), "README limits that differ from the code:\n{}", wrong.join("\n"));
    }

    // The status-line notes and prompts the READMEs quote are the ones Grids shows: each row makes the text with
    // the function that builds it, at the README's example values, or reads it from the app code (a tr("…", "…")
    // pair; the start-up box's literal), and looks for the quote on the README line starting with that feature's
    // name. The text then starts with the quote (READMEs often quote just the start), or, for the rows marked
    // IN, holds it. Rewording a note without both READMEs, or a README quote that never was the note, fails here.
    #[test]
    fn readme_status_notes_match_the_code() {
        const START: bool = true;
        const IN: bool = false;
        let pairs: Vec<(String, String)> = SOURCES.iter().flat_map(|(_, src)| ui_pairs(src)).map(|(_, en, ko)| (en, ko)).collect();
        let pair = |en: &str, ko: &str| -> (String, String) {
            pairs.iter().find(|(e, k)| e.starts_with(en) && k.starts_with(ko)).cloned().unwrap_or_else(|| panic!("no tr({en:?}…, {ko:?}…) in the app code"))
        };
        let (slow_en, slow_ko) = pair("Slow folder: ", "느린 폴더: ");
        let (stuck_en, stuck_ko) = pair("This place is not responding", "이 위치가 응답하지 않습니다");
        let (load_en, load_ko) = pair("Loading…", "불러오는 중…");
        let (wait_en, wait_ko) = pair("Opens once the dialog or menu is closed", "대화 상자나 메뉴를 닫으면 엽니다");
        // asked before the language is known: both in one literal over several source lines, its words spaced as read
        let src = include_str!("sessions_ui.rs");
        let at = src.find("w!(\"Grids is not responding.").expect("no w!(\"Grids is not responding.…\") in sessions_ui.rs");
        let restart = str_lit(&src[at + 3..]).expect("the not-responding box's literal doesn't close").0;
        let restart = restart.split_whitespace().collect::<Vec<_>>().join(" ");
        let done = |n: usize, missing: usize, first: &str, to: &str| paste::CopyDone { mv: false, n, to: to.into(), aborted: false, missing, first_missing: first.into(), took: Duration::ZERO, ..Default::default() };
        let copied = |ko: bool, n, missing, first, to| paste::done_text(ko, &done(n, missing, first, to));
        let full = |ko: bool| toggle_note(ID_FULL, true, ko).unwrap_or_default().to_string();
        let tip = |ko: bool| key_tip(TIP_UP, 0, true, ko).unwrap_or_default();
        let (tool_en, tool_ko) = ("- **Per-pane toolbar**", "- **패널별 도구줄**");
        let (bar_en, bar_ko) = ("- **Status line**", "- **상태줄**");
        let (peek_en, peek_ko) = ("- **Quick preview (F3 or Space)**", "- **빠른 미리보기 (F3 또는 스페이스)**");
        let (drive_en, drive_ko) = ("- **Drive buttons**", "- **드라이브 버튼**");
        let (done_en, done_ko) = ("- **Done notice**", "- **복사 끝 알림**");
        let addr = "| Ctrl+L, Alt+D, F4 |";
        let (undel_en, undel_ko) = ("- **Restore items deleted from this folder**", "- **이 폴더에서 지운 항목 되살리기**");
        let had = dupes::HaveCount { yes: 128, bytes: 3_440_000_000, no: 14, unsure: 0 };
        // (what, line start in README.md, its quote, the code's English, line start in README.ko.md, its quote, the code's Korean, START / IN)
        let rows: Vec<(&str, &str, &str, String, &str, &str, String, bool)> = vec![
            ("empty_text", tool_en, "Nothing here matches the name filter “*pdf*” · Press Ctrl+F, then Esc to clear it", empty_text("*pdf*", false),
                tool_ko, "이름 필터 “*pdf*”에 맞는 항목이 없습니다 · Ctrl+F 뒤 Esc로 필터를 지우면 모두 보입니다", empty_text("*pdf*", true), START),
            ("slow folder", tool_en, "Slow folder: filters once you pause · Enter applies now", slow_en, tool_ko, "느린 폴더: 다 친 뒤 거르기 · Enter로 바로 적용", slow_ko, START),
            ("follow_text", "- **Panes follow renamed folders**", "Followed renamed folder", nav::follow_text(false, r"C:\Work\Report"),
                "- **이름이 바뀐 폴더 따라가기**", "폴더 이름이 바뀌어 따라감", nav::follow_text(true, r"C:\Work\Report"), START),
            ("moved_text", "- **Moved by a drag**", "Moved: Report.docx and 2 more → Pictures · Ctrl+Z undoes", nav::moved_text("Report.docx", 3, r"C:\Me\Pictures", false),
                "- **끌어서 옮긴 파일 알림**", "옮김: 보고서.docx 외 2개 → 사진 · Ctrl+Z로 되돌리기", nav::moved_text("보고서.docx", 3, r"C:\Me\사진", true), START),
            ("follow_text", bar_en, "Followed renamed folder", nav::follow_text(false, r"C:\Work\Report"), bar_ko, "폴더 이름이 바뀌어 따라감", nav::follow_text(true, r"C:\Work\Report"), START),
            ("gone_text", bar_en, "Not found: …", nav::gone_text(false, 1, "…", "…"), bar_ko, "없는 폴더: …", nav::gone_text(true, 1, "…", "…"), START),
            ("unplug_text", "- **Drive removed, drive back**", "Drive E: was removed · moved to This PC", nav::unplug_text(false, false, "E:", 1),
                "- **드라이브가 빠지면", "E: 드라이브가 빠져 내 PC로 옮김", nav::unplug_text(true, false, "E:", 1), START),
            ("offline_text", "- **Drive removed, drive back**", "Not connected: … · reopens once connected", nav::offline_text(false, 1, "…"),
                "- **드라이브가 빠지면", "연결 안 됨: … · 연결되면 다시 엽니다", nav::offline_text(true, 1, "…"), START),
            ("online_text", "- **Drive removed, drive back**", "Connected · reopened photos", nav::online_text(false, r"\\nas\photos"),
                "- **드라이브가 빠지면", "연결되어 다시 엶: photos", nav::online_text(true, r"\\nas\photos"), START),
            ("stuck preview", peek_en, "This place is not responding", stuck_en, peek_ko, "이 위치가 응답하지 않습니다", stuck_ko, START),
            ("loading preview", peek_en, "Loading…", load_en, peek_ko, "불러오는 중…", load_ko, START),
            ("wsl_starting", drive_en, "Starting Ubuntu…", window_ui::wsl_starting(false, "Ubuntu"), drive_ko, "Ubuntu 시작 중…", window_ui::wsl_starting(true, "Ubuntu"), START),
            ("net_connecting", drive_en, "Connecting to photos…", window_ui::net_connecting(false, "photos"), drive_ko, "photos 연결 중…", window_ui::net_connecting(true, "photos"), START),
            ("ask_restart", "- **Single instance**", "Grids is not responding. End it and open a new Grids with the panes as last saved?", restart.clone(),
                "- **단일 인스턴스**", "Grids가 응답하지 않습니다. 끝내고 마지막으로 저장된 패널로 새로 열까요?", restart, IN),
            ("open waits", "- **Jump list**", "Opens once the dialog or menu is closed", wait_en, "- **점프 목록**", "대화 상자나 메뉴를 닫으면 엽니다", wait_ko, START),
            ("copy_note", "- **No idle sleep mid-copy**", "Copying / moving… · sleep held off", status::copy_note(false, true, 0),
                "- **복사 중엔 저절로 잠들지 않음**", "복사·이동 중… · 절전 안 함", status::copy_note(true, true, 0), START),
            ("done_text", done_en, "Copied 12 items to Backup", copied(false, 12, 0, "", "Backup"), done_ko, "복사 끝: 12개 → Backup", copied(true, 12, 0, "", "Backup"), START),
            ("done_text", done_en, "Copied 3 items to Docs · 1 not found, skipped (report.docx)", copied(false, 3, 1, "report.docx", "Docs"),
                done_ko, "복사 끝: 3개 → Docs · 1개는 찾을 수 없어 건너뜀 (report.docx)", copied(true, 3, 1, "report.docx", "Docs"), START),
            ("copy_note", "- **Copies to one disk go one at a time**", "Copying / moving… · 1 waiting", status::copy_note(false, false, 1),
                "- **같은 디스크로 가는 복사는 차례로", "복사·이동 중… · 대기 1개", status::copy_note(true, false, 1), START),
            ("clip_note", "- **Add to the clipboard**", "Added 3 to the clipboard — 7 items from 3 folders", clipadd::clip_note(false, 3, 7, 3, 0),
                "- **클립보드에 더하기**", "클립보드에 3개 더함 — 모두 7개 · 폴더 3곳", clipadd::clip_note(true, 3, 7, 3, 0), START),
            ("restore_note", "- **Restore the earlier selection**", "Restored 28 of 30 (2 not here)", select_pattern::restore_note(false, 28, 30),
                "- **이전 선택 되살리기**", "이전 선택 30개 중 28개 되살림 (2개 없음)", select_pattern::restore_note(true, 28, 30), START),
            ("diff_note", "- **Compare two panes**", "Selected the different files: 5 here · 3 in pane 2 (120 the same)", select_pattern::diff_note(false, 5, 3, 1, 120, false),
                "- **두 패널 비교**", "다른 파일 선택: 여기 5개 · 패널 2에 3개 (같은 파일 120개)", select_pattern::diff_note(true, 5, 3, 1, 120, false), START),
            ("lock_missing_text", "- **Navigate together**", "Navigate together: pane 2 has no folder 'Reports'", nav::lock_missing_text(false, 1, r"D:\Work\Reports"),
                "- **함께 이동**", "함께 이동: 패널 2에는 'Reports' 폴더가 없음", nav::lock_missing_text(true, 1, r"D:\Work\Reports"), START),
            ("dupes_note", "- **Find duplicate files**", "Selected 7 duplicate copies in 3 groups · 1.2 GB can be freed (the oldest of each kept)", dupes::dupes_note(false, 7, 3, 1_300_000_000, 0, false),
                "- **중복 파일 찾기**", "중복 사본 7개 선택 (3묶음) · 1.2 GB 확보 가능 (묶음마다 가장 오래된 것은 남김)", dupes::dupes_note(true, 7, 3, 1_300_000_000, 0, false), START),
            ("have_note", "- **Files already in another pane**", "Selected 128 files already in pane 2 (3.2 GB) · 14 not there", dupes::have_note(false, 1, had, false, false),
                "- **다른 패널에 이미 있는 파일**", "패널 2에 이미 있는 파일 128개 선택 (3.2 GB) · 없는 파일 14개", dupes::have_note(true, 1, had, false, false), START),
            ("same_note", "- **Find the same photo in other sizes**", "Selected 12 smaller photo copies (9 groups, 38.1 MB) · the biggest of each kept · check with F8 before deleting", photos::same_note(false, 12, 9, 40_000_000, 0, false),
                "- **크기·화질만 다른 같은 사진 찾기**", "크기·화질만 다른 사진 12장 선택 (9묶음, 38.1 MB) · 묶음마다 가장 큰 사진은 남김 · 지우기 전에 F8로 확인", photos::same_note(true, 12, 9, 40_000_000, 0, false), START),
            ("session_foreign_note", "- **Session files open with Grids**", "isn't a Grids session file — nothing changed", sessions_ui::session_foreign_note(false, Path::new(r"C:\Notes\todo.grids")),
                "- **세션 파일을 Grids로 열기**", "Grids 세션 파일이 아님 — 아무것도 바꾸지 않음", sessions_ui::session_foreign_note(true, Path::new(r"C:\Notes\todo.grids")), IN),
            ("gr_status", "- **Find text in files**", "Done · 17 files · skipped: 3 large, 2 online-only", grep::gr_status(grep::GrState::Done, [900, 3, 2, 0, 0, 0], 17, false),
                "- **파일 내용에서 찾기**", "끝 · 17개 파일 · 건너뜀: 큰 파일 3, 온라인 전용 2", grep::gr_status(grep::GrState::Done, [900, 3, 2, 0, 0, 0], 17, true), START),
            ("gr_status", "- **Find text in files**", "Done · 0 files · skipped: 2 PDFs with no readable text", grep::gr_status(grep::GrState::Done, [9, 0, 0, 0, 0, 2], 0, false),
                "- **파일 내용에서 찾기**", "끝 · 0개 파일 · 건너뜀: 글을 읽을 수 없는 PDF 2", grep::gr_status(grep::GrState::Done, [9, 0, 0, 0, 0, 2], 0, true), START),
            ("gr_reading", "- **Find text in files**", "Checking large files 2/3 · 45% · 12 found · app.log", grep::gr_reading(&(2, 3, "app.log".into(), 45), 12, false),
                "- **파일 내용에서 찾기**", "큰 파일 확인 중 2/3 · 45% · 12개 찾음 · app.log", grep::gr_reading(&(2, 3, "app.log".into(), 45), 12, true), START),
            ("sibling_note", "| Alt+PgDn / Alt+PgUp |", "Folder 4/12", paint::sibling_note(false, 3, 12, false, r"C:\Users\me\Photos"),
                "| Alt+PgDn / Alt+PgUp |", "폴더 4/12", paint::sibling_note(true, 3, 12, false, r"C:\Users\me\Photos"), START),
            ("bulk_note", "| Num+ / Ctrl+Shift+A |", "Selecting *.tmp · 40% · Esc stops", select_pattern::bulk_note(false, "*.tmp", false, 40),
                "| Num+ / Ctrl+Shift+A |", "*.tmp 고르는 중 40% · Esc로 멈춤", select_pattern::bulk_note(true, "*.tmp", false, 40), START),
            ("bulk_note", "| Alt+Num+ / Alt+Num− |", "Selecting *.jpg · 40% · Esc stops", select_pattern::bulk_note(false, "*.jpg", false, 40),
                "| Alt+Num+ / Alt+Num− |", "*.jpg 고르는 중 40% · Esc로 멈춤", select_pattern::bulk_note(true, "*.jpg", false, 40), START),
            ("sel_step_note", "| F8 / Shift+F8 |", "Selected 3/12 · name", select_pattern::sel_step_note(false, 3, 12, "name", false, false),
                "| F8 / Shift+F8 |", "선택 3/12 · 이름", select_pattern::sel_step_note(true, 3, 12, "이름", false, false), START),
            ("edge_note", "| Alt+End / Alt+Home |", "2026-12-29 · 38/412", select_pattern::edge_note(false, &select_pattern::EdgeKey::Day(2026, 12, 29), false, 38, 412),
                "| Alt+End / Alt+Home |", "2026-12-29 · 38/412", select_pattern::edge_note(true, &select_pattern::EdgeKey::Day(2026, 12, 29), false, 38, 412), START),
            ("only_sel_text", "| Ctrl+Shift+X |", "Showing only the 12 selected · Ctrl+Shift+X shows all", select_pattern::only_sel_text(false, 12),
                "| Ctrl+Shift+X |", "선택한 12개만 보는 중 · Ctrl+Shift+X로 모두 보기", select_pattern::only_sel_text(true, 12), START),
            ("doing_text", "- **Fast permanent delete**", "Deleting for good 2/5 · node_modules · 12345 files gone · Ctrl+Shift+Del again stops", fastdel::doing_text(false, 2, 5, "node_modules", 12345, false),
                "- **빠른 영구 삭제**", "영구 삭제 중 2/5 · node_modules · 파일 12345개 지움 · Ctrl+Shift+Del 다시 누르면 중지", fastdel::doing_text(true, 2, 5, "node_modules", 12345, false), START),
            ("fastcopy_doing", "- **Copy folders of many small files fast**", "Fast copying · 12,345 files (1.2 GB) · Ctrl+M, ( stops it", fastcopy_doing(false, 12345, 1_300_000_000, false),
                "- **작은 파일이 많은 폴더 빠르게 복사**", "빠르게 복사 중 · 파일 12,345개 (1.2 GB) · Ctrl+M, ( 로 중지", fastcopy_doing(true, 12345, 1_300_000_000, false), START),
            ("tab_note", addr, "Tab 3/12", nav::tab_note(2, 12, "Documents", false), addr, "Tab 3/12", nav::tab_note(2, 12, "문서", true), START),
            ("run_sel_note", addr, "Handed 3 items to code", nav::run_sel_note("code", 3, 0, false), addr, "code에 3개 넘김", nav::run_sel_note("code", 3, 0, true), START),
            ("toggle_note", "| F11 |", "Full screen · F11 to return", full(false), "| F11 |", "전체 화면 · F11로 돌아가기", full(true), START),
            ("key_tip", "Shortcut tips:", "Tip: Alt+↑ does this too", tip(false), "단축키 팁:", "팁: Alt+↑ 로도 할 수 있어요", tip(true), START),
            ("user_keys_note", "Your own shortcuts", "2 user shortcuts applied", user_keys_note(2, &[], false), "내 단축키(", "사용자 단축키 2개 적용", user_keys_note(2, &[], true), START),
            ("start_tip_text", "Start tips:", "Tip: Alt+F7 finds text inside the files of this folder and its subfolders (all shortcuts: Ctrl+/)", start_tip_text(0, false),
                "시작 팁:", "팁: Alt+F7 — 이 폴더와 하위 폴더의 파일 내용에서 글자 찾기 (모든 단축키: Ctrl+/)", start_tip_text(0, true), START),
            ("undel_done_text", undel_en, "Restored 3 items · report.docx…", undelete::undel_done_text(3, "report.docx", false),
                undel_ko, "3개 되살림 · 보고서.docx…", undelete::undel_done_text(3, "보고서.docx", true), START),
            ("desk_saved_note", "- **Desktop icons back in place**", "Saved the places of 38 desktop icons (2 monitors)", desk_saved_note(false, 38, 2),
                "- **바탕 화면 아이콘 자리 되돌리기**", "바탕 화면 아이콘 38개의 자리를 저장함 (모니터 2대)", desk_saved_note(true, 38, 2), START),
            ("undel_nothing_text", undel_en, "Nothing deleted from this folder is in the Recycle Bin", undelete::undel_nothing_text(undelete::Nothing::None, false),
                undel_ko, "이 폴더에서 지운 항목이 휴지통에 없음", undelete::undel_nothing_text(undelete::Nothing::None, true), START),
        ];
        let docs = [("README.md", include_str!("../README.md")), ("README.ko.md", include_str!("../README.ko.md"))];
        let mut wrong = Vec::new();
        for (what, en_at, en_q, en, ko_at, ko_q, ko, start) in &rows {
            for ((file, md), (at, quote, text)) in docs.iter().zip([(en_at, en_q, en), (ko_at, ko_q, ko)]) {
                match md.lines().enumerate().find(|(_, l)| l.starts_with(*at)) {
                    None => wrong.push(format!("{what}: {file} has no line starting {at:?}")),
                    Some((n, l)) if !l.contains(*quote) => wrong.push(format!("{what}: {file} line {} ({at:?}) doesn't quote {quote:?}", n + 1)),
                    _ => {}
                }
                let fits = if *start { text.starts_with(*quote) } else { text.contains(*quote) };
                if !fits {
                    let how = if *start { "start with" } else { "hold" };
                    wrong.push(format!("{what}: the code's {text:?} doesn't {how} {file}'s quote {quote:?}"));
                }
            }
        }
        assert!(wrong.is_empty(), "README quotes of notes that differ from the code:\n{}", wrong.join("\n"));
    }

    // The Build sections of README.md / README.ko.md tell a contributor how to run the tests and cross-build:
    // both name cargo test, the GNU target, build.cmd and every variable build.rs reads, with the same commands.
    #[test]
    fn readme_build_section() {
        let section = |md: &str, heading: &str| -> String {
            let md = md.replace("\r\n", "\n");
            let sec = md.split_once(heading).unwrap_or_else(|| panic!("no {heading:?} heading")).1;
            sec.split("\n## ").next().unwrap().to_string()
        };
        let en = section(include_str!("../README.md"), "\n## Build\n");
        let ko = section(include_str!("../README.ko.md"), "\n## 빌드\n");
        // the variables build.rs reads with env::var("…"), less the ones cargo sets itself
        let build_rs = include_str!("../build.rs");
        let vars: Vec<&str> = build_rs
            .split("env::var(\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap())
            .filter(|v| *v != "OUT_DIR" && !v.starts_with("CARGO"))
            .collect();
        assert!(!vars.is_empty(), "no env::var(\"…\") left in build.rs besides cargo's own");
        // build.cmd's PATH, as typed in a cmd window
        let path = include_str!("../build.cmd").lines().find_map(|l| l.strip_prefix("@set PATH=")).expect("no @set PATH= in build.cmd");
        let path = format!("set PATH={}", path.trim_end());
        let blocks = |s: &str| -> Vec<String> { s.split("```").skip(1).step_by(2).map(|b| b.trim().to_string()).collect() };
        for (file, sec) in [("README.md", &en), ("README.ko.md", &ko)] {
            for w in ["cargo test", "x86_64-pc-windows-gnu", "build.cmd"].iter().chain(&vars) {
                assert!(sec.contains(w), "{file}'s build section doesn't mention {w:?}");
            }
            assert!(blocks(sec).iter().any(|b| b.lines().any(|l| l == path)), "{file}'s build section lacks {path:?}");
        }
        let (be, bk) = (blocks(&en), blocks(&ko));
        assert!(be.len() >= 3, "{} code blocks in README.md's build section", be.len());
        assert_eq!(be, bk, "the build sections' code blocks differ between README.md and README.ko.md");
    }

    // The Credits sections name every crate built into the exe (each [dependencies.NAME] in Cargo.toml) as
    // `NAME` or [NAME], and their `- ` lines name, in backticks, only crates Cargo.toml has.
    #[test]
    fn readme_credits_name_every_dependency() {
        let deps: Vec<&str> = include_str!("../Cargo.toml").lines().filter_map(|l| l.strip_prefix("[dependencies.")?.strip_suffix(']')).collect();
        assert!(deps.len() >= 7, "only {} [dependencies.NAME] tables in Cargo.toml: {deps:?}", deps.len());
        for (file, md, heading) in [("README.md", include_str!("../README.md"), "\n## Credits\n"), ("README.ko.md", include_str!("../README.ko.md"), "\n## 감사\n")] {
            let md = md.replace("\r\n", "\n");
            let sec = md.split_once(heading).unwrap_or_else(|| panic!("no {heading:?} heading in {file}")).1.split("\n## ").next().unwrap();
            let missing: Vec<&&str> = deps.iter().filter(|d| !sec.contains(&format!("`{d}`")) && !sec.contains(&format!("[{d}]"))).collect();
            assert!(missing.is_empty(), "{file}'s credits don't name {missing:?}");
            let listed: Vec<&str> = sec.lines().filter(|l| l.starts_with("- ")).flat_map(|l| l.split('`').skip(1).step_by(2)).collect();
            assert!(!listed.is_empty(), "no `- ` crate lines in {file}'s credits");
            let unknown: Vec<&&str> = listed.iter().filter(|n| !deps.contains(n)).collect();
            assert!(unknown.is_empty(), "{file}'s credits list {unknown:?}, not in Cargo.toml");
        }
    }

    // The "Removing Grids" sections name, as the code has them, the view menu items that leave something
    // outside the folder, every key and value those write (whole paths in backticks, so one that is the start of
    // another can't pass on the other's account), the Start menu shortcut and every file Grids leaves beside the
    // exe or in %TEMP%.
    #[test]
    fn readme_removal_section() {
        let section = |md: &str, heading: &str| -> String {
            let md = md.replace("\r\n", "\n");
            let (before, sec) = md.split_once(heading).unwrap_or_else(|| panic!("no {heading:?} heading"));
            assert!(!before.contains("\n## Build\n") && !before.contains("\n## 빌드\n"), "{heading:?} comes after the build section");
            sec.split("\n## ").next().unwrap().to_string()
        };
        let en = section(include_str!("../README.md"), "\n## Removing Grids\n");
        let ko = section(include_str!("../README.ko.md"), "\n## Grids 지우기\n");
        let hkcu = |k: &str| format!("`HKEY_CURRENT_USER\\{k}`");
        let classes = |k: &str| hkcu(&format!("{}\\{k}", shellx::CTX_BASE));
        let mut both: Vec<String> = vec![hkcu(autostart::RUN_KEY), format!("`{}`", autostart::RUN_NAME)];
        both.extend(shellx::CTX_KEYS.iter().chain(&shellx::DEF_KEYS).map(|k| classes(k)));
        both.extend([format!("`{}`", shellx::CTX_MARK), format!("`{}`", shellx::DEF_PREV)]);
        both.extend([classes(shellx::ASSOC_PROGID), classes(shellx::ASSOC_EXT), classes(&format!("{}\\OpenWithProgids", shellx::ASSOC_EXT))]);
        both.push(format!("`{}`", shellx::ASSOC_PROGID));
        both.push(classes(shellx::WINE_KEY));
        both.extend(update::OLD_EXES.iter().chain(&[update::NEW_EXE]).map(|n| format!("`{n}`")));
        both.push(format!("`{}`", update::record_path(Path::new(update::NEW_EXE)).display()));
        both.extend([rename::JOURNAL_PREFIX, organize::COPY_JOURNAL].map(|p| format!("`{p}*.txt`")));
        both.extend([format!("`{}`", jumplist::JUMP_REMOVED), format!("`%TEMP%\\{}`", hwpdoc::HWP_TEMP_DIR), format!("`%TEMP%\\{UNZIP_DIR}`"),format!("`%TEMP%\\{}`", keys_window::SHEET_FILE), format!("`%TEMP%\\{COMPARE_FILE}`"), format!("`%TEMP%\\{GUIDE_FILE}`")]);
        both.extend([PRACTICE_DIR.0, PRACTICE_DIR.1].map(|d| format!("`%TEMP%\\{d}`")));
        both.extend(["`grids.ini`", "`sessions`", "(Grids).lnk`"].map(String::from));
        both.extend([USER_KEYS_FILE, INI_BAK, DESK_FILE].map(|f| format!("`{f}`")));
        both.extend([autostart::START_MARK, autostart::CRASH_LOG, autostart::CRASH_LAST].map(|f| format!("`{f}`")));
        // the Programs folder comes from SHGetKnownFolderPath, so only the shortcut's name ends a backticked path
        both.extend([hkcu(&format!("{}\\{}", autostart::APP_PATHS, autostart::APP_KEY)), format!("\\{}`", autostart::LNK_NAME)]);
        both.extend([format!("`{}`", autostart::APP_MARK), format!("`{}`", autostart::LNK_MARK)]);
        both.extend(autostart::SENDTO_NAMES.iter().map(|n| format!("\\SendTo\\{n}`")).chain([format!("`{SEND_FLAG}`")]));
        // all in the Windows integration submenu
        let item = |id: usize| VIEW_WIN.iter().find(|v| v.0 == id).copied().unwrap_or_else(|| panic!("view item {id} not found"));
        let items = [ID_AUTOSTART, ID_CTXMENU, ID_DEFOPEN, ID_WINE, ID_ASSOC, ID_STARTMENU, ID_SENDTO, ID_FAV_QUICK].map(item);
        let (view_en, view_ko) = (format!("View > {} > ", menu_shown(VIEW_WIN_ITEM.0)), format!("보기 > {} > ", menu_shown(VIEW_WIN_ITEM.1)));
        let mut missing = Vec::new();
        for (file, sec, view, ko_side) in [("README.md", &en, &view_en, false), ("README.ko.md", &ko, &view_ko, true)] {
            let menu = items.iter().map(|&(_, e, k)| format!("{view}{}", menu_shown(if ko_side { k } else { e })));
            for want in both.iter().cloned().chain(menu) {
                if !sec.contains(want.as_str()) {
                    missing.push(format!("{file}: {want}"));
                }
            }
        }
        assert!(missing.is_empty(), "the Removing Grids sections don't name:\n{}", missing.join("\n"));
    }

    // ---------- English / Korean UI text pairs ----------

    // Every source file, compiled in: the test exe runs on the Windows runner without the source tree.
    // A new module must be listed here too (ui_text_pairs_match checks this against main.rs's `mod` lines).
    const SOURCES: [(&str, &str); 85] = [
        ("main.rs", include_str!("main.rs")),
        ("autostart.rs", include_str!("autostart.rs")),
        ("clipadd.rs", include_str!("clipadd.rs")),
        ("desk_icons.rs", include_str!("desk_icons.rs")),
        ("dialog_jump.rs", include_str!("dialog_jump.rs")),
        ("dupes.rs", include_str!("dupes.rs")),
        ("docparse.rs", include_str!("docparse.rs")),
        ("pdftext.rs", include_str!("pdftext.rs")),
        ("draw.rs", include_str!("draw.rs")),
        ("envsync.rs", include_str!("envsync.rs")),
        ("everything.rs", include_str!("everything.rs")),
        ("favourites.rs", include_str!("favourites.rs")),
        ("fonts.rs", include_str!("fonts.rs")),
        ("geometry.rs", include_str!("geometry.rs")),
        ("grep.rs", include_str!("grep.rs")),
        ("guide.rs", include_str!("guide.rs")),
        ("hashsum.rs", include_str!("hashsum.rs")),
        ("hwpdoc.rs", include_str!("hwpdoc.rs")),
        ("jumplist.rs", include_str!("jumplist.rs")),
        ("keyboard.rs", include_str!("keyboard.rs")),
        ("keys_window.rs", include_str!("keys_window.rs")),
        ("layout_picker.rs", include_str!("layout_picker.rs")),
        ("listing.rs", include_str!("listing.rs")),
        ("load_popup.rs", include_str!("load_popup.rs")),
        ("nav.rs", include_str!("nav.rs")),
        ("openatlogin.rs", include_str!("openatlogin.rs")),
        ("organize.rs", include_str!("organize.rs")),
        ("paint.rs", include_str!("paint.rs")),
        ("panes.rs", include_str!("panes.rs")),
        ("paste.rs", include_str!("paste.rs")),
        ("peek.rs", include_str!("peek.rs")),
        ("photos.rs", include_str!("photos.rs")),
        ("photoclean.rs", include_str!("photoclean.rs")),
        ("photopdf.rs", include_str!("photopdf.rs")),
        ("docpics.rs", include_str!("docpics.rs")),
        ("recode.rs", include_str!("recode.rs")),
        ("merge.rs", include_str!("merge.rs")),
        ("print.rs", include_str!("print.rs")),
        ("preview.rs", include_str!("preview.rs")),
        ("quickfind.rs", include_str!("quickfind.rs")),
        ("rename.rs", include_str!("rename.rs")),
        ("rename_rules.rs", include_str!("rename_rules.rs")),
        ("select_pattern.rs", include_str!("select_pattern.rs")),
        ("session.rs", include_str!("session.rs")),
        ("sessions_ui.rs", include_str!("sessions_ui.rs")),
        ("shellx.rs", include_str!("shellx.rs")),
        ("speak.rs", include_str!("speak.rs")),
        ("star.rs", include_str!("star.rs")),
        ("subfolder.rs", include_str!("subfolder.rs")),
        ("switcher.rs", include_str!("switcher.rs")),
        ("state.rs", include_str!("state.rs")),
        ("status.rs", include_str!("status.rs")),
        ("tabs.rs", include_str!("tabs.rs")),
        ("touch.rs", include_str!("touch.rs")),
        ("unblock.rs", include_str!("unblock.rs")),
        ("unpack.rs", include_str!("unpack.rs")),
        ("pack.rs", include_str!("pack.rs")),
        ("undelete.rs", include_str!("undelete.rs")),
        ("unsynced.rs", include_str!("unsynced.rs")),
        ("conflicts.rs", include_str!("conflicts.rs")),
        ("recent_changes.rs", include_str!("recent_changes.rs")),
        ("long_paths.rs", include_str!("long_paths.rs")),
        ("fetch.rs", include_str!("fetch.rs")),
        ("thumbs.rs", include_str!("thumbs.rs")),
        ("freeup.rs", include_str!("freeup.rs")),
        ("split.rs", include_str!("split.rs")),
        ("fastdel.rs", include_str!("fastdel.rs")),
        ("fastcopy.rs", include_str!("fastcopy.rs")),
        ("moved.rs", include_str!("moved.rs")),
        ("doccmp.rs", include_str!("doccmp.rs")),
        ("syntax.rs", include_str!("syntax.rs")),
        ("diskimage.rs", include_str!("diskimage.rs")),
        ("tour.rs", include_str!("tour.rs")),
        ("tray.rs", include_str!("tray.rs")),
        ("tree.rs", include_str!("tree.rs")),
        ("ui_defs.rs", include_str!("ui_defs.rs")),
        ("update.rs", include_str!("update.rs")),
        ("usage.rs", include_str!("usage.rs")),
        ("wallpaper.rs", include_str!("wallpaper.rs")),
        ("practice.rs", include_str!("practice.rs")),
        ("relocate.rs", include_str!("relocate.rs")),
        ("eject_block.rs", include_str!("eject_block.rs")),
        ("movelink.rs", include_str!("movelink.rs")),
        ("labels.rs", include_str!("labels.rs")),
        ("window_ui.rs", include_str!("window_ui.rs")),
    ];

    fn hangul(c: char) -> bool {
        ('\u{AC00}'..='\u{D7A3}').contains(&c) || ('\u{3131}'..='\u{318E}').contains(&c)
    }

    // The string literal at the start of s (s[0] is '"'), escapes decoded, and the code after it.
    fn str_lit(s: &str) -> Option<(String, &str)> {
        let (mut out, mut it) = (String::new(), s.char_indices().skip(1).peekable());
        while let Some((i, c)) = it.next() {
            match c {
                '"' => return Some((out, s[i + 1..].trim_start())),
                '\\' => match it.next()?.1 {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'u' => {
                        let hex: String = it.by_ref().map(|(_, c)| c).take_while(|&c| c != '}').filter(|&c| c != '{').collect();
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                    }
                    '\n' | '\r' => while it.next_if(|(_, c)| c.is_whitespace()).is_some() {},
                    c => out.push(c), // \" \\ \'
                },
                c => out.push(c),
            }
        }
        None
    }

    // The (line, English, Korean) pairs of a file's app code, not its tests (which hold wrong pairs on
    // purpose): tr("…", "…") with two plain literals, also across lines; and within one line, a literal
    // without Hangul then, after a comma, one with (one("…", "…"), the ⇄ menu's ("…", "…") consts).
    // A line that opens a string it doesn't close (KEYS_EN, a raw string) is left alone.
    fn ui_pairs(src: &str) -> Vec<(usize, String, String)> {
        let code = app_code(src);
        let lit = |s: &str| s.strip_prefix('"').and_then(|_| str_lit(s)).map(|(t, rest)| (t, rest.len()));
        let mut out = Vec::new();
        for (at, _) in code.match_indices("tr(") {
            if code[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                continue; // as_str(
            }
            let rest = code[at + 3..].trim_start();
            let Some((en, n)) = lit(rest) else { continue };
            let Some(rest) = rest[rest.len() - n..].strip_prefix(',').map(str::trim_start) else { continue };
            let Some((ko, n)) = lit(rest) else { continue };
            if rest[rest.len() - n..].trim_start_matches(',').trim_start().starts_with(')') {
                out.push((code[..at].matches('\n').count() + 1, en, ko));
            }
        }
        for (n, l) in code.lines().enumerate() {
            let (b, mut i, mut lits) = (l.as_bytes(), 0, Vec::new());
            let whole = loop {
                match b.get(i) {
                    None => break true,
                    Some(b'/') if b.get(i + 1) == Some(&b'/') => break true, // a comment
                    Some(b'\'') if b.get(i + 2) == Some(&b'\'') => i += 3, // '"'
                    Some(b'\'') if b.get(i + 1) == Some(&b'\\') && b.get(i + 3) == Some(&b'\'') => i += 4,
                    Some(b'r') if matches!(b.get(i + 1), Some(b'"' | b'#')) && !l[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') => {
                        let close = format!("\"{}", "#".repeat(b[i + 1..].iter().take_while(|&&c| c == b'#').count()));
                        match l.get(i + close.len() + 1..).and_then(|t| t.find(&close)) {
                            Some(e) => i += close.len() + 1 + e + close.len(),
                            None => break false,
                        }
                    }
                    Some(b'"') => match str_lit(&l[i..]) {
                        Some((t, rest)) => {
                            lits.push((i, l.len() - rest.len(), t));
                            i = l.len() - rest.len();
                        }
                        None => break false,
                    },
                    Some(_) => i += 1,
                }
            };
            for w in lits.windows(2).filter(|_| whole) {
                let ((_, end, en), (start, _, ko)) = (&w[0], &w[1]);
                let pair = (n + 1, en.clone(), ko.clone());
                if l[*end..*start].trim() == "," && !en.chars().any(hangul) && ko.chars().any(hangul) && !out.contains(&pair) {
                    out.push(pair);
                }
            }
        }
        out
    }

    // Shortcut words in order: Ctrl/Alt/Shift/Win+… combos and lone F1–F12. Korean key names read as
    // English (방향키 arrows, 휠 wheel), a range keeps its first key (Ctrl+1–9 and Ctrl+1~9 are Ctrl+1),
    // and a word ends at a space, Hangul (Ctrl+V를) or ) , ; : and drops a sentence's closing '.'.
    fn key_words(s: &str) -> Vec<String> {
        let s = s.replace("방향키", "arrows").replace('휠', "wheel");
        let (mut out, mut i) = (Vec::new(), 0);
        while let Some(c) = s[i..].chars().next() {
            let rest = &s[i..];
            let start = !s[..i].ends_with(|c: char| c.is_ascii_alphanumeric());
            let digits = rest.strip_prefix('F').map_or(0, |r| r.len() - r.trim_start_matches(|c: char| c.is_ascii_digit()).len());
            let len = if start && ["Ctrl+", "Alt+", "Shift+", "Win+"].iter().any(|m| rest.starts_with(m)) {
                rest.find(|c: char| c.is_whitespace() || hangul(c) || "),;:".contains(c)).unwrap_or(rest.len())
            } else if start
                && (1..=2).contains(&digits)
                && (1..=12).contains(&rest[1..=digits].parse::<u32>().unwrap())
                && !rest[1 + digits..].starts_with(|c: char| c.is_ascii_alphanumeric())
            {
                1 + digits
            } else {
                0
            };
            if len > 0 {
                out.push(rest[..len].split(['–', '~', '…']).next().unwrap().trim_end_matches('.').to_string());
                i += len;
            } else {
                i += c.len_utf8();
            }
        }
        out
    }

    // Why an English / Korean pair disagrees, if it does: an empty side, other {name} placeholders, menu
    // keys (after \t) or shortcut words, or a closing '…' on one side only (a Korean "(&O)" tail aside).
    fn pair_diff(en: &str, ko: &str) -> Option<String> {
        let holes = |s: &str| {
            let mut v: Vec<String> = s.split('{').skip(1).filter_map(|t| t.split_once('}')).map(|(h, _)| h).filter(|h| h.chars().all(|c| c.is_ascii_lowercase() || c == '_')).map(String::from).collect();
            v.sort();
            v
        };
        let tail = |s: &str| s.split_once('\t').map(|(_, t)| t.to_string());
        let keys = |s: &str| key_words(s).into_iter().collect::<std::collections::BTreeSet<_>>();
        let dots = |s: &str| {
            let h = s.split('\t').next().unwrap();
            h.strip_suffix(')').and_then(|t| t.rfind("(&").map(|i| &t[..i])).unwrap_or(h).trim_end().ends_with('…')
        };
        if en.trim().is_empty() || ko.trim().is_empty() {
            Some("an empty side".into())
        } else if holes(en) != holes(ko) {
            Some(format!("placeholders {:?} vs {:?}", holes(en), holes(ko)))
        } else if tail(en) != tail(ko) {
            Some(format!("menu keys {:?} vs {:?}", tail(en), tail(ko)))
        } else if keys(en) != keys(ko) {
            Some(format!("shortcuts {:?} vs {:?}", keys(en), keys(ko)))
        } else if dots(en) != dots(ko) {
            Some("'…' at the end on one side only".into())
        } else {
            None
        }
    }

    // The keys a text advertises: its menu tail after \t, and the first key of a "(Ctrl+B …" hint, with
    // "arrows" as the shortcut list's "→" row.
    fn advertised(s: &str) -> Vec<String> {
        let hints = s.split('(').skip(1).chain(s.split_once('\t').map(|(_, t)| t));
        hints.filter_map(|h| key_words(h).into_iter().next().filter(|k| h.starts_with(k.as_str()))).map(|k| k.replace("arrows", "→")).collect()
    }

    // The two languages of each UI text must agree where a slip shows: the same {placeholders} (else "{n}"
    // shows as is, or a count goes missing), menu key, shortcuts and closing '…'. And the key a menu item or
    // tooltip advertises must be in the shortcut list (Ctrl+/). The compiler catches none of this.
    #[test]
    fn ui_text_pairs_match() {
        for (en, ko) in [
            ("Copied {n} files", "파일을 복사함"),
            ("Open\tCtrl+O", "열기\tCtrl+P"),
            ("Back  (Alt+←)", "뒤로  (Alt+→)"),
            ("Choose a folder…", "폴더 고르기"),
            ("Save", " "),
        ] {
            assert!(pair_diff(en, ko).is_some(), "{en:?} / {ko:?} should differ");
        }
        for (en, ko) in [
            ("Swap  (Ctrl+Alt+Shift+arrows) · Ctrl+V.", "자리 바꾸기(&S)  (Ctrl+Alt+Shift+방향키) · Ctrl+V를"),
            ("Panes: Ctrl+Tab, Ctrl+1–9. Help: F1.", "패널: Ctrl+Tab, Ctrl+1~9. 도움말: F1."),
            ("Zoom: Ctrl+wheel", "확대: Ctrl+휠"),
            ("Choose an&other folder…", "다른 폴더 고르기…(&O)"),
            ("{m} of {n} into {name}", "{name}에 {n}개 중 {m}개"),
        ] {
            assert_eq!(pair_diff(en, ko), None, "{en:?} / {ko:?}");
        }
        assert_eq!(advertised("Favourites (Ctrl+B; open) · Help (online)\tF1"), ["Ctrl+B", "F1"]);
        assert_eq!(advertised("&Swap places  (Ctrl+Alt+Shift+arrows)"), ["Ctrl+Alt+Shift+→"]);
        let sample = r#"a(tr("Say \"hi\" {n}", "{n} \"안녕\""));
let t = tr(
    "Two",
    "둘",
);
const M: (&str, &str) = ("Pick", "고르기"); // ("x", "엑스")
let c = '"'; tr(name, "이름"); as_str("x", "y");
#[cfg(test)]
mod tests { tr("in", "안") }
"#;
        let got = ui_pairs(sample);
        let got: Vec<(usize, &str, &str)> = got.iter().map(|(l, en, ko)| (*l, en.as_str(), ko.as_str())).collect();
        assert_eq!(got, [(1, "Say \"hi\" {n}", "{n} \"안녕\""), (2, "Two", "둘"), (6, "Pick", "고르기")]);

        let main = SOURCES[0].1;
        let mods: Vec<&str> = main.lines().filter_map(|l| l.strip_prefix("mod ")?.strip_suffix(';')).collect();
        assert!(mods.len() >= 30, "{} mod lines in main.rs", mods.len());
        for m in mods {
            assert!(SOURCES.iter().any(|(f, _)| f.strip_suffix(".rs") == Some(m)), "src/{m}.rs is missing from SOURCES");
        }
        let listed: std::collections::BTreeSet<String> = app_key_rows(KEYS_EN).iter().flatten().flat_map(|k| key_words(&k[k.find(':').unwrap() + 1..])).collect();
        let (mut pairs, mut bad) = (0, Vec::new());
        for (file, src) in SOURCES {
            for (line, en, ko) in ui_pairs(src) {
                if KEY_WORDS.contains(&(en.as_str(), ko.as_str())) {
                    continue; // a row's keys and its search words, not two languages
                }
                pairs += 1;
                let unlisted = advertised(&en).into_iter().filter(|k| !listed.contains(k)).map(|k| format!("{k} is not in the shortcut list (Ctrl+/)"));
                bad.extend(pair_diff(&en, &ko).into_iter().chain(unlisted).map(|why| format!("src/{file}:{line}: {why}\n    en: {en:?}\n    ko: {ko:?}")));
            }
        }
        assert!(pairs >= 250, "only {pairs} English / Korean pairs found: does ui_pairs still see tr(\"…\", \"…\")?");
        assert!(bad.is_empty(), "{} English / Korean pairs disagree:\n{}", bad.len(), bad.join("\n"));
    }

    // The status-line shortcut tips (TIP_*): each tip's key is in the shortcut list (Ctrl+/), so a changed or
    // dropped shortcut can't leave a tip naming the old key; each is shown by a mouse action (mouse_tip) and
    // retired by its key (key_used) somewhere in the app code; and the READMEs' tip paragraph names the mouse
    // action in both languages. Calls are matched as written, `mouse_tip(TIP_X)`: an expression in the
    // parentheses (`if … { TIP_A } else { TIP_B }`) is not seen, so keep one call per tip.
    #[test]
    fn key_tips_consistent() {
        // (tip, its name in the code, the README.md words, the README.ko.md words) for each mouse action
        let tips = [
            (TIP_BACK, "TIP_BACK", "←", "←"),
            (TIP_FWD, "TIP_FWD", "→", "→"),
            (TIP_UP, "TIP_UP", "↑", "↑"),
            (TIP_FAVS, "TIP_FAVS", "★", "★"),
            (TIP_EV, "TIP_EV", "the Everything magnifier", "Everything 돋보기"),
            (TIP_ZOOM, "TIP_ZOOM", "double-clicking a pane header", "패널 머리줄 더블클릭"),
            (TIP_NEW_TAB, "TIP_NEW_TAB", "a tab's +", "탭의 +"),
            (TIP_CLOSE_TAB, "TIP_CLOSE_TAB", "the current tab's ×", "지금 탭의 ×"),
            (TIP_LOAD, "TIP_LOAD", "Load", "불러오기"),
        ];
        let mut ids: Vec<usize> = tips.iter().map(|t| t.0).collect();
        ids.sort();
        assert_eq!(ids, (0..TIP_N).collect::<Vec<_>>(), "the table must name each TIP_* (0..TIP_N) once");

        let listed: std::collections::BTreeSet<String> = app_key_rows(KEYS_EN).iter().flatten().flat_map(|k| key_words(&k[k.find(':').unwrap() + 1..])).collect();
        // app code only: a file's tests (and this one) are cut off as in ui_pairs, and // comments are skipped
        let code: Vec<(&str, &str)> = SOURCES
            .iter()
            .map(|&(file, src)| (file, app_code(src)))
            .collect();
        let called = |call: &str| code.iter().any(|(_, src)| src.lines().any(|l| l.split("//").next().unwrap().contains(call)));
        let tip_line = |md: &'static str, start: &str, eg: &str| {
            let l = md.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no line starting {start:?}"));
            l.split(eg).next().unwrap() // the actions, not the example tip after them
        };
        let (md, md_ko) = (tip_line(include_str!("../README.md"), "Shortcut tips:", "(e.g."), tip_line(include_str!("../README.ko.md"), "단축키 팁:", "(예:"));

        let mut bad = Vec::new();
        for (tip, name, en, ko) in tips {
            let key = TIP_KEYS[tip];
            if !key_words(key).first().is_some_and(|k| k == key && listed.contains(k)) {
                bad.push(format!("{name}: its key {key:?} is not in the shortcut list (Ctrl+/)"));
            }
            for call in [format!("mouse_tip({name})"), format!("key_used({name})")] {
                if !called(&call) {
                    bad.push(format!("{name}: no `{call};` in the app code (written as is, one call per tip)"));
                }
            }
            for (doc, file, words) in [(md, "README.md 'Shortcut tips:'", en), (md_ko, "README.ko.md '단축키 팁:'", ko)] {
                if !doc.contains(words) {
                    bad.push(format!("{name}: {file} doesn't name its mouse action {words:?}"));
                }
            }
        }
        assert!(bad.is_empty(), "shortcut tips out of step:\n{}", bad.join("\n"));
    }

    // The clipboard is opened in one place, clip_open (paste.rs): its retries and its "in use by X" note then
    // reach every clipboard action. App code only, cut and with // comments skipped as in key_tips_consistent.
    #[test]
    fn clipboard_opened_once() {
        let mut at = Vec::new();
        for (file, src) in SOURCES {
            for (k, l) in app_code(src).lines().enumerate() {
                if l.split("//").next().unwrap().contains("OpenClipboard(") {
                    at.push(format!("src/{file}:{}", k + 1));
                }
            }
        }
        assert!(at.len() == 1 && at[0].starts_with("src/paste.rs:"), "OpenClipboard( outside clip_open_with: use clip_open instead\n{}", at.join("\n"));
    }

    // A question's buttons say what they do (ask_do, shellx.rs). MB_YESNO is left in its fallback and in
    // ask_restart, asked before the language is known.
    #[test]
    fn yes_no_boxes_only_two() {
        let mut at = Vec::new();
        for (file, src) in SOURCES {
            for (k, l) in app_code(src).lines().enumerate() {
                if l.split("//").next().unwrap().contains("MB_YESNO") {
                    at.push(format!("src/{file}:{}", k + 1));
                }
            }
        }
        let only = |f: &str| at.iter().filter(|a| a.starts_with(f)).count() == 1;
        assert!(at.len() == 2 && only("src/shellx.rs:") && only("src/sessions_ui.rs:"), "MB_YESNO outside ask_do and ask_restart: use ask_do instead\n{}", at.join("\n"));
    }

    // A pane's selection is read as paths in one place, sel_paths (paste.rs, under pane_picked): a command that
    // copied the read could change GetSelection's flag or the display name and act on a different list.
    // `collect_all(` in the app code: its definition and sel_paths' one call, both in paste.rs.
    #[test]
    fn selection_read_once() {
        let mut at = Vec::new();
        for (file, src) in SOURCES {
            for (k, l) in app_code(src).lines().enumerate() {
                if l.split("//").next().unwrap().contains("collect_all(") {
                    at.push(format!("src/{file}:{}", k + 1));
                }
            }
        }
        assert!(at.len() == 2 && at.iter().all(|a| a.starts_with("src/paste.rs:")), "collect_all( outside sel_paths: use pane_picked / sel_paths instead\n{}", at.join("\n"));
    }

    // "The same folder" is decided in one place, same_dir (session.rs). Limit: only a second `fn same_dir(` is
    // seen, not a path compared directly with eq_ignore_ascii_case.
    #[test]
    fn same_dir_defined_once() {
        let mut at = Vec::new();
        for (file, src) in SOURCES {
            for (k, l) in app_code(src).lines().enumerate() {
                if l.split("//").next().unwrap().contains("fn same_dir(") {
                    at.push(format!("src/{file}:{}", k + 1));
                }
            }
        }
        assert!(at.len() == 1 && at[0].starts_with("src/session.rs:"), "fn same_dir( outside session.rs: use session::same_dir instead\n{}", at.join("\n"));
    }

    // "Did the user cancel?" is decided in one place, is_cancel (paste.rs): a copied check that missed one of its
    // two codes would warn of a failure after a cancel. Limit: a check of ERROR_CANCELLED alone isn't seen.
    #[test]
    fn cancel_decided_once() {
        let mut at = Vec::new();
        for (file, src) in SOURCES {
            for (k, l) in app_code(src).lines().enumerate() {
                if l.split("//").next().unwrap().contains("COPYENGINE_E_USER_CANCELLED") {
                    at.push(format!("src/{file}:{}", k + 1));
                }
            }
        }
        assert!(at.len() == 1 && at[0].starts_with("src/paste.rs:"), "COPYENGINE_E_USER_CANCELLED outside is_cancel: use is_cancel instead\n{}", at.join("\n"));
    }

    // A file's app code: everything before its `#[cfg(test)] mod`, so tests (and their sample strings) aren't seen.
    fn app_code(src: &str) -> &str {
        let cut = src.match_indices("\n#[cfg(test)]").map(|(i, _)| i).find(|&i| src[i + 13..].trim_start().starts_with("mod "));
        &src[..cut.unwrap_or(src.len())]
    }

    // Ctrl+Shift+1 … 8: Explorer's numbers, sizes and names; what counts as the view having changed.
    #[test]
    fn view_keys() {
        assert_eq!(VIEW_KEYS.map(|v| (v.0 .0, v.1)), [(1, 256), (1, 96), (1, 48), (2, 16), (3, 16), (4, 16), (6, 48), (8, 32)]);
        assert_eq!((VIEW_KEYS[1].2, VIEW_KEYS[5].2), (["View: Large icons", "보기: 큰 아이콘"], ["View: Details", "보기: 자세히"]));
        assert!(VIEW_KEYS.iter().all(|v| v.2[0].starts_with("View: ") && v.2[1].starts_with("보기: ")));
        assert!(view_took((FVM_ICON, 96), (FVM_ICON, 100)) && view_took((FVM_SMALLICON, 16), (FVM_ICON, 16)));
        assert!(!view_took((FVM_ICON, 96), (FVM_DETAILS, 16)) && !view_took((FVM_SMALLICON, 16), (FVM_ICON, 48)));
    }

    // Every reason a beep now comes with: both languages, one status line, the name in both, and seen by the
    // pair check above (one ("en", "ko") line each in select_pattern.rs).
    #[test]
    fn fail_texts() {
        let seen = ui_pairs(include_str!("select_pattern.rs"));
        for kind in FAILS {
            let (en, ko) = fail_pair(kind);
            assert!(seen.iter().any(|(_, e, k)| e == en && k == ko), "{kind:?} is not one (\"en\", \"ko\") line");
            assert_eq!(en.contains("{name}"), ko.contains("{name}"), "{kind:?}");
            for lang in [false, true] {
                let t = fail_text(kind, "D:\\문서\\Docuemnts", lang);
                assert!(!t.trim().is_empty() && !t.contains(['\n', '\r', '{']), "{kind:?}: {t:?}");
                assert_eq!(t.contains("D:\\문서\\Docuemnts"), en.contains("{name}"), "{kind:?}: {t:?}");
            }
        }
        assert!(FAILS.iter().enumerate().all(|(n, k)| !FAILS[..n].contains(k)), "a kind twice in FAILS");
        assert_eq!(FAILS.map(|k| fail_pair(k).0).iter().collect::<std::collections::BTreeSet<_>>().len(), FAILS.len());
        // a long typed address is cut by characters (Korean ones too), never mid-letter; a pasted line break is dropped
        let long = "가".repeat(200);
        let t = fail_text(Fail::AddrNotFound, &long, true);
        assert!(t.contains(&format!("{}…", "가".repeat(79))) && !t.contains(&"가".repeat(80)), "{t}");
        assert_eq!(fail_text(Fail::AddrCantOpen, " a\r\nb ", false), "Can't open 'a'");
        assert_eq!(fail_text(Fail::DriveCantOpen, "E:", true), "E: 드라이브에 디스크가 없거나 열 수 없음");
    }

    #[test]
    fn file_kinds() {
        for (_, _, spec) in FILE_KINDS {
            assert_eq!(filter_spec(spec), spec);
        }
        assert_eq!(same_type("a.PDF", false).as_deref(), Some("*.PDF"));
        assert_eq!(same_type("x.tar.gz", false).as_deref(), Some("*.gz"));
        for (name, dir) in [("Makefile", false), (".gitignore", false), ("a.", false), ("a.b;c", false), ("photos.2024", true)] {
            assert_eq!(same_type(name, dir), None, "{name}");
        }
        let filt = RECT { left: 100, top: 4, right: 250, bottom: 26 };
        assert_eq!(filter_icon_rect(filt, 24), Some(RECT { right: 124, ..filt }));
        assert_eq!(filter_icon_rect(RECT { right: 110, ..filt }, 24), Some(RECT { right: 110, ..filt }));
        assert_eq!(filter_icon_rect(RECT { right: 100, ..filt }, 24), None);
    }

    // Alt+Num+ / Alt+Num−: what groups with the focused item, and what the status line says.
    #[test]
    fn same_ext_keys() {
        let k = |n: &str| ext_key(n, false);
        assert_eq!((k("IMG_01.JPG"), k("b.jpg"), k("a.tar.gz")), (Some("jpg".into()), Some("jpg".into()), Some("gz".into())));
        // no extension, a leading dot only, a trailing dot: the files with none
        assert_eq!((k("Makefile"), k(".gitignore"), k("a.")), (Some(String::new()), Some(String::new()), Some(String::new())));
        assert_eq!((k("x.[1]"), k("Report.PDF")), (Some("[1]".into()), Some("pdf".into())));
        // a folder's dot is no extension: every folder together; a ZIP is read as a file by the caller
        assert_eq!((ext_key("photos.2024", true), ext_key("a.zip", false)), (None, Some("zip".into())));
        assert_eq!(same_ext_note(false, Some("jpg"), 23, false), "Selected 23 · *.jpg");
        assert_eq!(same_ext_note(true, Some("jpg"), 23, false), "*.jpg 23개 선택");
        assert_eq!(same_ext_note(true, None, 5, true), "폴더 5개 선택 해제");
        assert_eq!(same_ext_note(false, Some(""), 2, true), "Deselected 2 · files with no extension");
        assert_eq!(same_ext_note(true, Some(""), 2, false), "확장명 없는 파일 2개 선택");
        assert_eq!(same_ext_none_note(false, None), "Nothing to deselect · folders");
    }

    // Alt+Num*: which files belong together, and what the status line says.
    #[test]
    fn pair_file_keys() {
        for (path, want) in [
            (r"C:\DCIM\IMG_1.JPG", &[r"c:\dcim\img_1"][..]),
            (r"C:\a.tar.gz", &[r"c:\a.tar"]),
            (r"C:\.gitignore", &[r"c:\.gitignore"]),
            (r"C:\my.dir\Makefile", &[r"c:\my.dir\makefile"]), // the folder's dot is no extension
            (r"C:\IMG.CR3.xmp", &[r"c:\img.cr3", r"c:\img"]),
            (r"C:\movie.ko.srt", &[r"c:\movie.ko", r"c:\movie"]),
            (r"C:\Dr.No.srt", &[r"c:\dr.no"]),
            (r"C:\v1.2.xmp", &[r"c:\v1.2"]),
            (r"C:\.ko.srt", &[r"c:\.ko"]),
        ] {
            assert_eq!(pair_keys(path), want, "{path}");
        }
        let pair = |a: &str, b: &str| pair_keys(a).iter().any(|k| pair_keys(b).contains(k));
        assert!(pair(r"C:\p\IMG_1.jpg", r"c:\P\img_1.CR3.xmp") && pair(r"C:\movie.mkv", r"C:\movie.ko.srt"));
        assert!(pair(r"C:\movie.ko.mkv", r"C:\movie.ko.srt")); // the video has the language in its name too
        assert!(!pair(r"C:\a\IMG_1.jpg", r"C:\b\IMG_1.cr3") && !pair(r"C:\IMG_1.jpg", r"C:\IMG_10.cr3"));
        assert_eq!(pairs_note(true, 28, 58, false), "짝 파일 28개 더 선택 · 모두 58개");
        assert_eq!(pairs_note(false, 28, 58, true), "Added 28 matching files · 58 selected · filter on");
        assert_eq!(pairs_note(false, 1, 2, false), "Added 1 matching file · 2 selected");
        assert_eq!(pairs_none_note(true, true), "더할 짝 파일 없음 (이름이 같고 확장명만 다른 파일) · 필터 적용 중");
    }

    #[test]
    fn held_keys() {
        let (enter, a) = (VK_RETURN.0, VK_A.0);
        assert_eq!(held_key(Some(enter), enter, true), (true, Some(enter))); // its repeat: swallowed
        assert_eq!(held_key(Some(enter), enter, false), (false, None)); // a fresh press: keyup was missed
        assert_eq!(held_key(Some(enter), a, false), (false, Some(enter)));
        assert_eq!(held_key(Some(enter), a, true), (false, Some(enter)));
        assert_eq!(held_key(None, enter, true), (false, None));
    }

    // Alt let go alone or F10 opens the view menu; Alt with any other key, a modifier or a click does not.
    #[test]
    fn menu_keys() {
        let (alt, f10, left, shift, ctrl, hangul) = (VK_MENU.0, VK_F10.0, VK_LEFT.0, VK_SHIFT.0, VK_CONTROL.0, VK_HANGUL.0);
        let none = [false; 4];
        let with_alt = [false, false, true, false];
        // presses in order (key, down, repeat, mods); the last release's verdict
        let run = |keys: &[(u16, bool, bool, [bool; 4])]| {
            let mut armed = None;
            let mut open = false;
            for &(vk, down, repeat, mods) in keys {
                (armed, open) = menu_key_step(armed, down, vk, repeat, mods);
            }
            open
        };
        assert!(run(&[(alt, true, false, with_alt), (alt, false, false, none)])); // Alt alone
        assert!(run(&[(alt, true, false, with_alt), (alt, true, true, with_alt), (alt, true, true, with_alt), (alt, false, false, none)])); // held a while
        assert!(run(&[(f10, true, false, none), (f10, true, true, none), (f10, false, false, none)]));
        // Alt+←, Alt+Space, Alt+1 ... : the other key disarms it
        assert!(!run(&[(alt, true, false, with_alt), (left, true, false, with_alt), (left, false, false, with_alt), (alt, false, false, none)]));
        assert!(!run(&[(alt, true, false, with_alt), (VK_SPACE.0, true, false, with_alt), (alt, false, false, none)]));
        // Alt+Shift (input language), Ctrl+Alt / AltGr (Ctrl comes first), Win+Alt, Ctrl then Alt
        assert!(!run(&[(alt, true, false, with_alt), (shift, true, false, [false, true, true, false]), (shift, false, false, with_alt), (alt, false, false, none)]));
        assert!(!run(&[(ctrl, true, false, [true, false, false, false]), (alt, true, false, [true, false, true, false]), (alt, false, false, [true, false, false, false])]));
        assert!(!run(&[(alt, true, false, [false, false, true, true]), (alt, false, false, none)]));
        // Shift+F10 (context menu), Alt+F10, Ctrl+F10: not the view menu
        assert!(!run(&[(f10, true, false, [false, true, false, false]), (f10, false, false, none)]));
        assert!(!run(&[(f10, true, false, with_alt), (f10, false, false, none)]));
        assert!(!run(&[(f10, true, false, [true, false, false, false]), (f10, false, false, none)]));
        // a key pressed before Alt and let go while Alt is down
        assert!(!run(&[(alt, true, false, with_alt), (left, false, false, with_alt), (alt, false, false, none)]));
        // a Korean keyboard's right Alt is 한/영 (VK_HANGUL), never Alt
        assert!(!run(&[(hangul, true, false, none), (hangul, false, false, none)]));
        // a repeat that comes after a disarm (Ctrl+Alt held, Ctrl let go) does not arm again
        assert_eq!(menu_key_step(None, true, alt, true, with_alt), (None, false));
        // the release of an unarmed Alt (after a click, Alt+Tab: armed was cleared) opens nothing
        assert_eq!(menu_key_step(None, false, alt, false, none), (None, false));
        assert_eq!(menu_key_step(Some(f10), false, alt, false, none), (None, false));
    }

    // Ctrl pressed alone arms the keycaps; its repeats keep them; Shift, Alt (AltGr), Win or any other key drops them.
    #[test]
    fn ctrl_hint_keys() {
        let (ctrl, alt, shift, c, f) = (VK_CONTROL.0, VK_MENU.0, VK_SHIFT.0, VK_C.0, VK_F.0);
        let only = [true, false, false, false];
        // presses in order (key, down, repeat, mods): (armed at the end, did any press start the wait)
        let run = |keys: &[(u16, bool, bool, [bool; 4])]| {
            let (mut armed, mut started) = (false, false);
            for &(vk, down, repeat, mods) in keys {
                let (a, s) = ctrl_hint_step(armed, down, vk, repeat, mods);
                (armed, started) = (a, started || s);
            }
            (armed, started)
        };
        assert_eq!(run(&[(ctrl, true, false, only)]), (true, true));
        assert_eq!(run(&[(ctrl, true, false, only), (ctrl, true, true, only), (ctrl, true, true, only)]), (true, true)); // held
        assert_eq!(ctrl_hint_step(true, true, ctrl, true, only), (true, false)); // a repeat starts no new wait
        assert_eq!(run(&[(VK_LCONTROL.0, true, false, only)]), (true, true));
        // Ctrl+C, Ctrl+Shift+F, AltGr (Ctrl then Alt), Shift then Ctrl, Win+Ctrl, Ctrl let go: never armed after
        assert_eq!(run(&[(ctrl, true, false, only), (c, true, false, only)]), (false, true));
        assert_eq!(run(&[(ctrl, true, false, only), (shift, true, false, [true, true, false, false]), (f, true, false, [true, true, false, false])]).0, false);
        assert_eq!(run(&[(ctrl, true, false, only), (alt, true, false, [true, false, true, false])]).0, false);
        assert_eq!(run(&[(shift, true, false, [false, true, false, false]), (ctrl, true, false, [true, true, false, false])]), (false, false));
        assert_eq!(run(&[(ctrl, true, false, [true, false, false, true])]), (false, false));
        assert_eq!(run(&[(ctrl, true, false, only), (ctrl, false, false, [false; 4])]), (false, true));
        // a key let go that went down before Ctrl, and Ctrl's repeat after that: still disarmed
        assert_eq!(run(&[(ctrl, true, false, only), (c, false, false, only), (ctrl, true, true, only)]), (false, true));
    }

    // Each keycap's key comes from its control's tooltip (both languages), and is one the shortcut list (Ctrl+/) has.
    #[test]
    fn ctrl_hint_tip_keys() {
        assert_eq!(tip_key("View (Alt or F10): hidden files").as_deref(), Some("Alt / F10"));
        assert_eq!(tip_key("보기 (Alt 또는 F10): 숨김 파일").as_deref(), Some("Alt / F10"));
        assert_eq!(tip_key("Add to favourites (filled star: remove)  (Ctrl+Shift+B)").as_deref(), Some("Ctrl+Shift+B"));
        assert_eq!(tip_key("Favourite folders (Ctrl+B, then 1 … 9) · Ctrl+Shift+B: add").as_deref(), Some("Ctrl+B"));
        assert_eq!(tip_key("Light / dark theme (High contrast is on — Windows colours are used)"), None);
        assert_eq!(tip_key("Layout: click = even grid"), None);
        let listed: std::collections::BTreeSet<String> =
            app_key_rows(KEYS_EN).into_iter().flatten().flat_map(|c| c[c.find(':').unwrap() + 1..].split('…').map(|k| k.trim().to_string()).collect::<Vec<_>>()).collect();
        let check = |key: &str| {
            for k in key.split(" / ") {
                assert!(listed.contains(k), "keycap {k:?} is not in the shortcut list (Ctrl+/)");
            }
        };
        let bar: Vec<(i32, Option<String>)> = toolbar_tips().iter().map(|&(id, _, tip)| (id, tip_key(tip))).collect();
        let want = [(ID_TB_LOAD, "Ctrl+O"), (ID_TB_VIEW, "Alt / F10"), (ID_TB_FAV, "Ctrl+B"), (ID_TB_EV, "Ctrl+Shift+F"), (ID_TB_MORE, "Alt+F1")];
        for (id, k) in &bar {
            assert_eq!(k.as_deref(), want.iter().find(|w| w.0 == *id).map(|w| w.1), "toolbar button {id}");
        }
        let pane = ["Alt+←", "Alt+→", "Alt+↑", "Ctrl+M", "Ctrl+Shift+B"];
        for (k, (_, _, (en, ko))) in PANE_TIPS.iter().enumerate() {
            assert_eq!((tip_key(en).as_deref(), tip_key(ko).as_deref()), (Some(pane[k]), Some(pane[k])), "{en}");
        }
        assert_eq!((tip_key(FILTER_TIP.0).as_deref(), tip_key(FILTER_TIP.1).as_deref()), (Some("Ctrl+F"), Some("Ctrl+F")));
        let tree = (VIEW_TOP[0].1.split('\t').nth(1), VIEW_TOP[0].2.split('\t').nth(1));
        assert_eq!(tree, (Some("Ctrl+Shift+E"), Some("Ctrl+Shift+E")));
        for k in want.iter().map(|w| w.1).chain(pane).chain(["Ctrl+F", "Ctrl+Shift+E", "Ctrl+S", "Ctrl+L", "Ctrl+1", "Ctrl+9", "Ctrl+/"]) {
            check(k);
        }
    }

    // Keycaps sit under their controls inside the window; one that would touch another drops a row once, else goes.
    #[test]
    fn ctrl_hint_layout() {
        let r = |l: i32, t: i32, rt: i32, b: i32| RECT { left: l, top: t, right: rt, bottom: b };
        let area = r(0, 0, 400, 300);
        // three 24 px buttons in a row with 36 px caps: the middle one drops a row, the third fits beside the first
        let btn = |x: i32| (r(x, 10, x + 24, 34), 36);
        let got = hint_rects(&[btn(100), btn(124), btn(148)], 16, 2, area);
        assert_eq!(got[0], Some(r(94, 36, 130, 52)));
        assert_eq!(got[1], Some(r(118, 54, 154, 70)));
        assert_eq!(got[2], Some(r(142, 36, 178, 52)));
        // a fourth on top of all of them: both rows taken, so it is left out
        let got = hint_rects(&[btn(100), btn(124), btn(100)], 16, 2, area);
        assert_eq!(got[2], None);
        // kept inside the window at the edges; one under the bottom edge is left out
        let got = hint_rects(&[(r(0, 10, 10, 20), 40), (r(395, 10, 400, 20), 40), (r(100, 290, 120, 295), 30)], 16, 2, area);
        assert_eq!((got[0].map(|c| c.left), got[1].map(|c| c.right), got[2]), (Some(0), Some(400), None));
        // a cap never overlaps or touches another
        let many: Vec<(RECT, i32)> = (0..30).map(|k| (r(k * 13, 10, k * 13 + 24, 34), 30 + k % 3 * 10)).collect();
        let placed: Vec<RECT> = hint_rects(&many, 16, 2, area).into_iter().flatten().collect();
        for (i, a) in placed.iter().enumerate() {
            for b in &placed[i + 1..] {
                assert!(a.right + 2 <= b.left || b.right + 2 <= a.left || a.bottom + 2 <= b.top || b.bottom + 2 <= a.top, "{a:?} {b:?}");
            }
        }
        // the see-through colour is none of the caps' own
        assert_eq!(hint_key_colour(&[0xFFFFFF, 0, 0x202020]), 0xFF00FF);
        assert_eq!(hint_key_colour(&[0xFF00FF, 0x00FF01, 0]), 0x010203);
    }

    #[test]
    fn open_in_menu_pane_labels() {
        assert_eq!(pane_label("Pane", 2, "Sage", r"C:\R&D"), r"Pane &3 (Sage)    C:\R&&D");
        assert_eq!(pane_label("패널", 0, "", "A && B"), "패널 &1    A &&&& B");
        assert_eq!(pane_label("Pane", 8, "", "x"), "Pane &9    x");
        assert_eq!(pane_label("Pane", 9, "", "R&D"), "Pane 10    R&&D"); // 10–16: no digit to give
        for k in 0..MAXP {
            let want = (k < 9).then(|| char::from(b'1' + k as u8));
            assert_eq!(mnemonic(&pane_label("Pane", k, "Rose", "Tom & Jerry")), want, "pane {}", k + 1);
        }
    }

    // Every ⇄ menu item that can show at the top level at the same time: one letter each, none a pane digit,
    // none the first letter of an unmarked item (the grey title, "Pane 10" …), in both languages.
    fn menu_slots() -> [&'static [(&'static str, &'static str)]; 56] {
        [&[M_AGAIN_COPY, M_AGAIN_MOVE], &[M_SWAP], &[M_LOCK], &[M_COPY], &[M_MOVE], &[M_INUSE], &[M_UNBLOCK], &[M_UNPACK], &[M_PACK], &[M_SKEL], &[M_NEWER], &[M_FASTCOPY, M_FASTCOPY_STOP], &[M_KEEP], &[M_HASH, M_HASH_STOP], &[M_ORG], &[M_PHOTO], &[M_RECODE], &[M_MERGE], &[M_TOUCH], &[M_PRINT, M_PRINT_STOP], &[M_SPLIT, M_SPLIT_STOP], &[M_GROUP_N, M_GROUP], &[M_UNGROUP_N, M_UNGROUP], &[M_STAMP_N, M_STAMP], &[M_COPIES], &[M_REPLACE], &[M_LOGIN], &[M_EMPTY, M_EMPTY_STOP], &[M_JUNK, M_JUNK_STOP], &[M_COMPOSE, M_COMPOSE_STOP], &[M_EXTRA, M_EXTRA_STOP], &[M_MOVED, M_MOVED_STOP], &[M_UNDELETE], &[M_UNSYNCED], &[M_CONFLICTS], &[M_FETCH, M_FETCH_STOP], &[M_FREEUP], &[M_CHANGED, M_CHANGED_STOP], &[M_LONGPATH, M_LONGPATH_STOP], &[M_DUPES, M_DUPES_STOP, M_HAVE_STOP, M_SAME_STOP], &[M_OLDVER], &[M_GREP], &[M_USAGE], &[M_LIST_N, M_LIST], &[M_CLIPADD_N, M_CLIPADD], &[M_RESTORE], &[M_PAIRS], &[M_CLIPSEL], &[M_MKLIST], &[M_DIFF], &[M_HAVE], &[M_EXPLORER_SEL, M_EXPLORER], &[M_WT_TABS], &[M_LINK, M_LINK_PLACE], &[M_DOCCMP], &[M_WM_PAIR, M_WM_PANE]]
    }

    // Every ⇄ slot is a row of the shortcut list or left out on purpose (a keyboard row of its own, "Again", WinMerge),
    // never both: a new ⇄ item has to go in one of them. And the rows that stop a job are all in M_STOPS.
    #[test]
    fn send_rows_cover() {
        let [en, ko] = send_rows();
        assert_eq!((en.len(), ko.len(), menu_slots().len()), (SEND_ROWS.len(), SEND_ROWS.len(), SEND_ROWS.len() + SEND_KEYED.len()));
        for slot in menu_slots() {
            // copy, move and "Again" show no count in the list, so theirs are other names with the same letters
            let row = |t: &(&'static str, &'static str)| match *t {
                M_COPY => M_COPY_ANY,
                M_MOVE => M_MOVE_ANY,
                M_AGAIN_COPY => M_AGAIN_ANY,
                t => t,
            };
            let listed = slot.iter().filter(|t| SEND_ROWS.iter().any(|r| r.0 == row(t))).count();
            assert_eq!(listed + slot.iter().filter(|t| SEND_KEYED.contains(&row(t))).count(), 1, "{slot:?}");
            assert_eq!((mnemonic(row(&slot[0]).0), mnemonic(row(&slot[0]).1)), (mnemonic(slot[0].0), mnemonic(slot[0].1)));
            // a user's key ("menu > F") takes every slot's letter, the same one in both languages, typed in either case
            let c = mnemonic(slot[0].0).unwrap();
            assert_eq!(mnemonic(slot[0].1), Some(c), "{slot:?}");
            for typed in [c, c.to_ascii_lowercase()] {
                assert_eq!(own_action(&format!("menu > {typed}")), Some(Some(OwnAct::Menu(c))), "{slot:?}");
            }
            for t in slot {
                let stop = t.0.starts_with("Stop ");
                assert_eq!(M_STOPS.contains(t), stop, "{t:?}");
                for s in [t.0, t.1] {
                    assert_eq!(stop_row(&s.replace("{p}", "37").replace("{n}", "3")), stop, "{s}");
                }
            }
        }
        for r in en.iter().chain(&ko) {
            assert!(matches!(row_run(r), RowRun::Send(c) if c != '\0' && c as usize == r.cmd), "{:?}", r.keys);
            assert!(!r.desc.is_empty() && !r.keys[0].contains(['&', '{', '\t']), "{:?}", r.keys);
        }
    }

    // A ⇄ item asked for from the shortcut list: a row that would stop a job is never picked for the user.
    #[test]
    fn send_row_acts() {
        let act = |grey, sub, stop| want_act(Some(WantRow { grey, sub, stop }));
        assert_eq!(act(false, false, false), WantAct::Pick);
        assert_eq!(act(false, true, false), WantAct::Sub);
        assert_eq!(act(false, false, true), WantAct::Whole);
        for a in [act(true, false, false), act(true, true, false), want_act(None)] {
            assert_eq!(a, WantAct::Cant);
        }
    }

    // The row lit while finding: a ⇄ item named by the words, else the first one as before.
    #[test]
    fn send_rows_lit_first() {
        let (mut en, mut ko) = (key_rows(KEYS_EN), key_rows(KEYS_KO));
        let [send_en, send_ko] = send_rows();
        en[1].extend(send_en);
        ko[1].extend(send_ko);
        let lit = |q: &str| {
            let hit = keys_filter(q, &ko, &en);
            let at = keys_first(q, &hit, &ko, &en);
            assert_eq!(at, keys_first(q, &hit, &en, &ko), "{q}");
            let rows: Vec<&KeyRow> = hit.iter().zip(&en).flat_map(|(h, l)| h.iter().map(|&j| &l[j])).collect();
            (at, row_run(rows[at]))
        };
        let finds = [
            ("중복", M_DUPES), ("duplicate files", M_DUPES), ("체크섬", M_HASH), ("checksum", M_HASH), ("옛 버전", M_OLDVER), ("older versions", M_OLDVER),
            ("최근에 바뀐", M_CHANGED), ("인쇄", M_PRINT),
        ];
        for (q, item) in finds {
            assert_eq!(lit(q).1, RowRun::Send(mnemonic(item.0).unwrap()), "{q}");
        }
        // a shortcut whose description starts by saying it stays first ("duplicate": Ctrl+K, the tab)
        for q in ["", "탭", "복사", "copy", "zip", "duplicate", "북마크", "분할"] {
            assert_eq!(lit(q).0, 0, "{q}");
        }
        // Korean initials narrow the list but don't move the lit row
        assert_eq!(lit("ㅊㅋㅅ").0, 0);
        // the other language short of rows: still found by the shown one, no panic
        let none = [Vec::new(), Vec::new()];
        let hit = keys_filter("중복", &ko, &none);
        let at = keys_first("중복", &hit, &ko, &none) - hit[0].len();
        assert_eq!(row_run(&ko[1][hit[1][at]]), RowRun::Send(mnemonic(M_DUPES.0).unwrap()));
    }

    // X is Explorer's own letter: no other ⇄ item (nor the title, a pane row or a digit) takes it
    #[test]
    fn open_in_menu_explorer_letter() {
        for ko in [false, true] {
            let pick = |t: (&str, &str)| mnemonic(if ko { t.1 } else { t.0 });
            assert_eq!(pick(M_EXPLORER_SEL), Some('X'));
            assert_eq!(pick(M_EXPLORER), Some('X'));
            let others = menu_slots().into_iter().flatten().filter(|t| **t != M_EXPLORER_SEL && **t != M_EXPLORER).filter(|t| pick(**t) == Some('X')).count();
            assert_eq!(others, 0, "ko {ko}");
        }
        assert_eq!(open_in_pick(ID_EXPLORER), OpenPick::Shell);
    }

    #[test]
    fn open_in_menu_letters() {
        for ko in [false, true] {
            let mut seen: Vec<char> = "123456789".chars().collect();
            seen.extend(["Open the selected folder", "Pane"].iter().map(|s| s.chars().next().unwrap()));
            for t in [M_FIT, G_SELECTED, G_FOLDER, G_LISTS, G_OPEN] {
                let s = if ko { t.1 } else { t.0 };
                assert!(!s.contains('&'), "{s}");
                seen.push(s.chars().next().expect("a group title in both languages"));
            }
            for slot in menu_slots() {
                let letters: Vec<_> = slot.iter().map(|t| mnemonic(if ko { t.1 } else { t.0 })).collect();
                let c = letters[0].unwrap_or_else(|| panic!("no letter: {:?}", slot[0]));
                assert!(letters.iter().all(|l| *l == Some(c)), "{slot:?}");
                assert!(!seen.contains(&c), "{c} used twice ({slot:?}, ko {ko})");
                seen.push(c);
                for t in slot {
                    let s = if ko { t.1 } else { t.0 };
                    assert_eq!(s.matches('&').count(), 1, "{s}");
                    // Korean marks it in a tail, "…(&C)", the way Windows menus do for non-Latin text
                    assert!(!ko || s.contains(&format!("(&{c})")), "{s}");
                }
            }
        }
    }

    // "What fits the selection": which items for which files, in what order; each one a ⇄ command with a name in both
    // languages, at most 6, and those that move files last.
    #[test]
    fn fit_rows_by_kind() {
        let here = r"C:\w";
        let fit = |names: &[&str], no_dirs: bool, all_dirs: bool| {
            let picked = Ok(names.iter().map(|n| format!(r"{here}\{n}")).collect());
            fit_rows(&picked, no_dirs, all_dirs, here, 2)
        };
        let files = |names: &[&str]| fit(names, true, false).1;
        let (zip, unpack) = (ID_PACK_TO + 2, ID_UNPACK_TO + 2); // the menu's own pane
        let none = fit_rows(&Err(Pick::Empty), false, false, here, 2);
        let cases = [
            (none.1, vec![ID_USAGE, ID_CHANGED, ID_DUPES, ID_GREP]),
            (files(&["a.JPG", "b.heic"]), vec![ID_PHOTO + 1, ID_PHOTO_PDF, zip, ID_ORG + 1]),
            (files(&["a.ZIP", "b.7z"]), vec![unpack]),
            (files(&["movie.mkv.001"]), vec![ID_JOIN]),
            (files(&["a.csv"]), vec![ID_RECODE, ID_PRINT]),
            (files(&["a.csv", "B.CSV", "c.csv"]), vec![ID_MERGE, ID_RECODE, ID_PRINT]),
            (files(&["a.csv", "b.csv"]), vec![ID_MERGE, ID_RECODE, ID_DOCCMP, ID_PRINT]),
            (files(&["a.csv", "b.srt", "c.txt"]), vec![ID_RECODE, ID_PRINT]), // not one type: nothing to combine
            (files(&["a.hwp", "b.DOCX"]), vec![ID_DOCCMP, ID_DOC_PICS, ID_PRINT]),
            (files(&["a.pdf"]), vec![ID_PRINT]),
            (files(&["a.exe"]), vec![zip]),
            (files(&["a.jpg", "b.zip", "c.docx"]), vec![zip, ID_GROUP, ID_ORG_KIND]),
            (fit(&["sub", "sub2"], false, true).1, vec![zip, ID_UNGROUP]),
            (fit(&["sub", "a.jpg"], false, false).1, vec![zip, ID_GROUP]),
        ];
        let moves = [ID_ORG + 1, ID_ORG_KIND, ID_GROUP, ID_UNGROUP];
        for (got, want) in cases {
            assert_eq!(got, want);
            assert!((1..=6).contains(&got.len()) && got.is_sorted_by_key(|id| moves.contains(id)), "{got:?}");
            for id in got {
                assert_eq!(open_in_pick(id), OpenPick::Shell, "{id}");
                let (en, ko) = fit_name(id).unwrap_or_else(|| panic!("{id}: no name"));
                assert!(!en.contains('&') && !ko.contains('&') && !en.chars().any(hangul) && ko.chars().any(hangul), "{en} / {ko}");
                assert!(!moves.contains(&id) || (en.contains("Move") && ko.contains("옮겨")), "{en} / {ko}");
            }
        }
        // what it goes by: the title's words; a selection that can't be read fits nothing
        assert_eq!((none.0 .1, fit(&["a.jpg"], true, false).0), ("고른 것 없음: 이 폴더", ("Photos: {n}", "사진 {n}개")));
        for why in [Pick::TooMany, Pick::Unreadable] {
            assert!(fit_rows(&Err(why), false, false, here, 2).1.is_empty());
        }
        // its title's number is no command, and never a name
        assert_eq!((open_in_pick(ID_FIT), fit_name(ID_FIT)), (OpenPick::Unknown, None));
    }

    // Every ⇄ menu letter is named in the Ctrl+M row of the shortcut window (both languages) and of both
    // README tables, after "Then one key" / "키 하나로", so a new ⇄ item can't leave its letter undocumented.
    #[test]
    fn open_in_menu_letters_documented() {
        let row = |what: &str, text: &str, start: &str, marker: &str| -> String {
            let line = text.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("{what}: no Ctrl+M row"));
            let (_, tail) = line.split_once(marker).unwrap_or_else(|| panic!("{what}: no {marker:?} in the Ctrl+M row"));
            tail.to_string()
        };
        // an upper-case letter on its own: "S swaps", "S는" count; "SHA-256", "WinMerge", "Ctrl+F7" don't
        let alone = |s: &str, c: char| {
            let v: Vec<char> = s.chars().collect();
            (0..v.len()).any(|i| v[i] == c && !(i > 0 && v[i - 1].is_ascii_alphanumeric()) && !v.get(i + 1).is_some_and(|n| n.is_ascii_alphanumeric()))
        };
        let docs = [
            ("KEYS_EN", row("KEYS_EN", KEYS_EN, "Ctrl+M\t", "Then one key")),
            ("KEYS_KO", row("KEYS_KO", KEYS_KO, "Ctrl+M\t", "키 하나로")),
            ("README.md", row("README.md", include_str!("../README.md"), "| Ctrl+M |", "Then one key")),
            ("README.ko.md", row("README.ko.md", include_str!("../README.ko.md"), "| Ctrl+M |", "키 하나로")),
        ];
        for slot in menu_slots() {
            let c = mnemonic(slot[0].0).unwrap_or_else(|| panic!("no letter: {:?}", slot[0]));
            for (what, tail) in &docs {
                assert!(alone(tail, c), "{what}: the Ctrl+M row doesn't name the ⇄ menu letter {c} ({:?})", slot[0].0);
            }
        }
    }

    #[test]
    fn insert_marks_and_steps() {
        let (sel, focus, show) = (SVSI_SELECT.0 as u32, SVSI_FOCUSED.0 as u32, SVSI_ENSUREVISIBLE.0 as u32);
        // the focused item flips and keeps the focus; the next one takes it and keeps its own selection
        assert_eq!(ins_flags(false, false), (sel | focus, focus | show));
        assert_eq!(ins_flags(false, true), (sel | focus, sel | focus | show));
        assert_eq!(ins_flags(true, false), (focus, focus | show));
        assert_eq!(ins_flags(true, true), (focus, sel | focus | show));
        assert_eq!(SVSI_DESELECT.0, 0); // why the next item's SVSI_SELECT matters
    }

    #[test]
    fn match_box_fits() {
        for dpi in [96, 144, 192] {
            let s = |v: i32| v * dpi / 96;
            for label_w in [0, s(40), s(400)] {
                let g = match_geo(label_w, s(16), dpi);
                assert!(g.w >= s(320) && g.label.right - g.label.left == label_w);
                assert!(g.field.left >= g.label.right && g.field.right - g.field.left >= s(120) && g.field.right < g.w);
                assert!(g.edit.left > g.field.left && g.edit.right < g.field.right);
                assert!(g.edit.top >= g.field.top && g.edit.bottom <= g.field.bottom && g.field.bottom < g.h);
            }
        }
    }

    #[test]
    fn shortcut_layout() {
        for dpi in [96, 192] {
            for dip in [300, 760] {
                let (cw, lh) = (7 * dpi / 96, 16 * dpi / 96);
                let measure = |t: &str, max_w: i32, cap: bool| {
                    let w = t.chars().count() as i32 * cw;
                    if cap {
                        (w, lh)
                    } else {
                        let lines = t.split('\n').map(|l| ((l.chars().count() as i32 * cw + max_w - 1) / max_w).max(1)).sum::<i32>();
                        (w.min(max_w), lines * lh)
                    }
                };
                for (text, stacked) in [KEYS_EN, KEYS_KO].into_iter().flat_map(|t| [(t, false), (t, true)]) {
                    let g = keys_layout(&key_rows(text), dip * dpi / 96, dpi, stacked, &measure);
                    let (pad, gap) = (KEYS_PAD * dpi / 96, 16 * dpi / 96);
                    let mut prev = 0;
                    for r in &g.rows {
                        assert!(r.row.top >= prev, "rows overlap at {dpi} dpi, {dip} dip");
                        for k in &r.keys {
                            // key column: from the padding to a gap before the description, or (stacked) above it
                            let clear = if stacked { k.bottom <= r.desc.top } else { k.right + gap <= r.desc.left };
                            assert!(k.left >= pad && k.right <= dip * dpi / 96 - pad && clear && k.bottom <= r.row.bottom);
                        }
                        let cap_lines = r.keys.iter().map(|k| k.bottom).max().unwrap() - r.row.top;
                        assert!(r.row.bottom - r.row.top >= cap_lines.max(r.desc.bottom - r.desc.top));
                        assert!(r.desc.bottom <= r.row.bottom && r.desc.right <= dip * dpi / 96 - pad);
                        prev = r.row.bottom;
                    }
                    assert!(prev <= g.h && g.titles[1].top > g.titles[0].bottom);
                    // list items: back to back from 0 to the bottom, each holding its row (and a section's title)
                    let bands = keys_bands(&g, dpi);
                    assert_eq!(bands.len(), g.rows.len());
                    let mut end = 0;
                    for (i, (b, r)) in bands.iter().zip(&g.rows).enumerate() {
                        assert!(b.0 == end && b.0 <= r.row.top && r.row.bottom <= b.1, "item {i} at {dpi} dpi, {dip} dip");
                        if i == 0 || g.rows[i - 1].sec != r.sec {
                            assert!(b.0 <= g.titles[r.sec].top);
                        }
                        // a group's title sits in its first row's item, above the row; never the one that overfills it
                        if r.group != RECT::default() {
                            assert!(b.0 <= r.group.top && r.group.bottom <= r.row.top && b.1 - b.0 <= KEYS_ITEM_MAX, "group title of item {i}");
                        }
                        end = b.1;
                    }
                    assert_eq!(end, g.h);
                }
            }
        }
        // what a screen reader hears: one item per drawn row, a section's name before its first
        for text in [KEYS_EN, KEYS_KO] {
            let items = key_items(text, ["Keyboard", "Mouse"]);
            let rows = key_rows(text);
            assert_eq!(items.len(), rows[0].len() + rows[1].len());
            assert_eq!(items[0], format!("Keyboard. {}. Ctrl+Tab / Ctrl+Shift+Tab: {}", rows[0][0].group, rows[0][0].desc));
            assert!(items[1].starts_with("Ctrl+1"));
            assert!(items[rows[0].len()].starts_with("Mouse. "));
            assert!(items.iter().all(|t| !t.contains('\n') && !t.contains('\t')));
        }
        // a mouse line without ": " continues the one above
        assert_eq!(key_items("A\ta\n\nB: b\nmore", ["K", "M"]), ["K. A: a", "M. B: b more"]);
    }

    // The shortcut window's find box: every word, any case, in either language's keys or description.
    #[test]
    fn shortcut_find() {
        let row = |k: &str, d: &str| KeyRow { keys: vec![k.into()], desc: d.into(), group: String::new(), cmd: 0 };
        let (en, ko) = (row("Ctrl+Shift+R", "Batch rename the selected items"), row("Ctrl+Shift+R", "선택한 항목 일괄 이름 바꾸기"));
        for q in ["", "  ", "RENAME", "rename  batch", "이름 바꾸기", "ctrl+shift+r 일괄", "Rename 이름"] {
            assert!(keys_match(q, &en, &ko) && keys_match(q, &ko, &en), "{q:?}");
        }
        for q in ["zip", "rename zip", "이름 압축", "ctrl+shift+q"] {
            assert!(!keys_match(q, &en, &ko), "{q:?}");
        }
        let (en, ko) = (key_rows(KEYS_EN), key_rows(KEYS_KO));
        assert_eq!(keys_filter("", &ko, &en).map(|s| s.len()), [ko[0].len(), ko[1].len()]);
        assert_eq!(keys_filter("qqq zzz", &ko, &en).map(|s| s.len()), [0, 0]);
        // an English word on the Korean list (and a Korean one on the English list) finds the same rows
        let ren = en[0].iter().position(|r| r.keys[0] == "Ctrl+Shift+R").unwrap();
        let hit = keys_filter("RENAME", &ko, &en);
        assert!(hit[0].contains(&ren) && hit == keys_filter("rename", &en, &ko));
        assert!(keys_filter("일괄", &en, &ko)[0].contains(&ren));
        // Korean initials narrow the list too
        let hit = keys_filter("ㅇㄱ ㅇㄹ", &ko, &en);
        assert!(hit[0].contains(&ren) && hit[0].len() < ko[0].len(), "{} rows", hit[0].len());
        // other apps' words: each KEY_WORDS line is exactly one row's (a changed key must be changed there too), in
        // lower case, as the words typed are compared
        for (keys, words) in KEY_WORDS {
            assert_eq!(en.iter().flatten().filter(|r| r.keys.join(", ") == *keys).count(), 1, "KEY_WORDS {keys:?}");
            assert_eq!(*words, words.to_lowercase());
        }
        let finds = [
            ("북마크", "Ctrl+B"), ("bookmark", "Ctrl+B"), ("새로 고침", "F2"), ("새로고침", "F2"), ("refresh", "F2"), ("삭제", "F2"), ("잘라내기", "F2"), ("잘라 내기", "F2"),
            ("분할", "Alt+Shift+-"), ("화면 분할", "Alt+Shift+="), ("unzip", "Alt+F9"), ("압축 풀기", "Alt+F9"), ("환경설정", "Alt"), ("환경 설정", "Alt"),
        ];
        for (q, key) in finds {
            let at = en[0].iter().position(|r| r.keys[0] == key).unwrap(); // F2: Explorer's row, above the rename box's
            assert!(keys_filter(q, &en, &ko)[0].contains(&at) && keys_filter(q, &ko, &en)[0].contains(&at), "{q:?} doesn't find {key}");
        }

        // A filtered list: the key column as for the whole list, an empty section without its title or gap.
        let dpi = 144;
        let s = |v: i32| v * dpi / 96;
        let (cw, lh) = (s(7), s(16));
        let measure = |t: &str, max_w: i32, cap: bool| {
            let w = t.chars().count() as i32 * cw;
            let lines = if cap { 1 } else { t.split('\n').map(|l| ((l.chars().count() as i32 * cw + max_w - 1) / max_w).max(1)).sum::<i32>() };
            (if cap { w } else { w.min(max_w) }, lines * lh)
        };
        let width = s(760);
        let full = keys_layout_in(&en, &en[0], width, dpi, false, &measure);
        let whole = keys_layout(&en, width, dpi, false, &measure);
        assert_eq!((full.h, full.rows.len(), full.titles), (whole.h, whole.rows.len(), whole.titles));
        let pad = s(KEYS_PAD);
        let pick = |a: &[usize], b: &[usize]| [a.iter().map(|&j| en[0][j].clone()).collect(), b.iter().map(|&j| en[1][j].clone()).collect()];
        let first_mouse = full.rows.iter().find(|r| r.sec == 1).unwrap();
        // only mouse rows: no keyboard title above, the description column where it was
        let g = keys_layout_in(&pick(&[], &[0, 1]), &en[0], width, dpi, false, &measure);
        assert_eq!(g.rows.len(), 2);
        assert!(g.rows.iter().all(|r| r.sec == 1) && g.titles[1].top == pad && g.titles[0] == RECT::default());
        assert_eq!((g.rows[0].desc.left, g.rows[0].keys[0].right), (first_mouse.desc.left, first_mouse.keys[0].right));
        assert_eq!(g.h, g.rows[1].row.bottom + pad);
        // one row of each: the mouse title after the usual gap
        let g = keys_layout_in(&pick(&[ren], &[0]), &en[0], width, dpi, false, &measure);
        assert_eq!(g.rows.len(), 2);
        assert_eq!(g.titles[1].top, g.rows[0].row.bottom + s(6) + s(14));
        assert_eq!(g.rows[0].desc.left, full.rows[ren].desc.left);
        let bands = keys_bands(&g, dpi);
        assert_eq!((bands[0].0, bands[1].1, bands[0].1), (0, g.h, bands[1].0));
        // without section titles: the first row starts below its group title (kept, it fits), and its item is
        // shorter by the section title and its gap
        let bare = keys_layout_at(&pick(&[ren], &[0]), &en[0], width, dpi, false, false, &measure);
        assert_eq!(bare.titles, [RECT::default(); 2]);
        assert_eq!(bare.rows[0].row.top, pad + lh + s(4));
        assert_eq!(keys_bands(&bare, dpi)[0].1 + lh + s(6), bands[0].1);
        // nothing left: no rows, no items
        let g = keys_layout_in(&pick(&[], &[]), &en[0], width, dpi, false, &measure);
        assert!(g.rows.is_empty() && keys_bands(&g, dpi).is_empty());
        // the find box sits between the title and the print button, which sits left of ✕; the edit inside the box
        let (field, edit) = keys_find_rects(width, dpi, s(130), lh);
        let (close, print) = (keys_close(width, dpi), keys_print(width, dpi));
        assert!(field.left >= pad + s(130) && field.right < print.left && field.right - field.left >= s(200));
        assert!(print.right < close.left && print.right - print.left == close.right - close.left && print.top == close.top);
        assert!(edit.left > field.left && edit.right < field.right && edit.top >= field.top && edit.bottom <= field.bottom);
        assert!(field.bottom <= keys_head(dpi));
    }

    // The printable sheet (Ctrl+P in the shortcut window): every row and group of the list, escaped, both languages alike.
    #[test]
    fn keys_sheet() {
        let rows = |t: &str| t.matches("<tr><td>").count();
        let mut n = Vec::new();
        for (text, ko) in [(KEYS_EN, false), (KEYS_KO, true)] {
            let r = key_rows(text);
            let h = keys_html(&r, ko, "9.9.9");
            assert!(h.starts_with("<!doctype html>") && h.contains("<meta charset=\"utf-8\">") && h.contains(if ko { "lang=\"ko\"" } else { "lang=\"en\"" }));
            assert!(h.contains("<title>") && h.contains("9.9.9</h1>"));
            assert_eq!(rows(&h), r[0].len() + r[1].len());
            n.push(rows(&h));
            for g in r[0].iter().map(|r| &r.group) {
                assert!(h.contains(&format!("<h2>{}</h2>", g.replace('&', "&amp;"))), "{g}");
            }
            for k in r[0].iter().flat_map(|r| &r.keys) {
                assert!(h.contains(&format!("<kbd>{}</kbd>", k.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"))), "{k}");
            }
            // the real rows' '>' ("View > …") and the mouse section's continued lines
            assert!(h.contains("View &gt; ") || h.contains("보기 &gt; "));
            assert!(!h.contains("View > ") && !h.contains("보기 > "));
            assert!(r[1].iter().any(|r| r.desc.contains('\n')) && h.contains("<br>"));
            assert!(h.contains(if ko { "<h2>마우스·버튼</h2>" } else { "<h2>Mouse &amp; buttons</h2>" }));
        }
        assert_eq!(n[0], n[1]);
        let odd = [vec![KeyRow { keys: vec!["<b>".into()], desc: "a & \"b\"".into(), group: "x<y".into(), cmd: 0 }], vec![]];
        let h = keys_html(&odd, false, "1");
        assert!(h.contains("<h2>x&lt;y</h2>") && h.contains("<kbd>&lt;b&gt;</kbd>") && h.contains("a &amp; &quot;b&quot;") && !h.contains("<b>"));
    }

    // The shortcut window's keyboard rows under topic titles ("# Tabs" lines in KEYS_EN / KEYS_KO).
    #[test]
    fn shortcut_groups() {
        let (en, ko) = (key_rows(KEYS_EN), key_rows(KEYS_KO));
        // each group one run of rows (none comes back further down), named, the same sizes in both languages
        let runs = |rows: &[KeyRow]| {
            let mut v: Vec<(String, usize)> = Vec::new();
            for r in rows {
                match v.last_mut() {
                    Some((g, n)) if *g == r.group => *n += 1,
                    _ => v.push((r.group.clone(), 1)),
                }
            }
            v
        };
        let (re, rk) = (runs(&en[0]), runs(&ko[0]));
        assert_eq!(re.len(), 6);
        assert_eq!(re.iter().map(|r| r.1).collect::<Vec<_>>(), rk.iter().map(|r| r.1).collect::<Vec<_>>());
        for v in [&re, &rk] {
            let mut names: Vec<&str> = v.iter().map(|r| r.0.as_str()).collect();
            names.sort();
            names.dedup();
            assert!(names.len() == v.len() && !names.contains(&""), "{v:?}");
        }
        assert!(en[1].iter().chain(&ko[1]).all(|r| r.group.is_empty()));
        // a "# " line in each language at the same line, the first one before every row, none in the mouse section
        let heads = |t: &str| t.split_once("\n\n").unwrap().0.lines().enumerate().filter(|(_, l)| l.starts_with("# ")).map(|(i, _)| i).collect::<Vec<_>>();
        assert_eq!(heads(KEYS_EN), heads(KEYS_KO));
        assert_eq!((heads(KEYS_EN).len(), heads(KEYS_EN)[0]), (6, 0));
        assert!(!KEYS_EN.split_once("\n\n").unwrap().1.contains("\n# ") && !KEYS_KO.split_once("\n\n").unwrap().1.contains("\n# "));
        // the tab keys together
        let group_of = |k: &str| en[0].iter().find(|r| r.keys[0] == k).unwrap_or_else(|| panic!("no {k} row")).group.as_str();
        for k in ["Ctrl+T", "Ctrl+K", "Ctrl+Shift+T", "Ctrl+PgDn", "Alt+1 … Alt+9", "Ctrl+Shift+PgDn"] {
            assert_eq!(group_of(k), "Tabs", "{k}");
        }
        assert_eq!([group_of("Ctrl+Tab"), group_of("Alt+←"), group_of("Ctrl+F"), group_of("Ctrl+O")], ["Panes and layout", "Going to folders", "Find and preview", "Grids and help"]);
        // a group's first row is never one of the long ones (Ctrl+M, F3, Ctrl+G …): with the title above it, it would
        // be the item a list box can't hold, and the group would lose its title in the full list
        for rows in [&en[0], &ko[0]] {
            for (i, r) in rows.iter().enumerate() {
                if i == 0 || rows[i - 1].group != r.group {
                    assert!(r.desc.chars().count() <= 240, "{:?} opens its group but is long", r.keys);
                }
            }
        }

        let dpi = 96;
        let s = |v: i32| v * dpi / 96;
        let (cw, lh) = (7, 16);
        let measure = |t: &str, max_w: i32, cap: bool| {
            let w = t.chars().count() as i32 * cw;
            let lines = if cap { 1 } else { t.split('\n').map(|l| ((l.chars().count() as i32 * cw + max_w - 1) / max_w).max(1)).sum::<i32>() };
            (if cap { w } else { w.min(max_w) }, lines * lh)
        };
        let width = s(760);
        // the whole list: a title over each group's first row, the first right under the section's title
        let full = keys_layout_in(&en, &en[0], width, dpi, false, &measure);
        for (i, r) in full.rows.iter().enumerate() {
            let starts = r.sec == 0 && (i == 0 || en[0][i - 1].group != en[0][i].group);
            assert_eq!(r.group != RECT::default(), starts, "row {i}");
        }
        assert_eq!(full.rows[0].group.top, full.titles[0].bottom + s(6));
        // a found list: titles only where the rows left change group
        let at = |k: &str| en[0].iter().position(|r| r.keys[0] == k).unwrap();
        let picked: Vec<usize> = ["Ctrl+T", "Ctrl+K", "Ctrl+Shift+C", "Ctrl+E"].iter().map(|k| at(k)).collect();
        let secs = [picked.iter().map(|&j| en[0][j].clone()).collect::<Vec<_>>(), vec![en[1][0].clone()]];
        let g = keys_layout_in(&secs, &en[0], width, dpi, false, &measure);
        let titled: Vec<bool> = g.rows.iter().map(|r| r.group != RECT::default()).collect();
        assert_eq!(titled, [true, false, true, false, false]);
        assert_eq!(g.rows[2].group.top, g.rows[1].row.bottom + s(6) + s(10));
        assert_eq!(g.rows[2].row.top, g.rows[2].group.bottom + s(4));
        // and read out the same way, the section's name before the group's
        let texts = key_texts(KEYS_EN);
        let items = named_items([picked.iter().map(|&j| texts[0][j].clone()).collect(), vec![texts[1][0].clone()]], &secs,["Keyboard", "Mouse"]);
        assert!(items[0].starts_with("Keyboard. Tabs. Ctrl+T / Ctrl+W: ") && items[1].starts_with("Ctrl+K: "), "{items:?}");
        assert!(items[2].starts_with("Files and selection. Ctrl+Shift+C: ") && items[3].starts_with("Ctrl+E: ") && items[4].starts_with("Mouse. "), "{items:?}");
        // a row too long for an item with its group's title above it goes without that one title; the rest keep theirs
        let row = |g: &str, d: String| KeyRow { keys: vec!["K".into()], desc: d, group: g.into(), cmd: 0 };
        let secs = [vec![row("A", "short".into()), row("B", "word ".repeat(400)), row("B", "short".into()), row("C", "short".into())], vec![]];
        let g = keys_layout_in(&secs, &secs[0], width, dpi, false, &measure);
        let titled: Vec<bool> = g.rows.iter().map(|r| r.group != RECT::default()).collect();
        assert_eq!(titled, [true, false, false, true]);
        assert!(g.titles[0] != RECT::default());
        assert_eq!(g.rows[1].row.top, g.rows[0].row.bottom + s(6));
        // Ctrl+↓ / Ctrl+↑: the next group's first row / this group's, or from there the one before
        let marks = [(0, "A"), (0, "A"), (0, "B"), (0, "B"), (1, ""), (1, "")];
        let step = |cur: usize, down: bool| keys_group_step(&marks, cur, down);
        assert_eq!([step(0, true), step(1, true), step(2, true), step(4, true), step(5, true)], [Some(2), Some(2), Some(4), None, None]);
        assert_eq!([step(3, false), step(2, false), step(1, false), step(0, false), step(5, false)], [Some(2), Some(0), Some(0), None, Some(4)]);
        assert_eq!(keys_group_step(&[], 0, true), None);
    }

    #[test]
    fn address_icon() {
        // the square sits inside the pill, left of where crumbs and edit start; none in a narrow pill
        for dpi in [96, 144] {
            let s = |v: i32| v * dpi / 96;
            let addr = |w| RECT { left: 100, top: s(4), right: 100 + w, bottom: s(4) + s(22) };
            assert_eq!(addr_icon(addr(s(90) - 1), dpi), None);
            assert_eq!(crumb_field(addr(s(90) - 1), dpi).left, 100 + s(8)); // as before
            let a = addr(s(90));
            let r = addr_icon(a, dpi).unwrap();
            assert!(r.left > a.left && r.right < a.left + s(26) && r.top >= a.top && r.bottom <= a.bottom, "{dpi}");
            assert_eq!((r.right - r.left, r.bottom - r.top), (s(16), s(16)));
            assert_eq!(crumb_field(a, dpi).left, a.left + s(26));
            // a press on the icon drags the folder out; just off it (or in a narrow pill) it stays a crumb-pill press
            assert!(on_addr_icon(a, dpi, r.left, r.top) && on_addr_icon(a, dpi, r.right - 1, r.bottom - 1), "{dpi}");
            assert!(on_addr_icon(a, dpi, (r.left + r.right) / 2, (r.top + r.bottom) / 2));
            for (x, y) in [(r.left - 1, r.top), (r.right, r.top), (r.left, r.top - 1), (r.left, r.bottom), (crumb_field(a, dpi).left, r.top)] {
                assert!(!on_addr_icon(a, dpi, x, y), "{dpi}: ({x}, {y})");
            }
            let narrow = addr(s(90) - 1);
            assert!(!on_addr_icon(narrow, dpi, narrow.left + s(6), narrow.top + s(8)), "{dpi}");
        }
        // one waiting lookup per pane: a newer one replaces it, its PIDL comes back exactly once
        let mut q = Vec::new();
        let mut freed = Vec::new();
        let c = || vol_key(r"C:\Users");
        for (h, t, pidl) in [(1, 1, 101), (2, 2, 102), (1, 3, 103), (1, 4, 104), (2, 5, 105), (3, 6, 106)] {
            freed.extend(enqueue(&mut q, (h, t, pidl, c())));
        }
        assert_eq!(q, [(1, 4, 104, c()), (2, 5, 105, c()), (3, 6, 106, c())]);
        assert_eq!(freed, [101, 103, 102]);
        // the next lookup skips a volume a left-behind worker hangs on, keeping the order of the rest
        let nas = vol_key(r"\\NAS\share\docs");
        let shell: Vol = None;
        let mut w: Vec<IconReq> = vec![(1, 1, 11, nas.clone()), (2, 2, 12, c()), (3, 3, 13, shell.clone()), (4, 4, 14, vol_key(r"d:\x"))];
        assert_eq!(next_icon(&w, |_| false), Some(0));
        assert_eq!(next_icon(&w, |v| *v == nas), Some(1));
        assert_eq!(next_icon(&w, |v| *v == nas || *v == c()), Some(2));
        assert_eq!(next_icon(&w, |_| true), None); // all held up: the worker sleeps, not spins
        assert_eq!(next_icon(&[], |_| false), None);
        // a fresh worker is for the first lookup neither held up nor on the volume being looked up now: a second
        // folder of the hung share never stands in front of the live drives after it
        assert_eq!(icon_want(&w, |_| false, |v| *v == nas), Some(c()));
        assert_eq!(icon_want(&w, |v| *v == c(), |v| *v == nas), Some(None)); // a shell place counts too
        assert_eq!(icon_want(&w, |_| false, |_| false), Some(nas.clone()));
        assert_eq!(icon_want(&w, |v| *v == nas, |_| true), None);
        assert_eq!(icon_want(&[], |_| false, |_| false), None);
        // a skipped lookup stays queued (its PIDL with it) and a newer one for that pane still replaces it
        let k = next_icon(&w, |v| *v == nas).unwrap();
        assert_eq!(w.remove(k).2, 12);
        assert_eq!(enqueue(&mut w, (1, 5, 15, c())), Some(11));
        assert_eq!(w.iter().map(|r| r.2).collect::<Vec<_>>(), [13, 14, 15]);
        for k in 0..100 {
            freed.extend(enqueue(&mut q, (k % MAXP as isize, 10 + k as u32, 1000 + k as usize, c())));
        }
        assert!(q.len() <= MAXP);
        // a closed pane's waiting lookup is taken out; nothing for a pane without one
        let before = q.len();
        assert_eq!(unqueue(&mut q, 5), Some(1085));
        assert_eq!((unqueue(&mut q, 5), q.len()), (None, before - 1));
        // every PIDL handed in is either still queued or came back, never both, never twice
        let mut all: Vec<usize> = freed.iter().copied().chain([1085]).chain(q.iter().map(|r| r.2)).collect();
        let n = all.len();
        all.sort();
        all.dedup();
        assert_eq!((n, all.len()), (106, 106));
        // results: only the pane's current lookup counts
        assert_eq!(take_icon(6, 5, 3), None); // an older folder's, arriving late
        assert_eq!(take_icon(0, 0, 3), None); // nothing asked yet (or the clone failed: the icon stays -1)
        assert_eq!(take_icon(7, 5, 3), None); // a closed pane's, sent to a new one with the same HWND value
        assert_eq!(take_icon(6, 6, 3), Some(3));
        assert_eq!(take_icon(6, 6, -1), Some(-1)); // lookup failed: no icon
        // tickets skip 0 when they wrap
        let t = AtomicU32::new(u32::MAX);
        assert_eq!((next_ticket(&t), next_ticket(&t)), (u32::MAX, 1));
    }

    #[test]
    fn window_fits_work_area() {
        let r = |left, top, right, bottom| RECT { left, top, right, bottom };
        let work = r(0, 0, 1024, 728);
        let inside = r(100, 50, 900, 650);
        assert_eq!(fit(inside, work), inside);
        // the 1400×900 default on a 1024×768 screen
        assert_eq!(fit(r(26, 26, 1426, 926), work), work);
        // spilling right and down: same size, slid back in
        assert_eq!(fit(r(500, 400, 1300, 1000), work), r(224, 128, 1024, 728));
        // a secondary monitor left of the primary
        let left_mon = r(-1920, 0, 0, 1040);
        assert_eq!(fit(r(-2100, -50, -1300, 550), left_mon), r(-1920, 0, -1120, 600));
        assert_eq!(fit(r(-300, 100, 500, 700), left_mon), r(-800, 100, 0, 700));
        // taskbar on top or on the left: a saved rect that fits comes back unchanged, so it never creeps
        let mon = r(0, 0, 1920, 1080);
        for work in [r(0, 40, 1920, 1080), r(60, 0, 1920, 1080)] {
            for saved in [r(0, 0, 800, 600), r(100, 100, 900, 700), r(1060, 400, 1860, 1000), r(1120, 440, 1920, 1040)] {
                if saved.right + work.left <= work.right && saved.bottom + work.top <= work.bottom {
                    assert_eq!(fit_saved(saved, mon, work, 0), saved);
                }
            }
            // too big or off screen: in screen coordinates the result lies inside rcWork
            for saved in [r(-300, -200, 3000, 2000), r(1500, 900, 2300, 1500)] {
                let f = fit_saved(saved, mon, work, 0);
                let (dx, dy) = (work.left - mon.left, work.top - mon.top);
                assert_eq!(fit(r(f.left + dx, f.top + dy, f.right + dx, f.bottom + dy), work), r(f.left + dx, f.top + dy, f.right + dx, f.bottom + dy));
            }
        }
        assert_eq!(fit_saved(r(1500, 900, 2300, 1500), mon, r(0, 40, 1920, 1080), 0), r(1120, 440, 1920, 1040));
        // snapped left half / bottom-right quarter on a 1920x1040 work area: the 7 px invisible border past the left,
        // right and bottom edges stays within an 8 px slack, so the rect comes back unchanged
        let work = r(0, 0, 1920, 1040);
        for snapped in [r(-7, 0, 967, 1047), r(953, 520, 1927, 1047)] {
            assert_eq!(fit_saved(snapped, mon, work, 8), snapped);
            assert_ne!(fit_saved(snapped, mon, work, 0), snapped);
        }
        // no slack on top, and 200 px off screen still comes back in (#78)
        assert_eq!(fit_saved(r(100, -7, 900, 600), mon, work, 8), r(100, 0, 900, 607));
        assert_eq!(fit_saved(r(1500, 900, 2300, 1500), mon, work, 8), r(1128, 448, 1928, 1048));
        // taskbar on top: the same snapped rect in workspace coordinates also stays
        assert_eq!(fit_saved(r(-7, 0, 967, 1047), mon, r(0, 40, 1920, 1080), 8), r(-7, 0, 967, 1047));
    }

    #[test]
    fn snapped_rect_in_workspace_coordinates() {
        let r = |left, top, right, bottom| RECT { left, top, right, bottom };
        let mon = r(0, 0, 1920, 1080);
        // taskbar at the bottom: workspace and screen coordinates agree
        assert_eq!(placed_rect(r(-7, 0, 967, 1047), mon, r(0, 0, 1920, 1040)), r(-7, 0, 967, 1047));
        // taskbar on top / on the left: shifted back by its thickness, as rcNormalPosition is
        assert_eq!(placed_rect(r(-7, 40, 967, 1087), mon, r(0, 40, 1920, 1080)), r(-7, 0, 967, 1047));
        assert_eq!(placed_rect(r(53, 0, 1027, 1047), mon, r(60, 0, 1920, 1040)), r(-7, 0, 967, 1047));
        // a floating window: its rcNormalPosition, so nothing is remembered (arranged stays None)
        assert_eq!(placed_rect(r(100, 140, 900, 740), mon, r(0, 40, 1920, 1080)), r(100, 100, 900, 700));
        // a monitor left of the primary, snapped to its left half, and back at startup with the slack
        let (left, left_work) = (r(-1920, 0, 0, 1080), r(-1920, 0, 0, 1040));
        let p = placed_rect(r(-1927, 0, -953, 1047), left, left_work);
        assert_eq!(p, r(-1927, 0, -953, 1047));
        assert_eq!(fit_saved(p, left, left_work, 8), p);
    }

    #[test]
    fn session_card_hits() {
        for dpi in [96, 144] {
            let g = load_geo(5, dpi);
            for (k, (card, thumb, del)) in g.cards.iter().enumerate() {
                assert_eq!(del.right - del.left, 20 * dpi / 96);
                assert!(del.right == thumb.right && del.top == thumb.top && card.left < del.left);
                // ✕ wins over the card around it; the rest of the card loads
                for (x, y) in [(del.left, del.top), (del.right - 1, del.bottom - 1)] {
                    assert_eq!(load_hit(&g, x, y), Some(LOAD_DEL + k));
                }
                for (x, y) in [(del.left - 1, del.top), (del.left, del.bottom), (card.left, card.bottom - 1), (thumb.left + 1, thumb.top + 1)] {
                    assert_eq!(load_hit(&g, x, y), Some(k));
                }
            }
            assert_eq!(load_hit(&g, g.save_as.left + 1, g.save_as.top + 1), Some(LOAD_SAVE_AS));
            assert_eq!(load_hit(&g, g.folder.right - 1, g.folder.top + 1), Some(LOAD_FOLDER));
        }
    }

    // The Load popup stays inside the button's work area: below as before, above when below is short.
    #[test]
    fn load_popup_place() {
        let r = |left, top, right, bottom| RECT { left, top, right, bottom };
        let (work, top_btn, low_btn) = (r(0, 0, 1536, 816), r(10, 40, 90, 70), r(10, 470, 90, 500));
        // a maximized window: where it always opened, (button left, button bottom + gap)
        assert_eq!(load_place(top_btn, work, 579, 578, 7, None), (r(10, 77, 589, 655), false));
        // no monitor info (no limit): the same
        let big = r(i32::MIN / 4, i32::MIN / 4, i32::MAX / 4, i32::MAX / 4);
        assert_eq!(load_place(low_btn, big, 579, 578, 7, None), (r(10, 507, 589, 1085), false));
        // snapped to the bottom quarter: above the button; too tall even there, so against the work area's top
        assert_eq!(load_place(low_btn, work, 579, 400, 7, None), (r(10, 63, 589, 463), true));
        assert_eq!(load_place(low_btn, work, 579, 578, 7, None), (r(10, 0, 589, 578), true));
        // opened above, then fewer cards: stays above with its bottom by the button (below would fit now)
        assert_eq!(load_place(low_btn, work, 579, 150, 7, Some(true)), (r(10, 313, 589, 463), true));
        // opened below, then taller: slides up to stay on screen
        assert_eq!(load_place(low_btn, work, 579, 578, 7, Some(false)), (r(10, 238, 589, 816), false));
        // snapped to the right half: against the right edge
        assert_eq!(load_place(r(1300, 40, 1360, 70), r(683, 0, 1366, 728), 579, 578, 7, None), (r(787, 77, 1366, 655), false));
        // a monitor left of and above the primary
        let neg = r(-1920, -1080, 0, -40);
        assert_eq!(load_place(r(-1910, -1050, -1850, -1020), neg, 579, 578, 7, None), (r(-1910, -1013, -1331, -435), false));
        // bigger than the work area: shrunk to it, never past it
        assert_eq!(load_place(top_btn, r(0, 0, 800, 600), 900, 700, 7, None), (r(0, 0, 800, 600), false));
    }

    // Ctrl+O's pick moves over the cards as load_geo lays them out (three to a row), then down to the links.
    #[test]
    fn session_card_keys() {
        let (s, f) = (LOAD_SAVE_AS, LOAD_FOLDER);
        // 7 cards: rows 0 1 2 / 3 4 5 / 6
        let step = |cur: Option<usize>, vk| load_step(cur, 7, vk);
        assert_eq!(step(Some(2), VK_RIGHT), Some(3)); // on into the next row
        assert_eq!(step(Some(3), VK_LEFT), Some(2));
        assert_eq!(step(Some(0), VK_LEFT), Some(0));
        assert_eq!(step(Some(6), VK_RIGHT), Some(6));
        assert_eq!(step(Some(1), VK_DOWN), Some(4));
        assert_eq!(step(Some(5), VK_DOWN), Some(6)); // nothing right below: the last card
        assert_eq!(step(Some(6), VK_DOWN), Some(s)); // under the last row: the links
        assert_eq!(step(Some(4), VK_UP), Some(1));
        assert_eq!(step(Some(1), VK_UP), Some(1));
        assert_eq!(step(Some(s), VK_RIGHT), Some(f));
        assert_eq!(step(Some(f), VK_LEFT), Some(s));
        assert_eq!(step(Some(s), VK_UP), Some(6));
        assert_eq!(step(Some(f), VK_UP), Some(6));
        assert_eq!(step(Some(f), VK_DOWN), Some(f));
        assert_eq!((step(Some(4), VK_HOME), step(Some(4), VK_END)), (Some(0), Some(6)));
        assert_eq!((step(None, VK_DOWN), step(None, VK_END)), (Some(0), Some(6))); // nothing picked yet
        assert_eq!(step(Some(8), VK_LEFT), Some(0)); // a card that's gone
        assert_eq!(step(Some(1), VK_F2), None); // not a key that moves
        // 3 cards: the third column's ↓ is the folder link, and back
        assert_eq!(load_step(Some(2), 3, VK_DOWN), Some(f));
        assert_eq!(load_step(Some(1), 3, VK_DOWN), Some(s));
        assert_eq!(load_step(Some(f), 3, VK_UP), Some(2));
        // no cards: only the links
        assert_eq!(load_step(None, 0, VK_DOWN), Some(s));
        assert_eq!(load_step(Some(s), 0, VK_UP), Some(s));
        assert_eq!(load_step(Some(s), 0, VK_RIGHT), Some(f));
        // opened with Ctrl+O: the session you're in, else the first card, else "+ Save as new"
        assert_eq!((load_first_pick(Some(4), 7), load_first_pick(None, 7), load_first_pick(Some(9), 7), load_first_pick(None, 0)), (4, 0, 0, s));
    }

    #[test]
    fn session_card_preview() {
        let within = |a: &RECT, b: &RECT| a.left >= b.left && a.top >= b.top && a.right <= b.right && a.bottom <= b.bottom;
        let apart = |a: &RECT, b: &RECT| a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top;
        for h in [vec![1], vec![2, 2], vec![1, 3], vec![4, 4, 4, 4], vec![3, 1, 2]] {
            let mut s = Session::default();
            s.set_heights(h.clone());
            s.tints[0] = 3;
            for dpi in [96, 120, 144, 192] {
                let k = |v: i32| v * dpi / 96;
                let thumb = load_geo(1, dpi).cards[0].1;
                let g = thumb_geo(thumb, &s, dpi);
                assert_eq!(g.len(), s.panes(), "{h:?} {dpi}");
                // margin clear of the "session you're in" frame; dpi-scaled gaps, kept in slot order
                let edge = RECT { left: thumb.left + k(2), top: thumb.top + k(2), right: thumb.right - k(2), bottom: thumb.bottom - k(2) };
                for (i, p) in g.iter().enumerate() {
                    assert!(within(&p.plate, &edge), "{h:?} {dpi} {i}");
                    for q in &g[i + 1..] {
                        assert!(apart(&p.plate, &q.plate), "{h:?} {dpi} {i}");
                    }
                    for part in [p.head, p.band, p.name].into_iter().flatten() {
                        assert!(within(&part, &p.plate) && part.bottom > part.top, "{h:?} {dpi} {i}");
                    }
                    // a name wherever there was one before (over 24 × 12, now scaled); the header gives way to it
                    let (w, ht) = (p.plate.right - p.plate.left, p.plate.bottom - p.plate.top);
                    assert_eq!(p.name.is_some(), w > k(24) && ht > k(12), "{h:?} {dpi} {i}");
                    if let (Some(hd), Some(n)) = (p.head, p.name) {
                        assert!(n.top >= hd.bottom && n.bottom - n.top > k(12));
                    }
                    assert_eq!(p.band.is_some(), i == 0, "{h:?} {dpi} {i}");
                }
                let (mut cols, mut i) = (Vec::new(), 0);
                for &n in &h {
                    cols.push(g[i].plate.left);
                    for r in 1..n {
                        assert_eq!(g[i + r].plate.top - g[i + r - 1].plate.bottom, k(2));
                        assert_eq!(g[i + r].plate.left, g[i].plate.left);
                    }
                    i += n;
                }
                assert!(cols.windows(2).all(|c| c[0] < c[1]));
                // two-row columns have room for a header; four rows keep the names instead
                if h == [2, 2] {
                    assert!(g.iter().all(|p| p.head.is_some() && p.name.is_some()), "{dpi}");
                }
                if h == [4, 4, 4, 4] {
                    assert!(g.iter().all(|p| p.head.is_none() && p.name.is_some()), "{dpi}");
                    // the colour band alone doesn't cut into the name's rows
                    assert_eq!(g[0].name.map(|n| n.top), Some(g[0].plate.top), "{dpi}");
                }
            }
        }
        // a tiny preview: nothing spills, no header taller than its pane
        let mut s = Session::default();
        s.set_heights(vec![4, 4, 4, 4]);
        s.tints = vec![1; MAXP];
        for (w, ht) in [(0, 0), (5, 5), (20, 12), (40, 30)] {
            let r = RECT { left: 10, top: 10, right: 10 + w, bottom: 10 + ht };
            for p in thumb_geo(r, &s, 96) {
                for part in [p.head, p.band, p.name].into_iter().flatten() {
                    assert!(within(&part, &p.plate) && part.bottom > part.top && part.right > part.left, "{w} {ht}");
                }
            }
        }
    }

    #[test]
    fn click_targets() {
        let apart = |a: &RECT, b: &RECT| a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top;
        let mid = |r: &RECT| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        // splitters: tree shown, one pane on the left, three stacked on the right
        let h = [1, 3];
        let mk = |zoom| {
            let (top, bot, gx) = (34, 576, 256);
            let ys = h.iter().map(|&n| cells(top, bot - top, &vec![1.0 / n as f64; n], 8)).collect();
            Geo { w: 1000, h: 600, top, bot, pad: 8, gap: 8, side: 240, tree: true, gx, xs: cells(gx, 1000 - 8 - gx, &[0.5, 0.5], 8), ys, zoom }
        };
        let g = mk(false);
        let (c0, c1) = (g.xs[0].1, g.xs[1].0);
        assert_eq!(hit(&g, 250, 100), Some(Hit::Side));
        assert_eq!((hit(&g, c0, 100), hit(&g, c1 - 1, 100)), (Some(Hit::Col(0)), Some(Hit::Col(0))));
        assert_eq!((hit(&g, c0 - 1, 100), hit(&g, c1, 100)), (None, None));
        for y in [g.top - 1, g.bot] {
            assert_eq!((hit(&g, 250, y), hit(&g, c0, y)), (None, None));
        }
        // the gap between two stacked panes is that column's row splitter, and nothing in the other column
        for i in 1..3 {
            let (a, b) = (cell_rect(&g, &h, i), cell_rect(&g, &h, i + 1));
            assert!(a.bottom < b.top);
            for y in a.bottom..b.top {
                assert_eq!(hit(&g, a.left + 5, y), Some(Hit::Row(1, i - 1)));
                assert_eq!(hit(&g, g.xs[0].0 + 5, y), None);
            }
        }
        // a click inside a pane never grabs a splitter
        for i in 0..4 {
            let r = cell_rect(&g, &h, i);
            for x in (r.left..r.right).step_by(7).chain([r.right - 1]) {
                for y in (r.top..r.bottom).step_by(7).chain([r.bottom - 1]) {
                    assert_eq!(hit(&g, x, y), None, "pane {i} at {x},{y}");
                }
            }
        }
        let z = mk(true);
        assert_eq!((hit(&z, 250, 100), hit(&z, c0, 100), hit(&z, g.xs[1].0 + 5, g.ys[1][0].1)), (Some(Hit::Side), None, None));

        // favourites: the ✕ is the row's right s(32), rows tile without overlap, the frame is nobody's
        for dpi in [96, 144] {
            let s32 = 32 * dpi / 96;
            for n in [0, 1, 5] {
                let g = fav_geo(n, 0, i32::MAX, dpi);
                assert_eq!((g.rows.len(), g.first, g.n, g.bar), (n, 0, n, None));
                // empty: the "no favourites" line and the import row under it, inside the frame; else no import row
                if n == 0 {
                    let r = g.import.unwrap();
                    assert_eq!(g.h, fav_geo(2, 0, i32::MAX, dpi).h);
                    assert_eq!((r, fav_hit(&g, r.left + 1, r.top + 1)), (fav_geo(2, 0, i32::MAX, dpi).rows[1].0, None));
                } else {
                    assert_eq!(g.import, None);
                }
                // a limit the list fits in changes nothing
                let fit = fav_geo(n, 0, g.h, dpi);
                assert_eq!((fit.h, fit.rows.len(), fit.bar), (g.h, n, None));
                assert_eq!((fav_hit(&g, 0, 0), fav_hit(&g, g.w - 1, g.h / 2), fav_hit(&g, g.w / 2, g.h - 1)), (None, None, None));
                for (k, (row, x)) in g.rows.iter().enumerate() {
                    assert!(row.left > 0 && row.right < g.w && row.top > 0 && row.bottom < g.h);
                    assert_eq!((x.right - x.left, x.right, x.top, x.bottom), (s32, row.right, row.top, row.bottom));
                    for (px, py) in [(row.right - 1, row.top), (row.right - s32, row.bottom - 1)] {
                        assert_eq!(fav_hit(&g, px, py), Some((k, true)));
                    }
                    for (px, py) in [(row.right - s32 - 1, row.top), (row.left, row.bottom - 1)] {
                        assert_eq!(fav_hit(&g, px, py), Some((k, false)));
                    }
                    assert_eq!(fav_hit(&g, row.left, row.bottom), (k + 1 < n).then_some((k + 1, false)));
                    assert!(g.rows[k + 1..].iter().all(|(o, _)| apart(row, o)));
                }
            }
        }

        // session cards: centres load, gaps between cards don't, the two links stay clear of every card
        for dpi in [96, 144] {
            for n in [0, 3, 4, LOAD_MAX] {
                let g = load_geo(n, dpi);
                let mut all: Vec<RECT> = g.cards.iter().map(|c| c.0).collect();
                all.extend([g.save_as, g.folder]);
                for (k, r) in all.iter().enumerate() {
                    assert!(r.left >= 0 && r.top >= 0 && r.right <= g.w && r.bottom <= g.h);
                    assert!(all[k + 1..].iter().all(|o| apart(r, o)));
                }
                for (k, (card, ..)) in g.cards.iter().enumerate() {
                    let (x, y) = mid(card);
                    assert_eq!(load_hit(&g, x, y), Some(k));
                    if let Some((next, ..)) = g.cards.get(k + 1).filter(|_| k % 3 < 2) {
                        assert_eq!(load_hit(&g, (card.right + next.left) / 2, y), None);
                    }
                    if let Some((below, ..)) = g.cards.get(k + 3) {
                        assert_eq!(load_hit(&g, x, (card.bottom + below.top) / 2), None);
                    }
                }
                let ((sx, sy), (fx, fy)) = (mid(&g.save_as), mid(&g.folder));
                assert_eq!((load_hit(&g, sx, sy), load_hit(&g, fx, fy)), (Some(LOAD_SAVE_AS), Some(LOAD_FOLDER)));
            }
        }

        // layout picker: every cell answers to itself, a gap goes to the cell left / above, outside only when dragging
        for dpi in [96, 144] {
            let g = pick_geo(dpi);
            let end = g.pad + 4 * g.cell + 3 * g.gap;
            for r in 0..4 {
                for c in 0..4 {
                    let cell = pick_cell(&g, r, c);
                    let (x, y) = mid(&cell);
                    for clamp in [false, true] {
                        assert_eq!(pick_at(&g, x, y, clamp), Some((r, c)));
                    }
                    if c < 3 {
                        assert_eq!(pick_at(&g, cell.right + g.gap - 1, y, false), Some((r, c)));
                    }
                    if r < 3 {
                        assert_eq!(pick_at(&g, x, cell.bottom + g.gap - 1, false), Some((r, c)));
                    }
                }
            }
            let y = mid(&pick_cell(&g, 1, 0)).1;
            assert_eq!((pick_at(&g, g.pad - 1, y, false), pick_at(&g, end, y, false), pick_at(&g, g.pad, end, false)), (None, None, None));
            assert_eq!((pick_at(&g, -50, y, true), pick_at(&g, g.w + 50, y, true)), (Some((1, 0)), Some((1, 3))));
            assert_eq!((pick_at(&g, -50, -50, true), pick_at(&g, g.pad, g.h + 50, true)), (Some((0, 0)), Some((3, 0))));
            for (i, p) in g.presets.iter().enumerate() {
                assert!(p.top >= g.label.bottom && p.left >= 0 && p.right <= g.w && p.bottom <= g.h);
                assert!(g.presets[i + 1..].iter().all(|o| apart(p, o)));
            }
        }

        // header drop: LINK, else COPY, never MOVE (the shell would delete the source folder)
        let (n, c, m, l) = (DROPEFFECT_NONE, DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_LINK);
        assert_eq!(drop_pick(m), n);
        assert_eq!(drop_pick(DROPEFFECT(c.0 | m.0)), c);
        assert_eq!(drop_pick(DROPEFFECT(l.0 | c.0 | m.0)), l);
        assert_eq!(drop_pick(n), n);
        for bits in 0..8u32 {
            for extra in [0, DROPEFFECT_SCROLL.0] {
                assert_eq!(drop_pick(DROPEFFECT(bits | extra)).0 & m.0, 0);
            }
        }
    }

    #[test]
    fn session_names() {
        assert_eq!(session_stem_ok("  my work "), Some("my work".into()));
        for ok in ["v1.2", "CONSOLE", "COM10", "lpt", "세션"] {
            assert_eq!(session_stem_ok(ok).as_deref(), Some(ok));
        }
        for bad in ["", "   ", "a/b", r"a\b", "a:b", "a*", "a?", "a\"b", "a<b", "a>b", "a|b", "a\tb", "x.", "CON", "con", "Aux ", "nul.x", "PRN", "COM1", "lpt9"] {
            assert_eq!(session_stem_ok(bad), None, "{bad:?}");
        }
    }

    // Every place that names a file or folder turns away the same Windows device names, and lets look-alikes through.
    #[test]
    fn reserved_names_one_table() {
        let t = SYSTEMTIME { wYear: 2026, wMonth: 10, wDay: 21, wHour: 15, wMinute: 30, wSecond: 2, ..Default::default() };
        let (nf, dated) = ("New folder", "Clipboard text 2026-10-21 153002.txt");
        let device_msg = name_problem("CON");
        let reserved = ["CON", "con", "Aux ", "nul.txt", "COM1", "lpt9.log", "COM¹", "LPT³.txt", "CONIN$", "CONOUT$", "con .x"];
        let allowed = ["COM0", "COM10", "LPT10", "CONSOLE", "conx", "cone.txt", "세션"];
        for (name, bad) in reserved.iter().map(|n| (*n, true)).chain(allowed.iter().map(|n| (*n, false))) {
            assert_eq!(rename_rules::reserved_name(name), bad, "reserved_name {name:?}");
            assert_eq!(rename_rules::invalid(name).is_some(), bad, "invalid {name:?}");
            assert_eq!(text_name(false, name, &t, 1) == dated, bad, "text_name {name:?}");
            assert_eq!(session_stem_ok(name).is_none(), bad, "session_stem_ok {name:?}");
            assert_eq!(name_problem(name).is_some(), bad, "name_problem {name:?}");
            assert_eq!(group_base(&[name], nf) == nf, bad, "group_base {name:?}");
            // the reason itself only where no trailing space or dot comes first
            if bad && !name.ends_with([' ', '.']) {
                assert_eq!(rename_rules::invalid(name), Some(rename_rules::Status::Reserved), "{name:?}");
                assert_eq!(name_problem(name), device_msg, "{name:?}");
            }
        }
        // DEL, what a plain edit types on Ctrl+Backspace, is no name character either
        assert!(rename_rules::invalid("a\u{7F}b").is_some() && name_problem("a\u{7F}b").is_some());
    }

    // Ctrl+Backspace in an edit: the word before the caret, a path's last folder, separators first
    #[test]
    fn word_back_table() {
        for (text, caret, want) in [
            ("", 0, 0),
            ("abc", 0, 0),
            ("   ", 3, 0),
            (r"C:\Users\Public\", 16, 9),
            (r"C:\Users\Public", 15, 9),
            ("*.pdf", 5, 2),
            ("report final", 12, 7),
            ("report final", 6, 0),
            ("보고서 최종", 6, 4),
            ("a.-_ ;b", 6, 0),
            ("x..\\", 4, 0),
            ("a 😀😀", 6, 2),
        ] {
            let t: Vec<u16> = text.encode_utf16().collect();
            assert_eq!(panes::word_back(&t, caret), want, "{text:?} at {caret}");
        }
    }

    #[test]
    fn session_link_after_delete_or_rename() {
        assert_eq!(file_after_delete("A", "A", true, true), Some(String::new())); // the next Ctrl+S asks for a name
        assert_eq!(file_after_delete("A", "B", true, true), None); // B opened while A's delete was confirmed: B stays
        assert_eq!(file_after_delete("A", "B", true, false), None);
        assert_eq!(file_after_delete("A", "A", true, false), None); // cancelled
        assert_eq!(file_after_delete("A", "A", false, true), None); // another session deleted
        assert_eq!(file_after_rename("A", "A", true, "N"), Some("N".into()));
        assert_eq!(file_after_rename("A", "B", true, "N"), None);
        assert_eq!(file_after_rename("A", "A", false, "N"), None);
        assert_eq!(file_after_rename("", "", false, "N"), None);
    }

    #[test]
    fn session_rename_never_replaces() {
        let d = std::env::temp_dir().join(format!("grids-rename-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap();
        std::fs::write(d.join("a.grids"), "A").unwrap();
        std::fs::write(d.join("b.grids"), "B").unwrap();
        assert!(rename_session(&d.join("a.grids"), "b").is_err());
        assert_eq!((read("a.grids"), read("b.grids")), ("A".into(), "B".into()));
        // case only
        assert_eq!(rename_session(&d.join("a.grids"), "A").unwrap(), d.join("A.grids"));
        let names = || std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert!(names().contains(&"A.grids".into()) && !names().contains(&"a.grids".into()));
        assert_eq!(read("A.grids"), "A");
        assert_eq!(rename_session(&d.join("A.grids"), "A").unwrap(), d.join("A.grids"));
        // sessions from before the rename keep .qdr
        std::fs::write(d.join("old.qdr"), "Q").unwrap();
        assert_eq!(rename_session(&d.join("old.qdr"), "new").unwrap(), d.join("new.qdr"));
        assert!(!d.join("old.qdr").exists());
        assert_eq!(read("new.qdr"), "Q");
        _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn swap_slots_and_order() {
        let mut s = Session { paths: ["A", "B", "C", "D"].iter().map(|p| p.to_string()).chain(vec![String::new(); MAXP - 4]).collect(), ..Default::default() };
        (s.views[0], s.cols[0], s.tints[0], s.active) = ((4, 16), "x".into(), 2, 0);
        let mut t = s.clone();
        t.swap_slots(0, 2);
        assert_eq!((&t.paths[..4], t.views[2], t.cols[2].as_str(), t.tints[2], t.active), (&["C", "B", "A", "D"].map(String::from)[..], (4, 16), "x", 2, 2));
        t.swap_slots(1, 1);
        assert_eq!(t.paths[1], "B");
        assert_eq!(t.active, 2);
        // the order goes through grids.ini; anything but a full permutation of the slots is dropped
        let mut cur = s.clone();
        swap_in(&mut cur, None, 0, 2);
        assert_eq!(cur.order[..4], [2, 1, 0, 3]);
        assert_eq!(Session::parse(&cur.to_ini()).order, cur.order);
        let ord = |v: &str| Session::parse(&format!("order={v}\n")).order;
        let ok = (0..MAXP).rev().map(|k| k.to_string()).collect::<Vec<_>>().join(",");
        assert_eq!(ord(&ok).len(), MAXP);
        for bad in ["0,0,2,3,4,5,6,7,8,9,10,11,12,13,14,15", "0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,16", "1,0,2,3", "", "x"] {
            assert!(ord(bad).is_empty(), "{bad}");
        }
        assert!(!s.to_ini().contains("order="));
        // never in a session file, and a loaded one starts as saved
        assert!(!cur.snapshot().contains("order="));
        let mut l = cur.clone();
        l.take_layout(&s);
        assert!(l.order.is_empty());
        // swapping back is no move at all
        swap_in(&mut cur, None, 2, 0);
        assert!(cur.order.is_empty() && cur.paths == s.paths);
        // a layout change's permutation moves the same things; done twice, nothing moved
        let mut perm: [usize; MAXP] = std::array::from_fn(|k| k);
        perm.swap(0, 2);
        let (mut a, mut b) = (s.clone(), s.clone());
        swap_in(&mut a, None, 0, 2);
        permute_in(&mut b, None, &perm);
        assert_eq!(a, b);
        permute_in(&mut b, None, &perm);
        assert_eq!(b, s);
    }

    #[test]
    fn swap_dot_survives_restart() {
        // a session file in the temp folder, and one that has been deleted
        let dir = std::env::temp_dir().join(format!("grids-swap-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let gone = dir.join("gone.grids");
        std::fs::write(&gone, "cols=2,2\n").unwrap();
        std::fs::remove_file(&gone).unwrap();
        // what check_dirty does each tick: fill the baseline's unknown columns, then compare
        let tick = |cur: &Session, base: &mut Session| {
            for i in 0..cur.panes() {
                if base.cols[i].is_empty() {
                    base.cols[i] = cur.cols[i].clone();
                }
            }
            session_dirty(cur, Some(base))
        };
        for differ in [false, true] {
            let mut s = Session { paths: ["A", "B", "C", "D"].iter().map(|p| p.to_string()).chain(vec![String::new(); MAXP - 4]).collect(), ..Default::default() };
            s.views = vec![(4, 16); MAXP];
            s.cols = vec!["c".into(); MAXP];
            if differ {
                (s.views[0], s.cols[0], s.tints[0]) = ((1, 48), "x".into(), 3);
                (s.views[2], s.cols[2]) = ((6, 96), "y".into());
            }
            let file = dir.join("s.grids");
            std::fs::write(&file, s.snapshot()).unwrap();
            for path in [file.clone(), PathBuf::new(), gone.clone()] {
                let mut cur = Session { file: path.to_string_lossy().into_owned(), ..s.clone() };
                let mut base = cur.clone();
                assert!(!tick(&cur, &mut base));
                swap_in(&mut cur, Some(&mut base), 0, 2);
                assert!(!layout_differs(&cur, &base) && tick(&cur, &mut base));
                // restart: grids.ini back in, the baseline from the session file (if there is one) in this order
                let mut cur = Session::parse(&cur.to_ini());
                let mut base = startup_base(&cur, std::fs::read_to_string(&cur.file).ok().as_deref());
                assert!(!layout_differs(&cur, &base), "{differ} {path:?}");
                assert!(tick(&cur, &mut base) && tick(&cur, &mut base), "{differ} {path:?}");
                let mut kept = (cur.clone(), base.clone());
                swap_in(&mut cur, Some(&mut base), 2, 0);
                assert!(!tick(&cur, &mut base) && !tick(&cur, &mut base), "{differ} {path:?}");
                assert_eq!(cur.paths, s.paths);
                // a save: the file has them where they are now
                kept.0.order.clear();
                kept.1 = kept.0.clone();
                assert!(!tick(&kept.0, &mut kept.1));
            }
        }
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tabs_model() {
        let mut s = Session::default();
        s.paths[0] = r"C:\a".into();
        assert_eq!(s.tab_list(0), vec![r"C:\a"]);
        assert_eq!(s.close_tab(0, 0), None); // the last tab stays
        s.add_tab(0);
        assert_eq!((s.tab_list(0).len(), s.tab[0]), (2, 1));
        s.paths[0] = r"C:\b".into(); // the new tab browsed on
        assert_eq!(s.tab_list(0), vec![r"C:\a", r"C:\b"]);
        assert_eq!(s.pick_tab(0, 0).as_deref(), Some(r"C:\a"));
        assert_eq!(s.pick_tab(0, 0), None); // already current
        s.paths[0] = r"C:\a".into();
        s.add_tab(0); // a, a, b: a copy right after the current one
        assert_eq!((s.tab_list(0), s.tab[0]), (vec![r"C:\a".to_string(), r"C:\a".into(), r"C:\b".into()], 1));
        assert_eq!(s.close_tab(0, 2), None); // another tab: no browsing
        assert_eq!(s.tab[0], 1);
        assert_eq!(s.close_tab(0, 1).as_deref(), Some(r"C:\a")); // the current one: its neighbour is browsed to
        assert!(s.tabs[0].is_empty() && s.tab[0] == 0);

        // closing the current tab moves right, or left at the end
        s.tabs[0] = vec!["x".into(), "y".into(), "z".into()];
        s.tab[0] = 1;
        s.paths[0] = "y".into();
        assert_eq!(s.close_tab(0, 1).as_deref(), Some("z"));
        assert_eq!(s.tab[0], 1);
        s.paths[0] = "z".into();
        assert_eq!(s.close_tab(0, 1).as_deref(), Some("x"));
        assert!(s.tabs[0].is_empty());
        // a tab before the current one shifts it left
        s.tabs[0] = vec!["x".into(), "y".into(), "z".into()];
        (s.tab[0], s.paths[0]) = (2, "z".into());
        assert_eq!((s.close_tab(0, 0), s.tab[0]), (None, 1));

        // duplicate: a copy right after the tab, made current; browsing only when it was another tab
        let mut s = Session::default();
        s.paths[0] = "a".into();
        assert_eq!(s.dup_tab(0, 0), None); // a single tab: same folder
        assert_eq!((s.tab_list(0), s.tab[0]), (vec!["a".to_string(), "a".into()], 1));
        s.tabs[0] = vec!["x".into(), "y".into(), "z".into()];
        (s.tab[0], s.paths[0]) = (2, "z".into());
        assert_eq!(s.dup_tab(0, 0).as_deref(), Some("x"));
        assert_eq!((s.tab_list(0).len(), s.tab[0]), (4, 1));
        assert_eq!(s.tabs[0], vec!["x", "x", "y", "z"]);
        assert_eq!(s.dup_tab(0, 9), None); // no such tab
        assert_eq!(s.tab[0], 1);
    }

    // Closing the current tab when its neighbours may not open: where to go, in tab numbers from before the close
    #[test]
    fn tabs_close_to_another() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for (k, n, want) in [(2, 5, vec![3, 1, 4, 0]), (0, 4, vec![1, 2, 3]), (3, 4, vec![2, 1, 0]), (0, 2, vec![1]), (1, 2, vec![0]), (0, 1, vec![])] {
            assert_eq!(close_order(k, n), want, "{k} of {n}");
        }
        let four = || {
            let mut s = Session::default();
            (s.tabs[0], s.tab[0], s.paths[0]) = (v(&["a", "b", "c", "d"]), 1, "b".into());
            s
        };
        for (next, to, cur) in [(0, "a", 0), (2, "c", 1), (3, "d", 2)] {
            let mut s = four();
            assert_eq!(s.close_tab_to(0, 1, next).as_deref(), Some(to));
            assert_eq!((s.tabs[0].clone(), s.tab[0]), (v(&["a", "c", "d"]), cur));
        }
        // itself, or no such tab: nothing changes
        for (k, next) in [(1, 1), (1, 4), (4, 0)] {
            let mut s = four();
            assert_eq!(s.close_tab_to(0, k, next), None);
            assert_eq!((s.tabs[0].clone(), s.tab[0]), (v(&["a", "b", "c", "d"]), 1));
        }
        // two tabs: one left, no list
        let mut s = Session::default();
        (s.tabs[0], s.tab[0], s.paths[0]) = (v(&["a", "b"]), 1, "b".into());
        assert_eq!(s.close_tab_to(0, 1, 0).as_deref(), Some("a"));
        assert!(s.tabs[0].is_empty() && s.tab[0] == 0);

        // which one opens: (a server that doesn't answer, folders that don't open) → the tab, and what was asked about
        let tabs = v(&[r"C:\a", r"\\nas\s\1", r"C:\cur", r"\\NAS\s\2", r"E:\x"]);
        let run = |off: &str, shut: &[usize]| {
            let mut asked = Vec::new();
            let ask = |p: &str| {
                asked.push(p.to_string());
                if !off.is_empty() && p.to_lowercase().starts_with(off) { Look::Later } else { Look::Now }
            };
            let got = first_open(&close_order(2, 5), &tabs, ask, |n| !shut.contains(&n));
            (got, asked)
        };
        assert_eq!(run("", &[]), (Some(3), v(&[r"\\NAS\s\2"])));
        assert_eq!(run("", &[3]), (Some(1), v(&[r"\\NAS\s\2", r"\\nas\s\1"]))); // the share answers: its other tab is tried
        assert_eq!(run(r"\\nas", &[]), (Some(4), v(&[r"\\NAS\s\2", r"E:\x"]))); // it doesn't: asked once
        assert_eq!(run(r"\\nas", &[4]).0, Some(0));
        assert_eq!(run(r"\\nas", &[4, 0]).0, None);
    }

    // Ctrl+Shift+T: a closed tab back at its place (or after the current one), made current
    #[test]
    fn tabs_reopen() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // closed from the middle, back at the same place; the current tab's stale entry takes the folder on display
        let mut s = Session::default();
        s.tabs[0] = v(&["x", "old", "z"]);
        (s.tab[0], s.paths[0]) = (1, "y".into());
        assert_eq!(s.reopen_tab(0, Some(1), "q").as_deref(), Some("q"));
        assert_eq!((s.tabs[0].clone(), s.tab[0]), (v(&["x", "q", "y", "z"]), 1));
        // at the end (k == len) is a place; past it: right after the current one
        let mut s = Session::default();
        s.tabs[0] = v(&["x", "y"]);
        (s.tab[0], s.paths[0]) = (0, "x".into());
        assert_eq!(s.reopen_tab(0, Some(2), "q").as_deref(), Some("q"));
        assert_eq!((s.tabs[0].clone(), s.tab[0]), (v(&["x", "y", "q"]), 2));
        s.paths[0] = "q".into();
        assert_eq!(s.reopen_tab(0, Some(9), "r").as_deref(), Some("r"));
        assert_eq!((s.tabs[0].clone(), s.tab[0]), (v(&["x", "y", "q", "r"]), 3));
        // one tab (none saved, a stale tab number): the reopened one after it; the same folder: nothing to browse
        let mut s = Session::default();
        (s.paths[0], s.tab[0]) = (r"C:\a".into(), 5);
        assert_eq!(s.reopen_tab(0, None, r"c:\A"), None);
        assert_eq!((s.tabs[0].clone(), s.tab[0]), (v(&[r"C:\a", r"c:\A"]), 1));
        let mut s = Session::default();
        s.paths[0] = "a".into();
        assert_eq!(s.reopen_tab(0, Some(0), "b").as_deref(), Some("b"));
        assert_eq!((s.tabs[0].clone(), s.tab[0]), (v(&["b", "a"]), 0));

        // the list keeps the newest CLOSED_TABS_MAX, newest last
        let mut list = Vec::new();
        for n in 0..CLOSED_TABS_MAX + 5 {
            note_closed(&mut list, closed_tab(n));
        }
        assert_eq!(list.len(), CLOSED_TABS_MAX);
        assert_eq!((&list[0], list.last()), (&closed_tab(5), Some(&closed_tab(CLOSED_TABS_MAX + 4))));
    }

    fn closed_tab(n: usize) -> Closed {
        Closed::Tab(ClosedTab { pane: n % 4, at: n, path: format!("p{n}") })
    }

    // Ctrl+Shift+T's list with panes in it: one limit for both, the last closed first, only panes with tabs off
    #[test]
    fn closed_tabs_and_panes() {
        let pane = |n: usize| {
            let spot = PaneSpot { col: 0, row: n, whole: false, share: 0.5 };
            Closed::Pane(ClosedPane { path: format!("q{n}"), tabs: vec!["a".into(), "old".into()], tab: 1, view: (4, 16), cols: String::new(), tint: 2, spot })
        };
        let make = |n: usize| if n % 2 == 0 { pane(n) } else { closed_tab(n) };
        let mut list = Vec::new();
        assert_eq!((last_closed(&list, true), last_closed(&list, false)), (None, None));
        (0..CLOSED_TABS_MAX + 3).for_each(|n| note_closed(&mut list, make(n)));
        let left = 3..CLOSED_TABS_MAX + 3;
        assert_eq!(list, left.clone().map(make).collect::<Vec<_>>());
        let drain = |list: &mut Vec<Closed>, tabs: bool| {
            let mut got = Vec::new();
            while let Some(k) = last_closed(list, tabs) {
                got.push(list.remove(k));
            }
            got
        };
        assert_eq!(drain(&mut list.clone(), true), left.clone().rev().map(make).collect::<Vec<_>>());
        // tabs off: the closed tabs stay, in their order
        assert_eq!(drain(&mut list, false), left.clone().rev().filter(|n| n % 2 == 0).map(pane).collect::<Vec<_>>());
        assert_eq!(list, left.filter(|n| n % 2 == 1).map(closed_tab).collect::<Vec<_>>());
        // a renamed folder reaches a tab's path, and a pane's folder and all its tabs; only a tab has a pane number
        let (mut p, mut t) = (pane(0), closed_tab(6));
        assert_eq!((p.paths_mut().len(), t.paths_mut().len()), (3, 1));
        assert_eq!((p.pane_mut(), t.pane_mut()), (None, Some(&mut 2)));
    }

    // Ctrl+Enter / Ctrl+Shift+Enter: folders as tabs right after the current one
    #[test]
    fn tabs_open_from_list() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // one tab (none saved, a stale tab number): it stays current and keeps its folder
        let mut s = Session::default();
        (s.paths[0], s.tab[0]) = ("a".into(), 5);
        assert_eq!(s.open_tabs(0, &v(&["p", "q"]), false), None);
        assert_eq!((s.tabs[0].clone(), s.tab[0], s.paths[0].as_str()), (v(&["a", "p", "q"]), 0, "a"));
        // a middle tab: in order after it; its stale entry takes the folder on display
        s.tabs[0] = v(&["x", "old", "z"]);
        (s.tab[0], s.paths[0]) = (1, "y".into());
        assert_eq!(s.open_tabs(0, &v(&["p", "q"]), false), None);
        assert_eq!((s.tabs[0].clone(), s.tab[0]), (v(&["x", "y", "p", "q", "z"]), 1));
        // the last tab, switching: the first new one is current and browsed to; the display waits for on_nav
        s.tabs[0] = v(&["x", "y"]);
        s.tab[0] = 1;
        assert_eq!(s.open_tabs(0, &v(&["p"]), true).as_deref(), Some("p"));
        assert_eq!((s.tabs[0].clone(), s.tab[0], s.paths[0].as_str()), (v(&["x", "y", "p"]), 2, "y"));
        // nothing to open: nothing changes
        assert_eq!(s.open_tabs(0, &[], true), None);
        assert_eq!((s.tabs[0].len(), s.tab[0]), (3, 2));
        // at most OPEN_TABS_MAX at a time
        let mut s = Session::default();
        s.paths[0] = "a".into();
        let many: Vec<String> = (0..20).map(|k| format!("d{k}")).collect();
        s.open_tabs(0, &many, false);
        assert_eq!(s.tab_list(0).len(), 1 + OPEN_TABS_MAX);
        assert_eq!(s.tabs[0][1..], many[..OPEN_TABS_MAX]);
        // a path a tab can't keep
        assert!(tab_path_ok(r"C:\Users\Public") && tab_path_ok("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"));
        for bad in ["", r"C:\a|b", "C:\\a\nb", "C:\\a\rb"] {
            assert!(!tab_path_ok(bad), "{bad:?}");
        }
        assert_eq!(opened_tabs_note(1, false), "Opened 1 tab · Ctrl+PgDn to go there");
        assert_eq!(opened_tabs_note(3, false), "Opened 3 tabs · Ctrl+PgDn to go there");
        assert_eq!(opened_tabs_note(3, true), "탭 3개를 열었습니다 · Ctrl+PgDn으로 이동");
    }

    // Alt+Shift+1 … 9 (send_tab): open_tabs in the other pane, then close_tab here; a pane's only tab stays
    #[test]
    fn tab_sent_to_pane() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut s = Session::default();
        (s.tabs[0], s.tab[0], s.paths[0]) = (v(&["a", "b", "c"]), 1, "b".into());
        (s.tabs[2], s.tab[2], s.paths[2]) = (v(&["x", "y"]), 0, "x".into());
        let path = s.tab_list(0)[1].clone();
        // right after pane 2's current tab, made current
        assert_eq!(s.open_tabs(2, std::slice::from_ref(&path), true).as_deref(), Some("b"));
        assert_eq!((s.tabs[2].clone(), s.tab[2]), (v(&["x", "b", "y"]), 1));
        // out of pane 0: its right neighbour is browsed to
        assert_eq!(s.close_tab(0, 1).as_deref(), Some("c"));
        assert_eq!((s.tabs[0].clone(), s.tab[0]), (v(&["a", "c"]), 1));
        // one tab: send_tab doesn't close it (close_tab wouldn't either), pane 0 is as it was
        let mut s = Session::default();
        s.paths[0] = "a".into();
        let only = s.tab_list(0);
        s.open_tabs(1, &only, true);
        assert_eq!((s.tab_list(0), s.tab[0]), (v(&["a"]), 0));
        assert_eq!(s.close_tab(0, 0), None);
        assert_eq!((s.tab_list(1).len(), s.tab[1]), (2, 1));
    }

    // Folders from other apps (View > Open folders from other apps in a new tab): a burst's later ones go in at a
    // place, the current tab staying; the first start's open as new tabs of the active pane, the saved panes kept.
    #[test]
    fn tabs_from_other_apps() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut s = Session::default();
        s.tabs[0] = v(&["x", "old", "z"]);
        (s.tab[0], s.paths[0]) = (1, "y".into());
        assert!(s.put_tab(0, 2, "p"));
        assert_eq!((s.tabs[0].clone(), s.tab[0], s.paths[0].as_str()), (v(&["x", "y", "p", "z"]), 1, "y"));
        // past the end: at the end; before the current one: the current one moves along
        assert!(s.put_tab(0, 99, "q") && s.put_tab(0, 0, "w"));
        assert_eq!((s.tabs[0].clone(), s.tab[0]), (v(&["w", "x", "y", "p", "z", "q"]), 2));
        assert!(!s.put_tab(0, 1, r"C:\a|b"));
        assert_eq!(s.tabs[0].len(), 6);
        // the first start: new tabs after the active pane's current one, the first current and on display
        let mut s = Session::default();
        s.set_heights(vec![2, 2]);
        (s.active, s.paths[1], s.paths[2]) = (2, r"D:\saved".into(), r"E:\saved".into());
        let args = v(&[FOLDER_FLAG, r"F:\a", r"F:\a|b", r"F:\c"]);
        assert_eq!(startup_tabs(&mut s, &args), Some((2, 3)));
        assert_eq!((s.tabs[2].clone(), s.tab[2], s.paths[2].as_str()), (v(&[r"E:\saved", r"F:\a", r"F:\c"]), 1, r"F:\a"));
        assert_eq!((s.active, s.paths[1].as_str(), s.panes()), (2, r"D:\saved", 4));
        // a first folder already saved in a pane or a tab: that pane and tab, the rest new tabs behind it (no copy)
        let mut s = Session::default();
        s.set_heights(vec![2, 2]);
        (s.active, s.paths[1]) = (2, r"D:\saved".into());
        (s.tabs[3], s.tab[3], s.paths[3]) = (v(&[r"G:\x", r"F:\a\", r"G:\z"]), 0, r"G:\x".into());
        assert_eq!(startup_tabs(&mut s, &v(&[FOLDER_FLAG, r"f:\A", r"F:\c"])), Some((1, 3)));
        assert_eq!((s.active, s.tab[3], s.paths[3].as_str()), (3, 1, r"F:\a\"));
        assert_eq!(s.tabs[3], v(&[r"G:\x", r"F:\a\", r"F:\c", r"G:\z"]));
        // the pane showing it, a single tab: only made active, nothing else changes
        let mut s = Session::default();
        s.set_heights(vec![2, 2]);
        s.paths[1] = r"D:\saved".into();
        let mut want = s.clone();
        want.active = 1;
        assert_eq!(startup_tabs(&mut s, &v(&[FOLDER_FLAG, r"d:\saved\"])), Some((0, 1)));
        assert_eq!(s, want);
        // tabs off, the switch off, not a folder hand-over or nothing a tab can keep: startup_args as before
        for (tabs_on, ext_tab, args) in [(false, true, args.clone()), (true, false, args.clone()), (true, true, v(&[r"F:\a"])), (true, true, v(&[FOLDER_FLAG, "a|b"]))] {
            let mut s = Session { tabs_on, ext_tab, ..Session::default() };
            let before = s.clone();
            assert_eq!(startup_tabs(&mut s, &args), None);
            assert_eq!(s, before);
        }
    }

    // A folder picked in the favourites list or a folder menu: Ctrl behind, Ctrl+Shift in front, as the list's
    // Ctrl+Enter; a Ctrl down since the list came up (Ctrl+B still held) or tabs off: here, as a plain pick.
    #[test]
    fn tab_intents() {
        use Open::*;
        // (ctrl, shift, ctrl since open, tabs on) → how
        for (ctrl, shift, since, tabs, want) in [
            (false, false, false, true, Here),
            (false, true, false, true, Here),
            (true, false, false, true, Behind),
            (true, true, false, true, Front),
            (true, false, true, true, Here),
            (true, true, true, true, Here),
            (true, false, false, false, Here),
            (true, true, false, false, Here),
            (false, false, true, false, Here),
        ] {
            assert_eq!(tab_intent(ctrl, shift, since, tabs), want, "{ctrl} {shift} {since} {tabs}");
        }
    }

    #[test]
    fn tabs_move() {
        // one tab: nothing to move, nothing indexed
        let mut s = Session::default();
        s.paths[0] = "a".into();
        assert!(!s.move_tab(0, 0, 1) && !s.move_tab(0, 0, -1));
        assert!(s.tabs[0].is_empty());
        // x y z, y current (its entry stale: the pane is still showing "Y" while a switch is on its way)
        s.tabs[0] = vec!["x".into(), "stale".into(), "z".into()];
        (s.tab[0], s.paths[0]) = (1, "Y".into());
        assert!(s.move_tab(0, 1, 1)); // the current one goes right
        assert_eq!((s.tabs[0].clone(), s.tab[0]), (vec!["x".to_string(), "z".into(), "stale".into()], 2));
        assert_eq!(s.tab_list(0), vec!["x", "z", "Y"]); // paths[0] stays in the current tab, no other one gets it
        assert!(!s.move_tab(0, 2, 1)); // past the end: no wrap
        assert!(s.move_tab(0, 1, 1)); // its neighbour moves onto it: the current one steps back
        assert_eq!((s.tab_list(0), s.tab[0]), (vec!["x".to_string(), "Y".into(), "z".into()], 1));
        assert!(!s.move_tab(0, 0, -1)); // before the first: nothing (no usize underflow)
        assert!(s.move_tab(0, 0, 1)); // a tab other than the current one
        assert_eq!((s.tab_list(0), s.tab[0]), (vec!["Y".to_string(), "x".into(), "z".into()], 0));
        assert!(s.move_tab(0, 2, -1)); // the last one left; the current one stays put
        assert_eq!((s.tab_list(0), s.tab[0]), (vec!["Y".to_string(), "z".into(), "x".into()], 0));
        assert!(!s.move_tab(0, 9, -1) && !s.move_tab(0, 1, 0)); // no such tab, no step
        assert_eq!(s.paths[0], "Y"); // no browsing
        // the new order is what the session saves
        s.paths[0] = r"C:\a".into();
        s.tabs[0] = vec![r"C:\a".into(), r"D:\b".into(), r"E:\c".into()];
        s.tab[0] = 0;
        assert!(s.move_tab(0, 0, 1));
        assert!(s.to_ini().contains("b0=1|D:\\b|C:\\a|E:\\c\n"), "{}", s.to_ini());
    }

    #[test]
    fn tabs_ini() {
        let mut s = Session::default();
        s.tabs_on = true;
        (s.paths[2], s.tabs[2], s.tab[2]) = (r"D:\now".into(), vec![r"C:\a".into(), "old".into(), "::{x}".into()], 1);
        let t = s.to_ini();
        assert!(t.contains("tabs=1\n") && t.contains("b2=1|C:\\a|D:\\now|::{x}\n"), "{t}");
        let back = Session::parse(&t);
        assert!(back.tabs_on);
        assert_eq!((back.tab_list(2), back.tab[2]), (vec![r"C:\a".to_string(), r"D:\now".into(), "::{x}".into()], 1));
        // one tab, a bad index, an older ini: no tabs
        assert!(Session::parse("p0=C:\\a\nb0=0|C:\\a\nb1=9|x|y\n").tabs[0].is_empty());
        assert_eq!(Session::parse("b1=9|x|y\n").tab[1], 1);
        assert!(!Session::parse("side=300\n").tabs_on);
        // a new install (no grids.ini) starts with the strips on; a saved tabs=0 stays off
        assert!(Session::default().tabs_on);
        assert!(!Session::parse("tabs=0\n").tabs_on && Session::parse("tabs=1\n").tabs_on);
        assert!(!Session::parse(&Session { tabs_on: false, ..Session::default() }.to_ini()).tabs_on);
        // tabs move with their pane
        let mut m = back.clone();
        m.swap_slots(2, 0);
        assert_eq!((m.tabs[0].len(), m.tab[0], m.tabs[2].len()), (3, 1, 0));
        let mut l = Session::default();
        l.take_layout(&back);
        assert_eq!(l.tabs[2].len(), 3);
    }

    #[test]
    fn tab_strip() {
        let strip = RECT { left: 2, top: 30, right: 402, bottom: 56 };
        let (tabs, plus) = tab_rects(strip, &[400, 400], 96); // long names: s(170) at most
        assert_eq!((tabs[0].left, tabs[0].right - tabs[0].left, tabs[1].right, plus.left, plus.right), (6, 170, 346, 346, 370));
        let (tabs, plus) = tab_rects(strip, &[100, 20], 96); // as wide as wanted, the narrowest keeping icon and ×
        assert_eq!((tabs[0].right - tabs[0].left, tabs[1].left, tabs[1].right - tabs[1].left, plus.left), (100, 106, 74, 180));
        let (tabs, plus) = tab_rects(strip, &[100; 10], 96); // even the narrowest don't fit: squeezed evenly, '+' still inside
        assert!(tabs.iter().all(|r| r.right - r.left == 36) && plus.right <= strip.right);
        assert!(tab_close_rect(tabs[0], 96).is_none() && tab_close_rect(RECT { left: 0, top: 0, right: 64, bottom: 20 }, 96).is_some());
        let (tabs, plus) = tab_rects(strip, &[], 96);
        assert!(tabs.is_empty() && plus.left == 6);
    }

    // Tab widths follow the names: short of room, the long tabs give way first to one cap and short names stay
    // whole; widths and '+' stay in the strip whichever tab is current; every tab keeps its icon and ×.
    #[test]
    fn tab_fit() {
        for dpi in [96, 120, 144, 192] {
            let s = |v: i32| v * dpi / 96;
            // a name s(14) wide ("C:"), as the current tab of several: still its × and its icon
            let least = tab_least(true, dpi);
            assert!(tab_want(s(14), true, dpi) <= least && tab_least(false, dpi) < least);
            let strip = RECT { left: s(2), top: 30, right: s(2) + s(476), bottom: 30 + s(26) }; // a 16-pane layout's pane
            let (tabs, _) = tab_rects(strip, &[tab_want(s(14), true, dpi), tab_want(s(200), true, dpi)], dpi);
            assert_eq!(tabs[0].right - tabs[0].left, least, "{dpi}");
            assert!(tab_close_at(tabs[0], 0, 0, 2, dpi).is_some() && tab_icon_rect(tabs[0], true, dpi).is_some(), "{dpi}");
            for width in [s(240), s(476), s(700), s(1200), s(2000)] {
                let strip = RECT { right: strip.left + width, ..strip };
                let room = width - 2 * s(4) - s(24);
                for names in [&[14, 30][..], &[14, 140, 40, 300, 20], &[300; 5], &[14, 14, 200, 14, 14, 14], &[60; 16], &[14, 500, 500, 30, 30, 30, 30, 30]] {
                    let n = names.len();
                    let wants: Vec<i32> = names.iter().map(|&t| tab_want(s(t), n > 1, dpi)).collect();
                    let (tabs, plus) = tab_rects(strip, &wants, dpi);
                    let ctx = format!("{dpi} {width} {names:?}");
                    let w: Vec<i32> = tabs.iter().map(|r| r.right - r.left).collect();
                    // side by side from the left, '+' right after, all inside the strip
                    assert_eq!(tabs[0].left, strip.left + s(4), "{ctx}");
                    assert!(tabs.windows(2).all(|p| p[0].right == p[1].left), "{ctx}");
                    assert!(plus.left == tabs[n - 1].right && plus.right <= strip.right - s(4), "{ctx}");
                    if least * n as i32 > room {
                        // ⑤ not even the narrowest fit: shared evenly as before
                        assert!(w.iter().all(|&v| v == (room / n as i32).min(s(170))), "{ctx}");
                        continue;
                    }
                    let want: Vec<i32> = wants.iter().map(|&v| v.clamp(least, s(170))).collect();
                    let cap = *w.iter().max().unwrap();
                    for k in 0..n {
                        // ① a tab under the cap is as wide as it wants; one cut is cut to the one cap
                        assert!(w[k] == want[k] || (w[k] == cap && want[k] > cap), "{ctx} {k}");
                        assert!(w[k] >= least && tab_icon_rect(tabs[k], n > 1, dpi).is_some(), "{ctx} {k}");
                        assert!(n == 1 || tab_close_rect(tabs[k], dpi).is_some(), "{ctx} {k}");
                    }
                    // the cap is the highest that fits: one pixel more for the cut tabs would overflow
                    if w != want {
                        let more: i32 = want.iter().map(|&v| v.min(cap + 1)).sum();
                        assert!(more > room, "{ctx}");
                    }
                }
            }
        }
    }

    // A tab's folder icon: only while the name keeps s(24) after it (up to the current tab's × with several tabs).
    #[test]
    fn tab_icons() {
        for dpi in [96, 144] {
            let s = |v: i32| v * dpi / 96;
            let tab = |w: i32| RECT { left: 10, top: 33, right: 10 + w, bottom: 33 + s(23) };
            for close in [false, true] {
                let end = if close { s(22) } else { s(8) };
                let least = s(28) + end + s(24); // narrowest tab with an icon
                assert!(tab_icon_rect(tab(least - 1), close, dpi).is_none(), "{dpi} {close}");
                let r = tab_icon_rect(tab(least), close, dpi).expect("wide enough");
                assert_eq!((r.left, r.right - r.left, r.bottom - r.top), (10 + s(8), s(16), s(16)), "{dpi} {close}");
                assert!((r.top - 33 - (33 + s(23) - r.bottom)).abs() <= 1); // centred top to bottom
                // the name after it (s(28) on) keeps s(24) before the ×, where there is one
                for w in [least, least + 1, s(170)] {
                    if tab_icon_rect(tab(w), close, dpi).is_some() {
                        let right = tab_close_rect(tab(w), dpi).filter(|_| close).map_or(tab(w).right - s(8), |c| c.left);
                        assert!(right - (10 + s(28)) >= s(24), "{dpi} {close} {w}");
                    }
                }
            }
            // one decision for the strip: every tab has room for its icon, or (shared evenly) none has
            assert_eq!(tab_least(false, dpi), s(28) + s(8) + s(24));
            assert_eq!(tab_least(true, dpi), s(28) + s(22) + s(24));
            for width in [200, 300, 400, 1200] {
                let strip = RECT { left: 2, top: 30, right: 2 + width, bottom: 30 + s(26) };
                for n in [1, 2, 3, 12] {
                    let wants: Vec<i32> = (0..n).map(|k| tab_want(s([14, 90, 40, 250][k % 4]), n > 1, dpi)).collect();
                    let (tabs, _) = tab_rects(strip, &wants, dpi);
                    let on: Vec<bool> = tabs.iter().map(|r| tab_icon_rect(*r, n > 1, dpi).is_some()).collect();
                    assert!(on.iter().all(|&b| b == on[0]), "{dpi} {width} {n}");
                }
            }
        }
        // 96 DPI: two tabs in 400 px have icons; ten (36 px each) don't
        let strip = RECT { left: 2, top: 30, right: 402, bottom: 56 };
        assert!(tab_icon_rect(tab_rects(strip, &[200; 2], 96).0[0], true, 96).is_some());
        assert!(tab_icon_rect(tab_rects(strip, &[200; 10], 96).0[0], true, 96).is_none());
        // five tabs in a 16-pane layout's pane (about 476 px): short names whole, icons on (were 89 px each, names cut)
        let strip = RECT { left: 2, top: 30, right: 478, bottom: 56 };
        let wants: Vec<i32> = [14, 40, 120, 35, 60].iter().map(|&t| tab_want(t, true, 96)).collect();
        let (tabs, _) = tab_rects(strip, &wants, 96);
        assert!(tabs.iter().all(|r| tab_icon_rect(*r, true, 96).is_some()));
        assert_eq!((tabs[0].right - tabs[0].left, tabs[1].right - tabs[1].left), (74, wants[1]));
    }

    #[test]
    fn tab_icon_choice() {
        // current tab: the pane's icon, else the one saved for its folder
        assert_eq!(tab_icon_pick(true, 7, Some(3), 9, 1), 7);
        assert_eq!(tab_icon_pick(true, -1, Some(3), 9, 1), 3);
        // others: saved → drive kind → plain folder; -1s fall through
        assert_eq!(tab_icon_pick(false, 7, Some(3), 9, 1), 3);
        assert_eq!(tab_icon_pick(false, 7, None, 9, 1), 9);
        assert_eq!(tab_icon_pick(false, 7, Some(-1), -1, 1), 1);
        assert_eq!(tab_icon_pick(true, -1, None, -1, 1), 1);
        assert_eq!(tab_icon_pick(false, -1, None, -1, -1), -1); // nothing known: no icon
        assert_eq!(tab_icon_pick(false, -1, None, -1, i32::MIN), -1);
        // drive roots only as X:\ exactly
        assert_eq!(drive_root("d:\\"), Some(b'D'));
        for p in ["D:", "D:\\x", "\\\\srv\\share", "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", "", "1:\\"] {
            assert_eq!(drive_root(p), None, "{p}");
        }
    }

    #[test]
    fn tab_icon_memo() {
        let mut m = IconMemo::default();
        m.put("C:\\Users\\Public\\Downloads", 12);
        assert_eq!(m.get("c:\\users\\public\\DOWNLOADS"), Some(12)); // case-insensitive
        m.put("C:\\x", -1); // a failed lookup isn't kept
        m.put("", 4);
        assert_eq!((m.get("C:\\x"), m.len()), (None, 1));
        for k in 1..IconMemo::MAX {
            m.put(&format!("C:\\f{k}"), 5);
        }
        assert_eq!(m.len(), IconMemo::MAX);
        m.put("c:\\F1", 6); // already there: replaced, nothing dropped
        assert_eq!((m.len(), m.get("C:\\f1")), (IconMemo::MAX, Some(6)));
        m.put("C:\\one more", 8); // full: emptied first
        assert_eq!((m.len(), m.get("C:\\one more"), m.get("C:\\f1")), (1, Some(8), None));
    }

    // The tab strip's mouse: a click closes only where a × is painted, and a double click never closes.
    #[test]
    fn tab_clicks() {
        use TabClick as Click;
        use TabHit::*;
        for dpi in [96, 144] {
            let s = |v: i32| v * dpi / 96;
            // 400 px: 12 tabs are under 64 DIP each (no ×); 1200 px: they keep their ×. Names of mixed lengths
            for width in [400, 1200] {
                let strip = RECT { left: 2, top: 30, right: 2 + width, bottom: 30 + s(26) };
                let ym = strip.top + s(3) + (strip.bottom - strip.top - s(3)) / 2;
                for n in [1, 2, 3, 12] {
                    let wants: Vec<i32> = (0..n).map(|k| tab_want(s([14, 250, 40, 90][k % 4]), n > 1, dpi)).collect();
                    let (tabs, plus) = tab_rects(strip, &wants, dpi);
                    for cur in 0..n {
                        let hit = |x: i32, y: i32| tab_hit(strip, &wants, cur, x, y, dpi);
                        for (k, r) in tabs.iter().enumerate() {
                            assert_eq!(hit((r.left + r.right) / 2, ym), Some(Tab(k)), "{dpi} {width} {n} {cur} {k}");
                            // the pixels either side of a tab's edges
                            assert_eq!(hit(r.left, ym), Some(Tab(k)));
                            assert_eq!(hit(r.right - 1, ym), Some(Tab(k)));
                            let next = if k + 1 < n { Tab(k + 1) } else { Plus };
                            assert_eq!(hit(r.right, ym), Some(next));
                            if let Some(c) = tab_close_rect(*r, dpi) {
                                let at = ((c.left + c.right) / 2, ym);
                                let want = if k == cur && n > 1 { Close(k) } else { Tab(k) }; // the bug: other tabs' ends closed
                                assert_eq!(hit(at.0, at.1), Some(want), "{dpi} {width} {n} {cur} {k}");
                            }
                        }
                        // every pixel: Close exactly where the painter puts the ×
                        let mut closes = 0;
                        for y in strip.top..strip.bottom {
                            for x in strip.left..strip.right {
                                let drawn = tabs.iter().enumerate().find(|(k, r)| tab_close_at(**r, *k, cur, n, dpi).is_some_and(|c| inside(c, x, y)));
                                match hit(x, y) {
                                    Some(Close(k)) => {
                                        assert_eq!(drawn.map(|d| d.0), Some(k), "{dpi} {width} {n} {cur} ({x},{y})");
                                        closes += 1;
                                    }
                                    _ => assert!(drawn.is_none(), "{dpi} {width} {n} {cur} ({x},{y})"),
                                }
                            }
                        }
                        let wide = tabs[cur].right - tabs[cur].left >= s(64);
                        assert_eq!(closes > 0, n > 1 && wide, "{dpi} {width} {n}");
                        // '+', the empty strip after it and the band above the tabs
                        assert_eq!(hit((plus.left + plus.right) / 2, ym), Some(Plus));
                        if plus.right < strip.right {
                            assert_eq!(hit(plus.right, ym), Some(Strip));
                        }
                        let x0 = (tabs[0].left + tabs[0].right) / 2;
                        assert_eq!(hit(x0, strip.top), Some(Strip));
                        assert_eq!(hit(x0, strip.top + s(3) - 1), Some(Strip));
                        // outside the strip, or tabs off (a strip of no height)
                        assert_eq!(hit(x0, strip.top - 1), None);
                        assert_eq!(hit(x0, strip.bottom), None);
                        assert_eq!(hit(strip.left - 1, ym), None);
                        assert_eq!(tab_hit(RECT { bottom: strip.top, ..strip }, &wants, cur, x0, strip.top, dpi), None);
                        // double click on another tab's end: the first press picks it, the second
                        // lands on its fresh × and must not close it
                        for (k, r) in tabs.iter().enumerate().filter(|(k, _)| *k != cur) {
                            let Some(c) = tab_close_rect(*r, dpi) else { continue };
                            let at = ((c.left + c.right) / 2, ym);
                            let first = tab_action(hit(at.0, at.1).unwrap(), Click::Left);
                            assert_eq!(first, TabAct::Pick(k));
                            let now = tab_hit(strip, &wants, k, at.0, at.1, dpi).unwrap(); // the tabs stay put
                            assert_eq!(now, Close(k));
                            assert_eq!(tab_action(now, Click::Double), TabAct::Pick(k));
                        }
                    }
                }
            }
        }
        // every hit × every click
        let table = [
            (Tab(2), Click::Left, TabAct::Pick(2)),
            (Tab(2), Click::Middle, TabAct::Close(2)),
            (Tab(2), Click::Double, TabAct::Pick(2)),
            (Close(1), Click::Left, TabAct::Close(1)),
            (Close(1), Click::Middle, TabAct::Close(1)),
            (Close(1), Click::Double, TabAct::Pick(1)),
            (Plus, Click::Left, TabAct::New),
            (Plus, Click::Middle, TabAct::Nothing),
            (Plus, Click::Double, TabAct::New),
            (Strip, Click::Left, TabAct::Nothing),
            (Strip, Click::Middle, TabAct::Nothing),
            (Strip, Click::Double, TabAct::New),
        ];
        for (hit, click, want) in table {
            assert_eq!(tab_action(hit, click), want, "{hit:?} {click:?}");
        }
    }

    // Files dropped on a pane's header: another tab of a folder on disk takes them (the shell copies / moves),
    // a shell place's tab refuses, everything else keeps #36 (open the folder in this pane).
    #[test]
    fn header_drop_places() {
        use TabHit::*;
        let tabs: Vec<String> = [r"C:\a", r"D:\b", r"\\nas\share\c", THIS_PC, RECYCLE_BIN, r"::{031E4825-7B94-4DC3-B131-E946B44C8DD5}\Documents.library-ms"]
            .map(String::from)
            .to_vec();
        let into = |k: usize| DropAt::Into(k, tabs[k].clone());
        for cur in 0..tabs.len() {
            for k in 0..tabs.len() {
                let want = match k {
                    _ if k == cur => DropAt::Open, // the current tab: #36 as before
                    0..=2 => into(k),
                    _ => DropAt::Refuse, // This PC, the Recycle Bin, a library: no folder on disk
                };
                assert_eq!(drop_at(Some(Tab(k)), cur, &tabs), want, "{cur} {k}");
                assert_eq!(drop_at(Some(Close(k)), cur, &tabs), want, "{cur} {k}");
            }
            // '+', the strip's empty end, outside the strip (fields, buttons) or tabs off: #36
            for hit in [Some(Plus), Some(Strip), None] {
                assert_eq!(drop_at(hit, cur, &tabs), DropAt::Open, "{cur} {hit:?}");
            }
        }
        // a stale hit past the list: nothing goes anywhere new
        assert_eq!(drop_at(Some(Tab(9)), 0, &tabs), DropAt::Open);
        // one tab (or tabs off: the list is the pane's folder alone)
        assert_eq!(drop_at(Some(Tab(0)), 0, &tabs[..1]), DropAt::Open);
        let disk = [r"C:\", r"c:\x", r"\\server\share", r"\\server"].map(disk_folder);
        assert_eq!(disk, [true; 4]);
        let not = ["", "C:", r"C:x", THIS_PC, r"\\?\C:\x", "shell:Downloads", r"1:\x"].map(disk_folder);
        assert_eq!(not, [false; 7]);
    }

    // The header's mouse shading names exactly what a click there hits: tab_hit in the strip (the × only
    // on the current tab, nothing on the bare strip), the filter icon where on_kind_icon opens the menu.
    #[test]
    fn head_hover_targets() {
        for dpi in [96, 144] {
            let s = |v: i32| v * dpi / 96;
            for width in [400, 1200] {
                let mut pg = pane_geo(width + 4, s(300), dpi);
                pg.tabs = RECT { left: s(2), top: s(30), right: width + 4 - s(2), bottom: s(30) + s(26) }; // tabs on
                let kind = filter_icon_rect(pg.filt, s(24)).unwrap();
                for n in [1, 2, 3, 12] {
                    let wants: Vec<i32> = (0..n).map(|k| tab_want(s([40, 14, 250][k % 3]), n > 1, dpi)).collect();
                    for cur in 0..n {
                        for y in 0..pg.tabs.bottom + 2 {
                            for x in 0..width + 4 {
                                let want = if inside(kind, x, y) {
                                    Some(HeadHot::Kind)
                                } else {
                                    match tab_hit(pg.tabs, &wants, cur, x, y, dpi) {
                                        Some(TabHit::Tab(k)) => Some(HeadHot::Tab(k)),
                                        Some(TabHit::Close(k)) => Some(HeadHot::Close(k)),
                                        Some(TabHit::Plus) => Some(HeadHot::Plus),
                                        Some(TabHit::Strip) | None => None,
                                    }
                                };
                                let got = head_hot_at(&pg, &wants, cur, x, y, dpi);
                                assert_eq!(got, want, "{dpi} {width} {n} {cur} ({x},{y})");
                                if let Some(HeadHot::Close(k)) = got {
                                    assert!(k == cur && n > 1);
                                }
                            }
                        }
                    }
                }
                // tabs off: a strip of no height shades nothing below the bar
                let off = PaneGeo { tabs: RECT { bottom: pg.tabs.top, ..pg.tabs }, ..pane_geo(width + 4, s(300), dpi) };
                let (tabs, _) = tab_rects(pg.tabs, &[90; 3], dpi);
                assert_eq!(head_hot_at(&off, &[90; 3], 0, (tabs[1].left + tabs[1].right) / 2, pg.tabs.top + s(10), dpi), None);
            }
        }
        // a pill too narrow for the icon: shaded only inside it
        let mut pg = pane_geo(800, 300, 96);
        pg.filt.right = pg.filt.left + 10;
        assert_eq!(head_hot_at(&pg, &[90], 0, pg.filt.left + 9, pg.filt.top + 5, 96), Some(HeadHot::Kind));
        assert_eq!(head_hot_at(&pg, &[90], 0, pg.filt.left + 10, pg.filt.top + 5, 96), None);
    }

    // The hover shades must show against what they cover, and keep the text on them readable, in both themes:
    // another tab (on bg), the × (on card), '+' (on bg), the filter icon slot / the ring round the badge (on pill).
    #[test]
    fn head_hover_shades() {
        for (theme, p, _) in THEMES {
            for (name, under, t) in [
                ("tab", p.bg, press_tint(false, false)),
                ("×", p.card, press_tint(false, true)),
                ("+", p.bg, press_tint(false, true)),
                ("filter icon", p.pill, press_tint(false, false)),
                ("badge ring", p.pill, press_tint(false, true)),
            ] {
                let shade = blend(under, p.text, t);
                assert!(contrast(shade, under) >= 1.1, "{theme} {name}: shade {:.3}", contrast(shade, under));
                assert!(contrast(p.text, shade) >= 4.5, "{theme} {name}: text {:.2}", contrast(p.text, shade));
            }
            // the badge keeps its colour: each selection colour's ink on it is what palette_contrast checks
            for (name, c) in p.accents {
                assert!(contrast(on_color(c), c) >= 4.3, "{theme} {name}");
            }
        }
    }

    #[test]
    fn text_decoding() {
        assert_eq!(decode_text(b"\xEF\xBB\xBFhi"), "hi");
        assert_eq!(decode_text(&[0xFF, 0xFE, b'h', 0, b'i', 0]), "hi");
        assert_eq!(decode_text("한글".as_bytes()), "한글");
        assert_eq!(decode_text(&"한글".as_bytes()[..5]), "한"); // cut inside a character
        assert_eq!(decode_text_cp(&[0xC7, 0xD1, 0xB1, 0xDB], 949), "한글"); // cp949
        assert_eq!(decode_text_cp(b"caf\xE9", 1252), "café"); // an English Windows' CSV
        assert_eq!(decode_text_cp("한글".as_bytes(), 1252), "한글"); // UTF-8 still wins
        // UTF-8 with a few broken bytes: only those places show as �
        let log = "한글 로그 ".repeat(5);
        let broken = [log.as_bytes(), b"\xEA\xB8 ", "끝".as_bytes()].concat(); // a character's last byte is missing
        let accents = |n: usize| ["é".repeat(n).as_bytes(), b"\xE9 "].concat();
        for cp in [949, 1252] {
            assert_eq!(decode_text_cp(&log.as_bytes()[1..], cp), format!("��{}", &log[3..])); // starts inside a character
            assert_eq!(decode_text_cp(&broken, cp), format!("{log}� 끝"));
            assert_eq!(decode_text_cp(&[&broken[..], b"\xED\x95"].concat(), cp), format!("{log}� 끝")); // and cut at the end
            assert_eq!(decode_text_cp(&accents(9), cp), format!("{}� ", "é".repeat(9)));
        }
        // over 8 good characters for each broken place, no fewer; a cut end is no broken place, nor a good character
        assert_eq!(decode_text_cp(&accents(8), 1252), format!("{}é ", "Ã©".repeat(8)));
        assert!(mostly_utf8(&accents(9)) && !mostly_utf8(&accents(8)));
        assert!(!mostly_utf8(b"") && !mostly_utf8(b"plain") && !mostly_utf8(b"caf\xE9"));
        assert_eq!((decode_text(b""), decode_text(b"plain")), (String::new(), "plain".into()));
        // old text stays old text, also where some of its bytes pair up as UTF-8
        for (cp, b, want) in [
            (949, &b"\xB9\xD9\xB4\xC3"[..], "바늘"),
            (949, b"\xB9\xD9\xB4\xC3\xC0\xBA \xC7\xD1\xB1\xDB\xC0\xCC\xB4\xD9", "바늘은 한글이다"),
            (1252, b"Cr\xE8me br\xFBl\xE9e", "Crème brûlée"),
            (932, b"\x93\xFA\x96\x7B\x8C\xEA\x83\x65\x83\x58\x83\x67", "日本語テスト"),
            (932, b"\xC3\xBD\xC4 \xC2\xB1\xB0 \xC4\xB3\xB7\xAE\xB3", "ﾃｽﾄ ﾂｱｰ ﾄｳｷｮｳ"), // half-width kana
            (936, b"\xD5\xE2\xCA\xC7\xD6\xD0\xCE\xC4\xCE\xC4\xBC\xFE,\xC4\xE3\xBA\xC3", "这是中文文件,你好"),
            (1251, b"\xCF\xF0\xE8\xE2\xE5\xF2, \xEC\xE8\xF0", "Привет, мир"),
        ] {
            assert!(!mostly_utf8(b), "{want}");
            assert_eq!(decode_text_cp(b, cp), want);
        }
        // old text's code page: Korean UI -> Korean; else the system's, then its locale's, then Western
        for (ko, sys, locale, want) in [
            (true, 1252, 1252, 949),
            (false, 949, 949, 949),
            (false, 1252, 1252, 1252),
            (false, 932, 932, 932),
            (false, 65001, 1251, 1251),
            (false, 0, 936, 936),
            (false, 65001, 0, 1252),
            (false, 65001, 65001, 1252),
            (true, 65001, 65001, 949),
        ] {
            assert_eq!(pick_legacy_cp(ko, sys, locale), want, "{ko} {sys} {locale}");
        }
        for (name, want) in [
            ("EUC-KR", Some(949)),
            ("\"ks_c_5601-1987\"", Some(949)),
            ("ISO-2022-JP", Some(50220)),
            ("Windows-31J", Some(932)),
            ("euc-jp", Some(20932)),
            ("gb18030", Some(54936)),
            ("koi8-r", Some(20866)),
            ("windows-1251", Some(1251)),
            ("cp1250", Some(1250)),
            ("iso-8859-1", Some(1252)),
            ("iso-8859-2", Some(28592)),
            ("iso-8859-15", Some(28605)),
            ("iso-8859-10", None), // no such code page on Windows
            ("windows-1259", None),
            ("utf-8", None),
            ("", None),
        ] {
            assert_eq!(charset_cp(name), want, "{name}");
        }
        // what Windows really converts: Japanese mail, Russian mail
        assert_eq!(ansi(b"\x1b$B$3$s$K$A$O\x1b(B", 50220), "こんにちは");
        assert_eq!(ansi(b"\xd0\xd2\xc9\xd7\xc5\xd4", 20866), "привет");
        assert!(looks_text(b"a\tb\r\n") && !looks_text(b"MZ\x90\x00\x03"));
        assert_eq!(ext_of(r"C:\a\b.TXT"), "txt");
        assert_eq!(ext_of(r"C:\a\Makefile"), "makefile");
        assert_eq!(ext_of(r"C:\a\.gitignore"), ".gitignore");
    }

    #[test]
    fn csv_parsing() {
        let (rows, more) = csv_rows("a,\"b,c\",\"d \"\"q\"\"\"\r\n1,2\n", ',', 100);
        assert_eq!(rows, vec![vec!["a", "b,c", "d \"q\""], vec!["1", "2"]]);
        assert!(!more);
        assert_eq!(csv_rows("x\n\"multi\nline\",y", ',', 100).0[1], vec!["multi\nline", "y"]);
        let (rows, more) = csv_rows("1\n2\n3\n", ',', 2);
        assert!(rows.len() == 2 && more);
    }

    // The separator picked for a .csv, and the cells it gives.
    #[test]
    fn csv_separator() {
        let cases: &[(&str, char, &[&[&str]])] = &[
            ("a,b,c\n1,2,3\n", ',', &[&["a", "b", "c"], &["1", "2", "3"]]),
            ("a;b;c\n", ';', &[&["a", "b", "c"]]),
            ("a\tb\r\n1,5\t2\r\n", '\t', &[&["a", "b"], &["1,5", "2"]]),
            // separators inside quotes don't count
            ("\"Name, Vorname\";Alter\n\"Kim, A\";3\n", ';', &[&["Name, Vorname", "Alter"], &["Kim, A", "3"]]),
            ("a;\"b,c,d\"", ';', &[&["a", "b,c,d"]]),
            ("\"a \"\"b, c\"\", d\";x\n", ';', &[&["a \"b, c\", d", "x"]]),
            ("\"a,\r\nb,c\";x\n", ';', &[&["a,\r\nb,c", "x"]]),
            ("\"\";\"a,b,c\"\n", ';', &[&["", "a,b,c"]]),
            // a quote inside a cell is a letter
            ("5\" disk;x\n", ';', &[&["5\" disk", "x"]]),
            // a title and blank lines before the table; only its first record decides
            ("Report\n\na;b\n1,2,3;4\n", ';', &[&["Report"], &[""], &["a", "b"], &["1,2,3", "4"]]),
            ("Name,Value\nx,a;b;c;d\n", ',', &[&["Name", "Value"], &["x", "a;b;c;d"]]),
            // Excel's sep= line is not a row
            ("sep=;\na,b;c\n", ';', &[&["a,b", "c"]]),
            ("sep=;\r\na,b;c\r\n", ';', &[&["a,b", "c"]]),
            ("sep=|\na|b,c\n", '|', &[&["a", "b,c"]]),
            ("sep=§\na§b\n", '§', &[&["a", "b"]]),
            ("sep=;", ';', &[]),
            // not one: no letter, two, or a quote
            ("sep=\r\na;b\n", ';', &[&["sep="], &["a", "b"]]),
            ("sep=;;\na,b\n", ';', &[&["sep=", "", ""], &["a,b"]]),
            ("sep=\"\na;b\n", ';', &[&["sep=\""], &["a", "b"]]),
            // a tie, none, nothing, a quote never closed
            ("a,b;c\n", ',', &[&["a", "b;c"]]),
            ("a;b\tc\n", ';', &[&["a", "b\tc"]]),
            ("one\ntwo\n", ',', &[&["one"], &["two"]]),
            ("", ',', &[]),
            ("\"a;b\nc;d\n", ',', &[&["a;b\nc;d\n"]]),
        ];
        for (text, sep, rows) in cases {
            let (s, body) = csv_sep(text);
            assert_eq!(s, *sep, "{text:?}");
            assert_eq!(csv_rows(body, s, 100).0, *rows, "{text:?}");
        }
    }

    // Whether rows were left out at the limit: 1999, 2000 and 2001 rows, with and without the last line break.
    #[test]
    fn csv_limit_says_when_rows_left_out() {
        let lines = |n: usize, end: &str| (1..=n).map(|i| i.to_string()).collect::<Vec<_>>().join("\n") + end;
        for (n, end, cut) in [(1999, "\n", false), (2000, "\n", false), (2000, "\r\n\r\n", false), (2000, "", false), (2001, "\n", true), (2001, "", true)] {
            let (rows, more) = csv_rows(&lines(n, end), ',', 2000);
            assert_eq!((rows.len(), more), (n.min(2000), cut), "{n} rows ending {end:?}");
        }
        // a quoted line break after the limit is still a row left out
        assert!(csv_rows("a\nb\n\"x\ny\"", ',', 2).1);
    }

    // A ZIP made by hand: one stored entry, one deflated, a Korean name without the UTF-8 flag.
    pub(crate) fn zip_bytes(files: &[(&[u8], &[u8], bool, u16)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data, deflate, flags) in files {
            let body = if *deflate { miniz_oxide::deflate::compress_to_vec(data, 6) } else { data.to_vec() };
            let off = out.len() as u32;
            let method: u16 = if *deflate { 8 } else { 0 };
            let mut local = vec![0x50, 0x4b, 3, 4, 20, 0];
            local.extend(flags.to_le_bytes());
            local.extend(method.to_le_bytes());
            local.extend([0u8; 8]); // time, date, crc
            local.extend((body.len() as u32).to_le_bytes());
            local.extend((data.len() as u32).to_le_bytes());
            local.extend((name.len() as u16).to_le_bytes());
            local.extend(0u16.to_le_bytes());
            local.extend(*name);
            out.extend(local);
            out.extend(&body);
            let mut c = vec![0x50, 0x4b, 1, 2, 20, 0, 20, 0];
            c.extend(flags.to_le_bytes());
            c.extend(method.to_le_bytes());
            c.extend([0u8; 8]);
            c.extend((body.len() as u32).to_le_bytes());
            c.extend((data.len() as u32).to_le_bytes());
            c.extend((name.len() as u16).to_le_bytes());
            c.extend([0u8; 12]); // extra, comment, disk, attrs
            c.extend(off.to_le_bytes());
            c.extend(*name);
            cd.extend(c);
        }
        let start = out.len() as u32;
        out.extend(&cd);
        out.extend([0x50, 0x4b, 5, 6, 0, 0, 0, 0]);
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((cd.len() as u32).to_le_bytes());
        out.extend(start.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    // A ZIP64 archive made by hand (APPNOTE 6.3). Each file: name, bytes, deflate, the unpacked size to claim, and
    // which of (unpacked size, compressed size, local header offset) are "see ZIP64": those read 0xFFFFFFFF in the
    // headers and their 64-bit values go in the extra field id 1, in that order (APPNOTE 4.5.3). An extended-timestamp
    // field comes first, to be skipped. The end record says 0xFFFF / 0xFFFFFFFF everywhere, so only the ZIP64 end
    // record (+32 entries, +40 directory size, +48 directory start) can be right, found through the locator just
    // before the end record (+8: where the ZIP64 end record is).
    pub(crate) fn zip64_bytes(files: &[(&[u8], &[u8], bool, u64, [bool; 3])]) -> Vec<u8> {
        let (mut out, mut cd) = (Vec::new(), Vec::new());
        for (name, data, deflate, size, wide) in files {
            let body = if *deflate { miniz_oxide::deflate::compress_to_vec(data, 6) } else { data.to_vec() };
            let method: u16 = if *deflate { 8 } else { 0 };
            let vals = [*size, body.len() as u64, out.len() as u64];
            let small = |i: usize| if wide[i] { 0xFFFF_FFFFu32 } else { vals[i] as u32 };
            let z64: Vec<u8> = (0..3).filter(|&i| wide[i]).flat_map(|i| vals[i].to_le_bytes()).collect();
            let mut extra = vec![0x55, 0x54, 1, 0, 0];
            extra.extend(1u16.to_le_bytes());
            extra.extend((z64.len() as u16).to_le_bytes());
            extra.extend(&z64);
            // local header: +8 method, +18 compressed size, +22 size, +26 name length, +28 extra length
            out.extend([0x50, 0x4b, 3, 4, 45, 0, 0, 0]);
            out.extend(method.to_le_bytes());
            out.extend([0u8; 8]); // time, date, crc
            out.extend(small(1).to_le_bytes());
            out.extend(small(0).to_le_bytes());
            out.extend((name.len() as u16).to_le_bytes());
            out.extend((extra.len() as u16).to_le_bytes());
            out.extend(*name);
            out.extend(&extra);
            out.extend(&body);
            // central header: +10 method, +20 compressed size, +24 size, +28 name, +30 extra length, +42 offset
            cd.extend([0x50, 0x4b, 1, 2, 45, 0, 45, 0, 0, 0]);
            cd.extend(method.to_le_bytes());
            cd.extend([0u8; 8]);
            cd.extend(small(1).to_le_bytes());
            cd.extend(small(0).to_le_bytes());
            cd.extend((name.len() as u16).to_le_bytes());
            cd.extend((extra.len() as u16).to_le_bytes());
            cd.extend([0u8; 10]); // comment, disk, attrs
            cd.extend(small(2).to_le_bytes());
            cd.extend(*name);
            cd.extend(&extra);
        }
        let (start, n) = (out.len() as u64, files.len() as u64);
        out.extend(&cd);
        let z64_at = out.len() as u64;
        out.extend(0x0606_4b50u32.to_le_bytes());
        out.extend(44u64.to_le_bytes()); // the record's size, less these first 12 bytes
        out.extend([45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]); // versions, disk numbers
        for v in [n, n, cd.len() as u64, start] {
            out.extend(v.to_le_bytes()); // +24, +32, +40, +48
        }
        out.extend(0x0706_4b50u32.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(z64_at.to_le_bytes());
        out.extend(1u32.to_le_bytes());
        out.extend([0x50, 0x4b, 5, 6, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0]);
        out
    }

    // An archive comment of `comment` after the end record of zip_bytes / zip64_bytes (its last 2 bytes: the length).
    fn zip_with_comment(mut z: Vec<u8>, comment: &[u8]) -> Vec<u8> {
        let at = z.len() - 2;
        z[at..].copy_from_slice(&(comment.len() as u16).to_le_bytes());
        z.extend(comment);
        z
    }

    // Where the central directory of a zip_bytes archive starts (end record +16).
    fn zip_cd_at(z: &[u8]) -> usize {
        u32::from_le_bytes(z[z.len() - 6..z.len() - 2].try_into().unwrap()) as usize
    }

    // Damaged, cut short, commented, ZIP64 and unknown-method archives: what zip_entries and zip_read give now,
    // never a panic. Opening a downloaded or half-copied file in F3 or the find in files goes through here.
    #[test]
    fn zip_damaged_and_zip64() {
        let names = |es: &[ZipEntry]| es.iter().map(|e| (e.name.clone(), e.size)).collect::<Vec<_>>();
        let read = |z: &[u8], i: usize, max: usize| {
            let mut c = std::io::Cursor::new(z);
            let es = zip_entries(&mut c).unwrap();
            zip_read(&mut c, &es[i], max)
        };
        let zeros = vec![0u8; 3000];

        // (a) ZIP64: every value from the extra field and the ZIP64 end record; one file over 4 GB that keeps its
        // 32-bit offset, so its extra field holds only the two sizes
        let z = zip64_bytes(&[(b"a.txt", b"stored", false, 6, [true; 3]), (b"big.bin", &zeros, true, 5_000_000_000, [true, true, false])]);
        let es = zip_entries(&mut std::io::Cursor::new(&z)).unwrap();
        assert_eq!(names(&es), [("a.txt".to_string(), 6), ("big.bin".to_string(), 5_000_000_000)]);
        assert_eq!(read(&z, 0, 100).unwrap(), b"stored");
        assert_eq!(read(&z, 1, 10).unwrap(), &zeros[..10]); // capped
        assert_eq!(read(&z, 1, 1 << 20).unwrap(), zeros);
        // the locator pointing outside the file: no ZIP64 record to read
        let mut bad = z.clone();
        let loc = bad.len() - 22 - 20 + 8;
        bad[loc..loc + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(zip_entries(&mut std::io::Cursor::new(bad)).is_none());

        // (b) archive comments up to the longest (65535: the end record is then exactly as far back as is searched)
        let plain = zip_bytes(&[(b"a.txt", b"stored", false, 0x800), (b"b.txt", b"two", true, 0x800)]);
        for len in [0, 100, 65535] {
            for z in [plain.clone(), z.clone()] {
                let z = zip_with_comment(z, &vec![b'#'; len]);
                let es = zip_entries(&mut std::io::Cursor::new(&z)).unwrap_or_else(|| panic!("comment of {len}"));
                assert_eq!(es.len(), 2, "comment of {len}");
                assert_eq!(read(&z, 0, 100).unwrap(), b"stored", "comment of {len}");
            }
        }

        // (c) the end record counts more entries than the directory holds, or the next header has no signature:
        // the entries up to there
        let cd = zip_cd_at(&plain);
        let first = 46 + 5; // first central header: fixed part and "a.txt"
        let mut more = plain.clone();
        let at = more.len() - 22;
        more[at + 8..at + 12].copy_from_slice(&[5, 0, 5, 0]);
        assert_eq!(zip_entries(&mut std::io::Cursor::new(more)).unwrap().len(), 2);
        let mut nosig = plain.clone();
        nosig[cd + first] = 0;
        assert_eq!(names(&zip_entries(&mut std::io::Cursor::new(nosig)).unwrap()), [("a.txt".to_string(), 6)]);

        // (d) a header whose fixed part or name runs past the directory: not read at all
        for size in [first + 4, first + 46 + 1] {
            let mut short = plain.clone();
            let at = short.len() - 22 + 12;
            short[at..at + 4].copy_from_slice(&(size as u32).to_le_bytes());
            assert!(zip_entries(&mut std::io::Cursor::new(short)).is_none(), "directory of {size}");
        }
        let mut long = plain.clone();
        long[cd + 28..cd + 30].copy_from_slice(&[0xFF, 0xFF]);
        assert!(zip_entries(&mut std::io::Cursor::new(long)).is_none());
        // a directory said to start past the end, or to be over 64 MB
        let mut past = plain.clone();
        let at = past.len() - 6;
        past[at..at + 4].copy_from_slice(&[0, 0, 0, 1]);
        assert!(zip_entries(&mut std::io::Cursor::new(past)).is_none());
        let mut huge = plain.clone();
        let at = huge.len() - 22 + 12;
        huge[at..at + 4].copy_from_slice(&(65u32 << 20).to_le_bytes());
        assert!(zip_entries(&mut std::io::Cursor::new(huge)).is_none());
        // a file cut short anywhere (a stopped download) has no whole end record: not a ZIP
        for cut in 0..plain.len() {
            assert!(zip_entries(&mut std::io::Cursor::new(&plain[..cut])).is_none(), "cut at {cut}");
        }
        for cut in 0..z.len() {
            assert!(zip_entries(&mut std::io::Cursor::new(&z[..cut])).is_none(), "ZIP64 cut at {cut}");
        }
        // an empty archive (just the end record) is a ZIP with nothing in it
        assert_eq!(zip_entries(&mut std::io::Cursor::new(zip_bytes(&[]))).unwrap().len(), 0);

        // (e) a local header without its signature, or an offset outside the file: listed, not read
        let mut nolocal = plain.clone();
        nolocal[0] = 0;
        assert!(read(&nolocal, 0, 100).is_none());
        assert_eq!(read(&nolocal, 1, 100).unwrap(), b"two");
        let mut away = plain.clone();
        away[cd + 42..cd + 46].copy_from_slice(&0x00FF_FFFFu32.to_le_bytes());
        assert!(read(&away, 0, 100).is_none());
        // a stored entry claiming more bytes than the file has
        let mut cut = plain.clone();
        cut[cd + 20..cd + 24].copy_from_slice(&1000u32.to_le_bytes());
        assert!(read(&cut, 0, 100_000).is_none());

        // (f) Deflate64 (9) and LZMA (14): listed with their sizes, not read
        for method in [9u8, 14] {
            let mut m = plain.clone();
            m[8] = method; // local header
            m[cd + 10] = method; // central header
            assert_eq!(names(&zip_entries(&mut std::io::Cursor::new(&m)).unwrap()), [("a.txt".to_string(), 6), ("b.txt".to_string(), 3)]);
            assert!(read(&m, 0, 100).is_none(), "method {method}");
        }

        // (g) damaged deflate data: no panic, and nothing or at most what was asked for
        // (miniz_oxide may hand back a zero-filled partial buffer on error, so only the length is checked)
        let text = b"Grids reads deflated entries ".repeat(40);
        let d = zip_bytes(&[(b"d.txt", &text, true, 0x800)]);
        let body = 30 + 5..zip_cd_at(&d);
        let mut junk = d.clone();
        junk[body.clone()].fill(0xFF);
        if let Some(v) = read(&junk, 0, 1 << 20) {
            assert!(v.len() <= 1 << 20);
        }
        for at in body.clone().step_by(3) {
            let mut flip = d.clone();
            flip[at] ^= 0x5A;
            if let Some(v) = read(&flip, 0, 500) {
                assert!(v.len() <= 500, "flip at {at}");
            }
        }
        // compressed size said shorter than it is: no panic, at most what was asked for
        let mut short = d.clone();
        let cdd = zip_cd_at(&d);
        short[cdd + 20..cdd + 24].copy_from_slice(&((body.len() / 2) as u32).to_le_bytes());
        if let Some(v) = read(&short, 0, 1 << 20) {
            assert!(v.len() <= 1 << 20);
        }
    }

    #[test]
    fn zip_reading() {
        let big = "<w:p><w:r><w:t>안녕 &amp; hi</w:t></w:r></w:p>".repeat(50);
        let z = zip_bytes(&[(b"a.txt", b"stored", false, 0x800), (b"word/document.xml", big.as_bytes(), true, 0x800), (&[0xC7, 0xD1, b'.', b't'], b"x", false, 0), ("한.u".as_bytes(), b"y", false, 0)]);
        let mut cur = std::io::Cursor::new(z);
        let es = zip_entries(&mut cur).unwrap();
        // unmarked names: the OEM code page, unless they are UTF-8 (macOS and Linux zip don't mark them)
        let oem = decode_text_cp(&[0xC7, 0xD1, b'.', b't'], legacy_oem_cp());
        assert_eq!(es.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["a.txt", "word/document.xml", oem.as_str(), "한.u"]);
        assert_eq!(zip_read(&mut cur, &es[0], 100).unwrap(), b"stored");
        let doc = zip_read(&mut cur, zip_find(&es, "WORD/document.xml").unwrap(), 1 << 20).unwrap();
        assert_eq!(doc.len(), big.len());
        assert_eq!(zip_read(&mut cur, &es[1], 10).unwrap().len(), 10); // capped
        let text = xml_text(&decode_text(&doc), &["w:t"], &["w:p"], &[], &[], &[]);
        assert_eq!(text.lines().next(), Some("안녕 & hi"));
        assert!(zip_entries(&mut std::io::Cursor::new(b"not a zip at all".to_vec())).is_none());
    }

    // a sheet without styles.xml: every number stays one
    fn xlsx_rows(sheet: &str, strings: &[String], max_r: usize, max_c: usize) -> (Vec<Vec<String>>, bool) {
        docparse::xlsx_rows(sheet, strings, &XlsxFormats::default(), max_r, max_c)
    }

    #[test]
    fn xml_and_sheets() {
        let x = r#"<a:p><a:r><a:t>One</a:t></a:r><a:br/><a:r><a:t xml:space="preserve"> two</a:t></a:r></a:p><a:p><a:t/><a:t>&#xD55C;&lt;</a:t></a:p>"#;
        assert_eq!(xml_text(x, &["a:t"], &["a:p"], &[], &["a:br"], &[]), "One\n two\n한<\n");
        // tab-stop definitions are not tabs; a text box's Fallback copy is not shown twice
        let (tab, br, skip) = (&["w:tab", "a:tab", "text:tab"][..], &["w:br", "a:br"][..], &["w:tabs", "a:tabLst", "mc:Fallback"][..]);
        let w = r#"<w:p><w:pPr><w:tabs><w:tab w:val="right" w:pos="9016"/></w:tabs></w:pPr><w:r><w:t>목차</w:t></w:r></w:p><w:p><w:r><w:t>A</w:t><w:tab/><w:t>1</w:t></w:r></w:p>"#;
        assert_eq!(xml_text(w, &["w:t"], &["w:p"], tab, br, skip), "목차\nA\t1\n");
        let bx = r#"<w:p><w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wps:txbx><w:txbxContent><w:p><w:r><w:t>글상자</w:t></w:r></w:p></w:txbxContent></wps:txbx></w:drawing></mc:Choice><mc:Fallback><w:pict><v:textbox><w:txbxContent><w:p><w:r><w:t>글상자</w:t></w:r></w:p></w:txbxContent></v:textbox></w:pict></mc:Fallback></mc:AlternateContent></w:r><w:r><w:t>뒤</w:t></w:r></w:p>"#;
        assert_eq!(xml_text(bx, &["w:t"], &["w:p"], tab, br, skip), "글상자\n뒤\n");
        let nested = r#"<w:p><mc:Fallback><w:t>a</w:t><mc:AlternateContent><mc:Fallback><w:t>b</w:t></mc:Fallback></mc:AlternateContent><w:t>c</w:t></mc:Fallback><w:t>끝</w:t></w:p>"#;
        assert_eq!(xml_text(nested, &["w:t"], &["w:p"], tab, br, skip), "끝\n");
        let s = "<a:p><a:pPr><a:tabLst><a:tab pos=\"914400\" algn=\"l\"/></a:tabLst></a:pPr><a:r><a:t>슬라이드\t글</a:t></a:r></a:p>";
        assert_eq!(xml_text(s, &["a:t"], &["a:p"], tab, br, skip), "슬라이드\t글\n");
        let e = r#"<w:p><w:pPr><w:tabs/></w:pPr><w:r><w:t>살아 있음</w:t></w:r></w:p>"#;
        assert_eq!(xml_text(e, &["w:t"], &["w:p"], tab, br, skip), "살아 있음\n");
        assert_eq!((cell_ref("A1"), cell_ref("AB12"), cell_ref("1A")), (Some((0, 0)), Some((27, 11)), None));
        assert_eq!(cell_ref(&format!("{}1", "A".repeat(20))), None); // too many letters: no cell, no overflow
        let ss = xlsx_strings("<sst><si><t>이름</t></si><si><r><t>A</t></r><r><t>B</t></r></si></sst>");
        assert_eq!(ss, vec!["이름", "AB"]);
        let sheet = r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1" t="s"><v>1</v></c></row><row r="2"><c r="A2"><v>0.30000000000000004</v></c><c r="B2" t="inlineStr"><is><t>x</t></is></c></row>"#;
        let (all, more) = xlsx_rows(sheet, &ss, 100, 100);
        assert!(all == vec![vec!["이름", "", "AB"], vec!["0.3", "x"]] && !more);
        let (front, more) = xlsx_rows(sheet, &ss, 1, 2);
        assert!(front == vec![vec!["이름"]] && more); // limits, with values past them
        assert!(xlsx_rows(sheet, &ss, 2, 2).1); // C1 (third column) has a value
        assert!(xlsx_rows(sheet, &ss, 1, 3).1); // the inline string in row 2
    }

    // Excel's General format: short values as stored, long ones tidied, tiny or huge ones in E notation.
    #[test]
    fn tidy_number_rules() {
        let long_text = "not a number at all";
        let residual = format!("{:e}", 0.1 + 0.2 - 0.3).to_uppercase(); // what a formula leaves behind
        for (v, want) in [
            ("42", "42"),
            ("3.5", "3.5"),
            ("1E-20", "1E-20"),
            ("-7", "-7"),
            ("0.30000000000000004", "0.3"),
            ("45678.123456789012", "45678.123456789"),
            ("-0.1000000000000000055", "-0.1"),
            ("123456789012345", "123456789012345"),
            ("1234567890123456", "1234567890123456"),
            ("20261128123456789012", "20261128123456789012"), // an all-digit ID keeps every digit
            ("0001234567890123", "0001234567890123"),
            ("5.5511151231257827E-17", "5.55112E-17"),
            (residual.as_str(), "5.55112E-17"),
            ("-2.7755575615628914E-17", "-2.77556E-17"),
            ("1.2345678901234567E+19", "1.23457E+19"),
            ("1.0000000000000001E-12", "1E-12"),
            ("9.99999999E-10", "1E-09"), // rounding up carries into the exponent
            ("-0.0000000000000", "0"),
            (long_text, long_text),
            ("NaN", "NaN"),
            ("inf", "inf"),
            ("1.0000000000E+400", "1.0000000000E+400"),
        ] {
            assert_eq!(tidy_number(v), want, "{v}");
        }
        let sheet = r#"<row r="1"><c r="A1"><v>-2.7755575615628914E-17</v></c></row>"#;
        assert!(xlsx_rows(sheet, &[], 10, 10).0 == vec![vec!["-2.77556E-17"]]);
    }

    // Values past the row or column limit say "more"; cells only formatted out there do not.
    #[test]
    fn xlsx_limit_says_when_cells_left_out() {
        let rows = |n: usize| (1..=n).map(|r| format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c></row>"#)).collect::<String>();
        for (n, cut) in [(1999, false), (2000, false), (2001, true)] {
            let (r, more) = xlsx_rows(&rows(n), &[], 2000, 60);
            assert_eq!((r.len(), more), (n.min(2000), cut), "{n} rows");
        }
        let formatted = rows(2000) + r#"<row r="3000"><c r="A3000" s="1"/><c r="B3000" s="2"></c></row>"#;
        assert!(!xlsx_rows(&formatted, &[], 2000, 60).1);
        let wide = |col: &str, cell: &str| format!(r#"<row r="1"><c r="A1"><v>1</v></c><c r="{col}1"{cell}</row>"#);
        assert!(xlsx_rows(&wide("BI", "><v>61</v></c>"), &[], 2000, 60).1); // column 61
        assert!(!xlsx_rows(&wide("BH", "><v>60</v></c>"), &[], 2000, 60).1); // column 60 is shown
        assert!(xlsx_rows(&wide("BI", r#" t="inlineStr"><is><t>x</t></is></c>"#), &[], 2000, 60).1);
        assert!(!xlsx_rows(&wide("BI", r#" s="3"/>"#), &[], 2000, 60).1);
    }

    // Cell and row references are optional: cells without one go right of the one before, rows below.
    #[test]
    fn xlsx_cells_without_references() {
        let ss = xlsx_strings(r#"<x:sst xmlns:x="m"><x:si><x:t>이름</x:t></x:si><x:si/><x:si><x:r><x:t>A</x:t></x:r><x:r><x:t>B</x:t></x:r></x:si></x:sst>"#);
        assert_eq!(ss, vec!["이름", "", "AB"]); // an empty string keeps its index
        // as the OpenXML SDK writes a sheet when told no references: prefixed, none on rows or cells
        let sdk = r#"<?xml version="1.0"?><x:worksheet xmlns:x="m"><x:sheetData><x:row><x:c t="s"><x:v>0</x:v></x:c><x:c><x:v>5</x:v></x:c><x:c t="s"><x:v>2</x:v></x:c></x:row><x:row><x:c t="inlineStr"><x:is><x:t>a</x:t></x:is></x:c><x:c t="b"><x:v>1</x:v></x:c></x:row></x:sheetData></x:worksheet>"#;
        let r = xlsx_rows(sdk, &ss, 100, 100);
        assert!(r.0 == vec![vec!["이름", "5", "AB"], vec!["a", "TRUE"]] && !r.1);
        let plain = "<row><c><v>1</v></c><c><v>2</v></c></row><row/><row><c s=\"1\"/><c><v>3</v></c></row>";
        assert!(xlsx_rows(plain, &[], 100, 100).0 == vec![vec!["1", "2"], vec![], vec!["", "3"]]);
        // mixed: one without a reference follows the one before it, in that cell's row
        let mixed = r#"<row r="2"><c r="B2"><v>1</v></c><c><v>2</v></c><c r="E2"><v>3</v></c><c><v>4</v></c></row><row><c><v>5</v></c><c r="C7"><v>6</v></c><c><v>7</v></c></row>"#;
        let (m, _) = xlsx_rows(mixed, &[], 100, 100);
        assert!(m.len() == 7 && m[1] == vec!["", "1", "2", "", "3", "4"] && m[2] == vec!["5"] && m[6] == vec!["", "", "6", "7"]);
        // a row number that names no row: below the one before
        let bad_rows = r#"<row r="3"><c><v>1</v></c></row><row r="0"><c><v>2</v></c></row><row r="99999999999999999999999"><c><v>3</v></c></row><row r="x"><c><v>4</v></c></row>"#;
        assert!(xlsx_rows(bad_rows, &[], 100, 100).0[2..] == [vec!["1"], vec!["2"], vec!["3"], vec!["4"]]);
        // limits: values past them without references say "more"; only formatted cells there do not
        let three = "<row><c><v>1</v></c><c><v>2</v></c><c><v>3</v></c></row>";
        let r = xlsx_rows(three, &[], 10, 2);
        assert!(r.0 == vec![vec!["1", "2"]] && r.1);
        let r = xlsx_rows(&three.repeat(3), &[], 2, 10);
        assert!(r.0 == vec![vec!["1", "2", "3"]; 2] && r.1);
        assert!(!xlsx_rows("<row><c><v>1</v></c><c s=\"1\"/><c s=\"2\"></c></row>", &[], 10, 1).1);
        // other elements are not cells or rows; a broken cell ends at the next one
        let around = r#"<cols><col min="1" max="2" width="9"/></cols><sheetData><row><c><v>1</v></c><c><v>2</v><c><v>3</v></row></sheetData><conditionalFormatting sqref="A1"><cfRule type="expression"><formula>A1&gt;0</formula></cfRule></conditionalFormatting><rowBreaks count="1"><brk id="1"/></rowBreaks><colBreaks count="1"><brk id="2"/></colBreaks><!-- <c><v>9</v></c> -->"#;
        let r = xlsx_rows(around, &[], 100, 100);
        assert!(r.0 == vec![vec!["1", "2", "3"]] && !r.1);
        // a comment is skipped whole, even with a '>' before the cell inside it
        let r = xlsx_rows(r#"<row><c><v>1</v></c><!-- a>b <c><v>9</v></c> --><c><v>2</v></c></row><!-- x>y <row><c><v>8</v></c></row> -->"#, &[], 100, 100);
        assert!(r.0 == vec![vec!["1", "2"]] && !r.1);
        // a column near the end of numbers: the cell after it is past the limit, not a panic or column 0
        let far = format!(r#"<row r="1"><c r="{}1"><v>1</v></c><c><v>2</v></c></row>"#, "Z".repeat(13));
        let r = xlsx_rows(&far, &[], 100, 100);
        assert!(r.0.is_empty() && r.1);
    }

    // The preview's header and notes say when only the front of a file is shown.
    #[test]
    fn preview_cut_words() {
        assert_eq!(pages_label(50, 312, true), "312쪽 · 앞 50쪽만 미리보기");
        assert_eq!(pages_label(50, 312, false), "312 pages · first 50 previewed");
        assert_eq!((pages_label(12, 12, true), pages_label(50, 50, false)), ("12쪽".into(), "50 pages".into()));
        assert_eq!(pages_note(50, 312, true), "앞 50쪽까지만 미리보기 (전체 312쪽)");
        assert_eq!(pages_note(50, 312, false), "Only the first 50 pages are previewed (312 in all)");
        assert_eq!((lines_label(120, false, true), lines_label(120, false, false)), ("120줄".into(), "120 lines".into()));
        assert_eq!((lines_label(8000, true, true), lines_label(8000, true, false)), ("8000+줄".into(), "8000+ lines".into()));
        assert_eq!(lines_label(TEXT_LINES, false, true), "40000줄");
        assert_eq!(lines_label(60000, false, true), "60000줄 · 앞 40000줄만");
        assert_eq!(lines_label(60000, true, false), "60000+ lines · first 40000 shown");
        assert_eq!((tail_label(812, true), tail_label(812, false)), ("끝부분 812줄".into(), "last 812 lines".into()));
        for (tail, lines, key, en, ko) in [
            (false, true, false, "… only the first 40000 lines are shown", "… 앞 40000줄만 표시"),
            (false, true, true, "… only the first 40000 lines are shown · End: the end of the file", "… 앞 40000줄만 표시 · End: 파일 끝 보기"),
            (false, false, false, "… only the first 512 KB is shown", "… 앞부분 512 KB만 표시"),
            (false, false, true, "… only the first 512 KB is shown · End: the end of the file", "… 앞부분 512 KB만 표시 · End: 파일 끝 보기"),
            (true, false, true, "… only the last 512 KB is shown · Home: from the start", "… 끝부분 512 KB만 표시 · Home: 처음부터"),
            (true, true, true, "… only the last 40000 lines are shown · Home: from the start", "… 끝 40000줄만 표시 · Home: 처음부터"),
        ] {
            assert_eq!((cut_note(tail, lines, key, false), cut_note(tail, lines, key, true)), (en.into(), ko.into()));
        }
        assert_eq!((rows_label(2000, true, true), rows_label(2000, true, false)), ("2000+행".into(), "2000+ rows".into()));
        assert_eq!((rows_label(1999, false, true), rows_label(1999, false, false)), ("1999행".into(), "1999 rows".into()));
    }

    #[test]
    fn mail_and_html() {
        assert_eq!(mime_words("=?UTF-8?B?7JWI64WV?= =?utf-8?Q?_hi?= there"), "안녕 hi there");
        assert_eq!(mime_words("=?ks_c_5601-1987?B?x9Gx2w==?="), "한글");
        let eml = b"Subject: =?UTF-8?B?7JWI64WV?=\r\nFrom: a@b.c\r\nContent-Type: multipart/alternative; boundary=\"XX\"\r\n\r\n--XX\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>html</p>\r\n--XX\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n=EC=95=88 plain=\r\n text\r\n--XX\r\nContent-Type: application/pdf; name=\"r.pdf\"\r\nContent-Disposition: attachment; filename=\"r.pdf\"\r\n\r\nJVBE\r\n--XX--\r\n";
        let t = eml_text(eml, true);
        assert!(t.starts_with("제목: 안녕\n보낸 사람: a@b.c\n첨부: r.pdf\n\n"), "{t}");
        assert!(t.ends_with("안 plain text"), "{t}");
        let h = html_text("<html><head><title>x</title></head><body><script>var a;</script><h1>Title</h1><p>a &amp; b</p><ul><li>one</li></ul></body></html>");
        assert_eq!(h, "Title\n\na & b\n\n• one"); // blocks a blank line apart
    }

    // Crafted files a preview must survive quickly: deep MIME nesting, "&&&&…", unclosed =? words, many script
    // blocks, one huge shared string behind every cell.
    #[test]
    fn hostile_documents() {
        let t0 = Instant::now();
        let mut eml = String::from("Subject: x\r\nContent-Type: multipart/mixed; boundary=L00000\r\n\r\n");
        for k in 0..20_000 {
            eml += &format!("--L{k:05}\r\nContent-Type: multipart/mixed; boundary=L{:05}\r\n\r\n", k + 1);
        }
        let t = eml_text(eml.as_bytes(), false); // used to overflow the stack and take Grids down
        assert!(t.starts_with("Subject: x"), "{t}");
        let amp = "&".repeat(300_000) + "amp;";
        assert_eq!(unescape(&amp), "&".repeat(300_000));
        let open = "=?a?b?x ".repeat(50_000);
        assert_eq!(mime_words(&open), open);
        assert_eq!(mime_words("=?UTF-8?B?7JWI64WV?= =?x"), "안녕=?x"); // as before: the space after a word goes
        let html = "<script>a</SCRIPT>b".repeat(50_000);
        assert_eq!(html_text(&html), "b".repeat(50_000));
        assert_eq!((find_ci("ab</ScRiPt", "</script"), find_ci("ab", "</script"), find_ci("가</a", "</a")), (Some(2), None, Some(3)));
        let ss = vec!["A".repeat(16 << 20)];
        let sheet = (1..=2000).map(|r| format!(r#"<c r="A{r}" t="s"><v>0</v></c>"#)).collect::<String>();
        let (rows, _) = xlsx_rows(&sheet, &ss, 2000, 60); // was 2000 copies of 16 MB
        assert!(rows.len() == 2000 && rows.iter().all(|r| r[0].len() == CELL_MAX));
        assert!(t0.elapsed() < Duration::from_secs(20), "{:?}", t0.elapsed());
    }

    // A mail whose body is text/plain under n multiparts, each with its own fixed-width boundary.
    fn nested_eml(n: usize) -> Vec<u8> {
        let mut m = String::from("Subject: deep\r\nContent-Type: multipart/mixed; boundary=\"b00000\"\r\n\r\n");
        for i in 1..n {
            m += &format!("--b{:05}\r\nContent-Type: multipart/mixed; boundary=\"b{i:05}\"\r\n\r\n", i - 1);
        }
        m += &format!("--b{:05}\r\nContent-Type: text/plain\r\n\r\ndeep body\r\n", n - 1);
        for i in (0..n).rev() {
            m += &format!("--b{i:05}--\r\n");
        }
        m.into_bytes()
    }

    #[test]
    fn mail_nesting() {
        // thousands deep used to run the preview worker's stack out and end Grids
        let t = eml_text(&nested_eml(20_000), true);
        assert!(t.starts_with("제목: deep\n") && !t.contains("deep body"), "{}", &t[..t.len().min(200)]);
        assert!(eml_text(&nested_eml(16), false).ends_with("deep body"));
        assert!(!eml_text(&nested_eml(17), false).contains("deep body"));
        // an ordinary mail: mixed > related > alternative, a picture inside and a file attached
        let eml = b"Subject: hi\r\nContent-Type: multipart/mixed; boundary=\"M\"\r\n\r\n--M\r\nContent-Type: multipart/related; boundary=\"R\"\r\n\r\n--R\r\nContent-Type: multipart/alternative; boundary=\"A\"\r\n\r\n--A\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nplain body\r\n--A\r\nContent-Type: text/html\r\n\r\n<p>html</p>\r\n--A--\r\n--R\r\nContent-Type: image/png; name=\"logo.png\"\r\n\r\niVBO\r\n--R--\r\n--M\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"r.pdf\"\r\n\r\nJVBE\r\n--M--\r\n";
        let t = eml_text(eml, false);
        assert!(t.starts_with("Subject: hi\nAttachments: logo.png, r.pdf\n\n") && t.ends_with("plain body"), "{t}");
    }

    #[test]
    fn peek_fail_card() {
        let req = |p: &str| Some(PeekReq { path: p.into(), w: 10, h: 10, hwnd: 0, plain: false, fetch: false, tail: false });
        let card = || Peeked { body: Body::Card { icon: None, rows: Vec::new() }, icon: -1, meta: Vec::new(), cloud: false };
        let pages = || Peeked { body: Body::Pages { pages: Vec::new(), total: 3, all: 3 }, icon: -1, meta: Vec::new(), cloud: false };
        let mut j = PeekJob::new();
        j.want(req("a"));
        let a = j.gen;
        j.want(req("b"));
        assert!(!j.fail(a, card()) && j.done.is_none()); // left already
        assert!(j.publish(j.gen, pages()));
        assert!(!j.fail(j.gen, card()) && matches!(j.done, Some(Peeked { body: Body::Pages { .. }, .. }))); // first page stays
        j.want(req("c"));
        assert!(j.fail(j.gen, card()) && matches!(j.done, Some(Peeked { body: Body::Card { .. }, .. })));
    }

    #[test]
    fn peek_gif_frame_only_for_the_item_shown() {
        let pic = |v| Pix { w: 1, h: 1, bgra: vec![v; 4] };
        let made = |body| Peeked { body, icon: -1, meta: Vec::new(), cloud: false };
        let first = |j: &PeekJob| match &j.done {
            Some(Peeked { body: Body::Pic(p), .. }) => Some(p.bgra[0]),
            _ => None,
        };
        let mut j = PeekJob::new();
        j.want(None);
        let old = j.gen;
        assert!(!j.swap_pic(old, pic(1)) && j.done.is_none()); // nothing up yet
        assert!(j.publish(old, made(Body::Pic(pic(1)))) && j.swap_pic(old, pic(2)));
        assert_eq!(first(&j), Some(2));
        j.want(None);
        assert!(j.publish(j.gen, made(Body::Pic(pic(3)))));
        assert!(!j.swap_pic(old, pic(4))); // left already
        assert_eq!(first(&j), Some(3));
    }

    #[test]
    fn peek_tile_only_for_the_folder_shown() {
        let pic = || Some(Pix { w: 1, h: 1, bgra: vec![0; 4] });
        let list = || {
            let tiles = (0..2).map(|row| Tile { row, pic: TilePic::Wait }).collect();
            Peeked { body: Body::List { head: String::new(), rows: Vec::new(), icons: Vec::new(), tiles }, icon: -1, meta: Vec::new(), cloud: false }
        };
        let state = |j: &PeekJob| -> String {
            let Some(Peeked { body: Body::List { tiles, .. }, .. }) = &j.done else { return String::new() };
            tiles.iter().map(|t| match t.pic { TilePic::Wait => 'w', TilePic::Made(_) => 'm', TilePic::Missing => '-' }).collect()
        };
        let mut j = PeekJob::new();
        j.want(None);
        let old = j.gen;
        assert!(!j.add_tile(old, 0, pic())); // nothing up yet
        assert!(j.publish(old, list()) && j.add_tile(old, 1, pic()) && j.add_tile(old, 0, None) && !j.add_tile(old, 2, pic()));
        assert_eq!(state(&j), "-m");
        j.want(None);
        assert!(j.publish(j.gen, list()) && !j.add_tile(old, 0, pic())); // left already
        assert_eq!(state(&j), "ww");
    }

    #[test]
    fn peek_tile_grid() {
        for dpi in [96, 144, 192] {
            for width in [60, 300, 500, 968, 1001].map(|w| w * dpi / 96) {
                let (cells, height) = tile_grid(width, 12, dpi);
                assert_eq!((cells.len(), cells[0].left, cells[0].top), (12, 0, 0));
                assert_eq!(cells.iter().map(|c| c.right).max(), Some(width)); // as wide as the list
                for (i, a) in cells.iter().enumerate() {
                    assert!(a.left >= 0 && a.left < a.right && a.top < a.bottom && a.bottom < height, "{dpi} {width} {i}");
                    for b in &cells[i + 1..] {
                        assert!(a.right < b.left || b.right < a.left || a.bottom < b.top, "{dpi} {width} {i}");
                    }
                }
            }
            assert!(tile_grid(200 * dpi / 96, 5, dpi).0.iter().all(|c| c.left == 0)); // narrow: one column
        }
        assert_eq!(tile_grid(968, 0, 96), (Vec::new(), 0)); // no grid: the list stays at the top
        assert_eq!(tile_grid(968, 7, 96).1, tile_grid(968, 12, 96).1); // two rows of six
    }

    #[test]
    fn peek_tile_fills_its_cell() {
        let cell = RECT { left: 10, top: 20, right: 160, bottom: 132 };
        for (w, h) in [(270, 180), (151, 270), (270, 20), (20, 270), (150, 112), (16, 16)] {
            let r = cover_crop(w, h, cell);
            let (dw, dh) = (r.right - r.left, r.bottom - r.top);
            assert!(r.left <= 10 && r.top <= 20 && r.right >= 160 && r.bottom >= 132 && (dw == 150 || dh == 112), "{w} x {h}: {r:?}");
            assert!((dw * h - dh * w).abs() <= w.max(h), "{w} x {h}: {r:?}"); // its own proportions
            assert!((r.left + r.right - 170).abs() <= 1 && (r.top + r.bottom - 152).abs() <= 1, "{w} x {h}: {r:?}");
            assert_eq!(cover_crop(dw, dh, cell), r); // shrunk to that size, it is painted without scaling
        }
    }

    // F3's kept pictures: at most KEPT_MAX, the neighbours make room last, a step onto one shows it at once.
    #[test]
    fn peek_keeps_pictures() {
        let req = |p: &str| PeekReq { path: p.into(), w: 10, h: 10, hwnd: 0, plain: false, fetch: false, tail: false };
        let made = |v: u8| Peeked { body: Body::Pic(Pix { w: 1, h: 1, bgra: vec![v; 4] }), icon: -1, meta: Vec::new(), cloud: false };
        let kept = |p: &str, v: u8| Kept { path: p.into(), w: 10, h: 10, stamp: (v as u64, 1), made: made(v) };
        let up = |j: &PeekJob| match &j.done {
            Some(Peeked { body: Body::Pic(p), .. }) => Some(p.bgra[0]),
            _ => None,
        };
        let names = |j: &PeekJob| j.kept.iter().map(|k| k.path.clone()).collect::<Vec<_>>();
        let list = |ps: &[&str]| ps.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        let mut j = PeekJob::new();
        j.want(Some(req("b")));
        assert!(j.publish(j.gen, made(2)));
        j.stamp = Some((2, 1));
        j.look_ahead(j.gen, list(&["c", "b", "a"])); // never the one shown
        assert_eq!(j.ahead, ["c", "a"]);
        assert!(j.made_ahead(kept("c", 3)).is_none() && j.made_ahead(kept("a", 1)).is_none());
        j.want(Some(req("c")));
        assert!(up(&j) == Some(3) && j.stamp == Some((3, 1)) && j.ahead.is_empty()); // at once; the old neighbours are off
        assert_eq!(names(&j), ["a", "b"]); // the one left is kept, the one shown moved out
        // b, a neighbour kept already, isn't made again and outlives the others
        j.look_ahead(j.gen, list(&["d", "b"]));
        assert_eq!(j.ahead, ["d"]);
        assert!(j.made_ahead(kept("d", 4)).is_none() && j.made_ahead(kept("x", 9)).is_none());
        assert_eq!(names(&j), ["b", "d", "x"]);
        j.look_ahead(j.gen, list(&["b"]));
        assert_eq!(names(&j), ["d", "x", "b"]);
        j.look_ahead(j.gen - 1, list(&["z"])); // an item left already
        assert!(j.ahead.is_empty());
        // another size, or a download asked for: made anew
        j.want(Some(PeekReq { w: 20, ..req("b") }));
        assert!(j.done.is_none());
        j.want(Some(PeekReq { fetch: true, ..req("b") }));
        assert!(j.done.is_none());
        // stepped onto while it was being made, in a popup opened since: up as soon as it is, and that popup is told
        j.want(Some(PeekReq { hwnd: 7, ..req("e") }));
        assert_eq!(j.made_ahead(kept("e", 5)), Some((j.gen, 7)));
        assert_eq!(up(&j), Some(5));
        // the file is the same, then changed: that picture isn't kept, so asking again makes it anew
        assert!(!j.stale(j.gen, Some((5, 1))) && !j.stale(j.gen - 1, None));
        assert!(j.stale(j.gen, Some((5, 2))));
        j.want(Some(req("e")));
        assert!(j.done.is_none() && !names(&j).contains(&"e".to_string()));
        // closed: nothing stays, and one still being made then is dropped
        assert!(!j.kept.is_empty());
        j.want(None);
        assert!(j.kept.is_empty() && j.made_ahead(kept("f", 6)).is_none() && j.kept.is_empty());
    }

    #[test]
    fn peek_ahead_only_still_pictures_here() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_OFFLINE};
        assert!(worth_ahead(r"C:\p\a.jpg", r"c:\p\B.HEIC") && worth_ahead(r"\\nas\p\a.jpg", r"\\NAS\p\b.cr2"));
        for other in [r"C:\p\b.gif", r"C:\p\b.mp4", r"C:\p\b.txt", r"D:\p\b.jpg", r"\\nas\p\b.jpg"] {
            assert!(!worth_ahead(r"C:\p\a.jpg", other), "{other}");
        }
        let d = std::env::temp_dir().join(format!("grids-ahead-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a.jpg");
        std::fs::write(&f, "12345").unwrap();
        let path = f.to_string_lossy().into_owned();
        unsafe {
            let first = pic_stamp(&path);
            assert_eq!(first.map(|s| s.0), Some(5));
            std::fs::write(&f, "123456").unwrap();
            assert!(pic_stamp(&path).is_some_and(|s| Some(s) != first), "a changed file reads differently");
            SetFileAttributesW(&HSTRING::from(path.as_str()), FILE_ATTRIBUTE_OFFLINE).unwrap();
            assert!(pic_stamp(&path).is_none(), "online-only: never read ahead");
            SetFileAttributesW(&HSTRING::from(path.as_str()), FILE_ATTRIBUTE_NORMAL).unwrap();
            assert!(pic_stamp(&d.to_string_lossy()).is_none(), "a folder");
        }
        _ = std::fs::remove_dir_all(&d);
    }

    // The worker: the item asked for, then its zoom, then the neighbours one at a time; a new item goes before the
    // neighbour still waiting, and one that panics is not tried again.
    #[test]
    fn peek_ahead_goes_last() {
        static JOB: Mutex<PeekJob> = Mutex::new(PeekJob::new());
        static WAKE: Condvar = Condvar::new();
        static QUIT: AtomicBool = AtomicBool::new(false);
        static RELAY: WorkerRelay = WorkerRelay::new();
        fn nop(_: usize) {}
        let req = |p: &str| Some(PeekReq { path: p.into(), w: 10, h: 10, hwnd: 0, plain: false, fetch: true, tail: false });
        let served = RefCell::new(Vec::new());
        assert!(RELAY.ensure_at(0, Some(None), nop));
        {
            let mut j = JOB.lock().unwrap();
            j.want(req("a"));
            let z = Sharp { gen: j.gen, pdf: false, pages: vec![0], w: 20, h: 20 };
            j.want_sharp(Some(z));
            j.ahead = vec!["boom".into(), "c".into(), "never".into()];
        }
        let serve = |gen: Option<usize>, zoom: Option<(u64, Sharp)>, r: &PeekReq, _: &dyn Fn() -> bool| {
            served.borrow_mut().push((r.path.clone(), gen.is_some(), zoom.is_some(), r.fetch));
            let mut j = JOB.lock().unwrap_or_else(|e| e.into_inner());
            match r.path.as_str() {
                "boom" => panic!("test: a neighbour fails"),
                "c" => j.want(req("d")), // stepped on meanwhile
                "d" => QUIT.store(true, Ordering::Relaxed),
                _ => {}
            }
        };
        peek_loop(&JOB, &WAKE, &QUIT, &RELAY, 1, serve, |_, _| panic!("a neighbour that failed shows no card"));
        // path, a new item, a zoom, may download
        let want = [("a", true, false, true), ("a", false, true, true), ("boom", false, false, false), ("c", false, false, false), ("d", true, false, true)];
        assert_eq!(*served.borrow(), want.map(|(p, g, z, f)| (p.to_string(), g, z, f)));
    }

    #[test]
    fn cloud_only_attributes() {
        assert!(!cloud_only(0x20)); // archive: on this PC
        assert!(cloud_only(0x20 | 0x40_0000)); // RECALL_ON_DATA_ACCESS: OneDrive "online-only"
        assert!(cloud_only(0x4_0000)); // RECALL_ON_OPEN
        assert!(cloud_only(0x1000)); // OFFLINE
        assert!(!cloud_only(0x10 | 0x40_0000)); // a folder is listed, not downloaded
        assert!(!cloud_only(0x400 | 0x80000 | 0x20)); // reparse point + pinned, downloaded already
        let p = Pix { w: 4, h: 2, bgra: vec![200; 32] };
        let s = shrink(&p, 2);
        assert!(s.w == 2 && s.h == 1 && s.bgra.iter().all(|&b| b == 200));
        // a 48 px icon in a 256 px square's corner, versus one drawn out to the edge
        let mut j = Pix { w: 256, h: 256, bgra: vec![0; 256 * 256 * 4] };
        j.bgra[(47 * 256 + 47) * 4 + 3] = 255;
        assert!(opaque_within(&j, 48));
        j.bgra[(200 * 256 + 10) * 4 + 3] = 255;
        assert!(!opaque_within(&j, 48));
        assert!(!opaque_within(&Pix { w: 256, h: 256, bgra: vec![0; 256 * 256 * 4] }, 48)); // nothing drawn
        let long = format!(r"C:\{}\a.txt", "d".repeat(300));
        assert_eq!(long_path(&long), format!(r"\\?\{long}"));
        assert_eq!(long_path(&format!(r"\\srv\s\{}", "d".repeat(300))), format!(r"\\?\UNC\srv\s\{}", "d".repeat(300)));
        assert_eq!(long_path(r"C:\short.txt"), r"C:\short.txt");
    }

    // An online-only file's preview reads nothing until Enter asks for it.
    #[test]
    fn peek_cloud_card() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_OFFLINE};
        let d = std::env::temp_dir().join(format!("grids-cloud-{}", std::process::id()));
        _ = std::fs::create_dir_all(&d);
        let f = d.join("note.txt");
        std::fs::write(&f, "hello cloud").unwrap();
        let path = f.to_string_lossy().into_owned();
        let req = |fetch| PeekReq { path: path.clone(), w: 100, h: 100, hwnd: 0, plain: false, fetch, tail: false };
        let text = |b: &Body| matches!(b, Body::Text { text, .. } if text.contains("hello cloud"));
        unsafe {
            assert!(text(&content(&req(false))), "a local file is read as before");
            SetFileAttributesW(&HSTRING::from(path.as_str()), FILE_ATTRIBUTE_OFFLINE).unwrap();
            assert!(online(&req(false)).is_some() && online(&req(true)).is_none());
            let card = content(&req(false));
            assert!(matches!(&card, Body::Card { rows, .. } if rows[0].1.contains("Enter") && rows.iter().any(|r| r.1 == "11 B")), "the card, not the text");
            let (_, m) = meta(&path, &card, online(&req(false)).as_ref());
            assert!(m.iter().any(|s| s == "Online-only" || s == "온라인 전용"), "{m:?}");
            assert!(text(&content(&req(true))), "Enter: read it");
            SetFileAttributesW(&HSTRING::from(path.as_str()), FILE_ATTRIBUTE_NORMAL).unwrap();
        }
        _ = std::fs::remove_dir_all(&d);
    }

    // The status line's size tells the online-only bytes apart, from the attributes alone.
    #[test]
    fn size_cloud_bytes() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_OFFLINE};
        // a file's own handle: 0x4_0000 is FILE_ATTRIBUTE_EA there, not RECALL_ON_OPEN
        assert!(held_cloud_only(0x20 | 0x40_0000) && held_cloud_only(0x1000));
        assert!(!held_cloud_only(0x20 | 0x4_0000) && !held_cloud_only(0x10 | 0x40_0000));
        let d = std::env::temp_dir().join(format!("grids-size-cloud-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        let (cold, warm) = (d.join("sub").join("cold.bin"), d.join("warm.bin"));
        std::fs::write(&cold, [0u8; 300]).unwrap();
        std::fs::write(&warm, [0u8; 20]).unwrap();
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let set = |p: &Path, a| unsafe { SetFileAttributesW(&HSTRING::from(s(p).as_str()), a) }.unwrap();
        let never = || false;
        let mut quiet = |_, _| {};
        let mut quiet3 = |_, _, _| {};
        assert_eq!(dir_bytes_cloud(&d, &never, &never, &mut quiet), Some((320, false, 0)));
        set(&cold, FILE_ATTRIBUTE_OFFLINE);
        assert_eq!(dir_bytes_cloud(&d, &never, &never, &mut quiet), Some((320, false, 300)));
        assert_eq!(dir_bytes(&d, &never, &never, &mut quiet), Some((320, false))); // all of it: what the usage window tells apart (URow's bytes + cloud)
        assert_eq!(dir_bytes_cloud(&cold, &never, &never, &mut quiet), Some((300, false, 300)));
        assert_eq!(sel_kind(&s(&cold)), SelKind::File(300, true));
        assert_eq!(sel_bytes(&[s(&cold), s(&warm)], &never, &never, &mut quiet3), Some((320, false, false, 300)));
        assert_eq!(sel_bytes(&[s(&d)], &never, &never, &mut quiet3), Some((320, false, true, 300)));
        set(&cold, FILE_ATTRIBUTE_NORMAL);
        _ = std::fs::remove_dir_all(&d);
    }

    // Over SIZE_AGAIN_MAX files of one folder are summed from its listing, with the same result as opening each.
    #[test]
    fn size_from_one_listing() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_OFFLINE};
        let d = std::env::temp_dir().join(format!("grids-size-listed-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("sub").join("in.bin"), [0u8; 5]).unwrap();
        let s = |name: &str| d.join(name).to_string_lossy().into_owned();
        let mut files: Vec<String> = (0..150).map(|k| s(&format!("f{k}.bin"))).collect();
        for (k, f) in files.iter().enumerate() {
            std::fs::write(f, vec![0u8; k + 1]).unwrap();
            if k % 10 == 0 {
                unsafe { SetFileAttributesW(&HSTRING::from(f.as_str()), FILE_ATTRIBUTE_OFFLINE) }.unwrap();
            }
        }
        let (mut total, mut cloud) = (0, 0);
        for f in &files {
            let SelKind::File(n, c) = sel_kind(f) else { panic!("{f}") };
            (total, cloud) = (total + n, cloud + if c { n } else { 0 });
        }
        assert!(cloud > 0 && cloud < total);
        let never = || false;
        let mut quiet = |_, _, _| {};
        let looks = std::cell::Cell::new(0);
        let count = || {
            looks.set(looks.get() + 1);
            true
        };
        // up to the limit nothing is listed
        assert!(listed_sizes(&files[..SIZE_AGAIN_MAX], &count, &mut || {}).unwrap().is_empty());
        assert_eq!(looks.get(), 0);
        // files only: the folder and the gone path are left to sel_kind
        files.push(s("gone.bin"));
        let mut all = files.clone();
        all.push(s("sub"));
        let listed = listed_sizes(&all, &count, &mut || {}).unwrap();
        assert_eq!(listed.len(), 150);
        for f in &all[..150] {
            let p = Path::new(f);
            let (n, c) = listed[&(p.parent().unwrap(), p.file_name().unwrap())];
            assert_eq!(SelKind::File(n, c), sel_kind(f));
        }
        assert_eq!(sel_bytes(&all, &never, &never, &mut quiet), Some((total + 5, true, true, cloud)));
        // cancelled halfway through the listing
        let listing = looks.get();
        assert!(listing > 150);
        looks.set(0);
        let cancel = || count() && looks.get() > 60;
        assert_eq!(sel_bytes(&files, &cancel, &never, &mut quiet), None);
        assert_eq!(looks.get(), 61);
        // no file is opened: gone right after the listing, they still count
        looks.set(0);
        let wipe = || {
            if count() && looks.get() == listing + 1 {
                std::fs::remove_dir_all(&d).unwrap();
            }
            false
        };
        assert_eq!(sel_bytes(&files, &wipe, &never, &mut quiet), Some((total, true, false, cloud)));
        assert!(!d.exists());
    }

    #[test]
    fn peek_worker_survives_panic() {
        use std::sync::mpsc;
        static JOB: Mutex<PeekJob> = Mutex::new(PeekJob::new());
        static WAKE: Condvar = Condvar::new();
        static QUIT: AtomicBool = AtomicBool::new(false);
        let lock = || JOB.lock().unwrap_or_else(|e| e.into_inner());
        let (tx, rx) = mpsc::channel::<usize>();
        let told = tx.clone();
        // quit and join even when a wait or a check below fails, so no worker outlives the test
        struct Stop(Option<std::thread::JoinHandle<()>>);
        impl Drop for Stop {
            fn drop(&mut self) {
                {
                    let _j = JOB.lock().unwrap_or_else(|e| e.into_inner()); // set under the lock, so the worker can't miss the wake between its check and its wait
                    QUIT.store(true, Ordering::Relaxed);
                }
                WAKE.notify_all();
                if let Some(w) = self.0.take() {
                    let ended = w.join();
                    if !std::thread::panicking() {
                        ended.expect("the worker ends on quit");
                    }
                }
            }
        }
        // worker 1 is the relay's owner (the relay's own thread does nothing); this test runs it on its own thread
        static RELAY: WorkerRelay = WorkerRelay::new();
        fn nop(_: usize) {}
        assert!(RELAY.ensure_at(0, Some(None), nop));
        let worker = Stop(Some(std::thread::spawn(move || {
            let serve = move |gen: Option<usize>, _: Option<(u64, Sharp)>, r: &PeekReq, _: &dyn Fn() -> bool| {
                let Some(gen) = gen else { return };
                let mut j = JOB.lock().unwrap_or_else(|e| e.into_inner());
                if r.path == "boom" {
                    panic!("test: a preview fails with the lock held");
                }
                if j.publish(gen, Peeked { body: Body::Text { text: r.path.clone(), kind: TextKind::Plain, cut: false }, icon: -1, meta: Vec::new(), cloud: false }) {
                    drop(j);
                    _ = tx.send(gen);
                }
            };
            peek_loop(&JOB, &WAKE, &QUIT, &RELAY, 1, serve, move |gen, _| _ = told.send(gen));
        })));
        let want = |p: &str| {
            lock().want(Some(PeekReq { path: p.into(), w: 10, h: 10, hwnd: 0, plain: false, fetch: false, tail: false }));
            WAKE.notify_one();
        };
        want("boom");
        let g = rx.recv_timeout(Duration::from_secs(5)).expect("the failed item is told");
        {
            let j = lock();
            assert!(JOB.is_poisoned() && j.gen == g);
            assert!(matches!(&j.done, Some(Peeked { body: Body::Card { rows, .. }, .. }) if rows.len() == 1), "failure card");
        }
        want("ok"); // the same worker carries on
        let g = rx.recv_timeout(Duration::from_secs(5)).expect("the next item is made");
        {
            let j = lock();
            assert!(j.gen == g && matches!(&j.done, Some(Peeked { body: Body::Text { text, .. }, .. }) if text == "ok"));
        }
        drop(worker); // quits, joins and checks the worker ended cleanly
    }

    // F3 on a share that hangs: once the worker is stuck there past STUCK_MS, another drive's file is made by a
    // fresh worker; a file on the hung share waits (no fresh thread to hang there too) and is made once the share
    // answers; the worker left behind publishes nothing and ends.
    #[test]
    fn peek_relay_leaves_a_hung_share_behind() {
        static JOB: Mutex<PeekJob> = Mutex::new(PeekJob::new());
        static WAKE: Condvar = Condvar::new();
        static QUIT: AtomicBool = AtomicBool::new(false);
        static RELAY: WorkerRelay = WorkerRelay::new();
        static HUNG: Mutex<bool> = Mutex::new(true); // z: hangs while true
        static BACK: Condvar = Condvar::new();
        static MADE: Mutex<Vec<(String, bool, bool)>> = Mutex::new(Vec::new()); // path, mine() when made, published
        static ENTERED: Mutex<Vec<String>> = Mutex::new(Vec::new());
        fn g<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
            m.lock().unwrap_or_else(|e| e.into_inner())
        }
        fn serve(gen: Option<usize>, _: Option<(u64, Sharp)>, r: &PeekReq, mine: &dyn Fn() -> bool) {
            let Some(gen) = gen else { return };
            g(&ENTERED).push(r.path.clone());
            if r.path.starts_with("z:") {
                let mut h = g(&HUNG);
                while *h {
                    h = BACK.wait(h).unwrap_or_else(|e| e.into_inner());
                }
            }
            let ok = mine();
            let up = ok && g(&JOB).publish(gen, Peeked { body: Body::Text { text: r.path.clone(), kind: TextKind::Plain, cut: false }, icon: -1, meta: Vec::new(), cloud: false });
            g(&MADE).push((r.path.clone(), ok, up));
        }
        fn work(me: usize) {
            peek_loop(&JOB, &WAKE, &QUIT, &RELAY, me, serve, |_, _| {});
        }
        // the share answers and every worker quits even when a check below fails
        struct Stop;
        impl Drop for Stop {
            fn drop(&mut self) {
                *g(&HUNG) = false;
                BACK.notify_all();
                {
                    let _j = g(&JOB);
                    QUIT.store(true, Ordering::Relaxed);
                }
                WAKE.notify_all();
            }
        }
        let _stop = Stop;
        let want = |p: &str| {
            g(&JOB).want(Some(PeekReq { path: p.into(), w: 10, h: 10, hwnd: 0, plain: false, fetch: false, tail: false }));
            WAKE.notify_all();
        };
        let until = |f: &dyn Fn() -> bool| (0..500).any(|_| f() || (std::thread::sleep(Duration::from_millis(10)), false).1);
        let shown = || match &g(&JOB).done {
            Some(Peeked { body: Body::Text { text, .. }, .. }) => Some(text.clone()),
            _ => None,
        };
        let (z, c) = (vol_key(r"z:\a"), vol_key(r"c:\b"));

        assert!(RELAY.ensure_at(0, Some(z.clone()), work)); // worker 1
        want(r"z:\a");
        assert!(until(&|| RELAY.busy_for(&z).is_some()), "worker 1 hangs on z:");
        want(r"c:\b");
        assert!(RELAY.ensure_at(relay_ms() + STUCK_MS + 1, Some(c), work), "worker 2 takes over");
        assert!(until(&|| shown().as_deref() == Some(r"c:\b")), "another drive's file is made meanwhile");
        // the place left behind is told at once; the owner's own long call only past PEEK_HUNG_MS, never a download
        assert!(RELAY.blocked(&z) && peek_hung(RELAY.blocked(&z), RELAY.busy_for(&z), false));
        assert!(!peek_hung(false, None, false) && !peek_hung(false, Some(STUCK_MS + 1), false));
        assert!(peek_hung(false, Some(PEEK_HUNG_MS + 1), false) && !peek_hung(false, Some(PEEK_HUNG_MS + 1), true));

        want(r"z:\c"); // the hung share again: it waits
        assert!(!RELAY.ensure_at(relay_ms() + 99_000, Some(z.clone()), work), "no fresh thread for the hung share");
        std::thread::sleep(Duration::from_millis(200));
        assert!(!g(&ENTERED).iter().any(|p| p == r"z:\c") && shown().is_none());

        *g(&HUNG) = false; // z: answers again
        BACK.notify_all();
        assert!(until(&|| shown().as_deref() == Some(r"z:\c")), "the owner makes it once the share is back");
        assert!(!RELAY.blocked(&z));
        // serve records into MADE only after it publishes: wait for that record too
        assert!(until(&|| g(&MADE).iter().any(|m| m.0 == r"z:\c")), "z:\\c is recorded");
        let made = g(&MADE).clone();
        assert!(made.contains(&(r"z:\a".into(), false, false)), "the worker left behind posts nothing: {made:?}");
        assert!(made.contains(&(r"c:\b".into(), true, true)) && made.contains(&(r"z:\c".into(), true, true)), "{made:?}");
        assert_eq!(g(&ENTERED).iter().filter(|p| *p == r"z:\c").count(), 1);
    }

    #[test]
    fn markdown_lines() {
        let l = md_lines("# T\n\nsome **bold** `x`\n- a\n  - b\n> q\n```\ncode **\n```\n---");
        let styles: Vec<Style> = l.iter().map(|x| x.1).collect();
        use Style::*;
        assert_eq!(styles, vec![H1, Plain, Plain, Bullet, Bullet, Quote, Mono, Rule]);
        assert_eq!((l[2].0.as_str(), l[3].0.as_str(), l[4].0.as_str(), l[6].0.as_str()), ("some bold x", "• a", "    • b", "code **"));
    }

    #[test]
    fn markdown_lines_more() {
        use Style::*;
        let want: &[(&str, &str, Style)] = &[
            ("## 설치 ##", "설치", H2),
            ("### 셋", "셋", H3),
            ("#### 넷 #", "넷", H3),
            ("# C#", "C#", H1),
            ("#", "#", Plain),
            ("#태그", "#태그", Plain),
            ("* 별", "• 별", Bullet),
            ("+ 더하기", "• 더하기", Bullet),
            ("    * 깊이", "        • 깊이", Bullet),
            (">붙은 인용", "붙은 인용", Quote),
            ("***", "", Rule),
            ("___", "", Rule),
            ("* * *", "", Rule),
            ("- - -", "", Rule),
            ("--- ", "", Rule),
            ("\t_ _\t_", "", Rule),
            ("- -", "• -", Bullet),
            ("**", "**", Plain),
            ("* *", "• *", Bullet),
            ("--", "--", Plain),
            ("*-*", "*-*", Plain),
            ("`__init__`", "__init__", Plain),
            ("`2 ** 3`", "2 ** 3", Plain),
            ("**굵게**", "굵게", Plain),
            ("__굵게__", "굵게", Plain),
            ("이름: ______", "이름: ______", Plain),
            ("짝 없는 ` 하나", "짝 없는 ` 하나", Plain),
            ("2 ** 3 그리고 **굵게**", "2 ** 3 그리고 굵게", Plain),
            ("``a`b``", "a`b", Plain),
            ("**굵게**한글", "굵게한글", Plain),
            ("`코드`🙂", "코드🙂", Plain),
            ("🙂**", "🙂**", Plain),
            ("__", "__", Plain),
            ("`", "`", Plain),
            ("", "", Plain),
            ("~~~", "", Mono), // fence: no output line
            ("***", "***", Mono),
            ("~~~", "", Mono),
            ("```", "", Mono),
            ("열린 울타리", "열린 울타리", Mono),
            ("# 아님", "# 아님", Mono),
        ];
        let src = want.iter().map(|w| w.0).collect::<Vec<_>>().join("\r\n");
        let got = md_lines(&src);
        let fences = want.iter().filter(|w| w.0.starts_with("~~~") || w.0.starts_with("```")).count();
        assert_eq!(got.len(), src.lines().count() - fences);
        let expect: Vec<(String, Style)> = want
            .iter()
            .filter(|w| !(w.0.starts_with("~~~") || w.0.starts_with("```")))
            .map(|w| (w.1.to_string(), w.2))
            .collect();
        assert_eq!(got, expect);
    }

    #[test]
    fn markdown_tables() {
        use Style::*;
        let styles = |src: &str| md_lines(src).iter().map(|x| x.1).collect::<Vec<Style>>();
        assert_eq!(styles("| a | b |\n|:--|--:|\n| 1 | 2 |\n|3|\n\nx | y"), vec![Head, Row, Row, Plain, Plain]);
        assert_eq!(styles("a | b\n- | -\n1 | 2\nend"), vec![Head, Row, Plain]); // no outer bars
        assert_eq!(styles("|a|\n|-|\n```\nx|y\n```"), vec![Head, Mono]); // a fence ends it
        assert_eq!(styles("a | b\n1 | 2"), vec![Plain, Plain]); // no dashes under it
        assert_eq!(styles("a | b\n---"), vec![Plain, Rule]);
        assert_eq!(styles("a | b | c\n---|---"), vec![Plain, Plain]); // not as many cells
        assert_eq!(styles("a | b\n---|:"), vec![Plain, Plain]);
        assert_eq!(styles("|\n|"), vec![Plain, Plain]);
        assert_eq!(styles("# a | b\n---|---"), vec![H1, Plain]);
        assert_eq!(styles("```\n| a | b |\n|---|---|\n```"), vec![Mono, Mono]);
        assert_eq!(md_lines("|**a**|b|\n|-|-|")[0].0, "|**a**|b|"); // as written: the cells are split later

        assert_eq!(md_cells("| **이름** | 값 |"), ["이름", "값"]);
        assert_eq!(md_cells("a|b"), ["a", "b"]);
        assert_eq!(md_cells("| a || c |"), ["a", "", "c"]);
        assert_eq!(md_cells(r"a \| b | c \|"), ["a | b", "c |"]);
        assert_eq!(md_cells(r"| `x | y` | ``p`|`q`` | `m \| n` |"), ["x | y", "p`|`q", "m | n"]);
        assert_eq!(md_cells("lone ` | b"), ["lone `", "b"]);
        assert_eq!(md_row("|1|", 3), ["1", "", ""]);
        assert_eq!(md_row("1|2|3|4", 2), ["1", "2"]);
    }

    #[test]
    fn markdown_table_widths() {
        assert_eq!(md_widths(&[50, 120, 80], 60, 400), [60, 120, 80]); // all fit
        assert_eq!(md_widths(&[80, 900, 100], 60, 400), [80, 220, 100]); // only the wide one gives way
        assert_eq!(md_widths(&[900, 80, 700], 60, 400), [160, 80, 160]);
        assert_eq!(md_widths(&[900, 10, 10, 10], 60, 200), [50; 4]); // not even the least: evenly
        for n in 1..200 {
            let wants: Vec<i32> = (0..n).map(|k| k * 37 % 500).collect();
            let w = md_widths(&wants, 60, 777);
            assert!(w.len() == wants.len() && w.iter().sum::<i32>() <= 777, "{n}: {w:?}");
        }
    }

    #[test]
    fn icon_alpha() {
        let mut photo = vec![10, 20, 30, 0, 40, 50, 60, 0];
        fix_alpha(&mut photo);
        assert_eq!(photo, vec![10, 20, 30, 255, 40, 50, 60, 255]); // no alpha at all: opaque
        let mut icon = vec![255, 255, 255, 128, 200, 100, 0, 255, 0, 0, 0, 0];
        fix_alpha(&mut icon);
        assert_eq!(icon, vec![128, 128, 128, 128, 200, 100, 0, 255, 0, 0, 0, 0]); // straight: premultiplied
        let mut pre = vec![100, 100, 100, 128, 0, 0, 0, 0];
        fix_alpha(&mut pre);
        assert_eq!(pre, vec![100, 100, 100, 128, 0, 0, 0, 0]); // already premultiplied: left alone
    }

    #[test]
    fn wheel_notch_rest() {
        let mut acc = 0;
        assert_eq!(wheel_notches(&mut acc, -120), -1); // a plain mouse notch: one step, as before
        assert_eq!(acc, 0);
        let got: Vec<i32> = (0..4).map(|_| wheel_notches(&mut acc, 30)).collect();
        assert_eq!(got, vec![0, 0, 0, 1]); // a touchpad's small deltas add up to a notch
        assert_eq!((wheel_notches(&mut acc, 240), acc), (2, 0));
        for _ in 0..3 {
            assert_eq!(wheel_notches(&mut acc, -30), 0);
        }
        assert_eq!(acc, -90);
        assert_eq!((wheel_notches(&mut acc, 30), acc), (0, 30)); // turning back starts over from 0
        assert_eq!((wheel_notches(&mut acc, 0), acc), (0, 30)); // nothing sent: the rest stays
        let mut acc = 119;
        assert_eq!((wheel_notches(&mut acc, i16::MAX as i32), acc), (274, 6));
        let mut acc = -119;
        assert_eq!((wheel_notches(&mut acc, i16::MIN as i32), acc), (-274, -7));
        let mut acc = i32::MAX - 1;
        assert_eq!(wheel_notches(&mut acc, i16::MAX as i32), i32::MAX / 120); // no overflow
    }

    // Insert / Ctrl+Space in the preview: (picking already, the file shown is selected, how many are) → selected?
    #[test]
    fn peek_picks() {
        for (picking, selected, count, want) in [
            (false, true, 1, true),  // first press: selected only by moving to it
            (false, false, 0, true), // nothing selected
            (true, true, 1, false),  // again: off
            (true, false, 0, true),  // and on
            (true, false, 5, true),
            (true, true, 5, false),
            (false, true, 3, false), // opened with several selected by hand: a plain flip
            (false, false, 3, true),
        ] {
            assert_eq!(pick_to(picking, selected, count), want, "{picking} {selected} {count}");
        }
        // moving on: only the plain move deselects the others; while picking the next file keeps its own state
        let has = |f: u32, bit: i32| f & bit as u32 != 0;
        assert!(has(move_flags(None), SVSI_DESELECTOTHERS.0) && has(move_flags(None), SVSI_SELECT.0));
        for sel in [true, false] {
            let f = move_flags(Some(sel));
            assert!(!has(f, SVSI_DESELECTOTHERS.0) && has(f, SVSI_FOCUSED.0) && has(f, SVSI_ENSUREVISIBLE.0));
            assert_eq!(has(f, SVSI_SELECT.0), sel);
        }
        assert_eq!([pick_speech(true, 12, true), pick_speech(false, 11, true)], ["선택함, 12개", "선택 해제, 11개"]);
        assert_eq!([pick_speech(true, 12, false), pick_speech(false, 11, false)], ["Selected, 12 in all", "Deselected, 11 in all"]);
    }

    // F3 on a finder's result: the rows it goes through, the keys that are off there, and when the finder closes
    #[test]
    fn peek_in_finders() {
        let all = |_: usize| true;
        let next = |cur| found_step(Some(cur), 3, false, all);
        assert_eq!([next(0), next(1), next(2)], [Some(1), Some(2), None]);
        assert_eq!([found_step(Some(2), 3, true, all), found_step(Some(0), 3, true, all)], [Some(1), None]);
        for prev in [true, false] {
            assert_eq!([found_step(None, 0, prev, all), found_step(Some(0), 0, prev, all), found_step(None, 3, prev, all)], [None; 3]);
        }
        // row 1 is a drive: passed over, and an end when nothing is past it
        let files = |k: usize| k != 1;
        assert_eq!([found_step(Some(0), 3, false, files), found_step(Some(2), 3, true, files), found_step(Some(0), 2, false, files)], [Some(2), Some(0), None]);

        for from in [Some(Finder::Grep), Some(Finder::Everything)] {
            for (vk, ctrl) in [(VK_INSERT, false), (VK_SPACE, true), (VK_DELETE, false), (VK_F2, false)] {
                assert!(key_off(from, vk, ctrl) && !key_off(None, vk, ctrl), "{vk:?}");
            }
            for (vk, ctrl) in [(VK_SPACE, false), (VK_ESCAPE, false), (VK_F3, false), (VK_RETURN, false), (VK_DOWN, false), (VK_TAB, false), (VK_F, true), (VK_R, true)] {
                assert!(!key_off(from, vk, ctrl), "{vk:?}");
            }
        }

        assert!(!finder_closes(7, 7)); // its preview opens
        assert!(finder_closes(8, 7) && finder_closes(0, 7)); // the main window, another app
        assert!(finder_closes(8, 0) && finder_closes(0, 0)); // no preview
    }

    #[test]
    fn peek_number_cells() {
        for cell in ["1", "-3", "1,234.5", "1.5E-7", "85%", "85.3%", "-1,200%"] {
            assert!(number_cell(cell), "{cell}");
        }
        for cell in ["", "%", "abc", "abc%", "5%%", "%5", "2026-11-28", "14:30", "-"] {
            assert!(!number_cell(cell), "{cell}");
        }
    }

    #[test]
    fn peek_wheel() {
        use Wheel::*;
        assert_eq!(wheel_action(0, 0, true, false), Step); // a picture: straight to the next file
        assert_eq!(wheel_action(0, 0, false, false), Step);
        assert_eq!(wheel_action(0, 500, true, false), Scroll); // long text: scroll first
        assert_eq!(wheel_action(0, 500, false, false), Hold); // at the top, just arrived
        assert_eq!(wheel_action(0, 500, false, true), Step); // rested there: previous file
        assert_eq!(wheel_action(500, 500, true, false), Hold);
        assert_eq!(wheel_action(500, 500, true, true), Step);
        assert_eq!(wheel_action(500, 500, false, true), Scroll); // back up is still scrolling
    }

    #[test]
    fn peek_pinned_head() {
        assert!(!pinned_head(0, 24, 600, 100)); // at the top: the row is there anyway
        assert!(!pinned_head(50, 24, 600, 1));
        assert!(!pinned_head(50, 24, 95, 100)); // under four rows high
        assert!(pinned_head(50, 24, 96, 100));
        assert!(pinned_head(1, 24, 600, 2));
        assert_eq!(page_step(600, 560, 0), 540); // nothing pinned: as ever
        for dpi in [96, 144, 192] {
            let rh = 24 * dpi / 96;
            for h in [170, 250, 400, 900] {
                let g = peek_geo(RECT { left: 0, top: 0, right: 800 * dpi / 96, bottom: h * dpi / 96 }, dpi);
                let (stage, page) = (g.stage.bottom - g.stage.top, g.inner.bottom - g.inner.top);
                assert_eq!(pinned_head(1, rh, page, 100), h > 170, "{dpi} {h}");
                if h > 170 {
                    // the next page starts under the pinned row, no lower than this one ended
                    let step = page_step(stage, page, rh);
                    assert!(step > 0 && step + rh <= page, "{dpi} {h}: {step}");
                }
            }
        }
    }

    #[test]
    fn peek_layout() {
        let rc = RECT { left: 0, top: 0, right: 1120, bottom: 810 };
        let g = peek_geo(rc, 96);
        // header 48 high; stage between 56 px side margins; plate padding 20
        assert_eq!((g.stage.left, g.stage.top, g.stage.right, g.stage.bottom), (56, 48, 1064, 786));
        assert_eq!((g.inner.left, g.inner.top), (76, 68));
        assert!(g.close.right <= rc.right && g.close.bottom <= 48 && g.title.right < g.close.left);
        // the arrows sit in the side margins, centred on the stage
        assert!(g.prev.right <= g.stage.left && g.next.left >= g.stage.right);
        assert_eq!((g.prev.top + g.prev.bottom) / 2, (g.stage.top + g.stage.bottom) / 2);
        assert_eq!(peek_hit(&g, g.next.left + 4, g.next.top + 4), Hot::Next);
        assert_eq!(peek_hit(&g, g.prev.left + 4, g.prev.top + 4), Hot::Prev);
        assert_eq!(peek_hit(&g, g.close.left + 4, g.close.top + 4), Hot::Close);
        assert_eq!(peek_hit(&g, 500, 400), Hot::None); // content: no action
        // the speaker: the size of the ×, left of it, in room the name and facts never take, at any scaling and width
        for (dpi, w) in [(96, 1120), (96, 420), (144, 900), (240, 1100)] {
            let g = peek_geo(RECT { right: w, ..rc }, dpi);
            assert!(g.title.right < g.speak.left && g.speak.right < g.close.left, "{dpi} {w}");
            assert_eq!((g.speak.right - g.speak.left, g.speak.top, g.speak.bottom), (g.close.right - g.close.left, g.close.top, g.close.bottom));
            assert_eq!(peek_hit(&g, g.speak.right - 1, g.speak.top), Hot::Speak);
            assert_eq!([peek_hit(&g, g.speak.right, g.speak.top), peek_hit(&g, g.speak.left - 1, g.speak.top)], [Hot::None; 2]);
        }
        assert_eq!(group_digits(30360942), "30,360,942");
        assert_eq!(group_digits(999), "999");
    }

    #[test]
    fn peek_names() {
        for ok in ["photo.jpg", "a", ".gitignore", "cone.txt", "COM10", "LPT10", "사진 1.png", "a..b"] {
            assert_eq!(name_problem(ok), None, "{ok}");
        }
        for bad in ["", "   ", "a/b", "a\\b", "what?", "x:y", "a*", "<a>", "a|b", "\"q\"", "tab\there", "end.", "CON", "nul.txt", "Com1.jpg", "lpt9", "con.txt.bak"] {
            assert!(name_problem(bad).is_some(), "{bad}");
        }
        assert!(name_problem(&"a".repeat(256)).is_some() && name_problem(&"a".repeat(255)).is_none());
        // F2 selects the stem: not the extension, all of a folder or a dot file
        assert_eq!(stem_len("photo.final.jpg", false), 11);
        assert_eq!(stem_len("photo.final.jpg", true), 15);
        assert_eq!(stem_len(".gitignore", false), 10);
        assert_eq!(stem_len("README", false), 6);
        assert_eq!(stem_len("사진😀.png", false), 4); // UTF-16 units, as the edit counts them
    }

    // F2 again while renaming: name → whole name → extension → name; anything else starts at the name.
    #[test]
    fn rename_cycles() {
        let walk = |name: &str, whole: bool, from: (usize, usize)| {
            let mut at = from;
            (0..4)
                .map(|_| {
                    at = rename_cycle(name, whole, at);
                    at
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(walk("photo.jpg", false, (0, 5)), [(0, 9), (6, 9), (0, 5), (0, 9)]);
        assert_eq!(walk("a.tar.gz", false, (0, 5)), [(0, 8), (6, 8), (0, 5), (0, 8)]); // the last dot, as Explorer's own F2
        assert_eq!(walk("사진😀.png", false, (0, 4)), [(0, 8), (5, 8), (0, 4), (0, 8)]); // UTF-16 units
        // no extension step: none, a dot file, a folder with a dot (or an extension the box doesn't show), empty
        for (name, whole) in [("README", false), (".gitignore", false), ("my.folder", true), ("", false), ("a.", false)] {
            let n = name.encode_utf16().count();
            assert_eq!(walk(name, whole, (0, 0)), [(0, n); 4], "{name:?}");
        }
        // a caret after typing, or a selection of its own: back to the name; ends either way round count the same
        assert_eq!(rename_cycle("photo.jpg", false, (9, 9)), (0, 5));
        assert_eq!(rename_cycle("photo.jpg", false, (2, 4)), (0, 5));
        assert_eq!(rename_cycle("photo.jpg", false, (9, 0)), (6, 9));
        assert_eq!(rename_cycle("photo.jpg", false, (9, 6)), (0, 5));
    }

    // Ctrl+↑ / Ctrl+↓ while renaming: which number steps, its zeros, dates, and what stays selected.
    #[test]
    fn rename_steps() {
        // the name after the presses ('+' up, '-' down), each from the selection the one before left, and that selection
        let walk = |name: &str, whole: bool, sel: (usize, usize), keys: &str| {
            let (mut u, mut sel): (Vec<u16>, _) = (name.encode_utf16().collect(), sel);
            for k in keys.chars() {
                let now = String::from_utf16(&u).unwrap();
                let ((a, b), new, pick) = rename_step(&now, whole, sel, k == '+').unwrap_or_else(|e| panic!("{now:?}: {e:?}"));
                u.splice(a..b, new.encode_utf16());
                sel = pick;
            }
            (String::from_utf16(&u).unwrap(), String::from_utf16(&u[sel.0.min(sel.1)..sel.0.max(sel.1)]).unwrap())
        };
        // as F2 leaves it: the name without its extension selected
        for (name, keys, want, picked) in [
            ("보고서_v3.hwp", "+", "보고서_v4.hwp", "4"),
            ("a09.txt", "+", "a10.txt", "10"),
            ("a001", "+", "a002", "002"),
            ("a99", "++", "a101", "101"),
            ("a010", "-", "a009", "009"),
            ("a10", "-", "a9", "9"),
            ("a100", "-", "a99", "99"),
            ("a-5", "-", "a-4", "4"), // the '-' is a separator
            ("track 1.mp3", "+", "track 2.mp3", "2"),
            ("사진😀7.png", "+++", "사진😀10.png", "10"),
            // the day, over the ends of months and years
            ("회의록 2026-12-31.hwp", "+", "회의록 2027-01-01.hwp", "01"),
            ("회의록 2026-12-31.hwp", "+-", "회의록 2026-12-31.hwp", "31"),
            ("2024.02.28.hwp", "+", "2024.02.29.hwp", "29"),
            ("2026_02_28", "+", "2026_03_01", "01"),
            ("20240301", "-", "20240229", "29"),
            ("20261231", "++", "20270102", "02"),
            ("2026-12", "+", "2027-01", "01"),
            ("2026년 12월 31일", "+", "2027년 1월 1일", "1"),
            ("2026년 01월 31일", "+", "2026년 02월 01일", "01"),
            ("2026년 9월 보고", "+", "2026년 10월 보고", "10"),
            ("😀2026년 1월", "-", "😀2025년 12월", "12"),
            ("12월 회의", "+", "1월 회의", "1"),
            ("1월 회의", "-", "12월 회의", "12"),
            // no such date, too long for one, or no such format: plain numbers
            ("2026-02-30", "+", "2026-02-31", "31"),
            ("12345678", "+", "12345679", "12345679"),
            ("20261231235959", "+", "20261231235960", "20261231235960"),
            ("2026.12.hwp", "+", "2026.13.hwp", "13"),
        ] {
            assert_eq!(walk(name, false, (0, stem_len(name, false)), keys), (want.to_string(), picked.to_string()), "{name:?} {keys}");
        }
        // the caret's number, or the part of a date it is in; pressed again, the same one
        for (name, at, keys, want) in [
            ("S01E05", 3, "++", "S03E05"),
            ("S01E05", 1, "+", "S02E05"),
            ("a1 b c2", 5, "+", "a2 b c2"), // none there: the nearest to the left
            ("ab 1 2", 0, "+", "ab 2 2"),   // none to the left: the first
            ("a1.mp3", 6, "+", "a2.mp3"),   // from the extension too
            ("2026-01-31", 7, "++", "2026-03-28"), // the day cut to the month's last
            ("2026-12-15", 6, "+", "2027-01-15"),
            ("2024-02-29", 4, "+", "2025-02-28"),
            ("20240229", 4, "++", "20260228"),
            ("20261231", 6, "+-", "20261231"),
        ] {
            assert_eq!(walk(name, false, (at, at), keys).0, want, "{name:?} at {at}");
        }
        // a selection, either way round; a folder has no extension to leave out
        assert_eq!(walk("1 2 3", false, (3, 0), "+").0, "1 3 3");
        assert_eq!(walk("v1.9", true, (0, 4), "+").0, "v1.10");
        // nothing to step: the name stays
        let stop = |name: &str, up: bool| rename_step(name, false, (0, 0), up).unwrap_err();
        assert_eq!((stop("song.mp3", true), stop("", true), stop("a0", false), stop("a00", false)), (StepStop::NoNumber, StepStop::NoNumber, StepStop::Zero, StepStop::Zero));
        assert_eq!((stop("99999999999999999999999", false), stop("18446744073709551615", true)), (StepStop::Long, StepStop::Long));
    }

    // Tab in the preview: the words put in the read-only box, by kind of content.
    #[test]
    fn peek_read_text() {
        let s = |t: &str| t.to_string();
        let text = |t: &str, cut: bool| read_text(&Body::Text { text: s(t), kind: TextKind::Plain, cut }, false);
        // every line end becomes one CRLF, one already there stays one; a NUL would end the edit's text
        assert_eq!(text("a\nb\r\nc\rd\0e", false), Some(s("a\r\nb\r\nc\r\nd e")));
        assert_eq!(text("a", true), Some(s("a\r\n… only the first part")));
        assert_eq!(text("", false), None);
        let long = text(&"가".repeat(READ_MAX + 1), false).unwrap();
        assert_eq!(long.chars().filter(|&c| c == '가').count(), READ_MAX);
        assert!(long.ends_with("\r\n… only the first part"));
        assert!(!text(&"가".repeat(READ_MAX), false).unwrap().contains('…'));
        // a file's end: said first, and what is too long loses its front
        let tail = |t: String, ko| read_text(&Body::Text { text: t, kind: TextKind::Tail { code: false }, cut: true }, ko);
        assert_eq!(tail(s("a\nb"), true), Some(s("… 끝부분만\r\na\r\nb")));
        let long = tail("가".repeat(READ_MAX) + "나", false).unwrap();
        assert!(long.starts_with("… only the last part\r\n가") && long.ends_with("가나"));
        assert_eq!(long.chars().filter(|&c| c == '가').count(), READ_MAX - 1);
        let doc = Body::Document { pic: Some(Pix { w: 1, h: 1, bgra: vec![0; 4] }), text: s("제목\n| a | b |"), cut: true };
        assert_eq!(read_text(&doc, true), Some(s("제목\r\n| a | b |\r\n… 앞부분만")));
        // a tab or line break inside a cell would split it when pasted
        let table = Body::Table { rows: vec![vec![s("이름"), s("a\tb")], vec![s("x\r\ny"), s("1\n2")]], cut: false, note: String::new() };
        assert_eq!(read_text(&table, true), Some(s("이름\ta b\r\nx y\t1 2")));
        let rows = vec![(s("a.txt"), s("3 KB")), (s("sub"), s(""))];
        for b in [Body::List { head: s("2 items"), rows: rows.clone(), icons: vec![-1; 2], tiles: Vec::new() }, Body::Card { icon: None, rows }] {
            assert!(has_text(&b));
            assert_eq!(read_text(&b, false), Some(s("a.txt\t3 KB\r\nsub\t")));
        }
        // no words, so no "Tab" hint either: also a document that is only its picture, and an empty card
        for b in [
            Body::Pic(Pix { w: 1, h: 1, bgra: vec![0; 4] }),
            Body::Pages { pages: Vec::new(), total: 3, all: 3 },
            Body::Handler(GUID::zeroed()),
            Body::Document { pic: Some(Pix { w: 1, h: 1, bgra: vec![0; 4] }), text: s(""), cut: false },
            Body::Card { icon: None, rows: Vec::new() },
        ] {
            assert!(!has_text(&b));
            assert_eq!(read_text(&b, false), None);
        }
    }

    // Ctrl+F in the preview: from match to match, and what is said beside the box.
    #[test]
    fn peek_find() {
        let hits = [(2, 4), (7, 9), (12, 14)];
        assert_eq!([0, 2, 3, 12, 13].map(|from| find_first(&hits, from)), [Some(0), Some(0), Some(1), Some(2), Some(0)]);
        assert_eq!(find_first(&[], 0), None);
        assert_eq!([0, 1, 2].map(|k| find_step(k, 3, false)), [1, 2, 0]);
        assert_eq!([0, 1, 2].map(|k| find_step(k, 3, true)), [2, 0, 1]);
        assert_eq!((find_step(0, 1, false), find_step(0, 1, true)), (0, 0));
        assert_eq!(find_label(Some(2), 12, Part::Whole, true), "3/12");
        assert_eq!(find_label(Some(0), FIND_MAX, Part::Whole, false), "1/9,999+");
        assert_eq!([true, false].map(|ko| find_label(None, 0, Part::Whole, ko)), ["없음", "No match"]);
        assert_eq!(find_label(Some(0), 1, Part::Front, true), "1/1   ·   앞부분만 찾음");
        assert_eq!(find_label(None, 0, Part::End, false), "No match   ·   only the last part searched");
        // read_text's own note is no match, and moves nothing
        for ko in [false, true] {
            let body = |kind| Body::Text { text: "part 부분\nb".into(), kind, cut: true };
            let front = read_text(&body(TextKind::Plain), ko).unwrap();
            assert_eq!(find_text(front), ("part 부분\r\nb\r\n".into(), Part::Front));
            let end = read_text(&body(TextKind::Tail { code: false }), ko).unwrap();
            let (text, part) = find_text(end.clone());
            assert_eq!((part, text.encode_utf16().count()), (Part::End, end.encode_utf16().count()));
            assert_eq!((find_all(&text, "part").len(), find_all(&text, "부분").len()), (1, 1));
            assert_eq!(find_all(&text, "b"), find_all(&end, "b"));
        }
        assert_eq!(find_text("a".into()), ("a".into(), Part::Whole));
        assert_eq!(find_line("one\r\n😀 two\tthree\r\nfour", 8), "😀 two three");
        assert_eq!((find_line("one", 0).as_str(), find_line(&"가".repeat(500), 250).chars().count()), ("one", 180));
    }

    #[test]
    fn peek_list_names() {
        assert_eq!(split_dir("a.txt"), (None, "a.txt"));
        assert_eq!(split_dir("/a.txt"), (None, "/a.txt"));
        assert_eq!(split_dir("v1.2/README"), (Some("v1.2"), "README"));
        assert_eq!(split_dir("문서/2026/12/보고서.hwp"), (Some("문서/2026/12"), "보고서.hwp"));
        // room 200, '/' 5, '…' 10: whole folders, then cut ones, a lone '…', none; the name is never cut for them
        assert_eq!(dir_room(200, 95, 5, 10, 100), Some(95));
        assert_eq!(dir_room(200, 500, 5, 10, 100), Some(95));
        assert_eq!(dir_room(200, 500, 5, 10, 185), Some(10));
        assert_eq!(dir_room(200, 500, 5, 10, 186), None);
        assert_eq!(dir_room(200, 8, 5, 10, 187), Some(8)); // folders shorter than '…'
        assert_eq!(dir_room(200, 500, 5, 10, 300), None); // the name alone is too wide
    }

    #[test]
    fn peek_text_size() {
        // one step at a time, stopping at both ends; Ctrl+0 is 100 % from anywhere
        let walk = |from: i32, by: i32| {
            let mut s = from;
            let mut seen = Vec::new();
            for _ in 0..9 {
                s = text_step(s, Some(by));
                seen.push(text_pct(s));
            }
            seen
        };
        assert_eq!(text_pct(0), 100);
        assert_eq!(walk(0, 1), [110, 125, 150, 175, 200, 250, 300, 300, 300]);
        assert_eq!(walk(2, -1), [110, 100, 90, 80, 80, 80, 80, 80, 80]);
        assert_eq!((text_pct(text_step(0, Some(99))), text_pct(text_step(0, Some(-99)))), (300, 80));
        assert_eq!((text_step(5, None), text_step(-2, None)), (0, 0));
        // pictures zoom, what Grids writes changes its letters, the rest ignores the keys
        let pix = || Pix { w: 1, h: 1, bgra: vec![0; 4] };
        assert_eq!(zoom_of(Some(&Body::Pic(pix()))), ZoomOf::Picture);
        assert_eq!(zoom_of(Some(&Body::Pages { pages: Vec::new(), total: 3, all: 3 })), ZoomOf::Picture);
        for b in [
            Body::Text { text: String::new(), kind: TextKind::Code(syntax::Lang::Rust), cut: false },
            Body::Document { pic: Some(pix()), text: String::new(), cut: false },
            Body::Table { rows: Vec::new(), cut: false, note: String::new() },
            Body::List { head: String::new(), rows: Vec::new(), icons: Vec::new(), tiles: Vec::new() },
            Body::Card { icon: None, rows: Vec::new() },
        ] {
            assert_eq!(zoom_of(Some(&b)), ZoomOf::Text);
        }
        assert_eq!(zoom_of(Some(&Body::Handler(GUID::zeroed()))), ZoomOf::Nothing);
        assert_eq!(zoom_of(None), ZoomOf::Nothing);
        // the place read stays, by the content's height; a picture above the text doesn't grow
        assert_eq!(rescroll(500, 0, 1000, 2000), 1000);
        assert_eq!(rescroll(800, 700, 2700, 6700), 1000);
        assert_eq!(rescroll(300, 700, 2700, 6700), 300);
        assert_eq!(rescroll(500, 0, 0, 2000), 500); // first paint
        assert_eq!(rescroll(i32::MAX, 0, 1000, 3000), i32::MAX); // End, clamped after
    }

    #[test]
    fn peek_zoom() {
        assert_eq!(zoom_k(0), 1.0);
        assert!((zoom_k(ZOOM_MAX) - 9.31).abs() < 0.01 && (zoom_k(ZOOM_MIN) - 0.41).abs() < 0.01);
        // the point under the cursor stays put: 200 px into a 1000 px picture, zoomed twice as big
        assert_eq!(zoom_scroll(200, 0, 1000, 2000, 1000, true), 200);
        assert_eq!(zoom_scroll(0, 0, 1000, 2000, 1000, true), 0);
        assert_eq!(zoom_scroll(1000, 0, 1000, 2000, 1000, true), 1000);
        assert_eq!(zoom_scroll(500, 300, 2000, 1000, 1000, true), 0); // back to fitting: no scroll
        // a centred 600 px picture in a 1000 px stage: its middle (500) stays in the middle
        assert_eq!(zoom_scroll(500, 0, 600, 1200, 1000, true), 100);
        // pages start at the top, not centred
        assert_eq!(zoom_scroll(100, 0, 600, 1200, 1000, false), 100);
        assert_eq!(origin(10, 1000, 600, 0, true), 210);
        assert_eq!(origin(10, 1000, 600, 0, false), 10);
        assert_eq!(origin(10, 1000, 3000, 700, true), -690);
        // thumbs: proportional, never below the minimum, at the ends of the track at the ends
        assert_eq!(thumb(0, 100, 500, 1000, 0, 10), (0, 50));
        assert_eq!(thumb(0, 100, 500, 1000, 500, 10), (50, 100));
        assert_eq!(thumb(0, 100, 10, 100_000, 0, 10), (0, 10));
        assert_eq!(thumb_scroll(0, 100, 500, 1000, 25, 10), 250);
        assert_eq!(thumb_scroll(0, 100, 500, 1000, 90, 10), 500);
        assert_eq!(thumb_scroll(0, 100, 500, 1000, -5, 10), 0);
        // bars only along the way it scrolls, inside the stage, not crossing each other
        let st = RECT { left: 56, top: 48, right: 1064, bottom: 786 };
        let whole = (1008, 738); // a picture's page is the stage
        assert_eq!(zoom_bars(st, whole, (500, 500), 96), [None, None]);
        let [v, h] = zoom_bars(st, whole, (2000, 2000), 96);
        let (v, h) = (v.unwrap(), h.unwrap());
        assert!(v.right <= st.right && v.left > st.right - 20 && h.bottom <= st.bottom && h.top > st.bottom - 20);
        assert!(v.bottom <= h.top && h.right <= v.left);
        let [v, h] = zoom_bars(st, whole, (2000, 500), 96); // sideways only: the bar runs the full width
        assert!(v.is_none() && h.is_some_and(|b| b.right == st.right - 3) && zoom_bars(st, whole, (500, 2000), 96)[1].is_none());
        // text scrolls in the plate's content box, smaller than the stage: that decides, and both ends meet
        let page = (968, 698);
        assert_eq!(zoom_bars(st, page, page, 96), [None, None]);
        assert_eq!(zoom_bars(st, (0, 0), (0, 0), 96), [None, None]); // loading, a preview handler
        let len = 720; // longer than the page, shorter than the stage
        let b = zoom_bars(st, page, (0, len), 96)[0].unwrap();
        assert_eq!(thumb(b.top, b.bottom, page.1, len, 0, 24).0, b.top);
        assert_eq!(thumb(b.top, b.bottom, page.1, len, len - page.1, 24).1, b.bottom);
        assert_eq!(thumb_scroll(b.top, b.bottom, page.1, len, b.bottom, 24), len - page.1);
        assert_eq!(thumb_scroll(b.top, b.bottom, page.1, 800_000, b.bottom, 24), 800_000 - page.1);
        // drawing zoomed: only the visible part of the picture is copied
        let to = RECT { left: -1000, top: -500, right: 3000, bottom: 1500 }; // 400x200 shown 10x
        let ([x0, y0, x1, y1], at) = visible_part(to, RECT { left: 0, top: 0, right: 1000, bottom: 600 }, 400, 200).unwrap();
        assert_eq!((x0, y0, x1, y1), (100, 50, 200, 110));
        assert_eq!(at, RECT { left: 0, top: 0, right: 1000, bottom: 600 });
        assert_eq!(visible_part(to, RECT { left: 3000, top: 0, right: 3100, bottom: 10 }, 400, 200), None);
        let fit = RECT { left: 10, top: 10, right: 410, bottom: 210 };
        assert_eq!(visible_part(fit, RECT { left: 0, top: 0, right: 999, bottom: 999 }, 400, 200).unwrap().0, [0, 0, 400, 200]);
        // sharper pictures: only when zoomed in enough, and no bigger than the cap
        assert_eq!(sharp_size(800, 600, 1000, 700, 1.0), None);
        assert_eq!(sharp_size(800, 600, 1000, 700, 2.0), Some((2000, 1400)));
        let (w, h) = sharp_size(800, 600, 800, 600, 50.0).unwrap();
        assert!(w * h <= 16_100_000 && w > 800 * 4);
    }

    #[test]
    fn space_previews() {
        assert!(space_peeks(None) && space_peeks(Some(Duration::from_millis(1500))));
        assert!(!space_peeks(Some(Duration::from_millis(300)))); // "my f|": the space is part of the name
        assert!(types_char(VK_A) && types_char(VK_7) && types_char(VIRTUAL_KEY(0xE5))); // 0xE5: Korean IME
        assert!(!types_char(VK_SPACE) && !types_char(VK_DOWN) && !types_char(VK_F3) && !types_char(VK_RETURN));
    }

    #[test]
    fn altgr_letters_are_typing() {
        // AltGr = Ctrl+Alt: ł ś đ [ ħ ę @ { ... are characters, not Ctrl+L / Ctrl+S / Alt+D / Ctrl+F / Ctrl+H
        for vk in [VK_L, VK_S, VK_D, VK_F, VK_G, VK_H, VK_E, VK_Q, VK_7, VK_OEM_4] {
            assert!(key_types(vk, true, true), "{:#x}", vk.0);
            assert!(key_types(vk, false, false), "{:#x}", vk.0);
            assert!(!key_types(vk, true, false) && !key_types(vk, false, true), "{:#x}", vk.0);
        }
        // the shortcuts that stay: Ctrl+L, Alt+D, Ctrl+F, Ctrl+H, Ctrl+S
        assert!(!key_types(VK_L, true, false) && !key_types(VK_D, false, true) && !key_types(VK_F, true, false));
        assert!(!key_types(VK_H, true, false) && !key_types(VK_S, true, false));
        // not characters even with Ctrl+Alt (Ctrl+Alt+arrows move splitters, Ctrl+Alt+Shift+arrows swap panes)
        for vk in [VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_TAB, VK_F4, VK_RETURN, VK_SPACE] {
            assert!(!key_types(vk, true, true), "{:#x}", vk.0);
        }
    }

    // key_route for a keycap with the focus in `at`: "" the file list, "addr" the address bar, "filter" the filter.
    fn route_with(at: &str, cap: &str, tabs: bool, panes: usize, typed_ago: Option<Duration>) -> KeyRoute {
        let (vk, ctrl, shift, alt) = cap_key(cap).unwrap_or_else(|| panic!("can't read the key {cap:?}"));
        let (list, in_main, renaming) = (|| at.is_empty(), || true, || at == "rename");
        key_route(vk, ctrl, shift, alt, &KeyCtx { addr: at == "addr", filt: at == "filter", tabs, panes, typed_ago, slash: true, list: &list, in_main: &in_main, renaming: &renaming })
    }

    fn route(at: &str, cap: &str) -> KeyRoute {
        route_with(at, cap, true, 9, None)
    }

    // Every key the in-app shortcut list names is one Grids acts on (not typing, not the shell view's own): in the
    // file list with tabs on and 9 panes, an "in the filter" row in the filter, Enter / Esc in either box.
    #[test]
    fn listed_keys_are_handled() {
        // not key()'s to route: Alt / F10 (pre_translate opens the view menu when let go), Windows-wide hotkeys
        // (Win+Alt+E, Ctrl+Alt+G), and Explorer's own keys handed to the view (of that row F5 is ours: Refresh);
        // Ctrl held alone is pre_translate's too (the keycaps); the preview's rows are its own (peek_key)
        let skip = [":Alt", ":F10", ":Ctrl", ":Win+Alt+E", ":Ctrl+Alt+G", ":F2", ":Del", ":Ctrl+C/X/V", ":Ctrl+Backspace"];
        let caps: Vec<String> = app_key_rows(KEYS_EN).into_iter().flatten().collect();
        for s in skip {
            assert!(caps.iter().any(|c| c == s), "{s} is no longer listed: take it out of skip");
        }
        let mut seen = 0;
        for cap in caps.iter().filter(|c| !c.starts_with("preview:") && !skip.contains(&c.as_str())) {
            let (ctx, key) = cap.split_once(':').unwrap();
            let spots: &[&str] = match (ctx, key) {
                ("filter", _) => &["filter"],
                ("rename", _) => &["rename"],
                (_, "Enter" | "Esc") => &["addr", "filter"],
                _ => &[""],
            };
            // "Ctrl+1 … Ctrl+9": both ends
            for k in key.split('…').map(str::trim) {
                for &at in spots {
                    let r = route(at, k);
                    assert!(!matches!(r, KeyRoute::Shell | KeyRoute::Typing | KeyRoute::BoxKey), "{cap} (focus {at:?}) goes to {r:?}");
                    seen += 1;
                }
            }
        }
        assert!(seen >= 60, "only {seen} keys checked");
    }

    // Each start tip names a key the shortcut list has (in English and Korean), the file list routes it, and that
    // route is the one that marks the tip used; no other route marks a tip.
    #[test]
    fn start_tips_are_listed() {
        let (en, ko): (Vec<String>, Vec<String>) = (app_key_rows(KEYS_EN).into_iter().flatten().collect(), app_key_rows(KEYS_KO).into_iter().flatten().collect());
        for (i, (key, ..)) in START_TIPS.iter().enumerate() {
            let cap = format!(":{key}");
            assert!(en.contains(&cap) && ko.contains(&cap), "start tip {key} is not in KEYS_EN / KEYS_KO");
            let r = route("", key);
            assert_eq!(start_tip_of(r), Some(i), "{key} goes to {r:?}");
        }
        for r in [KeyRoute::Typing, KeyRoute::Shell, KeyRoute::BoxKey, KeyRoute::Up, KeyRoute::FocusFilter, KeyRoute::NewTab] {
            assert_eq!(start_tip_of(r), None, "{r:?}");
        }
        assert_eq!(start_tip_of(KeyRoute::Sibling(-1)), start_tip_of(KeyRoute::Sibling(1))); // Alt+PgUp counts too
    }

    // Ctrl+`'s previous pane follows a layout change to its new slot, and is dropped when its cell goes.
    #[test]
    fn prev_pane_follows_layout() {
        let mut perm: [usize; MAXP] = std::array::from_fn(|k| k);
        assert_eq!(prev_after_perm(Some(2), &perm, 4), Some(2));
        assert_eq!(prev_after_perm(None, &perm, 4), None);
        // a swap is a two-slot permutation: panes 1 and 6 trade places, the rest stay
        perm.swap(1, 6);
        assert_eq!((prev_after_perm(Some(1), &perm, 9), prev_after_perm(Some(6), &perm, 9), prev_after_perm(Some(3), &perm, 9)), (Some(6), Some(1), Some(3)));
        // 9 panes down to 4: pane 6 went to slot 1 and stays; pane 5 is past the new count, so there's nothing to go back to
        assert_eq!((prev_after_perm(Some(6), &perm, 4), prev_after_perm(Some(5), &perm, 4)), (Some(1), None));
        assert!(no_prev_pane_note(false).contains("Ctrl+`") && no_prev_pane_note(true).contains("Ctrl+`"));
    }

    // The arms whose order or conditions decide a key: one moved or loosened sends it elsewhere without a compile error.
    #[test]
    fn key_routes() {
        use KeyRoute::*;
        let l = |k| route("", k);
        assert_eq!(l("Ctrl+Shift+F"), Everything);
        assert_eq!(l("Ctrl+F"), FocusFilter);
        assert_eq!(route("filter", "Alt+↓"), KindMenu);
        assert_eq!(l("Alt+↓"), Recent);
        // Alt+F1: the drives and places menu from the list and the boxes; F1 stays Help, Shift+F1 is "What's this?"
        assert_eq!((l("Alt+F1"), route("addr", "Alt+F1"), route("filter", "Alt+F1")), (DriveMenu, DriveMenu, DriveMenu));
        assert_eq!((l("F1"), route("addr", "F1"), l("Ctrl+Shift+F1")), (Help, Help, Help));
        // Ctrl+\: the folders above, from the list and the boxes; AltGr+\ (Ctrl+Alt) types, Ctrl+Shift+\ is not ours
        assert_eq!((l("Ctrl+\\"), route("addr", "Ctrl+\\"), route("filter", "Ctrl+\\")), (UpMenu, UpMenu, UpMenu));
        assert_eq!((l("Ctrl+Alt+\\"), route("addr", "Ctrl+Alt+\\"), l("Ctrl+Shift+\\"), l("\\")), (Typing, Typing, Shell, Shell));
        assert_eq!((l("Shift+F1"), route("addr", "Shift+F1"), route("filter", "Shift+F1")), (WhatsThis, WhatsThis, WhatsThis));
        assert_eq!((l("F5"), route("addr", "F5")), (Refresh, Refresh));
        assert_eq!((l("Shift+F5"), route("addr", "Shift+F5"), l("Ctrl+Shift+F5")), (Stamp, BoxKey, Shell));
        // Alt+F9: the list's unpack; the boxes and other F9s stay as they were
        assert_eq!((l("Alt+F9"), route("addr", "Alt+F9"), l("F9"), l("Ctrl+Alt+F9")), (Unpack, BoxKey, Shell, Shell));
        // Alt+F5: the list's ZIP; F5 stays Refresh, Shift+F5 the dated copy
        assert_eq!((l("Alt+F5"), route("addr", "Alt+F5"), l("F5"), l("Shift+F5")), (Pack, BoxKey, Refresh, Stamp));
        // Shift+F2: the list's compare; F2 stays the view's rename, the boxes keep theirs
        assert_eq!((l("Shift+F2"), l("F2"), route("addr", "Shift+F2"), l("Ctrl+Shift+F2")), (Diff, Shell, BoxKey, Shell));
        // F2 in a pane's rename box: its selection steps on; the box's Shift+F2 / Ctrl+F2 stay its own
        assert_eq!((route("rename", "F2"), route("rename", "Shift+F2"), route("rename", "Ctrl+F2"), route("addr", "F2")), (RenameCycle, Shell, Shell, BoxKey));
        // Ctrl+↑ / Ctrl+↓ there: its number steps; the list, the tree, the boxes and other modifiers as they were
        assert_eq!((route("rename", "Ctrl+↑"), route("rename", "Ctrl+↓"), route("rename", "↓")), (RenameStep(true), RenameStep(false), Shell));
        assert_eq!((l("Ctrl+↑"), route("tree", "Ctrl+↓"), route("addr", "Ctrl+↑"), route("filter", "Ctrl+↓")), (Shell, Shell, BoxKey, BoxKey));
        assert_eq!((route("rename", "Ctrl+Shift+↑"), route("rename", "Alt+↑"), route("rename", "Ctrl+Alt+↑")), (Shell, Up, Nudge(0, -1)));
        assert_eq!((l("Ctrl+F3"), l("Ctrl+F5"), l("Ctrl+F6")), (Sort(0), Sort(1), Sort(2)));
        // Ctrl+Shift+1 … 8: the list's view, 9: every pane's; 0 and the number pad are not ours, the boxes and a rename box keep theirs
        for n in 0..8 {
            assert_eq!(route("", &format!("Ctrl+Shift+{}", n + 1)), View(n));
        }
        assert_eq!((l("Ctrl+Shift+9"), l("Ctrl+Shift+0"), l("Ctrl+Alt+Shift+2")), (ViewAll, Shell, Typing));
        assert_eq!((route("addr", "Ctrl+Shift+9"), route("filter", "Ctrl+Shift+9"), route("rename", "Ctrl+Shift+9")), (BoxKey, BoxKey, Shell));
        assert_eq!((route("addr", "Ctrl+Shift+2"), route("filter", "Ctrl+Shift+2"), route("rename", "Ctrl+Shift+2")), (BoxKey, BoxKey, Shell));
        assert_eq!((l("Ctrl+2"), l("Alt+Shift+2")), (Pane(1), SendTab(1)));
        let (yes, no) = (|| true, || false);
        let c = KeyCtx { addr: false, filt: false, tabs: true, panes: 9, typed_ago: None, slash: true, list: &yes, in_main: &yes, renaming: &no };
        assert_eq!([VK_NUMPAD2, VK_NUMPAD9].map(|k| key_route(k, true, true, false, &c)), [Shell, Shell]);
        // Ctrl+.: the list's menu of what fits the selection; the boxes and a rename box keep theirs, '.' alone types
        assert_eq!((l("Ctrl+."), route("addr", "Ctrl+."), route("filter", "Ctrl+."), route("rename", "Ctrl+.")), (FitMenu, BoxKey, BoxKey, Shell));
        assert_eq!((l("."), route("addr", "."), l("Ctrl+Shift+."), l("Ctrl+Alt+.")), (Shell, BoxKey, Shell, Typing));
        // Ctrl+Q: the list's quick view; the boxes keep theirs, Ctrl+Shift+Q is not ours
        assert_eq!((l("Ctrl+Q"), route("addr", "Ctrl+Q"), route("filter", "Ctrl+Q"), l("Ctrl+Shift+Q")), (Glance, BoxKey, BoxKey, Shell));
        assert_eq!(route_with("", "Ctrl+T", false, 9, None), Shell);
        // Ctrl+Shift+T: from the list and the boxes, with tabs off too (closed panes); AltGr+Shift+T: not ours
        assert_eq!((l("Ctrl+Shift+T"), route("addr", "Ctrl+Shift+T"), route("filter", "Ctrl+Shift+T")), (ReopenTab, ReopenTab, ReopenTab));
        assert_eq!((route_with("", "Ctrl+Shift+T", false, 9, None), l("Ctrl+T")), (ReopenTab, NewTab));
        assert_ne!(l("Ctrl+Alt+Shift+T"), ReopenTab);
        assert_eq!(route_with("", "Ctrl+Enter", false, 9, None), Shell);
        assert_eq!((l("Ctrl+Enter"), l("Ctrl+Shift+Enter")), (OpenTabs(false), OpenTabs(true)));
        // the address bar's Ctrl+Shift+Enter: as administrator; Ctrl+Enter: the command on the selected files; its
        // other Enters as typed; the filter's Ctrl+Enter: every pane's filter
        assert_eq!((route("addr", "Ctrl+Shift+Enter"), route("addr", "Ctrl+Enter")), (AddrGo(true), AddrRunSel));
        assert_eq!((route("addr", "Enter"), route("addr", "Shift+Enter")), (AddrGo(false), AddrGo(false)));
        assert_eq!((route("filter", "Ctrl+Enter"), route_with("addr", "Ctrl+Enter", false, 9, None)), (FilterAll, AddrRunSel));
        assert_eq!(route("addr", "Ctrl+Alt+Shift+Enter"), AddrGo(false));
        // the address bar's Alt+Enter: a new tab (tabs on); AltGr (Ctrl+Alt), Alt+Shift and tabs off: as typed;
        // the list's Alt+Enter stays Explorer's Properties, the filter's Enter its own
        assert_eq!((route("addr", "Alt+Enter"), route_with("addr", "Alt+Enter", false, 9, None)), (AddrTab, AddrGo(false)));
        assert_eq!((route("addr", "Ctrl+Alt+Enter"), route("addr", "Alt+Shift+Enter")), (AddrGo(false), AddrGo(false)));
        assert_eq!((l("Alt+Enter"), route("filter", "Alt+Enter")), (Shell, FilterApply));
        assert_eq!(route("filter", "Ctrl+Shift+Enter"), FilterApply);
        // Ctrl+Alt+Enter: the list's pane sizes, tabs on or off; the boxes and a rename box keep their Enter
        assert_eq!((l("Ctrl+Alt+Enter"), route_with("", "Ctrl+Alt+Enter", false, 9, None), l("Ctrl+Alt+Shift+Enter")), (Size, Size, Shell));
        assert_eq!((route("filter", "Ctrl+Alt+Enter"), route("rename", "Ctrl+Alt+Enter")), (FilterApply, Shell));
        // Alt+Shift+Enter: the list's app menu, tabs on or off; the boxes and a rename box keep their Enter
        assert_eq!((l("Alt+Shift+Enter"), route_with("", "Alt+Shift+Enter", false, 9, None)), (OpenWith, OpenWith));
        assert_eq!((route("addr", "Alt+Shift+Enter"), route("filter", "Alt+Shift+Enter"), route("rename", "Alt+Shift+Enter")), (AddrGo(false), FilterApply, Shell));
        // the filter's Shift+Enter: a Windows search of the folder and its subfolders; every other Enter but Ctrl+Enter applies
        assert_eq!((route("filter", "Shift+Enter"), route("filter", "Enter")), (FilterSearch, FilterApply));
        assert_eq!((route("filter", "Alt+Shift+Enter"), route("filter", "Ctrl+Alt+Shift+Enter")), (FilterApply, FilterApply));
        assert_eq!((route("addr", "Shift+Enter"), route_with("filter", "Shift+Enter", false, 1, None)), (AddrGo(false), FilterSearch));
        assert_eq!((route_with("", "Ctrl+4", true, 4, None), route_with("", "Ctrl+5", true, 4, None)), (Pane(3), Shell));
        // Ctrl+`: the last pane, from the list and the boxes; AltGr+` (Ctrl+Alt) types, Ctrl+Shift+` stays the view's
        assert_eq!((l("Ctrl+`"), route("addr", "Ctrl+`"), route("filter", "Ctrl+`")), (LastPane, LastPane, LastPane));
        assert_eq!((l("Ctrl+Alt+`"), route("addr", "Ctrl+Alt+`"), l("Ctrl+Shift+`"), l("`")), (Typing, Typing, Shell, Shell));
        for k in ["Alt+PgDn", "F3", "F7", "Insert"] {
            assert_eq!(route("addr", k), BoxKey, "{k}");
        }
        assert_eq!(route("addr", "Ctrl+Alt+L"), Typing); // AltGr+L
        assert_eq!((l("Ctrl+Alt+←"), l("Alt+Shift+←"), l("Ctrl+Alt+Shift+↓")), (Nudge(-1, 0), MovePane(-1, 0), Swap(0, 1)));
        assert_eq!((l("Ctrl+Insert"), l("Ctrl+Num+")), (Shell, Shell));
        // F8 / Shift+F8: the list's step through the selection; the boxes keep theirs
        assert_eq!((l("F8"), l("Shift+F8"), route("addr", "F8")), (NextSel(1), NextSel(-1), BoxKey));
        // Ctrl+F8: the list's groupings; the boxes and a rename box keep theirs, the other F8s stay the view's
        assert_eq!((l("Ctrl+F8"), route("addr", "Ctrl+F8"), route("filter", "Ctrl+F8"), route("rename", "Ctrl+F8")), (GroupBy, BoxKey, BoxKey, Shell));
        assert_eq!((l("Alt+F8"), l("Ctrl+Shift+F8"), l("Ctrl+Alt+F8")), (Shell, Shell, Shell));
        // Alt+End / Alt+Home, with Shift too: the list's jump between groups; the boxes and a rename box keep theirs,
        // End alone, Shift+End and Ctrl+End stay the view's
        assert_eq!((l("Alt+End"), l("Alt+Home"), l("Alt+Shift+End"), l("Alt+Shift+Home")), (Edge(1, false), Edge(-1, false), Edge(1, true), Edge(-1, true)));
        assert_eq!((route("addr", "Alt+End"), route("filter", "Alt+Shift+Home"), route("rename", "Alt+Home")), (BoxKey, BoxKey, Shell));
        assert_eq!((l("End"), l("Shift+End"), l("Ctrl+End")), (Shell, Shell, Shell));
        // Num/: the list's; the boxes type a '/', Ctrl+Num/ stays the view's
        assert_eq!((l("Num/"), l("Shift+Num/"), route("addr", "Num/"), l("Ctrl+Num/")), (RestoreSel, RestoreSel, BoxKey, Shell));
        // Ctrl+Shift+X: the list's; the boxes and a rename box keep theirs, Ctrl+X stays the view's cut
        assert_eq!((l("Ctrl+Shift+X"), route("addr", "Ctrl+Shift+X"), route("filter", "Ctrl+Shift+X"), route("rename", "Ctrl+Shift+X")), (OnlySel, BoxKey, BoxKey, Shell));
        assert_eq!((l("Ctrl+X"), l("Ctrl+Alt+Shift+X")), (Shell, Typing));
        // Ctrl+Shift+Del: the list's only (never from a box being typed in); Del, Shift+Del, Ctrl+Del stay the view's
        assert_eq!((l("Ctrl+Shift+Del"), route("addr", "Ctrl+Shift+Del"), route("filter", "Ctrl+Shift+Del"), route("rename", "Ctrl+Shift+Del")), (FastDelete, BoxKey, BoxKey, Shell));
        assert_eq!((l("Del"), l("Shift+Del"), l("Ctrl+Del"), l("Ctrl+Alt+Shift+Del")), (Shell, Shell, Shell, Shell));
        assert_eq!(route_with("", "Space", true, 9, Some(Duration::from_millis(300))), Shell);
        assert_eq!(l("Space"), Peek);
        assert_eq!((l("Ctrl+Shift+S"), l("Ctrl+F4"), l("Shift+Num+"), l("Num\u{2212}")), (Save, FocusAddr, Match(false), Match(true)));
        // Alt+Num+ / Alt+Num−: the focused item's extension, in the list only; Num+ alone, Ctrl+Num+ (column fit),
        // Alt+Shift+Num+, AltGr (Ctrl+Alt) and the boxes (hex input) stay as they were
        assert_eq!((l("Alt+Num+"), l("Alt+Num\u{2212}"), l("Num+"), l("Num*")), (SameExt(false), SameExt(true), Match(false), Invert));
        // Alt+Num*: the selected files' pairs, in the list only
        assert_eq!((l("Alt+Num*"), route("addr", "Alt+Num*"), route("filter", "Alt+Num*"), route("rename", "Alt+Num*")), (SamePair, BoxKey, BoxKey, Shell));
        assert_eq!((l("Ctrl+Num*"), l("Alt+Shift+Num*"), l("Ctrl+Alt+Num*")), (Shell, Shell, Typing));
        assert_eq!((l("Ctrl+Num+"), l("Alt+Shift+Num+"), l("Ctrl+Alt+Num+")), (Shell, Shell, Typing));
        assert_eq!((route("addr", "Alt+Num+"), route("filter", "Alt+Num\u{2212}"), route("rename", "Alt+Num+")), (BoxKey, BoxKey, Shell));
        assert_eq!((l("Alt+1"), l("Alt+9"), l("Ctrl+Shift+Tab"), l("Ctrl+Shift+PgUp")), (NthTab(1), NthTab(9), CyclePane(-1), MoveTab(-1)));
        // Alt+Shift+1 … 9: the tab to that pane, from the boxes too; tabs off or past the pane count: not ours,
        // AltGr+Shift (Ctrl+Alt) types
        assert_eq!((l("Alt+Shift+3"), route("addr", "Alt+Shift+1"), route("filter", "Alt+Shift+9")), (SendTab(2), SendTab(0), SendTab(8)));
        assert_eq!((route_with("", "Alt+Shift+3", false, 9, None), route_with("", "Alt+Shift+5", true, 4, None), l("Ctrl+Alt+Shift+3")), (Shell, Shell, Typing));
        // Ctrl+E: the list's own (editor); the tree keeps Ctrl+Shift+E, the boxes keep their Ctrl+E
        assert_eq!((l("Ctrl+E"), l("Ctrl+Shift+E")), (Edit, Tree));
        assert_eq!((route("addr", "Ctrl+E"), route("filter", "Ctrl+E"), route("addr", "Ctrl+Shift+E")), (BoxKey, BoxKey, Tree));
        // Ctrl+P: from the list and both boxes; Ctrl+Shift+P stays the view's / the box's
        assert_eq!((l("Ctrl+P"), route("addr", "Ctrl+P"), route("filter", "Ctrl+P")), (Switch, Switch, Switch));
        assert_eq!((l("Ctrl+Shift+P"), route("addr", "Ctrl+Shift+P")), (Shell, BoxKey));
        // Ctrl+Shift+G: a subfolder by name, from the list, both boxes and a rename box; Ctrl+G stays the Windows
        // folders', AltGr+Shift+G types
        assert_eq!((l("Ctrl+Shift+G"), route("addr", "Ctrl+Shift+G"), route("filter", "Ctrl+Shift+G"), route("rename", "Ctrl+Shift+G")), (SubFolder, SubFolder, SubFolder, SubFolder));
        assert_eq!((l("Ctrl+G"), l("Ctrl+Alt+Shift+G")), (GoMenu, Typing));
        // Alt+F7: find in files, from the list and both boxes; F7's other forms stay as they were
        assert_eq!((l("Alt+F7"), route("addr", "Alt+F7"), route("filter", "Alt+F7"), l("F7"), l("Shift+F7"), l("Ctrl+F7"), l("Ctrl+Alt+F7")), (Grep, Grep, Grep, NewFolder, NewText, Group, Shell));
        assert_eq!((l("Ctrl+Shift+F7"), route("addr", "Ctrl+Shift+F7"), l("Ctrl+Alt+Shift+F7")), (Ungroup, BoxKey, Shell));
        // Ctrl+Shift+V: the list's paste-and-go; the boxes and an edit box in the list (F2 rename) keep their paste
        assert_eq!((l("Ctrl+Shift+V"), l("Ctrl+V"), route("addr", "Ctrl+Shift+V"), route("filter", "Ctrl+Shift+V")), (PasteGo, Paste, BoxKey, BoxKey));
        assert_eq!((route("rename", "Ctrl+Shift+V"), l("Ctrl+Alt+Shift+V")), (Shell, Typing)); // AltGr+Shift+V: a character
        // Ctrl+Shift+J: the list's shortcut original; the boxes and a rename box keep theirs
        assert_eq!((l("Ctrl+Shift+J"), route("addr", "Ctrl+Shift+J"), route("filter", "Ctrl+Shift+J"), route("rename", "Ctrl+Shift+J")), (LinkTarget, BoxKey, BoxKey, Shell));
        // Ctrl+J: the list's, to what the last copy brought; the boxes and a rename box keep theirs
        assert_eq!((l("Ctrl+J"), route("addr", "Ctrl+J"), route("filter", "Ctrl+J"), route("rename", "Ctrl+J")), (Arrived, BoxKey, BoxKey, Shell));
        assert_eq!((l("Ctrl+Alt+J"), l("Ctrl+Alt+Shift+J")), (Typing, Typing));
        // Ctrl+Shift+K: the list's columns; the boxes and a rename box keep theirs, Ctrl+K stays the tab's, AltGr+Shift+K types
        assert_eq!((l("Ctrl+Shift+K"), route("addr", "Ctrl+Shift+K"), route("filter", "Ctrl+Shift+K"), route("rename", "Ctrl+Shift+K")), (Columns, BoxKey, BoxKey, Shell));
        assert_eq!((l("Ctrl+K"), l("Ctrl+Alt+Shift+K")), (DupTab, Typing));
        // Ctrl+Shift+Y: navigate together, from the list and both boxes; Ctrl+Y stays the view's redo, AltGr+Shift+Y types
        assert_eq!((l("Ctrl+Shift+Y"), route("addr", "Ctrl+Shift+Y"), route("filter", "Ctrl+Shift+Y")), (Lock, Lock, Lock));
        assert_eq!((l("Ctrl+Y"), l("Ctrl+Alt+Shift+Y")), (Shell, Typing));
        // Alt+Shift+- / =: split down / right, Ctrl+Shift+W: close the pane; from the boxes too, tabs on or off.
        // Ctrl+W stays the tab's; Alt+- / Alt+= alone and AltGr+Shift+- / = (a character) are not ours
        assert_eq!((l("Alt+Shift+-"), l("Alt+Shift+="), route("addr", "Alt+Shift+="), route("filter", "Alt+Shift+-")), (Split(false), Split(true), Split(true), Split(false)));
        assert_eq!((l("Ctrl+Shift+W"), route("addr", "Ctrl+Shift+W"), route_with("", "Ctrl+Shift+W", false, 9, None)), (ClosePane, ClosePane, ClosePane));
        assert_eq!((l("Ctrl+W"), route_with("", "Ctrl+W", false, 9, None)), (CloseTab, Shell));
        assert_eq!((l("Alt+-"), l("Alt+="), l("Ctrl+Alt+Shift+-"), l("Ctrl+Alt+Shift+W")), (Shell, Shell, Typing, Typing));
        // Ctrl+Shift+I: the recent notes, from the list, both boxes and a rename box; Ctrl+I and Ctrl+Alt+I are not
        // it (the view's / AltGr's), nor is AltGr+Shift+I (a character)
        assert_eq!((l("Ctrl+Shift+I"), route("addr", "Ctrl+Shift+I"), route("filter", "Ctrl+Shift+I"), route("rename", "Ctrl+Shift+I")), (NoteLog, NoteLog, NoteLog, NoteLog));
        assert_eq!((l("Ctrl+I"), route("addr", "Ctrl+I"), l("Ctrl+Alt+I"), l("Ctrl+Alt+Shift+I")), (Shell, BoxKey, Typing, Typing));
        // F11: full screen, from the list and both boxes; with Ctrl, Shift or Alt not ours; outside the main window
        // (a popup or dialog of Grids') not either
        assert_eq!((l("F11"), route("addr", "F11"), route("filter", "F11"), route("rename", "F11")), (FullScreen, FullScreen, FullScreen, FullScreen));
        assert_eq!((l("Shift+F11"), l("Ctrl+F11"), l("Alt+F11"), route("addr", "Shift+F11")), (Shell, Shell, Shell, BoxKey));
        // Tab / Shift+Tab in the address bar: its name completion; the filter's Tab and Ctrl+Tab (the panes) as before
        assert_eq!((route("addr", "Tab"), route("addr", "Shift+Tab"), route("filter", "Tab"), l("Tab")), (AddrComplete(false), AddrComplete(true), BoxKey, Shell));
        assert_eq!((route("addr", "Ctrl+Tab"), route("addr", "Alt+Tab"), route("rename", "Tab")), (CyclePane(1), BoxKey, Shell));
        // ↑ / ↓ in the address bar: its command history; with Alt the folders' as before, with Ctrl or Shift the box's;
        // a rename box's stay its own
        assert_eq!((route("addr", "↑"), route("addr", "↓"), route("rename", "↑"), l("↑")), (AddrHist(true), AddrHist(false), Shell, Shell));
        // in the filter: ↓ its first match, ↑ its history; Alt+↓ the file types, Alt+↑ the folder above, the rest the box's
        assert_eq!((route("filter", "↓"), route("filter", "↑"), route("filter", "Alt+↓"), route("filter", "Alt+↑")), (FilterDown, FilterHist, KindMenu, Up));
        assert_eq!((route("filter", "Shift+↓"), route("filter", "Ctrl+↑"), l("↓")), (BoxKey, BoxKey, Shell));
        assert_eq!((route("addr", "Alt+↑"), route("addr", "Shift+↑"), route("addr", "Ctrl+↓")), (Up, BoxKey, BoxKey));
        let (no, yes) = (|| false, || true);
        let away = KeyCtx { addr: false, filt: false, tabs: true, panes: 9, typed_ago: None, slash: true, list: &no, in_main: &no, renaming: &no };
        assert_eq!(key_route(VK_F11, false, false, false, &away), Shell);
        let main_only = KeyCtx { addr: false, filt: false, tabs: true, panes: 9, typed_ago: None, slash: true, list: &no, in_main: &yes, renaming: &no };
        assert_eq!(key_route(VK_F11, false, false, false, &main_only), FullScreen);
        // Shift+F1 from a popup of Grids' (no main window to point at): Help as before
        assert_eq!((key_route(VK_F1, false, true, false, &away), key_route(VK_F1, false, true, false, &main_only)), (Help, WhatsThis));
        // '/': quick find in the list only; the boxes and a rename box type it, Ctrl+/ and Num/ stay as they were
        assert_eq!((l("/"), route("addr", "/"), route("filter", "/"), route("rename", "/")), (QuickFind, BoxKey, BoxKey, Shell));
        assert_eq!((l("Ctrl+/"), l("Num/"), l("Shift+/"), l("Alt+/")), (Keys, RestoreSel, Shell, Shell));
        // Ctrl+;: letters on the files in view, from the list only; AltGr+; and ; alone type
        assert_eq!((l("Ctrl+;"), route("addr", "Ctrl+;"), route("filter", "Ctrl+;"), route("rename", "Ctrl+;")), (Hints, BoxKey, BoxKey, Shell));
        assert_eq!((l(";"), l("Ctrl+Shift+;"), l("Ctrl+Alt+;")), (Shell, Shell, Typing));
        // a layout where that key is no '/' (German '#'): typing, as before
        let list = || true;
        let hash = KeyCtx { addr: false, filt: false, tabs: true, panes: 9, typed_ago: None, slash: false, list: &list, in_main: &list, renaming: &no };
        assert_eq!(key_route(VK_OEM_2, false, false, false, &hash), Shell);
    }

    // The address bar's Tab: the readings of the text (path, then a command's last word), the names that match
    // (folders first, Explorer's order, hidden as shown, hidden+system never), the text filled in, and the stepping.
    #[test]
    fn tab_completion() {
        let t = |keep: &str, head: &str, dir: &str, partial: &str, arg: bool, quoted: bool| TabTarget {
            keep: keep.into(),
            head: head.into(),
            dir: dir.into(),
            partial: partial.into(),
            arg,
            quoted,
        };
        let cur = Some(r"C:\Users\Me");
        let p = |head: &str, dir: &str, partial: &str| t("", head, dir, partial, false, false);
        let cases: &[(&str, Vec<TabTarget>)] = &[
            (r"C:\Pro", vec![p(r"C:\", r"C:\", "Pro")]),
            ("doc", vec![p("", r"C:\Users\Me", "doc")]),
            (r"..\사진", vec![p(r"..\", r"C:\Users\Me\..\", "사진")]),
            (r"\\srv\share\Re", vec![p(r"\\srv\share\", r"\\srv\share\", "Re")]),
            ("C:/Users/Pu", vec![p("C:/Users/", "C:/Users/", "Pu")]),
            (r"C:\Program Files\Co", vec![p(r"C:\Program Files\", r"C:\Program Files\", "Co"), t(r"C:\Program ", r"Files\", r"C:\Users\Me\Files\", "Co", true, false)]),
            // a command's last word: after the whole text as a path ("code READ" in this folder) finds nothing
            ("code READ", vec![p("", r"C:\Users\Me", "code READ"), t("code ", "", r"C:\Users\Me", "READ", true, false)]),
            (r"code src\ma", vec![p(r"code src\", r"C:\Users\Me\code src\", "ma"), t("code ", r"src\", r"C:\Users\Me\src\", "ma", true, false)]),
            // an opening quote alone (still typing): the quoted word only; a closed one or a wildcard: nothing
            (r#"code "My Fo"#, vec![t("code ", "", r"C:\Users\Me", "My Fo", true, true)]),
            (r#""C:\Program Fi"#, vec![t("", r"C:\", r"C:\", "Program Fi", true, true)]),
            (r#"code "a b""#, vec![]),
            ("*.txt", vec![]),
        ];
        for (text, want) in cases {
            assert_eq!(&complete_target(text, cur), want, "{text}");
        }
        // a shell place or zip (no pane folder): absolute paths only
        assert_eq!(complete_target("doc", None), vec![]);
        assert_eq!(complete_target(r"D:\x", None), vec![p(r"D:\", r"D:\", "x")]);
        // matches: any case, folders first, '2' before '10', hidden only when shown, hidden+system never
        let (d, h, s) = (0x10u32, 0x2u32, 0x4u32);
        let names = || {
            [("doc10", d), ("DOCX.txt", 0), ("Doc2", d), ("docs.txt", 0), ("Desktop", d), ("docz", d | h), ("docy", h | s), ("ado", 0)]
                .into_iter()
                .map(|(n, a)| (n.to_string(), a))
        };
        let pick = |partial: &str, hidden: bool| complete_pick(names(), partial, hidden).into_iter().map(|(n, f)| format!("{n}{}", if f { "\\" } else { "" })).collect::<Vec<_>>();
        assert_eq!(pick("doc", false), ["Doc2\\", "doc10\\", "docs.txt", "DOCX.txt"]);
        assert_eq!(pick("DOC", true), ["Doc2\\", "doc10\\", "docz\\", "docs.txt", "DOCX.txt"]);
        assert_eq!(pick("xyz", true), Vec::<String>::new());
        assert_eq!(pick("", false).len(), 6);
        // filled in: a folder ends in '\'; a command's argument with a space is quoted, with no '\' before the quote
        let fill = |text: &str, k: usize, name: &str, folder: bool| complete_fill(&complete_target(text, cur)[k], name, folder);
        assert_eq!(fill(r"C:\Pro", 0, "Program Files", true), r"C:\Program Files\");
        assert_eq!(fill(r"..\사", 0, "사진", true), r"..\사진\");
        assert_eq!(fill("C:/Users/Pu", 0, "Public", true), r"C:/Users/Public\");
        assert_eq!(fill("code READ", 1, "README.md", false), "code README.md");
        assert_eq!(fill("code READ", 1, "Read Me.md", false), r#"code "Read Me.md""#);
        assert_eq!(fill(r#"code "My Fo"#, 0, "My Folder", true), r#"code "My Folder""#);
        assert_eq!(fill(r"code src\ma", 1, "main.rs", false), r"code src\main.rs");
        assert_eq!(fill("cd sr", 1, "src", true), r"cd src\");
        // Tab steps on, Shift+Tab back, round both ways
        assert_eq!((tab_step(0, 3, false), tab_step(1, 3, false), tab_step(2, 3, false)), (1, 2, 0));
        assert_eq!((tab_step(0, 3, true), tab_step(2, 3, true), tab_step(0, 1, false), tab_step(0, 1, true)), (2, 1, 0, 0));
        assert_eq!(tab_note(2, 12, "Documents", false), "Tab 3/12 · Documents · Tab next, Shift+Tab back");
        assert!(tab_note(2, 12, "문서", true).starts_with("Tab 3/12 · 문서 · ") && tab_note(0, 1, "a", true).contains("하나"));
        assert!(!tab_note(0, 1, "a", false).contains('/'));
    }

    // The address bar's ↑ / ↓: what is remembered (newest first, once, a leading space keeps it out, CMD_HIST at most),
    // kept in grids.ini but never in a session file, and the stepping from what was typed and back to it.
    #[test]
    fn command_history() {
        let mut h = Vec::new();
        for c in ["wt", "code .", "", "  ", " net use X: /user:me pw", "git status ", "wt", "Code README.md"] {
            remember_cmd(&mut h, c);
        }
        assert_eq!(h, ["Code README.md", "wt", "git status", "code ."]);
        let mut many = h.clone();
        (0..40).for_each(|k| remember_cmd(&mut many, &format!("cmd /k echo {k}")));
        assert_eq!((many.len(), many[0].as_str()), (CMD_HIST, "cmd /k echo 39"));
        // a line break can't turn into a key of its own; a hand-made long list is cut
        let s = Session { cmd_hist: vec!["set A=b=c".into(), "x\np0=C:\\evil".into()], ..Default::default() };
        let back = Session::parse(&s.to_ini());
        assert_eq!((back.cmd_hist, back.paths[0].as_str()), (vec!["set A=b=c".to_string()], ""));
        assert!(!s.snapshot().contains("A=b=c"));
        assert_eq!(Session::parse(&"addr_cmd=wt\n".repeat(40)).cmd_hist.len(), CMD_HIST);
        // nothing typed: all; else those starting with it, any case, not the text itself
        assert_eq!(cmd_match(&h, ""), h);
        assert_eq!(cmd_match(&h, "co"), ["Code README.md", "code ."]);
        assert_eq!(cmd_match(&h, "code ."), Vec::<String>::new());
        assert_eq!(cmd_match(&h, "zip"), Vec::<String>::new());
        // ↑ older, staying on the oldest; ↓ newer, past the newest back to what was typed
        assert_eq!((cmd_step(0, 3, true), cmd_step(2, 3, true), cmd_step(0, 1, true)), (Some(1), Some(2), Some(0)));
        assert_eq!((cmd_step(2, 3, false), cmd_step(0, 3, false)), (Some(1), None));
        assert!(cmd_note(2, 12, false).starts_with("Command history 3/12 ") && cmd_note(2, 12, true).starts_with("명령 기록 3/12 "));
    }

    // ↑ in the filter: FILTER_HIST filters kept as the commands are, in grids.ini but never in a session file; from a
    // text typed those starting with it, with a used filter still in the box all the others.
    #[test]
    fn filter_history() {
        let mut h = Vec::new();
        for f in ["*.psd;*.ai", "report", "", " secret", "*.pdf", "*.psd;*.ai "] {
            remember_typed(&mut h, f, FILTER_HIST);
        }
        assert_eq!(h, ["*.psd;*.ai", "*.pdf", "report"]);
        let mut many = h.clone();
        (0..40).for_each(|k| remember_typed(&mut many, &format!("f{k}"), FILTER_HIST));
        assert_eq!((many.len(), many[0].as_str()), (FILTER_HIST, "f39"));
        let s = Session { filter_hist: vec!["*.psd;*.ai".into(), "x\np0=C:\\evil".into()], ..Default::default() };
        let back = Session::parse(&s.to_ini());
        assert_eq!((back.filter_hist, back.paths[0].as_str()), (vec!["*.psd;*.ai".to_string()], ""));
        assert!(!s.snapshot().contains("*.psd"));
        assert_eq!(Session::parse(&"filter_hist=a\n".repeat(40)).filter_hist.len(), FILTER_HIST);
        assert_eq!(filter_match(&h, ""), h);
        assert_eq!(filter_match(&h, "*.P"), ["*.psd;*.ai", "*.pdf"]);
        assert_eq!(filter_match(&h, "*.pdf"), ["*.psd;*.ai", "report"]);
        assert_eq!(filter_match(&h, "zip"), Vec::<String>::new());
        assert!(filter_note(1, 7, false).starts_with("Filter history 2/7 ") && filter_note(1, 7, true).starts_with("필터 기록 2/7 "));
    }

    // ↓ in the filter: the first item in the list's order whose own name matches, a folder kept only to browse passed
    // over; the held ↓'s repeats don't end its wait, any other input does.
    #[test]
    fn filter_first_match() {
        let list = [(4, Some("Archive")), (0, None), (2, Some("보고서 모음")), (1, Some("Logo.PSD")), (3, Some("보고서.hwp"))];
        let first = |typed: &str| first_match(list.iter().map(|&(k, n)| (k, n.map(String::from))), &filter_spec(typed)).map(|h| h.0);
        assert_eq!((first("*.ai;*.psd"), first("arch"), first("ㅂㄱㅅ"), first("*.hwp"), first("zip")), (Some(1), Some(4), Some(2), Some(3), None));
        let (fresh, repeat) = (0x0150_0001isize, 0x4150_0001isize);
        assert!(!first_cancels(WM_KEYDOWN, VK_DOWN.0, repeat) && first_cancels(WM_KEYDOWN, VK_DOWN.0, fresh));
        assert!(!first_cancels(WM_KEYDOWN, VK_SHIFT.0, fresh) && !first_cancels(WM_KEYUP, VK_DOWN.0, fresh) && !first_cancels(WM_MOUSEMOVE, 0, 0));
        assert!([WM_LBUTTONDOWN, WM_RBUTTONDOWN, WM_MOUSEWHEEL, WM_NCLBUTTONDOWN].iter().all(|&m| first_cancels(m, 0, 0)));
    }

    // Names a Mac stored apart (NFD) match what a keyboard types (NFC), and the other way round; the rest as before.
    #[test]
    fn filter_mac_names() {
        let bogo = "\u{1107}\u{1169}\u{1100}\u{1169}\u{1109}\u{1165}"; // 보고서
        let hwp = format!("{bogo}.hwp");
        let (hwp, cafe) = (hwp.as_str(), "cafe\u{301}.txt");
        let takes = |typed: &str, name: &str| first_match([(0, Some(name.to_string()))].into_iter(), &filter_spec(typed)).is_some();
        for (typed, name, want) in [
            ("보고서", hwp, true),
            ("*.pdf;보고?.HWP", hwp, true),
            ("ㅂㄱㅅ", hwp, true),
            ("caf\u{E9}", cafe, true),
            ("caf?.txt", cafe, true),
            (bogo, "보고서.hwp", true),
            ("cafe\u{301}*", "caf\u{E9}.txt", true),
            (bogo, hwp, true),
            ("보고사", hwp, false),
            ("ㅅㅈ", hwp, false),
            ("caf\u{E8}", cafe, false),
            ("*.pdf", hwp, false),
            ("보고서", "보고서.hwp", true),
            ("*.txt", "a.txt", true),
            ("a?.txt", "a.txt", false),
        ] {
            assert_eq!(takes(typed, name), want, "{typed} / {name}");
            // Num+ matches the same way, without the initials
            let spec = filter_spec(typed);
            let fits = name_fits(name, &HSTRING::from(&spec), composed(&spec).map(HSTRING::from).as_ref());
            assert_eq!(fits, want && typed != "ㅂㄱㅅ", "{typed} / {name}");
        }
    }

    // '!' pieces leave names out, in the filter and (without the initials) in Num+'s box.
    #[test]
    fn filter_leaves_out() {
        let hwp = "\u{1107}\u{1169}\u{1100}\u{1169}\u{1109}\u{1165}.hwp"; // 보고서.hwp as a Mac stores it
        for (typed, name, want) in [
            ("*.pdf;*.txt", "a.txt", true),
            ("*.pdf;!초안", "계약.pdf", true),
            ("*.pdf;!초안", "계약 초안.pdf", false),
            ("*.pdf;!초안", "계약.hwp", false),
            ("!초안;*.pdf;*.hwp", "계약.hwp", true), // in any order
            ("!*.tmp", "a.txt", true),
            ("!*.tmp", "a.TMP", false),
            ("!Draft", "my dRAFT.txt", false),
            ("!*.tmp;!old", "old.txt", false),
            ("*.txt;!", "a.txt", true),
            ("!보고서", hwp, false),
            ("!사진", hwp, true),
            ("*.hwp;!보고?.hwp", hwp, false),
            ("*!*", "wow!.txt", true), // names with a '!' in them
            ("*!*", "wow.txt", false),
            ("!!", "wow!.txt", false),
            ("!!wow", "wow.txt", true),
        ] {
            for initials in [false, true] {
                assert_eq!(spec_takes(&filter_spec(typed), name, initials), want, "{typed} / {name}");
            }
        }
        for (typed, name) in [("!ㅂㄱㅅ", "보고서.hwp"), ("*.hwp;!ㅂㄱㅅ", "보고서.hwp"), ("!ㅂㄱㅅ", hwp)] {
            let spec = filter_spec(typed);
            assert!(!spec_takes(&spec, name, true) && spec_takes(&spec, name, false) && spec_takes(&spec, "사진.hwp", true), "{typed}");
        }
    }

    // Keep Grids on top: only while switched on and neither maximized nor full screen.
    #[test]
    fn on_top_rests_when_it_fills_the_screen() {
        for (on, max, full) in (0..8).map(|n| (n & 1 != 0, n & 2 != 0, n & 4 != 0)) {
            assert_eq!(top_now(on, max, full), (on, max, full) == (true, false, false), "{on} {max} {full}");
        }
    }

    // Hide Grids from screen sharing: the title keeps the folder to itself, and is as ever while off.
    #[test]
    fn hidden_title_names_no_folder() {
        for disp in [r"C:\Users\Payroll", r"\\srv\Payroll", ""] {
            for ko in [false, true] {
                assert_eq!(shown_title(disp, false, ko), window_title(disp));
                let t = shown_title(disp, true, ko);
                assert!(t.starts_with("Grids - ") && !t.contains("Payroll"), "{t}");
            }
        }
        assert_ne!(shown_title("", true, false), shown_title("", true, true));
    }

    // Windows itself says what the window is set to. A session where it refuses (no desktop composition) proves nothing.
    #[test]
    fn capture_out_and_back() {
        unsafe {
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 50, 50, None, None, None, None).unwrap();
            let now = || {
                let mut v = u32::MAX;
                GetWindowDisplayAffinity(h, &mut v).unwrap();
                v
            };
            if capture_out(h, true) {
                assert_eq!(now(), WDA_EXCLUDEFROMCAPTURE.0);
                assert!(capture_out(h, false));
                assert_eq!(now(), WDA_NONE.0);
            }
            _ = DestroyWindow(h);
        }
    }

    // F11's full screen saves the window from before it (win_to_save): its restore rect and maximized flag, or the
    // half / quarter snap it showed, never the full screen rect; without full screen, as before.
    #[test]
    fn full_screen_saves_the_window_before() {
        let rc = |l, t, r, b| RECT { left: l, top: t, right: r, bottom: b };
        let wp = |r: RECT| WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, rcNormalPosition: r, ..Default::default() };
        let screen = rc(0, 0, 1920, 1080);
        // not full screen: was_max, the snap, rcNormalPosition as ever
        assert_eq!(win_to_save(None, false, None, rc(10, 20, 810, 620)), [10, 20, 810, 620, 0]);
        assert_eq!(win_to_save(None, false, Some(rc(0, 0, 960, 1040)), rc(10, 20, 810, 620)), [0, 0, 960, 1040, 0]);
        assert_eq!(win_to_save(None, true, Some(rc(0, 0, 960, 1040)), rc(10, 20, 810, 620)), [10, 20, 810, 620, 1]);
        // full screen from a normal window: its rect, not the monitor's (now its rcNormalPosition), not maximized
        let f = FullSaved { wp: wp(rc(100, 50, 1300, 850)), style: 0, was_max: false, arranged: None };
        assert_eq!(win_to_save(Some(&f), false, None, screen), [100, 50, 1300, 850, 0]);
        // from maximized: still maximized over its old restore rect, whatever WM_SIZE left in was_max
        let f = FullSaved { wp: wp(rc(100, 50, 1300, 850)), style: 0, was_max: true, arranged: None };
        assert_eq!(win_to_save(Some(&f), false, None, screen), [100, 50, 1300, 850, 1]);
        // from a snap to the left half: that half, not the size from before the snap
        let f = FullSaved { wp: wp(rc(100, 50, 1300, 850)), style: 0, was_max: false, arranged: Some(rc(0, 0, 960, 1040)) };
        assert_eq!(win_to_save(Some(&f), false, Some(screen), screen), [0, 0, 960, 1040, 0]);
    }

    // Ctrl+Shift+J: a link's saved target as a plain path, then the folder shown and the name selected there.
    #[test]
    fn link_targets() {
        let s = |t: &str, d: &str| link_plain(t, d);
        let o = |p: &str| Some(p.to_string());
        // a junction's or symbolic link's prefixes off; a volume with no letter or a device: nowhere to go
        assert_eq!(s(r"\??\C:\Work\src", r"D:\l"), o(r"C:\Work\src"));
        assert_eq!(s(r"\\?\D:\Data\", r"D:\l"), o(r"D:\Data"));
        assert_eq!(s(r"\\?\UNC\srv\share\docs\a.txt", r"D:\l"), o(r"\\srv\share\docs\a.txt"));
        assert_eq!(s(r"\??\UNC\srv\share", r"D:\l"), o(r"\\srv\share"));
        assert_eq!((s(r"\\?\Volume{0b1c2d3e-0000-0000-0000-100000000000}\x", r"D:\l"), s(r"\\.\PhysicalDrive0", r"D:\l")), (None, None));
        // relative targets from the link's folder, `..` and `.` folded, never above the root
        assert_eq!(s(r"..\shared\lib.dll", r"C:\app\bin"), o(r"C:\app\shared\lib.dll"));
        assert_eq!(s(r".\data", r"C:\app\"), o(r"C:\app\data"));
        assert_eq!(s("sub/file.txt", r"C:\app"), o(r"C:\app\sub\file.txt"));
        assert_eq!(s(r"..\..\..\x", r"C:\a"), o(r"C:\x"));
        assert_eq!(s(r"\tools\x.exe", r"E:\a\b"), o(r"E:\tools\x.exe"));
        assert_eq!(s(r"..\y", r"\\srv\share\a"), o(r"\\srv\share\y"));
        assert_eq!((s("C:", r"D:\l"), s("C:x", r"D:\l")), (o(r"C:\"), None));
        // a .lnk's own path as it is
        assert_eq!(s(r"C:\Program Files\App\app.exe", r"C:\Users\u\Desktop"), o(r"C:\Program Files\App\app.exe"));
        let spot = |p: &str| target_spot(p);
        let at = |d: &str, n: Option<&str>| Spot { dir: d.into(), name: n.map(Into::into) };
        assert_eq!(spot(r"C:\Program Files\App\app.exe"), at(r"C:\Program Files\App", Some("app.exe")));
        assert_eq!(spot(r"C:\Work\src"), at(r"C:\Work", Some("src"))); // a folder too, as Explorer's
        assert_eq!(spot(r"C:\Work\src\"), at(r"C:\Work", Some("src")));
        assert_eq!(spot(r"C:\boot.ini"), at(r"C:\", Some("boot.ini")));
        assert_eq!((spot(r"D:\"), spot("D:")), (at(r"D:\", None), at(r"D:\", None)));
        assert_eq!(spot(r"\\srv\share\docs\a.txt"), at(r"\\srv\share\docs", Some("a.txt")));
        assert_eq!(spot(r"\\srv\share\docs"), at(r"\\srv\share", Some("docs")));
        assert_eq!((spot(r"\\srv\share"), spot(r"\\srv\share\")), (at(r"\\srv\share", None), at(r"\\srv\share", None)));
        assert!(fail_text(Fail::LinkNoPath, "Settings.lnk", true).contains("Settings.lnk"));
        assert_eq!(open_in_pick(ID_LINK), OpenPick::Shell);
    }

    // Ctrl+Shift+J on an item that is no link: its own folder, only where the pane lists items of other folders.
    #[test]
    fn item_places() {
        let (found, lib) = ("search-ms:query=x&crumb=location:C%3A%5CWork", r"::{031E4825-7B94-4DC3-B131-E946B44C8DD5}\Pictures.library-ms");
        let cases: &[(&str, &str, Option<(&str, &str)>)] = &[
            (found, r"C:\Work\2026\a.txt", Some((r"C:\Work\2026", "a.txt"))),
            (found, r"C:\Work\2026", Some((r"C:\Work", "2026"))), // a folder too
            (found, r"C:\a.txt", Some((r"C:\", "a.txt"))),
            (found, r"\\nas\share\docs\a.txt", Some((r"\\nas\share\docs", "a.txt"))),
            (found, r"\\nas\share\docs", Some((r"\\nas\share", "docs"))),
            (lib, r"D:\사진\2026\b.jpg", Some((r"D:\사진\2026", "b.jpg"))),
            (r"C:\Users\me\Desktop", r"C:\Users\Public\Desktop\App.url", Some((r"C:\Users\Public\Desktop", "App.url"))), // two folders in one
            (r"C:\Work", r"C:\Work\a.txt", None),
            (r"c:\WORK\", r"C:\Work\a.txt", None), // case, trailing '\'
            (r"C:\", r"C:\a.txt", None),
            (r"\\NAS\share\", r"\\nas\Share\a.txt", None),
            (r"C:\Work\old.zip", r"C:\Work\old.zip\a.txt", None),
            (RECYCLE_BIN, r"C:\$Recycle.Bin\S-1-5-21\$RAB12CD.txt", None),
            (RECYCLE_BIN, r"C:\Work\a.txt", None),
            (found, r"D:\$RECYCLE.BIN\S-1-5-21\$RAB12CD.txt", None),
            (THIS_PC, r"D:\", None),
            (THIS_PC, r"\\nas\share", None),
            (found, "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", None),
        ];
        for (here, item, want) in cases {
            let want = want.map(|(d, n)| Spot { dir: d.into(), name: Some(n.into()) });
            assert_eq!(item_place(here, item), want, "{item} in {here}");
        }
        for (dir, want) in [(r"D:\me\사진\2026", r"사진\2026"), (r"C:\a\b", r"a\b"), (r"C:\a", r"C:\a"), (r"C:\", r"C:\"), (r"\\nas\share", r"\\nas\share"), (r"\\nas\share\x", r"share\x")] {
            assert_eq!(dir_tail(dir), want);
        }
    }

    // Navigate together: the partner's folder after the other pane's move, from where the two were in step.
    #[test]
    fn lock_target_moves() {
        let cases: &[(&str, &str, &str, Option<&str>)] = &[
            // (from, to, partner's folder at `from`, partner's folder after)
            (r"C:\Work", r"C:\Work\src", r"D:\Backup", Some(r"D:\Backup\src")),         // into a subfolder
            (r"C:\Work\src", r"C:\Work", r"D:\Backup\src", Some(r"D:\Backup")),         // up
            (r"C:\Work\v1", r"C:\Work\v2", r"D:\B\v1", Some(r"D:\B\v2")),               // next folder (Alt+PgDn)
            (r"C:\Work", r"C:\Work\a\b", r"D:\B", Some(r"D:\B\a\b")),                   // two down at once (address bar)
            (r"C:\Work\a", r"C:\", r"D:\B\x", Some(r"D:\")),                            // up to the root: as far up (2)
            (r"C:\Work", r"C:\", r"D:\B", Some(r"D:\")),                                // the partner's root keeps its '\'
            (r"C:\Work", r"C:\", r"D:\", None),                                         // nothing above the partner's root
            (r"C:\Work", r"C:\Work", r"D:\B", Some(r"D:\B")),                           // a reload: where it is
            (r"c:\WORK\", r"C:\work\Src", r"D:\B\", Some(r"D:\B\Src")),                 // case, trailing '\'
            (r"C:\Über", r"C:\über\x", r"D:\B", Some(r"D:\B\x")),                        // case beyond ASCII
            (r"C:\Work", r"E:\Other", r"D:\B", None),                                   // another drive
            (r"C:\Work", "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", r"D:\B", None),    // This PC
            ("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", r"C:\Work", r"D:\B", None),
            (r"C:\Work", r"C:\Work\a", "", None),                                       // a partner with no folder yet
            (r"\\nas\share\v1", r"\\nas\share\v1\docs", r"C:\Local", Some(r"C:\Local\docs")), // a share and a drive
            (r"C:\Work\docs", r"C:\Work", r"\\nas\share\docs", Some(r"\\nas\share")),    // up to a share's root
            (r"C:\Work", r"C:\", r"\\nas\share", None),                                 // nothing above a share
            (r"\\NAS\Share\a", r"\\nas\share\b", r"D:\x\a", Some(r"D:\x\b")),           // same share, any case
            (r"\\nas\one\a", r"\\nas\two\a", r"D:\x", None),                             // another share
            (r"\\?\C:\Work", r"\\?\C:\Work\a", r"D:\B", None),                           // \\?\ paths are no folders here
            (r"\\nas", r"\\nas\share", r"D:\B", None),                                  // a bare server
        ];
        for (from, to, there, want) in cases {
            assert_eq!(lock_target(from, to, there).as_deref(), *want, "{from} → {to} from {there}");
        }
        // the partner's arrival read back from the other side lands where that pane already is: nothing to pass back
        let back = lock_target(r"D:\Backup", r"D:\Backup\src", r"C:\Work").unwrap();
        assert!(lock_same(&back, r"C:\work\SRC\"));
        assert_eq!(lock_note(false, true, 2, 0), "Navigate together: panes 1, 3 linked · Ctrl+Shift+Y unlinks");
        assert_eq!(lock_note(true, false, 0, 1), "함께 이동 풀림: 패널 1, 2");
        assert_eq!(lock_missing_text(true, 1, r"D:\B\Reports"), "함께 이동: 패널 2에는 'Reports' 폴더가 없음");
        assert_eq!(lock_missing_text(false, 0, r"D:\B\Reports\"), "Navigate together: pane 1 has no folder 'Reports'");
    }

    // Quick view's showing pane: the one used before when it's still there, else the next one by number (wrapping).
    #[test]
    fn glance_targets() {
        let all = |_: usize| true;
        assert_eq!(glance_target(Some(3), 0, 4, all), Some(3));
        assert_eq!(glance_target(None, 1, 4, all), Some(2));
        assert_eq!(glance_target(None, 3, 4, all), Some(0)); // the last pane wraps to the first
        assert_eq!(glance_target(Some(5), 1, 4, all), Some(2)); // a Ctrl+` pane the layout left out
        assert_eq!(glance_target(Some(1), 1, 4, all), Some(2)); // nor the pane itself
        assert_eq!(glance_target(Some(2), 0, 4, |k| k != 2 && k != 1), Some(3)); // gone ones skipped
        assert_eq!(glance_target(None, 0, 1, all), None);
        assert_eq!(glance_note(false, true, 0, 1), "Quick view: pane 2 shows the folder picked in pane 1 · Ctrl+Q turns it off");
        assert_eq!(glance_note(true, true, 0, 1), "빠른 보기: 패널 1에서 짚은 폴더를 패널 2가 보여 줌 · Ctrl+Q로 끄기");
        assert_eq!(glance_note(true, false, 2, 0), "빠른 보기 꺼짐: 패널 1");
    }

    // Ctrl+Shift+V's reading of the clipboard: the paths to try, best first; none for what is no path.
    #[test]
    fn clip_path_reads() {
        let var = |v: &str| match v {
            "TEMP" => Some(r"C:\Users\x\AppData\Local\Temp".to_string()),
            "USERPROFILE" => Some(r"C:\Users\x".to_string()),
            _ => None,
        };
        let p = |t: &str| clip_paths(t, var);
        assert_eq!(p(r#""C:\My Docs\a.txt""#), [r"C:\My Docs\a.txt"]);
        assert_eq!(p("  <C:\\a b\\c>  "), [r"C:\a b\c"]);
        assert_eq!(p("'D:\\x'"), [r"D:\x"]);
        assert_eq!(p("file:///C:/My%20Docs/a.txt"), [r"C:\My Docs\a.txt"]);
        assert_eq!(p("FILE:///C:/%EB%AC%B8%EC%84%9C/x.txt#top"), [r"C:\문서\x.txt"]);
        assert_eq!(p("file://server/share/a%25b.txt"), [r"\\server\share\a%b.txt"]);
        assert_eq!(p("file://localhost/C:/x"), [r"C:\x"]);
        assert_eq!(p(r"src\main.rs:120:5"), [r"src\main.rs"]);
        assert_eq!(p(r"C:\proj\a.cs:120"), [r"C:\proj\a.cs"]);
        assert_eq!(p("src/lib.rs:7:3:"), [r"src\lib.rs"]);
        assert_eq!(p("C:/Users/x"), [r"C:\Users\x"]);
        assert_eq!(p(r"%TEMP%\a"), [r"C:\Users\x\AppData\Local\Temp\a"]);
        assert_eq!(p(r"%USERPROFILE%\Desktop\"), [r"C:\Users\x\Desktop\"]);
        assert_eq!(p(r"\\server\share\x"), [r"\\server\share\x"]);
        assert_eq!(p("\r\n\n  C:\\first\\line  \r\nC:\\second\r\n"), [r"C:\first\line"]);
        // the name as it is first, less its closing punctuation only if that isn't there
        assert_eq!(p(r"C:\a\b.txt."), [r"C:\a\b.txt.", r"C:\a\b.txt"]);
        assert_eq!(p("notes.txt"), ["notes.txt"]);
        assert_eq!(p(".."), [".."]);
        assert_eq!((p("C:"), p("c:/")), (vec![r"C:\".to_string()], vec![r"c:\".to_string()]));
        // an unknown variable stays as it is (as ExpandEnvironmentStrings)
        assert_eq!(p(r"%NOPE%\x"), [r"%NOPE%\x"]);
        for no in ["https://example.com/a.txt", "mailto:a@b.c", "Note: see the log", "Is this a path?", "", "  \r\n ", "C:foo", "\\x", "/usr/bin", "<>", "a\tb", "file://"] {
            assert!(p(no).is_empty(), "{no:?} → {:?}", p(no));
        }
    }

    // Ctrl+Shift+V's candidates as full paths, without the disk (none of these is there).
    #[test]
    fn clip_full_paths() {
        let f = |t: &str, cur: Option<&str>| full_paths(&clip_paths(t, |_| None), cur);
        let at = Some(r"C:\Work\app");
        assert_eq!(f("src/main.rs:120:5", at), [r"C:\Work\app\src\main.rs"]);
        assert_eq!(f(r"..\b.txt", at), [r"C:\Work\b.txt"]);
        assert_eq!(f("b.txt", Some(r"\\nas\team")), [r"\\nas\team\b.txt"]);
        assert_eq!(f(r"D:\x\.\a.cs:7", at), [r"D:\x\a.cs"]);
        assert_eq!(f(r"\\nas\team\old\..\견적.xlsx:12", at), [r"\\nas\team\견적.xlsx"]);
        // a shell place has no folder for a relative one
        assert!(f("b.txt", None).is_empty());
        assert_eq!(f(r"\\nas\team", None), [r"\\nas\team"]);
    }

    // A file's place that may be on a NAS that is off is looked at by a worker first (looked), never gone to at once.
    #[test]
    fn file_places_look_first() {
        let body = |file: &str, name: &str| {
            let src = SOURCES.iter().find(|(f, _)| *f == file).expect(file).1;
            let at = src.find(&format!("unsafe fn {name}(")).unwrap_or_else(|| panic!("no {name} in {file}"));
            src[at..].split("\n}").next().unwrap()
        };
        // link_target's own show_in_pane is for an original gone from a local drive
        for (file, name, look, direct) in [("nav.rs", "files_menu", "show_looked(", 0), ("everything.rs", "ev_open", "show_looked(", 0), ("shellx.rs", "link_target", "show_looked(", 1), ("paste.rs", "paste_go", "looked(", 0)] {
            let b = body(file, name);
            assert!(b.contains(look), "{name} doesn't look first");
            assert_eq!(b.matches("show_in_pane(").count(), direct, "{name}");
        }
        assert!(!body("paste.rs", "paste_go").contains("metadata("));
        assert!(body("everything.rs", "show_looked").contains("!looked("));
    }

    // Ctrl+E never runs a file: its edit verb, else text by its first bytes (by its type when online-only, never read).
    #[test]
    fn edit_picks() {
        use EditHow::*;
        let unread = || -> Option<Vec<u8>> { panic!("read") };
        assert_eq!(edit_how(true, false, false, unread), Verb); // .bat, .ps1, a picture: its own "edit"
        assert_eq!(edit_how(true, true, false, unread), Verb);
        assert_eq!(edit_how(false, false, false, || Some(b"[core]\r\n\tbare = false\r\n".to_vec())), Text); // a config without an extension
        assert_eq!(edit_how(false, false, false, || Some(Vec::new())), Text); // a new empty file
        assert_eq!(edit_how(false, false, false, || Some([0xFF, 0xFE, b'a', 0].to_vec())), Text); // UTF-16
        assert_eq!(edit_how(false, false, true, || Some(b"MZ\x90\0\x03\0\0\0".to_vec())), Binary); // an exe, whatever its name
        assert_eq!(edit_how(false, false, false, || Some(b"PK\x03\x04\x14\0\0\0".to_vec())), Binary);
        assert_eq!((edit_how(false, false, true, || None), edit_how(false, false, false, || None)), (Text, Binary)); // locked
        assert_eq!((edit_how(false, true, true, unread), edit_how(false, true, false, unread)), (Text, Online));
    }

    #[test]
    fn edited_notes() {
        assert_eq!(edited_note(false, 3, 3, Some(3), 0), "Opened 3 in an editor");
        assert_eq!(edited_note(true, 3, 3, Some(3), 0), "편집기로 3개를 열었습니다");
        assert_eq!(edited_note(true, 10, 10, Some(14), 0), "편집기로 10/14개만 열었습니다 (한 번에 10개까지)");
        assert_eq!(edited_note(false, 8, 10, Some(14), 2), "Opened 8 of 14 files in an editor (10 at a time) · 2 skipped");
        assert_eq!(edited_note(false, 10, 10, Some(10), 0), "Opened 10 in an editor");
        assert_eq!(edited_note(true, 10, 10, None, 0), "편집기로 10개만 열었습니다 (한 번에 10개까지)");
        assert_eq!(edited_note(true, 1, 2, Some(2), 1), "편집기로 1개를 열었습니다 · 1개 건너뜀");
    }

    // Alt+Shift+Enter: the app menu's rows, the status line, and the limit its refusal names.
    #[test]
    fn open_with_texts() {
        let apps: Vec<String> = (1..=11).map(|n| if n == 2 { "Cut & Paste".into() } else { format!("App {n}") }).collect();
        let rows = open_with_rows(&apps, 1, false);
        let text = |n: usize| rows[n].0.as_str();
        assert_eq!((rows.len(), text(0), text(1), text(8)), (12, "&1  App 1", "&2  Cut && Paste", "&9  App 9"));
        assert_eq!((text(9), text(10), text(11)), ("\u{2007}  App 10", "\u{2007}  App 11", "&0  Choose another app…"));
        assert!(rows.iter().all(|r| r.1));
        // several files: Windows' dialog takes only one
        let many = open_with_rows(&apps[..1], 3, true);
        assert_eq!(many, [("&1  App 1".to_string(), true), ("&0  다른 앱 고르기…".to_string(), false)]);
        assert_eq!(open_with_rows(&[], 1, true), [("&0  다른 앱 고르기…".to_string(), true)]);
        assert_eq!(open_with_note(true, "포토샵", 3), "포토샵(으)로 3개 열기");
        assert_eq!(open_with_note(false, "Paint", 1), "Opening 1 file with Paint");
        assert_eq!(open_with_note(false, "Paint", 3), "Opening 3 files with Paint");
        assert!(fail_text(Fail::OpenWithTooMany, "", false).contains(&format!("(over {OPEN_WITH_MAX})")));
        assert!(fail_text(Fail::OpenWithTooMany, "", true).contains(&format!("({OPEN_WITH_MAX}개 초과)")));
    }

    // The file list / main window are asked only by the arms that need them (a shell view lookup per key otherwise).
    #[test]
    fn key_route_asks_lazily() {
        let calls = Cell::new(0);
        let ask = || {
            calls.set(calls.get() + 1);
            true
        };
        let ctx = KeyCtx { addr: false, filt: false, tabs: true, panes: 9, typed_ago: None, slash: true, list: &ask, in_main: &ask, renaming: &ask };
        for k in ["Ctrl+Tab", "Ctrl+T", "Alt+←", "Ctrl+L", "Ctrl+Shift+F", "F5", "Ctrl+1", "F1"] {
            let (vk, ctrl, shift, alt) = cap_key(k).unwrap();
            key_route(vk, ctrl, shift, alt, &ctx);
        }
        assert_eq!(calls.get(), 0);
        assert_eq!(key_route(VK_F6, false, false, false, &ctx), KeyRoute::FocusRing);
        assert_eq!(calls.get(), 1);
    }
}
