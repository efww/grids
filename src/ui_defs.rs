use crate::*;

pub(crate) const MAXP: usize = 16;
pub(crate) const THIS_PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
// child ids inside a pane
pub(crate) const ID_BACK: i32 = 101;
pub(crate) const ID_FWD: i32 = 102;
pub(crate) const ID_UP: i32 = 103;
pub(crate) const ID_EDIT: i32 = 104;
pub(crate) const ID_OPEN_IN: i32 = 105;
pub(crate) const ID_FILTER: i32 = 106;
pub(crate) const ID_FAV: i32 = 107; // ☆+ / ★: add or remove the pane's folder from favourites
// top toolbar buttons (children of the main window)
pub(crate) const ID_TB_LAYOUT: i32 = 201;
pub(crate) const ID_TB_SAVE: i32 = 202;
pub(crate) const ID_TB_LOAD: i32 = 204;
pub(crate) const ID_TB_THEME: i32 = 205;
pub(crate) const ID_TB_FAV: i32 = 206;
pub(crate) const ID_TB_VIEW: i32 = 203;
pub(crate) const ID_TB_EV: i32 = 207; // orange magnifier: Everything search, shown while Everything runs
pub(crate) const ID_TB_UPDATE: i32 = 208; // blue "Update", shown when a newer release is out
pub(crate) const ID_TB_MORE: i32 = 211; // "…" after the places, shown when a narrow window squeezes some out
pub(crate) const ID_STATUS: i32 = 209; // the status line: an owner-drawn static, so screen readers find it
pub(crate) const ID_STATUS_NOTE: i32 = 210; // the note alone, a polite live region: what screen readers read out by themselves
pub(crate) const ID_DRIVE: i32 = 1500; // + 0..25: drive buttons A: … Z:
pub(crate) const ID_BIN: i32 = 1530; // the Recycle Bin button after the drive buttons
pub(crate) const ID_CLOUD: i32 = 1540; // + 0..MAX_CLOUD: cloud folder buttons (OneDrive, Dropbox …) after the drives
pub(crate) const MAX_CLOUD: usize = 8;
pub(crate) const ID_DEVICE: i32 = 1550; // + 0..MAX_DEVICE: plugged-in phones / cameras (no drive letter), after the drives
pub(crate) const MAX_DEVICE: usize = 4;
pub(crate) const ID_WSL: i32 = 1560; // + 0..MAX_WSL: WSL Linux distributions (Ubuntu …), between the devices and the clouds
pub(crate) const MAX_WSL: usize = 4;
pub(crate) const ID_NET: i32 = 1570; // + 0..MAX_NET: network locations (\\nas\photos …), between the WSL distributions and the clouds
pub(crate) const MAX_NET: usize = 4;
pub(crate) const TIMER_DEVICES: usize = 1550; // on main: a device came or went, looked for once the notices settle
pub(crate) const TIMER_DEVICES_AGAIN: usize = 1551; // on main: and once more a little later (Android's File transfer)
pub(crate) const TIMER_BIN: usize = 1530; // on main: the Recycle Bin is counted again after a short pause
pub(crate) const TIMER_EJECT: usize = 1580; // on main: a held Eject runs once the panes have moved off its drive
pub(crate) const WM_EJECT_GO: u32 = WM_APP + 76; // a removal query for drive wParam (a letter): its panes move off
pub(crate) const WM_EJECT_SYNC: u32 = WM_APP + 77; // a pane moved, or a watched removal ended: eject_watch_sync
pub(crate) const WM_DBL_PRESS: u32 = WM_APP + 79; // from press_hook: a double-click pair on a list, judged by TIMER_DBLUP
pub(crate) const TIMER_DBLUP: usize = 1610; // on main: that pair goes up a folder once the button is let go (dblup_tick)
pub(crate) const TIMER_UNLOCK: usize = 1630; // on main: whether a drive locked by BitLocker has been unlocked yet (unlock_tick)
pub(crate) const TIMER_UNDEL: usize = 1620; // on main: whether what was restored from the Recycle Bin is back yet (undel_tick)
pub(crate) const TIMER_ENV: usize = 1640; // on main: environment variables changed, read once the notices settle (env_sync)
pub(crate) const TIMER_DEL: usize = 1650; // on main: part of what Del deleted is in the Recycle Bin: looked at again (del_look)
pub(crate) const TIMER_MOVED: usize = 1660; // on main: what a drag moved is told once no more comes (moved_tick)
pub(crate) const TIMER_BULK: usize = 1670; // on main: the next part of a big folder is selected by pattern or extension (bulk_tick)
pub(crate) const RECYCLE_BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";
// menu ids
pub(crate) const ID_HIDDEN: usize = 1100;
pub(crate) const ID_KEYS: usize = 1101;
pub(crate) const ID_GATHER: usize = 1102;
pub(crate) const ID_DBLUP: usize = 1103;
pub(crate) const ID_LANG: usize = 1104;
pub(crate) const ID_HELP: usize = 1105;
pub(crate) const ID_WHATS: usize = 1176; // view menu: Shift+F1, the next click explained (window_ui.rs help_pick_start)
pub(crate) const ID_ABOUT: usize = 1106;
pub(crate) const ID_TREE: usize = 1107;
pub(crate) const ID_EXT: usize = 1108;
pub(crate) const ID_HOTKEY: usize = 1109;
pub(crate) const ID_FOLLOW: usize = 1110;
pub(crate) const ID_TABS: usize = 1111;
pub(crate) const ID_KEY_TIPS: usize = 1112; // view menu: shortcut tips on the status line after a mouse action
pub(crate) const ID_TREE_QUICK: usize = 1113; // view menu: Explorer's Quick access (pinned folders) atop the folder tree
pub(crate) const ID_BRING_HERE: usize = 1114; // view menu: called from another virtual desktop, Grids comes to it (window_ui.rs)
pub(crate) const ID_TO_MOUSE: usize = 1115; // view menu: Win+Alt+E brings Grids to the monitor with the mouse (window_ui.rs)
pub(crate) const ID_CTRL_HINTS: usize = 1116; // view menu: Ctrl held alone shows each visible button's shortcut (keyboard.rs)
pub(crate) const ID_NOTES: usize = 1117; // view menu: the status line's recent notes again (status.rs open_note_log)
pub(crate) const ID_SPOT: usize = 1118; // view menu: a folder come back to selects the item last selected there (nav.rs)
pub(crate) const ID_NET_REFRESH: usize = 1119; // view menu: network folders changed elsewhere are read again (nav.rs net_tick)
pub(crate) const ID_STARTMENU: usize = 1128; // view menu: Grids in Start search and the Run box (autostart.rs)
pub(crate) const ID_SENDTO: usize = 1187; // view menu: Grids in Explorer's Send to menu (autostart.rs; 1180–1186 are ID_SPLIT's)
pub(crate) const ID_FAV_QUICK: usize = 1188; // view menu: favourites pinned to Explorer's Quick access too (favourites.rs sync_quick_pins)
pub(crate) const ID_QUEUE: usize = 1167; // view menu: copies to one disk go one at a time (paste.rs; 1164–1166 are ID_TOUCH's)
pub(crate) const ID_COMPACT: usize = 1168; // view menu: thinner gaps between panes and tab strips (geometry.rs geo, tab_strip_h_at)
pub(crate) const ID_BIG: usize = 1236; // view menu: bigger toolbar and pane bar buttons, wider gaps (panes.rs toggle_spacing; 1235 is ID_REPLACE)
pub(crate) const ID_CHECKS: usize = 1237; // view menu: Windows' item check boxes in the file lists (panes.rs toggle_item_checks)
pub(crate) const ID_KIND_INK: usize = 1175; // view menu: file names coloured by kind (panes.rs dark_view_proc, KIND_INK)
pub(crate) const ID_DIM_IDLE: usize = 1189; // view menu: the other panes' file lists dimmed (panes.rs dark_view_proc)
pub(crate) const ID_FIT_NAME: usize = 1243; // view menu: the name column as wide as the pane has room for (nav.rs fit_name_col; 1242 is ID_NO_CAPTURE)
pub(crate) const ID_FULL: usize = 1121; // view menu: full screen, F11 (window_ui.rs toggle_full)
pub(crate) const ID_DLGJUMP: usize = 1140;
pub(crate) const ID_EXPLORER_GRAB: usize = 1173; // view menu: Ctrl+Alt+G in an Explorer window moves it to Grids (dialog_jump.rs)
pub(crate) const ID_ASSOC: usize = 1144; // view menu: session files (.grids) open with Grids (shellx.rs)
pub(crate) const ID_CTXMENU: usize = 1145; // view menu: "Open in Grids" in Explorer's right-click menu
pub(crate) const ID_AUTOSTART: usize = 1146; // view menu: start with Windows, minimized
pub(crate) const ID_DEFOPEN: usize = 1148; // view menu: folders open in Grids instead of Explorer (shellx.rs)
pub(crate) const ID_WINE: usize = 1179; // view menu: Win+E opens Grids (shellx.rs; 1178 is ID_MKLIST)
pub(crate) const ID_EXT_TAB: usize = 1172; // view menu: folders from other apps open in a new tab (sessions_ui.rs ext_open; 1171 is ID_UNDELETE)
pub(crate) const ID_UPDATES: usize = 1150; // view menu: check for updates
pub(crate) const ID_STAR: usize = 1151; // view menu: star on GitHub
pub(crate) const ID_TOUR: usize = 1152; // view menu: the getting started tour again
pub(crate) const ID_VIEW_RESET: usize = 1191; // view menu: the view settings back as on a new install (window_ui.rs reset_view; 1190 is ID_COMPOSE)
pub(crate) const ID_NEWS: usize = 1193; // view menu: this version's release page (window_ui.rs open_news; 1192 is ID_DOCCMP)
pub(crate) const ID_DESK_SAVE: usize = 1216; // view menu: the desktop icons' places saved (desk_icons.rs; 1211–1215 are ID_ORG_PART's)
pub(crate) const ID_DESK_BACK: usize = 1217; // view menu: the desktop icons put back there (desk_icons.rs)
pub(crate) const ID_COLS: usize = 1209; // view menu: which columns the pane's list shows (nav.rs cols_menu; 1208 is ID_COPIES)
pub(crate) const ID_GROUPBY: usize = 1218; // view menu: the pane's list under group titles (nav.rs group_menu; 1217 is ID_DESK_BACK)
pub(crate) const ID_VIEW_ALL: usize = 1241; // view menu: the other panes' view, columns and sort as this one's (nav.rs view_all; 1240 is ID_FIT)
pub(crate) const ID_PRACTICE: usize = 1219; // view menu: a new folder of practice files (practice.rs; 1220 on are ID_WALL's)
pub(crate) const ID_TC_KEYS: usize = 1231; // view menu: F5 copy, F6 move … as in Total Commander (keyboard.rs tc_route; 1230 is ID_FETCH)
pub(crate) const ID_ON_TOP: usize = 1233; // view menu: Grids stays above other apps' windows (window_ui.rs apply_top; 1232 is ID_ORG_MATCH)
pub(crate) const ID_NO_CAPTURE: usize = 1242; // view menu: Grids left out of screen sharing and captures (window_ui.rs set_capture_hidden; 1241 is ID_VIEW_ALL)
pub(crate) const ID_MOVE_APPS: usize = 1234; // view menu: Grids and its settings to the user's apps folder (relocate.rs)
pub(crate) const ID_TRAY: usize = 1153; // view menu: minimize to the notification area (tray.rs)
pub(crate) const HOME: &str = "https://github.com/efww/grids";
pub(crate) const ID_ACCENT: usize = 1400; // + preset index
pub(crate) const ID_ACCENT_PICK: usize = 1410;
pub(crate) const ID_ACCENT_SYS: usize = 1411; // selection colour: follow Windows' accent colour
pub(crate) const ID_TONE: usize = 1412; // + TONE_ITEMS index (1412–1415): the background tone of the light, then the dark theme
pub(crate) const ID_TEXT: usize = 1416; // + TEXT_SIZES index (1416–1419): Grids' own text size (fonts.rs set_text_size)
pub(crate) const TEXT_SIZES: [i32; 4] = [100, 115, 130, 150]; // percent of Windows' size
pub(crate) const EM_SETSEL: u32 = 0xB1;
pub(crate) const EM_GETSEL: u32 = 0xB0;
pub(crate) const EM_SCROLLCARET: u32 = 0xB7;
pub(crate) const EN_CHANGE: u32 = 0x0300;
pub(crate) const TIMER_STATUS: usize = 1;
pub(crate) const TIMER_FILTER: usize = 2;
pub(crate) const TIMER_REVEAL: usize = 3;
pub(crate) const TIMER_SETTLE: usize = 4; // on a pane: narrow column widths going back on after a folder change
pub(crate) const TIMER_SPIN: usize = 6; // on a pane: next frame of the F5 spin
pub(crate) const TIMER_FOCUS: usize = 5; // after a click brought Grids back: that click is handled, focus still nowhere?
pub(crate) const TIMER_LOAD: usize = 8; // on a pane: a slow folder's bar shows, then its next frame
pub(crate) const TIMER_SPOT: usize = 11; // on a pane: back in a folder, its last selected item is selected once listed
pub(crate) const TIMER_FIRST: usize = 12; // on a pane: ↓ in the filter, its first match is selected once the list is read again
pub(crate) const TIMER_TREE_SYNC: usize = 7; // on main: the folder tree follows the active pane's folder, once moves pause
pub(crate) const TIMER_PANE_LOAD: usize = 9; // on main: the next new pane waiting its turn opens its first folder
pub(crate) const TIMER_PANE_FX: usize = 1170; // on main: next frame of the ring gliding to a zoomed / swapped pane
// tree-view messages (the sidebar's SysTreeView32)
pub(crate) const TVM_GETNEXTITEM: u32 = 0x110A;
pub(crate) const TVM_ENSUREVISIBLE: u32 = 0x1114;
pub(crate) const TVM_GETITEMRECT: u32 = 0x1104;
pub(crate) const TVM_GETINDENT: u32 = 0x1106;
pub(crate) const TVGN_CARET: usize = 9;
pub(crate) const TVGN_PARENT: usize = 3;
pub(crate) const TVM_SETBKCOLOR: u32 = 0x111D;
pub(crate) const TVM_GETTOOLTIPS: u32 = 0x1119;
pub(crate) const TVM_SETITEMHEIGHT: u32 = 0x111B;
pub(crate) const TVM_GETITEMHEIGHT: u32 = 0x111C;
// list-view messages (the Explorer list inside each pane)
pub(crate) const LVM_GETBKCOLOR: u32 = 0x1000;
pub(crate) const LVM_SETBKCOLOR: u32 = 0x1001;
pub(crate) const LVM_GETHEADER: u32 = 0x101F;
pub(crate) const LVM_ISGROUPVIEWENABLED: u32 = 0x10AF;
pub(crate) const LVM_GETTOOLTIPS: u32 = 0x104E;
pub(crate) const LVM_GETCOLUMNORDERARRAY: u32 = 0x103B;
pub(crate) const LVM_SETEXTENDEDLISTVIEWSTYLE: u32 = 0x1036;
pub(crate) const LVM_GETEXTENDEDLISTVIEWSTYLE: u32 = 0x1037;
pub(crate) const LVS_EX_AUTOSIZECOLUMNS: usize = 0x1000_0000;
pub(crate) const LVS_EX_COLUMNSNAPPOINTS: usize = 0x4000_0000;
pub(crate) const HDM_GETITEMCOUNT: u32 = 0x1200;
pub(crate) const LVM_SETTEXTCOLOR: u32 = 0x1024;
pub(crate) const LVM_SETTEXTBKCOLOR: u32 = 0x1026;
pub(crate) const LVM_SETSELECTEDCOLUMN: u32 = 0x108C;
pub(crate) const LVM_GETSELECTEDCOLUMN: u32 = 0x10AE;
pub(crate) const TVM_SETTEXTCOLOR: u32 = 0x111E;
pub(crate) const COPY_ID: usize = 0x4752_4944; // "GRID": WM_COPYDATA from a second instance
// Move without copying old pixels: copied bits are what left ghost borders/buttons while resizing.
pub(crate) const MOVE: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(SWP_NOZORDER.0 | SWP_NOACTIVATE.0 | SWP_NOCOPYBITS.0);

// Themes, 0xRRGGBB. Light: an ivory frame around white plates; dark: charcoal. Each theme has its own
// selection colours (same names, tuned to the ground): pastels on light, muted mid tones on dark.
#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub(crate) bg: u32,   // frame: window, toolbar, gaps, status line
    pub(crate) card: u32, // plates and lists
    pub(crate) line: u32,
    pub(crate) pill: u32, // fields
    pub(crate) text: u32,
    pub(crate) sub: u32,
    pub(crate) warn: u32, // a drive 90% or more full: its status line bar, on line
    pub(crate) accents: [(&'static str, u32); 6],
}

pub(crate) const LIGHT: Palette = Palette {
    bg: 0xF3F1EC,
    card: 0xFFFFFF,
    line: 0xE4E0D8,
    pill: 0xF4F2EE,
    text: 0x2A2825,
    sub: 0x6B665F,
    warn: 0xC42B1C,
    accents: [("하늘", 0x8DB5E8), ("그레이", 0xC5C5C5), ("라벤더", 0xA99BE0), ("세이지", 0x8CC5A8), ("피치", 0xEFAE92), ("로즈", 0xE7A1B5)],
};

pub(crate) const DARK: Palette = Palette {
    bg: 0x1C1D20,
    card: 0x26282C,
    line: 0x36393E,
    pill: 0x303338,
    text: 0xE6E8EB,
    sub: 0x9AA0A8,
    warn: 0xFF6B6B,
    accents: [("하늘", 0x4C6FA8), ("그레이", 0x4B4B4B), ("라벤더", 0x6A5AA8), ("세이지", 0x3E8676), ("피치", 0xA8624A), ("로즈", 0xA65A78)],
};

// The other background tone of each theme (View > Background tone of the theme). Warning and selection colours are the
// theme's own, so saved colours, ticks and pane labels stay the same.
pub(crate) const LIGHT_GRAY: Palette = Palette {
    bg: 0xF3F3F3,
    card: 0xFFFFFF, // the light list and tree keep Windows' white whatever this is
    line: 0xE1E1E1,
    pill: 0xF3F3F3,
    text: 0x262626,
    sub: 0x626262,
    ..LIGHT
};

pub(crate) const DARK_BLACK: Palette = Palette {
    bg: 0x000000,
    card: 0x191A1C, // about Windows 11's own dark list, which can't be recoloured: header and list read as one plate
    line: 0x2A2C30,
    pill: 0x25272B,
    ..DARK
};

// Every palette with its theme's name and whether it is a dark one, for the contrast tests.
#[cfg(test)]
pub(crate) const THEMES: [(&str, &Palette, bool); 4] =
    [("light", &LIGHT, false), ("dark", &DARK, true), ("light gray", &LIGHT_GRAY, false), ("dark black", &DARK_BLACK, true)];

pub(crate) static TONE_ON: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2]; // copies of Session::tone_light, tone_dark for theme_pal
pub(crate) static DARK_ON: AtomicBool = AtomicBool::new(false);
pub(crate) static KO: AtomicBool = AtomicBool::new(false);
pub(crate) static TABS_ON: AtomicBool = AtomicBool::new(true); // copy of Session::tabs_on for pane_geo
pub(crate) static DENSE_ON: AtomicBool = AtomicBool::new(false); // copy of Session::compact for pane_geo (the tab strip)
pub(crate) static BIG_ON: AtomicBool = AtomicBool::new(false); // copy of Session::big_buttons for pane_geo and bar_grow_now
pub(crate) static KIND_ON: AtomicBool = AtomicBool::new(true); // copy of Session::kind_ink for the list's custom draw
pub(crate) static DIM_ON: AtomicBool = AtomicBool::new(false); // copy of Session::dim_idle, the same
pub(crate) static FIT_ON: AtomicBool = AtomicBool::new(false); // copy of Session::fit_name for the lists' columns
// px the UI font is taller than Windows' default at this DPI (Settings > Accessibility > Text size, View > Text size): the toolbar,
// pane bar, tab strip and status line grow by it so bigger text still fits. 0 at the default size. Set by apply_font.
pub(crate) static TEXT_GROW: AtomicI32 = AtomicI32::new(0);

/// UI text: English unless Korean is picked in the view menu (the Explorer parts follow Windows).
pub(crate) fn tr(en: &'static str, ko: &'static str) -> &'static str {
    if KO.load(Ordering::Relaxed) {
        ko
    } else {
        en
    }
}

/// A new install starts in Korean when Windows' display language is Korean (any region): primary
/// language id LANG_KOREAN (0x12) in the low 10 bits of GetUserDefaultUILanguage's LANGID.
pub(crate) fn ui_lang_is_ko(langid: u16) -> bool {
    langid & 0x3ff == 0x12
}

pub(crate) const ACCENT_EN: [&str; 6] = ["Sky", "Gray", "Lavender", "Sage", "Peach", "Rose"];

// The colours Grids paints with now: Windows' own under high contrast, else the light or dark theme.
pub(crate) fn pal() -> Palette {
    match hc_colors() {
        Some(c) => hc_palette(&c),
        None => *theme_pal(DARK_ON.load(Ordering::Relaxed)),
    }
}

// The saved theme's palette, whatever is on screen: selection colour presets, menu ticks, colour labels.
pub(crate) fn theme_pal(dark: bool) -> &'static Palette {
    match (dark, TONE_ON[dark as usize].load(Ordering::Relaxed)) {
        (false, false) => &LIGHT,
        (false, true) => &LIGHT_GRAY,
        (true, false) => &DARK,
        (true, true) => &DARK_BLACK,
    }
}

// Windows high contrast (Settings > Accessibility > Contrast themes): Grids' own chrome takes the theme's
// system colours, in pairs, instead of its palette. Saved settings (dark, accent) are left alone.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct SysColors {
    pub(crate) face: u32, // COLOR_BTNFACE and the text on it, COLOR_BTNTEXT
    pub(crate) face_text: u32,
    pub(crate) window: u32, // COLOR_WINDOW / COLOR_WINDOWTEXT
    pub(crate) window_text: u32,
    pub(crate) gray: u32, // COLOR_GRAYTEXT
    pub(crate) hl: u32,   // COLOR_HIGHLIGHT / COLOR_HIGHLIGHTTEXT
    pub(crate) hl_text: u32,
}

pub(crate) static HC_ON: AtomicBool = AtomicBool::new(false);
// The SysColors fields in order, 0xRRGGBB; read only while HC_ON. The UI thread writes them.
static HC_SYS: [AtomicU32; 7] = [const { AtomicU32::new(0) }; 7];

pub(crate) fn hc_colors() -> Option<SysColors> {
    if !HC_ON.load(Ordering::Relaxed) {
        return None;
    }
    let v = |k: usize| HC_SYS[k].load(Ordering::Relaxed);
    Some(SysColors { face: v(0), face_text: v(1), window: v(2), window_text: v(3), gray: v(4), hl: v(5), hl_text: v(6) })
}

// Reads high contrast and its colours again; true when either changed (switched on or off, or another
// contrast theme picked while on).
pub(crate) unsafe fn refresh_hc() -> bool {
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    let mut hc = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    let got = SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, Some(&mut hc as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    let on = got.is_ok() && hc.dwFlags.0 & HCF_HIGHCONTRASTON.0 != 0;
    // GetSysColor is BGR; swapping red and blue (cref) gives 0xRRGGBB
    let sys = |i: SYS_COLOR_INDEX| crate::draw::cref(GetSysColor(i)).0;
    let now = [COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT].map(sys);
    let mut changed = on != HC_ON.load(Ordering::Relaxed);
    for (slot, c) in HC_SYS.iter().zip(now) {
        // also while off: colours can land after the switch-off notice, and the list keeps them until recoloured
        changed |= slot.swap(c, Ordering::Relaxed) != c;
    }
    HC_ON.store(on, Ordering::Relaxed);
    changed
}

// The palette for a contrast theme. One `text` is painted on frame, plates and fields alike, so the frame
// takes the button face only where its text is that same ink and reads; grey text only where it reads.
pub(crate) fn hc_palette(c: &SysColors) -> Palette {
    let (card, text) = (c.window, c.window_text);
    let bg = if c.face_text == text && contrast(text, c.face) >= 4.5 { c.face } else { card };
    let sub = if contrast(c.gray, bg).min(contrast(c.gray, card)) >= 4.5 { c.gray } else { text };
    // the bar's track is the text colour here, so a full drive shows in the highlight (bar_fill then keeps
    // the usual fill off the highlight, which is also the selection colour)
    Palette { bg, card, line: text, pill: card, text, sub, warn: c.hl, accents: LIGHT.accents.map(|(n, _)| (n, c.hl)) }
}

// WCAG 2 contrast ratio of two 0xRRGGBB colours.
pub(crate) fn contrast(a: u32, b: u32) -> f64 {
    let (x, y) = (rel_lum(a), rel_lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

// WCAG 2 relative luminance 0..1 of an 0xRRGGBB colour.
pub(crate) fn rel_lum(c: u32) -> f64 {
    let lin = |v: u32| {
        let s = v as f64 / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c >> 16 & 0xFF) + 0.7152 * lin(c >> 8 & 0xFF) + 0.0722 * lin(c & 0xFF)
}

// Windows' accent colour (Settings > Personalization > Colors) as Grids shows it, light theme then dark;
// NO_SYS until read, or where Windows gives none (black is a colour, so not 0).
pub(crate) const NO_SYS: u32 = u32::MAX;
static SYS_ACCENT: [AtomicU32; 2] = [const { AtomicU32::new(NO_SYS) }; 2];

pub(crate) fn sys_accent(dark: bool) -> Option<u32> {
    Some(SYS_ACCENT[dark as usize].load(Ordering::Relaxed)).filter(|&c| c != NO_SYS)
}

// Of Windows' shades of its accent, the one for a theme: among those whose text (on_color) reads at 4.5:1,
// the nearest in lightness to the theme's Sky preset, so it sits with the pastel / muted presets. When none
// reads, the most legible one.
pub(crate) fn sys_accent_shade(shades: &[u32], dark: bool) -> Option<u32> {
    let target = rel_lum(theme_pal(dark).accents[0].1);
    let legibility = |c: u32| contrast(plain_on_color(c), c);
    let near = shades.iter().copied().filter(|&c| legibility(c) >= 4.5).min_by(|&a, &b| (rel_lum(a) - target).abs().total_cmp(&(rel_lum(b) - target).abs()));
    near.or_else(|| shades.iter().copied().max_by(|&a, &b| legibility(a).total_cmp(&legibility(b))))
}

// HKCU\...\Explorer\Accent\AccentPalette: 8 colours of 4 bytes R, G, B, A, lightest first. The 8th is a
// colour of another hue (for alerts), so only the first 7. Anything but 32 bytes: not this format.
pub(crate) fn accent_palette(bytes: &[u8]) -> Option<Vec<u32>> {
    (bytes.len() == 32).then(|| bytes.chunks(4).take(7).map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect())
}

// One colour (DWM's colorization, where the palette is missing) spread into lighter and darker shades.
pub(crate) fn shades_of(c: u32) -> Vec<u32> {
    let mut v: Vec<u32> = [0.6, 0.4, 0.2].map(|t| blend(c, 0xFFFFFF, t)).into();
    v.push(c);
    v.extend([0.2, 0.4, 0.6].map(|t| blend(c, 0, t)));
    v
}

// Reads Windows' accent colour again; true when the shade for either theme changed (the setting broadcast
// comes in bursts, so only a real change repaints).
pub(crate) unsafe fn refresh_sys_accent() -> bool {
    use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY};
    let (mut buf, mut n) = ([0u8; 64], 64u32);
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent");
    let got = RegGetValueW(HKEY_CURRENT_USER, key, w!("AccentPalette"), RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as _), Some(&mut n)).is_ok();
    let palette = buf.get(..n as usize).filter(|_| got).and_then(accent_palette);
    let shades = palette.or_else(|| {
        let (mut c, mut opaque) = (0u32, BOOL(0));
        // 0xAARRGGBB: already red, green, blue in order (not a COLORREF)
        DwmGetColorizationColor(&mut c, &mut opaque).ok().map(|_| shades_of(c & 0xFFFFFF))
    });
    let mut changed = false;
    for (dark, slot) in [false, true].into_iter().zip(&SYS_ACCENT) {
        let c = shades.as_deref().and_then(|s| sys_accent_shade(s, dark)).unwrap_or(NO_SYS);
        changed |= slot.swap(c, Ordering::Relaxed) != c;
    }
    changed
}

// Status line note (and theme button tooltip) while a theme or colour pick only changes the saved setting.
pub(crate) fn hc_text() -> &'static str {
    tr("High contrast is on — Windows colours are used", "고대비 테마 사용 중 — Windows 색을 씁니다")
}

pub(crate) const INK: u32 = 0x2A2825; // dark text on light selection colours
pub(crate) const GREEN: u32 = 0x1FA463; // unsaved layout changes
pub(crate) fn blend(a: u32, b: u32, t: f32) -> u32 {
    let ch = |sh: u32| {
        let (x, y) = ((a >> sh & 0xFF) as f32, (b >> sh & 0xFF) as f32);
        ((x + (y - x) * t).round() as u32) << sh
    };
    ch(16) | ch(8) | ch(0)
}

// Lightness 0..255 of an 0xRRGGBB colour (Rec. 709 weights on the stored values).
fn luma(c: u32) -> f32 {
    0.2126 * (c >> 16 & 0xFF) as f32 + 0.7152 * (c >> 8 & 0xFF) as f32 + 0.0722 * (c & 0xFF) as f32
}

// The selection colour while another app has the keyboard: its hue drained to a grey of the same lightness,
// then 30% toward the plate, so the active pane still shows but no longer looks typed into (also for Gray).
pub(crate) fn quiet_accent(accent: u32, card: u32) -> u32 {
    let grey = luma(accent).round() as u32 * 0x010101;
    blend(blend(accent, grey, 0.75), card, 0.3)
}

// A selected file in the list that has the keyboard: the selection colour mixed into the plate (light 40 %,
// dark 55 %), less where the text would read under 4.5:1 on it (a deep Windows accent).
pub(crate) fn sel_tint(accent: u32, card: u32, text: u32, dark: bool) -> u32 {
    blend(card, accent, sel_mix(accent, card, text, dark))
}

// The chip under the letters a finder's row matched (Ctrl+P, Everything, Alt+F7): sel_tint on the plate; on the
// picked row the selection colour moved away from its text, so the letters read better there, never worse.
pub(crate) fn match_chip(accent: u32, card: u32, text: u32, dark: bool, sel: bool) -> u32 {
    if !sel {
        return sel_tint(accent, card, text, dark);
    }
    blend(accent, if on_color(accent) == INK { 0xFFFFFF } else { 0 }, 0.4)
}

// The chip under the letters of a name that go or come (batch rename's preview): `hue` mixed into the row's ground
// as sel_tint does. Where that hardly leaves the ground (a gray on a selected row), the colour of an outline too.
pub(crate) fn diff_chip(hue: u32, ground: u32, text: u32, dark: bool) -> (u32, Option<u32>) {
    let chip = sel_tint(hue, ground, text, dark);
    let apart = [16, 8, 0].iter().any(|sh| (chip >> sh & 0xFF).abs_diff(ground >> sh & 0xFF) >= 16);
    (chip, (!apart).then(|| blend(ground, text, 0.5)))
}

fn sel_mix(accent: u32, card: u32, text: u32, dark: bool) -> f32 {
    let mut t: f32 = if dark { 0.55 } else { 0.4 };
    while t > 0.0 && contrast(text, blend(card, accent, t)) < 4.5 {
        t -= 0.05;
    }
    t.max(0.0)
}

// The selection colour as words or an icon on `ground` (links, card numbers): mixed toward the text colour only
// until it reads at 4.5:1. High contrast never mixes: the highlight where it reads, else the text colour.
pub(crate) fn accent_ink(accent: u32, ground: u32, text: u32) -> u32 {
    let steps = if hc_colors().is_some() { 1 } else { 20 };
    (0..steps).map(|k| blend(accent, text, k as f32 * 0.05)).find(|&c| contrast(c, ground) >= 4.5).unwrap_or(text)
}

// Secondary words on a picked row (the selection colour): its ink 30 % toward the row, less where that would read
// under 4.5:1, down to the ink itself. High contrast never mixes.
pub(crate) fn picked_sub(accent: u32) -> u32 {
    let ink = on_color(accent);
    let steps = if hc_colors().is_some() { 0 } else { 6 };
    (1..=steps).rev().map(|k| blend(ink, accent, k as f32 * 0.05)).find(|&c| contrast(c, accent) >= 4.5).unwrap_or(ink)
}

// An unselected file under the mouse, in any pane's list: 40 % of sel_tint's mix, so always paler than a
// selection; paler still where the text or a kind's name colour (KIND_INK) would read under 4.5:1 on it.
pub(crate) fn hover_tint(accent: u32, card: u32, text: u32, dark: bool) -> u32 {
    let inks = KIND_INK[dark as usize];
    let reads = |c: u32| contrast(text, c) >= 4.5 && inks.iter().all(|&k| contrast(k, c) >= 4.5);
    let mut t = sel_mix(accent, card, text, dark) * 0.4;
    while t > 0.0 && !reads(blend(card, accent, t)) {
        t -= 0.02;
    }
    blend(card, accent, t.max(0.0))
}

// A selected file under the mouse in the list that has the keyboard: sel_tint 6 % toward the text, or where
// that would read under 4.5:1 (sel_tint already paled to the limit), 30 % back toward the plate instead.
pub(crate) fn sel_hot_tint(accent: u32, card: u32, text: u32, dark: bool) -> u32 {
    let t = sel_tint(accent, card, text, dark);
    let hot = blend(t, text, 0.06);
    if contrast(text, hot) >= 4.5 {
        hot
    } else {
        blend(t, card, 0.3)
    }
}

// The selection colour on screen (accent_now) as last painted, for the file lists: they paint while Grids
// may hold App, so they read it here instead of borrowing. NO_SYS until the first paint_accent.
static SEL_ACCENT: AtomicU32 = AtomicU32::new(NO_SYS);

pub(crate) fn set_sel_accent(c: u32) {
    SEL_ACCENT.store(c, Ordering::Relaxed);
}

pub(crate) fn sel_accent() -> Option<u32> {
    Some(SEL_ACCENT.load(Ordering::Relaxed)).filter(|&c| c != NO_SYS)
}

// Text/icons on a coloured fill: near-black on light colours, white on dark ones (black accent -> white text).
// Under high contrast the highlight takes the theme's own highlight text.
pub(crate) fn on_color(bg: u32) -> u32 {
    if let Some(c) = hc_colors().filter(|c| c.hl == bg) {
        return c.hl_text;
    }
    plain_on_color(bg)
}

fn plain_on_color(bg: u32) -> u32 {
    if luma(bg) > 160.0 {
        INK
    } else {
        0xFFFFFF
    }
}
// Icon code points, the same in Segoe Fluent Icons (used on Windows 11) and Segoe MDL2 Assets (fallback); see fonts.rs
pub(crate) const ICON_SEARCH: &str = "\u{E721}";
pub(crate) const ICON_FILTER: &str = "\u{E71C}";
pub(crate) const ICON_CLOSE: &str = "\u{E711}";
pub(crate) const ICON_WARN: &str = "\u{E7BA}"; // a failure note's chip (MDL2 and Fluent alike)
pub(crate) const ICON_PREV: &str = "\u{E76B}";
pub(crate) const ICON_NEXT: &str = "\u{E76C}";
pub(crate) const ICON_LINK: &str = "\u{E71B}"; // two panes navigating together, by their numbers
pub(crate) const ICON_EYE: &str = "\u{E7B3}"; // RedEye: a quick view's two panes, by their numbers
pub(crate) const ICON_SPEAK: &str = "\u{E767}"; // Volume: the preview's text read aloud
pub(crate) const ICON_STOP: &str = "\u{E71A}";
pub(crate) const ICON_CHECK: &str = "\u{E73E}"; // CheckMark: a pane's selected count chip, a ticked row

// The ⇄ menu's row icons (nav.rs menu_glyph): all from the E7xx–E8xx set the first Windows 10 MDL2 already had
pub(crate) const MI_AGAIN: &str = "\u{E8EE}"; // RepeatAll
pub(crate) const MI_SWAP: &str = "\u{E8AB}"; // Switch, as the ⇄ button
pub(crate) const MI_DIFF: &str = "\u{E762}"; // MultiSelect
pub(crate) const MI_COPY: &str = "\u{E8C8}"; // Copy
pub(crate) const MI_MOVE: &str = "\u{E8DE}"; // MoveToFolder
pub(crate) const MI_INUSE: &str = "\u{E72E}"; // Lock
pub(crate) const MI_UNBLOCK: &str = "\u{E785}"; // Unlock
pub(crate) const MI_UNPACK: &str = "\u{E7B8}"; // Package
pub(crate) const MI_SKEL: &str = "\u{E8B7}"; // Folder
pub(crate) const MI_NEWER: &str = "\u{E895}"; // Sync
pub(crate) const MI_KEEP: &str = "\u{E8D5}"; // FolderFill: with what is in it, unlike MI_SKEL's
pub(crate) const MI_HASH: &str = "\u{E73E}"; // CheckMark
pub(crate) const MI_ORG: &str = "\u{E8CB}"; // Sort
pub(crate) const MI_PHOTO: &str = "\u{E8B9}"; // Picture
pub(crate) const MI_RECODE: &str = "\u{E8C1}"; // Characters
pub(crate) const MI_TOUCH: &str = "\u{E787}"; // Calendar
pub(crate) const MI_PRINT: &str = "\u{E749}"; // Print
pub(crate) const MI_GROUP: &str = "\u{E8F4}"; // NewFolder
pub(crate) const MI_UNGROUP: &str = "\u{E74A}"; // Up: out into the folder above
pub(crate) const MI_STAMP: &str = "\u{E823}"; // Recent
pub(crate) const MI_LOGIN: &str = "\u{E7E8}"; // PowerButton
pub(crate) const MI_EMPTY: &str = "\u{E74D}"; // Delete
pub(crate) const MI_JUNK: &str = "\u{E75C}"; // EraseTool
pub(crate) const MI_COMPOSE: &str = "\u{E8AC}"; // Rename
pub(crate) const MI_UNDELETE: &str = "\u{E7A7}"; // Undo
pub(crate) const MI_UNSYNCED: &str = "\u{E753}"; // Cloud
pub(crate) const MI_CONFLICTS: &str = "\u{E8F0}"; // Directions: one road, two ways
pub(crate) const MI_FETCH: &str = "\u{E896}"; // Download
pub(crate) const MI_FREEUP: &str = "\u{EBD3}"; // CloudDownload: comes down again when opened
pub(crate) const MI_DUPES: &str = "\u{E7C4}"; // TaskView: two alike
pub(crate) const MI_USAGE: &str = "\u{E81E}"; // MapLayers
pub(crate) const MI_LIST: &str = "\u{E8FD}"; // BulletedList
pub(crate) const MI_CLIPADD: &str = "\u{E77F}"; // Paste
pub(crate) const MI_RESTORE: &str = "\u{E81C}"; // History
pub(crate) const MI_CLIPSEL: &str = "\u{E8B3}"; // SelectAll
pub(crate) const MI_EXPLORER: &str = "\u{E838}"; // FolderOpen
pub(crate) const MI_WT: &str = "\u{E756}"; // CommandPrompt
pub(crate) const MI_SHORTCUT: &str = "\u{E8AD}"; // Go
pub(crate) const MI_WINMERGE: &str = "\u{E89A}"; // TwoPage
pub(crate) const MI_SPLIT: &str = "\u{E8C6}"; // Cut

pub(crate) fn glyph(id: i32) -> &'static str {
    match id {
        ID_BACK => "\u{E72B}",
        ID_FWD => "\u{E72A}",
        ID_UP => "\u{E74A}",
        ID_OPEN_IN => "\u{E8AB}",
        ID_TB_LAYOUT => "\u{E8A9}",
        ID_TB_SAVE => "\u{E74E}",
        ID_TB_LOAD => "\u{E838}",
        ID_TB_FAV => "\u{E734}",
        ID_TB_EV => ICON_SEARCH,
        ID_TB_MORE => "\u{E712}", // More
        ID_BIN => "\u{E74D}", // a bin, only when the shell's own icon isn't there
        ID_CLOUD => "\u{E753}", // a cloud, only when neither its own nor the folder icon is there
        ID_DEVICE => "\u{E8EA}", // a phone, only when the device's own icon isn't there
        ID_WSL => "\u{E756}",    // a command prompt, only when Explorer's Linux icon isn't there
        ID_NET => "\u{E8CE}",    // a network drive, only when the shell's own icon isn't there
        ID_TB_THEME if DARK_ON.load(Ordering::Relaxed) => "\u{E706}", // sun: back to light
        ID_TB_THEME => "\u{E708}",                                     // moon: go dark
        _ => "\u{E890}",
    }
}

// Filter icon / Alt+↓ menu: (English, Korean, filter spec). No spaces, so filter_spec keeps them as they are.
pub(crate) const FILE_KINDS: [(&str, &str, &str); 6] = [
    ("Pictures", "사진", "*.jpg;*.jpeg;*.png;*.gif;*.bmp;*.webp;*.heic;*.tif;*.tiff;*.svg;*.ico"),
    ("Videos", "동영상", "*.mp4;*.mkv;*.avi;*.mov;*.wmv;*.webm;*.m4v"),
    ("Music", "음악", "*.mp3;*.flac;*.wav;*.m4a;*.aac;*.ogg;*.wma"),
    ("Documents", "문서", "*.pdf;*.doc;*.docx;*.xls;*.xlsx;*.ppt;*.pptx;*.hwp;*.hwpx;*.txt;*.md;*.csv;*.rtf;*.odt"),
    ("Archives", "압축", "*.zip;*.7z;*.rar;*.tar;*.gz;*.iso"),
    ("Programs", "프로그램", "*.exe;*.msi;*.bat;*.cmd;*.ps1"),
];

// A file name's colour by its kind (FILE_KINDS order: teal, purple, pink, blue, orange, green), light theme
// then dark. Toned down near the body text so a list doesn't turn loud; each reads at 4.5:1 or better on its
// list (kind_ink_reads).
pub(crate) const KIND_INK: [[u32; 6]; 2] = [
    [0x087070, 0x784098, 0xB03068, 0x3060B0, 0xA05000, 0x307030],
    [0x70C8C0, 0xC0A0E8, 0xE890B8, 0x90B8F0, 0xE8A060, 0x90C890],
];

pub(crate) const KEYS_EN: &str = "# Panes and layout\n\
Ctrl+Tab / Ctrl+Shift+Tab\tNext / previous pane\n\
Ctrl+1 … Ctrl+9\tGo to pane 1–9 (the number at the left of each pane header; hidden in very narrow panes)\n\
Ctrl+`\tBack to the pane you used before (the key left of 1); again, back here: two panes, one key (10–16 too)\n\
Ctrl+P\tGo to an open folder: type part of its name or path (Korean initial consonants also match), ↑/↓ choose, Enter goes to that pane (10–16 too) or another pane's tab, Esc closes\n\
Alt+Shift+← / → / ↑ / ↓\tPane to the left / right / above / below\n\
Ctrl+Alt+Shift+← / → / ↑ / ↓\tSwap the active pane with the one to the left / right / above / below (folder, history and selection stay; also in the ⇄ menu)\n\
Ctrl+Alt+← / → / ↑ / ↓\tMove the active pane's splitter that way (hold to keep going; the panes follow on release)\n\
Ctrl+Alt+Enter\tMake the active pane wide and tall with the others still in view; again: all panes even; once more: the sizes they had (from the file list)\n\
Alt+Shift+-\tSplit the active pane down: a new pane under it opens the same folder and takes the focus (up to 4 in a column)\n\
Alt+Shift+=\tSplit the active pane right: a new column after it opens the same folder and takes the focus (up to 4 columns)\n\
Ctrl+Shift+W\tClose the active pane: the pane next to it (above or left first) takes its room and the focus; the others keep their place and size (Ctrl+Shift+T brings it back)\n\
Ctrl+Shift+M\tMaximize / restore the active pane (or double-click its header); while maximized, a pane key (Ctrl+Tab, Ctrl+1 … 9, Ctrl+`, Alt+Shift+arrows, Ctrl+P) shows that pane maximized\n\
F11\tFull screen: Grids fills its monitor with no title bar, border or taskbar; F11 again goes back to the size and place it had (maximized if it was)\n\
Ctrl+Shift+E\tHide / show the folder tree (its width is kept)\n\
Ctrl+Shift+Y\tNavigate together: link the active pane with another one, so going into a subfolder, up or to the next folder in one takes the other to the same place relative to its own folder (a link mark shows under both numbers); again unlinks. With more than one other pane, pick it by its number (also G in the ⇄ menu)\n\
Ctrl+Q\tQuick view from the file list: the folder you move to with ↑ / ↓ shows in another pane (the one used before, else the next) without going in (an eye mark under both numbers); folders on local disks only. Again turns it off and puts that pane back\n\
F6 / Shift+F6\tMove between file list, address bar, filter, folder tree and the top toolbar (on the toolbar: ←/→ pick a button (its name and keys show under it), Enter press, Shift+F10 drive / Recycle Bin menu, Esc back to the list)\n\
# Going to folders\n\
Alt+← / Alt+→\tBack / forward\n\
Alt+↑\tParent folder\n\
Ctrl+\\\tFolders above this one as a menu under the address bar: 1 … 9 goes that many levels up at once, \\ to the top of the drive or share, 0 to This PC; the folder you came up from is selected there. With tabs on, Ctrl+click opens one in a new tab behind this one, Ctrl+Shift+click in a new tab and goes there\n\
Ctrl+Shift+G\tGo to a subfolder any number of levels down: type part of its name (Korean initial consonants also match; words from the folders above it narrow the list), ↑/↓ choose, Enter opens it in this pane, with tabs on Ctrl+Enter in a new tab behind this one, F5 copies / F6 moves the files selected in the pane into it (the pane stays in its folder), Esc closes\n\
Alt+PgDn / Alt+PgUp\tNext / previous folder in the same parent folder (Explorer's order; the status line shows which one, e.g. Folder 4/12)\n\
Alt+↓\tRecent folders (all panes, newest first; right-click ← / → too); with tabs on, Ctrl+click one to open it in a new tab behind this one, Ctrl+Shift+click to go there (the address bar's › folder lists too)\n\
Ctrl+G\tGo to a Windows folder in the active pane: Home, Desktop, Documents, Downloads, Pictures, Music, Videos, This PC, Recycle Bin, Temporary folder, AppData, or Documents open in other apps: documents open right now, shown selected in their folder (only from apps that register them with Windows, such as Word, Excel and PowerPoint; one in Protected View only after Enable Editing; if Grids runs as administrator, not those of apps that don't, and the other way round), or Recent files: files other apps opened lately, shown selected in their folder, or New downloads and screenshots: the newest files in the Downloads and Screenshots folders, or Running apps: the install folder of an app open on the taskbar, its program file selected, or Windows folders: Startup, All users' startup, Start menu programs, All users' Start menu, Send to, Local AppData, ProgramData, Program Files, Windows (then its underlined letter, e.g. L for Downloads, E for Documents open in other apps, F for Recent files, N for New downloads and screenshots, S for Running apps, W and then a digit 1–9 for Windows folders; not Ctrl+Alt+G, the file dialog jump)\n\
Alt+F1\tDrives and places of the top toolbar as a menu under the active pane's address bar: a drive (its kind and free space), phones, WSL, network locations, clouds, Recycle Bin; then a drive's letter, a place's number (1 … 9) or 0 for the Recycle Bin opens it in that pane; = (Map network drive…) gives a NAS or shared folder a drive letter in Windows' own window and opens it there\n\
Ctrl+L, Alt+D, F4\tAddress bar: also .. or a subfolder name, a file to open, or a command such as cmd, wt, powershell (runs in this pane's folder), or part of a recent or favourite folder's name; Tab fills in the folder or file name being typed (again: the next match, Shift+Tab the one before); ↑ brings back the commands run before (Ctrl+L, ↑, Enter runs the last one again), ↓ goes back towards what was typed; Ctrl+Enter runs the typed program or command on the files selected in the list (code, vlc, 7z a backup.7z); Ctrl+Shift+Enter runs it as administrator, and on a folder opens an administrator terminal there; Alt+Enter opens a folder in a new tab and goes there, with tabs on (the folder shown stays in its tab); on a folder path that isn't there yet (2027\\01\\Receipts), Enter again makes all its folders and goes there\n\
Ctrl+B\tFavourites list (↑/↓ or Home/End to choose, Enter to open, 1 … 9 opens the numbered row at once, Del to remove, Alt+↑/↓ or drag to reorder); with tabs on, Ctrl+Enter, Ctrl+click or a middle click opens one in a new tab behind this one and the list stays for the next, Ctrl+Shift+Enter opens it in a new tab and goes there\n\
Ctrl+Shift+B\tAdd the active pane's folder to favourites, or remove it if it is one (as ☆+ in its header)\n\
Ctrl+Shift+O\tOpen the folders of Explorer windows and tabs in panes (panes already showing one stay put)\n\
Ctrl+Shift+V\tGo to the path on the clipboard: a folder opens, a file is shown selected in its folder, never run (a copied path, file:/// address or file with :line, a file copied with Ctrl+C, or a SharePoint / work OneDrive link with the file's place in it, when OneDrive syncs that whole library to this PC)\n\
Ctrl+Shift+J\tGo to a shortcut's original: on a .lnk (Start menu, desktop, Recent), a symbolic link or a junction, the pane opens the folder of the file or folder it points to with that selected, no Explorer window; on any other item in search results or a library, the folder that item is in (also J in the ⇄ menu)\n\
Ctrl+J\tGo to the folder the last copy or move went to, with what arrived selected, copies renamed 'name (2)' too (after Ctrl+V or the ⇄ menu's copy / move; not drag and drop or a paste after Ctrl+X, which Windows does itself)\n\
Enter / Esc\tApply / cancel the address or filter\n\
Ctrl+Backspace\tIn the address bar, the filter, find boxes and rename fields: delete the word before the cursor (in a path, one folder)\n\
# Tabs\n\
Ctrl+T / Ctrl+W\tNew tab (same folder) / close tab, with tabs on (View menu)\n\
Ctrl+K\tDuplicate the current tab\n\
Ctrl+Shift+T\tReopen the tab or pane closed last at its old place, a pane with its size, folder, tabs and colour label (again: the one closed before it); with tabs off, panes only\n\
Ctrl+Enter / Ctrl+Shift+Enter\tIn the file list, with tabs on: open the selected folders (or the focused one) as new tabs after this one / open the focused folder in a new tab and go there\n\
Ctrl+PgDn / Ctrl+PgUp\tNext / previous tab\n\
Alt+1 … Alt+9\tGo to tab 1–8 of the active pane; Alt+9: its last tab\n\
Alt+Shift+1 … Alt+Shift+9\tMove the current tab to pane 1–9 as a new tab there, the focus following it; only its folder goes, not its back / forward history (also on a tab's right-click menu)\n\
Ctrl+Shift+PgDn / Ctrl+Shift+PgUp\tMove the current tab right / left (also on a tab's right-click menu)\n\
# Files and selection\n\
Ctrl+Shift+C\tCopy the full path of the selected items (or of the current folder); press again for names only, then paths without quotes, then its address: \\\\server\\share on a network drive (Z: …), https:// in a synced SharePoint / work OneDrive folder\n\
Ctrl+E\tOpen the selected files (or the focused one) in an editor instead of running them: .bat, .ps1, .reg, .json, .log, config files … (the file type's Edit, else your text editor or Notepad; up to 10 at a time; binary files are skipped)\n\
Alt+Shift+Enter\tOpen with: a menu of the apps that can open the selected files (or the focused one); 1 … 9 opens them all in that app, 0 chooses another app (one file only). Up to 15 files at a time; the default app stays as it is\n\
Ctrl+M\t⇄ menu from the file list: open in another pane, copy / move the selected items to one, swap places and the other ⇄ items. Then one key: Enter or . sends the selection again to the folder the last copy / move went to (the top row, lit when Ctrl+M opens the menu), a pane's number opens there (several selected folders: one per pane from there), C / M then a number copies / moves (C then A: to all other panes; M then L: one folder to another drive, a link left in its place), S swaps, W which program is using the files, K checksum (files only), D date, kind, name, count or size folders (files only; then Y / M / D / K / N / F, or 3 / 1 / 5 / 2 / 4 for 30, 100 or 500 files, 20 MB or 4 GB each), H photos: smaller copies of the selected ones (then S / M / L), copies without GPS and camera data (then G), all of them in one PDF (then P), one as the desktop background (then B, and A for all monitors, a monitor's number, or E for one photo on each), the pictures inside the selected documents (then D), F finds the same photo in other sizes in this folder and selects the smaller ones, or T makes the thumbnails of this folder and its subfolders ahead, or of the selected pictures and videos anew (again stops), ! (exclamation mark) readable UTF-8 copies of text files (CSV, TXT, subtitles) that come out garbled in Excel or on other devices, > (greater-than sign) combines the selected CSV or text files into one new file with the header row only once, Z the date modified of the selected items (then P date taken / N now for files, F the newest file's date inside for folders, U undo), @ (at sign) sends the selected documents to the default printer in list order (files only; asks first, again stops), ']' splits the selected file into .001, .002 … pieces or joins a selected .001 back (then U / 2 / 1 / M / E, or J), Q unblocks files downloaded from the internet, ';' unpacks the selected archives (then H here or a pane's number; Alt+F9), ' (apostrophe) packs the selected items into one ZIP (then H here or a pane's number; Alt+F5), '[' copies only the selected folders' structure, no files (then a pane's number, or O another folder), '/' copies only the new and changed files, without asking (then a pane's number, or O another folder), '(' copies folders of many small files fast, several files at a time and replacing none (then a pane's number, or O another folder; again stops),':' (search results, or picks from several folders) copies them into the same subfolders there (then a pane's number, or O another folder), N into a new folder, ',' (comma) takes the selected folders apart (Ctrl+Shift+F7), B dated backup copies, _ (underscore) copies the selected file or folder once for each name in a copied list (Form_Kim.xlsx), } (closing brace) replaces the selected file's content with the copied file, its name kept and the old content beside it as a dated copy (asks first), | (vertical bar) opens the selected apps, files or folders by themselves when you sign in to Windows (up to 10; ticked when on, again stops),E removes empty folders, \\ (backslash) removes junk files a Mac, Windows or Office left here and in subfolders (.DS_Store, ._ files, Thumbs.db, ~$ files), 0 joins split-up letters in names from a Mac, here and in subfolders, \" (double quote) then a number takes that pane for the original and removes what only this folder, its backup, still has, subfolders too (asks first, again stops), ) (closing parenthesis) then a number takes that pane for the original and moves files in this folder, its backup, the way they were moved or renamed there, with nothing copied again (asks first, again stops), - (minus) restores items deleted from this folder from the Recycle Bin, ^ (caret) lists the files here and in subfolders not uploaded to the cloud yet (in a OneDrive, iCloud … folder), ~ (tilde) finds the conflict copies OneDrive or Dropbox made there when two PCs changed the same file, { (opening brace) downloads the online-only files there and in subfolders, to use without the internet (asks first, again stops), % (percent sign) makes uploaded files there that are over 30 days old online-only to free space on this PC (asks first), $ (dollar sign) lists the files changed last here and in subfolders (again stops), < (less-than sign) finds the files here and in subfolders whose path is too long for many programs (again stops), F selects duplicate files (same content), ? (question mark) selects the older versions of files (names ending _v2, final …, or a copy's date) and leaves the newest of each, Y finds files by the text inside (Alt+F7), U folder usage, L copies the file list as a table, A adds the selected items to the clipboard, T restores the earlier selection, # (number sign) also selects the files with the same name but another extension (Alt+Num*), V selects the items a copied list names (file names or photo numbers), + (plus) makes a folder for each name in a copied list, I then a number selects the files different from that pane's (Shift+F2), ` (backtick) then a number selects the files already in that pane's folder or its subfolders (same content), G then a number navigates together with that pane (Ctrl+Shift+Y), X opens it in Explorer with the selection, = (equals) every pane's folder in Windows Terminal tabs, J goes to a shortcut's original (Ctrl+Shift+J), * (asterisk) compares the text of the two selected documents (HWP, Word, PowerPoint, text), R WinMerge (when installed)\n\
Ctrl+.\tOnly the ⇄ menu's items that fit the selected files, as a short numbered list: photos (smaller copies, one PDF), archives (unpack), CSV and text files (combine, fix garbled text), documents (compare, print), folders (ZIP); none selected: the folder's own (what takes up space, recent changes). 1 … 6 runs one\n\
Ctrl+Shift+R\tBatch rename the selected items (none selected: every file in the folder): rules such as replace, numbering, date, case; live preview, Undo, presets. In the window: Ctrl+Enter renames, Esc closes; in the rule list Space switches a rule on/off, Ins adds, Del removes, Alt+↑/↓ moves it\n\
Num+ / Ctrl+Shift+A\tSelect files by pattern (*.jpg;*.png or part of a name; !draft leaves names out; by size or date modified too: >10MB, <7d; Shift+Enter deselects)\n\
Num−\tDeselect files by pattern\n\
Alt+Num+ / Alt+Num−\tNumber pad: add every file with the focused file's extension to the selection / take them out of it (on a folder: every folder; the rest of the selection stays)\n\
Alt+Num*\tNumber pad: also select the files with the same name as the selected ones but another extension (JPG + RAW + XMP, a video and its subtitles; none selected: the focused file's; also # in the ⇄ menu)\n\
Num*\tInvert the selection\n\
Num/\tRestore the earlier selection in this folder: the items selected before a stray click, Esc or a trip to another folder (again: back to the one before; also T in the ⇄ menu)\n\
Shift+F2\tCompare with another pane's folder: the files only on one side or newer there are selected in both panes (by name, size and date modified; then Ctrl+M, C copies them; also I in the ⇄ menu)\n\
Insert\tSelect or deselect the focused item and move to the next (hold to mark several in a row)\n\
F8 / Shift+F8\tGo to the next / previous selected item without changing the selection, to check what a compare, a pattern or duplicate search picked (the status line shows 3/12 and its name; at the end it goes round)\n\
Alt+End / Alt+Home\tJump to where the sorted value changes: the next date, first letter, size range or type, or the first file after the folders / back to the start of this group, then of the one before (the status line shows the group and the place)\n\
Alt+Shift+End / Alt+Shift+Home\tAdd everything from here to the end / start of the group to the selection (again: the next / previous group too)\n\
Ctrl+Shift+X\tShow only the selected items, the rest hidden for now, to see at a glance what a compare, a pattern or duplicate search picked (again, or going to another folder: all of them)\n\
Ctrl+Shift+Del\tDelete the selected items for good, without the Recycle Bin: much faster than Explorer for folders of many thousand files such as node_modules (asks first; press again to stop; can't be undone)\n\
Ctrl+F3 / Ctrl+F5 / Ctrl+F6\tSort by name / date modified / size (again: reverse; the pane keeps it)\n\
Ctrl+Shift+1 … Ctrl+Shift+8\tView as extra large / large / medium / small icons, list, details, tiles, content (Explorer's numbers; the pane keeps it)\n\
Ctrl+Shift+9\tAll other open panes take this pane's view, columns and sort; their folders and selections stay. Again in the same pane: back as they were\n\
Ctrl+Shift+K\tColumns in this pane: a menu to show or hide date created, photo size, length and other columns in Details view (the pane keeps them)\n\
Ctrl+F8\tGroup files by type, date modified, size, name or date created, under titles (Explorer's Group by): 1 … 5 picks, the ticked one again reverses the order, 0 ungroups. Grouped by type, Alt+End goes to the next type; another folder may not keep it\n\
F7\tNew folder\n\
Shift+F7\tNew text file (named, selected and ready to rename)\n\
Ctrl+F7\tMove the selected items into a new folder named after them, ready to rename (Ctrl+Z moves them back)\n\
Ctrl+Shift+F7\tTake apart the selected folders: what's inside moves out here and the emptied folders are removed (a name already here gets \" (2)\", nothing is replaced)\n\
Shift+F5\tCopy the selected items next to them with the date and time added: Report.docx → Report (2026-11-27 14.30).docx (Ctrl+Z removes the copies)\n\
Alt+F9\tUnpack the selected archives (ZIP, 7z, RAR …) here, each into a folder named after it (one folder inside: that folder alone)\n\
Alt+F5\tPack the selected files and folders into one ZIP here, named after them: Photos.zip (never over an existing file)\n\
Ctrl+H\tShow hidden files\n\
Ctrl+V\tWith a copied picture (screenshot, browser image): save it here as a PNG file; with copied text: save it as a text file named after its first line, ready to rename\n\
F2, Del, Ctrl+C/X/V, F5\tSame as Explorer: rename, delete (to the Recycle Bin; the status line then says what went there, Ctrl+Z undoes), copy / cut / paste, refresh\n\
F2\tWhile renaming in a pane: select the name without its extension → the whole name → only the extension, in turn (a folder, or a name whose extension isn't shown, keeps the whole name)\n\
Ctrl+↑ / Ctrl+↓\tWhile renaming in a pane: the number or date at the caret, or the nearest one to its left, one up / down (Report_v3 → Report_v4, 2026-12-31 → 2027-01-01; never the extension's); Enter renames, Esc cancels\n\
# Find and preview\n\
Ctrl+F\tFilter (*.pdf;*.txt or part of a name; !draft leaves names out; Korean initial consonants also match; folders always show)\n\
/\tQuick find in the file list: type any part of a name (several words: all of them; Korean initial consonants also match) and the focus goes to that item, the list as it is; ↓ or F3 / ↑ or Shift+F3 next / previous match (the count shows 3/12); Insert or Ctrl+Space picks the item found (again: takes it out), then type the next name to add to it (✓ 2); Shift+Enter in this box selects everything from the item you started on (or the last one picked) to the item found; Enter stays there with the picks selected (an item only found isn't one), Esc goes back to where you were, the picks undone\n\
Ctrl+;\tGo to any file in view, in any pane, without typing its name: a letter or two shows on each, type it and that file is selected. With Shift it is added or taken out and the letters stay, to pick several; Backspace takes back the first letter, Esc or Ctrl+; closes (classic file lists only, not Windows 11's newer one)\n\
↓ / ↑ in the filter\t↓: to the list, the first item whose name matches selected (folders that only stay for browsing are passed over); ↑: the filters used before, newest first (kept across restarts)\n\
Alt+↓ in the filter\tFile types: pictures, videos, documents ... (or click the filter's icon)\n\
Ctrl+Enter in the filter\tPut what is typed in the name filter of every open pane at once; with the filter empty, clear them all (Ctrl+F, Del, Ctrl+Enter)\n\
Shift+Enter in the filter\tSearch what is typed in this folder and all its subfolders with Windows Search, the results in the pane (Back returns; also in the file types menu)\n\
Ctrl+Shift+F\tSearch the whole PC with Everything, while it runs (or the orange magnifier): ↑/↓ choose, F3 previews the result (↑/↓ there: the next ones, Esc: back to the list), Enter shows the item in the active pane, Ctrl+Enter opens a folder, Alt+O only under this folder, Ctrl+C copies the result picked with ↑/↓ for Ctrl+V in the pane\n\
Alt+F7\tFind text inside the files of this folder and its subfolders: each file with its line number and the matching line, ↑/↓ choose, F3 previews the file (↑/↓ there: the next ones, Esc: back to the list), Enter shows the file selected in this pane, Ctrl+C copies the file picked with ↑/↓ for Ctrl+V in the pane, Alt+F7 again brings the list back at that row, Esc closes (also Y in the ⇄ menu)\n\
Ctrl+Shift+U\tFolder usage: what takes up space in this folder, biggest first with bars, filled in as the subfolders are summed (→ into a folder, ← up, Enter selects the item in the pane, Ctrl+Enter opens the folder, Esc closes; also in the ⇄ menu)\n\
F3, Space\tQuick preview of the focused file: pictures (SVG too), text and code, Markdown, CSV tables, Office / PDF / HTML / mail (files up to 10 MB), HWP / HWPX, ZIP contents, folders; anything else as a card of facts (arrows or the wheel: previous / next file without closing; on long text the wheel scrolls first and moves on past the end; PgUp / PgDn: scroll; End: the end of the file, for a text or log of any size (its last 512 KB; End again: the lines added since), Home: back to the start; a scrollbar shows where you are in long text, tables, PDFs and lists, drag it to go anywhere; Enter on an online-only cloud file: download it and preview; Esc: close, also while it is still opening)\n\
Del / Shift+Del, F2\tIn the preview: the file shown to the Recycle Bin / deleted for good (Windows asks as in Explorer; the preview moves on to the next file), or renamed in its header (Enter / Esc)\n\
Insert / Ctrl+Space\tIn the preview: select or deselect the file shown and go to the next / stay on it; the header shows how many are selected, and they stay selected in the pane when the preview closes, ready to copy or move\n\
Ctrl+wheel, Ctrl+= / Ctrl+- / Ctrl+0\tIn the preview: zoom a picture or PDF in / out (the wheel zooms on the cursor) / back to fit; zoomed in, drag it to move around; text, code, tables and lists: bigger / smaller letters / 100%\n\
Tab\tIn the preview: a caret in the text, code, table or list shown: arrow keys read it line by line (screen readers too), Shift+arrows or dragging selects, Ctrl+A all, Ctrl+C copies (table cells paste into Excel as cells); Tab, Esc or F3 goes back to the preview\n\
Ctrl+F in the preview\tFind in the text, code, table or list shown: goes to the first match as you type; Enter, F3 or ↓ the next, Shift+Enter, Shift+F3 or ↑ the previous, with which of how many (3/12) beside the box; Esc goes back to the text with the match selected, ready for Ctrl+C. The word stays for the next file. Pictures, PDF and Hangul pages have no text to search\n\
Ctrl+R\tIn the preview: read the text aloud with Windows' voice (also Word, PowerPoint and Hangul documents shown as pages), again: stop; after Tab only the selection, or from the caret on. The speaker button left of the × does the same; going to another file stops it. Hangul text needs a Korean voice in Windows; pictures and PDF have no text to read\n\
Ctrl+U\tIn the preview: an SVG file as its code, again: as its picture. The next file starts with its picture\n\
# Grids and help\n\
Ctrl+O\tSaved sessions, the one you're in picked (arrow keys or Home/End to choose, Enter to switch, 1 … 9 opens the numbered card at once, F2 to rename, Del to delete, Esc or Ctrl+O to close)\n\
Ctrl+/\tKeyboard shortcuts (this list; Enter or a double-click on a row marked ▶ runs it in the active pane; Ctrl+F or Tab: find box, in English or Korean words, for the ⇄ menu's items and the View menu's settings too (at the end of this list: type duplicate files or checksum, then Enter, Enter runs that ⇄ item; each switch shows whether it is on, Enter switches it); Ctrl+↑/↓: previous / next group; Ctrl+P or the print button: all of them as a printable page in the browser)\n\
Ctrl+Shift+I\tRecent notifications: the status line's last 15 notes of this run, newest first with how long ago (⚠ marks a failure); pick one to copy its words, or Clear history; copies waiting for the one before them are listed too, to cancel one or all; while files are copied or moved, Turn off the PC when all are done comes last (or click the status line)\n\
Alt / F10\tView menu (Alt pressed and let go alone): settings, change layout, light / dark theme, language, help; ↑/↓ and Enter to choose, or let Alt go and press an item's underlined letter (X: Show file name extensions), Esc to close\n\
Ctrl\tHeld alone for about a second: every button, field and pane number on screen shows its shortcut as a keycap, gone when Ctrl is let go (View > Hold Ctrl to show shortcut hints)\n\
F1\tHelp by task: pick what you want to do (copy files to another pane, save this layout, find a file …) and follow a few short steps, in your web browser; works offline, with a link to the README on GitHub at the end\n\
Shift+F1\tWhat's this?: the pointer turns to a question mark; click any part of Grids (header, tabs, border, list, a button) to see what its clicks and keys do, Enter for the focused one, Esc to cancel\n\
Win+Alt+E\tBring Grids to front from any app (again: minimize)\n\
Ctrl+Alt+G\tIn another app's Open / Save dialog: jump to a folder open in Grids, or (Open only) fill in the file selected in Grids. In an Explorer window: open its folder (and the selected item) in the active pane and close the window\n\n\
Address bar: click a folder in the path to go there; click a › to list the folders inside; click the current folder or empty space, or press Ctrl+L, to type a path; drag the folder icon in front to drop the current folder into another app, Explorer, the desktop or another pane's header\n\
Layout button: click for an even grid, press and drag for rows per column. With the keyboard, arrow keys = even grid, Shift+arrows = rows per column, 1–6 = ready-made layout, then Enter\n\
⇄ button: open the selected folder (or the current one) in another pane, with this pane's columns; or copy / move the selected files (up to 10,000) to another pane's folder, a favourite or recent folder, or any folder you choose (items on a phone or camera or inside a ZIP: copy only); swap places with another pane; navigate together with another pane (Ctrl+Shift+Y); which program is using the selected files; SHA-256 checksum of the selected files; sort the selected files into date, kind, name, count or size folders; move the selected items into a new folder (Ctrl+F7); take the selected folders apart, their contents out here (Ctrl+Shift+F7); make dated backup copies of the selected items (Shift+F5); replace the selected file's content with the copied file, its name kept; unpack the selected archives here or into another pane's folder (Alt+F9); pack the selected items into one ZIP here or in another pane's folder (Alt+F5); copy only the selected folders' structure (no files) to another pane's folder or one you choose; remove empty folders in this folder; remove junk files here and in subfolders (.DS_Store, ._ files, Thumbs.db, ~$ files); join split-up letters in names from a Mac, here and in subfolders; remove from this folder, a backup, what the original in another pane no longer has; make a folder for each name in a copied list (from Excel or Notepad); what takes up space in this folder (Ctrl+Shift+U); copy the file list (name, date modified, type, size, full path) as a table for Excel; select the files that differ from another pane's folder (Shift+F2); open this folder in Explorer with the selection; Compare with WinMerge (2 selected items, or this folder with another pane's) when WinMerge is installed\n\
Save (Ctrl+S): overwrite the current session file; green dot = unsaved layout changes (not folder moves)\n\
Load (Ctrl+O): pick a saved session by its layout preview; point at a card for its ✕ to delete it, or right-click it to rename, delete or put a shortcut to it on the desktop\n\
Drive buttons (C, D …): open that drive in the active pane; its drive is underlined; right-click: the drive menu as in Explorer (Eject, Properties …); drop files on one to copy / move them there as in Explorer (same drive moves; Ctrl copies, Shift moves), or on the Recycle Bin button to delete them (Shift: for good)\n\
Phone / camera buttons: a phone or camera plugged in by USB (no drive letter) gets an icon button after the drive letters; click: open it in the active pane; right-click: the device menu (Import pictures and videos, Properties …)\n\
Drag a splitter: near another column's boundary or an even split it snaps in line; hold Shift to move it freely\n\
Double-click a splitter: split evenly\n\
Status line: click it for the notes it showed lately (newest first; pick one to copy it), to cancel a waiting copy and to turn the PC off when all are done, as Ctrl+Shift+I\n\
Update button (blue, top right): a newer Grids is out; click to restart into it (settings, folders and sessions stay)\n\
Pane header: right-click for a colour label (saved with the session); right-click the address bar's folder icon or a folder in the path for that folder's Windows menu (Pin to Quick access, Open in Terminal, Properties …; the colour label is at its bottom); double-click to maximize / restore the pane; drop a folder on it to open it there (a file: its folder)\n\
Tabs: click to switch, × or middle-click to close, + or double-click the empty strip for a new tab, right-click to duplicate, move left / right, close or reopen a closed tab; drop files on another tab to copy / move them into its folder as in Explorer (Ctrl copies, Shift moves)\n\
Arguments: grids.exe C:\\a D:\\b ... or grids.exe work.grids; a file (grids.exe C:\\a\\b.txt, or Explorer's grids.exe /select,C:\\a\\b.txt) opens its folder with it selected\n\
If Grids is already running, they open in that window.";

pub(crate) const KEYS_KO: &str = "# 패널·레이아웃\n\
Ctrl+Tab / Ctrl+Shift+Tab\t다음 / 이전 패널\n\
Ctrl+1 … Ctrl+9\t1~9번 패널로 이동 (패널 머리줄 왼쪽의 번호, 아주 좁은 패널에서는 생략)\n\
Ctrl+`\t바로 전에 쓰던 패널로 돌아가기 (숫자 1 왼쪽 키), 다시 누르면 원래 패널로: 두 패널을 키 하나로 오감 (10~16번도)\n\
Ctrl+P\t열어 둔 폴더로 가기: 이름이나 경로 일부를 입력(초성도 됨: ㅂㄱㅅ → 보고서), ↑/↓ 고르기, Enter는 그 패널(10~16번도)이나 다른 패널의 탭으로 이동, Esc는 닫기\n\
Alt+Shift+← / → / ↑ / ↓\t왼쪽·오른쪽·위·아래 패널로 이동\n\
Ctrl+Alt+Shift+← / → / ↑ / ↓\t지금 패널을 왼쪽·오른쪽·위·아래 패널과 자리 바꾸기 (폴더·방문 기록·선택 유지, ⇄ 메뉴에도 있음)\n\
Ctrl+Alt+← / → / ↑ / ↓\t지금 패널의 경계선을 그쪽으로 옮기기 (누르고 있으면 계속, 손을 떼면 패널이 맞춰짐)\n\
Ctrl+Alt+Enter\t다른 패널을 보면서 지금 패널만 가로세로로 넓게, 다시 누르면 모두 고르게, 한 번 더 누르면 원래 크기로 (파일 목록에서)\n\
Alt+Shift+-\t지금 패널을 위아래로 나누기: 바로 아래 새 패널에 같은 폴더가 열리고 포커스가 감 (한 열에 4개까지)\n\
Alt+Shift+=\t지금 패널을 좌우로 나누기: 바로 오른쪽 새 열에 같은 폴더가 열리고 포커스가 감 (열 4개까지)\n\
Ctrl+Shift+W\t지금 패널 닫기: 이웃 패널(위·왼쪽 먼저)이 그 자리를 채우고 포커스를 받음, 다른 패널의 자리와 크기는 그대로 (Ctrl+Shift+T로 되살리기)\n\
Ctrl+Shift+M\t선택한 패널 크게 보기 / 복원 (머리줄 더블클릭도 가능), 크게 보는 중 패널 키(Ctrl+Tab, Ctrl+1 … 9, Ctrl+`, Alt+Shift+방향키, Ctrl+P)로 간 패널도 크게 보임\n\
F11\t전체 화면: 제목 표시줄·테두리·작업 표시줄 없이 Grids가 모니터를 꽉 채움, F11을 다시 누르면 원래 크기와 위치로 (최대화였으면 최대화로)\n\
Ctrl+Shift+E\t폴더 트리 숨기기 / 보이기 (폭은 그대로 유지)\n\
Ctrl+Shift+Y\t함께 이동: 선택한 패널을 다른 패널과 묶어, 한쪽에서 하위 폴더로 들어가거나 위로 가거나 옆 폴더로 가면 다른 쪽도 제 폴더에서 같은 상대 위치로 따라감 (두 패널 번호 아래에 연결 표시). 다시 누르면 풀림. 다른 패널이 둘 이상이면 번호로 고름 (⇄ 메뉴 G도 같음)\n\
Ctrl+Q\t파일 목록에서 빠른 보기: ↑ / ↓로 짚은 폴더의 안을 들어가지 않고 다른 패널(직전에 쓴 패널, 없으면 다음 패널)이 보여 줌 (두 패널 번호 아래에 눈 표시). 로컬 디스크 폴더만. 다시 누르면 꺼지고 그 패널은 원래 폴더로 돌아감\n\
F6 / Shift+F6\t파일 목록·주소창·필터·폴더 트리·상단 도구줄 사이 이동 (도구줄에서 ←/→ 고르기 — 고른 버튼의 이름·단축키가 아래에 뜸, Enter 누르기, Shift+F10 드라이브·휴지통 메뉴, Esc 목록으로)\n\
# 폴더 이동\n\
Alt+← / Alt+→\t뒤로 / 앞으로\n\
Alt+↑\t상위 폴더\n\
Ctrl+\\\t\\ (₩ 키): 지금 폴더의 상위 폴더들을 주소 칸 아래 메뉴로. 이어서 1 … 9는 그만큼 위 폴더로 한 번에, \\는 드라이브·공유 맨 위로, 0은 내 PC로. 도착한 폴더에는 올라온 쪽 폴더가 선택됨. 탭을 켰을 때 Ctrl+클릭하면 지금 탭 뒤에 새 탭으로, Ctrl+Shift+클릭하면 새 탭으로 열고 바로 그 탭으로\n\
Ctrl+Shift+G\t몇 단계 아래 하위 폴더로 바로 가기: 폴더 이름 일부를 입력(초성도 됨: ㅅㅈ → 송장, 위쪽 폴더 이름을 더 치면 좁혀짐), ↑/↓ 고르기, Enter는 이 패널에서 열기, 탭을 켰을 때 Ctrl+Enter는 지금 탭 뒤에 새 탭으로, F5는 패널에서 선택한 파일을 그 폴더로 복사, F6은 이동(패널은 보던 폴더 그대로), Esc는 닫기\n\
Alt+PgDn / Alt+PgUp\t같은 상위 폴더 안의 다음 / 이전 폴더 (탐색기 순서, 상태줄에 '폴더 4/12'처럼 몇 번째인지 표시)\n\
Alt+↓\t최근 폴더 (모든 패널, 최근 순, ← / → 오른쪽 클릭도 가능). 탭을 켰을 때 Ctrl+클릭하면 지금 탭 뒤에 새 탭으로, Ctrl+Shift+클릭하면 새 탭으로 열고 바로 그 탭으로 (주소창 › 폴더 목록도 같음)\n\
Ctrl+G\t지금 패널을 Windows 기본 폴더로 이동: 홈·바탕 화면·문서·다운로드·사진·음악·동영상·내 PC·휴지통·임시 폴더·AppData, 또는 다른 앱에 열린 문서: 지금 열려 있는 문서를 그 폴더에서 선택해 보여 줌(워드·엑셀·파워포인트처럼 문서를 Windows에 등록하는 앱만 나옴, 제한된 보기로 열린 문서는 편집 사용을 누른 뒤에 나옴, Grids를 관리자 권한으로 켜면 일반 앱의 문서가 안 보이고 반대도 같음), 또는 최근 파일: 다른 앱에서 최근에 연 파일을 그 폴더에서 선택해 보여 줌, 또는 새로 받은 파일·캡처: 다운로드·스크린샷 폴더에 새로 생긴 파일을 최신순으로 보여 줌, 또는 실행 중인 앱: 작업 표시줄에 열린 앱의 설치 폴더를 열고 실행 파일 선택, 또는 Windows 폴더: 시작 프로그램·모든 사용자 시작 프로그램·시작 메뉴 프로그램·모든 사용자 시작 메뉴·보내기·로컬 AppData·ProgramData·Program Files·Windows (이어서 밑줄 글자, 예: L은 다운로드, E는 다른 앱에 열린 문서, F는 최근 파일, N은 새로 받은 파일·캡처, S는 실행 중인 앱, W 다음 숫자 1~9는 Windows 폴더, 파일 대화 상자용 Ctrl+Alt+G와는 다른 키)\n\
Alt+F1\t도구줄의 드라이브·장소 목록을 지금 패널 주소 칸 아래 메뉴로: 드라이브(종류와 남은 공간)·휴대폰·WSL·네트워크 위치·클라우드·휴지통. 이어서 드라이브 글자, 장소 번호(1 … 9), 휴지통은 0을 누르면 그 패널에서 열림. =(네트워크 드라이브 연결…)은 Windows 연결 창에서 NAS·공유 폴더에 드라이브 문자를 붙여 그 패널에서 열기\n\
Ctrl+L, Alt+D, F4\t주소창: .. 이나 하위 폴더 이름, 열 파일, cmd·wt·powershell 같은 명령도 가능(이 패널 폴더에서 실행), 다녀온 폴더·즐겨찾기 이름 일부. Tab은 치던 폴더·파일 이름을 채움(다시 누르면 다음 후보, Shift+Tab은 이전 후보). ↑는 전에 실행한 명령을 다시 불러오고(Ctrl+L, ↑, Enter면 방금 명령을 다시 실행) ↓는 치던 글 쪽으로 돌아감. Ctrl+Enter는 친 프로그램·명령을 목록에서 고른 파일로 실행(code, vlc, 7z a 묶음.7z). Ctrl+Shift+Enter는 관리자 권한으로 실행, 폴더에서는 그 폴더에서 관리자 터미널 열기. 탭을 켰을 때 Alt+Enter는 폴더를 새 탭으로 열고 바로 그 탭으로 (보던 폴더는 원래 탭에 그대로). 아직 없는 폴더 경로(2027\\01\\영수증)는 Enter를 한 번 더 누르면 여러 단계를 한꺼번에 만들고 엶\n\
Ctrl+B\t즐겨찾기 목록 (↑/↓·Home/End 고르기, Enter 열기, 1 … 9는 번호가 붙은 줄 바로 열기, Del 빼기, Alt+↑/↓ 또는 끌어서 순서 바꾸기). 탭을 켰을 때 Ctrl+Enter·Ctrl+클릭·가운데 클릭은 지금 탭 뒤에 새 탭으로 열고 목록은 남겨 다음 것을 고를 수 있음, Ctrl+Shift+Enter는 새 탭으로 열고 바로 그 탭으로\n\
Ctrl+Shift+B\t선택한 패널의 폴더를 즐겨찾기에 추가, 이미 있으면 빼기 (머리줄 ☆+와 같음)\n\
Ctrl+Shift+O\t탐색기 창·탭의 폴더를 패널로 가져오기 (이미 그 폴더를 연 패널은 그대로)\n\
Ctrl+Shift+V\t클립보드의 경로로 이동: 폴더는 열고, 파일은 실행하지 않고 그 폴더에서 선택해 보여 줌 (복사한 경로, file:/// 주소, :줄 번호가 붙은 파일, Ctrl+C로 복사한 파일, 위치가 든 SharePoint·회사 OneDrive 링크(그 라이브러리 전체를 이 PC에 동기화한 경우))\n\
Ctrl+Shift+J\t바로 가기 원본 위치로 가기: .lnk(시작 메뉴·바탕 화면·최근 항목), 심볼릭 링크, 정션에서 누르면 탐색기 창 없이 패널이 가리키는 파일·폴더가 있는 폴더를 열고 그 항목을 선택함. 검색 결과·라이브러리의 다른 항목에서는 그 항목이 있는 폴더로 감 (⇄ 메뉴의 J도 같음)\n\
Ctrl+J\t방금 복사·이동한 폴더로 가서 도착한 항목만 선택, 이름이 겹쳐 '이름 (2)'가 된 사본도 함께 (Ctrl+V나 ⇄ 메뉴의 복사·이동 뒤. Windows가 직접 하는 끌어 놓기, Ctrl+X 뒤 붙여넣기는 빼고)\n\
Enter / Esc\t주소창·필터 적용 / 취소\n\
Ctrl+Backspace\t주소창·필터·찾기 칸·이름 바꾸기 칸에서 커서 앞 낱말 하나 지우기 (경로면 폴더 한 단계)\n\
# 탭\n\
Ctrl+T / Ctrl+W\t새 탭(같은 폴더) / 탭 닫기, 탭을 켰을 때 (보기 메뉴)\n\
Ctrl+K\t지금 탭 복제\n\
Ctrl+Shift+T\t마지막으로 닫은 탭이나 패널을 원래 자리에 다시 열기, 패널은 크기·폴더·탭·색 라벨까지 그대로 (다시 누르면 그 전에 닫은 것), 탭을 껐을 때는 패널만\n\
Ctrl+Enter / Ctrl+Shift+Enter\t파일 목록에서, 탭을 켰을 때: 선택한 폴더(또는 포커스한 폴더)를 지금 탭 뒤에 새 탭으로 열기 / 포커스한 폴더를 새 탭으로 열고 바로 그 탭으로\n\
Ctrl+PgDn / Ctrl+PgUp\t다음 / 이전 탭\n\
Alt+1 … Alt+9\t지금 패널의 1~8번째 탭으로 이동, Alt+9는 마지막 탭\n\
Alt+Shift+1 … Alt+Shift+9\t지금 탭을 1~9번 패널의 새 탭으로 옮기고 포커스도 따라감. 폴더(경로)만 옮겨 가고 뒤로/앞으로 기록은 따라가지 않음 (탭 오른쪽 클릭 메뉴에도 있음)\n\
Ctrl+Shift+PgDn / Ctrl+Shift+PgUp\t지금 탭을 오른쪽 / 왼쪽으로 옮기기 (탭 오른쪽 클릭 메뉴에도 있음)\n\
# 파일·선택\n\
Ctrl+Shift+C\t선택한 항목(없으면 현재 폴더)의 전체 경로 복사, 다시 누르면 이름만 → 따옴표 없는 경로 → 네트워크 드라이브(Z: 등)에서는 다른 PC에서도 열리는 \\\\서버\\공유 주소, 동기화된 SharePoint·회사 OneDrive 폴더에서는 https:// 웹 주소\n\
Ctrl+E\t선택한 파일(또는 포커스한 파일)을 실행하지 않고 편집기로 열기: .bat·.ps1·.reg·.json·.log·설정 파일 … (그 형식의 '편집', 없으면 쓰는 텍스트 편집기나 메모장, 한 번에 10개까지, 이진 파일은 건너뜀)\n\
Alt+Shift+Enter\t연결 프로그램: 선택한 파일(또는 포커스한 파일)을 열 수 있는 앱 메뉴. 1 … 9로 고르면 모두 그 앱으로 열고, 0은 다른 앱 고르기(파일 하나일 때만). 한 번에 15개까지, 기본 앱은 바뀌지 않음\n\
Ctrl+M\t파일 목록에서 ⇄ 메뉴 열기: 다른 패널에서 열기, 선택 항목 복사·이동, 자리 바꾸기와 그 밖의 ⇄ 항목. 이어서 키 하나로: Enter 또는 . 은 방금 복사·이동한 폴더로 다시 보내기(맨 위 줄, Ctrl+M으로 열면 미리 짚어 둠), 패널 번호는 그 패널에서 열기(폴더 여러 개면 그 패널부터 하나씩), C / M 다음 번호는 복사 / 이동(C 다음 A = 다른 패널 모두, M 다음 L = 폴더 하나를 다른 드라이브로 옮기고 원래 자리에 연결 남기기), S는 자리 바꾸기, W는 파일을 쓰고 있는 프로그램, K는 체크섬(파일만), D는 날짜·종류·이름·개수·용량별 폴더(파일만, 이어서 Y / M / D / K / N / F, 또는 3 / 1 / 5 / 2 / 4로 30·100·500개씩, 20MB·4GB씩), H는 사진 크기 줄인 사본(이어서 S / M / L), 위치·촬영 정보 지운 사본(이어서 G), 고른 사진을 PDF 하나로 묶기(이어서 P), 바탕 화면 배경으로(이어서 B, 그다음 A 모든 모니터 / 모니터 번호 / E 모니터마다 한 장씩), 고른 문서에 든 사진 꺼내기(이어서 D), 이 폴더에서 크기·화질만 다른 같은 사진 찾아 선택(이어서 F), 이 폴더와 하위 폴더의 썸네일 미리 만들기 또는 고른 사진·동영상의 썸네일 새로 만들기(이어서 T, 다시 누르면 중지), ! (느낌표)는 엑셀이나 다른 기기에서 글자가 깨지는 텍스트 파일(CSV·TXT·자막)의 UTF-8 사본, > (보다 큼 기호)는 선택한 CSV·텍스트 파일을 제목 줄 한 번만 넣어 새 파일 하나로 합치기, Z는 선택한 항목의 수정한 날짜 바꾸기(이어서 파일은 P 찍은 날짜 / N 지금, 폴더는 F 안의 최근 파일 날짜, U 되돌리기), @ (골뱅이)는 선택한 문서를 목록 순서대로 기본 프린터로 인쇄(파일만, 먼저 물어봄, 다시 누르면 중지), ']'는 선택한 파일을 .001, .002 … 조각으로 나누거나 고른 .001 합치기(이어서 U / 2 / 1 / M / E, 또는 J), Q는 인터넷에서 받은 파일 차단 해제, ';'는 선택한 압축 파일 풀기(이어서 H 여기에 / 패널 번호; Alt+F9), '(작은따옴표)는 선택한 항목을 ZIP 하나로 묶기(이어서 H 여기에 / 패널 번호; Alt+F5), '['는 선택한 폴더의 구조만 파일 없이 복사(이어서 패널 번호 / O 다른 폴더), '/'는 새 파일·바뀐 파일만 묻지 않고 복사(이어서 패널 번호 / O 다른 폴더), '('는 작은 파일이 많은 폴더를 여러 개씩 동시에 빠르게 복사(있는 파일은 그대로, 이어서 패널 번호 / O 다른 폴더, 다시 누르면 중지),':'은 검색 결과나 여러 폴더에서 고른 항목을 하위 폴더 구조째 복사(이어서 패널 번호 / O 다른 폴더), N은 새 폴더로 묶기, ',' (쉼표)는 선택한 폴더 풀기(Ctrl+Shift+F7), B는 날짜 붙인 사본, _ (밑줄)은 선택한 파일·폴더 하나를 복사한 목록의 이름마다 사본으로 만들기(양식_홍길동.xlsx), } (닫는 중괄호)는 선택한 파일의 내용을 복사한 파일로 바꾸기(이름은 그대로, 옛 내용은 날짜 붙인 사본으로 남김, 먼저 물어봄), | (세로줄)은 선택한 앱·파일·폴더를 Windows에 로그인할 때 저절로 열리게 하기(10개까지, 켜져 있으면 체크, 다시 누르면 해제),E는 빈 폴더 지우기, \\ (역슬래시, ₩ 키)는 이 폴더와 하위 폴더의 찌꺼기 파일 지우기(.DS_Store, ._ 파일, Thumbs.db, ~$ 파일), 0은 맥에서 온 풀어진 이름을 하위 폴더까지 고치기, \" (큰따옴표) 다음 번호는 그 패널을 원본으로 보고 백업인 이 폴더에만 남은 것을 하위 폴더까지 지우기(먼저 물어봄, 다시 누르면 중지), ) (닫는 괄호) 다음 번호는 그 패널을 원본으로 보고 거기서 옮기거나 이름을 바꾼 파일을 백업인 이 폴더에서도 다시 복사하지 않고 똑같이 옮기기(먼저 물어봄, 다시 누르면 중지), - (빼기)는 이 폴더에서 지운 항목 휴지통에서 되살리기, ^ (캐럿)은 하위 폴더까지 아직 클라우드에 올라가지 않은 파일 찾기(OneDrive·iCloud 등의 폴더에서), ~ (물결표)는 두 PC에서 따로 고쳐 갈라진 충돌 사본 찾기(OneDrive·Dropbox), { (여는 중괄호)는 그 폴더의 온라인 전용 파일을 하위 폴더까지 인터넷 없이 쓰게 미리 내려받기(먼저 물어봄, 다시 누르면 중지), % (퍼센트)는 그 폴더에서 업로드가 끝나고 30일 넘은 파일을 온라인 전용으로 바꿔 PC 공간 비우기(먼저 물어봄), $ (달러)는 하위 폴더까지 최근에 바뀐 파일 보기(다시 누르면 중지), < (보다 작음 기호)는 하위 폴더까지 경로가 너무 긴 파일 찾기(다시 누르면 중지), F는 중복 파일 찾아 선택(내용 기준), ? (물음표)는 옛 버전 파일 선택(이름 끝의 _v2·최종 …이나 사본 날짜로 묶어 최신만 남김), Y는 파일 내용에서 찾기(Alt+F7), U는 용량 분석, L은 파일 목록을 표로 복사, A는 선택 항목을 클립보드에 더하기, T는 이전 선택 되살리기, # (샵)은 이름이 같고 확장명만 다른 짝 파일도 함께 선택(Alt+Num*), V는 복사한 목록(파일 이름·사진 번호)의 항목 선택, + (더하기)는 복사한 목록의 이름마다 폴더 만들기, I 다음 번호는 그 패널과 비교해 다른 파일 선택(Shift+F2), ` (백틱) 다음 번호는 그 패널 폴더와 하위 폴더에 이미 있는 파일 선택(내용 기준), G 다음 번호는 그 패널과 함께 이동(Ctrl+Shift+Y), X는 탐색기에서 선택 그대로 열기, = (등호)는 모든 패널 폴더를 터미널 탭으로 열기, J는 바로 가기 원본 위치로 가기(Ctrl+Shift+J), * (별표)는 선택한 두 문서(한글·워드·파워포인트·텍스트)의 글 비교, R은 WinMerge 비교(설치된 경우)\n\
Ctrl+.\t⇄ 메뉴에서 고른 파일에 맞는 기능만 번호 목록으로 짧게 보기: 사진(크기 줄인 사본, PDF로 묶기), 압축 파일(풀기), CSV·텍스트(합치기, 글자 깨짐 고치기), 문서(글 비교, 인쇄), 폴더(ZIP으로 묶기). 고른 것이 없으면 이 폴더용(용량 분석, 최근에 바뀐 파일). 1 … 6으로 바로 실행\n\
Ctrl+Shift+R\t선택한 항목(선택 없으면 폴더의 모든 파일) 일괄 이름 바꾸기: 바꾸기·번호·날짜·대소문자 같은 규칙, 실시간 미리보기, 되돌리기, 프리셋. 창 안에서 Ctrl+Enter 바꾸기, Esc 닫기, 규칙 목록에서 Space 켜기/끄기, Ins 추가, Del 빼기, Alt+↑/↓ 순서 바꾸기\n\
Num+ / Ctrl+Shift+A\t패턴으로 파일 선택 (*.jpg;*.png 또는 이름 일부, !초안 = 빼고, 크기·수정한 날짜로도: >10MB, <7d, Shift+Enter는 선택 해제)\n\
Num−\t패턴으로 파일 선택 해제\n\
Alt+Num+ / Alt+Num−\t숫자 키패드: 포커스한 파일과 같은 확장명의 파일을 모두 선택에 더하기 / 선택에서 빼기 (폴더에서는 모든 폴더, 나머지 선택은 그대로)\n\
Alt+Num*\t숫자 키패드: 선택한 파일과 이름이 같고 확장명만 다른 짝 파일도 함께 선택 (JPG + RAW + XMP, 영상과 자막, 선택이 없으면 포커스한 파일의 짝, ⇄ 메뉴 #도 같음)\n\
Num*\t선택 반전\n\
Num/\t이 폴더의 이전 선택 되살리기: 잘못 누른 클릭·Esc·다른 폴더에 다녀오기 전에 골라 둔 항목 (다시 누르면 그 전 선택으로, ⇄ 메뉴 T도 같음)\n\
Shift+F2\t다른 패널 폴더와 비교: 한쪽에만 있거나 더 새 파일을 양쪽 패널에서 선택 (이름·크기·수정한 날짜 기준, 이어서 Ctrl+M, C로 복사, ⇄ 메뉴 I도 같음)\n\
Insert\t포커스한 항목 선택·해제 후 다음 항목으로 (누르고 있으면 연달아 선택)\n\
F8 / Shift+F8\t선택은 그대로 둔 채 다음 / 이전 선택 항목으로 가기: 비교·패턴·중복 찾기로 고른 항목을 하나씩 확인 (상태줄에 3/12와 이름 표시, 끝에서는 반대쪽 끝으로)\n\
Alt+End / Alt+Home\t정렬 기준이 바뀌는 자리로 건너뛰기: 다음 날짜·첫 글자·크기대·유형, 폴더 다음 첫 파일로 / 지금 묶음의 처음, 이어서 앞 묶음의 처음으로 (상태줄에 묶음과 위치 표시)\n\
Alt+Shift+End / Alt+Shift+Home\t지금 항목부터 묶음의 끝 / 처음까지 선택에 더하기 (다시 누르면 다음 / 앞 묶음까지)\n\
Ctrl+Shift+X\t선택한 항목만 남기고 나머지는 잠시 숨기기: 비교·패턴·중복 찾기로 고른 것을 한눈에 확인 (다시 누르거나 다른 폴더로 가면 모두 보기)\n\
Ctrl+Shift+Del\t선택한 항목을 휴지통 없이 영구 삭제: node_modules처럼 파일이 수만 개인 폴더를 탐색기보다 훨씬 빨리 지움 (먼저 물어봄, 다시 누르면 중지, 되돌릴 수 없음)\n\
Ctrl+F3 / Ctrl+F5 / Ctrl+F6\t이름 / 수정한 날짜 / 크기순 정렬 (다시 누르면 반대 순서, 패널이 기억)\n\
Ctrl+Shift+1 … Ctrl+Shift+8\t보기 바꾸기: 아주 큰 / 큰 / 보통 / 작은 아이콘, 목록, 자세히, 타일, 내용 (탐색기와 같은 번호, 패널이 기억)\n\
Ctrl+Shift+9\t열린 다른 패널을 모두 이 패널과 같은 보기·열·정렬로 맞추기 (보던 폴더와 선택은 그대로). 같은 패널에서 다시 누르면 원래대로\n\
Ctrl+Shift+K\t이 패널의 열 고르기: 자세히 보기에서 만든 날짜, 사진 크기, 재생 시간 같은 열을 메뉴에서 켜고 끄기 (패널이 기억)\n\
Ctrl+F8\t묶어 보기: 파일을 유형·수정한 날짜·크기·이름·만든 날짜별 제목 아래로 나누기 (탐색기의 '분류 방법'). 1 … 5로 고르고, 체크된 것을 다시 고르면 반대 순서, 0은 묶지 않음. 유형별로 묶으면 Alt+End가 다음 유형으로 감. 다른 폴더로 가면 유지되지 않을 수 있음\n\
F7\t새 폴더\n\
Shift+F7\t새 텍스트 파일 (이름 짓기 바로 시작)\n\
Ctrl+F7\t선택한 항목을 공통 이름의 새 폴더로 묶고 이름 짓기 바로 시작 (Ctrl+Z로 이동 되돌리기)\n\
Ctrl+Shift+F7\t선택한 폴더 풀기: 안의 항목을 이 폴더로 꺼내고 빈 폴더는 지움 (이미 있는 이름은 \" (2)\"를 붙이고 덮어쓰지 않음)\n\
Shift+F5\t선택한 항목 옆에 날짜·시각을 붙인 사본 만들기: 보고서.docx → 보고서 (2026-11-27 14.30).docx (Ctrl+Z로 사본 지우기)\n\
Alt+F9\t선택한 압축 파일(ZIP·7z·RAR …)을 여기에 각각 이름이 같은 폴더로 풀기 (안에 폴더 하나뿐이면 그 폴더째로)\n\
Alt+F5\t선택한 파일·폴더를 여기에 그 이름을 딴 ZIP 하나로 묶기: 사진.zip (있는 파일은 덮지 않음)\n\
Ctrl+H\t숨김 파일 표시\n\
Ctrl+V\t복사한 그림(스크린샷, 브라우저 이미지)이 있으면 이 폴더에 PNG 파일로 저장, 복사한 글은 텍스트 파일로 저장(첫 줄이 이름, 바로 이름 바꾸기)\n\
F2, Del, Ctrl+C/X/V, F5\t탐색기와 동일: 이름 바꾸기, 삭제(휴지통으로, 지운 뒤 상태줄이 알려 주고 Ctrl+Z로 되돌림), 복사 / 잘라내기 / 붙여넣기, 새로 고침\n\
F2\t패널에서 이름 바꾸는 중: 누를 때마다 확장명 뺀 이름 → 이름 전체 → 확장명만 차례로 선택 (폴더나 확장명이 안 보이는 이름은 전체 선택 그대로)\n\
Ctrl+↑ / Ctrl+↓\t패널에서 이름 바꾸는 중: 커서 자리(없으면 왼쪽에서 가장 가까운) 숫자나 날짜를 하나씩 올리기 / 내리기 (보고서_v3 → 보고서_v4, 2026-12-31 → 2027-01-01, 확장명은 그대로), Enter로 적용, Esc로 취소\n\
# 찾기·미리보기\n\
Ctrl+F\t필터 (*.pdf;*.txt 또는 이름 일부, !초안 = 빼고, 초성도 됨: ㅂㄱㅅ → 보고서, 폴더는 항상 표시)\n\
/\t파일 목록에서 빠른 찾기: 이름의 아무 부분이나 치면(낱말 여러 개는 모두 든 것, 초성도 됨: ㅂㄱㅅ → 보고서) 목록은 그대로 둔 채 그 항목으로 포커스가 감, ↓ 또는 F3 / ↑ 또는 Shift+F3 다음 / 이전 일치 항목(개수 3/12 표시), Insert 또는 Ctrl+Space는 찾은 항목 골라 담기(한 번 더 누르면 빼기), 이어서 다음 이름을 치며 더 담음(✓ 2 표시), 이 찾기 칸에서 Shift+Enter는 시작한 항목(또는 마지막으로 담은 항목)부터 찾은 항목까지 사이를 모두 선택, Enter는 고른 것을 선택한 채 그 자리에 머물기(찾기만 한 항목은 안 들어감), Esc는 고른 것을 취소하고 원래 자리로\n\
Ctrl+;\t화면에 보이는 파일로 이름을 치지 않고 바로 가기: 모든 패널의 파일마다 한두 글자짜리 표가 뜨고, 그 글자를 치면 그 파일이 선택됨. Shift를 누른 채 치면 선택에 더하거나 빼고 표는 남아 여러 파일을 골라 담음, Backspace는 첫 글자 취소, Esc나 Ctrl+;는 닫기 (고전 파일 목록에서만, Windows 11의 새 목록은 안 됨)\n\
필터 칸에서 ↓ / ↑\t↓는 이름이 맞는 첫 항목을 선택하며 목록으로 (둘러보라고 남겨 둔 폴더는 건너뜀), ↑는 전에 쓴 필터를 최근 것부터 다시 채움 (다시 켜도 남음)\n\
필터 칸에서 Alt+↓\t파일 종류: 사진·동영상·문서 … (필터 칸 아이콘 클릭도 가능)\n\
필터 칸에서 Ctrl+Enter\t친 이름 필터를 열린 모든 패널에 한 번에 걸기, 칸이 비어 있으면 모두 지우기 (Ctrl+F, Del, Ctrl+Enter)\n\
필터 칸에서 Shift+Enter\t친 것을 이 폴더와 모든 하위 폴더에서 Windows 검색으로 찾아 패널에 보여 줌 (뒤로 가면 원래 폴더, 파일 종류 메뉴에도 있음)\n\
Ctrl+Shift+F\tEverything으로 PC 전체 검색, Everything이 실행 중일 때 (주황 돋보기도 가능): ↑/↓ 고르기, F3은 그 결과 미리보기(거기서 ↑/↓는 다음 결과, Esc는 목록으로), Enter는 지금 패널에서 그 항목 보기, Ctrl+Enter는 폴더 열기, Alt+O는 이 폴더 아래에서만, Ctrl+C는 ↑/↓로 고른 결과 복사(패널에서 Ctrl+V)\n\
Alt+F7\t이 폴더와 하위 폴더의 파일 내용에서 글자 찾기: 파일마다 줄 번호와 맞은 줄을 보여 줌, ↑/↓ 고르기, F3은 그 파일 미리보기(거기서 ↑/↓는 다음 결과, Esc는 목록으로), Enter는 이 패널에서 그 파일을 선택해 보여 줌, Ctrl+C는 ↑/↓로 고른 파일 복사(패널에서 Ctrl+V), Alt+F7을 다시 누르면 목록이 보던 줄 그대로 다시 뜸, Esc는 닫기 (⇄ 메뉴의 Y도 같음)\n\
Ctrl+Shift+U\t이 폴더 용량 분석: 공간을 차지하는 항목을 큰 순서로 막대와 함께, 하위 폴더를 계산하는 대로 채움 (→ 폴더 안으로, ← 위로, Enter는 패널에서 그 항목 선택, Ctrl+Enter는 폴더 열기, Esc 닫기, ⇄ 메뉴에도 있음)\n\
F3, Space\t포커스한 파일 빠른 미리보기: 사진(SVG도), 텍스트·코드, 마크다운, CSV 표, Office·PDF·HTML·메일(10 MB까지), HWP·HWPX, ZIP 목록, 폴더. 나머지는 정보 카드 (방향키·휠: 닫지 않고 이전·다음 파일, 긴 텍스트에서는 휠이 먼저 스크롤하고 끝에서 넘어감, PgUp/PgDn: 스크롤, End: 텍스트·로그는 크기와 상관없이 파일의 끝(마지막 512 KB, 다시 누르면 새로 쌓인 줄까지), Home: 처음으로, 긴 글·표·PDF·목록은 스크롤 막대가 지금 위치를 보여 주고 끌면 바로 이동, 온라인 전용 클라우드 파일에서 Enter: 내려받아 미리보기, Esc: 닫기, 여는 중에도 바로)\n\
Del / Shift+Del, F2\t미리보기에서: 보고 있는 파일을 휴지통으로 / 완전히 삭제 (탐색기처럼 Windows가 확인, 미리보기는 다음 파일로), 또는 머리줄에서 이름 바꾸기 (Enter / Esc)\n\
Insert / Ctrl+Space\t미리보기에서: 보고 있는 파일을 선택·해제하고 다음 파일로 / 그대로 머물기. 머리줄에 고른 개수가 보이고, 미리보기를 닫아도 패널에 선택된 채 남아 바로 복사하거나 옮길 수 있음\n\
Ctrl+휠, Ctrl+= / Ctrl+- / Ctrl+0\t미리보기에서: 사진·PDF 확대 / 축소 (휠은 커서 위치 기준) / 화면에 맞춤, 확대한 상태에서는 끌어서 이동. 글·코드·표·목록은 글자 크게 / 작게 / 100%\n\
Tab\t미리보기에서: 보이는 글·코드·표·목록에 커서를 놓기. 방향키로 한 줄씩 읽고(화면 낭독기도), Shift+방향키나 끌기로 선택, Ctrl+A 전체 선택, Ctrl+C 복사(표는 엑셀에 칸대로 붙음). Tab·Esc·F3은 미리보기로 돌아가기\n\
미리보기에서 Ctrl+F\t보이는 글·코드·표·목록에서 찾기. 치는 대로 첫 자리로 가고, Enter·F3·↓는 다음, Shift+Enter·Shift+F3·↑는 이전, 칸 옆에 몇 번째인지(3/12) 보임. Esc를 누르면 찾은 글자가 선택된 채 글로 돌아가 바로 Ctrl+C로 복사. 친 낱말은 다음 파일에서도 그대로. 사진·PDF·한글 쪽에는 찾을 글이 없음\n\
Ctrl+R\t미리보기에서: 글을 Windows 음성으로 소리 내어 읽기(쪽 그림으로 보이는 워드·파워포인트·한글 문서도), 다시 누르면 중지. Tab을 누른 뒤에는 선택한 부분만, 선택이 없으면 커서부터 끝까지. × 왼쪽의 스피커 버튼도 같음, 다른 파일로 넘기면 멈춤. 한글이 든 글은 Windows에 한국어 음성이 있어야 하고, 사진·PDF에는 읽을 글이 없음\n\
Ctrl+U\t미리보기에서: SVG 파일을 코드로 보기, 다시 누르면 그림으로. 다른 파일로 넘기면 다시 그림부터\n\
# Grids·도움말\n\
Ctrl+O\t저장한 세션 (지금 세션이 골라진 채 열림, 방향키·Home/End 고르기, Enter 바꾸기, 1 … 9는 번호가 붙은 카드 바로 열기, F2 이름 바꾸기, Del 삭제, Esc 또는 Ctrl+O 닫기)\n\
Ctrl+/\t단축키 목록 (이 창, ▶가 붙은 줄은 Enter나 더블클릭으로 지금 패널에서 바로 실행, Ctrl+F 또는 Tab: 찾기 칸, 영어·한국어 낱말 모두, ⇄ 메뉴 기능도 이름으로 찾아 바로 실행(중복·체크섬처럼 치고 Enter, Enter), 보기 메뉴 설정도 찾아 Enter로 켜고 끔(둘 다 이 목록 맨 끝에, 설정은 지금 켬/끔과 함께), Ctrl+↑/↓: 이전·다음 묶음, Ctrl+P 또는 인쇄 버튼: 전체를 인쇄용 표로 브라우저에서 열기)\n\
Ctrl+Shift+I\t최근 알림: 이번에 상태줄에 떴던 알림 최근 15개를 최근 순으로, 몇 분 전인지와 함께 (실패 알림은 ⚠), 고르면 그 문구를 복사, 기록 지우기도 가능, 앞 복사를 기다리는 작업도 함께 보여 하나씩 또는 모두 취소, 복사·이동 중에는 맨 아래에 모두 끝나면 PC 끄기 (상태줄 클릭도 같음)\n\
Alt / F10\t보기 메뉴 (Alt는 혼자 눌렀다 떼기): 설정, 레이아웃 바꾸기, 라이트/다크 테마, 언어, 도움말. ↑/↓와 Enter로 고르거나 Alt를 뗀 뒤 밑줄 친 글자 하나로 바로 고르기 (X: 파일 확장명 표시), Esc로 닫기\n\
Ctrl\t혼자 1초쯤 누르고 있기: 화면의 버튼·칸·패널 번호마다 단축키가 키캡으로 뜨고, Ctrl을 떼면 사라짐 (보기 > Ctrl을 길게 눌러 단축키 보기)\n\
F1\t할 일별 도움말: 하려는 일(다른 패널로 파일 복사, 배치 저장, 파일 찾기 …)을 고르면 몇 단계로 짧게 알려 줌. 웹 브라우저로 열리고 인터넷 없이도 됨, 맨 끝에 GitHub README 링크\n\
Shift+F1\t이건 무엇인가요?: 포인터가 물음표로 바뀌고, 머리줄·탭·경계선·목록·버튼 등 궁금한 곳을 누르면 그곳의 클릭과 단축키 설명이 뜸, Enter는 지금 포커스, Esc 취소\n\
Win+Alt+E\t어디서나 Grids 앞으로 (다시 누르면 최소화)\n\
Ctrl+Alt+G\t다른 앱의 열기·저장 대화 상자에서: Grids에 열린 폴더로 이동하거나, (열기만) Grids에서 선택한 파일 넣기. 탐색기 창에서: 그 폴더(와 선택한 항목)를 지금 패널에 열고 창 닫기\n\n\
주소 칸: 경로의 폴더를 누르면 그리로 이동, › 를 누르면 그 안의 폴더 목록, 현재 폴더·빈 곳을 누르거나 Ctrl+L이면 경로 입력, 맨 앞 폴더 아이콘을 끌면 지금 폴더를 다른 앱·탐색기·바탕 화면·다른 패널 머리줄에 놓을 수 있음\n\
레이아웃 버튼: 클릭 = 균등 배치, 누른 채 끌기 = 열마다 칸 수. 키보드로는 방향키 = 균등 배치, Shift+방향키 = 열마다 칸 수, 1~6 = 준비된 배치, 고른 뒤 Enter\n\
⇄ 버튼: 선택한 폴더(없으면 현재 폴더)를 다른 패널에서 열기, 열 순서·폭·정렬도 함께. 또는 선택한 파일을 다른 패널 폴더·즐겨찾기·최근 폴더·직접 고른 폴더로 복사·이동 (최대 10,000개, 휴대폰·카메라나 ZIP 안의 항목은 복사만). 다른 패널과 자리 바꾸기. 다른 패널과 함께 이동 (Ctrl+Shift+Y). 선택한 파일을 쓰고 있는 프로그램 확인. 선택한 파일의 체크섬(SHA-256). 선택한 파일을 날짜·종류·이름·개수·용량별 폴더로 정리. 선택한 항목을 새 폴더로 묶기 (Ctrl+F7). 선택한 폴더 풀어 안의 항목을 여기로 꺼내기 (Ctrl+Shift+F7). 선택한 항목의 날짜 붙인 사본 만들기 (Shift+F5). 선택한 파일의 내용을 복사한 파일로 바꾸기 (이름은 그대로). 선택한 압축 파일을 여기나 다른 패널 폴더에 풀기 (Alt+F9). 선택한 항목을 여기나 다른 패널 폴더에 ZIP 하나로 묶기 (Alt+F5). 선택한 폴더의 구조만 파일 없이 다른 패널 폴더나 고른 폴더에 만들기. 이 폴더 안의 빈 폴더 지우기. 이 폴더와 하위 폴더의 찌꺼기 파일(.DS_Store, ._ 파일, Thumbs.db, ~$ 파일) 지우기. 맥에서 온 풀어진 이름을 하위 폴더까지 고치기. 백업인 이 폴더에서 다른 패널의 원본에 이제 없는 것 지우기. 복사한 목록(엑셀·메모장)의 이름마다 폴더 만들기. 이 폴더 용량 분석 (Ctrl+Shift+U). 파일 목록(이름·수정한 날짜·유형·크기·전체 경로)을 엑셀용 표로 복사. 다른 패널 폴더와 비교해 다른 파일 선택 (Shift+F2). 이 폴더를 탐색기에서 선택 그대로 열기. WinMerge가 있으면 WinMerge로 비교 (선택한 2개, 또는 이 폴더와 다른 패널 폴더)\n\
저장 (Ctrl+S): 지금 세션 파일에 바로 덮어쓰기, 초록 점 = 저장 안 된 배치 변경(폴더 이동은 제외)\n\
불러오기 (Ctrl+O): 저장한 세션을 배치 미리보기로 보고 한 번 클릭, 카드에 마우스를 올리면 ✕로 삭제, 오른쪽 클릭으로 이름 바꾸기·삭제·바탕 화면 바로 가기 만들기\n\
드라이브 버튼 (C, D …): 지금 패널에서 그 드라이브 열기, 지금 패널의 드라이브에 밑줄, 오른쪽 클릭: 탐색기와 같은 드라이브 메뉴(꺼내기·속성 …), 파일을 끌어다 놓으면 탐색기처럼 그 드라이브로 복사·이동(같은 드라이브는 이동, Ctrl 복사·Shift 이동), 휴지통 버튼에 놓으면 휴지통으로(Shift: 영구 삭제)\n\
휴대폰·카메라 버튼: USB로 꽂은 휴대폰·카메라(드라이브 문자 없음)는 드라이브 버튼 뒤에 아이콘 버튼으로 생김, 클릭: 지금 패널에서 열기, 오른쪽 클릭: 기기 메뉴(사진 및 동영상 가져오기·속성 …)\n\
스플리터 끌기: 다른 열의 경계나 균등 위치에 가까이 가면 줄이 맞게 붙음, Shift를 누르면 자유롭게\n\
스플리터 더블클릭: 균등 분할\n\
상태줄: 클릭하면 최근에 뜬 알림을 최근 순으로 다시 보기 (고르면 복사), 기다리는 복사 취소와 모두 끝나면 PC 끄기도 여기서, Ctrl+Shift+I와 같음\n\
업데이트 버튼 (파란색, 오른쪽 위): 새 Grids가 나옴, 누르면 재시작해 업데이트 (설정·폴더·세션 유지)\n\
패널 머리줄: 오른쪽 클릭 = 패널 색 라벨 (세션에 저장), 주소 칸 폴더 아이콘·경로 조각 오른쪽 클릭 = 그 폴더의 Windows 메뉴(빠른 액세스에 고정·터미널에서 열기·속성 …, 패널 색은 그 메뉴 맨 아래), 더블클릭 = 크게 보기 / 복원, 폴더를 끌어다 놓으면 그 패널에서 열기 (파일은 그 파일이 든 폴더)\n\
탭: 클릭 = 전환, × 또는 가운데 클릭 = 닫기, + 또는 탭 줄 빈 곳 더블클릭 = 새 탭, 오른쪽 클릭 = 복제·왼쪽/오른쪽으로 옮기기·닫기·닫은 탭 다시 열기, 파일을 다른 탭에 끌어다 놓으면 탐색기처럼 그 탭 폴더로 복사·이동(Ctrl 복사·Shift 이동)\n\
실행 인자: grids.exe C:\\a D:\\b ... 또는 grids.exe 작업.grids, 파일(grids.exe C:\\a\\b.txt 또는 탐색기 형식 grids.exe /select,C:\\a\\b.txt)을 주면 그 폴더를 열고 파일을 선택\n\
이미 실행 중이면 그 창에서 엽니다.";

// Other apps' names for what a row does, for the shortcut window's find box (keys_match); not shown. Left: the row's
// KeyRow.keys joined with ", ". Right: only words the row lacks that name the very thing it does. A Korean term goes in
// unspaced: each typed word is looked for on its own, so 새로고침 is found by "새로 고침" too.
pub(crate) const KEY_WORDS: &[(&str, &str)] = &[
    ("Alt+Shift+-", "화면분할"),
    ("Alt+Shift+=", "화면분할"),
    ("Ctrl+Shift+M", "최대화"),
    ("F11", "fullscreen 전체화면"),
    ("Ctrl+Shift+E", "sidebar navigation 사이드바 탐색창"),
    ("Alt+↑", "위로"),
    ("Alt+↓", "history 방문기록"),
    ("Ctrl+L, Alt+D, F4", "location 주소표시줄"),
    ("Ctrl+B", "bookmark favorite 북마크"),
    ("Ctrl+Shift+B", "bookmark favorite 북마크"),
    ("Ctrl+Shift+C", "경로복사"),
    ("Ctrl+Shift+R", "bulk multi-rename 이름변경 이름바꾸기"),
    ("Num+, Ctrl+Shift+A", "wildcard 와일드카드"),
    ("Shift+F2", "diff 폴더비교"),
    ("Ctrl+Shift+Del", "permanently 완전삭제"),
    ("F7", "create mkdir directory 새폴더 폴더만들기"),
    ("Shift+F7", "create 새파일 파일만들기"),
    ("Alt+F9", "extract unzip decompress 압축풀기 압축해제"),
    ("Alt+F5", "compress archive 압축하기"),
    ("Ctrl+H", "숨긴항목 숨김파일"),
    ("Ctrl+V", "paste 붙여넣기"),
    ("F2, Del, Ctrl+C/X/V, F5", "reload trash 새로고침 이름변경 이름바꾸기 지우기"),
    ("Alt+F7", "grep 내용검색"),
    ("Ctrl+Shift+U", "disk size 디스크 폴더크기"),
    ("F3, Space", "quicklook 훑어보기"),
    ("Ctrl+O", "workspace 작업공간"),
    ("Alt, F10", "preferences options 환경설정 옵션"),
    ("F1", "manual guide 설명서 사용법"),
];
