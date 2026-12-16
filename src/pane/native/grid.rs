//! Icon-view geometry for the drawn list. Pure functions: no window, no disk.
//!
//! Details stays the column list. Small icons is a multi-column row of name
//! tiles (icon on the left, one line of text). Medium, large, and extra-large
//! are a grid: the shell icon is centred above at most two lines of the name.
//! Only the cells that intersect the client are laid out. Scroll is vertical,
//! one grid row at a time, and a blit is reused only when that shift keeps a
//! whole row of pixels.

use super::layout::{reveal, row_selected, scroll_paint, FullReason, PxRect, RowLook, ScrollBox, ScrollPaint};
use crate::{px, LIST_ROW_DIP};

/// Keeps the shared 28 DIP tile token referenced. Small icons use the 21 px
/// details pitch, not this tile.
const _: i32 = LIST_ROW_DIP;

/// One notch of a standard mouse wheel. High-resolution wheels add less.
pub(crate) const WHEEL_NOTCH: i32 = 120;

/// Drawn list modes this window implements. List, tiles, and content stay on Explorer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Details,
    Small,
    Medium,
    Large,
    ExtraLarge,
}

impl Mode {
    pub(crate) fn is_icon(self) -> bool {
        !matches!(self, Mode::Details)
    }

    /// `(FOLDERVIEWMODE, icon size)` Explorer stores for this mode.
    pub(crate) fn shell(self) -> (i32, i32) {
        match self {
            Mode::Details => (4, 16),
            Mode::Small => (2, 16),
            Mode::Medium => (1, 48),
            Mode::Large => (1, 96),
            Mode::ExtraLarge => (5, 256),
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Mode::Details => "details",
            Mode::Small => "small",
            Mode::Medium => "medium",
            Mode::Large => "large",
            Mode::ExtraLarge => "extra",
        }
    }

    /// Icon edge at 96 DPI. Small matches the details glyph. The others match Explorer.
    pub(crate) fn icon_dip(self) -> i32 {
        match self {
            Mode::Details | Mode::Small => 16,
            Mode::Medium => 48,
            Mode::Large => 96,
            Mode::ExtraLarge => 256,
        }
    }
}

const ORDER: [Mode; 5] = [Mode::Details, Mode::Small, Mode::Medium, Mode::Large, Mode::ExtraLarge];

/// `details`, `small`, `medium`, `large`, `extra` / `extra-large`.
pub(crate) fn parse(name: &str) -> Option<Mode> {
    match name.trim().to_ascii_lowercase().as_str() {
        "details" | "detail" => Some(Mode::Details),
        "small" => Some(Mode::Small),
        "medium" => Some(Mode::Medium),
        "large" => Some(Mode::Large),
        "extra" | "extra-large" | "extralarge" | "extra_large" => Some(Mode::ExtraLarge),
        _ => None,
    }
}

/// Shell mode and icon size, when this list can draw it.
/// Mode 1 is both medium (48) and large (96). A tie stays large, which is the historical size.
pub(crate) fn from_shell(mode: i32, icon: i32) -> Option<Mode> {
    match mode {
        4 => Some(Mode::Details),
        2 => Some(Mode::Small),
        5 => Some(Mode::ExtraLarge),
        1 => {
            let icon = if icon <= 0 { 96 } else { icon };
            if (icon - 48).abs() < (icon - 96).abs() { Some(Mode::Medium) } else { Some(Mode::Large) }
        }
        _ => None,
    }
}

/// Ctrl+wheel. Positive `notches` moves toward extra-large (wheel away, Explorer zoom-in).
/// Negative moves back toward details. The ends stop; list, tiles, and content are not in the cycle.
pub(crate) fn step(mode: Mode, notches: i32) -> Mode {
    let index = ORDER.iter().position(|item| *item == mode).unwrap_or(0) as i32;
    let next = (index + notches).clamp(0, ORDER.len() as i32 - 1) as usize;
    ORDER[next]
}

/// Notches accumulated from wheel deltas. The carry keeps a high-resolution wheel from skipping.
pub(crate) fn take_notches(carry: &mut i32, delta: i32) -> i32 {
    *carry = carry.saturating_add(delta);
    let notches = *carry / WHEEL_NOTCH;
    *carry -= notches * WHEEL_NOTCH;
    notches
}

/// Left and top of the icon grid at 96 DPI, inside the list client.
///
/// Hosted ItemsView (Windows 10 19045, 96 DPI) places the first item at
/// x=14. The y=31 in that capture includes the 25 px details header the
/// browser still paints above icon views; the grid itself starts 6 px under
/// that band. Native icon view does not draw the details header, so the
/// 6 px is the top inset.
pub(crate) const GRID_ORIGIN_X_DIP: i32 = 14;
pub(crate) const GRID_ORIGIN_Y_DIP: i32 = 6;
/// Gap between the icon box and the label. Measured on medium icons: the
/// 48 px box ends and the 9 pt line starts 4 px later.
pub(crate) const ICON_LABEL_GAP_DIP: i32 = 4;

/// Minimum horizontal pitch at 96 DPI. Explorer's column count is
/// `floor(usable / min)` and the pitch is `usable / columns` (integer).
/// Usable width is the list client minus the 14 px left inset. The native
/// client already excludes a visible scrollbar; the embedded list paints the
/// bar inside its client, so the same rule on that wider hwnd subtracts ~17.
///
/// Measured on this PC (96 DPI), embedded medium: pitch 80 at usable 400
/// (5 columns), 75 at usable 150 (2), 89 at usable 447 (5), 86 at usable 260 (3).
/// Large: pitch 133 at usable 400 (3 columns), 110 at usable 220 (2). The
/// minimums below are what those widths divide by.
pub(crate) const MEDIUM_MIN_DIP: i32 = 75;
pub(crate) const LARGE_MIN_DIP: i32 = 107;

/// `(columns, pitch)` for an icon grid. One column when the pane is narrower
/// than `min_pitch`. The pitch is at least 1 and grows to fill `client_w`.
pub(crate) fn icon_columns(client_w: i32, origin_x: i32, min_pitch: i32) -> (usize, i32) {
    let min_pitch = min_pitch.max(1);
    let usable = client_w.saturating_sub(origin_x.max(0));
    if usable <= 0 {
        return (1, min_pitch);
    }
    let columns = (usable / min_pitch).max(1);
    let pitch = (usable / columns).max(1);
    (columns as usize, pitch)
}

/// Cell pitch at 96 DPI: `(minimum width, two-line height)`.
///
/// Medium and large widths are minimums. [`layout`] stretches them. `height`
/// is the two-line row. A shorter row is used when every name fits on one
/// line; see [`row_pitch_dip`].
pub(crate) fn cell_dip(mode: Mode) -> (i32, i32) {
    match mode {
        // One column in a ~460 px pane. 16 px icon, label to the right, 21 px pitch.
        Mode::Small => (308, super::layout::EXPLORER_ROW_DIP),
        Mode::Medium => (MEDIUM_MIN_DIP, MEDIUM_TALL_DIP),
        Mode::Large => (LARGE_MIN_DIP, LARGE_TALL_DIP),
        Mode::ExtraLarge => (271, 277),
        Mode::Details => (0, super::layout::EXPLORER_ROW_DIP),
    }
}

/// One-line and two-line row steps at 96 DPI, measured on the hosted list
/// (Windows 10, 96 DPI, same sample). The step is the distance between item
/// tops, one pixel more than the UIA item height. A row uses the tall step
/// when any name in it wraps. Extra large and small do not grow.
pub(crate) const MEDIUM_SHORT_DIP: i32 = 69;
pub(crate) const MEDIUM_TALL_DIP: i32 = 114;
pub(crate) const LARGE_SHORT_DIP: i32 = 117;
pub(crate) const LARGE_TALL_DIP: i32 = 162;
/// Extra height per wrapped label line, in DIP (Explorer: 15).
pub(crate) const LABEL_LINE_STEP_DIP: i32 = 15;
pub(crate) const LABEL_LINES_MAX: u8 = 4;

pub(crate) fn row_pitch_dip(mode: Mode) -> (i32, i32) {
    match mode {
        Mode::Medium => (MEDIUM_SHORT_DIP, MEDIUM_TALL_DIP),
        Mode::Large => (LARGE_SHORT_DIP, LARGE_TALL_DIP),
        Mode::ExtraLarge => (277, 277),
        Mode::Small | Mode::Details => (super::layout::EXPLORER_ROW_DIP, super::layout::EXPLORER_ROW_DIP),
    }
}

/// Selection width at 96 DPI. Left-aligned in the cell. The rest of the pitch
/// is the gap before the next item. Height is the cell height.
pub(crate) fn content_dip(mode: Mode) -> i32 {
    match mode {
        Mode::Small => 308,
        Mode::Medium => 74,
        Mode::Large => 105,
        Mode::ExtraLarge => 271,
        Mode::Details => 0,
    }
}

/// How many label lines the cell draws. Small is one. Medium and up are two.
pub(crate) fn label_lines(mode: Mode) -> u8 {
    if matches!(mode, Mode::Medium | Mode::Large | Mode::ExtraLarge) { 2 } else { 1 }
}

/// Large-icon tile plate. Light Explorer draws the 96 px white tile for a file
/// icon such as `.txt`. The dark list does not. A folder has no plate. A
/// photographic thumbnail is the picture itself, so it has no plate either.
/// A big glyph that fills the 96 px box (a `noext` generic page, an `.exe`'s
/// own icon) is not a centred small glyph, so [`draw_plate`] leaves it
/// without a plate too.
///
/// This is the folder/thumbnail half of the rule; [`draw_plate`] adds the
/// glyph size.
pub(crate) fn large_tile_has_frame(is_folder: bool, has_thumbnail: bool) -> bool {
    !is_folder && !has_thumbnail
}

/// Whether the large-icon white plate is drawn. Light Explorer paints it behind
/// an unselected file icon only: a selected tile is filled with the selection
/// colour and the icon sits directly on it, with no plate and no edge.
/// The dark list never paints it. A `.txt` (and the same centred document
/// glyph) sits on the dark background, in large, medium, small, and details.
/// A large glyph (a 256 px picture scaled to fill the box) gets no plate; a
/// small glyph centred in the box does, in the light theme only.
pub(crate) fn draw_plate(shell_icon: i32, dir: bool, has_thumb: bool, look: RowLook, small_glyph: bool, dark: bool) -> bool {
    !dark && shell_icon == 96 && small_glyph && large_tile_has_frame(dir, has_thumb) && !row_selected(look)
}

/// Top-left of the square icon box. The box is `icon` px on a side and starts `pad` below the cell.
pub(crate) fn icon_box_origin(cell_x: i32, cell_y: i32, cell_w: i32, pad: i32, icon: i32) -> (i32, i32) {
    let icon = icon.max(1);
    (cell_x + (cell_w - icon) / 2, cell_y.saturating_add(pad.max(0)))
}

/// Where the name starts. The icon box has a fixed height, so this does not
/// depend on the bitmap that is centred inside the box.
pub(crate) fn label_top(cell_y: i32, pad: i32, icon: i32, gap: i32) -> i32 {
    cell_y.saturating_add(pad.max(0)).saturating_add(icon.max(0)).saturating_add(gap)
}

/// Large view: Explorer's 96 px icon box starts 2 px below the selection top and the label
/// box starts 1 px above the bottom of that box (measured at 96 DPI).
pub(crate) const LARGE_ICON_TOP_PAD_DIP: i32 = 2;
pub(crate) const LARGE_LABEL_GAP_DIP: i32 = -1;

/// `(top pad, icon-to-label gap)` in px for a grid cell that stacks icon over label.
/// `shell_icon` is the icon edge at 96 DPI. Explorer drops the Large and Medium icon box 2 DIP below the
/// selection top and keeps the label line where it was: 1 DIP inside the Large box, flush under the Medium one.
pub(crate) fn icon_pad_gap_px(shell_icon: i32, dpi: i32) -> (i32, i32) {
    if shell_icon == 96 {
        (px(dpi, LARGE_ICON_TOP_PAD_DIP), -px(dpi, -LARGE_LABEL_GAP_DIP))
    } else if shell_icon == 48 {
        (px(dpi, LARGE_ICON_TOP_PAD_DIP), 0)
    } else {
        (0, px(dpi, ICON_LABEL_GAP_DIP).max(1))
    }
}

/// Horizontal inset of the label layout on each side, so DirectWrite wraps where `name_lines`
/// (and Explorer) do. Only Medium (48) and Large (96) wrap their labels.
pub(crate) fn label_inset_px(shell_icon: i32, dpi: i32) -> i32 {
    if matches!(shell_icon, 48 | 96) { px(dpi, WRAP_SLACK_DIP) / 2 } else { 0 }
}

/// Height of the selection/hover rectangle of an icon cell: Explorer's item is one pixel
/// shorter than the row step.
pub(crate) fn cell_box_h(pitch: i32) -> i32 {
    (pitch - 1).max(1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Grid {
    pub columns: usize,
    pub rows: usize,
    pub cell_w: i32,
    pub cell_h: i32,
    pub icon: i32,
    pub lines: u8,
    pub count: usize,
    pub origin_x: i32,
    pub origin_y: i32,
    /// Selection and label width. Left-aligned in the cell, no wider than `cell_w`.
    pub content_w: i32,
}

/// Columns from the client width. A window narrower than one cell still has one column.
/// `rows` is `ceil(count / columns)`. Resize uses this again; the folder is not re-read.
/// Pixels between the native client edge and Explorer's DirectUI list (left/top; the right edge matches).
pub(crate) const DUI_INSET_PX: i32 = 1;

pub(crate) fn layout(mode: Mode, dpi: i32, client_w: i32, count: usize) -> Grid {
    let (w_dip, h_dip) = cell_dip(mode);
    let cell_h = px(dpi, h_dip).max(1);
    let icon_view = mode.is_icon();
    // Explorer's DirectUI list sits one pixel inside the shell view: the first tile starts one
    // pixel further in and the usable width is two pixels narrower than the native client.
    let inset = if icon_view { DUI_INSET_PX } else { 0 };
    let origin_x = if icon_view { px(dpi, GRID_ORIGIN_X_DIP) + inset } else { 0 };
    let origin_y = if icon_view { px(dpi, GRID_ORIGIN_Y_DIP) + inset } else { 0 };
    let usable_w = client_w - inset;
    let (columns, cell_w) = if matches!(mode, Mode::Medium | Mode::Large) {
        icon_columns(usable_w, origin_x, px(dpi, w_dip).max(1))
    } else {
        let cell_w = px(dpi, w_dip).max(1);
        let inner = usable_w.saturating_sub(origin_x);
        let columns = if usable_w <= 0 || inner <= 0 { 1 } else { (inner / cell_w).max(1) as usize };
        (columns, cell_w)
    };
    let rows = if count == 0 { 0 } else { count.div_ceil(columns) };
    let content_w = px(dpi, content_dip(mode)).clamp(1, cell_w);
    Grid { columns, rows, cell_w, cell_h, icon: px(dpi, mode.icon_dip()).max(1), lines: label_lines(mode), count, origin_x, origin_y, content_w }
}

pub(crate) fn cell_of(index: usize, columns: usize) -> (usize, usize) {
    let columns = columns.max(1);
    (index / columns, index % columns)
}

pub(crate) fn index_of(row: usize, col: usize, columns: usize) -> usize {
    row.saturating_mul(columns.max(1)).saturating_add(col)
}

/// Fully visible grid rows. At least one, matching the details page size.
#[allow(dead_code)] // uniform helper kept for tests; the window uses [`Rows`]
pub(crate) fn full_rows(body_h: i32, cell_h: i32) -> usize {
    if cell_h <= 0 { 1 } else { (body_h.max(0) / cell_h).max(1) as usize }
}

/// Rows a scrollbar page and a wheel "one screen" move. One full cell row stays on screen
/// when the body is taller than a cell, so the scroll can blit that row. Keyboard Page Up
/// and Page Down use [`full_rows`] instead, matching the fully visible page.
#[allow(dead_code)] // uniform helper kept for tests; the window uses [`Rows::full_from`]
pub(crate) fn page_step(body_h: i32, cell_h: i32) -> usize {
    let full = full_rows(body_h, cell_h);
    if cell_h <= 0 || body_h <= cell_h {
        return 1;
    }
    let shift = (full as i32).saturating_mul(cell_h);
    if body_h.saturating_sub(shift) >= cell_h { full } else { full.saturating_sub(1).max(1) }
}

/// Items `[start, end)` whose cells intersect the body. `top` is the first visible item, aligned to a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Range {
    pub start: usize,
    pub end: usize,
    pub row: usize,
    pub rows: usize,
}

pub(crate) fn visible_range(top: usize, body_h: i32, cell_h: i32, columns: usize, count: usize) -> Range {
    let columns = columns.max(1);
    if count == 0 || cell_h <= 0 || body_h <= 0 {
        let start = (top / columns * columns).min(count);
        return Range { start, end: start, row: start / columns, rows: 0 };
    }
    let row = (top / columns).min(count.div_ceil(columns).saturating_sub(1));
    let rows = (body_h as usize).div_ceil(cell_h as usize);
    let start = row.saturating_mul(columns).min(count);
    let end = row.saturating_add(rows).saturating_mul(columns).min(count);
    Range { start, end, row, rows }
}

/// First visible item after a mode change or a resize, so `focus` stays on screen.
#[allow(dead_code)] // uniform helper kept for tests; the window uses [`Rows::reveal_item`]
pub(crate) fn top_for_focus(focus: usize, count: usize, columns: usize, page_rows: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let columns = columns.max(1);
    let grid_rows = count.div_ceil(columns);
    let page = page_rows.max(1).min(grid_rows.max(1));
    let focus_row = focus.min(count - 1) / columns;
    let top_row = reveal(focus_row, focus_row, page, grid_rows);
    top_row.saturating_mul(columns)
}

/// Scroll `top` so `focus` is inside the page, then snap to a row start.
pub(crate) fn reveal_top(focus: usize, top: usize, count: usize, columns: usize, page_rows: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let columns = columns.max(1);
    let grid_rows = count.div_ceil(columns);
    let page = page_rows.max(1).min(grid_rows.max(1));
    let focus_row = focus.min(count - 1) / columns;
    let top_row = reveal(focus_row, top / columns, page, grid_rows);
    top_row.saturating_mul(columns)
}

/// Keep the same first item across a reflow, then bring `focus` back if the new columns hid it.
#[allow(dead_code)] // uniform helper kept for tests; the window clamps through [`Rows`]
pub(crate) fn reflow_top(old_top: usize, focus: usize, count: usize, columns: usize, page_rows: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let columns = columns.max(1);
    let page = page_rows.max(1);
    let page_items = page.saturating_mul(columns);
    let start = old_top.min(count - 1);
    let mut top = (start / columns) * columns;
    let focus = focus.min(count - 1);
    if focus < top || focus >= top.saturating_add(page_items) {
        top = top_for_focus(focus, count, columns, page);
    }
    let grid_rows = count.div_ceil(columns);
    let max_row = grid_rows.saturating_sub(page.min(grid_rows.max(1)));
    top.min(max_row.saturating_mul(columns))
}

/// Snap a scroll position to a row and keep the last page from running past the end.
#[allow(dead_code)] // uniform helper kept for tests; the window uses [`Rows::clamp_top`]
pub(crate) fn clamp_top(top: usize, count: usize, columns: usize, page_rows: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let columns = columns.max(1);
    let grid_rows = count.div_ceil(columns).max(1);
    let page = page_rows.max(1).min(grid_rows);
    let max_row = grid_rows.saturating_sub(page);
    let row = (top / columns).min(max_row);
    row * columns
}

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

pub(crate) fn move_item(focus: usize, top: usize, count: usize, columns: usize, page_rows: usize, step: Step) -> usize {
    if count == 0 {
        return 0;
    }
    let columns = columns.max(1);
    let last = count - 1;
    let focus = focus.min(last);
    match step {
        Step::Left => focus.saturating_sub(1),
        Step::Right => (focus + 1).min(last),
        Step::Up => focus.saturating_sub(columns),
        Step::Down => (focus + columns).min(last),
        Step::PageUp => page_item(focus, top, count, columns, page_rows, false),
        Step::PageDown => page_item(focus, top, count, columns, page_rows, true),
        Step::Home => 0,
        Step::End => last,
    }
}

/// Icon Page Up / Page Down. `full_rows` is fully visible grid rows. The column is kept.
/// The first press lands on that edge row. The next press scrolls one page of rows.
pub(crate) fn page_item(focus: usize, top: usize, count: usize, columns: usize, full_rows: usize, down: bool) -> usize {
    if count == 0 {
        return 0;
    }
    let columns = columns.max(1);
    let full = full_rows.max(1);
    let last = count - 1;
    let focus = focus.min(last);
    let grid_rows = count.div_ceil(columns);
    let top_row = (top / columns).min(grid_rows - 1);
    let focus_row = focus / columns;
    let col = focus % columns;
    let max_top_row = grid_rows.saturating_sub(full.min(grid_rows));
    let edge_row = top_row.saturating_add(full - 1).min(grid_rows - 1);
    // One grid row stays, matching details: the old edge row becomes the new top row.
    let span = full.saturating_sub(1).max(1);
    let dest_row = if down {
        if focus_row < edge_row {
            edge_row
        } else if top_row >= max_top_row {
            grid_rows - 1
        } else {
            let new_top = top_row.saturating_add(span).min(max_top_row);
            new_top.saturating_add(full - 1).min(grid_rows - 1)
        }
    } else if focus_row != top_row {
        top_row
    } else {
        top_row.saturating_sub(span)
    };
    item_on_row(dest_row, col, columns, count)
}

fn item_on_row(row: usize, col: usize, columns: usize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let columns = columns.max(1);
    let grid_rows = count.div_ceil(columns).max(1);
    let row = row.min(grid_rows - 1);
    let start = row.saturating_mul(columns);
    let len = (count - start).min(columns).max(1);
    start + col.min(len - 1)
}

pub(crate) fn hit_cell(x: i32, y: i32, top: usize, g: &Grid) -> Option<usize> {
    if g.cell_w <= 0 || g.cell_h <= 0 || g.count == 0 || g.columns == 0 {
        return None;
    }
    let x = x.saturating_sub(g.origin_x);
    let y = y.saturating_sub(g.origin_y);
    if x < 0 || y < 0 {
        return None;
    }
    let col = (x / g.cell_w) as usize;
    if col >= g.columns {
        return None;
    }
    let row = (top / g.columns).saturating_add((y / g.cell_h) as usize);
    let index = index_of(row, col, g.columns);
    (index < g.count).then_some(index)
}

/// Cell body clipped to the client. `None` when the item is scrolled off.
#[allow(dead_code)] // uniform helper kept for tests; the window uses [`Rows::cell_rect`]
pub(crate) fn cell_rect(index: usize, top: usize, g: &Grid, client_w: i32, client_h: i32) -> Option<PxRect> {
    if g.columns == 0 || g.cell_w <= 0 || g.cell_h <= 0 || client_w <= 0 || client_h <= 0 || index >= g.count {
        return None;
    }
    let (row, col) = cell_of(index, g.columns);
    let top_row = top / g.columns;
    if row < top_row {
        return None;
    }
    let y = g.origin_y + (row - top_row) as i32 * g.cell_h;
    if y >= client_h {
        return None;
    }
    let x = g.origin_x + col as i32 * g.cell_w;
    if x >= client_w {
        return None;
    }
    let bottom = y.saturating_add(g.cell_h).min(client_h);
    let right = x.saturating_add(g.cell_w).min(client_w);
    (bottom > y && right > x).then_some(PxRect { left: x, top: y, right, bottom })
}

/// Invalidate box for one cell. Grown by about 2 DIP so the rounded fill is not clipped.
#[allow(dead_code)] // uniform helper kept for tests; the window inflates [`Rows::cell_rect`]
pub(crate) fn dirty_rect(index: usize, top: usize, g: &Grid, client_w: i32, client_h: i32, inflate: i32) -> Option<PxRect> {
    let body = cell_rect(index, top, g, client_w, client_h)?;
    inflate_rect(body, client_w, client_h, inflate)
}

/// Geometric cell of `index`, including a slot past `count`.
/// `cell_rect` refuses those so a paint cannot draw an item there. This rect is only for clearing one.
pub(crate) fn slot_rect(index: usize, top: usize, columns: usize, cell_w: i32, cell_h: i32, client_w: i32, client_h: i32) -> Option<PxRect> {
    let columns = columns.max(1);
    if cell_w <= 0 || cell_h <= 0 || client_w <= 0 || client_h <= 0 {
        return None;
    }
    let (row, col) = cell_of(index, columns);
    let top_row = top / columns;
    if row < top_row || col >= columns {
        return None;
    }
    let y = (row - top_row) as i32 * cell_h;
    if y >= client_h {
        return None;
    }
    let x = col as i32 * cell_w;
    if x >= client_w {
        return None;
    }
    let bottom = y.saturating_add(cell_h).min(client_h);
    let right = x.saturating_add(cell_w).min(client_w);
    (bottom > y && right > x).then_some(PxRect { left: x, top: y, right, bottom })
}

/// Same inflate as `dirty_rect`, for a slot that no longer holds an item.
pub(crate) fn slot_dirty(index: usize, top: usize, columns: usize, cell_w: i32, cell_h: i32, client_w: i32, client_h: i32, inflate: i32) -> Option<PxRect> {
    inflate_rect(slot_rect(index, top, columns, cell_w, cell_h, client_w, client_h)?, client_w, client_h, inflate)
}

fn inflate_rect(body: PxRect, client_w: i32, client_h: i32, inflate: i32) -> Option<PxRect> {
    let inf = inflate.max(0);
    let top = body.top.saturating_sub(inf).max(0);
    let bottom = body.bottom.saturating_add(inf).min(client_h);
    if bottom <= top {
        return None;
    }
    Some(PxRect {
        left: body.left.saturating_sub(inf),
        top,
        right: body.right.saturating_add(inf).min(client_w.saturating_add(inf)),
        bottom,
    })
}

/// Item indexes that were on screen and are past `new_count`.
/// A paint fills these slots with the list background and does not draw an item in them.
/// `columns` is 1 for a details or list row.
pub(crate) fn vacated(old_count: usize, new_count: usize, top: usize, columns: usize, body_h: i32, cell_h: i32) -> Vec<usize> {
    if new_count >= old_count {
        return Vec::new();
    }
    let seen = visible_range(top, body_h, cell_h, columns, old_count);
    (new_count.max(seen.start)..old_count.min(seen.end)).collect()
}

/// Items next to a vacated slot. A 2 DIP inflate overlaps them, so they are redrawn with the clear.
pub(crate) fn adjacent(index: usize, columns: usize, count: usize) -> Vec<usize> {
    let columns = columns.max(1);
    if count == 0 {
        return Vec::new();
    }
    let (row, col) = cell_of(index, columns);
    let mut out = Vec::new();
    for dr in -1isize..=1 {
        for dc in -1isize..=1 {
            if dr == 0 && dc == 0 {
                continue;
            }
            let r = row as isize + dr;
            let c = col as isize + dc;
            if r < 0 || c < 0 || c as usize >= columns {
                continue;
            }
            let item = index_of(r as usize, c as usize, columns);
            if item < count {
                out.push(item);
            }
        }
    }
    out
}

/// Pixel shift of a vertical scroll, when both ends sit on a row boundary.
/// `None` means the scroll is not a whole number of grid rows.
#[allow(dead_code)] // uniform helper kept for tests; variable rows use [`Rows::delta_px`]
pub(crate) fn row_delta_px(old_top: usize, new_top: usize, columns: usize, cell_h: i32) -> Option<i32> {
    let columns = columns.max(1);
    if cell_h <= 0 || old_top % columns != 0 || new_top % columns != 0 {
        return None;
    }
    let rows = new_top as i32 / columns as i32 - old_top as i32 / columns as i32;
    Some(rows.saturating_mul(cell_h))
}

/// Icon-view scroll. The header height is 0. A page, a jump, or an unaligned top is a full paint.
#[allow(dead_code)] // uniform helper kept for tests; the window uses [`scroll_delta_rows`]
pub(crate) fn scroll_delta(old_top: usize, new_top: usize, columns: usize, cell_h: i32, client_w: i32, client_h: i32, inflate: i32, force: Option<FullReason>) -> ScrollPaint {
    let Some(delta_px) = row_delta_px(old_top, new_top, columns, cell_h) else {
        return ScrollPaint::Full(FullReason::Unaligned);
    };
    let view = ScrollBox { row_h: cell_h, header_h: 0, client_w, client_h, inflate };
    scroll_paint(delta_px, view, force)
}

/// Fully visible uniform rows under the top inset. Zero when the body is shorter than one cell.
///
/// `body_h` is the list client. The first row starts at `origin_y`, so a grid whose
/// content is `origin_y + rows * cell_h` fits when this is at least `rows`.
#[allow(dead_code)] // exercised by unit tests; the window asks [`Rows`]
pub(crate) fn rows_fit(body_h: i32, origin_y: i32, cell_h: i32) -> usize {
    if cell_h <= 0 {
        return 1;
    }
    let usable = body_h.saturating_sub(origin_y.max(0));
    (usable / cell_h).max(0) as usize
}

/// First row the scrollbar may sit on. Zero when every row fits in the body.
#[allow(dead_code)] // exercised by unit tests; the window asks [`Rows::max_top`]
pub(crate) fn max_scroll_row(grid_rows: usize, body_h: i32, origin_y: i32, cell_h: i32) -> usize {
    if grid_rows == 0 || cell_h <= 0 {
        return 0;
    }
    let content = origin_y.max(0).saturating_add((grid_rows as i32).saturating_mul(cell_h));
    if content <= body_h {
        return 0;
    }
    let fit = rows_fit(body_h, origin_y, cell_h).max(1).min(grid_rows);
    grid_rows.saturating_sub(fit)
}

/// Band under the last painted row. The blit leaves this strip stale unless a paint fills it.
pub(crate) fn tail_strip(content_bottom: i32, client_w: i32, client_h: i32) -> Option<PxRect> {
    if client_w <= 0 || client_h <= 0 {
        return None;
    }
    let top = content_bottom.max(0);
    if top >= client_h {
        return None;
    }
    Some(PxRect { left: 0, top, right: client_w, bottom: client_h })
}

/// Segoe UI 9 pt advances at 96 DPI, in 1/64 px, for bytes 32..=126.
/// Non-ASCII names use a 12 px em. The whole folder is estimated with this table.
/// DirectWrite is not called, so a 100k list does not stall on text layout, and a
/// scroll cannot change a row's height. A name within a few pixels of the box may
/// disagree with Explorer; the sample's wrapped names are on the far side of that.
const ASCII_ADVANCE_64: [u16; 95] = [
    210, 218, 301, 454, 414, 628, 615, 177, 232, 232, 320, 525, 166, 307, 166, 299,
    414, 414, 414, 414, 414, 414, 414, 414, 414, 414, 166, 166, 525, 525, 525, 344,
    733, 495, 440, 476, 538, 388, 375, 527, 545, 204, 274, 445, 362, 690, 575, 579,
    430, 579, 459, 408, 402, 528, 477, 717, 453, 425, 438, 232, 291, 232, 525, 319,
    206, 391, 451, 355, 452, 402, 240, 452, 435, 186, 186, 382, 186, 662, 435, 450,
    451, 452, 267, 326, 260, 435, 368, 555, 352, 372, 347, 232, 184, 232, 525,
];
/// The hosted label wraps narrower than its selection box. Fitted to Explorer on
/// "wd wd ...txt" names: Large (105 px) fits 4 words per line, Medium (74 px) fits 3.
/// "한글 문서.txt" is 67.5 px and still two lines in the 74 px medium content box.
const WRAP_SLACK_DIP: i32 = 18;
const CJK_ADVANCE_DIP: i32 = 12;

/// Estimated label width in physical pixels. `units` is the name paint draws.
pub(crate) fn text_width_px(units: &[u16], dpi: i32) -> i32 {
    let scale = dpi.max(96);
    let mut acc: i32 = 0;
    let mut i = 0;
    while i < units.len() {
        let unit = units[i];
        if (0xD800..=0xDBFF).contains(&unit) {
            acc = acc.saturating_add(CJK_ADVANCE_DIP * 64 * scale / 96);
            i += 1;
            if i < units.len() && (0xDC00..=0xDFFF).contains(&units[i]) {
                i += 1;
            }
            continue;
        }
        if (32..127).contains(&unit) {
            acc = acc.saturating_add(ASCII_ADVANCE_64[(unit - 32) as usize] as i32 * scale / 96);
        } else if unit >= 128 {
            acc = acc.saturating_add(CJK_ADVANCE_DIP * 64 * scale / 96);
        }
        i += 1;
    }
    (acc.saturating_add(32)) / 64
}

/// Advance of one UTF-16 unit in 1/64 px, as `text_width_px` counts it.
fn unit_advance_64(unit: u16, scale: i32) -> i32 {
    if (32..127).contains(&unit) {
        ASCII_ADVANCE_64[(unit - 32) as usize] as i32 * scale / 96
    } else if unit >= 128 {
        CJK_ADVANCE_DIP * 64 * scale / 96
    } else {
        0
    }
}

/// Wrapped label lines, `1..=LABEL_LINES_MAX`, by a greedy word wrap. A line may break
/// after a space or '-' and around any non-ASCII character; a word wider than a whole
/// line is split at the character that overflows. Names past four lines stay at four.
pub(crate) fn name_lines(units: &[u16], content_w: i32, dpi: i32) -> u8 {
    if content_w <= 0 {
        return 1;
    }
    let scale = dpi.max(96);
    // `text_width_px` rounds half up, so a line fits while its 1/64 px width is <= limit.
    let limit = content_w.saturating_sub(px(dpi, WRAP_SLACK_DIP)).max(1).saturating_mul(64).saturating_add(31);
    let (mut lines, mut line_w, mut word_w) = (1u8, 0i32, 0i32);
    let mut i = 0;
    while i < units.len() {
        let unit = units[i];
        i += 1;
        if (0xD800..=0xDBFF).contains(&unit) && i < units.len() && (0xDC00..=0xDFFF).contains(&units[i]) {
            i += 1;
        }
        let wide = unit >= 128;
        let advance = unit_advance_64(unit, scale);
        if unit == 32 {
            line_w = line_w.saturating_add(advance);
            word_w = 0;
            continue;
        }
        if wide {
            word_w = 0;
        }
        if line_w.saturating_add(advance) > limit {
            line_w = if line_w > word_w { word_w.saturating_add(advance) } else { advance };
            word_w = line_w;
            lines += 1;
            if lines >= LABEL_LINES_MAX {
                return LABEL_LINES_MAX;
            }
        } else {
            line_w = line_w.saturating_add(advance);
            word_w = word_w.saturating_add(advance);
        }
        if wide || unit == u16::from(b'-') {
            word_w = 0;
        }
    }
    lines
}

/// Variable-height icon grid. `top_of[row]` is the y of that row under the origin.
/// `top_of` ends with the sum, so its length is `grid rows + 1`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Rows {
    pub columns: usize,
    pub count: usize,
    pub origin_x: i32,
    pub origin_y: i32,
    pub cell_w: i32,
    pub content_w: i32,
    pub icon: i32,
    pub short_h: i32,
    pub tall_h: i32,
    pub top_of: Vec<i32>,
}

impl Rows {
    pub(crate) fn grid_rows(&self) -> usize {
        self.top_of.len().saturating_sub(1)
    }

    pub(crate) fn uniform(&self) -> bool {
        self.short_h == self.tall_h
    }

    pub(crate) fn content_h(&self) -> i32 {
        self.origin_y.saturating_add(*self.top_of.last().unwrap_or(&0))
    }

    pub(crate) fn fits(&self, body_h: i32) -> bool {
        self.count == 0 || self.content_h() <= body_h
    }

    pub(crate) fn row_h(&self, row: usize) -> i32 {
        let n = self.grid_rows();
        if row >= n {
            return self.short_h.max(1);
        }
        self.top_of[row + 1].saturating_sub(self.top_of[row]).max(1)
    }

    pub(crate) fn row_lines(&self, row: usize) -> u8 {
        if self.uniform() {
            return 1;
        }
        lines_for_height(self.short_h, self.tall_h, self.row_h(row))
    }

    /// Client y of `row` when `top_row` is the first row on screen.
    pub(crate) fn screen_y(&self, row: usize, top_row: usize) -> i32 {
        let n = self.grid_rows();
        let top_row = top_row.min(n.saturating_sub(1));
        let base = self.top_of.get(top_row).copied().unwrap_or(0);
        let y = self.top_of.get(row).copied().unwrap_or(0);
        self.origin_y + y - base
    }

    pub(crate) fn full_from(&self, top_row: usize, body_h: i32) -> usize {
        let n = self.grid_rows();
        if n == 0 {
            return 1;
        }
        let top_row = top_row.min(n - 1);
        let mut count = 0usize;
        while top_row + count < n {
            let bottom = self.screen_y(top_row + count, top_row).saturating_add(self.row_h(top_row + count));
            if bottom > body_h {
                break;
            }
            count += 1;
        }
        count.max(1)
    }

    pub(crate) fn max_top(&self, body_h: i32) -> usize {
        let n = self.grid_rows();
        if n == 0 || self.content_h() <= body_h {
            return 0;
        }
        let mut lo = 0usize;
        let mut hi = n - 1;
        while lo < hi {
            let mid = (lo + hi) / 2;
            let bottom = self.origin_y.saturating_add(self.top_of[n] - self.top_of[mid]);
            if bottom <= body_h { hi = mid } else { lo = mid + 1 }
        }
        lo
    }

    pub(crate) fn clamp_top(&self, top: usize, body_h: i32) -> usize {
        let columns = self.columns.max(1);
        if self.count == 0 {
            return 0;
        }
        let row = (top / columns).min(self.max_top(body_h));
        row * columns
    }

    pub(crate) fn reveal_item(&self, focus: usize, top: usize, body_h: i32) -> usize {
        if self.count == 0 {
            return 0;
        }
        let columns = self.columns.max(1);
        let n = self.grid_rows().max(1);
        let focus_row = focus.min(self.count - 1) / columns;
        let mut top_row = (top / columns).min(n - 1);
        if focus_row < top_row {
            top_row = focus_row;
        }
        while top_row < focus_row {
            let bottom = self.screen_y(focus_row, top_row).saturating_add(self.row_h(focus_row));
            if bottom <= body_h {
                break;
            }
            top_row += 1;
        }
        self.clamp_top(top_row * columns, body_h)
    }

    pub(crate) fn page_item(&self, focus: usize, top: usize, body_h: i32, down: bool) -> usize {
        if self.count == 0 {
            return 0;
        }
        let columns = self.columns.max(1);
        let last = self.count - 1;
        let focus = focus.min(last);
        let n = self.grid_rows().max(1);
        let top_row = (top / columns).min(n - 1);
        let focus_row = focus / columns;
        let col = focus % columns;
        let full = self.full_from(top_row, body_h).max(1);
        let max_top_row = self.max_top(body_h);
        let edge_row = top_row.saturating_add(full - 1).min(n - 1);
        let span = full.saturating_sub(1).max(1);
        let dest_row = if down {
            if focus_row < edge_row {
                edge_row
            } else if top_row >= max_top_row {
                n - 1
            } else {
                let new_top = top_row.saturating_add(span).min(max_top_row);
                let new_full = self.full_from(new_top, body_h).max(1);
                new_top.saturating_add(new_full - 1).min(n - 1)
            }
        } else if focus_row != top_row {
            top_row
        } else {
            self.page_back(top_row, body_h)
        };
        item_on_row(dest_row, col, columns, self.count)
    }

    fn page_back(&self, top_row: usize, body_h: i32) -> usize {
        if top_row == 0 {
            return 0;
        }
        let usable = body_h.saturating_sub(self.origin_y.max(0)).max(0);
        let mut row = top_row;
        let mut used = self.row_h(top_row);
        while row > 0 {
            let prev = self.row_h(row - 1);
            if used.saturating_add(prev) > usable {
                break;
            }
            used = used.saturating_add(prev);
            row -= 1;
        }
        row
    }

    pub(crate) fn hit(&self, x: i32, y: i32, top: usize) -> Option<usize> {
        if self.count == 0 || self.cell_w <= 0 || self.grid_rows() == 0 {
            return None;
        }
        let columns = self.columns.max(1);
        let x = x.saturating_sub(self.origin_x);
        if x < 0 || y < self.origin_y {
            return None;
        }
        let col = (x / self.cell_w) as usize;
        if col >= columns {
            return None;
        }
        let n = self.grid_rows();
        let top_row = (top / columns).min(n - 1);
        let local = y - self.origin_y + self.top_of[top_row];
        let total = self.top_of[n];
        if local < self.top_of[top_row] || local >= total {
            return None;
        }
        let mut lo = top_row;
        let mut hi = n;
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if self.top_of[mid] <= local { lo = mid } else { hi = mid }
        }
        let index = lo * columns + col;
        (index < self.count).then_some(index)
    }

    pub(crate) fn cell_rect(&self, index: usize, top: usize, client_w: i32, client_h: i32) -> Option<PxRect> {
        if index >= self.count || self.cell_w <= 0 || client_w <= 0 || client_h <= 0 {
            return None;
        }
        let columns = self.columns.max(1);
        let row = index / columns;
        let col = index % columns;
        let top_row = top / columns;
        if row < top_row {
            return None;
        }
        let y = self.screen_y(row, top_row);
        if y >= client_h {
            return None;
        }
        let x = self.origin_x + col as i32 * self.cell_w;
        if x >= client_w {
            return None;
        }
        let bottom = y.saturating_add(self.row_h(row)).min(client_h);
        let right = x.saturating_add(self.cell_w).min(client_w);
        (bottom > y && right > x).then_some(PxRect { left: x, top: y, right, bottom })
    }

    pub(crate) fn visible(&self, top: usize, body_h: i32) -> Range {
        let columns = self.columns.max(1);
        let n = self.grid_rows();
        if self.count == 0 || n == 0 || body_h <= 0 {
            let start = (top / columns * columns).min(self.count);
            return Range { start, end: start, row: start / columns, rows: 0 };
        }
        let top_row = (top / columns).min(n - 1);
        let mut rows = 0usize;
        while top_row + rows < n {
            if self.screen_y(top_row + rows, top_row) >= body_h {
                break;
            }
            rows += 1;
        }
        let start = top_row * columns;
        let end = top_row.saturating_add(rows).saturating_mul(columns).min(self.count);
        Range { start, end, row: top_row, rows }
    }

    pub(crate) fn tail(&self, top: usize, body_h: i32, client_w: i32) -> Option<PxRect> {
        let n = self.grid_rows();
        if n == 0 {
            return tail_strip(self.origin_y, client_w, body_h);
        }
        let columns = self.columns.max(1);
        let top_row = (top / columns).min(n - 1);
        let last = n - 1;
        let bottom = self.screen_y(last, top_row).saturating_add(self.row_h(last));
        tail_strip(bottom, client_w, body_h)
    }

    pub(crate) fn head(&self, client_w: i32) -> Option<PxRect> {
        if self.origin_y <= 0 || client_w <= 0 {
            return None;
        }
        Some(PxRect { left: 0, top: 0, right: client_w, bottom: self.origin_y })
    }

    /// Pixel shift of a row-aligned scroll. `None` when the tops are not on a row.
    pub(crate) fn delta_px(&self, old_top: usize, new_top: usize) -> Option<i32> {
        let columns = self.columns.max(1);
        if old_top % columns != 0 || new_top % columns != 0 {
            return None;
        }
        let old_row = old_top / columns;
        let new_row = new_top / columns;
        let old_y = self.top_of.get(old_row).copied()?;
        let new_y = self.top_of.get(new_row).copied()?;
        Some(new_y.saturating_sub(old_y))
    }
}

/// Height of a row whose longest label has `lines` lines: `short_h` for one line,
/// `tall_h` for [`LABEL_LINES_MAX`], an equal step per line between.
pub(crate) fn row_height_for(short_h: i32, tall_h: i32, lines: u8) -> i32 {
    let extra = i32::from(lines.clamp(1, LABEL_LINES_MAX)) - 1;
    let span = i32::from(LABEL_LINES_MAX) - 1;
    short_h.saturating_add(tall_h.saturating_sub(short_h).saturating_mul(extra) / span)
}

/// Inverse of [`row_height_for`], rounded to the nearest line count.
pub(crate) fn lines_for_height(short_h: i32, tall_h: i32, h: i32) -> u8 {
    let span = tall_h - short_h;
    if span <= 0 || h <= short_h {
        return 1;
    }
    let steps = i32::from(LABEL_LINES_MAX) - 1;
    let extra = ((h - short_h) * steps + span / 2) / span;
    (extra + 1).clamp(1, i32::from(LABEL_LINES_MAX)) as u8
}

/// One icon grid. `line_of` is the wrapped line count of that item's name (1..=4). A fixed pitch ignores it.
/// The scan is a width estimate, not a text layout, so it stays cheap for a large folder.
pub(crate) fn build_rows(columns: usize, count: usize, origin_x: i32, origin_y: i32, cell_w: i32, content_w: i32, icon: i32, short_h: i32, tall_h: i32, mut line_of: impl FnMut(usize) -> u8) -> Rows {
    let columns = columns.max(1);
    let short_h = short_h.max(1);
    let tall_h = tall_h.max(short_h);
    let rows_n = if count == 0 { 0 } else { count.div_ceil(columns) };
    let mut top_of = Vec::with_capacity(rows_n + 1);
    top_of.push(0);
    let mut y = 0i32;
    for row in 0..rows_n {
        let start = row * columns;
        let end = (start + columns).min(count);
        let mut lines = 1u8;
        if short_h != tall_h {
            for index in start..end {
                lines = lines.max(line_of(index));
                if lines >= LABEL_LINES_MAX {
                    break;
                }
            }
        }
        y = y.saturating_add(row_height_for(short_h, tall_h, lines));
        top_of.push(y);
    }
    Rows { columns, count, origin_x, origin_y, cell_w, content_w, icon, short_h, tall_h, top_of }
}

pub(crate) fn rows_from_grid(grid: &Grid, mode: Mode, dpi: i32, line_of: impl FnMut(usize) -> u8) -> Rows {
    let (short_h, tall_h) = {
        let (s, t) = row_pitch_dip(mode);
        (px(dpi, s).max(1), px(dpi, t).max(1))
    };
    build_rows(grid.columns, grid.count, grid.origin_x, grid.origin_y, grid.cell_w, grid.content_w, grid.icon, short_h, tall_h, line_of)
}

/// Scroll paint for a variable grid. Mixed row heights cannot reuse one pitch, so they repaint.
pub(crate) fn scroll_delta_rows(rows: &Rows, old_top: usize, new_top: usize, client_w: i32, client_h: i32, inflate: i32, force: Option<FullReason>) -> ScrollPaint {
    if !rows.uniform() {
        if force.is_some() || old_top != new_top {
            return ScrollPaint::Full(force.unwrap_or(FullReason::Unaligned));
        }
    }
    let Some(delta) = rows.delta_px(old_top, new_top) else {
        return ScrollPaint::Full(FullReason::Unaligned);
    };
    let pitch = rows.short_h.max(1);
    if delta != 0 && delta.abs() % pitch != 0 {
        return ScrollPaint::Full(FullReason::Unaligned);
    }
    let view = ScrollBox { row_h: pitch, header_h: 0, client_w, client_h, inflate };
    scroll_paint(delta, view, force)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_and_rows_follow_width_and_dpi() {
        let small = layout(Mode::Small, 96, 800, 10);
        assert_eq!((small.cell_w, small.cell_h, small.icon), (308, 21, 16));
        assert_eq!(small.origin_x, 15);
        assert_eq!((800 - 1 - 15) / 308, 2);
        assert_eq!(small.columns, 2);
        assert_eq!(small.rows, 5);
        assert_eq!(layout(Mode::Small, 96, 179, 10).columns, 1);
        assert_eq!(layout(Mode::Small, 96, 360, 1).rows, 1);
        assert_eq!(layout(Mode::Small, 96, 360, 0).rows, 0);

        let medium = layout(Mode::Medium, 96, 800, 20);
        // Usable 786, minimum 75 → 10 columns, pitch 78.
        assert_eq!((medium.cell_w, medium.cell_h, medium.icon, medium.lines, medium.content_w), (78, 114, 48, 2, 74));
        assert_eq!(medium.columns, 10);
        assert_eq!(medium.rows, 2);

        let large = layout(Mode::Large, 96, 800, 11);
        // Usable 786, minimum 107 → 7 columns, pitch 112.
        assert_eq!((large.cell_w, large.cell_h, large.icon, large.content_w), (112, 162, 96, 105));
        assert_eq!(large.columns, 7);
        assert_eq!(large.rows, 2);

        let extra = layout(Mode::ExtraLarge, 96, 800, 5);
        assert_eq!((extra.cell_w, extra.cell_h, extra.icon), (271, 277, 256));
        assert_eq!(extra.columns, 2);
        assert_eq!(extra.rows, 3);
        assert_eq!(layout(Mode::ExtraLarge, 96, 1200, 5).columns, (1200 - 1 - 15) / 271);

        // 461 px client, no scrollbar in the width: usable 447, five columns at 89.
        let hosted = layout(Mode::Medium, 96, 461, 30);
        assert_eq!(hosted.columns, 5);
        assert_eq!(hosted.cell_w, 89);
        assert_eq!(cell_rect(0, 0, &hosted, 461, 400).map(|r| (r.left, r.top)), Some((15, 7)));
        assert_eq!(cell_rect(1, 0, &hosted, 461, 400).map(|r| r.left), Some(15 + 89));
        assert_eq!(hit_cell(15, 7, 0, &hosted), Some(0));
        assert_eq!(hit_cell(14, 7, 0, &hosted), None);
        assert_eq!(layout(Mode::ExtraLarge, 96, 461, 8).columns, 1);

        // 144 DPI. 308*144/96 = 462, 21*144/96 = 31, origin 21. One column in 800 px.
        let hidpi = layout(Mode::Small, 144, 800, 10);
        assert_eq!((hidpi.cell_w, hidpi.cell_h, hidpi.icon, hidpi.origin_x), (462, 31, 24, 22));
        assert_eq!(hidpi.columns, 1);
        let med_hi = layout(Mode::Medium, 144, 900, 4);
        // 75 DIP is 112 px. Usable 879 → 7 columns, pitch 125.
        assert_eq!((med_hi.cell_w, med_hi.cell_h, med_hi.content_w, med_hi.origin_y), (125, 171, 111, 10));
        assert_eq!(med_hi.columns, 7);
        assert_eq!(layout(Mode::Large, 144, 800, 4).icon, 144);
        assert_eq!(layout(Mode::ExtraLarge, 120, 2000, 3).icon, 320);
        assert_eq!(layout(Mode::Medium, 192, 400, 2).icon, 96);
    }

    #[test]
    fn medium_and_large_pitch_follow_the_measured_explorer_widths() {
        // Usable width is client minus the 14 px inset. The embedded hwnd is
        // wider by the scrollbar it paints inside the client.
        let medium = |usable: i32| icon_columns(usable + 14, 14, 75);
        assert_eq!(medium(400), (5, 80));
        assert_eq!(medium(150), (2, 75));
        assert_eq!(medium(447), (5, 89));
        assert_eq!(medium(260), (3, 86));
        assert_eq!(medium(220), (2, 110));
        assert_eq!(medium(130), (1, 130));
        let large = |usable: i32| icon_columns(usable + 14, 14, 107);
        assert_eq!(large(400), (3, 133));
        assert_eq!(large(220), (2, 110));
        assert_eq!(large(190), (1, 190));
        // 144 DPI scales the minimum. 75 * 144 / 96 = 112.
        assert_eq!(icon_columns(900, px(144, 14), px(144, 75)), (7, 125));
        assert_eq!(icon_columns(800, px(144, 14), px(144, 107)).0 as i32, (800 - px(144, 14)) / px(144, 107));
    }

    #[test]
    fn visible_cells_follow_the_scroll_row() {
        // 4 columns, 28 px cells, 100 px body → 4 intersecting rows. Top item 8 is row 2.
        let range = visible_range(8, 100, 28, 4, 100);
        assert_eq!(range, Range { start: 8, end: 24, row: 2, rows: 4 });
        assert_eq!(cell_of(10, 4), (2, 2));
        assert_eq!(index_of(2, 2, 4), 10);
        assert_eq!(cell_of(0, 4), (0, 0));
        assert_eq!(visible_range(0, 28, 28, 4, 100).end, 4);
        assert_eq!(visible_range(96, 50, 28, 4, 100).start, 96);
        assert_eq!(visible_range(0, 0, 28, 4, 10).end, 0);
    }

    #[test]
    fn ctrl_wheel_steps_details_through_extra_large_and_back() {
        assert_eq!(step(Mode::Details, 1), Mode::Small);
        assert_eq!(step(Mode::Small, 1), Mode::Medium);
        assert_eq!(step(Mode::Medium, 1), Mode::Large);
        assert_eq!(step(Mode::Large, 1), Mode::ExtraLarge);
        assert_eq!(step(Mode::ExtraLarge, 1), Mode::ExtraLarge);
        assert_eq!(step(Mode::ExtraLarge, -1), Mode::Large);
        assert_eq!(step(Mode::Large, -1), Mode::Medium);
        assert_eq!(step(Mode::Medium, -1), Mode::Small);
        assert_eq!(step(Mode::Small, -1), Mode::Details);
        assert_eq!(step(Mode::Details, -1), Mode::Details);
        assert_eq!(step(Mode::Details, 4), Mode::ExtraLarge);
        assert_eq!(step(Mode::Large, -2), Mode::Small);
        let mut carry = 0;
        assert_eq!(take_notches(&mut carry, 80), 0);
        assert_eq!(take_notches(&mut carry, 50), 1);
        assert_eq!(carry, 10);
        // Toward zero, same as the details wheel. -110 is not yet a notch; -120 is.
        assert_eq!(take_notches(&mut carry, -130), -1);
        assert_eq!(carry, 0);
    }

    /// Centre a picture that already fits. Used only to show the label does not follow it.
    fn centre_in_box(edge: i32, img_w: i32, img_h: i32) -> (i32, i32, i32, i32) {
        let w = img_w.min(edge);
        let h = img_h.min(edge);
        ((edge - w) / 2, (edge - h) / 2, w, h)
    }

    #[test]
    fn label_y_is_independent_of_the_drawn_image_size() {
        let cell_y = 40;
        let pad = 8;
        let icon = 96;
        let gap = 6;
        let label = label_top(cell_y, pad, icon, gap);
        assert_eq!(label, cell_y + pad + icon + gap);
        let (box_x, box_y) = icon_box_origin(10, cell_y, 144, pad, icon);
        assert_eq!((box_x, box_y), (10 + (144 - 96) / 2, cell_y + pad));
        // A 16 px glyph and a wide thumbnail sit at different places in the box.
        let small = centre_in_box(icon, 16, 16);
        let wide = centre_in_box(icon, 96, 32);
        assert_ne!(small.1, wide.1);
        assert!(small.3 < wide.3);
        // The name starts at the box bottom plus the gap, for both pictures.
        assert_eq!(label_top(cell_y, pad, icon, gap), label);
        assert_eq!(box_y + icon + gap, label);
        assert!(box_y + small.1 + small.3 <= label);
        assert!(box_y + wide.1 + wide.3 <= label);
        // Medium and extra-large use the same rule with their own box.
        assert_eq!(label_top(0, 8, 48, 4), 8 + 48 + 4);
        assert_eq!(label_top(0, 8, 256, 8), 8 + 256 + 8);
        let tiny = centre_in_box(256, 16, 16);
        let full = centre_in_box(256, 256, 256);
        assert_eq!(label_top(0, 8, 256, 8), 8 + 256 + 8);
        assert_ne!(tiny.1 + tiny.3, full.1 + full.3);
    }

    #[test]
    fn icon_page_lands_on_the_visible_row_then_the_next_page() {
        // 4 columns, 3 fully visible rows. Focus on row 0 column 1 moves to row 2, same column.
        assert_eq!(page_item(1, 0, 40, 4, 3, true), 9);
        assert_eq!(reveal_top(9, 0, 40, 4, 3), 0);
        // Already on that edge: one page of rows, focus on the new bottom row, same column.
        assert_eq!(page_item(9, 0, 40, 4, 3, true), 17);
        assert_eq!(reveal_top(17, 0, 40, 4, 3), 8);
        // 10 items, 2 fully visible rows. The third item-row is not fully visible, so it is not the edge.
        assert_eq!(page_item(0, 0, 10, 4, 2, true), 4);
        assert_ne!(page_item(0, 0, 10, 4, 2, true), 8);
        // Next page clamps the column onto the short last row.
        assert_eq!(page_item(5, 0, 10, 4, 2, true), 9);
        assert_eq!(reveal_top(9, 0, 10, 4, 2), 4);
        // Page Up mirror, and the tail stays put.
        assert_eq!(page_item(9, 4, 10, 4, 2, false), 5);
        assert_eq!(page_item(5, 4, 10, 4, 2, false), 1);
        let rows = 10usize;
        let full = 3usize;
        let top = (rows - full) * 4;
        assert_eq!(page_item(top + 1, top, 40, 4, full, true), 37);
        assert_eq!(page_item(37, top, 40, 4, full, true), 37);
    }

    #[test]
    fn a_mode_change_keeps_the_focus_item_on_screen() {
        // 100 items, 5 columns, 3 fully visible rows. Focus 73 is row 14.
        let top = top_for_focus(73, 100, 5, 3);
        assert_eq!(top, 70);
        let focus_row = 73 / 5;
        let top_row = top / 5;
        assert!(focus_row >= top_row && focus_row < top_row + 3);
        // The last item stays on the last page instead of scrolling past the end.
        let last = top_for_focus(98, 100, 5, 3);
        assert_eq!(last, 85);
        assert!(98 >= last && 98 < last + 15);
        assert_eq!(top_for_focus(0, 100, 5, 3), 0);
        assert_eq!(top_for_focus(3, 0, 4, 2), 0);
    }

    #[test]
    fn one_grid_row_blits_and_a_page_does_not() {
        let one = scroll_delta(0, 4, 4, 160, 800, 640, 2, None);
        assert!(matches!(one, ScrollPaint::Blit(_)), "{one:?}");
        let page = scroll_delta(0, 16, 4, 160, 800, 640, 2, None);
        assert!(matches!(page, ScrollPaint::Full(FullReason::Jump)), "{page:?}");
        let skew = scroll_delta(1, 5, 4, 160, 800, 640, 2, None);
        assert!(matches!(skew, ScrollPaint::Full(FullReason::Unaligned)));
        // 700 px body, 160 px cells: a 4-row jump leaves only a partial cell, so the
        // scrollbar page moves 3 rows and a full cell row stays to be blitted.
        assert_eq!(page_step(700, 160), 3);
        let kept = scroll_delta(0, 3 * 4, 4, 160, 800, 700, 2, None);
        assert!(matches!(kept, ScrollPaint::Blit(_)), "{kept:?}");
        assert_eq!(from_shell(4, 16), Some(Mode::Details));
        assert_eq!(from_shell(2, 16), Some(Mode::Small));
        assert_eq!(from_shell(1, 48), Some(Mode::Medium));
        assert_eq!(from_shell(1, 96), Some(Mode::Large));
        assert_eq!(from_shell(1, 0), Some(Mode::Large));
        assert_eq!(from_shell(1, 72), Some(Mode::Large));
        assert_eq!(from_shell(5, 256), Some(Mode::ExtraLarge));
        assert_eq!(from_shell(3, 16), None);
        assert_eq!(from_shell(6, 48), None);
        assert_eq!(from_shell(8, 32), None);
        assert_eq!(parse("Extra-Large"), Some(Mode::ExtraLarge));
        assert_eq!(crate::LIST_ICON_GAP_DIP, 10);
        assert_eq!(crate::LIST_PAD_X_DIP, 12);
    }

    #[test]
    fn large_tile_frame_skips_a_folder() {
        assert!(!large_tile_has_frame(true, false));
    }

    #[test]
    fn large_tile_frame_draws_for_a_file_icon() {
        assert!(large_tile_has_frame(false, false), "txt and other file icons");
    }

    #[test]
    fn large_tile_frame_skips_a_thumbnail() {
        assert!(!large_tile_has_frame(false, true), "photo.png and 写真.jpg");
    }

    #[test]
    fn draw_plate_is_for_an_unselected_light_large_file_tile_only() {
        assert!(draw_plate(96, false, false, RowLook::Normal, true, false), "unselected small glyph");
        assert!(draw_plate(96, false, false, RowLook::Hover, true, false), "light hover keeps the plate");
        assert!(draw_plate(96, false, false, RowLook::Normal, true, false), "unknown counts as small");
        assert!(!draw_plate(96, false, false, RowLook::Normal, false, false), "large glyph");
        assert!(!draw_plate(96, false, false, RowLook::SelectedFocus, true, false), "selected file");
        assert!(!draw_plate(96, true, false, RowLook::Normal, true, false), "folder");
        assert!(!draw_plate(96, false, true, RowLook::Normal, true, false), "thumbnail");
        assert!(!draw_plate(48, false, false, RowLook::Normal, true, false), "medium");
        assert!(!draw_plate(16, false, false, RowLook::Normal, true, false), "small and details");
    }

    #[test]
    fn dark_theme_draws_no_white_plate_behind_a_document_icon() {
        // Large 96, medium 48, small and details 16. The dark Explorer list
        // has no tile: the glyph sits on the dark background.
        for (shell_icon, look) in [
            (96, RowLook::Normal),
            (96, RowLook::Hover),
            (96, RowLook::SelectedFocus),
            (96, RowLook::SelectedIdle),
            (48, RowLook::Normal),
            (48, RowLook::Hover),
            (16, RowLook::Normal),
            (16, RowLook::Hover),
        ] {
            assert!(!draw_plate(shell_icon, false, false, look, true, true), "dark {shell_icon} {look:?}");
        }
        assert!(draw_plate(96, false, false, RowLook::Normal, true, false), "light large document icon keeps the plate");
    }

    #[test]
    fn large_tile_frame_folder_wins_over_a_thumbnail_flag() {
        assert!(!large_tile_has_frame(true, true));
    }

    #[test]
    fn a_shrink_visits_only_the_remaining_cells_and_the_extra_slot_is_empty() {
        let columns = 4;
        let old_count = 4;
        let new_count = 3;
        let seen = visible_range(0, 400, 160, columns, new_count);
        let visits: Vec<usize> = (seen.start..seen.end).collect();
        assert_eq!(visits, vec![0, 1, 2]);
        assert_eq!(visits.len(), new_count);
        let empty = vacated(old_count, new_count, 0, columns, 400, 160);
        assert_eq!(empty, vec![3]);
        assert!(!visits.contains(&3));
        let grid = layout(Mode::Large, 96, 800, new_count);
        assert_eq!(grid.count, new_count);
        assert!(cell_rect(3, 0, &grid, 800, 400).is_none());
        let slot = slot_rect(3, 0, columns, grid.cell_w, grid.cell_h, 800, 400).expect("empty slot");
        assert!(slot.right > slot.left && slot.bottom > slot.top);
        let old_names = vec!["four".into(), "one".into(), "three".into(), "two".into()];
        let new_names = vec!["four".into(), "three".into(), "two".into()];
        let plan = super::super::delta::paint_plan(&old_names, &new_names, 0, 0, 8, &[]);
        assert!(!plan.full);
        assert!(!plan.rows.contains(&3));
        assert!(plan.rows.iter().all(|index| *index < new_count));
        // Details and list use one column. The row past the new count is the empty slot.
        let detail = visible_range(0, 800, 28, 1, 6);
        assert_eq!(detail.end - detail.start, 6);
        assert!(!((detail.start..detail.end).contains(&6)));
        assert_eq!(vacated(7, 6, 0, 1, 800, 28), vec![6]);
        let row = slot_rect(6, 0, 1, 800, 28, 800, 800).expect("detail slot");
        assert_eq!(row.top, 6 * 28);
        // A tail that is scrolled off is not a slot to clear.
        assert!(vacated(100, 99, 0, columns, 320, 160).is_empty());
        // Small (tile) and medium use the same grid math.
        assert_eq!(vacated(8, 7, 0, layout(Mode::Small, 96, 800, 7).columns, 400, 28).len(), 1);
        assert_eq!(vacated(8, 7, 0, layout(Mode::Medium, 96, 800, 7).columns, 400, 104).len(), 1);
    }

    fn six_tall() -> Rows {
        let grid = layout(Mode::Medium, 96, 461, 30);
        assert_eq!((grid.columns, grid.rows), (5, 6));
        // The old fixed pitch: every row is the two-line step, which is what scrolled too far.
        build_rows(grid.columns, grid.count, grid.origin_x, grid.origin_y, grid.cell_w, grid.content_w, grid.icon, 114, 114, |_| 1)
    }

    #[test]
    fn an_exact_or_near_fit_does_not_scroll_and_one_pixel_short_does() {
        let origin = GRID_ORIGIN_Y_DIP;
        let cell = MEDIUM_TALL_DIP;
        assert_eq!((origin, cell), (6, 114));
        // 6 rows * 114 + 6 = 690. A 693 px body still holds every row.
        assert_eq!(rows_fit(693, origin, cell), 6);
        assert_eq!(max_scroll_row(6, 693, origin, cell), 0);
        assert_eq!(rows_fit(690, origin, cell), 6);
        assert_eq!(max_scroll_row(6, 690, origin, cell), 0);
        assert_eq!(rows_fit(691, origin, cell), 6);
        assert_eq!(max_scroll_row(6, 691, origin, cell), 0);
        assert_eq!(rows_fit(689, origin, cell), 5);
        assert_eq!(max_scroll_row(6, 689, origin, cell), 1);
        let rows = six_tall();
        assert!(rows.fits(693));
        assert_eq!(rows.max_top(693), 0);
        assert_eq!(rows.clamp_top(5, 693), 0);
        assert_eq!(rows.full_from(0, 693), 6);
        // One pixel short of the six-row stack: the last row is clipped, so one row of scroll remains.
        assert!(!rows.fits(689));
        assert_eq!(rows.max_top(689), 1);
        assert_eq!(rows.clamp_top(99, 689), 5);

        let origin_hi = px(144, 6);
        let cell_hi = px(144, 114);
        assert_eq!((origin_hi, cell_hi), (9, 171));
        let exact = origin_hi + 6 * cell_hi;
        assert_eq!(rows_fit(exact, origin_hi, cell_hi), 6);
        assert_eq!(max_scroll_row(6, exact, origin_hi, cell_hi), 0);
        assert_eq!(rows_fit(exact + 3, origin_hi, cell_hi), 6);
        assert_eq!(max_scroll_row(6, exact + 3, origin_hi, cell_hi), 0);
        assert_eq!(rows_fit(exact - 1, origin_hi, cell_hi), 5);
        assert_eq!(max_scroll_row(6, exact - 1, origin_hi, cell_hi), 1);
        let hi = build_rows(5, 30, px(144, 14), origin_hi, 120, 100, 72, cell_hi, cell_hi, |_| 1);
        assert_eq!(hi.grid_rows(), 6);
        assert!(hi.fits(exact));
        assert_eq!(hi.max_top(exact - 1), 1);
        let short = rows_from_grid(&layout(Mode::Medium, 144, 900, 30), Mode::Medium, 144, |_| 1);
        assert_eq!((short.short_h, short.tall_h, short.origin_y), (px(144, 69), cell_hi, origin_hi + DUI_INSET_PX));
    }

    #[test]
    fn the_strip_under_the_last_row_is_the_uncleared_band() {
        let rows = six_tall();
        let fitted = rows.tail(0, 693, 446).expect("tail");
        assert_eq!((fitted.top, fitted.bottom, fitted.left, fitted.right), (691, 693, 0, 446));
        // Scrolled one row, five rows remain. The last one ends at 7 + 5*114 and the rest is stale.
        let stale = rows.tail(5, 693, 446).expect("scrolled tail");
        assert_eq!((stale.top, stale.bottom), (7 + 5 * 114, 693));
        assert!(rows.head(446).is_some_and(|head| head.bottom == 7 && head.top == 0));
        assert!(tail_strip(693, 446, 693).is_none());
        assert!(tail_strip(700, 446, 693).is_none());
        let hi = {
            let grid = layout(Mode::Medium, 144, 900, 12);
            rows_from_grid(&grid, Mode::Medium, 144, |_| 1)
        };
        let body = hi.origin_y + hi.grid_rows() as i32 * hi.short_h + 4;
        let band = hi.tail(0, body, 400).expect("144 tail");
        assert_eq!(band.top, hi.content_h());
        assert_eq!(band.bottom - band.top, 4);
    }

    fn mixed() -> Rows {
        // 4 columns. Row 0 wraps, row 1 does not, row 2 wraps.
        let lines = [1u8, 1, 4, 1, 1, 1, 1, 1, 1, 4, 1, 1];
        build_rows(4, 12, 14, 6, 86, 74, 48, 69, 114, |index| lines[index])
    }

    #[test]
    fn mixed_rows_stack_and_a_rename_that_wraps_grows_only_that_row() {
        let rows = mixed();
        assert_eq!(rows.row_h(0), 114);
        assert_eq!(rows.row_h(1), 69);
        assert_eq!(rows.row_h(2), 114);
        assert_eq!(rows.screen_y(0, 0), 6);
        assert_eq!(rows.screen_y(1, 0), 6 + 114);
        assert_eq!(rows.screen_y(2, 0), 6 + 114 + 69);
        assert_eq!(rows.content_h(), 6 + 114 + 69 + 114);
        let flat = build_rows(4, 12, 14, 6, 86, 74, 48, 69, 114, |_| 1);
        assert_eq!(flat.row_h(2), 69);
        let grown = build_rows(4, 12, 14, 6, 86, 74, 48, 69, 114, |index| if index == 9 { 4 } else { 1 });
        assert_eq!(grown.row_h(2), 114);
        assert_eq!(grown.row_h(1), 69);
        assert!(grown.content_h() > flat.content_h());
        let hi = build_rows(4, 12, px(144, 14), px(144, 6), px(144, 86), px(144, 74), px(144, 48), px(144, 69), px(144, 114), |index| if index == 2 { 4 } else { 1 });
        assert_eq!(hi.row_h(0), px(144, 114));
        assert_eq!(hi.row_h(1), px(144, 69));
        assert_eq!(hi.screen_y(1, 0), px(144, 6) + px(144, 114));
    }

    #[test]
    fn hits_land_on_the_row_that_owns_the_boundary() {
        let rows = mixed();
        assert_eq!(rows.hit(13, 6, 0), None);
        assert_eq!(rows.hit(14, 5, 0), None);
        assert_eq!(rows.hit(14, 6, 0), Some(0));
        let boundary = 6 + 114;
        assert_eq!(rows.hit(14, boundary - 1, 0), Some(0));
        assert_eq!(rows.hit(14, boundary, 0), Some(4));
        assert_eq!(rows.hit(14 + 86, boundary, 0), Some(5));
        let past = rows.content_h();
        assert_eq!(rows.hit(14, past, 0), None);
        let rect = rows.cell_rect(9, 0, 800, 800).expect("tall cell");
        assert_eq!(rect.top, 6 + 114 + 69);
        assert_eq!(rect.bottom - rect.top, 114);
        assert_eq!(rows.hit(rect.left + 1, rect.top + 1, 0), Some(9));
    }

    #[test]
    fn reveal_and_page_use_the_real_row_heights() {
        let rows = mixed();
        let body = 6 + 114 + 40;
        // The tall first row fills the body. The focus on the short second row must scroll.
        assert_eq!(rows.reveal_item(4, 0, body), 4);
        assert_eq!(rows.screen_y(1, 1), 6);
        // A tall row at the bottom of a short body is pinned to the top inset, not clipped above it.
        let tall_body = 6 + 114;
        assert_eq!(rows.reveal_item(8, 0, tall_body), 8);
        assert_eq!(rows.screen_y(2, 2), 6);
        // Page Down from the top lands on the last fully visible row, then advances by that page.
        let page_body = 6 + 114 + 69;
        assert_eq!(rows.full_from(0, page_body), 2);
        assert_eq!(rows.page_item(0, 0, page_body, true), 4);
        assert_eq!(rows.page_item(4, 0, page_body, true), 8);
        assert_eq!(rows.page_item(8, 4, page_body, false), 4);
        assert_eq!(rows.max_top(page_body), 1);
        assert_eq!(rows.full_from(1, page_body), 2);
        // 144 DPI keeps the same row counts for the scaled pitches.
        let hi = build_rows(4, 12, px(144, 14), px(144, 6), 100, 80, 48, px(144, 69), px(144, 114), |index| if index == 2 { 4 } else { 1 });
        let hi_body = hi.origin_y + hi.row_h(0) + hi.row_h(1);
        assert_eq!(hi.full_from(0, hi_body), 2);
        assert_eq!(hi.page_item(0, 0, hi_body, true), 4);
    }

    #[test]
    fn sample_names_wrap_only_when_explorer_wraps_them() {
        let grid = layout(Mode::Medium, 96, 461, 8);
        let wrap = |name: &str| name_lines(&name.encode_utf16().collect::<Vec<_>>(), grid.content_w, 96) >= 2;
        assert!(wrap("Long Folder Name With Spaces"));
        assert!(wrap("SupercalifragilisticFolder"));
        assert!(wrap("quarterly report draft version two.txt"));
        assert!(wrap("Supercalifragilisticexpialidocious.txt"));
        assert!(wrap("한글 문서.txt"));
        assert!(!wrap("docs"));
        assert!(!wrap("pictures"));
        assert!(!wrap("한글폴더"));
        assert!(!wrap("notes.md"));
        assert!(!wrap("photo.png"));
        assert!(!wrap("写真.jpg"));
        let large = layout(Mode::Large, 96, 800, 4);
        let wrap_l = |name: &str| name_lines(&name.encode_utf16().collect::<Vec<_>>(), large.content_w, 96) >= 2;
        assert!(wrap_l("Long Folder Name With Spaces"));
        assert!(!wrap_l("docs"));
        assert!(!wrap_l("한글폴더"));
        let wide = text_width_px(&"notes.md".encode_utf16().collect::<Vec<_>>(), 144);
        assert!(wide > text_width_px(&"notes.md".encode_utf16().collect::<Vec<_>>(), 96));
    }

    #[test]
    fn name_lines_follow_explorer_word_counts() {
        let lines = |mode: Mode, words: usize| {
            let grid = layout(mode, 96, 391, 8);
            let name = format!("{}.txt", vec!["wd"; words].join(" "));
            name_lines(&name.encode_utf16().collect::<Vec<_>>(), grid.content_w, 96)
        };
        let large: Vec<u8> = [1, 3, 5, 7, 9, 12].iter().map(|&n| lines(Mode::Large, n)).collect();
        let medium: Vec<u8> = [1, 3, 5, 7, 9, 12].iter().map(|&n| lines(Mode::Medium, n)).collect();
        assert_eq!(large, [1, 1, 2, 2, 3, 4]);
        assert_eq!(medium, [1, 2, 2, 3, 4, 4]);
    }

    #[test]
    fn name_lines_cap_and_split_long_words() {
        let grid = layout(Mode::Large, 96, 391, 8);
        let lines = |name: &str| name_lines(&name.encode_utf16().collect::<Vec<_>>(), grid.content_w, 96);
        assert_eq!(lines(&"x".repeat(400)), LABEL_LINES_MAX);
        assert_eq!(lines("a-b"), 1);
        assert_eq!(lines(""), 1);
        assert_eq!(name_lines(&[0x61], 0, 96), 1);
        assert!(lines(&"한".repeat(30)) >= 3);
    }

    #[test]
    fn row_height_grows_by_equal_steps_per_label_line() {
        let heights: Vec<i32> = (1..=5u8).map(|n| row_height_for(117, 162, n)).collect();
        assert_eq!(heights, [117, 132, 147, 162, 162]);
        let medium: Vec<i32> = (1..=4u8).map(|n| row_height_for(69, 114, n)).collect();
        assert_eq!(medium, [69, 84, 99, 114]);
        for n in 1..=4u8 {
            assert_eq!(lines_for_height(117, 162, row_height_for(117, 162, n)), n);
        }
        assert_eq!(lines_for_height(69, 69, 69), 1);
        let rows = build_rows(2, 6, 14, 6, 100, 80, 48, 117, 162, |index| [1u8, 2, 3, 1, 1, 1][index]);
        assert_eq!(rows.top_of, vec![0, 132, 279, 396]);
        assert_eq!((rows.row_lines(0), rows.row_lines(1), rows.row_lines(2)), (2, 3, 1));
    }

    #[test]
    fn large_cells_pad_the_icon_and_pull_the_label_up() {
        assert_eq!(icon_pad_gap_px(96, 96), (2, -1));
        assert_eq!(icon_pad_gap_px(256, 96), (0, 4));
        assert_eq!(icon_pad_gap_px(96, 144), (3, -1));
        // Medium: icon box 2 down, label line unchanged (it was 4 under a box at 0, now flush under a box at 2).
        assert_eq!(icon_pad_gap_px(48, 96), (2, 0));
        assert_eq!(label_top(10, 2, 48, 0), 10 + 48 + 4 - 2);
        let (pad, gap) = icon_pad_gap_px(96, 96);
        assert_eq!(label_top(10, pad, 96, gap), 10 + 2 + 96 - 1);
        assert_eq!(label_inset_px(96, 96), 9);
        assert_eq!(label_inset_px(48, 96), 9);
        assert_eq!(label_inset_px(256, 96), 0);
        assert_eq!(cell_box_h(117), 116);
        assert_eq!(cell_box_h(0), 1);
    }
}
