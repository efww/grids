use crate::preview::{WORDS_COLS, WORDS_MAX, WORDS_ROWS};
use std::io::{Read, Seek, SeekFrom};
#[cfg(windows)]
use windows::Win32::Globalization::{MultiByteToWideChar, MB_ERR_INVALID_CHARS, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};

// ---------- reading documents for the preview: text, CSV, ZIP, XML, mail (no Windows UI here) ----------

/// Bytes as text: a BOM decides, else UTF-8 if it is (a character cut at the end is fine, a few broken bytes
/// show as �), else the old code page Windows tools write here: Korean with the Korean UI, else the system's
/// (`legacy_cp`).
pub(crate) fn decode_text(b: &[u8]) -> String {
    decode_text_cp(b, legacy_cp())
}

/// `decode_text` with the code page for text that is neither marked nor UTF-8.
pub(crate) fn decode_text_cp(b: &[u8], cp: u32) -> String {
    if let Some(r) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(r).into_owned();
    }
    if let Some(r) = b.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(r, false);
    }
    if let Some(r) = b.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(r, true);
    }
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        // Cut at the end only counts as UTF-8 when it already has a multi-byte character; else (e.g. 1252
        // "caf\xE9", whose last byte looks like a UTF-8 lead) it is old text.
        Err(e) if e.error_len().is_none() && !b[..e.valid_up_to()].is_ascii() => {
            String::from_utf8_lossy(&b[..e.valid_up_to()]).into_owned()
        }
        Err(_) if mostly_utf8(b) => String::from_utf8_lossy(uncut(b)).into_owned(),
        Err(_) => ansi(b, cp),
    }
}

/// UTF-8 with a few broken bytes (a log cut at its start, a damaged subtitle file), not old text some of whose
/// bytes happen to pair up as UTF-8: over 8 good multi-byte characters for each broken place.
pub(crate) fn mostly_utf8(b: &[u8]) -> bool {
    let (mut good, mut bad) = (0, 0);
    for c in uncut(b).utf8_chunks() {
        good += c.valid().chars().filter(|c| !c.is_ascii()).count();
        bad += !c.invalid().is_empty() as usize;
    }
    good > 8 * bad
}

/// `b` without a UTF-8 character cut off at its end.
fn uncut(b: &[u8]) -> &[u8] {
    let tail = b.utf8_chunks().last().map_or(&b[..0], |c| c.invalid());
    match std::str::from_utf8(tail) {
        Err(e) if e.error_len().is_none() => &b[..b.len() - tail.len()],
        _ => b,
    }
}

/// The code page for old text: Korean (949) with the Korean UI, as before; else the system's, or, when that
/// is UTF-8 (the "beta: UTF-8" setting) or unknown (0), the system locale's default; else Western (1252).
pub(crate) fn pick_legacy_cp(ko_ui: bool, sys: u32, locale: u32) -> u32 {
    let ok = |cp: u32| cp != 0 && cp != 65001;
    if ko_ui {
        949
    } else if ok(sys) {
        sys
    } else if ok(locale) {
        locale
    } else {
        1252
    }
}

/// The system's (ANSI, OEM) code pages and its locale's default (ANSI, OEM), read once; 0 = unusable.
#[cfg(windows)]
fn sys_cps() -> [u32; 4] {
    use windows::Win32::Globalization::*;
    static CPS: std::sync::OnceLock<[u32; 4]> = std::sync::OnceLock::new();
    *CPS.get_or_init(|| unsafe {
        let locale = |what: u32| {
            let mut v = [0u16; 2]; // LOCALE_RETURN_NUMBER: a DWORD in two u16s
            match GetLocaleInfoEx(LOCALE_NAME_SYSTEM_DEFAULT, what | LOCALE_RETURN_NUMBER, Some(&mut v)) {
                0 => 0,
                _ => v[0] as u32 | (v[1] as u32) << 16,
            }
        };
        let valid = |cp: u32| if cp_ok(cp) { cp } else { 0 };
        [valid(GetACP()), valid(GetOEMCP()), valid(locale(LOCALE_IDEFAULTANSICODEPAGE)), valid(locale(LOCALE_IDEFAULTCODEPAGE))]
    })
}

#[cfg(not(windows))]
fn sys_cps() -> [u32; 4] { [0; 4] }

/// Windows can convert this code page.
#[cfg(windows)]
fn cp_ok(cp: u32) -> bool { cp != 0 && unsafe { windows::Win32::Globalization::IsValidCodePage(cp).as_bool() } }

#[cfg(not(windows))]
fn cp_ok(cp: u32) -> bool { cp != 0 }

fn ko_ui() -> bool { crate::KO.load(std::sync::atomic::Ordering::Relaxed) }

/// Old text files (Notepad's "ANSI", Excel's CSV): the ANSI code page.
pub(crate) fn legacy_cp() -> u32 {
    let c = sys_cps();
    pick_legacy_cp(ko_ui(), c[0], c[2])
}

/// ZIP names not marked UTF-8 (Windows' compressed folders, 7-Zip): the OEM code page.
pub(crate) fn legacy_oem_cp() -> u32 {
    let c = sys_cps();
    pick_legacy_cp(ko_ui(), c[1], c[3])
}

pub(crate) fn utf16(b: &[u8], be: bool) -> String {
    let u: Vec<u16> = b.chunks_exact(2).map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
    String::from_utf16_lossy(&u)
}

/// A code page's bytes (949 = Korean) as text; a lead byte cut off at the end is dropped.
#[cfg(windows)]
pub(crate) fn ansi(b: &[u8], cp: u32) -> String {
    if b.is_empty() {
        return String::new();
    }
    unsafe {
        let n = MultiByteToWideChar(cp, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, None);
        if n <= 0 {
            return String::from_utf8_lossy(b).into_owned();
        }
        let mut w = vec![0u16; n as usize];
        MultiByteToWideChar(cp, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, Some(&mut w));
        String::from_utf16_lossy(&w)
    }
}

#[cfg(not(windows))]
pub(crate) fn ansi(b: &[u8], _cp: u32) -> String { String::from_utf8_lossy(b).into_owned() }

/// `ansi` for text that gets saved: None when a byte doesn't fit the code page (or there are none).
#[cfg(windows)]
pub(crate) fn ansi_strict(b: &[u8], cp: u32) -> Option<String> {
    unsafe {
        let n = MultiByteToWideChar(cp, MB_ERR_INVALID_CHARS, b, None);
        let mut w = vec![0u16; usize::try_from(n).ok().filter(|&n| n > 0)?];
        let n = MultiByteToWideChar(cp, MB_ERR_INVALID_CHARS, b, Some(&mut w));
        String::from_utf16(&w).ok().filter(|_| n as usize == w.len())
    }
}

#[cfg(not(windows))]
pub(crate) fn ansi_strict(b: &[u8], _cp: u32) -> Option<String> { String::from_utf8(b.to_vec()).ok() }

/// Text, not a binary: no NUL in the first 8 KB (UTF-16 has a BOM, then NULs are its own).
pub(crate) fn looks_text(b: &[u8]) -> bool {
    if b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xFE, 0xFF]) {
        return true;
    }
    let head = &b[..b.len().min(8192)];
    let ctl = head.iter().filter(|&&c| c < 9 || (c > 13 && c < 32 && c != 27)).count();
    !head.contains(&0) && ctl * 50 <= head.len()
}

/// CSV / TSV rows: quoted fields may hold the separator, "" and line breaks. At most `max` rows,
/// and whether rows were left out after them.
pub(crate) fn csv_rows(text: &str, sep: char, max: usize) -> (Vec<Vec<String>>, bool) {
    let mut rows = Vec::new();
    let (mut row, mut cell, mut quoted) = (Vec::new(), String::new(), false);
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => {
                cell.push('"');
                it.next();
            }
            '"' if quoted => quoted = false,
            '"' if cell.is_empty() => quoted = true,
            c if c == sep && !quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
                if rows.len() >= max {
                    // only line breaks after the last row kept: nothing was left out
                    return (rows, it.any(|c| c != '\r' && c != '\n'));
                }
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    (rows, false)
}

/// The separator of a .csv and the text to read as rows: Excel's "sep=;" line names it and is left out,
/// else the one of ',' ';' tab seen most in the first record with any outside quotes (a tie: in that order).
pub(crate) fn csv_sep(text: &str) -> (char, &str) {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    if let Some(s) = first.strip_suffix('\r').unwrap_or(first).strip_prefix("sep=") {
        let mut it = s.chars();
        // csv_rows never splits at '"'
        if let (Some(c), None) = (it.next().filter(|&c| c != '"'), it.next()) {
            return (c, rest);
        }
    }
    const SEPS: [char; 3] = ['\t', ';', ',']; // max_by_key keeps the last of equals
    let mut n = [0usize; 3];
    // quotes as in csv_rows, with any of the three ending a cell
    let (mut empty, mut quoted) = (true, false);
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => {
                empty = false;
                it.next();
            }
            '"' if quoted => quoted = false,
            '"' if empty => quoted = true,
            _ if quoted => empty = false,
            '\r' => {}
            '\n' if n != [0; 3] => break,
            '\n' => empty = true,
            c => {
                let i = SEPS.iter().position(|&s| s == c);
                empty = i.is_some();
                if let Some(i) = i {
                    n[i] += 1;
                }
            }
        }
    }
    let i = (0..3).max_by_key(|&i| n[i]).unwrap_or(2);
    (SEPS[i], text)
}

// ---------- ZIP (central directory, stored and deflated entries) ----------

#[derive(Debug, Clone)]
pub(crate) struct ZipEntry {
    pub(crate) name: String,
    pub(crate) size: u64,
    pub(crate) csize: u64,
    method: u16,
    offset: u64,
    flags_at: u64, // where its flags are in the central directory
    bare: Vec<u8>, // the name as stored, when it is neither ASCII nor marked UTF-8
}

impl ZipEntry {
    pub(crate) fn is_dir(&self) -> bool {
        self.name.ends_with('/')
    }
}

fn le16(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 2).map_or(0, |x| u16::from_le_bytes([x[0], x[1]]) as u64)
}

fn le32(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 4).map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as u64)
}

fn le64(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 8).map_or(0, |x| u64::from_le_bytes(x.try_into().unwrap()))
}

pub(crate) const MIME_DEPTH: u32 = 16;
pub(crate) const CELL_MAX: usize = 256;

/// `needle` (ASCII) in `hay`, ignoring ASCII case, without lowercasing a copy of all of `hay`.
pub(crate) fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    (n.len() <= h.len()).then(|| (0..=h.len() - n.len()).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))).flatten()
}

/// Every entry of a ZIP, from its central directory (ZIP64 too). None: not a ZIP.
pub(crate) fn zip_entries<R: Read + Seek>(f: &mut R) -> Option<Vec<ZipEntry>> {
    let len = f.seek(SeekFrom::End(0)).ok()?;
    let tail = len.min(65_557 + 20 + 56);
    f.seek(SeekFrom::Start(len - tail)).ok()?;
    let mut t = vec![0u8; tail as usize];
    f.read_exact(&mut t).ok()?;
    let e = (0..t.len().saturating_sub(21)).rev().find(|&i| le32(&t, i) == 0x0605_4b50)?;
    let (mut count, mut size, mut start) = (le16(&t, e + 10), le32(&t, e + 12), le32(&t, e + 16));
    // ZIP64: the locator sits right before the end record and points at the larger one
    if (count == 0xFFFF || start == 0xFFFF_FFFF) && e >= 20 && le32(&t, e - 20) == 0x0706_4b50 {
        let at = le64(&t, e - 20 + 8);
        let mut z = [0u8; 56];
        f.seek(SeekFrom::Start(at)).ok()?;
        f.read_exact(&mut z).ok()?;
        if le32(&z, 0) == 0x0606_4b50 {
            (count, size, start) = (le64(&z, 32), le64(&z, 40), le64(&z, 48));
        }
    }
    if size > 64 << 20 {
        return None;
    }
    let mut cd = vec![0u8; size as usize];
    f.seek(SeekFrom::Start(start)).ok()?;
    f.read_exact(&mut cd).ok()?;
    let mut out = Vec::new();
    let mut p = 0;
    while out.len() < count as usize && le32(&cd, p) == 0x0201_4b50 {
        let (flags, method) = (le16(&cd, p + 8), le16(&cd, p + 10) as u16);
        let (mut csize, mut usize_, mut offset) = (le32(&cd, p + 20), le32(&cd, p + 24), le32(&cd, p + 42));
        let (n, x, c) = (le16(&cd, p + 28) as usize, le16(&cd, p + 30) as usize, le16(&cd, p + 32) as usize);
        let raw = cd.get(p + 46..p + 46 + n)?;
        let name = if flags & 0x800 != 0 { String::from_utf8_lossy(raw).into_owned() } else { decode_text_cp(raw, legacy_oem_cp()) };
        // ZIP64 extra field: the 64-bit values, in order, of those that were 0xFFFFFFFF
        let extra = cd.get(p + 46 + n..p + 46 + n + x).unwrap_or(&[]);
        let mut q = 0;
        while q + 4 <= extra.len() {
            let (id, l) = (le16(extra, q), le16(extra, q + 2) as usize);
            if id == 1 {
                let mut v = q + 4;
                for field in [&mut usize_, &mut csize, &mut offset] {
                    if *field == 0xFFFF_FFFF {
                        *field = le64(extra, v);
                        v += 8;
                    }
                }
            }
            q += 4 + l;
        }
        let bare = if flags & 0x800 == 0 && !raw.is_ascii() { raw.to_vec() } else { Vec::new() };
        out.push(ZipEntry { name: name.replace('\\', "/"), size: usize_, csize, method, offset, flags_at: start + p as u64 + 8, bare });
        p += 46 + n + x + c;
    }
    Some(out)
}

/// A ZIP whose names are UTF-8 but not marked so (flag bit 11), as Macs and some web services write them: one such name,
/// and where the flags to mark are (central and local header of each). None unless every unmarked name is UTF-8, one
/// has a character from U+0800 up (Hangul, kana, hanja: two CP949 bytes can pass for a 2-byte one, é or ü), and each
/// local header holds the same name.
pub(crate) fn unmarked_utf8<R: Read + Seek>(f: &mut R, es: &[ZipEntry]) -> Option<(String, Vec<u64>)> {
    let bare: Vec<&ZipEntry> = es.iter().filter(|e| !e.bare.is_empty()).collect();
    let names = bare.iter().map(|e| std::str::from_utf8(&e.bare).ok()).collect::<Option<Vec<_>>>()?;
    let sure = names.iter().position(|n| n.chars().any(|c| c >= '\u{800}'))?;
    let mut at = Vec::new();
    for e in &bare {
        let mut h = vec![0u8; 30 + e.bare.len()];
        f.seek(SeekFrom::Start(e.offset)).ok()?;
        f.read_exact(&mut h).ok()?;
        if le32(&h, 0) != 0x0403_4b50 || le16(&h, 26) as usize != e.bare.len() || h[30..] != e.bare[..] {
            return None;
        }
        at.extend([e.flags_at, e.offset + 6]);
    }
    Some((bare[sure].name.clone(), at))
}

/// One entry's bytes, at most `max` of them uncompressed. Stored and deflated only.
pub(crate) fn zip_read<R: Read + Seek>(f: &mut R, e: &ZipEntry, max: usize) -> Option<Vec<u8>> {
    let mut h = [0u8; 30];
    f.seek(SeekFrom::Start(e.offset)).ok()?;
    f.read_exact(&mut h).ok()?;
    if le32(&h, 0) != 0x0403_4b50 {
        return None;
    }
    f.seek(SeekFrom::Current((le16(&h, 26) + le16(&h, 28)) as i64)).ok()?;
    let take = if e.method == 0 { e.csize.min(max as u64) } else { e.csize.min(256 << 20) };
    let mut data = vec![0u8; take as usize];
    f.read_exact(&mut data).ok()?;
    match e.method {
        0 => Some(data),
        8 => match miniz_oxide::inflate::decompress_to_vec_with_limit(&data, max) {
            Ok(v) => Some(v),
            Err(err) if !err.output.is_empty() => Some(err.output), // over the limit: what fits
            Err(_) => None,
        },
        _ => None,
    }
}

pub(crate) fn zip_find<'a>(es: &'a [ZipEntry], name: &str) -> Option<&'a ZipEntry> {
    es.iter().find(|e| e.name.eq_ignore_ascii_case(name))
}

// ---------- XML text ----------

pub(crate) fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // only the next few bytes: an entity is short, and a whole-text search per '&' is quadratic on "&&&&…"
        let Some(j) = rest.bytes().take(11).position(|b| b == b';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..j];
        if matches!(ent, "zwnj" | "zwj" | "shy") {
            rest = &rest[j + 1..]; // no width: mails pad their hidden first line with them
            continue;
        }
        let c = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "lsquo" => Some('‘'),
            "rsquo" => Some('’'),
            "ldquo" => Some('“'),
            "rdquo" => Some('”'),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            "hellip" => Some('…'),
            "bull" => Some('•'),
            "middot" => Some('·'),
            "copy" => Some('©'),
            "reg" => Some('®'),
            "trade" => Some('™'),
            "euro" => Some('€'),
            "laquo" => Some('«'),
            "raquo" => Some('»'),
            "times" => Some('×'),
            "deg" => Some('°'),
            _ => ent
                .strip_prefix("#x")
                .or_else(|| ent.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[j + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

// Table rows and cells of Word, PowerPoint and OpenDocument.
const ROW: [&str; 3] = ["w:tr", "a:tr", "table:table-row"];
const CELL: [&str; 4] = ["w:tc", "a:tc", "table:table-cell", "table:covered-table-cell"];

/// The words of an Office / HWPX / ODF XML part: character data inside any `text` element, a line break
/// after each `para` element, a tab for `tab` and a break for `br` elements. Tag names are compared whole
/// ("w:t", "a:p", "hp:t", "text:p"). Everything inside a `skip` element is left out: tab-stop definitions
/// ("w:tabs", "a:tabLst") and the Fallback copy of a text box Word writes twice ("mc:Fallback"); nesting counts.
/// A table row whose cells hold a line at most is one line, a tab between cells (join_row).
/// With "m:t" (an equation's words) among `text`, a fraction reads "1/2" and scripts "x^2" and "x_2", not "12" and "x2".
pub(crate) fn xml_text(xml: &str, text: &[&str], para: &[&str], tab: &[&str], br: &[&str], skip: &[&str]) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    let mut skipped = 0usize;
    let math = text.contains(&"m:t");
    // where each cell of the open row starts in `out`; a table inside a cell takes the place of the row around it
    let mut row: Option<Vec<usize>> = None;
    let mut rest = xml;
    while let Some(i) = rest.find('<') {
        if depth > 0 && skipped == 0 {
            out.push_str(&unescape(&rest[..i]));
        }
        rest = &rest[i + 1..];
        let Some(j) = rest.find('>') else { break };
        let tag = &rest[..j];
        rest = &rest[j + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        let close = tag.starts_with('/');
        let empty = tag.ends_with('/');
        let name = tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        if skip.contains(&name) && !empty {
            skipped = if close { skipped.saturating_sub(1) } else { skipped + 1 };
            continue;
        }
        if skipped > 0 {
            continue;
        }
        if text.contains(&name) && !empty {
            depth = if close { depth.saturating_sub(1) } else { depth + 1 };
        }
        // shortcut: brackets and root signs are attributes and stay out, (a+b)/2 is "a+b/2"; read m:dPr when that matters
        match (name, close) {
            ("m:num", true) if math => out.push('/'),
            ("m:sup", false) if math && !empty => out.push('^'),
            ("m:sub", false) if math && !empty => out.push('_'),
            _ => {}
        }
        if close && para.contains(&name) {
            out.push('\n');
        }
        if !close && tab.contains(&name) {
            out.push('\t');
        }
        if !close && br.contains(&name) {
            out.push('\n');
        }
        // Word's Ctrl+Shift+- is an element, not a character; w:softHyphen shows only at a line's end, so it stays out
        // (with only the w:rt read, just those in it)
        if !close && name == "w:noBreakHyphen" && (depth > 0 || text.contains(&"w:t")) {
            out.push('-');
        }
        if ROW.contains(&name) && !empty {
            if let Some(cells) = row.take().filter(|_| close) {
                join_row(&mut out, &cells);
            }
            row = (!close).then(Vec::new);
        }
        if let Some(cells) = row.as_mut().filter(|_| !close && CELL.contains(&name)) {
            cells.push(out.len());
        }
    }
    out
}

// The row at the end of `out`, its cells starting at `cells`, as one line. One with a cell of several lines stays as
// it is: a table used for page layout would become one endless line.
fn join_row(out: &mut String, cells: &[usize]) {
    let Some(&start) = cells.first() else { return };
    let ends = cells[1..].iter().copied().chain([out.len()]);
    let texts: Vec<&str> = cells.iter().zip(ends).map(|(&a, b)| out[a..b].trim()).collect();
    if texts.iter().any(|t| t.contains('\n')) {
        return;
    }
    let line = texts.join("\t") + "\n";
    out.truncate(start);
    out.push_str(&line);
}

// A Hangul equation as typed in its editor ("1 over 2"), on one line: a line break in it would split a table row.
fn equation_line(script: &str) -> String {
    script.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

// HWPX body in document order. Cells remain separate, including empty cells.
// A footnote, endnote or equation stands in the middle of its paragraph's text: its words follow that paragraph, as in HWP.
pub(crate) fn hwpx_body(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    let mut text_depth = 0usize;
    let mut table = 0usize;
    let mut cell = String::new();
    let mut row: Vec<String> = Vec::new();
    // open notes, and the words of those whose paragraph is still open
    let mut note_depth = 0usize;
    let mut note = String::new();
    // equations in a note, until their paragraph there closes
    let mut math = String::new();
    while let Some(i) = rest.find('<') {
        if text_depth > 0 {
            let to = if note_depth > 0 { &mut note } else if table > 0 { &mut cell } else { &mut out };
            to.push_str(&unescape(&rest[..i]));
        }
        rest = &rest[i + 1..];
        let Some(j) = rest.find('>') else { break };
        let tag = &rest[..j]; rest = &rest[j + 1..];
        let close = tag.starts_with('/');
        let empty = tag.trim_end().ends_with('/');
        let name = tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        match (name, close) {
            ("hp:t", false) if !empty => text_depth += 1,
            ("hp:t", true) => text_depth = text_depth.saturating_sub(1),
            ("hp:footNote" | "hp:endNote", false) if !empty => note_depth += 1,
            ("hp:footNote" | "hp:endNote", true) => note_depth = note_depth.saturating_sub(1),
            ("hp:script", false) if !empty => {
                let line = equation_line(&unescape(&rest[..rest.find('<').unwrap_or(rest.len())]));
                if !line.is_empty() {
                    let to = if note_depth > 0 { &mut math } else { &mut note };
                    to.push_str(&line);
                    to.push('\n');
                }
            },
            // inside a note only its words count: a table there leaves the one around the note alone
            _ if note_depth > 0 => match (name, close) {
                ("hp:p", true) => { note.push('\n'); note.push_str(&math); math.clear(); },
                ("hp:lineBreak", false) => note.push('\n'),
                ("hp:tab", false) => note.push('\t'),
                ("hp:nbSpace" | "hp:fwSpace", false) => note.push(' '),
                _ => {}
            },
            // a table stands inside a paragraph: that one's notes so far go before it, not into its first cell
            ("hp:tbl", false) => {
                if table == 0 { out.push('\n'); out.push_str(&note); } else if !note.is_empty() { cell.push(' '); cell.push_str(&note); }
                note.clear();
                table += 1;
            },
            ("hp:tbl", true) => { table = table.saturating_sub(1); if table == 0 { out.push('\n'); } },
            ("hp:tc", false) if table == 1 => cell.clear(),
            ("hp:tc", true) if table == 1 => {
                // left over only when the cell's paragraph never closed
                if !note.is_empty() { cell.push(' '); cell.push_str(&note); note.clear(); }
                row.push(cell.trim().replace(['\n', '\t'], " ").replace('|', "\\|"));
            },
            ("hp:tr", true) if table == 1 => { out.push_str("| "); out.push_str(&row.join(" | ")); out.push_str(" |\n"); row.clear(); },
            ("hp:p", true) => {
                if table > 0 { if !cell.is_empty() { cell.push(' '); } cell.push_str(&note); } else { out.push('\n'); out.push_str(&note); }
                note.clear();
            },
            ("hp:tab", false) => { if table > 0 { cell.push(' '); } else { out.push('\t'); } },
            ("hp:lineBreak", false) => { if table > 0 { cell.push(' '); } else { out.push('\n'); } },
            ("hp:nbSpace" | "hp:fwSpace", false) => { if table > 0 { cell.push(' '); } else { out.push(' '); } },
            _ => {}
        }
    }
    // a file cut short, or a note never closed
    note.push_str(&math);
    if !note.is_empty() {
        if !out.is_empty() && !out.ends_with('\n') { out.push('\n'); }
        out.push_str(&note);
    }
    out
}

/// One "| a | b |" table row line of a document body back into its cells.
/// A row cut short (no closing '|') still loses its leading bar; "\|" inside a cell is a '|'.
pub(crate) fn table_cells(line: &str) -> Vec<String> {
    let body = line.strip_prefix("| ").unwrap_or(line).trim_end();
    let body = body.strip_suffix('|').unwrap_or(body);
    body.split(" | ").map(|cell| cell.trim().replace("\\|", "|")).collect()
}

// The open row of an HWP5 table as one "| a | b |" line, cells trimmed like HWPX ones.
fn hwp5_close_row(out: &mut String, row: &mut Option<(u64, Vec<String>)>) {
    if let Some((_, cells)) = row.take() {
        let cells: Vec<String> = cells.iter().map(|c| c.trim().replace('|', "\\|")).collect();
        out.push_str("| ");
        out.push_str(&cells.join(" | "));
        out.push_str(" |\n");
    }
}

// HWP5 BodyText records, with cell boundaries indicated by table LIST_HEADER records.
pub(crate) fn hwp5_body(data: &[u8]) -> String {
    let mut out = String::new();
    let mut p = 0usize;
    let mut table_level: Option<usize> = None;
    let mut cell_level: Option<usize> = None;
    // row address and its cells so far; the last cell is the one being filled
    let mut row: Option<(u64, Vec<String>)> = None;
    while p + 4 <= data.len() {
        let h = le32(data, p) as u32; p += 4;
        let tag = h & 1023; let level = ((h >> 10) & 1023) as usize;
        let mut len = (h >> 20) as usize;
        if len == 0xfff { if p + 4 > data.len() { break; } len = le32(data, p) as usize; p += 4; }
        let Some(end) = p.checked_add(len).filter(|&end| end <= data.len()) else { break };
        let b = &data[p..end]; p = end;
        if table_level.is_some_and(|l| level < l) && tag != 77 { hwp5_close_row(&mut out, &mut row); table_level = None; cell_level = None; out.push('\n'); }
        if tag == 77 { hwp5_close_row(&mut out, &mut row); table_level = Some(level); cell_level = None; out.push('\n'); continue; }
        if tag == 72 && table_level.is_some_and(|l| level == l) && b.len() >= 12 {
            let r = le16(b, 10);
            if row.as_ref().map(|x| x.0) != Some(r) { hwp5_close_row(&mut out, &mut row); row = Some((r, Vec::new())); }
            if let Some((_, cells)) = row.as_mut() { cells.push(String::new()); }
            cell_level = Some(level); continue;
        }
        // 67: a paragraph's text. 88: an equation in it, after 4 bytes of attributes and its length
        if tag == 67 || tag == 88 && b.len() >= 6 {
            let in_cell = row.is_some() && cell_level.is_some_and(|l| level > l);
            if !in_cell { hwp5_close_row(&mut out, &mut row); }
            let units = |b: &[u8]| -> Vec<u16> { b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0],c[1]])).collect() };
            let mut u = units(if tag == 88 { &b[6..] } else { b });
            if tag == 88 {
                u.truncate(le16(b, 4) as usize);
                u = equation_line(&String::from_utf16_lossy(&u)).encode_utf16().collect();
                if u.is_empty() { continue; }
            }
            let mut v = Vec::new(); let mut i = 0;
            while i < u.len() {
                let c = u[i];
                match c {
                    // tab, line break (Shift+Enter): kept in body text, a space inside a cell
                    9 => { v.push(if in_cell { 32 } else { 9 }); i += 8; },
                    10 => { v.push(if in_cell { 32 } else { 10 }); i += 1; },
                    // non-breaking and fixed-width spaces
                    30 | 31 => { v.push(32); i += 1; },
                    0..=31 => { i += if matches!(c, 1..=8 | 11 | 12 | 14..=23) { 8 } else { 1 }; },
                    _ => { v.push(c); i += 1; }
                }
            }
            let s = String::from_utf16_lossy(&v);
            match row.as_mut().and_then(|(_, cells)| cells.last_mut()).filter(|_| in_cell) {
                Some(cell) => { cell.push_str(&s); cell.push(' '); }
                None => { out.push_str(&s); out.push('\n'); }
            }
        }
    }
    // a table that runs to the end still ends its last row, so the next section starts on its own line
    hwp5_close_row(&mut out, &mut row);
    out
}

// re-exported, as the UI text checks end a file's app code at a plain `mod` (main.rs app_code)
#[cfg(test)]
pub(crate) use hwp_tests::text as hwp_text_record;

#[cfg(test)]
mod hwp_tests {
    #[test]
    fn hwpx_cells_and_text() {
        let x = "<hp:p><hp:t>앞</hp:t></hp:p><hp:tbl><hp:tr><hp:tc><hp:p><hp:t>가</hp:t></hp:p></hp:tc><hp:tc><hp:p><hp:t>나</hp:t></hp:p></hp:tc></hp:tr></hp:tbl>";
        let result = super::hwpx_body(x);
        assert!(result.contains("앞") && result.contains("| 가 | 나 |"));
    }

    use super::{hwp5_body, hwpx_body, table_cells};

    // One HWP5 record: tag | level<<10 | size<<20, with the 0xFFF extended size for long ones.
    fn rec(tag: u32, level: u32, b: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        if b.len() >= 0xfff {
            v.extend((tag | level << 10 | 0xfff << 20).to_le_bytes());
            v.extend((b.len() as u32).to_le_bytes());
        } else {
            v.extend((tag | level << 10 | (b.len() as u32) << 20).to_le_bytes());
        }
        v.extend(b);
        v
    }
    fn units(s: &str) -> Vec<u16> { s.encode_utf16().collect() }
    // PARA_TEXT of these UTF-16 units and a paragraph end
    fn para(level: u32, u: &[u16]) -> Vec<u8> {
        let b: Vec<u8> = u.iter().chain([13u16].iter()).flat_map(|c| c.to_le_bytes()).collect();
        rec(67, level, &b)
    }
    pub(crate) fn text(level: u32, s: &str) -> Vec<u8> { para(level, &units(s)) }
    fn table() -> Vec<u8> { rec(77, 2, &[0; 8]) }
    // a table cell's LIST_HEADER, its row address at offset 10
    fn cell(row: u16) -> Vec<u8> {
        let mut b = [0u8; 34];
        b[10..12].copy_from_slice(&row.to_le_bytes());
        rec(72, 2, &b)
    }
    fn cells_text(c: &[&str]) -> Vec<String> { c.iter().map(|s| s.to_string()).collect() }

    #[test]
    fn hwp5_paragraphs_and_controls() {
        assert_eq!(hwp5_body(&[text(0, "가나"), text(0, "다")].concat()), "가나\n다\n");
        // tab (8 units), table control 11 and field 3 (extended, 8 units each)
        let mut u = units("가");
        u.extend([9, 0, 0, 0, 0, 0, 0, 9]);
        u.extend(units("나"));
        u.extend([11, 0x6c74, 0x2062, 0, 0, 0, 0, 11]);
        u.extend(units("다"));
        u.extend([3, 1, 2, 3, 4, 5, 6, 3]);
        u.extend(units("라"));
        assert_eq!(hwp5_body(&para(0, &u)), "가\t나다라\n");
        // line break (10), non-breaking (30) and fixed-width (31) spaces
        let mut u = units("홍");
        u.push(31);
        u.extend(units("길동"));
        u.push(10);
        u.extend(units("둘"));
        u.push(30);
        u.extend(units("째"));
        assert_eq!(hwp5_body(&para(0, &u)), "홍 길동\n둘 째\n");
    }

    #[test]
    fn hwp5_table_rows_close() {
        let doc = [
            text(0, "앞"), rec(71, 1, b" lbt"), table(),
            cell(0), rec(66, 2, &[0; 22]), text(3, "가"), cell(0), text(3, "나"),
            cell(1), text(3, "다"), cell(1), text(3, "라"),
            rec(66, 0, &[0; 22]), text(1, "뒤"),
        ].concat();
        let out = hwp5_body(&doc);
        assert!(out.contains("\n| 가 | 나 |\n| 다 | 라 |\n"), "{out:?}");
        assert!(out.ends_with("\n뒤\n"), "{out:?}");
        let rows: Vec<Vec<String>> = out.lines().filter(|l| l.starts_with("| ")).map(table_cells).collect();
        assert_eq!(rows, vec![cells_text(&["가", "나"]), cells_text(&["다", "라"])]);
    }

    #[test]
    fn hwp5_cell_contents() {
        let mut u = units("하");
        u.push(10);
        u.extend(units("나"));
        u.extend([9, 0, 0, 0, 0, 0, 0, 9]);
        u.extend(units("둘"));
        let doc = [
            table(),
            cell(0), cell(0), text(3, " 한"), text(3, "a|b"),
            cell(1), para(3, &u), cell(1),
        ].concat();
        let out = hwp5_body(&doc);
        assert!(out.ends_with("|  | 한 a\\|b |\n| 하 나 둘 |  |\n"), "{out:?}");
        let rows: Vec<Vec<String>> = out.lines().filter(|l| l.starts_with("| ")).map(table_cells).collect();
        assert_eq!(rows, vec![cells_text(&["", "한 a|b"]), cells_text(&["하 나 둘", ""])]);
    }

    #[test]
    fn hwp5_table_at_end_and_long_record() {
        // a section that ends inside a table still closes its last row
        let sec = [table(), cell(0), text(3, "가")].concat();
        let joined = hwp5_body(&sec) + &hwp5_body(&text(0, "다음"));
        assert!(joined.ends_with("| 가 |\n다음\n"), "{joined:?}");
        // records of 4095 bytes or more carry their size in the next 4 bytes
        let long = "가".repeat(3000);
        let out = hwp5_body(&[text(0, &long), text(0, "끝")].concat());
        assert_eq!(out, format!("{long}\n끝\n"));
    }

    #[test]
    fn hwp5_truncated_records_stop() {
        let good = [text(0, "가"), text(0, "나")].concat();
        assert_eq!(hwp5_body(&good[..good.len() - 1]), "가\n");
        assert_eq!(hwp5_body(&[&good[..], &[1, 2]].concat()), "가\n나\n");
        let ext = (67u32 | 0xfff << 20).to_le_bytes();
        assert_eq!(hwp5_body(&[&good[..], &ext[..], &[9]].concat()), "가\n나\n");
        // any cut of a table document: no panic, every row line closed
        let doc = [text(0, "앞"), table(), cell(0), text(3, "가"), cell(0), text(3, "나"), cell(1), text(3, "다"), text(0, "뒤")].concat();
        for n in 0..=doc.len() {
            let out = hwp5_body(&doc[..n]);
            assert!(out.lines().filter(|l| l.starts_with("| ")).all(|l| l.ends_with(" |")), "{n}: {out:?}");
        }
    }

    #[test]
    fn hwp5_nested_table_closes_outer_row() {
        let doc = [
            table(), cell(0), text(3, "가"),
            rec(77, 4, &[0; 8]), rec(72, 4, &[0; 34]), text(5, "안"),
            cell(0), text(3, "나"), text(0, "뒤"),
        ].concat();
        let out = hwp5_body(&doc);
        assert!(out.contains("| 가 |\n"), "{out:?}");
        assert!(out.lines().filter(|l| l.starts_with("| ")).all(|l| l.ends_with(" |")), "{out:?}");
    }

    #[test]
    fn hwpx_spaces_and_cell_breaks() {
        let x = "<hp:p><hp:t>홍<hp:nbSpace/>길<hp:fwSpace/>동</hp:t></hp:p><hp:tbl><hp:tr><hp:tc><hp:p><hp:t>가<hp:lineBreak/>나<hp:nbSpace/>다</hp:t></hp:p></hp:tc><hp:tc><hp:p><hp:t>a|b</hp:t></hp:p></hp:tc></hp:tr></hp:tbl>";
        let out = hwpx_body(x);
        assert!(out.contains("홍 길 동\n"), "{out:?}");
        let rows: Vec<Vec<String>> = out.lines().filter(|l| l.starts_with("| ")).map(table_cells).collect();
        assert_eq!(rows, vec![cells_text(&["가 나 다", "a|b"])]);
    }

    fn hp(t: &str) -> String { format!("<hp:p><hp:run><hp:t>{t}</hp:t></hp:run></hp:p>") }
    // a note where it stands in its paragraph: between two pieces of text
    fn note(kind: &str, inside: &str) -> String {
        format!(r#"</hp:t><hp:ctrl><hp:{kind} number="1"><hp:subList>{inside}</hp:subList></hp:{kind}></hp:ctrl><hp:t>"#)
    }
    fn hp_table(cells: &[&str]) -> String {
        let cells: String = cells.iter().map(|c| format!("<hp:tc><hp:subList>{c}</hp:subList></hp:tc>")).collect();
        format!("<hp:tbl><hp:tr>{cells}</hp:tr></hp:tbl>")
    }

    #[test]
    fn hwpx_notes_follow_their_paragraph() {
        let (one, two) = (note("footNote", &hp("하나")), note("endNote", &(hp("둘<hp:tab/>a<hp:lineBreak/>b<hp:nbSpace/>c") + &hp("셋"))));
        let body = |t: &str| hwpx_body(&(hp(t) + &hp("뒤")));
        assert_eq!(body(&format!("계약 금액은 {one}천만 원")), "계약 금액은 천만 원\n하나\n뒤\n");
        assert_eq!(body(&format!("가{one}나{two}다")), "가나다\n하나\n둘\ta\nb c\n셋\n뒤\n");
        assert_eq!(body("가</hp:t><hp:footNote/><hp:t>나"), "가나\n뒤\n");
        // in a cell: the row stays one line, and the next cell is its own
        let cell = hp(&format!("가{one}나")) + &hp("다");
        assert_eq!(hwpx_body(&hp_table(&[&cell, &hp("라")])), "\n| 가나 하나 다 | 라 |\n\n");
        // a table in a note: its words only, the table around the note untouched
        let inner = note("footNote", &format!("<hp:p>{}</hp:p>", hp_table(&[&hp("1"), &hp("2")])));
        assert_eq!(body(&format!("가{inner}나")), "가나\n1\n2\n\n뒤\n");
        let rows = hwpx_body(&hp_table(&[&hp("앞"), &hp(&format!("가{inner}나")), &hp("끝")]));
        assert_eq!(rows.lines().filter(|l| l.starts_with("| ")).map(table_cells).collect::<Vec<_>>(), vec![cells_text(&["앞", "가나 1 2", "끝"])]);
        // a note and a table in one paragraph: the note goes before the table, not into its first cell
        let x = format!("<hp:p><hp:t>가{one}</hp:t>{}</hp:p>", hp_table(&[&hp("칸")]));
        assert_eq!(hwpx_body(&x), "가\n하나\n| 칸 |\n\n\n");
        let nested = format!("<hp:p><hp:t>가{one}</hp:t>{}</hp:p>", hp_table(&[&hp("칸")]));
        assert_eq!(hwpx_body(&hp_table(&[&nested])), "\n| 가 하나 칸 |\n\n");
    }

    #[test]
    fn hwpx_broken_notes_keep_their_words() {
        assert_eq!(hwpx_body("<hp:p><hp:t>가</hp:t><hp:footNote><hp:p><hp:t>하나</hp:t></hp:p><hp:t>나</hp:t></hp:p>"), "가\n하나\n나\n");
        assert_eq!(hwpx_body(&format!("</hp:footNote>{}", hp("가"))), "가\n");
        // the cell's paragraph never closes
        let open = format!("<hp:t>가{}</hp:t>", note("footNote", &hp("하나")));
        assert_eq!(hwpx_body(&hp_table(&[&open, &hp("나")])), "\n| 가 하나 | 나 |\n\n");
        let text = format!("가{}나", note("footNote", &(hp("하나") + &hp_table(&[&hp("둘")]))));
        let x = hp(&text) + &hp_table(&[&hp(&text), &hp("다")]) + &hp("뒤");
        for n in (0..=x.len()).filter(|&n| x.is_char_boundary(n)) {
            hwpx_body(&x[n..]);
            let out = hwpx_body(&x[..n]);
            assert!(out.lines().filter(|l| l.starts_with("| ")).all(|l| l.ends_with(" |")), "{n}: {out:?}");
        }
    }

    // The same document saved as HWP and as HWPX compares as equal (blank lines round a table aside).
    #[test]
    fn notes_same_in_hwp_and_hwpx() {
        // note control 17: 8 units inside the text; its list and words come deeper, after the paragraph
        let with_note = |level: u32, a: &str, b: &str, words: &str| {
            let u = [units(a), vec![17, 0x2020, 0x666e, 0, 0, 0, 0, 17], units(b)].concat();
            [para(level, &u), rec(71, level + 1, b"  nf"), rec(72, level + 2, &[0; 34]), text(level + 3, words)].concat()
        };
        let hwp = [with_note(0, "금액은 ", "천만 원", "부가세 별도"), table(), cell(0), with_note(3, "가", "나", "칸 각주"), cell(0), text(3, "다"), text(0, "뒤")].concat();
        let x = hp(&format!("금액은 {}천만 원", note("footNote", &hp("부가세 별도"))))
            + &hp_table(&[&hp(&format!("가{}나", note("footNote", &hp("칸 각주")))), &hp("다")])
            + &hp("뒤");
        let lines = |t: String| t.lines().filter(|l| !l.is_empty()).map(String::from).collect::<Vec<_>>();
        assert_eq!(lines(hwp5_body(&hwp)), ["금액은 천만 원", "부가세 별도", "| 가나 칸 각주 | 다 |", "뒤"]);
        assert_eq!(lines(hwpx_body(&x)), lines(hwp5_body(&hwp)));
    }

    // The EQEDIT record of an equation: attributes, the script's length and the script, then its size, colour and font.
    fn eqedit(level: u32, script: &str) -> Vec<u8> {
        let u = units(script);
        let mut b = vec![0; 4];
        b.extend((u.len() as u16).to_le_bytes());
        b.extend(u.iter().flat_map(|c| c.to_le_bytes()));
        b.extend([0xe8, 3, 0, 0, 0, 0, 0, 0, 0x56, 0, 0, 0, 4, 0, b'f', 0, b'o', 0, b'n', 0, b't', 0]);
        rec(88, level, &b)
    }
    // an equation where it stands in its paragraph's text, in HWPX
    fn equation(script: &str) -> String {
        format!(r#"</hp:t><hp:equation version="Equation Version 60"><hp:shapeComment>수식입니다.</hp:shapeComment><hp:script>{script}</hp:script></hp:equation><hp:t>"#)
    }

    // Equations follow their paragraph, a line each, and read the same from HWP and HWPX.
    #[test]
    fn equations_same_in_hwp_and_hwpx() {
        let ctrl = |code: u16| vec![code, 0, 0, 0, 0, 0, 0, code];
        // equations are control 11, notes 17
        let with = |level: u32, codes: &[u16], a: &str, b: &str| para(level, &[units(a), codes.iter().flat_map(|&c| ctrl(c)).collect(), units(b)].concat());
        let hwp = [
            with(0, &[11, 11], "값은 ", "이다"), rec(71, 1, b"deqe"), eqedit(2, "1 over 2"), rec(71, 1, b"deqe"), eqedit(2, "x^2\r\n<\t3"),
            text(0, "다음"),
            table(), cell(0), with(3, &[11], "가", "나"), rec(71, 4, b"deqe"), eqedit(5, "a\nover b"), eqedit(5, "|c|"), cell(0), text(3, "다"),
            rec(66, 0, &[0; 22]), with(1, &[17], "본", "문"), rec(71, 1, b"  nf"), rec(72, 2, &[0; 34]), with(3, &[11], "각", "주"), eqedit(5, "3 over 4"),
            text(0, "뒤"),
        ].concat();
        let x = hp(&format!("값은 {}{}이다", equation("1 over 2"), equation("x^2\r\n&lt;\t3")))
            + &hp("다음")
            + &hp_table(&[&hp(&format!("가{}{}나", equation("a\nover b"), equation("|c|"))), &hp("다")])
            + &hp(&format!("본{}문", note("footNote", &hp(&format!("각{}주", equation("3 over 4"))))))
            + &hp("뒤");
        let lines = |t: String| t.lines().filter(|l| !l.is_empty()).map(String::from).collect::<Vec<_>>();
        let want = ["값은 이다", "1 over 2", "x^2 < 3", "다음", "| 가나 a over b \\|c\\| | 다 |", "본문", "각주", "3 over 4", "뒤"];
        assert_eq!(lines(hwp5_body(&hwp)), want);
        assert_eq!(lines(hwpx_body(&x)), want);
        // no words: no line
        assert_eq!(hwpx_body(&hp(&format!("가<hp:script/>{}나", equation(" ")))), "가나\n");
        assert_eq!(hwp5_body(&[text(0, "가"), eqedit(2, " ")].concat()), "가\n");
        // shorter than its length says, or without one
        assert_eq!(hwp5_body(&[text(0, "가"), rec(88, 2, &[0, 0, 0, 0, 9, 0, b'x', 0, b'y'])].concat()), "가\nx\n");
        assert_eq!(hwp5_body(&[text(0, "가"), rec(88, 2, &[0, 0, 0, 0, 9])].concat()), "가\n");
        // cut anywhere: no panic
        for n in 0..=hwp.len() {
            hwp5_body(&hwp[..n]);
        }
        for n in (0..=x.len()).filter(|&n| x.is_char_boundary(n)) {
            hwpx_body(&x[n..]);
            hwpx_body(&x[..n]);
        }
    }

    // Hangul's optional hyphen (Hancom writes "hypen") shows only where a line breaks: it stays out of the text.
    #[test]
    fn optional_hyphens_stay_out() {
        let u = [units("가"), vec![24], units("나-다")].concat();
        assert_eq!(hwp5_body(&para(0, &u)), "가나-다\n");
        assert_eq!(hwpx_body(&hp("가<hp:hypen/>나<hp:hyphen/>-다")), "가나-다\n");
    }

    #[test]
    fn table_cells_split() {
        assert_eq!(table_cells("| a | b |"), cells_text(&["a", "b"]));
        assert_eq!(table_cells("| a | b |  "), cells_text(&["a", "b"]));
        // cut short: no closing bar, and no stray bar on the first cell
        assert_eq!(table_cells("| 다 | 라"), cells_text(&["다", "라"]));
        assert_eq!(table_cells("|  | b |"), cells_text(&["", "b"]));
        assert_eq!(table_cells("| a |  |"), cells_text(&["a", ""]));
        assert_eq!(table_cells("| a\\|b | c |"), cells_text(&["a|b", "c"]));
    }
}

#[cfg(test)]
mod xml_table_tests {
    fn words(x: &str) -> String {
        super::xml_text(x, &["w:t", "a:t", "text:p"], &["w:p", "a:p", "text:p"], &["w:tab"], &["w:br"], &["mc:Fallback"])
    }
    fn p(t: &str) -> String { format!("<w:p><w:r><w:t>{t}</w:t></w:r></w:p>") }
    fn row(cells: &[&str]) -> String {
        let cells: String = cells.iter().map(|c| format!(r#"<w:tc><w:tcPr><w:tcW w:w="9"/></w:tcPr>{c}</w:tc>"#)).collect();
        format!("<w:tr><w:trPr><w:trHeight/></w:trPr>{cells}</w:tr>")
    }
    fn tbl(rows: &[String]) -> String { format!("<w:tbl>{}</w:tbl>", rows.concat()) }

    #[test]
    fn rows_are_lines() {
        let none = "<w:p/>";
        let empty = "<w:p><w:pPr/></w:p>"; // what a vertically merged cell holds
        let x = [p("앞"), tbl(&[row(&[&p("이름"), &p(" 직책 "), &p("전화")]), row(&[empty, &p("부장"), none]), row(&[none, empty])]), p("뒤")].concat();
        assert_eq!(words(&x), "앞\n이름\t직책\t전화\n\t부장\t\n\t\n뒤\n");
        // blank paragraphs round a cell's one line don't count
        assert_eq!(words(&tbl(&[row(&[&(p("가") + empty), &(empty.to_string() + &p("나"))])])), "가\t나\n");
        let a = r#"<a:tbl><a:tr h="1"><a:tc><a:txBody><a:p><a:r><a:t>A</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc hMerge="1"><a:txBody><a:p><a:endParaRPr/></a:p></a:txBody></a:tc><a:tc><a:txBody><a:p><a:r><a:t>B</a:t></a:r></a:p></a:txBody></a:tc></a:tr></a:tbl>"#;
        assert_eq!(words(a), "A\t\tB\n");
        let o = r#"<table:table-row><table:table-cell table:number-columns-spanned="2"><text:p>합</text:p></table:table-cell><table:covered-table-cell/><table:table-cell><text:p>3</text:p></table:table-cell></table:table-row>"#;
        assert_eq!(words(o), "합\t\t3\n");
    }

    #[test]
    fn other_rows_stay() {
        // several paragraphs or a line break in a cell: a line for each, as before; the next row joins again
        let two = p("가") + &p("나");
        let x = tbl(&[row(&[&two, &p("다")]), row(&[&p("라"), "<w:p><w:t>마</w:t><w:br/><w:t>바</w:t></w:p>"]), row(&[&p("사"), &p("아")])]);
        assert_eq!(words(&x), "가\n나\n다\n라\n마\n바\n사\t아\n");
        // a table in a cell: its own rows only, whatever cells follow it
        let inner = tbl(&[row(&[&p("1"), &p("2")]), row(&[&p("3"), &p("4")])]) + "<w:p></w:p>";
        let x = tbl(&[row(&[&p("밖"), &inner, &p("끝")]), row(&[&p("다"), &p("음")])]);
        assert_eq!(words(&x), "밖\n1\t2\n3\t4\n\n끝\n다\t음\n");
        // the copy in mc:Fallback leaves the row around it alone
        let copy = format!("<mc:Fallback>{}</mc:Fallback>", tbl(&[row(&[&p("x")])]));
        assert_eq!(words(&tbl(&[row(&[&(copy + &p("가")), &p("나")])])), "가\t나\n");
    }

    #[test]
    fn broken_tables_end() {
        assert_eq!(words(&format!("</w:tc></w:tr><w:tc>{}</w:tc><w:tr/></w:tr>", p("가"))), "가\n");
        assert_eq!(words(&format!("{}<w:tr></w:tr>", p("가"))), "가\n");
        let x = [p("앞"), tbl(&[row(&[&p("가"), &tbl(&[row(&[&p("나"), "<w:p/>"])])]), row(&[&p("다"), &p("라")])]), p("뒤")].concat();
        for n in (0..=x.len()).filter(|&n| x.is_char_boundary(n)) {
            words(&x[..n]);
            words(&x[n..]);
        }
    }
}

/// "AB12" -> column 27 (zero-based), row 11.
pub(crate) fn cell_ref(r: &str) -> Option<(usize, usize)> {
    let letters = r.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    // a made-up reference with too many letters overflows: no cell, not a wrong one
    let col = r[..letters].chars().try_fold(0usize, |a, c| a.checked_mul(26)?.checked_add(c.to_ascii_uppercase() as usize - 'A' as usize + 1))?;
    let row: usize = r[letters..].parse().ok()?;
    (col > 0 && row > 0).then(|| (col - 1, row - 1))
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    let end = tag[at..].find('"')?;
    Some(&tag[at..at + end])
}

/// The tags of some XML in order: where its '<' is, what lies between that and '>', where the text after it starts.
/// A comment is one tag up to its "-->", whatever '>' or tags it holds.
fn tags(xml: &str) -> impl Iterator<Item = (usize, &str, usize)> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let i = at + xml[at..].find('<')?;
        let j = if xml[i + 1..].starts_with("!--") {
            i + 4 + xml[i + 4..].find("-->")? + 2
        } else {
            i + 1 + xml[i + 1..].find('>')?
        };
        at = j + 1;
        Some((i, &xml[i + 1..j], j + 1))
    })
}

/// A tag's name without its namespace prefix ("x:row" -> "row", as the OpenXML SDK writes them; "rowBreaks" stays
/// itself), whether it closes ("</c>") and whether it is empty ("<c/>").
fn tag_name(tag: &str) -> (&str, bool, bool) {
    let name = full_name(tag);
    (name.rsplit(':').next().unwrap_or(name), tag.starts_with('/'), tag.trim_end().ends_with('/'))
}

/// A tag's name with its prefix ("/table:table-row" -> "table:table-row").
fn full_name(tag: &str) -> &str {
    tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("")
}

/// Whether some XML holds a `name` element with something in it (prefix ignored).
fn has_el(xml: &str, name: &str) -> bool {
    tags(xml).any(|(_, tag, _)| matches!(tag_name(tag), (n, false, false) if n == name))
}

/// The text inside every `name` element of some XML (prefix ignored), joined: a string's runs. Not what is in an
/// rPh: how a Japanese word was typed, which Excel keeps beside it and doesn't show.
fn el_text(xml: &str, name: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    let mut reading = 0usize;
    let mut from = 0;
    for (i, tag, after) in tags(xml) {
        if depth > 0 && reading == 0 {
            out.push_str(&unescape(&xml[from..i]));
        }
        from = after;
        let (n, close, empty) = tag_name(tag);
        if n == "rPh" && !empty {
            reading = if close { reading.saturating_sub(1) } else { reading + 1 };
        } else if n == name && !empty && reading == 0 {
            depth = if close { depth.saturating_sub(1) } else { depth + 1 };
        }
    }
    out
}

/// A workbook string as Excel shows it. What XML can't hold is written _xHHHH_ in it ("_x000D_": a line break's CR),
/// and a "_x000D_" that was typed is "_x005F_x000D_". Read once, left to right; anything not exactly that shape, or
/// no character (half a surrogate pair), stays as it is. CR LF and CR become LF, other escaped control characters go.
fn xstring(s: String) -> String {
    if !s.contains("_x") {
        return s;
    }
    let s = s.replace("\r\n", "\n"); // the file's own line ends: a _x000D_ before one is not a second line
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(i) = rest.find("_x") {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // bytes, not a str slice: a Hangul letter may lie across its end
        let hex = rest.as_bytes().get(2..7).and_then(|b| b.strip_suffix(b"_")).filter(|h| h.iter().all(u8::is_ascii_hexdigit));
        let c = hex.and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32);
        if let Some(c) = c {
            if !c.is_control() || matches!(c, '\t' | '\n' | '\r') {
                out.push(c);
            }
            rest = &rest[7..];
        } else {
            out.push_str("_x");
            rest = &rest[2..];
        }
    }
    out.push_str(rest);
    out.replace("\r\n", "\n").replace('\r', "\n")
}

/// sharedStrings.xml: each <si>'s text, runs joined; an empty <si/> keeps its place.
pub(crate) fn xlsx_strings(xml: &str) -> Vec<String> {
    el_strings(xml, "si", "t")
}

// The text of each `item` element: what its `text` elements hold, joined.
fn el_strings(xml: &str, item: &str, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut open = None;
    for (i, tag, after) in tags(xml) {
        let (name, close, empty) = tag_name(tag);
        if name != item {
            continue;
        }
        if let Some(from) = open.take() {
            out.push(xstring(el_text(&xml[from..i], text)));
        }
        if !close {
            if empty { out.push(String::new()) } else { open = Some(after) }
        }
    }
    if let Some(from) = open {
        out.push(xstring(el_text(&xml[from..], text)));
    }
    out
}

/// The words a workbook keeps outside its cells, from the part `name`: notes, threaded comments, and what was typed
/// into text boxes, charts and SmartArt. Any other part gives nothing and isn't read.
pub(crate) fn xlsx_extra(name: &str, read: impl FnOnce() -> String) -> Vec<String> {
    let name = name.to_ascii_lowercase();
    let within = |dirs: &[&str]| dirs.iter().any(|d| name.starts_with(d));
    let mut out = if !name.ends_with(".xml") {
        return Vec::new(); // .rels, and the .vml that only draws the notes' boxes
    } else if within(&["xl/comments"]) {
        // A threaded comment is saved as a note too, for older Excel, under a notice in the writer's language: known by
        // the notice's link. shortcut: not checked against real Excel files; a notice without the link is found as a note
        let mut notes = el_strings(&read(), "comment", "t");
        notes.retain(|t| !t.contains("linkid=870924"));
        notes
    } else if within(&["xl/threadedcomments/"]) {
        el_strings(&read(), "threadedComment", "text")
    } else if within(&["xl/drawings/", "xl/charts/", "xl/diagrams/data"]) {
        // not xl/diagrams/drawing*.xml, a copy of the SmartArt's words
        let text = xml_text(&read(), &["a:t"], &["a:p"], &[], &["a:br"], &["mc:Fallback", "a:tabLst"]);
        text.lines().map(String::from).collect()
    } else {
        return Vec::new();
    };
    out.retain(|t| !t.trim().is_empty());
    out
}

/// A .rels file's links: Id -> its Relationship tag.
fn rel_links(rels: &str) -> std::collections::HashMap<&str, &str> {
    let mut links = std::collections::HashMap::new();
    for (_, tag, _) in tags(rels) {
        if tag_name(tag).0 == "Relationship" {
            if let Some(id) = attr(tag, "Id") {
                links.insert(id, tag);
            }
        }
    }
    links
}

/// The worksheets a workbook shows, in tab order: (path in the ZIP, name), without hidden sheets and chart sheets.
/// `rels` is workbook.xml.rels. None: no sheets listed, or one of them has no link to its file.
pub(crate) fn xlsx_sheets(workbook: &str, rels: &str) -> Option<Vec<(String, String)>> {
    let links = rel_links(rels);
    let mut listed = false;
    let mut out = Vec::new();
    for (_, tag, _) in tags(workbook) {
        let (el, close, _) = tag_name(tag);
        if el != "sheet" || close {
            continue;
        }
        listed = true;
        if matches!(attr(tag, "state"), Some("hidden" | "veryHidden")) {
            continue;
        }
        let link = *links.get(attr(tag, "r:id")?)?;
        // the type tells, not the path: strict files have another address before the same ending
        if !attr(link, "Type")?.ends_with("/worksheet") || attr(link, "TargetMode") == Some("External") {
            continue;
        }
        let target = unescape(attr(link, "Target")?);
        let path = target.strip_prefix('/').map_or_else(|| format!("xl/{target}"), String::from);
        out.push((path, unescape(attr(tag, "name")?)));
    }
    listed.then_some(out)
}

/// A presentation's slides in the order they are shown (hidden ones too), as paths in the ZIP. `rels` is
/// presentation.xml.rels. None: no slides listed, or one of them doesn't lead to a slide of its own in the file.
pub(crate) fn pptx_slides(presentation: &str, rels: &str) -> Option<Vec<String>> {
    let links = rel_links(rels);
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut within = false;
    for (_, tag, _) in tags(presentation) {
        match tag_name(tag) {
            // the first list only: sections repeat it further down (p14:sldIdLst), without links
            ("sldIdLst", close, empty) => {
                if close || empty {
                    return (!out.is_empty()).then_some(out);
                }
                within = true;
            }
            ("sldId", false, _) if within => {
                let link = *links.get(attr(tag, "r:id")?)?;
                if !attr(link, "Type")?.ends_with("/slide") || attr(link, "TargetMode") == Some("External") {
                    return None;
                }
                let target = unescape(attr(link, "Target")?);
                let path = target.strip_prefix('/').map_or_else(|| format!("ppt/{target}"), String::from);
                if !seen.insert(path.clone()) {
                    return None;
                }
                out.push(path);
            }
            _ => {}
        }
    }
    None
}

/// A link's Target as a path in the ZIP, `dir` being the folder of the part it is in; None: above the ZIP's root.
fn rel_path(target: &str, dir: &str) -> Option<String> {
    let target = unescape(target);
    let mut path: Vec<&str> = if target.starts_with('/') { Vec::new() } else { dir.split('/').collect() };
    for step in target.split('/') {
        match step {
            "" | "." => {}
            ".." => _ = path.pop()?,
            _ => path.push(step),
        }
    }
    Some(path.join("/"))
}

/// The speaker notes a slide's .rels links to (the first, as a slide has one), as a path in the ZIP. None: no notes;
/// Some(None): the link leads out of the file. `dir` is the slide's folder.
pub(crate) fn notes_part(rels: &str, dir: &str) -> Option<Option<String>> {
    // by the type, as strict files have another address before the same ending
    let is_notes = |tag: &str| tag_name(tag).0 == "Relationship" && attr(tag, "Type").is_some_and(|t| t.ends_with("/notesSlide"));
    let (_, link, _) = tags(rels).find(|(_, tag, _)| is_notes(tag))?;
    let inside = attr(link, "TargetMode") != Some("External");
    Some(attr(link, "Target").filter(|_| inside).and_then(|t| rel_path(t, dir)))
}

/// A notes page without its page number, date, header and footer: with the number in it, a slide only moved would
/// read as changed. A shape that isn't closed stays.
pub(crate) fn notes_own(xml: &str) -> String {
    let mut out = String::new();
    let mut kept = 0; // copied up to here
    let mut shape = None; // where the open shape starts, and whether it is one of those
    for (i, tag, after) in tags(xml) {
        match tag_name(tag) {
            ("sp", false, false) => shape = Some((i, false)),
            ("ph", false, _) if matches!(attr(tag, "type"), Some("sldNum" | "dt" | "hdr" | "ftr")) => {
                shape = shape.map(|(from, _)| (from, true));
            }
            ("sp", true, _) => {
                if let Some((from, true)) = shape.take() {
                    out += &xml[kept..from];
                    kept = after;
                }
            }
            _ => {}
        }
    }
    out + &xml[kept..]
}

/// A Word header or footer without the words its fields stored for the page number, page count, date, time and file
/// name: with those in it, a version only longer or saved under another name would read as changed. The tags stay, as
/// xml_text counts them. A field of another kind, or one that isn't closed, stays whole.
pub(crate) fn no_auto_fields(xml: &str) -> String {
    const AUTO: [&str; 7] = ["PAGE", "NUMPAGES", "SECTIONPAGES", "DATE", "TIME", "SAVEDATE", "FILENAME"];
    // the whole first word: PAGEREF is another field
    let auto = |code: &str| {
        let word = code.split(|c: char| c.is_whitespace() || c == '\\').find(|w| !w.is_empty()).unwrap_or("");
        AUTO.iter().any(|a| word.eq_ignore_ascii_case(a))
    };
    // the open fields: whether a w:fldSimple, the instruction so far, where the result starts
    let mut open: Vec<(bool, String, Option<usize>)> = Vec::new();
    let mut words: Vec<(usize, usize)> = Vec::new(); // the text in each w:t
    let mut cut: Vec<(usize, usize)> = Vec::new(); // results to empty, in order, none inside another
    let (mut inside, mut from) = ("", 0);
    for (i, tag, after) in tags(xml) {
        match (inside, open.last_mut()) {
            ("w:t", _) => words.push((from, i)),
            ("w:instrText", Some((_, code, None))) => code.push_str(&xml[from..i]),
            _ => {}
        }
        from = after;
        let (_, close, empty) = tag_name(tag);
        let mut ended = None; // the kind of field that ends here
        match (full_name(tag), close) {
            (name @ ("w:t" | "w:instrText"), _) => inside = if close || empty { "" } else { name },
            ("w:fldSimple", false) if !empty => open.push((true, attr(tag, "w:instr").unwrap_or("").to_string(), Some(after))),
            ("w:fldSimple", true) => ended = Some(true),
            ("w:fldChar", false) => match (attr(tag, "w:fldCharType"), open.last_mut()) {
                (Some("begin"), _) => open.push((false, String::new(), None)),
                (Some("separate"), Some((false, _, start))) => *start = Some(after),
                (Some("end"), _) => ended = Some(false),
                _ => {}
            },
            _ => {}
        }
        if ended.is_none() || open.last().map(|f| f.0) != ended {
            continue;
        }
        if let Some((_, _, Some(start))) = open.pop().filter(|f| auto(&f.1)) {
            while cut.last().is_some_and(|c| c.0 >= start) {
                cut.pop();
            }
            cut.push((start, i));
        }
    }
    let mut out = String::new();
    let mut kept = 0; // copied up to here
    let mut cut = cut.into_iter().peekable();
    for (a, b) in words {
        while cut.next_if(|c| c.1 <= a).is_some() {}
        if cut.peek().is_some_and(|c| c.0 <= a) {
            out += &xml[kept..a];
            kept = b;
        }
    }
    out + &xml[kept..]
}

/// The files holding the words of the SmartArt in a slide or a Word body, in its order and each once, as paths in the
/// ZIP; and whether the file of one couldn't be told. `rels` is that part's .rels, `dir` its folder ("ppt/slides").
pub(crate) fn diagram_parts(xml: &str, rels: &str, dir: &str) -> (Vec<String>, bool) {
    let links = rel_links(rels);
    let path_of = |tag: &str| {
        let link = *links.get(attr(tag, "r:dm")?)?;
        // by the type, as strict files have another address before the same ending
        if !attr(link, "Type")?.ends_with("/diagramData") || attr(link, "TargetMode") == Some("External") {
            return None;
        }
        rel_path(attr(link, "Target")?, dir)
    };
    let mut out = Vec::new();
    let mut unsure = false;
    for (_, tag, _) in tags(xml) {
        if !matches!(tag_name(tag), ("relIds", false, _)) {
            continue;
        }
        match path_of(tag) {
            Some(path) if out.contains(&path) => {}
            Some(path) => out.push(path),
            None => unsure = true,
        }
    }
    (out, unsure)
}

/// What a cell's number format shows of the serial number Excel keeps a date or time as; all false: a plain number.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct DateFmt {
    date: bool,
    time: bool,
    secs: bool,
    elapsed: bool,  // [h]:mm, hours past 24
    by_value: bool, // a date, a time or both, depending on the language: the value tells
}

/// How a cell's number format writes a plain number. Currency signs, units and colours are not kept.
#[derive(Clone, Copy, PartialEq, Debug)]
struct NumFmt {
    percent: bool,
    group: bool,    // 1,234
    int_min: usize, // digits before the point, filled up with zeros
    dec_min: usize,
    dec_max: usize,
}

/// A workbook's cell formats by a cell's `s` number, and whether its days count from 1904.
#[derive(Default)]
pub(crate) struct XlsxFormats {
    cells: Vec<DateFmt>,
    nums: Vec<Option<NumFmt>>, // alongside cells; None: the number as stored
    date1904: bool,
}

/// styles.xml's <cellXfs> (what `s` counts; not <cellStyleXfs>) and workbook.xml's date1904.
pub(crate) fn xlsx_formats(styles: &str, workbook: &str) -> XlsxFormats {
    let mut custom = std::collections::HashMap::new();
    let (mut cells, mut nums) = (Vec::new(), Vec::new());
    let mut within = "";
    for (_, tag, _) in tags(styles) {
        let (name, close, empty) = tag_name(tag);
        let id = || attr(tag, "numFmtId").and_then(|n| n.trim().parse::<u32>().ok());
        match name {
            "numFmts" | "cellXfs" => within = if close || empty { "" } else { name },
            // only those in <numFmts>: <dxfs> (conditional formats) reuses the same numbers
            "numFmt" if within == "numFmts" && !close => {
                if let (Some(id), Some(code)) = (id(), attr(tag, "formatCode")) {
                    let code = unescape(code);
                    custom.insert(id, (code_fmt(&code), num_fmt(&code)));
                }
            }
            "xf" if within == "cellXfs" && !close => {
                let id = id().unwrap_or(0);
                let (date, num) = custom.get(&id).copied().unwrap_or_else(|| (builtin_fmt(id), builtin_num(id)));
                cells.push(date);
                nums.push(num);
            }
            _ => {}
        }
    }
    let date1904 = tags(workbook).any(|(_, tag, _)| tag_name(tag).0 == "workbookPr" && matches!(attr(tag, "date1904"), Some("1" | "true")));
    XlsxFormats { cells, nums, date1904 }
}

fn builtin_fmt(id: u32) -> DateFmt {
    DateFmt {
        date: matches!(id, 14..=17 | 22),
        time: matches!(id, 18..=22 | 45..=47),
        secs: matches!(id, 19 | 21 | 45..=47),
        elapsed: id == 46,
        by_value: matches!(id, 27..=36 | 50..=58),
    }
}

fn builtin_num(id: u32) -> Option<NumFmt> {
    num_fmt(match id {
        1 => "0",
        2 => "0.00",
        3 | 5 | 6 | 37 | 38 | 41 | 42 => "#,##0",
        4 | 7 | 8 | 39 | 40 | 43 | 44 => "#,##0.00",
        9 => "0%",
        10 => "0.00%",
        _ => return None,
    })
}

/// A format code's first section in lower case, with a NUL for each literal text, padding, colour and locale, and
/// a '[' for any other bracket (a condition, other numerals); and whether it has elapsed time, whose letters stay.
fn code_marks(code: &str) -> (String, bool) {
    let mut plain = String::new();
    let mut elapsed = false;
    let mut it = code.chars().map(|c| c.to_ascii_lowercase());
    while let Some(c) = it.next() {
        match c {
            ';' => break,
            '"' => {
                it.by_ref().find(|&c| c == '"');
                plain.push('\0');
            }
            '\\' | '_' | '*' => {
                it.next();
                plain.push('\0');
            }
            '[' => {
                let inner: String = it.by_ref().take_while(|&c| c != ']').collect();
                if !inner.is_empty() && ['h', 'm', 's'].iter().any(|&u| inner.chars().all(|c| c == u)) {
                    elapsed = true;
                    plain.push_str(&inner);
                } else {
                    let colour = matches!(inner.as_str(), "black" | "blue" | "cyan" | "green" | "magenta" | "red" | "white" | "yellow");
                    plain.push(if colour || inner.starts_with('$') || inner.starts_with("color") { '\0' } else { '[' });
                }
            }
            c => plain.push(c),
        }
    }
    (plain, elapsed)
}

/// What a custom format code shows of a date or time.
fn code_fmt(code: &str) -> DateFmt {
    let (plain, elapsed) = code_marks(code);
    let plain = plain.replace("am/pm", "").replace("a/p", ""); // their m is no month
    let secs = plain.contains('s');
    let time = elapsed || secs || plain.contains('h');
    // m is minutes next to hours or seconds, months otherwise
    let date = plain.contains(['y', 'd']) || (!time && plain.contains('m'));
    DateFmt { date, time, secs, elapsed: elapsed && !date, by_value: false }
}

/// How a custom format code writes a number. None when not sure: General, exponents, fractions, conditions,
/// thousands left out ("0,"), text between the digits.
fn num_fmt(code: &str) -> Option<NumFmt> {
    let (plain, _) = code_marks(code);
    let around = |c: char| matches!(c, '\0' | ' ' | '\u{A0}' | '$' | '¢'..='¥' | '\u{20A0}'..='\u{20CF}' | '￥' | '￦');
    let all = plain.trim_matches(around);
    let bare = all.strip_suffix('%').or_else(|| all.strip_prefix('%'));
    let digits = bare.unwrap_or(all).trim_matches(around);
    let (int, dec) = digits.split_once('.').unwrap_or((digits, ""));
    let only = |s: &str, set: &str| s.chars().all(|c| set.contains(c));
    if int.len() + dec.len() == 0 || !only(int, "0#?,") || !only(dec, "0#?") || int.starts_with(',') || int.ends_with(',') {
        return None;
    }
    if int.len() > 40 || dec.len() > 20 {
        return None; // num_text's arithmetic holds up to here
    }
    Some(NumFmt {
        percent: bare.is_some(),
        group: int.contains(','),
        // a # after a 0 is a 0 too
        int_min: int.find('0').map_or(0, |i| int[i..].replace(',', "").len()),
        dec_min: dec.rfind('0').map_or(0, |i| i + 1),
        dec_max: dec.len(),
    })
}

/// A number as its format writes it, rounded half away from zero on the 15 digits Excel keeps, not on the double
/// (1.005 is a little less). None for what is no number and from 1e15 on.
fn num_text(v: &str, f: NumFmt) -> Option<String> {
    let x: f64 = v.trim().parse().ok()?;
    if !x.is_finite() || x.abs() >= 1e15 {
        return None;
    }
    let s = format!("{:.14e}", x.abs());
    let (m, e) = s.split_once('e')?;
    let m: u128 = m.replace('.', "").parse().ok()?;
    let ten = |k: usize| 10u128.pow(k as u32);
    // x is m * 10^(e - 14); n is x counted in units of its last shown place
    let shift = e.parse::<i32>().ok()? - 14 + f.dec_max as i32 + if f.percent { 2 } else { 0 };
    let n = match shift.unsigned_abs() as usize {
        k if shift >= 0 => m * ten(k),
        k if k > 15 => 0,
        k => (m + ten(k) / 2) / ten(k),
    };
    let (int, dec) = (n / ten(f.dec_max), n % ten(f.dec_max));
    let int = if int == 0 { String::new() } else { int.to_string() };
    let mut out = format!("{int:0>w$}", w = f.int_min);
    if f.group {
        out = crate::preview::group_commas(&out);
    }
    if x < 0.0 && n != 0 {
        out.insert(0, '-');
    }
    if f.dec_max > 0 {
        let dec = format!("{dec:0w$}", w = f.dec_max);
        out.push('.'); // also with nothing after it ("5." for 0.##), as in Excel
        out.push_str(&dec[..dec.trim_end_matches('0').len().max(f.dec_min)]);
    }
    if f.percent {
        out.push('%');
    }
    Some(out)
}

/// A date serial as "2026-11-28", "14:30", "2026-11-28 14:30" or, for elapsed time, "27:30"; ":ss" only when the
/// format has seconds. None for a plain number format and for values that are no date.
fn serial_text(v: &str, mut f: DateFmt, date1904: bool) -> Option<String> {
    const DAY: i64 = 86400;
    const END: i64 = 2_958_466; // the day after 9999-12-31
    let x: f64 = v.trim().parse().ok()?;
    if !(0.0..END as f64).contains(&x) {
        return None; // NaN and infinity too
    }
    if f.by_value {
        f.date = x >= 1.0 || x == 0.0;
        f.time = x.fract() != 0.0;
    }
    if !f.date && !f.time {
        return None;
    }
    let all = (x * DAY as f64).round() as i64;
    let (day, sec) = (all / DAY + if date1904 { 1462 } else { 0 }, all % DAY);
    let mut out = String::new();
    if f.date {
        if !(1..END).contains(&day) {
            return None;
        }
        let (y, m, d) = serial_date(day);
        out = format!("{y:04}-{m:02}-{d:02}");
    }
    if f.time {
        let t = if f.elapsed { all } else { sec };
        if f.date {
            out.push(' ');
        }
        out += &format!("{:02}:{:02}", t / 3600, t / 60 % 60);
        if f.secs {
            out += &format!(":{:02}", t % 60);
        }
    }
    Some(out)
}

/// Year, month and day of a serial day (1 = 1900-01-01), with the 1900-02-29 that Excel counts but never was.
fn serial_date(day: i64) -> (i64, i64, i64) {
    if day == 60 {
        return (1900, 2, 29);
    }
    // days since 0000-03-01, so a leap day ends its year; then the usual 400-year cycle
    let z = day + 693_899 + i64::from(day < 60);
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (era * 400 + yoe + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}

/// A cell's number as its format, number `k` of `formats`, writes it.
fn cell_number(v: &str, k: Option<usize>, formats: &XlsxFormats) -> String {
    let date = k.and_then(|k| formats.cells.get(k)).copied().unwrap_or_default();
    let num = k.and_then(|k| formats.nums.get(k)).copied().flatten();
    serial_text(v, date, formats.date1904).or_else(|| num_text(v, num?)).unwrap_or_else(|| tidy_number(v))
}

/// A worksheet as rows of cell text, at most `max_r` x `max_c`; shared strings looked up, inline strings read,
/// numbers shown as their date, time or number format writes them.
/// Also whether a cell with a value lies outside those limits (one only formatted is no loss).
/// Cell and row references are optional (some tools leave them out): such a cell goes right of the one before it,
/// such a row below the one before it, as Excel places them.
pub(crate) fn xlsx_rows(sheet: &str, strings: &[String], formats: &XlsxFormats, max_r: usize, max_c: usize) -> (Vec<Vec<String>>, bool) {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut more = false;
    let mut put = |at: Option<(usize, usize)>, tag: &str, body: &str| {
        // a reference that names no cell: no cell, not a wrong one
        let Some((col, row)) = at else { return };
        if row >= max_r || col >= max_c {
            more = more || has_el(body, "v") || has_el(body, "is");
            return;
        }
        let v = has_el(body, "v").then(|| el_text(body, "v"));
        let text = match attr(tag, "t") {
            // a cell shows a line at most: one huge shared string used by every cell must not be copied whole each time
            Some("s") => v.and_then(|v| v.trim().parse::<usize>().ok()).and_then(|k| strings.get(k)).map(|t| t.chars().take(CELL_MAX).collect()).unwrap_or_default(),
            Some("inlineStr") => xstring(el_text(body, "t")),
            Some("str") => v.map(xstring).unwrap_or_default(), // a formula's text, not a number to tidy
            Some("b") => match v.as_deref() {
                Some("1") => "TRUE".into(),
                _ => "FALSE".into(),
            },
            None | Some("n") => {
                // no s: format 0
                let k = attr(tag, "s").map_or(Some(0), |s| s.trim().parse::<usize>().ok());
                v.map(|v| cell_number(&v, k, formats)).unwrap_or_default()
            }
            _ => v.map(|v| tidy_number(&v)).unwrap_or_default(),
        };
        if text.is_empty() {
            return;
        }
        while rows.len() <= row {
            rows.push(Vec::new());
        }
        let r = &mut rows[row];
        while r.len() <= col {
            r.push(String::new());
        }
        r[col] = text;
    };
    let mut row: Option<usize> = None; // the row being read; none before the first
    let mut col = 0usize; // where a cell without a reference goes
    // the cell being read: its place, its tag, where its contents start. They end at its </c>, or at the next cell
    // or row in a broken file, so no cell's contents are searched to the end of the sheet.
    let mut open: Option<(Option<(usize, usize)>, &str, usize)> = None;
    for (i, tag, after) in tags(sheet) {
        let (name, close, empty) = tag_name(tag);
        if name != "c" && name != "row" {
            continue; // cols, col, rowBreaks, cfRule, a cell's own v, is, t, f...
        }
        if let Some((at, t, from)) = open.take() {
            put(at, t, &sheet[from..i]);
        }
        if close {
            continue;
        }
        if name == "row" {
            let next = row.map_or(0, |r| r.saturating_add(1));
            row = Some(attr(tag, "r").and_then(|r| r.trim().parse::<usize>().ok()).filter(|&r| r > 0).map_or(next, |r| r - 1));
            col = 0;
            continue;
        }
        let at = match attr(tag, "r") {
            Some(r) => cell_ref(r),
            None => Some((col, row.unwrap_or(0))),
        };
        if let Some((c, r)) = at {
            row = Some(r);
            col = c.saturating_add(1);
        }
        if !empty {
            open = Some((at, tag, after)); // an empty <c/> is only formatted: it holds a place
        }
    }
    if let Some((at, t, from)) = open {
        put(at, t, &sheet[from..]);
    }
    (rows, more)
}

/// The first sheet of an OpenDocument spreadsheet's content.xml as rows of cell text, at most `max_r` x `max_c`,
/// and whether a cell with a value lies outside those limits. None: no sheet in it (damaged, or password-protected).
pub(crate) fn ods_rows(xml: &str, max_r: usize, max_c: usize) -> Option<(Vec<Vec<String>>, bool)> {
    let (mut rows, mut more, mut row) = (Vec::new(), false, 0);
    // what comes before the first sheet (tracked changes with old cell values) is passed over
    let (_, tag, after) = tags(xml).find(|(_, t, _)| full_name(t) == "table:table" && !t.starts_with('/'))?;
    if tag.ends_with('/') {
        return Some((rows, false));
    }
    ods_each(&xml[after..], &["table:table-row"], |tag, body| {
        let (mut cells, mut col) = (Vec::new(), 0);
        ods_each(body, &["table:table-cell", "table:covered-table-cell"], |tag, body| {
            // a cell covered by a merged one holds its place; what it may still hold is not on screen
            let text = if full_name(tag) == "table:table-cell" { ods_cell(tag, body) } else { String::new() };
            more |= put_run(&mut cells, &mut col, text, ods_repeat(tag, "table:number-columns-repeated"), max_c);
        });
        more |= put_run(&mut rows, &mut row, cells, ods_repeat(tag, "table:number-rows-repeated"), max_r);
    });
    Some((rows, more))
}

/// Calls `f` with the tag and contents of each `names` element, up to the end of the table `xml` is the inside of;
/// those of a table within a cell are not its own. In a broken file an element ends where the next one starts.
fn ods_each(xml: &str, names: &[&str], mut f: impl FnMut(&str, &str)) {
    let mut open: Option<(&str, usize)> = None;
    let mut inner = 0usize;
    let mut end = xml.len();
    for (i, tag, after) in tags(xml) {
        let (name, close, empty) = (full_name(tag), tag.starts_with('/'), tag.ends_with('/'));
        if name == "table:table" && !empty {
            match (close, inner) {
                (false, _) => inner += 1,
                (true, 0) => {
                    end = i;
                    break;
                }
                (true, _) => inner -= 1,
            }
        } else if inner == 0 && names.contains(&name) {
            if let Some((t, from)) = open.take() {
                f(t, &xml[from..i]);
            }
            if empty {
                f(tag, "");
            } else if !close {
                open = Some((tag, after));
            }
        }
    }
    if let Some((t, from)) = open {
        f(t, &xml[from..end]);
    }
}

fn ods_repeat(tag: &str, name: &str) -> usize {
    attr(tag, name).and_then(|n| n.trim().parse().ok()).unwrap_or(1).max(1)
}

/// `n` times `item` from place `*at` on, none past `max`; true when some fell outside. An empty one only moves the
/// place: a sheet ends in thousands of empty cells and a million empty rows.
fn put_run<T: Clone + Default + PartialEq>(out: &mut Vec<T>, at: &mut usize, item: T, n: usize, max: usize) -> bool {
    let start = *at;
    *at = start.saturating_add(n);
    if item == T::default() {
        return false;
    }
    if start < max {
        out.resize(start, T::default());
        out.resize((*at).min(max), item);
    }
    *at > max
}

/// A cell as the sheet shows it: its paragraphs on one line, without its note or shapes; its value when the program
/// that wrote it left the paragraphs out.
fn ods_cell(tag: &str, body: &str) -> String {
    let skip = ["office:annotation", "draw:frame", "draw:custom-shape", "draw:g"];
    let mut text = xml_text(body, &["text:p"], &["text:p"], &["text:tab", "text:s"], &["text:line-break"], &skip);
    // <text:p/>: shown empty on purpose
    if text.is_empty() && !body.contains("<text:p/>") {
        text = attr(tag, "office:string-value")
            .map(unescape)
            .or_else(|| attr(tag, "office:value").map(tidy_number))
            .or_else(|| attr(tag, "office:date-value").map(str::to_string))
            .or_else(|| attr(tag, "office:boolean-value").map(str::to_ascii_uppercase))
            .unwrap_or_default();
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(CELL_MAX).collect()
}

/// "0.30000000000000004" -> "0.3": Excel stores doubles; show them the way it would, roughly.
/// Like Excel's General format, a tiny or huge value is shown in E notation with 6 significant digits
/// ("5.5511151231257827E-17" -> "5.55112E-17") instead of "0" or digits that were never stored.
pub(crate) fn tidy_number(v: &str) -> String {
    let digits = v.strip_prefix(['-', '+']).unwrap_or(v);
    let integer = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    match v.parse::<f64>() {
        Ok(x) if v.len() > 12 && x.is_finite() && !integer => {
            if x != 0.0 && (x.abs() < 1e-9 || x.abs() >= 1e15) {
                // {:.5e} rounds properly (9.99999999E-10 -> "1.00000e-9"); then Excel's shape
                let s = format!("{:.5e}", x);
                let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
                let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
                let e: i32 = e.parse().unwrap_or(0);
                return format!("{}E{}{:02}", m, if e < 0 { '-' } else { '+' }, e.abs());
            }
            let s = format!("{:.10}", x);
            match s.trim_end_matches('0').trim_end_matches('.') {
                "-0" => "0".into(),
                t => t.to_string(),
            }
        }
        _ => v.to_string(),
    }
}

#[cfg(test)]
mod xlsx_date_tests {
    use super::*;

    const NUM: DateFmt = DateFmt { date: false, time: false, secs: false, elapsed: false, by_value: false };
    const DATE: DateFmt = DateFmt { date: true, ..NUM };
    const TIME: DateFmt = DateFmt { time: true, ..NUM };
    const BOTH: DateFmt = DateFmt { date: true, time: true, ..NUM };
    const ELAPSED: DateFmt = DateFmt { time: true, elapsed: true, ..NUM };

    fn with_secs(f: DateFmt) -> DateFmt { DateFmt { secs: true, ..f } }

    #[test]
    fn format_codes() {
        for (code, want) in [
            ("yyyy-mm-dd", DATE),
            ("DD/MM/YYYY", DATE),
            ("mmm", DATE),
            (r#"yyyy"년" m"월" d"일""#, DATE),
            (r"[$-F800]dddd\,\ mmmm\ dd\,\ yyyy;@", DATE),
            ("m/d/yy h:mm", BOTH),
            ("YYYY-MM-DD HH:MM:SS", with_secs(BOTH)),
            ("yyyy-mm-dd [hh]:mm", BOTH),
            ("[$-412]AM/PM h:mm", TIME),
            ("h:mm A/P", TIME),
            ("mm:ss", with_secs(TIME)),
            ("[h]:mm", ELAPSED),
            ("[mm]:ss", with_secs(ELAPSED)),
            ("General", NUM),
            ("0.00", NUM),
            ("#,##0", NUM),
            ("0.00E+00", NUM),
            ("[Red]0", NUM),
            (r#""day" 0"#, NUM),
            (r"0\d", NUM),
            ("_d* #,##0_d;[Red]yyyy", NUM), // padding, then a section that is not the first
            (r#""day"#, NUM), // never closed
            ("", NUM),
        ] {
            assert_eq!(code_fmt(code), want, "{code}");
        }
    }

    #[test]
    fn serials() {
        let locale = DateFmt { by_value: true, ..NUM };
        for (v, f, d1904, want) in [
            ("1", DATE, false, Some("1900-01-01")),
            ("59", DATE, false, Some("1900-02-28")),
            ("60", DATE, false, Some("1900-02-29")),
            ("61", DATE, false, Some("1900-03-01")),
            ("45351", DATE, false, Some("2024-02-29")),
            ("46354", DATE, false, Some("2026-11-28")),
            ("2958465", DATE, false, Some("9999-12-31")),
            ("46354.6041666667", DATE, false, Some("2026-11-28")),
            ("46354.6041666667", BOTH, false, Some("2026-11-28 14:30")),
            ("46354.6041666667", TIME, false, Some("14:30")),
            ("0.6041666667", with_secs(TIME), false, Some("14:30:00")),
            ("0", TIME, false, Some("00:00")),
            ("1.1458333333", ELAPSED, false, Some("27:30")),
            // rounded to the second first: the next day
            ("46354.999999", DATE, false, Some("2026-11-29")),
            ("46354.999999", with_secs(BOTH), false, Some("2026-11-29 00:00:00")),
            ("0", DATE, true, Some("1904-01-01")),
            ("44892", DATE, true, Some("2026-11-28")),
            ("0.5", TIME, true, Some("12:00")),
            ("46354", locale, false, Some("2026-11-28")),
            ("0.5", locale, false, Some("12:00")),
            ("46354.5", locale, false, Some("2026-11-28 12:00")),
            ("0", DATE, false, None),
            ("0.5", BOTH, false, None),
            ("-1", DATE, false, None),
            ("-1", DATE, true, None),
            ("-0.5", TIME, false, None),
            ("2958465.999999", DATE, false, None),
            ("2958466", DATE, false, None),
            ("2958000", DATE, true, None),
            ("1E300", ELAPSED, false, None),
            ("NaN", DATE, false, None),
            ("inf", DATE, false, None),
            ("abc", DATE, false, None),
            ("46354", NUM, false, None),
        ] {
            assert_eq!(serial_text(v, f, d1904).as_deref(), want, "{v} {f:?} {d1904}");
        }
    }

    #[test]
    fn cell_formats() {
        // number 164 again in <dxfs>, and 22 (built in: a date and time) given another meaning
        let styles = r#"<x:styleSheet xmlns:x="m"><x:numFmts count="2"><x:numFmt numFmtId="164" formatCode="yyyy&quot;년&quot;"/><x:numFmt numFmtId="22" formatCode="0.0"/></x:numFmts><x:cellStyleXfs count="2"><x:xf numFmtId="0"/><x:xf numFmtId="14"/></x:cellStyleXfs><x:cellXfs count="5"><x:xf numFmtId="0"/><x:xf numFmtId="164"><x:alignment/></x:xf><x:xf numFmtId="20"/><x:xf numFmtId="22"/><x:xf numFmtId="31"/></x:cellXfs><x:dxfs><x:dxf><x:numFmt numFmtId="164" formatCode="0.00"/></x:dxf></x:dxfs></x:styleSheet>"#;
        let f = xlsx_formats(styles, r#"<workbook><workbookPr date1904="0"/></workbook>"#);
        assert_eq!(f.cells, [NUM, DATE, TIME, NUM, DateFmt { by_value: true, ..NUM }]);
        assert!(!f.date1904);
        for on in ["1", "true"] {
            assert!(xlsx_formats("", &format!(r#"<x:workbookPr date1904="{on}"/>"#)).date1904);
        }

        // s out of range, not a number or left out, and a value that is no date: the number as before.
        // Text, true/false and errors never become dates.
        let sheet = r#"<row><c s="1"><v>46354</v></c><c s="1" t="n"><v>46354</v></c><c s="4"><v>46354</v></c><c s="9"><v>46354</v></c><c s="x"><v>46354</v></c><c><v>46354</v></c><c s="1"><v>-1</v></c><c s="1" t="str"><v>46354</v></c><c s="1" t="b"><v>1</v></c><c s="1" t="e"><v>#N/A</v></c></row>"#;
        let row = |f: &XlsxFormats| xlsx_rows(sheet, &[], f, 10, 10).0.remove(0);
        let (day, n) = ("2026-11-28", "46354");
        assert_eq!(row(&f), [day, day, day, n, n, n, "-1", n, "TRUE", "#N/A"]);
        assert_eq!(row(&xlsx_formats("", "")), [n, n, n, n, n, n, "-1", n, "TRUE", "#N/A"]); // no styles.xml
    }
}

#[cfg(test)]
mod xlsx_number_tests {
    use super::*;

    #[test]
    fn number_codes() {
        // percent, group, int_min, dec_min, dec_max
        for (code, want) in [
            ("0", (false, false, 1, 0, 0)),
            ("0.00", (false, false, 1, 2, 2)),
            ("#,##0", (false, true, 1, 0, 0)),
            ("#,###", (false, true, 0, 0, 0)),
            ("0,000", (false, true, 4, 0, 0)),
            ("00000", (false, false, 5, 0, 0)),
            ("0.0#", (false, false, 1, 1, 2)),
            ("0.??", (false, false, 1, 0, 2)),
            (".00", (false, false, 0, 2, 2)),
            ("0%", (true, false, 1, 0, 0)),
            ("%0", (true, false, 1, 0, 0)),
            (r"#,##0.0\ %", (true, true, 1, 1, 1)),
            // text that only looks like a percent sign: not a hundred times as much
            (r#"0"%""#, (false, false, 1, 0, 0)),
            (r"0\%", (false, false, 1, 0, 0)),
            // colours, currencies, units, accounting
            ("[Red]0.0", (false, false, 1, 1, 1)),
            ("[Color10]0", (false, false, 1, 0, 0)),
            ("#,##0.00 €", (false, true, 1, 2, 2)),
            ("$#,##0_);[Red]($#,##0)", (false, true, 1, 0, 0)),
            ("[$₩-412]#,##0", (false, true, 1, 0, 0)),
            (r#"#,##0"원""#, (false, true, 1, 0, 0)),
            (r#"_-* #,##0_-;\-* #,##0_-;_-* "-"_-;_-@_-"#, (false, true, 1, 0, 0)),
            (r#"_(* #,##0.00_);_(* \(#,##0.00\);_(* "-"??_);_(@_)"#, (false, true, 1, 2, 2)),
        ] {
            let (percent, group, int_min, dec_min, dec_max) = want;
            assert_eq!(num_fmt(code), Some(NumFmt { percent, group, int_min, dec_min, dec_max }), "{code}");
        }
        let long = "0".repeat(1000);
        for code in [
            "", "General", "[Red]General", "@", "0.00E+00", "# ?/?", "[>=1000]#,##0", "[Red][<0]0.0;0", "[=1]0", "[DBNum1]0",
            "#,##0,", "0.0,,", ",0", "%0%", "0.0.0", ".", r#""text""#, r"000\-0000", r#"000"-"0000"#, "000-0000", "+0",
            "yyyy-mm-dd", "[h]:mm", "[h]", &long,
        ] {
            assert_eq!(num_fmt(code), None, "{code}");
        }
    }

    #[test]
    fn numbers() {
        for (v, code, want) in [
            ("0.853", "0.0%", "85.3%"),
            ("0.85299999999999998", "0.0%", "85.3%"),
            ("0.285", "0%", "29%"),
            ("-0.05", "0%", "-5%"),
            ("12", "#,##0%", "1,200%"),
            ("85", r#"0"%""#, "85"),
            ("1234567", "#,##0", "1,234,567"),
            ("-1234567.891", "#,##0.00", "-1,234,567.89"),
            ("999", "#,##0", "999"),
            ("999.5", "#,##0", "1,000"),
            ("12.5", "0.00", "12.50"),
            ("123", "00000", "00123"),
            ("-123", "00000", "-00123"),
            ("12", "0,000", "0,012"),
            ("5", "0.0#", "5.0"),
            ("5.256", "0.0#", "5.26"),
            ("5", "0.##", "5."),
            ("0.5", "#.00", ".50"),
            ("0", "#,###", ""), // blank in Excel too
            ("0", "#,##0", "0"),
            ("0", "0.00", "0.00"),
            // half away from zero
            ("2.5", "0", "3"),
            ("-2.5", "0", "-3"),
            ("0.5", "0", "1"),
            ("0.49999", "0", "0"),
            ("1.005", "0.00", "1.01"),
            ("9.995", "0.00", "10.00"),
            // nothing left of a negative number: no sign
            ("-0.001", "0.00", "0.00"),
            ("-0", "0.00", "0.00"),
            ("5.5E-17", "0.00", "0.00"),
            ("1E-300", "0.00%", "0.00%"),
            ("999999999999999", "#,##0.00", "999,999,999,999,999.00"),
            ("999999999999999", "0.00000000000000000000%", "99999999999999900.00000000000000000000%"),
        ] {
            assert_eq!(num_text(v, num_fmt(code).unwrap()).as_deref(), Some(want), "{v} {code}");
        }
        for v in ["1E15", "-1E15", "1E300", "NaN", "inf", "abc", ""] {
            assert_eq!(num_text(v, num_fmt("0.00").unwrap()), None, "{v}");
        }
    }

    #[test]
    fn built_in() {
        for (ids, code) in [
            (&[1][..], "0"),
            (&[2], "0.00"),
            (&[3, 5, 6, 37, 38, 41, 42], "#,##0"),
            (&[4, 7, 8, 39, 40, 43, 44], "#,##0.00"),
            (&[9], "0%"),
            (&[10], "0.00%"),
        ] {
            for &id in ids {
                assert_eq!(builtin_num(id), Some(num_fmt(code).unwrap()), "{id}");
            }
        }
        for id in [0, 11, 12, 13, 14, 22, 27, 36, 45, 48, 49, 164] {
            assert_eq!(builtin_num(id), None, "{id}");
        }
    }
}

#[cfg(test)]
mod xlsx_reading_tests {
    use super::*;

    #[test]
    fn readings_left_out() {
        let rph = r#"<rPh sb="0" eb="2"><t>トウキョウ</t></rPh><phoneticPr fontId="1"/>"#;
        let xml = [
            format!("<sst><si><t>東京</t>{rph}</si>"),
            format!("<si><r><t>東京</t></r><r><rPr><b/></rPr><t>都</t></r>{rph}</si>"),
            r#"<si><t>한글</t><phoneticPr fontId="1" type="noConversion"/></si>"#.into(),
            "<si><t>가</t><rPh/><r><t>나</t></r></si><si/>".into(),
            r#"<si><rPh sb="0" eb="1"><t>ア</t></rPh><t>亜</t><rPh sb="1" eb="2"><t>イ</t></rPh></si></sst>"#.into(),
        ]
        .concat();
        let want = ["東京", "東京都", "한글", "가나", "", "亜"];
        assert_eq!(xlsx_strings(&xml), want);
        let prefixed = xml.replace("</", "</x:").replace('<', "<x:").replace("<x:/x:", "</x:");
        assert!(prefixed.contains("<x:rPh ") && prefixed.contains("</x:rPh>"));
        assert_eq!(xlsx_strings(&prefixed), want);
        // one never closed ends with its string
        assert_eq!(xlsx_strings("<si><t>東</t><rPh><t>ヒガシ</t></si><si><t>西</t></si>"), ["東", "西"]);
        assert_eq!(xlsx_strings("<si></rPh><t>東</t></si>"), ["東"]);

        let sheet = format!(r#"<row r="1"><c r="A1" t="inlineStr"><is><t>東京</t>{rph}</is></c><c r="B1"><v>5</v></c></row>"#);
        let read = |x: &str| xlsx_rows(x, &[], &XlsxFormats::default(), 10, 10).0;
        assert_eq!(read(&sheet), [["東京", "5"]]);
        // cut anywhere: no panic
        for x in [&xml, &prefixed, &sheet] {
            for i in (0..x.len()).filter(|&i| x.is_char_boundary(i)) {
                let _ = (xlsx_strings(&x[..i]), read(&x[..i]));
            }
        }
    }
}

#[cfg(test)]
mod xlsx_extra_tests {
    use super::*;

    #[test]
    fn words_outside_cells() {
        let notes = concat!(
            r#"<comments><authors><author>김대리</author></authors><commentList><comment ref="A1" authorId="0"><text><r><rPr><b/></rPr><t>단가 </t></r><r><t>재확인_x000D_&lt;급함&gt;</t></r></text><commentPr/></comment>"#,
            r#"<comment ref="A2" authorId="0"><text><t>[스레드 댓글] 안내문 https://go.microsoft.com/fwlink/?linkid=870924 댓글: 확인 요청</t></text></comment>"#,
            r#"<comment ref="A3" authorId="0"><text><t> </t></text></comment><comment ref="A4" authorId="0"><text><t>둘째</t></text></comment></commentList></comments>"#
        );
        let threaded = r#"<ThreadedComments><threadedComment ref="A2" id="{1}"><text>확인 요청</text><mentions><mention mentionId="{2}"/></mentions></threadedComment><threadedComment ref="A2" id="{3}" parentId="{1}"><text>완료</text></threadedComment></ThreadedComments>"#;
        let p = |t: &str| format!(r#"<a:p><a:pPr><a:tabLst><a:tab pos="1"/></a:tabLst></a:pPr>{t}</a:p>"#);
        let r = |t: &str| format!("<a:r><a:t>{t}</a:t></a:r>");
        let words = [p(&(r("글상") + &r("자"))), p(""), p(&(r("위") + "<a:br/>" + &r("아래")))].concat();
        let shape = format!(r#"<xdr:sp><xdr:nvSpPr><xdr:cNvPr id="2" name="TextBox 1"/></xdr:nvSpPr><xdr:txBody>{words}</xdr:txBody></xdr:sp>"#);
        let drawing = format!("<xdr:wsDr><mc:AlternateContent><mc:Choice>{shape}</mc:Choice><mc:Fallback>{shape}</mc:Fallback></mc:AlternateContent></xdr:wsDr>");
        // a series name comes from a cell, found with its sheet
        let series = r#"<c:ser><c:tx><c:strRef><c:strCache><c:pt idx="0"><c:v>계열</c:v></c:pt></c:strCache></c:strRef></c:tx></c:ser>"#;
        let chart = format!("<c:chart><c:title><c:tx><c:rich>{}</c:rich></c:tx></c:title>{series}</c:chart>", p(&r("월별 매출")));
        let art = format!("<dgm:dataModel><dgm:pt><dgm:t>{}</dgm:t></dgm:pt></dgm:dataModel>", p(&r("승인 단계")));
        let cases: [(&str, &str, &[&str]); 11] = [
            ("xl/comments1.xml", notes, &["단가 재확인\n<급함>", "둘째"]),
            ("xl/comments/comment1.xml", notes, &["단가 재확인\n<급함>", "둘째"]),
            ("xl/threadedComments/threadedComment1.xml", threaded, &["확인 요청", "완료"]),
            ("XL/Drawings/Drawing1.XML", &drawing, &["글상자", "위", "아래"]),
            ("xl/charts/chart1.xml", &chart, &["월별 매출"]),
            ("xl/diagrams/data1.xml", &art, &["승인 단계"]),
            ("xl/diagrams/drawing1.xml", &art, &[]),
            ("xl/drawings/vmlDrawing1.vml", &drawing, &[]),
            ("xl/drawings/_rels/drawing1.xml.rels", &drawing, &[]),
            ("xl/worksheets/sheet1.xml", notes, &[]),
            ("docProps/app.xml", &drawing, &[]),
        ];
        for (name, xml, want) in cases {
            assert_eq!(xlsx_extra(name, || xml.to_string()), want, "{name}");
            // cut anywhere: no panic
            for i in (0..xml.len()).filter(|&i| xml.is_char_boundary(i)) {
                let _ = xlsx_extra(name, || xml[..i].to_string());
            }
        }
    }
}

#[cfg(test)]
mod xlsx_xstring_tests {
    use super::*;

    #[test]
    fn escapes() {
        for (s, want) in [
            ("", ""),
            ("그냥 글", "그냥 글"),
            ("첫 줄_x000D_\n둘째 줄", "첫 줄\n둘째 줄"),
            ("첫 줄_x000D_\r\n둘째 줄", "첫 줄\n둘째 줄"),
            ("첫 줄_x000D__x000A_둘째 줄", "첫 줄\n둘째 줄"),
            ("첫 줄_x000d_둘째 줄_x000D_", "첫 줄\n둘째 줄\n"),
            ("a_x000D__x000D_b", "a\n\nb"),
            ("a_x0009_b", "a\tb"),
            ("a_x0007_b_x0000_", "ab"),
            // read once
            ("_x005F_x000D_", "_x000D_"),
            ("_x005f_x005F_", "_x005F_"),
            ("_xAC00_나_xac01_", "가나각"),
            // not that shape, or no character
            ("_xD83D_", "_xD83D_"),
            ("_x12_", "_x12_"),
            ("_x00G0_", "_x00G0_"),
            ("_x+00D_", "_x+00D_"),
            ("_X000D_", "_X000D_"),
            ("a_x000D", "a_x000D"),
            ("a_x", "a_x"),
            ("my_x_file", "my_x_file"),
            ("_x가나다_", "_x가나다_"),
            ("_x000가_", "_x000가_"),
            ("_x_x_x0041_", "_x_xA"),
        ] {
            assert_eq!(xstring(s.into()), want, "{s:?}");
        }
    }

    #[test]
    fn cells() {
        let shared = "<si><t>가_x000D_\n나</t></si><si><r><t>A_x000D_</t></r><r><t>B</t></r></si><si><t>끝_x000D_</t>"; // the last one never closed
        assert_eq!(xlsx_strings(shared), ["가\n나", "A\nB", "끝\n"]);
        // a number and an error as before; a formula's text keeps its zeros
        let sheet = r#"<row><c t="inlineStr"><is><t>가_x000D_나</t></is></c><c t="str"><v>다_x000D_라</v></c><c t="str"><v>1234567.5000000</v></c><c><v>1234567.5000000</v></c><c t="e"><v>#N/A</v></c><c t="str"><f>A1</f></c></row>"#;
        let rows = xlsx_rows(sheet, &[], &XlsxFormats::default(), 10, 10).0;
        assert_eq!(rows, [["가\n나", "다\n라", "1234567.5000000", "1234567.5", "#N/A"]]);
    }
}

#[cfg(test)]
mod xlsx_sheets_tests {
    use super::xlsx_sheets;

    const RELS: &str = r#"<Relationships xmlns="p"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/worksheet" Target="/xl/worksheets/sheet2.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="data/a&amp;b.xml"/><Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chartsheet" Target="chartsheets/sheet1.xml"/><Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet5.xml" TargetMode="External"/></Relationships>"#;

    fn sheets(list: &str) -> Option<Vec<(String, String)>> {
        let book = format!(r#"<workbook><bookViews><workbookView activeTab="1"/></bookViews><sheets>{list}</sheets></workbook>"#);
        xlsx_sheets(&book, RELS)
    }

    fn want(list: &[(&str, &str)]) -> Option<Vec<(String, String)>> {
        Some(list.iter().map(|(p, n)| (p.to_string(), n.to_string())).collect())
    }

    #[test]
    fn tab_order_and_paths() {
        const ONE: &str = "xl/worksheets/sheet1.xml";
        const TWO: &str = "xl/worksheets/sheet2.xml";
        assert_eq!(sheets(r#"<sheet name="A" sheetId="1" r:id="rId1"/>"#), want(&[(ONE, "A")]));
        // the tabs' order, not the files' numbers; absolute, relative and escaped targets
        let three = r#"<sheet name="R&amp;D" sheetId="7" state="visible" r:id="rId3"/><sheet name="매출" sheetId="2" r:id="rId2"></sheet><sheet name="A" sheetId="1" r:id="rId1"/>"#;
        assert_eq!(sheets(three), want(&[("xl/data/a&b.xml", "R&D"), (TWO, "매출"), (ONE, "A")]));
        // hidden sheets (even with a broken link), chart sheets and other files are passed over
        for skip in [r#"state="hidden" r:id="rId1""#, r#"state="veryHidden" r:id="rId1""#, r#"state="hidden" r:id="gone""#, r#"r:id="rId4""#, r#"r:id="rId5""#] {
            assert_eq!(sheets(&format!(r#"<sheet name="X" {skip}/><sheet name="B" r:id="rId2"/>"#)), want(&[(TWO, "B")]), "{skip}");
            assert_eq!(sheets(&format!(r#"<sheet name="X" {skip}/>"#)), want(&[]), "{skip}");
        }
        // prefixed, as the OpenXML SDK writes them
        let sdk = r#"<x:workbook xmlns:x="m"><x:sheets><x:sheet name="S" sheetId="1" r:id="rId1"/></x:sheets></x:workbook>"#;
        assert_eq!(xlsx_sheets(sdk, &RELS.replace("<Relationship ", "<p:Relationship ")), want(&[(ONE, "S")]));
    }

    #[test]
    fn unlinked_is_none() {
        assert_eq!(sheets(""), None);
        assert_eq!(sheets(r#"<sheet name="A" r:id="gone"/><sheet name="B" r:id="rId2"/>"#), None);
        assert_eq!(sheets(r#"<sheet name="A" sheetId="1"/>"#), None);
        assert_eq!(xlsx_sheets(r#"<sheets><sheet name="A" r:id="rId1"/></sheets>"#, ""), None);
        assert_eq!(xlsx_sheets("", RELS), None);
    }
}

#[cfg(test)]
mod pptx_slides_tests {
    use super::pptx_slides;

    const RELS: &str = r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/><Relationship Id="rId3" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/slide" Target="/ppt/slides/slide2.xml"/><Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide3.xml" TargetMode="External"/><Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;

    fn slides(ids: &[&str]) -> Option<Vec<String>> {
        let list: String = ids.iter().map(|id| format!(r#"<p:sldId id="256" r:id="{id}"/>"#)).collect();
        pptx_slides(&format!(r#"<p:presentation><p:sldMasterIdLst><p:sldMasterId id="1" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst>{list}</p:sldIdLst></p:presentation>"#), RELS)
    }

    #[test]
    fn shown_order_and_paths() {
        let want = Some(vec!["ppt/slides/slide2.xml".to_string(), "ppt/slides/slide1.xml".to_string()]);
        assert_eq!(slides(&["rId3", "rId2"]), want);
        // another prefix, or none
        for p in ["x:", ""] {
            let deck = format!(r#"<{p}presentation><{p}sldIdLst><{p}sldId id="257" r:id="rId3"></{p}sldId><{p}sldId id="256" r:id="rId2"/></{p}sldIdLst></{p}presentation>"#);
            assert_eq!(pptx_slides(&deck, &RELS.replace("<Relationship ", "<x:Relationship ")), want, "{p:?}");
        }
        // sections: a second list without links
        let ext = r#"<p:extLst><p:ext><p14:sectionLst><p14:section name="S"><p14:sldIdLst><p14:sldId id="256"/></p14:sldIdLst></p14:section></p14:sectionLst></p:ext></p:extLst></p:presentation>"#;
        let list = r#"<p:presentation><p:sldIdLst><p:sldId id="257" r:id="rId3"/><p:sldId id="256" r:id="rId2"/></p:sldIdLst>"#;
        assert_eq!(pptx_slides(&format!("{list}{ext}"), RELS), want);
        assert_eq!(pptx_slides(&format!("<p:presentation><p:sldIdLst/>{ext}"), RELS), None);
    }

    #[test]
    fn unsure_is_none() {
        assert_eq!(slides(&[]), None);
        // no such link, not a slide, outside the file, the same slide again
        for bad in ["gone", "rId1", "rId4", "rId5"] {
            assert_eq!(slides(&["rId2", bad]), None, "{bad}");
        }
        assert_eq!(pptx_slides("", RELS), None);
        assert_eq!(pptx_slides(r#"<p:sldIdLst><p:sldId id="256"/></p:sldIdLst>"#, RELS), None);
        // cut off before the list ends
        assert_eq!(pptx_slides(r#"<p:sldIdLst><p:sldId id="256" r:id="rId2"/>"#, RELS), None);
    }
}

#[cfg(test)]
mod diagram_parts_tests {
    use super::diagram_parts;

    #[test]
    fn order_paths_and_unsure() {
        const MS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        const STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
        let rel = |id: &str, ty: &str, target: &str| format!(r#"<Relationship Id="{id}" Type="{ty}" Target="{target}"/>"#);
        let rels = [
            rel("r1", &format!("{MS}/diagramData"), "../diagrams/data1.xml"),
            rel("r2", &format!("{STRICT}/diagramData"), "/ppt/diagrams/data2.xml"),
            rel("r3", &format!("{MS}/diagramData"), "diagrams/a&amp;b.xml"),
            rel("r4", &format!("{MS}/diagramLayout"), "../diagrams/layout1.xml"),
            rel("r5", &format!("{MS}/diagramData"), "../../../data1.xml"),
            rel("r6", &format!("{MS}/diagramData"), "http://x/data1.xml").replace("/>", r#" TargetMode="External"/>"#),
        ]
        .concat();
        let (one, two) = ("ppt/diagrams/data1.xml", "ppt/diagrams/data2.xml");
        for (ids, want, unsure) in [
            (&["r1"][..], &[one][..], false),
            (&["r2", "r1"], &[two, one], false), // as in the slide, not as in the links
            (&["r3"], &["ppt/slides/diagrams/a&b.xml"], false),
            (&["r1", "r1"], &[one], false),
            // another kind of file, above the ZIP's root, outside it, no such link: only that one is passed over
            (&["r4", "r1"], &[one], true),
            (&["r5", "r1"], &[one], true),
            (&["r6", "r1"], &[one], true),
            (&["gone", "r1"], &[one], true),
            (&[], &[], false),
        ] {
            for p in ["dgm:", "x:", ""] {
                let xml: String = ids.iter().map(|id| format!(r#"<a:graphicData><{p}relIds r:dm="{id}" r:lo="r4"/></a:graphicData>"#)).collect();
                assert_eq!(diagram_parts(&xml, &rels, "ppt/slides"), (want.iter().map(|s| s.to_string()).collect(), unsure), "{ids:?} {p:?}");
            }
        }
        let word = rel("r1", &format!("{MS}/diagramData"), "diagrams/data1.xml");
        let body = r#"<dgm:relIds r:dm="r1"></dgm:relIds>"#;
        assert_eq!(diagram_parts(body, &word, "word"), (vec!["word/diagrams/data1.xml".to_string()], false));
        assert_eq!(diagram_parts(body, "", "word"), (vec![], true)); // no .rels
    }
}

#[cfg(test)]
mod notes_tests {
    use super::{no_auto_fields, notes_own, notes_part};

    #[test]
    fn link_to_notes() {
        const MS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        const STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
        let rel = |ty: &str, rest: &str| format!(r#"<Relationship Id="r1" Type="{ty}" {rest}/>"#);
        let notes = format!("{MS}/notesSlide");
        let one = rel(&notes, r#"Target="../notesSlides/notesSlide1.xml""#);
        let layout = rel(&format!("{MS}/slideLayout"), r#"Target="../slideLayouts/slideLayout1.xml""#);
        let found = |p: &str| Some(Some(p.to_string()));
        for (rels, want) in [
            (layout.clone() + &one, found("ppt/notesSlides/notesSlide1.xml")),
            (rel(&format!("{STRICT}/notesSlide"), r#"Target="/ppt/notesSlides/a&amp;b.xml""#), found("ppt/notesSlides/a&b.xml")),
            (one.replace("<Rel", "<p:Rel"), found("ppt/notesSlides/notesSlide1.xml")),
            // two of them: the first
            (one.clone() + &one.replace("Slide1.xml", "Slide2.xml"), found("ppt/notesSlides/notesSlide1.xml")),
            // outside the file, above the ZIP's root, nowhere
            (rel(&notes, r#"Target="http://x/n.xml" TargetMode="External""#), Some(None)),
            (rel(&notes, r#"Target="../../../n.xml""#), Some(None)),
            (rel(&notes, ""), Some(None)),
            (layout + &rel(&format!("{MS}/notesMaster"), r#"Target="../notesMasters/notesMaster1.xml""#), None),
            (String::new(), None),
        ] {
            assert_eq!(notes_part(&rels, "ppt/slides"), want, "{rels}");
        }
    }

    #[test]
    fn page_number_and_the_like_left_out() {
        let sp = |ph: &str, t: &str| format!("<p:sp><p:nvSpPr><p:nvPr>{ph}</p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:txBody></p:sp>");
        let ph = |ty: &str| sp(&format!(r#"<p:ph type="{ty}" idx="5"/>"#), "빼기");
        let (body, untyped, bare) = (sp(r#"<p:ph type="body" idx="1"/>"#, "노트"), sp(r#"<p:ph idx="1"/>"#, "글"), sp("", "상자"));
        let page = |x: &str| format!("<p:notes><p:spTree>{x}</p:spTree></p:notes>");
        let all = [ph("hdr"), body.clone(), ph("dt"), untyped.clone(), ph("ftr"), bare.clone(), ph("sldNum")].concat();
        assert_eq!(notes_own(&page(&all)), page(&[body.clone(), untyped, bare].concat()));
        assert_eq!(notes_own(&page(&body)), page(&body));
        assert_eq!(notes_own(""), "");
        // not closed: nothing is lost, not even with another shape after it
        let open = ph("sldNum").replace("</p:sp>", "");
        for x in [open.clone(), open + &body] {
            assert_eq!(notes_own(&page(&x)), page(&x));
        }
        // cut anywhere: no panic
        for i in (0..all.len()).filter(|&i| all.is_char_boundary(i)) {
            notes_own(&all[..i]);
        }
    }

    // A header's automatic fields lose the words they stored and nothing else.
    #[test]
    fn automatic_fields_left_out() {
        let t = |t: &str| format!("<w:r><w:t>{t}</w:t></w:r>");
        let simple = |code: &str, x: &str| format!(r#"<w:fldSimple w:instr="{code}">{x}</w:fldSimple>"#);
        let mark = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
        let code = |c: &str| format!(r#"<w:r><w:instrText xml:space="preserve">{c}</w:instrText></w:r>"#);
        let field = |codes: &str, x: &str| [mark("begin"), codes.to_string(), mark("separate"), x.to_string(), mark("end")].concat();
        let page = field(&code(" PAGE "), &t("7"));
        for (x, want) in [
            (simple(r" PAGE  \* MERGEFORMAT ", &t("7")), ""),
            (simple("numpages", &t("7")), ""),
            (page.clone(), ""),
            (field(&code(r#" DATE \@ "yyyy-MM-dd" "#), &(t("2026-") + &t("12-31"))), ""),
            (field(&code("TIME"), &t("7")) + &field(&code("SectionPages"), &t("7")) + &field(&code("SAVEDATE"), &t("7")), ""),
            (field(&code(r" FILENAME \p "), &t("a.docx")), ""),
            // the instruction in pieces
            (field(&(code(" NUM") + &code("PAGES ")), &t("7")), ""),
            // others stay, also one whose name only starts alike
            (field(&code(" PAGEREF _Toc1 "), &t("7")), "7"),
            (simple(" STYLEREF 1 ", &t("장")), "장"),
            (field("", &t("7")), "7"),
            // one inside another: in its result, in its instruction, and both automatic
            (field(&code(" STYLEREF 1 "), &(t("장 ") + &page + &t(" 끝"))), "장  끝"),
            (field(&(code(" IF ") + &page + &code(" = 1 ")), &t("표지")), "표지"),
            (field(&code("PAGE"), &(t("1") + &simple("DATE", &t("2")) + &t("3"))), ""),
            // an empty one, and one without a result, take nothing after them along
            (r#"<w:fldSimple w:instr="PAGE"/>"#.to_string(), ""),
            (mark("begin") + &code("PAGE") + &mark("end"), ""),
            // not closed, or closed as the other kind: nothing is lost
            (page.replace(&mark("end"), ""), "7"),
            (simple("PAGE", &t("7")).replace("</w:fldSimple>", ""), "7"),
            (simple("PAGE", &(t("7") + &mark("end"))).replace("</w:fldSimple>", ""), "7"),
        ] {
            let x = format!("<w:p>{}{x}{}</w:p>", t("앞["), t("]뒤"));
            let got = no_auto_fields(&x);
            assert_eq!(super::xml_text(&got, &["w:t"], &["w:p"], &[], &[], &[]), format!("앞[{want}]뒤\n"), "{x}");
            assert_eq!(super::tags(&got).count(), super::tags(&x).count(), "{x}");
            // cut anywhere: no panic
            for i in (0..x.len()).filter(|&i| x.is_char_boundary(i)) {
                no_auto_fields(&x[..i]);
            }
        }
        assert_eq!(no_auto_fields(""), "");
    }
}

#[cfg(test)]
mod ods_tests {
    use super::*;

    fn read(rows: &str) -> (Vec<Vec<String>>, bool) {
        ods_rows(&format!("<table:table>{rows}</table:table>"), 5, 4).unwrap()
    }

    /// `n` columns of `text`; empty ones without it.
    fn c(n: &str, text: &str) -> String {
        let p = if text.is_empty() { String::new() } else { format!("<text:p>{text}</text:p>") };
        format!(r#"<table:table-cell table:number-columns-repeated="{n}">{p}</table:table-cell>"#)
    }

    fn r(n: &str, cells: &[String]) -> String {
        format!(r#"<table:table-row table:number-rows-repeated="{n}">{}</table:table-row>"#, cells.concat())
    }

    #[test]
    fn places_and_repeats() {
        // columns repeat too, but are no cells; the last cells and rows of a sheet are empty ones
        let head = r#"<table:table-column table:number-columns-repeated="3"/>"#;
        let end = r#"<table:table-row table:number-rows-repeated="1048576"><table:table-cell table:number-columns-repeated="16384"/></table:table-row>"#;
        let (one, two) = (r("1", &[c("1", "a"), c("1", "b"), c("16382", "")]), r("1", &[c("1", "1"), c("1", "2")]));
        let (rows, more) = read(&[head, &one, &two, end].concat());
        assert_eq!(rows, [["a", "b"], ["1", "2"]]);
        assert!(!more);
        // empty cells and rows in between keep their places
        let (rows, more) = read(&[r("1", &[c("2", ""), c("2", "x")]), r("2", &[]), r("2", &[c("1", "y")])].concat());
        assert_eq!(rows, [vec!["", "", "x", "x"], vec![], vec![], vec!["y"], vec!["y"]]);
        assert!(!more);
        // a merged cell, and what it covers
        let (rows, _) = read(r#"<table:table-row><table:table-cell table:number-columns-spanned="3"><text:p>wide</text:p></table:table-cell><table:covered-table-cell table:number-columns-repeated="2"><text:p>old</text:p></table:covered-table-cell><table:table-cell><text:p>z</text:p></table:table-cell></table:table-row>"#);
        assert_eq!(rows, [["wide", "", "", "z"]]);
    }

    #[test]
    fn limits_and_broken_files() {
        assert_eq!(read(&r("1", &[c("4", ""), c("1", "x")])), (vec![], true));
        assert_eq!(read(&[r("5", &[]), r("1", &[c("1", "x")])].concat()), (vec![], true));
        let max = usize::MAX.to_string();
        let (rows, more) = read(&[r(&max, &[c(&max, "x")]), r(&max, &[c("1", "y")])].concat());
        assert!(more);
        assert_eq!(rows, vec![vec!["x"; 4]; 5]);
        for n in ["x", "", "0", "-3", "99999999999999999999999"] {
            assert_eq!(read(&r(n, &[c(n, "x")])), (vec![vec!["x".to_string()]], false), "{n}");
        }
        assert_eq!(read(&r("1", &[c("1", &"가".repeat(CELL_MAX + 9))])).0[0][0].chars().count(), CELL_MAX);
        // cut anywhere: no panic, and what was read before stays
        let xml = ["<table:table>".to_string(), r("1", &[c("1", "가")]), r("1", &[c("1", "나")])].concat();
        for i in (0..=xml.len()).filter(|&i| xml.is_char_boundary(i)) {
            assert_eq!(ods_rows(&xml[..i], 5, 4).is_some(), i >= "<table:table>".len(), "{i}");
        }
        let half = xml.find("나").unwrap();
        assert_eq!(ods_rows(&xml[..half], 5, 4).unwrap().0, [["가"]]);
        assert!(ods_rows("<office:spreadsheet/>", 5, 4).is_none());
        assert_eq!(ods_rows("<table:table/>", 5, 4), Some((vec![], false)));
    }

    #[test]
    fn first_sheet_only() {
        let old = "<table:tracked-changes><table:cell-content-change><table:previous><table:change-track-table-cell><text:p>old</text:p></table:change-track-table-cell></table:previous></table:cell-content-change></table:tracked-changes>";
        let shapes = "<table:shapes><draw:frame><draw:text-box><text:p>box</text:p></draw:text-box></draw:frame></table:shapes>";
        let (one, two) = (r("1", &[c("1", "one")]), r("1", &[c("1", "two")]));
        let xml = format!("{old}<table:table>{shapes}<table:table-header-rows>{one}</table:table-header-rows></table:table><table:table>{two}</table:table>");
        assert_eq!(ods_rows(&xml, 5, 4), Some((vec![vec!["one".to_string()]], false)));
    }

    #[test]
    fn cell_text() {
        for (attrs, body, want) in [
            ("", r#"<text:p>a &amp; <text:span>b</text:span></text:p><text:p>c<text:s text:c="3"/>d<text:tab/>e<text:line-break/>f</text:p>"#, "a & b c d e f"),
            ("", "<office:annotation><dc:creator>me</dc:creator><text:p>note</text:p></office:annotation><text:p>v</text:p>", "v"),
            ("", "<draw:frame><draw:text-box><text:p>box</text:p></draw:text-box></draw:frame><text:p>v</text:p>", "v"),
            // the text shown, not the value behind it
            (r#"office:value-type="date" office:date-value="2026-11-28""#, "<text:p>28.11.26</text:p>", "28.11.26"),
            (r#"office:value-type="float" office:value="3""#, "<text:p/>", ""),
            (r#"office:value-type="string" office:string-value="a &lt; b""#, "", "a < b"),
            (r#"office:value-type="float" office:value="0.30000000000000004""#, "", "0.3"),
            (r#"office:value-type="date" office:date-value="2026-11-28""#, "", "2026-11-28"),
            (r#"office:value-type="boolean" office:boolean-value="true""#, "", "TRUE"),
        ] {
            assert_eq!(ods_cell(&format!("table:table-cell {attrs}"), body), want, "{attrs} {body}");
        }
    }
}

// ---------- HTML and mail ----------

/// Visible text of an HTML page or mail body: scripts and styles dropped, blocks on their own lines.
pub(crate) fn html_text(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    let lower = |s: &str| s.to_ascii_lowercase();
    while let Some(i) = rest.find('<') {
        out.push_str(&unescape(&rest[..i]).replace(['\r', '\n', '\t'], " ")); // the tabs in `out` are the cells' own
        rest = &rest[i + 1..];
        if rest.starts_with("!--") {
            // from right after the '!': "<!-->" is a closed comment too
            let Some(k) = rest[1..].find("-->") else {
                rest = ""; // never closed: hides all that follows, as in a browser
                break;
            };
            rest = &rest[k + 4..];
            continue;
        }
        let Some(j) = rest.find('>') else { break };
        let tag = lower(&rest[..j]);
        rest = &rest[j + 1..];
        let name = tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("").to_string();
        if (name == "script" || name == "style" || name == "head") && !tag.starts_with('/') {
            let end = format!("</{name}");
            match find_ci(rest, &end) {
                Some(k) => rest = &rest[k..],
                None => break,
            }
            continue;
        }
        if matches!(name.as_str(), "br" | "p" | "div" | "tr" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "table" | "blockquote") {
            out.push('\n');
        }
        if name == "td" || name == "th" {
            out.push('\t');
        }
        if name == "li" && !tag.starts_with('/') {
            out.push_str("• ");
        }
    }
    out.push_str(&unescape(rest));
    // trim each line, its runs of spaces one (here, as a run may go across a tag), at most one empty line in a row
    let mut lines: Vec<String> = Vec::new();
    for l in out.lines().map(|l| l.trim().split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")) {
        if !(l.is_empty() && lines.last().is_none_or(|p| p.is_empty())) {
            lines.push(l);
        }
    }
    lines.join("\n").trim().to_string()
}

fn b64(s: &str) -> Vec<u8> {
    let v = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    };
    let bits: Vec<u8> = s.bytes().filter_map(v).collect();
    bits.chunks(4)
        .flat_map(|c| {
            let n = c.iter().fold(0u32, |a, &x| a << 6 | x as u32) << (6 * (4 - c.len()));
            let b = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
            b.into_iter().take(c.len().saturating_sub(1))
        })
        .collect()
}

fn qp(b: &[u8], header: bool) -> Vec<u8> {
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'=' if b.get(i + 1) == Some(&b'\r') || b.get(i + 1) == Some(&b'\n') => {
                i += if b.get(i + 1) == Some(&b'\r') { 3 } else { 2 }; // soft line break
                continue;
            }
            b'=' if i + 2 < b.len() => match (hex(b[i + 1]), hex(b[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push(h << 4 | l);
                    i += 3;
                    continue;
                }
                _ => out.push(b'='),
            },
            b'_' if header => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    out
}

/// %XX as the byte it stands for; a '%' without two hex digits stays as it is.
pub(crate) fn unpercent(b: &[u8]) -> Vec<u8> {
    let hex = |k: usize| b.get(k).and_then(|&c| (c as char).to_digit(16));
    let (mut out, mut k) = (Vec::with_capacity(b.len()), 0);
    while k < b.len() {
        match (b[k], hex(k + 1), hex(k + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h << 4 | l) as u8);
                k += 3;
            }
            (c, ..) => {
                out.push(c);
                k += 1;
            }
        }
    }
    out
}

fn charset_text(b: &[u8], charset: &str) -> String {
    cp_text(b, charset_cp(charset).unwrap_or(0)) // 0: UTF-8 or none
}

/// Text in the code page a mail names by number; none (0), or one Windows can't convert, as UTF-16's: decode_text.
pub(crate) fn cp_text(b: &[u8], cp: u32) -> String {
    if cp_ok(cp) && !matches!(cp, 1200 | 1201) { ansi(b, cp) } else { decode_text(b) }
}

/// A mail's charset name as a Windows code page.
pub(crate) fn charset_cp(charset: &str) -> Option<u32> {
    let cs = charset.trim().trim_matches('"').to_ascii_lowercase();
    let num = |p: &str| cs.strip_prefix(p).and_then(|r| r.parse::<u32>().ok());
    if let Some(cp) = num("windows-").or_else(|| num("cp")).filter(|cp| (1250..=1258).contains(cp)) {
        return Some(cp);
    }
    if let Some(n) = num("iso-8859-").or_else(|| num("iso8859-")) {
        // only those Windows has: no 28600-28602 or 28604
        return match n {
            1 => Some(1252),
            2..=9 => Some(28590 + n),
            11 => Some(874),
            13 => Some(28603),
            15 => Some(28605),
            _ => None,
        };
    }
    Some(match cs.as_str() {
        "euc-kr" | "ks_c_5601-1987" | "cp949" | "x-windows-949" | "ks_c_5601" => 949,
        "iso-2022-jp" => 50220,
        "shift_jis" | "shift-jis" | "cp932" | "ms932" | "windows-31j" | "sjis" | "x-sjis" => 932,
        "euc-jp" => 20932,
        "gb2312" | "gbk" => 936,
        "gb18030" => 54936,
        "big5" | "big5-hkscs" => 950,
        "latin1" | "us-ascii" | "ascii" => 1252,
        "tis-620" => 874,
        "koi8-r" | "koi8r" => 20866,
        "koi8-u" => 21866,
        _ => return None,
    })
}

/// "=?UTF-8?B?7JWI64WV?= there" -> "안녕 there". Words next to each other in one charset become text
/// together: mailers cut long ones in the middle of a character.
pub(crate) fn mime_words(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    let mut last_word = false;
    let mut run = ("", Vec::new()); // charset and bytes of the words not yet in `out`
    let flush = |out: &mut String, run: &mut (&str, Vec<u8>)| {
        out.push_str(&charset_text(&run.1, run.0));
        run.1.clear();
    };
    while let Some(i) = rest.find("=?") {
        let gap = &rest[..i];
        if !(last_word && gap.trim().is_empty()) {
            flush(&mut out, &mut run);
            out.push_str(gap);
        }
        let w = &rest[i + 2..];
        let parts: Vec<&str> = w.splitn(3, '?').collect();
        let Some(end) = parts.get(2).and_then(|t| t.find("?=")) else {
            // no "?=" anywhere after this one, so no later word can close either: the rest is plain text
            // (searching again from each "=?" was quadratic on a header of unclosed ones)
            flush(&mut out, &mut run);
            out.push_str("=?");
            out.push_str(w);
            return out;
        };
        let (cs, enc, text) = (parts[0], parts[1], &parts[2][..end]);
        let raw = if enc.eq_ignore_ascii_case("b") { b64(text) } else { qp(&latin(text), true) };
        let cs = cs.split('*').next().unwrap_or(cs);
        if !cs.eq_ignore_ascii_case(run.0) {
            flush(&mut out, &mut run);
            run.0 = cs;
        }
        run.1.extend(raw);
        rest = &parts[2][end + 2..];
        last_word = true;
    }
    flush(&mut out, &mut run);
    out.push_str(rest);
    out
}

fn split_head(m: &str) -> (&str, &str) {
    for sep in ["\r\n\r\n", "\n\n"] {
        if let Some(i) = m.find(sep) {
            return (&m[..i], &m[i + sep.len()..]);
        }
    }
    (m, "")
}

/// Unfolded header lines as (lowercase name, value).
fn headers(h: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for l in h.lines() {
        if (l.starts_with(' ') || l.starts_with('\t')) && !out.is_empty() {
            let last = out.last_mut().unwrap();
            last.1.push(' ');
            last.1.push_str(l.trim());
        } else if let Some((k, v)) = l.split_once(':') {
            out.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    out
}

/// A header value's parameters as (lowercase name, value). A quoted value may hold ';', \" and \\;
/// one never closed runs to the end.
fn params(v: &str) -> Vec<(String, String)> {
    fn after_semi(s: &str) -> &str { s.split_once(';').map_or("", |(_, r)| r) }
    let mut out = Vec::new();
    let mut rest = after_semi(v);
    while !rest.is_empty() {
        let end = rest.find([';', '=']).unwrap_or(rest.len());
        let key = rest[..end].trim().to_ascii_lowercase();
        let Some(val) = rest[end..].strip_prefix('=') else {
            rest = after_semi(rest);
            continue;
        };
        let val = val.trim_start();
        let mut text = String::new();
        if let Some(q) = val.strip_prefix('"') {
            rest = "";
            let mut it = q.char_indices();
            while let Some((i, c)) = it.next() {
                match c {
                    '"' => {
                        rest = after_semi(&q[i + 1..]);
                        break;
                    }
                    // any other backslash is the name's own ("C:\dir\a.pdf")
                    '\\' if q[i + 1..].starts_with(['"', '\\']) => text.extend(it.next().map(|(_, c)| c)),
                    _ => text.push(c),
                }
            }
        } else {
            text.push_str(val.split(';').next().unwrap_or("").trim().trim_matches('"'));
            rest = after_semi(val);
        }
        out.push((key, text));
    }
    out
}

fn param(v: &str, name: &str) -> Option<String> {
    params(v).into_iter().find(|(k, _)| k == name).map(|(_, val)| val)
}

/// A file name parameter: name*=UTF-8''%EB… or its numbered pieces name*0*=…; name*1=… (RFC 2231), else plain name=.
fn file_param(v: &str, name: &str) -> Option<String> {
    let ps = params(v);
    let get = |k: &str| ps.iter().find(|(n, _)| n == k).map(|(_, val)| val.as_str());
    let star = format!("{name}*");
    // (number, %XX-encoded, value)
    let mut pieces: Vec<(usize, bool, &str)> = match get(&star) {
        Some(val) => vec![(0, true, val)],
        None => ps
            .iter()
            .filter_map(|(k, val)| {
                let n = k.strip_prefix(&star)?;
                let num = n.strip_suffix('*').unwrap_or(n);
                Some((num.parse().ok()?, num != n, val.as_str()))
            })
            .collect(),
    };
    pieces.sort_by_key(|p| p.0); // stable: of two with one number, the first stays
    pieces.dedup_by_key(|p| p.0);
    let (mut raw, mut charset) = (Vec::new(), "");
    for (i, &(num, coded, mut val)) in pieces.iter().enumerate() {
        if num != i {
            break; // one is missing
        }
        if !coded {
            raw.extend(latin(val));
            continue;
        }
        if i == 0 {
            // charset'language'text
            if let Some((cs, (_, text))) = val.split_once('\'').and_then(|(cs, r)| Some((cs, r.split_once('\'')?))) {
                (charset, val) = (cs, text);
            }
        }
        raw.extend(unpercent(&latin(val)));
    }
    let text = if raw.is_empty() { mime_words(&latin_bytes_as_text(get(name)?)) } else { charset_text(&raw, charset) };
    let text = text.replace(char::is_control, " "); // names are listed on one line
    Some(text.trim().to_string()).filter(|t| !t.is_empty())
}

/// A mail's Subject, From, To, Cc and Date, each as (English label, Korean label, value).
pub(crate) type MailHead = Vec<(&'static str, &'static str, String)>;

pub(crate) const MAIL_HEAD: [(&str, &str); 5] = [("Subject", "제목"), ("From", "보낸 사람"), ("To", "받는 사람"), ("Cc", "참조"), ("Date", "날짜")];

fn mail_head(all: &[(String, String)]) -> MailHead {
    let get = |key: &str| all.iter().find(|(n, _)| n.eq_ignore_ascii_case(key)).map(|(_, v)| v);
    MAIL_HEAD.into_iter().filter_map(|(en, ko)| Some((en, ko, mime_words(&latin_bytes_as_text(get(en)?))))).collect()
}

/// A mail inside another, as it stands in that one's body under a line; None when nothing is in it. Values without
/// labels: find in files would find "Subject" in every forwarded mail.
pub(crate) fn mail_inside(head: MailHead, body: Option<String>) -> Option<String> {
    let head: Vec<String> = head.into_iter().map(|(.., v)| v).filter(|v| !v.is_empty()).collect();
    let parts: Vec<String> = (!head.is_empty()).then(|| head.join("\n")).into_iter().chain(body).collect();
    (!parts.is_empty()).then(|| format!("────────\n{}", parts.join("\n\n")))
}

/// The readable body of a MIME part and its rank: text/plain 2, HTML as text or a mail inside this one 1, any other
/// text (a calendar) 0; None when blank. Attachments' names listed, "" for one without.
/// `depth`: how many multiparts and mails deep; past MIME_DEPTH the nesting is someone's stack-overflow bomb, not mail.
fn mime_body(head: &[(String, String)], body: &str, files: &mut Vec<String>, depth: u32) -> Option<(u8, String)> {
    let get = |k: &str| head.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let ctype = get("content-type").unwrap_or("text/plain");
    let kind = ctype.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let disp = get("content-disposition").unwrap_or("");
    let is_text = kind.starts_with("text/");
    let headers_only = kind == "text/rfc822-headers"; // how many servers return a mail
    let mail = headers_only || kind == "message/rfc822" || kind == "message/global";
    let attached = disp.to_ascii_lowercase().starts_with("attachment");
    if attached || !is_text {
        let unnamed = || (attached && depth > 0).then(String::new);
        if let Some(name) = file_param(disp, "filename").or_else(|| file_param(ctype, "name")).or_else(unnamed) {
            files.push(name);
            // a mail that is nothing but one text "attachment" still shows that text
            if !mail && (depth > 0 || !is_text) {
                return None;
            }
        }
    }
    let multipart = kind.starts_with("multipart/");
    if (multipart || mail) && depth >= MIME_DEPTH {
        return None;
    }
    if multipart {
        let b = param(ctype, "boundary")?;
        let mark = format!("--{b}");
        let one_of = kind == "multipart/alternative";
        let mut best: Option<(u8, String)> = None;
        for part in body.split(&mark).skip(1) {
            if part.starts_with("--") {
                break;
            }
            let (h, b) = split_head(part.trim_start_matches(['\r', '\n']));
            let Some((rank, t)) = mime_body(&headers(h), b, files, depth + 1) else { continue };
            match &mut best {
                // parts that follow each other (a list's footer, text between pictures) are all the body
                Some((r, all)) if !one_of && *r > 0 && rank > 0 => {
                    all.push_str("\n\n");
                    all.push_str(t.trim_start_matches(['\r', '\n']));
                    *r = rank.max(*r);
                }
                Some((r, _)) if rank <= *r => {} // the first of each kind wins
                _ => best = Some((rank, t)),
            }
        }
        return best;
    }
    if !is_text && !mail {
        return None;
    }
    let decoded = match get("content-transfer-encoding").map(|e| e.to_ascii_lowercase()) {
        Some(e) if e == "base64" => Some(b64(body)),
        Some(e) if e == "quoted-printable" => Some(qp(&latin(body), false)),
        _ => None,
    };
    if mail {
        let decoded: Option<String> = decoded.map(|b| b.into_iter().map(char::from).collect());
        let (h, b) = split_head(decoded.as_deref().unwrap_or(body).trim_start_matches(['\r', '\n']));
        let all = headers(h);
        let text = if headers_only { None } else { mime_body(&all, b, files, depth + 1) }.map(|(_, t)| t);
        return mail_inside(mail_head(&all), text).map(|t| (1, t));
    }
    let raw = decoded.unwrap_or_else(|| latin(body));
    let text = charset_text(&raw, &param(ctype, "charset").unwrap_or_default());
    let (rank, text) = match kind.as_str() {
        "text/plain" => (2, text.trim_end().to_string()),
        "text/html" => (1, html_text(&text)),
        _ => (0, text.trim_end().to_string()),
    };
    (!text.is_empty()).then_some((rank, text))
}

/// An .eml, or an Outlook .msg (msg_read), taken apart. `mail`: it has a header mails have; `files`: its attachments'
/// names, "" for one without.
pub(crate) struct Eml { pub(crate) mail: bool, pub(crate) head: MailHead, pub(crate) files: Vec<String>, pub(crate) body: String }

fn eml_parts(raw: &[u8]) -> Eml {
    // headers are ASCII (or should be); bodies decode by their own charset, so read as Latin-1 to keep bytes
    let m: String = raw.iter().map(|&b| b as char).collect();
    let (h, body) = split_head(&m);
    let all = headers(h);
    let head = mail_head(&all);
    let mut files = Vec::new();
    let body = mime_body(&all, body, &mut files, 0).map(|(_, t)| t).unwrap_or_default();
    Eml { mail: !head.is_empty() || all.iter().any(|(n, _)| n == "content-type"), head, files, body }
}

/// An .eml as readable text (mail_text).
pub(crate) fn eml_text(raw: &[u8], ko: bool) -> String { mail_text(eml_parts(raw), ko) }

/// A mail as readable text: Subject, From, To, Cc, Date, attachments, then the body.
pub(crate) fn mail_text(Eml { head, files, body, .. }: Eml, ko: bool) -> String {
    let mut out = String::new();
    for (en, k, v) in head {
        out += &format!("{}: {v}\n", if ko { k } else { en });
    }
    if !files.is_empty() {
        let unnamed = if ko { "(이름 없음)" } else { "(unnamed)" };
        let names: Vec<&str> = files.iter().map(|f| if f.is_empty() { unnamed } else { f.as_str() }).collect();
        out += &format!("{}: {}\n", if ko { "첨부" } else { "Attachments" }, names.join(", "));
    }
    out.push('\n');
    out.push_str(&body);
    out
}

/// What Alt+F7 searches of an .eml, or a saved web page (.mht, a mail inside): eml_text without its labels, or "Subject"
/// would be found in every mail. None: not a mail (UTF-16 text, notes named .eml), to be searched as the text it is.
pub(crate) fn mail_words(raw: &[u8]) -> Option<String> { bare_mail(eml_parts(raw)) }

/// mail_text without its labels, for mail_words and an Outlook .msg.
pub(crate) fn bare_mail(Eml { mail, head, files, body }: Eml) -> Option<String> {
    // the sender browsers give every page they save (<Saved by Blink>, "Saved by Windows Internet Explorer 8"), with no
    // address in it: "saved" would find them all
    let browser = |v: &str| v.trim_start_matches(['<', '"']).starts_with("Saved by ") && !v.contains('@');
    let head = head.into_iter().filter(|(en, _, v)| *en != "From" || !browser(v)).map(|(.., v)| v);
    let lines: Vec<String> = head.chain(files).chain([body]).collect();
    mail.then(|| lines.join("\n"))
}

// Back to the bytes of text read one byte per char (eml_parts).
fn latin(s: &str) -> Vec<u8> {
    s.chars().map(|c| c as u32 as u8).collect()
}

// A header value read byte-per-char: raw UTF-8 (allowed by newer mailers) back to text.
fn latin_bytes_as_text(v: &str) -> String {
    decode_text(&latin(v))
}

#[cfg(test)]
mod mail_tests {
    use super::{eml_text, file_param, html_text, mail_words, mime_words, param, unescape};

    fn name(v: &str) -> Option<String> { file_param(v, "filename") }
    // a header value as eml_parts reads it: one char per byte
    fn bytes(s: &str) -> String { s.bytes().map(|b| b as char).collect() }

    #[test]
    fn quoted_params() {
        assert_eq!(name(r#"attachment; filename="a; b.pdf"; size=3"#).unwrap(), "a; b.pdf");
        assert_eq!(name(r#"attachment; filename="a \"b\" \\ c.pdf""#).unwrap(), r#"a "b" \ c.pdf"#);
        assert_eq!(name(r#"attachment; filename="C:\dir\a.pdf""#).unwrap(), r"C:\dir\a.pdf");
        assert_eq!(name(r#"attachment; filename="open; end.pdf"#).unwrap(), "open; end.pdf");
        let v = r#"multipart/mixed; x; name="p; boundary=no"; Boundary = "b=1" ; charset=utf-8;"#;
        assert_eq!((param(v, "boundary").unwrap(), param(v, "charset").unwrap()), ("b=1".into(), "utf-8".into()));
        assert_eq!(param("text/plain", "charset"), None);
    }

    #[test]
    fn attachment_names() {
        assert_eq!(name("attachment; filename*=UTF-8''%ED%95%9C%EA%B8%80%20a.pdf").unwrap(), "한글 a.pdf");
        assert_eq!(name("attachment; filename=\"__.pdf\"; filename*=utf-8'ko'%ED%95%9C.pdf").unwrap(), "한.pdf");
        // out of order, cut inside a character, one piece not encoded
        let v = "attachment; filename*2=\"100%25.pdf\"; filename*1*=%9C; filename*0*=UTF-8''%ED%95";
        assert_eq!(name(v).unwrap(), "한100%25.pdf");
        assert_eq!(name(&bytes("attachment; filename=\"한글.pdf\"")).unwrap(), "한글.pdf");
        assert_eq!(name("attachment; filename=\"=?UTF-8?B?7ZWc?=.pdf\"").unwrap(), "한.pdf");
        assert_eq!(name("attachment; filename*=UTF-8''a%0D%0Ab%00.pdf").unwrap(), "a  b .pdf");
        assert_eq!((name("attachment"), name("attachment; filename=\"\"")), (None, None));
    }

    #[cfg(windows)] // needs Windows' code pages
    #[test]
    fn korean_code_page_name() {
        assert_eq!(name("attachment; filename*=EUC-KR''%C7%D1%B1%DB.pdf").unwrap(), "한글.pdf");
    }

    #[test]
    fn odd_names_end() {
        assert_eq!(name("attachment; filename*=UTF-8''100%+f%zz%4").unwrap(), "100%+f%zz%4");
        assert_eq!(name("attachment; filename*0=a; filename*0=x; filename*2=c; filename*4000000000=d").unwrap(), "a");
        assert_eq!(name("attachment; filename*1=b; filename=whole.txt").unwrap(), "whole.txt");
        let many: String = (0..50_000).rev().map(|i| format!("; filename*{i}*=%41")).collect();
        assert_eq!(name(&format!("attachment{many}")).unwrap(), "A".repeat(50_000));
    }

    #[test]
    fn words_cut_inside_a_character() {
        // 안녕 = EC 95 88 EB 85 95, cut after the fourth byte
        assert_eq!(mime_words("=?UTF-8?B?7JWI6w==?=\t=?utf-8?Q?=85=95?= hi"), "안녕 hi");
        assert_eq!(mime_words("=?UTF-8?Q?a?= - =?UTF-8?Q?b?= =?us-ascii?Q?c?="), "a - bc");
    }

    #[test]
    fn attached_text_is_not_the_body() {
        let mail = |part: &str| {
            format!("Subject: s\r\nContent-Type: multipart/mixed; boundary=X\r\n\r\n--X\r\nContent-Type: text/html\r\n\r\n<p>body</p>\r\n--X\r\n{part}\r\n\r\nfile text\r\n--X--\r\n").into_bytes()
        };
        let named = mail("Content-Type: text/plain\r\nContent-Disposition: attachment;\r\n filename*=UTF-8''%ED%95%9C.txt");
        assert_eq!(eml_text(&named, false), "Subject: s\nAttachments: 한.txt\n\nbody");
        let unnamed = mail("Content-Type: text/plain\r\nContent-Disposition: attachment");
        assert_eq!(eml_text(&unnamed, false), "Subject: s\nAttachments: (unnamed)\n\nbody");
        assert_eq!(eml_text(&unnamed, true), "제목: s\n첨부: (이름 없음)\n\nbody");
        // a mail that is one text part keeps showing it
        let single = |disp: &str| eml_text(format!("Subject: s\r\nContent-Disposition: {disp}\r\n\r\nhello").as_bytes(), false);
        assert_eq!(single("attachment"), "Subject: s\n\nhello");
        assert_eq!(single("attachment; filename*=UTF-8''a.txt"), "Subject: s\nAttachments: a.txt\n\nhello");
    }

    // A multipart/`kind` of (header lines after "Content-Type: ", body) parts, without its own "Content-Type: ".
    fn multi(kind: &str, mark: &str, parts: &[(&str, &str)]) -> (String, String) {
        let body: String = parts.iter().map(|(h, b)| format!("--{mark}\r\nContent-Type: {h}\r\n\r\n{b}\r\n")).collect();
        (format!("multipart/{kind}; boundary={mark}"), format!("{body}--{mark}--\r\n"))
    }

    #[test]
    fn body_choice() {
        const P: &str = "text/plain; charset=utf-8";
        const H: &str = "text/html; charset=utf-8";
        const CAL: (&str, &str) = ("text/calendar; method=REQUEST", "BEGIN:VCALENDAR");
        const PIC: (&str, &str) = ("image/png", "iVBO");
        let (alt_type, alt_body) = multi("alternative", "A", &[(P, " \r\n"), (H, "<p>inner</p>")]);
        let (rel_type, rel_body) = multi("related", "R", &[(H, "<p>rel</p>"), PIC]);
        for (what, kind, parts, want) in [
            ("blank plain", "alternative", vec![(P, " \r\n\t\r\n"), (H, "<p>html</p>")], "html"),
            ("both", "alternative", vec![(H, "<p>html</p>"), (P, "plain"), (P, "second")], "plain"),
            ("blank html", "alternative", vec![(H, "<p>&nbsp;</p>"), CAL], "BEGIN:VCALENDAR"),
            ("invitation", "alternative", vec![CAL, (H, "<p>meet</p>")], "meet"),
            ("only a calendar", "mixed", vec![CAL, ("text/x-other", "other")], "BEGIN:VCALENDAR"),
            ("calendar beside a body", "mixed", vec![CAL, (H, "<p>meet</p>"), CAL], "meet"),
            ("list footer", "mixed", vec![(H, "<p>html</p>"), (P, "\r\n-- \r\nfooter")], "html\n\n-- \r\nfooter"),
            ("text around a picture", "mixed", vec![(P, "one"), PIC, (P, ""), (P, "two")], "one\n\ntwo"),
            // not marked as an attachment: shown after the body, not listed
            ("inline file", "mixed", vec![(P, "body"), ("text/plain; name=a.log\r\nContent-Disposition: inline; filename=a.log", "log")], "body\n\nlog"),
            ("html in related", "related", vec![(H, "<p>html</p>"), PIC], "html"),
            ("nested", "mixed", vec![(alt_type.as_str(), alt_body.as_str()), (P, "footer")], "inner\n\nfooter"),
            ("related in alternative", "alternative", vec![(P, ""), (rel_type.as_str(), rel_body.as_str())], "rel"),
            ("nothing", "mixed", vec![(P, " "), PIC], ""),
        ] {
            let (ctype, body) = multi(kind, "X", &parts);
            let t = eml_text(format!("Subject: s\r\nContent-Type: {ctype}\r\n\r\n{body}").as_bytes(), false);
            assert_eq!(t, format!("Subject: s\n\n{want}"), "{what}");
        }
    }

    // A mail inside a mail: forwarded as an attachment, returned by a server, several sent in one.
    #[test]
    fn mail_in_mail() {
        const P: (&str, &str) = ("text/plain; charset=utf-8", "outer");
        const NAMED: &str = "message/rfc822; name=\"fw.eml\"\r\nContent-Disposition: attachment; filename=\"fw.eml\"";
        const HEAD: &str = "Subject: =?UTF-8?B?6rOE7JW97ISc?=\r\nFrom: a@b.c\r\nTo: d@e.f\r\nCc: g@h.i\r\nDate: Fri, 1 Jan 2027\r\n";
        const TOP: &str = "────────\n계약서\na@b.c\nd@e.f\ng@h.i\nFri, 1 Jan 2027";
        const PDF: (&str, &str) = ("application/pdf; name=r.pdf", "JVBE");
        let inner = format!("\r\n{HEAD}Content-Type: text/plain; charset=utf-8\r\n\r\n안녕");
        let (ctype, body) = multi("mixed", "IN", &[PDF]);
        let only_file = format!("{HEAD}Content-Type: {ctype}\r\n\r\n{body}");
        let mail = |parts: &[(&str, &str)]| {
            let (ctype, body) = multi("mixed", "X", parts);
            format!("Subject: s\r\nContent-Type: {ctype}\r\n\r\n{body}").into_bytes()
        };
        for (what, parts, files, want) in [
            ("forwarded", vec![P, (NAMED, inner.as_str())], "fw.eml", format!("outer\n\n{TOP}\n\n안녕")),
            ("no name", vec![P, ("message/rfc822", &inner)], "", format!("outer\n\n{TOP}\n\n안녕")),
            ("no outer body", vec![(P.0, ""), ("message/global", &inner)], "", format!("{TOP}\n\n안녕")),
            // "Subject: 안녕", a blank line, "hi"
            ("base64", vec![P, ("message/rfc822\r\nContent-Transfer-Encoding: base64", "U3ViamVjdDog7JWI\r\n64WVDQoNCmhp")], "", "outer\n\n────────\n안녕\n\nhi".into()),
            ("quoted-printable", vec![P, ("message/rfc822\r\nContent-Transfer-Encoding: quoted-printable", "Subject: a=3Db\r\n\r\none =\r\nline")], "", "outer\n\n────────\na=b\n\none line".into()),
            ("only a file in it", vec![P, (NAMED, &only_file)], "fw.eml, r.pdf", format!("outer\n\n{TOP}")),
            ("headers returned", vec![P, ("message/delivery-status", "Action: failed"), ("text/rfc822-headers", HEAD)], "", format!("outer\n\n{TOP}")),
            ("blank", vec![P, ("message/rfc822", "")], "", "outer".into()),
            ("other files", vec![P, PDF, ("text/plain\r\nContent-Disposition: attachment; filename=a.txt", "file")], "r.pdf, a.txt", "outer".into()),
        ] {
            let files = if files.is_empty() { String::new() } else { format!("Attachments: {files}\n") };
            assert_eq!(eml_text(&mail(&parts), false), format!("Subject: s\n{files}\n{want}"), "{what}");
        }
        // no "Subject" of ours
        assert_eq!(mail_words(&mail(&[P, (NAMED, &inner)])).unwrap(), format!("s\nfw.eml\nouter\n\n{TOP}\n\n안녕"));
    }

    #[test]
    fn mail_in_mail_nesting() {
        let nested = |n: usize| eml_text(("Content-Type: message/rfc822\r\n\r\n".repeat(n) + "Subject: x\r\n\r\ndeep").as_bytes(), false);
        assert!(nested(16).ends_with("deep"));
        assert!(!nested(17).contains("deep") && !nested(20_000).contains("deep"));
        // in turn with multiparts: one count for both
        let turns = |n: usize| {
            let m: String = (0..n).map(|k| format!("Content-Type: multipart/mixed; boundary=L{k:05}\r\n\r\n--L{k:05}\r\nContent-Type: message/rfc822\r\n\r\n")).collect();
            eml_text((m + "Subject: x\r\n\r\ndeep").as_bytes(), false)
        };
        assert!(turns(8).ends_with("deep"));
        assert!(!turns(9).contains("deep") && !turns(20_000).contains("deep"));
    }

    #[test]
    fn words_to_search() {
        const B64: &str = "text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64";
        const QP: &str = "text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable";
        const PDF: &str = "application/pdf\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"=?UTF-8?B?6rKs7KCB7IScLnBkZg==?=\"";
        const HEAD: &str = "Message-ID: <x1>\r\nSubject: =?UTF-8?B?6rOE7JW97IScIOqygO2GoA==?=\r\nFrom: =?UTF-8?B?7ZmN6ri464+Z?= <a@b.c>\r\nTo: d@e.f\r\n";
        let words = |parts: &[(&str, &str)]| {
            let (ctype, body) = multi("mixed", "X", parts);
            mail_words(format!("{HEAD}Content-Type: {ctype}\r\n\r\n{body}").as_bytes()).unwrap()
        };
        let top = "계약서 검토\n홍길동 <a@b.c>\nd@e.f\n";
        // the attachment by its name, not by the letters it is stored as; no labels
        let t = words(&[(B64, "7JWI64WV7ZWY7IS47JqUCuqzhOyVveyEnCDrs7Trg4Xri4jri6Q="), (PDF, "JVBEneedle")]);
        assert_eq!(t, format!("{top}견적서.pdf\n안녕하세요\n계약서 보냅니다"));
        assert_eq!(words(&[(QP, "the agree=\r\nment =EA=B3=84=EC=95=\r\n=BD=EC=84=9C")]), format!("{top}the agreement 계약서"));
        assert_eq!(words(&[("text/html; charset=utf-8", "<p>계약<b>서</b></p>")]), format!("{top}계약서"));
        // one without a name adds no word of ours
        assert_eq!(words(&[("text/plain", "body"), ("text/plain\r\nContent-Disposition: attachment", "file")]), format!("{top}\nbody"));
        // no subject or sender, but a mail; and files that aren't
        assert_eq!(mail_words(format!("Content-Type: {B64}\r\n\r\naGk=").as_bytes()).as_deref(), Some("hi"));
        let wide: Vec<u8> = "\u{FEFF}Subject: x\r\n\r\nhi".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!((mail_words(&wide), mail_words(b"notes\n10:30 lunch"), mail_words(b"")), (None, None, None));
    }

    // A page as Chrome and Edge save it (.mhtml): no charset on the HTML, its styles and pictures in parts after it.
    #[test]
    fn saved_page_words() {
        let page = concat!(
            "From: <Saved by Blink>\r\nSnapshot-Content-Location: https://example.com/a\r\nSubject: =?utf-8?Q?=EC=98=81=EC=88=98=EC=A6=9D?=\r\n",
            "Date: Fri, 1 Jan 2027 00:00:00 -0000\r\nMIME-Version: 1.0\r\nContent-Type: multipart/related;\r\n\ttype=\"text/html\";\r\n\tboundary=\"----MultipartBoundary--x----\"\r\n\r\n\r\n",
            "------MultipartBoundary--x----\r\nContent-Type: text/html\r\nContent-ID: <frame-1@mhtml.blink>\r\nContent-Transfer-Encoding: quoted-printable\r\nContent-Location: https://example.com/a\r\n\r\n",
            "<!DOCTYPE html><html><head><meta http-equiv=3D\"Content-Type\" content=3D\"text/html; charset=3DUTF-8\"></head><body><p class=3D\"x\">=EA=B3=84=EC=95=BD<b>=EC=84=\r\n=9C</b>\r\n  =ED=99=95=EC=9D=B8</p></body></html>\r\n",
            "------MultipartBoundary--x----\r\nContent-Type: text/css\r\nContent-Transfer-Encoding: quoted-printable\r\nContent-Location: cid:css-1@mhtml.blink\r\n\r\n.x { color: red; }\r\n",
            "------MultipartBoundary--x----\r\nContent-Type: image/png\r\nContent-Transfer-Encoding: base64\r\nContent-Location: https://example.com/a.png\r\n\r\niVBO\r\n",
            "------MultipartBoundary--x------\r\n"
        );
        assert_eq!(mail_words(page.as_bytes()).unwrap(), "영수증\nFri, 1 Jan 2027 00:00:00 -0000\n계약서 확인");
        // Internet Explorer's names for itself; a subject or a person that starts the same stays
        for (head, want) in [
            ("From: <Saved by Microsoft Internet Explorer 5>", "hi"),
            ("From: \"Saved by Windows Internet Explorer 8\"", "hi"),
            ("Subject: Saved by the bell", "Saved by the bell\nhi"),
            ("From: \"Saved by Grace\" <a@b.c>", "\"Saved by Grace\" <a@b.c>\nhi"),
        ] {
            let t = mail_words(format!("{head}\r\nContent-Type: text/plain\r\n\r\nhi").as_bytes()).unwrap();
            assert_eq!(t, want, "{head}");
        }
    }

    #[cfg(windows)] // needs Windows' code pages
    #[test]
    fn saved_page_in_korean_code_page() {
        // as Word and Internet Explorer save it
        let page = concat!(
            "MIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=\"----=_NextPart_01D\"\r\n\r\nA single file web page.\r\n\r\n",
            "------=_NextPart_01D\r\nContent-Location: file:///C:/a.htm\r\nContent-Transfer-Encoding: quoted-printable\r\nContent-Type: text/html; charset=\"ks_c_5601-1987\"\r\n\r\n",
            "<html><body><p class=3DMsoNormal>=B9=D9=\r\n<span lang=3DEN-US>=B4=C3</span></p></body></html>\r\n\r\n------=_NextPart_01D--\r\n"
        );
        assert_eq!(mail_words(page.as_bytes()).as_deref(), Some("바늘"));
    }

    #[test]
    fn html_spaces() {
        for (html, want) in [
            ("<p>계약 내용을\r\n확인</p>", "계약 내용을 확인"),
            ("<p>a\r\n\t  b</p>", "a b"),
            // across a tag
            ("<p>a <b> b</b>\r\n <i>c</i></p>", "a b c"),
            ("<p>a&nbsp;&nbsp;b</p>", "a b"),
            // a cell's tabs stay, the source's own don't
            ("<table><tr><td>a\tb</td><td>c</td></tr>\r\n<tr><td>d</td></tr></table>", "a b\t\tc\n\nd"),
            // no tag after it: its lines stay
            ("one\r\ntwo\r\n\r\nthree  four", "one\ntwo\n\nthree four"),
        ] {
            assert_eq!(html_text(html), want, "{html}");
        }
    }

    #[test]
    fn html_comments() {
        for (html, want) in [
            ("a<!--[if mso]><table><tr><td>Button</td></tr></table><![endif]-->b", "ab"),
            ("a<!--[if !mso]><!--> all <!--<![endif]-->b", "a all b"),
            ("a<!-- x > y <p>z</p> -->b", "ab"),
            ("a<!-->b<!--->c<!---->d", "abcd"),
            ("a<p>b</p><!-- open <p>c</p> > d", "a\nb"),
            ("a<!DOCTYPE html>b", "ab"),
        ] {
            assert_eq!(html_text(html), want, "{html}");
        }
        assert_eq!(html_text(&("a".to_string() + &"<!--".repeat(50_000))), "a");
    }

    #[test]
    fn named_characters() {
        let all = "&lsquo;&rsquo;&ldquo;&rdquo;&ndash;&mdash;&hellip;&bull;&middot;&copy;&reg;&trade;&euro;&laquo;&raquo;&times;&deg;";
        assert_eq!(unescape(all), "‘’“”–—…•·©®™€«»×°");
        assert_eq!(unescape("a&zwnj;&zwj;&shy;b"), "ab");
        assert_eq!(unescape("&unknown; &Rsquo; & &rsquo"), "&unknown; &Rsquo; & &rsquo");
        assert_eq!(unescape("&amp;rsquo; &amp;shy;"), "&rsquo; &shy;"); // unescaped once only
        assert_eq!(html_text("<div>&zwnj;&nbsp;&zwnj;&nbsp;</div><p>don&rsquo;t</p>"), "don’t");
    }
}

// ---------- Word 97–2003's own .doc ([MS-DOC]) ----------

const DOC_CHARS: usize = 32 << 20; // Word's own limit for a document's text
// bytes 0x80 to 0x9F of an 8-bit piece ([MS-DOC] FcCompressed); any other byte is its own character
const DOC_HIGH: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8D}Ž\u{8F}\u{90}‘’“”•–—˜™š›œ\u{9D}žŸ";

/// A Word 97–2003 document's words from its WordDocument, 0Table and 1Table streams: body, footnotes, headers, comments
/// and text boxes in the order stored; text deleted under change tracking and hidden text too, as only the formatting
/// tells them apart. None: a password, Word 95 or earlier, or damaged.
pub(crate) fn doc_words(word: &[u8], table0: &[u8], table1: &[u8]) -> Option<String> {
    let flags = le16(word, 0x0A);
    // 0xC0: made by Explorer's New menu; Word 97 itself writes 0xC1
    if le16(word, 0) != 0xA5EC || le16(word, 2) < 0xC0 || flags & 0x100 != 0 {
        return None;
    }
    let table = if flags & 0x200 != 0 { table1 } else { table0 };
    let mut clx = table.get(le32(word, 0x1A2) as usize..)?.get(..le32(word, 0x1A6) as usize)?;
    while let [1, rest @ ..] = clx {
        clx = rest.get(2 + le16(rest, 0) as usize..)?; // formatting
    }
    let [2, rest @ ..] = clx else { return None };
    // n + 1 character positions, then where each of the n pieces is
    let plc = rest.get(4..)?.get(..le32(rest, 0) as usize)?;
    let n = Some(plc.len().checked_sub(4)? / 12).filter(|&n| n > 0)?;
    let mut left = DOC_CHARS;
    let mut out = String::new();
    let mut fields: Vec<Option<usize>> = Vec::new(); // the open ones: where the command starts in `out`, None past it
    for i in 0..n {
        let len = le32(plc, i * 4 + 4).checked_sub(le32(plc, i * 4))? as usize;
        left = left.checked_sub(len)?;
        let fc = le32(plc, (n + 1) * 4 + i * 8 + 2) as usize;
        let at = fc & 0x3FFF_FFFF;
        let text = if fc & 0x4000_0000 != 0 {
            let high = |b: u8| DOC_HIGH.chars().nth((b - 0x80) as usize).unwrap_or(b as char);
            word.get(at / 2..)?.get(..len)?.iter().map(|&b| if matches!(b, 0x80..=0x9F) { high(b) } else { b as char }).collect()
        } else {
            utf16(word.get(at..)?.get(..len * 2)?, false)
        };
        for c in text.chars() {
            match c {
                // a field: its command goes once its result, or its end, is there
                '\x13' => fields.push(Some(out.len())),
                '\x14' => if let Some(at) = fields.last_mut().and_then(Option::take) { out.truncate(at) },
                '\x15' => if let Some(Some(at)) = fields.pop() { out.truncate(at) },
                // a cell's end; the row has one more of its own
                '\x07' if out.ends_with('\t') => {
                    out.pop();
                    out.push('\n');
                }
                '\x07' => out.push('\t'),
                '\r' | '\x0B' | '\x0C' | '\x0E' => out.push('\n'),
                '\x1E' => out.push('-'),
                '\t' => out.push(c),
                c if c < ' ' => {} // pictures, note marks, optional hyphens
                c => out.push(c),
            }
        }
    }
    Some(out)
}

#[cfg(test)]
pub(crate) use doc_tests::streams as doc_streams;

#[cfg(test)]
mod doc_tests {
    use super::doc_words;

    /// The WordDocument and 1Table streams of a document of these pieces, each UTF-16 (true) or a byte a character.
    pub(crate) fn streams(pieces: &[(&str, bool)]) -> (Vec<u8>, Vec<u8>) {
        let (mut word, mut plc, mut places, mut cp) = (vec![0u8; 0x200], vec![0u8; 4], Vec::new(), 0u32);
        for &(t, wide) in pieces {
            let at = word.len() as u32;
            if wide { word.extend(t.encode_utf16().flat_map(u16::to_le_bytes)) } else { word.extend(t.chars().map(|c| c as u8)) }
            cp += t.encode_utf16().count() as u32;
            plc.extend(cp.to_le_bytes());
            places.extend([0, 0]);
            places.extend(if wide { at } else { at * 2 | 1 << 30 }.to_le_bytes());
            places.extend([0, 0]);
        }
        plc.extend(places);
        // something else, then a block of formatting before the pieces
        let mut table = vec![9, 9, 9, 9, 9, 1, 3, 0, 7, 7, 7, 2];
        table.extend((plc.len() as u32).to_le_bytes());
        table.extend(plc);
        word[..4].copy_from_slice(&[0xEC, 0xA5, 0xC1, 0]);
        word[0x0B] = 2; // 1Table
        word[0x1A2] = 5;
        word[0x1A6..0x1AA].copy_from_slice(&(table.len() as u32 - 5).to_le_bytes());
        (word, table)
    }

    fn words(pieces: &[(&str, bool)]) -> Option<String> {
        let (word, table) = streams(pieces);
        doc_words(&word, b"", &table)
    }

    #[test]
    fn doc_text() {
        let mixed = [("계약 금액은 ", true), ("\u{93}12,000\u{94} caf\u{E9}\r", false), ("바늘\x0B끝\x1E말\x1F줄\r", true)];
        assert_eq!(words(&mixed).as_deref(), Some("계약 금액은 “12,000” café\n바늘\n끝-말줄\n"));
        // fields: the result shows, not the command, nor a field inside it; one without a result shows nothing
        let field = "보기 \x13 HYPERLINK \"http://x\" \x13 DATE \x14 2020 \x15 \x14누리\x15집\x13 PAGE \x15 끝";
        assert_eq!(words(&[(field, true)]).as_deref(), Some("보기 누리집 끝"));
        // across pieces; one that never ends loses no text
        assert_eq!(words(&[("\x13 REF a", false), (" \x14가\x15나", true), ("\x15\x14\x13 IF b", false)]).as_deref(), Some("가나 IF b"));
        assert_eq!(words(&[("\x07단가\x07\x07볼펜\x07500\x07\x07끝", true)]).as_deref(), Some("\t단가\n볼펜\t500\n끝"));
        // a footnote's mark doesn't cut the sentence, its text comes after the body
        assert_eq!(words(&[("금액은 \x02천만\x01 원\r\x02부가세 별도\x05\r", true)]).as_deref(), Some("금액은 천만 원\n부가세 별도\n"));
    }

    #[test]
    fn doc_unreadable() {
        let (word, table) = streams(&[("needle ", false), ("바늘", true)]);
        let with = |at: usize, v: u8| { let mut w = word.clone(); w[at] = v; w };
        assert_eq!(doc_words(&word, b"", &table).as_deref(), Some("needle 바늘"));
        assert_eq!(doc_words(&with(0x0B, 0), &table, b"").as_deref(), Some("needle 바늘")); // 0Table
        assert!(doc_words(&with(2, 0xC0), b"", &table).is_some()); // Explorer's New menu
        assert_eq!(doc_words(&with(0x0B, 3), b"", &table), None); // a password
        assert_eq!(doc_words(&with(2, 0x68), b"", &table), None); // Word 95
        assert_eq!((doc_words(&with(0, 0), b"", &table), doc_words(&word, &table, b""), doc_words(b"", b"", b"")), (None, None, None));
        // cut anywhere: unreadable, never a shorter text passed off as the whole
        for n in 0..word.len() { assert_eq!(doc_words(&word[..n], b"", &table), None, "{n}"); }
        for n in 0..table.len() { assert_eq!(doc_words(&word, b"", &table[..n]), None, "{n}"); }
        // positions that go back
        let mut back = table.clone();
        back[20] = 0xFF;
        assert_eq!(doc_words(&word, b"", &back), None);
        // any four bytes as large as can be: no panic
        for k in 0..word.len() - 3 { let mut w = word.clone(); w[k..k + 4].fill(0xFF); _ = doc_words(&w, &table, &table); }
        for k in 0..table.len() - 3 { let mut t = table.clone(); t[k..k + 4].fill(0xFF); _ = doc_words(&word, b"", &t); }
    }
}

// ---------- Excel 97–2003's own .xls (BIFF8, [MS-XLS]) ----------

const XLS_BOF: u64 = 0x0809;
const XLS_CONTINUE: u64 = 0x3C;

// A Workbook stream read record by record: a kind, a length, the contents; what didn't fit goes on in CONTINUE records.
struct XlsRecords<'a> {
    book: &'a [u8],
    at: usize,     // the next record
    now: &'a [u8], // what is left of this one
}

impl<'a> XlsRecords<'a> {
    fn load(&mut self) -> Option<()> {
        let len = le16(self.book, self.at + 2) as usize;
        self.now = self.book.get(self.at + 4..)?.get(..len)?;
        self.at += 4 + len;
        Some(())
    }

    fn goes_on(&self) -> bool { le16(self.book, self.at) == XLS_CONTINUE }

    // the next bytes, `n` (not 0) or as many as this record still has of them
    fn some(&mut self, n: usize) -> Option<&'a [u8]> {
        while self.now.is_empty() {
            if !self.goes_on() { return None; }
            self.load()?;
        }
        let (some, rest) = self.now.split_at(n.min(self.now.len()));
        self.now = rest;
        Some(some)
    }

    fn skip(&mut self, mut n: usize) -> Option<()> {
        while n > 0 { n -= self.some(n)?.len(); }
        Some(())
    }

    // a number of `n` bytes, low byte first
    fn num(&mut self, n: usize) -> Option<usize> {
        let mut v = 0;
        for k in 0..n { v |= (self.some(1)?[0] as usize) << (8 * k); }
        Some(v)
    }

    // `n` UTF-16 units, or only their low bytes; each CONTINUE among them starts with which of the two it has
    fn chars(&mut self, n: usize, mut wide: bool) -> Option<String> {
        let mut units: Vec<u16> = Vec::new();
        while units.len() < n {
            if self.now.is_empty() {
                wide = self.num(1)? & 1 != 0;
                continue;
            }
            let size = 1 + wide as usize;
            let k = (n - units.len()).min(self.now.len() / size);
            if k == 0 { return None; } // half a character
            units.extend(self.some(k * size)?.chunks_exact(size).map(|c| c.iter().rev().fold(0, |u, &b| u << 8 | b as u16)));
        }
        Some(String::from_utf16_lossy(&units))
    }

    // a string with its length and flags before it, its formatting and phonetic guide after it
    fn string(&mut self) -> Option<String> {
        let (n, flags) = (self.num(2)?, self.num(1)?);
        let runs = if flags & 8 != 0 { self.num(2)? * 4 } else { 0 };
        let guide = if flags & 4 != 0 { self.num(4)? } else { 0 };
        let text = self.chars(n, flags & 1 != 0)?;
        self.skip(runs)?;
        self.skip(guide)?;
        Some(text)
    }
}

#[derive(Default)]
struct XlsOut {
    text: String,
    row: Option<usize>, // of the cell written last
    formats: XlsxFormats,
}

impl XlsOut {
    // the cells of a row on one line, anything else (no row) on its own
    fn put(&mut self, row: Option<usize>, text: &str) {
        if text.is_empty() { return; }
        if !self.text.is_empty() { self.text.push(if row.is_some() && row == self.row { '\t' } else { '\n' }); }
        self.row = row;
        self.text += text;
    }

    fn number(&mut self, (row, col): (usize, usize), xf: u64, x: f64) {
        if row < WORDS_ROWS && col < WORDS_COLS && x.is_finite() {
            let text = cell_number(&x.to_string(), Some(xf as usize), &self.formats);
            self.put(Some(row), &text);
        }
    }
}

// A number packed in 30 bits: a whole one or the top of a double, either maybe in hundredths.
fn rk_number(rk: u64) -> f64 {
    let x = if rk & 2 != 0 { (rk as u32 as i32 >> 2) as f64 } else { f64::from_bits((rk & !3) << 32) };
    if rk & 1 != 0 { x / 100.0 } else { x }
}

/// An Excel 97–2003 workbook's words from its Workbook stream, as xlsx_words gives them: the shared strings a line each,
/// then every sheet's other cells, a line for each row, and its text boxes and notes. Not its charts. None: a password,
/// Excel 95 or earlier, or damaged. lost: stopped at WORDS_MAX.
pub(crate) fn xls_words(book: &[u8], lost: &mut bool) -> Option<String> {
    if le16(book, 0) != XLS_BOF || le16(book, 4) != 0x0600 { return None; }
    let mut r = XlsRecords { book, at: 0, now: &[] };
    let mut out = XlsOut::default();
    let mut codes = std::collections::HashMap::new();
    let (mut depth, mut chart) = (0usize, None); // the parts open, and which of them is a chart
    let mut awaited = None; // the row of the formula whose text comes in a STRING record
    loop {
        let kind = le16(book, r.at);
        // the last part has ended; some programs fill the stream up with zeros
        if depth == 0 && kind != XLS_BOF { return Some(out.text); }
        if out.text.len() > WORDS_MAX {
            *lost = true;
            return Some(out.text);
        }
        r.load()?;
        let (b, cell) = (r.now, (le16(r.now, 0) as usize, le16(r.now, 2) as usize));
        match kind {
            XLS_BOF => {
                depth += 1;
                if chart.is_none() && le16(b, 2) == 0x20 { chart = Some(depth); }
                out.row = None;
            }
            // EOF
            0x0A => {
                if chart == Some(depth) { chart = None; }
                depth -= 1;
            }
            0x2F => return None, // FILEPASS: encrypted
            _ if chart.is_some() => {} // it has copies of its cells' values
            0x22 => out.formats.date1904 = le16(b, 0) == 1,
            // FORMAT
            0x041E => {
                let id = r.num(2)? as u32;
                let code = r.string()?;
                codes.insert(id, (code_fmt(&code), num_fmt(&code)));
            }
            // XF: a style's counts too, cells go by its place among them all
            0xE0 => {
                let id = le16(b, 2) as u32;
                let (date, num) = codes.get(&id).copied().unwrap_or_else(|| (builtin_fmt(id), builtin_num(id)));
                out.formats.cells.push(date);
                out.formats.nums.push(num);
            }
            // SST
            0xFC => {
                r.skip(4)?;
                for _ in 0..r.num(4)? {
                    if r.now.is_empty() && !r.goes_on() || out.text.len() > WORDS_MAX { break; }
                    let text = r.string()?;
                    out.put(None, &text);
                }
            }
            // LABEL
            0x0204 => {
                r.skip(6)?;
                let text = r.string()?;
                out.put(Some(cell.0), &text);
            }
            // NUMBER, FORMULA
            0x0203 | 0x06 => {
                let v = le64(b.get(..14)?, 6);
                match v >> 48 {
                    // no number: a text (0), TRUE or FALSE, an error, or empty
                    0xFFFF => awaited = (v & 0xFF == 0 && cell.0 < WORDS_ROWS && cell.1 < WORDS_COLS).then_some(cell.0),
                    _ => out.number(cell, le16(b, 4), f64::from_bits(v)),
                }
            }
            // STRING
            0x0207 => {
                if let Some(row) = awaited.take() {
                    let text = r.string()?;
                    out.put(Some(row), &text);
                }
            }
            0x027E => out.number(cell, le16(b, 4), rk_number(le32(b.get(..10)?, 6))),
            // MULRK: cells side by side
            0xBD => {
                for (k, c) in b.get(4..)?.chunks_exact(6).enumerate() {
                    out.number((cell.0, cell.1 + k), le16(c, 0), rk_number(le32(c, 2)));
                }
            }
            // TXO: a text box or note, its text in the CONTINUE after it (none: only that text is missing)
            0x01B6 if r.goes_on() => {
                r.now = &[];
                let text = r.chars(le16(b, 10) as usize, false)?;
                out.put(None, &text);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
pub(crate) use xls_tests::sample as xls_sample;

#[cfg(test)]
mod xls_tests {
    use super::*;

    fn rec(kind: u16, body: &[u8]) -> Vec<u8> { [&kind.to_le_bytes()[..], &(body.len() as u16).to_le_bytes(), body].concat() }
    fn units(u: &[u16], wide: bool) -> Vec<u8> { u.iter().flat_map(|c| c.to_le_bytes().into_iter().take(1 + wide as usize)).collect() }
    fn text(t: &str) -> Vec<u8> {
        let u: Vec<u16> = t.encode_utf16().collect();
        let wide = u.iter().any(|&c| c > 0xFF);
        [&(u.len() as u16).to_le_bytes()[..], &[wide as u8], &units(&u, wide)].concat()
    }
    fn cell(kind: u16, row: u16, col: u16, xf: u16, value: &[u8]) -> Vec<u8> {
        rec(kind, &[&row.to_le_bytes()[..], &col.to_le_bytes(), &xf.to_le_bytes(), value].concat())
    }
    fn bof(part: u8) -> Vec<u8> { rec(0x0809, &[0, 6, part, 0]) }
    fn sst(strings: &[&str]) -> Vec<u8> {
        let n = (strings.len() as u32).to_le_bytes();
        rec(0xFC, &[n.to_vec(), n.to_vec(), strings.iter().flat_map(|t| text(t)).collect()].concat())
    }
    fn book(globals: &[Vec<u8>], sheet: &[Vec<u8>]) -> Vec<u8> {
        [bof(5), globals.concat(), rec(0x0A, &[]), bof(0x10), sheet.concat(), rec(0x0A, &[])].concat()
    }
    fn words(b: &[u8]) -> Option<String> { xls_words(b, &mut false) }

    /// A Workbook stream with "바늘 needle" in a cell, encrypted or not.
    pub(crate) fn sample(locked: bool) -> Vec<u8> {
        let pass = if locked { rec(0x2F, &[0; 6]) } else { Vec::new() };
        book(&[pass, sst(&["첫 줄", "바늘 needle"])], &[cell(0xFD, 0, 0, 0, &[1, 0, 0, 0])])
    }

    #[test]
    fn xls_strings_in_pieces() {
        assert_eq!(words(&sample(false)).as_deref(), Some("첫 줄\n바늘 needle"));
        let two = |pieces: &[Vec<u8>]| {
            let first = rec(0xFC, &[&[2, 0, 0, 0, 2, 0, 0, 0][..], &pieces[0]].concat());
            let rest: Vec<u8> = pieces[1..].iter().flat_map(|p| rec(0x3C, p)).collect();
            words(&book(&[first, rest], &[]))
        };
        // two formatting runs and a phonetic guide of 5 bytes behind the text, then another string
        let head = |n: usize, wide: bool| vec![n as u8, 0, 12 | wide as u8, 2, 0, 5, 0, 0, 0];
        let tail = [vec![7u8; 13], text("다음")].concat();
        for (t, narrow) in [("caf\u{E9} 10 latte", true), ("바늘 😀 needle", false)] {
            let u: Vec<u16> = t.encode_utf16().collect();
            let want = format!("{t}\n다음");
            for a in [true, !narrow] {
                // cut at every character, going on in the same width or the other
                for (k, b) in (0..=u.len()).flat_map(|k| [(k, true), (k, !narrow)]) {
                    let flag = if k < u.len() { vec![b as u8] } else { Vec::new() };
                    let got = two(&[[head(u.len(), a), units(&u[..k], a)].concat(), [flag, units(&u[k..], b), tail.clone()].concat()]);
                    assert_eq!(got.as_deref(), Some(want.as_str()), "{t} {k} {a} {b}");
                }
                // in what comes before and after the characters: no width there
                let whole = [head(u.len(), a), units(&u, a), tail.clone()].concat();
                let after = whole.len() - tail.len();
                for k in (0..9).chain(after..after + 16) {
                    assert_eq!(two(&[whole[..k].to_vec(), whole[k..].to_vec()]).as_deref(), Some(want.as_str()), "{t} {k} {a}");
                }
            }
            // each character in a piece of its own
            let mut pieces = vec![head(u.len(), true)];
            pieces.extend(u.iter().enumerate().map(|(k, &c)| {
                let wide = !narrow || k % 2 == 0;
                [vec![wide as u8], units(&[c], wide)].concat()
            }));
            pieces.push(tail.clone());
            assert_eq!(two(&pieces).as_deref(), Some(want.as_str()));
        }
    }

    #[test]
    fn xls_cells() {
        let fmt = |id: u16, code: &str| rec(0x041E, &[id.to_le_bytes().to_vec(), text(code)].concat());
        let xf = |id: u16| rec(0xE0, &[&[0, 0][..], &id.to_le_bytes(), &[0; 16]].concat());
        // by place: 0 General, 1 "#,##0", 2 "0.0%", 3 a date, 4 the built-in date
        let globals = [fmt(164, "#,##0"), fmt(165, "0.0%"), fmt(166, "yyyy\"년\" m\"월\" d\"일\""), xf(0), xf(164), xf(165), xf(166), xf(14)];
        let whole = |n: i32, hundredths: bool| ((n << 2) as u32 | 2 | hundredths as u32).to_le_bytes();
        let double = |x: f64, hundredths: bool| ((x.to_bits() >> 32) as u32 | hundredths as u32).to_le_bytes();
        let formula = |row, col, v: [u8; 8]| cell(0x06, row, col, 0, &[v, [0; 8]].concat());
        let txo = |n: u8| rec(0x01B6, &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, n, 0, 16, 0, 0, 0, 0, 0]);
        let sheet = [
            cell(0x027E, 0, 0, 1, &whole(1_234_567, false)), cell(0x027E, 0, 1, 0, &whole(-1250, true)),
            cell(0x027E, 0, 2, 2, &double(0.125, false)), cell(0x027E, 0, 3, 0, &double(150.0, true)),
            rec(0xBD, &[&[1, 0, 0, 0][..], &[3, 0], &whole(46354, false), &[4, 0], &whole(46354, false), &[0, 0], &whole(7, false), &[2, 0]].concat()),
            cell(0x0203, 1, 3, 0, &(0.1f64 + 0.2).to_le_bytes()),
            formula(2, 0, 2.5f64.to_le_bytes()),
            // a formula's text, a shared formula's own record before it; TRUE has none
            formula(2, 1, [0, 0, 0, 0, 0, 0, 0xFF, 0xFF]), rec(0x04BC, &[0; 10]), rec(0x0207, &text("합계 바늘")), formula(2, 2, [1, 0, 1, 0, 0, 0, 0xFF, 0xFF]),
            cell(0x0204, 3, 0, 0, &text("caf\u{E9}")),
            // past the rows and columns read for numbers; a text typed there counts
            cell(0x0203, WORDS_ROWS as u16, 0, 0, &5f64.to_le_bytes()), cell(0x0203, 4, WORDS_COLS as u16, 0, &5f64.to_le_bytes()), cell(0x0204, 40_000, 200, 0, &text("멀리")),
            // a chart in the sheet: copies of its values
            bof(0x20), cell(0x0203, 9, 9, 0, &777f64.to_le_bytes()), cell(0x0204, 9, 9, 0, &text("계열")), rec(0x0A, &[]),
            // a note in two pieces, its formatting after it; an empty text box
            txo(4), rec(0x3C, &[1, 0x54, 0xBA, 0xA8, 0xBA]), rec(0x3C, b"\0 x"), rec(0x3C, &[0; 16]),
            // one whose text is missing; numbers that are none
            txo(0), txo(3), cell(0x027E, 5, 0, 0, &whole(8, false)),
            cell(0x0203, 5, 1, 0, &f64::NAN.to_le_bytes()), cell(0x0203, 5, 2, 0, &f64::INFINITY.to_le_bytes()),
        ];
        let want = "1,234,567\t-12.5\t12.5%\t1.5\n2026-11-28\t2026-11-28\t7\t0.3\n2.5\t합계 바늘\ncaf\u{E9}\n멀리\n메모 x\n8";
        assert_eq!(words(&book(&globals, &sheet)).as_deref(), Some(want));
        let from_1904 = [&[rec(0x22, &[1, 0])][..], &globals].concat();
        assert_eq!(words(&book(&from_1904, &[cell(0x027E, 0, 0, 3, &whole(46354 - 1462, false))])).as_deref(), Some("2026-11-28"));
    }

    #[test]
    fn xls_unreadable() {
        let whole = book(&[sst(&["needle", "바늘"])], &[cell(0x0204, 0, 0, 0, &text("끝")), cell(0xBD, 1, 0, 0, &[2, 0, 0, 0, 0, 0]), cell(0x0203, 2, 0, 0, &[0; 8])]);
        let want = Some("needle\n바늘\n끝\n0\n0");
        assert_eq!(words(&whole).as_deref(), want);
        assert_eq!((words(&sample(true)), words(b"")), (None, None));
        let mut old = whole.clone();
        old[5] = 5; // Excel 95
        assert_eq!(words(&old), None);
        // filled up with zeros, as some programs save it
        for n in [1, 2, 3, 4, 500] { assert_eq!(words(&[&whole[..], &vec![0; n]].concat()).as_deref(), want, "{n}"); }
        // cut anywhere: unreadable, but for between two parts, where nothing tells
        let part = book(&[sst(&["needle", "바늘"])], &[]).len() - 12;
        for n in 0..whole.len() { assert_eq!(words(&whole[..n]).is_some(), n == part || n == part + 1, "{n}"); }
        // any length or count as large as can be: no panic
        for (k, n) in (0..whole.len() - 3).flat_map(|k| [(k, 2), (k, 4)]) {
            let mut b = whole.clone();
            b[k..k + n].fill(0xFF);
            _ = words(&b);
        }
        // too much text: the front of it, marked
        let many = vec![cell(0x0204, 0, 0, 0, &[&60_000u16.to_le_bytes()[..], &[0], &[0xE9; 60_000]].concat()); 600];
        let mut lost = false;
        let front = xls_words(&book(&[], &many), &mut lost).unwrap();
        assert!(lost && front.len() > WORDS_MAX && front.len() < WORDS_MAX + 200_000);
    }
}

// ---------- RTF: WordPad, Word and business programs write it, often under .doc ----------

const RTF_DEPTH: usize = 256; // groups in groups; a file of nothing but '{' would fill the memory

/// The file is RTF, whatever its name says.
pub(crate) fn is_rtf(b: &[u8]) -> bool { b.starts_with(b"{\\rtf") }

// What a group sets and its } puts back. skip: not words of the document. fonts: in the font table. note: words that
// stand in the middle of a paragraph but follow it here. uc: how many characters stand in for one \u.
#[derive(Clone, Copy)]
struct RtfGroup { skip: bool, fonts: bool, note: bool, deleted: bool, uc: usize, font: i64 }

// `cp`: the document's code page. `bytes`: \'xx not decoded yet, `half` when they end inside a two-byte character.
// `left`: stand-ins for the last \u still to pass over.
struct Rtf { g: RtfGroup, fonts: std::collections::HashMap<i64, u32>, cp: u32, out: String, notes: String, bytes: Vec<u8>, half: bool, left: usize }

impl Rtf {
    fn font_cp(&self) -> u32 { self.fonts.get(&self.g.font).copied().unwrap_or(self.cp) }

    fn mute(&self) -> bool { self.g.skip || self.g.deleted }

    fn flush(&mut self) {
        self.half = false;
        if self.bytes.is_empty() { return; }
        let t = ansi(&self.bytes, self.font_cp());
        self.bytes.clear();
        if self.g.note { self.notes.push_str(&t) } else { self.out.push_str(&t) }
    }

    fn put(&mut self, c: char) {
        self.flush();
        if self.mute() { return; }
        if self.g.note { self.notes.push(c) } else { self.out.push(c) }
    }

    // A byte of the font's code page.
    fn byte(&mut self, c: u8) {
        if self.mute() { return; }
        let lead = match self.font_cp() {
            932 => matches!(c, 0x81..=0x9F | 0xE0..=0xFC),
            936 | 949 | 950 | 1361 => c > 0x80,
            _ => false,
        };
        self.half = lead && !self.half;
        self.bytes.push(c);
    }

    // A character written as itself; it may be the second half of a two-byte one (\'8cc is 똠).
    fn literal(&mut self, c: u8) {
        if self.left > 0 {
            self.left -= 1;
        } else if c >= 0x80 || self.half && c >= 0x40 {
            self.byte(c);
        } else if c >= b' ' || c == b'\t' {
            self.put(c as char);
        }
    }

    fn symbol(&mut self, c: char) {
        if self.left > 0 { self.left -= 1 } else { self.put(c) }
    }

    // A paragraph's or table row's end: its notes follow.
    fn end_line(&mut self) {
        self.put('\n');
        if !self.g.note && !self.mute() { self.add_notes(); }
    }

    fn add_notes(&mut self) {
        let t = self.notes.trim();
        if !t.is_empty() {
            if !self.out.is_empty() && !self.out.ends_with('\n') { self.out.push('\n'); }
            self.out.push_str(t);
            self.out.push('\n');
        }
        self.notes.clear();
    }
}

// The code page of a font's \fcharset; None: the document's own.
fn rtf_charset_cp(charset: i64) -> Option<u32> {
    Some(match charset {
        0 | 2 => 1252, // 2: symbols, a byte each
        77 => 10000,
        128 => 932,
        129 => 949,
        130 => 1361,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        _ => return None,
    })
}

/// An RTF file's words as the document shows them, without its codes; footnotes, text boxes, headers and footers
/// follow the paragraph they stand in. One cut short gives what is there. `cp`: the code page when it names none.
/// None: not RTF.
pub(crate) fn rtf_words(b: &[u8], cp: u32) -> Option<String> {
    is_rtf(b).then_some(())?;
    let g = RtfGroup { skip: false, fonts: false, note: false, deleted: false, uc: 1, font: 0 };
    let mut r = Rtf { g, fonts: Default::default(), cp, out: String::new(), notes: String::new(), bytes: Vec::new(), half: false, left: 0 };
    let mut stack: Vec<RtfGroup> = Vec::new();
    let (mut star, mut deff, mut high, mut i) = (false, 0, 0, 0);
    while let Some(&c) = b.get(i) {
        i += 1;
        match c {
            b'{' => {
                if stack.len() >= RTF_DEPTH { break; }
                r.flush();
                (star, r.left) = (false, 0);
                stack.push(r.g);
            }
            b'}' => {
                r.flush();
                (star, r.left) = (false, 0);
                let note = r.g.note;
                let Some(g) = stack.pop() else { break };
                r.g = g;
                if note && !g.note { r.notes.push('\n'); }
                if stack.is_empty() { break; }
            }
            b'\r' | b'\n' => {} // the file's own lines, even inside a word
            b'\\' if b.get(i).is_some_and(u8::is_ascii_alphabetic) => {
                let from = i;
                while b.get(i).is_some_and(u8::is_ascii_alphabetic) { i += 1; }
                let word = &b[from..i];
                let minus = b.get(i) == Some(&b'-') && b.get(i + 1).is_some_and(u8::is_ascii_digit);
                i += minus as usize;
                let mut n: Option<i64> = None;
                while let Some(d) = b.get(i).filter(|d| d.is_ascii_digit()) {
                    n = Some(n.unwrap_or(0).saturating_mul(10).saturating_add((d - b'0') as i64));
                    i += 1;
                }
                let n = n.map(|n| if minus { -n } else { n });
                i += (b.get(i) == Some(&b' ')) as usize; // ends the code, not a space of the text
                r.flush();
                r.left = 0;
                // {\* marks what a reader that doesn't know it leaves out
                if std::mem::take(&mut star) && !matches!(word, b"shpinst" | b"nesttableprops") { r.g.skip = true; }
                match word {
                    b"bin" => i = i.saturating_add(n.unwrap_or(0).max(0) as usize).min(b.len()),
                    b"u" => {
                        let u = n.map_or(0xFFFD, |n| if n < 0 { n + 0x1_0000 } else { n });
                        let u = match u {
                            0xDC00..=0xDFFF if high != 0 => 0x1_0000 + ((high - 0xD800) << 10) + (u - 0xDC00),
                            _ => u,
                        };
                        high = if (0xD800..0xDC00).contains(&u) { u } else { 0 };
                        if high == 0 { r.put(u32::try_from(u).ok().and_then(char::from_u32).unwrap_or('\u{FFFD}')); }
                        r.left = r.g.uc;
                    }
                    b"uc" => r.g.uc = n.unwrap_or(1).max(0) as usize,
                    b"ansicpg" => r.cp = n.and_then(|n| u32::try_from(n).ok()).filter(|&n| n > 0).unwrap_or(cp),
                    b"deff" => {
                        deff = n.unwrap_or(0);
                        r.g.font = deff;
                    }
                    b"f" => r.g.font = n.unwrap_or(0),
                    b"plain" => (r.g.font, r.g.deleted) = (deff, false),
                    b"deleted" => r.g.deleted = n != Some(0),
                    b"fonttbl" => (r.g.fonts, r.g.skip) = (true, true),
                    b"fcharset" if r.g.fonts => r.fonts.extend(n.and_then(rtf_charset_cp).map(|cp| (r.g.font, cp))),
                    b"colortbl" | b"stylesheet" | b"info" | b"pict" | b"objdata" | b"fldinst" | b"nonshppict" | b"shprslt" | b"sp"
                    | b"nonesttables" | b"xe" | b"tc" => r.g.skip = true,
                    b"footnote" | b"shptxt" | b"header" | b"headerl" | b"headerr" | b"headerf" | b"footer" | b"footerl" | b"footerr"
                    | b"footerf" => r.g.note = true,
                    b"par" | b"sect" | b"row" | b"nestrow" => r.end_line(),
                    b"line" | b"page" | b"column" => r.put('\n'),
                    b"tab" | b"cell" | b"nestcell" => r.put('\t'),
                    b"emdash" => r.put('—'),
                    b"endash" => r.put('–'),
                    b"lquote" => r.put('‘'),
                    b"rquote" => r.put('’'),
                    b"ldblquote" => r.put('“'),
                    b"rdblquote" => r.put('”'),
                    b"bullet" => r.put('•'),
                    b"emspace" | b"enspace" | b"qmspace" => r.put(' '),
                    _ => {}
                }
            }
            b'\\' => {
                let Some(&c) = b.get(i) else { break };
                i += 1;
                match c {
                    b'\'' => {
                        let hex = |k: usize| b.get(k).and_then(|&c| (c as char).to_digit(16));
                        let (Some(hi), Some(lo)) = (hex(i), hex(i + 1)) else { continue };
                        i += 2;
                        if r.left > 0 { r.left -= 1 } else { r.byte((hi << 4 | lo) as u8) }
                    }
                    b'*' => star = true,
                    b'\\' | b'{' | b'}' => r.literal(c),
                    b'~' => r.symbol('\u{A0}'),
                    b'_' => r.symbol('\u{2011}'),
                    b'\t' => r.symbol('\t'),
                    b'\r' | b'\n' => r.end_line(), // TextEdit's \par
                    _ => {}
                }
            }
            _ => r.literal(c),
        }
    }
    r.flush();
    r.add_notes();
    Some(r.out)
}

#[cfg(test)]
mod rtf_tests {
    use super::{rtf_words, RTF_DEPTH};

    fn words(body: &str) -> String { rtf_words(format!("{{\\rtf1\\ansi {body}").as_bytes(), 1252).unwrap() }

    #[test]
    fn rtf_shows_its_words_only() {
        for (what, body, want) in [
            ("\\u and its stand-ins", r"\u-10916?\u44544?!}", "한글!"),
            ("\\uc is the group's", r"{\uc2\u-10916\'c7\'d1\uc0\u44544 }\u44544?a}", "한글글a"),
            ("a brace ends the stand-ins", r"\uc3{\u-10916?}a}", "한a"),
            ("surrogates", r"\u-10179?\u-8704?\u55357?}", "😀"),
            ("words cut by codes and line ends", "Annual {\\b re}{\\i\\fs20 port} 20\r\n27\\par two}", "Annual report 2027\ntwo"),
            ("characters", r"\\\{a\}\~b\_c\-d\emdash\ldblquote e\rdblquote}", "\\{a}\u{A0}b\u{2011}cd—“e”"),
            ("TextEdit's line end", "a\\\r\nb}", "a\nb"),
            ("a table", r"a\cell b\cell\row c}", "a\tb\t\nc"),
            ("font table and the like", r"{\fonttbl{\f0 Arial;}}{\colortbl;\red0;}{\stylesheet{Normal;}}{\info{\title T}}{\*\generator G;}x}", "x"),
            ("pictures", r"{\pict\wmetafile8 0102ab}{\*\shppict{\pict ff}}x}", "x"),
            ("a link", r"{\field{\*\fldinst{HYPERLINK x}}{\fldrslt{here}}}}", "here"),
            ("removed words", r"a{\deleted b\par}\deleted c\deleted0 d}", "ad"),
            ("a footnote", r"one{\footnote\pard\plain note} two\par three}", "one two\nnote\nthree"),
            ("a text box, not its properties", r"a{\shp{\*\shpinst\shpleft1{\sp{\sn shapeType}{\sv 202}}{\shptxt box\par}}{\shprslt{\*\do old}}}b\par c}", "ab\nbox\nc"),
            ("after its end", "a}b", "a"),
        ] {
            assert_eq!(words(body), want, "{what}");
        }
        assert_eq!((rtf_words(b"notes {\\rtf1}", 949), rtf_words(b"", 949)), (None, None));
        let bin = b"{\\rtf1 a{\\pict\\bin5 }}\0{\\}b\\bin99999999999999999999 cd";
        assert_eq!(rtf_words(bin, 1252).unwrap(), "ab");
    }

    #[test]
    fn rtf_cut_short() {
        let whole = r"{\rtf1\ansi one{\footnote note}\u-10916?\'41\bin3 abc\par}";
        for end in 5..whole.len() {
            assert!(rtf_words(&whole.as_bytes()[..end], 949).is_some(), "{end}");
        }
        assert_eq!(words(r"one{\footnote note"), "one\nnote\n");
        assert_eq!(words(&format!("a{}b", "{".repeat(RTF_DEPTH * 4))), "a");
    }

    #[cfg(windows)] // needs Windows' code pages
    #[test]
    fn rtf_code_pages() {
        let fonts = r"\ansicpg1252\deff1{\fonttbl{\f0\fnil\fcharset129 \'b1\'bc\'b8\'b2;}{\f1\fcharset0 Arial;}{\f2\fcharset128 M;}{\f3\fcharset1 X;}}";
        for (what, body, want) in [
            ("CP949 by the font", r"\f0\'c7\'d1\'b1\'db \f1\'e9}", "한글 é"),
            ("a second byte as a letter", r"\f0\'8cc\'b9\'e6 a}", "똠방 a"),
            ("Japanese", r"\f2\'83A\'83\'43}", "アイ"),
            ("a line end inside a character", "\\f0\\'c7\r\n\\'d1}", "한"),
            ("back to the default font", r"{\f0\'c7\'d1}\'e9\f0\plain\'e9}", "한éé"),
            ("a font with no code page of its own", r"\f3\'e9}", "é"),
        ] {
            assert_eq!(words(&format!("{fonts}{body}")), want, "{what}");
        }
        assert_eq!(words(r"\ansicpg949\'c7\'d1}"), "한");
        assert_eq!(rtf_words(br"{\rtf1\ansi\'c7\'d1}", 949).unwrap(), "한"); // names none: the caller's
        assert_eq!(rtf_words(b"{\\rtf1\\ansi \xC7\xD1 a}", 949).unwrap(), "한 a");
    }
}
