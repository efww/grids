use crate::*;
use std::collections::BTreeMap;
use std::io::Read as _;
use std::os::windows::fs::MetadataExt;
use std::sync::atomic::AtomicU64;
use windows::Win32::UI::Controls::{EM_SETCUEBANNER, MEASUREITEMSTRUCT};

// ---------- Alt+F7: find text inside the files of this folder and its subfolders ----------
// Total Commander's Find text (Alt+F7), VS Code's Ctrl+Shift+F: every other finder in Grids looks at names only.
// One worker walks the pane's folder and, with up to three helpers, reads its files a batch at a time (ripgrep, VS Code);
// each search has a generation, so a newer one, or closing, stops the last. Texts over GR_FILE_MAX come after all the
// others, one at a time and a piece at a time (klogg, ripgrep). The rows of a finished one, or of one left by Enter
// or at its large files, stay in GR_JOB for the next Alt+F7 (KEPT).
// Rows come through GR_JOB (a lock, never a pointer in a message), read by the popup on a timer: a late worker's go
// nowhere. The popup is the Ctrl+P one's frame with a progress line under it.

pub(crate) const ID_GREP: usize = 1161; // ⇄ menu (1160 is TIMER_SHELL)
const GR_EDIT: i32 = 1;
const GR_LIST: i32 = 2;
pub(crate) const GR_ROWS: usize = 12;
const TIMER_TYPE: usize = 1; // on the popup: typing stopped (0.3 s), or a wait for a stuck worker
const TIMER_POLL: usize = 2; // on the popup: the worker's rows and counts
pub(crate) const GR_FILE_MAX: u64 = 16 << 20; // read whole; a larger text in pieces, no line of it longer than this
pub(crate) const GR_HUGE_MAX: u64 = 4 << 30;
const GR_RTF_MAX: u64 = 64 << 20; // an .rtf is read whole: its pictures are written in letters, so a short document can be large
const GR_PDF_MAX: u64 = 64 << 20; // a PDF is read whole too
pub(crate) const GR_DOC_MAX: u64 = 64 << 20; // and a Word or Excel 97–2003 .doc or .xls
const GR_PIECE: usize = 4 << 20;
pub(crate) const GR_FILES_MAX: usize = 50_000;
pub(crate) const GR_HITS_MAX: usize = 500;
const GR_STUCK_MAX: usize = 2; // workers left hanging on a dead share before a new search waits for them
const GR_BATCH: usize = 64; // files read together
const GR_BATCH_ALL: usize = 1000; // with the ones only counted
const GR_BATCH_WAIT: Duration = Duration::from_millis(150); // a file found on a slow share isn't held longer
const GR_LIGHT_MAX: u64 = 1 << 20; // larger texts, and documents, are read one at a time (memory)
const GR_WORDS_MAX: usize = 32 << 20; // the documents' words kept for the next search
const OFFICE: [&str; 15] = ["docx", "docm", "dotx", "xlsx", "xlsm", "xltx", "pptx", "pptm", "ppsx", "potx", "odt", "ods", "odp", "hwp", "hwpx"]; // each one office_words reads
const BINARY: [&str; 26] = ["exe", "dll", "sys", "msi", "obj", "lib", "pdb", "jpg", "jpeg", "png", "gif", "bmp", "webp", "heic", "ico", "mp3", "mp4", "mkv", "avi", "mov", "wav", "flac", "zip", "7z", "rar", "iso"]; // never opened

/// A file found: its folder whole and under the searched one ("" for that folder), the first matching line's
/// number (none for Word / Excel / PowerPoint / OpenDocument / HWP / RTF, mail and a web page's visible text: their
/// lines mean nothing; a PDF's is the page) and words round the match (before, match, after), and how many more lines match.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GrHit { pub(crate) name: String, pub(crate) dir: String, pub(crate) rel: String, pub(crate) line: Option<usize>, pub(crate) cut: [String; 3], pub(crate) more: usize }

/// Capped: stopped at GR_FILES_MAX or GR_HITS_MAX, not everything was looked at. Wait: an earlier worker still
/// hangs, this search starts once it lets go. Left: Enter or a click on a row went to a file before the end, or the
/// popup closed while the large files were read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum GrState { #[default] Idle, Run, Done, Capped, Wait, Left }

/// The counts the progress line shows: files looked at, too large (or a large one not read to its end), online-only;
/// folders not read (to their end); files that couldn't be read (a password, damaged, locked, no permission); PDFs
/// without text that can be read (a scan, a password).
type Counts = [usize; 6];

/// The large file being read: which one, of how many, its name, how much of it is read (%).
type Reading = (usize, usize, String, u64);

#[derive(Default)]
struct Job { gen: u64, hits: Vec<GrHit>, n: Counts, large: Option<Reading>, end: Option<GrState> }

static GR_JOB: Mutex<Job> = Mutex::new(Job { gen: 0, hits: Vec::new(), n: [0; 6], large: None, end: None });
static GR_GEN: AtomicU64 = AtomicU64::new(0);
static GR_LIVE: AtomicUsize = AtomicUsize::new(0);

fn job<R>(f: impl FnOnce(&mut Job) -> R) -> R { f(&mut GR_JOB.lock().unwrap_or_else(|e| e.into_inner())) }

/// Mail: an .eml, or a web page saved as one (.mht), decoded (mail_words). Doc: a .doc, .dot, .xls, .xlt or Outlook
/// .msg, whose first bytes say what it is (is_ole). Large: a text read in pieces, or one of those, after the others. Big: never opened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum GrKind { Text, Office, Doc, Pdf, Mail, Large, Big, Online, Skip }

/// What a file is to the search, from its folder listing alone (never opened here): hidden ones follow the
/// panes' hidden items setting, known binaries are left out, online-only files are counted, not downloaded.
pub(crate) fn gr_kind(name: &str, size: u64, attr: u32, show_hidden: bool) -> GrKind {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match () {
        _ if attr & 0x2 != 0 && !show_hidden => GrKind::Skip,
        _ if BINARY.contains(&ext.as_str()) => GrKind::Skip,
        _ if cloud_only(attr) => GrKind::Online,
        _ if OFFICE.contains(&ext.as_str()) => GrKind::Office,
        // decoded whole, never in pieces: a larger one is counted as skipped
        _ if matches!(ext.as_str(), "eml" | "mht" | "mhtml") => if size > GR_FILE_MAX { GrKind::Big } else { GrKind::Mail },
        _ if ext == "rtf" => if size > GR_RTF_MAX { GrKind::Big } else { GrKind::Text },
        _ if ext == "pdf" => if size > GR_PDF_MAX { GrKind::Big } else { GrKind::Pdf },
        _ if size > GR_HUGE_MAX => GrKind::Big,
        _ if size > GR_FILE_MAX => GrKind::Large,
        _ if matches!(ext.as_str(), "doc" | "dot" | "xls" | "xlt" | "msg") => GrKind::Doc,
        _ => GrKind::Text,
    }
}

/// Where `q` is in `line`, as (byte offset, byte length) in `line` itself: ASCII ignoring ASCII case, anything
/// else by to_lowercase, a character at a time (a lower-cased copy's offsets would not be the line's).
pub(crate) fn gr_find(line: &str, q: &str) -> Option<(usize, usize)> {
    if q.is_ascii() {
        return find_ci(line, q).filter(|_| !q.is_empty()).map(|at| (at, q.len()));
    }
    let want: Vec<char> = q.chars().flat_map(char::to_lowercase).collect();
    if !line.to_lowercase().contains(&want.iter().collect::<String>()) {
        return None;
    }
    find_lower(line, &want)
}

/// The first place `want` (lower case) is in `line`, by to_lowercase a character at a time.
fn find_lower(line: &str, want: &[char]) -> Option<(usize, usize)> {
    line.char_indices().find_map(|(at, _)| {
        let mut k = 0;
        for (off, c) in line[at..].char_indices() {
            for l in c.to_lowercase() {
                (want.get(k) == Some(&l)).then_some(())?;
                k += 1;
            }
            if k == want.len() {
                return Some((at, off + c.len_utf8()));
            }
        }
        None
    })
}

/// The keyboard's own space, quote or hyphen for one Word or Hangul puts in its place (curly quotes, no-break and
/// wide spaces, dashes); any other character as it is. One for one, so places can be counted across.
fn plain_char(c: char) -> char {
    match c {
        '\u{A0}' | '\u{2002}'..='\u{200A}' | '\u{202F}' | '\u{3000}' => ' ',
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{201C}' | '\u{201D}' => '"',
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        _ => c,
    }
}

/// gr_find, then, only where it finds nothing, whatever shape the quotes, spaces and hyphens have on either side.
fn gr_find_loose(line: &str, q: &str) -> Option<(usize, usize)> {
    let hit = gr_find(line, q);
    if hit.is_some() || line.is_ascii() && q.is_ascii() {
        return hit;
    }
    let odd = |s: &str| s.chars().any(|c| plain_char(c) != c);
    if !odd(q) && !(q.contains([' ', '\'', '"', '-']) && odd(line)) {
        return None; // most lines: no copy
    }
    let plain = |s: &str| s.chars().map(plain_char).collect::<String>();
    let copy = plain(line);
    let (at, len) = gr_find(&copy, &plain(q))?;
    // the copy's bytes are not the line's, its characters are
    let byte = |end: usize| line.char_indices().nth(copy[..end].chars().count()).map_or(line.len(), |(i, _)| i);
    let from = byte(at);
    Some((from, byte(at + len) - from))
}

pub(crate) const FIND_MAX: usize = 9999; // matches counted in the preview's text

/// Every place `q` is in `text`, as gr_find_loose compares, from and to in UTF-16 units (an edit's own count), at
/// most FIND_MAX. One pass over the whole text: gr_find would lower-case the rest of an endless line for every match.
pub(crate) fn find_all(text: &str, q: &str) -> Vec<(usize, usize)> {
    // plain_char changes no character's UTF-16 length, so the places are the text's own
    let plain = |s: &str| s.chars().map(plain_char).collect::<String>();
    let (text, q) = (plain(text), plain(q));
    let want: Vec<char> = q.chars().flat_map(char::to_lowercase).collect();
    let units = |s: &str| s.encode_utf16().count();
    let (mut hits, mut from, mut unit) = (Vec::new(), 0, 0);
    while !q.is_empty() && hits.len() < FIND_MAX {
        let rest = &text[from..];
        let hit = if q.is_ascii() { find_ci(rest, &q).map(|at| (at, q.len())) } else { find_lower(rest, &want) };
        let Some((at, len)) = hit else { break };
        let a = unit + units(&rest[..at]);
        unit = a + units(&rest[at..at + len]);
        hits.push((a, unit));
        from += at + len;
    }
    hits
}

/// Every place one of `words` is in `text` (gr_find), as byte ranges in order; ones that overlap or touch are one.
pub(crate) fn hit_spans(text: &str, words: &[String]) -> Vec<(usize, usize)> {
    let mut all = Vec::new();
    for w in words {
        let mut from = 0;
        while let Some((at, len)) = gr_find(&text[from..], w) {
            all.push((from + at, from + at + len));
            from += at + len;
        }
    }
    join_spans(all)
}

/// Byte ranges in order; ones that overlap or touch are one.
pub(crate) fn join_spans(mut all: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    all.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (a, b) in all {
        match out.last_mut() {
            Some(l) if a <= l.1 => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The line round a match, about `max` characters: (before, match, after), tabs as spaces, a cut end as "…".
/// The text before keeps at most a third, so the match stays in sight at the start of the row.
pub(crate) fn gr_excerpt(line: &str, at: usize, len: usize, max: usize) -> [String; 3] {
    let clean = |s: &str| s.replace('\t', " ");
    let (before, hit, after) = (clean(&line[..at]), clean(&line[at..at + len]), clean(&line[at + len..]));
    let before = before.trim_start();
    let (n, lead) = (before.chars().count(), max / 3);
    let before = if n > lead { format!("…{}", before.chars().skip(n - lead).collect::<String>()) } else { before.to_string() };
    let room = max.saturating_sub(before.chars().count() + hit.chars().count());
    let after = after.trim_end();
    let after = if after.chars().count() > room { format!("{}…", after.chars().take(room).collect::<String>()) } else { after.to_string() };
    [before, hit, after]
}

/// A file's match: the line's number, the words round it, how many more lines match.
type Found = Option<(Option<usize>, [String; 3], usize)>;

/// What reading a file came to. Err: it couldn't be read, so whether the text is in it isn't known.
type Got<T = Found> = std::result::Result<T, ()>;

/// The first matching line of `text`, numbered or not, and how many more lines match.
fn gr_lines(text: &str, q: &str, numbered: bool) -> Found { gr_lines_by(text, numbered, |line| gr_find_loose(line, q)) }

fn gr_lines_by(text: &str, numbered: bool, find: impl Fn(&str) -> Option<(usize, usize)>) -> Found {
    let mut hits = text.lines().enumerate().filter_map(|(k, line)| find(line).map(|m| (k, line, m)));
    let (k, line, (at, len)) = hits.next()?;
    Some((numbered.then_some(k + 1), gr_excerpt(line, at, len, 120), hits.count()))
}

/// gr_lines in a PDF's words, a page a line. Its spaces are guessed (pdf_words), and a word broken across lines has one
/// in it: where no page has the text as typed, the spaces on both sides don't count.
fn gr_pages(text: &str, q: &str) -> Found {
    let tight = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    gr_lines(text, q, true).or_else(|| {
        let q = tight(q);
        gr_lines_by(text, true, |page| {
            let copy = tight(page);
            let (at, len) = gr_find_loose(&copy, &q)?;
            // the copy's characters are the page's own without its spaces
            let own = page.char_indices().filter(|(_, c)| !c.is_whitespace());
            let hit: Vec<(usize, char)> = own.skip(copy[..at].chars().count()).take(copy[at..at + len].chars().count()).collect();
            let (from, &(last, c)) = (hit.first()?.0, hit.last()?);
            Some((from, last + c.len_utf8() - from))
        })
    })
}

// A text file, and whether its lines are numbered: its first 8 KB decide (looks_text) before the rest is read. RTF,
// whatever its name, gives its words, not numbered. None: not a text. Err: locked or unreadable.
fn gr_text(path: &Path) -> std::io::Result<Option<(String, bool)>> {
    let mut f = std::fs::File::open(path)?;
    let mut b = vec![0u8; 8192];
    let n = f.read(&mut b)?;
    b.truncate(n);
    if !is_rtf(&b) && !looks_text(&b) { return Ok(None); }
    let max = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rtf")) { GR_RTF_MAX } else { GR_FILE_MAX };
    f.take(max).read_to_end(&mut b)?;
    Ok(Some(rtf_words(&b, legacy_cp()).map_or_else(|| (decode_text(&b), true), |t| (t, false))))
}

// An .eml's or .mht's words. None: not a mail, or unreadable.
fn gr_mail(path: &Path) -> Option<String> {
    let mut b = Vec::new();
    std::fs::File::open(path).ok()?.take(GR_FILE_MAX).read_to_end(&mut b).ok()?;
    mail_words(&b)
}

// A document's, PDF's, mail's or web page's size, last write and the UI language (legacy_cp goes by it) when its words were read.
type Stamp = (u64, u64, bool);

/// The words of the documents, mails and web pages read under `root`, for the next search there: in memory only, `bytes` of them.
struct Words { root: Option<PathBuf>, bytes: usize, map: BTreeMap<PathBuf, (Stamp, Arc<String>)> }

impl Words {
    const fn new() -> Words { Words { root: None, bytes: 0, map: BTreeMap::new() } }
}

static GR_WORDS: Mutex<Words> = Mutex::new(Words::new());

fn words(w: &Mutex<Words>) -> std::sync::MutexGuard<'_, Words> { w.lock().unwrap_or_else(|e| e.into_inner()) }

// The words of `path`: the kept ones while the file is as it was, else what `read` gives, kept if it read all of them
// (it sets its flag when not), they fit in GR_WORDS_MAX and `live` still says so. Locked only to look and to put.
fn gr_words(kept: &Mutex<Words>, path: &Path, live: impl Fn() -> bool, read: impl FnOnce(&mut bool) -> Option<String>) -> Option<Arc<String>> {
    // asked of the file, before it is read: a folder's listing may lag behind
    let stamp = std::fs::metadata(path).ok().map(|m| (m.file_size(), m.last_write_time(), KO.load(Ordering::Relaxed)));
    {
        let w = &mut *words(kept);
        match w.map.get(path) {
            Some((s, t)) if Some(*s) == stamp => return Some(t.clone()),
            Some((_, t)) => {
                w.bytes -= t.len();
                w.map.remove(path);
            }
            None => {}
        }
    }
    let mut lost = false;
    let mut text = read(&mut lost)?;
    if !lost && text.len() <= GR_WORDS_MAX { text.shrink_to_fit(); } // `bytes` counts lengths; a larger text is never copied
    let text = Arc::new(text);
    if let Some(stamp) = stamp.filter(|_| !lost) {
        let mut w = words(kept);
        if live() && w.bytes + text.len() <= GR_WORDS_MAX {
            w.bytes += text.len();
            if let Some((_, old)) = w.map.insert(path.to_path_buf(), (stamp, text.clone())) { w.bytes -= old.len(); }
        }
    }
    Some(text)
}

fn has_ext(path: &Path, exts: &[&str]) -> bool { path.extension().is_some_and(|e| exts.iter().any(|x| e.eq_ignore_ascii_case(x))) }

fn is_msg(path: &Path) -> bool { has_ext(path, &["msg"]) }

// Word or Excel 97–2003's own .doc, .dot, .xls or .xlt, or Outlook's .msg, an OLE file: RTF, a web page or text under that
// name is searched as what it is.
fn is_ole(path: &Path) -> bool {
    let mut b = [0u8; 8];
    has_ext(path, &["doc", "dot", "xls", "xlt", "msg"])
        && std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut b)).is_ok()
        && b == OLE_MAGIC
}

// What is in one. Err: a password, Word or Excel 95 or earlier, or damaged. An OLE .msg that is no mail has no words, as a binary.
// Needs COM on this thread.
fn gr_doc(path: &Path, q: &str, live: impl Fn() -> bool) -> Got {
    let t = gr_words(&GR_WORDS, path, live, |lost| unsafe {
        let p = path.to_string_lossy();
        if has_ext(path, &["xls", "xlt"]) { return xls_file_words(&p, lost); }
        if !is_msg(path) { return doc_file_words(&p); }
        msg_read(&p, lost).ok().map(|m| m.and_then(bare_mail).unwrap_or_default())
    }).ok_or(())?;
    Ok(gr_lines(&t, q, false))
}

// A large text, `size` bytes of it (one still being written may have more by now), read `piece` bytes at a time and
// searched up to the last line end so far: what gr_lines finds in it whole. `go` hears how much is read before each
// piece, false stops. None: stopped, or not all of it can be searched (a read error, a line over GR_FILE_MAX, a NUL
// past a head that looked like text).
fn gr_large(f: impl std::io::Read, size: u64, q: &str, piece: usize, mut go: impl FnMut(u64) -> bool) -> Option<Found> {
    let mut f = f.take(size);
    let mut head = Vec::new();
    f.by_ref().take(8192).read_to_end(&mut head).ok()?;
    if !looks_text(&head) { return Some(None); }
    let bom = match head[..] {
        [0xEF, 0xBB, 0xBF, ..] => 3,
        [0xFF, 0xFE, ..] | [0xFE, 0xFF, ..] => 2,
        _ => 0,
    };
    let nl = if head.first() == Some(&0xFF) { [b'\n', 0] } else { [0, b'\n'] }; // UTF-16's, by its BOM
    let mut b = head[..bom].to_vec(); // what isn't searched yet, always behind the BOM: decode_text goes by it
    let mut f = (&head[bom..]).chain(f);
    let (mut read, mut lines, mut found): (u64, usize, Found) = (0, 0, None);
    loop {
        if !go(read) { return None; }
        let had = b.len();
        let n = f.by_ref().take(piece as u64).read_to_end(&mut b).ok()?;
        read += n as u64;
        if bom != 2 && b[had..].contains(&0) { return None; }
        let end = match bom {
            _ if n == 0 => Some(b.len()),
            // whole units only: a lone 0x0A byte may be half of another character
            2 => b[had & !1..].chunks_exact(2).rposition(|c| c == nl).map(|i| (had & !1) + i * 2 + 2),
            _ => b[had..].iter().rposition(|&c| c == b'\n').map(|i| had + i + 1),
        };
        let Some(end) = end else {
            if b.len() > GR_FILE_MAX as usize { return None; }
            continue;
        };
        let text = decode_text(&b[..end]);
        if let Some((line, cut, more)) = gr_lines(&text, q, true) {
            match &mut found {
                Some((.., m)) => *m += more + 1,
                None => found = Some((line.map(|k| k + lines), cut, more)),
            }
        }
        if n == 0 { return Some(found); }
        if found.is_none() { lines += text.lines().count(); }
        b.drain(bom..end);
    }
}

// A file the walk met; `dir`: its folder whole and under the searched one, shared by the folder's files.
#[derive(Clone)]
struct Item { path: PathBuf, name: String, dir: Arc<(String, String)>, kind: GrKind, size: u64 }

// Deleted since its folder was listed. With the folder gone too, the drive or share may have dropped off: not that.
fn gone(path: &Path) -> bool { matches!(path.try_exists(), Ok(false)) && path.parent().is_some_and(Path::exists) }

// What `read` finds in each of `items`, in their order; the ones only counted are Ok(None). Up to `workers` threads, this
// one among them: it alone reads the heavy files, so they never pile up in memory. A file that trips the reader
// couldn't be read, like a locked one. A newer search stops it early: the caller drops the lot then.
fn gr_read(items: &[Item], workers: usize, gen: u64, read: &(impl Fn(&Item) -> Got + Sync)) -> Vec<Got> {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    let out: Vec<OnceLock<Got>> = items.iter().map(|_| OnceLock::new()).collect();
    let (heavy, light): (Vec<usize>, Vec<usize>) = (0..items.len())
        .filter(|&k| matches!(items[k].kind, GrKind::Text | GrKind::Office | GrKind::Doc | GrKind::Pdf | GrKind::Mail))
        .partition(|&k| matches!(items[k].kind, GrKind::Office | GrKind::Doc | GrKind::Pdf) || items[k].size > GR_LIGHT_MAX);
    let next = AtomicUsize::new(0);
    // no words to miss: an empty document, the ~$ file Office keeps beside an open one, a file deleted meanwhile
    let nothing = |it: &Item| it.kind == GrKind::Office && (it.size == 0 || it.name.starts_with("~$")) || gone(&it.path);
    let one = |k: usize| {
        let go = GR_GEN.load(Ordering::Relaxed) == gen;
        if go {
            let got = catch_unwind(AssertUnwindSafe(|| read(&items[k]))).unwrap_or(Err(()));
            _ = out[k].set(if got.is_err() && nothing(&items[k]) { Ok(None) } else { got });
        }
        go
    };
    let lights = || while light.get(next.fetch_add(1, Ordering::Relaxed)).is_some_and(|&k| one(k)) {};
    // a few files aren't worth a thread; one that can't start leaves its share to the others
    let helpers = if light.len() < 8 { 0 } else { workers - 1 };
    std::thread::scope(|s| {
        for _ in 0..helpers {
            _ = std::thread::Builder::new().name("grids-grep".into()).spawn_scoped(s, || {
                // caught here: scope would pass a helper's panic on and end the search
                _ = catch_unwind(AssertUnwindSafe(|| { crate::status::low_mem_priority(); lights() }));
            });
        }
        if heavy.iter().all(|&k| one(k)) { lights(); }
    });
    out.into_iter().map(|o| o.into_inner().unwrap_or(Ok(None))).collect()
}

// Reads a batch and adds its rows and counts in the walk's order; `mute`: the PDFs without text `read` has met so far.
// False: the search is over (a limit, or a newer one).
fn gr_flush(items: Vec<Item>, workers: usize, gen: u64, mute: &AtomicUsize, read: &(impl Fn(&Item) -> Got + Sync)) -> bool {
    let got = gr_read(&items, workers, gen, read);
    job(|j| {
        if j.gen != gen || GR_GEN.load(Ordering::Relaxed) != gen { return false; } // its rows go nowhere
        j.n[5] = mute.load(Ordering::Relaxed);
        for (Item { name, dir, kind, .. }, got) in items.into_iter().zip(got) {
            j.n[0] += 1;
            j.n[1] += (kind == GrKind::Big) as usize;
            j.n[2] += (kind == GrKind::Online) as usize;
            j.n[4] += got.is_err() as usize;
            j.hits.extend(got.ok().flatten().map(|(line, cut, more)| GrHit { name, dir: dir.0.clone(), rel: dir.1.clone(), line, cut, more }));
            if j.hits.len() >= GR_HITS_MAX || j.n[0] >= GR_FILES_MAX {
                j.end = Some(GrState::Capped);
                return false;
            }
        }
        true
    })
}

// Reads the large file `it`, number `k` of `of`, and adds its row; the walk has counted it already. False as gr_flush's.
fn gr_late(it: Item, k: usize, of: usize, q: &str, gen: u64) -> bool {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    let Item { path, name, dir, size, .. } = it;
    let on = |j: &Job| j.gen == gen && GR_GEN.load(Ordering::Relaxed) == gen;
    let go = |read: u64| job(|j| {
        if on(j) { j.large = Some((k, of, name.clone(), (read * 100 / size.max(1)).min(100))); }
        on(j)
    });
    if !go(0) { return false; }
    // not opened: an unreadable file; one that trips the reader wasn't read to its end. Never counted as both
    let (found, unread) = match std::fs::File::open(&path) {
        // a .msg is as large as its attachments, which aren't read
        Ok(_) if is_ole(&path) => match size > GR_DOC_MAX && !is_msg(&path) {
            true => (None, false),
            false => match catch_unwind(AssertUnwindSafe(|| gr_doc(&path, q, || GR_GEN.load(Ordering::Relaxed) == gen))) {
                Ok(Ok(found)) => (Some(found), false),
                _ => (Some(None), !gone(&path)),
            },
        },
        Ok(f) => (catch_unwind(AssertUnwindSafe(|| gr_large(f, size, q, GR_PIECE, go))).unwrap_or_default(), false),
        Err(_) => (Some(None), !gone(&path)),
    };
    job(|j| {
        if !on(j) { return false; }
        j.n[1] += found.is_none() as usize;
        j.n[4] += unread as usize;
        j.hits.extend(found.flatten().map(|(line, cut, more)| GrHit { name, dir: dir.0.clone(), rel: dir.1.clone(), line, cut, more }));
        if j.hits.len() >= GR_HITS_MAX { j.end = Some(GrState::Capped); }
        j.end.is_none()
    })
}

fn gr_walk(root: PathBuf, q: String, hidden: bool, gen: u64, workers: usize) {
    // asked under GR_WORDS' lock: a stopped search neither empties the kept words nor adds to them
    let live = || GR_GEN.load(Ordering::Relaxed) == gen;
    let plain = |it: &Item| {
        let Some((t, numbered)) = gr_text(&it.path).map_err(|_| ())? else { return Ok(None) };
        let hit = gr_lines(&t, &q, numbered);
        let html = it.name.rsplit_once('.').is_some_and(|(_, e)| ["html", "htm", "xhtml"].iter().any(|x| e.eq_ignore_ascii_case(x)));
        if hit.is_some() || !numbered || !html { return Ok(hit); }
        // not in a web page's source: in the text it shows, where no tag, &#code; or line end cuts a sentence
        Ok(gr_words(&GR_WORDS, &it.path, live, |_| Some(html_text(&t))).and_then(|t| gr_lines(&t, &q, false)))
    };
    {
        let mut w = words(&GR_WORDS);
        if live() && w.root.as_ref() != Some(&root) { *w = Words { root: Some(root.clone()), ..Words::new() }; }
    }
    let mute = AtomicUsize::new(0);
    let read = |it: &Item| match it.kind {
        GrKind::Pdf => {
            let t = gr_words(&GR_WORDS, &it.path, live, |lost| Some(pdftext::pdf_words(&std::fs::read(&it.path).ok()?, lost, &live))).ok_or(())?;
            mute.fetch_add((it.size > 0 && t.trim().is_empty()) as usize, Ordering::Relaxed);
            Ok(gr_pages(&t, &q))
        }
        GrKind::Office => gr_words(&GR_WORDS, &it.path, live, |lost| office_words_lost(&it.path.to_string_lossy(), lost)).map(|t| gr_lines(&t, &q, false)).ok_or(()),
        GrKind::Doc if is_ole(&it.path) => gr_doc(&it.path, &q, live),
        GrKind::Mail => gr_words(&GR_WORDS, &it.path, live, |_| gr_mail(&it.path)).map_or_else(|| plain(it), |t| Ok(gr_lines(&t, &q, false))),
        _ => plain(it),
    };
    let flush = |batch: &mut Vec<Item>| gr_flush(std::mem::take(batch), workers, gen, &mute, &read);
    // stopped: a list kept for the next Alt+F7 stays as it was
    let unread = || job(|j| j.n[3] += (j.gen == gen && GR_GEN.load(Ordering::Relaxed) == gen) as usize);
    let mut stack = vec![root.clone()];
    let mut batch: Vec<Item> = Vec::new();
    let mut late: Vec<Item> = Vec::new(); // the large ones: counted with their batch, read once all the others are
    let (mut seen, mut reads, mut since) = (0, 0, Instant::now()); // reads, since: this batch's
    while let Some(dir) = stack.pop() {
        // before a folder that may be slow to open; not at every folder, or small ones would never fill a batch
        if !batch.is_empty() && since.elapsed() >= GR_BATCH_WAIT && !flush(&mut batch) { return; }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            unread();
            continue;
        };
        let rel = dir.strip_prefix(&root).map(|r| r.to_string_lossy().into_owned()).unwrap_or_default();
        let shared = Arc::new((dir.to_string_lossy().into_owned(), rel));
        let (mut subs, mut cut) = (Vec::new(), false);
        for e in until_err(rd, &mut cut) {
            if GR_GEN.load(Ordering::Relaxed) != gen { return; } // a newer search, or the popup closed
            let (Ok(t), Ok(m)) = (e.file_type(), e.metadata()) else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            // is_dir is false for junctions and links: never followed (a loop, or another drive's tree)
            if t.is_dir() && name != ".git" && (hidden || m.file_attributes() & 0x2 == 0) {
                subs.push(e.path());
            }
            if !t.is_file() { continue; }
            if batch.is_empty() { (reads, since) = (0, Instant::now()); }
            let kind = gr_kind(&name, m.len(), m.file_attributes(), hidden);
            seen += 1;
            reads += matches!(kind, GrKind::Text | GrKind::Office | GrKind::Doc | GrKind::Pdf | GrKind::Mail) as usize;
            batch.push(Item { path: e.path(), name, dir: shared.clone(), kind, size: m.len() });
            if kind == GrKind::Large { late.extend(batch.last().cloned()); }
            let full = reads >= GR_BATCH || batch.len() >= GR_BATCH_ALL || seen >= GR_FILES_MAX || since.elapsed() >= GR_BATCH_WAIT;
            if full && !flush(&mut batch) { return; }
        }
        if cut { unread(); }
        stack.extend(subs.into_iter().rev()); // the folder's own files first, then its subfolders in listing order
    }
    if !flush(&mut batch) { return; }
    let of = late.len();
    for (k, it) in late.into_iter().enumerate() {
        if !gr_late(it, k + 1, of, &q, gen) { return; }
    }
    job(|j| j.end = j.end.or((j.gen == gen).then_some(GrState::Done)));
}

/// The progress line under the rows.
pub(crate) fn gr_status(st: GrState, [seen, big, online, unread, locked, mute]: Counts, hits: usize, ko: bool) -> String {
    let n = |v: usize| group_digits(v as u64);
    let mut skip: Vec<String> = Vec::new();
    // first: a narrow window cuts the line's end
    skip.extend((locked > 0).then(|| if ko { format!("못 읽은 파일 {}", n(locked)) } else { format!("{} unreadable file{}", n(locked), if locked == 1 { "" } else { "s" }) }));
    skip.extend((mute > 0).then(|| if ko { format!("글을 읽을 수 없는 PDF {}", n(mute)) } else { format!("{} PDF{} with no readable text", n(mute), if mute == 1 { "" } else { "s" }) }));
    skip.extend((big > 0).then(|| if ko { format!("큰 파일 {}", n(big)) } else { format!("{} large", n(big)) }));
    skip.extend((online > 0).then(|| if ko { format!("온라인 전용 {}", n(online)) } else { format!("{} online-only", n(online)) }));
    skip.extend((unread > 0).then(|| if ko { format!("못 읽은 폴더 {}", n(unread)) } else { format!("{} unreadable folder{}", n(unread), if unread == 1 { "" } else { "s" }) }));
    let skip = if skip.is_empty() { String::new() } else { format!(" · {} {}", if ko { "건너뜀:" } else { "skipped:" }, skip.join(", ")) };
    let files = if ko { format!("{}개 파일", n(hits)) } else { format!("{} file{}", n(hits), if hits == 1 { "" } else { "s" }) };
    match (st, ko) {
        (GrState::Idle, false) => "Type, then Enter (2 or more characters search as you type) · this folder and its subfolders".into(),
        (GrState::Idle, true) => "입력 후 Enter (2글자부터는 치는 대로 찾음) · 이 폴더와 하위 폴더".into(),
        (GrState::Run, false) => format!("Checked {} · {} found", n(seen), n(hits)),
        (GrState::Run, true) => format!("확인 {}개 · {}개 찾음", n(seen), n(hits)),
        (GrState::Done, false) => format!("Done · {files}{skip}"),
        (GrState::Done, true) => format!("끝 · {files}{skip}"),
        (GrState::Capped, false) => format!("Stopped at the limit (50,000 files or 500 results) · {files}{skip}"),
        (GrState::Capped, true) => format!("상한에서 멈춤 (파일 5만 개 또는 결과 500개) · {files}{skip}"),
        (GrState::Left, false) => format!("Stopped early · {files}{skip}"),
        (GrState::Left, true) => format!("찾다 멈춤 · {files}{skip}"),
        (GrState::Wait, false) => "The previous search isn't responding yet (a slow share?) — waiting".into(),
        (GrState::Wait, true) => "이전 검색이 아직 응답 없음 (느린 공유 폴더?) — 기다리는 중".into(),
    }
}

/// The progress line while the large files are read. The name comes last: a long one is cut, not the counts.
pub(crate) fn gr_reading((k, of, name, pct): &Reading, hits: usize, ko: bool) -> String {
    let n = |v: usize| group_digits(v as u64);
    match ko {
        false => format!("Checking large files {}/{} · {pct}% · {} found · {name}", n(*k), n(*of), n(hits)),
        true => format!("큰 파일 확인 중 {}/{} · {pct}% · {}개 찾음 · {name}", n(*k), n(*of), n(hits)),
    }
}

/// The progress line of a list brought back (`kept`: the folder it was searched in) says so first.
fn gr_said(kept: Option<&str>, status: String, ko: bool) -> String {
    match kept.map(short_name) {
        Some(dir) if ko => format!("지난 결과 · {dir} 폴더 · {status}"),
        Some(dir) => format!("Last results · {dir} · {status}"),
        None => status,
    }
}

/// The page a PDF's match is on (its line number is that); None: no PDF.
fn gr_page(h: &GrHit, ko: bool) -> Option<String> {
    let pdf = h.name.rsplit_once('.').is_some_and(|(_, e)| e.eq_ignore_ascii_case("pdf"));
    h.line.filter(|_| pdf).map(|n| if ko { format!("{n}쪽") } else { format!("p. {n}") })
}

/// A row as one line: the list box's text for screen readers, and what ↑/↓ read out.
pub(crate) fn gr_line(h: &GrHit, ko: bool) -> String {
    let mut v = vec![h.name.clone()];
    let (page, unit) = (gr_page(h, ko), if gr_page(h, ko).is_some() { "쪽" } else { "줄" });
    v.extend(page.or(h.line.map(|n| if ko { format!("{n}번째 줄") } else { format!("line {n}") })));
    v.push(h.cut.concat());
    v.extend((h.more > 0).then(|| if ko { format!("{}{unit} 더", h.more) } else { format!("{} more", h.more) }));
    v.extend((!h.rel.is_empty()).then(|| h.rel.clone()));
    v.join(" · ")
}

// the popup; `last`: the text the running (or last) search was started with, `gen` its generation; `icons`: each
// extension's icon (lower case; -1: none to be had), asked of the shell once; `kept`: the rows are the last popup's;
// `went`: the row Enter, a click or Ctrl+C took, closing the popup; `at`: the folder the pane shows once it closes
#[derive(Default)]
struct Gr { h: HWND, edit: HWND, list: HWND, prev: HWND, pane: usize, root: String, at: String, w: i32, last: Option<String>, gen: u64, hits: Vec<GrHit>, st: GrState, n: Counts, large: Option<Reading>, icons: std::collections::HashMap<String, i32>, kept: bool, went: Option<usize> }

// What the closed popup leaves for the next one: the folder and text searched, the folder the pane was left in (`at`),
// and the row. Its rows stay in GR_JOB, under generation `gen`.
#[derive(Clone)]
struct Kept { root: String, at: String, q: String, gen: u64, row: usize }

thread_local! {
    static GR: RefCell<Gr> = RefCell::new(Gr::default());
    static KEPT: RefCell<Option<Kept>> = const { RefCell::new(None) };
}
fn gr<R>(f: impl FnOnce(&mut Gr) -> R) -> R { GR.with(|s| f(&mut s.borrow_mut())) }
pub(crate) fn grep_hwnd() -> HWND { gr(|s| s.h) }

/// The text the last Alt+F7 whose results are kept was for.
pub(crate) fn grep_word() -> Option<String> { KEPT.with(|k| k.borrow().as_ref().map(|k| k.q.clone())) }

/// Whether the results of search `gen` in `root` come back over a pane showing `here`: that folder, or `at`, the one
/// the pane was left in (Enter took it there), and the job still that search's, ended. Any other folder under `root`
/// starts empty: new text there is for that folder, not for all of `root`.
fn gr_back(root: &str, at: &str, gen: u64, here: &str, job_gen: u64, ended: bool) -> bool {
    ended && job_gen == gen && (same_dir(here, root) || same_dir(here, at))
}

pub(crate) fn gr_geo(fh: i32, dpi: i32, w: i32) -> (SwGeo, RECT) {
    let g = sw_geo(fh, dpi, w, GR_ROWS);
    let s = |v: i32| v * dpi / 96;
    let status = RECT { left: s(12), top: g.list.bottom + s(2), right: w - s(12), bottom: g.list.bottom + s(2) + fh + s(10) };
    (SwGeo { h: status.bottom + s(4), ..g }, status)
}

/// Alt+F7 / the ⇄ menu: the popup over pane i, for its folder and the folders under it. Only a folder on a disk
/// or a share (not This PC, a library, a ZIP): the status line says why otherwise. In the folder last searched, or
/// the one Enter went to, the last results come back (VS Code's result list), and new text searches the first folder.
pub(crate) unsafe fn open_grep(i: usize) {
    let open = gr(|s| s.edit);
    if !open.0.is_null() {
        _ = SetFocus(Some(open));
        return;
    }
    let (main, font, fh, dpi, root, pane) = app(|a| (a.main, a.font, a.fh, a.dpi, a.s.paths[i].clone(), a.panes[i].as_ref().map(|p| p.hwnd)));
    if !disk_folder(&root) {
        return warn(tr("Find in files: only in a folder on a disk or a network share", "파일 내용에서 찾기: 디스크나 네트워크 공유의 폴더에서만 됩니다").into());
    }
    let kept = KEPT.with(|k| k.borrow().clone()).filter(|k| job(|j| gr_back(&k.root, &k.at, k.gen, &root, j.gen, j.end.is_some())));
    let at_dir = root.clone();
    let root = kept.as_ref().map_or(root, |k| k.root.clone());
    let s = |v: i32| v * dpi / 96;
    let (mut cr, mut pr) = (RECT::default(), RECT::default());
    _ = GetClientRect(main, &mut cr);
    _ = GetWindowRect(pane.unwrap_or(main), &mut pr);
    let (g, _) = gr_geo(fh, dpi, s(760).min(cr.right - s(32)).max(s(320)));
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    _ = GetMonitorInfoW(MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST), &mut mi);
    let (x, y) = ((pr.left + pr.right - g.w) / 2, pr.top + s(36)); // over the pane it searches
    let at = fit(RECT { left: x, top: y, right: x + g.w, bottom: y + g.h }, mi.rcWork);
    let prev = GetFocus();
    let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, w!("GridsGrep"), w!(""), WS_POPUP | WS_CLIPCHILDREN, at.left, at.top, at.right - at.left, at.bottom - at.top, Some(main), None, None, None) else { return };
    popup_chrome(h);
    gr(|x| *x = Gr { h, prev, pane: i, root: root.clone(), at: at_dir, w: g.w, ..Gr::default() });
    let edit = child(h, w!("EDIT"), w!(""), ES_AUTOHSCROLL as u32, WINDOW_EX_STYLE(0), GR_EDIT, font);
    _ = MoveWindow(edit, g.edit.left, g.edit.top, g.edit.right - g.edit.left, g.edit.bottom - g.edit.top, false);
    let cue = HSTRING::from(format!("{}  ({})", tr("Text to find inside files here and in subfolders", "이 폴더와 하위 폴더의 파일 안에서 찾을 글자"), short_name(&root)));
    SendMessageW(edit, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(cue.as_ptr() as isize)));
    a11y_name(edit, Some(tr("Find text in files (Alt+F7)", "파일 내용에서 찾기 (Alt+F7)")));
    let lb = (LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32 | WS_VSCROLL.0;
    let list = child(h, w!("LISTBOX"), w!(""), lb, WINDOW_EX_STYLE(0), GR_LIST, font);
    _ = SetWindowSubclass(list, Some(sw_list_proc), 1, 0); // a click on a row: WM_SW_PICK, beside them: WM_SW_REFOCUS
    _ = MoveWindow(list, g.list.left, g.list.top, g.list.right - g.list.left, g.list.bottom - g.list.top, false);
    if DARK_ON.load(Ordering::Relaxed) { _ = SetWindowTheme(list, w!("DarkMode_Explorer"), PCWSTR::null()); }
    a11y_name(list, Some(tr("Files containing the text", "그 글자가 든 파일")));
    _ = ShowWindow(list, SW_HIDE);
    gr(|x| (x.edit, x.list) = (edit, list));
    _ = ShowWindow(h, SW_SHOW);
    _ = SetFocus(Some(edit));
    let Some(k) = kept else { return };
    _ = SetWindowTextW(edit, &HSTRING::from(k.q.as_str()));
    _ = KillTimer(Some(h), TIMER_TYPE); // set by EN_CHANGE just now: it would search again
    gr(|x| (x.last, x.gen, x.kept) = (Some(k.q), k.gen, true));
    gr_poll();
    let n = gr(|x| x.hits.len());
    SendMessageW(list, LB_SETCURSEL, Some(WPARAM(k.row.min(n.saturating_sub(1)))), None);
    SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1))); // typing replaces it
}

// Typing stopped (2 characters or more) or Enter: a new search; the one before stops at its next file or piece.
unsafe fn gr_start() {
    let (h, edit, list, root) = gr(|s| (s.h, s.edit, s.list, s.root.clone()));
    if h.0.is_null() { return; }
    _ = KillTimer(Some(h), TIMER_TYPE);
    let q = text_of(edit);
    if q.trim().is_empty() {
        if gr(|s| s.st) == GrState::Wait {
            gr(|s| s.st = GrState::Idle);
            _ = InvalidateRect(Some(h), None, false);
        }
        return;
    }
    let g = GR_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    SendMessageW(list, LB_RESETCONTENT, None, None);
    _ = ShowWindow(list, SW_HIDE);
    _ = InvalidateRect(Some(h), None, false);
    // the new generation already: a poll still due drops the last search's rows
    gr(|s| (s.gen, s.hits, s.kept) = (g, Vec::new(), false));
    if GR_LIVE.load(Ordering::Relaxed) > GR_STUCK_MAX {
        gr(|s| (s.st, s.last) = (GrState::Wait, None));
        SetTimer(Some(h), TIMER_TYPE, 500, None); // tried again until one lets go
        return;
    }
    job(|j| *j = Job { gen: g, ..Job::default() });
    gr(|s| (s.last, s.st, s.n, s.large) = (Some(q.clone()), GrState::Run, [0; 6], None));
    let hidden = hidden();
    GR_LIVE.fetch_add(1, Ordering::Relaxed);
    let spawned = std::thread::Builder::new().name("grids-grep".into()).spawn(move || {
        crate::status::low_mem_priority(); // files read once: other apps' cached data stays
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok(); // for HWP and .doc; only this thread reads documents
        // a document that trips the reader counts as unreadable (gr_read); any other panic ends this search, never the window,
        // and the popup still hears the end
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| gr_walk(PathBuf::from(root), q, hidden, g, workers))).is_err() {
            job(|j| j.end = j.end.or((j.gen == g).then_some(GrState::Done)));
        }
        if com { CoUninitialize(); }
        GR_LIVE.fetch_sub(1, Ordering::Relaxed);
    });
    if spawned.is_err() { GR_LIVE.fetch_sub(1, Ordering::Relaxed); job(|j| j.end = Some(GrState::Done)); }
    SetTimer(Some(h), TIMER_POLL, 150, None);
}

// TIMER_POLL: the rows found since the last look, and the counts; at the end the count is read out.
unsafe fn gr_poll() {
    let (h, list, gen, have) = gr(|s| (s.h, s.list, s.gen, s.hits.len()));
    let Some((new, n, large, end)) = job(|j| (j.gen == gen).then(|| (j.hits[have.min(j.hits.len())..].to_vec(), j.n, j.large.clone(), j.end))) else { return };
    let ko = KO.load(Ordering::Relaxed);
    for hit in &new {
        let t = HSTRING::from(gr_line(hit, ko));
        SendMessageW(list, LB_ADDSTRING, None, Some(LPARAM(t.as_ptr() as isize)));
    }
    let st = end.unwrap_or(GrState::Run);
    let count = gr(|s| { s.hits.extend(new); (s.n, s.large, s.st) = (n, large, st); s.hits.len() });
    if count > 0 && SendMessageW(list, LB_GETCURSEL, None, None).0 < 0 {
        SendMessageW(list, LB_SETCURSEL, Some(WPARAM(0)), None);
        _ = ShowWindow(list, SW_SHOWNA);
    }
    _ = InvalidateRect(Some(h), None, false);
    if end.is_some() {
        _ = KillTimer(Some(h), TIMER_POLL);
        let kept = gr(|s| s.kept.then(|| s.root.clone()));
        say_only(&gr_said(kept.as_deref(), gr_status(st, n, count, ko), ko));
    }
}

/// The popup and its box.
pub(crate) fn gr_windows() -> (HWND, HWND) { gr(|s| (s.h, s.edit)) }

/// The text the rows are for.
pub(crate) fn gr_word() -> String { gr(|s| s.last.clone()).unwrap_or_default() }

/// The row chosen, and how many there are.
pub(crate) unsafe fn gr_row() -> (Option<usize>, usize) {
    let list = gr(|s| s.list);
    let n = SendMessageW(list, LB_GETCOUNT, None, None).0.max(0) as usize;
    (usize::try_from(SendMessageW(list, LB_GETCURSEL, None, None).0).ok(), n)
}

pub(crate) unsafe fn gr_pick(k: usize) {
    let (edit, list) = gr(|s| (s.edit, s.list));
    SendMessageW(list, LB_SETCURSEL, Some(WPARAM(k)), None);
    box_unpick(edit);
}

/// The chosen row's file, for F3; None once the text typed is another than the rows'.
pub(crate) unsafe fn gr_found() -> Option<String> {
    let q = text_of(gr(|s| s.edit));
    let k = gr_row().0?;
    gr(|s| s.hits.get(k).filter(|_| s.last.as_ref() == Some(&q)).map(|h| Path::new(&h.dir).join(&h.name).to_string_lossy().into_owned()))
}

unsafe fn gr_move(d: i32) {
    let (cur, n) = gr_row();
    let Some(k) = ev_step(cur, n, d) else { return };
    gr_pick(k); // also when the row stays (the only result, either end)
    let ko = KO.load(Ordering::Relaxed);
    gr(|s| s.hits.get(k).map(|h| gr_line(h, ko))).inspect(|line| say_only(line));
}

/// Keys in the popup: the list keys, Enter, F3 and Ctrl+C on a row, Esc and Alt+F7 (closes); the rest is typing, no pane
/// shortcut acts behind it. None: not the popup's key.
pub(crate) unsafe fn gr_key(m: &MSG) -> Option<bool> {
    let (h, edit, list) = gr(|s| (s.h, s.edit, s.list));
    if h.0.is_null() || !(m.hwnd == edit || m.hwnd == list || m.hwnd == h) { return None; }
    let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
    let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
    let rows = GR_ROWS as i32;
    match VIRTUAL_KEY(m.wParam.0 as u16) {
        VK_ESCAPE => gr_close(true),
        VK_F7 if alt && !ctrl && !shift && m.lParam.0 & (1 << 30) == 0 => gr_close(true),
        VK_F7 if alt => {} // held: closes once, the repeats go nowhere
        // new text: search; the same text with a row picked: go there
        VK_RETURN if !alt => {
            app(|a| a.held = Some(VK_RETURN.0));
            let k = SendMessageW(list, LB_GETCURSEL, None, None).0;
            let q = text_of(edit);
            let same = gr(|s| s.last.as_deref() == Some(q.as_str()));
            match usize::try_from(k) {
                Ok(k) if same => gr_go(k),
                _ if !same && !q.trim().is_empty() => gr_start(),
                _ => _ = MessageBeep(MB_ICONWARNING),
            }
        }
        k @ (VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT) if !alt => gr_move(match k { VK_UP => -1, VK_DOWN => 1, VK_PRIOR => -rows, _ => rows }),
        VK_TAB => {}
        VK_F3 if !ctrl && !shift && !alt => {
            if m.lParam.0 & (1 << 30) == 0 { peek_found(Finder::Grep); }
        }
        VK_C if ctrl && !shift && !alt => {
            let q = text_of(edit);
            let k = usize::try_from(SendMessageW(list, LB_GETCURSEL, None, None).0).ok();
            let (same, hit) = gr(|s| (s.last.as_deref() == Some(q.as_str()), k.and_then(|k| s.hits.get(k).cloned())));
            let what = found_copy(box_picked(edit), same, hit.is_some());
            if what == FoundCopy::Text {
                if m.hwnd == edit { return Some(false); }
                _ = SetFocus(Some(edit));
                return Some(true);
            }
            app(|a| a.held = Some(VK_C.0)); // its repeats must not copy the list's selection over it after
            match hit.filter(|_| what == FoundCopy::File) {
                None => _ = MessageBeep(MB_ICONWARNING),
                Some(hit) => {
                    // failed: said why, the popup stays
                    if copy_found(Path::new(&hit.dir).join(&hit.name).to_string_lossy().into_owned()) {
                        gr(|s| s.went = k); // WM_DESTROY keeps the rows; the pane stays, so `at` does too
                        // to the list, not where the focus was (the address bar, a button): Ctrl+V pastes there
                        gr_close(false);
                        focus_view(app(|a| a.s.active));
                    }
                }
            }
        }
        _ if m.hwnd != edit && !alt => _ = SetFocus(Some(edit)),
        _ => return Some(false),
    }
    Some(true)
}

// Esc, Alt+F7: back where the user was (back: true). The worker stops with the window (WM_DESTROY).
pub(crate) unsafe fn gr_close(back: bool) {
    let (h, prev) = gr(|s| (s.h, s.prev));
    if h.0.is_null() { return; }
    _ = DestroyWindow(h);
    if back && !prev.0.is_null() && IsWindow(Some(prev)).as_bool() && IsWindowVisible(prev).as_bool() {
        _ = SetFocus(Some(prev));
    } else if back {
        focus_view(app(|a| a.s.active));
    }
}

// Enter / a click on row k: the pane the search was made in shows the file's folder with the file selected. A name
// filter there would hide it: emptied first, and the status line says so.
pub(crate) unsafe fn gr_go(k: usize) {
    let (hit, i) = gr(|s| {
        s.went = Some(k); // WM_DESTROY keeps the rows, even of a search still running
        let hit = s.hits.get(k).cloned();
        if let Some(h) = &hit { s.at = h.dir.clone(); }
        (hit, s.pane)
    });
    gr_close(false);
    let Some(hit) = hit else { return };
    if i >= app(|a| a.s.panes()) || app(|a| a.panes[i].is_none()) {
        _ = MessageBeep(MB_ICONWARNING);
        return focus_view(app(|a| a.s.active));
    }
    set_active(i);
    if let Some(f) = pane_ctl(i, ID_FILTER).filter(|&f| !text_of(f).is_empty()) {
        _ = SetWindowTextW(f, w!(""));
        apply_filter(i);
        set_note(tr("Name filter cleared to show the file", "파일이 보이도록 이름 필터를 지웠습니다").into());
    }
    show_in_pane(i, hit.dir, Some(hit.name));
}

/// A row's cells, left to right: (s(16) icon, file name, line number, the line, folder). The left ones come from the
/// popup's width `w`, not the row's, so they stay put when the scroll bar appears. `nw`: the number's width (a longer
/// one than usual pushes that row's line on), `rw`: the folder's (a quarter of the row at most). In a narrow popup
/// the number's cell is empty: the line needs the room.
fn gr_cells(rc: RECT, w: i32, dpi: i32, nw: i32, rw: i32) -> (RECT, RECT, RECT, RECT, RECT) {
    let s = |v: i32| v * dpi / 96;
    let it = (rc.top + rc.bottom - s(16)) / 2;
    let icon = RECT { left: rc.left + s(10), top: it, right: rc.left + s(10) + s(16), bottom: it + s(16) };
    let left = icon.right + s(6);
    let name = RECT { left, right: left + (w * 22 / 100).min(s(180)), ..rc };
    let (gap, nw) = if w < s(420) { (0, 0) } else { (s(6), nw) };
    let num = RECT { left: name.right + gap, right: name.right + gap + nw, ..rc };
    let right = rc.right - s(10);
    let dir = RECT { left: right - rw.min((rc.right - rc.left) / 4), right, ..rc };
    let line = RECT { left: num.right + s(10), right: dir.left - s(10), ..rc };
    (icon, name, num, line, dir)
}

/// The text before a match, its start cut ("…") until it is at most `room` wide: the match after it stays in sight.
fn gr_lead(before: &str, room: i32, width: impl Fn(&str) -> i32) -> String {
    if before.is_empty() || width(before) <= room { return before.into(); }
    let b = before.trim_start_matches('…');
    b.char_indices().skip(1).map(|(k, _)| format!("…{}", &b[k..])).find(|t| width(t) <= room).unwrap_or("…".into())
}

unsafe fn gr_draw(d: &DRAWITEMSTRUCT) {
    let (dc, rc) = (d.hDC, d.rcItem);
    let Some((mut hit, w)) = gr(|s| s.hits.get(d.itemID as usize).map(|h| (h.clone(), s.w))) else { return fill(dc, rc, pal().card) };
    let ext = hit.name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    let known = gr(|s| s.icons.get(&ext).copied());
    let icon = known.unwrap_or_else(|| {
        let k = type_icon(&hit.name, false); // by its type: no disk access; outside gr(), the shell may pump messages
        gr(|s| s.icons.insert(ext, k));
        k
    });
    let (dpi, font, small, accent) = app(|a| (a.dpi, a.font, a.small_font, a.s.accent_now()));
    let s = |v: i32| v * dpi / 96;
    let sel = d.itemState.0 & ODS_SELECTED.0 != 0;
    let (bg, ink, sub) = match sel {
        true => (accent, on_color(accent), picked_sub(accent)),
        false => (pal().card, pal().text, pal().sub),
    };
    fill(dc, rc, bg);
    let measure = |f: HFONT, t: &str| if t.is_empty() { 0 } else { text_w(dc, t, f) }; // never an empty text to GDI
    let rel = if hit.more > 0 { format!("+{}  {}", hit.more, hit.rel) } else { hit.rel.clone() };
    let rw = if rel.is_empty() { 0 } else { measure(small, &rel) + s(2) };
    let num = gr_page(&hit, KO.load(Ordering::Relaxed)).or(hit.line.map(|n| n.to_string())).unwrap_or_default();
    let nw = measure(small, "00000").max(measure(small, &num)) + s(2); // five digits; a longer number is never cut
    let (icon_r, name_r, num_r, line_r, dir_r) = gr_cells(rc, w, dpi, nw, rw);
    if icon >= 0 {
        if let Some(l) = small_ilist() {
            shell_icon(dc, &l, icon, icon_r); // none to be had: the slot stays empty
        }
    }
    text(dc, name_r, &hit.name, font, ink, DT_LEFT);
    if num_r.right > num_r.left { text(dc, num_r, &num, small, sub, DT_RIGHT); }
    text(dc, dir_r, &rel, small, sub, DT_RIGHT | DT_PATH_ELLIPSIS);
    // the line itself, its match on a tinted chip
    let (mut x, end) = (line_r.left, line_r.right);
    hit.cut[0] = gr_lead(&hit.cut[0], end - x - measure(font, &hit.cut[1]), |t| measure(font, t));
    for (k, seg) in hit.cut.iter().enumerate().filter(|(_, t)| !t.is_empty()) {
        if x >= end { break; }
        let w = measure(font, seg);
        if k == 1 { hit_mark(dc, RECT { left: x - s(1), top: rc.top + s(4), right: (x + w + s(1)).min(end), bottom: rc.bottom - s(4) }, accent, sel); }
        text(dc, RECT { left: x, right: end, ..rc }, seg, font, if k == 1 { ink } else { sub }, DT_LEFT);
        x += w;
    }
}

unsafe fn gr_paint(h: HWND) {
    let (dpi, fh, font, small, icon_font, accent) = app(|a| (a.dpi, a.fh, a.font, a.small_font, a.icon_font, a.s.accent_now()));
    let (w, st, n, large, count, kept) = gr(|s| (s.w, s.st, s.n, s.large.clone(), s.hits.len(), s.kept.then(|| s.root.clone())));
    let ko = KO.load(Ordering::Relaxed);
    let (g, status) = gr_geo(fh, dpi, w);
    buffered(h, |dc, rc| {
        fill(dc, rc, pal().card);
        frame(dc, rc, 1, pal().line);
        fill(dc, g.field, pal().pill);
        frame(dc, g.field, 1, accent);
        text(dc, g.glass, ICON_SEARCH, icon_font, pal().sub, DT_CENTER);
        let none = match st {
            GrState::Done | GrState::Capped => tr("No file here contains that text", "그 글자가 든 파일이 없음"),
            GrState::Run => tr("Looking…", "찾는 중…"),
            _ => "",
        };
        if count == 0 { text(dc, g.list, none, font, pal().sub, DT_CENTER); }
        fill(dc, RECT { bottom: status.top + 1, ..status }, pal().line);
        let ink = if matches!(st, GrState::Capped | GrState::Wait | GrState::Left) { accent_ink(accent, pal().card, pal().text) } else { pal().sub };
        let line = match large.as_ref().filter(|_| st == GrState::Run) {
            Some(l) => gr_reading(l, count, ko),
            None => gr_said(kept.as_deref(), gr_status(st, n, count, ko), ko),
        };
        text(dc, status, &line, small, ink, DT_LEFT);
        // only where the counts leave room for it
        let hint = tr("F3: preview", "F3 미리보기");
        if count > 0 && text_w(dc, &line, small) + text_w(dc, hint, small) + 24 * dpi / 96 <= status.right - status.left {
            text(dc, status, hint, small, pal().sub, DT_RIGHT);
        }
    });
}

pub(crate) extern "system" fn gr_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => gr_paint(h),
            WM_ERASEBKGND => return LRESULT(1),
            WM_CTLCOLOREDIT => return edit_colors(wp),
            WM_CTLCOLORLISTBOX => {
                SetDCBrushColor(HDC(wp.0 as _), cref(pal().card));
                return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
            }
            WM_MEASUREITEM | WM_DRAWITEM => {
                match msg {
                    WM_DRAWITEM => gr_draw(&*(lp.0 as *const DRAWITEMSTRUCT)),
                    _ => (*(lp.0 as *mut MEASUREITEMSTRUCT)).itemHeight = app(|a| sw_row_h(a.fh, a.dpi)) as u32,
                }
                return LRESULT(1);
            }
            // 2 characters or more search once typing stops; 1 only on Enter (it would match nearly every file)
            WM_COMMAND if (wp.0 & 0xffff) as i32 == GR_EDIT && (wp.0 >> 16 & 0xffff) as u32 == EN_CHANGE => {
                _ = KillTimer(Some(h), TIMER_TYPE);
                if text_of(gr(|s| s.edit)).trim().chars().count() >= 2 {
                    SetTimer(Some(h), TIMER_TYPE, 300, None);
                } else if gr(|s| s.st) == GrState::Wait {
                    // the retry shared this timer: nothing is waiting now
                    gr(|s| s.st = GrState::Idle);
                    _ = InvalidateRect(Some(h), None, false);
                }
            }
            WM_TIMER if wp.0 == TIMER_TYPE => gr_start(),
            WM_TIMER if wp.0 == TIMER_POLL => gr_poll(),
            WM_SW_PICK => gr_go(wp.0),
            WM_SW_REFOCUS => _ = SetFocus(Some(gr(|s| s.edit))),
            // not for the F3 preview of its own result
            WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE && finder_closes(lp.0, app(|a| a.peek).0 as isize) => _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)),
            WM_DESTROY => {
                // nothing searched in this popup: what an earlier one left stays
                let (last, root, at, gen, went, list) = gr(|s| (s.last.take(), s.root.clone(), s.at.clone(), s.gen, s.went, s.list));
                if let Some(q) = last {
                    GR_GEN.fetch_add(1, Ordering::Relaxed); // the worker stops at its next file or piece; its rows go nowhere
                    let keep = job(|j| {
                        // on the large files, which may take minutes: the others' rows outlive a click elsewhere
                        if went.is_some() || j.large.is_some() { j.end = j.end.or(Some(GrState::Left)); }
                        let keep = j.gen == gen && j.end.is_some() && !j.hits.is_empty();
                        if !keep { *j = Job::default(); }
                        keep
                    });
                    let row = went.unwrap_or_else(|| SendMessageW(list, LB_GETCURSEL, None, None).0.max(0) as usize);
                    KEPT.with(|k| *k.borrow_mut() = keep.then_some(Kept { root, at, q, gen, row }));
                }
                // no list to come back to: the documents' words go too
                if KEPT.with(|k| k.borrow().is_none()) { *words(&GR_WORDS) = Words::new(); }
                for c in gr(|s| [s.edit, s.list]) { a11y_name(c, None); }
                gr(|s| *s = Gr::default());
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn grep_finds_in_the_line_itself() {
        assert_eq!(gr_find("let x = TODO(fix);", "todo"), Some((8, 4)));
        assert_eq!(gr_find("계약번호 2024-117 확인", "2024-117"), Some(("계약번호 ".len(), 8)));
        assert_eq!((gr_find("nothing", "else"), gr_find("abc", ""), gr_find("한국어", "영어")), (None, None, None));
        // not ASCII: by to_lowercase, the offsets the line's own
        let at = |line: &'static str, q: &str| gr_find(line, q).map(|(a, l)| &line[a..a + l]);
        assert_eq!(at("Größe: ÄRGER und mehr", "ärger"), Some("ÄRGER"));
        assert_eq!(at("Привет МИР", "мир"), Some("МИР"));
        assert_eq!(at("한국어 문서", "문서"), Some("문서"));
        // the excerpt keeps the match in sight
        assert_eq!(gr_excerpt("\t\tfn main() {", 2, 2, 60), ["".to_string(), "fn".into(), " main() {".into()]);
        assert_eq!(gr_excerpt("x\tTODO\tdone  ", 2, 4, 60), ["x ".to_string(), "TODO".into(), " done".into()]);
        let long = format!("{}needle{}", "a".repeat(100), "b".repeat(100));
        let [b, m, a] = gr_excerpt(&long, 100, 6, 60);
        assert_eq!((b.chars().count(), m.as_str(), a.chars().count()), (21, "needle", 34));
        assert!(b.starts_with('…') && a.ends_with('…'));
        // Korean cut by characters, never inside one
        let ko = format!("{}오류{}", "가".repeat(40), "나".repeat(80));
        let [b, _, a] = gr_excerpt(&ko, "가".len() * 40, "오류".len(), 60);
        assert_eq!((b.chars().count(), a.chars().count()), (21, 38));
    }

    // Ctrl+F in the preview: every match, where the edit counts it.
    #[test]
    fn find_all_in_utf16() {
        assert_eq!(find_all("가나 😀 Log\r\nLOG log", "log"), [(6, 9), (11, 14), (15, 18)]);
        assert_eq!(find_all("😀한글\r\n한글", "한글"), [(2, 4), (6, 8)]);
        assert_eq!(find_all("ÄRGER ärger", "Ärger"), [(0, 5), (6, 11)]);
        assert_eq!(find_all("ㅋㅋㅋ", "ㅋ"), [(0, 1), (1, 2), (2, 3)]);
        assert_eq!(find_all("aaaaa", "aa"), [(0, 2), (2, 4)]);
        // both shapes on one line, typed in either
        for q in ["don't", "don\u{2019}t"] {
            assert_eq!(find_all("don\u{2019}t DON'T", q), [(0, 5), (6, 11)]);
        }
        assert_eq!(find_all("제\u{A0}3조", "제 3"), [(0, 3)]);
        assert!(find_all("abc", "").is_empty() && find_all("", "a").is_empty() && find_all("a\r\nb", "ab").is_empty());
        // one endless line of matches ends at the limit
        assert_eq!(find_all(&"가".repeat(FIND_MAX + 5), "가").len(), FIND_MAX);
        assert_eq!(find_all(&"a".repeat(FIND_MAX + 5), "A").last(), Some(&(FIND_MAX - 1, FIND_MAX)));
    }

    #[test]
    fn grep_finds_quotes_spaces_and_dashes_of_any_shape() {
        let at = |line: &'static str, q: &str| gr_find_loose(line, q).map(|(a, l)| &line[a..a + l]);
        // typed on the keyboard: the line's own characters are marked
        assert_eq!(at("I don\u{2019}t know", "DON'T"), Some("don\u{2019}t"));
        assert_eq!(at("계약자 \u{201C}갑\u{201D}은", "\"갑\""), Some("\u{201C}갑\u{201D}"));
        assert_eq!(at("이 법 제\u{A0}3\u{3000}조에", "제 3 조"), Some("제\u{A0}3\u{3000}조"));
        assert_eq!(at("기간 2024\u{2013}2025년", "2024-2025"), Some("2024\u{2013}2025"));
        assert_eq!((at("a\u{2014}b", "a-b"), at("영하 \u{2212}5도", "-5도")), (Some("a\u{2014}b"), Some("\u{2212}5도")));
        // pasted from a document: the file has the keyboard's, or another shape
        assert_eq!(at("I don't", "don\u{2019}t"), Some("don't"));
        assert_eq!(at("\u{2018}갑\u{2019}", "\u{2019}갑\u{2019}"), Some("\u{2018}갑\u{2019}"));
        // the whole line, its start, its end
        assert_eq!(at("\u{201C}갑\u{201D}", "\"갑\""), Some("\u{201C}갑\u{201D}"));
        assert_eq!(at("\u{201C}갑\u{201D} 을", "\"갑"), Some("\u{201C}갑"));
        assert_eq!(at("을 \u{2018}갑\u{2019}", "갑'"), Some("갑\u{2019}"));
        // another kind of character is another text
        assert_eq!((at("a\u{A0}b", "a-b"), at("a\u{2013}b", "a b"), at("\u{2018}갑\u{2019}", "\"갑\""), at("한\u{A0}글", "")), (None, None, None, None));
        // an exact match is the one gr_find gives, even after a looser one
        for (line, q) in [("a\u{2013}b a-b", "a-b"), ("let x = TODO(fix);", "todo"), ("한국어 문서", "문서"), ("don\u{2019}t", "don\u{2019}t")] {
            assert!(gr_find(line, q).is_some() && gr_find_loose(line, q) == gr_find(line, q), "{line}");
        }
        let (n, cut, more) = gr_lines("없음\n갑\u{2013}을 계약\n갑-을\n갑 을\n끝 갑\u{2014}을", "갑-을", true).unwrap();
        assert_eq!((n, cut, more), (Some(2), ["".to_string(), "갑\u{2013}을".into(), " 계약".into()], 2));
        // names (the filter's marks) stay exact
        let name = "don\u{2019}t don't";
        assert_eq!(hit_spans(name, &["don't".to_string()]), [(name.len() - 5, name.len())]);

        let doc = "<w:document><w:body><w:p><w:r><w:t>첫 줄</w:t></w:r></w:p><w:p><w:r><w:t>제\u{A0}3\u{A0}조 \u{201C}갑\u{201D}</w:t></w:r></w:p></w:body></w:document>";
        let p = std::env::temp_dir().join(format!("grids-test-{}-quotes.docx", std::process::id()));
        std::fs::write(&p, crate::tests::zip_bytes(&[(b"word/document.xml", doc.as_bytes(), true, 0x800)])).unwrap();
        let text = office_words(&p.to_string_lossy());
        _ = std::fs::remove_file(&p);
        let (n, cut, more) = gr_lines(&text.unwrap(), "제 3 조 \"갑\"", false).unwrap();
        assert_eq!((n, cut[1].as_str(), more), (None, "제\u{A0}3\u{A0}조 \u{201C}갑\u{201D}", 0));
    }

    #[test]
    fn grep_row_cells_line_up() {
        for dpi in [96, 120, 144, 192] {
            let s = |v: i32| v * dpi / 96;
            for w in [s(320), s(420), s(760)] {
                let row = |bar: i32, nw: i32, rw: i32| {
                    let rc = RECT { left: 0, top: 60, right: w - 2 - bar, bottom: 60 + s(30) };
                    let (icon, name, num, line, dir) = gr_cells(rc, w, dpi, nw, rw);
                    assert!(icon.right - icon.left == s(16) && icon.bottom - icon.top == s(16) && icon.top >= rc.top && icon.bottom <= rc.bottom);
                    assert!(rc.left < icon.left && icon.right < name.left && name.left < name.right && name.right <= num.left);
                    assert!(num.right < line.left && line.left < line.right && line.right < dir.left && dir.left <= dir.right && dir.right < rc.right);
                    assert_eq!(num.right - num.left, if w < s(420) { 0 } else { nw });
                    (icon, name, num, line.left)
                };
                // the scroll bar or a long folder moves nothing at the left; an eight-digit number has its room
                assert_eq!(row(0, s(34), 0), row(s(17), s(34), s(900)));
                row(s(17), s(54), s(900));
            }
        }
        // ten a character: the text before gives way, so the match stays in sight
        let lead = |b: &str, room: i32| gr_lead(b, room, |t| t.chars().count() as i32 * 10);
        assert_eq!((lead("abcdef", 60), lead("abcdef", 50), lead("…가나다라", 30)), ("abcdef".into(), "…cdef".into(), "…다라".into()));
        assert_eq!((lead("abc", 5), lead("…", 5), lead("", -5)), ("…".into(), "…".into(), String::new()));
    }

    #[test]
    fn hit_spans_every_place() {
        let at = |text: &'static str, words: &[&str]| -> Vec<&str> {
            let words: Vec<String> = words.iter().map(|w| w.to_string()).collect();
            hit_spans(text, &words).into_iter().map(|(a, b)| &text[a..b]).collect()
        };
        assert_eq!(at("Report old REPORT.pdf", &["report"]), ["Report", "REPORT"]);
        assert_eq!(at("한국어 보고서 2024 보고서", &["보고서", "2024"]), ["보고서", "2024", "보고서"]);
        // overlapping or touching: one chip; in text order whatever the words' order
        assert_eq!(at("Downloads", &["loads", "down", "wnlo"]), ["Downloads"]);
        assert_eq!(at("a-b-c", &["c", "a"]), ["a", "c"]);
        assert_eq!((at("Downloads", &[]), at("Downloads", &[""]), at("", &["a"]), at("Music", &["down"])), (vec![], vec![], vec![], vec![]));
    }

    #[test]
    fn grep_kinds_lines_and_status() {
        use GrKind::*;
        let k = |name, size, attr| gr_kind(name, size, attr, false);
        assert_eq!((k("main.rs", 10, 0x20), k("Makefile", 10, 0x80), k("ok.log", GR_FILE_MAX, 0x20)), (Text, Text, Text));
        assert_eq!((k("big.log", GR_FILE_MAX + 1, 0x20), k("report.DOCX", 50 << 20, 0x20), k("deck.pptx", 1, 0x20)), (Large, Office, Office));
        assert_eq!((k("big.csv", GR_HUGE_MAX, 0x20), k("big.csv", GR_HUGE_MAX + 1, 0x20)), (Large, Big));
        assert_eq!((k("big.log", GR_FILE_MAX + 1, 0x40_0000), k("big.iso", GR_FILE_MAX + 1, 0x20), k("big.log", GR_FILE_MAX + 1, 0x22)), (Online, Skip, Skip));
        // a binary isn't counted as online-only; an online-only document is never opened
        assert_eq!((k("photo.JPG", 1, 0x20), k("tool.exe", 1, 0x40_0000), k("notes.txt", 1, 0x40_0000), k("notes.docx", 1, 0x1000)), (Skip, Skip, Online, Online));
        assert_eq!((k("a.HWP", 50 << 20, 0x20), k("b.hwpx", 1, 0x20), k("c.hwp", 1, 0x40_0000)), (Office, Office, Online));
        for name in ["a.dotx", "a.ppsx", "a.potx", "a.odt", "a.odp", "A.ODT", "A.PPSX", "a.xlsx", "a.xlsm", "a.xltx", "a.ods", "A.XLSX", "A.XLSM", "A.XLTX", "A.ODS"] {
            assert_eq!((k(name, 1, 0x20), k(name, 50 << 20, 0x20), k(name, 1, 0x40_0000)), (Office, Office, Online), "{name}");
        }
        assert_eq!((k("a.eml", GR_FILE_MAX, 0x20), k("A.EML", GR_FILE_MAX + 1, 0x20), k("a.eml", 1, 0x40_0000), k("a.eml", 1, 0x22)), (Mail, Big, Online, Skip));
        assert_eq!((k("a.mht", GR_FILE_MAX, 0x20), k("A.MHTML", GR_FILE_MAX + 1, 0x20), k("A.MHTML", 1, 0x40_0000), k("a.html", 1, 0x20)), (Mail, Big, Online, Text));
        assert_eq!((k("a.rtf", GR_FILE_MAX + 1, 0x20), k("A.RTF", GR_RTF_MAX, 0x20), k("a.rtf", GR_RTF_MAX + 1, 0x20), k("a.rtf", 1, 0x40_0000)), (Text, Text, Big, Online));
        assert_eq!((k("a.pdf", GR_FILE_MAX + 1, 0x20), k("A.PDF", GR_PDF_MAX, 0x20), k("a.pdf", GR_PDF_MAX + 1, 0x20), k("a.pdf", 1, 0x40_0000)), (Pdf, Pdf, Big, Online));
        assert_eq!((k("a.doc", GR_FILE_MAX, 0x20), k("A.DOT", 1, 0x20), k("a.doc", GR_FILE_MAX + 1, 0x20), k("a.doc", 1, 0x40_0000), k("a.doc", 1, 0x22)), (Doc, Doc, Large, Online, Skip));
        assert_eq!((k("a.xls", GR_FILE_MAX, 0x20), k("A.XLT", 1, 0x20), k("a.xls", GR_FILE_MAX + 1, 0x20), k("a.xls", 1, 0x40_0000), k("a.xls", 1, 0x22)), (Doc, Doc, Large, Online, Skip));
        assert_eq!((k("a.msg", GR_FILE_MAX, 0x20), k("A.MSG", GR_FILE_MAX + 1, 0x20), k("a.msg", GR_HUGE_MAX + 1, 0x20), k("a.msg", 1, 0x40_0000), k("a.msg", 1, 0x22)), (Doc, Large, Big, Online, Skip));
        assert_eq!((k(".env", 1, 0x22), gr_kind(".env", 1, 0x22, true)), (Skip, Text));
        let text = "one\nTwo todo\nthree\nTODO again\nand todo";
        let (n, cut, more) = gr_lines(text, "todo", true).unwrap();
        assert_eq!((n, cut[1].as_str(), more), (Some(2), "todo", 2));
        assert_eq!((gr_lines(text, "todo", false).unwrap().0, gr_lines(text, "zzz", true)), (None, None));
        use GrState::*;
        assert_eq!((gr_status(Run, [1234, 0, 0, 0, 0, 0], 17, false), gr_status(Run, [1234, 0, 0, 0, 0, 0], 17, true)),("Checked 1,234 · 17 found".into(), "확인 1,234개 · 17개 찾음".into()));
        assert_eq!(gr_status(Done, [9, 3, 2, 0, 0, 0], 17, true), "끝 · 17개 파일 · 건너뜀: 큰 파일 3, 온라인 전용 2");
        assert_eq!((gr_status(Done, [9, 0, 2, 0, 0, 0], 1, false), gr_status(Done, [9, 0, 0, 0, 0, 0], 0, false)), ("Done · 1 file · skipped: 2 online-only".into(), "Done · 0 files".into()));
        // folders that couldn't be read are told, not taken for empty
        assert_eq!((gr_status(Done, [0, 0, 0, 1, 0, 0], 0, false), gr_status(Done, [9, 3, 0, 2, 0, 0], 17, false)), ("Done · 0 files · skipped: 1 unreadable folder".into(), "Done · 17 files · skipped: 3 large, 2 unreadable folders".into()));
        assert_eq!(gr_status(Done, [0, 0, 0, 1, 0, 0], 0, true), "끝 · 0개 파일 · 건너뜀: 못 읽은 폴더 1");
        // so are files, before the others, as a narrow window cuts the end
        assert_eq!((gr_status(Done, [9, 0, 0, 0, 1, 0], 0, false), gr_status(Done, [9, 3, 0, 2, 3, 0], 1, false)), ("Done · 0 files · skipped: 1 unreadable file".into(), "Done · 1 file · skipped: 3 unreadable files, 3 large, 2 unreadable folders".into()));
        assert_eq!((gr_status(Done, [9, 0, 0, 0, 3, 0], 0, true), gr_status(Done, [9, 1, 0, 0, 1, 0], 2, true)), ("끝 · 0개 파일 · 건너뜀: 못 읽은 파일 3".into(), "끝 · 2개 파일 · 건너뜀: 못 읽은 파일 1, 큰 파일 1".into()));
        // and scanned or locked PDFs
        assert_eq!((gr_status(Done, [9, 1, 0, 0, 1, 2], 0, true), gr_status(Done, [9, 0, 0, 0, 0, 1], 0, false)), ("끝 · 0개 파일 · 건너뜀: 못 읽은 파일 1, 글을 읽을 수 없는 PDF 2, 큰 파일 1".into(), "Done · 0 files · skipped: 1 PDF with no readable text".into()));
        // a search cut short never reads as finished
        assert!(gr_status(Capped, [50_000, 0, 0, 0, 0, 0], 3, false).starts_with("Stopped at the limit") && gr_status(Capped, [50_000, 0, 0, 0, 0, 0], 3, true).starts_with("상한에서 멈춤"));
        // nor one left by Enter, as finished or at the limit
        assert_eq!((gr_status(Left, [90, 1, 0, 0, 0, 0], 12, false), gr_status(Left, [90, 0, 0, 0, 0, 0], 12, true)), ("Stopped early · 12 files · skipped: 1 large".into(), "찾다 멈춤 · 12개 파일".into()));
        let said = |kept, st, ko| gr_said(kept, gr_status(st, [90, 0, 0, 0, 0, 0], 12, ko), ko);
        let p = Some(r"C:\Work\Projects");
        assert_eq!((said(p, Done, false), said(p, Done, true)), ("Last results · Projects · Done · 12 files".into(), "지난 결과 · Projects 폴더 · 끝 · 12개 파일".into()));
        assert_eq!((said(p, Left, true), said(None, Done, true)), ("지난 결과 · Projects 폴더 · 찾다 멈춤 · 12개 파일".into(), "끝 · 12개 파일".into()));
        let hit = GrHit { name: "a.rs".into(), dir: r"C:\p\src".into(), rel: "src".into(), line: Some(12), cut: ["x ".into(), "TODO".into(), " y".into()], more: 2 };
        assert_eq!(gr_line(&hit, false), "a.rs · line 12 · x TODO y · 2 more · src");
        assert_eq!(gr_line(&GrHit { line: None, more: 0, rel: String::new(), ..hit.clone() }, true), "a.rs · x TODO y");
        // a PDF's line is its page
        let pdf = GrHit { name: "a.PDF".into(), line: Some(3), ..hit };
        assert_eq!((gr_line(&pdf, false), gr_line(&pdf, true)), ("a.PDF · p. 3 · x TODO y · 2 more · src".into(), "a.PDF · 3쪽 · x TODO y · 2쪽 더 · src".into()));
    }

    #[test]
    fn grep_finds_in_pdf_pages() {
        let at = |text: &str, q: &str| gr_pages(text, q).map(|(n, [_, hit, _], more)| (n.unwrap(), hit, more));
        let text = "star trek\n임대차 계 약서 \u{201C}갑\u{201D}\nthe art of con tracts";
        // as typed first, on any page; only then without the spaces, the page's own text marked
        assert_eq!(at(text, "art"), Some((3, "art".into(), 0)));
        assert_eq!((at(text, "계약서"), at(text, "Contract")), (Some((2, "계 약서".into(), 0)), Some((3, "con tract".into(), 0))));
        assert_eq!((at(text, "임대차계약서 \"갑\""), at(text, "차 계약")), (Some((2, "임대차 계 약서 \u{201C}갑\u{201D}".into(), 0)), Some((2, "차 계 약".into(), 0))));
        assert_eq!((at(text, "k "), at(text, "없음"), at("", "a"), at("\n\n", "a")), (Some((1, "k".into(), 0)), None, None, None));
    }

    #[test]
    fn grep_reads_large_files_in_pieces() {
        let large = |b: &[u8], piece: usize| gr_large(b, b.len() as u64, "needle", piece, |_| true);
        // U+0A05 beside U+4100: in UTF-16 a line end's two bytes, but halves of two characters
        let text = "첫 줄 \u{0A05}\u{4100}\u{0A05}\r\n\r\n셋 needle 하나\r\n넷\nNEEDLE 다섯\n\nneedle 끝";
        let wide = |s: &str, unit: fn(u16) -> [u8; 2]| "\u{FEFF}".encode_utf16().chain(s.encode_utf16()).flat_map(unit).collect::<Vec<u8>>();
        for text in [text.to_string(), format!("{text}\n")] {
            for b in [text.clone().into_bytes(), format!("\u{FEFF}{text}").into_bytes(), wide(&text, u16::to_le_bytes), wide(&text, u16::to_be_bytes)] {
                let whole = gr_lines(&decode_text(&b), "needle", true);
                assert_eq!(whole, Some((Some(3), ["셋 ".into(), "needle".into(), " 하나".into()], 2)));
                for piece in (1..40).chain([GR_PIECE]) {
                    assert_eq!(large(&b, piece), Some(whole.clone()), "{piece} bytes at a time");
                }
            }
        }
        // CP949 "바늘"; the first match's line is ASCII, as the code page is the system's
        let old = b"\xB9\xD9\xB4\xC3\r\n\xB9\xD9\xB4\xC3 x\r\na needle\r\n\xB9\xD9\xB4\xC3 needle\r\n";
        for piece in 1..40 {
            assert_eq!(large(old, piece), Some(Some((Some(3), ["a ".into(), "needle".into(), String::new()], 1))), "{piece} bytes at a time");
        }
        assert_eq!((large(b"nothing\nhere", 4), large(b"", 4), large(b"needle\0", 4)), (Some(None), Some(None), Some(None)));
        assert_eq!(gr_large(&b"one\nneedle"[..], 6, "needle", 4, |_| true), Some(None)); // no further than the listing's size

        // not to be searched to the end: one endless line, a NUL past the head, a read error midway
        let line = |size: u64| gr_large(std::io::repeat(b'x'), size, "needle", GR_PIECE, |_| true);
        assert_eq!((line(GR_FILE_MAX), line(GR_FILE_MAX + 1)), (Some(None), None));
        let lines = b"needle\n".repeat(2000);
        assert_eq!(large(&[&lines[..], b"\0"].concat(), 1000), None);
        struct Gone;
        impl std::io::Read for Gone {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> { Err(std::io::Error::other("the share is gone")) }
        }
        assert_eq!(gr_large((&lines[..]).chain(Gone), 1 << 20, "needle", 1000, |_| true), None);

        // how much is read is told before each piece, to the end; false stops there
        let mut told = Vec::new();
        assert!(gr_large(&lines[..], 14_000, "needle", 5000, |read| { told.push(read); true }).is_some());
        assert_eq!(told, [0, 5000, 10_000, 14_000]);
        let mut asked = 0;
        assert_eq!(gr_large(&lines[..], 14_000, "needle", 5000, |_| { asked += 1; asked < 3 }), None);
        assert_eq!(asked, 3);

        let at = (2, 3, "app.log".to_string(), 45);
        assert_eq!((gr_reading(&at, 1234, false), gr_reading(&at, 12, true)), ("Checking large files 2/3 · 45% · 1,234 found · app.log".into(), "큰 파일 확인 중 2/3 · 45% · 12개 찾음 · app.log".into()));
    }

    #[test]
    fn grep_results_come_back() {
        // searched in Projects, Enter went to app\src
        let back = |here| gr_back(r"C:\Work\Projects", r"C:\Work\Projects\app\src", 7, here, 7, true);
        assert!(back(r"C:\Work\Projects") && back(r"c:\work\projects\app\src"));
        // the other folders under it are searched on their own
        assert!(!back(r"C:\Work\Projects\app") && !back(r"C:\Work\Projects\app\src\ui") && !back(r"C:\Work\Projects\docs"));
        assert!(!back(r"C:\Work\Projects2") && !back(r"C:\Work") && !back(r"D:\Work\Projects") && !back(""));
        // closed where it was searched; another search's job, or one that never ended
        let there = |here, job_gen, ended| gr_back(r"C:\", r"C:\", 7, here, job_gen, ended);
        assert!(there(r"C:\", 7, true) && !there(r"C:\Users", 7, true) && !there(r"C:\", 8, true) && !there(r"C:\", 7, false));
    }

    // On its own Words, as GR_WORDS is the walk test's.
    #[test]
    fn grep_keeps_the_words_of_documents() {
        let p = std::env::temp_dir().join(format!("grids-test-{}-words.docx", std::process::id()));
        std::fs::write(&p, b"one").unwrap();
        let kept = Mutex::new(Words::new());
        let reads = Cell::new(0);
        let ask = |live: bool, lost: bool, text: Option<&str>| {
            gr_words(&kept, &p, || live, |l| { reads.set(reads.get() + 1); *l = lost; text.map(String::from) }).map(|t| t.to_string())
        };
        // locked once: a second words(&kept) in the same expression would wait for the first forever
        let state = || { let w = words(&kept); (reads.get(), w.map.len(), w.bytes) };
        // not read, only part of it read, or by a search that was stopped: read again the next time
        assert_eq!((ask(true, false, None), ask(true, true, Some("par")), ask(false, false, Some("late"))), (None, Some("par".into()), Some("late".into())));
        assert_eq!(state(), (3, 0, 0));
        // the same file: read once
        assert_eq!((ask(true, false, Some("first")), ask(true, false, Some("never read"))), (Some("first".into()), Some("first".into())));
        assert_eq!(state(), (4, 1, 5));
        // the same size, another time: read again, in the old words' place
        let touch = |s: u64| std::fs::File::options().write(true).open(&p).unwrap().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(s)).unwrap();
        touch(1_700_000_000);
        assert_eq!((ask(true, false, Some("2nd")), state()), (Some("2nd".into()), (5, 1, 3)));
        // changed, and not readable now: the old words don't stay
        touch(1_700_000_100);
        assert_eq!((ask(true, false, None), state()), (None, (6, 0, 0)));
        // no room: found all the same, not kept
        words(&kept).bytes = GR_WORDS_MAX - 2;
        assert_eq!((ask(true, false, Some("abc")), ask(true, false, Some("abc"))), (Some("abc".into()), Some("abc".into())));
        assert_eq!(state(), (8, 0, GR_WORDS_MAX - 2));
        assert_eq!((ask(true, false, Some("ab")), state()), (Some("ab".into()), (9, 1, GR_WORDS_MAX)));
        _ = std::fs::remove_file(&p);
    }

    // The walk itself, on a real folder: one test, in order, as GR_GEN and GR_JOB are the process's own
    // (two tests walking at once would cancel each other). Each walk gets a new generation and a fresh job, as gr_start does.
    #[test]
    fn grep_walks_a_real_folder() {
        let run_on = |root: &Path, hidden: bool, workers: usize| {
            let g = GR_GEN.fetch_add(1, Ordering::Relaxed) + 1;
            job(|j| *j = Job { gen: g, ..Job::default() });
            gr_walk(root.to_path_buf(), "needle".into(), hidden, g, workers);
            job(|j| (j.hits.clone(), j.n, j.end))
        };
        let run = |root: &Path, hidden: bool| run_on(root, hidden, 4);
        let attrib_h = |p: &Path| {
            let o = std::process::Command::new("cmd").args(["/c", "attrib", "+h"]).arg(p).output();
            assert!(o.is_ok_and(|o| o.status.success()) && std::fs::metadata(p).unwrap().file_attributes() & 0x2 != 0);
        };
        let root = std::env::temp_dir().join(format!("grids-test-{}-grep", std::process::id()));
        let flat = std::env::temp_dir().join(format!("grids-test-{}-grep-cap", std::process::id()));
        let many = std::env::temp_dir().join(format!("grids-test-{}-grep-many", std::process::id()));
        let shut = std::env::temp_dir().join(format!("grids-test-{}-grep-shut", std::process::id()));
        for d in [&root, &flat, &many, &shut] { _ = std::fs::remove_dir_all(d); }
        let put = |rel: &str, b: &[u8]| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b).unwrap();
        };
        // a Word 97–2003 document: `pad` more bytes in a stream of its own, with a password or not
        use windows::Win32::System::Com::StructuredStorage::{IStorage, StgCreateStorageEx, STGFMT_STORAGE};
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let word = |path: &Path, locked: bool, pad: usize| unsafe {
            let (mut doc, table) = crate::docparse::doc_streams(&[("첫 줄\r바늘 ", true), ("needle\r", false)]);
            doc[0x0B] |= locked as u8;
            let mode = STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE;
            let mut p: *mut std::ffi::c_void = std::ptr::null_mut();
            StgCreateStorageEx(&HSTRING::from(path), mode, STGFMT_STORAGE, 0, None, None, &IStorage::IID, &mut p).unwrap();
            let stg = IStorage::from_raw(p);
            for (name, b) in [("WordDocument", &doc), ("1Table", &table), ("Data", &vec![0; pad])] {
                let st = stg.CreateStream(&HSTRING::from(name), mode, 0, 0).unwrap();
                st.Write(b.as_ptr() as _, b.len() as u32, None).ok().unwrap();
            }
        };
        // an Outlook mail with a file of `pad` bytes attached, none of them its words
        let mail = |path: &Path, pad: usize| {
            let wide = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
            let (name, file) = ("__attach_version1.0_#00000000/__substg1.0_3707001F", "__attach_version1.0_#00000000/__substg1.0_37010102");
            crate::preview::ole_file(path, &[("__properties_version1.0", vec![0; 32]), ("__substg1.0_1000001F", wide("첫 줄\r\n바늘 needle\r\n")), (name, wide("a.txt")), (file, b"needle\n".repeat(pad / 7))]);
        };
        put("a.txt", b"one\nneedle here\nNEEDLE again");
        mail(&root.join("s.msg"), 70);
        put("t.msg", b"not a mail\nneedle"); // searched as text
        word(&root.join("r.doc"), false, 0);
        let excel = |path: &Path, name: &str, locked: bool| crate::preview::ole_file(path, &[(name, crate::docparse::xls_sample(locked))]);
        excel(&root.join("u.xls"), "Workbook", false);
        put("v.xls", b"<table><tr><td>\nneedle</td></tr></table>"); // a web page under that name: searched as text
        let mut u16le = vec![0xFF, 0xFE];
        u16le.extend("x Needle".encode_utf16().flat_map(u16::to_le_bytes));
        put(r"sub\b.md", &u16le);
        put(r"sub\c.txt", b"\xB9\xD9\xB4\xC3 needle"); // CP949 "바늘 needle"
        put(r"sub\cut.log", &"한글 로그를 여러 줄 적어 둔 파일의 앞부분입니다\n바늘 needle".as_bytes()[1..]); // starts inside a character
        let sec = "<hs:sec><hp:p><hp:t>첫 줄</hp:t></hp:p><hp:p><hp:t>바늘 needle</hp:t></hp:p></hs:sec>";
        put("d.hwpx", &crate::tests::zip_bytes(&[(b"Contents/section0.xml", sec.as_bytes(), true, 0x800)]));
        let odt = "<office:text><text:p>첫 줄</text:p><text:p>바늘 needle</text:p></office:text>";
        put("e.odt", &crate::tests::zip_bytes(&[(b"content.xml", odt.as_bytes(), true, 0x800)]));
        let slide = "<p:sld><a:p><a:r><a:t>바늘 needle</a:t></a:r></a:p></p:sld>";
        put("f.ppsx", &crate::tests::zip_bytes(&[(b"ppt/slides/slide1.xml", slide.as_bytes(), true, 0x800)]));
        let sheet = r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>바늘 needle</t></is></c></row></sheetData></worksheet>"#;
        put("g.xlsx", &crate::tests::zip_bytes(&[(b"xl/worksheets/sheet1.xml", sheet.as_bytes(), true, 0x800)]));
        let ods = "<table:table><table:table-row><table:table-cell><text:p>바늘 needle</text:p></table:table-cell></table:table-row></table:table>";
        put("h.ods", &crate::tests::zip_bytes(&[(b"content.xml", ods.as_bytes(), true, 0x800)]));
        // "첫 줄", "바늘 needle" in base64; the letters its attachment is stored as aren't words
        put("i.eml", b"Subject: x\r\nContent-Type: multipart/mixed; boundary=X\r\n\r\n--X\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n7LKrIOykhArrsJTripggbmVlZGxl\r\n--X\r\nContent-Type: application/pdf; name=a.pdf\r\nContent-Transfer-Encoding: base64\r\n\r\nneedle\r\n--X--\r\n");
        put("j.eml", b"not a mail\nneedle"); // searched as text
        // "바늘 needle" in CP949 bytes and in \u numbers, cut by codes; the font's name isn't one of its words
        put("k.rtf", br"{\rtf1\ansi\ansicpg949{\fonttbl{\f0\fnil\fcharset129 needle;}}\f0\'b9\'d9\'b4\'c3 nee{\b dle}\par}");
        put("l.doc", br"{\rtf1\ansi{\fonttbl{\f0 needle;}}\u-17388?\u-19816? {\b need}le\par}");
        put("m.rtf", b"not RTF\nneedle"); // searched as text
        put("tool.exe", b"needle"); // known binaries: never opened
        put("x.pdf", b"needle"); // no PDF: never searched as text
        // three pages: the second has "바늘 needle", the word broken across lines on it, the third again
        use crate::pdftext::{pdf_bytes, pdf_locked, pdf_stream, LOCKED};
        put("w.pdf", &pdf_locked(LOCKED[3])); // copying restricted, no password to open it
        put("n.pdf", &pdf_bytes(&[b"<</Type /Catalog /Pages 2 0 R>>", b"<</Kids [3 0 R 4 0 R 5 0 R] /Resources <</Font <</K 6 0 R /L 7 0 R>>>>>>", b"<</Type /Page>>", b"<</Contents 9 0 R>>", b"<</Contents 10 0 R>>",
            b"<</Subtype /Type0 /ToUnicode 8 0 R>>", b"<</Subtype /Type1 /Encoding /WinAnsiEncoding>>", &pdf_stream("", b"2 beginbfchar <0001> <BC14> <0002> <B298> endbfchar", true),
            &pdf_stream("", b"BT /K 9 Tf <00010002> Tj /L 9 Tf 9 0 Td (nee) Tj 0 -9 Td (dle) Tj ET", true), &pdf_stream("", b"BT /L 9 Tf (need) Tj 0 -9 Td (les) Tj ET", false)]));
        // saved web pages: "바늘 needle" in quoted-printable, its style sheet no words of it; cut by tags and codes; in the source
        put("o.mhtml", b"From: <Saved by Blink>\r\nContent-Type: multipart/related;\r\n\ttype=\"text/html\";\r\n\tboundary=\"----MultipartBoundary--x----\"\r\n\r\n\r\n------MultipartBoundary--x----\r\nContent-Type: text/html\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n<p>=EB=B0=94=EB=8A=98\r\nnee<b>d=\r\nle</b></p>\r\n------MultipartBoundary--x----\r\nContent-Type: text/css\r\n\r\n.needle { color: red }\r\n------MultipartBoundary--x------\r\n");
        put("p.html", b"<html><body>\r\n<p>&#48148;&#45720;\r\nnee<b>dle</b></p></body></html>");
        put("q.html", b"<html>\n<p class=\"needle\">nee<b>dle</b></p>\n</html>");
        put("bin.dat", b"needle\0\0\0"); // a NUL: opened, then left out
        put(r".git\config", b"needle"); // never entered
        put(r"hid\d.txt", b"needle");
        put(".env", b"needle");
        attrib_h(&root.join("hid"));
        attrib_h(&root.join(".env"));
        put("big.log", &vec![b'x'; GR_FILE_MAX as usize + 1]); // one endless line: given up, counted as large
        let row = format!("{}\n", "x".repeat(99));
        put(r"sub\huge.log", format!("{}the needle", row.repeat(180_000)).as_bytes()); // over 17 MB, the match at its very end
        // a junction back to the top: never followed, so nothing shows twice
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(root.join(r"sub\loop")).arg(&root).output();
        assert!(made.is_ok_and(|o| o.status.success()) && root.join(r"sub\loop\a.txt").exists());

        // the folder's own files come before any subfolder's; inside a folder, the listing's order (sorted here)
        let names = |hits: &[GrHit]| {
            let top = hits.iter().take_while(|h| h.rel.is_empty()).count();
            assert!(hits[top..].iter().all(|h| !h.rel.is_empty()), "the top folder's files first");
            let mut v: Vec<(String, String)> = hits.iter().map(|h| (h.rel.clone(), h.name.clone())).collect();
            v.sort();
            v
        };
        let pair = |rel: &str, name: &str| (rel.to_string(), name.to_string());
        let (hits, n, end) = run(&root, false);
        assert_eq!(names(&hits), [pair("", "a.txt"), pair("", "d.hwpx"), pair("", "e.odt"), pair("", "f.ppsx"), pair("", "g.xlsx"), pair("", "h.ods"), pair("", "i.eml"), pair("", "j.eml"), pair("", "k.rtf"), pair("", "l.doc"), pair("", "m.rtf"), pair("", "n.pdf"), pair("", "o.mhtml"), pair("", "p.html"), pair("", "q.html"), pair("", "r.doc"), pair("", "s.msg"), pair("", "t.msg"), pair("", "u.xls"), pair("", "v.xls"), pair("", "w.pdf"),pair("sub", "b.md"), pair("sub", "c.txt"), pair("sub", "cut.log"), pair("sub", "huge.log")]);
        assert_eq!((n, end), ([30, 1, 0, 0, 0, 1], Some(GrState::Done))); // .env, a.txt, big.log, bin.dat, d.hwpx, e.odt, f.ppsx, g.xlsx, h.ods, i.eml, j.eml, k.rtf, l.doc, m.rtf, n.pdf, o.mhtml, p.html, q.html, r.doc, s.msg, t.msg, tool.exe, u.xls, v.xls, w.pdf, x.pdf (no words), b.md, c.txt, cut.log, huge.log
        let pdf = hits.iter().find(|h| h.name == "n.pdf").unwrap();
        assert_eq!((pdf.line, pdf.cut.concat().as_str(), pdf.cut[1].as_str(), pdf.more), (Some(2), "바늘 nee dle", "nee dle", 1));
        let pdf = hits.iter().find(|h| h.name == "w.pdf").unwrap();
        assert_eq!((pdf.line, pdf.cut[1].as_str(), pdf.more), (Some(1), "needle", 0));
        // the large ones after all the others, read to the end
        let huge = hits.last().unwrap();
        assert_eq!((huge.name.as_str(), huge.line, huge.cut.concat().as_str(), huge.more), ("huge.log", Some(180_001), "the needle", 0));
        assert_eq!(job(|j| j.large.clone()), Some((2, 2, "huge.log".into(), 100)));
        let a = hits.iter().find(|h| h.name == "a.txt").unwrap();
        assert_eq!((a.line, a.cut[1].as_str(), a.more, a.dir.as_str()), (Some(2), "needle", 1, root.to_str().unwrap()));
        let b = hits.iter().find(|h| h.name == "b.md").unwrap();
        assert_eq!((b.line, b.cut[1].as_str(), b.dir.as_str()), (Some(1), "Needle", root.join("sub").to_str().unwrap()));
        let c = hits.iter().find(|h| h.name == "c.txt").unwrap();
        assert_eq!((c.cut[0].as_str(), c.cut[1].as_str()), (decode_text(b"\xB9\xD9\xB4\xC3 ").as_str(), "needle")); // in the system's code page
        let cut = hits.iter().find(|h| h.name == "cut.log").unwrap();
        assert_eq!((cut.line, cut.cut[0].as_str(), cut.cut[1].as_str()), (Some(2), "바늘 ", "needle")); // UTF-8 all the same
        for name in ["d.hwpx", "e.odt", "f.ppsx", "g.xlsx", "h.ods", "i.eml", "k.rtf", "l.doc", "o.mhtml", "p.html", "r.doc", "s.msg", "u.xls"] {
            let d = hits.iter().find(|h| h.name == name).unwrap();
            assert_eq!((d.line, d.cut[0].as_str(), d.cut[1].as_str(), d.more), (None, "바늘 ", "needle", 0), "{name}"); // a document, mail or web page's text: no line number
        }
        for name in ["j.eml", "m.rtf", "q.html", "t.msg", "v.xls"] {
            assert_eq!(hits.iter().find(|h| h.name == name).unwrap().line, Some(2), "{name}");
        }
        assert!(gr_status(GrState::Done, n, hits.len(), false).contains("skipped: 1 PDF with no readable text, 1 large")); // x.pdf, big.log

        // the documents', the mail's and the web pages' words are kept (j.eml is no mail, q.html matched in its source): the
        // same search again finds the same
        let kept = || words(&GR_WORDS).map.keys().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(kept(), ["d.hwpx", "e.odt", "f.ppsx", "g.xlsx", "h.ods", "i.eml", "n.pdf", "o.mhtml", "p.html", "r.doc", "s.msg", "u.xls", "w.pdf", "x.pdf"]);
        assert_eq!(run(&root, false), (hits, n, end));
        // a document saved since is found by its new words
        put("d.hwpx", &crate::tests::zip_bytes(&[(b"Contents/section0.xml", sec.replace("바늘", "새로 고친").as_bytes(), true, 0x800)]));

        // hidden items shown: the hidden file and folder join in
        let (hits, n, end) = run(&root, true);
        assert_eq!(hits.iter().find(|h| h.name == "d.hwpx").unwrap().cut[0], "새로 고친 ");
        assert_eq!(names(&hits), [pair("", ".env"), pair("", "a.txt"), pair("", "d.hwpx"), pair("", "e.odt"), pair("", "f.ppsx"), pair("", "g.xlsx"), pair("", "h.ods"), pair("", "i.eml"), pair("", "j.eml"), pair("", "k.rtf"), pair("", "l.doc"), pair("", "m.rtf"), pair("", "n.pdf"), pair("", "o.mhtml"), pair("", "p.html"), pair("", "q.html"), pair("", "r.doc"), pair("", "s.msg"), pair("", "t.msg"), pair("", "u.xls"), pair("", "v.xls"), pair("", "w.pdf"),pair("hid", "d.txt"), pair("sub", "b.md"), pair("sub", "c.txt"), pair("sub", "cut.log"), pair("sub", "huge.log")]);
        assert_eq!((n, end), ([31, 1, 0, 0, 0, 1], Some(GrState::Done)));

        // a folder that can't be read is counted, and the search still ends; never in a newer search's job (below)
        assert_eq!(run(&root.join("gone"), false), (Vec::new(), [0, 0, 0, 1, 0, 0], Some(GrState::Done)));
        assert!(kept().is_empty()); // another folder: the last one's words are let go

        // a newer search (or the popup closing) stops a walk at once, and an old walk's rows go nowhere
        let g = GR_GEN.fetch_add(1, Ordering::Relaxed) + 1;
        job(|j| *j = Job { gen: g, ..Job::default() });
        GR_GEN.fetch_add(1, Ordering::Relaxed);
        gr_walk(root.clone(), "needle".into(), false, g, 4);
        gr_walk(root.join("gone"), "needle".into(), false, g, 4); // nor is its unreadable folder counted
        assert_eq!(job(|j| (j.hits.len(), j.n, j.end)), (0, [0; 6], None));
        let g = GR_GEN.fetch_add(1, Ordering::Relaxed) + 1;
        job(|j| *j = Job { gen: g + 1, ..Job::default() });
        gr_walk(root.clone(), "needle".into(), false, g, 4);
        gr_walk(root.join("gone"), "needle".into(), false, g, 4);
        assert_eq!(job(|j| (j.hits.len(), j.n, j.end)), (0, [0; 6], None));

        // 501 matching files: stops at 500, marked as cut short
        std::fs::create_dir_all(&flat).unwrap();
        for k in 0..=GR_HITS_MAX {
            std::fs::write(flat.join(format!("f{k}.txt")), b"needle").unwrap();
        }
        let (hits, n, end) = run(&flat, false);
        assert_eq!((hits.len(), n[0], end), (GR_HITS_MAX, GR_HITS_MAX, Some(GrState::Capped)));

        // batches across subfolders, binary (a large one too) and heavy files among them: one reader or four, the same rows in
        // the same order, the same counts and end
        for d in 0..10 {
            let dir = many.join(format!("d{d}"));
            std::fs::create_dir_all(&dir).unwrap();
            for k in 0..20 {
                std::fs::write(dir.join(format!("f{k}.txt")), if k % 2 == 0 { "x\nneedle" } else { "nothing" }).unwrap();
            }
            std::fs::write(dir.join("g.exe"), b"needle").unwrap();
            std::fs::write(dir.join("g.docx"), b"needle").unwrap(); // not a document: unreadable
            std::fs::write(dir.join("a-heavy.txt"), format!("{}needle", "line\n".repeat(250_000))).unwrap();
            std::fs::File::create(dir.join("g.log")).unwrap().set_len(GR_FILE_MAX + 1).unwrap();
        }
        let (one, four) = (run_on(&many, false, 1), run_on(&many, false, 4));
        assert_eq!((one.0.len(), one.1, one.2), (110, [240, 0, 0, 0, 10, 0], Some(GrState::Done)));
        assert_eq!(one, four);

        // files that couldn't be read are counted: no document, one with a password (an OLE file), one held by another
        // program; not an empty document, Office's ~$ file or a binary
        std::fs::create_dir_all(&shut).unwrap();
        for (name, b) in [("a.docx", &b"needle"[..]), ("b.xlsx", b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1\0\0needle"), ("c.txt", b"needle"), ("d.docx", b""), ("~$a.docx", b"needle"), ("e.dat", b"needle\0"), ("g.pdf", b"needle"), ("h.pdf", b"")] {
            std::fs::write(shut.join(name), b).unwrap();
        }
        let hold = |name: &str| std::fs::OpenOptions::new().read(true).share_mode(0).open(shut.join(name)).unwrap();
        let small = hold("c.txt");
        // a PDF held is unreadable, not one without text; an empty one is neither
        let pdf = hold("g.pdf");
        assert_eq!(run(&shut, false), (Vec::new(), [8, 0, 0, 0, 4, 0], Some(GrState::Done)));
        drop(pdf);
        for workers in [1, 4] {
            assert_eq!(run_on(&shut, false, workers), (Vec::new(), [8, 0, 0, 0, 3, 1], Some(GrState::Done)));
        }
        // a large one held: unreadable, not large
        std::fs::File::create(shut.join("f.log")).unwrap().set_len(GR_FILE_MAX + 1).unwrap();
        let large = hold("f.log");
        assert_eq!(run(&shut, false), (Vec::new(), [9, 0, 0, 0, 4, 1], Some(GrState::Done)));
        drop((small, large));
        let (hits, n, end) = run(&shut, false);
        assert_eq!((names(&hits), n, end), (vec![pair("", "c.txt")], [9, 0, 0, 0, 2, 1], Some(GrState::Done)));
        // so is a .doc with a password or cut short, whatever its size; not an empty one or Word's ~$ file. One full of
        // pictures is read after the others, one over GR_DOC_MAX is large
        word(&shut.join("i.doc"), true, 0);
        word(&shut.join("j.doc"), true, GR_FILE_MAX as usize);
        std::fs::write(shut.join("k.doc"), OLE_MAGIC).unwrap();
        std::fs::write(shut.join("l.doc"), b"").unwrap();
        std::fs::write(shut.join("~$i.doc"), b"\x06needle\0").unwrap();
        word(&shut.join("m.doc"), false, GR_FILE_MAX as usize);
        std::fs::write(shut.join("n.doc"), OLE_MAGIC).unwrap();
        std::fs::File::options().write(true).open(shut.join("n.doc")).unwrap().set_len(GR_DOC_MAX + 1).unwrap();
        // an Outlook mail cut short too; not an OLE file that is no mail. One with a large file attached is read all the same
        std::fs::write(shut.join("o.msg"), OLE_MAGIC).unwrap();
        mail(&shut.join("p.msg"), GR_FILE_MAX as usize + 7);
        word(&shut.join("q.msg"), false, 0);
        // an encrypted workbook is counted; the same format under Excel 95's name is read
        excel(&shut.join("r.xls"), "Workbook", true);
        excel(&shut.join("s.xlt"), "Book", false);
        let (hits, n, end) = run(&shut, false);
        assert_eq!((names(&hits), n, end), (vec![pair("", "c.txt"), pair("", "m.doc"), pair("", "p.msg"), pair("", "s.xlt")], [21, 1, 0, 0, 7, 1], Some(GrState::Done)));
        assert!(hits[1..].iter().all(|h| h.cut.concat() == "바늘 needle"));

        // files that trip the reader, a light and a heavy one: only they are unreadable
        let gen = GR_GEN.load(Ordering::Relaxed);
        let item = |k: usize| Item { path: PathBuf::new(), name: k.to_string(), dir: Arc::default(), kind: if k % 10 == 3 { GrKind::Office } else { GrKind::Text }, size: 1 };
        let items: Vec<Item> = (0..40).map(item).collect();
        for workers in [1, 4] {
            let found = gr_read(&items, workers, gen, &|it: &Item| {
                assert!(it.name != "7" && it.name != "13", "a test panic");
                Ok(Some((None, [it.name.clone(), String::new(), String::new()], 0)))
            });
            let got: Vec<Got<Option<String>>> = found.into_iter().map(|f| f.map(|f| f.map(|(_, [name, ..], _)| name))).collect();
            let want: Vec<Got<Option<String>>> = (0..40).map(|k| if k == 7 || k == 13 { Err(()) } else { Ok(Some(k.to_string())) }).collect();
            assert_eq!(got, want);
        }
        // deleted since it was listed: nothing missed; its folder gone too, as with a share that dropped off: unreadable.
        // One only counted is never unreadable
        let lost = [Item { path: shut.join("gone.txt"), ..item(1) }, Item { path: shut.join(r"gone\a.txt"), ..item(1) }, Item { kind: GrKind::Online, ..item(1) }];
        assert_eq!(gr_read(&lost, 1, gen, &|_: &Item| Err(())), [Ok(None), Err(()), Ok(None)]);

        job(|j| *j = Job::default());
        if com { unsafe { CoUninitialize() } }
        _ = std::fs::remove_dir(root.join(r"sub\loop"));
        for d in [&root, &flat, &many, &shut] { _ = std::fs::remove_dir_all(d); }
    }
}
