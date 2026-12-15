//! Thumbnails for medium, large, and extra-large icon cells.
//!
//! A two-thread pool, below normal priority, calls `IShellItemImageFactory::GetImage`.
//! It is separate from the icon workers: a PDF or video extractor can block, and the
//! shell icon has to stay on screen until the thumbnail arrives. The UI thread never
//! calls `GetImage`. A cell paints its shell icon (or the placeholder) first. When
//! the thumbnail arrives, only that cell is invalidated.
//!
//! Folders ask like files: the shell answers with the folder icon plus a preview of what is
//! inside (an empty folder has none and keeps the folder icon). Details and small icons do not ask.
//! Offline and recall-on-open files use `SIIGBF_INCACHEONLY`, so a placeholder is
//! never hydrated. A file that has no thumbnail is remembered and not asked again
//! until its path, size, last-write time, or view size changes.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Condvar, Mutex, Once, OnceLock};
use std::time::Duration;

use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
use windows::Win32::UI::Shell::{SIIGBF, SIIGBF_BIGGERSIZEOK, SIIGBF_INCACHEONLY, SIIGBF_THUMBNAILONLY};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::enumerate::assert_not_ui_thread;
use super::grid::Mode;
use super::icons;

/// Entries kept in the current generation. The older generation is dropped whole
/// when this or [`BYTE_CAP`] is hit. The current generation is kept even if it
/// alone is over the cap, matching the icon cache.
pub(crate) const ITEM_CAP: usize = 256;
/// Premultiplied BGRA across both generations. A fitted 96 px thumbnail is 36 KiB.
/// A fitted 256 px thumbnail is 256 KiB, so 32 MiB is about 128 extra-large frames.
pub(crate) const BYTE_CAP: usize = 32 * 1024 * 1024;

const RECALL_MASK: u32 = FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_OPEN.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;

pub(crate) const WM_NATIVE_THUMB: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 143;

/// Where a thumbnail is drawn inside the square icon box. Never larger than the source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placed {
    pub w: u32,
    pub h: u32,
    pub x: i32,
    pub y: i32,
}

/// Fit `src_w` × `src_h` inside a square of `box_px`. The result is never larger
/// than the source on either edge, and never larger than the box.
pub(crate) fn aspect_fit(src_w: u32, src_h: u32, box_px: u32) -> Placed {
    if src_w == 0 || src_h == 0 || box_px == 0 {
        return Placed { w: 0, h: 0, x: 0, y: 0 };
    }
    let sw = src_w as u64;
    let sh = src_h as u64;
    let box_px = box_px as u64;
    let (w, h) = if sw <= box_px && sh <= box_px {
        (sw, sh)
    } else if sw >= sh {
        let w = box_px.min(sw);
        let h = (sh * w / sw).max(1).min(sh).min(box_px);
        (w, h)
    } else {
        let h = box_px.min(sh);
        let w = (sw * h / sh).max(1).min(sw).min(box_px);
        (w, h)
    };
    let w = w as u32;
    let h = h as u32;
    Placed { w, h, x: ((box_px as u32 - w) / 2) as i32, y: ((box_px as u32 - h) / 2) as i32 }
}

/// Shrink to the icon box. A source that already fits is returned unchanged.
pub(crate) fn fit_pixels(src: &[u8], src_w: u32, src_h: u32, box_px: u32) -> Option<(u32, u32, Vec<u8>)> {
    let place = aspect_fit(src_w, src_h, box_px);
    if place.w == 0 || place.h == 0 || place.w > src_w || place.h > src_h {
        return None;
    }
    let need = (src_w as usize).checked_mul(src_h as usize)?.checked_mul(4)?;
    if src.len() < need {
        return None;
    }
    if place.w == src_w && place.h == src_h {
        return Some((place.w, place.h, src[..need].to_vec()));
    }
    let scaled = icons::downscale_bgra(src, src_w, src_h, place.w, place.h);
    let got = (place.w as usize).saturating_mul(place.h as usize).saturating_mul(4);
    if scaled.len() < got {
        return None;
    }
    Some((place.w, place.h, scaled))
}

/// Medium and larger only. Details and small icons keep the shell icon.
pub(crate) fn wanted(mode: Mode) -> bool {
    matches!(mode, Mode::Medium | Mode::Large | Mode::ExtraLarge)
}

/// Offline, recall-on-open, and recall-on-data-access. Those must not be hydrated.
pub(crate) fn cache_only(attrs: u32) -> bool {
    attrs & RECALL_MASK != 0
}

/// `SIIGBF_THUMBNAILONLY` plus `SIIGBF_BIGGERSIZEOK`. Cache-only when [`cache_only`].
/// `SIIGBF_SCALEUP` is never set: a small thumbnail stays its real size.
pub(crate) fn image_flags(attrs: u32) -> SIIGBF {
    let mut bits = SIIGBF_THUMBNAILONLY.0 | SIIGBF_BIGGERSIZEOK.0;
    if cache_only(attrs) {
        bits |= SIIGBF_INCACHEONLY.0;
    }
    SIIGBF(bits)
}

/// What the harness reports for one visible cell.
pub(crate) fn cell_face(icon_ready: bool, thumb: ThumbState) -> &'static str {
    match thumb {
        ThumbState::Ready { .. } => "thumbnail",
        ThumbState::Off | ThumbState::Missing | ThumbState::None => {
            if icon_ready {
                "icon"
            } else {
                "placeholder"
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThumbState {
    /// This view does not take a thumbnail.
    Off,
    /// Not asked yet, or the answer has not arrived.
    Missing,
    /// The shell has no thumbnail for this key. The icon stays.
    None,
    /// Fitted pixels are cached. `w` and `h` already fit the icon box.
    Ready { w: u32, h: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ThumbId {
    path: String,
    size: u64,
    written: u64,
    px: u32,
}

impl ThumbId {
    pub(crate) fn new(path: &str, size: u64, written: u64, px: u32) -> Self {
        Self { path: path.to_ascii_lowercase(), size, written, px }
    }

    fn label(&self) -> String {
        format!("{}\n{}\n{}\n{}", self.path, self.size, self.written, self.px)
    }
}

pub(crate) fn path_key(dir: &str, name: &str) -> String {
    icons::child_path(dir, name).to_ascii_lowercase()
}

pub(crate) fn cache_key(dir: &str, name: &str, size: u64, written: u64, px: u32) -> String {
    ThumbId::new(&path_key(dir, name), size, written, px).label()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decide {
    Skip,
    Hit,
    None,
    Fetch,
}

struct Entry {
    pixels: Option<Vec<u8>>,
    w: u32,
    h: u32,
    gen: u64,
}

struct ThumbCache {
    map: HashMap<ThumbId, Entry>,
    gen: u64,
    bytes: usize,
}

impl ThumbCache {
    fn new() -> Self {
        Self { map: HashMap::new(), gen: 1, bytes: 0 }
    }

    fn bump(&mut self) {
        self.gen = self.gen.wrapping_add(1).max(1);
    }

    fn decide(&mut self, id: &ThumbId, _folder: bool) -> Decide {
        if id.px == 0 {
            return Decide::Skip;
        }
        match self.view(id) {
            Some(true) => Decide::Hit,
            Some(false) => Decide::None,
            None => Decide::Fetch,
        }
    }

    fn state(&mut self, id: &ThumbId, _folder: bool, ask: bool) -> ThumbState {
        if !ask || id.px == 0 {
            return ThumbState::Off;
        }
        match self.view(id) {
            None => ThumbState::Missing,
            Some(false) => ThumbState::None,
            Some(true) => {
                let entry = self.map.get(id);
                let (w, h) = entry.map(|entry| (entry.w, entry.h)).unwrap_or((0, 0));
                if w == 0 || h == 0 {
                    ThumbState::Missing
                } else {
                    ThumbState::Ready { w, h }
                }
            }
        }
    }

    /// `Some(true)` pixels, `Some(false)` a remembered miss, `None` unknown.
    fn view(&mut self, id: &ThumbId) -> Option<bool> {
        let gen = self.gen;
        let entry = self.map.get_mut(id)?;
        entry.gen = gen;
        Some(entry.pixels.is_some())
    }

    fn insert_ready(&mut self, id: ThumbId, w: u32, h: u32, pixels: Vec<u8>) {
        self.insert(id, Some(pixels), w, h);
    }

    fn insert_none(&mut self, id: ThumbId) {
        self.insert(id, None, 0, 0);
    }

    fn insert(&mut self, id: ThumbId, pixels: Option<Vec<u8>>, w: u32, h: u32) {
        let add = pixels.as_ref().map(|buf| buf.len()).unwrap_or(0);
        if let Some(old) = self.map.insert(id, Entry { pixels, w, h, gen: self.gen }) {
            self.bytes = self.bytes.saturating_sub(old.pixels.as_ref().map(|buf| buf.len()).unwrap_or(0));
        }
        self.bytes += add;
        self.evict();
    }

    fn evict(&mut self) {
        if self.map.len() <= ITEM_CAP && self.bytes <= BYTE_CAP {
            return;
        }
        let gen = self.gen;
        self.map.retain(|_, entry| entry.gen == gen);
        self.bytes = self.map.values().map(|entry| entry.pixels.as_ref().map(|buf| buf.len()).unwrap_or(0)).sum();
    }

    fn copy(&mut self, id: &ThumbId) -> Option<(u32, u32, Vec<u8>)> {
        let gen = self.gen;
        let entry = self.map.get_mut(id)?;
        entry.gen = gen;
        let pixels = entry.pixels.clone()?;
        let (w, h) = (entry.w, entry.h);
        if w == 0 || h == 0 {
            return None;
        }
        Some((w, h, pixels))
    }

    fn touch(&mut self, id: &ThumbId) -> bool {
        self.view(id).unwrap_or(false)
    }

    fn len(&self) -> usize {
        self.map.len()
    }

    fn bytes(&self) -> usize {
        self.bytes
    }
}

pub(crate) struct ThumbPic {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug)]
pub(crate) struct ThumbAsk {
    pub row: u32,
    pub name: String,
    pub size: u64,
    pub written: u64,
    pub folder: bool,
    pub attrs: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Arrival {
    pub hwnd: isize,
    pub gen: u64,
    pub row: u32,
    pub px: u32,
    pub path: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ThumbStats {
    pub requests: u64,
    pub hits: u64,
    pub none: u64,
    pub dropped: u64,
    pub bytes: usize,
    pub entries: usize,
    pub queue_len: usize,
}

struct Job {
    gen: u64,
    row: u32,
    px: u32,
    priority: u8,
    hwnd: isize,
    path: String,
    shell_path: String,
    size: u64,
    written: u64,
    attrs: u32,
    dedup: String,
}

struct Book {
    gen: u64,
    lo: u32,
    hi: u32,
    high: VecDeque<Job>,
    low: VecDeque<Job>,
    pending: HashSet<String>,
    inflight: HashSet<String>,
}

impl Book {
    fn new() -> Self {
        Self {
            gen: 0,
            lo: 0,
            hi: 0,
            high: VecDeque::new(),
            low: VecDeque::new(),
            pending: HashSet::new(),
            inflight: HashSet::new(),
        }
    }

    fn set_window(&mut self, gen: u64, lo: u32, hi: u32) -> u64 {
        self.gen = gen;
        self.lo = lo;
        self.hi = hi;
        let mut dropped = 0;
        dropped += retain_queue(&mut self.high, &mut self.pending, gen, lo, hi);
        dropped += retain_queue(&mut self.low, &mut self.pending, gen, lo, hi);
        dropped
    }

    fn enqueue(&mut self, job: Job) -> bool {
        if job.gen != self.gen || job.row < self.lo || job.row >= self.hi {
            return false;
        }
        if self.pending.contains(&job.dedup) || self.inflight.contains(&job.dedup) {
            return false;
        }
        self.pending.insert(job.dedup.clone());
        if job.priority == 0 {
            self.high.push_back(job);
        } else {
            self.low.push_back(job);
        }
        true
    }

    fn pop(&mut self) -> (Option<Job>, u64) {
        let mut dropped = 0u64;
        loop {
            let Some(job) = self.high.pop_front().or_else(|| self.low.pop_front()) else {
                return (None, dropped);
            };
            self.pending.remove(&job.dedup);
            if job.gen != self.gen || job.row < self.lo || job.row >= self.hi {
                dropped += 1;
                continue;
            }
            self.inflight.insert(job.dedup.clone());
            return (Some(job), dropped);
        }
    }

    fn finish(&mut self, dedup: &str) {
        self.inflight.remove(dedup);
    }

    fn len(&self) -> usize {
        self.high.len() + self.low.len()
    }

    fn drop_paths(&mut self, keys: &[String]) -> u64 {
        let mut dropped = 0;
        dropped += drop_paths_in(&mut self.high, &mut self.pending, keys);
        dropped += drop_paths_in(&mut self.low, &mut self.pending, keys);
        dropped
    }
}

fn drop_paths_in(queue: &mut VecDeque<Job>, pending: &mut HashSet<String>, keys: &[String]) -> u64 {
    let mut kept = VecDeque::new();
    let mut dropped = 0u64;
    while let Some(job) = queue.pop_front() {
        if keys.iter().any(|key| job.path.eq_ignore_ascii_case(key)) {
            pending.remove(&job.dedup);
            dropped += 1;
        } else {
            kept.push_back(job);
        }
    }
    *queue = kept;
    dropped
}

fn retain_queue(queue: &mut VecDeque<Job>, pending: &mut HashSet<String>, gen: u64, lo: u32, hi: u32) -> u64 {
    let mut kept = VecDeque::new();
    let mut dropped = 0u64;
    while let Some(job) = queue.pop_front() {
        if job.gen == gen && job.row >= lo && job.row < hi {
            kept.push_back(job);
        } else {
            pending.remove(&job.dedup);
            dropped += 1;
        }
    }
    *queue = kept;
    dropped
}

fn in_window(book: &Book, job_gen: u64, row: u32) -> bool {
    job_gen == book.gen && row >= book.lo && row < book.hi
}

struct Runtime {
    cache: ThumbCache,
    book: Book,
    arrivals: Vec<Arrival>,
    posted: HashSet<isize>,
    requests: u64,
    hits: u64,
    none: u64,
    dropped: u64,
}

fn runtime() -> std::sync::MutexGuard<'static, Runtime> {
    static RT: OnceLock<Mutex<Runtime>> = OnceLock::new();
    RT.get_or_init(|| {
        Mutex::new(Runtime {
            cache: ThumbCache::new(),
            book: Book::new(),
            arrivals: Vec::new(),
            posted: HashSet::new(),
            requests: 0,
            hits: 0,
            none: 0,
            dropped: 0,
        })
    })
    .lock()
    .unwrap_or_else(|err| err.into_inner())
}

fn wake() -> &'static Condvar {
    static WAKE: OnceLock<Condvar> = OnceLock::new();
    WAKE.get_or_init(Condvar::new)
}

fn ensure_pool() {
    static START: Once = Once::new();
    START.call_once(|| {
        for i in 0..2 {
            let _ = std::thread::Builder::new().name(format!("maguro-thumb-{i}")).spawn(worker);
        }
    });
}

/// Drop queued thumbnail reads for names that left the folder.
pub(crate) fn forget(dir: &str, names: &[String]) {
    if names.is_empty() {
        return;
    }
    let keys: Vec<String> = names.iter().map(|name| path_key(dir, name)).collect();
    let mut rt = runtime();
    rt.dropped += rt.book.drop_paths(&keys);
}

/// Drop queued work for the previous view. The next [`request`] sets the window.
pub(crate) fn retire(gen: u64) {
    let mut rt = runtime();
    let dropped = rt.book.set_window(gen, 0, 0);
    rt.dropped += dropped;
}

pub(crate) fn bump_generation() {
    runtime().cache.bump();
}

pub(crate) fn request(hwnd: isize, gen: u64, dir: &str, asks: &[ThumbAsk], visible: (u32, u32), prefetch: (u32, u32), px: u32) {
    if px == 0 {
        return;
    }
    ensure_pool();
    let mut queued_any = false;
    {
        let mut rt = runtime();
        let dropped = rt.book.set_window(gen, prefetch.0, prefetch.1);
        rt.dropped += dropped;
        for ask in asks {
            let shell_path = icons::child_path(dir, &ask.name);
            let id = ThumbId::new(&shell_path, ask.size, ask.written, px);
            match rt.cache.decide(&id, ask.folder) {
                Decide::Skip => {}
                Decide::Hit => rt.hits += 1,
                Decide::None => rt.none += 1,
                Decide::Fetch => {
                    let priority = if ask.row >= visible.0 && ask.row < visible.1 { 0 } else { 1 };
                    let job = Job {
                        gen,
                        row: ask.row,
                        px,
                        priority,
                        hwnd,
                        path: id.path.clone(),
                        shell_path,
                        size: ask.size,
                        written: ask.written,
                        attrs: ask.attrs,
                        dedup: id.label(),
                    };
                    if rt.book.enqueue(job) {
                        queued_any = true;
                    }
                }
            }
        }
    }
    if queued_any {
        wake().notify_all();
    }
}

pub(crate) fn lookup(dir: &str, name: &str, size: u64, written: u64, px: u32, folder: bool, mode: Mode) -> ThumbState {
    let id = ThumbId::new(&icons::child_path(dir, name), size, written, px);
    runtime().cache.state(&id, folder, wanted(mode))
}

pub(crate) fn copy(dir: &str, name: &str, size: u64, written: u64, px: u32) -> Option<ThumbPic> {
    let id = ThumbId::new(&icons::child_path(dir, name), size, written, px);
    let (w, h, pixels) = runtime().cache.copy(&id)?;
    Some(ThumbPic { w, h, pixels })
}

pub(crate) fn touch(dir: &str, name: &str, size: u64, written: u64, px: u32) -> bool {
    let id = ThumbId::new(&icons::child_path(dir, name), size, written, px);
    runtime().cache.touch(&id)
}

/// One arrival. Further arrivals for this window are posted again so each cell
/// paints on its own and a burst does not cover the whole list.
pub(crate) fn drain(hwnd: isize, gen: u64) -> Option<Arrival> {
    let mut rt = runtime();
    rt.posted.remove(&hwnd);
    let mut keep = Vec::new();
    let mut mine = None;
    let mut more = false;
    for arrival in rt.arrivals.drain(..) {
        if arrival.hwnd == hwnd && arrival.gen == gen {
            if mine.is_none() {
                mine = Some(arrival);
            } else {
                more = true;
                keep.push(arrival);
            }
        } else if arrival.hwnd != hwnd {
            keep.push(arrival);
        }
    }
    let other = keep.first().map(|arrival| arrival.hwnd);
    rt.arrivals = keep;
    if more && rt.posted.insert(hwnd) {
        post_thumb(hwnd);
    } else if let Some(other) = other {
        if rt.posted.insert(other) {
            post_thumb(other);
        }
    }
    mine
}

pub(crate) fn stats() -> ThumbStats {
    let rt = runtime();
    ThumbStats {
        requests: rt.requests,
        hits: rt.hits,
        none: rt.none,
        dropped: rt.dropped,
        bytes: rt.cache.bytes(),
        entries: rt.cache.len(),
        queue_len: rt.book.len(),
    }
}

pub(crate) fn reset_stats() {
    let mut rt = runtime();
    rt.requests = 0;
    rt.hits = 0;
    rt.none = 0;
    rt.dropped = 0;
}

fn worker() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    loop {
        let job = wait_job();
        run_job(job);
    }
}

fn wait_job() -> Job {
    let mut rt = runtime();
    loop {
        let (job, dropped) = rt.book.pop();
        rt.dropped += dropped;
        if let Some(job) = job {
            return job;
        }
        let (guard, _) = wake().wait_timeout(rt, Duration::from_secs(60)).unwrap_or_else(|err| err.into_inner());
        rt = guard;
    }
}

fn run_job(job: Job) {
    let dedup = job.dedup.clone();
    if !still_wanted(&job) {
        let mut rt = runtime();
        rt.book.finish(&dedup);
        rt.dropped += 1;
        return;
    }
    runtime().requests += 1;
    let flags = image_flags(job.attrs);
    let found = extract(&job.shell_path, job.px, flags);
    let mut rt = runtime();
    rt.book.finish(&dedup);
    let live = in_window(&rt.book, job.gen, job.row);
    match found {
        Some((w, h, pixels)) if live => {
            let id = ThumbId::new(&job.shell_path, job.size, job.written, job.px);
            rt.cache.insert_ready(id, w, h, pixels);
            rt.hits += 1;
            push_arrival(
                &mut rt,
                Arrival { hwnd: job.hwnd, gen: job.gen, row: job.row, px: job.px, path: job.path },
            );
        }
        Some(_) => {
            rt.dropped += 1;
        }
        None => {
            let id = ThumbId::new(&job.shell_path, job.size, job.written, job.px);
            rt.cache.insert_none(id);
            rt.none += 1;
            if live {
                push_arrival(
                    &mut rt,
                    Arrival { hwnd: job.hwnd, gen: job.gen, row: job.row, px: job.px, path: job.path },
                );
            }
        }
    }
}

fn still_wanted(job: &Job) -> bool {
    let rt = runtime();
    in_window(&rt.book, job.gen, job.row)
}

fn push_arrival(rt: &mut Runtime, arrival: Arrival) {
    let hwnd = arrival.hwnd;
    rt.arrivals.push(arrival);
    if hwnd != 0 && rt.posted.insert(hwnd) {
        post_thumb(hwnd);
    }
}

fn post_thumb(hwnd: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_NATIVE_THUMB, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0));
    }
}

fn extract(path: &str, px: u32, flags: SIIGBF) -> Option<(u32, u32, Vec<u8>)> {
    assert_not_ui_thread();
    if px == 0 || path.is_empty() {
        return None;
    }
    let pix = unsafe { crate::pane::preview::shell_pic(path, px as i32, px as i32, flags) }?;
    if pix.w <= 0 || pix.h <= 0 {
        return None;
    }
    fit_pixels(&pix.bgra, pix.w as u32, pix.h as u32, px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cache_key_changes_when_size_or_mtime_or_view_size_changes() {
        let mut cache = ThumbCache::new();
        let id = ThumbId::new(r"C:\box\a.png", 10, 100, 96);
        cache.insert_ready(id.clone(), 4, 4, vec![1, 2, 3, 4]);
        assert_eq!(cache.decide(&id, false), Decide::Hit);
        assert_eq!(cache.decide(&ThumbId::new(r"C:\box\a.png", 11, 100, 96), false), Decide::Fetch);
        assert_eq!(cache.decide(&ThumbId::new(r"C:\box\a.png", 10, 101, 96), false), Decide::Fetch);
        assert_eq!(cache.decide(&ThumbId::new(r"C:\box\a.png", 10, 100, 256), false), Decide::Fetch);
        assert_eq!(cache.decide(&ThumbId::new(r"C:\BOX\A.PNG", 10, 100, 96), false), Decide::Hit);
        assert_eq!(cache.decide(&id, true), Decide::Hit, "a folder asks like a file");
    }

    #[test]
    fn offline_and_recall_attributes_force_cache_only() {
        assert!(!cache_only(0));
        assert!(cache_only(FILE_ATTRIBUTE_OFFLINE.0));
        assert!(cache_only(FILE_ATTRIBUTE_RECALL_ON_OPEN.0));
        assert!(cache_only(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0));
        assert!(cache_only(FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0));
        let offline = image_flags(FILE_ATTRIBUTE_RECALL_ON_OPEN.0);
        assert_eq!(offline.0 & SIIGBF_INCACHEONLY.0, SIIGBF_INCACHEONLY.0);
        assert_eq!(offline.0 & SIIGBF_THUMBNAILONLY.0, SIIGBF_THUMBNAILONLY.0);
        assert_eq!(offline.0 & SIIGBF_BIGGERSIZEOK.0, SIIGBF_BIGGERSIZEOK.0);
        assert_eq!(offline.0 & 0x100, 0, "scale-up must stay off");
        let local = image_flags(0);
        assert_eq!(local.0 & SIIGBF_INCACHEONLY.0, 0);
        assert_eq!(local.0 & SIIGBF_THUMBNAILONLY.0, SIIGBF_THUMBNAILONLY.0);
        assert_eq!(local.0 & 0x100, 0);
    }

    #[test]
    fn a_missing_thumbnail_is_remembered_and_not_fetched_again() {
        let mut cache = ThumbCache::new();
        let id = ThumbId::new(r"C:\box\notes.txt", 20, 7, 96);
        assert_eq!(cache.decide(&id, false), Decide::Fetch);
        cache.insert_none(id.clone());
        assert_eq!(cache.decide(&id, false), Decide::None);
        assert_eq!(cache.decide(&id, false), Decide::None);
        assert_eq!(cache.decide(&ThumbId::new(r"C:\box\notes.txt", 21, 7, 96), false), Decide::Fetch);
    }

    #[test]
    fn queued_work_outside_the_prefetch_window_is_dropped() {
        let mut book = Book::new();
        assert_eq!(book.set_window(1, 0, 100), 0);
        for row in 0..100 {
            assert!(book.enqueue(sample(row, 1)));
        }
        assert!(!book.enqueue(sample(100, 1)), "a row outside the window is not queued");
        let dropped = book.set_window(1, 40, 50);
        assert_eq!(dropped, 90);
        assert_eq!(book.len(), 10);
        let (first, extra) = book.pop();
        assert_eq!(extra, 0);
        assert_eq!(first.unwrap().row, 40);
        assert_eq!(book.set_window(2, 0, 10), 9);
        assert_eq!(book.len(), 0);
        let (none, dropped_rest) = book.pop();
        assert!(none.is_none());
        assert_eq!(dropped_rest, 0);
    }

    #[test]
    fn visible_rows_are_popped_before_the_prefetch_band() {
        let mut book = Book::new();
        book.set_window(1, 0, 10);
        assert!(book.enqueue(sample_priority(8, 1)));
        assert!(book.enqueue(sample_priority(1, 0)));
        assert_eq!(book.pop().0.unwrap().row, 1);
        assert_eq!(book.pop().0.unwrap().row, 8);
    }

    #[test]
    fn aspect_fit_never_upscales_and_stays_inside_the_box() {
        let samples = [(16u32, 16u32, 96u32), (200, 100, 96), (100, 400, 96), (96, 96, 96), (10, 20, 256), (1, 1000, 96), (50, 60, 96), (400, 400, 48), (96, 200, 96)];
        for (sw, sh, box_px) in samples {
            let place = aspect_fit(sw, sh, box_px);
            assert!(place.w <= sw && place.h <= sh, "{sw}x{sh} in {box_px} became {}x{}", place.w, place.h);
            assert!(place.w <= box_px && place.h <= box_px);
            assert!(place.w > 0 && place.h > 0);
            assert!(place.x >= 0 && place.y >= 0);
            assert!(place.x as u32 + place.w <= box_px);
            assert!(place.y as u32 + place.h <= box_px);
        }
        assert_eq!(aspect_fit(16, 16, 96), Placed { w: 16, h: 16, x: 40, y: 40 });
        assert_eq!(aspect_fit(200, 100, 96), Placed { w: 96, h: 48, x: 0, y: 24 });
        assert_eq!(aspect_fit(100, 400, 96), Placed { w: 24, h: 96, x: 36, y: 0 });
        let tiny = fit_pixels(&[9, 8, 7, 255], 1, 1, 96).unwrap();
        assert_eq!((tiny.0, tiny.1, tiny.2.len()), (1, 1, 4));
        assert_eq!(aspect_fit(0, 10, 96), Placed { w: 0, h: 0, x: 0, y: 0 });
    }

    #[test]
    fn the_byte_cap_drops_the_older_generation() {
        let mut cache = ThumbCache::new();
        cache.insert_ready(ThumbId::new(r"C:\box\old.png", 1, 1, 256), 256, 256, vec![7u8; BYTE_CAP]);
        assert!(cache.bytes() >= BYTE_CAP);
        assert_eq!(cache.len(), 1);
        cache.bump();
        cache.insert_ready(ThumbId::new(r"C:\box\new.png", 1, 1, 96), 2, 2, vec![1, 2, 3, 4]);
        assert_eq!(cache.len(), 1);
        assert!(cache.copy(&ThumbId::new(r"C:\box\old.png", 1, 1, 256)).is_none());
        assert_eq!(cache.copy(&ThumbId::new(r"C:\box\new.png", 1, 1, 96)).unwrap().2, vec![1, 2, 3, 4]);
    }

    #[test]
    fn the_current_generation_is_kept_past_the_item_cap() {
        let mut cache = ThumbCache::new();
        for i in 0..ITEM_CAP + 8 {
            cache.insert_ready(ThumbId::new(&format!(r"C:\box\{i}.png"), 1, 1, 96), 1, 1, vec![1, 2, 3, 4]);
        }
        assert!(cache.len() > ITEM_CAP);
        cache.bump();
        cache.insert_ready(ThumbId::new(r"C:\box\after.png", 1, 1, 96), 1, 1, vec![9, 9, 9, 9]);
        assert_eq!(cache.len(), 1);
        assert!(cache.copy(&ThumbId::new(r"C:\box\after.png", 1, 1, 96)).is_some());
    }

    #[test]
    fn the_cell_face_is_thumbnail_icon_or_placeholder() {
        assert_eq!(cell_face(true, ThumbState::Ready { w: 10, h: 8 }), "thumbnail");
        assert_eq!(cell_face(false, ThumbState::Ready { w: 10, h: 8 }), "thumbnail");
        assert_eq!(cell_face(true, ThumbState::None), "icon");
        assert_eq!(cell_face(true, ThumbState::Off), "icon");
        assert_eq!(cell_face(true, ThumbState::Missing), "icon");
        assert_eq!(cell_face(false, ThumbState::Missing), "placeholder");
        assert_eq!(cell_face(false, ThumbState::None), "placeholder");
        assert_eq!(cell_face(false, ThumbState::Off), "placeholder");
        assert!(wanted(Mode::Medium) && wanted(Mode::Large) && wanted(Mode::ExtraLarge));
        assert!(!wanted(Mode::Details) && !wanted(Mode::Small));
    }

    fn sample(row: u32, priority: u8) -> Job {
        sample_priority(row, priority)
    }

    fn sample_priority(row: u32, priority: u8) -> Job {
        Job {
            gen: 1,
            row,
            px: 96,
            priority,
            hwnd: 0,
            path: format!("c:\\box\\{row}.png"),
            shell_path: format!(r"C:\box\{row}.png"),
            size: 1,
            written: 1,
            attrs: 0,
            dedup: format!("c:\\box\\{row}.png"),
        }
    }
}
