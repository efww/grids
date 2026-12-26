//! Slow-click rename, the same rule the hosted Explorer list uses.
//!
//! A plain left click on the name text of the item that was already the single
//! selected and focused item, released inside the system drag rectangle, arms a
//! one-shot timer for the system double-click time. The timer starts the
//! existing rename edit only if that gesture is still intact. Any other click
//! does not arm. The window owns the timer; this module only decides.

use super::grid;

/// Where the pointer landed. Icon views report [`Part::NameText`] only inside
/// the label rectangle, and [`Part::Icon`] only on the icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    NameText,
    Icon,
    OtherColumn,
    /// Empty space, the header, a group header, the tail of a short name, or
    /// the scrollbar gutter (the scrollbar itself is non-client).
    Blank,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// What the window knows when the left button comes up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Release {
    /// The row under the pointer was the only selected row, and it was the
    /// focused row, before this mouse-down.
    pub was_single_selected_focused: bool,
    /// This pane was already the active pane before the mouse-down.
    pub pane_was_active: bool,
    /// The list already had keyboard focus. The click that activates an
    /// inactive pane does not start a rename.
    pub list_had_focus: bool,
    pub part: Part,
    pub mods: Mods,
    /// The pointer left the system drag rectangle, or the gesture became a drag.
    pub moved_beyond_drag: bool,
}

/// Arm the one-shot rename timer. The window kills that timer on
/// [`Interrupt`] and asks [`start_on_elapsed`] when it fires.
pub(crate) fn arm_on_release(g: Release) -> bool {
    g.was_single_selected_focused
        && g.pane_was_active
        && g.list_had_focus
        && g.part == Part::NameText
        && !g.mods.ctrl
        && !g.mods.shift
        && !g.mods.alt
        && !g.moved_beyond_drag
}

/// Something that happened while the timer was armed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Interrupt {
    DoubleClick,
    SelectionChanged,
    FocusChanged,
    FolderChanged,
    Scrolled,
    KeyPressed,
    RightClick,
    MiddleClick,
    FocusLeft,
    Drag,
}

/// `true` only when a timer is armed and this event leaves it armed.
/// Every interrupt kills it. The window always `KillTimer`s when this is false
/// and a timer was running.
pub(crate) fn still_waiting(waiting: bool, why: Interrupt) -> bool {
    if !waiting {
        return false;
    }
    match why {
        Interrupt::DoubleClick
        | Interrupt::SelectionChanged
        | Interrupt::FocusChanged
        | Interrupt::FolderChanged
        | Interrupt::Scrolled
        | Interrupt::KeyPressed
        | Interrupt::RightClick
        | Interrupt::MiddleClick
        | Interrupt::FocusLeft
        | Interrupt::Drag => false,
    }
}

/// The timer message arrived. `waiting` is false when the timer was already killed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Elapsed {
    pub waiting: bool,
    /// The same item is still the single selected and focused row.
    pub same_single_selected_focused: bool,
    pub folder_same: bool,
    pub scroll_same: bool,
    pub focus_still_on_list: bool,
    pub pane_still_active: bool,
}

/// Start the rename edit. False drops the gesture; the timer is already dead.
pub(crate) fn start_on_elapsed(e: Elapsed) -> bool {
    e.waiting
        && e.same_single_selected_focused
        && e.folder_same
        && e.scroll_same
        && e.focus_still_on_list
        && e.pane_still_active
}

/// `true` when the pointer left the system drag rectangle. The edges count:
/// a move of `cx` or `cy` pixels is a drag, matching the list's own slop.
pub(crate) fn beyond_drag(dx: i32, dy: i32, cx: i32, cy: i32) -> bool {
    let cx = cx.max(1);
    let cy = cy.max(1);
    dx.abs() >= cx || dy.abs() >= cy
}

/// One on-screen details column, in display order. `name` is the name column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ColumnSpan {
    pub name: bool,
    pub width: i32,
}

/// Details hit, including the header band and the empty body under the last row.
pub(crate) fn detail_part(
    x: i32,
    y: i32,
    scroll_x: i32,
    header_h: i32,
    row_h: i32,
    top: usize,
    count: usize,
    pad_x: i32,
    icon: i32,
    icon_gap: i32,
    text_w: i32,
    columns: &[ColumnSpan],
) -> Part {
    if x < 0 || y < 0 || y < header_h || row_h <= 0 || count == 0 {
        return Part::Blank;
    }
    let row = top.saturating_add(((y - header_h) / row_h) as usize);
    if row >= count {
        return Part::Blank;
    }
    detail_x_part(x.saturating_add(scroll_x), pad_x, icon, icon_gap, text_w, columns)
}

/// Horizontal hit inside a details row the caller already resolved.
/// `content_x` includes the horizontal scroll.
pub(crate) fn detail_x_part(content_x: i32, pad_x: i32, icon: i32, icon_gap: i32, text_w: i32, columns: &[ColumnSpan]) -> Part {
    if content_x < 0 {
        return Part::Blank;
    }
    let mut left = 0i32;
    for column in columns {
        let right = left.saturating_add(column.width.max(0));
        if content_x >= left && content_x < right {
            if !column.name {
                return Part::OtherColumn;
            }
            return name_column_part(content_x, left, right, pad_x, icon, icon_gap, text_w);
        }
        left = right;
    }
    Part::Blank
}

fn name_column_part(x: i32, left: i32, right: i32, pad_x: i32, icon: i32, icon_gap: i32, text_w: i32) -> Part {
    let pad = pad_x.max(0);
    let icon_left = left.saturating_add(pad).saturating_add(super::layout::name_icon_indent(pad));
    let icon_right = icon_left.saturating_add(icon.max(0));
    if x >= icon_left && x < icon_right {
        return Part::Icon;
    }
    let text_left = left.saturating_add(pad).saturating_add(icon.max(0)).saturating_add(icon_gap.max(0));
    let room = right.saturating_sub(pad);
    let text_right = text_left.saturating_add(text_w.max(0)).min(room);
    if text_w > 0 && text_right > text_left && x >= text_left && x < text_right {
        return Part::NameText;
    }
    Part::Blank
}

/// Icon-view hit in cell-local coordinates. `lines` is 1 beside the icon and
/// 2 under it. The label rectangle is the text, centred when it is narrower
/// than the cell.
pub(crate) fn icon_part(local_x: i32, local_y: i32, cell_w: i32, cell_h: i32, pad: i32, icon: i32, gap: i32, lines: u8, text_w: i32) -> Part {
    if local_x < 0 || local_y < 0 || cell_w <= 0 || cell_h <= 0 || local_x >= cell_w || local_y >= cell_h {
        return Part::Blank;
    }
    let pad = pad.max(0);
    let icon = icon.max(1);
    if lines <= 1 {
        let icon_left = pad;
        let icon_right = icon_left.saturating_add(icon);
        if local_x >= icon_left && local_x < icon_right {
            return Part::Icon;
        }
        let text_left = icon_right.saturating_add(gap.max(0));
        let text_right = text_left.saturating_add(text_w.max(0)).min(cell_w.saturating_sub(pad));
        if text_w > 0 && text_right > text_left && local_x >= text_left && local_x < text_right {
            return Part::NameText;
        }
        return Part::Blank;
    }
    let (glyph_x, glyph_y) = grid::icon_box_origin(0, 0, cell_w, pad, icon);
    if local_x >= glyph_x && local_x < glyph_x.saturating_add(icon) && local_y >= glyph_y && local_y < glyph_y.saturating_add(icon) {
        return Part::Icon;
    }
    let label_top = grid::label_top(0, pad, icon, gap);
    let label_bottom = cell_h.saturating_sub(pad);
    if local_y < label_top || local_y >= label_bottom {
        return Part::Blank;
    }
    let available = cell_w.saturating_sub(pad.saturating_mul(2)).max(0);
    if text_w <= 0 || available <= 0 {
        return Part::Blank;
    }
    let used = text_w.min(available);
    let label_left = pad + (available - used) / 2;
    let label_right = label_left.saturating_add(used);
    if local_x >= label_left && local_x < label_right {
        Part::NameText
    } else {
        Part::Blank
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain() -> Mods {
        Mods { ctrl: false, shift: false, alt: false }
    }

    fn release(part: Part) -> Release {
        Release {
            was_single_selected_focused: true,
            pane_was_active: true,
            list_had_focus: true,
            part,
            mods: plain(),
            moved_beyond_drag: false,
        }
    }

    fn columns() -> Vec<ColumnSpan> {
        vec![
            ColumnSpan { name: true, width: 280 },
            ColumnSpan { name: false, width: 160 },
            ColumnSpan { name: false, width: 140 },
            ColumnSpan { name: false, width: 90 },
        ]
    }

    fn detail(x: i32, y: i32, text_w: i32) -> Part {
        detail_part(x, y, 0, 28, 21, 0, 5, 12, 16, 8, text_w, &columns())
    }

    #[test]
    fn slow_click_on_the_selected_name_arms_and_then_starts() {
        assert!(arm_on_release(release(Part::NameText)));
        assert!(start_on_elapsed(Elapsed {
            waiting: true,
            same_single_selected_focused: true,
            folder_same: true,
            scroll_same: true,
            focus_still_on_list: true,
            pane_still_active: true,
        }));
    }

    #[test]
    fn a_click_that_selects_the_item_does_not_arm() {
        let mut g = release(Part::NameText);
        g.was_single_selected_focused = false;
        assert!(!arm_on_release(g));
    }

    #[test]
    fn selecting_a_then_clicking_b_does_not_start_rename_in_dark_or_light() {
        // Native click-to-rename snapshots the selection before the click
        // changes it, and that decision does not depend on the theme.
        for dark in [false, true] {
            let mut g = release(Part::NameText);
            g.was_single_selected_focused = false;
            assert!(!arm_on_release(g), "clicking B after A only selects B (dark={dark})");
            assert!(!start_on_elapsed(Elapsed {
                waiting: false,
                same_single_selected_focused: true,
                folder_same: true,
                scroll_same: true,
                focus_still_on_list: true,
                pane_still_active: true,
            }));
        }
    }

    #[test]
    fn slow_second_click_on_already_selected_b_still_starts_rename() {
        for dark in [false, true] {
            assert!(arm_on_release(release(Part::NameText)), "dark={dark}");
            assert!(start_on_elapsed(Elapsed {
                waiting: true,
                same_single_selected_focused: true,
                folder_same: true,
                scroll_same: true,
                focus_still_on_list: true,
                pane_still_active: true,
            }));
        }
    }

    #[test]
    fn more_than_one_selected_item_does_not_arm() {
        let mut g = release(Part::NameText);
        g.was_single_selected_focused = false;
        assert!(!arm_on_release(g));
    }

    #[test]
    fn the_icon_other_columns_and_blank_space_do_not_arm() {
        for part in [Part::Icon, Part::OtherColumn, Part::Blank] {
            assert!(!arm_on_release(release(part)), "{part:?}");
        }
    }

    #[test]
    fn ctrl_shift_or_alt_does_not_arm() {
        for mods in [
            Mods { ctrl: true, shift: false, alt: false },
            Mods { ctrl: false, shift: true, alt: false },
            Mods { ctrl: false, shift: false, alt: true },
            Mods { ctrl: true, shift: true, alt: false },
        ] {
            let mut g = release(Part::NameText);
            g.mods = mods;
            assert!(!arm_on_release(g), "{mods:?}");
        }
    }

    #[test]
    fn a_drag_past_the_system_rectangle_does_not_arm() {
        let mut g = release(Part::NameText);
        g.moved_beyond_drag = true;
        assert!(!arm_on_release(g));
        assert!(!beyond_drag(0, 0, 4, 4));
        assert!(!beyond_drag(3, -3, 4, 4));
        assert!(beyond_drag(4, 0, 4, 4));
        assert!(beyond_drag(0, -4, 4, 4));
        assert!(beyond_drag(1, 5, 4, 4));
    }

    #[test]
    fn the_first_click_into_an_inactive_pane_does_not_arm() {
        let mut g = release(Part::NameText);
        g.pane_was_active = false;
        assert!(!arm_on_release(g));
        g.pane_was_active = true;
        g.list_had_focus = false;
        assert!(!arm_on_release(g), "activating the list does not rename");
    }

    #[test]
    fn double_click_selection_change_and_scroll_cancel_the_timer() {
        for why in [Interrupt::DoubleClick, Interrupt::SelectionChanged, Interrupt::Scrolled] {
            assert!(!still_waiting(true, why), "{why:?}");
            assert!(!still_waiting(false, why), "{why:?}");
        }
    }

    #[test]
    fn focus_folder_keys_and_other_buttons_cancel_the_timer() {
        for why in [
            Interrupt::FocusChanged,
            Interrupt::FolderChanged,
            Interrupt::KeyPressed,
            Interrupt::RightClick,
            Interrupt::MiddleClick,
            Interrupt::FocusLeft,
            Interrupt::Drag,
        ] {
            assert!(!still_waiting(true, why), "{why:?}");
        }
    }

    #[test]
    fn the_timer_does_not_start_when_the_gesture_is_no_longer_intact() {
        let intact = Elapsed {
            waiting: true,
            same_single_selected_focused: true,
            folder_same: true,
            scroll_same: true,
            focus_still_on_list: true,
            pane_still_active: true,
        };
        assert!(start_on_elapsed(intact));
        let mut dead = intact;
        dead.waiting = false;
        assert!(!start_on_elapsed(dead));
        for tweak in [
            Elapsed { same_single_selected_focused: false, ..intact },
            Elapsed { folder_same: false, ..intact },
            Elapsed { scroll_same: false, ..intact },
            Elapsed { focus_still_on_list: false, ..intact },
            Elapsed { pane_still_active: false, ..intact },
        ] {
            assert!(!start_on_elapsed(tweak));
        }
    }

    #[test]
    fn details_name_text_is_only_the_painted_name() {
        // Text starts at pad 12 + icon 16 + gap 8 = 36. A 40 px name ends at 76.
        assert_eq!(detail(40, 38, 40), Part::NameText);
        assert_eq!(detail(36, 38, 40), Part::NameText);
        assert_eq!(detail(75, 38, 40), Part::NameText);
        assert_eq!(detail(76, 38, 40), Part::Blank, "the empty tail of the name column");
        assert_eq!(detail(20, 38, 40), Part::Icon);
        // Explorer draws the icon 6 px right of the padding: it spans 18..34.
        assert_eq!(detail(18, 38, 40), Part::Icon);
        assert_eq!(detail(33, 38, 40), Part::Icon);
        assert_eq!(detail(12, 38, 40), Part::Blank, "padding and indent before the icon");
        assert_eq!(detail(4, 38, 40), Part::Blank, "padding before the icon");
        assert_eq!(detail(300, 38, 40), Part::OtherColumn, "date");
        assert_eq!(detail(280 + 160 + 20, 38, 40), Part::OtherColumn, "type");
        assert_eq!(detail(280 + 160 + 140 + 20, 38, 40), Part::OtherColumn, "size");
        assert_eq!(detail(40, 10, 40), Part::Blank, "header");
        assert_eq!(detail(40, 28 + 21 * 5, 40), Part::Blank, "empty body");
        assert_eq!(detail(800, 38, 40), Part::Blank, "past the columns");
        assert_eq!(detail(40, 38, 0), Part::Blank, "no text");
    }

    #[test]
    fn a_wide_name_stops_at_the_name_column() {
        // Text starts at 36. The name column is 280 px, and the right pad is 12,
        // so the visible name ends at 268.
        assert_eq!(detail(36, 38, 400), Part::NameText);
        assert_eq!(detail(267, 38, 400), Part::NameText);
        assert_eq!(detail(268, 38, 400), Part::Blank, "right pad of the name column");
        assert_eq!(detail(279, 38, 400), Part::Blank);
    }

    #[test]
    fn a_reordered_name_column_still_hits_the_text() {
        let shown = [
            ColumnSpan { name: false, width: 90 },
            ColumnSpan { name: true, width: 280 },
        ];
        assert_eq!(detail_x_part(20, 12, 16, 8, 40, &shown), Part::OtherColumn);
        assert_eq!(detail_x_part(90 + 40, 12, 16, 8, 40, &shown), Part::NameText);
        assert_eq!(detail_x_part(90 + 22, 12, 16, 8, 40, &shown), Part::Icon);
    }

    #[test]
    fn horizontal_scroll_shifts_the_details_hit() {
        let cols = columns();
        // Client x 10 is content x 210 once the list is scrolled 200 px: still the name tail.
        assert_eq!(detail_part(10, 38, 200, 28, 21, 0, 5, 12, 16, 8, 40, &cols), Part::Blank);
        // Content x of the date column is 280. Client x 100 with scroll 200 lands there.
        assert_eq!(detail_part(100, 38, 200, 28, 21, 0, 5, 12, 16, 8, 40, &cols), Part::OtherColumn);
    }

    #[test]
    fn small_icons_rename_on_the_label_beside_the_icon() {
        // 180×21 cell, pad 12, icon 16, gap 8. Text at x 36, 50 px wide.
        assert_eq!(icon_part(20, 10, 180, 21, 12, 16, 8, 1, 50), Part::Icon);
        assert_eq!(icon_part(40, 10, 180, 21, 12, 16, 8, 1, 50), Part::NameText);
        assert_eq!(icon_part(90, 10, 180, 21, 12, 16, 8, 1, 50), Part::Blank);
        assert_eq!(icon_part(40, 30, 180, 21, 12, 16, 8, 1, 50), Part::Blank);
    }

    #[test]
    fn large_icons_rename_on_the_centred_label_rect() {
        // Cell 96×104, pad 8, icon 48, gap 4. Icon box at (24, 8). Label top 60.
        // A 40 px name is centred in the 80 px content width: x 28..68, y 60..96.
        assert_eq!(icon_part(30, 20, 96, 104, 8, 48, 4, 2, 40), Part::Icon);
        assert_eq!(icon_part(40, 70, 96, 104, 8, 48, 4, 2, 40), Part::NameText);
        assert_eq!(icon_part(28, 60, 96, 104, 8, 48, 4, 2, 40), Part::NameText);
        assert_eq!(icon_part(10, 70, 96, 104, 8, 48, 4, 2, 40), Part::Blank, "beside the label");
        // Icon box is y 8..56. The label starts at 60. y 50 is still the icon.
        assert_eq!(icon_part(40, 50, 96, 104, 8, 48, 4, 2, 40), Part::Icon);
        assert_eq!(icon_part(40, 58, 96, 104, 8, 48, 4, 2, 40), Part::Blank, "gap under the icon");
        // A name wider than the cell uses the full label width.
        assert_eq!(icon_part(10, 70, 96, 104, 8, 48, 4, 2, 200), Part::NameText);
        assert_eq!(icon_part(4, 70, 96, 104, 8, 48, 4, 2, 200), Part::Blank);
    }
}
