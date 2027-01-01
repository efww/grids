use crate::*;
use std::io::Read;
use std::os::windows::fs::MetadataExt;

// ---------- ⇄ menu, photos: copies without the location and camera data ----------
// A phone's photo holds where, when and with what it was taken. The copy is the same picture bit for bit, not compressed
// again: only the parts of the file a picture is known to need are copied, so EXIF, XMP, IPTC, comments and anything
// unknown stay behind, as does what hangs on after the picture (a motion photo's film, an HDR gain map). A file that
// doesn't add up gives no copy. The copy's date modified is now: the original's is when it was taken. Like Explorer's
// Remove Properties and Personal Information, or ImageOptim.

pub(crate) const ID_PHOTO_CLEAN: usize = 1242; // ⇄ menu (1241 is the view menu's ID_VIEW_ALL)
const CLEAN_MAX: u64 = 200 << 20; // the file and its copy are in memory together; a WebP's is put together from parts, which takes more

// Why there is no copy.
#[derive(Debug, PartialEq)]
pub(crate) enum NoClean {
    Kind,   // not a JPEG, PNG or WebP; or a PNG or WebP its EXIF turns, which would lie on its side without it
    Broken, // cut short, or not put together as it should be
}

/// A picture file's bytes without its metadata; the type is told by the first bytes, not the name.
pub(crate) fn clean_photo(b: &[u8]) -> std::result::Result<Vec<u8>, NoClean> {
    let cleaned = match b {
        [0xFF, 0xD8, 0xFF, ..] => clean_jpeg(b).map(|out| (out, false)), // a turned one gets a tag for just that
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n', ..] => clean_png(b),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => clean_webp(b),
        _ => return Err(NoClean::Kind),
    };
    match cleaned {
        Some((out, false)) => Ok(out),
        Some((_, true)) => Err(NoClean::Kind),
        None => Err(NoClean::Broken),
    }
}

// The orientation in an EXIF block, "Exif\0\0" before it or not; 1: none, or no valid one. None: unreadable.
fn exif_turn(b: &[u8]) -> Option<u16> {
    let b = b.strip_prefix(b"Exif\0\0").unwrap_or(b);
    let big = b.starts_with(b"MM\0*");
    if !big && !b.starts_with(b"II*\0") {
        return None;
    }
    let short = |at: usize| b.get(at..at + 2).map(|v| if big { u16::from_be_bytes([v[0], v[1]]) } else { u16::from_le_bytes([v[0], v[1]]) });
    let (x, y) = (short(4)? as usize, short(6)? as usize);
    let ifd = if big { x << 16 | y } else { y << 16 | x };
    for k in 0..short(ifd)? as usize {
        let at = ifd + 2 + k * 12;
        if short(at)? == 274 {
            let turn = short(at + 8)?;
            return Some(if short(at + 2)? == 3 && (1..=8).contains(&turn) { turn } else { 1 });
        }
    }
    Some(1)
}

// One JPEG segment; `data` comes from one, so its length fits.
fn put_seg(out: &mut Vec<u8>, marker: u8, data: &[u8]) {
    out.extend([0xFF, marker]);
    out.extend((data.len() as u16 + 2).to_be_bytes());
    out.extend(data);
}

fn clean_jpeg(b: &[u8]) -> Option<Vec<u8>> {
    let (mut jfif, mut turn, mut frame, mut scan) = (None, None, false, false);
    let mut out = Vec::with_capacity(b.len());
    out.extend([0xFF, 0xD8]);
    let mut at = 2;
    loop {
        if *b.get(at)? != 0xFF {
            return None;
        }
        while *b.get(at)? == 0xFF {
            at += 1; // any number of them may stand before a marker
        }
        let marker = b[at];
        at += 1;
        if marker == 0xD9 {
            break; // the picture's end: whatever follows is left out
        }
        let len = u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize; // its own 2 bytes too
        let data = b.get(at + 2..at + len)?;
        at += len;
        match marker {
            // these two up to their fixed end: a JFIF one may carry a small picture after it
            0xE0 if data.starts_with(b"JFIF\0") => jfif = jfif.or(Some(data.get(..12)?)),
            0xEE if data.starts_with(b"Adobe") => put_seg(&mut out, marker, data.get(..12)?), // how the colours are stored
            0xE1 if data.starts_with(b"Exif\0\0") && turn.is_none() => turn = Some(exif_turn(data)?),
            0xE2 if data.starts_with(b"ICC_PROFILE\0") => put_seg(&mut out, marker, data), // not MPF, an APP2 as well
            0xE0..=0xEF | 0xFE => {}
            0xC0..=0xC7 | 0xC9..=0xCF | 0xDB..=0xDD => {
                frame |= !matches!(marker, 0xC4 | 0xCC | 0xDB..=0xDD); // else tables and the like
                put_seg(&mut out, marker, data);
            }
            0xDA if frame => {
                put_seg(&mut out, marker, data);
                let from = at;
                loop {
                    match b.get(at..at + 2)? {
                        [0xFF, 0 | 0xD0..=0xD7] => at += 2, // an FF in the picture's data, or a restart mark
                        [0xFF, 0xFF] => at += 1,
                        [0xFF, _] => break, // the next scan of a progressive one, or the end
                        _ => at += 1,
                    }
                }
                out.extend(&b[from..at]);
                scan = true;
            }
            _ => return None,
        }
    }
    if !scan {
        return None;
    }
    let mut head = Vec::new();
    if let Some(d) = jfif {
        put_seg(&mut head, 0xE0, &[d, &[0, 0]].concat()); // 0 × 0: no small picture
    }
    if let Some(t @ 2..=8) = turn {
        // one directory with one entry: 274, SHORT, 1 of them
        put_seg(&mut head, 0xE1, &[&b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0"[..], &[t as u8], &[0; 6]].concat());
    }
    out.splice(2..2, head); // put in place: no second copy of the picture
    out.extend([0xFF, 0xD9]);
    Some(out)
}

// The chunks are copied with their checksums; the flag: its EXIF turns it.
fn clean_png(b: &[u8]) -> Option<(Vec<u8>, bool)> {
    let (mut at, mut turned, mut pixels) = (8, false, false);
    let mut out = b[..at].to_vec();
    loop {
        let len = u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize;
        let chunk = b.get(at..at + 12 + len)?;
        let kind = &chunk[4..8];
        if (kind == b"IHDR") != (at == 8) {
            return None;
        }
        match kind {
            b"IHDR" | b"PLTE" | b"IDAT" | b"tRNS" | b"bKGD" | b"pHYs" => out.extend(chunk),
            b"cHRM" | b"gAMA" | b"iCCP" | b"sBIT" | b"sRGB" | b"cICP" | b"mDCV" | b"cLLI" => out.extend(chunk), // colours
            b"acTL" | b"fcTL" | b"fdAT" => out.extend(chunk), // an animated one's frames
            b"IEND" if len == 0 && pixels => {
                out.extend(chunk);
                return Some((out, turned));
            }
            b"eXIf" => turned |= exif_turn(&chunk[8..8 + len])? != 1,
            _ if kind[0].is_ascii_lowercase() => {} // a picture can be shown without it
            _ => return None,
        }
        pixels |= kind == b"IDAT";
        at += chunk.len();
    }
}

fn clean_webp(b: &[u8]) -> Option<(Vec<u8>, bool)> {
    let len = u32::from_le_bytes(b[4..8].try_into().ok()?) as usize;
    let (mut turned, mut pixels) = (false, false);
    let chunks = webp_chunks(b.get(12..8 + len)?, false, &mut turned, &mut pixels)?;
    let out = [b"RIFF", &(chunks.len() as u32 + 4).to_le_bytes()[..], b"WEBP", &chunks].concat();
    pixels.then_some((out, turned))
}

// `frame`: the chunks inside one frame of an animation.
fn webp_chunks(mut b: &[u8], frame: bool, turned: &mut bool, pixels: &mut bool) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(b.len());
    while !b.is_empty() {
        let len = u32::from_le_bytes(b.get(4..8)?.try_into().ok()?) as usize;
        let (kind, mut data) = (&b[..4], b.get(8..8 + len)?.to_vec());
        b = b.get(8 + len + len % 2..)?; // padded to an even length
        match kind {
            b"VP8X" => *data.first_mut()? &= !0x0C, // it has EXIF, it has XMP
            b"ANMF" if !frame => data = [data.get(..16)?, &webp_chunks(&data[16..], true, turned, pixels)?].concat(),
            b"VP8 " | b"VP8L" => *pixels = true,
            b"ALPH" | b"ANIM" | b"ICCP" => {}
            b"EXIF" => {
                *turned |= exif_turn(&data)? != 1;
                continue;
            }
            _ => continue,
        }
        out.extend(kind);
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(&data);
        out.extend(&[0][..data.len() % 2]);
    }
    Some(out)
}

// "IMG_1234 (no info).jpg", " (k)" from the second try on.
fn cleaned_name(ko: bool, file: &str, k: u32) -> String {
    let (stem, ext) = file.rsplit_once('.').unwrap_or((file, ""));
    let n = if k >= 2 { format!(" ({k})") } else { String::new() };
    format!("{stem} ({}){n}.{ext}", if ko { "정보 지움" } else { "no info" })
}

#[derive(Debug, Default, PartialEq)]
struct CleanCount {
    made: usize,
    kind: usize,
    online: usize, // online-only cloud files: never downloaded for this
    bad: usize,    // couldn't be read, damaged, or over CLEAN_MAX
    unsaved: usize,
    stopped: bool,
}

// The file's bytes; of one that can't be cleaned only the first few (a raw photo on a network drive is big).
fn read_photo(path: &str) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut b = Vec::new();
    (&mut f).take(12).read_to_end(&mut b).ok()?;
    if clean_photo(&b) != Err(NoClean::Kind) {
        f.read_to_end(&mut b).ok()?;
    }
    Some(b)
}

fn clean_all(photos: &[String], ko: bool, stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(usize)) -> CleanCount {
    let mut c = CleanCount::default();
    for (k, path) in photos.iter().enumerate() {
        if stop() {
            c.stopped = true;
            break;
        }
        tell(k);
        let m = std::fs::metadata(path).ok().filter(|m| m.is_file());
        if m.as_ref().is_some_and(|m| held_cloud_only(m.file_attributes())) {
            c.online += 1;
            continue;
        }
        let bytes = m.filter(|m| m.len() <= CLEAN_MAX).and_then(|_| read_photo(path));
        *match (bytes.map(|b| clean_photo(&b)), Path::new(path).parent()) {
            (Some(Ok(b)), Some(dir)) => match save_unique(dir, |k| cleaned_name(ko, base_name(path), k), &b) {
                Ok(_) => &mut c.made,
                Err(_) => &mut c.unsaved,
            },
            (Some(Err(NoClean::Kind)), _) => &mut c.kind,
            _ => &mut c.bad,
        } += 1;
    }
    c
}

// The status line's words when it is over; (text, warn).
fn clean_text(ko: bool, c: &CleanCount) -> (String, bool) {
    let mut t = String::from(if !c.stopped { "" } else if ko { "멈춤 · " } else { "Stopped · " });
    t += &match (ko, c.made) {
        (true, 0) => "위치·촬영 정보를 지운 사본을 만들지 않았습니다".to_string(),
        (true, n) => format!("위치·촬영 정보를 지운 사본 {n}장을 만들었습니다"),
        (false, 0) => "No copies without GPS and camera data made".to_string(),
        (false, 1) => "Made 1 copy without GPS and camera data".to_string(),
        (false, n) => format!("Made {n} copies without GPS and camera data"),
    };
    let parts = [
        (c.kind, "can't be cleaned (HEIC, TIFF, raw …): a smaller copy leaves the location out", "못 지우는 형식(HEIC·TIFF·RAW 등, 크기 줄인 사본을 쓰면 위치가 빠짐)"),
        (c.online, "online-only, not downloaded", "온라인 전용이라 건너뜀"),
        (c.bad, "couldn't be read", "못 읽음"),
        (c.unsaved, "couldn't be saved", "저장하지 못함"),
    ];
    for (n, en, k) in parts.iter().filter(|p| p.0 > 0) {
        t += &if ko { format!(" · {k} {n}") } else { format!(" · {n} {en}") };
    }
    (t, c.stopped || parts.iter().any(|p| p.0 > 0))
}

fn clean_progress(ko: bool, k: usize, n: usize) -> String {
    if ko { format!("사진의 위치·촬영 정보 지우는 중 {k}/{n}…") } else { format!("Copying photos without GPS and camera data {k}/{n}…") }
}

// Picked from the ⇄ menu: the selection it counted, checked again; the copies are made on a worker thread.
pub(crate) unsafe fn clean_photos(src: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let here = app(|a| a.s.paths[src].clone());
    if !photo_ok(&picked, true, &here) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let photos: Vec<String> = picked.unwrap_or_default().into_iter().filter(|p| shrink_ext(p)).collect();
    let (n, ko) = (photos.len(), KO.load(Ordering::Relaxed));
    photo_job(n, clean_progress(ko, 0, n), move || {
        let mut shown = Instant::now();
        let stop = || PHOTOS_STOP.load(Ordering::Relaxed);
        let c = clean_all(&photos, ko, &stop, &mut |k| photo_step(k, &mut shown, || clean_progress(ko, k, n)));
        let (text, warn) = clean_text(ko, &c);
        save_note(text, warn);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARK: &[u8] = b"SECRET"; // stands in every part that must go

    // A camera's EXIF: a maker and an orientation entry, then the maker's name.
    fn exif(big: bool, turn: u16) -> Vec<u8> {
        let s = |v: u16| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        let l = |v: u32| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        let maker = [&s(271)[..], &s(2), &l(6), &l(38)].concat();
        let orient = [&s(274)[..], &s(3), &l(1), &s(turn), &s(0)].concat();
        [if big { b"MM\0*" } else { b"II*\0" }, &l(8)[..], &s(2), &maker, &orient, &l(0), MARK].concat()
    }

    fn seg(marker: u8, parts: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        put_seg(&mut out, marker, &parts.concat());
        out
    }

    // (a progressive JPEG with everything in it, what its copy must be, where its picture ends)
    fn jpeg(exif: &[u8], tag: &[u8]) -> (Vec<u8>, Vec<u8>, usize) {
        let jfif = b"JFIF\0\x01\x02\x01\0\x48\0\x48";
        let icc = seg(0xE2, &[b"ICC_PROFILE\0\x01\x01 colours"]);
        let pic = [
            seg(0xDB, &[&[1; 65]]), seg(0xC2, &[&[8, 0, 8, 0, 8, 1, 1, 0x11, 0]]), seg(0xC4, &[&[2; 20]]), seg(0xDD, &[&[0, 4]]),
            seg(0xDA, &[&[1, 1, 0, 0, 0, 1]]), b"\x12\xFF\0\x34\xFF\xD0\x56\xFF\xD7".to_vec(), seg(0xC4, &[&[3; 20]]),
            seg(0xDA, &[&[1, 1, 0, 1, 63, 0]]), b"\x78\xFF\0\xFF\0".to_vec(), vec![0xFF, 0xD9],
        ].concat();
        let all = [
            vec![0xFF, 0xD8], seg(0xE1, &[b"Exif\0\0", exif]), seg(0xE1, &[b"http://ns.adobe.com/xap/1.0/\0", MARK]),
            seg(0xE0, &[jfif, &[1, 2], MARK]), seg(0xE0, &[b"JFXX\0", MARK]), icc.clone(), seg(0xE2, &[b"MPF\0", MARK]),
            seg(0xED, &[b"Photoshop 3.0\0", MARK]), vec![0xFF; 3], seg(0xFE, &[MARK]), seg(0xEE, &[b"Adobe\0\x64\0\0\0\0\x01", MARK]), pic.clone(),
        ].concat();
        let end = all.len();
        let want = [&[0xFF, 0xD8][..], &seg(0xE0, &[jfif, &[0, 0]]), tag, &icc, &seg(0xEE, &[b"Adobe\0\x64\0\0\0\0\x01"]), &pic].concat();
        ([&all, &b"\xFF\xD8\xFF a film "[..], MARK].concat(), want, end)
    }

    fn has_mark(b: &[u8]) -> bool {
        b.windows(MARK.len()).any(|w| w == MARK)
    }

    #[test]
    fn jpeg_keeps_only_the_picture() {
        for (big, turn) in [(true, 1), (false, 1), (true, 6), (false, 6), (true, 8), (false, 8), (true, 0), (false, 9)] {
            let kept = (2..=8).contains(&turn);
            let tag = if kept { seg(0xE1, &[b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0", &[turn as u8], &[0; 6]]) } else { vec![] };
            let (all, want, end) = jpeg(&exif(big, turn), &tag);
            let got = clean_photo(&all).unwrap();
            assert!(got == want && has_mark(&all) && !has_mark(&got), "{big} {turn}");
            if kept {
                assert_eq!(exif_turn(&tag[4..]), Some(turn)); // the tag reads back
            }
            assert_eq!(clean_photo(&got), Ok(want), "again: the same");
            assert!(clean_photo(&all[..end]).is_ok());
            assert!((0..end).all(|n| clean_photo(&all[..n]).is_err()), "cut short");
        }
        // an EXIF block that can't be read: how the photo is turned isn't known
        assert_eq!(clean_photo(&jpeg(b"MM\0*\0\0\xFF\xFF", b"").0), Err(NoClean::Broken));
        assert_eq!(clean_photo(b"\xFF\xD8\xFF\xD9"), Err(NoClean::Broken)); // no picture in it
    }

    #[test]
    fn png_keeps_only_the_picture() {
        let chunk = |kind: &[u8], data: &[u8]| [&(data.len() as u32).to_be_bytes()[..], kind, data, b"sum."].concat();
        let file = |chunks: &[Vec<u8>]| [b"\x89PNG\r\n\x1A\n".to_vec(), chunks.concat()].concat();
        let (head, icc, clear) = (chunk(b"IHDR", &[0; 13]), chunk(b"iCCP", b"colours"), chunk(b"tRNS", b"\0"));
        let (d1, d2, frame, end) = (chunk(b"IDAT", b"\x01IEND"), chunk(b"IDAT", b"\x02"), chunk(b"fdAT", b"\x03"), chunk(b"IEND", b""));
        let all = |turn: u16| {
            let gone = [&b"tEXt"[..], b"zTXt", b"iTXt", b"tIME", b"iDOT", b"caBX"].map(|k| chunk(k, MARK)).concat();
            file(&[head.clone(), chunk(b"eXIf", &exif(true, turn)), icc.clone(), gone, clear.clone(), d1.clone(), d2.clone(), frame.clone(), chunk(b"tEXt", MARK), end.clone()])
        };
        let want = file(&[head.clone(), icc.clone(), clear.clone(), d1.clone(), d2.clone(), frame.clone(), end.clone()]);
        assert_eq!(clean_photo(&[&all(1)[..], MARK].concat()).as_ref(), Ok(&want));
        assert_eq!(clean_photo(&want).as_ref(), Ok(&want));
        assert!((0..all(1).len()).all(|n| clean_photo(&all(1)[..n]).is_err()), "cut short");
        assert_eq!(clean_photo(&all(6)), Err(NoClean::Kind)); // turned
        for odd in [vec![head.clone(), chunk(b"CgBI", b"1"), d1.clone(), end.clone()], vec![head.clone(), end.clone()], vec![d1.clone(), end.clone()]] {
            assert_eq!(clean_photo(&file(&odd)), Err(NoClean::Broken));
        }
    }

    #[test]
    fn webp_keeps_only_the_picture() {
        let chunk = |kind: &[u8], data: &[u8]| [kind, &(data.len() as u32).to_le_bytes(), data, &[0][..data.len() % 2]].concat();
        let file = |chunks: &[Vec<u8>]| {
            let c = chunks.concat();
            [b"RIFF", &(c.len() as u32 + 4).to_le_bytes()[..], b"WEBP", &c].concat()
        };
        let (icc, alpha, pic) = (chunk(b"ICCP", b"colours"), chunk(b"ALPH", b"\x01"), chunk(b"VP8 ", b"pixels!"));
        let flags = |f: u8| chunk(b"VP8X", &[f, 0, 0, 0, 7, 0, 0, 7, 0, 0]);
        let all = |turn: u16| file(&[flags(0x3C), icc.clone(), alpha.clone(), pic.clone(), chunk(b"EXIF", &exif(false, turn)), chunk(b"XMP ", MARK), chunk(b"ABCD", MARK)]);
        let want = file(&[flags(0x30), icc.clone(), alpha.clone(), pic.clone()]);
        assert_eq!(clean_photo(&[&all(1)[..], MARK].concat()).as_ref(), Ok(&want));
        assert_eq!(clean_photo(&want).as_ref(), Ok(&want));
        assert!((0..all(1).len()).all(|n| clean_photo(&all(1)[..n]).is_err()), "cut short");
        assert_eq!(clean_photo(&all(8)), Err(NoClean::Kind)); // turned
        // an animation: each frame is gone through too
        let anim = |inside: &[Vec<u8>]| file(&[flags(2), chunk(b"ANIM", &[0; 6]), chunk(b"ANMF", &[vec![5; 16], inside.concat()].concat())]);
        assert_eq!(clean_photo(&anim(&[pic.clone(), chunk(b"ABCD", MARK)])), Ok(anim(&[pic.clone()])));
        assert_eq!(clean_photo(&file(&[flags(0)])), Err(NoClean::Broken)); // no picture in it
    }

    #[test]
    fn cleans_files_beside_the_originals() {
        let d = std::env::temp_dir().join(format!("grids-photoclean-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (all, want, end) = jpeg(&exif(true, 1), b"");
        std::fs::write(d.join("a.b.JPG"), &all).unwrap();
        std::fs::write(d.join("cut.jpg"), &all[..end - 1]).unwrap();
        std::fs::write(d.join("c.heic"), b"\0\0\0\x18ftypheic....").unwrap();
        let photos = ["a.b.JPG", "cut.jpg", "c.heic", "gone.png", "a.b.JPG"].map(|n| d.join(n).to_string_lossy().into_owned());
        let c = clean_all(&photos, true, &|| false, &mut |_| {});
        let stopped = clean_all(&photos, false, &|| true, &mut |_| {});
        let read = |n: &str| std::fs::read(d.join(n)).unwrap_or_default();
        let (one, two, original, files) = (read("a.b (정보 지움).JPG"), read("a.b (정보 지움) (2).JPG"), read("a.b.JPG"), std::fs::read_dir(&d).unwrap().count());
        _ = std::fs::remove_dir_all(&d);
        assert_eq!(c, CleanCount { made: 2, kind: 1, bad: 2, ..Default::default() });
        assert_eq!(stopped, CleanCount { stopped: true, ..Default::default() });
        assert!(one == want && two == want && original == all && files == 5);
        assert_eq!(cleaned_name(false, "IMG_1234.jpg", 2), "IMG_1234 (no info) (2).jpg");
    }

    #[test]
    fn clean_texts() {
        assert!(is_shell_pick(ID_PHOTO_CLEAN) && !is_photo_pick(ID_PHOTO_CLEAN) && open_in_pick(ID_PHOTO_CLEAN) == OpenPick::Shell);
        assert_eq!([M_PHOTO_CLEAN.0, M_PHOTO_CLEAN.1].map(mnemonic), [Some('G'); 2]);
        assert_eq!(clean_text(true, &CleanCount { made: 1, ..Default::default() }), ("위치·촬영 정보를 지운 사본 1장을 만들었습니다".into(), false));
        assert_eq!(clean_text(false, &CleanCount { made: 1, ..Default::default() }), ("Made 1 copy without GPS and camera data".into(), false));
        assert_eq!(clean_text(true, &CleanCount { online: 1, stopped: true, ..Default::default() }), ("멈춤 · 위치·촬영 정보를 지운 사본을 만들지 않았습니다 · 온라인 전용이라 건너뜀 1".into(), true));
        // as the READMEs quote it
        let c = CleanCount { made: 12, kind: 2, bad: 1, ..Default::default() };
        for (doc, ko) in [(include_str!("../README.md"), false), (include_str!("../README.ko.md"), true)] {
            let (text, warn) = clean_text(ko, &c);
            assert!(warn && doc.contains(&format!("`{text}`")), "{text}");
        }
    }
}
