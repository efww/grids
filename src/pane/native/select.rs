//! Selection for the drawn list.
//!
//! An item's identity is its listing index while that snapshot is on screen,
//! and its name when the snapshot is replaced. Sort, filter, and group keep
//! the listing, so the bits stay put. A watch delta remaps by name: a rename
//! keeps the bit, a delete drops it, and a new name is not selected.
//!
//! The set is either "these bits" or "every listing index except these bits".
//! Select-all and clear of a full folder do not walk the names.

use std::collections::HashMap;

/// `IFolderView::SelectItem` bits the drawn list understands.
/// `SVSI_DESELECT` is zero, so a flags value of 0 clears one row.
pub(crate) const F_SELECT: u32 = 1;
pub(crate) const F_OTHERS: u32 = 4;
pub(crate) const F_VISIBLE: u32 = 8;
pub(crate) const F_FOCUS: u32 = 0x10;

/// One button gesture. The window applies the effect to [`Selection`].
#[derive(Clone, Debug)]
pub(crate) struct Pointer {
    phase: Phase,
}

#[derive(Clone, Debug)]
enum Phase {
    Idle,
    /// Plain click on a row that is already selected. The others stay until mouse up.
    Hold { view: usize, x: i32, y: i32 },
    /// Button is down on a row whose selection was already applied.
    Item { x: i32, y: i32 },
    /// Button is down on empty space. A move past the slop starts a band.
    Empty { x: i32, y: i32, ctrl: bool },
    Band { x0: i32, y0: i32, x1: i32, y1: i32, ctrl: bool },
    /// Drag left the window. Mouse up must not apply the deferred click.
    Dragging,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mods {
    Plain,
    Ctrl,
    Shift,
    CtrlShift,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    None,
    Click { view: usize, mods: Mods },
    /// `keep` is Ctrl: the existing set stays.
    Clear { keep: bool },
    BandStart,
    BandMove,
    BandEnd,
    BandCancel,
    DragOut,
}

impl Pointer {
    pub(crate) fn new() -> Self {
        Self { phase: Phase::Idle }
    }

    pub(crate) fn banding(&self) -> bool {
        matches!(self.phase, Phase::Band { .. })
    }

    pub(crate) fn down_item(&mut self, view: usize, selected: bool, mods: Mods, x: i32, y: i32) -> Effect {
        if mods == Mods::Plain && selected {
            self.phase = Phase::Hold { view, x, y };
            return Effect::None;
        }
        self.phase = Phase::Item { x, y };
        Effect::Click { view, mods }
    }

    pub(crate) fn down_empty(&mut self, ctrl: bool, x: i32, y: i32) -> Effect {
        self.phase = Phase::Empty { x, y, ctrl };
        Effect::Clear { keep: ctrl }
    }

    pub(crate) fn move_to(&mut self, x: i32, y: i32, button: bool, slop: i32) -> Effect {
        if !button {
            return Effect::None;
        }
        let slop = slop.max(1);
        match self.phase {
            Phase::Hold { view: _, x: ox, y: oy } if past(x, y, ox, oy, slop) => {
                self.phase = Phase::Dragging;
                Effect::DragOut
            }
            Phase::Item { x: ox, y: oy } if past(x, y, ox, oy, slop) => {
                self.phase = Phase::Dragging;
                Effect::DragOut
            }
            Phase::Empty { x: ox, y: oy, ctrl } if past(x, y, ox, oy, slop) => {
                self.phase = Phase::Band { x0: ox, y0: oy, x1: x, y1: y, ctrl };
                Effect::BandStart
            }
            Phase::Band { ref mut x1, ref mut y1, .. } => {
                *x1 = x;
                *y1 = y;
                Effect::BandMove
            }
            _ => Effect::None,
        }
    }

    pub(crate) fn up(&mut self) -> Effect {
        let phase = std::mem::replace(&mut self.phase, Phase::Idle);
        match phase {
            Phase::Hold { view, .. } => Effect::Click { view, mods: Mods::Plain },
            Phase::Band { .. } => Effect::BandEnd,
            _ => Effect::None,
        }
    }

    pub(crate) fn cancel(&mut self) -> Effect {
        let phase = std::mem::replace(&mut self.phase, Phase::Idle);
        match phase {
            Phase::Band { .. } => Effect::BandCancel,
            _ => Effect::None,
        }
    }

    pub(crate) fn dragging(&self) -> bool {
        matches!(self.phase, Phase::Dragging)
    }

    /// A file drag is in progress. Mouse up must not turn it into a click.
    pub(crate) fn begin_drag(&mut self) {
        self.phase = Phase::Dragging;
    }

    /// The OLE loop has returned. The next press starts from idle.
    pub(crate) fn finish_drag(&mut self) {
        if matches!(self.phase, Phase::Dragging) {
            self.phase = Phase::Idle;
        }
    }

    pub(crate) fn band_rect(&self) -> Option<Rect> {
        match self.phase {
            Phase::Band { x0, y0, x1, y1, .. } => Some(Rect::norm(x0, y0, x1, y1)),
            _ => None,
        }
    }

    pub(crate) fn band_ctrl(&self) -> bool {
        matches!(self.phase, Phase::Band { ctrl: true, .. } | Phase::Empty { ctrl: true, .. })
    }

    /// The corner following the pointer. `None` when no band is active.
    pub(crate) fn cursor(&self) -> Option<(i32, i32)> {
        match self.phase {
            Phase::Band { x1, y1, .. } => Some((x1, y1)),
            _ => None,
        }
    }
}

fn past(x: i32, y: i32, ox: i32, oy: i32, slop: i32) -> bool {
    (x - ox).abs() >= slop || (y - oy).abs() >= slop
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub(crate) fn norm(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { left: x0.min(x1), top: y0.min(y1), right: x0.max(x1), bottom: y0.max(y1) }
    }

    pub(crate) fn intersects(self, other: Rect) -> bool {
        self.left < other.right && other.left < self.right && self.top < other.bottom && other.top < self.bottom
    }

    pub(crate) fn union(self, other: Rect) -> Rect {
        Rect {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

/// Rows to scroll while the pointer is held past `edge`. `over` is pixels
/// outside the body. Zero when the pointer is inside, or when the button is up
/// (`elapsed_ms` is ignored by the caller once the band is gone).
pub(crate) fn autoscroll_rows(over: i32, elapsed_ms: u64) -> i32 {
    if over == 0 || elapsed_ms == 0 {
        return 0;
    }
    let per_sec = ((over.unsigned_abs() as i64) / 8).clamp(6, 80);
    let rows = (per_sec * elapsed_ms as i64 / 1000).max(1) as i32;
    if over < 0 { -rows } else { rows }
}

/// How far `y` sits outside `[top, bottom]`. Negative is above `top`.
pub(crate) fn edge_over(y: i32, top: i32, bottom: i32) -> i32 {
    if y < top {
        y - top
    } else if y > bottom {
        y - bottom
    } else {
        0
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Selection {
    len: usize,
    /// Every index in `0..len` is selected except the set bits.
    all: bool,
    bits: Vec<u64>,
    anchor: Option<u32>,
}

impl Selection {
    pub(crate) fn new() -> Self {
        Self { len: 0, all: false, bits: Vec::new(), anchor: None }
    }

    pub(crate) fn anchor(&self) -> Option<u32> {
        self.anchor
    }

    pub(crate) fn set_anchor(&mut self, id: Option<u32>) {
        self.anchor = id;
    }

    /// Every currently shown id. When `ids.len() == len` the view is the whole
    /// listing, and the set is the all-except form with nothing excluded.
    pub(crate) fn select_ids(&mut self, len: usize, ids: &[u32]) {
        self.len = len;
        if len > 0 && ids.len() == len {
            self.all = true;
            self.bits.clear();
            return;
        }
        self.all = false;
        self.bits.clear();
        self.ensure();
        for &id in ids {
            self.raw_on(id);
        }
    }

    /// Select every listing index. O(1) in the folder size.
    pub(crate) fn select_all(&mut self, len: usize) {
        self.len = len;
        self.all = true;
        self.bits.clear();
    }

    pub(crate) fn clear(&mut self) {
        self.all = false;
        self.bits.clear();
    }

    pub(crate) fn click_one(&mut self, len: usize, id: u32) {
        self.len = len;
        self.all = false;
        self.bits.clear();
        self.ensure();
        self.raw_on(id);
        self.anchor = Some(id);
    }

    pub(crate) fn toggle(&mut self, len: usize, id: u32) {
        self.grow(len);
        let on = self.contains(id);
        self.set(id, !on);
        self.anchor = Some(id);
    }

    pub(crate) fn set_on(&mut self, len: usize, id: u32) {
        self.grow(len);
        self.set(id, true);
        self.anchor = Some(id);
    }

    pub(crate) fn set_off(&mut self, id: u32) {
        self.set(id, false);
    }

    /// `order` is listing indexes in display order, group order included.
    /// Shift does not move the anchor. Ctrl+Shift adds the range.
    pub(crate) fn shift_range(&mut self, len: usize, order: &[u32], click: u32, extend: bool) {
        self.grow(len);
        let anchor = self.anchor.unwrap_or(click);
        let Some(span) = range_ids(order, anchor, click) else {
            if extend {
                self.set(click, true);
            } else {
                self.click_one(len, click);
            }
            return;
        };
        if !extend {
            self.all = false;
            self.bits.clear();
            self.ensure();
            for id in &span {
                self.raw_on(*id);
            }
        } else {
            for id in &span {
                self.set(*id, true);
            }
        }
        self.anchor = Some(anchor);
    }

    /// Marquee. Without Ctrl the selection becomes `hits`. With Ctrl each hit
    /// flips from its state in `base`, so the rectangle can leave a row and
    /// put that row back.
    pub(crate) fn apply_hits(&mut self, len: usize, base: &Selection, hits: &[u32], ctrl: bool) {
        if !ctrl {
            self.select_ids(len, hits);
            return;
        }
        *self = base.clone();
        self.grow(len);
        for &id in hits {
            let was = base.contains(id);
            self.set(id, !was);
        }
    }

    pub(crate) fn contains(&self, id: u32) -> bool {
        let index = id as usize;
        if index >= self.len {
            return false;
        }
        let bit = self.raw_get(id);
        if self.all { !bit } else { bit }
    }

    /// Identity of the set. The anchor is not part of it: moving the anchor
    /// without changing which rows are selected does not change the status line.
    pub(crate) fn stamp(&self) -> u64 {
        let mut hash = 0xcbf29ce484222325u64;
        hash = hash.wrapping_mul(0x100000001b3).wrapping_add(u64::from(self.all));
        hash = hash.wrapping_mul(0x100000001b3).wrapping_add(self.len as u64);
        for word in &self.bits {
            hash = hash.wrapping_mul(0x100000001b3).wrapping_add(*word);
        }
        hash
    }

    pub(crate) fn count_listing(&self) -> usize {
        let bits = popcount(&self.bits);
        if self.all { self.len.saturating_sub(bits) } else { bits }
    }

    /// Selected names that are in `order`. An all-except set with no exceptions
    /// is the whole order, so a 100,000 row folder does not walk the bits.
    pub(crate) fn count_order(&self, order: &[u32]) -> usize {
        if self.all && popcount(&self.bits) == 0 {
            return order.len();
        }
        if !self.all && popcount(&self.bits) == 0 {
            return 0;
        }
        order.iter().filter(|id| self.contains(**id)).count()
    }

    pub(crate) fn remap(&self, old: &[String], new: &[String], renames: &[(String, String)]) -> Selection {
        let mut chosen: HashMap<String, ()> = HashMap::new();
        for (index, name) in old.iter().enumerate() {
            if self.contains(index as u32) {
                chosen.insert(key(&forward(name, renames)), ());
            }
        }
        let ids: Vec<u32> = new.iter().enumerate().filter(|(_, name)| chosen.contains_key(&key(name))).map(|(index, _)| index as u32).collect();
        let mut out = Selection::new();
        out.select_ids(new.len(), &ids);
        out.anchor = self.anchor.and_then(|id| {
            let name = old.get(id as usize)?;
            let now = forward(name, renames);
            new.iter().position(|item| item.eq_ignore_ascii_case(now)).map(|index| index as u32)
        });
        out
    }
}

impl Selection {
    fn grow(&mut self, len: usize) {
        if len > self.len && self.all {
            let old = self.len;
            self.len = len;
            self.ensure();
            for id in old..len {
                // A name that appears after select-all is not selected.
                self.raw_on(id as u32);
            }
            return;
        }
        self.len = self.len.max(len);
    }

    fn set(&mut self, id: u32, on: bool) {
        if (id as usize) >= self.len {
            return;
        }
        self.ensure();
        let bit = if self.all { !on } else { on };
        if bit { self.raw_on(id) } else { self.raw_off(id) }
    }

    fn ensure(&mut self) {
        self.ensure_to(self.len);
    }

    fn ensure_to(&mut self, len: usize) {
        let words = len.div_ceil(64);
        if self.bits.len() < words {
            self.bits.resize(words, 0);
        }
    }

    fn raw_get(&self, id: u32) -> bool {
        let index = id as usize;
        let Some(word) = self.bits.get(index / 64) else { return false };
        word & (1u64 << (index % 64)) != 0
    }

    fn raw_on(&mut self, id: u32) {
        let index = id as usize;
        if index >= self.len {
            return;
        }
        if let Some(word) = self.bits.get_mut(index / 64) {
            *word |= 1u64 << (index % 64);
        }
    }

    fn raw_off(&mut self, id: u32) {
        let index = id as usize;
        if let Some(word) = self.bits.get_mut(index / 64) {
            *word &= !(1u64 << (index % 64));
        }
    }
}

fn popcount(bits: &[u64]) -> usize {
    bits.iter().map(|word| word.count_ones() as usize).sum()
}

fn key(name: &str) -> String {
    name.to_ascii_lowercase()
}

fn forward<'a>(name: &'a str, renames: &'a [(String, String)]) -> &'a str {
    renames.iter().find(|(from, _)| from.eq_ignore_ascii_case(name)).map(|(_, to)| to.as_str()).unwrap_or(name)
}

fn range_ids(order: &[u32], anchor: u32, click: u32) -> Option<Vec<u32>> {
    let a = order.iter().position(|id| *id == anchor)?;
    let b = order.iter().position(|id| *id == click)?;
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    Some(order[lo..=hi].to_vec())
}

/// View indexes whose cells meet `band`. `top` is the first visible view index.
///
/// `row_left` is the details pointer strip, 14 DIP in both themes. Icon views
/// pass 0. A band that stays left of that edge does not meet the row. One that
/// crosses it does, including a drag that started in the strip. Dark paints
/// the selection from x=0; the marquee still uses this edge.
pub(crate) fn details_hits(top: usize, count: usize, header: i32, row_h: i32, width: i32, row_left: i32, band: Rect) -> Vec<usize> {
    if row_h <= 0 || count == 0 || width <= 0 {
        return Vec::new();
    }
    let left = row_left.max(0).min(width);
    if left >= width {
        return Vec::new();
    }
    let mut out = Vec::new();
    for index in top..count {
        let y = header + (index - top) as i32 * row_h;
        let row = Rect { left, top: y, right: width, bottom: y + row_h };
        if band.intersects(row) {
            out.push(index);
        }
    }
    out
}

#[allow(dead_code)] // uniform helper kept for tests; variable rows hit through grid::Rows
pub(crate) fn icon_hits(top: usize, columns: usize, cell_w: i32, cell_h: i32, count: usize, origin_x: i32, origin_y: i32, band: Rect) -> Vec<usize> {
    if columns == 0 || cell_w <= 0 || cell_h <= 0 || count == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for index in 0..count {
        let (row, col) = (index / columns, index % columns);
        let top_row = top / columns;
        if row < top_row {
            continue;
        }
        let y = origin_y + (row - top_row) as i32 * cell_h;
        let x = origin_x + col as i32 * cell_w;
        let cell = Rect { left: x, top: y, right: x + cell_w, bottom: y + cell_h };
        if band.intersects(cell) {
            out.push(index);
        }
    }
    out
}

/// `place` maps a visual row to an item index. `None` is a header or a gap.
pub(crate) fn visual_hits(top: usize, visual_len: usize, header: i32, row_h: i32, width: i32, row_left: i32, band: Rect, mut place: impl FnMut(usize) -> Option<usize>) -> Vec<usize> {
    let rows = details_hits(top, visual_len, header, row_h, width, row_left, band);
    let mut out = Vec::new();
    for visual in rows {
        if let Some(item) = place(visual) {
            if !out.contains(&item) {
                out.push(item);
            }
        }
    }
    out
}

/// Variable-height visual rows. `span` is that row's client top and height.
/// A row is hit when `band` overlaps `[y, y + h)` and `[row_left, width)`.
/// `place` drops headers. Group headers are taller than item rows, so a band
/// that only covers a header must not take the item underneath it.
pub(crate) fn visual_hits_var(top: usize, visual_len: usize, width: i32, row_left: i32, band: Rect, mut span: impl FnMut(usize) -> (i32, i32), mut place: impl FnMut(usize) -> Option<usize>) -> Vec<usize> {
    if visual_len == 0 || width <= 0 {
        return Vec::new();
    }
    let left = row_left.max(0).min(width);
    if left >= width {
        return Vec::new();
    }
    let mut out = Vec::new();
    for visual in top..visual_len {
        let (y, h) = span(visual);
        if h <= 0 {
            continue;
        }
        let row = Rect { left, top: y, right: width, bottom: y.saturating_add(h) };
        if band.intersects(row) {
            if let Some(item) = place(visual) {
                if !out.contains(&item) {
                    out.push(item);
                }
            }
        }
    }
    out
}

/// Where a right-click or the keyboard menu landed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClickPlace {
    /// A file or folder row. `selected` is the set before this click.
    Item { selected: bool },
    /// Empty space in the folder. The selection stays; the menu is the folder's.
    Background,
    /// A header, a divider, or a group band. No file menu.
    Ignore,
}

/// What the click does to the selection before the menu opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClickMenu {
    /// The row was not selected. It becomes the only selection.
    SelectOnly,
    /// The row was already selected. A multi-selection stays.
    Keep,
    /// Folder background menu. The set is not cleared.
    Background,
    /// No menu.
    None,
}

/// Right button moved past the slop on a row. Empty space and the header do not drag.
pub(crate) fn right_drag(place: ClickPlace, dx: i32, dy: i32, slop: i32) -> bool {
    let slop = slop.max(1);
    matches!(place, ClickPlace::Item { .. }) && (dx.abs() >= slop || dy.abs() >= slop)
}

/// Explorer's right-click. An unselected row becomes the only selection.
/// A selected row keeps the set. Empty space does not clear the set.
pub(crate) fn click_menu(place: ClickPlace) -> ClickMenu {
    match place {
        ClickPlace::Item { selected: false } => ClickMenu::SelectOnly,
        ClickPlace::Item { selected: true } => ClickMenu::Keep,
        ClickPlace::Background => ClickMenu::Background,
        ClickPlace::Ignore => ClickMenu::None,
    }
}

/// Apps / Shift+F10. `force_background` is an explicit empty-space request.
/// An empty list is the folder menu. Otherwise the focused row follows [`click_menu`].
pub(crate) fn key_menu(rows: usize, focus_selected: bool, force_background: bool) -> ClickMenu {
    if force_background || rows == 0 {
        ClickMenu::Background
    } else {
        click_menu(ClickPlace::Item { selected: focus_selected })
    }
}

/// UTF-16 range Explorer highlights in a rename edit: the stem, or the whole name.
pub(crate) fn rename_selection(name: &str) -> (i32, i32) {
    let units: Vec<u16> = name.encode_utf16().collect();
    let end = units.len() as i32;
    let stem = units.iter().rposition(|unit| *unit == u16::from(b'.')).filter(|index| *index > 0);
    (0, stem.map(|index| index as i32).unwrap_or(end))
}

/// Details rename box. `text_x` is the name's left edge, past the icon.
/// The box is that row, and only the name cell.
pub(crate) fn detail_edit_box(row_y: i32, row_h: i32, text_x: i32, text_right: i32) -> (i32, i32, i32, i32) {
    let w = (text_right - text_x).max(8);
    (text_x, row_y, w, row_h.max(1))
}

/// Icon-view rename box. Width follows the measured name. It is centred on the
/// cell and starts at the label, under the icon.
pub(crate) fn icon_edit_box(cell_x: i32, cell_w: i32, label_y: i32, text_px: i32, font_px: i32, side: i32) -> (i32, i32, i32, i32) {
    let side = side.max(0);
    let font_px = font_px.max(1);
    let w = text_px.saturating_add(side.saturating_mul(2)).max(font_px.saturating_mul(2)).max(8);
    let x = cell_x + (cell_w - w) / 2;
    let h = font_px.saturating_add(side).max(font_px);
    (x, label_y, w, h)
}

/// Shift at the click, including a posted button that does not update `GetKeyState`.
pub(crate) fn extended_verbs(key_down: bool, posted: bool) -> bool {
    key_down || posted
}

pub(crate) fn changed_views(rows: &[u32], before: &Selection, after: &Selection, views: impl IntoIterator<Item = usize>) -> Vec<usize> {
    let mut out = Vec::new();
    for view in views {
        let Some(&id) = rows.get(view) else { continue };
        if before.contains(id) != after.contains(id) {
            out.push(view);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|item| (*item).to_string()).collect()
    }

    #[test]
    fn click_ctrl_shift_and_anchor_follow_explorer() {
        let order = [0, 1, 2, 3, 4];
        let mut sel = Selection::new();
        sel.click_one(5, 1);
        assert!(sel.contains(1));
        assert_eq!(sel.count_listing(), 1);
        assert_eq!(sel.anchor(), Some(1));

        sel.toggle(5, 3);
        assert!(sel.contains(1) && sel.contains(3));
        assert!(!sel.contains(2));
        assert_eq!(sel.anchor(), Some(3));

        sel.shift_range(5, &order, 0, false);
        assert_eq!(sel.anchor(), Some(3));
        assert!(sel.contains(0) && sel.contains(1) && sel.contains(2) && sel.contains(3));
        assert!(!sel.contains(4));

        sel.shift_range(5, &order, 4, true);
        assert_eq!(sel.anchor(), Some(3));
        assert!(sel.contains(0));
        assert!(sel.contains(4));
        assert_eq!(sel.count_order(&order), 5);

        sel.click_one(5, 2);
        assert_eq!(sel.count_listing(), 1);
        assert!(sel.contains(2));
        assert_eq!(sel.anchor(), Some(2));
    }

    #[test]
    fn shift_range_uses_group_display_order() {
        // Group A is listing 2 then 0. Group B is listing 1.
        let order = [2, 0, 1];
        let mut sel = Selection::new();
        sel.click_one(3, 2);
        sel.shift_range(3, &order, 1, false);
        assert!(sel.contains(2) && sel.contains(0) && sel.contains(1));
        assert_eq!(sel.anchor(), Some(2));
        sel.click_one(3, 0);
        sel.shift_range(3, &order, 1, false);
        assert!(!sel.contains(2));
        assert!(sel.contains(0) && sel.contains(1));
    }

    #[test]
    fn selection_survives_reorder_filter_and_watch() {
        let mut sel = Selection::new();
        sel.click_one(4, 1);
        sel.toggle(4, 3);
        let resorted = [3, 1, 0, 2];
        assert_eq!(sel.count_order(&resorted), 2);
        assert!(sel.contains(1) && sel.contains(3));

        let filtered = [1u32];
        assert_eq!(sel.count_order(&filtered), 1);
        assert!(sel.contains(3), "a filtered-out name stays selected");
        assert_eq!(sel.count_order(&[1, 3]), 2);

        let old = names(&["a", "b", "c", "d"]);
        let renamed = names(&["a", "b2", "c", "d"]);
        let kept = sel.remap(&old, &renamed, &[("b".into(), "b2".into())]);
        assert!(kept.contains(1), "rename keeps the item");
        assert!(kept.contains(3));
        assert_eq!(kept.anchor(), Some(3), "the anchor stayed on d");

        let deleted = names(&["a", "c", "d"]);
        let dropped = kept.remap(&renamed, &deleted, &[]);
        assert_eq!(dropped.count_listing(), 1);
        assert!(dropped.contains(2), "d moved, and it stays selected");
        assert!(!dropped.contains(1));

        let mut all = Selection::new();
        all.select_all(3);
        let after = all.remap(&names(&["a", "b", "c"]), &names(&["a", "c", "e"]), &[]);
        assert!(after.contains(0) && after.contains(1));
        assert!(!after.contains(2), "a new name is not selected");
        assert_eq!(after.count_listing(), 2);
    }

    #[test]
    fn plain_click_on_a_selected_row_waits_until_mouse_up() {
        let mut sel = Selection::new();
        sel.click_one(5, 1);
        sel.toggle(5, 3);
        let mut pointer = Pointer::new();
        assert_eq!(pointer.down_item(1, true, Mods::Plain, 10, 10), Effect::None);
        assert!(sel.contains(1) && sel.contains(3));
        assert_eq!(pointer.move_to(12, 11, true, 4), Effect::None);
        assert_eq!(pointer.up(), Effect::Click { view: 1, mods: Mods::Plain });
        sel.click_one(5, 1);
        assert!(sel.contains(1));
        assert!(!sel.contains(3));

        let mut pointer = Pointer::new();
        sel.toggle(5, 3);
        assert_eq!(pointer.down_item(1, true, Mods::Plain, 0, 0), Effect::None);
        assert_eq!(pointer.move_to(20, 0, true, 4), Effect::DragOut);
        assert!(pointer.dragging());
        assert_eq!(pointer.up(), Effect::None);
        assert!(sel.contains(1) && sel.contains(3), "a drag must not clear the others");
        pointer.finish_drag();
        assert!(!pointer.dragging());
        assert_eq!(pointer.down_item(4, false, Mods::Plain, 0, 0), Effect::Click { view: 4, mods: Mods::Plain });
    }

    #[test]
    fn right_drag_starts_only_on_a_row_past_the_slop() {
        assert!(!right_drag(ClickPlace::Item { selected: true }, 2, 1, 4));
        assert!(right_drag(ClickPlace::Item { selected: true }, 4, 0, 4));
        assert!(right_drag(ClickPlace::Item { selected: false }, 0, 9, 4));
        assert!(!right_drag(ClickPlace::Background, 40, 0, 4));
        assert!(!right_drag(ClickPlace::Ignore, 40, 0, 4));
    }

    #[test]
    fn empty_click_clears_unless_ctrl_and_band_toggles_from_the_base() {
        let mut sel = Selection::new();
        sel.click_one(6, 1);
        sel.toggle(6, 2);
        let mut pointer = Pointer::new();
        assert_eq!(pointer.down_empty(false, 0, 200), Effect::Clear { keep: false });
        sel.clear();
        assert_eq!(sel.count_listing(), 0);
        assert_eq!(pointer.move_to(0, 230, true, 8), Effect::BandStart);
        let base = sel.clone();
        let hits = [1u32, 2, 3];
        sel.apply_hits(6, &base, &hits, false);
        assert_eq!(sel.count_listing(), 3);
        assert_eq!(pointer.up(), Effect::BandEnd);

        sel.click_one(6, 0);
        sel.toggle(6, 1);
        let base = sel.clone();
        sel.apply_hits(6, &base, &[1, 4], true);
        assert!(sel.contains(0), "ctrl band keeps rows outside the rectangle");
        assert!(!sel.contains(1), "a selected row inside the rectangle toggles off");
        assert!(sel.contains(4));
    }

    #[test]
    fn band_hit_tests_account_for_scroll_in_details_icons_and_groups() {
        let details = details_hits(10, 30, 28, 28, 400, 0, Rect::norm(0, 28, 100, 28 + 28 * 2));
        assert_eq!(details, vec![10, 11]);
        let icons = icon_hits(4, 2, 100, 80, 10, 0, 0, Rect::norm(0, 80, 200, 160));
        assert_eq!(icons, vec![6, 7]);
        let grouped = visual_hits(0, 6, 0, 10, 200, 0, Rect::norm(0, 10, 50, 50), |visual| match visual {
            0 | 3 => None,
            1 => Some(0),
            2 => Some(1),
            4 => Some(2),
            5 => Some(3),
            _ => None,
        });
        assert_eq!(grouped, vec![0, 1, 2]);
        // A 32px header then 21px items. The band covers only the header, so a
        // uniform 21px map would also take the first item.
        fn spans(visual: usize) -> (i32, i32) {
            match visual {
                0 => (0, 32),
                1 => (32, 21),
                _ => (53, 21),
            }
        }
        fn place(visual: usize) -> Option<usize> {
            match visual {
                0 => None,
                1 => Some(0),
                _ => Some(1),
            }
        }
        assert!(visual_hits_var(0, 3, 200, 0, Rect::norm(0, 0, 40, 32), spans, place).is_empty());
        assert_eq!(visual_hits_var(0, 3, 200, 0, Rect::norm(10, 32, 40, 53), spans, place), vec![0]);
    }

    #[test]
    fn a_band_from_the_left_strip_crosses_grouped_detail_rows() {
        let margin = super::super::layout::detail_hit_margin_px(96);
        assert_eq!(margin, 14);
        assert_eq!(super::super::layout::detail_margin_px(true, 96), 0, "dark paint still starts at x=0");
        // Column header 28, then a 32 px group header, two 21 px items, another
        // 32 px header, and one item. A uniform 21 px map would treat y=50 as
        // the first item; that y is still inside the tall header.
        fn spans(visual: usize) -> (i32, i32) {
            match visual {
                0 => (28, 32),
                1 => (60, 21),
                2 => (81, 21),
                3 => (102, 32),
                4 => (134, 21),
                _ => (0, 0),
            }
        }
        fn place(visual: usize) -> Option<usize> {
            match visual {
                1 => Some(0),
                2 => Some(1),
                4 => Some(2),
                _ => None,
            }
        }
        assert!(visual_hits_var(0, 5, 400, margin, Rect::norm(0, 49, 40, 59), spans, place).is_empty());
        assert!(visual_hits_var(0, 5, 400, margin, Rect::norm(1, 60, 13, 80), spans, place).is_empty(), "the strip is not part of the row");
        assert_eq!(visual_hits_var(0, 5, 400, margin, Rect::norm(2, 60, 40, 80), spans, place), vec![0]);
        assert_eq!(visual_hits_var(0, 5, 400, margin, Rect::norm(0, 70, 80, 110), spans, place), vec![0, 1]);
        assert_eq!(visual_hits_var(0, 5, 400, margin, Rect::norm(4, 110, 90, 150), spans, place), vec![2]);
        assert_eq!(details_hits(0, 3, 28, 21, 400, margin, Rect::norm(0, 28, 10, 80)), Vec::<usize>::new());
        assert_eq!(details_hits(0, 3, 28, 21, 400, margin, Rect::norm(0, 28, 20, 49)), vec![0]);
        assert_eq!(details_hits(0, 3, 28, 21, 400, margin, Rect::norm(6, 28, 13, 80)), Vec::<usize>::new(), "a band that stays in the strip misses in both themes");
        assert_eq!(details_hits(0, 3, 28, 21, 400, 0, Rect::norm(0, 28, 10, 49)), vec![0], "icon views pass 0 and hit from the client edge");
    }

    #[test]
    fn autoscroll_is_time_based_and_stops_after_release() {
        assert_eq!(autoscroll_rows(0, 500), 0);
        assert_eq!(edge_over(40, 28, 400), 0);
        let above = edge_over(-20, 28, 400);
        assert!(above < 0);
        let slow = autoscroll_rows(above, 50);
        let fast = autoscroll_rows(above, 500);
        assert!(slow < 0 && fast < slow, "a longer hold scrolls further");
        let mut pointer = Pointer::new();
        pointer.down_empty(false, 10, 10);
        pointer.move_to(10, -30, true, 4);
        assert!(pointer.banding());
        assert_eq!(pointer.up(), Effect::BandEnd);
        assert!(!pointer.banding());
        assert_eq!(pointer.cancel(), Effect::None);
    }

    #[test]
    fn select_all_and_click_stay_cheap_at_one_hundred_thousand() {
        let mut sel = Selection::new();
        let started = Instant::now();
        sel.select_all(100_000);
        let all = started.elapsed();
        assert!(all < Duration::from_millis(5), "select-all took {all:?}");
        assert_eq!(sel.count_listing(), 100_000);
        assert!(sel.contains(0) && sel.contains(99_999));
        let cleared = Instant::now();
        sel.clear();
        assert!(cleared.elapsed() < Duration::from_millis(5));
        assert_eq!(sel.count_listing(), 0);

        sel.select_all(100_000);
        let clicked = Instant::now();
        sel.click_one(100_000, 50_000);
        let click = clicked.elapsed();
        assert!(click < Duration::from_millis(2), "click took {click:?}");
        assert_eq!(sel.count_listing(), 1);
        assert!(sel.contains(50_000));
        assert!(!sel.contains(50_001));
    }

    #[test]
    fn stamp_changes_only_when_the_set_changes() {
        let mut sel = Selection::new();
        sel.click_one(10, 1);
        let first = sel.stamp();
        assert_eq!(sel.stamp(), first);
        sel.click_one(10, 2);
        assert_ne!(sel.stamp(), first);
        let picked = sel.stamp();
        sel.set_anchor(Some(4));
        assert_eq!(sel.stamp(), picked, "the anchor is not the selection");
        sel.select_all(10);
        let all = sel.stamp();
        sel.select_all(10);
        assert_eq!(sel.stamp(), all);
        sel.toggle(10, 3);
        assert_ne!(sel.stamp(), all);
    }

    #[test]
    fn ctrl_space_toggles_only_the_focus_item() {
        let mut sel = Selection::new();
        sel.click_one(4, 0);
        sel.toggle(4, 2);
        assert!(sel.contains(0) && sel.contains(2));
        sel.toggle(4, 2);
        assert!(sel.contains(0));
        assert!(!sel.contains(2));
    }

    #[test]
    fn right_click_selects_only_an_unselected_row_and_keeps_a_selected_set() {
        assert_eq!(click_menu(ClickPlace::Item { selected: false }), ClickMenu::SelectOnly);
        assert_eq!(click_menu(ClickPlace::Item { selected: true }), ClickMenu::Keep);
        assert_eq!(click_menu(ClickPlace::Background), ClickMenu::Background);
        assert_eq!(click_menu(ClickPlace::Ignore), ClickMenu::None);
        assert_eq!(key_menu(0, false, false), ClickMenu::Background);
        assert_eq!(key_menu(4, false, false), ClickMenu::SelectOnly);
        assert_eq!(key_menu(4, true, false), ClickMenu::Keep);
        assert_eq!(key_menu(4, true, true), ClickMenu::Background);
        assert!(extended_verbs(false, true));
        assert!(!extended_verbs(false, false));
        assert_eq!(rename_selection("notes.txt"), (0, 5));
        assert_eq!(rename_selection("readme"), (0, 6));
        assert_eq!(rename_selection(".gitignore"), (0, 10));
        assert_eq!(rename_selection("사과.txt"), (0, 2));
        assert_eq!(rename_selection("あい.txt"), (0, 2));
        let (x, y, w, h) = detail_edit_box(28, 22, 40, 280);
        assert_eq!((x, y, w, h), (40, 28, 240, 22));
        assert!(x > 16, "the box starts after the icon");
        let short = icon_edit_box(0, 144, 110, 36, 13, 8);
        let long = icon_edit_box(0, 144, 110, 200, 13, 8);
        assert_eq!(short.1, 110);
        assert_eq!(long.1, 110);
        assert_ne!(short.2, 140);
        assert!(long.2 > short.2);
        assert_eq!(short.0 + short.2 / 2, 72);
        assert_eq!(long.0 + long.2 / 2, 72);
        assert!(short.2 < 144);
    }

    #[test]
    fn changed_views_lists_only_rows_whose_bit_flipped() {
        let rows = [0, 1, 2, 3];
        let mut before = Selection::new();
        before.click_one(4, 1);
        let mut after = before.clone();
        after.click_one(4, 3);
        assert_eq!(changed_views(&rows, &before, &after, 0..4), vec![1, 3]);
        assert!(changed_views(&rows, &before, &before, 0..4).is_empty());
    }
}
