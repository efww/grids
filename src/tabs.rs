use crate::*;

// ---------- tabs: one Explorer view per pane, the tabs are folders it switches between ----------

// View menu: show / hide every pane's strip. The tabs stay put while hidden.
pub(crate) unsafe fn toggle_tabs() {
    let on = app(|a| {
        a.s.tabs_on ^= true;
        a.s.tabs_on
    });
    TABS_ON.store(on, Ordering::Relaxed);
    for h in app(|a| a.panes.iter().flatten().map(|p| p.hwnd).collect::<Vec<_>>()) {
        layout_pane(h);
        _ = InvalidateRect(Some(h), None, false);
    }
}

pub(crate) unsafe fn repaint_tabs(i: usize) {
    let Some(h) = app(|a| a.panes.get(i)?.as_ref().map(|p| p.hwnd)) else { return };
    let mut rc = RECT::default();
    _ = GetClientRect(h, &mut rc);
    let strip = pane_geo(rc.right, rc.bottom, app(|a| a.dpi)).tabs;
    if strip.bottom > strip.top {
        _ = InvalidateRect(Some(h), Some(&strip), false);
        // a name that changed moves the tabs after it (tab_rects): shade what is under a still pointer now
        head_rehover(h);
    }
}

// Folder path → system image list index, filled from the address bar's own lookups (WM_PANE_ICON) so a tab
// that is not current keeps its folder's icon; nothing is looked up for it. Case-insensitive, runtime only,
// at most MAX entries (one more empties it).
#[derive(Default)]
pub(crate) struct IconMemo(std::collections::HashMap<String, i32>);

impl IconMemo {
    pub(crate) const MAX: usize = 256;

    // Only real icons: a failed lookup (-1) leaves the tab to the drive / plain folder icon.
    // True when the stored icon is new or different (other panes' tabs of that folder need a repaint).
    pub(crate) fn put(&mut self, path: &str, ix: i32) -> bool {
        if ix < 0 || path.is_empty() {
            return false;
        }
        let k = path.to_lowercase();
        if self.0.len() >= Self::MAX && !self.0.contains_key(&k) {
            self.0.clear();
        }
        self.0.insert(k, ix) != Some(ix)
    }

    pub(crate) fn get(&self, path: &str) -> Option<i32> {
        self.0.get(&path.to_lowercase()).copied()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

// "X:\" exactly (a drive's root) → its letter.
pub(crate) fn drive_root(path: &str) -> Option<u8> {
    drive_letter(path).filter(|&(_, rest)| rest == "\\").map(|(c, _)| c)
}

// A tab's icon (-1: none). The current tab: the address bar's icon, or while that is still on its way the one
// this folder had before (no blink on switching). Then: last seen this run → its drive kind's (a root) → plain folder.
pub(crate) fn tab_icon_pick(current: bool, pane: i32, saved: Option<i32>, drive: i32, folder: i32) -> i32 {
    if current && pane >= 0 {
        return pane;
    }
    saved.filter(|&n| n >= 0).or(Some(drive).filter(|&n| n >= 0)).unwrap_or(folder.max(-1))
}

// A folder menu item's icon (-1: none): the shell place's own (This PC; the bin as its button shows it now, not as
// it was when visited) → seen this run → its drive kind's (a root) → the known folder's registered one → plain folder.
pub(crate) fn menu_icon_pick(place: i32, saved: Option<i32>, drive: i32, known: i32, folder: i32) -> i32 {
    [place, saved.unwrap_or(-1), drive, known, folder].into_iter().find(|&n| n >= 0).unwrap_or(-1)
}

// The icon of `path` in a folder menu (inside app(): reads only what is cached, calls nothing).
// `known`: its known folder's own icon (known_icon), or -1.
pub(crate) fn menu_icon_of(a: &App, path: &str, known: i32) -> i32 {
    let place = if path.eq_ignore_ascii_case(THIS_PC) {
        pc_icon()
    } else if path.eq_ignore_ascii_case(RECYCLE_BIN) {
        bin_icon()
    } else {
        -1
    };
    let kind = drive_root(path).and_then(|c| a.drives.iter().find(|d| d.0 == c)).map(|d| d.1);
    menu_icon_pick(place, a.tab_icons.get(path), kind.map_or(-1, drive_icon), known, folder_icon())
}

// Each tab's icon for the painter (inside app(): reads only what is cached, calls nothing).
pub(crate) fn tab_icons_of(a: &App, i: usize, list: &[String], cur: usize) -> Vec<i32> {
    let pane = a.panes.get(i).and_then(|p| p.as_ref()).map_or(-1, |p| p.icon);
    let folder = folder_icon();
    list.iter()
        .enumerate()
        .map(|(k, path)| {
            let kind = drive_root(path).and_then(|c| a.drives.iter().find(|d| d.0 == c)).map(|d| d.1);
            tab_icon_pick(k == cur, pane, a.tab_icons.get(path), kind.map_or(-1, drive_icon), folder)
        })
        .collect()
}

// A tab change that browses: undone when the folder can't be opened (go_near already tried its parent).
// True when a browse was started (its folder opens in on_nav, maybe already inside it).
unsafe fn tab_go(i: usize, change: impl FnOnce(&mut Session) -> Option<String>) -> bool {
    let (before, to) = app(|a| {
        let before = (a.s.tabs[i].clone(), a.s.tab[i]);
        (before, change(&mut a.s))
    });
    let mut went = false;
    if let Some(to) = to {
        // a tab is another place, not a move: a pane navigating together doesn't take its partner along
        app(|a| hold_lock(a, i, &to));
        went = go_near(i, &to);
        if !went {
            app(|a| a.panes[i].as_mut().map(|p| p.lock_hold = None));
            app(|a| (a.s.tabs[i], a.s.tab[i]) = before);
            fail(Fail::FolderCantOpen, &to);
        }
    }
    repaint_tabs(i);
    rehover_pane(i);
    went
}

pub(crate) unsafe fn new_tab(i: usize) {
    app(|a| a.s.add_tab(i));
    repaint_tabs(i);
    rehover_pane(i);
}

// Ctrl+Enter / Ctrl+Shift+Enter in a file list (as a browser's Ctrl+click on links): folders as new tabs after
// the current one. `switch`: the first one opens now (undone when it can't be); otherwise they wait behind.
// True when a browse was started.
pub(crate) unsafe fn open_in_tabs(i: usize, paths: &[String], switch: bool) -> bool {
    if switch {
        return tab_go(i, |s| s.open_tabs(i, paths, true));
    }
    app(|a| a.s.open_tabs(i, paths, false));
    repaint_tabs(i);
    rehover_pane(i);
    false
}

// Where a folder picked in the address bar (Alt+Enter), the favourites list or a folder menu opens.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Open {
    Here,   // in this tab, as a plain pick
    Behind, // a new tab after this one, this one stays (a browser's Ctrl+click)
    Front,  // a new tab after this one, gone to (a browser's Ctrl+Shift+click)
}

// Ctrl: behind, Ctrl+Shift: in front, as the file list's Ctrl+Enter / Ctrl+Shift+Enter. A Ctrl held since the
// list or menu came up (Ctrl+B still down at Enter) counts only once let go and pressed again; tabs off: here.
pub(crate) fn tab_intent(ctrl: bool, shift: bool, ctrl_since_open: bool, tabs: bool) -> Open {
    match (ctrl && !ctrl_since_open && tabs, shift) {
        (false, _) => Open::Here,
        (true, false) => Open::Behind,
        (true, true) => Open::Front,
    }
}

// tab_intent with the tabs as they are, and whether a tab was asked for with them off (open_folder_as says so).
pub(crate) fn pick_intent(ctrl: bool, shift: bool, ctrl_since_open: bool) -> (Open, bool) {
    let on = tabs_on();
    (tab_intent(ctrl, shift, ctrl_since_open, on), !on && tab_intent(ctrl, shift, ctrl_since_open, true) != Open::Here)
}

// Opens a picked folder in pane i as `how` says. Here: go_near, as the picks always have. Behind: only put in the
// tab list, as Ctrl+Enter in the list does (no look at the folder: a dropped share would hang here; tab_go's
// go_near deals with a gone one when the tab is gone to). Front: gone to at once, undone when it can't be.
// `off`: a tab was asked for with tabs off (pick_intent), the status line says why it opened here.
// True when the folder opened or was put behind.
pub(crate) unsafe fn open_folder_as(i: usize, path: &str, how: Open, off: bool) -> bool {
    let how = if tab_path_ok(path) { how } else { Open::Here };
    let ok = match how {
        Open::Here => {
            let went = go_near(i, path);
            if !went {
                fail(Fail::FolderCantOpen, path); // gone or unreachable
            }
            went
        }
        Open::Behind => {
            open_in_tabs(i, &[path.to_string()], false);
            set_note(opened_tabs_note(1, KO.load(Ordering::Relaxed)));
            true
        }
        Open::Front => {
            let mut went = false;
            tab_said(i, false, || {
                went = open_in_tabs(i, &[path.to_string()], true);
                went
            });
            went
        }
    };
    if off && ok {
        tabs_off_said();
    }
    ok
}

// A new tab asked for with tabs off: opened here, and the status line says why and where to turn them on.
pub(crate) unsafe fn tabs_off_said() {
    set_note(tr("Pane tabs are off, so it opened here · View menu (Alt) > Tabs in panes", "패널 탭이 꺼져 있어 이 자리에서 열었습니다 · 보기 메뉴(Alt) > 패널 탭").into());
}

// How far into the selection Ctrl+Enter looks for folders: tens of thousands of selected files would otherwise
// each be asked whether they are a folder.
const TAB_SCAN_MAX: u32 = 2000;

// The folders Ctrl+Enter opens as tabs: the selected ones when the focused item is among them, else the focused
// one (`one`: the focused one only). Real folders (no ZIPs) with a path a tab can keep, in view order, at most
// OPEN_TABS_MAX: the selection is read only that far, and no further than its first TAB_SCAN_MAX items.
pub(crate) unsafe fn tab_targets(i: usize, one: bool) -> Vec<String> {
    let Some(fv) = view_of::<IFolderView2>(i) else { return Vec::new() };
    let Some(focus) = fv.GetFocusedItem().ok().filter(|&k| k >= 0) else { return Vec::new() };
    let folder = |it: &IShellItem| {
        let attr = it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).unwrap_or_default().0;
        real_folder(attr).then(|| it.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok().map(|p| pwstr(p))).flatten().filter(|p| tab_path_ok(p))
    };
    if one || is_selected(&fv, focus) != Some(true) {
        return fv.GetItem::<IShellItem>(focus).ok().and_then(|it| folder(&it)).into_iter().collect();
    }
    let sel = fv.Items::<IShellItemArray>(_SVGIO(SVGIO_SELECTION.0 | SVGIO_FLAG_VIEWORDER.0)).or_else(|_| fv.GetSelection(false));
    let Ok(arr) = sel else { return Vec::new() };
    let n = arr.GetCount().unwrap_or(0).min(TAB_SCAN_MAX);
    (0..n).filter_map(|k| folder(&arr.GetItemAt(k).ok()?)).take(OPEN_TABS_MAX).collect()
}

// "Opened 3 tabs · Ctrl+PgDn to go there": what Ctrl+Enter did, in the status line (read out as any note).
pub(crate) fn opened_tabs_note(n: usize, ko: bool) -> String {
    match (ko, n) {
        (true, n) => format!("탭 {n}개를 열었습니다 · Ctrl+PgDn으로 이동"),
        (false, 1) => "Opened 1 tab · Ctrl+PgDn to go there".into(),
        (false, n) => format!("Opened {n} tabs · Ctrl+PgDn to go there"),
    }
}

// The tabs moved under a still pointer (picked, closed, added, by mouse, key or menu): shade what is there now.
unsafe fn rehover_pane(i: usize) {
    if let Some(h) = app(|a| a.panes.get(i)?.as_ref().map(|p| p.hwnd)) {
        head_rehover(h);
    }
}

pub(crate) unsafe fn pick_tab(i: usize, k: usize) -> bool {
    tab_go(i, |s| s.pick_tab(i, k))
}

pub(crate) unsafe fn dup_tab(i: usize, k: usize) -> bool {
    tab_go(i, |s| s.dup_tab(i, k))
}

// Tab k one place left (d = -1) or right (1); the folder on display stays. At either end: nothing (no wrap).
unsafe fn move_tab(i: usize, k: usize, d: i32) {
    if app(|a| a.s.move_tab(i, k, d)) {
        repaint_tabs(i);
        rehover_pane(i);
    }
}

// Ctrl+Shift+PgUp / Ctrl+Shift+PgDn: the current tab.
pub(crate) unsafe fn move_cur_tab(i: usize, d: i32) {
    move_tab(i, app(|a| a.s.tab[i]), d);
}

// Alt+1 … Alt+8: the nth tab, Alt+9: the last one. No such tab: nothing.
pub(crate) unsafe fn pick_nth_tab(i: usize, n: usize) -> bool {
    let len = app(|a| a.s.tab_list(i).len());
    let k = if n >= 9 { len - 1 } else { n - 1 };
    k < len && pick_tab(i, k)
}

// A tab's right-click menu, in menu order: (command, English, Korean); a line goes above Close tab. The README
// test (menu_names_in_readmes) finds each name in the Tabs line of both READMEs.
pub(crate) const TAB_MENU: [(usize, &str, &str); 5] = [
    (1, "Duplicate tab\tCtrl+K", "탭 복제\tCtrl+K"),
    (3, "Move left\tCtrl+Shift+PgUp", "왼쪽으로 옮기기\tCtrl+Shift+PgUp"),
    (4, "Move right\tCtrl+Shift+PgDn", "오른쪽으로 옮기기\tCtrl+Shift+PgDn"),
    (2, "Close tab\tCtrl+W", "탭 닫기\tCtrl+W"),
    (5, "Reopen closed tab\tCtrl+Shift+T", "닫은 탭 다시 열기\tCtrl+Shift+T"),
];

// Right-click on a tab: duplicate, move or close that tab (TAB_MENU, greyed where it can't).
pub(crate) unsafe fn tab_menu(h: HWND, i: usize, k: usize, at: POINT) {
    let n = app(|a| a.s.tab_list(i).len());
    let Ok(menu) = CreatePopupMenu() else { return };
    let on = |yes: bool| if yes { MF_STRING } else { MF_STRING | MF_GRAYED };
    let closed = app(|a| !a.closed_tabs.is_empty());
    for (id, en, ko) in TAB_MENU {
        let yes = match id {
            2 => n > 1, // the last tab stays
            3 => k > 0 && k < n,
            4 => k + 1 < n,
            5 => closed,
            _ => true,
        };
        if id == 2 {
            _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        _ = AppendMenuW(menu, on(yes), id, &HSTRING::from(tr(en, ko)));
    }
    set_active(i);
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, at.x, at.y, None, h, None).0;
    _ = DestroyMenu(menu);
    match pick {
        1 => _ = dup_tab(i, k),
        2 => _ = close_tab(i, k),
        3 => move_tab(i, k, -1),
        4 => move_tab(i, k, 1),
        5 => _ = reopen_closed_tab(i),
        _ => {}
    }
    focus_view(i);
}

pub(crate) unsafe fn close_tab(i: usize, k: usize) -> bool {
    let list = app(|a| a.s.tab_list(i));
    if list.len() < 2 {
        fail(Fail::LastTab, ""); // the last tab stays
        return false;
    }
    let went = tab_go(i, |s| s.close_tab(i, k));
    // noted only when it did close: a current tab whose neighbour can't be opened stays (tab_go undid it)
    if let Some(path) = list.get(k).filter(|_| app(|a| a.s.tab_list(i).len()) < list.len()) {
        app(|a| note_closed(&mut a.closed_tabs, ClosedTab { pane: i, at: k, path: path.clone() }));
    }
    went
}

// A closed tab, for Ctrl+Shift+T: its pane, its place there and its folder.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ClosedTab {
    pub(crate) pane: usize,
    pub(crate) at: usize,
    pub(crate) path: String,
}

// How many closed tabs Ctrl+Shift+T can bring back (this run only; never saved).
pub(crate) const CLOSED_TABS_MAX: usize = 20;

// Newest last; past CLOSED_TABS_MAX the oldest goes.
pub(crate) fn note_closed(list: &mut Vec<ClosedTab>, t: ClosedTab) {
    list.push(t);
    if list.len() > CLOSED_TABS_MAX {
        list.drain(..list.len() - CLOSED_TABS_MAX);
    }
}

// Ctrl+Shift+T / the tab menu's Reopen: the last closed tab back in pane i, at its old place when it was closed
// there (else right after the current tab), made current. Taken off the list even when its folder can't be opened,
// so it can't block the older ones. True when a browse was started.
pub(crate) unsafe fn reopen_closed_tab(i: usize) -> bool {
    let Some(t) = app(|a| a.closed_tabs.pop()) else {
        fail(Fail::NoClosedTab, "");
        return false;
    };
    let at = (t.pane == i).then_some(t.at);
    tab_go(i, |s| s.reopen_tab(i, at, &t.path))
}

// Ctrl+PgDn / Ctrl+PgUp, wrapping around.
pub(crate) unsafe fn step_tab(i: usize, d: i32) -> bool {
    let (n, cur) = app(|a| (a.s.tab_list(i).len() as i32, a.s.tab[i] as i32));
    n > 1 && pick_tab(i, (cur + d).rem_euclid(n) as usize)
}

// A header-window mouse message landing in the tab strip.
pub(crate) unsafe fn on_strip(h: HWND, _i: usize, lp: LPARAM) -> bool {
    let (x, y) = ((lp.0 & 0xffff) as i16 as i32, (lp.0 >> 16 & 0xffff) as i16 as i32);
    let mut rc = RECT::default();
    _ = GetClientRect(h, &mut rc);
    inside(pane_geo(rc.right, rc.bottom, app(|a| a.dpi)).tabs, x, y)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TabHit {
    Tab(usize),
    Close(usize),
    Plus,
    Strip,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TabClick {
    Left,
    Middle,
    // the second press of a double click
    Double,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TabAct {
    Pick(usize),
    Close(usize),
    New,
    Nothing,
}

// Where tab k's × is, if it has one: only on the current tab, and only while there are several.
// The painter and the hit test both ask this, so a click closes only where a × is drawn.
pub(crate) fn tab_close_at(tab: RECT, k: usize, cur: usize, n: usize, dpi: i32) -> Option<RECT> {
    tab_close_rect(tab, dpi).filter(|_| k == cur && n > 1)
}

// The width a tab's name wants (tab_rects): its icon's s(28), the name with s(2) to spare (no '…' at an exact fit),
// and the ×'s s(22) on every tab while there are several (so picking another tab never moves the strip), else s(8).
pub(crate) fn tab_want(text_w: i32, several: bool, dpi: i32) -> i32 {
    let s = |v: i32| v * dpi / 96;
    s(28) + text_w.max(0) + s(2) + if several { s(22) } else { s(8) }
}

// The name a tab shows: its folder's place_label, '…' for none.
pub(crate) fn tab_name(path: &str) -> String {
    match place_label(path) {
        n if n.is_empty() => "…".to_string(),
        n => n,
    }
}

// Each tab's tab_want, its name measured in `font` on a screen DC. The painter (with the font it draws in, a.font)
// and every hit test (tab_wants_of) come here, so what is clicked is what was drawn.
pub(crate) unsafe fn tab_wants(list: &[String], font: HFONT, dpi: i32) -> Vec<i32> {
    let dc = GetDC(None);
    let wants = list.iter().map(|p| tab_want(text_w(dc, &tab_name(p), font), list.len() > 1, dpi)).collect();
    ReleaseDC(None, dc);
    wants
}

// Pane i's tab wants (tab_wants in the UI font) and current tab, for the hit tests. Tabs off: no strip to hit,
// nothing measured.
pub(crate) unsafe fn tab_wants_of(i: usize) -> (Vec<i32>, usize) {
    let (list, cur, font, dpi) = app(|a| (a.s.tab_list(i), a.s.tab[i], a.font, a.dpi));
    if !tabs_on() {
        return (vec![0; list.len()], cur);
    }
    (tab_wants(&list, font, dpi), cur)
}

// What is under (x, y) in a pane's strip; None outside it (or with tabs off: a strip of no height).
// `wants`: tab_wants, one per tab.
pub(crate) fn tab_hit(strip: RECT, wants: &[i32], cur: usize, x: i32, y: i32, dpi: i32) -> Option<TabHit> {
    if !inside(strip, x, y) {
        return None;
    }
    let n = wants.len();
    let (tabs, plus) = tab_rects(strip, wants, dpi);
    if inside(plus, x, y) {
        return Some(TabHit::Plus);
    }
    let Some(k) = tabs.iter().position(|r| inside(*r, x, y)) else { return Some(TabHit::Strip) };
    match tab_close_at(tabs[k], k, cur, n, dpi) {
        Some(c) if inside(c, x, y) => Some(TabHit::Close(k)),
        _ => Some(TabHit::Tab(k)),
    }
}

// Where something dropped on a pane's header goes (#36 and tabs).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DropAt {
    // another tab, of a folder on disk or a share: into that folder, as onto the folder in Explorer
    Into(usize, String),
    // another tab of a shell place (This PC, a library, the Recycle Bin …): nothing, rather than opening here
    Refuse,
    // the current tab, '+', the strip's empty end, the fields and buttons, tabs off: opened in this pane (#36)
    Open,
}

// A folder path that files can be copied into: "X:\…" or "\\server\share…" (not "::{GUID}" shell places).
pub(crate) fn disk_folder(p: &str) -> bool {
    drive_letter(p).is_some_and(|(_, rest)| rest.starts_with('\\')) ||(p.starts_with(r"\\") && !p.starts_with(r"\\?"))
}

// `hit`: tab_hit at the drop point (None outside the strip, so always with tabs off); `tabs`: tab_list.
pub(crate) fn drop_at(hit: Option<TabHit>, cur: usize, tabs: &[String]) -> DropAt {
    match hit {
        Some(TabHit::Tab(k) | TabHit::Close(k)) if k != cur => match tabs.get(k) {
            Some(p) if disk_folder(p) => DropAt::Into(k, p.clone()),
            Some(_) => DropAt::Refuse,
            None => DropAt::Open,
        },
        _ => DropAt::Open,
    }
}

// What the mouse shades in a pane's header: a tab, the current tab's ×, '+', or the filter pill's file-type icon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum HeadHot {
    Tab(usize),
    Close(usize),
    Plus,
    Kind,
}

// Asks the clicks' own hit tests (tab_hit, filter_icon_rect), so what is shaded is what a click does there.
pub(crate) fn head_hot_at(pg: &PaneGeo, wants: &[i32], cur: usize, x: i32, y: i32, dpi: i32) -> Option<HeadHot> {
    if filter_icon_rect(pg.filt, 24 * dpi / 96).is_some_and(|r| inside(r, x, y)) {
        return Some(HeadHot::Kind);
    }
    match tab_hit(pg.tabs, wants, cur, x, y, dpi)? {
        TabHit::Tab(k) => Some(HeadHot::Tab(k)),
        TabHit::Close(k) => Some(HeadHot::Close(k)),
        TabHit::Plus => Some(HeadHot::Plus),
        TabHit::Strip => None,
    }
}

// Left click picks / closes / adds, middle click closes. A double click's second press never closes:
// the first press already did its part (picking a tab puts a × under the pointer).
pub(crate) fn tab_action(hit: TabHit, c: TabClick) -> TabAct {
    match (c, hit) {
        (TabClick::Left, TabHit::Tab(k)) => TabAct::Pick(k),
        (TabClick::Left | TabClick::Middle, TabHit::Close(k)) | (TabClick::Middle, TabHit::Tab(k)) => TabAct::Close(k),
        (TabClick::Left | TabClick::Double, TabHit::Plus) | (TabClick::Double, TabHit::Strip) => TabAct::New,
        (TabClick::Double, TabHit::Tab(k) | TabHit::Close(k)) => TabAct::Pick(k),
        _ => TabAct::Nothing,
    }
}

// Mouse in a pane's header window. False: not the strip.
pub(crate) unsafe fn tab_mouse(h: HWND, i: usize, x: i32, y: i32, click: TabClick) -> bool {
    let mut rc = RECT::default();
    _ = GetClientRect(h, &mut rc);
    let dpi = app(|a| a.dpi);
    let (wants, cur) = tab_wants_of(i);
    let n = wants.len();
    let Some(hit) = tab_hit(pane_geo(rc.right, rc.bottom, dpi).tabs, &wants, cur, x, y, dpi) else { return false };
    set_active(i);
    let act = tab_action(hit, click);
    match act {
        TabAct::Pick(k) => _ = pick_tab(i, k),
        TabAct::Close(k) => _ = close_tab(i, k),
        TabAct::New => new_tab(i),
        TabAct::Nothing => {}
    }
    focus_view(i);
    // shortcut tip when it did happen: Ctrl+W closes the current tab only, and a middle click is quick already
    let now = app(|a| a.s.tab_list(i).len());
    match act {
        TabAct::New if now > n => mouse_tip(TIP_NEW_TAB),
        TabAct::Close(k) if click == TabClick::Left && k == cur && now < n => mouse_tip(TIP_CLOSE_TAB),
        _ => {}
    }
    true
}

// The strip under the header bar: the current tab raised on the list's colour with an accent edge on top,
// the others as plain names; a × on the current one when there are several; '+' after the last.
// Under the mouse (as browser tabs): another tab lightens, the × or '+' gets a shaded square.
// Each name follows its folder's icon (icons[k], from tab_icons_of) when the tabs are wide enough for one.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn paint_tabs(
    dc: HDC,
    pg: &PaneGeo,
    tabs: &[String],
    cur: usize,
    dpi: i32,
    font: HFONT,
    accent: u32,
    hot: Option<HeadHot>,
    icons: Option<(&IImageList, &[i32])>,
) {
    let s = |v: i32| v * dpi / 96;
    if pg.tabs.bottom <= pg.tabs.top {
        return;
    }
    fill(dc, pg.tabs, pal().bg);
    let (rects, plus) = tab_rects(pg.tabs, &tab_wants(tabs, font, dpi), dpi);
    // icons or not, once for the whole strip (tab_icon_rect), so no single tab drops its icon
    let icons = icons.filter(|_| !rects.is_empty() && rects.iter().all(|r| tab_icon_rect(*r, tabs.len() > 1, dpi).is_some()));
    // a hot × / '+': a square centred on the glyph, shaded as a pressed header button
    let square = |c: RECT, under: u32| {
        let (d, x, y) = (s(16), (c.left + c.right) / 2 - s(8), (c.top + c.bottom) / 2 - s(8));
        round_fill(dc, RECT { left: x, top: y, right: x + d, bottom: y + d }, s(3), blend(under, pal().text, press_tint(false, true)), under);
    };
    let lit = |k: usize| k != cur && hot == Some(HeadHot::Tab(k)); // hot may be stale (k >= n): then nothing matches
    for (k, (r, path)) in rects.iter().zip(tabs).enumerate() {
        let on = k == cur;
        let name = tab_name(path);
        let close = tab_close_at(*r, k, cur, tabs.len(), dpi);
        if on {
            fill(dc, *r, pal().card);
            fill(dc, RECT { bottom: r.top + s(2), ..*r }, accent);
        } else if lit(k) {
            fill(dc, *r, blend(pal().bg, pal().text, press_tint(false, false)));
        }
        if !on && k + 1 != cur && k + 1 < tabs.len() && !lit(k) && !lit(k + 1) {
            // hairline between two plain tabs (not against a lightened one)
            fill(dc, RECT { left: r.right - 1, top: r.top + s(5), right: r.right, bottom: r.bottom - s(5) }, pal().line);
        }
        // no icon to draw (none known, GetIcon failed): the name stays where it was without icons
        let mut left = r.left + s(8);
        if let (Some((il, ixs)), Some(ir)) = (icons, tab_icon_rect(*r, tabs.len() > 1, dpi)) {
            if ixs.get(k).is_some_and(|&n| n >= 0 && shell_icon(dc, il, n, ir)) {
                left = r.left + s(28);
            }
        }
        let right = close.map_or(r.right - s(8), |c| c.left);
        let label = RECT { left, right, ..*r };
        text(dc, label, &name, font, if on || lit(k) { pal().text } else { pal().sub }, DT_LEFT);
        if let Some(c) = close {
            let hot_x = hot == Some(HeadHot::Close(k));
            if hot_x {
                square(c, pal().card);
            }
            text(dc, c, "×", font, if hot_x { pal().text } else { pal().sub }, DT_CENTER);
        }
    }
    let hot_plus = hot == Some(HeadHot::Plus);
    if hot_plus {
        square(plus, pal().bg);
    }
    text(dc, plus, "+", font, if hot_plus { pal().text } else { pal().sub }, DT_CENTER);
}
