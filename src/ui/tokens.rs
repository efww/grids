//! Design tokens for every Maguro window. Colours, type, and spacing live here so a
//! button or background change is one edit. Values match the approved UI mockup.
//!
//! The retired mint brand (`#2EC4A6`) is not a token. Primary buttons use cerulean.

use crate::imports::*;

/// Window background, light `#F3F1EC`.
pub(crate) const BG_LIGHT: u32 = 0xF3F1EC;
/// Card and secondary-button fill, light `#FFFFFF`.
pub(crate) const CARD_LIGHT: u32 = 0xFFFFFF;
/// Hairline, light `#E4E0D8`.
pub(crate) const LINE_LIGHT: u32 = 0xE4E0D8;
/// Primary text, light `#2A2825`.
pub(crate) const TEXT_LIGHT: u32 = 0x2A2825;
/// Secondary text, light `#7C776F`.
pub(crate) const SUB_LIGHT: u32 = 0x7C776F;
/// Field fill, light `#FFFFFF`.
pub(crate) const FIELD_LIGHT: u32 = 0xFFFFFF;
/// Secondary border on hover, light `#C9C4BA`.
pub(crate) const LINE_HOVER_LIGHT: u32 = 0xC9C4BA;

/// Window background, dark `#1C1D20`.
pub(crate) const BG_DARK: u32 = 0x1C1D20;
/// Card and secondary-button fill, dark `#26282C`.
pub(crate) const CARD_DARK: u32 = 0x26282C;
/// Hairline, dark `#36393E`.
pub(crate) const LINE_DARK: u32 = 0x36393E;
/// Primary text, dark `#E6E8EB`.
pub(crate) const TEXT_DARK: u32 = 0xE6E8EB;
/// Secondary text, dark `#9AA0A8`.
pub(crate) const SUB_DARK: u32 = 0x9AA0A8;
/// Field fill, dark `#1A1B1E`.
pub(crate) const FIELD_DARK: u32 = 0x1A1B1E;
/// Secondary border on hover, dark `#4A4E55`.
pub(crate) const LINE_HOVER_DARK: u32 = 0x4A4E55;

/// Brand accent `#0A9BD6`. Never mint.
pub(crate) const ACCENT: u32 = 0x0A9BD6;
/// Primary hover on a light ground `#0890C7`.
pub(crate) const ACCENT_HOVER_LIGHT: u32 = 0x0890C7;
/// Primary hover on a dark ground `#22A9E0` (lighter, not deeper).
pub(crate) const ACCENT_HOVER_DARK: u32 = 0x22A9E0;
/// Primary and link pressed `#0786BC`. Same in both themes.
pub(crate) const ACCENT_PRESSED: u32 = 0x0786BC;

/// Danger label, light `#C42B1C`.
pub(crate) const DANGER_LIGHT: u32 = 0xC42B1C;
/// Danger label, dark `#F07167`.
pub(crate) const DANGER_DARK: u32 = 0xF07167;
/// Danger hover fill `#C42B1C`. White label. Same in both themes.
pub(crate) const DANGER_HOVER_FILL: u32 = 0xC42B1C;
/// Danger pressed fill `#A52417`. Same in both themes.
pub(crate) const DANGER_PRESSED: u32 = 0xA52417;

pub(crate) const WHITE: u32 = 0xFFFFFF;

/// Corner radius, DIP. Buttons, cards, and fields.
pub(crate) const RADIUS: i32 = 2;
/// Tool-row button height, DIP.
pub(crate) const BTN_H_TOOL: i32 = 24;
/// Dialog-footer button height, DIP.
pub(crate) const BTN_H_FOOTER: i32 = 28;
/// Horizontal label padding inside a text button, DIP.
pub(crate) const BTN_PAD_X: i32 = 12;
/// Minimum text-button width, DIP.
pub(crate) const BTN_MIN_W: i32 = 72;
/// Gap between footer buttons, DIP.
pub(crate) const BTN_GAP: i32 = 8;
/// Field height, DIP.
pub(crate) const FIELD_H: i32 = 26;
/// Field text inset, DIP.
pub(crate) const FIELD_PAD_X: i32 = 8;
/// Edit client inset inside the painted field, DIP. The 1px border stays outside this.
pub(crate) const FIELD_INSET: i32 = 2;
/// Focus ring sits this many DIP outside a button face. The ring itself is 1px.
/// Fields do not use it: a text box is a single 1px border, with no outer ring.
pub(crate) const FOCUS_GAP: i32 = 2;

/// Body padding from the mockup, DIP.
pub(crate) const PAD_BODY_X: i32 = 16;
pub(crate) const PAD_BODY_Y: i32 = 14;
pub(crate) const SPACE_4: i32 = 4;
pub(crate) const SPACE_8: i32 = 8;
pub(crate) const SPACE_12: i32 = 12;

/// UI face. CJK falls through Segoe UI to Malgun Gothic / Yu Gothic UI on Windows.
pub(crate) const FONT_UI: &str = "Segoe UI";
pub(crate) const FONT_FALLBACKS: &[&str] = &["Malgun Gothic", "Yu Gothic UI", "Noto Sans CJK KR"];
/// Extra DIP added to every UI font tier. This is the only +1.
pub(crate) const FONT_BUMP: i32 = 1;
/// Body em size at 96 DPI, before [`FONT_BUMP`]. Section titles use the same size at a heavier weight.
pub(crate) const FONT_BODY_BASE: i32 = 12;
/// Dialog meta, hints, and list paths at 96 DPI, before [`FONT_BUMP`].
pub(crate) const FONT_META_BASE: i32 = 11;
/// Segoe MDL2 Assets em size at 96 DPI, before [`FONT_BUMP`].
pub(crate) const FONT_ICON_BASE: i32 = 14;
/// The app meta face is this percent of the unbumped message font, then [`FONT_BUMP`].
pub(crate) const FONT_SMALL_PERCENT: i32 = 85;
/// Body size, px, after [`FONT_BUMP`].
pub(crate) const FONT_PX: i32 = FONT_BODY_BASE + FONT_BUMP;
/// Meta, hints, and list paths, px, after [`FONT_BUMP`].
pub(crate) const FONT_META_PX: i32 = FONT_META_BASE + FONT_BUMP;
/// Icon glyph size, px, after [`FONT_BUMP`].
pub(crate) const FONT_ICON_PX: i32 = FONT_ICON_BASE + FONT_BUMP;

/// `lfHeight` after adding [`FONT_BUMP`] DIP. A negative height (em size) grows more negative.
pub(crate) fn bump_lf_height(height: i32, dpi: i32) -> i32 {
    let d = px(dpi, FONT_BUMP);
    if height < 0 {
        height.saturating_sub(d)
    } else if height > 0 {
        height.saturating_add(d)
    } else {
        height
    }
}

/// `(body, small)` `lfHeight`. `raw` is the unbumped message font.
/// Small is [`FONT_SMALL_PERCENT`] of that height, then both tiers gain [`FONT_BUMP`].
pub(crate) fn tier_heights(raw: i32, dpi: i32) -> (i32, i32) {
    let small = if raw == 0 { 0 } else { raw.saturating_mul(FONT_SMALL_PERCENT) / 100 };
    (bump_lf_height(raw, dpi), bump_lf_height(small, dpi))
}

/// Secondary hover is 6% text mixed into the card. Pressed is 12%.
pub(crate) const SECONDARY_HOVER: f32 = 0.06;
pub(crate) const SECONDARY_PRESSED: f32 = 0.12;
/// Disabled controls are the resting face at 40% over the ground.
pub(crate) const DISABLED_ALPHA: f32 = 0.4;

/// Icon hover / pressed: text mixed into the ground. Light 7% / 13%, dark 10% / 18%.
pub(crate) const ICON_HOVER_LIGHT: f32 = 0.07;
pub(crate) const ICON_PRESSED_LIGHT: f32 = 0.13;
pub(crate) const ICON_HOVER_DARK: f32 = 0.10;
pub(crate) const ICON_PRESSED_DARK: f32 = 0.18;

/// Selection mist: accent mixed into the card. Light 16%, dark 22%.
pub(crate) const MIST_LIGHT: f32 = 0.16;
pub(crate) const MIST_DARK: f32 = 0.22;

/// Native details list. Other windows keep the constants above.
/// Corner radius, DIP. Selection, hover, the header hover, the list panel, and inputs.
pub(crate) const LIST_RADIUS_DIP: i32 = 5;
/// Small-icon name tile, DIP. Details rows use the measured Explorer pitch
/// ([`crate::pane::native::layout::explorer_row_px`]), not this tile.
pub(crate) const LIST_ROW_DIP: i32 = 28;
/// Horizontal padding inside a row or header cell, DIP.
pub(crate) const LIST_PAD_X_DIP: i32 = 12;
/// Gap between the stock icon and the file name, DIP.
pub(crate) const LIST_ICON_GAP_DIP: i32 = 10;
/// How far a row invalidation grows past the row, DIP. Covers the rounded edge.
pub(crate) const LIST_INFLATE_DIP: i32 = 2;
/// Icon-label and details-header em size, DIP. The native list does not add
/// [`FONT_BUMP`] on top of this. Details file names use the Explorer 9 pt size.
pub(crate) const LIST_FONT_BODY: i32 = 13;
/// Date, type, and size em size, DIP.
pub(crate) const LIST_FONT_META: i32 = 12;
/// Group header label em size, DIP (Explorer: 12 pt).
pub(crate) const LIST_FONT_GROUP: i32 = 16;
/// Sheet width of a selection bar, DIP. Dark icon cells paint one on the left.
pub(crate) const LIST_SEL_BAR_DIP: i32 = 3;
/// Corner radius of a light selection, DIP. Measured Explorer outline is about 2 px.
pub(crate) const LIST_SEL_RADIUS_DIP: i32 = 2;
/// List surface, light `#FFFFFF`. The window behind it stays [`BG_LIGHT`].
pub(crate) const LIST_BG_LIGHT: u32 = 0xFFFFFF;
/// List surface, dark `#202020`.
pub(crate) const LIST_BG_DARK: u32 = 0x202020;
/// Date, Type, and Size text, light `#6D6D6D`.
///
/// Hosted Explorer list, Windows 10, 96 DPI. The stem of a non-selected row
/// is `#6D6D6D`, and a selected row (focused or not) keeps that stem. Name
/// text stays black. The old secondary token [`SUB_LIGHT`] is warmer and is
/// not this colour.
pub(crate) const LIST_COLUMN_LIGHT: u32 = 0x6D6D6D;
/// Date, Type, and Size text, dark `#DEDEDE`. Name text on that list is white.
pub(crate) const LIST_COLUMN_DARK: u32 = 0xDEDEDE;
/// Large-icon tile edge. A `.txt` tile on the hosted list is about `#E2E2E2`
/// along the top and left; the right edge measured `#DFDFDF`.
pub(crate) const LIST_TILE_EDGE: u32 = 0xE2E2E2;
/// Edge of a selected large-icon tile, `#B5CCDF` (the fill is dropped on selection).
pub(crate) const LIST_TILE_EDGE_SEL: u32 = 0xB5CCDF;
/// Large-icon tile fill, `#FFFFFF`.
pub(crate) const LIST_TILE_FILL: u32 = 0xFFFFFF;
/// Row hover, light `#E5F3FF`. Measured on the embedded Explorer list.
pub(crate) const LIST_HOVER_LIGHT: u32 = 0xE5F3FF;
/// Row hover, dark `#202020`. An unselected row on the embedded list stays the background.
pub(crate) const LIST_HOVER_DARK: u32 = 0x202020;
/// Group-header hover, light `#F3F1EC`. Not the row hover.
pub(crate) const LIST_HEADER_HOVER_LIGHT: u32 = 0xF3F1EC;
/// Group-header hover, dark `#32363C`. Not the row hover.
pub(crate) const LIST_HEADER_HOVER_DARK: u32 = 0x32363C;
/// Focused selection, light `#CCE8FF` (204, 232, 255). Pointer hover keeps this fill.
pub(crate) const LIST_SEL_FOCUS_LIGHT: u32 = 0xCCE8FF;
/// Focused selection under the pointer, light `#CCE8FF`. Same fill as [`LIST_SEL_FOCUS_LIGHT`].
pub(crate) const LIST_SEL_HOT_LIGHT: u32 = 0xCCE8FF;
/// Unfocused selection, light `#D9D9D9` (217, 217, 217). Hover does not change it.
pub(crate) const LIST_SEL_IDLE_LIGHT: u32 = 0xD9D9D9;
/// 1 px border of a focused light selection, `#99D1FF` (153, 209, 255).
pub(crate) const LIST_SEL_BORDER_LIGHT: u32 = 0x99D1FF;
/// Measured `#C8C8C8` (200, 200, 200). Explorer draws no border on the idle
/// light selection, so the native list does not stroke this.
#[allow(dead_code)]
pub(crate) const LIST_SEL_BORDER_IDLE_LIGHT: u32 = 0xC8C8C8;
/// Unfocused selection bar, light `#7C776F`. Unused by the native list.
#[allow(dead_code)]
pub(crate) const LIST_BAR_IDLE_LIGHT: u32 = 0x7C776F;
/// Unfocused selection bar, dark `#9AA0A8`. Unused by the native list.
#[allow(dead_code)]
pub(crate) const LIST_BAR_IDLE_DARK: u32 = 0x9AA0A8;
/// Strong hairline, light `#C9C4BA`. The active pane frame uses this.
pub(crate) const LIST_LINE_STRONG_LIGHT: u32 = 0xC9C4BA;
/// Strong hairline, dark `#4A4E55`.
pub(crate) const LIST_LINE_STRONG_DARK: u32 = 0x4A4E55;

/// Dark Explorer list background. The folder pane's DirectUIHWND paints this.
pub(crate) const DARK_LIST_BG: u32 = 0x202020;
/// Accent mixed into [`DARK_LIST_BG`] for the focused selection fill.
pub(crate) const DARK_LIST_SEL_MIX: f32 = 0.45;
/// Unfocused selection fill `#45484E`.
pub(crate) const DARK_LIST_SEL_IDLE: u32 = 0x45484E;
/// Unfocused selection bar `#9AA0A8`.
pub(crate) const DARK_LIST_SEL_IDLE_BAR: u32 = 0x9AA0A8;
/// Focused selection under the pointer `#146484`.
pub(crate) const DARK_LIST_SEL_HOVER: u32 = 0x146484;
/// Unfocused selection under the pointer `#4C4F56`.
pub(crate) const DARK_LIST_SEL_IDLE_HOVER: u32 = 0x4C4F56;

/// Focused dark-list fill: [`DARK_LIST_BG`] mixed with `accent` at [`DARK_LIST_SEL_MIX`].
pub(crate) fn dark_list_sel_fill(accent: u32) -> u32 {
    crate::blend(DARK_LIST_BG, accent, DARK_LIST_SEL_MIX)
}

/// Focused bar follows the live accent. Unfocused bar stays grey.
pub(crate) fn dark_list_sel_bar(accent: u32) -> u32 {
    accent
}

/// Fill and bar for one dark folder-list selection. `hover` only changes the fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DarkListSel {
    pub fill: u32,
    pub bar: u32,
}

pub(crate) fn dark_list_sel(focused: bool, hover: bool, accent: u32) -> DarkListSel {
    if focused {
        DarkListSel {
            fill: if hover { DARK_LIST_SEL_HOVER } else { dark_list_sel_fill(accent) },
            bar: dark_list_sel_bar(accent),
        }
    } else {
        DarkListSel {
            fill: if hover { DARK_LIST_SEL_IDLE_HOVER } else { DARK_LIST_SEL_IDLE },
            bar: DARK_LIST_SEL_IDLE_BAR,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tokens {
    pub bg: u32,
    pub card: u32,
    pub line: u32,
    pub text: u32,
    pub sub: u32,
    pub field_bg: u32,
    pub line_hover: u32,
    pub accent_hover: u32,
    pub danger: u32,
    pub icon_hover: f32,
    pub icon_pressed: f32,
    pub mist: f32,
    pub dark: bool,
}

pub(crate) const LIGHT_TOKENS: Tokens = Tokens {
    bg: BG_LIGHT,
    card: CARD_LIGHT,
    line: LINE_LIGHT,
    text: TEXT_LIGHT,
    sub: SUB_LIGHT,
    field_bg: FIELD_LIGHT,
    line_hover: LINE_HOVER_LIGHT,
    accent_hover: ACCENT_HOVER_LIGHT,
    danger: DANGER_LIGHT,
    icon_hover: ICON_HOVER_LIGHT,
    icon_pressed: ICON_PRESSED_LIGHT,
    mist: MIST_LIGHT,
    dark: false,
};

pub(crate) const DARK_TOKENS: Tokens = Tokens {
    bg: BG_DARK,
    card: CARD_DARK,
    line: LINE_DARK,
    text: TEXT_DARK,
    sub: SUB_DARK,
    field_bg: FIELD_DARK,
    line_hover: LINE_HOVER_DARK,
    accent_hover: ACCENT_HOVER_DARK,
    danger: DANGER_DARK,
    icon_hover: ICON_HOVER_DARK,
    icon_pressed: ICON_PRESSED_DARK,
    mist: MIST_DARK,
    dark: true,
};

/// Tokens for the theme that is on now.
pub(crate) fn ui_tokens() -> Tokens {
    if crate::DARK_ON.load(Ordering::Relaxed) {
        DARK_TOKENS
    } else {
        LIGHT_TOKENS
    }
}

pub(crate) fn tokens_for(dark: bool) -> Tokens {
    if dark { DARK_TOKENS } else { LIGHT_TOKENS }
}

/// DIP to px. 96 DPI is 1:1. Below 96 stays at 96, matching the other painters.
pub(crate) fn px(dpi: i32, dip: i32) -> i32 {
    dip * dpi.max(96) / 96
}

impl Tokens {
    /// Accent mixed into the card. Light uses white, which is the light card.
    pub(crate) fn sel_mist(self) -> u32 {
        crate::blend(self.card, crate::live_accent(), self.mist)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: u32) -> f32 {
        0.2126 * (c >> 16 & 0xFF) as f32 + 0.7152 * (c >> 8 & 0xFF) as f32 + 0.0722 * (c & 0xFF) as f32
    }

    #[test]
    fn mockup_colours_and_metrics() {
        assert_eq!(BG_LIGHT, 0xF3F1EC);
        assert_eq!(CARD_LIGHT, 0xFFFFFF);
        assert_eq!(BG_DARK, 0x1C1D20);
        assert_eq!(CARD_DARK, 0x26282C);
        assert_eq!(TEXT_DARK, 0xE6E8EB);
        assert_eq!(SUB_DARK, 0x9AA0A8);
        assert_eq!(LINE_DARK, 0x36393E);
        assert_eq!(FIELD_DARK, 0x1A1B1E);
        assert_eq!(ACCENT, 0x0A9BD6);
        assert_eq!(ACCENT_HOVER_LIGHT, 0x0890C7);
        assert_eq!(ACCENT_HOVER_DARK, 0x22A9E0);
        assert_eq!(ACCENT_PRESSED, 0x0786BC);
        assert_eq!(DANGER_LIGHT, 0xC42B1C);
        assert_eq!(DANGER_DARK, 0xF07167);
        assert_eq!(DANGER_HOVER_FILL, 0xC42B1C);
        assert_eq!(DANGER_PRESSED, 0xA52417);
        assert_eq!(RADIUS, 2);
        assert_eq!(BTN_H_TOOL, 24);
        assert_eq!(BTN_H_FOOTER, 28);
        assert_eq!(BTN_PAD_X, 12);
        assert_eq!(BTN_MIN_W, 72);
        assert_eq!(BTN_GAP, 8);
        assert_eq!(FIELD_H, 26);
        assert_eq!(FIELD_PAD_X, 8);
        assert_eq!(FIELD_INSET, 2);
        assert_eq!(FOCUS_GAP, 2);
        assert_eq!(PAD_BODY_X, 16);
        assert_eq!(PAD_BODY_Y, 14);
        assert_eq!(SPACE_4, 4);
        assert_eq!(SPACE_8, 8);
        assert_eq!(SPACE_12, 12);
        assert_eq!(FONT_BUMP, 1);
        assert_eq!(FONT_BODY_BASE, 12);
        assert_eq!(FONT_META_BASE, 11);
        assert_eq!(FONT_ICON_BASE, 14);
        assert_eq!(FONT_SMALL_PERCENT, 85);
        assert_eq!(FONT_PX, 13);
        assert_eq!(FONT_META_PX, 12);
        assert_eq!(FONT_ICON_PX, 15);
        assert_eq!(FONT_UI, "Segoe UI");
        assert!(FONT_FALLBACKS.contains(&"Malgun Gothic"));
    }

    #[test]
    fn primary_hover_moves_and_mint_is_absent() {
        let mint = 0x2EC4A6u32;
        assert!(lum(ACCENT_HOVER_LIGHT) < lum(ACCENT));
        assert!(lum(ACCENT_HOVER_DARK) > lum(ACCENT));
        assert_ne!(ACCENT_HOVER_LIGHT, ACCENT_PRESSED);
        assert_ne!(ACCENT_HOVER_DARK, ACCENT);
        for c in [ACCENT, ACCENT_HOVER_LIGHT, ACCENT_HOVER_DARK, ACCENT_PRESSED, DANGER_LIGHT, DANGER_DARK, DANGER_HOVER_FILL, DANGER_PRESSED] {
            assert_ne!(c, mint, "{c:#08X}");
        }
        assert_eq!(LIGHT_TOKENS.sel_mist(), crate::blend(CARD_LIGHT, ACCENT, 0.16));
        assert_eq!(DARK_TOKENS.sel_mist(), crate::blend(CARD_DARK, ACCENT, 0.22));
        assert_eq!(px(96, BTN_H_TOOL), 24);
        assert_eq!(px(144, RADIUS), 3);
    }

    #[test]
    fn native_list_tokens_match_the_approved_sheet() {
        assert_eq!(LIST_RADIUS_DIP, 5);
        assert_eq!(LIST_ROW_DIP, 28);
        assert_eq!(LIST_PAD_X_DIP, 12);
        assert_eq!(LIST_ICON_GAP_DIP, 10);
        assert_eq!(LIST_INFLATE_DIP, 2);
        assert_eq!(LIST_FONT_BODY, 13);
        assert_eq!(LIST_FONT_META, 12);
        assert_eq!(LIST_FONT_GROUP, 16);
        assert_eq!(LIST_SEL_BAR_DIP, 3);
        assert_eq!(LIST_SEL_RADIUS_DIP, 2);
        assert_eq!(LIST_BG_LIGHT, 0xFFFFFF);
        assert_eq!(LIST_BG_DARK, 0x202020);
        assert_eq!(LIST_COLUMN_LIGHT, 0x6D6D6D);
        assert_eq!(LIST_COLUMN_DARK, 0xDEDEDE);
        assert_eq!(LIST_TILE_EDGE, 0xE2E2E2);
        assert_eq!(LIST_TILE_FILL, 0xFFFFFF);
        assert_eq!(LIST_TILE_EDGE_SEL, 0xB5CCDF);
        assert_eq!(LIST_HOVER_LIGHT, 0xE5F3FF);
        assert_eq!(LIST_HOVER_DARK, 0x202020);
        assert_eq!(LIST_HEADER_HOVER_LIGHT, 0xF3F1EC);
        assert_eq!(LIST_HEADER_HOVER_DARK, 0x32363C);
        assert_eq!(LIST_SEL_FOCUS_LIGHT, 0xCCE8FF);
        assert_eq!(LIST_SEL_HOT_LIGHT, 0xCCE8FF);
        assert_eq!(LIST_SEL_IDLE_LIGHT, 0xD9D9D9);
        assert_eq!(LIST_SEL_BORDER_LIGHT, 0x99D1FF);
        assert_eq!(LIST_SEL_BORDER_IDLE_LIGHT, 0xC8C8C8);
        assert_eq!(LIST_BAR_IDLE_LIGHT, 0x7C776F);
        assert_eq!(LIST_BAR_IDLE_DARK, 0x9AA0A8);
        assert_eq!(LIST_LINE_STRONG_LIGHT, 0xC9C4BA);
        assert_eq!(LIST_LINE_STRONG_DARK, 0x4A4E55);
        assert_eq!(ACCENT, 0x0A9BD6);
        assert_eq!(ACCENT_HOVER_LIGHT, 0x0890C7);
        assert_eq!(ACCENT_HOVER_DARK, 0x22A9E0);
        assert_eq!(ACCENT_PRESSED, 0x0786BC);
        // Other windows still use the 2 DIP radius.
        assert_eq!(RADIUS, 2);
    }

    #[test]
    fn every_font_tier_grows_by_one_dip() {
        // Windows message font at 96 DPI is 12px. 85% is 10, and both gain the bump.
        assert_eq!(tier_heights(-12, 96), (-13, -11));
        // 85% of (body + 1) would stay 17. The small tier still grows.
        assert_eq!(tier_heights(-20, 96), (-21, -18));
        // 200% DPI: one DIP is two pixels.
        assert_eq!(tier_heights(-12, 192), (-14, -12));
        assert_eq!(bump_lf_height(12, 96), 13);
        assert_eq!(bump_lf_height(0, 96), 0);
    }

    #[test]
    fn dark_list_selection_follows_the_accent_and_keeps_idle_colours() {
        assert_eq!(DARK_LIST_BG, 0x202020);
        assert_eq!(dark_list_sel_fill(ACCENT), 0x165772);
        assert_eq!(dark_list_sel_fill(ACCENT), crate::blend(DARK_LIST_BG, ACCENT, 0.45));
        let live = crate::live_accent();
        let focused = dark_list_sel(true, false, live);
        assert_eq!(focused.bar, live);
        assert_eq!(dark_list_sel(true, false, ACCENT).fill, 0x165772);
        assert_eq!(dark_list_sel(true, false, ACCENT).bar, 0x0A9BD6);
        assert_eq!(dark_list_sel(false, false, ACCENT).fill, 0x45484E);
        assert_eq!(dark_list_sel(false, false, ACCENT).bar, 0x9AA0A8);
        assert_eq!(dark_list_sel(true, true, ACCENT).fill, 0x146484);
        assert_eq!(dark_list_sel(true, true, ACCENT).bar, ACCENT);
        assert_eq!(dark_list_sel(false, true, ACCENT).fill, 0x4C4F56);
        assert_eq!(dark_list_sel(false, true, 0xC42B1C).bar, 0x9AA0A8);
        let custom = 0xC42B1Cu32;
        assert_eq!(dark_list_sel(true, false, custom).fill, crate::blend(DARK_LIST_BG, custom, DARK_LIST_SEL_MIX));
        assert_eq!(dark_list_sel(true, false, custom).bar, custom);
        assert_ne!(DARK_TOKENS.sel_mist(), dark_list_sel_fill(ACCENT));
        assert_ne!(LIGHT_TOKENS.sel_mist(), dark_list_sel_fill(ACCENT));
    }
}
