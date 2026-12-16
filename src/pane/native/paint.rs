//! Direct2D paint for the visible rows. Text formats and text layouts are cached.
//! A small vertical scroll copies the body bitmap and draws only the new band.

use std::sync::OnceLock;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2U, D2D_RECT_F, D2D_RECT_U, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
    D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_RETAIN_CONTENTS, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE, D2D1_TEXT_ANTIALIAS_MODE_ALIASED, D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontFace, IDWriteTextFormat, IDWriteTextLayout, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_METRICS, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_GLYPH_METRICS, DWRITE_GLYPH_RUN,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_MEASURING_MODE_GDI_CLASSIC, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_EMERGENCY_BREAK, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Direct2D::D2D1_BITMAP_INTERPOLATION_MODE_LINEAR;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN};

use super::textcache::{self, TextCache};
use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS};
use windows::Win32::UI::Shell::{SHGetStockIconInfo, SHSTOCKICONINFO, SHGSI_ICON, SHGSI_SMALLICON, SIID_DOCNOASSOC, SIID_FOLDER};
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, DrawIconEx, SystemParametersInfoW, DI_NORMAL, HICON, SPI_GETFONTSMOOTHING, SPI_GETFONTSMOOTHINGTYPE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use super::layout::{
    col_index, detail_margin_px, detail_row_fill, empty_text_band, explorer_font_px, header_label_rect, row_selected, shown_left, shown_width, sort_chevron, sort_chevron_stroke, text_smooth, ListColors, TextSmooth,
    PxRect, RowLook,
};
use crate::{px, LIST_FONT_BODY, LIST_FONT_GROUP, LIST_FONT_META, LIST_SEL_BAR_DIP, LIST_SEL_RADIUS_DIP};
use super::model::{Column, Direction, SortSpec};
use crate::ui_face;

pub(crate) struct RowPaint {
    pub name: Vec<u16>,
    pub date: String,
    pub kind: String,
    pub size: String,
    pub dir: bool,
    pub hidden: bool,
    /// System image-list index. Negative means the generic placeholder.
    pub icon_index: i32,
    pub icon_overlay: u8,
    pub icon_ready: bool,
    /// File identity for the thumbnail cache. Zero width means the cell draws the icon.
    pub file_size: u64,
    pub written: u64,
    pub thumb_w: u32,
    pub thumb_h: u32,
    pub look: RowLook,
    /// Clipboard cut. The icon is drawn at half strength. The name stays the ordinary colour.
    pub cut: bool,
    /// The list control has keyboard focus and its top-level window is active.
    /// Light live selection uses the blue fill and border; otherwise the grey
    /// fill with no border. Dark selection keeps the focused fill and accent strip.
    pub focus_live: bool,
    /// Selected details row continues into the row above, so that edge has no border.
    pub join_above: bool,
    /// Selected details row continues into the row below.
    pub join_below: bool,
    /// Index in the filtered view, not the position inside `Frame::rows`.
    /// In a grouped details list this is the visual row, header included.
    pub slot: usize,
    /// Icon view with group headers, or a flat icon cell with its own pitch.
    /// `origin_*` is the cell's client position.
    pub placed: bool,
    pub origin_x: i32,
    pub origin_y: i32,
    /// Grouped details: client y of this row's top, because group headers are taller than rows. None = uniform rows.
    pub detail_y: Option<i32>,
    /// Icon row pitch. Zero uses [`Frame::row_h`].
    pub cell_h: i32,
    /// Label lines for this icon cell. Zero uses [`Frame::label_lines`].
    pub lines: u8,
    /// An ok mark in this folder. The star is drawn on the icon, not by the overlay.
    pub marked: bool,
}

/// One group header. `y` is the client coordinate, under the column header in details.
pub(crate) struct GroupHeaderPaint {
    pub text: String,
    pub collapsed: bool,
    pub hot: bool,
    pub focused: bool,
    pub y: i32,
    pub h: i32,
}

pub(crate) struct Frame {
    pub rows: Vec<RowPaint>,
    /// Listing row at the top of the body. A partial paint may start later than this.
    pub view_top: usize,
    pub widths: [i32; 4],
    /// Visible columns in on-screen order. Widths stay indexed by the fixed column slot.
    pub shown: Vec<super::model::Column>,
    pub scroll_x: i32,
    pub header_h: i32,
    pub row_h: i32,
    pub radius: i32,
    pub icon: i32,
    pub icon_gap: i32,
    pub pad_x: i32,
    pub client_w: i32,
    /// Icon view. Details leaves this false and ignores the cell fields.
    pub icon_view: bool,
    pub columns: usize,
    pub cell_w: i32,
    /// Selection width. Left-aligned in the cell.
    pub content_w: i32,
    pub origin_x: i32,
    pub origin_y: i32,
    /// 1 for small-icon tiles, 2 for medium and larger.
    pub label_lines: u8,
    pub colors: ListColors,
    pub sort: SortSpec,
    pub headers: [String; 4],
    pub empty: Option<String>,
    pub dpi: i32,
    /// Folder the row names are relative to. Thumbnail lookup uses it.
    pub folder: String,
    pub group_headers: Vec<GroupHeaderPaint>,
    /// Grouped paints draw the body once. A clip only clears the new band, so the scroll copy stays.
    pub grouped: bool,
    /// Grouped details list: group headers use the centred label placement.
    pub details_groups: bool,
    /// Rubber-band rectangle in client pixels. Drawn after the rows.
    pub band: Option<PxRect>,
    /// Shell view mode and logical icon size. The star box uses the same pair as the overlay.
    pub shell_mode: i32,
    pub shell_icon: i32,
}

/// `true` when the name uses the grey secondary brush.
/// Explorer ghosts a cut icon and leaves the name on the ordinary text colour,
/// including a selected or focused row. Hidden files keep that same name colour.
/// Selection and focus change the row fill, not this choice.
pub(crate) fn name_uses_sub(cut: bool, hidden: bool) -> bool {
    let _ = (cut, hidden);
    false
}

pub(crate) struct Renderer {
    target: ID2D1HwndRenderTarget,
    body: IDWriteTextFormat,
    /// Details file name, 9 pt. Icon labels stay on `body`.
    name: IDWriteTextFormat,
    meta: IDWriteTextFormat,
    head: IDWriteTextFormat,
    size_meta: IDWriteTextFormat,
    col_head: IDWriteTextFormat,
    group: IDWriteTextFormat,
    tile: IDWriteTextFormat,
    label: IDWriteTextFormat,
    center: IDWriteTextFormat,
    bg: ID2D1SolidColorBrush,
    header: ID2D1SolidColorBrush,
    text: ID2D1SolidColorBrush,
    /// Date, Type, and Size. [`ListColors::column`].
    column: ID2D1SolidColorBrush,
    sub: ID2D1SolidColorBrush,
    line: ID2D1SolidColorBrush,
    hover: ID2D1SolidColorBrush,
    header_hover: ID2D1SolidColorBrush,
    sel_focus: ID2D1SolidColorBrush,
    sel_idle: ID2D1SolidColorBrush,
    sel_focus_hover: ID2D1SolidColorBrush,
    sel_idle_hover: ID2D1SolidColorBrush,
    bar_focus: ID2D1SolidColorBrush,
    bar_idle: ID2D1SolidColorBrush,
    sel_border: ID2D1SolidColorBrush,
    sel_idle_border: ID2D1SolidColorBrush,
    accent: ID2D1SolidColorBrush,
    header_text: ID2D1SolidColorBrush,
    group_text: ID2D1SolidColorBrush,
    group_line: ID2D1SolidColorBrush,
    sort_mark: ID2D1SolidColorBrush,
    header_rule: ID2D1SolidColorBrush,
    /// White back plate and its 1 px edge. Large icons only.
    plate: ID2D1SolidColorBrush,
    plate_edge: ID2D1SolidColorBrush,
    plate_edge_sel: ID2D1SolidColorBrush,
    folder: Option<ID2D1Bitmap>,
    file: Option<ID2D1Bitmap>,
    /// Generic shell placeholders at the icon-view size. Keyed by (folder, px).
    stocks: std::collections::HashMap<(u8, u32), ID2D1Bitmap>,
    /// Shell bitmaps for this device, keyed by image index, overlay, and pixel size.
    shell: std::collections::HashMap<(i32, u8, u32), ID2D1Bitmap>,
    /// Fitted thumbnails for this device. Dropped with the shell bitmaps on a mode change.
    thumbs: std::collections::HashMap<String, ID2D1Bitmap>,
    dpi: i32,
    colors: ListColors,
    w: u32,
    h: u32,
    /// Layouts for strings this list has already measured. UI thread only.
    cache: TextCache<IDWriteTextLayout>,
    /// ASCII advances for icon names. Building a text layout per new name was the page-down cost.
    ascii: Option<AsciiRun>,
    font_version: u64,
    /// A successful present left pixels we can copy. The first frame cannot blit.
    presented: bool,
    /// `CopyFromRenderTarget` failed. Later scrolls paint the body instead of retrying.
    blit_ok: bool,
    shift_bitmap: Option<ID2D1Bitmap>,
    shift_w: u32,
    shift_h: u32,
    pending_shift: Option<PendingShift>,
    /// Premultiplied star sprites, keyed by the star box in pixels. The pad is the overlay's blit inset.
    stars: std::collections::HashMap<(i32, i32), StarGpu>,
}

struct PendingShift {
    dst_y: f32,
    width: f32,
    height: f32,
}

struct StarGpu {
    bitmap: ID2D1Bitmap,
    pad: i32,
    w: u32,
    h: u32,
}

/// One font's ASCII advances, in pixels. Icon names skip `CreateTextLayout` when every character is here.
struct AsciiRun {
    face: IDWriteFontFace,
    glyphs: [u16; 128],
    advances: [f32; 128],
    ascent: f32,
    font_px: f32,
    version: u64,
}

/// Factories and text formats, once per process. Called on the UI thread before
/// the first folder so the first paint does not create them.
pub(crate) fn warm(dpi: i32) {
    let _ = d2d_factory();
    let _ = dw_factory();
    let _ = text_formats(dpi.max(96));
}

/// Which DirectWrite format a cached layout was built with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TextRole {
    Body = 1,
    Meta = 2,
    Head = 3,
    SizeMeta = 4,
    /// Column header. 9 pt regular, left aligned. Group headers stay on [`TextRole::Head`].
    ColHead = 5,
    Tile = 6,
    Label = 7,
    Center = 8,
    /// Details file name. 9 pt, not the 13 DIP icon body.
    Name = 9,
    /// Group header label. 12 pt regular, like Explorer.
    Group = 10,
}

/// Natural width for auto-fit. Wrapping is off, so this only has to be wider than a name.
const NATURAL_WIDTH: i32 = 16_384;

struct TextFormats {
    dpi: i32,
    face: &'static str,
    version: u64,
    body: IDWriteTextFormat,
    name: IDWriteTextFormat,
    meta: IDWriteTextFormat,
    head: IDWriteTextFormat,
    size_meta: IDWriteTextFormat,
    col_head: IDWriteTextFormat,
    group: IDWriteTextFormat,
    tile: IDWriteTextFormat,
    label: IDWriteTextFormat,
    center: IDWriteTextFormat,
}

impl Clone for TextFormats {
    fn clone(&self) -> Self {
        Self {
            dpi: self.dpi,
            face: self.face,
            version: self.version,
            body: self.body.clone(),
            name: self.name.clone(),
            meta: self.meta.clone(),
            head: self.head.clone(),
            size_meta: self.size_meta.clone(),
            col_head: self.col_head.clone(),
            group: self.group.clone(),
            tile: self.tile.clone(),
            label: self.label.clone(),
            center: self.center.clone(),
        }
    }
}

fn text_formats(dpi: i32) -> windows::core::Result<TextFormats> {
    static CACHE: OnceLock<std::sync::Mutex<Option<TextFormats>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(None));
    let mut guard = cache.lock().unwrap_or_else(|err| err.into_inner());
    let face = ui_face();
    if let Some(hit) = guard.as_ref().filter(|formats| formats.dpi == dpi && formats.face == face) {
        return Ok(hit.clone());
    }
    let version = textcache::bump_font_version();
    let built = build_formats(dpi, face, version)?;
    *guard = Some(built.clone());
    Ok(built)
}

fn build_formats(dpi: i32, face: &'static str, version: u64) -> windows::core::Result<TextFormats> {
    let scale = dpi.max(96) as f32 / 96.0;
    let body_px = LIST_FONT_BODY as f32 * scale;
    // Details file names match the Explorer icon-title size (9 pt). `body` stays
    // the 13 DIP face so icon labels and the ASCII advance cache keep one size.
    let name_px = explorer_font_px(dpi) as f32;
    let meta_px = LIST_FONT_META as f32 * scale;
    Ok(TextFormats {
        dpi,
        face,
        version,
        body: empty_line(body_px)?,
        name: text_format(DWRITE_FONT_WEIGHT_NORMAL, false, name_px)?,
        meta: text_format(DWRITE_FONT_WEIGHT_NORMAL, false, meta_px)?,
        head: text_format(DWRITE_FONT_WEIGHT_MEDIUM, false, body_px)?,
        size_meta: text_format(DWRITE_FONT_WEIGHT_NORMAL, true, meta_px)?,
        col_head: text_format(DWRITE_FONT_WEIGHT_NORMAL, false, name_px)?,
        group: text_format(DWRITE_FONT_WEIGHT_NORMAL, false, LIST_FONT_GROUP as f32 * scale)?,
        tile: name_format(name_px, false)?,
        label: name_format(name_px, true)?,
        center: centered_line(name_px)?,
    })
}

/// Icon-view name. `wrap` is the two-line centred label. Otherwise one leading line.
fn name_format(dip: f32, wrap: bool) -> windows::core::Result<IDWriteTextFormat> {
    let format = text_format(DWRITE_FONT_WEIGHT_NORMAL, false, dip)?;
    unsafe {
        // Break at spaces. A long word that does not fit breaks mid-word, then
        // the last line ellipsizes. That is the hosted icon label.
        let _ = format.SetWordWrapping(if wrap { DWRITE_WORD_WRAPPING_EMERGENCY_BREAK } else { DWRITE_WORD_WRAPPING_NO_WRAP });
        let _ = format.SetParagraphAlignment(if wrap { DWRITE_PARAGRAPH_ALIGNMENT_NEAR } else { DWRITE_PARAGRAPH_ALIGNMENT_CENTER });
        let _ = format.SetTextAlignment(if wrap { DWRITE_TEXT_ALIGNMENT_CENTER } else { DWRITE_TEXT_ALIGNMENT_LEADING });
        let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
        if let Ok(sign) = dw_factory().CreateEllipsisTrimmingSign(&format) {
            let _ = format.SetTrimming(&trim, &sign);
        }
    }
    Ok(format)
}

/// One centred line under the icon box. The line starts at the top of the
/// label rect, the same y as a wrapped name, so a short title does not sit
/// lower than its neighbours.
fn centered_line(dip: f32) -> windows::core::Result<IDWriteTextFormat> {
    let format = text_format(DWRITE_FONT_WEIGHT_NORMAL, false, dip)?;
    unsafe {
        let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let _ = format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
        if let Ok(sign) = dw_factory().CreateEllipsisTrimmingSign(&format) {
            let _ = format.SetTrimming(&trim, &sign);
        }
    }
    Ok(format)
}

/// Empty-folder line. Centred in the short band under the header.
fn empty_line(dip: f32) -> windows::core::Result<IDWriteTextFormat> {
    let format = text_format(DWRITE_FONT_WEIGHT_NORMAL, false, dip)?;
    unsafe {
        let _ = format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    }
    Ok(format)
}

fn d2d_factory() -> &'static ID2D1Factory {
    static F: OnceLock<ID2D1Factory> = OnceLock::new();
    F.get_or_init(|| {
        super::timing::mark("d2d_factory_begin");
        let factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).expect("d2d factory") };
        super::timing::mark("d2d_factory_end");
        factory
    })
}

fn read_smooth() -> TextSmooth {
    unsafe {
        let mut enabled = 0i32;
        let mut kind = 0u32;
        let flags = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        let on = SystemParametersInfoW(SPI_GETFONTSMOOTHING, 0, Some(&mut enabled as *mut i32 as *mut _), flags).is_ok();
        let typed = SystemParametersInfoW(SPI_GETFONTSMOOTHINGTYPE, 0, Some(&mut kind as *mut u32 as *mut _), flags).is_ok();
        if on && typed {
            text_smooth(enabled != 0, kind)
        } else {
            TextSmooth::ClearType
        }
    }
}

/// D2D antialias mode for the system smoothing choice. The embedded list draws ClearType
/// with coloured fringes on the dark theme too (measured, details and icon labels), so the
/// theme does not change the mode.
fn aa_mode(smooth: TextSmooth) -> D2D1_TEXT_ANTIALIAS_MODE {
    match smooth {
        TextSmooth::Off => D2D1_TEXT_ANTIALIAS_MODE_ALIASED,
        TextSmooth::Gray => D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
        TextSmooth::ClearType => D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE,
    }
}

fn apply_text_mode(target: &ID2D1HwndRenderTarget, hwnd: HWND) {
    let mode = aa_mode(read_smooth());
    unsafe { target.SetTextAntialiasMode(mode) };
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if monitor.is_invalid() {
        return;
    }
    if let Ok(params) = unsafe { dw_factory().CreateMonitorRenderingParams(monitor) } {
        unsafe { target.SetTextRenderingParams(&params) };
    }
}

/// GDI-classic metrics. The embedded list's glyph advances match hinted
/// integer-ish advances, and the stems are darker than natural-mode ClearType.
fn gdi_layout(units: &[u16], format: &IDWriteTextFormat, width: f32, height: f32) -> windows::core::Result<IDWriteTextLayout> {
    unsafe { dw_factory().CreateGdiCompatibleTextLayout(units, format, width, height, 1.0, None, false) }
}

fn dw_factory() -> &'static IDWriteFactory {
    static F: OnceLock<IDWriteFactory> = OnceLock::new();
    F.get_or_init(|| {
        super::timing::mark("dwrite_factory_begin");
        let factory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).expect("dwrite factory") };
        super::timing::mark("dwrite_factory_end");
        factory
    })
}

fn color(rgb: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 0xff) as f32 / 255.0,
        g: ((rgb >> 8) & 0xff) as f32 / 255.0,
        b: (rgb & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

fn text_format(weight: DWRITE_FONT_WEIGHT, align_right: bool, dip: f32) -> windows::core::Result<IDWriteTextFormat> {
    // An empty locale is the user default. A null locale is E_INVALIDARG.
    let locale = windows::core::w!("");
    let mut format = create_format(ui_face(), weight, dip, locale);
    if format.is_err() {
        format = create_format("Segoe UI", weight, dip, locale);
    }
    let format = format?;
    unsafe {
        let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = format.SetTextAlignment(if align_right { DWRITE_TEXT_ALIGNMENT_TRAILING } else { DWRITE_TEXT_ALIGNMENT_LEADING });
        let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
        if let Ok(sign) = dw_factory().CreateEllipsisTrimmingSign(&format) {
            let _ = format.SetTrimming(&trim, &sign);
        }
    }
    Ok(format)
}

fn create_format(face: &str, weight: DWRITE_FONT_WEIGHT, dip: f32, locale: PCWSTR) -> windows::core::Result<IDWriteTextFormat> {
    let wide: Vec<u16> = face.encode_utf16().chain(std::iter::once(0)).collect();
    let format = unsafe { dw_factory().CreateTextFormat(PCWSTR(wide.as_ptr()), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, dip, locale) }?;
    super::counters::note_text_layout();
    Ok(format)
}

impl Renderer {
    pub(crate) fn new(hwnd: HWND, dpi: i32, colors: &ListColors, w: u32, h: u32) -> windows::core::Result<Self> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: windows::Win32::Graphics::Direct2D::Common::D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_UNKNOWN,
                alphaMode: windows::Win32::Graphics::Direct2D::Common::D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 0.0,
            dpiY: 0.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U { width: w.max(1), height: h.max(1) },
            presentOptions: D2D1_PRESENT_OPTIONS_RETAIN_CONTENTS,
        };
        super::timing::mark("hwnd_target_begin");
        let target = unsafe { d2d_factory().CreateHwndRenderTarget(&props, &hwnd_props)? };
        super::timing::mark("hwnd_target_end");
        // 96 DPI makes one unit one physical pixel, the same space as InvalidateRect.
        unsafe { target.SetDpi(96.0, 96.0) };
        apply_text_mode(&target, hwnd);
        super::timing::mark("text_formats_begin");
        let formats = text_formats(dpi.max(96))?;
        super::timing::mark("text_formats_end");
        let bg = solid(&target, colors.bg)?;
        let header = solid(&target, colors.header)?;
        let text = solid(&target, colors.text)?;
        let column = solid(&target, colors.column)?;
        let sub = solid(&target, colors.sub)?;
        let line = solid(&target, colors.line)?;
        let hover = solid(&target, colors.hover)?;
        let header_hover = solid(&target, colors.header_hover)?;
        let sel_focus = solid(&target, colors.sel_focus)?;
        let sel_idle = solid(&target, colors.sel_idle)?;
        let sel_focus_hover = solid(&target, colors.sel_focus_hover)?;
        let sel_idle_hover = solid(&target, colors.sel_idle_hover)?;
        let bar_focus = solid(&target, colors.bar_focus.unwrap_or(colors.accent))?;
        let bar_idle = solid(&target, colors.bar_idle.unwrap_or(colors.accent))?;
        let sel_border = solid(&target, colors.sel_border.unwrap_or(colors.accent))?;
        let sel_idle_border = solid(&target, colors.sel_idle_border.unwrap_or(colors.accent))?;
        let accent = solid(&target, colors.accent)?;
        let header_text = solid(&target, colors.header_text)?;
        let group_text = solid(&target, colors.group_text)?;
        let group_line = solid(&target, colors.group_line)?;
        let sort_mark = solid(&target, colors.sort_mark)?;
        let header_rule = solid(&target, colors.header_rule)?;
        let plate = solid(&target, crate::LIST_TILE_FILL)?;
        let plate_edge = solid(&target, crate::LIST_TILE_EDGE)?;
        let plate_edge_sel = solid(&target, crate::LIST_TILE_EDGE_SEL)?;
        let icon_px = crate::ui::px(dpi, 16).max(1) as u32;
        super::timing::mark("stock_icons_begin");
        let folder = stock_bitmap(&target, SIID_FOLDER, icon_px);
        let file = stock_bitmap(&target, SIID_DOCNOASSOC, icon_px);
        super::timing::mark("stock_icons_end");
        let mut renderer = Self {
            target,
            body: formats.body,
            name: formats.name,
            meta: formats.meta,
            head: formats.head,
            size_meta: formats.size_meta,
            col_head: formats.col_head,
            group: formats.group,
            tile: formats.tile,
            label: formats.label,
            center: formats.center,
            bg,
            header,
            text,
            column,
            sub,
            line,
            hover,
            header_hover,
            sel_focus,
            sel_idle,
            sel_focus_hover,
            sel_idle_hover,
            bar_focus,
            bar_idle,
            sel_border,
            sel_idle_border,
            accent,
            header_text,
            group_text,
            group_line,
            sort_mark,
            header_rule,
            plate,
            plate_edge,
            plate_edge_sel,
            folder,
            file,
            stocks: std::collections::HashMap::new(),
            shell: std::collections::HashMap::new(),
            thumbs: std::collections::HashMap::new(),
            dpi,
            colors: *colors,
            w,
            h,
            cache: TextCache::new(),
            ascii: None,
            font_version: 0,
            presented: false,
            blit_ok: true,
            shift_bitmap: None,
            shift_w: 0,
            shift_h: 0,
            pending_shift: None,
            stars: std::collections::HashMap::new(),
        };
        renderer.sync_text();
        Ok(renderer)
    }

    /// True after a present, so a scroll has pixels to copy. A failed copy turns this off.
    pub(crate) fn can_shift(&self) -> bool {
        self.presented && self.blit_ok && self.w > 0 && self.h > 0
    }

    /// Copy the body that stays on screen into a bitmap. The header is not copied.
    ///
    /// `ScrollWindowEx` moves the window bits and leaves the HwndRenderTarget's
    /// retained buffer where it was, so the next present would put the old frame
    /// back. The copy is the buffer the next `BeginDraw` actually draws on.
    /// Call this outside `BeginDraw`. A failure falls back to a full paint.
    pub(crate) fn capture_shift(&mut self, dy: i32, header_h: i32) -> bool {
        if !self.can_shift() || dy == 0 {
            return false;
        }
        let width = self.w as i32;
        let height = self.h as i32;
        let shift = dy.abs();
        if width <= 0 || header_h < 0 || height <= header_h || shift <= 0 {
            return false;
        }
        let copy_h = height - header_h - shift;
        if copy_h <= 0 {
            return false;
        }
        let src_y = if dy > 0 { header_h + shift } else { header_h };
        let dst_y = if dy > 0 { header_h } else { header_h + shift };
        if src_y < 0 || dst_y < 0 || src_y + copy_h > height {
            return false;
        }
        let need_w = width as u32;
        let need_h = (height - header_h) as u32;
        let src = D2D_RECT_U { left: 0, top: src_y as u32, right: need_w, bottom: (src_y + copy_h) as u32 };
        let fits = self.shift_bitmap.is_some() && self.shift_w >= need_w && self.shift_h >= need_h;
        if fits && self.copy_shift_src(&src) {
            self.pending_shift = Some(PendingShift { dst_y: dst_y as f32, width: width as f32, height: copy_h as f32 });
            return true;
        }
        // Ignore-alpha is the window format. Premultiplied is the other bitmap this target accepts.
        self.shift_bitmap = None;
        for alpha in [D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED] {
            if self.alloc_shift_bitmap(need_w, need_h, alpha) && self.copy_shift_src(&src) {
                self.pending_shift = Some(PendingShift { dst_y: dst_y as f32, width: width as f32, height: copy_h as f32 });
                return true;
            }
            self.shift_bitmap = None;
        }
        self.blit_ok = false;
        self.pending_shift = None;
        false
    }

    fn alloc_shift_bitmap(&mut self, width: u32, height: u32, alpha: windows::Win32::Graphics::Direct2D::Common::D2D1_ALPHA_MODE) -> bool {
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: alpha },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        match unsafe { self.target.CreateBitmap(D2D_SIZE_U { width, height }, None, 0, &props) } {
            Ok(bitmap) => {
                self.shift_bitmap = Some(bitmap);
                self.shift_w = width;
                self.shift_h = height;
                true
            }
            Err(_) => false,
        }
    }

    fn copy_shift_src(&self, src: &D2D_RECT_U) -> bool {
        let origin = D2D_POINT_2U { x: 0, y: 0 };
        self.shift_bitmap.as_ref().is_some_and(|bitmap| unsafe { bitmap.CopyFromRenderTarget(Some(&origin), &self.target, Some(src)).is_ok() })
    }

    /// Pixel width of `text` in this column. `None` when DirectWrite cannot build a layout.
    /// An empty string is 0. The layout is kept when the string, font, width, and DPI match.
    pub(crate) fn measure_text(&mut self, text: &str, column: usize, header: bool) -> Option<i32> {
        self.sync_text();
        if text.is_empty() {
            return Some(0);
        }
        let role = role_of_column(column, header);
        if let Some(width) = self.cache.width_of(text, role as u8, NATURAL_WIDTH) {
            return Some(width);
        }
        let format = self.role_format(role).clone();
        let units: Vec<u16> = text.encode_utf16().collect();
        let layout = gdi_layout(&units, &format, NATURAL_WIDTH as f32, 256.0).ok()?;
        super::counters::note_text_layout();
        let width = layout_width(&layout);
        self.cache.insert(text, role as u8, NATURAL_WIDTH, layout, width);
        Some(width)
    }

    fn sync_text(&mut self) {
        let Ok(formats) = text_formats(self.dpi) else { return };
        if formats.version != self.font_version {
            self.cache.set_font_version(formats.version);
            self.font_version = formats.version;
            self.body = formats.body;
            self.name = formats.name;
            self.meta = formats.meta;
            self.head = formats.head;
            self.size_meta = formats.size_meta;
            self.col_head = formats.col_head;
            self.group = formats.group;
            self.tile = formats.tile;
            self.label = formats.label;
            self.center = formats.center;
        }
        self.cache.set_dpi(self.dpi);
    }

    fn recolor(&mut self, colors: &ListColors) -> windows::core::Result<()> {
        self.bg = solid(&self.target, colors.bg)?;
        self.header = solid(&self.target, colors.header)?;
        self.text = solid(&self.target, colors.text)?;
        self.column = solid(&self.target, colors.column)?;
        self.sub = solid(&self.target, colors.sub)?;
        self.line = solid(&self.target, colors.line)?;
        self.hover = solid(&self.target, colors.hover)?;
        self.header_hover = solid(&self.target, colors.header_hover)?;
        self.sel_focus = solid(&self.target, colors.sel_focus)?;
        self.sel_idle = solid(&self.target, colors.sel_idle)?;
        self.sel_focus_hover = solid(&self.target, colors.sel_focus_hover)?;
        self.sel_idle_hover = solid(&self.target, colors.sel_idle_hover)?;
        self.bar_focus = solid(&self.target, colors.bar_focus.unwrap_or(colors.accent))?;
        self.bar_idle = solid(&self.target, colors.bar_idle.unwrap_or(colors.accent))?;
        self.sel_border = solid(&self.target, colors.sel_border.unwrap_or(colors.accent))?;
        self.sel_idle_border = solid(&self.target, colors.sel_idle_border.unwrap_or(colors.accent))?;
        self.accent = solid(&self.target, colors.accent)?;
        self.header_text = solid(&self.target, colors.header_text)?;
        self.group_text = solid(&self.target, colors.group_text)?;
        self.group_line = solid(&self.target, colors.group_line)?;
        self.sort_mark = solid(&self.target, colors.sort_mark)?;
        self.header_rule = solid(&self.target, colors.header_rule)?;
        self.colors = *colors;
        Ok(())
    }

    pub(crate) fn prepare(&mut self, hwnd: HWND, dpi: i32, colors: &ListColors, w: u32, h: u32) -> bool {
        if dpi != self.dpi || w == 0 || h == 0 {
            return false;
        }
        if colors != &self.colors {
            if self.recolor(colors).is_err() {
                return false;
            }
            apply_text_mode(&self.target, hwnd);
        }
        if w != self.w || h != self.h {
            let size = D2D_SIZE_U { width: w.max(1), height: h.max(1) };
            if unsafe { self.target.Resize(&size) }.is_err() {
                return false;
            }
            self.w = w;
            self.h = h;
            let _ = hwnd;
        }
        true
    }

    /// `full` clears the client. Otherwise each clip is filled and drawn on its own,
    /// so a hole between two dirty rows stays as it was. A captured shift is drawn
    /// first, and the clips cover the band that shift did not keep.
    pub(crate) fn paint(&mut self, frame: &Frame, clips: &[PxRect], header: bool, full: bool) -> bool {
        self.sync_text();
        self.cache.begin_frame();
        let shift = if full { None } else { self.pending_shift.take() };
        if full {
            self.pending_shift = None;
        }
        unsafe { self.target.BeginDraw() };
        if let Some(shift) = shift.as_ref() {
            self.draw_shift(shift);
        }
        if full {
            unsafe { self.target.Clear(Some(&color(frame.colors.bg))) };
            if header {
                self.header_bar(frame);
            }
            if frame.rows.is_empty() {
                if let Some(text) = &frame.empty {
                    self.centered(text, frame);
                }
            } else {
                self.rows(frame);
            }
        } else {
            for rect in clips {
                if rect.right <= rect.left || rect.bottom <= rect.top {
                    continue;
                }
                let bounds = d2rect(rect.left as f32, rect.top as f32, rect.right as f32, rect.bottom as f32);
                unsafe { self.target.PushAxisAlignedClip(&bounds, D2D1_ANTIALIAS_MODE_ALIASED) };
                fill(&self.target, &bounds, &self.bg);
                if header {
                    self.header_bar(frame);
                }
                // A grouped scroll's frame is the dirty rows only. Drawing them inside every
                // clip repeated each header and each new row once per clip.
                if !frame.grouped {
                    self.rows(frame);
                }
                unsafe { self.target.PopAxisAlignedClip() };
            }
            if frame.grouped {
                self.rows(frame);
            }
        }
        if let Some(band) = frame.band {
            self.draw_band(frame, band);
        }
        let ok = match unsafe { self.target.EndDraw(None, None) } {
            Err(err) if err.code() == D2DERR_RECREATE_TARGET => false,
            _ => true,
        };
        if full && ok {
            let marked = frame.rows.iter().filter(|row| row.marked).count() as u64;
            super::stars::note_full(marked);
        }
        self.presented = ok;
        if !ok {
            self.blit_ok = false;
            self.pending_shift = None;
        }
        ok
    }

    fn draw_shift(&self, shift: &PendingShift) {
        let Some(bitmap) = self.shift_bitmap.as_ref() else { return };
        let dest = d2rect(0.0, shift.dst_y, shift.width, shift.dst_y + shift.height);
        let src = d2rect(0.0, 0.0, shift.width, shift.height);
        unsafe {
            let _ = self.target.DrawBitmap(bitmap, Some(&dest), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&src));
        }
    }

    /// Details selection and hover. Light: keyboard focus plus an active frame
    /// is the blue fill and 1 px border; otherwise the grey fill with no border.
    /// A run of selected rows is one block, so the shared edge has no stroke.
    /// Dark is always the focused fill plus the left accent strip.
    fn row_back(&self, frame: &Frame, look: RowLook, focus_live: bool, join_above: bool, join_below: bool, top: i32) {
        // Light: 14 DIP of background, then the plate. Dark: the accent strip is x=0.
        // The icon and the labels are drawn later, at their existing x.
        let inset = detail_margin_px(self.colors.bar_focus.is_some(), frame.dpi);
        let row = detail_row_fill(frame.client_w, top, frame.row_h, inset);
        debug_assert_eq!(row.radius, 0);
        let rect = d2rect(row.left as f32, row.top as f32, row.right as f32, row.bottom as f32);
        if rect.bottom <= rect.top || rect.right <= rect.left {
            return;
        }
        if !row_selected(look) {
            self.fill_sharp(rect, look);
            return;
        }
        self.selection_plate(rect, look, focus_live, join_above, join_below, true, frame.dpi);
    }

    fn name_brush(&self, row: &RowPaint) -> ID2D1SolidColorBrush {
        if name_uses_sub(row.cut, row.hidden) { self.sub.clone() } else { self.text.clone() }
    }

    fn look_brush(&self, look: RowLook) -> Option<&ID2D1SolidColorBrush> {
        match look {
            RowLook::Normal => None,
            RowLook::Hover => Some(&self.hover),
            RowLook::SelectedFocus => Some(&self.sel_focus),
            RowLook::SelectedFocusHover => Some(&self.sel_focus_hover),
            RowLook::SelectedIdle => Some(&self.sel_idle),
            RowLook::SelectedIdleHover => Some(&self.sel_idle_hover),
        }
    }

    fn bar_brush(&self, look: RowLook) -> Option<&ID2D1SolidColorBrush> {
        match look {
            RowLook::SelectedFocus | RowLook::SelectedFocusHover if self.colors.bar_focus.is_some() => Some(&self.bar_focus),
            RowLook::SelectedIdle | RowLook::SelectedIdleHover if self.colors.bar_idle.is_some() => Some(&self.bar_idle),
            _ => None,
        }
    }

    /// 3 DIP accent strip on the left of a dark selection. Light rows have none.
    fn paint_bar(&self, look: RowLook, left: f32, top: f32, right: f32, bottom: f32, dpi: i32) {
        let Some(brush) = self.bar_brush(look) else { return };
        let width = px(dpi, LIST_SEL_BAR_DIP).max(1) as f32;
        let bar = d2rect(left, top, (left + width).min(right), bottom);
        if bar.right > bar.left && bar.bottom > bar.top {
            fill(&self.target, &bar, brush);
        }
    }

    fn border_brush(&self, focus_live: bool) -> Option<&ID2D1SolidColorBrush> {
        if focus_live {
            self.colors.sel_border.is_some().then_some(&self.sel_border)
        } else {
            self.colors.sel_idle_border.is_some().then_some(&self.sel_idle_border)
        }
    }

    /// Hover and other non-selected fills. No border, and not the accent.
    fn fill_sharp(&self, rect: D2D_RECT_F, look: RowLook) {
        let Some(brush) = self.look_brush(look) else { return };
        // A soft edge blends into the next row. The retained target then
        // presents that pale line after the pointer has moved on.
        unsafe {
            let previous = self.target.GetAntialiasMode();
            self.target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            fill(&self.target, &rect, brush);
            self.target.SetAntialiasMode(previous);
        }
    }

    /// Selected fill, the light 1 px border when this state has one, and the dark accent strip.
    ///
    /// Light corners are about 2 px. A details run extends the rounded rect
    /// past a joined edge and clips back to the row, so the shared edge is
    /// flush and only the outer corners stay rounded.
    fn selection_plate(&self, rect: D2D_RECT_F, look: RowLook, focus_live: bool, join_above: bool, join_below: bool, draw_bar: bool, dpi: i32) {
        let Some(brush) = self.look_brush(look) else { return };
        if rect.bottom <= rect.top || rect.right <= rect.left {
            return;
        }
        let radius = self.selection_radius(dpi, &rect);
        unsafe {
            let previous = self.target.GetAntialiasMode();
            self.target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            if radius < 1.0 {
                fill(&self.target, &rect, brush);
                if let Some(border) = self.border_brush(focus_live) {
                    self.stroke_box(&rect, border);
                }
            } else {
                // One pixel past the curve, so the clip holds only the straight run.
                let grow = radius + 1.0;
                let draw = d2rect(
                    rect.left,
                    if join_above { rect.top - grow } else { rect.top },
                    rect.right,
                    if join_below { rect.bottom + grow } else { rect.bottom },
                );
                let rr = D2D1_ROUNDED_RECT { rect: draw, radiusX: radius, radiusY: radius };
                self.target.PushAxisAlignedClip(&rect, D2D1_ANTIALIAS_MODE_ALIASED);
                self.target.FillRoundedRectangle(&rr, brush);
                if let Some(border) = self.border_brush(focus_live) {
                    let inset = D2D1_ROUNDED_RECT {
                        rect: d2rect(draw.left + 0.5, draw.top + 0.5, draw.right - 0.5, draw.bottom - 0.5),
                        radiusX: (radius - 0.5).max(0.0),
                        radiusY: (radius - 0.5).max(0.0),
                    };
                    if inset.rect.right > inset.rect.left && inset.rect.bottom > inset.rect.top {
                        let _ = self.target.DrawRoundedRectangle(&inset, border, 1.0, None);
                    }
                }
                self.target.PopAxisAlignedClip();
            }
            self.target.SetAntialiasMode(previous);
        }
        if draw_bar {
            self.paint_bar(look, rect.left, rect.top, rect.right, rect.bottom, dpi);
        }
    }

    /// Light selection radius. Dark has no border, so its fill stays square.
    fn selection_radius(&self, dpi: i32, rect: &D2D_RECT_F) -> f32 {
        if self.colors.sel_border.is_none() && self.colors.sel_idle_border.is_none() {
            return 0.0;
        }
        let want = px(dpi, LIST_SEL_RADIUS_DIP).max(1) as f32;
        let h = rect.bottom - rect.top;
        let w = rect.right - rect.left;
        want.min(h / 2.0).min(w / 2.0).max(0.0)
    }

    /// 1 px box, used when the selection is too small to round.
    fn stroke_box(&self, rect: &D2D_RECT_F, brush: &ID2D1SolidColorBrush) {
        let (l, t, r, b) = (rect.left, rect.top, rect.right, rect.bottom);
        if r - l < 1.0 || b - t < 1.0 {
            return;
        }
        fill(&self.target, &d2rect(l, t, r, (t + 1.0).min(b)), brush);
        fill(&self.target, &d2rect(l, (b - 1.0).max(t), r, b), brush);
        fill(&self.target, &d2rect(l, t, (l + 1.0).min(r), b), brush);
        fill(&self.target, &d2rect((r - 1.0).max(l), t, r, b), brush);
    }

    fn draw_band(&self, frame: &Frame, band: PxRect) {
        let rr = D2D1_ROUNDED_RECT {
            rect: d2rect(band.left as f32, band.top as f32, band.right as f32, band.bottom as f32),
            radiusX: frame.radius as f32,
            radiusY: frame.radius as f32,
        };
        if rr.rect.right <= rr.rect.left || rr.rect.bottom <= rr.rect.top {
            return;
        }
        unsafe {
            let previous = self.target.GetAntialiasMode();
            self.target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            self.sel_focus.SetOpacity(0.35);
            self.target.FillRoundedRectangle(&rr, &self.sel_focus);
            self.sel_focus.SetOpacity(1.0);
            let _ = self.target.DrawRoundedRectangle(&rr, &self.accent, 1.0, None);
            self.target.SetAntialiasMode(previous);
        }
    }

    fn header_bar(&mut self, frame: &Frame) {
        let text_brush = self.header_text.clone();
        let mark = self.sort_mark.clone();
        let rule = self.header_rule.clone();
        let width = shown_width(&frame.widths, &frame.shown).max(frame.client_w.saturating_add(frame.scroll_x)).max(1) as f32;
        let header = d2rect(-frame.scroll_x as f32, 0.0, -frame.scroll_x as f32 + width, frame.header_h as f32);
        fill(&self.target, &header, &self.header);
        let stroke = sort_chevron_stroke(frame.dpi);
        for (display, column) in frame.shown.iter().copied().enumerate() {
            let slot = col_index(column);
            let left = shown_left(&frame.widths, &frame.shown, display) - frame.scroll_x;
            let col_w = frame.widths[slot];
            let right = left + col_w;
            let label = header_label_rect(left, col_w, frame.header_h, frame.dpi, column == Column::Name);
            let rect = d2rect(label.left as f32, label.top as f32, label.right as f32, label.bottom as f32);
            self.draw_cached(&frame.headers[slot], role_for(column, true), rect, &text_brush);
            if col_w > 1 {
                let x = right as f32 - 1.0;
                line(&self.target, x, 0.0, x, frame.header_h as f32, &rule);
            }
            if frame.sort.column == column {
                let [a, b, c] = sort_chevron(left, col_w, frame.sort.direction == Direction::Ascending, frame.dpi);
                self.stroke_chevron(a, b, c, stroke, &mark);
            }
        }
    }

    /// 1 px sort chevron. `b` is the point. The other two are the feet.
    fn stroke_chevron(&self, a: (f32, f32), b: (f32, f32), c: (f32, f32), stroke: f32, brush: &ID2D1SolidColorBrush) {
        unsafe {
            let previous = self.target.GetAntialiasMode();
            self.target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let a = std::mem::transmute::<[f32; 2], _>([a.0, a.1]);
            let b = std::mem::transmute::<[f32; 2], _>([b.0, b.1]);
            let c = std::mem::transmute::<[f32; 2], _>([c.0, c.1]);
            let _ = self.target.DrawLine(a, b, brush, stroke, None::<&ID2D1StrokeStyle>);
            let _ = self.target.DrawLine(b, c, brush, stroke, None::<&ID2D1StrokeStyle>);
            self.target.SetAntialiasMode(previous);
        }
    }

    /// Drop device bitmaps after a mode change. The pixel cache keeps the bytes.
    pub(crate) fn drop_shell(&mut self) {
        self.shell.clear();
        self.stocks.clear();
        self.thumbs.clear();
    }

    fn rows(&mut self, frame: &Frame) {
        self.group_chrome(frame);
        if frame.icon_view {
            self.icon_cells(frame);
            return;
        }
        for row in &frame.rows {
            let top = row.detail_y.unwrap_or(frame.header_h + (row.slot as i32 - frame.view_top as i32) * frame.row_h);
            self.row_back(frame, row.look, row.focus_live, row.join_above, row.join_below, top);
            self.cell(frame, top, Column::Name, row);
            self.cell_str(frame, top, Column::DateModified, &row.date, row);
            self.cell_str(frame, top, Column::Type, &row.kind, row);
            self.cell_str(frame, top, Column::Size, &row.size, row);
        }
    }

    fn cell(&mut self, frame: &Frame, top: i32, column: Column, row: &RowPaint) {
        let Some(display) = frame.shown.iter().position(|item| *item == column) else { return };
        let i = col_index(column);
        let left = shown_left(&frame.widths, &frame.shown, display) - frame.scroll_x;
        let mut text_left = left + frame.pad_x;
        if column == Column::Name {
            let px = frame.icon.max(1) as u32;
            let shell = if row.icon_ready { self.shell_bitmap(row.icon_index, row.icon_overlay, px) } else { None };
            let icon = shell.or_else(|| if row.dir { self.folder.clone() } else { self.file.clone() });
            // Whole pixels, as in Explorer: a half-pixel y blurs the 16 px bitmap.
            let icon_y = super::layout::row_icon_top(top, frame.row_h, frame.icon) as f32;
            let icon_x = text_left + super::layout::name_icon_indent(frame.pad_x);
            if let Some(bitmap) = icon {
                let dest = d2rect(icon_x as f32, icon_y, (icon_x + frame.icon) as f32, icon_y + frame.icon as f32);
                let opacity = super::icons::icon_opacity(row.hidden, row.cut);
                unsafe { let _ = self.target.DrawBitmap(&bitmap, Some(&dest), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None); }
            }
            if row.marked {
                self.draw_mark(frame, icon_x as f32, icon_y, frame.icon);
            }
            text_left += frame.icon + frame.icon_gap;
        }
        let right = left + frame.widths[i] - frame.pad_x;
        let rect = d2rect(text_left as f32, top as f32, right as f32, (top + frame.row_h) as f32);
        let brush = self.name_brush(row);
        let text = String::from_utf16_lossy(&row.name);
        self.draw_cached(&text, role_for(column, false), rect, &brush);
    }

    /// Device bitmap for one shell icon. Recreated after device loss because the renderer is new.
    fn shell_bitmap(&mut self, index: i32, overlay: u8, px: u32) -> Option<ID2D1Bitmap> {
        if index < 0 || px == 0 {
            return None;
        }
        let key = (index, overlay, px);
        if self.shell.contains_key(&key) {
            if super::icons::touch_pixels(index, overlay, px) {
                return self.shell.get(&key).cloned();
            }
            self.shell.remove(&key);
            return None;
        }
        let pixels = super::icons::copy_pixels(index, overlay, px)?;
        let bitmap = bitmap_from_bgra(&self.target, &pixels, px)?;
        self.shell.insert(key, bitmap.clone());
        Some(bitmap)
    }

    fn cell_str(&mut self, frame: &Frame, top: i32, column: Column, text: &str, row: &RowPaint) {
        let Some(display) = frame.shown.iter().position(|item| *item == column) else { return };
        let i = col_index(column);
        let origin = shown_left(&frame.widths, &frame.shown, display) - frame.scroll_x;
        let (left, right) = super::layout::meta_text_span(origin, frame.widths[i], frame.dpi);
        let rect = d2rect(left as f32, top as f32, right as f32, (top + frame.row_h) as f32);
        let dark = self.colors.bg == crate::LIST_BG_DARK;
        let ink = super::layout::column_text_color(dark, row.look, row.cut);
        let brush = if ink == self.colors.text { self.text.clone() } else { self.column.clone() };
        self.draw_cached(text, role_for(column, false), rect, &brush);
    }

    /// Explorer draws the empty line in a short band under the header, centred
    /// across the list. Not the vertical middle of the whole body.
    fn centered(&mut self, text: &str, frame: &Frame) {
        let (top, band) = empty_text_band(frame.dpi, frame.header_h);
        let rect = d2rect(0.0, top as f32, self.w as f32, (top + band) as f32);
        let brush = self.sub.clone();
        self.draw_cached(text, TextRole::Body, rect, &brush);
    }

    fn draw_cached(&mut self, text: &str, role: TextRole, rect: D2D_RECT_F, brush: &ID2D1SolidColorBrush) {
        if text.is_empty() || rect.right <= rect.left || rect.bottom <= rect.top {
            return;
        }
        let max_w = (rect.right - rect.left).round().max(1.0) as i32;
        let max_h = (rect.bottom - rect.top).max(1.0);
        if let Some(layout) = self.cache.peek(text, role as u8, max_w).cloned() {
            self.draw_layout(&layout, rect.left, rect.top, brush);
            return;
        }
        let format = self.role_format(role).clone();
        let units: Vec<u16> = text.encode_utf16().collect();
        let Ok(layout) = gdi_layout(&units, &format, max_w as f32, max_h) else {
            draw_units(&self.target, &units, &format, &rect, brush);
            return;
        };
        super::counters::note_text_layout();
        let width = layout_width(&layout);
        self.draw_layout(&layout, rect.left, rect.top, brush);
        self.cache.insert(text, role as u8, max_w, layout, width);
    }

    fn draw_layout(&self, layout: &IDWriteTextLayout, x: f32, y: f32, brush: &ID2D1SolidColorBrush) {
        // `Vector2` lives in a crate this package does not name. It is two f32 fields.
        let origin = unsafe { std::mem::transmute::<[f32; 2], _>([x, y]) };
        unsafe {
            self.target.DrawTextLayout(origin, layout, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    fn group_chrome(&mut self, frame: &Frame) {
        let scale = frame.dpi.max(96) as f32 / 96.0;
        for header in &frame.group_headers {
            if header.h <= 0 || header.y >= self.h as i32 {
                continue;
            }
            let bottom = header.y.saturating_add(header.h);
            if header.hot || header.focused {
                let fill = if header.focused { &self.sel_focus } else { &self.header_hover };
                let rr = D2D1_ROUNDED_RECT {
                    rect: d2rect(1.0, header.y as f32 + 1.0, frame.client_w.max(1) as f32 - 1.0, bottom as f32 - 1.0),
                    radiusX: frame.radius as f32,
                    radiusY: frame.radius as f32,
                };
                if rr.rect.bottom > rr.rect.top && rr.rect.right > rr.rect.left {
                    unsafe { self.target.FillRoundedRectangle(&rr, fill) };
                }
            }
            // Explorer: in the tall icon-view header the label and its rule sit 17 DIP below the top.
            // A details header, including the 32 DIP grouped one, centres them.
            let tall_icon = header.h as f32 >= 30.0 * scale && !frame.details_groups;
            let mid_y = if tall_icon { header.y as f32 + 17.0 * scale } else { header.y as f32 + header.h as f32 * 0.5 };
            // The dark Explorer list shows the label alone, with no chevron and no rule.
            let dark = self.colors.bg == crate::LIST_BG_DARK;
            let mark = 10.0 * scale;
            let left = frame.pad_x as f32 / 2.0;
            let brush = self.sub.clone();
            if !dark {
                self.chevron(left, mid_y, mark, (1.6 * scale).max(1.25), header.collapsed, &brush);
            }
            let text_left = if dark { left + 1.0 * scale } else { left + mark + (6.0 * scale).max(4.0) };
            let right_edge = (frame.client_w as f32 - 8.0 * scale).max(text_left + 1.0);
            let half = 12.0 * scale;
            let rect = d2rect(text_left, mid_y - half, right_edge, mid_y + half);
            let text = self.group_text.clone();
            self.draw_cached(&header.text, TextRole::Group, rect, &text);
            let max_w = (rect.right - rect.left).round().max(1.0) as i32;
            let text_w = self.cache.width_of(&header.text, TextRole::Group as u8, max_w).unwrap_or(0);
            let line_x = text_left + text_w as f32 + 8.0 * scale;
            if !dark && line_x < right_edge {
                let y1 = mid_y.floor() + 0.5;
                line(&self.target, line_x, y1, right_edge, y1, &self.group_line);
            }
        }
    }

    /// Explorer chevron. `y` is the vertical centre of the header text. Down when open, right when collapsed.
    fn chevron(&self, x: f32, y: f32, size: f32, stroke: f32, collapsed: bool, brush: &ID2D1SolidColorBrush) {
        let (a, b, c) = if collapsed {
            ([x + size * 0.28, y - size * 0.38], [x + size * 0.72, y], [x + size * 0.28, y + size * 0.38])
        } else {
            ([x, y - size * 0.22], [x + size * 0.5, y + size * 0.22], [x + size, y - size * 0.22])
        };
        // DrawLine takes the numerics vector. This crate does not name that type; it is two f32 fields.
        unsafe {
            let previous = self.target.GetAntialiasMode();
            self.target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let a = std::mem::transmute::<[f32; 2], _>(a);
            let b = std::mem::transmute::<[f32; 2], _>(b);
            let c = std::mem::transmute::<[f32; 2], _>(c);
            let _ = self.target.DrawLine(a, b, brush, stroke, None::<&ID2D1StrokeStyle>);
            let _ = self.target.DrawLine(b, c, brush, stroke, None::<&ID2D1StrokeStyle>);
            self.target.SetAntialiasMode(previous);
        }
    }

    fn icon_cells(&mut self, frame: &Frame) {
        let columns = frame.columns.max(1);
        for row in &frame.rows {
            let h = if row.cell_h > 0 { row.cell_h } else { frame.row_h };
            let (x, y) = if row.placed {
                (row.origin_x, row.origin_y)
            } else {
                let col = row.slot % columns;
                let grid_row = row.slot / columns;
                let top_row = frame.view_top / columns;
                if grid_row < top_row {
                    continue;
                }
                (frame.origin_x + col as i32 * frame.cell_w, frame.origin_y + (grid_row - top_row) as i32 * frame.row_h)
            };
            if y >= self.h as i32 || y.saturating_add(h) <= 0 {
                continue;
            }
            let back_h = if frame.shell_icon >= 48 { super::grid::cell_box_h(h) } else { h };
            self.cell_back(frame, row.look, row.focus_live, x, y, back_h);
            let lines = if row.lines > 0 { row.lines } else { frame.label_lines };
            if lines <= 1 && frame.label_lines <= 1 {
                self.tile_cell(frame, row, x, y, h);
            } else {
                self.grid_cell(frame, row, x, y, h, lines);
            }
        }
    }

    fn cell_back(&self, frame: &Frame, look: RowLook, focus_live: bool, x: i32, y: i32, h: i32) {
        // Explorer's icon selection is the content box, left-aligned in the pitch.
        // Light live: fill plus a 1 px border, corners ~2 px. Light idle: grey
        // fill, no border. Dark: fill plus a 3 px accent strip, focused or not.
        let w = frame.content_w.max(1).min(frame.cell_w);
        let rect = d2rect(x as f32, y as f32, (x + w) as f32, (y + h) as f32);
        if rect.bottom <= rect.top || rect.right <= rect.left {
            return;
        }
        if !row_selected(look) {
            self.fill_sharp(rect, look);
            return;
        }
        self.selection_plate(rect, look, focus_live, false, false, true, frame.dpi);
    }

    fn tile_cell(&mut self, frame: &Frame, row: &RowPaint, x: i32, y: i32, h: i32) {
        let icon = frame.icon.max(1);
        // Small icons: 16 px glyph, label on the right, one line. Not the details pad.
        let pad = px(frame.dpi, 4);
        let gap = px(frame.dpi, 2);
        let left = x + pad;
        // Whole pixels: a half-pixel y blurs the 16 px bitmap, which Explorer draws crisp.
        self.draw_glyph(frame, row, left as f32, super::layout::row_icon_top(y, h, icon) as f32, icon);
        let text_left = left + icon + gap;
        let text_right = x + frame.content_w.max(1).min(frame.cell_w) - pad;
        let rect = d2rect(text_left as f32, y as f32, text_right as f32, (y + h) as f32);
        let brush = self.name_brush(row);
        let text = String::from_utf16_lossy(&row.name);
        self.draw_cached(&text, TextRole::Tile, rect, &brush);
    }

    fn grid_cell(&mut self, frame: &Frame, row: &RowPaint, x: i32, y: i32, h: i32, lines: u8) {
        let icon = frame.icon.max(1);
        let content = frame.content_w.max(1).min(frame.cell_w);
        let (pad, gap) = super::grid::icon_pad_gap_px(frame.shell_icon, frame.dpi);
        let (glyph_x, glyph_y) = super::grid::icon_box_origin(x, y, content, pad, icon);
        self.draw_glyph(frame, row, glyph_x as f32, glyph_y as f32, icon);
        let text_top = super::grid::label_top(y, pad, icon, gap) as f32;
        let text_bottom = (y + h) as f32;
        // Explorer's label wraps narrower than its selection box, by the slack `name_lines` assumes.
        let inset = super::grid::label_inset_px(frame.shell_icon, frame.dpi).min((content - 1) / 2);
        let rect = d2rect((x + inset) as f32, text_top, (x + content - inset) as f32, text_bottom);
        let brush = self.name_brush(row);
        let text = String::from_utf16_lossy(&row.name);
        if lines <= 1 {
            if self.draw_ascii_label(&text, rect, &brush) {
                return;
            }
            self.draw_cached(&text, TextRole::Center, rect, &brush);
            return;
        }
        if self.draw_ascii_label(&text, rect, &brush) {
            return;
        }
        // A wrapping layout is several times a single line. Names that fit stay on the fast path.
        let em = super::layout::explorer_font_px(frame.dpi);
        let estimate = text.chars().count() as i32 * em;
        let role = if estimate > (rect.right - rect.left) as i32 { TextRole::Label } else { TextRole::Center };
        self.draw_cached(&text, role, rect, &brush);
    }

    /// Draw an ASCII icon name from cached advances. `false` means the name needs a text layout.
    fn draw_ascii_label(&mut self, text: &str, rect: D2D_RECT_F, brush: &ID2D1SolidColorBrush) -> bool {
        if text.is_empty() || text.len() > 64 || !text.is_ascii() {
            return false;
        }
        let font_px = super::layout::explorer_font_px(self.dpi) as f32;
        let stale = self.ascii.as_ref().is_none_or(|run| run.version != self.font_version || (run.font_px - font_px).abs() > 0.1);
        if stale {
            self.ascii = ascii_run(&self.tile, self.font_version, font_px);
        }
        let Some(run) = self.ascii.as_ref() else { return false };
        let max_w = rect.right - rect.left;
        let mut indices = [0u16; 64];
        let mut advances = [0f32; 64];
        let mut width = 0f32;
        for (i, byte) in text.bytes().enumerate() {
            let advance = run.advances[byte as usize];
            if advance <= 0.0 {
                return false;
            }
            indices[i] = run.glyphs[byte as usize];
            advances[i] = advance;
            width += advance;
        }
        if width + 2.0 >= max_w {
            return false;
        }
        let left = rect.left + (max_w - width).max(0.0) / 2.0;
        let origin = unsafe { std::mem::transmute::<[f32; 2], _>([left, rect.top + run.ascent]) };
        let mut glyph_run = DWRITE_GLYPH_RUN {
            fontFace: core::mem::ManuallyDrop::new(Some(run.face.clone())),
            fontEmSize: run.font_px,
            glyphCount: text.len() as u32,
            glyphIndices: indices.as_ptr(),
            glyphAdvances: advances.as_ptr(),
            glyphOffsets: std::ptr::null(),
            isSideways: false.into(),
            bidiLevel: 0,
        };
        unsafe {
            let _ = self.target.DrawGlyphRun(origin, &glyph_run, brush, DWRITE_MEASURING_MODE_GDI_CLASSIC);
            let _face = core::mem::ManuallyDrop::into_inner(std::mem::replace(&mut glyph_run.fontFace, core::mem::ManuallyDrop::new(None)));
        }
        true
    }

    fn draw_glyph(&mut self, frame: &Frame, row: &RowPaint, x: f32, y: f32, icon: i32) {
        let px = icon.max(1) as u32;
        // The plate is decided after the thumbnail lookup. A photo that has
        // pixels is not a file-icon tile. A folder never is. A selected file
        // tile sits straight on the selection fill, as Explorer draws it.
        let thumb = if row.thumb_w > 0 && row.thumb_h > 0 { self.thumb_bitmap(frame, row, px) } else { None };
        let file_tile = frame.shell_icon == 96 && super::grid::large_tile_has_frame(row.dir, thumb.is_some());
        // Unknown or not-yet-ready icons keep the plate, as today. A large
        // glyph scaled to fill the 96 px box gets none.
        let small_glyph = if row.icon_ready && thumb.is_none() {
            super::icons::glyph_is_small(row.icon_index, row.icon_overlay, px).unwrap_or(true)
        } else {
            true
        };
        // Light Explorer puts a white tile behind a centred document glyph.
        // Dark Explorer does not: the icon sits on the list background.
        // Medium (48), small (16), and details never ask for the tile.
        let dark = self.colors.bg == crate::LIST_BG_DARK;
        let plated = super::grid::draw_plate(frame.shell_icon, row.dir, thumb.is_some(), row.look, small_glyph, dark);
        if plated {
            let rect = d2rect(x, y, x + icon as f32, y + icon as f32);
            fill(&self.target, &rect, &self.plate);
            hairline(&self.target, rect, &self.plate_edge);
        } else if file_tile && small_glyph && super::layout::row_selected(row.look) && !dark {
            // Explorer keeps the plate's 1 px edge on a selected tile but drops the white fill.
            let rect = d2rect(x, y, x + icon as f32, y + icon as f32);
            hairline(&self.target, rect, &self.plate_edge_sel);
        }
        let mut drew = false;
        if let Some(bitmap) = thumb {
            let place = super::thumbs::aspect_fit(row.thumb_w, row.thumb_h, px);
            let left = x + place.x as f32;
            let top = y + place.y as f32;
            let dest = d2rect(left, top, left + place.w as f32, top + place.h as f32);
            let opacity = super::icons::icon_opacity(row.hidden, row.cut);
            unsafe { let _ = self.target.DrawBitmap(&bitmap, Some(&dest), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None); }
            // Medium photos keep the line around the fitted bitmap. A large
            // thumbnail has no tile and no extra stroke.
            if !file_tile && frame.shell_icon != 96 && !row.dir {
                hairline(&self.target, dest, &self.line);
            }
            drew = true;
        }
        if !drew {
            let shell = if row.icon_ready { self.shell_bitmap(row.icon_index, row.icon_overlay, px) } else { None };
            let bitmap = shell.or_else(|| self.placeholder(row.dir, px));
            if let Some(bitmap) = bitmap {
                let dest = d2rect(x, y, x + icon as f32, y + icon as f32);
                let opacity = super::icons::icon_opacity(row.hidden, row.cut);
                unsafe { let _ = self.target.DrawBitmap(&bitmap, Some(&dest), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None); }
            }
        }
        // The star sits on the icon box, the same centre the overlay uses, including over a fitted photo.
        if row.marked {
            self.draw_mark(frame, x, y, icon);
        }
    }

    /// The overlay's star, blitted with its top-left at `(star - pad)`.
    fn draw_mark(&mut self, frame: &Frame, icon_x: f32, icon_y: f32, icon: i32) {
        let star = super::stars::star_on_icon(icon_x, icon_y, icon, frame.shell_mode, frame.shell_icon, frame.dpi.max(96) as u32);
        if star.w < 2 || star.h < 2 {
            return;
        }
        let Some((bitmap, pad, bw, bh)) = self.star_sprite(star.w, star.h) else { return };
        let left = (star.x - pad) as f32;
        let top = (star.y - pad) as f32;
        let dest = d2rect(left, top, left + bw as f32, top + bh as f32);
        unsafe {
            let _ = self.target.DrawBitmap(&bitmap, Some(&dest), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
        }
    }

    fn star_sprite(&mut self, w: i32, h: i32) -> Option<(ID2D1Bitmap, i32, u32, u32)> {
        if w < 2 || h < 2 {
            return None;
        }
        if !self.stars.contains_key(&(w, h)) {
            let bitmap = crate::pane::marks_overlay::render_star_bgra(&crate::pane::marks_overlay::MAGURO_STAR, w as u32, h as u32);
            let gpu = bitmap_from_bgra_wh(&self.target, &bitmap.bgra, bitmap.width, bitmap.height)?;
            self.stars.insert((w, h), StarGpu { bitmap: gpu, pad: bitmap.pad as i32, w: bitmap.width, h: bitmap.height });
        }
        let gpu = self.stars.get(&(w, h))?;
        Some((gpu.bitmap.clone(), gpu.pad, gpu.w, gpu.h))
    }

    /// Device bitmap for one fitted thumbnail. Recreated after the pixel cache drops it.
    fn thumb_bitmap(&mut self, frame: &Frame, row: &RowPaint, px: u32) -> Option<ID2D1Bitmap> {
        let name = String::from_utf16_lossy(&row.name);
        let key = super::thumbs::cache_key(&frame.folder, &name, row.file_size, row.written, px);
        if let Some(bitmap) = self.thumbs.get(&key) {
            if super::thumbs::touch(&frame.folder, &name, row.file_size, row.written, px) {
                return Some(bitmap.clone());
            }
            self.thumbs.remove(&key);
            return None;
        }
        let pic = super::thumbs::copy(&frame.folder, &name, row.file_size, row.written, px)?;
        if pic.w == 0 || pic.h == 0 {
            return None;
        }
        let bitmap = bitmap_from_bgra_wh(&self.target, &pic.pixels, pic.w, pic.h)?;
        if self.thumbs.len() >= super::thumbs::ITEM_CAP {
            self.thumbs.clear();
        }
        self.thumbs.insert(key, bitmap.clone());
        Some(bitmap)
    }

    /// Generic shell folder or document at `px`, until the real icon arrives.
    fn placeholder(&mut self, dir: bool, px: u32) -> Option<ID2D1Bitmap> {
        let key = (u8::from(dir), px);
        if let Some(bitmap) = self.stocks.get(&key) {
            return Some(bitmap.clone());
        }
        let id = if dir { SIID_FOLDER } else { SIID_DOCNOASSOC };
        let bitmap = if px <= 16 { stock_bitmap(&self.target, id, px) } else { stock_centered(&self.target, id, px) }?;
        self.stocks.insert(key, bitmap.clone());
        Some(bitmap)
    }

    fn role_format(&self, role: TextRole) -> &IDWriteTextFormat {
        match role {
            TextRole::Body => &self.body,
            TextRole::Name => &self.name,
            TextRole::Meta => &self.meta,
            TextRole::Head => &self.head,
            TextRole::SizeMeta => &self.size_meta,
            TextRole::ColHead => &self.col_head,
            TextRole::Group => &self.group,
            TextRole::Tile => &self.tile,
            TextRole::Label => &self.label,
            TextRole::Center => &self.center,
        }
    }
}

fn role_of_column(column: usize, header: bool) -> TextRole {
    let size = column == super::layout::col_index(Column::Size);
    let name = column == super::layout::col_index(Column::Name);
    if header {
        TextRole::ColHead
    } else if size {
        TextRole::SizeMeta
    } else if name {
        TextRole::Name
    } else {
        TextRole::Meta
    }
}

fn role_for(column: Column, header: bool) -> TextRole {
    if header {
        TextRole::ColHead
    } else if column == Column::Size {
        TextRole::SizeMeta
    } else if column == Column::Name {
        TextRole::Name
    } else {
        TextRole::Meta
    }
}

fn ascii_run(format: &IDWriteTextFormat, version: u64, font_px: f32) -> Option<AsciiRun> {
    if font_px <= 0.0 {
        return None;
    }
    unsafe {
        let mut name = [0u16; 128];
        format.GetFontFamilyName(&mut name).ok()?;
        let collection = format.GetFontCollection().ok()?;
        let mut index = 0u32;
        let mut exists = windows::core::BOOL(0);
        collection.FindFamilyName(windows::core::PCWSTR(name.as_ptr()), &mut index, &mut exists).ok()?;
        if !exists.as_bool() {
            return None;
        }
        let family = collection.GetFontFamily(index).ok()?;
        let font = family.GetFirstMatchingFont(format.GetFontWeight(), format.GetFontStretch(), format.GetFontStyle()).ok()?;
        let face = font.CreateFontFace().ok()?;
        let mut metrics = DWRITE_FONT_METRICS::default();
        face.GetMetrics(&mut metrics);
        if metrics.designUnitsPerEm == 0 {
            return None;
        }
        let mut points = [0u32; 128];
        for (i, point) in points.iter_mut().enumerate() {
            *point = i as u32;
        }
        let mut glyphs = [0u16; 128];
        face.GetGlyphIndices(points.as_ptr(), 128, glyphs.as_mut_ptr()).ok()?;
        let mut designed = [DWRITE_GLYPH_METRICS::default(); 128];
        face.GetGdiCompatibleGlyphMetrics(font_px, 1.0, None, false, glyphs.as_ptr(), 128, designed.as_mut_ptr(), false).ok()?;
        let scale = font_px / metrics.designUnitsPerEm as f32;
        let mut advances = [0f32; 128];
        for (i, metric) in designed.iter().enumerate() {
            // GDI-compatible metrics are already in design units at `font_px`.
            advances[i] = metric.advanceWidth as f32 * scale;
        }
        Some(AsciiRun { face, glyphs, advances, ascent: metrics.ascent as f32 * scale, font_px, version })
    }
}

fn layout_width(layout: &IDWriteTextLayout) -> i32 {
    let mut metrics = DWRITE_TEXT_METRICS::default();
    if unsafe { layout.GetMetrics(&mut metrics) }.is_err() {
        return 0;
    }
    metrics.widthIncludingTrailingWhitespace.ceil().max(0.0) as i32
}

fn solid(target: &ID2D1HwndRenderTarget, rgb: u32) -> windows::core::Result<ID2D1SolidColorBrush> {
    unsafe { target.CreateSolidColorBrush(&color(rgb), None) }
}

fn d2rect(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F { left, top, right, bottom }
}

fn fill(target: &ID2D1HwndRenderTarget, rect: &D2D_RECT_F, brush: &ID2D1SolidColorBrush) {
    unsafe { target.FillRectangle(rect, brush) };
}

fn line(target: &ID2D1HwndRenderTarget, x0: f32, y0: f32, x1: f32, y1: f32, brush: &ID2D1SolidColorBrush) {
    let left = x0.min(x1);
    let right = x0.max(x1).max(left + 1.0);
    let top = y0.min(y1);
    let bottom = y0.max(y1).max(top + 1.0);
    fill(target, &d2rect(left, top, right, bottom), brush);
}

fn draw_units(target: &ID2D1HwndRenderTarget, units: &[u16], format: &IDWriteTextFormat, rect: &D2D_RECT_F, brush: &ID2D1SolidColorBrush) {
    if units.is_empty() || rect.right <= rect.left {
        return;
    }
    unsafe {
        target.DrawText(units, format, rect, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_GDI_CLASSIC);
    }
}

/// Small stock glyph centred in a larger box. The placeholder is not stretched up to the cell.
fn stock_centered(target: &ID2D1HwndRenderTarget, id: windows::Win32::UI::Shell::SHSTOCKICONID, px: u32) -> Option<ID2D1Bitmap> {
    let mut info = SHSTOCKICONINFO { cbSize: std::mem::size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
    if unsafe { SHGetStockIconInfo(id, SHGSI_ICON | SHGSI_SMALLICON, &mut info) }.is_err() {
        return None;
    }
    let icon = info.hIcon;
    let bitmap = icon_bitmap_at(target, icon, px, 16);
    if !icon.0.is_null() {
        unsafe { let _ = DestroyIcon(icon); }
    }
    bitmap
}

fn stock_bitmap(target: &ID2D1HwndRenderTarget, id: windows::Win32::UI::Shell::SHSTOCKICONID, px: u32) -> Option<ID2D1Bitmap> {
    let mut info = SHSTOCKICONINFO { cbSize: std::mem::size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
    if unsafe { SHGetStockIconInfo(id, SHGSI_ICON | SHGSI_SMALLICON, &mut info) }.is_err() {
        return None;
    }
    let icon = info.hIcon;
    let bitmap = icon_bitmap(target, icon, px);
    if !icon.0.is_null() {
        unsafe { let _ = DestroyIcon(icon); }
    }
    bitmap
}

fn icon_bitmap(target: &ID2D1HwndRenderTarget, icon: HICON, px: u32) -> Option<ID2D1Bitmap> {
    icon_bitmap_at(target, icon, px, px)
}

fn icon_bitmap_at(target: &ID2D1HwndRenderTarget, icon: HICON, box_px: u32, draw_px: u32) -> Option<ID2D1Bitmap> {
    if icon.0.is_null() || box_px == 0 || draw_px == 0 {
        return None;
    }
    let draw_px = draw_px.min(box_px);
    let origin = ((box_px - draw_px) / 2) as i32;
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: box_px as i32, biHeight: -(box_px as i32), biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return None;
        };
        let old = SelectObject(dc, dib.into());
        let _ = DrawIconEx(dc, origin, origin, icon, draw_px as i32, draw_px as i32, 0, None, DI_NORMAL);
        premultiply(bits as *mut u32, (box_px * box_px) as usize);
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: windows::Win32::Graphics::Direct2D::Common::D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let bitmap = target.CreateBitmap(D2D_SIZE_U { width: box_px, height: box_px }, Some(bits as *const _), box_px * 4, &props).ok();
        SelectObject(dc, old);
        let _ = DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ(dib.0));
        let _ = DeleteDC(dc);
        bitmap
    }
}

fn bitmap_from_bgra(target: &ID2D1HwndRenderTarget, pixels: &[u8], px: u32) -> Option<ID2D1Bitmap> {
    bitmap_from_bgra_wh(target, pixels, px, px)
}

fn bitmap_from_bgra_wh(target: &ID2D1HwndRenderTarget, pixels: &[u8], w: u32, h: u32) -> Option<ID2D1Bitmap> {
    if w == 0 || h == 0 || pixels.len() < (w as usize).saturating_mul(h as usize).saturating_mul(4) {
        return None;
    }
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    unsafe { target.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(pixels.as_ptr() as *const _), w * 4, &props).ok() }
}

/// One-pixel hairline around a photo. The colour is the list line token.
fn hairline(target: &ID2D1HwndRenderTarget, rect: D2D_RECT_F, brush: &ID2D1SolidColorBrush) {
    if rect.right - rect.left < 2.0 || rect.bottom - rect.top < 2.0 {
        return;
    }
    line(target, rect.left, rect.top, rect.right, rect.top, brush);
    line(target, rect.left, rect.bottom - 1.0, rect.right, rect.bottom - 1.0, brush);
    line(target, rect.left, rect.top, rect.left, rect.bottom, brush);
    line(target, rect.right - 1.0, rect.top, rect.right - 1.0, rect.bottom, brush);
}

fn premultiply(pixels: *mut u32, n: usize) {
    if pixels.is_null() || n == 0 {
        return;
    }
    let pixels = unsafe { std::slice::from_raw_parts_mut(pixels, n) };
    for pixel in pixels {
        let c = *pixel;
        let a = (c >> 24) & 0xff;
        if a == 0 {
            *pixel = 0;
            continue;
        }
        let scale = |ch: u32| (ch * a / 255) & 0xff;
        *pixel = (a << 24) | (scale((c >> 16) & 0xff) << 16) | (scale((c >> 8) & 0xff) << 8) | scale(c & 0xff);
    }
}

#[cfg(test)]
mod tests {
    use super::{aa_mode, name_uses_sub, TextSmooth, D2D1_TEXT_ANTIALIAS_MODE_ALIASED, D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE};

    #[test]
    fn antialias_mode_follows_the_system_smoothing_only() {
        assert_eq!(aa_mode(TextSmooth::Off), D2D1_TEXT_ANTIALIAS_MODE_ALIASED);
        assert_eq!(aa_mode(TextSmooth::Gray), D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        assert_eq!(aa_mode(TextSmooth::ClearType), D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
    }

    #[test]
    fn cut_and_hidden_names_stay_on_the_text_brush() {
        assert!(!name_uses_sub(false, false));
        assert!(!name_uses_sub(true, false), "a cut name is not grey");
        assert!(!name_uses_sub(false, true), "a hidden name stays ordinary");
        assert!(!name_uses_sub(true, true), "hidden and cut do not grey the name");
    }
}
