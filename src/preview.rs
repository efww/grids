use crate::syntax::{lang_of, Lang};
use crate::*;
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, WIN32_FIND_DATAW};
use windows::Win32::System::Com::StructuredStorage::{IStorage, StgOpenStorageEx, PROPVARIANT, STGFMT_STORAGE};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PSFormatForDisplayAlloc, SHGetPropertyStoreFromParsingName, GPS_DEFAULT, PDFF_DEFAULT};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Foundation::TimeSpan;
use windows::Media::Editing::{MediaClip, MediaComposition, VideoFramePrecision};
use windows::Storage::StorageFile;
use windows::Storage::Streams::{DataReader, IRandomAccessStream, InMemoryRandomAccessStream};
use windows::UI::Color;

// ---------- what F3 shows for a file: picked and made on the preview worker ----------

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum TextKind {
    Plain,      // wrapped
    Code(Lang), // fixed-width, not wrapped, coloured by its language
    Markdown,   // headings, bullets and code blocks styled
    Document,   // wrapped body with table rows
    Tail { code: bool }, // only the end of a file, as it is: its line numbers aren't known. code: fixed-width, not wrapped
}

pub(crate) enum Body {
    Pic(Pix),
    Document { pic: Option<Pix>, text: String, cut: bool },
    // PDF pages as pictures, the rest added while they render: total to draw (at most PDF_MAX), all in the document
    Pages { pages: Vec<Pix>, total: u32, all: u32 },
    Text { text: String, kind: TextKind, cut: bool },
    Table { rows: Vec<Vec<String>>, cut: bool, note: String }, // note: which sheet of a workbook, or empty
    // folder or archive contents: name (an archive's with its path), size; icons: each row's system icon, -1 none;
    // tiles: a folder's first pictures and videos, shown above the rows
    List { head: String, rows: Vec<(String, String)>, icons: Vec<i32>, tiles: Vec<Tile> },
    Handler(GUID),                                       // a Windows preview handler shows it (on the UI thread)
    Card { icon: Option<Pix>, rows: Vec<(String, String)> },
}

/// One picture of the grid above a folder's list, made after the list is up.
pub(crate) struct Tile {
    pub(crate) row: usize, // of the list: its name and type icon
    pub(crate) pic: TilePic,
}

pub(crate) enum TilePic {
    Wait,
    Made(Pix),
    Missing, // Windows has no thumbnail for it
}

const TILES_MAX: usize = 12;

const TEXT_MAX: usize = 512 * 1024;
// Office, PDF, HTML, mail and HWP previews open the whole file (in a preview handler, or here): bigger ones
// get the card instead of a long wait. Pictures, text (its start), archives (their index) have no limit.
pub(crate) const HEAVY_MAX: u64 = 10 << 20;

const PICS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "gif", "bmp", "dib", "tif", "tiff", "webp", "heic", "heif", "avif", "ico", "cur", "jxr", "wdp", "dds",
    "raw", "cr2", "cr3", "nef", "nrw", "arw", "dng", "orf", "rw2", "raf", "srw", "pef",
];
pub(crate) const VIDEOS: &[&str] = &["mp4", "m4v", "mov", "avi", "wmv", "mkv", "webm", "mpg", "mpeg", "ts", "m2ts", "mts", "3gp", "flv", "asf"];
pub(crate) const AUDIO: &[&str] = &["mp3", "wav", "flac", "m4a", "aac", "wma", "ogg", "opus", "aiff", "aif", "mid", "midi"];
// shown by the Windows preview handler when there is one (Office, Outlook, the browser engine, fonts, a PDF reader)
const HANDLED: &[&str] = &[
    "doc", "docx", "docm", "dot", "dotx", "rtf", "odt", "xls", "xlsx", "xlsm", "xlsb", "xltx", "ods", "ppt", "pptx", "pptm", "pps", "ppsx",
    "potx", "odp", "vsd", "vsdx", "msg", "html", "htm", "mht", "mhtml", "xps", "oxps", "ttf", "otf", "ttc", "fon",
];
const CODE: &[&str] = &[
    "json", "jsonc", "json5", "ndjson", "geojson", "xml", "xaml", "xsd", "xsl", "xslt", "svg", "plist", "yaml", "yml", "toml", "ini", "cfg", "conf",
    "config", "properties", "env", "reg", "inf", "rs", "py", "pyw", "ipynb", "js", "mjs", "cjs", "ts", "tsx", "jsx", "vue", "svelte", "java", "kt",
    "kts", "scala", "groovy", "gradle", "c", "h", "cc", "cpp", "cxx", "hpp", "hh", "cs", "fs", "vb", "go", "rb", "php", "pl", "pm", "lua", "r",
    "swift", "m", "mm", "dart", "sh", "bash", "zsh", "fish", "bat", "cmd", "ps1", "psm1", "psd1", "sql", "css", "scss", "sass", "less", "lock",
    "gitignore", "gitattributes", "editorconfig", "dockerfile", "makefile", "cmake", "mk", "tex", "bib", "diff", "patch", "asm", "s", "vbs",
    "ahk", "au3", "nsi", "iss", "csproj", "vcxproj", "sln", "props", "targets", "manifest", "rc", "def", "proto", "graphql", "tf", "hcl",
];
const PLAIN: &[&str] = &["txt", "text", "log", "nfo", "srt", "vtt", "ass", "sub", "lrc", "me", "readme", "1st", "asc", "out", "err"];
const ZIPS: &[&str] = &["zip", "jar", "war", "apk", "aab", "nupkg", "vsix", "whl", "xpi", "crx", "appx", "msix", "kmz", "epub", "cbz", "3mf", "sketch"];
const OFFICE_ZIP: &[&str] = &["docx", "docm", "dotx", "xlsx", "xlsm", "xltx", "pptx", "pptm", "ppsx", "potx", "odt", "ods", "odp"];
const PROGRAMS: &[&str] = &["exe", "dll", "sys", "ocx", "cpl", "scr", "msi", "mui", "drv", "efi"];

pub(crate) fn ext_of(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, e)) if !stem.is_empty() => e.to_ascii_lowercase(),
        _ => name.to_ascii_lowercase(), // Makefile, Dockerfile, .gitignore
    }
}

// Whose preview handler an extension borrows when it has none of its own: macro-enabled, template and show
// variants take their plain twin's. Every extension here and its twin are in HANDLED (a test holds it).
fn handler_twin(ext: &str) -> &str {
    match ext {
        "xlsm" | "xltx" | "xlsb" => "xlsx",
        "docm" | "dotx" => "docx",
        "pptm" | "ppsx" | "potx" | "pps" => "pptx",
        "mhtml" => "mht",
        "oxps" => "xps",
        e => e,
    }
}

// How F3 tries to show a file of an extension, in content_of's order: thumbnail, music card, the 10 MB skip,
// a preview handler, its own reader, then any thumbnail, text, or the card. Only the tables above, no file.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Thumb {
    Fit,  // a picture: its thumbnail, or Windows makes one
    Only, // a video: only a thumbnail it already has (a .ts without one goes on as TypeScript)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Handler {
    No,
    First, // before the reader (Office, HTML, fonts)
    After, // only when the reader shows nothing (PDF: its pages first)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Reader {
    Pdf,
    Table,
    Markdown,
    Plain,
    Svg, // its picture; its code when that fails or is asked for
    Code,
    Html,
    Eml,
    Msg,
    Url,
    Lnk,
    Hwp,
    Hwpx,
    Office,
    Zip,
    Program,
    Psd,
    None,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Plan {
    thumb: Option<Thumb>,
    audio: bool,         // the music card, nothing else
    heavy: bool,         // larger than HEAVY_MAX: the card, not opened
    handler: Handler,    // skipped for F3's "show as text"
    reader: Reader,      // the first match, in this order
    text_fallback: bool, // no reader, no thumbnail: shown as text if it reads as text
}

fn plan_of(e: &str) -> Plan {
    let thumb = if PICS.contains(&e) {
        Some(Thumb::Fit)
    } else if VIDEOS.contains(&e) {
        Some(Thumb::Only)
    } else {
        None
    };
    let handler = if HANDLED.contains(&e) {
        Handler::First
    } else if e == "pdf" {
        Handler::After
    } else {
        Handler::No
    };
    let reader = match e {
        "pdf" => Reader::Pdf,
        "csv" | "tsv" => Reader::Table,
        "md" | "markdown" | "mdown" | "mkd" => Reader::Markdown,
        e if PLAIN.contains(&e) => Reader::Plain,
        "svg" => Reader::Svg, // in CODE too, for what reads its text
        e if CODE.contains(&e) => Reader::Code,
        "html" | "htm" | "xhtml" => Reader::Html,
        "eml" => Reader::Eml,
        "msg" => Reader::Msg,
        "url" | "website" => Reader::Url,
        "lnk" => Reader::Lnk,
        "hwp" => Reader::Hwp,
        "hwpx" | "hwpt" => Reader::Hwpx,
        e if OFFICE_ZIP.contains(&e) => Reader::Office,
        e if ZIPS.contains(&e) => Reader::Zip,
        e if PROGRAMS.contains(&e) => Reader::Program,
        "psd" | "psb" => Reader::Psd,
        _ => Reader::None,
    };
    Plan {
        thumb,
        audio: AUDIO.contains(&e),
        heavy: HANDLED.contains(&e) || OFFICE_ZIP.contains(&e) || matches!(e, "pdf" | "eml" | "hwp" | "hwpx" | "hwpt" | "psd" | "psb"),
        handler,
        reader,
        text_fallback: !PROGRAMS.contains(&e),
    }
}

// The registered preview handler of an extension, else its twin's.
pub(crate) fn handler_for(ext: &str) -> Option<GUID> {
    const PREVIEW: PCWSTR = w!("{8895b1c6-b41f-4c1c-a562-0d564250836f}");
    let twin = handler_twin(ext);
    for e in [ext, twin] {
        let mut buf = [0u16; 64];
        let mut n = buf.len() as u32;
        let hr = unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_SHELLEXTENSION, &HSTRING::from(format!(".{e}")), PREVIEW, Some(PWSTR(buf.as_mut_ptr())), &mut n) };
        if hr.is_ok() {
            let s = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]);
            if let Ok(g) = GUID::try_from(s.trim_matches(['{', '}'])) {
                return Some(g);
            }
        }
    }
    None
}

fn read_head(path: &str, max: usize) -> Option<(Vec<u8>, bool)> {
    use std::io::Read;
    let f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut b = Vec::with_capacity(max.min(len as usize));
    f.take(max as u64).read_to_end(&mut b).ok()?;
    Some((b, len > max as u64))
}

/// The end of a file, at most `max` bytes, as decode_text takes it; and whether anything before it was left out.
fn read_tail(path: &str, max: usize) -> Option<(Vec<u8>, bool)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max as u64).next_multiple_of(2); // even: between two UTF-16 units
    if start == 0 {
        return read_head(path, max);
    }
    let mut head = Vec::new();
    (&mut f).take(3).read_to_end(&mut head).ok()?;
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut b = Vec::with_capacity(max);
    f.take(max as u64).read_to_end(&mut b).ok()?;
    Some((whole_lines(&head, &b), true))
}

/// `b`, cut from the middle of a file that starts with `head`: from its first whole line, the file's BOM in front.
fn whole_lines(head: &[u8], b: &[u8]) -> Vec<u8> {
    let boms: [&[u8]; 3] = [&[0xEF, 0xBB, 0xBF], &[0xFF, 0xFE], &[0xFE, 0xFF]];
    let bom = boms.into_iter().find(|m| head.starts_with(m)).unwrap_or_default();
    // in UTF-16 a lone 0x0A byte may be half of another character
    let wide = |nl: [u8; 2]| b.chunks_exact(2).position(|c| c == nl).map(|i| i * 2 + 2);
    let next = match bom {
        [0xFF, 0xFE] => wide([b'\n', 0]),
        [0xFE, 0xFF] => wide([0, b'\n']),
        _ => b.iter().position(|&c| c == b'\n').map(|i| i + 1),
    };
    // one endless line (its own line end may be the last byte): all of it, less the rest of a UTF-8 character cut in two
    let from = next.filter(|&i| i < b.len()).unwrap_or_else(|| {
        let rest = b.iter().take(3).take_while(|&&c| c & 0xC0 == 0x80).count();
        if bom.len() != 2 && std::str::from_utf8(&b[rest..]).is_ok() { rest } else { 0 }
    });
    [bom, &b[from..]].concat()
}

/// The last `max` lines of a text.
fn last_lines(text: &str, max: usize) -> &str {
    let extra = text.lines().count().saturating_sub(max);
    let from = if extra == 0 { 0 } else { text.match_indices('\n').nth(extra - 1).map_or(0, |(i, _)| i + 1) };
    &text[from..]
}

/// Whether End can read the end of this file when only its front is shown: its text comes as it is in the file.
pub(crate) fn has_tail(path: &str) -> bool {
    matches!(plan_of(&ext_of(path)).reader, Reader::Markdown | Reader::Plain | Reader::Svg | Reader::Code | Reader::None)
}

pub(crate) fn is_svg(path: &str) -> bool {
    ext_of(path) == "svg"
}

/// tail: the end of the file. One that fits whole, or whose end isn't text, comes from its front all the same.
fn text_body(path: &str, kind: TextKind, tail: bool) -> Option<Body> {
    if tail {
        if let Some((b, cut)) = read_tail(path, TEXT_MAX).filter(|(b, _)| !b.is_empty() && looks_text(b)) {
            let all = decode_text(&b);
            let text = last_lines(&all, TEXT_LINES);
            if cut || text.len() < all.len() {
                return Some(Body::Text { text: text.to_string(), kind: TextKind::Tail { code: matches!(kind, TextKind::Code(_)) }, cut: true });
            }
        }
    }
    let (b, cut) = read_head(path, TEXT_MAX)?;
    looks_text(&b).then(|| Body::Text { text: decode_text(&b), kind, cut })
}

// ---------- online-only cloud files: never read until asked ----------

/// A file only in the cloud (OneDrive, Dropbox, Google Drive placeholders, or offline storage): reading any of it
/// makes Windows download all of it. FILE_ATTRIBUTE_OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS, as a folder
/// listing reports them (RECALL_ON_OPEN has the value of FILE_ATTRIBUTE_EA elsewhere).
pub(crate) fn cloud_only(attr: u32) -> bool {
    attr & 0x10 == 0 /* not a folder */ && attr & (0x1000 | 0x4_0000 | 0x40_0000) != 0
}

/// The file's folder-listing entry when it is online-only and the download wasn't asked for (Enter on its card).
/// Finding it reads the folder, never the file.
pub(crate) unsafe fn online(req: &PeekReq) -> Option<WIN32_FIND_DATAW> {
    if req.fetch {
        return None;
    }
    listed_online(&req.path)
}

/// The folder-listing entry of `path` when it is online-only, asked or not.
pub(crate) unsafe fn listed_online(path: &str) -> Option<WIN32_FIND_DATAW> {
    listed(path).filter(|d| cloud_only(d.dwFileAttributes))
}

unsafe fn listed(path: &str) -> Option<WIN32_FIND_DATAW> {
    let mut d = WIN32_FIND_DATAW::default();
    let found = FindFirstFileW(&HSTRING::from(long_path(path)), &mut d).ok()?;
    _ = FindClose(found);
    Some(d)
}

/// What tells a kept picture's file has changed, from the folder listing (the file is never opened). None: no such
/// file, a folder, or an online-only file.
pub(crate) unsafe fn pic_stamp(path: &str) -> Option<PicStamp> {
    let d = listed(path).filter(|d| d.dwFileAttributes & 0x10 == 0 && !cloud_only(d.dwFileAttributes))?;
    Some(((d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64, ft_u64(d.ftLastWriteTime)))
}

/// Pictures F3 keeps and makes ahead: not GIFs, which may play.
pub(crate) fn still_pic(path: &str) -> bool {
    let e = ext_of(path);
    e != "gif" && PICS.contains(&e.as_str())
}

/// A path past MAX_PATH with the \\?\ prefix, so Win32 still finds it; a shorter one as it is.
pub(crate) fn long_path(path: &str) -> String {
    if path.encode_utf16().count() < 260 || path.starts_with(r"\\?\") || path.starts_with(r"\\.\") {
        path.to_string()
    } else if let Some(unc) = path.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{unc}")
    } else if path.get(1..3) == Some(r":\") {
        format!(r"\\?\{path}")
    } else {
        path.to_string()
    }
}

pub(crate) fn ft_u64(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}

// The type's own icon, by its extension and attributes only (the file isn't touched), at about `side` px.
unsafe fn type_icon(path: &str, attr: u32, side: i32) -> Option<Pix> {
    let mut fi = SHFILEINFOW::default();
    let flags = SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES;
    SHGetFileInfoW(&HSTRING::from(path), FILE_FLAGS_AND_ATTRIBUTES(attr), Some(&mut fi), size_of::<SHFILEINFOW>() as u32, flags);
    // a type with no 256 px picture comes as its 48 px icon in the jumbo square's top-left corner: take that size then
    let p = list_icon(SHIL_JUMBO as i32, fi.iIcon)?;
    let p = if opaque_within(&p, 48) { list_icon(SHIL_EXTRALARGE as i32, fi.iIcon).unwrap_or(p) } else { p };
    Some(shrink(&p, side))
}

/// Whether all that is drawn in `p` lies in its top-left side x side, the rest empty (alpha 0).
pub(crate) fn opaque_within(p: &Pix, side: i32) -> bool {
    if p.w <= side && p.h <= side {
        return false;
    }
    let mut any = false;
    for y in 0..p.h {
        for x in 0..p.w {
            if p.bgra[((y * p.w + x) * 4 + 3) as usize] != 0 {
                if x >= side || y >= side {
                    return false;
                }
                any = true;
            }
        }
    }
    any
}

pub(crate) unsafe fn list_icon(size: i32, index: i32) -> Option<Pix> {
    let mut p = icon_pix(&SHGetImageList::<IImageList>(size).ok()?, index)?;
    fix_alpha(&mut p.bgra);
    Some(p)
}

/// Icon `index` of `list` as stored, before fix_alpha: all alpha 0 here means a mask-only icon, not a photo.
pub(crate) unsafe fn icon_pix(list: &IImageList, index: i32) -> Option<Pix> {
    let icon = list.GetIcon(index, ILD_NORMAL.0).ok()?;
    let mut ii = ICONINFO::default();
    let got = GetIconInfo(icon, &mut ii).is_ok();
    _ = DestroyIcon(icon);
    if !got {
        return None;
    }
    let p = (!ii.hbmColor.is_invalid()).then(|| bitmap_raw(ii.hbmColor)).flatten();
    _ = DeleteObject(ii.hbmColor.into());
    _ = DeleteObject(ii.hbmMask.into());
    p
}

/// A picture box-averaged down to fit side x side (premultiplied, so averaging keeps the edges clean).
pub(crate) fn shrink(p: &Pix, side: i32) -> Pix {
    if side <= 0 || p.w <= side && p.h <= side {
        return Pix { w: p.w, h: p.h, bgra: p.bgra.clone() };
    }
    let k = side as f64 / p.w.max(p.h) as f64;
    shrink_to(p, ((p.w as f64 * k) as i32).max(1), ((p.h as f64 * k) as i32).max(1))
}

/// ... to exactly w x h, neither larger than the picture's.
pub(crate) fn shrink_to(p: &Pix, w: i32, h: i32) -> Pix {
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let (y0, y1) = (y * p.h / h, ((y + 1) * p.h / h).max(y * p.h / h + 1));
        for x in 0..w {
            let (x0, x1) = (x * p.w / w, ((x + 1) * p.w / w).max(x * p.w / w + 1));
            let mut sum = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = ((sy * p.w + sx) * 4) as usize;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += p.bgra[i + c] as u32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let o = ((y * w + x) * 4) as usize;
            for (c, s) in sum.iter().enumerate() {
                out[o + c] = ((s + n / 2) / n) as u8;
            }
        }
    }
    Pix { w, h, bgra: out }
}

/// What the preview shows of an online-only file before Enter: its type's icon and what the folder listing says.
/// note: why there is no preview.
unsafe fn cloud_card(path: &str, d: &WIN32_FIND_DATAW, note: &str) -> Body {
    let side = 96 * GetDpiForSystem() as i32 / 96;
    let size = (d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64;
    let mut rows = vec![(tr("Preview", "미리보기").to_string(), note.to_string())];
    rows.push((tr("Size", "크기").into(), format!("{} B", group_digits(size))));
    if let Some(t) = when_ft(ft_u64(d.ftCreationTime)) {
        rows.push((tr("Created", "만든 날짜").into(), t));
    }
    if let Some(dir) = Path::new(path).parent() {
        rows.push((tr("Folder", "위치").into(), dir.display().to_string()));
    }
    Body::Card { icon: type_icon(path, d.dwFileAttributes, side), rows }
}

#[cfg(test)]
pub(crate) unsafe fn content(req: &PeekReq) -> Body {
    content_of(req, online(req).as_ref())
}

/// The preview of one file or folder. Never just its icon: what can't be shown becomes a card of facts.
/// online: online() looked up already; an online-only file then gets its card and is never opened.
pub(crate) unsafe fn content_of(req: &PeekReq, online: Option<&WIN32_FIND_DATAW>) -> Body {
    if let Some(d) = online {
        let note = tr("Online-only file, not downloaded · Enter: download for the preview", "온라인 전용 파일이라 내려받지 않음 · Enter: 내려받아 미리보기");
        return cloud_card(&req.path, d, note);
    }
    let path = req.path.as_str();
    let meta = std::fs::metadata(path).ok();
    if meta.as_ref().is_some_and(|m| m.is_dir()) {
        return folder_list(path);
    }
    let ext = ext_of(path);
    let e = ext.as_str();
    let plan = plan_of(e);
    let pic = |flags| shell_pic(path, req.w, req.h, flags);
    // no thumbnail: on to the rest
    if let Some(t) = plan.thumb {
        let flags = match t {
            Thumb::Fit => SIIGBF_RESIZETOFIT,
            Thumb::Only => SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY,
        };
        if let Some(p) = pic(flags) {
            return Body::Pic(p);
        }
    }
    if plan.audio {
        return card(path, &[]);
    }
    if plan.heavy && meta.as_ref().is_some_and(|m| m.len() > HEAVY_MAX) {
        let skipped = tr("Skipped: larger than 10 MB", "10 MB보다 커서 생략");
        // still only in the cloud (Enter asked for it): the full card's thumbnail and properties would download it
        if let Some(d) = listed_online(path) {
            return cloud_card(path, &d, skipped);
        }
        return card(path, &[(tr("Preview", "미리보기").to_string(), skipped.to_string())]);
    }
    // F3's "show as text" skips the handler
    let handled = || if req.plain { None } else { handler_for(e).map(Body::Handler) };
    if plan.handler == Handler::First {
        if let Some(b) = handled() {
            return b;
        }
    }
    let found = match plan.reader {
        Reader::Pdf => pdf_first(path, req),
        Reader::Table => read_head(path, TEXT_MAX).filter(|(b, _)| looks_text(b)).map(|(b, cut)| {
            let text = decode_text(&b);
            let (sep, body) = if e == "tsv" { ('\t', text.as_str()) } else { csv_sep(&text) };
            let (rows, more) = csv_rows(body, sep, 2000);
            Body::Table { rows, cut: cut || more, note: String::new() }
        }),
        Reader::Markdown => text_body(path, TextKind::Markdown, req.tail),
        Reader::Plain => text_body(path, TextKind::Plain, req.tail),
        Reader::Svg if !req.plain && !req.tail => svg_pic(path, req.w, req.h).map(Body::Pic).or_else(|| text_body(path, TextKind::Code(lang_of(e)), false)),
        Reader::Svg | Reader::Code => text_body(path, TextKind::Code(lang_of(e)), req.tail),
        Reader::Html => read_head(path, TEXT_MAX).map(|(b, cut)| Body::Text { text: html_text(&decode_text(&b)), kind: TextKind::Plain, cut }),
        Reader::Eml => read_head(path, 4 << 20).map(|(b, cut)| Body::Text { text: eml_text(&b, KO.load(Ordering::Relaxed)), kind: TextKind::Plain, cut }),
        Reader::Msg => {
            let mut cut = false;
            let mail = msg_read(path, &mut cut).ok().flatten();
            mail.map(|m| Body::Text { text: mail_text(m, KO.load(Ordering::Relaxed)), kind: TextKind::Plain, cut })
        }
        Reader::Url => url_card(path),
        Reader::Lnk => Some(lnk_card(path)),
        Reader::Hwp => hwp_pages(path, req).or_else(|| hwp_preview(path, req)),
        Reader::Hwpx => hwp_pages(path, req).or_else(|| hwpx_preview(path, req)),
        Reader::Office => office_text(path, e),
        Reader::Zip => zip_list(path),
        Reader::Program => Some(card(path, &version_rows(path))),
        Reader::Psd => psd_thumb(path, req).map(Body::Pic),
        Reader::None => None,
    };
    let found = found.or_else(|| if plan.handler == Handler::After { handled() } else { None });
    if let Some(b) = found {
        return b;
    }
    // unknown type: any thumbnail Windows has for it, text if it reads as text, else the facts
    if let Some(p) = pic(SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY) {
        return Body::Pic(p);
    }
    if plan.text_fallback && meta.as_ref().is_some_and(|m| m.len() > 0) {
        if let Some(b) = text_body(path, TextKind::Plain, req.tail) {
            return b;
        }
    }
    card(path, &[])
}

// ---------- pictures ----------

/// The shell's picture of an item at about w x h: its thumbnail, or with SIIGBF_ICONONLY its icon.
pub(crate) unsafe fn shell_pic(path: &str, w: i32, h: i32, flags: SIIGBF) -> Option<Pix> {
    let f: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
    let bmp = f.GetImage(SIZE { cx: w, cy: h }, flags).ok()?;
    let p = bitmap_pix(bmp);
    _ = DeleteObject(bmp.into());
    p
}

pub(crate) unsafe fn bitmap_pix(bmp: HBITMAP) -> Option<Pix> {
    let mut p = bitmap_raw(bmp)?;
    fix_alpha(&mut p.bgra);
    Some(p)
}

// The bitmap's pixels as 32-bit top-down BGRA, alpha as it comes.
pub(crate) unsafe fn bitmap_raw(bmp: HBITMAP) -> Option<Pix> {
    let mut bm = BITMAP::default();
    GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _));
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    let mut bgra = vec![0u8; (w.max(0) * h * 4) as usize];
    let mut bmi = BITMAPINFO {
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
    let dc = CreateCompatibleDC(None);
    let rows = if bgra.is_empty() { 0 } else { GetDIBits(dc, bmp, 0, h as u32, Some(bgra.as_mut_ptr() as _), &mut bmi, DIB_RGB_COLORS) };
    _ = DeleteDC(dc);
    if rows != h || rows == 0 {
        return None;
    }
    Some(Pix { w, h, bgra })
}

/// Picture bytes (PNG, JPEG, GIF, BMP ...) decoded by WIC, shrunk to fit w x h.
pub(crate) unsafe fn decode_pic(bytes: &[u8], w: i32, h: i32) -> Option<Pix> {
    let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
    let stream = SHCreateMemStream(Some(bytes))?;
    let frame = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?.GetFrame(0).ok()?;
    let (mut sw, mut sh) = (0u32, 0u32);
    frame.GetSize(&mut sw, &mut sh).ok()?;
    if sw == 0 || sh == 0 {
        return None;
    }
    let k = (w as f64 / sw as f64).min(h as f64 / sh as f64).min(1.0);
    let (dw, dh) = (((sw as f64 * k) as u32).max(1), ((sh as f64 * k) as u32).max(1));
    let src: IWICBitmapSource = if (dw, dh) != (sw, sh) {
        let sc = wic.CreateBitmapScaler().ok()?;
        sc.Initialize(&frame, dw, dh, WICBitmapInterpolationModeFant).ok()?;
        sc.cast().ok()?
    } else {
        frame.cast().ok()?
    };
    let conv = wic.CreateFormatConverter().ok()?;
    conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
    let mut bgra = vec![0u8; (dw * dh * 4) as usize];
    conv.CopyPixels(std::ptr::null(), dw * 4, &mut bgra).ok()?;
    Some(Pix { w: dw as i32, h: dh as i32, bgra })
}

// ---------- animated GIF: one frame at a time, laid over the ones before ----------

const GIF_BYTES: u64 = 64 << 20; // bigger files, and canvases over GIF_PIXELS, stay a still picture
const GIF_PIXELS: u64 = 8_000_000;

/// How long a frame stays, from its delay in 1/100 s: 10 ms and less mean 100 ms, as in browsers.
fn gif_delay(v: u16) -> Duration {
    Duration::from_millis(if v <= 1 { 100 } else { v as u64 * 10 })
}

/// The GIF's canvas (premultiplied BGRA) and what becomes of the last frame before the next one.
struct GifCanvas {
    w: i32,
    h: i32,
    px: Vec<u8>,
    before: Option<Vec<u8>>, // disposal 3: the canvas to go back to
    clear: Option<RECT>,     // disposal 2: the part to empty
}

impl GifCanvas {
    fn new(w: i32, h: i32) -> Self {
        GifCanvas { w, h, px: vec![0; w as usize * h as usize * 4], before: None, clear: None }
    }

    /// Frame `f` at (x, y), cut at the canvas' edges; its see-through pixels leave what is there.
    fn add(&mut self, f: &Pix, x: i32, y: i32, disposal: u16) {
        let at = |x: i32, y: i32, w: i32| (y as usize * w as usize + x as usize) * 4;
        if let Some(b) = self.before.take() {
            self.px = b;
        }
        if let Some(r) = self.clear.take() {
            for cy in r.top..r.bottom {
                self.px[at(r.left, cy, self.w)..at(r.right, cy, self.w)].fill(0); // to see-through, not the background colour
            }
        }
        if disposal == 3 {
            self.before = Some(self.px.clone());
        }
        let r = RECT { left: x.clamp(0, self.w), top: y.clamp(0, self.h), right: (x + f.w).clamp(0, self.w), bottom: (y + f.h).clamp(0, self.h) };
        for cy in r.top..r.bottom {
            for cx in r.left..r.right {
                let (from, to) = (at(cx - x, cy - y, f.w), at(cx, cy, self.w));
                if f.bgra[from + 3] != 0 {
                    self.px[to..to + 4].copy_from_slice(&f.bgra[from..from + 4]);
                }
            }
        }
        self.clear = (disposal == 2).then_some(r);
    }
}

/// An animated GIF read into memory (the file is not held open), played frame by frame without end.
pub(crate) struct Gif {
    wic: IWICImagingFactory,
    dec: IWICBitmapDecoder,
    frames: u32,
    next: u32,
    canvas: GifCanvas,
    to: (i32, i32), // the size the frames come out at
}

/// None: not animated, too big, unreadable, shaped unlike the picture shown (`to`), or left meanwhile (`current`).
pub(crate) unsafe fn gif_open(path: &str, to: (i32, i32), current: &dyn Fn() -> bool) -> Option<Gif> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    if len > GIF_BYTES {
        return None;
    }
    let mut b = Vec::with_capacity(len as usize);
    // in pieces: a big one on a slow share never keeps the next file waiting
    while (&mut f).take(1 << 20).read_to_end(&mut b).ok()? > 0 {
        if !current() || b.len() as u64 > GIF_BYTES {
            return None;
        }
    }
    Gif::new(b, to)
}

unsafe fn gif_tag(r: &IWICMetadataQueryReader, name: PCWSTR) -> Option<u16> {
    let mut v = PROPVARIANT::default();
    r.GetMetadataByName(name, &mut v).ok()?;
    u16::try_from(&v).ok()
}

impl Gif {
    unsafe fn new(bytes: Vec<u8>, to: (i32, i32)) -> Option<Gif> {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = SHCreateMemStream(Some(&bytes))?;
        drop(bytes); // the stream has its own copy
        let dec = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let frames = dec.GetFrameCount().ok()?;
        let r = dec.GetMetadataQueryReader().ok()?;
        let (w, h) = (gif_tag(&r, w!("/logscrdesc/Width"))? as i64, gif_tag(&r, w!("/logscrdesc/Height"))? as i64);
        // a pixel of rounding either way is the same shape
        let same = (to.0 as i64 * h - to.1 as i64 * w).abs() <= w.max(h);
        if frames < 2 || w == 0 || h == 0 || (w * h) as u64 > GIF_PIXELS || !same {
            return None;
        }
        Some(Gif { wic, dec, frames, next: 0, canvas: GifCanvas::new(w as i32, h as i32), to })
    }

    /// The next picture and how long it stays; after the last frame the first again.
    pub(crate) unsafe fn step(&mut self) -> Option<(Pix, Duration)> {
        if self.next == 0 {
            self.canvas = GifCanvas::new(self.canvas.w, self.canvas.h);
        }
        let frame = self.dec.GetFrame(self.next).ok()?;
        self.next = (self.next + 1) % self.frames;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w as u64 * h as u64 > GIF_PIXELS {
            return None;
        }
        let conv = self.wic.CreateFormatConverter().ok()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut bgra = vec![0u8; w as usize * h as usize * 4];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut bgra).ok()?;
        let r = frame.GetMetadataQueryReader().ok();
        let tag = |name| r.as_ref().and_then(|r| gif_tag(r, name)).unwrap_or(0);
        let (x, y) = (tag(w!("/imgdesc/Left")) as i32, tag(w!("/imgdesc/Top")) as i32);
        self.canvas.add(&Pix { w: w as i32, h: h as i32, bgra }, x, y, tag(w!("/grctlext/Disposal")));
        Some((self.fitted()?, gif_delay(tag(w!("/grctlext/Delay")))))
    }

    unsafe fn fitted(&self) -> Option<Pix> {
        let (c, (w, h)) = (&self.canvas, self.to);
        if (w, h) == (c.w, c.h) {
            return Some(Pix { w, h, bgra: c.px.clone() });
        }
        let bmp = self.wic.CreateBitmapFromMemory(c.w as u32, c.h as u32, &GUID_WICPixelFormat32bppPBGRA, c.w as u32 * 4, &c.px).ok()?;
        let sc = self.wic.CreateBitmapScaler().ok()?;
        sc.Initialize(&bmp, w as u32, h as u32, WICBitmapInterpolationModeFant).ok()?;
        let mut bgra = vec![0u8; w as usize * h as usize * 4];
        sc.CopyPixels(std::ptr::null(), w as u32 * 4, &mut bgra).ok()?;
        Some(Pix { w, h, bgra })
    }
}

// Photoshop keeps a small JPEG (image resource 1036) for file browsers.
unsafe fn psd_thumb(path: &str, req: &PeekReq) -> Option<Pix> {
    let (b, _) = read_head(path, 8 << 20)?;
    let be32 = |at: usize| b.get(at..at + 4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]) as usize);
    if !b.starts_with(b"8BPS") {
        return None;
    }
    let res = 26 + 4 + be32(26)?; // after the header and the colour mode data
    let (mut p, stop) = (res + 4, (res + 4 + be32(res)?).min(b.len()));
    while p + 12 <= stop && &b[p..p + 4] == b"8BIM" {
        let id = u16::from_be_bytes([b[p + 4], b[p + 5]]);
        let mut q = p + 6 + 1 + b[p + 6] as usize;
        q += q % 2; // the Pascal name is padded to even
        let size = be32(q)?;
        let data = b.get(q + 4..q + 4 + size)?;
        if (id == 1036 || id == 1033) && data.len() > 28 {
            return decode_pic(&data[28..], req.w, req.h);
        }
        p = q + 4 + size + size % 2;
    }
    None
}

// ---------- PDF: Windows' own renderer, pages as pictures ----------

pub(crate) const PDF_MAX: u32 = 50;

// What the paged preview reads from: a PDF, or an HWP/HWPX that rhwp draws one page at a time when asked
// (hwpdoc.rs), so moving on to another file never waits for a whole document.
pub(crate) enum Paged {
    Pdf(PdfDocument),
    Hwp(String),
}

fn pdf_load(path: &str) -> Result<PdfDocument> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.join()?;
    PdfDocument::LoadFromFileAsync(&file)?.join()
}

pub(crate) fn pdf_open(path: &str) -> Result<Paged> {
    if crate::hwpdoc::is_hwp(path) {
        return Ok(Paged::Hwp(path.to_string()));
    }
    pdf_load(path).map(Paged::Pdf)
}

pub(crate) unsafe fn pdf_page(doc: &Paged, i: u32, w: i32, h: i32) -> Option<Pix> {
    match doc {
        Paged::Pdf(d) => pdf_doc_page(d, i, w, h, None),
        Paged::Hwp(path) => {
            let one = crate::hwpdoc::page_pdf(path, i)?;
            let t = std::time::Instant::now();
            let p = pdf_doc_page(&pdf_load(&one.to_string_lossy()).ok()?, 0, w, h, None);
            crate::hwpdoc::log(format!("page {} to picture {}ms", i + 1, t.elapsed().as_millis()));
            p
        }
    }
}

/// Page i fitted whole into w x h (px), on white paper as the reader would show it unless `paper` is another colour.
unsafe fn pdf_doc_page(doc: &PdfDocument, i: u32, w: i32, h: i32, paper: Option<Color>) -> Option<Pix> {
    let page = doc.GetPage(i).ok()?;
    let size = page.Size().ok()?;
    let fit = (w as f32).min(h as f32 * size.Width / size.Height.max(1.0));
    let opts = PdfPageRenderOptions::new().ok()?;
    opts.SetDestinationWidth((fit as u32).max(16)).ok()?;
    if let Some(c) = paper {
        opts.SetBackgroundColor(c).ok()?;
    }
    let st = InMemoryRandomAccessStream::new().ok()?;
    page.RenderWithOptionsToStreamAsync(&st, &opts).ok()?.join().ok()?;
    stream_pic(&st.cast().ok()?, w, i32::MAX / 4)
}

// The encoded picture a WinRT call left in `st`, shrunk to fit w x h.
unsafe fn stream_pic(st: &IRandomAccessStream, w: i32, h: i32) -> Option<Pix> {
    let n = st.Size().ok()? as u32;
    let rd = DataReader::CreateDataReader(&st.GetInputStreamAt(0).ok()?).ok()?;
    rd.LoadAsync(n).ok()?.join().ok()?;
    let mut buf = vec![0u8; n as usize];
    rd.ReadBytes(&mut buf).ok()?;
    decode_pic(&buf, w, h)
}

/// An SVG fitted into w x h, its empty parts see-through: on white and on black paper they differ. Every picture of
/// one comes from here, the sharper ones too. None: svg_pdf refused it, or there is nothing to see.
pub(crate) unsafe fn svg_pic(path: &str, w: i32, h: i32) -> Option<Pix> {
    let doc = pdf_load(&crate::hwpdoc::svg_pdf(path)?.to_string_lossy()).ok()?;
    let on = |v: u8| pdf_doc_page(&doc, 0, w, h, Some(Color { A: 255, R: v, G: v, B: v }));
    see_through(&on(255)?, &on(0)?)
}

/// The picture drawn on white and on black paper, without the paper (premultiplied). None: all of it is paper.
fn see_through(white: &Pix, black: &Pix) -> Option<Pix> {
    if (white.w, white.h) != (black.w, black.h) {
        return None;
    }
    let one = |(w, b): (&[u8], &[u8])| {
        let a = 255 - w[1].saturating_sub(b[1]);
        [b[0].min(a), b[1].min(a), b[2].min(a), a]
    };
    let bgra: Vec<u8> = white.bgra.chunks_exact(4).zip(black.bgra.chunks_exact(4)).flat_map(one).collect();
    bgra.chunks_exact(4).any(|p| p[3] != 0).then_some(Pix { w: white.w, h: white.h, bgra })
}

// The first page now; peek_worker renders the others after it is on screen (pdf_rest).
unsafe fn pdf_first(path: &str, req: &PeekReq) -> Option<Body> {
    let doc = pdf_load(path).ok()?;
    let all = doc.PageCount().ok()?;
    let first = pdf_doc_page(&doc, 0, req.w, req.h, None)?;
    Some(Body::Pages { pages: vec![first], total: all.min(PDF_MAX), all })
}

// HWP/HWPX drawn page by page (hwpdoc.rs); the embedded preview picture and body text when that fails.
unsafe fn hwp_pages(path: &str, req: &PeekReq) -> Option<Body> {
    let (total, all) = crate::hwpdoc::page_count(path)?;
    let first = pdf_page(&Paged::Hwp(path.to_string()), 0, req.w, req.h)?;
    Some(Body::Pages { pages: vec![first], total, all })
}

// ---------- video: nine scenes from start to end in one picture ----------

const SECOND: i64 = 10_000_000; // in a TimeSpan's 100 ns
const SHEET_MIN: i64 = 10 * SECOND; // a shorter video keeps its one thumbnail
const SCENE_WAIT: Duration = Duration::from_secs(5); // for opening the video, and for each scene

/// The middle of each ninth of a video `len` long, so a black start or end isn't among them.
fn scene_times(len: i64) -> Option<[i64; 9]> {
    (len >= SHEET_MIN).then(|| std::array::from_fn(|i| len * (2 * i as i64 + 1) / 18))
}

/// 0:42, 12:05, 1:03:20
fn scene_label(t: i64) -> String {
    let s = t / SECOND;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// The size of a 3 x 3 sheet as big as the stage allows, and its cells: shaped like a w x h scene, `gap` apart.
fn scene_cells(w: i32, h: i32, stage: (i32, i32), gap: i32) -> Option<(i32, i32, [RECT; 9])> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let (mw, mh) = ((stage.0 - 2 * gap) / 3, (stage.1 - 2 * gap) / 3);
    let k = (mw as f64 / w as f64).min(mh as f64 / h as f64);
    let (tw, th) = (((w as f64 * k).round() as i32).min(mw), ((h as f64 * k).round() as i32).min(mh));
    if tw < 2 * gap || th < 2 * gap {
        return None; // no room to see anything
    }
    let cells = std::array::from_fn(|i| {
        let (left, top) = (i as i32 % 3 * (tw + gap), i as i32 / 3 * (th + gap));
        RECT { left, top, right: left + tw, bottom: top + th }
    });
    Some((3 * tw + 2 * gap, 3 * th + 2 * gap, cells))
}

/// Each picture (none larger than its cell) in the middle of its cell, `bg` (0xRRGGBB) everywhere else; and where
/// each one went.
fn scene_sheet(w: i32, h: i32, cells: &[RECT], pics: &[Pix], bg: u32) -> (Pix, Vec<RECT>) {
    let mut out = Pix { w, h, bgra: (bg | 0xFF00_0000).to_le_bytes().repeat((w * h) as usize) };
    let mut at = Vec::new();
    for (c, p) in cells.iter().zip(pics) {
        let (left, top) = (c.left + (c.right - c.left - p.w) / 2, c.top + (c.bottom - c.top - p.h) / 2);
        for (y, row) in p.bgra.chunks_exact(p.w as usize * 4).enumerate() {
            let to = ((top + y as i32) * w + left) as usize * 4;
            out.bgra[to..to + row.len()].copy_from_slice(row);
        }
        at.push(RECT { left, top, right: left + p.w, bottom: top + p.h });
    }
    (out, at)
}

// Each scene's time in white on a dark chip in its bottom right corner. On the worker: its own font, not the window's.
unsafe fn scene_stamps(mut sheet: Pix, at: &[RECT], labels: &[String], dpi: i32) -> Option<Pix> {
    let s = |v: i32| v * dpi / 96;
    let dc = CreateCompatibleDC(None);
    let font = CreateFontIndirectW(&LOGFONTW { lfWeight: 600, lfQuality: ANTIALIASED_QUALITY, ..logfont("Segoe UI", s(12)) });
    let chip = |(r, l): (&RECT, &String)| {
        let (right, bottom) = ((r.right - s(4)).max(r.left), (r.bottom - s(4)).max(r.top));
        RECT { left: (right - text_w(dc, l, font) - s(10)).max(r.left), top: (bottom - s(18)).max(r.top), right, bottom }
    };
    let chips: Vec<RECT> = at.iter().zip(labels).map(chip).collect();
    for c in &chips {
        for y in c.top..c.bottom {
            // a third of the picture shows through: white on it reads at 7:1 even over a white scene
            let row = ((y * sheet.w + c.left) * 4) as usize..((y * sheet.w + c.right) * 4) as usize;
            sheet.bgra[row].iter_mut().for_each(|v| *v /= 3);
        }
    }
    let made = pix_bitmap(&sheet).and_then(|bmp| {
        let old = SelectObject(dc, bmp.into());
        for (c, l) in chips.iter().zip(labels) {
            text(dc, *c, l, font, 0xFFFFFF, DT_CENTER);
        }
        SelectObject(dc, old);
        let p = bitmap_raw(bmp);
        _ = DeleteObject(bmp.into());
        p
    });
    _ = DeleteObject(font.into());
    _ = DeleteDC(dc);
    let mut p = made?;
    p.bgra.chunks_exact_mut(4).for_each(|q| q[3] = 255); // GDI's letters leave alpha 0
    Some(p)
}

/// Waits for a WinRT call that may never come back. false: given up and cancelled, as it took over `limit` or the
/// file was left meanwhile (`current`).
fn in_time(busy: impl Fn() -> bool, cancel: impl Fn(), current: &dyn Fn() -> bool, limit: Duration) -> bool {
    let t = Instant::now();
    while busy() {
        if !current() || t.elapsed() >= limit {
            cancel();
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

/// Nine scenes of a video, each with its time, in one picture that fits the stage. thumb: the size of the picture
/// shown now, whose shape the scenes take. None: under 10 s, a scene Windows can't read in time, or left meanwhile
/// (`current`).
pub(crate) unsafe fn video_scenes(req: &PeekReq, thumb: (i32, i32), current: &dyn Fn() -> bool) -> Option<Pix> {
    let dpi = GetDpiForWindow(HWND(req.hwnd as _)).max(96) as i32;
    let (w, h, cells) = scene_cells(thumb.0, thumb.1, (req.w, req.h), 8 * dpi / 96)?;
    let (cw, ch) = (cells[0].right, cells[0].bottom);
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(&req.path)).ok()?.join().ok()?;
    let op = MediaClip::CreateFromFileAsync(&file).ok()?;
    // 0: AsyncStatus::Started, whose crate isn't a dependency here
    if !in_time(|| op.Status().is_ok_and(|s| s.0 == 0), || _ = op.Cancel(), current, SCENE_WAIT) {
        return None;
    }
    let clip = op.GetResults().ok()?;
    let times = scene_times(clip.OriginalDuration().ok()?.Duration)?;
    let film = MediaComposition::new().ok()?;
    film.Clips().ok()?.Append(&clip).ok()?;
    let mut pics = Vec::new();
    for t in times {
        if !current() {
            return None;
        }
        let op = film.GetThumbnailAsync(TimeSpan { Duration: t }, cw, ch, VideoFramePrecision::NearestKeyFrame).ok()?;
        if !in_time(|| op.Status().is_ok_and(|s| s.0 == 0), || _ = op.Cancel(), current, SCENE_WAIT) {
            return None;
        }
        let st = op.GetResults().ok()?;
        pics.push(stream_pic(&st.cast().ok()?, cw, ch)?);
    }
    let (sheet, at) = scene_sheet(w, h, &cells, &pics, pal().bg);
    scene_stamps(sheet, &at, &times.map(scene_label), dpi)
}

// ---------- the header line: icon, type and what matters for this kind of file ----------

unsafe fn prop(ps: &IPropertyStore, k: &PROPERTYKEY) -> Option<String> {
    let v = ps.GetValue(k).ok()?;
    let s = pwstr(PSFormatForDisplayAlloc(k, &v, PDFF_DEFAULT).ok()?);
    (!s.trim().is_empty()).then_some(s)
}

/// (system image list icon, "JPEG 이미지 · 3840 x 2400 · 1.5 MB · 2026-10-23 10:27")
/// online: an online-only file's folder listing (online()): then only it and the extension are used.
pub(crate) unsafe fn meta(path: &str, body: &Body, online: Option<&WIN32_FIND_DATAW>) -> (i32, Vec<String>) {
    let mut fi = SHFILEINFOW::default();
    let mut flags = SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_TYPENAME;
    if online.is_some() {
        flags |= SHGFI_USEFILEATTRIBUTES;
    }
    let attr = FILE_FLAGS_AND_ATTRIBUTES(online.map_or(0, |d| d.dwFileAttributes));
    SHGetFileInfoW(&HSTRING::from(path), attr, Some(&mut fi), size_of::<SHFILEINFOW>() as u32, flags);
    let mut out = Vec::new();
    let t = String::from_utf16_lossy(&fi.szTypeName[..fi.szTypeName.iter().position(|&c| c == 0).unwrap_or(0)]);
    if !t.is_empty() {
        out.push(t);
    }
    if let Some(d) = online {
        out.push(tr("Online-only", "온라인 전용").into());
        out.push(human((d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64));
        out.extend(when_ft(ft_u64(d.ftLastWriteTime)));
        return (fi.iIcon, out);
    }
    let ko = KO.load(Ordering::Relaxed);
    let e = ext_of(path);
    let ps = SHGetPropertyStoreFromParsingName::<_, _, IPropertyStore>(&HSTRING::from(path), None, GPS_DEFAULT).ok();
    match body {
        Body::Pic(_) if VIDEOS.contains(&e.as_str()) => {
            if let Some(ps) = &ps {
                let (w, h) = (prop(ps, &PKEY_Video_FrameWidth), prop(ps, &PKEY_Video_FrameHeight));
                if let (Some(w), Some(h)) = (w, h) {
                    out.push(format!("{w} × {h}"));
                }
                out.extend(prop(ps, &PKEY_Media_Duration));
            }
        }
        Body::Pic(_) => out.extend(ps.as_ref().and_then(|ps| prop(ps, &PKEY_Image_Dimensions)).map(|d| d.replace(" x ", " × "))),
        Body::Pages { total, all, .. } => out.push(pages_label(*total, *all, ko)),
        Body::Text { text, kind: TextKind::Tail { .. }, .. } => out.push(tail_label(text.lines().count(), ko)),
        Body::Text { text, cut, .. } => out.push(lines_label(text.lines().count(), *cut, ko)),
        Body::Table { rows, cut, note } => {
            out.push(rows_label(rows.len(), *cut, ko));
            if !note.is_empty() {
                out.push(note.clone());
            }
        }
        Body::List { head, .. } => out.push(head.clone()),
        _ => {}
    }
    if let Ok(m) = std::fs::metadata(path) {
        if m.is_file() {
            out.push(human(m.len()));
        }
        out.extend(when(m.modified()));
    }
    (fi.iIcon, out)
}

/// Lines the text preview lays out (peek::layout); the header says when a file has more.
pub(crate) const TEXT_LINES: usize = 40_000;

// The header's size words, saying so when the preview shows only the front of the file.
pub(crate) fn pages_label(total: u32, all: u32, ko: bool) -> String {
    match (all > total, ko) {
        (true, true) => format!("{all}쪽 · 앞 {total}쪽만 미리보기"),
        (true, false) => format!("{all} pages · first {total} previewed"),
        (false, true) => format!("{total}쪽"),
        (false, false) => format!("{total} pages"),
    }
}

/// cut: only the front of the file was read, so there are more lines than counted.
pub(crate) fn lines_label(n: usize, cut: bool, ko: bool) -> String {
    let plus = if cut { "+" } else { "" };
    match (n > TEXT_LINES, ko) {
        (true, true) => format!("{n}{plus}줄 · 앞 {TEXT_LINES}줄만"),
        (true, false) => format!("{n}{plus} lines · first {TEXT_LINES} shown"),
        (false, true) => format!("{n}{plus}줄"),
        (false, false) => format!("{n}{plus} lines"),
    }
}

/// The end of a file only (TextKind::Tail).
pub(crate) fn tail_label(n: usize, ko: bool) -> String {
    if ko { format!("끝부분 {n}줄") } else { format!("last {n} lines") }
}

/// Under the last page drawn of a document with more pages than the preview draws.
pub(crate) fn pages_note(total: u32, all: u32, ko: bool) -> String {
    if ko { format!("앞 {total}쪽까지만 미리보기 (전체 {all}쪽)") } else { format!("Only the first {total} pages are previewed ({all} in all)") }
}

/// Under the last line of a text cut there, or over the first of a file's end (tail). lines: it is TEXT_LINES that
/// cut it, not TEXT_MAX. key: End reads the file's end (Home always goes back from there).
pub(crate) fn cut_note(tail: bool, lines: bool, key: bool, ko: bool) -> String {
    let mut t = match (tail, lines, ko) {
        (false, true, true) => format!("… 앞 {TEXT_LINES}줄만 표시"),
        (false, true, false) => format!("… only the first {TEXT_LINES} lines are shown"),
        (false, false, true) => "… 앞부분 512 KB만 표시".into(),
        (false, false, false) => "… only the first 512 KB is shown".into(),
        (true, true, true) => format!("… 끝 {TEXT_LINES}줄만 표시"),
        (true, true, false) => format!("… only the last {TEXT_LINES} lines are shown"),
        (true, false, true) => "… 끝부분 512 KB만 표시".into(),
        (true, false, false) => "… only the last 512 KB is shown".into(),
    };
    t += match (tail, ko) {
        (true, true) => " · Home: 처음부터",
        (true, false) => " · Home: from the start",
        (false, true) if key => " · End: 파일 끝 보기",
        (false, false) if key => " · End: the end of the file",
        _ => "",
    };
    t
}

pub(crate) fn rows_label(n: usize, cut: bool, ko: bool) -> String {
    let plus = if cut { "+" } else { "" };
    if ko { format!("{n}{plus}행") } else { format!("{n}{plus} rows") }
}

/// Which sheet the table is, when the workbook shows `n` of them; empty for a single one.
pub(crate) fn sheet_note(name: &str, n: usize, ko: bool) -> String {
    let name = mid_cut(name, 24);
    match (n > 1, ko) {
        (false, _) => String::new(),
        (true, true) => format!("시트 {n}개 중 첫 시트: {name}"),
        (true, false) => format!("first of {n} sheets: {name}"),
    }
}

// ---------- lists ----------

/// The system icon of each (name, folder?), by its type only. Asked once per extension, and under a made-up name: one
/// odd name in an archive can't lose its whole type the icon. For the worker: painting holds peek_job, where the
/// shell must not be asked.
fn list_icons<'a>(items: impl Iterator<Item = (&'a str, bool)>) -> Vec<i32> {
    let mut seen = std::collections::HashMap::new(); // by lower-case extension ("" none); None: a folder
    items
        .map(|(name, folder)| {
            let ext = (!folder).then(|| split_dir(name).1.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_lowercase()));
            *seen.entry(ext).or_insert_with_key(|ext| {
                let name = ext.as_ref().filter(|e| !e.is_empty()).map_or("x".into(), |e| format!("x.{e}"));
                unsafe { crate::everything::type_icon(&name, folder) }
            })
        })
        .collect()
}

/// Pictures and videos by extension (lower case), for their thumbnails: not .ts (often TypeScript) or icons.
pub(crate) fn thumb_ext(e: &str) -> bool {
    !matches!(e, "ts" | "ico" | "cur") && (PICS.contains(&e) || VIDEOS.contains(&e))
}

/// Which of a folder's files (name, attributes), in the list's order, get a tile: the first pictures and videos, none
/// when there is only one. Not online-only ones: a thumbnail would download them.
fn tile_files<'a>(files: impl Iterator<Item = (&'a str, u32)>) -> Vec<usize> {
    let found: Vec<usize> = files.enumerate().filter(|(_, (n, attr))| !cloud_only(*attr) && thumb_ext(&ext_of(n))).map(|(k, _)| k).take(TILES_MAX).collect();
    if found.len() < 2 { Vec::new() } else { found }
}

fn folder_list(path: &str) -> Body {
    use std::os::windows::fs::MetadataExt;
    const ROWS: usize = 2000;
    let ko = KO.load(Ordering::Relaxed);
    let Ok(rd) = std::fs::read_dir(path) else {
        return Body::List { head: tr("can't open", "열 수 없음").into(), rows: Vec::new(), icons: Vec::new(), tiles: Vec::new() };
    };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for e in until_err(rd, &mut false) {
        let name = e.file_name().to_string_lossy().into_owned();
        match e.metadata() {
            Ok(m) if m.is_dir() => dirs.push(name),
            Ok(m) => files.push((name, m.len(), m.file_attributes())),
            Err(_) => files.push((name, 0, 0x1000)), // may be online-only: no tile
        }
    }
    dirs.sort_by_key(|n| n.to_lowercase());
    files.sort_by_key(|(n, ..)| n.to_lowercase());
    let total: u64 = files.iter().map(|(_, s, _)| s).sum();
    let head = if ko {
        format!("폴더 {}개, 파일 {}개, {}", dirs.len(), files.len(), human(total))
    } else {
        format!("{} folders, {} files, {}", dirs.len(), files.len(), human(total))
    };
    let folder = tr("folder", "폴더");
    let folders = dirs.len();
    let tiles = tile_files(files.iter().take(ROWS.saturating_sub(folders)).map(|(n, _, attr)| (n.as_str(), *attr)));
    let tiles = tiles.into_iter().map(|k| Tile { row: folders + k, pic: TilePic::Wait }).collect();
    let rows: Vec<_> = dirs.into_iter().map(|d| (d, folder.to_string())).chain(files.into_iter().map(|(n, s, _)| (n, human(s)))).take(ROWS).collect();
    let icons = list_icons(rows.iter().enumerate().map(|(k, (n, _))| (n.as_str(), k < folders)));
    Body::List { head, rows, icons, tiles }
}

/// The "unpacked" total: sizes come from the archive itself (a ZIP64 field can claim up to u64::MAX), so a damaged
/// one stops at the largest value instead of wrapping round to a small one.
fn zip_unpacked_total(sizes: impl IntoIterator<Item = u64>) -> u64 {
    sizes.into_iter().fold(0u64, u64::saturating_add)
}

fn zip_list(path: &str) -> Option<Body> {
    let mut f = std::fs::File::open(path).ok()?;
    let es = zip_entries(&mut f)?;
    let files: Vec<&ZipEntry> = es.iter().filter(|e| !e.is_dir()).collect();
    let total = zip_unpacked_total(files.iter().map(|e| e.size));
    let head = if KO.load(Ordering::Relaxed) {
        format!("파일 {}개, 풀면 {}", files.len(), human(total))
    } else {
        format!("{} files, {} unpacked", files.len(), human(total))
    };
    let rows: Vec<_> = files.iter().take(5000).map(|e| (e.name.clone(), human(e.size))).collect();
    let icons = list_icons(rows.iter().map(|(n, _)| (n.as_str(), false)));
    Some(Body::List { head, rows, icons, tiles: Vec::new() })
}

// ---------- documents read without their programs ----------

/// A Word, Excel, PowerPoint, OpenDocument (.odt, .ods, .odp) or HWP / HWPX file's words, for find in files (grep.rs),
/// a workbook's from all its sheets; None when it can't be read, as with a password-protected Excel file or HWP, or a
/// distribution-only HWP no words come out of. HWP needs COM on the calling thread. lost: as office_body's.
pub(crate) fn office_words_lost(path: &str, lost: &mut bool) -> Option<String> {
    let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
    match ext.as_str() {
        "hwp" => {
            let h = unsafe { hwp_read(path, COMPARE_MAX) }?;
            let flags = h.flags.filter(|f| f & 2 == 0)?;
            if flags & 4 != 0 && h.text.trim().is_empty() {
                return None; // no ViewText, or damaged: counted as unreadable, not as without a match
            }
            *lost |= h.lost;
            Some(h.text)
        }
        "hwpx" => {
            let mut f = std::fs::File::open(path).ok()?;
            let es = zip_entries(&mut f)?;
            Some(hwpx_text(&mut f, &es, COMPARE_MAX, lost).0)
        }
        "xlsx" | "xlsm" | "xltx" => xlsx_words(path, lost),
        // no slide heads: searching "slide" would otherwise match every deck. An .ods is read as a text document: a line
        // for each row of every sheet, where its own arm makes a table of the first
        _ => match office_body(path, if ext == "ods" { "odt" } else { &ext }, false, lost)? { Body::Text { text, .. } => Some(text), _ => None },
    }
}

/// A Word 97–2003 .doc's words, for find in files; None as doc_words', or a stream over GR_DOC_MAX. Needs COM on the
/// calling thread.
pub(crate) unsafe fn doc_file_words(path: &str) -> Option<String> {
    let stg = hwp_open(path)?;
    let read = |name: &str| stream_bytes(&stg, name, GR_DOC_MAX);
    // most documents have only one of the tables
    doc_words(&read("WordDocument")?, &read("0Table").unwrap_or_default(), &read("1Table").unwrap_or_default())
}

/// An Excel 97–2003 .xls's words, for find in files; None as xls_words', or a stream over GR_DOC_MAX. Needs COM on the
/// calling thread.
pub(crate) unsafe fn xls_file_words(path: &str, lost: &mut bool) -> Option<String> {
    let stg = hwp_open(path)?;
    // some programs save the same format under Excel 95's name
    let book = ["Workbook", "Book"].into_iter().find_map(|name| stream_bytes(&stg, name, GR_DOC_MAX))?;
    xls_words(&book, lost)
}

#[cfg(test)]
pub(crate) fn office_words(path: &str) -> Option<String> { office_words_lost(path, &mut false) }

/// How much of each Excel sheet find in files reads for numbers, dates and formula results.
pub(crate) const WORDS_ROWS: usize = 20_000;
pub(crate) const WORDS_COLS: usize = 60;
pub(crate) const WORDS_MAX: usize = 64 << 20; // past this much text of one workbook no further sheet is read

// The shared strings whole, a line each (xlsx_rows cuts them at CELL_MAX), then every sheet's other cells, hidden
// sheets too, a line for each row: given no strings, xlsx_rows leaves their cells empty, so no text counts twice.
// Last the words outside the cells (xlsx_extra), which F3 doesn't show. lost: as office_body's.
fn xlsx_words(path: &str, lost: &mut bool) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let es = zip_entries(&mut f)?;
    let mut read = |e: &ZipEntry| {
        let b = zip_read(&mut f, e, 32 << 20);
        *lost |= short_of(&b, e);
        b.map(|b| decode_text(&b)).unwrap_or_default()
    };
    let mut part = |name: &str| zip_find(&es, name).map(&mut read).unwrap_or_default();
    let mut out = xlsx_strings(&part("xl/sharedStrings.xml")).join("\n");
    let formats = xlsx_formats(&part("xl/styles.xml"), &part("xl/workbook.xml"));
    for e in &es {
        let name = e.name.to_ascii_lowercase();
        if !name.starts_with("xl/worksheets/") || !name.ends_with(".xml") {
            continue;
        }
        if out.len() > WORDS_MAX {
            break;
        }
        for mut row in xlsx_rows(&read(e), &[], &formats, WORDS_ROWS, WORDS_COLS).0 {
            row.retain(|c| !c.is_empty());
            if !row.is_empty() {
                out.push('\n');
                out += &row.join("\t");
            }
        }
    }
    for e in &es {
        if out.len() > WORDS_MAX {
            break;
        }
        for line in xlsx_extra(&e.name, || read(e)) {
            out.push('\n');
            out += &line;
        }
    }
    Some(out)
}

/// Word, Excel, PowerPoint and OpenDocument files as their words (the second best, when no preview handler).
fn office_text(path: &str, ext: &str) -> Option<Body> {
    office_body(path, ext, true, &mut false)
}

// lost: some of it couldn't be read (over a limit, damaged), for doc_text; the preview shows what there is.
fn office_body(path: &str, ext: &str, heads: bool, lost: &mut bool) -> Option<Body> {
    let mut f = std::fs::File::open(path).ok()?;
    let es = zip_entries(&mut f)?;
    let mut part = |name: &str| {
        let e = zip_find(&es, name)?;
        let b = zip_read(&mut f, e, 32 << 20);
        *lost |= short_of(&b, e);
        b.map(|b| decode_text(&b))
    };
    // tab-stop lists are settings, not tabs; a text box's Fallback repeats its Choice; OpenDocument keeps deleted
    // text (tracked changes) and comments among the body's own; Word keeps deleted runs, and moved ones in their old
    // place too. The first three would split the text and are read apart: an OpenDocument note, stored inside its
    // sentence, and the reading over a word (text:ruby-text, w:rt), stored next to it. The notes' own pass leaves off
    // the first, `guides` all three, as a note's words may have readings too
    let skip = ["text:note", "text:ruby-text", "w:rt", "w:tabs", "a:tabLst", "mc:Fallback", "w:del", "w:moveFrom", "text:tracked-changes", "table:tracked-changes", "office:annotation"];
    // w:ptab: what sets a header's left, middle and right apart
    let (tab, br) = (["w:tab", "w:ptab", "a:tab", "text:tab"], ["w:br", "a:br", "text:line-break"]);
    let text = |xml: String, t: &[&str], p: &[&str]| xml_text(&xml, t, p, &tab, &br, &skip);
    // those readings, a line for each paragraph with a space between them
    let guides = |xml: &str| -> String {
        if !xml.contains("<w:rt") && !xml.contains("<text:ruby-text") {
            return String::new(); // most files: no second pass
        }
        let rt = ["w:rt", "text:ruby-text"];
        let all = xml_text(xml, &rt, &["w:p", "text:p", "text:h"], &rt, &[], &skip[3..]);
        all.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ") + "\n").collect()
    };
    // The words of the SmartArt in the part `name`, which itself holds only links to them. unread: some couldn't be
    // read; it joins `lost` at the end, as `part` holds that until then.
    let mut unread = false;
    let mut smart_art = |part: &mut dyn FnMut(&str) -> Option<String>, name: &str, xml: &str| {
        let mut out = String::new();
        if !xml.contains("relIds") {
            return out; // most files: no .rels to read
        }
        let (dir, file) = name.rsplit_once('/').unwrap_or(("", name));
        let (paths, unsure) = diagram_parts(xml, &part(&format!("{dir}/_rels/{file}.rels")).unwrap_or_default(), dir);
        unread |= unsure;
        for path in paths {
            let Some(data) = part(&path) else {
                unread = true;
                continue;
            };
            for l in text(data, &["a:t"], &["a:p"]).lines().map(str::trim).filter(|l| !l.is_empty()) {
                out += l;
                out.push('\n');
            }
        }
        out
    };
    // a tab in front stays: a table's first row whose first cell is empty starts with one
    let trim = |s: &str| s.trim_end().trim_start_matches(|c: char| c != '\t' && c.is_whitespace()).to_string();
    let body = match ext {
        "docx" | "docm" | "dotx" => {
            let xml = part("word/document.xml")?;
            let art = smart_art(&mut part, "word/document.xml", &xml);
            let mut ruby = guides(&xml);
            // m:t: the words of an equation
            let mut out = text(xml, &["w:t", "m:t"], &["w:p"]);
            // a part's readings and its words
            let mut notes = |name: &str, paged: bool| {
                let mut xml = part(name).unwrap_or_default();
                if paged {
                    xml = no_auto_fields(&xml);
                }
                (guides(&xml), trim(&text(xml, &["w:t", "m:t"], &["w:p"])))
            };
            let (foot, end) = (notes("word/footnotes.xml", false), notes("word/endnotes.xml", false));
            let mut many = false;
            // the headers or footers, those repeated for each section once
            let mut pages = |kind: &str| {
                let files = word_pages(&es, kind);
                many |= files.len() > 300;
                let mut each = Vec::new();
                for name in files.iter().take(300) {
                    let got = notes(name, true);
                    if !each.contains(&got) {
                        each.push(got);
                    }
                }
                let (readings, words): (Vec<_>, Vec<_>) = each.into_iter().unzip();
                (readings.concat(), words.join("\n"))
            };
            let (top, bottom) = (pages("word/header"), pages("word/footer"));
            let said = notes("word/comments.xml", false);
            *lost |= many;
            // files of their own; the separator lines among the notes have no text and leave blank lines only
            let mut more = vec![(art, "SmartArt")];
            let labels = [tr("Footnotes", "각주"), tr("Endnotes", "미주"), tr("Headers", "머리글"), tr("Footers", "바닥글"), tr("Comments", "메모")];
            for ((readings, words), label) in [foot, end, top, bottom, said].into_iter().zip(labels) {
                ruby += &readings;
                more.push((words, label));
            }
            more.push((ruby, tr("Phonetic guides", "윗주")));
            add_parts(&mut out, &more, heads);
            out
        }
        "xlsx" | "xlsm" | "xltx" => {
            let strings = part("xl/sharedStrings.xml").map(|x| xlsx_strings(&x)).unwrap_or_default();
            let book = part("xl/workbook.xml").unwrap_or_default();
            let (sheet, note) = match xlsx_sheets(&book, &part("xl/_rels/workbook.xml.rels").unwrap_or_default()) {
                // one that can't be read, or none but hidden ones: no table, as another sheet would pass for the first
                Some(v) if v.first().is_none_or(|(path, _)| zip_find(&es, path).is_some()) => {
                    let (path, name) = v.first()?;
                    (part(path)?, sheet_note(name, v.len(), KO.load(Ordering::Relaxed)))
                }
                _ => {
                    let sheet = part("xl/worksheets/sheet1.xml").or_else(|| {
                        let first = es.iter().find(|e| e.name.starts_with("xl/worksheets/sheet") && e.name.ends_with(".xml"))?.name.clone();
                        part(&first)
                    })?;
                    (sheet, String::new())
                }
            };
            let formats = xlsx_formats(&part("xl/styles.xml").unwrap_or_default(), &book);
            let (rows, cut) = xlsx_rows(&sheet, &strings, &formats, 2000, 60);
            return Some(Body::Table { rows, cut, note });
        }
        "ods" => {
            let (rows, cut) = ods_rows(&part("content.xml")?, 2000, 60)?;
            return Some(Body::Table { rows, cut, note: String::new() });
        }
        "pptx" | "pptm" | "ppsx" | "potx" => {
            let deck = part("ppt/presentation.xml").unwrap_or_default();
            let slides: Vec<(usize, String)> = match pptx_slides(&deck, &part("ppt/_rels/presentation.xml.rels").unwrap_or_default()) {
                Some(v) if v.iter().all(|path| zip_find(&es, path).is_some()) => (1..).zip(v).collect(),
                // the order isn't known for sure: by the files' own numbers
                _ => {
                    let mut v: Vec<(usize, String)> = es
                        .iter()
                        .filter_map(|e| {
                            let n = e.name.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?.parse().ok()?;
                            Some((n, e.name.clone()))
                        })
                        .collect();
                    v.sort();
                    v
                }
            };
            let label = tr("Slide", "슬라이드");
            let noted = es.iter().any(|e| find_ci(&e.name, "ppt/notesSlides/") == Some(0)); // else no .rels to read
            let mut unread_notes = false; // apart from `unread`, which smart_art holds
            let mut notes = |part: &mut dyn FnMut(&str) -> Option<String>, name: &str| {
                let (dir, file) = name.rsplit_once('/')?;
                let link = notes_part(&part(&format!("{dir}/_rels/{file}.rels"))?, dir)?;
                let xml = link.and_then(|path| part(&path));
                unread_notes |= xml.is_none();
                Some(trim(&text(notes_own(&xml?), &["a:t", "m:t"], &["a:p"]))).filter(|t| !t.is_empty())
            };
            let mut out = String::new();
            for (n, name) in slides.iter().take(300) {
                let xml = part(name).unwrap_or_default();
                let art = smart_art(&mut part, name, &xml);
                let mut t = text(xml, &["a:t", "m:t"], &["a:p"]) + &art;
                if let Some(more) = noted.then(|| notes(&mut part, name)).flatten() {
                    t.truncate(t.trim_end().len());
                    if heads {
                        t += &format!("\n\n── {} ──", tr("Speaker notes", "발표자 노트"));
                    }
                    t.push('\n');
                    t += &more;
                }
                if heads {
                    out += &format!("── {label} {n} ──\n");
                }
                out += &format!("{}\n\n", trim(&t));
            }
            *lost |= slides.len() > 300 || unread_notes;
            out
        }
        _ => {
            let xml = part("content.xml")?;
            let p = ["text:p", "text:h"];
            // most files: no second pass
            let notes = if xml.contains("<text:note") { xml_text(&xml, &["text:note-body"], &p, &tab, &br, &skip[1..]) } else { String::new() };
            let ruby = guides(&xml);
            let mut out = text(xml, &p, &p);
            add_parts(&mut out, &[(notes, tr("Footnotes and endnotes", "각주·미주")), (ruby, tr("Phonetic guides", "윗주"))], heads);
            out
        }
    };
    *lost |= unread;
    Some(Body::Text { text: trim(&body), kind: TextKind::Plain, cut: false })
}

// A Word file's headers ("word/header") or footers in the ZIP, header10 after header2.
fn word_pages(es: &[ZipEntry], kind: &str) -> Vec<String> {
    let mut v: Vec<(u32, String)> = es
        .iter()
        .filter_map(|e| {
            let name = e.name.to_ascii_lowercase();
            let n = name.strip_prefix(kind)?.strip_suffix(".xml")?;
            let n = (!n.contains('/')).then(|| n.parse().unwrap_or(u32::MAX))?;
            Some((n, name))
        })
        .collect();
    v.sort();
    v.into_iter().map(|(_, name)| name).collect()
}

// Puts what is read apart from a document's body after it, each (words, head) without its blank lines; no words, no head.
fn add_parts(out: &mut String, parts: &[(String, &str)], heads: bool) {
    for (more, label) in parts {
        let mut lines = more.lines().map(str::trim).filter(|l| !l.is_empty()).peekable();
        if lines.peek().is_none() {
            continue;
        }
        out.truncate(out.trim_end().len());
        if heads {
            *out += &format!("\n\n── {label} ──");
        }
        for l in lines {
            out.push('\n');
            *out += l;
        }
    }
}

// zip_read gave less than the archive says the entry holds: over the limit, or damaged.
fn short_of(b: &Option<Vec<u8>>, e: &ZipEntry) -> bool {
    b.as_ref().is_none_or(|b| b.len() as u64 != e.size)
}

// The sections' text, none begun past `max` bytes of it, and whether that left any out. lost: as office_body's.
fn hwpx_text(f: &mut std::fs::File, es: &[ZipEntry], max: usize, lost: &mut bool) -> (String, bool) {
    let mut sections: Vec<&ZipEntry> = es
        .iter()
        .filter(|e| e.name.starts_with("Contents/section") && e.name.ends_with(".xml"))
        .collect();
    sections.sort_by_key(|e| {
        e.name
            .trim_start_matches("Contents/section")
            .trim_end_matches(".xml")
            .parse::<u32>()
            .unwrap_or(u32::MAX)
    });
    let mut out = String::new();
    let mut cut = false;
    for e in sections {
        if out.len() >= max {
            cut = true;
            break;
        }
        if e.size > 32 << 20 {
            cut = true;
        }
        let b = zip_read(f, e, 32 << 20);
        *lost |= short_of(&b, e);
        if let Some(b) = b {
            out.push_str(&hwpx_body(&decode_text(&b)));
        }
    }
    (out, cut)
}

// HWPX: retain the preview image, followed by the body of every section.
unsafe fn hwpx_preview(path: &str, req: &PeekReq) -> Option<Body> {
    let mut f = std::fs::File::open(path).ok()?;
    let es = zip_entries(&mut f)?;
    let pic = zip_find(&es, "Preview/PrvImage.png")
        .and_then(|e| zip_read(&mut f, e, 16 << 20))
        .and_then(|b| decode_pic(&b, req.w, req.h));
    let (mut out, mut cut) = hwpx_text(&mut f, &es, TEXT_MAX, &mut false);
    if out.trim().is_empty() {
        out = zip_find(&es, "Preview/PrvText.txt")
            .and_then(|e| zip_read(&mut f, e, TEXT_MAX))
            .map(|b| decode_text(&b))
            .unwrap_or_default();
    }
    limit_document(&mut out, &mut cut);
    if pic.is_none() && out.is_empty() {
        None
    } else {
        Some(Body::Document {
            pic,
            text: out,
            cut,
        })
    }
}

fn limit_document(out: &mut String, cut: &mut bool) {
    if out.len() > TEXT_MAX {
        let mut n = TEXT_MAX;
        while !out.is_char_boundary(n) {
            n -= 1;
        }
        out.truncate(n);
        *cut = true;
    }
}

struct Hwp {
    // 1 compressed; 2 password: no body read; 4 distribution-only (no copying or printing, but it opens without a
    // password): `text` is for finding only, not to be shown whole or compared. None: no header
    flags: Option<u32>,
    pic: Option<Vec<u8>>,
    short: Option<String>, // PrvText: only the document's first lines
    text: String,          // the body, no section begun past `max` bytes of it
    cut: bool,
    lost: bool, // as office_body's
}

// HWP5: OLE streams are read through the existing Windows structured storage API.
pub(crate) unsafe fn hwp_open(path: &str) -> Option<IStorage> {
    let name = HSTRING::from(path);
    for mode in [
        STGM_READ | STGM_SHARE_DENY_WRITE,
        STGM_READ | STGM_SHARE_DENY_NONE | STGM_TRANSACTED,
    ] {
        let mut p: *mut std::ffi::c_void = std::ptr::null_mut();
        if StgOpenStorageEx(
            &name,
            mode,
            STGFMT_STORAGE,
            0,
            None,
            None,
            &IStorage::IID,
            &mut p,
        )
        .is_ok()
            && !p.is_null()
        {
            return Some(IStorage::from_raw(p));
        }
    }
    None
}

unsafe fn hwp_read(path: &str, max: usize) -> Option<Hwp> {
    let stg = hwp_open(path)?;
    let lost = Cell::new(false);
    let read = |storage: &IStorage, s: &str| -> Option<Vec<u8>> {
        let st = storage
            .OpenStream(&HSTRING::from(s), None, STGM_READ | STGM_SHARE_EXCLUSIVE, 0)
            .inspect_err(|e| lost.set(lost.get() || e.code() != STG_E_FILENOTFOUND))
            .ok()?;
        let mut out = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut n = 0u32;
            let r = st.Read(buf.as_mut_ptr() as _, buf.len() as u32, Some(&mut n));
            if r.is_err() || n == 0 || out.len() >= 16 << 20 {
                lost.set(lost.get() || r.is_err() || n != 0 || out.is_empty());
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
        (!out.is_empty()).then_some(out)
    };
    let pic = read(&stg, "PrvImage");
    let short = read(&stg, "PrvText").map(|b| utf16(&b, false).trim_end_matches('\0').to_string());
    let flags = read(&stg, "FileHeader")
        .filter(|b| b.len() >= 40)
        .map(|b| u32::from_le_bytes(b[36..40].try_into().unwrap()));
    lost.set(false); // from here on, the body's own
    let mut out = String::new();
    let mut cut = false;
    if let Some(flags) = flags.filter(|f| f & 2 == 0) {
        let locked = flags & 4 != 0;
        if let Ok(body) = stg.OpenStorage(
            &HSTRING::from(if locked { "ViewText" } else { "BodyText" }),
            None,
            STGM_READ | STGM_SHARE_EXCLUSIVE,
            std::ptr::null(),
            0,
        ) {
            for n in 0..1000 {
                if out.len() >= max {
                    cut = true;
                    break;
                }
                let Some(mut data) = read(&body, &format!("Section{n}")) else {
                    break;
                };
                if locked {
                    // decrypted, it is always shorter: the limit never cuts a good one
                    let Ok(v) = rhwp::parser::crypto::decrypt_viewtext_section_limited(&data, false, data.len()) else {
                        lost.set(true);
                        break;
                    };
                    data = v;
                }
                let data = if flags & 1 != 0 {
                    match miniz_oxide::inflate::decompress_to_vec_with_limit(&data, 32 << 20) {
                        Ok(v) => v,
                        Err(e) if !e.output.is_empty() => {
                            cut = true;
                            e.output
                        }
                        Err(_) => {
                            lost.set(true);
                            break;
                        }
                    }
                } else {
                    data
                };
                out.push_str(&hwp5_body(&data));
            }
        } else {
            lost.set(true);
        }
    }
    Some(Hwp { flags, pic, short, text: out, cut, lost: lost.get() })
}

unsafe fn hwp_preview(path: &str, req: &PeekReq) -> Option<Body> {
    let Hwp { flags, pic, short, text: mut out, mut cut, .. } = hwp_read(path, TEXT_MAX)?;
    let pic = pic.and_then(|b| decode_pic(&b, req.w, req.h));
    if flags.is_none_or(|f| f & 6 != 0) {
        if let Some(p) = pic {
            return Some(Body::Pic(p));
        }
        return short.map(|text| Body::Text { text, kind: TextKind::Plain, cut: false });
    }
    if out.trim().is_empty() {
        out = short.unwrap_or_default();
    }
    limit_document(&mut out, &mut cut);
    if pic.is_none() && out.is_empty() {
        None
    } else {
        Some(Body::Document {
            pic,
            text: out,
            cut,
        })
    }
}

// ---------- an Outlook mail saved as a file (.msg): an OLE file with a stream for each of its texts ----------

const MSG_PROPS: &str = "__properties_version1.0"; // its numbers and dates, 16 bytes each, after a head
const MSG_INSIDE: &str = "__substg1.0_3701000D"; // in an attachment that is a mail: that mail

/// An Outlook .msg as an .eml's parts, for F3 and find in files. None: an OLE file, but no mail. Err: it can't be read.
/// lost: part of it couldn't be. Of its attachments only mails are read, not files. Needs COM on the calling thread.
pub(crate) unsafe fn msg_read(path: &str, lost: &mut bool) -> std::result::Result<Option<Eml>, ()> {
    let mut files = Vec::new();
    let mail = msg_mail(&hwp_open(path).ok_or(())?, 0, &mut files, lost)?;
    Ok(mail.map(|(head, body)| Eml { mail: true, head, files, body }))
}

// One mail, `depth` mails deep: its head, and its body with the mails attached to it after that, as mime_body has them.
unsafe fn msg_mail(stg: &IStorage, depth: u32, files: &mut Vec<String>, lost: &mut bool) -> std::result::Result<Option<(MailHead, String)>, ()> {
    let props = match stream_read(stg, MSG_PROPS, GR_DOC_MAX) {
        Ok(b) => b,
        Err(e) if e.code() == STG_E_FILENOTFOUND => return Ok(None),
        Err(_) => return Err(()),
    };
    let prop = |tag| msg_prop(&props, if depth == 0 { 32 } else { 24 }, tag);
    let cps = [0x3FFD_0003, 0x3FDE_0003].map(|tag| prop(tag).unwrap_or(0) as u32);
    let text = |tag, lost: &mut bool| msg_text(stg, tag, cps, lost);
    let (mut to, mut cc) = (Vec::new(), Vec::new());
    for s in msg_parts(stg, "__recip_version1.0_#", lost) {
        let kind = stream_bytes(&s, MSG_PROPS, GR_DOC_MAX).and_then(|b| msg_prop(&b, 8, 0x0C15_0003)).unwrap_or(1);
        let list = match kind & 0xF {
            1 => &mut to,
            2 => &mut cc,
            _ => continue, // Bcc: an .eml's isn't read either
        };
        list.push(mail_who(msg_text(&s, 0x3001, cps, lost), msg_address(&s, [0x39FE, 0x3003], cps, lost)));
    }
    // no such recipient: the names the mail itself has, without addresses
    let to = if to.is_empty() { text(0x0E04, lost) } else { to.join(", ") };
    let cc = if cc.is_empty() { text(0x0E03, lost) } else { cc.join(", ") };
    let from = mail_who(text(0x0C1A, lost), msg_address(stg, [0x5D01, 0x0C1F], cps, lost));
    let date = [0x0039_0040, 0x0E06_0040].into_iter().find_map(|tag| when_ft(prop(tag)?)).unwrap_or_default();
    let head = MAIL_HEAD.into_iter().zip([text(0x0037, lost), from, to, cc, date]).filter(|(_, v)| !v.is_empty());
    let head = head.map(|((en, ko), v)| (en, ko, v)).collect();
    let mut body = vec![text(0x1000, lost)];
    if body[0].is_empty() {
        body[0] = html_text(&text(0x1013, lost)).trim_end().to_string();
    }
    for s in msg_parts(stg, "__attach_version1.0_#", lost) {
        // long name, 8.3 name, title
        files.push([0x3707, 0x3704, 0x3001].into_iter().map(|tag| msg_text(&s, tag, cps, lost)).find(|n| !n.is_empty()).unwrap_or_default());
        if depth >= MIME_DEPTH {
            continue;
        }
        match open_storage(&s, MSG_INSIDE).map(|s| msg_mail(&s, depth + 1, files, lost)) {
            Ok(Ok(mail)) => body.extend(mail.and_then(|(head, text)| mail_inside(head, Some(text).filter(|t| !t.is_empty())))),
            Ok(Err(())) => *lost = true,
            Err(e) => *lost |= e.code() != STG_E_FILENOTFOUND,
        }
    }
    body.retain(|t| !t.is_empty());
    Ok(Some((head, body.join("\n\n"))))
}

unsafe fn open_storage(stg: &IStorage, name: &str) -> Result<IStorage> {
    stg.OpenStorage(&HSTRING::from(name), None, STGM_READ | STGM_SHARE_EXCLUSIVE, std::ptr::null(), 0)
}

// A mail's recipients or attachments: the storages whose names start with `kind`, in order.
unsafe fn msg_parts(stg: &IStorage, kind: &str, lost: &mut bool) -> Vec<IStorage> {
    let names = stored_names(stg, STGTY_STORAGE);
    *lost |= names.is_none();
    let mut out = Vec::new();
    for name in names.unwrap_or_default().iter().filter(|n| find_ci(n, kind) == Some(0)) {
        match open_storage(stg, name) {
            Ok(s) => out.push(s),
            Err(_) => *lost = true,
        }
    }
    out
}

// A number or date from a properties stream with a head of `skip` bytes. tag: the property's number and type.
fn msg_prop(props: &[u8], skip: usize, tag: u32) -> Option<u64> {
    let p = props.get(skip..)?.chunks_exact(16).find(|p| p[..4] == tag.to_le_bytes())?;
    Some(u64::from_le_bytes(p[8..].try_into().ok()?))
}

// A property that is text, "" when there is none: in UTF-16, or in the code page of the mail's texts or HTML (`cps`).
unsafe fn msg_text(stg: &IStorage, tag: u16, cps: [u32; 2], lost: &mut bool) -> String {
    for (kind, cp) in [("001F", None), ("001E", Some(cps[0])), ("0102", Some(cps[1]))] {
        match stream_read(stg, &format!("__substg1.0_{tag:04X}{kind}"), GR_DOC_MAX) {
            Ok(b) => {
                let text = cp.map_or_else(|| utf16(&b, false), |cp| cp_text(&b, cp));
                let text = text.trim_end_matches(|c: char| c == '\0' || c.is_whitespace());
                if !text.is_empty() {
                    return text.to_string();
                }
            }
            Err(e) => *lost |= e.code() != STG_E_FILENOTFOUND,
        }
    }
    String::new()
}

// The first of `tags` that is a mail address: inside a company one can be Exchange's own "/O=…/CN=…".
unsafe fn msg_address(stg: &IStorage, tags: [u16; 2], cps: [u32; 2], lost: &mut bool) -> String {
    tags.into_iter().map(|tag| msg_text(stg, tag, cps, lost)).find(|a| a.contains('@')).unwrap_or_default()
}

fn mail_who(name: String, address: String) -> String {
    if name.is_empty() {
        address
    } else if name.contains(&address) {
        name // no address, or the name is one
    } else {
        format!("{name} <{address}>")
    }
}

// ---------- a file's whole text, to compare two versions (doccmp.rs) ----------

/// How much text of one file is compared, and of one HWP / HWPX searched (office_words).
const COMPARE_MAX: usize = 4 << 20;

/// Files doc_text reads, by the name alone (Excel is left out: only its first sheet is read here).
pub(crate) fn has_doc_text(path: &str) -> bool {
    let e = ext_of(path);
    let e = e.as_str();
    matches!(e, "hwp" | "hwpx" | "docx" | "docm" | "pptx" | "pptm" | "md" | "csv" | "tsv") || PLAIN.contains(&e) || CODE.contains(&e)
}

/// The text and whether only part of it was read, else why not. Never the short preview text (PrvText) in the
/// body's place: two documents alike there may differ further on.
pub(crate) unsafe fn doc_text(path: &str) -> std::result::Result<(String, bool), &'static str> {
    use std::os::windows::fs::MetadataExt;
    let unread = tr("it can't be read", "읽을 수 없음");
    let m = std::fs::metadata(path).ok().filter(|m| m.is_file()).ok_or(unread)?;
    if held_cloud_only(m.file_attributes()) {
        return Err(tr("online-only, not downloaded", "온라인 전용이라 내려받지 않음"));
    }
    let e = ext_of(path);
    if !matches!(e.as_str(), "hwp" | "hwpx" | "docx" | "docm" | "pptx" | "pptm") {
        let (b, cut) = read_head(path, COMPARE_MAX).ok_or(unread)?;
        return if looks_text(&b) { Ok((decode_text(&b), cut)) } else { Err(tr("not a text file", "텍스트 파일이 아님")) };
    }
    if m.len() > HEAVY_MAX {
        return Err(tr("larger than 10 MB", "10MB보다 큼"));
    }
    let mut lost = false;
    let (text, cut) = match e.as_str() {
        "hwp" => {
            let h = hwp_read(path, COMPARE_MAX).ok_or(unread)?;
            if h.flags.ok_or(unread)? & 6 != 0 {
                return Err(tr("password-protected or distribution-only", "암호가 걸렸거나 배포용 문서"));
            }
            (h.text, h.cut || h.lost)
        }
        "hwpx" => {
            let mut f = std::fs::File::open(path).map_err(|_| unread)?;
            let es = zip_entries(&mut f).ok_or(unread)?;
            hwpx_text(&mut f, &es, COMPARE_MAX, &mut lost)
        }
        _ => match office_body(path, &e, false, &mut lost) {
            Some(Body::Text { text, .. }) => (text, false),
            _ => return Err(unread),
        },
    };
    if text.trim().is_empty() {
        return Err(tr("no text found in its body", "본문에서 글을 찾지 못함"));
    }
    Ok((text, cut || lost))
}

// ---------- cards: the facts, with the big icon ----------

pub(crate) fn when(t: std::io::Result<std::time::SystemTime>) -> Option<String> {
    let t = t.ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    when_ft((t.as_secs() + 11_644_473_600) * 10_000_000 + t.subsec_nanos() as u64 / 100)
}

// A FILETIME (100 ns since 1601, UTC) as local "2026-10-23 10:27"; 0 or not convertible = not known.
fn when_ft(ft: u64) -> Option<String> {
    if ft == 0 {
        return None;
    }
    let d = local_date(ft);
    (d != [0; 6]).then(|| date_min(d))
}

/// 30360942 -> "30,360,942"
pub(crate) fn group_digits(n: u64) -> String {
    group_commas(&n.to_string())
}

/// group_digits for digits already written, leading zeros and all.
pub(crate) fn group_commas(s: &str) -> String {
    let mut out = String::new();
    for (k, c) in s.chars().enumerate() {
        if k > 0 && (s.len() - k) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

// Media and document properties Windows knows, in the shell's own wording ("3:25", "320kbps").
unsafe fn props(path: &str) -> Vec<(String, String)> {
    let Ok(ps) = SHGetPropertyStoreFromParsingName::<_, _, IPropertyStore>(&HSTRING::from(path), None, GPS_DEFAULT) else { return Vec::new() };
    let keys: [(&str, &str, PROPERTYKEY); 8] = [
        ("Title", "제목", PKEY_Title),
        ("Artist", "음악가", PKEY_Music_Artist),
        ("Album", "앨범", PKEY_Music_AlbumTitle),
        ("Length", "길이", PKEY_Media_Duration),
        ("Bit rate", "비트 전송률", PKEY_Audio_EncodingBitrate),
        ("Dimensions", "크기(픽셀)", PKEY_Image_Dimensions),
        ("Author", "만든 이", PKEY_Author),
        ("Pages", "페이지", PKEY_Document_PageCount),
    ];
    let mut out = Vec::new();
    for (en, ko, k) in keys {
        let Ok(v) = ps.GetValue(&k) else { continue };
        if let Ok(s) = PSFormatForDisplayAlloc(&k, &v, PDFF_DEFAULT) {
            let s = pwstr(s);
            if !s.trim().is_empty() {
                out.push((tr(en, ko).to_string(), s));
            }
        }
    }
    out
}

pub(crate) unsafe fn card(path: &str, extra: &[(String, String)]) -> Body {
    // a real thumbnail (album art, a document's first page) may be larger; an icon comes at the size it is drawn
    let dpi = GetDpiForSystem() as i32;
    let (thumb, icon) = (160 * dpi / 96, 96 * dpi / 96);
    let icon = shell_pic(path, thumb, thumb, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY).or_else(|| shell_pic(path, icon, icon, SIIGBF_ICONONLY));
    // the header line already gives type, size and date: the card has the rest
    let mut rows: Vec<(String, String)> = extra.to_vec();
    rows.extend(props(path));
    if let Ok(m) = std::fs::metadata(path) {
        rows.push((tr("Size", "크기").into(), format!("{} B", group_digits(m.len()))));
        if let Some(t) = when(m.created()) {
            rows.push((tr("Created", "만든 날짜").into(), t));
        }
    }
    if let Some(dir) = Path::new(path).parent() {
        rows.push((tr("Folder", "위치").into(), dir.display().to_string()));
    }
    Body::Card { icon, rows }
}

fn url_card(path: &str) -> Option<Body> {
    let (b, _) = read_head(path, 64 * 1024)?;
    let text = decode_text(&b);
    let url = text.lines().find_map(|l| l.trim().strip_prefix("URL=").map(str::to_string))?;
    Some(unsafe { card(path, &[("URL".into(), url)]) })
}

unsafe fn lnk_card(path: &str) -> Body {
    let mut rows = Vec::new();
    let link: Result<IShellLinkW> = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER);
    if let Ok(link) = link {
        if link.cast::<IPersistFile>().and_then(|pf| pf.Load(&HSTRING::from(path), STGM_READ)).is_ok() {
            let mut buf = [0u16; 1024];
            let s = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]);
            if link.GetPath(&mut buf, std::ptr::null_mut(), 0).is_ok() && buf[0] != 0 {
                rows.push((tr("Target", "대상").into(), s(&buf)));
            }
            buf[0] = 0;
            if link.GetArguments(&mut buf).is_ok() && buf[0] != 0 {
                rows.push((tr("Arguments", "인수").into(), s(&buf)));
            }
            buf[0] = 0;
            if link.GetWorkingDirectory(&mut buf).is_ok() && buf[0] != 0 {
                rows.push((tr("Start in", "시작 위치").into(), s(&buf)));
            }
            buf[0] = 0;
            if link.GetDescription(&mut buf).is_ok() && buf[0] != 0 {
                rows.push((tr("Comment", "설명").into(), s(&buf)));
            }
        }
    }
    card(path, &rows)
}

/// FileDescription, ProductName, CompanyName, FileVersion of a program, in its first language.
pub(crate) unsafe fn version_rows(path: &str) -> Vec<(String, String)> {
    let name = HSTRING::from(path);
    let n = GetFileVersionInfoSizeW(&name, None);
    if n == 0 {
        return Vec::new();
    }
    let mut data = vec![0u8; n as usize];
    if GetFileVersionInfoW(&name, None, n, data.as_mut_ptr() as _).is_err() {
        return Vec::new();
    }
    let query = |sub: &str| -> Option<(*const u8, u32)> {
        let mut p: *mut std::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        VerQueryValueW(data.as_ptr() as _, &HSTRING::from(sub), &mut p, &mut len).as_bool().then_some((p as *const u8, len))
    };
    let lang = match query("\\VarFileInfo\\Translation") {
        Some((p, len)) if len >= 4 => {
            let w = std::slice::from_raw_parts(p as *const u16, 2);
            format!("{:04x}{:04x}", w[0], w[1])
        }
        _ => "040904b0".into(),
    };
    let mut rows = Vec::new();
    for (key, en, ko) in [
        ("FileDescription", "Description", "설명"),
        ("ProductName", "Product", "제품"),
        ("CompanyName", "Company", "회사"),
        ("FileVersion", "Version", "버전"),
    ] {
        if let Some((p, len)) = query(&format!("\\StringFileInfo\\{lang}\\{key}")).filter(|(_, l)| *l > 1) {
            let v = String::from_utf16_lossy(std::slice::from_raw_parts(p as *const u16, len as usize - 1));
            if !v.trim().is_empty() {
                rows.push((tr(en, ko).to_string(), v.trim().to_string()));
            }
        }
    }
    rows
}

#[cfg(test)]
pub(crate) use tests::ole_file;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::zip_bytes;

    // An OLE file of these streams, "storage/stream" in a storage. Needs COM on this thread.
    pub(crate) fn ole_file(path: &Path, streams: &[(&str, Vec<u8>)]) {
        use windows::Win32::System::Com::StructuredStorage::StgCreateStorageEx;
        let mode = STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE;
        fn fill(stg: &IStorage, mode: STGM, streams: &[(&str, &[u8])]) {
            let mut dirs = std::collections::BTreeMap::<&str, Vec<(&str, &[u8])>>::new();
            for &(name, b) in streams {
                match name.split_once('/') {
                    Some((dir, name)) => dirs.entry(dir).or_default().push((name, b)),
                    None => unsafe {
                        let st = stg.CreateStream(&HSTRING::from(name), mode, 0, 0).unwrap();
                        st.Write(b.as_ptr() as _, b.len() as u32, None).ok().unwrap();
                    },
                }
            }
            for (dir, streams) in dirs {
                fill(&unsafe { stg.CreateStorage(&HSTRING::from(dir), mode, 0, 0) }.unwrap(), mode, &streams);
            }
        }
        let mut p: *mut std::ffi::c_void = std::ptr::null_mut();
        let stg = unsafe {
            StgCreateStorageEx(&HSTRING::from(path), mode, STGFMT_STORAGE, 0, None, None, &IStorage::IID, &mut p).unwrap();
            IStorage::from_raw(p)
        };
        fill(&stg, mode, &streams.iter().map(|(n, b)| (*n, &b[..])).collect::<Vec<_>>());
    }

    // Outlook's .msg: in Unicode and in a code page, its people, attachments' names and the mails attached to it.
    #[test]
    fn outlook_mail() {
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let path = std::env::temp_dir().join(format!("grids_mail_{}.msg", std::process::id()));
        let read = || {
            let mut lost = false;
            let got = unsafe { msg_read(path.to_str().unwrap(), &mut lost) };
            let _ = std::fs::remove_file(&path);
            (got, lost)
        };
        let ole = |streams: &[(String, Vec<u8>)]| {
            ole_file(&path, &streams.iter().map(|(n, b)| (n.as_str(), b.clone())).collect::<Vec<_>>());
            let (got, lost) = read();
            assert!(!lost, "a text a mail doesn't have isn't one that can't be read");
            got.unwrap()
        };
        let words = |streams: &[(String, Vec<u8>)]| ole(streams).and_then(bare_mail).unwrap();
        let wide = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let props = |head: usize, all: &[(u32, u64)]| {
            let mut b = vec![0u8; head];
            for (tag, v) in all {
                b.extend([&tag.to_le_bytes()[..], &[6, 0, 0, 0], &v.to_le_bytes()].concat());
            }
            b
        };
        let (sent, came) = (134_129_520_000_000_000u64, 134_285_904_000_000_000);
        let (a, b, c) = ("__attach_version1.0_#00000000", "__attach_version1.0_#00000001", "__attach_version1.0_#0000000A");
        let (to, cc, bcc) = ("__recip_version1.0_#00000000", "__recip_version1.0_#00000001", "__recip_version1.0_#00000002");
        let at = |dir: &str, name: &str| format!("{dir}/{name}");
        let inner = |name: &str| format!("{b}/{MSG_INSIDE}/{name}");
        let all = [
            (MSG_PROPS.into(), props(32, &[(0x0E06_0040, came), (0x0039_0040, sent)])),
            ("__substg1.0_0037001F".into(), wide("견적 요청")),
            ("__substg1.0_0C1A001F".into(), wide("김하나")),
            ("__substg1.0_0C1F001F".into(), wide("hana@corp.kr")),
            ("__substg1.0_0E04001F".into(), wide("이두리")),
            ("__substg1.0_1000001F".into(), wide("첫 줄\r\n바늘\r\n\0")),
            ("__substg1.0_10130102".into(), b"<p>html</p>".to_vec()),
            (at(to, MSG_PROPS), props(8, &[(0x0C15_0003, 1)])),
            (at(to, "__substg1.0_3001001F"), wide("이두리")),
            (at(to, "__substg1.0_39FE001F"), wide("duri@b.kr")),
            (at(to, "__substg1.0_3003001F"), wide("/O=CORP/CN=DURI")), // Exchange's own, no address
            (at(cc, MSG_PROPS), props(8, &[(0x0C15_0003, 2)])),
            (at(cc, "__substg1.0_3001001F"), wide("cc@b.kr")),
            (at(cc, "__substg1.0_3003001F"), wide("cc@b.kr")),
            (at(bcc, MSG_PROPS), props(8, &[(0x0C15_0003, 3)])),
            (at(bcc, "__substg1.0_3001001F"), wide("숨은 사람")),
            (at(c, "__substg1.0_3704001F"), wide("SHORT~1.PDF")),
            (at(a, "__substg1.0_3704001F"), wide("LONG~1.PDF")),
            (at(a, "__substg1.0_3707001F"), wide("긴 이름.pdf")),
            (at(a, "__substg1.0_37010102"), b"what is in the file".to_vec()),
            (at(b, "__substg1.0_3001001F"), wide("전달")),
            (inner(MSG_PROPS), props(24, &[(0x0039_0040, came)])),
            (inner("__substg1.0_0037001F"), wide("원래 제목")),
            (inner("__substg1.0_1000001F"), wide("원래 글")),
            (inner("__attach_version1.0_#00000000/__substg1.0_3707001F"), wide("안.txt")),
        ];
        let (sent, came) = (when_ft(sent).unwrap(), when_ft(came).unwrap());
        let body = format!("첫 줄\r\n바늘\n\n────────\n원래 제목\n{came}\n\n원래 글");
        assert_eq!(words(&all), format!("견적 요청\n김하나 <hana@corp.kr>\n이두리 <duri@b.kr>\ncc@b.kr\n{sent}\n긴 이름.pdf\n전달\n안.txt\nSHORT~1.PDF\n{body}"));
        assert_eq!(
            mail_text(ole(&all).unwrap(), true),
            format!("제목: 견적 요청\n보낸 사람: 김하나 <hana@corp.kr>\n받는 사람: 이두리 <duri@b.kr>\n참조: cc@b.kr\n날짜: {sent}\n첨부: 긴 이름.pdf, 전달, 안.txt, SHORT~1.PDF\n\n{body}")
        );
        // an old one in CP949 whose HTML is UTF-8, as its numbers say; only the names of whom it went to
        let old = [
            (MSG_PROPS.into(), props(32, &[(0x3FFD_0003, 949), (0x3FDE_0003, 65001)])),
            ("__substg1.0_0037001E".into(), b"\xB9\xD9\xB4\xC3".to_vec()),
            ("__substg1.0_0E04001E".into(), b"\xB0\xA1\xB3\xAA".to_vec()),
            ("__substg1.0_10130102".into(), "<html><body><p>첫 <b>줄</b></p></body></html>".as_bytes().to_vec()),
        ];
        assert_eq!(words(&old), "바늘\n가나\n첫 줄");
        assert_eq!(words(&[(MSG_PROPS.into(), props(32, &[])), ("__substg1.0_1013001F".into(), wide("<p>본문</p>"))]), "본문");
        // mails in mails, as deep as an .eml's
        let deep = |n: usize| {
            let dir = |k: usize| format!("{a}/{MSG_INSIDE}/").repeat(k);
            let mut all: Vec<(String, Vec<u8>)> = (0..=n).map(|k| (dir(k) + MSG_PROPS, props(32, &[]))).collect();
            all.push((dir(n) + "__substg1.0_1000001F", wide("deep")));
            words(&all).contains("deep")
        };
        assert!(deep(MIME_DEPTH as usize) && !deep(MIME_DEPTH as usize + 1));
        // an OLE file that is no mail; a text; one cut short
        assert!(ole(&[("WordDocument".into(), b"x".to_vec())]).is_none());
        for b in [&b"Subject: x"[..], &OLE_MAGIC] {
            std::fs::write(&path, b).unwrap();
            assert!(read().0.is_err());
        }
        if com { unsafe { CoUninitialize() } }
    }

    // Rows of pixels, one letter each ('.' = see-through), laid on a 3 x 1 canvas.
    #[test]
    fn gif_frames_lay_over_each_other() {
        let pix = |s: &str| Pix { w: s.len() as i32, h: 1, bgra: s.bytes().flat_map(|c| if c == b'.' { [0; 4] } else { [c, c, c, 255] }).collect() };
        let mut c = GifCanvas::new(3, 1);
        let mut add = |s: &str, x: i32, disposal: u16| {
            c.add(&pix(s), x, 0, disposal);
            c.px.chunks_exact(4).map(|p| if p[3] == 0 { '.' } else { p[0] as char }).collect::<String>()
        };
        assert_eq!(add("ab", 0, 3), "ab."); // the first frame's "restore": back to nothing
        assert_eq!(add("..c", 0, 1), "..c");
        assert_eq!(add("ab", 0, 0), "abc"); // disposal 0 / 1: what is there stays
        assert_eq!(add("x.z", 0, 1), "xbz"); // under see-through pixels too
        assert_eq!(add("q", 1, 2), "xqz");
        assert_eq!(add("..", 0, 0), "x.z"); // only the last frame's part was emptied
        assert_eq!(add("rrrr", 1, 3), "xrr"); // cut at the edge
        assert_eq!(add("s", 0, 2), "s.z"); // the canvas before r is back
        assert_eq!(add("t", 9, 2), "..z"); // wholly outside
        assert_eq!(add(".", 0, 1), "..z");
    }

    #[test]
    fn gif_delays_as_browsers_do() {
        for (v, ms) in [(0, 100), (1, 100), (2, 20), (10, 100), (u16::MAX, 655_350)] {
            assert_eq!(gif_delay(v), Duration::from_millis(ms), "{v}");
        }
    }

    // 2 x 1: a red pixel on the left, then a blue one on the right.
    #[test]
    fn gif_plays_through_wic() {
        let mut b = b"GIF89a\x02\0\x01\0\x80\0\0\xff\0\0\0\0\xff".to_vec();
        for (x, delay, code) in [(0u8, 0u8, 0x44u8), (1, 5, 0x4c)] {
            b.extend([0x21, 0xf9, 4, 1 << 2, delay, 0, 0, 0]); // disposal 1
            b.extend([0x2c, x, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, code, 1, 0]);
        }
        b.push(0x3b);
        unsafe {
            _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            assert!(Gif::new(b.clone(), (1, 9)).is_none(), "another shape than the picture shown");
            let mut g = Gif::new(b, (2, 1)).expect("two frames");
            let (red, blue) = ([0u8, 0, 255, 255], [255u8, 0, 0, 255]);
            for _ in 0..2 {
                let (p, t) = g.step().unwrap();
                assert_eq!((p.bgra, t.as_millis()), ([red, [0; 4]].concat(), 100));
                let (p, t) = g.step().unwrap();
                assert_eq!((p.bgra, t.as_millis()), ([red, blue].concat(), 50));
            }
        }
    }

    // F3's dates come from the same conversion as Explorer's list and the table copy (compared function to
    // function, so it holds in any time zone the tests run in).
    #[test]
    fn preview_dates_match_the_shared_conversion() {
        assert_eq!(when_ft(0), None);
        assert_eq!(when_ft(u64::MAX), None);
        for ft in [134_129_520_000_000_000u64, 134_285_904_000_000_000] {
            // 2026-01-15 and 2026-07-15 12:00 UTC: one in each season
            assert_eq!(when_ft(ft), Some(date_min(local_date(ft))));
        }
    }

    // Every CODE extension's colouring takes any line, whatever the one before left open, and cuts it between characters.
    #[test]
    fn code_colours_any_line() {
        use crate::syntax::{spans, State};
        let lines = [
            "한글 \"글😀\\", "'가'나 /* 다", "\\한 `라 <!-- 😀", "", "<태그 a='", "[구역] ; # -- :: //", "- 이름: '값' = 1", "\"\"\" */ --> ` ]] #> 끝", "@#$%", "'\\", "</>",
        ];
        for e in CODE {
            let mut state = State::Code;
            for l in lines.iter().chain(lines.iter().rev()) {
                let (got, next) = spans(lang_of(e), l, state);
                state = next;
                let mut at = 0;
                for (r, _) in got {
                    assert!(at <= r.start && l.get(r.clone()).is_some_and(|t| !t.is_empty()), "{e}: {r:?} in {l:?}");
                    at = r.end;
                }
            }
        }
        // these have marks of their own, not a near group's
        for e in ["vb", "vbs", "tex", "asm", "php", "vue", "diff", "sln"] {
            assert_eq!(lang_of(e), Lang::None, "{e}");
        }
    }

    const TABLES: &[(&str, &[&str])] = &[
        ("PICS", PICS),
        ("VIDEOS", VIDEOS),
        ("AUDIO", AUDIO),
        ("HANDLED", HANDLED),
        ("CODE", CODE),
        ("PLAIN", PLAIN),
        ("ZIPS", ZIPS),
        ("OFFICE_ZIP", OFFICE_ZIP),
        ("PROGRAMS", PROGRAMS),
    ];

    // What F3 tries for each kind of file, in order. The extension comes from the file name the way content_of
    // takes it: ".gitignore" stays ".gitignore", so it is no CODE entry and goes on to the plain-text fallback.
    #[test]
    fn preview_plan_by_extension() {
        let plan = |thumb, audio, heavy, handler, reader, text_fallback| Plan { thumb, audio, heavy, handler, reader, text_fallback };
        let shown = |thumb| plan(thumb, false, false, Handler::No, Reader::None, true);
        let read = |reader| plan(None, false, false, Handler::No, reader, true);
        let office = |reader| plan(None, false, true, Handler::First, reader, true);
        let want = [
            ("a.jpg", shown(Some(Thumb::Fit))),
            ("a.HEIC", shown(Some(Thumb::Fit))),
            ("a.mp4", shown(Some(Thumb::Only))),
            // a video's thumbnail first; none (TypeScript) goes on to the code reader
            ("a.ts", plan(Some(Thumb::Only), false, false, Handler::No, Reader::Code, true)),
            ("a.mp3", plan(None, true, false, Handler::No, Reader::None, true)),
            ("a.pdf", plan(None, false, true, Handler::After, Reader::Pdf, true)),
            ("a.docx", office(Reader::Office)),
            ("a.xlsm", office(Reader::Office)),
            ("a.xltx", office(Reader::Office)),
            ("a.potx", office(Reader::Office)),
            ("a.xlsb", office(Reader::None)),
            ("a.html", office(Reader::Html)),
            ("a.xhtml", read(Reader::Html)),
            ("a.eml", plan(None, false, true, Handler::No, Reader::Eml, true)),
            ("a.msg", office(Reader::Msg)),
            ("a.csv", read(Reader::Table)),
            ("a.tsv", read(Reader::Table)),
            ("a.md", read(Reader::Markdown)),
            ("a.txt", read(Reader::Plain)),
            ("a.rs", read(Reader::Code)),
            ("a.svg", read(Reader::Svg)),
            (r"C:\src\Makefile", read(Reader::Code)),
            (r"C:\src\.gitignore", read(Reader::None)),
            ("a.zip", read(Reader::Zip)),
            ("a.epub", read(Reader::Zip)),
            ("a.exe", plan(None, false, false, Handler::No, Reader::Program, false)),
            ("a.dll", plan(None, false, false, Handler::No, Reader::Program, false)),
            ("a.hwp", plan(None, false, true, Handler::No, Reader::Hwp, true)),
            ("a.hwpx", plan(None, false, true, Handler::No, Reader::Hwpx, true)),
            ("a.psd", plan(None, false, true, Handler::No, Reader::Psd, true)),
            ("a.url", read(Reader::Url)),
            ("a.lnk", read(Reader::Lnk)),
            ("a.xyz", read(Reader::None)),
        ];
        for (path, want) in want {
            assert_eq!(plan_of(&ext_of(path)), want, "{path}");
        }
    }

    // Table entries are what ext_of gives (lower case, no dot) once each; an extension in two tables is only
    // .ts (video, else TypeScript) and the Office documents (handler, else read here).
    #[test]
    fn preview_tables_are_clean() {
        for (i, (name, t)) in TABLES.iter().enumerate() {
            for (j, e) in t.iter().enumerate() {
                assert!(!e.is_empty() && !e.contains('.') && *e == e.to_ascii_lowercase(), "{name}: {e}");
                assert!(!t[..j].contains(e), "{name}: {e} twice");
                for (other, u) in &TABLES[i + 1..] {
                    if u.contains(e) {
                        let pair = (*name, *other);
                        let allowed = pair == ("HANDLED", "OFFICE_ZIP") || (pair == ("VIDEOS", "CODE") && *e == "ts");
                        assert!(allowed, "{e} in {name} and {other}");
                    }
                }
            }
        }
    }

    // An extension that borrows another's preview handler gets to the handler at all (it is in HANDLED), and so
    // does what it borrows. .xltx and .potx used to miss it and showed their text only.
    #[test]
    fn preview_handler_twins_are_handled() {
        let mut twins = 0;
        for e in TABLES.iter().flat_map(|(_, t)| t.iter()) {
            let twin = handler_twin(e);
            if twin != *e {
                twins += 1;
                assert!(HANDLED.contains(e), "{e} borrows {twin}'s handler but is not in HANDLED");
                assert!(HANDLED.contains(&twin), "{e} borrows {twin}, not in HANDLED");
                assert_eq!(plan_of(e).handler, Handler::First, "{e}");
            }
        }
        assert!(twins >= 11, "{twins}");
    }

    // Programs never show as text; whatever opens the whole file is skipped past 10 MB.
    #[test]
    fn preview_programs_and_heavy() {
        for e in PROGRAMS {
            assert!(!plan_of(e).text_fallback, "{e}");
        }
        for e in HANDLED.iter().chain(OFFICE_ZIP).chain(&["pdf", "eml", "hwp", "hwpx", "hwpt", "psd", "psb"]) {
            assert!(plan_of(e).heavy, "{e}");
        }
        for e in ["jpg", "mp4", "txt", "rs", "zip", "csv", "exe", "xhtml"] {
            assert!(!plan_of(e).heavy, "{e}");
        }
    }

    // Writes the document to a file of its own, reads it the way F3 does with no preview handler, then
    // deletes it before anything is checked, so a failing test leaves nothing behind.
    fn read_as(test: &str, ext: &str, bytes: &[u8]) -> Option<Body> {
        let path = std::env::temp_dir().join(format!("grids_office_{}_{test}.{ext}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let body = office_text(path.to_str().unwrap(), ext);
        let _ = std::fs::remove_file(&path);
        body
    }

    fn text_of(test: &str, ext: &str, bytes: &[u8]) -> String {
        let Some(Body::Text { text, kind: TextKind::Plain, cut: false }) = read_as(test, ext, bytes) else {
            panic!("{test}.{ext}: no plain text");
        };
        text
    }

    #[test]
    fn a_scene_is_not_waited_for_forever() {
        let run = |polls: i32, current: bool, limit: u64| {
            let (left, cancelled) = (Cell::new(polls), Cell::new(false));
            let busy = || left.replace(left.get() - 1) > 0;
            (in_time(busy, || cancelled.set(true), &|| current, Duration::from_millis(limit)), cancelled.get())
        };
        assert_eq!(run(2, true, 60_000), (true, false)); // it came
        assert_eq!(run(0, false, 0), (true, false)); // it was there already
        assert_eq!(run(i32::MAX, false, 60_000), (false, true)); // another file now
        assert_eq!(run(i32::MAX, true, 30), (false, true)); // it never comes
    }

    #[test]
    fn scene_times_and_labels() {
        assert_eq!(scene_times(SHEET_MIN - 1), None);
        assert_eq!(scene_times(18 * SECOND), Some([1, 3, 5, 7, 9, 11, 13, 15, 17].map(|s| s * SECOND)));
        for len in [SHEET_MIN, 95 * SECOND + 7, 30 * 3600 * SECOND] {
            let t = scene_times(len).unwrap();
            assert!(t[0] > 0 && t[8] < len && t.windows(2).all(|p| p[0] < p[1]), "{len}: {t:?}");
        }
        let label = |s: i64| scene_label(s * SECOND + SECOND - 1);
        assert_eq!([0, 42, 60, 725, 3599, 3600, 3800, 36_005].map(label), ["0:00", "0:42", "1:00", "12:05", "59:59", "1:00:00", "1:03:20", "10:00:05"]);
    }

    // Wide, tall and square videos on wide and tall stages: inside it, apart, in the video's shape, as big as fits.
    #[test]
    fn scene_cells_fit_the_stage() {
        for (w, h) in [(1920, 1080), (1080, 1920), (500, 500), (96, 54)] {
            for (stage, gap) in [((1200, 800), 8), ((700, 1000), 8), ((2401, 1601), 16)] {
                let (sw, sh, cells) = scene_cells(w, h, stage, gap).unwrap();
                let what = format!("{w}x{h} on {stage:?}");
                assert!(sw <= stage.0 && sh <= stage.1 && (sw > stage.0 - 6 || sh > stage.1 - 6), "{what}: {sw}x{sh}");
                assert_eq!((cells[0].left, cells[0].top, cells[8].right, cells[8].bottom), (0, 0, sw, sh), "{what}");
                let (tw, th) = (cells[0].right, cells[0].bottom);
                assert!((tw * h - th * w).abs() <= w.max(h), "{what}: {tw}x{th}"); // a pixel of rounding
                for (i, c) in cells.iter().enumerate() {
                    assert_eq!((c.right - c.left, c.bottom - c.top), (tw, th), "{what}");
                    assert!(i % 3 == 0 || c.left == cells[i - 1].right + gap, "{what}");
                    assert!(i < 3 || c.top == cells[i - 3].bottom + gap, "{what}");
                }
            }
        }
        assert!(scene_cells(0, 9, (900, 900), 8).is_none() && scene_cells(16, 9, (40, 40), 8).is_none());
    }

    #[test]
    fn scene_sheet_places_each_picture() {
        let (w, h, cells) = scene_cells(10, 10, (64, 64), 2).unwrap();
        assert_eq!((w, h, cells[0].right), (64, 64, 20));
        // the fifth came smaller than its cell: in the middle of it
        let pic = |i: u8| {
            let (w, h) = if i == 4 { (10, 6) } else { (20, 20) };
            Pix { w, h, bgra: [i, i, i, 255].repeat((w * h) as usize) }
        };
        let pics: Vec<Pix> = (0..9).map(pic).collect();
        let (p, at) = scene_sheet(w, h, &cells, &pics, 0x112233);
        assert_eq!((p.w, p.h, p.bgra.len()), (64, 64, 64 * 64 * 4));
        assert_eq!((at[4].left, at[4].top, at[4].right, at[4].bottom), (27, 29, 37, 35));
        for (k, q) in p.bgra.chunks_exact(4).enumerate() {
            let (x, y) = (k as i32 % w, k as i32 / w);
            let on = at.iter().position(|r| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y));
            assert_eq!(q, on.map_or([0x33, 0x22, 0x11, 255], |i| [i as u8, i as u8, i as u8, 255]), "{x},{y}");
        }
        // with the times on: opaque all over, light letters in every scene, the gaps as they were
        let s = unsafe { scene_stamps(p, &at, &vec!["1".to_string(); 9], 96) }.unwrap();
        assert!((s.w, s.h) == (w, h) && s.bgra.chunks_exact(4).all(|q| q[3] == 255));
        assert_eq!(s.bgra[20 * 4..][..4], [0x33, 0x22, 0x11, 255]);
        for r in at.iter().filter(|r| r.bottom - r.top == 20) {
            let lit = (r.top..r.bottom).any(|y| (r.left..r.right).any(|x| s.bgra[((y * w + x) * 4) as usize] > 100));
            assert!(lit, "{},{}", r.left, r.top);
        }
    }

    #[test]
    fn see_through_from_two_papers() {
        let pix = |px: &[[u8; 3]]| Pix { w: px.len() as i32, h: 1, bgra: px.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect() };
        // BGR: red, half red, paper, and a black that rounding left one step apart
        let (white, black) = (pix(&[[0, 0, 255], [127, 127, 255], [255; 3], [1; 3]]), pix(&[[0, 0, 255], [0, 0, 128], [0; 3], [0; 3]]));
        let p = see_through(&white, &black).unwrap();
        assert_eq!(p.bgra, [0, 0, 255, 255, 0, 0, 128, 128, 0, 0, 0, 0, 0, 0, 0, 254]);
        assert!(see_through(&pix(&[[255; 3]]), &pix(&[[0; 3]])).is_none());
        assert!(see_through(&white, &pix(&[[0; 3]])).is_none());
    }

    // Through the converter and Windows' PDF engine, as F3 does it; one broken, empty or asked for as code is text.
    #[test]
    fn svg_drawn_or_code() {
        unsafe { _ = CoInitializeEx(None, COINIT_MULTITHREADED) };
        let path = std::env::temp_dir().join(format!("grids_svg_{}.svg", std::process::id()));
        let good = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><circle cx="8" cy="8" r="6" fill="#f00"/></svg>"##;
        let empty = r##"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"/>"##;
        let req = |plain| PeekReq { path: path.to_str().unwrap().into(), w: 200, h: 100, hwnd: 0, plain, fetch: false, tail: false };
        let show = |text: &str, plain| {
            std::fs::write(&path, text).unwrap();
            unsafe { content(&req(plain)) }
        };
        let (drawn, code, broken, empty) = (show(good, false), show(good, true), show("<svg><circle", false), show(empty, false));
        let _ = std::fs::remove_file(&path);
        // what Ctrl+U goes to: the code, the picture, and nothing where there is no picture
        assert_eq!([svg_other(&req(false), &drawn), svg_other(&req(true), &code), svg_other(&req(false), &broken)], [Some(true), Some(false), None]);
        for b in [code, broken, empty] {
            assert!(matches!(b, Body::Text { kind: TextKind::Code(Lang::Xml), .. }));
        }
        let Body::Pic(p) = drawn else { panic!("not drawn") };
        assert!((99..=101).contains(&p.w) && (99..=101).contains(&p.h), "{} x {}", p.w, p.h);
        let at = |x: i32, y: i32| &p.bgra[((y * p.w + x) * 4) as usize..][..4];
        let (mid, corners) = (at(p.w / 2, p.h / 2), [at(0, 0), at(p.w - 1, p.h - 1)]);
        assert!(mid[0] < 4 && mid[1] < 4 && mid[2] > 250 && mid[3] > 250, "{mid:?}");
        assert!(corners.iter().all(|c| c[3] < 4), "{corners:?}");
    }

    // A damaged ZIP64 archive whose sizes add up past u64::MAX: the total stops at the largest value (it used to
    // wrap round to "100 B" in a release build and panic in a debug one).
    #[test]
    fn zip_total_does_not_wrap() {
        assert_eq!(zip_unpacked_total([]), 0);
        assert_eq!(zip_unpacked_total([1, 2, 3]), 6);
        assert_eq!(zip_unpacked_total([u64::MAX - 1, 5]), u64::MAX);
        assert_eq!(zip_unpacked_total([1 << 63, (1 << 63) + 100, 7]), u64::MAX);

        let z = crate::tests::zip64_bytes(&[(b"a.bin", b"a", false, 1 << 63, [true; 3]), (b"b.bin", b"b", false, (1 << 63) + 100, [true; 3])]);
        let path = std::env::temp_dir().join(format!("grids_zip_total_{}.zip", std::process::id()));
        std::fs::write(&path, z).unwrap();
        let body = zip_list(path.to_str().unwrap());
        let _ = std::fs::remove_file(&path);
        let Some(Body::List { head, rows, icons, .. }) = body else { panic!("not listed") };
        assert_eq!(icons.len(), rows.len());
        assert!(head.contains(&human(u64::MAX)), "{head}");
        assert_eq!(rows[1], ("b.bin".to_string(), human((1 << 63) + 100)));
    }

    // The grid above a folder's list: its first 12 pictures and videos, by their place among the files.
    #[test]
    fn folder_tiles() {
        let pick = |names: &[&str]| tile_files(names.iter().map(|n| (*n, 0x20)));
        assert_eq!(pick(&["a.JPG", "b.txt", "c.mp4", "d.heic"]), [0, 2, 3]);
        assert!(pick(&["a.jpg", "b.txt"]).is_empty());
        assert!(pick(&["a.ts", "b.ts", "c.ico", "d.cur", "e.png"]).is_empty());
        assert_eq!(pick(&["a.jpg"; 30]), (0..12).collect::<Vec<_>>());
        assert_eq!(tile_files([("a.jpg", 0x20), ("b.jpg", 0x40_0020), ("c.jpg", 0x1000), ("d.jpg", 0x20)].into_iter()), [0, 3]);

        let dir = std::env::temp_dir().join(format!("grids_tiles_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub.jpg")).unwrap();
        for f in ["c.png", "B.jpg", "a.txt"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let body = folder_list(dir.to_str().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        let Body::List { rows, tiles, .. } = body else { panic!("not listed") };
        assert!(tiles.iter().all(|t| matches!(t.pic, TilePic::Wait)));
        assert_eq!(tiles.iter().map(|t| rows[t.row].0.as_str()).collect::<Vec<_>>(), ["B.jpg", "c.png"]);
    }

    // One icon per row, whatever this PC's icons are.
    #[test]
    fn folder_list_icons() {
        let dir = std::env::temp_dir().join(format!("grids_list_icons_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for f in ["a.txt", "b.TXT", "README"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let body = folder_list(dir.to_str().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        let Body::List { rows, icons, .. } = body else { panic!("not listed") };
        assert_eq!(rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["sub", "a.txt", "b.TXT", "README"]);
        assert_eq!(icons.len(), rows.len());
        assert_eq!(icons[1], icons[2]);
    }

    #[test]
    fn office_word() {
        let doc = concat!(
            "<w:document><w:body>",
            "<w:p><w:r><w:t>A</w:t><w:tab/><w:t>B</w:t></w:r></w:p>",
            r#"<w:p><w:r><w:t>C</w:t><w:br/><w:t xml:space="preserve">D &amp; E</w:t></w:r></w:p>"#,
            "</w:body></w:document>"
        );
        let z = zip_bytes(&[(b"[Content_Types].xml", b"<Types/>", false, 0x800), (b"word/document.xml", doc.as_bytes(), true, 0x800)]);
        for ext in ["docx", "docm", "dotx"] {
            assert_eq!(text_of("word", ext, &z), "A\tB\nC\nD & E", "{ext}");
        }
    }

    // Track Changes: moved text only in its new place, nothing of a deleted run; the empty marks of a paragraph's
    // end hide nothing. A non-breaking hyphen is a plain one, a soft hyphen is none.
    #[test]
    fn office_word_changes_and_hyphens() {
        let doc = concat!(
            "<w:document><w:body>",
            r#"<w:p><w:r><w:t>하나</w:t></w:r><w:moveFromRangeStart w:id="1"/><w:moveFrom w:id="2"><w:r><w:t>옮긴 글</w:t><w:noBreakHyphen/></w:r></w:moveFrom><w:moveFromRangeEnd w:id="1"/></w:p>"#,
            r#"<w:p><w:r><w:t>둘</w:t></w:r><w:del w:id="3"><w:r><w:delText>지운 글</w:delText><w:tab/><w:br/></w:r></w:del><w:ins w:id="4"><w:r><w:t>더한 글</w:t></w:r></w:ins></w:p>"#,
            r#"<w:p><w:pPr><w:rPr><w:del w:id="5"/><w:moveFrom w:id="6"/></w:rPr></w:pPr><w:r><w:t>셋</w:t></w:r></w:p>"#,
            r#"<w:p><w:moveTo w:id="7"><w:r><w:t>옮긴 글</w:t></w:r></w:moveTo></w:p>"#,
            "<w:p><w:r><w:t>010</w:t><w:noBreakHyphen/><w:t>1234 per</w:t><w:softHyphen/><w:t>tinent</w:t></w:r></w:p>",
            "</w:body></w:document>"
        );
        let z = zip_bytes(&[(b"word/document.xml", doc.as_bytes(), true, 0x800)]);
        assert_eq!(text_of("wordchanges", "docx", &z), "하나\n둘더한 글\n셋\n옮긴 글\n010-1234 pertinent");
    }

    #[test]
    fn office_sheet() {
        let strings = "<sst><si><t>Name</t></si><si><t>값</t></si></sst>";
        let sheet = r#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row><row r="2"><c r="A2"><v>42</v></c><c r="B2"><v>1.5</v></c></row></sheetData></worksheet>"#;
        // no sheet1.xml: the first sheet there is gets shown, not its relationships file
        let z = zip_bytes(&[
            (b"xl/sharedStrings.xml", strings.as_bytes(), false, 0x800),
            (b"xl/worksheets/_rels/sheet3.xml.rels", b"<Relationships/>", false, 0x800),
            (b"xl/worksheets/sheet3.xml", sheet.as_bytes(), true, 0x800),
        ]);
        for ext in ["xlsx", "xlsm", "xltx"] {
            let Some(Body::Table { rows, cut: false, .. }) = read_as("sheet", ext, &z) else { panic!("{ext}: no table") };
            assert_eq!(rows, vec![vec!["Name", "값"], vec!["42", "1.5"]], "{ext}");
        }
        let none = zip_bytes(&[(b"xl/sharedStrings.xml", strings.as_bytes(), false, 0x800), (b"xl/workbook.xml", b"<workbook/>", false, 0x800)]);
        assert!(read_as("nosheet", "xlsx", &none).is_none());
    }

    // Line breaks a program wrote as CR LF: no "_x000D_" left in a cell, shared, inline or a formula's.
    #[test]
    fn office_sheet_escapes() {
        let strings = "<sst><si><t>서울_x000D_\n중구</t></si><si><t>_x005F_x000D_</t></si></sst>";
        let sheet = r#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="inlineStr"><is><t>a_x000D_b</t></is></c><c r="D1" t="str"><v>c_x000D_d</v></c><c r="E1" t="str"><v>1234567.5000000</v></c></row></sheetData></worksheet>"#;
        let z = zip_bytes(&[(b"xl/sharedStrings.xml", strings.as_bytes(), true, 0x800), (b"xl/worksheets/sheet1.xml", sheet.as_bytes(), true, 0x800)]);
        let Some(Body::Table { rows, cut: false, .. }) = read_as("escapes", "xlsx", &z) else { panic!("no table") };
        assert_eq!(rows, [["서울\n중구", "_x000D_", "a\nb", "c\nd", "1234567.5000000"]]);
    }

    // Dates are numbers in the sheet: only styles.xml (and workbook.xml, for days from 1904) says what they are.
    #[test]
    fn office_sheet_dates() {
        let styles = r#"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="yyyy\-mm\-dd\ h:mm"/></numFmts><cellStyleXfs><xf numFmtId="0"/></cellStyleXfs><cellXfs><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="20"/><xf numFmtId="164"/></cellXfs></styleSheet>"#;
        let sheet = r#"<worksheet><sheetData><row r="1"><c r="A1" s="1"><v>46354</v></c><c r="B1" s="2"><v>0.6041666667</v></c><c r="C1" s="3"><v>46354.6041666667</v></c><c r="D1"><v>46354</v></c></row></sheetData></worksheet>"#;
        for (d1904, want) in [("0", ["2026-11-28", "14:30", "2026-11-28 14:30", "46354"]), ("1", ["2030-11-29", "14:30", "2030-11-29 14:30", "46354"])] {
            let book = format!(r#"<workbook><workbookPr date1904="{d1904}"/></workbook>"#);
            let z = zip_bytes(&[
                (b"xl/workbook.xml", book.as_bytes(), false, 0x800),
                (b"xl/styles.xml", styles.as_bytes(), true, 0x800),
                (b"xl/worksheets/sheet1.xml", sheet.as_bytes(), true, 0x800),
            ]);
            let Some(Body::Table { rows, cut: false, .. }) = read_as("dates", "xlsx", &z) else { panic!("no table") };
            assert_eq!(rows, vec![want], "{d1904}");
        }
    }

    // Percent, commas and decimals as styles.xml says; number 9 (built in: 0%) given another meaning by the file.
    // Text, true/false and errors stay as they are, and so does a number whose format isn't there. A zero in the
    // accounting format (41) is a 0, not Excel's "-".
    #[test]
    fn office_sheet_numbers() {
        let styles = r#"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="0.0%"/><numFmt numFmtId="165" formatCode="00000"/><numFmt numFmtId="9" formatCode="0.000"/></numFmts><cellXfs><xf numFmtId="0"/><xf numFmtId="164"/><xf numFmtId="3"/><xf numFmtId="2"/><xf numFmtId="165"/><xf numFmtId="9"/><xf numFmtId="41"/></cellXfs></styleSheet>"#;
        let sheet = r#"<worksheet><sheetData><row r="1"><c r="A1" s="1"><v>0.853</v></c><c r="B1" s="2"><v>1234567</v></c><c r="C1" s="3" t="n"><v>12.5</v></c><c r="D1" s="4"><v>123</v></c><c r="E1" s="5"><v>0.5</v></c><c r="F1" s="6"><v>0</v></c></row><row r="2"><c r="A2"><v>0.853</v></c><c r="B2" s="99"><v>1234567</v></c><c r="C2" s="x"><v>12.5</v></c><c r="D2" s="1" t="str"><v>123</v></c><c r="E2" s="1" t="b"><v>1</v></c><c r="F2" s="1" t="e"><v>#N/A</v></c></row></sheetData></worksheet>"#;
        let z = zip_bytes(&[(b"xl/styles.xml", styles.as_bytes(), true, 0x800), (b"xl/worksheets/sheet1.xml", sheet.as_bytes(), true, 0x800)]);
        let Some(Body::Table { rows, cut: false, .. }) = read_as("numbers", "xlsx", &z) else { panic!("no table") };
        assert_eq!(rows, [["85.3%", "1,234,567", "12.50", "00123", "0.500", "0"], ["0.853", "1234567", "12.5", "123", "TRUE", "#N/A"]]);
    }

    // The first sheet not hidden, by the workbook's own list, and a note when it shows more than one.
    #[test]
    fn office_sheet_picked() {
        let sheet = |t: &str| format!(r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>{t}</t></is></c></row></sheetData></worksheet>"#);
        let (one, two, main) = (sheet("one"), sheet("two"), sheet("main"));
        let rel = |id: &str, target: &str| format!(r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="{target}"/>"#);
        let rels = [rel("a", "worksheets/sheet1.xml"), rel("b", "/xl/worksheets/sheet2.xml"), rel("c", "worksheets/main.xml"), rel("d", "worksheets/gone.xml")].concat();
        let read = |list: &str, rels: &str| {
            let book = format!("<workbook><sheets>{list}</sheets></workbook>");
            let rels = format!("<Relationships>{rels}</Relationships>");
            let z = zip_bytes(&[
                (b"xl/workbook.xml", book.as_bytes(), true, 0x800),
                (b"xl/_rels/workbook.xml.rels", rels.as_bytes(), true, 0x800),
                (b"xl/worksheets/sheet1.xml", one.as_bytes(), true, 0x800),
                (b"xl/worksheets/sheet2.xml", two.as_bytes(), true, 0x800),
                (b"xl/worksheets/main.xml", main.as_bytes(), true, 0x800),
            ]);
            match read_as("picked", "xlsx", &z)? {
                Body::Table { rows, cut: false, note } => Some((rows.concat().concat(), note)),
                _ => panic!("no table"),
            }
        };
        let (a, b, c) = (r#"<sheet name="A" r:id="a"/>"#, r#"<sheet name="B" r:id="b"/>"#, r#"<sheet name="R&amp;D" r:id="c"/>"#);
        let hidden = r#"<sheet name="H" state="hidden" r:id="a"/>"#;
        // in the language the UI has now: the test does not switch it
        let note = |name: &str, n: usize| sheet_note(name, n, KO.load(Ordering::Relaxed));
        assert_eq!(read(a, &rels), Some(("one".into(), String::new())));
        assert_eq!(read(&[c, b, a].concat(), &rels), Some(("main".into(), note("R&D", 3))));
        assert_eq!(read(&[hidden, b].concat(), &rels), Some(("two".into(), String::new())));
        assert_eq!(read(&[hidden, b, c].concat(), &rels), Some(("two".into(), note("B", 2))));
        // no link to follow, or one to a file that isn't there: sheet1.xml as before, without a note
        let (broken, gone) = (r#"<sheet name="X" r:id="x"/>"#, r#"<sheet name="D" r:id="d"/>"#);
        for (list, rels) in [([b, a].concat(), ""), ([broken, b].concat(), rels.as_str()), ([gone, b].concat(), rels.as_str())] {
            assert_eq!(read(&list, rels), Some(("one".into(), String::new())), "{list}");
        }
        // every sheet hidden: none of them is shown
        assert_eq!(read(hidden, &rels), None);
    }

    #[test]
    fn sheet_notes() {
        assert_eq!((sheet_note("매출", 3, true), sheet_note("Sales", 3, false)), ("시트 3개 중 첫 시트: 매출".into(), "first of 3 sheets: Sales".into()));
        assert_eq!((sheet_note("매출", 1, true), sheet_note("Sales", 1, false)), (String::new(), String::new()));
        assert_eq!(sheet_note(&"가".repeat(31), 2, true), format!("시트 2개 중 첫 시트: {}…{}", "가".repeat(12), "가".repeat(11)));
    }

    #[test]
    fn office_slides() {
        let slide = |t: &str| format!("<p:sld><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>");
        let (one, two, ten, layout, notes) = (slide("One"), slide("Two"), slide("Ten"), slide("Layout"), slide("Notes"));
        let z = zip_bytes(&[
            (b"ppt/slides/slide10.xml", ten.as_bytes(), true, 0x800),
            (b"ppt/slides/slide2.xml", two.as_bytes(), false, 0x800),
            (b"ppt/slideLayouts/slideLayout1.xml", layout.as_bytes(), false, 0x800),
            (b"ppt/notesSlides/notesSlide1.xml", notes.as_bytes(), false, 0x800),
            (b"ppt/slides/_rels/slide1.xml.rels", b"<Relationships/>", false, 0x800),
            (b"ppt/slides/slide1.xml", one.as_bytes(), true, 0x800),
        ]);
        // in the language the UI has now: the test does not switch it
        let label = tr("Slide", "슬라이드");
        let want = format!("── {label} 1 ──\nOne\n\n── {label} 2 ──\nTwo\n\n── {label} 10 ──\nTen");
        for ext in ["pptx", "pptm", "ppsx", "potx"] {
            let text = text_of("slides", ext, &z);
            assert_eq!(text, want, "{ext}");
            assert!(!text.contains("Layout") && !text.contains("Notes"), "{ext}");
        }
    }

    // A deck of slideN.xml files holding these words, shown in the order of the numbers in `list`.
    fn deck(files: &[(usize, &str)], list: &[usize]) -> Vec<u8> {
        let ids: String = list.iter().map(|n| format!(r#"<p:sldId id="{}" r:id="r{n}"/>"#, 255 + n)).collect();
        let rels: String = list.iter().map(|n| format!(r#"<Relationship Id="r{n}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide{n}.xml"/>"#)).collect();
        let mut parts = vec![
            ("ppt/presentation.xml".to_string(), format!("<p:presentation><p:sldIdLst>{ids}</p:sldIdLst></p:presentation>")),
            ("ppt/_rels/presentation.xml.rels".to_string(), format!("<Relationships>{rels}</Relationships>")),
        ];
        parts.extend(files.iter().map(|(n, t)| (format!("ppt/slides/slide{n}.xml"), format!("<p:sld><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:sld>"))));
        let parts: Vec<_> = parts.iter().map(|(name, x)| (name.as_bytes(), x.as_bytes(), true, 0x800)).collect();
        zip_bytes(&parts)
    }

    // Footnotes and endnotes follow the body, under a head in F3 only: find in files and the comparison get none.
    #[test]
    fn office_word_notes() {
        let doc = "<w:document><w:body><w:p><w:r><w:t>본문</w:t></w:r></w:p><w:p><w:r><w:t>끝</w:t></w:r></w:p><w:p></w:p></w:body></w:document>";
        let line = r#"<w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>"#;
        let foot = |t: &str| format!(r#"<w:footnotes>{line}<w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> {t}</w:t></w:r></w:p></w:footnote></w:footnotes>"#);
        let end = r#"<w:endnotes><w:endnote w:id="1"><w:p><w:r><w:t xml:space="preserve"> 출처</w:t></w:r></w:p></w:endnote></w:endnotes>"#;
        let zip = |parts: &[(&str, &str)]| zip_bytes(&parts.iter().map(|(n, x)| (n.as_bytes(), x.as_bytes(), false, 0x800)).collect::<Vec<_>>());
        // for find in files, and for the comparison
        let read = |name: &str, bytes: &[u8]| {
            let path = std::env::temp_dir().join(format!("grids_notes_{}_{name}.docx", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            let got = (office_words(path.to_str().unwrap()), unsafe { doc_text(path.to_str().unwrap()) });
            let _ = std::fs::remove_file(&path);
            got
        };
        let (one, two) = (foot("단서 하나"), foot("단서 둘"));
        let mut both = zip(&[("word/document.xml", doc), ("word/footnotes.xml", &one), ("word/endnotes.xml", end)]);
        let (f, e) = (tr("Footnotes", "각주"), tr("Endnotes", "미주"));
        assert_eq!(text_of("notes", "docx", &both), format!("본문\n끝\n\n── {f} ──\n단서 하나\n\n── {e} ──\n출처"));
        let all = "본문\n끝\n단서 하나\n출처".to_string();
        assert_eq!(read("both", &both), (Some(all.clone()), Ok((all, false))));
        // another version, with only a footnote changed
        let other = zip(&[("word/document.xml", doc), ("word/footnotes.xml", &two), ("word/endnotes.xml", end)]);
        assert_eq!(read("other", &other).1, Ok(("본문\n끝\n단서 둘\n출처".to_string(), false)));
        // the separators alone: as with no notes at all
        let bare = format!("<w:footnotes>{line}</w:footnotes>");
        for (name, z) in [("none", zip(&[("word/document.xml", doc)])), ("bare", zip(&[("word/document.xml", doc), ("word/footnotes.xml", &bare)]))] {
            assert_eq!(text_of(name, "docx", &z), "본문\n끝", "{name}");
            assert_eq!(read(name, &z).1, Ok(("본문\n끝".to_string(), false)), "{name}");
        }
        // the footnotes' local header damaged: the rest is read, and it says so
        let at = (4..both.len()).find(|&i| both[i..].starts_with(b"PK\x03\x04")).unwrap();
        both[at] = 0;
        assert_eq!(read("damaged", &both).1, Ok(("본문\n끝\n출처".to_string(), true)));
        assert!(read_as("notesonly", "docx", &zip(&[("word/footnotes.xml", &one)])).is_none());
    }

    // Headers, footers and comments follow the notes; page numbers and the like in the first two don't count.
    #[test]
    fn office_word_headers_and_comments() {
        let p = |t: &str| format!("<w:p><w:r><w:t>{t}</w:t></w:r></w:p>");
        let doc = format!("<w:document><w:body>{}</w:body></w:document>", p("본문"));
        let head = |t: &str| format!("<w:hdr>{}</w:hdr>", p(t));
        let foot = |n: usize| format!(r#"<w:ftr><w:p><w:r><w:t>대외비</w:t></w:r><w:r><w:ptab w:alignment="right"/></w:r><w:r><w:t>영업부</w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>{n}</w:t></w:r></w:fldSimple></w:p></w:ftr>"#);
        let note = |t: &str| format!(r#"<w:comments><w:comment w:id="0" w:author="작성자"><w:p><w:r><w:annotationRef/></w:r><w:r><w:t>{t}</w:t></w:r></w:p></w:comment></w:comments>"#);
        let zip = |h: &str, n: usize, c: &str| {
            let (ten, h, f, g, c) = (head("열째"), head(h), foot(n), foot(n + 1), note(c));
            let parts = [("document", &doc), ("header10", &ten), ("Header2", &h), ("header1", &h), ("footer1", &f), ("footer2", &g), ("comments", &c)];
            let parts = parts.map(|(n, x)| (format!("word/{n}.xml"), x));
            zip_bytes(&parts.iter().map(|(n, x)| (n.as_bytes(), x.as_bytes(), false, 0x800)).collect::<Vec<_>>())
        };
        // for find in files, and for the comparison
        let read = |name: &str, bytes: &[u8]| {
            let path = std::env::temp_dir().join(format!("grids_headers_{}_{name}.docx", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            let got = (office_words(path.to_str().unwrap()), unsafe { doc_text(path.to_str().unwrap()) });
            let _ = std::fs::remove_file(&path);
            got
        };
        let both = |t: &str, lost: bool| (Some(t.to_string()), Ok((t.to_string(), lost)));
        let mut z = zip("문서 1판", 3, "확인 요망");
        let (h, f, c) = (tr("Headers", "머리글"), tr("Footers", "바닥글"), tr("Comments", "메모"));
        assert_eq!(text_of("headers", "docx", &z), format!("본문\n\n── {h} ──\n문서 1판\n열째\n\n── {f} ──\n대외비\t영업부\n\n── {c} ──\n확인 요망"));
        assert_eq!(read("a", &z), both("본문\n문서 1판\n열째\n대외비\t영업부\n확인 요망", false));
        // other versions: only a header changed, only a comment, only the page numbers
        assert_eq!(read("b", &zip("문서 2판", 3, "확인 요망")), both("본문\n문서 2판\n열째\n대외비\t영업부\n확인 요망", false));
        assert_eq!(read("c", &zip("문서 1판", 3, "확인함")), both("본문\n문서 1판\n열째\n대외비\t영업부\n확인함", false));
        assert_eq!(read("d", &zip("문서 1판", 8, "확인 요망")), read("a", &z));
        // the local header of header10.xml damaged: the rest is read, and it says so
        let at = (4..z.len()).find(|&i| z[i..].starts_with(b"PK\x03\x04")).unwrap();
        z[at] = 0;
        assert_eq!(read("damaged", &z), both("본문\n문서 1판\n대외비\t영업부\n확인 요망", true));
        // 300 headers are read, of one more it says so
        let same = head("같음");
        let mut parts = vec![("word/document.xml".to_string(), &doc)];
        parts.extend((1..=301).map(|n| (format!("word/header{n}.xml"), &same)));
        let parts: Vec<_> = parts.iter().map(|(n, x)| (n.as_bytes(), x.as_bytes(), false, 0x800)).collect();
        assert_eq!(read("most", &zip_bytes(&parts[..301])), both("본문\n같음", false));
        assert_eq!(read("many", &zip_bytes(&parts)), both("본문\n같음", true));
    }

    // The readings over words (phonetic guides) come last, a line for each paragraph, so the words under them stay whole.
    #[test]
    fn office_phonetic_guides() {
        let r = |t: &str| format!("<w:r><w:t>{t}</w:t></w:r>");
        let ruby = |rt: &str, base: &str| format!(r#"<w:r><w:ruby><w:rubyPr><w:lid w:val="ja-JP"/></w:rubyPr><w:rt>{}</w:rt><w:rubyBase>{}</w:rubyBase></w:ruby></w:r>"#, r(rt), r(base));
        let p = |x: &str| format!("<w:p>{x}</w:p>");
        let doc = |x: &str| format!("<w:document><w:body>{x}</w:body></w:document>");
        let zip = |parts: &[(&str, &str)]| zip_bytes(&parts.iter().map(|(n, x)| (n.as_bytes(), x.as_bytes(), false, 0x800)).collect::<Vec<_>>());
        // for find in files, and for the comparison: the same words
        let read = |name: &str, parts: &[(&str, &str)]| {
            let path = std::env::temp_dir().join(format!("grids_ruby_{}_{name}.docx", std::process::id()));
            std::fs::write(&path, zip(parts)).unwrap();
            let got = (office_words(path.to_str().unwrap()), unsafe { doc_text(path.to_str().unwrap()) });
            let _ = std::fs::remove_file(&path);
            let text = got.0.unwrap();
            assert_eq!(got.1, Ok((text.clone(), false)), "{name}");
            text
        };
        let body = |name: &str, x: &str| read(name, &[("word/document.xml", &doc(x))]);

        let word = p(&(ruby("とうきょう", "東京") + &r("都")));
        assert_eq!(body("word", &word), "東京都\nとうきょう");
        let each = p(&(ruby("とう", "東") + &ruby("きょう", "京") + &r("都"))) + &p(&r("끝"));
        assert_eq!(body("each", &each), "東京都\n끝\nとう きょう");
        let cell = |x: &str| format!("<w:tc>{}</w:tc>", p(x));
        let table = format!("<w:tbl><w:tr>{}{}{}</w:tr></w:tbl>", cell(&ruby("とう", "東")), cell(&r("가")), cell(&ruby("きょう", "京")));
        assert_eq!(body("table", &table), "東\t가\t京\nとう きょう");
        // only the reading differs: not the same text
        assert_ne!(body("other", &p(&(ruby("とうけい", "東京") + &r("都")))), body("word", &word));
        // none: as before; the hyphen that is an element is no reading
        let hyphen = p("<w:r><w:t>1</w:t><w:noBreakHyphen/><w:t>2</w:t></w:r>");
        assert_eq!(body("none", &hyphen), "1-2");
        assert_eq!(body("hyphen", &(hyphen + &word)), "1-2\n東京都\nとうきょう");
        // a text box is stored twice, moved and deleted text stays in its old place: each reading once
        let copies = p(&format!("<mc:AlternateContent><mc:Choice>{word}</mc:Choice><mc:Fallback>{word}</mc:Fallback></mc:AlternateContent>"));
        let old = p(&format!("<w:moveFrom>{0}</w:moveFrom><w:del>{0}</w:del>{1}", ruby("ふる", "古"), r("끝")));
        assert_eq!(body("copies", &(copies + &old)), "東京都\n\n끝\nとうきょう");

        let (main, foot) = (doc(&word), format!("<w:footnotes><w:footnote>{}</w:footnote></w:footnotes>", p(&(ruby("ちゅう", "注") + &r("記")))));
        let parts = [("word/document.xml", main.as_str()), ("word/footnotes.xml", foot.as_str())];
        assert_eq!(read("notes", &parts), "東京都\n注記\nとうきょう\nちゅう");
        let (f, g) = (tr("Footnotes", "각주"), tr("Phonetic guides", "윗주"));
        assert_eq!(text_of("ruby", "docx", &zip(&parts)), format!("東京都\n\n── {f} ──\n注記\n\n── {g} ──\nとうきょう\nちゅう"));
        // cut anywhere: no panic
        for i in (0..main.len()).filter(|&i| main.is_char_boundary(i)) {
            let _ = xml_text(&main[..i], &["w:t"], &["w:p"], &[], &[], &["w:rt"]);
            let _ = xml_text(&main[..i], &["w:rt"], &["w:p"], &["w:rt"], &[], &[]);
        }
    }

    // An equation's words stand where it does, and two documents with only an equation changed aren't the same text.
    #[test]
    fn office_equations() {
        let read = |name: &str, part: &str, xml: &str| {
            let path = std::env::temp_dir().join(format!("grids_math_{}_{name}", std::process::id()));
            std::fs::write(&path, zip_bytes(&[(part.as_bytes(), xml.as_bytes(), false, 0x800)])).unwrap();
            let got = unsafe { doc_text(path.to_str().unwrap()) };
            let _ = std::fs::remove_file(&path);
            let (text, cut) = got.unwrap();
            assert!(!cut, "{name}");
            text
        };
        let m = |t: &str| format!("<m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>{t}</m:t></m:r>");
        let half = |n: &str| format!("<m:f><m:fPr><m:ctrlPr/></m:fPr><m:num>{}</m:num><m:den>{}</m:den></m:f>", m(n), m("2"));
        let w = |t: &str| format!("<w:r><w:t>{t}</w:t></w:r>");
        let doc = |math: &str| format!("<w:document><w:body><w:p>{}<m:oMath>{math}</m:oMath>{}</w:p></w:body></w:document>", w("값 "), w(" 끝"));
        let word = |math: &str| read("a.docx", "word/document.xml", &doc(math));
        assert_eq!(word(&half("1")), "값 1/2 끝");
        assert_ne!(word(&half("1")), word(&half("3")));
        assert_eq!(word(&format!("<m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup>", m("x"), m("2"))), "값 x^2 끝");
        assert_eq!(word(&format!("<m:sSub><m:e>{}</m:e><m:sub>{}</m:sub></m:sSub>", m("x"), m("i"))), "값 x_i 끝");
        assert_eq!(word(&format!("<m:nary><m:sub/><m:sup/><m:e>{}</m:e></m:nary>", m("n"))), "값 n 끝");
        // deleted with Track Changes
        assert_eq!(word(&format!("<w:del>{}</w:del>{}", half("7"), m("y"))), "값 y 끝");

        // PowerPoint keeps a picture of the slide's equation beside it
        let slide = |n: &str| format!("<p:sld><mc:AlternateContent><mc:Choice Requires=\"a14\"><a:p><a:r><a:t>답 </a:t></a:r><a14:m><m:oMath>{}</m:oMath></a14:m></a:p></mc:Choice><mc:Fallback><a:p><a:r><a:t>답 </a:t></a:r>{}</a:p></mc:Fallback></mc:AlternateContent></p:sld>", half(n), half(n));
        assert_eq!(read("a.pptx", "ppt/slides/slide1.xml", &slide("1")), "답 1/2");
        let sec = |n: &str| format!("<hs:sec><hp:p><hp:run><hp:t>답</hp:t><hp:equation><hp:script>{n} over 2</hp:script></hp:equation></hp:run></hp:p></hs:sec>");
        assert_eq!(read("a.hwpx", "Contents/section0.xml", &sec("1")), "답\n1 over 2\n");
        assert_ne!(read("a.hwpx", "Contents/section0.xml", &sec("1")), read("b.hwpx", "Contents/section0.xml", &sec("3")));

        // without m:t asked for, nothing is added; cut anywhere, no panic
        let x = doc(&half("1"));
        assert_eq!(xml_text(&x, &["w:t"], &["w:p"], &[], &[], &[]), "값  끝\n");
        for i in (0..x.len()).filter(|&i| x.is_char_boundary(i)) {
            let _ = xml_text(&x[..i], &["w:t", "m:t"], &["w:p"], &[], &[], &["w:del"]);
        }
    }

    // SmartArt's words are in files of their own: after their slide's text, and after a Word body before its notes.
    #[test]
    fn office_smart_art() {
        // an empty paragraph after each, as the lines between the boxes have
        let data = |words: &[&str]| {
            let points: String = words.iter().map(|w| format!("<dgm:pt><dgm:prSet/><dgm:t><a:bodyPr/><a:p><a:r><a:t>{w}</a:t></a:r></a:p></dgm:t></dgm:pt><dgm:pt><dgm:t><a:p><a:endParaRPr/></a:p></dgm:t></dgm:pt>")).collect();
            format!("<dgm:dataModel><dgm:ptLst>{points}</dgm:ptLst></dgm:dataModel>")
        };
        let rels = |target: &str| format!(r#"<Relationships><Relationship Id="r2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramData" Target="{target}"/></Relationships>"#);
        let zip = |parts: &[(&str, &str)]| zip_bytes(&parts.iter().map(|(n, x)| (n.as_bytes(), x.as_bytes(), false, 0x800)).collect::<Vec<_>>());
        // for find in files, and for the comparison
        let read = |name: &str, bytes: &[u8]| {
            let path = std::env::temp_dir().join(format!("grids_smartart_{}_{name}", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            let got = (office_words(path.to_str().unwrap()), unsafe { doc_text(path.to_str().unwrap()) });
            let _ = std::fs::remove_file(&path);
            got
        };
        let both = |t: &str| (Some(t.to_string()), Ok((t.to_string(), false)));
        let graphic = r#"<a:graphicData><dgm:relIds r:dm="r2" r:lo="r3"/></a:graphicData>"#;

        let one = format!("<p:sld><a:p><a:r><a:t>조직도</a:t></a:r></a:p>{graphic}</p:sld>");
        let slides = [("ppt/slides/slide1.xml", one.as_str()), ("ppt/slides/slide2.xml", "<p:sld><a:p><a:r><a:t>끝</a:t></a:r></a:p></p:sld>")];
        let link = rels("../diagrams/data1.xml");
        let linked = [&slides[..], &[("ppt/slides/_rels/slide1.xml.rels", &link), ("ppt/diagrams/drawing1.xml", "<a:p><a:r><a:t>사본</a:t></a:r></a:p>")]].concat();
        let deck = |words: &[&str]| zip(&[&linked[..], &[("ppt/diagrams/data1.xml", &data(words))]].concat());
        let mut z = deck(&["대표", "팀장 가"]);
        let label = tr("Slide", "슬라이드");
        assert_eq!(text_of("smartart", "pptx", &z), format!("── {label} 1 ──\n조직도\n대표\n팀장 가\n\n── {label} 2 ──\n끝"));
        assert_eq!(read("a.pptx", &z), both("조직도\n대표\n팀장 가\n\n끝"));
        // another version, with only the SmartArt changed
        assert_eq!(read("b.pptx", &deck(&["대표", "팀장 나"])), both("조직도\n대표\n팀장 나\n\n끝"));
        // the data file's local header damaged, the file gone, its link gone: the rest is read, and it says so
        let at = (0..z.len()).rfind(|&i| z[i..].starts_with(b"PK\x03\x04")).unwrap();
        z[at] = 0;
        for (name, z) in [("c.pptx", z), ("d.pptx", zip(&linked)), ("e.pptx", zip(&slides))] {
            assert_eq!(read(name, &z).1, Ok(("조직도\n\n끝".to_string(), true)), "{name}");
        }

        let doc = format!("<w:document><w:body><w:p><w:r><w:drawing>{graphic}</w:drawing></w:r></w:p><w:p><w:r><w:t>본문</w:t></w:r></w:p></w:body></w:document>");
        let z = zip(&[
            ("word/document.xml", &doc),
            ("word/_rels/document.xml.rels", &rels("diagrams/data1.xml")),
            ("word/diagrams/data1.xml", &data(&["접수", "검토"])),
            ("word/footnotes.xml", "<w:footnotes><w:p><w:r><w:t>단서</w:t></w:r></w:p></w:footnotes>"),
        ]);
        assert_eq!(text_of("smartart", "docx", &z), format!("본문\n\n── SmartArt ──\n접수\n검토\n\n── {} ──\n단서", tr("Footnotes", "각주")));
        assert_eq!(read("a.docx", &z), both("본문\n접수\n검토\n단서"));
    }

    // Speaker notes follow their slide's text, found by the slide's link and not by number; a head in F3 only.
    #[test]
    fn office_speaker_notes() {
        let p = |t: &str| format!("<a:p><a:r><a:t>{t}</a:t></a:r></a:p>");
        let page = |t: &str, n: usize| {
            format!(r#"<p:notes><p:sp><p:nvPr><p:ph type="body" idx="1"/></p:nvPr>{}</p:sp><p:sp><p:nvPr><p:ph type="sldNum" idx="5"/></p:nvPr><a:p><a:fld type="slidenum"><a:t>{n}</a:t></a:fld></a:p></p:sp></p:notes>"#, p(t))
        };
        let rels = |n: usize| format!(r#"<Relationships><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide{n}.xml"/></Relationships>"#);
        let zip = |parts: &[(&str, &str)]| zip_bytes(&parts.iter().map(|(n, x)| (n.as_bytes(), x.as_bytes(), false, 0x800)).collect::<Vec<_>>());
        // for find in files, and for the comparison
        let read = |name: &str, bytes: &[u8]| {
            let path = std::env::temp_dir().join(format!("grids_speaker_{}_{name}.pptx", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            let got = (office_words(path.to_str().unwrap()), unsafe { doc_text(path.to_str().unwrap()) });
            let _ = std::fs::remove_file(&path);
            got
        };
        let both = |t: &str, lost: bool| (Some(t.to_string()), Ok((t.to_string(), lost)));
        let (one, two, to_two, to_one) = (p("매출"), p("끝"), rels(2), rels(1));
        let slides = [
            ("ppt/slides/slide1.xml", one.as_str()),
            ("ppt/slides/slide2.xml", two.as_str()),
            ("ppt/slides/_rels/slide1.xml.rels", to_two.as_str()),
            ("ppt/slides/_rels/slide2.xml.rels", to_one.as_str()),
        ];
        // slide 2's notes are empty but for the page number; slide 1's come last in the ZIP
        let empty = page("", 2);
        let less = [&slides[..], &[("ppt/notesSlides/notesSlide1.xml", empty.as_str())]].concat();
        let with = |first: &str| zip(&[&less[..], &[("ppt/notesSlides/notesSlide2.xml", first)]].concat());
        let mut z = with(&page("근거 하나", 1));
        let (label, head) = (tr("Slide", "슬라이드"), tr("Speaker notes", "발표자 노트"));
        assert_eq!(text_of("speaker", "pptx", &z), format!("── {label} 1 ──\n매출\n\n── {head} ──\n근거 하나\n\n── {label} 2 ──\n끝"));
        assert_eq!(read("a", &z), both("매출\n근거 하나\n\n끝", false));
        // another version: only the notes changed, then only the page number
        assert_eq!(read("b", &with(&page("근거 둘", 1))), both("매출\n근거 둘\n\n끝", false));
        assert_eq!(read("c", &with(&page("근거 하나", 7))), both("매출\n근거 하나\n\n끝", false));
        // the notes' local header damaged, the file gone: the rest is read, and it says so
        let at = (0..z.len()).rfind(|&i| z[i..].starts_with(b"PK\x03\x04")).unwrap();
        z[at] = 0;
        assert_eq!(read("d", &z), both("매출\n\n끝", true));
        assert_eq!(read("e", &zip(&less)), both("매출\n\n끝", true));
        // no notes folder at all: the links aren't looked at, so nothing counts as missing
        assert_eq!(read("f", &zip(&slides)), both("매출\n\n끝", false));
    }

    #[test]
    fn office_slides_in_shown_order() {
        let label = tr("Slide", "슬라이드");
        let files = [(1, "One"), (2, "Two"), (10, "Ten")];
        // numbered as shown; slide2.xml, taken off the list, is left out
        assert_eq!(text_of("shown", "pptx", &deck(&files, &[10, 1])), format!("── {label} 1 ──\nTen\n\n── {label} 2 ──\nOne"));
        // a listed file isn't there: by the files' numbers, as before
        let want = format!("── {label} 1 ──\nOne\n\n── {label} 2 ──\nTwo\n\n── {label} 10 ──\nTen");
        assert_eq!(text_of("shownless", "pptx", &deck(&files, &[10, 3, 1])), want);
    }

    // The same slides in the same order under other file numbers are the same text, and all of it.
    #[test]
    fn doc_text_ignores_slide_numbers() {
        let read = |name: &str, bytes: &[u8]| {
            let path = std::env::temp_dir().join(format!("grids_deck_{}_{name}", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            let got = unsafe { doc_text(path.to_str().unwrap()) };
            let _ = std::fs::remove_file(&path);
            got
        };
        let want = Ok(("One\n\nTwo".to_string(), false));
        assert_eq!(read("a.pptx", &deck(&[(1, "One"), (2, "Two")], &[1, 2])), want);
        assert_eq!(read("b.pptx", &deck(&[(1, "Two"), (2, "Off"), (7, "One")], &[7, 1])), want);
    }

    #[test]
    fn office_open_document() {
        let odt = r#"<office:document-content><office:body><office:text><text:h text:outline-level="1">Title</text:h><text:p>a<text:tab/>b <text:span text:style-name="T1">bold <text:span>inner</text:span></text:span> end</text:p></office:text></office:body></office:document-content>"#;
        let z = zip_bytes(&[(b"mimetype", b"application/vnd.oasis.opendocument.text", false, 0x800), (b"content.xml", odt.as_bytes(), true, 0x800)]);
        assert_eq!(text_of("odt", "odt", &z), "Title\na\tb bold inner end");
        let odp = concat!(
            r#"<office:presentation><draw:page draw:name="p1"><draw:frame><draw:text-box><text:p>Hello<text:line-break/>world</text:p></draw:text-box></draw:frame></draw:page>"#,
            r#"<draw:page draw:name="p2"><draw:frame><draw:text-box><text:h>Next</text:h></draw:text-box></draw:frame></draw:page></office:presentation>"#
        );
        let z = zip_bytes(&[(b"content.xml", odp.as_bytes(), false, 0x800)]);
        assert_eq!(text_of("odp", "odp", &z), "Hello\nworld\nNext");
        let ods = r#"<table:table><table:table-row><table:table-cell office:value-type="string"><text:p>Item</text:p></table:table-cell><table:table-cell office:value-type="float" office:value="3"><text:p>3</text:p></table:table-cell></table:table-row></table:table>"#;
        let z = zip_bytes(&[(b"content.xml", ods.as_bytes(), true, 0x800)]);
        let Some(Body::Table { rows, cut: false, .. }) = read_as("ods", "ods", &z) else { panic!("ods: no table") };
        assert_eq!(rows, [["Item", "3"]]);
        // deleted text and comments are no part of the body
        let odt = r#"<office:text><text:tracked-changes><text:changed-region><text:deletion><text:p>gone</text:p></text:deletion></text:changed-region></text:tracked-changes><text:p>one<office:annotation office:name="1"><dc:creator>me</dc:creator><text:p>note</text:p></office:annotation> two<office:annotation-end office:name="1"/> three</text:p></office:text>"#;
        let z = zip_bytes(&[(b"content.xml", odt.as_bytes(), true, 0x800)]);
        assert_eq!(text_of("odtnotes", "odt", &z), "one two three");
    }

    // An OpenDocument note is stored inside its sentence, a reading next to its word: both come after the body, so
    // sentences, words and table rows stay whole. Heads in F3 only.
    #[test]
    fn office_open_document_notes() {
        let p = |x: &str| format!("<text:p>{x}</text:p>");
        let note = |class: &str, body: &str| {
            format!(r#"<text:note text:id="n1" text:note-class="{class}"><text:note-citation>1</text:note-citation><text:note-body>{body}</text:note-body></text:note>"#)
        };
        let foot = |t: &str| note("footnote", &p(t));
        let ruby = |base: &str, rt: &str| format!("<text:ruby><text:ruby-base>{base}</text:ruby-base><text:ruby-text>{rt}</text:ruby-text></text:ruby>");
        let row = |a: &str, b: &str| {
            let cell = |x: &str| format!("<table:table-cell>{}</table:table-cell>", p(x));
            format!("<table:table><table:table-row>{}{}</table:table-row></table:table>", cell(a), cell(b))
        };
        let memo = "<office:annotation><dc:creator>me</dc:creator><text:p>메모</text:p></office:annotation>";
        // name, the document's inside, then its body, notes and readings
        let cases = [
            ("foot", p(&format!("금액은 {}천만 원", foot("부가세 별도"))), "금액은 천만 원", "부가세 별도", ""),
            ("end", p(&format!("본문{} 이어짐", note("endnote", &p("출처")))) + &p("끝"), "본문 이어짐\n끝", "출처", ""),
            ("two", p(&format!("가{}나", note("footnote", &(p("하나") + &p("둘"))))), "가나", "하나\n둘", ""),
            ("cell", row("볼펜", &format!("500{}원", foot("할인가"))) + &p("끝"), "볼펜\t500원\n끝", "할인가", ""),
            ("cells", row(&format!("가{}", foot("하나")), &format!("나{}", foot("둘"))), "가\t나", "하나\t둘", ""),
            // the body's own tabs, breaks and rows leave nothing among the notes
            ("tabs", p(&format!("<text:tab/>가<text:tab/>{}나<text:line-break/>다", foot("단서"))) + &row("라", "마"), "\t가\t나\n다\n라\t마", "단서", ""),
            ("ruby", p(&(ruby("漢字", "かんじ") + "を")) + &p(&(ruby("東", "とう") + &ruby("京", "きょう"))), "漢字を\n東京", "", "かんじ\nとう きょう"),
            ("inside", p(&format!("가{}나", foot(&format!("{}記{memo}", ruby("注", "ちゅう"))))), "가나", "注記", "ちゅう"),
            ("deleted", format!("<text:tracked-changes>{}</text:tracked-changes>", p(&(foot("지움") + &ruby("古", "ふる")))) + &p("가"), "가", "", ""),
            ("none", p(&format!("하나{memo} 둘")) + &p("") + &p("셋"), "하나 둘\n\n셋", "", ""),
        ];
        for (name, inside, body, notes, readings) in cases {
            let z = zip_bytes(&[(b"content.xml", format!("<office:text>{inside}</office:text>").as_bytes(), true, 0x800)]);
            let (mut shown, mut words) = (body.to_string(), body.to_string());
            for (part, head) in [(notes, tr("Footnotes and endnotes", "각주·미주")), (readings, tr("Phonetic guides", "윗주"))] {
                if !part.is_empty() {
                    shown += &format!("\n\n── {head} ──\n{part}");
                    words += &format!("\n{part}");
                }
            }
            for ext in ["odt", "odp"] {
                assert_eq!(text_of(&format!("odnotes_{name}"), ext, &z), shown, "{name}.{ext}");
                let path = std::env::temp_dir().join(format!("grids_odnotes_{}_{name}.{ext}", std::process::id()));
                std::fs::write(&path, &z).unwrap();
                let got = office_words(path.to_str().unwrap());
                let _ = std::fs::remove_file(&path);
                assert_eq!(got.as_deref(), Some(words.as_str()), "{name}.{ext}");
            }
        }
        // cut anywhere: it ends, with no panic
        let xml = p(&format!("{}{}字", ruby("漢", "かん"), foot(&ruby("注", "ちゅう"))));
        for i in (0..xml.len()).filter(|&i| xml.is_char_boundary(i)) {
            let _ = read_as("odcut", "odt", &zip_bytes(&[(b"content.xml", &xml.as_bytes()[..i], false, 0x800)]));
        }
    }

    // A table's row is one line, also a first one whose first cell is empty.
    #[test]
    fn office_tables() {
        let table = |ns: &str, open: &str, close: &str| {
            let cell = |t: &str| format!("<{ns}:tc>{open}<{ns}:p><{ns}:r><{ns}:t>{t}</{ns}:t></{ns}:r></{ns}:p>{close}</{ns}:tc>");
            let row = |a: &str, b: &str| format!("<{ns}:tr>{}{}</{ns}:tr>", cell(a), cell(b));
            format!("<{ns}:tbl>{}{}</{ns}:tbl>", row("", "단가"), row("볼펜", "500"))
        };
        let doc = format!("<w:document><w:body>{}<w:p><w:r><w:t>끝</w:t></w:r></w:p></w:body></w:document>", table("w", "", ""));
        let z = zip_bytes(&[(b"word/document.xml", doc.as_bytes(), true, 0x800)]);
        assert_eq!(text_of("wordtable", "docx", &z), "\t단가\n볼펜\t500\n끝");
        let slide = table("a", "<a:txBody>", "</a:txBody>");
        let z = zip_bytes(&[(b"ppt/slides/slide1.xml", slide.as_bytes(), true, 0x800)]);
        let label = tr("Slide", "슬라이드");
        assert_eq!(text_of("slidetable", "pptx", &z), format!("── {label} 1 ──\n\t단가\n볼펜\t500"));
        let odt = "<office:text><table:table><table:table-column/><table:table-row><table:table-cell><text:p/></table:table-cell><table:table-cell><text:p>단가</text:p></table:table-cell></table:table-row></table:table><text:p>끝</text:p></office:text>";
        let z = zip_bytes(&[(b"content.xml", odt.as_bytes(), true, 0x800)]);
        assert_eq!(text_of("odttable", "odt", &z), "\t단가\n끝");
    }

    #[test]
    fn office_unreadable() {
        // None sends the preview on to the file's card
        assert!(read_as("plain", "docx", b"not a zip at all").is_none());
        let z = zip_bytes(&[(b"word/styles.xml", b"<w:styles/>", false, 0x800)]);
        assert!(read_as("nobody", "docx", &z).is_none());
        assert!(read_as("noodf", "odt", &z).is_none());
        let z = zip_bytes(&[(b"content.xml", b"\x01\x02 locked", false, 0x800)]);
        assert!(read_as("locked", "ods", &z).is_none());
        let gone = std::env::temp_dir().join(format!("grids_office_{}_missing.docx", std::process::id()));
        assert!(office_text(gone.to_str().unwrap(), "docx").is_none());
    }

    #[test]
    fn document_limit() {
        let mut exact = "a".repeat(TEXT_MAX);
        let mut cut = false;
        limit_document(&mut exact, &mut cut);
        assert_eq!((exact.len(), cut), (TEXT_MAX, false));
        // "한" is three bytes from one byte before the limit: cut before it, not inside it
        let mut over = "a".repeat(TEXT_MAX - 1) + "한";
        limit_document(&mut over, &mut cut);
        assert_eq!((over.len(), cut), (TEXT_MAX - 1, true));
        assert!(over.ends_with('a'));
    }

    // Find in files reads every sheet, hidden ones too, long cells to their end, numbers and dates as F3 shows them.
    #[test]
    fn office_words_reads_sheets() {
        let words = |name: &str, bytes: &[u8]| {
            let path = std::env::temp_dir().join(format!("grids_words_{}_{name}", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            let got = office_words(path.to_str().unwrap());
            let _ = std::fs::remove_file(&path);
            got
        };
        let long = "가".repeat(CELL_MAX) + "끝말";
        let strings = format!("<sst><si><t>한빛상사</t></si><si><t>{long}</t></si><si><t>숨은 글</t></si></sst>");
        let styles = r#"<styleSheet><cellXfs><xf numFmtId="0"/><xf numFmtId="3"/><xf numFmtId="14"/></cellXfs></styleSheet>"#;
        let book = r#"<workbook><sheets><sheet name="A" r:id="a"/><sheet name="B" r:id="b"/><sheet name="H" state="hidden" r:id="c"/></sheets></workbook>"#;
        let sheet = |rows: &str| format!("<worksheet><sheetData>{rows}</sheetData></worksheet>");
        // the first string in two cells: one line all the same
        let one = sheet(r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row><row r="3"><c r="A3" t="s"><v>0</v></c><c r="C3" s="1"><v>1234567</v></c><c r="D3" s="2"><v>46354</v></c></row>"#);
        let two = sheet(r#"<row r="1"><c r="B1" t="str"><f>A1</f><v>수식 글</v></c><c r="C1" t="inlineStr"><is><t>둘째 시트</t></is></c></row>"#);
        let hidden = sheet(r#"<row r="1"><c r="A1" t="s"><v>2</v></c><c r="B1"><v>777</v></c></row>"#);
        let parts: [(&[u8], &[u8], bool, u16); 7] = [
            (b"xl/workbook.xml", book.as_bytes(), true, 0x800),
            (b"xl/sharedStrings.xml", strings.as_bytes(), true, 0x800),
            (b"xl/styles.xml", styles.as_bytes(), true, 0x800),
            (b"xl/worksheets/sheet1.xml", one.as_bytes(), true, 0x800),
            (b"xl/worksheets/_rels/sheet1.xml.rels", b"<Relationships/>", true, 0x800),
            (b"xl/worksheets/Sheet2.xml", two.as_bytes(), true, 0x800),
            (b"xl/worksheets/sheet3.xml", hidden.as_bytes(), true, 0x800),
        ];
        let z = zip_bytes(&parts);
        let want = format!("한빛상사\n{long}\n숨은 글\n1,234,567\t2026-11-28\n수식 글\t둘째 시트\n777");
        for name in ["a.xlsx", "a.XLSM", "a.xltx"] {
            assert_eq!(words(name, &z).as_deref(), Some(want.as_str()), "{name}");
        }
        // a sheet that can't be unpacked is told, so find in files doesn't keep what is left; a part that isn't there is not
        let lost = |name: &str, bytes: &[u8]| {
            let path = std::env::temp_dir().join(format!("grids_words_{}_{name}", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            let mut lost = false;
            let got = office_words_lost(path.to_str().unwrap(), &mut lost);
            let _ = std::fs::remove_file(&path);
            (got.is_some(), lost)
        };
        let mut bad = zip_bytes(&parts[3..4]);
        assert_eq!(lost("whole.xlsx", &bad), (true, false));
        bad[0] = 0; // its local header
        assert_eq!(lost("bad.xlsx", &bad), (true, true));

        // notes, comments, text boxes, charts and SmartArt come after the sheets, wherever they are in the ZIP
        let para = |t: &str| format!("<a:p><a:r><a:t>{t}</a:t></a:r></a:p>");
        let (shape, title, art) = (para("글상자 글"), para("차트 제목"), para("조직도"));
        let shape = format!("<mc:Choice>{shape}</mc:Choice><mc:Fallback>{shape}</mc:Fallback>");
        let notes = r#"<comments><commentList><comment ref="A1"><text><r><t>단가 </t></r><r><t>재확인</t></r></text></comment><comment ref="B1"><text><t>notice ?linkid=870924 확인 요청</t></text></comment></commentList></comments>"#;
        let threaded = r#"<ThreadedComments><threadedComment ref="B1"><text>확인 요청</text></threadedComment></ThreadedComments>"#;
        let extra: [(&[u8], &[u8], bool, u16); 6] = [
            (b"xl/comments1.xml", notes.as_bytes(), true, 0x800),
            (b"xl/threadedComments/threadedComment1.xml", threaded.as_bytes(), true, 0x800),
            (b"xl/drawings/drawing1.xml", shape.as_bytes(), true, 0x800),
            (b"xl/charts/chart1.xml", title.as_bytes(), true, 0x800),
            (b"xl/diagrams/data1.xml", art.as_bytes(), true, 0x800),
            (b"xl/diagrams/drawing1.xml", art.as_bytes(), true, 0x800),
        ];
        let z = zip_bytes(&[&extra[..], &parts[..]].concat());
        let want = want + "\n단가 재확인\n확인 요청\n글상자 글\n차트 제목\n조직도";
        assert_eq!(words("d.xlsx", &z).as_deref(), Some(want.as_str()));

        let ods = concat!(
            "<office:spreadsheet><table:tracked-changes><table:change-track-table-cell><text:p>지운 글</text:p></table:change-track-table-cell></table:tracked-changes>",
            "<table:table><table:table-row><table:table-cell><text:p>첫 시트</text:p></table:table-cell>",
            "<table:table-cell><office:annotation><text:p>메모</text:p></office:annotation><text:p>1,234</text:p></table:table-cell></table:table-row></table:table>",
            "<table:table><table:table-row><table:table-cell><text:p>둘째 시트</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet>"
        );
        let z = zip_bytes(&[(b"content.xml", ods.as_bytes(), true, 0x800)]);
        assert_eq!(words("b.ods", &z).as_deref(), Some("첫 시트\t1,234\n둘째 시트"));

        // not a ZIP, as an Excel file with a password isn't
        for name in ["c.xlsx", "c.xlsm", "c.xltx", "c.ods"] {
            assert_eq!(words(name, b"not a document"), None, "{name}");
        }
    }

    // Find in files reads an HWP's or HWPX's body, or nothing: never the short preview text in its place.
    #[test]
    fn office_words_reads_hwp() {
        use windows::Win32::System::Com::StructuredStorage::StgCreateStorageEx;
        let at = |name: &str| std::env::temp_dir().join(format!("grids_words_{}_{name}", std::process::id())).to_str().unwrap().to_string();
        let words = |path: String| {
            let got = office_words(&path);
            let _ = std::fs::remove_file(&path);
            got
        };
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let zip = |name: &str, part: &str, data: &str| {
            std::fs::write(at(name), zip_bytes(&[(part.as_bytes(), data.as_bytes(), true, 0x800)])).unwrap();
            words(at(name))
        };
        assert_eq!(zip("a.HWPX", "Contents/section0.xml", "<hs:sec><hp:p><hp:t>가나</hp:t></hp:p></hs:sec>"), Some("가나\n".into()));
        // a footnote in the middle of a sentence doesn't break it
        let noted = "<hs:sec><hp:p><hp:run><hp:t>계약 금액은 </hp:t><hp:ctrl><hp:footNote><hp:subList><hp:p><hp:run><hp:t>부가세 별도</hp:t></hp:run></hp:p></hp:subList></hp:footNote></hp:ctrl><hp:t>천만 원</hp:t></hp:run></hp:p></hs:sec>";
        assert_eq!(zip("note.hwpx", "Contents/section0.xml", noted), Some("계약 금액은 천만 원\n부가세 별도\n".into()));
        assert!(!zip("b.hwpx", "Preview/PrvText.txt", "short").unwrap_or_default().contains("short"));
        for name in ["c.hwp", "c.hwpx"] {
            std::fs::write(at(name), b"not a document").unwrap();
            assert_eq!(words(at(name)), None, "{name}");
        }
        // a small HWP: FileHeader with these flags, PrvText and one section in `store`
        let make = |name: &str, flags: u32, store: &str, section: &[u8]| {
            unsafe {
                let mode = STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE;
                let put = |s: &IStorage, name: &str, b: &[u8]| {
                    let st = s.CreateStream(&HSTRING::from(name), mode, 0, 0).unwrap();
                    st.Write(b.as_ptr() as _, b.len() as u32, None).ok().unwrap();
                };
                let mut p: *mut std::ffi::c_void = std::ptr::null_mut();
                StgCreateStorageEx(&HSTRING::from(at(name)), mode, STGFMT_STORAGE, 0, None, None, &IStorage::IID, &mut p).unwrap();
                let stg = IStorage::from_raw(p);
                let mut head = [0u8; 256];
                head[36..40].copy_from_slice(&flags.to_le_bytes());
                put(&stg, "FileHeader", &head);
                put(&stg, "PrvText", &"short".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>());
                let body = stg.CreateStorage(&HSTRING::from(store), mode, 0, 0).unwrap();
                put(&body, "Section0", section);
            } // closed here: nothing else can open the file until then
        };
        let hwp = |name: &str, flags: u32, store: &str, section: &[u8]| {
            make(name, flags, store, section);
            words(at(name))
        };
        let plain = crate::docparse::hwp_text_record(0, "본문 바늘");
        let packed = miniz_oxide::deflate::compress_to_vec(&plain, 6);
        assert_eq!(hwp("d.hwp", 0, "BodyText", &plain), Some("본문 바늘\n".into()));
        assert_eq!(hwp("e.hwp", 1, "BodyText", &packed), Some("본문 바늘\n".into()));
        // a distribution-only section: a record of 256 bytes, all zero here, and the rest in AES-128-ECB under the key
        // those bytes give. Encrypted by Windows, a block at a time: not by the code that decrypts it
        let lock = |b: &[u8]| {
            let key = [&[0x26; 4][..], &[0xF6; 6], &[0x97; 6]].concat();
            let mut v = (28u32 | 256 << 20).to_le_bytes().to_vec();
            v.resize(4 + 256, 0);
            for part in b.chunks(16) {
                let mut block = part.to_vec();
                block.resize(16, 0);
                v.extend(crate::pdftext::aes(&key, &[0; 16], &block, true).unwrap());
            }
            v
        };
        let locked = lock(&plain);
        assert_eq!(hwp("g.hwp", 4, "ViewText", &locked), Some("본문 바늘\n".into()));
        assert_eq!(hwp("h.hwp", 5, "ViewText", &lock(&packed)), Some("본문 바늘\n".into()));
        // a password; distribution-only without its ViewText, with a damaged first record, or with nothing but an empty line
        let empty = lock(&crate::docparse::hwp_text_record(0, ""));
        for (flags, store, section) in [(2, "BodyText", &plain), (6, "ViewText", &locked), (4, "BodyText", &plain), (4, "ViewText", &plain), (4, "ViewText", &empty)] {
            assert_eq!(hwp("f.hwp", flags, store, section), None, "{flags} {store}");
        }
        // found, but still not handed out whole to the comparison
        make("i.hwp", 4, "ViewText", &locked);
        assert_eq!(unsafe { doc_text(&at("i.hwp")) }, Err(tr("password-protected or distribution-only", "암호가 걸렸거나 배포용 문서")));
        let _ = std::fs::remove_file(at("i.hwp"));
        if com { unsafe { CoUninitialize() } }
    }

    // Compared text: a part that can't be read, or is read short, is never passed off as the whole.
    #[test]
    fn doc_text_is_honest() {
        let read = |name: &str, bytes: &[u8]| {
            let path = std::env::temp_dir().join(format!("grids_doctext_{}_{name}", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            let got = unsafe { doc_text(path.to_str().unwrap()) };
            let _ = std::fs::remove_file(&path);
            got
        };
        let slide = |t: &str| format!("<p:sld><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:sld>");
        let (one, two) = (slide("One"), slide("Two"));
        let mut deck = zip_bytes(&[(b"ppt/slides/slide1.xml", one.as_bytes(), false, 0x800), (b"ppt/slides/slide2.xml", two.as_bytes(), false, 0x800)]);
        assert_eq!(read("a.pptx", &deck), Ok(("One\n\nTwo".to_string(), false)));
        // the second slide's local header damaged: that slide is lost, and it says so
        let at = (4..deck.len()).find(|&i| deck[i..].starts_with(b"PK\x03\x04")).unwrap();
        deck[at] = 0;
        assert_eq!(read("b.pptx", &deck), Ok(("One".to_string(), true)));
        let sec = "<hs:sec><hp:p><hp:t>가나</hp:t></hp:p></hs:sec>";
        assert_eq!(read("a.hwpx", &zip_bytes(&[(b"Contents/section0.xml", sec.as_bytes(), true, 0x800)])), Ok(("가나\n".to_string(), false)));
        // only the short preview text there: not compared
        assert!(read("b.hwpx", &zip_bytes(&[(b"Preview/PrvText.txt", b"short", false, 0x800)])).is_err());
        for name in ["c.hwp", "c.hwpx", "c.docx"] {
            assert!(read(name, b"not a document").is_err(), "{name}");
        }
        assert_eq!(read("a.txt", b"a\r\nb"), Ok(("a\r\nb".to_string(), false)));
        assert_eq!(read("b.txt", &vec![b'a'; COMPARE_MAX + 1]).map(|(t, cut)| (t.len(), cut)), Ok((COMPARE_MAX, true)));
        assert!(read("c.txt", b"a\0b").is_err());
        for (names, ok) in [("a.HWP a.hwpx a.docm a.pptx a.txt a.rs a.csv a.md", true), ("a.xlsx a.doc a.pdf a.png a.zip", false)] {
            for name in names.split(' ') {
                assert_eq!(has_doc_text(name), ok, "{name}");
            }
        }
    }

    // End in the preview: what is cut from the middle of a file starts at a whole line, in each encoding.
    #[test]
    fn tail_starts_at_a_line() {
        let text = |head: &[u8], b: &[u8]| crate::docparse::decode_text_cp(&whole_lines(head, b), 949);
        let utf8 = "첫 줄\r\n둘째 줄\r\n셋째".as_bytes();
        assert_eq!(text(utf8, &utf8[1..]), "둘째 줄\r\n셋째"); // starts inside a character
        assert_eq!(text(b"\xEF\xBB\xBFa", &utf8[1..]), "둘째 줄\r\n셋째");
        assert_eq!(text(b"\xB0\xA1", b"\xA1\n\xB3\xAA\n\xB4\xD9"), "나\n다"); // CP949
        // UTF-16: a line break's two bytes also stand across two characters, at an odd place
        let units = |t: &str| t.encode_utf16().collect::<Vec<_>>();
        let le: Vec<u8> = units("\u{0A41}\u{4100}가\n다\n라").iter().flat_map(|u| u.to_le_bytes()).collect();
        let be: Vec<u8> = units("\u{4100}\u{0A41}가\n다\n라").iter().flat_map(|u| u.to_be_bytes()).collect();
        assert_eq!(text(&[0xFF, 0xFE, 0], &le), "다\n라");
        assert_eq!(text(&[0xFE, 0xFF, 0], &be), "다\n라");
        // one endless line stays, also when its line end is all that follows; only the cut character goes
        assert_eq!(text(b"a", &"가나다".as_bytes()[1..]), "나다");
        assert_eq!(text(b"a", b"abc\n"), "abc\n");
        assert_eq!(text(b"\xB0\xA1", b"\xB0\xA1\xB3\xAA"), "가나");

        assert_eq!((last_lines("a\nb\nc", 2), last_lines("a\nb\nc\n", 2)), ("b\nc", "b\nc\n"));
        assert_eq!((last_lines("a\nb", 2), last_lines("a\n\n\n", 1), last_lines("", 1)), ("a\nb", "\n", ""));
    }

    #[test]
    fn tail_of_a_file() {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!("grids_tail_{}.log", std::process::id()));
        let p = path.to_str().unwrap();
        std::fs::write(&path, b"one\ntwo\nsix\n").unwrap();
        let (fits, cut, odd) = (read_tail(p, 12), read_tail(p, 8), read_tail(p, 7));
        // asked again after the log grew: the new line is there
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"new\n").unwrap();
        let grown = read_tail(p, 8);
        // more lines than are laid out, in a file read whole; then one all of which fits
        std::fs::write(&path, "x\n".repeat(TEXT_LINES) + "end").unwrap();
        let (end, code, front) = (text_body(p, TextKind::Plain, true), text_body(p, TextKind::Code(Lang::None), true), text_body(p, TextKind::Plain, false));
        std::fs::write(&path, b"a\nb").unwrap();
        let small = text_body(p, TextKind::Markdown, true);
        let _ = std::fs::remove_file(&path);
        assert_eq!(fits, Some((b"one\ntwo\nsix\n".to_vec(), false)));
        assert_eq!((cut, odd), (Some((b"six\n".to_vec(), true)), Some((b"six\n".to_vec(), true))));
        assert_eq!(grown, Some((b"new\n".to_vec(), true)));
        assert!(matches!(end, Some(Body::Text { text, kind: TextKind::Tail { code: false }, cut: true }) if text.lines().count() == TEXT_LINES && text.ends_with("x\nend")));
        assert!(matches!(code, Some(Body::Text { kind: TextKind::Tail { code: true }, .. })));
        assert!(matches!(front, Some(Body::Text { kind: TextKind::Plain, cut: false, .. })));
        assert!(matches!(small, Some(Body::Text { text, kind: TextKind::Markdown, cut: false }) if text == "a\nb"));
        for (names, ok) in [("a.log a.sql a.svg a.md a.xyz LICENSE", true), ("a.html a.eml a.csv a.docx a.pdf", false)] {
            for name in names.split(' ') {
                assert_eq!(has_tail(name), ok, "{name}");
            }
        }
    }
}
