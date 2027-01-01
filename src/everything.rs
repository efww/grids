use crate::*;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::UI::Controls::{
    TOOLTIPS_CLASSW, TTF_ABSOLUTE, TTF_TRACK, TTF_TRANSPARENT, TTM_ADDTOOLW, TTM_SETMAXTIPWIDTH, TTM_TRACKACTIVATE, TTM_TRACKPOSITION,
    TTM_UPDATETIPTEXTW, TTTOOLINFOW,
};

// ---------- Everything search: the orange magnifier in the top toolbar, Ctrl+Shift+F ----------
// Talks to a running Everything (voidtools, 1.4.1 or later) over its WM_COPYDATA IPC: no DLL, nothing installed
// or started by Grids, and the button only shows while Everything's IPC window is there. The popup itself is the
// reply window; each query carries its own reply id, so a late answer to an older query is simply dropped.

const QUERY2: usize = 18; // EVERYTHING_IPC_COPYDATA_QUERY2W
// EVERYTHING_IPC_QUERY2_REQUEST_*: the columns asked for. A reply carries them per item in this bit order.
const REQ_NAME: u32 = 0x1;
const REQ_PATH: u32 = 0x2;
const REQ_FULL: u32 = 0x4;
const REQ_EXT: u32 = 0x8;
const REQ_SIZE: u32 = 0x10;
const REQ_CREATED: u32 = 0x20;
const REQ_MODIFIED: u32 = 0x40;
const REQ_ASK: u32 = REQ_NAME | REQ_PATH | REQ_SIZE | REQ_MODIFIED;
// EVERYTHING_IPC_SORT_*_ASCENDING for the header's columns (name, path, size, date modified); +1 is descending
const SORT_ASC: [u32; 4] = [1, 3, 5, 13];
const ITEM_FOLDER: u32 = 1;
pub(crate) const EV_MAX: u32 = 200; // rows asked for; the count line says how many there are in all
const REPLY_BASE: u32 = 0x4752_4500; // + the query number
pub(crate) const EV_ORANGE: u32 = 0xEC7A1C;
pub(crate) const EV_ROWS: usize = 16; // rows on screen, fewer on a short screen (ev_rows_fit)
const EV_RH: i32 = 26; // row height at 96 dpi
const TIMER_EV_QUERY: usize = 3201; // on the popup: a short pause in typing before asking
pub(crate) const TIMER_EV_SELECT: usize = 3202; // on the main window: select the result once its folder shows
const TIMER_EV_SAY: usize = 3203; // on the popup: the answer is read out once typing and answers settle
const TIMER_EV_OPEN: usize = 3204; // on the popup: an Enter pressed before its answer came opens it (out of WM_COPYDATA)
const EV_ENTER_WAIT: Duration = Duration::from_secs(2); // an answer later than this doesn't move the pane any more

pub(crate) static EV_ON: AtomicBool = AtomicBool::new(false); // the toolbar button is shown

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EvHit {
    pub(crate) name: String,
    pub(crate) dir: String, // folder it is in, as Everything gives it ("C:" for a drive's root)
    pub(crate) folder: bool,
    pub(crate) size: Option<u64>,     // bytes; None when Everything doesn't know (folders, mostly)
    pub(crate) modified: Option<u64>, // FILETIME (UTC)
    pub(crate) icon: Option<i32>, // system image list index, looked up when first drawn
}

#[derive(Clone)]
pub(crate) struct EvPick {
    pane: usize,
    dir: String,
    name: String,
    until: Instant,
    at: Instant, // when it was set: a double-click's second press landing after it isn't the user moving on
    many: Option<ManyPick>, // Ctrl+J's items instead of `name`
}

#[derive(Clone)]
struct ManyPick {
    job: Arc<Arrived>,
    count: i32, // the list's items when last looked through: again only once that changes
    got: usize, // of the job's, selected so far
    told: bool, // that none is there: said when Ctrl+J was pressed, not again at the end
}

#[derive(Default)]
pub(crate) struct EvState {
    h: HWND,
    edit: HWND,
    prev: HWND, // focus before the popup opened; Esc goes back there
    gen: u32,   // last query sent
    waiting: bool,
    failed: bool, // Everything went away or didn't take the query
    hits: Vec<EvHit>,
    total: u32,
    sel: Option<usize>,
    top: usize,
    hot: Option<EvSpot>,
    rows: usize, // rows on screen while open
    w: i32,      // popup width while open, narrower on a small screen (ev_width)
    drag: Option<usize>, // a column border being dragged
    tip: HWND,           // the row tooltip (tracking, shown at once)
    tip_row: Option<usize>,
    closed: Option<Instant>,
    last: String, // text kept for the next time it opens (runtime only)
    pick: Option<EvPick>,
    wheel: i32, // wheel delta short of a notch (touchpads send less than 120)
    said: String,    // last words sent to a screen reader, not sent twice in a row
    scope_new: bool, // Alt+O just turned "only under this folder" on/off: said before the next answer
    stale: bool,     // typed since the last query went out (TIMER_EV_QUERY still to run): the list is the old text's
    pending: Option<EvPending>, // Enter pressed before its answer came: opened when it comes
}

// An Enter waiting for the answer to query `gen` (into: Ctrl was down, a folder opens).
#[derive(Clone, Copy)]
pub(crate) struct EvPending {
    gen: u32,
    into: bool,
    at: Instant,
}

/// What Enter in the search box does now.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum EvEnter {
    Open,  // the list is the typed text's answer: open the chosen row
    Defer, // the typed text's answer isn't in yet: open its first row when it comes
    Beep,  // nothing to open (no results, Everything didn't answer)
}

pub(crate) fn ev_enter_plan(stale: bool, waiting: bool, failed: bool, has_sel: bool) -> EvEnter {
    match () {
        _ if stale || waiting => EvEnter::Defer,
        _ if failed || !has_sel => EvEnter::Beep,
        _ => EvEnter::Open,
    }
}

thread_local! {
    static EV: RefCell<EvState> = RefCell::new(EvState::default());
}

// Same rule as app(): no Win32 call that can come back into ev_proc while inside.
fn ev<R>(f: impl FnOnce(&mut EvState) -> R) -> R {
    EV.with(|e| f(&mut e.borrow_mut()))
}

pub(crate) fn ev_hwnd() -> HWND {
    ev(|e| e.h)
}

// ---------- pure parts (tested) ----------

/// A sort code from grids.ini or anywhere: one of the header's eight, else name ascending.
pub(crate) fn ev_sort_ok(code: u32) -> u32 {
    if SORT_ASC.iter().any(|&a| code == a || code == a + 1) { code } else { 1 }
}

/// The header column a sort code belongs to, and whether it is descending.
pub(crate) fn ev_sort_col(code: u32) -> (usize, bool) {
    let code = ev_sort_ok(code);
    let c = SORT_ASC.iter().position(|&a| code == a || code == a + 1).unwrap_or(0);
    (c, code != SORT_ASC[c])
}

/// A click on header column `col`: the same column turns around; another one starts A→Z for name and path, and
/// biggest / newest first for size and date (what one usually wants from them).
pub(crate) fn ev_sort_click(cur: u32, col: usize) -> u32 {
    let (c, desc) = ev_sort_col(cur);
    let col = col.min(3);
    let desc = if c == col { !desc } else { col >= 2 };
    SORT_ASC[col] + desc as u32
}

/// EVERYTHING_IPC_QUERY2 followed by the search text: reply window, reply id, flags, offset, max, columns, sort.
pub(crate) fn ev_query(reply: u32, id: u32, text: &str, sort: u32) -> Vec<u8> {
    let mut b = Vec::with_capacity(28 + 2 * text.len() + 2);
    for v in [reply, id, 0, 0, EV_MAX, REQ_ASK, ev_sort_ok(sort)] {
        b.extend(v.to_le_bytes());
    }
    for u in text.encode_utf16().chain([0]) {
        b.extend(u.to_le_bytes());
    }
    b
}

/// EVERYTHING_IPC_LIST2 with at least name and path (size and date modified when it sends them): (rows, total
/// matches). None for anything else.
pub(crate) fn ev_parse(b: &[u8]) -> Option<(Vec<EvHit>, u32)> {
    let d = |at: usize| b.get(at..at + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    let q = |at: usize| Some(d(at)? as u64 | (d(at + 4)? as u64) << 32);
    let (total, num, flags) = (d(0)?, d(4)? as usize, d(12)?);
    let known = REQ_NAME | REQ_PATH | REQ_FULL | REQ_EXT | REQ_SIZE | REQ_CREATED | REQ_MODIFIED;
    if flags & (REQ_NAME | REQ_PATH) != REQ_NAME | REQ_PATH || flags & !known != 0 {
        return None;
    }
    // -1 (or 0 for a date) is how Everything says it doesn't know
    let known_u64 = |v: u64, zero_ok: bool| (v != u64::MAX && (zero_ok || v != 0)).then_some(v);
    // a counted string: length in UTF-16 units, the units, then a NUL; the next column follows
    let s = |at: usize| -> Option<(String, usize)> {
        let n = d(at)? as usize;
        let end = at + 4 + n.checked_mul(2)?;
        let w: Vec<u16> = b.get(at + 4..end)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        Some((String::from_utf16_lossy(&w), end + 2))
    };
    let mut out = Vec::new();
    for k in 0..num.min(EV_MAX as usize) {
        let (f, off) = (d(20 + k * 8)?, d(24 + k * 8)? as usize);
        let (name, next) = s(off)?;
        let (dir, mut at) = s(next)?;
        for skip in [REQ_FULL, REQ_EXT] {
            if flags & skip != 0 {
                at = s(at)?.1;
            }
        }
        let (mut size, mut modified) = (None, None);
        for (bit, slot) in [(REQ_SIZE, 1), (REQ_CREATED, 0), (REQ_MODIFIED, 2)] {
            if flags & bit != 0 {
                let v = q(at)?;
                at += 8;
                match slot {
                    1 => size = known_u64(v, true),
                    2 => modified = known_u64(v, false),
                    _ => {}
                }
            }
        }
        out.push(EvHit { name, dir, folder: f & ITEM_FOLDER != 0, size, modified, icon: None });
    }
    Some((out, total))
}

/// What Everything is asked: the typed text as it is (its own syntax works), limited to a folder and below by a
/// quoted path prefix. Shell places (This PC ...) have no path to limit to: the whole PC.
pub(crate) fn ev_text(raw: &str, under: Option<&str>) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    Some(match under.filter(|f| is_fs(f)) {
        Some(f) => format!("\"{}\\\" {t}", f.trim_end_matches('\\')),
        None => t.to_string(),
    })
}

/// The words of a query to mark in the names: Everything's own syntax (ext:pdf, "a phrase", !not, a|b, paths) left
/// out, a wildcard's fixed parts kept (*.pdf marks .pdf).
pub(crate) fn ev_words(raw: &str) -> Vec<String> {
    let plain = raw.split('"').step_by(2).flat_map(str::split_whitespace); // every other piece is inside quotes
    let plain = plain.filter(|t| !t.starts_with('!') && !t.contains([':', '<', '>', '|', '\\']));
    plain.flat_map(|t| t.split(['*', '?'])).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

// "C:" -> "C:\": Everything names a drive's root without the backslash, the shell wants it.
fn root(d: &str) -> String {
    if d.len() == 2 && d.ends_with(':') { format!("{d}\\") } else { d.to_string() }
}

pub(crate) fn ev_full(h: &EvHit) -> String {
    match h.dir.as_str() {
        "" => root(&h.name),
        d if d.ends_with('\\') => format!("{d}{}", h.name),
        d => format!("{d}\\{}", h.name),
    }
}

/// Where Enter goes: the folder that holds the result, with the result to select there. Ctrl+Enter on a folder
/// (and a drive, which has no parent) opens it instead.
pub(crate) fn ev_target(h: &EvHit, into: bool) -> (String, Option<String>) {
    if (h.folder && into) || h.dir.is_empty() {
        (ev_full(h), None)
    } else {
        (root(&h.dir), Some(h.name.clone()))
    }
}

/// Arrow / page keys: the next row, kept inside the list.
pub(crate) fn ev_step(sel: Option<usize>, n: usize, d: i32) -> Option<usize> {
    if n == 0 {
        return None;
    }
    let cur = sel.map_or(if d > 0 { -1 } else { n as i32 }, |k| k as i32);
    Some((cur + d).clamp(0, n as i32 - 1) as usize)
}

/// What a screen reader hears for result `k` (1-based) of the `n` rows got, out of `total` matches: name, folder or
/// size, place in the list, then the folder it is in (long, so last).
pub(crate) fn ev_speech(hit: &EvHit, k: usize, n: usize, total: u32, ko: bool) -> String {
    let mut t = vec![hit.name.clone()];
    if hit.folder {
        t.push(if ko { "폴더" } else { "folder" }.to_string());
    } else if let Some(b) = hit.size {
        t.push(human(b));
    }
    t.push(match (ko, total as usize > n) {
        (_, false) => format!("{k}/{n}"),
        (false, true) => format!("{k}/{n} of {}", group_digits(total as u64)),
        (true, true) => format!("전체 {}개 중 {k}/{n}", group_digits(total as u64)),
    });
    if !hit.dir.is_empty() {
        t.push(root(&hit.dir));
    }
    t.join(", ")
}

/// What is read once an answer is in: no answer, no results, or how many with the selected (else first) one.
/// None while nothing is typed.
pub(crate) fn ev_found_speech(failed: bool, typed: bool, hits: &[EvHit], total: u32, sel: Option<usize>, ko: bool) -> Option<String> {
    let n = hits.len();
    if failed {
        return Some(if ko { "Everything 응답 없음" } else { "Everything did not answer" }.to_string());
    }
    if !typed {
        return None;
    }
    if n == 0 {
        return Some(if ko { "결과 없음" } else { "No results" }.to_string());
    }
    let all = (total as usize).max(n);
    let count = match ko {
        true => format!("결과 {}개", group_digits(all as u64)),
        false => format!("{} {}", group_digits(all as u64), if all == 1 { "result" } else { "results" }),
    };
    let k = sel.filter(|&k| k < n).unwrap_or(0);
    Some(format!("{count} · {}", ev_speech(&hits[k], k + 1, n, total, ko)))
}

/// Alt+O's words, read before the answer that follows it.
pub(crate) fn ev_scope_speech(here: bool, ko: bool) -> &'static str {
    match (ko, here) {
        (false, true) => "Only under this folder: on",
        (false, false) => "Only under this folder: off",
        (true, true) => "이 폴더 아래에서만: 켬",
        (true, false) => "이 폴더 아래에서만: 끔",
    }
}

/// First row on screen so that `sel` is visible, moving as little as possible.
pub(crate) fn ev_scroll(top: usize, sel: usize, rows: usize) -> usize {
    if sel < top {
        sel
    } else if sel >= top + rows {
        sel + 1 - rows
    } else {
        top
    }
}

pub(crate) struct EvGeo {
    pub(crate) w: i32,
    pub(crate) h: i32,
    pub(crate) field: RECT,
    pub(crate) glass: RECT,
    pub(crate) edit: RECT,
    pub(crate) scope: RECT, // the toggle: box and label, all clickable
    pub(crate) check: RECT,
    pub(crate) count: RECT,
    pub(crate) head: [RECT; 4], // column titles: name, path, size, date modified; the rows use the same x ranges
    pub(crate) list: RECT,
    pub(crate) rows: Vec<RECT>,
}

/// Popup width: wide enough for the four columns, but never wider than the screen's `avail` px.
pub(crate) fn ev_width(avail: i32, dpi: i32) -> i32 {
    (860 * dpi / 96).min(avail).max(420 * dpi / 96)
}

/// grids.ini's "0.42,0.7,0.84": three borders, in order, inside the row. Anything else: the default widths.
pub(crate) fn ev_cols_parse(v: &str) -> Option<[f64; 3]> {
    let p: Vec<f64> = v.split(',').map(|x| x.trim().parse::<f64>()).collect::<std::result::Result<_, _>>().ok()?;
    let c: [f64; 3] = p.try_into().ok()?;
    (c.iter().all(|x| x.is_finite()) && 0.0 < c[0] && c[0] < c[1] && c[1] < c[2] && c[2] < 1.0).then_some(c)
}

const EV_COL_MIN: i32 = 40; // narrowest column at 96 dpi

/// The three column borders, as px from the row's left over a row `span` px wide: dragged ones (parts of the
/// span) or the defaults (date 126+, size 80+, name 42% of the rest). Every column stays at least EV_COL_MIN wide.
pub(crate) fn ev_borders(span: i32, dpi: i32, cols: Option<[f64; 3]>) -> [i32; 3] {
    let s = |v: i32| v * dpi / 96;
    let b = match cols {
        Some(c) => c.map(|f| (f * span as f64).round() as i32),
        None => {
            let b3 = span - s(126).max(span * 16 / 100);
            let b2 = b3 - s(80).max(span * 10 / 100);
            [b2 * 42 / 100, b2, b3]
        }
    };
    let m = s(EV_COL_MIN);
    let b0 = b[0].min(span - 3 * m).max(m);
    let b1 = b[1].min(span - 2 * m).max(b0 + m);
    [b0, b1, b[2].min(span - m).max(b1 + m)]
}

/// Border `k` dragged to `x` px from the row's left: the new borders as parts of the span, the neighbours kept.
pub(crate) fn ev_drag_cols(cur: [i32; 3], k: usize, x: i32, span: i32, dpi: i32) -> [f64; 3] {
    let m = EV_COL_MIN * dpi / 96;
    let mut b = cur;
    let lo = if k == 0 { m } else { b[k - 1] + m };
    let hi = if k == 2 { span - m } else { b[k + 1] - m };
    b[k] = x.min(hi).max(lo);
    b.map(|v| v as f64 / span.max(1) as f64)
}

/// The border under the pointer in the header row: within 4 px of it.
pub(crate) fn ev_border_at(g: &EvGeo, x: i32, y: i32, dpi: i32) -> Option<usize> {
    let h = g.head[0];
    if y < h.top || y >= h.bottom {
        return None;
    }
    (0..3).find(|&k| (x - g.head[k + 1].left).abs() <= 4 * dpi / 96)
}

pub(crate) fn ev_geo(fh: i32, dpi: i32, n: usize, w: i32) -> EvGeo {
    ev_geo_cols(fh, dpi, n, w, None)
}

pub(crate) fn ev_geo_cols(fh: i32, dpi: i32, n: usize, w: i32, cols: Option<[f64; 3]>) -> EvGeo {
    let s = |v: i32| v * dpi / 96;
    let (pad, rh) = (s(6), s(EV_RH));
    let field = RECT { left: pad, top: pad, right: w - pad, bottom: pad + s(32) };
    let glass = RECT { right: field.left + s(30), ..field };
    let et = (field.top + field.bottom - fh) / 2;
    let edit = RECT { left: glass.right, top: et, right: field.right - s(8), bottom: et + fh };
    let line = RECT { left: pad, top: field.bottom + s(4), right: w - pad, bottom: field.bottom + s(30) };
    let mid = (line.top + line.bottom) / 2;
    let check = RECT { left: line.left + s(8), top: mid - s(8), right: line.left + s(24), bottom: mid + s(8) };
    let scope = RECT { right: line.left + s(270), ..line };
    let count = RECT { left: scope.right, right: line.right - s(8), ..line };
    let ht = line.bottom + s(4);
    let (x0, xr) = (pad, w - pad - s(6));
    let [x1, x2, x3] = ev_borders(xr - x0, dpi, cols).map(|b| x0 + b);
    let col = |l: i32, r: i32| RECT { left: l, top: ht, right: r, bottom: ht + s(26) };
    let head = [col(x0, x1), col(x1, x2), col(x2, x3), col(x3, xr)];
    let top = ht + s(26) + s(2);
    let rows = (0..n as i32).map(|k| RECT { left: pad, top: top + k * rh, right: w - pad, bottom: top + (k + 1) * rh }).collect();
    let list = RECT { left: pad, top, right: w - pad, bottom: top + n as i32 * rh };
    EvGeo { w, h: list.bottom + pad, field, glass, edit, scope, check, count, head, list, rows }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum EvSpot {
    Scope,
    Head(usize), // column title: 0 name, 1 path, 2 size, 3 date modified
    Row(usize),  // index on screen, not in the list
}

/// Rows that fit in `avail` px of height: the full list, else fewer, never under 3.
pub(crate) fn ev_rows_fit(avail: i32, fh: i32, dpi: i32) -> usize {
    let head = ev_geo(fh, dpi, 0, ev_width(i32::MAX, dpi)).h;
    ((avail - head) / (EV_RH * dpi / 96)).clamp(3, EV_ROWS as i32) as usize
}

pub(crate) fn ev_hit(g: &EvGeo, x: i32, y: i32) -> Option<EvSpot> {
    if inside(g.scope, x, y) {
        return Some(EvSpot::Scope);
    }
    if let Some(c) = g.head.iter().position(|r| inside(*r, x, y)) {
        return Some(EvSpot::Head(c));
    }
    g.rows.iter().position(|r| inside(*r, x, y)).map(EvSpot::Row)
}

// ---------- Everything itself ----------

/// Everything's IPC window (1.4, or a 1.5 alpha running as its own instance).
pub(crate) unsafe fn ev_window() -> Option<HWND> {
    for class in [w!("EVERYTHING_TASKBAR_NOTIFICATION"), w!("EVERYTHING_TASKBAR_NOTIFICATION_(1.5a)")] {
        if let Ok(h) = FindWindowW(class, PCWSTR::null()) {
            return Some(h);
        }
    }
    None
}

/// For relayout: is the button shown (looked up again each time, it costs a FindWindow).
pub(crate) unsafe fn ev_shown() -> bool {
    let on = ev_window().is_some();
    EV_ON.store(on, Ordering::Relaxed);
    on
}

/// Status tick: Everything started or quit since the last layout.
pub(crate) unsafe fn ev_watch() {
    if ev_window().is_some() != EV_ON.load(Ordering::Relaxed) && !app(|a| a.drag.is_some() || a.sizing) {
        relayout();
    }
}

// ---------- popup ----------

unsafe fn geo_now() -> EvGeo {
    let (n, w) = ev(|e| (e.rows, e.w));
    app(|a| ev_geo_cols(a.fh, a.dpi, n, w, a.s.ev_cols))
}

pub(crate) unsafe fn open_ev() {
    if ev_window().is_none() {
        warn(tr("Everything is not running · start it to search the whole PC", "Everything이 실행 중이 아님 · 실행하면 PC 전체에서 찾을 수 있음").into());
        return;
    }
    let (open, edit, closed, last) = ev(|e| (e.h, e.edit, e.closed, e.last.clone()));
    if !open.0.is_null() {
        _ = SetFocus(Some(edit));
        return;
    }
    // a click on the button first deactivates (closes) the popup; don't reopen it right away
    if closed.is_some_and(|t| t.elapsed().as_millis() < 300) {
        return;
    }
    let (main, font, fh, dpi) = app(|a| (a.main, a.font, a.fh, a.dpi));
    let mut rc = RECT::default();
    match GetDlgItem(Some(main), ID_TB_EV) {
        Ok(b) if IsWindowVisible(b).as_bool() => _ = GetWindowRect(b, &mut rc),
        _ => {
            _ = GetWindowRect(main, &mut rc);
            rc = RECT { left: rc.left + 24 * dpi / 96, top: rc.top, right: rc.left, bottom: rc.top + 60 * dpi / 96 };
        }
    }
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    _ = GetMonitorInfoW(MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST), &mut mi);
    let rows = ev_rows_fit(mi.rcWork.bottom - rc.bottom - 12 * dpi / 96, fh, dpi);
    let w = ev_width(mi.rcWork.right - mi.rcWork.left - 12 * dpi / 96, dpi);
    ev(|e| (e.rows, e.w) = (rows, w));
    let g = ev_geo(fh, dpi, rows, w);
    let at = fit(RECT { left: rc.left, top: rc.bottom + g.field.top, right: rc.left + g.w, bottom: rc.bottom + g.field.top + g.h }, mi.rcWork);
    let prev = GetFocus();
    let style = WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN;
    let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, w!("GridsEv"), w!(""), style, at.left, at.top, g.w, g.h, Some(main), None, None, None) else {
        return;
    };
    popup_chrome(h);
    // No ChangeWindowMessageFilterEx: an elevated Everything's replies get through UIPI anyway (higher to lower);
    // opening the filter only let lower-integrity processes post fake result lists.
    // the row tooltip: full name, folder, size and date, shown as soon as the pointer is on a row
    let tip_style = WS_POPUP | WINDOW_STYLE(0x01 | 0x02 | 0x10 | 0x20); // TTS_ALWAYSTIP | TTS_NOPREFIX | TTS_NOANIMATE | TTS_NOFADE: at once
    let tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, None, tip_style, 0, 0, 0, 0, Some(h), None, None, None).unwrap_or_default();
    if !tip.0.is_null() {
        let ti = tip_tool(h, w!(""));
        SendMessageW(tip, TTM_ADDTOOLW, None, Some(LPARAM(&ti as *const _ as isize)));
        SendMessageW(tip, TTM_SETMAXTIPWIDTH, None, Some(LPARAM((g.w * 9 / 10) as isize)));
    }
    let e = g.edit;
    let edit = child(h, w!("EDIT"), w!(""), ES_AUTOHSCROLL as u32, WINDOW_EX_STYLE(0), 1, font);
    _ = MoveWindow(edit, e.left, e.top, e.right - e.left, e.bottom - e.top, false);
    // what a screen reader says on the box (taken off in WM_DESTROY, however the popup goes)
    a11y_name(edit, Some(tr("Search with Everything", "Everything으로 검색")));
    a11y_desc(
        edit,
        Some(tr(
            "↑/↓ choose a result · F3 preview it · Enter show it in its folder · Ctrl+Enter open the folder · Alt+O only under this folder · Ctrl+C copy the result picked with ↑/↓ · Esc close",
            "↑/↓ 결과 고르기 · F3 미리보기 · Enter 그 폴더에서 보기 · Ctrl+Enter 폴더 안으로 · Alt+O 이 폴더 아래에서만 · Ctrl+C ↑/↓로 고른 결과 복사 · Esc 닫기",
        )),
    );
    ev(|e| {
        (e.h, e.edit, e.prev, e.hits, e.total, e.sel, e.top, e.hot) = (h, edit, prev, Vec::new(), 0, None, 0, None);
        e.wheel = 0;
        (e.said, e.scope_new) = (String::new(), false);
        (e.tip, e.tip_row, e.drag) = (tip, None, None);
        (e.waiting, e.failed) = (false, false);
        (e.stale, e.pending) = (false, None); // setting the kept text below makes it stale again (EN_CHANGE)
    });
    // the last search comes back selected, its results with it (EN_CHANGE asks again)
    _ = SetWindowTextW(edit, &HSTRING::from(last));
    _ = SetFocus(Some(edit));
    SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
}

// The search popup is up (shortcut tip after the toolbar button).
pub(crate) fn ev_popup_up() -> bool {
    ev(|e| !e.h.0.is_null())
}

pub(crate) unsafe fn ev_close(back: bool) {
    let (h, prev) = ev(|e| (e.h, e.prev));
    if h.0.is_null() {
        return;
    }
    _ = DestroyWindow(h);
    if !back {
        return;
    }
    let (main, active, kbd) = app(|a| (a.main, a.s.active, a.tb_kbd));
    let btn = GetDlgItem(Some(main), ID_TB_EV).unwrap_or_default();
    // opened from the toolbar keys (F6, Enter): back to the button, as the layout / load popups
    if !prev.0.is_null() && IsWindow(Some(prev)).as_bool() && IsWindowVisible(prev).as_bool() && (prev != btn || kbd) {
        _ = SetFocus(Some(prev));
    } else {
        focus_view(active);
    }
}

// Sends the box's text to Everything; the answer comes as WM_COPYDATA to the popup.
unsafe fn ev_send() {
    let (h, edit) = ev(|e| (e.h, e.edit));
    if h.0.is_null() {
        return;
    }
    // a typing timer still set would send again and drop a waiting Enter (Alt+O or a column title right after typing)
    _ = KillTimer(Some(h), TIMER_EV_QUERY);
    let raw = text_of(edit);
    let under = app(|a| a.s.ev_here.then(|| a.s.paths[a.s.active].clone()));
    let text = ev_text(&raw, under.as_deref());
    let ipc = ev_window();
    let id = ev(|e| {
        e.last = raw;
        e.said.clear(); // a new answer is read even when it says what the last one said
        e.gen = e.gen.wrapping_add(1);
        e.stale = false;
        // an Enter waits for this query only if it asked for it (Alt+O, a column title: the wait is off)
        if e.pending.is_some_and(|p| p.gen != e.gen) {
            e.pending = None;
        }
        (e.hits, e.total, e.sel, e.top, e.failed) = (Vec::new(), 0, None, 0, false);
        e.waiting = text.is_some();
        REPLY_BASE.wrapping_add(e.gen)
    });
    if let Some(text) = text {
        let sort = app(|a| a.s.ev_sort);
        let q = ev_query(h.0 as usize as u32, id, &text, sort); // a 32-bit HWND: window handles fit, Everything widens it back
        let cd = CopyData { dw: QUERY2, cb: q.len() as u32, lp: q.as_ptr() as _ };
        let sent = ipc.is_some_and(|w| {
            let lp = LPARAM(&cd as *const CopyData as isize);
            SendMessageTimeoutW(w, WM_COPYDATA, WPARAM(h.0 as usize), lp, SMTO_ABORTIFHUNG, 2000, None).0 != 0
        });
        if !sent {
            ev(|e| (e.waiting, e.failed) = (false, true));
        }
    }
    // no answer to wait for (nothing typed, Everything gone): what there is to say is read a little later
    if !ev(|e| e.waiting) {
        _ = SetTimer(Some(h), TIMER_EV_SAY, 400, None);
    }
    _ = InvalidateRect(Some(h), None, false);
}

// TIMER_EV_SAY: the answer (or why there is none) for a screen reader, Alt+O's on/off before it. Read out of ev():
// the reader may call straight back in.
unsafe fn ev_say_found() {
    let ko = KO.load(Ordering::Relaxed);
    let here = app(|a| a.s.ev_here);
    let line = ev(|e| {
        if e.waiting {
            return None; // another query is out; its answer sets the timer again
        }
        let found = ev_found_speech(e.failed, !e.last.trim().is_empty(), &e.hits, e.total, e.sel, ko);
        let scope = std::mem::take(&mut e.scope_new).then(|| ev_scope_speech(here, ko).to_string());
        let line = match (scope, found) {
            (Some(s), Some(f)) => format!("{s} · {f}"),
            (s, f) => s.or(f)?,
        };
        (line != e.said).then(|| {
            e.said = line.clone();
            line
        })
    });
    if let Some(t) = line {
        say_only(&t);
    }
}

fn tip_tool(h: HWND, text: PCWSTR) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_TRACK | TTF_ABSOLUTE | TTF_TRANSPARENT,
        hwnd: h,
        uId: 1,
        lpszText: PWSTR(text.0 as *mut u16),
        ..Default::default()
    }
}

/// What the row tooltip says: the whole name, its folder, then size and date when known.
pub(crate) fn ev_tip_text(hit: &EvHit, date: &str) -> String {
    let mut t = format!("{}\n{}", hit.name, root(&hit.dir));
    let size = hit.size.map(|b| match b {
        0..=1023 => human(b),
        _ => format!("{} ({} B)", human(b), group_digits(b)),
    });
    let facts: Vec<String> = size.into_iter().chain((!date.is_empty()).then(|| date.to_string())).collect();
    if !facts.is_empty() {
        t += &format!("\n{}", facts.join("  ·  "));
    }
    t
}

// Shows the tooltip for list row `k` (None hides it), just under that row on screen, at the pointer's x.
unsafe fn ev_tip(k: Option<usize>, row: RECT, x: i32) {
    let (h, tip, was) = ev(|e| (e.h, e.tip, e.tip_row));
    if tip.0.is_null() || was == k {
        return;
    }
    ev(|e| e.tip_row = k);
    let hit = k.and_then(|k| ev(|e| e.hits.get(k).cloned()));
    let Some(hit) = hit else {
        let ti = tip_tool(h, w!(""));
        SendMessageW(tip, TTM_TRACKACTIVATE, Some(WPARAM(0)), Some(LPARAM(&ti as *const _ as isize)));
        return;
    };
    let text = HSTRING::from(ev_tip_text(&hit, &hit.modified.map(ev_date).unwrap_or_default()));
    let ti = tip_tool(h, PCWSTR(text.as_ptr()));
    SendMessageW(tip, TTM_UPDATETIPTEXTW, None, Some(LPARAM(&ti as *const _ as isize)));
    let dpi = app(|a| a.dpi);
    let mut p = POINT { x: x + 12 * dpi / 96, y: row.bottom + 2 * dpi / 96 };
    _ = ClientToScreen(h, &mut p);
    let at = (p.x as u32 & 0xffff) | ((p.y as u32 & 0xffff) << 16);
    SendMessageW(tip, TTM_TRACKPOSITION, None, Some(LPARAM(at as isize)));
    SendMessageW(tip, TTM_TRACKACTIVATE, Some(WPARAM(1)), Some(LPARAM(&ti as *const _ as isize)));
}

unsafe fn ev_tip_hide() {
    ev_tip(None, RECT::default(), 0);
}

// The border under the pointer right now (for the cursor).
unsafe fn border_under(h: HWND) -> Option<usize> {
    let mut p = POINT::default();
    _ = GetCursorPos(&mut p);
    _ = ScreenToClient(h, &mut p);
    let dpi = app(|a| a.dpi);
    ev_border_at(&geo_now(), p.x, p.y, dpi)
}

unsafe fn ev_move(d: i32) {
    ev_tip_hide();
    let ko = KO.load(Ordering::Relaxed);
    let (h, edit, picked, line) = ev(|e| {
        let was = e.sel;
        e.sel = ev_step(e.sel, e.hits.len(), d);
        if let Some(k) = e.sel {
            e.top = ev_scroll(e.top, k, e.rows);
        }
        // the row it moved to is read out; nothing at either end of the list, so a held key goes quiet there
        let line = e.sel.filter(|_| e.sel != was).and_then(|k| e.hits.get(k).map(|hit| ev_speech(hit, k + 1, e.hits.len(), e.total, ko)));
        let line = line.filter(|l| *l != e.said);
        if let Some(l) = &line {
            e.said = l.clone();
        }
        (e.h, e.edit, e.sel.is_some(), line)
    });
    if picked {
        box_unpick(edit); // also when the row stays (the only result, either end)
    }
    _ = InvalidateRect(Some(h), None, false);
    if let Some(t) = line {
        say_only(&t);
    }
}

/// The popup and its box.
pub(crate) fn ev_windows() -> (HWND, HWND) {
    ev(|e| (e.h, e.edit))
}

/// The row chosen, and how many there are.
pub(crate) fn ev_row() -> (Option<usize>, usize) {
    ev(|e| (e.sel, e.hits.len()))
}

/// Whether F3 shows row `k`: not a drive (no folder it is in), as Ctrl+C.
pub(crate) fn ev_shows(k: usize) -> bool {
    ev(|e| e.hits.get(k).is_some_and(|h| !h.dir.is_empty()))
}

/// Row `k` chosen from the preview, which says itself what it is.
pub(crate) unsafe fn ev_pick(k: usize) {
    let (h, edit) = ev(|e| {
        e.sel = Some(k);
        e.top = ev_scroll(e.top, k, e.rows);
        (e.h, e.edit)
    });
    box_unpick(edit);
    _ = InvalidateRect(Some(h), None, false);
}

/// The chosen row's path, for F3; None while the list isn't the typed text's answer, or on a drive.
pub(crate) fn ev_found() -> Option<String> {
    let k = ev_row().0.filter(|&k| ev_shows(k))?;
    ev(|e| (ev_enter_plan(e.stale, e.waiting, e.failed, true) == EvEnter::Open).then(|| ev_full(&e.hits[k])))
}

unsafe fn ev_toggle_scope() {
    app(|a| a.s.ev_here ^= true);
    ev(|e| e.scope_new = true); // said with the answer it brings, not alone (one live text would cover the other)
    ev_send();
}

// A column title clicked: Everything sorts all the matches (not only the rows shown) and sends the first ones again.
unsafe fn ev_sort_by(col: usize) {
    app(|a| a.s.ev_sort = ev_sort_click(a.s.ev_sort, col));
    ev_send();
}

// Keys in the search box: moves in the list, Enter, Esc, Alt+O, F3 and Ctrl+C on a result. None: not the box's key,
// key() goes on.
pub(crate) unsafe fn ev_key(m: &MSG) -> Option<bool> {
    let edit = ev(|e| e.edit);
    if edit.0.is_null() || m.hwnd != edit {
        return None;
    }
    let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
    let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
    let page = ev(|e| e.rows) as i32;
    match VIRTUAL_KEY(m.wParam.0 as u16) {
        VK_ESCAPE => ev_close(true),
        VK_RETURN => {
            app(|a| a.held = Some(VK_RETURN.0)); // its repeats must not open the file in the list after
            let (h, stale, plan, k) = ev(|e| (e.h, e.stale, ev_enter_plan(e.stale, e.waiting, e.failed, e.sel.is_some()), e.sel));
            match plan {
                EvEnter::Open => ev_open(k, ctrl),
                EvEnter::Beep => _ = MessageBeep(MB_ICONWARNING),
                // the list on screen is the old text's (or none yet): the typed text's first result opens once
                // Everything answers. Marked before asking: the answer can come back inside ev_send.
                EvEnter::Defer => {
                    let at = Instant::now();
                    if stale {
                        _ = KillTimer(Some(h), TIMER_EV_QUERY);
                        ev(|e| e.pending = Some(EvPending { gen: e.gen.wrapping_add(1), into: ctrl, at }));
                        ev_send();
                    } else {
                        // already asked (Enter again while waiting): keep waiting for that answer, timed from this press
                        ev(|e| e.pending = Some(EvPending { gen: e.gen, into: ctrl, at }));
                    }
                    // no answer to wait for (nothing typed, not sent) or it came during the send: settled here
                    if !ev(|e| e.waiting) {
                        ev_open_pending();
                    }
                }
            }
        }
        VK_UP if !alt => ev_move(-1),
        VK_DOWN if !alt => ev_move(1),
        VK_PRIOR if !alt => ev_move(-page),
        VK_NEXT if !alt => ev_move(page),
        VK_O if alt && !ctrl => ev_toggle_scope(),
        VK_F3 if !ctrl && !shift && !alt => {
            if m.lParam.0 & (1 << 30) == 0 {
                ev_tip_hide();
                peek_found(Finder::Everything);
            }
        }
        VK_C if ctrl && !shift && !alt => {
            // a drive (no folder it is in) isn't copied
            let (current, path) = ev(|e| {
                let hit = e.sel.and_then(|k| e.hits.get(k)).filter(|h| !h.dir.is_empty());
                (ev_enter_plan(e.stale, e.waiting, e.failed, e.sel.is_some()) == EvEnter::Open, hit.map(ev_full))
            });
            let what = found_copy(box_picked(edit), current, path.is_some());
            if what == FoundCopy::Text {
                return Some(false);
            }
            app(|a| a.held = Some(VK_C.0)); // its repeats must not copy the list's selection over it after
            match path.filter(|_| what == FoundCopy::File) {
                None => _ = MessageBeep(MB_ICONWARNING),
                Some(p) => {
                    // failed: said why, the popup stays
                    if copy_found(p) {
                        // to the list, not where the focus was (the address bar, a button): Ctrl+V pastes there
                        ev_close(false);
                        focus_view(app(|a| a.s.active));
                    }
                }
            }
        }
        _ => return Some(false),
    }
    Some(true)
}

// An Enter that waited: its query's answer is in, so the first result opens (beep when there is none). Dropped
// when another query went out since, the popup is gone, or the answer came too late to still move the pane.
unsafe fn ev_open_pending() {
    let go = ev(|e| {
        let p = e.pending.take()?;
        let plan = ev_enter_plan(e.stale, e.waiting, e.failed, e.sel.is_some());
        (!e.h.0.is_null() && p.gen == e.gen).then_some((p, plan, e.sel))
    });
    match go {
        Some((p, EvEnter::Open, k)) if p.at.elapsed() <= EV_ENTER_WAIT => ev_open(k, p.into),
        Some((_, EvEnter::Beep, _)) => _ = MessageBeep(MB_ICONWARNING),
        _ => {}
    }
}

// Enter / click: the active pane shows the result's folder with the result selected (Ctrl: a folder opens).
pub(crate) unsafe fn ev_open(k: Option<usize>, into: bool) {
    let Some(hit) = ev(|e| k.and_then(|k| e.hits.get(k).cloned())) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let i = app(|a| a.s.active);
    ev_close(false);
    let (to, name) = ev_target(&hit, into);
    show_looked(i, to, name, None);
}

// Pane i shows folder `to`, then (TIMER_EV_SELECT) selects `name` there once its list has it. Also folder usage's Enter.
// false: the folder couldn't be opened (said on the status line).
pub(crate) unsafe fn show_in_pane(i: usize, to: String, name: Option<String>) -> bool {
    let main = app(|a| a.main);
    let here = app(|a| same_dir(&a.s.paths[i], &to));
    if !here && !navigate(i, &to) {
        warn(format!("{}: {to}", tr("Can't open", "열 수 없음")));
        focus_view(i);
        return false;
    }
    focus_view(i);
    if let Some(name) = name {
        pick_later(main, i, to, name, Duration::from_secs(5));
    }
    true
}

// show_in_pane for a place that may be on a NAS that is off or asleep: its folder is looked at first (looked), unless
// the pane shows it already. `note` is said as the pane goes there: a folder that won't open puts "Can't open" over it.
pub(crate) unsafe fn show_looked(i: usize, to: String, name: Option<String>, note: Option<String>) {
    let here = app(|a| same_dir(&a.s.paths[i], &to));
    let dir = to.clone();
    let go = move || {
        if let Some(n) = note {
            set_note(n);
        }
        show_in_pane(i, to, name);
    };
    if here {
        wake_drop(); // the latest pick, as in looked: an earlier folder's late answer won't take the pane away
    } else if !looked(i, &dir, Fail::FolderCantOpen, &dir, go.clone()) {
        return focus_view(i); // the popup or menu it was picked in is gone
    }
    go();
}

// Selects `name` in pane i (TIMER_EV_SELECT) once the pane shows `dir` and its list has it, trying for `wait`.
// One at a time: a later pick replaces it. Also a file given on the command line at start (main).
pub(crate) unsafe fn pick_later(main: HWND, i: usize, dir: String, name: String, wait: Duration) {
    let at = Instant::now();
    ev(|e| e.pick = Some(EvPick { pane: i, dir, name, until: at + wait, at, many: None }));
    SetTimer(Some(main), TIMER_EV_SELECT, 50, None);
}

// pick_later for what a copy brought (Ctrl+J): those the list has are selected at once, more as it fills.
// seen: a list already looked through and told of (its items, how many of the job's were selected).
pub(crate) unsafe fn pick_many(main: HWND, i: usize, job: Arc<Arrived>, seen: Option<(i32, usize)>) {
    let at = Instant::now();
    let (count, got) = seen.unwrap_or((0, 0));
    let (dir, many) = (job.dir.clone(), Some(ManyPick { job, count, got, told: seen.is_some() && got == 0 }));
    ev(|e| e.pick = Some(EvPick { pane: i, dir, name: String::new(), until: at + Duration::from_secs(5), at, many }));
    SetTimer(Some(main), TIMER_EV_SELECT, 50, None);
}

// One look for pick_many in pane i, which shows the folder; true = over (all selected, or a list too big to).
unsafe fn many_tick(i: usize, m: &ManyPick, late: bool) -> bool {
    let count = view_of::<IFolderView2>(i).and_then(|fv| fv.ItemCount(SVGIO_ALLVIEW).ok()).unwrap_or(0);
    let mut got = m.got;
    if count != m.count {
        let Some(n) = select_arrived(i, &m.job, got == 0) else { return true };
        if n > 0 && got == 0 {
            focus_view(i);
        }
        if n > 0 && n != got {
            arrived_said(i, &m.job, n);
        }
        got = n;
        ev(|e| {
            if let Some(m) = e.pick.as_mut().and_then(|p| p.many.as_mut()) {
                (m.count, m.got) = (count, got);
            }
        });
    }
    if late && got == 0 && !m.told {
        arrived_said(i, &m.job, 0);
    }
    got == m.job.items.len()
}

// Whether input reaching the message loop while a pick_later waits ends that wait: the user has moved on (another
// pane, another file, F2), and a late selection would take their focus and selection away. A fresh key that is
// not Ctrl, Shift, Alt or Win alone, or a button pressed in a window's client area; not a key's repeat (a held
// Enter that chose the result), a click on a title bar (it only brings the window up), the wheel, a double-click
// message, nor a press within the double-click time of the pick (the second press of a double-click on a result
// row, which closed its popup and so lands in the pane below). The input that sets a pick is dispatched after
// this check, so it never ends its own pick. `age_ms`: since the pick was set.
pub(crate) fn pick_cancels(msg: u32, vk: u16, lparam: isize, age_ms: u128, dbl_ms: u32) -> bool {
    match msg {
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => age_ms >= dbl_ms as u128,
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let modifier = [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN, VK_LCONTROL, VK_RCONTROL, VK_LSHIFT, VK_RSHIFT, VK_LMENU, VK_RMENU]
                .iter()
                .any(|k| k.0 == vk);
            lparam & (1 << 30) == 0 && !modifier
        }
        _ => false,
    }
}

// pre_translate: a key or click that pick_cancels says ends a waiting pick_later drops it and its timer.
pub(crate) unsafe fn pick_input(m: &MSG) {
    let Some(age) = ev(|e| e.pick.as_ref().map(|p| p.at.elapsed())) else { return };
    if pick_cancels(m.message, m.wParam.0 as u16, m.lParam.0, age.as_millis(), GetDoubleClickTime()) {
        cancel_pick();
    }
}

// Drops a waiting pick_later: the pane keeps what the user did meanwhile (like cancel_tree_sync).
pub(crate) unsafe fn cancel_pick() {
    if ev(|e| e.pick.take()).is_none() {
        return;
    }
    let main = app(|a| a.main);
    if !main.0.is_null() {
        _ = KillTimer(Some(main), TIMER_EV_SELECT);
    }
}

// TIMER_EV_SELECT: once the pane shows the folder and its list has the item, select it. Gives up after a while
// (hidden by the filter or hidden files, or gone).
pub(crate) unsafe fn ev_pick_tick(main: HWND) {
    let p = ev(|e| e.pick.clone());
    let done = match p {
        None => true,
        Some(p) => {
            let there = app(|a| p.pane < a.s.panes() && same_dir(&a.s.paths[p.pane], &p.dir));
            let late = Instant::now() > p.until;
            match &p.many {
                Some(m) => (there && many_tick(p.pane, m, late)) || late,
                None => late || (there && select_name(p.pane, &p.name)),
            }
        }
    };
    if done {
        ev(|e| e.pick = None);
        _ = KillTimer(Some(main), TIMER_EV_SELECT);
    }
}

// A pick_later still waiting to select a file in pane i (it, not a folder's last item, says what is selected there).
pub(crate) fn picking(i: usize) -> bool {
    ev(|e| e.pick.as_ref().is_some_and(|p| p.pane == i))
}

unsafe fn select_name(i: usize, name: &str) -> bool {
    let ok = select_quiet(i, name) == Some(true);
    if ok {
        focus_view(i);
    }
    ok
}

// select_name without taking the focus: the keyboard may be in the tree, the address bar or another pane (nav.rs spot_tick).
// Some(false): not selected yet (no view or list yet); None: the folder has no item by that name (gone), so waiting
// on it only calls the shell again (a slow network folder's UI stalling every tick).
pub(crate) unsafe fn select_quiet(i: usize, name: &str) -> Option<bool> {
    let (Some(fv), Some(sv)) = (view_of::<IFolderView2>(i), view_of::<IShellView>(i)) else { return Some(false) };
    let Ok(sf) = fv.GetFolder::<IShellFolder>() else { return Some(false) };
    let mut pidl = std::ptr::null_mut();
    if sf.ParseDisplayName(HWND::default(), None, &HSTRING::from(name), None, &mut pidl, std::ptr::null_mut()).is_err() {
        return None;
    }
    let flags = SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0 | SVSI_ENSUREVISIBLE.0 | SVSI_FOCUSED.0;
    // the list may not hold it yet right after the folder opened: only a real selection counts
    let ok = sv.SelectItem(pidl, flags as u32).is_ok() && fv.GetSelectionState(pidl).is_ok_and(|s| s & SVSI_SELECT.0 as u32 != 0);
    CoTaskMemFree(Some(pidl as _));
    Some(ok)
}

// The shell's icon for a name, by its type only (no disk access).
pub(crate) unsafe fn type_icon(name: &str, folder: bool) -> i32 {
    let mut fi = SHFILEINFOW::default();
    let attr = if folder { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
    let flags = SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES;
    if SHGetFileInfoW(&HSTRING::from(name), attr, Some(&mut fi), size_of::<SHFILEINFOW>() as u32, flags) == 0 {
        return -1;
    }
    fi.iIcon
}

/// A FILETIME (UTC) as local "2026-11-03 14:05", the way Explorer's list, the preview and the table copy write
/// dates (the same local_date); empty if it can't be converted.
fn ev_date(ft: u64) -> String {
    let d = local_date(ft);
    if d == [0; 6] { String::new() } else { date_min(d) }
}

unsafe fn paint_ev(h: HWND) {
    let g = geo_now();
    let (dpi, font, small, icon_font, accent, here, sort) =
        app(|a| (a.dpi, a.font, a.small_font, a.icon_font, a.s.accent_now(), a.s.ev_here, a.s.ev_sort));
    let (sort_col, sort_desc) = ev_sort_col(sort);
    // icons for the rows about to show, once each
    let (top, n, shown) = ev(|e| (e.top, e.hits.len(), e.rows));
    for k in top..(top + shown).min(n) {
        if let Some((name, folder)) = ev(|e| e.hits[k].icon.is_none().then(|| (e.hits[k].name.clone(), e.hits[k].folder))) {
            let icon = type_icon(&name, folder);
            ev(|e| {
                if let Some(x) = e.hits.get_mut(k) {
                    x.icon = Some(icon);
                }
            });
        }
    }
    let words = ev(|e| ev_words(&e.last)); // ev_send empties the rows as it sets `last`: they are always its own
    let (rows, sel, hot, waiting, failed, total, typed) =
        ev(|e| (e.hits[e.top.min(n)..(e.top + shown).min(n)].to_vec(), e.sel, e.hot, e.waiting, e.failed, e.total, !e.last.trim().is_empty()));
    let ilist = small_ilist();
    let s = |v: i32| v * dpi / 96;
    buffered(h, |dc, rc| {
        fill(dc, rc, pal().card);
        frame(dc, rc, 1, pal().line);
        fill(dc, g.field, pal().pill);
        frame(dc, g.field, 1, accent);
        text(dc, g.glass, ICON_SEARCH, icon_font, EV_ORANGE, DT_CENTER);
        // the toggle: a square box, filled with the selection colour and a tick when on
        let hot_scope = hot == Some(EvSpot::Scope);
        if here {
            fill(dc, g.check, accent);
            text(dc, g.check, ICON_CHECK, icon_font, on_color(accent), DT_CENTER);
        } else {
            frame(dc, g.check, 1, if hot_scope { pal().text } else { pal().sub });
        }
        let label = RECT { left: g.check.right + s(8), ..g.scope };
        text(dc, label, tr("Only under this folder", "이 폴더 아래에서만"), font, if hot_scope || here { pal().text } else { pal().sub }, DT_LEFT);
        let count = match (failed, waiting, rows.is_empty() && total == 0) {
            (true, ..) => tr("Everything did not answer", "Everything 응답 없음").to_string(),
            (_, true, _) => tr("Searching…", "찾는 중…").to_string(),
            _ if !typed => String::new(),
            (_, _, true) => tr("No results", "결과 없음").to_string(),
            _ if (n as u32) < total => match KO.load(Ordering::Relaxed) {
                true => format!("{}개 중 {n}개", group_digits(total as u64)),
                false => format!("{n} of {}", group_digits(total as u64)),
            },
            _ => match KO.load(Ordering::Relaxed) {
                true => format!("{n}개"),
                false => format!("{n} {}", if n == 1 { "result" } else { "results" }),
            },
        };
        text(dc, g.count, &count, small, pal().sub, DT_RIGHT);
        // column titles: click to sort, again to turn around; the sorted one is in text colour with its arrow
        let titles = [tr("Name", "이름"), tr("Path", "경로"), tr("Size", "크기"), tr("Date modified", "수정한 날짜")];
        for (c, (r, t)) in g.head.iter().zip(titles).enumerate() {
            if hot == Some(EvSpot::Head(c)) {
                fill(dc, *r, pal().pill);
            }
            if c > 0 {
                fill(dc, RECT { left: r.left, right: r.left + 1, top: r.top + s(5), bottom: r.bottom - s(5) }, pal().line);
            }
            let on = c == sort_col;
            let label = if on { format!("{t} {}", if sort_desc { "\u{25BE}" } else { "\u{25B4}" }) } else { t.to_string() };
            let ink = if on || hot == Some(EvSpot::Head(c)) { pal().text } else { pal().sub };
            let tr_ = RECT { left: r.left + s(8), right: r.right - s(8), ..*r };
            text(dc, tr_, &label, small, ink, if c == 2 { DT_RIGHT } else { DT_LEFT });
        }
        fill(dc, RECT { top: g.list.top - s(2), bottom: g.list.top - s(1), ..g.list }, pal().line);
        if !typed {
            let hint = tr("Type a name · Everything's own syntax works too (ext:pdf, size:>1mb, dm:today) · click a column title to sort", "이름을 입력 · Everything 문법도 됨 (ext:pdf, size:>1mb, dm:today) · 열 제목을 누르면 정렬");
            text(dc, RECT { bottom: g.list.top + s(80), ..g.list }, hint, font, pal().sub, DT_CENTER);
        }
        for (j, (hit, row)) in rows.iter().zip(&g.rows).enumerate() {
            let k = top + j;
            let on = sel == Some(k);
            let (ink, sub) = if on { (on_color(accent), picked_sub(accent)) } else { (pal().text, pal().sub) };
            if on {
                fill(dc, *row, accent);
            } else if hot == Some(EvSpot::Row(j)) {
                fill(dc, *row, pal().pill);
            }
            let icon = RECT { left: g.head[0].left + s(8), top: row.top + (row.bottom - row.top - s(16)) / 2, right: g.head[0].left + s(24), bottom: 0 };
            if let (Some(il), Some(ix)) = (&ilist, hit.icon.filter(|&x| x >= 0)) {
                shell_icon(dc, il, ix, RECT { right: icon.left + s(16), bottom: icon.top + s(16), ..icon });
            }
            let cell = |c: usize| RECT { left: g.head[c].left + s(8), right: g.head[c].right - s(8), top: row.top, bottom: row.bottom };
            let hits = Hits { words: &words, accent, sel: on, pad: s(4) };
            text_hits(dc, RECT { left: icon.right + s(8), ..cell(0) }, &hit.name, font, ink, DT_LEFT, &hits);
            text(dc, cell(1), &root(&hit.dir), small, sub, DT_LEFT | DT_PATH_ELLIPSIS);
            if let Some(b) = hit.size {
                text(dc, cell(2), &human(b), small, sub, DT_RIGHT);
            }
            if let Some(t) = hit.modified {
                text(dc, cell(3), &ev_date(t), small, sub, DT_LEFT);
            }
        }
        // where the rows on screen sit in the whole list
        if n > shown {
            let (lh, x) = (g.list.bottom - g.list.top, g.list.right + s(1));
            let (t, b) = (top as i32 * lh / n as i32, (top + shown) as i32 * lh / n as i32);
            fill(dc, RECT { left: x, top: g.list.top + t, right: x + s(3), bottom: g.list.top + b }, pal().line);
        }
    });
}

pub(crate) extern "system" fn ev_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => paint_ev(h),
            WM_ERASEBKGND => return LRESULT(1),
            WM_CTLCOLOREDIT => return edit_colors(wp),
            WM_COMMAND if (wp.0 >> 16) as u32 == EN_CHANGE => {
                _ = KillTimer(Some(h), TIMER_EV_SAY); // still typing: nothing is read until the answers settle
                _ = SetTimer(Some(h), TIMER_EV_QUERY, 90, None);
                ev(|e| (e.stale, e.pending) = (true, None)); // the list is the old text's; an Enter waiting is off
            }
            WM_TIMER if wp.0 == TIMER_EV_OPEN => {
                _ = KillTimer(Some(h), TIMER_EV_OPEN);
                ev_open_pending();
            }
            WM_TIMER if wp.0 == TIMER_EV_QUERY => {
                _ = KillTimer(Some(h), TIMER_EV_QUERY);
                ev_send();
            }
            WM_TIMER if wp.0 == TIMER_EV_SAY => {
                _ = KillTimer(Some(h), TIMER_EV_SAY);
                ev_say_found();
            }
            // Everything's answer; only the last query's is shown. Copied out now: the buffer goes with the call.
            WM_COPYDATA => {
                let cd = &*(lp.0 as *const CopyData);
                let want = ev(|e| REPLY_BASE.wrapping_add(e.gen));
                if cd.dw == want as usize && !cd.lp.is_null() {
                    let got = ev_parse(std::slice::from_raw_parts(cd.lp as *const u8, cd.cb as usize));
                    ev(|e| {
                        e.waiting = false;
                        e.failed = got.is_none();
                        if let Some((hits, total)) = got {
                            e.sel = (!hits.is_empty()).then_some(0);
                            (e.hits, e.total, e.top) = (hits, total, 0);
                        }
                    });
                    _ = InvalidateRect(Some(h), None, false);
                    // read out a little later, not here: Everything waits on this call, and more typing may follow
                    _ = SetTimer(Some(h), TIMER_EV_SAY, 400, None);
                    // an Enter waited for this answer: opened just after, not while Everything waits on this call
                    if ev(|e| e.pending.is_some_and(|p| p.gen == e.gen)) {
                        _ = SetTimer(Some(h), TIMER_EV_OPEN, 0, None);
                    }
                }
                return LRESULT(1);
            }
            WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT && (ev(|e| e.drag.is_some()) || border_under(h).is_some()) => {
                SetCursor(LoadCursorW(None, IDC_SIZEWE).ok());
                return LRESULT(1);
            }
            WM_MOUSEMOVE if ev(|e| e.drag.is_some()) => {
                let (x, _) = xy(lp);
                let k = ev(|e| e.drag).unwrap_or(0);
                let g = geo_now();
                let dpi = app(|a| a.dpi);
                let (x0, span) = (g.head[0].left, g.head[3].right - g.head[0].left);
                let cur = [g.head[1].left - x0, g.head[2].left - x0, g.head[3].left - x0];
                let cols = ev_drag_cols(cur, k, x - x0, span, dpi);
                app(|a| a.s.ev_cols = Some(cols));
                _ = InvalidateRect(Some(h), None, false);
            }
            WM_MOUSEMOVE => {
                let (x, y) = xy(lp);
                let g = geo_now();
                let spot = ev_hit(&g, x, y);
                match spot {
                    Some(EvSpot::Row(j)) if ev(|e| e.top + j < e.hits.len()) => ev_tip(Some(ev(|e| e.top) + j), g.rows[j], x),
                    _ => ev_tip_hide(),
                }
                let n = ev(|e| e.hits.len().saturating_sub(e.top));
                let spot = spot.filter(|s| !matches!(s, EvSpot::Row(j) if *j >= n));
                if ev(|e| std::mem::replace(&mut e.hot, spot)) != spot {
                    _ = InvalidateRect(Some(h), None, false);
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    _ = TrackMouseEvent(&mut t);
                }
            }
            WM_MOUSELEAVE => {
                ev_tip_hide();
                if ev(|e| e.hot.take()).is_some() {
                    _ = InvalidateRect(Some(h), None, false);
                }
            }
            // a column border: drag to resize, double-click for the default widths
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if ev_border_at(&geo_now(), xy(lp).0, xy(lp).1, app(|a| a.dpi)).is_some() => {
                let (x, y) = xy(lp);
                let k = ev_border_at(&geo_now(), x, y, app(|a| a.dpi));
                ev_tip_hide();
                if msg == WM_LBUTTONDBLCLK {
                    app(|a| a.s.ev_cols = None);
                    _ = InvalidateRect(Some(h), None, false);
                } else {
                    ev(|e| e.drag = k);
                    SetCapture(h);
                }
            }
            WM_LBUTTONUP => {
                if ev(|e| e.drag.take()).is_some() {
                    _ = ReleaseCapture();
                }
            }
            WM_CAPTURECHANGED => ev(|e| e.drag = None),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = xy(lp);
                match ev_hit(&geo_now(), x, y) {
                    Some(EvSpot::Scope) => ev_toggle_scope(),
                    Some(EvSpot::Head(c)) => ev_sort_by(c),
                    Some(EvSpot::Row(j)) => {
                        let k = ev(|e| e.top + j);
                        if k < ev(|e| e.hits.len()) {
                            ev_open(Some(k), wp.0 & MK_CONTROL.0 as usize != 0);
                        }
                    }
                    None => {}
                }
            }
            WM_MOUSEWHEEL => {
                ev_tip_hide();
                let d = ev(|e| -wheel_notches(&mut e.wheel, (wp.0 >> 16) as i16 as i32) * 3);
                if d != 0 {
                    ev(|e| e.top = (e.top as i32 + d).clamp(0, e.hits.len().saturating_sub(e.rows) as i32) as usize);
                    _ = InvalidateRect(Some(h), None, false);
                }
            }
            // not for the F3 preview of its own result
            WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE && finder_closes(lp.0, app(|a| a.peek).0 as isize) => _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)),
            WM_DESTROY => {
                _ = KillTimer(Some(h), TIMER_EV_SAY);
                // the box's name and keys come off (out of ev()), however the popup goes, so a reused HWND
                // value doesn't inherit them
                let edit = ev(|e| e.edit);
                if !edit.0.is_null() {
                    a11y_clear(edit);
                }
                ev(|e| {
                    (e.h, e.edit, e.hot) = (HWND::default(), HWND::default(), None);
                    (e.tip, e.tip_row, e.drag) = (HWND::default(), None, None);
                    e.gen = e.gen.wrapping_add(1); // a reply still on its way finds nobody waiting
                    e.closed = Some(Instant::now());
                    e.scope_new = false;
                    (e.stale, e.pending) = (false, None);
                });
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_ends_on_the_users_next_input() {
        let (dbl, late, soon) = (500, 2000, 120);
        let fresh = 0x001C_0001isize; // a key's first press (bit 30 off)
        let repeat = fresh | (1 << 30);
        // a click in a client area, past the double-click time: the user moved on
        for b in [WM_LBUTTONDOWN, WM_RBUTTONDOWN, WM_MBUTTONDOWN, WM_XBUTTONDOWN] {
            assert!(pick_cancels(b, 0, 0, late, dbl));
            assert!(!pick_cancels(b, 0, 0, soon, dbl)); // a double-click's second press on the closed popup's row
        }
        assert!(pick_cancels(WM_LBUTTONDOWN, 0, 0, dbl as u128, dbl));
        // a fresh key: a letter, F2, an arrow, Ctrl+2's 2, Alt+D's D
        for k in [VK_A, VK_F2, VK_DOWN, VK_2, VK_RETURN] {
            assert!(pick_cancels(WM_KEYDOWN, k.0, fresh, soon, dbl));
            assert!(!pick_cancels(WM_KEYDOWN, k.0, repeat, late, dbl)); // a held key's repeat (the Enter that chose it)
        }
        assert!(pick_cancels(WM_SYSKEYDOWN, VK_D.0, fresh, late, dbl));
        // Ctrl, Shift, Alt or Win alone: not yet a command
        for k in [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN, VK_LSHIFT, VK_RCONTROL, VK_LMENU] {
            assert!(!pick_cancels(WM_KEYDOWN, k.0, fresh, late, dbl) && !pick_cancels(WM_SYSKEYDOWN, k.0, fresh, late, dbl));
        }
        // a title-bar click, the wheel, a double-click message, the mouse moving, a key let go
        for m in [WM_NCLBUTTONDOWN, WM_NCRBUTTONDOWN, WM_MOUSEWHEEL, WM_LBUTTONDBLCLK, WM_MOUSEMOVE, WM_KEYUP, WM_SYSKEYUP, WM_LBUTTONUP] {
            assert!(!pick_cancels(m, VK_A.0, fresh, late, dbl));
        }
    }

    #[test]
    fn ev_dates_match_the_shared_conversion() {
        assert_eq!(ev_date(u64::MAX), "");
        for ft in [134_129_520_000_000_000u64, 134_285_904_000_000_000] {
            assert_eq!(ev_date(ft), date_min(local_date(ft)));
        }
    }

    fn counted(s: &str) -> Vec<u8> {
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut v = (w.len() as u32).to_le_bytes().to_vec();
        for u in w.into_iter().chain([0]) {
            v.extend(u.to_le_bytes());
        }
        v
    }

    // LIST2 the way Everything sends it: header, item table, then each item's columns in bit order
    fn list2(total: u32, items: &[(u32, &str, &str)], flags: u32) -> Vec<u8> {
        let mut b = Vec::new();
        for v in [total, items.len() as u32, 0, flags, 1] {
            b.extend(v.to_le_bytes());
        }
        let mut data = Vec::new();
        let base = 20 + 8 * items.len();
        for (k, (f, name, dir)) in items.iter().enumerate() {
            b.extend(f.to_le_bytes());
            b.extend(((base + data.len()) as u32).to_le_bytes());
            data.extend(counted(name));
            data.extend(counted(dir));
            if flags & REQ_EXT != 0 {
                data.extend(counted("x"));
            }
            if flags & REQ_SIZE != 0 {
                data.extend((if *f & ITEM_FOLDER != 0 { u64::MAX } else { 1000 + k as u64 }).to_le_bytes());
            }
            if flags & REQ_CREATED != 0 {
                data.extend(7u64.to_le_bytes());
            }
            if flags & REQ_MODIFIED != 0 {
                data.extend((133_000_000_000_000_000u64 + k as u64).to_le_bytes());
            }
        }
        b.extend(data);
        b
    }

    #[test]
    fn everything_ipc() {
        let q = ev_query(0x1234, REPLY_BASE + 7, "보고서 ext:pdf", 14);
        let words: Vec<u32> = q[..28].chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        assert_eq!(words, [0x1234, REPLY_BASE + 7, 0, 0, EV_MAX, 0x53, 14]);
        assert_eq!(ev_query(1, 2, "a", 99)[24..28], 1u32.to_le_bytes()); // a bad sort code asks by name
        let text: Vec<u16> = q[28..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(text, "보고서 ext:pdf".encode_utf16().chain([0]).collect::<Vec<_>>());

        let b = list2(9, &[(ITEM_FOLDER, "Work", r"C:\Users\me"), (0, "회의록.hwp", r"D:\문서")], 3);
        let (hits, total) = ev_parse(&b).unwrap();
        assert_eq!(total, 9);
        assert_eq!(hits.len(), 2);
        assert_eq!((hits[0].name.as_str(), hits[0].dir.as_str(), hits[0].folder), ("Work", r"C:\Users\me", true));
        assert_eq!((hits[1].name.as_str(), hits[1].dir.as_str(), hits[1].folder), ("회의록.hwp", r"D:\문서", false));
        assert_eq!((hits[0].size, hits[0].modified, hits[1].size), (None, None, None));
        // with size and date modified; unknown size (-1) stays empty; extra columns are skipped over
        for flags in [REQ_ASK, REQ_ASK | REQ_EXT | REQ_CREATED] {
            let (h, _) = ev_parse(&list2(2, &[(ITEM_FOLDER, "Work", "C:"), (0, "a.pdf", r"C:\Work")], flags)).unwrap();
            assert_eq!((h[0].size, h[0].modified), (None, Some(133_000_000_000_000_000)));
            assert_eq!((h[1].name.as_str(), h[1].size, h[1].modified), ("a.pdf", Some(1001), Some(133_000_000_000_000_001)));
        }
        assert!(ev_parse(&list2(1, &[(0, "a", "C:")], REQ_ASK | 0x100)).is_none()); // a column it can't read
        // other columns, a cut-off reply, an empty one
        assert!(ev_parse(&list2(1, &[(0, "a", "C:")], 1)).is_none());
        let full = list2(2, &[(0, "a", "C:"), (0, "b", "C:")], REQ_ASK);
        assert!(ev_parse(&full[..full.len() - 3]).is_none());
        assert!(ev_parse(&b[..b.len() - 6]).is_none());
        assert!(ev_parse(&b[..10]).is_none());
        assert_eq!(ev_parse(&list2(0, &[], 3)), Some((vec![], 0)));
    }

    #[test]
    fn everything_search_and_open() {
        assert_eq!(ev_text("  ", Some(r"C:\Work")), None);
        assert_eq!(ev_text(" report ", None).as_deref(), Some("report"));
        assert_eq!(ev_text("report", Some(r"C:\Work")).as_deref(), Some(r#""C:\Work\" report"#));
        assert_eq!(ev_text("*.pdf", Some("C:\\")).as_deref(), Some(r#""C:\" *.pdf"#));
        assert_eq!(ev_text("x", Some(r"\\nas\share\a")).as_deref(), Some(r#""\\nas\share\a\" x"#));
        assert_eq!(ev_text("x", Some(THIS_PC)).as_deref(), Some("x")); // nothing to limit to

        let hit = |name: &str, dir: &str, folder| EvHit { name: name.into(), dir: dir.into(), folder, size: None, modified: None, icon: None };
        let file = hit("a.txt", r"C:\Work", false);
        assert_eq!(ev_target(&file, false), (r"C:\Work".to_string(), Some("a.txt".to_string())));
        assert_eq!(ev_target(&file, true), (r"C:\Work".to_string(), Some("a.txt".to_string()))); // Ctrl doesn't open files
        let dir = hit("Sub", r"C:\Work", true);
        assert_eq!(ev_target(&dir, false), (r"C:\Work".to_string(), Some("Sub".to_string())));
        assert_eq!(ev_target(&dir, true), (r"C:\Work\Sub".to_string(), None));
        assert_eq!(ev_target(&hit("Windows", "C:", true), false), ("C:\\".to_string(), Some("Windows".to_string())));
        assert_eq!(ev_target(&hit("D:", "", true), false), ("D:\\".to_string(), None));
        assert_eq!(ev_full(&hit("x", "D:\\", false)), r"D:\x");
        assert!(same_dir(r"c:\work\", r"C:\Work") && !same_dir(r"C:\Work2", r"C:\Work"));

        // the words marked in the names: plain ones and a wildcard's fixed parts, none of the syntax
        assert_eq!(ev_words(" Report  보고서 "), ["Report", "보고서"]);
        assert_eq!(ev_words("*.pdf a?b"), [".pdf", "a", "b"]);
        assert_eq!(ev_words(r#"ext:pdf size:>1mb !old a|b <c d> C:\Work\ "my big plan" !"x y" note"#), ["note"]);
        assert!(ev_words("").is_empty() && ev_words("*").is_empty());

        // keys stay inside the list; the view follows
        assert_eq!((ev_step(None, 0, 1), ev_step(None, 5, 1), ev_step(None, 5, -1)), (None, Some(0), Some(4)));
        assert_eq!((ev_step(Some(4), 5, 1), ev_step(Some(0), 5, -1), ev_step(Some(2), 50, 10)), (Some(4), Some(0), Some(12)));
        assert_eq!((ev_scroll(0, 3, 10), ev_scroll(0, 12, 10), ev_scroll(5, 2, 10)), (0, 3, 2));
    }

    // what a screen reader hears: the result (name, folder or size, place, folder it is in), and once an answer is in
    #[test]
    fn everything_speech() {
        let pdf = EvHit { name: "보고서.pdf".into(), dir: r"D:\문서".into(), folder: false, size: Some(1_234_567), modified: Some(1), icon: None };
        let dir = EvHit { name: "Work".into(), dir: "C:".into(), folder: true, size: None, ..pdf.clone() };
        let bare = EvHit { size: None, ..pdf.clone() };
        let drive = EvHit { name: "D:".into(), dir: String::new(), folder: true, size: None, ..pdf.clone() };
        for (hit, k, n, total, ko, want) in [
            (&pdf, 1, 120, 120, false, r"보고서.pdf, 1.2 MB, 1/120, D:\문서"),
            (&pdf, 1, 120, 120, true, r"보고서.pdf, 1.2 MB, 1/120, D:\문서"),
            (&pdf, 3, 200, 5000, false, r"보고서.pdf, 1.2 MB, 3/200 of 5,000, D:\문서"),
            (&pdf, 3, 200, 5000, true, r"보고서.pdf, 1.2 MB, 전체 5,000개 중 3/200, D:\문서"),
            (&dir, 2, 2, 2, false, r"Work, folder, 2/2, C:\"),
            (&dir, 2, 2, 2, true, r"Work, 폴더, 2/2, C:\"),
            (&bare, 1, 1, 1, false, r"보고서.pdf, 1/1, D:\문서"),
            (&bare, 1, 1, 1, true, r"보고서.pdf, 1/1, D:\문서"),
            (&drive, 1, 1, 0, true, "D:, 폴더, 1/1"),
        ] {
            assert_eq!(ev_speech(hit, k, n, total, ko), want);
        }
        let hits = [pdf.clone(), dir.clone()];
        assert_eq!(ev_found_speech(false, true, &hits, 2, Some(1), true).as_deref(), Some(r"결과 2개 · Work, 폴더, 2/2, C:\"));
        assert_eq!(ev_found_speech(false, true, &hits, 2, None, false).as_deref(), Some(r"2 results · 보고서.pdf, 1.2 MB, 1/2, D:\문서"));
        assert_eq!(ev_found_speech(false, true, &hits[..1], 1, Some(0), false).as_deref(), Some(r"1 result · 보고서.pdf, 1.2 MB, 1/1, D:\문서"));
        assert_eq!(ev_found_speech(false, true, &hits, 5000, Some(9), true).as_deref(), Some(r"결과 5,000개 · 보고서.pdf, 1.2 MB, 전체 5,000개 중 1/2, D:\문서"));
        assert_eq!(ev_found_speech(false, true, &[], 0, None, true).as_deref(), Some("결과 없음"));
        assert_eq!(ev_found_speech(false, true, &[], 0, None, false).as_deref(), Some("No results"));
        assert_eq!(ev_found_speech(true, true, &hits, 2, Some(0), false).as_deref(), Some("Everything did not answer"));
        assert_eq!(ev_found_speech(true, false, &[], 0, None, true).as_deref(), Some("Everything 응답 없음"));
        assert_eq!(ev_found_speech(false, false, &[], 0, None, true), None); // nothing typed: nothing to say
        assert_eq!((ev_scope_speech(true, false), ev_scope_speech(false, true)), ("Only under this folder: on", "이 폴더 아래에서만: 끔"));
    }

    #[test]
    fn everything_popup_layout() {
        let g = ev_geo(16, 96, EV_ROWS, ev_width(4000, 96));
        assert_eq!((ev_width(4000, 96), ev_width(628, 96), ev_width(200, 96), ev_width(4000, 192)), (860, 628, 420, 1720));
        // on a small screen the columns get narrower but stay in order, the date still fits
        let n = ev_geo(16, 96, 3, 628);
        assert!(n.w == 628 && n.head.windows(2).all(|p| p[0].right == p[1].left && p[0].left < p[0].right) && n.head[3].right <= n.list.right);
        assert!(n.head[3].right - n.head[3].left >= 126 && n.head[2].right - n.head[2].left >= 80);
        assert_eq!(g.rows.len(), EV_ROWS);
        // a short screen gets fewer rows, never under 3
        assert_eq!((ev_rows_fit(2000, 16, 96), ev_rows_fit(g.h, 16, 96), ev_rows_fit(g.h - 80, 16, 96), ev_rows_fit(50, 16, 96)), (16, 16, 12, 3));
        assert!(g.edit.left >= g.glass.right && g.edit.right <= g.field.right && g.edit.bottom <= g.field.bottom);
        assert!(g.scope.bottom <= g.list.top && g.count.left >= g.scope.right && g.list.bottom < g.h);
        assert_eq!(ev_hit(&g, g.check.left + 2, g.check.top + 2), Some(EvSpot::Scope));
        assert_eq!(ev_hit(&g, g.rows[3].left + 40, g.rows[3].top + 2), Some(EvSpot::Row(3)));
        assert_eq!(ev_hit(&g, g.field.left + 40, g.field.top + 4), None);
        // the column titles sit between the toggle line and the rows, side by side, as wide as the list
        assert!(g.head[0].top >= g.scope.bottom && g.head[0].bottom <= g.list.top);
        assert!(g.head.windows(2).all(|p| p[0].right == p[1].left && p[0].left < p[0].right) && g.head[3].right <= g.list.right);
        for c in 0..4 {
            assert_eq!(ev_hit(&g, g.head[c].left + 4, g.head[c].top + 4), Some(EvSpot::Head(c)));
        }
        // sorting: name A→Z at first; a new column starts A→Z (name, path) or biggest/newest first (size, date);
        // the same column again turns around; codes from the ini are checked
        assert_eq!(Session::default().ev_sort, 1);
        assert_eq!([0, 1, 2, 3].map(|c| ev_sort_click(1, c)), [2, 3, 6, 14]);
        assert_eq!((ev_sort_click(14, 3), ev_sort_click(13, 3), ev_sort_click(6, 2), ev_sort_click(14, 0)), (13, 14, 5, 1));
        assert_eq!((ev_sort_col(14), ev_sort_col(3), ev_sort_col(0), ev_sort_col(9)), ((3, true), (1, false), (0, false), (0, false)));
        assert_eq!([0, 2, 5, 7, 13, 15].map(ev_sort_ok), [1, 2, 5, 1, 13, 1]);
        assert_eq!(Session::parse("ev_sort=14\n").ev_sort, 14);
        // column borders: defaults match the plain layout; dragged ones are kept as parts of the width, every column
        // at least 40 px; bad ini values mean the defaults
        let d = ev_borders(842, 96, None);
        assert_eq!(ev_geo(16, 96, 1, 860).head[1].left, 6 + d[0]);
        let dragged = ev_drag_cols(d, 0, 500, 842, 96);
        assert_eq!(ev_borders(842, 96, Some(dragged)), [500, d[1], d[2]]);
        assert_eq!(ev_drag_cols(d, 0, 9999, 842, 96)[0], (d[1] - 40) as f64 / 842.0); // stops before the next border
        assert_eq!(ev_drag_cols(d, 2, 9999, 842, 96)[2], (842 - 40) as f64 / 842.0);
        assert_eq!(ev_drag_cols(d, 0, -50, 842, 96)[0], 40.0 / 842.0);
        let b = ev_borders(616, 96, Some([0.5, 0.6, 0.98]));
        assert!(b[0] >= 40 && b[1] - b[0] >= 40 && b[2] - b[1] >= 40 && 616 - b[2] >= 40);
        let g2 = ev_geo_cols(16, 96, 1, 860, Some(dragged));
        assert_eq!(ev_border_at(&g2, g2.head[1].left + 3, g2.head[1].top + 5, 96), Some(0));
        assert_eq!(ev_border_at(&g2, g2.head[3].left - 4, g2.head[3].bottom - 1, 96), Some(2));
        assert_eq!(ev_border_at(&g2, g2.head[1].left + 20, g2.head[1].top + 5, 96), None);
        assert_eq!(ev_border_at(&g2, g2.head[1].left, g2.rows[0].top + 5, 96), None); // only in the title row
        assert_eq!(ev_cols_parse("0.42, 0.7,0.84"), Some([0.42, 0.7, 0.84]));
        for bad in ["", "0.5,0.4,0.8", "0.1,0.2", "0,0.5,0.8", "0.1,0.5,1", "a,b,c", "0.1,0.2,0.3,0.4", "NaN,0.5,0.8"] {
            assert_eq!(ev_cols_parse(bad), None, "{bad}");
        }
        let s2 = Session { ev_cols: Some([0.3, 0.65, 0.8]), ..Session::default() };
        assert_eq!(Session::parse(&s2.to_ini()).ev_cols, Some([0.3, 0.65, 0.8]));
        assert!(!Session::default().to_ini().contains("ev_cols"));
        // the tooltip: whole name, folder, size with exact bytes, date
        let mut t = EvHit { name: "아주 긴 보고서 이름.pdf".into(), dir: r"D:\문서".into(), folder: false, size: Some(1_234_567), modified: None, icon: None };
        assert_eq!(ev_tip_text(&t, "2026-11-03 09:00"), "아주 긴 보고서 이름.pdf\nD:\\문서\n1.2 MB (1,234,567 B)  ·  2026-11-03 09:00");
        t.size = Some(10);
        assert_eq!(ev_tip_text(&t, ""), "아주 긴 보고서 이름.pdf\nD:\\문서\n10 B");
        t.size = None;
        assert_eq!(ev_tip_text(&EvHit { dir: "C:".into(), ..t }, ""), "아주 긴 보고서 이름.pdf\nC:\\");
        assert_eq!(Session::parse("ev_sort=9\n").ev_sort, 1);
        assert_eq!(Session::parse(&Session { ev_sort: 6, ..Session::default() }.to_ini()).ev_sort, 6);
        let mut s = Session::parse("ev_here=1\n");
        assert!(s.ev_here && !Session::default().ev_here);
        s.ev_here = false;
        assert!(!Session::parse(&s.to_ini()).ev_here);
        assert!(Session::parse(&Session { ev_here: true, ..Session::default() }.to_ini()).ev_here);
    }

    #[test]
    fn ev_enter_waits_for_the_typed_texts_answer() {
        use EvEnter::*;
        // typed within the 90 ms pause: the list is the old text's, even with a row chosen in it
        assert_eq!(ev_enter_plan(true, false, false, true), Defer);
        // reopened: the kept text is set again (stale) while nothing is listed yet
        assert_eq!(ev_enter_plan(true, false, false, false), Defer);
        // asked, answer not in yet
        assert_eq!(ev_enter_plan(false, true, false, false), Defer);
        // answered: the chosen row (↑/↓ or the first) opens
        assert_eq!(ev_enter_plan(false, false, false, true), Open);
        // answered with nothing, or Everything didn't take it
        assert_eq!(ev_enter_plan(false, false, false, false), Beep);
        assert_eq!(ev_enter_plan(false, false, true, false), Beep);
        // popup timers don't share a number with each other or the main window's TIMER_EV_SELECT
        let ids = [TIMER_EV_QUERY, TIMER_EV_SELECT, TIMER_EV_SAY, TIMER_EV_OPEN];
        assert!(ids.iter().enumerate().all(|(i, a)| ids[i + 1..].iter().all(|b| a != b)));
    }
}
