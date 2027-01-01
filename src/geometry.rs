use crate::*;

// ---------- grid geometry ----------

/// Splits `len` px starting at `start` into cells by `ratios`, with `gap` px splitters between them.
pub(crate) fn cells(start: i32, len: i32, ratios: &[f64], gap: i32) -> Vec<(i32, i32)> {
    let avail = (len - gap * (ratios.len() as i32 - 1)).max(0) as f64;
    let mut acc = 0.0;
    let mut out = Vec::with_capacity(ratios.len());
    for (i, r) in ratios.iter().enumerate() {
        let a = start + (acc * avail).round() as i32 + i as i32 * gap;
        acc += r;
        out.push((a, start + (acc * avail).round() as i32 + i as i32 * gap));
    }
    out
}

/// The panes of a layout scaled into `r` (slot order: down each column, left to right), for the layout button's
/// picture. Empty when the ratios don't match the layout or a pane would be under 1 px: the glyph is drawn instead.
pub(crate) fn layout_map(h: &[usize], colr: &[f64], rowr: &[Vec<f64>], r: RECT, gap: i32) -> Vec<RECT> {
    if colr.len() != h.len() || rowr.len() != h.len() || h.iter().zip(rowr).any(|(&n, rr)| rr.len() != n) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (c, (x0, x1)) in cells(r.left, r.right - r.left, colr, gap).into_iter().enumerate() {
        for (y0, y1) in cells(r.top, r.bottom - r.top, &rowr[c], gap) {
            if x1 <= x0 || y1 <= y0 {
                return Vec::new();
            }
            out.push(RECT { left: x0, top: y0, right: x1, bottom: y1 });
        }
    }
    out
}

/// Whole wheel notches (120 each) from a `WM_MOUSEWHEEL` delta, keeping the rest in `acc` for the next message:
/// precision touchpads and smooth wheels send 10-60 at a time. Turning back starts the rest over, so it answers at once.
pub(crate) fn wheel_notches(acc: &mut i32, delta: i32) -> i32 {
    if delta == 0 {
        return 0;
    }
    if *acc != 0 && (*acc < 0) != (delta < 0) {
        *acc = 0;
    }
    *acc = acc.saturating_add(delta);
    let n = *acc / 120;
    *acc -= n * 120;
    n
}

/// Moves the boundary after cell `k` to `pos`, keeping both neighbours at least `min` px.
pub(crate) fn drag_ratio(r: &mut [f64], k: usize, pos: i32, start: i32, len: i32, gap: i32, min: i32) {
    let avail = (len - gap * (r.len() as i32 - 1)).max(1) as f64;
    let before: f64 = r[..k].iter().sum();
    let pair = r[k] + r[k + 1];
    let m = (min as f64 / avail).min(pair / 2.0);
    let t = ((pos - start - k as i32 * gap) as f64 / avail - before).clamp(m, pair - m);
    (r[k], r[k + 1]) = (t, pair - t);
}

/// Where splitter `d` sticks when dragged near, as `drag_ratio` takes it (the end of the cell before the gap): the other
/// columns' row boundaries, the even split of its columns (rows), the middle of its two neighbours. Only spots leaving
/// both neighbours over `min` px. None for the sidebar's edge, a maximized pane or a splitter `g` hasn't got.
pub(crate) fn snap_spots(g: &Geo, d: Hit, min: i32) -> Vec<i32> {
    let (own, k, start, len) = match d {
        Hit::Col(k) => (Some(&g.xs), k, g.gx, g.w - g.pad - g.gx),
        Hit::Row(c, k) => (g.ys.get(c), k, g.top, g.bot - g.top),
        Hit::Side => return Vec::new(),
    };
    let Some((own, &(a, _), &(_, b))) = own.and_then(|v| Some((v, v.get(k)?, v.get(k + 1)?))).filter(|_| !g.zoom) else {
        return Vec::new();
    };
    // over, not at, `min`: cell ends are rounded, and at the very limit drag_ratio may stop a pixel off
    let fits = |p: i32| p - a > min && b - p - g.gap > min;
    let mut spots: Vec<i32> = match d {
        Hit::Row(c, _) => row_ends(g).filter(|&(o, p)| o != c && fits(p)).map(|(_, p)| p).collect(),
        _ => Vec::new(),
    };
    // through cells(), so to the pixel what a double-click gives; one a pixel off a spot already in is the same place
    for p in [cells(start, len, &even(own.len()), g.gap)[k].1, cells(a, b - a, &even(2), g.gap)[0].1] {
        if fits(p) && !spots.iter().any(|s| (s - p).abs() <= 1) {
            spots.push(p);
        }
    }
    spots
}

/// Every row boundary: (its column, the end of the row above it).
fn row_ends(g: &Geo) -> impl Iterator<Item = (usize, i32)> + '_ {
    g.ys.iter().enumerate().flat_map(|(c, y)| y[..y.len().saturating_sub(1)].iter().map(move |r| (c, r.1)))
}

/// The spot nearest `pos` within `reach` px, else `pos` itself.
pub(crate) fn snap_pos(pos: i32, spots: &[i32], reach: i32) -> i32 {
    spots.iter().copied().filter(|s| (s - pos).abs() <= reach).min_by_key(|s| (s - pos).abs()).unwrap_or(pos)
}

/// The guide of dragged splitter `d`, and whether it lies exactly on a snap spot. On one it is thicker, and a row
/// boundary's runs from the first to the last column it lines up with (over any column between that it doesn't).
pub(crate) fn drag_line(g: &Geo, d: Hit, min: i32, dpi: i32) -> Option<(RECT, bool)> {
    let end = match d {
        Hit::Col(k) => g.xs.get(k).map(|x| x.1),
        Hit::Row(c, k) => g.ys.get(c).and_then(|y| y.get(k)).map(|y| y.1),
        Hit::Side => None,
    };
    let on = end.is_some_and(|e| snap_spots(g, d, min).contains(&e));
    let t = if on { 5 } else { 3 };
    let mut r = gap_line(g, d, t * dpi / 96)?;
    if on && matches!(d, Hit::Row(..)) {
        for x in row_ends(g).filter(|&(_, p)| Some(p) == end).filter_map(|(c, _)| g.xs.get(c)) {
            (r.left, r.right) = (r.left.min(x.0), r.right.max(x.1));
        }
    }
    Some((r, on))
}

/// Shrinks `r` to fit `work` and slides it inside; a rect already inside comes back unchanged.
pub(crate) fn fit(r: RECT, work: RECT) -> RECT {
    let w = (r.right - r.left).min(work.right - work.left);
    let h = (r.bottom - r.top).min(work.bottom - work.top);
    let left = r.left.clamp(work.left, work.right - w);
    let top = r.top.clamp(work.top, work.bottom - h);
    RECT { left, top, right: left + w, bottom: top + h }
}

/// `fit` for a saved rcNormalPosition, which is in workspace coordinates (origin at rcWork's corner). `slack` px past
/// the left, right and bottom edges still count as inside: a window snapped to a half or quarter has its invisible
/// resize border there (none on top, where its title bar would be cut off).
pub(crate) fn fit_saved(saved: RECT, mon: RECT, work: RECT, slack: i32) -> RECT {
    let (dx, dy) = (work.left - mon.left, work.top - mon.top);
    let wide = RECT { left: work.left - slack, top: work.top, right: work.right + slack, bottom: work.bottom + slack };
    let r = fit(RECT { left: saved.left + dx, top: saved.top + dy, right: saved.right + dx, bottom: saved.bottom + dy }, wide);
    RECT { left: r.left - dx, top: r.top - dy, right: r.right - dx, bottom: r.bottom - dy }
}

/// The window rect `actual` (GetWindowRect, screen coordinates) in rcNormalPosition's workspace coordinates, `mon` and
/// `work` being its monitor's rcMonitor and rcWork as for `fit_saved`. For a floating window this equals its
/// rcNormalPosition; for one snapped to a half or quarter it is the rect it shows, where rcNormalPosition keeps the
/// size from before the snap. Only for a window neither minimized nor maximized.
pub(crate) fn placed_rect(actual: RECT, mon: RECT, work: RECT) -> RECT {
    let (dx, dy) = (work.left - mon.left, work.top - mon.top);
    RECT { left: actual.left - dx, top: actual.top - dy, right: actual.right - dx, bottom: actual.bottom - dy }
}

/// A monitor as a window move needs it: rcMonitor, rcWork (screen px) and its DPI.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct MonArea {
    pub(crate) mon: RECT,
    pub(crate) work: RECT,
    pub(crate) dpi: u32,
}

/// Window rect `r` (screen px) on the monitor with work area `from` at `from_dpi`, taken to the one with work area `to`
/// at `to_dpi`: its size scaled by the DPI ratio (the same size on screen), its place in the room the work area leaves
/// around it kept as a fraction (centred stays centred, against the right edge stays there), then `fit` inside `to`.
pub(crate) fn to_monitor(r: RECT, from: RECT, to: RECT, from_dpi: u32, to_dpi: u32) -> RECT {
    let scale = |v: i32| (v as f64 * to_dpi.max(1) as f64 / from_dpi.max(1) as f64).round() as i32;
    let (w, h) = (scale(r.right - r.left), scale(r.bottom - r.top));
    // room left beside the window, before and after; none (as big as the work area or more): at the start
    let place = |at: i32, len: i32, f0: i32, f1: i32, t0: i32, t1: i32, new_len: i32| {
        let room = (f1 - f0 - len) as f64;
        let k = if room > 0.0 { ((at - f0) as f64 / room).clamp(0.0, 1.0) } else { 0.0 };
        t0 + (k * (t1 - t0 - new_len).max(0) as f64).round() as i32
    };
    let left = place(r.left, r.right - r.left, from.left, from.right, to.left, to.right, w);
    let top = place(r.top, r.bottom - r.top, from.top, from.bottom, to.top, to.bottom, h);
    fit(RECT { left, top, right: left + w, bottom: top + h }, to)
}

/// `to_monitor` for a rcNormalPosition, in workspace coordinates as for `fit_saved`: `from`'s going in, `to`'s coming out.
pub(crate) fn normal_to_monitor(saved: RECT, from: MonArea, to: MonArea) -> RECT {
    let (dx, dy) = (from.work.left - from.mon.left, from.work.top - from.mon.top);
    let screen = RECT { left: saved.left + dx, top: saved.top + dy, right: saved.right + dx, bottom: saved.bottom + dy };
    placed_rect(to_monitor(screen, from.work, to.work, from.dpi, to.dpi), to.mon, to.work)
}

// ---------- window place per monitor setup (grids.ini win_at=) ----------

/// Monitor setups remembered, newest first; one pushed out falls back to win=.
pub(crate) const WIN_PLACES: usize = 4;

/// A monitor setup as text: every monitor's rcMonitor (physical px, l,t,r,b), sorted, joined by ';'.
/// The same setup gives the same text whatever order Windows lists the monitors in.
pub(crate) fn mon_sig(rects: &[[i32; 4]]) -> String {
    let mut r = rects.to_vec();
    r.sort();
    r.iter().map(|m| join(m)).collect::<Vec<_>>().join(";")
}

/// Notes `pos` (win= form) as setup `sig`'s place: its entry moves to the front, the oldest past WIN_PLACES goes.
/// `hold`: where the window was when this setup appeared. While the window is still there the setup's existing
/// entry stays as it is (Windows moved it, not the user); a setup seen for the first time is noted at once.
/// Returns the hold still in force (None once the window has moved away from it).
pub(crate) fn remember_place(places: &mut Vec<(String, [i32; 5])>, sig: &str, pos: [i32; 5], hold: Option<[i32; 5]>) -> Option<[i32; 5]> {
    let at = places.iter().position(|(g, _)| g == sig);
    if at.is_some() && hold == Some(pos) {
        return hold;
    }
    if let Some(i) = at {
        places.remove(i);
    }
    places.insert(0, (sig.to_string(), pos));
    places.truncate(WIN_PLACES);
    None
}

/// Where to open: the place noted for the setup there is now, else the last place (win=) as before.
pub(crate) fn pick_place(places: &[(String, [i32; 5])], sig: Option<&str>, win: Option<[i32; 5]>) -> Option<[i32; 5]> {
    sig.and_then(|g| places.iter().find(|(h, _)| h == g)).map(|p| p.1).or(win)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Hit {
    Side,
    Col(usize),        // boundary after column k
    Row(usize, usize), // (column, boundary after row k in it)
}

// Main window: toolbar on top, status line at the bottom, plates (sidebar + grid) in between.
// The gaps between plates are the splitters.
pub(crate) struct Geo {
    pub(crate) w: i32,
    pub(crate) h: i32,   // client height
    pub(crate) top: i32, // toolbar bottom = plates top
    pub(crate) bot: i32, // plates bottom = status line top
    pub(crate) pad: i32,
    pub(crate) gap: i32,
    pub(crate) side: i32, // sidebar plate width
    pub(crate) tree: bool, // sidebar shown; when hidden the grid starts at pad
    pub(crate) gx: i32,   // grid left
    pub(crate) xs: Vec<(i32, i32)>,
    pub(crate) ys: Vec<Vec<(i32, i32)>>, // per column
    pub(crate) zoom: bool, // one pane fills the grid: no splitters
}

/// Main window bars at this DPI, taller by `grow` (TEXT_GROW) for a bigger Text size: (toolbar height, toolbar button
/// height, status line height). The buttons stay s(5) from the top.
pub(crate) fn bars_h(dpi: i32, grow: i32) -> (i32, i32, i32) {
    let s = |v: i32| v * dpi / 96;
    (s(34) + grow, s(24) + grow, s(24) + grow)
}

pub(crate) fn text_grow_now() -> i32 {
    TEXT_GROW.load(Ordering::Relaxed)
}

/// What the toolbar, pane bar and tab strip grow by: the Text size's growth, or with Bigger buttons (View menu) at
/// least what makes the pane bar's s(22) buttons s(32) tall — the bigger of the two, never their sum.
pub(crate) fn bar_grow(text: i32, big: bool, dpi: i32) -> i32 {
    if big { text.max(32 * dpi / 96 - 22 * dpi / 96) } else { text }
}

pub(crate) fn bar_grow_now(dpi: i32) -> i32 {
    bar_grow(text_grow_now(), BIG_ON.load(Ordering::Relaxed), dpi)
}

/// Bigger buttons: how much wider each toolbar button but the labelled ones is. Nothing in a window too narrow for the
/// fixed buttons at that width (both ends, the Update button too), so the ends never meet sooner than without it.
pub(crate) fn tb_extra(big: bool, w: i32, dpi: i32) -> i32 {
    if big && w >= 440 * dpi / 96 { 8 * dpi / 96 } else { 0 }
}

pub(crate) fn geo(a: &App) -> Geo {
    let mut rc = RECT::default();
    unsafe { _ = GetClientRect(a.main, &mut rc) };
    let s = |v: i32| v * a.dpi / 96;
    let top = bars_h(a.dpi, bar_grow_now(a.dpi)).0;
    let status_h = bars_h(a.dpi, text_grow_now()).2; // no buttons to hit there: Bigger buttons leaves it
    let (pad, gap) = pad_gap(a.dpi, a.s.compact, a.s.big_buttons);
    let bot = (rc.bottom - status_h).max(top);
    let side = a.s.side.clamp(s(120), (rc.right - 2 * pad - gap - s(240)).max(s(120)));
    let gx = if a.s.tree { pad + side + gap } else { pad };
    Geo {
        xs: cells(gx, rc.right - pad - gx, &a.s.colr, gap),
        ys: a.s.rowr.iter().map(|r| cells(top, bot - top, r, gap)).collect(),
        w: rc.right,
        h: rc.bottom,
        top,
        bot,
        pad,
        gap,
        side,
        tree: a.s.tree,
        gx,
        zoom: a.zoom.is_some(),
    }
}

pub(crate) fn side_rect(g: &Geo) -> RECT {
    RECT { left: g.pad, top: g.top, right: g.pad + g.side, bottom: g.bot }
}

pub(crate) fn status_rect(g: &Geo) -> RECT {
    RECT { left: 0, top: g.bot, right: g.w, bottom: g.h }
}

/// Pane slot -> (column, row): panes are numbered down each column, left to right.
pub(crate) fn slot(h: &[usize], mut i: usize) -> (usize, usize) {
    for (c, &n) in h.iter().enumerate() {
        if i < n {
            return (c, i);
        }
        i -= n;
    }
    (h.len() - 1, h[h.len() - 1] - 1)
}

/// Ctrl+Alt+arrow, as tmux's resize-pane: the splitter of pane `active` that moves that way, and the sign (+ = right /
/// down). Its right (lower) boundary; the last column (row) has none, so its left (upper) one. None: no splitter on that axis.
pub(crate) fn nudge_target(h: &[usize], active: usize, dx: i32, dy: i32) -> Option<(Hit, i32)> {
    if h.is_empty() {
        return None;
    }
    let (c, r) = slot(h, active);
    let edge = |i: usize, n: usize| (n >= 2).then(|| if i + 1 < n { i } else { i - 1 });
    if dx != 0 {
        edge(c, h.len()).map(|k| (Hit::Col(k), dx.signum()))
    } else if dy != 0 {
        edge(r, h[c]).map(|k| (Hit::Row(c, k), dy.signum()))
    } else {
        None
    }
}

/// Column shares and each column's row shares (Session's colr, rowr).
pub(crate) type Ratios = (Vec<f64>, Vec<Vec<f64>>);

/// The grid's size, the gap between panes and the least a pane may be, in px.
#[derive(Clone, Copy)]
pub(crate) struct Room {
    pub(crate) w: i32,
    pub(crate) h: i32,
    pub(crate) gap: i32,
    pub(crate) min: i32,
}

/// What Ctrl+Alt+Enter does, in turn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum SizeStep {
    Wide,
    Even,
    Back,
}

/// Ctrl+Alt+Enter's last step (runtime only): it goes on from there while the layout and sizes are still the ones it set.
pub(crate) struct StepMemo {
    heights: Vec<usize>,
    first: Ratios, // before the first press
    pub(crate) set: Ratios,
    active: usize,
    pub(crate) step: SizeStep,
}

/// Px the `n` panes along a side `len` long share.
fn shared(len: i32, n: usize, gap: i32) -> f64 {
    (len - gap * (n as i32 - 1)).max(1) as f64
}

/// Cell `k` at two thirds, the others alike in the rest and no smaller than the minimum; one that big already: as it is.
fn widen(r: &mut [f64], k: usize, len: i32, room: &Room) {
    let others = r.len() as f64 - 1.0;
    let want = (2.0f64 / 3.0).min(1.0 - others * room.min as f64 / shared(len, r.len(), room.gap));
    if others > 0.0 && want > r[k] {
        r.fill((1.0 - want) / others);
        r[k] = want;
    }
}

/// Ctrl+Alt+Enter, as VS Code's Toggle Editor Group Sizes: pane `active` wide, then all even, then as before the first
/// press, from sizes `now`. Another pane active since: that one wide, from the first sizes. A step that would move
/// nothing is passed over, but out of a zoom the wide one always comes. None: no step changes anything.
pub(crate) fn size_step(h: &[usize], now: &Ratios, active: usize, memo: Option<&StepMemo>, zoomed: bool, room: &Room) -> Option<StepMemo> {
    use SizeStep::*;
    let memo = memo.filter(|m| m.heights == h && m.set == *now);
    let first = memo.map_or(now, |m| &m.first);
    let order = match memo.filter(|m| m.active == active && !zoomed).map(|m| m.step) {
        Some(Wide) => [Even, Back, Wide],
        Some(Even) => [Back, Wide, Even],
        _ => [Wide, Even, Back],
    };
    // less than a pixel apart: a drag snapped to the even spot, ratios rounded in a session file
    let near = |a: &[f64], b: &[f64], len: i32| a.iter().zip(b).all(|(x, y)| (x - y).abs() * shared(len, a.len(), room.gap) < 1.0);
    order.into_iter().find_map(|step| {
        let set: Ratios = match step {
            Wide => {
                let (mut cols, mut rows) = first.clone();
                let (c, r) = slot(h, active);
                widen(&mut cols, c, room.w, room);
                widen(&mut rows[c], r, room.h, room);
                (cols, rows)
            }
            Even => (even(h.len()), h.iter().map(|&n| even(n)).collect()),
            Back => first.clone(),
        };
        let same = near(&set.0, &now.0, room.w) && set.1.iter().zip(&now.1).all(|(a, b)| near(a, b, room.h));
        (!same || zoomed).then(|| StepMemo { heights: h.to_vec(), first: first.clone(), set, active, step })
    })
}

/// (column, row) of each slot off screen: the cell its pane last had (runtime only, never saved).
pub(crate) type Homes = [Option<(usize, usize)>; MAXP];

/// Layout `old` -> `new`, like Q-Dir's layout switch or a tmux/VS Code split: new slot j shows the pane of old slot
/// perm[j]. A pane whose cell is in both stays there; one whose cell goes keeps it as its home and comes back when
/// that cell does; new cells take the lowest slots without a home. Hidden homes stay apart and off the grid.
pub(crate) fn remap(old: &[usize], new: &[usize], home: &Homes) -> ([usize; MAXP], Homes) {
    let has = |(c, r): (usize, usize)| new.get(c).is_some_and(|&n| r < n);
    let (on, n) = (old.iter().sum::<usize>(), new.iter().sum::<usize>());
    let mut home = *home;
    let mut perm = [usize::MAX; MAXP];
    for j in 0..MAXP {
        let Some(c) = (if j < on { Some(slot(old, j)) } else { home[j] }) else { continue };
        if has(c) {
            perm[new[..c.0].iter().sum::<usize>() + c.1] = j;
            home[j] = None;
        } else {
            home[j] = Some(c);
        }
    }
    let free: Vec<usize> = (0..MAXP).filter(|j| !perm.contains(j) && home[*j].is_none()).collect();
    let empty: Vec<usize> = (0..n).filter(|&k| perm[k] == usize::MAX).collect();
    for (k, j) in empty.into_iter().zip(free) {
        perm[k] = j;
    }
    let rest: Vec<usize> = (0..MAXP).filter(|j| !perm[..n].contains(j)).collect();
    let mut out = [None; MAXP];
    for (k, j) in (n..MAXP).zip(rest) {
        (perm[k], out[k]) = (j, home[j]);
    }
    (perm, out)
}

/// Where pane number `k` is after remap's `perm`: the slot now showing it. Anything holding a pane number across
/// a layout change (closed tabs, the batch rename window, a pending read-out) follows it with this.
pub(crate) fn held_pane(perm: &[usize; MAXP], k: usize) -> usize {
    perm.iter().position(|&p| p == k).unwrap_or(k)
}

/// The active slot after a layout pick `old_h` -> `new_h`: `moved`, the slot remap gave the active pane (`old_active`
/// before), or when its cell went, the nearest cell left.
pub(crate) fn active_after(old_h: &[usize], old_active: usize, moved: usize, new_h: &[usize]) -> usize {
    if moved < new_h.iter().sum() {
        return moved;
    }
    let (c, r) = slot(old_h, old_active);
    let c = c.min(new_h.len() - 1);
    new_h[..c].iter().sum::<usize>() + r.min(new_h[c] - 1)
}

/// Why a split or close by key does not happen; the status line says which.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum GridLimit {
    Cols, // four columns already
    Rows, // four panes in this column already
    One,  // the only pane
    Full, // 16 panes already: no room for a closed one to come back
}

/// A layout after Alt+Shift+- / Alt+Shift+= / Ctrl+Shift+W / Ctrl+Shift+T, as remap gives it for the layout picker:
/// slot j shows the pane of old slot perm[j], `home` the off-screen slots' cells. The ratios are kept but for the cells
/// that changed; `to` is the slot to go to (after a split or a reopen, the new pane's), `fresh` the old off-screen slot
/// taken for the new pane.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Regrid {
    pub(crate) heights: Vec<usize>,
    pub(crate) colr: Vec<f64>,
    pub(crate) rowr: Vec<Vec<f64>>,
    pub(crate) perm: [usize; MAXP],
    pub(crate) home: Homes,
    pub(crate) to: usize,
    pub(crate) fresh: Option<usize>,
}

// Ratios that fit `h`, or even ones (a layout read from a damaged file)
fn ratios_for(h: &[usize], colr: &[f64], rowr: &[Vec<f64>]) -> (Vec<f64>, Vec<Vec<f64>>) {
    let fits = colr.len() == h.len() && rowr.len() == h.len() && rowr.iter().zip(h).all(|(r, &n)| r.len() == n);
    if fits { (colr.to_vec(), rowr.to_vec()) } else { (even(h.len()), h.iter().map(|&n| even(n)).collect()) }
}

// The new grid as old slots per cell (None: the new pane) -> perm and homes. Off-screen homes move with the cells
// (`shift`, None: that cell went), and one landing on the grid or pushed out of the 4×4 is dropped, so remap still
// finds them apart, off the grid and inside the 4×4 (else a layout of 16 would run out of slots to fill it with).
// The new pane takes an off-screen slot, one without a home first; the slots left over follow in their order.
fn regrid_slots(old: &[usize], cells: &[Vec<Option<usize>>], home: &Homes, shift: impl Fn((usize, usize)) -> Option<(usize, usize)>) -> ([usize; MAXP], Homes, Option<usize>) {
    let on = old.iter().sum::<usize>();
    let on_grid = |(c, r): (usize, usize)| cells.get(c).is_some_and(|col| r < col.len());
    let mut kept = [None; MAXP];
    for j in on..MAXP {
        kept[j] = home[j].and_then(&shift).filter(|&(c, r)| c < 4 && r < 4 && !on_grid((c, r)));
    }
    let fresh = cells.iter().flatten().any(Option::is_none).then(|| (on..MAXP).find(|&j| kept[j].is_none()).unwrap_or(on));
    if let Some(f) = fresh {
        kept[f] = None;
    }
    let mut perm = [usize::MAX; MAXP];
    let shown: Vec<usize> = cells.iter().flatten().map(|k| k.or(fresh).unwrap_or(0)).collect();
    perm[..shown.len()].copy_from_slice(&shown);
    let rest: Vec<usize> = (0..MAXP).filter(|j| !shown.contains(j)).collect();
    let mut out = [None; MAXP];
    for (k, j) in (shown.len()..MAXP).zip(rest) {
        (perm[k], out[k]) = (j, kept[j]);
    }
    (perm, out, fresh)
}

// Old slots per cell: column by column, rows down each
fn cells_of(h: &[usize]) -> Vec<Vec<Option<usize>>> {
    let mut out = Vec::with_capacity(h.len());
    let mut k = 0;
    for &n in h {
        out.push((k..k + n).map(Some).collect());
        k += n;
    }
    out
}

/// Like Windows Terminal's Alt+Shift+- / Alt+Shift+=: pane `active` splits in two. Down, a cell goes right under it
/// in its column, the two sharing its height; right, a column of one goes right after its column, the two sharing
/// its width. Every other cell keeps its pane and its size.
pub(crate) fn split_layout(h: &[usize], colr: &[f64], rowr: &[Vec<f64>], home: &Homes, active: usize, right: bool) -> std::result::Result<Regrid, GridLimit> {
    if h.is_empty() {
        return Err(GridLimit::One);
    }
    let (c, r) = slot(h, active);
    if right && h.len() >= 4 {
        return Err(GridLimit::Cols);
    }
    if !right && h[c] >= 4 {
        return Err(GridLimit::Rows);
    }
    let (c, r) = if right { (c + 1, None) } else { (c, Some(r + 1)) };
    Ok(insert_cell(h, colr, rowr, home, c, r, f64::INFINITY))
}

// A new cell: a column of one at `c` (`r` None), or row `r` of column `c`. The cell before it (the first one: the
// next) gives it `share` of its ratio, or half when it has no more than that. The caller has checked the 4×4.
fn insert_cell(h: &[usize], colr: &[f64], rowr: &[Vec<f64>], home: &Homes, c: usize, r: Option<usize>, share: f64) -> Regrid {
    let (mut colr, mut rowr) = ratios_for(h, colr, rowr);
    let (mut heights, mut cells) = (h.to_vec(), cells_of(h));
    let put = |v: &mut Vec<f64>, at: usize| {
        let from = &mut v[at.saturating_sub(1)];
        let take = if *from > share { share } else { *from / 2.0 };
        *from -= take;
        v.insert(at, take);
    };
    if let Some(r) = r {
        put(&mut rowr[c], r);
        heights[c] += 1;
        cells[c].insert(r, None);
    } else {
        put(&mut colr, c);
        rowr.insert(c, vec![1.0]);
        heights.insert(c, 1);
        cells.insert(c, vec![None]);
    }
    let to = heights[..c].iter().sum::<usize>() + r.unwrap_or(0);
    let (perm, home, fresh) = regrid_slots(h, &cells, home, |(hc, hr)| {
        Some(match r {
            None if hc >= c => (hc + 1, hr),
            Some(r) if hc == c && hr >= r => (hc, hr + 1),
            _ => (hc, hr),
        })
    });
    Regrid { heights, colr, rowr, perm, home, to, fresh }
}

/// Where a pane was when it closed: its cell, whether its column went with it, and its part of the width (a whole
/// column) or of its column's height.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct PaneSpot {
    pub(crate) col: usize,
    pub(crate) row: usize,
    pub(crate) whole: bool,
    pub(crate) share: f64,
}

pub(crate) fn pane_spot(h: &[usize], colr: &[f64], rowr: &[Vec<f64>], i: usize) -> PaneSpot {
    let (col, row) = slot(h, i);
    let (colr, rowr) = ratios_for(h, colr, rowr);
    let whole = h[col] == 1;
    PaneSpot { col, row, whole, share: if whole { colr[col] } else { rowr[col][row] } }
}

/// Ctrl+Shift+T: close_layout undone, the pane back in its cell with its room taken back from the cell that got it.
/// The grid changed since: the nearest cell there is, along the other axis when its own is full; only 16 panes stop it.
pub(crate) fn reopen_layout(h: &[usize], colr: &[f64], rowr: &[Vec<f64>], home: &Homes, s: &PaneSpot) -> std::result::Result<Regrid, GridLimit> {
    let own = s.col.min(h.len().saturating_sub(1)); // the column it was in
    let near = (0..h.len()).filter(|&c| h[c] < 4).min_by_key(|c| c.abs_diff(own));
    let (c, r, share) = match near {
        _ if s.whole && h.len() < 4 => (s.col.min(h.len()), None, s.share),
        Some(c) if c == own && !s.whole => (c, Some(s.row.min(h[c])), s.share),
        _ if h.len() < 4 => (own + 1, None, f64::INFINITY),
        Some(c) => (c, Some(s.row.min(h[c])), f64::INFINITY),
        None => return Err(GridLimit::Full),
    };
    Ok(insert_cell(h, colr, rowr, home, c, r, share))
}

/// Like Windows Terminal's Ctrl+Shift+W: pane `active` closes and the cell before it (above, else to the left;
/// the first one: the next) takes its room and the focus. Every other cell keeps its pane and its size. A column
/// closed whole widens the one beside it; the focus goes to `prev` (Ctrl+`'s pane, e.g. the one split) if it is in
/// there, else to the same row.
pub(crate) fn close_layout(h: &[usize], colr: &[f64], rowr: &[Vec<f64>], home: &Homes, active: usize, prev: Option<usize>) -> std::result::Result<Regrid, GridLimit> {
    if h.iter().sum::<usize>() <= 1 {
        return Err(GridLimit::One);
    }
    let (c, r) = slot(h, active);
    let (mut colr, mut rowr) = ratios_for(h, colr, rowr);
    let (mut heights, mut cells) = (h.to_vec(), cells_of(h));
    let whole = h[c] == 1; // its column goes with it
    let to = if whole {
        let share = colr.remove(c);
        rowr.remove(c);
        heights.remove(c);
        cells.remove(c);
        let t = c.saturating_sub(1);
        colr[t] += share;
        let beside = if c > 0 { c - 1 } else { c + 1 }; // that column's number before
        let row = prev.filter(|&p| p != active && p < h.iter().sum()).map(|p| slot(h, p)).filter(|&(pc, _)| pc == beside).map_or(r, |(_, pr)| pr);
        heights[..t].iter().sum::<usize>() + row.min(heights[t] - 1)
    } else {
        let share = rowr[c].remove(r);
        heights[c] -= 1;
        cells[c].remove(r);
        let t = r.saturating_sub(1);
        rowr[c][t] += share;
        heights[..c].iter().sum::<usize>() + t
    };
    let (perm, home, _) = regrid_slots(h, &cells, home, |(hc, hr)| match whole {
        true if hc == c => None,
        true if hc > c => Some((hc - 1, hr)),
        false if hc == c && hr == r => None,
        false if hc == c && hr > r => Some((hc, hr - 1)),
        _ => Some((hc, hr)),
    });
    Ok(Regrid { heights, colr, rowr, perm, home, to, fresh: None })
}

/// The status line's word when a split, close or reopen by key can't be done.
pub(crate) fn grid_limit_note(e: GridLimit, ko: bool) -> &'static str {
    match (e, ko) {
        (GridLimit::Cols, false) => "Panes go up to 4 columns — split down with Alt+Shift+- instead, or close one with Ctrl+Shift+W",
        (GridLimit::Cols, true) => "패널 열은 4개까지 — Alt+Shift+-로 아래로 나누거나 Ctrl+Shift+W로 하나를 닫으세요",
        (GridLimit::Rows, false) => "A column holds up to 4 panes — split right with Alt+Shift+= instead",
        (GridLimit::Rows, true) => "한 열에는 패널을 4개까지 둘 수 있음 — Alt+Shift+=로 오른쪽에 나누세요",
        (GridLimit::One, false) => "This is the only pane — there is nothing to close",
        (GridLimit::One, true) => "패널이 1개뿐이라 닫을 수 없음",
        (GridLimit::Full, false) => "No room to bring the closed pane back — all 16 panes are in use",
        (GridLimit::Full, true) => "닫은 패널을 되살릴 자리가 없음 — 패널 16개를 모두 쓰는 중",
    }
}

/// Whether a splitter held since the press is still in the layout: the grid may have changed under it (a session
/// opened by key mid-drag). Not, and the drag ends rather than indexing a column or row that is gone.
pub(crate) fn drag_fits(d: Hit, colr: &[f64], rowr: &[Vec<f64>]) -> bool {
    match d {
        Hit::Side => true,
        Hit::Col(k) => k + 1 < colr.len(),
        Hit::Row(c, k) => rowr.get(c).is_some_and(|r| k + 1 < r.len()),
    }
}

pub(crate) fn cell_rect(g: &Geo, h: &[usize], i: usize) -> RECT {
    let (c, r) = slot(h, i);
    let ((x0, x1), (y0, y1)) = (g.xs[c], g.ys[c][r]);
    RECT { left: x0, top: y0, right: x1, bottom: y1 }
}

// Inside a pane plate: icon buttons, address pill, ⇄, filter pill on top; the Explorer view below.
// Whatever a narrow bar folds away is zero wide (see pane_geo_at).
#[derive(PartialEq, Debug)]
pub(crate) struct PaneGeo {
    pub(crate) num: RECT,      // pane number (Ctrl+N); zero width when the pane is too narrow
    pub(crate) btn: [RECT; 4], // back, forward, up, open-in
    pub(crate) addr: RECT,
    pub(crate) filt: RECT,
    pub(crate) fav: RECT,
    pub(crate) tabs: RECT, // tab strip between the bar and the list; empty while tabs are off
    pub(crate) view: RECT,
}

/// The header field a focused edit spreads over a narrow, folded bar: the address (Ctrl+L, F4, F6) or the filter (Ctrl+F).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Wide {
    No,
    Addr,
    Filt,
}

pub(crate) fn pane_geo(w: i32, h: i32, dpi: i32) -> PaneGeo {
    let (tabs, dense, big) = (TABS_ON.load(Ordering::Relaxed), DENSE_ON.load(Ordering::Relaxed), BIG_ON.load(Ordering::Relaxed));
    pane_geo_at(w, h, dpi, bar_grow_now(dpi), tabs, dense, big, Wide::No, rounded())
}

/// The corner radius of the pane and folder tree plates on Windows 11 (rounded()): the address and filter pills'
/// own, as Explorer's and Settings' cards.
pub(crate) fn card_radius(dpi: i32) -> i32 {
    4 * dpi / 96
}

// pane_geo with the text growth, the tab strip and the focused field given rather than read: the bar and its pills
// and buttons are `grow` px taller (widths stay; the vertical inset is the same), the tab strip too.
// A narrow bar folds the way a browser toolbar or VS Code's command bar does, so nothing overlaps or thins to a thread:
// the filter to its icon, then forward, ⇄, ★, back go (their keys still work), then the address. What stays keeps
// its shape; what goes is zero wide in its place (menus still open from there). From s(272) on (s(312) with Bigger
// buttons), nothing folds.
// `round`: the plate's corners are rounded (rounded()), so the list keeps card_radius off the bottom edge and its
// square corners stay inside the plate's curve, clear of its ring.
// `dense`: Compact spacing (View menu) — only the tab strip is thinner; the bar keeps its height.
// `big`: Bigger buttons (View menu) — the bar's buttons are s(32) wide, not s(24); their height comes with `grow` (bar_grow).
#[allow(clippy::too_many_arguments)]
pub(crate) fn pane_geo_at(w: i32, h: i32, dpi: i32, grow: i32, tabs: bool, dense: bool, big: bool, wide: Wide, round: bool) -> PaneGeo {
    let s = |v: i32| v * dpi / 96;
    let (bar, bh, b, pad, gap) = (s(30) + grow, s(22) + grow, s(if big { 32 } else { 24 }), s(4), s(2));
    let strip = tab_strip_h_at(dpi, grow, tabs, dense);
    let y = (bar - bh) / 2;
    let r = |x: i32, wd: i32| RECT { left: x, top: y, right: x + wd.max(0), bottom: y + bh };
    let fw0 = s(150).min((w - 2 * pad - 5 * b) / 3).max(0);
    // pane number at the far left, only while the address edit (pill minus its s(8)/s(6) insets) keeps s(32) on
    // the unfolded bar: it shows from the same width as before folding came in
    let open0 = w - pad - b - gap - fw0 - gap - b;
    let nw = s(18);
    let nw = if open0 - s(4) - (pad + 3 * b + s(4) + nw) >= s(8) + s(6) + s(32) { nw } else { 0 };
    let x = pad + nw;
    let fw = if fw0 >= s(48) { fw0 } else { b }; // the filter folds to its icon slot (search icon / filter badge)
    // the bar with the first k of forward, ⇄, ★, back gone: (back, forward, up, ⇄, filter, ★, address left, right)
    let lay = |k: usize| {
        let on = |n: usize, wd: i32| if k > n { 0 } else { wd };
        let back = r(x, on(3, b));
        let fwd = r(back.right, on(0, b));
        let up = r(fwd.right, b);
        let fav = if k > 2 { r(w - pad, 0) } else { r(w - pad - b, b) };
        let filt = r(if k > 2 { w - pad - fw } else { fav.left - gap - fw }, fw);
        let open = if k > 1 { r(filt.left - gap, 0) } else { r(filt.left - gap - b, b) };
        let end = if k > 1 { filt.left } else { open.left } - s(4);
        (back, fwd, up, open, filt, fav, up.right + s(4), end)
    };
    let k = (0..4).find(|&k| lay(k).7 - lay(k).6 >= s(48)).unwrap_or(4);
    let (back, fwd, mut up, mut open, mut filt, mut fav, ax, end) = lay(k);
    // the address goes under s(24); then, below any real pane, the filter icon and up if they no longer fit
    let mut addr = if end - ax >= s(24) { r(ax, end - ax) } else { r(ax.min(filt.left), 0) };
    if filt.left < up.right {
        filt = r(w - pad, 0);
    }
    if up.right > w - pad {
        up = r(up.left, 0);
    }
    // a focused folded field spreads from the buttons on the left to the end (if that leaves a pill of its kind);
    // what it covers goes for the while. Back, forward and up never move with the focus, so a click on one still
    // lands as the edit loses focus
    let span = r(up.right + s(4), w - pad - up.right - s(4));
    let spread = match wide {
        Wide::Addr => (k > 0 || addr.right == addr.left) && span.right - span.left >= s(24),
        Wide::Filt => (fw0 < s(48) || filt.right == filt.left) && span.right - span.left >= s(48),
        Wide::No => false,
    };
    if spread {
        (addr, filt) = if wide == Wide::Addr { (span, r(span.right, 0)) } else { (r(span.left, 0), span) };
        (open, fav) = (r(open.left.max(span.left), 0), r(fav.left.max(span.left), 0));
    }
    PaneGeo {
        num: r(pad, nw),
        btn: [back, fwd, up, open],
        addr,
        filt,
        fav,
        tabs: RECT { left: s(2), top: bar, right: w - s(2), bottom: bar + strip },
        // 2px in, so the active ring stays visible around the list (rounded: the corner radius off the bottom)
        view: RECT { left: s(2), top: bar + strip, right: w - s(2), bottom: (h - if round { card_radius(dpi) } else { s(2) }).max(bar + strip) },
    }
}

// The tab strip's height: grown with the Text size as the bar is, none while tabs are off. `dense` (Compact
// spacing): s(22) rather than s(26), still room for the s(3) top inset, the s(16) icon and the hot × square.
pub(crate) fn tab_strip_h_at(dpi: i32, grow: i32, tabs: bool, dense: bool) -> i32 {
    if tabs { (if dense { 22 } else { 26 }) * dpi / 96 + grow } else { 0 }
}

// The outer margin and the gap between panes (geo): s(8) each, s(4) with Compact spacing — still a splitter wide
// enough to grab (hit() takes the whole gap), and the hover mark (gap_line) shows it. Bigger
// buttons (`big`): the gap s(12), easier still to grab; the margin stays.
pub(crate) fn pad_gap(dpi: i32, dense: bool, big: bool) -> (i32, i32) {
    let pad = (if dense { 4 } else { 8 }) * dpi / 96;
    (pad, if big { 12 * dpi / 96 } else { pad })
}

// The narrowest tab that keeps its folder icon and s(24) of name (up to the × with several tabs): tab_icon_rect's
// own bound, so every tab at least this wide has its icon and (several, over s(64)) its ×.
pub(crate) fn tab_least(several: bool, dpi: i32) -> i32 {
    let s = |v: i32| v * dpi / 96;
    s(28) + if several { s(22) } else { s(8) } + s(24)
}

// Tabs as wide as their names want (`wants`, tab_want), each within [tab_least, s(170)], then a '+' after the last.
// Short of room, the longest give way first to one cap (as water filling), so short names stay whole; when even
// the narrowest tabs don't fit, all share the strip evenly as before. Never depends on which tab is current.
pub(crate) fn tab_rects(strip: RECT, wants: &[i32], dpi: i32) -> (Vec<RECT>, RECT) {
    let s = |v: i32| v * dpi / 96;
    let (pad, plus) = (s(4), s(24));
    let n = wants.len() as i32;
    let room = (strip.right - strip.left - 2 * pad - plus).max(0);
    let least = tab_least(n > 1, dpi);
    let widths: Vec<i32> = if n == 0 {
        Vec::new()
    } else if least * n > room {
        vec![(room / n).min(s(170)); n as usize]
    } else {
        let want: Vec<i32> = wants.iter().map(|&w| w.clamp(least, s(170))).collect();
        let mut sorted = want.clone();
        sorted.sort_unstable();
        // the highest cap that fits: tabs under it keep their width, the rest share what is left
        let (mut left, mut cap) = (room, i32::MAX);
        for (k, &w) in sorted.iter().enumerate() {
            let rest = n - k as i32;
            if w * rest > left {
                cap = left / rest;
                break;
            }
            left -= w;
        }
        want.iter().map(|&w| w.min(cap)).collect()
    };
    let mut x = strip.left + pad;
    let tabs: Vec<RECT> = widths
        .iter()
        .map(|&w| {
            x += w;
            RECT { left: x - w, top: strip.top + s(3), right: x, bottom: strip.bottom }
        })
        .collect();
    (tabs, RECT { left: x, top: strip.top + s(3), right: x + plus, bottom: strip.bottom })
}

// The × on a tab, at its right end; only on tabs wide enough to keep some name.
pub(crate) fn tab_close_rect(tab: RECT, dpi: i32) -> Option<RECT> {
    let s = |v: i32| v * dpi / 96;
    (tab.right - tab.left >= s(64)).then(|| RECT { left: tab.right - s(22), right: tab.right - s(4), ..tab })
}

// The folder icon's square at a tab's left (s(16), centred top to bottom); the name then starts at s(28).
// Decided for the whole strip (all tabs at least tab_least, or all as wide): `close` = several tabs, so the
// tightest name room is the current tab's, up to its ×. None when that would leave under s(24) of name.
pub(crate) fn tab_icon_rect(tab: RECT, close: bool, dpi: i32) -> Option<RECT> {
    let s = |v: i32| v * dpi / 96;
    let end = if close { s(22) } else { s(8) };
    if tab.right - tab.left - s(28) - end < s(24) {
        return None;
    }
    let (left, top) = (tab.left + s(8), tab.top + (tab.bottom - tab.top - s(16)) / 2);
    Some(RECT { left, top, right: left + s(16), bottom: top + s(16) })
}

pub(crate) fn inside(r: RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

// The search icon / filter chip at the filter pill's left, where the edit doesn't reach (it starts at s(24)).
// A pill too narrow for an edit is the folded icon slot: all of it is the icon (s(32) wide with Bigger buttons).
pub(crate) fn filter_icon_rect(filt: RECT, s24: i32) -> Option<RECT> {
    let r = if filt.right - filt.left < 2 * s24 { filt } else { RECT { right: filt.left + s24, ..filt } };
    (r.right > r.left).then_some(r)
}

// Colour label strip along the pane's top edge: inside the border, above the buttons and fields. On a rounded
// plate (`round`) it keeps off the top corners, starting and ending where their curve does.
pub(crate) fn tint_band(w: i32, dpi: i32, active: bool, round: bool) -> RECT {
    let s = |v: i32| v * dpi / 96;
    let inset = if active { s(2) } else { 1 };
    let side = if round { card_radius(dpi).max(inset) } else { inset };
    let top = pane_geo(w, s(100), dpi).num.top;
    RECT { left: side, top: inset, right: w - side, bottom: inset + s(3).min(top - inset) }
}

// A pane's colour label in this theme: one of the selection colour presets (the light ones under high
// contrast, whose presets are all Windows' highlight, so labels stay told apart).
pub(crate) fn tint_color(k: u8) -> Option<u32> {
    (1..=6).contains(&k).then(|| theme_pal(DARK_ON.load(Ordering::Relaxed)).accents[k as usize - 1].1)
}

pub(crate) fn tint_name(k: u8) -> &'static str {
    tr(ACCENT_EN[k as usize - 1], LIGHT.accents[k as usize - 1].0)
}

/// A `t` px line down the middle of splitter `d`: the drag guide and the hover mark. None if `g` has no such splitter.
pub(crate) fn gap_line(g: &Geo, d: Hit, t: i32) -> Option<RECT> {
    let vbar = |x: i32| RECT { left: x - t / 2, top: g.top, right: x - t / 2 + t, bottom: g.bot };
    match d {
        Hit::Side => g.tree.then(|| vbar(g.pad + g.side + g.gap / 2)),
        Hit::Col(k) if !g.zoom => {
            g.xs.get(k + 1)?;
            Some(vbar(g.xs[k].1 + g.gap / 2))
        }
        Hit::Row(c, k) if !g.zoom => {
            let (x0, x1) = *g.xs.get(c)?;
            g.ys.get(c)?.get(k + 1)?;
            let y = g.ys[c][k].1 + g.gap / 2;
            Some(RECT { left: x0, top: y - t / 2, right: x1, bottom: y - t / 2 + t })
        }
        _ => None,
    }
}

pub(crate) fn hit(g: &Geo, x: i32, y: i32) -> Option<Hit> {
    if y < g.top || y >= g.bot {
        return None;
    }
    if x >= g.pad + g.side && x < g.gx {
        return Some(Hit::Side);
    }
    if x < g.gx || g.zoom {
        return None;
    }
    let between = |v: &[(i32, i32)], p: i32| v.windows(2).position(|w| p >= w[0].1 && p < w[1].0);
    if let Some(k) = between(&g.xs, x) {
        return Some(Hit::Col(k));
    }
    // row gaps belong to one column: rows no longer line up across columns
    let c = g.xs.iter().position(|&(a, b)| x >= a && x < b)?;
    between(&g.ys[c], y).map(|k| Hit::Row(c, k))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rc(l: i32, t: i32, r: i32, b: i32) -> RECT {
        RECT { left: l, top: t, right: r, bottom: b }
    }

    #[test]
    fn layout_button_map() {
        let even = |n: usize| vec![1.0 / n as f64; n];
        let r = rc(4, 3, 22, 17); // the icon slot at 100%: 18 x 14
        for h in [vec![1], vec![2, 1, 2], vec![4, 4, 4, 4], vec![1, 3]] {
            let rowr: Vec<_> = h.iter().map(|&n| even(n)).collect();
            let m = layout_map(&h, &even(h.len()), &rowr, r, 1);
            assert_eq!(m.len(), h.iter().sum::<usize>());
            for (i, a) in m.iter().enumerate() {
                assert!(a.left >= r.left && a.top >= r.top && a.right <= r.right && a.bottom <= r.bottom && a.right > a.left && a.bottom > a.top);
                for b in &m[i + 1..] {
                    assert!(a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top, "{h:?}: {a:?} overlaps {b:?}");
                }
            }
        }
        // slot order: down the first column, then the next
        let m = layout_map(&[2, 1], &even(2), &[even(2), even(1)], r, 1);
        assert!(m[0].left == m[1].left && m[0].top < m[1].top && m[2].left > m[0].left);
        // too small for 5 columns of 1 px gaps, or ratios that don't match: nothing (the glyph instead)
        assert!(layout_map(&[1; 5], &even(5), &vec![even(1); 5], rc(0, 0, 8, 8), 1).is_empty());
        assert!(layout_map(&[2, 2], &even(2), &[even(2)], r, 1).is_empty());
    }

    #[test]
    fn window_taken_to_another_monitor() {
        let (lap, big) = (rc(0, 0, 1920, 1040), rc(1920, 0, 4480, 1400)); // work areas, taskbar at the bottom
        let win = rc(100, 50, 1300, 850);
        // same monitor, same DPI: where it is
        assert_eq!(to_monitor(win, lap, lap, 96, 96), win);
        // to a bigger one at the same DPI: same size, same share of the room around it
        let r = to_monitor(win, lap, big, 96, 96);
        assert_eq!((r.right - r.left, r.bottom - r.top), (1200, 800));
        assert_eq!((r.left, r.top), (1920 + (100.0 / 720.0 * 1360.0f64).round() as i32, (50.0 / 240.0 * 600.0f64).round() as i32));
        // centred stays centred, against the right / bottom edge stays there
        let mid = to_monitor(rc(360, 120, 1560, 920), lap, big, 96, 96);
        assert_eq!((mid.left - big.left, big.right - mid.right), (680, 680));
        let edge = to_monitor(rc(720, 240, 1920, 1040), lap, big, 96, 96);
        assert_eq!((edge.right, edge.bottom), (big.right, big.bottom));
        // and back: where it was
        assert_eq!(to_monitor(r, big, lap, 96, 96), win);
        // a screen left of the main one (negative corner), 150% there: 1.5 times the pixels, still inside
        let left = rc(-2560, -200, 0, 1240);
        let r = to_monitor(win, lap, left, 96, 144);
        assert_eq!((r.right - r.left, r.bottom - r.top), (1800, 1200));
        assert!(r.left >= left.left && r.right <= left.right && r.top >= left.top && r.bottom <= left.bottom);
        // 150% to 100%: two thirds
        let r = to_monitor(rc(-2400, 0, -600, 1200), left, lap, 144, 96);
        assert_eq!((r.right - r.left, r.bottom - r.top), (1200, 800));
        // bigger than the work area there (or scaled up past it): fills it, never past an edge
        let small = rc(0, 0, 1280, 680);
        assert_eq!(to_monitor(rc(1920, 0, 4480, 1400), big, small, 96, 96), small);
        assert_eq!(to_monitor(win, lap, small, 96, 192), small);
        // an unknown DPI (0) is no division by zero
        let r = to_monitor(win, lap, big, 0, 0);
        assert_eq!(r.right - r.left, 1200);
    }

    #[test]
    fn restore_rect_taken_to_another_monitor() {
        // rcNormalPosition counts from the work area's corner: a taskbar on the left of the target shifts it back
        let a = MonArea { mon: rc(0, 0, 1920, 1080), work: rc(0, 0, 1920, 1040), dpi: 96 };
        let b = MonArea { mon: rc(1920, 0, 3840, 1080), work: rc(1968, 0, 3840, 1080), dpi: 96 };
        let saved = rc(100, 50, 1300, 850);
        let r = normal_to_monitor(saved, a, b);
        let screen = to_monitor(saved, a.work, b.work, 96, 96);
        assert_eq!(r, rc(screen.left - 48, screen.top, screen.right - 48, screen.bottom));
        // taskbar on top of the source: its offset added before the move
        let top = MonArea { mon: rc(0, 0, 1920, 1080), work: rc(0, 40, 1920, 1080), dpi: 96 };
        assert_eq!(normal_to_monitor(rc(0, 0, 1200, 800), top, a), placed_rect(to_monitor(rc(0, 40, 1200, 840), top.work, a.work, 96, 96), a.mon, a.work));
        // the same monitor: unchanged
        assert_eq!(normal_to_monitor(rc(2000, 50, 3200, 850), b, b), rc(2000, 50, 3200, 850));
    }

    #[test]
    fn monitor_setup_places() {
        // listed in any order, the same setup gives the same text; negative corners (a screen left of / above the main one)
        let (lap, desk) = ([0, 0, 1920, 1080], [-2560, -360, 0, 1080]);
        assert_eq!(mon_sig(&[lap, desk]), "-2560,-360,0,1080;0,0,1920,1080");
        assert_eq!(mon_sig(&[desk, lap]), mon_sig(&[lap, desk]));
        assert_eq!(mon_sig(&[lap]), "0,0,1920,1080");
        let (office, home) = (mon_sig(&[lap, desk]), mon_sig(&[lap]));
        let (big, small, moved) = ([-2500, 0, -100, 1000, 1], [100, 100, 1100, 800, 0], [200, 100, 1200, 800, 0]);

        // a new setup is noted at once, at the front; the same one already in front stays put (same ini text)
        let mut p = Vec::new();
        assert_eq!(remember_place(&mut p, &office, big, None), None);
        assert_eq!(remember_place(&mut p, &home, small, Some(small)), None); // first time seen: noted despite the hold
        assert_eq!(p, vec![(home.clone(), small), (office.clone(), big)]);
        let before = p.clone();
        remember_place(&mut p, &home, small, None);
        assert_eq!(p, before);

        // back at the office: where Windows put the window does not overwrite the office place ...
        let squeezed = [0, 0, 1900, 1000, 0];
        assert_eq!(remember_place(&mut p, &office, squeezed, Some(squeezed)), Some(squeezed));
        assert_eq!(p, before);
        // ... until the window moves away from there: then it is noted and goes to the front
        assert_eq!(remember_place(&mut p, &office, big, Some(squeezed)), None);
        assert_eq!(p, vec![(office.clone(), big), (home.clone(), small)]);
        remember_place(&mut p, &home, moved, None);
        assert_eq!(p[0], (home.clone(), moved));

        // WIN_PLACES at most: the setup used longest ago goes
        let sigs: Vec<String> = (1..=WIN_PLACES as i32 + 1).map(|i| mon_sig(&[[0, 0, 1000 + i, 800]])).collect();
        let mut q = Vec::new();
        for (i, g) in sigs.iter().enumerate() {
            remember_place(&mut q, g, [i as i32, 0, 10, 10, 0], None);
        }
        assert_eq!(q.len(), WIN_PLACES);
        assert_eq!(q[0].0, sigs[WIN_PLACES]);
        assert!(!q.iter().any(|(g, _)| *g == sigs[0]));

        // opening: this setup's place, else win= (also with no monitor list at all)
        let win = Some([1, 2, 3, 4, 0]);
        assert_eq!(pick_place(&p, Some(office.as_str()), win), Some(big));
        assert_eq!(pick_place(&p, Some(home.as_str()), None), Some(moved));
        assert_eq!(pick_place(&p, Some("0,0,800,600"), win), win);
        assert_eq!(pick_place(&p, None, win), win);
        assert_eq!(pick_place(&[], Some(home.as_str()), None), None);
    }

    #[test]
    fn bars_grow_with_text_size() {
        let r = |l, t, rr, b| RECT { left: l, top: t, right: rr, bottom: b };
        // default text size (grow 0): the same pixels as before
        assert_eq!(bars_h(96, 0), (34, 24, 24));
        assert_eq!(bars_h(144, 0), (51, 36, 36));
        for dpi in [96, 120, 144, 192] {
            assert_eq!(tab_strip_h_at(dpi, 0, true, false), 26 * dpi / 96);
            assert_eq!(tab_strip_h_at(dpi, 8, false, false), 0); // tabs off: no strip, grown or not
            // Compact spacing: s(22), grown the same; off stays none
            assert_eq!(tab_strip_h_at(dpi, 0, true, true), 22 * dpi / 96);
            assert_eq!(tab_strip_h_at(dpi, 8, true, true), 22 * dpi / 96 + 8);
            assert_eq!(tab_strip_h_at(dpi, 8, false, true), 0);
            assert_eq!((pad_gap(dpi, false, false), pad_gap(dpi, true, false)), ((8 * dpi / 96, 8 * dpi / 96), (4 * dpi / 96, 4 * dpi / 96)));
            assert_eq!(pad_gap(dpi, false, true), (8 * dpi / 96, 12 * dpi / 96)); // Bigger buttons: the gap only
        }
        let pg = pane_geo_at(800, 400, 96, 0, true, false, false, Wide::No, false);
        assert_eq!(pg.addr.top, 4);
        assert_eq!(pg.addr.bottom, 26);
        assert_eq!(pg.num, r(4, 4, 22, 26));
        assert_eq!(pg.btn[0], r(22, 4, 46, 26));
        assert_eq!(pg.fav, r(772, 4, 796, 26));
        assert_eq!(pg.tabs, r(2, 30, 798, 56));
        assert_eq!(pg.view, r(2, 56, 798, 398));
        assert_eq!(pane_geo_at(800, 400, 96, 0, false, false, false, Wide::No, false).view, r(2, 30, 798, 398));
        let p0 = pane_geo_at(1000, 500, 144, 0, true, false, false, Wide::No, false);
        assert_eq!((p0.addr.top, p0.addr.bottom, p0.tabs.top, p0.tabs.bottom, p0.view.top), (6, 39, 45, 84, 84));

        // Text size 100 .. 225 % at common DPIs: everything still holds its text
        for dpi in [96, 120, 144, 168, 192] {
            for pct in [100, 125, 150, 175, 200, 225] {
                let lf = (12 * dpi * pct + 4800) / 9600;
                let tm = (lf * 4 + 2) / 3 + 1; // Segoe UI's line is about 4/3 of its em, one more for GDI rounding
                let grow = crate::text_grow(-lf, tm, dpi);
                let ctx = format!("dpi {dpi} text {pct}%: lf {lf} tm {tm} grow {grow}");
                let (top, btn_h, status_h) = bars_h(dpi, grow);
                assert!(btn_h >= tm && 5 * dpi / 96 + btn_h <= top, "toolbar {ctx}");
                assert!(status_h >= tm, "status {ctx}");
                let pg = pane_geo_at(800, 400, dpi, grow, true, false, false, Wide::No, false);
                for p in [pg.addr, pg.filt] {
                    assert!(p.bottom - p.top >= tm + 2, "edit in pill {ctx}"); // layout_pane's edit is fh + 2 tall
                    assert!(p.top >= 0 && p.bottom <= pg.tabs.top, "pill in bar {ctx}");
                }
                // the fields keep their distance from the top, so the colour label band above them stays as it is
                assert_eq!(pg.addr.top, pane_geo_at(800, 400, dpi, 0, true, false, false, Wide::No, false).addr.top, "{ctx}");
                let (tabs, plus) = tab_rects(pg.tabs, &[40, 120, 300], dpi);
                for t in tabs.iter().chain([&plus]) {
                    assert!(t.bottom - t.top >= tm && t.bottom <= pg.view.top, "tab {ctx}");
                }
                assert!(pg.view.bottom - pg.view.top > 0, "{ctx}");
                // Compact spacing: the bar and its fields as they were, a thinner strip whose tabs still hold the
                // text and the s(16) icon, the list s(4) taller
                let d = pane_geo_at(800, 400, dpi, grow, true, true, false, Wide::No, false);
                assert_eq!((d.addr, d.filt, d.num, d.btn, d.fav, d.tabs.top), (pg.addr, pg.filt, pg.num, pg.btn, pg.fav, pg.tabs.top), "{ctx}");
                assert_eq!(d.tabs.bottom - d.tabs.top, 22 * dpi / 96 + grow, "{ctx}");
                assert_eq!((d.view.top, d.view.bottom), (d.tabs.bottom, pg.view.bottom), "{ctx}");
                assert_eq!(pg.view.top - d.view.top, 4 * dpi / 96, "{ctx}");
                let (tabs, plus) = tab_rects(d.tabs, &[40, 120, 300], dpi);
                for t in tabs.iter().chain([&plus]) {
                    assert!(t.bottom - t.top >= tm && t.bottom - t.top >= 16 * dpi / 96 && t.bottom <= d.view.top, "compact tab {ctx}");
                }
                // a squashed pane: the list never gets a negative height
                for h in [0, 20, 60] {
                    let v = pane_geo_at(300, h, dpi, grow, true, false, false, Wide::No, false).view;
                    assert!(v.bottom >= v.top, "list in a {h} px pane {ctx}");
                }
            }
        }
    }

    // A narrow pane's bar folds rather than overlapping or thinning fields to a few pixels; wide bars are as before.
    #[test]
    fn narrow_bar_folds() {
        let r = |l, t, rr, b| RECT { left: l, top: t, right: rr, bottom: b };
        let at = |w, dpi, wide| pane_geo_at(w, 300, dpi, 0, true, false, false, wide, false);
        let p = at(800, 96, Wide::No);
        let row = |p: &PaneGeo| [p.num, p.btn[0], p.btn[1], p.btn[2], p.addr, p.btn[3], p.filt, p.fav];
        let (t, b) = (4, 26);
        assert_eq!(row(&p), [(4, 22), (22, 46), (46, 70), (70, 94), (98, 590), (594, 618), (620, 770), (772, 796)].map(|(x0, x1)| r(x0, t, x1, b)));
        assert_eq!((p.tabs, p.view), (r(2, 30, 798, 56), r(2, 56, 798, 298)));
        let p = at(300, 96, Wide::No);
        assert_eq!(row(&p), [(4, 22), (22, 46), (46, 70), (70, 94), (98, 183), (187, 211), (213, 270), (272, 296)].map(|(x0, x1)| r(x0, t, x1, b)));
        let p = at(1200, 144, Wide::No);
        let (t, b) = (6, 39);
        assert_eq!(row(&p), [(6, 33), (33, 69), (69, 105), (105, 141), (147, 885), (891, 927), (930, 1155), (1158, 1194)].map(|(x0, x1)| r(x0, t, x1, b)));
        assert_eq!((p.tabs, p.view), (r(3, 45, 1197, 84), r(3, 84, 1197, 297)));

        let on = |r: &RECT| r.right > r.left;
        for dpi in [96, 120, 144, 192] {
            let s = |v: i32| v * dpi / 96;
            for grow in [0, 6] {
                let (mut seen, mut unfolded) = ([false; 8], false);
                for w in 40..=900 {
                    let no = pane_geo_at(w, 300, dpi, grow, true, false, false, Wide::No, false);
                    for wide in [Wide::No, Wide::Addr, Wide::Filt] {
                        let p = pane_geo_at(w, 300, dpi, grow, true, false, false, wide, false);
                        let ctx = format!("{w}@{dpi} grow {grow} {wide:?}");
                        // Compact spacing folds the bar the same way: only the strip below it is thinner
                        assert_eq!(row(&pane_geo_at(w, 300, dpi, grow, true, true, false, wide, false)), row(&p), "compact {ctx}");
                        // what shows is inside the plate, in order and apart; whole buttons, real pills
                        let shown: Vec<RECT> = row(&p).into_iter().filter(on).collect();
                        assert!(shown.windows(2).all(|x| x[0].right <= x[1].left), "{ctx}");
                        assert!(shown.iter().all(|r| r.left >= 0 && r.right <= w), "{ctx}");
                        assert!(p.btn.iter().chain([&p.fav]).all(|r| [0, s(24)].contains(&(r.right - r.left))), "{ctx}");
                        let (aw, fw) = (p.addr.right - p.addr.left, p.filt.right - p.filt.left);
                        assert!(aw == 0 || aw >= s(24), "address {aw} {ctx}");
                        assert!(fw == 0 || fw == s(24) || fw >= s(48), "filter {fw} {ctx}");
                        // focus spreads a field but never moves back / forward / up, or the number
                        assert_eq!((&p.btn[..3], p.num), (&no.btn[..3], no.num), "{ctx}");
                        if w >= s(272) {
                            assert_eq!((row(&p), fw >= s(48)), (row(&no), true), "nothing folds {ctx}");
                            assert!(shown.len() == 8, "{ctx}");
                        }
                    }
                    // widening never hides what showed, nor folds the filter again
                    for (k, r) in row(&no).iter().enumerate() {
                        assert!(on(r) || !seen[k], "{k} hides again at {w}@{dpi}");
                        seen[k] |= on(r);
                    }
                    let open = no.filt.right - no.filt.left >= s(48);
                    assert!(open || !unfolded, "filter folds again at {w}@{dpi}");
                    unfolded |= open;
                }
            }
        }
        // 60 px: only up and the filter icon; Ctrl+L / Ctrl+F spread their field over the rest
        let p = at(60, 96, Wide::No);
        assert_eq!(row(&p).map(|r| r.right - r.left), [0, 0, 0, 24, 0, 0, 24, 0]);
        assert_eq!((at(60, 96, Wide::Addr).addr.left, at(60, 96, Wide::Addr).addr.right), (32, 56));
        assert_eq!(at(60, 96, Wide::Filt).filt, p.filt); // no room for a pill: the icon slot stays
        let p = at(100, 96, Wide::Filt);
        assert_eq!((p.filt.left, p.filt.right, p.addr.right - p.addr.left), (32, 96, 0));
        // 150 px: no thread of an address or filter, and ⇄ clear of up
        let p = at(150, 96, Wide::No);
        assert_eq!(row(&p).map(|r| r.right - r.left), [0, 24, 0, 24, 62, 0, 24, 0]);
    }

    // Bigger buttons: every bar button that shows is at least s(32) both ways, the bar folds in the same order without
    // overlapping, a bigger Text size isn't added on top, and the folded filter's whole slot is its icon.
    #[test]
    fn bigger_buttons() {
        let on = |r: &RECT| r.right > r.left;
        let row = |p: &PaneGeo| [p.num, p.btn[0], p.btn[1], p.btn[2], p.addr, p.btn[3], p.filt, p.fav];
        for dpi in [96, 120, 144, 192] {
            let s = |v: i32| v * dpi / 96;
            assert_eq!((bar_grow(0, false, dpi), bar_grow(7, false, dpi)), (0, 7)); // off: the Text size's alone
            assert_eq!((bar_grow(0, true, dpi), bar_grow(s(16), true, dpi)), (s(32) - s(22), s(16)));
            // the toolbar: both ends' fixed buttons stay apart at the narrowest width that widens them
            assert_eq!((tb_extra(false, s(900), dpi), tb_extra(true, s(440) - 1, dpi), tb_extra(true, s(440), dpi)), (0, 0, s(8)));
            let bw = s(32) + s(8);
            assert!(s(8) + s(70) + 5 * (s(4) + bw) <= s(440) - s(8) - bw - s(8) - s(78), "{dpi}");
            for grow in [bar_grow(0, true, dpi), bar_grow(s(16), true, dpi)] {
                let mut seen = [false; 8];
                for w in 40..=900 {
                    let at = |wide| pane_geo_at(w, 300, dpi, grow, true, false, true, wide, false);
                    let no = at(Wide::No);
                    for wide in [Wide::No, Wide::Addr, Wide::Filt] {
                        let p = at(wide);
                        let ctx = format!("{w}@{dpi} grow {grow} {wide:?}");
                        let shown: Vec<RECT> = row(&p).into_iter().filter(on).collect();
                        assert!(shown.windows(2).all(|x| x[0].right <= x[1].left), "{ctx}");
                        assert!(shown.iter().all(|r| r.left >= 0 && r.right <= w && r.bottom <= p.tabs.top), "{ctx}");
                        assert!(p.btn.iter().chain([&p.fav]).filter(|r| on(r)).all(|r| r.right - r.left == s(32) && r.bottom - r.top >= s(32)), "{ctx}");
                        let fw = p.filt.right - p.filt.left;
                        assert!([0, s(32)].contains(&fw) || fw >= s(48), "filter {fw} {ctx}");
                        assert!(fw != s(32) || filter_icon_rect(p.filt, s(24)) == Some(p.filt), "{ctx}");
                        // the focus moves none of the buttons at the left
                        assert_eq!((&p.btn[..3], p.num), (&no.btn[..3], no.num), "{ctx}");
                        assert!(w < s(312) || (shown.len() == 8 && fw >= s(48)), "nothing folds {ctx}");
                    }
                    // gone in this order: forward, ⇄, ★, back; and widening never hides one again
                    let [_, back, fwd, _, _, open, _, fav] = row(&no).map(|r| on(&r));
                    assert!((!fwd || open) && (!open || fav) && (!fav || back), "{w}@{dpi}");
                    for (k, r) in row(&no).iter().enumerate() {
                        assert!(on(r) || !seen[k], "{k} hides again at {w}@{dpi}");
                        seen[k] |= on(r);
                    }
                }
            }
        }
    }

    #[test]
    fn nudge_targets() {
        // columns of 2 and 1 rows: slots 0, 1 in column 0, slot 2 in column 1
        let h = [2, 1];
        assert_eq!(nudge_target(&h, 0, 1, 0), Some((Hit::Col(0), 1)));
        assert_eq!(nudge_target(&h, 1, -1, 0), Some((Hit::Col(0), -1)));
        // the last column moves its left boundary, the same way as the arrow
        assert_eq!(nudge_target(&h, 2, 1, 0), Some((Hit::Col(0), 1)));
        assert_eq!(nudge_target(&h, 2, -1, 0), Some((Hit::Col(0), -1)));
        assert_eq!(nudge_target(&h, 0, 0, 1), Some((Hit::Row(0, 0), 1)));
        assert_eq!(nudge_target(&h, 1, 0, -1), Some((Hit::Row(0, 0), -1)));
        assert_eq!(nudge_target(&h, 2, 0, 1), None); // one row in column 1
        // one pane: nothing to move
        assert_eq!(nudge_target(&[1], 0, 1, 0), None);
        assert_eq!(nudge_target(&[1], 0, 0, -1), None);
        assert_eq!(nudge_target(&[], 0, 1, 0), None);
        // 4x4: slot 6 = column 1, row 2; slot 15 = last column, last row
        let g = [4, 4, 4, 4];
        assert_eq!(nudge_target(&g, 6, 1, 0), Some((Hit::Col(1), 1)));
        assert_eq!(nudge_target(&g, 6, 0, -1), Some((Hit::Row(1, 2), -1)));
        assert_eq!(nudge_target(&g, 15, -1, 0), Some((Hit::Col(2), -1)));
        assert_eq!(nudge_target(&g, 15, 0, 1), Some((Hit::Row(3, 2), 1)));
        // columns of different heights: the row index is the pane's own column's
        assert_eq!(nudge_target(&[1, 3], 3, 0, 1), Some((Hit::Row(1, 1), 1)));
        assert_eq!(nudge_target(&[3, 2], 4, 0, 1), Some((Hit::Row(1, 0), 1)));
    }

    // Presses Ctrl+Alt+Enter with pane `active`: the step taken, the sizes now in `now`.
    fn press(h: &[usize], now: &mut Ratios, active: usize, memo: &mut Option<StepMemo>, room: &Room) -> Option<SizeStep> {
        let m = size_step(h, now, active, memo.as_ref(), false, room)?;
        *now = m.set.clone();
        for r in std::iter::once(&now.0).chain(&now.1) {
            assert!((r.iter().sum::<f64>() - 1.0).abs() < 1e-9 && r.iter().all(|&x| x > 0.0), "{r:?}");
        }
        let step = m.step;
        *memo = Some(m);
        Some(step)
    }

    const ROOM: Room = Room { w: 1600, h: 900, gap: 8, min: 60 };

    #[test]
    fn size_steps_go_round() {
        use SizeStep::*;
        // 2x2, columns of different heights, 4 columns, one column: sizes of the user's own come back
        let cases: [(&[usize], usize, Ratios); 4] = [
            (&[2, 2], 3, (vec![0.6, 0.4], vec![vec![0.3, 0.7], vec![0.55, 0.45]])),
            (&[1, 3], 2, (vec![0.6, 0.4], vec![vec![1.0], vec![0.5, 0.2, 0.3]])),
            (&[1, 1, 1, 1], 1, (vec![0.4, 0.2, 0.2, 0.2], vec![vec![1.0]; 4])),
            (&[3], 0, (vec![1.0], vec![vec![0.2, 0.3, 0.5]])),
        ];
        for (h, active, first) in cases {
            let (mut now, mut memo) = (first.clone(), None);
            let (c, r) = slot(h, active);
            for _ in 0..2 {
                assert_eq!(press(h, &mut now, active, &mut memo, &ROOM), Some(Wide), "{h:?}");
                assert!(h.len() == 1 || (now.0[c] - 2.0 / 3.0).abs() < 1e-9, "{h:?}");
                assert!(h[c] == 1 || (now.1[c][r] - 2.0 / 3.0).abs() < 1e-9, "{h:?}");
                for o in (0..h.len()).filter(|&o| o != c) {
                    assert_eq!(now.1[o], first.1[o]); // other columns keep their rows
                }
                assert_eq!(press(h, &mut now, active, &mut memo, &ROOM), Some(Even), "{h:?}");
                assert_eq!(now, (even(h.len()), h.iter().map(|&n| even(n)).collect()));
                assert_eq!(press(h, &mut now, active, &mut memo, &ROOM), Some(Back), "{h:?}");
                assert_eq!(now, first);
            }
        }
    }

    #[test]
    fn size_steps_skip_and_start_over() {
        use SizeStep::*;
        let h = [2, 2];
        // even to begin with (within a pixel): wide and even take turns
        let (mut now, mut memo) = ((vec![0.5002, 0.4998], vec![even(2), even(2)]), None);
        let steps: Vec<_> = (0..4).map(|_| press(&h, &mut now, 0, &mut memo, &ROOM).unwrap()).collect();
        assert_eq!(steps, [Wide, Even, Wide, Even]);
        // bigger than two thirds already: left so, and the first press evens
        let big = (vec![0.8, 0.2], vec![vec![0.7, 0.3], even(2)]);
        let (mut now, mut memo) = (big.clone(), None);
        assert_eq!(press(&h, &mut now, 0, &mut memo, &ROOM), Some(Even));
        assert_eq!(press(&h, &mut now, 0, &mut memo, &ROOM), Some(Back));
        assert_eq!(now, big);
        // another pane: wide from the first sizes, which still come back
        let own = (vec![0.6, 0.4], vec![vec![0.4, 0.6], vec![0.3, 0.7]]);
        let (mut now, mut memo) = (own.clone(), None);
        press(&h, &mut now, 0, &mut memo, &ROOM);
        assert_eq!(press(&h, &mut now, 2, &mut memo, &ROOM), Some(Wide));
        assert_eq!(now.1[0], own.1[0]); // the column left is not still tall in the old pane's row
        assert_eq!(press(&h, &mut now, 2, &mut memo, &ROOM), Some(Even));
        assert_eq!(press(&h, &mut now, 2, &mut memo, &ROOM), Some(Back));
        assert_eq!(now, own);
        // a border moved in between: those are the sizes to go back to now
        press(&h, &mut now, 0, &mut memo, &ROOM);
        now.0 = vec![0.55, 0.45];
        now.1[0] = vec![0.6, 0.4];
        let moved = now.clone();
        let steps: Vec<_> = (0..3).map(|_| press(&h, &mut now, 0, &mut memo, &ROOM).unwrap()).collect();
        assert_eq!((steps, now), (vec![Wide, Even, Back], moved));
        // another layout: from its own sizes
        let mut now = (even(2), vec![vec![1.0], even(2)]);
        assert_eq!(press(&[1, 2], &mut now, 0, &mut memo, &ROOM), Some(Wide));
        // out of a zoom: wide, even when it is wide already
        assert_eq!(size_step(&[1, 2], &now, 0, memo.as_ref(), true, &ROOM).map(|m| (m.step, m.set)), Some((Wide, now)));
        // the others keep 60 px: 4 columns in 400 px, and no room at all
        let narrow = Room { w: 400, gap: 0, ..ROOM };
        let four = (even(4), vec![vec![1.0]; 4]);
        let mut now = four.clone();
        assert_eq!(press(&[1; 4], &mut now, 0, &mut None, &narrow), Some(Wide));
        assert!(now.0[1..].iter().all(|r| (r * 400.0 - 60.0).abs() < 1e-6), "{now:?}");
        assert!(size_step(&[1; 4], &four, 0, None, false, &Room { w: 200, ..narrow }).is_none());
        assert!(size_step(&[1], &(even(1), vec![even(1)]), 0, None, false, &ROOM).is_none()); // one pane
    }

    #[test]
    fn drag_ratio_stops_at_the_limit() {
        // 2 columns, 1000 px with an 8 px gap, 60 px minimum: past the edge the ratio stays where it is
        let mut r = vec![0.5, 0.5];
        drag_ratio(&mut r, 0, 5000, 0, 1000, 8, 60);
        let end = r.clone();
        drag_ratio(&mut r, 0, 5032, 0, 1000, 8, 60);
        assert_eq!(r, end);
        assert!((r[1] - 60.0 / 992.0).abs() < 1e-9);
        drag_ratio(&mut r, 0, -500, 0, 1000, 8, 60);
        assert!((r[0] - 60.0 / 992.0).abs() < 1e-9 && (r[0] + r[1] - 1.0).abs() < 1e-9);
    }

    // a 1000 x 600 grid without the tree, as geo() lays it out
    fn grid(colr: &[f64], rowr: &[Vec<f64>], gap: i32) -> Geo {
        let (w, top, bot, pad) = (1000, 34, 576, gap);
        Geo {
            w, h: 600, top, bot, pad, gap, side: 240, tree: false, gx: pad, zoom: false,
            xs: cells(pad, w - 2 * pad, colr, gap),
            ys: rowr.iter().map(|r| cells(top, bot - top, r, gap)).collect(),
        }
    }

    #[test]
    fn snap_picks_the_nearest_in_reach() {
        assert_eq!(snap_pos(103, &[90, 100, 105], 6), 105);
        assert_eq!(snap_pos(101, &[90, 100, 105], 6), 100);
        assert_eq!(snap_pos(111, &[90, 100, 105], 6), 105);
        assert_eq!(snap_pos(112, &[90, 100, 105], 6), 112); // out of reach
        assert_eq!(snap_pos(50, &[], 6), 50);
    }

    #[test]
    fn dragged_rows_line_up_with_the_next_column() {
        for gap in [8, 4] {
            // columns of 2 and 3 rows: each boundary of the second one, from either side
            let rowr = vec![vec![0.5, 0.5], vec![0.27, 0.41, 0.32]];
            let g = grid(&even(2), &rowr, gap);
            for j in 0..2 {
                let to = g.ys[1][j].1;
                for off in [-6, 0, 6] {
                    let mut r = rowr.clone();
                    let pos = snap_pos(to + off, &snap_spots(&g, Hit::Row(0, 0), 60), 6);
                    drag_ratio(&mut r[0], 0, pos, g.top, g.bot - g.top, gap, 60);
                    let now = grid(&even(2), &r, gap);
                    assert_eq!((now.ys[0][0].1, now.ys[0][1].0), (to, g.ys[1][j + 1].0), "gap {gap} row {j} off {off}");
                    let (line, on) = drag_line(&now, Hit::Row(0, 0), 60, 96).unwrap();
                    assert_eq!((line.left, line.right, line.bottom - line.top, on), (g.xs[0].0, g.xs[1].1, 5, true));
                }
            }
            // columns: even, as a double-click sets them, and the middle of the two neighbours
            let g = grid(&[0.5, 0.2, 0.3], &[vec![1.0], vec![1.0], vec![1.0]], gap);
            let spots = snap_spots(&g, Hit::Col(0), 60);
            assert_eq!(spots.len(), 2);
            assert_eq!(spots[0], grid(&even(3), &[], gap).xs[0].1);
            assert!(((spots[1] - g.xs[0].0) - (g.xs[1].1 - spots[1] - gap)).abs() <= 1, "{spots:?}");
            // two columns: the middle is the even split, one spot
            assert_eq!(snap_spots(&grid(&[0.3, 0.7], &[vec![1.0], vec![1.0]], gap), Hit::Col(0), 60).len(), 1);
        }
    }

    #[test]
    fn snap_keeps_the_smallest_pane() {
        // the second column's first boundary is 45 px down: a row that small is no spot, the even split is
        let g = grid(&even(2), &[vec![0.5, 0.5], vec![45.0 / 534.0, 489.0 / 534.0]], 8);
        assert_eq!(g.ys[1][0].1, 34 + 45);
        assert_eq!(snap_spots(&g, Hit::Row(0, 0), 60), [g.ys[0][0].1]);
        assert!(snap_spots(&g, Hit::Row(0, 0), 40).contains(&79));
        // neighbours with no room for two: nothing to stick to
        assert!(snap_spots(&g, Hit::Row(0, 0), 300).is_empty());
        // the sidebar's edge, a splitter that is gone, a maximized pane: as before
        assert!(snap_spots(&g, Hit::Side, 60).is_empty());
        for d in [Hit::Col(1), Hit::Row(0, 1), Hit::Row(5, 0)] {
            assert!(snap_spots(&g, d, 60).is_empty() && drag_line(&g, d, 60, 96).is_none(), "{d:?}");
        }
        assert!(snap_spots(&Geo { zoom: true, ..g }, Hit::Col(0), 60).is_empty());
    }

    #[test]
    fn guide_runs_over_the_columns_in_line() {
        let span = |rowr: &[Vec<f64>], c: usize| {
            let g = grid(&even(3), rowr, 8);
            let (r, on) = drag_line(&g, Hit::Row(c, 0), 60, 96).unwrap();
            let first = g.xs.iter().position(|x| x.0 == r.left).unwrap();
            let last = g.xs.iter().position(|x| x.1 == r.right).unwrap();
            (first, last, r.bottom - r.top, on)
        };
        let (a, b) = (vec![0.3, 0.7], vec![0.6, 0.4]);
        assert_eq!(span(&[a.clone(), a.clone(), b.clone()], 0), (0, 1, 5, true));
        assert_eq!(span(&[a.clone(), a.clone(), b.clone()], 2), (2, 2, 3, false)); // in line with none: the plain guide
        assert_eq!(span(&[a.clone(), b.clone(), a.clone()], 2), (0, 2, 5, true)); // meant: over the column between
        assert_eq!(span(&[a.clone(), a.clone(), b.clone(), a.clone()], 0), (0, 1, 5, true)); // rows of a column that is gone
        assert_eq!(span(&[vec![0.5, 0.5], a, b], 0), (0, 0, 5, true)); // its own even split: its own column only
    }

    #[test]
    fn gap_lines() {
        // tree shown, two columns of 2 and 1 rows
        let two = |tree: bool, zoom: bool| Geo {
            w: 1000, h: 600, top: 34, bot: 576, pad: 8, gap: 8, side: 240, tree, gx: 256, zoom,
            xs: vec![(256, 620), (628, 992)],
            ys: vec![vec![(34, 300), (308, 576)], vec![(34, 576)]],
        };
        let g = two(true, false);
        for d in [Hit::Side, Hit::Col(0), Hit::Row(0, 0)] {
            let r = gap_line(&g, d, 2).unwrap();
            assert_eq!(hit(&g, (r.left + r.right) / 2, (r.top + r.bottom) / 2), Some(d), "{d:?}");
        }
        // no such splitter: a stale number never reaches past the vectors
        for d in [Hit::Col(1), Hit::Col(5), Hit::Row(1, 0), Hit::Row(0, 1), Hit::Row(3, 0)] {
            assert_eq!(gap_line(&g, d, 2), None, "{d:?}");
        }
        let one = Geo { gx: 8, xs: vec![(8, 992)], ys: vec![vec![(34, 576)]], ..two(false, false) };
        assert_eq!(gap_line(&one, Hit::Row(3, 0), 2), None);
        assert_eq!(gap_line(&one, Hit::Row(0, 0), 2), None);
        assert_eq!(gap_line(&one, Hit::Side, 2), None);
        assert_eq!(gap_line(&two(true, true), Hit::Col(0), 2), None);
        assert_eq!(gap_line(&two(true, true), Hit::Row(0, 0), 2), None);
    }

    #[test]
    fn remap_keeps_cells() {
        let ident: [usize; MAXP] = std::array::from_fn(|k| k);
        // which original pane each slot shows after going through the layouts
        let run = |steps: &[Vec<usize>]| {
            let (mut id, mut home) = (ident, [None; MAXP]);
            for w in steps.windows(2) {
                let (p, h) = remap(&w[0], &w[1], &home);
                (id, home) = (p.map(|k| id[k]), h);
            }
            id
        };
        let tail = |v: &[usize]| v.iter().copied().chain(v.len()..MAXP).collect::<Vec<_>>();
        assert_eq!(run(&[vec![2, 2], vec![3, 2]])[..], tail(&[0, 1, 4, 2, 3])[..]);
        assert_eq!(run(&[vec![1, 1, 1, 1], vec![4]])[..], tail(&[0, 4, 5, 6, 1, 2, 3])[..]);
        for steps in [
            vec![vec![1, 1, 1, 1], vec![4], vec![1, 1, 1, 1]],
            vec![vec![3, 3], vec![2, 2], vec![2, 3], vec![3, 3]],
            vec![vec![3, 2], vec![2, 3], vec![3, 2]],
            vec![vec![2, 2], vec![2, 2]],
        ] {
            assert_eq!(run(&steps), ident, "{steps:?}");
        }
        // random switches: always a permutation, cells in both layouts keep their pane, homes come back
        let (mut seed, mut cur, mut id, mut home) = (7u32, vec![2, 2], ident, [None; MAXP]);
        let mut rnd = |n: u32| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            (seed >> 16) as usize % n as usize
        };
        for _ in 0..3000 {
            let new: Vec<usize> = (0..rnd(4) + 1).map(|_| rnd(4) + 1).collect();
            let (p, h) = remap(&cur, &new, &home);
            let mut sorted = p;
            sorted.sort();
            assert_eq!(sorted, ident, "{cur:?} -> {new:?}");
            let nid = p.map(|k| id[k]);
            let idx = |l: &[usize], (c, r): (usize, usize)| (c < l.len() && r < l[c]).then(|| l[..c].iter().sum::<usize>() + r);
            let (on, n) = (cur.iter().sum::<usize>(), new.iter().sum::<usize>());
            assert!(h[..n].iter().all(Option::is_none));
            let hidden: Vec<_> = h[n..].iter().flatten().collect();
            assert!(hidden.iter().all(|&&c| idx(&new, c).is_none()));
            assert!(hidden.iter().enumerate().all(|(a, x)| !hidden[a + 1..].contains(x)));
            for j in 0..on {
                if let Some(k) = idx(&new, slot(&cur, j)) {
                    assert_eq!(nid[k], id[j]);
                }
            }
            for j in on..MAXP {
                if let Some(k) = home[j].and_then(|c| idx(&new, c)) {
                    assert_eq!(nid[k], id[j]);
                }
            }
            (cur, id, home) = (new, nid, h);
        }
    }

    #[test]
    fn held_pane_follows_the_pane() {
        // 2×2 -> [3, 2]: the bottom-right pane (3) goes from slot 3 to slot 4, the top-right one (2) to slot 3
        let (perm, home) = remap(&[2, 2], &[3, 2], &[None; MAXP]);
        let mut closed = [ClosedTab { pane: 3, at: 1, path: "C:\\a".into() }, ClosedTab { pane: 0, at: 0, path: "C:\\b".into() }];
        closed.iter_mut().for_each(|c| c.pane = held_pane(&perm, c.pane));
        assert_eq!(closed.map(|c| c.pane), [4, 0]);
        assert_eq!([0, 1, 2, 3].map(|k| held_pane(&perm, k)), [0, 1, 3, 4]);
        // and back: each is where it started
        let (back, _) = remap(&[3, 2], &[2, 2], &home);
        assert_eq!([0, 1, 3, 4].map(|k| held_pane(&back, k)), [0, 1, 2, 3]);
        // 2×2 -> one cell: pane 3 is off the grid (slot 1 and up), and comes back to slot 3 with the 2×2
        let (perm, home) = remap(&[2, 2], &[1], &[None; MAXP]);
        let off = held_pane(&perm, 3);
        assert!(off >= 1);
        let (back, _) = remap(&[1], &[2, 2], &home);
        assert_eq!(held_pane(&back, off), 3);
        // always the slot that shows it
        for k in 0..MAXP {
            assert_eq!(perm[held_pane(&perm, k)], k);
        }
    }

    // Alt+Shift+- / = and Ctrl+Shift+W: the cells around keep their pane and size, the ratios still add up to 1,
    // the limits hold, and a split closed again is the layout it came from.
    #[test]
    fn split_and_close_by_key() {
        let near = |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9);
        let sums = |g: &Regrid| {
            assert!((g.colr.iter().sum::<f64>() - 1.0).abs() < 1e-9, "{g:?}");
            assert_eq!(g.rowr.len(), g.heights.len());
            for (r, &n) in g.rowr.iter().zip(&g.heights) {
                assert!(r.len() == n && (r.iter().sum::<f64>() - 1.0).abs() < 1e-9, "{g:?}");
            }
            let mut p = g.perm;
            p.sort();
            assert_eq!(p, std::array::from_fn(|k| k), "a permutation");
        };
        let none = [None; MAXP];
        // [2, 1], column widths 0.3 / 0.7, rows 0.6 / 0.4: slot 0 (top left) splits down
        let (h, colr, rowr) = (vec![2, 1], vec![0.3, 0.7], vec![vec![0.6, 0.4], vec![1.0]]);
        let g = split_layout(&h, &colr, &rowr, &none, 0, false).unwrap();
        sums(&g);
        assert_eq!(g.heights, vec![3, 1]);
        assert!(near(&g.colr, &colr) && near(&g.rowr[0], &[0.3, 0.3, 0.4]) && near(&g.rowr[1], &[1.0]));
        assert_eq!((&g.perm[..4], g.to, g.fresh), (&[0, 3, 1, 2][..], 1, Some(3)));
        // the same pane splits right: a column of one after its column, the others where they were
        let g = split_layout(&h, &colr, &rowr, &none, 0, true).unwrap();
        sums(&g);
        assert_eq!(g.heights, vec![2, 1, 1]);
        assert!(near(&g.colr, &[0.15, 0.15, 0.7]) && near(&g.rowr[0], &[0.6, 0.4]) && near(&g.rowr[1], &[1.0]));
        assert_eq!((&g.perm[..4], g.to, g.fresh), (&[0, 1, 3, 2][..], 2, Some(3)));
        // closing the new pane: back to the layout and ratios it came from, every pane in its slot
        for right in [false, true] {
            for active in 0..3 {
                let s = split_layout(&h, &colr, &rowr, &none, active, right).unwrap();
                // Ctrl+`'s pane after a split: the one split, where it is now
                let prev = s.perm.iter().position(|&k| k == active);
                let c = close_layout(&s.heights, &s.colr, &s.rowr, &s.home, s.to, prev).unwrap();
                sums(&c);
                assert_eq!(c.heights, h);
                assert!(near(&c.colr, &colr) && c.rowr.iter().zip(&rowr).all(|(a, b)| near(a, b)), "{right} {active}");
                let back: Vec<usize> = (0..3).map(|j| s.perm[c.perm[j]]).collect();
                assert_eq!(back, vec![0, 1, 2], "{right} {active}");
                assert_eq!(c.to, active, "the pane split gets the focus back");
            }
        }
        // closing: the pane above takes the room (the top one: the one below), a lone column's goes to the left
        let g = close_layout(&h, &colr, &rowr, &none, 1, None).unwrap();
        sums(&g);
        assert_eq!((g.heights.clone(), &g.perm[..2], g.to), (vec![1, 1], &[0, 2][..], 0));
        assert!(near(&g.colr, &colr));
        let g = close_layout(&h, &colr, &rowr, &none, 0, None).unwrap();
        assert_eq!((&g.perm[..2], g.to), (&[1, 2][..], 0));
        let g = close_layout(&h, &colr, &rowr, &none, 2, None).unwrap();
        assert_eq!((g.heights.clone(), &g.perm[..2], g.to), (vec![2], &[0, 1][..], 0));
        assert!(near(&g.colr, &[1.0]) && near(&g.rowr[0], &[0.6, 0.4]));
        // a lone column closed, Ctrl+`'s pane in the column taking its room: the focus goes there
        assert_eq!(close_layout(&h, &colr, &rowr, &none, 2, Some(1)).unwrap().to, 1);
        // the first column closed: the next one takes its width
        let g = close_layout(&[1, 2], &[0.25, 0.75], &[vec![1.0], vec![0.5, 0.5]], &none, 0, None).unwrap();
        assert_eq!((g.heights.clone(), &g.perm[..2], g.to), (vec![2], &[1, 2][..], 0));
        assert!(near(&g.colr, &[1.0]));
        // the limits: four columns, four in a column, the only pane
        assert_eq!(split_layout(&[1, 1, 1, 1], &even(4), &vec![vec![1.0]; 4], &none, 0, true), Err(GridLimit::Cols));
        assert_eq!(split_layout(&[4, 1], &even(2), &[even(4), vec![1.0]], &none, 2, false), Err(GridLimit::Rows));
        assert!(split_layout(&[4, 1], &even(2), &[even(4), vec![1.0]], &none, 4, false).is_ok());
        assert_eq!(split_layout(&[4; 4], &even(4), &[even(4), even(4), even(4), even(4)], &none, 5, false), Err(GridLimit::Rows));
        assert_eq!(close_layout(&[1], &[1.0], &[vec![1.0]], &none, 0, None), Err(GridLimit::One));
        for e in [GridLimit::Cols, GridLimit::Rows, GridLimit::One, GridLimit::Full] {
            assert!(!grid_limit_note(e, false).is_empty() && grid_limit_note(e, true) != grid_limit_note(e, false));
        }
        // ratios that don't fit the layout (a damaged file): even ones
        let g = split_layout(&[2], &[0.5, 0.5], &[vec![1.0]], &none, 0, false).unwrap();
        sums(&g);
        assert!(near(&g.rowr[0], &[0.25, 0.25, 0.5]));
        // a new pane takes an off-screen slot without a home; homes move with the cells and stay off the grid
        let (_, home) = remap(&[2, 2], &[2, 1], &none); // slot 3 (bottom right) is off the grid, its home (1, 1)
        let off = home.iter().position(|h| *h == Some((1, 1))).unwrap();
        let g = split_layout(&[2, 1], &even(2), &[even(2), vec![1.0]], &home, 0, true).unwrap();
        assert_ne!(g.fresh, Some(off));
        let at = g.perm.iter().position(|&k| k == off).unwrap();
        assert_eq!(g.home[at], Some((2, 1)), "the column it was in moved right");
        // the pane above it splits down: it was under that pane, and stays under the new one
        let g = split_layout(&[2, 1], &even(2), &[even(2), vec![1.0]], &home, 2, false).unwrap();
        let at = g.perm.iter().position(|&k| k == off).unwrap();
        assert_ne!(g.fresh, Some(off));
        assert_eq!(g.home[at], Some((1, 2)));
        // a home pushed out of the 4×4 is dropped: 4 columns -> 3 -> split right -> 4×4 still fills every cell
        let full = |p: [usize; MAXP]| {
            let mut s = p;
            s.sort();
            s == std::array::from_fn(|k| k)
        };
        let (_, home) = remap(&[1, 1, 1, 1], &[1, 1, 1], &none); // slot 3's home (3, 0)
        let g = split_layout(&[1, 1, 1], &even(3), &vec![vec![1.0]; 3], &home, 0, true).unwrap();
        assert!(g.home.iter().flatten().all(|&(c, r)| c < 4 && r < 4), "homes stay inside the 4×4");
        assert!(full(remap(&g.heights, &[4, 4, 4, 4], &g.home).0));
        let (_, home) = remap(&[4], &[3], &none); // slot 3's home (0, 3)
        let g = split_layout(&[3], &[1.0], &[even(3)], &home, 0, false).unwrap();
        assert!(g.home.iter().flatten().all(|&(c, r)| c < 4 && r < 4), "homes stay inside the 4×4");
        assert!(full(remap(&g.heights, &[4, 4, 4, 4], &g.home).0));
        // after any split or close, remap still gives a permutation that keeps every cell's pane
        let (mut cur, mut home, mut seed) = (vec![2, 2], [None; MAXP], 11u32);
        let (mut colr, mut rowr) = (even(2), vec![even(2), even(2)]);
        for _ in 0..2000 {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            let pick = (seed >> 16) as usize;
            let n = cur.iter().sum::<usize>();
            let g = match pick % 4 {
                0 => close_layout(&cur, &colr, &rowr, &home, pick / 4 % n, None),
                1 | 2 => split_layout(&cur, &colr, &rowr, &home, pick / 4 % n, pick % 4 == 1),
                _ => {
                    let new: Vec<usize> = (0..pick / 4 % 4 + 1).map(|k| (pick >> (k * 2 + 4)) % 4 + 1).collect();
                    let (p, h) = remap(&cur, &new, &home);
                    let mut s = p;
                    s.sort();
                    assert_eq!(s, std::array::from_fn(|k| k));
                    (cur, home, colr, rowr) = (new.clone(), h, even(new.len()), new.iter().map(|&k| even(k)).collect());
                    continue;
                }
            };
            let Ok(g) = g else { continue };
            sums(&g);
            let n = g.heights.iter().sum::<usize>();
            assert!(g.home[..n].iter().all(Option::is_none));
            let hidden: Vec<_> = g.home[n..].iter().flatten().collect();
            assert!(hidden.iter().all(|&&(c, r)| !(c < g.heights.len() && r < g.heights[c])), "homes stay off the grid");
            assert!(hidden.iter().enumerate().all(|(a, x)| !hidden[a + 1..].contains(x)), "homes stay apart");
            assert!(hidden.iter().all(|&&(c, r)| c < 4 && r < 4), "homes stay inside the 4×4");
            assert!(full(remap(&g.heights, &[4, 4, 4, 4], &g.home).0), "the 4×4 still fills every cell");
            (cur, home, colr, rowr) = (g.heights, g.home, g.colr, g.rowr);
        }
    }

    // Ctrl+Shift+T on a closed pane: close_layout undone, cell for cell; the grid or its ratios changed since: it fits in
    #[test]
    fn close_and_reopen_by_key() {
        let near = |a: &[f64], b: &[f64]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9);
        let sums = |g: &Regrid| {
            assert!((g.colr.iter().sum::<f64>() - 1.0).abs() < 1e-9, "{g:?}");
            assert!(g.heights.len() <= 4 && g.rowr.len() == g.heights.len() && g.colr.len() == g.heights.len());
            for (r, &n) in g.rowr.iter().zip(&g.heights) {
                assert!(n <= 4 && r.len() == n && (r.iter().sum::<f64>() - 1.0).abs() < 1e-9 && r.iter().all(|&x| x > 0.0), "{g:?}");
            }
            let mut p = g.perm;
            p.sort();
            assert_eq!(p, std::array::from_fn(|k| k), "a permutation");
        };
        let none = [None; MAXP];
        // uneven ratios: 1 : 2 : 3 …
        let odd = |n: usize| (1..=n).map(|k| k as f64 / (n * (n + 1) / 2) as f64).collect::<Vec<_>>();
        for h in [vec![2], vec![4], vec![1, 1], vec![2, 1], vec![1, 2], vec![2, 2], vec![1, 3, 1], vec![1, 1, 1, 1], vec![4, 1, 4, 2], vec![4; 4]] {
            let (n, colr, rowr) = (h.iter().sum::<usize>(), odd(h.len()), h.iter().map(|&k| odd(k)).collect::<Vec<_>>());
            for i in 0..n {
                // one closed and back; then all but one closed in a row and back, the last closed first
                for times in [1, n - 1] {
                    let mut now = Regrid { heights: h.clone(), colr: colr.clone(), rowr: rowr.clone(), perm: std::array::from_fn(|k| k), home: none, to: i, fresh: None };
                    let (mut spots, mut ids) = (Vec::new(), now.perm);
                    for _ in 0..times {
                        spots.push((pane_spot(&now.heights, &now.colr, &now.rowr, now.to), ids[now.to]));
                        now = close_layout(&now.heights, &now.colr, &now.rowr, &now.home, now.to, None).unwrap();
                        ids = now.perm.map(|k| ids[k]);
                    }
                    for (s, id) in spots.iter().rev() {
                        now = reopen_layout(&now.heights, &now.colr, &now.rowr, &now.home, s).unwrap();
                        sums(&now);
                        ids = now.perm.map(|k| ids[k]);
                        assert_eq!(ids[now.to], *id, "{h:?} {i}: its own slot comes back, which the tabs closed in it point to");
                    }
                    assert_eq!(now.heights, h, "{i} {times}");
                    assert!(near(&now.colr, &colr) && now.rowr.iter().zip(&rowr).all(|(a, b)| near(a, b)), "{h:?} {i} {times}");
                    assert_eq!((ids, now.to), (std::array::from_fn(|k| k), i), "{h:?} {times}");
                }
            }
        }
        // the neighbour made smaller since than the room it got: half of it
        let g = reopen_layout(&[2], &[1.0], &[vec![0.3, 0.7]], &none, &PaneSpot { col: 0, row: 1, whole: false, share: 0.5 }).unwrap();
        sums(&g);
        assert!(near(&g.rowr[0], &[0.15, 0.15, 0.7]) && g.to == 1);
        // its column gone, or fewer rows now: the last one there is
        let g = reopen_layout(&[1, 1], &even(2), &[vec![1.0], vec![1.0]], &none, &PaneSpot { col: 3, row: 2, whole: false, share: 0.25 }).unwrap();
        assert_eq!((g.heights.clone(), g.to), (vec![1, 2], 2));
        assert!(near(&g.rowr[1], &[0.75, 0.25]));
        let g = reopen_layout(&[2], &[1.0], &[even(2)], &none, &PaneSpot { col: 3, row: 0, whole: true, share: 0.25 }).unwrap();
        assert_eq!((g.heights.clone(), g.to), (vec![2, 1], 2));
        assert!(near(&g.colr, &[0.75, 0.25]));
        // its own axis full: a column beside its column, or a row in the nearest one with room
        for (h, s, want, to) in [
            (vec![4, 1], PaneSpot { col: 0, row: 1, whole: false, share: 0.25 }, vec![4, 1, 1], 4),
            (vec![1, 4, 4, 4], PaneSpot { col: 3, row: 2, whole: false, share: 0.25 }, vec![2, 4, 4, 4], 1),
            (vec![1; 4], PaneSpot { col: 2, row: 0, whole: true, share: 0.25 }, vec![1, 1, 2, 1], 2),
        ] {
            let g = reopen_layout(&h, &even(h.len()), &h.iter().map(|&k| even(k)).collect::<Vec<_>>(), &none, &s).unwrap();
            sums(&g);
            assert_eq!((g.heights.clone(), g.to), (want, to), "{h:?}");
        }
        // only 16 panes leave no room, whatever the spot; any other grid takes it, off-screen homes and all
        let mut seed = 7u32;
        for _ in 0..2000 {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            let pick = (seed >> 8) as usize;
            let h: Vec<usize> = (0..(pick >> 8) % 4 + 1).map(|k| (pick >> (k * 2)) % 4 + 1).collect();
            let s = PaneSpot { col: pick >> 10 & 3, row: pick >> 12 & 3, whole: pick >> 14 & 1 == 1, share: (pick >> 15 & 7) as f64 / 8.0 + 0.05 };
            let (_, home) = remap(&[4; 4], &h, &none);
            match reopen_layout(&h, &odd(h.len()), &h.iter().map(|&k| odd(k)).collect::<Vec<_>>(), &home, &s) {
                Ok(g) => {
                    sums(&g);
                    assert_eq!(g.heights.iter().sum::<usize>(), h.iter().sum::<usize>() + 1);
                    assert_eq!(Some(g.perm[g.to]), g.fresh);
                }
                Err(e) => assert_eq!((h, e), (vec![4; 4], GridLimit::Full), "{s:?}"),
            }
        }
        assert_eq!(reopen_layout(&[4; 4], &even(4), &vec![even(4); 4], &none, &PaneSpot { col: 1, row: 1, whole: false, share: 0.25 }), Err(GridLimit::Full));
    }

    #[test]
    fn drag_fits_the_layout() {
        let (colr, rowr) = (vec![0.5, 0.5], vec![vec![0.5, 0.5], vec![1.0]]); // [2, 1]
        for (d, fits) in [
            (Hit::Side, true),
            (Hit::Col(0), true),
            (Hit::Col(1), false), // no third column
            (Hit::Row(0, 0), true),
            (Hit::Row(1, 0), false), // the second column has one row
            (Hit::Row(2, 0), false), // no third column
            (Hit::Row(0, 1), false),
        ] {
            assert_eq!(drag_fits(d, &colr, &rowr), fits, "{d:?}");
        }
        assert!(!drag_fits(Hit::Col(0), &[1.0], &[vec![1.0]])); // a held column boundary, then one column
        assert!(drag_fits(Hit::Side, &[], &[]));
    }

    // Windows 11's round plates (asked as an argument: no global switched in a test): the list keeps the corner
    // radius off the bottom, its square corners inside the active ring's inner curve; only the foot moves, and the
    // colour label keeps off the curved corners
    #[test]
    fn round_plate_keeps_list_inside_its_curve() {
        for dpi in [96, 144, 192] {
            let (s, k) = (|v: i32| v * dpi / 96, card_radius(dpi));
            for (w, h, tabs, dense) in [(800, 400, true, false), (300, 200, false, false), (500, 260, true, false), (500, 260, true, true), (300, 200, false, true)] {
                let (sq, rd) = (pane_geo_at(w, h, dpi, 0, tabs, dense, false, Wide::No, false), pane_geo_at(w, h, dpi, 0, tabs, dense, false, Wide::No, true));
                let ctx = format!("{w}x{h}@{dpi} tabs {tabs} compact {dense}");
                assert_eq!(h - rd.view.bottom, k, "{ctx}");
                assert_eq!(h - sq.view.bottom, s(2), "{ctx}");
                assert_eq!(RECT { bottom: sq.view.bottom, ..rd.view }, sq.view, "{ctx}");
                assert_eq!((rd.addr, rd.filt, rd.tabs, rd.num), (sq.addr, sq.filt, sq.tabs, sq.num), "{ctx}");
                // the list's corner pixels: wholly within the 2 px active ring (inside its inner curve)
                let t = s(2);
                let inner = (t as f32, t as f32, (w - 2 * t) as f32, (h - 2 * t) as f32);
                let v = rd.view;
                for (x, y) in [(v.left, v.top), (v.right - 1, v.top), (v.left, v.bottom - 1), (v.right - 1, v.bottom - 1)] {
                    assert_eq!(crate::draw::round_cover(x, y, inner, (k - t) as f32), 1.0, "({x}, {y}) {ctx}");
                }
            }
            for active in [false, true] {
                let (sq, rd) = (tint_band(400, dpi, active, false), tint_band(400, dpi, active, true));
                assert_eq!((rd.left, rd.right), (k, 400 - k), "{dpi} {active}");
                assert_eq!((rd.top, rd.bottom), (sq.top, sq.bottom), "{dpi} {active}");
            }
        }
    }
}
