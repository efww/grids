//! One `MaguroNativeList` child per pane. Created the first time that pane
//! shows an ordinary folder with the native list switched on.
//!
//! The UI thread never calls `FindFirstFile` or builds sort keys. A posted
//! message only means "drain the slot". A stale generation is ignored.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::UI::Controls::SetScrollInfo;

use crate::imports::*;
use windows::Win32::Storage::FileSystem::{GetFileAttributesW, FILE_ATTRIBUTE_DIRECTORY, INVALID_FILE_ATTRIBUTES};
use windows::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, CPS_CANCEL, CPS_COMPLETE, GCS_COMPSTR, GCS_RESULTSTR, HIMC, ImmGetCandidateWindow, ImmGetCompositionStringW, ImmGetContext, ImmGetDefaultIMEWnd, ImmNotifyIME, ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionStringW, ImmSetCompositionWindow, NI_COMPOSITIONSTR, SCS_SETSTR,
};
use windows::Win32::Foundation::{FreeLibrary, HINSTANCE};
use windows::Win32::System::LibraryLoader::LoadLibraryW;
use windows::Win32::UI::Controls::{
    EDITBALLOONTIP, EM_HIDEBALLOONTIP, EM_REPLACESEL, EM_SHOWBALLOONTIP, TOOLTIPS_CLASSW, TTF_ABSOLUTE, TTF_TRACK, TTF_TRANSPARENT, TTI_ERROR, TTM_ADDTOOLW, TTM_ENUMTOOLSW, TTM_GETTEXTW,
    TTM_TRACKACTIVATE, TTM_TRACKPOSITION, TTS_ALWAYSTIP, TTS_BALLOON, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, LoadStringW, MsgWaitForMultipleObjects, PeekMessageW, TranslateMessage, MSG, PM_NOREMOVE, PM_REMOVE, QS_PAINT, QS_POSTMESSAGE};
use windows::core::PWSTR;
use crate::pane::native::enumerate::{EnumError, EnumSlot, Generation, Kind, ListingRequest, Phase, ReadLimits, StreamTiming};
use crate::pane::native::icons::{self, IconState, RowAsk, WM_NATIVE_ICON};
use crate::pane::native::thumbs::{self, ThumbAsk, ThumbState, WM_NATIVE_THUMB};
use crate::pane::native::format::{format_filetime, format_size};
use crate::pane::native::kind::{self, list_kind, ListKind};
use crate::pane::native::grid::{self, Mode};
use crate::pane::native::group::{self, Flow, GroupKey, GroupSpec, Place, SlotKey};
use crate::pane::native::layout::{
    self, anchor_row, autofit_span, band_clear_rect, clamp_hscroll, clamp_top, hit_shown, hit_test, hover_paint_rows, invalidate_rects, list_colors_accent, metrics, next_sort, page_rows, partial_band_clips, row_invalidate_rect, row_look, row_style, selection_is_live,
    rows_touching, scroll_paint, shown_width, update_covers_most, visible_band, wheel_delta_rows, wheel_rows, BlitBand, FullReason, Hit, PxRect, ScrollBox, ScrollPaint,
};
use crate::pane::native::snap;
use crate::pane::native::model::{request_model, Column, ListModel, ModelRequest, ModelSlot, SortSpec};
use crate::pane::native::paint::{Frame, GroupHeaderPaint, Renderer, RowPaint};
use crate::pane::native::open;
use crate::pane::native::route::{self, shown_rows, Gesture, HiddenRule, Route};
use crate::pane::native::select::{self, Effect, Mods};
use crate::pane::native::counters;
use crate::pane::native::delta;
use crate::pane::native::timing;
use crate::pane::native::watch;

const WM_NATIVE_ENUM: u32 = WM_APP + 140;
const WM_NATIVE_MODEL: u32 = WM_APP + 141;
const CLASS: &str = "MaguroNativeList";

struct Inflight {
    ptr: usize,
    sort: SortSpec,
    filter: String,
    show_ext: bool,
}

struct ColDrag {
    index: usize,
    origin_x: i32,
    origin_w: i32,
}

/// Header reorder. `snapshot` is the order at mouse down. A short click never sets `active`.
struct ReorderDrag {
    column: Column,
    from: usize,
    origin_x: i32,
    origin_y: i32,
    active: bool,
    snapshot: Vec<Column>,
}

/// Rubber-band autoscroll. One-shot: killed in the timer, armed again only
/// while the button is still down.
const BAND_TIMER: usize = 0x5E1;
/// Slow-click rename. One-shot: killed in the handler and on every cancel.
const RENAME_TIMER: usize = 0x5E2;
/// Invalid-character balloon. One-shot: killed when the tip hides.
const TIP_TIMER: usize = 0x5E3;
/// OLE drag autoscroll. One-shot: killed in the handler, on leave, and on drop.
const DRAG_SCROLL_TIMER: usize = 0x5E4;
/// Bring a Properties sheet forward. One-shot: the shell creates it after the call returns.
const PROPS_TIMER: usize = 0x5E5;

/// Screen point of an OLE drag over this list, and when it entered a scroll band.
struct DragScroll {
    screen_x: i32,
    screen_y: i32,
    key: u32,
    allowed: u32,
    since: Option<std::time::Instant>,
}

/// Left press captured before the click changes selection. Mouse up decides.
struct RenameDown {
    x: i32,
    y: i32,
    id: u32,
    part: super::rename_click::Part,
    was_single_selected_focused: bool,
    pane_was_active: bool,
    list_had_focus: bool,
    ctrl: bool,
    shift: bool,
    alt: bool,
}

/// Snapshot taken when the rename timer is armed. The timer starts the edit
/// only while this is still true.
struct RenameWait {
    id: u32,
    focus: usize,
    top: usize,
    scroll_x: i32,
    scroll_y: i32,
    path: String,
    pane: usize,
}

struct State {
    pane: usize,
    path: String,
    generation: Generation,
    enum_slot: Arc<EnumSlot>,
    model_slot: Arc<ModelSlot>,
    sort: SortSpec,
    filter: String,
    hidden: HiddenRule,
    /// `a.s.ext`. Display names are rebuilt when this changes.
    show_ext: bool,
    model: Option<ListModel>,
    rows: Vec<u32>,
    anchor: Option<u32>,
    focus: usize,
    hover: Option<usize>,
    top: usize,
    scroll_x: i32,
    widths: [i32; 4],
    /// Visible columns in on-screen order. Empty is treated as every column.
    shown: Vec<Column>,
    /// Mode and icon from the snap just applied. Cleared when the user changes the view,
    /// so the shell pair is what gets stored.
    echo_mode: Option<(i32, i32)>,
    /// A header drag finished. The next remember merges widths into the stored column string.
    columns_dirty: bool,
    /// A header click changed the sort.
    sort_dirty: bool,
    /// Stored group text this list cannot draw. Echoed so a poll does not clear it.
    group_echo: Option<String>,
    drag: Option<ColDrag>,
    /// Header cell pressed. Becomes a column reorder once the pointer passes the drag threshold.
    reorder: Option<ReorderDrag>,
    wheel: i32,
    /// Selected listing indexes. Focus stays in `focus` (a view index).
    sel: select::Selection,
    /// Type-to-find prefix. Reset about a second after the last character.
    finder: super::keys::Finder,
    pointer: select::Pointer,
    /// Selection at mouse-down, so a Ctrl marquee can toggle back.
    band_base: select::Selection,
    band_at: Option<std::time::Instant>,
    /// Last marquee rectangle, so the next move can invalidate the union.
    band_drawn: Option<select::Rect>,
    failed: bool,
    complete: bool,
    /// A complete snapshot has arrived. `complete` waits until that snapshot is applied.
    listing_done: bool,
    /// A model or a failure has been applied for this navigation. The first sort
    /// may skip type names. The next one fills them. This is not a timing-file flag.
    saw_first: bool,
    timed_complete: bool,
    timed_draw: bool,
    painted_rows: bool,
    t0: u64,
    inflight: Option<Inflight>,
    pending: bool,
    /// Newest directory snapshot waiting for a sort. The model keeps the previous one.
    queued: Option<std::sync::Arc<crate::pane::native::enumerate::Listing>>,
    renderer: Option<Renderer>,
    dpi: i32,
    /// Why the next paint was asked for. Empty means the system uncovered the window.
    paint_why: &'static str,
    /// Scroll, resize, theme, data, or a large region. The next paint draws every visible row.
    paint_all: bool,
    /// Pixel shift of the body for the next paint. Positive moves existing pixels up.
    blit_dy: Option<i32>,
    /// Bumped on each navigation so a stale icon result is ignored.
    icon_gen: u64,
    /// `top / page`. Moving a viewport starts a new bitmap generation.
    icon_epoch: u64,
    icons_timed: bool,
    thumbs_timed: bool,
    icon_force: bool,
    /// Last scheduled prefetch window: start, end, generation, pixel size.
    icon_span: (u32, u32, u64, u32),
    /// Details, or one of the four icon sizes. Kept for this pane until the session ends.
    view: Mode,
    /// Leftover Ctrl+wheel delta, in the same units as a notch of 120.
    mode_carry: i32,
    /// Group by. None keeps the flat list. The choice stays for this pane.
    group: GroupSpec,
    /// Collapsed bands, keyed by group kind and band id. Survives sort and view changes.
    collapsed: HashSet<String>,
    flow: Flow,
    /// Icon-view scroll in pixels when grouped. Details uses `top` as a visual row.
    scroll_y: i32,
    hot_group: Option<usize>,
    /// Last group-index build, microseconds.
    group_us: u64,
    /// Strips a grouped icon blit did not fully contain.
    pending_partials: Vec<PxRect>,
    /// Cells that held an item and do not after the count dropped. The next paint fills them and draws no item.
    pending_clear: Vec<PxRect>,
    /// Bumped when the row list or the names behind it are replaced, so icon pitches rebuild.
    layout_epoch: u64,
    /// Icon row pitches for the current width, DPI, and names. The estimate is not measured again while scrolling.
    row_cache: RefCell<Option<(RowKey, Rc<grid::Rows>)>>,
    /// Focus and scroll for the folder that is about to appear.
    recall: Option<open::Recall>,
    /// What the last button-down hit, so a header double-click cannot open a row.
    down: Option<open::Press>,
    /// Rows a double-click should open. Captured on the way down, after that
    /// click's selection change and before mouse-up collapses a multi-selection.
    /// View indexes, primary first. The hosted list still has this set when the
    /// default command runs.
    held_open: Option<Vec<usize>>,
    /// Right button is down. Mouse up opens the shell menu unless the pointer dragged.
    right: Option<RightPress>,
    /// This listing is the undo of a failed open. A second failure stays put.
    no_revert: bool,
    /// Directory watch for the folder this pane is showing.
    watch: watch::PaneWatch,
    /// Folder row under a drop. Selection is separate and is not changed.
    drop_hot: Option<usize>,
    /// AskDrop registration while this list is showing.
    drop_target: Option<IDropTarget>,
    /// Files seen on DragEnter, so DragOver does not read the object again.
    drop_sources: Vec<String>,
    /// OLE drag over this list. Cleared on leave, drop, hide, and folder change.
    drag_scroll: Option<DragScroll>,
    /// The drag-scroll one-shot is armed. A later DragOver must not reset it.
    drag_armed: bool,
    /// Bumped on each drag scroll so the drop target cannot reuse a stale row.
    drop_epoch: u64,
    /// This left press, captured before it changes the selection.
    rename_down: Option<RenameDown>,
    /// Armed slow-click. The timer is one-shot.
    rename_wait: Option<RenameWait>,
}

impl State {
    fn new(pane: usize, dpi: i32) -> Self {
        Self {
            pane,
            path: String::new(),
            generation: Generation::new(),
            enum_slot: Arc::new(EnumSlot::new()),
            model_slot: Arc::new(ModelSlot::new()),
            sort: SortSpec::default(),
            filter: String::new(),
            hidden: HiddenRule { hidden: false, super_hidden: false },
            show_ext: true,
            model: None,
            rows: Vec::new(),
            anchor: None,
            focus: 0,
            hover: None,
            top: 0,
            scroll_x: 0,
            widths: layout::default_widths(dpi),
            shown: layout::COLUMNS.to_vec(),
            echo_mode: None,
            columns_dirty: false,
            sort_dirty: false,
            group_echo: None,
            drag: None,
            reorder: None,
            wheel: 0,
            sel: select::Selection::new(),
            finder: super::keys::Finder::default(),
            pointer: select::Pointer::new(),
            band_base: select::Selection::new(),
            band_at: None,
            band_drawn: None,
            failed: false,
            complete: false,
            listing_done: false,
            saw_first: false,
            timed_complete: false,
            timed_draw: false,
            painted_rows: false,
            t0: 0,
            inflight: None,
            pending: false,
            queued: None,
            renderer: None,
            dpi,
            paint_why: "full",
            paint_all: true,
            blit_dy: None,
            icon_gen: 1,
            icon_epoch: 0,
            icons_timed: false,
            thumbs_timed: false,
            icon_force: true,
            icon_span: (0, 0, 0, 0),
            view: saved_mode(pane),
            mode_carry: 0,
            group: GroupSpec::default(),
            collapsed: HashSet::new(),
            flow: Flow::clear(),
            scroll_y: 0,
            hot_group: None,
            group_us: 0,
            pending_partials: Vec::new(),
            pending_clear: Vec::new(),
            layout_epoch: 0,
            row_cache: RefCell::new(None),
            recall: None,
            down: None,
            held_open: None,
            right: None,
            no_revert: false,
            watch: watch::PaneWatch::new(),
            drop_hot: None,
            drop_target: None,
            drop_sources: Vec::new(),
            drag_scroll: None,
            drag_armed: false,
            drop_epoch: 0,
            rename_down: None,
            rename_wait: None,
        }
    }

    fn grouped(&self) -> bool {
        self.group.grouped() && !self.flow.bands.is_empty()
    }

    fn icon(&self) -> bool {
        self.view.is_icon()
    }
}

fn saved_mode(pane: usize) -> Mode {
    crate::app(|a| {
        let (mode, icon) = a.s.views.get(pane).copied().unwrap_or((4, 16));
        grid::from_shell(mode, icon).unwrap_or(Mode::Details)
    })
}

fn with_state<R>(hwnd: HWND, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut State;
    if ptr.is_null() {
        None
    } else {
        Some(f(unsafe { &mut *ptr }))
    }
}

fn travels() -> &'static Mutex<Vec<open::Trail>> {
    static LOG: OnceLock<Mutex<Vec<open::Trail>>> = OnceLock::new();
    LOG.get_or_init(|| {
        let mut rows = Vec::with_capacity(crate::MAXP);
        for _ in 0..crate::MAXP {
            rows.push(open::Trail::default());
        }
        Mutex::new(rows)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    New,
    Back,
    Forward,
}

thread_local! {
    static HOW: Cell<u8> = const { Cell::new(0) };
    static FORCE_SHELL: Cell<bool> = const { Cell::new(false) };
    static RECALL: RefCell<Vec<Option<open::Recall>>> = const { RefCell::new(Vec::new()) };
    static QUIET: Cell<bool> = const { Cell::new(false) };
    static NO_REVERT: Cell<bool> = const { Cell::new(false) };
}

/// Panes that left the drawn list on purpose (list, tiles, content). A later
/// shell navigation must not pull those folders back onto the drawn list.
fn shell_hold_slot() -> &'static [std::sync::atomic::AtomicBool; crate::MAXP] {
    static SLOT: std::sync::OnceLock<Box<[std::sync::atomic::AtomicBool; crate::MAXP]>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| Box::new(std::array::from_fn(|_| std::sync::atomic::AtomicBool::new(false)))).as_ref()
}

pub(crate) fn shell_held(pane: usize) -> bool {
    pane < crate::MAXP && shell_hold_slot()[pane].load(std::sync::atomic::Ordering::Relaxed)
}

fn hold_shell(pane: usize) {
    if pane < crate::MAXP {
        shell_hold_slot()[pane].store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

fn clear_shell_hold(pane: usize) {
    if pane < crate::MAXP {
        shell_hold_slot()[pane].store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Select and scroll `name` once the next listing has rows.
pub(crate) fn arm_reveal(pane: usize, name: &str) {
    if name.is_empty() {
        return;
    }
    set_recall_pane(pane, open::Recall::reveal(name.to_string()));
}

pub(crate) fn clear_reveal(pane: usize) {
    clear_recall_pane(pane);
}

/// Hide the drawn list so a shell folder (zip, cab, This PC) can show.
/// This is not [`fallback`]: the folder was never one the drawn list claims.
pub(crate) unsafe fn yield_shell(pane: usize) {
    if !showing(pane) {
        return;
    }
    let host = crate::app(|a| {
        if let Some(p) = a.panes.get_mut(pane).and_then(|p| p.as_mut()) {
            p.list.set_native(false);
            p.hwnd
        } else {
            HWND::default()
        }
    });
    with_state(native_hwnd(pane), |st| {
        st.generation.bump();
        st.inflight = None;
        st.queued = None;
        st.watch.stop();
    });
    let list = native_hwnd(pane);
    if !list.0.is_null() {
        super::filedrop::revoke(list);
        let _ = ShowWindow(list, SW_HIDE);
    }
    if !host.0.is_null() {
        crate::layout_pane(host);
    }
}

fn set_how(how: How) {
    HOW.with(|cell| cell.set(how as u8));
}

fn take_how() -> How {
    match HOW.with(|cell| cell.replace(0)) {
        1 => How::Back,
        2 => How::Forward,
        _ => How::New,
    }
}

fn clear_how() {
    HOW.with(|cell| cell.set(0));
}

fn with_recall<T>(pane: usize, f: impl FnOnce(&mut Option<open::Recall>) -> T) -> Option<T> {
    if pane >= crate::MAXP {
        return None;
    }
    RECALL.with(|cell| {
        let mut slots = cell.borrow_mut();
        if slots.len() <= pane {
            slots.resize(pane + 1, None);
        }
        Some(f(&mut slots[pane]))
    })
}

fn set_recall_pane(pane: usize, recall: open::Recall) {
    with_recall(pane, |slot| *slot = Some(recall));
}

fn take_recall_pane(pane: usize) -> Option<open::Recall> {
    with_recall(pane, |slot| slot.take()).flatten()
}

fn clear_recall_pane(pane: usize) {
    with_recall(pane, |slot| *slot = None);
}

fn snapshot_place(pane: usize) -> open::Place {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| open::Place {
        path: st.path.clone(),
        focus: focus_name_of(st),
        top: st.top,
        scroll_x: st.scroll_x,
        scroll_y: st.scroll_y,
    })
    .unwrap_or_default()
}

fn focus_name_of(st: &State) -> String {
    if st.rows.is_empty() {
        return String::new();
    }
    st.model.as_ref().and_then(|model| st.rows.get(st.focus).and_then(|&index| model.listing().name(index as usize))).unwrap_or_default()
}

pub(crate) fn wants_native(path: &str) -> bool {
    if FORCE_SHELL.with(|cell| cell.get()) {
        return false;
    }
    list_kind(crate::settings::native_list(), path) == ListKind::Native
}

pub(crate) fn showing(pane: usize) -> bool {
    crate::app(|a| a.panes.get(pane).and_then(|p| p.as_ref()).is_some_and(|p| p.list.is_native()))
}

pub(crate) fn row_count(pane: usize) -> i32 {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| st.rows.len() as i32).unwrap_or(0)
}

/// Selected rows in the current view. `None` when this pane has no drawn list.
pub(crate) fn selected_count(pane: usize) -> Option<i32> {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| st.sel.count_order(&st.rows) as i32)
}

pub(crate) fn selected_focus(pane: usize) -> Option<i32> {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| if st.rows.is_empty() { -1 } else { st.focus as i32 })
}

pub(crate) fn selected_total(pane: usize) -> Option<i32> {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| st.rows.len() as i32)
}

pub(crate) fn selected_folder(pane: usize) -> Option<String> {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| st.path.clone())
}

/// `(path, is_dir)` for the selected rows, in display order, up to `limit`.
pub(crate) fn selected_paths(pane: usize, limit: usize) -> Option<Vec<(String, bool)>> {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| {
        let mut out = Vec::new();
        for (view, id) in st.rows.iter().copied().enumerate() {
            if out.len() >= limit {
                break;
            }
            if st.sel.contains(id) {
                if let Some(item) = child_path(st, view) {
                    out.push(item);
                }
            }
        }
        out
    })
}

pub(crate) fn selected_child(pane: usize, index: i32) -> Option<(String, bool)> {
    if index < 0 {
        return None;
    }
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| child_path(st, index as usize))?
}

/// One selected row's path, directory bit, and the size the listing already has.
/// `bytes` is the logical size for a file and 0 for a directory. Nothing here
/// opens the file, so a cloud placeholder is not downloaded.
pub(crate) struct ListedSize {
    pub path: String,
    pub folder: bool,
    pub bytes: u64,
}

/// Selection the status line reads. `rows` is at most 10,000, in display order.
pub(crate) struct StatusSnap {
    pub total: i32,
    pub selected: i32,
    pub focus: i32,
    pub stamp: u64,
    pub rows: Vec<ListedSize>,
    pub truncated: bool,
}

const STATUS_CAP: usize = 10_000;

pub(crate) fn status_snap(pane: usize) -> StatusSnap {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| {
        let total = st.rows.len() as i32;
        let selected = st.sel.count_order(&st.rows) as i32;
        let focus = if st.rows.is_empty() { -1 } else { st.focus.min(st.rows.len() - 1) as i32 };
        let stamp = st.sel.stamp();
        let mut rows = Vec::new();
        let mut truncated = selected > STATUS_CAP as i32;
        if selected > 0 {
            for (view, id) in st.rows.iter().copied().enumerate() {
                if !st.sel.contains(id) {
                    continue;
                }
                if rows.len() >= STATUS_CAP {
                    truncated = true;
                    break;
                }
                match listed_size(st, view) {
                    Some(row) => rows.push(row),
                    None => truncated = true,
                }
            }
        }
        StatusSnap { total, selected, focus, stamp, rows, truncated }
    })
    .unwrap_or(StatusSnap { total: 0, selected: 0, focus: -1, stamp: 0, rows: Vec::new(), truncated: false })
}

/// `(path, display name)` of the focused row. `None` when the list is empty.
pub(crate) fn focused_names(pane: usize) -> Option<(String, String)> {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| {
        if st.rows.is_empty() {
            return None;
        }
        label_of(st, st.focus.min(st.rows.len() - 1))
    })?
}

pub(crate) fn label_at(pane: usize, index: i32) -> Option<(String, String)> {
    if index < 0 {
        return None;
    }
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| label_of(st, index as usize))?
}

/// Select and focus the row whose name is the last part of `path`.
pub(crate) fn select_parsing_name(pane: usize, path: &str) -> bool {
    let name = path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("");
    if name.is_empty() {
        return false;
    }
    let hwnd = native_hwnd(pane);
    let Some(index) = with_state(hwnd, |st| find_name(st, name)) else { return false };
    let Some(index) = index else { return false };
    select_view_flags(pane, index as i32, select::F_SELECT | select::F_OTHERS | select::F_VISIBLE | select::F_FOCUS)
}

pub(crate) fn selected_neighbour(pane: usize, cur: i32, prev: bool) -> Option<i32> {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| {
        let count = st.rows.len() as i32;
        if count == 0 {
            return -1;
        }
        let cur = if cur < 0 { if prev { count } else { -1 } } else { cur };
        if prev { (cur - 1).max(0) } else { (cur + 1).min(count - 1) }
    })
}

/// `SelectItem` flags. See [`select::F_SELECT`].
pub(crate) fn select_view_flags(pane: usize, index: i32, flags: u32) -> bool {
    let hwnd = native_hwnd(pane);
    interrupt_rename(hwnd, super::rename_click::Interrupt::SelectionChanged);
    let rows = with_state(hwnd, |st| {
        if index < 0 || index as usize >= st.rows.len() {
            return None;
        }
        let view = index as usize;
        let id = st.rows[view];
        let before = st.sel.clone();
        let len = listing_len(st);
        if flags & select::F_OTHERS != 0 {
            st.sel.clear();
        }
        if flags & select::F_SELECT != 0 {
            st.sel.set_on(len, id);
        } else if flags == 0 {
            st.sel.set_off(id);
        }
        if flags & select::F_FOCUS != 0 {
            st.focus = view;
        }
        if flags & select::F_VISIBLE != 0 {
            reveal_view(hwnd, st, view);
        }
        Some(diff_tokens(hwnd, st, &before))
    });
    let Some(Some(rows)) = rows else { return false };
    invalidate_rows(hwnd, &rows, "select");
    refresh_chrome(hwnd);
    true
}

fn reveal_view(hwnd: HWND, st: &mut State, view: usize) {
    let page = body_page(hwnd, st.dpi);
    if st.grouped() {
        ensure_flow(hwnd, st);
        if st.icon() {
            let g = icon_geom(hwnd, st);
            st.scroll_y = st.flow.reveal_scroll(view, st.scroll_y, g.body_h);
        } else {
            let visual = st.flow.detail_row_of_item(view).unwrap_or(0);
            let m = metrics(st.dpi);
            let gh = st.flow.detail_group_h(m.row_h);
            st.top = st.flow.detail_reveal(visual, st.top, detail_body(hwnd, st), m.row_h, gh);
        }
    } else if st.icon() {
        let g = icon_geom(hwnd, st);
        st.top = g.rows.reveal_item(view, st.top, g.body_h);
    } else {
        st.top = layout::reveal(view, st.top, page, st.rows.len());
    }
}

fn selected_names(st: &State, limit: usize) -> Vec<String> {
    let Some(model) = st.model.as_ref() else { return Vec::new() };
    let listing = model.listing();
    let mut out = Vec::new();
    for id in &st.rows {
        if out.len() >= limit {
            break;
        }
        if st.sel.contains(*id) {
            if let Some(name) = listing.name(*id as usize) {
                out.push(name);
            }
        }
    }
    out
}

fn anchor_view(st: &State) -> Option<usize> {
    let id = st.sel.anchor()?;
    st.rows.iter().position(|row| *row == id)
}

fn anchor_name(st: &State) -> Option<String> {
    let id = st.sel.anchor()?;
    st.model.as_ref()?.listing().name(id as usize)
}

fn native_hwnd(pane: usize) -> HWND {
    crate::app(|a| a.panes.get(pane).and_then(|p| p.as_ref()).map(|p| p.native_hwnd).unwrap_or_default())
}

pub(crate) fn captures(hwnd: HWND) -> bool {
    class_is_list(hwnd)
}

fn class_is_list(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    n > 0 && String::from_utf16_lossy(&buf[..n]) == CLASS
}

/// Back through the shared travel log. `false` leaves the Explorer log in charge.
pub(crate) unsafe fn go_back(pane: usize) -> bool {
    travel(pane, true)
}

pub(crate) unsafe fn go_forward(pane: usize) -> bool {
    travel(pane, false)
}

fn travel(pane: usize, back: bool) -> bool {
    // A zip, cab, or other shell folder owns Back and Forward. The drawn list's
    // log would skip that visit. `false` leaves the Explorer log in charge.
    if !crate::settings::native_list() || !showing(pane) || pane >= crate::MAXP {
        return false;
    }
    let dest = {
        let mut logs = travels().lock().unwrap_or_else(|err| err.into_inner());
        if back { open::pop_back(&mut logs[pane]) } else { open::pop_forward(&mut logs[pane]) }
    };
    let Some(dest) = dest else { return false };
    set_how(if back { How::Back } else { How::Forward });
    set_recall_pane(pane, open::Recall::restore(&dest));
    let ok = unsafe { crate::navigate(pane, &dest.path) };
    clear_how();
    if !ok {
        clear_recall_pane(pane);
        let mut logs = travels().lock().unwrap_or_else(|err| err.into_inner());
        if back { logs[pane].back.push(dest); } else { logs[pane].fwd.push(dest); }
    }
    ok
}

pub(crate) unsafe fn go_parent(pane: usize) -> bool {
    if !showing(pane) {
        return false;
    }
    let cur = crate::app(|a| a.s.paths.get(pane).cloned().unwrap_or_default());
    let plan = open::up_plan(&cur);
    let Some(parent) = plan.parent else { return true };
    if open::folder_stays(probe_folder(&parent)) {
        show_open_error();
        return true;
    }
    if let Some(name) = plan.focus {
        set_recall_pane(pane, open::Recall::reveal(name));
    }
    if !crate::navigate(pane, &parent) {
        clear_recall_pane(pane);
    }
    true
}

pub(crate) fn note_shell_arrival(pane: usize, path: &str) {
    if crate::settings::native_list() {
        note_arrival(pane, path);
    } else {
        let _ = take_how();
    }
}

fn note_arrival(pane: usize, path: &str) {
    if pane >= crate::MAXP {
        let _ = take_how();
        return;
    }
    let left = snapshot_place(pane);
    let mut logs = travels().lock().unwrap_or_else(|err| err.into_inner());
    let row = &mut logs[pane];
    if QUIET.with(|cell| cell.replace(false)) {
        let _ = take_how();
        row.cur = path.to_string();
        return;
    }
    let how = take_how();
    match how {
        How::Back => open::arrive_back(row, path, left),
        How::Forward => open::arrive_forward(row, path, left),
        How::New => open::arrive_new(row, path, left),
    }
}

pub(crate) unsafe fn open_folder(pane: usize, path: &str) -> windows::core::Result<()> {
    clear_shell_hold(pane);
    if timing::origin() == 0 {
        timing::begin(path);
    }
    let parent = crate::app(|a| a.panes.get(pane).and_then(|p| p.as_ref()).map(|p| p.hwnd).unwrap_or_default());
    if parent.0.is_null() {
        return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
    }
    let hwnd = ensure_window(parent, pane);
    if hwnd.0.is_null() {
        return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
    }
    // The window still shows the folder we are leaving, so the history entry
    // can keep that focus and scroll. A failed window does not record a visit.
    note_arrival(pane, path);
    timing::mark("arrival_done");
    timing::mark("window_ready");
    publish_folder(pane, path, hwnd);
    timing::mark("publish_done");
    // The worker starts before focus and before the shell browser is touched.
    // A cold SetFocus was about 50 ms, and the browser query is not on this path.
    defer_shell(true);
    let _release_shell = ShellDefer;
    crate::layout_pane(parent);
    timing::mark("layout_done");
    start_listing(hwnd, path);
    ensure_renderer(hwnd);
    pump_first_paint(hwnd);
    defer_shell(false);
    if client_box(hwnd).is_some() {
        crate::layout_pane(parent);
        let _ = SetFocus(Some(hwnd));
        timing::mark("focus_done");
    }
    unsafe { crate::marks_overlay::on_leaving(pane) };
    unsafe { crate::dark_sel::on_leaving(pane) };
    timing::mark("nav_return");
    Ok(())
}

thread_local! {
    static DEFER_SHELL: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn defer_shell(on: bool) {
    DEFER_SHELL.with(|cell| cell.set(on));
}

pub(crate) fn shell_deferred() -> bool {
    DEFER_SHELL.with(|cell| cell.get())
}

/// Create the drawn-list child and mark the pane native before the pane is sized.
/// The listing itself starts in [`open_folder`], once the rectangle exists.
pub(crate) unsafe fn prime_native(pane: usize) {
    let parent = crate::app(|a| a.panes.get(pane).and_then(|p| p.as_ref()).map(|p| p.hwnd).unwrap_or_default());
    if parent.0.is_null() {
        return;
    }
    let hwnd = ensure_window(parent, pane);
    if hwnd.0.is_null() {
        return;
    }
    crate::app(|a| {
        if let Some(p) = a.panes.get_mut(pane).and_then(|p| p.as_mut()) {
            p.native_hwnd = hwnd;
            p.list.set_native(true);
        }
    });
}

struct ShellDefer;

impl Drop for ShellDefer {
    fn drop(&mut self) {
        defer_shell(false);
    }
}

/// The pane is often given its real size after `open_folder` returns. Paint then,
/// so the first sized layout does not wait for the rest of startup.
pub(crate) fn paint_if_pending(hwnd: HWND) {
    let ready = with_state(hwnd, |st| st.saw_first && !st.painted_rows).unwrap_or(false);
    if ready {
        unsafe { let _ = UpdateWindow(hwnd); }
    }
}

unsafe fn ensure_window(parent: HWND, pane: usize) -> HWND {
    let existing = native_hwnd(pane);
    if !existing.0.is_null() && IsWindow(Some(existing)).as_bool() {
        return existing;
    }
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        windows::core::w!("MaguroNativeList"),
        windows::core::w!(""),
        WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_VSCROLL | WS_HSCROLL,
        0,
        0,
        0,
        0,
        Some(parent),
        None,
        None,
        Some(pane as *const usize as _),
    )
    .unwrap_or_default();
    if !hwnd.0.is_null() {
        crate::theme_hwnd(hwnd, crate::DARK_ON.load(std::sync::atomic::Ordering::Relaxed));
        crate::app(|a| {
            if let Some(p) = a.panes.get_mut(pane).and_then(|p| p.as_mut()) {
                p.native_hwnd = hwnd;
            }
        });
    }
    hwnd
}

fn publish_folder(pane: usize, path: &str, list: HWND) {
    let disp = crate::archive::display_path(path);
    let mut forked = false;
    let (host, ticket) = crate::app(|a| {
        if pane >= a.s.paths.len() {
            return (HWND::default(), None);
        }
        let old = std::mem::replace(&mut a.s.paths[pane], path.to_string());
        let old_hist = crate::archive::history_path(&old);
        let new_hist = crate::archive::history_path(path);
        if !new_hist.is_empty() && !old_hist.eq_ignore_ascii_case(&new_hist) {
            if old_hist.is_empty() {
                a.s.recent.retain(|item| !item.eq_ignore_ascii_case(&new_hist));
                a.s.recent.insert(0, new_hist);
                a.s.recent.truncate(crate::RECENT);
            } else {
                crate::visit(&mut a.s.recent, &old_hist, &new_hist);
            }
        }
        if !crate::pane::recent::same_dir(&old, path) {
            forked = a.s.fork_locked_nav(pane, &old, path);
        }
        let host = a.panes.get(pane).and_then(|p| p.as_ref()).map(|p| p.hwnd).unwrap_or_default();
        let mut ticket = None;
        if let Some(p) = a.panes.get_mut(pane).and_then(|p| p.as_mut()) {
            p.disp = disp.clone();
            p.native_hwnd = list;
            p.list.set_native(true);
            // Explorer navigation asked for this icon in `on_nav_impl`. A native folder
            // never browses, so the address pill stayed empty unless we ask here.
            // The same folder keeps an icon that already arrived.
            if !(crate::pane::recent::same_dir(&old, path) && p.icon >= 0) {
                p.icon = -1;
                p.ticket = crate::next_ticket(&crate::ICON_TICKET);
                ticket = Some(p.ticket);
            }
            p.nav_busy = false;
        }
        (host, ticket)
    });
    if host.0.is_null() {
        return;
    }
    if let Some(ticket) = ticket {
        unsafe { crate::request_icon_path(host, ticket, path) };
    }
    unsafe {
        if let Ok(edit) = GetDlgItem(Some(host), crate::ID_EDIT) {
            let _ = SetWindowTextW(edit, &HSTRING::from(&disp));
        }
        crate::sync_addr(host);
        if let Ok(fav) = GetDlgItem(Some(host), crate::ID_FAV) {
            let _ = InvalidateRect(Some(fav), None, false);
        }
    }
    if forked || crate::app(|a| a.s.pane_strip_on(pane)) {
        unsafe { crate::repaint_pane_tabs(pane) };
    }
    crate::tabs_invalidate();
    unsafe { crate::note_save() };
    let place = crate::classify_ui(path);
    crate::pane_here(pane, path, place);
    unsafe { crate::find_retarget(pane) };
    let plan = crate::open_view_for(pane, path);
    apply_folder_view(pane, plan.mode, plan.icon, plan.columns.as_deref(), plan.group.as_deref());
    if crate::folderview::is_dirty() {
        unsafe { crate::note_folder_views() };
    }
}

fn start_listing(hwnd: HWND, path: &str) {
    timing::mark("listing_start");
    let show_ext = crate::app(|a| a.s.ext);
    let pane_for_recall = with_state(hwnd, |st| st.pane).unwrap_or(crate::MAXP);
    let recall = take_recall_pane(pane_for_recall).or_else(|| kept_recall(hwnd, path));
    let no_revert = NO_REVERT.with(|cell| cell.replace(false));
    let mut job = None;
    with_state(hwnd, |st| {
        let same = st.path.eq_ignore_ascii_case(path);
        st.recall = recall;
        st.no_revert = no_revert;
        if !same {
            drop_rename_for(st, hwnd, super::rename_click::Interrupt::FolderChanged);
            st.anchor = None;
            st.top = 0;
            st.wheel = 0;
            st.focus = 0;
            st.scroll_x = 0;
            st.hover = None;
            st.rows.clear();
            st.flow = Flow::clear();
            st.scroll_y = 0;
            st.hot_group = None;
            st.model = None;
            st.sel = select::Selection::new();
            st.pointer = select::Pointer::new();
            st.band_base = select::Selection::new();
            st.band_at = None;
            st.band_drawn = None;
            kill_band_timer(hwnd);
            st.drag_scroll = None;
            st.drag_armed = false;
            st.drop_epoch = st.drop_epoch.wrapping_add(1);
            kill_drag_timer_raw(hwnd);
            let _ = super::drag_scroll::stops(super::drag_scroll::Stop::FolderChanged);
        }
        st.path = path.to_string();
        st.failed = false;
        st.complete = false;
        st.listing_done = false;
        st.saw_first = false;
        st.timed_complete = false;
        st.timed_draw = false;
        st.painted_rows = false;
        st.icons_timed = false;
        st.thumbs_timed = false;
        st.icon_epoch = 0;
        st.icon_force = true;
        st.icon_span = (0, 0, 0, 0);
        st.icon_gen = st.icon_gen.wrapping_add(1).max(1);
        icons::retire(st.icon_gen);
        thumbs::retire(st.icon_gen);
        icons::bump_pixel_generation();
        thumbs::bump_generation();
        st.hidden = unsafe { HiddenRule { hidden: crate::hidden(), super_hidden: crate::super_hidden() } };
        st.show_ext = show_ext;
        st.filter = crate::filter_of(st.pane);
        st.inflight = None;
        st.pending = false;
        let generation = st.generation.bump();
        st.t0 = timing::origin();
        st.watch.restart(hwnd, path);
        job = Some(ListingRequest {
            dir: PathBuf::from(path),
            generation,
            token: st.generation.token(),
            hwnd: hwnd.0 as isize,
            msg: WM_NATIVE_ENUM,
            slot: Arc::clone(&st.enum_slot),
            timing: StreamTiming::standard(),
            limits: ReadLimits::standard(),
            t0: st.t0,
            #[cfg(test)]
            on_item: None,
        });
    });
    if let Some(job) = job {
        let _ = crate::pane::native::enumerate::request_listing(job);
        timing::mark("worker_spawned");
    }
    invalidate_full(hwnd, "data");
}

fn paint_colors() -> layout::ListColors {
    let dark = crate::DARK_ON.load(std::sync::atomic::Ordering::Relaxed);
    let accent = crate::app_try(|app| app.s.accent_now()).unwrap_or(crate::ACCENT);
    list_colors_accent(dark, accent)
}

fn ensure_renderer(hwnd: HWND) {
    let Some(rc) = client_box(hwnd) else { return };
    with_state(hwnd, |st| {
        if st.renderer.is_some() {
            return;
        }
        let colors = paint_colors();
        timing::mark("render_target_begin");
        st.renderer = Renderer::new(hwnd, st.dpi, &colors, rc.right as u32, rc.bottom as u32).ok();
        timing::mark("render_target_end");
    });
}

/// Dispatch only this list's enum, model, and paint messages until the first
/// sorted batch is applied, or until 200 ms. Other window messages stay queued.
unsafe fn pump_first_paint(hwnd: HWND) {
    let start = timing::now();
    loop {
        if with_state(hwnd, |st| st.saw_first).unwrap_or(true) {
            // UpdateWindow skips a window that was shown with SWP_NOREDRAW.
            // Invalidate and paint here, while this navigate is still on the clock.
            counters::note_invalidate();
            let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
                Some(hwnd),
                None,
                None,
                windows::Win32::Graphics::Gdi::RDW_INVALIDATE | windows::Win32::Graphics::Gdi::RDW_UPDATENOW,
            );
            timing::mark("first_pump_done");
            return;
        }
        if timing::elapsed_us(start, timing::now()) >= 200_000 {
            timing::mark("first_pump_timeout");
            return;
        }
        let mut msg = MSG::default();
        let got = PeekMessageW(&mut msg, Some(hwnd), WM_NATIVE_ENUM, WM_NATIVE_MODEL, PM_REMOVE).as_bool()
            || PeekMessageW(&mut msg, Some(hwnd), WM_PAINT, WM_PAINT, PM_REMOVE).as_bool();
        if got {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            continue;
        }
        let _ = MsgWaitForMultipleObjects(None, false, 10, QS_POSTMESSAGE | QS_PAINT);
    }
}

pub(crate) fn set_filter(pane: usize, spec: &str) {
    let hwnd = native_hwnd(pane);
    if hwnd.0.is_null() || !showing(pane) {
        return;
    }
    let mut kick = false;
    with_state(hwnd, |st| {
        if st.filter != spec {
            st.filter = spec.to_string();
            kick = true;
        }
    });
    if kick {
        kick_model(hwnd);
        invalidate_full(hwnd, "data");
    }
}

pub(crate) unsafe fn reload(pane: usize) {
    if !showing(pane) {
        return;
    }
    let (hwnd, path) = crate::app(|a| {
        let p = a.panes.get(pane).and_then(|p| p.as_ref());
        (p.map(|p| p.native_hwnd).unwrap_or_default(), a.s.paths.get(pane).cloned().unwrap_or_default())
    });
    if hwnd.0.is_null() || path.is_empty() {
        return;
    }
    timing::begin(&path);
    start_listing(hwnd, &path);
    ensure_renderer(hwnd);
    pump_first_paint(hwnd);
}

pub(crate) unsafe fn on_ext_changed() {
    let show = crate::app(|a| a.s.ext);
    let hwnds = crate::app(|a| a.panes.iter().flatten().filter(|p| p.list.is_native()).map(|p| p.native_hwnd).collect::<Vec<_>>());
    for hwnd in hwnds {
        with_state(hwnd, |st| st.show_ext = show);
        kick_model(hwnd);
        invalidate_full(hwnd, "data");
    }
}

pub(crate) unsafe fn on_hidden_changed() {
    let hidden = HiddenRule { hidden: crate::hidden(), super_hidden: crate::super_hidden() };
    let hwnds = crate::app(|a| a.panes.iter().flatten().filter(|p| p.list.is_native()).map(|p| p.native_hwnd).collect::<Vec<_>>());
    for hwnd in hwnds {
        with_state(hwnd, |st| {
            st.hidden = hidden;
            rebuild_rows(st);
            st.icons_timed = false;
            st.thumbs_timed = false;
            st.icon_force = true;
        });
        schedule_icons(hwnd);
        sync_bars(hwnd);
        invalidate_full(hwnd, "data");
    }
}

pub(crate) unsafe fn restyle_all() {
    let dark = crate::DARK_ON.load(std::sync::atomic::Ordering::Relaxed);
    let hwnds = crate::app(|a| a.panes.iter().flatten().map(|p| p.native_hwnd).filter(|h| !h.0.is_null()).collect::<Vec<_>>());
    for hwnd in hwnds {
        crate::theme_hwnd(hwnd, dark);
        with_state(hwnd, |st| st.renderer = None);
        invalidate_full(hwnd, "theme");
    }
}

thread_local! {
    /// Posted harness keys do not update `GetKeyState`. The key messages themselves do.
    static KEY_CTRL: Cell<bool> = const { Cell::new(false) };
    static KEY_SHIFT: Cell<bool> = const { Cell::new(false) };
    static KEY_ALT: Cell<bool> = const { Cell::new(false) };
    /// A chord this list handled. The character TranslateMessage posts for that
    /// key must not become type-to-find. Cleared on the next keydown.
    static EAT_CHAR: Cell<bool> = const { Cell::new(false) };
}

fn note_mod(vk: u16, down: bool) {
    if matches!(vk, x if x == VK_CONTROL.0 || x == VK_LCONTROL.0 || x == VK_RCONTROL.0) {
        KEY_CTRL.with(|cell| cell.set(down));
    }
    if matches!(vk, x if x == VK_SHIFT.0 || x == VK_LSHIFT.0 || x == VK_RSHIFT.0) {
        KEY_SHIFT.with(|cell| cell.set(down));
    }
    if matches!(vk, x if x == VK_MENU.0 || x == VK_LMENU.0 || x == VK_RMENU.0) {
        let event = if down { super::props::AltEvent::KeyDown } else { super::props::AltEvent::KeyUp };
        KEY_ALT.with(|cell| cell.set(super::props::tracked_alt_after(cell.get(), event)));
    }
}

/// Posted Ctrl, Shift, and Alt whose key-up never reached this list.
/// `GetKeyState` still reports a key that is physically down. Focus, capture
/// loss, and the Properties sheet drop the posted bits so a later Enter is
/// not Alt+Enter. The sheet takes the Alt key-up.
fn clear_tracked_mods(alt: super::props::AltEvent) {
    KEY_CTRL.with(|cell| cell.set(false));
    KEY_SHIFT.with(|cell| cell.set(false));
    KEY_ALT.with(|cell| cell.set(super::props::tracked_alt_after(cell.get(), alt)));
}

fn eat_char() {
    EAT_CHAR.with(|cell| cell.set(true));
}

fn take_eat_char() -> bool {
    EAT_CHAR.with(|cell| cell.replace(false))
}

pub(crate) unsafe fn on_key(msg: &crate::imports::MSG) -> bool {
    if !captures(msg.hwnd) {
        return false;
    }
    let vk = msg.wParam.0 as u16;
    EAT_CHAR.with(|cell| cell.set(false));
    note_mod(vk, true);
    let down = |key: u16| unsafe { GetKeyState(key as i32) } < 0;
    let ctrl = down(VK_CONTROL.0) || KEY_CTRL.with(|cell| cell.get());
    let alt = alt_is_down(msg.lParam.0);
    let shift = down(VK_SHIFT.0) || KEY_SHIFT.with(|cell| cell.get());
    let repeat = msg.lParam.0 & (1 << 30) != 0;
    dispatch_key(msg.hwnd, vk, ctrl, alt, shift, repeat)
}

/// Posted keys do not update `GetKeyState`. Bit 29 is the Alt context on
/// `WM_SYSKEYDOWN`. A posted Alt key is remembered by `note_mod`.
fn alt_is_down(lparam: isize) -> bool {
    let state = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
    let context = lparam & (1 << 29) != 0;
    let tracked = KEY_ALT.with(|cell| cell.get());
    super::props::alt_held(state, context, tracked)
}

fn dispatch_key(hwnd: HWND, vk: u16, ctrl: bool, alt: bool, shift: bool, repeat: bool) -> bool {
    let icon = with_state(hwnd, |st| st.icon()).unwrap_or(false);
    let banding = with_state(hwnd, |st| st.pointer.banding()).unwrap_or(false);
    // Letters return false so the app shortcut table sees them. F2, copy,
    // cut, paste, and delete are handled here and do not reach the hidden
    // Explorer list. F2 never falls back and never asks that view to edit.
    if crate::menu_is_open() {
        return true;
    }
    if !ctrl && !alt && !shift && vk == VK_ESCAPE.0 && cancel_header_reorder(hwnd) {
        return true;
    }
    if properties_chord(hwnd, vk, ctrl, alt, shift) {
        eat_char();
        if !repeat {
            open_properties(hwnd);
        }
        return true;
    }
    if undo_chord(hwnd, vk, ctrl, alt, shift) {
        return true;
    }
    if !super::keys::eat_keydown(vk, ctrl, alt, shift, icon, banding) {
        // Banding still owns Esc above. A live prefix is cleared first, and that
        // key does not also drop a cut. The next Esc can. Rename, drag, and the
        // filter edit keep the key.
        if !ctrl && !alt && !shift && !repeat && vk == VK_ESCAPE.0 && clear_prefix_on_esc(hwnd) {
            return true;
        }
        if !ctrl && !alt && !shift && !repeat && vk == VK_ESCAPE.0 && release_cut_on_esc(hwnd) {
            return true;
        }
        if let Some(gesture) = app_gesture(vk, ctrl, alt, shift) {
            if gesture == Gesture::Rename && route::route(gesture) == Route::Handle {
                return start_rename(hwnd, repeat);
            }
            if route::route(gesture) == Route::Handle {
                return clip_key(hwnd, gesture, shift, repeat);
            }
            let _ = route::leaves_to_app(gesture);
        }
        return false;
    }
    let key = VIRTUAL_KEY(vk);
    // Backspace is parent on this list. Alt+Left stays history, through the same
    // chord the Explorer list uses. A drive root and a UNC root stay put.
    if !ctrl && !alt && !shift && key == VK_BACK {
        if let Some(pane) = with_state(hwnd, |st| st.pane) {
            unsafe { go_parent(pane) };
        }
        return true;
    }
    if !ctrl && !alt && !shift && key == VK_ESCAPE {
        let _ = cancel_band(hwnd);
        return true;
    }
    if ctrl && !alt && !shift && key == VK_SPACE {
        if !repeat {
            toggle_focus(hwnd);
        }
        return true;
    }
    if ctrl && !alt && !shift && key == VK_A {
        if route::route(Gesture::SelectAll) == Route::Handle && !repeat {
            select_all(hwnd);
        }
        return true;
    }
    if !ctrl && !alt && key == VK_RETURN {
        if !repeat {
            activate_focused(hwnd);
        }
        return true;
    }
    if context_chord(vk, ctrl, alt, shift) {
        if !repeat {
            let _ = cancel_band(hwnd);
            open_key_menu(hwnd, shift, false);
        }
        return true;
    }
    if !icon && (key == VK_LEFT || key == VK_RIGHT) {
        let times = queued_repeats(hwnd, vk).max(1);
        let step = 48 * times as i32;
        hscroll_key(hwnd, if key == VK_LEFT { -step } else { step });
        return true;
    }
    let step = match key {
        VK_LEFT => super::keys::Step::Left,
        VK_RIGHT => super::keys::Step::Right,
        VK_UP => super::keys::Step::Up,
        VK_DOWN => super::keys::Step::Down,
        VK_PRIOR => super::keys::Step::PageUp,
        VK_NEXT => super::keys::Step::PageDown,
        VK_HOME => super::keys::Step::Home,
        VK_END => super::keys::Step::End,
        _ => return true,
    };
    let times = queued_repeats(hwnd, vk);
    if route::route(Gesture::Scroll) == Route::Handle {
        nudge(hwnd, step, super::keys::Mods::from_keys(ctrl, shift), times);
    }
    true
}

/// F2 on this list. One selected row opens the edit. Any other count beeps
/// inside [`begin_rename`] and leaves the list native. The key is consumed
/// either way, including a key repeat.
fn start_rename(hwnd: HWND, repeat: bool) -> bool {
    if !repeat {
        if let Some(pane) = with_state(hwnd, |st| st.pane) {
            begin_rename(pane);
        }
    }
    true
}

fn app_gesture(vk: u16, ctrl: bool, alt: bool, shift: bool) -> Option<Gesture> {
    let key = VIRTUAL_KEY(vk);
    if !ctrl && !alt && !shift && key == VK_F2 {
        return Some(Gesture::Rename);
    }
    if !ctrl && !alt && key == VK_DELETE {
        return Some(Gesture::Delete);
    }
    if ctrl && !alt && !shift {
        return match key {
            VK_C => Some(Gesture::Copy),
            VK_X => Some(Gesture::Cut),
            VK_V => Some(Gesture::Paste),
            _ => None,
        };
    }
    None
}

fn clip_key(hwnd: HWND, gesture: Gesture, shift: bool, repeat: bool) -> bool {
    // Before any shell call. Those calls can pump, and the 'c' in Ctrl+C
    // would otherwise become type-to-find.
    eat_char();
    match gesture {
        Gesture::Copy | Gesture::Cut => {
            if !repeat {
                copy_selection(hwnd, gesture == Gesture::Cut);
            }
            true
        }
        Gesture::Paste => {
            if let Some(pane) = with_state(hwnd, |st| st.pane) {
                let started = unsafe { crate::paste_key(repeat, || crate::try_paste(pane)) };
                if !started {
                    unsafe { let _ = MessageBeep(MB_ICONWARNING); }
                }
            }
            true
        }
        Gesture::Delete => {
            if !repeat {
                if let Some(pane) = with_state(hwnd, |st| st.pane) {
                    unsafe { crate::delete_selection(pane, shift) };
                }
            }
            true
        }
        _ => false,
    }
}

fn copy_selection(hwnd: HWND, cut: bool) {
    let started = std::time::Instant::now();
    let pack = with_state(hwnd, |st| {
        let paths: Vec<String> = selected_paths_of(st, 1_000_000).into_iter().map(|(path, _)| path).collect();
        (st.path.clone(), paths)
    });
    let Some((folder, paths)) = pack else {
        unsafe { let _ = MessageBeep(MB_ICONWARNING); }
        return;
    };
    let listed = started.elapsed().as_micros() as u64;
    if paths.is_empty() {
        unsafe { let _ = MessageBeep(MB_ICONWARNING); }
        return;
    }
    let placing = std::time::Instant::now();
    super::clip::begin_place();
    let ok = unsafe { super::clip::place(&folder, &paths, cut, hwnd) };
    super::clip::end_place();
    super::clip::note_times(listed, placing.elapsed().as_micros() as u64);
    if !ok {
        unsafe { let _ = MessageBeep(MB_ICONWARNING); }
        return;
    }
    apply_cut_diff();
}

/// Plain Alt+Enter. The shortcut table has no properties command. A chord
/// that table already owns is left for it. The rename edit, a drag, and a
/// live type-to-find prefix are not this key.
/// Ctrl+Z undoes the shell operation. Ctrl+Y redoes it. The rename edit, the
/// filter edit, a drag, and a live type-to-find prefix do not. A chord the
/// shortcut table already owns is left for that command.
fn undo_chord(hwnd: HWND, vk: u16, ctrl: bool, alt: bool, shift: bool) -> bool {
    let win = unsafe { GetKeyState(VK_LWIN.0 as i32) < 0 || GetKeyState(VK_RWIN.0 as i32) < 0 };
    let owned = crate::keys::lookup(vk, ctrl, shift, alt, win).is_some();
    let rename = rename_owns(hwnd);
    let filter = filter_focused(hwnd);
    let ole = super::drag::busy();
    let (drag, find) = with_state(hwnd, |st| {
        let now = super::keys::monotonic_ms();
        (st.pointer.dragging() || ole, st.finder.pending(now))
    })
    .unwrap_or((ole, false));
    let kind = super::undo::wants_undo(vk, ctrl, shift, alt, win, rename, filter, find, drag, owned);
    if let Some(kind) = kind {
        eat_char();
        run_shell_undo(hwnd, kind);
        return true;
    }
    if super::undo::swallow_gated(vk, ctrl, shift, alt, win, rename, filter, find, drag, owned)
        || (!owned && !rename && !filter && !find && !drag && super::undo::swallow_unbound(vk, ctrl, shift, alt, win))
    {
        eat_char();
        return true;
    }
    false
}

fn filter_focused(list: HWND) -> bool {
    let Some(pane) = with_state(list, |st| st.pane) else { return false };
    let focus = unsafe { GetFocus() };
    crate::pane_ctl(pane, crate::ID_FILTER) == Some(focus)
}

fn run_shell_undo(hwnd: HWND, kind: super::undo::UndoKind) {
    let Some(pane) = with_state(hwnd, |st| st.pane) else {
        return;
    };
    let owner = properties_owner(hwnd);
    let _ = unsafe { crate::pane::filelist::invoke_background_verb(pane, super::undo::verb_of(kind), owner) };
}

fn properties_chord(hwnd: HWND, vk: u16, ctrl: bool, alt: bool, shift: bool) -> bool {
    let win = unsafe { GetKeyState(VK_LWIN.0 as i32) < 0 || GetKeyState(VK_RWIN.0 as i32) < 0 };
    let owned = crate::keys::lookup(vk, ctrl, shift, alt, win).is_some();
    let rename = rename_owns(hwnd);
    let ole = super::drag::busy();
    let (drag, find) = with_state(hwnd, |st| {
        let now = super::keys::monotonic_ms();
        (st.pointer.dragging() || ole, st.finder.pending(now))
    })
    .unwrap_or((ole, false));
    super::props::wants_properties(vk, ctrl, alt, shift, rename, drag, find, owned)
}

/// One sheet for the selection, or for the current folder when nothing is
/// selected. Reads paths already in the listing. It does not stat them, so a
/// UNC folder is not probed before the shell call. The sheet is modeless.
fn open_properties(hwnd: HWND) {
    let pack = with_state(hwnd, |st| {
        let paths = selected_paths_of(st, super::props::SELECTION_CAP + 1).into_iter().map(|(path, _)| path).collect::<Vec<_>>();
        (paths, st.path.clone())
    });
    let Some((paths, folder)) = pack else {
        unsafe { let _ = MessageBeep(MB_ICONWARNING); }
        return;
    };
    let target = super::props::props_target(&paths, &folder);
    let owner = properties_owner(hwnd);
    let opened = show_properties(owner, &folder, &target);
    if opened {
        clear_tracked_mods(super::props::AltEvent::SheetOpened);
    }
    if !opened {
        unsafe { let _ = MessageBeep(MB_ICONWARNING); }
        return;
    }
    raise_properties(owner);
    unsafe { let _ = SetTimer(Some(hwnd), PROPS_TIMER, 80, None); }
}

fn properties_owner(hwnd: HWND) -> HWND {
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if root.0.is_null() { hwnd } else { root }
}

fn show_properties(owner: HWND, folder: &str, target: &super::props::Target) -> bool {
    unsafe {
        if !owner.0.is_null() {
            let _ = SetForegroundWindow(owner);
        }
        match target {
            super::props::Target::None => false,
            super::props::Target::One(path) | super::props::Target::Folder(path) => {
                SHObjectProperties(Some(owner), SHOP_FILEPATH, &HSTRING::from(path.as_str()), None).as_bool()
            }
            super::props::Target::Many(paths) => {
                let Some(held) = super::clip::shell_data(folder, paths, owner) else { return false };
                if SHMultiFileProperties(&held.data, 0).is_err() {
                    return false;
                }
                super::clip::keep_for_sheet(held);
                true
            }
        }
    }
}

/// The sheet belongs to the top-level window. It may appear a moment after
/// `SHObjectProperties` returns, so the timer tries once more.
fn raise_properties(owner: HWND) {
    if owner.0.is_null() {
        return;
    }
    unsafe {
        let popup = GetWindow(owner, GW_ENABLEDPOPUP).unwrap_or_default();
        if popup.0.is_null() || !IsWindow(Some(popup)).as_bool() {
            let _ = SetForegroundWindow(owner);
            return;
        }
        let _ = ShowWindow(popup, SW_SHOWNORMAL);
        let _ = SetWindowPos(popup, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(popup);
    }
}

fn selected_paths_of(st: &State, limit: usize) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for (view, id) in st.rows.iter().copied().enumerate() {
        if out.len() >= limit {
            break;
        }
        if st.sel.contains(id) {
            if let Some(item) = child_path(st, view) {
                out.push(item);
            }
        }
    }
    out
}

/// The clipboard changed. Repaint only the rows that joined or left the cut set.
pub(crate) fn on_clipboard() {
    apply_cut_diff();
}

fn esc_gate(hwnd: HWND) -> super::clip::EscGate {
    let now = super::keys::monotonic_ms();
    let (drag, find, band) = with_state(hwnd, |st| (st.pointer.dragging(), st.finder.pending(now), st.pointer.banding())).unwrap_or((false, false, false));
    super::clip::EscGate {
        rename: rename_owns(hwnd),
        drag: drag || super::drag::busy(),
        type_to_find: find,
        // The filter edit eats Esc in the app key table, and only while it is focused.
        // This list never sees that key, so the gate stays open on this path.
        filter: false,
        band,
    }
}

fn clear_prefix_on_esc(hwnd: HWND) -> bool {
    let now = super::keys::monotonic_ms();
    let (pending, drag, band) = with_state(hwnd, |st| (st.finder.pending(now), st.pointer.dragging(), st.pointer.banding())).unwrap_or((false, false, false));
    if !super::keys::esc_owns_prefix(pending, rename_owns(hwnd), drag || super::drag::busy(), filter_focused(hwnd), band) {
        return false;
    }
    with_state(hwnd, |st| st.finder.clear());
    true
}

fn release_cut_on_esc(hwnd: HWND) -> bool {
    if !super::clip::esc_clears_cut(esc_gate(hwnd)) {
        return false;
    }
    if !unsafe { super::clip::release_same_cut() } {
        return false;
    }
    apply_cut_diff();
    true
}

fn apply_cut_diff() {
    let Some(diff) = (unsafe { super::clip::pull() }) else { return };
    let changed = super::clip::affected(&diff.old, &diff.new);
    if changed.is_empty() {
        return;
    }
    let hwnds = crate::app(|app| {
        app.panes.iter().flatten().filter(|pane| pane.list.is_native() && !pane.native_hwnd.0.is_null()).map(|pane| pane.native_hwnd).collect::<Vec<_>>()
    });
    for hwnd in hwnds {
        let rows = with_state(hwnd, |st| cut_tokens(st, &changed)).unwrap_or_default();
        if !rows.is_empty() {
            invalidate_rows(hwnd, &rows, "cut");
        }
    }
}

fn cut_tokens(st: &State, paths: &std::collections::HashSet<String>) -> Vec<Option<usize>> {
    let mut rows = Vec::new();
    for (view, _) in st.rows.iter().copied().enumerate() {
        let Some((path, _)) = child_path(st, view) else { continue };
        if paths.contains(&path.trim_end_matches(['\\', '/']).to_ascii_lowercase()) {
            rows.push(Some(paint_token(st, view)));
        }
    }
    rows
}

/// This keydown plus any repeats of it already queued for this window.
/// One move and one paint cover the burst, so a held arrow does not lag.
fn queued_repeats(hwnd: HWND, vk: u16) -> u32 {
    let mut count = 1u32;
    loop {
        let mut msg = MSG::default();
        if !unsafe { PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_NOREMOVE) }.as_bool() {
            break;
        }
        if msg.message != WM_KEYDOWN || msg.wParam.0 as u16 != vk {
            break;
        }
        if !unsafe { PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE) }.as_bool() {
            break;
        }
        count = count.saturating_add(1);
        if count >= 100_000 {
            break;
        }
    }
    count
}

fn nudge(hwnd: HWND, step: super::keys::Step, mods: super::keys::Mods, times: u32) {
    let moved = with_state(hwnd, |st| {
        if st.rows.is_empty() {
            return None;
        }
        let old = (st.top, st.focus, st.scroll_y);
        let before = st.sel.clone();
        ensure_flow(hwnd, st);
        let page = body_page(hwnd, st.dpi);
        let grouped = st.grouped();
        let (columns, page_rows, body_h, row_h) = if st.icon() {
            let g = icon_geom(hwnd, st);
            // Flat icons page by fully visible rows. Grouped icons keep the scrollbar page.
            let rows = if grouped { g.page_rows.max(1) } else { g.rows.full_from(st.top / g.grid.columns.max(1), g.body_h) };
            (g.grid.columns.max(1), rows, 0, 0)
        } else if grouped {
            (1, page.max(1), detail_body(hwnd, st), metrics(st.dpi).row_h)
        } else {
            (1, page.max(1), 0, 0)
        };
        let geom = super::keys::Geom {
            count: st.rows.len(),
            columns,
            page_rows,
            icon: st.icon(),
            grouped,
            top: st.top,
            body_h,
            row_h,
        };
        let focus = st.focus;
        let paging = matches!(step, super::keys::Step::PageUp | super::keys::Step::PageDown);
        let next = if st.icon() && !grouped && paging {
            let g = icon_geom(hwnd, st);
            let down = matches!(step, super::keys::Step::PageDown);
            let mut focus = focus;
            let mut top = st.top;
            for _ in 0..times.max(1) {
                focus = g.rows.page_item(focus, top, g.body_h, down);
                top = g.rows.reveal_item(focus, top, g.body_h);
            }
            st.top = top;
            focus
        } else if grouped {
            super::keys::step_to(Some(&st.flow), focus, geom, step, times)
        } else {
            super::keys::step_to(None, focus, geom, step, times)
        };
        st.focus = next;
        if paging && st.icon() && !grouped {
            // `st.top` already follows the page. Reveal again in case the last step landed short.
            let g = icon_geom(hwnd, st);
            st.top = g.rows.reveal_item(next, st.top, g.body_h);
        } else {
            reveal_view(hwnd, st, next);
        }
        pin_scroll_anchor(st);
        if let Some(&id) = st.rows.get(next) {
            select_focus(st, id, mods);
        }
        let mut dirty = diff_tokens(hwnd, st, &before);
        dirty.push(Some(paint_token(st, old.1)));
        dirty.push(Some(paint_token(st, next)));
        Some((old, dirty))
    });
    let Some((old, dirty)) = moved.flatten() else { return };
    finish_scroll(hwnd, old.0, old.1, old.2);
    invalidate_rows(hwnd, &dirty, "focus");
    let _ = unsafe { UpdateWindow(hwnd) };
    if let Some(path) = with_state(hwnd, |st| st.path.clone()) {
        crate::shell::warmup::note_list_folder(&path);
    }
    refresh_chrome(hwnd);
}

fn select_focus(st: &mut State, id: u32, mods: super::keys::Mods) {
    let len = listing_len(st);
    match mods {
        super::keys::Mods::Plain | super::keys::Mods::Ctrl => super::keys::apply_selection(&mut st.sel, len, &[], id, mods),
        super::keys::Mods::Shift | super::keys::Mods::CtrlShift => {
            let order = st.rows.clone();
            super::keys::apply_selection(&mut st.sel, len, &order, id, mods);
        }
    }
}

fn pin_scroll_anchor(st: &mut State) {
    if st.grouped() && !st.icon() {
        st.anchor = st.flow.anchor_item(st.top).and_then(|item| st.rows.get(item).copied());
    } else {
        st.anchor = st.rows.get(st.top).copied();
    }
}

thread_local! {
    static CHAR_HIGH: Cell<u16> = const { Cell::new(0) };
    /// WM_CHARs generated from a result string already applied.
    static IME_SKIP: Cell<usize> = const { Cell::new(0) };
}

fn mods_down() -> (bool, bool) {
    let down = |key: u16| unsafe { GetKeyState(key as i32) } < 0;
    let ctrl = down(VK_CONTROL.0) || KEY_CTRL.with(|cell| cell.get());
    let alt = down(VK_MENU.0);
    (ctrl, alt)
}

fn on_char_unit(hwnd: HWND, unit: u16) {
    if take_eat_char() {
        return;
    }
    crate::harness::note_char();
    let skip = IME_SKIP.with(|cell| cell.get());
    if skip > 0 {
        IME_SKIP.with(|cell| cell.set(skip - 1));
        return;
    }
    if (0xD800..=0xDBFF).contains(&unit) {
        CHAR_HIGH.with(|cell| cell.set(unit));
        return;
    }
    let text = if (0xDC00..=0xDFFF).contains(&unit) {
        let high = CHAR_HIGH.with(|cell| cell.replace(0));
        if high == 0 {
            return;
        }
        String::from_utf16_lossy(&[high, unit])
    } else {
        CHAR_HIGH.with(|cell| cell.set(0));
        String::from_utf16_lossy(&[unit])
    };
    type_text(hwnd, &text);
}

fn on_ime_result(hwnd: HWND) {
    let Some(text) = ime_result(hwnd) else { return };
    if text.is_empty() {
        return;
    }
    IME_SKIP.with(|cell| cell.set(text.encode_utf16().count()));
    type_text(hwnd, &text);
    crate::harness::note_char();
}

fn ime_result(hwnd: HWND) -> Option<String> {
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.0.is_null() {
            return None;
        }
        let bytes = ImmGetCompositionStringW(himc, GCS_RESULTSTR, None, 0);
        if bytes <= 0 {
            let _ = ImmReleaseContext(hwnd, himc);
            return None;
        }
        let mut buf = vec![0u16; (bytes as usize) / 2 + 1];
        let wrote = ImmGetCompositionStringW(himc, GCS_RESULTSTR, Some(buf.as_mut_ptr() as *mut _), bytes as u32);
        let _ = ImmReleaseContext(hwnd, himc);
        if wrote <= 0 {
            return None;
        }
        let n = (wrote as usize) / 2;
        Some(String::from_utf16_lossy(&buf[..n.min(buf.len())]))
    }
}

enum Typed {
    Moved((usize, usize, i32), Vec<Option<usize>>),
    Miss,
    Skip,
}

fn type_text(hwnd: HWND, typed: &str) {
    let (ctrl, alt) = mods_down();
    let rename = rename_owns(hwnd);
    let filter = filter_focused(hwnd);
    let (drag, band) = with_state(hwnd, |st| (st.pointer.dragging(), st.pointer.banding())).unwrap_or((false, false));
    if super::keys::typeahead_blocked(ctrl, alt, rename, filter, drag || super::drag::busy(), band)
        || typed.is_empty()
        || route::route(Gesture::TypeToFind) != Route::Handle
    {
        return;
    }
    let now = super::keys::monotonic_ms();
    let outcome = with_state(hwnd, |st| {
        let count = st.rows.len();
        if count == 0 {
            return if typed.chars().all(|ch| ch.is_control()) { Typed::Skip } else { Typed::Miss };
        }
        let focus = st.focus.min(count - 1);
        let mut finder = std::mem::take(&mut st.finder);
        let next = super::keys::seek(&mut finder, count, focus, typed, now, |index| {
            let id = *st.rows.get(index)?;
            let model = st.model.as_ref()?;
            let units = model.shown_units(id as usize);
            (!units.is_empty()).then_some(units)
        });
        st.finder = finder;
        let super::keys::Seek::Hit(next) = next else {
            return if matches!(next, super::keys::Seek::Miss) { Typed::Miss } else { Typed::Skip };
        };
        let old = (st.top, st.focus, st.scroll_y);
        let before = st.sel.clone();
        ensure_flow(hwnd, st);
        st.focus = next;
        reveal_view(hwnd, st, next);
        pin_scroll_anchor(st);
        if let Some(&id) = st.rows.get(next) {
            select_focus(st, id, super::keys::Mods::Plain);
        }
        let mut dirty = diff_tokens(hwnd, st, &before);
        dirty.push(Some(paint_token(st, old.1)));
        dirty.push(Some(paint_token(st, next)));
        Typed::Moved(old, dirty)
    });
    match outcome {
        Some(Typed::Miss) => {
            unsafe { let _ = MessageBeep(MB_OK); }
        }
        Some(Typed::Moved(old, dirty)) if !dirty.is_empty() => {
            finish_scroll(hwnd, old.0, old.1, old.2);
            invalidate_rows(hwnd, &dirty, "focus");
            let _ = unsafe { UpdateWindow(hwnd) };
            refresh_chrome(hwnd);
        }
        _ => {}
    }
}

fn hscroll_key(hwnd: HWND, delta: i32) {
    with_state(hwnd, |st| {
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(hwnd, &mut rc) };
        st.scroll_x = clamp_hscroll(st.scroll_x + delta, column_span(st), rc.right);
    });
    sync_bars(hwnd);
    invalidate_full(hwnd, "scroll");
    let _ = unsafe { UpdateWindow(hwnd) };
}

struct IconGeom {
    grid: grid::Grid,
    rows: Rc<grid::Rows>,
    page_rows: usize,
    body_h: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RowKey {
    epoch: u64,
    dpi: i32,
    content_w: i32,
    columns: usize,
    count: usize,
    mode: u8,
}

fn mode_tag(mode: Mode) -> u8 {
    match mode {
        Mode::Details => 0,
        Mode::Small => 1,
        Mode::Medium => 2,
        Mode::Large => 3,
        Mode::ExtraLarge => 4,
    }
}

fn cached_rows(st: &State, grid: &grid::Grid) -> Rc<grid::Rows> {
    let key = RowKey { epoch: st.layout_epoch, dpi: st.dpi, content_w: grid.content_w, columns: grid.columns, count: st.rows.len(), mode: mode_tag(st.view) };
    let hit = st.row_cache.borrow().as_ref().and_then(|(cached, rows)| (*cached == key).then(|| Rc::clone(rows)));
    if let Some(rows) = hit {
        return rows;
    }
    let content_w = grid.content_w;
    let dpi = st.dpi;
    let built = grid::rows_from_grid(grid, st.view, dpi, |view| {
        let Some(model) = st.model.as_ref() else { return 1 };
        let Some(&id) = st.rows.get(view) else { return 1 };
        grid::name_lines(model.shown_units(id as usize), content_w, dpi)
    });
    let rows = Rc::new(built);
    *st.row_cache.borrow_mut() = Some((key, Rc::clone(&rows)));
    rows
}

fn icon_dirty(rows: &grid::Rows, index: usize, top: usize, client_w: i32, client_h: i32, inflate: i32) -> Option<PxRect> {
    let body = rows.cell_rect(index, top, client_w, client_h)?;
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

fn icon_geom(hwnd: HWND, st: &State) -> IconGeom {
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    let grid = grid::layout(st.view, st.dpi, rc.right, st.rows.len());
    let body_h = rc.bottom.max(0);
    let rows = cached_rows(st, &grid);
    let page_rows = rows.full_from(0, body_h).max(1);
    IconGeom { grid, rows, page_rows, body_h }
}

fn reflow_icon(hwnd: HWND, st: &mut State) {
    if st.grouped() {
        relayout_group(hwnd, st);
        let g = icon_geom(hwnd, st);
        st.scroll_x = 0;
        st.scroll_y = st.flow.reveal_scroll(st.focus, st.scroll_y, g.body_h);
        st.icon_force = true;
        return;
    }
    let g = icon_geom(hwnd, st);
    st.scroll_x = 0;
    let kept = g.rows.clamp_top(st.top, g.body_h);
    st.top = g.rows.reveal_item(st.focus, kept, g.body_h);
    st.anchor = st.rows.get(st.top).copied();
    st.icon_force = true;
}

fn on_mode_wheel(hwnd: HWND, delta: i32) {
    if route::route(Gesture::Wheel) != Route::Handle {
        return;
    }
    let next = with_state(hwnd, |st| {
        let notches = grid::take_notches(&mut st.mode_carry, delta);
        if notches == 0 {
            return None;
        }
        let mode = grid::step(st.view, notches);
        (mode != st.view).then_some(mode)
    })
    .flatten();
    if let Some(mode) = next {
        apply_mode(hwnd, mode);
    }
}

fn apply_mode(hwnd: HWND, mode: Mode) {
    place_mode(hwnd, mode, true);
}

/// `user` remembers the change. A folder-view apply passes false so the apply itself is not stored again.
fn place_mode(hwnd: HWND, mode: Mode, user: bool) {
    let pane = with_state(hwnd, |st| {
        if st.view == mode {
            return None;
        }
        if user {
            st.echo_mode = None;
        }
        st.view = mode;
        st.wheel = 0;
        st.scroll_x = 0;
        st.icon_force = true;
        st.icon_span = (0, 0, 0, 0);
        st.icons_timed = false;
        st.thumbs_timed = false;
        if st.grouped() {
            ensure_flow(hwnd, st);
            if mode.is_icon() {
                let g = icon_geom(hwnd, st);
                st.scroll_y = st.flow.reveal_scroll(st.focus, 0, g.body_h);
            } else {
                let m = metrics(st.dpi);
                let visual = st.flow.detail_row_of_item(st.focus).unwrap_or(0);
                let gh = st.flow.detail_group_h(m.row_h);
                st.top = st.flow.detail_reveal(visual, visual, detail_body(hwnd, st), m.row_h, gh);
            }
        } else if mode.is_icon() {
            let g = icon_geom(hwnd, st);
            st.top = g.rows.reveal_item(st.focus, 0, g.body_h);
        } else {
            let page = body_page(hwnd, st.dpi);
            st.top = layout::reveal(st.focus, st.focus, page, st.rows.len());
        }
        st.anchor = st.rows.get(st.top).copied();
        if let Some(renderer) = st.renderer.as_mut() {
            renderer.drop_shell();
        }
        icons::bump_pixel_generation();
        thumbs::bump_generation();
        Some(st.pane)
    })
    .flatten();
    if let Some(pane) = pane {
        if user {
            let remember = crate::app(|app| app.s.remember_views);
            if !remember {
                let (shell_mode, icon) = mode.shell();
                crate::app(|app| {
                    if pane < app.s.views.len() {
                        app.s.views[pane] = (shell_mode, icon);
                    }
                });
            }
            fill_builtin_if_needed(hwnd, pane, mode);
            unsafe { crate::save_view(pane) };
        }
    }
    invalidate_full(hwnd, "view");
    sync_bars(hwnd);
    let _ = unsafe { UpdateWindow(hwnd) };
}

/// Details with no column list yet gets Name, Date modified, Size, the same set the shell path stores.
fn fill_builtin_if_needed(hwnd: HWND, pane: usize, mode: Mode) {
    if mode != Mode::Details {
        return;
    }
    let empty = crate::app(|app| {
        let path = app.s.paths.get(pane).cloned().unwrap_or_default();
        if !crate::is_fs(&path) {
            return false;
        }
        match app.panes.get(pane).and_then(|slot| slot.as_ref()).and_then(|slot| slot.view_watch.as_ref()) {
            Some(watch) => watch.applied.columns.is_empty(),
            None => app.s.cols.get(pane).is_none_or(|cols| cols.is_empty()),
        }
    });
    if !empty {
        return;
    }
    let text = crate::folderview::default_details_columns();
    with_state(hwnd, |st| {
        snap::apply_columns(&mut st.widths, &mut st.shown, &mut st.sort, &text);
        st.columns_dirty = true;
    });
}

/// The pane's drawn mode, as the shell `(mode, icon size)` pair. `None` when this hwnd is not showing.
pub(crate) fn mode_pair(pane: usize) -> Option<(i32, i32)> {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| st.view.shell())
}

/// View menu and the harness. A change is remembered with the folder when that setting is on.
pub(crate) fn set_pane_mode(pane: usize, mode: Mode) -> bool {
    if !showing(pane) {
        return false;
    }
    let hwnd = native_hwnd(pane);
    if hwnd.0.is_null() {
        return false;
    }
    apply_mode(hwnd, mode);
    true
}

/// Draw a folder view that was chosen the same way the Explorer list chooses one.
/// Does not write folder-views.json. `mode`/`icon` of 0 leave the current mode in place
/// when this list cannot draw that shell mode; the echo still matches the snap.
pub(crate) fn apply_folder_view(pane: usize, mode: i32, icon: i32, columns: Option<&str>, group: Option<&str>) {
    let hwnd = native_hwnd(pane);
    if hwnd.0.is_null() {
        return;
    }
    let place = grid::from_shell(mode, icon);
    let unchanged = with_state(hwnd, |st| place.is_some_and(|mode| st.view == mode)).unwrap_or(false);
    with_state(hwnd, |st| {
        st.echo_mode = Some((mode, icon));
        st.columns_dirty = false;
        st.sort_dirty = false;
        st.group_echo = None;
        if let Some(text) = columns {
            if !text.is_empty() {
                snap::apply_columns(&mut st.widths, &mut st.shown, &mut st.sort, text);
            }
        }
        if let Some(text) = group {
            snap::assign_group(&mut st.group, &mut st.group_echo, text);
        }
    });
    if let Some(mode) = place.filter(|_| !unchanged) {
        place_mode(hwnd, mode, false);
    } else {
        invalidate_full(hwnd, "view");
        sync_bars(hwnd);
    }
}

/// What a poll should treat as the live view. Unedited fields stay equal to the applied snap.
pub(crate) fn live_snap(pane: usize) -> Option<crate::folderview::ViewSnap> {
    let hwnd = native_hwnd(pane);
    let applied = crate::app(|app| {
        app.panes.get(pane).and_then(|slot| slot.as_ref()).and_then(|slot| slot.view_watch.as_ref()).map(|watch| watch.applied.clone())
    });
    with_state(hwnd, |st| {
        let (mode, icon) = st.echo_mode.unwrap_or_else(|| st.view.shell());
        let columns = match applied.as_ref() {
            Some(snap) => snap::live_columns(&snap.columns, shown_of(st), &st.widths, st.sort, st.columns_dirty, st.sort_dirty),
            None => snap::text_from_shown(shown_of(st), &st.widths, Some(st.sort)),
        };
        let group = snap::live_group(st.group, st.group_echo.as_deref());
        crate::folderview::ViewSnap { mode, icon, columns, group }
    })
}

/// The stored snap now matches the screen. Later polls echo it instead of rebuilding it.
pub(crate) fn accept_saved(pane: usize) {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| {
        st.columns_dirty = false;
        st.sort_dirty = false;
        if st.echo_mode.is_none() {
            st.echo_mode = Some(st.view.shell());
        }
    });
}

pub(crate) struct ViewTouch {
    pub columns: bool,
    pub sort: bool,
    pub mode: bool,
}

pub(crate) fn view_touch(pane: usize) -> ViewTouch {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| ViewTouch { columns: st.columns_dirty, sort: st.sort_dirty, mode: st.echo_mode.is_none() }).unwrap_or(ViewTouch { columns: false, sort: false, mode: false })
}

/// Header-click equivalent: one sort column, then the normal remember path.
pub(crate) fn user_sort(pane: usize, id: &str, descending: bool) -> bool {
    let Some(column) = snap::column_from_id(id) else { return false };
    let hwnd = native_hwnd(pane);
    let ok = with_state(hwnd, |st| {
        let direction = if descending { crate::pane::native::model::Direction::Descending } else { crate::pane::native::model::Direction::Ascending };
        st.sort = snap::sort_of(column, direction);
        st.sort_dirty = true;
        true
    })
    .unwrap_or(false);
    if !ok {
        return false;
    }
    kick_model(hwnd);
    invalidate_header(hwnd, "sort");
    unsafe { crate::save_view(pane) };
    true
}

/// Header-drag equivalent: one column's pixel width, then the normal remember path.
pub(crate) fn user_column_width(pane: usize, id: &str, px: i32) -> bool {
    let Some(column) = snap::column_from_id(id) else { return false };
    if px <= 0 {
        return false;
    }
    let hwnd = native_hwnd(pane);
    let ok = with_state(hwnd, |st| {
        let slot = layout::col_index(column);
        st.widths[slot] = px;
        st.columns_dirty = true;
        true
    })
    .unwrap_or(false);
    if !ok {
        return false;
    }
    invalidate_full(hwnd, "size");
    sync_bars(hwnd);
    unsafe { crate::save_view(pane) };
    true
}

static PENDING_TOP: Mutex<Option<(usize, String)>> = Mutex::new(None);

pub(crate) fn take_pending_top(pane: usize) -> Option<String> {
    let mut guard = PENDING_TOP.lock().unwrap_or_else(|err| err.into_inner());
    match guard.as_ref() {
        Some((slot, _)) if *slot == pane => guard.take().map(|(_, name)| name),
        _ => None,
    }
}

fn fallback_hits() -> &'static std::sync::atomic::AtomicU64 {
    static HITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    &HITS
}

/// How many times [`fallback`] has run in this process. The test channel reads it.
pub(crate) fn fallback_count() -> u64 {
    fallback_hits().load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) unsafe fn fallback(pane: usize) {
    fallback_hits().fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    hold_shell(pane);
    let name = top_name(pane);
    if let Some(name) = name {
        *PENDING_TOP.lock().unwrap_or_else(|err| err.into_inner()) = Some((pane, name));
    }
    let path = crate::app(|a| a.s.paths.get(pane).cloned().unwrap_or_default());
    let host = crate::app(|a| {
        if let Some(p) = a.panes.get_mut(pane).and_then(|p| p.as_mut()) {
            p.list.set_native(false);
            p.hwnd
        } else {
            HWND::default()
        }
    });
    with_state(native_hwnd(pane), |st| {
        st.generation.bump();
        st.inflight = None;
        st.queued = None;
        st.watch.stop();
    });
    let list = native_hwnd(pane);
    if !list.0.is_null() {
        super::filedrop::revoke(list);
        let _ = ShowWindow(list, SW_HIDE);
    }
    if !host.0.is_null() {
        crate::layout_pane(host);
    }
    if path.is_empty() {
        return;
    }
    FORCE_SHELL.with(|cell| cell.set(true));
    let _ = crate::try_nav(pane, &path);
    FORCE_SHELL.with(|cell| cell.set(false));
}

fn top_name(pane: usize) -> Option<String> {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| {
        let index = *st.rows.get(st.top)? as usize;
        st.model.as_ref()?.listing().name(index)
    })?
}

pub(crate) unsafe extern "system" fn list_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    crate::crash::catch_wnd(std::panic::AssertUnwindSafe(|| unsafe { list_proc_inner(hwnd, msg, wp, lp) }))
}

unsafe fn list_proc_inner(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lp.0 as *const CREATESTRUCTW);
            let pane = cs.lpCreateParams as usize;
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let state = Box::new(State::new(pane, dpi));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            LRESULT(0)
        }
        WM_DESTROY => {
            kill_rename_timer(hwnd);
            dismiss_rename(false);
            super::filedrop::revoke(hwnd);
            super::a11y::disconnect(hwnd);
            let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut State;
            if !ptr.is_null() {
                // The scroll was stored when this tab was parked. Destroy runs
                // after the panes have been moved onto the live slot, so the
                // tab index here would be the one on screen.
                (*ptr).generation.bump();
                drop(Box::from_raw(ptr));
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_NATIVE_ICON => {
            apply_icons(hwnd);
            LRESULT(0)
        }
        WM_NATIVE_THUMB => {
            apply_thumbs(hwnd);
            LRESULT(0)
        }
        WM_SIZE | WM_DPICHANGED => {
            let dpi = if msg == WM_DPICHANGED { ((wp.0 >> 16) & 0xffff) as i32 } else { GetDpiForWindow(hwnd) as i32 }.max(96);
            with_state(hwnd, |st| {
                if dpi != st.dpi {
                    st.widths = scale_widths(&st.widths, st.dpi, dpi);
                    st.dpi = dpi;
                    st.renderer = None;
                    st.icon_force = true;
                    icons::bump_pixel_generation();
                    thumbs::bump_generation();
                }
                if st.icon() {
                    reflow_icon(hwnd, st);
                }
            });
            sync_bars(hwnd);
            invalidate_full(hwnd, if msg == WM_DPICHANGED { "dpi" } else { "size" });
            LRESULT(0)
        }
        WM_NATIVE_ENUM => {
            on_enum(hwnd);
            LRESULT(0)
        }
        WM_NATIVE_MODEL => {
            on_model(hwnd);
            LRESULT(0)
        }
        watch::WM_NATIVE_WATCH => {
            on_watch(hwnd);
            LRESULT(0)
        }
        watch::WM_NATIVE_SHELL => {
            on_watch_shell(hwnd, wp, lp);
            LRESULT(0)
        }
        super::clip::WM_NATIVE_BORN => {
            on_born(hwnd);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let flags = wp.0 as u32;
            on_move(hwnd, xy(lp), flags & MK_LBUTTON.0 != 0, flags & MK_RBUTTON.0 != 0);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let (old, group) = with_state(hwnd, |st| (st.hover.take(), st.hot_group.take())).unwrap_or((None, None));
            if let Some(row) = old {
                invalidate_rows(hwnd, &[Some(row)], "hover");
            }
            if let Some(band) = group {
                invalidate_group(hwnd, band);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            // The click that activates the pane is not a rename click. Read
            // both before SetFocus and set_active move them.
            let had_focus = GetFocus() == hwnd;
            let pane_active = with_state(hwnd, |st| crate::active_pane() == st.pane).unwrap_or(false);
            interrupt_rename(hwnd, super::rename_click::Interrupt::SelectionChanged);
            let alt = GetKeyState(VK_MENU.0 as i32) < 0;
            let _ = SetFocus(Some(hwnd));
            on_down(hwnd, xy(lp), mods_of(wp.0 as u32), alt, pane_active, had_focus);
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            interrupt_rename(hwnd, super::rename_click::Interrupt::RightClick);
            let _ = SetFocus(Some(hwnd));
            on_right_down(hwnd, xy(lp), wp.0 as u32);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            on_up(hwnd, xy(lp));
            LRESULT(0)
        }
        WM_TIMER if wp.0 == BAND_TIMER => {
            // One-shot. Armed again only when the band is still active.
            kill_band_timer(hwnd);
            on_band_tick(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wp.0 == DRAG_SCROLL_TIMER => {
            // One-shot. Armed again only while the pointer stays in the band.
            kill_drag_timer_raw(hwnd);
            let _ = with_state(hwnd, |st| st.drag_armed = false);
            on_drag_scroll_tick(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wp.0 == RENAME_TIMER => {
            // One-shot. Cancel paths kill it too, so a stale message is a no-op.
            kill_rename_timer(hwnd);
            on_rename_timer(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wp.0 == PROPS_TIMER => {
            unsafe { let _ = KillTimer(Some(hwnd), PROPS_TIMER); }
            raise_properties(properties_owner(hwnd));
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            interrupt_rename(hwnd, super::rename_click::Interrupt::MiddleClick);
            let _ = SetFocus(Some(hwnd));
            on_middle(hwnd, xy(lp));
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            // The second press of a double-click opens. It must not rename.
            interrupt_rename(hwnd, super::rename_click::Interrupt::DoubleClick);
            on_double(hwnd, xy(lp), wp.0 as u32);
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            // A right-button drag owns this release. The item menu stays closed.
            if super::drag::busy() {
                return LRESULT(0);
            }
            if route::route(Gesture::RightClick) == Route::Handle {
                on_right_up(hwnd, xy(lp));
            } else if let Some(pane) = with_state(hwnd, |st| st.pane) {
                fallback(pane);
            }
            LRESULT(0)
        }
        WM_CONTEXTMENU => {
            if route::route(Gesture::RightClick) == Route::Handle && lp.0 == -1 {
                let force_background = wp.0 == 1;
                let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0 || KEY_SHIFT.with(|cell| cell.get());
                open_key_menu(hwnd, shift, force_background);
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            interrupt_rename(hwnd, super::rename_click::Interrupt::Scrolled);
            let delta = ((wp.0 >> 16) & 0xffff) as u16 as i16 as i32;
            let keys = (wp.0 & 0xffff) as u32;
            if keys & MK_CONTROL.0 != 0 {
                on_mode_wheel(hwnd, delta);
            } else {
                on_wheel(hwnd, delta);
            }
            LRESULT(0)
        }
        WM_VSCROLL => {
            interrupt_rename(hwnd, super::rename_click::Interrupt::Scrolled);
            on_vscroll(hwnd, (wp.0 & 0xffff) as u32);
            LRESULT(0)
        }
        WM_HSCROLL => {
            interrupt_rename(hwnd, super::rename_click::Interrupt::Scrolled);
            on_hscroll(hwnd, (wp.0 & 0xffff) as u32);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            interrupt_rename(hwnd, super::rename_click::Interrupt::KeyPressed);
            IME_SKIP.with(|cell| cell.set(0));
            EAT_CHAR.with(|cell| cell.set(false));
            let vk = wp.0 as u16;
            note_mod(vk, true);
            // TrackPopupMenu has its own loop. Keys that land here are not menu keys.
            if crate::menu_is_open() {
                return LRESULT(0);
            }
            let down = |key: u16| GetKeyState(key as i32) < 0;
            let repeat = lp.0 & (1 << 30) != 0;
            let ctrl = down(VK_CONTROL.0) || KEY_CTRL.with(|cell| cell.get());
            let shift = down(VK_SHIFT.0) || KEY_SHIFT.with(|cell| cell.get());
            if !dispatch_key(hwnd, vk, ctrl, down(VK_MENU.0), shift, repeat) {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            LRESULT(0)
        }
        WM_KEYUP | WM_SYSKEYUP => {
            note_mod(wp.0 as u16, false);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_SYSKEYDOWN => {
            interrupt_rename(hwnd, super::rename_click::Interrupt::KeyPressed);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_CHAR | WM_IME_CHAR => {
            interrupt_rename(hwnd, super::rename_click::Interrupt::KeyPressed);
            // An open rename edit owns composition. These messages on the list
            // are type-to-find, and must not run while that edit is up.
            if rename_owns(hwnd) {
                return LRESULT(0);
            }
            on_char_unit(hwnd, wp.0 as u16);
            LRESULT(0)
        }
        WM_IME_COMPOSITION => {
            if rename_owns(hwnd) {
                return LRESULT(0);
            }
            if (lp.0 as u32) & GCS_RESULTSTR.0 != 0 {
                on_ime_result(hwnd);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_SETFOCUS => {
            clear_tracked_mods(super::props::AltEvent::FocusChange);
            // Paint reads list focus again. Keyboard focus just arrived on this list.
            repaint_selection_focus(hwnd);
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            clear_tracked_mods(super::props::AltEvent::FocusChange);
            interrupt_rename(hwnd, super::rename_click::Interrupt::FocusLeft);
            // The list lost the keyboard. The next paint uses the idle grey.
            repaint_selection_focus(hwnd);
            LRESULT(0)
        }
        WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT => {
            if cursor_on_divider(hwnd) {
                if let Ok(cursor) = LoadCursorW(None, IDC_SIZEWE) {
                    SetCursor(Some(cursor));
                    return LRESULT(1);
                }
            }
            if let Ok(cursor) = LoadCursorW(None, IDC_ARROW) {
                SetCursor(Some(cursor));
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_CAPTURECHANGED => {
            clear_tracked_mods(super::props::AltEvent::FocusChange);
            on_capture_lost(hwnd);
            LRESULT(0)
        }
        WM_INITMENUPOPUP | WM_UNINITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR => {
            if let Some(lr) = unsafe { crate::on_menu_message(msg, wp, lp) } {
                return lr;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_GETOBJECT => {
            note_a11y(hwnd, true);
            if let Some(result) = super::a11y::return_object(hwnd, wp, lp) {
                return result;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        super::a11y::WM_NATIVE_A11Y => {
            let index = lp.0;
            if index >= 0 {
                let index = index as usize;
                let pane = with_state(hwnd, |st| st.pane);
                if let Some(pane) = pane {
                    match wp.0 {
                        super::a11y::OP_INVOKE => activate_row(hwnd, index),
                        super::a11y::OP_SELECT => {
                            select_view_flags(pane, index as i32, select::F_SELECT | select::F_OTHERS | select::F_FOCUS | select::F_VISIBLE);
                        }
                        super::a11y::OP_ADD => {
                            select_view_flags(pane, index as i32, select::F_SELECT | select::F_FOCUS);
                        }
                        super::a11y::OP_REMOVE => {
                            select_view_flags(pane, index as i32, 0);
                        }
                        super::a11y::OP_REVEAL => {
                            select_view_flags(pane, index as i32, select::F_FOCUS | select::F_VISIBLE);
                        }
                        _ => {}
                    }
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn xy(lp: LPARAM) -> (i32, i32) {
    (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32)
}

fn scale_widths(widths: &[i32; 4], from: i32, to: i32) -> [i32; 4] {
    let from = from.max(1);
    widths.map(|width| (width * to / from).max(1))
}

/// Which snapshot to sort for the screen that is up, and which to sort after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BatchPlan {
    now: Option<usize>,
    follow: Option<usize>,
}

/// Before the first paint, sort the earliest partial and keep a later snapshot
/// for the pass after that. Once a screen is up, the newest snapshot wins.
fn batch_plan(saw_first: bool, phases: &[Phase]) -> BatchPlan {
    let mut first_partial = None;
    let mut last = None;
    for (i, phase) in phases.iter().enumerate() {
        match phase {
            Phase::Partial => {
                if first_partial.is_none() {
                    first_partial = Some(i);
                }
                last = Some(i);
            }
            Phase::Complete => last = Some(i),
            Phase::Failed => {}
        }
    }
    if !saw_first {
        if let Some(partial) = first_partial {
            if last != Some(partial) {
                return BatchPlan { now: Some(partial), follow: last };
            }
        }
    }
    BatchPlan { now: last, follow: None }
}

fn on_enum(hwnd: HWND) {
    timing::mark("ui_enum");
    let notes = with_state(hwnd, |st| st.enum_slot.drain()).unwrap_or_default();
    let mut kick = false;
    let mut follow = None;
    let mut up: Option<(usize, String)> = None;
    let mut revert = false;
    with_state(hwnd, |st| {
        let mut matched = Vec::new();
        for note in notes {
            if note.generation != st.generation.current() {
                continue;
            }
            if st.watch.relisting() && matches!(note.phase, Phase::Partial) {
                continue;
            }
            match note.phase {
                Phase::Partial | Phase::Complete => {
                    if note.phase == Phase::Complete {
                        st.listing_done = true;
                    }
                    if note.listing.is_some() {
                        st.failed = false;
                        matched.push(note);
                    }
                }
                Phase::Failed => {
                    st.failed = true;
                    st.complete = true;
                    st.listing_done = true;
                    if st.watch.relisting() {
                        st.watch.finish_relist();
                    }
                    st.rows.clear();
                    st.model = None;
                    if note_not_found(note.error) {
                        if let Some(parent) = kind::parent_path(&st.path) {
                            up = Some((st.pane, parent));
                        }
                    } else if !st.no_revert && note.error.is_some_and(open_failed_reverts) {
                        // Access denied, offline, or a bad path. Go back to the
                        // folder that was on screen and show the same note.
                        revert = true;
                    }
                    note_timing(st);
                }
            }
        }
        let phases: Vec<Phase> = matched.iter().map(|note| note.phase).collect();
        let plan = batch_plan(st.saw_first, &phases);
        if let Some(listing) = plan.now.and_then(|index| matched[index].listing.clone()) {
            st.queued = Some(listing);
            kick = true;
        }
        follow = plan.follow.and_then(|index| matched[index].listing.clone());
    });
    if kick {
        kick_model(hwnd);
    }
    if let Some(follow) = follow {
        with_state(hwnd, |st| {
            st.queued = Some(follow);
            st.pending = true;
        });
    }
    let hold = with_state(hwnd, |st| st.watch.relisting() && !st.failed).unwrap_or(false);
    sync_bars(hwnd);
    if !hold {
        invalidate_full(hwnd, "data");
    }
    if let Some((pane, parent)) = up {
        unsafe { let _ = crate::navigate(pane, &parent); }
    } else if revert {
        let pane = with_state(hwnd, |st| st.pane);
        if let Some(pane) = pane {
            revert_open(pane);
        }
    }
}

fn open_failed_reverts(error: EnumError) -> bool {
    match error {
        EnumError::Win32(code) => open::listing_failure_reverts(code),
        EnumError::BadPath => true,
        EnumError::Stale | EnumError::Capped => false,
    }
}

fn note_not_found(error: Option<EnumError>) -> bool {
    matches!(error, Some(EnumError::Win32(code)) if code == ERROR_FILE_NOT_FOUND.0 || code == ERROR_PATH_NOT_FOUND.0)
}

/// The folder we just opened cannot be listed. Drop that history entry and
/// return to the previous one. The status line carries the same sentence the
/// list paints when a folder will not open.
fn revert_open(pane: usize) {
    let prev = {
        let mut logs = travels().lock().unwrap_or_else(|err| err.into_inner());
        open::undo_arrival(&mut logs[pane])
    };
    let Some(prev) = prev else { return };
    set_recall_pane(pane, open::Recall::restore(&prev));
    NO_REVERT.with(|cell| cell.set(true));
    QUIET.with(|cell| cell.set(true));
    if unsafe { !crate::navigate(pane, &prev.path) } {
        clear_recall_pane(pane);
        QUIET.with(|cell| cell.set(false));
        NO_REVERT.with(|cell| cell.set(false));
        return;
    }
    unsafe { show_open_error() };
}

fn probe_folder(path: &str) -> open::Probe {
    let path = path.trim();
    if path.is_empty() || !crate::is_fs(path) || unsafe { crate::share_path(path) } {
        return open::Probe::Skip;
    }
    let attr = unsafe { GetFileAttributesW(&HSTRING::from(path)) };
    if attr == INVALID_FILE_ATTRIBUTES {
        return open::Probe::Error;
    }
    if attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0 { open::Probe::Directory } else { open::Probe::NotDirectory }
}

unsafe fn show_open_error() {
    let _ = MessageBeep(MB_ICONWARNING);
    crate::app(|a| {
        a.note = Some((crate::tr(crate::Key::CanTOpenThisFolder).to_string(), std::time::Instant::now() + std::time::Duration::from_secs(8)));
    });
    crate::update_status();
}

fn activate_focused(hwnd: HWND) {
    let views = with_state(hwnd, |st| {
        if st.rows.is_empty() {
            return None;
        }
        let focus = st.focus.min(st.rows.len() - 1);
        let selected = selected_views(st);
        Some(open::activation_views(focus, &selected, true))
    })
    .flatten();
    if let Some(views) = views {
        activate_indexes(hwnd, &views, false, false);
    }
}

/// One row. UIA invoke keeps this: the invoked row only, in this pane.
fn activate_row(hwnd: HWND, index: usize) {
    activate_indexes(hwnd, &[index], false, false);
}

struct OpenSpec {
    pane: usize,
    folder: String,
    /// Real listing name. Display text is not a path.
    name: String,
    is_dir: bool,
}

struct Classified {
    class: open::RowClass,
    browse: Option<String>,
    launch: Option<String>,
    /// A 7z/tar/iso this pane extracts. A zip or cab is a folder instead.
    archive: bool,
    error: bool,
}

fn selected_views(st: &State) -> Vec<usize> {
    st.rows.iter().enumerate().filter(|(_, id)| st.sel.contains(**id)).map(|(view, _)| view).collect()
}

fn gather_open(st: &State, views: &[usize]) -> Vec<OpenSpec> {
    let Some(model) = st.model.as_ref() else { return Vec::new() };
    let listing = model.listing();
    let mut out = Vec::new();
    for &view in views {
        let Some(&id) = st.rows.get(view) else { continue };
        let listed = id as usize;
        let Some(name) = listing.name(listed) else { continue };
        if name.is_empty() {
            continue;
        }
        let is_dir = listing.items().get(listed).is_some_and(|item| item.is_dir != 0);
        out.push(OpenSpec { pane: st.pane, folder: st.path.clone(), name, is_dir });
    }
    out
}

unsafe fn classify_spec(spec: &OpenSpec) -> Option<Classified> {
    let path = crate::join_child(&spec.folder, &spec.name)?;
    if !crate::folderapp::link_file(&path) && crate::archive::wants_folder(&path) {
        return Some(Classified { class: open::RowClass::File, browse: None, launch: Some(path), archive: true, error: false });
    }
    // Explorer opens a zip or cab as a folder. The file attributes say it is a
    // file, so the drawn list would launch it instead of browsing in.
    if !spec.is_dir && kind::shell_archive_file(&path) {
        return Some(Classified { class: open::RowClass::Folder, browse: Some(path), launch: None, archive: false, error: false });
    }
    let link_target = if crate::folderapp::link_file(&path) { crate::folder_link_target(&path) } else { None };
    let folder_row = spec.is_dir || link_target.is_some() || crate::local_directory(&path);
    let probe_at = link_target.as_deref().unwrap_or(path.as_str());
    let blocked = folder_row && open::folder_stays(probe_folder(probe_at));
    let row = open::RowInput { path: path.as_str(), folder: folder_row && link_target.is_none(), link_target: link_target.as_deref(), blocked };
    Some(match open::decide_row(&row) {
        open::Decision::Browse(target) => Classified { class: open::RowClass::Folder, browse: Some(target), launch: None, archive: false, error: false },
        open::Decision::Launch(target) => Classified { class: open::RowClass::File, browse: None, launch: Some(target), archive: false, error: false },
        open::Decision::Stay => Classified {
            class: if folder_row { open::RowClass::Folder } else { open::RowClass::File },
            browse: None,
            launch: crate::folderapp::link_file(&path).then(|| path),
            archive: false,
            error: true,
        },
    })
}

fn activate_indexes(hwnd: HWND, views: &[usize], immediate: bool, new_tab: bool) {
    if views.is_empty() || route::route(Gesture::Activate) != Route::Handle {
        return;
    }
    let primary = views[0];
    let ready = with_state(hwnd, |st| {
        if primary >= st.rows.len() {
            return None;
        }
        let old = st.focus;
        st.focus = primary;
        Some((old != primary, old))
    });
    let Some((moved, old)) = ready.flatten() else { return };
    if moved {
        invalidate_rows(hwnd, &[Some(old), Some(primary)], "focus");
    }
    let specs = with_state(hwnd, |st| gather_open(st, views)).unwrap_or_default();
    if specs.is_empty() {
        return;
    }
    let pane = specs[0].pane;
    let main = crate::app(|a| a.main.0 as isize);
    crate::folderapp::note_activate(main, pane, new_tab);
    let items: Vec<Classified> = specs.iter().filter_map(|spec| unsafe { classify_spec(spec) }).collect();
    if items.is_empty() {
        unsafe { show_open_error() };
        return;
    }
    // One archive file extracts in this pane. A mix stays on the normal open,
    // and Ctrl / middle leaves the file to its own program.
    if !new_tab && items.len() == 1 && items[0].archive {
        if let Some(path) = items[0].launch.clone() {
            unsafe { crate::archive::begin_open(pane, &path) };
        }
        return;
    }
    let classes: Vec<open::RowClass> = items.iter().map(|item| item.class).collect();
    let act = open::multi_open(new_tab, &classes);
    let files: Vec<String> = items.iter().filter(|item| item.class == open::RowClass::File).filter_map(|item| item.launch.clone()).collect();
    match act {
        open::MultiOpen::Files => launch_files(&files, immediate),
        open::MultiOpen::Browse { folder } => {
            launch_files(&files, immediate);
            browse_item(pane, items.get(folder), immediate);
        }
        open::MultiOpen::NewTab => {
            launch_files(&files, immediate);
            open_folders_in_tabs(&items, immediate);
        }
    }
}

fn browse_item(pane: usize, item: Option<&Classified>, immediate: bool) {
    let Some(item) = item else { return };
    if let Some(path) = item.browse.clone() {
        let _ = unsafe { crate::navigate(pane, &path) };
        return;
    }
    if item.error {
        unsafe { show_open_error() };
        if let Some(path) = item.launch.clone() {
            launch_files(&[path], immediate);
        }
    }
}

/// Folders follow the hosted list's Ctrl / middle path: note the new-tab intent,
/// then the same handoff a second `maguro.exe` would deliver. A file was already
/// launched. This does not start Explorer.
fn open_folders_in_tabs(items: &[Classified], immediate: bool) {
    let mut erred = false;
    for item in items.iter().filter(|item| item.class == open::RowClass::Folder) {
        if let Some(path) = item.browse.clone() {
            let _ = unsafe { crate::open_forwarded(std::process::id(), vec![path]) };
        } else if item.error {
            erred = true;
            if let Some(path) = item.launch.clone() {
                launch_files(&[path], immediate);
            }
        }
    }
    if erred {
        unsafe { show_open_error() };
    }
}

fn launch_files(paths: &[String], immediate: bool) {
    if paths.is_empty() {
        return;
    }
    let mut batch = Vec::new();
    let mut leftover = Vec::new();
    for path in paths {
        match crate::shell::fileopen::prepare(path) {
            Some(file) => batch.push(if immediate { crate::shell::fileopen::for_double_click(file) } else { file }),
            None => leftover.push(path.clone()),
        }
    }
    if !batch.is_empty() {
        let owner = crate::app(|a| a.main.0 as isize);
        let source = if immediate { "dblclick" } else { "enter" };
        let started = if immediate {
            crate::shell::fileopen::launch_soon(source, owner, batch.clone())
        } else {
            crate::shell::fileopen::launch(source, owner, batch.clone())
        };
        if !started {
            for file in &batch {
                shell_open(&file.path);
            }
        }
    }
    for path in &leftover {
        shell_open(path);
    }
}

fn shell_open(path: &str) {
    unsafe {
        let _ = ShellExecuteW(None, windows::core::w!("open"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

fn land_recall(hwnd: HWND, st: &mut State, recall: &open::Recall) -> bool {
    // A folder-view apply that runs before the rows exist resets the scroll to
    // the focus. The recall is still here, so put the saved top back once the
    // rows can hold it.
    if !recall.focus.is_empty() {
        if let Some(index) = find_name(st, &recall.focus) {
            st.focus = index;
            // A reveal (Up, a search hit, Show in folder) selects that row.
            // History recall keeps the selection it stored.
            if recall.top.is_none() && recall.kept.is_none() {
                if let Some(&id) = st.rows.get(index) {
                    let len = st.model.as_ref().map(|model| model.listing().len()).unwrap_or(0);
                    st.sel.click_one(len, id);
                }
            }
        } else if !st.complete {
            return false;
        }
    }
    if let Some(top) = recall.top {
        restore_scroll(hwnd, st, top, recall.scroll_x, recall.scroll_y);
    } else if !recall.focus.is_empty() && find_name(st, &recall.focus).is_some() {
        reveal_focus(hwnd, st);
    }
    if let Some(kept) = recall.kept.clone() {
        if !land_kept_sel(st, &kept) && !st.complete {
            return false;
        }
    }
    true
}

/// Selection from a folder this list already showed. False while a named row
/// is still missing and the listing is not finished.
fn land_kept_sel(st: &mut State, kept: &super::keep::Kept) -> bool {
    let Some(model) = st.model.as_ref() else { return st.complete };
    let listing = model.listing();
    let len = listing.len();
    match &kept.sel {
        super::keep::KeptSel::All => {
            st.sel.select_all(len);
            true
        }
        super::keep::KeptSel::Names(names) => {
            if names.is_empty() {
                st.sel.clear();
                return true;
            }
            let mut ids = Vec::new();
            let mut missing = false;
            for name in names {
                match (0..len).find(|&index| listing.name(index).is_some_and(|row| row.eq_ignore_ascii_case(name))) {
                    Some(index) => ids.push(index as u32),
                    None => missing = true,
                }
            }
            if missing && !st.complete {
                return false;
            }
            st.sel.select_ids(len, &ids);
            if let Some(index) = (0..len).find(|&index| listing.name(index).is_some_and(|row| row.eq_ignore_ascii_case(&kept.anchor))) {
                st.sel.set_anchor(Some(index as u32));
            }
            true
        }
    }
}

/// Scroll and selection for `path` if this pane already showed it. History
/// recall wins when both exist: a back/forward click names its own place.
fn kept_recall(hwnd: HWND, path: &str) -> Option<open::Recall> {
    let pane = with_state(hwnd, |st| st.pane)?;
    let slot = live_slot(pane);
    let kept = super::keep::take(slot, path)?;
    Some(open::Recall::kept(kept))
}

fn live_slot(pane: usize) -> super::keep::Slot {
    let tab = crate::app(|a| a.s.tab);
    super::keep::Slot::Pane { tab, pane }
}

fn pane_tab_slot(tab: usize, pane: usize, index: usize) -> super::keep::Slot {
    super::keep::Slot::PaneTab { tab, pane, index }
}

/// Every native pane still on screen, stored under `tab`. A window-tab switch
/// parks those windows. A later eviction destroys them; the snapshot taken
/// here is what a cold return opens from.
pub(crate) fn remember_live(tab: usize) {
    let hwnds = crate::app(|a| {
        a.panes
            .iter()
            .flatten()
            .filter(|pane| pane.list.is_native() && !pane.native_hwnd.0.is_null())
            .map(|pane| pane.native_hwnd)
            .collect::<Vec<_>>()
    });
    remember_hwnds(tab, &hwnds);
}

/// The native lists of one parked window tab, stored under that tab. Called
/// just before those windows are destroyed.
pub(crate) fn remember_parked(tab: usize) {
    let hwnds = crate::app(|a| {
        a.park
            .get(tab)
            .map(|set| {
                set.iter()
                    .flatten()
                    .filter(|pane| pane.list.is_native() && !pane.native_hwnd.0.is_null())
                    .map(|pane| pane.native_hwnd)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    });
    remember_hwnds(tab, &hwnds);
}

fn remember_hwnds(tab: usize, hwnds: &[HWND]) {
    for hwnd in hwnds {
        with_state(*hwnd, |st| {
            if st.path.is_empty() || st.model.is_none() {
                return;
            }
            super::keep::store(super::keep::Slot::Pane { tab, pane: st.pane }, &st.path, kept_of(st));
        });
    }
}

/// Pane tab `to` is a copy of pane tab `from` and shows the same folder.
/// The list did not browse, so the copy starts with the scroll on screen.
pub(crate) fn copy_pane_tab_keep(pane: usize, from: usize, to: usize, path: &str) {
    if path.is_empty() || from == to {
        return;
    }
    let hwnd = native_hwnd(pane);
    let Some(kept) = with_state(hwnd, |st| (st.path.eq_ignore_ascii_case(path) && st.model.is_some()).then(|| kept_of(st))).flatten() else { return };
    let tab = crate::app(|a| a.s.tab);
    super::keep::store(pane_tab_slot(tab, pane, from), path, kept.clone());
    super::keep::store(pane_tab_slot(tab, pane, to), path, kept);
}

/// A pane tab is leaving `path`. The list window stays, so the destroy path
/// will not see this folder. `index` is the tab that was showing it.
pub(crate) fn remember_pane_tab(pane: usize, index: usize, path: &str) {
    if path.is_empty() {
        return;
    }
    let hwnd = native_hwnd(pane);
    let Some(kept) = with_state(hwnd, |st| {
        if !st.path.eq_ignore_ascii_case(path) || st.model.is_none() {
            return None;
        }
        Some(kept_of(st))
    })
    .flatten()
    else {
        return;
    };
    let tab = crate::app(|a| a.s.tab);
    super::keep::store(pane_tab_slot(tab, pane, index), path, kept);
}

/// The browse to a pane tab failed, so `path` is still on screen. Move the
/// snapshot taken for the switch back onto that tab.
pub(crate) fn restore_pane_tab(pane: usize, index: usize, path: &str) {
    if path.is_empty() {
        return;
    }
    let tab = crate::app(|a| a.s.tab);
    let Some(kept) = super::keep::take(pane_tab_slot(tab, pane, index), path) else { return };
    super::keep::store(live_slot(pane), path, kept);
}

/// The pane tab at `index` is about to be shown. Its snapshot becomes the
/// recall the next listing applies. No-op when this folder was never kept.
pub(crate) fn arm_pane_tab(pane: usize, index: usize, path: &str) {
    if path.is_empty() {
        return;
    }
    let tab = crate::app(|a| a.s.tab);
    let Some(kept) = super::keep::take(pane_tab_slot(tab, pane, index), path) else { return };
    set_recall_pane(pane, open::Recall::kept(kept));
}

/// A cold window tab is about to reopen `path` in `pane`. The snapshot is
/// taken: this open is what consumes it. A later leave writes a fresh one.
pub(crate) fn arm_pane_tab_as(tab: usize, pane: usize, path: &str) {
    if path.is_empty() {
        return;
    }
    let Some(kept) = super::keep::take(super::keep::Slot::Pane { tab, pane }, path) else { return };
    set_recall_pane(pane, open::Recall::kept(kept));
}

fn kept_of(st: &State) -> super::keep::Kept {
    let all = st.model.as_ref().is_some_and(|model| {
        let len = model.listing().len();
        len > 0 && st.sel.count_listing() == len
    });
    let sel = if all {
        super::keep::KeptSel::All
    } else {
        super::keep::KeptSel::Names(selected_names(st, usize::MAX))
    };
    super::keep::Kept {
        focus: focus_name_of(st),
        top: st.top,
        scroll_x: st.scroll_x,
        scroll_y: st.scroll_y,
        sel,
        anchor: anchor_name(st).unwrap_or_default(),
        view: st.view,
        sort: st.sort,
        group: st.group,
    }
}

fn restore_scroll(hwnd: HWND, st: &mut State, top: usize, scroll_x: i32, scroll_y: Option<i32>) {
    st.scroll_x = scroll_x;
    if st.icon() {
        if st.grouped() {
            ensure_flow(hwnd, st);
            if let Some(y) = scroll_y {
                let g = icon_geom(hwnd, st);
                st.scroll_y = group::clamp_scroll(y, st.flow.content_h(), g.body_h);
            }
            st.top = top.min(st.rows.len().saturating_sub(1));
        } else {
            let g = icon_geom(hwnd, st);
            st.top = g.rows.clamp_top(top, g.body_h);
        }
    } else if st.grouped() {
        ensure_flow(hwnd, st);
        let m = metrics(st.dpi);
        let gh = st.flow.detail_group_h(m.row_h);
        st.top = top.min(st.flow.detail_max_top(detail_body(hwnd, st), m.row_h, gh));
    } else {
        let page = body_page(hwnd, st.dpi);
        st.top = layout::clamp_top(top, st.rows.len(), page);
    }
    pin_anchor(st);
}

fn reveal_focus(hwnd: HWND, st: &mut State) {
    if st.rows.is_empty() {
        return;
    }
    st.focus = st.focus.min(st.rows.len() - 1);
    if st.grouped() {
        ensure_flow(hwnd, st);
        if st.icon() {
            let g = icon_geom(hwnd, st);
            st.scroll_y = st.flow.reveal_scroll(st.focus, st.scroll_y, g.body_h);
            st.top = st.focus;
        } else {
            let m = metrics(st.dpi);
            let visual = st.flow.detail_row_of_item(st.focus).unwrap_or(0);
            let gh = st.flow.detail_group_h(m.row_h);
            st.top = st.flow.detail_reveal(visual, st.top, detail_body(hwnd, st), m.row_h, gh);
        }
    } else if st.icon() {
        let g = icon_geom(hwnd, st);
        st.top = g.rows.reveal_item(st.focus, st.top, g.body_h);
    } else {
        let page = body_page(hwnd, st.dpi);
        st.top = layout::reveal(st.focus, st.top, page, st.rows.len());
    }
    pin_anchor(st);
}

fn pin_anchor(st: &mut State) {
    let index = if st.grouped() && !st.icon() {
        match st.flow.place_details(st.top) {
            Place::Item(index) => Some(index),
            _ => Some(st.focus),
        }
    } else if st.rows.is_empty() {
        None
    } else {
        Some(st.top.min(st.rows.len() - 1))
    };
    st.anchor = index.and_then(|index| st.rows.get(index).copied());
}

fn on_model(hwnd: HWND) {
    timing::mark("ui_model");
    let notes = with_state(hwnd, |st| st.model_slot.drain()).unwrap_or_default();
    with_state(hwnd, |st| {
        let mut skipped = Vec::new();
        for note in notes {
            if note.generation != st.generation.current() {
                continue;
            }
            let ptr = std::sync::Arc::as_ptr(note.model.listing()) as usize;
            let fresh = st.inflight.as_ref().is_some_and(|job| job.ptr == ptr && job.sort == note.model.spec() && job.filter == note.model.filter_spec());
            if !fresh {
                // Applying the deferred pass clears `inflight` before a type pass
                // in the same drain is considered. Keep that pass for the pick below.
                skipped.push(note.model);
                continue;
            }
            apply_model(hwnd, st, note.model);
            st.inflight = None;
        }
        if st.inflight.is_none() && st.model.as_ref().is_none_or(|model| !model.types_ready()) {
            if let Some(model) = pick_type_pass(st, skipped) {
                apply_model(hwnd, st, model);
            }
        }
    });
    let again = with_state(hwnd, |st| st.pending || (st.queued.is_some() && st.inflight.is_none())).unwrap_or(false);
    if again {
        with_state(hwnd, |st| st.pending = false);
        kick_model(hwnd);
    } else {
        let fill = with_state(hwnd, |st| {
            st.saw_first && st.model.as_ref().is_some_and(|model| !model.types_ready() && model.spec().column != Column::Type)
        })
        .unwrap_or(false);
        if fill {
            kick_model(hwnd);
        }
    }
    let (paint, skip_full) = with_state(hwnd, |st| {
        let paint = st.watch.take_paint();
        let skip_full = paint.is_none() && st.watch.relisting();
        (paint, skip_full)
    })
    .unwrap_or((None, false));
    if let Some(paint) = paint {
        present_delta(hwnd, paint);
    } else if !skip_full {
        sync_bars(hwnd);
        invalidate_full(hwnd, "data");
        unsafe { crate::update_status() };
    }
    pump_watch(hwnd);
}

fn apply_model(hwnd: HWND, st: &mut State, model: ListModel) {
    if st.watch.relisting() {
        let paint = install_kept(hwnd, st, model, None);
        st.complete = true;
        st.listing_done = true;
        st.failed = false;
        st.queued = None;
        st.inflight = None;
        st.watch.store_paint(paint);
        st.watch.finish_relist();
        return;
    }
    let applied = std::sync::Arc::as_ptr(model.listing()) as usize;
    if st.queued.as_ref().is_some_and(|queued| std::sync::Arc::as_ptr(queued) as usize == applied) {
        st.queued = None;
    } else if st.queued.is_some() {
        st.pending = true;
    }
    if st.listing_done && st.queued.is_none() {
        st.complete = true;
    }
    let old_names = listing_names(st);
    let old_ptr = st.model.as_ref().map(|model| std::sync::Arc::as_ptr(model.listing()) as usize);
    st.model = Some(model);
    let new_ptr = st.model.as_ref().map(|model| std::sync::Arc::as_ptr(model.listing()) as usize);
    if old_ptr != new_ptr {
        let new_names = listing_names(st);
        st.sel = st.sel.remap(&old_names, &new_names, &[]);
    }
    rebuild_rows(st);
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    let m = metrics(st.dpi);
    if st.grouped() {
        ensure_flow(hwnd, st);
        if st.icon() {
            let g = icon_geom(hwnd, st);
            let item = anchor_row(&st.rows, st.anchor, 1);
            st.focus = st.focus.min(st.rows.len().saturating_sub(1));
            st.scroll_y = st.flow.reveal_scroll(st.focus, st.flow.reveal_scroll(item, 0, g.body_h), g.body_h);
            st.top = item;
        } else {
            let body = (rc.bottom - m.header_h).max(0);
            let item = anchor_row(&st.rows, st.anchor, 1);
            let visual = st.flow.detail_row_of_item(item).unwrap_or(0);
            let gh = st.flow.detail_group_h(m.row_h);
            st.top = st.flow.detail_reveal(visual, visual, body, m.row_h, gh);
        }
    } else if st.icon() {
        let g = icon_geom(hwnd, st);
        let page_items = g.rows.full_from(0, g.body_h).saturating_mul(g.grid.columns.max(1)).max(1);
        let raw = anchor_row(&st.rows, st.anchor, page_items);
        let kept = g.rows.clamp_top(raw, g.body_h);
        st.top = g.rows.reveal_item(st.focus, kept, g.body_h);
    } else {
        let page = page_rows((rc.bottom - m.header_h).max(0), m.row_h);
        st.top = anchor_row(&st.rows, st.anchor, page);
    }
    if st.rows.is_empty() {
        st.focus = 0;
    } else if st.focus >= st.rows.len() {
        st.focus = st.rows.len() - 1;
    }
    if let Some(recall) = st.recall.clone() {
        if land_recall(hwnd, st, &recall) {
            st.recall = None;
        }
    }
    note_timing(st);
    st.icon_force = true;
    schedule_from(hwnd, st);
    drop_rename_if_stale(hwnd, st);
}

fn rebuild_rows(st: &mut State) {
    let focus_id = st.rows.get(st.focus).copied();
    let Some(model) = st.model.as_ref() else {
        st.rows.clear();
        st.flow = Flow::clear();
        st.layout_epoch = st.layout_epoch.wrapping_add(1);
        return;
    };
    let listing = model.listing();
    let order = model.view();
    let rule = st.hidden;
    st.rows = shown_rows(|index| listing.items().get(index as usize).map(|item| item.attrs), order, rule);
    apply_group(st, focus_id);
}

/// Group the flat filtered order. A second call starts from that order again, not from the grouped rows.
fn apply_group(st: &mut State, focus_id: Option<u32>) {
    if !st.group.grouped() {
        st.flow = Flow::clear();
        st.scroll_y = 0;
        st.layout_epoch = st.layout_epoch.wrapping_add(1);
        restore_focus(st, focus_id);
        return;
    }
    let flat = {
        let Some(model) = st.model.as_ref() else {
            st.flow = Flow::clear();
            return;
        };
        let listing = model.listing();
        shown_rows(|index| listing.items().get(index as usize).map(|item| item.attrs), model.view(), st.hidden)
    };
    st.rows = flat;
    let spec = st.group;
    let now = group::local_now();
    let week = group::locale_week_start();
    let started = std::time::Instant::now();
    let (items, bands) = {
        let model = st.model.as_ref().unwrap();
        let display = std::sync::Arc::clone(model.display());
        let listing = model.listing();
        group::partition(
            &st.rows,
            spec,
            |index| {
                let index = index as usize;
                match spec.key {
                    GroupKey::Name => {
                        let units = display.units(index).unwrap_or_else(|| listing.name_units(index).unwrap_or(&[]));
                        let ch = group::first_char(units).unwrap_or('\0');
                        SlotKey::Name(group::name_bucket(ch))
                    }
                    GroupKey::Date => {
                        let written = listing.items().get(index).map(|item| item.written).unwrap_or(0);
                        let civil = group::civil_from_filetime(written).unwrap_or(group::Civil::ymd(1601, 1, 1));
                        SlotKey::Date(group::date_bucket(civil, now, week))
                    }
                    GroupKey::Size => {
                        let item = listing.items().get(index);
                        let folder = item.is_some_and(|item| item.is_dir != 0);
                        SlotKey::Size(group::size_bucket(item.map(|item| item.size).unwrap_or(0), folder))
                    }
                    GroupKey::Type => SlotKey::Type(model.type_token(index)),
                    GroupKey::None => SlotKey::Type(0),
                }
            },
            |token| model.token_label(token).to_string(),
        )
    };
    st.group_us = started.elapsed().as_micros() as u64;
    if st.t0 != 0 {
        timing::mark_extra("group", &format!("us={}", st.group_us));
    }
    st.rows = items;
    let row_h = metrics(st.dpi).row_h;
    let group_h = crate::px(st.dpi, group::HEADER_DIP).max(1);
    st.flow = group::layout(spec, bands, &st.collapsed, 1, 1, row_h, group_h);
    st.layout_epoch = st.layout_epoch.wrapping_add(1);
    restore_focus(st, focus_id);
}

fn restore_focus(st: &mut State, focus_id: Option<u32>) {
    if st.rows.is_empty() {
        st.focus = 0;
        return;
    }
    if let Some(id) = focus_id {
        if let Some(index) = st.rows.iter().position(|&row| row == id) {
            st.focus = index;
            return;
        }
    }
    if st.focus >= st.rows.len() {
        st.focus = st.rows.len() - 1;
    }
}

fn ensure_flow(hwnd: HWND, st: &mut State) {
    if !st.group.grouped() || st.flow.bands.is_empty() {
        return;
    }
    let m = metrics(st.dpi);
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    let (columns, cell_w, cell_h, origin_x, content_w) = if st.icon() {
        let grid = grid::layout(st.view, st.dpi, rc.right, st.rows.len().max(1));
        (grid.columns, grid.cell_w, grid.cell_h, grid.origin_x, grid.content_w)
    } else {
        (1, rc.right.max(1), m.row_h, 0, 0)
    };
    let group_h = crate::px(st.dpi, group::HEADER_DIP).max(1);
    let varied = st.icon() && matches!(st.view, Mode::Medium | Mode::Large);
    if st.flow.columns == columns
        && st.flow.cell_w == cell_w
        && st.flow.cell_h == cell_h
        && st.flow.group_h == group_h
        && st.flow.origin_x == origin_x
        && st.flow.built == st.layout_epoch
    {
        return;
    }
    let lines = if varied { icon_line_counts(st, content_w) } else { Vec::new() };
    let bands = std::mem::take(&mut st.flow.bands);
    st.flow = group::layout(st.group, bands, &st.collapsed, columns, cell_w, cell_h, group_h);
    st.flow.origin_x = origin_x;
    if varied {
        let (short_dip, tall_dip) = grid::row_pitch_dip(st.view);
        group::assign_icon_rows(&mut st.flow, crate::px(st.dpi, short_dip), crate::px(st.dpi, tall_dip), &lines);
    }
    st.flow.built = st.layout_epoch;
}

fn icon_line_counts(st: &State, content_w: i32) -> Vec<u8> {
    let Some(model) = st.model.as_ref() else {
        return vec![1; st.rows.len()];
    };
    st.rows.iter().map(|&id| grid::name_lines(model.shown_units(id as usize), content_w, st.dpi)).collect()
}

fn relayout_group(hwnd: HWND, st: &mut State) {
    if st.flow.bands.is_empty() {
        return;
    }
    st.flow.cell_w = 0;
    ensure_flow(hwnd, st);
}

/// Collapse or expand one group header. Returns the client y from which the
/// list below needs repainting, or `None` when the band is gone.
fn toggle_band(hwnd: HWND, st: &mut State, band: usize) -> Option<i32> {
    let id = st.flow.bands.get(band)?.id.clone();
    group::toggle_collapsed(&mut st.collapsed, st.group.key, &id);
    relayout_group(hwnd, st);
    st.icon_gen = st.icon_gen.wrapping_add(1).max(1);
    icons::retire(st.icon_gen);
    thumbs::retire(st.icon_gen);
    st.icon_force = true;
    Some(group_client_y(hwnd, st, band))
}

fn note_timing(st: &mut State) {
    // The first-paint pump and the type-name follow-up both read `saw_first`.
    // The timing file is optional, so the flag has to move before that return.
    let first = !st.saw_first;
    st.saw_first = true;
    if st.t0 == 0 || !timing::enabled() {
        return;
    }
    if first {
        timing::write_line(st.t0, "first_rows");
    }
    if st.complete && !st.timed_complete {
        st.timed_complete = true;
        timing::write_line(st.t0, "complete");
    }
}

/// A type pass drained with the deferred pass. `inflight` matched only the first,
/// so the labels would otherwise be thrown away and the column would stay blank.
fn pick_type_pass(st: &State, skipped: Vec<ListModel>) -> Option<ListModel> {
    let sort = st.sort;
    let filter = st.filter.as_str();
    let want = st.queued.as_ref().map(|listing| std::sync::Arc::as_ptr(listing) as usize).or_else(|| st.model.as_ref().map(|model| std::sync::Arc::as_ptr(model.listing()) as usize))?;
    skipped.into_iter().rev().find(|model| {
        model.types_ready() && model.spec() == sort && model.filter_spec() == filter && std::sync::Arc::as_ptr(model.listing()) as usize == want
    })
}

fn kick_model(hwnd: HWND) {
    let mut req = None;
    with_state(hwnd, |st| {
        let Some(listing) = st.queued.clone().or_else(|| st.model.as_ref().map(|model| std::sync::Arc::clone(model.listing()))) else {
            return;
        };
        let ptr = std::sync::Arc::as_ptr(&listing) as usize;
        let sort = st.sort;
        let filter = st.filter.clone();
        let show_ext = st.show_ext;
        if st.inflight.as_ref().is_some_and(|job| job.ptr == ptr && job.sort == sort && job.filter == filter && job.show_ext == show_ext) {
            return;
        }
        if st.inflight.is_some() {
            st.pending = true;
            st.queued = Some(listing);
            return;
        }
        let base = st.model.as_ref().map(|model| model.keys().clone());
        st.inflight = Some(Inflight { ptr, sort, filter: filter.clone(), show_ext });
        st.queued = Some(std::sync::Arc::clone(&listing));
        req = Some(ModelRequest {
            listing,
            base_keys: base,
            sort,
            filter,
            generation: st.generation.current(),
            token: st.generation.token(),
            hwnd: hwnd.0 as isize,
            msg: WM_NATIVE_MODEL,
            slot: Arc::clone(&st.model_slot),
            t0: st.t0,
            defer_types: !st.saw_first && st.sort.column != Column::Type,
            show_ext: st.show_ext,
            dir: st.path.clone(),
        });
    });
    if let Some(req) = req {
        let _ = request_model(req);
    }
}

fn mods_of(wp: u32) -> Mods {
    let ctrl = wp & MK_CONTROL.0 != 0 || unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
    let shift = wp & MK_SHIFT.0 != 0 || unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
    match (ctrl, shift) {
        (true, true) => Mods::CtrlShift,
        (true, false) => Mods::Ctrl,
        (false, true) => Mods::Shift,
        (false, false) => Mods::Plain,
    }
}

fn listing_len(st: &State) -> usize {
    st.model.as_ref().map(|model| model.listing().len()).unwrap_or(0)
}

fn listing_names(st: &State) -> Vec<String> {
    let Some(model) = st.model.as_ref() else { return Vec::new() };
    let listing = model.listing();
    (0..listing.len()).filter_map(|index| listing.name(index)).collect()
}

fn row_selected(st: &State, view: usize) -> bool {
    st.rows.get(view).is_some_and(|id| st.sel.contains(*id))
}

fn paint_token(st: &State, view: usize) -> usize {
    if st.grouped() && !st.icon() { st.flow.detail_row_of_item(view).unwrap_or(view) } else { view }
}

fn client_size(hwnd: HWND) -> (i32, i32) {
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    (rc.right, rc.bottom)
}

fn visible_views(hwnd: HWND, st: &State) -> Vec<usize> {
    if st.rows.is_empty() {
        return Vec::new();
    }
    let (width, height) = client_size(hwnd);
    if st.grouped() && st.icon() {
        return st.flow.items_in_y(st.scroll_y, st.scroll_y.saturating_add(height));
    }
    if st.icon() {
        let g = icon_geom(hwnd, st);
        let range = g.rows.visible(st.top, g.body_h);
        return (range.start..range.end).collect();
    }
    let m = metrics(st.dpi);
    let body = (height - if st.grouped() { m.header_h } else { m.header_h }).max(0);
    let _ = width;
    if st.grouped() {
        let (start, end) = grouped_detail_band(st, body, m.row_h);
        let mut out = Vec::new();
        for visual in start..end {
            if let Place::Item(index) = st.flow.place_details(visual) {
                out.push(index);
            }
        }
        return out;
    }
    let (start, end) = visible_band(st.top, body, m.row_h, st.rows.len());
    (start..end).collect()
}

fn diff_tokens(hwnd: HWND, st: &State, before: &select::Selection) -> Vec<Option<usize>> {
    let changed = select::changed_views(&st.rows, before, &st.sel, visible_views(hwnd, st));
    let mut out = Vec::new();
    for view in changed {
        push_paint_token(&mut out, st, view);
        // The neighbour's shared edge gains or loses its border when this row flips.
        let (above, below) = detail_neighbors(st, view);
        if let Some(above) = above {
            push_paint_token(&mut out, st, above);
        }
        if let Some(below) = below {
            push_paint_token(&mut out, st, below);
        }
    }
    out
}

fn push_paint_token(out: &mut Vec<Option<usize>>, st: &State, view: usize) {
    if view >= st.rows.len() {
        return;
    }
    let token = Some(paint_token(st, view));
    if !out.contains(&token) {
        out.push(token);
    }
}

/// Item rows that share an edge with `view` in details. Icon cells do not join.
fn detail_neighbors(st: &State, view: usize) -> (Option<usize>, Option<usize>) {
    if st.icon() {
        return (None, None);
    }
    if st.grouped() {
        if st.flow.bands.is_empty() {
            return (None, None);
        }
        let Some(visual) = st.flow.detail_row_of_item(view) else { return (None, None) };
        let above = if visual > 0 { item_at_visual(st, visual - 1) } else { None };
        let below = item_at_visual(st, visual + 1);
        return (above, below);
    }
    let above = if view > 0 { Some(view - 1) } else { None };
    let below = if view + 1 < st.rows.len() { Some(view + 1) } else { None };
    (above, below)
}

fn item_at_visual(st: &State, visual: usize) -> Option<usize> {
    match st.flow.place_details(visual) {
        Place::Item(index) => Some(index),
        _ => None,
    }
}

fn click_row(hwnd: HWND, st: &mut State, view: usize, mods: Mods) -> Vec<Option<usize>> {
    let Some(id) = st.rows.get(view).copied() else { return Vec::new() };
    let before = st.sel.clone();
    let len = listing_len(st);
    match mods {
        Mods::Plain => st.sel.click_one(len, id),
        Mods::Ctrl => st.sel.toggle(len, id),
        Mods::Shift | Mods::CtrlShift => {
            let order = st.rows.clone();
            st.sel.shift_range(len, &order, id, mods == Mods::CtrlShift);
        }
    }
    diff_tokens(hwnd, st, &before)
}

fn clear_selection(hwnd: HWND, st: &mut State, keep: bool) -> Vec<Option<usize>> {
    if keep {
        return Vec::new();
    }
    let before = st.sel.clone();
    st.sel.clear();
    if let Some(&id) = st.rows.get(st.focus) {
        st.sel.set_anchor(Some(id));
    }
    diff_tokens(hwnd, st, &before)
}

fn body_edges(hwnd: HWND, st: &State) -> (i32, i32) {
    let (_w, h) = client_size(hwnd);
    let top = if st.icon() { 0 } else { metrics(st.dpi).header_h };
    (top, h)
}

fn band_outside(hwnd: HWND, st: &State) -> bool {
    let Some((_, y)) = st.pointer.cursor() else { return false };
    let (top, bottom) = body_edges(hwnd, st);
    select::edge_over(y, top, bottom) != 0
}

fn grouped_icon_hits(hwnd: HWND, st: &State, rect: select::Rect) -> Vec<usize> {
    let g = icon_geom(hwnd, st);
    let y0 = st.scroll_y.saturating_add(rect.top);
    let y1 = st.scroll_y.saturating_add(rect.bottom.max(rect.top.saturating_add(1)));
    let mut out = Vec::new();
    for index in st.flow.items_in_y(y0, y1) {
        let Some((x, y)) = st.flow.item_origin(index) else { continue };
        let top = y.saturating_sub(st.scroll_y);
        let cell = select::Rect { left: x, top, right: x.saturating_add(g.grid.cell_w), bottom: top.saturating_add(st.flow.item_h(index)) };
        if rect.intersects(cell) {
            out.push(index);
        }
    }
    out
}

fn icon_band_hits(rows: &grid::Rows, top: usize, client_w: i32, body_h: i32, band: select::Rect) -> Vec<usize> {
    let seen = rows.visible(top, body_h.max(band.bottom));
    let mut out = Vec::new();
    for index in seen.start..seen.end {
        let Some(cell) = rows.cell_rect(index, top, client_w, body_h.max(band.bottom)) else { continue };
        let rect = select::Rect { left: cell.left, top: cell.top, right: cell.right, bottom: cell.bottom };
        if band.intersects(rect) {
            out.push(index);
        }
    }
    out
}

fn band_ids(hwnd: HWND, st: &State, rect: select::Rect) -> Vec<u32> {
    let (width, _height) = client_size(hwnd);
    let views = if st.grouped() && st.icon() {
        grouped_icon_hits(hwnd, st, rect)
    } else if st.grouped() {
        let m = metrics(st.dpi);
        let gh = st.flow.detail_group_h(m.row_h);
        let top = st.top;
        let header_h = m.header_h;
        let row_h = m.row_h;
        let row_left = detail_strip(st);
        let flow = &st.flow;
        select::visual_hits_var(
            top,
            flow.detail_len(),
            width,
            row_left,
            rect,
            |visual| (flow.detail_screen_y(visual, top, header_h, row_h, gh), flow.detail_px_h(visual, row_h, gh)),
            |visual| match flow.place_details(visual) {
                Place::Item(index) => Some(index),
                _ => None,
            },
        )
    } else if st.icon() {
        let g = icon_geom(hwnd, st);
        icon_band_hits(&g.rows, st.top, width, g.body_h, rect)
    } else {
        let m = metrics(st.dpi);
        select::details_hits(st.top, st.rows.len(), m.header_h, m.row_h, width, detail_strip(st), rect)
    };
    views.into_iter().filter_map(|view| st.rows.get(view).copied()).collect()
}

fn refresh_band(hwnd: HWND, st: &mut State) -> (Vec<Option<usize>>, Option<select::Rect>) {
    let now = st.pointer.band_rect();
    let dirty_rect = match (st.band_drawn, now) {
        (Some(old), Some(new)) => Some(old.union(new)),
        (None, Some(new)) => Some(new),
        (Some(old), None) => Some(old),
        (None, None) => None,
    };
    st.band_drawn = now;
    let Some(rect) = now else { return (Vec::new(), dirty_rect) };
    let before = st.sel.clone();
    let hits = band_ids(hwnd, st, rect);
    let base = st.band_base.clone();
    let ctrl = st.pointer.band_ctrl();
    st.sel.apply_hits(listing_len(st), &base, &hits, ctrl);
    (diff_tokens(hwnd, st, &before), dirty_rect)
}

/// Paint the invalid region before the next input. The render target keeps its
/// last frame and presents it whole, so a deferred paint puts the old band and
/// the old hover edge back on screen.
fn flush_paint(hwnd: HWND) {
    unsafe { let _ = UpdateWindow(hwnd); }
}

fn invalidate_band(hwnd: HWND, rect: select::Rect) {
    // Empty space is not a row. The next partial paint fills only the clips it
    // is given, so the band it just left has to be one of them or the fill stays.
    let clear = band_clear_rect(PxRect { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom });
    with_state(hwnd, |st| {
        mark_paint(st, "band", false);
        if clear.right > clear.left && clear.bottom > clear.top && !st.pending_clear.contains(&clear) {
            st.pending_clear.push(clear);
        }
    });
    let band = RECT { left: clear.left, top: clear.top, right: clear.right, bottom: clear.bottom };
    counters::note_invalidate();
    unsafe { let _ = InvalidateRect(Some(hwnd), Some(&band), false); }
}

fn invalidate_chrome(hwnd: HWND) {
    let rows = with_state(hwnd, |st| {
        let mut views = visible_views(hwnd, st);
        views.retain(|&view| row_selected(st, view) || view == st.focus);
        views.into_iter().map(|view| Some(paint_token(st, view))).collect::<Vec<_>>()
    })
    .unwrap_or_default();
    invalidate_rows(hwnd, &rows, "focus");
}

fn arm_band_timer(hwnd: HWND) {
    // BAND_TIMER is the rubber-band autoscroll one-shot. The handler kills it
    // and calls this again only while the button is still down.
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(hwnd), BAND_TIMER, 30, None) };
}

fn kill_band_timer(hwnd: HWND) {
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), BAND_TIMER) };
}

fn kill_drag_timer_raw(hwnd: HWND) {
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), DRAG_SCROLL_TIMER) };
}

fn arm_drag_timer(hwnd: HWND) {
    // One-shot. A later DragOver must not set this again while it is armed:
    // a stream of drag moves would keep pushing the due time out.
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(hwnd), DRAG_SCROLL_TIMER, super::drag_scroll::TICK_MS, None) };
    let _ = with_state(hwnd, |st| st.drag_armed = true);
}

fn rename_blocks_drag(hwnd: HWND) -> bool {
    let guard = RENAME.lock().unwrap_or_else(|err| err.into_inner());
    guard.as_ref().is_some_and(|rename| hwnd.0.is_null() || rename.list == hwnd.0 as isize)
}

fn vert_room(hwnd: HWND, st: &State) -> (bool, bool) {
    if st.icon() && st.grouped() {
        let g = icon_geom(hwnd, st);
        let max = (st.flow.content_h() - g.body_h).max(0);
        return (st.scroll_y > 0, st.scroll_y < max);
    }
    if st.icon() {
        let g = icon_geom(hwnd, st);
        let max = g.rows.max_top(g.body_h).saturating_mul(g.grid.columns.max(1));
        return (st.top > 0, st.top < max);
    }
    if st.grouped() {
        let m = metrics(st.dpi);
        let gh = st.flow.detail_group_h(m.row_h);
        let max = st.flow.detail_max_top(detail_body(hwnd, st), m.row_h, gh);
        return (st.top > 0, st.top < max);
    }
    let page = body_page(hwnd, st.dpi).max(1);
    let max = clamp_top(usize::MAX, st.rows.len(), page);
    (st.top > 0, st.top < max)
}

fn horiz_room(hwnd: HWND, st: &State) -> (bool, bool, bool) {
    if st.icon() {
        return (false, false, false);
    }
    let (width, _) = client_size(hwnd);
    let max = (column_span(st) - width).max(0);
    if max <= 0 {
        return (false, false, false);
    }
    (true, st.scroll_x > 0, st.scroll_x < max)
}

fn drag_body(hwnd: HWND, st: &State) -> super::drag_scroll::Body {
    let (width, height) = client_size(hwnd);
    let top = if st.icon() { 0 } else { metrics(st.dpi).header_h };
    let (hscroll, _, _) = horiz_room(hwnd, st);
    super::drag_scroll::Body { left: 0, top, right: width, bottom: height, band: super::drag_scroll::band_px(st.dpi), hscroll }
}

enum DragAct {
    Keep,
    Arm,
    Kill,
}

enum DragTick {
    Wait,
    Stop,
    Go { dy: i32, dx: i32, screen_x: i32, screen_y: i32, key: u32, allowed: u32 },
}

fn classify_drag(hwnd: HWND, st: &mut State, at: POINT) -> DragAct {
    let (width, height) = client_size(hwnd);
    let Some(drag) = st.drag_scroll.as_ref() else { return DragAct::Kill };
    let screen_x = drag.screen_x;
    let screen_y = drag.screen_y;
    let key = drag.key;
    let allowed = drag.allowed;
    let prev_since = drag.since;
    if at.x < 0 || at.y < 0 || at.x >= width || at.y >= height {
        st.drag_scroll = Some(DragScroll { screen_x, screen_y, key, allowed, since: None });
        st.drag_armed = false;
        return DragAct::Kill;
    }
    ensure_flow(hwnd, st);
    let body = drag_body(hwnd, st);
    let zone = super::drag_scroll::zone(at.x, at.y, body);
    let since = if zone.active() { Some(prev_since.unwrap_or_else(std::time::Instant::now)) } else { None };
    st.drag_scroll = Some(DragScroll { screen_x, screen_y, key, allowed, since });
    let (up, down) = vert_room(hwnd, st);
    let (_, left, right) = horiz_room(hwnd, st);
    let elapsed = since.map(|start| start.elapsed().as_millis() as u64).unwrap_or(0);
    let delay = super::drag_scroll::delay_ms(unsafe { GetDoubleClickTime() });
    let can = super::drag_scroll::can_move(zone.vertical, zone.horizontal, up, down, left, right);
    match super::drag_scroll::arm_reason(elapsed, delay, zone.active(), can, true, false) {
        super::drag_scroll::Arm::Stop => {
            if !can {
                if let Some(drag) = st.drag_scroll.as_mut() {
                    drag.since = None;
                }
            }
            st.drag_armed = false;
            DragAct::Kill
        }
        super::drag_scroll::Arm::Wait | super::drag_scroll::Arm::Scroll if st.drag_armed => DragAct::Keep,
        super::drag_scroll::Arm::Wait | super::drag_scroll::Arm::Scroll => DragAct::Arm,
    }
}

fn plan_drag_tick(hwnd: HWND, st: &State) -> DragTick {
    let Some((since, screen_x, screen_y, key, allowed)) = st.drag_scroll.as_ref().map(|drag| (drag.since, drag.screen_x, drag.screen_y, drag.key, drag.allowed)) else {
        return DragTick::Stop;
    };
    let Some(since) = since else { return DragTick::Stop };
    let mut at = POINT { x: screen_x, y: screen_y };
    if unsafe { !ScreenToClient(hwnd, &mut at).as_bool() } {
        return DragTick::Stop;
    }
    let (width, height) = client_size(hwnd);
    if at.x < 0 || at.y < 0 || at.x >= width || at.y >= height {
        return DragTick::Stop;
    }
    let body = drag_body(hwnd, st);
    let zone = super::drag_scroll::zone(at.x, at.y, body);
    let (up, down) = vert_room(hwnd, st);
    let (_, left, right) = horiz_room(hwnd, st);
    let elapsed = since.elapsed().as_millis() as u64;
    let delay = super::drag_scroll::delay_ms(unsafe { GetDoubleClickTime() });
    let can = super::drag_scroll::can_move(zone.vertical, zone.horizontal, up, down, left, right);
    if super::drag_scroll::arm_reason(elapsed, delay, zone.active(), can, true, false) == super::drag_scroll::Arm::Wait {
        return DragTick::Wait;
    }
    if !zone.active() || !can {
        return DragTick::Stop;
    }
    let mut dy = super::drag_scroll::rows_delta(zone.vertical, zone.v_band);
    let mut dx = super::drag_scroll::px_delta(zone.horizontal, zone.h_band);
    let top = st.top as i32;
    if (dy < 0 && super::drag_scroll::clamped(dy, if up { top } else { 0 }, 0))
        || (dy > 0 && super::drag_scroll::clamped(dy, top, if down { top.saturating_add(1) } else { top }))
    {
        dy = 0;
    }
    if (dx < 0 && super::drag_scroll::clamped(dx, if left { st.scroll_x } else { 0 }, 0))
        || (dx > 0 && super::drag_scroll::clamped(dx, st.scroll_x, if right { st.scroll_x.saturating_add(1) } else { st.scroll_x }))
    {
        dx = 0;
    }
    if dy == 0 && dx == 0 {
        return DragTick::Stop;
    }
    DragTick::Go { dy, dx, screen_x, screen_y, key, allowed }
}

fn apply_drag_step(hwnd: HWND, st: &mut State, dy: i32, dx: i32) -> Option<(usize, usize, i32, i32)> {
    let prev = (st.top, st.focus, st.scroll_y, st.scroll_x);
    if dy != 0 {
        if st.icon() {
            let g = icon_geom(hwnd, st);
            scroll_icon(st, dy, &g, FocusRule::Clamp);
        } else {
            scroll_rows(hwnd, st, dy, body_page(hwnd, st.dpi), FocusRule::Clamp);
        }
    }
    if dx != 0 && !st.icon() {
        let (width, _) = client_size(hwnd);
        st.scroll_x = clamp_hscroll(st.scroll_x + dx, column_span(st), width);
    }
    let next = (st.top, st.focus, st.scroll_y, st.scroll_x);
    if next == prev {
        return None;
    }
    st.drop_epoch = st.drop_epoch.wrapping_add(1);
    Some(prev)
}

fn on_drag_scroll_tick(hwnd: HWND) {
    if rename_blocks_drag(hwnd) {
        end_drag_scroll(hwnd);
        return;
    }
    let plan = with_state(hwnd, |st| {
        ensure_flow(hwnd, st);
        plan_drag_tick(hwnd, st)
    });
    let Some(plan) = plan else { return };
    match plan {
        DragTick::Wait => arm_drag_timer(hwnd),
        DragTick::Stop => pause_drag_since(hwnd),
        DragTick::Go { dy, dx, screen_x, screen_y, key, allowed } => {
            interrupt_rename(hwnd, super::rename_click::Interrupt::Scrolled);
            let prev = with_state(hwnd, |st| apply_drag_step(hwnd, st, dy, dx));
            let Some(Some(prev)) = prev else {
                pause_drag_since(hwnd);
                return;
            };
            let next = with_state(hwnd, |st| (st.top, st.focus, st.scroll_y, st.scroll_x));
            let Some(next) = next else { return };
            let vert = prev.0 != next.0 || prev.2 != next.2;
            let horiz = prev.3 != next.3;
            if vert {
                finish_scroll(hwnd, prev.0, prev.1, prev.2);
            }
            if horiz {
                if !vert {
                    sync_bars(hwnd);
                }
                invalidate_full(hwnd, "scroll");
                unsafe { let _ = UpdateWindow(hwnd); }
            }
            refresh_drag_hot(hwnd, screen_x, screen_y, key, allowed);
        }
    }
}

fn pause_drag_since(hwnd: HWND) {
    // Leaving the band, or nothing left to scroll. The drag itself continues.
    if !super::drag_scroll::stops(super::drag_scroll::Stop::LeaveZone) || !super::drag_scroll::stops(super::drag_scroll::Stop::Clamped) {
        return;
    }
    let _ = with_state(hwnd, |st| {
        if let Some(drag) = st.drag_scroll.as_mut() {
            drag.since = None;
        }
        st.drag_armed = false;
    });
    kill_drag_timer_raw(hwnd);
}

fn refresh_drag_hot(hwnd: HWND, screen_x: i32, screen_y: i32, key: u32, allowed: u32) {
    let Some(target) = clone_drop_target(hwnd) else { return };
    let mut effect = DROPEFFECT(allowed);
    let point = POINTL { x: screen_x, y: screen_y };
    let _ = unsafe { target.DragOver(MODIFIERKEYS_FLAGS(key), point, &mut effect) };
}

/// Forget the OLE autoscroll. Safe when no drag is active. Kills the timer
/// and invalidates the drop cache.
pub(crate) fn end_drag_scroll(hwnd: HWND) {
    // DragLeave, Drop, cancel, hide, and destroy all come through here.
    if !super::drag_scroll::stops(super::drag_scroll::Stop::DragLeave)
        || !super::drag_scroll::stops(super::drag_scroll::Stop::Drop)
        || !super::drag_scroll::stops(super::drag_scroll::Stop::Cancel)
        || !super::drag_scroll::stops(super::drag_scroll::Stop::Hidden)
        || !super::drag_scroll::stops(super::drag_scroll::Stop::Destroyed)
        || !super::drag_scroll::stops(super::drag_scroll::Stop::RenameOpen)
        || !super::drag_scroll::stops(super::drag_scroll::Stop::NotOverList)
    {
        return;
    }
    kill_drag_timer_raw(hwnd);
    let _ = with_state(hwnd, |st| {
        st.drag_scroll = None;
        st.drag_armed = false;
        st.drop_epoch = st.drop_epoch.wrapping_add(1);
    });
}

/// Record the latest screen point from DragEnter or DragOver and arm the
/// one-shot when that point sits in a scroll band.
pub(crate) fn note_drag_scroll(hwnd: HWND, screen_x: i32, screen_y: i32, key: u32, allowed: u32) {
    if hwnd.0.is_null() || unsafe { !IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    if rename_blocks_drag(hwnd) {
        end_drag_scroll(hwnd);
        return;
    }
    let mut at = POINT { x: screen_x, y: screen_y };
    if unsafe { !ScreenToClient(hwnd, &mut at).as_bool() } {
        end_drag_scroll(hwnd);
        return;
    }
    let action = with_state(hwnd, |st| {
        if st.drag_scroll.is_none() {
            st.drag_scroll = Some(DragScroll { screen_x, screen_y, key, allowed, since: None });
        } else if let Some(drag) = st.drag_scroll.as_mut() {
            drag.screen_x = screen_x;
            drag.screen_y = screen_y;
            drag.key = key;
            drag.allowed = allowed;
        }
        classify_drag(hwnd, st, at)
    });
    match action {
        Some(DragAct::Arm) => arm_drag_timer(hwnd),
        Some(DragAct::Kill) => kill_drag_timer_raw(hwnd),
        Some(DragAct::Keep) | None => {}
    }
}

pub(crate) fn drop_epoch(hwnd: HWND) -> u64 {
    with_state(hwnd, |st| st.drop_epoch).unwrap_or(0)
}

pub(crate) fn client_to_screen_point(hwnd: HWND, x: i32, y: i32) -> Option<POINT> {
    if hwnd.0.is_null() {
        return None;
    }
    let mut pt = POINT { x, y };
    unsafe { ClientToScreen(hwnd, &mut pt).as_bool().then_some(pt) }
}

/// Client point for a harness drag held in a scroll band.
pub(crate) fn zone_client(hwnd: HWND, edge: &str) -> Option<(i32, i32)> {
    with_state(hwnd, |st| {
        ensure_flow(hwnd, st);
        let body = drag_body(hwnd, st);
        super::drag_scroll::sample_point(&body, edge)
    })
    .flatten()
}

fn kill_rename_timer(hwnd: HWND) {
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(hwnd), RENAME_TIMER) };
}

fn arm_rename_timer(hwnd: HWND) {
    let ms = unsafe { GetDoubleClickTime() }.max(1);
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(hwnd), RENAME_TIMER, ms, None) };
}

/// Kill a slow-click that this event does not leave armed. Safe when no timer
/// is running. Do not call this from inside `with_state`: it borrows the state.
fn interrupt_rename(hwnd: HWND, why: super::rename_click::Interrupt) {
    if hwnd.0.is_null() {
        return;
    }
    let waiting = with_state(hwnd, |st| st.rename_wait.is_some()).unwrap_or(false);
    if super::rename_click::still_waiting(waiting, why) {
        return;
    }
    let _ = with_state(hwnd, |st| {
        st.rename_down = None;
        st.rename_wait = None;
    });
    kill_rename_timer(hwnd);
}

/// Clear a slow-click from inside `with_state`. Every interrupt kills it.
fn drop_rename_for(st: &mut State, hwnd: HWND, why: super::rename_click::Interrupt) {
    if super::rename_click::still_waiting(st.rename_wait.is_some(), why) {
        return;
    }
    st.rename_down = None;
    st.rename_wait = None;
    kill_rename_timer(hwnd);
}

fn drop_rename_if_stale(hwnd: HWND, st: &mut State) {
    let stale = st.rename_wait.as_ref().is_some_and(|wait| !rename_wait_intact(st, wait));
    if stale {
        st.rename_down = None;
        st.rename_wait = None;
        kill_rename_timer(hwnd);
    }
}

fn rename_wait_intact(st: &State, wait: &RenameWait) -> bool {
    st.path.eq_ignore_ascii_case(&wait.path)
        && st.top == wait.top
        && st.scroll_x == wait.scroll_x
        && st.scroll_y == wait.scroll_y
        && rename_item_same(st, wait)
}

fn rename_item_same(st: &State, wait: &RenameWait) -> bool {
    let Some(view) = st.rows.iter().position(|id| *id == wait.id) else {
        return false;
    };
    st.focus == view && st.focus == wait.focus && st.sel.count_order(&st.rows) == 1 && row_selected(st, view)
}

fn maybe_arm_rename(hwnd: HWND, down: RenameDown, x: i32, y: i32, dragged: bool) {
    let cx = unsafe { GetSystemMetrics(SM_CXDRAG) }.max(4);
    let cy = unsafe { GetSystemMetrics(SM_CYDRAG) }.max(4);
    let moved = dragged || super::rename_click::beyond_drag(x - down.x, y - down.y, cx, cy);
    let release = super::rename_click::Release {
        was_single_selected_focused: down.was_single_selected_focused,
        pane_was_active: down.pane_was_active,
        list_had_focus: down.list_had_focus,
        part: down.part,
        mods: super::rename_click::Mods { ctrl: down.ctrl, shift: down.shift, alt: down.alt },
        moved_beyond_drag: moved,
    };
    if !super::rename_click::arm_on_release(release) {
        return;
    }
    let Some(wait) = with_state(hwnd, |st| {
        if !rename_item_same(st, &RenameWait {
            id: down.id,
            focus: st.focus,
            top: st.top,
            scroll_x: st.scroll_x,
            scroll_y: st.scroll_y,
            path: st.path.clone(),
            pane: st.pane,
        }) {
            return None;
        }
        Some(RenameWait {
            id: down.id,
            focus: st.focus,
            top: st.top,
            scroll_x: st.scroll_x,
            scroll_y: st.scroll_y,
            path: st.path.clone(),
            pane: st.pane,
        })
    })
    .flatten()
    else {
        return;
    };
    let _ = with_state(hwnd, |st| st.rename_wait = Some(wait));
    arm_rename_timer(hwnd);
}

fn on_rename_timer(hwnd: HWND) {
    let ready = with_state(hwnd, |st| {
        let wait = st.rename_wait.take()?;
        let same = rename_item_same(st, &wait);
        let folder_same = st.path.eq_ignore_ascii_case(&wait.path);
        let scroll_same = st.top == wait.top && st.scroll_x == wait.scroll_x && st.scroll_y == wait.scroll_y;
        Some((wait.pane, same, folder_same, scroll_same))
    });
    let Some((pane, same, folder_same, scroll_same)) = ready.flatten() else { return };
    let elapsed = super::rename_click::Elapsed {
        waiting: true,
        same_single_selected_focused: same,
        folder_same,
        scroll_same,
        focus_still_on_list: unsafe { GetFocus() } == hwnd,
        pane_still_active: crate::active_pane() == pane,
    };
    if super::rename_click::start_on_elapsed(elapsed) {
        begin_rename(pane);
    }
}

fn rename_down_of(hwnd: HWND, st: &mut State, hit: Hit, x: i32, y: i32, mods: Mods, alt: bool, pane_was_active: bool, list_had_focus: bool) -> RenameDown {
    let (ctrl, shift) = match mods {
        Mods::Plain => (false, false),
        Mods::Ctrl => (true, false),
        Mods::Shift => (false, true),
        Mods::CtrlShift => (true, true),
    };
    let (id, was, part) = match hit {
        Hit::Row(view) => {
            let id = st.rows.get(view).copied().unwrap_or(u32::MAX);
            let was = st.sel.count_order(&st.rows) == 1 && row_selected(st, view) && st.focus == view;
            (id, was, row_rename_part(hwnd, st, view, x, y))
        }
        _ => (u32::MAX, false, super::rename_click::Part::Blank),
    };
    RenameDown { x, y, id, part, was_single_selected_focused: was, pane_was_active, list_had_focus, ctrl, shift, alt }
}

fn row_rename_part(hwnd: HWND, st: &mut State, view: usize, x: i32, y: i32) -> super::rename_click::Part {
    let text_w = shown_name_px(st, view);
    if st.icon() {
        return icon_rename_part(hwnd, st, view, x, y, text_w);
    }
    let m = metrics(st.dpi);
    let columns: Vec<_> = shown_of(st)
        .iter()
        .map(|column| super::rename_click::ColumnSpan {
            name: *column == Column::Name,
            width: st.widths[layout::col_index(*column)],
        })
        .collect();
    if st.grouped() {
        // Group headers break the flat row pitch. The row was already resolved.
        return super::rename_click::detail_x_part(x.saturating_add(st.scroll_x), m.pad_x, m.icon, m.icon_gap, text_w, &columns);
    }
    let count = st.rows.len();
    super::rename_click::detail_part(x, y, st.scroll_x, m.header_h, m.row_h, st.top, count, m.pad_x, m.icon, m.icon_gap, text_w, &columns)
}

fn icon_rename_part(hwnd: HWND, st: &mut State, view: usize, x: i32, y: i32, text_w: i32) -> super::rename_click::Part {
    let Some((cell_x, cell_y, cell_w, cell_h, icon, lines)) = icon_cell_box(hwnd, st, view) else {
        return super::rename_click::Part::Blank;
    };
    let box_w = icon_content_w(hwnd, st).unwrap_or(cell_w).min(cell_w);
    let (pad, gap) = if lines <= 1 {
        (crate::px(st.dpi, 4), crate::px(st.dpi, 2))
    } else {
        grid::icon_pad_gap_px(st.view.icon_dip(), st.dpi)
    };
    super::rename_click::icon_part(x - cell_x, y - cell_y, box_w, cell_h, pad, icon, gap, lines, text_w)
}

/// Label lines for a grouped icon cell: one when its row is the short step, else `full`.
fn grouped_label_lines(st: &State, h: i32, full: u8) -> u8 {
    let (short_dip, _) = grid::row_pitch_dip(st.view);
    if h < st.flow.cell_h && h <= crate::px(st.dpi, short_dip) { 1 } else { full }
}

fn icon_content_w(hwnd: HWND, st: &State) -> Option<i32> {
    Some(icon_geom(hwnd, st).grid.content_w)
}

fn icon_label_lines(g: &IconGeom, index: usize) -> u8 {
    if g.rows.uniform() {
        g.grid.lines
    } else {
        g.rows.row_lines(index / g.grid.columns.max(1))
    }
}

fn icon_cell_box(hwnd: HWND, st: &mut State, view: usize) -> Option<(i32, i32, i32, i32, i32, u8)> {
    if st.grouped() {
        ensure_flow(hwnd, st);
    }
    let g = icon_geom(hwnd, st);
    let (cell_x, cell_y, cell_h, lines) = if st.grouped() {
        let (ox, oy) = st.flow.item_origin(view)?;
        let h = st.flow.item_h(view);
        let lines = grouped_label_lines(st, h, g.grid.lines);
        (ox, oy.saturating_sub(st.scroll_y), h, lines)
    } else {
        let (w, h) = client_size(hwnd);
        let rect = g.rows.cell_rect(view, st.top, w, h)?;
        (rect.left, rect.top, rect.bottom - rect.top, icon_label_lines(&g, view))
    };
    Some((cell_x, cell_y, g.grid.cell_w, cell_h, g.grid.icon, lines))
}

/// Width of the name the row paints. The edit still uses the real file name.
fn shown_name_px(st: &mut State, view: usize) -> i32 {
    let name = {
        let Some(model) = st.model.as_ref() else { return 0 };
        let Some(&row) = st.rows.get(view) else { return 0 };
        model.shown_name(row as usize)
    };
    if name.is_empty() {
        return 0;
    }
    let em = if st.icon() { (crate::LIST_FONT_BODY * st.dpi.max(96) / 96).max(1) } else { layout::explorer_font_px(st.dpi) };
    let char_w = (em * 3 / 5).max(1);
    text_px(st.renderer.as_mut(), &name, layout::col_index(Column::Name), false, char_w)
}

fn on_up(hwnd: HWND, (x, y): (i32, i32)) {
    let header_sort = with_state(hwnd, |st| {
        let drag = st.reorder.take()?;
        if drag.active {
            None
        } else if route::route(Gesture::Header) == Route::Handle {
            st.sort = next_sort(st.sort, drag.column);
            st.sort_dirty = true;
            Some(st.pane)
        } else {
            None
        }
    })
    .flatten();
    if let Some(pane) = header_sort {
        kick_model(hwnd);
        invalidate_header(hwnd, "sort");
        unsafe { crate::save_view(pane) };
    }
    let (down, pointer_drag) = with_state(hwnd, |st| (st.rename_down.take(), st.pointer.dragging())).unwrap_or((None, false));
    let acted = with_state(hwnd, |st| {
        let dragged = st.drag.take().is_some();
        if dragged {
            st.columns_dirty = true;
        }
        let effect = st.pointer.up();
        let rect = st.band_drawn.take();
        let rows = match effect {
            Effect::Click { view, mods } => {
                st.focus = view;
                click_row(hwnd, st, view, mods)
            }
            _ => Vec::new(),
        };
        (rows, rect, dragged, st.pane)
    });
    kill_band_timer(hwnd);
    unsafe { let _ = ReleaseCapture(); }
    if let Some((rows, rect, dragged, pane)) = acted {
        if !rows.is_empty() {
            invalidate_rows(hwnd, &rows, "select");
        }
        if let Some(rect) = rect {
            invalidate_band(hwnd, rect);
        }
        refresh_chrome(hwnd);
        if dragged {
            unsafe { crate::save_view(pane) };
        }
        flush_paint(hwnd);
    }
    if let Some(down) = down {
        maybe_arm_rename(hwnd, down, x, y, pointer_drag);
    }
}

fn cancel_header_reorder(hwnd: HWND) -> bool {
    let cancelled = with_state(hwnd, |st| {
        let drag = st.reorder.take()?;
        st.shown = drag.snapshot;
        Some(())
    })
    .flatten()
    .is_some();
    if cancelled {
        unsafe { let _ = ReleaseCapture(); }
        invalidate_full(hwnd, "reorder");
    }
    cancelled
}

fn on_capture_lost(hwnd: HWND) {
    if cancel_header_reorder(hwnd) {
        return;
    }
    let acted = with_state(hwnd, |st| {
        // Mouse up already took a completed click. A lost capture is not one.
        st.rename_down = None;
        let dragged = st.drag.take().is_some();
        if dragged {
            st.columns_dirty = true;
        }
        let pane = st.pane;
        if st.pointer.cancel() != Effect::BandCancel {
            return Some((dragged, pane, None));
        }
        let before = st.sel.clone();
        st.sel = st.band_base.clone();
        let rows = diff_tokens(hwnd, st, &before);
        let rect = st.band_drawn.take();
        Some((dragged, pane, Some((rows, rect))))
    });
    kill_band_timer(hwnd);
    let Some((dragged, pane, band)) = acted.flatten() else { return };
    if let Some((rows, rect)) = band {
        if !rows.is_empty() {
            invalidate_rows(hwnd, &rows, "select");
        }
        if let Some(rect) = rect {
            invalidate_band(hwnd, rect);
        }
        flush_paint(hwnd);
    }
    if dragged {
        unsafe { crate::save_view(pane) };
    }
}

fn on_band_tick(hwnd: HWND) {
    let acted = with_state(hwnd, |st| {
        if !st.pointer.banding() {
            return None;
        }
        let Some((_, y)) = st.pointer.cursor() else { return None };
        let (top, bottom) = body_edges(hwnd, st);
        let over = select::edge_over(y, top, bottom);
        let elapsed = st.band_at.map(|start| start.elapsed().as_millis() as u64).unwrap_or(30);
        st.band_at = Some(std::time::Instant::now());
        let delta = select::autoscroll_rows(over, elapsed);
        let mut scrolled = None;
        if delta != 0 {
            let prev = (st.top, st.focus, st.scroll_y);
            if st.icon() {
                let g = icon_geom(hwnd, st);
                scroll_icon(st, delta, &g, FocusRule::Clamp);
            } else {
                scroll_rows(hwnd, st, delta, body_page(hwnd, st.dpi), FocusRule::Clamp);
            }
            scrolled = Some(prev);
        }
        let (rows, rect) = refresh_band(hwnd, st);
        Some((scrolled, rows, rect, over != 0))
    });
    let Some(Some((scrolled, rows, rect, outside))) = acted else { return };
    if let Some((top, focus, y)) = scrolled {
        finish_scroll(hwnd, top, focus, y);
    }
    if !rows.is_empty() {
        invalidate_rows(hwnd, &rows, "select");
    }
    if let Some(rect) = rect {
        invalidate_band(hwnd, rect);
    }
    flush_paint(hwnd);
    if outside {
        arm_band_timer(hwnd);
    }
}

fn cancel_band(hwnd: HWND) -> bool {
    let active = with_state(hwnd, |st| st.pointer.banding()).unwrap_or(false);
    if !active {
        return false;
    }
    on_capture_lost(hwnd);
    unsafe { let _ = ReleaseCapture(); }
    true
}

fn toggle_focus(hwnd: HWND) {
    let rows = with_state(hwnd, |st| {
        let view = st.focus;
        let Some(id) = st.rows.get(view).copied() else { return Vec::new() };
        let before = st.sel.clone();
        st.sel.toggle(listing_len(st), id);
        let mut dirty = diff_tokens(hwnd, st, &before);
        dirty.push(Some(paint_token(st, view)));
        dirty
    })
    .unwrap_or_default();
    invalidate_rows(hwnd, &rows, "select");
    refresh_chrome(hwnd);
}

fn select_all(hwnd: HWND) {
    let rows = with_state(hwnd, |st| {
        let before = st.sel.clone();
        let len = listing_len(st);
        if st.rows.len() == len {
            st.sel.select_all(len);
        } else {
            let ids = st.rows.clone();
            st.sel.select_ids(len, &ids);
        }
        diff_tokens(hwnd, st, &before)
    })
    .unwrap_or_default();
    invalidate_rows(hwnd, &rows, "select");
    refresh_chrome(hwnd);
}

fn child_path(st: &State, view: usize) -> Option<(String, bool)> {
    let row = listed_size(st, view)?;
    Some((row.path, row.folder))
}

fn listed_size(st: &State, view: usize) -> Option<ListedSize> {
    let model = st.model.as_ref()?;
    let index = *st.rows.get(view)? as usize;
    let listing = model.listing();
    let item = listing.items().get(index)?;
    let name = listing.name(index)?;
    if name.is_empty() {
        return None;
    }
    let path = if st.path.ends_with(['\\', '/']) { format!("{}{name}", st.path) } else { format!("{}\\{name}", st.path) };
    Some(ListedSize { path, folder: item.is_dir != 0, bytes: item.size })
}

fn label_of(st: &State, view: usize) -> Option<(String, String)> {
    let model = st.model.as_ref()?;
    let index = *st.rows.get(view)? as usize;
    let name = model.shown_name(index);
    let row = listed_size(st, view)?;
    (!name.is_empty()).then_some((row.path, name))
}

/// The status line, preview, and Quick Look read this list. Call after the
/// selection or focus has already been written, never from inside `with_state`.
fn refresh_chrome(hwnd: HWND) {
    let Some(pane) = with_state(hwnd, |st| st.pane) else { return };
    if !showing(pane) {
        return;
    }
    unsafe { crate::update_status() };
}

fn on_move(hwnd: HWND, (x, y): (i32, i32), left: bool, right: bool) {
    if super::drag::busy() {
        return;
    }
    if left {
        let moved = with_state(hwnd, |st| {
            let drag = st.reorder.as_mut()?;
            let threshold = unsafe { GetSystemMetrics(SM_CXDRAG) }.max(1);
            if !drag.active && !layout::header_drag_past(x - drag.origin_x, y - drag.origin_y, threshold) {
                return Some(false);
            }
            drag.active = true;
            let content_x = x.saturating_add(st.scroll_x);
            let slot = layout::reorder_slot(&drag.snapshot, drag.from, content_x, &st.widths);
            let next = layout::moved_columns(&drag.snapshot, drag.from, slot);
            let changed = next != st.shown;
            if changed {
                st.shown = next;
            }
            Some(changed)
        });
        if let Some(changed) = moved.flatten() {
            if changed {
                invalidate_full(hwnd, "reorder");
            }
            return;
        }
    }
    let mut drag_out: Option<(String, Vec<String>, u32)> = None;
    let mut resize = false;
    let mut warm_path = None;
    let mut rows = Vec::new();
    let mut groups = Vec::new();
    let mut groups_band: Option<select::Rect> = None;
    let mut arm_band = false;
    with_state(hwnd, |st| {
        if let Some(drag) = st.drag.as_ref() {
            let m = metrics(st.dpi);
            let width = layout::resize_width(drag.origin_w + (x - drag.origin_x), m.min_col);
            if width != st.widths[drag.index] {
                st.widths[drag.index] = width;
                resize = true;
            }
            return;
        }
        if left || right {
            let slop = unsafe { GetSystemMetrics(SM_CXDRAG) }.max(4);
            if left {
            match st.pointer.move_to(x, y, true, slop) {
                Effect::DragOut => {
                    // A drag is not a slow click. The whole selection, in view
                    // order. A plain click on a selected row has not cleared
                    // the others yet.
                    drop_rename_for(st, hwnd, super::rename_click::Interrupt::Drag);
                    let paths = selected_paths_of(st, 1_000_000).into_iter().map(|(path, _)| path).collect();
                    drag_out = Some((st.path.clone(), paths, MK_LBUTTON.0));
                    return;
                }
                Effect::BandStart => {
                    st.band_base = st.sel.clone();
                    st.band_at = Some(std::time::Instant::now());
                    let (dirty, rect) = refresh_band(hwnd, st);
                    rows.extend(dirty);
                    if let Some(rect) = rect {
                        groups_band = Some(rect);
                    }
                    arm_band = true;
                }
                Effect::BandMove => {
                    let (dirty, rect) = refresh_band(hwnd, st);
                    rows.extend(dirty);
                    if let Some(rect) = rect {
                        groups_band = Some(rect);
                    }
                    if band_outside(hwnd, st) {
                        arm_band = true;
                    }
                }
                _ => {}
            }
            } else if let Some(press) = st.right.as_ref() {
                if select::right_drag(press.place, x - press.x, y - press.y, slop) {
                    let paths = selected_paths_of(st, 1_000_000).into_iter().map(|(path, _)| path).collect();
                    st.right = None;
                    st.pointer.begin_drag();
                    drag_out = Some((st.path.clone(), paths, MK_RBUTTON.0));
                    return;
                }
            }
        }
        let hit = hit_of(hwnd, st, x, y);
        let hover = match hit {
            Hit::Row(row) => Some(row),
            _ => None,
        };
        let hot = match hit {
            Hit::Group(band) => Some(band),
            _ => None,
        };
        if st.hot_group != hot {
            if let Some(old) = st.hot_group {
                groups.push(old);
            }
            if let Some(band) = hot {
                groups.push(band);
            }
            st.hot_group = hot;
        }
        let changed = hover_paint_rows(st.hover, hover, st.rows.len());
        if !changed.is_empty() {
            st.hover = hover;
            rows.extend(changed.into_iter().map(Some));
            if hover.is_some() {
                warm_path = Some(st.path.clone());
            }
        }
    });
    if let Some((folder, paths, button)) = drag_out {
        // The drawn list owns this gesture. Explorer is not opened for it.
        if route::route(Gesture::DragStart) != Route::Handle {
            with_state(hwnd, |st| st.pointer.finish_drag());
            unsafe { let _ = MessageBeep(MB_ICONWARNING); }
            return;
        }
        // SHDoDragDrop takes the pointer. Capture from the click would keep it.
        unsafe { let _ = ReleaseCapture(); }
        let origin = POINT { x: (x - 24).max(0), y: (y - 16).max(0) };
        let span = SIZE { cx: 200, cy: 36 };
        let report = if paths.is_empty() {
            super::drag::DragReport { entered: false, image: false, count: 0, width: 0, height: 0, pixels: Vec::new() }
        } else {
            unsafe { super::drag::begin(&folder, &paths, hwnd, origin, span, button) }
        };
        with_state(hwnd, |st| st.pointer.finish_drag());
        if !report.entered {
            unsafe { let _ = MessageBeep(MB_ICONWARNING); }
        }
        return;
    }
    track_leave(hwnd);
    if arm_band {
        arm_band_timer(hwnd);
    }
    if resize {
        invalidate_full(hwnd, "size");
    } else if !rows.is_empty() {
        invalidate_rows(hwnd, &rows, "select");
    }
    if let Some(rect) = groups_band {
        invalidate_band(hwnd, rect);
    }
    let groups_dirty = !groups.is_empty();
    for band in groups {
        invalidate_group(hwnd, band);
    }
    if let Some(path) = warm_path {
        // Background warm of this folder. The menu does not wait for it.
        crate::shell::warmup::note_list_folder(&path);
    }
    if resize || !rows.is_empty() || groups_band.is_some() || groups_dirty {
        flush_paint(hwnd);
    }
}

struct RightPress {
    x: i32,
    y: i32,
    shift: bool,
    place: select::ClickPlace,
}

fn context_chord(vk: u16, ctrl: bool, alt: bool, shift: bool) -> bool {
    if ctrl || alt {
        return false;
    }
    vk == VK_APPS.0 || (shift && vk == VK_F10.0)
}

fn shift_click(wp: u32) -> bool {
    let posted = wp & MK_SHIFT.0 != 0 || KEY_SHIFT.with(|cell| cell.get());
    let key = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
    select::extended_verbs(key, posted)
}

fn place_of(st: &State, hit: Hit) -> (select::ClickPlace, Option<usize>) {
    match hit {
        Hit::Row(view) => (select::ClickPlace::Item { selected: row_selected(st, view) }, Some(view)),
        Hit::None => (select::ClickPlace::Background, None),
        _ => (select::ClickPlace::Ignore, None),
    }
}

fn apply_menu_select(hwnd: HWND, st: &mut State, effect: select::ClickMenu, view: Option<usize>) -> Vec<Option<usize>> {
    let select::ClickMenu::SelectOnly = effect else { return Vec::new() };
    let Some(view) = view else { return Vec::new() };
    let mut rows = click_row(hwnd, st, view, Mods::Plain);
    let old = st.focus;
    st.focus = view;
    if old != view {
        rows.push(Some(paint_token(st, old)));
        rows.push(Some(paint_token(st, view)));
    }
    rows
}

fn screen_of(hwnd: HWND, x: i32, y: i32) -> POINT {
    let mut pt = POINT { x, y };
    unsafe { let _ = ClientToScreen(hwnd, &mut pt); }
    pt
}

fn on_right_down(hwnd: HWND, (x, y): (i32, i32), wp: u32) {
    let shift = shift_click(wp);
    let mut rows = Vec::new();
    let mut capture = false;
    with_state(hwnd, |st| {
        let hit = hit_of(hwnd, st, x, y);
        let (place, view) = place_of(st, hit);
        let effect = select::click_menu(place);
        rows = apply_menu_select(hwnd, st, effect, view);
        st.right = Some(RightPress { x, y, shift, place });
        capture = matches!(place, select::ClickPlace::Item { .. });
    });
    if capture {
        unsafe { let _ = SetCapture(hwnd); }
    }
    if !rows.is_empty() {
        invalidate_rows(hwnd, &rows, "select");
        let _ = unsafe { UpdateWindow(hwnd) };
        refresh_chrome(hwnd);
    }
}

fn on_right_up(hwnd: HWND, (x, y): (i32, i32)) {
    let press = with_state(hwnd, |st| st.right.take()).flatten();
    let Some(press) = press else { return };
    let slop = unsafe { GetSystemMetrics(SM_CXDRAG) }.max(4);
    if (x - press.x).abs() > slop || (y - press.y).abs() > slop {
        return;
    }
    let effect = select::click_menu(press.place);
    if matches!(effect, select::ClickMenu::None) {
        return;
    }
    let background = matches!(effect, select::ClickMenu::Background);
    let point = screen_of(hwnd, press.x, press.y);
    open_shell_menu(hwnd, point, background, press.shift);
}

fn open_key_menu(hwnd: HWND, shift: bool, force_background: bool) {
    let _ = unsafe { SetFocus(Some(hwnd)) };
    let plan = with_state(hwnd, |st| {
        let effect = select::key_menu(st.rows.len(), st.rows.get(st.focus).is_some_and(|_| row_selected(st, st.focus)), force_background);
        let view = if st.rows.is_empty() || matches!(effect, select::ClickMenu::Background) { None } else { Some(st.focus.min(st.rows.len() - 1)) };
        if let Some(view) = view {
            reveal_view(hwnd, st, view);
        }
        let rows = apply_menu_select(hwnd, st, effect, view);
        let point = if matches!(effect, select::ClickMenu::Background) {
            background_client(hwnd, st)
        } else if let Some(view) = view {
            item_center(hwnd, st, view).unwrap_or_else(|| background_client(hwnd, st))
        } else {
            background_client(hwnd, st)
        };
        (rows, point, matches!(effect, select::ClickMenu::Background))
    });
    let Some((rows, (x, y), background)) = plan else { return };
    if !rows.is_empty() {
        invalidate_rows(hwnd, &rows, "select");
        let _ = unsafe { UpdateWindow(hwnd) };
    }
    open_shell_menu(hwnd, screen_of(hwnd, x, y), background, shift);
}

fn open_shell_menu(hwnd: HWND, pt: POINT, background: bool, shift: bool) {
    let Some(pane) = with_state(hwnd, |st| st.pane) else { return };
    unsafe { crate::show_native_ctx(pane, pt, background, shift) };
}

fn background_client(hwnd: HWND, st: &State) -> (i32, i32) {
    let (w, h) = client_size(hwnd);
    let m = metrics(st.dpi);
    let below = if st.rows.is_empty() {
        (8, m.header_h + 8)
    } else if st.icon() {
        (8, h.saturating_sub(4))
    } else {
        let visual = if st.grouped() { st.flow.detail_len() } else { st.rows.len() };
        let y = if st.grouped() {
            let gh = st.flow.detail_group_h(m.row_h);
            m.header_h + st.flow.detail_content_px(m.row_h, gh) - st.flow.detail_px_top(st.top, m.row_h, gh) + 4
        } else {
            m.header_h + (visual as i32 - st.top as i32) * m.row_h + 4
        };
        (8, y)
    };
    let miss = |x, y| matches!(hit_of(hwnd, st, x, y), Hit::None);
    if miss(below.0, below.1) {
        below
    } else if miss(w.saturating_sub(4), h.saturating_sub(4)) {
        (w.saturating_sub(4), h.saturating_sub(4))
    } else {
        (4, -1)
    }
}

struct RenameEdit {
    edit: isize,
    list: isize,
    path: String,
    font: isize,
    closing: bool,
}

static RENAME: Mutex<Option<RenameEdit>> = Mutex::new(None);
const RENAME_SUB: usize = 0x4E52;

pub(crate) fn rename_capture(hwnd: HWND) -> bool {
    RENAME.lock().unwrap_or_else(|err| err.into_inner()).as_ref().is_some_and(|rename| rename.edit == hwnd.0 as isize)
}

pub(crate) fn rename_hwnd() -> Option<HWND> {
    let bits = RENAME.lock().unwrap_or_else(|err| err.into_inner()).as_ref().map(|rename| rename.edit)?;
    Some(HWND(bits as *mut _))
}

/// The edit, in the list's client coordinates. `None` when it is closed.
pub(crate) fn rename_state(list: HWND) -> serde_json::Value {
    let guard = RENAME.lock().unwrap_or_else(|err| err.into_inner());
    let Some(rename) = guard.as_ref() else {
        return serde_json::json!({"open": false, "text": "", "rect": serde_json::Value::Null, "sel": [0, 0], "hwnd": 0});
    };
    if !list.0.is_null() && rename.list != list.0 as isize {
        return serde_json::json!({"open": false, "text": "", "rect": serde_json::Value::Null, "sel": [0, 0], "hwnd": 0});
    }
    let edit_bits = rename.edit;
    drop(guard);
    let edit = HWND(edit_bits as *mut _);
    let text = edit_text(edit);
    let (sel0, sel1) = edit_sel(edit);
    let rect = edit_client_rect(list, edit);
    serde_json::json!({
        "open": true,
        "text": text,
        "rect": rect,
        "sel": [sel0, sel1],
        "hwnd": edit_bits,
        "balloon": rename_tip_report(edit),
    })
}

pub(crate) fn begin_rename(pane: usize) {
    let hwnd = list_hwnd(pane);
    if hwnd.0.is_null() {
        return;
    }
    dismiss_rename(false);
    let prep = with_state(hwnd, |st| {
        if st.sel.count_order(&st.rows) != 1 {
            return None;
        }
        let view = (0..st.rows.len()).find(|view| row_selected(st, *view))?;
        reveal_view(hwnd, st, view);
        let (path, _) = child_path(st, view)?;
        let name = std::path::Path::new(&path).file_name().and_then(|item| item.to_str()).unwrap_or("").to_string();
        Some((path, name, st.dpi, view, st.icon()))
    })
    .flatten();
    let Some((path, name, dpi, view, icon)) = prep else {
        unsafe { let _ = MessageBeep(MB_ICONWARNING); }
        return;
    };
    let font = list_edit_font(dpi, icon);
    if font.0.is_null() {
        unsafe { let _ = MessageBeep(MB_ICONWARNING); }
        return;
    }
    let text_w = text_width(font, &name);
    let Some(rect) = with_state(hwnd, |st| name_edit_rect(hwnd, st, view, text_w)).flatten() else {
        unsafe { let _ = DeleteObject(font.into()); }
        unsafe { let _ = MessageBeep(MB_ICONWARNING); }
        return;
    };
    let (x, y, w, h) = rect;
    unsafe {
        let edit = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            &HSTRING::from(&name),
            WS_CHILD | WS_VISIBLE | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            x,
            y,
            w.max(8),
            h.max(1),
            Some(hwnd),
            None,
            None,
            None,
        );
        let Ok(edit) = edit else {
            let _ = DeleteObject(font.into());
            return;
        };
        let _ = SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        let _ = SetWindowSubclass(edit, Some(rename_proc), RENAME_SUB, 0);
        *RENAME.lock().unwrap_or_else(|err| err.into_inner()) = Some(RenameEdit {
            edit: edit.0 as isize,
            list: hwnd.0 as isize,
            path,
            font: font.0 as isize,
            closing: false,
        });
        let _ = SetFocus(Some(edit));
        let (start, end) = select::rename_selection(&name);
        let _ = SendMessageW(edit, 0x00B1, Some(WPARAM(start as usize)), Some(LPARAM(end as isize)));
        place_ime(edit);
    }
}

/// Select only the native row named `name`, scroll it into view, and open the
/// rename edit on it. `false` when that row is not in the list yet.
pub(crate) fn begin_rename_named(pane: usize, name: &str) -> bool {
    if name.is_empty() || !showing(pane) {
        return false;
    }
    let hwnd = list_hwnd(pane);
    if hwnd.0.is_null() {
        return false;
    }
    let found = with_state(hwnd, |st| {
        let view = find_name(st, name)?;
        let id = *st.rows.get(view)?;
        st.sel.click_one(listing_len(st), id);
        st.focus = view;
        reveal_view(hwnd, st, view);
        Some(())
    })
    .flatten()
    .is_some();
    if !found {
        return false;
    }
    invalidate_full(hwnd, "select");
    sync_bars(hwnd);
    unsafe { let _ = UpdateWindow(hwnd); }
    begin_rename(pane);
    rename_text_is(name)
}

fn rename_text_is(name: &str) -> bool {
    let guard = RENAME.lock().unwrap_or_else(|err| err.into_inner());
    let Some(rename) = guard.as_ref() else { return false };
    edit_text(HWND(rename.edit as *mut _)).eq_ignore_ascii_case(name)
}

fn list_edit_font(dpi: i32, icon: bool) -> HFONT {
    let px = if icon { (crate::LIST_FONT_BODY * dpi.max(96) / 96).max(1) } else { super::layout::explorer_font_px(dpi) };
    crate::ui::ui_font_px(px)
}

fn text_width(font: HFONT, text: &str) -> i32 {
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let dc = GetDC(None);
        let old = SelectObject(dc, font.into());
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(dc, &wide, &mut size);
        let _ = SelectObject(dc, old);
        ReleaseDC(None, dc);
        size.cx.max(0)
    }
}

fn name_edit_rect(hwnd: HWND, st: &State, view: usize, text_w: i32) -> Option<(i32, i32, i32, i32)> {
    let m = metrics(st.dpi);
    let font_px = if st.icon() { super::layout::explorer_font_px(st.dpi) } else { (crate::LIST_FONT_BODY * st.dpi.max(96) / 96).max(1) };
    if st.icon() {
        let (client_w, _) = client_size(hwnd);
        let g = icon_geom(hwnd, st);
        let (cell_x, cell_y, cell_h, lines) = if st.grouped() {
            let (x, y) = st.flow.item_origin(view)?;
            let h = st.flow.item_h(view);
            let lines = grouped_label_lines(st, h, g.grid.lines);
            (x, y.saturating_sub(st.scroll_y), h, lines)
        } else {
            let rect = g.rows.cell_rect(view, st.top, client_w, client_size(hwnd).1)?;
            (rect.left, rect.top, rect.bottom - rect.top, icon_label_lines(&g, view))
        };
        let content = g.grid.content_w.max(1).min(g.grid.cell_w);
        if lines <= 1 {
            let pad = crate::px(st.dpi, 4);
            let gap = crate::px(st.dpi, 2);
            let text_x = cell_x + pad + g.grid.icon + gap;
            let text_right = cell_x + content - pad;
            return Some(select::detail_edit_box(cell_y, cell_h, text_x, text_right));
        }
        let (pad, gap) = grid::icon_pad_gap_px(st.view.icon_dip(), st.dpi);
        let label_y = grid::label_top(cell_y, pad, g.grid.icon, gap);
        let (mut x, y, mut w, h) = select::icon_edit_box(cell_x, content, label_y, text_w, font_px, 8);
        if x < 0 {
            x = 0;
        }
        if client_w > 0 && x + w > client_w {
            w = (client_w - x).max(8);
        }
        return Some((x, y, w, h));
    }
    let visual = if st.grouped() { st.flow.detail_row_of_item(view).unwrap_or(view) } else { view };
    let top = if st.grouped() {
        let gh = st.flow.detail_group_h(m.row_h);
        st.flow.detail_screen_y(visual, st.top, m.header_h, m.row_h, gh)
    } else {
        m.header_h + (visual as i32 - st.top as i32) * m.row_h
    };
    let (text_x, text_right) = layout::name_label_span(shown_of(st), &st.widths, m.pad_x, m.icon, m.icon_gap, st.scroll_x)
        .unwrap_or((m.pad_x + m.icon + m.icon_gap - st.scroll_x, st.widths[layout::col_index(Column::Name)] - m.pad_x - st.scroll_x));
    Some(select::detail_edit_box(top, m.row_h, text_x.max(0), text_right.max(text_x + 8)))
}

fn dismiss_rename(commit: bool) {
    let edit = {
        let mut guard = RENAME.lock().unwrap_or_else(|err| err.into_inner());
        let Some(rename) = guard.as_mut() else { return };
        if rename.closing {
            return;
        }
        rename.closing = true;
        HWND(rename.edit as *mut _)
    };
    let text = if commit { edit_text(edit) } else { String::new() };
    let owned = RENAME.lock().unwrap_or_else(|err| err.into_inner()).take();
    hide_for(edit, super::rename_chars::TipInput::RenameEnd);
    unsafe {
        let _ = RemoveWindowSubclass(edit, Some(rename_proc), RENAME_SUB);
        let _ = DestroyWindow(edit);
    }
    let Some(rename) = owned else { return };
    if rename.font != 0 {
        unsafe { let _ = DeleteObject(HFONT(rename.font as *mut _).into()); }
    }
    unsafe { let _ = SetFocus(Some(HWND(rename.list as *mut _))); }
    if !commit {
        return;
    }
    let name = text.trim();
    let current = std::path::Path::new(&rename.path).file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.is_empty() || name == current || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
        if !name.is_empty() && name != current {
            unsafe { let _ = MessageBeep(MB_ICONWARNING); }
        }
        return;
    }
    unsafe { let _ = crate::run_rename_one(&rename.path, name, HWND(rename.list as *mut _)); }
}

fn edit_text(edit: HWND) -> String {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetWindowTextW(edit, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

fn edit_sel(edit: HWND) -> (i32, i32) {
    let mut start = 0u32;
    let mut end = 0u32;
    unsafe {
        let _ = SendMessageW(edit, 0x00B0, Some(WPARAM(&mut start as *mut u32 as usize)), Some(LPARAM(&mut end as *mut u32 as isize)));
    }
    (start as i32, end as i32)
}

fn edit_client_rect(list: HWND, edit: HWND) -> serde_json::Value {
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(edit, &mut rc).is_err() } {
        return serde_json::json!({"x": 0, "y": 0, "w": 0, "h": 0});
    }
    let mut origin = POINT { x: rc.left, y: rc.top };
    let mut far = POINT { x: rc.right, y: rc.bottom };
    unsafe {
        let _ = ScreenToClient(list, &mut origin);
        let _ = ScreenToClient(list, &mut far);
    }
    serde_json::json!({"x": origin.x, "y": origin.y, "w": far.x - origin.x, "h": far.y - origin.y})
}

thread_local! {
    static PASTE_INSERT: Cell<bool> = const { Cell::new(false) };
    static TIP_GUARD: Cell<bool> = const { Cell::new(false) };
    static TIP_HWND: Cell<isize> = const { Cell::new(0) };
    static TIP_SHOW: Cell<isize> = const { Cell::new(0) };
    static TIP_TEXT: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn rename_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    match msg {
        WM_KEYDOWN if wp.0 as u16 == VK_RETURN.0 => {
            // Enter during composition lands that text in the edit, then renames.
            hide_for(hwnd, super::rename_chars::TipInput::Enter);
            absorb_composition(hwnd);
            dismiss_rename(true);
            LRESULT(0)
        }
        WM_KEYDOWN if wp.0 as u16 == VK_ESCAPE.0 => {
            hide_for(hwnd, super::rename_chars::TipInput::Escape);
            cancel_composition(hwnd);
            dismiss_rename(false);
            LRESULT(0)
        }
        // Ctrl+V and Shift+Insert. Swallow the key so the edit does not paste a second time.
        WM_KEYDOWN if paste_chord(wp.0 as u16) => {
            paste_into_rename(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if let Some(input) = key_tip(wp.0 as u16) {
                hide_for(hwnd, input);
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            hide_for(hwnd, super::rename_chars::TipInput::Pointer);
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        WM_IME_STARTCOMPOSITION | WM_IME_COMPOSITION => {
            place_ime(hwnd);
            DefSubclassProc(hwnd, msg, wp, lp)
        }
        WM_CHAR | WM_IME_CHAR => {
            crate::harness::note_char();
            // Ctrl+V also posts CHAR 0x16. The key-down already pasted.
            if msg == WM_CHAR && wp.0 == 0x16 {
                return LRESULT(0);
            }
            if let Some(ch) = char::from_u32(wp.0 as u32) {
                if let Some(input) = super::rename_chars::char_input(ch) {
                    if input == super::rename_chars::TipInput::Invalid {
                        reject_and_tip(hwnd);
                        return LRESULT(0);
                    }
                    hide_for(hwnd, input);
                }
            }
            let result = DefSubclassProc(hwnd, msg, wp, lp);
            place_ime(hwnd);
            result
        }
        WM_PASTE => {
            paste_into_rename(hwnd);
            LRESULT(0)
        }
        EM_REPLACESEL => replace_filtered(hwnd, wp, lp),
        WM_TIMER if wp.0 == TIP_TIMER => {
            let decision = super::rename_chars::tip_after(
                true,
                super::rename_chars::TipInput::Elapsed { elapsed_ms: super::rename_chars::TIP_HIDE_AFTER_MS },
            );
            if !decision.show {
                hide_rename_tip(hwnd);
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            // A candidate window or the balloon must not commit the name by taking focus.
            let next = HWND(wp.0 as *mut _);
            if TIP_GUARD.with(|cell| cell.get()) || focus_is_balloon(next) || focus_is_ime(hwnd, next) {
                return DefSubclassProc(hwnd, msg, wp, lp);
            }
            hide_for(hwnd, super::rename_chars::TipInput::FocusLoss);
            dismiss_rename(true);
            LRESULT(0)
        }
        _ => DefSubclassProc(hwnd, msg, wp, lp),
    }
}

fn paste_chord(vk: u16) -> bool {
    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
    let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
    (ctrl && vk == u16::from(b'V')) || (shift && vk == VK_INSERT.0)
}

fn key_tip(vk: u16) -> Option<super::rename_chars::TipInput> {
    if vk == VK_BACK.0 {
        Some(super::rename_chars::TipInput::Backspace)
    } else if vk == VK_DELETE.0 {
        Some(super::rename_chars::TipInput::Delete)
    } else if vk == VK_LEFT.0 || vk == VK_RIGHT.0 || vk == VK_UP.0 || vk == VK_DOWN.0 {
        Some(super::rename_chars::TipInput::Arrow)
    } else {
        None
    }
}

fn hide_for(edit: HWND, input: super::rename_chars::TipInput) {
    if !super::rename_chars::tip_after(true, input).show {
        hide_rename_tip(edit);
    }
}

fn reject_and_tip(edit: HWND) {
    let decision = super::rename_chars::tip_after(true, super::rename_chars::TipInput::Invalid);
    if decision.restart {
        unsafe { let _ = MessageBeep(MB_OK); }
    }
    if decision.show {
        show_rename_tip(edit);
    }
}

fn show_rename_tip(edit: HWND) {
    hide_manual_tip();
    let text = wide_z(crate::tr(crate::Key::RenameInvalidChars));
    let tip = EDITBALLOONTIP {
        cbStruct: std::mem::size_of::<EDITBALLOONTIP>() as u32,
        pszTitle: PCWSTR(std::ptr::null()),
        pszText: PCWSTR(text.as_ptr()),
        ttiIcon: TTI_ERROR,
    };
    TIP_GUARD.with(|cell| cell.set(true));
    let code = unsafe { SendMessageW(edit, EM_SHOWBALLOONTIP, Some(WPARAM(0)), Some(LPARAM(&tip as *const EDITBALLOONTIP as isize))).0 };
    TIP_SHOW.with(|cell| cell.set(code));
    unsafe { let _ = SetTimer(Some(edit), TIP_TIMER, super::rename_chars::TIP_HIDE_AFTER_MS, None); }
    TIP_GUARD.with(|cell| cell.set(false));
    let system = find_owned_tip(edit).is_some_and(|hwnd| unsafe { IsWindowVisible(hwnd).as_bool() });
    if !system {
        unsafe { let _ = SendMessageW(edit, EM_HIDEBALLOONTIP, Some(WPARAM(0)), Some(LPARAM(0))); }
        show_manual_tip(edit, text);
    }
}

/// `EM_SHOWBALLOONTIP` did not leave a visible tip. A balloon tooltip owned by the edit sits under it.
const TTM_SETMAXTIPWIDTH: u32 = 1048;
const TTM_SETTITLEW: u32 = 1057;
const TTM_UPDATE: u32 = 1053;

fn show_manual_tip(edit: HWND, text: Vec<u16>) {
    TIP_TEXT.with(|slot| *slot.borrow_mut() = text);
    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0x0800_0088),
            TOOLTIPS_CLASSW,
            w!(""),
            WINDOW_STYLE(0x8000_0000 | TTS_ALWAYSTIP | TTS_NOPREFIX | TTS_BALLOON),
            0,
            0,
            0,
            0,
            Some(edit),
            None,
            None,
            None,
        )
    };
    let Ok(hwnd) = created else { return };
    TIP_TEXT.with(|slot| {
        let mut info = TTTOOLINFOW::default();
        info.cbSize = std::mem::size_of::<TTTOOLINFOW>() as u32;
        info.uFlags = TTF_TRACK | TTF_ABSOLUTE | TTF_TRANSPARENT;
        info.hwnd = edit;
        info.uId = 1;
        info.lpszText = PWSTR(slot.borrow_mut().as_mut_ptr());
        unsafe {
            // A positive max width is what makes the tooltip honour the newline.
            let _ = SendMessageW(hwnd, TTM_SETMAXTIPWIDTH, Some(WPARAM(0)), Some(LPARAM(480)));
            let title = wide_z(" ");
            let _ = SendMessageW(hwnd, TTM_SETTITLEW, Some(WPARAM(TTI_ERROR.0 as usize)), Some(LPARAM(title.as_ptr() as isize)));
            let _ = SendMessageW(hwnd, TTM_ADDTOOLW, Some(WPARAM(0)), Some(LPARAM(&info as *const TTTOOLINFOW as isize)));
            let mut rc = RECT::default();
            let _ = GetWindowRect(edit, &mut rc);
            let x = rc.left.saturating_add(8);
            let y = rc.bottom.saturating_sub(2);
            let packed = ((y as u16 as u32) << 16) | (x as u16 as u32);
            let _ = SendMessageW(hwnd, TTM_TRACKPOSITION, Some(WPARAM(0)), Some(LPARAM(packed as isize)));
            let _ = SendMessageW(hwnd, TTM_TRACKACTIVATE, Some(WPARAM(1)), Some(LPARAM(&info as *const TTTOOLINFOW as isize)));
            let _ = SendMessageW(hwnd, TTM_UPDATE, Some(WPARAM(0)), Some(LPARAM(0)));
        }
    });
    TIP_HWND.with(|cell| cell.set(hwnd.0 as isize));
}

fn hide_manual_tip() {
    let bits = TIP_HWND.with(|cell| cell.replace(0));
    if bits != 0 {
        unsafe { let _ = DestroyWindow(HWND(bits as *mut _)); }
    }
}

fn hide_rename_tip(edit: HWND) {
    // Hiding must not be treated as the edit losing focus, or the rename would commit itself.
    TIP_GUARD.with(|cell| cell.set(true));
    unsafe {
        let _ = KillTimer(Some(edit), TIP_TIMER);
        let _ = SendMessageW(edit, EM_HIDEBALLOONTIP, Some(WPARAM(0)), Some(LPARAM(0)));
    }
    hide_manual_tip();
    TIP_GUARD.with(|cell| cell.set(false));
}

fn paste_into_rename(edit: HWND) {
    let Some(raw) = clipboard_text(edit) else { return };
    let (clean, stripped) = super::rename_chars::strip_invalid(&raw);
    if stripped {
        reject_and_tip(edit);
    } else {
        hide_for(edit, super::rename_chars::TipInput::ValidChar);
    }
    let wide = wide_z(&clean);
    PASTE_INSERT.with(|cell| cell.set(true));
    unsafe {
        let _ = SendMessageW(edit, EM_REPLACESEL, Some(WPARAM(1)), Some(LPARAM(wide.as_ptr() as isize)));
    }
    PASTE_INSERT.with(|cell| cell.set(false));
}

fn replace_filtered(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if PASTE_INSERT.with(|cell| cell.get()) {
        return unsafe { DefSubclassProc(hwnd, EM_REPLACESEL, wp, lp) };
    }
    let raw = lpwstr(lp);
    let (clean, stripped) = super::rename_chars::strip_invalid(&raw);
    if !stripped {
        return unsafe { DefSubclassProc(hwnd, EM_REPLACESEL, wp, lp) };
    }
    reject_and_tip(hwnd);
    let wide = wide_z(&clean);
    unsafe { DefSubclassProc(hwnd, EM_REPLACESEL, wp, LPARAM(wide.as_ptr() as isize)) }
}

fn wide_z(text: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    wide
}

fn lpwstr(lp: LPARAM) -> String {
    let p = lp.0 as *const u16;
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let mut n = 0usize;
        while n < 32_768 && *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

fn clipboard_text(owner: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return None;
        }
        let text = read_unicode_clip();
        let _ = CloseClipboard();
        text
    }
}

fn read_unicode_clip() -> Option<String> {
    unsafe {
        let Ok(handle) = GetClipboardData(CF_UNICODETEXT.0 as u32) else { return None };
        let p = GlobalLock(HGLOBAL(handle.0)) as *const u16;
        if p.is_null() {
            return None;
        }
        let mut n = 0usize;
        while n < 32_768 && *p.add(n) != 0 {
            n += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
        let _ = GlobalUnlock(HGLOBAL(handle.0));
        Some(text)
    }
}

fn focus_is_balloon(next: HWND) -> bool {
    let mut hwnd = next;
    for _ in 0..4 {
        if hwnd.0.is_null() {
            return false;
        }
        if window_class(hwnd).eq_ignore_ascii_case("tooltips_class32") {
            return true;
        }
        hwnd = unsafe { GetParent(hwnd).unwrap_or_default() };
    }
    false
}

fn rename_tip_report(edit: HWND) -> serde_json::Value {
    let Some(tip) = find_owned_tip(edit) else {
        return serde_json::json!({"visible": false, "text": "", "hwnd": 0, "under": false});
    };
    let visible = unsafe { IsWindowVisible(tip).as_bool() };
    let text = tip_text(tip);
    let mut edit_rc = RECT::default();
    let mut tip_rc = RECT::default();
    let rects = unsafe { GetWindowRect(edit, &mut edit_rc).is_ok() && GetWindowRect(tip, &mut tip_rc).is_ok() };
    let under = rects
        && visible
        && tip_rc.bottom > edit_rc.bottom
        && tip_rc.top + 32 >= edit_rc.bottom
        && tip_rc.left < edit_rc.right
        && tip_rc.right > edit_rc.left;
    serde_json::json!({
        "visible": visible,
        "text": text,
        "hwnd": tip.0 as isize,
        "under": under,
        "show": TIP_SHOW.with(|cell| cell.get()),
        "manual": TIP_HWND.with(|cell| cell.get()),
        "edit": {"l": edit_rc.left, "t": edit_rc.top, "r": edit_rc.right, "b": edit_rc.bottom},
        "tip": {"l": tip_rc.left, "t": tip_rc.top, "r": tip_rc.right, "b": tip_rc.bottom},
    })
}

fn find_owned_tip(edit: HWND) -> Option<HWND> {
    let manual = TIP_HWND.with(|cell| cell.get());
    if manual != 0 {
        let hwnd = HWND(manual as *mut _);
        if unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return Some(hwnd);
        }
    }
    unsafe {
        let mut window = GetTopWindow(None).unwrap_or_default();
        let mut hidden = None;
        let mut guard = 0i32;
        while !window.0.is_null() && guard < 4096 {
            let owner = GetWindow(window, GW_OWNER).unwrap_or_default();
            if owner == edit && window_class(window).eq_ignore_ascii_case("tooltips_class32") {
                if IsWindowVisible(window).as_bool() {
                    return Some(window);
                }
                hidden = Some(window);
            }
            window = GetWindow(window, GW_HWNDNEXT).unwrap_or_default();
            guard += 1;
        }
        hidden
    }
}

fn tip_text(tip: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 512];
        let mut info = TTTOOLINFOW::default();
        info.cbSize = std::mem::size_of::<TTTOOLINFOW>() as u32;
        info.lpszText = PWSTR(buf.as_mut_ptr());
        let found = SendMessageW(tip, TTM_ENUMTOOLSW, Some(WPARAM(0)), Some(LPARAM(&mut info as *mut TTTOOLINFOW as isize)));
        if found.0 != 0 {
            buf.fill(0);
            info.lpszText = PWSTR(buf.as_mut_ptr());
            let _ = SendMessageW(tip, TTM_GETTEXTW, Some(WPARAM(buf.len())), Some(LPARAM(&mut info as *mut TTTOOLINFOW as isize)));
            let n = buf.iter().position(|unit| *unit == 0).unwrap_or(buf.len());
            if n > 0 {
                return String::from_utf16_lossy(&buf[..n]);
            }
        }
        let n = GetWindowTextW(tip, &mut buf) as usize;
        String::from_utf16_lossy(&buf[..n.min(buf.len())])
    }
}

fn rename_owns(list: HWND) -> bool {
    RENAME.lock().unwrap_or_else(|err| err.into_inner()).as_ref().is_some_and(|rename| rename.list == list.0 as isize)
}

fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

fn focus_is_ime(edit: HWND, next: HWND) -> bool {
    if next.0.is_null() || next == edit {
        return false;
    }
    unsafe {
        let ime = ImmGetDefaultIMEWnd(edit);
        if !ime.0.is_null() && (next == ime || IsChild(ime, next).as_bool()) {
            return true;
        }
    }
    let mut hwnd = next;
    for _ in 0..6 {
        if hwnd.0.is_null() {
            return false;
        }
        if super::ime::ime_window_class(&window_class(hwnd)) {
            return true;
        }
        hwnd = unsafe { GetParent(hwnd).unwrap_or_default() };
    }
    false
}

fn edit_line_px(edit: HWND) -> i32 {
    let mut rc = RECT::default();
    if unsafe { GetClientRect(edit, &mut rc).is_ok() } {
        (rc.bottom - rc.top).max(1)
    } else {
        16
    }
}

fn caret_client(edit: HWND) -> (i32, i32, i32) {
    let line = edit_line_px(edit);
    unsafe {
        let mut pt = POINT::default();
        if GetCaretPos(&mut pt).is_ok() {
            return (pt.x, pt.y, line);
        }
        let (start, _) = edit_sel(edit);
        let packed = SendMessageW(edit, 0x00D6, Some(WPARAM(start.max(0) as usize)), Some(LPARAM(0)));
        let (x, y) = super::ime::unpack_point(packed.0);
        (x, y, line)
    }
}

/// Ask Windows to draw composition and the candidate window at the caret.
fn place_ime(edit: HWND) {
    let (x, y, line) = caret_client(edit);
    let anchor = super::ime::ime_anchor(super::ime::Caret { x, y, line });
    let mut rc = RECT::default();
    let width = if unsafe { GetClientRect(edit, &mut rc).is_ok() } { (rc.right - rc.left).max(8) } else { 8 };
    let composition = COMPOSITIONFORM {
        dwStyle: CFS_POINT,
        ptCurrentPos: POINT { x: anchor.composition.0, y: anchor.composition.1 },
        rcArea: RECT { left: 0, top: 0, right: width, bottom: line.max(1) },
    };
    let candidate = CANDIDATEFORM {
        dwIndex: 0,
        dwStyle: CFS_EXCLUDE,
        ptCurrentPos: POINT { x: anchor.candidate.0, y: anchor.candidate.1 },
        rcArea: RECT { left: 0, top: 0, right: width, bottom: line.max(1) },
    };
    unsafe {
        let himc = ImmGetContext(edit);
        if himc.0.is_null() {
            return;
        }
        let _ = ImmSetCompositionWindow(himc, &composition);
        let _ = ImmSetCandidateWindow(himc, &candidate);
        let _ = ImmReleaseContext(edit, himc);
    }
}

fn composition_bytes(edit: HWND) -> i32 {
    unsafe {
        let himc = ImmGetContext(edit);
        if himc.0.is_null() {
            return 0;
        }
        let n = ImmGetCompositionStringW(himc, GCS_COMPSTR, None, 0);
        let _ = ImmReleaseContext(edit, himc);
        n
    }
}

fn composition_string(edit: HWND) -> String {
    unsafe {
        let himc = ImmGetContext(edit);
        if himc.0.is_null() {
            return String::new();
        }
        let bytes = ImmGetCompositionStringW(himc, GCS_COMPSTR, None, 0);
        if !super::ime::composition_open(bytes) {
            let _ = ImmReleaseContext(edit, himc);
            return String::new();
        }
        let mut buf = vec![0u16; (bytes as usize) / 2 + 1];
        let wrote = ImmGetCompositionStringW(himc, GCS_COMPSTR, Some(buf.as_mut_ptr() as *mut _), bytes as u32);
        let _ = ImmReleaseContext(edit, himc);
        if wrote <= 0 {
            return String::new();
        }
        let n = (wrote as usize) / 2;
        String::from_utf16_lossy(&buf[..n.min(buf.len())])
    }
}

fn absorb_composition(edit: HWND) {
    let before = edit_text(edit);
    let composed = composition_string(edit);
    if composed.is_empty() {
        return;
    }
    let sel = edit_sel(edit);
    unsafe {
        let himc = ImmGetContext(edit);
        if !himc.0.is_null() {
            let _ = ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_COMPLETE, 0);
            let _ = ImmReleaseContext(edit, himc);
        }
    }
    let after = edit_text(edit);
    if after != before || !rename_capture(edit) {
        return;
    }
    let next = super::ime::text_with_composition(&before, sel, &composed, false);
    if next != before {
        set_edit_text(edit, &next);
    }
}

fn cancel_composition(edit: HWND) {
    unsafe {
        let himc = ImmGetContext(edit);
        if himc.0.is_null() {
            return;
        }
        if super::ime::composition_open(composition_bytes_held(himc)) {
            let _ = ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
        }
        let _ = ImmReleaseContext(edit, himc);
    }
}

unsafe fn composition_bytes_held(himc: HIMC) -> i32 {
    ImmGetCompositionStringW(himc, GCS_COMPSTR, None, 0)
}

fn set_edit_text(edit: HWND, text: &str) {
    unsafe { let _ = SetWindowTextW(edit, &HSTRING::from(text)); }
}

/// Put `text` in the rename edit's composition string and anchor the system
/// windows on the caret. The edit stays a standard `EDIT`.
pub(crate) fn set_rename_composition(text: &str) -> serde_json::Value {
    let Some(edit) = rename_hwnd() else {
        return serde_json::json!({"set": false, "composition": "", "open": false});
    };
    let units: Vec<u16> = text.encode_utf16().collect();
    let bytes = (units.len() * 2) as u32;
    let set = unsafe {
        let _ = SetFocus(Some(edit));
        let himc = ImmGetContext(edit);
        if himc.0.is_null() {
            false
        } else {
            let ok = ImmSetCompositionStringW(himc, SCS_SETSTR, Some(units.as_ptr() as *const _), bytes, None, 0);
            let _ = ImmReleaseContext(edit, himc);
            ok.as_bool()
        }
    };
    place_ime(edit);
    let (x, y, line) = caret_client(edit);
    let anchor = super::ime::ime_anchor(super::ime::Caret { x, y, line });
    let candidate = unsafe {
        let himc = ImmGetContext(edit);
        if himc.0.is_null() {
            None
        } else {
            let mut form = CANDIDATEFORM::default();
            let ok = ImmGetCandidateWindow(himc, 0, &mut form).as_bool();
            let _ = ImmReleaseContext(edit, himc);
            ok.then_some(form)
        }
    };
    serde_json::json!({
        "set": set,
        "open": super::ime::composition_open(composition_bytes(edit)),
        "composition": composition_string(edit),
        "text": edit_text(edit),
        "anchor": {"x": anchor.composition.0, "y": anchor.composition.1, "line": line},
        "candidate": candidate.map(|form| serde_json::json!({
            "x": form.ptCurrentPos.x,
            "y": form.ptCurrentPos.y,
            "style": form.dwStyle,
        })).unwrap_or(serde_json::Value::Null),
    })
}

fn on_down(hwnd: HWND, (x, y): (i32, i32), mods: Mods, alt: bool, pane_was_active: bool, list_had_focus: bool) {
    if super::drag::busy() {
        return;
    }
    let mut pane_active = None;
    let mut rows = Vec::new();
    let mut resize = false;
    let mut collapse_from = None;
    let mut capture = false;
    with_state(hwnd, |st| {
        pane_active = Some(st.pane);
        st.held_open = None;
        let hit = hit_of(hwnd, st, x, y);
        // Before this click changes the selection. Mouse up arms the timer.
        st.rename_down = Some(rename_down_of(hwnd, st, hit, x, y, mods, alt, pane_was_active, list_had_focus));
        match hit {
            Hit::Divider(index) => {
                st.down = Some(open::Press::Divider(index));
                st.drag = Some(ColDrag { index, origin_x: x, origin_w: st.widths[index] });
                resize = true;
            }
            Hit::Header(column) => {
                st.down = Some(open::Press::Empty);
                if route::route(Gesture::Header) == Route::Handle {
                    let shown = shown_of(st).to_vec();
                    let from = shown.iter().position(|item| *item == column).unwrap_or(0);
                    st.reorder = Some(ReorderDrag { column, from, origin_x: x, origin_y: y, active: false, snapshot: shown });
                    capture = true;
                }
            }
            Hit::Row(row) => {
                // Focus moves in this message. A plain click on a selected row
                // waits for mouse up, so a later drag can take the whole set.
                // The slow-click timer is armed on mouse up, not here.
                st.down = Some(open::Press::Item(row));
                if open::press_act(open::Press::Item(row), false) == open::PressAct::Focus(row) {
                    let selected = row_selected(st, row);
                    let effect = st.pointer.down_item(row, selected, mods, x, y);
                    let old = st.focus;
                    rows.extend(match effect {
                        Effect::Click { view, mods } => click_row(hwnd, st, view, mods),
                        _ => Vec::new(),
                    });
                    st.focus = row;
                    capture = true;
                    if old != row {
                        rows.push(Some(paint_token(st, old)));
                        rows.push(Some(paint_token(st, row)));
                    }
                }
                let selected = selected_views(st);
                st.held_open = Some(open::activation_views(row, &selected, selected.len() > 1));
            }
            Hit::Group(band) => {
                // The chevron is a fixed client-x target; it does not scroll
                // with the columns. Everything else in the header is text.
                let press = if open::group_chevron_hit(x, metrics(st.dpi).pad_x / 2, st.dpi) {
                    open::Press::GroupChevron
                } else {
                    open::Press::GroupText
                };
                st.down = Some(press);
                if open::press_act(press, false) == open::PressAct::Toggle {
                    collapse_from = toggle_band(hwnd, st, band);
                }
            }
            Hit::None => {
                st.down = Some(open::Press::Empty);
                let keep = matches!(mods, Mods::Ctrl | Mods::CtrlShift);
                let effect = st.pointer.down_empty(keep, x, y);
                if matches!(effect, Effect::Clear { .. }) {
                    rows.extend(clear_selection(hwnd, st, keep));
                    capture = true;
                }
            }
        }
    });
    if capture {
        unsafe { let _ = SetCapture(hwnd); }
    }
    if let Some(pane) = pane_active {
        unsafe { crate::set_active(pane) };
    }
    let resort = with_state(hwnd, |st| st.pending && st.drag.is_none()).unwrap_or(false);
    if resort {
        let pane = with_state(hwnd, |st| {
            st.pending = false;
            st.pane
        });
        kick_model(hwnd);
        if let Some(pane) = pane {
            unsafe { crate::save_view(pane) };
        }
    }
    if resize {
        invalidate_full(hwnd, "size");
    } else if let Some(y) = collapse_from {
        invalidate_below(hwnd, y);
        sync_bars(hwnd);
        schedule_icons(hwnd);
    } else if !rows.is_empty() {
        invalidate_rows(hwnd, &rows, "focus");
        refresh_chrome(hwnd);
    }
}

fn on_double(hwnd: HWND, (x, y): (i32, i32), wp: u32) {
    if super::drag::busy() {
        return;
    }
    let (ctrl, shift) = chord_down(wp);
    let dblup = crate::app(|a| a.s.dblup);
    let mut fit = None;
    let mut open_at = None;
    let mut go_up = false;
    let mut toggle_group = None;
    with_state(hwnd, |st| {
        let down = st.down.unwrap_or(open::Press::Empty);
        let hit = hit_of(hwnd, st, x, y);
        let here = match hit {
            Hit::Divider(index) => open::Press::Divider(index),
            Hit::Row(row) => open::Press::Item(row),
            Hit::Group(_) => {
                if open::group_chevron_hit(x, metrics(st.dpi).pad_x / 2, st.dpi) {
                    open::Press::GroupChevron
                } else {
                    open::Press::GroupText
                }
            }
            _ => open::Press::Empty,
        };
        // The chevron already toggled on the first click. A double-click on
        // the header text toggles once here, and a double-click that started
        // on a header never opens a row that slid under the cursor.
        match open::double_act(down, here) {
            open::PressAct::Open(row) => open_at = Some(row),
            open::PressAct::Fit(index) => fit = Some(index),
            open::PressAct::Toggle => {
                if let Hit::Group(band) = hit {
                    toggle_group = Some(band);
                }
            }
            _ if blank_double(st, down, hit, y, ctrl, shift, dblup) => go_up = true,
            _ => {}
        }
        st.drag = None;
        st.down = None;
    });
    if let Some(band) = toggle_group {
        let y = with_state(hwnd, |st| toggle_band(hwnd, st, band)).flatten();
        if let Some(y) = y {
            invalidate_below(hwnd, y);
            sync_bars(hwnd);
            schedule_icons(hwnd);
        }
        return;
    }
    if let Some(index) = fit {
        fit_column(hwnd, index);
        let pane = with_state(hwnd, |st| {
            st.columns_dirty = true;
            st.pane
        });
        invalidate_full(hwnd, "size");
        if let Some(pane) = pane {
            unsafe { crate::save_view(pane) };
        }
        return;
    }
    if go_up {
        if let Some(pane) = with_state(hwnd, |st| st.pane) {
            unsafe { go_parent(pane) };
        }
        return;
    }
    let Some(row) = open_at else { return };
    let views = with_state(hwnd, |st| {
        st.held_open.take().unwrap_or_else(|| {
            let selected = selected_views(st);
            open::activation_views(row, &selected, selected.len() > 1)
        })
    })
    .unwrap_or_else(|| vec![row]);
    let new_tab = ctrl || middle_down(wp);
    activate_indexes(hwnd, &views, true, new_tab);
}

fn on_middle(hwnd: HWND, (x, y): (i32, i32)) {
    if super::drag::busy() {
        return;
    }
    let row = with_state(hwnd, |st| match hit_of(hwnd, st, x, y) {
        Hit::Row(row) => Some(row),
        _ => None,
    });
    let Some(row) = row.flatten() else { return };
    let views = with_state(hwnd, |st| {
        let selected = selected_views(st);
        let wide = selected.len() > 1 && selected.contains(&row);
        open::activation_views(row, &selected, wide)
    })
    .unwrap_or_else(|| vec![row]);
    activate_indexes(hwnd, &views, true, true);
}

fn chord_down(wp: u32) -> (bool, bool) {
    let ctrl = wp & MK_CONTROL.0 != 0 || unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 || KEY_CTRL.with(|cell| cell.get());
    let shift = wp & MK_SHIFT.0 != 0 || unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0 || KEY_SHIFT.with(|cell| cell.get());
    (ctrl, shift)
}

fn middle_down(wp: u32) -> bool {
    // MK_MBUTTON is 0x0010. This crate's windows bindings do not export that name.
    const MK_MBUTTON: u32 = 0x0010;
    wp & MK_MBUTTON != 0 || unsafe { GetKeyState(VK_MBUTTON.0 as i32) } < 0
}

/// Empty body, not the header band, not a row, not a group, not a divider.
/// The scrollbar is non-client, so it never arrives as this click.
fn blank_double(st: &State, down: open::Press, hit: Hit, y: i32, ctrl: bool, shift: bool, dblup: bool) -> bool {
    if !matches!(down, open::Press::Empty) || !matches!(hit, Hit::None) {
        return false;
    }
    if !st.icon() && y < metrics(st.dpi).header_h {
        return false;
    }
    open::empty_double_up(dblup, ctrl, shift)
}

fn fit_column(hwnd: HWND, index: usize) {
    with_state(hwnd, |st| {
        let m = metrics(st.dpi);
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(hwnd, &mut rc) };
        let page = page_rows((rc.bottom - m.header_h).max(0), m.row_h);
        let span = if st.grouped() && !st.icon() {
            ensure_flow(hwnd, st);
            let body = (rc.bottom - m.header_h).max(0);
            let (start, end) = grouped_detail_band(st, body, m.row_h);
            let mut first = None;
            let mut count = 0usize;
            for visual in start..end {
                if let Place::Item(item) = st.flow.place_details(visual) {
                    if first.is_none() {
                        first = Some(item);
                    }
                    count += 1;
                }
            }
            autofit_span(first.unwrap_or(0), count.max(1), st.rows.len())
        } else {
            autofit_span(st.top, page, st.rows.len())
        };
        let texts = column_texts(st, index, span);
        let headers = header_texts();
        let header = headers[index].clone();
        let em = (crate::ui::FONT_PX * st.dpi / 96).max(1);
        let char_w = (em * 3 / 5).max(1);
        let header_px = text_px(st.renderer.as_mut(), &header, index, true, char_w);
        let mut cell_px = 0i32;
        for text in &texts {
            cell_px = cell_px.max(text_px(st.renderer.as_mut(), text, index, false, char_w));
        }
        let pad = m.pad_x * 2 + if index == 0 { m.icon + m.icon_gap } else { 0 };
        st.widths[index] = layout::fitted_width(header_px, &[cell_px], pad, m.min_col);
    });
    sync_bars(hwnd);
}

/// Strings in the auto-fit window. The listing is already in memory.
fn column_texts(st: &State, index: usize, span: std::ops::Range<usize>) -> Vec<String> {
    let Some(model) = st.model.as_ref() else { return Vec::new() };
    let listing = model.listing();
    let mut out = Vec::with_capacity(span.len());
    for slot in span {
        let Some(&row) = st.rows.get(slot) else { continue };
        let listed = row as usize;
        let item = listing.items().get(listed);
        let dir = item.is_some_and(|item| item.is_dir != 0);
        let text = match layout::COLUMNS[index] {
            Column::Name => listing.name(listed).unwrap_or_default(),
            Column::DateModified => format_filetime(item.map(|item| item.written).unwrap_or(0), None),
            Column::Type => model.type_label(listed).to_string(),
            Column::Size => format_size(item.map(|item| item.size).unwrap_or(0), dir, None),
        };
        if !text.is_empty() {
            out.push(text);
        }
    }
    out
}

fn text_px(renderer: Option<&mut crate::pane::native::paint::Renderer>, text: &str, column: usize, header: bool, char_w: i32) -> i32 {
    if text.is_empty() {
        return 0;
    }
    if let Some(renderer) = renderer {
        if let Some(width) = renderer.measure_text(text, column, header) {
            return width;
        }
    }
    text.chars().count() as i32 * char_w
}

fn on_wheel(hwnd: HWND, delta: i32) {
    if route::route(Gesture::Wheel) != Route::Handle {
        return;
    }
    let mut lines = 3u32;
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some(&mut lines as *mut u32 as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    let lines = if lines == u32::MAX { -1 } else { lines as i32 };
    let before = with_state(hwnd, |st| {
        let old = (st.top, st.focus, st.scroll_y);
        let steps = wheel_rows(&mut st.wheel, delta, lines);
        if st.icon() {
            let g = icon_geom(hwnd, st);
            let delta_rows = wheel_delta_rows(steps, lines, g.page_rows as i32);
            scroll_icon(st, delta_rows, &g, FocusRule::Keep);
        } else {
            let page = body_page(hwnd, st.dpi);
            let delta_rows = wheel_delta_rows(steps, lines, page as i32);
            scroll_rows(hwnd, st, delta_rows, page, FocusRule::Keep);
        }
        old
    });
    if let Some((old_top, old_focus, old_y)) = before {
        finish_scroll(hwnd, old_top, old_focus, old_y);
    }
    let _ = unsafe { UpdateWindow(hwnd) };
}

fn bar_is(code: u32, cmd: SCROLLBAR_COMMAND) -> bool {
    code as i32 == cmd.0
}

fn on_vscroll(hwnd: HWND, code: u32) {
    if bar_is(code, SB_ENDSCROLL) {
        return;
    }
    let before = with_state(hwnd, |st| {
        let old = (st.top, st.focus, st.scroll_y);
        if st.icon() {
            let g = icon_geom(hwnd, st);
            ensure_flow(hwnd, st);
            if st.grouped() && (bar_is(code, SB_THUMBTRACK) || bar_is(code, SB_THUMBPOSITION)) {
                let mut info = scroll_info(st.scroll_y, st.flow.content_h().max(1), g.body_h.max(1) as u32);
                info.fMask = SIF_TRACKPOS;
                unsafe { let _ = GetScrollInfo(hwnd, SB_VERT, &mut info); }
                st.scroll_y = group::clamp_scroll(info.nTrackPos.max(0), st.flow.content_h(), g.body_h);
                if let Some(item) = st.flow.items_in_y(st.scroll_y, st.scroll_y.saturating_add(g.body_h)).first().copied() {
                    st.top = item;
                    st.anchor = st.rows.get(item).copied();
                }
            } else if st.icon() {
            let columns = g.grid.columns.max(1);
            let rows = g.grid.rows.max(1);
            if bar_is(code, SB_THUMBTRACK) || bar_is(code, SB_THUMBPOSITION) {
                let mut info = scroll_info((st.top / columns) as i32, rows as i32, g.page_rows as u32);
                info.fMask = SIF_TRACKPOS;
                unsafe { let _ = GetScrollInfo(hwnd, SB_VERT, &mut info); }
                st.top = g.rows.clamp_top((info.nTrackPos.max(0) as usize).saturating_mul(columns), g.body_h);
                st.anchor = st.rows.get(st.top).copied();
            } else {
                let delta: i32 = if bar_is(code, SB_LINEUP) {
                    -1
                } else if bar_is(code, SB_LINEDOWN) {
                    1
                } else if bar_is(code, SB_PAGEUP) {
                    -(g.page_rows as i32)
                } else if bar_is(code, SB_PAGEDOWN) {
                    g.page_rows as i32
                } else if bar_is(code, SB_TOP) {
                    i32::MIN / 4
                } else if bar_is(code, SB_BOTTOM) {
                    i32::MAX / 4
                } else {
                    0
                };
                scroll_icon(st, delta, &g, FocusRule::Keep);
            }
            }
        } else {
            let page = body_page(hwnd, st.dpi);
            ensure_flow(hwnd, st);
            let count = if st.grouped() { st.flow.detail_len() } else { st.rows.len() };
            let mut info = scroll_info(st.top as i32, count as i32, page as u32);
            if bar_is(code, SB_THUMBTRACK) || bar_is(code, SB_THUMBPOSITION) {
                info.fMask = SIF_TRACKPOS;
                unsafe { let _ = GetScrollInfo(hwnd, SB_VERT, &mut info); }
                let top = info.nTrackPos.max(0) as usize;
                st.top = if st.grouped() {
                    let m = metrics(st.dpi);
                    let gh = st.flow.detail_group_h(m.row_h);
                    top.min(st.flow.detail_max_top(detail_body(hwnd, st), m.row_h, gh))
                } else {
                    clamp_top(top, count, page)
                };
            } else {
                let delta: i32 = if bar_is(code, SB_LINEUP) {
                    -1
                } else if bar_is(code, SB_LINEDOWN) {
                    1
                } else if bar_is(code, SB_PAGEUP) {
                    -(page as i32)
                } else if bar_is(code, SB_PAGEDOWN) {
                    page as i32
                } else if bar_is(code, SB_TOP) {
                    i32::MIN / 4
                } else if bar_is(code, SB_BOTTOM) {
                    i32::MAX / 4
                } else {
                    0
                };
                scroll_rows(hwnd, st, delta, page, FocusRule::Keep);
            }
            if !(st.grouped() && !st.icon()) {
                st.anchor = st.rows.get(st.top).copied();
            }
        }
        old
    });
    if let Some((old_top, old_focus, old_y)) = before {
        finish_scroll(hwnd, old_top, old_focus, old_y);
    }
    let _ = unsafe { UpdateWindow(hwnd) };
}

fn on_hscroll(hwnd: HWND, code: u32) {
    if bar_is(code, SB_ENDSCROLL) || with_state(hwnd, |st| st.icon()).unwrap_or(false) {
        return;
    }
    with_state(hwnd, |st| {
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(hwnd, &mut rc) };
        let view = rc.right;
        let content = column_span(st);
        let page = (view / 2).max(16);
        let delta = if bar_is(code, SB_THUMBTRACK) || bar_is(code, SB_THUMBPOSITION) {
            let mut info = SCROLLINFO { cbSize: std::mem::size_of::<SCROLLINFO>() as u32, fMask: SIF_TRACKPOS, ..Default::default() };
            unsafe { let _ = GetScrollInfo(hwnd, SB_HORZ, &mut info); }
            info.nTrackPos - st.scroll_x
        } else if bar_is(code, SB_LINELEFT) {
            -16
        } else if bar_is(code, SB_LINERIGHT) {
            16
        } else if bar_is(code, SB_PAGELEFT) {
            -page
        } else if bar_is(code, SB_PAGERIGHT) {
            page
        } else if bar_is(code, SB_LEFT) {
            -st.scroll_x
        } else if bar_is(code, SB_RIGHT) {
            content
        } else {
            0
        };
        st.scroll_x = clamp_hscroll(st.scroll_x + delta, content, view);
    });
    // The header moves with the columns, so this is not a body blit.
    sync_bars(hwnd);
    invalidate_full(hwnd, "scroll");
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FocusRule { Keep, Clamp }

fn scroll_icon(st: &mut State, delta_rows: i32, g: &IconGeom, rule: FocusRule) {
    if st.grouped() {
        let step = if delta_rows == i32::MIN / 4 {
            -st.scroll_y
        } else if delta_rows == i32::MAX / 4 {
            st.flow.content_h()
        } else {
            delta_rows.saturating_mul(g.grid.cell_h.max(1))
        };
        st.scroll_y = group::clamp_scroll(st.scroll_y.saturating_add(step), st.flow.content_h(), g.body_h);
        if let Some(item) = st.flow.items_in_y(st.scroll_y, st.scroll_y.saturating_add(g.body_h)).first().copied() {
            st.top = item;
            st.anchor = st.rows.get(item).copied();
            let last = st.flow.items_in_y(st.scroll_y, st.scroll_y.saturating_add(g.body_h)).last().copied().unwrap_or(item);
            if rule == FocusRule::Clamp {
                if st.focus < item {
                    st.focus = item;
                } else if st.focus > last {
                    st.focus = last;
                }
            }
        }
        return;
    }
    let columns = g.grid.columns.max(1);
    let row = st.top / columns;
    let next = if delta_rows < 0 { row.saturating_sub((-delta_rows) as usize) } else { row.saturating_add(delta_rows as usize) };
    st.top = g.rows.clamp_top(next.saturating_mul(columns), g.body_h);
    st.anchor = st.rows.get(st.top).copied();
    let count = st.rows.len();
    if count == 0 {
        // An empty list has no item to keep focus on.
        st.focus = 0;
        return;
    }
    let page_items = g.rows.full_from(st.top / columns, g.body_h).saturating_mul(columns).max(1);
    let last = st.top.saturating_add(page_items).saturating_sub(1);
    if rule == FocusRule::Clamp {
        if st.focus < st.top {
            st.focus = st.top;
        } else if st.focus > last {
            st.focus = last.min(count - 1);
        }
    }
}

fn scroll_rows(hwnd: HWND, st: &mut State, delta: i32, page: usize, rule: FocusRule) {
    if st.grouped() && !st.icon() {
        let m = metrics(st.dpi);
        let gh = st.flow.detail_group_h(m.row_h);
        let body = detail_body(hwnd, st);
        let next = if delta < 0 { st.top.saturating_sub((-delta) as usize) } else { st.top.saturating_add(delta as usize) };
        st.top = next.min(st.flow.detail_max_top(body, m.row_h, gh));
        st.anchor = st.flow.anchor_item(st.top).and_then(|item| st.rows.get(item).copied());
        if let Some(item) = st.flow.anchor_item(st.top) {
            let top_px = st.flow.detail_px_top(st.top, m.row_h, gh);
            let focus_visual = st.flow.detail_row_of_item(st.focus).unwrap_or(item);
            let focus_px = st.flow.detail_px_top(focus_visual, m.row_h, gh);
            let focus_bottom = focus_px.saturating_add(st.flow.detail_px_h(focus_visual, m.row_h, gh));
            if rule == FocusRule::Clamp && (focus_px < top_px || focus_bottom > top_px.saturating_add(body)) {
                if let Place::Item(index) = st.flow.place_details(st.top) {
                    st.focus = index;
                } else if let Place::Header(band) = st.flow.place_details(st.top) {
                    st.focus = st.flow.bands.get(band).map(|band| band.item_start as usize).unwrap_or(st.focus);
                }
            }
        }
        return;
    }
    let count = st.rows.len();
    let next = if delta < 0 {
        st.top.saturating_sub((-delta) as usize)
    } else {
        st.top.saturating_add(delta as usize)
    };
    st.top = clamp_top(next, count, page);
    st.anchor = st.rows.get(st.top).copied();
    if count == 0 {
        // An empty list has no item to keep focus on.
        st.focus = 0;
        return;
    }
    let last = st.top + page - 1;
    if rule == FocusRule::Clamp {
        if st.focus < st.top {
            st.focus = st.top;
        } else if st.focus > last {
            st.focus = last.min(count - 1);
        }
    }
}

fn scroll_info(pos: i32, count: i32, page: u32) -> SCROLLINFO {
    SCROLLINFO {
        cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
        fMask: SIF_ALL,
        nMin: 0,
        nMax: (count - 1).max(0),
        nPage: page.max(1),
        nPos: pos.max(0),
        nTrackPos: 0,
    }
}

fn sync_bars(hwnd: HWND) {
    with_state(hwnd, |st| {
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(hwnd, &mut rc) };
        let mut info;
        if st.icon() {
            let g = icon_geom(hwnd, st);
            ensure_flow(hwnd, st);
            st.scroll_x = 0;
            if st.grouped() {
                st.scroll_y = group::clamp_scroll(st.scroll_y, st.flow.content_h(), g.body_h);
                info = scroll_info(st.scroll_y, st.flow.content_h().max(1), g.body_h.max(1) as u32);
            } else {
                let columns = g.grid.columns.max(1);
                st.top = g.rows.clamp_top(st.top, g.body_h);
                let max_top = g.rows.max_top(g.body_h);
                let page = g.rows.full_from(0, g.body_h).max(1) as u32;
                if max_top == 0 {
                    info = scroll_info(0, 1, 1);
                } else {
                    let count = max_top.saturating_add(page as usize);
                    info = scroll_info((st.top / columns) as i32, count as i32, page);
                }
            }
            unsafe { SetScrollInfo(hwnd, SB_VERT, &info, true) };
            info.nMax = 0;
            info.nPage = 1;
            info.nPos = 0;
            unsafe { SetScrollInfo(hwnd, SB_HORZ, &info, true) };
        } else {
            let page = body_page(hwnd, st.dpi).max(1);
            ensure_flow(hwnd, st);
            if st.grouped() {
                let m = metrics(st.dpi);
                let gh = st.flow.detail_group_h(m.row_h);
                let body = (rc.bottom - m.header_h).max(0);
                let max_top = st.flow.detail_max_top(body, m.row_h, gh);
                st.top = st.top.min(max_top);
                let (start, end) = st.flow.detail_visible_band(st.top, body, m.row_h, gh);
                let page = end.saturating_sub(start).saturating_sub(1).max(1);
                let count = max_top.saturating_add(page);
                let pos = st.top;
                info = scroll_info(pos as i32, count as i32, page as u32);
                unsafe { SetScrollInfo(hwnd, SB_VERT, &info, true) };
            } else {
                let count = st.rows.len();
                let (pos, max, page_n) = delta::bar_for(count, st.top, page);
                st.top = pos as usize;
                info = scroll_info(pos, count as i32, page_n);
                info.nMax = max;
                info.nPos = pos;
                unsafe { SetScrollInfo(hwnd, SB_VERT, &info, true) };
            }
            let content = column_span(st);
            st.scroll_x = clamp_hscroll(st.scroll_x, content, rc.right);
            info.nMax = (content - 1).max(0);
            info.nPage = rc.right.max(1) as u32;
            info.nPos = st.scroll_x;
            unsafe { SetScrollInfo(hwnd, SB_HORZ, &info, true) };
        }
    });
}

fn body_page(hwnd: HWND, dpi: i32) -> usize {
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    let m = metrics(dpi);
    page_rows((rc.bottom - m.header_h).max(0), m.row_h)
}

/// Grouped details body height: the client minus the column header.
fn detail_body(hwnd: HWND, st: &State) -> i32 {
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    (rc.bottom - metrics(st.dpi).header_h).max(0)
}

/// Visual rows that meet the grouped-details body, plus one row below it.
fn grouped_detail_band(st: &State, body: i32, row_h: i32) -> (usize, usize) {
    let gh = st.flow.detail_group_h(row_h);
    st.flow.detail_visible_band(st.top, body, row_h, gh)
}

/// Details pointer strip, both themes. Painting uses [`layout::detail_margin_px`].
/// Icon views do not call this.
fn detail_strip(st: &State) -> i32 {
    layout::detail_hit_margin_px(st.dpi)
}

fn hit_of(hwnd: HWND, st: &State, x: i32, y: i32) -> Hit {
    if st.icon() {
        if st.grouped() {
            return match st.flow.icon_hit(x, y, st.scroll_y) {
                Place::Header(band) => Hit::Group(band),
                Place::Item(index) => Hit::Row(index),
                Place::Miss => Hit::None,
            };
        }
        let g = icon_geom(hwnd, st);
        return match g.rows.hit(x, y, st.top) {
            Some(index) => Hit::Row(index),
            None => Hit::None,
        };
    }
    let hit = if st.grouped() {
        let m = metrics(st.dpi);
        if y < m.header_h {
            hit_columns(st, x, y, st.flow.detail_len())
        } else {
            match st.flow.detail_hit(y, m.header_h, m.row_h, st.top) {
                Place::Header(band) => Hit::Group(band),
                Place::Item(index) => Hit::Row(index),
                Place::Miss => Hit::None,
            }
        }
    } else {
        hit_columns(st, x, y, st.rows.len())
    };
    // Both themes: the left strip is empty space, so a press there clears and a
    // drag starts a marquee. The column header and a group band are not the
    // strip. Dark still paints the selection from x=0.
    layout::detail_margin_hit(hit, x, detail_strip(st))
}

fn shown_of(st: &State) -> &[Column] {
    if st.shown.is_empty() { layout::COLUMNS.as_slice() } else { st.shown.as_slice() }
}

fn column_span(st: &State) -> i32 {
    shown_width(&st.widths, shown_of(st))
}

fn hit_columns(st: &State, x: i32, y: i32, count: usize) -> Hit {
    let m = metrics(st.dpi);
    let shown = shown_of(st);
    if shown == layout::COLUMNS.as_slice() {
        return hit_test(x, y, st.scroll_x, st.top, &m, &st.widths, count);
    }
    hit_shown(x, y, st.scroll_x, st.top, &m, &st.widths, shown, count)
}

fn cursor_on_divider(hwnd: HWND) -> bool {
    if with_state(hwnd, |st| st.icon()).unwrap_or(false) {
        return false;
    }
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return false;
    }
    let _ = unsafe { ScreenToClient(hwnd, &mut pt) };
    with_state(hwnd, |st| matches!(hit_of(hwnd, st, pt.x, pt.y), Hit::Divider(_))).unwrap_or(false)
}

fn track_leave(hwnd: HWND) {
    // Arm leave only while the cursor is really inside. A posted WM_MOUSEMOVE from a
    // test does not move the cursor; tracking it would deliver WM_MOUSELEAVE at once
    // and wipe the row highlight before it can be seen.
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return;
    }
    let _ = unsafe { ScreenToClient(hwnd, &mut pt) };
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc) }.is_err() {
        return;
    }
    if pt.x < 0 || pt.y < 0 || pt.x >= rc.right || pt.y >= rc.bottom {
        return;
    }
    let mut ev = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
    unsafe { let _ = TrackMouseEvent(&mut ev); }
}

fn client_box(hwnd: HWND) -> Option<RECT> {
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc) }.is_err() || rc.right <= 0 || rc.bottom <= 0 {
        return None;
    }
    Some(rc)
}

fn px_of(rc: RECT) -> PxRect {
    PxRect { left: rc.left, top: rc.top, right: rc.right, bottom: rc.bottom }
}

fn mark_paint(st: &mut State, why: &'static str, all: bool) {
    if all {
        st.paint_all = true;
        st.paint_why = why;
    } else if !st.paint_all {
        st.paint_why = why;
    }
}

/// The top-level window was activated or deactivated. `GetFocus` stays on the
/// list, so the selection would keep the live blue until something else painted.
pub(crate) fn on_activate() {
    let hwnds = crate::app(|app| {
        app.panes
            .iter()
            .flatten()
            .filter(|pane| pane.list.is_native() && !pane.native_hwnd.0.is_null())
            .map(|pane| pane.native_hwnd)
            .collect::<Vec<_>>()
    });
    for hwnd in hwnds {
        repaint_selection_focus(hwnd);
    }
}

/// Light selection changes between the live blue and the idle grey when keyboard
/// focus or frame activation changes. Dark selection keeps the focused fill.
/// The paint reads [`list_focus_live`].
fn repaint_selection_focus(hwnd: HWND) {
    invalidate_chrome(hwnd);
}

/// Redraw every native list so a mark add, remove, or the star setting shows at once.
pub(crate) fn repaint_marks() {
    let hwnds = crate::app(|app| {
        app.panes
            .iter()
            .flatten()
            .filter(|pane| pane.list.is_native() && !pane.native_hwnd.0.is_null())
            .map(|pane| pane.native_hwnd)
            .collect::<Vec<_>>()
    });
    for hwnd in hwnds {
        invalidate_full(hwnd, "marks");
    }
}

fn invalidate_full(hwnd: HWND, why: &'static str) {
    with_state(hwnd, |st| {
        st.blit_dy = None;
        mark_paint(st, why, true);
    });
    counters::note_invalidate();
    unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
}

/// After `top` has moved. A near-whole-row shift that keeps a row of pixels
/// copies them. Resize, DPI, theme, sort, new data, device loss, a page, and
/// a jump still redraw the body. The header is not part of the copy.
fn finish_scroll(hwnd: HWND, old_top: usize, old_focus: usize, old_y: i32) {
    sync_bars(hwnd);
    let Some(rc) = client_box(hwnd) else {
        invalidate_full(hwnd, "scroll");
        return;
    };
    let step = with_state(hwnd, |st| {
        let m = metrics(st.dpi);
        let focus_changed = st.focus != old_focus;
        let can = st.renderer.as_ref().is_some_and(|renderer| renderer.can_shift()) && !st.paint_all;
        let force = if can { None } else { Some(FullReason::Blocked(if st.renderer.is_none() { "device" } else { "data" })) };
        let paint = if st.icon() && st.grouped() {
            ensure_flow(hwnd, st);
            let dy = st.scroll_y.saturating_sub(old_y);
            if dy == 0 {
                return ScrollStep::Stay(focus_changed);
            }
            let g = icon_geom(hwnd, st);
            match group::icon_shift(&st.flow, old_y, st.scroll_y, g.body_h, rc.right, m.inflate) {
                Some(shift) => {
                    st.pending_partials = shift.partials;
                    ScrollPaint::Blit(BlitBand { dy: shift.dy, exposed: shift.exposed, partial: None })
                }
                None => ScrollPaint::Full(FullReason::Jump),
            }
        } else if st.icon() {
            let g = icon_geom(hwnd, st);
            if st.top == old_top {
                return ScrollStep::Stay(focus_changed);
            }
            grid::scroll_delta_rows(&g.rows, old_top, st.top, rc.right, rc.bottom, m.inflate, force)
        } else {
            let delta_rows = st.top as i32 - old_top as i32;
            if delta_rows == 0 {
                return ScrollStep::Stay(focus_changed);
            }
            if st.grouped() {
                // Variable row heights: the row-aligned blit would tear the 32 DIP headers.
                ScrollPaint::Full(FullReason::Jump)
            } else {
                let view = ScrollBox { row_h: m.row_h, header_h: m.header_h, client_w: rc.right, client_h: rc.bottom, inflate: m.inflate };
                let delta_px = delta_rows.saturating_mul(m.row_h);
                scroll_paint(delta_px, view, force)
            }
        };
        ScrollStep::Move { paint, focus_changed, new_focus: st.focus }
    });
    match step {
        None => invalidate_full(hwnd, "scroll"),
        Some(ScrollStep::Stay(false)) => {}
        Some(ScrollStep::Stay(true)) => invalidate_rows(hwnd, &[Some(old_focus), with_state(hwnd, |st| Some(st.focus)).flatten()], "focus"),
        Some(ScrollStep::Move { paint: ScrollPaint::Full(_), .. }) => invalidate_full(hwnd, "scroll"),
        Some(ScrollStep::Move { paint: ScrollPaint::Blit(band), focus_changed, new_focus }) => {
            if focus_changed {
                invalidate_rows(hwnd, &[Some(old_focus), Some(new_focus)], "scroll");
            }
            if with_state(hwnd, |st| st.paint_all).unwrap_or(true) {
                with_state(hwnd, |st| st.blit_dy = None);
                return;
            }
            arm_blit(hwnd, &band);
        }
    }
}

enum ScrollStep {
    Stay(bool),
    Move { paint: ScrollPaint, focus_changed: bool, new_focus: usize },
}

fn arm_blit(hwnd: HWND, band: &BlitBand) {
    with_state(hwnd, |st| {
        st.blit_dy = Some(band.dy);
        mark_paint(st, "scroll", false);
    });
    let extra = with_state(hwnd, |st| std::mem::take(&mut st.pending_partials)).unwrap_or_default();
    counters::note_invalidate();
    for rect in [Some(band.exposed), band.partial].into_iter().flatten().chain(extra) {
        let band = RECT { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom };
        unsafe { let _ = InvalidateRect(Some(hwnd), Some(&band), false); }
    }
}

fn group_client_y(hwnd: HWND, st: &State, band: usize) -> i32 {
    let _ = hwnd;
    if st.icon() {
        return st.flow.header_content_y(band).unwrap_or(0).saturating_sub(st.scroll_y).max(0);
    }
    let m = metrics(st.dpi);
    let visual = st.flow.detail_header(band).unwrap_or(st.top);
    let gh = st.flow.detail_group_h(m.row_h);
    st.flow.detail_screen_y(visual, st.top, m.header_h, m.row_h, gh).max(0)
}

fn invalidate_group(hwnd: HWND, band: usize) {
    let Some(rc) = client_box(hwnd) else { return };
    let (y, h) = with_state(hwnd, |st| {
        mark_paint(st, "hover", false);
        let y = group_client_y(hwnd, st, band);
        let m = metrics(st.dpi);
        let h = if st.icon() {
            st.flow.group_h
        } else if st.grouped() {
            st.flow.detail_group_h(m.row_h)
        } else {
            m.row_h
        };
        (y, h)
    })
    .unwrap_or((0, 0));
    if h <= 0 {
        return;
    }
    counters::note_invalidate();
    let band = RECT { left: 0, top: y, right: rc.right, bottom: y.saturating_add(h).min(rc.bottom) };
    unsafe { let _ = InvalidateRect(Some(hwnd), Some(&band), false); }
}

fn invalidate_below(hwnd: HWND, y: i32) {
    let Some(rc) = client_box(hwnd) else { return };
    with_state(hwnd, |st| {
        st.blit_dy = None;
        mark_paint(st, "group", false);
    });
    counters::note_invalidate();
    let band = RECT { left: 0, top: y.max(0), right: rc.right, bottom: rc.bottom };
    unsafe { let _ = InvalidateRect(Some(hwnd), Some(&band), false); }
}

fn invalidate_header(hwnd: HWND, why: &'static str) {
    let Some(rc) = client_box(hwnd) else { return };
    let header_h = with_state(hwnd, |st| {
        mark_paint(st, why, false);
        metrics(st.dpi).header_h
    });
    let Some(header_h) = header_h else { return };
    if with_state(hwnd, |st| st.paint_all).unwrap_or(false) {
        counters::note_invalidate();
        unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
        return;
    }
    let band = RECT { left: 0, top: 0, right: rc.right, bottom: header_h.max(1) };
    counters::note_invalidate();
    unsafe { let _ = InvalidateRect(Some(hwnd), Some(&band), false); }
}

fn invalidate_clears(hwnd: HWND, rects: &[PxRect]) {
    if rects.is_empty() {
        return;
    }
    let skip = with_state(hwnd, |st| {
        if st.paint_all {
            return true;
        }
        mark_paint(st, "data", false);
        false
    })
    .unwrap_or(true);
    if skip {
        return;
    }
    counters::note_invalidate();
    for rect in rects {
        if rect.right <= rect.left || rect.bottom <= rect.top {
            continue;
        }
        let band = RECT { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom };
        unsafe { let _ = InvalidateRect(Some(hwnd), Some(&band), false); }
    }
}

fn invalidate_rows(hwnd: HWND, rows: &[Option<usize>], why: &'static str) {
    let Some(rc) = client_box(hwnd) else { return };
    let rects = with_state(hwnd, |st| {
        if st.paint_all {
            return None;
        }
        mark_paint(st, why, false);
        if st.icon() {
            let g = icon_geom(hwnd, st);
            let inflate = metrics(st.dpi).inflate;
            let mut out = Vec::new();
            for row in rows.iter().copied().flatten() {
                if st.grouped() {
                    if let Some((x, y)) = st.flow.item_origin(row) {
                        let top = y.saturating_sub(st.scroll_y).saturating_sub(inflate).max(0);
                        let rect = PxRect { left: x.saturating_sub(inflate), top, right: x.saturating_add(g.grid.cell_w).saturating_add(inflate), bottom: y.saturating_sub(st.scroll_y).saturating_add(st.flow.item_h(row)).saturating_add(inflate) };
                        if !out.contains(&rect) {
                            out.push(rect);
                        }
                    }
                    continue;
                }
                if let Some(rect) = icon_dirty(&g.rows, row, st.top, rc.right, rc.bottom, inflate) {
                    if !out.contains(&rect) {
                        out.push(rect);
                    }
                }
            }
            return Some(out);
        }
        let m = metrics(st.dpi);
        if st.grouped() {
            let gh = st.flow.detail_group_h(m.row_h);
            let mut out = Vec::new();
            for row in rows.iter().copied().flatten() {
                if row >= st.flow.detail_len() {
                    continue;
                }
                let top = st.flow.detail_screen_y(row, st.top, m.header_h, m.row_h, gh);
                let h = st.flow.detail_px_h(row, m.row_h, gh);
                let inf = m.inflate;
                let mut top_px = top.saturating_sub(inf);
                let mut bot = top.saturating_add(h).saturating_add(inf);
                if top_px < m.header_h {
                    top_px = m.header_h;
                }
                if bot > rc.bottom {
                    bot = rc.bottom;
                }
                if bot <= top_px {
                    continue;
                }
                let rect = PxRect { left: inf.saturating_neg(), top: top_px, right: rc.right.saturating_add(inf), bottom: bot };
                if !out.contains(&rect) {
                    out.push(rect);
                }
            }
            return Some(out);
        }
        Some(invalidate_rects(rows, st.top, &m, rc.right, rc.bottom))
    })
    .flatten();
    match rects {
        None => {
            counters::note_invalidate();
            unsafe { let _ = InvalidateRect(Some(hwnd), None, false); }
        }
        Some(rects) if rects.is_empty() => {}
        Some(rects) => {
            counters::note_invalidate();
            for rect in rects {
                let band = RECT { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom };
                unsafe { let _ = InvalidateRect(Some(hwnd), Some(&band), false); }
            }
        }
    }
}

fn schedule_icons(hwnd: HWND) {
    with_state(hwnd, |st| schedule_from(hwnd, st));
}

fn schedule_from(hwnd: HWND, st: &mut State) {
    if st.model.is_none() || st.rows.is_empty() {
        return;
    }
    if st.grouped() {
        schedule_grouped(hwnd, st);
        return;
    }
    let m = metrics(st.dpi);
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    let count = st.rows.len();
    let (body, page, v0, v1, px) = if st.icon() {
        let g = icon_geom(hwnd, st);
        let range = g.rows.visible(st.top, g.body_h);
        let page = g.page_rows.saturating_mul(g.grid.columns.max(1)).max(1);
        (g.body_h, page, range.start, range.end, g.grid.icon.max(1) as u32)
    } else {
        let body = (rc.bottom - m.header_h).max(0);
        let page = page_rows(body, m.row_h).max(1);
        let (v0, v1) = visible_band(st.top, body, m.row_h, count);
        (body, page, v0, v1, icons::icon_px(st.dpi))
    };
    let _ = body;
    let p0 = v0.saturating_sub(page);
    let p1 = v1.saturating_add(page).min(count);
    let span = (p0 as u32, p1 as u32, st.icon_gen, px);
    if st.icon_span == span && !st.icon_force {
        return;
    }
    let epoch = (st.top / page) as u64;
    if epoch != st.icon_epoch {
        st.icon_epoch = epoch;
        icons::bump_pixel_generation();
        thumbs::bump_generation();
    }
    st.icon_force = false;
    st.icon_span = span;
    let Some(model) = st.model.as_ref() else { return };
    let listing = model.listing();
    let want_thumb = thumbs::wanted(st.view);
    let mut asks = Vec::with_capacity(p1.saturating_sub(p0));
    let mut thumb_asks = Vec::new();
    for row in p0..p1 {
        let Some(index) = st.rows.get(row).copied() else { continue };
        let index = index as usize;
        let Some(item) = listing.items().get(index) else { continue };
        let Some(name) = listing.name(index) else { continue };
        if want_thumb {
            thumb_asks.push(ThumbAsk {
                row: row as u32,
                name: name.clone(),
                size: item.size,
                written: item.written,
                folder: item.is_dir != 0,
                attrs: item.attrs,
            });
        }
        asks.push(RowAsk { row: row as u32, name, attrs: item.attrs, link: item.kind == Kind::Link });
    }
    let hwnd_bits = hwnd.0 as isize;
    icons::request(hwnd_bits, st.icon_gen, &st.path, &asks, (v0 as u32, v1 as u32), (p0 as u32, p1 as u32), px);
    if want_thumb {
        thumbs::request(hwnd_bits, st.icon_gen, &st.path, &thumb_asks, (v0 as u32, v1 as u32), (p0 as u32, p1 as u32), px);
    } else {
        thumbs::retire(st.icon_gen);
    }
}

fn schedule_grouped(hwnd: HWND, st: &mut State) {
    ensure_flow(hwnd, st);
    let m = metrics(st.dpi);
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    let (visible, prefetch, px) = if st.icon() {
        let g = icon_geom(hwnd, st);
        let (visible, prefetch) = st.flow.prefetch_items(st.scroll_y, g.body_h);
        (visible, prefetch, g.grid.icon.max(1) as u32)
    } else {
        let body = (rc.bottom - m.header_h).max(0);
        let (start, end) = grouped_detail_band(st, body, m.row_h);
        let page = end.saturating_sub(start).max(1);
        let (visible, prefetch) = st.flow.detail_items(st.top, page);
        (visible, prefetch, icons::icon_px(st.dpi))
    };
    if prefetch.is_empty() {
        return;
    }
    let p0 = *prefetch.first().unwrap_or(&0) as u32;
    let p1 = prefetch.last().copied().unwrap_or(0).saturating_add(1) as u32;
    let v0 = visible.first().copied().unwrap_or(0) as u32;
    let v1 = visible.last().copied().map(|row| row.saturating_add(1)).unwrap_or(0) as u32;
    let span = (p0, p1, st.icon_gen, px);
    if st.icon_span == span && !st.icon_force {
        return;
    }
    st.icon_force = false;
    st.icon_span = span;
    let Some(model) = st.model.as_ref() else { return };
    let listing = model.listing();
    let want_thumb = thumbs::wanted(st.view);
    let mut asks = Vec::new();
    let mut thumb_asks = Vec::new();
    for row in prefetch {
        let Some(index) = st.rows.get(row).copied() else { continue };
        let index = index as usize;
        let Some(item) = listing.items().get(index) else { continue };
        let Some(name) = listing.name(index) else { continue };
        if want_thumb {
            thumb_asks.push(ThumbAsk { row: row as u32, name: name.clone(), size: item.size, written: item.written, folder: item.is_dir != 0, attrs: item.attrs });
        }
        asks.push(RowAsk { row: row as u32, name, attrs: item.attrs, link: item.kind == Kind::Link });
    }
    let hwnd_bits = hwnd.0 as isize;
    icons::request(hwnd_bits, st.icon_gen, &st.path, &asks, (v0, v1), (p0, p1), px);
    if want_thumb {
        thumbs::request(hwnd_bits, st.icon_gen, &st.path, &thumb_asks, (v0, v1), (p0, p1), px);
    } else {
        thumbs::retire(st.icon_gen);
    }
}

fn icon_band(hwnd: HWND, st: &State) -> (usize, usize) {
    if st.grouped() {
        let visible = if st.icon() {
            let g = icon_geom(hwnd, st);
            st.flow.prefetch_items(st.scroll_y, g.body_h).0
        } else {
            let mut rc = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut rc) };
            let m = metrics(st.dpi);
            let body = (rc.bottom - m.header_h).max(0);
            let (start, end) = grouped_detail_band(st, body, m.row_h);
            st.flow.detail_items(st.top, end.saturating_sub(start).max(1)).0
        };
        return match (visible.first(), visible.last()) {
            (Some(&start), Some(&end)) => (start, end.saturating_add(1)),
            _ => (0, 0),
        };
    }
    if st.icon() {
        let g = icon_geom(hwnd, st);
        let range = g.rows.visible(st.top, g.body_h);
        return (range.start, range.end);
    }
    let m = metrics(st.dpi);
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    let body = (rc.bottom - m.header_h).max(0);
    visible_band(st.top, body, m.row_h, st.rows.len())
}

fn icon_edge(st: &State) -> u32 {
    if st.icon() { px_icon(st) } else { icons::icon_px(st.dpi) }
}

fn px_icon(st: &State) -> u32 {
    crate::px(st.dpi, st.view.icon_dip()).max(1) as u32
}

fn icon_at(st: &State, row: usize, px: u32) -> IconState {
    let Some(model) = st.model.as_ref() else { return IconState::Missing };
    let Some(index) = st.rows.get(row).copied() else { return IconState::Missing };
    let index = index as usize;
    let listing = model.listing();
    let Some(item) = listing.items().get(index) else { return IconState::Missing };
    let Some(name) = listing.name(index) else { return IconState::Missing };
    icons::lookup(&st.path, &name, item.attrs, item.kind == Kind::Link, px)
}

fn row_icon(dir: &str, name: &str, attrs: u32, link: bool, px: u32) -> IconState {
    icons::lookup(dir, name, attrs, link, px)
}

fn apply_icons(hwnd: HWND) {
    let gen = with_state(hwnd, |st| st.icon_gen).unwrap_or(0);
    let arrivals = icons::drain(hwnd.0 as isize, gen);
    if arrivals.is_empty() {
        return;
    }
    let refresh = arrivals.iter().any(|item| item.index < 0);
    let rows = with_state(hwnd, |st| {
        if refresh {
            st.icon_force = true;
        }
        let px = icon_edge(st);
        let (v0, v1) = icon_band(hwnd, st);
        let mut rows = Vec::new();
        for row in v0..v1 {
            let state = icon_at(st, row, px);
            let hit = arrivals.iter().any(|item| {
                item.index >= 0 && item.px == px && matches!(state, IconState::Ready(_)) && icons::same_icon(state, item.index, item.overlay)
            });
            if hit {
                rows.push(Some(row));
            }
        }
        rows
    });
    if refresh {
        schedule_icons(hwnd);
    }
    if let Some(rows) = rows {
        if !rows.is_empty() {
            invalidate_rows(hwnd, &rows, "icon");
        }
    }
}

fn apply_thumbs(hwnd: HWND) {
    let gen = with_state(hwnd, |st| st.icon_gen).unwrap_or(0);
    let Some(arrival) = thumbs::drain(hwnd.0 as isize, gen) else {
        return;
    };
    let rows = with_state(hwnd, |st| {
        if !thumbs::wanted(st.view) {
            return Vec::new();
        }
        let px = icon_edge(st);
        if arrival.px != px {
            return Vec::new();
        }
        let (v0, v1) = icon_band(hwnd, st);
        let Some(model) = st.model.as_ref() else { return Vec::new() };
        let listing = model.listing();
        let mut rows = Vec::new();
        for row in v0..v1 {
            let Some(&index) = st.rows.get(row) else { continue };
            let index = index as usize;
            let Some(item) = listing.items().get(index) else { continue };
            let Some(name) = listing.name(index) else { continue };
            if thumbs::path_key(&st.path, &name) != arrival.path {
                continue;
            }
            let state = thumbs::lookup(&st.path, &name, item.size, item.written, px, item.is_dir != 0, st.view);
            if matches!(state, ThumbState::Ready { .. }) {
                rows.push(Some(row));
            }
            break;
        }
        rows
    });
    if let Some(rows) = rows {
        if !rows.is_empty() {
            invalidate_rows(hwnd, &rows, "thumb");
        }
    }
    note_thumbs(hwnd);
}

fn note_thumbs(hwnd: HWND) {
    with_state(hwnd, |st| {
        if st.thumbs_timed || st.t0 == 0 || !(st.complete || st.failed) {
            return;
        }
        if !thumbs::wanted(st.view) || thumbs_ready(hwnd, st) {
            st.thumbs_timed = true;
            timing::write_line(st.t0, "thumbs_done");
        }
    });
}

fn thumbs_ready(hwnd: HWND, st: &State) -> bool {
    if st.rows.is_empty() {
        return st.complete || st.failed;
    }
    let (v0, v1) = icon_band(hwnd, st);
    if v0 == v1 {
        return false;
    }
    let px = icon_edge(st);
    let Some(model) = st.model.as_ref() else { return false };
    let listing = model.listing();
    (v0..v1).all(|row| {
        let Some(&index) = st.rows.get(row) else { return true };
        let index = index as usize;
        let Some(item) = listing.items().get(index) else { return true };
        if item.is_dir != 0 {
            return true;
        }
        let Some(name) = listing.name(index) else { return true };
        matches!(thumbs::lookup(&st.path, &name, item.size, item.written, px, false, st.view), ThumbState::Ready { .. } | ThumbState::None)
    })
}

fn note_icons(hwnd: HWND) {
    with_state(hwnd, |st| {
        if st.icons_timed || st.t0 == 0 || !(st.complete || st.failed) {
            return;
        }
        if icons_ready(hwnd, st) {
            st.icons_timed = true;
            timing::write_line(st.t0, "icons_done");
        }
    });
}

fn icons_ready(hwnd: HWND, st: &State) -> bool {
    if st.rows.is_empty() {
        return st.complete || st.failed;
    }
    let (v0, v1) = icon_band(hwnd, st);
    if v0 == v1 {
        return false;
    }
    let px = icon_edge(st);
    (v0..v1).all(|row| icons::icon_settled(icon_at(st, row, px)))
}

fn note_a11y(hwnd: HWND, force: bool) {
    let listening = force || super::a11y::clients_listening();
    if !super::a11y::publish_allowed(listening, force) {
        return;
    }
    let Some(live) = with_state(hwnd, |st| a11y_live(hwnd, st)) else { return };
    super::a11y::publish(hwnd, live);
}

fn a11y_live(hwnd: HWND, st: &mut State) -> super::a11y::Live {
    if st.grouped() {
        ensure_flow(hwnd, st);
    }
    let m = metrics(st.dpi);
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    let mut origin = POINT { x: 0, y: 0 };
    let _ = unsafe { ClientToScreen(hwnd, &mut origin) };
    let icon = st.icon();
    let geom = icon.then(|| icon_geom(hwnd, st));
    let columns = if icon {
        Vec::new()
    } else {
        shown_of(st)
            .iter()
            .map(|column| {
                let index = layout::col_index(*column);
                (header_texts()[index].clone(), st.widths[index])
            })
            .collect()
    };
    let focus = if st.rows.is_empty() { None } else { Some(st.focus.min(st.rows.len() - 1)) };
    super::a11y::Live {
        path: st.path.clone(),
        details: !icon,
        row_h: if icon { geom.as_ref().map(|g| g.grid.cell_h).unwrap_or(m.row_h) } else { m.row_h },
        header_h: if icon { 0 } else { m.header_h },
        client_w: rc.right.max(0),
        client_h: rc.bottom.max(0),
        origin_x: origin.x,
        origin_y: origin.y,
        scroll_x: st.scroll_x,
        top: st.top,
        scroll_y: if icon { st.scroll_y } else { 0 },
        columns,
        listing: st.model.as_ref().map(|model| model.listing().clone()),
        display: st.model.as_ref().map(|model| std::sync::Arc::clone(model.display())).unwrap_or_else(|| std::sync::Arc::new(super::display::DisplayNames::identity())),
        rows: st.rows.clone(),
        sel: st.sel.clone(),
        focus,
        window_focused: list_focus_live(hwnd),
        icon_columns: geom.as_ref().map(|g| g.grid.columns.max(1)).unwrap_or(1),
        grid_x: geom.as_ref().map(|g| g.grid.origin_x).unwrap_or(0),
        grid_y: geom.as_ref().map(|g| g.grid.origin_y).unwrap_or(0),
        cell_w: geom.as_ref().map(|g| g.grid.cell_w).unwrap_or(rc.right.max(0)),
        cell_h: geom.as_ref().map(|g| g.grid.cell_h).unwrap_or(m.row_h),
        icon_tops: geom.as_ref().filter(|_| !st.grouped()).map(|g| g.rows.top_of.clone()).unwrap_or_default(),
        flow: st.grouped().then(|| st.flow.clone()),
    }
}

pub(crate) fn channel_uia(hwnd: HWND) -> Option<serde_json::Value> {
    if hwnd.0.is_null() {
        return None;
    }
    note_a11y(hwnd, true);
    Some(super::a11y::dump(hwnd))
}

fn paint(hwnd: HWND) {
    note_a11y(hwnd, false);
    schedule_icons(hwnd);
    let Some(rc) = client_box(hwnd) else {
        counters::note_paint(0);
        return;
    };
    let region = unsafe { CreateRectRgn(0, 0, 0, 0) };
    let kind = unsafe { GetUpdateRgn(hwnd, region, false) };
    let mut bounds = RECT::default();
    unsafe { let _ = GetRgnBox(region, &mut bounds); }
    let mut ps = PAINTSTRUCT::default();
    let _ = unsafe { BeginPaint(hwnd, &mut ps) };
    unsafe { let _ = EndPaint(hwnd, &ps); }

    let started = if timing::enabled() { timing::now() } else { 0 };
    let decided = with_state(hwnd, |st| {
        let fresh = st.renderer.is_none();
        let update = if kind.0 == 0 || kind == NULLREGION { px_of(ps.rcPaint) } else { px_of(bounds) };
        let large = update_covers_most(update, rc.right, rc.bottom);
        // A blit can invalidate a focus row and the new band. The bounding box of
        // those two rects looks like the whole client, but the pixels in between
        // are the ones the copy keeps. Do not promote that to a full paint.
        let forced = st.paint_all || fresh || kind.0 == 0;
        let blit = if forced { None } else { st.blit_dy.take() };
        if blit.is_none() {
            st.blit_dy = None;
        }
        let all = forced || (blit.is_none() && large);
        let why = if all && (large || fresh) && !st.paint_all { "full" } else if st.paint_why.is_empty() { "expose" } else { st.paint_why };
        st.paint_all = false;
        st.paint_why = "";
        let m = metrics(st.dpi);
        let header_h = if st.icon() { 0 } else { m.header_h };
        let header_hit = !st.icon() && update.top < m.header_h && update.bottom > 0;
        (all, why, blit, header_h, header_hit, update)
    });
    let Some((mut all, why, blit, header_h, header_hit, update)) = decided else {
        unsafe { let _ = DeleteObject(region.into()); }
        counters::note_paint(0);
        return;
    };
    if let Some(dy) = blit {
        let copied = with_state(hwnd, |st| st.renderer.as_mut().is_some_and(|renderer| renderer.capture_shift(dy, header_h))).unwrap_or(false);
        if !copied {
            // The retained buffer could not move. Draw every visible row instead.
            all = true;
        }
    }
    let planned = with_state(hwnd, |st| {
        let m = metrics(st.dpi);
        let icon = st.icon();
        let g = icon.then(|| icon_geom(hwnd, st));
        ensure_flow(hwnd, st);
        let rows = if st.grouped() && icon {
            let body = g.as_ref().map(|g| g.body_h).unwrap_or(rc.bottom);
            let visible = st.flow.items_in_y(st.scroll_y, st.scroll_y.saturating_add(body));
            if all {
                visible
            } else {
                let cell_w = g.as_ref().map(|g| g.grid.cell_w).unwrap_or(1);
                visible.into_iter().filter(|&index| {
                    let Some((x, y)) = st.flow.item_origin(index) else { return false };
                    let top = y.saturating_sub(st.scroll_y);
                    let h = st.flow.item_h(index);
                    let band = RECT { left: x.max(0), top: top.max(0), right: x.saturating_add(cell_w).min(rc.right), bottom: top.saturating_add(h).min(rc.bottom) };
                    band.right > band.left && band.bottom > band.top && unsafe { RectInRegion(region, &band).as_bool() }
                }).collect()
            }
        } else if st.grouped() {
            let body = (rc.bottom - m.header_h).max(0);
            let (start, end) = grouped_detail_band(st, body, m.row_h);
            // Uniform row maps skip 32 DIP headers. Any partial update paints the band.
            (start..end).collect::<Vec<_>>()
        } else if all {
            if let Some(g) = g.as_ref() {
                let range = g.rows.visible(st.top, g.body_h);
                (range.start..range.end).collect::<Vec<_>>()
            } else {
                let (start, end) = visible_band(st.top, (rc.bottom - m.header_h).max(0), m.row_h, st.rows.len());
                (start..end).collect::<Vec<_>>()
            }
        } else if let Some(g) = g.as_ref() {
            icon_cells_in_region(region, st.top, &g.rows, g.body_h, rc.right, rc.bottom)
        } else if kind == COMPLEXREGION {
            visible_rows_in_region(region, st.top, st.rows.len(), &m, rc.right, rc.bottom)
        } else {
            rows_touching(&[update], st.top, st.rows.len(), &m, rc.right, rc.bottom)
        };
        let header = !icon && (all || header_hit);
        let mut clips = Vec::new();
        if !all {
            if header {
                clips.push(PxRect { left: 0, top: 0, right: rc.right, bottom: m.header_h.max(1) });
            }
            for &row in &rows {
                let rect = if st.grouped() && icon {
                    let cell_w = g.as_ref().map(|g| g.grid.cell_w).unwrap_or(0);
                    st.flow.item_origin(row).map(|(x, y)| {
                        let top = y.saturating_sub(st.scroll_y).saturating_sub(m.inflate);
                        let h = st.flow.item_h(row);
                        PxRect { left: x.saturating_sub(m.inflate), top: top.max(0), right: x.saturating_add(cell_w).saturating_add(m.inflate), bottom: y.saturating_sub(st.scroll_y).saturating_add(h).saturating_add(m.inflate) }
                    })
                } else if let Some(g) = g.as_ref() {
                    icon_dirty(&g.rows, row, st.top, rc.right, rc.bottom, m.inflate)
                } else if st.grouped() {
                    detail_row_clip(&st.flow, row, st.top, &m, rc.right, rc.bottom)
                } else {
                    row_invalidate_rect(row, st.top, &m, rc.right, rc.bottom)
                };
                if let Some(rect) = rect {
                    if st.grouped() {
                        merge_clip(&mut clips, rect);
                    } else {
                        clips.push(rect);
                    }
                }
            }
            let live = st.pointer.band_rect().map(|rect| band_clear_rect(PxRect { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom }));
            let retired = std::mem::take(&mut st.pending_clear);
            clips = partial_band_clips(&clips, live, &retired);
            if icon {
                if st.grouped() {
                    let bottom = st.flow.content_h().saturating_sub(st.scroll_y);
                    if let Some(strip) = grid::tail_strip(bottom, rc.right, rc.bottom) {
                        clips.push(strip);
                    }
                } else if let Some(g) = g.as_ref() {
                    if let Some(strip) = g.rows.tail(st.top, rc.bottom, rc.right) {
                        clips.push(strip);
                    }
                    if let Some(head) = g.rows.head(rc.right) {
                        clips.push(head);
                    }
                }
            }
        } else {
            st.pending_clear.clear();
        }
        // The inflated clip is filled before the rows are drawn. The neighbour
        // has to be in this frame or the fill leaves a white line on its edge.
        let draw_rows = if icon || all || st.grouped() {
            rows.clone()
        } else {
            layout::with_vertical_neighbours(&rows, st.rows.len())
        };
        let frame = build_frame(hwnd, st, rc.right, rc.bottom, &draw_rows);
        (frame, clips, all, header, why, rows.len())
    });
    unsafe { let _ = DeleteObject(region.into()); }
    let Some((frame, clips, full, header, why, drawn)) = planned else {
        counters::note_paint(0);
        return;
    };
    let colors = frame.colors;
    let dpi = frame.dpi;
    let ok = with_state(hwnd, |st| {
        let ready = st.renderer.as_mut().is_some_and(|renderer| renderer.prepare(hwnd, dpi, &colors, rc.right as u32, rc.bottom as u32));
        if !ready {
            st.renderer = Renderer::new(hwnd, dpi, &colors, rc.right as u32, rc.bottom as u32).ok();
        }
        let first = !st.timed_draw;
        if first {
            timing::mark("begin_draw");
        }
        let painted = st.renderer.as_mut().is_some_and(|renderer| renderer.paint(&frame, &clips, header, full));
        if first {
            timing::mark_extra("end_draw", &format!("rows={drawn}"));
            if drawn > 0 {
                st.timed_draw = true;
                st.painted_rows = true;
            } else if st.failed || (st.complete && st.rows.is_empty()) {
                st.timed_draw = true;
            }
        } else if drawn > 0 {
            st.painted_rows = true;
        }
        painted
    });
    counters::note_paint(drawn as u64);
    if timing::enabled() {
        timing::write_paint(why, drawn, timing::elapsed_us(started, timing::now()));
    }
    if ok == Some(false) {
        with_state(hwnd, |st| st.renderer = None);
        invalidate_full(hwnd, "device");
    }
    note_icons(hwnd);
    note_thumbs(hwnd);
}

/// One paint of a grouped scroll. Adjacent row rects become one clip so the body is not redrawn once per row.
fn merge_clip(clips: &mut Vec<PxRect>, rect: PxRect) {
    if let Some(last) = clips.last_mut() {
        let gap = 4;
        if rect.left <= last.right + gap && last.left <= rect.right + gap && rect.top <= last.bottom + gap && last.top <= rect.bottom + gap {
            last.left = last.left.min(rect.left);
            last.top = last.top.min(rect.top);
            last.right = last.right.max(rect.right);
            last.bottom = last.bottom.max(rect.bottom);
            return;
        }
    }
    clips.push(rect);
}

fn icon_cells_in_region(region: HRGN, top: usize, rows: &grid::Rows, body_h: i32, client_w: i32, client_h: i32) -> Vec<usize> {
    let range = rows.visible(top, body_h);
    let mut out = Vec::new();
    for index in range.start..range.end {
        let Some(rect) = rows.cell_rect(index, top, client_w, client_h) else { continue };
        let band = RECT {
            left: rect.left.max(0),
            top: rect.top.max(0),
            right: rect.right.min(client_w),
            bottom: rect.bottom.min(client_h),
        };
        if band.right <= band.left || band.bottom <= band.top {
            continue;
        }
        if unsafe { RectInRegion(region, &band).as_bool() } {
            out.push(index);
        }
    }
    out
}

fn detail_row_clip(flow: &Flow, visual: usize, top: usize, m: &layout::Metrics, client_w: i32, client_h: i32) -> Option<PxRect> {
    let gh = flow.detail_group_h(m.row_h);
    let y = flow.detail_screen_y(visual, top, m.header_h, m.row_h, gh);
    let h = flow.detail_px_h(visual, m.row_h, gh);
    if client_w <= 0 || client_h <= 0 || h <= 0 || y >= client_h {
        return None;
    }
    let inf = m.inflate;
    let mut top_px = y.saturating_sub(inf);
    let mut bot = y.saturating_add(h).saturating_add(inf);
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

fn visible_rows_in_region(region: HRGN, top: usize, count: usize, m: &layout::Metrics, client_w: i32, client_h: i32) -> Vec<usize> {
    let mut rows = Vec::new();
    for row in top..count {
        let Some(rect) = row_invalidate_rect(row, top, m, client_w, client_h) else { break };
        let band = RECT { left: rect.left.max(0), top: rect.top, right: rect.right.min(client_w), bottom: rect.bottom };
        if unsafe { RectInRegion(region, &band).as_bool() } {
            rows.push(row);
        }
    }
    rows
}

/// Live blue selection.
///
/// The main test is keyboard focus on this list control (`GetFocus() == hwnd`).
/// The list's top-level window must also be active. Deactivation leaves
/// `GetFocus` on the list, and that selection is the idle grey. Activation is
/// not "the system foreground window equals `GA_ROOT`": an embedded list whose
/// frame is owned by the active host stays blue while it has the keyboard.
fn list_focus_live(hwnd: HWND) -> bool {
    let keyboard = unsafe { GetFocus() } == hwnd;
    selection_is_live(keyboard, top_level_active(hwnd))
}

/// The frame that owns this list is the active window, is the foreground
/// window, or is embedded in that window (the host owns this frame).
fn top_level_active(hwnd: HWND) -> bool {
    unsafe {
        let root = GetAncestor(hwnd, GA_ROOT);
        if root.0.is_null() {
            return false;
        }
        let active = GetActiveWindow();
        let foreground = GetForegroundWindow();
        if active == root || foreground == root {
            return true;
        }
        let owner = GetAncestor(root, GA_ROOTOWNER);
        !owner.0.is_null() && owner != root && (owner == active || owner == foreground)
    }
}

/// Details selection shares an edge with the row above or below. Icon cells do not.
fn detail_joins(st: &State, index: usize, visual: usize, selected: bool) -> (bool, bool) {
    if !selected || st.icon() {
        return (false, false);
    }
    if st.grouped() {
        let above = visual > 0 && matches!(st.flow.place_details(visual - 1), Place::Item(i) if row_selected(st, i));
        let below = matches!(st.flow.place_details(visual + 1), Place::Item(i) if row_selected(st, i));
        return (above, below);
    }
    let _ = visual;
    (index > 0 && row_selected(st, index - 1), row_selected(st, index + 1))
}

fn build_frame(hwnd: HWND, st: &State, width: i32, _height: i32, rows_to_draw: &[usize]) -> Frame {
    let m = metrics(st.dpi);
    let focused = list_focus_live(hwnd);
    let mut rows = Vec::with_capacity(rows_to_draw.len());
    let mut group_headers = Vec::new();
    let marked_names = super::stars::ok_names(&st.path);
    let (shell_mode, shell_icon) = st.view.shell();
    let geom = if st.icon() { Some(icon_geom(hwnd, st)) } else { None };
    if let Some(model) = st.model.as_ref() {
        let display = std::sync::Arc::clone(model.display());
        let listing = model.listing();
        let cuts = super::clip::names_in(&st.path);
        for &row in rows_to_draw {
            let (list_index, slot, placed, origin_x, origin_y, cell_h, lines) = if st.grouped() && st.icon() {
                let Some((x, y)) = st.flow.item_origin(row) else { continue };
                let h = st.flow.item_h(row);
                let full = geom.as_ref().map(|g| g.grid.lines).unwrap_or(2);
                let lines = grouped_label_lines(st, h, full);
                (row, row, true, x, y.saturating_sub(st.scroll_y), h, lines)
            } else if st.grouped() {
                let gh = st.flow.detail_group_h(m.row_h);
                match st.flow.place_details(row) {
                    Place::Header(band) => {
                        let y = st.flow.detail_screen_y(row, st.top, m.header_h, m.row_h, gh);
                        if let Some(header) = group_header_paint(st, band, y, gh) {
                            group_headers.push(header);
                        }
                        continue;
                    }
                    Place::Item(index) => (index, row, false, 0, 0, 0, 0),
                    Place::Miss => continue,
                }
            } else if let Some(geom) = geom.as_ref() {
                if row >= st.rows.len() {
                    continue;
                }
                let columns = geom.grid.columns.max(1);
                let grid_row = row / columns;
                let col = row % columns;
                let top_row = st.top / columns;
                if grid_row < top_row {
                    continue;
                }
                let y = geom.rows.screen_y(grid_row, top_row);
                let h = geom.rows.row_h(grid_row);
                let x = geom.grid.origin_x + col as i32 * geom.grid.cell_w;
                (row, row, true, x, y, h, icon_label_lines(geom, row))
            } else if row < st.rows.len() {
                (row, row, false, 0, 0, 0, 0)
            } else {
                continue;
            };
            if list_index >= st.rows.len() {
                continue;
            }
            let index = st.rows[list_index] as usize;
            let item = listing.items().get(index);
            let dir = item.is_some_and(|item| item.is_dir != 0);
            let raw = listing.name_units(index).unwrap_or_default();
            let name = match display.units(index) {
                Some(units) => units.to_vec(),
                None => raw.to_vec(),
            };
            let written = item.map(|item| item.written).unwrap_or(0);
            let attrs = item.map(|item| item.attrs).unwrap_or(0);
            let link = item.is_some_and(|item| item.kind == Kind::Link);
            let hidden = icons::is_hidden(attrs);
            let px = icon_edge(st);
            let file_size = item.map(|item| item.size).unwrap_or(0);
            let name_text = String::from_utf16_lossy(raw);
            let icon = row_icon(&st.path, &name_text, attrs, link, px);
            let (icon_index, icon_overlay, icon_ready) = match icon {
                IconState::Ready(id) => (id.index, id.overlay, true),
                _ => (-1, 0, false),
            };
            let thumb = thumbs::lookup(&st.path, &name_text, file_size, written, px, dir, st.view);
            let (thumb_w, thumb_h) = match thumb {
                ThumbState::Ready { w, h } => (w, h),
                _ => (0, 0),
            };
            let selected = st.rows.get(list_index).is_some_and(|id| st.sel.contains(*id));
            let look = row_look(selected, focused, st.hover == Some(list_index) || st.drop_hot == Some(list_index));
            let (join_above, join_below) = detail_joins(st, list_index, slot, selected);
            let cut = super::clip::row_is_cut(&cuts, &name_text);
            // The paint brushes use this same look. The call keeps the colour table live.
            let _ = row_style(crate::DARK_ON.load(std::sync::atomic::Ordering::Relaxed), look);
            // Icon cells draw the name only. The date and size strings ask the locale per row.
            let icon_only = st.icon();
            rows.push(RowPaint {
                name,
                date: if icon_only { String::new() } else { format_filetime(written, None) },
                kind: if icon_only { String::new() } else { model.type_label(index).to_string() },
                size: if icon_only { String::new() } else { format_size(file_size, dir, None) },
                dir,
                hidden,
                icon_index,
                icon_overlay,
                icon_ready,
                file_size,
                written,
                thumb_w,
                thumb_h,
                look,
                cut,
                focus_live: focused,
                join_above,
                join_below,
                slot,
                placed,
                origin_x,
                origin_y,
                detail_y: if st.grouped() && !st.icon() {
                    let gh = st.flow.detail_group_h(m.row_h);
                    Some(st.flow.detail_screen_y(slot, st.top, m.header_h, m.row_h, gh))
                } else {
                    None
                },
                cell_h,
                lines,
                marked: super::stars::name_marked(&marked_names, &name_text),
            });
        }
    }
    if st.grouped() && st.icon() {
        let client_h = _height.max(0);
        for band in 0..st.flow.bands.len() {
            let y = st.flow.header_content_y(band).unwrap_or(0).saturating_sub(st.scroll_y);
            let h = st.flow.group_h;
            if y + h <= 0 || y >= client_h {
                continue;
            }
            if let Some(header) = group_header_paint(st, band, y, h) {
                group_headers.push(header);
            }
        }
    }
    let empty = if st.failed {
        Some(crate::tr(crate::Key::CanTOpenThisFolder).to_string())
    } else if st.complete && st.rows.is_empty() {
        Some(shell_folder_empty())
    } else {
        None
    };
    let icon_view = st.icon();
    let g = icon_view.then(|| grid::layout(st.view, st.dpi, width, st.rows.len()));
    Frame {
        rows,
        view_top: st.top,
        widths: st.widths,
        shown: shown_of(st).to_vec(),
        scroll_x: if icon_view { 0 } else { st.scroll_x },
        header_h: if icon_view { 0 } else { m.header_h },
        row_h: g.as_ref().map(|g| g.cell_h).unwrap_or(m.row_h),
        radius: m.radius,
        icon: g.as_ref().map(|g| g.icon).unwrap_or(m.icon),
        icon_gap: m.icon_gap,
        pad_x: m.pad_x,
        client_w: width,
        icon_view,
        columns: g.as_ref().map(|g| g.columns).unwrap_or(1),
        cell_w: g.as_ref().map(|g| g.cell_w).unwrap_or(0),
        content_w: g.as_ref().map(|g| g.content_w).unwrap_or(0),
        origin_x: g.as_ref().map(|g| g.origin_x).unwrap_or(0),
        origin_y: g.as_ref().map(|g| g.origin_y).unwrap_or(0),
        label_lines: g.as_ref().map(|g| g.lines).unwrap_or(1),
        colors: paint_colors(),
        sort: st.sort,
        headers: header_texts(),
        empty,
        dpi: st.dpi,
        folder: st.path.clone(),
        group_headers,
        grouped: st.grouped(),
        details_groups: st.grouped() && !st.icon(),
        band: st.pointer.band_rect().map(|rect| PxRect { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom }),
        shell_mode,
        shell_icon,
    }
}

fn group_header_paint(st: &State, band: usize, y: i32, h: i32) -> Option<GroupHeaderPaint> {
    let item = st.flow.bands.get(band)?;
    Some(GroupHeaderPaint {
        text: group::header_text(&item.name, item.count),
        collapsed: item.collapsed,
        hot: st.hot_group == Some(band),
        focused: false,
        y,
        h,
    })
}

/// `shell32` string 4159, the sentence the hosted Explorer list shows
/// ("This folder is empty." / "이 폴더는 비어 있습니다."). Maguro's own Korean
/// line is a different sentence, so the drawn list uses the shell one.
const SHELL_EMPTY_FOLDER: u32 = 4159;

fn shell_folder_empty() -> String {
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE.get_or_init(|| load_shell_string(SHELL_EMPTY_FOLDER).unwrap_or_else(|| crate::tr(crate::Key::FolderEmpty).to_string())).clone()
}

fn load_shell_string(id: u32) -> Option<String> {
    unsafe {
        let lib = LoadLibraryW(windows::core::w!("shell32.dll")).ok()?;
        let mut buf = [0u16; 256];
        let n = LoadStringW(Some(HINSTANCE(lib.0)), id, PWSTR(buf.as_mut_ptr()), buf.len() as i32);
        let _ = FreeLibrary(lib);
        if n <= 0 {
            return None;
        }
        let n = (n as usize).min(buf.len());
        let text = String::from_utf16_lossy(&buf[..n]).trim().to_string();
        (!text.is_empty()).then_some(text)
    }
}

fn header_texts() -> [String; 4] {
    [
        crate::tr(crate::Key::Name).to_string(),
        crate::tr(crate::Key::DateModified).to_string(),
        crate::tr(crate::Key::ListColType).to_string(),
        crate::tr(crate::Key::Size).to_string(),
    ]
}

/// One column row the test channel can read. Text matches what paint draws.
pub(crate) struct ChannelRow {
    pub index: usize,
    pub name: String,
    pub date: String,
    pub kind: String,
    pub size: String,
    pub folder: bool,
    pub row: usize,
    pub col: usize,
    /// `icon`, `placeholder`, or `thumbnail`. What this cell is drawing.
    pub show: String,
    /// This row has an ok mark, so the list paints a star on its icon.
    pub star: bool,
}

/// Snapshot of one drawn list. `None` from [`channel_view`] means the hwnd is not ours.
pub(crate) struct ChannelView {
    pub path: String,
    pub focus: usize,
    pub focus_name: String,
    pub top: usize,
    pub total: usize,
    pub visible_start: usize,
    pub visible_end: usize,
    pub rows: Vec<ChannelRow>,
    pub painted: bool,
    pub listing_complete: bool,
    pub types_ready: bool,
    pub failed: bool,
    pub dpi: i32,
    pub row_h: i32,
    pub header_h: i32,
    pub widths: [i32; 4],
    /// `details`, `small`, `medium`, `large`, or `extra`.
    pub mode: String,
    pub cell_w: i32,
    pub cell_h: i32,
    pub icon_px: i32,
    /// Grid columns. Details is 1: each row is one cell.
    pub grid_columns: usize,
}

impl ChannelView {
    pub(crate) fn ready(&self) -> bool {
        self.painted && self.listing_complete
    }

    pub(crate) fn focus_shown(&self) -> bool {
        self.total > 0 && !self.failed
    }
}

pub(crate) enum ChannelScroll {
    Delta(i32),
    Index(usize),
    Name(String),
}

pub(crate) enum ChannelPick {
    Index(usize),
    Name(String),
}

pub(crate) fn list_hwnd(pane: usize) -> HWND {
    native_hwnd(pane)
}

/// A screen point over this list, and the row under it. `on_list` is false
/// when the point misses the window, which a drop treats as the current folder.
pub(crate) struct DropFacts {
    pub on_list: bool,
    pub current: String,
    pub view: Option<usize>,
    pub path: String,
    pub is_dir: bool,
}

pub(crate) fn drop_facts(hwnd: HWND, screen: POINT) -> DropFacts {
    let empty = DropFacts { on_list: false, current: String::new(), view: None, path: String::new(), is_dir: false };
    if hwnd.0.is_null() {
        return empty;
    }
    let mut at = screen;
    if unsafe { !ScreenToClient(hwnd, &mut at).as_bool() } {
        return empty;
    }
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc) }.is_err() || at.x < 0 || at.y < 0 || at.x >= rc.right || at.y >= rc.bottom {
        return empty;
    }
    with_state(hwnd, |st| {
        let (view, path, is_dir) = match hit_of(hwnd, st, at.x, at.y) {
            Hit::Row(view) => {
                let (path, is_dir) = child_path(st, view).unwrap_or_else(|| (String::new(), false));
                (Some(view), path, is_dir)
            }
            _ => (None, String::new(), false),
        };
        DropFacts { on_list: true, current: st.path.clone(), view, path, is_dir }
    })
    .unwrap_or(empty)
}

pub(crate) fn list_pane(hwnd: HWND) -> Option<usize> {
    with_state(hwnd, |st| st.pane)
}

pub(crate) fn row_count_of(hwnd: HWND) -> Option<usize> {
    with_state(hwnd, |st| st.rows.len())
}

pub(crate) fn view_named(hwnd: HWND, name: &str) -> Option<usize> {
    with_state(hwnd, |st| find_name(st, name)).flatten()
}

/// Screen point at the middle of a row, after scrolling it into view.
pub(crate) fn row_screen_point(hwnd: HWND, view: usize) -> Option<POINT> {
    let client = with_state(hwnd, |st| {
        if view >= st.rows.len() {
            return None;
        }
        reveal_view(hwnd, st, view);
        item_center(hwnd, st, view)
    })
    .flatten()?;
    let mut pt = POINT { x: client.0, y: client.1 };
    unsafe { let _ = ClientToScreen(hwnd, &mut pt); }
    Some(pt)
}

pub(crate) fn set_drop_hot(hwnd: HWND, view: Option<usize>) {
    let changed = with_state(hwnd, |st| {
        if st.drop_hot == view {
            return None;
        }
        let prev = st.drop_hot;
        st.drop_hot = view;
        let mut rows = Vec::new();
        if let Some(prev) = prev {
            rows.push(Some(if st.grouped() && !st.icon() { paint_token(st, prev) } else { prev }));
        }
        if let Some(view) = view {
            rows.push(Some(if st.grouped() && !st.icon() { paint_token(st, view) } else { view }));
        }
        Some(rows)
    });
    let Some(rows) = changed.flatten() else { return };
    if rows.is_empty() {
        return;
    }
    invalidate_rows(hwnd, &rows, "drop");
    unsafe { let _ = UpdateWindow(hwnd); }
}

pub(crate) fn drop_hot_name(hwnd: HWND) -> String {
    with_state(hwnd, |st| {
        let view = st.drop_hot?;
        let (path, _) = child_path(st, view)?;
        Some(path.rsplit(['\\', '/']).next().unwrap_or("").to_string())
    })
    .flatten()
    .unwrap_or_default()
}

pub(crate) fn store_drop_target(hwnd: HWND, target: Option<IDropTarget>) {
    with_state(hwnd, |st| st.drop_target = target);
}

pub(crate) fn clone_drop_target(hwnd: HWND) -> Option<IDropTarget> {
    with_state(hwnd, |st| st.drop_target.clone()).flatten()
}

pub(crate) fn set_drop_sources(hwnd: HWND, srcs: Vec<String>) {
    with_state(hwnd, |st| st.drop_sources = srcs);
}

pub(crate) fn drop_sources(hwnd: HWND) -> Vec<String> {
    with_state(hwnd, |st| st.drop_sources.clone()).unwrap_or_default()
}

/// Client point for a harness click. `empty` is above the window, which hit-tests as no row.
/// A client point that hit-tests as empty space, for the folder background menu.
pub(crate) fn channel_menu_point(hwnd: HWND) -> Option<(i32, i32)> {
    with_state(hwnd, |st| background_client(hwnd, st))
}

pub(crate) fn channel_point(hwnd: HWND, index: Option<i64>, empty: bool) -> std::result::Result<(i32, i32), String> {
    let found = with_state(hwnd, |st| {
        if empty {
            return Ok((4, -1));
        }
        let Some(index) = index else { return Err("click needs an index".to_string()) };
        if index < 0 || index as usize >= st.rows.len() {
            return Err(format!("row {index} is outside 0..{}", st.rows.len()));
        }
        let view = index as usize;
        reveal_view(hwnd, st, view);
        item_center(hwnd, st, view).ok_or_else(|| "the row has no cell".to_string())
    });
    found.ok_or_else(|| "native list is not showing".to_string())?
}

fn item_center(hwnd: HWND, st: &State, index: usize) -> Option<(i32, i32)> {
    let (width, height) = client_size(hwnd);
    if st.grouped() && st.icon() {
        let (x, y) = st.flow.item_origin(index)?;
        let g = icon_geom(hwnd, st);
        let top = y.saturating_sub(st.scroll_y);
        return Some((x + g.grid.cell_w / 2, top + st.flow.item_h(index) / 2));
    }
    if st.icon() {
        let g = icon_geom(hwnd, st);
        let rect = g.rows.cell_rect(index, st.top, width, height)?;
        return Some(((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2));
    }
    let m = metrics(st.dpi);
    let visual = if st.grouped() { st.flow.detail_row_of_item(index).unwrap_or(index) } else { index };
    let y = (if st.grouped() {
        let gh = st.flow.detail_group_h(m.row_h);
        st.flow.detail_screen_y(visual, st.top, m.header_h, m.row_h, gh)
    } else {
        m.header_h + (visual as i32 - st.top as i32) * m.row_h
    }) + m.row_h / 2;
    Some((m.pad_x + m.icon, y))
}

pub(crate) fn name_selected(pane: usize, name: &str) -> Option<bool> {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| {
        let model = st.model.as_ref()?;
        let listing = model.listing();
        let view = st.rows.iter().position(|id| listing.name(*id as usize).is_some_and(|row| row.eq_ignore_ascii_case(name)))?;
        Some(row_selected(st, view))
    })
    .flatten()
}

/// Paint anything the list already invalidated, so a query matches the window.
pub(crate) fn flush_list(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe { let _ = UpdateWindow(hwnd); }
}

pub(crate) fn channel_mode(hwnd: HWND, name: &str) -> std::result::Result<ChannelView, String> {
    let mode = grid::parse(name).ok_or_else(|| "view mode must be details, small, medium, large, or extra".to_string())?;
    if with_state(hwnd, |_| ()).is_none() {
        return Err("native list is not showing".to_string());
    }
    apply_mode(hwnd, mode);
    flush_list(hwnd);
    channel_view(hwnd).ok_or_else(|| "native list is not showing".to_string())
}

/// Harness drag. The source cancels before any drop target is entered, so the
/// pointer on the desktop cannot receive the files.
pub(crate) struct HarnessDrag {
    pub image: bool,
    pub count: usize,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub(crate) fn channel_drag(hwnd: HWND) -> std::result::Result<HarnessDrag, String> {
    let pack = with_state(hwnd, |st| {
        let paths: Vec<String> = selected_paths_of(st, 1_000_000).into_iter().map(|(path, _)| path).collect();
        let at = item_center(hwnd, st, st.focus).unwrap_or((8, 24));
        (st.path.clone(), paths, at)
    })
    .ok_or_else(|| "native list is not showing".to_string())?;
    if pack.1.is_empty() {
        return Err("nothing is selected".to_string());
    }
    let (x, y) = pack.2;
    let report = unsafe { super::drag::begin(&pack.0, &pack.1, hwnd, POINT { x: (x - 24).max(0), y: (y - 16).max(0) }, SIZE { cx: 200, cy: 36 }, 0) };
    if !report.entered {
        return Err("the drag could not start".to_string());
    }
    with_state(hwnd, |st| st.pointer.finish_drag());
    Ok(HarnessDrag { image: report.image, count: report.count, width: report.width, height: report.height, pixels: report.pixels })
}

pub(crate) fn channel_view(hwnd: HWND) -> Option<ChannelView> {
    with_state(hwnd, |st| {
        ensure_flow(hwnd, st);
        view_of(hwnd, st)
    })
}

/// Same path as a double-click or Enter: `index` is a filtered row.
pub(crate) fn channel_open(hwnd: HWND, index: usize) -> std::result::Result<ChannelView, String> {
    let count = with_state(hwnd, |st| st.rows.len()).ok_or_else(|| "native list is not showing".to_string())?;
    if count == 0 || index >= count {
        return Err(format!("row {index} is outside 0..{count}"));
    }
    let views = with_state(hwnd, |st| {
        let selected = selected_views(st);
        open::activation_views(index, &selected, selected.len() > 1)
    })
    .unwrap_or_else(|| vec![index]);
    activate_indexes(hwnd, &views, true, false);
    flush_list(hwnd);
    channel_view(hwnd).ok_or_else(|| "native list is not showing".to_string())
}

/// Same path as Backspace and Alt+Up.
pub(crate) fn channel_up(hwnd: HWND) -> std::result::Result<ChannelView, String> {
    let pane = with_state(hwnd, |st| st.pane).ok_or_else(|| "native list is not showing".to_string())?;
    unsafe { go_parent(pane) };
    flush_list(hwnd);
    channel_view(hwnd).ok_or_else(|| "native list is not showing".to_string())
}

pub(crate) fn pane_group(pane: usize) -> GroupSpec {
    let hwnd = native_hwnd(pane);
    with_state(hwnd, |st| st.group).unwrap_or_default()
}

pub(crate) fn set_pane_group(pane: usize, spec: GroupSpec) -> bool {
    let hwnd = native_hwnd(pane);
    let ok = with_state(hwnd, |st| {
        let focus = st.rows.get(st.focus).copied();
        st.group = spec;
        st.group_echo = None;
        apply_group(st, focus);
        st.flow.cell_w = 0;
        ensure_flow(hwnd, st);
        if st.grouped() {
            if st.icon() {
                let g = icon_geom(hwnd, st);
                st.scroll_y = st.flow.reveal_scroll(st.focus, 0, g.body_h);
            } else {
                let m = metrics(st.dpi);
                let visual = st.flow.detail_row_of_item(st.focus).unwrap_or(0);
                let gh = st.flow.detail_group_h(m.row_h);
                st.top = st.flow.detail_reveal(visual, visual, detail_body(hwnd, st), m.row_h, gh);
            }
        }
        true
    })
    .unwrap_or(false);
    if ok {
        invalidate_full(hwnd, "group");
        sync_bars(hwnd);
        schedule_icons(hwnd);
        unsafe { crate::save_view(pane) };
    }
    ok
}

pub(crate) fn toggle_pane_group(pane: usize, id: &str) -> bool {
    let hwnd = native_hwnd(pane);
    let y = with_state(hwnd, |st| {
        let band = st.flow.bands.iter().position(|band| band.id == id)?;
        group::toggle_collapsed(&mut st.collapsed, st.group.key, id);
        relayout_group(hwnd, st);
        st.icon_gen = st.icon_gen.wrapping_add(1).max(1);
        icons::retire(st.icon_gen);
        thumbs::retire(st.icon_gen);
        st.icon_force = true;
        Some(group_client_y(hwnd, st, band))
    })
    .flatten();
    let Some(y) = y else { return false };
    invalidate_below(hwnd, y);
    sync_bars(hwnd);
    schedule_icons(hwnd);
    true
}

pub(crate) fn channel_group(hwnd: HWND, text: &str) -> std::result::Result<ChannelView, String> {
    let spec = group::parse_spec(text).ok_or_else(|| format!("group key must be none, name, date, type, or size ({text})"))?;
    let pane = with_state(hwnd, |st| st.pane).ok_or_else(|| "native list is not showing".to_string())?;
    if !set_pane_group(pane, spec) {
        return Err("native list is not showing".to_string());
    }
    flush_list(hwnd);
    channel_view(hwnd).ok_or_else(|| "native list is not showing".to_string())
}

fn detail_columns(st: &State) -> Vec<serde_json::Value> {
    let dpi = st.dpi.max(1);
    shown_of(st)
        .iter()
        .map(|column| {
            let width = st.widths[layout::col_index(*column)];
            serde_json::json!({
                "id": snap::column_id(*column),
                "width_px": width,
                "width_dip": width * 96 / dpi,
            })
        })
        .collect()
}

pub(crate) fn channel_state(hwnd: HWND) -> Option<serde_json::Value> {
    with_state(hwnd, |st| {
        ensure_flow(hwnd, st);
        let view = view_of(hwnd, st);
        let mut rows = Vec::new();
        if st.grouped() && !st.icon() {
            let m = metrics(st.dpi);
            let mut rc = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut rc) };
            let (start, end) = grouped_detail_band(st, (rc.bottom - m.header_h).max(0), m.row_h);
            for visual in start..end {
                match st.flow.place_details(visual) {
                    Place::Header(band) => {
                        if let Some(item) = st.flow.bands.get(band) {
                            rows.push(serde_json::json!({"kind": "header", "id": item.id, "name": item.name, "count": item.count, "collapsed": item.collapsed, "row": visual}));
                        }
                    }
                    Place::Item(index) => {
                        if let Some(line) = state_item(st, index) {
                            rows.push(line);
                        }
                    }
                    Place::Miss => {}
                }
            }
        } else if st.grouped() {
            let mut rc = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut rc) };
            for (band, item) in st.flow.bands.iter().enumerate() {
                let y = st.flow.header_content_y(band).unwrap_or(0).saturating_sub(st.scroll_y);
                if y + st.flow.group_h > 0 && y < rc.bottom {
                    rows.push(serde_json::json!({"kind": "header", "id": item.id, "name": item.name, "count": item.count, "collapsed": item.collapsed, "y": y}));
                }
            }
            for row in &view.rows {
                rows.push(serde_json::json!({"kind": "item", "index": row.index, "name": row.name, "date": row.date, "type": row.kind, "size": row.size, "folder": row.folder, "row": row.row, "col": row.col, "show": row.show, "star": row.star}));
            }
        } else {
            for row in &view.rows {
                rows.push(serde_json::json!({"kind": "item", "index": row.index, "name": row.name, "date": row.date, "type": row.kind, "size": row.size, "folder": row.folder, "row": row.row, "col": row.col, "show": row.show, "star": row.star}));
            }
        }
        let groups: Vec<_> = st.flow.bands.iter().map(|band| serde_json::json!({"id": band.id, "name": band.name, "count": band.count, "collapsed": band.collapsed})).collect();
        let focused = view.total > 0 && !view.failed;
        let page = page_capacity(hwnd, st);
        let fits = if st.grouped() && !st.icon() {
            let m = metrics(st.dpi);
            let gh = st.flow.detail_group_h(m.row_h);
            st.flow.detail_content_px(m.row_h, gh) <= detail_body(hwnd, st)
        } else {
            st.rows.len() <= page
        };
        let mut bar = scroll_info(st.top as i32, st.rows.len() as i32, page as u32);
        bar.fMask = SIF_POS | SIF_RANGE | SIF_PAGE;
        unsafe { let _ = GetScrollInfo(hwnd, SB_VERT, &mut bar); }
        let (clip_count, clip_idlist, _) = unsafe { super::clip::snapshot() };
        let (list_us, place_us) = super::clip::last_times();
        let (client_w, client_h) = client_size(hwnd);
        let (drop_under, drop_under_folder, drop_x, drop_y) = match st.drag_scroll.as_ref() {
            Some(drag) => {
                let mut at = POINT { x: drag.screen_x, y: drag.screen_y };
                if unsafe { ScreenToClient(hwnd, &mut at).as_bool() } {
                    match hit_of(hwnd, st, at.x, at.y) {
                        Hit::Row(view) => {
                            let hit = child_path(st, view);
                            let name = hit.as_ref().map(|(path, _)| path.rsplit(['\\', '/']).next().unwrap_or("").to_string()).unwrap_or_default();
                            (name, hit.is_some_and(|(_, folder)| folder), at.x, at.y)
                        }
                        _ => (String::new(), false, at.x, at.y),
                    }
                } else {
                    (String::new(), false, -1, -1)
                }
            }
            None => (String::new(), false, -1, -1),
        };
        let drop_hot_name = st.drop_hot.and_then(|view| {
            let (path, _) = child_path(st, view)?;
            Some(path.rsplit(['\\', '/']).next().unwrap_or("").to_string())
        });
        let mut body = serde_json::json!({
            "path": view.path,
            "focus": if focused { serde_json::json!(view.focus) } else { serde_json::Value::Null },
            "focus_name": if focused { serde_json::json!(view.focus_name) } else { serde_json::Value::Null },
            "top": view.top,
            "total": view.total,
            "fits": fits,
            "scroll_pos": bar.nPos,
            "scroll_max": bar.nMax,
            "scroll_page": bar.nPage,
            "scroll_y": st.scroll_y,
            "group": st.group.key.as_str(),
            "order": st.group.dir.as_str(),
            "build_us": st.group_us,
            "groups": groups,
            "rows": rows,
            "watch": watch_state(st),
            "selected": st.sel.count_order(&st.rows),
            "selected_listing": st.sel.count_listing(),
            "selected_names": selected_names(st, 50),
            "anchor": anchor_view(st).map(|index| serde_json::json!(index)).unwrap_or(serde_json::Value::Null),
            "anchor_name": anchor_name(st).map(|name| serde_json::json!(name)).unwrap_or(serde_json::Value::Null),
            "menu": crate::context_menu_state(),
            "native": true,
            "kind": "native",
            "view": st.view.name(),
            "sort": snap::column_id(st.sort.column),
            "sort_dir": if st.sort.direction == crate::pane::native::model::Direction::Ascending { "asc" } else { "desc" },
            "detail_columns": detail_columns(st),
            "rename": rename_state(hwnd),
            "cut": super::clip::cut_names(&st.path),
            "typeahead": st.finder.text(),
            "typeahead_pending": st.finder.pending(super::keys::monotonic_ms()),
            "clipboard": clip_count,
            "idlist": clip_idlist,
            "clip_list_us": list_us,
            "clip_place_us": place_us,
        });
        if let Some(map) = body.as_object_mut() {
            map.insert("scroll_x".into(), serde_json::Value::from(st.scroll_x));
            map.insert("client_w".into(), serde_json::Value::from(client_w));
            map.insert("client_h".into(), serde_json::Value::from(client_h));
            map.insert("drop_hot".into(), drop_hot_name.map(serde_json::Value::String).unwrap_or(serde_json::Value::Null));
            map.insert("drop_under".into(), serde_json::Value::String(drop_under));
            map.insert("drop_under_folder".into(), serde_json::Value::Bool(drop_under_folder));
            map.insert("drop_scroll".into(), serde_json::Value::Bool(st.drag_armed));
            map.insert("drop_x".into(), serde_json::Value::from(drop_x));
            map.insert("drop_y".into(), serde_json::Value::from(drop_y));
        }
        body
    })
}

fn state_item(st: &State, index: usize) -> Option<serde_json::Value> {
    let model = st.model.as_ref()?;
    let display = std::sync::Arc::clone(model.display());
    let listing = model.listing();
    let item_index = *st.rows.get(index)? as usize;
    let item = listing.items().get(item_index);
    let folder = item.is_some_and(|item| item.is_dir != 0);
    let raw = listing.name(item_index).unwrap_or_default();
    let name = display.units(item_index).map(|units| String::from_utf16_lossy(units)).unwrap_or_else(|| raw.clone());
    let star = super::stars::name_marked(&super::stars::ok_names(&st.path), &raw);
    Some(serde_json::json!({
        "kind": "item",
        "index": index,
        "name": name,
        "date": format_filetime(item.map(|item| item.written).unwrap_or(0), None),
        "type": model.type_label(item_index),
        "size": format_size(item.map(|item| item.size).unwrap_or(0), folder, None),
        "folder": folder,
        "star": star,
    }))
}

pub(crate) fn channel_toggle_group(hwnd: HWND, id: &str) -> std::result::Result<ChannelView, String> {
    let pane = with_state(hwnd, |st| st.pane).ok_or_else(|| "native list is not showing".to_string())?;
    if !toggle_pane_group(pane, id) {
        return Err(format!("no group {id}"));
    }
    flush_list(hwnd);
    channel_view(hwnd).ok_or_else(|| "native list is not showing".to_string())
}

pub(crate) fn channel_scroll(hwnd: HWND, how: ChannelScroll) -> std::result::Result<ChannelView, String> {
    interrupt_rename(hwnd, super::rename_click::Interrupt::Scrolled);
    let page = with_state(hwnd, |st| body_page(hwnd, st.dpi)).ok_or_else(|| "native list is not showing".to_string())?;
    let moved = with_state(hwnd, |st| {
        let old_top = st.top;
        let old_focus = st.focus;
        let old_y = st.scroll_y;
        if st.grouped() {
            ensure_flow(hwnd, st);
            match &how {
                ChannelScroll::Delta(delta) => {
                    if st.icon() {
                        let g = icon_geom(hwnd, st);
                        scroll_icon(st, *delta, &g, FocusRule::Clamp);
                    } else {
                        scroll_rows(hwnd, st, *delta, page, FocusRule::Clamp);
                    }
                }
                ChannelScroll::Index(index) => {
                    if st.rows.is_empty() || *index >= st.rows.len() {
                        return Err(format!("row {index} is outside 0..{}", st.rows.len()));
                    }
                    st.focus = *index;
                    if st.icon() {
                        let g = icon_geom(hwnd, st);
                        st.scroll_y = st.flow.reveal_scroll(*index, st.scroll_y, g.body_h);
                    } else {
                        let visual = st.flow.detail_row_of_item(*index).unwrap_or(0);
                        let m = metrics(st.dpi);
                        let gh = st.flow.detail_group_h(m.row_h);
                        st.top = st.flow.detail_reveal(visual, st.top, detail_body(hwnd, st), m.row_h, gh);
                    }
                }
                ChannelScroll::Name(name) => {
                    let index = find_name(st, name).ok_or_else(|| format!("no row named {name}"))?;
                    st.focus = index;
                    if st.icon() {
                        let g = icon_geom(hwnd, st);
                        st.scroll_y = st.flow.reveal_scroll(index, st.scroll_y, g.body_h);
                    } else {
                        let visual = st.flow.detail_row_of_item(index).unwrap_or(0);
                        let m = metrics(st.dpi);
                        let gh = st.flow.detail_group_h(m.row_h);
                        st.top = st.flow.detail_reveal(visual, st.top, detail_body(hwnd, st), m.row_h, gh);
                    }
                }
            }
            return Ok((old_top, old_focus, old_y));
        }
        let count = st.rows.len();
        let next = match &how {
            ChannelScroll::Delta(delta) => {
                if st.icon() {
                    let g = icon_geom(hwnd, st);
                    let columns = g.grid.columns.max(1);
                    let row = old_top / columns;
                    let moved = if *delta < 0 { row.saturating_sub((-*delta) as usize) } else { row.saturating_add(*delta as usize) };
                    g.rows.clamp_top(moved.saturating_mul(columns), g.body_h)
                } else if *delta < 0 {
                    st.top.saturating_sub((-*delta) as usize)
                } else {
                    st.top.saturating_add(*delta as usize)
                }
            }
            ChannelScroll::Index(index) => {
                if count == 0 || *index >= count {
                    return Err(format!("row {index} is outside 0..{count}"));
                }
                *index
            }
            ChannelScroll::Name(name) => find_name(st, name).ok_or_else(|| format!("no row named {name}"))?,
        };
        st.top = if st.icon() {
            match &how {
                ChannelScroll::Delta(_) => next,
                _ => {
                    let g = icon_geom(hwnd, st);
                    g.rows.reveal_item(next, st.top, g.body_h)
                }
            }
        } else {
            clamp_top(next, count, page)
        };
        st.anchor = st.rows.get(st.top).copied();
        Ok((old_top, old_focus, old_y))
    });
    let (old_top, old_focus, old_y) = moved.ok_or_else(|| "native list is not showing".to_string())??;
    finish_scroll(hwnd, old_top, old_focus, old_y);
    flush_list(hwnd);
    channel_view(hwnd).ok_or_else(|| "native list is not showing".to_string())
}

pub(crate) fn channel_focus(hwnd: HWND, how: ChannelPick) -> std::result::Result<ChannelView, String> {
    interrupt_rename(hwnd, super::rename_click::Interrupt::FocusChanged);
    let page = with_state(hwnd, |st| body_page(hwnd, st.dpi)).ok_or_else(|| "native list is not showing".to_string())?;
    let moved = with_state(hwnd, |st| {
        let count = st.rows.len();
        let index = match &how {
            ChannelPick::Index(index) => {
                if count == 0 || *index >= count {
                    return Err(format!("row {index} is outside 0..{count}"));
                }
                *index
            }
            ChannelPick::Name(name) => find_name(st, name).ok_or_else(|| format!("no row named {name}"))?,
        };
        let old = st.focus;
        let old_top = st.top;
        let old_y = st.scroll_y;
        st.focus = index;
        if st.grouped() {
            ensure_flow(hwnd, st);
            if st.icon() {
                let g = icon_geom(hwnd, st);
                st.scroll_y = st.flow.reveal_scroll(st.focus, st.scroll_y, g.body_h);
            } else {
                let visual = st.flow.detail_row_of_item(st.focus).unwrap_or(0);
                let m = metrics(st.dpi);
                let gh = st.flow.detail_group_h(m.row_h);
                st.top = st.flow.detail_reveal(visual, st.top, detail_body(hwnd, st), m.row_h, gh);
            }
        } else {
            st.top = if st.icon() {
                let g = icon_geom(hwnd, st);
                g.rows.reveal_item(st.focus, st.top, g.body_h)
            } else {
                layout::reveal(st.focus, st.top, page, count)
            };
        }
        st.anchor = st.rows.get(st.top).copied();
        Ok((old, index, old_top, st.top, old_y))
    });
    let (old, _index, old_top, _top, old_y) = moved.ok_or_else(|| "native list is not showing".to_string())??;
    finish_scroll(hwnd, old_top, old, old_y);
    flush_list(hwnd);
    refresh_chrome(hwnd);
    channel_view(hwnd).ok_or_else(|| "native list is not showing".to_string())
}

fn find_name(st: &State, name: &str) -> Option<usize> {
    let model = st.model.as_ref()?;
    // Real name first, so a path and a saved focus still land on the file.
    // The name on screen is the fallback (a hidden extension, a localized folder).
    let raw_hit = {
        let listing = model.listing();
        st.rows.iter().position(|&index| listing.name(index as usize).is_some_and(|row| row.eq_ignore_ascii_case(name)))
    };
    if let Some(index) = raw_hit {
        return Some(index);
    }
    st.rows.iter().position(|&index| model.shown_name(index as usize).eq_ignore_ascii_case(name))
}

fn on_screen(top: usize, body_h: i32, row_h: i32, count: usize) -> (usize, usize) {
    if count == 0 || row_h <= 0 || body_h <= 0 {
        let start = top.min(count);
        return (start, start);
    }
    let shown = (body_h as usize).div_ceil(row_h as usize);
    let start = top.min(count);
    (start, start.saturating_add(shown).min(count))
}

fn view_of(hwnd: HWND, st: &State) -> ChannelView {
    let m = metrics(st.dpi);
    let mut rc = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    let icon = st.icon();
    let g = icon.then(|| icon_geom(hwnd, st));
    let (mut start, mut end, cell_w, cell_h, icon_px, columns, header_h, row_h) = if let Some(g) = g.as_ref() {
        let range = g.rows.visible(st.top, g.body_h);
        (range.start, range.end, g.grid.cell_w, g.grid.cell_h, g.grid.icon, g.grid.columns, 0, g.grid.cell_h)
    } else {
        let body_h = (rc.bottom - m.header_h).max(0);
        let (start, end) = on_screen(st.top, body_h, m.row_h, st.rows.len());
        (start, end, rc.right.max(0), m.row_h, icons::icon_px(st.dpi) as i32, 1, m.header_h, m.row_h)
    };
    if st.grouped() && !icon {
        let body_h = (rc.bottom - m.header_h).max(0);
        (start, end) = grouped_detail_band(st, body_h, m.row_h);
    }
    let slots: Vec<usize> = if st.grouped() {
        if icon {
            let body = g.as_ref().map(|item| item.body_h).unwrap_or(rc.bottom.max(0));
            st.flow.items_in_y(st.scroll_y, st.scroll_y.saturating_add(body))
        } else {
            let mut items = Vec::new();
            for visual in start..end {
                if let Place::Item(index) = st.flow.place_details(visual) {
                    items.push(index);
                }
            }
            items
        }
    } else {
        (start..end).collect()
    };
    let marked_names = super::stars::ok_names(&st.path);
    let mut rows = Vec::new();
    if let Some(model) = st.model.as_ref() {
        let display = std::sync::Arc::clone(model.display());
        let listing = model.listing();
        for row in slots {
            let Some(&index) = st.rows.get(row) else { continue };
            let index = index as usize;
            let item = listing.items().get(index);
            let folder = item.is_some_and(|item| item.is_dir != 0);
            let raw = listing.name(index).unwrap_or_default();
            let name = display.units(index).map(|units| String::from_utf16_lossy(units)).unwrap_or_else(|| raw.clone());
            let written = item.map(|item| item.written).unwrap_or(0);
            let (cell_row, cell_col) = if columns <= 1 { (row, 0) } else { grid::cell_of(row, columns) };
            let file_size = item.map(|item| item.size).unwrap_or(0);
            let px = icon_edge(st);
            let link = item.is_some_and(|item| item.kind == Kind::Link);
            let attrs = item.map(|item| item.attrs).unwrap_or(0);
            let icon = row_icon(&st.path, &raw, attrs, link, px);
            let thumb = thumbs::lookup(&st.path, &raw, file_size, written, px, folder, st.view);
            let show = thumbs::cell_face(matches!(icon, IconState::Ready(_)), thumb).to_string();
            let star = super::stars::name_marked(&marked_names, &raw);
            rows.push(ChannelRow {
                index: row,
                name,
                date: format_filetime(written, None),
                kind: model.type_label(index).to_string(),
                size: format_size(file_size, folder, None),
                folder,
                row: cell_row,
                col: cell_col,
                show,
                star,
            });
            if rows.len() == 4096 {
                break;
            }
        }
    }
    let focus_name = if st.rows.is_empty() {
        String::new()
    } else {
        st.model.as_ref().and_then(|model| st.rows.get(st.focus).map(|&index| model.shown_name(index as usize))).unwrap_or_default()
    };
    let types_ready = st.failed || st.rows.is_empty() || st.model.as_ref().is_some_and(|model| model.types_ready());
    let painted = st.painted_rows || st.timed_draw;
    let listing_complete = st.failed || (st.complete && types_ready);
    ChannelView {
        path: st.path.clone(),
        focus: st.focus,
        focus_name,
        top: st.top,
        total: st.rows.len(),
        visible_start: start,
        visible_end: end,
        rows,
        painted,
        listing_complete,
        types_ready,
        failed: st.failed,
        dpi: st.dpi,
        row_h,
        header_h,
        widths: st.widths,
        mode: st.view.name().to_string(),
        cell_w,
        cell_h,
        icon_px,
        grid_columns: columns,
    }
}

fn watch_state(st: &State) -> serde_json::Value {
    let stats = st.watch.stats();
    serde_json::json!({
        "path": stats.path,
        "watching": stats.watching,
        "events": stats.events,
        "batches": stats.batches,
        "relists": stats.relists,
        "pending": stats.pending,
        "shell": stats.shell,
    })
}

fn on_watch(hwnd: HWND) {
    let mut climb = false;
    let mut relist = false;
    let mut kick = false;
    with_state(hwnd, |st| {
        for note in st.watch.take_notes() {
            if note.generation != st.watch.generation() || note.epoch != st.watch.epoch() {
                continue;
            }
            match note.body {
                watch::ReadyBody::Quiet => {
                    st.watch.note_batch();
                    st.watch.set_applying(false);
                }
                watch::ReadyBody::Relist => {
                    st.watch.set_applying(false);
                    relist = true;
                }
                watch::ReadyBody::Model { model, change, sort, filter } => {
                    st.watch.note_batch();
                    st.watch.set_applying(false);
                    if sort != st.sort || filter != st.filter {
                        st.queued = Some(std::sync::Arc::new(watch::listing_from(&change.rows)));
                        kick = true;
                    } else {
                        let paint = install_kept(hwnd, st, model, Some(change));
                        st.watch.store_paint(paint);
                        st.complete = true;
                        st.listing_done = true;
                        st.failed = false;
                    }
                }
            }
        }
        for batch in st.watch.drain_incoming() {
            if batch.generation != st.watch.generation() {
                st.watch.ack();
                continue;
            }
            st.watch.ack();
            if batch.gone {
                climb = true;
                break;
            }
            if relist || st.watch.relisting() {
                if !batch.relist {
                    st.watch.enqueue(batch);
                }
                continue;
            }
            if batch.relist {
                relist = true;
                continue;
            }
            if st.watch.applying() || st.model.is_none() {
                st.watch.enqueue(batch);
                continue;
            }
            begin_apply(hwnd, st, batch.events);
        }
    });
    if climb {
        climb_away(hwnd);
        return;
    }
    let paint = with_state(hwnd, |st| st.watch.take_paint()).flatten();
    if let Some(paint) = paint {
        present_delta(hwnd, paint);
    }
    if kick {
        kick_model(hwnd);
    }
    if relist {
        begin_relist(hwnd);
        return;
    }
    pump_watch(hwnd);
}

fn on_watch_shell(hwnd: HWND, wp: WPARAM, lp: LPARAM) {
    let watched = with_state(hwnd, |st| st.path.clone()).unwrap_or_default();
    if unsafe { watch::shell_effect(wp, lp, &watched) } == delta::ShellEffect::Climb {
        climb_away(hwnd);
    }
}

fn pump_watch(hwnd: HWND) {
    let mut relist = false;
    let mut climb = false;
    with_state(hwnd, |st| {
        if st.watch.applying() || st.watch.relisting() {
            return;
        }
        while let Some(batch) = st.watch.pop_queued() {
            if batch.generation != st.watch.generation() {
                continue;
            }
            if batch.gone {
                climb = true;
                return;
            }
            if batch.relist {
                relist = true;
                return;
            }
            if st.model.is_none() {
                st.watch.defer(batch);
                return;
            }
            begin_apply(hwnd, st, batch.events);
            return;
        }
    });
    if climb {
        climb_away(hwnd);
    } else if relist {
        begin_relist(hwnd);
    }
}

fn begin_apply(hwnd: HWND, st: &mut State, events: Vec<delta::DirEvent>) {
    let Some(model) = st.model.as_ref() else {
        st.watch.defer(watch::Incoming { generation: st.watch.generation(), relist: false, gone: false, events });
        return;
    };
    let rows = watch::records_of(model.listing());
    let sort = st.sort;
    let filter = st.filter.clone();
    let generation = st.watch.generation();
    let epoch = st.watch.bump_epoch();
    let dir = st.path.clone();
    st.watch.set_applying(true);
    watch::spawn_apply(dir, rows, events, sort, filter, generation, epoch, hwnd.0 as isize, st.watch.apply_slot());
}

fn begin_relist(hwnd: HWND) {
    let job = with_state(hwnd, |st| {
        let path = st.path.clone();
        if path.is_empty() {
            st.watch.set_applying(false);
            return None;
        }
        st.watch.restart(hwnd, &path);
        st.watch.mark_relisting();
        st.listing_done = false;
        st.inflight = None;
        st.pending = false;
        st.queued = None;
        let generation = st.generation.bump();
        Some(crate::pane::native::enumerate::ListingRequest {
            dir: PathBuf::from(path),
            generation,
            token: st.generation.token(),
            hwnd: hwnd.0 as isize,
            msg: WM_NATIVE_ENUM,
            slot: Arc::clone(&st.enum_slot),
            timing: StreamTiming::standard(),
            limits: ReadLimits::standard(),
            t0: st.t0,
            #[cfg(test)]
            on_item: None,
        })
    });
    if let Some(job) = job.flatten() {
        let _ = crate::pane::native::enumerate::request_listing(job);
    }
}

fn apply_born(hwnd: HWND, st: &mut State, born: &[String]) -> Option<(bool, Vec<usize>)> {
    let mut views: Vec<usize> = born.iter().filter_map(|name| find_name(st, name)).collect();
    views.sort_unstable();
    views.dedup();
    let &first = views.first()?;
    let len = listing_len(st);
    st.sel.clear();
    for view in &views {
        if let Some(&id) = st.rows.get(*view) {
            st.sel.set_on(len, id);
        }
    }
    st.focus = first;
    if let Some(&id) = st.rows.get(first) {
        st.sel.set_anchor(Some(id));
    }
    let top = st.top;
    let y = st.scroll_y;
    reveal_focus(hwnd, st);
    Some((st.top != top || st.scroll_y != y, views))
}

fn on_born(hwnd: HWND) {
    let plan = with_state(hwnd, |st| {
        let names = row_names(st);
        let born = super::clip::claim(&st.path, &names);
        if born.is_empty() {
            return None;
        }
        apply_born(hwnd, st, &born)
    })
    .flatten();
    let Some((jumped, views)) = plan else { return };
    if jumped {
        invalidate_full(hwnd, "data");
    } else if !views.is_empty() {
        let rows: Vec<Option<usize>> = views.into_iter().map(Some).collect();
        invalidate_rows(hwnd, &rows, "data");
    }
    sync_bars(hwnd);
    unsafe { crate::update_status() };
}

fn install_kept(hwnd: HWND, st: &mut State, model: ListModel, carried: Option<delta::Change>) -> watch::DeltaPaint {
    let old_names = row_names(st);
    let old_scroll = st.top;
    let focus_name = focus_name_of(st);
    let top_name = top_anchor_name(st);
    let grouped = st.grouped();
    let icon = st.icon();
    let screen = if grouped && icon { item_screen(st, &top_name) } else { 0 };
    let visual_off = if grouped && !icon { visual_offset(st, &top_name) } else { 0 };
    let old_recs = st.model.as_ref().map(|model| watch::records_of(model.listing())).unwrap_or_default();
    let old_listing = listing_names(st);
    st.model = Some(model);
    let new_recs = st.model.as_ref().map(|model| watch::records_of(model.listing())).unwrap_or_default();
    let (refresh, dropped, renames) = match carried {
        Some(change) => (change.refresh, change.dropped, change.renames),
        None => delta::diff_records(&old_recs, &new_recs),
    };
    let new_listing = listing_names(st);
    st.sel = st.sel.remap(&old_listing, &new_listing, &renames);
    rebuild_rows(st);
    let new_names = row_names(st);
    let (focus_i, top_i) = delta::place(&old_names, &new_names, &focus_name, &top_name, &renames);
    let page = page_capacity(hwnd, st);
    let new_item_top = if st.rows.is_empty() {
        st.focus = 0;
        st.top = 0;
        st.scroll_y = 0;
        0
    } else {
        st.focus = focus_i.min(st.rows.len() - 1);
        let anchor = top_i.min(st.rows.len() - 1);
        if grouped && icon {
            ensure_flow(hwnd, st);
            let g = icon_geom(hwnd, st);
            if st.flow.content_h() <= g.body_h {
                st.scroll_y = 0;
                st.top = 0;
            } else if let Some((_, y)) = st.flow.item_origin(anchor) {
                st.scroll_y = group::clamp_scroll(y.saturating_sub(screen), st.flow.content_h(), g.body_h);
                st.top = anchor;
            }
        } else if grouped {
            ensure_flow(hwnd, st);
            let m = metrics(st.dpi);
            let gh = st.flow.detail_group_h(m.row_h);
            let visual = st.flow.detail_row_of_item(anchor).unwrap_or(0);
            let body = detail_body(hwnd, st);
            let content = st.flow.detail_content_px(m.row_h, gh);
            let max_top = st.flow.detail_max_top(body, m.row_h, gh);
            let want = visual.saturating_sub(visual_off);
            st.top = if content <= body { 0 } else { want.min(max_top) };
        } else {
            // One offset for the rows and the scrollbar. A list that fits starts at 0.
            st.top = delta::scroll_offset(st.rows.len(), anchor, page);
            st.scroll_y = 0;
        }
        let anchor_at = if grouped { anchor } else { st.top };
        if let Some(row) = st.rows.get(anchor_at) {
            st.anchor = Some(*row);
        }
        st.top
    };
    let focus_removed = !focus_name.is_empty() && !new_names.iter().any(|name| name.eq_ignore_ascii_case(&focus_name));
    let born = super::clip::claim(&st.path, &new_names);
    let mut extra = Vec::new();
    let mut jumped = false;
    if !born.is_empty() {
        if let Some((jump, views)) = apply_born(hwnd, st, &born) {
            jumped = jump;
            extra = views;
        }
    } else if focus_removed && !st.rows.is_empty() {
        let view = st.focus.min(st.rows.len() - 1);
        if let Some(&id) = st.rows.get(view) {
            st.sel.click_one(listing_len(st), id);
        }
        let top = st.top;
        let y = st.scroll_y;
        reveal_focus(hwnd, st);
        jumped = st.top != top || st.scroll_y != y;
        extra.push(view);
    }
    let plan = delta::paint_plan(&old_names, &new_names, old_scroll, new_item_top, page, &refresh);
    let mut full = plan.full || jumped;
    let mut rows = plan.rows;
    if !full {
        for view in extra {
            if !rows.contains(&view) {
                rows.push(view);
            }
        }
    }
    if grouped && (full || !rows.is_empty()) {
        full = true;
        rows.clear();
    }
    let shrunk = new_names.len() < old_names.len();
    if full {
        st.pending_clear.clear();
    } else if shrunk && grouped {
        full = true;
        rows.clear();
        st.pending_clear.clear();
    } else if shrunk {
        note_vacated(hwnd, st, old_names.len(), new_names.len(), &mut rows);
    }
    watch::DeltaPaint { full, rows, refresh, dropped, path: st.path.clone() }
}

/// Remember on-screen slots that the count drop emptied, and redraw the cells their inflate overlaps.
fn note_vacated(hwnd: HWND, st: &mut State, old_count: usize, new_count: usize, rows: &mut Vec<usize>) {
    let Some(rc) = client_box(hwnd) else { return };
    let m = metrics(st.dpi);
    let (indexes, columns) = if st.icon() {
        let g = icon_geom(hwnd, st);
        let indexes = grid::vacated(old_count, new_count, st.top, g.grid.columns, g.body_h, g.grid.cell_h);
        for index in &indexes {
            if let Some(rect) = grid::slot_dirty(*index, st.top, g.grid.columns, g.grid.cell_w, g.grid.cell_h, rc.right, rc.bottom, m.inflate) {
                if !st.pending_clear.contains(&rect) {
                    st.pending_clear.push(rect);
                }
            }
        }
        (indexes, g.grid.columns)
    } else {
        let body = (rc.bottom - m.header_h).max(0);
        let indexes = grid::vacated(old_count, new_count, st.top, 1, body, m.row_h);
        for index in &indexes {
            if let Some(rect) = row_invalidate_rect(*index, st.top, &m, rc.right, rc.bottom) {
                if !st.pending_clear.contains(&rect) {
                    st.pending_clear.push(rect);
                }
            }
        }
        (indexes, 1)
    };
    for index in indexes {
        for near in grid::adjacent(index, columns, new_count) {
            if !rows.contains(&near) {
                rows.push(near);
            }
        }
    }
}

fn row_names(st: &State) -> Vec<String> {
    let Some(model) = st.model.as_ref() else { return Vec::new() };
    st.rows.iter().filter_map(|&index| model.listing().name(index as usize)).collect()
}

fn top_anchor_name(st: &State) -> String {
    if st.rows.is_empty() {
        return String::new();
    }
    let index = if st.grouped() && !st.icon() {
        let mut found = None;
        let end = st.flow.detail_len().max(st.top.saturating_add(1));
        for visual in st.top..end {
            if let Place::Item(item) = st.flow.place_details(visual) {
                found = Some(item);
                break;
            }
        }
        found.unwrap_or(st.top.min(st.rows.len() - 1))
    } else if st.grouped() && st.icon() {
        let h = st.flow.cell_h.max(1);
        st.flow.items_in_y(st.scroll_y, st.scroll_y.saturating_add(h)).first().copied().unwrap_or(st.focus.min(st.rows.len() - 1))
    } else {
        st.top.min(st.rows.len() - 1)
    };
    st.model.as_ref().and_then(|model| st.rows.get(index).and_then(|&row| model.listing().name(row as usize))).unwrap_or_default()
}

fn visual_offset(st: &State, name: &str) -> usize {
    let Some(item) = find_name(st, name) else { return 0 };
    st.flow.detail_row_of_item(item).unwrap_or(st.top).saturating_sub(st.top)
}

fn item_screen(st: &State, name: &str) -> i32 {
    let Some(item) = find_name(st, name) else { return 0 };
    let Some((_, y)) = st.flow.item_origin(item) else { return 0 };
    y - st.scroll_y
}

/// How many rows or cells fit in the body. This does not depend on the scroll offset.
fn page_capacity(hwnd: HWND, st: &State) -> usize {
    if st.icon() {
        let g = icon_geom(hwnd, st);
        if !st.grouped() && g.rows.fits(g.body_h) {
            return st.rows.len().max(1);
        }
        g.page_rows.saturating_mul(g.grid.columns.max(1)).max(1)
    } else {
        body_page(hwnd, st.dpi).max(1)
    }
}

fn present_delta(hwnd: HWND, paint: watch::DeltaPaint) {
    icons::forget(&paint.path, &paint.dropped);
    icons::forget(&paint.path, &paint.refresh);
    thumbs::forget(&paint.path, &paint.dropped);
    if paint.full {
        with_state(hwnd, |st| st.pending_clear.clear());
        invalidate_full(hwnd, "data");
    } else {
        let clears = with_state(hwnd, |st| st.pending_clear.clone()).unwrap_or_default();
        if !paint.rows.is_empty() {
            let rows: Vec<Option<usize>> = paint.rows.into_iter().map(Some).collect();
            invalidate_rows(hwnd, &rows, "data");
        }
        invalidate_clears(hwnd, &clears);
    }
    let refresh = paint.refresh;
    let wanted = with_state(hwnd, |st| {
        let hit = refresh.iter().any(|name| find_name(st, name).is_some());
        if hit {
            st.icon_force = true;
        }
        hit
    })
    .unwrap_or(false);
    if wanted {
        schedule_icons(hwnd);
    }
    sync_bars(hwnd);
    unsafe { crate::update_status() };
}

fn climb_away(hwnd: HWND) {
    let Some((pane, path)) = with_state(hwnd, |st| {
        let pane = st.pane;
        let path = st.path.clone();
        st.watch.stop();
        (pane, path)
    }) else {
        return;
    };
    let up = crate::pane::near_dir(&path, |candidate| std::fs::metadata(candidate).map(|meta| meta.is_dir()));
    let Some(up) = up else {
        with_state(hwnd, |st| {
            st.failed = true;
            st.complete = true;
            st.rows.clear();
            st.model = None;
        });
        invalidate_full(hwnd, "data");
        unsafe { crate::update_status() };
        return;
    };
    if up.eq_ignore_ascii_case(&path) {
        return;
    }
    let leaf = path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("").to_string();
    unsafe {
        crate::app(|app| crate::pane::gone_note(app, &path, &up));
        crate::update_status();
    }
    if !leaf.is_empty() {
        set_recall_pane(pane, open::Recall::reveal(leaf));
    }
    if unsafe { !crate::navigate(pane, &up) } {
        clear_recall_pane(pane);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, DispatchMessageW, PeekMessageW, RegisterClassW, TranslateMessage, MSG, PM_REMOVE, WINDOW_EX_STYLE, WNDCLASSW, WS_POPUP};

    use super::{batch_plan, on_enum, on_model, with_state, BatchPlan, Inflight, WM_NATIVE_ENUM, WM_NATIVE_MODEL};
    use crate::pane::native::enumerate::{EnumNote, Generation, Listing, Phase};
    use crate::pane::native::model::{request_model, ModelRequest, SortSpec};

    #[test]
    fn empty_folder_text_is_the_shell_sentence() {
        let text = super::shell_folder_empty();
        assert!(!text.is_empty(), "{text}");
        assert_ne!(text, "이 폴더는 비어 있어요.");
    }

    #[test]
    fn the_first_screen_uses_the_earliest_partial() {
        let phases = [Phase::Partial, Phase::Partial, Phase::Complete];
        assert_eq!(batch_plan(false, &phases), BatchPlan { now: Some(0), follow: Some(2) });
        assert_eq!(batch_plan(true, &phases), BatchPlan { now: Some(2), follow: None });
    }

    #[test]
    fn one_complete_batch_is_the_screen() {
        assert_eq!(batch_plan(false, &[Phase::Complete]), BatchPlan { now: Some(0), follow: None });
        assert_eq!(batch_plan(false, &[Phase::Failed, Phase::Partial]), BatchPlan { now: Some(1), follow: None });
    }

    /// The timing clock is off (`t0 == 0`). A partial still paints first, and the
    /// complete follow-up has to fill type names. This failed when `saw_first`
    /// moved only inside the timing-file branch.
    #[test]
    fn the_type_column_fills_after_the_partial_without_a_timing_clock() {
        let window = list_window();
        let mut full = Listing::new();
        full.push_synthetic("docs", 1, 0, true);
        full.push_synthetic("notes.txt", 2, 40, false);
        let partial = Arc::new(full.prefix(1));
        let full = Arc::new(full);
        let (generation, slot) = with_state(window.0, |st| {
            st.t0 = 0;
            st.saw_first = false;
            (st.generation.current(), Arc::clone(&st.enum_slot))
        })
        .unwrap();
        let worker = std::thread::current().id();
        slot.push(EnumNote { generation, phase: Phase::Partial, listing: Some(partial), error: None, worker });
        slot.push(EnumNote { generation, phase: Phase::Complete, listing: Some(Arc::clone(&full)), error: None, worker });
        on_enum(window.0);
        let ready = pump_models(window.0, Duration::from_secs(5), |st| {
            st.model.as_ref().is_some_and(|model| model.types_ready() && model.listing().len() == full.len())
        });
        assert!(ready, "type pass did not arrive");
        with_state(window.0, |st| {
            let model = st.model.as_ref().unwrap();
            let folder = labeled(model, &full, true);
            let file = labeled(model, &full, false);
            assert!(!folder.is_empty(), "folder type");
            assert!(!file.is_empty(), "file type");
        });
    }

    /// Deferred and typed models for one listing land in one drain. Applying the
    /// deferred model used to clear `inflight` and drop the labels.
    #[test]
    fn a_type_pass_in_the_same_drain_is_not_dropped() {
        let window = list_window();
        let mut listing = Listing::new();
        listing.push_synthetic("docs", 1, 0, true);
        listing.push_synthetic("notes.txt", 2, 40, false);
        let listing = Arc::new(listing);
        let generation = Generation::new();
        let built = |defer_types: bool| {
            let slot = Arc::new(crate::pane::native::model::ModelSlot::new());
            request_model(ModelRequest {
                listing: Arc::clone(&listing),
                base_keys: None,
                sort: SortSpec::default(),
                filter: String::new(),
                generation: generation.current(),
                token: generation.token(),
                hwnd: 0,
                msg: 0,
                slot: Arc::clone(&slot),
                t0: 0,
                defer_types,
                show_ext: true,
                dir: String::new(),
            })
            .join()
            .unwrap();
            slot.drain().pop().unwrap().model
        };
        let deferred = built(true);
        let typed = built(false);
        assert!(!deferred.types_ready());
        assert!(typed.types_ready());
        let ptr = Arc::as_ptr(&listing) as usize;
        let (gen, slot) = with_state(window.0, |st| {
            st.t0 = 0;
            st.saw_first = false;
            st.sort = SortSpec::default();
            st.filter.clear();
            st.queued = Some(Arc::clone(&listing));
            st.inflight = Some(Inflight { ptr, sort: st.sort, filter: st.filter.clone(), show_ext: st.show_ext });
            (st.generation.current(), Arc::clone(&st.model_slot))
        })
        .unwrap();
        let worker = std::thread::current().id();
        slot.push(crate::pane::native::model::ModelNote { generation: gen, model: deferred, worker });
        slot.push(crate::pane::native::model::ModelNote { generation: gen, model: typed, worker });
        on_model(window.0);
        with_state(window.0, |st| {
            let model = st.model.as_ref().expect("model");
            assert!(model.types_ready());
            assert!(!labeled(model, &listing, true).is_empty(), "folder type");
            assert!(!labeled(model, &listing, false).is_empty(), "file type");
        });
    }

    /// A real directory, not a synthetic listing. Type text is what the channel
    /// reports for the visible rows, which is the same string paint draws.
    #[test]
    fn a_temp_folder_reports_type_text_for_a_folder_and_a_file() {
        let dir = std::env::temp_dir().join(format!("maguro-list-channel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("SubFolder")).unwrap();
        std::fs::write(dir.join("note.txt"), b"hello").unwrap();
        let _cleanup = DirGuard(&dir);
        let window = list_window();
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(window.0, None, 0, 0, 800, 600, windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER | windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE);
        }
        let (generation, token, slot) = with_state(window.0, |st| {
            st.path = dir.display().to_string();
            st.t0 = 0;
            st.saw_first = false;
            st.complete = false;
            st.painted_rows = false;
            st.timed_draw = false;
            let generation = st.generation.bump();
            (generation, st.generation.token(), Arc::clone(&st.enum_slot))
        })
        .unwrap();
        let worker = crate::pane::native::enumerate::request_listing(crate::pane::native::enumerate::ListingRequest {
            dir: dir.clone(),
            generation,
            token,
            hwnd: window.0.0 as isize,
            msg: WM_NATIVE_ENUM,
            slot,
            timing: crate::pane::native::enumerate::StreamTiming::standard(),
            limits: crate::pane::native::enumerate::ReadLimits::standard(),
            t0: 0,
            on_item: None,
        });
        let ready = pump_models(window.0, Duration::from_secs(15), |st| {
            st.complete && st.rows.len() >= 2 && st.model.as_ref().is_some_and(|model| model.types_ready())
        });
        let _ = worker.join();
        assert!(ready, "listing did not become ready");
        invalidate_and_paint(window.0);
        let view = super::channel_view(window.0).expect("view");
        let mut box_rc = windows::Win32::Foundation::RECT::default();
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(window.0, &mut box_rc) };
        assert!(view.ready(), "painted={} complete={} rows={} total={} client={}x{}", view.painted, view.listing_complete, view.rows.len(), view.total, box_rc.right, box_rc.bottom);
        let folder = view.rows.iter().find(|row| row.folder).expect("folder row");
        let file = view.rows.iter().find(|row| !row.folder).expect("file row");
        assert_eq!(folder.name, "SubFolder");
        assert_eq!(file.name, "note.txt");
        assert!(!folder.kind.is_empty(), "folder type blank");
        assert!(!file.kind.is_empty(), "file type blank");
        assert!(folder.size.is_empty(), "folder size should be blank, got {}", folder.size);
        assert!(!file.size.is_empty(), "file size blank");
    }

    fn invalidate_and_paint(hwnd: HWND) {
        // Call the paint path directly. The window proc swallows a panic, which
        // would leave `painted` false and hide the failure.
        super::invalidate_full(hwnd, "data");
        super::paint(hwnd);
    }

    struct DirGuard<'a>(&'a std::path::Path);
    impl Drop for DirGuard<'_> {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0);
        }
    }

    fn labeled(model: &crate::pane::native::model::ListModel, listing: &Listing, dir: bool) -> String {
        let index = model
            .view()
            .iter()
            .copied()
            .find(|&index| (listing.items()[index as usize].is_dir != 0) == dir)
            .expect("row");
        model.type_label(index as usize).to_string()
    }

    struct ListWindow(HWND);
    impl Drop for ListWindow {
        fn drop(&mut self) {
            unsafe { let _ = DestroyWindow(self.0); }
        }
    }

    fn list_window() -> ListWindow {
        static REGISTERED: std::sync::Once = std::sync::Once::new();
        REGISTERED.call_once(|| unsafe {
            let inst = GetModuleHandleW(None).unwrap_or_default();
            let class = WNDCLASSW {
                lpfnWndProc: Some(super::list_proc),
                hInstance: inst.into(),
                lpszClassName: windows::core::w!("MaguroNativeList"),
                ..Default::default()
            };
            let _ = RegisterClassW(&class);
        });
        let hwnd = unsafe {
            CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("MaguroNativeList"), windows::core::w!(""), WS_POPUP, 0, 0, 640, 480, None, None, None, None).unwrap_or_default()
        };
        assert!(!hwnd.0.is_null(), "native list window");
        ListWindow(hwnd)
    }

    fn pump_models(hwnd: HWND, limit: Duration, mut done: impl FnMut(&super::State) -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < limit {
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, Some(hwnd), WM_NATIVE_ENUM, WM_NATIVE_MODEL, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            let ready = with_state(hwnd, |st| done(st)).unwrap_or(false);
            if ready {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

