use crate::*;
use std::sync::atomic::AtomicU64;

// ---------- ⇄ menu, Photos: a folder's thumbnails made ahead, or the selected files' made again ----------
// Explorer's view makes a thumbnail only once its file scrolls into sight, so a folder of thousands of photos shows
// empty icons for a while. This asks Windows' own thumbnail cache for them beforehand, subfolders included; the view
// then finds them there. For selected files the cache is told to make them anew: a black one, or one of an older
// picture. The files are only read, online-only ones never. Like WinThumbsPreloader, ACDSee, XnView.

pub(crate) const ID_THUMBS: usize = 1238; // ⇄ menu: the whole folder; while it runs the same row stops it (1237 is ID_CHECKS)
pub(crate) const ID_THUMBS_NEW: usize = 1239; // in its place with pictures or videos selected (1240 is ID_FIT)
const THUMB_SIZES: [u32; 2] = [96, 256]; // medium icons; large and extra large ones (the view asks for 256 at most)

static MAKING: AtomicBool = AtomicBool::new(false);
// Its Stop row, or Grids closing: no further file is begun. Not in JOBS: it only reads, so it isn't waited for.
pub(crate) static THUMBS_STOP: AtomicBool = AtomicBool::new(false);
static DONE: AtomicU64 = AtomicU64::new(0);
static TOTAL: AtomicU64 = AtomicU64::new(0);

struct MakingDone;
impl Drop for MakingDone {
    fn drop(&mut self) {
        MAKING.store(false, Ordering::SeqCst);
    }
}

/// (files done, of) while thumbnails are made, 0 of 0 while the files are looked for: the taskbar button, the status line's bar.
pub(crate) fn thumbs_progress() -> Option<(u64, u64)> {
    MAKING.load(Ordering::SeqCst).then(|| (DONE.load(Ordering::Relaxed), TOTAL.load(Ordering::Relaxed)))
}

// "._IMG_1.JPG" is what a Mac leaves beside a photo on a USB drive, no picture.
fn thumb_file(name: &str) -> bool {
    thumb_ext(&ext_of(name)) && !name.starts_with("._")
}

/// The selected pictures and videos, with only files selected, all in one folder; none: the row is for the whole folder.
pub(crate) fn thumb_picks(picked: &std::result::Result<Vec<String>, Pick>, no_dirs: bool, here: &str) -> Vec<String> {
    let files = picked.as_ref().ok().filter(|_| org_ok(picked, no_dirs, here));
    files.into_iter().flatten().filter(|p| thumb_file(base_name(p))).cloned().collect()
}

#[derive(Debug, Default)]
struct ThumbScan {
    plan: Vec<String>,
    online: usize, // online-only: left out
    walk: CloudWalk,
}

unsafe fn thumb_scan(dir: &str, cap: usize, state: StateFn, stop: &dyn Fn() -> bool) -> ThumbScan {
    let (mut plan, mut online) = (Vec::new(), 0);
    let walk = cloud_walk(dir, cap, state, |_| !stop(), |at, files| {
        for f in files.iter().filter(|f| thumb_file(&f.name)) {
            if cloud_only(f.attr) {
                online += 1;
            } else {
                plan.push(at.join(&f.name).to_string_lossy().into_owned());
            }
        }
    });
    ThumbScan { plan, online, walk }
}

#[derive(Debug, Default, PartialEq)]
struct ThumbCount {
    made: usize, // Windows said yes for every size
    bad: usize,
    online: usize,
    stopped: bool,
}

// One by one. `online`: looked at again right before the file is read; `each` gets the files done so far.
fn thumbs_all(plan: &[String], online: &dyn Fn(&str) -> bool, make: &dyn Fn(&str) -> bool, stop: &dyn Fn() -> bool, each: &mut dyn FnMut(usize)) -> ThumbCount {
    let mut c = ThumbCount::default();
    for (k, p) in plan.iter().enumerate() {
        if stop() {
            c.stopped = true;
            break;
        }
        if online(p) {
            c.online += 1;
        } else if make(p) {
            c.made += 1;
        } else {
            c.bad += 1;
        }
        each(k + 1);
    }
    c
}

// No WTS_EXTRACTINPROC: a broken codec then fails in Windows' own helper process, not in Grids.
unsafe fn thumb_make(cache: &IThumbnailCache, path: &str, flags: WTS_FLAGS) -> bool {
    let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(path), None) else { return false };
    THUMB_SIZES.iter().all(|&px| {
        let mut pic: Option<ISharedBitmap> = None;
        cache.GetThumbnail(&item, px, flags, Some(&mut pic), None, None).is_ok()
    })
}

fn thumbs_doing(pct: u64, k: usize, n: usize, ko: bool) -> String {
    if ko {
        format!("썸네일 만드는 중… {pct}% ({k}/{n}) · Ctrl+M, H, T로 중지")
    } else {
        format!("Making thumbnails… {pct}% ({k}/{n}) · Ctrl+M, H, T stops it")
    }
}

// `renew`: of selected files. There only "asked for": whether the new one looks right can't be told from here.
fn thumbs_done_text(c: &ThumbCount, renew: bool, gaps: &str, ko: bool) -> String {
    let n = |n: usize| group_digits(n as u64);
    let mut t = match (c.made + c.bad + c.online, renew, ko) {
        (0, _, true) if !c.stopped => "썸네일을 만들 사진·동영상이 없음".to_string(),
        (0, _, false) if !c.stopped => "No photos or videos to make thumbnails of".to_string(),
        (_, false, true) => format!("썸네일 준비됨: {}개", n(c.made)),
        (_, false, false) => format!("Thumbnails ready: {}", n(c.made)),
        (_, true, true) => format!("썸네일 새로 만들기를 요청함: {}개", n(c.made)),
        (_, true, false) => format!("Asked Windows for new thumbnails: {}", n(c.made)),
    };
    let rows = [(c.bad, "couldn't be made", "만들 수 없음"), (c.online, "online-only, skipped", "온라인 전용이라 건너뜀")];
    for (k, en, what) in rows.into_iter().filter(|r| r.0 > 0) {
        t += &if ko { format!(" · {what} {}개", n(k)) } else { format!(" · {} {en}", n(k)) };
    }
    if c.stopped {
        t += if ko { " · 멈춤" } else { " · stopped" };
    }
    t + gaps
}

// `picks`: pictures or videos are selected, `local`: the pane's folder is on a drive of this PC or a USB one.
pub(crate) unsafe fn thumbs_menu(sub: HMENU, picks: bool, local: bool) {
    let (on, id, label) = match (thumbs_progress(), picks) {
        (Some((d, t)), _) => (true, ID_THUMBS, tr2(M_THUMBS_STOP).replace("{p}", &(d * 100 / t.max(1)).min(99).to_string())),
        (None, true) => (local, ID_THUMBS_NEW, tr2(M_THUMBS_NEW).to_string()),
        (None, false) => (local, ID_THUMBS, tr2(M_THUMBS).to_string()),
    };
    _ = AppendMenuW(sub, if on { MF_STRING } else { MF_STRING | MF_GRAYED }, id, &HSTRING::from(label));
}

// Picked from the ⇄ menu: `p` is what its row said, the selected files or the folder the pane shows now.
pub(crate) unsafe fn thumbs_pick(src: usize, p: usize, picked: std::result::Result<Vec<String>, Pick>) {
    if MAKING.load(Ordering::SeqCst) {
        THUMBS_STOP.store(true, Ordering::SeqCst);
        return set_note(tr("Stopping after the thumbnail being made now…", "지금 만드는 썸네일까지만 하고 멈추는 중…").into());
    }
    let dir = app(|a| a.s.paths[src].clone());
    let picks = (p == ID_THUMBS_NEW).then(|| thumb_picks(&picked, true, &dir));
    if !on_local_drive(&dir) || picks.as_ref().is_some_and(|p| p.is_empty()) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    MAKING.store(true, Ordering::SeqCst); // set on this thread only
    let done = MakingDone; // released when the worker ends, or right away if it can't start
    THUMBS_STOP.store(false, Ordering::SeqCst);
    DONE.store(0, Ordering::Relaxed);
    TOTAL.store(0, Ordering::Relaxed);
    set_note(tr("Looking for photos and videos…", "사진·동영상을 찾는 중…").into());
    let ko = KO.load(Ordering::Relaxed);
    let job = std::thread::Builder::new().spawn(move || {
        let _done = done;
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        save_note(thumbs_work(&dir, picks, ko), false);
        if com {
            CoUninitialize();
        }
    });
    if job.is_err() {
        _ = MessageBeep(MB_ICONWARNING);
    }
}

// Worker thread with COM up. Returns the status line's text.
unsafe fn thumbs_work(dir: &str, picks: Option<Vec<String>>, ko: bool) -> String {
    let Ok(cache) = CoCreateInstance::<_, IThumbnailCache>(&LocalThumbnailCache, None, CLSCTX_INPROC_SERVER) else {
        return tr("Windows' thumbnail cache isn't available", "Windows 썸네일 저장소를 쓸 수 없음").into();
    };
    let stop = || THUMBS_STOP.load(Ordering::SeqCst);
    let renew = picks.is_some();
    let scan = match picks {
        Some(plan) => ThumbScan { plan, ..Default::default() },
        None => thumb_scan(dir, UNSYNCED_CAP, up_api().map_or(no_state as StateFn, |(_, state)| state), &stop),
    };
    let n = scan.plan.len();
    TOTAL.store(n as u64, Ordering::Relaxed);
    let (mut shown, mut last) = (Instant::now(), u64::MAX);
    let mut each = |k: usize| {
        DONE.store(k as u64, Ordering::Relaxed);
        let pct = (k * 100 / n.max(1)).min(99) as u64;
        // at most once a second, and only another percent: each new note is read out by screen readers
        if pct != last && shown.elapsed() >= Duration::from_secs(1) && !stop() {
            save_note(thumbs_doing(pct, k, n, ko), false);
            (shown, last) = (Instant::now(), pct);
        }
    };
    let make = |p: &str| {
        let ok = thumb_make(&cache, p, if renew { WTS_FORCEEXTRACTION } else { WTS_EXTRACT });
        if ok && renew {
            // the views drop the old one and ask for it again
            SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(HSTRING::from(p).as_ptr() as _), None);
        }
        ok
    };
    let mut c = thumbs_all(&scan.plan, &|p| listed_online(p).is_some(), &make, &stop, &mut each);
    c.online += scan.online;
    c.stopped |= n == 0 && stop(); // stopped while looking
    thumbs_done_text(&c, renew, &clash_gaps(&scan.walk, ko), ko)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Storage::FileSystem::SetFileAttributesW;

    #[test]
    fn thumb_targets() {
        for (name, want) in [("IMG_1.JPG", true), ("a.heic", true), ("a.gif", true), ("clip.MP4", true), ("a.m2ts", true), ("a.ts", false), ("a.ico", false), ("a.txt", false), ("._IMG_1.JPG", false)] {
            assert_eq!(thumb_file(name), want, "{name}");
        }
        // pictures or videos among the selected files: only those; a folder among them or none of its kind: the whole folder
        let picks = |names: &[&str], no_dirs: bool| thumb_picks(&Ok(names.iter().map(|n| format!(r"C:\p\{n}")).collect()), no_dirs, r"C:\p");
        assert_eq!(picks(&["a.jpg", "b.txt", "c.mp4"], true), [r"C:\p\a.jpg", r"C:\p\c.mp4"]);
        assert!(picks(&["a.jpg", "sub"], false).is_empty() && picks(&["b.txt"], true).is_empty());
        assert!(thumb_picks(&Err(Pick::Empty), true, r"C:\p").is_empty());
    }

    #[test]
    fn thumb_runs() {
        let plan = ["a", "bad", "cloud", "b"].map(String::from);
        let run = |stop_at: usize| {
            let (seen, made) = (Cell::new(0), RefCell::new(Vec::new()));
            let make = |p: &str| {
                made.borrow_mut().push(p.to_string());
                p != "bad"
            };
            let c = thumbs_all(&plan, &|p| p == "cloud", &make, &|| seen.get() >= stop_at, &mut |k| seen.set(k));
            (c, seen.get(), made.into_inner())
        };
        let (c, seen, made) = run(usize::MAX);
        assert_eq!((c, seen), (ThumbCount { made: 2, bad: 1, online: 1, stopped: false }, 4));
        assert_eq!(made, ["a", "bad", "b"]); // the online-only one is never touched
        assert_eq!(run(1).0, ThumbCount { made: 1, stopped: true, ..Default::default() });
        assert!(!run(4).0.stopped); // asked to stop during the last one: all done
    }

    #[test]
    fn thumb_texts() {
        let c = ThumbCount { made: 1240, bad: 3, online: 12, stopped: false };
        assert_eq!(thumbs_done_text(&c, false, "", true), "썸네일 준비됨: 1,240개 · 만들 수 없음 3개 · 온라인 전용이라 건너뜀 12개");
        assert_eq!(thumbs_done_text(&c, false, "", false), "Thumbnails ready: 1,240 · 3 couldn't be made · 12 online-only, skipped");
        let c = ThumbCount { made: 2, stopped: true, ..Default::default() };
        assert_eq!(thumbs_done_text(&c, true, "", true), "썸네일 새로 만들기를 요청함: 2개 · 멈춤");
        assert_eq!(thumbs_done_text(&c, true, "", false), "Asked Windows for new thumbnails: 2 · stopped");
        let gaps = clash_gaps(&CloudWalk { partial: true, ..Default::default() }, true);
        assert_eq!(thumbs_done_text(&ThumbCount::default(), false, &gaps, true), "썸네일을 만들 사진·동영상이 없음 · 앞 200,000개 항목만 확인");
        assert_eq!(thumbs_done_text(&ThumbCount { stopped: true, ..Default::default() }, false, "", true), "썸네일 준비됨: 0개 · 멈춤");
        // the keys it names are the menu's own
        for (m, c) in [(M_PHOTO, 'H'), (M_THUMBS, 'T'), (M_THUMBS_NEW, 'T'), (M_THUMBS_STOP, 'T')] {
            assert_eq!([m.0, m.1].map(mnemonic), [Some(c); 2], "{m:?}");
        }
        assert!([false, true].iter().all(|&ko| thumbs_doing(37, 48, 128, ko).contains("37% (48/128) · Ctrl+M, H, T")));
    }

    // Real files: which are found, then Windows' own cache on a small picture (skipped where it can't be used).
    #[test]
    fn thumb_real_files() {
        let top = std::env::temp_dir().join(format!("grids-thumbs-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(top.join("sub")).unwrap();
        // 16 × 16, 24-bit, all grey
        let mut bmp = b"BM".to_vec();
        for v in [54 + 768u32, 0, 54, 40, 16, 16, 1 | 24 << 16, 0, 768, 0, 0, 0, 0] {
            bmp.extend(v.to_le_bytes());
        }
        bmp.resize(54 + 768, 0x80);
        for f in ["a.bmp", r"sub\b.BMP", "cloud.bmp", "notes.txt"] {
            std::fs::write(top.join(f), &bmp).unwrap();
        }
        let at = |f: &str| top.join(f).to_string_lossy().into_owned();
        unsafe {
            SetFileAttributesW(&HSTRING::from(at("cloud.bmp")), FILE_FLAGS_AND_ATTRIBUTES(0x1020)).unwrap(); // offline, as cold storage marks it
            let marked = listed_online(&at("cloud.bmp")).is_some();
            let scan = thumb_scan(&top.to_string_lossy(), UNSYNCED_CAP, no_state, &|| false);
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            match CoCreateInstance::<_, IThumbnailCache>(&LocalThumbnailCache, None, CLSCTX_INPROC_SERVER) {
                Ok(cache) => {
                    println!("made {}, made again {}", thumb_make(&cache, &at("a.bmp"), WTS_EXTRACT), thumb_make(&cache, &at("a.bmp"), WTS_FORCEEXTRACTION));
                    assert!(!thumb_make(&cache, &at("gone.bmp"), WTS_EXTRACT));
                }
                Err(e) => println!("skipped: no thumbnail cache here ({e})"),
            }
            if com {
                CoUninitialize();
            }
            _ = std::fs::remove_dir_all(&top);
            if marked {
                assert_eq!((scan.plan, scan.online), (vec![at("a.bmp"), at(r"sub\b.BMP")], 1));
            }
        }
    }
}
