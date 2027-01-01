use crate::*;

// ---------- session (grids.ini next to the exe; named sessions are the same format as .grids) ----------

#[derive(Debug, PartialEq, Clone)]
pub(crate) struct Session {
    pub(crate) win: Option<[i32; 5]>, // normal rect l,t,r,b + maximized flag
    pub(crate) places: Vec<(String, [i32; 5])>, // per monitor setup (mon_sig): its last `win`, newest first, WIN_PLACES at most
    pub(crate) side: i32,             // sidebar width in px
    pub(crate) side_dpi: i32,         // the DPI `side` was measured at (a.dpi when saved); 0 = not known (an older ini)
    pub(crate) heights: Vec<usize>,   // panes per column, left to right (1..=4 columns of 1..=4)
    pub(crate) colr: Vec<f64>,        // column width ratios
    pub(crate) rowr: Vec<Vec<f64>>,   // row height ratios, per column
    pub(crate) active: usize,
    pub(crate) paths: Vec<String>,     // parsing names per pane slot (numbered down each column, left to right)
    pub(crate) views: Vec<(i32, i32)>, // (FOLDERVIEWMODE, icon size); 0 = shell default
    pub(crate) accent: u32,            // selection colour 0xRRGGBB, light theme
    pub(crate) accent_dark: u32,       // selection colour, dark theme
    pub(crate) accent_sys: bool,       // shown instead: Windows' accent colour, in a shade for the theme (sys_accent)
    pub(crate) dark: bool,
    pub(crate) follow: bool,           // dark follows Windows' app light/dark setting (on for a new install)
    pub(crate) dblup: bool,            // double-click on empty space goes to the parent folder
    pub(crate) tree: bool,             // folder tree shown (side keeps its width while hidden)
    pub(crate) tree_quick: bool,       // Explorer's Quick access (its pinned folders) as the tree's first root
    pub(crate) hotkey: bool,          // Win+Alt+E brings Grids to the front, app-wide (not part of a layout)
    pub(crate) dlgjump: bool,          // Ctrl+Alt+G in other apps' file dialogs lists Grids' folders (dialog_jump.rs)
    pub(crate) explorer_grab: bool,    // Ctrl+Alt+G in an Explorer window moves its folder to Grids (dialog_jump.rs), app-wide
    pub(crate) bring_here: bool,       // called (Win+Alt+E, the icon, a second start) from another virtual desktop: Grids moves there, app-wide
    pub(crate) to_mouse: bool,         // Win+Alt+E with the mouse on another monitor: Grids moves to that one (window_ui.rs), app-wide
    pub(crate) tray: bool,             // minimized, Grids leaves the taskbar for a notification area icon (tray.rs), app-wide
    pub(crate) file: String,          // named session (.grids) the layout was last loaded from / saved to
    pub(crate) favs: Vec<String>,      // favourite folders (parsing names), app-wide
    pub(crate) recent: Vec<String>,    // recently visited folders from every pane, newest first, app-wide
    pub(crate) cmd_hist: Vec<String>,  // commands run from the address bars (remember_cmd), newest first, app-wide
    pub(crate) filter_hist: Vec<String>, // name filters used (remember_filter), newest first, app-wide
    pub(crate) ko: bool,               // Korean UI
    pub(crate) cols: Vec<String>,      // per pane: columns and sort of its view (cols_text)
    pub(crate) tints: Vec<u8>,         // per pane: colour label, 0 = none, 1..=6 = selection colour preset (this theme's)
    pub(crate) order: Vec<u8>,         // slot i shows the pane slot order[i] held when the session was last saved / loaded; empty = as saved (grids.ini only)
    pub(crate) tabs_on: bool,          // tab strips shown (View menu), app-wide; the tabs themselves are kept while off
    pub(crate) tabs: Vec<Vec<String>>, // per pane: its tabs' folders; the current one's entry is stale, paths[i] is the truth. <2 = no tabs
    pub(crate) tab: Vec<usize>,        // per pane: current tab
    pub(crate) rn_presets: Vec<String>, // batch rename presets (rename_rules::preset_text), app-wide
    pub(crate) ev_here: bool,          // Everything search: only under the active pane's folder (off = whole PC), app-wide
    pub(crate) ev_cols: Option<[f64; 3]>, // Everything search: column borders dragged, as parts of the row width
    pub(crate) ev_sort: u32,           // Everything search: its sort code (1 name ascending ... 14 newest first), app-wide
    pub(crate) updates: bool,          // look for a newer release now and then (off = no network at all), app-wide
    pub(crate) update_skip: String,    // a version that closed right after starting here and was rolled back: not offered again ("" = none), app-wide
    pub(crate) key_tips: bool,         // a mouse action with a shortcut names it on the status line (View menu), app-wide
    pub(crate) key_tips_seen: [u8; TIP_N], // per action (TIP_KEYS): times its tip showed; TIP_LEARNED = its key was used
    pub(crate) start_tips: [u8; START_N], // per start tip (START_TIPS): 0 not yet, START_SHOWN shown, START_USED its key was used; app-wide
    pub(crate) habit_tips: [u8; HABIT_N], // per Explorer habit tip (HABIT_TIPS): 1 = told once, never again; app-wide
    pub(crate) ctrl_hints: bool,       // Ctrl held alone shows each visible button's shortcut as a keycap (View menu), app-wide
    pub(crate) tc_keys: bool,          // F4 … F8, Tab and Ctrl+R act in the file list as in Total Commander (View menu, keyboard.rs tc_route), app-wide
    pub(crate) spot: bool,             // a folder come back to selects the item last selected there (View menu), app-wide
    pub(crate) net_refresh: bool,      // a network folder changed elsewhere is read again on its own (View menu), app-wide
    pub(crate) queue_copies: bool,     // copies and moves to one drive or share go one at a time (View menu, paste.rs), app-wide
    pub(crate) compact: bool,          // Compact spacing: thinner gaps between panes and tab strips (View menu, geometry.rs), app-wide
    pub(crate) big_buttons: bool,      // Bigger buttons: toolbar, pane bar and gaps (View menu, geometry.rs); never with compact (flip_spacing), app-wide
    pub(crate) kind_ink: bool,         // file names coloured by kind in the classic list (View menu, panes.rs dark_view_proc), app-wide
    pub(crate) dim_idle: bool,         // the other panes' file lists dimmed (View menu, panes.rs dark_view_proc), app-wide
    pub(crate) fit_name: bool,         // the name column takes the room the others leave (View menu, nav.rs fit_name_col), app-wide
    pub(crate) fav_quick: bool,        // favourites are pinned to Explorer's Quick access too (View menu, favourites.rs sync_quick_pins), app-wide
    pub(crate) tone_light: bool,       // the light theme's background is gray, not ivory (View menu, panes.rs set_tone), app-wide
    pub(crate) tone_dark: bool,        // the dark theme's is black, not charcoal
    pub(crate) text_size: i32,         // Grids' own text, percent of Windows' size: one of TEXT_SIZES (View menu, fonts.rs set_text_size), app-wide
    pub(crate) qa_pins: Vec<String>,   // the folders Grids itself pinned there, the only ones it unpins; app-wide
    pub(crate) ext_tab: bool,          // folders handed over by other apps open in a new tab or go to the pane showing them (View menu, sessions_ui.rs ext_open), app-wide
}

impl Default for Session {
    fn default() -> Self {
        Session {
            win: None,
            places: Vec::new(),
            side: 0,
            side_dpi: 0,
            heights: vec![2, 2],
            colr: even(2),
            rowr: vec![even(2); 2],
            active: 0,
            paths: vec![String::new(); MAXP],
            views: vec![(0, 0); MAXP],
            accent: LIGHT.accents[1].1, // gray
            accent_dark: DARK.accents[1].1,
            accent_sys: false,
            dark: false,
            follow: false,
            dblup: true,
            tree: true,
            tree_quick: true,
            hotkey: true,
            dlgjump: true,
            explorer_grab: true,
            bring_here: true,
            to_mouse: true,
            tray: false,
            file: String::new(),
            favs: Vec::new(),
            recent: Vec::new(),
            cmd_hist: Vec::new(),
            filter_hist: Vec::new(),
            ko: false,
            cols: vec![String::new(); MAXP],
            tints: vec![0; MAXP],
            order: Vec::new(),
            tabs_on: true, // a new install shows the tab strips; an ini without tabs= keeps them off (parse)
            tabs: vec![Vec::new(); MAXP],
            tab: vec![0; MAXP],
            rn_presets: Vec::new(),
            ev_here: false,
            ev_sort: 1,
            ev_cols: None,
            updates: true,
            update_skip: String::new(),
            key_tips: true,
            key_tips_seen: [0; TIP_N],
            start_tips: [0; START_N],
            habit_tips: [0; HABIT_N],
            ctrl_hints: true,
            tc_keys: false,
            spot: true,
            net_refresh: true,
            queue_copies: true,
            compact: false,
            big_buttons: false,
            kind_ink: true,
            dim_idle: false,
            fit_name: true, // as tabs_on: a new install's only, an ini without fit_name= keeps the widths as dragged (parse)
            fav_quick: false,
            tone_light: false,
            tone_dark: false,
            text_size: 100,
            qa_pins: Vec::new(),
            ext_tab: true,
        }
    }
}

// ---------- shortcut tips (Key Promoter): a mouse action that has a key says so, a few times ----------

pub(crate) const TIP_N: usize = 9;
pub(crate) const TIP_BACK: usize = 0;
pub(crate) const TIP_FWD: usize = 1;
pub(crate) const TIP_UP: usize = 2;
pub(crate) const TIP_FAVS: usize = 3;
pub(crate) const TIP_EV: usize = 4;
pub(crate) const TIP_ZOOM: usize = 5;
pub(crate) const TIP_NEW_TAB: usize = 6;
pub(crate) const TIP_CLOSE_TAB: usize = 7;
pub(crate) const TIP_LOAD: usize = 8;
pub(crate) const TIP_KEYS: [&str; TIP_N] = ["Alt+←", "Alt+→", "Alt+↑", "Ctrl+B", "Ctrl+Shift+F", "Ctrl+Shift+M", "Ctrl+T", "Ctrl+W", "Ctrl+O"];
pub(crate) const TIP_MAX: u8 = 3; // shown this many times at most
pub(crate) const TIP_LEARNED: u8 = 4; // the key itself was used: never again

/// The tip for a mouse action, if it is still due: tips on, its key not used yet, shown fewer than TIP_MAX times.
pub(crate) fn key_tip(action: usize, seen: u8, on: bool, ko: bool) -> Option<String> {
    let key = TIP_KEYS.get(action)?;
    (on && seen < TIP_MAX).then(|| if ko { format!("팁: {key} 로도 할 수 있어요") } else { format!("Tip: {key} does this too") })
}

/// key_tips_seen=01240000 / start_tips=0120, digit by digit so a list that grows later keeps what was learned:
/// missing digits are 0, extra ones are dropped, anything but 0..=max is 0.
pub(crate) fn tips_seen_parse<const N: usize>(v: &str, max: u8) -> [u8; N] {
    let mut out = [0; N];
    for (o, c) in out.iter_mut().zip(v.trim().chars()) {
        *o = c.to_digit(10).filter(|&d| d <= max as u32).unwrap_or(0) as u8;
    }
    out
}

// The digits as grids.ini keeps them; None (no line at all) while every one is still 0.
fn tips_seen_text(seen: &[u8]) -> Option<String> {
    seen.iter().any(|&n| n != 0).then(|| seen.iter().map(|n| n.to_string()).collect())
}

// ---------- Explorer habit tips (VS Code's / JetBrains' keymap notes, Finder's "Space is Quick Look"): a key that
// does something else in Explorer says so the first time it does its Grids thing ----------

pub(crate) const HABIT_N: usize = 3;
pub(crate) const HABIT_F3: usize = 0;
pub(crate) const HABIT_SPACE: usize = 1;
pub(crate) const HABIT_EDIT: usize = 2;
/// (English, Korean), by HABIT_*: what the key does here, then the key for what it did in Explorer.
pub(crate) const HABIT_TIPS: [(&str, &str); HABIT_N] = [
    ("F3 here is quick preview · to find by name: Ctrl+F (Shift+Enter: subfolders too)", "F3은 여기서 미리보기 · 이름으로 찾기는 Ctrl+F (Shift+Enter: 하위 폴더까지)"),
    ("Space here is quick preview · Ctrl+Space selects, as in Explorer", "Space는 여기서 미리보기 · 탐색기처럼 고르기만 하려면 Ctrl+Space"),
    ("Ctrl+E here opens in an editor · to find by name: Ctrl+F", "Ctrl+E는 여기서 편집기로 열기 · 이름으로 찾기는 Ctrl+F"),
];

/// The habit tip for key `i`, if due: tips on (View > Show shortcut tips) and not told before (`seen` 0).
pub(crate) fn habit_tip(i: usize, seen: u8, on: bool, ko: bool) -> Option<String> {
    let (en, kr) = HABIT_TIPS.get(i)?;
    (on && seen == 0).then(|| if ko { kr } else { en }.to_string())
}

// ---------- start tips (IntelliJ's / VS Code's Tip of the Day, as one status line note): a key-only feature, once a start ----------

/// What a start tip needs to be any use right now (else it waits for a start where it is).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TipNeeds {
    Any,
    TwoPanes, // another pane to go to / compare with
    Tabs,     // tab strips on (View menu)
    Slash,    // the keyboard layout types '/' on VK_OEM_2 (quick find's key)
}

pub(crate) const START_N: usize = 13;
pub(crate) const START_SHOWN: u8 = 1; // its note went up once: never again
pub(crate) const START_USED: u8 = 2; // the key itself was used: no need to tell
/// (key, when it is any use, English, Korean): a key with no button of its own. Each key is in the
/// shortcut list (start_tips_are_listed) and its KeyRoute marks it used (keyboard.rs start_tip_of).
pub(crate) const START_TIPS: [(&str, TipNeeds, &str, &str); START_N] = [
    ("Alt+F7", TipNeeds::Any, "finds text inside the files of this folder and its subfolders", "이 폴더와 하위 폴더의 파일 내용에서 글자 찾기"),
    ("/", TipNeeds::Slash, "in the file list goes to an item as you type any part of its name", "파일 목록에서 이름 일부를 치면 그 항목으로 바로 감"),
    ("Ctrl+P", TipNeeds::TwoPanes, "goes to an open folder by typing part of its name", "열어 둔 폴더를 이름 일부로 찾아 그 패널로 감"),
    ("Ctrl+G", TipNeeds::Any, "goes to Downloads, Desktop, Recent files and other Windows folders", "다운로드·바탕 화면·최근 파일 같은 Windows 폴더로 바로 감"),
    ("Alt+PgDn", TipNeeds::Any, "goes to the next folder in the same parent folder", "같은 상위 폴더 안의 다음 폴더로 감"),
    ("Ctrl+Shift+V", TipNeeds::Any, "goes to the path on the clipboard", "클립보드에 복사한 경로로 바로 감"),
    ("Shift+F2", TipNeeds::TwoPanes, "selects the files that differ from another pane's folder", "다른 패널 폴더와 비교해 다른 파일을 선택"),
    ("Ctrl+`", TipNeeds::TwoPanes, "goes back to the pane you used before", "바로 전에 쓰던 패널로 돌아감"),
    ("Ctrl+Shift+T", TipNeeds::Tabs, "reopens the last closed tab", "마지막으로 닫은 탭을 다시 엶"),
    ("Ctrl+E", TipNeeds::Any, "opens the selected files in an editor instead of running them", "선택한 파일을 실행하지 않고 편집기로 엶"),
    ("Shift+F5", TipNeeds::Any, "makes copies of the selected items with the date added", "선택한 항목 옆에 날짜를 붙인 사본을 만듦"),
    ("Ctrl+Shift+I", TipNeeds::Any, "lists the status line's recent notes", "상태줄에 떴던 최근 알림을 다시 봄"),
    ("Ctrl+.", TipNeeds::Any, "shows just the few actions that fit the selected files", "고른 파일에 맞는 기능만 골라 보여 줌"),
];

/// What can be used at this start: the pane count, tabs on, '/' typed by the key quick find listens to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TipNow {
    pub(crate) panes: usize,
    pub(crate) tabs: bool,
    pub(crate) slash: bool,
}

/// The start tip due: tips on (View > Show shortcut tips), the first one in START_TIPS neither shown nor used whose
/// key does something here and now. None: tips off, or nothing left for this start.
pub(crate) fn next_start_tip(seen: &[u8; START_N], on: bool, now: TipNow) -> Option<usize> {
    let fits = |n: TipNeeds| match n {
        TipNeeds::Any => true,
        TipNeeds::TwoPanes => now.panes >= 2,
        TipNeeds::Tabs => now.tabs,
        TipNeeds::Slash => now.slash,
    };
    on.then(|| (0..START_N).find(|&i| seen[i] == 0 && fits(START_TIPS[i].1))).flatten()
}

/// The start tip's note: the key first, one sentence, then where every key is listed.
pub(crate) fn start_tip_text(i: usize, ko: bool) -> String {
    let (key, _, en, kr) = START_TIPS[i];
    if ko {
        format!("팁: {key} — {kr} (모든 단축키: Ctrl+/)")
    } else {
        format!("Tip: {key} {en} (all shortcuts: Ctrl+/)")
    }
}

// ---------- first start: each pane a different everyday folder (as Q-Dir, Directory Opus, Total Commander do) ----------

/// A Windows known folder a pane opens on the very first start (first_run_paths).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Seed {
    Documents,
    Downloads,
    Desktop,
}

/// Pane slots 1.. on a new install; None = This PC (as an empty path always was).
pub(crate) const FIRST_RUN: [Option<Seed>; 4] = [Some(Seed::Documents), Some(Seed::Downloads), Some(Seed::Desktop), None];

/// The paths of the first `n` pane slots on a new install (only the panes shown: hidden slots stay empty, so a
/// layout grown later opens them on This PC). `lookup` gives a folder's path when it is a local folder that is
/// there; otherwise, and for a folder an earlier slot already took (Desktop moved into Documents), the slot is ""
/// (This PC).
pub(crate) fn first_run_paths(n: usize, lookup: impl Fn(Seed) -> Option<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in 0..n.min(MAXP) {
        let p = FIRST_RUN.get(i).copied().flatten().and_then(&lookup).filter(|p| !p.is_empty()).unwrap_or_default();
        let taken = !p.is_empty() && out.iter().any(|o| o.eq_ignore_ascii_case(&p));
        out.push(if taken { String::new() } else { p });
    }
    out
}

pub(crate) fn even(n: usize) -> Vec<f64> {
    vec![1.0 / n as f64; n]
}

pub(crate) fn nums<T: std::str::FromStr>(v: &str) -> Vec<T> {
    v.split(',').filter_map(|x| x.trim().parse().ok()).collect()
}

/// One win_at= value: "<mon_sig>|l,t,r,b,max". The setup is digits, '-', ',' and ';' only; exactly five numbers.
pub(crate) fn place_parse(v: &str) -> Option<(String, [i32; 5])> {
    let (g, w) = v.trim().split_once('|')?;
    let ok = !g.is_empty() && g.chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | ',' | ';'));
    let n: Vec<i32> = w.split(',').map(|x| x.trim().parse().ok()).collect::<Option<_>>()?;
    Some((g.to_string(), n.try_into().ok()?)).filter(|_| ok)
}

pub(crate) fn join<T: Display>(v: &[T]) -> String {
    v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")
}

// Ratios from a hand-edited ini can be anything: wrong length, zero, negative, NaN, inf (f64 parses "inf",
// "NaN", "1e309"), or finite values whose sum overflows to inf -> fall back to equal.
pub(crate) fn fix(r: Vec<f64>, n: usize) -> Vec<f64> {
    if r.len() != n || r.iter().any(|x| !(x.is_finite() && *x > 0.0)) {
        return even(n);
    }
    let sum: f64 = r.iter().sum();
    if !sum.is_finite() {
        return even(n);
    }
    r.iter().map(|x| x / sum).collect()
}

// "2 × 2" for an even grid, "1 | 3" when the columns differ.
pub(crate) fn layout_label(h: &[usize]) -> String {
    match h.iter().all(|&n| n == h[0]) {
        true => format!("{} × {}", h[0], h.len()),
        false => h.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(" | "),
    }
}

// High contrast's highlight, then Windows' accent colour (followed and read), then the saved colour.
pub(crate) fn accent_pick(hc: Option<u32>, sys: Option<u32>, saved: u32) -> u32 {
    hc.or(sys).unwrap_or(saved)
}

impl Session {
    // The selection colour on screen: Windows' highlight under high contrast, else Windows' accent colour
    // when followed (and read), else the saved one.
    pub(crate) fn accent_now(&self) -> u32 {
        self.accent_in(hc_colors().map(|c| c.hl))
    }

    pub(crate) fn accent_in(&self, hc: Option<u32>) -> u32 {
        accent_pick(hc, self.accent_sys.then(|| sys_accent(self.dark)).flatten(), self.accent_saved())
    }

    // The theme's own selection colour, as in grids.ini (menu ticks, the colour picker's start).
    pub(crate) fn accent_saved(&self) -> u32 {
        if self.dark {
            self.accent_dark
        } else {
            self.accent
        }
    }

    /// The settings a new install starts with (its language aside, which is Windows'). Unlike Session::default(), what
    /// a grids.ini without the line means, it follows Windows' light/dark.
    pub(crate) fn new_install() -> Session {
        Session { follow: true, ..Session::default() }
    }

    pub(crate) fn panes(&self) -> usize {
        self.heights.iter().sum()
    }

    /// New layout with even splits.
    pub(crate) fn set_heights(&mut self, h: Vec<usize>) {
        self.colr = even(h.len());
        self.rowr = h.iter().map(|&n| even(n)).collect();
        self.heights = h;
        self.active = self.active.min(self.panes() - 1);
    }

    pub(crate) fn parse(text: &str) -> Session {
        // tabs= and fit_name= came later: a file without them reads as off, as it always did (the new-install default is on)
        let mut s = Session { tabs_on: false, fit_name: false, ..Session::default() };
        let mut rowr: Vec<Vec<f64>> = Vec::new();
        // Notepad's "UTF-8 with BOM" (or PowerShell 5's -Encoding UTF8) would otherwise hide the first key (win=)
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let slot = |p: char| k.strip_prefix(p).and_then(|n| n.parse::<usize>().ok()).filter(|&i| i < MAXP);
            match k {
                "win" => s.win = nums(v).try_into().ok(),
                // win_at=<mon_sig>|l,t,r,b,max ; a damaged line, a repeated setup or one past WIN_PLACES is dropped
                "win_at" => {
                    if let Some((g, w)) = place_parse(v) {
                        if s.places.len() < WIN_PLACES && !s.places.iter().any(|(h, _)| *h == g) {
                            s.places.push((g, w));
                        }
                    }
                }
                "side" => s.side = v.parse().unwrap_or(0),
                "side_dpi" => s.side_dpi = v.parse().unwrap_or(0),
                "cols" => {
                    let h: Vec<usize> = nums::<usize>(v).into_iter().take(4).map(|n| n.clamp(1, 4)).collect();
                    if !h.is_empty() {
                        s.heights = h;
                    }
                }
                // older ini: even rows x cols grid
                "grid" => {
                    if let [r, c] = nums::<usize>(v)[..] {
                        s.heights = vec![r.clamp(1, 4); c.clamp(1, 4)];
                    }
                }
                "colr" => s.colr = nums(v),
                "rowr" => rowr = v.split('|').map(nums).collect(),
                "active" => s.active = v.parse().unwrap_or(0),
                "accent" => s.accent = u32::from_str_radix(v.trim().trim_start_matches('#'), 16).unwrap_or(s.accent) & 0xFFFFFF,
                "accent_dark" => s.accent_dark = u32::from_str_radix(v.trim().trim_start_matches('#'), 16).unwrap_or(s.accent_dark) & 0xFFFFFF,
                "accent_sys" => s.accent_sys = v.trim() == "1",
                "dark" => s.dark = v.trim() == "1",
                "follow_theme" => s.follow = v.trim() == "1",
                "dblup" => s.dblup = v.trim() != "0",
                "tree" => s.tree = v.trim() != "0",
                "tree_quick" => s.tree_quick = v.trim() != "0",
                "hotkey" => s.hotkey = v.trim() != "0",
                "dialog_jump" => s.dlgjump = v.trim() != "0",
                "explorer_grab" => s.explorer_grab = v.trim() != "0",
                "follow_desktop" => s.bring_here = v.trim() != "0",
                "follow_monitor" => s.to_mouse = v.trim() != "0",
                "tray" => s.tray = v.trim() == "1",
                "tabs" => s.tabs_on = v.trim() == "1",
                "fit_name" => s.fit_name = v.trim() == "1",
                "ev_here" => s.ev_here = v.trim() == "1",
                "ev_sort" => s.ev_sort = ev_sort_ok(v.trim().parse().unwrap_or(1)),
                "ev_cols" => s.ev_cols = ev_cols_parse(v),
                "update_check" => s.updates = v.trim() != "0",
                "update_skip" => s.update_skip = v.trim().to_string(),
                "key_tips" => s.key_tips = v.trim() != "0",
                "key_tips_seen" => s.key_tips_seen = tips_seen_parse(v, TIP_LEARNED),
                "start_tips" => s.start_tips = tips_seen_parse(v, START_USED),
                "habit_tips" => s.habit_tips = tips_seen_parse(v, 1),
                "ctrl_hints" => s.ctrl_hints = v.trim() != "0",
                "last_item" => s.spot = v.trim() != "0",
                "net_refresh" => s.net_refresh = v.trim() != "0",
                "queue_copies" => s.queue_copies = v.trim() != "0",
                "ext_tab" => s.ext_tab = v.trim() != "0",
                "compact" => s.compact = v.trim() == "1",
                "big_buttons" => s.big_buttons = v.trim() == "1",
                "kind_ink" => s.kind_ink = v.trim() != "0",
                "dim_idle" => s.dim_idle = v.trim() == "1",
                "tc_keys" => s.tc_keys = v.trim() == "1",
                "fav_quick" => s.fav_quick = v.trim() == "1",
                "tone_light" => s.tone_light = v.trim() == "gray",
                "tone_dark" => s.tone_dark = v.trim() == "black",
                "text_size" => s.text_size = v.trim().parse().ok().filter(|p| TEXT_SIZES.contains(p)).unwrap_or(100),
                "qa_pin" if !v.trim().is_empty() => s.qa_pins.push(v.trim().to_string()),
                "lang" => s.ko = v.trim() == "ko",
                "session" => s.file = v.trim().to_string(),
                "fav" if !v.trim().is_empty() => s.favs.push(v.trim().to_string()),
                "rename_preset" if !v.trim().is_empty() => s.rn_presets.push(v.trim().to_string()),
                // older Grids skip it (no p/v/c/t slot key); anything but a full permutation is ignored
                "order" => {
                    let o: Vec<u8> = nums(v);
                    let mut sorted = o.clone();
                    sorted.sort();
                    if sorted.into_iter().eq(0..MAXP as u8) {
                        s.order = o;
                    }
                }
                "recent" if !v.trim().is_empty() && s.recent.len() < RECENT => s.recent.push(v.trim().to_string()),
                "addr_cmd" if !v.trim().is_empty() && s.cmd_hist.len() < CMD_HIST => s.cmd_hist.push(v.trim().to_string()),
                "filter_hist" if !v.trim().is_empty() && s.filter_hist.len() < FILTER_HIST => s.filter_hist.push(v.trim().to_string()),
                _ => {
                    if let Some(i) = slot('p') {
                        s.paths[i] = v.to_string();
                    } else if let (Some(i), [m, z]) = (slot('v'), &nums::<i32>(v)[..]) {
                        s.views[i] = (*m, *z);
                    } else if let Some(i) = slot('c') {
                        s.cols[i] = v.trim().to_string();
                    } else if let Some(i) = slot('b') {
                        // b3=1|C:\a|D:\b : current tab, then every tab's folder ('|' is never in a path)
                        let mut it = v.split('|');
                        let cur = it.next().and_then(|c| c.trim().parse::<usize>().ok()).unwrap_or(0);
                        let list: Vec<String> = it.filter(|p| !p.is_empty()).map(String::from).collect();
                        if list.len() > 1 {
                            s.tab[i] = cur.min(list.len() - 1);
                            s.tabs[i] = list;
                        }
                    } else if let Some(i) = slot('t') {
                        s.tints[i] = v.trim().parse().ok().filter(|&k| k <= 6).unwrap_or(0);
                    }
                }
            }
        }
        s.compact &= !s.big_buttons; // both in the file (edited by hand): Bigger buttons wins
        s.colr = fix(std::mem::take(&mut s.colr), s.heights.len());
        // one group per column; an older single group applies to every column
        let group = |c: usize| if rowr.len() == s.heights.len() { rowr.get(c) } else { rowr.first() };
        s.rowr = s.heights.iter().enumerate().map(|(c, &n)| fix(group(c).cloned().unwrap_or_default(), n)).collect();
        if s.active >= s.panes() {
            s.active = 0;
        }
        s
    }

    /// Compact spacing, or (`big`) Bigger buttons, on or off; one turned on turns the other off.
    pub(crate) fn flip_spacing(&mut self, big: bool) {
        (self.compact, self.big_buttons) = (!big && !self.compact, big && !self.big_buttons);
    }

    pub(crate) fn to_ini(&self) -> String {
        // a folder name can hold a line break (made on a share, a USB image, WSL): such a value is left out rather
        // than let its second half become a line of its own (session=, p0= ...) on the next start
        let one = |s: &str| !s.contains(['\r', '\n']);
        let mut o = String::new();
        if let Some(w) = self.win {
            o += &format!("win={}\n", join(&w));
        }
        for (g, w) in &self.places {
            o += &format!("win_at={g}|{}\n", join(w));
        }
        let rowr = self.rowr.iter().map(|r| join(r)).collect::<Vec<_>>().join("|");
        o += &format!("side={}\n", self.side);
        if self.side_dpi != 0 {
            o += &format!("side_dpi={}\n", self.side_dpi); // older Grids skip the key
        }
        o += &format!("cols={}\n", join(&self.heights));
        o += &format!("colr={}\nrowr={rowr}\nactive={}\n", join(&self.colr), self.active);
        o += &format!("accent={:06X}\naccent_dark={:06X}\naccent_sys={}\n", self.accent, self.accent_dark, self.accent_sys as u8);
        o += &format!("dark={}\n", self.dark as u8);
        o += &format!("follow_theme={}\n", self.follow as u8);
        o += &format!("dblup={}\ntree={}\ntree_quick={}\n", self.dblup as u8, self.tree as u8, self.tree_quick as u8);
        o += &format!("hotkey={}\n", self.hotkey as u8);
        o += &format!("dialog_jump={}\n", self.dlgjump as u8);
        o += &format!("explorer_grab={}\n", self.explorer_grab as u8);
        o += &format!("follow_desktop={}\n", self.bring_here as u8);
        o += &format!("follow_monitor={}\n", self.to_mouse as u8);
        o += &format!("tray={}\n", self.tray as u8);
        o += &format!("tabs={}\n", self.tabs_on as u8);
        o += &format!("fit_name={}\n", self.fit_name as u8); // older Grids skip the key
        o += &format!("ev_here={}\nev_sort={}\nupdate_check={}\n", self.ev_here as u8, self.ev_sort, self.updates as u8);
        if !self.update_skip.is_empty() && one(&self.update_skip) {
            o += &format!("update_skip={}\n", self.update_skip); // older Grids skip the key
        }
        if let Some(c) = self.ev_cols {
            o += &format!("ev_cols={:.4},{:.4},{:.4}\n", c[0], c[1], c[2]);
        }
        o += &format!("key_tips={}\n", self.key_tips as u8);
        if let Some(t) = tips_seen_text(&self.key_tips_seen) {
            o += &format!("key_tips_seen={t}\n");
        }
        if let Some(t) = tips_seen_text(&self.start_tips) {
            o += &format!("start_tips={t}\n"); // older Grids skip the key
        }
        if let Some(t) = tips_seen_text(&self.habit_tips) {
            o += &format!("habit_tips={t}\n"); // the same
        }
        o += &format!("ctrl_hints={}\n", self.ctrl_hints as u8);
        o += &format!("last_item={}\n", self.spot as u8); // older Grids skip the key
        o += &format!("net_refresh={}\n", self.net_refresh as u8); // the same
        o += &format!("queue_copies={}\n", self.queue_copies as u8); // the same
        o += &format!("ext_tab={}\n", self.ext_tab as u8); // the same
        if self.compact {
            o += "compact=1\n"; // only when on: off (the default) leaves grids.ini as it was; older Grids skip the key
        }
        if self.big_buttons {
            o += "big_buttons=1\n"; // the same
        }
        if !self.kind_ink {
            o += "kind_ink=0\n"; // only when off, the same way round
        }
        if self.dim_idle {
            o += "dim_idle=1\n"; // only when on, as compact
        }
        if self.tc_keys {
            o += "tc_keys=1\n"; // only when on, as compact
        }
        if self.fav_quick {
            o += "fav_quick=1\n"; // only when on, as compact
        }
        if self.tone_light {
            o += "tone_light=gray\n"; // only when not ivory, as compact
        }
        if self.tone_dark {
            o += "tone_dark=black\n"; // only when not charcoal, as compact
        }
        if self.text_size != 100 {
            o += &format!("text_size={}\n", self.text_size); // only when not Windows' size, as compact
        }
        o += &format!("lang={}\n", if self.ko { "ko" } else { "en" });
        if !self.file.is_empty() && one(&self.file) {
            o += &format!("session={}\n", self.file);
        }
        if !self.order.is_empty() {
            o += &format!("order={}\n", join(&self.order));
        }
        for f in self.favs.iter().filter(|f| one(f)) {
            o += &format!("fav={f}\n");
        }
        for p in self.qa_pins.iter().filter(|p| one(p)) {
            o += &format!("qa_pin={p}\n"); // older Grids skip the key
        }
        for r in self.recent.iter().filter(|r| one(r)) {
            o += &format!("recent={r}\n");
        }
        for c in self.cmd_hist.iter().filter(|c| one(c)) {
            o += &format!("addr_cmd={c}\n"); // older Grids skip the key
        }
        for f in self.filter_hist.iter().filter(|f| one(f)) {
            o += &format!("filter_hist={f}\n"); // older Grids skip the key
        }
        for p in self.rn_presets.iter().filter(|p| one(p)) {
            o += &format!("rename_preset={p}\n");
        }
        for i in 0..MAXP {
            if !self.paths[i].is_empty() && one(&self.paths[i]) {
                o += &format!("p{i}={}\n", self.paths[i]);
            }
            if self.views[i].0 != 0 {
                o += &format!("v{i}={},{}\n", self.views[i].0, self.views[i].1);
            }
            if !self.cols[i].is_empty() && one(&self.cols[i]) {
                o += &format!("c{i}={}\n", self.cols[i]);
            }
            if self.tints[i] != 0 {
                o += &format!("t{i}={}\n", self.tints[i]);
            }
            let tabs = self.tab_list(i);
            if tabs.len() > 1 && tabs.iter().all(|t| one(t)) {
                o += &format!("b{i}={}|{}\n", self.tab[i], tabs.join("|"));
            }
        }
        o
    }

    pub(crate) fn is_fav(&self, path: &str) -> bool {
        !path.is_empty() && self.favs.iter().any(|f| same_dir(f, path))
    }

    /// What goes into a named session file: no window position, no pointer to itself, no favourites (nor their Quick access pins), recent folders, commands or filters.
    pub(crate) fn snapshot(&self) -> String {
        // shortcut tips, Ctrl hints and Total Commander's keys are app-wide: a session file carries the default switches and no counts
        let (key_tips, key_tips_seen, start_tips, habit_tips, ctrl_hints) = (true, [0; TIP_N], [0; START_N], [0; HABIT_N], true);
        // the tree width is not part of a session's layout (take_layout), so no DPI for it either
        // nor the skipped update and the text size: this PC's, not the layout's
        Session { win: None, places: Vec::new(), side_dpi: 0, file: String::new(), favs: Vec::new(), qa_pins: Vec::new(), recent: Vec::new(), cmd_hist: Vec::new(), filter_hist: Vec::new(), order: Vec::new(), rn_presets: Vec::new(), key_tips, key_tips_seen, start_tips, habit_tips, ctrl_hints, tc_keys: false, text_size: 100, update_skip: String::new(), ..self.clone() }.to_ini()
    }

    /// Takes grid + folders from a named session; window position and sidebar width stay as they are.
    pub(crate) fn take_layout(&mut self, o: &Session) {
        (self.heights, self.colr, self.rowr) = (o.heights.clone(), o.colr.clone(), o.rowr.clone());
        (self.active, self.paths, self.views, self.cols) = (o.active, o.paths.clone(), o.views.clone(), o.cols.clone());
        self.tints = o.tints.clone();
        (self.tabs, self.tab) = (o.tabs.clone(), o.tab.clone());
        self.order.clear();
    }

    /// Slots i and j trade folders, views, columns and labels; the active pane goes with its slot.
    pub(crate) fn swap_slots(&mut self, i: usize, j: usize) {
        self.paths.swap(i, j);
        self.views.swap(i, j);
        self.cols.swap(i, j);
        self.tints.swap(i, j);
        self.tabs.swap(i, j);
        self.tab.swap(i, j);
        if self.active == i {
            self.active = j;
        } else if self.active == j {
            self.active = i;
        }
    }

    /// Slot i takes what slot order[i] held; an empty order leaves everything where it is.
    pub(crate) fn reorder(&mut self, order: &[u8]) {
        if order.len() != MAXP {
            return;
        }
        let old = self.clone();
        for (i, &k) in order.iter().enumerate() {
            let k = k as usize;
            (self.paths[i], self.views[i], self.cols[i], self.tints[i]) = (old.paths[k].clone(), old.views[k], old.cols[k].clone(), old.tints[k]);
            (self.tabs[i], self.tab[i]) = (old.tabs[k].clone(), old.tab[k]);
        }
    }
}

impl Session {
    /// Pane i's tabs as they are now: the current one is the folder on display. One tab when it has none.
    pub(crate) fn tab_list(&self, i: usize) -> Vec<String> {
        let mut t = self.tabs[i].clone();
        match self.tab[i] {
            k if t.len() > 1 && k < t.len() => t[k] = self.paths[i].clone(),
            _ => t = vec![self.paths[i].clone()],
        }
        t
    }

    /// Ctrl+T: a copy of the current tab right after it, made current. Nothing to browse, it is the same folder.
    pub(crate) fn add_tab(&mut self, i: usize) {
        let mut t = self.tab_list(i);
        let k = self.tab[i].min(t.len() - 1) + 1;
        t.insert(k, self.paths[i].clone());
        (self.tabs[i], self.tab[i]) = (t, k);
    }

    /// Ctrl+Enter / Ctrl+Shift+Enter in a file list: `paths` as new tabs right after the current one, in order
    /// (at most OPEN_TABS_MAX). `switch`: the first new one becomes current, its folder to browse to; otherwise
    /// the current tab and the folder on display stay (None). Nothing to open: nothing changes.
    pub(crate) fn open_tabs(&mut self, i: usize, paths: &[String], switch: bool) -> Option<String> {
        let paths = &paths[..paths.len().min(OPEN_TABS_MAX)];
        let first = paths.first()?.clone();
        let mut t = self.tab_list(i);
        let cur = self.tab[i].min(t.len() - 1);
        t.splice(cur + 1..cur + 1, paths.iter().cloned());
        (self.tabs[i], self.tab[i]) = (t, if switch { cur + 1 } else { cur });
        switch.then_some(first)
    }

    /// A folder from another app while a burst of them goes on (ext_open): a new tab at place k of pane i's list
    /// (at most its end), the current tab and the folder on display staying. False for a path no tab can keep.
    pub(crate) fn put_tab(&mut self, i: usize, k: usize, path: &str) -> bool {
        if !tab_path_ok(path) {
            return false;
        }
        let mut t = self.tab_list(i);
        let cur = self.tab[i].min(t.len() - 1);
        let k = k.min(t.len());
        t.insert(k, path.to_string());
        (self.tabs[i], self.tab[i]) = (t, if k <= cur { cur + 1 } else { cur });
        true
    }

    /// Ctrl+K / the tab menu's Duplicate: a copy of tab k right after it, made current. The folder to browse to,
    /// None when k was the current one (same folder) or there is no such tab.
    pub(crate) fn dup_tab(&mut self, i: usize, k: usize) -> Option<String> {
        let mut t = self.tab_list(i);
        if k >= t.len() {
            return None;
        }
        let cur = if t.len() > 1 { self.tab[i] } else { 0 };
        let to = t[k].clone();
        t.insert(k + 1, to.clone());
        (self.tabs[i], self.tab[i]) = (t, k + 1);
        (k != cur).then_some(to)
    }

    /// Tab k becomes current: the folder to browse to, None when it already is (or there is no such tab).
    pub(crate) fn pick_tab(&mut self, i: usize, k: usize) -> Option<String> {
        let t = self.tab_list(i);
        if k >= t.len() || k == self.tab[i] {
            return None;
        }
        let to = t[k].clone();
        (self.tabs[i], self.tab[i]) = (t, k);
        Some(to)
    }

    /// Ctrl+Shift+PgUp / PgDn, the tab menu's Move left / right: tab k trades places with its neighbour d (±1)
    /// away; the current tab follows its own entry. No browsing. False (nothing changes) past either end or with one tab.
    /// The raw entries swap (not tab_list's), so the current one's stale entry stays its own and paths[i] still shows it.
    pub(crate) fn move_tab(&mut self, i: usize, k: usize, d: i32) -> bool {
        let n = self.tabs[i].len();
        if n < 2 || self.tab[i] >= n || k >= n {
            return false;
        }
        let Some(j) = k.checked_add_signed(d as isize).filter(|&j| j < n && j != k) else { return false };
        self.tabs[i].swap(k, j);
        let cur = &mut self.tab[i];
        if *cur == k {
            *cur = j;
        } else if *cur == j {
            *cur = k;
        }
        true
    }

    /// Closes tab k; the last one stays. Closing the current one moves to its right neighbour (else its left):
    /// that folder to browse to.
    pub(crate) fn close_tab(&mut self, i: usize, k: usize) -> Option<String> {
        let cur = self.tab[i];
        let next = if k == cur { *close_order(k, self.tab_list(i).len()).first()? } else { cur };
        self.close_tab_to(i, k, next).filter(|_| k == cur)
    }

    /// Closes tab k and makes tab `next` current (its number before the close): that tab's folder. None, and nothing
    /// changes, for the last tab, no such tab, or k itself as `next`.
    pub(crate) fn close_tab_to(&mut self, i: usize, k: usize, next: usize) -> Option<String> {
        let mut t = self.tab_list(i);
        if t.len() < 2 || k >= t.len() || next == k {
            return None;
        }
        let to = t.get(next)?.clone();
        t.remove(k);
        (self.tabs[i], self.tab[i]) = if t.len() > 1 { (t, next - (next > k) as usize) } else { (Vec::new(), 0) };
        Some(to)
    }

    /// Ctrl+Shift+T: a closed tab's folder back as a tab at place `at` (0..=len; none or past the end: right after
    /// the current one), made current. The folder to browse to, None when it is the one on display already.
    pub(crate) fn reopen_tab(&mut self, i: usize, at: Option<usize>, path: &str) -> Option<String> {
        let mut t = self.tab_list(i);
        let cur = if t.len() > 1 { self.tab[i].min(t.len() - 1) } else { 0 };
        let k = at.filter(|&k| k <= t.len()).unwrap_or(cur + 1);
        t.insert(k, path.to_string());
        (self.tabs[i], self.tab[i]) = (t, k);
        (!same_dir(path, &self.paths[i])).then(|| path.to_string())
    }
}

/// Where closing current tab k of n may go, best first: the right neighbour (else the left), then the nearest others.
/// Numbers before the close.
pub(crate) fn close_order(k: usize, n: usize) -> Vec<usize> {
    let mut v: Vec<usize> = (0..n).filter(|&j| j != k).collect();
    v.sort_by_key(|&j| (j.abs_diff(k), j < k));
    v
}

/// Panes i and j trade places in the current state and in the save baseline (so the two still line up pane
/// by pane); the current order notes the move, which the session file doesn't know about.
pub(crate) fn swap_in(cur: &mut Session, base: Option<&mut Session>, i: usize, j: usize) {
    cur.swap_slots(i, j);
    if let Some(b) = base {
        b.swap_slots(i, j);
    }
    if cur.order.is_empty() {
        cur.order = (0..MAXP as u8).collect();
    }
    cur.order.swap(i, j);
    if !moved(&cur.order) {
        cur.order.clear();
    }
}

/// A layout change moved panes (slot j now shows what slot perm[j] held): as swap_in, for any permutation.
pub(crate) fn permute_in(cur: &mut Session, base: Option<&mut Session>, perm: &[usize; MAXP]) {
    let p = perm.map(|k| k as u8);
    for s in std::iter::once(&mut *cur).chain(base) {
        let act = s.active;
        s.reorder(&p);
        s.active = perm.iter().position(|&k| k == act).unwrap_or(0);
    }
    if cur.order.is_empty() {
        cur.order = (0..MAXP as u8).collect();
    }
    cur.order = p.iter().map(|&k| cur.order[k as usize]).collect();
    if !moved(&cur.order) {
        cur.order.clear();
    }
}

/// Ctrl+`'s previous pane after a layout change (slot j now shows what slot perm[j] held): the slot it moved to,
/// or none once that is past the new pane count `n` (its cell went).
pub(crate) fn prev_after_perm(prev: Option<usize>, perm: &[usize; MAXP], n: usize) -> Option<usize> {
    prev.and_then(|k| perm.iter().position(|&p| p == k)).filter(|&j| j < n)
}

fn moved(order: &[u8]) -> bool {
    order.iter().enumerate().any(|(k, &o)| k != o as usize)
}

/// Tree width `side` measured at DPI `from`, at DPI `to`. Rounded, so 96 to 120 and back does not drift a pixel,
/// and in i64, so a huge saved width cannot overflow. An unknown DPI (0) leaves it as it is.
pub(crate) fn side_at(side: i32, from: i32, to: i32) -> i32 {
    if from <= 0 || to <= 0 {
        return side;
    }
    let (s, f, t) = (side as i64, from as i64, to as i64);
    let v = if s >= 0 { (2 * s * t + f) / (2 * f) } else { -((-2 * s * t + f) / (2 * f)) };
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// The DPI grids.ini's tree width was saved at: its side_dpi=, else (an older ini) the DPI of the monitor its last
/// window position lies on (`win_dpi`), else not known.
pub(crate) fn side_from(side_dpi: i32, win_dpi: Option<i32>) -> Option<i32> {
    let ok = |d: i32| (48..=960).contains(&d);
    if ok(side_dpi) {
        Some(side_dpi)
    } else {
        win_dpi.filter(|&d| ok(d))
    }
}

/// Startup tree width at `made`, the DPI of the monitor the window is created on, before it moves (hidden) to its
/// saved place, whose WM_DPICHANGED (side_at) takes it back to `from`'s. 0 or less: the default 240 DIP at `made`.
/// A width blown up by older starts (each multiplied it by the DPI ratio) is held to 1200 DIP of the DPI it was saved at.
pub(crate) fn start_side(side: i32, from: Option<i32>, made: i32) -> i32 {
    if side <= 0 {
        return 240 * made / 96;
    }
    let from = from.unwrap_or(made);
    side_at(side.min(1200 * from / 96), from, made)
}

/// The save dot: panes moved away from where the session file has them, or a layout change.
pub(crate) fn session_dirty(cur: &Session, base: Option<&Session>) -> bool {
    moved(&cur.order) || base.is_some_and(|b| layout_differs(cur, b))
}

/// Baseline at startup: the session file as saved, put into the panes' current order. No file, or an
/// unreadable one: the current state, and the order alone keeps the dot on.
pub(crate) fn startup_base(cur: &Session, saved: Option<&str>) -> Session {
    match saved {
        Some(t) => {
            let mut b = Session::parse(t);
            b.reorder(&cur.order);
            b
        }
        None => cur.clone(),
    }
}

/// Layout changes worth a save prompt: grid, split ratios, view modes. Folder changes don't count.
pub(crate) fn layout_differs(cur: &Session, base: &Session) -> bool {
    let near = |x: &[f64], y: &[f64]| x.len() == y.len() && x.iter().zip(y).all(|(a, b)| (a - b).abs() < 0.005);
    cur.heights != base.heights
        || !near(&cur.colr, &base.colr)
        || cur.rowr.iter().zip(&base.rowr).any(|(a, b)| !near(a, b))
        || (0..cur.panes()).any(|i| base.views[i].0 != 0 && cur.views[i] != base.views[i])
        || (0..cur.panes()).any(|i| !base.cols[i].is_empty() && cur.cols[i] != base.cols[i])
        || (0..cur.panes()).any(|i| cur.tints[i] != base.tints[i])
}

// "X:…", any case: the upper-case letter and what follows the ':'. None for \\server, ::{GUID}, "1:\", "가:\".
// The one rule the drive checks build on (drive_root, drive_of, drive_bit, drive_path, disk_folder …); each then
// says what may follow the ':'. Bytes first: the first two are ASCII, so [2..] is on a character boundary.
pub(crate) fn drive_letter(p: &str) -> Option<(u8, &str)> {
    match p.as_bytes() {
        [c, b':', ..] if c.is_ascii_alphabetic() => Some((c.to_ascii_uppercase(), &p[2..])),
        _ => None,
    }
}

// Drives, folders and shares; not shell places like This PC or the Recycle Bin, whose columns are their own.
pub(crate) fn is_fs(path: &str) -> bool {
    path.get(1..3) == Some(":\\") || path.starts_with(r"\\")
}

// Address bar crumbs of a parsing name: (shown name, folder to go to), drive or \\server\share first.
// Shell places (This PC ...) have none.
pub(crate) fn crumbs(parse: &str) -> Vec<(String, String)> {
    if !is_fs(parse) {
        return Vec::new();
    }
    let (root, go, rest) = match parse.strip_prefix(r"\\") {
        Some(unc) => {
            let mut it = unc.splitn(3, '\\');
            let root = format!(r"\\{}", it.by_ref().take(2).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\\"));
            (root.clone(), root, it.next().unwrap_or(""))
        }
        None => (parse[..2].to_string(), parse[..3].to_string(), &parse[3..]),
    };
    let mut path = root.clone();
    let mut out = vec![(root, go)];
    for part in rest.split('\\').filter(|p| !p.is_empty()) {
        path = format!(r"{path}\{part}");
        out.push((part.to_string(), path.clone()));
    }
    out
}

// Crumb widths `w` into `avail` px: (first crumb shown, '…' shown, width of the last).
// All of it when it fits; else the current folder (cut to fit), then parents nearest first, keeping room for '…'.
pub(crate) fn crumb_fit(w: &[i32], avail: i32, sep: i32, ell: i32, min: i32) -> (usize, bool, i32) {
    let n = w.len();
    if n == 0 || avail < min {
        return (n, false, 0);
    }
    if w.iter().sum::<i32>() + sep * (n as i32 - 1) <= avail {
        return (0, false, w[n - 1]);
    }
    let last = w[n - 1].min(avail);
    let (mut first, mut used) = (n - 1, last);
    for k in (0..n - 1).rev() {
        if used + w[k] + sep + if k > 0 { ell + sep } else { 0 } > avail {
            break;
        }
        used += w[k] + sep;
        first = k;
    }
    (first, first > 0 && used + ell + sep <= avail, last)
}

// crumb_fit with room kept for a '›' after the current folder (its subfolders), when that still leaves `min`.
// Shell places and fields too narrow for it lay out exactly as before. (first, '…' shown, last width, tail '›')
pub(crate) fn crumb_fit_tail(w: &[i32], avail: i32, sep: i32, ell: i32, min: i32, fs: bool) -> (usize, bool, i32, bool) {
    let tail = fs && avail - sep >= min;
    let (first, more, last) = crumb_fit(w, if tail { avail - sep } else { avail }, sep, ell, min);
    (first, more, last, tail)
}

pub(crate) const RECENT: usize = 20;

// A pane moving from `old` to `new` puts both at the front of the recent list. Coming back to the folder it
// already holds (session restore, theme/language rebuild, refresh) is no visit; neither is a fresh pane or a shell place.
pub(crate) fn visit(list: &mut Vec<String>, old: &str, new: &str) {
    if old.is_empty() || same_dir(old, new) || !is_fs(new) {
        return;
    }
    for p in [old, new].into_iter().filter(|p| is_fs(p)) {
        list.retain(|x| !same_dir(x, p));
        list.insert(0, p.to_string());
    }
    list.truncate(RECENT);
}

pub(crate) const CMD_HIST: usize = 30;
pub(crate) const FILTER_HIST: usize = 20;

// A command run from an address bar goes to the front of the command history, once. One typed after a space is
// left out (bash's ignorespace): the way to keep a password on the command line out of grids.ini.
pub(crate) fn remember_cmd(list: &mut Vec<String>, raw: &str) {
    remember_typed(list, raw, CMD_HIST);
}

// remember_cmd's rule for a list of `max`: the name filters used too (FILTER_HIST).
pub(crate) fn remember_typed(list: &mut Vec<String>, raw: &str, max: usize) {
    let text = raw.trim();
    if text.is_empty() || raw.starts_with(char::is_whitespace) {
        return;
    }
    list.retain(|x| x != text);
    list.insert(0, text.to_string());
    list.truncate(max);
}

// The recent menu of a pane: everything but the folder it shows.
pub(crate) fn recent_items(list: &[String], cur: &str) -> Vec<String> {
    list.iter().filter(|p| !same_dir(p, cur)).cloned().collect()
}

// Address bar text that names no path and runs nothing: the recent (newest first), then favourite folder whose
// name is it, else starts with it, else holds it, else has its Korean initials (name_has); never the folder on display.
// Like zoxide's `z name`.
pub(crate) fn jump_pick<'a>(q: &str, recent: &'a [String], favs: &'a [String], cur: &str) -> Option<&'a str> {
    let q = q.trim().to_lowercase();
    if q.is_empty() || q.contains(['\\', '/', ':', '"']) {
        return None;
    }
    let score = |p: &str| {
        let n = short_name(p).to_lowercase();
        if n == q { Some(0) } else if n.starts_with(&q) { Some(1) } else if n.contains(&q) { Some(2) } else { name_has(&n, &q).then_some(3) }
    };
    let all = recent.iter().chain(favs).filter(|p| is_fs(p) && !same_dir(p, cur));
    all.filter_map(|p| Some((score(p)?, p.as_str()))).min_by_key(|(s, _)| *s).map(|(_, p)| p)
}

// Enter in the address bar fell through (`done` None): a jump only if the text named no path at all;
// a path that resolved but wouldn't open just beeps.
pub(crate) fn addr_jumps(done: Option<bool>, resolved: bool) -> bool {
    done.is_none() && !resolved
}

// A view's columns: visible ones in order with their widths, then the sort columns, each property as
// "format GUID/property id": "GUID/pid=width,...;GUID/pid=direction,...".
pub(crate) fn cols_text(cols: &[(PROPERTYKEY, u32)], sort: &[(PROPERTYKEY, i32)]) -> String {
    let key = |k: &PROPERTYKEY| format!("{:?}/{}", k.fmtid, k.pid);
    let cols: Vec<String> = cols.iter().map(|(k, w)| format!("{}={w}", key(k))).collect();
    let sort: Vec<String> = sort.iter().map(|(k, d)| format!("{}={d}", key(k))).collect();
    format!("{};{}", cols.join(","), sort.join(","))
}

pub(crate) fn parse_cols(t: &str) -> (Vec<(PROPERTYKEY, u32)>, Vec<(PROPERTYKEY, i32)>) {
    fn items<T: std::str::FromStr>(s: &str) -> Vec<(PROPERTYKEY, T)> {
        let item = |e: &str| {
            let (k, v) = e.split_once('=')?;
            let (g, pid) = k.split_once('/')?;
            Some((PROPERTYKEY { fmtid: GUID::try_from(g).ok()?, pid: pid.parse().ok()? }, v.parse().ok()?))
        };
        s.split(',').filter_map(item).collect()
    }
    let (cols, sort) = t.split_once(';').unwrap_or((t, ""));
    (items(cols), items(sort))
}

// Sort key pressed again on the column already on top: the other way round; else that key's own first direction.
pub(crate) fn sort_next(cur: Option<(PROPERTYKEY, i32)>, want: PROPERTYKEY, first_dir: i32) -> i32 {
    match cur {
        Some((k, d)) if k == want => if d < 0 { 1 } else { -1 },
        _ => first_dir,
    }
}

// `text` (cols_text) sorted by one column; the columns and widths half stays as it is, character for character.
pub(crate) fn with_sort(text: &str, key: PROPERTYKEY, dir: i32) -> String {
    let cols = text.split_once(';').map_or(text, |c| c.0);
    format!("{cols}{}", cols_text(&[], &[(key, dir)]))
}

// `text` (cols_text) with column `key` put last, that many pixels wide (one already there stays as it is), or with None
// taken out (never the name's); the other columns' order and widths and the sort stay.
pub(crate) fn with_col(text: &str, key: PROPERTYKEY, add: Option<u32>) -> String {
    let (mut cols, sort) = parse_cols(text);
    match add {
        Some(w) if cols.iter().all(|c| c.0 != key) => cols.push((key, w)),
        None if key != SORT_KEYS[0].0 => cols.retain(|c| c.0 != key),
        _ => {}
    }
    cols_text(&cols, &sort)
}

/// The fitted name column's width: what `others` px of other columns leave of a list `client` px wide, at least 160 DIP
/// (a narrower pane scrolls sideways).
pub(crate) fn name_col_w(client: i32, others: u32, dpi: i32) -> u32 {
    (client.max(0) as u32).saturating_sub(others).max(160 * dpi.max(0) as u32 / 96)
}

/// `text` (cols_text) with the name column `w` px wide; everything else in it stays, also when it has no such column.
pub(crate) fn with_name_w(text: &str, w: u32) -> String {
    let (mut cols, sort) = parse_cols(text);
    match cols.iter_mut().find(|c| c.0 == SORT_KEYS[0].0) {
        Some(c) => c.1 = w,
        None => return text.to_string(),
    }
    cols_text(&cols, &sort)
}

/// Columns just `read` from a list with its name column fitted, that width as in `kept`; as read when `kept` has none.
pub(crate) fn keep_name_w(read: &str, kept: &str) -> String {
    let w = parse_cols(kept).0.iter().find(|c| c.0 == SORT_KEYS[0].0).map(|c| c.1);
    w.map_or_else(|| read.to_string(), |w| with_name_w(read, w))
}

// Existing relative paths become absolute; shell names like ::{GUID} pass through.
pub(crate) fn resolve(p: String) -> String {
    match Path::new(&p).exists() {
        true => std::path::absolute(&p).map(|x| x.to_string_lossy().into_owned()).unwrap_or(p),
        false => p,
    }
}

/// One command-line argument in quotes, read back unchanged by Windows' argument rules:
/// backslashes before a quote and at the end are doubled, so "D:\\" keeps its closing quote.
/// Used for both the jump list's arguments and WinMerge's.
pub(crate) fn quote_arg(s: &str) -> String {
    let (mut o, mut bs) = (String::from("\""), 0);
    for c in s.chars() {
        if c == '\\' {
            bs += 1;
            continue;
        }
        let n = if c == '"' { bs * 2 + 1 } else { bs };
        o.push_str(&"\\".repeat(n));
        o.push(c);
        bs = 0;
    }
    o.push_str(&"\\".repeat(bs * 2));
    o.push('"');
    o
}

/// This running exe's full path, as written to the registry (Run key, Explorer's menu).
pub(crate) fn this_exe() -> Option<String> {
    std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned())
}

/// Same folder, ignoring case (any script's letters) and a trailing backslash (C:\x vs c:\X\).
/// dir_key (paste.rs) is the same rule as a key; this one doesn't allocate.
pub(crate) fn same_dir(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim_end_matches('\\'), b.trim_end_matches('\\'));
    a.chars().flat_map(char::to_lowercase).eq(b.chars().flat_map(char::to_lowercase))
}

/// Where folder p is already open: panes[i] = (tab list, current tab) of each live pane, from `active` on.
/// A pane showing it comes first, then a tab behind of one. (pane, tab) or None.
pub(crate) fn open_at(p: &str, panes: &[Option<(Vec<String>, usize)>], active: usize) -> Option<(usize, usize)> {
    let n = panes.len().max(1);
    let order = || (0..n).map(|k| (active + k) % n).filter_map(|i| Some((i, panes.get(i)?.as_ref()?)));
    let shown = order().find(|(_, (t, cur))| t.get(*cur).is_some_and(|c| same_dir(c, p))).map(|(i, (_, cur))| (i, *cur));
    shown.or_else(|| order().find_map(|(i, (t, _))| Some((i, t.iter().position(|c| same_dir(c, p))?))))
}

pub(crate) fn is_session_file(p: &Path) -> bool {
    // .qdr: sessions saved before the rename
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case("grids") || x.eq_ignore_ascii_case("qdr"))
}

// A lone session-file argument means "load this session" (a file to show selected never does: `/select,x.grids`).
pub(crate) fn session_arg(args: &[String]) -> Option<&str> {
    match args {
        [f] if is_session_file(Path::new(f)) && strip_ci(f, SELECT).is_none() => Some(f),
        _ => None,
    }
}

/// Explorer's "show this file selected in its folder" (`explorer.exe /select,C:\a\b.txt`). Also the mark the
/// starting grids.exe puts on such a file before handing it on, so the window that opens it never looks at the disk.
pub(crate) const SELECT: &str = "/select,";

/// Files Explorer browses into like folders: given plain (not `/select,`) they open as before, not selected.
const OPENS_AS_FOLDER: [&str; 7] = ["zip", "cab", "7z", "rar", "tar", "search-ms", "library-ms"];

/// `s` without the leading `pre`, compared without case.
pub(crate) fn strip_ci<'a>(s: &'a str, pre: &str) -> Option<&'a str> {
    s.get(..pre.len()).filter(|h| h.eq_ignore_ascii_case(pre)).map(|_| &s[pre.len()..])
}

/// The command line as grids.exe was started with it → what it hands on (to itself, or to the running window):
/// full paths (as resolve), and a file to show selected as `/select,<full path>`. Takes Explorer's
/// `/select,X` and `/select, X`, drops its `/n,` and `/e,`; a plain file path is shown selected too (a file dropped
/// on a Grids shortcut, a launcher's "open containing folder"), except a session file (loads, alone) and a file
/// the shell browses like a folder (OPENS_AS_FOLDER: archives, saved searches, libraries). A `/select,` path that isn't there is handed on plain: its nearest folder above opens.
/// Files in one folder share one pane. Folder-link arguments (FOLDER_FLAG) are folders only, as before; Send to's
/// (SEND_FLAG) are only made full paths too, no `/select,` (they are copied, not shown).
/// look(path) = (full path, Some(is folder) or None when not there).
pub(crate) fn file_args(args: Vec<String>, look: impl Fn(&str) -> (String, Option<bool>)) -> Vec<String> {
    if args.first().is_some_and(|a| a == FOLDER_FLAG || a == SEND_FLAG) {
        return args.into_iter().map(|a| if a == FOLDER_FLAG || a == SEND_FLAG { a } else { look(&a).0 }).collect();
    }
    let mut out: Vec<String> = Vec::new();
    let mut it = args.into_iter();
    while let Some(mut a) = it.next() {
        while let Some(r) = strip_ci(&a, "/n,").or_else(|| strip_ci(&a, "/e,")) {
            a = r.trim_start().to_string();
        }
        if a.is_empty() || a.eq_ignore_ascii_case("/n") || a.eq_ignore_ascii_case("/e") {
            continue;
        }
        let (p, sel) = match strip_ci(&a, SELECT) {
            Some(r) if r.trim().is_empty() => match it.next() {
                Some(n) => (n, true),
                None => break,
            },
            Some(r) => (r.to_string(), true),
            None => (a, false),
        };
        let (path, kind) = look(p.trim().trim_matches('"'));
        let ext = |x: &str| Path::new(&path).extension().is_some_and(|e| e.eq_ignore_ascii_case(x));
        let mark = match (sel, kind) {
            (true, k) => k.is_some(), // Explorer shows a folder, too, selected in the one above it
            (false, Some(false)) => !is_session_file(Path::new(&path)) && !OPENS_AS_FOLDER.iter().any(|x| ext(x)),
            (false, _) => false,
        };
        let Some((dir, _)) = split_file(&path).filter(|_| mark) else {
            out.push(path);
            continue;
        };
        if !out.iter().any(|o| strip_ci(o, SELECT).and_then(split_file).is_some_and(|(d, _)| same_dir(&d, &dir))) {
            out.push(format!("{SELECT}{path}"));
        }
    }
    out
}

/// The window's side of file_args: each `/select,` file becomes its folder (what the pane opens), and the first
/// argument's file is returned as (folder, name) to select there. Only that one: a pane at a time is picked
/// (show_in_pane), and the first argument's pane keeps the focus. No disk access.
pub(crate) fn take_pick(args: &mut [String]) -> Option<(String, String)> {
    let mut pick = None;
    for (k, a) in args.iter_mut().enumerate() {
        let Some(p) = strip_ci(a, SELECT).map(str::to_string) else { continue };
        match split_file(&p) {
            Some((dir, name)) => {
                if k == 0 {
                    pick = Some((dir.clone(), name));
                }
                *a = dir;
            }
            None => *a = p,
        }
    }
    pick
}

// `grids.exe A B C` opens the paths in pane order, growing the grid if needed.
pub(crate) fn apply_args(s: &mut Session, args: Vec<String>) {
    if args.is_empty() {
        return;
    }
    let n = args.len().min(MAXP);
    for (i, p) in args.into_iter().take(MAXP).enumerate() {
        s.paths[i] = p;
    }
    if n > s.panes() {
        let c = (n as f64).sqrt().ceil() as usize;
        s.set_heights(vec![n.div_ceil(c); c]);
    }
    s.active = 0;
}

// The first start's command line. A lone session file brings its layout and becomes the file Ctrl+S saves to,
// as when a running Grids is handed one (load_session_file). One that can't be read, or isn't a Grids session
// (an empty file, Q-Dir's own .qdr: no layout line, looks_like_session), changes nothing: false.
// A file to show selected (file_args) opens its folder; that file comes back to be picked once the pane is up.
pub(crate) fn startup_args(s: &mut Session, mut args: Vec<String>, read: impl Fn(&str) -> Option<String>) -> (bool, Option<(String, String)>) {
    let folders = take_folder_flag(&mut args); // a jump-list folder link: folders only, even one named like a session file
    if let Some(f) = session_arg(&args).filter(|_| !folders) {
        let Some(t) = read(f).filter(|t| looks_like_session(t)) else {
            return (false, None);
        };
        s.take_layout(&Session::parse(&t));
        s.file = f.to_string();
        return (true, None);
    }
    let pick = take_pick(&mut args);
    apply_args(s, args);
    (true, pick)
}

// The first start's folders handed over by another app ("Open in Grids", folders set to open in Grids, a jump-list
// folder) with pane tabs and View > Open folders from other apps in a new tab on: the saved panes stay, the folders
// open as new tabs after the active pane's current one, the first of them current. How many were put; None when it
// isn't such a start (startup_args takes it, as before). A first folder already in a saved pane or tab (open_at)
// makes that pane and tab current instead, the rest new tabs behind it. Returns (new tabs put, the place in the
// active pane's tab list where the burst's next folder goes).
pub(crate) fn startup_tabs(s: &mut Session, args: &[String]) -> Option<(usize, usize)> {
    if !(s.tabs_on && s.ext_tab) || args.first().map(String::as_str) != Some(FOLDER_FLAG) {
        return None;
    }
    let paths: Vec<String> = args[1..].iter().filter(|p| tab_path_ok(p)).cloned().collect();
    let first = paths.first()?;
    let n = s.panes();
    let panes: Vec<Option<(Vec<String>, usize)>> = (0..n)
        .map(|i| {
            let t = s.tab_list(i);
            let cur = s.tab[i].min(t.len() - 1);
            Some((t, cur))
        })
        .collect();
    if let Some((i, k)) = open_at(first, &panes, s.active.min(n - 1)) {
        let t = s.tab_list(i);
        s.paths[i] = t[k].clone();
        if t.len() > 1 {
            (s.tabs[i], s.tab[i]) = (t, k); // the tab it was on keeps its folder
        }
        s.active = i;
        // open_tabs(.., false) keeps the current tab and the folder on display
        let put = paths[1..].len().min(OPEN_TABS_MAX);
        s.open_tabs(i, &paths[1..], false);
        return Some((put, k + 1 + put));
    }
    let i = s.active.min(n - 1);
    // open_tabs leaves paths[i] alone and tab_list writes it over the current tab: the new folder goes there too
    s.paths[i] = s.open_tabs(i, &paths, true)?;
    s.active = i;
    let put = paths.len().min(OPEN_TABS_MAX);
    Some((put, s.tab[i] + put))
}

// The theme to switch to when following Windows: only when on, Windows says, and it differs from now.
pub(crate) fn theme_target(follow: bool, sys: Option<bool>, cur: bool) -> Option<bool> {
    sys.filter(|&d| follow && d != cur)
}

pub(crate) fn ini_path() -> PathBuf {
    std::env::current_exe().unwrap_or_default().with_file_name("grids.ini")
}

// grids.ini in `dir`, else qdir.ini (settings from before the rename), else None for defaults.
// Only "not there" falls through: a locked or unreadable grids.ini is an error, so it is never replaced by defaults.
pub(crate) fn load_ini(dir: &Path) -> std::io::Result<Option<String>> {
    for name in ["grids.ini", "qdir.ini"] {
        match std::fs::read(dir.join(name)) {
            Ok(b) => return Ok(Some(String::from_utf8_lossy(&b).into_owned())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

/// Next to grids.ini: the last good one, copied before a save writes over it (ini_backup).
pub(crate) const INI_BAK: &str = "grids.ini.bak";

/// A grids.ini the disk lost (power gone, a USB drive pulled): a NUL in it, or not one `key=value` line. Kept this
/// narrow so a file cut down by hand ("dark=1" alone) still counts as the user's.
pub(crate) fn ini_damaged(text: &str) -> bool {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let key = |k: &str| k.starts_with(|c: char| c.is_ascii_alphabetic()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    text.contains('\0') || !text.lines().any(|l| l.split_once('=').is_some_and(|(k, _)| key(k)))
}

/// load_ini for the start: a damaged grids.ini gives the text of a good grids.ini.bak instead (true). No grids.ini at
/// all stays a new install (deleting it is how to start over). A backup that is there but can't be read is an error
/// (Retry / Cancel): going on with defaults would soon write them over it.
pub(crate) fn load_ini_or_bak(dir: &Path) -> std::io::Result<(Option<String>, bool)> {
    let text = load_ini(dir)?;
    // qdir.ini's text (no grids.ini) isn't judged
    if !text.as_deref().is_some_and(ini_damaged) || !dir.join("grids.ini").try_exists()? {
        return Ok((text, false));
    }
    match std::fs::read(dir.join(INI_BAK)).map(|b| String::from_utf8_lossy(&b).into_owned()) {
        Ok(b) if !ini_damaged(&b) && looks_like_session(&b) => Ok((Some(b), true)),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(std::io::Error::new(e.kind(), format!("{INI_BAK}: {e}"))),
        _ => Ok((text, false)),
    }
}

/// Copies the grids.ini at `path` to grids.ini.bak if it is a good one; a damaged one never replaces the backup.
/// A failure is let go: the save that follows matters more.
pub(crate) fn ini_backup(path: &Path) {
    if let Some(t) = std::fs::read_to_string(path).ok().filter(|t| !ini_damaged(t) && looks_like_session(t)) {
        _ = write_ini(&path.with_file_name(INI_BAK), &t);
    }
}

// Write next to `path` and swap it in, so a cut-off write never leaves half an ini; on failure the old file stays.
// On failure it tells whether grids.ini.tmp itself could not be made (true: the folder takes no new file)
// or a later step failed (false: writing it, or swapping it in while something holds grids.ini).
pub(crate) fn write_ini(path: &Path, text: &str) -> std::result::Result<(), (bool, std::io::Error)> {
    use std::io::Write;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let mut f = std::fs::File::create(&tmp).map_err(|e| (true, e))?;
    let r = f.write_all(text.as_bytes()).and_then(|_| f.sync_all());
    drop(f);
    let r = r.and_then(|_| std::fs::rename(&tmp, path));
    if r.is_err() {
        _ = std::fs::remove_file(&tmp);
    }
    r.map_err(|e| (false, e))
}

// A named session (.grids) saved like grids.ini: written to "<name>.grids.tmp" and swapped in, so a full disk or a
// drive that goes mid-write leaves the saved file as it was. Only when that folder takes no new file (nothing
// written yet) is it written in place as before, so a file that may be changed in a folder that takes no new
// ones still saves. On failure: true = the file that was there before is untouched (the swap way failed).
pub(crate) fn write_session_file(path: &Path, text: &str) -> std::result::Result<(), (bool, std::io::Error)> {
    let was = path.is_file();
    match write_ini(path, text) {
        Ok(()) => Ok(()),
        Err((true, _)) => std::fs::write(path, text).map_err(|e| (false, e)),
        Err((false, e)) => Err((was, e)),
    }
}

pub(crate) fn sessions_dir() -> PathBuf {
    ini_path().with_file_name("sessions")
}

pub(crate) fn human(b: u64) -> String {
    let (mut v, mut k) = (b as f64, 0);
    // step up at 1023.95, not 1024: anything below that constant prints "1023.9" and anything at or above
    // it becomes "1.0" of the next unit, so "1024.0 KB/MB/GB" never shows (bytes are whole, so 1024 B is still 1.0 KB)
    while v >= 1023.95 && k < 4 {
        v /= 1024.0;
        k += 1;
    }
    match k {
        0 => format!("{b} B"),
        _ => format!("{v:.1} {}", ["", "KB", "MB", "GB", "TB"][k]),
    }
}

/// The ';' pieces of a filter as typed, or of its spec: whether a '!' leads it (names left out, as in Everything and
/// VS Code), and the rest. Only the first '!' counts ("!!x" leaves out "!x"); one with nothing after it yet is no piece.
fn pieces(text: &str) -> impl Iterator<Item = (bool, &str)> {
    let parts = text.split(';').map(str::trim);
    parts.map(|t| t.strip_prefix('!').map_or((false, t), |r| (true, r.trim_start()))).filter(|p| !p.1.is_empty())
}

/// "pdf; *.txt; !draft" -> "*pdf*;*.txt;!*draft*": plain words match anywhere in the name. PathMatchSpec knows no '!':
/// spec_takes reads it.
pub(crate) fn filter_spec(text: &str) -> String {
    let spec = |(not, t): (bool, &str)| {
        let t = if t.contains(['*', '?']) { t.to_string() } else { format!("*{t}*") };
        if not { format!("!{t}") } else { t }
    };
    pieces(text).map(spec).collect::<Vec<_>>().join(";")
}

/// Those pieces apart: what a name must match one of (none: any name does), and what it must not, without the '!'.
pub(crate) fn split_spec(text: &str) -> [Vec<&str>; 2] {
    [false, true].map(|not| pieces(text).filter(|p| p.0 == not).map(|p| p.1).collect())
}

/// Longest filter the empty-list words show before '…': a kind's spec (*.jpg;*.jpeg;…) is far longer.
pub(crate) const EMPTY_SPEC_MAX: usize = 40;

/// The words a filtered list shows when nothing is left in it (no match and no subfolder), instead of
/// Windows' "This folder is empty.": the filter as the status line shows it, kept as typed (& and all).
pub(crate) fn empty_text(spec: &str, ko: bool) -> String {
    let (en, kr) = ("Nothing here matches the name filter “{spec}” · Press Ctrl+F, then Esc to clear it", "이름 필터 “{spec}”에 맞는 항목이 없습니다 · Ctrl+F 뒤 Esc로 필터를 지우면 모두 보입니다");
    if ko { kr } else { en }.replace("{spec}", &spec_shown(spec))
}

fn spec_shown(spec: &str) -> String {
    match spec.char_indices().nth(EMPTY_SPEC_MAX) {
        Some((cut, _)) => format!("{}…", &spec[..cut]),
        None => spec.to_string(),
    }
}

/// The status line after Ctrl+Enter in the filter: `typed` now filters `n` panes; nothing typed: all cleared,
/// uncounted (Del's own typing wait may have cleared this pane already, so a count would vary with typing speed).
pub(crate) fn filter_all_note(typed: &str, n: usize, ko: bool) -> String {
    let panes = if n == 1 { "pane" } else { "panes" };
    match (filter_spec(typed).is_empty(), ko) {
        (true, false) => "Name filter cleared in every pane".into(),
        (true, true) => "모든 패널의 이름 필터를 지움".into(),
        (false, false) => format!("Name filter “{}” on in {n} {panes} · clear all: Ctrl+F, Del, Ctrl+Enter", spec_shown(typed.trim())),
        (false, true) => format!("패널 {n}개에 이름 필터 “{}” 적용 · 모두 지우기: Ctrl+F, Del, Ctrl+Enter", spec_shown(typed.trim())),
    }
}

/// Most tabs one Ctrl+Enter opens: tabs have no least width, so many more at once would leave them threads.
pub(crate) const OPEN_TABS_MAX: usize = 8;

/// A path a tab can keep: tabs are saved as "b{i}=current|path|path", so a '|' would split it into false tabs
/// and a line break would drop the pane's whole tab line.
pub(crate) fn tab_path_ok(p: &str) -> bool {
    !p.is_empty() && !p.contains(['|', '\r', '\n'])
}

/// A folder you browse, not a ZIP/CAB/7z (Windows reports those as FOLDER|STREAM): those match by name like files.
pub(crate) fn real_folder(attr: u32) -> bool {
    attr & SFGAO_FOLDER.0 != 0 && attr & SFGAO_STREAM.0 == 0
}

/// The filter keeps real folders without looking at the name, and anything whose attributes couldn't be read (None).
pub(crate) fn filter_keeps_unnamed(attr: Option<u32>) -> bool {
    attr.map_or(true, real_folder)
}

/// "a.PDF" -> "*.PDF" for the filter's "same type as the selected file"; folders and names without an extension: None.
pub(crate) fn same_type(name: &str, is_dir: bool) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    let bad = is_dir || stem.is_empty() || ext.is_empty() || ext.contains([';', '*', '?']);
    (!bad).then(|| format!("*.{ext}"))
}


// ---------- path names for titles and labels ----------

pub(crate) fn short_name(path: &str) -> String {
    if path.contains("20D04FE0-3AEA-1069-A2D8-08002B30309D") {
        return tr("This PC", "내 PC").into();
    }
    let t = path.trim_end_matches('\\');
    t.rsplit('\\').next().filter(|x| !x.starts_with("::")).unwrap_or(t).to_string()
}

// Shell places the folder tree opens, whose whole parsing name is "::{GUID}": (GUID, English, Korean).
const PLACES: [(&str, &str, &str); 8] = [
    ("645FF040-5081-101B-9F08-00AA002F954E", "Recycle Bin", "휴지통"),
    ("F02C1A0D-BE21-4350-88B0-7367FC96EF3C", "Network", "네트워크"),
    (CONTROL_PANEL, "Control Panel", "제어판"),
    ("21EC2020-3AEA-1069-A2DD-08002B30309D", "Control Panel", "제어판"),
    (LIBRARIES, "Libraries", "라이브러리"),
    ("F874310E-B6B7-47DC-BC84-B9E6B38F5934", "Home", "홈"),
    ("679F85CB-0220-4080-B29B-5540CC05AAB6", "Quick access", "빠른 액세스"),
    ("E88865EA-0E1C-4E20-9AA6-EDCD0212C87C", "Gallery", "갤러리"),
];
const CONTROL_PANEL: &str = "26EE0668-A00A-44D7-9371-BEB064C98683";
const LIBRARIES: &str = "031E4825-7B94-4DC3-B131-E946B44C8DD5";
const LIBRARY_NAMES: [(&str, &str); 4] = [("Documents", "문서"), ("Music", "음악"), ("Pictures", "사진"), ("Videos", "동영상")];

/// A tab's or session card's label: a shell place by its name instead of "::{GUID}" text, else short_name.
pub(crate) fn place_label(path: &str) -> String {
    shell_place(path, KO.load(Ordering::Relaxed)).unwrap_or_else(|| short_name(path))
}

/// The name of a shell place in one of the exact parsing-name forms Windows gives; None for anything else
/// (folders, UNC, unknown GUIDs, searches without a term), which keeps short_name's label.
pub(crate) fn shell_place(path: &str, ko: bool) -> Option<String> {
    let pick = |en: &str, k: &str| if ko { k } else { en }.to_string();
    if let Some(q) = search_query(path) {
        return search_term(q).map(|t| format!("{}: {t}", pick("Search", "검색")));
    }
    let (head, tail) = path.split_once('\\').unwrap_or((path, ""));
    let guid = head.strip_prefix("::{")?.strip_suffix('}')?;
    let &(id, en, k) = PLACES.iter().find(|p| p.0.eq_ignore_ascii_case(guid))?;
    match tail {
        "" => Some(pick(en, k)),
        // Control Panel's category view: "::{26EE0668-…}\0"
        "0" if id == CONTROL_PANEL => Some(pick(en, k)),
        // one library: "::{031E4825-…}\Documents.library-ms"
        t if id == LIBRARIES && !t.contains('\\') && t.len() > 11 && t.is_char_boundary(t.len() - 11)
            && t[t.len() - 11..].eq_ignore_ascii_case(".library-ms") =>
        {
            let stem = &t[..t.len() - 11];
            let known = LIBRARY_NAMES.iter().find(|l| l.0.eq_ignore_ascii_case(stem));
            Some(known.map_or_else(|| stem.to_string(), |l| pick(l.0, l.1)))
        }
        _ => None,
    }
}

/// What follows "search-ms:" in a search's address; None for any other place.
pub(crate) fn search_query(path: &str) -> Option<&str> {
    path.get(..10).filter(|h| h.eq_ignore_ascii_case("search-ms:")).map(|_| &path[10..])
}

// %XX undone; None when that isn't valid UTF-8 ("%FF").
pub(crate) fn percent_decode(s: &str) -> Option<String> {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        let hex = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) if b[i] == b'%' => {
                out.push(v);
                i += 3;
            }
            _ => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

// Everything but letters, digits and - _ . ~ as %XX, per UTF-8 byte.
pub(crate) fn percent_encode(s: &str) -> String {
    let keep = |b: u8| b.is_ascii_alphanumeric() || b"-_.~".contains(&b);
    s.bytes().map(|b| if keep(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The folder a search (its search-ms address) looked in; None when it isn't one single folder on a disk or share.
pub(crate) fn search_folder(path: &str) -> Option<String> {
    let mut at = search_query(path)?.split('&').filter_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        let v = percent_decode(v).unwrap_or_default();
        k.eq_ignore_ascii_case("crumb").then(|| v.strip_prefix("location:").map(str::to_string)).flatten()
    });
    at.next().filter(|p| is_fs(p) && at.next().is_none())
}

// The words searched for in a search-ms query ("query=" or a System.Generic.String crumb), percent-decoded;
// a term that isn't valid UTF-8 once decoded ("%FF") is skipped rather than shown as "�".
fn search_term(q: &str) -> Option<String> {
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        let v = percent_decode(v)?;
        let t = match k.to_ascii_lowercase().as_str() {
            "query" => v,
            "crumb" => v.strip_prefix("System.Generic.String:")?.to_string(),
            _ => return None,
        };
        let t = t.trim();
        (!t.is_empty()).then(|| t.to_string())
    })
}

/// Shift+Enter in the filter: a Windows search (search-ms:) for what is typed, in `folder` and every folder under
/// it, as Explorer's search box makes it; "*.jpg;*.png" (a kind's spec) finds either ("*.jpg OR *.png"), and
/// "*.jpg;*.png;!draft" leaves names out ("(*.jpg OR *.png) NOT draft"; several words quoted, or NOT takes only the
/// first). Everything but letters, digits and - _ . ~ is percent-encoded, as Windows writes it, so & # = + in the words stay words.
/// None when nothing is typed.
pub(crate) fn search_ms_url(text: &str, folder: &str, ko: bool) -> Option<String> {
    let [any, not] = split_spec(text);
    let either = any.join(" OR ");
    let mut words = match any.len() {
        0 => vec![],
        n if n > 1 && !not.is_empty() => vec![format!("({either})")],
        _ => vec![either],
    };
    words.extend(not.iter().map(|n| if n.contains(char::is_whitespace) { format!("NOT \"{n}\"") } else { format!("NOT {n}") }));
    let term = words.join(" ");
    if term.is_empty() {
        return None;
    }
    let enc = percent_encode;
    let at = short_name(folder);
    let name = if ko { format!("“{term}” 검색 결과 · {at}") } else { format!("Search results for “{term}” · {at}") };
    Some(format!("search-ms:displayname={}&crumb=System.Generic.String%3A{}&crumb=location:{}", enc(&name), enc(&term), enc(folder)))
}

// Title bar, taskbar and Alt+Tab follow the active pane's folder.
pub(crate) fn window_title(disp: &str) -> String {
    if disp.is_empty() { "Grids".into() } else { format!("{} - Grids", short_name(disp)) }
}

// The title as shown: no folder name while Grids is hidden from screen sharing, as the taskbar is still shared.
pub(crate) fn shown_title(disp: &str, hidden: bool, ko: bool) -> String {
    match (hidden, ko) {
        (false, _) => window_title(disp),
        (true, false) => "Grids - hidden from screen sharing".into(),
        (true, true) => "Grids - 화면 공유에서 숨김".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_run_paths_fill_shown_panes() {
        let all = |k: Seed| Some(format!("C:\\Users\\u\\{k:?}"));
        assert_eq!(first_run_paths(4, all), ["C:\\Users\\u\\Documents", "C:\\Users\\u\\Downloads", "C:\\Users\\u\\Desktop", ""]);
        // slot 4 is This PC, slots past it too; never more than the panes shown, nor MAXP
        assert_eq!(first_run_paths(6, all)[3..], ["", "", ""]);
        assert_eq!(first_run_paths(2, all).len(), 2);
        assert_eq!(first_run_paths(MAXP + 5, all).len(), MAXP);
        assert!(first_run_paths(0, all).is_empty());
        // a folder not found, not local or not there: that pane stays This PC
        let some = |k: Seed| (k != Seed::Downloads).then(|| format!("D:\\{k:?}"));
        assert_eq!(first_run_paths(4, some), ["D:\\Documents", "", "D:\\Desktop", ""]);
        assert_eq!(first_run_paths(4, |_| None), ["", "", "", ""]);
        assert_eq!(first_run_paths(4, |_| Some(String::new())), ["", "", "", ""]);
        // the same folder twice (Desktop redirected into Documents): the later pane is This PC
        let same = |k: Seed| Some(if k == Seed::Downloads { "C:\\X\\Down".into() } else { "C:\\x\\docs".to_string() });
        assert_eq!(first_run_paths(4, same), ["C:\\x\\docs", "C:\\X\\Down", "", ""]);
        let same = |k: Seed| Some(if k == Seed::Downloads { "C:\\x\\Down" } else if k == Seed::Desktop { "C:\\X\\DOCS" } else { "C:\\x\\docs" }.to_string());
        assert_eq!(first_run_paths(4, same)[2], "");
    }

    fn slots<T: Clone>(empty: T, set: &[(usize, T)]) -> Vec<T> {
        let mut v = vec![empty; MAXP];
        for (i, x) in set {
            v[*i] = x.clone();
        }
        v
    }
    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    // finite, positive, summing to 1 (within rounding)
    fn sane(r: &[f64]) -> bool {
        r.iter().all(|x| x.is_finite() && *x > 0.0) && (r.iter().sum::<f64>() - 1.0).abs() < 1e-9
    }

    #[test]
    fn fix_rejects_inf_nan_and_overflowing_sums() {
        let inf = f64::INFINITY;
        for bad in [vec![inf, 1.0], vec![f64::NAN, 1.0], vec![-inf, 1.0], vec![1e308, 1e308], vec![1.0, 1.0, 1.0]] {
            assert_eq!(fix(bad.clone(), 2), even(2), "{bad:?}");
        }
        // normal ratios keep the same x / sum result, bit for bit
        assert_eq!(fix(vec![0.25, 0.75], 2), vec![0.25, 0.75]);
        assert_eq!(fix(vec![1.0, 3.0], 2), vec![1.0 / 4.0, 3.0 / 4.0]);
    }

    #[test]
    fn inf_and_nan_ratios_in_a_file_open_as_even_panes() {
        // two columns of two panes, so colr and every rowr group line up and reach fix()'s new checks
        for text in [
            "cols=2,2\ncolr=inf,1\nrowr=inf,1|1e309,1",
            "cols=2,2\ncolr=1e308,1e308\nrowr=1e308,1e308|1,NaN",
            "cols=2,2\ncolr= Infinity , 1\nrowr= nan ,1|-inf,1",
        ] {
            let mut s = Session::parse(text);
            assert_eq!(s.heights, vec![2, 2], "{text}");
            assert_eq!(s.colr, even(2), "{text}");
            assert!(s.rowr.iter().all(|g| *g == even(2)), "{text}");
            assert!(sane(&s.colr) && s.rowr.iter().all(|g| sane(g)), "{text}");
            for r in std::iter::once(&s.colr).chain(&s.rowr) {
                assert!(cells(0, 800, r, 4).iter().all(|(a, b)| b > a), "{text}");
            }
            // moving a boundary (splitter drag, Ctrl+Alt+arrow) must not panic and keeps the ratios sane
            drag_ratio(&mut s.colr, 0, 300, 0, 800, 4, 40);
            drag_ratio(&mut s.rowr[1], 0, 9999, 0, 600, 4, 40);
            assert!(sane(&s.colr) && sane(&s.rowr[1]), "{text}");
        }
    }

    #[test]
    fn empty_text_names_the_filter() {
        assert_eq!(empty_text("*pdf*", false), "Nothing here matches the name filter “*pdf*” · Press Ctrl+F, then Esc to clear it");
        assert_eq!(empty_text("*pdf*", true), "이름 필터 “*pdf*”에 맞는 항목이 없습니다 · Ctrl+F 뒤 Esc로 필터를 지우면 모두 보입니다");
        // shown as typed: no '&' mnemonic, no {…} formatting of the user's text
        assert!(empty_text(&filter_spec("R&D"), false).contains("“*R&D*”"));
        assert!(empty_text("*{n}*", true).contains("“*{n}*”"));
        // exactly 40 characters stay whole; a kind's long spec is cut at 40 characters (not bytes) with '…'
        let forty = "가".repeat(EMPTY_SPEC_MAX);
        assert!(empty_text(&forty, true).contains(&format!("“{forty}”")));
        let docs = FILE_KINDS[3].2;
        assert!(docs.chars().count() > EMPTY_SPEC_MAX);
        let cut: String = docs.chars().take(EMPTY_SPEC_MAX).collect();
        for ko in [false, true] {
            let t = empty_text(docs, ko);
            assert!(t.contains(&format!("“{cut}…”")), "{t}");
            assert!(!t.contains(docs));
        }
        let long = "한".repeat(EMPTY_SPEC_MAX + 5);
        assert!(empty_text(&long, false).contains(&format!("“{}…”", "한".repeat(EMPTY_SPEC_MAX))));
    }

    #[test]
    fn filter_all_note_says_how_many() {
        assert_eq!(filter_all_note(" *.pdf", 6, false), "Name filter “*.pdf” on in 6 panes · clear all: Ctrl+F, Del, Ctrl+Enter");
        assert_eq!(filter_all_note(" *.pdf", 6, true), "패널 6개에 이름 필터 “*.pdf” 적용 · 모두 지우기: Ctrl+F, Del, Ctrl+Enter");
        assert!(filter_all_note("견적", 1, false).starts_with("Name filter “견적” on in 1 pane ·"));
        // nothing to filter by (spaces and ';' alone too): all cleared, no count
        for blank in ["", "  ", " ; "] {
            assert_eq!(filter_all_note(blank, 6, false), "Name filter cleared in every pane");
            assert_eq!(filter_all_note(blank, 6, true), "모든 패널의 이름 필터를 지움");
        }
        let long = "한".repeat(EMPTY_SPEC_MAX + 5);
        for ko in [false, true] {
            assert!(filter_all_note(&long, 2, ko).contains(&format!("“{}…”", "한".repeat(EMPTY_SPEC_MAX))));
        }
    }

    const COLS0: &str = "{B725F130-47EF-101A-A5F1-02608C9EEBAC}/10=300,{B725F130-47EF-101A-A5F1-02608C9EEBAC}/14=120;{B725F130-47EF-101A-A5F1-02608C9EEBAC}/10=1";
    const PRESET: &str = "사진 정리|0|replace,1,0,0,0,IMG_,P_,,";

    // Every field away from its default. No `..Default::default()`: a new field won't compile until it is given
    // a value here, and so a place in to_ini / parse (or a reason to stay out of them).
    fn every() -> Session {
        Session {
            win: Some([100, 50, 1300, 850, 1]),
            places: vec![("-1920,0,0,1080;0,0,2560,1440".into(), [100, 50, 1300, 850, 1]), ("0,0,1920,1080".into(), [-8, 0, 968, 1040, 0])],
            side: 280,
            side_dpi: 144,
            heights: vec![1, 3, 2],
            colr: vec![0.25, 0.5, 0.25],
            rowr: vec![vec![1.0], vec![0.5, 0.25, 0.25], vec![0.75, 0.25]],
            active: 4,
            paths: slots(String::new(), &[(0, r"C:\Users\홍길동\문서".into()), (1, r"D:\a=b".into()), (2, r"\\nas\share\사진".into()), (3, THIS_PC.into()), (4, r"E:\Work".into()), (5, r"C:\".into())]),
            views: slots((0, 0), &[(0, (4, 48)), (2, (1, 96))]),
            accent: 0x02AB34, // leading zeros pin the 6-digit {:06X} form in ini_format_pinned
            accent_dark: 0x004C8D,
            accent_sys: true,
            dark: true,
            follow: true,
            dblup: false,
            tree: false,
            tree_quick: false,
            hotkey: false,
            dlgjump: false,
            explorer_grab: false,
            bring_here: false,
            to_mouse: false,
            tray: true,
            file: r"C:\Grids\sessions\일.grids".into(),
            favs: strs(&[r"C:\Users\홍길동", r"\\nas\share"]),
            recent: strs(&[r"D:\a=b", r"C:\Temp"]),
            cmd_hist: strs(&["code .", "7z a -mx=9 묶음.7z"]),
            filter_hist: strs(&["*.psd;*.ai", "보고서"]),
            ko: true,
            cols: slots(String::new(), &[(0, COLS0.into())]),
            tints: slots(0, &[(1, 3), (5, 6)]),
            order: (0..MAXP as u8).rev().collect(),
            tabs_on: true,
            tabs: slots(Vec::new(), &[(4, strs(&[r"C:\Temp", r"E:\Work", r"D:\a=b"]))]),
            tab: slots(0, &[(4, 1)]),
            rn_presets: strs(&[PRESET]),
            ev_here: true,
            ev_cols: Some([0.25, 0.5, 0.75]),
            ev_sort: 13,
            updates: false,
            update_skip: "0.7.11".into(),
            key_tips: false,
            key_tips_seen: [4, 0, 1, 2, 3, 4, 0, 1, 2],
            start_tips: [2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            habit_tips: [1, 0, 1],
            ctrl_hints: false,
            tc_keys: true,
            spot: false,
            net_refresh: false,
            queue_copies: false,
            compact: true,
            big_buttons: false, // its default: never on together with compact (see ini_keys_documented)
            kind_ink: false,
            dim_idle: true,
            fit_name: true,
            fav_quick: true,
            tone_light: true,
            tone_dark: true,
            text_size: 130,
            qa_pins: strs(&[r"C:\Users\홍길동"]),
            ext_tab: false,
        }
    }

    #[test]
    fn all_fields_round_trip() {
        let s = every();
        assert_eq!(s.tabs[4][s.tab[4]], s.paths[4]);
        assert_eq!(Session::parse(&s.to_ini()), s);
        let d = Session::default();
        assert_eq!(Session::parse(&d.to_ini()), d);
        assert_eq!(Session::parse(""), Session { tabs_on: false, fit_name: false, ..d }); // no tabs= or fit_name= : an older ini, both off
        let off = Session { fit_name: false, ..Session::default() };
        assert!(off.to_ini().contains("\nfit_name=0\n"));
        assert_eq!(Session::parse(&off.to_ini()), off);
    }

    // View > Size the Name column to fit the pane: the width, and what of it is saved.
    #[test]
    fn name_column_fits() {
        // others 250 DIP: the rest of a wide pane, 160 DIP in a narrow one, all of it with no other column
        for dpi in [96, 144, 192] {
            let s = |v: i32| v * dpi / 96;
            let room = |client, others| name_col_w(s(client), s(others) as u32, dpi);
            let got = [room(900, 250), room(410, 250), room(400, 250), room(200, 250), room(500, 0)];
            assert_eq!(got, [650, 160, 160, 160, 500].map(|v| s(v) as u32), "dpi {dpi}");
        }
        assert_eq!((name_col_w(-5, 0, 96), name_col_w(900, u32::MAX, 96)), (160, 160));
        // only the name's width goes back to the kept one: the other columns, the order and the sort as read
        let name = SORT_KEYS[0].0;
        let k = |pid| PROPERTYKEY { pid, ..name };
        let sort = [(k(14), -1)];
        let kept = cols_text(&[(name, 300), (k(14), 120), (k(12), 80)], &[(name, 1)]);
        let read = cols_text(&[(k(14), 130), (name, 655), (k(12), 80)], &sort);
        assert_eq!(keep_name_w(&read, &kept), cols_text(&[(k(14), 130), (name, 300), (k(12), 80)], &sort));
        // nothing kept yet, or a sort alone: as read; columns without the name's stay too
        for none in [String::new(), cols_text(&[], &sort)] {
            assert_eq!(keep_name_w(&read, &none), read);
        }
        assert_eq!(with_name_w("junk", 9), "junk");
        // fitted wider after a resize: nothing unsaved; another column dragged still is
        let mut base = Session::default();
        base.cols[0] = kept.clone();
        let mut cur = base.clone();
        cur.cols[0] = keep_name_w(&with_name_w(&kept, 655), &kept);
        assert!(!layout_differs(&cur, &base));
        cur.cols[0] = keep_name_w(&read, &kept);
        assert!(layout_differs(&cur, &base));
    }

    #[test]
    fn ini_format_pinned() {
        let lines = |v: &[&str]| v.iter().map(|l| format!("{l}\n")).collect::<String>();
        let (preset, cols0, p3) = (format!("rename_preset={PRESET}"), format!("c0={COLS0}"), format!("p3={THIS_PC}"));
        let want = [
            "win=100,50,1300,850,1",
            "win_at=-1920,0,0,1080;0,0,2560,1440|100,50,1300,850,1",
            "win_at=0,0,1920,1080|-8,0,968,1040,0",
            "side=280",
            "side_dpi=144",
            "cols=1,3,2",
            "colr=0.25,0.5,0.25",
            "rowr=1|0.5,0.25,0.25|0.75,0.25",
            "active=4",
            "accent=02AB34",
            "accent_dark=004C8D",
            "accent_sys=1",
            "dark=1",
            "follow_theme=1",
            "dblup=0",
            "tree=0",
            "tree_quick=0",
            "hotkey=0",
            "dialog_jump=0",
            "explorer_grab=0",
            "follow_desktop=0",
            "follow_monitor=0",
            "tray=1",
            "tabs=1",
            "fit_name=1",
            "ev_here=1",
            "ev_sort=13",
            "update_check=0",
            "update_skip=0.7.11",
            "ev_cols=0.2500,0.5000,0.7500",
            "key_tips=0",
            "key_tips_seen=401234012",
            "start_tips=2100000000001",
            "habit_tips=101",
            "ctrl_hints=0",
            "last_item=0",
            "net_refresh=0",
            "queue_copies=0",
            "ext_tab=0",
            "compact=1",
            "kind_ink=0",
            "dim_idle=1",
            "tc_keys=1",
            "fav_quick=1",
            "tone_light=gray",
            "tone_dark=black",
            "text_size=130",
            "lang=ko",
            r"session=C:\Grids\sessions\일.grids",
            "order=15,14,13,12,11,10,9,8,7,6,5,4,3,2,1,0",
            r"fav=C:\Users\홍길동",
            r"fav=\\nas\share",
            r"qa_pin=C:\Users\홍길동",
            r"recent=D:\a=b",
            r"recent=C:\Temp",
            "addr_cmd=code .",
            "addr_cmd=7z a -mx=9 묶음.7z",
            "filter_hist=*.psd;*.ai",
            "filter_hist=보고서",
            &preset,
            r"p0=C:\Users\홍길동\문서",
            "v0=4,48",
            &cols0,
            r"p1=D:\a=b",
            "t1=3",
            r"p2=\\nas\share\사진",
            "v2=1,96",
            &p3,
            r"p4=E:\Work",
            r"b4=1|C:\Temp|E:\Work|D:\a=b",
            r"p5=C:\",
            "t5=6",
        ];
        assert_eq!(every().to_ini(), lines(&want));
        let want = [
            "side=0",
            "cols=2,2",
            "colr=0.5,0.5",
            "rowr=0.5,0.5|0.5,0.5",
            "active=0",
            "accent=C5C5C5",
            "accent_dark=4B4B4B",
            "accent_sys=0",
            "dark=0",
            "follow_theme=0",
            "dblup=1",
            "tree=1",
            "tree_quick=1",
            "hotkey=1",
            "dialog_jump=1",
            "explorer_grab=1",
            "follow_desktop=1",
            "follow_monitor=1",
            "tray=0",
            "tabs=1",
            "fit_name=1",
            "ev_here=0",
            "ev_sort=1",
            "update_check=1",
            "key_tips=1",
            "ctrl_hints=1",
            "last_item=1",
            "net_refresh=1",
            "queue_copies=1",
            "ext_tab=1",
            "lang=en",
        ];
        assert_eq!(Session::default().to_ini(), lines(&want));
    }

    #[test]
    fn damaged_ini() {
        for t in ["", " \r\n\n", "\0\0\0\0", "cols=2,2\ndark=1\n\0\0", "\u{feff}", "no lines here", "=1\n", "한글=1\n", "a b=1\n"] {
            assert!(ini_damaged(t), "{t:?}");
        }
        for t in ["dark=1", "\u{feff}dark=1\r\n", "; note\nwin_at=x\n", "p0=", &Session::default().to_ini(), &every().to_ini()] {
            assert!(!ini_damaged(t), "{t:?}");
        }
    }

    // The grids.ini table in both READMEs ("What grids.ini holds" / "grids.ini에 들어 있는 것") names every key to_ini
    // writes, in its order (a pane's p0, v4 … as pN, vN), plus the older grid= parse still reads, and nothing else.
    #[test]
    fn ini_keys_documented() {
        let mut want: Vec<String> = Vec::new();
        for l in every().to_ini().lines() {
            let k = l.split_once('=').unwrap().0;
            let (a, n) = k.split_at(1);
            let k = if a.chars().all(|c| c.is_ascii_alphabetic()) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) { format!("{a}N") } else { k.to_string() };
            if !want.contains(&k) {
                want.push(k);
            }
        }
        let at = want.iter().position(|k| k == "cols").unwrap() + 1;
        want.insert(at, "grid".into());
        let at = want.iter().position(|k| k == "compact").unwrap() + 1;
        want.insert(at, "big_buttons".into()); // never written with compact, so not in every()
        let table = |md: &str, head: &str| -> Vec<String> {
            let md = md.replace("\r\n", "\n");
            let sec = md.split_once(head).unwrap_or_else(|| panic!("no {head:?} heading")).1;
            let sec = sec.split("\n#").next().unwrap();
            sec.lines().filter_map(|l| l.strip_prefix("| `")?.split_once('`').map(|(k, _)| k.to_string())).collect()
        };
        let en = table(include_str!("../README.md"), "\n### What grids.ini holds\n");
        let ko = table(include_str!("../README.ko.md"), "\n### grids.ini에 들어 있는 것\n");
        let mut bad = Vec::new();
        for (file, rows) in [("README.md", &en), ("README.ko.md", &ko)] {
            bad.extend(want.iter().filter(|k| !rows.contains(k)).map(|k| format!("{file}: add a row for `{k}`")));
            bad.extend(rows.iter().filter(|k| !want.contains(k)).map(|k| format!("{file}: `{k}` is not a grids.ini key")));
        }
        assert!(bad.is_empty(), "the READMEs' grids.ini tables differ from the keys:\n{}", bad.join("\n"));
        assert_eq!(en, want, "README.md's grids.ini table: rows not in grids.ini's order (or twice)");
        assert_eq!(ko, want, "README.ko.md's grids.ini table: rows not in grids.ini's order (or twice)");
    }

    // Each switch row of those tables ("0 or 1 (d)" / "0 또는 1 (d)" as its last cell) gives the default parse uses:
    // a missing line and a stray value (yes) both read as d, and 1-d reads (and is written back) as 1-d.
    #[test]
    fn ini_switch_defaults_documented() {
        // a table row's key and its default, taken from the last cell only (descriptions hold "(0: …)" too)
        let switches = |md: &str, pre: &str| -> Vec<(String, u8)> {
            md.lines()
                .filter_map(|l| {
                    let k = l.strip_prefix("| `")?.split_once('`')?.0;
                    let d = l.trim_end().strip_suffix('|')?.rsplit('|').next()?.trim().strip_prefix(pre)?.strip_suffix(')')?;
                    Some((k.to_string(), d.parse::<u8>().ok().filter(|&d| d <= 1)?))
                })
                .collect()
        };
        let en = switches(include_str!("../README.md"), "0 or 1 (");
        let ko = switches(include_str!("../README.ko.md"), "0 또는 1 (");
        assert!(en.len() >= 20, "README.md: only {} switch rows read from the grids.ini table", en.len());
        assert_eq!(en, ko, "README.md and README.ko.md give different switch defaults");
        let ini = |t: String| Session::parse(&t).to_ini();
        let mut bad = Vec::new();
        for (k, d) in &en {
            let (on, off) = (ini(format!("{k}={d}")), ini(format!("{k}={}", 1 - d)));
            if ini(String::new()) != on {
                bad.push(format!("`{k}`: a missing line doesn't read as the documented {d}"));
            }
            if ini(format!("{k}=yes")) != on {
                bad.push(format!("`{k}`: a stray value doesn't read as the documented {d}"));
            }
            // a line written only when it isn't the default (compact, kind_ink) is missing at the default
            let val = |o: &str| o.lines().find_map(|l| l.split_once('=').filter(|(a, _)| a == k).map(|(_, v)| v.to_string()));
            if on == off || val(&off).is_some_and(|v| v != (1 - d).to_string()) || val(&on).is_some_and(|v| v != d.to_string()) {
                bad.push(format!("`{k}`: {k}={} isn't read and written back as {}", 1 - d, 1 - d));
            }
        }
        assert!(bad.is_empty(), "the READMEs' grids.ini switch defaults differ from Session::parse:\n{}", bad.join("\n"));
    }

    // The READMEs' named-session-file paragraph: the keys opening one takes (take_layout) and the keys saving one
    // leaves out (snapshot), both found from the code. Sets, not lists: the README's order isn't to_ini's.
    #[test]
    fn session_file_keys_documented() {
        use std::collections::BTreeSet;
        let key = |l: &str| l.split_once('=').unwrap().0.to_string();
        // p0, v4 … as pN, vN: the same rule as ini_keys_documented
        let group = |k: &str| {
            let (a, n) = k.split_at(1);
            if a.chars().all(|c| c.is_ascii_alphabetic()) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) { format!("{a}N") } else { k.to_string() }
        };
        let keys = |t: &str| t.lines().map(|l| group(&key(l))).collect::<BTreeSet<_>>();
        let snap = every().snapshot();
        let left_out: BTreeSet<String> = keys(&every().to_ini()).difference(&keys(&snap)).cloned().collect();
        // a key counts as opened when dropping only its lines changes what take_layout brings in (colr and rowr
        // are read against cols, so a line can't be parsed on its own)
        let open = |t: &str| {
            let mut s = Session::default();
            s.take_layout(&Session::parse(t));
            s.to_ini()
        };
        let full = open(&snap);
        let mut opened = BTreeSet::new();
        for k in snap.lines().map(key).collect::<BTreeSet<_>>() {
            let without: String = snap.lines().filter(|l| key(l) != k).map(|l| format!("{l}\n")).collect();
            if open(&without) != full {
                opened.insert(group(&k));
            }
        }
        let ticks = |s: &str| s.split('`').skip(1).step_by(2).map(String::from).collect::<BTreeSet<_>>();
        let between = |s: &'static str, file: &str, a: &str, b: &str| -> &'static str {
            let s = s.split_once(a).unwrap_or_else(|| panic!("{file}: no {a:?} in the session file paragraph")).1;
            s.split_once(b).unwrap_or_else(|| panic!("{file}: no {b:?} in the session file paragraph")).0
        };
        let para = |md: &'static str, file: &str, start: &str| -> &'static str {
            md.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("{file}: no line starting {start:?}"))
        };
        let (en, ko) = (include_str!("../README.md"), include_str!("../README.ko.md"));
        let en = para(en, "README.md", "A named session file (`.grids`)");
        let ko = para(ko, "README.ko.md", "이름 붙인 세션 파일(`.grids`)");
        let en_open = between(en, "README.md", "takes only", "Saving one leaves out");
        let en_save = en.split_once("Saving one leaves out").unwrap_or_else(|| panic!("README.md: no \"Saving one leaves out\" in the session file paragraph")).1;
        let ko_open = between(ko, "README.ko.md", "열 때 쓰는 것은", "세션을 저장할 때는");
        let ko_save = between(ko, "README.ko.md", "세션을 저장할 때는", "빼고 씁니다");
        let panes = ["pN", "vN", "cN", "tN", "bN"].map(String::from);
        let mut bad = Vec::new();
        for (file, open_doc, save_doc) in [("README.md", en_open, en_save), ("README.ko.md", ko_open, ko_save)] {
            let open_doc: BTreeSet<String> = ticks(open_doc).into_iter().chain(panes.clone()).collect();
            let save_doc = ticks(save_doc);
            bad.extend(opened.difference(&open_doc).map(|k| format!("{file}: opening a session file takes `{k}`, not named")));
            bad.extend(open_doc.difference(&opened).map(|k| format!("{file}: opening a session file doesn't take `{k}`")));
            bad.extend(left_out.difference(&save_doc).map(|k| format!("{file}: saving a session file leaves out `{k}`, not named")));
            bad.extend(save_doc.difference(&left_out).map(|k| format!("{file}: saving a session file doesn't leave out `{k}`")));
        }
        assert!(bad.is_empty(), "the READMEs' session file paragraph differs from snapshot / take_layout:\n{}", bad.join("\n"));
    }

    // One start as main.rs runs it: grids.ini read, the window made on the primary monitor (`made`), moved hidden to its
    // saved monitor (`target`, WM_DPICHANGED when the DPI differs), then saved. `win_dpi`: the DPI under its old win=.
    fn start(ini: &str, win_dpi: Option<i32>, made: i32, target: i32) -> Session {
        let mut s = Session::parse(ini);
        let from = side_from(s.side_dpi, win_dpi);
        (s.side, s.side_dpi) = (start_side(s.side, from, made), made);
        if target != made {
            (s.side, s.side_dpi) = (side_at(s.side, made, target), target);
        }
        Session::parse(&s.to_ini())
    }

    #[test]
    fn tree_width_survives_starts_across_dpis() {
        // 150% external monitor, 100% primary: before, 360 -> 540 -> 810 ... per start
        let mut ini = Session { side: 360, side_dpi: 144, ..Default::default() }.to_ini();
        for _ in 0..5 {
            let s = start(&ini, Some(144), 96, 144);
            assert_eq!((s.side, s.side_dpi), (360, 144));
            ini = s.to_ini();
        }
        // the other way round: 100% monitor, 150% primary; it does not shrink
        let mut ini = Session { side: 240, side_dpi: 96, ..Default::default() }.to_ini();
        for _ in 0..5 {
            let s = start(&ini, Some(96), 144, 96);
            assert_eq!((s.side, s.side_dpi), (240, 96));
            ini = s.to_ini();
        }
        // an older ini (no side_dpi=): the DPI under its last window position, then side_dpi= from then on
        let s = start("win=2000,0,3000,800,0\nside=360\n", Some(144), 96, 144);
        assert_eq!((s.side, s.side_dpi), (360, 144));
        assert!(s.to_ini().contains("side=360\nside_dpi=144\ncols="));
        assert_eq!(start(&s.to_ini(), Some(144), 96, 144).side, 360);
        // no saved place, no DPI known: as it was; no width yet: 240 DIP at the DPI it opens at
        assert_eq!(start("side=300\n", None, 120, 120).side, 300);
        assert_eq!(start("", None, 144, 144).side, 360);
        assert_eq!(start("side=0\nside_dpi=96\n", Some(96), 144, 96).side, 240);
        // side_dpi wins over the window's monitor; a damaged one falls back to it
        assert_eq!((side_from(120, Some(144)), side_from(0, Some(144)), side_from(5000, Some(96))), (Some(120), Some(144), Some(96)));
        assert_eq!((side_from(0, None), side_from(0, Some(0)), side_from(-1, Some(9999))), (None, None, None));
    }

    #[test]
    fn tree_width_rounds_and_caps() {
        // 96 <-> 120 back and forth: no pixel lost or gained
        let mut w = 301;
        for _ in 0..10 {
            w = side_at(side_at(w, 96, 120), 120, 96);
            assert_eq!(w, 301);
        }
        // big -> small -> big (the startup path) may move one pixel once, then holds
        let once = side_at(side_at(361, 144, 96), 96, 144);
        assert!((once - 361).abs() <= 1);
        let mut w = once;
        for _ in 0..5 {
            w = side_at(side_at(w, 144, 96), 96, 144);
            assert_eq!(w, once);
        }
        assert_eq!((side_at(360, 144, 96), side_at(360, 0, 96), side_at(360, 96, 0)), (240, 360, 360));
        // no overflow on a width grown huge by older starts
        assert_eq!(side_at(i32::MAX, 96, 960), i32::MAX);
        assert_eq!(side_at(i32::MAX / 2, 960, 96), (i32::MAX / 2) / 10);
        // held to 1200 DIP of the saved DPI, then taken to the DPI made at: back to 1200 DIP of the target
        let ini = Session { side: 1_000_000, side_dpi: 144, ..Default::default() }.to_ini();
        assert_eq!(start(&ini, None, 96, 144).side, 1800);
        assert_eq!(start("side=99999999\n", Some(96), 96, 96).side, 1200);
        assert_eq!(start_side(1100, Some(96), 96), 1100); // under the cap: untouched
    }

    #[test]
    fn oldest_file_loads() {
        // before per-column rows, follow_theme, dblup, tree, hotkey, dialog_jump, tabs, Everything, update_check, lang, order
        let old = "win=0,0,800,600,0\nside=240\ngrid=2,2\ncolr=0.5,0.5\nrowr=0.25,0.75\nactive=1\naccent=#8DB5E8\ndark=1\np0=C:\\\np1=D:\\Data\n";
        let s = Session::parse(old);
        let want = Session {
            win: Some([0, 0, 800, 600, 0]),
            side: 240,
            heights: vec![2, 2],
            rowr: vec![vec![0.25, 0.75]; 2],
            active: 1,
            accent: 0x8DB5E8,
            dark: true,
            paths: slots(String::new(), &[(0, r"C:\".into()), (1, r"D:\Data".into())]),
            tabs_on: false,
            fit_name: false,
            ..Default::default()
        };
        assert_eq!(s, want);
        // the settings that came later read as they do today, not whatever Default may drift to
        assert_eq!((s.follow, s.dblup, s.tree, s.hotkey, s.dlgjump, s.explorer_grab, s.updates), (false, true, true, true, true, true, true));
        assert_eq!((s.tabs_on, s.ev_here, s.ev_sort, s.ev_cols, s.ko), (false, false, 1, None, false));
        assert_eq!((s.accent_dark, s.order.len(), s.tints.iter().all(|&t| t == 0)), (DARK.accents[1].1, 0, true));
        assert!(!s.accent_sys); // before accent_sys=: the saved colour, as always
        assert_eq!((s.key_tips, s.key_tips_seen), (true, [0; TIP_N]));
        assert!(!s.fit_name); // before fit_name=: the name column as wide as it was dragged
        assert!(!s.tc_keys); // before tc_keys=: every key as it was
        assert!(s.ctrl_hints); // before ctrl_hints=: holding Ctrl shows the keycaps
        assert!(s.spot); // before last_item=: a folder come back to selects its last item
        assert!(s.net_refresh); // before net_refresh=: network folders are read again on their own
        assert!(s.queue_copies); // before queue_copies=: copies to one disk go one at a time
        assert!(s.ext_tab); // before ext_tab=: folders from other apps open in a new tab (when tabs are on)
        assert!(!s.compact); // before compact=: the spacing as it always was
        assert!(!s.tray); // before tray=: stays on the taskbar
        assert!(s.tree_quick); // before tree_quick=: Quick access shown atop the tree
        assert!(s.bring_here); // before follow_desktop=: called, Grids comes to the desktop in use
        assert!(s.to_mouse); // before follow_monitor=: Win+Alt+E brings Grids to the mouse's monitor
        assert!(s.update_skip.is_empty()); // before update_skip=: every newer release is offered
    }

    #[test]
    fn tree_quick_reads_only_zero_as_off() {
        assert!(!Session::parse("tree_quick=0\n").tree_quick);
        for v in ["tree_quick=1\n", "tree_quick=\n", ""] {
            assert!(Session::parse(v).tree_quick, "{v:?}");
        }
        let off = Session { tree_quick: false, ..Session::default() };
        assert!(off.to_ini().contains("\ntree_quick=0\n"));
        assert_eq!(Session::parse(&off.to_ini()), off);
    }

    #[test]
    fn win_at_lines() {
        // an older ini (no win_at=) opens where win= says, as before
        let old = Session::parse("win=10,20,810,620,1\n");
        assert_eq!((old.win, old.places.len()), (Some([10, 20, 810, 620, 1]), 0));
        assert!(!Session::default().to_ini().contains("win_at="));
        // damaged lines are dropped one by one, the good ones kept in order; a repeated setup keeps its first
        let text = "win_at=0,0,1920,1080|1,2,3,4,0\nwin_at=0,0,1920,1080\nwin_at=|1,2,3,4,0\nwin_at=0,0,9,9|1,2,3,4\n\
                    win_at=0,0,9,9|1,2,3,4,5,6\nwin_at=0,0,9,9|1,x,3,4,0\nwin_at=0,0,9|9|1,2,3,4,0\nwin_at=a,b|1,2,3,4,0\n\
                    win_at=-1920,-200,0,880;0,0,1920,1080| -5, 6,7,8,1\nwin_at=0,0,1920,1080|9,9,9,9,1\n";
        let s = Session::parse(text);
        let want = vec![("0,0,1920,1080".to_string(), [1, 2, 3, 4, 0]), ("-1920,-200,0,880;0,0,1920,1080".to_string(), [-5, 6, 7, 8, 1])];
        assert_eq!((s.places.clone(), s.win), (want, None));
        assert_eq!(Session::parse(&s.to_ini()).places, s.places);
        // at most WIN_PLACES are read
        let many: String = (0..9).map(|i| format!("win_at=0,0,{i},1|0,0,1,1,0\n")).collect();
        assert_eq!(Session::parse(&many).places.len(), WIN_PLACES);
        // a named session file carries no window place of any setup
        assert!(!every().snapshot().contains("win_at=") && !every().snapshot().contains("win="));
        assert_eq!(Session::parse(&every().snapshot()).places, Vec::new());
    }

    #[test]
    fn tray_reads_only_one_as_on() {
        assert!(Session::parse("tray=1\n").tray);
        for v in ["tray=0\n", "tray=\n", "tray=yes\n", ""] {
            assert!(!Session::parse(v).tray, "{v:?}");
        }
        assert!(Session { tray: true, ..Session::default() }.to_ini().contains("\ntray=1\n"));
        assert!(Session::default().to_ini().contains("\ntray=0\n"));
    }

    #[test]
    fn newer_file_loads() {
        let text = "side=200\nfuture=1\ncols=2,1\nx3=abc\np0=C:\\A\np16=C:\\Nope\nt99=2\nnew_thing=a=b\np1=C:\\B\n";
        let want = Session {
            side: 200,
            heights: vec![2, 1],
            colr: even(2),
            rowr: vec![even(2), even(1)],
            paths: slots(String::new(), &[(0, r"C:\A".into()), (1, r"C:\B".into())]),
            tabs_on: false,
            fit_name: false,
            ..Default::default()
        };
        assert_eq!(Session::parse(text), want);
        // order: only a full permutation of the 16 slots
        let order = |v: &[u8]| Session::parse(&format!("order={}\n", join(v))).order;
        let full: Vec<u8> = [1, 0].into_iter().chain(2..MAXP as u8).collect();
        assert_eq!(order(&full), full);
        assert!(order(&[1, 0]).is_empty());
        assert!(order(&[0, 0].into_iter().chain(2..MAXP as u8).collect::<Vec<_>>()).is_empty());
        assert!(order(&(0..=MAXP as u8).collect::<Vec<_>>()).is_empty());
        // a bad one later leaves a good one in place
        let both = format!("order={}\norder=1,0\n", join(&full));
        assert_eq!(Session::parse(&both).order, full);
    }

    #[test]
    fn hand_edited_file() {
        let body = "win=10,20,810,620,1\r\nside=300\r\naccent_dark=#4C8DFF\r\np0=C:\\Work\r\n";
        let bom = Session::parse(&format!("\u{feff}{body}"));
        assert_eq!(bom.win, Some([10, 20, 810, 620, 1]));
        assert_eq!((bom.side, bom.accent_dark, bom.paths[0].as_str()), (300, 0x4C8DFF, r"C:\Work"));
        assert_eq!(Session::parse(body), bom);
        assert_eq!(Session::parse("accent_dark=4C8DFF\n").accent_dark, 0x4C8DFF);
        assert_eq!(Session::parse("accent_dark= #4c8dff \n").accent_dark, 0x4C8DFF);
        // only one mark, only at the very start
        assert_eq!(Session::parse("\u{feff}\u{feff}win=10,20,810,620,1\n").win, None);
        let mid = Session::parse("side=300\n\u{feff}win=10,20,810,620,1\np1=C:\\a\u{feff}b\n");
        assert_eq!((mid.side, mid.win, mid.paths[1].as_str()), (300, None, "C:\\a\u{feff}b"));
    }

    #[test]
    fn key_tips_seen_reads_digit_by_digit() {
        let seen = |v: &str| Session::parse(&format!("key_tips_seen={v}\n")).key_tips_seen;
        assert_eq!(seen("401234012"), [4, 0, 1, 2, 3, 4, 0, 1, 2]);
        assert_eq!(seen("40123401"), [4, 0, 1, 2, 3, 4, 0, 1, 0]); // from before Ctrl+O's tip: kept, it starts at 0
        assert_eq!(seen("44"), [4, 4, 0, 0, 0, 0, 0, 0, 0]); // shorter (an older list): the rest 0
        assert_eq!(seen("1234012340"), [1, 2, 3, 4, 0, 1, 2, 3, 4]); // longer (a newer list): the rest dropped
        assert_eq!(seen("9x-4 3"), [0, 0, 0, 4, 0, 3, 0, 0, 0]); // only 0..=4 count, place by place
        assert_eq!(seen(""), [0; TIP_N]);
        assert!(!Session::parse("key_tips=0\n").key_tips);
        assert!(Session::parse("key_tips=1\n").key_tips);
        assert!(!Session::parse("ctrl_hints=0\n").ctrl_hints);
        assert!(Session::parse("ctrl_hints=1\n").ctrl_hints);
        assert!(!Session::parse("last_item=0\n").spot);
        assert!(Session::parse("last_item=1\n").spot);
        assert!(!Session::parse("net_refresh=0\n").net_refresh);
        assert!(Session::parse("net_refresh=1\n").net_refresh);
        assert!(!Session::parse("queue_copies=0\n").queue_copies);
        assert!(Session::parse("queue_copies=1\n").queue_copies);
        assert!(!Session::parse("ext_tab=0\n").ext_tab);
        assert!(Session::parse("ext_tab=1\n").ext_tab);
        let off = Session { ext_tab: false, ..Session::default() };
        assert_eq!(Session::parse(&off.to_ini()), off);
        assert!(Session::parse("compact=1\n").compact);
        for v in ["compact=0\n", "compact=\n", "compact=yes\n", ""] {
            assert!(!Session::parse(v).compact, "{v:?}");
        }
        assert!(!Session::default().to_ini().contains("compact=")); // off: not written at all
        // Bigger buttons: the same, and never together with compact spacing, in the file or by the menu
        let mut s = Session::parse("big_buttons=1\ncompact=1\n");
        assert!(s.big_buttons && !s.compact && Session::parse(&s.to_ini()).big_buttons);
        assert!(!Session::parse("big_buttons=yes\n").big_buttons && !Session::default().to_ini().contains("big_buttons="));
        for (big, want) in [(false, (true, false)), (true, (false, true)), (true, (false, false)), (false, (true, false)), (false, (false, false))] {
            s.flip_spacing(big);
            assert_eq!((s.compact, s.big_buttons), want);
        }
        // background tones: only their own word picks one, each theme apart, and the usual ones aren't written
        let tones = |t: &str| Session::parse(t).to_ini().lines().filter(|l| l.starts_with("tone_")).map(String::from).collect::<Vec<_>>();
        assert_eq!(tones("tone_light=gray\r\n"), ["tone_light=gray"]);
        assert_eq!(tones("tone_dark=black\n"), ["tone_dark=black"]);
        assert!(tones("tone_light=black\ntone_dark=gray\n").is_empty() && tones("tone_light=1\ntone_dark=\n").is_empty() && tones("").is_empty());
        // text size: only the menu's own sizes count, and 100 isn't written
        for (v, want) in [("115", 115), ("130", 130), (" 150 ", 150), ("100", 100), ("120", 100), ("-130", 100), ("130%", 100), ("", 100), ("x", 100)] {
            let s = Session::parse(&format!("text_size={v}\n"));
            assert_eq!(s.text_size, want, "{v:?}");
            assert_eq!(s.to_ini().contains("text_size="), want != 100, "{v:?}");
            assert_eq!(Session::parse(&s.to_ini()).text_size, want);
        }
        assert_eq!(Session::parse("").text_size, 100);
        // name colours: on unless turned off, and written only then
        assert!(Session::default().kind_ink && Session::parse("").kind_ink && Session::parse("kind_ink=1\n").kind_ink);
        assert!(!Session::parse("kind_ink=0\n").kind_ink);
        assert!(!Session::default().to_ini().contains("kind_ink="));
        let off = Session { kind_ink: false, ..Session::default() };
        assert_eq!(Session::parse(&off.to_ini()), off);
        // the other panes dimmed: off unless turned on, and written only then
        assert!(Session::parse("dim_idle=1\n").dim_idle && !Session::parse("").dim_idle && !Session::parse("dim_idle=yes\n").dim_idle);
        assert!(!Session::default().to_ini().contains("dim_idle="));
        // Total Commander's keys: the same
        assert!(Session::parse("tc_keys=1\n").tc_keys && !Session::parse("").tc_keys && !Session::parse("tc_keys=yes\n").tc_keys);
        assert!(!Session::default().to_ini().contains("tc_keys="));
        let s = Session { key_tips_seen: [0, 0, 0, 0, 0, 0, 0, 2, 0], ..Session::default() };
        assert!(s.to_ini().contains("key_tips_seen=000000020\n"));
        assert_eq!(Session::parse(&s.to_ini()), s);
    }

    #[test]
    fn key_tip_text_and_limits() {
        assert_eq!(key_tip(TIP_UP, 0, true, false).as_deref(), Some("Tip: Alt+↑ does this too"));
        assert_eq!(key_tip(TIP_UP, 2, true, true).as_deref(), Some("팁: Alt+↑ 로도 할 수 있어요"));
        assert_eq!(key_tip(TIP_CLOSE_TAB, 0, true, false).as_deref(), Some("Tip: Ctrl+W does this too"));
        assert_eq!(key_tip(TIP_UP, TIP_MAX, true, false), None); // shown enough
        assert_eq!(key_tip(TIP_UP, TIP_LEARNED, true, false), None); // the key was used
        assert_eq!(key_tip(TIP_UP, 0, false, false), None); // switched off
        assert_eq!(key_tip(TIP_N, 0, true, false), None);
    }

    #[test]
    fn habit_tips_once_and_kept() {
        assert_eq!(habit_tip(HABIT_F3, 0, true, false).as_deref(), Some(HABIT_TIPS[HABIT_F3].0));
        assert_eq!(habit_tip(HABIT_SPACE, 0, true, true).as_deref(), Some(HABIT_TIPS[HABIT_SPACE].1));
        assert_eq!(habit_tip(HABIT_EDIT, 1, true, false), None); // told once: never again
        assert_eq!(habit_tip(HABIT_EDIT, 0, false, false), None); // shortcut tips off
        assert_eq!(habit_tip(HABIT_N, 0, true, false), None);
        // each pair names the same key first, in both languages
        for (en, kr) in HABIT_TIPS {
            let key = en.split(' ').next().unwrap();
            assert!(kr.starts_with(key) && !kr.is_empty(), "{en} / {kr}");
        }
        let read = |v: &str| Session::parse(&format!("habit_tips={v}\n")).habit_tips;
        assert_eq!(read("101"), [1, 0, 1]);
        assert_eq!(read("2x1"), [0, 0, 1]); // only 0 and 1
        assert!(!Session::default().to_ini().contains("habit_tips=")); // nothing told yet: no line
        let s = Session { habit_tips: [0, 1, 0], ..Session::default() };
        assert_eq!(Session::parse(&s.to_ini()).habit_tips, [0, 1, 0]);
        assert_eq!(Session::parse(&s.snapshot()).habit_tips, [0; HABIT_N]); // app-wide: not in a session file
    }

    #[test]
    fn start_tips_read_and_pick() {
        let read = |v: &str| Session::parse(&format!("start_tips={v}\n")).start_tips;
        assert_eq!(read("2100000000001"), [2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(read("12"), [1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]); // an older, shorter list: the rest still to come
        assert_eq!(read("1111111111111222"), [1; START_N]); // a newer, longer one: the rest dropped
        assert_eq!(read("3x9-2 1"), [0, 0, 0, 0, 2, 0, 1, 0, 0, 0, 0, 0, 0]); // only 0..=2 count, place by place
        assert_eq!(read(""), [0; START_N]);
        assert!(!Session::default().to_ini().contains("start_tips=")); // nothing shown yet: no line
        let s = Session { start_tips: [0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0], ..Session::default() };
        assert!(s.to_ini().contains("start_tips=0010000000200\n"));
        assert_eq!(Session::parse(&s.to_ini()), s);
        assert_eq!(Session::parse(&s.snapshot()).start_tips, [0; START_N]); // app-wide: not in a session file

        let all = TipNow { panes: 4, tabs: true, slash: true };
        let mut seen = [0; START_N];
        assert_eq!(next_start_tip(&seen, true, all), Some(0));
        assert_eq!(next_start_tip(&seen, false, all), None); // View > Show shortcut tips off
        seen[0] = START_SHOWN;
        seen[1] = START_USED;
        assert_eq!(next_start_tip(&seen, true, all), Some(2));
        // one pane, tabs off, no '/' key: the tips that need them wait for a start where they work
        let bare = TipNow { panes: 1, tabs: false, slash: false };
        let at = |k: &str| START_TIPS.iter().position(|t| t.0 == k).unwrap();
        assert_eq!(next_start_tip(&[0; START_N], true, bare), Some(at("Alt+F7")));
        let mut seen = [0; START_N];
        seen[at("Alt+F7")] = START_SHOWN;
        assert_eq!(next_start_tip(&seen, true, bare), Some(at("Ctrl+G"))); // '/' and Ctrl+P skipped, not used up
        for (i, t) in START_TIPS.iter().enumerate() {
            let mut only = [START_SHOWN; START_N];
            only[i] = 0;
            assert_eq!(next_start_tip(&only, true, bare), (t.1 == TipNeeds::Any).then_some(i), "{}", t.0);
            assert_eq!(next_start_tip(&only, true, all), Some(i), "{}", t.0);
        }
        assert_eq!(next_start_tip(&[START_SHOWN; START_N], true, all), None); // all told: done
        assert_eq!(next_start_tip(&[START_USED; START_N], true, all), None);
    }

    #[test]
    fn start_tip_texts() {
        assert_eq!(start_tip_text(0, false), "Tip: Alt+F7 finds text inside the files of this folder and its subfolders (all shortcuts: Ctrl+/)");
        assert_eq!(start_tip_text(0, true), "팁: Alt+F7 — 이 폴더와 하위 폴더의 파일 내용에서 글자 찾기 (모든 단축키: Ctrl+/)");
        let hangul = |s: &str| s.chars().any(|c| ('가'..='힣').contains(&c));
        for (i, (key, _, en, ko)) in START_TIPS.iter().enumerate() {
            assert!(!key.is_empty() && !en.is_empty() && !ko.is_empty(), "{i}");
            assert!(en.is_ascii() && hangul(ko), "{key}: {en} / {ko}");
            assert!(!en.contains(['.', '&', '\t']) && !ko.contains(['.', '&', '\t']), "{key}");
            assert!(START_TIPS[..i].iter().all(|t| t.0 != *key), "{key} twice");
            for text in [start_tip_text(i, false), start_tip_text(i, true)] {
                assert!(text.contains(key) && text.chars().count() <= 110, "{text}");
            }
        }
    }

    #[test]
    fn take_layout_boundary() {
        let b = every();
        let a = Session {
            win: Some([1, 2, 3, 4, 0]),
            places: vec![("0,0,800,600".into(), [5, 6, 7, 8, 1])],
            side: 150,
            side_dpi: 120,
            heights: vec![4],
            colr: vec![1.0],
            rowr: vec![vec![0.25; 4]],
            active: 2,
            paths: slots(String::new(), &[(0, r"F:\x0".into()), (1, r"F:\x1".into()), (2, r"F:\x2".into()), (3, r"F:\x3".into())]),
            views: slots((0, 0), &[(1, (3, 32))]),
            accent: 0x010203,
            accent_dark: 0x040506,
            accent_sys: false,
            dark: false,
            follow: false,
            dblup: true,
            tree: true,
            tree_quick: true,
            hotkey: true,
            dlgjump: true,
            explorer_grab: true,
            bring_here: true,
            to_mouse: true,
            tray: false,
            file: r"F:\a.grids".into(),
            favs: strs(&[r"F:\fav"]),
            recent: strs(&[r"F:\r"]),
            cmd_hist: strs(&["wt"]),
            filter_hist: strs(&["*.pdf"]),
            ko: false,
            cols: slots(String::new(), &[(3, "x".into())]),
            tints: slots(0, &[(0, 2)]),
            order: (0..MAXP as u8).map(|k| k ^ 1).collect(),
            tabs_on: false,
            tabs: slots(Vec::new(), &[(0, strs(&[r"F:\x0", r"F:\y"]))]),
            tab: slots(0, &[(0, 0)]),
            rn_presets: strs(&["p|1"]),
            ev_here: false,
            ev_cols: Some([0.125, 0.25, 0.5]),
            ev_sort: 5,
            updates: true,
            update_skip: "9.9.9".into(),
            key_tips: true,
            key_tips_seen: [1, 1, 1, 1, 0, 0, 0, 0, 0],
            start_tips: [1, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            habit_tips: [1, 1, 1],
            ctrl_hints: true,
            tc_keys: false,
            spot: true,
            net_refresh: true,
            queue_copies: true,
            compact: false,
            big_buttons: false,
            kind_ink: true,
            dim_idle: false,
            fit_name: false,
            fav_quick: false,
            tone_light: false,
            tone_dark: false,
            text_size: 100,
            qa_pins: strs(&[r"F:\fav"]),
            ext_tab: true,
        };
        let snap = b.snapshot();
        for key in ["win=", "win_at=", "session=", "fav=", "qa_pin=", "recent=", "addr_cmd=", "filter_hist=", "order=", "rename_preset=", "key_tips_seen=", "start_tips=", "habit_tips=", "key_tips=0", "ctrl_hints=0", "tc_keys=", "text_size=", "side_dpi=", "update_skip="] {
            assert!(!snap.lines().any(|l| l.starts_with(key)), "{key} in a session file");
        }
        let mut got = a.clone();
        got.take_layout(&Session::parse(&snap));
        // a session brings its grid, folders and their looks; every app-wide setting stays as it was
        let want = Session {
            heights: b.heights.clone(),
            colr: b.colr.clone(),
            rowr: b.rowr.clone(),
            active: b.active,
            paths: b.paths.clone(),
            views: b.views.clone(),
            cols: b.cols.clone(),
            tints: b.tints.clone(),
            tabs: b.tabs.clone(),
            tab: b.tab.clone(),
            order: Vec::new(),
            ..a
        };
        assert_eq!(got, want);
    }

    #[test]
    fn startup_session_arg() {
        let (home, work) = (r"F:\s\home.grids".to_string(), r"F:\s\work.grids".to_string());
        let ini = Session { file: home.clone(), ..every() };
        let mut w = Session::default();
        w.set_heights(vec![1, 2]);
        (w.paths[0], w.paths[1], w.paths[2], w.active) = (r"F:\w0".into(), r"F:\w1".into(), r"F:\w2".into(), 1);
        w.views[2] = (4, 48);
        let text = w.snapshot();
        let parsed = Session::parse(&text);
        let read = |f: &str| (f == work).then(|| text.clone());
        let layout = |file: &str| Session {
            heights: parsed.heights.clone(),
            colr: parsed.colr.clone(),
            rowr: parsed.rowr.clone(),
            active: parsed.active,
            paths: parsed.paths.clone(),
            views: parsed.views.clone(),
            cols: parsed.cols.clone(),
            tints: parsed.tints.clone(),
            tabs: parsed.tabs.clone(),
            tab: parsed.tab.clone(),
            order: Vec::new(),
            file: file.into(),
            ..ini.clone()
        };

        // ① the session given becomes the save target; favourites, recent, window and theme stay grids.ini's
        let mut s = ini.clone();
        assert_eq!(startup_args(&mut s, vec![work.clone()], read), (true, None));
        assert_eq!(s, layout(&work));
        // ② the green dot's baseline is that file: nothing unsaved on opening
        let base = startup_base(&s, read(&s.file).as_deref());
        assert!(!layout_differs(&s, &base) && !session_dirty(&s, Some(&base)));

        // ⑥ the session grids.ini already points at: the same, panes back in their own slots
        let mut s = Session { file: work.clone(), ..ini.clone() };
        assert!(startup_args(&mut s, vec![work.clone()], read).0);
        assert_eq!(s, layout(&work));
        let base = startup_base(&s, read(&s.file).as_deref());
        assert!(!session_dirty(&s, Some(&base)));

        // ③ unreadable (deleted, locked): grids.ini's state untouched, no session path as pane 1's folder
        let mut s = ini.clone();
        assert!(!startup_args(&mut s, strs(&[r"F:\s\gone.grids"]), read).0);
        assert_eq!(s, ini);
        // ③b read, but not a Grids session (empty, Q-Dir's .qdr, no layout line): the same, nothing taken
        for t in ["", "[Settings]\nQDir=1", "xcols=2"] {
            let mut s = ini.clone();
            assert_eq!(startup_args(&mut s, strs(&[r"F:\s\old.qdr"]), |_| Some(t.to_string())), (false, None));
            assert_eq!((&s.paths, &s.heights, &s.file), (&ini.paths, &ini.heights, &ini.file));
            assert_eq!(s, ini);
        }
        // a Grids session, the old grid= form included: taken, the save target
        for t in ["cols=1\np0=C:\\", "grid=2,2"] {
            let mut s = ini.clone();
            assert_eq!(startup_args(&mut s, vec![work.clone()], |_| Some(t.to_string())), (true, None));
            assert_eq!(s.file, work);
        }

        // ④ a jump-list folder link: a folder even when named like a session file
        let mut s = ini.clone();
        assert!(startup_args(&mut s, vec![FOLDER_FLAG.into(), work.clone()], |_| unreachable!()).0);
        let mut want = ini.clone();
        apply_args(&mut want, vec![work.clone()]);
        assert_eq!((&s, s.paths[0].as_str(), s.file.as_str()), (&want, work.as_str(), home.as_str()));

        // ⑤ several folders: as before
        let many = strs(&[r"F:\a", r"F:\b.grids", r"F:\c"]);
        let mut s = ini.clone();
        assert!(startup_args(&mut s, many.clone(), |_| unreachable!()).0);
        let mut want = ini.clone();
        apply_args(&mut want, many);
        assert_eq!(s, want);
        // no arguments: grids.ini as it is
        let mut s = ini.clone();
        assert!(startup_args(&mut s, Vec::new(), |_| unreachable!()).0);
        assert_eq!(s, ini);

        // ⑦ a file to show selected: pane 1 gets its folder (never the file), the file comes back to pick
        let mut s = ini.clone();
        let got = startup_args(&mut s, strs(&[r"/select,F:\d\a.grids", r"F:\e"]), |_| unreachable!());
        assert_eq!(got, (true, Some((r"F:\d".to_string(), "a.grids".to_string()))));
        let mut want = ini.clone();
        apply_args(&mut want, strs(&[r"F:\d", r"F:\e"]));
        assert_eq!(s, want);
    }

    // The command line → what is handed on (file_args), and the window's side of it (take_pick).
    #[test]
    fn file_and_select_args() {
        // a fake disk: C:\d\ and C:\d e\ are folders, *.txt / *.grids / *.zip in them are files; cwd C:\w
        let look = |p: &str| {
            let full = if p.get(1..3) == Some(":\\") { p.to_string() } else { format!(r"C:\w\{p}") };
            let kind = match full.as_str() {
                r"C:\d" | r"C:\d e" | r"C:\w" | r"C:\" | r"C:\w\sub" => Some(true),
                f if f.ends_with(".txt") && !f.contains("gone") || f.ends_with(".grids") || f.ends_with(".zip") => Some(false),
                _ => None,
            };
            (full, kind)
        };
        let run = |a: &[&str]| file_args(strs(a), look);
        // Explorer's /select, in one word or two (a launcher's `/select, "%f"`), any case
        assert_eq!(run(&[r"/select,C:\d\a.txt"]), [r"/select,C:\d\a.txt"]);
        assert_eq!(run(&["/select,", r"C:\d e\b c.txt"]), [r"/select,C:\d e\b c.txt"]);
        assert_eq!(run(&[r#"/SELECT,"C:\d e\b c.txt""#]), [r"/select,C:\d e\b c.txt"]);
        // /n, and /e, in front are dropped, alone or in the same word
        assert_eq!(run(&["/n,", r"/select,C:\d\a.txt"]), [r"/select,C:\d\a.txt"]);
        assert_eq!(run(&[r"/e,/select,C:\d\a.txt"]), [r"/select,C:\d\a.txt"]);
        assert_eq!(run(&["/n,"]), Vec::<String>::new());
        // a plain file is shown selected; relative paths become full ones
        assert_eq!(run(&["a.txt", "sub"]), [r"/select,C:\w\a.txt", r"C:\w\sub"]);
        // a lone session file stays a session; .zip opens as a folder; a session file to /select is a file
        assert_eq!(run(&[r"C:\d\s.grids"]), [r"C:\d\s.grids"]);
        assert_eq!(run(&[r"C:\d\z.zip"]), [r"C:\d\z.zip"]);
        let marked = run(&[r"/select,C:\d\s.grids"]);
        assert_eq!(session_arg(&marked), None);
        // a folder to /select is shown selected in its parent (as Explorer); a drive root just opens
        assert_eq!(run(&[r"/select,C:\d"]), [r"/select,C:\d"]);
        assert_eq!(run(&[r"/select,C:\"]), [r"C:\"]);
        // not there: handed on plain, so the nearest folder above opens
        assert_eq!(run(&[r"/select,C:\d\gone.txt"]), [r"C:\d\gone.txt"]);
        // folders and files mixed, files of one folder in one pane (the first selected)
        assert_eq!(run(&[r"C:\d", r"C:\d\a.txt", r"C:\D\b.txt", r"C:\d e\c.txt"]), [r"C:\d", r"/select,C:\d\a.txt", r"/select,C:\d e\c.txt"]);
        // a folder link: folders only, as before
        assert_eq!(file_args(strs(&[FOLDER_FLAG, r"C:\d\a.txt"]), look), [FOLDER_FLAG, r"C:\d\a.txt"]);
        // Send to: files and folders to copy, kept as they are (no /select,), a lone session file not loaded
        let sent = file_args(strs(&[SEND_FLAG, r"C:\d\a.txt", r"C:\d", r"C:\d\s.grids", "b.txt"]), look);
        assert_eq!(sent, [SEND_FLAG, r"C:\d\a.txt", r"C:\d", r"C:\d\s.grids", r"C:\w\b.txt"]);
        assert_eq!(session_arg(&file_args(strs(&[SEND_FLAG, r"C:\d\s.grids"]), look)), None);

        // the window: folders to open, the first argument's file to pick
        let mut a = strs(&[r"/select,C:\d e\b c.txt", r"C:\x", r"/select,C:\a.txt"]);
        assert_eq!(take_pick(&mut a), Some((r"C:\d e".to_string(), "b c.txt".to_string())));
        assert_eq!(a, [r"C:\d e", r"C:\x", r"C:\"]);
        let mut a = strs(&[r"C:\x", r"/select,C:\d\a.txt"]);
        assert_eq!(take_pick(&mut a), None);
        assert_eq!(a, [r"C:\x", r"C:\d"]);
    }

    // Shift+Enter in the filter: the search-ms address, every reserved byte percent-encoded (Windows' own
    // "location:C%3A%5Cx" form), a kind's ';' list as OR, nothing typed none; a tab names it "Search: …" again.
    #[test]
    fn search_ms_url_round_trips() {
        assert_eq!((search_ms_url("  ", r"C:\x", false), search_ms_url(" ; ;", r"C:\x", true)), (None, None));
        assert_eq!(search_ms_url("!; ! ", r"C:\x", false), None); // as filter_spec: nothing typed yet
        let u = search_ms_url(" report ", r"C:\Users\Public", false).unwrap();
        assert!(u.starts_with("search-ms:displayname=Search%20results%20for%20%E2%80%9Creport%E2%80%9D%20%C2%B7%20Public&"), "{u}");
        assert!(u.ends_with("&crumb=System.Generic.String%3Areport&crumb=location:C%3A%5CUsers%5CPublic"), "{u}");
        let u = search_ms_url("*.jpg; *.png", r"\\nas\photos", true).unwrap();
        assert!(u.ends_with("&crumb=System.Generic.String%3A%2A.jpg%20OR%20%2A.png&crumb=location:%5C%5Cnas%5Cphotos"), "{u}");
        assert!(u.starts_with("search-ms:displayname=%E2%80%9C%2A.jpg%20OR%20%2A.png%E2%80%9D%20"), "{u}");
        // & # = + % and Hangul stay words: nothing in the address splits or ends early
        for (typed, en, ko) in [
            ("보고 서", "Search: 보고 서", "검색: 보고 서"),
            ("R&D #2 = a+b 100%", "Search: R&D #2 = a+b 100%", "검색: R&D #2 = a+b 100%"),
            ("*.jpg;*.png", "Search: *.jpg OR *.png", "검색: *.jpg OR *.png"),
            ("*.jpg;!초안;*.png", "Search: (*.jpg OR *.png) NOT 초안", "검색: (*.jpg OR *.png) NOT 초안"),
            ("*.pdf;! draft;!", "Search: *.pdf NOT draft", "검색: *.pdf NOT draft"),
            ("!*.tmp;!old copy", "Search: NOT *.tmp NOT \"old copy\"", "검색: NOT *.tmp NOT \"old copy\""),
        ] {
            for ko_ui in [false, true] {
                let u = search_ms_url(typed, r"D:\자료 & 문서", ko_ui).unwrap();
                assert!(u.is_ascii() && !u.contains([' ', '#', '+', '"', '?']), "{u}");
                assert_eq!(u.matches('&').count(), 2, "{u}");
                assert!(u.ends_with("&crumb=location:D%3A%5C%EC%9E%90%EB%A3%8C%20%26%20%EB%AC%B8%EC%84%9C"), "{u}");
                assert_eq!((shell_place(&u, false).as_deref(), shell_place(&u, true).as_deref()), (Some(en), Some(ko)));
            }
        }
    }
}
