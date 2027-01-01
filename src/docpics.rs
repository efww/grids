use crate::*;
use std::io::{Read, Seek};
use std::os::windows::fs::MetadataExt;
use windows::Win32::System::Com::StructuredStorage::IStorage;

// ---------- ⇄ menu, photos: the pictures inside the selected documents ----------
// A report's or a slide show's photos as files, without opening it and saving them one by one or taking screenshots.
// Word, PowerPoint, Excel, OpenDocument and HWPX files are ZIPs with the pictures in a folder of their own, an HWP keeps
// them in its BinData storage. The bytes are written as they are, into a new folder next to each document, in the order
// they are stored; the documents are only read. No name from inside a document is ever used for a path. Like Automator's
// Extract PDF Images, or opening a .docx in 7-Zip.

pub(crate) const ID_DOC_PICS: usize = 1207; // ⇄ menu (1206 is ID_LONGPATH)
const PIC_MAX: u64 = 64 << 20; // one picture: packed and unpacked are in memory together
const DOC_PICS: usize = 5000; // from one document
const DOC_TOTAL: u64 = 2 << 30;
pub(crate) const OLE_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const DOING: (&str, &str) = ("Taking pictures out of documents", "문서에서 사진 꺼내는 중");

// Where a document of this type keeps its pictures; None: not one this reads.
fn pic_dirs(path: &str) -> Option<&'static [&'static str]> {
    Some(match ext_of(path).as_str() {
        "docx" | "docm" | "dotx" => &["word/media/"],
        "pptx" | "pptm" | "ppsx" | "potx" => &["ppt/media/"],
        "xlsx" | "xlsm" | "xltx" => &["xl/media/"],
        "odt" | "odp" | "ods" => &["Pictures/", "media/"], // the second when saved by Microsoft Office
        "hwpx" | "hwp" => &["BinData/"],
        _ => return None,
    })
}

// Live for files only, all in one file system folder, at least one of them such a document.
pub(crate) fn docpics_ok(picked: &std::result::Result<Vec<String>, Pick>, no_dirs: bool, here: &str) -> bool {
    org_ok(picked, no_dirs, here) && picked.as_ref().is_ok_and(|p| p.iter().any(|f| pic_dirs(f).is_some()))
}

// A picture's extension by its first bytes: the name it has in a document can be wrong.
fn pic_ext(b: &[u8]) -> Option<&'static str> {
    // "BM" alone is too little: the size of the header after it must be one there is
    let bmp = || b.starts_with(b"BM") && b.get(14..18).is_some_and(|n| matches!(n, [12 | 40 | 52 | 56 | 64 | 108 | 124, 0, 0, 0]));
    match b {
        [0xFF, 0xD8, 0xFF, ..] => Some("jpg"),
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n', ..] => Some("png"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("gif"),
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => Some("tif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        _ => bmp().then_some("bmp"),
    }
}

// EMF, WMF (with its placeable header or not) or SVG: counted, not saved.
fn is_vector(b: &[u8]) -> bool {
    matches!(b, [0xD7, 0xCD, 0xC6, 0x9A, ..] | [1, 0, 9, 0, ..])
        || b.starts_with(&[1, 0, 0, 0]) && b.get(40..44) == Some(b" EMF")
        || find_ci(&String::from_utf8_lossy(&b[..b.len().min(1024)]), "<svg").is_some()
}

// Only where the bytes can't tell: what is too big or damaged counts as a picture missed, a film or a sound doesn't.
fn named_pic(name: &str) -> bool {
    still_pic(name) || ext_of(name) == "gif"
}

// Why a whole document gave nothing.
#[derive(Debug, PartialEq)]
enum Shut {
    Locked, // a password, or a distribution-only HWP
    Broken,
}

/// `each` gets the files embedded in a document, in the order of their numbers, until it says false; None is a picture
/// that couldn't be read whole. An HWP needs COM on this thread.
unsafe fn embedded(path: &str, each: &mut dyn FnMut(Option<Vec<u8>>) -> bool) -> std::result::Result<(), Shut> {
    if ext_of(path) == "hwp" {
        return hwp_files(path, each);
    }
    let dirs = pic_dirs(path).ok_or(Shut::Broken)?;
    let mut f = std::fs::File::open(path).map_err(|_| Shut::Broken)?;
    let Some(es) = zip_entries(&mut f) else {
        // Office wraps a file with a password in an OLE one
        let mut head = [0u8; 8];
        let ole = f.rewind().and_then(|_| f.read_exact(&mut head)).is_ok() && head == OLE_MAGIC;
        return Err(if ole { Shut::Locked } else { Shut::Broken });
    };
    // OpenDocument and HWPX stay ZIPs with a password and say so here
    let manifest = zip_find(&es, "META-INF/manifest.xml").and_then(|e| zip_read(&mut f, e, 4 << 20)).unwrap_or_default();
    if find_ci(&String::from_utf8_lossy(&manifest), "encryption-data").is_some() {
        return Err(Shut::Locked);
    }
    // right in those folders only
    let mut files: Vec<(HSTRING, &ZipEntry)> = es
        .iter()
        .filter_map(|e| {
            let dir = dirs.iter().find(|dir| e.name.get(..dir.len()).is_some_and(|d| d.eq_ignore_ascii_case(dir)))?;
            Some((&e.name[dir.len()..], e))
        })
        .filter(|(name, _)| !name.is_empty() && !name.contains('/'))
        .map(|(name, e)| (HSTRING::from(name), e))
        .collect();
    files.sort_by(|a, b| StrCmpLogicalW(&a.0, &b.0).cmp(&0)); // image2 before image10
    for (_, e) in files {
        // sizes first: zip_read cuts a stored entry at its limit and reads a packed one whole
        let data = if e.size.max(e.csize) > PIC_MAX { None } else { zip_read(&mut f, e, e.size as usize + 1) };
        let whole = data.as_ref().is_some_and(|b| b.len() as u64 == e.size);
        if !whole && !named_pic(&e.name) && data.as_deref().is_none_or(|b| pic_ext(b).is_none()) {
            continue;
        }
        if !each(data.filter(|_| whole)) {
            break;
        }
    }
    Ok(())
}

// A stream's bytes; None: it can't be read, or is longer than `max`.
pub(crate) unsafe fn stream_bytes(stg: &IStorage, name: &str, max: u64) -> Option<Vec<u8>> { stream_read(stg, name, max).ok() }

/// stream_bytes with why not: STG_E_FILENOTFOUND when there is no such stream.
pub(crate) unsafe fn stream_read(stg: &IStorage, name: &str, max: u64) -> Result<Vec<u8>> {
    let st = stg.OpenStream(&HSTRING::from(name), None, STGM_READ | STGM_SHARE_EXCLUSIVE, 0)?;
    let (mut out, mut buf) = (Vec::new(), vec![0u8; 64 * 1024]);
    loop {
        let mut n = 0u32;
        st.Read(buf.as_mut_ptr() as _, buf.len() as u32, Some(&mut n)).ok()?;
        if n == 0 {
            return Ok(out);
        }
        out.extend_from_slice(&buf[..n as usize]);
        if out.len() as u64 > max {
            return Err(E_FAIL.into());
        }
    }
}

/// The names of the streams, or storages, right in `stg`, in order. None: it can't be listed.
pub(crate) unsafe fn stored_names(stg: &IStorage, kind: STGTY) -> Option<Vec<String>> {
    let list = stg.EnumElements(None, None, None).ok()?;
    let mut names = Vec::new();
    loop {
        let (mut st, mut n) = ([STATSTG::default()], 0u32);
        if list.Next(&mut st, Some(&mut n)).is_err() || n == 0 {
            break;
        }
        let name = st[0].pwcsName.to_string();
        CoTaskMemFree(Some(st[0].pwcsName.0 as _));
        if let (Ok(name), true) = (name, st[0].r#type == kind.0 as u32) {
            names.push(name);
        }
    }
    names.sort_by_key(|n| n.to_ascii_uppercase()); // BIN0009, BIN000A: numbers of one width, in hex
    Some(names)
}

// An HWP's embedded file as it was put in: most are deflated, some aren't, and only the bytes say which.
// None: a picture that can't be unpacked whole.
fn unpacked(name: &str, data: Vec<u8>) -> Option<Vec<u8>> {
    if pic_ext(&data).is_some() || is_vector(&data) {
        return Some(data);
    }
    match miniz_oxide::inflate::decompress_to_vec_with_limit(&data, PIC_MAX as usize) {
        Ok(v) => Some(v),
        Err(e) if named_pic(name) || pic_ext(&e.output).is_some() => None,
        Err(_) => Some(data), // an object kept as it is
    }
}

unsafe fn hwp_files(path: &str, each: &mut dyn FnMut(Option<Vec<u8>>) -> bool) -> std::result::Result<(), Shut> {
    let stg = hwp_open(path).ok_or(Shut::Broken)?;
    let head = stream_bytes(&stg, "FileHeader", 4096).filter(|b| b.len() >= 40).ok_or(Shut::Broken)?;
    if head[36] & 6 != 0 {
        return Err(Shut::Locked); // as hwp_read's flags
    }
    let bin = match stg.OpenStorage(w!("BinData"), None, STGM_READ | STGM_SHARE_EXCLUSIVE, std::ptr::null(), 0) {
        Ok(b) => b,
        Err(e) if e.code() == STG_E_FILENOTFOUND => return Ok(()), // nothing embedded
        Err(_) => return Err(Shut::Broken),
    };
    for name in stored_names(&bin, STGTY_STREAM).ok_or(Shut::Broken)? {
        let data = stream_bytes(&bin, &name, PIC_MAX).and_then(|b| unpacked(&name, b));
        if data.is_none() && !named_pic(&name) {
            continue;
        }
        if !each(data) {
            break;
        }
    }
    Ok(())
}

// "Report pictures", " (2)" from the second try on: always a new folder, never one that is there.
pub(crate) fn new_dir(parent: &Path, base: &str) -> std::io::Result<PathBuf> {
    for k in 1..=999 {
        let d = parent.join(group_name(base, k));
        match std::fs::create_dir(&d) {
            Ok(()) => return Ok(d),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

#[derive(Debug, Default, PartialEq)]
struct DocPics {
    pics: usize,
    dirs: usize,   // new folders, one for each document that gave a picture
    first: String, // the first of them
    none: usize,   // documents without a picture
    vector: usize,
    bad: usize,  // pictures that couldn't be read whole, or over PIC_MAX
    over: usize, // documents cut at DOC_PICS or DOC_TOTAL
    locked: usize,
    online: usize, // online-only cloud files: never downloaded for this
    broken: usize,
    unsaved: usize, // documents whose folder or a picture couldn't be written
    stopped: bool,
}

/// Each document's pictures into a new folder next to it; `tell`: the document being read.
unsafe fn take_out(docs: &[String], ko: bool, stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(usize)) -> DocPics {
    let mut c = DocPics::default();
    for (k, path) in docs.iter().enumerate() {
        if c.stopped || stop() {
            c.stopped = true;
            break;
        }
        tell(k);
        if std::fs::metadata(path).is_ok_and(|m| held_cloud_only(m.file_attributes())) {
            c.online += 1;
            continue;
        }
        let parent = Path::new(path).parent().unwrap_or(Path::new(""));
        let base = group_base(&[base_name(path)], if ko { "문서" } else { "Document" });
        let base = if ko { format!("{base} 사진") } else { format!("{base} pictures") };
        let (mut dir, mut n, mut total, mut missed): (Option<PathBuf>, usize, u64, bool) = (None, 0, 0, false);
        let res = embedded(path, &mut |file| {
            if stop() {
                c.stopped = true;
                return false;
            }
            let Some(b) = file else {
                (c.bad, missed) = (c.bad + 1, true);
                return true;
            };
            let Some(ext) = pic_ext(&b) else {
                c.vector += usize::from(is_vector(&b));
                return true;
            };
            if n >= DOC_PICS || total + b.len() as u64 > DOC_TOTAL {
                c.over += 1;
                return false;
            }
            if dir.is_none() {
                dir = new_dir(parent, &base).ok(); // only now: a document without a picture gets no folder
            }
            let name = format!("{} {:03}", if ko { "사진" } else { "Picture" }, n + 1);
            if !dir.as_ref().is_some_and(|d| save_unique(d, |k| format!("{}.{ext}", group_name(&name, k)), &b).is_ok()) {
                (c.unsaved, missed) = (c.unsaved + 1, true);
                return false;
            }
            (n, total) = (n + 1, total + b.len() as u64);
            true
        });
        match (res, dir) {
            (Err(Shut::Locked), _) => c.locked += 1,
            (Err(Shut::Broken), _) => c.broken += 1,
            (_, Some(d)) if n > 0 => {
                (c.pics, c.dirs) = (c.pics + n, c.dirs + 1);
                if c.first.is_empty() {
                    c.first = d.file_name().unwrap_or_default().to_string_lossy().into_owned();
                }
            }
            (_, Some(d)) => _ = std::fs::remove_dir(d), // the folder just made, still empty: its first picture couldn't be saved
            _ => c.none += usize::from(!missed && !c.stopped),
        }
    }
    c
}

// The status line's words when it is over; (text, warn).
fn done_words(ko: bool, c: &DocPics) -> (String, bool) {
    let (n, d, first) = (c.pics, c.dirs, mid_cut(&c.first, 40));
    let mut s = String::from(if !c.stopped { "" } else if ko { "멈춤 · " } else { "Stopped · " });
    s += &match (ko, n) {
        (true, 0) => "문서에서 꺼낸 사진이 없습니다".to_string(),
        (true, _) => format!("문서 {d}개에서 사진 {n}장을 꺼냄 → {first}"),
        (false, 0) => "No pictures taken out".to_string(),
        (false, _) => {
            let (ps, ds) = (if n == 1 { "picture" } else { "pictures" }, if d == 1 { "document" } else { "documents" });
            format!("Took {n} {ps} out of {d} {ds} → {first}")
        }
    };
    if d > 1 {
        s += &if ko { format!(" 외 {}개 폴더", d - 1) } else { format!(" and {} more", d - 1) };
    }
    // the reasons for a warning first
    let parts = [
        (c.locked, "document", "with a password", "암호·배포용 문서"),
        (c.online, "document", "online-only, not downloaded", "온라인 전용이라 건너뜀"),
        (c.broken, "document", "damaged or unreadable", "손상되어 못 연 문서"),
        (c.bad, "picture", "couldn't be read", "못 읽은 사진"),
        (c.over, "document", "with too many pictures, not all taken", "사진이 너무 많아 일부만 꺼낸 문서"),
        (c.unsaved, "document", "whose pictures couldn't all be saved", "저장하지 못한 문서"),
        (c.none, "document", "without pictures", "사진 없는 문서"),
        (c.vector, "vector drawing", "left out", "제외한 벡터 그림"),
    ];
    for (n, what, en, k) in parts.iter().filter(|p| p.0 > 0) {
        s += &if ko { format!(" · {k} {n}") } else { format!(" · {n} {what}{} {en}", if *n == 1 { "" } else { "s" }) };
    }
    (s, c.stopped || parts[..6].iter().any(|p| p.0 > 0))
}

fn progress(ko: bool, k: usize, n: usize) -> String {
    format!("{} {k}/{n}…", if ko { DOING.1 } else { DOING.0 })
}

// Picked from the ⇄ menu: the selection it counted, checked again; read and saved on a worker thread.
pub(crate) unsafe fn pics_from_docs(src: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let here = app(|a| a.s.paths[src].clone());
    if !docpics_ok(&picked, true, &here) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let docs = by_name(picked.unwrap_or_default().into_iter().filter(|p| pic_dirs(p).is_some()).collect());
    let (main, ko, n) = (app(|a| a.main.0 as isize), KO.load(Ordering::Relaxed), docs.len());
    photo_job(n, progress(ko, 0, n), move || {
        let (start, mut shown) = (Instant::now(), Instant::now());
        let c = take_out(&docs, ko, &|| PHOTOS_STOP.load(Ordering::Relaxed), &mut |k| photo_step(k, &mut shown, || progress(ko, k, n)));
        let (text, warn) = done_words(ko, &c);
        if let (Some(dir), false) = (common_parent(&docs), c.first.is_empty()) {
            *PACK_PICK.lock().unwrap_or_else(|e| e.into_inner()) = Some((src, dir, c.first));
        }
        // a count still waiting for the status line would cover the result
        SAVED.lock().unwrap_or_else(|e| e.into_inner()).take_if(|t| t.starts_with(DOING.0) || t.starts_with(DOING.1));
        // said as a ZIP's is (paste.rs copy_done_msg), the first folder selected once the pane lists it
        *UNPACK_DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some((text, start.elapsed(), warn));
        _ = PostMessageW(Some(HWND(main as _)), WM_COPY_DONE, WPARAM(0), LPARAM(0));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::zip_bytes;

    const JPG: &[u8] = b"\xFF\xD8\xFF\xE0 a photo";
    const PNG: &[u8] = b"\x89PNG\r\n\x1A\n a drawing";

    fn emf() -> Vec<u8> {
        let mut b = vec![0u8; 88];
        b[0] = 1;
        b[40..44].copy_from_slice(b" EMF");
        b
    }

    // An empty folder of its own for a test.
    fn fresh(what: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("grids-docpics-{what}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    // The names in a folder, sorted.
    fn names(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    fn run(docs: &[&Path], ko: bool) -> DocPics {
        let docs: Vec<String> = docs.iter().map(|d| d.to_str().unwrap().to_string()).collect();
        unsafe { take_out(&docs, ko, &|| false, &mut |_| {}) }
    }

    #[test]
    fn picture_kinds_by_bytes() {
        let bmp = [&b"BM\0\0\0\0\0\0\0\0\x36\0\0\0"[..], &[40, 0, 0, 0], &[0; 40]].concat();
        for (b, ext) in [
            (JPG, Some("jpg")), (PNG, Some("png")), (b"GIF89a...", Some("gif")), (b"II*\0....", Some("tif")), (b"MM\0*....", Some("tif")),
            (b"RIFF\x10\0\0\0WEBPVP8 ", Some("webp")), (&bmp, Some("bmp")),
            (b"RIFF\x10\0\0\0WAVEfmt ", None), (b"BM, a text that starts so", None), (b"", None), (b"\xFF\xD8", None), (&emf(), None),
        ] {
            assert_eq!(pic_ext(b), ext, "{b:?}");
        }
        for b in [&emf()[..], b"\xD7\xCD\xC6\x9A\0\0", b"\x01\0\x09\0\0\x03", b"<?xml version=\"1.0\"?>\n<svg xmlns=\"\">"] {
            assert!(is_vector(b), "{b:?}");
        }
        assert!(!is_vector(JPG) && !is_vector(b"") && !is_vector(&OLE_MAGIC));
        // an HWP's: deflated or not, by the bytes
        let packed = miniz_oxide::deflate::compress_to_vec(&[JPG, &[7; 5000]].concat(), 6);
        assert_eq!(unpacked("BIN0001.jpg", packed.clone()).map(|b| b.len()), Some(JPG.len() + 5000));
        assert_eq!(unpacked("BIN0001.jpg", PNG.to_vec()).as_deref(), Some(PNG));
        assert_eq!(unpacked("BIN0001.jpg", packed[..packed.len() - 4].to_vec()), None); // cut short
        assert_eq!(unpacked("BIN0002.OLE", OLE_MAGIC.to_vec()).as_deref(), Some(&OLE_MAGIC[..])); // no picture, no warning
        for (name, ok) in [("a.DOCX", true), ("a.potx", true), ("a.ods", true), ("a.hwp", true), ("a.doc", false), ("a.pdf", false), ("a.zip", false)] {
            assert_eq!(docpics_ok(&Ok(vec![r"C:\p\x.txt".into(), format!(r"C:\p\{name}")]), true, r"C:\p"), ok, "{name}");
        }
        assert!(!docpics_ok(&Ok(vec![r"C:\p\a.docx".into()]), false, r"C:\p") && !docpics_ok(&Err(Pick::Empty), true, r"C:\p"));
        assert!(is_shell_pick(ID_DOC_PICS) && open_in_pick(ID_DOC_PICS) == OpenPick::Shell);
    }

    #[test]
    fn pictures_out_of_zip_documents() {
        let d = fresh("zip");
        let put = |name: &str, files: &[(&str, &[u8])]| {
            let files: Vec<(&[u8], &[u8], bool, u16)> = files.iter().enumerate().map(|(k, (n, b))| (n.as_bytes(), *b, k % 2 == 0, 0x800)).collect();
            std::fs::write(d.join(name), zip_bytes(&files)).unwrap();
            d.join(name)
        };
        let ten = [JPG, b"ten"].concat();
        let report = put("보고서.docx", &[
            ("docProps/thumbnail.jpeg", JPG),
            ("word/media/image10.jpeg", &ten),
            ("word/media/image2.jpeg", PNG), // a wrong extension
            ("word/media/", b""),
            ("word/media/sub/x.png", PNG),
            ("word/media/../../../evil.png", PNG),
            ("word/media/image3.emf", &emf()),
            ("word/media/media1.mp3", b"ID3"),
            ("word/document.xml", b"<w:document/>"),
        ]);
        let before = std::fs::read(&report).unwrap();
        // a folder of that name is there already: never written into
        std::fs::create_dir(d.join("보고서 사진")).unwrap();
        let c = run(&[&report], true);
        assert_eq!(c, DocPics { pics: 2, dirs: 1, first: "보고서 사진 (2)".into(), vector: 1, ..Default::default() });
        assert_eq!(names(&d), ["보고서 사진", "보고서 사진 (2)", "보고서.docx"]);
        assert!(names(&d.join("보고서 사진")).is_empty());
        let out = d.join("보고서 사진 (2)");
        assert_eq!(names(&out), ["사진 001.png", "사진 002.jpg"]);
        assert_eq!((std::fs::read(out.join("사진 001.png")).unwrap(), std::fs::read(out.join("사진 002.jpg")).unwrap()), (PNG.to_vec(), ten));
        assert_eq!(std::fs::read(&report).unwrap(), before);
        assert!(!d.parent().unwrap().join("evil.png").exists());

        // the other kinds; one without a picture gets no folder
        let deck = put("deck.pptx", &[("ppt/media/image1.png", PNG), ("ppt/slides/slide1.xml", b"<p:sld/>")]);
        let hwpx = put("form.hwpx", &[("Preview/PrvImage.png", PNG), ("BinData/image1.jpg", JPG)]);
        let odt = put("letter.odt", &[("Thumbnails/thumbnail.png", PNG), ("content.xml", b"<office/>")]);
        let c = run(&[&deck, &hwpx, &odt], false);
        assert_eq!(c, DocPics { pics: 2, dirs: 2, first: "deck pictures".into(), none: 1, ..Default::default() });
        assert_eq!((names(&d.join("deck pictures")), names(&d.join("form pictures"))), (vec!["Picture 001.png".to_string()], vec!["Picture 001.jpg".to_string()]));
        // an OpenDocument file saved by Microsoft Office
        let ms = put("ms.odp", &[("media/image1.png", PNG), ("content.xml", b"<office/>")]);
        assert_eq!(run(&[&ms], false), DocPics { pics: 1, dirs: 1, first: "ms pictures".into(), ..Default::default() });

        // a picture shorter than the ZIP says: not saved, and no folder for it alone
        let cut = put("cut.xlsx", &[("xl/media/image1.png", PNG)]);
        let mut z = std::fs::read(&cut).unwrap();
        let cd = z.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        z[cd + 24] += 1;
        std::fs::write(&cut, z).unwrap();
        // passwords (an OLE file, an OpenDocument manifest), no document at all, gone
        let (locked, junk, gone) = (d.join("locked.xlsx"), d.join("junk.docx"), d.join("gone.docx"));
        std::fs::write(&locked, [&OLE_MAGIC[..], &[0; 600]].concat()).unwrap();
        std::fs::write(&junk, b"not a document").unwrap();
        let sealed = put("sealed.odt", &[("Pictures/1.png", b"xxxx"), ("META-INF/manifest.xml", b"<manifest:encryption-data/>")]);
        let there = names(&d);
        assert_eq!(run(&[&cut, &locked, &junk, &gone, &sealed], true), DocPics { bad: 1, locked: 2, broken: 2, ..Default::default() });
        // stopped before the first
        let c = unsafe { take_out(&[deck.to_str().unwrap().to_string()], true, &|| true, &mut |_| {}) };
        assert_eq!(c, DocPics { stopped: true, ..Default::default() });
        assert_eq!(names(&d), there);
        _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn pictures_out_of_hwp() {
        use windows::Win32::System::Com::StructuredStorage::{StgCreateStorageEx, STGFMT_STORAGE};
        let d = fresh("hwp");
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let hwp = |name: &str, flags: u32, bins: &[(&str, &[u8])]| unsafe {
            let path = d.join(name);
            let mode = STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE;
            let put = |s: &IStorage, name: &str, b: &[u8]| {
                let st = s.CreateStream(&HSTRING::from(name), mode, 0, 0).unwrap();
                st.Write(b.as_ptr() as _, b.len() as u32, None).ok().unwrap();
            };
            let mut p: *mut std::ffi::c_void = std::ptr::null_mut();
            StgCreateStorageEx(&HSTRING::from(path.as_path()), mode, STGFMT_STORAGE, 0, None, None, &IStorage::IID, &mut p).unwrap();
            let stg = IStorage::from_raw(p);
            let mut head = [0u8; 256];
            head[36..40].copy_from_slice(&flags.to_le_bytes());
            put(&stg, "FileHeader", &head);
            if !bins.is_empty() {
                let bin = stg.CreateStorage(w!("BinData"), mode, 0, 0).unwrap();
                bins.iter().for_each(|(n, b)| put(&bin, n, b));
            }
            path
        };
        let packed = |b: &[u8]| miniz_oxide::deflate::compress_to_vec(b, 6);
        let (jpg, vector) = (packed(JPG), packed(&emf()));
        // stored in no order; A comes after 9
        let a = hwp("공문.hwp", 1, &[("BIN000A.jpg", &jpg), ("BIN0009.png", PNG), ("BIN0001.emf", &vector), ("BIN0002.OLE", &OLE_MAGIC), ("BIN0003.jpg", b"\xFF\xFF")]);
        let (none, locked, sent) = (hwp("none.hwp", 1, &[]), hwp("locked.hwp", 3, &[("BIN0001.jpg", &jpg)]), hwp("sent.hwp", 5, &[]));
        let junk = d.join("junk.hwp");
        std::fs::write(&junk, b"not a document").unwrap();
        let c = run(&[&a, &none, &locked, &sent, &junk], true);
        assert_eq!(c, DocPics { pics: 2, dirs: 1, first: "공문 사진".into(), none: 1, vector: 1, bad: 1, locked: 2, broken: 1, ..Default::default() });
        let out = d.join("공문 사진");
        assert_eq!(names(&out), ["사진 001.png", "사진 002.jpg"]);
        assert_eq!((std::fs::read(out.join("사진 001.png")).unwrap(), std::fs::read(out.join("사진 002.jpg")).unwrap()), (PNG.to_vec(), JPG.to_vec()));
        if com {
            unsafe { CoUninitialize() }
        }
        _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn doc_picture_words() {
        let c = || DocPics { pics: 42, dirs: 3, first: "보고서 사진".into(), none: 1, vector: 4, ..Default::default() };
        let (en, ko) = (done_words(false, &c()), done_words(true, &c()));
        assert_eq!(ko, ("문서 3개에서 사진 42장을 꺼냄 → 보고서 사진 외 2개 폴더 · 사진 없는 문서 1 · 제외한 벡터 그림 4".into(), false));
        assert_eq!(en, ("Took 42 pictures out of 3 documents → 보고서 사진 and 2 more · 1 document without pictures · 4 vector drawings left out".into(), false));
        let one = DocPics { pics: 1, dirs: 1, first: "a pictures".into(), stopped: true, ..Default::default() };
        assert_eq!(done_words(false, &one), ("Stopped · Took 1 picture out of 1 document → a pictures".into(), true));
        let none = DocPics { locked: 1, broken: 2, ..Default::default() };
        assert_eq!(done_words(true, &none), ("문서에서 꺼낸 사진이 없습니다 · 암호·배포용 문서 1 · 손상되어 못 연 문서 2".into(), true));
        let some = DocPics { locked: 2, bad: 1, ..Default::default() };
        assert_eq!(done_words(false, &some), ("No pictures taken out · 2 documents with a password · 1 picture couldn't be read".into(), true));
        assert_eq!(done_words(true, &DocPics { none: 1, ..Default::default() }), ("문서에서 꺼낸 사진이 없습니다 · 사진 없는 문서 1".into(), false));
    }
}
