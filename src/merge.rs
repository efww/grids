use crate::*;
use std::os::windows::fs::MetadataExt;

// ---------- ⇄ menu: several CSV or text files into one new file, a CSV's header row only once ----------
// Twelve monthly downloads as one table, without opening each in Excel; `copy *.csv` repeats the header, glues a last
// line without a line break to the next file and mixes encodings. All or nothing: one file that can't be read whole
// and nothing is made, so no rows go missing unnoticed. Rows are joined as they are written, never rewritten (001 and
// quotes stay); the originals are never changed. Like Total Commander's combine, Power Query's From Folder, csvstack.

pub(crate) const ID_MERGE: usize = 1205; // ⇄ menu (1204 is ID_FREEUP)
pub(crate) const MERGE_MAX: usize = 1000;
pub(crate) const MERGE_TOTAL: u64 = 128 << 20; // all of them and the result are in memory together; one file: RECODE_MAX
const MERGE_EXTS: [&str; 4] = ["csv", "tsv", "txt", "log"];

// a run is under way: the menu entry is grey meanwhile. RECODE_STOP ends it too.
static MERGING: AtomicBool = AtomicBool::new(false);

struct MergingDone;
impl Drop for MergingDone {
    fn drop(&mut self) {
        MERGING.store(false, Ordering::SeqCst);
    }
}

#[derive(Debug, PartialEq)]
enum MergeFail {
    Stop,
    Cancel,              // the header rows differ, and the answer was not to combine
    Few,                 // fewer than 2 files with anything to add
    Total,               // over MERGE_TOTAL together
    Save,                // read-only folder, disk full, name too long
    Online(String),      // the file: online-only, never downloaded for this
    Big(String),         // over RECODE_MAX
    Unread(String),      // couldn't be opened, or Recoded::Bad
    Quote(String),       // a quote never closed: the next file would run into its last cell
    Sep(String, String), // its separator isn't the first file's (the second name)
}

#[derive(Debug, Default, PartialEq)]
struct Merged {
    out: String, // with the BOM
    files: usize,
    skipped: usize, // empty, or a header row and no more
    rows: usize,    // without the header; lines for .txt and .log
    title: Option<String>, // the header row kept once
}

fn ext_of(path: &str) -> Option<String> {
    base_name(path).rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())
}

// Files only, 2 to MERGE_MAX in one file system folder, all of the same one of MERGE_EXTS.
pub(crate) fn merge_ok(picked: &std::result::Result<Vec<String>, Pick>, no_dirs: bool, here: &str) -> bool {
    org_ok(picked, no_dirs, here)
        && picked.as_ref().is_ok_and(|p| {
            let first = ext_of(&p[0]);
            (2..=MERGE_MAX).contains(&p.len()) && first.as_deref().is_some_and(|e| MERGE_EXTS.contains(&e)) && p.iter().all(|f| ext_of(f) == first)
        })
}

// The text without a BOM, and whether it was read in the old code page; None when recode can't read all of it.
fn plain_text(b: Vec<u8>, cp: u32) -> Option<(String, bool)> {
    let (bytes, old) = match recode(&b, cp) {
        Recoded::Made { bytes, old } => (bytes, old),
        Recoded::Fine => (b, false), // ASCII, or a BOM: recode didn't look past it, from_utf8 does
        Recoded::Bad => return None,
    };
    let s = String::from_utf8(bytes).ok().filter(|s| !s.contains('\0'))?;
    Some((s.trim_start_matches('\u{FEFF}').to_string(), old))
}

// What csv_rows would find, by its quote rules but keeping no cells: where the first row ends (its line break
// included), how many rows aren't blank, and whether a quote is still open at the end.
fn csv_scan(text: &str, sep: char) -> (usize, usize, bool) {
    let (mut head, mut rows) = (0, 0);
    let (mut empty, mut quoted, mut blank) = (true, false, true);
    let mut it = text.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        match c {
            '"' if quoted && it.peek().is_some_and(|n| n.1 == '"') => {
                empty = false;
                it.next();
            }
            '"' if quoted => quoted = false,
            '"' if empty => (quoted, blank) = (true, false),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                rows += usize::from(!blank);
                head = if head == 0 { i + 1 } else { head };
                (empty, blank) = (true, true);
            }
            c => (empty, blank) = (c == sep && !quoted, false),
        }
    }
    (if head == 0 { text.len() } else { head }, rows + usize::from(!blank), quoted)
}

// The pieces one after the other, with a line break (as the piece before has them) where one doesn't end in any.
fn join_pieces<'a>(pieces: impl Iterator<Item = &'a str>, room: usize) -> String {
    let mut out = String::with_capacity(room);
    out.push('\u{FEFF}');
    let mut nl = "";
    for p in pieces {
        if !out.ends_with('\n') {
            out.push_str(if out.ends_with('\r') { "\n" } else { nl });
        }
        out.push_str(p);
        nl = if p.contains('\n') && !p.contains("\r\n") { "\n" } else { "\r\n" };
    }
    out
}

struct Part<'a> {
    name: &'a str,
    text: &'a str, // all of it
    rest: &'a str, // without Excel's "sep=" line
    body: &'a str, // from the first row that isn't blank
    sep: char,
    head: usize, // the first row's end in `body`
    rows: usize,
    cells: Vec<String>, // the first row's
}

// `files`: (name, text) in order. `ask(first, others)`: these files' first rows differ from the first file's; go on?
fn merge_csv(files: &[(String, String)], tsv: bool, ask: &dyn Fn(&str, &[&str]) -> bool) -> std::result::Result<Merged, MergeFail> {
    let mut parts: Vec<Part> = Vec::new();
    for (name, text) in files {
        let (sep, rest) = if tsv { ('\t', text.as_str()) } else { csv_sep(text) };
        let body = rest.trim_start_matches(['\r', '\n']);
        if body.is_empty() {
            continue;
        }
        let (head, rows, open) = csv_scan(body, sep);
        if open {
            return Err(MergeFail::Quote(name.clone()));
        }
        if let Some(first) = parts.first().filter(|p| p.sep != sep) {
            return Err(MergeFail::Sep(name.clone(), first.name.to_string()));
        }
        let row = csv_rows(&body[..head], sep, 1).0.pop().unwrap_or_default();
        let cells = row.iter().map(|c| c.trim().to_string()).collect();
        parts.push(Part { name, text, rest, body, sep, head, rows, cells });
    }
    if parts.len() < 2 {
        return Err(MergeFail::Few);
    }
    let cells = parts[0].cells.clone();
    let others: Vec<&str> = parts.iter().filter(|p| p.cells != cells).map(|p| p.name).collect();
    // the same row in every file is the header, unless it holds only numbers, dates and blanks
    let title = others.is_empty() && cells.iter().any(|c| c.contains(char::is_alphabetic));
    if !others.is_empty() && !ask(parts[0].name, &others) {
        return Err(MergeFail::Cancel);
    }
    if title {
        parts.retain(|p| p.rows > 1);
        if parts.len() < 2 {
            return Err(MergeFail::Few);
        }
    }
    let pieces = parts.iter().enumerate().map(|(k, p)| match (k, title) {
        (0, _) => p.text,
        (_, true) => &p.body[p.head..],
        (_, false) => p.rest,
    });
    Ok(Merged {
        out: join_pieces(pieces, room(files)),
        files: parts.len(),
        skipped: files.len() - parts.len(),
        rows: parts.iter().map(|p| p.rows - usize::from(title)).sum(),
        title: title.then(|| cells.join(",").replace(['\r', '\n'], " ")),
    })
}

fn merge_plain(files: &[(String, String)]) -> std::result::Result<Merged, MergeFail> {
    let texts: Vec<&str> = files.iter().map(|f| f.1.as_str()).filter(|t| !t.is_empty()).collect();
    if texts.len() < 2 {
        return Err(MergeFail::Few);
    }
    let rows = texts.iter().map(|t| t.lines().count()).sum();
    Ok(Merged { out: join_pieces(texts.iter().copied(), room(files)), files: texts.len(), skipped: files.len() - texts.len(), rows, title: None })
}

// the texts, the BOM and a line break after each
fn room(files: &[(String, String)]) -> usize {
    files.iter().map(|f| f.1.len() + 2).sum::<usize>() + 3
}

// The start all names share, without the number it was cut in ("data1", "data10": "data"); "" when there is none.
fn merge_base(names: &[&str]) -> String {
    group_base(names, "").trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches([' ', '-', '_', '.', '(']).to_string()
}

// "2026 sales (merged).csv", " (k)" from the second try on
fn merged_name(ko: bool, base: &str, ext: &str, k: u32) -> String {
    let stem = match (base.is_empty(), ko) {
        (true, true) => "합친 파일".to_string(),
        (true, false) => "Merged files".to_string(),
        (false, true) => format!("{base} (합침)"),
        (false, false) => format!("{base} (merged)"),
    };
    format!("{}.{ext}", group_name(&stem, k))
}

// Worker thread: `files` in the order to join them, all in one folder. (The new file's name, what went into it, how
// many were read in the old code page.) Nothing is written before every file has been read and checked.
fn merge_work(files: &[String], ko: bool, cp: u32, stop: &dyn Fn() -> bool, ask: &dyn Fn(&str, &[&str]) -> bool) -> std::result::Result<(String, Merged, usize), MergeFail> {
    let name = |p: &String| base_name(p).to_string();
    let mut total = 0;
    for p in files {
        let m = std::fs::metadata(p).map_err(|_| MergeFail::Unread(name(p)))?;
        if held_cloud_only(m.file_attributes()) {
            return Err(MergeFail::Online(name(p)));
        }
        if m.len() > RECODE_MAX {
            return Err(MergeFail::Big(name(p)));
        }
        total += m.len();
    }
    if total > MERGE_TOTAL {
        return Err(MergeFail::Total);
    }
    let (mut texts, mut old) = (Vec::with_capacity(files.len()), 0);
    for p in files {
        if stop() {
            return Err(MergeFail::Stop);
        }
        let (text, was_old) = std::fs::read(p).ok().and_then(|b| plain_text(b, cp)).ok_or_else(|| MergeFail::Unread(name(p)))?;
        old += usize::from(was_old);
        texts.push((name(p), text));
    }
    let ext = files.first().and_then(|p| base_name(p).rsplit_once('.')).map_or("txt", |(_, e)| e);
    let kind = ext.to_ascii_lowercase();
    let made = if kind == "csv" || kind == "tsv" { merge_csv(&texts, kind == "tsv", ask)? } else { merge_plain(&texts)? };
    let dir = files.first().and_then(|p| Path::new(p).parent()).ok_or(MergeFail::Save)?;
    let base = merge_base(&texts.iter().map(|t| t.0.as_str()).collect::<Vec<_>>());
    if stop() {
        return Err(MergeFail::Stop);
    }
    let saved = save_unique(dir, |k| merged_name(ko, &base, ext, k), made.out.as_bytes()).map_err(|_| MergeFail::Save)?;
    Ok((saved, made, old))
}

// The status line's words when it is over; (text, warn).
fn merge_text(ko: bool, res: &std::result::Result<(String, Merged, usize), MergeFail>, cp: u32) -> (String, bool) {
    let (saved, m, old) = match res {
        Ok(r) => r,
        Err(f) => {
            let (one, all) = (RECODE_MAX >> 20, MERGE_TOTAL >> 20);
            let cut = |s: &str| mid_cut(s, 40);
            let (en, k) = match f {
                MergeFail::Stop => ("stopped".to_string(), "멈춤".to_string()),
                MergeFail::Cancel => ("cancelled".into(), "취소함".into()),
                MergeFail::Few => ("fewer than 2 of the files have rows to combine".into(), "합칠 내용이 있는 파일이 2개가 안 됨".into()),
                MergeFail::Total => (format!("over {all} MB together"), format!("모두 더해 {all}MB가 넘음")),
                MergeFail::Save => ("couldn't save the new file (read-only folder, full disk or a name too long)".into(), "새 파일을 저장하지 못함 (읽기 전용 폴더, 디스크 부족, 너무 긴 이름)".into()),
                MergeFail::Online(n) => (format!("{} is online-only: download it first", cut(n)), format!("{}: 온라인 전용이라 먼저 내려받아야 함", cut(n))),
                MergeFail::Big(n) => (format!("{} is over {one} MB", cut(n)), format!("{}: {one}MB가 넘음", cut(n))),
                MergeFail::Unread(n) => (format!("{} couldn't be read whole as text", cut(n)), format!("{}: 텍스트로 끝까지 읽지 못함", cut(n))),
                MergeFail::Quote(n) => (format!("{} has a quote that is never closed", cut(n)), format!("{}: 닫히지 않은 따옴표가 있음", cut(n))),
                MergeFail::Sep(n, first) => (format!("{} uses another separator than {}", cut(n), cut(first)), format!("{}: 구분자가 {}와(과) 다름", cut(n), cut(first))),
            };
            let text = if ko { format!("파일을 합치지 않았습니다 · {k}") } else { format!("Nothing was combined · {en}") };
            return (text, !matches!(f, MergeFail::Stop | MergeFail::Cancel));
        }
    };
    let (n, name, rows) = (m.files, mid_cut(saved, 40), group_digits(m.rows as u64));
    let mut t = if ko { format!("파일 {n}개를 합침: {name} · {rows}행") } else { format!("Combined {n} files: {name} · {rows} {}", if m.rows == 1 { "row" } else { "rows" }) };
    if let Some(title) = &m.title {
        // its start: a first row of data that every file happened to share shows here
        let head: String = title.chars().take(24).collect();
        let dots = if head.len() < title.len() { "…" } else { "" };
        t += &if ko { format!(" · 제목 줄 ‘{head}{dots}’은 한 번만") } else { format!(" · header row “{head}{dots}” only once") };
    }
    if *old > 0 {
        t += &if ko { format!(" · CP{cp}로 읽음 {old}") } else { format!(" · {old} read as CP{cp}") };
    }
    if m.skipped > 0 {
        t += &if ko { format!(" · 내용이 없어 건너뜀 {}", m.skipped) } else { format!(" · {} without rows skipped", m.skipped) };
    }
    (t, false)
}

fn differ_text(ko: bool, first: &str, others: &[&str]) -> String {
    let (a, b, more) = (mid_cut(first, 60), mid_cut(others[0], 60), others.len() - 1);
    if ko {
        let more = if more > 0 { format!(" 외 {more}개") } else { String::new() };
        format!("제목 줄이 다릅니다. 그대로 모두 이어 붙일까요?\n\n첫 파일: {a}\n첫 줄이 다른 파일: {b}{more}\n\n제목 줄을 포함해 어떤 줄도 빼지 않습니다.")
    } else {
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        format!("The header rows differ. Combine all of them as they are?\n\nFirst file: {a}\nAnother first row: {b}{more}\n\nNo line is left out, header rows included.")
    }
}

pub(crate) unsafe fn merge_menu(menu: HMENU, ok: bool) {
    let flags = if ok && !MERGING.load(Ordering::SeqCst) { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_MERGE, &HSTRING::from(tr2(M_MERGE)));
}

// Picked from the ⇄ menu: the selection it counted, checked again; read and joined on a worker thread.
pub(crate) unsafe fn merge_pick(src: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let here = app(|a| a.s.paths[src].clone());
    if !merge_ok(&picked, true, &here) || MERGING.swap(true, Ordering::SeqCst) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let done = MergingDone; // released when the worker ends, or right away if it can't start
    let files = by_name(picked.unwrap_or_default());
    RECODE_STOP.store(false, Ordering::Relaxed); // a cancelled restart may have left it up
    let (main, ko, cp) = (app(|a| a.main.0 as isize), KO.load(Ordering::Relaxed), legacy_cp());
    set_note(tr("Combining the files…", "파일 합치는 중…").into());
    let busy = Busy::new();
    let job = std::thread::Builder::new().spawn(move || {
        let (_busy, _done) = (busy, done);
        let start = Instant::now();
        let ask = |first: &str, others: &[&str]| unsafe { ask_do(None, "Grids", &differ_text(ko, first, others), tr("&Yes, combine them", "모두 이어 붙이기(&Y)"), tr2(NO_CANCEL), true, false) };
        let res = merge_work(&files, ko, cp, &|| RECODE_STOP.load(Ordering::Relaxed), &ask);
        if res.is_err() {
            off_drop();
        }
        let (text, warn) = merge_text(ko, &res, cp);
        // the user's own no, however long the question stood: no "it's over" notification
        let took = if matches!(res, Err(MergeFail::Cancel)) { Duration::ZERO } else { start.elapsed() };
        if let (Ok((name, ..)), Some(dir)) = (res, Path::new(&files[0]).parent()) {
            *PACK_PICK.lock().unwrap_or_else(|e| e.into_inner()) = Some((src, dir.to_string_lossy().into_owned(), name));
        }
        // said as a ZIP's is (paste.rs copy_done_msg), the new file selected once the pane lists it
        *UNPACK_DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some((text, took, warn));
        _ = PostMessageW(Some(HWND(main as _)), WM_COPY_DONE, WPARAM(0), LPARAM(0));
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn csv(texts: &[&str], yes: bool) -> std::result::Result<Merged, MergeFail> {
        let files: Vec<(String, String)> = texts.iter().enumerate().map(|(k, t)| (format!("{k}.csv"), t.to_string())).collect();
        merge_csv(&files, false, &|_, _| yes)
    }

    #[test]
    fn merge_csv_rows() {
        // (the files, the result, its rows, the header kept once, files skipped)
        let table: [(&[&str], &str, usize, Option<&str>, usize); 9] = [
            (&["날짜,값\r\n1,001\r\n", "날짜,값\r\n2,\"a\"\r\n"], "날짜,값\r\n1,001\r\n2,\"a\"\r\n", 2, Some("날짜,값"), 0),
            (&["a,b\n1,2", "a,b \r\n3,4", "\n\na,b\n5,6"], "a,b\n1,2\n3,4\r\n5,6", 3, Some("a,b"), 0), // no last line break; CRLF, blanks
            (&["2026-01-01,5\n1,2\n", "2026-01-01,5\n3,4\n"], "2026-01-01,5\n1,2\n2026-01-01,5\n3,4\n", 4, None, 0), // no letters: data
            (&["a,b\n1,2\n", "a,c\n3,4\n"], "a,b\n1,2\na,c\n3,4\n", 4, None, 0), // differ, and the answer was yes
            (&["\"a\nx\",b\n1,\"p\nq\"\n", "\"a\nx\",b\n2,3\n"], "\"a\nx\",b\n1,\"p\nq\"\n2,3\n", 2, Some("a x,b"), 0), // a line break in quotes
            (&["sep=;\na;b\n1;2\n", "sep=;\na;b\n3;4\n"], "sep=;\na;b\n1;2\n3;4\n", 2, Some("a;b"), 0),
            (&["", "a,b\n1,2\n", "a,b\n", "a,b\n3,4\n"], "a,b\n1,2\n3,4\n", 2, Some("a,b"), 2), // empty, a header only
            (&["a,b\n1,5\" x\n", "a,b\n2,\"\"\"q\"\"\"\n"], "a,b\n1,5\" x\n2,\"\"\"q\"\"\"\n", 2, Some("a,b"), 0),
            (&["a,b\n1,2\n", "3,4\n"], "a,b\n1,2\n3,4\n", 3, None, 0), // a single row that isn't the header is never skipped
        ];
        for (files, out, rows, title, skipped) in table {
            let m = csv(files, true).unwrap_or_else(|e| panic!("{files:?}: {e:?}"));
            assert_eq!(m.out, format!("\u{FEFF}{out}"), "{files:?}");
            let title = title.map(|t| t.replace(';', ",")); // its cells, as the note shows them
            assert_eq!((m.rows, m.title, m.skipped, m.files), (rows, title, skipped, files.len() - skipped), "{files:?}");
        }
        for (files, fail) in [
            (&["a,b\n1,2\n", "a,c\n3,4\n"][..], MergeFail::Cancel),
            (&["a,b\n1,2\n", "a,b\n\"3,4\n"], MergeFail::Quote("1.csv".into())),
            (&["a,b\n1,2\n", "a;b\n3;4\n"], MergeFail::Sep("1.csv".into(), "0.csv".into())),
            (&["a,b\n1,2\n", "\r\n"], MergeFail::Few),
            (&["a,b\n1,2\n", "a,b\n"], MergeFail::Few),
        ] {
            assert_eq!(csv(files, false), Err(fail), "{files:?}");
        }
    }

    // csv_scan against csv_rows, whose quote rules it repeats.
    #[test]
    fn merge_scan_is_csv_rows() {
        for t in ["a,b\r\n1,2", "\"a\n\"\"b\",c\nd\n", "x\"y\",z\n\"\"\"\",1\n", "\"\",\"\"\n,\n", "a", "\"a\"b\"c,d\ne"] {
            let (head, rows, open) = csv_scan(t, ',');
            let all = csv_rows(t, ',', usize::MAX).0;
            assert_eq!((rows, open), (all.len(), false), "{t:?}");
            assert_eq!(csv_rows(&t[..head], ',', usize::MAX).0, all[..1], "{t:?}");
        }
        assert!(csv_scan("a,\"b\"\"\n", ',').2);
        assert_eq!(csv_scan("a\n\r\n\nb\n", ','), (2, 2, false)); // blank lines are no rows
    }

    #[test]
    fn merge_names_and_words() {
        for (names, base) in [
            (&["2026 매출 1월.csv", "2026 매출 10월.csv"][..], "2026 매출"),
            (&["data1.csv", "data10.csv", "data11.csv"], "data"),
            (&["sales-2026-01.csv", "sales-2026-02.csv"], "sales-2026"),
            (&["1월.csv", "2월.csv"], ""),
        ] {
            assert_eq!(merge_base(names), base, "{names:?}");
        }
        assert_eq!(merged_name(true, "매출", "csv", 1), "매출 (합침).csv");
        assert_eq!((merged_name(true, "", "csv", 2), merged_name(false, "", "TXT", 1)), ("합친 파일 (2).csv".into(), "Merged files.TXT".into()));
        let pick = |names: &[&str]| Ok(names.iter().map(|n| format!(r"C:\p\{n}")).collect::<Vec<_>>());
        assert!(merge_ok(&pick(&["a.csv", "b.CSV"]), true, r"C:\p"));
        for names in [&["a.csv"][..], &["a.csv", "b.txt"], &["a.xlsx", "b.xlsx"], &["a.csv", r"sub\b.csv"], &["a", "b"]] {
            assert!(!merge_ok(&pick(names), true, r"C:\p"), "{names:?}");
        }
        assert!(!merge_ok(&pick(&["a.csv", "b.csv"]), false, r"C:\p") && !merge_ok(&Err(Pick::Empty), true, r"C:\p"));
        let m = Merged { files: 12, rows: 3456, skipped: 1, title: Some("날짜,지점".into()), ..Default::default() };
        let res = Ok(("2026 매출 (합침).csv".to_string(), m, 3));
        assert_eq!(merge_text(true, &res, 949).0, "파일 12개를 합침: 2026 매출 (합침).csv · 3,456행 · 제목 줄 ‘날짜,지점’은 한 번만 · CP949로 읽음 3 · 내용이 없어 건너뜀 1");
        assert_eq!(merge_text(false, &res, 949).0, "Combined 12 files: 2026 매출 (합침).csv · 3,456 rows · header row “날짜,지점” only once · 3 read as CP949 · 1 without rows skipped");
        assert_eq!(merge_text(true, &Err(MergeFail::Quote("3월.csv".into())), 949), ("파일을 합치지 않았습니다 · 3월.csv: 닫히지 않은 따옴표가 있음".into(), true));
    }

    #[test]
    fn merge_real_files() {
        let d = std::env::temp_dir().join(format!("grids-merge-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // CP949, UTF-8, UTF-8 with a BOM, UTF-16: "한글,n" and a row each
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("한글,n\r\n4,d".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let bytes: [&[u8]; 4] = [b"\xC7\xD1\xB1\xDB,n\r\n1,a", "한글,n\r\n2,b\r\n".as_bytes(), "\u{FEFF}한글,n\r\n3,c\r\n".as_bytes(), &utf16];
        let files: Vec<String> = (0..4).map(|k| d.join(format!("표 {}.csv", k + 1)).to_string_lossy().into_owned()).collect();
        for (f, b) in files.iter().zip(bytes) {
            std::fs::write(f, b).unwrap();
        }
        let run = |files: &[String]| merge_work(files, true, 949, &|| false, &|_, _| false);
        let count = || std::fs::read_dir(&d).unwrap().count();
        for name in ["합친 파일.csv", "합친 파일 (2).csv"] {
            let (saved, m, old) = run(&files).unwrap();
            assert_eq!((saved.as_str(), m.rows, old), (name, 4, 1));
            let text = std::fs::read_to_string(d.join(name)).unwrap();
            assert_eq!(text, "\u{FEFF}한글,n\r\n1,a\r\n2,b\r\n3,c\r\n4,d"); // one BOM, at the start
        }
        // one that can't be used, last: no new file at all
        let bad = d.join("표 5.csv").to_string_lossy().into_owned();
        let with_bad = [files.clone(), vec![bad.clone()]].concat();
        let name = || "표 5.csv".to_string();
        for (b, fail) in [
            (&b"\xEF\xBB\xBF\xC7\xD1,n\r\n5,e\r\n"[..], MergeFail::Unread(name())), // a BOM, then no UTF-8
            (b"\0\x01", MergeFail::Unread(name())),
            ("한글,n\r\n\"5,e\r\n".as_bytes(), MergeFail::Quote(name())),
            ("다름,n\r\n5,e\r\n".as_bytes(), MergeFail::Cancel),
        ] {
            std::fs::write(&bad, b).unwrap();
            assert_eq!(run(&with_bad), Err(fail));
            assert_eq!(count(), 7);
        }
        std::fs::File::create(&bad).unwrap().set_len(RECODE_MAX + 1).unwrap();
        assert_eq!(run(&with_bad), Err(MergeFail::Big(name())));
        assert_eq!(merge_work(&files, true, 949, &|| true, &|_, _| true), Err(MergeFail::Stop));
        assert_eq!(count(), 7);
        for (f, b) in files.iter().zip(bytes) {
            assert_eq!(std::fs::read(f).unwrap(), b, "{f}");
        }
        // text files: everything, in order
        let logs = ["a.log", "b.log"].map(|n| d.join(n).to_string_lossy().into_owned());
        std::fs::write(&logs[0], "x\ny").unwrap();
        std::fs::write(&logs[1], "x\n").unwrap();
        let (saved, m, _) = run(&logs).unwrap();
        assert_eq!((std::fs::read_to_string(d.join(saved)).unwrap().as_str(), m.rows), ("\u{FEFF}x\ny\nx\n", 3));
        _ = std::fs::remove_dir_all(&d);
    }
}
