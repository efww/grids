use crate::*;

// ---------- layout picker: click = even grid, press and drag across columns = rows per column, presets ----------

pub(crate) const PRESETS: [&[usize]; 6] = [&[1, 2], &[1, 3], &[2, 1], &[3, 1], &[1, 1, 2], &[2, 3]];

pub(crate) struct PickGeo {
    pub(crate) w: i32,
    pub(crate) h: i32,
    pub(crate) pad: i32,
    pub(crate) cell: i32,
    pub(crate) gap: i32,
    pub(crate) label: RECT,
    pub(crate) presets: [RECT; 6],
    pub(crate) preview: RECT, // the panes as they would be, right of the cells and presets
    pub(crate) note: RECT,    // under it: the panes that would be hidden
}

pub(crate) fn pick_geo(dpi: i32) -> PickGeo {
    let s = |v: i32| v * dpi / 96;
    let (pad, cell, gap) = (s(12), s(24), s(6));
    let gw = 4 * cell + 3 * gap;
    let label = RECT { left: pad, top: pad + gw, right: pad + gw, bottom: pad + gw + s(26) };
    let (pw, ph) = ((gw - 2 * gap) / 3, s(24));
    let presets = std::array::from_fn(|i| {
        let (x, y) = (pad + (i as i32 % 3) * (pw + gap), label.bottom + (i as i32 / 3) * (ph + gap));
        RECT { left: x, top: y, right: x + pw, bottom: y + ph }
    });
    // the preview ends level with the first row of presets, the note is level with the second
    let x = 2 * pad + gw;
    let preview = RECT { left: x, top: pad, right: x + s(210), bottom: label.bottom + ph };
    let note = RECT { top: preview.bottom + gap, bottom: preview.bottom + gap + ph, ..preview };
    PickGeo { w: preview.right + pad, h: note.bottom + pad, pad, cell, gap, label, presets, preview, note }
}

pub(crate) fn pick_cell(g: &PickGeo, r: usize, c: usize) -> RECT {
    let (x, y) = (g.pad + c as i32 * (g.cell + g.gap), g.pad + r as i32 * (g.cell + g.gap));
    RECT { left: x, top: y, right: x + g.cell, bottom: y + g.cell }
}

/// (row, column) under the point; `clamp` keeps a drag that leaves the cells on the nearest one.
pub(crate) fn pick_at(g: &PickGeo, x: i32, y: i32, clamp: bool) -> Option<(usize, usize)> {
    let span = 4 * g.cell + 3 * g.gap;
    let inside = (g.pad..g.pad + span).contains(&x) && (g.pad..g.pad + span).contains(&y);
    let at = |v: i32| ((v - g.pad).max(0) / (g.cell + g.gap)).min(3) as usize;
    (inside || clamp).then(|| (at(y), at(x)))
}

/// Dragging: columns follow the cursor; the column under it takes the cursor's row.
pub(crate) fn drag_heights(mut h: Vec<usize>, r: usize, c: usize) -> Vec<usize> {
    h.resize(c + 1, r + 1);
    h[c] = r + 1;
    h
}

/// A key in the picker: the layout it makes of the one shown and the preset it picked. None: not one of its keys (Shift
/// alone, Tab, Ctrl+1), the layout shown stays. 1–6 = PRESETS, arrows = even grid, with Shift the last column only.
pub(crate) fn grid_key(h: &[usize], vk: VIRTUAL_KEY, ctrl: bool, shift: bool) -> Option<(Vec<usize>, Option<usize>)> {
    if let Some(i) = fav_digit(vk, PRESETS.len(), ctrl, false, shift) {
        return Some((PRESETS[i].to_vec(), Some(i)));
    }
    let (r, c) = (h[h.len() - 1] - 1, h.len() - 1);
    let (r, c) = match vk {
        VK_LEFT => (r, c.saturating_sub(1)),
        VK_RIGHT => (r, (c + 1).min(3)),
        VK_UP => (r.saturating_sub(1), c),
        VK_DOWN => ((r + 1).min(3), c),
        _ => return None,
    };
    let v = match shift {
        false => vec![r + 1; c + 1],
        true if vk == VK_LEFT => h[..=c].to_vec(), // drag_heights would give the column before it this one's rows
        true => drag_heights(h.to_vec(), r, c),
    };
    Some((v, None))
}

// The picker's label under the cells: "2 × 3" (Korean "2행 × 3열") for an even grid, "Per column  1 | 2" otherwise.
pub(crate) fn grid_label(h: &[usize], ko: bool) -> String {
    let Some(&first) = h.first() else { return String::new() };
    match h.iter().all(|&n| n == first) {
        true if ko => format!("{first}행 × {}열", h.len()),
        true => format!("{first} × {}", h.len()),
        false => format!("{}  {}", if ko { "열마다" } else { "Per column" }, layout_label(h)),
    }
}

// What a screen reader hears for a layout: the label as drawn, then how many panes it makes.
pub(crate) fn grid_speech(h: &[usize], ko: bool) -> String {
    let n: usize = h.iter().sum();
    match (ko, n) {
        (true, n) => format!("{}, 패널 {n}개", grid_label(h, ko)),
        (false, 1) => format!("{}, 1 pane", grid_label(h, ko)),
        (false, n) => format!("{}, {n} panes", grid_label(h, ko)),
    }
}

// The popup's name on opening: the layout now and the keys.
pub(crate) fn grid_intro(h: &[usize], ko: bool) -> String {
    match ko {
        true => format!("레이아웃, 지금 {} · 방향키로 고르고 Enter로 적용 · 1~6은 준비된 배치, Shift+방향키는 열마다", grid_speech(h, ko)),
        false => format!("Layout, now {} · arrow keys pick, Enter applies · 1–6 for ready-made layouts, Shift+arrows per column", grid_speech(h, ko)),
    }
}

/// What set_layout(h) would show, and the folders of the panes on show now that it would hide, in slot order.
/// A slot with no folder yet opens This PC, so it is named that.
pub(crate) fn preview_session(s: &Session, home: &Homes, h: &[usize]) -> (Session, Vec<String>) {
    let (perm, _) = remap(&s.heights, h, home);
    let mut p = s.clone();
    permute_in(&mut p, None, &perm);
    p.active = active_after(&s.heights, s.active, p.active, h);
    p.set_heights(h.to_vec());
    p.paths.iter_mut().filter(|d| d.is_empty()).for_each(|d| *d = THIS_PC.into());
    let gone = (p.panes()..MAXP).filter(|&k| perm[k] < s.panes()).map(|k| p.paths[k].clone()).collect();
    (p, gone)
}

// The line under the preview ("" when every pane stays). "Hidden", not closed: a pane returns with its cell.
pub(crate) fn hidden_note(gone: &[String], ko: bool) -> String {
    if gone.is_empty() {
        return String::new();
    }
    let names: Vec<String> = gone.iter().map(|p| place_label(p)).collect();
    format!("{}: {}", if ko { "숨김" } else { "Hidden" }, names.join(", "))
}

pub(crate) unsafe fn open_grid() {
    let (main, dpi, open, closed, cur) = app(|a| (a.main, a.dpi, a.grid, a.grid_closed, a.s.heights.clone()));
    // a click on the button first deactivates (closes) the popup; don't reopen it right away
    if !open.0.is_null() || closed.is_some_and(|t| t.elapsed().as_millis() < 300) {
        return;
    }
    let g = pick_geo(dpi);
    let (btn, work) = button_work(main, ID_TB_LAYOUT);
    let (rc, _) = load_place(btn, work, g.w, g.h, 6 * dpi / 96, None);
    let intro = grid_intro(&cur, KO.load(Ordering::Relaxed));
    app(|a| (a.grid_preview, a.grid_drag, a.grid_preset) = (cur, None, None));
    let (pw, ph) = (rc.right - rc.left, rc.bottom - rc.top);
    // hidden until a screen reader has its name (no role: it has no items to count)
    let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, w!("GridsPicker"), w!(""), WS_POPUP, rc.left, rc.top, pw, ph, Some(main), None, None, None) else {
        return;
    };
    popup_chrome(h);
    a11y_name(h, Some(&intro));
    _ = ShowWindow(h, SW_SHOW);
    app(|a| a.grid = h);
}

pub(crate) unsafe fn paint_grid(h: HWND) {
    let (preview, cur, hot, dpi, fh, font, small, accent) =
        app(|a| (a.grid_preview.clone(), a.s.heights.clone(), a.grid_preset, a.dpi, a.fh, a.font, a.small_font, a.s.accent_now()));
    let (after, gone) = app(|a| preview_session(&a.s, &a.home, &preview));
    let ko = KO.load(Ordering::Relaxed);
    let soft = blend(accent, pal().card, 0.8);
    let g = pick_geo(dpi);
    let on = |v: &[usize], r: usize, c: usize| c < v.len() && r < v[c];
    buffered(h, |dc, rc| {
        fill(dc, rc, pal().card);
        frame(dc, rc, 1, pal().line);
        for r in 0..4 {
            for c in 0..4 {
                let col = if on(&preview, r, c) {
                    accent
                } else if on(&cur, r, c) {
                    soft
                } else {
                    pal().pill
                };
                fill(dc, pick_cell(&g, r, c), col);
            }
        }
        text(dc, g.label, &grid_label(&preview, ko), font, pal().text, DT_CENTER);
        draw_thumb(dc, g.preview, &after, font, dpi, accent);
        text(dc, g.note, &hidden_note(&gone, ko), font, pal().text, DT_LEFT);
        // preset thumbnails: the panes of each layout on a tile, its key (1–6) in the middle
        for (i, (p, t)) in PRESETS.iter().zip(g.presets).enumerate() {
            let (tile, pane) = if hot == Some(i) { (soft, accent) } else { (pal().pill, blend(pal().card, pal().text, 0.25)) };
            fill(dc, t, tile);
            let inner = RECT { left: t.left + 3, top: t.top + 3, right: t.right - 3, bottom: t.bottom - 3 };
            for (c, (x0, x1)) in cells(inner.left, inner.right - inner.left, &even(p.len()), 2).into_iter().enumerate() {
                for (y0, y1) in cells(inner.top, inner.bottom - inner.top, &even(p[c]), 2) {
                    fill(dc, RECT { left: x0, top: y0, right: x1, bottom: y1 }, pane);
                }
            }
            // on a chip of the panes' colour: the gap between two columns would run through the digit. Sized by the digit
            // (small_font is 85 % of the UI font, which follows Windows' Text size), never past the tile
            let key = (i + 1).to_string();
            let (x, y) = ((t.left + t.right) / 2, (t.top + t.bottom) / 2);
            let (dx, dy) = ((text_w(dc, &key, small) + 1) / 2 + 2 * dpi / 96, ((fh * 85 / 100 + 1) / 2).min((t.bottom - t.top) / 2));
            fill(dc, RECT { left: x - dx, top: y - dy, right: x + dx, bottom: y + dy }, pane);
            text(dc, t, &key, small, if hot == Some(i) { on_color(accent) } else { pal().text }, DT_CENTER);
        }
    });
}

pub(crate) extern "system" fn grid_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let g = pick_geo(app(|a| a.dpi));
        // the name follows the preview (Enter's layout); said out loud only when the keys changed it
        let show = |v: Vec<usize>, preset: Option<usize>, keys: bool| {
            let changed = app(|a| {
                let changed = a.grid_preview != v || a.grid_preset != preset;
                (a.grid_preview, a.grid_preset) = (v, preset);
                changed
            });
            if changed {
                _ = InvalidateRect(Some(h), None, false);
                let ko = KO.load(Ordering::Relaxed);
                let (v, gone) = app(|a| (a.grid_preview.clone(), preview_session(&a.s, &a.home, &a.grid_preview).1));
                let mut speech = grid_speech(&v, ko);
                if !gone.is_empty() {
                    speech += &format!(" · {}", hidden_note(&gone, ko));
                }
                a11y_say(h, &speech, keys);
            }
        };
        let apply = |v: Vec<usize>| {
            _ = DestroyWindow(h);
            set_layout(v);
        };
        match msg {
            WM_PAINT => paint_grid(h),
            WM_ERASEBKGND => return LRESULT(1),
            WM_LBUTTONDOWN => {
                let (x, y) = xy(lp);
                if let Some((r, c)) = pick_at(&g, x, y, false) {
                    SetCapture(h);
                    let v = vec![r + 1; c + 1];
                    app(|a| a.grid_drag = Some(v.clone()));
                    show(v, None, false);
                }
            }
            WM_MOUSEMOVE => {
                let (x, y) = xy(lp);
                if let Some(d) = app(|a| a.grid_drag.clone()) {
                    if let Some((r, c)) = pick_at(&g, x, y, true) {
                        let v = drag_heights(d, r, c);
                        app(|a| a.grid_drag = Some(v.clone()));
                        show(v, None, false);
                    }
                } else if let Some((r, c)) = pick_at(&g, x, y, false) {
                    show(vec![r + 1; c + 1], None, false);
                } else if let Some(i) = g.presets.iter().position(|t| x >= t.left && x < t.right && y >= t.top && y < t.bottom) {
                    show(PRESETS[i].to_vec(), Some(i), false);
                }
            }
            WM_LBUTTONUP => {
                let (x, y) = xy(lp);
                if let Some(v) = app(|a| a.grid_drag.take()) {
                    _ = ReleaseCapture();
                    apply(v);
                } else if let Some(i) = g.presets.iter().position(|t| x >= t.left && x < t.right && y >= t.top && y < t.bottom) {
                    apply(PRESETS[i].to_vec());
                }
            }
            WM_KEYDOWN => {
                let v = app(|a| a.grid_preview.clone());
                match VIRTUAL_KEY(wp.0 as u16) {
                    VK_RETURN => apply(v),
                    VK_ESCAPE => _ = DestroyWindow(h),
                    vk => match grid_key(&v, vk, GetKeyState(VK_CONTROL.0 as i32) < 0, GetKeyState(VK_SHIFT.0 as i32) < 0) {
                        Some((v, preset)) => show(v, preset, true),
                        None => return DefWindowProcW(h, msg, wp, lp),
                    },
                }
            }
            WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)),
            WM_DESTROY => {
                a11y_clear(h);
                app(|a| (a.grid, a.grid_drag, a.grid_closed) = (HWND::default(), None, Some(Instant::now())));
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2 × 2: A over B, C (labelled) over D
    fn four(active: usize) -> Session {
        let mut s = Session { active, ..Default::default() };
        s.set_heights(vec![2, 2]);
        s.active = active;
        for (p, n) in s.paths.iter_mut().zip(["A", "B", "C", "D"]) {
            *p = format!("C:\\{n}");
        }
        (s.colr, s.tints[2]) = (vec![0.3, 0.7], 5);
        s
    }

    fn dirs(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| format!("C:\\{n}")).collect()
    }

    #[test]
    fn preview_is_what_remap_gives() {
        let (s, none) = (four(1), [None; MAXP]);
        for h in PRESETS.iter().map(|p| p.to_vec()).chain((0..16).map(|k| vec![k / 4 + 1; k % 4 + 1])) {
            let (perm, _) = remap(&s.heights, &h, &none);
            let (p, gone) = preview_session(&s, &none, &h);
            let n = p.panes();
            assert_eq!((&p.heights, &p.colr), (&h, &even(h.len())));
            for j in 0..n {
                let from = s.paths[perm[j]].as_str();
                assert_eq!((p.paths[j].as_str(), p.tints[j]), (if from.is_empty() { THIS_PC } else { from }, s.tints[perm[j]]), "{h:?} slot {j}");
            }
            let want: Vec<String> = (0..4).filter(|j| !perm[..n].contains(j)).map(|j| s.paths[j].clone()).collect();
            assert_eq!(gone, want, "{h:?}");
            assert!(p.active < n, "{h:?}");
        }
    }

    #[test]
    fn preview_hidden_and_active() {
        let none = [None; MAXP];
        // the bottom row goes: B was active, so the cell above it takes over; C moves to slot 1 and stays active
        let (p, gone) = preview_session(&four(1), &none, &[1, 1]);
        assert_eq!((p.active, p.paths[..2].to_vec(), gone.clone()), (0, dirs(&["A", "C"]), dirs(&["B", "D"])));
        assert_eq!(preview_session(&four(2), &none, &[1, 1]).0.active, 1);
        assert_eq!(preview_session(&four(3), &none, &[1, 1]).0.active, 1);
        assert_eq!((hidden_note(&gone, false), hidden_note(&gone, true)), ("Hidden: B, D".into(), "숨김: B, D".into()));
        assert_eq!(hidden_note(&[], false), "");
        // a hidden pane comes back with its cell
        let mut s = four(0);
        let (perm, home) = remap(&s.heights, &[1, 1], &none);
        permute_in(&mut s, None, &perm);
        s.set_heights(vec![1, 1]);
        let (p, gone) = preview_session(&s, &home, &[2, 2]);
        assert_eq!((p.paths[..4].to_vec(), gone.len()), (dirs(&["A", "B", "C", "D"]), 0));
    }

    #[test]
    fn picker_keys() {
        for (i, p) in PRESETS.iter().enumerate() {
            for vk in [VK_1.0 + i as u16, VK_NUMPAD1.0 + i as u16] {
                assert_eq!(grid_key(&[2, 2], VIRTUAL_KEY(vk), false, false), Some((p.to_vec(), Some(i))));
                assert_eq!(grid_key(&[2, 2], VIRTUAL_KEY(vk), true, false), None); // with Ctrl it is not the picker's
            }
        }
        let go = |h: &[usize], keys: &[VIRTUAL_KEY], shift: bool| {
            keys.iter().fold(h.to_vec(), |h, &k| {
                let (v, preset) = grid_key(&h, k, false, shift).unwrap();
                assert_eq!(preset, None);
                v
            })
        };
        // Shift: the last column only
        assert_eq!(go(&[1], &[VK_RIGHT, VK_DOWN, VK_DOWN], true), [1, 3]);
        assert_eq!(go(&[1], &[VK_RIGHT, VK_RIGHT, VK_DOWN], true), [1, 1, 2]);
        assert_eq!(go(&[1, 3], &[VK_UP], true), [1, 2]);
        assert_eq!(go(&[1, 3], &[VK_LEFT], true), [1]); // the columns left keep their rows
        assert_eq!(go(&[2, 1, 3], &[VK_LEFT], true), [2, 1]);
        // the ends
        assert_eq!(go(&[3], &[VK_LEFT], true), [3]);
        assert_eq!(go(&[2, 1], &[VK_UP], true), [2, 1]);
        assert_eq!(go(&[1, 4], &[VK_DOWN], true), [1, 4]);
        assert_eq!(go(&[1, 2, 3, 4], &[VK_RIGHT], true), [1, 2, 3, 4]);
        // no Shift: even grids, as before
        assert_eq!(go(&[1, 3], &[VK_LEFT], false), [3]);
        assert_eq!(go(&[1, 2], &[VK_DOWN], false), [3, 3]);
        assert_eq!(go(&[4, 4, 4, 4], &[VK_RIGHT, VK_DOWN], false), [4, 4, 4, 4]);
        // not its keys: the layout shown stays (Shift's own keydown comes before every Shift+arrow)
        for (vk, shift) in [(VK_SHIFT, true), (VK_SHIFT, false), (VK_TAB, false), (VK_TAB, true), (VK_7, false), (VK_0, false)] {
            assert_eq!(grid_key(&[1, 3], vk, false, shift), None, "{vk:?}");
        }
    }

    #[test]
    fn preview_beside_the_cells() {
        for dpi in [96, 120, 144, 168, 192, 240, 288] {
            let g = pick_geo(dpi);
            let left = g.presets.iter().chain([&g.label, &pick_cell(&g, 3, 3)]).map(|r| r.right).max().unwrap();
            assert!(g.preview.left > left && g.note.left > left && g.preview.bottom < g.note.top, "{dpi}");
            assert!(g.preview.right < g.w && g.note.right < g.w && g.note.bottom < g.h && g.presets[5].bottom < g.h, "{dpi}");
            // the mouse over it picks nothing
            assert_eq!(pick_at(&g, g.preview.left, g.preview.top, false), None);
        }
    }
}
