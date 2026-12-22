use crate::*;

// ---------- shell tree (sidebar) ----------

#[implement(INameSpaceTreeControlEvents)]
pub(crate) struct TreeEvents;

impl INameSpaceTreeControlEvents_Impl for TreeEvents_Impl {
    fn OnItemClick(&self, psi: Ref<IShellItem>, hit: u32, click: u32) -> Result<()> {
        // Re-clicking the already selected folder fires no selection change; navigate here instead.
        let on_item = hit & NSTCEHT_ONITEM.0 as u32 != 0 && click & NSTCECT_LBUTTON.0 as u32 != 0;
        if let (true, Some(si), Some(t)) = (on_item, psi.as_ref(), app(|a| a.tree.clone())) {
            if unsafe { t.GetItemState(si, NSTCIS_SELECTED.0 as u32) }.unwrap_or(0) != 0 {
                unsafe { browse_item(app(|a| a.s.active), &real_item(si)) };
            }
        }
        Err(S_FALSE.into()) // let the tree do its default handling
    }
    fn OnSelectionChanged(&self, sel: Ref<IShellItemArray>) -> Result<()> {
        // The tree selects its root on its own at startup; only follow selections right after user input.
        // (Focus is no good here: on a click the selection changes before the tree takes focus.)
        let user = app(|a| std::mem::take(&mut a.tree_input));
        if let Some(item) = sel.as_ref().filter(|_| user).and_then(|s| unsafe { s.GetItemAt(0) }.ok()) {
            unsafe { browse_item(app(|a| a.s.active), &real_item(&item)) };
        }
        Ok(())
    }
    fn OnPropertyItemCommit(&self, _: Ref<IShellItem>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnItemStateChanging(&self, _: Ref<IShellItem>, _: u32, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnItemStateChanged(&self, _: Ref<IShellItem>, _: u32, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnKeyboardInput(&self, _: u32, _: WPARAM, _: LPARAM) -> Result<()> {
        Err(S_FALSE.into())
    }
    fn OnBeforeExpand(&self, _: Ref<IShellItem>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnAfterExpand(&self, _: Ref<IShellItem>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnBeginLabelEdit(&self, _: Ref<IShellItem>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnEndLabelEdit(&self, _: Ref<IShellItem>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnGetToolTip(&self, _: Ref<IShellItem>, _: PWSTR, _: i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnBeforeItemDelete(&self, _: Ref<IShellItem>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnItemAdded(&self, _: Ref<IShellItem>, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnItemDeleted(&self, _: Ref<IShellItem>, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnBeforeContextMenu(&self, _: Ref<IShellItem>, _: *const GUID, _: *mut *mut core::ffi::c_void) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnAfterContextMenu(&self, _: Ref<IShellItem>, _: Ref<IContextMenu>, _: *const GUID, _: *mut *mut core::ffi::c_void) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnBeforeStateImageChange(&self, _: Ref<IShellItem>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn OnGetDefaultIconIndex(&self, _: Ref<IShellItem>, _: *mut i32, _: *mut i32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

pub(crate) unsafe fn create_tree(main: HWND) -> Result<(INameSpaceTreeControl, HWND)> {
    let t: INameSpaceTreeControl = CoCreateInstance(&NamespaceTreeControl, None, CLSCTX_INPROC_SERVER)?;
    let style = NSTCS_HASEXPANDOS.0
        | NSTCS_ROOTHASEXPANDO.0
        | NSTCS_FADEINOUTEXPANDOS.0
        | NSTCS_NOINFOTIP.0
        | NSTCS_ALLOWJUNCTIONS.0
        | NSTCS_SHOWSELECTIONALWAYS.0
        | NSTCS_FULLROWSELECT.0
        | NSTCS_HORIZONTALSCROLL.0; // a real scrollbar, so a deep folder can be scrolled into view (AUTOHSCROLL has none)
    t.Initialize(main, &RECT::default(), style as u32)?;
    let root: IShellItem = SHGetKnownFolderItem(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None)?;
    t.AppendRoot(&root, SHCONTF_FOLDERS.0 as u32, NSTCRS_EXPANDED.0 as u32, None)?;
    let quick = if app(|a| a.s.tree_quick) { add_quick(&t) } else { None };
    app(|a| a.quick_root = quick);
    let ev: INameSpaceTreeControlEvents = TreeEvents.into();
    t.TreeAdvise(&ev)?;
    let h = t.cast::<IOleWindow>()?.GetWindow()?;
    Ok((t, h))
}

// ---------- Explorer's Quick access atop the tree: the folders pinned there (and, as Explorer is set, frequent ones) ----------

const QUICK_ACCESS: PCWSTR = w!("shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}");

// Quick access as the tree's first root, expanded. None when it can't be had (switched off by policy, say):
// the tree keeps just the Desktop, as before.
unsafe fn add_quick(t: &INameSpaceTreeControl) -> Option<IShellItem> {
    let q: IShellItem = SHCreateItemFromParsingName(QUICK_ACCESS, None).ok()?;
    let flags = (SHCONTF_FOLDERS.0 | SHCONTF_NAVIGATION_ENUM.0) as u32;
    t.InsertRoot(0, &q, flags, NSTCRS_EXPANDED.0 as u32, None).ok()?;
    Some(q)
}

// The favourites list's import (favourites.rs): the drive-path folders Quick access lists, enumerated as the tree
// does (folders only, so no recent files; no ZIPs). Only parsing names and attributes are asked, as device_scan
// does: no display name or icon of a share that may not answer.
pub(crate) unsafe fn quick_folders() -> Vec<String> {
    let mut out = Vec::new();
    quick_each(|sf, child, path| {
        let mut attr = SFGAO_FOLDER.0 | SFGAO_STREAM.0;
        if sf.GetAttributesOf(&[child], &mut attr).is_ok() && real_folder(attr) {
            out.push(path);
        }
    });
    out.retain(|p| drive_path(p));
    out
}

// Every item Quick access lists now, with its parsing name (a pin whose folder is gone too). None: it can't be listed.
pub(crate) unsafe fn quick_each(mut f: impl FnMut(&IShellFolder, *const ITEMIDLIST, String)) -> Option<()> {
    let q: IShellItem = SHCreateItemFromParsingName(QUICK_ACCESS, None).ok()?;
    let sf: IShellFolder = q.BindToHandler(None, &BHID_SFObject).ok()?;
    let mut en = None;
    let flags = (SHCONTF_FOLDERS.0 | SHCONTF_NAVIGATION_ENUM.0) as u32;
    if sf.EnumObjects(HWND::default(), flags, &mut en).is_err() {
        return None;
    }
    let Some(en) = en else { return Some(()) }; // S_FALSE: nothing there
    for _ in 0..256 {
        let mut one = [std::ptr::null_mut()];
        if en.Next(&mut one, None) != S_OK || one[0].is_null() {
            break;
        }
        let child = one[0] as *const ITEMIDLIST;
        let (mut sr, mut name) = (STRRET::default(), PWSTR::null());
        if sf.GetDisplayNameOf(child, SHGDN_FORPARSING, &mut sr).is_ok() && StrRetToStrW(&mut sr, Some(child), &mut name).is_ok() {
            f(&sf, child, pwstr(name));
        }
        CoTaskMemFree(Some(child as _));
    }
    Some(())
}

// View > Show Explorer Quick access in the folder tree: only that root goes in or out, the rest of the tree
// (what is expanded, the selection) stays. With no tree only the setting changes.
pub(crate) unsafe fn toggle_tree_quick() {
    let on = app(|a| {
        a.s.tree_quick ^= true;
        a.s.tree_quick
    });
    let Some(t) = app(|a| a.tree.clone()) else { return };
    if on {
        if app(|a| a.quick_root.is_none()) {
            let q = add_quick(&t);
            app(|a| a.quick_root = q);
        }
    } else if let Some(q) = app(|a| a.quick_root.take()) {
        // the selection may sit under the root going away: the tree then drops it or moves it to a
        // neighbour, which must not navigate; put it back on the active pane's folder instead
        app(|a| a.tree_input = false);
        _ = t.RemoveRoot(&q);
        let i = app(|a| a.s.active);
        if let Some(item) = view_of::<IFolderView2>(i).and_then(|fv| fv.GetFolder::<IShellItem>().ok()) {
            cancel_tree_sync(); // done right here
            sync_tree(&item);
            return;
        }
    }
    reveal_tree_selection();
}

/// "C:\..." : a folder on a drive letter. Only these are reopened by path from Quick access; a pinned share
/// that is offline would hold the window up while its path is parsed again.
pub(crate) fn drive_path(p: &str) -> bool {
    drive_letter(p).is_some_and(|(_, rest)| rest.starts_with('\\'))
}

// The real path of an item somewhere below the Quick access root (not the root itself), when it is a drive
// path. None for anything else: the Desktop side, Quick access itself, shares, shell places.
unsafe fn quick_path(si: &IShellItem) -> Option<String> {
    let root = app(|a| a.quick_root.clone())?;
    let r = SHGetIDListFromObject(&root).ok()?;
    let path = SHGetIDListFromObject(si).ok().map(|p| {
        let below = ILIsParent(r, p, false).as_bool() && !ILIsEqual(r, p).as_bool();
        let path = if below { name(p, SIGDN_DESKTOPABSOLUTEPARSING) } else { String::new() };
        CoTaskMemFree(Some(p as _));
        path
    });
    CoTaskMemFree(Some(r as _));
    path.filter(|p| drive_path(p))
}

// What a tree pick opens: a folder under Quick access by its real path, so the pane's address, tab and
// Recent hold that path rather than a Quick access item. Anything else (or a path that won't parse) as it is.
unsafe fn real_item(si: &IShellItem) -> IShellItem {
    quick_path(si).and_then(|p| SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(p), None).ok()).unwrap_or_else(|| si.clone())
}


// The sidebar follows the active pane: expand down to its folder and select it.
// (Programmatic selection doesn't navigate: OnSelectionChanged only follows user input.)
pub(crate) unsafe fn sync_tree(item: &IShellItem) {
    let Some((t, main, th)) = app(|a| a.tree.clone().map(|t| (t, a.main, a.tree_hwnd))) else { return };
    // Grids picks this selection itself: a mark left by a tree click that changed nothing must not navigate
    app(|a| a.tree_input = false);
    // a folder picked under Quick access opened by its real path: that row stays selected (and scrolled to),
    // rather than the selection jumping to the same folder on the Desktop side
    if let Ok(sel) = t.GetSelectedItems().and_then(|s| s.GetItemAt(0)) {
        if let Some(q) = quick_path(&sel) {
            let here = item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).map(|p| pwstr(p)).unwrap_or_default();
            if q.eq_ignore_ascii_case(&here) {
                return;
            }
        }
    }
    // the tree scrolls on its own when it selects; hide that and paint once, after the reveal
    let tv = FindWindowExW(Some(th), None, w!("SysTreeView32"), PCWSTR::null()).ok();
    if let Some(tv) = tv {
        SendMessageW(tv, WM_SETREDRAW, Some(WPARAM(0)), None);
    }
    _ = t.EnsureItemVisible(item);
    _ = t.SetItemState(item, NSTCIS_SELECTED.0 as u32, NSTCIS_SELECTED.0 as u32);
    reveal_tree_selection(); // turns redraw back on
    if let Some(tv) = tv {
        SendMessageW(tv, WM_SETREDRAW, Some(WPARAM(1)), None);
        _ = InvalidateRect(Some(tv), None, true);
    }
    start_reveal(main); // and again while the tree finishes expanding
}

/// TIMER_TREE_SYNC: the tree follows only while shown, only when asked since, and never over a click or key
/// that just reached the tree (its own pick goes on to navigate).
pub(crate) fn tree_sync_due(shown: bool, wanted: bool, tree_input: bool) -> bool {
    shown && wanted && !tree_input
}

// A pane moved or another pane became active: the tree follows a moment later (TIMER_TREE_SYNC), once,
// to whatever the active pane shows then. A hidden tree isn't expanded at all; showing it again syncs.
pub(crate) unsafe fn request_tree_sync() {
    let (main, shown) = app(|a| (a.main, a.s.tree && a.tree.is_some()));
    app(|a| a.tree_want = shown && !main.0.is_null());
    if main.0.is_null() {
        return;
    }
    if shown {
        SetTimer(Some(main), TIMER_TREE_SYNC, 100, None);
    } else {
        _ = KillTimer(Some(main), TIMER_TREE_SYNC);
    }
}

// Drops a waiting follow: the tree was hidden, or the user is picking in it.
pub(crate) unsafe fn cancel_tree_sync() {
    let main = app(|a| {
        a.tree_want = false;
        a.main
    });
    if !main.0.is_null() {
        _ = KillTimer(Some(main), TIMER_TREE_SYNC);
    }
}

// The tree selects the active pane's folder now.
pub(crate) unsafe fn sync_tree_active() {
    let i = app(|a| a.s.active);
    if let Some(item) = view_of::<IFolderView2>(i).and_then(|fv| fv.GetFolder::<IShellItem>().ok()) {
        sync_tree(&item);
    }
}

pub(crate) unsafe fn tree_sync_tick(h: HWND) {
    _ = KillTimer(Some(h), TIMER_TREE_SYNC);
    if app(|a| tree_sync_due(a.s.tree, std::mem::take(&mut a.tree_want), a.tree_input)) {
        sync_tree_active();
    }
}

// F6 into the tree: a waiting follow runs first, so the arrows start from the folder shown now.
pub(crate) unsafe fn flush_tree_sync() {
    if app(|a| a.tree_want) {
        cancel_tree_sync();
        if app(|a| a.s.tree && !a.tree_input) {
            sync_tree_active();
        }
    }
}

// Scrolls the tree so the selected folder is on screen: vertically, and sideways when deep nesting
// pushes its name past a narrow sidebar.
pub(crate) unsafe fn reveal_tree_selection() {
    let (th, dpi) = app(|a| (a.tree_hwnd, a.dpi));
    let Ok(tv) = FindWindowExW(Some(th), None, w!("SysTreeView32"), PCWSTR::null()) else { return };
    let item = SendMessageW(tv, TVM_GETNEXTITEM, Some(WPARAM(TVGN_CARET)), None).0;
    if item == 0 {
        return;
    }
    let label = || {
        let mut r = RECT::default();
        *(&mut r as *mut RECT as *mut isize) = item; // TVM_GETITEMRECT takes the item in the RECT
        let ok = SendMessageW(tv, TVM_GETITEMRECT, Some(WPARAM(1)), Some(LPARAM(&mut r as *mut _ as isize))).0 != 0;
        ok.then_some(r)
    };
    let mut c = RECT::default();
    _ = GetClientRect(tv, &mut c);
    if c.right == 0 {
        return; // not laid out yet; relayout asks again
    }
    let margin = 16 * dpi / 96;
    // all the scrolling happens unseen, then one repaint if anything moved
    let pos = || (GetScrollPos(tv, SB_HORZ), GetScrollPos(tv, SB_VERT));
    let before = pos();
    SendMessageW(tv, WM_SETREDRAW, Some(WPARAM(0)), None);
    SendMessageW(tv, TVM_ENSUREVISIBLE, None, Some(LPARAM(item)));
    // sideways, a line at a time (avoids guessing the tree's scroll units): the selected folder's name
    // wins over the roots on the left, which may get cut off. One direction only, so a name wider than
    // the sidebar can't bounce between the two rules.
    let left = label().is_some_and(|r| r.left < margin);
    for _ in 0..300 {
        match label() {
            Some(r) if left && r.left < margin && GetScrollPos(tv, SB_HORZ) > 0 => _ = SendMessageW(tv, WM_HSCROLL, Some(WPARAM(0)), None), // SB_LINELEFT
            Some(r) if !left && r.right > c.right && r.left > margin => _ = SendMessageW(tv, WM_HSCROLL, Some(WPARAM(1)), None), // SB_LINERIGHT
            _ => break,
        }
    }
    if !left && label().is_some_and(|r| r.left < margin) {
        SendMessageW(tv, WM_HSCROLL, Some(WPARAM(0)), None); // overshot: back one, so the next pass is a no-op
    }
    SendMessageW(tv, WM_SETREDRAW, Some(WPARAM(1)), None);
    if pos() != before {
        _ = InvalidateRect(Some(tv), None, true);
    }
}

// ---------- the selection colour's bar at the left end of the tree's selected row ----------

// The tree's sideways scroll at its last paint: when it moved, the bar (pinned to the tree's left edge)
// was scrolled away with the rows, so the whole tree is painted once more.
static TREE_HSCROLL: AtomicI32 = AtomicI32::new(0);

/// Where the bar goes on a tree row: s(2) in from the tree's left edge, s(3) wide, about 45% of the row
/// high and centred on it. None when it would touch the row's expand arrow or icon (a root row, or a deep
/// folder scrolled sideways: `label_left` is the name's left edge, `indent` one nesting step) or leave the row.
pub(crate) fn tree_pill(row: RECT, label_left: i32, indent: i32, dpi: i32) -> Option<RECT> {
    let s = |v: i32| v * dpi / 96;
    let h = row.bottom - row.top;
    if h <= 0 {
        return None;
    }
    let tall = (h * 45 / 100).clamp(1, h);
    let top = row.top + (h - tall) / 2;
    let pill = RECT { left: s(2), top, right: s(2) + s(3).max(2), bottom: top + tall };
    // the icon starts about s(22) before the name, the expand arrow one indent before the icon
    let clear = label_left - s(22) - indent.max(s(16));
    let fits = pill.left >= row.left && pill.right <= row.right && pill.right + s(2) <= clear;
    fits.then_some(pill)
}

/// The tree's host window (the NSTC around its SysTreeView32), subclassed: the tree's custom draw goes on as
/// the NSTC does it (only flags added to its answer), and after the selected row is drawn the bar goes on it
/// in the active pane's focus colour (focus_accent): quieted while another app is in front.
pub(crate) unsafe extern "system" fn tree_host_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    let r = DefSubclassProc(h, msg, wp, lp);
    if msg != WM_NOTIFY || lp.0 == 0 || (*(lp.0 as *const NMHDR)).code != NM_CUSTOMDRAW || r.0 & CDRF_SKIPDEFAULT as isize != 0 {
        return r;
    }
    let cd = &*(lp.0 as *const NMCUSTOMDRAW);
    let tv = cd.hdr.hwndFrom;
    if FindWindowExW(Some(h), None, w!("SysTreeView32"), PCWSTR::null()).ok() != Some(tv) {
        return r;
    }
    let stage = cd.dwDrawStage.0;
    if stage == CDDS_PREPAINT.0 {
        let x = GetScrollPos(tv, SB_HORZ);
        let caret = SendMessageW(tv, TVM_GETNEXTITEM, Some(WPARAM(TVGN_CARET)), None).0;
        let parent = if caret == 0 { 0 } else { SendMessageW(tv, TVM_GETNEXTITEM, Some(WPARAM(TVGN_PARENT)), Some(LPARAM(caret))).0 as usize };
        // a selection change repaints only the two rows; the darker branch spans all of the new one's siblings
        let moved = TREE_CARET_PARENT.swap(parent, Ordering::Relaxed) != parent;
        if TREE_HSCROLL.swap(x, Ordering::Relaxed) != x || moved {
            _ = InvalidateRect(Some(tv), None, false);
        }
        return LRESULT(r.0 | CDRF_NOTIFYITEMDRAW as isize);
    }
    if stage == CDDS_ITEMPREPAINT.0 {
        return LRESULT(r.0 | CDRF_NOTIFYPOSTPAINT as isize);
    }
    if stage == CDDS_ITEMPOSTPAINT.0 {
        draw_tree_guides(cd); // first, so the bar stays on top
        draw_tree_pill(cd);
    }
    r
}

// ---------- indent guides: a faint line down each ancestor's expand arrow, the selected folder's branch darker ----------

// The selected row's parent at the last paint (0: none): its guide is the darker one.
static TREE_CARET_PARENT: AtomicUsize = AtomicUsize::new(0);

/// The guide lines on a row `depth` levels down: for each ancestor level k (0 = the root) a line
/// max(1, dpi/96) wide, the row's full height, under that ancestor's expand arrow (one indent per level left of
/// the row's own arrow, as tree_pill places it). Lines off the row (scrolled sideways) or on the bar's spot are left out.
pub(crate) fn tree_guides(row: RECT, label_left: i32, indent: i32, depth: usize, dpi: i32) -> Vec<(usize, RECT)> {
    let s = |v: i32| v * dpi / 96;
    let w = (dpi / 96).max(1);
    let own = label_left - s(22) - indent / 2; // the middle of this row's own arrow
    (0..depth)
        .filter_map(|k| {
            let x = own - (depth - k) as i32 * indent;
            let on_bar = x < s(5) + s(2) && x + w > s(2);
            (x >= row.left && x + w <= row.right && !on_bar).then_some((k, RECT { left: x, top: row.top, right: x + w, bottom: row.bottom }))
        })
        .collect()
}

unsafe fn draw_tree_guides(cd: &NMCUSTOMDRAW) {
    let tv = cd.hdr.hwndFrom;
    let item = cd.dwItemSpec;
    if item == 0 || hc_colors().is_some() {
        return; // high contrast: the system's own drawing only
    }
    // the ancestors, nearest first
    let mut up = Vec::new();
    let mut at = item as isize;
    while up.len() < 256 {
        at = SendMessageW(tv, TVM_GETNEXTITEM, Some(WPARAM(TVGN_PARENT)), Some(LPARAM(at))).0;
        if at == 0 {
            break;
        }
        up.push(at as usize);
    }
    if up.is_empty() {
        return;
    }
    let mut label = RECT::default();
    *(&mut label as *mut RECT as *mut isize) = item as isize; // TVM_GETITEMRECT takes the item in the RECT
    if SendMessageW(tv, TVM_GETITEMRECT, Some(WPARAM(1)), Some(LPARAM(&mut label as *mut _ as isize))).0 == 0 {
        return;
    }
    let indent = SendMessageW(tv, TVM_GETINDENT, None, None).0 as i32;
    let dpi = (GetDpiForWindow(tv) as i32).max(96);
    let branch = TREE_CARET_PARENT.load(Ordering::Relaxed);
    let depth = up.len();
    for (k, r) in tree_guides(cd.rc, label.left, indent, depth, dpi) {
        // on whatever is under it (the tree's own background, the hover or selection band)
        let px = GetPixel(cd.hdc, r.left, (r.top + r.bottom) / 2);
        let under = if px.0 == 0xFFFF_FFFF { pal().card } else { cref(px.0).0 }; // CLR_INVALID; cref swaps BGR back to RGB
        let t = if branch != 0 && up[depth - 1 - k] == branch { 0.38 } else { 0.16 };
        fill(cd.hdc, r, blend(under, pal().text, t));
    }
}

unsafe fn draw_tree_pill(cd: &NMCUSTOMDRAW) {
    let tv = cd.hdr.hwndFrom;
    let item = cd.dwItemSpec;
    if item == 0 || SendMessageW(tv, TVM_GETNEXTITEM, Some(WPARAM(TVGN_CARET)), None).0 as usize != item {
        return;
    }
    // the tree paints while it selects or expands, which Grids may ask for with App borrowed: then no bar
    // this time (the next paint has it) rather than a second borrow
    let Some((accent, away, dpi, shown)) = APP.with(|a| a.try_borrow().ok().map(|a| (a.s.accent_now(), a.app_away, a.dpi, a.s.tree))) else { return };
    if !shown {
        return;
    }
    let mut label = RECT::default();
    *(&mut label as *mut RECT as *mut isize) = item as isize; // TVM_GETITEMRECT takes the item in the RECT
    if SendMessageW(tv, TVM_GETITEMRECT, Some(WPARAM(1)), Some(LPARAM(&mut label as *mut _ as isize))).0 == 0 {
        return;
    }
    let indent = SendMessageW(tv, TVM_GETINDENT, None, None).0 as i32;
    let Some(p) = tree_pill(cd.rc, label.left, indent, dpi) else { return };
    let px = GetPixel(cd.hdc, (p.left + p.right) / 2, (p.top + p.bottom) / 2);
    let under = if px.0 == 0xFFFF_FFFF { pal().card } else { cref(px.0).0 }; // CLR_INVALID; cref swaps BGR back to RGB
    // as focus_accent; under high contrast the highlight text, the row itself being in the highlight
    let c = match hc_colors() {
        Some(hc) => hc.hl_text,
        None if away => quiet_accent(accent, pal().card),
        None => accent,
    };
    // a colour lost on the selection band (a pale accent, or the quiet grey on a grey band) takes the text colour
    let c = if contrast(c, under) < 1.5 { pal().text } else { c };
    round_fill(cd.hdc, p, (p.right - p.left) / 2, c, under);
}

// The bar's colour changed (selection colour, theme, another app in front or back): the tree paints again.
pub(crate) unsafe fn redraw_tree_pill() {
    let (th, shown) = app(|a| (a.tree_hwnd, a.s.tree && a.tree.is_some()));
    if !shown || th.0.is_null() {
        return;
    }
    if let Ok(tv) = FindWindowExW(Some(th), None, w!("SysTreeView32"), PCWSTR::null()) {
        _ = InvalidateRect(Some(tv), None, false);
    }
}

// The tree expands down to a new folder asynchronously, so the reveal runs a few times as it settles.
pub(crate) unsafe fn start_reveal(main: HWND) {
    app(|a| a.reveal_tries = 3);
    SetTimer(Some(main), TIMER_REVEAL, 120, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_follows_only_when_shown_asked_and_untouched() {
        assert!(tree_sync_due(true, true, false));
        assert!(!tree_sync_due(false, true, false)); // hidden: nothing expanded
        assert!(!tree_sync_due(true, false, false)); // nothing asked (already done, or cancelled)
        assert!(!tree_sync_due(true, true, true)); // a click/key in the tree: its own pick wins
    }

    #[test]
    fn tree_pill_stays_in_its_row_and_clear_of_arrow_and_icon() {
        let row = |top: i32, h: i32| RECT { left: 0, top, right: 300, bottom: top + h };
        for dpi in [96, 144, 192] {
            let s = |v: i32| v * dpi / 96;
            let (indent, h) = (s(19), s(24));
            // a folder one level down: the bar sits inside the row, centred, left of the expand arrow
            let r = row(s(48), h);
            let p = tree_pill(r, 2 * indent + s(20), indent, dpi).expect("level 1");
            assert!(p.left >= r.left && p.right <= r.right && p.top >= r.top && p.bottom <= r.bottom, "{dpi}");
            assert_eq!(p.left, s(2));
            assert!(p.right - p.left >= 2 && p.bottom > p.top);
            assert!((p.top - r.top - (r.bottom - p.bottom)).abs() <= 1, "centred at {dpi}");
            assert!(p.right + s(2) <= 2 * indent + s(20) - s(22) - indent, "clear of the arrow at {dpi}");
            // a root row (Desktop, Quick access): its arrow is at the left end, so no bar
            assert_eq!(tree_pill(r, indent + s(20), indent, dpi), None, "{dpi}");
            // a deep folder scrolled sideways: its icon is at the left end, so no bar
            assert_eq!(tree_pill(r, s(24), indent, dpi), None, "{dpi}");
            // rows too low for 45% still get a bar inside them; an empty row none
            for h in 1..6 {
                let r = row(10, h);
                let p = tree_pill(r, 200, indent, dpi).expect("low row");
                assert!(p.top >= r.top && p.bottom <= r.bottom && p.bottom > p.top, "{dpi} {h}");
            }
            assert_eq!(tree_pill(row(10, 0), 200, indent, dpi), None);
            // a tree narrower than the bar
            assert_eq!(tree_pill(RECT { right: s(3), ..r }, 200, indent, dpi), None);
        }
    }

    #[test]
    fn tree_guides_sit_under_the_ancestors_arrows() {
        for dpi in [96, 144, 192] {
            let s = |v: i32| v * dpi / 96;
            let (indent, h) = (s(19), s(24));
            let r = RECT { left: 0, top: s(48), right: 400, bottom: s(48) + h };
            // a root row: no lines
            assert!(tree_guides(r, indent + s(20), indent, 0, dpi).is_empty(), "{dpi}");
            // three levels down: one line per level, in order, each in the middle of its ancestor's arrow
            let label = 4 * indent + s(20);
            let g = tree_guides(r, label, indent, 3, dpi);
            assert_eq!(g.iter().map(|g| g.0).collect::<Vec<_>>(), [0, 1, 2], "{dpi}");
            for (k, l) in &g {
                assert_eq!((l.top, l.bottom), (r.top, r.bottom), "full row at {dpi}");
                assert_eq!(l.right - l.left, (dpi / 96).max(1));
                // the ancestor at level k has its name at label - (3-k) indents; its arrow is the indent before its icon
                let arrow_right = label - (3 - *k as i32) * indent - s(22);
                let mid = arrow_right - indent / 2;
                assert!((l.left - mid).abs() <= 1 && l.left > arrow_right - indent && l.right <= arrow_right, "level {k} at {dpi}");
                // clear of this row's own arrow, icon and name, and of the bar
                assert!(l.right <= label - s(22) - indent, "{dpi}");
                let pill = tree_pill(r, label, indent, dpi).expect("bar");
                assert!(l.left >= pill.right + s(2) || l.right <= pill.left, "{dpi}");
            }
            // scrolled sideways: the lines left of the tree drop out, the rest stay put
            let shifted = tree_guides(r, label - 2 * indent, indent, 3, dpi);
            assert!(shifted.iter().all(|(_, l)| l.left >= 0) && shifted.len() < 3, "{dpi}");
            assert!(shifted.iter().any(|(k, _)| *k == 2), "{dpi}");
        }
    }

    #[test]
    fn quick_access_reopens_drive_paths_only() {
        for p in [r"C:\", r"C:\Users\홍길동\Downloads", r"z:\a b"] {
            assert!(drive_path(p), "{p}");
        }
        // shares, shell places, Quick access itself and odd text keep the Quick access item as it is
        for p in [r"\\nas\share", r"::{679F85CB-0220-4080-B29B-5540CC05AAB6}", r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\::{x}", "C:", "C:relative", "", "1:\\x", "가:\\"] {
            assert!(!drive_path(p), "{p}");
        }
    }
}
