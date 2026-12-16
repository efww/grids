//! Details-view geometry. Pure functions: no window, no disk.
//!
//! Widths match Explorer's details columns at 96 DPI (name 280, date 160,
//! type 140, size 90) and scale with the window DPI. A paint draws the
//! visible rows plus one.

use super::model::{Column, Direction, SortSpec};
use crate::{
    px, ACCENT, LINE_DARK, LINE_LIGHT, LIST_BG_DARK, LIST_BG_LIGHT, LIST_COLUMN_DARK, LIST_COLUMN_LIGHT, LIST_FONT_BODY, LIST_HEADER_HOVER_DARK,
    LIST_HEADER_HOVER_LIGHT, LIST_HOVER_DARK, LIST_HOVER_LIGHT, LIST_ICON_GAP_DIP, LIST_INFLATE_DIP, LIST_LINE_STRONG_DARK, LIST_LINE_STRONG_LIGHT, LIST_PAD_X_DIP,
    LIST_RADIUS_DIP, LIST_SEL_BORDER_LIGHT, LIST_SEL_FOCUS_LIGHT, LIST_SEL_HOT_LIGHT, LIST_SEL_IDLE_LIGHT, SUB_DARK, SUB_LIGHT,
};

/// Colours for one theme. Fills match the embedded Explorer list on this PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ListColors {
    pub bg: u32,
    pub header: u32,
    pub text: u32,
    /// Date, Type, and Size. Not the file name, and not [`SUB_LIGHT`].
    pub column: u32,
    pub sub: u32,
    pub line: u32,
    pub line_strong: u32,
    pub hover: u32,
    pub header_hover: u32,
    pub sel_focus: u32,
    pub sel_idle: u32,
    pub sel_focus_hover: u32,
    pub sel_idle_hover: u32,
    /// 1 px border on a focused light selection. None in the dark theme.
    pub sel_border: Option<u32>,
    /// Idle light selection has no border. None in the dark theme.
    pub sel_idle_border: Option<u32>,
    /// `None` in the light theme. Dark icon cells and details paint a 3 DIP
    /// bar. Dark selection does not drop it when focus or activation changes.
    pub bar_focus: Option<u32>,
    /// Same strip as [`Self::bar_focus`] in the dark theme. Light has none.
    pub bar_idle: Option<u32>,
    pub accent: u32,
    /// Column-header label. Not the row text colour.
    pub header_text: u32,
    /// Group header label. Explorer draws it dark blue in the light list.
    pub group_text: u32,
    /// Group header rule next to the label.
    pub group_line: u32,
    /// 1 px rule at the right edge of each header cell. Dark matches the header fill.
    pub header_rule: u32,
    /// Sort chevron stroke.
    pub sort_mark: u32,
}

pub(crate) fn list_colors(dark: bool) -> ListColors {
    list_colors_accent(dark, ACCENT)
}

pub(crate) fn list_colors_accent(dark: bool, accent: u32) -> ListColors {
    if dark {
        // Dark selection does not follow focus or activation. Idle uses the
        // focused fill and the accent strip.
        let focus = crate::dark_list_sel(true, false, accent);
        ListColors {
            bg: LIST_BG_DARK,
            header: LIST_BG_DARK,
            // Hosted dark list, 96 DPI. Name stem is white. Date, Type, and
            // Size are LIST_COLUMN_DARK.
            text: 0xFFFFFF,
            column: LIST_COLUMN_DARK,
            sub: SUB_DARK,
            line: LINE_DARK,
            line_strong: LIST_LINE_STRONG_DARK,
            hover: LIST_HOVER_DARK,
            header_hover: LIST_HEADER_HOVER_DARK,
            // Pointer hover keeps the selected fill. The accent bar stays on
            // icon cells and details whether or not the list is live.
            sel_focus: focus.fill,
            sel_idle: focus.fill,
            sel_focus_hover: focus.fill,
            sel_idle_hover: focus.fill,
            sel_border: None,
            sel_idle_border: None,
            bar_focus: Some(focus.bar),
            bar_idle: Some(focus.bar),
            accent,
            header_text: 0xDEDEDE,
            group_text: 0xFFFFFF,
            group_line: LINE_DARK,
            header_rule: LIST_BG_DARK,
            sort_mark: 0xC6C6C6,
        }
    } else {
        ListColors {
            bg: LIST_BG_LIGHT,
            header: LIST_BG_LIGHT,
            // Embedded Explorer draws the file name in black. The app body colour
            // (TEXT_LIGHT) is lighter; the measured CJK stem was about (3, 1, 9).
            text: 0x000000,
            column: LIST_COLUMN_LIGHT,
            sub: SUB_LIGHT,
            line: LINE_LIGHT,
            line_strong: LIST_LINE_STRONG_LIGHT,
            hover: LIST_HOVER_LIGHT,
            header_hover: LIST_HEADER_HOVER_LIGHT,
            sel_focus: LIST_SEL_FOCUS_LIGHT,
            sel_idle: LIST_SEL_IDLE_LIGHT,
            sel_focus_hover: LIST_SEL_HOT_LIGHT,
            sel_idle_hover: LIST_SEL_IDLE_LIGHT,
            sel_border: Some(LIST_SEL_BORDER_LIGHT),
            sel_idle_border: None,
            bar_focus: None,
            bar_idle: None,
            accent,
            header_text: 0x4C607A,
            group_text: 0x1E3287,
            group_line: 0xE5E5E5,
            header_rule: 0xE5E5E5,
            sort_mark: 0x595959,
        }
    }
}

/// How one row is painted. Selection is a fill. A live light selection also has
/// a 1 px border; the idle light fill has none. Dark selection adds the accent
/// bar in every selected state. There is no separate caret outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowLook {
    Normal,
    Hover,
    SelectedFocus,
    SelectedFocusHover,
    SelectedIdle,
    SelectedIdleHover,
}

/// `live` is keyboard focus on this list and an active top-level window.
/// Light uses that: live is the blue fill, otherwise grey. Dark paints the
/// focused fill and accent strip either way.
pub(crate) fn row_look(selected: bool, live: bool, hover: bool) -> RowLook {
    match (selected, live, hover) {
        (true, true, true) => RowLook::SelectedFocusHover,
        (true, true, false) => RowLook::SelectedFocus,
        (true, false, true) => RowLook::SelectedIdleHover,
        (true, false, false) => RowLook::SelectedIdle,
        (false, _, true) => RowLook::Hover,
        (false, _, false) => RowLook::Normal,
    }
}

/// Live blue selection in the light theme. The list control's keyboard focus
/// is the main test. The top-level window must also be active: deactivation
/// leaves keyboard focus on the list, and that light selection is the idle grey.
/// Dark selection ignores this and keeps the focused look.
pub(crate) fn selection_is_live(list_keyboard_focus: bool, top_level_active: bool) -> bool {
    list_keyboard_focus && top_level_active
}

/// True for the four selected looks, focused or idle, hovered or not.
pub(crate) fn row_selected(look: RowLook) -> bool {
    matches!(
        look,
        RowLook::SelectedFocus
            | RowLook::SelectedFocusHover
            | RowLook::SelectedIdle
            | RowLook::SelectedIdleHover
    )
}

/// Fill, and the dark selection bar when this state has one.
pub(crate) fn row_style(dark: bool, look: RowLook) -> (u32, Option<u32>) {
    let colors = list_colors(dark);
    let fill = match look {
        RowLook::Normal => colors.bg,
        RowLook::Hover => colors.hover,
        RowLook::SelectedFocus => colors.sel_focus,
        RowLook::SelectedFocusHover => colors.sel_focus_hover,
        RowLook::SelectedIdle => colors.sel_idle,
        RowLook::SelectedIdleHover => colors.sel_idle_hover,
    };
    let bar = match look {
        RowLook::SelectedFocus | RowLook::SelectedFocusHover => colors.bar_focus,
        RowLook::SelectedIdle | RowLook::SelectedIdleHover => colors.bar_idle,
        RowLook::Normal | RowLook::Hover => None,
    };
    (fill, bar)
}

/// Ink for Date, Type, and Size.
///
/// Hover, selection, and a cut row change the fill or the icon opacity. They
/// do not change this colour. Light is the measured `#6D6D6D`. Dark is the
/// measured `#DEDEDE`. The name uses [`ListColors::text`] instead.
pub(crate) fn column_text_color(dark: bool, look: RowLook, cut: bool) -> u32 {
    let _ = (look, cut);
    list_colors(dark).column
}

/// Explorer details widths at 96 DPI, in the column order Name, Date, Type, Size.
pub(crate) const WIDTH_96: [i32; 4] = [280, 160, 140, 90];
/// Details row pitch at 96 DPI.
///
/// Measured on the hosted Explorer list (Windows 10 19045, 96 DPI, same
/// 1240×820 window): DirectUI `UIItem` tops are 21 px apart. The accessible
/// box is 22 px and overlaps the next row by 1, so adjacent rows share an
/// edge. That pitch is the 16 px small icon plus the ItemsView pad of 5.
/// `LIST_ROW_DIP` stays the small-icon tile.
pub(crate) const EXPLORER_ROW_DIP: i32 = 21;
/// Header band at 96 DPI. The hosted Explorer header on this PC is 25 px
/// (DirectUI, Windows 10 19045, 96 DPI). This stays 28.
pub(crate) const HEADER_DIP: i32 = 28;
/// Header label inset at 96 DPI. Date and Size text start 6 px into the cell.
pub(crate) const HEADER_TEXT_PAD_DIP: i32 = 6;
/// Date, Type, and Size inset at 96 DPI.
///
/// On the hosted list the date stem starts at x=287 when that column starts
/// at 280. A 6 px origin plus the glyph's side bearing lands on that ink.
/// The name column keeps the 12 px pad, which is where the icon sits.
pub(crate) const META_PAD_DIP: i32 = 6;

/// Text box for Date, Type, or Size. `column_left` is the cell's left edge.
pub(crate) fn meta_text_span(column_left: i32, column_width: i32, dpi: i32) -> (i32, i32) {
    let inset = px(dpi, META_PAD_DIP).max(1);
    let left = column_left.saturating_add(inset);
    let right = column_left.saturating_add(column_width.max(0)).saturating_sub(inset).max(left);
    (left, right)
}
/// Extra left inset of the Name header, on top of [`HEADER_TEXT_PAD_DIP`].
///
/// Explorer's Name label is not at the same 6 px inset as Date and Size.
/// At 96 DPI the hosted ItemsView (Windows 10 19045) draws Name's first ink
/// at x=18 and Date/Size at column+6. The 9 pt face adds about 1 px of left
/// side bearing, so the draw origin that lands on that ink is 17 px: the
/// shared 6 plus this 11. The gap is not `scroll_x`, not [`shown_left`], and
/// not the row indent (`pad_x` + icon + gap, which is where the file name
/// sits). It stays on the Name column after a reorder, with the icon.
pub(crate) const HEADER_NAME_EXTRA_DIP: i32 = 11;

/// Column-header label box in physical pixels. `column_left` is the cell's
/// left edge in the same space as the paint (client pixels, scroll applied).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HeaderLabel {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

pub(crate) fn header_label_rect(column_left: i32, column_width: i32, header_h: i32, dpi: i32, name: bool) -> HeaderLabel {
    let pad = px(dpi, HEADER_TEXT_PAD_DIP).max(1);
    let extra = if name { px(dpi, HEADER_NAME_EXTRA_DIP).max(0) } else { 0 };
    let left = column_left.saturating_add(pad).saturating_add(extra);
    let right = column_left.saturating_add(column_width.max(0)).saturating_sub(pad);
    let right = right.max(left.saturating_add(1));
    HeaderLabel { left, top: 0, right, bottom: header_h.max(0) }
}
/// Minimum column width at 96 DPI.
pub(crate) const MIN_COL_DIP: i32 = 40;
/// Divider hit slop at 96 DPI, total width (half on each side of the line).
pub(crate) const DIVIDER_DIP: i32 = 8;
/// Corner radius for icon cells, group-header hover, and the rubber band.
/// Details row fills are square. See [`detail_row_fill`].
pub(crate) const RADIUS_DIP: i32 = LIST_RADIUS_DIP;
/// A partial paint of more than this share of the client draws every visible row.
pub(crate) const FULL_PAINT_PERCENT: i64 = 60;
/// Pixel slack for a scroll that is almost a whole number of rows.
pub(crate) const SCROLL_ROW_SLOP: i32 = 1;
/// Pages of context on each side of the visible page when a divider is double-clicked.
pub(crate) const AUTOFIT_PAGES: usize = 2;

pub(crate) const COLUMNS: [Column; 4] = [Column::Name, Column::DateModified, Column::Type, Column::Size];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Metrics {
    pub dpi: i32,
    pub row_h: i32,
    pub header_h: i32,
    pub icon: i32,
    pub pad_x: i32,
    pub icon_gap: i32,
    pub radius: i32,
    pub inflate: i32,
    pub divider: i32,
    pub min_col: i32,
    pub font_dip: i32,
}

/// Explorer details pitch at `dpi`. Shell `MulDiv` (round to nearest) of the
/// 21 px pitch measured at 96 DPI: 21, 26, and 32 at 96, 120, and 144.
pub(crate) fn explorer_row_px(dpi: i32) -> i32 {
    let dpi = dpi.max(96);
    (EXPLORER_ROW_DIP.saturating_mul(dpi).saturating_add(48)) / 96
}

/// Explorer file-name size in physical pixels. The shell list uses the icon
/// title font, 9 pt (`dpi * 9 / 72`). At 96 DPI that is 12 px. Icon labels
/// use the same size.
pub(crate) fn explorer_font_px(dpi: i32) -> i32 {
    (dpi.max(96) * 9 / 72).max(1)
}

/// How the system asks text to be smoothed. `kind` is `SPI_GETFONTSMOOTHINGTYPE`:
/// 1 is grayscale, 2 is ClearType. Smoothing off is aliased, which is what
/// Explorer does when `SPI_GETFONTSMOOTHING` is false.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextSmooth {
    Off,
    Gray,
    ClearType,
}

pub(crate) fn text_smooth(enabled: bool, kind: u32) -> TextSmooth {
    if !enabled {
        TextSmooth::Off
    } else if kind == 2 {
        TextSmooth::ClearType
    } else {
        TextSmooth::Gray
    }
}

/// Empty-folder text, measured on the embedded Explorer list at 96 DPI.
/// The shell element starts 6 px under the header, is 33 px tall and the full
/// list width, and the glyphs sit in the centre of that band.
pub(crate) const EMPTY_GAP_DIP: i32 = 6;
pub(crate) const EMPTY_BAND_DIP: i32 = 33;

/// `(top, height)` of the empty-folder line, under the header.
pub(crate) fn empty_text_band(dpi: i32, header_h: i32) -> (i32, i32) {
    let gap = px(dpi, EMPTY_GAP_DIP);
    let band = px(dpi, EMPTY_BAND_DIP).max(1);
    (header_h.saturating_add(gap), band)
}

/// Details left strip, measured on the hosted Explorer list at 96 DPI.
/// Light paints the selection from x=14; x 0..13 is the list background.
/// Dark paints the selection from x=0, with the accent strip on the client edge.
/// Both themes treat a press at x < 14 DIP on a row as empty space: the click
/// clears, a drag starts a marquee, and a right-click is the background menu.
/// Icon and label positions are not part of this inset.
pub(crate) const DETAIL_MARGIN_DIP: i32 = 14;

/// Paint inset of a details selection or hover. Light is [`DETAIL_MARGIN_DIP`].
/// Dark is zero so the accent bar stays on the client edge. The pointer uses
/// [`detail_hit_margin_px`], which stays 14 DIP in the dark theme.
pub(crate) fn detail_margin_px(dark: bool, dpi: i32) -> i32 {
    if dark { 0 } else { px(dpi, DETAIL_MARGIN_DIP) }
}

/// Pointer strip in details, both themes. Physical pixels of [`DETAIL_MARGIN_DIP`].
/// Dark paints from x=0; a press in this strip is still empty space.
pub(crate) fn detail_hit_margin_px(dpi: i32) -> i32 {
    px(dpi, DETAIL_MARGIN_DIP)
}

/// A details row under the left strip is empty space. The column header,
/// a divider, and a group band stay what they were: the group chevron sits
/// inside the strip. `margin` is [`detail_hit_margin_px`] in both themes.
/// Zero leaves the hit alone.
pub(crate) fn detail_margin_hit(hit: Hit, x: i32, margin: i32) -> Hit {
    if margin > 0 && x < margin && matches!(hit, Hit::Row(_)) {
        Hit::None
    } else {
        hit
    }
}

/// Sharp details-row box. `inset` is the light-theme left strip; dark passes 0
/// so the accent bar stays on the client edge. Full remaining width, the whole
/// pitch, no corner radius, so adjacent selected rows share an edge. The painter
/// rounds the light selection's outer corners on top of this box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RowFill {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub radius: i32,
}

pub(crate) fn detail_row_fill(client_w: i32, top: i32, row_h: i32, inset: i32) -> RowFill {
    let right = client_w.max(0);
    let left = inset.max(0).min(right);
    RowFill { left, top, right, bottom: top.saturating_add(row_h), radius: 0 }
}

pub(crate) fn metrics(dpi: i32) -> Metrics {
    let dpi = dpi.max(96);
    Metrics {
        dpi,
        row_h: explorer_row_px(dpi).max(1),
        header_h: px(dpi, HEADER_DIP).max(1),
        icon: px(dpi, 16).max(1),
        pad_x: px(dpi, LIST_PAD_X_DIP).max(1),
        icon_gap: px(dpi, LIST_ICON_GAP_DIP).max(1),
        radius: px(dpi, RADIUS_DIP).max(1),
        inflate: px(dpi, LIST_INFLATE_DIP).max(1),
        divider: px(dpi, DIVIDER_DIP).max(4),
        min_col: px(dpi, MIN_COL_DIP).max(1),
        font_dip: LIST_FONT_BODY,
    }
}

/// Client rectangle in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PxRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Box a partial paint must fill to erase a rubber band.
///
/// The stroke is centered on the band's edge, so one pixel sits outside the
/// selection rectangle. The retained bitmap keeps whatever a clip does not
/// fill, and empty space below the files is not a row.
pub(crate) fn band_clear_rect(band: PxRect) -> PxRect {
    PxRect {
        left: band.left.saturating_sub(1),
        top: band.top.saturating_sub(1),
        right: band.right.saturating_add(1),
        bottom: band.bottom.saturating_add(1),
    }
}

/// Clips for one partial paint of a rubber band. `retired` is the previous
/// band (already expanded by [`band_clear_rect`]). Mouse-up has no live band,
/// and a move's new band does not cover the rectangle it just left.
pub(crate) fn partial_band_clips(rows: &[PxRect], live: Option<PxRect>, retired: &[PxRect]) -> Vec<PxRect> {
    let mut clips = rows.to_vec();
    if let Some(rect) = live {
        if rect.right > rect.left && rect.bottom > rect.top && !clips.contains(&rect) {
            clips.push(rect);
        }
    }
    for rect in retired {
        if rect.right > rect.left && rect.bottom > rect.top && !clips.contains(rect) {
            clips.push(*rect);
        }
    }
    clips
}

fn intersects(a: PxRect, b: PxRect) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// Physical rectangle of one row, grown by about 2 DIP and clipped under the header.
/// `None` when the row is scrolled off the client.
pub(crate) fn row_invalidate_rect(row: usize, top: usize, m: &Metrics, client_w: i32, client_h: i32) -> Option<PxRect> {
    if client_w <= 0 || client_h <= 0 || m.row_h <= 0 || row < top {
        return None;
    }
    let y = m.header_h.saturating_add(((row - top) as i32).saturating_mul(m.row_h));
    if y >= client_h {
        return None;
    }
    let inf = m.inflate;
    let mut top_px = y.saturating_sub(inf);
    let mut bot = y.saturating_add(m.row_h).saturating_add(inf);
    if top_px < m.header_h {
        top_px = m.header_h;
    }
    if bot > client_h {
        bot = client_h;
    }
    if bot <= top_px {
        return None;
    }
    Some(PxRect { left: inf.saturating_neg(), top: top_px, right: client_w.saturating_add(inf), bottom: bot })
}

/// One rectangle per row whose hover changed. The same row yields nothing.
pub(crate) fn hover_rows(prev: Option<usize>, next: Option<usize>) -> Option<[Option<usize>; 2]> {
    if prev == next { None } else { Some([prev, next]) }
}

/// Rows to repaint when the pointer moves. The row it left, the row it entered,
/// and one neighbour each side. The neighbour owns the shared edge, so a paint
/// of only the hot row leaves a line between selected files.
pub(crate) fn hover_paint_rows(prev: Option<usize>, next: Option<usize>, count: usize) -> Vec<usize> {
    if prev == next || count == 0 {
        return Vec::new();
    }
    let last = count - 1;
    let mut out = Vec::new();
    for row in [prev, next].into_iter().flatten() {
        let start = row.saturating_sub(1);
        let end = row.saturating_add(1).min(last);
        for index in start..=end {
            if index < count && !out.contains(&index) {
                out.push(index);
            }
        }
    }
    out
}

/// Rows a partial paint has to draw, not only the ones whose clip was invalidated.
///
/// The clip is inflated by 2 px into the neighbour and then filled with the
/// window background. Without the neighbour in the frame, that fill stays as a
/// white line under the row above.
pub(crate) fn with_vertical_neighbours(rows: &[usize], count: usize) -> Vec<usize> {
    let mut out = rows.to_vec();
    if count == 0 {
        return out;
    }
    let last = count - 1;
    for &row in rows {
        for index in [row.saturating_sub(1), row.saturating_add(1).min(last)] {
            if index < count && index != row && !out.contains(&index) {
                out.push(index);
            }
        }
    }
    out
}

pub(crate) fn invalidate_rects(rows: &[Option<usize>], top: usize, m: &Metrics, client_w: i32, client_h: i32) -> Vec<PxRect> {
    let mut out = Vec::new();
    for row in rows.iter().copied().flatten() {
        if let Some(rect) = row_invalidate_rect(row, top, m, client_w, client_h) {
            if !out.contains(&rect) {
                out.push(rect);
            }
        }
    }
    out
}

/// Body of one on-screen row, without the invalidate inflate.
fn row_body(row: usize, top: usize, m: &Metrics, client_w: i32, client_h: i32) -> Option<PxRect> {
    if client_w <= 0 || m.row_h <= 0 || row < top {
        return None;
    }
    let y = m.header_h.saturating_add(((row - top) as i32).saturating_mul(m.row_h));
    if y >= client_h {
        return None;
    }
    let bot = y.saturating_add(m.row_h).min(client_h);
    if bot <= y {
        return None;
    }
    Some(PxRect { left: 0, top: y, right: client_w, bottom: bot })
}

/// Rows whose body intersects `update`. A gap between two update rects is not filled in.
pub(crate) fn rows_touching(updates: &[PxRect], top: usize, count: usize, m: &Metrics, client_w: i32, client_h: i32) -> Vec<usize> {
    if count == 0 || updates.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for row in top..count {
        let Some(body) = row_body(row, top, m, client_w, client_h) else { break };
        if updates.iter().copied().any(|update| intersects(body, update)) {
            out.push(row);
        }
    }
    out
}

/// True when `update` covers more than about 60% of the client.
pub(crate) fn update_covers_most(update: PxRect, client_w: i32, client_h: i32) -> bool {
    if client_w <= 0 || client_h <= 0 {
        return true;
    }
    let w = (update.right.max(update.left) - update.left).max(0) as i64;
    let h = (update.bottom.max(update.top) - update.top).max(0) as i64;
    let list = (client_w as i64).saturating_mul(client_h as i64);
    if list <= 0 {
        return true;
    }
    w.saturating_mul(h).saturating_mul(100) > list.saturating_mul(FULL_PAINT_PERCENT)
}

pub(crate) fn default_widths(dpi: i32) -> [i32; 4] {
    let dpi = dpi.max(96);
    WIDTH_96.map(|w| px(dpi, w).max(1))
}

/// Top of a row icon centred in its row, on a whole pixel. A half-pixel top blurs the crisp 16 px bitmap.
pub(crate) fn row_icon_top(top: i32, row_h: i32, icon: i32) -> i32 {
    top + (row_h - icon) / 2
}

/// Explorer's Details view draws the name icon 6 DIP right of the row padding, and the label keeps its place.
/// `pad_x` is 12 DIP, so half of it is the indent at every DPI.
pub(crate) fn name_icon_indent(pad_x: i32) -> i32 {
    pad_x.max(0) / 2
}

pub(crate) fn col_index(column: Column) -> usize {
    COLUMNS.iter().position(|c| *c == column).unwrap_or(0)
}

pub(crate) fn col_left(widths: &[i32; 4], index: usize) -> i32 {
    widths[..index.min(4)].iter().sum()
}

pub(crate) fn content_width(widths: &[i32; 4]) -> i32 {
    widths.iter().sum()
}

/// Width of the columns actually on screen, in display order.
pub(crate) fn shown_width(widths: &[i32; 4], shown: &[Column]) -> i32 {
    if shown == COLUMNS.as_slice() {
        return content_width(widths);
    }
    shown.iter().map(|column| widths[col_index(*column)]).sum()
}

/// Left edge of display slot `index`. `index` is not a [`Column`] slot.
pub(crate) fn shown_left(widths: &[i32; 4], shown: &[Column], index: usize) -> i32 {
    if shown == COLUMNS.as_slice() {
        return col_left(widths, index);
    }
    shown[..index.min(shown.len())].iter().map(|column| widths[col_index(*column)]).sum()
}

/// Rows `[start, end)` to paint. `end` is one past the last painted row,
/// including the extra row past the visible ones.
pub(crate) fn visible_band(top: usize, body_h: i32, row_h: i32, count: usize) -> (usize, usize) {
    if count == 0 || row_h <= 0 || body_h <= 0 {
        let start = top.min(count);
        return (start, start);
    }
    let shown = (body_h as usize).div_ceil(row_h as usize).saturating_add(1);
    let start = top.min(count);
    let end = start.saturating_add(shown).min(count);
    (start, end)
}

/// Fully visible body rows. At least one when the body is shorter than a row.
pub(crate) fn page_rows(body_h: i32, row_h: i32) -> usize {
    if row_h <= 0 {
        return 1;
    }
    ((body_h.max(0) / row_h) as usize).max(1)
}

pub(crate) fn clamp_top(top: usize, count: usize, page: usize) -> usize {
    let max = count.saturating_sub(page.max(1));
    top.min(max)
}

/// Top row after a re-sort. `anchor` is the listing index that was at the top.
pub(crate) fn anchor_row(rows: &[u32], anchor: Option<u32>, page: usize) -> usize {
    let count = rows.len();
    if count == 0 {
        return 0;
    }
    let raw = match anchor {
        Some(id) => rows.iter().position(|&row| row == id).unwrap_or(0),
        None => 0,
    };
    clamp_top(raw, count, page)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hit {
    None,
    Header(Column),
    /// Right edge of this column.
    Divider(usize),
    /// Index into the filtered view, not the listing.
    Row(usize),
    /// Group header. The index is the band, so Left/Right can collapse it later.
    Group(usize),
}

pub(crate) fn hit_test(x: i32, y: i32, scroll_x: i32, top: usize, m: &Metrics, widths: &[i32; 4], count: usize) -> Hit {
    hit_shown(x, y, scroll_x, top, m, widths, &COLUMNS, count)
}

/// Header hit for a visible column list. A divider is the [`Column`] slot, so a drag
/// writes `widths[slot]` even when the on-screen order is not Name, Date, Type, Size.
pub(crate) fn hit_shown(x: i32, y: i32, scroll_x: i32, top: usize, m: &Metrics, widths: &[i32; 4], shown: &[Column], count: usize) -> Hit {
    if x < 0 || y < 0 {
        return Hit::None;
    }
    let content_x = x.saturating_add(scroll_x);
    if y < m.header_h {
        return header_shown(content_x, m, widths, shown);
    }
    if m.row_h <= 0 || count == 0 {
        return Hit::None;
    }
    let row = top.saturating_add(((y - m.header_h) / m.row_h) as usize);
    if row < count { Hit::Row(row) } else { Hit::None }
}

fn header_shown(content_x: i32, m: &Metrics, widths: &[i32; 4], shown: &[Column]) -> Hit {
    if content_x < 0 {
        return Hit::None;
    }
    let slop = (m.divider / 2).max(1);
    let mut x = 0i32;
    for column in shown {
        let slot = col_index(*column);
        let width = widths[slot];
        let right = x.saturating_add(width);
        if content_x >= right.saturating_sub(slop) && content_x < right.saturating_add(slop) {
            return Hit::Divider(slot);
        }
        if content_x >= x && content_x < right {
            return Hit::Header(*column);
        }
        x = right;
    }
    Hit::None
}

/// Sort chevron in physical pixels. Centred on the column, in the top of the header.
/// Ascending points up. The stroke is one DIP. Measured on the ItemsView header:
/// a `#595959` `^` / `v` about 8 by 5 px, not a triangle at the right of the label.
pub(crate) fn sort_chevron(left: i32, width: i32, ascending: bool, dpi: i32) -> [(f32, f32); 3] {
    let scale = dpi.max(96) as f32 / 96.0;
    let mid = left as f32 + width.max(1) as f32 * 0.5;
    let half = 4.0 * scale;
    let top = 0.5 * scale;
    let bot = 4.0 * scale;
    if ascending {
        [(mid - half, bot), (mid, top), (mid + half, bot)]
    } else {
        [(mid - half, top), (mid, bot), (mid + half, top)]
    }
}

pub(crate) fn sort_chevron_stroke(dpi: i32) -> f32 {
    (dpi.max(96) as f32 / 96.0).max(1.0)
}

/// The pointer moved far enough to be a header reorder, not a click.
pub(crate) fn header_drag_past(dx: i32, dy: i32, threshold: i32) -> bool {
    let threshold = threshold.max(1);
    dx.abs() >= threshold || dy.abs() >= threshold
}

/// Where `from` lands in the final order. `content_x` is in the original layout.
/// Past the midpoint of another column, the dragged column sits on that side of it.
pub(crate) fn reorder_slot(shown: &[Column], from: usize, content_x: i32, widths: &[i32; 4]) -> usize {
    let len = shown.len();
    if len == 0 || from >= len {
        return 0;
    }
    let mut x = 0i32;
    for (i, column) in shown.iter().enumerate() {
        let w = widths[col_index(*column)].max(1);
        if content_x < x + w {
            if i == from {
                return from;
            }
            let mut slot = if content_x < x + w / 2 { i } else { i + 1 };
            if slot > from {
                slot -= 1;
            }
            return slot.min(len - 1);
        }
        x += w;
    }
    len - 1
}

/// `shown` with the column at `from` moved to `slot`. Same order when the indexes match.
pub(crate) fn moved_columns(shown: &[Column], from: usize, slot: usize) -> Vec<Column> {
    let mut next = shown.to_vec();
    if from >= next.len() || slot >= next.len() || from == slot {
        return next;
    }
    let column = next.remove(from);
    next.insert(slot, column);
    next
}

/// Name-cell text span in client pixels. The icon stays on the Name column, wherever it sits.
pub(crate) fn name_label_span(shown: &[Column], widths: &[i32; 4], pad: i32, icon: i32, gap: i32, scroll_x: i32) -> Option<(i32, i32)> {
    let display = shown.iter().position(|column| *column == Column::Name)?;
    let left = shown_left(widths, shown, display) - scroll_x;
    let text_x = left + pad + icon + gap;
    let text_right = left + widths[col_index(Column::Name)] - pad;
    Some((text_x, text_right))
}

pub(crate) fn resize_width(width: i32, min_col: i32) -> i32 {
    width.max(min_col)
}

/// Widest sample plus padding, and at least `min_col`.
pub(crate) fn fitted_width(header: i32, cells: &[i32], pad: i32, min_col: i32) -> i32 {
    let widest = cells.iter().copied().max().unwrap_or(0).max(header);
    widest.saturating_add(pad).max(min_col)
}

pub(crate) fn clamp_hscroll(x: i32, content: i32, view: i32) -> i32 {
    let max = (content - view).max(0);
    x.clamp(0, max)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Move {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cursor {
    pub focus: usize,
    pub top: usize,
}

pub(crate) fn move_cursor(cur: Cursor, count: usize, page: usize, mv: Move) -> Cursor {
    if count == 0 {
        return Cursor { focus: 0, top: 0 };
    }
    let page = page.max(1);
    let last = count - 1;
    let focus = cur.focus.min(last);
    let focus = match mv {
        Move::Up => focus.saturating_sub(1),
        Move::Down => (focus + 1).min(last),
        Move::PageUp => page_row(focus, cur.top, count, page, false),
        Move::PageDown => page_row(focus, cur.top, count, page, true),
        Move::Home => 0,
        Move::End => last,
    };
    let top = reveal(focus, cur.top, page, count);
    Cursor { focus, top }
}

/// Rows a page key scrolls once focus is already on the edge. One fully visible row stays,
/// so the old edge becomes the first row of the next page. A one-row page still moves.
fn page_span(page: usize) -> usize {
    page.max(1).saturating_sub(1).max(1)
}

/// Explorer page move. `page` is fully visible rows; a partial bottom row is not one of them.
/// Page Down lands on the last fully visible row and does not scroll. A second press scrolls
/// by [`page_span`] and lands on the new last fully visible row. Page Up is the mirror.
fn page_row(focus: usize, top: usize, count: usize, page: usize, down: bool) -> usize {
    let page = page.max(1);
    let last = count - 1;
    let top = clamp_top(top, count, page).min(last);
    let focus = focus.min(last);
    let max_top = count.saturating_sub(page);
    let span = page_span(page);
    if down {
        let edge = top.saturating_add(page - 1).min(last);
        if focus < edge {
            edge
        } else if top >= max_top {
            last
        } else {
            let new_top = top.saturating_add(span).min(max_top);
            new_top.saturating_add(page - 1).min(last)
        }
    } else if focus > top {
        top
    } else {
        top.saturating_sub(span)
    }
}

pub(crate) fn reveal(focus: usize, top: usize, page: usize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let page = page.max(1).min(count);
    let focus = focus.min(count - 1);
    let top = if focus < top {
        focus
    } else if focus >= top.saturating_add(page) {
        focus + 1 - page
    } else {
        top
    };
    clamp_top(top, count, page)
}

/// One notch of a standard wheel is 120. High-resolution wheels add less.
pub(crate) const WHEEL_DELTA: i32 = 120;
/// `lines` is negative when the system setting is "one screen".
pub(crate) fn wheel_rows(carry: &mut i32, delta: i32, lines: i32) -> i32 {
    if lines < 0 {
        *carry = 0;
        return if delta > 0 { -1 } else if delta < 0 { 1 } else { 0 };
    }
    // A reversed wheel starts a fresh notch; a leftover of the old direction must not eat it.
    if *carry != 0 && delta != 0 && (*carry > 0) != (delta > 0) {
        *carry = 0;
    }
    *carry = carry.saturating_add(delta);
    let notches = *carry / WHEEL_DELTA;
    *carry -= notches * WHEEL_DELTA;
    -notches * lines.max(0)
}

/// Rows to scroll for `steps` notches. `lines < 0` means "one screen": one page per notch.
pub(crate) fn wheel_delta_rows(steps: i32, lines: i32, page_rows: i32) -> i32 {
    if lines < 0 { steps * page_rows.max(1) } else { steps }
}

pub(crate) fn first_direction(column: Column) -> Direction {
    match column {
        Column::DateModified | Column::Size => Direction::Descending,
        Column::Name | Column::Type => Direction::Ascending,
    }
}

pub(crate) fn next_sort(cur: SortSpec, clicked: Column) -> SortSpec {
    let direction = if cur.column == clicked { flip(cur.direction) } else { first_direction(clicked) };
    SortSpec { column: clicked, direction, folders: cur.folders }
}

fn flip(direction: Direction) -> Direction {
    match direction {
        Direction::Ascending => Direction::Descending,
        Direction::Descending => Direction::Ascending,
    }
}

/// Restoring a shell scroll position is cheap only for a real list-view of a modest size.
pub(crate) fn shell_scroll_is_cheap(list_view: bool, count: i32) -> bool {
    list_view && count > 0 && count <= 4096
}

/// Why a scroll redraws the whole body instead of moving pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FullReason {
    /// Resize, DPI, theme, sort, new data, device loss, or a horizontal scroll.
    /// The label is the paint reason already used by the window.
    Blocked(&'static str),
    /// The delta is not within a pixel of a whole number of row heights.
    Unaligned,
    /// The kept band would be under one row, so almost nothing can move.
    Jump,
    /// The top row did not change.
    Still,
}

/// What a vertical scroll should do with the pixels already on the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollPaint {
    Blit(BlitBand),
    Full(FullReason),
}

/// Client box for [`scroll_paint`]. Heights are physical pixels. `inflate` is about 2 DIP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ScrollBox {
    pub row_h: i32,
    pub header_h: i32,
    pub client_w: i32,
    pub client_h: i32,
    pub inflate: i32,
}

/// `dy` is the pixel shift of body content. Positive moves existing pixels up
/// (the user scrolled down). `exposed` is the new band plus about 2 DIP on the
/// leading edge. `partial` is a row that was clipped by the client, at its new
/// position. The header is not in either rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BlitBand {
    pub dy: i32,
    pub exposed: PxRect,
    pub partial: Option<PxRect>,
}

/// Decide a vertical scroll. `delta_px` is `(new_top - old_top) * row_h`.
/// A horizontal scroll is not passed here: the header moves with the columns,
/// so that path stays a full paint. `force` covers resize, DPI, theme, sort,
/// new data, and device loss.
pub(crate) fn scroll_paint(delta_px: i32, view: ScrollBox, force: Option<FullReason>) -> ScrollPaint {
    if let Some(reason) = force {
        return ScrollPaint::Full(reason);
    }
    if view.row_h <= 0 || view.client_w <= 0 || view.client_h <= view.header_h {
        return ScrollPaint::Full(FullReason::Jump);
    }
    if delta_px == 0 {
        return ScrollPaint::Full(FullReason::Still);
    }
    if delta_px == i32::MIN {
        return ScrollPaint::Full(FullReason::Jump);
    }
    let row_h = view.row_h;
    let mag = delta_px.abs();
    let rem = mag % row_h;
    let near_down = rem <= SCROLL_ROW_SLOP;
    let near_up = rem != 0 && row_h - rem <= SCROLL_ROW_SLOP;
    if !near_down && !near_up {
        return ScrollPaint::Full(FullReason::Unaligned);
    }
    let rows = if near_up { mag / row_h + 1 } else { mag / row_h };
    let shift = rows.saturating_mul(row_h);
    if shift <= 0 {
        return ScrollPaint::Full(FullReason::Still);
    }
    let body_h = view.client_h - view.header_h;
    // A page leaves less than one full row of overlap. Moving that sliver ghosts
    // the rounded highlight, so the whole body is painted instead.
    if shift >= body_h || body_h - shift < row_h {
        return ScrollPaint::Full(FullReason::Jump);
    }
    let dy = if delta_px > 0 { shift } else { -shift };
    let Some(exposed) = exposed_band(dy, &view) else {
        return ScrollPaint::Full(FullReason::Jump);
    };
    ScrollPaint::Blit(BlitBand { dy, exposed, partial: partial_moved(dy, &view) })
}

fn exposed_band(dy: i32, view: &ScrollBox) -> Option<PxRect> {
    let shift = dy.abs();
    let extra = view.inflate.max(0);
    if dy > 0 {
        let top = view.client_h.saturating_sub(shift).saturating_sub(extra);
        clip_body(top, view.client_h, view)
    } else {
        let bottom = view.header_h.saturating_add(shift).saturating_add(extra);
        clip_body(view.header_h, bottom, view)
    }
}

/// The bottom row was only partly on screen. After the shift, its missing
/// pixels are not in the copied block, so the whole row is invalidated.
fn partial_moved(dy: i32, view: &ScrollBox) -> Option<PxRect> {
    let body_h = view.client_h.saturating_sub(view.header_h);
    if view.row_h <= 0 || body_h <= 0 {
        return None;
    }
    let rem = body_h % view.row_h;
    if rem == 0 {
        return None;
    }
    let old_top = view.client_h - rem;
    let new_top = old_top - dy;
    clip_body(new_top, new_top.saturating_add(view.row_h), view)
}

fn clip_body(top: i32, bottom: i32, view: &ScrollBox) -> Option<PxRect> {
    let top = top.max(view.header_h);
    let bottom = bottom.min(view.client_h);
    if bottom <= top || view.client_w <= 0 {
        return None;
    }
    Some(PxRect {
        left: view.inflate.saturating_neg(),
        top,
        right: view.client_w.saturating_add(view.inflate),
        bottom,
    })
}

/// Listing slots a divider double-click measures. The visible page, plus
/// [`AUTOFIT_PAGES`] pages above and below. Not the whole folder.
pub(crate) fn autofit_span(top: usize, page: usize, count: usize) -> std::ops::Range<usize> {
    if count == 0 {
        return 0..0;
    }
    let page = page.max(1);
    let pad = page.saturating_mul(AUTOFIT_PAGES);
    let start = top.saturating_sub(pad);
    let end = top.saturating_add(page).saturating_add(pad).min(count);
    start..end.max(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sort_name() -> SortSpec {
        SortSpec::default()
    }

    #[test]
    fn widths_and_row_height_scale_from_96_to_144() {
        assert_eq!(default_widths(96), WIDTH_96);
        assert_eq!(default_widths(144), [420, 240, 210, 135]);
        let a = metrics(96);
        let b = metrics(144);
        assert_eq!(a.row_h, explorer_row_px(96));
        assert_eq!(b.row_h, explorer_row_px(144));
        assert_eq!(a.header_h, HEADER_DIP);
        assert_eq!(b.header_h, HEADER_DIP * 144 / 96);
        assert_eq!(a.font_dip, LIST_FONT_BODY);
        // Icon cells and the rubber band keep this. The details row fill does not.
        assert_eq!(b.radius, crate::px(144, RADIUS_DIP));
        assert_ne!(a.row_h, b.row_h);
        assert_eq!(metrics(80).dpi, 96);
    }

    #[test]
    fn a_retired_rubber_band_is_filled_after_the_gesture_ends() {
        let band = PxRect { left: 10, top: 20, right: 80, bottom: 60 };
        let clear = band_clear_rect(band);
        assert!(clear.left < band.left && clear.top < band.top);
        assert!(clear.right > band.right && clear.bottom > band.bottom);
        let clips = partial_band_clips(&[], None, &[clear]);
        assert_eq!(clips, vec![clear]);
    }

    #[test]
    fn a_moving_rubber_band_fills_the_live_rect_and_the_one_it_left() {
        let live = band_clear_rect(PxRect { left: 40, top: 50, right: 120, bottom: 90 });
        let retired = band_clear_rect(PxRect { left: 10, top: 20, right: 80, bottom: 60 });
        let clips = partial_band_clips(&[], Some(live), &[retired]);
        assert!(clips.contains(&live));
        assert!(clips.contains(&retired));
    }

    #[test]
    fn row_icons_sit_on_whole_pixels() {
        assert_eq!(row_icon_top(100, 21, 16), 102);
        assert_eq!(row_icon_top(0, 26, 20), 3);
        assert_eq!(row_icon_top(7, 20, 16), 9);
    }

    #[test]
    fn details_icon_sits_six_dip_right_of_the_row_padding() {
        assert_eq!(name_icon_indent(px(96, LIST_PAD_X_DIP)), 6);
        assert_eq!(name_icon_indent(px(144, LIST_PAD_X_DIP)), 9);
        assert_eq!(name_icon_indent(-4), 0);
    }

    #[test]
    fn details_row_matches_the_measured_explorer_pitch() {
        // Live measurement at 96 DPI: UIItem pitch 21 px. 120 and 144 follow shell MulDiv.
        assert_eq!(explorer_row_px(96), 21);
        assert_eq!(explorer_row_px(120), 26);
        assert_eq!(explorer_row_px(144), 32);
        assert_eq!(metrics(96).row_h, 21);
        assert_eq!(metrics(120).row_h, 26);
        assert_eq!(metrics(144).row_h, 32);
        assert_eq!(crate::LIST_ROW_DIP, 28, "small-icon tiles stay 28 DIP");
        assert_eq!(explorer_font_px(96), 12);
        assert_eq!(explorer_font_px(120), 15);
        assert_eq!(explorer_font_px(144), 18);
        for dpi in [96, 120, 144] {
            let row = explorer_row_px(dpi);
            let icon = crate::px(dpi, 16);
            let font = explorer_font_px(dpi);
            let icon_y = (row - icon) / 2;
            assert!(icon <= row, "dpi {dpi}");
            assert!(icon_y >= 0 && icon_y + icon <= row, "dpi {dpi}");
            assert!(font + 4 <= row, "dpi {dpi} font {font} row {row}");
        }
        let header = metrics(96).header_h;
        let first = detail_row_fill(400, header, 21, 0);
        let next = detail_row_fill(400, header + 21, 21, 0);
        assert_eq!(first.radius, 0);
        assert_eq!(next.radius, 0);
        assert_eq!(first.left, 0);
        assert_eq!(first.right, 400);
        assert_eq!(first.bottom, next.top, "adjacent rows share an edge");
        assert_eq!(next.bottom - next.top, 21);
    }

    #[test]
    fn visible_band_is_the_window_plus_one_row() {
        assert_eq!(visible_band(0, 100, 20, 1000), (0, 6));
        assert_eq!(visible_band(50, 100, 20, 1000), (50, 56));
        assert_eq!(visible_band(998, 100, 20, 1000), (998, 1000));
        assert_eq!(visible_band(0, 0, 20, 10), (0, 0));
        assert_eq!(visible_band(3, 40, 20, 0), (0, 0));
    }

    #[test]
    fn hit_test_covers_header_divider_and_scrolled_rows() {
        let m = metrics(96);
        let w = default_widths(96);
        assert_eq!(hit_test(8, 4, 0, 0, &m, &w, 100), Hit::Header(Column::Name));
        assert_eq!(hit_test(280, 4, 0, 0, &m, &w, 100), Hit::Divider(0));
        assert_eq!(hit_test(280 + 160, 8, 0, 0, &m, &w, 100), Hit::Divider(1));
        assert_eq!(hit_test(280 + 80, 8, 0, 0, &m, &w, 100), Hit::Header(Column::DateModified));
        assert_eq!(hit_test(280 + 160 + 70, 4, 0, 0, &m, &w, 100), Hit::Header(Column::Type));
        assert_eq!(hit_test(280 + 160 + 140 + 20, 4, 0, 0, &m, &w, 100), Hit::Header(Column::Size));
        let body = m.header_h + 3;
        assert_eq!(hit_test(10, body, 0, 0, &m, &w, 100), Hit::Row(0));
        assert_eq!(hit_test(10, body + m.row_h, 0, 40, &m, &w, 100), Hit::Row(41));
        assert_eq!(hit_test(10, body, 200, 0, &m, &w, 100), Hit::Row(0));
        assert_eq!(hit_test(10, 4, 200, 0, &m, &w, 100), Hit::Header(Column::Name));
        assert_eq!(hit_test(100, 4, 200, 0, &m, &w, 100), Hit::Header(Column::DateModified));
        assert_eq!(hit_test(10, body, 0, 0, &m, &w, 0), Hit::None);

        let m144 = metrics(144);
        let w144 = default_widths(144);
        assert_eq!(hit_test(12, 6, 0, 0, &m144, &w144, 10), Hit::Header(Column::Name));
        assert_eq!(hit_test(420, 6, 0, 0, &m144, &w144, 10), Hit::Divider(0));
        let shown = [Column::Size, Column::Name];
        let mut narrow = w;
        narrow[col_index(Column::Size)] = 90;
        narrow[col_index(Column::Name)] = 280;
        assert_eq!(hit_shown(20, 4, 0, 0, &m, &narrow, &shown, 10), Hit::Header(Column::Size));
        assert_eq!(hit_shown(90, 4, 0, 0, &m, &narrow, &shown, 10), Hit::Divider(col_index(Column::Size)));
        assert_eq!(hit_shown(100, 4, 0, 0, &m, &narrow, &shown, 10), Hit::Header(Column::Name));
        assert_eq!(shown_width(&narrow, &shown), 370);
        assert_eq!(content_width(&w), shown_width(&w, &COLUMNS));
        assert_eq!(col_left(&w, 2), shown_left(&w, &COLUMNS, 2));
        assert_eq!(col_left(&w, 0), 0);
        assert_eq!(hit_test(8, m144.header_h + 2, 0, 7, &m144, &w144, 20), Hit::Row(7));
    }

    #[test]
    fn light_details_leave_a_fourteen_dip_strip_before_the_row() {
        assert_eq!(DETAIL_MARGIN_DIP, 14);
        assert_eq!(detail_margin_px(false, 96), 14);
        assert_eq!(detail_margin_px(false, 120), 14 * 120 / 96);
        assert_eq!(detail_margin_px(false, 144), 21);
        assert_eq!(detail_margin_px(true, 96), 0);
        assert_eq!(detail_margin_px(true, 192), 0);
        // The pointer strip does not follow the paint inset. Dark still paints from x=0.
        assert_eq!(detail_hit_margin_px(96), 14);
        assert_eq!(detail_hit_margin_px(120), 14 * 120 / 96);
        assert_eq!(detail_hit_margin_px(144), 21);
        assert_eq!(detail_hit_margin_px(192), 28);
        assert_ne!(detail_hit_margin_px(96), detail_margin_px(true, 96));

        let light = detail_row_fill(400, 28, 21, detail_margin_px(false, 96));
        assert_eq!((light.left, light.right, light.top, light.bottom, light.radius), (14, 400, 28, 49, 0));
        let dark = detail_row_fill(400, 28, 21, detail_margin_px(true, 96));
        assert_eq!(dark.left, 0, "the dark accent strip stays on the client edge");
        let wide = detail_row_fill(400, 28, 21, detail_margin_px(false, 144));
        assert_eq!(wide.left, 21);

        // The name icon stays at pad + half pad. At 96 DPI that is 18, still inside the plate.
        for dpi in [96, 120, 144] {
            let pad = px(dpi, LIST_PAD_X_DIP);
            let icon_x = pad + name_icon_indent(pad);
            let plate = detail_margin_px(false, dpi);
            assert!(icon_x > plate, "dpi {dpi}: icon {icon_x} plate {plate}");
        }

        let margin = detail_hit_margin_px(96);
        assert_eq!(detail_margin_hit(Hit::Header(Column::Name), 4, margin), Hit::Header(Column::Name));
        assert_eq!(detail_margin_hit(Hit::Divider(0), 8, margin), Hit::Divider(0));
        assert_eq!(detail_margin_hit(Hit::Group(1), 6, margin), Hit::Group(1), "the chevron lives in the strip");
        assert_eq!(detail_margin_hit(Hit::Row(3), 0, margin), Hit::None);
        assert_eq!(detail_margin_hit(Hit::Row(3), 6, margin), Hit::None, "x=6 is empty space in both themes");
        assert_eq!(detail_margin_hit(Hit::Row(3), 13, margin), Hit::None);
        assert_eq!(detail_margin_hit(Hit::Row(3), 14, margin), Hit::Row(3));
        assert_eq!(detail_margin_hit(Hit::Row(0), 10, margin), Hit::None);
        assert_eq!(detail_margin_hit(Hit::None, 4, margin), Hit::None);
        let margin144 = detail_hit_margin_px(144);
        assert_eq!(detail_margin_hit(Hit::Row(7), 6, margin144), Hit::None);
        assert_eq!(detail_margin_hit(Hit::Row(7), 20, margin144), Hit::None);
        assert_eq!(detail_margin_hit(Hit::Row(7), 21, margin144), Hit::Row(7));
    }

    #[test]
    fn fitted_width_uses_the_widest_cell_and_the_minimum() {
        assert_eq!(fitted_width(40, &[10, 80, 20], 8, 48), 88);
        assert_eq!(fitted_width(10, &[4], 2, 48), 48);
        assert_eq!(fitted_width(30, &[], 4, 10), 34);
    }

    #[test]
    fn scroll_position_is_kept_across_resort() {
        let rows: Vec<u32> = (0..10).collect();
        let anchor = Some(rows[3]);
        let resorted = vec![9, 8, 7, 3, 2, 1, 0, 4, 5, 6];
        let top = anchor_row(&resorted, anchor, 4);
        assert_eq!(resorted[top], 3);
        assert_eq!(anchor_row(&resorted, Some(3), 4), 3);
        assert_eq!(anchor_row(&rows, None, 4), 0);
        let end = anchor_row(&rows, Some(9), 4);
        assert_eq!(rows[end], 6);
        assert_eq!(anchor_row(&[], Some(1), 4), 0);
    }

    #[test]
    fn keys_and_wheel_move_the_cursor() {
        let cur = Cursor { focus: 10, top: 8 };
        assert_eq!(move_cursor(cur, 100, 5, Move::Up).focus, 9);
        assert_eq!(move_cursor(cur, 100, 5, Move::Down).focus, 11);
        // Page 5 from top 8: the last fully visible row is 12, so focus 10 moves there and does not scroll.
        assert_eq!(move_cursor(cur, 100, 5, Move::PageDown), Cursor { focus: 12, top: 8 });
        // Already on that edge: scroll by page-1, so row 12 becomes the new top and focus is the new edge.
        assert_eq!(move_cursor(Cursor { focus: 12, top: 8 }, 100, 5, Move::PageDown), Cursor { focus: 16, top: 12 });
        assert_eq!(move_cursor(cur, 100, 5, Move::Home), Cursor { focus: 0, top: 0 });
        assert_eq!(move_cursor(cur, 100, 5, Move::End).focus, 99);
        let mut carry = 0;
        assert_eq!(wheel_rows(&mut carry, 120, 3), -3);
        assert_eq!(carry, 0);
        assert_eq!(wheel_rows(&mut carry, 40, 3), 0);
        assert_eq!(wheel_rows(&mut carry, 80, 3), -3);
        assert_eq!(wheel_rows(&mut carry, 120, -1), -1);
        let mut carry = 105;
        assert_eq!(wheel_rows(&mut carry, -120, 3), 3);
        assert_eq!(carry, 0);
        let mut carry = 105;
        assert_eq!(wheel_rows(&mut carry, 15, 3), -3);
        assert_eq!(carry, 0);
        let mut carry = -15;
        assert_eq!(wheel_rows(&mut carry, 120, 3), -3);
        assert_eq!(carry, 0);
        let mut carry = 0;
        assert_eq!((0..8).map(|_| wheel_rows(&mut carry, -15, 3)).sum::<i32>(), 3);
        assert_eq!(carry, 0);
        assert_eq!(wheel_delta_rows(3, 3, 29), 3);
        assert_eq!(wheel_delta_rows(-3, 3, 29), -3);
        assert_eq!(wheel_delta_rows(1, -1, 29), 29);
        assert_eq!(wheel_delta_rows(-1, -1, 29), -29);
        assert_eq!(wheel_delta_rows(2, -1, 0), 2);
        assert!(!shell_scroll_is_cheap(false, 10));
        assert!(shell_scroll_is_cheap(true, 10));
        assert!(!shell_scroll_is_cheap(true, 5000));
    }

    #[test]
    fn page_down_lands_on_the_visible_edge_then_scrolls_one_page() {
        // 10 fully visible rows. A body that also shows 10 px of the next row still counts as 10.
        assert_eq!(page_rows(10 * 21 + 10, 21), 10);
        let page = page_rows(10 * 21 + 10, 21);
        assert_eq!(move_cursor(Cursor { focus: 3, top: 0 }, 80, page, Move::PageDown), Cursor { focus: 9, top: 0 });
        assert_eq!(move_cursor(Cursor { focus: 9, top: 0 }, 80, page, Move::PageDown), Cursor { focus: 18, top: 9 });
        // The partial row (index 10) is not the landing spot while focus is still above the edge.
        assert_ne!(move_cursor(Cursor { focus: 3, top: 0 }, 80, page, Move::PageDown).focus, 10);
        // Already on the last page: clamp, and do not scroll backward.
        assert_eq!(move_cursor(Cursor { focus: 75, top: 70 }, 80, page, Move::PageDown), Cursor { focus: 79, top: 70 });
        assert_eq!(move_cursor(Cursor { focus: 79, top: 70 }, 80, page, Move::PageDown), Cursor { focus: 79, top: 70 });
        // One page still fits before the end.
        assert_eq!(move_cursor(Cursor { focus: 69, top: 60 }, 80, page, Move::PageDown), Cursor { focus: 78, top: 69 });
    }

    #[test]
    fn page_up_mirrors_the_visible_edge() {
        assert_eq!(move_cursor(Cursor { focus: 25, top: 20 }, 80, 10, Move::PageUp), Cursor { focus: 20, top: 20 });
        assert_eq!(move_cursor(Cursor { focus: 20, top: 20 }, 80, 10, Move::PageUp), Cursor { focus: 11, top: 11 });
        assert_eq!(move_cursor(Cursor { focus: 5, top: 0 }, 80, 10, Move::PageUp), Cursor { focus: 0, top: 0 });
        assert_eq!(move_cursor(Cursor { focus: 0, top: 0 }, 80, 10, Move::PageUp), Cursor { focus: 0, top: 0 });
        assert_eq!(move_cursor(Cursor { focus: 0, top: 0 }, 0, 10, Move::PageDown), Cursor { focus: 0, top: 0 });
    }

    #[test]
    fn header_click_toggles_and_picks_explorers_first_direction() {
        use crate::pane::native::model::FolderPlacement;
        let name = sort_name();
        assert_eq!(name.folders, FolderPlacement::AlwaysFirst);
        let again = next_sort(name, Column::Name);
        assert_eq!(again.column, Column::Name);
        assert_eq!(again.direction, Direction::Descending);
        assert_eq!(again.folders, FolderPlacement::AlwaysFirst);
        let date = next_sort(name, Column::DateModified);
        assert_eq!(date.direction, Direction::Descending);
        assert_eq!(date.folders, FolderPlacement::AlwaysFirst);
        let size = next_sort(name, Column::Size);
        assert_eq!(size.direction, Direction::Descending);
        assert_eq!(size.folders, FolderPlacement::AlwaysFirst);
        let flipped = next_sort(size, Column::Size);
        assert_eq!(flipped.direction, Direction::Ascending);
        assert_eq!(flipped.folders, FolderPlacement::AlwaysFirst);
    }

    #[test]
    fn name_header_label_is_eleven_dip_past_the_other_columns() {
        let name = header_label_rect(0, 280, 28, 96, true);
        assert_eq!((name.left, name.top, name.right, name.bottom), (17, 0, 274, 28));
        let date = header_label_rect(280, 160, 28, 96, false);
        assert_eq!((date.left, date.right), (286, 434));
        let size = header_label_rect(440, 90, 28, 96, false);
        assert_eq!(size.left, 446);
        // 144 DPI: 6*144/96 = 9, 11*144/96 = 16, so Name starts at 25.
        let name_hi = header_label_rect(0, 420, 42, 144, true);
        assert_eq!(name_hi.left, 25);
        assert_eq!(name_hi.bottom, 42);
        assert_eq!(name_hi.right, 420 - 9);
        let date_hi = header_label_rect(420, 240, 42, 144, false);
        assert_eq!(date_hi.left, 420 + 9);
        // A reordered Name column keeps the extra inset inside that column.
        let moved = header_label_rect(280, 280, 28, 96, true);
        assert_eq!(moved.left, 280 + 17);
        assert_eq!(header_label_rect(-40, 280, 28, 96, true).left, -40 + 17);
    }

    fn sort_chevron_sits_on_the_column_centre() {
        let up = sort_chevron(0, 280, true, 96);
        assert_eq!(up[1].0, 140.0);
        assert!(up[1].1 < up[0].1 && up[1].1 < up[2].1, "ascending points up");
        assert_eq!(up[0].0, 136.0);
        assert_eq!(up[2].0, 144.0);
        let date = sort_chevron(280, 160, false, 96);
        assert_eq!(date[1].0, 360.0);
        assert!(date[1].1 > date[0].1, "descending points down");
        assert_eq!(sort_chevron_stroke(96), 1.0);
        assert_eq!(sort_chevron_stroke(144), 1.5);
        let wide = sort_chevron(0, 420, true, 144);
        assert_eq!(wide[1].0, 210.0);
        assert_eq!(wide[0].0, 204.0);
    }

    #[test]
    fn reorder_moves_size_before_date_and_keeps_a_click() {
        let shown = [Column::Name, Column::DateModified, Column::Type, Column::Size];
        let widths = WIDTH_96;
        assert!(!header_drag_past(2, 1, 4));
        assert!(header_drag_past(4, 0, 4));
        assert_eq!(reorder_slot(&shown, 3, 300, &widths), 1, "before the date midpoint");
        assert_eq!(moved_columns(&shown, 3, 1), vec![Column::Name, Column::Size, Column::DateModified, Column::Type]);
        assert_eq!(reorder_slot(&shown, 3, 400, &widths), 2, "past the date midpoint, still before type");
        assert_eq!(reorder_slot(&shown, 3, 600, &widths), 3, "still inside the dragged column");
        assert_eq!(moved_columns(&shown, 3, 3), shown.to_vec());
        assert_eq!(reorder_slot(&shown, 0, 400, &widths), 1, "name past the date midpoint");
        assert_eq!(moved_columns(&shown, 0, 1), vec![Column::DateModified, Column::Name, Column::Type, Column::Size]);
        let (x, right) = name_label_span(&shown, &widths, 12, 16, 8, 0).unwrap();
        assert_eq!(x, 36);
        assert_eq!(right, 280 - 12);
        let reordered = moved_columns(&shown, 0, 2);
        let (x, right) = name_label_span(&reordered, &widths, 12, 16, 8, 0).unwrap();
        assert_eq!(x, 160 + 140 + 12 + 16 + 8);
        assert_eq!(right, 160 + 140 + 280 - 12);
    }

    #[test]
    fn theme_colours_follow_tokens_and_tint_with_the_accent() {
        let light = list_colors(false);
        let dark = list_colors(true);
        assert_eq!(light.bg, LIST_BG_LIGHT);
        assert_eq!(light.header, LIST_BG_LIGHT);
        assert_eq!(light.text, 0x000000);
        assert_eq!(light.column, LIST_COLUMN_LIGHT);
        assert_eq!(dark.column, LIST_COLUMN_DARK);
        assert_eq!(text_smooth(false, 2), TextSmooth::Off);
        assert_eq!(text_smooth(true, 1), TextSmooth::Gray);
        assert_eq!(text_smooth(true, 2), TextSmooth::ClearType);
        assert_eq!(text_smooth(true, 0), TextSmooth::Gray);
        assert_eq!(light.sub, SUB_LIGHT);
        assert_eq!(light.line, LINE_LIGHT);
        assert_eq!(light.line_strong, LIST_LINE_STRONG_LIGHT);
        assert_eq!(dark.bg, LIST_BG_DARK);
        assert_eq!(dark.text, 0xFFFFFF);
        assert_eq!(dark.line, LINE_DARK);
        assert_eq!(dark.line_strong, LIST_LINE_STRONG_DARK);
        assert_eq!(light.accent, ACCENT);
        assert_eq!(dark.accent, ACCENT);
        assert_eq!(light.header_text, 0x4C607A);
        assert_eq!(light.header_rule, 0xE5E5E5);
        assert_eq!(light.sort_mark, 0x595959);
        assert_eq!(dark.header_text, 0xDEDEDE);
        assert_eq!(dark.header_rule, LIST_BG_DARK);
        assert_eq!(light.group_text, 0x1E3287);
        assert_eq!(light.group_line, 0xE5E5E5);
        assert_eq!(dark.group_text, 0xFFFFFF);
        assert_eq!(dark.sort_mark, 0xC6C6C6);
        assert_eq!(light.hover, LIST_HOVER_LIGHT);
        assert_eq!(dark.hover, LIST_HOVER_DARK);
        assert_ne!(light.bg, dark.bg);
    }

    #[test]
    fn row_style_picks_the_approved_colour_for_each_state() {
        for dark in [false, true] {
            let (normal, bar) = row_style(dark, RowLook::Normal);
            assert_eq!(normal, list_colors(dark).bg);
            assert_eq!(bar, None);
            let (hover, bar) = row_style(dark, RowLook::Hover);
            assert_eq!(hover, list_colors(dark).hover);
            assert_eq!(bar, None);
            let (focus, bar) = row_style(dark, RowLook::SelectedFocus);
            assert_eq!(focus, list_colors(dark).sel_focus);
            assert_eq!(bar, list_colors(dark).bar_focus);
            let (hot, bar) = row_style(dark, RowLook::SelectedFocusHover);
            assert_eq!(hot, list_colors(dark).sel_focus_hover);
            assert_eq!(bar, list_colors(dark).bar_focus);
            let (idle, bar) = row_style(dark, RowLook::SelectedIdle);
            assert_eq!(idle, list_colors(dark).sel_idle);
            assert_eq!(bar, list_colors(dark).bar_idle);
            let (idle_hot, bar) = row_style(dark, RowLook::SelectedIdleHover);
            assert_eq!(idle_hot, list_colors(dark).sel_idle_hover);
            assert_eq!(bar, list_colors(dark).bar_idle);
        }
        assert_eq!(row_style(false, RowLook::SelectedFocus).0, 0xCCE8FF);
        assert_eq!(row_style(false, RowLook::SelectedFocus).1, None);
        assert_eq!(row_style(false, RowLook::SelectedFocusHover).0, 0xCCE8FF);
        assert_eq!(row_style(false, RowLook::SelectedIdle).0, 0xD9D9D9);
        assert_eq!(row_style(false, RowLook::SelectedIdle).1, None);
        assert_eq!(row_style(false, RowLook::SelectedIdleHover).0, 0xD9D9D9);
        assert_eq!(row_style(false, RowLook::Hover).0, 0xE5F3FF);
        assert_eq!(row_style(false, RowLook::Hover).1, None);
        assert_eq!(list_colors(false).sel_border, Some(0x99D1FF));
        assert_eq!(list_colors(false).sel_idle_border, None);
        assert_eq!(list_colors(false).sel_focus_hover, list_colors(false).sel_focus);
        assert_eq!(list_colors(false).sel_idle_hover, list_colors(false).sel_idle);
        assert_eq!(row_style(true, RowLook::SelectedFocus).0, 0x165772);
        assert_eq!(row_style(true, RowLook::SelectedFocus).1, Some(0x0A9BD6));
        assert_eq!(row_style(true, RowLook::SelectedFocusHover).0, 0x165772);
        assert_eq!(row_style(true, RowLook::SelectedFocusHover).1, Some(0x0A9BD6));
        assert_eq!(row_style(true, RowLook::SelectedIdle).0, 0x165772);
        assert_eq!(row_style(true, RowLook::SelectedIdle).1, Some(0x0A9BD6));
        assert_eq!(row_style(true, RowLook::SelectedIdleHover).0, 0x165772);
        assert_eq!(row_style(true, RowLook::SelectedIdleHover).1, Some(0x0A9BD6));
        assert_eq!(list_colors(true).sel_border, None);
        assert_eq!(list_colors(true).sel_idle_border, None);
        assert_eq!(list_colors(true).sel_focus_hover, list_colors(true).sel_focus);
        assert_eq!(list_colors(true).sel_idle_hover, list_colors(true).sel_idle);
        assert_eq!(row_style(true, RowLook::Hover).0, 0x202020);
        assert_eq!(row_style(true, RowLook::Hover).1, None);
        assert_eq!(empty_text_band(96, 28), (34, 33));
        assert_eq!(empty_text_band(144, 42), (42 + 9, 49));
        assert_eq!(row_look(true, true, false), RowLook::SelectedFocus);
        assert_eq!(row_look(true, true, true), RowLook::SelectedFocusHover);
        assert_eq!(row_look(true, false, false), RowLook::SelectedIdle);
        assert_eq!(row_look(true, false, true), RowLook::SelectedIdleHover);
        assert_eq!(row_look(false, true, true), RowLook::Hover);
        assert_eq!(row_look(false, false, false), RowLook::Normal);
        assert!(selection_is_live(true, true));
        assert!(!selection_is_live(true, false));
        assert!(!selection_is_live(false, true));
        assert!(!selection_is_live(false, false));
    }

    #[test]
    fn row_selected_is_true_only_for_the_four_selected_looks() {
        assert!(!row_selected(RowLook::Normal));
        assert!(!row_selected(RowLook::Hover));
        assert!(row_selected(RowLook::SelectedFocus));
        assert!(row_selected(RowLook::SelectedFocusHover));
        assert!(row_selected(RowLook::SelectedIdle));
        assert!(row_selected(RowLook::SelectedIdleHover));
    }

    #[test]
    fn meta_text_span_uses_the_six_dip_inset() {
        assert_eq!(meta_text_span(280, 160, 96), (286, 434));
        assert_eq!(meta_text_span(280, 48, 96), (286, 322));
        assert_eq!(meta_text_span(0, 90, 144), (9, 81));
        let (left, right) = meta_text_span(440, 48, 96);
        assert_eq!(right - left, 48 - 2 * META_PAD_DIP);
        assert!(right - left > 48 - 2 * LIST_PAD_X_DIP);
    }

    #[test]
    fn column_text_light_normal_is_the_measured_grey() {
        assert_eq!(column_text_color(false, RowLook::Normal, false), 0x6D6D6D);
    }

    #[test]
    fn column_text_light_selected_stays_grey() {
        assert_eq!(column_text_color(false, RowLook::SelectedFocus, false), 0x6D6D6D);
        assert_eq!(column_text_color(false, RowLook::SelectedFocusHover, false), 0x6D6D6D);
        assert_eq!(column_text_color(false, RowLook::SelectedIdle, false), 0x6D6D6D);
        assert_eq!(column_text_color(false, RowLook::SelectedIdleHover, false), 0x6D6D6D);
    }

    #[test]
    fn column_text_light_cut_stays_grey() {
        assert_eq!(column_text_color(false, RowLook::Normal, true), 0x6D6D6D);
        assert_eq!(column_text_color(false, RowLook::SelectedFocus, true), 0x6D6D6D);
    }

    #[test]
    fn column_text_light_hover_stays_grey() {
        assert_eq!(column_text_color(false, RowLook::Hover, false), 0x6D6D6D);
        assert_eq!(column_text_color(false, RowLook::Hover, true), 0x6D6D6D);
    }

    #[test]
    fn column_text_dark_is_the_measured_grey() {
        assert_eq!(column_text_color(true, RowLook::Normal, false), 0xDEDEDE);
        assert_eq!(column_text_color(true, RowLook::Hover, false), 0xDEDEDE);
        assert_eq!(column_text_color(true, RowLook::SelectedFocus, false), 0xDEDEDE);
        assert_eq!(column_text_color(true, RowLook::SelectedIdle, false), 0xDEDEDE);
        assert_eq!(column_text_color(true, RowLook::Normal, true), 0xDEDEDE);
    }

    #[test]
    fn row_rect_scales_inflates_and_stays_under_the_header() {
        let m = metrics(96);
        let row0 = row_invalidate_rect(0, 0, &m, 400, 800).unwrap();
        assert_eq!(row0.top, m.header_h);
        assert_eq!(row0.bottom, m.header_h + m.row_h + m.inflate);
        assert_eq!(row0.left, -m.inflate);
        assert_eq!(row0.right, 400 + m.inflate);
        assert_eq!(m.inflate, 2);
        assert_eq!(m.row_h, 21);
        let row1 = row_invalidate_rect(1, 0, &m, 400, 800).unwrap();
        assert_eq!(row1.top, m.header_h + m.row_h - m.inflate);

        let m144 = metrics(144);
        assert_eq!(m144.row_h, explorer_row_px(144));
        assert_eq!(m144.header_h, 28 * 144 / 96);
        assert_eq!(m144.inflate, 2 * 144 / 96);
        let row0 = row_invalidate_rect(0, 0, &m144, 600, 900).unwrap();
        assert_eq!(row0.top, m144.header_h);
        assert_eq!(row0.bottom, m144.header_h + m144.row_h + m144.inflate);
        assert_eq!(row0.left, -m144.inflate);
        assert!(row_invalidate_rect(0, 5, &m, 400, 800).is_none());
    }

    #[test]
    fn update_rect_selects_only_the_rows_it_touches() {
        let m = metrics(96);
        let body = |row: usize| m.header_h + row as i32 * m.row_h;
        let inside = PxRect { left: 0, top: body(3) + 2, right: 200, bottom: body(3) + m.row_h - 2 };
        assert_eq!(rows_touching(&[inside], 0, 20, &m, 400, 800), vec![3]);
        let gap = [
            PxRect { left: 0, top: body(1) + 1, right: 100, bottom: body(1) + 10 },
            PxRect { left: 0, top: body(4) + 1, right: 100, bottom: body(4) + 10 },
        ];
        assert_eq!(rows_touching(&gap, 0, 20, &m, 400, 800), vec![1, 4]);
        assert!(rows_touching(&[PxRect { left: 0, top: 0, right: 10, bottom: m.header_h }], 0, 20, &m, 400, 800).is_empty());
    }

    #[test]
    fn hover_change_invalidates_two_rows_and_a_repeat_invalidates_none() {
        let m = metrics(96);
        assert!(hover_rows(Some(4), Some(4)).is_none());
        let changed = hover_rows(Some(1), Some(6)).unwrap();
        let rects = invalidate_rects(&changed, 0, &m, 400, 800);
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0].top, m.header_h + m.row_h - m.inflate);
        assert_eq!(rects[1].top, m.header_h + 6 * m.row_h - m.inflate);
        let leave = hover_rows(Some(2), None).unwrap();
        assert_eq!(invalidate_rects(&leave, 0, &m, 400, 800).len(), 1);
        // The shared edge belongs to the neighbour. Leaving it out keeps a pale line.
        assert_eq!(hover_paint_rows(Some(4), Some(4), 10), Vec::<usize>::new());
        assert_eq!(hover_paint_rows(Some(3), Some(4), 10), vec![2, 3, 4, 5]);
        assert_eq!(hover_paint_rows(Some(0), None, 10), vec![0, 1]);
        assert_eq!(with_vertical_neighbours(&[3, 4, 5], 6), vec![3, 4, 5, 2]);
    }

    #[test]
    fn a_large_update_is_a_full_repaint_and_one_row_is_not() {
        let client = PxRect { left: 0, top: 0, right: 100, bottom: 100 };
        let most = PxRect { left: 0, top: 0, right: 100, bottom: 61 };
        let exact = PxRect { left: 0, top: 0, right: 100, bottom: 60 };
        let row = PxRect { left: 0, top: 40, right: 100, bottom: 68 };
        assert!(update_covers_most(most, client.right, client.bottom));
        assert!(!update_covers_most(exact, client.right, client.bottom));
        assert!(!update_covers_most(row, client.right, client.bottom));
        assert!(update_covers_most(client, 0, 100));
    }

    #[test]
    fn native_list_sources_do_not_schedule_a_repaint_timer() {
        let src = concat!(
            include_str!("win.rs"),
            include_str!("paint.rs"),
            include_str!("mod.rs"),
            include_str!("enumerate.rs"),
            include_str!("model.rs"),
            include_str!("route.rs"),
            include_str!("format.rs"),
            include_str!("kind.rs"),
            include_str!("timing.rs"),
            include_str!("textcache.rs"),
            include_str!("grid.rs"),
            include_str!("icons.rs"),
            include_str!("thumbs.rs"),
            include_str!("group.rs"),
            include_str!("open.rs"),
            include_str!("delta.rs"),
            include_str!("watch.rs"),
            include_str!("select.rs"),
            include_str!("keys.rs"),
            include_str!("clip.rs"),
            include_str!("drag_scroll.rs"),
            include_str!("filedrop.rs"),
        );
        // Five one-shot timers, and none is a repaint clock. The rubber band
        // is killed in its handler and armed again only while the button is
        // down. Slow-click rename is killed in its handler and on every cancel.
        // The rename balloon is armed when an invalid character is rejected and
        // killed when the tip hides. OLE drag autoscroll is killed in its
        // handler and on leave, drop, hide, and folder change. Properties arms
        // one raise after the sheet call and kills it in the handler. Count the
        // calls, not a comment that names the API.
        let timers: Vec<_> = src.lines().filter(|line| line.contains("SetTimer(")).collect();
        assert_eq!(timers.len(), 5, "unexpected SetTimer:\n{}", timers.join("\n"));
        assert!(timers.iter().any(|line| line.contains("BAND_TIMER")), "band autoscroll missing:\n{}", timers.join("\n"));
        assert!(timers.iter().any(|line| line.contains("RENAME_TIMER")), "slow-click rename missing:\n{}", timers.join("\n"));
        assert!(timers.iter().any(|line| line.contains("TIP_TIMER")), "rename balloon missing:\n{}", timers.join("\n"));
        assert!(timers.iter().any(|line| line.contains("DRAG_SCROLL_TIMER")), "drag autoscroll missing:\n{}", timers.join("\n"));
        assert!(timers.iter().any(|line| line.contains("PROPS_TIMER")), "properties raise missing:\n{}", timers.join("\n"));
    }

    fn box_at(dpi: i32, client_w: i32, client_h: i32) -> ScrollBox {
        let m = metrics(dpi);
        ScrollBox { row_h: m.row_h, header_h: m.header_h, client_w, client_h, inflate: m.inflate }
    }

    #[test]
    fn scroll_blit_follows_the_decision_table() {
        let view = box_at(96, 400, 800);
        let body = view.client_h - view.header_h;
        let page = body / view.row_h;
        assert!(matches!(scroll_paint(view.row_h, view, None), ScrollPaint::Blit(_)), "one row");
        assert!(matches!(scroll_paint(view.row_h * 3, view, None), ScrollPaint::Blit(_)), "three rows");
        assert!(matches!(scroll_paint(-view.row_h, view, None), ScrollPaint::Blit(_)), "one row up");
        assert!(matches!(scroll_paint(view.row_h + 1, view, None), ScrollPaint::Blit(_)), "within one pixel of a row");
        assert_eq!(scroll_paint(view.row_h / 2, view, None), ScrollPaint::Full(FullReason::Unaligned));
        assert_eq!(scroll_paint(view.row_h + 2, view, None), ScrollPaint::Full(FullReason::Unaligned));
        assert_eq!(scroll_paint(view.row_h * 100, view, None), ScrollPaint::Full(FullReason::Jump));
        assert_eq!(scroll_paint(page * view.row_h, view, None), ScrollPaint::Full(FullReason::Jump), "a page leaves under one row");
        assert_eq!(scroll_paint(0, view, None), ScrollPaint::Full(FullReason::Still));
        assert_eq!(scroll_paint(view.row_h, view, Some(FullReason::Blocked("size"))), ScrollPaint::Full(FullReason::Blocked("size")));
        assert_eq!(scroll_paint(view.row_h, view, Some(FullReason::Blocked("dpi"))), ScrollPaint::Full(FullReason::Blocked("dpi")));
        assert_eq!(scroll_paint(view.row_h, view, Some(FullReason::Blocked("theme"))), ScrollPaint::Full(FullReason::Blocked("theme")));
        assert_eq!(scroll_paint(view.row_h, view, Some(FullReason::Blocked("data"))), ScrollPaint::Full(FullReason::Blocked("data")));
        assert_eq!(scroll_paint(view.row_h, view, Some(FullReason::Blocked("device"))), ScrollPaint::Full(FullReason::Blocked("device")));
    }

    #[test]
    fn the_exposed_band_excludes_the_header_at_96_and_144() {
        let view = box_at(96, 400, 800);
        let ScrollPaint::Blit(band) = scroll_paint(view.row_h, view, None) else { panic!("one row should blit") };
        assert_eq!(view.row_h, 21);
        assert_eq!(band.dy, 21);
        assert_eq!(band.exposed.top, 800 - 21 - 2);
        assert_eq!(band.exposed.bottom, 800);
        assert_eq!(band.exposed.left, -2);
        assert_eq!(band.exposed.right, 402);
        assert!(band.exposed.top >= view.header_h);
        let partial = band.partial.expect("800 leaves a clipped bottom row");
        assert_eq!(partial.top, 763);
        assert_eq!(partial.bottom, 784);
        assert!(partial.top >= view.header_h);

        let up = scroll_paint(-view.row_h, view, None);
        let ScrollPaint::Blit(up) = up else { panic!("one row up should blit") };
        assert_eq!(up.dy, -21);
        assert_eq!(up.exposed.top, view.header_h);
        assert_eq!(up.exposed.bottom, view.header_h + 21 + 2);
        assert!(up.exposed.top >= view.header_h);

        let even_box = box_at(96, 400, view.header_h + view.row_h * 10);
        let ScrollPaint::Blit(even) = scroll_paint(even_box.row_h, even_box, None) else { panic!("even body") };
        assert!(even.partial.is_none(), "every on-screen row is whole");
        assert!(even.exposed.top >= even_box.header_h);

        let hi = box_at(144, 600, 900);
        assert_eq!(hi.row_h, 32);
        assert_eq!(hi.header_h, 42);
        assert_eq!(hi.inflate, 3);
        let ScrollPaint::Blit(hi_band) = scroll_paint(hi.row_h, hi, None) else { panic!("144 dpi") };
        assert_eq!(hi_band.dy, 32);
        assert_eq!(hi_band.exposed.top, 900 - 32 - 3);
        assert_eq!(hi_band.exposed.bottom, 900);
        assert!(hi_band.exposed.top >= hi.header_h);
        let ScrollPaint::Blit(hi_up) = scroll_paint(-hi.row_h, hi, None) else { panic!("144 dpi up") };
        assert_eq!(hi_up.exposed.top, 42);
        assert_eq!(hi_up.exposed.bottom, 42 + 32 + 3);
        assert!(hi_up.exposed.bottom <= 900);
    }

    #[test]
    fn autofit_measures_only_a_window_around_the_visible_rows() {
        let count = 100_000usize;
        let top = 40_000usize;
        let page = 25usize;
        let span = autofit_span(top, page, count);
        assert!(span.start <= top);
        assert!(span.end >= top + page);
        assert_eq!(span.start, top - page * AUTOFIT_PAGES);
        assert_eq!(span.end, top + page + page * AUTOFIT_PAGES);
        assert!(span.len() < 500, "not the whole folder: {}", span.len());
        assert!(!span.contains(&0));
        assert!(!span.contains(&(count - 1)));
        let tail = autofit_span(99_990, page, count);
        assert_eq!(tail.end, count);
        assert!(tail.start <= 99_990);
        assert!(!tail.contains(&0));
        assert_eq!(autofit_span(3, 10, 0), 0..0);
        let src = include_str!("win.rs");
        assert!(src.contains("autofit_span"), "divider fit must measure the visible window");
        assert!(!src.contains("for &row in &st.rows"), "auto-fit must not walk every row");
    }
}
