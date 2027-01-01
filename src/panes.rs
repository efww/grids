use crate::*;
use std::rc::Rc;
use windows::Win32::Storage::EnhancedStorage::{PKEY_DateModified, PKEY_Size};
use windows::Win32::System::SystemServices::SFGAO_GHOSTED;
use windows::Win32::UI::Controls::{
    CloseThemeData, DrawThemeBackground, GetThemePartSize, OpenThemeData, BP_CHECKBOX, CBS_CHECKEDNORMAL, CBS_UNCHECKEDNORMAL, LVHITTESTINFO,
    LVHT_ONITEMSTATEICON, LVIR_BOUNDS, LVIR_LABEL, LVIS_CUT, LVM_GETCOUNTPERPAGE, LVM_GETTOPINDEX, LVM_GETVIEW, LVM_HITTEST, LVM_SETVIEW, LVS_EX_AUTOCHECKSELECT, LV_VIEW_DETAILS, TS_DRAW,
};

// ---------- panes ----------

pub(crate) unsafe fn child(parent: HWND, class: PCWSTR, text: PCWSTR, style: u32, ex: WINDOW_EX_STYLE, id: i32, font: HFONT) -> HWND {
    let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style);
    let menu = HMENU(id as isize as _);
    let h = CreateWindowExW(ex, class, text, style, 0, 0, 0, 0, Some(parent), Some(menu), None, None).unwrap_or_default();
    SendMessageW(h, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
    // the address bar's autocomplete already deletes a word on Ctrl+Backspace; as_wide: PCWSTR's == compares pointers
    if id != ID_EDIT && class.as_wide() == w!("EDIT").as_wide() {
        _ = SetWindowSubclass(h, Some(word_back_proc), 5, 0);
    }
    h
}

// Where Ctrl+Backspace's delete starts: the separators before the caret, then the word before them, so a path
// loses one folder at a time. UTF-16 units as EM_GETSEL gives them; surrogates count as word.
pub(crate) fn word_back(text: &[u16], caret: usize) -> usize {
    let sep = |u: u16| char::from_u32(u as u32).is_some_and(|c| c.is_whitespace() || r"\/.,;:-_".contains(c));
    let mut i = caret.min(text.len());
    while i > 0 && sep(text[i - 1]) {
        i -= 1;
    }
    while i > 0 && !sep(text[i - 1]) {
        i -= 1;
    }
    i
}

// Ctrl+Backspace in a plain EDIT: delete the selection or the word before the caret (undoable) instead of typing
// DEL (U+007F). Done on the key, never passed on, and the DEL char always swallowed, so it deletes once either way.
unsafe extern "system" fn word_back_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    if msg == WM_CHAR && wp.0 == 0x7F {
        return LRESULT(0);
    }
    if msg == WM_KEYDOWN && wp.0 == VK_BACK.0 as usize && GetKeyState(VK_CONTROL.0 as i32) < 0 && GetKeyState(VK_MENU.0 as i32) >= 0 {
        let (mut s, mut e) = (0u32, 0u32);
        SendMessageW(h, EM_GETSEL, Some(WPARAM(&mut s as *mut u32 as usize)), Some(LPARAM(&mut e as *mut u32 as isize)));
        if s == e {
            let mut text = vec![0u16; GetWindowTextLengthW(h) as usize + 1];
            let n = GetWindowTextW(h, &mut text) as usize;
            let from = word_back(&text[..n], e as usize);
            if from == e as usize {
                return LRESULT(0); // at the start: nothing to delete
            }
            SendMessageW(h, EM_SETSEL, Some(WPARAM(from)), Some(LPARAM(e as isize)));
        }
        SendMessageW(h, windows::Win32::UI::Controls::EM_REPLACESEL,Some(WPARAM(1)), Some(LPARAM(w!("").as_ptr() as isize)));
        return LRESULT(0);
    }
    DefSubclassProc(h, msg, wp, lp)
}

// A pane header's buttons, left to right: (id, name, tooltip), English and Korean. The Ctrl hints (keyboard.rs) take
// their keys from these tooltips, so a keycap can't name another key than its tooltip does.
pub(crate) const PANE_TIPS: [(i32, (&str, &str), (&str, &str)); 5] = [
    (ID_BACK, ("Back", "뒤로"), ("Back  (Alt+←) · right-click: recent folders", "뒤로  (Alt+←) · 오른쪽 클릭: 최근 폴더")),
    (ID_FWD, ("Forward", "앞으로"), ("Forward  (Alt+→) · right-click: recent folders", "앞으로  (Alt+→) · 오른쪽 클릭: 최근 폴더")),
    (ID_UP, ("Parent folder", "상위 폴더"), ("Parent folder  (Alt+↑)", "상위 폴더  (Alt+↑)")),
    (ID_OPEN_IN, ("Open in another pane", "다른 패널에서 열기"), ("Open in / copy or move to / swap with another pane  (Ctrl+M)", "다른 패널에서 열기 / 복사·이동 / 자리 바꾸기  (Ctrl+M)")),
    (ID_FAV, ("Favourite", "즐겨찾기"), ("Add to favourites (filled star: remove)  (Ctrl+Shift+B)", "즐겨찾기에 추가 (채워진 별: 빼기)  (Ctrl+Shift+B)")),
];
// A header button's screen reader name: ←/→/↑ with nowhere to go (drawn faint, nav_dim) say so, ★ says which way a
// click goes. Only the name: a faint button still clicks and right-clicks, so it is not marked unavailable.
pub(crate) fn pane_button_speech(id: i32, dim: bool, fav: bool, ko: bool) -> String {
    let lang = |en: &str, k: &str| if ko { k } else { en }.to_string();
    if id == ID_FAV {
        return if fav { lang("Remove from favourites", "즐겨찾기에서 빼기") } else { lang("Add to favourites", "즐겨찾기에 추가") };
    }
    let name = PANE_TIPS.iter().find(|t| t.0 == id).map_or(String::new(), |t| lang(t.1 .0, t.1 .1));
    if dim { format!("{name} ({})", lang("nowhere to go", "갈 곳 없음")) } else { name }
}
pub(crate) const FILTER_TIP: (&str, &str) = ("Name filter (Ctrl+F) · icon or Alt+↓: file types", "이름 필터 (Ctrl+F) · 아이콘 또는 Alt+↓: 파일 종류");

pub(crate) unsafe fn create_pane(i: usize) -> Result<Pane> {
    let (main, font) = app(|a| (a.main, a.font));
    let style = WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN;
    let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("GridsPane"), w!(""), style, 0, 0, 0, 0, Some(main), None, None, None)?;
    let (btn, plain) = (BS_OWNERDRAW as u32, WINDOW_EX_STYLE(0));
    let (ko, first) = (KO.load(Ordering::Relaxed), nav_dim(None, false)); // no step counted yet: ← and → faint
    for (k, (id, name, tip)) in PANE_TIPS.into_iter().enumerate() {
        let (b, tip) = (child(h, w!("BUTTON"), PCWSTR(HSTRING::from(tr(name.0, name.1)).as_ptr()), btn, plain, id, font), tr(tip.0, tip.1));
        add_tip(b, tip);
        // PANE_TIPS starts ←, →, ↑ as nav_dim does; ★ starts as "add" until on_nav names it for its folder
        a11y_name(b, Some(&pane_button_speech(id, first.get(k).copied().unwrap_or(false), false, ko)));
        if id == ID_FAV {
            a11y_desc(b, tip_key(tip).as_deref()); // the whole tooltip would say "add" after a name saying "remove"
        }
    }
    let edit = child(h, w!("EDIT"), w!(""), ES_AUTOHSCROLL as u32, plain, ID_EDIT, font);
    // Folder suggestions as you type, like Explorer's address bar; folders only, since navigate() only browses folders
    _ = SHAutoComplete(edit, SHACF_FILESYS_DIRS | SHACF_AUTOSUGGEST_FORCE_ON | SHACF_AUTOAPPEND_FORCE_OFF);
    let filt = child(h, w!("EDIT"), w!(""), ES_AUTOHSCROLL as u32, plain, ID_FILTER, font);
    add_tip(filt, tr(FILTER_TIP.0, FILTER_TIP.1));
    _ = SetWindowSubclass(filt, Some(filter_hint_proc), 4, 0);
    name_fields(h, i);

    let eb: IExplorerBrowser = CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER)?;
    let slot = Arc::new(AtomicUsize::new(i));
    let site: IServiceProvider = Host(slot.clone()).into();
    IUnknown_SetSite(&eb, &site)?; // before Initialize, so the view picks up our ICommDlgBrowser
    let fs = FOLDERSETTINGS { ViewMode: FVM_DETAILS.0 as u32, fFlags: folder_flags() };
    eb.Initialize(h, &RECT::default(), Some(&fs))?;
    eb.SetOptions(EBO_NOBORDER)?;
    let ev: IExplorerBrowserEvents = Events(slot.clone()).into();
    let cookie = eb.Advise(&ev)?;
    let helper = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok(); // drag image over the bar
    let dt: IDropTarget = PaneDrop { slot: slot.clone(), hwnd: h, ok: Cell::new(false), helper, relay: Relay::default(), lit: Cell::new(false) }.into();
    _ = RegisterDragDrop(h, &dt);
    let pending = Some(app(|a| a.s.cols[i].clone())); // the session's, for the first folder
    Ok(Pane { hwnd: h, eb, cookie, disp: String::new(), pending, settle: None, recover: None, follow: None, unplugged: None, icon: -1, ticket: 0, slot, spin: None, loading: None, load_framed: false, hist: None, root: false, going: None, moving: None, wait_first: false, pace: FilterPace::default(), lock_hold: None, stale: false, reopen: false, spot: None, sel: 0, unhid: false })
}

// Screen readers otherwise just say "edit", with no word on which of up to 16 panes; redone when a pane changes slot
// and when the language changes, and the address's when its selected count does (the ✓ chip, update_status).
// After the name, what the edit takes (field_desc).
pub(crate) unsafe fn name_fields(h: HWND, i: usize) {
    let pane = format!("{} {}", tr("Pane", "패널"), i + 1);
    let ko = KO.load(Ordering::Relaxed);
    let sel = app(|a| a.panes.iter().flatten().find(|p| p.hwnd == h).map_or(0, |p| p.sel));
    let chip = if sel == 0 { String::new() } else { format!(" · {}", if ko { format!("{}개 선택", sel_count(sel)) } else { format!("{} selected", sel_count(sel)) }) };
    for (id, what, more) in [(ID_EDIT, tr("address", "주소"), chip.as_str()), (ID_FILTER, tr("name filter (Ctrl+F)", "이름 필터 (Ctrl+F)"), "")] {
        let e = GetDlgItem(Some(h), id).unwrap_or_default();
        a11y_name(e, Some(&format!("{pane} {what}{more}")));
        a11y_desc(e, Some(field_desc(id, ko)));
    }
}

// The name a screen reader reads for a control (Dynamic Annotation); None takes it off before the window goes.
// Failing only loses the name.
pub(crate) unsafe fn a11y_name(h: HWND, name: Option<&str>) {
    let Ok(acc) = CoCreateInstance::<_, IAccPropServices>(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER) else { return };
    _ = match name {
        Some(n) => acc.SetHwndPropStr(h, OBJID_CLIENT.0 as u32, CHILDID_SELF, PROPID_ACC_NAME, &HSTRING::from(n)),
        None => acc.ClearHwndProps(h, OBJID_CLIENT.0 as u32, CHILDID_SELF, &[PROPID_ACC_NAME]),
    };
}

// The role a screen reader gives a drawn popup (the ★ list is a list).
pub(crate) unsafe fn a11y_role(h: HWND, role: u32) {
    let Ok(acc) = CoCreateInstance::<_, IAccPropServices>(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER) else { return };
    _ = acc.SetHwndProp(h, OBJID_CLIENT.0 as u32, CHILDID_SELF, PROPID_ACC_ROLE, &VARIANT::from(role as i32));
}

// A new name, said out loud: the focus stays where it is, so a changed name alone is not read.
// Like a11y_name, never inside app(): the reader may call straight back in.
pub(crate) unsafe fn a11y_say(h: HWND, name: &str, say: bool) {
    a11y_name(h, Some(name));
    if say {
        NotifyWinEvent(EVENT_OBJECT_NAMECHANGE, h, OBJID_CLIENT.0, CHILDID_SELF as i32);
    }
}

// What a reader adds after the name (the keys a popup takes); None takes it off.
pub(crate) unsafe fn a11y_desc(h: HWND, desc: Option<&str>) {
    let Ok(acc) = CoCreateInstance::<_, IAccPropServices>(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER) else { return };
    _ = match desc {
        Some(d) => acc.SetHwndPropStr(h, OBJID_CLIENT.0 as u32, CHILDID_SELF, PROPID_ACC_DESCRIPTION, &HSTRING::from(d)),
        None => acc.ClearHwndProps(h, OBJID_CLIENT.0 as u32, CHILDID_SELF, &[PROPID_ACC_DESCRIPTION]),
    };
}

// Name, role and description off before a popup goes, so a reused HWND value doesn't inherit them.
pub(crate) unsafe fn a11y_clear(h: HWND) {
    let Ok(acc) = CoCreateInstance::<_, IAccPropServices>(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER) else { return };
    _ = acc.ClearHwndProps(h, OBJID_CLIENT.0 as u32, CHILDID_SELF, &[PROPID_ACC_NAME, PROPID_ACC_ROLE, PROPID_ACC_DESCRIPTION]);
}

thread_local! {
    // the caret a11y_caret made: its shape, height and place
    static CARET: Cell<Option<(HBITMAP, i32, (i32, i32))>> = const { Cell::new(None) };
}

// A drawn list has the focus as a whole, so Windows Magnifier can't tell which row the keys picked: an invisible system
// caret at the left edge of `at`, as tall as it, says where (None: no row, no caret). Only for the window with the focus:
// a thread has one caret, and an edit box's is its own. Never inside app() or ui(): it raises events.
pub(crate) unsafe fn a11y_caret(h: HWND, at: Option<RECT>) {
    if GetFocus() != h {
        return;
    }
    let Some(r) = at else { return a11y_caret_off() };
    let (to, tall) = ((r.left, r.top), (r.bottom - r.top).max(1));
    let shape = match CARET.get() {
        Some((_, t, was)) if t == tall && was == to => return,
        Some((shape, t, _)) if t == tall => shape,
        _ => {
            a11y_caret_off();
            // shown, or it may not count as one, but all zeroes: a caret is XORed in, so nothing is drawn
            let bits = vec![0u16; tall as usize]; // a word per line
            let shape = CreateBitmap(1, tall, 1, 1, Some(bits.as_ptr() as _));
            if shape.is_invalid() {
                return; // without a shape it would be a black bar
            }
            if CreateCaret(h, Some(shape), 1, tall).is_err() {
                _ = DeleteObject(shape.into());
                return;
            }
            _ = ShowCaret(Some(h));
            shape
        }
    };
    CARET.set(Some((shape, tall, to)));
    _ = SetCaretPos(to.0, to.1);
}

// On WM_KILLFOCUS, before the next window makes its own.
pub(crate) unsafe fn a11y_caret_off() {
    if let Some((shape, ..)) = CARET.take() {
        _ = DestroyCaret();
        _ = DeleteObject(shape.into());
    }
}

// filter_hint_proc's ref data: the shortcut window's find box (0: a pane's name filter)
pub(crate) const HINT_KEYS: usize = 1;

// While the name filter is empty and not being typed in, it says what it is and how to get there,
// in the field's own font and a muted colour that still reads at 4.5:1 or more on the pill in both themes.
pub(crate) unsafe extern "system" fn filter_hint_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, which: usize) -> LRESULT {
    let hint = msg == WM_PAINT && GetWindowTextLengthW(h) == 0 && GetFocus() != h;
    if hint {
        _ = InvalidateRect(Some(h), None, true); // a partial repaint would draw the hint twice over itself
    }
    let r = DefSubclassProc(h, msg, wp, lp);
    if msg == WM_SETFOCUS || msg == WM_KILLFOCUS {
        _ = InvalidateRect(Some(h), None, true);
    } else if hint {
        let dc = GetDC(Some(h));
        let mut rc = RECT::default();
        _ = GetClientRect(h, &mut rc);
        rc.left += (SendMessageW(h, EM_GETMARGINS, None, None).0 & 0xffff) as i32;
        let font = SelectObject(dc, HGDIOBJ(SendMessageW(h, WM_GETFONT, None, None).0 as _));
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, cref(blend(pal().sub, pal().text, 0.2)));
        let hint = if which == HINT_KEYS { tr("Find keys, menus, settings  Ctrl+F", "단축키·메뉴·설정 찾기  Ctrl+F") } else { tr("Filter names  Ctrl+F", "이름 필터  Ctrl+F") };
        let mut hint: Vec<u16> = hint.encode_utf16().collect();
        DrawTextW(dc, &mut hint, &mut rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
        SelectObject(dc, font);
        ReleaseDC(Some(h), dc);
    }
    r
}

pub(crate) unsafe fn destroy_pane(i: usize) {
    NAV_GEN.fetch_add(1, Ordering::SeqCst);
    bump_pane(i);
    save_view(i);
    let (p, queued) = app(|a| {
        let p = a.panes[i].take();
        if p.as_ref().is_some_and(|p| p.hwnd == a.drop_hover) {
            a.drop_hover = HWND::default();
        }
        if p.as_ref().is_some_and(|p| p.hwnd == a.focus_req) {
            a.focus_req = HWND::default();
        }
        if let Some(p) = p.as_ref() {
            a.load_q.retain(|&h| h != p.hwnd); // a reused window handle must not open in its place
            a.view_all = a.view_all.take().filter(|v| v.src.0 != p.hwnd); // nor get its view back (Ctrl+Shift+9)
            if let Some(v) = a.view_all.as_mut() {
                v.panes.retain(|v| v.0 != p.hwnd);
            }
        }
        if a.head_hot.is_some_and(|(w, _)| p.as_ref().is_some_and(|p| p.hwnd == w)) {
            a.head_hot = None;
        }
        let queued = if a.drop_open.as_ref().is_some_and(|d| d.1 == i) { a.drop_open.take() } else { None };
        (p, queued)
    });
    if let Some(p) = p {
        _ = RevokeDragDrop(p.hwnd);
        _ = p.eb.Unadvise(p.cookie);
        _ = IUnknown_SetSite(&p.eb, None);
        _ = p.eb.Destroy();
        for id in [ID_EDIT, ID_FILTER, ID_BACK, ID_FWD, ID_UP, ID_OPEN_IN, ID_FAV] {
            a11y_clear(GetDlgItem(Some(p.hwnd), id).unwrap_or_default()); // name and description
        }
        _ = DestroyWindow(p.hwnd);
        drop_dead_lists();
        let waiting = unqueue(&mut icon_q(), p.hwnd.0 as isize);
        if let Some(pidl) = waiting {
            ILFree(Some(pidl as *const ITEMIDLIST));
        }
    }
    drop(queued);
    if let Ok(mut f) = FILTERS.lock() {
        f[i].clear();
    }
    set_hide(i, None);
}

// Only the panes visible in the current grid exist; hidden slots keep just their path.
pub(crate) unsafe fn sync_panes() {
    let (main, n, active, now_all) = app(|a| (a.main, a.s.panes(), a.s.active, a.fill_now || a.quiet != Quiet::No));
    if main.0.is_null() {
        return;
    }
    let mut fresh = Vec::new();
    // a pane navigating together that the layout leaves out unlinks the pair (a theme switch's rebuilt panes keep it)
    app(|a| a.lock = a.lock.take().filter(|l| l.panes.iter().all(|&k| k < n)));
    if app(|a| a.glance.as_ref().is_some_and(|g| g.panes.iter().any(|&k| k >= n))) {
        glance_off(true); // a quick view's too, the showing pane put back if it stays
    }
    for i in 0..MAXP {
        let has = app(|a| a.panes[i].is_some());
        if i < n && !has {
            let Ok(p) = create_pane(i) else { continue };
            app(|a| a.panes[i] = Some(p));
            fresh.push(i);
        } else if i >= n && has {
            let wait: Vec<_> = app(|a| Some((i, a.panes[i].as_ref()?.unplugged.as_ref()?.0.clone()))).into_iter().collect();
            destroy_pane(i);
            if !wait.is_empty() {
                app(|a| a.s = keep_late(&a.s, &wait)); // the slot keeps the folder it waited for, not This PC
            }
        } else if i < n && app(|a| a.panes[i].as_mut().is_some_and(|p| std::mem::take(&mut p.reopen))) {
            fresh.push(i); // kept from the last session: opens its new folder in turn, like a new pane
        }
    }
    // Like a browser restoring its tabs: the active pane opens now, the others one at a time from the message loop,
    // so the window paints and takes clicks and keys in between. Not for a minimized sign-in start (nothing to
    // see, and its retry list is made here) or a theme switch.
    let (now, later) = if now_all { (fresh, Vec::new()) } else { load_order(active, &fresh) };
    if !later.is_empty() {
        app(|a| {
            for &i in &later {
                if let Some(p) = a.panes[i].as_mut() {
                    p.wait_first = true;
                    a.load_q.push(p.hwnd);
                }
            }
        });
    }
    for i in now {
        first_nav(i);
    }
    if !later.is_empty() {
        SetTimer(Some(main), TIMER_PANE_LOAD, 10, None);
    }
}

/// New panes: which open their first folder now and which wait their turn (in slot order). One new pane opens
/// now; of more, only the active one (the first new one if the active pane is not new).
pub(crate) fn load_order(active: usize, fresh: &[usize]) -> (Vec<usize>, Vec<usize>) {
    if fresh.len() < 2 {
        return (fresh.to_vec(), Vec::new());
    }
    let first = if fresh.contains(&active) { active } else { fresh[0] };
    (vec![first], fresh.iter().copied().filter(|&i| i != first).collect())
}

/// A session switch (load_session_file) to `n` panes, with a pane now in slot i where has[i]: the panes kept
/// (each opens the new session's folder in place, as a browser's workspace switch swaps the tabs' pages, not its
/// window), the ones that go and the ones made; then which of kept and made open now and which wait (load_order).
#[derive(Debug, PartialEq)]
pub(crate) struct ReusePlan {
    pub(crate) keep: Vec<usize>,
    pub(crate) gone: Vec<usize>,
    // what sync_panes then does on its own (makes the missing panes, orders the opening): spelled out for the tests
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) made: Vec<usize>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) now: Vec<usize>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) later: Vec<usize>,
}

pub(crate) fn session_reuse_plan(has: &[bool], n: usize, active: usize) -> ReusePlan {
    let pick = |f: &dyn Fn(usize, bool) -> bool| (0..has.len()).filter(|&i| f(i, has[i])).collect::<Vec<_>>();
    let (keep, gone, made) = (pick(&|i, h| h && i < n), pick(&|i, h| h && i >= n), pick(&|i, h| !h && i < n));
    let (now, later) = load_order(active, &pick(&|i, _| i < n)); // as sync_panes: kept and made together, in slot order
    ReusePlan { keep, gone, made, now, later }
}

/// Pane i, kept for the session just taken (its layout already in a.s): its runtime state as a new pane's, with
/// the session's columns waiting for its next folder; sync_panes opens that folder (reopen). Inside the same app()
/// as take_layout, so no check_dirty save_view reads the old folder's view into the new session's slot meanwhile.
/// Returns a folder drop queued for it, to drop outside app() (as destroy_pane).
pub(crate) fn keep_pane(a: &mut App, i: usize) -> Option<(HWND, usize, IShellItem)> {
    let cols = a.s.cols[i].clone();
    let p = a.panes.get_mut(i)?.as_mut()?;
    p.pending = Some(cols);
    (p.settle, p.recover, p.follow, p.unplugged, p.lock_hold) = (None, None, None, None, None);
    (p.spin, p.going, p.moving, p.pace, p.spot) = (None, None, None, FilterPace::default(), None);
    (p.stale, p.reopen) = (true, true);
    // waiting from the last switch: it is queued again (sync_panes), never twice
    if std::mem::take(&mut p.wait_first) {
        let h = p.hwnd;
        a.load_q.retain(|&q| q != h);
    }
    a.say_nav = a.say_nav.filter(|&k| k != i);
    a.say_dir = a.say_dir.take().filter(|d| d.pane != i);
    a.status_key.clear();
    forget_sel(a);
    if a.drop_open.as_ref().is_some_and(|d| d.1 == i) { a.drop_open.take() } else { None }
}

/// keep_pane's window side, outside app(): the old folder's name filter, timers, load bar and async answers go,
/// and a session with no saved view for the slot gets a new pane's Details view (else the old one's carries on).
pub(crate) unsafe fn reuse_pane(i: usize) {
    NAV_GEN.fetch_add(1, Ordering::SeqCst); // a double-click pair on the old folder is dropped
    bump_pane(i); // as are its › menu, icon and other answers still on their way
    SEL_REV[i].fetch_add(1, Ordering::Relaxed);
    let Some((h, eb, view)) = app(|a| a.panes[i].as_ref().map(|p| (p.hwnd, p.eb.clone(), a.s.views[i].0))) else { return };
    // the filter first: emptying its box then finds no change (apply_filter), so the old folder isn't read again
    if let Ok(mut f) = FILTERS.lock() {
        f[i].clear();
    }
    set_hide(i, None);
    if let Ok(e) = GetDlgItem(Some(h), ID_FILTER) {
        _ = SetWindowTextW(e, w!(""));
    }
    // its EN_CHANGE armed the filter's wait and counted the old folder into the pace: both undone
    for t in [TIMER_FILTER, TIMER_SETTLE, TIMER_SPIN, TIMER_SPOT] {
        _ = KillTimer(Some(h), t);
    }
    app(|a| a.panes[i].as_mut().map(|p| p.pace = FilterPace::default()));
    load_end(i, None);
    if view == 0 {
        _ = eb.SetFolderSettings(&FOLDERSETTINGS { ViewMode: FVM_DETAILS.0 as u32, fFlags: folder_flags() });
    }
    _ = InvalidateRect(Some(h), None, false); // the filter badge, a spinning ↑
}

// Posted to main: a kept pane's new folder didn't open (lParam: its window); wParam unused.
pub(crate) const WM_PANE_REDO: u32 = WM_APP + 73;

/// WM_PANE_REDO: the kept pane would go on showing the last session's folder under the new one's name, so it is
/// made again, opening as a new pane would (its saved folder, else This PC). Never from inside its own callback.
pub(crate) unsafe fn redo_stale(h: HWND) {
    let Some((i, active)) = app(|a| a.panes.iter().position(|p| p.as_ref().is_some_and(|p| p.hwnd == h && p.stale)).map(|i| (i, i == a.s.active)))
    else {
        return;
    };
    destroy_pane(i);
    relayout(); // sync_panes makes it again
    redraw_all();
    // as apply_layout: the pane in use gets the keys, now or (no list yet) once on_nav shows its folder
    if active && view_of::<IShellView>(i).is_some() {
        focus_view(i);
    } else if active {
        app(|a| a.focus_req = a.panes[i].as_ref().map(|p| p.hwnd).unwrap_or_default());
    }
}

pub(crate) unsafe fn post_redo(i: usize) {
    if let Some((main, h)) = app(|a| a.panes.get(i)?.as_ref().filter(|p| p.stale).map(|p| (a.main, p.hwnd))) {
        _ = PostMessageW(Some(main), WM_PANE_REDO, WPARAM(0), LPARAM(h.0 as isize));
    }
}

// A new pane's first folder: its saved one (or the nearest parent left), else This PC. A share that doesn't answer
// isn't browsed to (first_can_open): that would hold the window, at a start before it even shows.
unsafe fn first_nav(i: usize) {
    let (path, quiet, recent) = app(|a| (a.s.paths[i].clone(), a.quiet != Quiet::No, a.s.recent.clone()));
    let mut waits = false;
    if path.is_empty() || !first_can_open(&path) || !go_near(i, &path) {
        // locked by BitLocker: marked as for a pulled drive, so unlocking it brings the folder back (drive_unlocked)
        let locked = drive_locked(&path);
        // a NAS, a VPN's share or a drive not there yet: marked too, and opened once it is (net_tick, drives_changed)
        waits = !quiet && out_of_reach(&path);
        // minimized sign-in start: the folder is tried again when the window is first shown
        let late = quiet && !path.is_empty() && !locked;
        if late || waits {
            app(|a| {
                a.s.recent = recent; // kept as it was
                if late {
                    a.late.push((i, path.clone()));
                }
            });
        }
        if !(if locked || waits { step_off(i, &path) } else { navigate(i, THIS_PC) }) {
            post_redo(i); // a kept pane: not left on the last session's folder
            return;
        }
    }
    kept_in_place(i);
    if waits {
        if tabs_on() {
            repaint_tabs(i); // This PC now, also where no on_nav said so
        }
        app(|a| a.net_at = None); // net_tick asks about it at its next turn
        say_waiting(&path);
    }
}

/// first_nav on a kept pane whose browse was accepted with no OnNavigationPending raised (OnNavigationPending runs
/// inside BrowseToIDList and sets `moving`; a pane already on that folder may get no events): no on_nav is coming,
/// so the session's view and columns go on here, as on_nav would, and the pane counts as showing its folder.
/// Else `pending` would stay, save_view skip it for good and new_text_file keep refusing it.
unsafe fn kept_in_place(i: usize) {
    let Some((h, eb, view, cols)) = app(|a| {
        let p = a.panes.get_mut(i)?.as_mut().filter(|p| p.stale && p.moving.is_none())?;
        p.stale = false;
        if let Some(m) = p.unplugged.as_mut() {
            // on This PC already, where it waits for its folder (step_off): reached, as on_nav would note
            m.1 = true;
            a.s.paths[i] = THIS_PC.into();
        }
        let fs = is_fs(&a.s.paths[i]);
        let (v, own) = (a.s.views[i], a.s.cols[i].clone());
        let cols = p.pending.take().unwrap_or(own);
        Some((p.hwnd, p.eb.clone(), v, Some(cols).filter(|c| fs && !c.is_empty())))
    }) else {
        return;
    };
    let Ok(fv) = eb.GetCurrentView::<IFolderView2>() else { return };
    if view.0 != 0 {
        _ = fv.SetViewModeAndIconSize(FOLDERVIEWMODE(view.0), view.1);
    }
    let lv = view_list(&fv);
    free_min_widths(lv);
    if let Some(cols) = cols {
        apply_cols(&fv, &cols, lv);
        app(|a| a.panes[i].as_mut().map(|p| p.settle = Some((cols, 4))));
        SetTimer(Some(h), TIMER_SETTLE, 50, None);
    }
}

/// TIMER_PANE_LOAD: the next waiting pane opens its first folder, found by its window (it may have changed slot
/// since). One per tick, so painting and input come in between; never inside a menu, a modal dialog or a drag,
/// where it would wait the next turn. A pane that opened a folder of the user's meanwhile is skipped.
pub(crate) unsafe fn pane_load_tick(main: HWND) {
    _ = KillTimer(Some(main), TIMER_PANE_LOAD);
    let (enabled, menu, busy) = hold_state(main);
    if defer_args(enabled, menu, busy) {
        SetTimer(Some(main), TIMER_PANE_LOAD, 100, None);
        return;
    }
    let next = app(|a| {
        // the user made a waiting pane the active one (Ctrl+number, Alt+arrow, a swap): it goes first
        let act = a.panes.get(a.s.active).and_then(Option::as_ref).filter(|p| p.wait_first).map(|p| p.hwnd);
        if let Some(h) = act {
            a.load_q.retain(|&q| q != h);
            a.load_q.insert(0, h);
        }
        while !a.load_q.is_empty() {
            let h = a.load_q.remove(0);
            let slot = a.panes.iter().position(|p| p.as_ref().is_some_and(|p| p.hwnd == h && p.wait_first));
            if let Some(i) = slot {
                a.panes[i].as_mut().map(|p| p.wait_first = false);
                return Some((i, i == a.s.active, !a.load_q.is_empty()));
            }
        }
        None
    });
    let Some((i, active, more)) = next else { return };
    let focus = GetFocus();
    first_nav(i);
    if active {
        // the pane in use had no list to take the keys until now (focus_view found none): give it them
        if !focus.is_invalid() {
            focus_view(i);
        }
    } else if GetFocus() != focus && IsWindow(Some(focus)).as_bool() {
        // its new list must not take the keys from the pane in use (focus only: the active pane stays as it is)
        _ = SetFocus(Some(focus));
    }
    if more {
        SetTimer(Some(main), TIMER_PANE_LOAD, 10, None);
    }
}

// Moves a batch of windows at once (one repaint, no copied bits).
pub(crate) unsafe fn move_all(moves: &[(HWND, RECT)], eb: Option<(&IExplorerBrowser, RECT)>) {
    let Ok(mut dwp) = BeginDeferWindowPos(moves.len() as i32 + 1) else { return };
    for (h, r) in moves.iter().filter(|(h, _)| !h.0.is_null()) {
        match DeferWindowPos(dwp, *h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, MOVE) {
            Ok(d) => dwp = d,
            Err(_) => return,
        }
    }
    if let Some((eb, r)) = eb {
        _ = eb.SetRect(Some(&mut dwp as *mut HDWP), r);
    }
    _ = EndDeferWindowPos(dwp);
}

// Pane window h's geometry as it is on screen: a narrow bar spreads its focused address or filter edit. Painting,
// clicks, hover and layout_pane all go through here, so what is drawn is what is hit.
pub(crate) unsafe fn pane_geo_of(h: HWND, dpi: i32) -> PaneGeo {
    pane_geo_wide(h, dpi, None)
}

// pane_geo_of with the focused field given (None: read it)
unsafe fn pane_geo_wide(h: HWND, dpi: i32, wide: Option<Wide>) -> PaneGeo {
    let mut rc = RECT::default();
    _ = GetClientRect(h, &mut rc);
    let wide = wide.unwrap_or_else(|| {
        let f = GetFocus();
        let on = |id: i32| !f.is_invalid() && GetDlgItem(Some(h), id).is_ok_and(|e| e == f);
        if on(ID_EDIT) {
            Wide::Addr
        } else if on(ID_FILTER) {
            Wide::Filt
        } else {
            Wide::No
        }
    });
    let (tabs, dense, big) = (TABS_ON.load(Ordering::Relaxed), DENSE_ON.load(Ordering::Relaxed), BIG_ON.load(Ordering::Relaxed));
    pane_geo_at(rc.right, rc.bottom, dpi, bar_grow_now(dpi), tabs, dense, big, wide, rounded())
}

// Posted to a pane: its address edit, clicked while it showed typed text, took the focus; spread it now that the
// click has put the caret (moved during the click, the caret would land where the edit was)
pub(crate) const WM_FIELD_SPREAD: u32 = WM_APP + 66;

// Focus going into or out of h's address / filter edit: a folded bar spreads or folds that field again (only the
// bar's own controls move); on a bar with room the field just repaints its focus ring (and the address swaps
// crumbs and edit).
pub(crate) unsafe fn field_focus(h: HWND, id: i32) {
    let dpi = app(|a| a.dpi);
    let (no, wide) = (pane_geo_wide(h, dpi, Some(Wide::No)), if id == ID_EDIT { Wide::Addr } else { Wide::Filt });
    if pane_geo_wide(h, dpi, Some(wide)) != no {
        let e = GetDlgItem(Some(h), ID_EDIT).unwrap_or_default();
        if id == ID_EDIT && GetFocus() == e && GetKeyState(VK_LBUTTON.0 as i32) < 0 {
            _ = PostMessageW(Some(h), WM_FIELD_SPREAD, WPARAM(0), LPARAM(0));
        } else {
            place_head(h);
        }
        sync_addr(h); // repaints
    } else if id == ID_EDIT {
        sync_addr(h);
    } else {
        _ = InvalidateRect(Some(h), None, false);
    }
}

// The bar's buttons and edits where pane_geo_of puts them now (the list below stays)
pub(crate) unsafe fn place_head(h: HWND) {
    if let Some((moves, _)) = head_moves(h) {
        move_all(&moves, None);
        head_rehover(h); // the filter icon may have moved under a still pointer
    }
}

// The bar's controls with their places, and pane_geo_of itself
unsafe fn head_moves(h: HWND) -> Option<(Vec<(HWND, RECT)>, PaneGeo)> {
    let dpi = app(|a| a.panes.iter().flatten().any(|p| p.hwnd == h).then_some(a.dpi))?;
    let fh = app(|a| a.fh) + 2;
    let s = |v: i32| v * dpi / 96;
    let pg = pane_geo_of(h, dpi);
    // borderless edit, vertically centred inside its pill (none in a folded one: it is zero wide)
    let inside = |p: RECT, l: i32, r: i32| {
        let top = p.top + (p.bottom - p.top - fh) / 2;
        RECT { left: p.left + l, top, right: (p.right - r).max(p.left + l), bottom: top + fh }
    };
    let ctl = |id: i32| GetDlgItem(Some(h), id).unwrap_or_default();
    let mut moves: Vec<(HWND, RECT)> = [ID_BACK, ID_FWD, ID_UP, ID_OPEN_IN].iter().zip(pg.btn).map(|(&id, r)| (ctl(id), r)).collect();
    moves.push((ctl(ID_EDIT), inside(pg.addr, crumb_field(pg.addr, dpi).left - pg.addr.left, s(6)))); // where the crumbs start
    let icon_w = filter_icon_rect(pg.filt, s(24)).map_or(s(24), |r| r.right - r.left); // folded: the whole slot, no edit
    moves.push((ctl(ID_FILTER), inside(pg.filt, icon_w, s(6))));
    moves.push((ctl(ID_FAV), pg.fav));
    Some((moves, pg))
}

pub(crate) unsafe fn layout_pane(h: HWND) {
    let Some((eb, disp)) = app(|a| a.panes.iter().flatten().find(|p| p.hwnd == h).map(|p| (p.eb.clone(), p.disp.clone()))) else {
        return;
    };
    let Some((moves, pg)) = head_moves(h) else { return };
    let ctl = |id: i32| GetDlgItem(Some(h), id).unwrap_or_default();
    move_all(&moves, Some((&eb, pg.view)));
    show_path_end(ctl(ID_EDIT), &disp);
    sync_addr(h);
    head_rehover(h); // resized, or the tab strip shown / hidden: the tabs and the filter icon moved
}

// The toolbar's place buttons, each (left, width) left to right, in a toolbar ending at `limit`: which show, and the
// … button's left. All fit: all shown and no … button, the layout as it always was. Else the ones that still fit
// leave room for it, `gap` after the last of them (where the first was, none fitting); None when it doesn't fit either.
pub(crate) fn place_fit(spans: &[(i32, i32)], limit: i32, gap: i32, more_w: i32) -> (Vec<bool>, Option<i32>) {
    let fits = |lim: i32| spans.iter().map(|&(l, w)| l + w <= lim).collect::<Vec<_>>();
    let all = fits(limit);
    if all.iter().all(|&on| on) {
        return (all, None);
    }
    let some = fits(limit - gap - more_w);
    let at = spans.iter().zip(&some).filter(|t| *t.1).map(|(&(l, w), _)| l + w + gap).last().unwrap_or(spans[0].0);
    (some, (at + more_w <= limit).then_some(at))
}

pub(crate) unsafe fn relayout() {
    ctrl_hint_off(); // Ctrl-held keycaps were placed for the old layout
    labels_off(); // so were Ctrl+;'s letters
    kbd_tip_hide(); // so was a toolbar button's tooltip (drive / update buttons come and go, the buttons move)
    flash_off(); // so was the ring round a pane just picked
    pane_fx_off(); // and a ring gliding to a zoomed / swapped pane (started again after the layout that moved it)
    // a pending Ctrl+Alt+arrow lands with this layout (key release, zoom, a session, DPI ...): its guide bar goes
    if let Some(bars) = app(|a| a.nudge.take().map(|_| a.bars)) {
        for b in bars {
            _ = ShowWindow(b, SW_HIDE);
        }
    }
    sync_panes();
    let Some((main, moves, label, shown)) = app(|a| {
        a.gap_hot = None; // its splitter may be gone; the whole window is repainted below
        if a.main.0.is_null() {
            return None;
        }
        if a.zoom.is_some_and(|z| z != a.s.active || z >= a.s.panes()) {
            a.zoom = None;
        }
        let g = geo(a);
        let s = |v: i32| v * a.dpi / 96;
        let btn_h = bars_h(a.dpi, bar_grow_now(a.dpi)).1; // toolbar buttons grow with the Text size, as the toolbar does
        let extra = tb_extra(a.s.big_buttons, g.w, a.dpi); // Bigger buttons: wider too
        let (bw, pw, mw) = (s(32) + extra, s(30) + extra, s(28) + extra); // icon buttons, place buttons, the … button
        let sr = side_rect(&g);
        // a rounded plate (Windows 11): the tree's square corners stay inside its curve, as a pane's list does
        let foot = if rounded() { card_radius(a.dpi) } else { s(2) };
        let tree = RECT { left: sr.left + s(2), top: sr.top + s(4), right: sr.right - s(2), bottom: sr.bottom - foot };
        let mut moves = if g.tree { vec![(a.tree_hwnd, tree)] } else { Vec::new() };
        let mut shown = vec![(a.tree_hwnd, g.tree)];
        let mut x = g.pad;
        let tb = |id: i32| unsafe { GetDlgItem(Some(a.main), id) }.unwrap_or_default();
        // the Everything magnifier only while Everything runs
        let ev = unsafe { ev_shown() };
        shown.push((tb(ID_TB_EV), ev));
        let left = [(ID_TB_LAYOUT, s(70)), (ID_TB_SAVE, bw), (ID_TB_LOAD, bw), (ID_TB_VIEW, bw), (ID_TB_FAV, bw), (ID_TB_EV, bw)];
        for (id, w) in left.into_iter().filter(|&(id, _)| id != ID_TB_EV || ev) {
            moves.push((tb(id), RECT { left: x, top: s(5), right: x + w, bottom: s(5) + btn_h }));
            x += w + s(4);
        }
        let right = g.w - g.pad; // the theme toggle sits at the far right
        moves.push((tb(ID_TB_THEME), RECT { left: right - bw, top: s(5), right, bottom: s(5) + btn_h }));
        // a newer release: the blue Update button just left of it
        let mut edge = right - bw;
        let up = update_shown();
        if up {
            moves.push((tb(ID_TB_UPDATE), RECT { left: edge - s(8) - s(78), top: s(5), right: edge - s(8), bottom: s(5) + btn_h }));
            edge -= s(8) + s(78);
        }
        shown.push((tb(ID_TB_UPDATE), up));
        // drive buttons after them; in a narrow window the last letters hide rather than run into the theme toggle
        // wide enough for a drive-kind icon before the letter when all of them fit, else letters only, as before
        // then the cloud folder buttons (square icons), s(6) after the drives; the Recycle Bin button last, s(6)
        // after them: the first to hide, the clouds next; all counted in so wide drive buttons never push them out
        // alone. No cloud folders: everything exactly where it was without them. Plugged-in phones / cameras go
        // between the drives and the clouds, the same way: hidden after the clouds, before the drives; none, no change.
        // WSL distributions between the devices and the clouds: hidden after the clouds, before the devices.
        // Network locations between the WSL ones and the clouds: hidden after the clouds, before the WSL ones.
        x += s(6);
        let n = a.drives.len() as i32;
        let m = a.clouds.len() as i32;
        let k = a.devices.len() as i32;
        let l = a.wsls.len() as i32;
        let q = a.nets.len() as i32;
        let group = |c: i32| if c > 0 { c * (pw + s(2)) - s(2) + s(6) } else { 0 };
        let (cw, vw, lw, qw) = (group(m), group(k), group(l), group(q));
        let wide = s(46) + extra;
        let dw = if x + n * (wide + s(2)) - s(2) + s(6) + vw + lw + qw + cw + pw <= edge - s(12) { wide } else { bw };
        // each place button where it goes; which of them show is judged once they are all placed (place_fit)
        let mut places: Vec<(HWND, RECT)> = Vec::new();
        let at = |l: i32, w: i32| RECT { left: l, top: s(5), right: l + w, bottom: s(5) + btn_h };
        let mut bx = x;
        for &(_, _, h) in &a.drives {
            places.push((h, at(x, dw)));
            x += dw + s(2);
            bx = x - s(2) + s(6);
        }
        for d in &a.devices {
            places.push((d.h, at(bx, pw)));
            bx += pw + s(2);
        }
        if k > 0 {
            bx += s(6) - s(2);
        }
        for w in &a.wsls {
            places.push((w.h, at(bx, pw)));
            bx += pw + s(2);
        }
        if l > 0 {
            bx += s(6) - s(2);
        }
        for t in &a.nets {
            places.push((t.h, at(bx, pw)));
            bx += pw + s(2);
        }
        if q > 0 {
            bx += s(6) - s(2);
        }
        for c in &a.clouds {
            places.push((c.h, at(bx, pw)));
            bx += pw + s(2);
        }
        if m > 0 {
            bx += s(6) - s(2);
        }
        let bin = tb(ID_BIN);
        if !bin.0.is_null() {
            places.push((bin, at(bx, pw)));
        }
        // the ones squeezed out of a narrow window gather behind the … button (its menu is Alt+F1's)
        let spans: Vec<(i32, i32)> = places.iter().map(|p| (p.1.left, p.1.right - p.1.left)).collect();
        let (fit, more) = place_fit(&spans, edge - s(12), s(6), mw);
        for ((h, r), on) in places.into_iter().zip(fit) {
            moves.push((h, r));
            shown.push((h, on));
        }
        if let Some(l) = more {
            moves.push((tb(ID_TB_MORE), at(l, mw)));
        }
        shown.push((tb(ID_TB_MORE), more.is_some()));
        if !a.status_hwnd.0.is_null() {
            moves.push((a.status_hwnd, status_rect(&g)));
        }
        let full = RECT { left: g.gx, top: g.top, right: g.w - g.pad, bottom: g.bot };
        for (i, p) in a.panes.iter().enumerate().take(a.s.panes()) {
            if let Some(p) = p {
                moves.push((p.hwnd, if a.zoom == Some(i) { full } else { cell_rect(&g, &a.s.heights, i) }));
                shown.push((p.hwnd, a.zoom.is_none_or(|z| z == i)));
            }
        }
        Some((a.main, moves, layout_label(&a.s.heights), shown))
    }) else {
        return;
    };
    move_all(&moves, None);
    for (h, on) in shown {
        // a toolbar button the keys were on, squeezed out of a narrow window: the focus to the list, not lost
        if !on && !h.0.is_null() && GetFocus() == h && is_toolbar_button(h) {
            focus_view(app(|a| a.s.active));
        }
        _ = ShowWindow(h, if on { SW_SHOW } else { SW_HIDE });
    }
    if let Ok(b) = GetDlgItem(Some(main), ID_TB_MORE) {
        _ = InvalidateRect(Some(b), None, false); // its underline: whether the marked place is one it gathers
    }
    start_reveal(main); // sidebar size may have changed: keep its selection in view
    if let Ok(b) = GetDlgItem(Some(main), ID_TB_LAYOUT) {
        if text_of(b) != label {
            _ = SetWindowTextW(b, &HSTRING::from(label));
            layout_a11y(b);
        }
        // its picture follows splitter drags, swaps and zoom too, which keep the label
        _ = InvalidateRect(Some(b), None, false);
    }
    _ = InvalidateRect(Some(main), None, true);
    status_dirty(); // its zones depend on the width, and the main window no longer paints over it
    // Paint now: WM_PAINT is only generated once the message queue is empty, which never happens
    // while the mouse keeps moving, so mid-drag the views would keep showing the previous frame.
    _ = RedrawWindow(Some(main), None, None, RDW_UPDATENOW | RDW_ALLCHILDREN);
}

// Splitter drag shows translucent guide bars where the boundaries will land; the panes move once, on release.
pub(crate) unsafe fn show_bars() {
    let Some((main, bars, rects, alpha)) = app(|a| {
        let d = a.drag.or(a.nudge)?;
        let g = geo(a);
        // dragged onto a snap spot: solid, thicker and across the columns in line; Ctrl+Alt+arrow keeps the plain guide
        let (r, on) = match a.drag {
            Some(_) => drag_line(&g, d, 60 * a.dpi / 96, a.dpi).unzip(),
            None => (gap_line(&g, d, 3 * a.dpi / 96), None),
        };
        let rects = if matches!(d, Hit::Row(..)) { [None, r] } else { [r, None] };
        Some((a.main, a.bars, rects, if on == Some(true) { 255 } else { 170 }))
    }) else {
        return;
    };
    for (b, r) in bars.into_iter().zip(rects) {
        match r {
            Some(r) => {
                let mut p = POINT { x: r.left, y: r.top };
                _ = ClientToScreen(main, &mut p);
                _ = SetLayeredWindowAttributes(b, COLORREF(0), alpha, LWA_ALPHA); // every time: none left from the last drag
                _ = SetWindowPos(b, None, p.x, p.y, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
            None => _ = ShowWindow(b, SW_HIDE),
        }
    }
}

pub(crate) extern "system" fn bar_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

// ---------- the ring round a pane picked from the keyboard ----------
// Like a tiling window manager's focus flash (flashfocus in i3 / sway) or macOS's shake to find the pointer: a pane
// reached with Ctrl+1 … 9, Alt+Shift+arrow, Ctrl+Tab, Ctrl+P or moved with Ctrl+Alt+Shift+arrow gets a ring in the
// selection colour that fades within half a second, so the eye finds it among 16. The mouse brings no ring: it is
// where the eye already is. A see-through popup shaped to the ring (no clicks, no focus, as the drag guide bars).

thread_local! {
    // the ring on screen: when it came, the pane it marks, that pane's window rect then, whether it fades
    static FLASH: Cell<Option<(Instant, HWND, RECT, bool)>> = const { Cell::new(None) };
}

const FLASH_TIMER: usize = 1; // the ring window's own (and only) timer
const FLASH_TICK_MS: u32 = 30;

/// The ring's opacity `ms` after it came, None once it is gone. With animations on it holds a moment, then eases
/// out (fast first, slow at the end) to nothing by 500 ms; with them off it stays as it is for 400 ms, then goes.
pub(crate) fn flash_alpha(ms: u64, animate: bool) -> Option<u8> {
    const FULL: u8 = 230;
    const HOLD: u64 = 80;
    const FADE: u64 = 420;
    const STILL: u64 = 400;
    if !animate {
        return (ms < STILL).then_some(FULL);
    }
    if ms < HOLD {
        return Some(FULL);
    }
    let left = 1.0 - (ms - HOLD) as f64 / FADE as f64;
    (left > 0.0).then(|| (FULL as f64 * left * left).round() as u8)
}

/// The hole inside a w × h ring `t` thick (window coordinates), or None when the pane is too small to ring.
pub(crate) fn ring_hole(w: i32, h: i32, t: i32) -> Option<RECT> {
    (t > 0 && w > 2 * t && h > 2 * t).then_some(RECT { left: t, top: t, right: w - t, bottom: h - t })
}

// A ring window's shape: its w × h rect less `hole`. On Windows 11 (rounded()) the outside follows the pane plates'
// curve (card_radius) and the hole what is left of it inside the ring (square once the ring is as thick). Round
// regions leave out their right and bottom pixel and take diameters, hence the + 1 and the 2 ×.
unsafe fn ring_rgn(w: i32, h: i32, hole: RECT, dpi: i32) -> HRGN {
    let k = if rounded() { card_radius(dpi) } else { 0 };
    let ki = (k - hole.left).max(0);
    let rgn = if k > 0 { CreateRoundRectRgn(0, 0, w + 1, h + 1, 2 * k, 2 * k) } else { CreateRectRgn(0, 0, w, h) };
    let inner = if ki > 0 {
        CreateRoundRectRgn(hole.left, hole.top, hole.right + 1, hole.bottom + 1, 2 * ki, 2 * ki)
    } else {
        CreateRectRgn(hole.left, hole.top, hole.right, hole.bottom)
    };
    CombineRgn(Some(rgn), Some(rgn), Some(inner), RGN_DIFF);
    _ = DeleteObject(inner.into());
    rgn
}

// Called after set_active / focus_view (which may unzoom, or carry the zoom over, and lay out again), so the pane's rect is its final one.
pub(crate) unsafe fn flash_pane(i: usize) {
    let (w, main, pane, dpi) = app(|a| (a.flash, a.main, a.panes.get(i).and_then(|p| p.as_ref()).map(|p| p.hwnd), a.dpi));
    let Some(pane) = pane else { return };
    if w.is_invalid() || !IsWindowVisible(main).as_bool() || IsIconic(main).as_bool() || !IsWindowVisible(pane).as_bool() {
        return;
    }
    let mut r = RECT::default();
    if GetWindowRect(pane, &mut r).is_err() {
        return;
    }
    let (cw, ch) = (r.right - r.left, r.bottom - r.top);
    let Some(hole) = ring_hole(cw, ch, 4 * dpi / 96) else { return };
    // inside the pane's own rect: never over a neighbour or past the window's edge
    SetWindowRgn(w, Some(ring_rgn(cw, ch, hole, dpi)), false); // the system owns the region from here
    let animate = load_animate();
    // Placed and painted while still see-through (alpha 0 when hidden: flash_off, or never set at first), and only
    // then made opaque: there is no background brush, so shown first it would be a black ring, or the old colour
    // after a theme or selection colour change, for a frame before WM_PAINT.
    _ = SetWindowPos(w, None, r.left, r.top, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    _ = InvalidateRect(Some(w), None, false); // in the selection colour of now (a held key's next pane, a new theme)
    _ = UpdateWindow(w);
    _ = SetLayeredWindowAttributes(w, COLORREF(0), flash_alpha(0, animate).unwrap_or(0), LWA_ALPHA);
    FLASH.set(Some((Instant::now(), pane, r, animate)));
    SetTimer(Some(w), FLASH_TIMER, FLASH_TICK_MS, None); // the same number again restarts it
}

pub(crate) unsafe fn flash_off() {
    if FLASH.take().is_none() {
        return;
    }
    let w = app(|a| a.flash);
    _ = KillTimer(Some(w), FLASH_TIMER);
    _ = SetLayeredWindowAttributes(w, COLORREF(0), 0, LWA_ALPHA);
    _ = ShowWindow(w, SW_HIDE);
}

// Each tick the ring fades, and goes at once when what it marks changed: the pane moved or resized (window moved
// to another monitor, resized, a new DPI, a new layout), it or main hid (tray, minimised) or another pane is active.
unsafe fn flash_tick(w: HWND) {
    let Some((t0, pane, at, animate)) = FLASH.get() else {
        _ = KillTimer(Some(w), FLASH_TIMER);
        return;
    };
    let (main, active) = app(|a| (a.main, a.panes.get(a.s.active).and_then(|p| p.as_ref()).map(|p| p.hwnd)));
    let mut r = RECT::default();
    let same = active == Some(pane)
        && IsWindowVisible(main).as_bool()
        && !IsIconic(main).as_bool()
        && IsWindowVisible(pane).as_bool()
        && GetWindowRect(pane, &mut r).is_ok()
        && r == at;
    match flash_alpha(t0.elapsed().as_millis() as u64, animate).filter(|_| same) {
        Some(alpha) => _ = SetLayeredWindowAttributes(w, COLORREF(0), alpha, LWA_ALPHA),
        None => flash_off(),
    }
}

pub(crate) extern "system" fn flash_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER if wp.0 == FLASH_TIMER => flash_tick(h),
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                // the whole window is the ring (its region): one fill in the selection colour (high contrast's included)
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                let mut rc = RECT::default();
                _ = GetClientRect(h, &mut rc);
                fill(dc, rc, app(|a| a.s.accent_now()));
                _ = EndPaint(h, &ps);
            }
            // main minimised and back: an owned popup comes back with it; the ring is not to (flash_tick hides it)
            WM_SHOWWINDOW if lp.0 != 0 => {}
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

// ---------- a ring gliding from a pane's old cell to its new one ----------
// Like Windows' maximize / snap animation or macOS's window zoom: zooming a pane in or out, or swapping two, changes
// the whole grid in one frame, so among 9 or 16 panes it is easy to lose which went where. A ring in the selection
// colour glides from the old cell to the new one (two crossing rings for a swap), then fades. Drawn over the finished
// layout only: focus, zoom and the session are as before, and nothing waits on it. Two more GridsFlash windows (no
// clicks, no focus); timed by the clock, not by ticks, as views repainting after a zoom can hold timer messages back.

thread_local! {
    // the glide on screen: when the layout landed, and per ring window the pane it follows, its from and to (screen)
    static FX: Cell<Option<(Instant, [Option<(HWND, RECT, RECT)>; 2])>> = const { Cell::new(None) };
}

const FX_MOVE_MS: u64 = 160;
const FX_FADE_MS: u64 = 60;
const FX_ALPHA: u8 = 230;

/// The ring's rect at `t` (0 = from, 1 = to, clamped outside), eased out: fast first, settling into place.
pub(crate) fn pane_fx_rect(from: RECT, to: RECT, t: f64) -> RECT {
    let e = 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
    let at = |a: i32, b: i32| a + ((b - a) as f64 * e).round() as i32;
    let (left, top) = (at(from.left, to.left), at(from.top, to.top));
    RECT { left, top, right: at(from.right, to.right).max(left), bottom: at(from.bottom, to.bottom).max(top) }
}

/// The rings' opacity `ms` after the layout landed: full while they glide, then fading out; None once gone.
pub(crate) fn pane_fx_alpha(ms: u64) -> Option<u8> {
    if ms < FX_MOVE_MS {
        return Some(FX_ALPHA);
    }
    let left = 1.0 - (ms - FX_MOVE_MS) as f64 / FX_FADE_MS as f64;
    (left > 0.0).then(|| (FX_ALPHA as f64 * left).round() as u8)
}

/// Pane window `h`'s rect on screen, if it shows.
pub(crate) unsafe fn shown_rect(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    (IsWindowVisible(h).as_bool() && GetWindowRect(h, &mut r).is_ok()).then_some(r)
}

/// Where the ring following pane `h` is on screen now, mid-glide: a second zoom goes on from there.
pub(crate) fn pane_fx_now(h: HWND) -> Option<RECT> {
    let (t0, rings) = FX.get()?;
    let (_, from, to) = rings.into_iter().flatten().find(|r| r.0 == h)?;
    Some(pane_fx_rect(from, to, t0.elapsed().as_millis() as f64 / FX_MOVE_MS as f64))
}

// Ring window w shaped to a 3 px (at 96 DPI) ring round r and painted; hidden when r is too small to ring.
unsafe fn fx_place(w: HWND, r: RECT, dpi: i32) -> bool {
    let (cw, ch) = (r.right - r.left, r.bottom - r.top);
    let Some(hole) = ring_hole(cw, ch, 3 * dpi / 96) else {
        _ = ShowWindow(w, SW_HIDE);
        return false;
    };
    SetWindowRgn(w, Some(ring_rgn(cw, ch, hole, dpi)), false); // the system owns the region from here
    _ = SetWindowPos(w, None, r.left, r.top, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    _ = InvalidateRect(Some(w), None, false); // in the selection colour of now (flash_proc paints it)
    _ = UpdateWindow(w);
    true
}

/// Ring k glides for pane `.0` from `.1` to `.2` (screen rects), the first frame at once. Called once the layout, the
/// active pane and the focus have landed. Not with Windows' animation effects off, Grids minimized or hidden or not
/// in front, mid-drag, or when nothing moved.
pub(crate) unsafe fn pane_fx_start(rings: [Option<(HWND, RECT, RECT)>; 2]) {
    pane_fx_off();
    let rings = rings.map(|r| r.filter(|r| r.1 != r.2));
    let (fx, main, dpi, drag) = app(|a| (a.fx, a.main, a.dpi, a.drag.is_some()));
    if rings.iter().all(Option::is_none)
        || drag
        || fx.iter().any(|w| w.is_invalid())
        || !IsWindowVisible(main).as_bool()
        || IsIconic(main).as_bool()
        || !app_in_front()
        || !load_animate()
    {
        return;
    }
    // placed and painted while still see-through (alpha 0 from pane_fx_off, or never set), only then shown: there is
    // no background brush, so a black or old-colour frame would show first otherwise
    for (w, r) in fx.into_iter().zip(rings) {
        if let Some((_, from, _)) = r {
            if fx_place(w, from, dpi) {
                _ = SetLayeredWindowAttributes(w, COLORREF(0), FX_ALPHA, LWA_ALPHA);
            }
        }
    }
    FX.set(Some((Instant::now(), rings)));
    SetTimer(Some(main), TIMER_PANE_FX, 15, None);
}

/// The rings go at once: the glide ended, or what it showed changed (a new layout, the window moved, another app).
pub(crate) unsafe fn pane_fx_off() {
    if FX.take().is_none() {
        return;
    }
    let (main, fx) = app(|a| (a.main, a.fx));
    _ = KillTimer(Some(main), TIMER_PANE_FX);
    for w in fx {
        _ = SetLayeredWindowAttributes(w, COLORREF(0), 0, LWA_ALPHA);
        _ = ShowWindow(w, SW_HIDE); // hidden, not left see-through: a still screen is as without the glide
    }
}

/// TIMER_PANE_FX: the next frame, by the time since the layout landed.
pub(crate) unsafe fn pane_fx_tick() {
    let (main, fx, dpi) = app(|a| (a.main, a.fx, a.dpi));
    let Some((t0, rings)) = FX.get() else {
        _ = KillTimer(Some(main), TIMER_PANE_FX);
        return;
    };
    let ms = t0.elapsed().as_millis() as u64;
    let shown = IsWindowVisible(main).as_bool() && !IsIconic(main).as_bool() && app_in_front();
    let Some(alpha) = pane_fx_alpha(ms).filter(|_| shown) else {
        pane_fx_off();
        return;
    };
    for (w, r) in fx.into_iter().zip(rings) {
        let Some((_, from, to)) = r else { continue };
        let at = pane_fx_rect(from, to, ms as f64 / FX_MOVE_MS as f64);
        let mut now = RECT::default();
        // landed: only the fade from here
        if (GetWindowRect(w, &mut now).is_ok() && now == at && IsWindowVisible(w).as_bool()) || fx_place(w, at, dpi) {
            _ = SetLayeredWindowAttributes(w, COLORREF(0), alpha, LWA_ALPHA);
        }
    }
}

pub(crate) unsafe fn end_drag() {
    let Some(bars) = app(|a| a.drag.take().map(|_| a.bars)) else { return };
    for b in bars {
        _ = ShowWindow(b, SW_HIDE);
    }
    refresh_drives(); // one that came or went mid-drag
    refresh_clouds();
    refresh_wsl();
    refresh_net();
    devices_found(); // a phone found mid-drag
    relayout();
    redraw_all();
}

// Ctrl+Alt+arrow (tmux's resize-pane): the active pane's splitter moves 32 px that way, as if dragged; held, it keeps
// going. As in a drag only the guide bar moves; the panes follow once the key is let go (end_nudge).
pub(crate) unsafe fn nudge_split(dx: i32, dy: i32, repeat: bool) {
    // Err: why not (only the 60 px minimum is PaneMin; zoomed, mid-drag or no border that way are NoBorder)
    let moved = app(|a| {
        if a.zoom.is_some() || a.drag.is_some() {
            return Err(Fail::NoBorder);
        }
        let Some((d, sign)) = nudge_target(&a.s.heights, a.s.active, dx, dy) else { return Err(Fail::NoBorder) };
        let g = geo(a);
        let (step, min) = (sign * 32 * a.dpi / 96, 60 * a.dpi / 96);
        // the splitter's spot as the mouse hands it to drag_ratio: the gap's middle less half a gap = the cell's end
        let (r, k, end, start, len) = match d {
            Hit::Col(k) => (&mut a.s.colr, k, g.xs.get(k).map(|x| x.1), g.gx, g.w - g.pad - g.gx),
            Hit::Row(c, k) => {
                let Some(r) = a.s.rowr.get_mut(c) else { return Err(Fail::NoBorder) };
                (r, k, g.ys.get(c).and_then(|y| y.get(k)).map(|y| y.1), g.top, g.bot - g.top)
            }
            Hit::Side => return Err(Fail::NoBorder),
        };
        let Some(end) = end.filter(|_| k + 1 < r.len()) else { return Err(Fail::NoBorder) };
        let old = r[k];
        drag_ratio(r, k, end + step, start, len, g.gap, min);
        if (r[k] - old).abs() < 1e-9 {
            return Err(Fail::PaneMin); // already at the 60 px minimum
        }
        a.nudge = Some(d);
        Ok(())
    });
    match moved {
        Ok(()) => show_bars(),
        Err(why) if !repeat => fail(why, ""),
        Err(_) => {}
    }
}

pub(crate) unsafe fn end_nudge() {
    if app(|a| a.nudge.is_some()) {
        relayout();
        redraw_all();
    }
}

// Ctrl+Alt+Enter: the active pane wide with the others still in view, then all even, then the sizes before (size_step).
pub(crate) unsafe fn step_size() {
    if app(|a| a.drag.is_some()) {
        return;
    }
    if app(|a| a.s.panes() <= 1) {
        return warn(tr("Only one pane is open: nothing to resize", "패널이 하나뿐이라 크기를 바꿀 것이 없음").into());
    }
    // where its ring starts, as toggle_zoom's
    let pane = app(|a| a.panes.get(a.s.active).and_then(|p| p.as_ref()).map(|p| p.hwnd));
    let from = pane.and_then(|h| pane_fx_now(h).or_else(|| shown_rect(h)));
    let done = app(|a| {
        let g = geo(a);
        let room = Room { w: g.w - g.pad - g.gx, h: g.bot - g.top, gap: g.gap, min: 60 * a.dpi / 96 };
        let now = (a.s.colr.clone(), a.s.rowr.clone());
        let m = size_step(&a.s.heights, &now, a.s.active, a.step_memo.as_ref(), a.zoom.is_some(), &room)?;
        let next = size_step(&a.s.heights, &m.set, a.s.active, Some(&m), false, &room).map(|n| n.step);
        let step = m.step;
        (a.s.colr, a.s.rowr) = m.set.clone();
        a.zoom = None;
        a.step_memo = Some(m);
        Some((step, next))
    });
    let Some((step, next)) = done else {
        return warn(tr("No room to widen this pane · make the window bigger", "지금 패널을 넓힐 자리가 없음 · 창을 키워 보세요").into());
    };
    relayout();
    redraw_all();
    if let (Some(h), Some(from)) = (pane, from) {
        if let Some(to) = shown_rect(h) {
            pane_fx_start([Some((h, from, to)), None]);
        }
    }
    set_note(size_note(step, next, KO.load(Ordering::Relaxed)));
}

/// What Ctrl+Alt+Enter just did, and what pressing it again does (`next`; not said once back at the start).
pub(crate) fn size_note(step: SizeStep, next: Option<SizeStep>, ko: bool) -> String {
    use SizeStep::*;
    let did = match (step, ko) {
        (Wide, false) => "This pane wide",
        (Wide, true) => "지금 패널 넓게",
        (Even, false) => "All panes even",
        (Even, true) => "모든 패널 고르게",
        (Back, false) => return "Back to the sizes before".into(),
        (Back, true) => return "원래 크기로".into(),
    };
    let then = match (next, ko) {
        (Some(Wide), false) => " · again: this pane wide",
        (Some(Wide), true) => " · 다시 누르면 지금 패널 넓게",
        (Some(Even), false) => " · again: all panes even",
        (Some(Even), true) => " · 다시 누르면 모두 고르게",
        (Some(Back), false) => " · again: the sizes before",
        (Some(Back), true) => " · 다시 누르면 원래 크기",
        (None, _) => "",
    };
    format!("{did}{then}")
}

// Full repaint of everything once a drag/resize/layout change is over, so nothing stale survives.
pub(crate) unsafe fn redraw_all() {
    let main = app(|a| a.main);
    if !main.0.is_null() {
        _ = RedrawWindow(Some(main), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
    }
}

/// The zoom once pane `to` is made active: a pane key (`keep`) carries it to a live pane, as tmux's select-pane -Z;
/// anything else (or no pane there, which would leave the grid empty) ends it.
pub(crate) fn zoom_after(zoom: Option<usize>, to: usize, keep: bool, live: bool) -> Option<usize> {
    zoom.filter(|_| keep && live).map(|_| to)
}

pub(crate) unsafe fn set_active(i: usize) {
    set_active_keep(i, false);
}

pub(crate) unsafe fn set_active_keep(i: usize, keep: bool) {
    let (old, hs, zoomed) = app(|a| {
        let old = std::mem::replace(&mut a.s.active, i);
        let mut zoomed = false;
        if old != i {
            a.focus_req = HWND::default();
            a.prev_active = Some(old); // Ctrl+` goes back to it
            // with the active pane, in one go: relayout ends a zoom that is not on the active pane
            zoomed = a.zoom.is_some();
            a.zoom = zoom_after(a.zoom, i, keep, a.panes.get(i).is_some_and(|p| p.is_some()));
        }
        (old, [old, i].map(|k| a.panes[k].as_ref().map(|p| p.hwnd)), zoomed)
    });
    if old != i {
        if zoomed {
            relayout();
            redraw_all();
        }
        for h in hs.into_iter().flatten() {
            repaint_header(h);
            if DIM_ON.load(Ordering::Relaxed) {
                // one list fades, the other clears; erased, as names drawn over faded ones would leave rough edges
                for lv in children_of(h, "SysListView32") {
                    _ = InvalidateRect(Some(lv), None, true);
                }
            }
        }
        request_tree_sync();
        mark_drive();
    }
}

pub(crate) unsafe fn repaint_header(pane: HWND) {
    _ = InvalidateRect(Some(pane), None, false);
    for id in [ID_BACK, ID_FWD, ID_UP, ID_OPEN_IN, ID_FAV, ID_EDIT, ID_FILTER] {
        if let Ok(c) = GetDlgItem(Some(pane), id) {
            _ = InvalidateRect(Some(c), None, true);
        }
    }
    // the layout button's picture shows the active pane and colour labels
    if let Ok(b) = GetDlgItem(Some(app(|a| a.main)), ID_TB_LAYOUT) {
        _ = InvalidateRect(Some(b), None, false);
    }
}

// A selection colour picked from the menu: saved for the current theme. Under high contrast the screen
// keeps Windows' highlight and the status line says why.
pub(crate) unsafe fn set_accent(c: u32) {
    app(|a| {
        a.s.accent_sys = false; // a colour of its own: Windows' accent no longer followed
        if a.s.dark {
            a.s.accent_dark = c;
        } else {
            a.s.accent = c;
        }
    });
    if HC_ON.load(Ordering::Relaxed) {
        set_note(hc_text().into());
    } else {
        paint_accent(c);
    }
}

// View menu > Selection colour > Windows accent colour: followed from now on, read and painted now (under
// high contrast only saved, as set_accent).
pub(crate) unsafe fn follow_sys_accent() {
    refresh_sys_accent();
    app(|a| a.s.accent_sys = true);
    if HC_ON.load(Ordering::Relaxed) {
        set_note(hc_text().into());
    } else {
        repaint_accent();
    }
}

// View menu > Background tone of the theme: `on` is gray for the light theme, black for the dark one. Picked for the
// theme not on screen, or under high contrast, it is only saved, and the status line says so.
pub(crate) unsafe fn set_tone(dark: bool, on: bool) {
    put_tone(dark, on);
    if HC_ON.load(Ordering::Relaxed) {
        set_note(hc_text().into());
    } else if app(|a| a.s.dark) != dark {
        set_note(tone_note(dark, on, KO.load(Ordering::Relaxed)).into());
    }
}

pub(crate) fn tone_note(dark: bool, on: bool, ko: bool) -> &'static str {
    let (en, k) = match (dark, on) {
        (false, false) => ("The light theme will use ivory", "라이트 테마에서 아이보리 바탕을 씁니다"),
        (false, true) => ("The light theme will use gray", "라이트 테마에서 회색 바탕을 씁니다"),
        (true, false) => ("The dark theme will use charcoal", "다크 테마에서 차콜 바탕을 씁니다"),
        (true, true) => ("The dark theme will use black", "다크 테마에서 검정 바탕을 씁니다"),
    };
    if ko { k } else { en }
}

// Saves a theme's tone and, where that theme is on screen, recolours in place (retheme: only light or dark changing
// makes panes again), saying nothing.
pub(crate) unsafe fn put_tone(dark: bool, on: bool) {
    let shown = app(|a| {
        *(if dark { &mut a.s.tone_dark } else { &mut a.s.tone_light }) = on;
        a.s.dark == dark
    });
    let changed = TONE_ON[dark as usize].swap(on, Ordering::Relaxed) != on;
    if changed && shown && !HC_ON.load(Ordering::Relaxed) {
        retheme();
    }
}

// The selection colour on screen changed by itself (Windows' accent): every place it shows, open popups too.
pub(crate) unsafe fn repaint_accent() {
    paint_accent(app(|a| a.s.accent_now()));
    redraw_popups();
}

// Paints the selection colour everywhere it shows, without saving it.
pub(crate) unsafe fn paint_accent(c: u32) {
    set_sel_accent(c);
    let (bars, panes) = app(|a| (a.bars, a.panes.iter().flatten().map(|p| p.hwnd).collect::<Vec<_>>()));
    let old = SetClassLongPtrW(bars[0], GCLP_HBRBACKGROUND, CreateSolidBrush(cref(c)).0 as isize);
    if old != 0 {
        _ = DeleteObject(HGDIOBJ(old as _));
    }
    for &p in &panes {
        repaint_header(p); // all of them: inactive panes show the accent in their filter badge
        for lv in children_of(p, "SysListView32") {
            let header = HWND(SendMessageW(lv, LVM_GETHEADER, None, None).0 as _);
            if !header.0.is_null() {
                _ = InvalidateRect(Some(header), None, true); // the sorted column's bar
            }
        }
    }
    for h in app(|a| place_buttons(a)) {
        _ = InvalidateRect(Some(h), None, false); // the active drive's (or cloud folder's, or device's) underline
    }
    status_dirty(); // the note chip and the drive bar
    redraw_tree_pill(); // the bar on the tree's selected row
    rename_repaint(); // the preview's chips and rows
    // the selected files of the list that has the keyboard (the others keep Windows' grey)
    let f = GetFocus();
    let mut c = [0u16; 32];
    let n = GetClassNameW(f, &mut c) as usize;
    if String::from_utf16_lossy(&c[..n]) == "SysListView32" && panes.iter().any(|&p| IsChild(p, f).as_bool()) {
        _ = InvalidateRect(Some(f), None, true);
    }
}

// The hosted Explorer list ignores the app-wide dark mode, so its (new, per folder) list view is dyed here.
pub(crate) unsafe fn dark_list(pane: HWND) {
    extern "system" fn collect(h: HWND, out: LPARAM) -> BOOL {
        let mut c = [0u16; 32];
        let n = unsafe { GetClassNameW(h, &mut c) } as usize;
        let class = String::from_utf16_lossy(&c[..n]);
        if class == "SysListView32" || class == "SHELLDLL_DefView" {
            unsafe { (*(out.0 as *mut Vec<(String, HWND)>)).push((class, h)) };
        }
        true.into()
    }
    let mut found: Vec<(String, HWND)> = Vec::new();
    _ = EnumChildWindows(Some(pane), Some(collect), LPARAM(&mut found as *mut _ as isize));
    // the view paints the name column itself (custom draw, light colours); recolour it on the way back
    for (_, v) in found.iter().filter(|(c, _)| c == "SHELLDLL_DefView") {
        _ = SetWindowSubclass(*v, Some(dark_view_proc), 1, 0);
    }
    let lists: Vec<HWND> = found.into_iter().filter(|(c, _)| c == "SysListView32").map(|(_, h)| h).collect();
    let (card, text) = (cref(pal().card).0 as isize, cref(pal().text).0 as isize);
    for lv in lists {
        _ = SetWindowTheme(lv, w!("DarkMode_Explorer"), PCWSTR::null()); // also darkens its scrollbars
        // the sorted-column tint stays white in dark mode
        _ = SetWindowSubclass(lv, Some(dark_list_proc), 2, 0);
        SendMessageW(lv, LVM_SETSELECTEDCOLUMN, Some(WPARAM(usize::MAX)), None);
        SendMessageW(lv, LVM_SETBKCOLOR, None, Some(LPARAM(card)));
        SendMessageW(lv, LVM_SETTEXTBKCOLOR, None, Some(LPARAM(card)));
        SendMessageW(lv, LVM_SETTEXTCOLOR, None, Some(LPARAM(text)));
        let header = HWND(SendMessageW(lv, LVM_GETHEADER, None, None).0 as _);
        if !header.0.is_null() {
            _ = SetWindowTheme(header, w!("DarkMode_ItemsView"), PCWSTR::null());
        }
        // the info tip over a file, and the full name over a truncated one
        let tip = HWND(SendMessageW(lv, LVM_GETTOOLTIPS, None, None).0 as _);
        if !tip.0.is_null() {
            _ = SetWindowTheme(tip, w!("DarkMode_Explorer"), PCWSTR::null());
        }
        _ = InvalidateRect(Some(lv), None, true);
    }
}

// The view re-sets the sorted column through an internal interface (no window message to catch),
// so it is cleared right before each paint instead. The column header is the list's child, so its
// draw notifications come through here too: dark draws each column itself, light only adds the sorted column's bar.
pub(crate) unsafe extern "system" fn dark_list_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    let dark = DARK_ON.load(Ordering::Relaxed);
    if msg == WM_PAINT && dark && DefSubclassProc(h, LVM_GETSELECTEDCOLUMN, WPARAM(0), LPARAM(0)).0 as i32 != -1 {
        DefSubclassProc(h, LVM_SETSELECTEDCOLUMN, WPARAM(usize::MAX), LPARAM(0));
    }
    if msg == WM_NOTIFY && (*(lp.0 as *const NMHDR)).code == NM_CUSTOMDRAW {
        let cd = &*(lp.0 as *const NMCUSTOMDRAW);
        if cd.hdr.hwndFrom.0 as isize == DefSubclassProc(h, LVM_GETHEADER, WPARAM(0), LPARAM(0)).0 {
            if !dark {
                let r = DefSubclassProc(h, msg, wp, lp);
                return LRESULT(r.0 | light_header(cd, r.0));
            }
            if cd.dwDrawStage == CDDS_PREPAINT {
                return LRESULT(CDRF_NOTIFYITEMDRAW as isize);
            }
            if cd.dwDrawStage == CDDS_ITEMPREPAINT {
                draw_header_item(cd);
                return LRESULT(CDRF_SKIPDEFAULT as isize);
            }
        }
    }
    if msg == LVM_SETVIEW {
        let r = DefSubclassProc(h, msg, wp, lp);
        refont_list(h); // View > Text size: into Details or out of it
        return r;
    }
    name_box(msg, wp, lp).unwrap_or_else(|| DefSubclassProc(h, msg, wp, lp))
}

// The box a name is edited in (F2, a new folder), in a list or the folder tree: whether it takes the field
// colours (dark only; light keeps Windows' own) and its outline, None for Windows' border.
fn name_box_look(dark: bool, hc: bool, accent: Option<u32>) -> (bool, Option<u32>) {
    (dark && !hc, accent.filter(|_| !hc))
}

// The accent is the one last painted, not read from App: the list may paint while Grids holds it.
fn name_box_now() -> (bool, Option<u32>) {
    name_box_look(DARK_ON.load(Ordering::Relaxed), HC_ON.load(Ordering::Relaxed), sel_accent())
}

// A list's or the tree's name box asking its parent for colours: Some is the answer, None leaves it to Windows.
unsafe fn name_box(msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if msg != WM_CTLCOLOREDIT {
        return None;
    }
    let edit = HWND(lp.0 as _);
    _ = SetWindowSubclass(edit, Some(name_box_proc), 1, 0);
    name_box_ring(edit); // its first border may have been drawn before it was hooked
    name_box_now().0.then(|| edit_colors(wp))
}

unsafe extern "system" fn name_box_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    if msg == WM_NCDESTROY {
        _ = RemoveWindowSubclass(h, Some(name_box_proc), 1);
    }
    let r = DefSubclassProc(h, msg, wp, lp);
    if msg == WM_NCPAINT {
        name_box_ring(h);
    }
    r
}

// The selection colour over the name box's own 1px border.
unsafe fn name_box_ring(edit: HWND) {
    let Some(c) = name_box_now().1 else { return };
    let mut rc = RECT::default();
    _ = GetWindowRect(edit, &mut rc);
    let dc = GetWindowDC(Some(edit));
    frame(dc, RECT { left: 0, top: 0, right: rc.right - rc.left, bottom: rc.bottom - rc.top }, 1, c);
    ReleaseDC(Some(edit), dc);
}

// The folder tree itself (tree_host_proc is on its host window): only its name box.
unsafe extern "system" fn tree_name_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    name_box(msg, wp, lp).unwrap_or_else(|| DefSubclassProc(h, msg, wp, lp))
}

// The light theme's column header stays as Windows draws it, with the bar added under the sorted column's title.
// Returns the flags to add to `answer`, the default one.
unsafe fn light_header(cd: &NMCUSTOMDRAW, answer: isize) -> isize {
    if HC_ON.load(Ordering::Relaxed) || answer & CDRF_SKIPDEFAULT as isize != 0 {
        return 0;
    }
    let stage = cd.dwDrawStage;
    if stage == CDDS_PREPAINT {
        return CDRF_NOTIFYITEMDRAW as isize;
    }
    if stage != CDDS_ITEMPREPAINT && stage != CDDS_ITEMPOSTPAINT {
        return 0;
    }
    let mut item = HDITEMW { mask: HDI_FORMAT, ..Default::default() };
    SendMessageW(cd.hdr.hwndFrom, HDM_GETITEMW, Some(WPARAM(cd.dwItemSpec)), Some(LPARAM(&mut item as *mut _ as isize)));
    if item.fmt.0 & (HDF_SORTUP.0 | HDF_SORTDOWN.0) == 0 {
        return 0;
    }
    if stage == CDDS_ITEMPREPAINT {
        return CDRF_NOTIFYPOSTPAINT as isize;
    }
    if let Some(ink) = sort_ink(cref(GetSysColor(COLOR_WINDOW)).0) {
        draw_sort_bar(cd, ink);
    }
    0
}

// The sorted column's colour on `ground`: the selection colour, as far as it reads there. None in high contrast.
unsafe fn sort_ink(ground: u32) -> Option<u32> {
    if HC_ON.load(Ordering::Relaxed) {
        return None;
    }
    cur_accent().map(|a| accent_ink(a, ground, pal().text))
}

unsafe fn draw_sort_bar(cd: &NMCUSTOMDRAW, ink: u32) {
    if let Some(bar) = sort_bar(cd.rc, GetDpiForWindow(cd.hdr.hwndFrom) as i32) {
        fill(cd.hdc, bar, ink);
    }
}

/// The bar along the bottom of the sorted column's title: in as far as the title's text, less in a narrow column.
fn sort_bar(rc: RECT, dpi: i32) -> Option<RECT> {
    let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
    if w <= 0 || h <= 0 {
        return None;
    }
    let pad = (7 * dpi / 96).min(w / 4);
    let tall = (2 * dpi / 96).max(2).min(h);
    Some(RECT { left: rc.left + pad, top: rc.bottom - tall, right: rc.right - pad, bottom: rc.bottom })
}

// A column title's background in dark mode, a shade lighter under the mouse.
fn header_ground(p: &Palette, hot: bool) -> u32 {
    if hot { blend(p.card, p.text, 0.08) } else { p.card }
}

// The column header's theme draws its labels in the light theme's dark grey whatever colour it is
// given, so in dark mode each column is drawn here: flat background, label, divider, sort chevron and bar.
pub(crate) unsafe fn draw_header_item(cd: &NMCUSTOMDRAW) {
    let (dc, rc, hdr) = (cd.hdc, cd.rc, cd.hdr.hwndFrom);
    let s = |v: i32| v * GetDpiForWindow(hdr) as i32 / 96;
    let hot = cd.uItemState.0 & (CDIS_HOT.0 | CDIS_SELECTED.0) != 0;
    let ground = header_ground(&pal(), hot);
    fill(dc, rc, ground);
    fill(dc, RECT { left: rc.right - 1, ..rc }, pal().line);
    let mut text = [0u16; 260];
    let mut item = HDITEMW { mask: HDI_TEXT | HDI_FORMAT, pszText: PWSTR(text.as_mut_ptr()), cchTextMax: text.len() as i32, ..Default::default() };
    SendMessageW(hdr, HDM_GETITEMW, Some(WPARAM(cd.dwItemSpec)), Some(LPARAM(&mut item as *mut _ as isize)));
    let sorted = item.fmt.0 & (HDF_SORTUP.0 | HDF_SORTDOWN.0) != 0;
    let accent = if sorted { sort_ink(ground) } else { None };
    let ink = accent.unwrap_or(pal().sub);
    let n = text.iter().position(|&c| c == 0).unwrap_or(0);
    if n > 0 {
        let align = if item.fmt.0 & HDF_RIGHT.0 != 0 {
            DT_RIGHT
        } else if item.fmt.0 & HDF_CENTER.0 != 0 {
            DT_CENTER
        } else {
            DT_LEFT
        };
        let mut r = RECT { left: rc.left + s(7), right: rc.right - s(7), ..rc };
        let font = SelectObject(dc, HGDIOBJ(SendMessageW(hdr, WM_GETFONT, None, None).0 as _));
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, cref(ink));
        DrawTextW(dc, &mut text[..n], &mut r, align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
        SelectObject(dc, font);
    }
    // sort chevron along the top edge, centred, as Windows 11 draws it
    if sorted {
        let up = item.fmt.0 & HDF_SORTUP.0 != 0;
        let (cx, t, arm) = ((rc.left + rc.right) / 2, s(1).max(1), s(4));
        for k in 0..=arm {
            let y = rc.top + s(1) + if up { k } else { arm - k };
            fill(dc, RECT { left: cx - k, top: y, right: cx - k + t, bottom: y + t }, ink);
            fill(dc, RECT { left: cx + k, top: y, right: cx + k + t, bottom: y + t }, ink);
        }
    }
    if let Some(c) = accent {
        draw_sort_bar(cd, c);
    }
}

// A pane's Explorer view(s) (new with each folder): hooked in either theme for the selection colour on the list
// and round its name box, and for View > Text size.
pub(crate) unsafe fn hook_view(pane: HWND) {
    for v in children_of(pane, "SHELLDLL_DefView") {
        _ = SetWindowSubclass(v, Some(dark_view_proc), 1, 0);
    }
    for lv in children_of(pane, "SysListView32") {
        _ = SetWindowSubclass(lv, Some(dark_list_proc), 2, 0);
        refont_list(lv);
    }
}

// A pane's child windows of one class (the view's list, the view itself).
pub(crate) unsafe fn children_of(pane: HWND, class: &str) -> Vec<HWND> {
    extern "system" fn collect(h: HWND, out: LPARAM) -> BOOL {
        let mut c = [0u16; 32];
        let n = unsafe { GetClassNameW(h, &mut c) } as usize;
        let (want, found) = unsafe { &mut *(out.0 as *mut (&str, Vec<HWND>)) };
        if String::from_utf16_lossy(&c[..n]) == *want {
            found.push(h);
        }
        true.into()
    }
    let mut out: (&str, Vec<HWND>) = (class, Vec::new());
    _ = EnumChildWindows(Some(pane), Some(collect), LPARAM(&mut out as *mut _ as isize));
    out.1
}

// The view paints its list (custom draw), so its drawing is adjusted on the way back. In dark mode the
// name column is recoloured. In both themes the selected names of the list that has the keyboard take the
// selection colour (sel_tint) instead of Windows' blue; a list without the keyboard (another pane, Grids
// behind) keeps a grey selection: about Windows' own in Details (grey_sel), Windows' own in the other views, as in
// high contrast. In Details a name its column cuts is shortened in its middle (cut_row). The unselected row under the mouse takes
// a paler shade (hover_tint) in every pane, a selected one a deeper one (sel_hot_tint). Only the classic list (SysListView32)
// sends these; Windows 11's newer one keeps its own colours. With Dim background panes on, a list outside the
// active pane is veiled once it is all drawn (dim_list). In Details, the letters a pane's name filter matched are
// marked under the name (paint_marks). A hidden or cut (Ctrl+X) item's name is faint like its icon (ghost_ink),
// selected or not.
pub(crate) unsafe extern "system" fn dark_view_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    let r = DefSubclassProc(h, msg, wp, lp);
    if msg != WM_NOTIFY || (*(lp.0 as *const NMHDR)).code != NM_CUSTOMDRAW {
        return r;
    }
    let dark = DARK_ON.load(Ordering::Relaxed);
    let cd = &mut *(lp.0 as *mut NMLVCUSTOMDRAW);
    let stage = cd.nmcd.dwDrawStage.0;
    // a group title comes as its own (pre)paint stage; what isn't drawn here keeps the default drawing
    if dark && cd.dwItemType == LVCDI_GROUP && (stage == CDDS_PREPAINT.0 || stage == CDDS_ITEMPREPAINT.0) && draw_group_header(cd) {
        return LRESULT(CDRF_SKIPDEFAULT as isize);
    }
    if stage == CDDS_PREPAINT.0 {
        // every pane's list, the keyboard's or not: the row under the mouse takes hover_tint
        let plain = cd.dwItemType != LVCDI_GROUP && !HC_ON.load(Ordering::Relaxed);
        if cd.dwItemType != LVCDI_GROUP {
            let lv = cd.nmcd.hdr.hwndFrom;
            let cols = if plain && KIND_ON.load(Ordering::Relaxed) { ink_cols(lv) } else { None };
            INK_COLS.set(cols.map(|[date, size]| (lv, date, size, local_now())));
            if plain {
                read_marks(lv, cd.nmcd.hdc);
            }
        }
        let post = if dimmed(cd) { CDRF_NOTIFYPOSTPAINT as isize } else { 0 };
        return if dark || plain { LRESULT(r.0 | CDRF_NOTIFYITEMDRAW as isize | post) } else { r };
    }
    if stage == CDDS_POSTPAINT.0 && dimmed(cd) {
        dim_list(cd, dark);
    }
    if stage & CDDS_ITEMPREPAINT.0 == CDDS_ITEMPREPAINT.0 {
        let sub = stage & CDDS_SUBITEM.0 != 0;
        if dark {
            (cd.clrText, cd.clrTextBk) = (cref(pal().text), cref(pal().card));
        }
        let sel = list_sel(cd);
        let hot = list_hot(cd);
        let fill = match sel {
            Some((accent, _)) => Some(row_tint(accent, hot, dark)),
            None if hot && unmarked(cd) => cur_accent().map(|a| hover_tint(a, pal().card, pal().text, dark)),
            None => grey_sel(cd).then(grey_tint),
        };
        // the kind's colour on the name only, today's green on the date only, a big file's colour on the size only:
        // the other cells get back the colour they had (looked up once a row)
        let (lv, n) = (cd.nmcd.hdr.hwndFrom, cd.nmcd.dwItemSpec);
        let ink = match sub {
            false => {
                let (kind, cells, ghost) = row_ink(cd);
                let name = if ghost { Some(cref(ghost_ink(ghost_ground(cd, fill), &pal()))) } else { kind };
                // the list draws a cut name in the colour under it, unseen; draw_cut puts the shortened one there after
                let cut = cut_row(cd, fill, hot, name.unwrap_or(cd.clrText));
                let name = cut.as_ref().map(|c| c.ground).or(name);
                CUT.set(cut);
                let ink = (name.is_some() || cells.iter().any(Option::is_some)).then_some((lv, n, name, cells, cd.clrText));
                INKED.set(ink);
                ink
            }
            true => INKED.get().filter(|&(h, k, ..)| h == lv && k == n),
        };
        if let Some((_, _, name, cells, was)) = ink {
            cd.clrText = if !sub || cd.iSubItem == 0 {
                name.unwrap_or(was)
            } else {
                cells.iter().flatten().find(|c| c.0 == cd.iSubItem).map_or(was, |c| c.1)
            };
        }
        if let Some(tint) = fill {
            if !sub {
                paint_sel(cd, tint);
            }
            // the theme would draw its own (hot) selection over it; the name's own colour stays
            cd.nmcd.uItemState = NMCUSTOMDRAW_DRAW_STATE_FLAGS(cd.nmcd.uItemState.0 & !(CDIS_SELECTED.0 | CDIS_HOT.0));
        }
        // the background a cut name's row came with
        let cut = CUT.with_borrow(|c| c.as_ref().filter(|c| c.lv == lv && c.n == n).map(|c| c.bk));
        if !sub {
            let marked = cut.is_none() && paint_marks(cd, fill.is_some()); // a cut name's: draw_cut
            MARKED.set(marked.then_some((lv, n)));
        }
        let marked = MARKED.get() == Some((lv, n));
        if fill.is_some() || marked || cut.is_some() {
            if !sub || cd.iSubItem == 0 {
                // no background of the list's own under the name: a filled cell would be square and run the
                // name column's whole width over the round fill and the marks above
                cd.clrTextBk = CLR_NONE;
            } else if !dark && (fill.is_some() || marked) {
                // the size and date cells keep the list's own background (dark mode set the plate above)
                cd.clrTextBk = COLORREF(SendMessageW(cd.nmcd.hdr.hwndFrom, LVM_GETTEXTBKCOLOR, None, None).0 as u32);
            } else if let Some(bk) = cut.filter(|_| cd.clrTextBk == CLR_NONE) {
                cd.clrTextBk = bk; // the name's carried on: back to what the row had
            }
            if !sub && (cut.is_some() || sel.is_some_and(|(_, focused)| focused) || (fill.is_some() && has_checks(lv))) {
                // once the list has drawn it: a cut name, the accent outline of the item with the keyboard, a filled row's check box
                return LRESULT(r.0 | (CDRF_NOTIFYSUBITEMDRAW | CDRF_NOTIFYPOSTPAINT) as isize);
            }
        }
        // a colour set for the item would carry on into its size and date cells without these
        if !sub && (dark || fill.is_some() || ink.is_some() || marked) {
            return LRESULT(r.0 | CDRF_NOTIFYSUBITEMDRAW as isize);
        }
    }
    if stage == CDDS_ITEMPOSTPAINT.0 {
        if let Some(c) = CUT.take().filter(|c| c.lv == cd.nmcd.hdr.hwndFrom && c.n == cd.nmcd.dwItemSpec) {
            draw_cut(cd.nmcd.hdc, &c);
        }
        let sel = list_sel(cd);
        if has_checks(cd.nmcd.hdr.hwndFrom) {
            let ticked = sel.is_some() || grey_sel(cd);
            if ticked || (list_hot(cd) && unmarked(cd)) {
                draw_check(cd, ticked);
            }
        }
        if let Some((accent, true)) = sel {
            sel_outline(cd, accent, row_tint(accent, list_hot(cd), dark));
        }
    }
    r
}

// A row's coloured cells beside its name, date then size: (column, colour).
type CellInks = [Option<(i32, COLORREF)>; 2];

thread_local! {
    // each pane's classic list and the view it shows (keep_view_list): what a row is, read while it is drawn
    // without borrowing App (the list paints while Grids may hold it)
    static VIEW_LISTS: RefCell<Vec<(HWND, IFolderView2)>> = const { RefCell::new(Vec::new()) };
    // the row last coloured: (list, row, its name's colour, its date and size cells' colours, the colour it had),
    // for its other cells
    static INKED: Cell<Option<(HWND, usize, Option<COLORREF>, CellInks, COLORREF)>> = const { Cell::new(None) };
    // the list being drawn, its Date modified and Size columns (None: not shown) and today's date; None: not in
    // Details, or colours off
    static INK_COLS: Cell<Option<(HWND, Option<i32>, Option<i32>, [u16; 6])>> = const { Cell::new(None) };
    // each Details list: its filter's plain words (none: not filtered) and its names' left margin as last measured
    // (read_marks)
    static MARKS: RefCell<Vec<(HWND, Rc<[String]>, Option<i32>)>> = const { RefCell::new(Vec::new()) };
    // the row being drawn, if its column cuts its name (cut_row)
    static CUT: RefCell<Option<CutRow>> = const { RefCell::new(None) };
    // the row last marked (paint_marks), for its cells
    static MARKED: Cell<Option<(HWND, usize)>> = const { Cell::new(None) };
    // the active pane when a list was last drawn (dimmed)
    static ACTIVE_PANE: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
}

// Whether the list being drawn is to be dimmed: Dim background panes is on and the list is not the active pane's.
// Not for a group title's own stages, nor in high contrast. The active pane is read as cur_accent reads its colour:
// the last one known while App is held.
unsafe fn dimmed(cd: &NMLVCUSTOMDRAW) -> bool {
    if !DIM_ON.load(Ordering::Relaxed) || HC_ON.load(Ordering::Relaxed) || cd.dwItemType == LVCDI_GROUP {
        return false;
    }
    if let Some(p) = APP.with(|a| a.try_borrow().ok().and_then(|a| a.panes.get(a.s.active)?.as_ref().map(|p| p.hwnd))) {
        ACTIVE_PANE.set(p);
    }
    let pane = ACTIVE_PANE.get();
    !pane.0.is_null() && !IsChild(pane, cd.nmcd.hdr.hwndFrom).as_bool()
}

// The list's own background at 40% over all it has drawn: names, icons, dates and the grey selection fade alike.
// The column header is a window of its own and stays clear (it would fade further with every paint).
unsafe fn dim_list(cd: &NMLVCUSTOMDRAW, dark: bool) {
    let lv = cd.nmcd.hdr.hwndFrom;
    let mut rc = RECT::default();
    _ = GetClientRect(lv, &mut rc);
    let header = HWND(SendMessageW(lv, LVM_GETHEADER, None, None).0 as _);
    if !header.0.is_null() && IsWindowVisible(header).as_bool() {
        let mut hr = RECT::default();
        _ = GetClientRect(header, &mut hr);
        rc.top += hr.bottom;
    }
    if rc.right <= rc.left || rc.bottom <= rc.top {
        return;
    }
    blit_bgra(cd.nmcd.hdc, rc, 1, 1, &veil(list_ground(lv, dark)));
}

// A list's own background.
unsafe fn list_ground(lv: HWND, dark: bool) -> COLORREF {
    if dark {
        return cref(pal().card);
    }
    match COLORREF(SendMessageW(lv, LVM_GETBKCOLOR, None, None).0 as u32) {
        CLR_NONE => COLORREF(GetSysColor(COLOR_WINDOW)),
        bg => bg,
    }
}

// One premultiplied BGRA pixel of `c` at 40%, rounded so that `c` under it stays exactly `c`.
fn veil(c: COLORREF) -> [u8; 4] {
    const A: u32 = 102;
    let pre = |ch: u32| (((ch & 0xFF) * A + 127) / 255) as u8;
    [pre(c.0 >> 16), pre(c.0 >> 8), pre(c.0), A as u8]
}

// Pairs a pane's new list with its view (on_nav, each folder). Lists gone with an old folder or a closed pane
// go, and their views with them.
pub(crate) unsafe fn keep_view_list(lv: HWND, fv: &IFolderView2) {
    VIEW_LISTS.with_borrow_mut(|v| {
        v.retain(|(h, _)| *h != lv && IsWindow(Some(*h)).as_bool());
        if !lv.0.is_null() {
            v.push((lv, fv.clone()));
        }
    });
}

// A closed pane's list is gone with it: let its view go now, not at thread exit. Released outside the
// borrow, as a view's release may run code that draws a list.
pub(crate) unsafe fn drop_dead_lists() {
    let gone: Vec<(HWND, IFolderView2)> = VIEW_LISTS.with_borrow_mut(|v| {
        let (live, dead) = std::mem::take(v).into_iter().partition(|(h, _)| IsWindow(Some(*h)).as_bool());
        *v = live;
        dead
    });
    drop(gone);
}

fn local_now() -> [u16; 6] {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond]
}

// Whether two local dates (local_date) are the same calendar day; a failed conversion ([0; 6]) is no day at all.
fn same_day(a: [u16; 6], b: [u16; 6]) -> bool {
    a[0] != 0 && a[..3] == b[..3]
}

// The view a list belongs to, cloned out so that no COM call runs inside the borrow.
unsafe fn list_view(lv: HWND) -> Option<IFolderView2> {
    VIEW_LISTS.with_borrow(|v| v.iter().find(|(h, _)| *h == lv).map(|(_, f)| f.clone()))
}

// The indexes of a list's Date modified and Size columns, found by their titles (as put_widths does): None for one
// that isn't shown, no pair at all outside Details. A photo folder's Date is another property (ItemDate) with
// another title.
unsafe fn ink_cols(lv: HWND) -> Option<[Option<i32>; 2]> {
    if SendMessageW(lv, LVM_GETVIEW, None, None).0 as u32 != LV_VIEW_DETAILS {
        return None;
    }
    let cm: IColumnManager = list_view(lv)?.cast().ok()?;
    let titles = list_titles(lv);
    Some([PKEY_DateModified, PKEY_Size].map(|key| {
        let mut ci = CM_COLUMNINFO { cbSize: size_of::<CM_COLUMNINFO>() as u32, dwMask: CM_MASK_NAME.0 as u32, ..Default::default() };
        cm.GetColumnInfo(&key, &mut ci).ok()?;
        let name = String::from_utf16_lossy(&ci.wszName[..ci.wszName.iter().position(|&c| c == 0).unwrap_or(0)]);
        titles.iter().position(|t| !name.is_empty() && *t == name).map(|c| c as i32)
    }))
}

// An unselected row's colours: its name's by kind (kind_ink), the date cell's if the file or folder was modified
// today, and the size cell's if it is a big file (size_ink). None for a selected row (the name being edited is
// selected) or with the setting off. Then whether the row is a ghost, cut or hidden, which takes no kind's colour:
// told for a selected row and with the setting off too. Nothing at all for a drop target, in high contrast, or for a
// row the view can't give (a cut one is still a ghost).
unsafe fn row_ink(cd: &NMLVCUSTOMDRAW) -> (Option<COLORREF>, CellInks, bool) {
    let mut cells: CellInks = [None; 2];
    if HC_ON.load(Ordering::Relaxed) || cd.dwItemType != LVCDI_ITEM {
        return (None, cells, false);
    }
    let lv = cd.nmcd.hdr.hwndFrom;
    let mask = LVIS_SELECTED.0 | LVIS_DROPHILITED.0 | LVIS_CUT.0;
    let st = SendMessageW(lv, LVM_GETITEMSTATE, Some(WPARAM(cd.nmcd.dwItemSpec)), Some(LPARAM(mask as isize))).0 as u32;
    if st & LVIS_DROPHILITED.0 != 0 || cd.nmcd.uItemState.0 & CDIS_DROPHILITED.0 != 0 {
        return (None, cells, false);
    }
    let cut = st & LVIS_CUT.0 != 0;
    let coloured = KIND_ON.load(Ordering::Relaxed) && st & LVIS_SELECTED.0 == 0;
    if cut && !coloured {
        return (None, cells, true); // nothing left to ask the item
    }
    let (Some(fv), Ok(n)) = (list_view(lv), i32::try_from(cd.nmcd.dwItemSpec)) else { return (None, cells, cut) };
    let Ok(it) = fv.GetItem::<IShellItem>(n) else { return (None, cells, cut) };
    let ghost = cut || ghosted(&it);
    if !coloured {
        return (None, cells, ghost);
    }
    if let (Some((_, date, size, today)), Ok(it2)) = (INK_COLS.get().filter(|c| c.0 == lv), it.cast::<IShellItem2>()) {
        let dark = DARK_ON.load(Ordering::Relaxed);
        let new = |_: &i32| it2.GetFileTime(&PKEY_DateModified).is_ok_and(|ft| same_day(local_date(filetime_u64(ft)), today));
        // a folder is asked about only when the size is big: one call less for most rows
        let big = |c: i32| {
            let ink = size_ink(it2.GetUInt64(&PKEY_Size).ok()?, dark)?;
            let attr = it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).ok()?.0;
            (!real_folder(attr)).then_some((c, cref(ink)))
        };
        cells = [date.filter(new).map(|c| (c, cref(KIND_INK[dark as usize][5]))), size.and_then(big)];
    }
    (if ghost { None } else { kind_ink(&it) }, cells, ghost)
}

// Whether the shell shows an item faint: a hidden file or folder.
unsafe fn ghosted(it: &IShellItem) -> bool {
    it.GetAttributes(SFGAO_GHOSTED).is_ok_and(|a| a.0 & SFGAO_GHOSTED.0 != 0)
}

// What a ghost row's name is drawn on: the row's `fill`, about Windows' own grey for a selection without the
// keyboard, else the filter's chip (paint_marks), which may lie under part of a plain row's name.
unsafe fn ghost_ground(cd: &NMLVCUSTOMDRAW, fill: Option<u32>) -> u32 {
    let p = pal();
    match fill {
        Some(tint) => tint,
        None if !unmarked(cd) => grey_tint(),
        None => cur_accent().map_or(p.card, |a| hover_tint(a, p.card, p.text, DARK_ON.load(Ordering::Relaxed))),
    }
}

// A ghost row's name: the secondary text colour, nearer the text only as far as reading at 4.5:1 on `ground` takes.
fn ghost_ink(ground: u32, p: &Palette) -> u32 {
    accent_ink(p.sub, ground, p.text)
}

// A big file's size colour, two of the names' (they read on the list, plain or under the mouse): orange from
// 100 MB, pink from 1 GB; None below.
fn size_ink(bytes: u64, dark: bool) -> Option<u32> {
    let inks = KIND_INK[dark as usize];
    match bytes {
        b if b >= 1 << 30 => Some(inks[2]),
        b if b >= 100 << 20 => Some(inks[4]),
        _ => None,
    }
}

// A file's name colour by its kind (KIND_INK); None for a folder (a .zip is a file here) or an unlisted kind.
// The real name is read, so hidden extensions don't matter.
unsafe fn kind_ink(it: &IShellItem) -> Option<COLORREF> {
    if real_folder(it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).ok()?.0) {
        return None;
    }
    let k = kind_index(&pwstr(it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok()?))?;
    Some(cref(KIND_INK[DARK_ON.load(Ordering::Relaxed) as usize][k]))
}

// A list item's background left to what is drawn under it (custom draw's CLR_NONE).
const CLR_NONE: COLORREF = COLORREF(0xFFFF_FFFF);

// The selection colour and whether the item has the keyboard's focus, if it is a selected file in the list
// that has the keyboard. Not for a drop target's highlight, a name being edited, or high contrast. The colour
// is read without a second borrow of App (the list paints while Grids may hold it): the one last painted
// (paint_accent) when it is held.
unsafe fn list_sel(cd: &NMLVCUSTOMDRAW) -> Option<(u32, bool)> {
    if GetFocus() != cd.nmcd.hdr.hwndFrom {
        return None;
    }
    let focused = sel_state(cd)?;
    Some((cur_accent()?, focused))
}

// A selected row of a Details list without the keyboard: filled grey here (grey_tint), so that a cut name's ground is
// known and the name looks the same when the keyboard moves to another pane.
unsafe fn grey_sel(cd: &NMLVCUSTOMDRAW) -> bool {
    let lv = cd.nmcd.hdr.hwndFrom;
    GetFocus() != lv && MARKS.with_borrow(|v| v.iter().any(|m| m.0 == lv)) && sel_state(cd).is_some()
}

// About Windows' own grey for a selection without the keyboard.
fn grey_tint() -> u32 {
    blend(pal().card, pal().text, 0.2)
}

// Whether a selected row has the focus; None for a row that isn't selected and for those list_sel leaves out.
unsafe fn sel_state(cd: &NMLVCUSTOMDRAW) -> Option<bool> {
    let lv = cd.nmcd.hdr.hwndFrom;
    if HC_ON.load(Ordering::Relaxed) || cd.dwItemType != LVCDI_ITEM || cd.nmcd.uItemState.0 & CDIS_DROPHILITED.0 != 0 {
        return None;
    }
    let mask = LVIS_SELECTED.0 | LVIS_DROPHILITED.0 | LVIS_FOCUSED.0;
    let st = SendMessageW(lv, LVM_GETITEMSTATE, Some(WPARAM(cd.nmcd.dwItemSpec)), Some(LPARAM(mask as isize))).0 as u32;
    if st & LVIS_SELECTED.0 == 0 || st & LVIS_DROPHILITED.0 != 0 {
        return None;
    }
    if st & LVIS_FOCUSED.0 != 0 && SendMessageW(lv, LVM_GETEDITCONTROL, None, None).0 != 0 {
        return None;
    }
    Some(st & LVIS_FOCUSED.0 != 0)
}

// The selection colour on screen, read without a second borrow of App (the list paints while Grids may hold
// it): the one last painted (paint_accent) when it is held.
pub(crate) unsafe fn cur_accent() -> Option<u32> {
    match APP.with(|a| a.try_borrow().ok().map(|a| a.s.accent_now())) {
        Some(c) => {
            set_sel_accent(c);
            Some(c)
        }
        None => sel_accent(),
    }
}

// A selected row's fill in the list that has the keyboard: a shade deeper under the mouse.
fn row_tint(accent: u32, hot: bool, dark: bool) -> u32 {
    let f = if hot { sel_hot_tint } else { sel_tint };
    f(accent, pal().card, pal().text, dark)
}

const LVM_GETHOTITEM: u32 = 0x103D;

// Whether the row being drawn is the list's hot item (under the mouse), in any pane. Asked of the list, not
// the draw state: the item stage clears CDIS_HOT before the cell stages come.
pub(crate) unsafe fn list_hot(cd: &NMLVCUSTOMDRAW) -> bool {
    !HC_ON.load(Ordering::Relaxed)
        && cd.dwItemType == LVCDI_ITEM
        && SendMessageW(cd.nmcd.hdr.hwndFrom, LVM_GETHOTITEM, None, None).0 == cd.nmcd.dwItemSpec as isize
}

// Neither selected (a name being edited is selected) nor a drop target's highlight: a row hover_tint may
// fill. A selection in a list without the keyboard stays grey, under the mouse or not.
unsafe fn unmarked(cd: &NMLVCUSTOMDRAW) -> bool {
    let mask = LVIS_SELECTED.0 | LVIS_DROPHILITED.0;
    cd.nmcd.uItemState.0 & CDIS_DROPHILITED.0 == 0
        && SendMessageW(cd.nmcd.hdr.hwndFrom, LVM_GETITEMSTATE, Some(WPARAM(cd.nmcd.dwItemSpec)), Some(LPARAM(mask as isize))).0 as u32 & mask == 0
}

// The focused selected item's 1px accent outline round its icon and name, over the list's drawing.
unsafe fn sel_outline(cd: &NMLVCUSTOMDRAW, accent: u32, tint: u32) {
    let lv = cd.nmcd.hdr.hwndFrom;
    let mut rc = RECT { left: LVIR_SELECTBOUNDS as i32, ..Default::default() };
    if SendMessageW(lv, LVM_GETITEMRECT, Some(WPARAM(cd.nmcd.dwItemSpec)), Some(LPARAM(&mut rc as *mut _ as isize))).0 == 0 {
        return;
    }
    let dpi = GetDpiForWindow(lv) as i32;
    round_ring(cd.nmcd.hdc, rc, (dpi / 96).max(1), 4 * dpi / 96, accent, pal().card, tint);
}

// Whether the list shows item check boxes.
unsafe fn has_checks(lv: HWND) -> bool {
    SendMessageW(lv, LVM_GETEXTENDEDLISTVIEWSTYLE, None, None).0 as u32 & LVS_EX_AUTOCHECKSELECT != 0
}

// The row whose check box is at a point of a classic list (client coordinates).
unsafe fn check_at(lv: HWND, pt: POINT) -> Option<isize> {
    let mut hit = LVHITTESTINFO { pt, ..Default::default() };
    let n = SendMessageW(lv, LVM_HITTEST, None, Some(LPARAM(&mut hit as *mut _ as isize))).0;
    on_check(n, hit.flags.0).then_some(n)
}

// "Above the list" has the check box's number (8) too, but comes with no item.
fn on_check(item: isize, flags: u32) -> bool {
    item >= 0 && flags & LVHT_ONITEMSTATEICON.0 != 0
}

// Where a click ticks an item, asked of the list: beside the icon halfway down a row, near the top of a big icon.
unsafe fn check_zone(lv: HWND, item: usize) -> Option<RECT> {
    let mut rc = RECT { left: LVIR_BOUNDS as i32, ..Default::default() };
    if SendMessageW(lv, LVM_GETITEMRECT, Some(WPARAM(item)), Some(LPARAM(&mut rc as *mut _ as isize))).0 == 0 {
        return None;
    }
    let s = |v: i32| (v * GetDpiForWindow(lv) as i32 / 96).max(1);
    let on = |x: i32, y: i32| check_at(lv, POINT { x, y }) == Some(item as isize);
    let from = rc.left.max(0);
    let (x, y) = [(rc.top + rc.bottom) / 2, rc.top + s(10)]
        .into_iter()
        .find_map(|y| (from..rc.right.min(from + s(300))).step_by(s(4) as usize).find(|&x| on(x, y)).map(|x| (x, y)))?;
    let reach = |dx: i32, dy: i32| (1..).take_while(|k| on(x + dx * k, y + dy * k)).count() as i32;
    Some(RECT { left: x - reach(-1, 0), top: y - reach(0, -1), right: x + reach(1, 0) + 1, bottom: y + reach(0, 1) + 1 })
}

// The check box of a row filled here: with the row's selected / hot state taken off, the list may leave it out.
// Nothing where the list did draw one.
// shortcut: told by the pixels, so one left out over a big icon's picture stays out; draw it always if the list never does.
unsafe fn draw_check(cd: &NMLVCUSTOMDRAW, ticked: bool) {
    let (lv, dc) = (cd.nmcd.hdr.hwndFrom, cd.nmcd.hdc);
    let Some(zone) = check_zone(lv, cd.nmcd.dwItemSpec) else { return };
    let dark = DARK_ON.load(Ordering::Relaxed);
    let theme = OpenThemeData(Some(lv), if dark { w!("DarkMode_Explorer::Button") } else { w!("Button") });
    if theme.is_invalid() {
        return;
    }
    let state = if ticked { CBS_CHECKEDNORMAL.0 } else { CBS_UNCHECKEDNORMAL.0 };
    if let Ok(sz) = GetThemePartSize(theme, Some(dc), BP_CHECKBOX.0, state, None, TS_DRAW) {
        let (l, t) = ((zone.left + zone.right - sz.cx) / 2, (zone.top + zone.bottom - sz.cy) / 2);
        let b = RECT { left: l, top: t, right: l + sz.cx, bottom: t + sz.cy };
        // a line across and one down through the middle cross any box drawn there; outside the clip there is no colour
        let across = (b.left..b.right).map(|x| (x, (b.top + b.bottom) / 2));
        let down = (b.top..b.bottom).map(|y| ((b.left + b.right) / 2, y));
        let mut seen = across.chain(down).map(|(x, y)| GetPixel(dc, x, y)).filter(|&c| c != CLR_NONE);
        let first = seen.next();
        if seen.all(|c| Some(c) == first) {
            _ = DrawThemeBackground(theme, dc, BP_CHECKBOX.0, state, &b, None);
        }
    }
    _ = CloseThemeData(theme);
}

// The selected item's icon and name (no full-row select, so not the size/date cells), before the list draws
// them, so icons and thumbnails go on top. Round on Windows 11.
unsafe fn paint_sel(cd: &NMLVCUSTOMDRAW, tint: u32) {
    let lv = cd.nmcd.hdr.hwndFrom;
    let mut rc = RECT { left: LVIR_SELECTBOUNDS as i32, ..Default::default() };
    if SendMessageW(lv, LVM_GETITEMRECT, Some(WPARAM(cd.nmcd.dwItemSpec)), Some(LPARAM(&mut rc as *mut _ as isize))).0 == 0 {
        return;
    }
    let radius = 4 * GetDpiForWindow(lv) as i32 / 96;
    round_fill(cd.nmcd.hdc, rc, radius, tint, pal().card);
}

// The words of the name filter on the Details list about to be drawn, for paint_marks, and its names' left margin,
// measured where it isn't known yet. While App or the filters are held the list keeps the words it had, as cur_accent
// keeps its colour.
unsafe fn read_marks(lv: HWND, dc: HDC) {
    let pane = APP.with(|a| a.try_borrow().ok().and_then(|a| a.panes.iter().position(|p| p.as_ref().is_some_and(|p| IsChild(p.hwnd, lv).as_bool()))));
    let words = pane.and_then(|i| FILTERS.try_lock().ok().map(|f| filter_words(&f[i])));
    let details = SendMessageW(lv, LVM_GETVIEW, None, None).0 as u32 == LV_VIEW_DETAILS;
    let seen = MARKS.with_borrow(|v| v.iter().find(|m| m.0 == lv).map(|m| (m.1.clone(), m.2)));
    let drawn = seen.is_some(); // its rows may be on screen already
    let (had, last) = seen.unwrap_or_else(|| (Rc::from([]), None));
    let pad = if details { last.or_else(|| probe_pad(lv, dc)) } else { None };
    if drawn && pad.is_some_and(|p| pad_moved(last, p, GetDpiForWindow(lv) as i32)) {
        _ = InvalidateRect(Some(lv), None, true);
    }
    MARKS.with_borrow_mut(|v| {
        v.retain(|m| m.0 != lv && IsWindow(Some(m.0)).as_bool());
        if details {
            v.push((lv, words.map_or(had, Rc::from), pad));
        }
    });
}

// The names' left margin (name_pad), from the first row in view that shows its whole name.
unsafe fn probe_pad(lv: HWND, dc: HDC) -> Option<i32> {
    let fv = list_view(lv)?;
    let ask = |msg: u32| SendMessageW(lv, msg, None, None).0.max(0) as usize;
    let (top, dpi) = (ask(LVM_GETTOPINDEX), GetDpiForWindow(lv) as i32);
    (top..=top + ask(LVM_GETCOUNTPERPAGE)).find_map(|n| {
        let (label, bounds) = (item_part(lv, n, LVIR_LABEL)?, item_part(lv, n, LVIR_SELECTBOUNDS)?);
        if name_cut(label, bounds.right) {
            return None;
        }
        name_pad(label, bounds.right, name_w(dc, &shown_name(&fv, n)?, list_font(lv)), None, dpi)
    })
}

// A part (LVIR_…) of a list's row; None for a row that isn't there.
pub(crate) unsafe fn item_part(lv: HWND, n: usize, code: u32) -> Option<RECT> {
    let mut rc = RECT { left: code as i32, ..Default::default() };
    (SendMessageW(lv, LVM_GETITEMRECT, Some(WPARAM(n)), Some(LPARAM(&mut rc as *mut _ as isize))).0 != 0).then_some(rc)
}

// A row's name as the list shows it: without its extension where Windows hides those.
unsafe fn shown_name(fv: &IFolderView2, n: usize) -> Option<String> {
    let it = fv.GetItem::<IShellItem>(i32::try_from(n).ok()?).ok()?;
    it.GetDisplayName(SIGDN_NORMALDISPLAY).ok().map(|p| pwstr(p))
}

unsafe fn list_font(lv: HWND) -> HFONT {
    HFONT(SendMessageW(lv, WM_GETFONT, None, None).0 as _)
}

// A name's width as text_flags draws it, however long (text_w stops at 200 characters).
unsafe fn name_w(dc: HDC, s: &str, font: HFONT) -> i32 {
    let mut w: Vec<u16> = s.encode_utf16().collect();
    if w.is_empty() {
        return 0; // see text()
    }
    let old = SelectObject(dc, font.into());
    let mut r = RECT::default();
    DrawTextW(dc, &mut w, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(dc, old);
    r.right
}

// A row whose name its column cuts: what draw_cut needs once the list has drawn the rest of it.
struct CutRow {
    lv: HWND,
    n: usize,
    text: String, // the name cut in its middle
    label: RECT,
    pad: i32,
    ink: COLORREF,
    ground: COLORREF, // what is under the name
    filled: bool,     // the row has a fill of ours
    bk: COLORREF,     // the background its cells came with
}

// Whether the column cuts a name: its selection then reaches the label's right end.
fn name_cut(label: RECT, sel_right: i32) -> bool {
    sel_right >= label.right
}

// The row about to be drawn when its name is too long for the column, the name shortened in its middle as macOS Finder
// does, so that a version, a date or the extension at its end shows. None, the list's own "…" at the end: in high
// contrast, in other views than Details, in a narrow label, and for a row whose ground isn't known (a drop target, the
// name being edited, one the theme fills). `ink`: the name's colour.
unsafe fn cut_row(cd: &NMLVCUSTOMDRAW, fill: Option<u32>, hot: bool, ink: COLORREF) -> Option<CutRow> {
    let (lv, dc, n) = (cd.nmcd.hdr.hwndFrom, cd.nmcd.hdc, cd.nmcd.dwItemSpec);
    if HC_ON.load(Ordering::Relaxed) || cd.dwItemType != LVCDI_ITEM {
        return None;
    }
    let last = MARKS.with_borrow(|v| v.iter().find(|m| m.0 == lv).map(|m| m.2))?;
    let (label, bounds) = (item_part(lv, n, LVIR_LABEL)?, item_part(lv, n, LVIR_SELECTBOUNDS)?);
    let (wide, dpi) = (label.right - label.left, GetDpiForWindow(lv) as i32);
    if !name_cut(label, bounds.right) || wide < 80 * dpi / 96 || (fill.is_none() && (hot || !unmarked(cd))) {
        return None;
    }
    let name = shown_name(&list_view(lv)?, n)?;
    let name = composed(&name).unwrap_or(name); // a Mac's split-up letters aren't cut apart
    let (pad, font) = (name_pad(label, bounds.right, 0, last, dpi)?, list_font(lv));
    let text = mid_cut_part(&name, 2, wide - 2 * pad, &|t: &str| name_w(dc, t, font));
    if text == name {
        return None;
    }
    let ground = fill.map_or_else(|| ground_at(lv, dc, label), cref);
    let ink = if ink.0 >> 24 == 0 { ink } else { COLORREF(GetSysColor(COLOR_WINDOWTEXT)) }; // CLR_DEFAULT
    Some(CutRow { lv, n, text, label, pad, ink, ground, filled: fill.is_some(), bk: cd.clrTextBk })
}

// What is under a plain row's name before it is drawn: read off the picture, as the light theme may tint the sorted
// column; the list's background where nothing of the label is being drawn.
unsafe fn ground_at(lv: HWND, dc: HDC, label: RECT) -> COLORREF {
    let (mut clip, mut seen) = (RECT::default(), RECT::default());
    GetClipBox(dc, &mut clip);
    let c = if IntersectRect(&mut seen, &clip, &label).as_bool() { GetPixel(dc, seen.left, (seen.top + seen.bottom) / 2) } else { CLR_NONE };
    if c == CLR_NONE { list_ground(lv, DARK_ON.load(Ordering::Relaxed)) } else { c }
}

// A cut name over the list's unseen one: the filter's marks as far as their letters are left in it, then the name.
unsafe fn draw_cut(dc: HDC, c: &CutRow) {
    let (font, saved) = (list_font(c.lv), SaveDC(dc));
    let words = MARKS.with_borrow(|v| v.iter().find(|m| m.0 == c.lv).map(|m| m.1.clone()));
    let spans = words.filter(|w| !w.is_empty()).map_or(Vec::new(), |w| filter_spans(&c.text, &w));
    if let Some(accent) = cur_accent().filter(|_| !spans.is_empty()) {
        let dpi = GetDpiForWindow(c.lv) as i32;
        draw_chips(dc, &chips(c.label, c.pad, &c.text, &spans, dpi, |t| name_w(dc, t, font)), c.filled, accent, dpi);
    }
    text_flags(dc, RECT { left: c.label.left + c.pad, ..c.label }, &c.text, font, cref(c.ink.0).0, DT_SINGLELINE | DT_VCENTER);
    _ = RestoreDC(dc, saved);
}

// The letters of a row's name that its pane's filter matched, before the list draws the name over them, so no letter
// moves. Whether any was marked. Not for a cut name (draw_cut).
unsafe fn paint_marks(cd: &NMLVCUSTOMDRAW, filled: bool) -> bool {
    let (lv, dc, n) = (cd.nmcd.hdr.hwndFrom, cd.nmcd.hdc, cd.nmcd.dwItemSpec);
    if HC_ON.load(Ordering::Relaxed) || cd.dwItemType != LVCDI_ITEM {
        return false;
    }
    let Some((words, last)) = MARKS.with_borrow(|v| v.iter().find(|m| m.0 == lv && !m.1.is_empty()).map(|m| (m.1.clone(), m.2))) else { return false };
    // not under a drop target or a name being edited (selected, the keyboard in its box); asked only here, so a list
    // without filter words sends nothing
    if !filled && !unmarked(cd) {
        return false;
    }
    let (Some(accent), Some(fv)) = (cur_accent(), list_view(lv)) else { return false };
    let Some(name) = shown_name(&fv, n) else { return false };
    let spans = filter_spans(&name, &words);
    if spans.is_empty() {
        return false;
    }
    let (Some(label), Some(bounds)) = (item_part(lv, n, LVIR_LABEL), item_part(lv, n, LVIR_SELECTBOUNDS)) else { return false };
    let (font, dpi) = (list_font(lv), GetDpiForWindow(lv) as i32);
    let width = |t: &str| name_w(dc, t, font);
    let Some(pad) = name_pad(label, bounds.right, width(&name), last, dpi) else { return false };
    if !name_cut(label, bounds.right) {
        MARKS.with_borrow_mut(|v| v.iter_mut().filter(|m| m.0 == lv).for_each(|m| m.2 = Some(pad)));
        if pad_moved(last, pad, dpi) {
            _ = InvalidateRect(Some(lv), None, true);
        }
    }
    let chips = chips(label, pad, &name, &spans, dpi, width);
    draw_chips(dc, &chips, filled, accent, dpi);
    !chips.is_empty()
}

// Where the matched letters (`spans`) of a name are in its label, none past where the column cuts it. A pixel wider
// each way: the margin is an estimate.
fn chips(label: RECT, pad: i32, name: &str, spans: &[(usize, usize)], dpi: i32, w: impl Fn(&str) -> i32) -> Vec<RECT> {
    let one = (dpi / 96).max(1);
    let x = |at: usize| (label.left + pad + w(&name[..at])).min(label.right);
    let at = spans.iter().map(|&(a, b)| (x(a), x(b))).filter(|(l, r)| l < r);
    at.map(|(l, r)| RECT { left: (l - one).max(label.left), top: label.top + one, right: (r + one).min(label.right), bottom: label.bottom - one }).collect()
}

// A pale chip with a line in the selection colour under it; the line alone on a row already `filled`.
unsafe fn draw_chips(dc: HDC, chips: &[RECT], filled: bool, accent: u32, dpi: i32) {
    for &chip in chips {
        if !filled {
            fill(dc, chip, hover_tint(accent, pal().card, pal().text, DARK_ON.load(Ordering::Relaxed)));
        }
        fill(dc, RECT { top: chip.bottom - (2 * dpi / 96).max(1), ..chip }, accent);
    }
}

// Where a name `w` wide starts in its label: half of what the selection's right end leaves beside it; None when that
// can't be a margin (over 8 DIP, or less than nothing). A name the column cuts tells nothing: the list's `last` one.
// shortcut: 2 DIP while no row in view shows its whole name (probe_pad), probe further rows if cut names are seen off.
fn name_pad(label: RECT, sel_right: i32, w: i32, last: Option<i32>, dpi: i32) -> Option<i32> {
    if name_cut(label, sel_right) {
        return Some(last.unwrap_or(pad_guess(dpi)));
    }
    let pad = (sel_right - label.left - w).div_euclid(2);
    (0..=8 * dpi / 96).contains(&pad).then_some(pad)
}

fn pad_guess(dpi: i32) -> i32 {
    2 * dpi / 96
}

// Whether a margin measured for the first time isn't the one guessed until then: the cut names already drawn with the
// guess are then drawn once more, in line with the new ones.
fn pad_moved(last: Option<i32>, pad: i32, dpi: i32) -> bool {
    last.is_none() && pad != pad_guess(dpi)
}

// The themed list draws group titles ("Devices and drives" in This PC) in the light theme's navy
// whatever colour it is given, so in dark mode a plain titled group is drawn here like the column
// header: flat background, light title, a thin rule after it, the collapse chevron. Images, "show more"
// or a failed lookup leave the group to the default drawing (false). Clicks, folding and keys stay with
// the list. Only the title is read: asking a shell view's list for a subtitle, task, description or
// footer faults inside comctl32 (6.10.26100), which ends this paint or the app; shell groups have none.
pub(crate) unsafe fn draw_group_header(cd: &NMLVCUSTOMDRAW) -> bool {
    let (dc, lv, id) = (cd.nmcd.hdc, cd.nmcd.hdr.hwndFrom, cd.nmcd.dwItemSpec);
    let mut head = [0u16; 260];
    let mask = [LVGF_HEADER, LVGF_ALIGN, LVGF_STATE, LVGF_TITLEIMAGE, LVGF_EXTENDEDIMAGE];
    let states = LVGS_COLLAPSIBLE.0 | LVGS_COLLAPSED.0 | LVGS_SELECTED.0 | LVGS_FOCUSED.0 | LVGS_SUBSETED.0;
    let mut g = LVGROUP {
        cbSize: size_of::<LVGROUP>() as u32,
        mask: LVGROUP_MASK(mask.iter().fold(0, |m, f| m | f.0)),
        stateMask: LIST_VIEW_GROUP_STATE_FLAGS(states),
        pszHeader: PWSTR(head.as_mut_ptr()),
        cchHeader: head.len() as i32,
        ..Default::default()
    };
    if SendMessageW(lv, LVM_GETGROUPINFO, Some(WPARAM(id)), Some(LPARAM(&mut g as *mut _ as isize))).0 == -1 {
        return false;
    }
    let st = g.state.0;
    let n = head.iter().position(|&c| c == 0).unwrap_or(0);
    if n == 0 || st & LVGS_SUBSETED.0 != 0 {
        return false;
    }
    let images = SendMessageW(lv, LVM_GETIMAGELIST, Some(WPARAM(LVSIL_GROUPHEADER as usize)), None).0 != 0;
    if images && (g.iTitleImage >= 0 || g.iExtendedImage >= 0) {
        return false;
    }
    let mut rc = RECT { top: LVGGR_HEADER as i32, ..Default::default() };
    if SendMessageW(lv, LVM_GETGROUPRECT, Some(WPARAM(id)), Some(LPARAM(&mut rc as *mut _ as isize))).0 == 0 || rc.right <= rc.left || rc.bottom <= rc.top {
        return false;
    }
    let s = |v: i32| v * GetDpiForWindow(lv) as i32 / 96;
    let bg = if st & LVGS_SELECTED.0 != 0 {
        blend(pal().card, pal().text, 0.16)
    } else if cd.nmcd.uItemState.0 & CDIS_HOT.0 != 0 {
        blend(pal().card, pal().text, 0.08)
    } else {
        pal().card
    };
    fill(dc, rc, bg);
    // the list keeps a square collapse button at the right end and hit-tests it there
    let collapsible = st & LVGS_COLLAPSIBLE.0 != 0;
    let bx = if collapsible { rc.bottom - rc.top } else { 0 };
    let r = RECT { left: rc.left + s(8), right: rc.right - bx - s(8), ..rc };
    let align = if g.uAlign.0 & LVGA_HEADER_RIGHT.0 != 0 {
        DT_RIGHT
    } else if g.uAlign.0 & LVGA_HEADER_CENTER.0 != 0 {
        DT_CENTER
    } else {
        DT_LEFT
    };
    // the item count "(3)" is part of the shell's title string, so it is drawn as given
    let font = group_font(lv);
    text(dc, r, &String::from_utf16_lossy(&head[..n]), font, pal().text, align);
    let cy = (rc.top + rc.bottom) / 2;
    if align == DT_LEFT {
        let old = SelectObject(dc, font.into());
        let mut sz = SIZE::default();
        _ = GetTextExtentPoint32W(dc, &head[..n], &mut sz);
        SelectObject(dc, old);
        let x = r.left + sz.cx + s(8);
        if x < r.right {
            fill(dc, RECT { left: x, top: cy, right: r.right, bottom: cy + 1 }, pal().line);
        }
    }
    if collapsible {
        let up = st & LVGS_COLLAPSED.0 == 0; // ∧ while open, ∨ when folded
        let (cx, t, arm) = (rc.right - bx / 2, s(1).max(1), s(4));
        for k in 0..=arm {
            let y = cy - arm / 2 + if up { k } else { arm - k };
            fill(dc, RECT { left: cx - k, top: y, right: cx - k + t, bottom: y + t }, pal().sub);
            fill(dc, RECT { left: cx + k, top: y, right: cx + k + t, bottom: y + t }, pal().sub);
        }
    }
    if cd.nmcd.uItemState.0 & CDIS_FOCUS.0 != 0 || st & LVGS_FOCUSED.0 != 0 {
        frame(dc, rc, 1, pal().sub);
    }
    true
}

// Undocumented but long-stable uxtheme exports (Windows 10 1903+): app-wide dark mode, which is what
// makes menus, scrollbars and the hosted Explorer views follow the theme.
pub(crate) unsafe fn uxtheme(ordinal: usize) -> FARPROC {
    let m = LoadLibraryW(w!("uxtheme.dll")).ok()?;
    GetProcAddress(m, PCSTR(ordinal as *const u8))
}

// Undoes dark_list on a pane's current list: what a list made in the light theme has. Its subclasses
// stay on but check DARK_ON, so they do nothing now (but still paint the selection colour: rows, the name box's outline).
pub(crate) unsafe fn light_list(pane: HWND) {
    let lists = children_of(pane, "SysListView32");
    let (bg, text) = (GetSysColor(COLOR_WINDOW) as isize, GetSysColor(COLOR_WINDOWTEXT) as isize);
    for lv in lists {
        _ = SetWindowTheme(lv, w!("Explorer"), PCWSTR::null());
        SendMessageW(lv, LVM_SETBKCOLOR, None, Some(LPARAM(bg)));
        SendMessageW(lv, LVM_SETTEXTBKCOLOR, None, Some(LPARAM(bg)));
        SendMessageW(lv, LVM_SETTEXTCOLOR, None, Some(LPARAM(text)));
        let header = HWND(SendMessageW(lv, LVM_GETHEADER, None, None).0 as _);
        if !header.0.is_null() {
            _ = SetWindowTheme(header, w!("ItemsView"), PCWSTR::null());
        }
        let tip = HWND(SendMessageW(lv, LVM_GETTOOLTIPS, None, None).0 as _);
        if !tip.0.is_null() {
            _ = SetWindowTheme(tip, PCWSTR::null(), PCWSTR::null());
        }
        _ = InvalidateRect(Some(lv), None, true);
    }
}

// Windows' "app mode" light/dark (Settings > Personalization > Colors); None where it isn't set.
pub(crate) unsafe fn system_dark() -> Option<bool> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let (mut v, mut n) = (0u32, 4u32);
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let r = RegGetValueW(HKEY_CURRENT_USER, key, w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as _), Some(&mut n));
    r.is_ok().then_some(v == 0)
}

// Switches the theme in place: panes keep their views, so history, filter, selection, scroll and a
// half-typed address all stay. A view still navigating gets the theme from on_nav when it lands.
// Windows 11's newer list (DirectUIHWND, see in_view_list) takes light or dark only when it is made and
// can't be recoloured in place, so there the panes are made again on their folders, as at start-up.
// High contrast shows light lists whatever the saved theme, so only a change of what is shown (dark or not)
// needs that rebuild; a contrast theme switching on or off over the light theme is recoloured in place.
pub(crate) unsafe fn retheme() {
    let (panes, dark) = app(|a| (a.panes.iter().flatten().map(|p| p.hwnd).collect::<Vec<_>>(), a.s.dark));
    let shown_changed = DARK_ON.load(Ordering::Relaxed) != shown_dark(dark);
    if shown_changed && (0..MAXP).any(|i| unsafe { dui_list(i) }) {
        apply_theme();
    } else {
        theme_chrome();
        for p in panes {
            if DARK_ON.load(Ordering::Relaxed) {
                dark_list(p);
            } else {
                light_list(p);
            }
        }
        redraw_all();
    }
    redraw_popups();
}

// Open popups are owned, not children: repainted as they are, their corners and edge colour (popup_chrome)
// set again for the new theme or contrast; the tour's speech bubble keeps its own shape.
pub(crate) unsafe fn redraw_popups() {
    let popups = app(|a| [a.fav_popup, a.load, a.grid, a.keys_popup, a.peek, a.matcher.as_ref().map_or(HWND::default(), |m| m.h)]);
    let others = [ev_hwnd(), usage_hwnd(), switcher_hwnd(), grep_hwnd(), subfolder_hwnd(), quickfind_hwnd()];
    for h in popups.into_iter().chain(others).filter(|h| IsWindow(Some(*h)).as_bool()) {
        popup_chrome(h);
        _ = RedrawWindow(Some(h), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
    }
    let tour = tour_hwnd();
    if IsWindow(Some(tour)).as_bool() {
        _ = RedrawWindow(Some(tour), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
    }
}

// Dark is shown only when saved and no contrast theme is on.
pub(crate) fn shown_dark(saved: bool) -> bool {
    saved && !HC_ON.load(Ordering::Relaxed)
}

// Following Windows: switch if its setting differs from Grids' (the setting broadcast comes in bursts).
// High contrast switching on or off, or another contrast theme, recolours too; turning it off brings the
// saved theme back (and Windows light/dark, when followed).
pub(crate) unsafe fn theme_sync() {
    let was_round = rounded();
    let hc = refresh_hc();
    let sys_accent = refresh_sys_accent(); // Windows' accent colour, followed or not (picked from the menu later)
    let (follow, cur, main, accent_sys) = app(|a| (a.s.follow, a.s.dark, a.main, a.s.accent_sys));
    let target = theme_target(follow, system_dark(), cur);
    if let Some(d) = target {
        app(|a| a.s.dark = d);
    }
    if hc {
        if let Ok(b) = GetDlgItem(Some(main), ID_TB_THEME) {
            tip_text(b, theme_tip(), TTM_UPDATETIPTEXTW);
        }
    }
    if hc || target.is_some() {
        retheme(); // the accent with it
    } else if sys_accent && accent_sys && !HC_ON.load(Ordering::Relaxed) {
        repaint_accent();
    }
    // high contrast on or off squared or rounded the plates: the lists and the tree move to their new foot (as
    // apply_font does: a pane whose size stayed gets no WM_SIZE)
    if rounded() != was_round {
        relayout();
        for p in app(|a| a.panes.iter().flatten().map(|p| p.hwnd).collect::<Vec<_>>()) {
            layout_pane(p);
        }
        redraw_all();
    }
}

// The theme button's tooltip; under high contrast it says the button only changes the saved theme.
pub(crate) fn theme_tip() -> &'static str {
    match HC_ON.load(Ordering::Relaxed) {
        true => tr(
            "Light / dark theme (High contrast is on — Windows colours are used)",
            "라이트 / 다크 테마 (고대비 테마 사용 중 — Windows 색을 씁니다)",
        ),
        false => tr("Light / dark theme", "라이트 / 다크 테마"),
    }
}

// Title bar colour: the ground colour, so title bar and toolbar read as one surface; under high contrast
// Windows' own (DWMWA_COLOR_DEFAULT).
pub(crate) unsafe fn set_caption(h: HWND) {
    let caption = if HC_ON.load(Ordering::Relaxed) { COLORREF(0xFFFF_FFFF) } else { cref(pal().bg) };
    _ = DwmSetWindowAttribute(h, DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4);
}

// ---------- a cross-fade over a theme or language switch ----------
// Like macOS's and Android's whole-screen cross-fade when dark mode changes: apply_theme rebuilds every pane (Windows
// 11's newer list takes its colours only when made, and a new language needs new tooltips), so the panes would blink
// empty and their lists pop in one by one. Instead a photo of the window as it was is laid over it (no clicks, no
// focus, as the ring), held while the panes are made again, then faded out onto the new theme. Only while Grids is
// in front, shown and not minimised (the screen there is Grids'), with Windows' animation effects on, and never at
// start; otherwise as before. Timed by the clock: making the panes holds the message loop, so ticks come late.

#[derive(Clone, Copy)]
struct Fade {
    t0: Instant,            // the photo went up
    built: Option<Instant>, // apply_theme finished then: the hold counts from here
    lift: Option<u64>,      // ms after t0 the fade-out began
    at: RECT,               // main's window rect then: moved, resized or a new DPI takes the photo off at once
    bmp: HBITMAP,
}

thread_local! {
    static FADE: Cell<Option<Fade>> = const { Cell::new(None) };
    static FADE_WND: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
}

const FADE_TIMER: usize = 1;
const FADE_TICK_MS: u32 = 16;
const FADE_HOLD_MIN: u64 = 120; // after apply_theme, at least this long before the fade-out
const FADE_HOLD_MAX: u64 = 1200; // and no longer than this, panes ready or not
const FADE_OUT: u64 = 200;
const FADE_MAX: u64 = 2000; // from the photo going up: gone by then whatever happens

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum FadePhase {
    Hold,
    Lift,
    Done,
}

/// Whether a theme or language switch is covered by the photo: animations on, Grids in front, and panes already
/// there (the first apply_theme at start makes them, with nothing on screen to keep).
pub(crate) fn fade_wanted(animate: bool, front: bool, had: bool) -> bool {
    animate && front && had
}

/// What the photo does `ms` after it went up, `built_ms` after apply_theme finished (None: not yet), with every
/// shown pane's list made and nothing loading (`ready`) or not.
pub(crate) fn fade_phase(ms: u64, built_ms: Option<u64>, ready: bool) -> FadePhase {
    match built_ms {
        _ if ms >= FADE_MAX => FadePhase::Done,
        Some(b) if b >= FADE_HOLD_MAX || (b >= FADE_HOLD_MIN && ready) => FadePhase::Lift,
        _ => FadePhase::Hold,
    }
}

/// The photo's opacity `ms` after it went up, the fade-out having begun at `lift` ms (None: still held); None once
/// it is gone. Fast first, slow at the end, from 255 to 0 in FADE_OUT ms.
pub(crate) fn fade_alpha(ms: u64, lift: Option<u64>) -> Option<u8> {
    if ms >= FADE_MAX {
        return None;
    }
    let Some(l) = lift else { return Some(255) };
    let left = 1.0 - ms.saturating_sub(l) as f64 / FADE_OUT as f64;
    (left > 0.0).then(|| (255.0 * left * left).round() as u8)
}

// Called first thing in apply_theme and set_language, before anything on screen changes. With the photo already up
// (a setting burst, set_language's own apply_theme) it stays and the hold counts again; a fade-out under way goes on
// (the old screen springing back would be the flash this is here to stop).
pub(crate) unsafe fn fade_begin() {
    use windows::Win32::Graphics::Dwm::{DwmFlush, DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
    if let Some(mut f) = FADE.get() {
        if f.lift.is_none() {
            f.built = None;
            FADE.set(Some(f));
        }
        return;
    }
    let (main, had, hidden) = app(|a| (a.main, a.panes.iter().any(Option::is_some), a.no_capture));
    let front = GetForegroundWindow() == main && IsWindowVisible(main).as_bool() && !IsIconic(main).as_bool();
    // hidden from captures: the photo could be of the windows behind Grids
    if hidden || !fade_wanted(load_animate(), front, had) {
        return;
    }
    let mut at = RECT::default();
    if GetWindowRect(main, &mut at).is_err() {
        return;
    }
    // what shows of the window, title bar included, without the invisible resize borders round it
    let mut r = at;
    _ = DwmGetWindowAttribute(main, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut RECT as _, size_of::<RECT>() as u32);
    let (cw, ch) = (r.right - r.left, r.bottom - r.top);
    let w = fade_wnd(main);
    if cw <= 0 || ch <= 0 || w.is_invalid() {
        return;
    }
    let screen = GetDC(None);
    let dc = CreateCompatibleDC(Some(screen));
    let bmp = CreateCompatibleBitmap(screen, cw, ch);
    let old = SelectObject(dc, bmp.into());
    let ok = !bmp.is_invalid() && BitBlt(dc, 0, 0, cw, ch, Some(screen), r.left, r.top, SRCCOPY).is_ok();
    SelectObject(dc, old);
    _ = DeleteDC(dc);
    ReleaseDC(None, screen);
    if !ok {
        _ = DeleteObject(bmp.into());
        return;
    }
    FADE.set(Some(Fade { t0: Instant::now(), built: None, lift: None, at, bmp }));
    // placed and painted while see-through, then made opaque (as the ring: no background brush to show first),
    // above the ring and any other popup of main's; on screen before the first pane goes
    _ = SetLayeredWindowAttributes(w, COLORREF(0), 0, LWA_ALPHA);
    _ = SetWindowPos(w, Some(HWND_TOP), r.left, r.top, cw, ch, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    _ = InvalidateRect(Some(w), None, false);
    _ = UpdateWindow(w);
    _ = SetLayeredWindowAttributes(w, COLORREF(0), 255, LWA_ALPHA);
    _ = DwmFlush();
    SetTimer(Some(w), FADE_TIMER, FADE_TICK_MS, None);
}

// apply_theme is done: the hold counts from now (not from the photo, as making the panes may take a while).
unsafe fn fade_built() {
    if let Some(mut f) = FADE.get().filter(|f| f.built.is_none() && f.lift.is_none()) {
        f.built = Some(Instant::now());
        FADE.set(Some(f));
    }
}

// The see-through popup, made the first time it is wanted (main owns it: it goes with main).
unsafe fn fade_wnd(main: HWND) -> HWND {
    let w = FADE_WND.get();
    if !w.is_invalid() && IsWindow(Some(w)).as_bool() {
        return w;
    }
    let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let w = CreateWindowExW(ex, w!("GridsFade"), w!(""), WS_POPUP, 0, 0, 0, 0, Some(main), None, None, None).unwrap_or_default();
    FADE_WND.set(w);
    w
}

// The photo goes, and its bitmap (some 30 MB on a 4K window) with it.
pub(crate) unsafe fn fade_off() {
    let Some(f) = FADE.take() else { return };
    let w = FADE_WND.get();
    _ = KillTimer(Some(w), FADE_TIMER);
    _ = SetLayeredWindowAttributes(w, COLORREF(0), 0, LWA_ALPHA);
    _ = ShowWindow(w, SW_HIDE);
    _ = DeleteObject(f.bmp.into());
}

// Every shown pane has its Explorer list and none is still opening its folder.
unsafe fn panes_ready() -> bool {
    let panes: Vec<(usize, HWND, bool)> = app(|a| a.panes.iter().enumerate().filter_map(|(i, p)| p.as_ref().map(|p| (i, p.hwnd, p.loading.is_some()))).collect());
    panes.into_iter().filter(|&(_, h, _)| IsWindowVisible(h).as_bool()).all(|(i, _, loading)| {
        let view = view_of::<IShellView>(i).and_then(|v| v.GetWindow().ok());
        !loading && view.is_some_and(|v| [w!("DirectUIHWND"), w!("SysListView32")].into_iter().any(|c| FindWindowExW(Some(v), None, c, PCWSTR::null()).is_ok()))
    })
}

// Each tick: held until the panes are ready, then faded out; gone at once when main moved, resized, took a new DPI,
// was minimised or hid to the tray (the photo would no longer be where the window is).
unsafe fn fade_tick(w: HWND) {
    let Some(mut f) = FADE.get() else {
        _ = KillTimer(Some(w), FADE_TIMER);
        return;
    };
    let main = app(|a| a.main);
    let mut r = RECT::default();
    let same = IsWindowVisible(main).as_bool() && !IsIconic(main).as_bool() && GetWindowRect(main, &mut r).is_ok() && r == f.at;
    let ms = f.t0.elapsed().as_millis() as u64;
    if f.lift.is_none() {
        let built = f.built.map(|b| b.elapsed().as_millis() as u64);
        // the panes are asked only once the shortest hold is over
        let ready = built.is_some_and(|b| b >= FADE_HOLD_MIN) && panes_ready();
        if fade_phase(ms, built, ready) == FadePhase::Lift {
            f.lift = Some(ms);
        }
    }
    // past FADE_MAX (fade_phase's Done) fade_alpha is None too
    match fade_alpha(ms, f.lift).filter(|_| same) {
        Some(alpha) => {
            FADE.set(Some(f));
            _ = SetLayeredWindowAttributes(w, COLORREF(0), alpha, LWA_ALPHA);
        }
        None => fade_off(),
    }
}

pub(crate) extern "system" fn fade_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER if wp.0 == FADE_TIMER => fade_tick(h),
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                if let Some(f) = FADE.get() {
                    let mut rc = RECT::default();
                    _ = GetClientRect(h, &mut rc);
                    let src = CreateCompatibleDC(Some(dc));
                    let old = SelectObject(src, f.bmp.into());
                    _ = BitBlt(dc, 0, 0, rc.right, rc.bottom, Some(src), 0, 0, SRCCOPY);
                    SelectObject(src, old);
                    _ = DeleteDC(src);
                }
                _ = EndPaint(h, &ps);
            }
            // main minimised and back: an owned popup comes back with it; the photo is not to (fade_tick took it off)
            WM_SHOWWINDOW if lp.0 != 0 => {}
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

// Applies the current theme everywhere; panes are rebuilt so their Explorer views pick it up.
pub(crate) unsafe fn apply_theme() {
    fade_begin(); // before theme_chrome recolours the title bar and tree: the photo is all of the old theme
    theme_chrome();
    // every pane at once on a real theme switch (filling panes in turn would read as flicker); at start, when this
    // makes the first panes, the active one first like any other start
    let had = app(|a| a.panes.iter().any(Option::is_some));
    let marks: Vec<_> = app(|a| a.panes.iter().map(|p| p.as_ref().and_then(|p| p.unplugged.clone())).collect());
    for i in 0..MAXP {
        destroy_pane(i);
    }
    app(|a| a.fill_now = had);
    relayout();
    app(|a| {
        a.fill_now = false;
        // a pane waiting on This PC for its drive or share goes on waiting
        for (i, m) in marks.into_iter().enumerate() {
            if let (Some(p), Some((folder, _)), true) = (a.panes[i].as_mut(), m, a.s.paths[i] == THIS_PC) {
                p.unplugged = Some((folder, p.moving.is_none()));
            }
        }
    });
    redraw_all();
    fade_built();
}

// Everything but the panes' Explorer lists: tooltips, app mode (menus, scrollbars), title bar, tree, accent.
pub(crate) unsafe fn theme_chrome() {
    let (main, dark, tree, accent, tip, kbd_tip) = app(|a| (a.main, shown_dark(a.s.dark), a.tree_hwnd, a.s.accent_now(), a.tip, a.kbd_tip));
    // tooltips: dark on dark, back to the default on light (these windows outlive the theme switch)
    let tip_theme = |t: HWND| {
        if !t.0.is_null() {
            _ = SetWindowTheme(t, if dark { w!("DarkMode_Explorer") } else { PCWSTR::null() }, PCWSTR::null());
        }
    };
    tip_theme(tip);
    tip_theme(kbd_tip);
    DARK_ON.store(dark, Ordering::Relaxed);
    if let Some(f) = uxtheme(135) {
        let set_preferred_app_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
        // ForceDark / ForceLight; Default under high contrast, so menus and scrollbars take its colours
        set_preferred_app_mode(if HC_ON.load(Ordering::Relaxed) { 0 } else if dark { 2 } else { 3 });
    }
    if let Some(f) = uxtheme(136) {
        let flush_menu_themes: unsafe extern "system" fn() = std::mem::transmute(f);
        flush_menu_themes();
    }
    let on = BOOL::from(dark);
    _ = DwmSetWindowAttribute(main, DWMWINDOWATTRIBUTE(20), &on as *const _ as _, 4); // immersive dark title bar
    set_caption(main);
    if let Ok(tv) = FindWindowExW(Some(tree), None, w!("SysTreeView32"), PCWSTR::null()) {
        _ = SetWindowTheme(tv, if dark { w!("DarkMode_Explorer") } else { w!("Explorer") }, PCWSTR::null());
        let colour = |c: u32| LPARAM(if dark { cref(c).0 as isize } else { -1 }); // -1: system default
        SendMessageW(tv, TVM_SETBKCOLOR, None, Some(colour(pal().card)));
        SendMessageW(tv, TVM_SETTEXTCOLOR, None, Some(colour(pal().text)));
        tip_theme(HWND(SendMessageW(tv, TVM_GETTOOLTIPS, None, None).0 as _));
        _ = SetWindowSubclass(tv, Some(tree_name_proc), 1, 0);
    }
    paint_accent(accent);
    rename_theme();
}

pub(crate) unsafe fn pick_accent() {
    let (main, cur) = app(|a| (a.main, a.s.accent_saved()));
    let mut custom = [COLORREF(0xFFFFFF); 16];
    let mut cc = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: main,
        rgbResult: cref(cur),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_RGBINIT | CC_FULLOPEN,
        ..Default::default()
    };
    if ChooseColorW(&mut cc).as_bool() {
        set_accent(cref(cc.rgbResult.0).0); // COLORREF is BGR; cref swaps back
    }
}

// Bumped on every navigation event and pane teardown, so a click pair spanning a folder change is dropped.
pub(crate) static NAV_GEN: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn gen() -> usize {
    NAV_GEN.load(Ordering::SeqCst)
}

// The same per pane slot, for the double-click pair: another pane opening a folder between the two presses
// (several panes loading one after another) leaves this pane's pair alone.
pub(crate) static PANE_GEN: [AtomicUsize; MAXP] = [const { AtomicUsize::new(0) }; MAXP];

pub(crate) fn bump_pane(i: usize) {
    if let Some(g) = PANE_GEN.get(i) {
        g.fetch_add(1, Ordering::SeqCst);
    }
}

pub(crate) fn pane_gen(i: usize) -> usize {
    PANE_GEN.get(i).map_or(0, |g| g.load(Ordering::SeqCst))
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Click {
    pub(crate) win: isize,
    pub(crate) gen: usize,
    pub(crate) time: u32,
    pub(crate) x: i32,
    pub(crate) y: i32,
}

thread_local! {
    pub(crate) static LAST_CLICK: Cell<Option<Click>> = const { Cell::new(None) };
}

// Windows 11's list (DirectUIHWND) has no CS_DBLCLKS, so a double-click is two background presses in a row,
// within the system's double-click time and box. The pair is consumed: a third click doesn't go up again.
pub(crate) fn next_click(prev: Option<Click>, now: Click, bg: bool, ms: u32, cx: i32, cy: i32) -> (Option<Click>, bool) {
    if !bg {
        return (None, false);
    }
    match prev {
        Some(p)
            if p.win == now.win
                && p.gen == now.gen
                && now.time.wrapping_sub(p.time) <= ms
                && in_dbl_box(p.x, p.y, now.x, now.y, cx, cy) =>
        {
            (None, true)
        }
        _ => (Some(now), false),
    }
}

// Within Windows' double-click rectangle (cx × cy, SM_CXDOUBLECLK / SM_CYDOUBLECLK) centred on (x0, y0).
pub(crate) fn in_dbl_box(x0: i32, y0: i32, x: i32, y: i32, cx: i32, cy: i32) -> bool {
    (x - x0).abs() <= cx / 2 && (y - y0).abs() <= cy / 2
}

// Roles that are never empty space: group box, column header, separator, push / check / split / collapse buttons,
// scroll bar. Anything else counts (the list, a row's date and size cells, whatever Windows 11 calls the space
// under the rows): confirm() tells empty space from an item after the press, as a press on a name selects it.
// The column header bar is a list too, a strip along the top: its gaps and the dividers between columns
// (double-click: fit the width) report it, so a list that is a strip (`h` its height, 0 when unknown; `list_h`
// the window's) is no background.
const NOT_BG: [u32; 8] = [20, 25, 21, 43, 44, 62, 64, 3];

pub(crate) fn bg_role(role: u32, h: i32, list_h: i32) -> bool {
    !NOT_BG.contains(&role) && !(role == ROLE_SYSTEM_LIST && h > 0 && h * 2 <= list_h)
}

// The generation is read before the probe and again after it: a navigation during the probe voids it.
pub(crate) fn bg_probe(gen: impl Fn() -> usize, probe: impl FnOnce() -> bool) -> (usize, bool) {
    let g0 = gen();
    let b = probe();
    (g0, b && gen() == g0)
}

// Once the button is let go: the pressed list is still the view's, nothing selected, and no navigation since the
// press. The generation is read last, after the queries that could run navigation callbacks.
pub(crate) fn confirm(cand: (usize, isize), query: impl FnOnce() -> (Option<isize>, Option<u32>), gen: impl Fn() -> usize) -> bool {
    let (view, sel) = query();
    view == Some(cand.1) && sel == Some(0) && gen() == cand.0
}

// Whether the press was on empty space, asked once the pair is complete and the button let go. Same-thread window,
// so WM_GETOBJECT runs inline; call outside app(). No answer from accessibility counts as background: confirm()
// (nothing selected) is asked too.
pub(crate) unsafe fn on_background(i: usize, m: &MSG) -> bool {
    // two quick clicks on an item's check box leave nothing selected, as on empty space
    if view_of::<IFolderView2>(i).is_some_and(|fv| view_list(&fv) == m.hwnd) {
        let mut pt = m.pt;
        _ = ScreenToClient(m.hwnd, &mut pt);
        if check_at(m.hwnd, pt).is_some() {
            return false;
        }
    }
    let mut win = RECT::default();
    _ = GetWindowRect(m.hwnd, &mut win);
    // Details: the column headers are drawn in this same window, along its top (sort, fit a column on a divider)
    let details = view_of::<IFolderView2>(i).and_then(|fv| fv.GetCurrentViewMode().ok()).is_some_and(|v| v == FVM_DETAILS.0 as u32);
    if details && m.pt.y < win.top + 32 * GetDpiForWindow(m.hwnd).max(96) as i32 / 96 {
        return false;
    }
    let mut acc: Option<IAccessible> = None;
    let mut child = VARIANT::default();
    if AccessibleObjectFromPoint(m.pt, &mut acc, &mut child).is_err() {
        return true;
    }
    let role = acc.and_then(|a| {
        let (mut l, mut t, mut w, mut h) = (0, 0, 0, 0);
        // only a strip at the window's top with the press inside it has its height looked at
        let strip = a.accLocation(&mut l, &mut t, &mut w, &mut h, &child).is_ok() && t - win.top < h && (t..t + h).contains(&m.pt.y);
        Some((a.get_accRole(&child).ok()?, if strip { h } else { 0 }))
    });
    let bg = role.is_none_or(|(mut role, h)| {
        let r = &role.Anonymous.Anonymous;
        let bg = r.vt != VT_I4 || bg_role(r.Anonymous.lVal as u32, h, win.bottom - win.top);
        _ = VariantClear(&mut role);
        bg
    });
    _ = VariantClear(&mut child);
    bg
}

// A double-click pair seen by press_hook, waiting for the button to be let go (dblup_tick).
#[derive(Clone, Copy)]
pub(crate) struct DblWait {
    i: usize,
    click: Click, // the second press
    at: Instant,
}

thread_local! {
    static DBL_WAIT: Cell<Option<DblWait>> = const { Cell::new(None) };
}

// Held longer than this after the second press (a drag, a held button): no going up.
pub(crate) const DBL_HOLD_MAX: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum DblStep {
    Wait,  // the button is still down: look again on the next tick
    Drop,  // the pane moved since the press (a folder opened, the pane closed or swapped), or held too long
    Judge, // let go, nothing moved: is it empty space?
}

// Each TIMER_DBLUP tick, before anything is asked of the list.
pub(crate) fn dbl_step(gen0: usize, gen_now: usize, held: bool, waited: Duration) -> DblStep {
    if gen_now != gen0 || (held && waited >= DBL_HOLD_MAX) {
        DblStep::Drop
    } else if held {
        DblStep::Wait
    } else {
        DblStep::Judge
    }
}

// The UI thread's WH_GETMESSAGE hook. The shell's list takes presses in loops of its own (marquee, capture, COM
// calls, accessibility queries) that never come back to the main loop between two quick clicks; every message
// taken off this thread's queue, by any loop, passes here. For the pair only left presses are looked at, without COM,
// MSAA or a second borrow of the app: it is told from where and when the presses were, the rest once let go.
pub(crate) unsafe extern "system" fn press_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && wp.0 == PM_REMOVE.0 as usize && lp.0 != 0 {
        note_drag(&*(lp.0 as *const MSG));
        note_press(&*(lp.0 as *const MSG));
    }
    CallNextHookEx(None, code, wp, lp)
}

// A left press in a pane's list or the folder tree, and when it was let go: what the shell says was moved out of
// that folder right after is this drag's (shell_change → moved_tick).
struct Drag {
    from: Option<String>, // the pane's folder; None: the folder tree
    x: i32,
    y: i32,
    up: Option<Instant>, // let go, away from the press and over Grids
}

thread_local! {
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };
}

// Any other press or key ends it, so Ctrl+V, Ctrl+Z and the ⇄ menu's moves are never taken for a drag's. No COM or disk.
unsafe fn note_drag(m: &MSG) {
    match m.message {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => DRAG.set(drag_start(m)),
        WM_RBUTTONDOWN => DRAG.set(None),
        WM_KEYDOWN | WM_SYSKEYDOWN if !matches!(VIRTUAL_KEY(m.wParam.0 as u16), VK_CONTROL | VK_SHIFT | VK_MENU) => DRAG.set(None),
        WM_LBUTTONUP => {
            let Some(d) = DRAG.take() else { return };
            // already let go: a caption drag or resize ending, which must not restart the 10 seconds
            if d.up.is_some() {
                return DRAG.set(Some(d));
            }
            // by the pointer, not m.hwnd: OLE's own window has the mouse during a drag
            let (cx, cy) = (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG));
            let mut pid = 0;
            GetWindowThreadProcessId(WindowFromPoint(m.pt), Some(&mut pid));
            // dropped on another program, the move is that program's: Ctrl+Z here would undo something else
            if !is_click((d.x, d.y), (m.pt.x, m.pt.y), cx, cy) && pid == windows::Win32::System::Threading::GetCurrentProcessId() {
                DRAG.set(Some(Drag { up: Some(Instant::now()), ..d }));
            }
        }
        _ => {}
    }
}

unsafe fn drag_start(m: &MSG) -> Option<Drag> {
    let from = APP.try_with(|a| {
        let a = a.try_borrow().ok()?;
        if a.tree_hwnd == m.hwnd || IsChild(a.tree_hwnd, m.hwnd).as_bool() {
            return Some(None);
        }
        let i = a.panes.iter().position(|p| p.as_ref().is_some_and(|p| p.hwnd == m.hwnd || IsChild(p.hwnd, m.hwnd).as_bool()))?;
        // no indexing: a panic in this hook aborts the process
        let from = a.s.paths.get(i)?;
        list_class(m.hwnd).then(|| Some(from.clone()))
    });
    Some(Drag { from: from.ok().flatten()?, x: m.pt.x, y: m.pt.y, up: None })
}

// Let go within SM_CXDRAG / SM_CYDRAG (either side) of the press: no drag.
fn is_click(down: (i32, i32), up: (i32, i32), cx: i32, cy: i32) -> bool {
    (up.0 - down.0).abs() <= cx && (up.1 - down.1).abs() <= cy
}

// `up`: how long ago the button was let go, None while it is held.
fn drag_fresh(up: Option<Duration>) -> bool {
    up.is_some_and(|t| t <= Duration::from_secs(10))
}

// Where the drag that has just ended began: Some(None) is the folder tree. None: no drag, or too long ago.
pub(crate) fn dragged_from() -> Option<Option<String>> {
    let d = DRAG.take()?;
    let from = drag_fresh(d.up.map(|t| t.elapsed())).then(|| d.from.clone());
    DRAG.set(Some(d));
    from
}

unsafe fn note_press(m: &MSG) {
    if !matches!(m.message, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
        return;
    }
    // the app is borrowed when a loop runs inside app(): this press is left alone
    let seen = APP.try_with(|a| {
        let a = a.try_borrow().ok()?;
        if !a.s.dblup {
            return None;
        }
        let i = a.panes.iter().position(|p| p.as_ref().is_some_and(|p| p.hwnd == m.hwnd || IsChild(p.hwnd, m.hwnd).as_bool()))?;
        Some((a.main, i))
    });
    let Some((main, i)) = seen.ok().flatten() else {
        return;
    };
    // in the file list (which view it belongs to is asked once let go), no Ctrl / Shift
    let plain = list_class(m.hwnd) && m.wParam.0 & (MK_CONTROL.0 | MK_SHIFT.0) as usize == 0;
    let click = Click { win: m.hwnd.0 as isize, gen: pane_gen(i), time: m.time, x: m.pt.x, y: m.pt.y };
    let (cx, cy) = (GetSystemMetrics(SM_CXDOUBLECLK), GetSystemMetrics(SM_CYDOUBLECLK));
    let (next, up) = next_click(LAST_CLICK.get(), click, plain, GetDoubleClickTime(), cx, cy);
    LAST_CLICK.set(next);
    if up {
        DBL_WAIT.set(Some(DblWait { i, click, at: Instant::now() }));
        _ = PostMessageW(Some(main), WM_DBL_PRESS, WPARAM(0), LPARAM(0));
    }
}

// WM_DBL_PRESS: the pair is judged from a timer, which comes only once no input is waiting, so the press (and
// usually its release) is handled by the list first.
pub(crate) unsafe fn dbl_press(main: HWND) {
    SetTimer(Some(main), TIMER_DBLUP, USER_TIMER_MINIMUM, None);
}

// TIMER_DBLUP: once the button is up, a pair on empty space (the pressed list still the view's, nothing selected,
// not a column header, button or scroll bar, the pane not moved) goes up a folder. A name's double-click leaves
// it selected or opens it (a new generation), so it never counts.
pub(crate) unsafe fn dblup_tick(main: HWND) {
    let Some(w) = DBL_WAIT.get() else {
        _ = KillTimer(Some(main), TIMER_DBLUP);
        return;
    };
    let step = dbl_step(w.click.gen, pane_gen(w.i), GetKeyState(VK_LBUTTON.0 as i32) < 0, w.at.elapsed());
    if step == DblStep::Wait {
        return;
    }
    _ = KillTimer(Some(main), TIMER_DBLUP);
    DBL_WAIT.set(None);
    if step == DblStep::Drop {
        LAST_CLICK.set(None); // nor half a pair made before the move
        return;
    }
    if !app(|a| a.s.dblup) {
        return;
    }
    // let go away from the press (the second press dragged a marquee over nothing): not a double-click
    let mut at = POINT::default();
    let (cx, cy) = (GetSystemMetrics(SM_CXDOUBLECLK), GetSystemMetrics(SM_CYDOUBLECLK));
    if GetCursorPos(&mut at).is_err() || !in_dbl_box(w.click.x, w.click.y, at.x, at.y, cx, cy) {
        LAST_CLICK.set(None);
        return;
    }
    let (i, list) = (w.i, HWND(w.click.win as _));
    let query = || {
        let view = view_of::<IShellView>(i).and_then(|v| v.GetWindow().ok());
        let ours = view.is_some_and(|v| in_view_list(v, list)).then_some(w.click.win);
        let sel = view_of::<IFolderView2>(i).and_then(|fv| fv.ItemCount(SVGIO_SELECTION).ok()).map(|n| n as u32);
        (ours, sel)
    };
    if !confirm((w.click.gen, w.click.win), query, || pane_gen(i)) {
        return;
    }
    let m = MSG { hwnd: list, pt: POINT { x: w.click.x, y: w.click.y }, ..Default::default() };
    let (g, bg) = bg_probe(|| pane_gen(i), || on_background(i, &m));
    if bg && g == w.click.gen {
        browse(i, SBSP_PARENT);
    }
}

// What a screen reader hears on moving to a pane or tab by key, as Windows Terminal / VS Code read "tab 2 of 3":
// "Pane 3 of 4 · Documents · tab 2 of 3". i and tab_k count from 0. No folder yet: no folder part; tabs off or
// only one: no tab part.
pub(crate) fn pane_speech(ko: bool, i: usize, panes: usize, folder: &str, tab_k: usize, tab_n: usize, tabs_on: bool) -> String {
    let pick = |en: &str, k: &str| if ko { k } else { en }.to_string();
    let mut s = pick("Pane {n} of {all}", "패널 {n}/{all}").replace("{n}", &(i + 1).to_string()).replace("{all}", &panes.to_string());
    if !folder.is_empty() {
        s += " · ";
        s += folder;
    }
    if tabs_on && tab_n > 1 {
        s += " · ";
        s += &pick("tab {n} of {all}", "탭 {n}/{all}").replace("{n}", &(tab_k + 1).to_string()).replace("{all}", &tab_n.to_string());
    }
    s
}

// Pane i as it is now (its folder by the tab strip's name, place_label), read out by itself (say_only).
pub(crate) unsafe fn say_pane(i: usize) {
    let text = app(|a| {
        let t = a.s.tab_list(i);
        let folder = place_label(&a.s.paths[i]);
        pane_speech(KO.load(Ordering::Relaxed), i, a.s.panes(), &folder, a.s.tab[i].min(t.len() - 1), t.len(), a.s.tabs_on)
    });
    say_only(&text);
}

pub(crate) unsafe fn cycle(d: i32) {
    let (a, n) = app(|a| (a.s.active as i32, a.s.panes() as i32));
    let i = (a + d).rem_euclid(n) as usize;
    set_active_keep(i, true);
    focus_view(i);
}

/// The slot of the nearest cell wholly to one side of `cur` (dx/dy = -1, 0 or 1) that overlaps it across that axis.
pub(crate) fn neighbour(cells: &[(usize, RECT)], cur: usize, dx: i32, dy: i32) -> Option<usize> {
    let &(_, c) = cells.iter().find(|(s, _)| *s == cur)?;
    let mid = |r: &RECT| if dx != 0 { r.top + r.bottom } else { r.left + r.right };
    cells
        .iter()
        .filter(|(s, _)| *s != cur)
        .filter_map(|&(s, r)| {
            let gap = match (dx, dy) {
                (-1, _) => c.left - r.right,
                (1, _) => r.left - c.right,
                (_, -1) => c.top - r.bottom,
                _ => r.top - c.bottom,
            };
            let overlap = if dx != 0 { r.top.max(c.top) < r.bottom.min(c.bottom) } else { r.left.max(c.left) < r.right.min(c.right) };
            (gap >= 0 && overlap).then_some((gap, (mid(&r) - mid(&c)).abs(), s))
        })
        .min()
        .map(|(_, _, s)| s)
}

// Like Windows Terminal's Alt+arrow or tmux's prefix+arrow: move to the pane on screen in that direction.
pub(crate) unsafe fn move_pane(dx: i32, dy: i32) {
    if let Some(j) = active_neighbour(dx, dy) {
        set_active_keep(j, true);
        focus_view(j);
    }
}

// The live pane on screen next to the active one in that direction.
fn active_neighbour(dx: i32, dy: i32) -> Option<usize> {
    let (cells, cur) = app(|a| {
        let g = geo(a);
        let cells = (0..a.s.panes()).filter(|&i| a.panes[i].is_some()).map(|i| (i, cell_rect(&g, &a.s.heights, i))).collect::<Vec<_>>();
        (cells, a.s.active)
    });
    neighbour(&cells, cur, dx, dy)
}

// Ctrl+Alt+Shift+arrow: the active pane trades places with the one on screen in that direction, and stays active.
pub(crate) unsafe fn swap_dir(dx: i32, dy: i32) {
    if let Some(j) = active_neighbour(dx, dy) {
        let before = app(|a| a.s.active);
        swap_panes(before, j);
        // the active pane is somewhere else on screen now: ringed there (not for a swap from the mouse's menu)
        if app(|a| a.s.active) != before {
            flash_pane(j);
        }
    }
}

// Like Windows Terminal's swapPane or tmux's swap-pane: two panes trade places on screen. Nothing is navigated or
// rebuilt, so each keeps its folder, history, selection, scroll, filter and columns; only what is kept by slot moves.
pub(crate) unsafe fn swap_panes(i: usize, j: usize) {
    let Some([si, sj]) = app(|a| {
        let live = |k: usize| k < a.s.panes() && a.panes[k].is_some();
        (i != j && live(i) && live(j) && a.drag.is_none()).then(|| [i, j].map(|k| a.panes[k].as_ref().map(|p| p.slot.clone()).unwrap_or_default()))
    }) else {
        return;
    };
    glance_off(true); // a swap ends a quick view, the showing pane put back first
    // each pane's cell before the move, for the two crossing rings; none out of a zoom (the swap unzooms too)
    let old = app(|a| a.zoom.is_none().then(|| [i, j].map(|k| a.panes[k].as_ref().map(|p| p.hwnd))))
        .and_then(|[hi, hj]| Some([(hi?, shown_rect(hi?)?), (hj?, shown_rect(hj?)?)]));
    {
        // filters and slots together: IncludeObject on a view thread sees both before or both after
        let mut f = FILTERS.lock().unwrap_or_else(|e| e.into_inner());
        f.swap(i, j);
        HIDE.lock().unwrap_or_else(|e| e.into_inner()).swap(i, j);
        si.store(j, Ordering::SeqCst);
        sj.store(i, Ordering::SeqCst);
    }
    qf_gone(None); // the quick find box closes rather than follow its pane
    app(|a| {
        a.panes.swap(i, j);
        swap_in(&mut a.s, a.base.as_mut(), i, j);
        a.zoom = None;
        let to = |k: &mut usize| *k = if *k == i { j } else if *k == j { i } else { *k };
        if let Some(d) = a.drop_open.as_mut() {
            to(&mut d.1);
        }
        if let Some(m) = a.matcher.as_mut() {
            to(&mut m.pane);
        }
        if let Some(k) = a.kids.as_mut() {
            to(&mut k.i);
        }
        to(&mut a.peek_pane);
        if let Some(p) = a.say_nav.as_mut() {
            to(p);
        }
        if let Some(d) = a.say_dir.as_mut() {
            to(&mut d.pane);
        }
        if let Some(p) = a.prev_active.as_mut() {
            to(p);
        }
        a.closed.iter_mut().filter_map(Closed::pane_mut).for_each(to);
        if let Some(l) = a.lock.as_mut() {
            l.panes.iter_mut().for_each(|k| to(k)); // a linked pane stays linked where it went
        }
        a.status_key.clear();
        forget_sel(a);
        a.dirty = session_dirty(&a.s, a.base.as_ref());
    });
    rename_pane_moved(|k| if k == i { j } else if k == j { i } else { k });
    for k in [i, j] {
        SEL_REV[k].fetch_add(1, Ordering::Relaxed);
        if let Some(h) = app(|a| a.panes[k].as_ref().map(|p| p.hwnd)) {
            name_fields(h, k);
        }
    }
    NAV_GEN.fetch_add(1, Ordering::SeqCst); // a double-click pair that spans the move is dropped
    bump_pane(i);
    bump_pane(j);
    relayout();
    redraw_all();
    refresh_save_button();
    set_active(j); // the pane that was at i
    focus_view(j);
    if let Some(old) = old {
        // ring 0 follows the pane now active (a zoom right after goes on from where it is)
        pane_fx_start(old.map(|(h, from)| shown_rect(h).map(|to| (h, from, to))));
    }
}

// Like tmux's pane zoom: the active pane takes the whole grid until toggled back or another pane is picked
// (a pane key, Ctrl+Tab … Ctrl+P, takes the zoom along to the pane it goes to).
pub(crate) unsafe fn toggle_zoom() {
    if app(|a| a.drag.is_some() || a.s.panes() <= 1) {
        return;
    }
    // where its ring starts: the cell (or the whole grid) it is in now, or where a glide still going has got to
    let pane = app(|a| a.panes.get(a.s.active).and_then(|p| p.as_ref()).map(|p| p.hwnd));
    let from = pane.and_then(|h| pane_fx_now(h).or_else(|| shown_rect(h)));
    let i = app(|a| {
        a.zoom = if a.zoom.is_some() { None } else { Some(a.s.active) };
        a.s.active
    });
    relayout();
    redraw_all();
    focus_view(i);
    if let (Some(h), Some(from)) = (pane, from) {
        if let Some(to) = shown_rect(h) {
            pane_fx_start([Some((h, from, to)), None]); // into the whole grid, or back to its cell
        }
    }
}

// Like Explorer's navigation pane toggle: the grid takes the sidebar's room; its width is kept for when it comes back.
pub(crate) unsafe fn toggle_tree() {
    if app(|a| a.drag.is_some()) {
        return;
    }
    let f = GetFocus();
    let (had_focus, i) = app(|a| {
        a.s.tree ^= true;
        (a.tree_hwnd == f || IsChild(a.tree_hwnd, f).as_bool(), a.s.active)
    });
    relayout();
    // hidden, the tree followed nothing: shown again (and laid out), it goes to the active pane's folder now
    cancel_tree_sync();
    if app(|a| a.s.tree) {
        sync_tree_active();
    }
    redraw_all();
    if had_focus {
        focus_view(i);
    }
}

// View menu > Compact spacing (as Windows 11 Explorer's compact view or an IDE's compact mode): the margin and the
// gaps between panes s(4) instead of s(8) (geo), the tab strips s(22) instead of s(26) (pane_geo). The bars stay.
// `big`: View menu > Bigger buttons instead (as Office's touch mode): bigger toolbar and pane bar buttons, taller
// tabs and s(12) gaps. One turned on turns the other off (Session::flip_spacing).
pub(crate) unsafe fn toggle_spacing(big: bool) {
    if app(|a| a.drag.is_some()) {
        return;
    }
    let (dense, big) = app(|a| {
        a.s.flip_spacing(big);
        (a.s.compact, a.s.big_buttons)
    });
    DENSE_ON.store(dense, Ordering::Relaxed);
    BIG_ON.store(big, Ordering::Relaxed);
    relayout();
    // a pane whose size came out the same still lays out its own bar and strip again
    for h in app(|a| a.panes.iter().flatten().map(|p| p.hwnd).collect::<Vec<_>>()) {
        layout_pane(h);
    }
    redraw_all();
}

// View menu > Colorize file names by type (as Total Commander's colours by file type or ls --color): the
// classic list's names take KIND_INK (dark_view_proc); the lists repaint now.
pub(crate) unsafe fn toggle_kind_ink() {
    let on = app(|a| {
        a.s.kind_ink ^= true;
        a.s.kind_ink
    });
    KIND_ON.store(on, Ordering::Relaxed);
    redraw_all();
}

// View menu > Dim background panes (as VS Code's accessibility.dimUnfocused or tmux's window-style): every file
// list but the active pane's fades (dim_list); set_active_keep repaints the two lists when another pane is picked.
pub(crate) unsafe fn toggle_dim_idle() {
    let on = app(|a| {
        a.s.dim_idle ^= true;
        a.s.dim_idle
    });
    DIM_ON.store(on, Ordering::Relaxed);
    redraw_all();
}

/// Splitter release stores the clamped sidebar width; while the tree is hidden the kept width stays.
pub(crate) fn kept_side(tree: bool, stored: i32, clamped: i32) -> i32 {
    if tree { clamped } else { stored }
}

// Panes keep their place on screen (remap); like swap_panes, everything kept by slot moves with them.
pub(crate) unsafe fn set_layout(h: Vec<usize>) {
    let (perm, home) = app(|a| remap(&a.s.heights, &h, &a.home));
    apply_layout(h, perm, home, None, None);
}

// Alt+Shift+- / Alt+Shift+= (`right`): the active pane splits in two, the new one opening the same folder and taking
// the focus; the other panes keep their place and size. Held, it splits once.
pub(crate) unsafe fn split_pane(right: bool) {
    let Some(r) = app(|a| a.drag.is_none().then(|| split_layout(&a.s.heights, &a.s.colr, &a.s.rowr, &a.home, a.s.active, right))) else {
        return;
    };
    regrid(r, None);
}

// Ctrl+Shift+W: the active pane closes; the one before it takes its room and the focus. Held, it closes one.
// Noted for Ctrl+Shift+T (reopen_last): its folder, tabs, view, label and place.
pub(crate) unsafe fn close_pane() {
    let Some(r) = app(|a| a.drag.is_none().then(|| close_layout(&a.s.heights, &a.s.colr, &a.s.rowr, &a.home, a.s.active, a.prev_active))) else {
        return;
    };
    let closes = r.is_ok();
    if closes {
        // on show in a quick view: the pane's own folder (glance_off's way back to it may still be under way)
        let (i, own) = app(|a| (a.s.active, a.glance.as_ref().filter(|g| g.panes[1] == a.s.active && !g.back.is_empty()).map(|g| g.back.clone())));
        glance_off(true);
        save_view(i);
        app(|a| {
            // as sync_panes: the folder it waits for, not This PC
            let wait: Vec<_> = a.panes[i].as_ref().and_then(|p| Some((i, p.unplugged.as_ref()?.0.clone()))).into_iter().collect();
            let s = keep_late(&a.s, &wait);
            let spot = pane_spot(&s.heights, &s.colr, &s.rowr, i);
            let path = own.unwrap_or_else(|| s.paths[i].clone());
            let pane = ClosedPane { path, tabs: s.tabs[i].clone(), tab: s.tab[i], view: s.views[i], cols: s.cols[i].clone(), tint: s.tints[i], spot };
            note_closed(&mut a.closed, Closed::Pane(pane));
        });
    }
    regrid(r, None);
    if closes {
        set_note(tr("Pane closed · Ctrl+Shift+T brings it back", "패널을 닫음 · Ctrl+Shift+T로 되살리기").into());
    }
}

// Ctrl+Shift+T: the tab or pane closed last comes back. Tabs off: panes only, the closed tabs stay noted.
pub(crate) unsafe fn reopen_last(i: usize) {
    let tabs = tabs_on();
    let Some((k, last)) = app(|a| last_closed(&a.closed, tabs).map(|k| (k, a.closed[k].clone()))) else {
        return fail(if tabs { Fail::NoClosedTab } else { Fail::NoClosedPane }, "");
    };
    let Closed::Pane(p) = last else { return tab_said(i, false, || reopen_closed_tab(i)) };
    let Some(r) = app(|a| a.drag.is_none().then(|| reopen_layout(&a.s.heights, &a.s.colr, &a.s.rowr, &a.home, &p.spot))) else {
        return;
    };
    // no room (16 panes): it stays noted
    if r.is_ok() {
        app(|a| a.closed.remove(k));
        set_note(tr("Pane brought back", "패널을 되살림").into()); // before it opens: "Not connected: …" may follow
    }
    regrid(r, Some(p));
}

unsafe fn regrid(r: std::result::Result<Regrid, GridLimit>, back: Option<ClosedPane>) {
    match r {
        Ok(g) => {
            let (h, perm, home) = (g.heights.clone(), g.perm, g.home);
            apply_layout(h, perm, home, Some(g), back);
        }
        Err(e) => set_note(grid_limit_note(e, KO.load(Ordering::Relaxed)).into()),
    }
}

// The layout `h`, slot j now showing old slot perm[j]. `kept`: a split or close by key, whose ratios stay (not even)
// and which goes to its `to` cell; its new pane starts on the active pane's folder and view, with no tabs or filter,
// or as the closed pane `back` was.
unsafe fn apply_layout(h: Vec<usize>, perm: [usize; MAXP], home: Homes, kept: Option<Regrid>, back: Option<ClosedPane>) {
    app(|a| a.focus_req = HWND::default());
    if kept.is_some() {
        glance_off(true); // a split or close ends a quick view; a layout pick keeps it where its panes go
    }
    for i in 0..MAXP {
        save_view(i);
    }
    let fresh = kept.as_ref().and_then(|g| g.fresh.map(|_| g.to)); // the new pane's cell after a split or reopen
    let slots = app(|a| {
        a.home = home;
        perm.map(|k| a.panes[k].as_ref().map(|p| p.slot.clone()))
    });
    {
        // filters and slots together, as in swap_panes
        let mut f = FILTERS.lock().unwrap_or_else(|e| e.into_inner());
        let mut hide = HIDE.lock().unwrap_or_else(|e| e.into_inner());
        let (old, old_hide) = (f.clone(), hide.clone());
        for (j, &k) in perm.iter().enumerate() {
            f[j] = if fresh == Some(j) { String::new() } else { old[k].clone() };
            hide[j] = old_hide[k].clone().filter(|_| fresh != Some(j));
            if let Some(s) = &slots[j] {
                s.store(j, Ordering::SeqCst);
            }
        }
    }
    let revs = SEL_REV.each_ref().map(|r| r.load(Ordering::Relaxed));
    for (j, &k) in perm.iter().enumerate() {
        SEL_REV[j].store(revs[k], Ordering::Relaxed);
    }
    qf_gone(None); // the quick find box closes rather than follow its pane
    let gone = app(|a| {
        let (old_h, old_active) = (a.s.heights.clone(), a.s.active);
        let mut taken: Vec<Option<Pane>> = a.panes.iter_mut().map(Option::take).collect();
        a.panes = perm.iter().map(|&k| taken[k].take()).collect();
        permute_in(&mut a.s, a.base.as_mut(), &perm);
        let to = |k: &mut usize| *k = held_pane(&perm, *k);
        if let Some(d) = a.drop_open.as_mut() {
            to(&mut d.1);
        }
        if let Some(m) = a.matcher.as_mut() {
            to(&mut m.pane);
        }
        if let Some(k) = a.kids.as_mut() {
            to(&mut k.i);
        }
        to(&mut a.peek_pane);
        if let Some(p) = a.say_nav.as_mut() {
            to(p);
        }
        if let Some(d) = a.say_dir.as_mut() {
            to(&mut d.pane);
        }
        a.closed.iter_mut().filter_map(Closed::pane_mut).for_each(to); // a closed tab goes back to its place in its pane
        if let Some(l) = a.lock.as_mut() {
            l.panes.iter_mut().for_each(|k| to(k)); // where they went; sync_panes unlinks one the layout leaves out
        }
        if let Some(g) = a.glance.as_mut() {
            g.panes.iter_mut().for_each(|k| to(k)); // as the pair above
        }
        a.zoom = None;
        a.status_key.clear();
        forget_sel(a);
        let n: usize = h.iter().sum();
        a.prev_active = prev_after_perm(a.prev_active, &perm, n);
        let gone = a.s.active >= n;
        if let Some(g) = &kept {
            if let Some(k) = fresh {
                // the new pane: the active one's folder and view; what that slot kept from a pane off the grid goes
                let src = a.s.active;
                let s = &mut a.s;
                if let Some(p) = back {
                    (s.paths[k], s.views[k], s.cols[k]) = (p.path, p.view, p.cols);
                    (s.tabs[k], s.tab[k], s.tints[k]) = (p.tabs, p.tab, p.tint);
                } else {
                    (s.paths[k], s.views[k], s.cols[k]) = (s.paths[src].clone(), s.views[src], s.cols[src].clone());
                    (s.tabs[k], s.tab[k], s.tints[k]) = (Vec::new(), 0, 0);
                }
                a.prev_active = Some(src); // Ctrl+` goes back to the pane split
            }
            a.s.active = g.to;
        } else {
            a.s.active = active_after(&old_h, old_active, a.s.active, &h);
        }
        a.s.set_heights(h);
        if let Some(g) = kept {
            (a.s.colr, a.s.rowr) = (g.colr, g.rowr);
        }
        gone || fresh.is_some()
    });
    rename_pane_moved(|k| held_pane(&perm, k)); // the batch rename window gives focus back to the pane it came from
    for (j, &k) in perm.iter().enumerate() {
        // a pane that changed slot is read out under its new number, as in swap_panes
        if let Some(pw) = app(|a| a.panes[j].as_ref().map(|p| p.hwnd)).filter(|_| j != k) {
            name_fields(pw, j);
        }
    }
    NAV_GEN.fetch_add(1, Ordering::SeqCst); // a double-click pair that spans the move is dropped
    (0..MAXP).for_each(bump_pane); // panes changed cells all over
    relayout();
    redraw_all();
    if gone {
        let i = app(|a| a.s.active);
        if view_of::<IShellView>(i).is_some() {
            request_tree_sync();
            focus_view(i);
        } else {
            // a pane made just now for that cell: on_nav focuses it once its folder shows
            app(|a| a.focus_req = a.panes[i].as_ref().map(|p| p.hwnd).unwrap_or_default());
        }
        mark_drive();
    }
}

// Same switches as Explorer's View > Show "Hidden items" and "File name extensions"
// (global shell settings): fShowAllObjects is bit 0, fShowExtensions bit 1.
unsafe fn shell_flag(ssf: SSF_MASK, bit: i32) -> bool {
    let mut ss = SHELLSTATEA::default();
    SHGetSetSettings(Some(&mut ss), ssf, false);
    ss._bitfield1 & bit != 0
}

unsafe fn toggle_shell_flag(ssf: SSF_MASK, bit: i32) {
    let mut ss = SHELLSTATEA::default();
    SHGetSetSettings(Some(&mut ss), ssf, false);
    ss._bitfield1 ^= bit;
    SHGetSetSettings(Some(&mut ss), ssf, true);
    for i in 0..MAXP {
        if let Some(sv) = view_of::<IShellView>(i) {
            mark_reread(i);
            _ = sv.Refresh();
        }
    }
}

pub(crate) unsafe fn hidden() -> bool {
    shell_flag(SSF_SHOWALLOBJECTS, 1)
}

pub(crate) unsafe fn toggle_hidden() {
    toggle_shell_flag(SSF_SHOWALLOBJECTS, 1)
}

pub(crate) unsafe fn extensions() -> bool {
    shell_flag(SSF_SHOWEXTENSIONS, 2)
}

pub(crate) unsafe fn toggle_extensions() {
    toggle_shell_flag(SSF_SHOWEXTENSIONS, 2)
}

// Explorer's View > Show > Item check boxes, the same Windows setting: fAutoCheckSelect, bit 3 of SHELLSTATE's second
// bit field. No Refresh as above: the lists take the flag as they are, selection and scroll stay.
const AUTO_CHECK: i32 = 1 << 3;

pub(crate) const WM_CHECKS_SYNC: u32 = WM_APP + 96; // to main: a shell view setting changed (sync_item_checks)

unsafe fn check_state() -> SHELLSTATEA {
    let mut ss = SHELLSTATEA::default();
    SHGetSetSettings(Some(&mut ss), SSF_AUTOCHECKSELECT, false);
    ss
}

pub(crate) unsafe fn item_checks() -> bool {
    check_state()._bitfield2 & AUTO_CHECK != 0
}

pub(crate) unsafe fn toggle_item_checks() {
    let mut ss = check_state();
    ss._bitfield2 ^= AUTO_CHECK;
    SHGetSetSettings(Some(&mut ss), SSF_AUTOCHECKSELECT, true);
    sync_item_checks();
}

/// Every pane's list as the setting is now. Only reads the setting: changing it is what sends WM_CHECKS_SYNC.
pub(crate) unsafe fn sync_item_checks() {
    for fv in (0..MAXP).filter_map(|i| view_of::<IFolderView2>(i)) {
        apply_item_checks(&fv);
    }
}

pub(crate) unsafe fn apply_item_checks(fv: &IFolderView2) {
    let (mask, want) = (FWF_AUTOCHECKSELECT.0 as u32, check_flag(item_checks()));
    if fv.GetCurrentFolderFlags().is_ok_and(|f| f & mask != want) {
        _ = fv.SetCurrentFolderFlags(mask, want);
    }
}

fn check_flag(on: bool) -> u32 {
    if on { FWF_AUTOCHECKSELECT.0 as u32 } else { 0 }
}

// What a pane's view starts with.
unsafe fn folder_flags() -> u32 {
    FWF_NOWEBVIEW.0 as u32 | check_flag(item_checks())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Item check boxes: the setting's bit, and a press on a box told from one on a name, on nothing or above the list
    #[test]
    fn item_check_boxes() {
        // SHELLSTATE is packed: the second bit field is its last 4 bytes, fAutoCheckSelect the 4th flag there
        let ss = SHELLSTATEA { _bitfield2: AUTO_CHECK, ..Default::default() };
        let raw: [u8; 32] = unsafe { std::mem::transmute(ss) };
        assert_eq!((raw[28], raw.iter().filter(|&&b| b != 0).count()), (8, 1));
        assert_eq!((check_flag(true), check_flag(false)), (0x0800_0000, 0));
        assert!(on_check(0, 8) && on_check(7, 8));
        assert!(!on_check(-1, 8)); // above the list
        assert!(!on_check(3, 2) && !on_check(3, 4) && !on_check(-1, 1)); // icon, name, nowhere
    }

    #[test]
    fn drag_or_click() {
        assert!(is_click((100, 100), (104, 96), 4, 4));
        assert!(!is_click((100, 100), (105, 100), 4, 4));
        assert!(!is_click((100, 100), (100, 95), 4, 4));
        assert!(!drag_fresh(None)); // still held
        assert!(drag_fresh(Some(Duration::from_secs(10))));
        assert!(!drag_fresh(Some(Duration::from_millis(10_001))));
    }

    // Ctrl+Alt+Enter's status line: what it did, then the step that really comes next
    #[test]
    fn size_notes() {
        use SizeStep::*;
        let both = |step, next| (size_note(step, next, false), size_note(step, next, true));
        let is = |en: &str, ko: &str| (en.to_string(), ko.to_string());
        assert_eq!(both(Wide, Some(Even)), is("This pane wide · again: all panes even", "지금 패널 넓게 · 다시 누르면 모두 고르게"));
        assert_eq!(both(Wide, Some(Back)), is("This pane wide · again: the sizes before", "지금 패널 넓게 · 다시 누르면 원래 크기"));
        assert_eq!(both(Even, Some(Back)), is("All panes even · again: the sizes before", "모든 패널 고르게 · 다시 누르면 원래 크기"));
        assert_eq!(both(Even, Some(Wide)), is("All panes even · again: this pane wide", "모든 패널 고르게 · 다시 누르면 지금 패널 넓게"));
        assert_eq!(both(Wide, None), is("This pane wide", "지금 패널 넓게"));
        assert_eq!(both(Back, Some(Wide)), is("Back to the sizes before", "원래 크기로"));
    }

    #[test]
    fn name_pad_measured() {
        let label = RECT { left: 20, top: 0, right: 220, bottom: 20 };
        assert_eq!(name_pad(label, 124, 100, None, 96), Some(2));
        assert_eq!(name_pad(label, 120, 100, Some(5), 96), Some(0));
        assert_eq!(name_pad(label, 144, 100, None, 144), Some(12)); // 8 DIP at 150 %
        assert_eq!(name_pad(label, 144, 100, None, 96), None);
        assert_eq!(name_pad(label, 119, 100, Some(5), 96), None);
        // cut by the column: as last measured
        assert_eq!(name_pad(label, 220, 400, Some(5), 96), Some(5));
        assert_eq!(name_pad(label, 220, 400, None, 144), Some(3));
        // drawn once more only when first measured and not as guessed
        assert!(pad_moved(None, 5, 96) && !pad_moved(None, 2, 96) && !pad_moved(None, 3, 144) && !pad_moved(Some(5), 6, 96));
        assert!(name_cut(label, 220) && name_cut(label, 221) && !name_cut(label, 219));
    }

    // A file's name cut in its middle: half from each end, the extension in it, no letter or emoji taken apart
    #[test]
    fn cut_names() {
        let w = |s: &str| s.chars().count() as i32 * 10;
        let cut = |s: &str, max: i32| mid_cut_part(s, 2, max, &w);
        assert_eq!(cut("abcdefghij", 50), "ab…ij");
        assert_eq!(cut("abcdefghij", 60), "ab…hij");
        assert_eq!(cut("abc.txt", 70), "abc.txt");
        let (a, b) = ("2026년 상반기 사업 보고서_v1.docx", "2026년 상반기 사업 보고서_v2.docx");
        assert_eq!(cut(a, 190), "2026년 상반기…서_v1.docx");
        assert_eq!(cut(b, 190), "2026년 상반기…서_v2.docx");
        for max in [0, 10, 20] {
            assert!(cut(a, max).chars().count() <= 2, "{max}");
        }
        // a family of three (one emoji) and a heart with its variation selector: whole or gone at every width
        let (family, heart) = ("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}", "\u{2764}\u{FE0F}");
        let name = format!("ab{family}cdefgh{heart}ij");
        for max in (10..w(&name)).step_by(10) {
            let t = cut(&name, max);
            let rest = t.replace(family, "").replace(heart, "");
            assert!(w(&t) <= max && rest.chars().all(|c| c == '…' || c.is_ascii()), "{max}: {t:?}");
        }
        // a Mac's split-up Hangul: joined first (cut_row), and not taken apart even where it can't be
        let split = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF}.txt";
        assert_eq!(composed(split).as_deref(), Some("한글.txt"));
        for max in (10..w(split)).step_by(10) {
            let t = cut(split, max);
            let (head, tail) = t.split_once('…').unwrap();
            assert!(["", "\u{1112}\u{1161}\u{11AB}"].contains(&head), "{max}: {t:?}");
            assert!(!tail.starts_with(['\u{1161}', '\u{11AB}', '\u{1173}', '\u{11AF}']), "{max}: {t:?}");
        }
    }

    // The filter's chips on a cut name: under the letters where they are now, none for letters that were cut out
    #[test]
    fn cut_name_chips() {
        let w = |s: &str| s.chars().count() as i32 * 10;
        let label = RECT { left: 20, top: 0, right: 144, bottom: 20 };
        let text = mid_cut_part("report-draft-final_v2.pdf", 2, 120, &w);
        assert_eq!(text, "repor…v2.pdf");
        let at = |word: &str| chips(label, 2, &text, &filter_spans(&text, &[word.to_string()]), 96, w);
        assert_eq!(at("v2"), [RECT { left: 81, top: 1, right: 103, bottom: 19 }]);
        assert_eq!(at("pdf"), [RECT { left: 111, top: 1, right: 143, bottom: 19 }]);
        assert!(at("draft").is_empty());
    }

    #[test]
    fn sort_bar_stays_in_its_column() {
        for dpi in [96, 144, 192] {
            for w in 1..=300 {
                let rc = RECT { left: 40, top: 3, right: 40 + w, bottom: 3 + 25 * dpi / 96 };
                let b = sort_bar(rc, dpi).unwrap();
                assert!(b.left >= rc.left && b.right <= rc.right && b.left < b.right, "{dpi} dpi, {w} wide: {b:?}");
                assert_eq!((b.bottom, b.bottom - b.top), (rc.bottom, 2 * dpi / 96));
            }
        }
        let rc = RECT { left: 0, top: 0, right: 100, bottom: 25 };
        assert_eq!(sort_bar(rc, 96), Some(RECT { left: 7, top: 23, right: 93, bottom: 25 }));
        assert_eq!(sort_bar(RECT { bottom: 1, ..rc }, 96), Some(RECT { left: 7, top: 0, right: 93, bottom: 1 }));
        assert_eq!(sort_bar(RECT { right: 0, ..rc }, 96), None);
        assert_eq!(sort_bar(RECT { bottom: 0, ..rc }, 96), None);
    }

    // The sorted column's title, chevron and bar share one colour: it reads at 4.5:1, under the mouse too
    #[test]
    fn sorted_title_reads() {
        for (theme, p, _) in THEMES {
            for (name, c) in p.accents.iter().copied().chain([("deep", 0x003E92), ("black", 0x000000), ("white", 0xFFFFFF)]) {
                for hot in [false, true] {
                    let ground = header_ground(p, hot);
                    let ink = accent_ink(c, ground, p.text);
                    assert!(contrast(ink, ground) >= 4.5, "{theme} {name} hot {hot}: {:.2}", contrast(ink, ground));
                }
            }
        }
    }

    // A hidden or cut item's name reads at 4.5:1 on every ground its row can have (a plain row's also on the bare
    // plate), and on a plain row stands well back from the usual text
    #[test]
    fn ghost_ink_reads_and_recedes() {
        for (theme, p, dark) in THEMES {
            for (name, c) in p.accents.iter().copied().chain([("deep", 0x003E92), ("black", 0x000000), ("white", 0xFFFFFF)]) {
                let plain = hover_tint(c, p.card, p.text, dark);
                let picked = [sel_tint(c, p.card, p.text, dark), sel_hot_tint(c, p.card, p.text, dark), blend(p.card, p.text, 0.2)];
                for ground in picked.into_iter().chain([plain]) {
                    let ink = ghost_ink(ground, p);
                    assert!(contrast(ink, ground) >= 4.5, "{theme} {name}: {ink:06X} on {ground:06X} {:.2}", contrast(ink, ground));
                }
                let (ghost, usual) = (contrast(ghost_ink(plain, p), p.card), contrast(p.text, p.card));
                assert!(ghost >= 4.5 && ghost <= usual * 0.75, "{theme} {name}: {ghost:.2} against {usual:.2}");
            }
        }
    }

    // The shell itself tells a hidden file and folder from a plain file
    #[test]
    fn hidden_items_are_ghosts() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};
        let root = std::env::temp_dir().join(format!("grids-ghost-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("hidden folder")).unwrap();
        for f in ["plain.txt", "hidden.txt"] {
            std::fs::write(root.join(f), "x").unwrap();
        }
        let got = unsafe {
            _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            for f in ["hidden.txt", "hidden folder"] {
                SetFileAttributesW(&HSTRING::from(root.join(f).as_os_str()), FILE_ATTRIBUTE_HIDDEN).unwrap();
            }
            ["plain.txt", "hidden.txt", "hidden folder"].map(|f| {
                let it: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(root.join(f).as_os_str()), None).unwrap();
                ghosted(&it)
            })
        };
        _ = std::fs::remove_dir_all(&root);
        assert_eq!(got, [false, true, true]);
    }

    // Windows itself says where the caret is; a window without the focus never touches it
    #[test]
    fn caret_follows_the_row() {
        unsafe {
            let window = || CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 200, 200, None, None, None, None).unwrap();
            let caret = || {
                let mut gti = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
                GetGUIThreadInfo(GetCurrentThreadId(), &mut gti).unwrap();
                (gti.hwndCaret, gti.rcCaret.left, gti.rcCaret.top)
            };
            let row = |top: i32, tall: i32| Some(RECT { left: 43, top, right: 190, bottom: top + tall });
            let (h, other) = (window(), window());
            _ = SetFocus(Some(h));
            if GetFocus() == h {
                for (top, tall) in [(6, 40), (46, 40), (90, 20)] {
                    a11y_caret(h, row(top, tall));
                    a11y_caret(other, row(0, 40));
                    a11y_caret(other, None);
                    assert_eq!(caret(), (h, 43, top));
                }
                a11y_caret(h, None);
                assert!(caret().0.is_invalid());
            }
            _ = DestroyWindow(other);
            _ = DestroyWindow(h);
        }
    }

    // the size cell's colours start at exactly 100 MB and 1 GB
    #[test]
    fn size_ink_steps() {
        for (dark, inks) in [(false, KIND_INK[0]), (true, KIND_INK[1])] {
            let got = [0, (100 << 20) - 1, 100 << 20, (1 << 30) - 1, 1 << 30, u64::MAX].map(|b| size_ink(b, dark));
            assert_eq!(got, [None, None, Some(inks[4]), Some(inks[4]), Some(inks[2]), Some(inks[2])]);
        }
    }

    // today's green date: the calendar day counts, not 24 hours, and a failed date is never today
    #[test]
    fn same_day_is_the_calendar_day() {
        let now = [2026, 3, 8, 12, 30, 0];
        assert!(same_day([2026, 3, 8, 0, 0, 0], now) && same_day([2026, 3, 8, 23, 59, 59], now));
        assert!(!same_day([2026, 3, 7, 23, 59, 59], now));
        assert!(!same_day([2025, 3, 8, 12, 30, 0], now));
        assert!(!same_day([0; 6], now) && !same_day(now, [0; 6]) && !same_day([0; 6], [0; 6]));
    }

    // Dim background panes: the veil's bytes are B, G, R, A, and a list's empty background keeps its exact colour
    #[test]
    fn veil_keeps_background() {
        assert_eq!(veil(COLORREF(0x0000FF)), [0, 0, 102, 102]); // COLORREF is 0xBBGGRR: red
        for ch in 0..=255u32 {
            let [b, _, _, a] = veil(COLORREF(ch << 16));
            let under = (ch * (255 - a as u32) + 127) / 255; // AlphaBlend's share of what was there
            assert_eq!(b as u32 + under, ch);
        }
    }

    // The name box: field colours in dark only, the selection colour round it in both, all Windows' in high contrast
    #[test]
    fn name_box_look_by_theme() {
        let c = Some(0x4CC2FF);
        for (dark, hc, accent, want) in [
            (true, false, c, (true, c)),
            (false, false, c, (false, c)),
            (true, true, c, (false, None)),
            (false, true, c, (false, None)),
            (true, false, None, (true, None)), // no accent painted yet: Windows' border
        ] {
            assert_eq!(name_box_look(dark, hc, accent), want, "dark {dark} hc {hc}");
        }
    }

    // What a screen reader calls each header button, by state and language (ui_text_pairs_match checks the pairs)
    #[test]
    fn pane_button_speech_by_state() {
        for (id, dim, fav, en, ko) in [
            (ID_BACK, false, false, "Back", "뒤로"),
            (ID_BACK, true, false, "Back (nowhere to go)", "뒤로 (갈 곳 없음)"),
            (ID_FWD, true, true, "Forward (nowhere to go)", "앞으로 (갈 곳 없음)"),
            (ID_UP, true, false, "Parent folder (nowhere to go)", "상위 폴더 (갈 곳 없음)"),
            (ID_UP, false, false, "Parent folder", "상위 폴더"),
            (ID_OPEN_IN, false, false, "Open in another pane", "다른 패널에서 열기"),
            (ID_FAV, false, false, "Add to favourites", "즐겨찾기에 추가"),
            (ID_FAV, false, true, "Remove from favourites", "즐겨찾기에서 빼기"),
        ] {
            assert_eq!((pane_button_speech(id, dim, fav, false), pane_button_speech(id, dim, fav, true)), (en.to_string(), ko.to_string()));
        }
        // a new pane's ← and → start with nowhere to go, ↑ not (create_pane names them so before any step)
        assert_eq!(nav_dim(None, false), [true, true, false]);
        // ★'s description is its keys alone, never the tooltip's "add" against a name saying "remove"
        assert_eq!(tip_key(PANE_TIPS[4].2 .0).as_deref(), Some("Ctrl+Shift+B"));
        assert_eq!(PANE_TIPS[4].0, ID_FAV);
    }

    #[test]
    fn place_buttons_overflow_into_more() {
        // drives 32 wide 2 apart from 100, a cloud s(6) after them, the bin s(6) after that
        let spans = [(100, 32), (134, 32), (168, 32), (206, 30), (242, 30)];
        // all fit (to the pixel): no … button, every button shown as before
        assert_eq!(place_fit(&spans, 272, 6, 28), (vec![true; 5], None));
        assert_eq!(place_fit(&[], 0, 6, 28), (vec![], None));
        // the bin a pixel over: it goes and the … button takes its place, s(6) after the cloud
        assert_eq!(place_fit(&spans, 271, 6, 28), (vec![true, true, true, true, false], Some(242)));
        assert_eq!(place_fit(&spans, 270, 6, 28), (vec![true, true, true, true, false], Some(242)));
        // a pixel less: the cloud goes too, to leave the … button its room
        assert_eq!(place_fit(&spans, 269, 6, 28), (vec![true, true, true, false, false], Some(206)));
        assert_eq!(place_fit(&spans, 234, 6, 28), (vec![true, true, true, false, false], Some(206)));
        assert_eq!(place_fit(&spans, 233, 6, 28), (vec![true, true, false, false, false], Some(172)));
        // room for the … button alone, where the first drive was; then for nothing: it hides too (theme / Update stay clear)
        assert_eq!(place_fit(&spans, 165, 6, 28), (vec![false; 5], Some(100)));
        assert_eq!(place_fit(&spans, 128, 6, 28), (vec![false; 5], Some(100)));
        assert_eq!(place_fit(&spans, 127, 6, 28), (vec![false; 5], None));
        // whatever the width: shown buttons are a prefix, and the … button shows only when one is hidden, never past
        // the limit
        for limit in 0..400 {
            let (fit, more) = place_fit(&spans, limit, 6, 28);
            assert!(fit.windows(2).all(|w| w[0] || !w[1]), "{limit}");
            assert_eq!(fit.iter().all(|&on| on), limit >= 272, "{limit}");
            if let Some(m) = more {
                assert!(m + 28 <= limit && limit < 272, "{limit}");
            }
        }
    }

    #[test]
    fn pane_fx_glides_from_old_cell_to_new_one() {
        let cell = RECT { left: 410, top: 300, right: 800, bottom: 590 };
        let full = RECT { left: 10, top: 40, right: 1600, bottom: 900 };
        for (from, to) in [(cell, full), (full, cell), (cell, RECT { left: 10, top: 40, right: 400, bottom: 290 })] {
            assert_eq!(pane_fx_rect(from, to, 0.0), from);
            assert_eq!(pane_fx_rect(from, to, 1.0), to);
            assert_eq!(pane_fx_rect(from, to, -0.5), from); // clamped either side
            assert_eq!(pane_fx_rect(from, to, 7.0), to);
            let mut was = from;
            for k in 1..=40 {
                let r = pane_fx_rect(from, to, k as f64 / 40.0);
                assert!(r.right >= r.left && r.bottom >= r.top, "{k}");
                // each edge only ever heads for its target, never back nor past it
                let steady = |a: i32, b: i32, s: i32, e: i32| (b - a) * (e - s) >= 0 && (e - b) * (e - s) >= 0;
                assert!(steady(was.left, r.left, from.left, to.left), "{k}");
                assert!(steady(was.top, r.top, from.top, to.top), "{k}");
                assert!(steady(was.right, r.right, from.right, to.right), "{k}");
                assert!(steady(was.bottom, r.bottom, from.bottom, to.bottom), "{k}");
                was = r;
            }
        }
        // eased out: past halfway at half the time
        let mid = pane_fx_rect(cell, full, 0.5);
        assert!(cell.left - mid.left > (cell.left - full.left) / 2);
        // a degenerate pair never yields a negative size
        let r = pane_fx_rect(RECT { left: 100, top: 100, right: 100, bottom: 100 }, RECT { left: 50, top: 50, right: 50, bottom: 50 }, 0.3);
        assert!(r.right >= r.left && r.bottom >= r.top);
    }

    #[test]
    fn pane_fx_holds_while_gliding_then_fades_then_goes() {
        assert_eq!(pane_fx_alpha(0), Some(230));
        assert_eq!(pane_fx_alpha(159), Some(230));
        let mut was = 230;
        for ms in 160..220 {
            let a = pane_fx_alpha(ms).expect("still fading before 220 ms");
            assert!(a <= was, "{ms}");
            was = a;
        }
        assert_eq!(pane_fx_alpha(220), None);
        assert_eq!(pane_fx_alpha(10_000), None);
    }

    #[test]
    fn flash_holds_then_fades_out_then_goes() {
        assert_eq!(flash_alpha(0, true), Some(230));
        assert_eq!(flash_alpha(79, true), Some(230));
        let mut last = u8::MAX;
        for ms in (0..500).step_by(10) {
            let a = flash_alpha(ms, true).expect("still showing before 500 ms");
            assert!(a <= last, "{ms} ms: {a} after {last}");
            last = a;
        }
        assert!(last < 10, "nearly gone at the end: {last}");
        // ease-out: most of it is gone by half way through the fade
        assert!(flash_alpha(80 + 210, true).is_some_and(|a| a > 0 && a < 115));
        assert_eq!(flash_alpha(500, true), None);
        assert_eq!(flash_alpha(5000, true), None);
    }

    #[test]
    fn flash_without_animations_stays_then_goes_at_once() {
        for ms in [0, 30, 200, 399] {
            assert_eq!(flash_alpha(ms, false), Some(230));
        }
        assert_eq!(flash_alpha(400, false), None);
        assert_eq!(flash_alpha(1000, false), None);
    }

    #[test]
    fn ring_hole_sits_inside_the_pane() {
        assert_eq!(ring_hole(300, 200, 4), Some(RECT { left: 4, top: 4, right: 296, bottom: 196 }));
        assert_eq!(ring_hole(300, 200, 8), Some(RECT { left: 8, top: 8, right: 292, bottom: 192 })); // 200% scaling
        assert_eq!(ring_hole(8, 200, 4), None); // nothing left inside
        assert_eq!(ring_hole(300, 8, 4), None);
        assert_eq!(ring_hole(300, 200, 0), None);
    }

    #[test]
    fn theme_fade_covers_only_in_front_with_animations_and_panes() {
        assert!(fade_wanted(true, true, true));
        assert!(!fade_wanted(false, true, true)); // animation effects off: as before
        assert!(!fade_wanted(true, false, true)); // another app in front: the screen there is not Grids'
        assert!(!fade_wanted(true, true, false)); // the first apply_theme at start
    }

    #[test]
    fn theme_fade_holds_until_ready_or_its_limits() {
        use FadePhase::*;
        // apply_theme still running (or begun again): held
        assert_eq!(fade_phase(0, None, true), Hold);
        assert_eq!(fade_phase(1500, None, true), Hold);
        // the shortest hold, ready or not
        assert_eq!(fade_phase(300, Some(0), true), Hold);
        assert_eq!(fade_phase(300, Some(119), true), Hold);
        assert_eq!(fade_phase(300, Some(120), true), Lift);
        // panes not ready yet: held up to 1200 ms after apply_theme, then lifted anyway
        assert_eq!(fade_phase(900, Some(600), false), Hold);
        assert_eq!(fade_phase(1499, Some(1199), false), Hold);
        assert_eq!(fade_phase(1500, Some(1200), false), Lift);
        // 2 s after the photo went up it goes whatever else
        assert_eq!(fade_phase(2000, None, false), Done);
        assert_eq!(fade_phase(2000, Some(130), true), Done);
        assert_eq!(fade_phase(9000, Some(50), false), Done);
    }

    #[test]
    fn theme_fade_is_opaque_then_eases_out_to_nothing() {
        // held: fully opaque
        for ms in [0, 16, 500, 1999] {
            assert_eq!(fade_alpha(ms, None), Some(255));
        }
        let lift = 400;
        assert_eq!(fade_alpha(lift, Some(lift)), Some(255));
        let mut last = 255;
        for ms in lift..lift + 200 {
            let a = fade_alpha(ms, Some(lift)).expect("still fading before 200 ms");
            assert!(a <= last, "{ms} ms: {a} after {last}");
            last = a;
        }
        assert_eq!(last, 0, "ends at nothing");
        // ease-out: most of it is gone half way through
        assert!(fade_alpha(lift + 100, Some(lift)).is_some_and(|a| a > 0 && a < 128));
        assert_eq!(fade_alpha(lift + 200, Some(lift)), None);
        // a fade-out not done by 2 s is cut off there
        assert_eq!(fade_alpha(2000, Some(1900)), None);
        assert_eq!(fade_alpha(2000, None), None);
    }
}
