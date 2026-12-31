use crate::*;
use std::io::{BufWriter, Write};
use std::os::windows::fs::MetadataExt;
use windows::Win32::Graphics::Imaging::*;

// ---------- ⇄ menu: the selected photos into one PDF ----------
// Receipts, an ID card, a contract taken with a phone: "send it as one PDF". The photos in name order ('2' before
// '10'), one to an A4 page (on its side for a wide one), upright, at most 2560 px, as JPEG on white; every page of a
// TIFF. The PDF goes next to them under the start of the name they share; no file is replaced, the originals are only
// read. A photo left out is told as a warning: a page may be missing. Like macOS Finder's Create PDF quick action.

pub(crate) const ID_PHOTO_PDF: usize = 1203; // ⇄ menu (1202 is ID_OLDVER)
const PDF_EDGE: u32 = 2560;
const PAPER: (f64, f64) = (595.0, 842.0); // A4 in points
const MARGIN: f64 = 18.0;
const LAST_PLACE: u64 = 9_999_999_999; // the table at a PDF's end has ten digits for each place in the file
const PDF_DOING: (&str, &str) = ("Combining into a PDF", "PDF로 묶는 중");

// The page for a w × h picture and the picture's place on it: [page width, height, x, y, width, height], in points.
pub(crate) fn page_fit(w: u32, h: u32) -> [f64; 6] {
    let (pw, ph) = if w > h { (PAPER.1, PAPER.0) } else { PAPER };
    let (w, h) = (w as f64, h as f64);
    let k = ((pw - 2.0 * MARGIN) / w).min((ph - 2.0 * MARGIN) / h);
    [pw, ph, (pw - w * k) / 2.0, (ph - h * k) / 2.0, w * k, h * k]
}

// One page's picture.
struct Shot {
    jpeg: Vec<u8>, // 24-bit RGB
    w: u32,
    h: u32,
    icc: Option<Vec<u8>>, // an RGB colour profile
}

// Writes a PDF as it goes: nothing of a page is kept but where its objects start.
struct PdfOut<W: Write> {
    w: W,
    at: u64,
    places: Vec<u64>, // of object 1, 2 …; 1 (Catalog) and 2 (Pages) are written last
    pages: Vec<usize>,
    icc: Option<(Vec<u8>, usize)>, // the last profile and its object: a phone's photos all have the same one
}

impl<W: Write> PdfOut<W> {
    fn new(w: W) -> std::io::Result<Self> {
        let mut out = PdfOut { w, at: 0, places: vec![0; 2], pages: Vec::new(), icc: None };
        out.put(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n")?;
        Ok(out)
    }

    fn put(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.at += bytes.len() as u64;
        self.w.write_all(bytes)
    }

    fn object(&mut self, n: usize, dict: &str, stream: Option<&[u8]>) -> std::io::Result<()> {
        if self.at > LAST_PLACE {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        self.places[n - 1] = self.at;
        let Some(data) = stream else { return self.put(format!("{n} 0 obj\n<< {dict} >>\nendobj\n").as_bytes()) };
        self.put(format!("{n} 0 obj\n<< {dict} /Length {} >>\nstream\n", data.len()).as_bytes())?;
        self.put(data)?;
        self.put(b"\nendstream\nendobj\n")
    }

    fn add(&mut self, dict: &str, stream: Option<&[u8]>) -> std::io::Result<usize> {
        self.places.push(0);
        let n = self.places.len();
        self.object(n, dict, stream)?;
        Ok(n)
    }

    fn page(&mut self, s: &Shot) -> std::io::Result<()> {
        let space = match (&s.icc, &self.icc) {
            (None, _) => "/DeviceRGB".to_string(),
            (Some(new), Some((last, n))) if new == last => format!("[/ICCBased {n} 0 R]"),
            (Some(new), _) => {
                let n = self.add("/N 3 /Alternate /DeviceRGB", Some(new))?;
                self.icc = Some((new.clone(), n));
                format!("[/ICCBased {n} 0 R]")
            }
        };
        let (w, h) = (s.w, s.h);
        let image = self.add(&format!("/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace {space} /BitsPerComponent 8 /Filter /DCTDecode"), Some(&s.jpeg))?;
        let [pw, ph, x, y, iw, ih] = page_fit(w, h);
        let draw = self.add("", Some(format!("q {iw:.2} 0 0 {ih:.2} {x:.2} {y:.2} cm /I Do Q").as_bytes()))?;
        let page = self.add(&format!("/Type /Page /Parent 2 0 R /MediaBox [0 0 {pw} {ph}] /Resources << /XObject << /I {image} 0 R >> >> /Contents {draw} 0 R"), None)?;
        self.pages.push(page);
        Ok(())
    }

    // The page tree, the table of places and the end. Returns the file's size.
    fn finish(mut self) -> std::io::Result<u64> {
        let kids: String = self.pages.iter().map(|p| format!("{p} 0 R ")).collect();
        self.object(2, &format!("/Type /Pages /Count {} /Kids [{}]", self.pages.len(), kids.trim_end()), None)?;
        self.object(1, "/Type /Catalog /Pages 2 0 R", None)?;
        let (table, n) = (self.at, self.places.len() + 1);
        // each entry is 20 bytes, the space before the line end included
        let places: String = self.places.iter().map(|p| format!("{p:010} 00000 n \n")).collect();
        self.put(format!("xref\n0 {n}\n0000000000 65535 f \n{places}trailer\n<< /Size {n} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n").as_bytes())?;
        self.w.flush()?;
        Ok(self.at)
    }
}

// The bytes of a colour profile, if it is one for RGB.
unsafe fn icc_rgb(c: &IWICColorContext) -> Option<Vec<u8>> {
    let mut n = 0u32;
    // how many: asked the documented way, with no buffer (the wrapper would pass a dangling one)
    _ = (Interface::vtable(c).GetProfileBytes)(Interface::as_raw(c), 0, std::ptr::null_mut(), &mut n);
    let mut b = vec![0u8; n as usize];
    c.GetProfileBytes(&mut b, &mut n).ok()?;
    (b.get(16..20) == Some(b"RGB ".as_slice())).then_some(b)
}

// Picture `i` of a file, ready for its page.
unsafe fn shot(wic: &IWICImagingFactory, dec: &IWICBitmapDecoder, i: u32, jpeg: bool) -> Result<Shot> {
    let frame = dec.GetFrame(i)?;
    let (mut w, mut h) = (0u32, 0u32);
    frame.GetSize(&mut w, &mut h)?;
    if w as u64 * h as u64 > PIXEL_MAX {
        return Err(E_OUTOFMEMORY.into());
    }
    let (orient, _) = orient_taken(&frame, jpeg);
    let (w, h, mut px) = upright_px(wic, &frame, fit_size(w, h, PDF_EDGE).unwrap_or((w, h)), orient)?;
    // onto white by hand: a JPEG has no see-through pixels, and WIC would just drop how clear they are (black)
    for p in px.chunks_exact_mut(4).filter(|p| p[3] != 255) {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        }
        p[3] = 255;
    }
    let jpeg = encode_pic(wic, (w, h), &px, false, false, None, &None)?;
    let icc = rgb_profiles(wic, &frame).iter().flatten().next().and_then(|c| icc_rgb(c));
    Ok(Shot { jpeg, w, h, icc })
}

// (the open file, how many pictures to take from it, whether it is a JPEG)
unsafe fn open_photo(wic: &IWICImagingFactory, path: &str) -> Result<(IWICBitmapDecoder, u32, bool)> {
    let dec = wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
    let kind = dec.GetContainerFormat()?;
    let n = if kind == GUID_ContainerFormatTiff { dec.GetFrameCount()? } else { 1 }; // a scan's or a fax's pages
    Ok((dec, n, kind == GUID_ContainerFormatJpeg))
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct PdfMade {
    pub(crate) name: String, // empty: not one picture could be read, no file made
    pub(crate) photos: usize,
    pub(crate) pages: usize,
    pub(crate) bytes: u64,
    pub(crate) bad: usize,     // couldn't be read, or not all of its pages
    pub(crate) online: usize,  // online-only cloud files: never downloaded for this
    pub(crate) missed: String, // the first of those two kinds
}

#[derive(Debug, PartialEq)]
pub(crate) enum PdfFail {
    Stop,
    Save, // read-only folder, disk full, path too long
}

/// `photos`, in that order, into a new "base.pdf" in `dir`; `tell`: the photo being read. After a failure no file is left.
pub(crate) unsafe fn combine_photos(photos: &[String], dir: &Path, base: &str, stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(usize)) -> std::result::Result<PdfMade, PdfFail> {
    let mut c = PdfMade::default();
    let res = write_pages(photos, dir, base, stop, tell, &mut c);
    if res.is_err() && !c.name.is_empty() {
        _ = std::fs::remove_file(dir.join(&c.name)); // only the file just created
    }
    res.map(|_| c)
}

unsafe fn write_pages(photos: &[String], dir: &Path, base: &str, stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(usize), c: &mut PdfMade) -> std::result::Result<(), PdfFail> {
    let unsaved = |_: std::io::Error| PdfFail::Save;
    let wic = CoCreateInstance::<_, IWICImagingFactory>(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER);
    let mut out = None; // made with the first picture that can be read
    for (k, p) in photos.iter().enumerate() {
        if stop() {
            return Err(PdfFail::Stop);
        }
        tell(k);
        let m = std::fs::metadata(p).ok().filter(|m| m.is_file());
        let online = m.as_ref().is_some_and(|m| held_cloud_only(m.file_attributes()));
        let file = wic.as_ref().ok().filter(|_| m.is_some() && !online).and_then(|wic| Some((wic, open_photo(wic, p).ok()?)));
        let (before, mut whole) = (c.pages, false);
        if let Some((wic, (dec, n, jpeg))) = file {
            whole = n > 0;
            for i in 0..n {
                if i > 0 && stop() {
                    return Err(PdfFail::Stop);
                }
                let Ok(s) = shot(wic, &dec, i, jpeg) else {
                    whole = false;
                    continue;
                };
                if out.is_none() {
                    c.name = save_unique(dir, |k| format!("{}.pdf", group_name(base, k)), b"").map_err(unsaved)?;
                    let f = std::fs::File::options().write(true).open(dir.join(&c.name)).map_err(unsaved)?;
                    out = Some(PdfOut::new(BufWriter::new(f)).map_err(unsaved)?);
                }
                if let Some(out) = &mut out {
                    out.page(&s).map_err(unsaved)?;
                    c.pages += 1;
                }
            }
        }
        c.photos += usize::from(c.pages > before);
        if !whole {
            *(if online { &mut c.online } else { &mut c.bad }) += 1;
            if c.missed.is_empty() {
                c.missed = base_name(p).to_string();
            }
        }
    }
    if let Some(out) = out {
        c.bytes = out.finish().map_err(unsaved)?;
    }
    Ok(())
}

// The status line's words when it is over; (text, warn).
fn pdf_text(ko: bool, res: &std::result::Result<PdfMade, PdfFail>) -> (String, bool) {
    let c = match (res, ko) {
        (Ok(c), _) => c,
        (Err(PdfFail::Stop), false) => return ("Stopped · no PDF was made".into(), true),
        (Err(PdfFail::Stop), true) => return ("멈춤 · PDF를 만들지 않았습니다".into(), true),
        (Err(PdfFail::Save), false) => return ("Couldn't save the PDF · the folder may be read-only or the disk full".into(), true),
        (Err(PdfFail::Save), true) => return ("PDF를 저장하지 못했습니다 · 읽기 전용 폴더이거나 디스크가 가득 찼을 수 있음".into(), true),
    };
    let (n, pages, name, size) = (c.photos, c.pages, mid_cut(&c.name, 40), human(c.bytes));
    let mut s = match (ko, n) {
        (false, 0) => "No PDF was made".to_string(),
        (true, 0) => "PDF를 만들지 않았습니다".to_string(),
        (false, _) => {
            let (ph, pg) = (if n == 1 { "photo" } else { "photos" }, if pages == 1 { "page" } else { "pages" });
            format!("Combined {n} {ph} into a PDF → {name} ({pages} {pg}, {size})")
        }
        (true, _) => format!("사진 {n}장을 PDF로 묶었습니다 → {name} ({pages}쪽, {size})"),
    };
    let left = c.bad + c.online;
    if left > 0 {
        let why = [(c.bad, "couldn't be read", "못 읽음"), (c.online, "online-only", "온라인 전용")];
        let why: Vec<String> = why.iter().filter(|w| w.0 > 0).map(|&(k, en, kr)| if ko { format!("{kr} {k}") } else { format!("{k} {en}") }).collect();
        s += if ko { " · 빠진 쪽 있음: " } else { " · pages missing: " };
        s += &format!("{} ({}", why.join(", "), mid_cut(&c.missed, 30));
        if left > 1 {
            s += &if ko { format!(" 외 {}장", left - 1) } else { format!(" and {} more", left - 1) };
        }
        s.push(')');
    }
    (s, left > 0)
}

// In Explorer's name order: the selection comes in none (pane_picked).
pub(crate) fn by_name(photos: Vec<String>) -> Vec<String> {
    let mut v: Vec<(HSTRING, String)> = photos.into_iter().map(|p| (HSTRING::from(base_name(&p)), p)).collect();
    v.sort_by(|a, b| unsafe { StrCmpLogicalW(&a.0, &b.0) }.cmp(&0));
    v.into_iter().map(|(_, p)| p).collect()
}

fn pdf_progress(ko: bool, k: usize, n: usize) -> String {
    format!("{} {k}/{n}…", if ko { PDF_DOING.1 } else { PDF_DOING.0 })
}

// Picked from the ⇄ menu: the selection it counted, checked again; the PDF is made on a worker thread.
pub(crate) unsafe fn photos_to_pdf(src: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let here = app(|a| a.s.paths[src].clone());
    if !photo_ok(&picked, true, &here) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let photos: Vec<String> = picked.unwrap_or_default().into_iter().filter(|p| shrink_ext(p)).collect();
    let names: Vec<&str> = photos.iter().map(|p| base_name(p)).collect();
    let base = group_base(&names, tr("Photos", "사진 묶음"));
    let (main, ko, n) = (app(|a| a.main.0 as isize), KO.load(Ordering::Relaxed), photos.len());
    photo_job(n, pdf_progress(ko, 0, n), move || {
        let (start, mut shown) = (Instant::now(), Instant::now());
        let stop = || PHOTOS_STOP.load(Ordering::Relaxed);
        let res = combine_photos(&by_name(photos), Path::new(&here), &base, &stop, &mut |k| photo_step(k, &mut shown, || pdf_progress(ko, k, n)));
        let (text, warn) = pdf_text(ko, &res);
        if let Some(c) = res.ok().filter(|c| !c.name.is_empty()) {
            *PACK_PICK.lock().unwrap_or_else(|e| e.into_inner()) = Some((src, here, c.name));
        }
        // a count still waiting for the status line would cover the result
        SAVED.lock().unwrap_or_else(|e| e.into_inner()).take_if(|t| t.starts_with(PDF_DOING.0) || t.starts_with(PDF_DOING.1));
        // said as a ZIP's is (paste.rs copy_done_msg), the PDF selected once the pane lists it
        *UNPACK_DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some((text, start.elapsed(), warn));
        _ = PostMessageW(Some(HWND(main as _)), WM_COPY_DONE, WPARAM(0), LPARAM(0));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_fits_inside_the_margins() {
        for (w, h) in [(3000, 4000), (4000, 3000), (1000, 1000), (2560, 1), (1, 2560), (16, 16), (595, 842)] {
            let [pw, ph, x, y, iw, ih] = page_fit(w, h);
            assert_eq!((pw, ph), if w > h { (842.0, 595.0) } else { (595.0, 842.0) }, "{w} × {h}");
            assert!(x >= MARGIN - 1e-6 && y >= MARGIN - 1e-6 && iw > 0.0 && ih > 0.0, "{w} × {h}");
            assert!((2.0 * x + iw - pw).abs() < 1e-6 && (2.0 * y + ih - ph).abs() < 1e-6, "{w} × {h}: centred");
            assert!((iw / ih - w as f64 / h as f64).abs() < 1e-6 * (w as f64 / h as f64), "{w} × {h}: in proportion");
            assert!((x - MARGIN).abs() < 1e-6 || (y - MARGIN).abs() < 1e-6, "{w} × {h}: as big as fits");
        }
    }

    // Every place in the table is where that object starts, every /Length its stream's; a profile is written once.
    #[test]
    fn pdf_places_and_lengths() {
        let find = |b: &[u8], what: &[u8]| b.windows(what.len()).position(|w| w == what);
        let mut b = Vec::new();
        let mut out = PdfOut::new(&mut b).unwrap();
        for (w, h, icc) in [(40, 30, Some(vec![7; 50])), (30, 40, Some(vec![7; 50])), (30, 30, None), (30, 30, Some(vec![8; 9]))] {
            out.page(&Shot { jpeg: vec![0xFF; w as usize * 10], w, h, icc }).unwrap();
        }
        assert_eq!(out.finish().unwrap(), b.len() as u64);
        let end = String::from_utf8_lossy(&b[find(&b, b"startxref\n").unwrap() + 10..]).into_owned();
        let table: usize = end.lines().next().unwrap().parse().unwrap();
        assert!(b[table..].starts_with(b"xref\n0 17\n0000000000 65535 f \n"), "2 + 4 × 3 + 2 profiles, and entry 0");
        let rows = table + 10;
        for (n, row) in b[rows..rows + 17 * 20].chunks_exact(20).enumerate().skip(1) {
            let row = std::str::from_utf8(row).unwrap();
            assert!(row.ends_with(" 00000 n \n"), "{row:?}");
            let at: usize = row[..10].parse().unwrap();
            assert!(b[at..].starts_with(format!("{n} 0 obj\n").as_bytes()), "object {n}");
            let dict = &b[at..at + find(&b[at..], b">>\n").unwrap() + 3];
            if let Some(l) = find(dict, b"/Length ") {
                let len: usize = String::from_utf8_lossy(&dict[l + 8..]).split(' ').next().unwrap().parse().unwrap();
                let data = at + dict.len() + b"stream\n".len();
                assert!(b[data + len..].starts_with(b"\nendstream\nendobj\n"), "object {n}: /Length");
            }
        }
        assert!(b[rows + 17 * 20..].starts_with(b"trailer\n<< /Size 17 /Root 1 0 R >>\n") && b.ends_with(b"%%EOF\n"));
        let all = String::from_utf8_lossy(&b);
        assert_eq!((all.matches("/N 3 ").count(), all.matches("/ICCBased 3 0 R").count(), all.matches("/ColorSpace /DeviceRGB").count()), (2, 2, 1));
        assert!(all.contains("/Count 4 ") && all.contains("/MediaBox [0 0 842 595]") && all.contains("/MediaBox [0 0 595 842]"));
    }

    #[test]
    fn photos_in_name_order() {
        let v = [r"C:\p\scan10.jpg", r"C:\p\Scan2.png", r"C:\p\scan1.jpg"].map(String::from).to_vec();
        assert_eq!(by_name(v), [r"C:\p\scan1.jpg", r"C:\p\Scan2.png", r"C:\p\scan10.jpg"]);
        assert!(is_shell_pick(ID_PHOTO_PDF) && !is_photo_pick(ID_PHOTO_PDF) && open_in_pick(ID_PHOTO_PDF) == OpenPick::Shell);
    }

    #[test]
    fn pdf_texts() {
        let c = PdfMade { name: "영수증.pdf".into(), photos: 12, pages: 12, bytes: 6_710_886, ..Default::default() };
        assert_eq!(pdf_text(true, &Ok(c)), ("사진 12장을 PDF로 묶었습니다 → 영수증.pdf (12쪽, 6.4 MB)".into(), false));
        let c = PdfMade { name: "a.pdf".into(), photos: 1, pages: 1, bytes: 10, ..Default::default() };
        assert_eq!(pdf_text(false, &Ok(c)), ("Combined 1 photo into a PDF → a.pdf (1 page, 10 B)".into(), false));
        // a page may be missing: a warning naming the first, as both READMEs quote it
        let c = || PdfMade { name: "a.pdf".into(), photos: 10, pages: 11, bytes: 10, bad: 2, online: 1, missed: "IMG_3.heic".into() };
        let (en, ko) = (pdf_text(false, &Ok(c())), pdf_text(true, &Ok(c())));
        assert_eq!(en, ("Combined 10 photos into a PDF → a.pdf (11 pages, 10 B) · pages missing: 2 couldn't be read, 1 online-only (IMG_3.heic and 2 more)".into(), true));
        assert_eq!(ko, ("사진 10장을 PDF로 묶었습니다 → a.pdf (11쪽, 10 B) · 빠진 쪽 있음: 못 읽음 2, 온라인 전용 1 (IMG_3.heic 외 2장)".into(), true));
        for (doc, text) in [(include_str!("../README.md"), en.0), (include_str!("../README.ko.md"), ko.0)] {
            assert!(doc.contains(&format!("`{}`", text.split(" · ").nth(1).unwrap())), "{text}");
        }
        let none = PdfMade { bad: 1, missed: "a.jpg".into(), ..Default::default() };
        assert_eq!(pdf_text(true, &Ok(none)), ("PDF를 만들지 않았습니다 · 빠진 쪽 있음: 못 읽음 1 (a.jpg)".into(), true));
        assert_eq!(pdf_text(true, &Err(PdfFail::Stop)).0, "멈춤 · PDF를 만들지 않았습니다");
        assert!(pdf_text(false, &Err(PdfFail::Save)).1);
    }
}
