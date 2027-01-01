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

// A burst's later folder from another app (ext_open): a new tab at place k of pane i, nothing browsed.
pub(crate) unsafe fn put_tab_behind(i: usize, k: usize, path: &str) {
    if app(|a| a.s.put_tab(i, k, path)) {
        repaint_tabs(i);
        rehover_pane(i);
    }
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
// The user's pick: gone to, a network folder is looked at first (looked); false while it hasn't answered.
pub(crate) unsafe fn open_folder_as(i: usize, path: &str, how: Open, off: bool) -> bool {
    let to = path.to_string();
    let then = move || {
        // an address typed for it (Alt+Enter) gives way, as in go_text
        if open_folder_now(i, &to, how, off) && how == Open::Front {
            if let Some(e) = pane_ctl(i, ID_EDIT) {
                addr_reset(i, e);
            }
        }
    };
    (how == Open::Behind || looked(i, path, Fail::FolderCantOpen, path, then)) && open_folder_now(i, path, how, off)
}

// open_folder_as without the look.
pub(crate) unsafe fn open_folder_now(i: usize, path: &str, how: Open, off: bool) -> bool {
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

pub(crate) unsafe fn pick_tab_now(i: usize, k: usize) -> bool {
    tab_go(i, |s| s.pick_tab(i, k))
}

// The user's pick: a network folder is looked at first (looked). Until it answers the current tab stays marked, and
// then tab k is gone to only if it still holds that folder.
pub(crate) unsafe fn pick_tab(i: usize, k: usize) -> bool {
    if let Some(to) = app(|a| a.s.tab_list(i).get(k).filter(|_| k != a.s.tab[i]).cloned()) {
        let same = to.clone();
        let then = move || {
            if app(|a| a.s.tab_list(i).get(k) == Some(&same)) {
                tab_said(i, false, || pick_tab_now(i, k));
            }
        };
        if !looked(i, &to, Fail::FolderCantOpen, &to, then) {
            return false;
        }
    }
    pick_tab_now(i, k)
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

// Alt+Shift+1 … 9, the tab menu's Move to another pane: tab k of pane i opens as a new tab after pane j's current
// one and is gone to, the focus following it; only once it opened does it leave pane i (as a move, not a close:
// Ctrl+Shift+T doesn't bring it back). Pane i's only tab stays. Only the folder goes: not its history, filter or selection.
pub(crate) unsafe fn send_tab(i: usize, k: usize, j: usize) {
    let (path, n, live) = app(|a| {
        let t = a.s.tab_list(i);
        (t.get(k).cloned(), t.len(), j < a.s.panes() && a.panes.get(j).is_some_and(|p| p.is_some()))
    });
    let Some(path) = path.filter(|p| tab_path_ok(p)) else { return fail(Fail::SendCant, "") };
    if j == i {
        return fail(Fail::TabSamePane, "");
    }
    if !live {
        return fail(Fail::SendCant, "");
    }
    // as Ctrl+P: active first, so the new tab is read out once its folder has opened (on_nav)
    set_active_keep(j, true);
    let mut went = false;
    tab_said(j, false, || {
        went = open_in_tabs(j, std::slice::from_ref(&path), true);
        went
    });
    if !went {
        // tab_go said why (FolderCantOpen); the tab stays where it was
        set_active_keep(i, true);
        return focus_view(i);
    }
    if n > 1 {
        // the tab stays here too only when no other tab, nor This PC, could be opened (close_cur undid it and said so)
        drop_tab(i, k);
    } else {
        let p = (j + 1).to_string();
        set_note(tr("Opened in pane {p} as a new tab · this pane's only tab stays", "패널 {p}에 새 탭으로 열었습니다 · 이 패널의 하나뿐인 탭은 남깁니다").replace("{p}", &p));
    }
    focus_view(j);
    flash_pane(j);
}

// The tab menu's "Move to another pane" items: command TAB_PANE_CMD + pane.
const TAB_PANE_CMD: usize = 100;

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
    let closed = app(|a| a.closed.iter().any(|c| matches!(c, Closed::Tab(_))));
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
        // after Move right: the other panes, "1 · Downloads\tAlt+Shift+1" (no key past 9), this one greyed
        if id == 4 {
            if let Ok(sub) = CreatePopupMenu() {
                let panes = app(|a| (0..a.s.panes()).map(|p| (a.panes[p].is_some(), place_label(&a.s.paths[p]))).collect::<Vec<_>>());
                for (p, (live, name)) in panes.iter().enumerate() {
                    let key = if p < 9 { format!("\tAlt+Shift+{}", p + 1) } else { String::new() };
                    let text = format!("{} · {}", p + 1, name.replace('&', "&&")) + &key;
                    _ = AppendMenuW(sub, on(*live && p != i), TAB_PANE_CMD + p, &HSTRING::from(text));
                }
                _ = AppendMenuW(menu, on(panes.len() > 1) | MF_POPUP, sub.0 as usize, &HSTRING::from(tr("Move to another pane", "다른 패널로 옮기기")));
            }
        }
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
        // send_tab puts the focus where the tab went (or back here)
        p if p >= TAB_PANE_CMD as i32 => return send_tab(i, k, p as usize - TAB_PANE_CMD),
        _ => {}
    }
    focus_view(i);
}

// The first tab of `order` that `go` opens. One whose server doesn't answer `ask` is passed over, and so are the
// other tabs on that share, unasked.
pub(crate) fn first_open(order: &[usize], tabs: &[String], mut ask: impl FnMut(&str) -> Look, mut go: impl FnMut(usize) -> bool) -> Option<usize> {
    let mut down = Vec::new();
    order.iter().copied().find(|&n| {
        let vol = vol_key(&tabs[n]);
        if down.contains(&vol) {
            return false;
        }
        if ask(&tabs[n]) != Look::Now {
            down.push(vol);
            return false;
        }
        go(n)
    })
}

// Closes the current tab k, as a browser does whatever its other tabs are up to: gone to is the nearest tab that
// opens (close_order). None does: the nearest one that is only out of reach waits on This PC (step_off). Nothing to
// wait for either: undone, and said. True when a browse was started.
unsafe fn close_cur(i: usize, k: usize) -> bool {
    static BUSY: AtomicUsize = AtomicUsize::new(0); // not looked's: dead shares asked here don't use up its workers
    let list = app(|a| a.s.tab_list(i));
    let order = close_order(k, list.len());
    let Some(&first) = order.first() else { return false };
    // the closed tab's own wait for a folder (unplugged) goes with it
    let (tabs, path, mark) = app(|a| ((a.s.tabs[i].clone(), a.s.tab[i]), a.s.paths[i].clone(), a.panes[i].as_mut().and_then(|p| p.unplugged.take())));
    let start = |n: usize, to: &str| {
        app(|a| {
            a.s.close_tab_to(i, k, n);
            hold_lock(a, i, to); // as in tab_go
        })
    };
    let undo = || {
        app(|a| {
            (a.s.tabs[i], a.s.tab[i]) = tabs.clone();
            if a.s.paths[i].is_empty() {
                a.s.paths[i] = path.clone(); // go_near cleared it: the tab tried shows the same folder
            }
            a.panes[i].as_mut().map(|p| p.lock_hold = None)
        });
    };
    let ask = |p: &str| look(p, LOOK_WAIT, &BUSY, net_probe, |_| ());
    let go = |n: usize| {
        start(n, &list[n]);
        let ok = go_again(i, &list[n]);
        if !ok {
            undo();
        }
        ok
    };
    let mut went = first_open(&order, &list, ask, go).is_some();
    if !went {
        if let Some(&n) = order.iter().find(|&&n| out_of_reach(&list[n])) {
            start(n, THIS_PC);
            went = step_off(i, &list[n]);
            if went {
                say_waiting(&list[n]);
            } else {
                undo();
            }
        }
    }
    if !went {
        app(|a| a.panes[i].as_mut().map(|p| p.unplugged = mark));
        fail(Fail::FolderCantOpen, &list[first]);
    }
    repaint_tabs(i);
    rehover_pane(i);
    went
}

// Tab k goes from pane i's list (never its last one: the callers see to that).
unsafe fn drop_tab(i: usize, k: usize) -> bool {
    if k == app(|a| a.s.tab[i]) { close_cur(i, k) } else { tab_go(i, |s| s.close_tab(i, k)) }
}

pub(crate) unsafe fn close_tab(i: usize, k: usize) -> bool {
    let list = app(|a| a.s.tab_list(i));
    if list.len() < 2 {
        fail(Fail::LastTab, ""); // the last tab stays
        return false;
    }
    let went = drop_tab(i, k);
    // noted only when it did close: a current tab with nowhere to go stays (close_cur undid it)
    if let Some(path) = list.get(k).filter(|_| app(|a| a.s.tab_list(i).len()) < list.len()) {
        app(|a| note_closed(&mut a.closed, Closed::Tab(ClosedTab { pane: i, at: k, path: path.clone() })));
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

// A closed pane, for Ctrl+Shift+T: what its slot held in the session (the raw tabs, there with tabs off too) and
// where it was.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ClosedPane {
    pub(crate) path: String,
    pub(crate) tabs: Vec<String>,
    pub(crate) tab: usize,
    pub(crate) view: (i32, i32),
    pub(crate) cols: String,
    pub(crate) tint: u8,
    pub(crate) spot: PaneSpot,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Closed {
    Tab(ClosedTab),
    Pane(ClosedPane),
}

impl Closed {
    // The pane a tab was closed in, by number: it follows that pane when panes change slots.
    pub(crate) fn pane_mut(&mut self) -> Option<&mut usize> {
        match self {
            Closed::Tab(t) => Some(&mut t.pane),
            Closed::Pane(_) => None,
        }
    }

    // Every folder in it, for one renamed since (shell_tick).
    pub(crate) fn paths_mut(&mut self) -> Vec<&mut String> {
        match self {
            Closed::Tab(t) => vec![&mut t.path],
            Closed::Pane(p) => p.tabs.iter_mut().chain([&mut p.path]).collect(),
        }
    }
}

// How many closed tabs and panes together Ctrl+Shift+T can bring back (this run only; never saved).
pub(crate) const CLOSED_TABS_MAX: usize = 20;

// Newest last; past CLOSED_TABS_MAX the oldest goes.
pub(crate) fn note_closed(list: &mut Vec<Closed>, c: Closed) {
    list.push(c);
    if list.len() > CLOSED_TABS_MAX {
        list.drain(..list.len() - CLOSED_TABS_MAX);
    }
}

// What Ctrl+Shift+T brings back next: the last one closed; with tabs off the last pane.
pub(crate) fn last_closed(list: &[Closed], tabs: bool) -> Option<usize> {
    list.iter().rposition(|c| tabs || matches!(c, Closed::Pane(_)))
}

// The tab menu's Reopen, and Ctrl+Shift+T when a tab was closed last (reopen_last): the last closed tab, past any
// panes closed since, back in pane i, at its old place when it was closed there (else right after the current tab),
// made current. Taken off the list even when its folder can't be opened, so it can't block the older ones. True when
// a browse was started.
pub(crate) unsafe fn reopen_closed_tab(i: usize) -> bool {
    let last = app(|a| {
        let k = a.closed.iter().rposition(|c| matches!(c, Closed::Tab(_)))?;
        Some(a.closed.remove(k))
    });
    let Some(Closed::Tab(t)) = last else {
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

// ---------- tab hover card ----------
// Chrome's and Edge's tab hover cards, Windows 11 Explorer's tab tooltips: a tab whose name is cut short (or two
// 'Documents' on different drives) shows its icon, whole name and whole path once the pointer rests on it.

pub(crate) const TIMER_TAB_CARD: usize = 1590; // on main: the pointer rested on a tab, then the shown card's watch
const CARD_WAIT_MS: u32 = 500;
const CARD_WATCH_MS: u32 = 100;
const CARD_FADE_MS: u128 = 120;
const CARD_FADE_TIMER: usize = 1; // on the card itself: next step of its fade-in

// The tab the card is for: its pane window, number, folder and place on screen when it was aimed at.
#[derive(Clone, PartialEq)]
struct CardAim {
    pane: HWND,
    k: usize,
    path: String,
    tab: RECT,
}

// What the card shows, in its client coordinates (tab_card_show lays it out, card_proc paints it).
struct CardBody {
    icon: Option<(RECT, i32)>,
    lines: Vec<(RECT, String, u8)>, // 0: the name (bold), 1: path, 2: "Tab 2 of 3"
}

thread_local! {
    static CARD_AIM: RefCell<Option<CardAim>> = const { RefCell::new(None) };
    static CARD_UP: Cell<Option<Instant>> = const { Cell::new(None) }; // shown since (the fade-in counts from it)
    static CARD_QUIET: Cell<Option<(HWND, usize)>> = const { Cell::new(None) }; // a click or key hid it on this tab
    static CARD_WND: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static CARD_BODY: RefCell<Option<CardBody>> = const { RefCell::new(None) };
    static CARD_BOLD: Cell<(HFONT, HFONT)> = const { Cell::new((HFONT(std::ptr::null_mut()), HFONT(std::ptr::null_mut()))) }; // (font, its bold)
}

/// Where the card goes: just under the tab, from its left edge, inside the work area; above the tab when below
/// has no room, never wider or taller than the work area. `size`: the card's (width, height).
pub(crate) fn tab_card_rect(tab: RECT, work: RECT, size: (i32, i32), dpi: i32) -> RECT {
    let gap = 4 * dpi / 96;
    let w = size.0.min(work.right - work.left).max(0);
    let h = size.1.min(work.bottom - work.top).max(0);
    let left = tab.left.min(work.right - w).max(work.left);
    let below = tab.bottom + gap;
    let top = if below + h <= work.bottom || tab.top - gap - h < work.top { below.min(work.bottom - h) } else { tab.top - gap - h };
    let top = top.max(work.top);
    RECT { left, top, right: left + w, bottom: top + h }
}

/// The text cut in the middle with '…' to fit `max_w` (`w` measures), keeping more of its end (the folder's
/// own name) than of its start.
pub(crate) fn mid_cut_w(s: &str, max_w: i32, w: &impl Fn(&str) -> i32) -> String {
    mid_cut_part(s, 3, max_w, w)
}

/// mid_cut_w keeping one `part`th of the characters that fit from the start (2: half and half) and the rest from
/// the end. A letter and its marks, or an emoji of several characters, stays whole or goes.
pub(crate) fn mid_cut_part(s: &str, part: usize, max_w: i32, w: &impl Fn(&str) -> i32) -> String {
    if w(s) <= max_w {
        return s.to_string();
    }
    let ch: Vec<char> = s.chars().collect();
    let joins = |c: char| matches!(c, '\u{300}'..='\u{36F}' | '\u{1160}'..='\u{11FF}' | '\u{200D}' | '\u{3099}' | '\u{309A}' | '\u{FE00}'..='\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}');
    let inside = |i: usize| i > 0 && i < ch.len() && (joins(ch[i]) || ch[i - 1] == '\u{200D}');
    let make = |keep: usize| {
        let (mut head, mut tail) = (keep / part, ch.len() - (keep - keep / part));
        while inside(head) {
            head -= 1;
        }
        while inside(tail) {
            tail += 1;
        }
        let mut t: String = ch[..head].iter().collect();
        t.push('…');
        t.extend(&ch[tail..]);
        t
    };
    // the most characters kept that still fit (width grows with them)
    let (mut lo, mut hi) = (0, ch.len().saturating_sub(1));
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if w(&make(mid)) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    make(lo)
}

/// A path in at most two lines of `max_w`: whole when it fits, else broken after the last '\' that keeps the
/// first line within it (a first folder too long for that: broken at the last character that fits), the second
/// line cut in the middle with '…' when it is still too long.
pub(crate) fn card_path_lines(path: &str, max_w: i32, w: impl Fn(&str) -> i32) -> Vec<String> {
    if path.is_empty() {
        return Vec::new();
    }
    if w(path) <= max_w {
        return vec![path.to_string()];
    }
    // (a '\' of a share's leading "\\" is no place to break: that line would hold nothing)
    let cut = path.match_indices('\\').map(|(i, _)| i + 1).filter(|&i| i < path.len() && !path[..i].trim_start_matches('\\').is_empty()).take_while(|&i| w(&path[..i]) <= max_w).last();
    let cut = cut
        .or_else(|| path.char_indices().map(|(i, _)| i).skip(1).take_while(|&i| w(&path[..i]) <= max_w).last())
        .unwrap_or_else(|| path.chars().next().map_or(0, char::len_utf8));
    vec![path[..cut].to_string(), mid_cut_w(&path[cut..], max_w, &w)]
}

// The tab's index of its pane and its folder and rectangle on screen now (None: no such tab, tabs off, pane gone).
unsafe fn tab_place(pane: HWND, k: usize) -> Option<(usize, String, RECT)> {
    if !tabs_on() {
        return None;
    }
    let i = app(|a| a.panes.iter().position(|p| p.as_ref().is_some_and(|p| p.hwnd == pane)))?;
    let (list, font, dpi) = app(|a| (a.s.tab_list(i), a.font, a.dpi));
    let path = list.get(k)?.clone();
    let (rects, _) = tab_rects(pane_geo_of(pane, dpi).tabs, &tab_wants(&list, font, dpi), dpi);
    let r = *rects.get(k)?;
    let (mut a, mut b) = (POINT { x: r.left, y: r.top }, POINT { x: r.right, y: r.bottom });
    _ = ClientToScreen(pane, &mut a);
    _ = ClientToScreen(pane, &mut b);
    Some((i, path, RECT { left: a.x, top: a.y, right: b.x, bottom: b.y }))
}

fn card_tab(t: Option<HeadHot>) -> Option<usize> {
    match t {
        Some(HeadHot::Tab(k) | HeadHot::Close(k)) => Some(k), // the current tab's × is still that tab
        _ => None,
    }
}

/// The pointer moved in a pane window (WM_MOUSEMOVE, before head_hover): over a tab with no button down the wait
/// starts, or a shown card moves to this tab at once; anywhere else it goes.
pub(crate) unsafe fn tab_card_hover(pane: HWND, hot: Option<HeadHot>, buttons: bool) {
    let on = card_tab(hot).filter(|_| tabs_on());
    if CARD_QUIET.get().is_some_and(|q| Some(q) != on.map(|k| (pane, k))) {
        CARD_QUIET.set(None); // off the tab it was for (a button held on that tab keeps it: no card after the click)
    }
    let Some(k) = on.filter(|_| !buttons) else {
        tab_card_off();
        return;
    };
    if CARD_QUIET.get() == Some((pane, k)) {
        return; // clicked or typed on this tab: not again until the pointer leaves it
    }
    if CARD_AIM.with_borrow(|a| a.as_ref().is_some_and(|a| a.pane == pane && a.k == k)) {
        return; // waiting or shown for this tab already
    }
    let Some((_, path, tab)) = tab_place(pane, k) else {
        tab_card_off();
        return;
    };
    let aim = CardAim { pane, k, path, tab };
    let main = app(|a| a.main);
    if CARD_UP.get().is_some() {
        // shown: on to the next tab without the wait, as Chrome's
        if !tab_card_show(main, &aim) {
            tab_card_off();
            return;
        }
        CARD_AIM.set(Some(aim));
    } else {
        CARD_AIM.set(Some(aim));
        SetTimer(Some(main), TIMER_TAB_CARD, CARD_WAIT_MS, None);
    }
}

/// head_hover: what is under the pointer in pane `h` changed. Off that tab (the strip left, a drag's tab lit),
/// the card goes.
pub(crate) unsafe fn tab_card_follow(h: HWND, t: Option<HeadHot>) {
    // Off the tab a click quieted (into the list below, which sends this pane only WM_MOUSELEAVE): it may show again.
    if CARD_QUIET.get().is_some_and(|(qh, qk)| qh == h && card_tab(t) != Some(qk)) {
        CARD_QUIET.set(None);
    }
    let mine = CARD_AIM.with_borrow(|a| a.as_ref().map(|a| a.pane == h && card_tab(t) == Some(a.k)));
    if mine == Some(false) {
        tab_card_off();
    }
}

/// A click, wheel or key (pre_translate): the card goes and stays away from that tab until the pointer leaves it.
pub(crate) unsafe fn tab_card_input() {
    let on = app(|a| a.head_hot.and_then(|(h, t)| card_tab(Some(t)).map(|k| (h, k))));
    if on.is_some() {
        CARD_QUIET.set(on);
    }
    tab_card_off();
}

/// The card gone, the wait or watch stopped. Cheap when there is nothing.
pub(crate) unsafe fn tab_card_off() {
    let aimed = CARD_AIM.take().is_some();
    let up = CARD_UP.take().is_some();
    if !aimed && !up {
        return;
    }
    _ = KillTimer(Some(app(|a| a.main)), TIMER_TAB_CARD);
    if up {
        let w = CARD_WND.get();
        _ = KillTimer(Some(w), CARD_FADE_TIMER);
        _ = ShowWindow(w, SW_HIDE);
    }
}

// TIMER_TAB_CARD: after the wait the card shows if all still holds; then the same check every CARD_WATCH_MS hides it
// as soon as one fails (as Ctrl's keycaps): a button down, Grids not in front (Alt+Tab, a dialog, the switcher),
// a menu, drag, move or resize, a drop being aimed, the tabs turned off, the pointer off that tab, or the tab no
// longer that folder in that place (closed, moved, another session, a new layout, size, DPI or language).
pub(crate) unsafe fn tab_card_tick(main: HWND) {
    let Some(aim) = CARD_AIM.with_borrow(Clone::clone) else {
        tab_card_off();
        _ = KillTimer(Some(main), TIMER_TAB_CARD);
        return;
    };
    let down = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2].into_iter().any(|k| GetAsyncKeyState(k.0 as i32) < 0);
    let (enabled, menu, busy) = hold_state(main);
    let front = GetForegroundWindow() == main && IsWindowVisible(main).as_bool() && !IsIconic(main).as_bool();
    let mut p = POINT::default();
    let over = GetCursorPos(&mut p).is_ok() && WindowFromPoint(p) == aim.pane && ScreenToClient(aim.pane, &mut p).as_bool();
    let ok = !down
        && front
        && enabled
        && !menu
        && !busy
        && app(|a| a.drop_hover.is_invalid())
        && over
        && card_tab(head_hot_of(aim.pane, p.x, p.y)) == Some(aim.k)
        && tab_place(aim.pane, aim.k).is_some_and(|(_, path, tab)| path == aim.path && tab == aim.tab);
    if !ok {
        tab_card_off();
    } else if CARD_UP.get().is_none() {
        if tab_card_show(main, &aim) {
            SetTimer(Some(main), TIMER_TAB_CARD, CARD_WATCH_MS, None);
        } else {
            tab_card_off();
        }
    }
}

// The bold of `font` for the card's name, made once per font.
unsafe fn card_bold(font: HFONT) -> HFONT {
    let (base, bold) = CARD_BOLD.get();
    if base == font && !bold.is_invalid() {
        return bold;
    }
    if !bold.is_invalid() {
        _ = DeleteObject(bold.into());
    }
    let mut lf = LOGFONTW::default();
    GetObjectW(font.into(), size_of::<LOGFONTW>() as i32, Some(&mut lf as *mut _ as _));
    let made = CreateFontIndirectW(&LOGFONTW { lfWeight: 600, ..lf });
    CARD_BOLD.set((font, made));
    if made.is_invalid() {
        font
    } else {
        made
    }
}

// Lays the card out for the aimed tab and shows it there (fading in when Windows animates), or moves a shown one.
// False: nothing could be shown.
unsafe fn tab_card_show(main: HWND, aim: &CardAim) -> bool {
    let Some((i, _, _)) = tab_place(aim.pane, aim.k) else { return false };
    let (font, small, dpi, n, icon) = app(|a| {
        let (list, cur) = (a.s.tab_list(i), a.s.tab[i]);
        let icon = tab_icons_of(a, i, &list, cur).get(aim.k).copied().unwrap_or(-1);
        (a.font, a.small_font, a.dpi, list.len(), icon)
    });
    let s = |v: i32| v * dpi / 96;
    let bold = card_bold(font);
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let work = if GetMonitorInfoW(MonitorFromRect(&aim.tab, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() && mi.rcWork.right > mi.rcWork.left {
        mi.rcWork
    } else {
        RECT { left: i32::MIN / 4, top: i32::MIN / 4, right: i32::MAX / 4, bottom: i32::MAX / 4 }
    };
    let (pad_x, pad_y, ic) = (s(10), s(8), s(32));
    let icon = (icon >= 0 && small_ilist().is_some()).then_some(icon);
    let text_x = pad_x + icon.map_or(0, |_| ic + s(10));
    let most = s(520).min(((work.right - work.left) as i64 * 9 / 10) as i32); // (i64: the stand-in area's ×9 is past i32)
    let max_w = (most - text_x - pad_x).max(s(80));
    // lines: (text, font kind); a shell place's path would be its name again (or a GUID), so it has none
    let mut lines: Vec<(String, u8)> = vec![(tab_name(&aim.path), 0)];
    let dc = GetDC(None);
    let measure = |t: &str, f: HFONT| {
        let u: Vec<u16> = t.encode_utf16().collect();
        let old = SelectObject(dc, f.into());
        let mut sz = SIZE::default();
        _ = GetTextExtentPoint32W(dc, &u, &mut sz);
        SelectObject(dc, old);
        (sz.cx, sz.cy)
    };
    let shell = aim.path.starts_with("::") || shell_place(&aim.path, KO.load(Ordering::Relaxed)).is_some();
    if !shell {
        lines.extend(card_path_lines(&aim.path, max_w, |t| measure(t, font).0).into_iter().map(|l| (l, 1)));
    }
    if n > 1 {
        lines.push((tr("Tab {k} of {n}", "탭 {k}/{n}").replace("{k}", &(aim.k + 1).to_string()).replace("{n}", &n.to_string()), 2));
    }
    let font_of = |kind: u8| match kind {
        0 => bold,
        1 => font,
        _ => small,
    };
    let sizes: Vec<(i32, i32)> = lines.iter().map(|(t, kind)| measure(t, font_of(*kind))).collect();
    ReleaseDC(None, dc);
    let text_w = sizes.iter().map(|z| z.0).max().unwrap_or(0).min(max_w);
    let mut y = pad_y;
    let mut body = CardBody { icon: icon.map(|n| (RECT { left: pad_x, top: pad_y, right: pad_x + ic, bottom: pad_y + ic }, n)), lines: Vec::new() };
    for (k, ((t, kind), (_, h))) in lines.into_iter().zip(sizes).enumerate() {
        if kind == 2 && k > 0 {
            y += s(4);
        }
        body.lines.push((RECT { left: text_x, top: y, right: text_x + text_w, bottom: y + h }, t, kind));
        y += h + s(1);
    }
    let size = (text_x + text_w + pad_x, (y - s(1)).max(icon.map_or(0, |_| pad_y + ic)) + pad_y);
    let r = tab_card_rect(aim.tab, work, size, dpi);
    CARD_BODY.set(Some(body));
    let mut w = CARD_WND.get();
    if w.is_invalid() || !IsWindow(Some(w)).as_bool() {
        let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let Ok(made) = CreateWindowExW(ex, w!("GridsTabCard"), w!(""), WS_POPUP, 0, 0, 0, 0, Some(main), None, None, None) else { return false };
        w = made;
        CARD_WND.set(w);
    }
    popup_chrome(w); // not in redraw_popups: the theme's corners and edge each time it shows
    let fresh = CARD_UP.get().is_none();
    let fade = fresh && load_animate();
    if fresh {
        _ = SetLayeredWindowAttributes(w, COLORREF(0), if fade { 0 } else { 255 }, LWA_ALPHA);
    }
    _ = SetWindowPos(w, Some(HWND_TOP), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    _ = InvalidateRect(Some(w), None, false);
    _ = UpdateWindow(w);
    if fresh {
        CARD_UP.set(Some(Instant::now()));
        if fade {
            SetTimer(Some(w), CARD_FADE_TIMER, 15, None);
        }
    }
    true
}

pub(crate) extern "system" fn card_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER if wp.0 == CARD_FADE_TIMER => {
                let ms = CARD_UP.get().map_or(CARD_FADE_MS, |t| t.elapsed().as_millis());
                let alpha = (ms.min(CARD_FADE_MS) * 255 / CARD_FADE_MS) as u8;
                _ = SetLayeredWindowAttributes(h, COLORREF(0), alpha, LWA_ALPHA);
                if alpha == 255 {
                    _ = KillTimer(Some(h), CARD_FADE_TIMER);
                }
            }
            WM_NCHITTEST => return LRESULT(HTTRANSPARENT as isize),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let (font, small) = app(|a| (a.font, a.small_font));
                let bold = card_bold(font);
                let ilist = small_ilist(); // outside app(..): the shell may send messages back
                buffered(h, |dc, rc| {
                    let p = pal();
                    fill(dc, rc, p.card);
                    frame(dc, rc, 1, p.line);
                    // a copy: the shell may send messages back while it draws the icon
                    let Some((icon, lines)) = CARD_BODY.with_borrow(|b| b.as_ref().map(|b| (b.icon, b.lines.clone()))) else { return };
                    if let (Some((r, n)), Some(il)) = (icon, ilist.as_ref()) {
                        shell_icon(dc, il, n, r);
                    }
                    for (r, t, kind) in lines {
                        let (f, c) = match kind {
                            0 => (bold, p.text),
                            1 => (font, p.sub),
                            _ => (small, p.sub),
                        };
                        text(dc, r, &t, f, c, DT_LEFT);
                    }
                });
            }
            // main minimised and back: an owned popup comes back with it; the card is not to (tab_card_tick took it off)
            WM_SHOWWINDOW if lp.0 != 0 => {}
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}
