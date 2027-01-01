use crate::*;
use windows::Win32::UI::Controls::{LVM_GETVIEW, LV_VIEW_DETAILS};

// ---------- fonts ----------

pub(crate) fn logfont(face: &str, px: i32) -> LOGFONTW {
    let mut lf = LOGFONTW { lfHeight: -px, lfCharSet: DEFAULT_CHARSET, lfQuality: CLEARTYPE_QUALITY, ..Default::default() };
    for (d, c) in lf.lfFaceName.iter_mut().take(31).zip(face.encode_utf16()) {
        *d = c;
    }
    lf
}

pub(crate) const FLUENT_ICONS: &str = "Segoe Fluent Icons";
pub(crate) const MDL2_ICONS: &str = "Segoe MDL2 Assets";

// The icon font to keep, given the face GDI actually picked for a Segoe Fluent Icons request: GDI quietly
// substitutes a missing font (Windows 10), and that one would draw boxes, so only an exact match counts.
pub(crate) fn icon_face(found: &str) -> &'static str {
    if found.trim_end_matches('\0').eq_ignore_ascii_case(FLUENT_ICONS) {
        FLUENT_ICONS
    } else {
        MDL2_ICONS
    }
}

/// A font height (LOGFONT's, either sign) at Grids' own text size, `pct` percent of what Windows asks for: at most
/// 225 % of the default 12 px, where Windows' Text size ends too, but never smaller than Windows' own.
pub(crate) fn text_px(h: i32, pct: i32, dpi: i32) -> i32 {
    let px = h.abs();
    h.signum() * ((px * pct + 50) / 100).min(27 * dpi / 96).max(px)
}

// The UI font as Windows' settings make it now at this DPI: the message font's size and weight (Settings >
// Accessibility > Text size moves it) times View > Text size, the face always Segoe UI.
pub(crate) unsafe fn ui_logfont(dpi: i32) -> LOGFONTW {
    let mut ncm = NONCLIENTMETRICSW { cbSize: size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
    let sys = SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS.0, ncm.cbSize, Some(&mut ncm as *mut _ as _), 0, dpi as u32);
    let mut lf = if sys.is_ok() { ncm.lfMessageFont } else { logfont("Segoe UI", 12 * dpi / 96) };
    lf.lfFaceName = logfont("Segoe UI", 0).lfFaceName; // system size, but the Korean UI font draws '\\' in paths as '₩'
    lf.lfHeight = text_px(lf.lfHeight, app(|a| a.s.text_size), dpi);
    lf
}

thread_local! {
    // the folder tree's and the classic lists' font, Windows' icon title font: [at its own size, at Grids' text size].
    // None until a text size is picked: the controls then keep the font Windows gave them. Not in App: a list may
    // change its view while Grids holds that.
    static VIEW_FONTS: Cell<Option<[HFONT; 2]>> = const { Cell::new(None) };
    // the tree's row height past its text line, as Windows made it, and the DPI it was measured at
    static TREE_PAD: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

unsafe fn line_h(font: HFONT) -> i32 {
    let dc = GetDC(None);
    let old = SelectObject(dc, font.into());
    let mut tm = TEXTMETRICW::default();
    _ = GetTextMetricsW(dc, &mut tm);
    SelectObject(dc, old);
    ReleaseDC(None, dc);
    tm.tmHeight
}

// The tree and every classic list given their font again: a text size was picked, the DPI changed, or Explorer's
// controls took Windows' font back by themselves. The old fonts go once nothing draws with them.
pub(crate) unsafe fn refont_views() {
    let (dpi, pct, panes) = app(|a| (a.dpi, a.s.text_size, a.panes.iter().flatten().map(|p| p.hwnd).collect::<Vec<_>>()));
    if pct == 100 && VIEW_FONTS.get().is_none() {
        return;
    }
    let mut lf = LOGFONTW::default();
    if SystemParametersInfoForDpi(SPI_GETICONTITLELOGFONT.0, size_of::<LOGFONTW>() as u32, Some(&mut lf as *mut _ as _), 0, dpi as u32).is_err() {
        return;
    }
    let fonts = [100, pct].map(|pct| CreateFontIndirectW(&LOGFONTW { lfHeight: text_px(lf.lfHeight, pct, dpi), ..lf }));
    let old = VIEW_FONTS.replace(Some(fonts));
    refont_tree(fonts[1], dpi);
    for p in panes {
        for lv in children_of(p, "SysListView32") {
            refont_list(lv);
        }
    }
    for f in old.into_iter().flatten() {
        _ = DeleteObject(f.into());
    }
}

// The row height goes with every font: the tree control may have set its own again.
unsafe fn refont_tree(font: HFONT, dpi: i32) {
    let th = app(|a| a.tree_hwnd);
    if th.0.is_null() {
        return;
    }
    let Ok(tv) = FindWindowExW(Some(th), None, w!("SysTreeView32"), PCWSTR::null()) else { return };
    let (pad, at) = TREE_PAD.get().unwrap_or_else(|| {
        let was = HFONT(SendMessageW(tv, WM_GETFONT, None, None).0 as _);
        ((SendMessageW(tv, TVM_GETITEMHEIGHT, None, None).0 as i32 - line_h(was)).max(0), dpi)
    });
    TREE_PAD.set(Some((pad, at)));
    SendMessageW(tv, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
    SendMessageW(tv, TVM_SETITEMHEIGHT, Some(WPARAM((line_h(font) + pad * dpi / at) as usize)), None);
}

// A classic list and its column titles in Grids' text size, in Details only: its rows are as tall as their text,
// while icons and tiles leave a fixed room for names, so those keep Windows' size.
pub(crate) unsafe fn refont_list(lv: HWND) {
    let Some([own, grown]) = VIEW_FONTS.get() else { return };
    let font = if SendMessageW(lv, LVM_GETVIEW, None, None).0 as u32 == LV_VIEW_DETAILS { grown } else { own };
    let header = HWND(SendMessageW(lv, LVM_GETHEADER, None, None).0 as _);
    for h in [header, lv].into_iter().filter(|h| !h.0.is_null()) {
        SendMessageW(h, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
    }
    // told its size again, it makes room for taller column titles
    let mut rc = RECT::default();
    _ = GetWindowRect(lv, &mut rc);
    let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOOWNERZORDER | SWP_NOZORDER;
    let at = WINDOWPOS { hwnd: lv, cx: rc.right - rc.left, cy: rc.bottom - rc.top, flags, ..Default::default() };
    SendMessageW(lv, WM_WINDOWPOSCHANGED, None, Some(LPARAM(&at as *const _ as isize)));
}

// The font for a group title Grids draws: Windows' size at any text size, as the title's height stays.
pub(crate) unsafe fn group_font(lv: HWND) -> HFONT {
    VIEW_FONTS.get().map_or_else(|| HFONT(SendMessageW(lv, WM_GETFONT, None, None).0 as _), |f| f[0])
}

// View menu > Text size: Grids' own text, Windows' setting left alone. The bars, fields and popups follow as they do
// when that one changes (WM_FONT_SYNC).
pub(crate) unsafe fn put_text_size(pct: i32) {
    let main = app(|a| {
        a.s.text_size = pct;
        a.main
    });
    SendMessageW(main, WM_FONT_SYNC, None, None);
}

pub(crate) unsafe fn set_text_size(pct: i32) {
    put_text_size(pct);
    let classic = (0..MAXP).any(|i| view_of::<IShellView>(i).is_some() && !dui_list(i));
    set_note(text_size_note(pct, classic, KO.load(Ordering::Relaxed)));
}

/// What the status line says then; with no classic list on screen, that the file lists stay as they are.
pub(crate) fn text_size_note(pct: i32, classic: bool, ko: bool) -> String {
    match (ko, classic || pct == 100) {
        (true, true) => format!("글자 크기: {pct}% · 보기 메뉴(Alt) > 글자 크기"),
        (true, false) => format!("글자 크기: {pct}% (Windows 11 새 파일 목록은 Windows 크기 그대로)"),
        (false, true) => format!("Text size: {pct}% · View menu (Alt) > Text size"),
        (false, false) => format!("Text size: {pct}% (Windows 11's newer file list keeps Windows' size)"),
    }
}

// How many px taller than at the default text size the bars must be for this UI font (lf_height its LOGFONT height,
// tm_height the measured tmHeight). The default message font is 12 px at 96 DPI (tmHeight 16): up to that, rounded
// for the DPI, it is 0 whatever GDI's rounding measures (or ui_logfont's fallback), so no bar moves by a stray pixel;
// a bigger Text size counts what its line is taller than the default 16 px one.
pub(crate) fn text_grow(lf_height: i32, tm_height: i32, dpi: i32) -> i32 {
    if lf_height.abs() <= (12 * dpi + 48) / 96 {
        0
    } else {
        (tm_height - 16 * dpi / 96).max(0)
    }
}

// Whether the font in use (old) and the one Windows' settings now ask for (new) draw differently. Compared
// after ui_logfont's face override, so a Korean message font named Malgun Gothic doesn't count as a change.
pub(crate) fn font_changed(old: &LOGFONTW, new: &LOGFONTW) -> bool {
    let face = |lf: &LOGFONTW| lf.lfFaceName.iter().take_while(|&&c| c != 0).copied().collect::<Vec<u16>>();
    old.lfHeight != new.lfHeight || old.lfWeight != new.lfWeight || old.lfItalic != new.lfItalic || face(old) != face(new)
}

// A WM_SETTINGCHANGE that may carry a new UI font size: the window metrics (Text size, "Make text bigger")
// or the icon title font. Light/dark ("ImmersiveColorSet") and the rest are not ours to refont for.
pub(crate) fn metrics_note(wp: usize, area: Option<&str>) -> bool {
    wp == SPI_SETNONCLIENTMETRICS.0 as usize || wp == SPI_SETICONTITLELOGFONT.0 as usize || area == Some("WindowMetrics")
}

// Windows' own UI font at this DPI (no custom fonts: they only reached our chrome and cost paint time),
// plus the icon font for the buttons: Segoe Fluent Icons where Windows 11 has it, so they match Explorer,
// else Segoe MDL2 Assets (same code points). Pushed to every edit; also used on DPI change.
pub(crate) unsafe fn apply_font() {
    let dpi = app(|a| a.dpi);
    let lf = ui_logfont(dpi);
    let font = CreateFontIndirectW(&lf);
    let small = CreateFontIndirectW(&LOGFONTW { lfHeight: lf.lfHeight * 85 / 100, ..lf });
    let dc = GetDC(None);
    let old = SelectObject(dc, font.into());
    let mut tm = TEXTMETRICW::default();
    _ = GetTextMetricsW(dc, &mut tm);
    let fluent = CreateFontIndirectW(&logfont(FLUENT_ICONS, 14 * dpi / 96));
    SelectObject(dc, fluent.into());
    let mut face = [0u16; 32];
    let n = GetTextFaceW(dc, Some(&mut face)).clamp(0, face.len() as i32) as usize;
    SelectObject(dc, old); // deselect before deleting, or the delete fails and leaks on every DPI change
    ReleaseDC(None, dc);
    let is_fluent = icon_face(&String::from_utf16_lossy(&face[..n])) == FLUENT_ICONS;
    FLUENT_ON.store(is_fluent, Ordering::Relaxed); // Windows 11: the chrome's shapes round to match (draw::rounded)
    let icon_font = if is_fluent {
        fluent
    } else {
        if !fluent.is_invalid() {
            _ = DeleteObject(fluent.into());
        }
        CreateFontIndirectW(&logfont(MDL2_ICONS, 14 * dpi / 96))
    };
    let (old, old_icon, panes, load_edit) = app(|a| {
        a.fh = tm.tmHeight;
        TEXT_GROW.store(text_grow(lf.lfHeight, tm.tmHeight, dpi), Ordering::Relaxed);
        let old_small = std::mem::replace(&mut a.small_font, small);
        if !old_small.is_invalid() {
            unsafe { _ = DeleteObject(old_small.into()) };
        }
        let old = std::mem::replace(&mut a.font, font);
        let old_icon = std::mem::replace(&mut a.icon_font, icon_font);
        (old, old_icon, a.panes.iter().flatten().map(|p| p.hwnd).collect::<Vec<_>>(), a.load_edit)
    });
    if !load_edit.0.is_null() {
        SendMessageW(load_edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
    }
    for &p in &panes {
        for id in [ID_EDIT, ID_FILTER] {
            if let Ok(c) = GetDlgItem(Some(p), id) {
                SendMessageW(c, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            }
        }
    }
    rename_refont(); // the batch rename window stays open while the main window moves: off the old font first
    peek::refont(); // and the preview: its bold / code / title fonts come from the old one
    for f in [old, old_icon].into_iter().filter(|f| !f.is_invalid()) {
        _ = DeleteObject(f.into());
    }
    refont_views();
    relayout();
    // the pane bars grew or shrank with the text: a pane whose height came out the same gets no WM_SIZE, so every
    // pane lays out its fields and list here (as toggle_tabs does)
    for p in panes {
        layout_pane(p);
    }
    redraw_all();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_px_scaled_and_capped() {
        assert_eq!(TEXT_SIZES.map(|pct| text_px(-12, pct, 96)), [-12, -14, -16, -18]);
        assert_eq!(TEXT_SIZES.map(|pct| text_px(-18, pct, 144)), [-18, -21, -23, -27]); // a 150 % screen
        assert_eq!(text_px(12, 150, 96), 18); // a cell height keeps its sign
        assert_eq!(text_px(0, 150, 96), 0); // GDI's default height stays that
        // with Windows' own Text size on top: 225 % at most, and never under what Windows asks for
        assert_eq!(text_px(-15, 150, 96), -23);
        assert_eq!(text_px(-24, 150, 96), -27);
        assert_eq!(text_px(-27, 150, 96), -27);
        assert_eq!(text_px(-30, 115, 96), -30);
        for dpi in [96, 120, 144, 192, 240] {
            assert_eq!(text_px(-12 * dpi / 96, 100, dpi), -12 * dpi / 96, "{dpi}"); // 100 %: as it was
        }
    }

    #[test]
    fn text_size_notes() {
        assert_eq!(text_size_note(130, true, true), "글자 크기: 130% · 보기 메뉴(Alt) > 글자 크기");
        assert_eq!(text_size_note(130, true, false), "Text size: 130% · View menu (Alt) > Text size");
        assert!(text_size_note(150, false, true).contains("Windows 11 새 파일 목록") && text_size_note(150, false, false).contains("newer file list"));
        assert_eq!(text_size_note(100, false, true), text_size_note(100, true, true)); // back to normal: nothing left out
        let wide = |s: &str| s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>();
        for (classic, ko) in [(true, true), (true, false), (false, true), (false, false)] {
            assert!(wide(&text_size_note(150, classic, ko)) <= 80);
        }
    }

    #[test]
    fn icon_face_pick() {
        assert_eq!(icon_face("Segoe Fluent Icons"), "Segoe Fluent Icons");
        assert_eq!(icon_face("segoe FLUENT icons"), "Segoe Fluent Icons"); // case
        assert_eq!(icon_face("Segoe Fluent Icons\0"), "Segoe Fluent Icons"); // trailing NUL
        assert_eq!(icon_face(""), "Segoe MDL2 Assets");
        assert_eq!(icon_face("Arial"), "Segoe MDL2 Assets"); // GDI's substitute on Windows 10
        assert_eq!(icon_face("Segoe MDL2 Assets"), "Segoe MDL2 Assets");
        assert_eq!(icon_face("Segoe Fluent"), "Segoe MDL2 Assets");
    }

    #[test]
    fn text_grow_only_past_default() {
        // the default text size gives 0 at any DPI, also when GDI measures a pixel more, or on ui_logfont's fallback
        for dpi in [96, 106, 120, 144, 168, 192, 240] {
            let lf = (12 * dpi + 48) / 96;
            for tm in [16 * dpi / 96, 16 * dpi / 96 + 1, 16 * dpi / 96 + 2] {
                assert_eq!(text_grow(-lf, tm, dpi), 0, "{dpi} {tm}");
            }
            assert_eq!(text_grow(logfont("Segoe UI", 12 * dpi / 96).lfHeight, 16 * dpi / 96 + 1, dpi), 0, "{dpi}");
        }
        // Text size 125 .. 225 % at 96 DPI: what the line is taller than the default 16 px one
        assert_eq!(text_grow(-15, 20, 96), 4);
        assert_eq!(text_grow(-18, 24, 96), 8);
        assert_eq!(text_grow(-24, 32, 96), 16);
        assert_eq!(text_grow(-27, 36, 96), 20);
        assert_eq!(text_grow(27, 36, 96), 20); // a cell height (positive) counts the same
        assert_eq!(text_grow(-36, 48, 144), 24); // 200 % on a 150 % screen
        assert_eq!(text_grow(-14, 15, 96), 0); // never negative
    }

    #[test]
    fn font_change_seen() {
        let base = logfont("Segoe UI", 12);
        assert!(!font_changed(&base, &base)); // same font: another metric (scrollbar width) moved
        assert!(font_changed(&base, &logfont("Segoe UI", 15))); // Text size raised
        assert!(font_changed(&base, &logfont("Arial", 12))); // another face
        assert!(font_changed(&base, &LOGFONTW { lfWeight: 700, ..base }));
        let mut junk = base; // garbage past the terminating NUL is not a different face
        junk.lfFaceName[20] = b'x' as u16;
        assert!(!font_changed(&base, &junk));
    }

    #[test]
    fn metrics_note_pick() {
        assert!(metrics_note(SPI_SETNONCLIENTMETRICS.0 as usize, None));
        assert!(metrics_note(SPI_SETNONCLIENTMETRICS.0 as usize, Some("WindowMetrics")));
        assert!(metrics_note(SPI_SETICONTITLELOGFONT.0 as usize, None));
        assert!(metrics_note(0, Some("WindowMetrics")));
        assert!(!metrics_note(0, Some("ImmersiveColorSet")));
        assert!(!metrics_note(SPI_SETHIGHCONTRAST.0 as usize, None));
        assert!(!metrics_note(0, Some("intl")));
        assert!(!metrics_note(0, None));
    }
}
