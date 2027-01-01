use crate::*;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::os::windows::fs::MetadataExt;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{PROPBAG2, PROPVARIANT};

// ---------- ⇄ menu: smaller copies of the selected photos ----------
// Each photo in the selection is read with WIC, shrunk so its long side is 1280 / 1920 / 2560 px, turned upright
// (a JPEG's EXIF orientation) and saved next to it as "Name (1920px).jpg": a PNG stays PNG, a picture with see-through
// pixels becomes PNG, everything else JPEG. Only the date taken and the colour profile go along (no GPS or camera
// data); the copy gets the original's date modified. A file is never replaced; the originals and the selection stay.
// Like macOS Finder's Convert Image quick action, PowerToys Image Resizer, Directory Opus' image convert.

pub(crate) const ID_PHOTO: usize = 1155; // ⇄ menu: + 0 small, + 1 medium, + 2 large (1154 is ID_EXPLORER)
pub(crate) const PHOTO_EDGES: [u32; 3] = [1280, 1920, 2560];
pub(crate) const PIXEL_MAX: u64 = 250_000_000; // bigger pictures count as unreadable (a 200 MP phone photo still goes)
const PIXEL_ALONE: u64 = 30_000_000; // bigger ones are decoded one at a time (12 and 24 MP photos go side by side)
const JPEG_QUALITY: f32 = 0.85;
const TAKEN_JPEG: &str = "/app1/ifd/exif/{ushort=36867}"; // EXIF DateTimeOriginal
// decoded pixel formats whose colour profile doesn't fit the RGB copy (CMYK and greyscale originals)
const NOT_RGB: [GUID; 13] = [
    GUID_WICPixelFormat32bppCMYK,
    GUID_WICPixelFormat64bppCMYK,
    GUID_WICPixelFormat40bppCMYKAlpha,
    GUID_WICPixelFormat80bppCMYKAlpha,
    GUID_WICPixelFormatBlackWhite,
    GUID_WICPixelFormat2bppGray,
    GUID_WICPixelFormat4bppGray,
    GUID_WICPixelFormat8bppGray,
    GUID_WICPixelFormat16bppGray,
    GUID_WICPixelFormat16bppGrayFixedPoint,
    GUID_WICPixelFormat16bppGrayHalf,
    GUID_WICPixelFormat32bppGrayFloat,
    GUID_WICPixelFormat32bppGrayFixedPoint,
];

pub(crate) fn is_photo_pick(p: usize) -> bool {
    (ID_PHOTO..ID_PHOTO + PHOTO_EDGES.len()).contains(&p)
}

// a run is under way: the menu entry is grey meanwhile
static SHRINKING: AtomicBool = AtomicBool::new(false);
// Grids is closing, or Windows asks to restart / sign out: no thread takes another photo
// (the window waits for JOBS; a restart is let through once the photos being made, up to 4, are done). Cleared by the next run.
pub(crate) static PHOTOS_STOP: AtomicBool = AtomicBool::new(false);

// the run's photos done and of, for the taskbar button (read only while SHRINKING)
static SHRUNK: AtomicUsize = AtomicUsize::new(0);
static TO_SHRINK: AtomicUsize = AtomicUsize::new(0);

/// (photos done, of) while smaller or cleaned (photoclean.rs) copies or a PDF (photopdf.rs) are being made; docpics.rs counts documents.
pub(crate) fn photos_progress() -> Option<(u64, u64)> {
    SHRINKING.load(Ordering::SeqCst).then(|| (SHRUNK.load(Ordering::Relaxed) as u64, TO_SHRINK.load(Ordering::Relaxed) as u64))
}

struct ShrinkingDone;
impl Drop for ShrinkingDone {
    fn drop(&mut self) {
        SHRINKING.store(false, Ordering::SeqCst);
    }
}

// The pictures this works on: the date-folder photo list (raw files mostly can't be read: "couldn't read") and BMP.
pub(crate) fn shrink_ext(path: &str) -> bool {
    let name = path.rsplit('\\').next().unwrap_or(path);
    photo_ext(path) || name.rsplit_once('.').is_some_and(|(_, e)| e.eq_ignore_ascii_case("bmp"))
}

// The new size with the long side at `edge`, the short one in proportion (at least 1 px); None when it is no bigger.
pub(crate) fn fit_size(w: u32, h: u32, edge: u32) -> Option<(u32, u32)> {
    if w == 0 || h == 0 || w.max(h) <= edge {
        return None;
    }
    let short = |s: u32, l: u32| ((s as u64 * edge as u64 + l as u64 / 2) / l as u64).max(1) as u32;
    Some(if w >= h { (edge, short(h, w)) } else { (short(w, h), edge) })
}

// Pixels of 4 bytes, w × h, rows top down, turned upright for EXIF orientation `o` (1 or unknown: as they are).
// Returns the new width and height (swapped for 5–8) and the pixels.
pub(crate) fn upright(w: usize, h: usize, px: Vec<u8>, o: u16) -> (usize, usize, Vec<u8>) {
    if !(2..=8).contains(&o) || px.len() != w * h * 4 {
        return (w, h, px);
    }
    let nw = if o >= 5 { h } else { w };
    let mut out = vec![0u8; px.len()];
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = match o {
                2 => (w - 1 - x, y),         // mirrored
                3 => (w - 1 - x, h - 1 - y), // upside down
                4 => (x, h - 1 - y),         // mirrored upside down
                5 => (y, x),                 // transposed
                6 => (h - 1 - y, x),         // turn 90° clockwise
                7 => (h - 1 - y, w - 1 - x), // transversed
                _ => (y, w - 1 - x),         // 8: turn 90° counter-clockwise
            };
            let (s, d) = ((y * w + x) * 4, (ny * nw + nx) * 4);
            out[d..d + 4].copy_from_slice(&px[s..s + 4]);
        }
    }
    if o >= 5 { (h, w, out) } else { (w, h, out) }
}

fn stem_ext(file: &str) -> (&str, &str) {
    file.rsplit_once('.').filter(|(s, _)| !s.is_empty()).unwrap_or((file, ""))
}

// "IMG_1234 (1920px).jpg", " (k)" from the second try on. A JPEG keeps its own extension, as does a PNG made PNG;
// other pictures get ".jpg", or ".png" when they keep see-through pixels.
pub(crate) fn shrunk_name(file: &str, edge: u32, png: bool, k: u32) -> String {
    let (stem, ext) = stem_ext(file);
    let same: &[&str] = if png { &["png"] } else { &["jpg", "jpeg", "jpe"] };
    let ext = match same.iter().any(|x| x.eq_ignore_ascii_case(ext)) {
        true => ext,
        false if png => "png",
        false => "jpg",
    };
    let n = if k >= 2 { format!(" ({k})") } else { String::new() };
    format!("{stem} ({edge}px){n}.{ext}")
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct ShrinkCount {
    pub(crate) made: usize,
    pub(crate) small: usize,  // already no bigger than the size asked for
    pub(crate) online: usize, // online-only cloud files: never downloaded for this
    pub(crate) bad: usize,    // couldn't be read (no codec, raw, damaged, too big) or encoded
    pub(crate) unsaved: usize, // read and shrunk, but the copy couldn't be written (read-only folder, disk full, path too long)
}

// One photo's end, short of a failure to read it.
enum Shrunk {
    Made,
    Small,   // no bigger than the size asked for already
    Online,  // an online-only cloud file, left alone
    Unsaved, // the copy couldn't be written next to it
}

// The status line once the run is over.
pub(crate) fn done_text(ko: bool, c: &ShrinkCount) -> String {
    let mut t = match (ko, c.made) {
        (true, 0) => "줄인 사본을 만들지 않았습니다".to_string(),
        (true, n) => format!("사진 {n}장의 줄인 사본을 만들었습니다"),
        (false, 0) => "No smaller copies made".to_string(),
        (false, 1) => "Made a smaller copy of 1 photo".to_string(),
        (false, n) => format!("Made smaller copies of {n} photos"),
    };
    let parts = [
        (c.small, "already small enough", "이미 작아서 건너뜀"),
        (c.online, "online-only, not downloaded", "온라인 전용이라 건너뜀"),
        (c.bad, "couldn't be read", "못 읽음"),
        (c.unsaved, "couldn't be saved", "저장하지 못함"),
    ];
    for (n, en, k) in parts.into_iter().filter(|p| p.0 > 0) {
        t.push_str(&if ko { format!(" · {k} {n}") } else { format!(" · {n} {en}") });
    }
    t
}

// "Photos ▸ Small — long side 1280 px / Medium — 1920 px / Large — 2560 px / Copies without GPS / Combine into one PDF / Set as
// desktop background ▸ / Save the pictures inside documents / Find the same photo in other sizes / Prepare thumbnails". The
// copies and the PDF are for the selected photos (`ok`), the background for the `walls` of them it can use, the next for the selected
// documents (`docs`), the last two for the whole folder: it opens in any folder on disk. `picks`, `local`: thumbs_menu's.
pub(crate) unsafe fn photo_menu(menu: HMENU, ok: bool, walls: usize, docs: bool, on_disk: bool, picks: bool, local: bool) {
    let Ok(sub) = CreatePopupMenu() else { return };
    let hint = tr("The smaller copies go next to the originals as “Name (1920px).jpg”", "줄인 사본은 원본 옆에 ‘이름 (1920px).jpg’로 저장, 원본은 그대로");
    _ = AppendMenuW(sub, MF_STRING | MF_GRAYED, 0, &HSTRING::from(hint));
    _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
    let names = [tr("&Small — long side 1280 px", "작게 — 긴 변 1280px(&S)"), tr("&Medium — 1920 px", "중간 — 1920px(&M)"), tr("&Large — 2560 px", "크게 — 2560px(&L)")];
    let live = |on: bool| if on { MF_STRING } else { MF_STRING | MF_GRAYED };
    let idle = !SHRINKING.load(Ordering::SeqCst);
    let ok = live(ok && idle);
    for (k, name) in names.into_iter().enumerate() {
        _ = AppendMenuW(sub, ok, ID_PHOTO + k, &HSTRING::from(name));
    }
    _ = AppendMenuW(sub, ok, ID_PHOTO_CLEAN, &HSTRING::from(tr2(M_PHOTO_CLEAN)));
    _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
    _ = AppendMenuW(sub, ok, ID_PHOTO_PDF, &HSTRING::from(tr2(M_PHOTO_PDF)));
    wall_menu(sub, walls, idle);
    _ = AppendMenuW(sub, live(docs && idle), ID_DOC_PICS, &HSTRING::from(tr2(M_DOC_PICS)));
    _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
    // grey while a checksum, or the job it shares with the duplicate finder, runs
    _ = AppendMenuW(sub, live(on_disk && dupes_busy().is_none() && hash_busy().is_none()), ID_SAME, &HSTRING::from(tr2(M_SAME)));
    thumbs_menu(sub, picks, local);
    // open anywhere while thumbnails are made: its last row stops that
    let flags = if on_disk || thumbs_progress().is_some() { MF_POPUP } else { MF_POPUP | MF_GRAYED };
    _ = AppendMenuW(menu, flags, sub.0 as usize, &HSTRING::from(tr2(M_PHOTO)));
}

// Live for files only, all in one file system folder, at least one of them a picture.
pub(crate) fn photo_ok(picked: &std::result::Result<Vec<String>, Pick>, no_dirs: bool, here: &str) -> bool {
    org_ok(picked, no_dirs, here) && picked.as_ref().is_ok_and(|p| p.iter().any(|f| shrink_ext(f)))
}

// Picked from the ⇄ menu: the selection it counted, checked again; the pictures are made on a worker thread.
pub(crate) unsafe fn shrink_photos(src: usize, k: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let here = app(|a| a.s.paths[src].clone());
    let (Some(&edge), true) = (PHOTO_EDGES.get(k), photo_ok(&picked, true, &here)) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let photos: Vec<String> = picked.unwrap_or_default().into_iter().filter(|p| shrink_ext(p)).collect();
    let (n, ko) = (photos.len(), KO.load(Ordering::Relaxed));
    photo_job(n, progress_text(ko, 0, n), move || {
        let c = shrink_all(&photos, edge, ko, photo_workers());
        if c.bad + c.unsaved > 0 {
            off_drop();
        }
        *SAVED.lock().unwrap_or_else(|e| e.into_inner()) = Some(done_text(ko, &c));
    });
}

// Runs `work` on `n` photos on a worker thread with COM up, one such run at a time; `note` is said as it starts.
pub(crate) unsafe fn photo_job(n: usize, note: String, work: impl FnOnce() + Send + 'static) {
    if SHRINKING.swap(true, Ordering::SeqCst) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    PHOTOS_STOP.store(false, Ordering::Relaxed); // a cancelled restart may have left it up
    SHRUNK.store(0, Ordering::Relaxed);
    TO_SHRINK.store(n, Ordering::Relaxed);
    let done = ShrinkingDone; // released when the worker ends, or right away if it can't start
    set_note(note);
    let busy = Busy::new();
    let job = std::thread::Builder::new().spawn(move || {
        let _busy = busy;
        let _done = done;
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        work();
        if com {
            CoUninitialize();
        }
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// Photo `k` of the run is next: the taskbar's count, and `text` on the status line.
pub(crate) fn photo_step(k: usize, shown: &mut Instant, text: impl FnOnce() -> String) {
    SHRUNK.store(k, Ordering::Relaxed);
    photo_note(k, shown, text);
}

// `text` on the status line, with `k` photos done.
fn photo_note(k: usize, shown: &mut Instant, text: impl FnOnce() -> String) {
    // the status line at most once a second: each new note is read out by screen readers
    if k > 0 && shown.elapsed() >= Duration::from_secs(1) {
        *SAVED.lock().unwrap_or_else(|e| e.into_inner()) = Some(text());
        *shown = Instant::now();
    }
}

fn progress_text(ko: bool, k: usize, n: usize) -> String {
    if ko { format!("사진 줄이는 중 {k}/{n}…") } else { format!("Shrinking photos {k}/{n}…") }
}

// How many photos are worked on at once.
fn photo_workers() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(4))
}

// Held while a big photo is decoded, so several never fill the memory at once.
fn big_alone(w: u32, h: u32) -> Option<std::sync::MutexGuard<'static, ()>> {
    static BIG: Mutex<()> = Mutex::new(());
    (w as u64 * h as u64 > PIXEL_ALONE).then(|| BIG.lock().unwrap_or_else(|e| e.into_inner()))
}

// `one` for every photo in `groups` (their numbers, 0.. in all) on up to `workers` threads, this one among them, each
// with a WIC factory of its own; a group stays on one thread, in its order. `step`: on this thread, before each photo it
// takes; `done` counts the finished ones, `over` stops every thread before its next. Returns what each photo gave, in
// their order: None: stopped before it, Some(None): it couldn't be read.
unsafe fn share_photos<T: Send + Sync>(
    groups: &[Vec<usize>],
    workers: usize,
    low_mem: bool,
    over: &AtomicBool,
    done: &AtomicUsize,
    one: &(impl Fn(&IWICImagingFactory, usize) -> Option<T> + Sync),
    step: &mut dyn FnMut(usize),
) -> Vec<Option<Option<T>>> {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    let n = groups.iter().map(Vec::len).sum::<usize>();
    let factory = || CoCreateInstance::<_, IWICImagingFactory>(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER);
    let Ok(own) = factory() else { return (0..n).map(|_| Some(None)).collect() };
    let out: Vec<OnceLock<Option<T>>> = (0..n).map(|_| OnceLock::new()).collect();
    let next = AtomicUsize::new(0);
    let work = |wic: &IWICImagingFactory, step: &mut dyn FnMut(usize)| {
        while let Some(group) = groups.get(next.fetch_add(1, Ordering::Relaxed)) {
            for &k in group {
                step(k);
                if over.load(Ordering::Relaxed) {
                    return;
                }
                // a photo that trips its codec only counts against that photo
                _ = out[k].set(catch_unwind(AssertUnwindSafe(|| one(wic, k))).unwrap_or(None));
                done.fetch_add(1, Ordering::Relaxed);
            }
        }
    };
    std::thread::scope(|s| {
        // a helper that can't start, or gets no factory, leaves its share to the others
        for _ in 1..workers.min(groups.len()) {
            _ = std::thread::Builder::new().name("grids-photos".into()).spawn_scoped(s, || {
                _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL); // the window first
                if low_mem {
                    crate::status::low_mem_priority();
                }
                let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
                // caught here: scope would pass a helper's panic on; the factory is let go in here, before COM
                _ = catch_unwind(AssertUnwindSafe(|| {
                    if let Ok(wic) = factory() {
                        work(&wic, &mut |_| {});
                    }
                }));
                if com {
                    CoUninitialize();
                }
            });
        }
        work(&own, step);
    });
    out.into_iter().map(OnceLock::into_inner).collect()
}

// The photos' numbers, those of one name but for the extension (in any case) together: a.heic and a.jpg both become
// "a (1920px).jpg", and taken in turn the " (2)" always goes to the later one.
fn name_groups(photos: &[String]) -> Vec<Vec<usize>> {
    let (mut at, mut out) = (HashMap::new(), Vec::<Vec<usize>>::new());
    for (k, p) in photos.iter().enumerate() {
        let g = *at.entry(stem_ext(base_name(p)).0.to_lowercase()).or_insert(out.len());
        if g == out.len() {
            out.push(Vec::new());
        }
        out[g].push(k);
    }
    out
}

// Worker thread: the photos on up to `workers` threads; a failure only counts against that photo.
unsafe fn shrink_all(photos: &[String], edge: u32, ko: bool, workers: usize) -> ShrinkCount {
    let one = |wic: &IWICImagingFactory, k: usize| {
        let m = std::fs::metadata(&photos[k]).ok()?; // gone since the menu, or its folder was
        if held_cloud_only(m.file_attributes()) {
            return Some(Shrunk::Online);
        }
        m.is_file().then(|| shrink_file(wic, &photos[k], edge, m.modified().ok()))?.ok()
    };
    let mut shown = Instant::now();
    let mut step = |_| {
        let k = SHRUNK.load(Ordering::Relaxed);
        photo_note(k, &mut shown, || progress_text(ko, k, photos.len()));
    };
    let mut c = ShrinkCount::default();
    for r in share_photos(&name_groups(photos), workers, false, &PHOTOS_STOP, &SHRUNK, &one, &mut step).into_iter().flatten() {
        *match r {
            Some(Shrunk::Made) => &mut c.made,
            Some(Shrunk::Small) => &mut c.small,
            Some(Shrunk::Online) => &mut c.online,
            Some(Shrunk::Unsaved) => &mut c.unsaved,
            None => &mut c.bad,
        } += 1;
    }
    c
}

// The EXIF orientation (1: as it is) and date taken of a picture.
pub(crate) unsafe fn orient_taken(frame: &IWICBitmapFrameDecode, jpeg: bool) -> (u16, Option<PROPVARIANT>) {
    let reader = frame.GetMetadataQueryReader().ok();
    let tag = |name: &str| {
        let mut v = PROPVARIANT::default();
        reader.as_ref()?.GetMetadataByName(&HSTRING::from(name), &mut v).ok().map(|_| v)
    };
    // only a JPEG's tag is applied: other decoders (HEIF) may turn the picture upright themselves
    let orient = if jpeg { tag("/app1/ifd/{ushort=274}").and_then(|v| u16::try_from(&v).ok()).unwrap_or(1) } else { 1 };
    (orient, tag(if jpeg { TAKEN_JPEG } else { "/ifd/exif/{ushort=36867}" }))
}

// One photo: an Err is a picture that couldn't be read (or encoded).
unsafe fn shrink_file(wic: &IWICImagingFactory, path: &str, edge: u32, modified: Option<std::time::SystemTime>) -> Result<Shrunk> {
    let _alone; // declared first: let go after the decoder and what it holds
    let dec = wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
    let kind = dec.GetContainerFormat()?;
    let (jpeg, png_in) = (kind == GUID_ContainerFormatJpeg, kind == GUID_ContainerFormatPng);
    let frame = dec.GetFrame(0)?;
    let (mut w, mut h) = (0u32, 0u32);
    frame.GetSize(&mut w, &mut h)?;
    if w as u64 * h as u64 > PIXEL_MAX {
        return Err(E_OUTOFMEMORY.into());
    }
    let Some(to) = fit_size(w, h, edge) else { return Ok(Shrunk::Small) };
    _alone = big_alone(w, h);
    let (orient, taken) = orient_taken(&frame, jpeg);
    let ctx = rgb_profiles(wic, &frame);
    let (ow, oh, px) = upright_px(wic, &frame, to, orient)?;
    let see_through = px.chunks_exact(4).any(|p| p[3] != 255);
    let png = png_in || see_through;
    // encoded in memory, then written under a free name (save_unique: never over a file, nothing half written left)
    let bytes = encode_pic(wic, (ow, oh), &px, png, see_through, ctx.first(), &taken)?;
    let file = Path::new(path);
    let (Some(dir), Some(fname)) = (file.parent(), file.file_name()) else { return Err(E_FAIL.into()) };
    let fname = fname.to_string_lossy();
    let Ok(saved) = save_unique(dir, |k| shrunk_name(&fname, edge, png, k), &bytes) else { return Ok(Shrunk::Unsaved) };
    if let (Some(t), Ok(f)) = (modified, std::fs::File::options().write(true).open(dir.join(saved))) {
        _ = f.set_modified(t);
    }
    Ok(Shrunk::Made)
}

// A picture's colour profiles, the first is the one to use.
pub(crate) unsafe fn rgb_profiles(wic: &IWICImagingFactory, frame: &IWICBitmapFrameDecode) -> Vec<Option<IWICColorContext>> {
    // the colour profile (a phone's Display P3): without it the copy's colours look washed out
    // how many: asked the documented way, with no array (the wrapper would pass a dangling one)
    // only from an RGB-family original: the copy's pixels are RGB, a CMYK or grey profile would skew its colours
    let mut n = 0u32;
    let mut ctx: Vec<Option<IWICColorContext>> = Vec::new();
    let rgb = frame.GetPixelFormat().is_ok_and(|f| !NOT_RGB.contains(&f));
    let count = (Interface::vtable(frame).GetColorContexts)(Interface::as_raw(frame), 0, std::ptr::null_mut(), &mut n);
    if rgb && count.is_ok() && (1..=8).contains(&n) {
        ctx = (0..n).map(|_| wic.CreateColorContext().ok()).collect();
        let got = ctx.iter().all(Option::is_some) && frame.GetColorContexts(&mut ctx, &mut n).is_ok();
        ctx.retain(|c| got && c.as_ref().and_then(|c| c.GetType().ok()) == Some(WICColorContextProfile));
    }
    ctx
}

// The picture scaled to dw × dh, then turned upright: (width, height, BGRA pixels, rows top down).
pub(crate) unsafe fn upright_px(wic: &IWICImagingFactory, frame: &IWICBitmapFrameDecode, (dw, dh): (u32, u32), orient: u16) -> Result<(u32, u32, Vec<u8>)> {
    // shrunk straight from the decoder (premultiplied, so see-through edges don't fringe), then held in memory
    let pre = wic.CreateFormatConverter()?;
    pre.Initialize(frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
    let sc = wic.CreateBitmapScaler()?;
    sc.Initialize(&pre, dw, dh, WICBitmapInterpolationModeFant)?;
    let straight = wic.CreateFormatConverter()?;
    straight.Initialize(&sc, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
    let mut px = vec![0u8; dw as usize * dh as usize * 4];
    straight.CopyPixels(std::ptr::null(), dw * 4, &mut px)?;
    let (ow, oh, px) = upright(dw as usize, dh as usize, px, orient);
    Ok((ow as u32, oh as u32, px))
}

// BGRA pixels as the bytes of a PNG or a JPEG file (without the see-through part unless `see_through`).
pub(crate) unsafe fn encode_pic(wic: &IWICImagingFactory, (ow, oh): (u32, u32), px: &[u8], png: bool, see_through: bool, profile: Option<&Option<IWICColorContext>>, taken: &Option<PROPVARIANT>) -> Result<Vec<u8>> {
    let bmp = wic.CreateBitmapFromMemory(ow, oh, &GUID_WICPixelFormat32bppBGRA, ow * 4, px)?;
    let fmt = if see_through { GUID_WICPixelFormat32bppBGRA } else { GUID_WICPixelFormat24bppBGR };
    let out_px = wic.CreateFormatConverter()?;
    out_px.Initialize(&bmp, &fmt, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
    let out = SHCreateMemStream(None).ok_or_else(|| Error::from(E_OUTOFMEMORY))?;
    let enc = wic.CreateEncoder(if png { &GUID_ContainerFormatPng } else { &GUID_ContainerFormatJpeg }, std::ptr::null())?;
    enc.Initialize(&out, WICBitmapEncoderNoCache)?;
    let (mut fr, mut props) = (None, None);
    enc.CreateNewFrame(&mut fr, &mut props)?;
    let fr = fr.ok_or_else(|| Error::from(E_FAIL))?;
    if let (false, Some(bag)) = (png, props.as_ref()) {
        let name = HSTRING::from("ImageQuality");
        let opt = PROPBAG2 { pstrName: PWSTR(name.as_ptr() as *mut u16), ..Default::default() };
        _ = bag.Write(1, &opt, &VARIANT::from(JPEG_QUALITY));
    }
    fr.Initialize(props.as_ref())?;
    fr.SetSize(ow, oh)?;
    if let Some(first) = profile {
        _ = fr.SetColorContexts(std::slice::from_ref(first));
    }
    // the date taken, as it was read; no orientation tag: the pixels are upright now
    if let (false, Some(t)) = (png, taken) {
        if let Ok(wr) = fr.GetMetadataQueryWriter() {
            _ = wr.SetMetadataByName(&HSTRING::from(TAKEN_JPEG), t);
        }
    }
    fr.WriteSource(&out_px, std::ptr::null())?;
    fr.Commit()?;
    enc.Commit()?;
    let mut len = 0u64;
    out.Seek(0, STREAM_SEEK_END, Some(&mut len))?;
    out.Seek(0, STREAM_SEEK_SET, None)?;
    let mut bytes = vec![0u8; len as usize];
    let mut read = 0u32;
    out.Read(bytes.as_mut_ptr().cast(), len as u32, Some(&mut read)).ok()?;
    bytes.truncate(read as usize);
    Ok(bytes)
}

// ---------- ⇄ menu: the same photo in other sizes or formats, all but the biggest of each selected ----------
// dupeGuru's Picture mode, Apple Photos' Duplicates: a photo that came back from a messenger, was shrunk for a mail or
// turned from HEIC into JPEG. Each picture is held as 64 × 64 greys; only the same picture counts, not a similar one,
// and whatever is in doubt is left alone. dupes.rs runs it (its job, progress and "Stop") and selects; nothing is deleted.

pub(crate) const ID_SAME: usize = 1198; // ⇄ menu (1197 is ID_CONFLICTS)
const SAME_EXTS: [&str; 10] = ["jpg", "jpeg", "jpe", "png", "heic", "heif", "webp", "tif", "tiff", "bmp"]; // no raw: RAW + JPG pairs stay
const SIDE: usize = 64;
// read at this size, then averaged down to SIDE: the JPEG decoder's own shrinking rounds sizes up, too coarse at 64
const READ_SIDE: usize = 256;
const CELL_MAX: u8 = 8; // greys (of 255) any one cell may differ by
const MEAN_MAX: f32 = 1.5; // and all of them on average
const FLAT: f32 = 4.0; // a picture whose cells stray less than this from their mean has nothing to tell it by

pub(crate) fn same_ext(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| SAME_EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

// One picture, upright.
struct Look {
    path: String,
    size: u64, // of the file, and when it was changed, as read before the picture
    time: u64,
    w: u32,
    h: u32,
    kind: GUID, // the container format
    taken: Option<String>,
    grey: Vec<u8>,
    mean: f32,
}

// A copy to select and the picture that stays for it: (file name, size it was read at) each.
#[derive(Debug, PartialEq)]
pub(crate) struct SamePair {
    copy: (String, u64),
    keep: (String, u64),
}

// READ_SIDE² pixels (BGRA) as SIDE² greys and their mean; None: see-through somewhere, or nearly one colour.
fn grey_of(px: &[u8]) -> Option<(Vec<u8>, f32)> {
    if px.chunks_exact(4).any(|p| p[3] != 255) {
        return None;
    }
    let n = READ_SIDE / SIDE;
    let mut sum = vec![0u32; SIDE * SIDE];
    for (i, p) in px.chunks_exact(4).enumerate() {
        sum[i / READ_SIDE / n * SIDE + i % READ_SIDE / n] += p[0] as u32 * 29 + p[1] as u32 * 150 + p[2] as u32 * 77;
    }
    let grey: Vec<u8> = sum.iter().map(|s| (s / (256 * n * n) as u32) as u8).collect();
    let mean = grey.iter().map(|&g| g as f32).sum::<f32>() / grey.len() as f32;
    let stray = grey.iter().map(|&g| (g as f32 - mean).abs()).sum::<f32>() / grey.len() as f32;
    (stray >= FLAT).then_some((grey, mean))
}

// Whether two pictures are one photo in two sizes or formats.
fn same_photo(a: &Look, b: &Look) -> bool {
    if (a.mean - b.mean).abs() > MEAN_MAX {
        return false;
    }
    // size and format alike: a burst, screenshots, scans; true copies are the duplicate finder's
    if (a.w, a.h, a.kind) == (b.w, b.h, b.kind) || matches!((&a.taken, &b.taken), (Some(x), Some(y)) if x != y) {
        return false;
    }
    // the same shape, give or take the one pixel the smaller one's side was rounded by
    let (aw, ah, bw, bh) = (a.w as u64, a.h as u64, b.w as u64, b.h as u64);
    if (aw * bh).abs_diff(bw * ah) > aw.max(ah).max(bw).max(bh) {
        return false;
    }
    let mut sum = 0u32;
    for (x, y) in a.grey.iter().zip(&b.grey) {
        let d = x.abs_diff(*y);
        if d > CELL_MAX {
            return false;
        }
        sum += d as u32;
    }
    sum as f32 <= MEAN_MAX * a.grey.len() as f32
}

// (copy, the one that stays for it). The best first: most pixels, a date taken, not a JPEG (the HEIC before the JPEG
// made from it), oldest, biggest file, shortest name. A copy matches the one that stays itself, never by way of another.
fn same_marks(looks: &[Look]) -> Vec<(usize, usize)> {
    let mut order: Vec<usize> = (0..looks.len()).collect();
    order.sort_by_cached_key(|&k| {
        let l = &looks[k];
        let name = base_name(&l.path);
        (Reverse(l.w as u64 * l.h as u64), l.taken.is_none(), l.kind == GUID_ContainerFormatJpeg, l.time, Reverse(l.size), name.chars().count(), name.to_string())
    });
    let (mut kept, mut out) = (Vec::<usize>::new(), Vec::new());
    for k in order {
        match kept.iter().find(|&&j| same_photo(&looks[j], &looks[k])) {
            Some(&j) => out.push((k, j)),
            None => kept.push(k),
        }
    }
    out
}

// One picture read small; an Err is one that can't be compared.
unsafe fn look_at(wic: &IWICImagingFactory, path: &str, m: &std::fs::Metadata) -> Result<Look> {
    let _alone; // as in shrink_file
    let dec = wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
    let kind = dec.GetContainerFormat()?;
    let frame = dec.GetFrame(0)?;
    let (mut w, mut h) = (0u32, 0u32);
    frame.GetSize(&mut w, &mut h)?;
    // several pages, or too big or too small to tell
    if dec.GetFrameCount()? != 1 || w as u64 * h as u64 > PIXEL_MAX || (w.min(h) as usize) < SIDE {
        return Err(E_FAIL.into());
    }
    _alone = big_alone(w, h);
    let jpeg = kind == GUID_ContainerFormatJpeg;
    let (orient, taken) = orient_taken(&frame, jpeg);
    let to = READ_SIDE as u32;
    let sc = wic.CreateBitmapScaler()?;
    if jpeg {
        sc.Initialize(&frame, to, to, WICBitmapInterpolationModeFant)?; // straight from the decoder: it shrinks while it reads
    } else {
        let pre = wic.CreateFormatConverter()?; // first: a palette's numbers can't be averaged
        pre.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        sc.Initialize(&pre, to, to, WICBitmapInterpolationModeFant)?;
    }
    let straight = wic.CreateFormatConverter()?;
    straight.Initialize(&sc, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
    let mut px = vec![0u8; READ_SIDE * READ_SIDE * 4];
    straight.CopyPixels(std::ptr::null(), to * 4, &mut px)?;
    let (_, _, px) = upright(READ_SIDE, READ_SIDE, px, orient);
    if (5..=8).contains(&orient) {
        (w, h) = (h, w);
    }
    let (grey, mean) = grey_of(&px).ok_or_else(|| Error::from(E_FAIL))?;
    let taken = taken.map(|t| t.to_string().trim_matches(['\0', ' ']).to_string()).filter(|t| !t.is_empty() && !t.starts_with("0000"));
    Ok(Look { path: path.into(), size: m.len(), time: m.last_write_time(), w, h, kind, taken, grey, mean })
}

// None: stopped.
unsafe fn look_all(paths: &[String], workers: usize, stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(&str, u64, u64)) -> Option<Vec<Look>> {
    let one = |wic: &IWICImagingFactory, k: usize| {
        // is_file: not a link; online-only cloud files are never downloaded for this
        let m = std::fs::symlink_metadata(&paths[k]).ok().filter(|m| m.is_file() && m.file_attributes() & ONLINE_ONLY == 0)?;
        look_at(wic, &paths[k], &m).ok()
    };
    let (over, done) = (AtomicBool::new(false), AtomicUsize::new(0));
    // only this thread can ask `stop`: it passes it on to the others
    let mut step = |k: usize| match stop() {
        true => over.store(true, Ordering::Relaxed),
        false => tell(base_name(&paths[k]), done.load(Ordering::Relaxed) as u64, paths.len() as u64),
    };
    let each: Vec<Vec<usize>> = (0..paths.len()).map(|k| vec![k]).collect();
    let looks = share_photos(&each, workers, true, &over, &done, &one, &mut step);
    // asked once more: the others may have taken the last photos
    (!over.load(Ordering::Relaxed) && !stop()).then(|| looks.into_iter().flatten().flatten().collect())
}

/// The copies among the pictures `paths` (of one folder), and how many couldn't be compared. None: stopped.
/// On a thread of its own; `tell`: the picture being read, pictures done, of.
pub(crate) fn same_photos(paths: &[String], stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(&str, u64, u64)) -> Option<(Vec<SamePair>, usize)> {
    same_photos_on(paths, photo_workers(), stop, tell)
}

fn same_photos_on(paths: &[String], workers: usize, stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(&str, u64, u64)) -> Option<(Vec<SamePair>, usize)> {
    let looks = unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let looks = look_all(paths, workers, stop, tell);
        if com {
            CoUninitialize();
        }
        looks?
    };
    // looked at once more just before it is handed over, both of a pair
    let same = |l: &Look| std::fs::symlink_metadata(&l.path).is_ok_and(|m| m.len() == l.size && m.last_write_time() == l.time);
    let id = |l: &Look| (base_name(&l.path).to_string(), l.size);
    let (mut pairs, mut left) = (Vec::new(), paths.len() - looks.len());
    for (copy, keep) in same_marks(&looks) {
        if stop() {
            return None;
        }
        let (copy, keep) = (&looks[copy], &looks[keep]);
        if same(copy) && same(keep) {
            pairs.push(SamePair { copy: id(copy), keep: id(keep) });
        } else {
            left += 1;
        }
    }
    Some((pairs, left))
}

/// (items to select, ascending; groups; bytes they take) in the list as it is now: a copy only while it and the one
/// that stays for it are both still there with the size they were read at.
pub(crate) fn same_hits(pairs: &[SamePair], items: &[DiffItem]) -> (Vec<usize>, usize, u64) {
    let at: HashMap<&str, usize> = items.iter().enumerate().map(|(k, i)| (i.0.as_str(), k)).collect();
    let find = |(name, size): &(String, u64)| at.get(name.as_str()).copied().filter(|&k| items[k].1 == Some(*size));
    let (mut hits, mut kept, mut bytes) = (Vec::new(), HashSet::new(), 0);
    for p in pairs {
        if let (Some(copy), Some(keep)) = (find(&p.copy), find(&p.keep)) {
            hits.push(copy);
            kept.insert(keep);
            bytes += p.copy.1;
        }
    }
    hits.sort_unstable();
    (hits, kept.len(), bytes)
}

// The status line once it is done: `copies` selected in `groups`, `left` pictures not compared.
pub(crate) fn same_note(ko: bool, copies: usize, groups: usize, bytes: u64, left: usize, filtered: bool) -> String {
    let mut s = match (ko, copies) {
        (false, 0) => "No photos here that differ only in size or quality".to_string(),
        (true, 0) => "이 폴더에 크기·화질만 다른 같은 사진이 없습니다".to_string(),
        (false, _) => {
            let (c, g) = (if copies == 1 { "copy" } else { "copies" }, if groups == 1 { "group" } else { "groups" });
            format!("Selected {copies} smaller photo {c} ({groups} {g}, {}) · the biggest of each kept · check with F8 before deleting", human(bytes))
        }
        (true, _) => format!("크기·화질만 다른 사진 {copies}장 선택 ({groups}묶음, {}) · 묶음마다 가장 큰 사진은 남김 · 지우기 전에 F8로 확인", human(bytes)),
    };
    if left > 0 {
        s += &if ko { format!(" · 비교하지 못함 {left}장") } else { format!(" · {left} couldn't be compared") };
    }
    if filtered {
        s += if ko { " · 필터 적용 중" } else { " · filter on" };
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    // A picture of 64 × 64 greys that rise from left to right, `bump` added to one cell.
    fn pic(name: &str, w: u32, h: u32, kind: GUID, taken: &str, time: u64, bump: u8) -> Look {
        let mut grey: Vec<u8> = (0..SIDE * SIDE).map(|i| (i % SIDE * 3) as u8).collect();
        grey[100] += bump;
        let taken = Some(taken.to_string()).filter(|t| !t.is_empty());
        Look { path: format!(r"C:\p\{name}"), size: 10, time, w, h, kind, taken, grey, mean: 94.5 }
    }

    #[test]
    fn same_photo_only_in_other_sizes() {
        const JPG: GUID = GUID_ContainerFormatJpeg;
        const PNG: GUID = GUID_ContainerFormatPng;
        let big = pic("a.jpg", 4000, 3000, JPG, "2024:05:01 12:00:00", 5, 0);
        let is = |b: Look| same_photo(&big, &b) && same_photo(&b, &big);
        assert!(is(pic("b.jpg", 1600, 1200, JPG, "", 5, 0)));
        assert!(is(pic("b.jpg", 1023, 767, JPG, "", 5, CELL_MAX))); // rounded sides, a cell at the limit
        assert!(!is(pic("b.jpg", 1600, 1200, JPG, "", 5, CELL_MAX + 1))); // one cell past it
        assert!(!is(pic("b.jpg", 1600, 1190, JPG, "", 5, 0))); // another shape
        assert!(!is(pic("b.jpg", 1200, 1600, JPG, "", 5, 0)));
        assert!(is(pic("b.jpg", 1600, 1200, JPG, "2024:05:01 12:00:00", 5, 0)));
        assert!(!is(pic("b.jpg", 1600, 1200, JPG, "2024:05:01 12:00:01", 5, 0))); // taken at another time
        assert!(!is(pic("b.jpg", 4000, 3000, JPG, "", 5, 0))); // a burst: size and format alike
        assert!(is(pic("b.png", 4000, 3000, PNG, "", 5, 0)));
        // every cell a little off: past the average
        let mut dim = pic("b.jpg", 1600, 1200, JPG, "", 5, 0);
        dim.grey.iter_mut().for_each(|g| *g += 2);
        assert!(!is(dim));
    }

    #[test]
    fn same_photo_keeps_the_best() {
        const JPG: GUID = GUID_ContainerFormatJpeg;
        const HEIC: GUID = GUID_ContainerFormatHeif;
        // most pixels, whatever the dates; then the date taken, then HEIC before the JPEG made from it
        let looks = [pic("s.jpg", 1600, 1200, JPG, "", 1, 0), pic("a.jpg", 4000, 3000, JPG, "", 1, 0), pic("a.heic", 4000, 3000, HEIC, "", 9, 0)];
        assert_eq!(same_marks(&looks), [(1, 2), (0, 2)]);
        let looks = [pic("a.heic", 4000, 3000, HEIC, "", 1, 0), pic("a.jpg", 4000, 3000, JPG, "2024:05:01 12:00:00", 9, 0)];
        assert_eq!(same_marks(&looks), [(0, 1)]);
        // b is like a and like c, a and c are not alike: c stays, though b goes
        let looks = [pic("a.jpg", 4000, 3000, JPG, "", 1, 0), pic("b.jpg", 2000, 1500, JPG, "", 1, 8), pic("c.jpg", 1000, 750, JPG, "", 1, 16)];
        assert_eq!(same_marks(&looks), [(1, 0)]);
    }

    #[test]
    fn same_photo_selects_only_unchanged_files() {
        let pair = |c: &str, k: &str| SamePair { copy: (c.into(), 5), keep: (k.into(), 9) };
        let pairs = [pair("b", "a"), pair("c", "a"), pair("d", "gone"), pair("e", "grown"), pair("changed", "a"), pair("g", "f")];
        let items = [("g", 5), ("a", 9), ("b", 5), ("c", 5), ("d", 5), ("e", 5), ("grown", 10), ("changed", 6), ("f", 9)].map(|(n, s)| (n.to_string(), Some(s), None));
        assert_eq!(same_hits(&pairs, &items), (vec![0, 2, 3], 2, 15));
    }

    #[test]
    fn same_photo_files_and_notes() {
        assert!(same_ext("a.JPG") && same_ext("a.heic") && same_ext("a.b.bmp") && !same_ext("a.cr2") && !same_ext("a.dng") && !same_ext("jpg"));
        assert!(is_shell_pick(ID_SAME) && !is_photo_pick(ID_SAME));
        assert_eq!(same_note(false, 1, 1, 2048, 2, true), "Selected 1 smaller photo copy (1 group, 2.0 KB) · the biggest of each kept · check with F8 before deleting · 2 couldn't be compared · filter on");
        assert_eq!(same_note(true, 12, 9, 2048, 2, false), "크기·화질만 다른 사진 12장 선택 (9묶음, 2.0 KB) · 묶음마다 가장 큰 사진은 남김 · 지우기 전에 F8로 확인 · 비교하지 못함 2장");
        assert_eq!(same_note(true, 0, 0, 0, 0, false), "이 폴더에 크기·화질만 다른 같은 사진이 없습니다");
    }

    #[test]
    fn fit_size_bounds() {
        assert_eq!(fit_size(4000, 3000, 1920), Some((1920, 1440)));
        assert_eq!(fit_size(3000, 4000, 1920), Some((1440, 1920))); // portrait: the height is the long side
        assert_eq!(fit_size(1920, 1080, 1920), None); // long side equal: nothing to do
        assert_eq!(fit_size(1921, 1081, 1920), Some((1920, 1080)));
        assert_eq!(fit_size(1000, 800, 1280), None);
        assert_eq!(fit_size(100_000, 1, 1280), Some((1280, 1))); // a 1 px strip stays 1 px
        assert_eq!(fit_size(1, 100_000, 2560), Some((1, 2560)));
        assert_eq!(fit_size(0, 5000, 1280), None);
        assert_eq!(fit_size(5000, 5000, 2560), Some((2560, 2560)));
    }

    // a 3 × 2 picture whose pixels are numbered 0..6 (row by row), through each orientation
    #[test]
    fn upright_all_orientations() {
        let src: Vec<u8> = (0..6u8).flat_map(|v| [v, 0, 0, 255]).collect();
        let got = |o: u16| {
            let (w, h, px) = upright(3, 2, src.clone(), o);
            (w, h, px.chunks_exact(4).map(|p| p[0]).collect::<Vec<u8>>())
        };
        // stored:  0 1 2
        //          3 4 5
        assert_eq!(got(1), (3, 2, vec![0, 1, 2, 3, 4, 5]));
        assert_eq!(got(0), (3, 2, vec![0, 1, 2, 3, 4, 5])); // no tag / unknown: as it is
        assert_eq!(got(9), (3, 2, vec![0, 1, 2, 3, 4, 5]));
        assert_eq!(got(2), (3, 2, vec![2, 1, 0, 5, 4, 3]));
        assert_eq!(got(3), (3, 2, vec![5, 4, 3, 2, 1, 0]));
        assert_eq!(got(4), (3, 2, vec![3, 4, 5, 0, 1, 2]));
        assert_eq!(got(5), (2, 3, vec![0, 3, 1, 4, 2, 5]));
        assert_eq!(got(6), (2, 3, vec![3, 0, 4, 1, 5, 2])); // the stored first row becomes the right column
        assert_eq!(got(7), (2, 3, vec![5, 2, 4, 1, 3, 0]));
        assert_eq!(got(8), (2, 3, vec![2, 5, 1, 4, 0, 3])); // the stored first row becomes the left column
    }

    #[test]
    fn shrunk_names() {
        assert_eq!(shrunk_name("IMG_1234.JPG", 1920, false, 1), "IMG_1234 (1920px).JPG");
        assert_eq!(shrunk_name("IMG_1234.jpeg", 1280, false, 2), "IMG_1234 (1280px) (2).jpeg");
        assert_eq!(shrunk_name("photo.heic", 2560, false, 1), "photo (2560px).jpg");
        assert_eq!(shrunk_name("scan.tiff", 1920, false, 3), "scan (1920px) (3).jpg");
        assert_eq!(shrunk_name("logo.png", 1280, true, 1), "logo (1280px).png");
        assert_eq!(shrunk_name("sticker.webp", 1280, true, 1), "sticker (1280px).png");
        assert_eq!(shrunk_name("a.b.c.jpg", 1920, false, 1), "a.b.c (1920px).jpg");
        assert_eq!(shrunk_name(".jpg", 1920, false, 1), ".jpg (1920px).jpg");
    }

    #[test]
    fn photo_files_and_picks() {
        assert!(shrink_ext(r"C:\p\IMG_1.JPG") && shrink_ext(r"C:\p\a.heic") && shrink_ext(r"C:\p\scan.bmp") && shrink_ext(r"C:\p\x.png"));
        assert!(!shrink_ext(r"C:\p\notes.txt") && !shrink_ext(r"C:\p.bmp\notes") && !shrink_ext(r"C:\p\bmp"));
        assert!(is_photo_pick(ID_PHOTO) && is_photo_pick(ID_PHOTO + 2) && !is_photo_pick(ID_PHOTO + 3) && !is_photo_pick(ID_PHOTO - 1));
        assert!(is_shell_pick(ID_PHOTO + 1) && open_in_pick(ID_PHOTO) == OpenPick::Shell);
    }

    #[test]
    fn done_texts() {
        let c = ShrinkCount { made: 12, small: 2, online: 0, bad: 1, unsaved: 0 };
        assert_eq!(done_text(false, &c), "Made smaller copies of 12 photos · 2 already small enough · 1 couldn't be read");
        assert_eq!(done_text(true, &c), "사진 12장의 줄인 사본을 만들었습니다 · 이미 작아서 건너뜀 2 · 못 읽음 1");
        let full = ShrinkCount { made: 3, unsaved: 2, ..Default::default() };
        assert_eq!(done_text(false, &full), "Made smaller copies of 3 photos · 2 couldn't be saved");
        assert_eq!(done_text(true, &full), "사진 3장의 줄인 사본을 만들었습니다 · 저장하지 못함 2");
        let one = ShrinkCount { made: 1, ..Default::default() };
        assert_eq!(done_text(false, &one), "Made a smaller copy of 1 photo");
        let none = ShrinkCount { small: 3, online: 1, ..Default::default() };
        assert_eq!(done_text(false, &none), "No smaller copies made · 3 already small enough · 1 online-only, not downloaded");
        assert_eq!(done_text(true, &none), "줄인 사본을 만들지 않았습니다 · 이미 작아서 건너뜀 3 · 온라인 전용이라 건너뜀 1");
    }

    // Encodes a w × h picture (top-left quarter red, the rest blue) with WIC, with an orientation and a date taken
    // for a JPEG.
    unsafe fn make_pic(wic: &IWICImagingFactory, path: &Path, w: u32, h: u32, jpeg: bool, orient: u16, taken: &str) {
        make_pic_of(wic, path, w, h, jpeg, orient, taken, &|x, y| if x < w / 2 && y < h / 2 { [0, 0, 255, 255] } else { [255, 0, 0, 255] });
    }

    // The same with each pixel's BGRA given by `at`.
    #[allow(clippy::too_many_arguments)]
    unsafe fn make_pic_of(wic: &IWICImagingFactory, path: &Path, w: u32, h: u32, jpeg: bool, orient: u16, taken: &str, at: &dyn Fn(u32, u32) -> [u8; 4]) {
        let px: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| at(x, y))).collect();
        let bmp = wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppBGRA, w * 4, &px).unwrap();
        let conv = wic.CreateFormatConverter().unwrap();
        let fmt = if px.chunks_exact(4).all(|p| p[3] == 255) { GUID_WICPixelFormat24bppBGR } else { GUID_WICPixelFormat32bppBGRA };
        conv.Initialize(&bmp, &fmt, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).unwrap();
        let stream = wic.CreateStream().unwrap();
        stream.InitializeFromFilename(&HSTRING::from(path.to_string_lossy().as_ref()), GENERIC_WRITE.0).unwrap();
        let enc = wic.CreateEncoder(if jpeg { &GUID_ContainerFormatJpeg } else { &GUID_ContainerFormatPng }, std::ptr::null()).unwrap();
        enc.Initialize(&stream, WICBitmapEncoderNoCache).unwrap();
        let (mut fr, mut props) = (None, None);
        enc.CreateNewFrame(&mut fr, &mut props).unwrap();
        let fr = fr.unwrap();
        fr.Initialize(props.as_ref()).unwrap();
        if jpeg {
            let wr = fr.GetMetadataQueryWriter().unwrap();
            wr.SetMetadataByName(w!("/app1/ifd/{ushort=274}"), &PROPVARIANT::from(orient)).unwrap();
            let t = PROPVARIANT::from(BSTR::from(taken));
            // EXIF wants an ANSI string: let the property system turn the BSTR into one
            let mut a = PROPVARIANT::default();
            _ = windows::Win32::System::Com::StructuredStorage::PropVariantChangeType(&mut a, &t, windows::Win32::System::Com::StructuredStorage::PROPVAR_CHANGE_FLAGS(0), windows::Win32::System::Variant::VT_LPSTR);
            wr.SetMetadataByName(&HSTRING::from(TAKEN_JPEG), &a).unwrap();
        }
        fr.WriteSource(&conv, std::ptr::null()).unwrap();
        fr.Commit().unwrap();
        enc.Commit().unwrap();
    }

    // (width, height, red at the top-left, red at the top-right, the date taken) of a picture file
    unsafe fn look(wic: &IWICImagingFactory, path: &Path) -> (u32, u32, bool, bool, Option<String>) {
        let dec = wic.CreateDecoderFromFilename(&HSTRING::from(path.to_string_lossy().as_ref()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).unwrap();
        let frame = dec.GetFrame(0).unwrap();
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).unwrap();
        let conv = wic.CreateFormatConverter().unwrap();
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).unwrap();
        let mut px = vec![0u8; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut px).unwrap();
        let red = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            px[i + 2] > 200 && px[i] < 60
        };
        let mut v = PROPVARIANT::default();
        let taken = frame.GetMetadataQueryReader().ok().and_then(|r| r.GetMetadataByName(&HSTRING::from(TAKEN_JPEG), &mut v).ok()).map(|_| v.to_string());
        (w, h, red(w / 8, h / 8), red(w - 1 - w / 8, h / 8), taken)
    }

    #[test]
    fn shrinks_real_pictures() {
        unsafe {
            _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            let d = std::env::temp_dir().join(format!("grids-photos-{}", std::process::id()));
            _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            // a 4000 × 3000 PNG: 1920 × 1440, still PNG, the original as it was, the same date modified
            let big = d.join("big.png");
            make_pic(&wic, &big, 4000, 3000, false, 1, "");
            let before = std::fs::read(&big).unwrap();
            let t = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
            std::fs::File::options().write(true).open(&big).unwrap().set_modified(t).unwrap();
            assert!(matches!(shrink_file(&wic, &big.to_string_lossy(), 1920, Some(t)), Ok(Shrunk::Made)));
            let out = d.join("big (1920px).png");
            let (w, h, tl, tr_, _) = look(&wic, &out);
            assert_eq!((w, h, tl, tr_), (1920, 1440, true, false));
            assert_eq!(std::fs::metadata(&out).unwrap().modified().unwrap(), t);
            assert_eq!(std::fs::read(&big).unwrap(), before);
            // again: a second name, the first copy left alone
            let first = std::fs::read(&out).unwrap();
            assert!(matches!(shrink_file(&wic, &big.to_string_lossy(), 1920, None), Ok(Shrunk::Made)));
            assert!(d.join("big (1920px) (2).png").exists());
            assert_eq!(std::fs::read(&out).unwrap(), first);
            // already small: nothing made
            assert!(matches!(shrink_file(&wic, &big.to_string_lossy(), 4000, None), Ok(Shrunk::Small)));
            // a JPEG stored on its side (orientation 6: turn 90° clockwise): upright, the red corner top right
            let side = d.join("side.jpg");
            make_pic(&wic, &side, 1600, 1200, true, 6, "2024:05:01 12:34:56");
            assert!(matches!(shrink_file(&wic, &side.to_string_lossy(), 1280, None), Ok(Shrunk::Made)));
            let (w, h, tl, tr_, taken) = look(&wic, &d.join("side (1280px).jpg"));
            assert_eq!((w, h, tl, tr_), (960, 1280, false, true));
            assert_eq!(taken.as_deref(), Some("2024:05:01 12:34:56"));
            // a file that isn't a picture: an error, nothing written
            let txt = d.join("fake.jpg");
            std::fs::write(&txt, b"not a picture").unwrap();
            assert!(shrink_file(&wic, &txt.to_string_lossy(), 1280, None).is_err());
            assert!(!d.join("fake (1280px).jpg").exists());
            _ = std::fs::remove_dir_all(&d);
        }
    }

    // Windows' own JPEG and PNG cleaned (photoclean.rs): every pixel the same, still turned, the date taken gone.
    #[test]
    fn cleaned_copies_of_real_pictures() {
        unsafe {
            _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            let d = std::env::temp_dir().join(format!("grids-cleaned-{}", std::process::id()));
            _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            let read = |path: &Path| {
                let dec = wic.CreateDecoderFromFilename(&HSTRING::from(path.to_string_lossy().as_ref()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).unwrap();
                let frame = dec.GetFrame(0).unwrap();
                let conv = wic.CreateFormatConverter().unwrap();
                conv.Initialize(&frame, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).unwrap();
                let mut px = vec![0u8; 320 * 240 * 4];
                conv.CopyPixels(std::ptr::null(), 320 * 4, &mut px).unwrap();
                (px, orient_taken(&frame, true).0)
            };
            for (name, jpeg, turn) in [("a.jpg", true, 6), ("b.jpg", true, 1), ("c.png", false, 1)] {
                let (from, to) = (d.join(name), d.join(format!("clean {name}")));
                make_pic_of(&wic, &from, 320, 240, jpeg, turn, "2024:05:01 12:34:56", &|x, y| [x as u8, y as u8, (x * y) as u8, if jpeg { 255 } else { x as u8 }]);
                std::fs::write(&to, clean_photo(&std::fs::read(&from).unwrap()).unwrap()).unwrap();
                assert!(read(&from) == read(&to) && read(&to).1 == turn, "{name}");
                assert_eq!((look(&wic, &from).4.is_some(), look(&wic, &to).4), (jpeg, None), "{name}");
            }
            _ = std::fs::remove_dir_all(&d);
        }
    }

    // Real files into a PDF (photopdf.rs), read back with Windows' own PDF engine: a page each, the red corner where it
    // belongs, see-through parts white, every page of a TIFF; an unreadable file is told, the originals stay as they were.
    #[test]
    fn real_pictures_into_a_pdf() {
        use crate::preview::{pdf_open, pdf_page, Paged};
        unsafe {
            _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); // as hwp_pages_on_windows: the PDF engine is waited for
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            let d = std::env::temp_dir().join(format!("grids-photopdf-{}", std::process::id()));
            _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            make_pic(&wic, &d.join("p1.png"), 3200, 2400, false, 1, "");
            make_pic(&wic, &d.join("p2.jpg"), 1600, 1200, true, 6, "2024:05:01 12:34:56"); // upright: 1200 × 1600
            make_pic_of(&wic, &d.join("p3.png"), 800, 600, false, 1, "", &|x, _| if x < 400 { [0, 0, 0, 0] } else { [0, 0, 255, 255] });
            std::fs::write(d.join("p4.jpg"), b"not a picture").unwrap();
            // two pages of 300 × 400, blue then red
            let stream = wic.CreateStream().unwrap();
            stream.InitializeFromFilename(&HSTRING::from(d.join("p5.tif").to_string_lossy().as_ref()), GENERIC_WRITE.0).unwrap();
            let enc = wic.CreateEncoder(&GUID_ContainerFormatTiff, std::ptr::null()).unwrap();
            enc.Initialize(&stream, WICBitmapEncoderNoCache).unwrap();
            for red in [0u8, 255] {
                let px = [255 - red, 0, red, 255].repeat(300 * 400);
                let bmp = wic.CreateBitmapFromMemory(300, 400, &GUID_WICPixelFormat32bppBGRA, 1200, &px).unwrap();
                let (mut fr, mut props) = (None, None);
                enc.CreateNewFrame(&mut fr, &mut props).unwrap();
                let fr = fr.unwrap();
                fr.Initialize(props.as_ref()).unwrap();
                fr.WriteSource(&bmp, std::ptr::null()).unwrap();
                fr.Commit().unwrap();
            }
            enc.Commit().unwrap();
            drop((enc, stream));
            let names = ["p1.png", "p2.jpg", "p3.png", "p4.jpg", "p5.tif"];
            let paths = names.map(|n| d.join(n).to_string_lossy().into_owned());
            let before = names.map(|n| std::fs::read(d.join(n)).unwrap());
            let mut told = Vec::new();
            let c = combine_photos(&paths, &d, "Set", &|| false, &mut |k| told.push(k)).unwrap();
            let first = std::fs::read(d.join("Set.pdf")).unwrap();
            assert_eq!(c, PdfMade { name: "Set.pdf".into(), photos: 4, pages: 5, bytes: first.len() as u64, bad: 1, online: 0, missed: "p4.jpg".into() });
            assert_eq!(told, [0, 1, 2, 3, 4]);
            let doc = pdf_open(&d.join("Set.pdf").to_string_lossy()).unwrap();
            let Paged::Pdf(pdf) = &doc else { panic!("not a PDF") };
            assert_eq!(pdf.PageCount().unwrap(), 5);
            // (the page is on its side, the colours an eighth in from the picture's top left, top right and bottom left)
            let page = |i: u32, w: u32, h: u32| {
                let [pw, ph, x, y, iw, ih] = page_fit(w, h);
                let p = pdf_page(&doc, i, pw as i32, ph as i32).unwrap();
                let at = |fx: f64, fy: f64| {
                    let (px, py) = ((x + iw * fx) / pw * p.w as f64, (y + ih * fy) / ph * p.h as f64);
                    let o = (py as usize * p.w as usize + px as usize) * 4;
                    let (b, g, r) = (p.bgra[o], p.bgra[o + 1], p.bgra[o + 2]);
                    match (b > 200, g > 200, r > 200) {
                        (true, true, true) => 'w',
                        (false, false, true) if b < 60 && g < 60 => 'r',
                        (true, false, false) if g < 60 && r < 60 => 'b',
                        _ => '?',
                    }
                };
                (p.w > p.h, [at(0.125, 0.125), at(0.875, 0.125), at(0.125, 0.875)])
            };
            assert_eq!(page(0, 2560, 1920), (true, ['r', 'b', 'b']));
            assert_eq!(page(1, 1200, 1600), (false, ['b', 'r', 'b'])); // turned: the red corner top right
            assert_eq!(page(2, 800, 600), (true, ['w', 'r', 'w'])); // see-through: white, not black
            assert_eq!(page(3, 300, 400), (false, ['b', 'b', 'b']));
            assert_eq!(page(4, 300, 400), (false, ['r', 'r', 'r']));
            // again: a second name, the first PDF left alone
            assert_eq!(combine_photos(&paths[..1], &d, "Set", &|| false, &mut |_| {}).unwrap().name, "Set (2).pdf");
            // stopped on the second photo, or nothing readable: no file
            let asked = std::cell::Cell::new(0);
            let stop = || asked.replace(asked.get() + 1) == 1;
            assert_eq!(combine_photos(&paths, &d, "Stopped", &stop, &mut |_| {}), Err(PdfFail::Stop));
            let c = combine_photos(&paths[3..4], &d, "None", &|| false, &mut |_| {}).unwrap();
            assert_eq!((c.name.as_str(), c.pages, c.bad), ("", 0, 1));
            assert!(!d.join("Stopped.pdf").exists() && !d.join("None.pdf").exists());
            assert_eq!(std::fs::read(d.join("Set.pdf")).unwrap(), first);
            assert!(names.map(|n| std::fs::read(d.join(n)).unwrap()) == before, "the originals changed");
            drop(doc);
            _ = std::fs::remove_dir_all(&d);
        }
    }

    // Real files: smaller, turned and converted copies pair up; a picture that differs in a part, in shape, is nearly
    // one colour, see-through or unreadable never does.
    #[test]
    fn same_photo_in_real_pictures() {
        unsafe {
            _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            let d = std::env::temp_dir().join(format!("grids-same-{}", std::process::id()));
            _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            let shrink = |n: &str| assert!(matches!(shrink_file(&wic, &d.join(n).to_string_lossy(), 1280, None), Ok(Shrunk::Made)), "{n}");
            make_pic(&wic, &d.join("a.jpg"), 1600, 1200, true, 1, "2024:05:01 12:34:56");
            make_pic(&wic, &d.join("a.png"), 1600, 1200, false, 1, "");
            shrink("a.jpg");
            shrink("a.png");
            make_pic(&wic, &d.join("side.jpg"), 1600, 1200, true, 6, "2024:05:01 12:34:56");
            shrink("side.jpg");
            make_pic(&wic, &d.join("wide.png"), 1600, 1000, false, 1, "");
            make_pic_of(&wic, &d.join("dot.png"), 1280, 960, false, 1, "", &|x, y| match (x, y) {
                (900..=959, 700..=759) => [255, 255, 255, 255],
                _ if x < 640 && y < 480 => [0, 0, 255, 255],
                _ => [255, 0, 0, 255],
            });
            make_pic_of(&wic, &d.join("flat.png"), 800, 600, false, 1, "", &|_, _| [200, 200, 200, 255]);
            make_pic_of(&wic, &d.join("clear.png"), 800, 600, false, 1, "", &|x, _| [x as u8, 0, 0, if x < 400 { 0 } else { 255 }]);
            std::fs::write(d.join("fake.jpg"), b"not a picture").unwrap();
            let names = ["a.jpg", "a.png", "a (1280px).jpg", "a (1280px).png", "side.jpg", "side (1280px).jpg", "wide.png", "dot.png", "flat.png", "clear.png", "fake.jpg"];
            let paths = names.map(|n| d.join(n).to_string_lossy().into_owned());
            let mut told = Vec::new();
            let got = same_photos_on(&paths, 1, &|| false, &mut |_, done, of| told.push((done, of)));
            let stopped = same_photos(&paths, &|| true, &mut |_, _, _| {});
            _ = std::fs::remove_dir_all(&d);
            let (pairs, left) = got.expect("not stopped");
            let mut pairs: Vec<(&str, &str)> = pairs.iter().map(|p| (p.copy.0.as_str(), p.keep.0.as_str())).collect();
            pairs.sort();
            assert_eq!(pairs, [("a (1280px).jpg", "a.jpg"), ("a (1280px).png", "a.jpg"), ("a.png", "a.jpg"), ("side (1280px).jpg", "side.jpg")]);
            assert_eq!(left, 3, "flat, see-through, not a picture");
            assert_eq!((told.len(), told[0], told[10]), (11, (0, 11), (10, 11)));
            assert_eq!(stopped, None);
        }
    }

    // Four threads make the same files, counts and pairs as one, the " (2)" on the same photo.
    #[test]
    fn photos_on_four_threads_as_on_one() {
        unsafe {
            _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            let top = std::env::temp_dir().join(format!("grids-threads-{}", std::process::id()));
            _ = std::fs::remove_dir_all(&top);
            let runs = [1, 4].map(|workers: usize| {
                let d = top.join(workers.to_string());
                std::fs::create_dir_all(&d).unwrap();
                make_pic(&wic, &d.join("a.png"), 1600, 800, false, 1, "");
                make_pic(&wic, &d.join("A.bmp"), 1400, 1400, false, 1, ""); // a PNG inside: its copy wants a.png's name
                make_pic(&wic, &d.join("c.jpg"), 1600, 1200, true, 6, "2024:05:01 12:34:56");
                for n in ["c1.jpg", "c2.jpg", "c3.jpg"] {
                    std::fs::copy(d.join("c.jpg"), d.join(n)).unwrap();
                }
                make_pic(&wic, &d.join("small.png"), 800, 600, false, 1, "");
                std::fs::write(d.join("fake.jpg"), b"not a picture").unwrap();
                let full = |n: &str| d.join(n).to_string_lossy().into_owned();
                let photos = ["a.png", "c.jpg", "c1.jpg", "small.png", "c2.jpg", "A.bmp", "fake.jpg", "c3.jpg", "gone.jpg"].map(full);
                assert_eq!(name_groups(&photos), [vec![0, 5], vec![1], vec![2], vec![3], vec![4], vec![6], vec![7], vec![8]]);
                let c = shrink_all(&photos, 1280, false, workers);
                assert_eq!(c, ShrinkCount { made: 6, small: 1, online: 0, bad: 2, unsaved: 0 }, "{workers} threads");
                let size = |n: &str| {
                    let l = look(&wic, &d.join(n));
                    (l.0, l.1)
                };
                assert_eq!((size("a (1280px).png"), size("A (1280px) (2).png")), ((1280, 640), (1280, 1280)), "{workers} threads");
                let mut names: Vec<String> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
                names.sort();
                let paths: Vec<String> = names.iter().map(|n| full(n)).collect();
                let same = same_photos_on(&paths, workers, &|| false, &mut |_, _, _| {}).expect("not stopped");
                assert_eq!((same.0.len(), same.1), (6, 1), "{workers} threads");
                assert_eq!(same_photos_on(&paths, workers, &|| true, &mut |_, _, _| {}), None);
                let bytes: Vec<Vec<u8>> = paths.iter().map(|p| std::fs::read(p).unwrap()).collect();
                (names, bytes, same)
            });
            _ = std::fs::remove_dir_all(&top);
            assert_eq!((&runs[0].0, &runs[0].2), (&runs[1].0, &runs[1].2));
            assert!(runs[0].1 == runs[1].1, "the files differ");
            // a panic costs its own photo only
            let (each, done) = ((0..9).map(|k| vec![k]).collect::<Vec<_>>(), AtomicUsize::new(0));
            let one = |_: &IWICImagingFactory, k: usize| if k == 2 { panic!("photo 2, on purpose") } else { Some(k) };
            let got = share_photos(&each, 4, false, &AtomicBool::new(false), &done, &one, &mut |_| {});
            assert_eq!(got, (0..9).map(|k| Some((k != 2).then_some(k))).collect::<Vec<_>>());
            assert_eq!(done.into_inner(), 9);
        }
    }
}
