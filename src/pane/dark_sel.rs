//! Dark-theme selection for a folder pane's Explorer list.
//!
//! The hosted DirectUIHWND paints a selected row in the same colour as the list
//! background. After that paint, each selected row is recoloured in place: the
//! background becomes the selection fill, text stays light, and a short bar is
//! drawn on the left edge. The read starts when the selection changes. Its
//! result is sent back, so a drag-detect loop still paints before the button
//! comes up. A plain click paints the hit row on button down without changing
//! the shell selection: a new items view commits that selection on button up,
//! and selecting first would make Explorer treat the click as a slow rename
//! click on an already-selected item. The light theme does not query or recolour.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::Variant::VT_BOOL;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, UIA_BoundingRectanglePropertyId, UIA_SelectionItemIsSelectedPropertyId,
};

use crate::imports::*;
use crate::pane::marks_overlay::geom::IRect;
use crate::pane::marks_overlay::uia::{self as star_uia};

/// Subclass id on DirectUIHWND. Distinct from the DefView (1), list (2), and star (8) procs.
const DARK_SEL_SUB: usize = 11;
/// Sent when a background selection read is ready. `wParam` is unused; the queue is drained.
pub(crate) const WM_DARKSEL: u32 = WM_APP + 101;
/// Retry when the items window does not exist yet. `TIMER_SEL + pane`.
const TIMER_SEL: usize = 140;
const SEL_MS: u32 = 45;
/// Scroll and resize settle. Same quiet period as the mark stars. `TIMER_SEL_SETTLE + pane`.
const TIMER_SEL_SETTLE: usize = 160;
const SETTLE_MS: u32 = 130;
const BAR_DIP: i32 = 3;
const ICON_PAD_DIP: i32 = 8;
const BOX_PAD_DIP: i32 = 4;
const RETRY_MAX: u8 = 8;

/// Details (and an unset mode, which opens as Details) stretch to the list width.
pub(crate) fn uses_full_width(mode: i32) -> bool {
    matches!(mode, 0 | 4)
}

/// Icon sits in a left strip: details, list, small icons, content.
pub(crate) fn uses_left_strip(mode: i32) -> bool {
    matches!(mode, 0 | 2 | 3 | 4 | 8)
}

/// Ctrl or Shift click. The shell owns the range or the toggle; we do not preview first.
pub(crate) fn extend_click(buttons: u32) -> bool {
    buttons & (MK_CONTROL.0 as u32 | MK_SHIFT.0 as u32) != 0
}

/// Dark-mode mouse-down paints a preview and leaves the shell selection alone.
/// Explorer starts click-to-rename when the item was already selected before
/// the list sees the button. Committing the selection first makes every click
/// look like that second click.
pub(crate) fn commit_shell_selection_on_mouse_down() -> bool {
    false
}

/// Whether the hosted Explorer list treats this plain click as the slow rename click.
/// `was_selected` is the shell selection before the click. `dark` is the theme.
/// Light mode never commits the selection on mouse down. Dark mode used to.
#[cfg(test)]
pub(crate) fn hosted_click_starts_rename(was_selected: bool, dark: bool) -> bool {
    was_selected || (dark && commit_shell_selection_on_mouse_down())
}

/// One rectangle covering every non-empty row. The synchronous repaint uses it.
pub(crate) fn bounds_of(rows: &[PxRect]) -> Option<PxRect> {
    let mut acc: Option<PxRect> = None;
    for row in rows.iter().copied().filter(|row| !row.is_empty()) {
        acc = Some(match acc {
            None => row,
            Some(have) => PxRect {
                left: have.left.min(row.left),
                top: have.top.min(row.top),
                right: have.right.max(row.right),
                bottom: have.bottom.max(row.bottom),
            },
        });
    }
    acc
}

/// 3 DIP, in pixels. Below 96 DPI stays at 96, matching the other painters.
pub(crate) fn bar_px(dpi: i32) -> i32 {
    crate::px(dpi, BAR_DIP).max(1)
}

/// The app is in front and this list belongs to the active pane.
pub(crate) fn focus_state(app_active: bool, active_pane: bool) -> bool {
    app_active && active_pane
}

pub(crate) fn list_focused(list: HWND) -> bool {
    if list.0.is_null() {
        return false;
    }
    unsafe {
        let main = GetAncestor(list, GA_ROOT);
        if main.0.is_null() {
            return false;
        }
        let front = GetForegroundWindow() == main || GetActiveWindow() == main;
        let _ = crate::bind_hwnd(main);
        focus_state(front, crate::app(|a| crate::pane_at(a, list) == Some(a.s.active)))
    }
}

/// SysListView32 row state. Subitem custom-draw often omits `CDIS_SELECTED`.
pub(crate) fn list_row_selected(list: HWND, index: usize) -> bool {
    if list.0.is_null() {
        return false;
    }
    const LVM_GETITEMSTATE: u32 = 0x102C;
    const LVIS_SELECTED: isize = 2;
    unsafe {
        if !super::nav::is_sys_list(list) {
            return false;
        }
        (SendMessageW(list, LVM_GETITEMSTATE, Some(WPARAM(index)), Some(LPARAM(LVIS_SELECTED))).0 & LVIS_SELECTED) != 0
    }
}

/// `clrTextBk` for a selected classic-list row. Text colour stays the theme text.
pub(crate) fn list_text_bk(list: HWND) -> COLORREF {
    let accent = crate::app_try(|a| a.s.accent_now()).unwrap_or(crate::ACCENT);
    crate::cref(crate::dark_list_sel(list_focused(list), false, accent).fill)
}

fn accent_now() -> u32 {
    crate::app_try(|a| a.s.accent_now()).unwrap_or(crate::ACCENT)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PxRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PxRect {
    pub(crate) fn width(self) -> i32 {
        self.right.saturating_sub(self.left).max(0)
    }

    pub(crate) fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top).max(0)
    }

    pub(crate) fn is_empty(self) -> bool {
        self.width() < 1 || self.height() < 1
    }

    pub(crate) fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && y >= self.top && x < self.right && y < self.bottom
    }
}

pub(crate) fn intersect(a: PxRect, b: PxRect) -> Option<PxRect> {
    let hit = PxRect {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    (!hit.is_empty()).then_some(hit)
}

/// Sample point near the row's right inner edge, one pixel under the top.
pub(crate) fn guard_point(row: PxRect) -> (i32, i32) {
    let x = (row.right - 2).clamp(row.left, (row.right - 1).max(row.left));
    let y = (row.top + 1).clamp(row.top, (row.bottom - 1).max(row.top));
    (x, y)
}

/// Recolour only when this paint just drew the list background at the sample.
pub(crate) fn row_needs_recolour(sample_in_update: bool, sample: u32, background: u32) -> bool {
    sample_in_update && (sample & 0xFFFFFF) == (background & 0xFFFFFF)
}

pub(crate) fn plausible_list_bg(c: u32) -> bool {
    let r = (c >> 16) & 0xFF;
    let g = (c >> 8) & 0xFF;
    let b = c & 0xFF;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    (0x10..=0x48).contains(&max) && max - min <= 12
}

pub(crate) fn list_background(sample: Option<u32>, cached: u32) -> u32 {
    if let Some(c) = sample {
        if plausible_list_bg(c) {
            return c & 0xFFFFFF;
        }
    }
    if plausible_list_bg(cached) {
        cached & 0xFFFFFF
    } else {
        crate::DARK_LIST_BG
    }
}

pub(crate) fn remap_channel(p: u32, b: u32, f: u32) -> u32 {
    let p = p.min(255);
    let b = b.min(255);
    let f = f.min(255);
    if p >= b {
        let denom = 255u32.saturating_sub(b);
        if denom == 0 {
            return 255;
        }
        f.saturating_add((p - b) * (255 - f) / denom).min(255)
    } else {
        p * f / b.max(1)
    }
}

pub(crate) fn remap_pixel(p: u32, b: u32, f: u32) -> u32 {
    let ch = |shift: u32| remap_channel((p >> shift) & 0xFF, (b >> shift) & 0xFF, (f >> shift) & 0xFF);
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// Icon-area pixels keep their colour. Only an exact background pixel becomes the fill.
pub(crate) fn mapped_rgb(p: u32, bg: u32, fill: u32, icon: bool) -> u32 {
    let p = p & 0xFFFFFF;
    let bg = bg & 0xFFFFFF;
    let fill = fill & 0xFFFFFF;
    if icon {
        if p == bg { fill } else { p }
    } else {
        remap_pixel(p, bg, fill)
    }
}

pub(crate) fn load_bgra(p: &[u8]) -> u32 {
    (p[2] as u32) << 16 | (p[1] as u32) << 8 | (p[0] as u32)
}

pub(crate) fn store_bgra(p: &mut [u8], rgb: u32) {
    p[0] = (rgb & 0xFF) as u8;
    p[1] = ((rgb >> 8) & 0xFF) as u8;
    p[2] = ((rgb >> 16) & 0xFF) as u8;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PaintRow {
    pub rect: PxRect,
    /// Exclusive client x. Pixels with `x < icon_end` are the left icon strip.
    pub icon_end: i32,
    pub icon_box: Option<PxRect>,
}

pub(crate) fn in_icon(x: i32, y: i32, row: &PaintRow) -> bool {
    if row.rect.contains(x, y) && x < row.icon_end {
        return true;
    }
    row.icon_box.is_some_and(|b| b.contains(x, y))
}

struct PaintIn<'a> {
    row: &'a PaintRow,
    bg: u32,
    fill: u32,
    bar: u32,
    bar_w: i32,
}

fn colour_at(src: u32, x: i32, y: i32, paint: &PaintIn<'_>, in_clip: bool) -> Option<u32> {
    if !in_clip || !paint.row.rect.contains(x, y) {
        return None;
    }
    if paint.bar_w > 0 && x >= paint.row.rect.left && x < paint.row.rect.left + paint.bar_w {
        return Some(paint.bar & 0xFFFFFF);
    }
    Some(mapped_rgb(src, paint.bg, paint.fill, in_icon(x, y, paint.row)))
}

pub(crate) fn row_at(rows: &[PaintRow], x: i32, y: i32) -> Option<usize> {
    rows.iter().position(|row| row.rect.contains(x, y))
}

fn icon_box_of(row: PxRect, icon_px: i32, pad: i32) -> PxRect {
    let side = icon_px.max(1).min(row.width()).min(row.height().saturating_sub(pad).max(1));
    let left = row.left + (row.width() - side).max(0) / 2;
    let top = row.top + pad.min(row.height() / 4);
    PxRect { left, top, right: (left + side).min(row.right), bottom: (top + side).min(row.bottom) }
}

/// Screen item rect to the row we paint. Details uses the list width; other modes use the item.
pub(crate) fn place_row(item: PxRect, client: PxRect, viewport: PxRect, mode: i32, icon_px: i32, dpi: i32) -> Option<PaintRow> {
    let bounds = if viewport.width() >= 2 && viewport.height() >= 2 { intersect(viewport, client).unwrap_or(client) } else { client };
    let raw = if uses_full_width(mode) {
        PxRect { left: bounds.left, top: item.top, right: bounds.right, bottom: item.bottom }
    } else {
        item
    };
    let rect = intersect(raw, bounds)?;
    if rect.width() < 2 || rect.height() < 2 {
        return None;
    }
    let pad = crate::px(dpi, ICON_PAD_DIP);
    let icon = if icon_px > 0 { icon_px } else { crate::px(dpi, 16) };
    let (icon_end, icon_box) = if uses_left_strip(mode) {
        let start = item.left.max(rect.left);
        let end = start.saturating_add(icon).saturating_add(pad).clamp(rect.left, rect.right);
        (end, None)
    } else {
        (rect.left, Some(icon_box_of(rect, icon, crate::px(dpi, BOX_PAD_DIP))))
    };
    Some(PaintRow { rect, icon_end, icon_box })
}

fn screen_to_client(screen: PxRect, origin_x: i32, origin_y: i32) -> PxRect {
    PxRect {
        left: screen.left - origin_x,
        top: screen.top - origin_y,
        right: screen.right - origin_x,
        bottom: screen.bottom - origin_y,
    }
}

fn from_irect(r: IRect) -> PxRect {
    PxRect { left: r.x, top: r.y, right: r.x.saturating_add(r.w), bottom: r.y.saturating_add(r.h) }
}

#[derive(Clone, Debug)]
struct State {
    main: isize,
    pane: usize,
    epoch: u64,
    rows: Vec<PaintRow>,
    /// Mouse-down highlight. Painted instead of `rows` until the press ends and
    /// the shell selection read catches up. The shell selection is unchanged.
    preview: Option<Vec<PaintRow>>,
    pressing: bool,
    hover: Option<usize>,
    cursor: Option<(i32, i32)>,
    tracking: bool,
    scrolling: bool,
    wipe: bool,
    bg: u32,
    retries: u8,
}

impl Default for State {
    fn default() -> Self {
        Self {
            main: 0,
            pane: 0,
            epoch: 1,
            rows: Vec::new(),
            preview: None,
            pressing: false,
            hover: None,
            cursor: None,
            tracking: false,
            scrolling: false,
            wipe: false,
            bg: crate::DARK_LIST_BG,
            retries: 0,
        }
    }
}

fn dark() -> bool {
    crate::DARK_ON.load(Ordering::Relaxed)
}

thread_local! {
    static PANES: RefCell<HashMap<isize, State>> = RefCell::new(HashMap::new());
    static PAINT_DEPTH: Cell<u32> = const { Cell::new(0) };
}

struct PaintDepth;
impl Drop for PaintDepth {
    fn drop(&mut self) {
        PAINT_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

fn in_paint() -> bool {
    PAINT_DEPTH.with(|depth| depth.get() > 0)
}

fn hwnd_bits(h: HWND) -> isize {
    h.0 as isize
}

fn with_state<R>(dui: isize, f: impl FnOnce(&mut State) -> R) -> R {
    PANES.with(|map| f(map.borrow_mut().entry(dui).or_default()))
}

fn painted_rows(state: &State) -> Vec<PaintRow> {
    state.preview.clone().unwrap_or_else(|| state.rows.clone())
}

fn dark_on() -> bool {
    dark()
}

unsafe fn items_dui(pane: usize) -> Option<HWND> {
    let view = crate::view_of::<IShellView>(pane).and_then(|sv| sv.GetWindow().ok())?;
    let list = super::nav::list_under(view);
    if list.0.is_null() || super::nav::is_sys_list(list) {
        None
    } else {
        Some(list)
    }
}

unsafe fn classic_list(pane: usize) -> Option<HWND> {
    let view = crate::view_of::<IShellView>(pane).and_then(|sv| sv.GetWindow().ok())?;
    let list = super::nav::list_under(view);
    super::nav::is_sys_list(list).then_some(list)
}

unsafe fn shell_view(pane: usize) -> HWND {
    crate::view_of::<IShellView>(pane).and_then(|sv| sv.GetWindow().ok()).unwrap_or_default()
}

unsafe fn mode_icon_dpi(pane: usize, list: HWND) -> (i32, i32, i32) {
    let (mut mode, mut icon) = (4i32, 16i32);
    if let Some(fv) = crate::view_of::<IFolderView2>(pane) {
        let (mut m, mut z) = (FOLDERVIEWMODE(0), 0i32);
        if fv.GetViewModeAndIconSize(&mut m, &mut z).is_ok() && m.0 != 0 {
            mode = m.0;
            if z > 0 {
                icon = z;
            }
        }
    }
    let dpi = if list.0.is_null() { 96 } else { GetDpiForWindow(list).max(96) as i32 };
    (mode, icon, dpi)
}

unsafe fn selection_count(pane: usize) -> i32 {
    crate::view_of::<IFolderView2>(pane).and_then(|fv| fv.ItemCount(SVGIO_SELECTION).ok()).unwrap_or(0)
}

fn invalidate_rect(hwnd: HWND, rect: PxRect) {
    if hwnd.0.is_null() || rect.is_empty() {
        return;
    }
    let r = RECT { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom };
    unsafe { let _ = InvalidateRect(Some(hwnd), Some(&r), false); }
}

fn invalidate_all(hwnd: HWND) {
    if !hwnd.0.is_null() {
        unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
    }
}

fn invalidate_rows(hwnd: HWND, rows: &[PaintRow]) {
    for row in rows {
        invalidate_rect(hwnd, row.rect);
    }
}

enum Inval {
    None,
    Rows(Vec<PxRect>),
    All,
}

fn paint_inval(hwnd: HWND, inval: Inval) {
    match inval {
        Inval::None => {}
        Inval::All => invalidate_all(hwnd),
        Inval::Rows(rows) => {
            for rect in rows {
                invalidate_rect(hwnd, rect);
            }
        }
    }
}

/// Paint the rows before returning. A drag-detect loop does not dispatch the
/// posted paint that `InvalidateRect` would wait for. Nested paint only marks
/// the rows dirty; `RedrawWindow` from inside `WM_PAINT` would recurse.
fn paint_now(hwnd: HWND, inval: Inval) {
    if in_paint() {
        paint_inval(hwnd, inval);
        return;
    }
    let flags = RDW_INVALIDATE | RDW_UPDATENOW | RDW_NOERASE;
    match inval {
        Inval::None => {}
        Inval::All => unsafe {
            let _ = RedrawWindow(Some(hwnd), None, None, flags);
        },
        Inval::Rows(rows) => {
            let Some(bounds) = bounds_of(&rows) else { return };
            let rect = RECT { left: bounds.left, top: bounds.top, right: bounds.right, bottom: bounds.bottom };
            unsafe { let _ = RedrawWindow(Some(hwnd), Some(&rect), None, flags); }
        }
    }
}

unsafe fn ensure_hook(main: HWND, pane: usize) -> Option<HWND> {
    let dui = items_dui(pane)?;
    if !IsWindow(Some(dui)).as_bool() {
        return None;
    }
    let _ = SetWindowSubclass(dui, Some(sel_proc), DARK_SEL_SUB, pane);
    let bits = hwnd_bits(dui);
    with_state(bits, |state| {
        state.main = hwnd_bits(main);
        state.pane = pane;
    });
    Some(dui)
}

fn arm(main: HWND, id: usize, ms: u32) {
    if !main.0.is_null() {
        unsafe { let _ = SetTimer(Some(main), id, ms, None); }
    }
}

fn kill(main: HWND, id: usize) {
    if !main.0.is_null() {
        unsafe { let _ = KillTimer(Some(main), id); }
    }
}

fn enqueue(main: HWND, pane: usize, dui: HWND) {
    if !dark_on() || main.0.is_null() || dui.0.is_null() || pane >= crate::MAXP {
        return;
    }
    let (mode, icon, dpi) = unsafe { mode_icon_dpi(pane, dui) };
    let view = unsafe { shell_view(pane) };
    // UIA reads the items view from the list window itself, as the mark stars do.
    let target = if dui.0.is_null() { view } else { dui };
    let bits = hwnd_bits(dui);
    let epoch = with_state(bits, |state| {
        state.main = hwnd_bits(main);
        state.pane = pane;
        state.epoch = state.epoch.wrapping_add(1);
        state.epoch
    });
    query::enqueue(query::Job {
        main: hwnd_bits(main),
        pane,
        view: hwnd_bits(target),
        dui: bits,
        epoch,
        mode,
        icon,
        dpi,
    });
}

fn schedule(main: HWND, pane: usize) {
    if dark_on() && pane < crate::MAXP {
        arm(main, TIMER_SEL + pane, SEL_MS);
    }
}

/// Read this pane now. The worker replaces a job that is still queued, so a
/// burst of selection changes becomes one read of the latest one. The timer is
/// only the retry for a list window that does not exist yet.
fn kick(main: HWND, pane: usize) {
    if !dark_on() || pane >= crate::MAXP || main.0.is_null() {
        return;
    }
    unsafe {
        let Some(dui) = ensure_hook(main, pane) else {
            schedule(main, pane);
            return;
        };
        enqueue(main, pane, dui);
    }
}

/// The active pane moved. Both panes repaint their stored rows in the new focus colours.
pub(crate) unsafe fn on_active(old: usize, new: usize) {
    if !dark_on() {
        return;
    }
    for pane in [old, new] {
        if pane >= crate::MAXP {
            continue;
        }
        let Some(dui) = items_dui(pane) else { continue };
        let rows = with_state(hwnd_bits(dui), |state| state.rows.clone());
        invalidate_rows(dui, &rows);
    }
}

/// Selection changed. The read starts now; a queued read for this pane is replaced.
pub(crate) fn on_selection(pane: usize) {
    if !dark_on() || pane >= crate::MAXP {
        return;
    }
    let main = crate::app(|a| a.main);
    kick(main, pane);
}

/// Folder navigation is leaving. Drop stored rows so the next folder is not highlighted with them.
pub(crate) unsafe fn on_leaving(pane: usize) {
    if !dark_on() {
        return;
    }
    let Some(dui) = items_dui(pane) else { return };
    with_state(hwnd_bits(dui), |state| {
        state.epoch = state.epoch.wrapping_add(1);
        state.rows.clear();
        state.preview = None;
        state.pressing = false;
        state.hover = None;
        state.scrolling = false;
        state.retries = 0;
        state.wipe = false;
    });
    invalidate_all(dui);
}

/// The folder arrived. Hook the items surface and read the selection.
pub(crate) unsafe fn on_arrived(pane: usize) {
    if !dark_on() {
        return;
    }
    let main = crate::app(|a| a.main);
    kick(main, pane);
}

/// View mode changed. Item geometry moves, so the next read repaints the whole list.
pub(crate) unsafe fn on_view_mode(pane: usize) {
    if !dark_on() {
        return;
    }
    let main = crate::app(|a| a.main);
    let Some(dui) = ensure_hook(main, pane) else {
        schedule(main, pane);
        return;
    };
    with_state(hwnd_bits(dui), |state| {
        state.rows.clear();
        state.preview = None;
        state.pressing = false;
        state.hover = None;
        state.wipe = true;
        state.retries = 0;
    });
    enqueue(main, pane, dui);
}

/// Dark theme is on for this pane. Install the subclass when the items surface exists.
pub(crate) unsafe fn on_dark(pane_hwnd: HWND) {
    if !dark_on() || pane_hwnd.0.is_null() {
        return;
    }
    let _ = crate::bind_hwnd(GetAncestor(pane_hwnd, GA_ROOT));
    let Some(pane) = crate::pane_of(pane_hwnd) else { return };
    let main = crate::app(|a| a.main);
    kick(main, pane);
}

/// Light theme. The subclass stays and forwards. A repaint drops any recoloured pixels.
pub(crate) unsafe fn on_light(pane_hwnd: HWND) {
    if pane_hwnd.0.is_null() {
        return;
    }
    let _ = crate::bind_hwnd(GetAncestor(pane_hwnd, GA_ROOT));
    let Some(pane) = crate::pane_of(pane_hwnd) else { return };
    let Some(dui) = items_dui(pane) else { return };
    with_state(hwnd_bits(dui), |state| {
        state.epoch = state.epoch.wrapping_add(1);
        state.rows.clear();
        state.preview = None;
        state.pressing = false;
        state.hover = None;
        state.scrolling = false;
        state.wipe = false;
        state.retries = 0;
    });
    invalidate_all(dui);
}

/// Accent changed. Stored rows keep their rects; the next paint reads the new accent.
pub(crate) unsafe fn on_accent() {
    if !dark_on() {
        return;
    }
    let n = crate::app(|a| a.s.panes());
    for pane in 0..n.min(crate::MAXP) {
        if let Some(dui) = items_dui(pane) {
            let rows = with_state(hwnd_bits(dui), |state| state.rows.clone());
            invalidate_rows(dui, &rows);
        }
        if let Some(lv) = classic_list(pane) {
            invalidate_all(lv);
        }
    }
}

/// DPI changed. The bar width and row positions are read again.
pub(crate) unsafe fn on_dpi() {
    if !dark_on() {
        return;
    }
    let (main, n) = crate::app(|a| (a.main, a.s.panes()));
    for pane in 0..n.min(crate::MAXP) {
        if let Some(dui) = items_dui(pane) {
            let rows = with_state(hwnd_bits(dui), |state| state.rows.clone());
            invalidate_rows(dui, &rows);
        }
        schedule(main, pane);
    }
}

/// The window gained or lost activation. Focused and unfocused fills differ.
pub(crate) unsafe fn on_front() {
    if !dark_on() {
        return;
    }
    let n = crate::app(|a| a.s.panes());
    for pane in 0..n.min(crate::MAXP) {
        if let Some(dui) = items_dui(pane) {
            let rows = with_state(hwnd_bits(dui), |state| state.rows.clone());
            invalidate_rows(dui, &rows);
        }
        if let Some(lv) = classic_list(pane) {
            invalidate_all(lv);
        }
    }
}

/// Content scrolled, or the list was resized. Rows are stale until the motion settles.
pub(crate) unsafe fn note_scroll(main: HWND, pane: usize) {
    if !dark_on() || pane >= crate::MAXP || main.0.is_null() {
        return;
    }
    let Some(dui) = items_dui(pane) else { return };
    with_state(hwnd_bits(dui), |state| {
        state.main = hwnd_bits(main);
        state.pane = pane;
        state.epoch = state.epoch.wrapping_add(1);
        state.rows.clear();
        state.preview = None;
        state.pressing = false;
        state.hover = None;
        state.scrolling = true;
        state.wipe = true;
        state.retries = 0;
    });
    arm(main, TIMER_SEL_SETTLE + pane, SETTLE_MS);
}

pub(crate) fn on_timer(main: HWND, id: usize) -> bool {
    let pane = if (TIMER_SEL..TIMER_SEL + crate::MAXP).contains(&id) {
        id - TIMER_SEL
    } else if (TIMER_SEL_SETTLE..TIMER_SEL_SETTLE + crate::MAXP).contains(&id) {
        id - TIMER_SEL_SETTLE
    } else {
        return false;
    };
    let settle = id >= TIMER_SEL_SETTLE;
    kill(main, id);
    if !dark_on() {
        return true;
    }
    unsafe {
        let Some(dui) = items_dui(pane) else { return true };
        let bits = hwnd_bits(dui);
        let scrolling = with_state(bits, |state| {
            if settle {
                state.scrolling = false;
            }
            state.scrolling
        });
        if scrolling {
            return true;
        }
        let _ = ensure_hook(main, pane);
        enqueue(main, pane, dui);
    }
    true
}

pub(crate) fn on_ready(main: HWND) {
    let snaps = query::take_ready(hwnd_bits(main));
    if !dark_on() {
        return;
    }
    for snap in snaps {
        unsafe { apply(main, snap); }
    }
}

pub(crate) fn drop_window(main: HWND) {
    let bits = hwnd_bits(main);
    PANES.with(|map| map.borrow_mut().retain(|_, state| state.main != bits));
    for pane in 0..crate::MAXP {
        kill(main, TIMER_SEL + pane);
        kill(main, TIMER_SEL_SETTLE + pane);
    }
}

pub(crate) fn shutdown() {
    query::shutdown();
}

unsafe fn apply(main: HWND, snap: query::Snap) {
    let dui = HWND(snap.dui as *mut core::ffi::c_void);
    if dui.0.is_null() || !IsWindow(Some(dui)).as_bool() {
        return;
    }
    let bits = snap.dui;
    let accept = with_state(bits, |state| state.epoch == snap.epoch && !state.scrolling);
    if !accept {
        return;
    }
    if snap.rows.is_empty() && selection_count(snap.pane) > 0 {
        let again = with_state(bits, |state| {
            if state.retries >= RETRY_MAX {
                return false;
            }
            state.retries = state.retries.saturating_add(1);
            true
        });
        if again {
            arm(main, TIMER_SEL + snap.pane, 80);
            return;
        }
    }
    let mut origin = POINT { x: 0, y: 0 };
    if !ClientToScreen(dui, &mut origin).as_bool() {
        return;
    }
    let mut client = RECT::default();
    if GetClientRect(dui, &mut client).is_err() {
        return;
    }
    let client_r = PxRect { left: client.left, top: client.top, right: client.right, bottom: client.bottom };
    let viewport = screen_to_client(snap.viewport, origin.x, origin.y);
    let mut placed = Vec::new();
    for item in &snap.rows {
        let item_c = screen_to_client(*item, origin.x, origin.y);
        if let Some(row) = place_row(item_c, client_r, viewport, snap.mode, snap.icon, snap.dpi) {
            placed.push(row);
        }
    }
    let inval = with_state(bits, |state| {
        if state.epoch != snap.epoch || state.scrolling {
            return Inval::None;
        }
        state.retries = if placed.is_empty() { state.retries } else { 0 };
        let old: Vec<PxRect> = painted_rows(state).iter().map(|row| row.rect).collect();
        state.rows = placed;
        if !state.pressing {
            state.preview = None;
        }
        let shown = painted_rows(state);
        state.hover = state.cursor.and_then(|(x, y)| row_at(&shown, x, y));
        if state.wipe {
            state.wipe = false;
            Inval::All
        } else {
            let mut rects = old;
            rects.extend(shown.iter().map(|row| row.rect));
            Inval::Rows(rects)
        }
    });
    paint_now(dui, inval);
}

fn pane_now(dui: HWND, hint: usize) -> usize {
    let main = unsafe { GetAncestor(dui, GA_ROOT) };
    if !main.0.is_null() {
        let _ = crate::bind_hwnd(main);
    }
    crate::pane_of(dui).filter(|pane| *pane < crate::MAXP).unwrap_or(hint)
}

fn scroll_key(vk: u16) -> bool {
    matches!(
        vk,
        v if v == VK_PRIOR.0 || v == VK_NEXT.0 || v == VK_HOME.0 || v == VK_END.0 || v == VK_LEFT.0 || v == VK_RIGHT.0 || v == VK_UP.0 || v == VK_DOWN.0
    )
}

pub(crate) unsafe extern "system" fn sel_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, pane: usize) -> LRESULT {
    crate::crash::catch_wnd(std::panic::AssertUnwindSafe(|| unsafe { sel_inner(h, msg, wp, lp, pane) }))
}

unsafe fn sel_inner(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, pane: usize) -> LRESULT {
    if !dark_on() {
        return DefSubclassProc(h, msg, wp, lp);
    }
    if msg == WM_PAINT {
        return paint_sel(h, wp, lp);
    }
    // A new items view commits the selection on button up and then drag-detects
    // inside this message. Paint the hit row first so the highlight shows on
    // the way down. Leave the shell selection unchanged: selecting first makes
    // Explorer treat a click on a different item as a slow rename click.
    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
        preview_click(h, pane, wp, lp);
    }
    // The list handles the message first. A later failure must not swallow it.
    let result = DefSubclassProc(h, msg, wp, lp);
    let main = GetAncestor(h, GA_ROOT);
    match msg {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP => finish_press(h, pane),
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_VSCROLL | WM_HSCROLL | WM_SIZE => {
            if !main.0.is_null() {
                note_scroll(main, pane_now(h, pane));
            }
        }
        WM_KEYDOWN if scroll_key(wp.0 as u16) => {
            if !main.0.is_null() {
                note_scroll(main, pane_now(h, pane));
            }
        }
        WM_MOUSEMOVE => note_move(h, lp),
        WM_MOUSELEAVE => note_leave(h),
        WM_SETFOCUS | WM_KILLFOCUS => {
            let rows = with_state(hwnd_bits(h), |state| painted_rows(state));
            invalidate_rows(h, &rows);
        }
        WM_NCDESTROY => {
            let _ = RemoveWindowSubclass(h, Some(sel_proc), DARK_SEL_SUB);
            PANES.with(|map| map.borrow_mut().remove(&hwnd_bits(h)));
        }
        _ => {}
    }
    result
}

fn note_move(h: HWND, lp: LPARAM) {
    let x = (lp.0 & 0xffff) as i16 as i32;
    let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
    let bits = hwnd_bits(h);
    let (prev, next, rows) = with_state(bits, |state| {
        let prev = state.hover;
        state.cursor = Some((x, y));
        let shown = painted_rows(state);
        let next = row_at(&shown, x, y);
        state.hover = next;
        if !state.tracking {
            state.tracking = true;
            let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            unsafe { let _ = TrackMouseEvent(&mut track); }
        }
        let rows = if prev != next { shown } else { Vec::new() };
        (prev, next, rows)
    });
    if prev == next {
        return;
    }
    if let Some(i) = prev {
        if let Some(row) = rows.get(i) {
            invalidate_rect(h, row.rect);
        }
    }
    if let Some(i) = next {
        if let Some(row) = rows.get(i) {
            invalidate_rect(h, row.rect);
        }
    }
}

fn note_leave(h: HWND) {
    let prev = with_state(hwnd_bits(h), |state| {
        state.tracking = false;
        state.cursor = None;
        let prev = state.hover.take();
        let shown = painted_rows(state);
        let rect = prev.and_then(|i| shown.get(i).map(|row| row.rect));
        (prev, rect)
    });
    if let (_, Some(rect)) = prev {
        invalidate_rect(h, rect);
    }
}

unsafe fn preview_click(dui: HWND, pane: usize, wp: WPARAM, lp: LPARAM) {
    if extend_click(wp.0 as u32) || pane >= crate::MAXP {
        return;
    }
    let mut pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
    if !ClientToScreen(dui, &mut pt).as_bool() {
        return;
    }
    if commit_shell_selection_on_mouse_down() {
        super::view::select_accessible_row(pane, pt);
        return;
    }
    // DirectUI has no list-view hit test. Paint the row under this click
    // without SelectItem: the shell's button-down handler records whether the
    // item was already selected, and a new view commits the selection on
    // button up.
    let Some(screen) = super::view::accessible_item_screen_rect(pt) else { return };
    let mut origin = POINT { x: 0, y: 0 };
    if !ClientToScreen(dui, &mut origin).as_bool() {
        return;
    }
    let mut client = RECT::default();
    if GetClientRect(dui, &mut client).is_err() {
        return;
    }
    let client_r = PxRect { left: client.left, top: client.top, right: client.right, bottom: client.bottom };
    let item = screen_to_client(
        PxRect { left: screen.left, top: screen.top, right: screen.right, bottom: screen.bottom },
        origin.x,
        origin.y,
    );
    let (mode, icon, dpi) = mode_icon_dpi(pane, dui);
    let Some(row) = place_row(item, client_r, client_r, mode, icon, dpi) else { return };
    let inval = with_state(hwnd_bits(dui), |state| {
        let mut rects: Vec<PxRect> = painted_rows(state).iter().map(|painted| painted.rect).collect();
        state.preview = Some(vec![row]);
        state.pressing = true;
        state.hover = state.cursor.and_then(|(x, y)| row_at(state.preview.as_deref().unwrap_or(&[]), x, y));
        rects.push(row.rect);
        rects
    });
    paint_now(dui, Inval::Rows(inval));
}

unsafe fn finish_press(dui: HWND, pane: usize) {
    if GetKeyState(VK_LBUTTON.0 as i32) < 0 {
        return;
    }
    let started = with_state(hwnd_bits(dui), |state| {
        if !state.pressing && state.preview.is_none() {
            return false;
        }
        state.pressing = false;
        true
    });
    if !started {
        return;
    }
    let main = GetAncestor(dui, GA_ROOT);
    if main.0.is_null() {
        return;
    }
    kick(main, pane_now(dui, pane));
}

unsafe fn paint_sel(h: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    PAINT_DEPTH.with(|depth| depth.set(depth.get().saturating_add(1)));
    let _depth = PaintDepth;
    let update = CreateRectRgn(0, 0, 0, 0);
    let kind = if update.0.is_null() { GDI_REGION_TYPE(0) } else { GetUpdateRgn(h, update, false) };
    let result = DefSubclassProc(h, WM_PAINT, wp, lp);
    if !update.0.is_null() && kind.0 != 0 && kind != NULLREGION {
        recolour(h, update, kind == COMPLEXREGION);
    }
    if !update.0.is_null() {
        let _ = DeleteObject(update.into());
    }
    result
}

unsafe fn recolour(dui: HWND, update: HRGN, complex: bool) {
    let bits = hwnd_bits(dui);
    let (rows, hover, cached_bg) = with_state(bits, |state| (painted_rows(state), state.hover, state.bg));
    if rows.is_empty() {
        return;
    }
    let dc = GetDC(Some(dui));
    if dc.0.is_null() {
        return;
    }
    let mut client = RECT::default();
    let _ = GetClientRect(dui, &mut client);
    let sample = sample_bg(dc, update, complex, &rows, client.right, client.bottom);
    let bg = list_background(sample, cached_bg);
    with_state(bits, |state| state.bg = bg);
    let focused = list_focused(dui);
    let accent = accent_now();
    let bar_w = bar_px(GetDpiForWindow(dui) as i32);
    for (index, row) in rows.iter().enumerate() {
        let Some((clip, area)) = row_clip(update, row.rect) else { continue };
        let (sx, sy) = guard_point(row.rect);
        let fresh = point_in(update, complex, sx, sy);
        let sample = rgb_from_colorref(GetPixel(dc, sx, sy).0);
        if row_needs_recolour(fresh, sample, bg) {
            let cols = crate::dark_list_sel(focused, hover == Some(index), accent);
            blit_row(dc, area, clip, complex, row, bg, cols.fill, cols.bar, bar_w);
        }
        let _ = DeleteObject(clip.into());
    }
    ReleaseDC(Some(dui), dc);
}

fn rgb_from_colorref(c: u32) -> u32 {
    let b = (c >> 16) & 0xFF;
    let g = (c >> 8) & 0xFF;
    let r = c & 0xFF;
    (r << 16) | (g << 8) | b
}

unsafe fn point_in(update: HRGN, complex: bool, x: i32, y: i32) -> bool {
    if complex {
        PtInRegion(update, x, y).as_bool()
    } else {
        let mut rc = RECT::default();
        if GetRgnBox(update, &mut rc).0 == 0 {
            return false;
        }
        x >= rc.left && y >= rc.top && x < rc.right && y < rc.bottom
    }
}

unsafe fn sample_bg(dc: HDC, update: HRGN, complex: bool, rows: &[PaintRow], right: i32, bottom: i32) -> Option<u32> {
    let points = [(2, 2), (right.saturating_sub(3), 2), (2, bottom.saturating_sub(3))];
    for (x, y) in points {
        if x < 0 || y < 0 || rows.iter().any(|row| row.rect.contains(x, y)) {
            continue;
        }
        if !point_in(update, complex, x, y) {
            continue;
        }
        let rgb = rgb_from_colorref(GetPixel(dc, x, y).0);
        if plausible_list_bg(rgb) {
            return Some(rgb);
        }
    }
    None
}

unsafe fn row_clip(update: HRGN, row: PxRect) -> Option<(HRGN, PxRect)> {
    let row_rgn = CreateRectRgn(row.left, row.top, row.right, row.bottom);
    let hit = CreateRectRgn(0, 0, 0, 0);
    if row_rgn.0.is_null() || hit.0.is_null() {
        if !row_rgn.0.is_null() {
            let _ = DeleteObject(row_rgn.into());
        }
        if !hit.0.is_null() {
            let _ = DeleteObject(hit.into());
        }
        return None;
    }
    let kind = CombineRgn(Some(hit), Some(row_rgn), Some(update), RGN_AND);
    let _ = DeleteObject(row_rgn.into());
    if kind.0 == 0 || kind == NULLREGION {
        let _ = DeleteObject(hit.into());
        return None;
    }
    let mut rc = RECT::default();
    let _ = GetRgnBox(hit, &mut rc);
    let area = PxRect { left: rc.left, top: rc.top, right: rc.right, bottom: rc.bottom };
    if area.is_empty() {
        let _ = DeleteObject(hit.into());
        return None;
    }
    Some((hit, area))
}

unsafe fn blit_row(dc: HDC, area: PxRect, clip: HRGN, complex: bool, row: &PaintRow, bg: u32, fill: u32, bar: u32, bar_w: i32) {
    let (w, h) = (area.width(), area.height());
    if w < 1 || h < 1 || w as u64 * h as u64 > 8_000_000 {
        return;
    }
    let mem = CreateCompatibleDC(Some(dc));
    if mem.0.is_null() {
        return;
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let Ok(bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
        let _ = DeleteDC(mem);
        return;
    };
    if bits.is_null() {
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        return;
    }
    let old = SelectObject(mem, bmp.into());
    if BitBlt(mem, 0, 0, w, h, Some(dc), area.left, area.top, SRCCOPY).is_ok() {
        let nbytes = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        let buf = std::slice::from_raw_parts_mut(bits as *mut u8, nbytes);
        let paint = PaintIn { row, bg, fill, bar, bar_w };
        recolour_bgra(buf, w, h, area.left, area.top, &paint, |x, y| !complex || PtInRegion(clip, x, y).as_bool());
        let _ = BitBlt(dc, area.left, area.top, w, h, Some(mem), 0, 0, SRCCOPY);
    }
    SelectObject(mem, old);
    let _ = DeleteObject(bmp.into());
    let _ = DeleteDC(mem);
}

fn recolour_bgra(buf: &mut [u8], w: i32, h: i32, ox: i32, oy: i32, paint: &PaintIn<'_>, in_clip: impl Fn(i32, i32) -> bool) {
    let stride = w as usize;
    for y in 0..h {
        for x in 0..w {
            let cx = ox + x;
            let cy = oy + y;
            let i = ((y as usize) * stride + (x as usize)) * 4;
            if i + 4 > buf.len() {
                return;
            }
            let src = load_bgra(&buf[i..]);
            if let Some(out) = colour_at(src, cx, cy, paint, in_clip(cx, cy)) {
                store_bgra(&mut buf[i..], out);
            }
        }
    }
}

mod query {
    use super::*;
    use windows::Win32::UI::Accessibility::{TreeScope_Children, TreeScope_Descendants};

    #[derive(Clone)]
    pub(crate) struct Job {
        pub main: isize,
        pub pane: usize,
        pub view: isize,
        pub dui: isize,
        pub epoch: u64,
        pub mode: i32,
        pub icon: i32,
        pub dpi: i32,
    }

    #[derive(Clone)]
    pub(crate) struct Snap {
        pub main: isize,
        pub pane: usize,
        pub dui: isize,
        pub epoch: u64,
        pub mode: i32,
        pub icon: i32,
        pub dpi: i32,
        pub viewport: PxRect,
        pub rows: Vec<PxRect>,
    }

    struct Bridge {
        queue: Vec<Job>,
        ready: Vec<Snap>,
        shutdown: bool,
    }

    struct Shared {
        bridge: Mutex<Bridge>,
        cv: Condvar,
        started: AtomicBool,
    }

    static SHARED: std::sync::OnceLock<Arc<Shared>> = std::sync::OnceLock::new();

    fn shared() -> Arc<Shared> {
        SHARED
            .get_or_init(|| {
                Arc::new(Shared {
                    bridge: Mutex::new(Bridge { queue: Vec::new(), ready: Vec::new(), shutdown: false }),
                    cv: Condvar::new(),
                    started: AtomicBool::new(false),
                })
            })
            .clone()
    }

    fn lock(shared: &Shared) -> std::sync::MutexGuard<'_, Bridge> {
        shared.bridge.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub(crate) fn enqueue(job: Job) {
        let shared = shared();
        ensure_worker(&shared);
        {
            let mut guard = lock(&shared);
            if let Some(existing) = guard.queue.iter_mut().find(|queued| queued.main == job.main && queued.pane == job.pane) {
                *existing = job;
            } else {
                guard.queue.push(job);
            }
        }
        shared.cv.notify_one();
    }

    pub(crate) fn take_ready(main: isize) -> Vec<Snap> {
        let shared = shared();
        let mut guard = lock(&shared);
        let mut mine = Vec::new();
        guard.ready.retain(|snap| {
            if snap.main == main {
                mine.push(snap.clone());
                false
            } else {
                true
            }
        });
        mine
    }

    pub(crate) fn shutdown() {
        let Some(shared) = SHARED.get() else { return };
        {
            let mut guard = lock(shared);
            guard.shutdown = true;
            guard.queue.clear();
        }
        shared.cv.notify_one();
    }

    fn ensure_worker(shared: &Arc<Shared>) {
        if shared.started.swap(true, Ordering::AcqRel) {
            return;
        }
        let shared = shared.clone();
        std::thread::Builder::new().name("maguro-darksel".into()).spawn(move || worker(shared)).ok();
    }

    fn worker(shared: Arc<Shared>) {
        unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return;
            }
        }
        let auto: IUIAutomation = match unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) } {
            Ok(auto) => auto,
            Err(_) => {
                unsafe { CoUninitialize() };
                return;
            }
        };
        loop {
            let job = {
                let mut guard = lock(&shared);
                loop {
                    if guard.shutdown {
                        drop(guard);
                        drop(auto);
                        unsafe { CoUninitialize() };
                        return;
                    }
                    if !guard.queue.is_empty() {
                        break guard.queue.remove(0);
                    }
                    guard = shared.cv.wait(guard).unwrap_or_else(|err| err.into_inner());
                }
            };
            let snap = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read_job(&auto, &job))).unwrap_or_else(|_| empty_snap(&job));
            let main = snap.main;
            {
                let mut guard = lock(&shared);
                guard.ready.retain(|old| !(old.main == snap.main && old.pane == snap.pane));
                guard.ready.push(snap);
            }
            post_ready(main);
        }
    }

    fn empty_snap(job: &Job) -> Snap {
        Snap {
            main: job.main,
            pane: job.pane,
            dui: job.dui,
            epoch: job.epoch,
            mode: job.mode,
            icon: job.icon,
            dpi: job.dpi,
            viewport: PxRect { left: 0, top: 0, right: 0, bottom: 0 },
            rows: Vec::new(),
        }
    }

    fn post_ready(main: isize) {
        if main == 0 {
            return;
        }
        let hwnd = HWND(main as *mut core::ffi::c_void);
        unsafe {
            // Sent, not posted: a drag-detect loop dispatches sent messages and
            // leaves `WM_TIMER` and `PostMessage` sitting until the button is up.
            if IsWindow(Some(hwnd)).as_bool() {
                let _ = SendNotifyMessageW(hwnd, WM_DARKSEL, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn read_job(auto: &IUIAutomation, job: &Job) -> Snap {
        let mut snap = empty_snap(job);
        if job.view == 0 {
            return snap;
        }
        let hwnd = HWND(job.view as *mut core::ffi::c_void);
        let Ok((element, _)) = star_uia::find_items_view(auto, hwnd) else { return snap };
        let viewport = from_irect(star_uia::refine_viewport(auto, &element));
        snap.viewport = viewport;
        snap.rows = selected_rects(auto, &element, viewport);
        snap
    }

    fn selected_rects(auto: &IUIAutomation, element: &IUIAutomationElement, viewport: PxRect) -> Vec<PxRect> {
        let Ok(cache) = (unsafe { auto.CreateCacheRequest() }) else { return Vec::new() };
        unsafe {
            let _ = cache.AddProperty(UIA_BoundingRectanglePropertyId);
            let _ = cache.AddProperty(UIA_SelectionItemIsSelectedPropertyId);
        }
        let Ok(cond) = star_uia::item_condition(auto) else { return Vec::new() };
        let found = unsafe { element.FindAllBuildCache(TreeScope_Children, &cond, &cache) };
        let mut array = match found {
            Ok(array) => array,
            Err(_) => return Vec::new(),
        };
        let mut count = unsafe { array.Length() }.unwrap_or(0);
        if count == 0 {
            if let Ok(deeper) = unsafe { element.FindAllBuildCache(TreeScope_Descendants, &cond, &cache) } {
                count = unsafe { deeper.Length() }.unwrap_or(0);
                array = deeper;
            }
        }
        let mut rows = Vec::new();
        for index in 0..count {
            if rows.len() >= 400 {
                break;
            }
            let Ok(item) = (unsafe { array.GetElement(index) }) else { continue };
            if !item_selected(&item) {
                continue;
            }
            let cached = unsafe { item.CachedBoundingRectangle() }.map(rect_px).unwrap_or(PxRect { left: 0, top: 0, right: 0, bottom: 0 });
            let mut rect = cached;
            if !on_screen(rect, viewport) {
                if let Ok(live) = unsafe { item.CurrentBoundingRectangle() } {
                    let live_rect = rect_px(live);
                    if on_screen(live_rect, viewport) {
                        rect = live_rect;
                    }
                }
            }
            if on_screen(rect, viewport) {
                rows.push(rect);
            }
        }
        rows
    }

    fn item_selected(item: &IUIAutomationElement) -> bool {
        match property_flag(item, true) {
            Some(on) => on,
            None => property_flag(item, false).unwrap_or(false),
        }
    }

    fn property_flag(item: &IUIAutomationElement, cached: bool) -> Option<bool> {
        let read = unsafe {
            if cached {
                item.GetCachedPropertyValue(UIA_SelectionItemIsSelectedPropertyId)
            } else {
                item.GetCurrentPropertyValue(UIA_SelectionItemIsSelectedPropertyId)
            }
        };
        let Ok(mut value) = read else { return None };
        let flag = variant_flag(&value);
        unsafe { let _ = VariantClear(&mut value); }
        flag
    }

    fn variant_flag(variant: &VARIANT) -> Option<bool> {
        unsafe {
            let bytes = variant as *const VARIANT as *const u8;
            let vt = (bytes as *const u16).read();
            if vt == 0 {
                return None;
            }
            if vt == VT_BOOL.0 {
                return Some(bytes.add(8).cast::<i16>().read() != 0);
            }
            if vt == VT_I4.0 {
                return Some(bytes.add(8).cast::<i32>().read() != 0);
            }
            None
        }
    }

    fn rect_px(rect: RECT) -> PxRect {
        PxRect { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom }
    }

    fn on_screen(rect: PxRect, viewport: PxRect) -> bool {
        if rect.width() < 2 || rect.height() < 2 || rect.left <= -20_000 || rect.top <= -20_000 {
            return false;
        }
        if viewport.width() < 2 || viewport.height() < 2 {
            return true;
        }
        intersect(rect, viewport).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> PxRect {
        PxRect { left, top, right, bottom }
    }

    #[test]
    fn remap_maps_background_to_fill_and_white_to_white() {
        assert_eq!(remap_pixel(0x202020, 0x202020, 0x165772), 0x165772);
        assert_eq!(remap_pixel(0xFFFFFF, 0x202020, 0x165772), 0xFFFFFF);
        assert_eq!(remap_pixel(0xDEDEDE, 0x202020, 0x165772), 0xDCE6EA);
        assert_eq!(remap_channel(16, 32, 22), 11);
        assert_eq!(remap_pixel(0xDE2020, 0x202020, 0x165772), 0xDC5772);
    }

    #[test]
    fn remap_is_not_safe_to_run_twice() {
        let once = remap_pixel(0xDEDEDE, 0x202020, 0x165772);
        assert_ne!(remap_pixel(once, 0x202020, 0x165772), once);
    }

    #[test]
    fn icon_pixels_keep_their_colour() {
        assert_eq!(mapped_rgb(0x202020, 0x202020, 0x165772, true), 0x165772);
        assert_eq!(mapped_rgb(0xE24B3A, 0x202020, 0x165772, true), 0xE24B3A);
        assert_eq!(mapped_rgb(0xDEDEDE, 0x202020, 0x165772, false), 0xDCE6EA);
    }

    #[test]
    fn guard_skips_a_row_windows_already_painted() {
        assert!(row_needs_recolour(true, 0x202020, 0x202020));
        assert!(!row_needs_recolour(true, 0x165772, 0x202020));
        assert!(!row_needs_recolour(false, 0x202020, 0x202020));
        assert_eq!(list_background(Some(0x202020), 0x111111), 0x202020);
        assert_eq!(list_background(Some(0xDEDEDE), 0x202020), 0x202020);
        assert_eq!(list_background(None, 0xFFFFFF), crate::DARK_LIST_BG);
    }

    #[test]
    fn clip_is_the_intersection_of_the_row_and_the_update() {
        let row = rect(0, 10, 200, 30);
        assert_eq!(intersect(row, rect(50, 0, 80, 100)), Some(rect(50, 10, 80, 30)));
        assert_eq!(intersect(row, rect(300, 0, 400, 40)), None);
        assert_eq!(intersect(row, rect(0, 10, 0, 30)), None);
        let (x, y) = guard_point(row);
        assert_eq!((x, y), (198, 11));
        assert!(row.contains(x, y));
    }

    #[test]
    fn bar_width_is_three_dip() {
        assert_eq!(bar_px(96), 3);
        assert_eq!(bar_px(144), 4);
        assert_eq!(bar_px(192), 6);
        assert_eq!(bar_px(0), 3);
    }

    #[test]
    fn focus_is_the_active_app_and_the_active_pane() {
        assert!(focus_state(true, true));
        assert!(!focus_state(false, true));
        assert!(!focus_state(true, false));
    }

    #[test]
    fn details_row_uses_the_list_width_and_icon_view_keeps_the_item() {
        let client = rect(0, 0, 400, 300);
        let viewport = rect(0, 0, 380, 300);
        let item = rect(8, 40, 360, 62);
        let details = place_row(item, client, viewport, 4, 16, 96).unwrap();
        assert_eq!(details.rect, rect(0, 40, 380, 62));
        assert_eq!(details.icon_end, 8 + 16 + 8);
        assert!(details.icon_box.is_none());
        let icon = place_row(item, client, viewport, 1, 48, 96).unwrap();
        assert_eq!(icon.rect, item);
        assert_eq!(icon.icon_end, item.left);
        assert!(icon.icon_box.is_some());
    }

    #[test]
    fn paint_keeps_text_light_draws_the_bar_and_skips_the_clip() {
        let row = PaintRow { rect: rect(0, 0, 4, 1), icon_end: 1, icon_box: None };
        let paint = PaintIn { row: &row, bg: 0x202020, fill: 0x165772, bar: 0x0A9BD6, bar_w: 0 };
        assert_eq!(colour_at(0x202020, 0, 0, &paint, true), Some(0x165772));
        assert_eq!(colour_at(0xE24B3A, 0, 0, &paint, true), Some(0xE24B3A));
        assert_eq!(colour_at(0xDEDEDE, 2, 0, &paint, true), Some(0xDCE6EA));
        assert_eq!(colour_at(0xDEDEDE, 3, 0, &paint, false), None);
        let barred = PaintIn { bar_w: 3, ..paint };
        assert_eq!(colour_at(0xE24B3A, 0, 0, &barred, true), Some(0x0A9BD6));
        assert_eq!(colour_at(0xDEDEDE, 3, 0, &barred, true), Some(0xDCE6EA));
        let mut bgra = [0x20u8, 0x20, 0x20, 0xFF];
        assert_eq!(load_bgra(&bgra), 0x202020);
        store_bgra(&mut bgra, 0x165772);
        assert_eq!(bgra, [0x72, 0x57, 0x16, 0xFF]);
    }

    #[test]
    fn extend_click_is_ctrl_or_shift_and_bounds_cover_the_rows() {
        assert!(!extend_click(0));
        assert!(!extend_click(MK_LBUTTON.0 as u32));
        assert!(extend_click(MK_CONTROL.0 as u32));
        assert!(extend_click(MK_SHIFT.0 as u32 | MK_LBUTTON.0 as u32));
        assert_eq!(bounds_of(&[]), None);
        assert_eq!(bounds_of(&[rect(0, 10, 0, 30)]), None);
        assert_eq!(bounds_of(&[rect(8, 40, 100, 62), rect(4, 10, 80, 30)]), Some(rect(4, 10, 100, 62)));
    }

    #[test]
    fn selecting_a_then_clicking_b_does_not_start_rename_in_dark_or_light() {
        assert!(!commit_shell_selection_on_mouse_down());
        for dark in [false, true] {
            assert!(
                !hosted_click_starts_rename(false, dark),
                "clicking B after A only selects B (dark={dark})"
            );
        }
    }

    #[test]
    fn slow_second_click_on_already_selected_b_still_starts_rename() {
        for dark in [false, true] {
            assert!(hosted_click_starts_rename(true, dark), "dark={dark}");
        }
    }

    #[test]
    fn hover_hit_is_the_selected_row_under_the_pointer() {
        let rows = [
            PaintRow { rect: rect(0, 0, 100, 20), icon_end: 24, icon_box: None },
            PaintRow { rect: rect(0, 20, 100, 40), icon_end: 24, icon_box: None },
        ];
        assert_eq!(row_at(&rows, 10, 25), Some(1));
        assert_eq!(row_at(&rows, 10, 40), None);
        assert_eq!(crate::dark_list_sel(true, true, crate::ACCENT).fill, 0x146484);
        assert_eq!(crate::dark_list_sel(false, false, crate::ACCENT).fill, 0x45484E);
    }
}
