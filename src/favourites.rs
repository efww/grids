use crate::*;
use windows::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;

// ---------- favourites: ☆+ in each pane header, the ★ list in the toolbar ----------

pub(crate) unsafe fn repaint_fav_buttons() {
    for h in app(|a| a.panes.iter().flatten().map(|p| p.hwnd).collect::<Vec<_>>()) {
        if let Ok(b) = GetDlgItem(Some(h), ID_FAV) {
            _ = InvalidateRect(Some(b), None, false);
        }
        name_fav_button(h, true);
    }
}

// Is pane window `pane`'s folder a favourite (★ filled)
pub(crate) fn pane_fav(pane: HWND) -> bool {
    app(|a| a.panes.iter().position(|p| p.as_ref().is_some_and(|p| p.hwnd == pane)).is_some_and(|i| a.s.is_fav(&a.s.paths[i])))
}

// ★'s screen reader name for its folder now (pane_button_speech); `say` announces it (a toggle, not every
// navigation, where only the name follows the new folder). Never inside app(), as a11y_name
pub(crate) unsafe fn name_fav_button(pane: HWND, say: bool) {
    if let Ok(b) = GetDlgItem(Some(pane), ID_FAV) {
        a11y_say(b, &pane_button_speech(ID_FAV, false, pane_fav(pane), KO.load(Ordering::Relaxed)), say);
    }
}

pub(crate) unsafe fn toggle_fav(i: usize) {
    app(|a| {
        let path = a.s.paths[i].clone();
        if a.s.is_fav(&path) {
            a.s.favs.retain(|f| !same_dir(f, &path));
        } else if !path.is_empty() {
            a.s.favs.push(path);
        }
    });
    repaint_fav_buttons();
}

// Ctrl+Shift+B: toggle_fav on pane i, then the status bar says which way it went (a beep when there's no folder)
pub(crate) unsafe fn fav_key(i: usize) {
    let (path, was) = app(|a| {
        let p = a.s.paths[i].clone();
        let was = a.s.is_fav(&p);
        (p, was)
    });
    if path.is_empty() {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    toggle_fav(i);
    let name = short_name(&path);
    let note = match (KO.load(Ordering::Relaxed), was) {
        (true, false) => format!("즐겨찾기에 추가함: {name}"),
        (true, true) => format!("즐겨찾기에서 뺌: {name}"),
        (false, false) => format!("Added to favourites: {name}"),
        (false, true) => format!("Removed from favourites: {name}"),
    };
    app(|x| {
        x.note = Some((note, Instant::now() + Duration::from_secs(3)));
        x.lost = 0;
    });
    update_status();
}

// A plain 1 … 9 (number pad too) in the favourites list: the row it opens, None past the list or with a modifier
pub(crate) fn fav_digit(vk: VIRTUAL_KEY, n: usize, ctrl: bool, alt: bool, shift: bool) -> Option<usize> {
    if ctrl || alt || shift {
        return None;
    }
    let k = match vk.0 {
        v if (VK_1.0..=VK_9.0).contains(&v) => v - VK_1.0,
        v if (VK_NUMPAD1.0..=VK_NUMPAD9.0).contains(&v) => v - VK_NUMPAD1.0,
        _ => return None,
    } as usize;
    (k < n).then_some(k)
}

fn is_digit_key(vk: VIRTUAL_KEY) -> bool {
    (VK_1.0..=VK_9.0).contains(&vk.0) || (VK_NUMPAD1.0..=VK_NUMPAD9.0).contains(&vk.0)
}

pub(crate) struct FavGeo {
    pub(crate) w: i32,
    pub(crate) h: i32,
    pub(crate) rows: Vec<(RECT, RECT)>, // (row, remove ✕) of the rows on screen
    pub(crate) first: usize,            // favourite in rows[0]
    pub(crate) n: usize,                // all favourites
    pub(crate) bar: Option<RECT>,       // scroll thumb in the right margin, only when some rows are hidden
    pub(crate) import: Option<RECT>,    // the empty list's "Import from Explorer's Quick access" row, under its note
}

// At most max_h tall (at least one row); rows[j] is favourite first + j, first = top kept so no row is left empty.
pub(crate) fn fav_geo(n: usize, top: usize, max_h: i32, dpi: i32) -> FavGeo {
    let s = |v: i32| v * dpi / 96;
    let (pad, rh, w) = (s(6), s(40), s(380));
    let vis = if n == 0 { 0 } else { (((max_h - 2 * pad) / rh).max(1) as usize).min(n) };
    let first = top.min(n - vis);
    let rows = (0..vis as i32)
        .map(|k| {
            let row = RECT { left: pad, top: pad + k * rh, right: w - pad, bottom: pad + (k + 1) * rh };
            (row, RECT { left: row.right - s(32), ..row })
        })
        .collect();
    // empty: the note, then the import row
    let h = 2 * pad + if n == 0 { 2 } else { vis } as i32 * rh;
    let import = (n == 0).then(|| RECT { left: pad, top: pad + rh, right: w - pad, bottom: pad + 2 * rh });
    let bar = (vis < n).then(|| {
        let (t, b) = (pad, h - pad);
        let th = ((b - t) * vis as i32 / n as i32).max(s(16));
        let y = t + (b - t - th) * first as i32 / (n - vis) as i32;
        RECT { left: w - s(5), top: y, right: w - s(2), bottom: y + th }
    });
    FavGeo { w, h, rows, first, n, bar, import }
}

pub(crate) fn fav_geo_now() -> FavGeo {
    app(|a| fav_geo(a.s.favs.len(), a.fav_top, a.fav_max_h, a.dpi))
}

// The top that brings favourite k into view, moving as little as possible.
pub(crate) fn fav_scroll_to(top: usize, k: usize, vis: usize, n: usize) -> usize {
    let t = if k < top { k } else if k >= top + vis { k + 1 - vis.min(k + 1) } else { top };
    t.min(n.saturating_sub(vis))
}

// (height limit, opens above ★): below unless the list doesn't fit there, below holds fewer than three rows and above is roomier.
pub(crate) fn fav_room(full_h: i32, below: i32, above: i32, three_h: i32) -> (i32, bool) {
    if full_h > below && below < three_h && above > below { (above, true) } else { (below, false) }
}

// A mouse press on a row: a drag once it passes the system threshold (never from ✕)
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct FavPress {
    pub(crate) from: usize,
    pub(crate) on_x: bool,
    pub(crate) x0: i32,
    pub(crate) y0: i32,
    pub(crate) live: bool,
    pub(crate) slot: Option<usize>, // drop line while dragging (None outside the list); drawing only
}

#[derive(PartialEq, Debug)]
pub(crate) enum Release {
    None,
    Move(usize, usize), // (row, slot)
    Open(usize),
    Remove(usize),
}

// The gap a drop at y lands in: the rows whose middle is above y, counted in the whole list (0..=n).
pub(crate) fn fav_slot(g: &FavGeo, y: i32) -> usize {
    g.first + g.rows.iter().filter(|(r, _)| (r.top + r.bottom) / 2 < y).count()
}

// Moves v[from] into gap `slot` (0..=len); the new index, or None when either is out of range.
pub(crate) fn move_fav(v: &mut Vec<String>, from: usize, slot: usize) -> Option<usize> {
    if from >= v.len() || slot > v.len() {
        return None;
    }
    let to = slot - usize::from(slot > from);
    let f = v.remove(from);
    v.insert(to, f);
    Some(to)
}

// Outside the list nothing happens; a drag drops at the release y; a click needs press and release on the same spot.
pub(crate) fn fav_release(p: Option<FavPress>, inside: bool, hit: Option<(usize, bool)>, slot: usize) -> Release {
    match p {
        Some(p) if inside && p.live => Release::Move(p.from, slot),
        Some(p) if inside && hit == Some((p.from, p.on_x)) => if p.on_x { Release::Remove(p.from) } else { Release::Open(p.from) },
        _ => Release::None,
    }
}

// Plain Alt+↑/↓ moves the highlighted favourite one row
pub(crate) fn fav_step(vk: VIRTUAL_KEY, ctrl: bool, alt: bool, shift: bool) -> Option<i32> {
    match vk {
        VK_UP | VK_DOWN if alt && !ctrl && !shift => Some(if vk == VK_UP { -1 } else { 1 }),
        _ => None,
    }
}

pub(crate) const FAV_EMPTY: (&str, &str) = ("No favourites yet · add one with ☆+ or Ctrl+Shift+B", "즐겨찾기가 없습니다 · ☆+ 또는 Ctrl+Shift+B로 추가");
// the empty list's action row (Enter or a click), as a browser's first-run "Import bookmarks from another browser"
pub(crate) const FAV_IMPORT: (&str, &str) = ("Import from Explorer's Quick access · Enter", "탐색기 빠른 액세스에서 가져오기 · Enter");
pub(crate) const FAV_IMPORT_SUB: (&str, &str) = ("Folders pinned there, and frequent ones if shown", "고정한 폴더(켜 두었다면 자주 사용하는 폴더도)");

// Folders found elsewhere onto the end of favs, in their order: a trailing \ dropped (not a root's) so ☆ and is_fav
// match the pane's path, line breaks (the saved list's separator) and ones already there left out. How many went in.
pub(crate) fn add_favs(favs: &mut Vec<String>, found: Vec<String>) -> usize {
    let n0 = favs.len();
    for p in found {
        let p = if p.len() > 3 { p.trim_end_matches('\\') } else { p.as_str() }.to_string();
        if !p.is_empty() && !p.contains(['\r', '\n']) && !favs.iter().any(|f| same_dir(f, &p)) {
            favs.push(p);
        }
    }
    favs.len() - n0
}

// What a screen reader hears for the whole list: the count and the keys, or the empty list's note as drawn.
pub(crate) fn fav_list_speech(n: usize, ko: bool) -> String {
    match (n, ko) {
        (0, true) => format!("{} · Enter로 탐색기 빠른 액세스의 폴더 가져오기", FAV_EMPTY.1),
        (0, false) => format!("{} · Enter imports the folders in Explorer's Quick access", FAV_EMPTY.0),
        (n, true) => format!("즐겨찾기, {n}개 · ↑/↓로 고르기, Enter 열기, 1~9 바로 열기, Del 빼기"),
        (1, false) => "Favourites, 1 folder · ↑/↓ to pick, Enter opens, 1 … 9 opens that one, Del removes".to_string(),
        (n, false) => format!("Favourites, {n} folders · ↑/↓ to pick, Enter opens, 1 … 9 opens that one, Del removes"),
    }
}

// The row k of n the keys are on: "Documents, C:\Users\me\Documents, 2/5"; a shell place by its name alone.
pub(crate) fn fav_speech(path: &str, k: usize, n: usize, ko: bool) -> String {
    match shell_place(path, ko) {
        Some(place) => format!("{place}, {}/{n}", k + 1),
        // another "::{GUID}" place (This PC): its short name alone, the GUID isn't read out
        None if path.starts_with("::") => format!("{}, {}/{n}", short_name(path), k + 1),
        None => format!("{}, {path}, {}/{n}", short_name(path), k + 1),
    }
}

// The favourite the active pane is in now (its first one when listed twice): marked in the list, said with its row.
pub(crate) fn fav_here(favs: &[String], here: &str) -> Option<usize> {
    if here.is_empty() {
        return None;
    }
    favs.iter().position(|f| same_dir(f, here))
}

pub(crate) const FAV_HERE_NOTE: (&str, &str) = (", current folder", ", 지금 폴더");

// Where a11y_caret goes: from the start of the highlighted row's text (the empty list's import row is always Enter's
// target). None: no highlight, or scrolled out of view.
pub(crate) fn fav_caret(g: &FavGeo, hot: Option<usize>, dpi: i32) -> Option<RECT> {
    let row = match g.import {
        Some(r) => r,
        None => g.rows.get(hot?.checked_sub(g.first)?)?.0,
    };
    Some(RECT { left: row.left + 43 * dpi / 96, ..row }) // past the digit and the icon
}

unsafe fn fav_place_caret(h: HWND) {
    let (hot, dpi) = app(|a| (a.fav_hot.map(|(k, _)| k), a.dpi));
    a11y_caret(h, fav_caret(&fav_geo_now(), hot, dpi));
}

// The popup's name follows the highlighted row (Enter / Del's target), else the whole list; said out loud, and the
// caret moved, only when the keys moved it, the mouse's highlight just keeps it right.
unsafe fn fav_tell(h: HWND, say: bool) {
    let (row, n, here) = app(|a| {
        let here = fav_here(&a.s.favs, &a.s.paths[a.s.active]);
        (a.fav_hot.and_then(|(k, _)| Some((k, a.s.favs.get(k)?.clone()))), a.s.favs.len(), here)
    });
    let ko = KO.load(Ordering::Relaxed);
    let name = row.map_or_else(
        || fav_list_speech(n, ko),
        |(k, p)| fav_speech(&p, k, n, ko) + if here == Some(k) { tr2(FAV_HERE_NOTE) } else { "" },
    );
    a11y_say(h, &name, say);
    if say {
        fav_place_caret(h);
    }
}

thread_local! {
    // Ctrl was down when the list came up (Ctrl+B): no new tab from it until it is let go (tab_intent)
    static FAV_CTRL: Cell<bool> = const { Cell::new(false) };
    // a middle button pressed on a row: opens it behind (fav_release) when let go on the same row
    static FAV_MID: Cell<Option<FavPress>> = const { Cell::new(None) };
    // when this popup imported Quick access: a held Enter's repeats and a double-click's second click then open nothing
    static FAV_IMPORTED: Cell<Option<Instant>> = const { Cell::new(None) };
}

// The popup sized to the list in place, redrawn, and the ☆ buttons with it.
unsafe fn fav_refit(h: HWND) {
    let g = fav_geo_now();
    let mut wr = RECT::default();
    _ = GetWindowRect(h, &mut wr);
    // opened above ★: grow or shrink toward the top so the bottom stays by the button
    let y = app(|a| a.fav_above).map_or(wr.top, |b| b - g.h);
    _ = SetWindowPos(h, None, wr.left, y, g.w, g.h, SWP_NOZORDER | SWP_NOACTIVATE);
    _ = InvalidateRect(Some(h), None, false);
    repaint_fav_buttons();
}

// The empty list's import row: Explorer's Quick access folders become favourites, none opened or checked (an
// offline drive can't stall it); nothing is lit afterwards, so Enter has to be pressed again to open one.
unsafe fn import_quick(h: HWND) {
    let old = SetCursor(LoadCursorW(None, IDC_WAIT).ok());
    let found = quick_folders();
    SetCursor(Some(old));
    let ko = KO.load(Ordering::Relaxed);
    let n = app(|a| {
        (a.fav_hot, a.fav_top) = (None, 0);
        add_favs(&mut a.s.favs, found)
    });
    if n == 0 {
        warn(if ko { "탐색기 빠른 액세스에 고정·자주 사용하는 폴더가 없음" } else { "No pinned or frequent folders in Explorer's Quick access" }.into());
        return;
    }
    FAV_IMPORTED.set(Some(Instant::now()));
    let note = match (ko, n) {
        (true, _) => format!("즐겨찾기 {n}개를 가져옴 · Del로 빼기"),
        (false, 1) => "Imported 1 favourite · Del removes it".to_string(),
        (false, _) => format!("Imported {n} favourites · Del removes one"),
    };
    app(|x| {
        x.note = Some((note, Instant::now() + Duration::from_secs(5)));
        x.lost = 0;
    });
    update_status();
    fav_refit(h);
    fav_tell(h, true);
}

pub(crate) unsafe fn open_favs() {
    let (main, dpi, open, closed, n) = app(|a| (a.main, a.dpi, a.fav_popup, a.fav_closed, a.s.favs.len()));
    // a click on the button first deactivates (closes) the popup; don't reopen it right away
    if !open.0.is_null() || closed.is_some_and(|t| t.elapsed().as_millis() < 300) {
        return;
    }
    let mut rc = RECT::default();
    if let Ok(b) = GetDlgItem(Some(main), ID_TB_FAV) {
        _ = GetWindowRect(b, &mut rc);
    }
    // fit the work area: below ★ as before, above it when below is cramped, scrolling when even that is short
    // (the ★ button's monitor, not the window's: a window spanning two screens may have ★ on the smaller share)
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let mon = if rc.right > rc.left { MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST) } else { MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST) };
    let work = if GetMonitorInfoW(mon, &mut mi).as_bool() && mi.rcWork.bottom > mi.rcWork.top {
        mi.rcWork
    } else {
        RECT { left: rc.left, top: i32::MIN / 4, right: i32::MAX / 4, bottom: i32::MAX / 4 } // no monitor info: no limit
    };
    let gap = 6 * dpi / 96;
    let (below, above) = (work.bottom - (rc.bottom + gap), rc.top - gap - work.top);
    let (max_h, up) = fav_room(fav_geo(n, 0, i32::MAX, dpi).h, below, above, fav_geo(3, 0, i32::MAX, dpi).h);
    let g = fav_geo(n, 0, max_h, dpi);
    let y = if up { rc.top - gap - g.h } else { rc.bottom + gap };
    let y = y.min(work.bottom - g.h).max(work.top);
    let x = rc.left.min(work.right - g.w).max(work.left);
    let prev = GetFocus();
    FAV_CTRL.set(GetKeyState(VK_CONTROL.0 as i32) < 0);
    FAV_MID.set(None);
    FAV_IMPORTED.set(None);
    app(|a| {
        (a.fav_hot, a.fav_prev, a.fav_top, a.fav_wheel) = (None, prev, 0, 0);
        (a.fav_max_h, a.fav_above) = (max_h, up.then_some(y + g.h));
    });
    // hidden until a screen reader has its role and name, so the first thing it reads is the list
    let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, w!("GridsFav"), w!(""), WS_POPUP, x, y, g.w, g.h, Some(main), None, None, None) else {
        return;
    };
    popup_chrome(h);
    a11y_role(h, ROLE_SYSTEM_LIST);
    a11y_name(h, Some(&fav_list_speech(n, KO.load(Ordering::Relaxed))));
    _ = ShowWindow(h, SW_SHOW);
    app(|a| a.fav_popup = h);
}

pub(crate) unsafe fn paint_favs(h: HWND) {
    let (favs, hot, press, accent, dpi, font, small, icon_font, icons, here) = app(|a| {
        // each place's icon from what this run already knows, as the Ctrl+G menu: no folder is read (a NAS that
        // doesn't answer can't stall the list)
        let icons: Vec<i32> = a.s.favs.iter().map(|f| menu_icon_of(a, f, -1)).collect();
        let here = fav_here(&a.s.favs, &a.s.paths[a.s.active]);
        (a.s.favs.clone(), a.fav_hot, a.fav_press, a.s.accent_now(), a.dpi, a.font, a.small_font, a.icon_font, icons, here)
    });
    // outside app(): the shell may send messages back
    let ilist = if icons.iter().any(|&n| n >= 0) { small_ilist() } else { None };
    // dragging: the dragged row stays lit whatever the keys did
    let hot = press.filter(|p| p.live).map_or(hot, |p| Some((p.from, false)));
    let g = fav_geo_now();
    let s = |v: i32| v * dpi / 96;
    buffered(h, |dc, rc| {
        fill(dc, rc, pal().card);
        frame(dc, rc, 1, pal().line);
        // empty: the note, then the import row, always lit as Enter's target, its icon in the selection colour
        if let Some(row) = g.import {
            text(dc, RECT { bottom: row.top, ..rc }, tr2(FAV_EMPTY), font, pal().sub, DT_CENTER);
            fill(dc, row, pal().pill);
            let icon = RECT { left: row.left + s(15), right: row.left + s(37), ..row };
            text(dc, icon, "\u{E896}", icon_font, accent_ink(accent, pal().pill, pal().text), DT_CENTER);
            let line = |top: i32, hgt: i32| RECT { left: icon.right + s(6), right: row.right - s(8), top, bottom: top + hgt };
            text(dc, line(row.top + s(3), s(19)), tr2(FAV_IMPORT), font, pal().text, DT_LEFT);
            text(dc, line(row.top + s(21), s(16)), tr2(FAV_IMPORT_SUB), small, pal().sub, DT_LEFT);
        }
        if let Some(bar) = g.bar {
            fill(dc, bar, pal().line);
        }
        for (j, (f, (row, remove))) in favs.iter().skip(g.first).zip(&g.rows).enumerate() {
            let k = g.first + j;
            if hot.is_some_and(|(i, _)| i == k) {
                fill(dc, *row, pal().pill);
                let x_on = hot == Some((k, true));
                text(dc, *remove, "\u{E711}", icon_font, if x_on { pal().text } else { pal().sub }, DT_CENTER);
            }
            // the digit that opens it (the first nine, counted in the whole list); every row keeps the same indent
            if k < 9 {
                text(dc, RECT { left: row.left + s(2), right: row.left + s(15), ..*row }, &(k + 1).to_string(), small, pal().sub, DT_CENTER);
            }
            // the active pane's folder: a short bar in the selection colour in the left margin, as Explorer's and
            // Finder's sidebars mark where you are
            if here == Some(k) {
                round_fill(dc, fav_here_bar(*row, dpi), s(2), accent, pal().card);
            }
            // its own icon (drive, This PC, Recycle Bin, a folder seen this run), else the font's folder as before
            let icon = RECT { left: row.left + s(15), right: row.left + s(37), ..*row };
            let drew = match (&ilist, icons.get(k).copied().unwrap_or(-1)) {
                (Some(l), n) if n >= 0 => shell_icon(dc, l, n, fav_icon_rect(icon, s(16))),
                _ => false,
            };
            if !drew {
                text(dc, icon, "\u{E8B7}", icon_font, pal().sub, DT_CENTER);
            }
            let line = |top: i32, hgt: i32| RECT { left: icon.right + s(6), right: remove.left - s(4), top, bottom: top + hgt };
            text(dc, line(row.top + s(3), s(19)), &short_name(f), font, pal().text, DT_LEFT);
            text(dc, line(row.top + s(21), s(16)), f, small, pal().sub, DT_LEFT | DT_PATH_ELLIPSIS);
        }
        // where the drop lands; none in its own place or outside the list (a cancel)
        if let Some((from, Some(slot))) = press.filter(|p| p.live).map(|p| (p.from, p.slot)) {
            let vis = g.rows.len();
            if slot != from && slot != from + 1 && vis > 0 && slot >= g.first && slot <= g.first + vis {
                let j = slot - g.first; // the gap on screen
                let (row, _) = g.rows[j.min(vis - 1)];
                let y = if j < vis { row.top } else { row.bottom };
                fill(dc, RECT { top: y - s(1), bottom: y - s(1) + s(2), ..row }, accent);
            }
        }
    });
}

// A px square in the middle of a row's icon cell.
pub(crate) fn fav_icon_rect(cell: RECT, px: i32) -> RECT {
    let (x, y) = ((cell.left + cell.right - px) / 2, (cell.top + cell.bottom - px) / 2);
    RECT { left: x, top: y, right: x + px, bottom: y + px }
}

// The "you are here" bar of `row`: in the popup's left margin, clear of its 1 px border and of the row's own shade.
pub(crate) fn fav_here_bar(row: RECT, dpi: i32) -> RECT {
    let s = |v: i32| v * dpi / 96;
    let mid = (row.top + row.bottom) / 2;
    RECT { left: s(2), top: mid - s(8), right: s(5), bottom: mid + s(8) }
}

pub(crate) fn fav_hit(g: &FavGeo, x: i32, y: i32) -> Option<(usize, bool)> {
    let inside = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    g.rows.iter().position(|(row, _)| inside(row)).map(|j| (g.first + j, inside(&g.rows[j].1)))
}

pub(crate) extern "system" fn fav_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let g = fav_geo_now();
        let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
        let step = if msg == WM_SYSKEYDOWN { fav_step(VIRTUAL_KEY(wp.0 as u16), down(VK_CONTROL), down(VK_MENU), down(VK_SHIFT)) } else { None };
        // under capture x / y can be negative or past the edge
        let inside = |x: i32, y: i32| {
            let mut rc = RECT::default();
            _ = GetClientRect(h, &mut rc);
            x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom
        };
        let cancel = || {
            app(|a| a.fav_press = None);
            if GetCapture() == h {
                _ = ReleaseCapture();
            }
            _ = InvalidateRect(Some(h), None, false);
        };
        let moved = |to: Option<usize>| {
            if let Some(to) = to {
                app(|a| (a.fav_hot, a.fav_top) = (Some((to, false)), fav_scroll_to(g.first, to, g.rows.len(), g.n)));
            }
            _ = InvalidateRect(Some(h), None, false);
        };
        // behind (Ctrl+Enter, Ctrl+click, middle click), the list stays for the next one; else it goes first
        let open_as = |k: usize, (how, off): (Open, bool)| {
            let (i, path) = app(|a| (a.s.active, a.s.favs[k].clone()));
            if how == Open::Behind {
                open_folder_as(i, &path, how, off);
                return;
            }
            _ = DestroyWindow(h);
            open_folder_as(i, &path, how, off);
            focus_view(i);
        };
        let mods = |ctrl: bool, shift: bool| pick_intent(ctrl, shift, FAV_CTRL.get());
        match msg {
            WM_PAINT => paint_favs(h),
            WM_SETFOCUS => fav_place_caret(h),
            WM_KILLFOCUS => a11y_caret_off(),
            // Ctrl let go: from now on it means a new tab
            WM_KEYUP if wp.0 == VK_CONTROL.0 as usize => FAV_CTRL.set(false),
            // middle click on a row: behind, as a browser's on a link (not mid-drag, not on ✕)
            WM_MBUTTONDOWN => {
                let (x, y) = xy(lp);
                let hit = fav_hit(&g, x, y).filter(|_| app(|a| a.fav_press.is_none()));
                FAV_MID.set(hit.map(|(k, on_x)| FavPress { from: k, on_x, x0: x, y0: y, live: false, slot: None }));
            }
            WM_MBUTTONUP => {
                let (x, y) = xy(lp);
                let release = fav_release(FAV_MID.take(), inside(x, y), fav_hit(&g, x, y), fav_slot(&g, y));
                if let (Release::Open(k), false) = (release, app(|a| a.fav_press.is_some())) {
                    open_as(k, pick_intent(true, false, false));
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            // the import click's double-click partner would open the row that just appeared under it
            WM_LBUTTONDOWN if FAV_IMPORTED.get().is_some_and(|t| t.elapsed().as_millis() < GetDoubleClickTime() as u128) => {}
            WM_LBUTTONDOWN => {
                let (x, y) = xy(lp);
                if let Some((k, on_x)) = fav_hit(&g, x, y) {
                    app(|a| (a.fav_hot, a.fav_press) = (Some((k, on_x)), Some(FavPress { from: k, on_x, x0: x, y0: y, live: false, slot: None })));
                    SetCapture(h);
                    fav_tell(h, false);
                }
            }
            WM_MOUSEMOVE => {
                let (x, y) = xy(lp);
                if let Some(mut p) = app(|a| a.fav_press) {
                    let far = (x - p.x0).abs() > GetSystemMetrics(SM_CXDRAG) || (y - p.y0).abs() > GetSystemMetrics(SM_CYDRAG);
                    p.live |= !p.on_x && far;
                    if p.live {
                        p.slot = inside(x, y).then(|| fav_slot(&g, y));
                    }
                    if app(|a| std::mem::replace(&mut a.fav_press, Some(p))) != Some(p) {
                        _ = InvalidateRect(Some(h), None, false);
                    }
                    return LRESULT(0);
                }
                let hot = fav_hit(&g, x, y);
                if app(|a| std::mem::replace(&mut a.fav_hot, hot)) != hot {
                    _ = InvalidateRect(Some(h), None, false);
                    fav_tell(h, false);
                }
            }
            WM_CAPTURECHANGED => cancel(),
            WM_MOUSEWHEEL => {
                let press = app(|a| a.fav_press);
                if g.rows.len() >= g.n || press.is_some_and(|p| !p.live) {
                    return LRESULT(0); // nothing hidden, or a click still on its row
                }
                let notches = app(|a| wheel_notches(&mut a.fav_wheel, (wp.0 >> 16) as i16 as i32));
                let top = (g.first as i32 - notches * 3).clamp(0, (g.n - g.rows.len()) as i32) as usize;
                app(|a| a.fav_top = top);
                let g = fav_geo_now();
                let mut pt = POINT::default();
                _ = GetCursorPos(&mut pt);
                _ = ScreenToClient(h, &mut pt);
                if let Some(mut p) = press {
                    // dragging: the dragged favourite stays, the drop gap follows the rows under the cursor
                    p.slot = inside(pt.x, pt.y).then(|| fav_slot(&g, pt.y));
                    app(|a| a.fav_press = Some(p));
                } else {
                    // a highlight scrolled out of view is no target for Enter / Del
                    let shown = |k: usize| k >= g.first && k < g.first + g.rows.len();
                    let hot = if inside(pt.x, pt.y) { fav_hit(&g, pt.x, pt.y) } else { app(|a| a.fav_hot).filter(|&(k, _)| shown(k)) };
                    app(|a| a.fav_hot = hot);
                    fav_tell(h, false);
                }
                _ = InvalidateRect(Some(h), None, false);
            }
            WM_SYSKEYDOWN if step.is_some() => {
                let (cur, pressing) = app(|a| (a.fav_hot.map(|(k, _)| k), a.fav_press.is_some()));
                if let (Some(k), false) = (cur, pressing) {
                    // the gap above the previous row / below the next one; nothing past either end
                    let slot = if step == Some(-1) { k.checked_sub(1) } else { Some(k + 2) };
                    if let Some(to) = slot.and_then(|s| app(|a| move_fav(&mut a.s.favs, k, s))) {
                        moved(Some(to));
                        fav_tell(h, true);
                    }
                }
            }
            WM_LBUTTONUP | WM_KEYDOWN => {
                // ✕ / Del: drop it and shrink the list in place
                // Del keeps a highlight on the row that took its place, scrolled into view; ✕ leaves it to the mouse
                let remove = |k: usize, keys: bool| {
                    let n = app(|a| {
                        a.s.favs.remove(k);
                        a.s.favs.len()
                    });
                    let g0 = fav_geo_now(); // first already pulled back so no row is left empty
                    let hot = (keys && n > 0).then(|| k.min(n - 1));
                    let top = hot.map_or(g0.first, |k| fav_scroll_to(g0.first, k, g0.rows.len(), n));
                    app(|a| (a.fav_hot, a.fav_top) = (hot.map(|k| (k, false)), top));
                    fav_refit(h);
                    fav_tell(h, keys); // the row that took its place, or the empty list's note
                };
                let open = |k: usize| open_as(k, (Open::Here, false));
                if msg == WM_LBUTTONUP {
                    let p = app(|a| a.fav_press.take());
                    if GetCapture() == h {
                        _ = ReleaseCapture();
                    }
                    let (x, y) = xy(lp);
                    if g.import.is_some_and(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom) {
                        import_quick(h);
                        return LRESULT(0);
                    }
                    match fav_release(p, inside(x, y), fav_hit(&g, x, y), fav_slot(&g, y)) {
                        Release::Move(from, slot) => {
                            moved(app(|a| move_fav(&mut a.s.favs, from, slot)));
                            fav_tell(h, false);
                        }
                        // Ctrl+click: behind, Ctrl+Shift+click: in front (the button message's own key state)
                        Release::Open(k) => open_as(k, mods(wp.0 & MK_CONTROL.0 as usize != 0, wp.0 & MK_SHIFT.0 as usize != 0)),
                        Release::Remove(k) => remove(k, false),
                        Release::None => _ = InvalidateRect(Some(h), None, false),
                    }
                    return LRESULT(0);
                }
                let (n, cur, pressing) = app(|a| (a.s.favs.len(), a.fav_hot.map(|(k, _)| k), a.fav_press.is_some()));
                match VIRTUAL_KEY(wp.0 as u16) {
                    // Esc mid-press drops the drag, the list stays
                    VK_ESCAPE if pressing => cancel(),
                    VK_ESCAPE => {
                        let (main, prev, active, kbd) = app(|a| (a.main, a.fav_prev, a.s.active, a.tb_kbd));
                        _ = DestroyWindow(h);
                        let fav_btn = GetDlgItem(Some(main), ID_TB_FAV).unwrap_or_default();
                        // opened from the toolbar keys (F6, Enter): back to the button, as the layout / load popups
                        if !prev.0.is_null() && IsWindow(Some(prev)).as_bool() && IsWindowVisible(prev).as_bool() && (prev != fav_btn || kbd) {
                            _ = SetFocus(Some(prev));
                        } else {
                            focus_view(active);
                        }
                    }
                    // the empty list's import row (a held Enter that opened the list doesn't run it)
                    VK_RETURN if n == 0 && lp.0 & (1 << 30) == 0 => import_quick(h),
                    _ if n == 0 || pressing => {}
                    // 1 … 9: that row at once, as the ⇄ menu's digits; held, the repeats stay out of the pane's type-to-find
                    k if is_digit_key(k) => {
                        let (c, al, sh) = (down(VK_CONTROL), down(VK_MENU), down(VK_SHIFT));
                        match fav_digit(k, n, c, al, sh) {
                            Some(j) => {
                                app(|x| x.held = Some(k.0));
                                open(j);
                            }
                            None if !(c || al || sh) => _ = MessageBeep(MB_ICONWARNING), // past the list
                            None => {}
                        }
                    }
                    k @ (VK_DOWN | VK_UP | VK_HOME | VK_END) => {
                        let next = match k {
                            VK_HOME => 0,
                            VK_END => n - 1,
                            VK_DOWN => cur.map_or(0, |k| (k + 1) % n),
                            _ => cur.map_or(n - 1, |k| (k + n - 1) % n),
                        };
                        app(|a| (a.fav_hot, a.fav_top) = (Some((next, false)), fav_scroll_to(g.first, next, g.rows.len(), n)));
                        _ = InvalidateRect(Some(h), None, false);
                        fav_tell(h, true);
                    }
                    // Ctrl+Enter: behind, the list stays, so a held one's repeats would add a tab each; Ctrl+Shift+Enter: in front
                    VK_RETURN => {
                        let how = mods(down(VK_CONTROL), down(VK_SHIFT));
                        let repeat = lp.0 & (1 << 30) != 0;
                        // just imported: the Enter that did it, still held, opens nothing
                        if let Some(k) = cur.filter(|_| !(repeat && (how.0 == Open::Behind || FAV_IMPORTED.get().is_some()))) {
                            // in front: the list closes, so a held Enter's repeats stay out of the new tab's list
                            if how.0 == Open::Front {
                                app(|x| x.held = Some(VK_RETURN.0));
                            }
                            open_as(k, how);
                        }
                    }
                    VK_DELETE => if let Some(k) = cur { remove(k, true) },
                    _ => {}
                }
            }
            WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => {
                app(|a| a.fav_press = None);
                _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            WM_DESTROY => {
                a11y_clear(h);
                app(|a| (a.fav_popup, a.fav_closed) = (HWND::default(), Some(Instant::now())));
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

// ---------- favourites pinned to Explorer's Quick access (View > Windows integration) ----------
// So Explorer and other apps' Open / Save dialogs list them too. Only what Grids pinned itself (Session::qa_pins,
// noted once Quick access really lists it) is ever unpinned. Drive paths only: a share's pin couldn't be checked.

pub(crate) const WM_QUICK_PINS: u32 = WM_APP + 82; // from the worker: what it did is in QUICK_JOB

struct QuickJob {
    busy: bool,               // the worker runs, one at a time
    failed: bool,             // a folder that is there couldn't be pinned
    got: Vec<(bool, String)>, // done and checked: (pinned / unpinned, path)
}

static QUICK_JOB: Mutex<QuickJob> = Mutex::new(QuickJob { busy: false, failed: false, got: Vec::new() });

fn quick_job() -> std::sync::MutexGuard<'static, QuickJob> {
    QUICK_JOB.lock().unwrap_or_else(|e| e.into_inner())
}

thread_local! {
    // (on, favourites) last worked on, and whether the failure note went up (once a run)
    static QUICK_LAST: RefCell<Option<(bool, Vec<String>)>> = const { RefCell::new(None) };
    static QUICK_TOLD: Cell<bool> = const { Cell::new(false) };
}

/// (to unpin, to pin): Grids' own pins no longer wanted, and favourites on a drive that aren't its pins yet
/// (the worker leaves those Quick access lists already).
pub(crate) fn quick_pin_plan(favs: &[String], ours: &[String], on: bool) -> (Vec<String>, Vec<String>) {
    let has = |list: &[String], p: &str| list.iter().any(|q| same_dir(q, p));
    let unpin = ours.iter().filter(|p| !(on && has(favs, p))).cloned().collect();
    let pin = favs.iter().filter(|p| on && drive_path(p) && !has(ours, p)).cloned().collect();
    (unpin, pin)
}

/// How Quick access has a folder now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Quick {
    Gone,
    Frequent, // listed only as a folder used often
    Pinned,   // or listed, and Windows doesn't say which
}

/// A pin is Grids' own only when the folder wasn't listed at all before and is pinned after.
pub(crate) fn pin_ours(before: Quick, after: Quick) -> bool {
    before == Quick::Gone && after == Quick::Pinned
}

/// From autosave: pins and unpins when the switch or the favourites changed. What failed waits for the next change.
pub(crate) unsafe fn sync_quick_pins() {
    let (key, ours, main) = app(|a| ((a.s.fav_quick, a.s.favs.clone()), a.s.qa_pins.clone(), a.main.0 as usize));
    if QUICK_LAST.with_borrow(|l| l.as_ref() == Some(&key)) || quick_job().busy {
        return;
    }
    let (unpin, pin) = quick_pin_plan(&key.1, &ours, key.0);
    QUICK_LAST.set(Some(key));
    if unpin.is_empty() && pin.is_empty() {
        return;
    }
    quick_job().busy = true;
    if std::thread::Builder::new().spawn(move || quick_worker(main, unpin, pin)).is_err() {
        quick_job().busy = false;
    }
}

fn quick_worker(main: usize, unpin: Vec<String>, pin: Vec<String>) {
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        // told one by one: closing meanwhile loses at most the note of the one at hand (which then stays pinned)
        let tell = |pinned: bool, p: String| {
            quick_job().got.push((pinned, p));
            _ = PostMessageW(Some(HWND(main as _)), WM_QUICK_PINS, WPARAM(0), LPARAM(0));
        };
        for p in unpin {
            if quick_unpin(&p) {
                tell(false, p);
            }
        }
        for p in pin {
            match quick_pin(&p) {
                Some(true) => tell(true, p),
                Some(false) => quick_job().failed = true,
                None => {}
            }
        }
        if com {
            CoUninitialize();
        }
        quick_job().busy = false;
        _ = PostMessageW(Some(HWND(main as _)), WM_QUICK_PINS, WPARAM(0), LPARAM(0));
    }
}

/// What the worker did so far goes into qa_pins, and with the next save into grids.ini.
pub(crate) unsafe fn quick_pins_in() {
    let got = std::mem::take(&mut quick_job().got);
    app(|a| {
        for (pinned, p) in got {
            a.s.qa_pins.retain(|q| !same_dir(q, &p));
            if pinned {
                a.s.qa_pins.push(p);
            }
        }
    });
}

pub(crate) unsafe fn quick_pins_msg() {
    quick_pins_in();
    let failed = std::mem::take(&mut quick_job().failed);
    if failed && !QUICK_TOLD.replace(true) {
        set_note(tr("Some favourites couldn't be pinned to Explorer's Quick access", "일부 즐겨찾기를 탐색기 빠른 액세스에 고정하지 못함").into());
    }
}

// None: Quick access can't be listed.
unsafe fn quick_look(path: &str) -> Option<Quick> {
    let mut now = Quick::Gone;
    quick_each(|sf, child, p| {
        if now != Quick::Pinned && same_dir(&p, path) {
            let mut key = PROPERTYKEY::default();
            let pinned = PSGetPropertyKeyFromName(w!("System.Home.IsPinned"), &mut key)
                .and_then(|_| SHCreateItemWithParent::<_, IShellItem2>(None, sf, child))
                .and_then(|it| it.GetBool(&key));
            now = if pinned.is_ok_and(|b| !b.as_bool()) { Quick::Frequent } else { Quick::Pinned };
        }
    })?;
    Some(now)
}

// Looks again every 0.1 s until `done`, about 2 s at most; messages keep moving, as the shell may finish on this thread.
unsafe fn quick_wait(path: &str, done: impl Fn(Quick) -> bool) -> Option<Quick> {
    for _ in 0..20 {
        let now = quick_look(path)?;
        if done(now) {
            return Some(now);
        }
        let until = Instant::now() + Duration::from_millis(100);
        loop {
            let left = until.saturating_duration_since(Instant::now()).as_millis() as u32;
            if left == 0 {
                break;
            }
            MsgWaitForMultipleObjectsEx(None, left, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
    quick_look(path)
}

// Run to the end before returning, and no error boxes from this background thread (the CMIC_MASK_ flags are these).
const QUIET_VERB: u32 = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;

// Some(true): pinned by Grids. None: left alone, as it is listed already or the folder isn't there now.
unsafe fn quick_pin(path: &str) -> Option<bool> {
    let Some(before) = quick_look(path) else { return Some(false) };
    if before != Quick::Gone {
        return None;
    }
    let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
    let cm: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject).ok()?;
    let ran = run_verb(&cm, HWND::default(), "pintohome", QUIET_VERB);
    Some(ran && quick_wait(path, |q| q == Quick::Pinned).is_some_and(|after| pin_ours(before, after)))
}

// True: not pinned any more, so its note can go. By Quick access' own item, which works once the folder is gone too.
unsafe fn quick_unpin(path: &str) -> bool {
    match quick_look(path) {
        None => return false,
        Some(Quick::Pinned) => {}
        Some(_) => return true, // unpinned in Explorer meanwhile
    }
    let mut cm: Option<IContextMenu> = None;
    quick_each(|sf, child, p| {
        if cm.is_none() && same_dir(&p, path) {
            cm = sf.GetUIObjectOf(HWND::default(), &[child], None).ok();
        }
    });
    let ran = cm.is_some_and(|cm| run_verb(&cm, HWND::default(), "unpinfromhome", QUIET_VERB));
    ran && quick_wait(path, |q| q != Quick::Pinned).is_some_and(|q| q != Quick::Pinned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_pins_planned() {
        let v = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let favs = v(&[r"C:\Work", r"D:\", r"\\nas\share", RECYCLE_BIN]);
        // turned on: every favourite on a drive, no share or shell place
        assert_eq!(quick_pin_plan(&favs, &[], true), (v(&[]), v(&[r"C:\Work", r"D:\"])));
        // Grids' own pins stay (any case, a trailing backslash or not); one no longer a favourite goes
        assert_eq!(quick_pin_plan(&favs, &v(&[r"c:\work\", r"C:\Old"]), true), (v(&[r"C:\Old"]), v(&[r"D:\"])));
        // off: only Grids' own pins go, never a favourite not noted as one
        assert_eq!(quick_pin_plan(&favs, &v(&[r"C:\Work"]), false), (v(&[r"C:\Work"]), v(&[])));
        assert_eq!(quick_pin_plan(&favs, &[], false), (v(&[]), v(&[])));
    }

    #[test]
    fn caret_on_the_highlighted_row() {
        for dpi in [96, 192] {
            let g = fav_geo(30, 10, 300 * dpi / 96, dpi);
            let last = g.first + g.rows.len() - 1;
            for k in [g.first, last] {
                let (c, row) = (fav_caret(&g, Some(k), dpi).unwrap(), g.rows[k - g.first].0);
                assert_eq!((c.left - row.left, c.top, c.bottom), (43 * dpi / 96, row.top, row.bottom));
            }
            // scrolled out above and below, no highlight
            assert_eq!([Some(g.first - 1), Some(last + 1), None].map(|k| fav_caret(&g, k, dpi)), [None; 3]);
            let empty = fav_geo(0, 0, i32::MAX, dpi);
            assert_eq!(fav_caret(&empty, None, dpi).map(|c| (c.top, c.bottom)), empty.import.map(|r| (r.top, r.bottom)));
        }
    }

    #[test]
    fn only_new_pins_are_ours() {
        use Quick::*;
        for before in [Gone, Frequent, Pinned] {
            for after in [Gone, Frequent, Pinned] {
                assert_eq!(pin_ours(before, after), (before, after) == (Gone, Pinned), "{before:?} {after:?}");
            }
        }
    }
}
