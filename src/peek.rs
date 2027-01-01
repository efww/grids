use crate::syntax::{spans, Ink, Lang, Span, State};
use crate::*;
use windows::Win32::UI::Shell::PropertiesSystem::{IInitializeWithFile, IInitializeWithStream};

// ---------- F3 quick preview ----------

#[derive(Clone)]
pub(crate) struct PeekReq {
    pub(crate) path: String,
    pub(crate) w: i32,
    pub(crate) h: i32,
    pub(crate) hwnd: isize, // popup told by WM_PEEK_DONE
    pub(crate) plain: bool, // the preview handler failed: read the file ourselves; an SVG: its code (Ctrl+U)
    pub(crate) fetch: bool, // Enter on an online-only file's card: download it for the preview
    pub(crate) tail: bool,  // End on a text too long to show whole: its end
}

pub(crate) struct Pix {
    pub(crate) w: i32,
    pub(crate) h: i32,
    pub(crate) bgra: Vec<u8>, // premultiplied, top-down
}

// One worker, newest request only. gen moves on every want, so a result for an item already left
// (or a closed popup) is dropped instead of shown.
pub(crate) struct PeekJob {
    pub(crate) gen: usize,
    pub(crate) req: Option<PeekReq>,
    pub(crate) done: Option<Peeked>,
    pub(crate) zoom: Option<(u64, Sharp)>, // sharper pictures wanted for the zoom on screen (seq, what)
    pub(crate) zseq: u64,                  // moves on every zoom request; older results are dropped
    pub(crate) sharp: Vec<(u32, Pix)>,     // (page, picture) rendered for the zoom; layout stays on the fitted ones
    pub(crate) stamp: Option<PicStamp>,    // of the picture in done when it may be kept, None = made anew each time
    pub(crate) kept: Vec<Kept>,            // the picture just left and the neighbours', at most KEPT_MAX, oldest first
    pub(crate) ahead: Vec<String>,         // neighbours still to make while nothing else is asked
    pub(crate) sheet: bool,                // the picture in done is a video's scenes (video_sheet): a zoom enlarges it as it is
}

pub(crate) type PicStamp = (u64, u64); // size, last write time

// A finished picture at w x h, moved to PeekJob::done when its file is stepped onto. stamp: read before the picture.
pub(crate) struct Kept {
    pub(crate) path: String,
    pub(crate) w: i32,
    pub(crate) h: i32,
    pub(crate) stamp: PicStamp,
    pub(crate) made: Peeked,
}

pub(crate) const KEPT_MAX: usize = 3; // about 15 MB each at 200 % scaling

impl Kept {
    fn fits(&self, r: &PeekReq) -> bool {
        !r.plain && !r.fetch && !r.tail && self.path == r.path && (self.w, self.h) == (r.w, r.h)
    }
}

// The picture, or the PDF pages in view, again at w x h: zoomed in, the fitted ones would only be enlarged.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Sharp {
    pub(crate) gen: usize,
    pub(crate) pdf: bool,
    pub(crate) pages: Vec<u32>,
    pub(crate) w: i32,
    pub(crate) h: i32,
}

pub(crate) struct Peeked {
    pub(crate) body: Body,
    pub(crate) icon: i32,          // system image list index for the header, -1 = none
    pub(crate) meta: Vec<String>,  // header facts: type, dimensions / pages / lines, size, date
    pub(crate) cloud: bool,        // the card of an online-only file, not downloaded: Enter fetches it
}

impl PeekJob {
    pub(crate) const fn new() -> Self {
        PeekJob { gen: 0, req: None, done: None, zoom: None, zseq: 0, sharp: Vec::new(), stamp: None, kept: Vec::new(), ahead: Vec::new(), sheet: false }
    }

    // A kept picture of the new item is up (done) at once; the one left is kept in its place. None (closed) keeps nothing.
    pub(crate) fn want(&mut self, req: Option<PeekReq>) {
        // out first: keeping the one left may drop the oldest
        let hit = req.as_ref().and_then(|r| self.kept.iter().position(|k| k.fits(r))).map(|i| self.kept.remove(i));
        if let (Some(r), Some(made), Some(stamp)) = (self.req.take(), self.done.take(), self.stamp.take()) {
            self.keep(Kept { path: r.path, w: r.w, h: r.h, stamp, made });
        }
        if req.is_none() {
            self.kept.clear();
        }
        (self.done, self.stamp) = hit.map_or((None, None), |k| (Some(k.made), Some(k.stamp)));
        (self.gen, self.req, self.zoom, self.sheet) = (self.gen + 1, req, None, false);
        self.sharp.clear();
        self.ahead.clear();
    }

    fn keep(&mut self, k: Kept) {
        self.kept.retain(|o| o.path != k.path);
        self.kept.push(k);
        if self.kept.len() > KEPT_MAX {
            self.kept.remove(0);
        }
    }

    // The neighbours of the item shown, to make once the worker is free: those not kept yet, in this order. Never the
    // item itself: after a rename the pane's focus may be on another file for a moment.
    pub(crate) fn look_ahead(&mut self, gen: usize, mut paths: Vec<String>) {
        let Some(r) = self.req.as_ref().filter(|_| self.gen == gen) else { return };
        self.kept.sort_by_key(|k| paths.contains(&k.path)); // the neighbours kept already make room last
        paths.retain(|p| *p != r.path && !self.kept.iter().any(|k| k.path == *p && (k.w, k.h) == (r.w, r.h)));
        self.ahead = paths;
    }

    // A picture made ahead. Its file was stepped onto meanwhile: up now, Some((gen, popup)) to tell; that popup may
    // have been opened since. Dropped once closed.
    pub(crate) fn made_ahead(&mut self, k: Kept) -> Option<(usize, isize)> {
        let r = self.req.as_ref()?;
        if self.done.is_none() && k.fits(r) {
            (self.done, self.stamp) = (Some(k.made), Some(k.stamp));
            return Some((self.gen, r.hwnd));
        }
        self.keep(k);
        None
    }

    // The file of the kept picture shown reads `now`. True = not what the picture was made of: it is made again, and
    // this one isn't kept.
    pub(crate) fn stale(&mut self, gen: usize, now: Option<PicStamp>) -> bool {
        let old = self.gen == gen && self.stamp != now;
        if old {
            self.stamp = None;
        }
        old
    }

    pub(crate) fn want_sharp(&mut self, z: Option<Sharp>) {
        self.zseq += 1;
        self.sharp.clear();
        self.zoom = z.map(|z| (self.zseq, z));
    }

    pub(crate) fn publish(&mut self, gen: usize, r: Peeked) -> bool {
        if self.gen != gen {
            return false;
        }
        self.done = Some(r);
        true
    }

    // Making the item's preview failed (a panic): the card, unless the item was left or something is already
    // up (a PDF whose later page failed keeps its first ones).
    pub(crate) fn fail(&mut self, gen: usize, r: Peeked) -> bool {
        if self.gen != gen || self.done.is_some() {
            return false;
        }
        self.done = Some(r);
        true
    }

    // One more PDF page for the item still on screen.
    pub(crate) fn add_page(&mut self, gen: usize, p: Pix) -> bool {
        match &mut self.done {
            Some(Peeked { body: Body::Pages { pages, .. }, .. }) if self.gen == gen => {
                pages.push(p);
                true
            }
            _ => false,
        }
    }

    // The picture of tile k (None: there is none) for the folder still on screen.
    pub(crate) fn add_tile(&mut self, gen: usize, k: usize, p: Option<Pix>) -> bool {
        match &mut self.done {
            Some(Peeked { body: Body::List { tiles, .. }, .. }) if self.gen == gen && k < tiles.len() => {
                tiles[k].pic = p.map_or(TilePic::Missing, TilePic::Made);
                true
            }
            _ => false,
        }
    }

    // An animated GIF's next frame, or a video's scenes, in place of the picture on screen.
    pub(crate) fn swap_pic(&mut self, gen: usize, p: Pix) -> bool {
        match &mut self.done {
            Some(Peeked { body: Body::Pic(old), .. }) if self.gen == gen => {
                *old = p;
                true
            }
            _ => false,
        }
    }
}

pub(crate) static PEEK: Mutex<PeekJob> = Mutex::new(PeekJob::new());
pub(crate) static PEEK_WAKE: Condvar = Condvar::new();

pub(crate) fn peek_job() -> std::sync::MutexGuard<'static, PeekJob> {
    PEEK.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn want_peek(req: Option<PeekReq>) {
    let to = req.as_ref().map(|r| (vol_key(&r.path), r.hwnd));
    let (gen, up) = {
        let mut j = peek_job();
        j.want(req);
        (j.gen, j.done.is_some())
    };
    if let Some((vol, hwnd)) = to {
        if up {
            unsafe { _ = PostMessageW(Some(HWND(hwnd as _)), WM_PEEK_DONE, WPARAM(gen), LPARAM(0)) };
        }
        // the first worker, or a fresh one in place of one stuck on another drive or share
        PEEK_RELAY.ensure(Some(vol), peek_worker);
        PEEK_WAKE.notify_one();
    }
}

// The item shown waits on a place that doesn't answer: a worker left behind hangs there, or the one making it
// has been in one call there for over PEEK_HUNG_MS (a big local document can take seconds; an online-only file
// being downloaded is never taken for hung).
pub(crate) const PEEK_HUNG_MS: u64 = 15_000;

pub(crate) fn peek_hung(blocked: bool, busy_ms: Option<u64>, fetch: bool) -> bool {
    blocked || (!fetch && busy_ms.is_some_and(|t| t > PEEK_HUNG_MS))
}

// Lives until the process ends, or until PEEK_RELAY leaves it behind (then it posts nothing). COM is up only
// while one preview is made; the lock is never held then.
pub(crate) fn peek_worker(me: usize) {
    static STAY: AtomicBool = AtomicBool::new(false);
    struct ComUp(bool);
    impl Drop for ComUp {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    // COM is up and down within one serve on this thread: a worker left behind touches no other thread's
    let serve = |gen: Option<usize>, zoom: Option<(u64, Sharp)>, req: &PeekReq, mine: &dyn Fn() -> bool| unsafe {
        let _com = ComUp(CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok()); // down again even on a panic
        match (gen, zoom) {
            (Some(gen), _) => peek_item(gen, req, mine),
            (None, Some((seq, z))) => sharpen(seq, z, req, mine),
            (None, None) => make_ahead(req, mine),
        }
    };
    let tell = |gen: usize, req: &PeekReq| unsafe { _ = PostMessageW(Some(HWND(req.hwnd as _)), WM_PEEK_DONE, WPARAM(gen), LPARAM(0)) };
    peek_loop(&PEEK, &PEEK_WAKE, &STAY, &PEEK_RELAY, me, serve, tell);
}

// A new item goes first; a zoom's sharper pictures are made for the item already shown; with neither asked, the
// neighbours' pictures one at a time (serve gets no gen and no zoom, req is the neighbour's). One request that
// panics (a parser's bug on an odd file) ends only that request: its item gets the "can't preview" card and
// the next item is made as usual. Returns once quit is set (under the lock) and the worker is woken.
// A request on a drive or share a left-behind worker hangs on waits (its zoom kept) until that one is back.
// serve gets mine(): false once the relay left this worker behind, so it posts nothing (checked before each
// publish, page and sharper picture; each call is a sign of life too, so a long PDF is never taken for stuck).
// The worker left behind ends once its serve returns.
pub(crate) fn peek_loop(
    job: &Mutex<PeekJob>,
    wake: &Condvar,
    quit: &AtomicBool,
    relay: &WorkerRelay,
    me: usize,
    serve: impl Fn(Option<usize>, Option<(u64, Sharp)>, &PeekReq, &dyn Fn() -> bool),
    tell: impl Fn(usize, &PeekReq),
) {
    let lock = || job.lock().unwrap_or_else(|e| e.into_inner());
    let mine = || relay.alive(me);
    let mut seen = 0;
    loop {
        let (gen, req, zoom) = {
            let mut j = lock();
            loop {
                if quit.load(Ordering::Relaxed) {
                    return;
                }
                // blocked() is a fresh worker's first relay call: it waits for the relay to name it the owner
                let r = j.req.clone();
                if !r.as_ref().is_some_and(|r| relay.blocked(&vol_key(&r.path))) {
                    if let Some(r) = r {
                        // a zoom of a kept picture may be waiting already: it stays for the next round
                        if j.gen != seen {
                            break (Some(j.gen), r, None);
                        }
                        if let Some(z) = j.zoom.take() {
                            break (None, r, Some(z));
                        }
                        // off the list first: one that fails is not tried again
                        if !j.ahead.is_empty() {
                            let path = j.ahead.remove(0);
                            break (None, PeekReq { path, plain: false, fetch: false, tail: false, ..r }, None);
                        }
                    }
                }
                j = wake.wait(j).unwrap_or_else(|e| e.into_inner());
            }
        };
        if let Some(gen) = gen {
            seen = gen; // before serving: an item that panicked is not picked up again
        }
        let vol = vol_key(&req.path);
        relay.busy(me, vol.clone());
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| serve(gen, zoom, &req, &mine))).is_err();
        if !relay.done(me, &vol) {
            wake_owner(job, wake);
            return;
        }
        // a zoom that failed posts nothing: the fitted picture stays
        if let (true, Some(gen)) = (failed, gen) {
            let card = Body::Card { icon: None, rows: vec![(tr("Preview", "미리보기").into(), tr("Can't preview this file", "이 파일은 미리 볼 수 없습니다").into())] };
            if lock().fail(gen, Peeked { body: card, icon: -1, meta: Vec::new(), cloud: false }) {
                tell(gen, &req);
            }
        }
    }
}

unsafe fn peek_item(gen: usize, req: &PeekReq, mine: &dyn Fn() -> bool) {
    let up = {
        let j = peek_job();
        j.gen == gen && j.done.is_some()
    };
    // a kept picture is up: only whether its file is still the same
    if up {
        let now = pic_stamp(&req.path);
        if mine() && peek_job().stale(gen, now) {
            _ = PostMessageW(Some(HWND(req.hwnd as _)), WM_PEEK_DONE, WPARAM(gen), LPARAM(2));
        }
        return;
    }
    let t = Instant::now();
    let stamp = if still_pic(&req.path) { pic_stamp(&req.path) } else { None }; // before the picture is read
    // one look at the folder listing decides both the body and the header line
    let online = online(req);
    let body = content_of(req, online.as_ref());
    let tc = t.elapsed().as_millis();
    let (icon, meta) = meta(&req.path, &body, online.as_ref());
    let cloud = online.is_some();
    if crate::hwpdoc::is_hwp(&req.path) {
        crate::hwpdoc::log(format!("F3 content {tc}ms meta {}ms", t.elapsed().as_millis() - tc));
    }
    let stamp = stamp.filter(|_| matches!(body, Body::Pic(_)) && !cloud);
    let more = match &body {
        // only up to total (at most PDF_MAX), never all of a long document
        Body::Pages { pages, total, .. } if (pages.len() as u32) < *total => Some(*total),
        _ => None,
    };
    let gif = match &body {
        Body::Pic(p) if online.is_none() && ext_of(&req.path) == "gif" && load_animate() => Some((p.w, p.h)),
        _ => None,
    };
    let video = match &body {
        Body::Pic(p) if online.is_none() && VIDEOS.contains(&ext_of(&req.path).as_str()) => Some((p.w, p.h)),
        _ => None,
    };
    let tiles: Vec<PathBuf> = match &body {
        Body::List { rows, tiles, .. } => tiles.iter().map(|t| Path::new(&req.path).join(&rows[t.row].0)).collect(),
        _ => Vec::new(),
    };
    let tell = || _ = PostMessageW(Some(HWND(req.hwnd as _)), WM_PEEK_DONE, WPARAM(gen), LPARAM(0));
    // a worker left behind posts nothing: the fresh one makes this item again
    let up = {
        let mut j = peek_job();
        let up = mine() && j.publish(gen, Peeked { body, icon, meta, cloud });
        if up {
            j.stamp = stamp;
        }
        up
    };
    if up {
        tell();
        // the first page is up; the rest follow while this is still the item shown
        if let (Some(total), Ok(doc)) = (more, pdf_open(&req.path)) {
            for i in 1..total {
                // its own statement: the guard of a let-else lives until the end of it, and the window
                // waits on this lock while a page renders (milliseconds for a PDF, much longer for an HWP)
                if peek_job().gen != gen || !mine() {
                    break;
                }
                let Some(p) = pdf_page(&doc, i, req.w, req.h) else { break };
                let added = {
                    let mut j = peek_job();
                    mine() && j.add_page(gen, p)
                };
                if !added {
                    break;
                }
                tell();
            }
        }
        if let Some(size) = gif {
            play_gif(gen, req, size, mine);
        }
        if let Some(size) = video {
            video_sheet(gen, req, size, mine);
        }
        make_tiles(gen, req, &tiles, mine);
    }
}

// The pictures above a folder's list, one at a time while it is still the item shown.
unsafe fn make_tiles(gen: usize, req: &PeekReq, files: &[PathBuf], mine: &dyn Fn() -> bool) {
    let dpi = GetDpiForWindow(HWND(req.hwnd as _)).max(96) as i32;
    let inner = plate_inner(RECT { left: 0, top: 0, right: req.w, bottom: req.h }, dpi);
    let (cells, _) = tile_grid(inner.right - inner.left, files.len(), dpi);
    for (k, (file, cell)) in files.iter().zip(cells).enumerate() {
        if peek_job().gen != gen || !mine() {
            return;
        }
        let pic = tile_pix(&file.to_string_lossy(), cell);
        let added = {
            let mut j = peek_job();
            mine() && j.add_tile(gen, k, pic)
        };
        if !added {
            return;
        }
        _ = PostMessageW(Some(HWND(req.hwnd as _)), WM_PEEK_DONE, WPARAM(gen), LPARAM(1));
    }
}

// A file's thumbnail at the size it covers `cell`, so painting doesn't scale it. Asked for larger than the cell: the
// shell fits it inside the square, and a tall picture must still be as wide as the cell.
unsafe fn tile_pix(path: &str, cell: RECT) -> Option<Pix> {
    let side = (cell.right - cell.left) * 9 / 5;
    let p = shell_pic(path, side, side, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY)?;
    let to = cover_crop(p.w, p.h, cell);
    let (w, h) = (to.right - to.left, to.bottom - to.top);
    Some(if w < p.w && h < p.h { shrink_to(&p, w, h) } else { p })
}

/// The cells of the grid above a folder's list, from its top left corner, and the height it takes with the gap under
/// it: 4:3, at least about 150 dip wide, a row as wide as the list.
pub(crate) fn tile_grid(width: i32, n: usize, dpi: i32) -> (Vec<RECT>, i32) {
    let s = |v: i32| v * dpi / 96;
    let gap = s(8);
    let cols = ((width + gap) / (s(150) + gap)).max(1);
    let h = (((width + gap) / cols - gap) * 3 / 4).max(1);
    let cells = (0..n as i32).map(|k| {
        let (c, top) = (k % cols, k / cols * (h + gap));
        RECT { left: c * (width + gap) / cols, top, right: (c + 1) * (width + gap) / cols - gap, bottom: top + h }
    });
    (cells.collect(), (n as i32 + cols - 1) / cols * (h + gap))
}

/// Where a w x h picture goes to fill `cell` in its own proportions, centred: what reaches past the cell is cut off.
pub(crate) fn cover_crop(w: i32, h: i32, cell: RECT) -> RECT {
    let (w, h) = (w.max(1) as i64, h.max(1) as i64);
    let (cw, ch) = ((cell.right - cell.left) as i64, (cell.bottom - cell.top) as i64);
    let (dw, dh) = if w * ch >= h * cw { (w * ch / h, ch) } else { (cw, h * cw / w) };
    let (left, top) = (cell.left - ((dw - cw) / 2) as i32, cell.top - ((dh - ch) / 2) as i32);
    RECT { left, top, right: left + dw as i32, bottom: top + dh as i32 }
}

// A neighbour's picture, kept for when it is stepped onto. An online-only file has no stamp: never read here.
unsafe fn make_ahead(req: &PeekReq, mine: &dyn Fn() -> bool) {
    let Some(stamp) = pic_stamp(&req.path) else { return };
    let body = content_of(req, None);
    if !matches!(body, Body::Pic(_)) {
        return;
    }
    let (icon, meta) = meta(&req.path, &body, None);
    let k = Kept { path: req.path.clone(), w: req.w, h: req.h, stamp, made: Peeked { body, icon, meta, cloud: false } };
    let up = {
        let mut j = peek_job();
        if mine() { j.made_ahead(k) } else { None }
    };
    if let Some((gen, hwnd)) = up {
        _ = PostMessageW(Some(HWND(hwnd as _)), WM_PEEK_DONE, WPARAM(gen), LPARAM(0));
    }
}

// Frame after frame in place of the still picture, until the item is left.
unsafe fn play_gif(gen: usize, req: &PeekReq, size: (i32, i32), mine: &dyn Fn() -> bool) {
    let Some(mut g) = gif_open(&req.path, size, &|| peek_job().gen == gen && mine()) else { return };
    let mut due = Instant::now();
    let mut played = false;
    while let Some((p, stay)) = g.step() {
        let mut j = peek_job();
        loop {
            if j.gen != gen || !mine() {
                return;
            }
            let left = due.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            // a zoom wakes it too: it waits on for what is left. At most a second at a time: closing the popup
            // wakes nobody, and mine() is the sign of life
            j = PEEK_WAKE.wait_timeout(j, left.min(Duration::from_secs(1))).unwrap_or_else(|e| e.into_inner()).0;
        }
        if !j.swap_pic(gen, p) {
            return;
        }
        drop(j);
        played = true;
        _ = PostMessageW(Some(HWND(req.hwnd as _)), WM_PEEK_DONE, WPARAM(gen), LPARAM(1));
        // from the time it was due, so making a frame doesn't slow it down; one too slow to make is not caught up
        due = (due + stay).max(Instant::now());
    }
    // a frame that can't be read: the last one stays, and a waiting zoom doesn't put the first one over it
    let mut j = peek_job();
    if played && j.gen == gen {
        j.zoom = None;
    }
}

// Nine scenes of the video in place of its one thumbnail (size), once it has been looked at for a moment. The
// thumbnail stays when they can't all be made, and under Windows' energy saver.
unsafe fn video_sheet(gen: usize, req: &PeekReq, size: (i32, i32), mine: &dyn Fn() -> bool) {
    let mut ps = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
    if windows::Win32::System::Power::GetSystemPowerStatus(&mut ps).is_ok() && ps.SystemStatusFlag == 1 {
        return;
    }
    let due = Instant::now() + Duration::from_millis(300); // stepping through files quickly starts nothing
    let mut j = peek_job();
    loop {
        if j.gen != gen || !mine() {
            return;
        }
        let left = due.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        j = PEEK_WAKE.wait_timeout(j, left).unwrap_or_else(|e| e.into_inner()).0;
    }
    drop(j);
    let Some(p) = video_scenes(req, size, &|| peek_job().gen == gen && mine()) else { return };
    let up = {
        let mut j = peek_job();
        let up = mine() && j.swap_pic(gen, p);
        if up {
            j.sheet = true;
        }
        up
    };
    if up {
        _ = PostMessageW(Some(HWND(req.hwnd as _)), WM_PEEK_DONE, WPARAM(gen), LPARAM(1));
    }
}

unsafe fn sharpen(seq: u64, z: Sharp, req: &PeekReq, mine: &dyn Fn() -> bool) {
    let doc = if z.pdf { pdf_open(&req.path).ok() } else { None };
    for &i in &z.pages {
        let current = |j: &PeekJob| j.gen == z.gen && j.zseq == seq && !j.sheet && mine();
        if !current(&peek_job()) {
            return;
        }
        let p = match &doc {
            Some(d) => pdf_page(d, i, z.w, z.h),
            None if is_svg(&req.path) => svg_pic(&req.path, z.w, z.h),
            None => shell_pic(&req.path, z.w, z.h, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY),
        };
        let Some(p) = p else { return };
        let mut j = peek_job();
        if !current(&j) {
            return;
        }
        j.sharp.retain(|(k, _)| *k != i);
        j.sharp.push((i, p));
        drop(j);
        _ = PostMessageW(Some(HWND(req.hwnd as _)), WM_PEEK_DONE, WPARAM(z.gen), LPARAM(0));
    }
}

// Photos come back with every alpha byte 0: make them opaque. Icons come back with straight alpha (a colour
// brighter than its alpha says so), which AlphaBlend would draw as a dirty fringe: premultiply those.
pub(crate) fn fix_alpha(bgra: &mut [u8]) {
    if bgra.chunks_exact(4).all(|p| p[3] == 0) {
        bgra.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    } else if bgra.chunks_exact(4).any(|p| p[0].max(p[1]).max(p[2]) > p[3]) {
        for p in bgra.chunks_exact_mut(4) {
            let a = p[3] as u32;
            for c in &mut p[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
}

// The popup is laid out like the main window: the frame colour around, content on a plate.
pub(crate) struct PeekGeo {
    pub(crate) icon: RECT,  // file icon in the header
    pub(crate) title: RECT, // name, then the facts
    pub(crate) close: RECT,
    pub(crate) speak: RECT, // read aloud / stop: drawn and pressed only where there is text (can_say)
    pub(crate) stage: RECT, // pictures and pages sit here; everything else on a plate filling it
    pub(crate) inner: RECT, // the plate's content box
    pub(crate) prev: RECT,  // ‹ and › in the side margins
    pub(crate) next: RECT,
}

fn plate_inner(stage: RECT, dpi: i32) -> RECT {
    let pad = 20 * dpi / 96;
    RECT { left: stage.left + pad, top: stage.top + pad, right: stage.right - pad, bottom: stage.bottom - pad }
}

pub(crate) fn peek_geo(rc: RECT, dpi: i32) -> PeekGeo {
    let s = |v: i32| v * dpi / 96;
    let (head, side, b, ic) = (s(48), s(56), s(32), s(16));
    let close = RECT { left: rc.right - s(12) - b, top: (head - b) / 2, right: rc.right - s(12), bottom: (head + b) / 2 };
    let icon = RECT { left: side, top: (head - ic) / 2, right: side + ic, bottom: (head + ic) / 2 };
    let speak = RECT { left: close.left - s(4) - b, right: close.left - s(4), ..close };
    let title = RECT { left: icon.right + s(10), top: 0, right: speak.left - s(12), bottom: head };
    let stage = RECT { left: side, top: head, right: rc.right - side, bottom: rc.bottom - s(24) };
    let inner = plate_inner(stage, dpi);
    let mid = (stage.top + stage.bottom) / 2;
    let arrow = |x: i32| RECT { left: x, top: mid - b / 2, right: x + b, bottom: mid + b / 2 };
    PeekGeo { icon, title, close, speak, stage, inner, prev: arrow((side - b) / 2), next: arrow(rc.right - side + (side - b) / 2) }
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub(crate) enum Hot {
    #[default]
    None,
    Prev,
    Next,
    Close,
    Speak,
}

pub(crate) fn peek_hit(g: &PeekGeo, x: i32, y: i32) -> Hot {
    match () {
        _ if inside(g.close, x, y) => Hot::Close,
        _ if inside(g.speak, x, y) => Hot::Speak,
        _ if inside(g.prev, x, y) => Hot::Prev,
        _ if inside(g.next, x, y) => Hot::Next,
        _ => Hot::None,
    }
}

unsafe fn geo_of(h: HWND) -> PeekGeo {
    let mut rc = RECT::default();
    _ = GetClientRect(h, &mut rc);
    peek_geo(rc, app(|a| a.dpi))
}

// UI-thread state of the open preview: scroll position, laid-out text, the hosted handler.
#[derive(Default)]
pub(crate) struct PeekView {
    pub(crate) y: i32, // scrolled down, px
    pub(crate) x: i32, // scrolled right (tables, code), px
    pub(crate) to_end: bool, // a file's end was asked for: the next text painted starts at its bottom
    pub(crate) max_y: i32, // how far it can scroll down, from the last paint; 0 = it all fits
    pub(crate) edge_at: Option<Instant>, // the wheel reached the top / bottom then
    pub(crate) wheel: i32, // wheel delta toward the next file step (120 a notch)
    pub(crate) layout: Option<(usize, i32, Vec<Line>, i32, bool)>, // (gen, width, lines, total height, more lines than TEXT_LINES)
    pub(crate) fonts: Option<(i32, [HFONT; 4])>,              // (dpi, [mono, bold, h1, h2])
    pub(crate) text: i32, // text size steps from 100 % (0), see text_pct; kept for the next file and the next preview
    pub(crate) body: Option<(i32, BodyFont)>, // (dpi, the content's fonts at a text size other than 100 %)
    pub(crate) total: i32, // content height at the last paint, px (0: none yet)
    pub(crate) hosted: Option<usize>, // generation a preview handler is showing
    pub(crate) host_win: Option<HWND>, // the picture area's child window the handler draws in
    pub(crate) hover: bool,            // the mouse is over the popup: ‹ › show
    pub(crate) hot: Hot,
    pub(crate) canvas: Canvas,         // what the last paint showed, for zoom, pan and the bars
    pub(crate) content: (i32, i32),    // its size at this zoom, or the text's (width 0: not measured), px
    pub(crate) page: (i32, i32),       // the area it scrolls in, px; both 0: nothing of Grids' own to scroll
    pub(crate) pin: i32,               // height of a table's first row when it stays on top, px (0: nothing does)
    pub(crate) zoom: i32,              // zoom steps from fit (0), see zoom_k
    pub(crate) zwheel: i32,            // Ctrl+wheel delta toward the next step
    pub(crate) zwant: Option<Sharp>,   // sharper pictures this zoom would like (from the last paint)
    pub(crate) zsent: Option<Sharp>,   // ... and the ones asked for
    pub(crate) drag: Option<Drag>,
    pub(crate) rename: Option<(HWND, Option<&'static str>)>, // the name box in the header, its complaint
    pub(crate) reader: Option<HWND>, // Tab's read-only box over the content, see open_reader
    pub(crate) find: Option<Find>, // Ctrl+F's box in the header, over the reader
    pub(crate) found: String, // the last word typed in it; kept for the next file and the next preview
    pub(crate) busy: bool, // the shell's own dialogs are up: going inactive doesn't close the preview
    pub(crate) settle: i32, // timer ticks waited for the shell's progress window to go
    pub(crate) said: Option<String>, // what a screen reader was last told for the item shown (None: a new item)
    pub(crate) back: bool,   // the last step went to the previous file: that side is made ahead first
    pub(crate) ahead: usize, // generation whose neighbours were asked for
    pub(crate) note: Option<String>, // why nothing is read aloud: in the header in place of the facts, for a moment
    pub(crate) picking: bool, // Insert / Ctrl+Space was used: moving on keeps the pane's selection, which is the picks
    pub(crate) from: Option<Finder>, // opened on a finder's result: it goes through that list, not the pane's
}

/// The finder whose results F3 was pressed in. Its popup owns the preview, and its list keeps the row chosen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Finder {
    Grep, // Alt+F7
    Everything,
}

impl Finder {
    // its popup, the box typed in
    fn windows(self) -> (HWND, HWND) {
        match self {
            Finder::Grep => gr_windows(),
            Finder::Everything => ev_windows(),
        }
    }

    // the file of the row chosen; None: no row, a drive, or a list that isn't the typed text's
    unsafe fn path(self) -> Option<String> {
        match self {
            Finder::Grep => gr_found(),
            Finder::Everything => ev_found(),
        }
    }

    // the row chosen, and how many there are
    unsafe fn row(self) -> (Option<usize>, usize) {
        match self {
            Finder::Grep => gr_row(),
            Finder::Everything => ev_row(),
        }
    }
}

fn finder() -> Option<Finder> {
    view(|v| v.from)
}

/// The next (prev: previous) of a finder's `n` rows that `shows` says has a file to show; None at either end.
pub(crate) fn found_step(cur: Option<usize>, n: usize, prev: bool, shows: impl Fn(usize) -> bool) -> Option<usize> {
    let cur = cur?;
    if prev { (0..cur.min(n)).rev().find(|&k| shows(k)) } else { (cur + 1..n).find(|&k| shows(k)) }
}

/// Whether a key of the preview is off: on a finder's result, those that act on the pane's own selection.
pub(crate) fn key_off(from: Option<Finder>, vk: VIRTUAL_KEY, ctrl: bool) -> bool {
    from.is_some() && (matches!(vk, VK_INSERT | VK_DELETE | VK_F2) || vk == VK_SPACE && ctrl)
}

/// Whether a finder's popup closes as it goes inactive: `to` is the window activated (0: another app's), and only
/// its own preview (0: none) leaves it open.
pub(crate) fn finder_closes(to: isize, preview: isize) -> bool {
    preview == 0 || to != preview
}

/// Ctrl+F in the preview: the box, the reader's text and where the word typed is in it (UTF-16 units).
pub(crate) struct Find {
    edit: HWND,
    text: String,
    part: Part,
    from: usize, // typing looks from here on: the caret when the box opened, then the match last gone to
    hits: Vec<(usize, usize)>,
    at: Option<usize>, // the one of hits selected
    typed: bool,
}

/// What a screen reader says for the file on screen: its name first (so held arrows say what differs first),
/// then what the popup is and the header's own facts; an online-only card adds how to fetch it.
pub(crate) fn peek_speech(name: &str, meta: &[String], cloud: bool, ko: bool) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if !name.is_empty() {
        parts.push(name);
    }
    parts.push(if ko { "미리보기" } else { "Preview" });
    parts.extend(meta.iter().map(String::as_str).filter(|m| !m.is_empty()));
    if cloud {
        parts.push(if ko { "Enter로 내려받기" } else { "Enter: download" });
    }
    parts.join(", ")
}

/// Whether Insert / Ctrl+Space selects the file shown (false: deselects it). The first press always selects when at
/// most one is selected: that one got selected by moving to it, not by hand.
pub(crate) fn pick_to(picking: bool, selected: bool, count: i32) -> bool {
    (!picking && count <= 1) || !selected
}

/// What a screen reader says for a pick that stays on its file: which way it went and how many are selected now.
pub(crate) fn pick_speech(on: bool, n: u32, ko: bool) -> String {
    match (ko, on) {
        (true, true) => format!("선택함, {n}개"),
        (true, false) => format!("선택 해제, {n}개"),
        (false, true) => format!("Selected, {n} in all"),
        (false, false) => format!("Deselected, {n} in all"),
    }
}

/// SelectItem's flags for the file the preview moves to: it alone selected, or while picking its own state kept.
pub(crate) fn move_flags(keep: Option<bool>) -> u32 {
    match keep {
        Some(sel) => ins_flags(false, sel).1,
        None => (SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0 | SVSI_ENSUREVISIBLE.0 | SVSI_FOCUSED.0) as u32,
    }
}

/// The content's fonts at the chosen text size; the header keeps the app's own.
#[derive(Clone, Copy)]
pub(crate) struct BodyFont {
    base: HFONT,
    styled: [HFONT; 4], // as PeekView::fonts
    fh: i32,            // line height of base, px
    pct: i32,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub(crate) enum Canvas {
    #[default]
    None,
    Pic,
    Pages,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Drag {
    Pan { at: POINT, x: i32, y: i32 }, // where the press was, the scroll then
    Bar { vertical: bool, grab: i32 }, // grab: press point within the thumb
}

thread_local! {
    pub(crate) static VIEW: RefCell<PeekView> = RefCell::new(PeekView::default());
}

fn view<R>(f: impl FnOnce(&mut PeekView) -> R) -> R {
    VIEW.with(|v| f(&mut v.borrow_mut()))
}

// The popup, over the middle of the main window whoever owns it.
unsafe fn make_peek(owner: HWND) -> Option<HWND> {
    let (main, dpi) = app(|a| (a.main, a.dpi));
    let s = |v: i32| v * dpi / 96;
    let mut rc = RECT::default();
    _ = GetClientRect(main, &mut rc);
    let (w, h) = ((rc.right * 86 / 100).min(s(1120)), (rc.bottom * 88 / 100).min(s(860)));
    let mut pt = POINT { x: (rc.right - w) / 2, y: (rc.bottom - h) / 2 };
    _ = ClientToScreen(main, &mut pt);
    // shown by the caller, once a screen reader has its name: the first focus already says what it is
    let style = WS_POPUP | WS_CLIPCHILDREN;
    let h = CreateWindowExW(WS_EX_TOOLWINDOW, w!("GridsPeek"), w!(""), style, pt.x, pt.y, w, h, Some(owner), None, None, None).ok()?;
    popup_chrome(h);
    Some(h)
}

/// F3 in a finder: the preview over its popup, on the row chosen. Only the path is used, never a shell item: a file
/// on a NAS that is off keeps the worker waiting, not the window.
pub(crate) unsafe fn peek_found(from: Finder) {
    if !app(|a| a.peek).0.is_null() {
        return;
    }
    let Some(path) = from.path() else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let Some(h) = make_peek(from.windows().0) else { return };
    app(|a| (a.peek, a.peek_pane) = (h, a.s.active));
    view(|v| v.from = Some(from));
    if from == Finder::Grep {
        let word = gr_word();
        view(|v| v.found = word); // Ctrl+F goes straight to what was searched for
    }
    show_found_file(path);
    a11y_role(h, ROLE_SYSTEM_DIALOG);
    a11y_desc(h, Some(tr("↑/↓: previous/next result · Enter: show it in its folder · Tab: read and copy the text · Ctrl+F: find in the text · Ctrl+R: read aloud, stop · Ctrl+U: an SVG as code or picture · Esc: back to the results", "↑/↓: 이전·다음 결과 · Enter: 그 폴더에서 보기 · Tab: 글 읽기·복사 · Ctrl+F: 글에서 찾기 · Ctrl+R: 소리 내어 읽기·중지 · Ctrl+U: SVG를 코드·그림으로 · Esc: 결과 목록으로")));
    _ = ShowWindow(h, SW_SHOW);
}

unsafe fn show_found_file(path: String) {
    let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    show_path(name, Some(path), false);
}

pub(crate) unsafe fn open_peek(i: usize) {
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    let (main, open) = app(|a| (a.main, a.peek));
    if !open.0.is_null() {
        return;
    }
    if fv.GetFocusedItem().unwrap_or(-1) < 0 {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let Some(h) = make_peek(main) else { return };
    app(|a| (a.peek, a.peek_pane) = (h, i));
    load_peek(false);
    // the keys, read on opening only: show_path takes them off for the next file
    a11y_role(h, ROLE_SYSTEM_DIALOG);
    a11y_desc(h, Some(tr("←/→: previous/next file · Insert: select and go on · Tab: read and copy the text · Ctrl+F: find in the text · Ctrl+R: read aloud, stop · Ctrl+U: an SVG as code or picture · Esc: close · F2: rename · Del: Recycle Bin", "←/→: 이전·다음 파일 · Insert: 고르고 다음으로 · Tab: 글 읽기·복사 · Ctrl+F: 글에서 찾기 · Ctrl+R: 소리 내어 읽기·중지 · Ctrl+U: SVG를 코드·그림으로 · Esc: 닫기 · F2: 이름 바꾸기 · Del: 휴지통")));
    _ = ShowWindow(h, SW_SHOW);
}

// Asks the worker for the pane's focused item at the picture area's size. plain: skip the preview handler.
pub(crate) unsafe fn load_peek(plain: bool) {
    let Some(fv) = view_of::<IFolderView2>(app(|a| a.peek_pane)) else { return };
    show_item(fv.GetItem::<IShellItem>(fv.GetFocusedItem().unwrap_or(-1)).ok(), plain);
}

unsafe fn show_item(it: Option<IShellItem>, plain: bool) {
    let name = it.as_ref().and_then(|it| it.GetDisplayName(SIGDN_NORMALDISPLAY).ok()).map(|p| pwstr(p)).unwrap_or_default();
    show_path(name, it.and_then(|it| item_path(&it)), plain);
}

// A new item never carries the download asked for the last one: an online-only file shows its card again.
unsafe fn show_path(name: String, path: Option<String>, plain: bool) {
    let h = app(|a| {
        a.peek_name = name.clone();
        a.peek
    });
    // quietly the new name, so the focus coming back after a step doesn't read the last file; the facts are said
    // with it once they come (say_peek). The keys were for opening only.
    a11y_name(h, Some(&peek_speech(&name, &[], false, KO.load(Ordering::Relaxed))));
    if IsWindowVisible(h).as_bool() {
        a11y_desc(h, None);
    }
    view(|v| v.said = None);
    ask(path.map(|path| PeekReq { path, w: 0, h: 0, hwnd: 0, plain, fetch: false, tail: false }));
}

unsafe fn item_path(it: &IShellItem) -> Option<String> {
    it.GetDisplayName(SIGDN_FILESYSPATH).or_else(|_| it.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)).ok().map(|p| pwstr(p))
}

// The item on screen asked for again, not the pane's focused one: plain when its preview handler failed,
// fetched on Enter at its online-only card. A download already agreed to stays agreed.
unsafe fn ask_again(plain: bool, fetch: bool) {
    let req = peek_job().req.clone();
    if let Some(r) = req {
        ask(Some(PeekReq { plain: r.plain || plain, fetch: r.fetch || fetch, ..r }));
    }
}

/// What Ctrl+U goes to from the SVG shown: its code (true) or its picture. None: no SVG, or one that can't be drawn.
pub(crate) fn svg_other(r: &PeekReq, body: &Body) -> Option<bool> {
    match body {
        _ if !is_svg(&r.path) => None,
        Body::Pic(_) if !r.plain => Some(true),
        Body::Text { .. } if r.plain => Some(false),
        _ => None,
    }
}

// Ctrl+U, a browser's "view source". For the file shown only: the next one starts with its picture.
unsafe fn flip_svg() {
    let req = {
        let j = peek_job();
        j.req.as_ref().zip(j.done.as_ref()).and_then(|(r, d)| svg_other(r, &d.body).map(|plain| PeekReq { plain, tail: false, ..r.clone() }))
    };
    if req.is_some() {
        ask(req);
    }
}

// End on a text of which only the front is shown: the file's end, and there again: read anew, with the lines added
// since. Home there: back to the front. false: nothing to read for it, the key only scrolls.
unsafe fn jump_peek(end: bool) -> bool {
    let req = {
        let j = peek_job();
        let go = |r: &PeekReq| match j.done.as_ref().map(|d| &d.body) {
            Some(Body::Text { kind: TextKind::Tail { .. }, .. }) => true,
            // the line limit as laid out, so End does what the note under the text says
            Some(Body::Text { cut, .. }) => end && has_tail(&r.path) && (*cut || view(|v| v.layout.as_ref().is_some_and(|l| l.4))),
            Some(_) => false,
            None => !end && r.tail, // still loading
        };
        j.req.clone().filter(go)
    };
    let Some(r) = req else { return false };
    ask(Some(PeekReq { tail: end, ..r }));
    view(|v| v.to_end = end);
    true
}

// From a clean view, at the picture area's size; None: nothing to show but an empty card.
unsafe fn ask(req: Option<PeekReq>) {
    let (h, dpi) = app(|a| (a.peek, a.dpi));
    close_reader(); // it holds the last file's words
    speak_stop();
    unload_handler();
    view(|v| {
        (v.y, v.x, v.layout, v.max_y, v.total, v.edge_at, v.wheel) = (0, 0, None, 0, 0, None, 0);
        (v.zoom, v.zwheel, v.zwant, v.zsent, v.drag) = (0, 0, None, None, None);
        (v.content, v.page, v.pin, v.to_end, v.note) = ((0, 0), (0, 0), 0, false, None);
    });
    let mut rc = RECT::default();
    _ = GetClientRect(h, &mut rc);
    let st = peek_geo(rc, dpi).stage;
    match req {
        Some(r) => want_peek(Some(PeekReq { w: st.right - st.left, h: st.bottom - st.top, hwnd: h.0 as isize, ..r })),
        None => {
            let gen = {
                let mut j = peek_job();
                j.want(None);
                j.done = Some(Peeked { body: Body::Card { icon: None, rows: Vec::new() }, icon: -1, meta: Vec::new(), cloud: false });
                j.gen
            };
            // no worker to say it's done: the popup tells itself, so a screen reader still hears the name
            _ = PostMessageW(Some(h), WM_PEEK_DONE, WPARAM(gen), LPARAM(0));
        }
    }
    _ = InvalidateRect(Some(h), None, false);
}

// The item next to `cur` in the view's own order: only a real neighbour (S_OK, in range).
unsafe fn beside(fv: &IFolderView2, cur: i32, prev: bool) -> Option<i32> {
    let mut k = -1;
    let hr = (Interface::vtable(fv).GetVisibleItem)(Interface::as_raw(fv), cur, prev.into(), &mut k);
    (hr == S_OK && (0..fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0)).contains(&k)).then_some(k)
}

/// Whether a neighbour of `cur` is made ahead: a still picture on the same drive or share.
pub(crate) fn worth_ahead(cur: &str, path: &str) -> bool {
    still_pic(path) && vol_key(path) == vol_key(cur)
}

// A picture is up: the ones a step away are asked for, once per item, the way the user goes first. Not under Windows
// energy saver (as net_tick last read it), nor on a finder's result: its neighbours aren't the pane's.
unsafe fn look_ahead(gen: usize) {
    if finder().is_some() {
        return;
    }
    let cur = {
        let j = peek_job();
        match (&j.done, &j.req) {
            (Some(Peeked { body: Body::Pic(_), .. }), Some(r)) if j.gen == gen => r.path.clone(),
            _ => return,
        }
    };
    if view(|v| std::mem::replace(&mut v.ahead, gen)) == gen || app(|a| a.saver) == Some(true) {
        return;
    }
    let Some(fv) = view_of::<IFolderView2>(app(|a| a.peek_pane)) else { return };
    let (at, back) = (fv.GetFocusedItem().unwrap_or(-1), view(|v| v.back));
    let path = |prev| item_path(&fv.GetItem::<IShellItem>(beside(&fv, at, prev)?).ok()?);
    let paths = [back, !back].into_iter().filter_map(path).filter(|p| worth_ahead(&cur, p)).collect();
    peek_job().look_ahead(gen, paths);
    PEEK_WAKE.notify_one();
}

// Next / previous in the view's own order. Only a real neighbour (S_OK, in range) that got selected moves it
// (while picking: that got the focus, its selection as it was). Whether it moved.
pub(crate) unsafe fn step_peek(prev: bool) -> bool {
    if let Some(f) = finder() {
        return step_found(f, prev);
    }
    close_rename();
    let Some(fv) = view_of::<IFolderView2>(app(|a| a.peek_pane)) else { return false };
    let cur = fv.GetFocusedItem().unwrap_or(-1);
    let flags = |next| if view(|v| v.picking) { is_selected(&fv, next).map(|s| move_flags(Some(s))) } else { Some(move_flags(None)) };
    let moved = beside(&fv, cur, prev).is_some_and(|next| flags(next).is_some_and(|f| fv.SelectItem(next, f).is_ok()));
    if moved {
        view(|v| v.back = prev);
        load_peek(false);
    }
    refocus();
    moved
}

// The same in a finder's list: its chosen row moves, and stays at either end.
unsafe fn step_found(f: Finder, prev: bool) -> bool {
    let (cur, n) = f.row();
    if cur.is_none() {
        _ = MessageBeep(MB_ICONWARNING);
        return false;
    }
    let next = match f {
        Finder::Grep => found_step(cur, n, prev, |_| true),
        Finder::Everything => found_step(cur, n, prev, ev_shows),
    };
    let Some(k) = next else { return false };
    match f {
        Finder::Grep => gr_pick(k),
        Finder::Everything => ev_pick(k),
    }
    let Some(path) = f.path() else { return false };
    show_found_file(path);
    true
}

// Insert (go_on: then the next file) and Ctrl+Space: the file shown in or out of the pane's selection. Never one that
// isn't on screen: after a rename or a change from outside the pane's focus may be on another file for a moment.
unsafe fn pick_peek(h: HWND, go_on: bool) {
    let Some(fv) = view_of::<IFolderView2>(app(|a| a.peek_pane)) else { return };
    let cur = fv.GetFocusedItem().unwrap_or(-1);
    let path = fv.GetItem::<IShellItem>(cur).ok().and_then(|it| item_path(&it));
    let to = is_selected(&fv, cur)
        .filter(|_| path.is_some() && path == shown_path())
        .map(|sel| pick_to(view(|v| v.picking), sel, fv.ItemCount(SVGIO_SELECTION).unwrap_or(0)));
    if !to.is_some_and(|on| fv.SelectItem(cur, ins_flags(!on, false).0).is_ok()) {
        _ = MessageBeep(MB_ICONWARNING);
        return refocus();
    }
    view(|v| v.picking = true);
    if go_on && step_peek(false) {
        return;
    }
    refocus();
    _ = InvalidateRect(Some(h), None, false);
    // the file's own words now end the other way: kept in step, or its next WM_PEEK_DONE would read them all again
    let gen = peek_job().gen;
    if view(|v| v.said.is_some()) {
        let speech = shown_speech(gen);
        view(|v| v.said = speech);
    }
    if let Some((on, n)) = picked_now() {
        a11y_say(h, &pick_speech(on, n, KO.load(Ordering::Relaxed)), true);
    }
}

// While picking: whether the file shown is selected, and how many are. Asks the view: not under app() or the job's lock.
unsafe fn picked_now() -> Option<(bool, u32)> {
    if !view(|v| v.picking) {
        return None;
    }
    let fv = view_of::<IFolderView2>(app(|a| a.peek_pane))?;
    let on = is_selected(&fv, fv.GetFocusedItem().unwrap_or(-1)).unwrap_or(false);
    Some((on, fv.ItemCount(SVGIO_SELECTION).unwrap_or(0).max(0) as u32))
}

// The words for the file shown, its text size after them unless 100 %, "Selected" while it is picked; None until it
// has come.
unsafe fn shown_speech(gen: usize) -> Option<String> {
    let (mut meta, cloud, what) = {
        let j = peek_job();
        let d = j.done.as_ref().filter(|_| j.gen == gen)?;
        (d.meta.clone(), d.cloud, zoom_of(Some(&d.body)))
    };
    let (name, ko) = (app(|a| a.peek_name.clone()), KO.load(Ordering::Relaxed));
    let pct = view(|v| text_pct(v.text));
    if what == ZoomOf::Text && pct != 100 {
        meta.push(text_note(pct, ko));
    }
    let mut speech = peek_speech(&name, &meta, cloud, ko);
    if picked_now().is_some_and(|p| p.0) {
        speech += if ko { ", 선택됨" } else { ", Selected" };
    }
    Some(speech)
}

// The item's name and facts said out loud, once each time they change: a new file, or the card after Enter's
// download. More PDF pages, sharper pictures and the plain retry come back with the same words and stay quiet.
unsafe fn say_peek(h: HWND, gen: usize) {
    let Some(speech) = shown_speech(gen) else { return };
    let new = view(|v| {
        let new = v.said.as_ref() != Some(&speech);
        if new {
            v.said = Some(speech.clone());
        }
        new
    });
    // outside the lock and app(): the reader may call straight back in
    if new {
        a11y_say(h, &speech, true);
    }
}

// Selecting puts the focus in the list; the preview stays open and keeps the keys, like Quick Look.
unsafe fn refocus() {
    let h = app(|a| a.peek);
    if !h.0.is_null() && GetActiveWindow() != h {
        _ = SetActiveWindow(h);
        _ = SetFocus(Some(h));
    }
}

pub(crate) unsafe fn close_peek(h: HWND) {
    if let Some(f) = finder() {
        // first: its popup takes the activation back, and its box the keys
        _ = SetFocus(Some(f.windows().1));
        _ = DestroyWindow(h);
        return;
    }
    let i = app(|a| a.peek_pane);
    _ = DestroyWindow(h);
    focus_view(i);
}

// Enter on a finder's result: as Enter in the finder itself. Only to the file shown: a search that started again
// behind the preview has another row chosen, or none.
unsafe fn go_found(h: HWND, f: Finder) {
    app(|a| a.held = Some(VK_RETURN.0)); // its repeats must not open the file in the list after
    let row = f.row().0.filter(|_| f.path() == shown_path());
    close_peek(h);
    match (f, row) {
        (_, None) => _ = MessageBeep(MB_ICONWARNING),
        (Finder::Grep, Some(k)) => gr_go(k),
        (Finder::Everything, k) => ev_open(k, false),
    }
}

/// The path shown when it is a finder's result: what the preview reads then has nothing to do with its pane.
pub(crate) fn found_path() -> Option<String> {
    finder().and_then(|_| shown_path())
}

/// Closes the preview, and with it the finder's popup it was opened from.
pub(crate) unsafe fn close_peek_all(h: HWND) {
    let from = finder();
    close_peek(h);
    match from {
        Some(Finder::Grep) => gr_close(true),
        Some(Finder::Everything) => ev_close(true),
        None => {}
    }
}

// ---------- Del and F2 on the file shown ----------

// The shell does it, as Explorer would: its prompts, the Recycle Bin, undo. Its dialogs run a modal loop and
// take the activation; busy keeps that from closing the preview. false = failed or cancelled.
unsafe fn shell_op(h: HWND, path: &str, flags: FILEOPERATION_FLAGS, add: impl FnOnce(&IFileOperation, &IShellItem) -> Result<()>) -> bool {
    view(|v| v.busy = true);
    let done = (|| -> Result<bool> {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        op.SetOwnerWindow(h)?;
        op.SetOperationFlags(flags)?;
        add(&op, &SHCreateItemFromParsingName(&HSTRING::from(path), None)?)?;
        op.PerformOperations()?;
        Ok(!op.GetAnyOperationsAborted()?.as_bool())
    })()
    .unwrap_or(false);
    if IsWindow(Some(h)).as_bool() {
        _ = SetTimer(Some(h), SETTLE_TIMER, 100, None);
    } else {
        view(|v| v.busy = false);
    }
    done
}

const SETTLE_TIMER: usize = 2;

// The shell's progress window stays up a moment after the operation and has the activation: once it has gone,
// the preview takes it back, or closes if another app has it now.
unsafe fn settle(h: HWND) {
    let fg = GetForegroundWindow();
    if is_progress_window(fg) && view(|v| (v.settle < 50).then(|| v.settle += 1)).is_some() {
        return;
    }
    _ = KillTimer(Some(h), SETTLE_TIMER);
    view(|v| (v.busy, v.settle) = (false, 0));
    let mut pid = 0;
    GetWindowThreadProcessId(fg, Some(&mut pid));
    if fg.0.is_null() || pid == windows::Win32::System::Threading::GetCurrentProcessId() {
        _ = SetForegroundWindow(h);
        refocus();
    } else {
        _ = DestroyWindow(h);
    }
}

fn shown_path() -> Option<String> {
    peek_job().req.as_ref().map(|r| r.path.clone())
}

// Del: to the Recycle Bin (Shift+Del: for good), then the next file in the pane, or the previous, or closed.
unsafe fn delete_peek(h: HWND, permanent: bool) {
    close_rename();
    let i = app(|a| a.peek_pane);
    let (Some(path), Some(fv), Some(sv)) = (shown_path(), view_of::<IFolderView2>(i), view_of::<IShellView>(i)) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    // the neighbour by its ID, not its position: the list may or may not have dropped the deleted one yet
    let cur = fv.GetFocusedItem().unwrap_or(-1);
    let near = |prev: bool| beside(&fv, cur, prev).and_then(|k| fv.Item(k).ok());
    let next = near(false).or_else(|| near(true));
    // while picking the neighbour stays picked or not, and so do the others
    let keep = next.filter(|_| view(|v| v.picking)).map(|p| fv.GetSelectionState(p).is_ok_and(|s| s & SVSI_SELECT.0 as u32 != 0));
    // a hosted handler may hold the file open
    let hosted = view(|v| v.host_win.is_some());
    unload_handler();
    let flags = if permanent { FOF_WANTNUKEWARNING } else { FOF_ALLOWUNDO | FOF_WANTNUKEWARNING };
    let gone = shell_op(h, &path, flags, |op, it| op.DeleteItem(it, None)) && !Path::new(&path).exists();
    match next {
        _ if !IsWindow(Some(h)).as_bool() => {}
        Some(pidl) if gone => {
            _ = sv.SelectItem(pidl, move_flags(keep));
            load_peek(false);
        }
        None if gone => return close_peek(h),
        _ if hosted => load_peek(false),
        _ => {}
    }
    if let Some(pidl) = next {
        CoTaskMemFree(Some(pidl as _));
    }
    refocus();
    _ = SetFocus(Some(h));
}

/// Why Windows won't take this as a file name, None = fine. Clashes are checked against the folder.
pub(crate) fn name_problem(name: &str) -> Option<&'static str> {
    let device = crate::rename_rules::reserved_name(name);
    match () {
        _ if name.trim().is_empty() => Some(tr("Type a name", "이름을 입력하세요")),
        _ if name.chars().any(|c| c < ' ' || c == '\u{7F}' || r#"\/:*?"<>|"#.contains(c)) => Some(tr(r#"A name can't contain \ / : * ? " < > |"#, r#"이름에 \ / : * ? " < > | 는 쓸 수 없습니다"#)),
        _ if name.ends_with(['.', ' ']) => Some(tr("A name can't end with a dot or a space", "이름은 점이나 공백으로 끝날 수 없습니다")),
        _ if device => Some(tr("Windows keeps this name for itself", "Windows가 예약한 이름입니다")),
        _ if name.encode_utf16().count() > 255 => Some(tr("The name is too long", "이름이 너무 깁니다")),
        _ => None,
    }
}

/// The part F2 selects: the name without its extension (all of it for folders and dot files), in UTF-16 units.
pub(crate) fn stem_len(name: &str, dir: bool) -> usize {
    let stem = match name.rfind('.') {
        Some(k) if k > 0 && !dir => &name[..k],
        _ => name,
    };
    stem.encode_utf16().count()
}

// The name box sits where the name is drawn, on a field like the address bar's.
fn rename_rects(title: RECT, fh: i32, dpi: i32) -> (RECT, RECT) {
    let s = |v: i32| v * dpi / 96;
    let mid = (title.top + title.bottom) / 2;
    let field = RECT { left: title.left - s(6), top: mid - fh / 2 - s(5), right: title.left + (title.right - title.left) * 55 / 100, bottom: mid + fh / 2 + s(5) };
    (field, RECT { left: field.left + s(6), top: mid - fh / 2, right: field.right - s(6), bottom: mid + fh / 2 + 1 })
}

unsafe fn start_rename(h: HWND) {
    if view(|v| v.rename.is_some()) {
        return;
    }
    let Some(path) = shown_path() else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let p = Path::new(&path);
    let Some(name) = p.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    close_reader();
    let (font, fh, dpi) = app(|a| (a.font, a.fh, a.dpi));
    let (_, r) = rename_rects(geo_of(h).title, fh, dpi);
    let edit = child(h, w!("EDIT"), PCWSTR(HSTRING::from(name.as_str()).as_ptr()), ES_AUTOHSCROLL as u32, WINDOW_EX_STYLE(0), 1, font);
    _ = SetWindowPos(edit, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER);
    SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(stem_len(&name, p.is_dir()) as isize)));
    view(|v| v.rename = Some((edit, None)));
    _ = SetFocus(Some(edit));
    _ = InvalidateRect(Some(h), None, false);
}

pub(crate) unsafe fn close_rename() {
    let Some((edit, _)) = view(|v| v.rename.take()) else { return };
    let h = app(|a| a.peek);
    if GetFocus() == edit {
        _ = SetFocus(Some(h));
    }
    _ = DestroyWindow(edit);
    _ = InvalidateRect(Some(h), None, false);
}

// Enter in the name box: a bad name or a clash only says so and keeps the box; the shell renames the rest.
unsafe fn apply_rename(h: HWND) {
    let (Some((edit, _)), Some(path)) = (view(|v| v.rename), shown_path()) else { return };
    let typed = text_of(edit);
    let name = typed.trim();
    let old = Path::new(&path);
    let to = old.with_file_name(name);
    if Some(name) == old.file_name().and_then(|n| n.to_str()) {
        return close_rename();
    }
    // only a change of case may land on the name that is already there: it is the same file
    let clash = to.exists() && to.to_string_lossy().to_lowercase() != path.to_lowercase();
    let problem = name_problem(name).or_else(|| clash.then(|| tr("Something with this name is already here", "같은 이름이 이미 있습니다")));
    let done = problem.is_none() && {
        let hosted = view(|v| v.host_win.is_some());
        unload_handler();
        let ok = shell_op(h, &path, FOF_ALLOWUNDO | FOFX_ADDUNDORECORD, |op, it| op.RenameItem(it, &HSTRING::from(name), None)) && to.exists();
        if !ok && hosted {
            load_peek(false);
        }
        ok
    };
    if done {
        close_rename();
        // the pane learns it from the shell; the preview goes to the new name now
        show_item(SHCreateItemFromParsingName(&HSTRING::from(to.as_os_str()), None).ok(), false);
        _ = SetFocus(Some(h));
        return;
    }
    _ = MessageBeep(MB_ICONWARNING);
    view(|v| v.rename = Some((edit, Some(problem.unwrap_or(tr("Windows didn't rename it", "이름을 바꾸지 못했습니다"))))));
    _ = SetFocus(Some(edit));
    _ = InvalidateRect(Some(h), None, false);
}

// ---------- Tab: the text shown, to select, copy and read line by line ----------

// shortcut: longer text is cut here, as an edit wraps one endless line slowly; raise it if longer reads are missed
pub(crate) const READ_MAX: usize = 256 * 1024;

// Said in the text itself when it isn't the whole file: after the front, before the end.
const FRONT_ONLY: (&str, &str) = ("… only the first part", "… 앞부분만");
const END_ONLY: (&str, &str) = ("… only the last part", "… 끝부분만");

/// Whether Tab has any words to show, without building them: the header's hint asks on every paint.
pub(crate) fn has_text(body: &Body) -> bool {
    match body {
        Body::Text { text, .. } | Body::Document { text, .. } => !text.is_empty(),
        Body::Table { rows, .. } => rows.iter().flatten().any(|c| !c.is_empty()),
        Body::List { rows, .. } | Body::Card { rows, .. } => rows.iter().any(|(a, b)| !a.is_empty() || !b.is_empty()),
        Body::Pic(_) | Body::Pages { .. } | Body::Handler(_) => false,
    }
}

/// The words of the content shown, for the edit Tab opens; None: a picture, a preview handler's, or empty.
pub(crate) fn read_text(body: &Body, ko: bool) -> Option<String> {
    if !has_text(body) {
        return None;
    }
    let cell = |s: &String| s.replace("\r\n", " ").replace(['\t', '\r', '\n'], " ");
    let pairs = |rows: &[(String, String)]| rows.iter().map(|(a, b)| format!("{}\t{}", cell(a), cell(b))).collect::<Vec<_>>().join("\n");
    let (text, mut cut) = match body {
        Body::Text { text, cut, .. } | Body::Document { text, cut, .. } => (text.clone(), *cut),
        Body::Table { rows, cut, .. } => (rows.iter().map(|r| r.iter().map(cell).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\n"), *cut),
        Body::List { rows, .. } | Body::Card { rows, .. } => (pairs(rows), false),
        Body::Pic(_) | Body::Pages { .. } | Body::Handler(_) => return None,
    };
    let mut text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\0', " ");
    if matches!(body, Body::Text { kind: TextKind::Tail { .. }, .. }) {
        if let Some((at, _)) = text.char_indices().rev().nth(READ_MAX - 1) {
            text.drain(..at);
        }
        text.insert_str(0, &format!("{}\n", if ko { END_ONLY.1 } else { END_ONLY.0 }));
        return Some(text.replace('\n', "\r\n"));
    }
    if let Some((at, _)) = text.char_indices().nth(READ_MAX) {
        text.truncate(at);
        cut = true;
    }
    if cut {
        text += &format!("\n{}", if ko { FRONT_ONLY.1 } else { FRONT_ONLY.0 });
    }
    Some(text.replace('\n', "\r\n"))
}

// Windows' own edit over the content: caret, selection, copy, and what screen readers and Magnifier follow.
// Made here, not by child(): its Ctrl+Backspace would delete from a read-only box too.
unsafe fn open_reader(h: HWND) {
    if let Some(edit) = view(|v| v.reader) {
        _ = SetFocus(Some(edit));
        return;
    }
    // code and tables: fixed-width and not wrapped. Only copied under the lock
    let words = peek_job().done.as_ref().and_then(|d| {
        let wide = matches!(d.body, Body::Table { .. } | Body::Text { kind: TextKind::Code(_) | TextKind::Tail { code: true }, .. });
        read_text(&d.body, KO.load(Ordering::Relaxed)).map(|t| (t, wide))
    });
    let Some((words, wide)) = words else {
        _ = MessageBeep(MB_ICONWARNING);
        return a11y_say(h, tr("No text to select in this preview", "이 미리보기에는 고를 수 있는 글이 없음"), true);
    };
    let (font, dpi, name) = app(|a| (a.font, a.dpi, a.peek_name.clone()));
    let dc = GetDC(Some(h));
    let b = body_fonts(dc, dpi, font);
    ReleaseDC(Some(h), dc);
    let r = geo_of(h).inner;
    // ES_NOHIDESEL: the match shows while Ctrl+F's box has the focus
    let mut style = WS_CHILD | WS_VSCROLL | WINDOW_STYLE((ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | ES_NOHIDESEL) as u32);
    if wide {
        style |= WS_HSCROLL | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
    }
    let Ok(edit) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), w!(""), style, r.left, r.top, r.right - r.left, r.bottom - r.top, Some(h), None, None, None) else {
        return;
    };
    if DARK_ON.load(Ordering::Relaxed) {
        _ = SetWindowTheme(edit, w!("DarkMode_Explorer"), PCWSTR::null()); // dark scrollbars
    }
    // the font first, so the text is wrapped once
    let font = if wide { b.styled[0] } else { b.base };
    SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(0)));
    _ = SetWindowTextW(edit, &HSTRING::from(words));
    a11y_name(edit, Some(&format!("{name}, {}", tr("text", "본문"))));
    a11y_desc(edit, Some(tr("Tab or Esc: back to the preview", "Tab 또는 Esc: 미리보기로 돌아가기")));
    view(|v| v.reader = Some(edit));
    _ = ShowWindow(edit, SW_SHOW);
    _ = SetFocus(Some(edit));
    _ = InvalidateRect(Some(h), None, false);
}

unsafe fn close_reader() {
    let Some(edit) = view(|v| v.reader.take()) else { return };
    let h = app(|a| a.peek);
    let boxes = [Some(edit), view(|v| v.find.take()).map(|f| f.edit)];
    if boxes.contains(&Some(GetFocus())) {
        _ = SetFocus(Some(h));
    }
    for b in boxes.into_iter().flatten() {
        a11y_clear(b);
        _ = DestroyWindow(b);
    }
    _ = InvalidateRect(Some(h), None, false);
}

// ---------- Ctrl+F: find in the text shown ----------

const FIND_ID: i32 = 2; // the name box is 1, the reader 0

/// How much of the file the text is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Part {
    Whole,
    Front,
    End,
}

/// The reader's text as Ctrl+F searches it: read_text's own "only the first / last part" is never a match, and
/// every other place stays where it is.
pub(crate) fn find_text(mut text: String) -> (String, Part) {
    for note in [END_ONLY.0, END_ONLY.1] {
        if text.starts_with(note) {
            text.replace_range(..note.len(), &"\0".repeat(note.encode_utf16().count()));
            return (text, Part::End);
        }
    }
    for note in [FRONT_ONLY.0, FRONT_ONLY.1] {
        if text.ends_with(note) {
            text.truncate(text.len() - note.len());
            return (text, Part::Front);
        }
    }
    (text, Part::Whole)
}

/// The first match at or after `from`, else the first of all.
pub(crate) fn find_first(hits: &[(usize, usize)], from: usize) -> Option<usize> {
    (!hits.is_empty()).then(|| hits.iter().position(|h| h.0 >= from).unwrap_or(0))
}

/// The match after (before) number `at` of `n`, round the ends.
pub(crate) fn find_step(at: usize, n: usize, back: bool) -> usize {
    (at + if back { n - 1 } else { 1 }) % n
}

/// Beside the box: "3/12", or that there is none, and that only a part of the file was searched.
pub(crate) fn find_label(at: Option<usize>, n: usize, part: Part, ko: bool) -> String {
    let count = match at {
        Some(k) => format!("{}/{}{}", group_digits(k as u64 + 1), group_digits(n as u64), if n == FIND_MAX { "+" } else { "" }),
        None => if ko { "없음" } else { "No match" }.into(),
    };
    let part = match (part, ko) {
        (Part::Whole, _) => return count,
        (Part::Front, false) => "only the first part searched",
        (Part::Front, true) => "앞부분만 찾음",
        (Part::End, false) => "only the last part searched",
        (Part::End, true) => "끝부분만 찾음",
    };
    format!("{count}   ·   {part}")
}

/// The line a match is on, for a screen reader: at most 60 units before it and 120 from its start on.
pub(crate) fn find_line(text: &str, at: usize) -> String {
    let lead = at.min(60);
    let u: Vec<u16> = text.encode_utf16().skip(at - lead).take(lead + 120).collect();
    let (before, after) = u.split_at(lead);
    let end = |c: &u16| *c == 13 || *c == 10;
    let from = before.iter().rposition(end).map_or(0, |i| i + 1);
    let to = after.iter().position(end).unwrap_or(after.len());
    String::from_utf16_lossy(&u[from..lead + to]).replace('\t', " ").trim().to_string()
}

// The box where the name is, over Tab's box with the text. The last word comes back selected, its match shown.
// Again while it is open: back to it, looking on from the caret in the text.
unsafe fn start_find(h: HWND) {
    let words = peek_job().done.as_ref().map(|d| has_text(&d.body));
    match words {
        None => return, // still loading
        Some(false) => return note_peek(h, tr("There is no text to search in this preview", "이 미리보기에서는 글을 찾을 수 없음").into()),
        Some(true) => {}
    }
    close_rename();
    // already open: a focus passing through the reader would be read out
    if view(|v| v.find.is_none()) {
        open_reader(h);
    }
    let Some(reader) = view(|v| v.reader) else { return };
    let mut caret = 0u32;
    SendMessageW(reader, EM_GETSEL, Some(WPARAM(&mut caret as *mut u32 as usize)), None);
    let from = caret as usize;
    let open = view(|v| {
        v.note = None;
        v.find.as_mut().map(|f| {
            f.from = from;
            f.edit
        })
    });
    let edit = open.unwrap_or_else(|| {
        let (font, fh, dpi) = app(|a| (a.font, a.fh, a.dpi));
        let (_, r) = rename_rects(geo_of(h).title, fh, dpi);
        let word = Some(view(|v| v.found.clone())).filter(|w| !w.is_empty()).or_else(grep_word).unwrap_or_default();
        let edit = child(h, w!("EDIT"), PCWSTR(HSTRING::from(word).as_ptr()), ES_AUTOHSCROLL as u32, WINDOW_EX_STYLE(0), FIND_ID, font);
        _ = SetWindowPos(edit, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER);
        a11y_name(edit, Some(tr("Find in the text", "글에서 찾기")));
        a11y_desc(edit, Some(tr("Enter: next · Shift+Enter: previous · Esc: to the match in the text", "Enter: 다음 · Shift+Enter: 이전 · Esc: 글의 찾은 자리로")));
        let (text, part) = find_text(text_of(reader));
        view(|v| v.find = Some(Find { edit, text, part, from, hits: Vec::new(), at: None, typed: false }));
        edit
    });
    run_find(h); // a word filled in sends no EN_CHANGE
    SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
    _ = SetFocus(Some(edit));
}

// The word changed: to its first match from where the search began. Quiet when there is none: a Korean syllable
// half typed comes here too.
unsafe fn run_find(h: HWND) {
    let Some(edit) = view(|v| v.find.as_ref().map(|f| f.edit)) else { return };
    let word = text_of(edit);
    view(|v| {
        let Some(f) = &mut v.find else { return };
        f.hits = find_all(&f.text, &word);
        f.at = find_first(&f.hits, f.from);
        f.typed = !word.is_empty();
        if f.typed {
            v.found = word;
        }
    });
    show_found(h);
}

// Enter, F3 or ↓ (back: with Shift, or ↑): the only time a screen reader is told where it went.
unsafe fn step_find(h: HWND, back: bool) {
    let said = view(|v| {
        let f = v.find.as_mut().filter(|f| f.typed)?;
        f.at = f.at.map(|k| find_step(k, f.hits.len(), back));
        let mut say = find_label(f.at, f.hits.len(), f.part, KO.load(Ordering::Relaxed));
        if let Some(k) = f.at {
            f.from = f.hits[k].0;
            say = format!("{say}, {}", find_line(&f.text, f.from));
        }
        Some((f.edit, say, f.at.is_some()))
    });
    let Some((edit, say, hit)) = said else { return };
    if !hit {
        _ = MessageBeep(MB_ICONWARNING);
    }
    show_found(h);
    a11y_say(edit, &say, true);
}

// The match selected and scrolled to in the reader; none: only the caret, where the search began.
unsafe fn show_found(h: HWND) {
    let place = view(|v| {
        let f = v.find.as_ref()?;
        Some((v.reader?, f.at.map_or((f.from, f.from), |k| f.hits[k])))
    });
    let Some((reader, (a, b))) = place else { return };
    SendMessageW(reader, EM_SETSEL, Some(WPARAM(a)), Some(LPARAM(b as isize)));
    SendMessageW(reader, EM_SCROLLCARET, None, None);
    _ = InvalidateRect(Some(h), None, false);
}

// Back to the reader, the match still selected: Ctrl+C copies it.
unsafe fn close_find(h: HWND) {
    let Some(edit) = view(|v| v.find.take()).map(|f| f.edit) else { return };
    _ = SetFocus(Some(view(|v| v.reader).unwrap_or(h)));
    a11y_clear(edit);
    _ = DestroyWindow(edit);
    _ = InvalidateRect(Some(h), None, false);
}

const NOTE_TIMER: usize = 3;

// Ctrl+R and the speaker button: reads aloud, or stops. In Tab's box: the selection, else from the caret on.
unsafe fn speak_peek(h: HWND) {
    if !speak_stop() {
        let say = if let Some(edit) = view(|v| v.reader) {
            let mut text = vec![0u16; GetWindowTextLengthW(edit) as usize + 1];
            let n = GetWindowTextW(edit, &mut text) as usize;
            let (mut s, mut e) = (0u32, 0u32);
            SendMessageW(edit, EM_GETSEL, Some(WPARAM(&mut s as *mut u32 as usize)), Some(LPARAM(&mut e as *mut u32 as isize)));
            Some(Say::Words(said_part(&text[..n], s as usize, e as usize).to_vec()))
        } else {
            let j = peek_job();
            let Some(d) = &j.done else { return }; // still loading
            j.req.as_ref().and_then(|r| what_to_say(&d.body, &r.path, KO.load(Ordering::Relaxed)))
        };
        match say {
            Some(say) => speak(h, say),
            None => return note_peek(h, tr("No text to read in this preview", "이 미리보기에는 읽을 글이 없음").into()),
        }
    }
    view(|v| v.note = None);
    _ = InvalidateRect(Some(h), None, false);
}

// Only what went wrong is said to a screen reader: "reading" would talk over the voice.
unsafe fn note_peek(h: HWND, note: String) {
    _ = MessageBeep(MB_ICONWARNING);
    a11y_say(view(|v| v.reader).unwrap_or(h), &note, true); // where the focus is
    view(|v| v.note = Some(note));
    _ = SetTimer(Some(h), NOTE_TIMER, 8000, None);
    _ = InvalidateRect(Some(h), None, false);
}

// Keys for the preview: false sends them on to it (none of the panes' shortcuts act behind it); the name box
// takes Enter and Esc here, as a one-line edit would only beep at them.
pub(crate) unsafe fn peek_key(m: &MSG) -> Option<bool> {
    let peek = app(|a| a.peek);
    if peek.0.is_null() {
        return None;
    }
    if m.hwnd == peek {
        return Some(false);
    }
    let held = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
    // Ctrl+F's box first: its F3 is the next match, the reader's closes it
    if view(|v| v.find.as_ref().map(|f| f.edit)) == Some(m.hwnd) {
        match VIRTUAL_KEY(m.wParam.0 as u16) {
            _ if m.message != WM_KEYDOWN => return Some(false),
            VK_RETURN | VK_F3 => step_find(peek, held(VK_SHIFT)),
            k @ (VK_UP | VK_DOWN) => step_find(peek, k == VK_UP),
            VK_ESCAPE | VK_TAB => close_find(peek),
            // not with Alt: AltGr+F types '[' on some keyboards
            VK_F if held(VK_CONTROL) && !held(VK_SHIFT) && !held(VK_MENU) => {
                if m.lParam.0 & (1 << 30) == 0 {
                    start_find(peek);
                }
            }
            _ => return Some(false),
        }
        return Some(true);
    }
    if view(|v| v.reader) == Some(m.hwnd) {
        match VIRTUAL_KEY(m.wParam.0 as u16) {
            // the Tab that opened it, still held down, must not close it again
            VK_TAB | VK_ESCAPE | VK_F3 => {
                if m.message == WM_KEYDOWN && m.lParam.0 & (1 << 30) == 0 {
                    close_reader();
                }
            }
            VK_R if held(VK_CONTROL) && !held(VK_SHIFT) && !held(VK_MENU) => {
                if m.lParam.0 & (1 << 30) == 0 {
                    speak_peek(peek);
                }
            }
            VK_U if held(VK_CONTROL) && !held(VK_SHIFT) && !held(VK_MENU) => {
                if m.lParam.0 & (1 << 30) == 0 {
                    flip_svg();
                }
            }
            VK_F if held(VK_CONTROL) && !held(VK_SHIFT) && !held(VK_MENU) => {
                if m.lParam.0 & (1 << 30) == 0 {
                    start_find(peek);
                }
            }
            // not every Windows does this in a box of several lines
            VK_A if held(VK_CONTROL) && !held(VK_MENU) => _ = SendMessageW(m.hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1))),
            _ => return Some(false),
        }
        return Some(true);
    }
    view(|v| v.rename.map(|r| r.0)).filter(|&e| e == m.hwnd)?;
    match VIRTUAL_KEY(m.wParam.0 as u16) {
        VK_RETURN if m.message == WM_KEYDOWN => {
            app(|x| x.held = Some(VK_RETURN.0));
            apply_rename(peek);
        }
        VK_ESCAPE => close_rename(),
        _ => return Some(false),
    }
    Some(true)
}

// ---------- zoom: pictures and PDF pages, or the text size ----------

pub(crate) const ZOOM_MIN: i32 = -4; // 41 %
pub(crate) const ZOOM_MAX: i32 = 10; // 931 %
const ZOOM_TIMER: usize = 1;
const SHARP_MAX: f32 = 16e6; // pixels in one sharper picture

pub(crate) fn zoom_k(steps: i32) -> f32 {
    1.25f32.powi(steps)
}

/// What Ctrl+= / - / 0 and Ctrl+wheel change for the content shown.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum ZoomOf {
    Picture,
    Text,
    Nothing, // still loading, or a preview handler draws it
}

pub(crate) fn zoom_of(body: Option<&Body>) -> ZoomOf {
    match body {
        Some(Body::Pic(_) | Body::Pages { .. }) => ZoomOf::Picture,
        Some(Body::Text { .. } | Body::Document { .. } | Body::Table { .. } | Body::List { .. } | Body::Card { .. }) => ZoomOf::Text,
        Some(Body::Handler(_)) | None => ZoomOf::Nothing,
    }
}

const TEXT_PCT: [i32; 10] = [80, 90, 100, 110, 125, 150, 175, 200, 250, 300];
const TEXT_100: i32 = 2; // where 100 % is in it

pub(crate) fn text_pct(steps: i32) -> i32 {
    TEXT_PCT[(steps + TEXT_100) as usize]
}

/// The text size step after moving `by` steps, stopping at both ends; None: back to 100 %.
pub(crate) fn text_step(steps: i32, by: Option<i32>) -> i32 {
    by.map_or(0, |d| (steps + d).clamp(-TEXT_100, TEXT_PCT.len() as i32 - 1 - TEXT_100))
}

fn text_note(pct: i32, ko: bool) -> String {
    format!("{} {pct}%", if ko { "글자" } else { "Text" })
}

/// The scroll at the same place once content `old` px high is `new` px; its first `head` px (a picture) didn't change.
pub(crate) fn rescroll(y: i32, head: i32, old: i32, new: i32) -> i32 {
    if y <= head || old <= head {
        return y;
    }
    let below = (y - head) as i64 * (new - head) as i64 / (old - head) as i64;
    (head as i64 + below).min(i32::MAX as i64) as i32
}

/// The scroll that keeps the content under the cursor (`at` px into the view) where it is when `len` px of
/// content becomes `new_len`. Centred content (smaller than the view) is placed in the middle.
pub(crate) fn zoom_scroll(at: i32, scroll: i32, len: i32, new_len: i32, view: i32, centred: bool) -> i32 {
    let pad = |l: i32| if centred { ((view - l) / 2).max(0) } else { 0 };
    let on = (scroll + at - pad(len)) as f64 / len.max(1) as f64;
    ((on * new_len as f64) as i32 - at + pad(new_len)).clamp(0, (new_len - view).max(0))
}

/// Where content `len` px long starts in a view from `lo`, `view` px long: centred if it fits, else scrolled.
pub(crate) fn origin(lo: i32, view: i32, len: i32, scroll: i32, centred: bool) -> i32 {
    if len <= view && centred {
        lo + (view - len) / 2
    } else {
        lo - scroll
    }
}

/// Scrollbars along the stage's right and bottom edges, each only where the content is bigger than the page it
/// scrolls in (the stage itself, or the plate's content box).
pub(crate) fn zoom_bars(st: RECT, page: (i32, i32), content: (i32, i32), dpi: i32) -> [Option<RECT>; 2] {
    let s = |v: i32| v * dpi / 96;
    let (vert, horz) = (content.1 > page.1, content.0 > page.0);
    let (w, m) = (s(8), s(3));
    [
        vert.then(|| RECT { left: st.right - m - w, top: st.top + m, right: st.right - m, bottom: st.bottom - m - if horz { w + m } else { 0 } }),
        horz.then(|| RECT { left: st.left + m, top: st.bottom - m - w, right: st.right - m - if vert { w + m } else { 0 }, bottom: st.bottom - m }),
    ]
}

/// The thumb on a track lo..hi for `view` px of `len` px of content, scrolled `pos`.
pub(crate) fn thumb(lo: i32, hi: i32, view: i32, len: i32, pos: i32, min: i32) -> (i32, i32) {
    let track = hi - lo;
    let t = (track as i64 * view as i64 / len.max(1) as i64) as i32;
    let t = t.max(min).min(track);
    let room = (len - view).max(1);
    let at = lo + ((track - t) as i64 * pos.clamp(0, room) as i64 / room as i64) as i32;
    (at, at + t)
}

/// The scroll for a thumb whose top (left) is dragged to `at`.
pub(crate) fn thumb_scroll(lo: i32, hi: i32, view: i32, len: i32, at: i32, min: i32) -> i32 {
    let (a, b) = thumb(lo, hi, view, len, 0, min);
    let free = (hi - lo) - (b - a);
    if free <= 0 {
        return 0;
    }
    ((at - lo).clamp(0, free) as i64 * (len - view).max(0) as i64 / free as i64) as i32
}

// Ctrl+wheel (centred on the cursor), Ctrl+= / Ctrl+- (on the middle); None: Ctrl+0, back to fit.
// Text, tables, lists and cards change their text size instead.
unsafe fn zoom_peek(h: HWND, by: Option<i32>, at: Option<POINT>) {
    let what = zoom_of(peek_job().done.as_ref().map(|d| &d.body));
    match what {
        ZoomOf::Picture => {}
        ZoomOf::Text => return size_text(h, by),
        ZoomOf::Nothing => return,
    }
    let st = geo_of(h).stage;
    let (vw, vh) = (st.right - st.left, st.bottom - st.top);
    let p = at.unwrap_or(POINT { x: (st.left + st.right) / 2, y: (st.top + st.bottom) / 2 });
    let fit = view(|v| {
        let old = v.zoom;
        let new = by.map_or(0, |d| (old + d).clamp(ZOOM_MIN, ZOOM_MAX));
        if v.canvas == Canvas::None || new == old {
            return None;
        }
        let r = zoom_k(new) / zoom_k(old);
        let (cw, ch) = v.content;
        let grown = |l: i32| (l as f32 * r).round() as i32;
        v.x = zoom_scroll(p.x - st.left, v.x, cw, grown(cw), vw, true);
        v.y = zoom_scroll(p.y - st.top, v.y, ch, grown(ch), vh, v.canvas == Canvas::Pic);
        (v.zoom, v.content, v.edge_at, v.wheel) = (new, (grown(cw), grown(ch)), None, 0);
        Some(new <= 0)
    });
    match fit {
        // fitted (or smaller): the first pictures are sharp enough
        Some(true) => {
            peek_job().want_sharp(None);
            view(|v| (v.zwant, v.zsent) = (None, None));
        }
        Some(false) => {}
        None => return,
    }
    _ = InvalidateRect(Some(h), None, false);
}

// The next paint measures the content again and keeps the place read (clamp_scroll).
unsafe fn size_text(h: HWND, by: Option<i32>) {
    let pct = view(|v| {
        let (old, new) = (v.text, text_step(v.text, by));
        if new == old {
            return None;
        }
        v.x = (v.x as i64 * text_pct(new) as i64 / text_pct(old) as i64) as i32;
        (v.text, v.layout, v.edge_at, v.wheel) = (new, None, None, 0);
        Some(text_pct(new))
    });
    let Some(pct) = pct else { return };
    close_reader(); // its font goes with the old size
    _ = InvalidateRect(Some(h), None, false);
    let gen = peek_job().gen;
    let Some(mut speech) = shown_speech(gen) else { return };
    view(|v| v.said = Some(speech.clone()));
    if pct == 100 {
        // not among the file's facts, but it is the news
        speech = format!("{speech}, {}", text_note(pct, KO.load(Ordering::Relaxed)));
    }
    a11y_say(h, &speech, true);
}

// The last paint wanted sharper pictures than those asked for: ask, once the zoom or scroll has settled.
unsafe fn want_sharper(h: HWND) {
    _ = KillTimer(Some(h), ZOOM_TIMER);
    let Some(z) = view(|v| (v.zwant != v.zsent).then(|| v.zwant.clone()).flatten()) else { return };
    view(|v| v.zsent = Some(z.clone()));
    peek_job().want_sharp(Some(z));
    PEEK_WAKE.notify_one();
}

// How big the sharper picture of a fitted one (w x h, shown on a stage aw x ah) is made at zoom k.
pub(crate) fn sharp_size(w: i32, h: i32, aw: i32, ah: i32, k: f32) -> Option<(i32, i32)> {
    let k = k.min((SHARP_MAX / (w.max(1) * h.max(1)) as f32).sqrt());
    (k > 1.15).then(|| ((aw as f32 * k) as i32, (ah as f32 * k) as i32))
}

// ---------- Windows preview handlers (Office, Outlook, HTML, fonts, PDF readers) ----------

// The handler wanted now (its preview generation), 0 = none. A host thread whose generation is no longer
// this one unloads and quits, so Esc or an arrow never waits for a slow handler.
pub(crate) static HOST_GEN: AtomicUsize = AtomicUsize::new(0);

pub(crate) unsafe fn unload_handler() {
    HOST_GEN.store(0, Ordering::SeqCst);
    if let Some(w) = view(|v| {
        v.hosted = None;
        v.host_win.take()
    }) {
        _ = DestroyWindow(w); // the handler's window goes with it, even while it is still starting
    }
}

// UTF-8 HTML that doesn't name its charset: the old HTML previewer reads it as the ANSI code page, so it
// gets a BOM in front. Everything else is handed over as the file.
unsafe fn handler_stream(path: &str) -> Result<IStream> {
    let name = HSTRING::from(path);
    if matches!(ext_of(path).as_str(), "html" | "htm") {
        if let Ok(b) = std::fs::read(path) {
            let head = String::from_utf8_lossy(&b[..b.len().min(4096)]).to_ascii_lowercase();
            if !b.starts_with(&[0xEF, 0xBB, 0xBF]) && !head.contains("charset") && std::str::from_utf8(&b).is_ok() && !b.is_ascii() {
                let with_bom = [&[0xEF, 0xBB, 0xBF][..], &b].concat();
                return SHCreateMemStream(Some(&with_bom)).ok_or_else(|| Error::from(E_FAIL));
            }
        }
    }
    SHCreateStreamOnFileEx(&name, (STGM_READ | STGM_SHARE_DENY_NONE).0, 0, false, None)
}

// Made where Explorer makes them (prevhost.exe, out of process), given the file as a stream when they take one.
// Only there: a third-party handler is never loaded into Grids itself. If it can't start out of process,
// the popup keeps its "no preview" view.
unsafe fn host_handler(h: HWND, clsid: &GUID, path: &str, area: RECT) -> Result<IPreviewHandler> {
    let ph: IPreviewHandler = CoCreateInstance(clsid, None, CLSCTX_LOCAL_SERVER)?;
    let name = HSTRING::from(path);
    if let Ok(init) = ph.cast::<IInitializeWithStream>() {
        init.Initialize(&handler_stream(path)?, STGM_READ.0)?;
    } else if let Ok(init) = ph.cast::<IInitializeWithItem>() {
        let item: IShellItem = SHCreateItemFromParsingName(&name, None)?;
        init.Initialize(&item, STGM_READ.0)?;
    } else {
        ph.cast::<IInitializeWithFile>()?.Initialize(&name, STGM_READ.0)?;
    }
    if let Ok(vis) = ph.cast::<IPreviewHandlerVisuals>() {
        _ = vis.SetBackgroundColor(cref(pal().card));
        _ = vis.SetTextColor(cref(pal().text));
    }
    ph.SetWindow(h, &area)?;
    ph.DoPreview()?;
    Ok(ph)
}

// One thread per hosted preview: it starts the handler, tells the popup (WM_PEEK_HOSTED, lParam 1 = shown),
// keeps it while it is the one wanted, then unloads it on its own apartment.
fn host_thread(gen: usize, clsid: GUID, path: String, hwnd: isize, popup: isize, area: RECT) {
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let h = HWND(hwnd as _);
        let ph = host_handler(h, &clsid, &path, area);
        let wanted = || HOST_GEN.load(Ordering::SeqCst) == gen;
        if wanted() {
            _ = PostMessageW(Some(HWND(popup as _)), WM_PEEK_HOSTED, WPARAM(gen), LPARAM(ph.is_ok() as isize));
        }
        if let Ok(ph) = ph {
            let mut msg = MSG::default();
            while wanted() && IsWindow(Some(h)).as_bool() {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                _ = MsgWaitForMultipleObjects(None, false, 100, QS_ALLINPUT);
            }
            _ = ph.Unload();
        }
        if com {
            CoUninitialize();
        }
    }
}

// The worker said "a handler shows this": start it on its own thread, once per item.
unsafe fn start_handler(h: HWND, gen: usize) {
    let (clsid, path) = {
        let j = peek_job();
        match (&j.done, &j.req) {
            (Some(Peeked { body: Body::Handler(g), .. }), Some(r)) if j.gen == gen => (*g, r.path.clone()),
            _ => return,
        }
    };
    if HOST_GEN.swap(gen, Ordering::SeqCst) == gen {
        return;
    }
    // handlers size themselves to their parent: give them the plate inside its 1px edge, nothing else
    let st = geo_of(h).stage;
    let (w, ht) = (st.right - st.left - 2, st.bottom - st.top - 2);
    let style = WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN;
    let Ok(win) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("GridsPeekHost"), w!(""), style, st.left + 1, st.top + 1, w, ht, Some(h), None, None, None) else {
        return ask_again(true, false);
    };
    view(|v| v.host_win = Some(win));
    let (hwnd, popup, area) = (win.0 as isize, h.0 as isize, RECT { left: 0, top: 0, right: w, bottom: ht });
    if std::thread::Builder::new().spawn(move || host_thread(gen, clsid, path, hwnd, popup, area)).is_err() {
        ask_again(true, false);
    }
}

// The handler's parent: the plate's colour (and "Opening…") until the handler draws over it.
pub(crate) extern "system" fn peek_host_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let font = app(|a| a.font);
                buffered(h, |dc, rc| {
                    fill(dc, rc, pal().card);
                    text(dc, rc, tr("Opening…   Esc: cancel", "여는 중…   Esc: 취소"), font, pal().sub, DT_CENTER);
                });
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

// The host thread is done starting: shown, or read the file ourselves.
unsafe fn handler_ready(h: HWND, gen: usize, ok: bool) {
    if HOST_GEN.load(Ordering::SeqCst) != gen || peek_job().gen != gen {
        return;
    }
    if ok {
        view(|v| v.hosted = Some(gen));
        // the handler's window may have taken the focus: arrows and Esc stay ours
        if GetActiveWindow() == h {
            _ = SetFocus(Some(h));
        }
    } else {
        ask_again(true, false);
    }
    _ = InvalidateRect(Some(h), None, false);
}

// ---------- text layout ----------

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Style {
    Plain,
    Mono, // not wrapped
    H1,
    H2,
    H3,
    Bullet,
    Quote,
    Rule, // a line across, no words
    Head, // a table's first row, as written (md_cells splits it)
    Row,
}

pub(crate) struct Line {
    pub(crate) text: String,
    pub(crate) style: Style,
    pub(crate) y: i32,
    pub(crate) h: i32,
    pub(crate) no: usize, // source line number, for the code gutter
    w: i32,               // a markdown code line's width, px (0: not measured)
    inks: Vec<Span>,      // source code: its coloured pieces
    table: Option<(Vec<Vec<String>>, Vec<i32>)>, // rows and column widths; a markdown table is one Line a row
}

/// Markdown lines with their look: headings, bullets, quotes, rules, tables, fenced code; one entry per source line
/// (fence lines and the |---| line under a table's first row are left out). Code spans keep
/// their text; paired bold marks are dropped, unpaired marks stay.
pub(crate) fn md_lines(text: &str) -> Vec<(String, Style)> {
    let mut out = Vec::new();
    let (mut code, mut table) = (false, false);
    let mut lines = text.lines().peekable();
    while let Some(l) = lines.next() {
        let t = l.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            (code, table) = (!code, false);
            continue;
        }
        if code {
            out.push((l.to_string(), Style::Mono));
            continue;
        }
        table &= t.contains('|');
        if table {
            out.push((l.to_string(), Style::Row));
            continue;
        }
        // An ATX heading's closing #s go only when a space comes before them ("# C#" keeps its #).
        let heading = |h: &str| {
            let h = h.trim_end();
            let bare = h.trim_end_matches('#');
            md_inline(if bare.len() < h.len() && (bare.is_empty() || bare.ends_with([' ', '\t'])) { bare.trim_end() } else { h })
        };
        let h3 = t.strip_prefix("### ").or_else(|| t.strip_prefix("#### ")).or_else(|| t.strip_prefix("##### "));
        let item = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("+ "));
        let (text, style) = if md_rule(t) {
            (String::new(), Style::Rule)
        } else if let Some(h) = h3 {
            (heading(h), Style::H3)
        } else if let Some(h) = t.strip_prefix("## ") {
            (heading(h), Style::H2)
        } else if let Some(h) = t.strip_prefix("# ") {
            (heading(h), Style::H1)
        } else if let Some(b) = item {
            let indent = "    ".repeat((l.len() - t.len()) / 2);
            (format!("{indent}• {}", md_inline(b)), Style::Bullet)
        } else if let Some(q) = t.strip_prefix("> ").or_else(|| t.strip_prefix('>')) {
            (md_inline(q), Style::Quote)
        } else if t.contains('|') && lines.peek().is_some_and(|next| md_table(t, next)) {
            lines.next();
            table = true;
            (l.to_string(), Style::Head)
        } else {
            (md_inline(l), Style::Plain)
        };
        out.push((text, style));
    }
    out
}

// A table starts here: the next line is only dashes (and alignment colons), with as many cells as this one.
fn md_table(head: &str, next: &str) -> bool {
    let dashes = |c: &String| {
        let c = c.strip_prefix(':').unwrap_or(c);
        let c = c.strip_suffix(':').unwrap_or(c);
        !c.is_empty() && c.bytes().all(|b| b == b'-')
    };
    if !next.contains('|') {
        return false;
    }
    let under = md_cells(next);
    !under.is_empty() && under.iter().all(dashes) && under.len() == md_cells(head).len()
}

/// A markdown table row's cells, inline marks gone. The outer bars are optional; "\|" and a bar inside a code span
/// don't split.
pub(crate) fn md_cells(line: &str) -> Vec<String> {
    let t = line.trim();
    let b = t.as_bytes();
    let mut i = usize::from(t.starts_with('|'));
    let mut from = i;
    let mut out = Vec::new();
    let cell = |a: usize, z: usize| md_inline(t[a..z].replace("\\|", "|").replace('\t', " ").trim());
    while i < b.len() {
        match b[i] {
            b'\\' if b.get(i + 1) == Some(&b'|') => i += 2,
            b'`' => {
                let n = b[i..].iter().take_while(|&&x| x == b'`').count();
                i = span_close(t, i + n, n).unwrap_or(i) + n;
            }
            b'|' => {
                out.push(cell(from, i));
                i += 1;
                from = i;
            }
            _ => i += 1,
        }
    }
    if from < b.len() {
        out.push(cell(from, b.len()));
    }
    out
}

/// A row under a head of `cols` cells: missing cells are empty, extra ones dropped.
pub(crate) fn md_row(line: &str, cols: usize) -> Vec<String> {
    let mut cells = md_cells(line);
    cells.resize(cols, String::new());
    cells
}

/// Column widths within `room`: each as wide as it wants (at least `least`); short of room, the widest give way
/// first to one cap (as tab_rects does); when even the least don't fit, all share it evenly.
pub(crate) fn md_widths(wants: &[i32], least: i32, room: i32) -> Vec<i32> {
    let n = wants.len() as i32;
    if least * n > room {
        return vec![room / n; wants.len()];
    }
    let mut sorted: Vec<i32> = wants.iter().map(|&w| w.max(least)).collect();
    sorted.sort_unstable();
    let (mut left, mut cap) = (room, i32::MAX);
    for (k, &w) in sorted.iter().enumerate() {
        let rest = n - k as i32;
        if w * rest > left {
            cap = left / rest;
            break;
        }
        left -= w;
    }
    wants.iter().map(|&w| w.max(least).min(cap)).collect()
}

// A thematic break: three or more of the same -, * or _, with any spaces or tabs between them.
fn md_rule(t: &str) -> bool {
    let mut mark = None;
    let mut n = 0;
    for c in t.chars() {
        match c {
            ' ' | '\t' => {}
            '-' | '*' | '_' if mark.is_none() || mark == Some(c) => {
                mark = Some(c);
                n += 1;
            }
            _ => return false,
        }
    }
    n >= 3
}

// Where the code span whose text starts at `open` closes: the next run of exactly n backticks.
fn span_close(s: &str, open: usize, n: usize) -> Option<usize> {
    let mut j = open;
    while let Some(p) = s[j..].find('`') {
        let at = j + p;
        let m = s.as_bytes()[at..].iter().take_while(|&&x| x == b'`').count();
        if m == n {
            return Some(at);
        }
        j = at + m;
    }
    None
}

// Inline marks: a code span (a run of N backticks closed by exactly N) keeps its text as is and loses only the
// backticks; ** and __ go when they pair up around text that neither starts nor ends with a space. Anything
// unpaired (a lone backtick, "2 ** 3", a "______" blank to fill in) stays as written.
fn md_inline(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let c = b[i];
        if c == b'`' {
            let n = b[i..].iter().take_while(|&&x| x == b'`').count();
            let open = i + n;
            match span_close(s, open, n) {
                Some(at) => {
                    out.push_str(&s[open..at]);
                    i = at + n;
                }
                None => {
                    out.push_str(&s[i..open]);
                    i = open;
                }
            }
            continue;
        }
        if (c == b'*' || c == b'_') && b.get(i + 1) == Some(&c) {
            let mark = &s[i..i + 2];
            let start = i + 2;
            // Only the nearest closing mark is tried; if it does not fit, the opening mark stays and the search
            // goes on right after it, so "2 ** 3 and **bold**" still loses the marks around "bold".
            if let Some(end) = s[start..].find(mark).map(|p| start + p) {
                let inner = &s[start..end];
                let edge = |ch: Option<char>| ch.is_some_and(|ch| !ch.is_whitespace());
                if edge(inner.chars().next()) && edge(inner.chars().next_back()) {
                    out.push_str(&md_inline(inner));
                    i = end + 2;
                    continue;
                }
            }
            out.push_str(mark);
            i = start;
            continue;
        }
        let ch = s[i..].chars().next().unwrap_or_default();
        out.push(ch);
        i += ch.len_utf8().max(1);
    }
    out
}

// The UI font was just replaced (Windows' text size, or the DPI): drop the fonts made from the old one and the
// line heights measured with them, and move an open name box onto the new font. apply_font calls this
// before it deletes the old font.
pub(crate) unsafe fn refont() {
    close_reader();
    let (old, rename) = view(|v| (v.fonts.take(), v.rename.map(|r| r.0)));
    view(|v| v.layout = None);
    for x in old.map(|(_, f)| f).into_iter().flatten() {
        _ = DeleteObject(x.into());
    }
    drop_body();
    let (h, font, fh, dpi) = app(|a| (a.peek, a.font, a.fh, a.dpi));
    if h.0.is_null() {
        return;
    }
    if let Some(edit) = rename {
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        let (_, r) = rename_rects(geo_of(h).title, fh, dpi);
        _ = SetWindowPos(edit, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER);
    }
    _ = InvalidateRect(Some(h), None, false);
}

unsafe fn fonts(dpi: i32, base: HFONT) -> [HFONT; 4] {
    if let Some((d, f)) = view(|v| v.fonts) {
        if d == dpi {
            return f;
        }
        for x in f {
            _ = DeleteObject(x.into());
        }
    }
    let f = styled(logfont_of(base));
    view(|v| v.fonts = Some((dpi, f)));
    f
}

unsafe fn logfont_of(font: HFONT) -> LOGFONTW {
    let mut lf = LOGFONTW::default();
    GetObjectW(font.into(), size_of::<LOGFONTW>() as i32, Some(&mut lf as *mut _ as _));
    lf
}

unsafe fn styled(lf: LOGFONTW) -> [HFONT; 4] {
    let mono = CreateFontIndirectW(&LOGFONTW { lfFaceName: logfont("Consolas", 0).lfFaceName, ..lf });
    let bold = CreateFontIndirectW(&LOGFONTW { lfWeight: 600, ..lf });
    let h1 = CreateFontIndirectW(&LOGFONTW { lfWeight: 600, lfHeight: lf.lfHeight * 16 / 10, ..lf });
    let h2 = CreateFontIndirectW(&LOGFONTW { lfWeight: 600, lfHeight: lf.lfHeight * 13 / 10, ..lf });
    [mono, bold, h1, h2]
}

// The content's fonts at the text size chosen; at 100 % simply the app's. Takes view(): not to be called inside it.
unsafe fn body_fonts(dc: HDC, dpi: i32, font: HFONT) -> BodyFont {
    let (pct, made) = view(|v| (text_pct(v.text), v.body));
    if let Some((_, b)) = made.filter(|(d, b)| *d == dpi && b.pct == pct) {
        return b;
    }
    drop_body();
    if pct == 100 {
        return BodyFont { base: font, styled: fonts(dpi, font), fh: app(|a| a.fh), pct };
    }
    let mut lf = logfont_of(font);
    lf.lfHeight = lf.lfHeight * pct / 100;
    let base = CreateFontIndirectW(&lf);
    let old = SelectObject(dc, base.into());
    let mut tm = TEXTMETRICW::default();
    _ = GetTextMetricsW(dc, &mut tm);
    SelectObject(dc, old);
    let b = BodyFont { base, styled: styled(lf), fh: tm.tmHeight, pct };
    view(|v| v.body = Some((dpi, b)));
    b
}

// Only fonts body_fonts made are kept there, never the app's own.
unsafe fn drop_body() {
    if let Some((_, b)) = view(|v| v.body.take()) {
        for x in [b.base].into_iter().chain(b.styled) {
            _ = DeleteObject(x.into());
        }
    }
}

fn style_font(st: Style, b: &BodyFont) -> HFONT {
    match st {
        Style::Mono => b.styled[0],
        Style::H1 => b.styled[2],
        Style::H2 => b.styled[3],
        Style::H3 | Style::Head => b.styled[1],
        _ => b.base,
    }
}

const WRAP: DRAW_TEXT_FORMAT = DRAW_TEXT_FORMAT(DT_WORDBREAK.0 | DT_EXPANDTABS.0 | DT_EDITCONTROL.0);
const BULLET: &str = "• ";
const CODE_PAD: i32 = 12; // a code block's inner margin, left and right; half of it above and below
const CELL_PAD: (i32, i32) = (8, 4); // a table cell's, sideways and up and down

// Markdown's own spacing grows with the text size too.
fn md_px(v: i32, b: &BodyFont, dpi: i32) -> i32 {
    v * dpi * b.pct / 9600
}

// Where a markdown line's words start, and those words (a bullet is drawn apart, so wrapped lines stay right of
// it). layout measures and paint_md draws with this one answer.
unsafe fn md_words<'a>(dc: HDC, st: Style, t: &'a str, width: i32, b: &BodyFont, dpi: i32) -> (i32, &'a str) {
    match st {
        Style::Quote => (md_px(14, b, dpi), t),
        Style::Mono => (md_px(CODE_PAD, b, dpi), t),
        Style::Bullet => {
            let (mark, words) = t.split_at(t.find(BULLET).map_or(0, |p| p + BULLET.len()));
            (text_w(dc, mark, b.base).min(width / 2), words)
        }
        _ => (0, t),
    }
}

unsafe fn wrapped_h(dc: HDC, s: &str, font: HFONT, width: i32) -> i32 {
    let mut w: Vec<u16> = s.encode_utf16().collect();
    if w.is_empty() {
        return 0; // see text()
    }
    let mut r = RECT { left: 0, top: 0, right: width, bottom: 0 };
    let old = SelectObject(dc, font.into());
    DrawTextW(dc, &mut w, &mut r, DT_CALCRECT | DT_NOPREFIX | WRAP);
    SelectObject(dc, old);
    r.bottom - r.top
}

// A markdown table's rows (source line number, look, cells) as one Line each from y down, cells wrapped inside
// their columns. A cell that fits on one line isn't measured again: long tables would open slowly.
unsafe fn md_table_lines(dc: HDC, rows: Vec<(usize, Style, Vec<String>)>, mut y: i32, width: i32, b: &BodyFont, dpi: i32) -> Vec<Line> {
    let (px, py) = (md_px(CELL_PAD.0, b, dpi), md_px(CELL_PAD.1, b, dpi));
    let mut wants = vec![0; rows[0].2.len()];
    let mut wide = Vec::with_capacity(rows.len());
    for (_, st, cells) in &rows {
        let ws: Vec<i32> = cells.iter().map(|c| text_w(dc, c, style_font(*st, b))).collect();
        for (want, w) in wants.iter_mut().zip(&ws) {
            *want = (*want).max(w + 2 * px + 1);
        }
        wide.push(ws);
    }
    let widths = md_widths(&wants, md_px(48, b, dpi) + 2 * px, width);
    let mut out = Vec::with_capacity(rows.len());
    for ((no, style, cells), ws) in rows.into_iter().zip(wide) {
        let mut h = b.fh;
        for ((c, w), col) in cells.iter().zip(ws).zip(&widths) {
            let inner = col - 2 * px;
            // text_w stops at 200 characters
            if w > inner || c.chars().nth(200).is_some() {
                h = h.max(wrapped_h(dc, c, style_font(style, b), inner));
            }
        }
        h += 2 * py + 1;
        out.push(Line { text: String::new(), style, y, h, no, w: 0, inks: Vec::new(), table: Some((vec![cells], widths.clone())) });
        y += h;
    }
    out
}

// Longer code lines (minified files) stay in one colour: a piece's width comes back in 16 bits (paint_inks).
const INK_MAX: usize = 500;

// Heights of every line at this width, measured once per item and width; painting then draws only what shows.
unsafe fn layout(dc: HDC, gen: usize, width: i32, text: &str, kind: TextKind, b: &BodyFont, dpi: i32) -> (i32, bool) {
    if let Some(total) = view(|v| v.layout.as_ref().filter(|(g, w, ..)| *g == gen && *w == width).map(|l| (l.3, l.4))) {
        return total;
    }
    let src: Vec<(String, Style)> = match kind {
        TextKind::Markdown => md_lines(text),
        TextKind::Code(_) | TextKind::Tail { code: true } => text.lines().map(|l| (l.to_string(), Style::Mono)).collect(),
        TextKind::Plain | TextKind::Tail { code: false } => text.lines().map(|l| (l.to_string(), Style::Plain)).collect(),
        TextKind::Document => text.lines().map(|l| (l.to_string(), Style::Plain)).collect(),
    };
    let md = kind == TextKind::Markdown;
    let lang = if let TextKind::Code(lang) = kind { lang } else { Lang::None };
    let mut state = State::Code;
    let mut y = 0;
    // a file's end comes with the lines before its last TEXT_LINES already gone
    let capped = src.len() > TEXT_LINES || matches!(kind, TextKind::Tail { .. }) && src.len() == TEXT_LINES;
    let mut lines = Vec::with_capacity(src.len().min(TEXT_LINES));
    let mut source = src.into_iter().take(TEXT_LINES).enumerate().peekable();
    while let Some((no, (mut t, mut st))) = source.next() {
        if kind == TextKind::Document && t.starts_with("| ") {
            let mut rows = Vec::new();
            rows.push(table_cells(&t));
            while source.peek().is_some_and(|(_, (line, _))| line.starts_with("| ")) {
                if let Some((_, (line, _))) = source.next() {
                    rows.push(table_cells(&line));
                }
            }
            let mut widths = Vec::<i32>::new();
            let scale = |v: i32| v * dpi / 96;
            for row in &rows {
                for (col, cell) in row.iter().enumerate() {
                    if widths.len() <= col {
                        widths.push(scale(36));
                    }
                    widths[col] = widths[col].max((text_w(dc, cell, b.base) + scale(14)).min(scale(260) * b.pct / 100));
                }
            }
            let rh = b.fh + scale(8);
            let h = rh * rows.len() as i32;
            lines.push(Line { text: String::new(), style: st, y, h, no: no + 1, w: 0, inks: Vec::new(), table: Some((rows, widths)) });
            y += h;
            continue;
        }
        if matches!(st, Style::Head | Style::Row) {
            let cells = md_cells(&t);
            let cols = cells.len();
            // so many columns that a cell holds only a letter or two: the rows stay text, those below come here too
            if st == Style::Head && width / cols.max(1) as i32 - 2 * md_px(CELL_PAD.0, b, dpi) >= md_px(24, b, dpi) {
                let mut rows = vec![(no + 1, st, cells)];
                while let Some((no, (line, st))) = source.next_if(|(_, (_, st))| *st == Style::Row) {
                    rows.push((no + 1, st, md_row(&line, cols)));
                }
                lines.extend(md_table_lines(dc, rows, y, width, b, dpi));
                y = lines.last().map_or(y, |l: &Line| l.y + l.h);
                continue;
            }
            (t, st) = (md_inline(&t), Style::Plain);
        }
        let (inset, words) = if md { md_words(dc, st, &t, width, b, dpi) } else { (0, t.as_str()) };
        let old = SelectObject(dc, style_font(st, b).into());
        let mut tm = TEXTMETRICW::default();
        _ = GetTextMetricsW(dc, &mut tm);
        let lh = tm.tmHeight + tm.tmExternalLeading;
        let mut w = 0;
        let h = if st == Style::Mono && md {
            let mut u: Vec<u16> = t.encode_utf16().collect();
            if !u.is_empty() {
                let mut r = RECT::default();
                DrawTextW(dc, &mut u, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_EXPANDTABS | DT_NOPREFIX);
                w = r.right - r.left;
            }
            // the block's margins belong to its first and last line
            let starts = lines.last().is_none_or(|l: &Line| l.style != Style::Mono);
            let ends = source.peek().is_none_or(|(_, (_, st))| *st != Style::Mono);
            lh + md_px(CODE_PAD, b, dpi) / 2 * (starts as i32 + ends as i32)
        } else if st == Style::Mono {
            lh
        } else {
            wrapped_h(dc, words, style_font(st, b), width - inset).max(lh)
        };
        SelectObject(dc, old);
        y += match st {
            Style::H1 | Style::H2 => lh / 2,
            Style::H3 => lh / 3,
            _ => 0,
        };
        let (mut inks, next) = spans(lang, &t, state);
        state = next;
        if t.chars().nth(INK_MAX).is_some() {
            inks = Vec::new();
        }
        lines.push(Line { text: t, style: st, y, h, no: no + 1, w, inks, table: None });
        y += h + if matches!(st, Style::H1 | Style::H2) { dpi / 24 } else { 0 };
    }
    view(|v| v.layout = Some((gen, width, lines, y, capped)));
    (y, capped)
}

// ---------- painting ----------

// Content whose height changed since the last paint (another text size) stays at the place read; head: see rescroll.
// width: 0 where it isn't measured (code), so no bar shows along the bottom.
fn clamp_scroll(head: i32, width: i32, total: i32, area: RECT) {
    view(|v| {
        (v.content, v.page) = ((width, total), (area.right - area.left, area.bottom - area.top));
        v.y = rescroll(v.y, head, v.total, total);
        v.total = total;
        v.max_y = (total - v.page.1).max(0);
        v.y = v.y.min(v.max_y).max(0);
    });
}

#[derive(Debug, PartialEq)]
pub(crate) enum Wheel {
    Scroll,
    Step,
    Hold, // at the end, but only just: a fling to the bottom doesn't also jump to the next file
}

// A wheel turn scrolls while there is room that way; past the end it moves to the previous / next file,
// at once when nothing scrolls, else once the view has rested at that end for a moment.
pub(crate) fn wheel_action(y: i32, max_y: i32, down: bool, rested: bool) -> Wheel {
    let room = if down { y < max_y } else { y > 0 };
    match () {
        _ if room => Wheel::Scroll,
        _ if max_y == 0 || rested => Wheel::Step,
        _ => Wheel::Hold,
    }
}

unsafe fn wheel_peek(h: HWND, raw: i32) {
    let down = raw < 0;
    let px = -raw * app(|a| a.fh) * 3 / 120;
    let act = view(|v| {
        let rested = v.edge_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(350));
        let act = wheel_action(v.y, v.max_y, down, rested);
        match act {
            Wheel::Scroll => {
                v.y = (v.y + px).clamp(0, v.max_y);
                let end = if down { v.y >= v.max_y } else { v.y <= 0 };
                (v.edge_at, v.wheel) = (end.then(Instant::now), 0);
            }
            Wheel::Hold => {
                v.edge_at.get_or_insert_with(Instant::now);
            }
            Wheel::Step => {}
        }
        act
    });
    match act {
        Wheel::Scroll => _ = InvalidateRect(Some(h), None, false),
        Wheel::Step => step_by_wheel(raw),
        Wheel::Hold => {}
    }
}

// One file per notch; a touchpad's small deltas add up to one.
unsafe fn step_by_wheel(raw: i32) {
    let go = view(|v| {
        if (v.wheel < 0) != (raw < 0) {
            v.wheel = 0;
        }
        v.wheel += raw;
        let go = v.wheel.abs() >= 120;
        if go {
            v.wheel = 0;
        }
        go
    });
    if go {
        _ = step_peek(raw > 0);
    }
}

// DrawTextW without text()'s single-line, end-ellipsis defaults.
pub(crate) unsafe fn text_flags(dc: HDC, mut r: RECT, s: &str, font: HFONT, rgb: u32, flags: DRAW_TEXT_FORMAT) {
    let mut w: Vec<u16> = s.encode_utf16().collect();
    if w.is_empty() {
        return; // see text()
    }
    let old = SelectObject(dc, font.into());
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, cref(rgb));
    DrawTextW(dc, &mut w, &mut r, flags | DT_NOPREFIX);
    SelectObject(dc, old);
}

// Width of a single-line text (the first 200 characters; text() cuts longer ones with an ellipsis anyway).
pub(crate) unsafe fn text_w(dc: HDC, s: &str, font: HFONT) -> i32 {
    let w: Vec<u16> = s.chars().take(200).collect::<String>().encode_utf16().collect();
    let old = SelectObject(dc, font.into());
    let mut sz = SIZE::default();
    _ = GetTextExtentPoint32W(dc, &w, &mut sz);
    SelectObject(dc, old);
    sz.cx
}

unsafe fn clip(dc: HDC, r: RECT, draw: impl FnOnce()) {
    // not SelectClipRgn: it takes device points, which are off in a buffer for the stage only (WM_PEEK_DONE 1)
    let saved = SaveDC(dc);
    IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
    draw();
    _ = RestoreDC(dc, saved);
}

// end_key: End reads the file's end when this is only its front.
unsafe fn paint_text(dc: HDC, area: RECT, gen: usize, text: &str, kind: TextKind, cut: bool, end_key: bool, font: HFONT, dpi: i32, pic: Option<&Pix>) {
    let s = |v: i32| v * dpi / 96;
    let b = body_fonts(dc, dpi, font);
    let rh = b.fh + s(8); // a table's rows, as layout measured them
    let gutter = if matches!(kind, TextKind::Code(_)) { s(44) * b.pct / 100 } else { 0 };
    let width = area.right - area.left - gutter - s(8);
    let pic_size = pic.map(|p| {
        let k = ((area.right - area.left) as f32 / p.w as f32)
            .min((area.bottom - area.top) as f32 / p.h as f32);
        ((p.w as f32 * k) as i32, (p.h as f32 * k) as i32)
    });
    let tail = matches!(kind, TextKind::Tail { .. }); // its note is on top, where the rest of the file is missing
    let offset = pic_size.map_or(if tail { s(28) } else { 0 }, |(_, h)| h + s(20));
    let (height, capped) = layout(dc, gen, width, text, kind, &b, dpi);
    let total = offset + height + if !tail && (cut || capped) { s(28) } else { 0 };
    // only a document's tables have a width to scroll to
    let full = view(|v| {
        v.layout.as_ref().map_or(0, |(_, _, lines, ..)| {
            lines.iter().filter_map(|l| l.table.as_ref()).map(|(_, widths)| widths.iter().sum::<i32>()).max().unwrap_or(0)
        })
    });
    clamp_scroll(offset, full, total, area);
    view(|v| {
        if std::mem::take(&mut v.to_end) {
            v.y = v.max_y;
        }
    });
    if kind == TextKind::Document {
        view(|v| v.x = v.x.clamp(0, (full - (area.right - area.left)).max(0)));
    }
    let md = kind == TextKind::Markdown;
    if md {
        // no further than the longest code line's end, or its plate would be left empty
        view(|v| {
            let long = v.layout.as_ref().and_then(|l| l.2.iter().map(|l| l.w).max()).unwrap_or(0);
            v.x = v.x.clamp(0, (long + 2 * md_px(CODE_PAD, &b, dpi) - width).max(0));
        });
    }
    let (sy, sx) = view(|v| (v.y, v.x));
    clip(dc, area, || {
        if let (Some(p), Some((w, h))) = (pic, pic_size) {
            let x = (area.left + area.right - w) / 2;
            let y = area.top - sy;
            blit_bgra(dc, RECT { left: x, top: y, right: x + w, bottom: y + h }, p.w, p.h, &p.bgra);
        }
        let sy = sy - offset;
        view(|v| {
            let Some((_, _, lines, ..)) = v.layout.as_ref() else { return };
            let first = lines.partition_point(|l| l.y + l.h < sy);
            for (i, l) in lines.iter().enumerate().skip(first).take_while(|(_, l)| l.y - sy < area.bottom - area.top) {
                let top = area.top + l.y - sy;
                if md {
                    let mono = |i: usize| lines.get(i).is_some_and(|l| l.style == Style::Mono);
                    let edges = (i == 0 || !mono(i - 1), !mono(i + 1));
                    paint_md(dc, RECT { left: area.left, top, right: area.left + width, bottom: top + l.h }, l, edges, sx, &b, dpi);
                    continue;
                }
                if let Some((rows, widths)) = &l.table {
                    let first = ((area.top - top).max(0) / rh) as usize;
                    let shown = ((area.bottom - area.top) / rh + 2) as usize;
                    for (row_no, row) in rows.iter().enumerate().skip(first).take(shown) {
                        let row_top = top + row_no as i32 * rh;
                        let mut x = area.left - sx;
                        for (col, w) in widths.iter().enumerate() {
                            if x + w > area.left && x < area.right {
                                let cell = row.get(col).map(String::as_str).unwrap_or("");
                                let rect = RECT { left: x + s(7), top: row_top, right: x + w - s(7), bottom: row_top + rh };
                                crate::draw::text(dc, rect, cell, b.base, pal().text, DT_LEFT);
                                fill(dc, RECT { left: x + w - 1, top: row_top, right: x + w, bottom: row_top + rh }, pal().line);
                                fill(dc, RECT { left: x, top: row_top + rh - 1, right: x + w, bottom: row_top + rh }, pal().line);
                            }
                            x += w;
                        }
                        fill(dc, RECT { left: area.left - sx, top: row_top, right: area.left - sx + 1, bottom: row_top + rh }, pal().line);
                    }
                    let table_width: i32 = widths.iter().sum();
                    fill(dc, RECT { left: area.left - sx, top, right: area.left - sx + table_width, bottom: top + 1 }, pal().line);
                    continue;
                }
                if gutter > 0 {
                    let g = RECT { left: area.left, top, right: area.left + gutter - s(10), bottom: top + l.h };
                    text_flags(dc, g, &l.no.to_string(), b.styled[0], pal().sub, DT_RIGHT | DT_SINGLELINE);
                }
                let mono = l.style == Style::Mono;
                let left = area.left + gutter - if mono { sx } else { 0 };
                if !l.inks.is_empty() && !HC_ON.load(Ordering::Relaxed) {
                    paint_inks(dc, left, top, area.right, l, b.styled[0]);
                    continue;
                }
                let r = RECT { left, top, right: if mono { left + 100_000 } else { area.right - s(8) }, bottom: top + l.h };
                let flags = if mono { DT_SINGLELINE | DT_EXPANDTABS } else { WRAP };
                text_flags(dc, r, &l.text, style_font(l.style, &b), pal().text, flags);
            }
        });
        if cut || capped {
            let y = area.top - sy + if tail { -offset } else { total - offset - s(24) };
            let r = RECT { left: area.left, top: y, right: area.right, bottom: y + s(24) };
            // the line limit is where the text stops on screen, so it is the one said when both apply
            let note = cut_note(tail, capped, end_key, KO.load(Ordering::Relaxed));
            text_flags(dc, r, &note, font, pal().sub, DT_SINGLELINE);
        }
    });
}

// A code line piece by piece, each where the last one ended; tab stops count from the line's start, as DrawTextW's.
unsafe fn paint_inks(dc: HDC, left: i32, top: i32, right: i32, l: &Line, font: HFONT) {
    let [teal, _, _, blue, orange, green] = KIND_INK[DARK_ON.load(Ordering::Relaxed) as usize];
    let old = SelectObject(dc, font.into());
    SetBkMode(dc, TRANSPARENT);
    let (mut x, mut at) = (left, 0);
    let ends = l.inks.iter().flat_map(|(r, ink)| [(r.start, None), (r.end, Some(ink))]);
    for (end, ink) in ends.chain([(l.text.len(), None)]) {
        if x > right {
            break;
        }
        let w: Vec<u16> = l.text[at..end].encode_utf16().collect();
        at = end;
        if w.is_empty() {
            continue;
        }
        let rgb = match ink {
            None => pal().text,
            Some(Ink::Comment) => green,
            Some(Ink::Str) => orange,
            Some(Ink::Key) => blue,
            Some(Ink::Num) => teal,
        };
        SetTextColor(dc, cref(rgb));
        x += TabbedTextOutW(dc, x, top, &w, None, left) & 0xFFFF; // height << 16 | width
    }
    SelectObject(dc, old);
}

/// Whether a table's cell is a number, to stand at the right: "1,234.5", "-3", "85.3%".
pub(crate) fn number_cell(cell: &str) -> bool {
    cell.strip_suffix('%').unwrap_or(cell).replace(',', "").parse::<f64>().is_ok()
}

// One markdown line in its box r, as layout measured it. edges: a code line is its block's first / last;
// sx: how far code is scrolled sideways (its plate stays).
unsafe fn paint_md(dc: HDC, r: RECT, l: &Line, edges: (bool, bool), sx: i32, b: &BodyFont, dpi: i32) {
    let font = style_font(l.style, b);
    let line = pal().line;
    if let Some((rows, widths)) = &l.table {
        let head = l.style == Style::Head;
        let (px, py) = (md_px(CELL_PAD.0, b, dpi), md_px(CELL_PAD.1, b, dpi));
        let row = RECT { right: r.left + widths.iter().sum::<i32>(), ..r };
        if head {
            fill(dc, row, pal().pill);
            fill(dc, RECT { bottom: row.top + 1, ..row }, line);
        }
        fill(dc, RECT { top: row.bottom - 1, ..row }, line);
        fill(dc, RECT { right: row.left + 1, ..row }, line);
        let mut x = row.left;
        for (cell, w) in rows.iter().flatten().zip(widths) {
            let number = !head && number_cell(cell);
            let c = RECT { left: x + px, top: row.top + py, right: x + w - px, bottom: row.bottom };
            text_flags(dc, c, cell, font, pal().text, WRAP | if number { DT_RIGHT } else { DT_LEFT });
            x += w;
            fill(dc, RECT { left: x - 1, right: x, ..row }, line);
        }
        return;
    }
    let (inset, words) = md_words(dc, l.style, &l.text, r.right - r.left, b, dpi);
    let at = RECT { left: r.left + inset, ..r };
    match l.style {
        Style::Rule => {
            let y = (r.top + r.bottom) / 2;
            fill(dc, RECT { top: y, bottom: y + 1, ..r }, line);
        }
        Style::Mono => {
            fill(dc, r, pal().pill);
            fill(dc, RECT { right: r.left + 1, ..r }, line);
            fill(dc, RECT { left: r.right - 1, ..r }, line);
            if edges.0 {
                fill(dc, RECT { bottom: r.top + 1, ..r }, line);
            }
            if edges.1 {
                fill(dc, RECT { top: r.bottom - 1, ..r }, line);
            }
            let saved = SaveDC(dc);
            IntersectClipRect(dc, r.left + 1, r.top, r.right - 1, r.bottom);
            let top = r.top + if edges.0 { md_px(CODE_PAD, b, dpi) / 2 } else { 0 };
            let left = at.left - sx;
            text_flags(dc, RECT { left, top, right: left + 100_000, ..r }, words, font, pal().text, DT_SINGLELINE | DT_EXPANDTABS);
            _ = RestoreDC(dc, saved);
        }
        Style::Quote => {
            fill(dc, RECT { right: r.left + md_px(3, b, dpi).max(1), ..r }, line);
            text_flags(dc, at, words, font, pal().sub, WRAP);
        }
        _ => {
            if l.style == Style::Bullet {
                let mark = RECT { left: at.left - text_w(dc, BULLET, font), ..r };
                text_flags(dc, mark, BULLET, font, pal().text, DT_SINGLELINE);
            }
            text_flags(dc, at, words, font, pal().text, WRAP);
        }
    }
}

/// Whether a table scrolled down `sy` px keeps its first row on top: not in a view under four rows high, where it
/// would cover too much of the rest.
pub(crate) fn pinned_head(sy: i32, rh: i32, page: i32, rows: usize) -> bool {
    sy > 0 && rows > 1 && page >= 4 * rh
}

/// How far PgDn / PgUp go: most of the stage; under a pinned first row no further than the rows it leaves in sight.
pub(crate) fn page_step(stage: i32, page: i32, pin: i32) -> i32 {
    let step = stage * 9 / 10;
    if pin > 0 { step.min(page) - pin } else { step }
}

// A grid: column widths from the first rows' text, the first row as a header that stays on top, scrolled both ways.
unsafe fn paint_table(dc: HDC, area: RECT, rows: &[Vec<String>], cut: bool, font: HFONT, dpi: i32) {
    let s = |v: i32| v * dpi / 96;
    let BodyFont { base: font, styled: f, fh, pct } = body_fonts(dc, dpi, font);
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if cols == 0 {
        text(dc, area, tr("Empty", "비어 있음"), font, pal().sub, DT_CENTER);
        return;
    }
    let mut widths = vec![s(36); cols];
    for (k, r) in rows.iter().take(200).enumerate() {
        for (c, cell) in r.iter().enumerate() {
            let w = text_w(dc, cell, if k == 0 { f[1] } else { font }) + s(14);
            widths[c] = widths[c].max(w.min(s(260) * pct / 100));
        }
    }
    let num = text_w(dc, &rows.len().to_string(), font) + s(14);
    let rh = fh + s(8);
    let total = rh * rows.len() as i32 + if cut { rh } else { 0 };
    let full: i32 = num + widths.iter().sum::<i32>();
    clamp_scroll(0, full, total, area);
    let pins = |sy: i32| pinned_head(sy, rh, area.bottom - area.top, rows.len());
    view(|v| {
        v.x = v.x.min((full - (area.right - area.left)).max(0)).max(0);
        v.pin = if pins(1) { rh } else { 0 }; // at the top too: the first PgDn ends under the pinned row
    });
    let (sy, sx) = view(|v| (v.y, v.x));
    clip(dc, area, || {
        let first = (sy / rh) as usize;
        let shown = ((area.bottom - area.top) / rh + 2) as usize;
        let row_at = |k: usize, r: &[String], top: i32| {
            let row = RECT { left: area.left, top, right: area.right, bottom: top + rh };
            if k == 0 {
                fill(dc, row, pal().pill);
            }
            fill(dc, RECT { top: row.bottom - 1, ..row }, pal().line);
            text(dc, RECT { left: area.left, right: area.left + num - s(6), ..row }, &(k + 1).to_string(), font, pal().sub, DT_RIGHT);
            let mut x = area.left + num - sx;
            for (c, w) in widths.iter().enumerate() {
                if x + w > area.left + num && x < area.right {
                    let cell = r.get(c).map(String::as_str).unwrap_or("");
                    let cr = RECT { left: (x + s(7)).max(area.left + num), top, right: x + w - s(7), bottom: top + rh };
                    let right = k > 0 && number_cell(cell);
                    text(dc, cr, cell, if k == 0 { f[1] } else { font }, pal().text, if right { DT_RIGHT } else { DT_LEFT });
                    fill(dc, RECT { left: x + w - 1, top, right: x + w, bottom: top + rh }, pal().line);
                }
                x += w;
            }
        };
        for (k, r) in rows.iter().enumerate().skip(first).take(shown) {
            row_at(k, r, area.top + k as i32 * rh - sy);
        }
        if cut {
            let top = area.top + rows.len() as i32 * rh - sy;
            let r = RECT { left: area.left + s(6), top, right: area.right, bottom: top + rh };
            text(dc, r, tr("… more rows or columns not shown", "… 이후 행·열은 생략"), font, pal().sub, DT_LEFT);
        }
        if pins(sy) {
            row_at(0, &rows[0], area.top);
            let bottom = area.top + rh;
            fill(dc, RECT { top: bottom - (dpi / 96).max(1), bottom, ..area }, blend(pal().sub, pal().line, 0.5));
        }
    });
}

/// An archive entry's name split at its last '/': its folders (None: at the top), the file's own name.
/// "/a.txt" stays whole: empty folders would be an empty text to GDI.
pub(crate) fn split_dir(name: &str) -> (Option<&str>, &str) {
    name.rsplit_once('/').filter(|(d, _)| !d.is_empty()).map_or((None, name), |(d, n)| (Some(d), n))
}

/// How wide the folders before a name may be in a row `room` wide, `slash` between them: they give way before the
/// name does, down to a lone '…' (`dots` wide). None: no room for them at all, the name has the whole row.
pub(crate) fn dir_room(room: i32, dir: i32, slash: i32, dots: i32, name: i32) -> Option<i32> {
    let left = room - slash - name;
    if left >= dir { Some(dir) } else { (left >= dots).then_some(left) }
}

// tiles: pictures in a grid above the rows, scrolling with them; the text size leaves them as they are.
unsafe fn paint_list(dc: HDC, area: RECT, rows: &[(String, String)], icons: &[i32], tiles: &[Tile], ilist: Option<&IImageList>, font: HFONT, dpi: i32) {
    let s = |v: i32| v * dpi / 96;
    let BodyFont { base: font, fh, pct, .. } = body_fonts(dc, dpi, font);
    let rh = fh + s(8);
    let top0 = area.top;
    if rows.is_empty() {
        text(dc, area, tr("Empty", "비어 있음"), font, pal().sub, DT_CENTER);
        return;
    }
    let page = area.bottom - top0;
    let (cells, head) = tile_grid(area.right - area.left, tiles.len(), dpi);
    clamp_scroll(head, 0, head + rh * rows.len() as i32, area);
    let sy = view(|v| v.y);
    let sw = s(90) * pct / 100;
    let side = s(16).max(s(16) * pct / 100).min(rh); // not under 16 dip with small text: the icons would blur
    let (slash, dots) = (text_w(dc, "/", font), text_w(dc, "…", font));
    clip(dc, RECT { top: top0, ..area }, || {
        for (c, t) in cells.iter().zip(tiles) {
            let c = RECT { left: area.left + c.left, top: top0 + c.top - sy, right: area.left + c.right, bottom: top0 + c.bottom - sy };
            if c.bottom > top0 && c.top < area.bottom {
                paint_tile(dc, c, t, ilist.zip(icons.get(t.row).copied()), dpi);
            }
        }
        for (k, (name, size)) in rows.iter().enumerate().skip(((sy - head).max(0) / rh) as usize).take((page / rh + 2) as usize) {
            let top = top0 + head + k as i32 * rh - sy;
            let r = RECT { left: area.left, top, right: area.right, bottom: top + rh };
            if k % 2 == 1 {
                fill(dc, RECT { left: r.left - s(8), right: r.right + s(8), ..r }, blend(pal().card, pal().bg, 0.45));
            }
            if let (Some(il), Some(&ix)) = (ilist, icons.get(k).filter(|&&ix| ix >= 0)) {
                let y = top + (rh - side) / 2;
                shell_icon(dc, il, ix, RECT { left: r.left, top: y, right: r.left + side, bottom: y + side });
            }
            let mut at = RECT { left: r.left + side + s(8), right: r.right - sw - s(8), ..r };
            let (dir, file) = split_dir(name);
            if let Some(dir) = dir {
                if let Some(w) = dir_room(at.right - at.left, text_w(dc, dir, font), slash, dots, text_w(dc, file, font)) {
                    // the name follows what is left of the folders, without a gap
                    let shown = text_shown(dc, RECT { right: at.left + w, ..at }, dir, font, pal().sub, DT_LEFT);
                    at.left += text_w(dc, &shown, font).min(w);
                    text(dc, RECT { right: at.left + slash, ..at }, "/", font, pal().sub, DT_LEFT);
                    at.left += slash;
                }
            }
            text(dc, at, file, font, pal().text, DT_LEFT);
            text(dc, RECT { left: r.right - sw, ..r }, size, font, pal().sub, DT_RIGHT);
        }
    });
}

// One cell of the grid: the picture filling it, a plain plate until it comes, its type's icon when there is none.
unsafe fn paint_tile(dc: HDC, c: RECT, t: &Tile, icon: Option<(&IImageList, i32)>, dpi: i32) {
    if let TilePic::Made(p) = &t.pic {
        checker(dc, c, c, (8 * dpi / 96).max(1));
        // a small picture is enlarged, and draw_pix may reach past the cell by part of one of its pixels
        clip(dc, c, || draw_pix(dc, cover_crop(p.w, p.h, c), c, p));
    } else {
        fill(dc, c, pal().pill);
    }
    if let (TilePic::Missing, Some((il, ix))) = (&t.pic, icon.filter(|i| i.1 >= 0)) {
        let side = 32 * dpi / 96;
        let (x, y) = ((c.left + c.right - side) / 2, (c.top + c.bottom - side) / 2);
        shell_icon(dc, il, ix, RECT { left: x, top: y, right: x + side, bottom: y + side });
    }
    frame(dc, c, 1, pal().line);
}

// Big icon (or thumbnail) on the left, the facts beside it.
unsafe fn paint_card(dc: HDC, area: RECT, icon: Option<&Pix>, rows: &[(String, String)], font: HFONT, dpi: i32) {
    let s = |v: i32| v * dpi / 96;
    let BodyFont { base: font, fh, .. } = body_fonts(dc, dpi, font);
    // drawn at its own size (only shrunk if it doesn't fit): scaling an icon blurs and fringes it
    let side = icon.map_or(s(96), |p| p.w.max(p.h)).min((area.right - area.left) / 3).min(area.bottom - area.top);
    // icon and facts as one block, centred
    let lw = rows.iter().map(|(l, _)| text_w(dc, l, font)).max().unwrap_or(0) + s(16);
    let lw = lw.min((area.right - area.left - side - s(40)) / 2); // big labels leave the values room
    let vw = rows.iter().map(|(_, v)| text_w(dc, v, font)).max().unwrap_or(0);
    let block = side + s(32) + lw + vw;
    let x0 = area.left + ((area.right - area.left - block) / 2).max(s(8));
    if let Some(p) = icon {
        let k = (side as f32 / p.w.max(p.h) as f32).min(1.0);
        let (dw, dh) = ((p.w as f32 * k) as i32, (p.h as f32 * k) as i32);
        let (x, y) = (x0 + (side - dw) / 2, area.top + (area.bottom - area.top - dh) / 2);
        blit_bgra(dc, RECT { left: x, top: y, right: x + dw, bottom: y + dh }, p.w, p.h, &p.bgra);
    }
    let left = x0 + side + s(32);
    let rh = fh + s(8);
    let page = area.bottom - area.top;
    let old = SelectObject(dc, font.into());
    let heights: Vec<i32> = rows
        .iter()
        .map(|(_, value)| {
            let mut w: Vec<u16> = value.encode_utf16().collect();
            let mut calc = RECT { left: left + lw, top: 0, right: area.right, bottom: rh * 3 };
            DrawTextW(dc, &mut w, &mut calc, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL);
            (calc.bottom - calc.top).clamp(rh - s(8), rh * 3 - s(8)) + s(8)
        })
        .collect();
    SelectObject(dc, old);
    // big text can be taller than the plate: then it starts at the top and scrolls
    let height: i32 = heights.iter().sum();
    let start = ((page - rh * rows.len() as i32).max(0) / 2).min((page - height).max(0));
    clamp_scroll(0, 0, start + height, area);
    let mut y = area.top + start - view(|v| v.y);
    clip(dc, area, || {
        for ((label, value), h) in rows.iter().zip(heights) {
            text(dc, RECT { left, top: y, right: left + lw, bottom: y + rh }, label, font, pal().sub, DT_LEFT);
            let v = RECT { left: left + lw, top: y + s(4), right: area.right, bottom: y + rh * 3 };
            text_flags(dc, v, value, font, pal().text, DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS);
            y += h;
        }
    });
}

/// The part of a picture drawn at `to` that falls inside `clip`: (source x0, y0, x1, y1) and where that part goes.
/// Zoomed in, only what shows is copied and stretched, not the whole picture.
pub(crate) fn visible_part(to: RECT, clip: RECT, w: i32, h: i32) -> Option<([i32; 4], RECT)> {
    let (dw, dh) = ((to.right - to.left).max(1) as i64, (to.bottom - to.top).max(1) as i64);
    let (l, t) = (clip.left.max(to.left), clip.top.max(to.top));
    let (r, b) = (clip.right.min(to.right), clip.bottom.min(to.bottom));
    if l >= r || t >= b || w <= 0 || h <= 0 {
        return None;
    }
    let src = |d: i32, o: i32, n: i64, len: i64| ((d - o) as i64 * n / len) as i32;
    let x0 = src(l, to.left, w as i64, dw);
    let y0 = src(t, to.top, h as i64, dh);
    let x1 = (((r - to.left) as i64 * w as i64 + dw - 1) / dw).min(w as i64) as i32;
    let y1 = (((b - to.top) as i64 * h as i64 + dh - 1) / dh).min(h as i64) as i32;
    let dst = |sv: i32, o: i32, n: i64, len: i64| o + (sv as i64 * len / n) as i32;
    let at = RECT { left: dst(x0, to.left, w as i64, dw), top: dst(y0, to.top, h as i64, dh), right: dst(x1, to.left, w as i64, dw), bottom: dst(y1, to.top, h as i64, dh) };
    Some(([x0, y0, x1, y1], at))
}

pub(crate) unsafe fn draw_pix(dc: HDC, to: RECT, clip: RECT, p: &Pix) {
    let Some(([x0, y0, x1, y1], at)) = visible_part(to, clip, p.w, p.h) else { return };
    if (x0, y0, x1, y1) == (0, 0, p.w, p.h) {
        return blit_bgra(dc, to, p.w, p.h, &p.bgra);
    }
    let row = (x1 - x0) as usize * 4;
    let mut part = Vec::with_capacity(row * (y1 - y0) as usize);
    for y in y0..y1 {
        let from = (y * p.w + x0) as usize * 4;
        part.extend_from_slice(&p.bgra[from..from + row]);
    }
    blit_bgra(dc, at, x1 - x0, y1 - y0, &part);
}

// Records what is shown and how big, keeps the scroll inside it; returns the scroll.
fn canvas(c: Canvas, area: RECT, cw: i32, ch: i32) -> (i32, i32) {
    view(|v| {
        (v.canvas, v.content, v.page) = (c, (cw, ch), (area.right - area.left, area.bottom - area.top));
        v.max_y = (ch - v.page.1).max(0);
        v.x = v.x.clamp(0, (cw - v.page.0).max(0));
        v.y = v.y.clamp(0, v.max_y);
        (v.x, v.y)
    })
}

/// The squares behind a picture's transparent parts, in both themes: mid greys, so that black and white both
/// read on them at 3:1 or better.
pub(crate) const CHECKER: [u32; 2] = [0x7A7A7A, 0x8C8C8C];

/// 2×2 squares, the piece checker() repeats.
pub(crate) fn checker_pix(cell: i32) -> Pix {
    let n = cell * 2;
    let bgra = (0..n * n).flat_map(|i| (CHECKER[((i % n / cell + i / n / cell) % 2) as usize] | 0xFF00_0000).to_le_bytes()).collect();
    Pix { w: n, h: n, bgra }
}

/// Squares over the part of `to` inside `clip`, counted from `to`'s top left corner, so they move with the picture.
pub(crate) unsafe fn checker(dc: HDC, to: RECT, clip: RECT, cell: i32) {
    let r = RECT { left: to.left.max(clip.left), top: to.top.max(clip.top), right: to.right.min(clip.right), bottom: to.bottom.min(clip.bottom) };
    if r.left >= r.right || r.top >= r.bottom {
        return;
    }
    let Some(bmp) = pix_bitmap(&checker_pix(cell)) else { return };
    let brush = CreatePatternBrush(bmp);
    if !brush.is_invalid() {
        // brush origins are device points, and a buffer for part of the window (a GIF's next frame) starts elsewhere
        let mut at = [POINT { x: to.left, y: to.top }];
        _ = LPtoDP(dc, &mut at);
        let mut old = POINT::default();
        _ = SetBrushOrgEx(dc, at[0].x.rem_euclid(cell * 2), at[0].y.rem_euclid(cell * 2), Some(&mut old));
        FillRect(dc, &r, brush);
        _ = SetBrushOrgEx(dc, old.x, old.y, None);
        _ = DeleteObject(brush.into());
    }
    _ = DeleteObject(bmp.into());
}

// A picture shrunk to fit if the shell handed back something bigger, never enlarged; then zoomed. vector: an SVG,
// which can be drawn at any size.
unsafe fn paint_pic(dc: HDC, st: RECT, p: &Pix, vector: bool, sharp: Option<&Pix>, k: f32, dpi: i32) -> Option<Sharp> {
    let (aw, ah) = (st.right - st.left, st.bottom - st.top);
    let fit = (aw as f32 / p.w as f32).min(ah as f32 / p.h as f32).min(1.0);
    let (dw, dh) = ((p.w as f32 * fit * k) as i32, (p.h as f32 * fit * k) as i32);
    let (sx, sy) = canvas(Canvas::Pic, st, dw, dh);
    let (x, y) = (origin(st.left, aw, dw, sx, true), origin(st.top, ah, dh, sy, true));
    let r = RECT { left: x, top: y, right: x + dw, bottom: y + dh };
    clip(dc, st, || {
        checker(dc, r, st, (8 * dpi / 96).max(1));
        draw_pix(dc, r, st, sharp.unwrap_or(p));
        frame(dc, RECT { left: x - 1, top: y - 1, right: x + dw + 1, bottom: y + dh + 1 }, 1, pal().line);
    });
    // a picture smaller than the stage came at its own size: there is no sharper one
    let whole = !vector && p.w < aw - 2 && p.h < ah - 2;
    (!whole).then(|| sharp_size(p.w, p.h, aw, ah, k)).flatten().map(|(w, h)| Sharp { gen: 0, pdf: false, pages: vec![0], w, h })
}

// PDF pages one under another, each its own sheet of paper on the stage.
// total: pages to draw (at most PDF_MAX); all: pages in the document, said under the last one when more.
unsafe fn paint_pages(dc: HDC, area: RECT, pages: &[Pix], sharp: &[(u32, Pix)], total: u32, all: u32, font: HFONT, dpi: i32, k: f32) -> Option<Sharp> {
    let s = |v: i32| v * dpi / 96;
    let aw = area.right - area.left;
    let gap = (s(16) as f32 * k) as i32;
    // still rendering, or every page drawn of a document longer than that
    let more = (pages.len() as u32) < total || all > total;
    let size = |p: &Pix| {
        let w = p.w.min(aw);
        ((w as f32 * k) as i32, ((p.h * w / p.w.max(1)) as f32 * k) as i32)
    };
    let cw = pages.iter().map(|p| size(p).0).max().unwrap_or(0);
    let height: i32 = pages.iter().map(|p| size(p).1 + gap).sum::<i32>() - gap + if more { s(48) } else { 0 };
    let (sx, sy) = canvas(Canvas::Pages, area, cw, height);
    let x0 = origin(area.left, aw, cw, sx, true);
    let mut shown = Vec::new();
    clip(dc, area, || {
        let mut y = area.top - sy;
        for (i, p) in pages.iter().enumerate() {
            let (w, h) = size(p);
            let x = x0 + (cw - w) / 2;
            if y + h > area.top && y < area.bottom {
                let r = RECT { left: x, top: y, right: x + w, bottom: y + h };
                let better = sharp.iter().find(|(n, _)| *n == i as u32).map(|(_, p)| p);
                draw_pix(dc, r, area, better.unwrap_or(p));
                frame(dc, RECT { left: r.left - 1, top: r.top - 1, right: r.right + 1, bottom: r.bottom + 1 }, 1, pal().line);
                shown.push(i as u32);
            }
            y += h + gap;
        }
        if more {
            let r = RECT { left: area.left, top: y, right: area.right, bottom: y + s(32) };
            let t = if (pages.len() as u32) < total {
                format!("{} {} / {}", tr("Rendering pages…", "페이지 그리는 중…"), pages.len(), total)
            } else {
                pages_note(total, all, KO.load(Ordering::Relaxed))
            };
            text(dc, r, &t, font, pal().sub, DT_CENTER);
        }
    });
    let p = pages.get(*shown.first()? as usize)?;
    shown.truncate(4);
    sharp_size(p.w, p.h, aw, area.bottom - area.top, k).map(|(w, h)| Sharp { gen: 0, pdf: true, pages: shown, w, h })
}

fn can_speak(j: &PeekJob) -> bool {
    matches!((&j.done, &j.req), (Some(d), Some(r)) if can_say(&d.body, &r.path))
}

pub(crate) unsafe fn paint_peek(h: HWND) {
    let ilist = small_ilist(); // before peek_job is held and outside app(..): the shell may send messages back
    let (dpi, font, icon_font, name, fh, accent) = app(|a| (a.dpi, a.font, a.icon_font, a.peek_name.clone(), a.fh, a.s.accent_now()));
    let (hosted, hover, hot, steps, pct, renaming, reading) = view(|v| (v.hosted, v.hover, v.hot, v.zoom, text_pct(v.text), v.rename.map(|r| r.1), v.reader.is_some()));
    let note = view(|v| v.note.clone());
    // Ctrl+F's box is open: the count beside it (None: nothing typed), and whether there is a match
    let finding = view(|v| v.find.as_ref().map(|f| (f.typed.then(|| find_label(f.at, f.hits.len(), f.part, KO.load(Ordering::Relaxed))), f.at.is_some())));
    let k = zoom_k(steps);
    let mut want = None;
    // each body says again what it scrolls: loading or a preview handler never shows the last file's bars
    view(|v| (v.canvas, v.content, v.page, v.pin) = (Canvas::None, (0, 0), (0, 0), 0));
    let picked = picked_now().filter(|_| renaming.is_none());
    buffered(h, |dc, rc| {
        let s = |v: i32| v * dpi / 96;
        let mut g = peek_geo(rc, dpi);
        let (field, _) = rename_rects(g.title, fh, dpi); // where the box is, before the picks' count narrows the title
        let f = fonts(dpi, font);
        fill(dc, rc, pal().bg);
        frame(dc, rc, 1, pal().line);
        // picking: how many are selected, left of the ×; ✓ on the selection colour when the file shown is one of them
        if let Some((on, n)) = picked {
            let label = match (on, KO.load(Ordering::Relaxed)) {
                (true, _) => sel_count(n),
                (_, true) => format!("{}개 선택", sel_count(n)),
                (_, false) => format!("{} selected", sel_count(n)),
            };
            let tick = if on { s(18) } else { 0 };
            let mid = (g.title.top + g.title.bottom) / 2;
            let c = RECT { left: g.title.right - text_w(dc, &label, font) - tick - s(16), top: mid - fh / 2 - s(4), right: g.title.right, bottom: mid + fh / 2 + s(4) };
            let (bg, ink) = if on { (accent, on_color(accent)) } else { (blend(pal().bg, accent, 0.18), pal().text) };
            round_fill(dc, c, s(3), bg, pal().bg);
            if on {
                text(dc, RECT { left: c.left + s(8), right: c.left + s(8) + s(14), ..c }, ICON_CHECK, icon_font, ink, DT_CENTER);
            }
            text(dc, RECT { left: c.left + s(8) + tick, ..c }, &label, font, ink, DT_LEFT);
            g.title.right = c.left - s(12);
        }
        let j = peek_job();
        let gen = j.gen;
        // header: icon, name in bold, the facts after it in the secondary colour
        if let (Some(p), Some(il)) = (j.done.as_ref().filter(|p| p.icon >= 0), &ilist) {
            shell_icon(dc, il, p.icon, g.icon);
        }
        let room = g.title.right - g.title.left;
        if let Some(problem) = renaming {
            // F2: the name box on a field, its complaint (or how to finish) after it
            fill(dc, field, pal().pill);
            frame(dc, field, 1, accent);
            let after = RECT { left: field.right + s(16), ..g.title };
            match problem {
                Some(p) => text(dc, after, p, f[1], pal().text, DT_LEFT),
                None => text(dc, after, tr("Enter: rename   Esc: cancel", "Enter: 바꾸기   Esc: 취소"), font, pal().sub, DT_LEFT),
            }
        } else if let Some((label, hit)) = &finding {
            fill(dc, field, pal().pill);
            frame(dc, field, 1, accent);
            let after = RECT { left: field.right + s(16), ..g.title };
            match note.as_ref().or(label.as_ref()) {
                Some(t) => text(dc, after, t, font, if *hit || note.is_some() { pal().text } else { pal().warn }, DT_LEFT),
                None => text(dc, after, tr("Enter: next   Shift+Enter: previous   Esc: back", "Enter: 다음   Shift+Enter: 이전   Esc: 돌아가기"), font, pal().sub, DT_LEFT),
            }
        } else {
            // a note is a whole sentence: a long name makes room for it
            let name_w = text_w(dc, &name, f[1]).min(room * if note.is_some() { 3 } else { 6 } / 10);
            text(dc, RECT { right: g.title.left + name_w, ..g.title }, &name, f[1], pal().text, DT_LEFT);
            let facts = RECT { left: g.title.left + name_w + s(16), ..g.title };
            if let Some(note) = &note {
                text(dc, facts, note, font, pal().text, DT_LEFT);
            } else if let Some(p) = &j.done {
                let mut meta = p.meta.clone();
                match zoom_of(Some(&p.body)) {
                    ZoomOf::Picture if steps != 0 => meta.push(format!("{:.0}%", k * 100.0)),
                    ZoomOf::Text if pct != 100 => meta.push(text_note(pct, KO.load(Ordering::Relaxed))),
                    _ => {}
                }
                let mut line = meta.join("   ·   ");
                // drawn only, and only where they fit: a screen reader has them from open_peek, not with every file
                let flip = j.req.as_ref().filter(|_| !reading).and_then(|r| svg_other(r, &p.body));
                let flip = flip.map(|code| if code { tr("Ctrl+U: show the code", "Ctrl+U: 코드 보기") } else { tr("Ctrl+U: show the picture", "Ctrl+U: 그림 보기") });
                let tab = has_text(&p.body).then(|| if reading { tr("Esc: back", "Esc: 돌아가기") } else { tr("Tab: select and copy text", "Tab: 글 선택·복사") });
                for hint in flip.into_iter().chain(tab) {
                    let more = format!("{line}   ·   {hint}");
                    if text_w(dc, &more, font) <= facts.right - facts.left {
                        line = more;
                    }
                }
                text(dc, facts, &line, font, pal().sub, DT_LEFT);
            }
        }
        if hot == Hot::Close {
            fill(dc, g.close, blend(pal().bg, pal().text, 0.08));
        }
        text(dc, g.close, ICON_CLOSE, icon_font, if hot == Hot::Close { pal().text } else { pal().sub }, DT_CENTER);
        if can_speak(&j) {
            let (on, hot) = (speaking(), hot == Hot::Speak);
            if hot {
                fill(dc, g.speak, blend(pal().bg, pal().text, 0.08));
            }
            text(dc, g.speak, if on { ICON_STOP } else { ICON_SPEAK }, icon_font, if on || hot { pal().text } else { pal().sub }, DT_CENTER);
        }
        // content: pictures and pages on the stage; everything else on a plate, as panes are
        let plate = || {
            fill(dc, g.stage, pal().card);
            frame(dc, g.stage, 1, pal().line);
        };
        match j.done.as_ref().map(|p| &p.body) {
            // zoomed in, the sharper pictures stand in for the fitted ones
            Some(Body::Pic(p)) => want = paint_pic(dc, g.stage, p, j.req.as_ref().is_some_and(|r| is_svg(&r.path)), j.sharp.first().filter(|_| steps > 0).map(|x| &x.1), k, dpi),
            Some(Body::Pages { pages, total, all }) => {
                want = paint_pages(dc, g.stage, pages, if steps > 0 { &j.sharp } else { &[] }, *total, *all, font, dpi, k);
            }
            Some(Body::Text { text: t, kind, cut }) => {
                plate();
                let end_key = j.req.as_ref().is_some_and(|r| has_tail(&r.path));
                paint_text(dc, g.inner, gen, t, *kind, *cut, end_key, font, dpi, None);
            }
            Some(Body::Document { pic, text: t, cut }) => {
                plate();
                paint_text(dc, g.inner, gen, t, TextKind::Document, *cut, false, font, dpi, pic.as_ref());
            }
            Some(Body::Table { rows, cut, .. }) => {
                plate();
                paint_table(dc, g.inner, rows, *cut, font, dpi);
            }
            Some(Body::List { rows, icons, tiles, .. }) => {
                plate();
                paint_list(dc, g.inner, rows, icons, tiles, ilist.as_ref(), font, dpi);
            }
            Some(Body::Card { icon, rows }) => {
                plate();
                paint_card(dc, g.inner, icon.as_ref(), rows, font, dpi);
            }
            Some(Body::Handler(_)) => {
                plate();
                if hosted != Some(gen) {
                    text(dc, g.stage, tr("Opening…   Esc: cancel", "여는 중…   Esc: 취소"), font, pal().sub, DT_CENTER);
                }
            }
            None => {
                let hung = j.req.as_ref().is_some_and(|r| {
                    let v = vol_key(&r.path);
                    peek_hung(PEEK_RELAY.blocked(&v), PEEK_RELAY.busy_for(&v), r.fetch)
                });
                let t = if hung {
                    tr("This place is not responding — ←/→: other files   Esc: close", "이 위치가 응답하지 않습니다 — ←/→: 다른 파일 보기   Esc: 닫기")
                } else {
                    tr("Loading…", "불러오는 중…")
                };
                text(dc, g.stage, t, font, pal().sub, DT_CENTER)
            }
        }
        drop(j);
        if reading {
            view(|v| (v.content, v.page, v.pin) = ((0, 0), (0, 0), 0)); // the box has its own scrollbars
        }
        let (canvas, page, content, sx, sy) = view(|v| (v.canvas, v.page, v.content, v.x, v.y));
        // over a picture the thumb needs a track to stand out; on the plate it is alone in the margin
        let track = canvas != Canvas::None;
        let under = if track { pal().bg } else { pal().card };
        let [vb, hb] = zoom_bars(g.stage, page, content, dpi);
        for (bar, vertical) in [(vb, true), (hb, false)] {
            let Some(b) = bar else { continue };
            if track {
                fill(dc, b, under);
                frame(dc, b, 1, pal().line);
            }
            let t = if vertical {
                let (a, z) = thumb(b.top, b.bottom, page.1, content.1, sy, s(24));
                RECT { top: a, bottom: z, ..b }
            } else {
                let (a, z) = thumb(b.left, b.right, page.0, content.0, sx, s(24));
                RECT { left: a, right: z, ..b }
            };
            round_fill(dc, t, s(4), pal().sub, under);
        }
        // ‹ › while the mouse is over the popup, square like the app's buttons
        if hover {
            for (r, glyph, which) in [(g.prev, ICON_PREV, Hot::Prev), (g.next, ICON_NEXT, Hot::Next)] {
                let on = hot == which;
                fill(dc, r, if on { pal().card } else { pal().bg });
                frame(dc, r, 1, if on { pal().sub } else { pal().line });
                text(dc, r, glyph, icon_font, if on { pal().text } else { pal().sub }, DT_CENTER);
            }
        }
    });
    // what this zoom would look sharper with, asked for once it settles
    let gen = peek_job().gen;
    let want = want.filter(|_| steps > 0).map(|z| Sharp { gen, ..z });
    view(|v| v.zwant = want.clone());
    if want.is_some() && want != view(|v| v.zsent.clone()) {
        _ = SetTimer(Some(h), ZOOM_TIMER, 200, None);
    }
}

// Wheel, PgUp / PgDn, Home / End scroll; Shift+wheel sideways (tables, code).
unsafe fn scroll_peek(h: HWND, dy: i32, dx: i32) {
    view(|v| {
        v.y = v.y.saturating_add(dy).max(0);
        v.x = v.x.saturating_add(dx).max(0);
    });
    _ = InvalidateRect(Some(h), None, false);
}

// Zoomed and bigger than the stage: dragging it moves it around.
unsafe fn pannable(h: HWND) -> bool {
    let mut pt = POINT::default();
    _ = GetCursorPos(&mut pt);
    _ = ScreenToClient(h, &mut pt);
    let st = geo_of(h).stage;
    let on_bar = |dpi| view(|v| zoom_bars(st, v.page, v.content, dpi)).iter().flatten().any(|b| inside(*b, pt.x, pt.y));
    view(|v| v.zoom != 0 && v.canvas != Canvas::None && (v.content.0 > v.page.0 || v.content.1 > v.page.1))
        && inside(st, pt.x, pt.y)
        && !on_bar(app(|a| a.dpi))
}

// A press on a scrollbar grabs its thumb (on the track: the thumb jumps there first); on a zoomed picture, pans.
unsafe fn press(h: HWND, lp: LPARAM) {
    let (x, y) = ((lp.0 & 0xffff) as i16 as i32, (lp.0 >> 16 & 0xffff) as i16 as i32);
    let (st, dpi) = (geo_of(h).stage, app(|a| a.dpi));
    let (page, content, sx, sy) = view(|v| (v.page, v.content, v.x, v.y));
    let min = 24 * dpi / 96;
    let [vb, hb] = zoom_bars(st, page, content, dpi);
    let grab = |(a, b): (i32, i32), at: i32| if (a..b).contains(&at) { at - a } else { (b - a) / 2 };
    let drag = match (vb, hb) {
        (Some(b), _) if inside(b, x, y) => Drag::Bar { vertical: true, grab: grab(thumb(b.top, b.bottom, page.1, content.1, sy, min), y) },
        (_, Some(b)) if inside(b, x, y) => Drag::Bar { vertical: false, grab: grab(thumb(b.left, b.right, page.0, content.0, sx, min), x) },
        _ if pannable(h) => Drag::Pan { at: POINT { x, y }, x: sx, y: sy },
        _ => return,
    };
    view(|v| v.drag = Some(drag));
    SetCapture(h);
    drag_to(h, lp);
}

unsafe fn drag_to(h: HWND, lp: LPARAM) {
    let (x, y) = ((lp.0 & 0xffff) as i16 as i32, (lp.0 >> 16 & 0xffff) as i16 as i32);
    let (st, dpi) = (geo_of(h).stage, app(|a| a.dpi));
    let min = 24 * dpi / 96;
    let [vb, hb] = view(|v| zoom_bars(st, v.page, v.content, dpi));
    view(|v| {
        let ((vw, vh), (cw, ch)) = (v.page, v.content);
        match v.drag {
            Some(Drag::Pan { at, x: x0, y: y0 }) => {
                v.x = (x0 - (x - at.x)).clamp(0, (cw - vw).max(0));
                v.y = (y0 - (y - at.y)).clamp(0, (ch - vh).max(0));
            }
            Some(Drag::Bar { vertical: true, grab }) => {
                if let Some(b) = vb {
                    v.y = thumb_scroll(b.top, b.bottom, vh, ch, y - grab, min);
                    v.edge_at = None; // an end reached by the bar: the next wheel notch doesn't leave the file yet
                }
            }
            Some(Drag::Bar { vertical: false, grab }) => {
                if let Some(b) = hb {
                    v.x = thumb_scroll(b.left, b.right, vw, cw, x - grab, min);
                }
            }
            None => {}
        }
    });
    _ = InvalidateRect(Some(h), None, false);
}

pub(crate) extern "system" fn peek_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let page = || {
            let st = geo_of(h).stage;
            view(|v| page_step(st.bottom - st.top, v.page.1, v.pin))
        };
        let notch = |w: usize| ((w >> 16) as i16 as i32) * app(|a| a.fh) * 3 / 120;
        match msg {
            WM_PAINT => paint_peek(h),
            WM_ERASEBKGND => return LRESULT(1),
            // only a GIF's next frame, a video's scenes or a folder's next thumbnail: nothing new to host or to say
            WM_PEEK_DONE if lp.0 == 1 => _ = InvalidateRect(Some(h), Some(&geo_of(h).stage), false),
            // the kept picture's file has changed since: made again
            WM_PEEK_DONE if lp.0 == 2 => {
                if peek_job().gen == wp.0 {
                    ask_again(false, false);
                }
            }
            WM_PEEK_DONE => {
                start_handler(h, wp.0);
                _ = InvalidateRect(Some(h), None, false);
                say_peek(h, wp.0);
                look_ahead(wp.0);
            }
            WM_PEEK_HOSTED => handler_ready(h, wp.0, lp.0 != 0),
            WM_SPEAK_DONE => match speak_note(wp.0) {
                Some(note) => note_peek(h, note),
                None => _ = InvalidateRect(Some(h), None, false),
            },
            WM_MOUSEMOVE if view(|v| v.drag.is_some()) => drag_to(h, lp),
            WM_LBUTTONDOWN => press(h, lp),
            WM_CAPTURECHANGED => view(|v| v.drag = None),
            WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT && pannable(h) => _ = SetCursor(LoadCursorW(None, IDC_SIZEALL).ok()),
            WM_TIMER if wp.0 == ZOOM_TIMER => want_sharper(h),
            WM_TIMER if wp.0 == SETTLE_TIMER => settle(h),
            WM_TIMER if wp.0 == NOTE_TIMER => {
                _ = KillTimer(Some(h), NOTE_TIMER);
                view(|v| v.note = None);
                _ = InvalidateRect(Some(h), None, false);
            }
            WM_COMMAND if (wp.0 & 0xffff) as i32 == FIND_ID && (wp.0 >> 16 & 0xffff) as u32 == EN_CHANGE => run_find(h),
            WM_CTLCOLOREDIT => return edit_colors(wp),
            // Tab's read-only box: on the plate, not on a field
            WM_CTLCOLORSTATIC => {
                let brush = edit_colors(wp);
                SetBkColor(HDC(wp.0 as _), cref(pal().card));
                SetDCBrushColor(HDC(wp.0 as _), cref(pal().card));
                return brush;
            }
            WM_MOUSEMOVE => {
                let mut hot = peek_hit(&geo_of(h), (lp.0 & 0xffff) as i16 as i32, (lp.0 >> 16 & 0xffff) as i16 as i32);
                if hot == Hot::Speak && !can_speak(&peek_job()) {
                    hot = Hot::None;
                }
                let (first, changed) = view(|v| {
                    let r = (!v.hover, !v.hover || v.hot != hot);
                    (v.hover, v.hot) = (true, hot);
                    r
                });
                if first {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    _ = TrackMouseEvent(&mut t);
                }
                if changed {
                    _ = InvalidateRect(Some(h), None, false);
                }
            }
            WM_MOUSELEAVE => {
                view(|v| (v.hover, v.hot) = (false, Hot::None));
                _ = InvalidateRect(Some(h), None, false);
            }
            // only ×, the speaker and ‹ › act on a click; the content itself never closes the preview
            // the capture, not v.drag: stepping to another file mid-drag drops that one
            WM_LBUTTONUP if GetCapture() == h => _ = ReleaseCapture(),
            WM_LBUTTONUP => match view(|v| v.hot) {
                Hot::Close => close_peek(h),
                Hot::Prev => _ = step_peek(true),
                Hot::Next => _ = step_peek(false),
                // stepped to a picture with the mouse at rest: no button there any more
                Hot::Speak if !can_speak(&peek_job()) => {}
                Hot::Speak => speak_peek(h),
                Hot::None => {}
            },
            WM_MOUSEWHEEL if (wp.0 & 0xffff) as u32 & MK_CONTROL.0 != 0 => {
                let mut pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: (lp.0 >> 16 & 0xffff) as i16 as i32 };
                _ = ScreenToClient(h, &mut pt);
                // one step a notch; a touchpad's small deltas add up to one
                let steps = view(|v| {
                    v.zwheel += (wp.0 >> 16) as i16 as i32;
                    let n = v.zwheel / 120;
                    v.zwheel -= n * 120;
                    n
                });
                if steps != 0 {
                    zoom_peek(h, Some(steps), Some(pt));
                }
            }
            // passed up by Tab's box at its end: it must not move to another file under a selection
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL if view(|v| v.reader.is_some()) => {}
            WM_MOUSEWHEEL if (wp.0 & 0xffff) as u32 & MK_SHIFT.0 != 0 => scroll_peek(h, 0, -notch(wp.0)),
            WM_MOUSEWHEEL => wheel_peek(h, (wp.0 >> 16) as i16 as i32),
            // tilting the wheel: previous / next file, like the arrows
            WM_MOUSEHWHEEL => step_by_wheel(-((wp.0 >> 16) as i16 as i32)),
            WM_KEYDOWN => match VIRTUAL_KEY(wp.0 as u16) {
                k if key_off(finder(), k, GetKeyState(VK_CONTROL.0 as i32) < 0) => {
                    if lp.0 & (1 << 30) == 0 {
                        note_peek(h, tr("Not in search results · press Enter to go to the file first", "찾기 결과에서는 안 됨 · Enter로 그 위치로 가서 하세요").into());
                    }
                }
                // held down they act once: the repeats would pick files nobody has looked at
                VK_INSERT if lp.0 & (1 << 30) == 0 && GetKeyState(VK_CONTROL.0 as i32) >= 0 && GetKeyState(VK_SHIFT.0 as i32) >= 0 => pick_peek(h, true),
                VK_SPACE if lp.0 & (1 << 30) == 0 && GetKeyState(VK_CONTROL.0 as i32) < 0 => pick_peek(h, false),
                // a held F3 only opens it; its repeats must not close it again
                k @ (VK_ESCAPE | VK_SPACE | VK_F3) if lp.0 & (1 << 30) == 0 => {
                    if finder().is_some() {
                        app(|a| a.held = Some(k.0)); // its repeats must not close the finder too, or type in its box
                    }
                    close_peek(h);
                }
                VK_DELETE if lp.0 & (1 << 30) == 0 => delete_peek(h, GetKeyState(VK_SHIFT.0 as i32) < 0),
                // an online-only file's card: download it now, for this item only
                VK_RETURN if lp.0 & (1 << 30) == 0 && peek_job().done.as_ref().is_some_and(|d| d.cloud) => ask_again(false, true),
                VK_RETURN if lp.0 & (1 << 30) == 0 => {
                    if let Some(f) = finder() {
                        go_found(h, f);
                    }
                }
                VK_F2 => start_rename(h),
                VK_TAB if lp.0 & (1 << 30) == 0 && GetKeyState(VK_CONTROL.0 as i32) >= 0 => open_reader(h),
                k if GetKeyState(VK_CONTROL.0 as i32) < 0 => match k {
                    VK_OEM_PLUS | VK_ADD => zoom_peek(h, Some(1), None),
                    VK_OEM_MINUS | VK_SUBTRACT => zoom_peek(h, Some(-1), None),
                    VK_0 | VK_NUMPAD0 => zoom_peek(h, None, None),
                    VK_R if lp.0 & (1 << 30) == 0 && GetKeyState(VK_SHIFT.0 as i32) >= 0 => speak_peek(h),
                    VK_F if lp.0 & (1 << 30) == 0 && GetKeyState(VK_SHIFT.0 as i32) >= 0 => start_find(h),
                    VK_U if lp.0 & (1 << 30) == 0 && GetKeyState(VK_SHIFT.0 as i32) >= 0 => flip_svg(),
                    _ => {}
                },
                k @ (VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN) => _ = step_peek(k == VK_LEFT || k == VK_UP),
                VK_NEXT => scroll_peek(h, page(), 0),
                VK_PRIOR => scroll_peek(h, -page(), 0),
                // held down they only scroll: each repeat would read the file again
                k @ (VK_HOME | VK_END) if lp.0 & (1 << 30) == 0 && jump_peek(k == VK_END) => {}
                VK_HOME => scroll_peek(h, i32::MIN, i32::MIN),
                VK_END => scroll_peek(h, i32::MAX, 0),
                _ => {}
            },
            // another app or a click behind closes it; stepping takes the activation away only for a moment
            WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => _ = PostMessageW(Some(h), WM_PEEK_LOST, WPARAM(0), LPARAM(0)),
            WM_PEEK_LOST if GetActiveWindow() != h && !view(|v| v.busy) => match finder().map(|f| f.windows().0) {
                None => _ = DestroyWindow(h),
                // a click on the results: back to them
                Some(f) if GetActiveWindow() == f => close_peek(h),
                // anywhere else: they close as they do without a preview, and take it along
                Some(f) => _ = PostMessageW(Some(f), WM_CLOSE, WPARAM(0), LPARAM(0)),
            },
            WM_DESTROY => {
                _ = KillTimer(Some(h), ZOOM_TIMER);
                _ = KillTimer(Some(h), SETTLE_TIMER);
                view(|v| (v.rename, v.drag, v.zoom, v.zwant, v.zsent, v.busy, v.settle, v.picking) = (None, None, 0, None, None, false, 0, false));
                // the boxes themselves go with the popup
                for edit in view(|v| [v.reader.take(), v.find.take().map(|f| f.edit)]).into_iter().flatten() {
                    a11y_clear(edit);
                }
                unload_handler();
                speak_stop();
                want_peek(None);
                view(|v| (v.layout, v.y, v.x, v.said, v.back, v.note, v.from) = (None, 0, 0, None, false, None, None));
                let key = app(|a| {
                    a.peek = HWND::default();
                    a.peek_key.take()
                });
                a11y_clear(h);
                if let Some(k) = key {
                    habit_after_peek(k);
                }
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}
