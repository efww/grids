// ---------- batch rename: the pure part (rules -> new names, checks, move order, presets) ----------
// No window or disk here, so all of it is covered by the tests at the bottom (run on Windows: joining a Mac's split-up
// letters, organize::composed, asks Win32's NormalizeString). The window is rename.rs.

use crate::docparse::{ansi_strict, legacy_cp, unpercent, zip_find, ZipEntry};
use crate::organize::composed;
use crate::quickfind::find_key;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Kind {
    Replace, // f0 find, f1 replace with; x match case, y regular expression
    Insert,  // f0 text, f1 position; mode start / end / at position
    Remove,  // f0 count, f1 position; mode counted from start / from end
    Number,  // f0 start, f1 step, f2 digits (empty: as many as the count needs), f3 separator; mode before / after / instead of the name
    Date,    // f0 pattern (yyyy yy MM dd HH mm ss), f1 separator; mode as Number; x photos and videos by their date taken
    Case,    // mode lower / UPPER / Title
    Trim,    // spaces at both ends and doubled ones
    List,    // f0 names, one per line ('|' between them in the field: no name can hold one); see list_names
    Subs,    // no fields: a subtitle takes its video's new name, wherever the rule is in the stack; see sub_pairs
    Pad,     // f0 digits (empty: as many as the longest number has); mode every number / first / last; see pad_numbers
    Unique,  // no fields: a number only where names clash, wherever the rule is in the stack; mode " (2)" / "_2" / "-2"; see number_clashes
    Song,    // no fields: a music file's own number, artist and title instead of the name; mode the format; see song_name
    RealExt, // no fields: a wrong or missing extension becomes that of what the file holds, wherever the rule is in the stack; see fix_ext
    Garbled, // no fields: a name in %XX or in the wrong code page's letters becomes readable again; see fix_garbled
}

pub(crate) const KINDS: [Kind; 14] = [Kind::Replace, Kind::Insert, Kind::Remove, Kind::Number, Kind::Date, Kind::Case, Kind::Trim, Kind::List, Kind::Subs, Kind::Pad, Kind::Unique, Kind::Song, Kind::RealExt, Kind::Garbled];

const WORDS: [&str; 14] = ["replace", "insert", "remove", "number", "date", "case", "trim", "list", "subs", "pad", "unique", "song", "realext", "garbled"];

// One rule. The fields are kept as typed, so the editor shows what the user wrote; numbers are read when applied.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Rule {
    pub(crate) kind: Kind,
    pub(crate) on: bool,
    pub(crate) f: [String; 4],
    pub(crate) mode: u8,
    pub(crate) x: bool,
    pub(crate) y: bool,
}

impl Rule {
    pub(crate) fn new(kind: Kind) -> Rule {
        let f = |a: &str, b: &str, c: &str, d: &str| [a.into(), b.into(), c.into(), d.into()];
        let f = match kind {
            Kind::Number => f("1", "1", "", "_"),
            Kind::Date => f("yyyyMMdd", "_", "", ""),
            Kind::Remove => f("1", "0", "", ""),
            Kind::Insert => f("", "0", "", ""),
            _ => f("", "", "", ""),
        };
        // a song: number, artist and title at first
        Rule { kind, on: true, f, mode: if kind == Kind::Song { 2 } else { 0 }, x: false, y: false }
    }
}

// What a music file says of itself, as stored ("" or 0: it doesn't say).
#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct Song {
    pub(crate) track: u32,
    pub(crate) artist: String,
    pub(crate) title: String,
}

// What a rule needs of each file besides its name.
#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct Src {
    pub(crate) name: String,
    pub(crate) is_dir: bool,
    pub(crate) date: [u16; 6], // modified, local: year, month, day, hour, minute, second
    pub(crate) taken: Option<[u16; 6]>, // a photo's or video's date taken, once read (only when a date rule asks for it)
    pub(crate) song: Option<Song>, // a music file's info, once read (only when a song rule asks for it)
    pub(crate) real: Option<&'static str>, // the extension of what the file holds, once read and sure (only when a real-type rule asks for it)
    pub(crate) path: String, // full path ("" when not known): a "From a list" table is matched by it
}

fn num<T: std::str::FromStr + Default>(s: &str) -> T {
    s.trim().parse().unwrap_or_default()
}

/// "photo.JPG" -> ("photo", ".JPG"). Folders, names without a dot and ".gitignore" keep it all in the stem.
pub(crate) fn split_ext(name: &str, is_dir: bool) -> (&str, &str) {
    match name.rfind('.') {
        Some(k) if k > 0 && !is_dir => name.split_at(k),
        _ => (name, ""),
    }
}

// Case-insensitive plain replace, char by char (lowercasing a whole string can change its byte offsets).
fn replace_plain(s: &str, find: &str, with: &str, case: bool) -> String {
    if find.is_empty() {
        return s.to_string();
    }
    let same = |a: char, b: char| if case { a == b } else { a.to_lowercase().eq(b.to_lowercase()) };
    let (hay, pat): (Vec<char>, Vec<char>) = (s.chars().collect(), find.chars().collect());
    let mut out = String::new();
    let mut i = 0;
    while i < hay.len() {
        if i + pat.len() <= hay.len() && hay[i..i + pat.len()].iter().zip(&pat).all(|(&a, &b)| same(a, b)) {
            out.push_str(with);
            i += pat.len();
        } else {
            out.push(hay[i]);
            i += 1;
        }
    }
    out
}

fn title_case(s: &str) -> String {
    let mut out = String::new();
    let mut start = true;
    for c in s.chars() {
        if start {
            out.extend(c.to_uppercase());
        } else {
            out.extend(c.to_lowercase());
        }
        // an accent stored apart belongs to the letter before it
        start = if matches!(c, '\u{300}'..='\u{36F}') { start } else { !c.is_alphanumeric() && c != '\'' };
    }
    out
}

/// yyyyMMdd-style pattern; anything that is not a known token is copied as it is.
pub(crate) fn format_date(pat: &str, d: [u16; 6]) -> String {
    let toks: [(&str, String); 7] = [
        ("yyyy", format!("{:04}", d[0])),
        ("yy", format!("{:02}", d[0] % 100)),
        ("MM", format!("{:02}", d[1])),
        ("dd", format!("{:02}", d[2])),
        ("HH", format!("{:02}", d[3])),
        ("mm", format!("{:02}", d[4])),
        ("ss", format!("{:02}", d[5])),
    ];
    let mut out = String::new();
    let mut rest = pat;
    'next: while !rest.is_empty() {
        for (t, v) in &toks {
            if let Some(r) = rest.strip_prefix(t) {
                out += v;
                rest = r;
                continue 'next;
            }
        }
        let c = rest.chars().next().unwrap_or_default();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn place(name: &str, add: &str, sep: &str, mode: u8) -> String {
    match mode {
        1 => format!("{name}{sep}{add}"),
        2 => add.to_string(),
        _ => format!("{add}{sep}{name}"),
    }
}

/// k-th item's number. Digits left empty: as many as the largest number in the batch needs.
pub(crate) fn number_text(r: &Rule, k: usize, count: usize) -> String {
    let (start, step): (i64, i64) = (num(&r.f[0]), if r.f[1].trim().is_empty() { 1 } else { num(&r.f[1]) });
    let v = start.saturating_add(step.saturating_mul(k as i64));
    let last = start.saturating_add(step.saturating_mul(count.saturating_sub(1) as i64));
    let width = match r.f[2].trim() {
        "" => start.unsigned_abs().max(last.unsigned_abs()).to_string().len(),
        w => num::<usize>(w).min(20),
    };
    let digits = format!("{:0width$}", v.unsigned_abs());
    if v < 0 { format!("-{digits}") } else { digits }
}

/// A song's title or artist as part of a file name: '_' for what a name can't have, no spaces at the ends or doubled.
fn song_part(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The name without its extension: mode 0 "01 Title", 1 "Artist - Title", 2 "01 Artist - Title". None when the file
/// lacks any part of it.
fn song_name(mode: u8, song: &Song) -> Option<String> {
    let (no, artist, title) = (song.track, song_part(&song.artist), song_part(&song.title));
    if title.is_empty() || (mode != 0 && artist.is_empty()) || (mode != 1 && no == 0) {
        return None;
    }
    Some(match mode {
        0 => format!("{no:02} {title}"),
        1 => format!("{artist} - {title}"),
        _ => format!("{no:02} {artist} - {title}"),
    })
}

pub(crate) fn is_music(it: &Src) -> bool {
    let ext = split_ext(&it.name, it.is_dir).1.trim_start_matches('.').to_ascii_lowercase();
    crate::preview::AUDIO.contains(&ext.as_str())
}

/// Music files, and those of them without the info this mode needs, for the rule's hint.
pub(crate) fn song_counts(mode: u8, items: &[Src]) -> [usize; 2] {
    let music = || items.iter().filter(|it| is_music(it));
    [music().count(), music().filter(|it| it.song.as_ref().and_then(|s| song_name(mode, s)).is_none()).count()]
}

// ---------- "Repair garbled names": %EB%B3%B4 and the like -> 보 ----------
// After convmv (--unescape too) and browsers showing an address's %XX as letters. A name that isn't surely garbled stays.

/// The readable name of a garbled one; None: not garbled, not sure, or cut off midway. cp: the system's old code page.
fn fix_garbled(s: &str, cp: u32) -> Option<String> {
    let t = unescape(s, cp).or_else(|| from_western(s))?;
    if t.contains(|c: char| c.is_control() || c == '\u{FFFD}') {
        return None;
    }
    let t = song_part(&t);
    let t = composed(&t).unwrap_or(t); // an address from a Mac: letters in parts
    (!t.is_empty() && t != s).then_some(t)
}

fn non_ascii(s: &str) -> usize {
    s.chars().filter(|c| !c.is_ascii()).count()
}

/// %XX as letters, and a web form's '+' as the space it stands for.
fn unescape(s: &str, cp: u32) -> Option<String> {
    let t = unescape_only(s, cp)?;
    // a form leaves no space or %20; a '+' at an end, before the extension or doubled is the name's own ("C++")
    let form = non_ascii(&t) > non_ascii(s) && !s.contains(' ') && !s.contains("%20") && s.split('+').all(|p| !p.is_empty() && !p.starts_with('.'));
    if form { unescape_only(&s.replace('+', " "), cp) } else { Some(t) }
}

fn unescape_only(s: &str, cp: u32) -> Option<String> {
    let mut t = s.to_string();
    // encoded twice (%25EB) or three times: until letters come out
    for _ in 0..3 {
        let codes: Vec<u8> = t.as_bytes().windows(3).filter(|w| w[0] == b'%' && w[1].is_ascii_hexdigit() && w[2].is_ascii_hexdigit()).flat_map(unpercent).collect();
        if codes.is_empty() || non_ascii(&t) > non_ascii(s) {
            break;
        }
        // no encoder touches plain letters and digits: "50%50" is just a name
        if codes.iter().any(u8::is_ascii_alphanumeric) {
            return None;
        }
        t = match String::from_utf8(unpercent(t.as_bytes())) {
            Ok(x) => x,
            Err(e) if t.is_ascii() => {
                let (b, e) = (e.as_bytes(), e.utf8_error());
                // UTF-8 that breaks off after a good start is a cut name, not the old code page
                let cut = !b[..e.valid_up_to()].is_ascii() || e.error_len() != Some(1);
                match cp {
                    932 | 936 | 950 if !cut => ansi_strict(b, cp)?,
                    _ => hangul(b)?, // a one-byte code page takes any byte, so it proves nothing
                }
            }
            Err(_) => return None,
        };
    }
    (t != s).then_some(t)
}

/// A name whose UTF-8 or Korean bytes were read as Western European letters (Windows-1252 or Latin-1).
fn from_western(s: &str) -> Option<String> {
    static HIGH: OnceLock<Vec<(char, u8)>> = OnceLock::new(); // 1252's letters for 0x80-0x9F
    if s.is_ascii() {
        return None;
    }
    let high = HIGH.get_or_init(|| (0x80..=0x9F).filter_map(|b| Some((ansi_strict(&[b], 1252)?.chars().next()?, b))).collect());
    let b: Vec<u8> = s.chars().map(|c| u8::try_from(c).ok().or_else(|| high.iter().find(|h| h.0 == c).map(|h| h.1))).collect::<Option<_>>()?;
    String::from_utf8(b).map_or_else(|e| hangul(e.as_bytes()), Some)
}

/// Code page 949 bytes as text, only when all past ASCII are pairs of its everyday Hangul, two at least ("Müller" has none).
fn hangul(b: &[u8]) -> Option<String> {
    let (mut k, mut n) = (0, 0);
    while k < b.len() {
        if b[k].is_ascii() {
            k += 1;
        } else if (0xB0..=0xC8).contains(&b[k]) && matches!(b.get(k + 1), Some(0xA1..=0xFE)) {
            (k, n) = (k + 2, n + 1);
        } else {
            return None;
        }
    }
    if n >= 2 { ansi_strict(b, 949) } else { None }
}

// ---------- "Match the real file type": the extension of what the file holds ----------
// After Unix `file`, TrID and XnView's "wrong extension, rename?". Only marks that are sure: TIFF (camera raw starts the
// same), old Office / HWP (one container for many types), programs and MP3 tags (AAC has them too) say nothing.

// The extensions that may be replaced; any other stays, whatever the file holds (.apk and .cbz are ZIPs by design).
const FIXABLE: [&str; 10] = ["jpg", "jpeg", "jfif", "png", "gif", "webp", "heic", "avif", "bmp", "pdf"];

/// What a file is by its first bytes (64 are enough), as an extension. "zip": zip_kind tells which kind.
pub(crate) fn real_kind(head: &[u8]) -> Option<&'static str> {
    const MARKS: [(&[u8], &str); 8] = [
        (b"\xFF\xD8\xFF", "jpg"),
        (b"\x89PNG\r\n\x1A\n", "png"),
        (b"GIF87a", "gif"),
        (b"GIF89a", "gif"),
        (b"%PDF-", "pdf"),
        (b"7z\xBC\xAF\x27\x1C", "7z"),
        (b"Rar!\x1A\x07", "rar"),
        (b"PK\x03\x04", "zip"),
    ];
    if let Some((_, k)) = MARKS.iter().find(|(m, _)| head.starts_with(m)) {
        return Some(k);
    }
    let brand = head.get(8..12)?;
    if head.starts_with(b"RIFF") && brand == b"WEBP" {
        return Some("webp");
    }
    if &head[4..8] != b"ftyp" {
        return None;
    }
    match brand {
        b"heic" | b"heix" => Some("heic"),
        b"avif" => Some("avif"),
        b"isom" | b"mp42" => Some("mp4"),
        b"qt  " => Some("mov"),
        // HEIC and AVIF both use these: the compatible brands, up to the box's end, say which
        b"mif1" | b"msf1" => {
            let end = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
            let brands = || head.get(16..end.min(head.len())).unwrap_or(&[]).chunks_exact(4);
            match (brands().any(|b| b == b"avif"), brands().any(|b| b == b"heic" || b == b"heix")) {
                (true, false) => Some("avif"),
                (false, true) => Some("heic"),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Which kind of ZIP: Office without macros, or a plain one. None for the other formats that are ZIPs inside (epub, odt,
/// hwpx, jar, apk), macro documents, and one with nothing in it.
pub(crate) fn zip_kind(es: &[ZipEntry]) -> Option<&'static str> {
    let has = |n: &str| zip_find(es, n).is_some();
    if es.is_empty() || has("mimetype") || has("AndroidManifest.xml") || es.iter().any(|e| e.name.starts_with("META-INF/") || e.name.ends_with("vbaProject.bin")) {
        return None;
    }
    if !has("[Content_Types].xml") {
        return Some("zip");
    }
    [("word/document.xml", "docx"), ("xl/workbook.xml", "xlsx"), ("ppt/presentation.xml", "pptx")].into_iter().find(|(n, _)| has(n)).map(|(_, k)| k)
}

// No extension, or one of FIXABLE. Not ".gitignore", nor a name Windows can't have ("NUL" would open the device).
fn fixable(name: &str) -> bool {
    let ext = split_ext(name, false).1.to_ascii_lowercase();
    invalid(name).is_none() && if ext.is_empty() { !name.starts_with('.') } else { FIXABLE.contains(&&ext[1..]) }
}

/// The name with the extension of what the file holds; None when it stays (right already, or not to be touched).
fn fix_ext(name: &str, real: &str) -> Option<String> {
    let (stem, ext) = split_ext(name, false);
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    (fixable(name) && ext != real && (ext.as_str(), real) != ("jpeg", "jpg")).then(|| format!("{stem}.{real}"))
}

/// Files whose first bytes the rule needs.
pub(crate) fn asks_real(it: &Src) -> bool {
    !it.is_dir && fixable(&it.name)
}

/// Files with a wrong extension, those without one, and those without one not recognized, for the rule's hint.
pub(crate) fn real_counts(items: &[Src]) -> [usize; 3] {
    let mut n = [0; 3];
    for it in items.iter().filter(|it| asks_real(it)) {
        let bare = split_ext(&it.name, false).1.is_empty();
        match it.real {
            Some(real) if fix_ext(&it.name, real).is_some() => n[bare as usize] += 1,
            None if bare => n[2] += 1,
            _ => {}
        }
    }
    n
}

fn chars_at(s: &str, k: usize) -> usize {
    s.char_indices().nth(k).map_or(s.len(), |(b, _)| b)
}

/// regex-lite reads `$1_` as the group named "1_" (always empty), so make number references explicit:
/// `$2_$1` -> `${2}_${1}`, `$1abc` -> `${1}abc`, `$10` -> `${10}`. A group name can't start with a digit,
/// so only references that were always empty change. `$$`, `${…}`, `$name` and a trailing `$` stay as they are.
fn group_refs(rep: &str) -> Cow<'_, str> {
    let b = rep.as_bytes();
    let mut out = String::new();
    let (mut i, mut done) = (0, 0); // rep[..done] is already in out
    while i < b.len() {
        if b[i] != b'$' {
            i += 1;
            continue;
        }
        match b.get(i + 1) {
            Some(b'$') => i += 2,
            Some(b'{') => i = rep[i..].find('}').map_or(b.len(), |e| i + e + 1),
            Some(c) if c.is_ascii_digit() => {
                let end = i + 1 + b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
                out.push_str(&rep[done..i]);
                out.push_str("${");
                out.push_str(&rep[i + 1..end]);
                out.push('}');
                (i, done) = (end, end);
            }
            _ => i += 1,
        }
    }
    if done == 0 {
        Cow::Borrowed(rep)
    } else {
        out.push_str(&rep[done..]);
        Cow::Owned(out)
    }
}

/// Zeros before the numbers with fewer digits than asked for; longer ones stay. Digits left empty: as many as the
/// longest number of the group. Every number: those in one folder with the same text before them (any case, numbers
/// in it alike), so "1080p" further on doesn't count; first or last only: that number of every name in the folder.
/// `names` are as the rules before left them, with the extension when `ext_too`: it is never padded ("mp3").
fn pad_numbers(r: &Rule, names: &mut [String], items: &[Src], ext_too: bool) {
    let fixed = match r.f[0].trim() {
        "" => None,
        w => Some(num::<usize>(w).min(20)),
    };
    let dirs = dir_ids(items);
    let mut longest: HashMap<(usize, String), usize> = HashMap::new();
    let mut found = Vec::new(); // per name: the numbers' places and groups
    for (k, name) in names.iter().enumerate() {
        let s = if ext_too { split_ext(name, items[k].is_dir).0 } else { name.as_str() };
        let (mut runs, mut before, mut at) = (Vec::new(), String::new(), 0);
        while let Some(a) = s[at..].find(|c: char| c.is_ascii_digit()).map(|n| at + n) {
            let b = s[a..].find(|c: char| !c.is_ascii_digit()).map_or(s.len(), |n| a + n);
            before += &s[at..a].to_lowercase();
            runs.push((a..b, (dirs[k], if r.mode == 0 { before.clone() } else { String::new() })));
            before.push('0');
            at = b;
        }
        match r.mode {
            0 => {}
            1 => runs.truncate(1),
            _ => _ = runs.drain(..runs.len().saturating_sub(1)),
        }
        for (at, group) in &runs {
            let n = longest.entry(group.clone()).or_default();
            *n = at.len().max(*n);
        }
        found.push(runs);
    }
    for (name, runs) in names.iter_mut().zip(found) {
        // from the end, so the places before stay right
        for (at, group) in runs.into_iter().rev() {
            let want = fixed.unwrap_or(longest[&group]);
            name.insert_str(at.start, &"0".repeat(want.saturating_sub(at.len())));
        }
    }
}

// ---------- "From a list": a copied list of names, one per item ----------
// After Total Commander's multi-rename "Load names from file", Bulk Rename Utility's Import Rename Pairs and
// editing names in a text editor (vidir, Directory Opus): copy the file list (⇄ "Copy the file list as a table"),
// fix the names in Excel or Notepad, paste them back.

/// The list's lines: line breaks of any kind and '|' (the field's separator) split them; blank ones at the end go.
pub(crate) fn list_lines(text: &str) -> Vec<&str> {
    // "\r\n" is one break, so the \r goes with its \n first
    let mut out: Vec<&str> = text.split('\n').flat_map(|l| l.strip_suffix('\r').unwrap_or(l).split(['\r', '|'])).collect();
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out
}

/// The lines as the field holds them: " | " between them. Only spaces are trimmed: a tab at the end is an empty
/// new name ("b.jpg<Tab>" from Excel), and without it the line would no longer read as a pair.
pub(crate) fn list_field(text: &str) -> String {
    list_lines(text).iter().map(|l| l.trim_matches(' ')).collect::<Vec<_>>().join(" | ")
}

// One cell as written: spaces at both ends, the quotes Excel puts around a cell and the ' a table copy puts
// before = + - @ (listing.rs) go.
fn cell_text(c: &str) -> String {
    let mut s = c.trim();
    let quoted;
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        quoted = s[1..s.len() - 1].replace("\"\"", "\"");
        s = quoted.as_str();
    }
    let s = s.strip_prefix('\'').filter(|r| r.starts_with(['=', '+', '-', '@'])).unwrap_or(s);
    s.trim().trim_end_matches(['\\', '/']).to_string()
}

/// One cell as a name: cell_text, a full path's folders gone too.
fn list_cell(c: &str) -> String {
    cell_text(c).rsplit(['\\', '/']).next().unwrap_or("").trim().to_string()
}

// Grids' own table (listing.rs), English or Korean: its first line.
fn table_head(line: &str) -> bool {
    let mut c = line.split('\t').map(str::trim);
    matches!((c.next(), c.next()), (Some("Name"), Some("Date modified")) | (Some("이름"), Some("수정한 날짜")))
}

/// How many names the list gives (a table's header line not counted).
pub(crate) fn list_count(text: &str) -> usize {
    let lines = list_lines(text);
    lines.len() - lines.first().is_some_and(|l| table_head(l)) as usize
}

/// The new name per item, or None (keeps its name). Three shapes:
/// Grids' table: matched by its Full path column (renamed in the Name column), not by order; by the file name
/// alone only for an item whose path isn't there and whose name no other item has (the same name in two folders
/// of the batch: never both given one line's name);
/// "current name<Tab>new name" on every line, some current name one of the items': matched by name (any case);
/// anything else: line k (its first column) for item k, a blank line leaving that item as it is.
/// A Mac's split-up letters match joined ones, unless the batch holds one name stored both ways: then only as
/// stored, or both files would get one line's name.
pub(crate) fn list_names(text: &str, items: &[Src]) -> Vec<Option<String>> {
    let lines = list_lines(text);
    let some = |s: String| (!s.is_empty()).then_some(s);
    let distinct = |f: fn(&str) -> String| items.iter().map(|it| (f(&it.name), f(&it.path))).collect::<HashSet<_>>().len();
    let fold: fn(&str) -> String = if distinct(find_key) < distinct(str::to_lowercase) { str::to_lowercase } else { find_key };
    let by_name = |map: HashMap<String, String>| items.iter().map(|it| map.get(&fold(&it.name)).cloned()).collect();
    if lines.first().is_some_and(|l| table_head(l)) {
        let (mut paths, mut names) = (HashMap::new(), HashMap::new());
        for l in &lines[1..] {
            let c: Vec<&str> = l.split('\t').collect();
            let (path, new) = (cell_text(c.get(4).unwrap_or(&"")), list_cell(c[0]));
            let old = list_cell(&path);
            if !old.is_empty() && !new.is_empty() {
                paths.entry(fold(&path)).or_insert(new.clone());
                names.entry(fold(&old)).or_insert(new);
            }
        }
        let mut seen: HashMap<String, usize> = HashMap::new();
        for it in items {
            *seen.entry(fold(&it.name)).or_default() += 1;
        }
        return items
            .iter()
            .map(|it| {
                let name = fold(&it.name);
                let by_path = (!it.path.is_empty()).then(|| paths.get(&fold(&it.path))).flatten();
                by_path.or_else(|| (seen[&name] == 1).then(|| names.get(&name)).flatten()).cloned()
            })
            .collect();
    }
    let filled = || lines.iter().filter(|l| !l.trim().is_empty());
    if filled().all(|l| l.contains('\t')) {
        let names: HashSet<String> = items.iter().map(|it| fold(&it.name)).collect();
        let pairs: Vec<(String, String)> = filled().map(|l| l.split_once('\t').unwrap_or((l, ""))).map(|(a, b)| (fold(&list_cell(a)),list_cell(b.split('\t').next().unwrap_or("")))).collect();
        if pairs.iter().any(|(old, _)| names.contains(old)) {
            let mut map = HashMap::new();
            for (old, new) in pairs.into_iter().filter(|(_, n)| !n.is_empty()) {
                map.entry(old).or_insert(new);
            }
            return by_name(map);
        }
    }
    (0..items.len()).map(|k| lines.get(k).and_then(|l| some(list_cell(l.split('\t').next().unwrap_or(""))))).collect()
}

/// Copied text worth putting in a new "From a list" rule: two names or more, none with a character names can't
/// have (an address or a sentence stays out of the preview).
pub(crate) fn looks_like_list(text: &str) -> bool {
    let lines = list_lines(text);
    let head = lines.first().is_some_and(|l| table_head(l)) as usize;
    let names: Vec<String> = lines[head..].iter().map(|l| list_cell(l.split('\t').next().unwrap_or(""))).filter(|n| !n.is_empty()).collect();
    names.len() >= 2 && !lines.iter().any(|l| l.contains("://")) && names.iter().all(|n| invalid(n) != Some(Status::BadChar))
}

// ---------- "Match subtitles to videos": a subtitle takes the name of its episode's video ----------
// After FileBot's episode matching and the subtitle renamers: players show a subtitle by itself only when it is
// named as its video. Whatever isn't sure keeps its name.

pub(crate) const SUBTITLES: &[&str] = &["smi", "srt", "ass", "ssa", "vtt", "sub", "idx", "sup"];
// what may follow the video's name in a subtitle's (".ko", ".en.forced"): kept
const SUB_MARKS: &[&str] = &[
    "ko", "kor", "kr", "ko-kr", "en", "eng", "en-us", "en-gb", "ja", "jpn", "jp", "ja-jp", "zh", "chi", "chs", "cht", "zh-cn", "zh-tw", "zh-hans",
    "zh-hant", "es", "spa", "fr", "fre", "de", "ger", "ita", "pt", "por", "pt-br", "ru", "rus", "forced", "sdh", "cc", "default",
];

/// Some(true): a video, Some(false): a subtitle.
fn media(it: &Src) -> Option<bool> {
    let ext = split_ext(&it.name, it.is_dir).1.trim_start_matches('.').to_ascii_lowercase();
    let is = |list: &[&str]| list.contains(&ext.as_str());
    if is(crate::preview::VIDEOS) { Some(true) } else { is(SUBTITLES).then_some(false) }
}

/// "Show 3.ko.forced" -> ("Show 3", ".ko.forced")
fn sub_marks(stem: &str) -> (&str, &str) {
    let mut at = stem.len();
    while let Some(k) = stem[..at].rfind('.').filter(|&k| k > 0 && SUB_MARKS.contains(&stem[k + 1..at].to_ascii_lowercase().as_str())) {
        at = k;
    }
    stem.split_at(at)
}

// A whole number of 1 to `max` digits.
fn int(t: &str, max: usize) -> Option<u32> {
    (t.len() <= max && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse().ok()).flatten()
}

/// (season, episode) read from a name without its extension: S01E03 / 1x03, then 3화 / 제3회 / EP03 / E03, then the
/// last number of 1 to 3 digits standing on its own outside brackets (not a date, 5.1 sound or H.264).
fn episode(stem: &str) -> Option<(Option<u32>, u32)> {
    let s = stem.to_ascii_lowercase();
    // runs of ASCII letters and digits: (what is between it and the run before, the run, all that follows)
    let mut runs: Vec<(&str, &str, &str)> = Vec::new();
    let mut rest = s.as_str();
    while let Some(a) = rest.find(|c: char| c.is_ascii_alphanumeric()) {
        let b = rest[a..].find(|c: char| !c.is_ascii_alphanumeric()).map_or(rest.len(), |n| a + n);
        runs.push((&rest[..a], &rest[a..b], &rest[b..]));
        rest = &rest[b..];
    }
    let lead = |t: &str| t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len(); // digits it starts with
    for (_, t, _) in &runs {
        let se = t.strip_prefix('s').and_then(|t| t.split_once('e')).map(|(a, b)| (a, &b[..lead(b)], 4));
        // 1x03, not 1920x1080 or the 1x264 of "5.1x264"
        let x = || t.split_once('x').map(|(a, b)| (a, &b[..lead(b)], 3)).filter(|(_, b, _)| b.len() > 1 && !matches!(*b, "264" | "265"));
        if let Some((season, no)) = se.or_else(x).and_then(|(a, b, max)| int(a, 2).zip(int(b, max))) {
            return Some((Some(season), no));
        }
    }
    let ver = |t: &str| t.find('v').filter(|&k| k > 0 && int(&t[k + 1..], 1).is_some()).unwrap_or(t.len()); // "03v2": up to the v
    for (i, (sep, t, after)) in runs.iter().enumerate() {
        let no = if after.starts_with(['화', '회']) {
            // "12.5화" and "1-2화" are no single episode
            if i > 0 && int(runs[i - 1].1, 3).is_some() && int(t, 4).is_some() && (matches!(*sep, "-" | "~") || (*sep == "." && t.len() == 1)) {
                return None;
            }
            int(t.trim_start_matches(|c: char| !c.is_ascii_digit()), 4)
        } else {
            t.strip_prefix("ep").or(t.strip_prefix('e')).and_then(|d| int(&d[..ver(d)], 4))
        };
        if let Some(no) = no {
            return Some((None, no));
        }
    }
    let mut depth = 0usize;
    runs.retain(|(sep, _, _)| {
        for c in sep.chars() {
            match c {
                '[' | '(' => depth += 1,
                ']' | ')' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        depth == 0
    });
    let run = |k: usize| runs.get(k).copied().unwrap_or_default();
    // run k ends in a digit and ".n" follows, n one digit ("5.1", "ddp5.1", "12.5", "5.1ch"): both digits
    let dotted = |k: usize| {
        let ((_, a, _), (sep, b, _)) = (run(k), run(k + 1));
        a.bytes().last().filter(|c| c.is_ascii_digit() && sep == "." && lead(b) == 1).map(|c| (c, b.as_bytes()[0]))
    };
    let sound = |k: usize| {
        let a = run(k).1;
        (a.len() == 1 || int(a, 9).is_none()) && matches!(dotted(k), Some((b'1' | b'2', b'0') | (b'2' | b'5' | b'6' | b'7', b'1')))
    };
    let date = |k: usize| {
        let ((_, y, _), (a, m, _), (b, d, _)) = (run(k), run(k + 1), run(k + 2));
        let year = int(y, 4).is_some_and(|n| y.len() == 2 || (1900..2100).contains(&n));
        let within = |t: &str, max: u32| int(t, 2).is_some_and(|n| (1..=max).contains(&n) && (y.len() == 4 || t.len() == 2));
        year && a == b && matches!(a, "." | "-" | "_") && within(m, 12) && within(d, 31)
    };
    let (mut last, mut k) = (None, 0);
    while k < runs.len() {
        let (sep, t, after) = runs[k];
        if date(k) {
            k += 3;
            continue;
        }
        if sound(k) {
            k += 2;
            continue;
        }
        if int(t, 3).is_some() && dotted(k).is_some() && !sound(k + 1) {
            return None; // "12.5": no whole episode
        }
        let glued = sep.ends_with(char::is_alphanumeric) || after.starts_with(char::is_alphanumeric); // "시즌2"
        let codec = k > 0 && matches!(run(k - 1).1, "h" | "x") && matches!(t, "264" | "265");
        if !glued && !codec && !matches!(run(k + 1).1, "bit" | "fps" | "ch") {
            last = int(&t[..ver(t)], 3).or(last);
        }
        k += 1;
    }
    last.map(|no| (None, no))
}

/// A number per item for the folder it is in (any case; paths not known: one folder).
fn dir_ids(items: &[Src]) -> Vec<usize> {
    let mut ids: HashMap<String, usize> = HashMap::new();
    items
        .iter()
        .map(|it| {
            let (n, dir) = (ids.len(), it.path.rfind(['\\', '/']).map_or("", |k| &it.path[..k]));
            *ids.entry(dir.to_ascii_lowercase()).or_insert(n)
        })
        .collect()
}

/// Per item, for a subtitle whose video is sure: that video, and what follows the video's name in the new one.
/// Only within a folder. One that has its video's name already is paired too, so it follows a video other rules rename.
fn sub_pairs(items: &[Src]) -> Vec<Option<(usize, String)>> {
    #[derive(PartialEq, Eq, Hash)]
    enum Key {
        Stem(usize, String),
        Season(usize, u32, u32),
        Episode(usize, u32),
        Video(usize),
        Sub(usize, String), // by extension
    }
    let dirs = dir_ids(items);
    let part = |i: usize| split_ext(&items[i].name, items[i].is_dir);
    let kinds: Vec<Option<bool>> = items.iter().map(media).collect();
    let mut seen: HashMap<Key, (usize, usize)> = HashMap::new(); // how many, the first one
    let mut season = vec![None; items.len()];
    for i in 0..items.len() {
        let (d, (stem, ext)) = (dirs[i], part(i));
        let mut add = |k: Key| seen.entry(k).or_insert((0, i)).0 += 1;
        match kinds[i] {
            Some(true) => {
                add(Key::Video(d));
                add(Key::Stem(d, stem.to_lowercase()));
                if let Some((s, no)) = episode(stem) {
                    add(Key::Episode(d, no));
                    if let Some(s) = s {
                        add(Key::Season(d, s, no));
                    }
                    season[i] = s;
                }
            }
            Some(false) => add(Key::Sub(d, ext.to_ascii_lowercase())),
            None => {}
        }
    }
    let one = |k: Key| seen.get(&k).filter(|(n, _)| *n == 1).map(|&(_, i)| i);
    let pair = |i: usize| {
        let (d, (stem, ext)) = (dirs[i], part(i));
        let (base, marks) = sub_marks(stem);
        let v = one(Key::Stem(d, stem.to_lowercase())).or_else(|| one(Key::Stem(d, base.to_lowercase()))).or_else(|| match episode(base) {
            Some((Some(s), no)) => one(Key::Season(d, s, no)).or_else(|| one(Key::Episode(d, no)).filter(|&v| season[v].is_none())),
            Some((None, no)) => one(Key::Episode(d, no)),
            None => one(Key::Sub(d, ext.to_ascii_lowercase())).and(one(Key::Video(d))), // a film and its subtitle
        })?;
        // named after its video already: all that follows stays
        let video = part(v).0;
        let own = stem.get(..video.len()).filter(|h| h.to_lowercase() == video.to_lowercase()).map(|h| &stem[h.len()..]);
        Some((v, own.filter(|t| !t.starts_with(char::is_alphanumeric)).unwrap_or(marks).to_string()))
    };
    let mut out: Vec<Option<(usize, String)>> = (0..items.len()).map(|i| (kinds[i] == Some(false)).then(|| pair(i)).flatten()).collect();
    // a name another item has now, or that two subtitles would get: they keep theirs, so the rest can still go
    let target = |i: usize, p: &Option<(usize, String)>| p.as_ref().map(|(v, tail)| key(dirs[i], &format!("{}{tail}{}", part(*v).0, part(i).1)));
    let now: HashMap<_, usize> = (0..items.len()).map(|i| (key(dirs[i], &items[i].name), i)).collect();
    for i in 0..out.len() {
        if target(i, &out[i]).and_then(|t| now.get(&t)).is_some_and(|&j| j != i) {
            out[i] = None;
        }
    }
    let targets: Vec<_> = out.iter().enumerate().map(|(i, p)| target(i, p)).collect();
    let mut times: HashMap<_, usize> = HashMap::new();
    for t in targets.iter().flatten() {
        *times.entry(t).or_default() += 1;
    }
    for (p, t) in out.iter_mut().zip(&targets) {
        if t.as_ref().is_some_and(|t| times[t] > 1) {
            *p = None;
        }
    }
    out
}

/// Videos, subtitles, and the subtitles paired, for the rule's hint.
pub(crate) fn sub_counts(items: &[Src]) -> [usize; 3] {
    let count = |video: bool| items.iter().filter(|it| media(it) == Some(video)).count();
    [count(true), count(false), sub_pairs(items).iter().flatten().count()]
}

/// "Number the clashes", after the renamers that number on a clash and Explorer's copies: a new name that is taken
/// gets the smallest free number from 2, before the extension. An item that keeps its name has it first, then the
/// first item (as the pane shows them) to get each name; only then are numbers given, so none takes a name another
/// item gets without one. Files of one folder with the same old stem and the same new one (RAW + JPG + XMP) get one
/// number. `taken` as in new_names; a name an item of the batch has now counts as free, as in check. `skip`: named
/// later (paired subtitles). Names that can't be used stay as they are, for check to mark.
fn number_clashes(mode: u8, names: &mut [String], items: &[Src], skip: &dyn Fn(usize) -> bool, taken: &dyn Fn(usize, &str) -> bool) {
    let (open, close) = [(" (", ")"), ("_", ""), ("-", "")][mode.min(2) as usize];
    let dirs = dir_ids(items);
    let split = |i: usize, n: &str| {
        let (stem, ext) = split_ext(n, items[i].is_dir);
        (stem.to_string(), ext.to_string())
    };
    let sources: HashSet<(usize, String)> = items.iter().zip(&dirs).map(|(it, d)| key(*d, &it.name)).collect();
    let mut held: HashSet<(usize, String)> = HashSet::new();
    let (mut units, mut unit_at, mut times) = (Vec::<Vec<usize>>::new(), HashMap::new(), HashMap::new());
    for (i, n) in names.iter().enumerate().filter(|(i, _)| !skip(*i)) {
        let (old, k) = (&items[i].name, key(dirs[i], n));
        if k == key(dirs[i], old) {
            held.insert(k);
            continue;
        }
        let (stem, ext) = split(i, &k.1);
        // "a.jpg" -> ".jpg": nothing left of the name, and a number would go after the extension
        let emptied = ext.is_empty() && n.starts_with('.') && !old.starts_with('.');
        if emptied || invalid(n).is_some() {
            continue;
        }
        let unit = (dirs[i], split(i, &old.to_lowercase()).0, stem);
        // two files of a unit that get one name (a.jpeg and a.jpg -> a.jpg) can't share a number: the second starts another
        let nth = times.entry((unit.clone(), ext)).or_insert(0usize);
        *nth += 1;
        let at = *unit_at.entry((unit, *nth)).or_insert(units.len());
        if at == units.len() {
            units.push(Vec::new());
        }
        units[at].push(i);
    }
    let free = |held: &HashSet<(usize, String)>, i: usize, n: &str| {
        let k = key(dirs[i], n);
        !held.contains(&k) && (sources.contains(&k) || !taken(i, &k.1))
    };
    units.retain(|u| {
        let ok = u.iter().all(|&i| free(&held, i, &names[i]));
        if ok {
            held.extend(u.iter().map(|&i| key(dirs[i], &names[i])));
        }
        !ok
    });
    // those that have a number of this name already go first, by it: the same rules again change nothing, whatever
    // order the pane is in
    units.sort_by_cached_key(|u| {
        let (old, new) = (split(u[0], &items[u[0]].name.to_lowercase()).0, split(u[0], &names[u[0]].to_lowercase()).0);
        let own = old.strip_prefix(&new).and_then(|t| t.strip_prefix(open)?.strip_suffix(close)?.parse::<u64>().ok());
        own.unwrap_or(u64::MAX)
    });
    // where to go on looking, per name and extensions: thousands of one name don't each start at 2
    let mut next: HashMap<(usize, Vec<(String, String)>), usize> = HashMap::new();
    for u in units {
        let parts: Vec<(String, String)> = u.iter().map(|&i| split(i, &names[i])).collect();
        let no = next.entry((dirs[u[0]], u.iter().map(|&i| split(i, &names[i].to_lowercase())).collect())).or_insert(2);
        let numbered = loop {
            let v: Vec<String> = parts.iter().map(|(stem, ext)| format!("{stem}{open}{no}{close}{ext}")).collect();
            *no += 1;
            if u.iter().zip(&v).all(|(&i, n)| free(&held, i, n)) {
                break v;
            }
        };
        for (i, n) in u.into_iter().zip(numbered) {
            held.insert(key(dirs[i], &n));
            names[i] = n;
        }
    }
}

// What a rule needs worked out once per batch, not per item.
enum Pre<'a> {
    None,
    Re(regex_lite::Regex, Cow<'a, str>),
    List(Vec<Option<String>>),
}

// One rule on one name part (ext: the extension kept apart, "" when it is renamed too).
fn apply_one(r: &Rule, pre: &Pre, s: &str, src: &Src, k: usize, count: usize, ext: &str) -> String {
    let len = s.chars().count();
    match r.kind {
        Kind::Replace => match pre {
            Pre::Re(re, rep) => re.replace_all(s, rep.as_ref()).into_owned(),
            _ => replace_plain(s, composed(&r.f[0]).as_deref().unwrap_or(&r.f[0]), &r.f[1], r.x),
        },
        Kind::List => match pre {
            // a line that ends in the item's own extension: not twice ("b.jpg" for "a.jpg" is "b.jpg")
            Pre::List(v) => match v.get(k).and_then(|n| n.as_deref()) {
                Some(n) if !ext.is_empty() && n.len() > ext.len() && n.is_char_boundary(n.len() - ext.len()) && n[n.len() - ext.len()..].eq_ignore_ascii_case(ext) => {
                    n[..n.len() - ext.len()].to_string()
                }
                Some(n) => n.to_string(),
                None => s.to_string(),
            },
            _ => s.to_string(),
        },
        Kind::Insert => {
            let at = match r.mode {
                0 => 0,
                1 => len,
                _ => num::<usize>(&r.f[1]).min(len),
            };
            let b = chars_at(s, at);
            format!("{}{}{}", &s[..b], r.f[0], &s[b..])
        }
        Kind::Remove => {
            let (n, pos) = (num::<usize>(&r.f[0]), num::<usize>(&r.f[1]));
            let (from, to) = match r.mode {
                0 => (pos.min(len), pos.saturating_add(n).min(len)),
                _ => (len.saturating_sub(pos).saturating_sub(n), len.saturating_sub(pos)),
            };
            format!("{}{}", &s[..chars_at(s, from)], &s[chars_at(s, to)..])
        }
        Kind::Number => place(s, &number_text(r, k, count), &r.f[3], r.mode),
        Kind::Date => {
            let d = if r.x { crate::organize::pick_date(src.taken, src.date) } else { src.date };
            place(s, &format_date(&r.f[0], d), &r.f[1], r.mode)
        }
        Kind::Case => match r.mode {
            0 => s.to_lowercase(),
            1 => s.to_uppercase(),
            _ => title_case(s),
        },
        Kind::Trim => s.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "),
        Kind::Song => match src.song.as_ref().and_then(|x| song_name(r.mode, x)) {
            // the extension is never part of it: put back here when it isn't kept apart
            Some(n) if ext.is_empty() => n + split_ext(&src.name, src.is_dir).1,
            Some(n) => n,
            None => s.to_string(),
        },
        Kind::Garbled => fix_garbled(s, legacy_cp()).unwrap_or_else(|| s.to_string()),
        Kind::Subs | Kind::Pad | Kind::Unique | Kind::RealExt => s.to_string(), // not name by name: see new_names
    }
}

/// New names for every item, in order. Err: a regular expression that doesn't compile (its message).
/// The rules get a Mac's split-up letters joined, as they are shown; a name they leave alone stays as it is stored.
/// taken(item, lowercased name): a file of that name is in the item's folder now (asked by Kind::Unique only).
pub(crate) fn new_names(rules: &[Rule], ext_too: bool, items: &[Src], taken: &dyn Fn(usize, &str) -> bool) -> Result<Vec<String>, String> {
    let mut res = Vec::new();
    for r in rules {
        res.push(match (r.on, r.kind, r.y) {
            (true, Kind::Replace, true) if !r.f[0].is_empty() => {
                let find = composed(&r.f[0]);
                let re = regex_lite::RegexBuilder::new(find.as_deref().unwrap_or(&r.f[0])).case_insensitive(!r.x).build().map_err(|e| e.to_string())?;
                Pre::Re(re, group_refs(&r.f[1]))
            }
            // matched to the items by their names as they are, before any rule
            (true, Kind::List, _) => Pre::List(list_names(&r.f[0], items)),
            _ => Pre::None,
        });
    }
    let n = items.len();
    let parts: Vec<(String, &str)> = items
        .iter()
        .map(|it| {
            let (stem, ext) = if ext_too { (it.name.as_str(), "") } else { split_ext(&it.name, it.is_dir) };
            (composed(stem).unwrap_or_else(|| stem.to_string()), ext)
        })
        .collect();
    let mut names: Vec<String> = parts.iter().map(|(start, _)| start.clone()).collect();
    // rule by rule, not name by name: padding looks at every name as the rules before left it
    for (r, pre) in rules.iter().zip(&res).filter(|(r, _)| r.on) {
        if r.kind == Kind::Pad {
            pad_numbers(r, &mut names, items, ext_too);
            continue;
        }
        for (k, s) in names.iter_mut().enumerate() {
            *s = apply_one(r, pre, s, &items[k], k, n, parts[k].1);
        }
    }
    for (k, s) in names.iter_mut().enumerate() {
        let listed = res.iter().any(|p| matches!(p, Pre::List(v) if v[k].is_some()));
        if *s == parts[k].0 && !listed {
            s.clone_from(&items[k].name);
        } else {
            s.push_str(parts[k].1);
        }
    }
    let on = |kind: Kind| rules.iter().find(|r| r.on && r.kind == kind);
    // on the finished names, before the clashes: a.jpg that is a WebP may meet a.webp
    if on(Kind::RealExt).is_some() {
        for (s, it) in names.iter_mut().zip(items) {
            if let Some(fixed) = it.real.and_then(|real| fix_ext(s, real)) {
                *s = fixed;
            }
        }
    }
    let pairs = if on(Kind::Subs).is_some() { sub_pairs(items) } else { vec![None; n] };
    // before the subtitles: they take their video's name with its number
    if let Some(r) = on(Kind::Unique) {
        number_clashes(r.mode, &mut names, items, &|i| pairs[i].is_some(), taken);
    }
    for (i, p) in pairs.into_iter().enumerate() {
        if let Some((v, tail)) = p {
            names[i] = format!("{}{tail}{}", split_ext(&names[v], false).0, split_ext(&items[i].name, false).1);
        }
    }
    Ok(names)
}

// ---------- what changes in a name, for the preview's chips ----------

const DIFF_MAX: usize = 256; // letters compared one by one between what both names start and end with
const DIFF_RUN: usize = 3; // a shorter run in both is chance: marked with what is round it

/// The byte ranges of `old` that go and of `new` that come, never cutting a letter from its marks. None for a name
/// with right-to-left letters: the width before a letter doesn't say where it is drawn.
pub(crate) fn name_diff(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let rtl = |c: char| {
        matches!(c, '\u{590}'..='\u{8FF}' | '\u{200F}' | '\u{202B}' | '\u{202E}' | '\u{2067}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFE}'
            | '\u{10800}'..='\u{10FFF}' | '\u{1E800}'..='\u{1EFFF}')
    };
    if old.chars().chain(new.chars()).any(rtl) {
        return (Vec::new(), Vec::new());
    }
    let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (ma, mb) = (&a[head..], &b[head..]);
    let tail = ma.iter().rev().zip(mb.iter().rev()).take_while(|(x, y)| x == y).count();
    let (ma, mb) = (&ma[..ma.len() - tail], &mb[..mb.len() - tail]);
    let mut kept = vec![(0, 0, head)]; // (start in old, start in new, letters)
    if ma.len().max(mb.len()) <= DIFF_MAX {
        common_runs(ma, mb, (head, head), &mut kept);
    }
    kept.push((a.len() - tail, b.len() - tail, tail));
    let gaps = |f: fn(&(usize, usize, usize)) -> usize| kept.windows(2).map(|w| f(&w[0]) + w[0].2..f(&w[1])).collect();
    (byte_spans(&a, gaps(|k| k.0)), byte_spans(&b, gaps(|k| k.1)))
}

// The longest run of letters both have, then the same before and after it.
fn common_runs(a: &[char], b: &[char], at: (usize, usize), out: &mut Vec<(usize, usize, usize)>) {
    let (mut n, mut i, mut j) = (0, 0, 0); // its length, and where it ends in each
    let mut row = vec![0; b.len() + 1]; // per letter of b: the run ending there and at a's current letter
    for (x, ca) in a.iter().enumerate() {
        let mut diag = 0;
        for (y, cb) in b.iter().enumerate() {
            let run = if ca == cb { diag + 1 } else { 0 };
            diag = std::mem::replace(&mut row[y + 1], run);
            if run > n {
                (n, i, j) = (run, x + 1, y + 1);
            }
        }
    }
    if n < DIFF_RUN {
        return;
    }
    common_runs(&a[..i - n], &b[..j - n], at, out);
    out.push((at.0 + i - n, at.1 + j - n, n));
    common_runs(&a[i..], &b[j..], (at.0 + i, at.1 + j), out);
}

// Letter ranges as byte ranges, the empty ones dropped, each widened to whole letters: a Mac's Hangul jamo, accents,
// emoji joined or varied by the letter after.
fn byte_spans(s: &[char], gaps: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let joins = |c: char| matches!(c, '\u{300}'..='\u{36F}' | '\u{1160}'..='\u{11FF}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}');
    let glued = |i: usize| i > 0 && i < s.len() && (joins(s[i]) || s[i - 1] == '\u{200D}');
    let byte = |i: usize| s[..i].iter().map(|c| c.len_utf8()).sum::<usize>();
    let mut out: Vec<Range<usize>> = Vec::new();
    for Range { mut start, mut end } in gaps {
        if start >= end {
            continue;
        }
        while glued(start) {
            start -= 1;
        }
        while glued(end) {
            end += 1;
        }
        match out.last_mut() {
            Some(l) if byte(start) <= l.end => l.end = l.end.max(byte(end)),
            _ => out.push(byte(start)..byte(end)),
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Status {
    Same,
    Ok,
    Empty,
    BadChar,
    Reserved,
    TrailingDot, // Windows drops a trailing space or dot, so the file would not get this name
    TooLong,
    Duplicate,
    Exists,
}

impl Status {
    pub(crate) fn blocks(self) -> bool {
        !matches!(self, Status::Same | Status::Ok)
    }
}

/// Why `name` can't be a Windows file name, or None.
pub(crate) fn invalid(name: &str) -> Option<Status> {
    if name.is_empty() {
        return Some(Status::Empty);
    }
    if name.chars().any(|c| (c as u32) < 32 || c == '\u{7F}' || "<>:\"/\\|?*".contains(c)) {
        return Some(Status::BadChar);
    }
    if name.ends_with([' ', '.']) {
        return Some(Status::TrailingDot);
    }
    if name.encode_utf16().count() > 255 {
        return Some(Status::TooLong);
    }
    if reserved_name(name) {
        return Some(Status::Reserved);
    }
    None
}

/// A device name Windows keeps for itself (CON, PRN, AUX, NUL, CONIN$, CONOUT$, COM1-9, LPT1-9), also before a
/// '.' or with spaces before it ("con .txt"). Every place that names a file or folder asks this one.
pub(crate) fn reserved_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    // COM1-9 / LPT1-9, and the superscript ¹ ² ³ forms Windows reserves as well (by string: they're multi-byte)
    let numbered = |p: &str| base.strip_prefix(p).is_some_and(|d| matches!(d, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"));
    ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&base.as_str()) || numbered("COM") || numbered("LPT")
}

// Item in a batch: its folder (index), current name, new name.
pub(crate) type Move = (usize, String, String);

fn key(dir: usize, name: &str) -> (usize, String) {
    (dir, name.to_lowercase())
}

/// Status per item. existing(dir, lowercased name): a file of that name is in the folder now.
/// A target that is another batch item's current name is fine: that one moves away first (see plan).
/// `back`: the targets are the files' own old names (undo), so a trailing dot or a reserved name it once had is
/// allowed back (a file from a share or WSL); every other check stays.
pub(crate) fn check(items: &[Move], existing: &dyn Fn(usize, &str) -> bool, back: bool) -> Vec<Status> {
    let sources: HashSet<(usize, String)> = items.iter().map(|(d, o, _)| key(*d, o)).collect();
    let mut seen: HashMap<(usize, String), usize> = HashMap::new();
    for (d, _, n) in items {
        *seen.entry(key(*d, n)).or_default() += 1;
    }
    items
        .iter()
        .map(|(d, o, n)| {
            if n == o {
                return if seen[&key(*d, n)] > 1 { Status::Duplicate } else { Status::Same };
            }
            if let Some(bad) = invalid(n).filter(|b| !(back && matches!(b, Status::TrailingDot | Status::Reserved))) {
                return bad;
            }
            let k = key(*d, n);
            if seen[&k] > 1 {
                Status::Duplicate
            } else if k != key(*d, o) && !sources.contains(&k) && existing(*d, &k.1) {
                Status::Exists
            } else {
                Status::Ok
            }
        })
        .collect()
}

/// Order of single renames for a checked batch (only items whose name changes). An item whose target is
/// another item's current name goes through a temporary name, so swaps and cycles work:
/// those first move aside, then the direct ones, then the parked ones to their names.
pub(crate) fn plan(items: &[Move], tmp: &dyn Fn(usize) -> String) -> Vec<Move> {
    let sources: HashSet<(usize, String)> = items.iter().map(|(d, o, _)| key(*d, o)).collect();
    let parked = |(d, o, n): &Move| key(*d, n) != key(*d, o) && sources.contains(&key(*d, n));
    let (mut first, mut direct, mut last) = (Vec::new(), Vec::new(), Vec::new());
    for (k, m) in items.iter().enumerate().filter(|(_, (_, o, n))| o != n) {
        if parked(m) {
            first.push((m.0, m.1.clone(), tmp(k)));
            last.push((m.0, tmp(k), m.2.clone()));
        } else {
            direct.push(m.clone());
        }
    }
    first.into_iter().chain(direct).chain(last).collect()
}

/// The temporary names of one batch: `nonce` keeps them apart from any other batch's.
pub(crate) fn tmp_name(nonce: u128) -> impl Fn(usize) -> String {
    move |k| format!("~grids-rename-{nonce}-{k}.tmp")
}

/// Runs `steps` in order through `mv(step, back)`. When one fails, the ones done are moved back, newest first.
/// With a journal (`stop`) that ends at the first move back that fails too, so the disk is always "the first k
/// steps done" (what recover_plan reads); without one every move back is still tried, as nothing tidies later.
/// Err: the step that failed, why, and how many are not put back (0: all were; with `stop` the first that many).
pub(crate) fn run_steps_with(steps: &[Move], stop: bool, mv: &mut dyn FnMut(&Move, bool) -> Result<(), String>) -> Result<(), (String, String, usize)> {
    for (k, m) in steps.iter().enumerate() {
        if let Err(e) = mv(m, false) {
            let left = if stop {
                steps[..k].iter().rposition(|s| mv(s, true).is_err()).map_or(0, |j| j + 1)
            } else {
                steps[..k].iter().rev().filter(|s| mv(s, true).is_err()).count()
            };
            return Err((m.1.clone(), e, left));
        }
    }
    Ok(())
}

// ---------- a batch cut off half-way (drive pulled, power gone): its journal and how to finish it ----------
// Written next to grids.ini before a batch that uses temporary names, removed once it is over.

/// Journal text: a version line with the nonce, the folders, the steps, and an end line (a cut-off write has none).
/// Tabs and line breaks can't be in a Windows name or path, so they separate safely.
pub(crate) fn journal_text(nonce: u128, dirs: &[String], steps: &[Move]) -> String {
    let mut t = format!("grids-rename 1 {nonce}\n");
    for d in dirs {
        t += &format!("D\t{d}\n");
    }
    for (d, from, to) in steps {
        t += &format!("S\t{d}\t{from}\t{to}\n");
    }
    t + "E\n"
}

/// None for anything not whole and of this version: such a file is left alone.
pub(crate) fn parse_journal(t: &str) -> Option<(u128, Vec<String>, Vec<Move>)> {
    let mut lines = t.strip_suffix("E\n")?.lines();
    let nonce = lines.next()?.strip_prefix("grids-rename 1 ")?.parse().ok()?;
    let (mut dirs, mut steps) = (Vec::new(), Vec::new());
    for l in lines {
        match l.split('\t').collect::<Vec<_>>()[..] {
            ["D", d] if steps.is_empty() && !d.is_empty() => dirs.push(d.to_string()),
            ["S", d, from, to] if !from.is_empty() && !to.is_empty() => {
                steps.push((d.parse().ok().filter(|&d: &usize| d < dirs.len())?, from.to_string(), to.to_string()))
            }
            _ => return None,
        }
    }
    Some((nonce, dirs, steps))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Mend {
    Back,    // cut off while moving aside: the temporary names go back to the old ones, nothing else was touched
    Forward, // later: the batch is finished
}

/// What to do about a journal's batch, with the disk as it is now (exists: a name in a folder, any case).
/// The temporary names there tell how far it got: only the first ones = moving aside, only the last ones = the
/// final moves, all = in between. Moving aside is put back; later the rest runs, the direct renames only if it
/// got no further (once the final moves began they are done, and doing one again could move another file).
/// A move runs only if its file is there and its target free; a temporary name whose target is taken is left
/// (`stuck`). None: not steps this module plans (left alone). Mend None: no temporary name is there.
pub(crate) fn recover_plan(steps: &[Move], nonce: u128, exists: &dyn Fn(usize, &str) -> bool) -> Option<(Option<Mend>, Vec<Move>, Vec<Move>)> {
    let pre = format!("~grids-rename-{nonce}-");
    let is_tmp = |n: &str| n.starts_with(&pre) && n.ends_with(".tmp");
    let p = steps.iter().take_while(|(_, _, to)| is_tmp(to)).count();
    if p == 0 || steps.len() < 2 * p {
        return None;
    }
    let (first, rest) = steps.split_at(p);
    let (direct, last) = rest.split_at(rest.len() - p);
    let paired = first.iter().zip(last).all(|(a, b)| a.0 == b.0 && a.2 == b.1 && !is_tmp(&a.1) && !is_tmp(&b.2));
    if !paired || direct.iter().any(|(_, f, t)| is_tmp(f) || is_tmp(t)) {
        return None;
    }
    let has: Vec<bool> = first.iter().map(|(d, _, t)| exists(*d, t)).collect();
    let (mend, todo): (Mend, Vec<Move>) = match (has[0], has[p - 1]) {
        _ if !has.contains(&true) => return Some((None, Vec::new(), Vec::new())),
        (true, false) => (Mend::Back, first.iter().rev().map(|(d, o, t)| (*d, t.clone(), o.clone())).collect()),
        (true, true) => (Mend::Forward, direct.iter().chain(last).cloned().collect()),
        _ => (Mend::Forward, last.to_vec()),
    };
    let mut disk: HashMap<(usize, String), bool> = HashMap::new();
    let (mut moves, mut stuck) = (Vec::new(), Vec::new());
    for m in todo {
        let (d, from, to) = &m;
        let mut here = |n: &str| *disk.entry(key(*d, n)).or_insert_with(|| exists(*d, n));
        if !here(from) {
            continue; // done already
        }
        // a case-only rename (k -> K) finds its own file under the target: run anyway (done already, it changes nothing)
        if key(*d, from) != key(*d, to) && here(to) {
            if is_tmp(from) {
                stuck.push(m);
            }
            continue;
        }
        disk.insert(key(*d, from), false);
        disk.insert(key(*d, to), true);
        moves.push(m);
    }
    Some((Some(mend), moves, stuck))
}

// ---------- presets: one grids.ini line each, rename_preset=name|ext|rule|rule ... ----------

/// Also writes whitespace at either end of a field as %XX (per UTF-8 byte): grids.ini values are trimmed on
/// load, so a numbering separator like " " in the last field would otherwise be lost. Inner spaces stay readable.
fn esc(s: &str) -> String {
    let lead = s.len() - s.trim_start().len();
    let tail = s.trim_end().len().max(lead);
    let mut o = String::new();
    for (i, c) in s.char_indices() {
        if matches!(c, '%' | '|' | ',' | '\n' | '\r') || (c.is_whitespace() && (i < lead || i >= tail)) {
            for b in c.encode_utf8(&mut [0; 4]).bytes() {
                o += &format!("%{b:02X}");
            }
        } else {
            o.push(c);
        }
    }
    o
}

fn unesc(s: &str) -> String {
    let mut o = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match (b[i], s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(v)) => {
                o.push(v);
                i += 3;
            }
            (c, _) => {
                o.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&o).into_owned()
}

pub(crate) fn preset_text(name: &str, ext_too: bool, rules: &[Rule]) -> String {
    let mut o = format!("{}|{}", esc(name), ext_too as u8);
    for r in rules {
        let w = WORDS[KINDS.iter().position(|&k| k == r.kind).unwrap_or(0)];
        // a list is for one batch: the rule is kept, its names are not (thousands of them would bloat grids.ini)
        let f: Vec<String> = r.f.iter().enumerate().map(|(k, x)| if r.kind == Kind::List && k == 0 { String::new() } else { esc(x) }).collect();
        o += &format!("|{w},{},{},{},{},{}", r.on as u8, r.mode, r.x as u8, r.y as u8, f.join(","));
    }
    o
}

/// (name, extension included, rules). Rules of a kind this Grids doesn't know are left out.
pub(crate) fn parse_preset(v: &str) -> Option<(String, bool, Vec<Rule>)> {
    let mut it = v.split('|');
    let name = unesc(it.next()?.trim());
    if name.trim().is_empty() {
        return None;
    }
    let ext = it.next()? == "1";
    let rules = it
        .filter_map(|r| {
            let p: Vec<&str> = r.split(',').collect();
            let w0 = *p.first()?;
            let kind = KINDS[WORDS.iter().position(|w| *w == w0)?];
            let get = |k: usize| p.get(k).copied().unwrap_or("");
            let f = [unesc(get(5)), unesc(get(6)), unesc(get(7)), unesc(get(8))];
            Some(Rule { kind, on: get(1) != "0", mode: num::<u8>(get(2)).min(2), x: get(3) == "1", y: get(4) == "1", f })
        })
        .collect();
    Some((name, ext, rules))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(n: &str) -> Src {
        Src { name: n.into(), is_dir: false, date: [2024, 3, 7, 9, 5, 2], taken: None, song: None, real: None, path: String::new() }
    }
    fn rule(kind: Kind, f: [&str; 4], mode: u8) -> Rule {
        Rule { kind, on: true, f: f.map(String::from), mode, x: false, y: false }
    }
    // no other file in the folders
    fn new_names(rules: &[Rule], ext: bool, items: &[Src]) -> Result<Vec<String>, String> {
        super::new_names(rules, ext, items, &|_, _| false)
    }
    fn run(rules: &[Rule], ext: bool, names: &[&str]) -> Vec<String> {
        new_names(rules, ext, &names.iter().map(|n| src(n)).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn name_diffs() {
        let diff = |a: &str, b: &str| {
            let (x, y) = name_diff(a, b);
            let cut = |s: &str, v: Vec<Range<usize>>| v.into_iter().map(|r| s[r].to_string()).collect::<Vec<_>>();
            (cut(a, x).join("|"), cut(b, y).join("|"))
        };
        let same = |a: &str, b: &str, old: &str, new: &str| assert_eq!(diff(a, b), (old.to_string(), new.to_string()), "{a:?} -> {b:?}");
        same("a.txt", "x_a.txt", "", "x_");
        same("a.txt", "a_01.txt", "", "_01");
        same("IMG_2026_x.jpg", "IMG_x.jpg", "2026_", "");
        same("Photo trip 01 final.jpg", "Image trip 02 final.jpg", "Photo|1", "Image|2");
        same("abc", "xyz", "abc", "xyz");
        same("a.txt", "a.txt", "", "");
        same("", "", "", "");
        // two letters in common by chance don't split it
        same("abxcd", "cdxab", "abxcd", "cdxab");
        // whole letters: Hangul and emoji, Hangul in a Mac's parts, an accent, an emoji of several
        same("사진 1.jpg", "그림 1.jpg", "사진", "그림");
        same("a😀.txt", "a😁.txt", "😀", "😁");
        same("\u{1100}\u{1161}.txt", "\u{1100}\u{1161}\u{11A8}.txt", "", "\u{1100}\u{1161}\u{11A8}");
        same("cafe\u{301}.txt", "cafe.txt", "e\u{301}", "");
        same("👩\u{200D}💻.txt", "👩.txt", "👩\u{200D}💻", "");
        // right-to-left: nothing marked
        same("שלום 1", "שלום 2", "", "");
        // past DIFF_MAX the middle is one piece, whatever is in it
        let long = |c: &str| format!("{c}{}{c}", "m".repeat(300));
        same(&long("x"), &long("y"), &long("x"), &long("y"));
    }

    #[test]
    fn rules() {
        // replace: case-insensitive by default, extension untouched unless included
        let r = rule(Kind::Replace, ["IMG", "Photo", "", ""], 0);
        assert_eq!(run(&[r.clone()], false, &["img_1.img", "IMG2.png"]), ["Photo_1.img", "Photo2.png"]);
        assert_eq!(run(&[Rule { x: true, ..r.clone() }], false, &["img_1.img"]), ["img_1.img"]);
        assert_eq!(run(&[r.clone()], true, &["img.img"]), ["Photo.Photo"]);
        // regex with groups; a bad one is an error, a switched-off one is ignored
        let re = Rule { y: true, ..rule(Kind::Replace, [r"(\d+)-(\d+)", "$2-$1", "", ""], 0) };
        assert_eq!(run(&[re.clone()], false, &["a 12-34.txt"]), ["a 34-12.txt"]);
        let bad = Rule { y: true, ..rule(Kind::Replace, ["(", "", "", ""], 0) };
        assert!(new_names(&[bad.clone()], false, &[src("a")]).is_err());
        assert_eq!(run(&[Rule { on: false, ..bad }], false, &["a"]), ["a"]);
        // a group number followed by a letter or '_' is still that group ("$1_" is not a group named "1_")
        let rx = |find: &str, rep: &str| Rule { y: true, ..rule(Kind::Replace, [find, rep, "", ""], 0) };
        assert_eq!(run(&[rx(r"(\d+)-(\d+)", "$2_$1")], false, &["a 12-34.txt"]), ["a 34_12.txt"]);
        assert_eq!(run(&[rx(r"^(\d+)-(\d+)", "IMG_$1_$2")], false, &["12-34.jpg"]), ["IMG_12_34.jpg"]);
        let num = r"(\d+)";
        assert_eq!(run(&[rx(num, "$1abc")], false, &["a12.txt"]), ["a12abc.txt"]);
        assert_eq!(run(&[rx(num, "$$1")], false, &["a12.txt"]), ["a$1.txt"]);
        assert_eq!(run(&[rx(num, "${1}_")], false, &["a12.txt"]), ["a12_.txt"]);
        assert_eq!(run(&[rx(num, "$1$")], false, &["a12.txt"]), ["a12$.txt"]);
        assert_eq!(run(&[rx(num, "사진_$1번")], false, &["a12.txt"]), ["a사진_12번.txt"]);
        // named groups as before: "$y_x" is the group "y_x" (empty), "${y}_x" is y then "_x"
        assert_eq!(run(&[rx(r"(?P<y>\d{4})", "$y_x")], false, &["a2024b.txt"]), ["ab.txt"]);
        assert_eq!(run(&[rx(r"(?P<y>\d{4})", "${y}_x")], false, &["a2024b.txt"]), ["a2024_xb.txt"]);
        // "$10" is group 10, not group 1 then "0" (empty when there are fewer groups)
        assert_eq!(run(&[rx("(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)", "$10-$1")], false, &["abcdefghij.txt"]), ["j-a.txt"]);
        assert_eq!(run(&[rx("(a)(b)", "$10")], false, &["xaby.txt"]), ["xy.txt"]);
        // the text itself: what the user typed stays untouched where nothing changes
        assert_eq!(group_refs("$2_$1"), "${2}_${1}");
        assert_eq!(group_refs("${a$1}x$1"), "${a$1}x${1}");
        assert_eq!(group_refs("${1 $1_"), "${1 $1_");
        assert_eq!(group_refs("$$$1$"), "$$${1}$");
        assert!(matches!(group_refs("$2-$1"), Cow::Owned(_)));
        assert!(matches!(group_refs("사진 $y ${1}"), Cow::Borrowed(_)));
        // insert / remove
        assert_eq!(run(&[rule(Kind::Insert, ["x", "", "", ""], 0)], false, &["ab.c"]), ["xab.c"]);
        assert_eq!(run(&[rule(Kind::Insert, ["x", "", "", ""], 1)], false, &["ab.c"]), ["abx.c"]);
        assert_eq!(run(&[rule(Kind::Insert, ["x", "1", "", ""], 2)], false, &["가나.c", "a.c"]), ["가x나.c", "ax.c"]);
        assert_eq!(run(&[rule(Kind::Remove, ["2", "1", "", ""], 0)], false, &["abcd.e", "a.e"]), ["ad.e", "a.e"]);
        assert_eq!(run(&[rule(Kind::Remove, ["2", "0", "", ""], 1)], false, &["abcd.e"]), ["ab.e"]);
        assert_eq!(run(&[rule(Kind::Remove, ["1", "1", "", ""], 1)], false, &["abcd.e"]), ["abd.e"]);
        assert_eq!(run(&[rule(Kind::Remove, ["9", "0", "", ""], 1)], false, &["ab.e"]), [".e"]);
        // case, trim, and the order of rules matters
        assert_eq!(run(&[rule(Kind::Case, ["", "", "", ""], 2)], false, &["hello wORLD-again.TXT"]), ["Hello World-Again.TXT"]);
        assert_eq!(run(&[rule(Kind::Case, ["", "", "", ""], 1)], true, &["a.txt"]), ["A.TXT"]);
        assert_eq!(run(&[rule(Kind::Trim, ["", "", "", ""], 0)], false, &["  a   b .txt"]), ["a b.txt"]);
        let two = [rule(Kind::Replace, ["a", "b", "", ""], 0), rule(Kind::Replace, ["b", "c", "", ""], 0)];
        assert_eq!(run(&two, false, &["a.txt"]), ["c.txt"]);
        // date
        assert_eq!(run(&[rule(Kind::Date, ["yyyy-MM-dd", " ", "", ""], 0)], false, &["x.jpg"]), ["2024-03-07 x.jpg"]);
        assert_eq!(format_date("yyMMdd_HHmmss é", [2024, 3, 7, 9, 5, 2]), "240307_090502 é");
        // photos by their date taken: with one, without one (the date modified), and the option off
        let shot = Src { taken: Some([2026, 11, 28, 14, 30, 15]), ..src("IMG_1.jpg") };
        let blank = Src { taken: Some([0; 6]), ..src("IMG_2.jpg") };
        let pat = rule(Kind::Date, ["yyyy-MM-dd HH.mm.ss", "", "", ""], 2);
        let taken = Rule { x: true, ..pat.clone() };
        let items = [shot.clone(), blank, src("a.txt")];
        assert_eq!(new_names(&[taken.clone()], false, &items).unwrap(), ["2026-11-28 14.30.15.jpg", "2024-03-07 09.05.02.jpg", "2024-03-07 09.05.02.txt"]);
        assert_eq!(new_names(&[pat], false, &[shot]).unwrap(), ["2024-03-07 09.05.02.jpg"]);
        // through a preset and back (the x place every rule has); an older line (x = 0) reads as before
        let t = preset_text("p", false, &[taken.clone()]);
        assert_eq!(t, "p|0|date,1,2,1,0,yyyy-MM-dd HH.mm.ss,,,");
        assert_eq!(parse_preset(&t), Some(("p".into(), false, vec![taken])));
        assert_eq!(parse_preset("p|0|date,1,0,0,0,yyyyMMdd,_,,"), Some(("p".into(), false, vec![Rule::new(Kind::Date)])));
        // folders and dotfiles keep their whole name as the stem
        assert_eq!(split_ext("v1.2", true), ("v1.2", ""));
        assert_eq!(split_ext(".gitignore", false), (".gitignore", ""));
        assert_eq!(split_ext("a.tar.gz", false), ("a.tar", ".gz"));
    }

    #[test]
    fn from_a_list() {
        let list = |t: &str| rule(Kind::List, [t, "", "", ""], 0);
        let three = ["a.jpg", "b.jpg", "c.jpg"];
        // in order, any line break; the extension stays unless included; one that ends in the item's own goes once
        assert_eq!(run(&[list("x\r\ny\nz")], false, &three), ["x.jpg", "y.jpg", "z.jpg"]);
        assert_eq!(run(&[list("x\ry | z")], false, &three), ["x.jpg", "y.jpg", "z.jpg"]);
        assert_eq!(run(&[list("b.jpg\nq.PNG\nr.JPG")], false, &three), ["b.jpg", "q.PNG.jpg", "r.jpg"]);
        assert_eq!(run(&[list("x.png")], true, &["a.jpg"]), ["x.png"]);
        // a blank line in the middle keeps that item; too few lines keep the rest; lines left over do nothing
        assert_eq!(run(&[list("x\n\nz\n\n")], false, &three), ["x.jpg", "b.jpg", "z.jpg"]);
        assert_eq!(run(&[list("x")], false, &three), ["x.jpg", "b.jpg", "c.jpg"]);
        assert_eq!(run(&[list("x\ny\nz\nw")], false, &["a.jpg"]), ["x.jpg"]);
        assert_eq!(run(&[list("")], false, &three), three);
        // Excel's quotes, a table copy's ' before = + - @ (only there), full paths, other columns
        assert_eq!(run(&[list("\"x \"\"1\"\"\"\n'=y\n'z")], false, &three), ["x \"1\".jpg", "=y.jpg", "'z.jpg"]);
        assert_eq!(run(&[list(r"C:\Photos\x.jpg")], false, &["a.jpg"]), ["x.jpg"]);
        assert_eq!(run(&[list("x\tnote\ny\tnote")], false, &["a.jpg", "b.jpg"]), ["x.jpg", "y.jpg"]);
        // current name<Tab>new name: by name, not order, any case; names not listed stay
        assert_eq!(run(&[list("C.JPG\tthird\na.jpg\tfirst\nmissing.jpg\tz")], false, &three), ["first.jpg", "b.jpg", "third.jpg"]);
        // Grids' table: by the file name in Full path, renamed in Name; a row with no path is left out
        for head in ["Name\tDate modified\tType\tSize\tFull path", "이름\t수정한 날짜\t유형\t크기\t전체 경로"] {
            let t = format!("{head}\r\nfirst.jpg\t2026-01-01 10:00\tJPG\t10\tD:\\p\\c.jpg\r\n'-x\t\t\t\tD:\\p\\a.jpg\r\nv\t\t\t\t\r\n");
            assert_eq!(run(&[list(&t)], false, &three), ["-x.jpg", "b.jpg", "first.jpg"]);
            assert_eq!(list_count(&t), 3);
        }
        // the table, items with paths: by Full path first; by name only where no other item has it (the same
        // name in two folders of the batch never both get one line's name)
        let at = |n: &str, p: &str| Src { path: p.into(), ..src(n) };
        let mixed = [at("a.jpg", r"D:\p\a.jpg"), at("a.jpg", r"D:\q\a.jpg"), at("b.jpg", r"D:\q\b.jpg")];
        let t = "Name\tDate modified\tType\tSize\tFull path\r\nx\t\t\t\td:\\Q\\A.jpg\r\ny\t\t\t\tE:\\o\\b.jpg\r\nz\t\t\t\tE:\\o\\a.jpg\r\n";
        assert_eq!(new_names(&[list(t)], false, &mixed).unwrap(), ["a.jpg", "x.jpg", "y.jpg"]);
        // through the field: a pair whose new name is empty ("b.jpg<Tab>" from Excel) keeps its tab, so the
        // lines still read as pairs (matched by name, that one kept), not as names in order
        let f = list_field("c.jpg\tz\r\nb.jpg\t\r\na.jpg\tx\r\n");
        assert_eq!(f, "c.jpg\tz | b.jpg\t | a.jpg\tx");
        assert_eq!(run(&[list(&f)], false, &three), ["x.jpg", "b.jpg", "z.jpg"]);
        // a rule earlier in the stack doesn't change which line goes with which item
        let up = rule(Kind::Case, ["", "", "", ""], 1);
        assert_eq!(run(&[up, list("b.jpg\tz")], false, &three), ["A.jpg", "z.jpg", "C.jpg"]);
        // what the field holds, the counts, and what is worth putting in a new rule
        assert_eq!(list_field("a\r\n b \r\n\r\nc\r\n\r\n"), "a | b |  | c");
        assert_eq!(list_lines("a | b |  | c").len(), 4);
        assert_eq!(list_count("a\nb\n\n"), 2);
        assert!(looks_like_list("a\r\nb\r\n") && looks_like_list("Name\tDate modified\r\nx\t\r\ny\t\r\n"));
        for t in ["one name", "https://a.com/x\nhttps://a.com/y", "a?b\nc", ""] {
            assert!(!looks_like_list(t), "{t}");
        }
        // a preset keeps the rule, not its names; an older Grids leaves the rule out (an unknown word)
        let t = preset_text("p", false, &[list("x | y"), rule(Kind::Trim, ["", "", "", ""], 0)]);
        assert_eq!(t, "p|0|list,1,0,0,0,,,,|trim,1,0,0,0,,,,");
        assert_eq!(parse_preset(&t), Some(("p".into(), false, vec![list(""), rule(Kind::Trim, ["", "", "", ""], 0)])));
        assert_eq!(parse_preset(&t.replace("list,", "later,")), Some(("p".into(), false, vec![rule(Kind::Trim, ["", "", "", ""], 0)])));
    }

    #[test]
    fn names_from_a_mac() {
        // one name as a Mac stores it, and as typed
        const APART: &str = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF} \u{1107}\u{1169}\u{1100}\u{1169}\u{1109}\u{1165}.txt";
        const JOINED: &str = "한글 보고서.txt";
        let find = APART.split(' ').next().unwrap();
        let rx = |f: &str| Rule { y: true, ..rule(Kind::Replace, [f, "x", "", ""], 0) };
        let list = |t: &str| rule(Kind::List, [t, "", "", ""], 0);
        for (r, want) in [
            (rule(Kind::Replace, ["한글", "x", "", ""], 0), "x 보고서.txt"),
            (rule(Kind::Replace, [find, "x", "", ""], 0), "x 보고서.txt"),
            (rx("^한."), "x 보고서.txt"),
            (rx(find), "x 보고서.txt"),
            (rule(Kind::Remove, ["1", "0", "", ""], 0), "글 보고서.txt"),
            (rule(Kind::Insert, ["_", "1", "", ""], 2), "한_글 보고서.txt"),
            (list("한글 보고서.txt\tx"), "x.txt"),
            (list("이름\t수정한 날짜\t유형\t크기\t전체 경로\nx\t\t\t\tD:\\한글 보고서.txt"), "x.txt"),
            (list(JOINED), JOINED), // the list's own name, though it reads the same
        ] {
            for name in [APART, JOINED] {
                assert_eq!(run(&[r.clone()], false, &[name]), [want], "{name:?} {r:?}");
            }
        }
        // left alone by the rules: as it is stored, so it isn't renamed
        for r in [rule(Kind::Replace, ["없음", "x", "", ""], 0), rule(Kind::Trim, [""; 4], 0), list("other\tx\nb.txt\ty")] {
            for ext in [false, true] {
                let new = run(&[r.clone()], ext, &[APART, "b.txt"]).swap_remove(0);
                assert_eq!(new, APART, "{r:?}");
                assert_eq!(check(&[(0, APART.into(), new)], &|_, _| true, false), [Status::Same]);
            }
        }
        // one name stored both ways in a batch: each only by its own line
        let both = format!("{JOINED}\tx\n{APART}\ty");
        assert_eq!(run(&[list(&both)], false, &[APART, JOINED]), ["y.txt", "x.txt"]);
        assert_eq!(run(&[list(&format!("{JOINED}\tx"))], false, &[APART, JOINED]), [APART, "x.txt"]);
        // an accent stored apart starts no new word, nor does one no single letter has (x\u{301})
        let title = rule(Kind::Case, [""; 4], 2);
        assert_eq!(run(&[title], false, &["e\u{301}te\u{301}s x\u{301}y.txt"]), ["\u{C9}t\u{E9}s X\u{301}y.txt"]);
    }

    #[test]
    fn subtitles_to_videos() {
        // what is read from a name
        for (n, want) in [
            ("Drama.S01E03.1080p.WEB-DL.DDP5.1.H.264", Some((Some(1), 3))),
            ("show s02e10v2", Some((Some(2), 10))),
            ("Show 1x03 1920x1080", Some((Some(1), 3))),
            ("Movie 1920x1080", None),
            ("Movie.5.1x264", None),
            ("드라마 3화", Some((None, 3))),
            ("드라마 시즌2 제12회 240105", Some((None, 12))),
            ("드라마.2024.3화", Some((None, 3))),
            ("드라마 12.5화", None),
            ("드라마 1-2화", None),
            ("Show EP03 [720p]", Some((None, 3))),
            ("Show_E1080", Some((None, 1080))),
            ("Some03 LINE03", None),
            ("[Grp] Show - 03 (1080p) [1E03A2B4]", Some((None, 3))),
            ("Show 2 - 03v2", Some((None, 3))),
            ("Show.03.2160p.AAC2.0.H.265", Some((None, 3))),
            ("Show.03.5.1.x264", Some((None, 3))),
            ("Show 03 10 bit 60fps", Some((None, 3))),
            ("Show 12.5", None),
            ("Show.2024.01.05", None),
            ("Show 24.01.05", None),
            ("Show.2024.03", Some((None, 3))),
            ("시즌2", None),
            ("", None),
        ] {
            assert_eq!(episode(n), want, "{n}");
        }
        assert_eq!(sub_marks("a.b.ko.Forced"), ("a.b", ".ko.Forced"));
        assert_eq!(sub_marks(".ko"), (".ko", ""));

        let subs = [Rule::new(Kind::Subs)];
        let same = |names: &[&str], want: &[&str]| assert_eq!(run(&subs, false, names), want);
        // one missing in the middle moves nothing; the subtitle's own extension and marks stay
        same(
            &["D.S01E01.1080p.mkv", "D.S01E02.1080p.mkv", "D.S01E03.1080p.mkv", "드라마 1화.smi", "드라마 3화.ko.SRT", "드라마 3화.en.srt", "a.txt"],
            &["D.S01E01.1080p.mkv", "D.S01E02.1080p.mkv", "D.S01E03.1080p.mkv", "D.S01E01.1080p.smi", "D.S01E03.1080p.ko.SRT", "D.S01E03.1080p.en.srt", "a.txt"],
        );
        same(&["[G] Show - 03 (1080p) [1E05A2B4].mkv", "Show 03.ass"], &["[G] Show - 03 (1080p) [1E05A2B4].mkv", "[G] Show - 03 (1080p) [1E05A2B4].ass"]);
        // seasons: the same one, or a lone video of that episode when only one side says it
        same(&["A.S01E03.mkv", "A.S02E03.mkv", "x 2x03.srt", "y 3화.smi"], &["A.S01E03.mkv", "A.S02E03.mkv", "A.S02E03.srt", "y 3화.smi"]);
        same(&["A.S01E03.mkv", "x S02E03.srt"], &["A.S01E03.mkv", "x S02E03.srt"]);
        same(&["A 03.mkv", "x S02E03.srt"], &["A 03.mkv", "A 03.srt"]);
        // two videos it could be, or two subtitles for one name: all as they are
        same(&["A.E03.1080p.mkv", "A.E03.720p.mkv", "3화.smi"], &["A.E03.1080p.mkv", "A.E03.720p.mkv", "3화.smi"]);
        same(&["A.E03.mkv", "b 3화.smi", "c 3화.smi"], &["A.E03.mkv", "b 3화.smi", "c 3화.smi"]);
        // the name is another item's now (any case): kept, and nothing blocks the batch
        let names = ["A.E03.mkv", "a.e03.smi", "b 3화.smi", "A.E04.mkv", "b 4화.smi", "A.E04.YTS.srt"];
        let new = run(&subs, false, &names);
        assert_eq!(new[2..], ["b 3화.smi", "A.E04.mkv", "A.E04.smi", "A.E04.YTS.srt"]);
        let moves: Vec<Move> = names.iter().zip(&new).map(|(o, n)| (0, o.to_string(), n.clone())).collect();
        assert!(!check(&moves, &|_, n| names.iter().any(|x| x.to_lowercase() == n), false).iter().any(|s| s.blocks()));
        // a film and its subtitle; not with two of either
        same(&["Film.2024.mkv", "영화.smi", "영화.srt"], &["Film.2024.mkv", "Film.2024.smi", "Film.2024.srt"]);
        same(&["Film.mkv", "Other.mkv", "영화.smi"], &["Film.mkv", "Other.mkv", "영화.smi"]);
        same(&["Film.mkv", "가.smi", "나.smi"], &["Film.mkv", "가.smi", "나.smi"]);
        // folders apart (their case aside); a folder is neither a video nor a subtitle
        let at = |p: &str| Src { path: p.into(), ..src(p.rsplit('\\').next().unwrap()) };
        let items = [at(r"D:\a\V.E01.mkv"), at(r"D:\b\1화.smi"), at(r"d:\A\1화.smi"), Src { is_dir: true, ..at(r"D:\b\W.E01.mkv") }];
        assert_eq!(new_names(&subs, false, &items).unwrap(), ["V.E01.mkv", "1화.smi", "V.E01.smi", "W.E01.mkv"]);
        assert_eq!(sub_counts(&items), [1, 2, 1]);
        // with other rules, before or after it, extension included or not: the subtitle follows its video's new name
        let cut = rule(Kind::Replace, [".1080p", "", "", ""], 0);
        let count = rule(Kind::Number, ["1", "1", "", "_"], 0);
        let files = ["V.E01.1080p.mkv", "V.E02.1080p.mkv", "1화.smi", "V.E02.1080p.ko.smi"];
        for rules in [[cut.clone(), count.clone(), subs[0].clone()], [subs[0].clone(), cut, count]] {
            for ext in [false, true] {
                assert_eq!(run(&rules, ext, &files), ["1_V.E01.mkv", "2_V.E02.mkv", "1_V.E01.smi", "2_V.E02.ko.smi"], "{ext}");
            }
        }
        assert_eq!(run(&[Rule { on: false, ..subs[0].clone() }], false, &files), files);
        // through a preset and back
        let t = preset_text("p", false, &subs);
        assert_eq!(t, "p|0|subs,1,0,0,0,,,,");
        assert_eq!(parse_preset(&t), Some(("p".into(), false, subs.to_vec())));
    }

    #[test]
    fn numbering() {
        let n = |f: [&str; 4], mode| rule(Kind::Number, f, mode);
        let names: Vec<&str> = (0..12).map(|_| "f.jpg").collect();
        // digits left empty: as wide as the largest number
        let out = run(&[n(["1", "1", "", "_"], 0)], false, &names);
        assert_eq!((out[0].as_str(), out[11].as_str()), ("01_f.jpg", "12_f.jpg"));
        assert_eq!(run(&[n(["10", "5", "3", " - "], 1)], false, &["a.x", "b.x"]), ["a - 010.x", "b - 015.x"]);
        assert_eq!(run(&[n(["7", "", "0", ""], 2)], false, &["a.x", "b.x"]), ["7.x", "8.x"]);
        assert_eq!(run(&[n(["1", "-1", "2", ""], 2)], false, &["a", "b", "c"]), ["01", "00", "-01"]);
    }

    #[test]
    fn padding() {
        let pad = |digits: &str, mode| rule(Kind::Pad, [digits, "", "", ""], mode);
        let auto = |names: &[&str], want: &[&str]| assert_eq!(run(&[pad("", 0)], false, names), want);
        // up to the longest number; one missing in between moves nothing; zeros there already count and stay
        auto(&["1화.mp4", "2화.mp4", "10화.mp4"], &["01화.mp4", "02화.mp4", "10화.mp4"]);
        auto(&["1.txt", "3.txt", "007.txt"], &["001.txt", "003.txt", "007.txt"]);
        auto(&["a.txt", "b 5.txt"], &["a.txt", "b 5.txt"]);
        // grouped by the text before (any case, its numbers alike): what follows and other places don't count
        auto(&["강의 1 소개.mp4", "강의 12 변수.mp4"], &["강의 01 소개.mp4", "강의 12 변수.mp4"]);
        auto(&["Show S1E2.mkv", "show s1e10.mkv", "Show S10E3.mkv"], &["Show S01E02.mkv", "show s01e10.mkv", "Show S10E03.mkv"]);
        auto(&["1화 1080p.mp4", "10화 1080p.mp4"], &["01화 1080p.mp4", "10화 1080p.mp4"]);
        // another text before each number: only first / last put them together
        let mixed = ["소개 1.mp4", "변수 10 v2.mp4"];
        auto(&mixed, &mixed);
        assert_eq!(run(&[pad("", 1)], false, &mixed), ["소개 01.mp4", "변수 10 v2.mp4"]);
        assert_eq!(run(&[pad("", 2)], false, &["소개 1.mp4", "2 변수 10.mp4"]), ["소개 01.mp4", "2 변수 10.mp4"]);
        // digits given: every number, the first, the last; never fewer, at most 20; 0 or no number changes nothing
        for (mode, want) in [(0, "s001e002 1080.a1"), (1, "s001e2 1080.a1"), (2, "s1e2 1080.a1")] {
            assert_eq!(run(&[pad("3", mode)], false, &["s1e2 1080.a1"]), [want], "{mode}");
        }
        assert_eq!(run(&[pad("3", 2)], false, &["1 2.a", "없음.a"]), ["1 002.a", "없음.a"]);
        assert_eq!(run(&[pad("99", 0)], false, &["7"]), [format!("{:020}", 7)]);
        for w in ["0", "ab", "-3"] {
            assert_eq!(run(&[pad(w, 0)], false, &["1", "10"]), ["1", "10"], "{w}");
        }
        // longer than any integer
        let long = "9".repeat(45);
        assert_eq!(run(&[pad("", 0)], false, &["1", &long]), [format!("{}1", "0".repeat(44)), long.clone()]);
        // the extension stays, included or not; a folder has none
        for ext in [false, true] {
            assert_eq!(run(&[pad("3", 0)], ext, &["1.5.mp3"]), ["001.005.mp3"], "{ext}");
            let dir = Src { is_dir: true, ..src("v1.2") };
            assert_eq!(new_names(&[pad("2", 0)], ext, &[dir]).unwrap(), ["v01.02"], "{ext}");
        }
        // each folder by itself (its case aside)
        let at = |p: &str| Src { path: p.into(), ..src(p.rsplit('\\').next().unwrap()) };
        for mode in 0..3 {
            let items = [at(r"D:\a\1.x"), at(r"d:\A\10.x"), at(r"D:\b\1.x"), at(r"D:\b\100.x")];
            assert_eq!(new_names(&[pad("", mode)], false, &items).unwrap(), ["01.x", "10.x", "001.x", "100.x"]);
        }
        // the names as the rules before left them; a switched-off rule does nothing
        let cut = rule(Kind::Replace, ["100% ", "", "", ""], 0);
        assert_eq!(run(&[cut, pad("", 0)], false, &["100% 1.a", "12.a"]), ["01.a", "12.a"]);
        assert_eq!(run(&[Rule { on: false, ..pad("3", 0) }], false, &["1.a"]), ["1.a"]);
        // 1 next to 01: the same name, which the check marks
        let names = ["1화", "01화"];
        let moves: Vec<Move> = names.iter().zip(run(&[pad("", 0)], false, &names)).map(|(o, n)| (0, o.to_string(), n)).collect();
        assert_eq!(check(&moves, &|_, n| names.contains(&n), false), [Status::Duplicate, Status::Duplicate]);
        // through a preset and back
        let t = preset_text("p", false, &[pad("3", 2)]);
        assert_eq!(t, "p|0|pad,1,2,0,0,3,,,");
        assert_eq!(parse_preset(&t), Some(("p".into(), false, vec![pad("3", 2)])));
    }

    #[test]
    fn numbering_clashes() {
        let uni = |mode| rule(Kind::Unique, [""; 4], mode);
        let shot = rule(Kind::Date, ["yyyy-MM-dd", "", "", ""], 2); // every file of src(): 2024-03-07
        let to = |f: &str, t: &str| rule(Kind::Replace, [f, t, "", ""], 0);
        let list = |t: &str| rule(Kind::List, [t, "", "", ""], 0);
        // the new names with these files in the folder besides the batch, and what check says of them
        let on_disk = |rules: &[Rule], ext: bool, names: &[&str], others: &[&str]| {
            let items: Vec<Src> = names.iter().map(|n| src(n)).collect();
            let there: HashSet<String> = names.iter().chain(others).map(|n| n.to_lowercase()).collect();
            let new = super::new_names(rules, ext, &items, &|_, n| there.contains(n)).unwrap();
            let moves: Vec<Move> = names.iter().zip(&new).map(|(o, n)| (0, o.to_string(), n.clone())).collect();
            (new, check(&moves, &|_, n| there.contains(n), false))
        };
        let ok = |rules: &[Rule], ext: bool, names: &[&str], others: &[&str], want: &[&str]| {
            let (new, st) = on_disk(rules, ext, names, others);
            assert_eq!(new, want);
            assert!(!st.iter().any(|s| s.blocks()), "{new:?} {st:?}");
        };
        // a burst: the first keeps the plain name; the three styles; the rule's place in the stack doesn't matter
        let burst = ["a.jpg", "b.jpg", "c.jpg"];
        ok(&[shot.clone(), uni(0)], false, &burst, &[], &["2024-03-07.jpg", "2024-03-07 (2).jpg", "2024-03-07 (3).jpg"]);
        ok(&[uni(1), shot.clone()], false, &burst, &[], &["2024-03-07.jpg", "2024-03-07_2.jpg", "2024-03-07_3.jpg"]);
        ok(&[uni(2), shot.clone()], true, &burst[..2], &[], &["2024-03-07", "2024-03-07-2"]);
        // without the rule, or with it off: marked as before
        for rules in [vec![shot.clone()], vec![shot.clone(), Rule { on: false, ..uni(0) }]] {
            assert_eq!(on_disk(&rules, false, &burst, &[]).1, [Status::Duplicate; 3]);
        }
        // names in the folder already, a (2) among them, any case
        ok(&[list("X"), uni(0)], false, &["a.jpg"], &["x.JPG", "x (2).jpg"], &["X (3).jpg"]);
        ok(&[list("x | X | y"), uni(0)], false, &burst, &[], &["x.jpg", "X (2).jpg", "y.jpg"]);
        // a name another item gets without a number is never given as one
        ok(&[list("x | x | x (2)"), uni(0)], false, &burst, &[], &["x.jpg", "x (3).jpg", "x (2).jpg"]);
        // an item that keeps its name has it first; one that moves away leaves its name free
        ok(&[list("c | b"), uni(0)], false, &burst, &[], &["c (2).jpg", "b.jpg", "c.jpg"]);
        ok(&[list("b | c"), uni(0)], false, &burst[..2], &[], &["b.jpg", "c.jpg"]);
        ok(&[list("x | x | z"), uni(0)], false, &["a.jpg", "b.jpg", "x (2).jpg"], &[], &["x.jpg", "x (2).jpg", "z.jpg"]);
        // the same rules again change nothing, in whatever order the pane shows them
        for names in [["2024-03-07.jpg", "2024-03-07 (2).jpg", "2024-03-07 (3).jpg"], ["2024-03-07 (3).jpg", "2024-03-07 (2).jpg", "2024-03-07.jpg"]] {
            ok(&[shot.clone(), uni(0)], false, &names, &[], &names);
        }
        // RAW + JPG share a number (the case of their stems aside), which has to be free for both
        let pairs = ["1.CR2", "1.jpg", "IMG_2.CR2", "img_2.jpg"];
        ok(&[shot.clone(), uni(0)], false, &pairs, &["2024-03-07 (2).jpg"], &["2024-03-07.CR2", "2024-03-07.jpg", "2024-03-07 (3).CR2", "2024-03-07 (3).jpg"]);
        // known limit: a shot with only a RAW and one with only a JPG can get one number, and look like a pair
        let lone = ["1.CR2", "1.jpg", "2.CR2", "3.jpg", "4.CR2", "4.jpg"];
        let want = [".CR2", ".jpg", " (2).CR2", " (2).jpg", " (3).CR2", " (3).jpg"].map(|t| format!("2024-03-07{t}"));
        ok(&[shot, uni(0)], false, &lone, &[], &want.each_ref().map(|s| s.as_str()));
        // extension included: before the new one; two of one stem that become one name are told apart
        ok(&[to("jpeg", "jpg"), uni(0)], true, &["a.jpg", "a.jpeg"], &[], &["a.jpg", "a (2).jpg"]);
        ok(&[to("jpeg", "png"), to("jpg", "png"), uni(0)], true, &["a.jpg", "a.jpeg"], &[], &["a.png", "a (2).png"]);
        // each folder by itself; a folder's number goes at the end
        let at = |p: &str| Src { path: p.into(), ..src(p.rsplit('\\').next().unwrap()) };
        let items = [at(r"D:\a\1.x"), at(r"D:\b\1.x"), at(r"d:\A\2.x")];
        assert_eq!(new_names(&[list("n | n | n"), uni(0)], false, &items).unwrap(), ["n.x", "n.x", "n (2).x"]);
        let dirs = ["p", "q"].map(|n| Src { is_dir: true, ..src(n) });
        assert_eq!(new_names(&[list("v1.2 | v1.2"), uni(0)], false, &dirs).unwrap(), ["v1.2", "v1.2 (2)"]);
        // a subtitle goes with its video's number
        let media = ["A.E01.mkv", "B.E02.mkv", "b 2화.ko.smi"];
        ok(&[Rule::new(Kind::Subs), list("V | V"), uni(0)], false, &media, &[], &["V.mkv", "V (2).mkv", "V (2).ko.smi"]);
        // names that can't be used, or with nothing left before the extension, get no number: still a problem
        let cut = rule(Kind::Remove, ["9", "0", "", ""], 0);
        assert_eq!(on_disk(&[list("a? | a?"), uni(0)], false, &burst[..2], &[]).1, [Status::BadChar; 2]);
        assert_eq!(on_disk(&[cut.clone(), uni(0)], true, &burst[..2], &[]).1, [Status::Empty; 2]);
        assert_eq!(on_disk(&[cut, uni(0)], false, &burst[..2], &[]).1, [Status::Duplicate; 2]);
        // through a preset and back
        for mode in 0..3 {
            let t = preset_text("p", false, &[uni(mode)]);
            assert_eq!(t, format!("p|0|unique,1,{mode},0,0,,,,"));
            assert_eq!(parse_preset(&t), Some(("p".into(), false, vec![uni(mode)])));
        }
    }

    #[test]
    fn names_from_songs() {
        let song = |n: &str, track: u32, artist: &str, title: &str| Src { song: Some(Song { track, artist: artist.into(), title: title.into() }), ..src(n) };
        let by = |mode| rule(Kind::Song, [""; 4], mode);
        let one = |mode, ext, it: &Src| new_names(&[by(mode)], ext, std::slice::from_ref(it)).unwrap().swap_remove(0);
        // the three formats; the extension stays, once, included or not
        let a = song("Track01.MP3", 1, "가수", "제목");
        for (mode, want) in [(0, "01 제목.MP3"), (1, "가수 - 제목.MP3"), (2, "01 가수 - 제목.MP3")] {
            for ext in [false, true] {
                assert_eq!(one(mode, ext, &a), want, "{mode} {ext}");
            }
        }
        assert_eq!(Rule::new(Kind::Song), by(2));
        // two digits at least
        for (no, want) in [(9, "09 T.mp3"), (10, "10 T.mp3"), (100, "100 T.mp3"), (1234, "1234 T.mp3")] {
            assert_eq!(one(0, false, &song("a.mp3", no, "", "T")), want);
        }
        // a part the format needs is missing (blank counts as missing, and number 0): the name stays
        let kept = |mode, it: Src| assert_eq!(one(mode, false, &it), it.name, "{mode} {it:?}");
        for mode in 0..3 {
            kept(mode, song("a.mp3", 1, "A", " "));
            kept(mode, src("a.mp3"));
        }
        for mode in [0, 2] {
            kept(mode, song("a.mp3", 0, "A", "T"));
        }
        for mode in [1, 2] {
            kept(mode, song("a.mp3", 1, "", "T"));
        }
        assert_eq!(one(1, false, &song("a.mp3", 0, "A", "T")), "A - T.mp3");
        // what a name can't have, spaces at the ends and doubled: a name Windows takes
        let odd = song("a.mp3", 3, " AC/DC ", "What?  \"Is\":\t<it>|*\\ ");
        assert_eq!(one(2, false, &odd), "03 AC_DC - What_ _Is____it____.mp3");
        assert_eq!(invalid(&one(2, false, &odd)), None);
        // rules after it go on from the new name; a file without info goes through the others alone
        let items = [a, src("b.mp3")];
        assert_eq!(new_names(&[by(0), rule(Kind::Insert, ["x", "", "", ""], 1)], false, &items).unwrap(), ["01 제목x.MP3", "bx.mp3"]);
        assert_eq!(new_names(&[Rule { on: false, ..by(0) }], false, &items).unwrap(), ["Track01.MP3", "b.mp3"]);
        // music only, by extension; how many lack the info depends on the format
        let items = [song("a.flac", 0, "A", "T"), src("b.MP3"), src("c.txt"), Src { is_dir: true, ..src("d.mp3") }];
        assert_eq!([song_counts(1, &items), song_counts(2, &items)], [[2, 1], [2, 2]]);
        // through a preset and back
        for mode in 0..3 {
            let t = preset_text("p", false, &[by(mode)]);
            assert_eq!(t, format!("p|0|song,1,{mode},0,0,,,,"));
            assert_eq!(parse_preset(&t), Some(("p".into(), false, vec![by(mode)])));
        }
    }

    #[test]
    fn garbled_names() {
        let pct = |b: &[u8]| b.iter().map(|x| format!("%{x:02X}")).collect::<String>();
        let latin1 = |b: &[u8]| b.iter().map(|&x| x as char).collect::<String>();
        let west = |b: &[u8]| ansi_strict(b, 1252).unwrap();
        let is = |s: &str, want: &str| assert_eq!(fix_garbled(s, 949).as_deref(), Some(want), "{s:?}");
        const OLD: &[u8] = b"\xBA\xB8\xB0\xED\xBC\xAD"; // 보고서 in code page 949
        assert_eq!(ansi_strict(OLD, 949).as_deref(), Some("보고서"));
        // %XX: UTF-8, lower case, among plain letters, encoded twice and three times
        is("%EB%B3%B4%EA%B3%A0%EC%84%9C", "보고서");
        is("%eb%b3%b4 v2", "보 v2");
        is("My%20File%20(1)", "My File (1)");
        let twice = pct("보고".as_bytes()).replace('%', "%25");
        is(&twice, "보고");
        is(&twice.replace('%', "%25"), "보고");
        is("%EB%B3%B4 100%25ab", "보 100%ab");
        // the old code page: Hangul on a Western system too, another double-byte one when it is the system's
        for cp in [949, 1252] {
            assert_eq!(fix_garbled(&pct(OLD), cp).as_deref(), Some("보고서"), "{cp}");
        }
        assert_eq!(fix_garbled("%83e%83X%83g", 932).as_deref(), Some("テスト"));
        // '+' is a space only as a web form writes it; %2B stays a plus
        is("2024%EB%85%84+%EA%B3%84%ED%9A%8D", "2024년 계획");
        is("%EB%B3%B4%2B+%EA%B3%A0", "보+ 고");
        is("C++%EC%9E%85%EB%AC%B8", "C++입문");
        is("%EB%B3%B4+", "보+");
        is("%EB%B3%B4+.pdf", "보+.pdf");
        is("a+b%20%EB%B3%B4", "a+b 보");
        is("a + %EB%B3%B4", "a + 보");
        is("a+b%20c", "a+b c");
        // what a name can't have; a Mac's letters in parts
        is("%EB%B3%B4%2F%EA%B3%A0%3A1", "보_고_1");
        is(&pct("\u{1107}\u{1169}".as_bytes()), "보");
        // read as Western letters, by 1252 and by Latin-1
        for read in [&west as &dyn Fn(&[u8]) -> String, &latin1] {
            is(&read(OLD), "보고서");
            is(&read("보고서 1".as_bytes()), "보고서 1");
            is(&read("é".as_bytes()), "é");
        }
        // names that are fine, not sure or cut stay
        for s in ["100%", "100%.txt", "50% off", "50%50", "100%ab", "%", "%20", "%0A", "Müller", "España", "Façade", "Ålesund", "한글 이름", "보고서%", "a+b", "report", "", "%25EB%25B3", "%C0abc", "%FCber", &latin1(&OLD[..2]), &latin1(&OLD[..5])] {
            for cp in [949, 1252] {
                assert_eq!(fix_garbled(s, cp), None, "{s:?} {cp}");
            }
        }
        for s in ["%EB%B3", "%EB%B3%B4%EA%B3", "%EB%B3.pdf"] {
            for cp in [949, 1252, 932] {
                assert_eq!(fix_garbled(s, cp), None, "{s:?} {cp}");
            }
        }
        // as a rule: the extension only when included, with other rules, through a preset and back
        let it = Rule::new(Kind::Garbled);
        let (a, b) = ("%EB%B3%B4%EA%B3%A0.pdf", format!("{}.hwp", west(OLD)));
        assert_eq!(run(&[it.clone()], false, &[a, &b, "a.txt", "a.%EB%B3%B4"]), ["보고.pdf", "보고서.hwp", "a.txt", "a.%EB%B3%B4"]);
        assert_eq!(run(&[it.clone()], true, &["a.%EB%B3%B4"]), ["a.보"]);
        assert_eq!(run(&[it.clone(), rule(Kind::Insert, ["_1", "", "", ""], 1)], false, &[a]), ["보고_1.pdf"]);
        let t = preset_text("p", false, &[it.clone()]);
        assert_eq!(t, "p|0|garbled,1,0,0,0,,,,");
        assert_eq!(parse_preset(&t), Some(("p".into(), false, vec![it])));
    }

    #[test]
    fn real_types() {
        let ftyp = |brands: &[&[u8; 4]]| {
            let mut v = (12 + 4 * brands.len() as u32).to_be_bytes().to_vec();
            v.extend(b"ftyp");
            v.extend(brands[0]);
            v.extend([0; 4]);
            brands[1..].iter().for_each(|b| v.extend(*b));
            v
        };
        let sure: [(Vec<u8>, &str); 16] = [
            (b"\xFF\xD8\xFF\xE0".to_vec(), "jpg"),
            (b"\x89PNG\r\n\x1A\n".to_vec(), "png"),
            (b"GIF87a".to_vec(), "gif"),
            (b"GIF89a".to_vec(), "gif"),
            (b"RIFF\x10\0\0\0WEBP".to_vec(), "webp"),
            (b"%PDF-1.7".to_vec(), "pdf"),
            (b"7z\xBC\xAF\x27\x1C".to_vec(), "7z"),
            (b"Rar!\x1A\x07\x01\0".to_vec(), "rar"),
            (b"PK\x03\x04".to_vec(), "zip"),
            (ftyp(&[b"heic", b"mif1"]), "heic"),
            (ftyp(&[b"heix"]), "heic"),
            (ftyp(&[b"mif1", b"miaf", b"heic"]), "heic"),
            (ftyp(&[b"mif1", b"miaf", b"avif"]), "avif"),
            (ftyp(&[b"avif", b"mif1"]), "avif"),
            (ftyp(&[b"isom"]), "mp4"),
            (ftyp(&[b"qt  "]), "mov"),
        ];
        for (head, want) in &sure {
            assert_eq!(real_kind(head), Some(*want), "{head:?}");
            // cut short anywhere: no panic, and never another type
            for n in 0..head.len() {
                assert!(real_kind(&head[..n]).is_none_or(|k| k == *want), "{head:?} cut at {n}");
            }
        }
        // a brand past the ftyp box's end is not one of its brands
        let mut past = ftyp(&[b"mif1", b"miaf"]);
        past.extend(b"heic");
        let unsure: [&[u8]; 14] = [
            b"", b"text", b"II*\0", b"MM\0*", b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1", b"MZ\x90\0", b"ID3\x04\0\0\0\0\0\0\0\0\0", b"RIFF\x10\0\0\0WAVE", b"BM\0\0",
            b"PK\x05\x06", &past, &ftyp(&[b"mif1"]), &ftyp(&[b"mif1", b"avif", b"heic"]), &ftyp(&[b"crx "]),
        ];
        for head in unsure {
            assert_eq!(real_kind(head), None, "{head:?}");
        }
        let zip = |names: &[&str]| {
            let files: Vec<(&[u8], &[u8], bool, u16)> = names.iter().map(|n| (n.as_bytes(), &b"x"[..], false, 0x800)).collect();
            zip_kind(&crate::docparse::zip_entries(&mut std::io::Cursor::new(crate::tests::zip_bytes(&files))).unwrap())
        };
        let ct = "[Content_Types].xml";
        assert_eq!([zip(&[ct, "word/document.xml"]), zip(&[ct, "xl/workbook.xml"]), zip(&[ct, "ppt/presentation.xml"])], [Some("docx"), Some("xlsx"), Some("pptx")]);
        assert_eq!([zip(&["a.txt"]), zip(&["word/document.xml"])], [Some("zip"); 2]);
        let others: [&[&str]; 6] = [&[], &[ct], &[ct, "word/document.xml", "word/vbaProject.bin"], &["mimetype", "content.xml"], &["META-INF/MANIFEST.MF", "A.class"], &["AndroidManifest.xml", "classes.dex"]];
        for other in others {
            assert_eq!(zip(other), None, "{other:?}");
        }
    }

    #[test]
    fn real_extensions() {
        for (name, real, want) in [
            ("a.jpg", "webp", Some("a.webp")),
            ("a.b.PNG", "jpg", Some("a.b.jpg")),
            ("a.jfif", "jpg", Some("a.jpg")),
            ("a.pdf", "docx", Some("a.docx")),
            ("scan", "pdf", Some("scan.pdf")),
            // right already, in any spelling or case
            ("a.JPG", "jpg", None),
            ("a.jpeg", "jpg", None),
        ] {
            assert_eq!(fix_ext(name, real).as_deref(), want, "{name}");
        }
        for name in ["a.apk", "a.jar", "a.epub", "a.docm", "a.cbz", "a.nef", "a.tmp", "a.crdownload", "a.heif", "a.m4v", "v1.2", "photo.", ".gitignore", ".jpg", "", "scan ", "NUL"] {
            assert_eq!(fix_ext(name, "zip"), None, "{name:?}");
        }
        let of = |n: &str, real: &'static str| Src { real: Some(real), ..src(n) };
        let it = Rule::new(Kind::RealExt);
        let items = [of("a.jpg", "webp"), of("a.webp", "webp"), of("b.PNG", "png"), src("c.jpg"), of("scan", "pdf")];
        // "Include extension" on or off, first or last in the stack; a clash is left for check, or numbered
        for ext in [false, true] {
            assert_eq!(new_names(&[it.clone()], ext, &items).unwrap(), ["a.webp", "a.webp", "b.PNG", "c.jpg", "scan.pdf"]);
        }
        let rules = [rule(Kind::Unique, [""; 4], 0), it.clone(), rule(Kind::Insert, ["x", "", "", ""], 1)];
        assert_eq!(new_names(&rules[..2], false, &items).unwrap(), ["a (2).webp", "a.webp", "b.PNG", "c.jpg", "scan.pdf"]);
        assert_eq!(new_names(&rules[1..], false, &items).unwrap(), ["ax.webp", "ax.webp", "bx.PNG", "cx.jpg", "scanx.pdf"]);
        assert_eq!(new_names(&[Rule { on: false, ..it.clone() }], false, &items).unwrap()[0], "a.jpg");
        // the hint: only a file without an extension counts as not recognized, never a folder
        assert_eq!(real_counts(&items), [1, 1, 0]);
        assert_eq!(real_counts(&[src("README"), src("a.tif"), src("a.bmp"), Src { is_dir: true, ..src("dir") }]), [0, 0, 1]);
        let t = preset_text("p", false, &[it.clone()]);
        assert_eq!(t, "p|0|realext,1,0,0,0,,,,");
        assert_eq!(parse_preset(&t), Some(("p".into(), false, vec![it])));
    }

    #[test]
    fn checks() {
        for (n, s) in [("", Status::Empty), ("a?b", Status::BadChar), ("a\tb", Status::BadChar), ("a\u{7F}b", Status::BadChar),("a.", Status::TrailingDot), ("a ", Status::TrailingDot)] {
            assert_eq!(invalid(n), Some(s), "{n}");
        }
        for n in ["con", "CON.txt", "Lpt3.log", "nul .x", "com9", "conin$", "CONOUT$.txt", "com¹", "LPT³.log"] {
            assert_eq!(invalid(n), Some(Status::Reserved), "{n}");
        }
        for n in ["console", "com0", "com10.txt", "a.b", "가.txt"] {
            assert_eq!(invalid(n), None, "{n}");
        }
        assert_eq!(invalid(&"a".repeat(256)), Some(Status::TooLong));
        let m = |v: &[(&str, &str)]| v.iter().map(|(o, n)| (0, o.to_string(), n.to_string())).collect::<Vec<Move>>();
        let disk = ["a", "b", "c", "other"];
        let exists = |_: usize, n: &str| disk.contains(&n);
        use Status::*;
        // swap is fine; a name another file already has is not; two items to one name are duplicates (any case)
        assert_eq!(check(&m(&[("a", "b"), ("b", "a")]), &exists, false), [Ok, Ok]);
        assert_eq!(check(&m(&[("a", "Other")]), &exists, false), [Exists]);
        assert_eq!(check(&m(&[("a", "x"), ("b", "X")]), &exists, false), [Duplicate, Duplicate]);
        // an unchanged item still holds its name
        assert_eq!(check(&m(&[("a", "c"), ("c", "c")]), &exists, false), [Duplicate, Duplicate]);
        // case-only rename of itself
        assert_eq!(check(&m(&[("a", "A"), ("b", "b")]), &exists, false), [Ok, Same]);
        // same name in another folder is no clash
        let two = vec![(0, "a".to_string(), "x".to_string()), (1, "a".to_string(), "x".to_string())];
        assert_eq!(check(&two, &|_, _| false, false), [Ok, Ok]);
        // undo (back): a file's old trailing-dot or reserved name may come back; the rest is checked as before
        for (v, want) in [
            (&[("x", "a.")][..], [Ok].to_vec()),
            (&[("x", "CON.txt")], [Ok].to_vec()),
            (&[("x", "a "), ("y", "LPT1")], [Ok, Ok].to_vec()),
            (&[("x", "other")], [Exists].to_vec()),
            (&[("x", "q."), ("y", "Q.")], [Duplicate, Duplicate].to_vec()),
            (&[("x", "a?")], [BadChar].to_vec()),
            (&[("x", "")], [Empty].to_vec()),
        ] {
            assert_eq!(check(&m(v), &exists, true), want, "{v:?}");
        }
        assert_eq!(check(&m(&[("x", "a."), ("y", "CON.txt")]), &exists, false), [TrailingDot, Reserved]);
        assert!(Exists.blocks() && Reserved.blocks() && !Same.blocks() && !Ok.blocks());
    }

    // Runs a plan on a fake folder: every step must find its source and not clobber anything.
    fn simulate(start: &[&str], steps: &[Move]) -> Vec<String> {
        let mut disk: Vec<String> = start.iter().map(|s| s.to_string()).collect();
        for (_, from, to) in steps {
            let i = disk.iter().position(|d| d == from).expect("source missing");
            assert!(!disk.iter().enumerate().any(|(k, d)| k != i && d.eq_ignore_ascii_case(to)), "{to} would be overwritten");
            disk[i] = to.clone();
        }
        disk.sort();
        disk
    }

    #[test]
    fn cycles() {
        let m = |v: &[(&str, &str)]| v.iter().map(|(o, n)| (0, o.to_string(), n.to_string())).collect::<Vec<Move>>();
        let tmp = |k: usize| format!("~t{k}");
        // swap, 3-cycle, chain (b->c first, then a->b), case-only and unchanged items
        let cases: [(&[&str], &[(&str, &str)], &[&str]); 4] = [
            (&["a", "b"], &[("a", "b"), ("b", "a")], &["a", "b"]),
            (&["1", "2", "3"], &[("1", "2"), ("2", "3"), ("3", "1")], &["1", "2", "3"]),
            (&["a", "b", "z"], &[("a", "b"), ("b", "c")], &["b", "c", "z"]),
            (&["a", "k"], &[("a", "A"), ("k", "k")], &["A", "k"]),
        ];
        for (disk, moves, want) in cases {
            let p = plan(&m(moves), &tmp);
            assert_eq!(simulate(disk, &p), want.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        }
        // only what needs it is parked; nothing for unchanged items
        let p = plan(&m(&[("a", "b"), ("b", "c"), ("k", "k")]), &tmp);
        assert_eq!(p, m(&[("a", "~t0"), ("b", "c"), ("~t0", "b")]));
        // numbering a whole folder in place: 1..3 -> shifted
        let p = plan(&m(&[("01", "02"), ("02", "03"), ("03", "04")]), &tmp);
        assert_eq!(simulate(&["01", "02", "03"], &p), ["02", "03", "04"]);
    }

    // A disk of (folder, lowercased name) -> file id; a move onto a name already there is a bug.
    fn apply(disk: &mut HashMap<(usize, String), usize>, (d, from, to): &Move) {
        let f = disk.remove(&key(*d, from)).unwrap_or_else(|| panic!("{from} missing"));
        assert!(disk.insert(key(*d, to), f).is_none(), "{to} taken");
    }

    // Every point a batch can stop at (the first k steps done) comes back to the old names or the new ones.
    fn mend_all(items: &[Move], others: &[(usize, &str)]) {
        let nonce = 4242;
        let steps = plan(items, &tmp_name(nonce));
        let parked = steps.len() - items.iter().filter(|(_, o, n)| o != n).count();
        let mut start: HashMap<(usize, String), usize> = items.iter().enumerate().map(|(i, (d, o, _))| (key(*d, o), i)).collect();
        start.extend(others.iter().enumerate().map(|(i, (d, n))| (key(*d, n), 1000 + i)));
        let mut end = start.clone();
        end.retain(|_, f| *f >= 1000);
        end.extend(items.iter().enumerate().map(|(i, (d, _, n))| (key(*d, n), i)));
        if parked == 0 {
            assert_eq!(recover_plan(&steps, nonce, &|_, _| true), None);
            return;
        }
        for k in 0..=steps.len() {
            let mut disk = start.clone();
            steps[..k].iter().for_each(|s| apply(&mut disk, s));
            let snap = disk.clone();
            let (mend, moves, stuck) = recover_plan(&steps, nonce, &|d, n| snap.contains_key(&key(d, n))).unwrap();
            moves.iter().for_each(|m| apply(&mut disk, m));
            assert!(stuck.is_empty(), "{k} {items:?}");
            assert!(!disk.keys().any(|(_, n)| n.starts_with("~grids-rename-")), "{k} {items:?}");
            // nothing done yet (k = 0) stays as it was, with nothing to mend
            let want = if k < parked { (&start, if k == 0 { None } else { Some(Mend::Back) }) } else { (&end, if k == steps.len() { None } else { Some(Mend::Forward) }) };
            assert_eq!((&disk, mend), want, "{k} {items:?}");
        }
    }

    #[test]
    fn journal_mends_every_stop() {
        let m = |v: &[(usize, &str, &str)]| v.iter().map(|(d, o, n)| (*d, o.to_string(), n.to_string())).collect::<Vec<Move>>();
        // swap, 3-cycle, chain, parked and direct mixed, two folders, nothing parked
        mend_all(&m(&[(0, "a", "b"), (0, "b", "a")]), &[]);
        mend_all(&m(&[(0, "1", "2"), (0, "2", "3"), (0, "3", "1")]), &[(0, "x")]);
        mend_all(&m(&[(0, "a", "b"), (0, "b", "c"), (0, "c", "d")]), &[]);
        mend_all(&m(&[(0, "a", "b"), (0, "b", "a"), (0, "k", "K"), (0, "p", "q"), (1, "a", "b"), (1, "b", "z")]), &[(1, "y")]);
        mend_all(&m(&[(0, "a", "x"), (1, "b", "y")]), &[]);
        // random batches: names drawn from a small pool per folder, so swaps, cycles and chains come up
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) % n) as usize
        };
        for _ in 0..300 {
            let mut items = Vec::new();
            for d in 0..1 + next(2) {
                let mut pool: Vec<String> = (0..8).map(|k| format!("f{k}")).collect();
                let count = 1 + next(6);
                let mut targets = pool.clone();
                for _ in 0..count {
                    let o = pool.remove(next(pool.len() as u64));
                    let n = targets.remove(next(targets.len() as u64));
                    items.push((d, o, n));
                }
            }
            mend_all(&items, &[]);
        }
    }

    #[test]
    fn journal_mend_leaves_taken_names() {
        let steps = plan(&[(0, "a".into(), "b".into()), (0, "b".into(), "a".into())], &tmp_name(7));
        // all parked, "a" moved on, then some other file took "b": that temporary name stays, listed
        let there = ["~grids-rename-7-0.tmp", "~grids-rename-7-1.tmp", "b"];
        let (mend, moves, stuck) = recover_plan(&steps, 7, &|_, n| there.contains(&n)).unwrap();
        assert_eq!(mend, Some(Mend::Forward));
        assert_eq!(moves, [(0, "~grids-rename-7-1.tmp".to_string(), "a".to_string())]);
        assert_eq!(stuck, [(0, "~grids-rename-7-0.tmp".to_string(), "b".to_string())]);
        // cut off after moving aside: the case-only rename (k -> K) still runs, though "K" is found (it is "k")
        let steps = plan(&[(0, "a".into(), "b".into()), (0, "b".into(), "a".into()), (0, "k".into(), "K".into())], &tmp_name(7));
        let there = ["~grids-rename-7-0.tmp", "~grids-rename-7-1.tmp", "k"];
        let (_, moves, stuck) = recover_plan(&steps, 7, &|_, n| there.iter().any(|t| t.eq_ignore_ascii_case(n))).unwrap();
        assert!(moves.contains(&(0, "k".to_string(), "K".to_string())) && stuck.is_empty());
        // another batch's names, or steps not of this shape: not touched
        assert_eq!(recover_plan(&steps, 8, &|_, _| true), None);
        assert_eq!(recover_plan(&steps[1..], 7, &|_, _| true), None);
        assert_eq!(recover_plan(&[(0, "a".into(), "b".into())], 7, &|_, _| true), None);
    }

    #[test]
    fn journal_round_trip() {
        let dirs = vec![r"C:\My files\a.b".to_string(), r"\\srv\공유 폴더\사진".to_string(), r"D:\".to_string()];
        let steps: Vec<Move> = vec![(0, "x y.txt".into(), "~grids-rename-5-0.tmp".into()), (1, "사진 .jpg".into(), "..a".into()), (2, "~grids-rename-5-0.tmp".into(), "é b".into())];
        let t = journal_text(5, &dirs, &steps);
        assert_eq!(parse_journal(&t), Some((5, dirs.clone(), steps.clone())));
        // cut off, another version, a step in a folder not listed, junk: none of them read
        assert_eq!(parse_journal(&t[..t.len() - 2]), None);
        assert_eq!(parse_journal(&t.replace("grids-rename 1 ", "grids-rename 2 ")), None);
        assert_eq!(parse_journal("grids-rename 1 5\nS\t0\ta\tb\nE\n"), None);
        assert_eq!(parse_journal("grids-rename 1 5\nD\tC:\\\nX\nE\n"), None);
        assert_eq!(parse_journal(""), None);
    }

    #[test]
    fn put_back_stops_at_first_failure() {
        let steps: Vec<Move> = (0..5).map(|k| (0, format!("s{k}"), format!("t{k}"))).collect();
        let mut seen = Vec::new();
        // step 3 fails; putting back step 1 fails: steps 0 and 1 stay done, step 0 is not tried
        let r = run_steps_with(&steps, true, &mut |m, back| {
            seen.push((m.1.clone(), back));
            if (m.1 == "s3" && !back) || (m.1 == "s1" && back) { Err("no".into()) } else { Ok(()) }
        });
        assert_eq!(r, Err(("s3".to_string(), "no".to_string(), 2)));
        assert_eq!(seen.last(), Some(&("s1".to_string(), true)));
        assert!(!seen.contains(&("s0".to_string(), true)));
        // everything put back: 0 left; no failure: Ok
        // without a journal every move back is tried: steps 2..0, only step 1 not put back
        seen.clear();
        let r = run_steps_with(&steps, false, &mut |m, back| {
            seen.push((m.1.clone(), back));
            if (m.1 == "s3" && !back) || (m.1 == "s1" && back) { Err("no".into()) } else { Ok(()) }
        });
        assert_eq!(r, Err(("s3".to_string(), "no".to_string(), 1)));
        assert_eq!(seen.last(), Some(&("s0".to_string(), true)));
        // everything put back: 0 left; no failure: Ok
        for stop in [true, false] {
            assert_eq!(run_steps_with(&steps, stop, &mut |m, back| if m.1 == "s2" && !back { Err("x".into()) } else { Ok(()) }), Err(("s2".into(), "x".into(), 0)));
            assert_eq!(run_steps_with(&steps, stop, &mut |_, _| Ok(())), Ok(()));
        }
    }

    #[test]
    fn presets() {
        let mut r = rule(Kind::Replace, ["a|b,c%", "x\ny", "", ""], 0);
        r.y = true;
        let rules = vec![r, Rule { on: false, ..rule(Kind::Number, ["1", "2", "3", ","], 2) }, rule(Kind::Trim, ["", "", "", ""], 0)];
        let t = preset_text("My|set", true, &rules);
        assert!(!t.contains('\n'));
        assert_eq!(parse_preset(&t), Some(("My|set".to_string(), true, rules)));
        assert_eq!(parse_preset("x|0|nope,1|case,1,1,0,0"), Some(("x".into(), false, vec![rule(Kind::Case, ["", "", "", ""], 1)])));
        assert_eq!(parse_preset(" |1"), None);
        assert_eq!(parse_preset("solo"), None);
        // kept in grids.ini, never in a named session file
        let s = crate::Session { rn_presets: vec![t.clone()], ..Default::default() };
        assert_eq!(crate::Session::parse(&s.to_ini()).rn_presets, [t]);
        assert!(!s.snapshot().contains("rename_preset"));
    }

    // Through grids.ini and back, as on the next start: values there are trimmed on load.
    fn reload(t: &str) -> Option<(String, bool, Vec<Rule>)> {
        let s = crate::Session { rn_presets: vec![t.to_string()], ..Default::default() };
        let back = crate::Session::parse(&s.to_ini()).rn_presets;
        assert_eq!(back, [t]);
        parse_preset(&back[0])
    }

    #[test]
    fn presets_keep_edge_spaces() {
        // a space-like separator in the last field (numbering last) survives a restart
        for sep in [" ", " - ", "\u{3000}", "\t", " \t"] {
            let rules = vec![rule(Kind::Number, ["1", "1", "2", sep], 1)];
            let t = preset_text("p", false, &rules);
            assert_eq!(t, t.trim(), "{sep:?}");
            let (_, _, back) = reload(&t).unwrap();
            assert_eq!(back, rules, "{sep:?}");
            assert_eq!(run(&back, false, &["Photo"]), [format!("Photo{sep}01")]);
        }
        // leading text of an insert, a lone space to replace with, a space in the name's inner part
        let rules = vec![rule(Kind::Insert, [" (copy)", "", "", ""], 1), rule(Kind::Replace, ["_", " ", "", ""], 0)];
        assert_eq!(reload(&preset_text("a b", true, &rules)), Some(("a b".into(), true, rules)));
        // fields without edge spaces are written exactly as before, so older lines and files match
        let r = vec![rule(Kind::Replace, ["IMG_", "P_", "", ""], 0)];
        assert_eq!(preset_text("사진 정리", false, &r), "사진 정리|0|replace,1,0,0,0,IMG_,P_,,");
        assert_eq!(preset_text("x", false, &[rule(Kind::Replace, ["a b", "c d", "", ""], 0)]), "x|0|replace,1,0,0,0,a b,c d,,");
        // lines written by older versions read the same
        assert_eq!(reload("x|0|number,1,1,0,0,1,1,,_"), Some(("x".into(), false, vec![rule(Kind::Number, ["1", "1", "", "_"], 1)])));
        assert_eq!(reload("x|0|replace,1,0,0,0,a b,c d,,"), Some(("x".into(), false, vec![rule(Kind::Replace, ["a b", "c d", "", ""], 0)])));
        // multi-byte spaces go per UTF-8 byte
        assert_eq!(esc("\u{3000}a\u{3000}b\u{3000}"), "%E3%80%80a\u{3000}b%E3%80%80");
        assert_eq!(unesc(&esc(" \u{a0} ")), " \u{a0} ");
    }
}
