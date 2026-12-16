//! UI Automation provider for the drawn list.
//!
//! The window keeps one snapshot. Paint refreshes it only when a client is
//! listening, or when `WM_GETOBJECT` asks. Elements are created when a client
//! asks for them: the visible page, plus one row from the item container.
//! Provider methods read that snapshot. They do not call a UI Automation client
//! and they do not send a message to this window, so the UI thread cannot
//! deadlock on itself. A screen-reader invoke is posted and runs the list's
//! own open path.

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, AtomicPtr, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};
use windows::core::{implement, Error, IUnknown, IUnknownImpl, Interface, BOOL, HRESULT};
use windows::Win32::Foundation::{E_INVALIDARG, E_OUTOFMEMORY, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_BSTR, VT_I4, VT_UNKNOWN};
use windows::Win32::UI::Accessibility::{
    UiaClientsAreListening, UiaDisconnectProvider, UiaHostProviderFromHwnd, UiaReturnRawElementProvider, UiaRect, NavigateDirection, NavigateDirection_FirstChild,
    NavigateDirection_LastChild, NavigateDirection_NextSibling, NavigateDirection_Parent, NavigateDirection_PreviousSibling, ProviderOptions,
    ProviderOptions_ServerSideProvider, RowOrColumnMajor, RowOrColumnMajor_RowMajor, UiaAppendRuntimeId, UiaRootObjectId, IGridItemProvider, IGridProvider,
    IInvokeProvider, IItemContainerProvider, IRawElementProviderFragment, IRawElementProviderFragmentRoot, IRawElementProviderFragmentRoot_Impl,
    IRawElementProviderFragment_Impl, IRawElementProviderSimple, IRawElementProviderSimple_Impl, ISelectionItemProvider, ISelectionItemProvider_Impl,
    ISelectionProvider, ISelectionProvider_Impl, ITableItemProvider, ITableItemProvider_Impl, ITableProvider, ITableProvider_Impl, IVirtualizedItemProvider,
    IVirtualizedItemProvider_Impl, IGridItemProvider_Impl, IGridProvider_Impl, IInvokeProvider_Impl, IItemContainerProvider_Impl, UIA_AutomationIdPropertyId,
    UIA_ClassNamePropertyId, UIA_ControlTypePropertyId, UIA_FrameworkIdPropertyId, UIA_GridItemPatternId, UIA_GridPatternId, UIA_GroupControlTypeId,
    UIA_HasKeyboardFocusPropertyId, UIA_HeaderControlTypeId, UIA_HeaderItemControlTypeId, UIA_InvokePatternId, UIA_IsContentElementPropertyId,
    UIA_IsControlElementPropertyId, UIA_IsEnabledPropertyId, UIA_IsGridItemPatternAvailablePropertyId, UIA_IsGridPatternAvailablePropertyId,
    UIA_IsInvokePatternAvailablePropertyId, UIA_IsItemContainerPatternAvailablePropertyId, UIA_IsKeyboardFocusablePropertyId, UIA_IsOffscreenPropertyId,
    UIA_IsSelectionItemPatternAvailablePropertyId, UIA_IsSelectionPatternAvailablePropertyId, UIA_IsTableItemPatternAvailablePropertyId,
    UIA_IsTablePatternAvailablePropertyId, UIA_IsVirtualizedItemPatternAvailablePropertyId, UIA_ItemContainerPatternId, UIA_ListControlTypeId,
    UIA_ListItemControlTypeId, UIA_NamePropertyId, UIA_PATTERN_ID, UIA_PROPERTY_ID, UIA_SelectionItemIsSelectedPropertyId, UIA_SelectionItemPatternId,
    UIA_SelectionPatternId, UIA_TableItemPatternId, UIA_TablePatternId, UIA_VirtualizedItemPatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use super::enumerate::Listing;
use super::grid::{self, Grid};
use super::group::{self, Flow, Place};
use super::select::Selection;

pub(super) const WM_NATIVE_A11Y: u32 = WM_APP + 147;
pub(super) const OP_INVOKE: usize = 1;
pub(super) const OP_SELECT: usize = 2;
pub(super) const OP_ADD: usize = 3;
pub(super) const OP_REMOVE: usize = 4;
pub(super) const OP_REVEAL: usize = 5;

const SELECT_CAP: usize = 256;
const KIND_HEADER: i32 = 1;
const KIND_CELL: i32 = 2;
const KIND_GROUP: i32 = 3;
const KIND_ITEM: i32 = 4;

/// `S_OK` and a null interface. The generated thunk does not write the
/// out-pointer on `Err`, and UI Automation zeroes that pointer before the call.
fn none<T>() -> windows::core::Result<T> {
    Err(Error::from_hresult(HRESULT(0)))
}

pub(super) fn clients_listening() -> bool {
    unsafe { UiaClientsAreListening() }.as_bool()
}

/// Scrolls and paints skip the snapshot when this is false.
pub(super) fn publish_allowed(listening: bool, force: bool) -> bool {
    listening || force
}

/// One capture of the drawn list. `rows` are listing ids in view order.
/// Group headers are not rows.
pub(super) struct Live {
    pub path: String,
    pub details: bool,
    pub row_h: i32,
    pub header_h: i32,
    pub client_w: i32,
    pub client_h: i32,
    pub origin_x: i32,
    pub origin_y: i32,
    pub scroll_x: i32,
    pub top: usize,
    pub scroll_y: i32,
    pub columns: Vec<(String, i32)>,
    pub listing: Option<Arc<Listing>>,
    /// Names on screen. Identity falls back to the real file name.
    pub display: Arc<super::display::DisplayNames>,
    pub rows: Vec<u32>,
    pub sel: Selection,
    pub focus: Option<usize>,
    pub window_focused: bool,
    pub icon_columns: usize,
    pub cell_w: i32,
    pub cell_h: i32,
    pub grid_x: i32,
    pub grid_y: i32,
    /// Prefix of icon-row offsets under `grid_y`. Empty keeps a uniform `cell_h`.
    pub icon_tops: Vec<i32>,
    pub flow: Option<Flow>,
}

struct Col {
    name: String,
    width: i32,
}

enum Names {
    Plain(Vec<String>),
    Live(Arc<Listing>, Arc<super::display::DisplayNames>, Vec<u32>),
}

enum Marks {
    Flags(Vec<bool>),
    Bits(Selection),
}

#[derive(Clone, Copy)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

struct Book {
    path: String,
    details: bool,
    row_h: i32,
    header_h: i32,
    client_w: i32,
    client_h: i32,
    origin_x: i32,
    origin_y: i32,
    scroll_x: i32,
    top: usize,
    scroll_y: i32,
    columns: Vec<Col>,
    names: Names,
    marks: Marks,
    focus: Option<usize>,
    window_focused: bool,
    icon_columns: usize,
    cell_w: i32,
    cell_h: i32,
    grid_x: i32,
    grid_y: i32,
    icon_tops: Vec<i32>,
    flow: Option<Flow>,
}

enum Body {
    Group { band: usize },
    Item { index: usize },
}

#[derive(Clone, PartialEq, Eq)]
enum Child {
    Header,
    Cell(usize),
    Group(usize),
    Item(usize),
}

struct NodeInfo {
    control: &'static str,
    name: String,
    selected: bool,
    focused: bool,
    offscreen: bool,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    index: Option<usize>,
    children: Vec<NodeInfo>,
}

impl Book {
    fn from_live(live: Live) -> Self {
        let names = match live.listing {
            Some(listing) => Names::Live(listing, live.display, live.rows),
            None => Names::Plain(Vec::new()),
        };
        Self {
            path: live.path,
            details: live.details,
            row_h: live.row_h,
            header_h: live.header_h,
            client_w: live.client_w,
            client_h: live.client_h,
            origin_x: live.origin_x,
            origin_y: live.origin_y,
            scroll_x: live.scroll_x,
            top: live.top,
            scroll_y: live.scroll_y,
            columns: live.columns.into_iter().map(|(name, width)| Col { name, width }).collect(),
            names,
            marks: Marks::Bits(live.sel),
            focus: live.focus,
            window_focused: live.window_focused,
            icon_columns: live.icon_columns.max(1),
            cell_w: live.cell_w,
            cell_h: live.cell_h,
            grid_x: live.grid_x,
            grid_y: live.grid_y,
            icon_tops: live.icon_tops,
            flow: live.flow,
        }
    }

    fn len(&self) -> usize {
        match &self.names {
            Names::Plain(names) => names.len(),
            Names::Live(_, _, rows) => rows.len(),
        }
    }

    fn name(&self, view: usize) -> String {
        match &self.names {
            Names::Plain(names) => names.get(view).cloned().unwrap_or_default(),
            Names::Live(listing, display, rows) => {
                rows.get(view).map(|id| display.text(listing, *id as usize)).unwrap_or_default()
            }
        }
    }

    fn listing_id(&self, view: usize) -> Option<u32> {
        match &self.names {
            Names::Plain(_) => (view < self.len()).then_some(view as u32),
            Names::Live(_, _, rows) => rows.get(view).copied(),
        }
    }

    fn selected(&self, view: usize) -> bool {
        match &self.marks {
            Marks::Flags(flags) => flags.get(view).copied().unwrap_or(false),
            Marks::Bits(sel) => self.listing_id(view).is_some_and(|id| sel.contains(id)),
        }
    }

    fn selected_indexes(&self) -> Vec<usize> {
        let mut out = Vec::new();
        for index in 0..self.len() {
            if self.selected(index) {
                out.push(index);
                if out.len() == SELECT_CAP {
                    break;
                }
            }
        }
        out
    }

    fn label(&self) -> String {
        let trimmed = self.path.trim_end_matches(['\\', '/']);
        trimmed.rsplit(['\\', '/']).next().filter(|part| !part.is_empty()).unwrap_or("Items").to_string()
    }

    fn table(&self) -> bool {
        self.details && !self.columns.is_empty()
    }

    fn client_rect(&self) -> Rect {
        Rect { x: self.origin_x, y: self.origin_y, w: self.client_w.max(0), h: self.client_h.max(0) }
    }

    fn body_rect(&self) -> Rect {
        if self.details {
            Rect { x: self.origin_x, y: self.origin_y + self.header_h, w: self.client_w.max(0), h: (self.client_h - self.header_h).max(0) }
        } else {
            self.client_rect()
        }
    }

    fn item_collapsed(&self, index: usize) -> bool {
        let Some(flow) = &self.flow else { return false };
        if index >= self.len() {
            return false;
        }
        if !self.details {
            return flow.item_origin(index).is_none();
        }
        match flow.detail_row_of_item(index) {
            Some(visual) => matches!(flow.place_details(visual), Place::Header(_)),
            None => false,
        }
    }

    fn item_rect(&self, index: usize) -> Rect {
        if let Some(flow) = &self.flow {
            if !self.details {
                if let Some((x, y_content)) = flow.item_origin(index) {
                    return Rect { x: self.origin_x + x, y: self.origin_y + y_content - self.scroll_y, w: self.cell_w.max(0), h: flow.item_h(index).max(0) };
                }
            } else if let Some(visual) = flow.detail_row_of_item(index) {
                let gh = flow.detail_group_h(self.row_h);
                return Rect {
                    x: self.origin_x,
                    y: self.origin_y + flow.detail_screen_y(visual, self.top, self.header_h, self.row_h, gh),
                    w: self.client_w.max(0),
                    h: flow.detail_px_h(visual, self.row_h, gh).max(0),
                };
            }
        }
        if self.details {
            Rect {
                x: self.origin_x,
                y: self.origin_y + self.header_h + (index as i32 - self.top as i32) * self.row_h,
                w: self.client_w.max(0),
                h: self.row_h.max(0),
            }
        } else {
            let columns = self.icon_columns.max(1);
            let (row, col) = grid::cell_of(index, columns);
            let top_row = self.top / columns;
            let (y, h) = if self.icon_tops.len() > row.saturating_add(1) && self.icon_tops.len() > top_row {
                let base = self.icon_tops[top_row];
                let y0 = self.icon_tops[row];
                (self.grid_y + y0 - base, self.icon_tops[row + 1].saturating_sub(y0).max(0))
            } else {
                (self.grid_y + (row as i32 - top_row as i32) * self.cell_h, self.cell_h.max(0))
            };
            Rect {
                x: self.origin_x + self.grid_x + col as i32 * self.cell_w,
                y: self.origin_y + y,
                w: self.cell_w.max(0),
                h,
            }
        }
    }

    fn item_offscreen(&self, index: usize) -> bool {
        self.item_collapsed(index) || !intersects(self.item_rect(index), self.body_rect())
    }

    fn group_rect(&self, band: usize) -> Rect {
        let Some(flow) = &self.flow else { return Rect { x: 0, y: 0, w: 0, h: 0 } };
        if self.details {
            let visual = flow.detail_header(band).unwrap_or(0);
            let gh = flow.detail_group_h(self.row_h);
            Rect {
                x: self.origin_x,
                y: self.origin_y + flow.detail_screen_y(visual, self.top, self.header_h, self.row_h, gh),
                w: self.client_w.max(0),
                h: flow.detail_px_h(visual, self.row_h, gh).max(0),
            }
        } else {
            let y_content = flow.header_content_y(band).unwrap_or(0);
            Rect { x: self.origin_x, y: self.origin_y + y_content - self.scroll_y, w: self.client_w.max(0), h: flow.group_h.max(0) }
        }
    }

    fn group_name(&self, band: usize) -> String {
        self.flow.as_ref().and_then(|flow| flow.bands.get(band)).map(|item| group::header_text(&item.name, item.count)).unwrap_or_default()
    }

    fn cell_rect(&self, index: usize) -> Rect {
        let mut x = self.origin_x - self.scroll_x;
        for (i, col) in self.columns.iter().enumerate() {
            if i == index {
                return Rect { x, y: self.origin_y, w: col.width, h: self.header_h.max(0) };
            }
            x += col.width;
        }
        Rect { x: 0, y: 0, w: 0, h: 0 }
    }

    fn body(&self) -> Vec<Body> {
        if self.details {
            if self.flow.is_some() {
                return self.detail_groups();
            }
            return self.detail_rows();
        }
        if self.flow.is_some() {
            return self.icon_groups();
        }
        self.icon_rows()
    }

    fn detail_rows(&self) -> Vec<Body> {
        let body_h = (self.client_h - self.header_h).max(0);
        let (start, end) = on_screen(self.top, body_h, self.row_h, self.len());
        (start..end).filter(|index| !self.item_offscreen(*index)).map(|index| Body::Item { index }).collect()
    }

    fn detail_groups(&self) -> Vec<Body> {
        let Some(flow) = &self.flow else { return Vec::new() };
        let body_h = (self.client_h - self.header_h).max(0);
        let gh = flow.detail_group_h(self.row_h);
        let (start, end) = flow.detail_visible_band(self.top, body_h, self.row_h, gh);
        let mut out = Vec::new();
        for visual in start..end {
            match flow.place_details(visual) {
                Place::Header(band) => {
                    if intersects(self.group_rect(band), self.body_rect()) {
                        out.push(Body::Group { band });
                    }
                }
                Place::Item(index) => {
                    if !self.item_offscreen(index) {
                        out.push(Body::Item { index });
                    }
                }
                Place::Miss => {}
            }
        }
        out
    }

    fn icon_rows(&self) -> Vec<Body> {
        if self.icon_tops.len() >= 2 {
            let columns = self.icon_columns.max(1);
            let n = self.icon_tops.len() - 1;
            if n == 0 || self.len() == 0 {
                return Vec::new();
            }
            let top_row = (self.top / columns).min(n - 1);
            let mut out = Vec::new();
            for row in top_row..n {
                let y = self.grid_y + self.icon_tops[row] - self.icon_tops[top_row];
                if y >= self.client_h {
                    break;
                }
                let start = row * columns;
                let end = (start + columns).min(self.len());
                for index in start..end {
                    if !self.item_offscreen(index) {
                        out.push(Body::Item { index });
                    }
                }
            }
            return out;
        }
        let range = grid::visible_range(self.top, self.client_h, self.cell_h, self.icon_columns.max(1), self.len());
        (range.start..range.end).filter(|index| !self.item_offscreen(*index)).map(|index| Body::Item { index }).collect()
    }

    fn icon_groups(&self) -> Vec<Body> {
        let Some(flow) = &self.flow else { return Vec::new() };
        let mut ranked = Vec::new();
        for band in 0..flow.bands.len() {
            let rect = self.group_rect(band);
            if intersects(rect, self.client_rect()) {
                ranked.push((rect.y, Body::Group { band }));
            }
        }
        for index in flow.items_in_y(self.scroll_y, self.scroll_y.saturating_add(self.client_h.max(0))) {
            if !self.item_offscreen(index) {
                ranked.push((self.item_rect(index).y, Body::Item { index }));
            }
        }
        ranked.sort_by_key(|(y, _)| *y);
        ranked.into_iter().map(|(_, body)| body).collect()
    }

    fn children(&self) -> Vec<Child> {
        let mut out = Vec::new();
        if self.table() {
            out.push(Child::Header);
        }
        for body in self.body() {
            out.push(match body {
                Body::Group { band } => Child::Group(band),
                Body::Item { index } => Child::Item(index),
            });
        }
        out
    }

    fn hit(&self, x: i32, y: i32) -> Option<Child> {
        if self.details && y < self.header_h {
            let content_x = x + self.scroll_x;
            let mut left = 0;
            for (index, col) in self.columns.iter().enumerate() {
                if content_x >= left && content_x < left + col.width {
                    return Some(Child::Cell(index));
                }
                left += col.width;
            }
            return Some(Child::Header);
        }
        if self.details {
            if let Some(flow) = &self.flow {
                return match flow.detail_hit(y, self.header_h, self.row_h, self.top) {
                    Place::Header(band) => Some(Child::Group(band)),
                    Place::Item(index) => Some(Child::Item(index)),
                    Place::Miss => None,
                };
            }
            if self.row_h <= 0 || y < self.header_h {
                return None;
            }
            let index = self.top.saturating_add(((y - self.header_h) / self.row_h) as usize);
            return (index < self.len()).then_some(Child::Item(index));
        }
        if let Some(flow) = &self.flow {
            return match flow.icon_hit(x, y, self.scroll_y) {
                Place::Header(band) => Some(Child::Group(band)),
                Place::Item(index) => Some(Child::Item(index)),
                Place::Miss => None,
            };
        }
        if self.icon_tops.len() >= 2 && self.cell_w > 0 {
            let columns = self.icon_columns.max(1);
            let x = x.saturating_sub(self.grid_x);
            if x < 0 || y < self.grid_y {
                return None;
            }
            let col = (x / self.cell_w) as usize;
            if col >= columns {
                return None;
            }
            let n = self.icon_tops.len() - 1;
            if n == 0 {
                return None;
            }
            let top_row = (self.top / columns).min(n - 1);
            let local = y - self.grid_y + self.icon_tops[top_row];
            let total = self.icon_tops[n];
            if local < self.icon_tops[top_row] || local >= total {
                return None;
            }
            let mut lo = top_row;
            let mut hi = n;
            while lo + 1 < hi {
                let mid = (lo + hi) / 2;
                if self.icon_tops[mid] <= local { lo = mid } else { hi = mid }
            }
            let index = lo * columns + col;
            return (index < self.len()).then_some(Child::Item(index));
        }
        let grid = Grid {
            columns: self.icon_columns.max(1),
            rows: 0,
            cell_w: self.cell_w.max(1),
            cell_h: self.cell_h.max(1),
            icon: 1,
            lines: 1,
            count: self.len(),
            origin_x: self.grid_x,
            origin_y: self.grid_y,
            content_w: self.cell_w.max(1),
        };
        grid::hit_cell(x, y, self.top, &grid).map(Child::Item)
    }

    fn find(&self, start: Option<usize>, property: UIA_PROPERTY_ID, value: &VARIANT) -> Option<usize> {
        let begin = start.map(|index| index.saturating_add(1)).unwrap_or(0);
        if property.0 == 0 {
            return (begin < self.len()).then_some(begin);
        }
        if property == UIA_NamePropertyId {
            let want = variant_text(value)?;
            return (begin..self.len()).find(|index| self.name(*index).eq_ignore_ascii_case(&want));
        }
        if property == UIA_AutomationIdPropertyId {
            let want = variant_text(value)?;
            return (begin..self.len()).find(|index| index.to_string() == want);
        }
        None
    }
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

fn intersects(a: Rect, b: Rect) -> bool {
    a.w > 0 && a.h > 0 && b.w > 0 && b.h > 0 && a.x < b.x.saturating_add(b.w) && b.x < a.x.saturating_add(a.w) && a.y < b.y.saturating_add(b.h) && b.y < a.y.saturating_add(a.h)
}

fn control_name(id: i32) -> &'static str {
    if id == UIA_ListControlTypeId.0 {
        "List"
    } else if id == UIA_ListItemControlTypeId.0 {
        "ListItem"
    } else if id == UIA_HeaderControlTypeId.0 {
        "Header"
    } else if id == UIA_HeaderItemControlTypeId.0 {
        "HeaderItem"
    } else if id == UIA_GroupControlTypeId.0 {
        "Group"
    } else {
        "Other"
    }
}

struct Hub {
    book: Mutex<Book>,
    hwnd: AtomicIsize,
    root: AtomicPtr<c_void>,
    rebuilds: AtomicU64,
    /// Recorded when a provider call has no window to post to. Tests read it.
    #[cfg_attr(not(test), allow(dead_code))]
    asks: Mutex<Vec<(usize, usize)>>,
}

impl Hub {
    fn new(hwnd: HWND) -> Self {
        Self {
            book: Mutex::new(empty_book()),
            hwnd: AtomicIsize::new(hwnd.0 as isize),
            root: AtomicPtr::new(std::ptr::null_mut()),
            rebuilds: AtomicU64::new(0),
            asks: Mutex::new(Vec::new()),
        }
    }

    fn with_book<R>(&self, f: impl FnOnce(&Book) -> R) -> R {
        let guard = self.book.lock().unwrap_or_else(|err| err.into_inner());
        f(&guard)
    }

    fn replace(&self, book: Book) {
        *self.book.lock().unwrap_or_else(|err| err.into_inner()) = book;
        self.rebuilds.fetch_add(1, Ordering::Relaxed);
    }

    fn set_root(&self, raw: *mut c_void) {
        self.root.store(raw, Ordering::Release);
    }

    fn clear_root(&self) {
        self.root.store(std::ptr::null_mut(), Ordering::Release);
    }

    fn post(&self, op: usize, index: usize) {
        let raw = self.hwnd.load(Ordering::Acquire);
        if raw == 0 {
            self.asks.lock().unwrap_or_else(|err| err.into_inner()).push((op, index));
            return;
        }
        let hwnd = HWND(raw as *mut c_void);
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_NATIVE_A11Y, WPARAM(op), LPARAM(index as isize));
        }
    }
}

fn empty_book() -> Book {
    Book {
        path: String::new(),
        details: false,
        row_h: 0,
        header_h: 0,
        client_w: 0,
        client_h: 0,
        origin_x: 0,
        origin_y: 0,
        scroll_x: 0,
        top: 0,
        scroll_y: 0,
        columns: Vec::new(),
        names: Names::Plain(Vec::new()),
        marks: Marks::Flags(Vec::new()),
        focus: None,
        window_focused: false,
        icon_columns: 1,
        cell_w: 0,
        cell_h: 0,
        grid_x: 0,
        grid_y: 0,
        icon_tops: Vec::new(),
        flow: None,
    }
}

struct Slot {
    hub: Arc<Hub>,
    /// Owning `IRawElementProviderSimple` bits. The interface is not `Send`, so the map keeps the pointer.
    root_bits: usize,
}

fn iface_from_bits(bits: usize) -> Option<IRawElementProviderSimple> {
    if bits == 0 {
        return None;
    }
    let owned = unsafe { IRawElementProviderSimple::from_raw(bits as *mut c_void) };
    let cloned = owned.clone();
    std::mem::forget(owned);
    Some(cloned)
}

fn slots() -> &'static Mutex<std::collections::HashMap<isize, Slot>> {
    static SLOTS: OnceLock<Mutex<std::collections::HashMap<isize, Slot>>> = OnceLock::new();
    SLOTS.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

pub(super) fn publish(hwnd: HWND, live: Live) {
    if hwnd.0.is_null() {
        return;
    }
    let key = hwnd.0 as isize;
    let mut map = slots().lock().unwrap_or_else(|err| err.into_inner());
    if !map.contains_key(&key) {
        let hub = Arc::new(Hub::new(hwnd));
        let root: IRawElementProviderSimple = Root { hub: hub.clone() }.into();
        let root_bits = root.as_raw() as usize;
        hub.set_root(root.as_raw());
        std::mem::forget(root);
        map.insert(key, Slot { hub, root_bits });
    }
    let slot = map.get(&key).unwrap();
    slot.hub.replace(Book::from_live(live));
}

pub(super) fn disconnect(hwnd: HWND) {
    let key = hwnd.0 as isize;
    let slot = slots().lock().unwrap_or_else(|err| err.into_inner()).remove(&key);
    if let Some(slot) = slot {
        slot.hub.clear_root();
        if slot.root_bits != 0 {
            let root = unsafe { IRawElementProviderSimple::from_raw(slot.root_bits as *mut c_void) };
            unsafe {
                let _ = UiaDisconnectProvider(&root);
            }
        }
    }
}

pub(super) fn return_object(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if lp.0 as i32 != UiaRootObjectId {
        return None;
    }
    let key = hwnd.0 as isize;
    let bits = slots().lock().unwrap_or_else(|err| err.into_inner()).get(&key).map(|slot| slot.root_bits).unwrap_or(0);
    let provider = iface_from_bits(bits)?;
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wp, lp, &provider) })
}

fn root_simple(hub: &Hub) -> windows::core::Result<IRawElementProviderSimple> {
    let raw = hub.root.load(Ordering::Acquire);
    if raw.is_null() {
        return none();
    }
    let owned = unsafe { IRawElementProviderSimple::from_raw(raw) };
    let cloned = owned.clone();
    std::mem::forget(owned);
    Ok(cloned)
}

fn fragment_of(hub: &Arc<Hub>, child: Child) -> IRawElementProviderFragment {
    match child {
        Child::Header => Head { hub: hub.clone() }.into(),
        Child::Cell(index) => HeadCell { hub: hub.clone(), index }.into(),
        Child::Group(band) => GroupEl { hub: hub.clone(), band }.into(),
        Child::Item(index) => ItemEl { hub: hub.clone(), index }.into(),
    }
}

fn item_simple(hub: &Arc<Hub>, index: usize) -> IRawElementProviderSimple {
    ItemEl { hub: hub.clone(), index }.into()
}

fn column_headers(hub: &Arc<Hub>) -> Vec<IRawElementProviderSimple> {
    let count = hub.with_book(|book| if book.table() { book.columns.len() } else { 0 });
    (0..count).map(|index| HeadCell { hub: hub.clone(), index }.into()).collect()
}

fn neighbor(children: &[Child], current: &Child, next: bool) -> Option<Child> {
    let pos = children.iter().position(|child| child == current)?;
    let index = if next { pos + 1 } else { pos.checked_sub(1)? };
    children.get(index).cloned()
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot, ISelectionProvider, IGridProvider, ITableProvider, IItemContainerProvider)]
struct Root {
    hub: Arc<Hub>,
}

impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
        let table = self.hub.with_book(|book| book.table());
        if pattern == UIA_SelectionPatternId {
            let iface: ISelectionProvider = self.to_object().into_interface();
            return Ok(iface.into());
        }
        if pattern == UIA_ItemContainerPatternId {
            let iface: IItemContainerProvider = self.to_object().into_interface();
            return Ok(iface.into());
        }
        if table && pattern == UIA_GridPatternId {
            let iface: IGridProvider = self.to_object().into_interface();
            return Ok(iface.into());
        }
        if table && pattern == UIA_TablePatternId {
            let iface: ITableProvider = self.to_object().into_interface();
            return Ok(iface.into());
        }
        none()
    }

    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
        let (name, focused, table) = self.hub.with_book(|book| (book.label(), book.window_focused, book.table()));
        Ok(shared_value(id, UIA_ListControlTypeId.0, &name, "list", true, focused, false).unwrap_or_else(|| {
            if id == UIA_ClassNamePropertyId {
                var_str("MaguroNativeList")
            } else if id == UIA_FrameworkIdPropertyId {
                var_str("Win32")
            } else if id == UIA_IsSelectionPatternAvailablePropertyId || id == UIA_IsItemContainerPatternAvailablePropertyId {
                var_bool(true)
            } else if id == UIA_IsGridPatternAvailablePropertyId || id == UIA_IsTablePatternAvailablePropertyId {
                var_bool(table)
            } else {
                var_empty()
            }
        }))
    }

    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        let raw = self.hub.hwnd.load(Ordering::Acquire);
        if raw == 0 {
            return none();
        }
        unsafe { UiaHostProviderFromHwnd(HWND(raw as *mut c_void)) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> windows::core::Result<IRawElementProviderFragment> {
        if direction != NavigateDirection_FirstChild && direction != NavigateDirection_LastChild {
            return none();
        }
        let child = self.hub.with_book(|book| {
            let children = book.children();
            if direction == NavigateDirection_FirstChild { children.first().cloned() } else { children.last().cloned() }
        });
        match child {
            Some(child) => Ok(fragment_of(&self.hub, child)),
            None => none(),
        }
    }

    fn GetRuntimeId(&self) -> windows::core::Result<*mut SAFEARRAY> {
        none()
    }

    fn BoundingRectangle(&self) -> windows::core::Result<UiaRect> {
        Ok(uia_rect(self.hub.with_book(|book| book.client_rect())))
    }

    fn GetEmbeddedFragmentRoots(&self) -> windows::core::Result<*mut SAFEARRAY> {
        none()
    }

    fn SetFocus(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> windows::core::Result<IRawElementProviderFragmentRoot> {
        let simple = root_simple(&self.hub)?;
        simple.cast()
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> windows::core::Result<IRawElementProviderFragment> {
        let child = self.hub.with_book(|book| {
            let local_x = x as i32 - book.origin_x;
            let local_y = y as i32 - book.origin_y;
            book.hit(local_x, local_y)
        });
        match child {
            Some(child) => Ok(fragment_of(&self.hub, child)),
            None => none(),
        }
    }

    fn GetFocus(&self) -> windows::core::Result<IRawElementProviderFragment> {
        let index = self.hub.with_book(|book| book.focus.filter(|index| *index < book.len()));
        match index {
            Some(index) => Ok(ItemEl { hub: self.hub.clone(), index }.into()),
            None => none(),
        }
    }
}

impl ISelectionProvider_Impl for Root_Impl {
    fn GetSelection(&self) -> windows::core::Result<*mut SAFEARRAY> {
        let indexes = self.hub.with_book(|book| book.selected_indexes());
        let items: Vec<_> = indexes.into_iter().map(|index| item_simple(&self.hub, index)).collect();
        unknown_array(items)
    }

    fn CanSelectMultiple(&self) -> windows::core::Result<BOOL> {
        Ok(true.into())
    }

    fn IsSelectionRequired(&self) -> windows::core::Result<BOOL> {
        Ok(false.into())
    }
}

impl IGridProvider_Impl for Root_Impl {
    fn GetItem(&self, row: i32, column: i32) -> windows::core::Result<IRawElementProviderSimple> {
        if row < 0 || column < 0 {
            return Err(E_INVALIDARG.into());
        }
        let (rows, cols, table) = self.hub.with_book(|book| (book.len(), book.columns.len(), book.table()));
        if !table || column as usize >= cols || row as usize >= rows {
            return Err(E_INVALIDARG.into());
        }
        Ok(item_simple(&self.hub, row as usize))
    }

    fn RowCount(&self) -> windows::core::Result<i32> {
        Ok(self.hub.with_book(|book| book.len() as i32))
    }

    fn ColumnCount(&self) -> windows::core::Result<i32> {
        Ok(self.hub.with_book(|book| if book.table() { book.columns.len() as i32 } else { 0 }))
    }
}

impl ITableProvider_Impl for Root_Impl {
    fn GetRowHeaders(&self) -> windows::core::Result<*mut SAFEARRAY> {
        unknown_array(Vec::new())
    }

    fn GetColumnHeaders(&self) -> windows::core::Result<*mut SAFEARRAY> {
        unknown_array(column_headers(&self.hub))
    }

    fn RowOrColumnMajor(&self) -> windows::core::Result<RowOrColumnMajor> {
        Ok(RowOrColumnMajor_RowMajor)
    }
}

impl IItemContainerProvider_Impl for Root_Impl {
    fn FindItemByProperty(&self, start: windows::core::Ref<IRawElementProviderSimple>, property: UIA_PROPERTY_ID, value: &VARIANT) -> windows::core::Result<IRawElementProviderSimple> {
        let after = start.as_ref().and_then(|el| el.cast_object::<ItemEl>().ok()).map(|item| item.index);
        let found = self.hub.with_book(|book| book.find(after, property, value));
        match found {
            Some(index) => Ok(item_simple(&self.hub, index)),
            None => none(),
        }
    }
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment)]
struct Head {
    hub: Arc<Hub>,
}

impl IRawElementProviderSimple_Impl for Head_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, _pattern: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
        none()
    }

    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
        Ok(shared_value(id, UIA_HeaderControlTypeId.0, "", "columns", false, false, false).unwrap_or_else(var_empty))
    }

    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        none()
    }
}

impl IRawElementProviderFragment_Impl for Head_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> windows::core::Result<IRawElementProviderFragment> {
        if direction == NavigateDirection_Parent {
            let simple = root_simple(&self.hub)?;
            return simple.cast();
        }
        if direction == NavigateDirection_NextSibling || direction == NavigateDirection_PreviousSibling {
            return navigate_body(&self.hub, direction, &Child::Header);
        }
        let count = self.hub.with_book(|book| book.columns.len());
        if count == 0 {
            return none();
        }
        let index = if direction == NavigateDirection_FirstChild {
            Some(0)
        } else if direction == NavigateDirection_LastChild {
            Some(count - 1)
        } else {
            None
        };
        match index {
            Some(index) => Ok(HeadCell { hub: self.hub.clone(), index }.into()),
            None => none(),
        }
    }

    fn GetRuntimeId(&self) -> windows::core::Result<*mut SAFEARRAY> {
        int_array(&[UiaAppendRuntimeId as i32, KIND_HEADER, 0])
    }

    fn BoundingRectangle(&self) -> windows::core::Result<UiaRect> {
        Ok(uia_rect(self.hub.with_book(|book| Rect { x: book.origin_x, y: book.origin_y, w: book.client_w.max(0), h: book.header_h.max(0) })))
    }

    fn GetEmbeddedFragmentRoots(&self) -> windows::core::Result<*mut SAFEARRAY> {
        none()
    }

    fn SetFocus(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> windows::core::Result<IRawElementProviderFragmentRoot> {
        let simple = root_simple(&self.hub)?;
        simple.cast()
    }
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment)]
struct HeadCell {
    hub: Arc<Hub>,
    index: usize,
}

impl IRawElementProviderSimple_Impl for HeadCell_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, _pattern: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
        none()
    }

    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
        let (name, off) = self.hub.with_book(|book| {
            let name = book.columns.get(self.index).map(|col| col.name.clone()).unwrap_or_default();
            let off = !intersects(book.cell_rect(self.index), Rect { x: book.origin_x, y: book.origin_y, w: book.client_w.max(0), h: book.header_h.max(0) });
            (name, off)
        });
        let auto_id = format!("col-{}", self.index);
        Ok(shared_value(id, UIA_HeaderItemControlTypeId.0, &name, &auto_id, false, false, off).unwrap_or_else(var_empty))
    }

    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        none()
    }
}

impl IRawElementProviderFragment_Impl for HeadCell_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> windows::core::Result<IRawElementProviderFragment> {
        if direction == NavigateDirection_Parent {
            return Ok(Head { hub: self.hub.clone() }.into());
        }
        let count = self.hub.with_book(|book| book.columns.len());
        let index = if direction == NavigateDirection_NextSibling {
            self.index + 1
        } else if direction == NavigateDirection_PreviousSibling {
            self.index.wrapping_sub(1)
        } else {
            return none();
        };
        if index >= count || (direction == NavigateDirection_PreviousSibling && self.index == 0) {
            return none();
        }
        Ok(HeadCell { hub: self.hub.clone(), index }.into())
    }

    fn GetRuntimeId(&self) -> windows::core::Result<*mut SAFEARRAY> {
        int_array(&[UiaAppendRuntimeId as i32, KIND_CELL, self.index as i32])
    }

    fn BoundingRectangle(&self) -> windows::core::Result<UiaRect> {
        Ok(uia_rect(self.hub.with_book(|book| book.cell_rect(self.index))))
    }

    fn GetEmbeddedFragmentRoots(&self) -> windows::core::Result<*mut SAFEARRAY> {
        none()
    }

    fn SetFocus(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> windows::core::Result<IRawElementProviderFragmentRoot> {
        let simple = root_simple(&self.hub)?;
        simple.cast()
    }
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment)]
struct GroupEl {
    hub: Arc<Hub>,
    band: usize,
}

impl IRawElementProviderSimple_Impl for GroupEl_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, _pattern: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
        none()
    }

    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
        let (name, off) = self.hub.with_book(|book| (book.group_name(self.band), !intersects(book.group_rect(self.band), book.body_rect())));
        let auto_id = format!("group-{}", self.band);
        Ok(shared_value(id, UIA_GroupControlTypeId.0, &name, &auto_id, false, false, off).unwrap_or_else(var_empty))
    }

    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        none()
    }
}

impl IRawElementProviderFragment_Impl for GroupEl_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> windows::core::Result<IRawElementProviderFragment> {
        navigate_body(&self.hub, direction, &Child::Group(self.band))
    }

    fn GetRuntimeId(&self) -> windows::core::Result<*mut SAFEARRAY> {
        int_array(&[UiaAppendRuntimeId as i32, KIND_GROUP, self.band as i32])
    }

    fn BoundingRectangle(&self) -> windows::core::Result<UiaRect> {
        Ok(uia_rect(self.hub.with_book(|book| book.group_rect(self.band))))
    }

    fn GetEmbeddedFragmentRoots(&self) -> windows::core::Result<*mut SAFEARRAY> {
        none()
    }

    fn SetFocus(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> windows::core::Result<IRawElementProviderFragmentRoot> {
        let simple = root_simple(&self.hub)?;
        simple.cast()
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    ISelectionItemProvider,
    IGridItemProvider,
    ITableItemProvider,
    IInvokeProvider,
    IVirtualizedItemProvider
)]
struct ItemEl {
    hub: Arc<Hub>,
    index: usize,
}

impl IRawElementProviderSimple_Impl for ItemEl_Impl {
    fn ProviderOptions(&self) -> windows::core::Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> windows::core::Result<IUnknown> {
        let (table, off) = self.hub.with_book(|book| (book.table(), book.item_offscreen(self.index)));
        if pattern == UIA_SelectionItemPatternId {
            let iface: ISelectionItemProvider = self.to_object().into_interface();
            return Ok(iface.into());
        }
        if pattern == UIA_InvokePatternId {
            let iface: IInvokeProvider = self.to_object().into_interface();
            return Ok(iface.into());
        }
        if off && pattern == UIA_VirtualizedItemPatternId {
            let iface: IVirtualizedItemProvider = self.to_object().into_interface();
            return Ok(iface.into());
        }
        if table && pattern == UIA_GridItemPatternId {
            let iface: IGridItemProvider = self.to_object().into_interface();
            return Ok(iface.into());
        }
        if table && pattern == UIA_TableItemPatternId {
            let iface: ITableItemProvider = self.to_object().into_interface();
            return Ok(iface.into());
        }
        none()
    }

    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> windows::core::Result<VARIANT> {
        let (name, selected, focused, off, table) = self.hub.with_book(|book| {
            let focused = book.focus == Some(self.index) && book.window_focused;
            (book.name(self.index), book.selected(self.index), focused, book.item_offscreen(self.index), book.table())
        });
        let auto_id = self.index.to_string();
        if let Some(value) = shared_value(id, UIA_ListItemControlTypeId.0, &name, &auto_id, true, focused, off) {
            return Ok(value);
        }
        if id == UIA_IsSelectionItemPatternAvailablePropertyId || id == UIA_IsInvokePatternAvailablePropertyId {
            return Ok(var_bool(true));
        }
        if id == UIA_IsGridItemPatternAvailablePropertyId || id == UIA_IsTableItemPatternAvailablePropertyId {
            return Ok(var_bool(table));
        }
        if id == UIA_IsVirtualizedItemPatternAvailablePropertyId {
            return Ok(var_bool(off));
        }
        if id == UIA_SelectionItemIsSelectedPropertyId {
            return Ok(var_bool(selected));
        }
        Ok(var_empty())
    }

    fn HostRawElementProvider(&self) -> windows::core::Result<IRawElementProviderSimple> {
        none()
    }
}

impl IRawElementProviderFragment_Impl for ItemEl_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> windows::core::Result<IRawElementProviderFragment> {
        navigate_body(&self.hub, direction, &Child::Item(self.index))
    }

    fn GetRuntimeId(&self) -> windows::core::Result<*mut SAFEARRAY> {
        int_array(&[UiaAppendRuntimeId as i32, KIND_ITEM, self.index as i32])
    }

    fn BoundingRectangle(&self) -> windows::core::Result<UiaRect> {
        Ok(uia_rect(self.hub.with_book(|book| book.item_rect(self.index))))
    }

    fn GetEmbeddedFragmentRoots(&self) -> windows::core::Result<*mut SAFEARRAY> {
        none()
    }

    fn SetFocus(&self) -> windows::core::Result<()> {
        self.hub.post(OP_REVEAL, self.index);
        Ok(())
    }

    fn FragmentRoot(&self) -> windows::core::Result<IRawElementProviderFragmentRoot> {
        let simple = root_simple(&self.hub)?;
        simple.cast()
    }
}

impl ISelectionItemProvider_Impl for ItemEl_Impl {
    fn Select(&self) -> windows::core::Result<()> {
        self.hub.post(OP_SELECT, self.index);
        Ok(())
    }

    fn AddToSelection(&self) -> windows::core::Result<()> {
        self.hub.post(OP_ADD, self.index);
        Ok(())
    }

    fn RemoveFromSelection(&self) -> windows::core::Result<()> {
        self.hub.post(OP_REMOVE, self.index);
        Ok(())
    }

    fn IsSelected(&self) -> windows::core::Result<BOOL> {
        Ok(self.hub.with_book(|book| book.selected(self.index)).into())
    }

    fn SelectionContainer(&self) -> windows::core::Result<IRawElementProviderSimple> {
        root_simple(&self.hub)
    }
}

impl IGridItemProvider_Impl for ItemEl_Impl {
    fn Row(&self) -> windows::core::Result<i32> {
        Ok(self.index as i32)
    }

    fn Column(&self) -> windows::core::Result<i32> {
        Ok(0)
    }

    fn RowSpan(&self) -> windows::core::Result<i32> {
        Ok(1)
    }

    fn ColumnSpan(&self) -> windows::core::Result<i32> {
        Ok(self.hub.with_book(|book| book.columns.len().max(1) as i32))
    }

    fn ContainingGrid(&self) -> windows::core::Result<IRawElementProviderSimple> {
        root_simple(&self.hub)
    }
}

impl ITableItemProvider_Impl for ItemEl_Impl {
    fn GetRowHeaderItems(&self) -> windows::core::Result<*mut SAFEARRAY> {
        unknown_array(Vec::new())
    }

    fn GetColumnHeaderItems(&self) -> windows::core::Result<*mut SAFEARRAY> {
        unknown_array(column_headers(&self.hub))
    }
}

impl IInvokeProvider_Impl for ItemEl_Impl {
    fn Invoke(&self) -> windows::core::Result<()> {
        self.hub.post(OP_INVOKE, self.index);
        Ok(())
    }
}

impl IVirtualizedItemProvider_Impl for ItemEl_Impl {
    fn Realize(&self) -> windows::core::Result<()> {
        self.hub.post(OP_REVEAL, self.index);
        Ok(())
    }
}

fn navigate_body(hub: &Arc<Hub>, direction: NavigateDirection, current: &Child) -> windows::core::Result<IRawElementProviderFragment> {
    if direction == NavigateDirection_Parent {
        let simple = root_simple(hub)?;
        return simple.cast();
    }
    if direction != NavigateDirection_NextSibling && direction != NavigateDirection_PreviousSibling {
        return none();
    }
    let child = hub.with_book(|book| neighbor(&book.children(), current, direction == NavigateDirection_NextSibling));
    match child {
        Some(child) => Ok(fragment_of(hub, child)),
        None => none(),
    }
}

fn shared_value(id: UIA_PROPERTY_ID, control: i32, name: &str, auto_id: &str, focusable: bool, focused: bool, offscreen: bool) -> Option<VARIANT> {
    Some(if id == UIA_NamePropertyId {
        var_str(name)
    } else if id == UIA_ControlTypePropertyId {
        var_i4(control)
    } else if id == UIA_AutomationIdPropertyId {
        var_str(auto_id)
    } else if id == UIA_IsControlElementPropertyId || id == UIA_IsContentElementPropertyId || id == UIA_IsEnabledPropertyId {
        var_bool(true)
    } else if id == UIA_IsKeyboardFocusablePropertyId {
        var_bool(focusable)
    } else if id == UIA_HasKeyboardFocusPropertyId {
        var_bool(focused)
    } else if id == UIA_IsOffscreenPropertyId {
        var_bool(offscreen)
    } else {
        return None;
    })
}

fn uia_rect(rect: Rect) -> UiaRect {
    UiaRect { left: rect.x as f64, top: rect.y as f64, width: rect.w.max(0) as f64, height: rect.h.max(0) as f64 }
}

fn var_empty() -> VARIANT {
    VARIANT::default()
}

fn var_i4(value: i32) -> VARIANT {
    VARIANT::from(value)
}

fn var_bool(value: bool) -> VARIANT {
    VARIANT::from(value)
}

fn var_str(value: &str) -> VARIANT {
    VARIANT::from(value)
}

fn variant_text(value: &VARIANT) -> Option<String> {
    unsafe {
        let inner = &value.Anonymous.Anonymous;
        if inner.vt == VT_BSTR {
            return Some(String::from_utf16_lossy(&inner.Anonymous.bstrVal));
        }
        if inner.vt == VT_I4 {
            return Some(inner.Anonymous.lVal.to_string());
        }
    }
    None
}

fn int_array(values: &[i32]) -> windows::core::Result<*mut SAFEARRAY> {
    unsafe {
        let array = SafeArrayCreateVector(VT_I4, 0, values.len() as u32);
        if array.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        for (index, value) in values.iter().enumerate() {
            let at = index as i32;
            if SafeArrayPutElement(array, &at, value as *const i32 as *const c_void).is_err() {
                let _ = SafeArrayDestroy(array);
                return Err(E_OUTOFMEMORY.into());
            }
        }
        Ok(array)
    }
}

fn unknown_array(items: Vec<IRawElementProviderSimple>) -> windows::core::Result<*mut SAFEARRAY> {
    unsafe {
        let array = SafeArrayCreateVector(VT_UNKNOWN, 0, items.len() as u32);
        if array.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        for (index, item) in items.into_iter().enumerate() {
            let unknown: IUnknown = match item.cast() {
                Ok(unknown) => unknown,
                Err(_) => continue,
            };
            let at = index as i32;
            let raw = unknown.as_raw();
            if SafeArrayPutElement(array, &at, raw).is_err() {
                let _ = SafeArrayDestroy(array);
                return Err(E_OUTOFMEMORY.into());
            }
        }
        Ok(array)
    }
}

fn tree(book: &Book) -> NodeInfo {
    let mut children = Vec::new();
    if book.table() {
        let mut cells = Vec::new();
        for (index, col) in book.columns.iter().enumerate() {
            let rect = book.cell_rect(index);
            let band = Rect { x: book.origin_x, y: book.origin_y, w: book.client_w.max(0), h: book.header_h.max(0) };
            cells.push(NodeInfo {
                control: control_name(UIA_HeaderItemControlTypeId.0),
                name: col.name.clone(),
                selected: false,
                focused: false,
                offscreen: !intersects(rect, band),
                x: rect.x,
                y: rect.y,
                w: rect.w,
                h: rect.h,
                index: Some(index),
                children: Vec::new(),
            });
        }
        let head = Rect { x: book.origin_x, y: book.origin_y, w: book.client_w.max(0), h: book.header_h.max(0) };
        children.push(NodeInfo {
            control: control_name(UIA_HeaderControlTypeId.0),
            name: String::new(),
            selected: false,
            focused: false,
            offscreen: false,
            x: head.x,
            y: head.y,
            w: head.w,
            h: head.h,
            index: None,
            children: cells,
        });
    }
    for body in book.body() {
        match body {
            Body::Group { band } => {
                let rect = book.group_rect(band);
                children.push(NodeInfo {
                    control: control_name(UIA_GroupControlTypeId.0),
                    name: book.group_name(band),
                    selected: false,
                    focused: false,
                    offscreen: !intersects(rect, book.body_rect()),
                    x: rect.x,
                    y: rect.y,
                    w: rect.w,
                    h: rect.h,
                    index: Some(band),
                    children: Vec::new(),
                });
            }
            Body::Item { index } => children.push(item_info(book, index)),
        }
    }
    let rect = book.client_rect();
    NodeInfo {
        control: control_name(UIA_ListControlTypeId.0),
        name: book.label(),
        selected: false,
        focused: book.window_focused,
        offscreen: false,
        x: rect.x,
        y: rect.y,
        w: rect.w,
        h: rect.h,
        index: None,
        children,
    }
}

fn item_info(book: &Book, index: usize) -> NodeInfo {
    let rect = book.item_rect(index);
    NodeInfo {
        control: control_name(UIA_ListItemControlTypeId.0),
        name: book.name(index),
        selected: book.selected(index),
        focused: book.focus == Some(index),
        offscreen: book.item_offscreen(index),
        x: rect.x,
        y: rect.y,
        w: rect.w,
        h: rect.h,
        index: Some(index),
        children: Vec::new(),
    }
}

fn node_json(node: &NodeInfo) -> Value {
    json!({
        "control": node.control,
        "name": node.name,
        "selected": node.selected,
        "focused": node.focused,
        "offscreen": node.offscreen,
        "x": node.x,
        "y": node.y,
        "w": node.w,
        "h": node.h,
        "index": node.index,
        "children": node.children.iter().map(node_json).collect::<Vec<_>>(),
    })
}

pub(super) fn dump(hwnd: HWND) -> Value {
    let key = hwnd.0 as isize;
    let map = slots().lock().unwrap_or_else(|err| err.into_inner());
    let Some(slot) = map.get(&key) else {
        return json!({"attached": false});
    };
    let body = slot.hub.with_book(|book| {
        let node = tree(book);
        let selected = book.selected_indexes().into_iter().map(|index| book.name(index)).collect::<Vec<_>>();
        let focus = book.focus.filter(|index| *index < book.len()).map(|index| book.name(index));
        json!({
            "attached": true,
            "path": book.path,
            "name": book.label(),
            "details": book.details,
            "control": node.control,
            "patterns": patterns(book),
            "columns": book.columns.iter().map(|col| json!({"name": col.name, "width": col.width})).collect::<Vec<_>>(),
            "row_count": book.len(),
            "column_count": if book.table() { book.columns.len() } else { 0 },
            "row_h": book.row_h,
            "header_h": book.header_h,
            "selected": selected,
            "focus": focus,
            "tree": node_json(&node),
        })
    });
    let mut body = body;
    if let Some(map) = body.as_object_mut() {
        map.insert("rebuilds".into(), json!(slot.hub.rebuilds.load(Ordering::Relaxed)));
    }
    body
}

fn patterns(book: &Book) -> Vec<&'static str> {
    let mut out = vec!["Selection", "ItemContainer"];
    if book.table() {
        out.push("Grid");
        out.push("Table");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::ffi::c_void;
    use windows::core::{IUnknown, Interface};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Ole::{SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound};
    use windows::Win32::System::Variant::VariantClear;
    use windows::Win32::UI::Accessibility::{
        IGridProvider, IInvokeProvider, IItemContainerProvider, IRawElementProviderFragment, IRawElementProviderSimple, ISelectionItemProvider, ISelectionProvider, ITableProvider,
        NavigateDirection_FirstChild, NavigateDirection_NextSibling, UIA_ControlTypePropertyId, UIA_HeaderControlTypeId, UIA_IsOffscreenPropertyId, UIA_IsSelectionPatternAvailablePropertyId,
        UIA_IsTablePatternAvailablePropertyId, UIA_IsVirtualizedItemPatternAvailablePropertyId, UIA_ListItemControlTypeId, UIA_NamePropertyId,
    };

    fn col(name: &str, width: i32) -> Col {
        Col { name: name.to_string(), width }
    }

    fn flags(len: usize, selected: &[usize]) -> Vec<bool> {
        let mut out = vec![false; len];
        for index in selected {
            if *index < len {
                out[*index] = true;
            }
        }
        out
    }

    #[test]
    fn a_uia_item_name_is_the_display_name() {
        let mut listing = Listing::new();
        listing.push_synthetic("link.lnk", 1, 1, false);
        listing.push_synthetic("a.txt", 1, 1, false);
        let listing = Arc::new(listing);
        let display = Arc::new(super::super::display::build(std::path::Path::new(""), &listing, true));
        let mut book = details_book();
        book.names = Names::Live(Arc::clone(&listing), display, vec![0, 1]);
        assert_eq!(book.name(0), "link");
        assert_eq!(book.name(1), "a.txt");
        assert_eq!(listing.name(0).as_deref(), Some("link.lnk"));
    }

    fn details_book() -> Book {
        Book {
            path: r"C:\sample".into(),
            details: true,
            row_h: 21,
            header_h: 28,
            client_w: 800,
            client_h: 28 + 21 * 3,
            origin_x: 10,
            origin_y: 20,
            scroll_x: 0,
            top: 0,
            scroll_y: 0,
            columns: vec![col("Name", 280), col("Date modified", 160), col("Type", 140), col("Size", 90)],
            names: Names::Plain(vec!["a.txt".into(), "b.txt".into(), "folder".into(), "c.txt".into(), "d.txt".into()]),
            marks: Marks::Flags(flags(5, &[1, 3])),
            focus: Some(1),
            window_focused: true,
            icon_columns: 1,
            cell_w: 800,
            cell_h: 21,
            grid_x: 0,
            grid_y: 0,
            icon_tops: Vec::new(),
            flow: None,
        }
    }

    fn root_of(book: Book) -> (Arc<Hub>, IRawElementProviderSimple) {
        let hub = Arc::new(Hub::new(HWND(std::ptr::null_mut())));
        hub.replace(book);
        let root: IRawElementProviderSimple = Root { hub: hub.clone() }.into();
        hub.set_root(root.as_raw());
        (hub, root)
    }

    fn prop_i4(el: &IRawElementProviderSimple, id: UIA_PROPERTY_ID) -> i32 {
        let mut value = unsafe { el.GetPropertyValue(id) }.unwrap();
        let number = unsafe { value.Anonymous.Anonymous.Anonymous.lVal };
        unsafe { let _ = VariantClear(&mut value); }
        number
    }

    fn prop_str(el: &IRawElementProviderSimple, id: UIA_PROPERTY_ID) -> String {
        let mut value = unsafe { el.GetPropertyValue(id) }.unwrap();
        let text = unsafe { String::from_utf16_lossy(&value.Anonymous.Anonymous.Anonymous.bstrVal) };
        unsafe { let _ = VariantClear(&mut value); }
        text
    }

    fn prop_bool(el: &IRawElementProviderSimple, id: UIA_PROPERTY_ID) -> bool {
        let mut value = unsafe { el.GetPropertyValue(id) }.unwrap();
        let on = unsafe { value.Anonymous.Anonymous.Anonymous.boolVal.0 != 0 };
        unsafe { let _ = VariantClear(&mut value); }
        on
    }

    fn array_names(array: *mut SAFEARRAY) -> Vec<String> {
        if array.is_null() {
            return Vec::new();
        }
        let lo = unsafe { SafeArrayGetLBound(array, 1) }.unwrap_or(0);
        let hi = unsafe { SafeArrayGetUBound(array, 1) }.unwrap_or(-1);
        if hi < lo {
            return Vec::new();
        }
        let mut out = Vec::new();
        for index in lo..=hi {
            let mut raw: *mut c_void = std::ptr::null_mut();
            if unsafe { SafeArrayGetElement(array, &index, &mut raw as *mut *mut c_void as *mut c_void) }.is_err() || raw.is_null() {
                continue;
            }
            let unknown = unsafe { IUnknown::from_raw(raw) };
            let Ok(el) = unknown.cast::<IRawElementProviderSimple>() else { continue };
            out.push(prop_str(&el, UIA_NamePropertyId));
        }
        out
    }

    #[test]
    fn a_quiet_list_does_not_rebuild_when_nobody_is_listening() {
        assert!(!publish_allowed(false, false));
        assert!(publish_allowed(true, false));
        assert!(publish_allowed(false, true));
    }

    #[test]
    fn details_exposes_list_items_selection_and_column_headers() {
        let book = details_book();
        let node = tree(&book);
        assert_eq!(node.control, "List");
        assert_eq!(node.name, "sample");
        assert_eq!(node.children[0].control, "Header");
        let headers: Vec<_> = node.children[0].children.iter().map(|cell| (cell.control, cell.name.as_str(), cell.w, cell.h, cell.x)).collect();
        assert_eq!(
            headers,
            vec![
                ("HeaderItem", "Name", 280, 28, 10),
                ("HeaderItem", "Date modified", 160, 28, 290),
                ("HeaderItem", "Type", 140, 28, 450),
                ("HeaderItem", "Size", 90, 28, 590),
            ]
        );
        let items: Vec<_> = node.children.iter().skip(1).map(|item| (item.control, item.name.as_str(), item.selected, item.focused, item.y, item.h)).collect();
        assert_eq!(
            items,
            vec![
                ("ListItem", "a.txt", false, false, 48, 21),
                ("ListItem", "b.txt", true, true, 69, 21),
                ("ListItem", "folder", false, false, 90, 21),
            ]
        );
        assert_eq!(book.selected_indexes().into_iter().map(|index| book.name(index)).collect::<Vec<_>>(), vec!["b.txt".to_string(), "c.txt".to_string()]);
        assert!(book.item_offscreen(4));
        assert!(!book.item_offscreen(0));
    }

    #[test]
    fn column_order_follows_the_shown_columns() {
        let mut book = details_book();
        book.columns = vec![col("Size", 90), col("Name", 280), col("Type", 140), col("Date modified", 160)];
        let names: Vec<_> = tree(&book).children[0].children.iter().map(|cell| cell.name.clone()).collect();
        assert_eq!(names, vec!["Size", "Name", "Type", "Date modified"]);
        assert_eq!(tree(&book).children[0].children[1].x, 10 + 90);
    }

    #[test]
    fn scrolled_off_rows_stay_out_of_the_tree_and_can_be_found_by_name() {
        let mut book = details_book();
        book.top = 3;
        let node = tree(&book);
        let names: Vec<_> = node.children.iter().filter(|child| child.control == "ListItem").map(|child| child.name.clone()).collect();
        assert_eq!(names, vec!["c.txt", "d.txt"]);
        assert!(book.item_offscreen(0));
        assert_eq!(book.find(None, UIA_NamePropertyId, &var_str("a.txt")), Some(0));
        assert_eq!(book.find(Some(0), UIA_NamePropertyId, &var_str("c.txt")), Some(3));
        let rect = book.item_rect(0);
        assert_eq!(rect.h, 21);
        assert!(rect.y < book.origin_y + book.header_h);
    }

    #[test]
    fn group_headers_are_in_the_tree_and_are_not_extra_rows() {
        let mut book = details_book();
        book.names = Names::Plain(vec!["a".into(), "b".into(), "c".into()]);
        book.marks = Marks::Flags(flags(3, &[0]));
        book.focus = Some(0);
        book.client_h = 28 + 32 + 21 + 21 + 32 + 21;
        let bands = vec![
            super::super::group::Band { id: "a".into(), name: "A".into(), count: 2, item_start: 0, item_len: 2, collapsed: false, rank: 0 },
            super::super::group::Band { id: "b".into(), name: "B".into(), count: 1, item_start: 2, item_len: 1, collapsed: false, rank: 1 },
        ];
        let spec = super::super::group::GroupSpec { key: super::super::group::GroupKey::Name, dir: super::super::group::GroupDir::Asc };
        book.flow = Some(super::super::group::layout(spec, bands, &HashSet::new(), 1, 100, 21, 28));
        assert_eq!(book.len(), 3);
        let labels: Vec<_> = tree(&book).children.iter().map(|child| format!("{}:{}", child.control, child.name)).collect();
        assert_eq!(labels, vec!["Header:", "Group:A (2)", "ListItem:a", "ListItem:b", "Group:B (1)", "ListItem:c"]);
        let node = tree(&book);
        assert_eq!((node.children[1].y, node.children[1].h), (20 + 28, 32), "group header is 32px");
        assert_eq!((node.children[2].y, node.children[2].h), (20 + 28 + 32, 21), "first item starts under the header");
    }

    #[test]
    fn icon_view_is_a_list_without_a_table() {
        let mut book = details_book();
        book.details = false;
        book.columns.clear();
        book.header_h = 0;
        book.row_h = 80;
        book.icon_columns = 4;
        book.cell_w = 100;
        book.cell_h = 80;
        book.client_h = 160;
        book.client_w = 400;
        let node = tree(&book);
        assert_eq!(node.control, "List");
        assert!(node.children.iter().all(|child| child.control == "ListItem"));
        assert!(!node.children.is_empty());
        assert!(!book.table());
        assert_eq!(patterns(&book), vec!["Selection", "ItemContainer"]);
    }

    #[test]
    fn the_provider_reports_control_type_name_selection_and_headers() {
        let (hub, root) = root_of(details_book());
        assert_eq!(prop_i4(&root, UIA_ControlTypePropertyId), UIA_ListControlTypeId.0);
        assert_eq!(prop_str(&root, UIA_NamePropertyId), "sample");
        assert!(prop_bool(&root, UIA_IsSelectionPatternAvailablePropertyId));
        assert!(prop_bool(&root, UIA_IsTablePatternAvailablePropertyId));
        let selection: ISelectionProvider = root.cast().unwrap();
        let selected = unsafe { selection.GetSelection() }.unwrap();
        assert_eq!(array_names(selected), vec!["b.txt".to_string(), "c.txt".to_string()]);
        unsafe { let _ = SafeArrayDestroy(selected); }
        let table: ITableProvider = root.cast().unwrap();
        let headers = unsafe { table.GetColumnHeaders() }.unwrap();
        assert_eq!(array_names(headers), vec!["Name".to_string(), "Date modified".to_string(), "Type".to_string(), "Size".to_string()]);
        unsafe { let _ = SafeArrayDestroy(headers); }
        let grid: IGridProvider = root.cast().unwrap();
        assert_eq!(unsafe { grid.RowCount() }.unwrap(), 5);
        assert_eq!(unsafe { grid.ColumnCount() }.unwrap(), 4);
        let list: IRawElementProviderFragment = root.cast().unwrap();
        let first = unsafe { list.Navigate(NavigateDirection_FirstChild) }.unwrap();
        let simple: IRawElementProviderSimple = first.cast().unwrap();
        assert_eq!(prop_i4(&simple, UIA_ControlTypePropertyId), UIA_HeaderControlTypeId.0);
        assert!(unsafe { list.Navigate(NavigateDirection_NextSibling) }.is_err());
        let header_next = unsafe { first.Navigate(NavigateDirection_NextSibling) }.unwrap();
        let row: IRawElementProviderSimple = header_next.cast().unwrap();
        assert_eq!(prop_str(&row, UIA_NamePropertyId), "a.txt");
        assert_eq!(prop_i4(&row, UIA_ControlTypePropertyId), UIA_ListItemControlTypeId.0);
        let second = unsafe { header_next.Navigate(NavigateDirection_NextSibling) }.unwrap();
        let second_simple: IRawElementProviderSimple = second.cast().unwrap();
        assert_eq!(prop_str(&second_simple, UIA_NamePropertyId), "b.txt");
        let item_iface: ISelectionItemProvider = second_simple.cast().unwrap();
        assert!(unsafe { item_iface.IsSelected() }.unwrap().as_bool());
        let invoke: IInvokeProvider = second_simple.cast().unwrap();
        unsafe { invoke.Invoke() }.unwrap();
        assert_eq!(hub.asks.lock().unwrap().as_slice(), &[(OP_INVOKE, 1)]);
        let container: IItemContainerProvider = root.cast().unwrap();
        let mut wanted = var_str("d.txt");
        let found = unsafe { container.FindItemByProperty(None::<&IRawElementProviderSimple>, UIA_NamePropertyId, &wanted) }.unwrap();
        assert_eq!(prop_str(&found, UIA_NamePropertyId), "d.txt");
        assert!(prop_bool(&found, UIA_IsOffscreenPropertyId));
        assert!(prop_bool(&found, UIA_IsVirtualizedItemPatternAvailablePropertyId));
        unsafe { let _ = VariantClear(&mut wanted); }
    }
}
