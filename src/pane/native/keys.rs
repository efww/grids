//! Keyboard movement and type-to-find for the drawn list.
//!
//! A step is arithmetic on the current view: flat rows, an icon grid, or a
//! grouped flow. Collapsed groups are not stops. A header is not a stop either;
//! moving past the last item of a group lands on the first item of the next
//! open group. Page Up and Page Down land on the fully visible edge first and
//! scroll one page only when focus is already there. A partial row is not part
//! of that page. The window applies one selection change and one scroll for a
//! whole burst of repeats, then paints once.
//!
//! Type-to-find matches the start of a name. The prefix lasts one second, the
//! list-view window: a 1046 ms gap already reset comctl32 while
//! `GetDoubleClickTime` was 690, so this is not twice the double-click time.
//! The same letter typed again inside that window stays in the prefix and moves
//! to the next name that starts with that letter. A different letter searches
//! for the whole prefix, repeats included. Esc clears a pending prefix. No match
//! keeps the prefix and leaves the focus where it was.

use super::group::{Flow, Place};
use super::select::Selection;

/// How far one key moves. `times` is the burst: the key that is being handled
/// plus repeats already waiting on this window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

/// What the key does to the selection. Ctrl leaves the set alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mods {
    Plain,
    Shift,
    Ctrl,
    CtrlShift,
}

impl Mods {
    pub(crate) fn from_keys(ctrl: bool, shift: bool) -> Self {
        match (ctrl, shift) {
            (true, true) => Mods::CtrlShift,
            (true, false) => Mods::Ctrl,
            (false, true) => Mods::Shift,
            (false, false) => Mods::Plain,
        }
    }
}

/// Geometry the step needs. `page_rows` is fully visible rows: visual rows in
/// flat details, grid rows in icons. A partial bottom row is not included. `top` is
/// the first visible item, or the first visible visual row when details are grouped.
/// Grouped details paging uses `body_h` and `row_h` when both are positive.
/// Zero keeps counting `page_rows` as uniform visual rows.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Geom {
    pub count: usize,
    pub columns: usize,
    pub page_rows: usize,
    pub icon: bool,
    pub grouped: bool,
    pub top: usize,
    /// Body height under the column header, in pixels.
    pub body_h: i32,
    /// Details item-row height. Group headers scale from this.
    pub row_h: i32,
}

/// `true` when this keydown is list navigation. F2, copy, cut, paste, and
/// delete return false here; the list's key dispatch handles them when that
/// gesture is handled on this list. Other app chords stay with the shortcut table.
/// Alt+Enter is not eaten here. `props::wants_properties` decides it, so a
/// rename edit, a drag, or a live type-to-find prefix can still refuse it.
pub(crate) fn eat_keydown(vk: u16, ctrl: bool, alt: bool, shift: bool, icon: bool, banding: bool) -> bool {
    if alt {
        return false;
    }
    if !ctrl && !shift && vk == VK_BACK {
        return true;
    }
    if !ctrl && !shift && vk == VK_ESCAPE {
        return banding;
    }
    if ctrl && !shift && vk == VK_SPACE {
        return true;
    }
    if ctrl && !shift && vk == VK_A {
        return true;
    }
    if !ctrl && vk == VK_RETURN {
        return true;
    }
    // Apps and Shift+F10 open this list's menu. Plain F10 stays with the window.
    if !ctrl && vk == VK_APPS {
        return true;
    }
    if !ctrl && shift && vk == VK_F10 {
        return true;
    }
    match vk {
        VK_UP | VK_DOWN | VK_HOME | VK_END => true,
        VK_PRIOR | VK_NEXT => !ctrl,
        VK_LEFT | VK_RIGHT => !(ctrl && !icon),
        _ => false,
    }
}

const VK_BACK: u16 = 0x08;
const VK_RETURN: u16 = 0x0D;
const VK_ESCAPE: u16 = 0x1B;
const VK_SPACE: u16 = 0x20;
const VK_PRIOR: u16 = 0x21;
const VK_NEXT: u16 = 0x22;
const VK_END: u16 = 0x23;
const VK_HOME: u16 = 0x24;
const VK_LEFT: u16 = 0x25;
const VK_UP: u16 = 0x26;
const VK_RIGHT: u16 = 0x27;
const VK_DOWN: u16 = 0x28;
const VK_A: u16 = 0x41;
const VK_F10: u16 = 0x79;
const VK_APPS: u16 = 0x5D;

/// Next focus. `flow` is required when `geom.grouped` is set.
pub(crate) fn step_to(flow: Option<&Flow>, focus: usize, geom: Geom, step: Step, times: u32) -> usize {
    let count = geom.count;
    if count == 0 {
        return 0;
    }
    let focus = focus.min(count - 1);
    let times = times.max(1);
    if geom.grouped {
        let Some(flow) = flow else { return focus };
        return grouped_step(flow, focus, geom, step, times);
    }
    flat_step(focus, count, geom, step, times)
}

fn flat_step(focus: usize, count: usize, geom: Geom, step: Step, times: u32) -> usize {
    let times = times.max(1);
    if !geom.icon {
        let mv = match step {
            Step::Left | Step::Right => return focus,
            Step::Up => super::layout::Move::Up,
            Step::Down => super::layout::Move::Down,
            Step::PageUp => super::layout::Move::PageUp,
            Step::PageDown => super::layout::Move::PageDown,
            Step::Home => super::layout::Move::Home,
            Step::End => super::layout::Move::End,
        };
        let mut cur = super::layout::Cursor { focus, top: geom.top };
        for _ in 0..times {
            cur = super::layout::move_cursor(cur, count, geom.page_rows.max(1), mv);
        }
        return cur.focus;
    }
    let gstep = match step {
        Step::Left => super::grid::Step::Left,
        Step::Right => super::grid::Step::Right,
        Step::Up => super::grid::Step::Up,
        Step::Down => super::grid::Step::Down,
        Step::PageUp => super::grid::Step::PageUp,
        Step::PageDown => super::grid::Step::PageDown,
        Step::Home => super::grid::Step::Home,
        Step::End => super::grid::Step::End,
    };
    let columns = geom.columns.max(1);
    let page = geom.page_rows.max(1);
    let mut focus = focus;
    let mut top = geom.top;
    let paging = matches!(gstep, super::grid::Step::PageUp | super::grid::Step::PageDown);
    for _ in 0..times {
        focus = super::grid::move_item(focus, top, count, columns, page, gstep);
        if paging {
            top = super::grid::reveal_top(focus, top, count, columns, page);
        }
    }
    focus
}

fn grouped_step(flow: &Flow, focus: usize, geom: Geom, step: Step, times: u32) -> usize {
    if flow.bands.is_empty() {
        return flat_step(focus, geom.count, geom, step, times);
    }
    match step {
        Step::Home => first_item(flow).unwrap_or(focus),
        Step::End => last_item(flow).unwrap_or(focus),
        Step::Left => {
            if geom.icon {
                backward_items(flow, focus, times)
            } else {
                focus
            }
        }
        Step::Right => {
            if geom.icon {
                forward_items(flow, focus, times)
            } else {
                focus
            }
        }
        Step::Up => {
            if geom.icon {
                icon_rows(flow, focus, -i64::from(times))
            } else {
                backward_items(flow, focus, times)
            }
        }
        Step::Down => {
            if geom.icon {
                icon_rows(flow, focus, i64::from(times))
            } else {
                forward_items(flow, focus, times)
            }
        }
        Step::PageUp | Step::PageDown => {
            if geom.icon {
                // Grouped icons keep a row delta. The embedded grouped-icon page was not
                // measured as a flat visible-edge move; headers between bands break that rule.
                let page = geom.page_rows.max(1) as i64 * i64::from(times);
                let delta = if step == Step::PageUp { -page } else { page };
                icon_rows(flow, focus, delta)
            } else {
                let len = flow.detail_len();
                if len == 0 {
                    return focus;
                }
                let mut focus = snap_open(flow, focus);
                let mut top = geom.top.min(len - 1);
                let down = step == Step::PageDown;
                let px = geom.row_h > 0 && geom.body_h > 0;
                let gh = if px { flow.detail_group_h(geom.row_h) } else { 0 };
                for _ in 0..times.max(1) {
                    focus = grouped_page(flow, focus, top, geom.page_rows.max(1), geom.body_h, geom.row_h, down);
                    let vis = flow.detail_row_of_item(focus).unwrap_or(0);
                    top = if px {
                        flow.detail_reveal(vis, top, geom.body_h, geom.row_h, gh)
                    } else {
                        super::layout::reveal(vis, top, geom.page_rows.max(1), len)
                    };
                }
                focus
            }
        }
    }
}

fn locate(flow: &Flow, item: usize) -> Option<usize> {
    flow.bands.iter().position(|band| {
        let start = band.item_start as usize;
        let end = start + band.item_len as usize;
        item >= start && item < end
    })
}

fn next_open(flow: &Flow, band: usize, dir: i32) -> Option<usize> {
    let mut index = band as i32;
    loop {
        index += dir;
        if index < 0 || index as usize >= flow.bands.len() {
            return None;
        }
        let band = &flow.bands[index as usize];
        if !band.collapsed && band.item_len > 0 {
            return Some(index as usize);
        }
    }
}

fn first_item(flow: &Flow) -> Option<usize> {
    flow.bands.iter().find(|band| !band.collapsed && band.item_len > 0).map(|band| band.item_start as usize)
}

fn last_item(flow: &Flow) -> Option<usize> {
    flow.bands.iter().rev().find(|band| !band.collapsed && band.item_len > 0).map(|band| band.item_start as usize + band.item_len as usize - 1)
}

/// Snap a focus that sits in a collapsed band onto the nearest open item.
fn snap_open(flow: &Flow, focus: usize) -> usize {
    let Some(band) = locate(flow, focus) else { return focus };
    if !flow.bands[band].collapsed && flow.bands[band].item_len > 0 {
        return focus;
    }
    if let Some(next) = next_open(flow, band, 1) {
        return flow.bands[next].item_start as usize;
    }
    if let Some(prev) = next_open(flow, band, -1) {
        let band = &flow.bands[prev];
        return band.item_start as usize + band.item_len as usize - 1;
    }
    focus
}

fn forward_items(flow: &Flow, focus: usize, mut steps: u32) -> usize {
    let mut index = snap_open(flow, focus);
    let Some(mut band_i) = locate(flow, index) else { return index };
    while steps > 0 {
        let band = &flow.bands[band_i];
        let start = band.item_start as usize;
        let len = band.item_len as usize;
        if len == 0 {
            return index;
        }
        let off = index.saturating_sub(start).min(len - 1);
        let after = len - off - 1;
        if (steps as usize) <= after {
            return index + steps as usize;
        }
        steps -= after as u32 + 1;
        match next_open(flow, band_i, 1) {
            Some(next) => {
                band_i = next;
                index = flow.bands[next].item_start as usize;
                if steps == 0 {
                    return index;
                }
            }
            None => return start + len - 1,
        }
    }
    index
}

fn backward_items(flow: &Flow, focus: usize, mut steps: u32) -> usize {
    let mut index = snap_open(flow, focus);
    let Some(mut band_i) = locate(flow, index) else { return index };
    while steps > 0 {
        let band = &flow.bands[band_i];
        let start = band.item_start as usize;
        let len = band.item_len as usize;
        if len == 0 {
            return index;
        }
        let off = index.saturating_sub(start).min(len - 1);
        if (steps as usize) <= off {
            return index - steps as usize;
        }
        steps -= off as u32 + 1;
        match next_open(flow, band_i, -1) {
            Some(prev) => {
                band_i = prev;
                let prev = &flow.bands[prev];
                index = prev.item_start as usize + prev.item_len as usize - 1;
                if steps == 0 {
                    return index;
                }
            }
            None => return start,
        }
    }
    index
}

fn icon_rows(flow: &Flow, focus: usize, mut delta: i64) -> usize {
    let mut index = snap_open(flow, focus);
    let Some(mut band_i) = locate(flow, index) else { return index };
    let cols = flow.columns.max(1);
    while delta != 0 {
        let band = &flow.bands[band_i];
        let start = band.item_start as usize;
        let len = band.item_len as usize;
        if len == 0 {
            return index;
        }
        let off = index.saturating_sub(start).min(len - 1);
        let col = off % cols;
        let row = off / cols;
        let rows = len.div_ceil(cols);
        if delta > 0 {
            let room = rows - row - 1;
            if delta as usize <= room {
                return place_cell(start, len, cols, row + delta as usize, col);
            }
            delta -= room as i64 + 1;
            match next_open(flow, band_i, 1) {
                Some(next) => {
                    band_i = next;
                    let next_band = &flow.bands[next];
                    index = place_cell(next_band.item_start as usize, next_band.item_len as usize, cols, 0, col);
                    if delta == 0 {
                        return index;
                    }
                }
                None => return place_cell(start, len, cols, rows - 1, col),
            }
        } else {
            let room = row;
            let up = (-delta) as usize;
            if up <= room {
                return place_cell(start, len, cols, row - up, col);
            }
            delta += room as i64 + 1;
            match next_open(flow, band_i, -1) {
                Some(prev) => {
                    band_i = prev;
                    let prev_band = &flow.bands[prev];
                    let prev_len = prev_band.item_len as usize;
                    let prev_rows = prev_len.div_ceil(cols).max(1);
                    index = place_cell(prev_band.item_start as usize, prev_len, cols, prev_rows - 1, col);
                    if delta == 0 {
                        return index;
                    }
                }
                None => return place_cell(start, len, cols, 0, col),
            }
        }
    }
    index
}

fn place_cell(start: usize, len: usize, cols: usize, row: usize, col: usize) -> usize {
    if len == 0 {
        return start;
    }
    let cols = cols.max(1);
    let rows = len.div_ceil(cols);
    let row = row.min(rows - 1);
    let row_start = row * cols;
    let row_len = (len - row_start).min(cols).max(1);
    start + row_start + col.min(row_len - 1)
}

/// Last visual whose bottom is at or before the body bottom (`top` pixel + `body_h`).
/// The first row stands in when it is taller than the body, so a page still has an edge.
fn last_full_visual(flow: &Flow, top: usize, body_h: i32, row_h: i32, gh: i32) -> usize {
    let len = flow.detail_len();
    if len == 0 {
        return 0;
    }
    let top = top.min(len - 1);
    let base = flow.detail_px_top(top, row_h, gh);
    let mut last = None;
    let mut visual = top;
    while visual < len {
        let bottom = flow.detail_px_top(visual, row_h, gh).saturating_add(flow.detail_px_h(visual, row_h, gh));
        if bottom - base <= body_h {
            last = Some(visual);
            visual += 1;
        } else {
            break;
        }
    }
    last.unwrap_or(top)
}

/// Grouped details page, in visual rows. Headers are not stops. The landing item is the
/// last fully visible item for Page Down, and the first for Page Up.
/// Positive `body_h` and `row_h` measure that page in pixels. Otherwise `full` is a
/// count of uniform visual rows.
fn grouped_page(flow: &Flow, focus: usize, top: usize, full: usize, body_h: i32, row_h: i32, down: bool) -> usize {
    let len = flow.detail_len();
    if len == 0 {
        return focus;
    }
    let focus = snap_open(flow, focus);
    let focus_vis = flow.detail_row_of_item(focus).unwrap_or(0).min(len - 1);
    let top = top.min(len - 1);
    let px = row_h > 0 && body_h > 0;
    let gh = if px { flow.detail_group_h(row_h) } else { 0 };
    let full = if px { flow.detail_full_rows(top, body_h, row_h, gh) } else { full.max(1) };
    let max_top = if px { flow.detail_max_top(body_h, row_h, gh) } else { len.saturating_sub(full) };
    let edge = if px { last_full_visual(flow, top, body_h, row_h, gh) } else { top.saturating_add(full - 1).min(len - 1) };
    let span = full.saturating_sub(1).max(1);
    if down {
        let Some(edge_item) = item_on_or_before(flow, edge) else { return focus };
        let edge_vis = flow.detail_row_of_item(edge_item).unwrap_or(0);
        if focus_vis < edge_vis {
            return edge_item;
        }
        if top >= max_top {
            return item_on_or_before(flow, len - 1).unwrap_or(focus);
        }
        let new_top = top.saturating_add(span).min(max_top);
        let dest = if px { last_full_visual(flow, new_top, body_h, row_h, gh) } else { new_top.saturating_add(full - 1).min(len - 1) };
        item_on_or_before(flow, dest).unwrap_or(focus)
    } else {
        let Some(first_item) = item_on_or_after(flow, top) else { return focus };
        let first_vis = flow.detail_row_of_item(first_item).unwrap_or(0);
        if focus_vis > first_vis {
            return first_item;
        }
        if top == 0 {
            return first_item;
        }
        let new_top = top.saturating_sub(span);
        item_on_or_after(flow, new_top).unwrap_or(focus)
    }
}

fn item_on_or_before(flow: &Flow, visual: usize) -> Option<usize> {
    let len = flow.detail_len();
    if len == 0 {
        return None;
    }
    let mut visual = visual.min(len - 1);
    loop {
        if let Place::Item(index) = flow.place_details(visual) {
            return Some(index);
        }
        if visual == 0 {
            return None;
        }
        visual -= 1;
    }
}

fn item_on_or_after(flow: &Flow, visual: usize) -> Option<usize> {
    let len = flow.detail_len();
    if len == 0 {
        return None;
    }
    for visual in visual.min(len - 1)..len {
        if let Place::Item(index) = flow.place_details(visual) {
            return Some(index);
        }
    }
    item_on_or_before(flow, len - 1)
}

/// Plain replaces the set and moves the anchor. Shift extends from the anchor.
/// Ctrl does not touch the set.
pub(crate) fn apply_selection(sel: &mut Selection, len: usize, order: &[u32], id: u32, mods: Mods) {
    match mods {
        Mods::Plain => sel.click_one(len, id),
        Mods::Ctrl => {}
        Mods::Shift => sel.shift_range(len, order, id, false),
        Mods::CtrlShift => sel.shift_range(len, order, id, true),
    }
}

/// Prefix search. `now_ms` is supplied by the caller so a test can move the clock.
#[derive(Clone, Debug, Default)]
pub(crate) struct Finder {
    prefix: String,
    last_ms: u64,
}

impl Finder {
    /// True while a typed prefix is still inside the one-second window.
    /// Esc clears that prefix, so the same key does not also clear a cut.
    pub(crate) fn pending(&self, now_ms: u64) -> bool {
        !self.prefix.is_empty() && now_ms.saturating_sub(self.last_ms) <= RESET_MS
    }

    pub(crate) fn text(&self) -> &str {
        &self.prefix
    }

    /// Drop the prefix. The next character starts a new search.
    pub(crate) fn clear(&mut self) {
        self.prefix.clear();
        self.last_ms = 0;
    }
}

/// List-view incremental search resets one second after the last character.
/// Not `GetDoubleClickTime() * 2`: with a 690 ms double-click time, a gap of
/// 1046 ms already started a new search.
pub(crate) const RESET_MS: u64 = 1000;

/// What one typed string did. `Skip` did not touch the prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Seek {
    Skip,
    Miss,
    Hit(usize),
}

pub(crate) fn seek<'a>(finder: &mut Finder, count: usize, focus: usize, typed: &str, now_ms: u64, mut name_at: impl FnMut(usize) -> Option<&'a [u16]>) -> Seek {
    if typed.is_empty() || count == 0 || typed.chars().all(|ch| ch.is_control()) {
        return Seek::Skip;
    }
    if finder.last_ms != 0 && now_ms.saturating_sub(finder.last_ms) > RESET_MS {
        finder.prefix.clear();
    }
    finder.last_ms = now_ms;
    finder.prefix.push_str(typed);
    let units: Vec<u16> = finder.prefix.encode_utf16().collect();
    if units.is_empty() {
        return Seek::Skip;
    }
    let focus = focus.min(count - 1);
    // "aa" still cycles on "a" when nothing is asked to prefer an "aa…" name.
    // The repeats stay in the prefix, so the next different letter searches "aap".
    let repeated = repeated_letter(&finder.prefix);
    let needle = if repeated { first_char_units(&finder.prefix) } else { units };
    let inclusive = !repeated && finder.prefix.chars().count() != typed.chars().count();
    match find_prefix(count, focus, &needle, inclusive, &mut name_at) {
        Some(index) => Seek::Hit(index),
        None => Seek::Miss,
    }
}

/// Plain Esc clears a live prefix. Rename, drag, the filter edit, and a rubber
/// band already own that key.
pub(crate) fn esc_owns_prefix(pending: bool, rename: bool, drag: bool, filter: bool, band: bool) -> bool {
    pending && !(rename || drag || filter || band)
}

/// Ctrl and Alt are shortcuts. Shift is not: it only chooses the character.
/// Rename, the filter edit, a drag, and a rubber band also own the keys.
pub(crate) fn typeahead_blocked(ctrl: bool, alt: bool, rename: bool, filter: bool, drag: bool, band: bool) -> bool {
    ctrl || alt || rename || filter || drag || band
}

fn repeated_letter(prefix: &str) -> bool {
    let mut chars = prefix.chars();
    let Some(first) = chars.next() else { return false };
    let mut more = false;
    for ch in chars {
        more = true;
        if !chars_eq_ci(first, ch) {
            return false;
        }
    }
    more
}

fn first_char_units(prefix: &str) -> Vec<u16> {
    let Some(ch) = prefix.chars().next() else { return Vec::new() };
    let mut buf = [0u16; 2];
    let n = ch.encode_utf16(&mut buf).len();
    buf[..n].to_vec()
}

fn chars_eq_ci(a: char, b: char) -> bool {
    let mut left = [0u16; 2];
    let mut right = [0u16; 2];
    let ln = a.encode_utf16(&mut left).len();
    let rn = b.encode_utf16(&mut right).len();
    units_eq_ci(&left[..ln], &right[..rn])
}

fn find_prefix<'a>(count: usize, focus: usize, prefix: &[u16], inclusive: bool, name_at: &mut impl FnMut(usize) -> Option<&'a [u16]>) -> Option<usize> {
    let begin = if inclusive { 0 } else { 1 };
    for step in begin..count {
        let index = (focus + step) % count;
        if name_at(index).is_some_and(|name| starts_with_ci(name, prefix)) {
            return Some(index);
        }
    }
    if !inclusive && name_at(focus).is_some_and(|name| starts_with_ci(name, prefix)) {
        return Some(focus);
    }
    None
}

fn starts_with_ci(name: &[u16], prefix: &[u16]) -> bool {
    if prefix.is_empty() || name.len() < prefix.len() {
        return false;
    }
    units_eq_ci(&name[..prefix.len()], prefix)
}

/// `CompareStringOrdinal` ignore-case. List-view folds ASCII, Latin-1, Cyrillic,
/// and full-width letters. It does not fold hiragana into katakana, and it does
/// not treat full-width and half-width as the same letter.
fn units_eq_ci(left: &[u16], right: &[u16]) -> bool {
    if left.is_empty() || right.is_empty() || left.len() != right.len() {
        return false;
    }
    unsafe { windows::Win32::Globalization::CompareStringOrdinal(left, right, true) == windows::Win32::Globalization::CSTR_EQUAL }
}

/// Milliseconds since the first call in this process. Tests do not use this;
/// they pass a clock into [`seek`].
pub(crate) fn monotonic_ms() -> u64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::group::{collapse_token, layout, Band, GroupDir, GroupKey, GroupSpec};
    use std::collections::HashSet;
    use std::time::Instant;

    fn flat(count: usize, columns: usize, page_rows: usize) -> Geom {
        flat_at(count, columns, page_rows, 0)
    }

    fn flat_at(count: usize, columns: usize, page_rows: usize, top: usize) -> Geom {
        Geom { count, columns, page_rows, icon: columns > 1, grouped: false, top, body_h: 0, row_h: 0 }
    }

    fn names_of(names: &[&str]) -> Vec<Vec<u16>> {
        names.iter().map(|name| name.encode_utf16().collect()).collect()
    }

    fn sample(collapse_b: bool, columns: usize) -> Flow {
        let bands = vec![
            Band { id: "a".into(), name: "A".into(), count: 3, item_start: 0, item_len: 3, collapsed: false, rank: 0 },
            Band { id: "b".into(), name: "B".into(), count: 2, item_start: 3, item_len: 2, collapsed: false, rank: 1 },
            Band { id: "c".into(), name: "C".into(), count: 4, item_start: 5, item_len: 4, collapsed: false, rank: 2 },
        ];
        let spec = GroupSpec { key: GroupKey::Name, dir: GroupDir::Asc };
        let mut collapsed = HashSet::new();
        if collapse_b {
            collapsed.insert(collapse_token(GroupKey::Name, "b"));
        }
        layout(spec, bands, &collapsed, columns, 100, 40, 28)
    }

    #[test]
    fn details_moves_by_row_page_and_ends() {
        let geom = flat(10, 1, 4);
        assert_eq!(step_to(None, 0, geom, Step::Down, 1), 1);
        assert_eq!(step_to(None, 9, geom, Step::Down, 1), 9);
        assert_eq!(step_to(None, 3, geom, Step::Up, 1), 2);
        assert_eq!(step_to(None, 0, geom, Step::Up, 1), 0);
        assert_eq!(step_to(None, 1, geom, Step::PageDown, 1), 3, "mid page goes to the last fully visible row");
        assert_eq!(step_to(None, 3, flat_at(10, 1, 4, 0), Step::PageDown, 1), 6, "the edge scrolls with one row of overlap");
        assert_eq!(step_to(None, 1, flat_at(30, 1, 4, 0), Step::PageDown, 3), 9, "a burst keeps the page top");
        assert_eq!(step_to(None, 7, flat_at(10, 1, 4, 4), Step::PageUp, 1), 4);
        assert_eq!(step_to(None, 4, flat_at(10, 1, 4, 4), Step::PageUp, 1), 1);
        assert_eq!(step_to(None, 0, flat_at(0, 1, 4, 0), Step::PageDown, 1), 0);
        assert_eq!(step_to(None, 0, flat_at(0, 1, 4, 0), Step::PageUp, 1), 0);
        assert_eq!(step_to(None, 4, geom, Step::Home, 1), 0);
        assert_eq!(step_to(None, 4, geom, Step::End, 1), 9);
        assert_eq!(step_to(None, 0, geom, Step::Down, 7), 7);
    }

    #[test]
    fn icon_grid_wraps_columns_and_lands_on_the_partial_row() {
        let geom = flat(10, 4, 2);
        assert_eq!(step_to(None, 3, geom, Step::Right, 1), 4, "end of a row");
        assert_eq!(step_to(None, 9, geom, Step::Right, 1), 9);
        assert_eq!(step_to(None, 4, geom, Step::Left, 1), 3);
        assert_eq!(step_to(None, 0, geom, Step::Left, 1), 0);
        assert_eq!(step_to(None, 2, geom, Step::Down, 1), 6);
        assert_eq!(step_to(None, 6, geom, Step::Down, 1), 9, "column past the partial row");
        assert_eq!(step_to(None, 7, geom, Step::Down, 1), 9);
        assert_eq!(step_to(None, 9, geom, Step::Up, 1), 5);
        assert_eq!(step_to(None, 8, geom, Step::Up, 1), 4);
        assert_eq!(step_to(None, 0, geom, Step::PageDown, 1), 4, "same column on the last fully visible row");
        assert_eq!(step_to(None, 5, flat_at(10, 4, 2, 0), Step::PageDown, 1), 9, "next page clamps the short row");
        assert_eq!(step_to(None, 8, geom, Step::Home, 3), 0);
        assert_eq!(step_to(None, 1, geom, Step::End, 3), 9);
    }

    #[test]
    fn groups_cross_headers_and_skip_a_collapsed_band() {
        let open = sample(false, 1);
        let geom = Geom { count: 9, columns: 1, page_rows: 4, icon: false, grouped: true, top: 0, body_h: 0, row_h: 0 };
        assert_eq!(step_to(Some(&open), 2, geom, Step::Down, 1), 3, "across the next header");
        assert_eq!(step_to(Some(&open), 3, geom, Step::Up, 1), 2);
        assert_eq!(step_to(Some(&open), 4, geom, Step::Down, 1), 5);
        assert_eq!(step_to(Some(&open), 0, geom, Step::Home, 1), 0);
        assert_eq!(step_to(Some(&open), 0, geom, Step::End, 1), 8);
        let closed = sample(true, 1);
        assert_eq!(step_to(Some(&closed), 2, geom, Step::Down, 1), 5, "collapsed B is skipped");
        assert_eq!(step_to(Some(&closed), 5, geom, Step::Up, 1), 2);
        assert_eq!(step_to(Some(&closed), 0, geom, Step::End, 1), 8);
    }

    #[test]
    fn grouped_details_page_uses_the_visible_edge_and_skips_headers() {
        let open = sample(false, 1);
        assert_eq!(open.detail_len(), 12);
        let geom = Geom { count: 9, columns: 1, page_rows: 4, icon: false, grouped: true, top: 0, body_h: 0, row_h: 0 };
        // Visual rows 0..3 are fully visible. The last of them is item 2.
        assert_eq!(step_to(Some(&open), 0, geom, Step::PageDown, 1), 2);
        // Already there: the next page's last focusable row is item 4 (the row after is a header).
        assert_eq!(step_to(Some(&open), 2, geom, Step::PageDown, 1), 4);
        // A burst of three reaches item 7 and keeps each page's top.
        assert_eq!(step_to(Some(&open), 0, geom, Step::PageDown, 3), 6);
        let up = Geom { top: 6, ..geom };
        assert_eq!(step_to(Some(&open), 7, up, Step::PageUp, 1), 4);
        assert_eq!(step_to(Some(&open), 4, up, Step::PageUp, 1), 2);
        let end = Geom { top: 8, ..geom };
        assert_eq!(step_to(Some(&open), 8, end, Step::PageDown, 1), 8);
    }

    #[test]
    fn grouped_details_page_counts_32px_headers() {
        let open = sample(false, 1);
        let row_h = 21;
        let body = 126;
        let gh = open.detail_group_h(row_h);
        assert_eq!(gh, 32);
        // 32 + 21 * 3 = 95, and the next header does not fit in 126. A uniform
        // page of 126/21 = 6 would treat visual row 5 as fully visible.
        assert_eq!(open.detail_full_rows(0, body, row_h, gh), 4);
        let geom = Geom { count: 9, columns: 1, page_rows: 6, icon: false, grouped: true, top: 0, body_h: body, row_h };
        assert_eq!(step_to(Some(&open), 0, geom, Step::PageDown, 1), 2, "last fully visible item");
        assert_eq!(step_to(Some(&open), 2, geom, Step::PageDown, 1), 4, "next page keeps one visual row");
        let up = Geom { top: 2, ..geom };
        assert_eq!(step_to(Some(&open), 4, up, Step::PageUp, 1), 1, "page up lands on the first visible item");
    }

    #[test]
    fn grouped_icons_keep_the_column_across_a_header() {
        let open = sample(false, 4);
        let geom = Geom { count: 9, columns: 4, page_rows: 2, icon: true, grouped: true, top: 0, body_h: 0, row_h: 0 };
        assert_eq!(step_to(Some(&open), 2, geom, Step::Right, 1), 3);
        assert_eq!(step_to(Some(&open), 0, geom, Step::Down, 1), 3, "same column in the next group");
        assert_eq!(step_to(Some(&open), 2, geom, Step::Down, 1), 4, "partial row clamps the column");
        assert_eq!(step_to(Some(&open), 3, geom, Step::Up, 1), 0);
        let closed = sample(true, 4);
        assert_eq!(step_to(Some(&closed), 2, geom, Step::Right, 1), 5);
        assert_eq!(step_to(Some(&closed), 0, geom, Step::Down, 1), 5);
    }

    #[test]
    fn shift_extends_and_ctrl_moves_focus_only() {
        let order = [0, 1, 2, 3, 4];
        let mut sel = Selection::new();
        apply_selection(&mut sel, 5, &order, 1, Mods::Plain);
        assert_eq!(sel.anchor(), Some(1));
        assert_eq!(sel.count_listing(), 1);
        apply_selection(&mut sel, 5, &order, 3, Mods::Shift);
        assert!(sel.contains(1) && sel.contains(2) && sel.contains(3));
        assert!(!sel.contains(0) && !sel.contains(4));
        assert_eq!(sel.anchor(), Some(1));
        apply_selection(&mut sel, 5, &order, 4, Mods::Ctrl);
        assert!(!sel.contains(4));
        assert_eq!(sel.anchor(), Some(1));
        apply_selection(&mut sel, 5, &order, 4, Mods::CtrlShift);
        assert!(sel.contains(4) && sel.contains(1));
        assert_eq!(sel.anchor(), Some(1));
    }

    #[test]
    fn shift_page_extends_from_the_anchor() {
        let order: Vec<u32> = (0..40).map(|id| id).collect();
        let mut sel = Selection::new();
        apply_selection(&mut sel, 40, &order, 2, Mods::Plain);
        let landed = step_to(None, 2, flat_at(40, 1, 10, 0), Step::PageDown, 1);
        assert_eq!(landed, 9);
        apply_selection(&mut sel, 40, &order, landed as u32, Mods::Shift);
        assert_eq!(sel.anchor(), Some(2));
        for id in 2..=9 {
            assert!(sel.contains(id), "{id}");
        }
        assert!(!sel.contains(1) && !sel.contains(10));
        let back = step_to(None, landed, flat_at(40, 1, 10, 0), Step::PageUp, 1);
        assert_eq!(back, 0);
        apply_selection(&mut sel, 40, &order, back as u32, Mods::Shift);
        assert_eq!(sel.anchor(), Some(2));
        assert!(sel.contains(0) && sel.contains(2));
        assert!(!sel.contains(3));
    }

    fn hit<'a>(finder: &mut Finder, names: &'a [Vec<u16>], focus: usize, typed: &str, now: u64) -> Seek {
        seek(finder, names.len(), focus, typed, now, |index| Some(names[index].as_slice()))
    }

    #[test]
    fn type_to_find_pending_is_the_open_prefix_window() {
        let names = names_of(&["apple.txt"]);
        let mut finder = Finder::default();
        assert!(!finder.pending(0));
        assert_eq!(hit(&mut finder, &names, 0, "a", 100), Seek::Hit(0));
        assert!(finder.pending(100));
        assert!(finder.pending(100 + RESET_MS));
        assert!(!finder.pending(100 + RESET_MS + 1));
        assert_eq!(hit(&mut finder, &names, 0, "\u{8}", 150), Seek::Skip);
        assert_eq!(finder.text(), "a");
    }

    #[test]
    fn type_to_find_prefix_cycles_and_resets() {
        let names = names_of(&["apple.txt", "apricot.txt", "banana.txt"]);
        let mut finder = Finder::default();
        assert_eq!(hit(&mut finder, &names, 2, "a", 0), Seek::Hit(0));
        assert_eq!(hit(&mut finder, &names, 0, "p", 200), Seek::Hit(0), "apple still matches ap");
        assert_eq!(finder.text(), "ap");
        assert_eq!(hit(&mut finder, &names, 0, "a", 2_000), Seek::Hit(1), "the prefix reset, so a cycles forward");
        assert_eq!(finder.text(), "a");
        assert_eq!(hit(&mut finder, &names, 1, "a", 2_100), Seek::Hit(0));
        assert_eq!(finder.text(), "aa");
        assert_eq!(hit(&mut finder, &names, 0, "b", 4_000), Seek::Hit(2));
    }

    #[test]
    fn type_to_find_keeps_repeated_letters_and_then_searches_the_whole_prefix() {
        let animals = names_of(&["Leopard", "Lemur", "Lion", "Llama", "Tiger"]);
        let mut finder = Finder::default();
        assert_eq!(hit(&mut finder, &animals, 0, "L", 0), Seek::Hit(1));
        assert_eq!(hit(&mut finder, &animals, 1, "L", 40), Seek::Hit(2));
        assert_eq!(finder.text(), "LL");
        assert_eq!(hit(&mut finder, &animals, 2, "A", 80), Seek::Hit(3), "LLA matches Llama");
        assert_eq!(finder.text(), "LLA");

        let files = names_of(&["zoo", "apple", "apricot", "aa-one"]);
        let mut finder = Finder::default();
        assert_eq!(hit(&mut finder, &files, 0, "a", 0), Seek::Hit(1));
        assert_eq!(hit(&mut finder, &files, 1, "a", 30), Seek::Hit(2), "aa cycles even though aa-one exists");
        assert_eq!(finder.text(), "aa");

        let extra = names_of(&["zoo", "apple", "apricot", "aap-extra"]);
        let mut finder = Finder::default();
        assert_eq!(hit(&mut finder, &extra, 0, "a", 0), Seek::Hit(1));
        assert_eq!(hit(&mut finder, &extra, 1, "A", 20), Seek::Hit(2));
        assert_eq!(finder.text(), "aA");
        assert_eq!(hit(&mut finder, &extra, 2, "p", 40), Seek::Hit(3));
        assert_eq!(finder.text(), "aAp");
    }

    #[test]
    fn type_to_find_miss_keeps_the_prefix_and_esc_clears_it() {
        let names = names_of(&["apple.txt", "plum.txt"]);
        let mut finder = Finder::default();
        assert_eq!(hit(&mut finder, &names, 0, "z", 0), Seek::Miss);
        assert_eq!(finder.text(), "z");
        assert!(finder.pending(0));
        assert_eq!(hit(&mut finder, &names, 0, "z", 50), Seek::Miss);
        assert_eq!(finder.text(), "zz");
        finder.clear();
        assert!(!finder.pending(50));
        assert_eq!(finder.text(), "");
        assert_eq!(hit(&mut finder, &names, 0, "p", 60), Seek::Hit(1), "a cleared prefix does not extend");
        assert_eq!(finder.text(), "p");
    }

    #[test]
    fn esc_owns_a_pending_prefix_only_when_nothing_else_does() {
        assert!(esc_owns_prefix(true, false, false, false, false));
        assert!(!esc_owns_prefix(false, false, false, false, false));
        assert!(!esc_owns_prefix(true, true, false, false, false));
        assert!(!esc_owns_prefix(true, false, true, false, false));
        assert!(!esc_owns_prefix(true, false, false, true, false));
        assert!(!esc_owns_prefix(true, false, false, false, true));
        assert!(typeahead_blocked(true, false, false, false, false, false));
        assert!(typeahead_blocked(false, true, false, false, false, false));
        assert!(typeahead_blocked(false, false, true, false, false, false));
        assert!(typeahead_blocked(false, false, false, true, false, false));
        assert!(typeahead_blocked(false, false, false, false, true, false));
        assert!(typeahead_blocked(false, false, false, false, false, true));
        assert!(!typeahead_blocked(false, false, false, false, false, false));
    }

    fn only(name: &str, typed: &str) -> Seek {
        let names = names_of(&[name]);
        let mut finder = Finder::default();
        hit(&mut finder, &names, 0, typed, 0)
    }

    #[test]
    fn type_to_find_folds_like_listview_and_reads_korean_and_japanese() {
        assert_eq!(only("Éclair.txt", "é"), Seek::Hit(0));
        assert_eq!(only("Éclair.txt", "É"), Seek::Hit(0));
        assert_eq!(only("Альфа.txt", "а"), Seek::Hit(0));
        assert_eq!(only("Альфа.txt", "А"), Seek::Hit(0));
        assert_eq!(only("Ａpple.txt", "ａ"), Seek::Hit(0));
        assert_eq!(only("Ａpple.txt", "Ａ"), Seek::Hit(0));
        assert_eq!(only("Apple.txt", "Ａ"), Seek::Miss, "full-width is not half-width");
        assert_eq!(only("さくら.txt", "さ"), Seek::Hit(0));
        assert_eq!(only("さくら.txt", "サ"), Seek::Miss, "katakana does not match hiragana");
        assert_eq!(only("サクラ.txt", "さ"), Seek::Miss, "hiragana does not match katakana");
        assert_eq!(only("サクラ.txt", "サ"), Seek::Hit(0));

        let korean = names_of(&["사과.txt", "바나나.txt", "사과주스.txt"]);
        let mut finder = Finder::default();
        assert_eq!(hit(&mut finder, &korean, 1, "사", 0), Seek::Hit(2));
        assert_eq!(hit(&mut finder, &korean, 2, "사", 100), Seek::Hit(0));
        assert_eq!(finder.text(), "사사");
        assert_eq!(hit(&mut finder, &korean, 0, "과", 200), Seek::Miss, "사사 plus 과 is not 사과");
        let mut finder = Finder::default();
        assert_eq!(hit(&mut finder, &korean, 1, "사", 0), Seek::Hit(2));
        assert_eq!(hit(&mut finder, &korean, 2, "과", 100), Seek::Hit(2), "사과주스 matches 사과");
        let japanese = names_of(&["あい.txt", "かき.txt", "あお.txt"]);
        let mut finder = Finder::default();
        assert_eq!(hit(&mut finder, &japanese, 1, "あ", 0), Seek::Hit(2));
        assert_eq!(hit(&mut finder, &japanese, 2, "あ", 50), Seek::Hit(0));
        assert_eq!(hit(&mut finder, &japanese, 1, "あい", 5_000), Seek::Hit(0));
    }

    #[test]
    fn app_shortcuts_are_not_eaten_by_the_list() {
        let app = [
            (0x71u16, false, false, false), // F2
            (0x2E, false, false, false),    // Del
            (0x2E, false, true, false),     // Shift+Del
            (0x43, true, false, false),     // Ctrl+C
            (0x58, true, false, false),     // Ctrl+X
            (0x56, true, false, false),     // Ctrl+V
            (0x4E, true, true, false),      // Ctrl+Shift+N
            (0x74, false, false, false),    // F5
            (0x09, true, false, false),     // Ctrl+Tab
            (0x09, true, true, false),      // Ctrl+Shift+Tab
            (0x26, false, false, true),     // Alt+Up
            (0x25, false, false, true),     // Alt+Left
            (0x46, true, false, false),     // Ctrl+F
            (0x41, true, true, false),      // Ctrl+Shift+A
            (0x75, false, false, false),    // F6
            (0x21, true, false, false),     // Ctrl+PageUp
        ];
        for (vk, ctrl, shift, alt) in app {
            assert!(!eat_keydown(vk, ctrl, alt, shift, false, false), "details {vk:#x}");
            assert!(!eat_keydown(vk, ctrl, alt, shift, true, false), "icons {vk:#x}");
        }
        assert!(eat_keydown(0x28, false, false, false, false, false), "down");
        assert!(eat_keydown(0x28, true, false, false, false, false), "ctrl+down");
        assert!(eat_keydown(0x28, false, false, true, false, false), "shift+down");
        assert!(!eat_keydown(0x28, false, true, false, false, false), "alt+down");
        assert!(eat_keydown(0x20, true, false, false, false, false), "ctrl+space");
        assert!(!eat_keydown(0x20, false, false, false, false, false), "space");
        assert!(eat_keydown(0x0D, false, false, false, false, false), "enter");
        assert!(!eat_keydown(0x0D, false, true, false, false, false), "alt+enter is gated in props");
        assert!(!eat_keydown(0x0D, true, true, false, false, false), "ctrl+alt+enter");
        assert!(!eat_keydown(0x0D, false, true, true, false, false), "shift+alt+enter");
        assert!(eat_keydown(0x08, false, false, false, false, false), "backspace");
        assert!(eat_keydown(0x21, false, false, false, true, false), "page up");
        assert!(eat_keydown(0x22, false, false, false, false, false), "page down");
        assert!(eat_keydown(0x22, false, false, true, false, false), "shift+page down");
        assert!(!eat_keydown(0x21, true, false, true, false, false), "ctrl+shift+page up");
        assert!(!eat_keydown(0x22, true, false, true, false, false), "ctrl+shift+page down");
        assert!(eat_keydown(0x25, false, false, false, false, false), "left scrolls details");
        assert!(!eat_keydown(0x25, true, false, false, false, false), "ctrl+left is not a details move");
        assert!(eat_keydown(0x25, true, false, false, true, false), "ctrl+left moves an icon");
        assert!(eat_keydown(0x1B, false, false, false, false, true), "esc cancels a band");
        assert!(!eat_keydown(0x1B, false, false, false, false, false));
        assert!(eat_keydown(0x5D, false, false, false, false, false), "apps key");
        assert!(eat_keydown(0x79, false, false, true, false, false), "shift+f10");
        assert!(!eat_keydown(0x79, false, false, false, false, false), "plain f10");
        assert!(!eat_keydown(0x79, true, false, true, false, false), "ctrl+shift+f10");
        // Pattern select, the basket, and batch rename stay with the shortcut table.
        assert!(!eat_keydown(0x6B, false, false, false, false, false), "num plus");
        assert!(!eat_keydown(0x6D, false, false, false, false, false), "num minus");
        assert!(!eat_keydown(0x6A, false, false, false, false, false), "num star");
        assert!(!eat_keydown(0x41, true, false, true, false, false), "ctrl+shift+a");
        assert!(!eat_keydown(0x42, true, false, true, false, false), "ctrl+shift+b");
        assert!(!eat_keydown(0x42, true, true, false, false, false), "ctrl+alt+b");
        assert!(!eat_keydown(0x52, true, false, true, false, false), "ctrl+shift+r");
    }

    #[test]
    fn ctrl_shift_n_reaches_file_dir() {
        // The list does not navigate on this chord, including while a band is down,
        // so the shortcut table can create the folder. Argument order is ctrl, alt, shift.
        assert!(!eat_keydown(0x4E, true, false, true, false, false), "details");
        assert!(!eat_keydown(0x4E, true, false, true, true, false), "icons");
        assert!(!eat_keydown(0x4E, true, false, true, false, true), "banding");
        assert_eq!(crate::keys::lookup(0x4E, true, true, false, false).map(crate::keys::id_of), Some("file.dir"));
        assert_ne!(crate::keys::lookup(0x4E, true, false, false, false).map(crate::keys::id_of), Some("file.dir"));
        assert_ne!(crate::keys::lookup(0x4E, true, false, true, false).map(crate::keys::id_of), Some("file.dir"));
        assert_ne!(crate::keys::lookup(0x4E, true, true, true, false).map(crate::keys::id_of), Some("file.dir"));
        assert_ne!(crate::keys::lookup(0x4E, true, true, false, true).map(crate::keys::id_of), Some("file.dir"));
        assert!(!eat_keydown(0x4E, false, false, false, false, false), "plain N is type-to-find");
    }

    #[test]
    fn a_thousand_downs_on_a_hundred_thousand_rows_stay_under_a_millisecond_each() {
        let order: Vec<u32> = (0..100_000).map(|index| index).collect();
        let mut sel = Selection::new();
        let geom = flat(100_000, 1, 40);
        let mut focus = 0usize;
        let start = Instant::now();
        for _ in 0..1000 {
            focus = step_to(None, focus, geom, Step::Down, 1);
            apply_selection(&mut sel, 100_000, &order, focus as u32, Mods::Plain);
        }
        let per_us = start.elapsed().as_micros() / 1000;
        assert!(per_us < 1000, "per step {per_us} us");
        assert_eq!(focus, 1000);
        assert!(sel.contains(1000));
        assert_eq!(sel.count_listing(), 1);
        assert_eq!(step_to(None, 0, geom, Step::Down, 50_000), 50_000);
    }
}
