use crate::*;
use std::collections::HashMap;
use std::ops::Range;

// ---------- ⇄ menu: the text of two selected documents, side by side ----------
// Two versions of an HWP, Word, PowerPoint or text file: their text (preview.rs doc_text) matched line by line, the
// changed words marked, as one page in the default browser. Both files are only read. Like Total Commander's Compare
// by Content, Word's Compare and VS Code's Compare Selected.

pub(crate) const ID_DOCCMP: usize = 1192; // ⇄ menu (1191 is the view menu's ID_VIEW_RESET)
// The page, written over in %TEMP% each time and removed at the next start (README's "Removing Grids" names it).
pub(crate) const COMPARE_FILE: &str = "grids-compare.html";
const LINE_EDITS: usize = 2000; // more lines gone and come than this: what lies between counts as changed whole
const WORD_EDITS: usize = 200; // the same for the words of one line
const AROUND: usize = 3; // unchanged lines kept next to a change
const SAME: (&str, &str) = ("The two documents' body text is the same (formatting, pictures and equation signs such as roots not compared)", "두 문서의 본문 글이 같음 (서식·그림과 근호 같은 수식 기호는 비교하지 않음)");
const SAME_PART: (&str, &str) = ("The part that was read is the same (not all of the text could be read)", "읽은 앞부분은 같음 (글 전체를 읽지는 못함)");

// one comparison at a time: the menu entry is grey meanwhile
static COMPARING: AtomicBool = AtomicBool::new(false);

struct ComparingDone;
impl Drop for ComparingDone {
    fn drop(&mut self) {
        COMPARING.store(false, Ordering::SeqCst);
    }
}

// Two files, both of a kind whose text can be read; by their names, no disk asked.
fn compare_ok(picked: &std::result::Result<Vec<String>, Pick>, no_dirs: bool) -> bool {
    no_dirs && picked.as_ref().is_ok_and(|p| p.len() == 2 && p.iter().all(|f| has_doc_text(f)))
}

pub(crate) unsafe fn compare_menu(menu: HMENU, picked: &std::result::Result<Vec<String>, Pick>, no_dirs: bool) {
    let ok = compare_ok(picked, no_dirs) && !COMPARING.load(Ordering::SeqCst);
    _ = AppendMenuW(menu, if ok { MF_STRING } else { MF_STRING | MF_GRAYED }, ID_DOCCMP, &HSTRING::from(tr2(M_DOCCMP)));
}

pub(crate) unsafe fn compare_pick(picked: std::result::Result<Vec<String>, Pick>) {
    if !compare_ok(&picked, true) || COMPARING.swap(true, Ordering::SeqCst) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let done = ComparingDone; // released when the worker ends, or right away if it can't start
    let two = picked.unwrap_or_default();
    set_note(tr("Comparing the two documents…", "두 문서 비교하는 중…").into());
    let busy = Busy::new();
    let job = std::thread::Builder::new().spawn(move || {
        let (_busy, _done) = (busy, done);
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let (text, warn) = compare(two, KO.load(Ordering::Relaxed));
        save_note(text, warn);
        if com {
            CoUninitialize();
        }
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// Worker thread: reads both, opens the page if they differ. The note to show, and whether it is a warning.
unsafe fn compare(mut two: Vec<String>, ko: bool) -> (String, bool) {
    let modified = |p: &String| std::fs::metadata(p).and_then(|m| m.modified());
    two.sort_by_key(|p| modified(p).ok()); // the older on the left
    let mut docs = Vec::new();
    for p in &two {
        match doc_text(p) {
            Ok((text, cut)) => docs.push(Doc { name: base_of(p).into(), date: preview::when(modified(p)).unwrap_or_default(), text, cut }),
            Err(why) => return (format!("{}: {} · {why}", tr("Can't compare the text", "글을 비교할 수 없음"), mid_cut(base_of(p), 40)), true),
        }
    }
    let (a, b) = (lines_of(&docs[0].text), lines_of(&docs[1].text));
    let spans = diff_lines(&a, &b, LINE_EDITS);
    let n = changes(&spans);
    if n == 0 {
        return (tr2(if docs.iter().any(|d| d.cut) { SAME_PART } else { SAME }).into(), false);
    }
    match open_page(COMPARE_FILE, &compare_html(&docs[0], &docs[1], &a, &b, &spans, ko), ko) {
        Ok(()) if ko => (format!("바뀐 곳 {n}곳 · 브라우저에 나란히 엶"), false),
        Ok(()) => (format!("Places changed: {n} · opened side by side in the browser"), false),
        Err(why) => (format!("{}: {why}", tr("Can't open the comparison", "비교 결과를 열 수 없음")), true),
    }
}

struct Doc {
    name: String,
    date: String,
    text: String,
    cut: bool, // only part of the text was read
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Same,
    Changed,
    Bulk, // over the edit limit: changed as a whole, its lines not matched to each other
}

#[derive(Debug)]
struct Span {
    a: Range<usize>,
    b: Range<usize>,
    kind: Kind,
}

fn changes(spans: &[Span]) -> usize {
    spans.iter().filter(|s| s.kind != Kind::Same).count()
}

// Blanks at a line's end and CRLF / LF don't count.
fn lines_of(text: &str) -> Vec<&str> {
    text.lines().map(str::trim_end).collect()
}

// Words, runs of blanks, and every other sign by itself.
fn words_of(line: &str) -> Vec<&str> {
    let class = |c: char| if c.is_alphanumeric() { 0 } else if c.is_whitespace() { 1 } else { 2 };
    let (mut out, mut start, mut last) = (Vec::new(), 0, 2);
    for (i, k) in line.char_indices().map(|(i, c)| (i, class(c))).chain([(line.len(), 2)]) {
        if i > start && (k != last || k == 2) {
            out.push(&line[start..i]);
            start = i;
        }
        last = k;
    }
    out
}

// a and b (lines, or one line's words) cut into spans that cover both in order. Past `max` items gone and come, all
// between what both begin and end with is one Bulk span: that bounds the time and the memory.
fn diff_lines(a: &[&str], b: &[&str], max: usize) -> Vec<Span> {
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (ma, mb) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut ids: HashMap<&str, u32> = HashMap::new();
    let number = |&s| {
        let n = ids.len() as u32;
        *ids.entry(s).or_insert(n)
    };
    let mut ia: Vec<u32> = ma.iter().chain(mb).map(number).collect();
    let ib = ia.split_off(ma.len());
    // with one side empty there is nothing to match
    let runs = if ia.is_empty() || ib.is_empty() { Some(Vec::new()) } else { myers(&ia, &ib, max) };
    let gap = if runs.is_some() { Kind::Changed } else { Kind::Bulk };
    let mut same = vec![(0, 0, head)]; // (start in a, start in b, length)
    same.extend(runs.unwrap_or_default().into_iter().map(|(x, y, n)| (head + x, head + y, n)));
    same.push((a.len() - tail, b.len() - tail, tail));
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    for (x, y, n) in same {
        if i < x || j < y {
            out.push(Span { a: i..x, b: j..y, kind: gap });
        }
        if n > 0 {
            out.push(Span { a: x..x + n, b: y..y + n, kind: Kind::Same });
        }
        (i, j) = (x + n, y + n);
    }
    out
}

// Myers' O(ND) difference: the runs both share, (start in a, start in b, length) in order. None: more than `max`
// items gone and come. The steps kept to walk back take about max² u32s (16 MB at 2,000).
fn myers(a: &[u32], b: &[u32], max: usize) -> Option<Vec<(usize, usize, usize)>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let max = max.min(a.len() + b.len()) as isize;
    let mid = max + 1;
    let mut far = vec![0u32; 2 * max as usize + 3]; // the furthest x on each diagonal k = x - y, at mid + k
    let mut steps: Vec<Vec<u32>> = Vec::new(); // `far` for -d..=d after each step d
    for d in 0..=max {
        for k in (-d..=d).step_by(2) {
            let at = (mid + k) as usize;
            let down = k == -d || (k != d && far[at - 1] < far[at + 1]);
            let mut x = if down { far[at + 1] } else { far[at - 1] + 1 } as isize;
            while x < n && x - k < m && a[x as usize] == b[(x - k) as usize] {
                x += 1;
            }
            far[at] = x as u32;
            if x >= n && x - k >= m {
                return Some(walk_back(&steps, n, m));
            }
        }
        steps.push(far[(mid - d) as usize..=(mid + d) as usize].to_vec());
    }
    None
}

fn walk_back(steps: &[Vec<u32>], mut x: isize, mut y: isize) -> Vec<(usize, usize, usize)> {
    let mut runs = Vec::new();
    for d in (0..=steps.len() as isize).rev() {
        let k = x - y;
        // where step d came from, and where its run of equal items starts
        let (mut from, mut start) = ((0, 0), 0);
        if d > 0 {
            let far = |k: isize| steps[d as usize - 1][(k + d - 1) as usize] as isize;
            let down = k == -d || (k != d && far(k - 1) < far(k + 1));
            let pk = if down { k + 1 } else { k - 1 };
            from = (far(pk), far(pk) - pk);
            start = if down { from.0 } else { from.0 + 1 };
        }
        if x > start {
            runs.push((start as usize, (start - k) as usize, (x - start) as usize));
        }
        (x, y) = from;
    }
    runs.reverse();
    runs
}

fn marked(tag: &str, text: &str) -> String {
    if text.is_empty() { String::new() } else { format!("<{tag}>{}</{tag}>", html_esc(text)) }
}

// A changed line's two sides, only the words that differ marked.
fn word_marks(old: &str, new: &str) -> (String, String) {
    let (a, b) = (words_of(old), words_of(new));
    let (mut l, mut r) = (String::new(), String::new());
    for s in diff_lines(&a, &b, WORD_EDITS) {
        let (x, y) = (a[s.a].concat(), b[s.b].concat());
        let same = s.kind == Kind::Same;
        l += &if same { html_esc(&x) } else { marked("del", &x) };
        r += &if same { html_esc(&y) } else { marked("ins", &y) };
    }
    (l, r)
}

fn compare_html(old: &Doc, new: &Doc, a: &[&str], b: &[&str], spans: &[Span], ko: bool) -> String {
    let n = changes(spans);
    let (lang, title, count, fold) = if ko { ("ko", "두 문서의 글 비교", "바뀐 곳", "같은 줄") } else { ("en", "Text of two documents compared", "Places changed:", "Unchanged lines:") };
    let unit = |u: &'static str| if ko { u } else { "" };
    let note = if ko {
        "왼쪽이 수정한 날짜가 오래된 파일입니다. 줄 끝 공백과 줄바꿈 방식(CRLF/LF) 차이는 무시했습니다. 본문 글만 비교하며 서식·그림은 비교하지 않습니다(머리말·꼬리말은 빠질 수 있음). 파워포인트의 발표자 노트는 그 슬라이드 글 뒤에, 워드의 각주·미주는 본문 뒤에, 한글 문서의 각주·미주는 그 문단 바로 뒤에 이어서 비교합니다. 워드의 머리글·바닥글·메모도 본문 뒤에 이어서 비교하며, 머리글·바닥글의 쪽 번호·자동 날짜와 시각·파일 이름은 뺍니다. 수식은 글로 풀어 읽습니다. 워드·파워포인트는 1/2, x^2처럼 읽고 근호·괄호 같은 기호는 비교하지 않으며, 한글 문서는 수식 편집기에 친 명령 글 그대로(예: 1 over 2) 그 문단 바로 뒤에 이어서 비교합니다."
    } else {
        "The file modified earlier is on the left. Blanks at line ends and CRLF / LF differences are ignored. Only the body text is compared, not formatting or pictures (headers and footers may be missing). PowerPoint speaker notes are compared after their slide's text, a Word document's footnotes and endnotes are compared after its body, a Hangul document's right after their paragraph. A Word document's headers, footers and comments are compared after its body too, without the page numbers, automatic dates and times, and file name in its headers and footers. Equations are read as text: in Word and PowerPoint like 1/2 and x^2, without signs such as roots and brackets; in a Hangul document as typed in its equation editor (such as 1 over 2), right after their paragraph."
    };
    let part = match (old.cut || new.cut, ko) {
        (false, _) => "",
        (_, true) => "<p><strong>글을 일부만 읽어, 읽은 앞부분만 비교했습니다.</strong></p>",
        (_, false) => "<p><strong>Not all of the text could be read: only the part that was is compared.</strong></p>",
    };
    let head = |d: &Doc| format!("<th scope=\"col\">{}<br>{}</th>", html_esc(&d.name), html_esc(&d.date));
    // no script and nothing from outside can run or load, whatever the documents hold
    let mut h = format!(
        "<!doctype html><html lang=\"{lang}\"><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\"><title>{title}</title><style>\n\
:root{{color-scheme:light dark}}body{{font:14px/1.6 'Segoe UI','Malgun Gothic',sans-serif;margin:1.5em;color:#1b1b1b;background:#fff}}h1{{font-size:1.3em}}\n\
table{{border-collapse:collapse;table-layout:fixed;width:100%}}th,td{{width:50%;text-align:left;vertical-align:top;padding:.15em .6em;border:1px solid #ddd;overflow-wrap:anywhere}}\n\
td{{white-space:pre-wrap}}.c td{{background:#fafafa}}.f td{{text-align:center;color:#5a5a5a;background:#eee}}\n\
del{{color:#8a0000;background:#ffd9d9;text-decoration:line-through}}ins{{color:#0b4f12;background:#cdf3d0;text-decoration:underline}}\n\
@media screen and (prefers-color-scheme:dark){{body{{color:#e6e6e6;background:#1e1e1e}}th,td{{border-color:#444}}.c td{{background:#262626}}.f td{{color:#b5b5b5;background:#333}}del{{color:#ffc9c9;background:#5a1d1d}}ins{{color:#c8f5cc;background:#1c4a22}}}}\n\
@media print{{body{{margin:0}}tr{{break-inside:avoid}}}}\n\
</style></head><body><h1>{title} · {count} {n}{}</h1><p>{note}</p>{part}\n<table><thead><tr>{}{}</tr></thead>\n",
        unit("곳"),
        head(old),
        head(new)
    );
    for (at, s) in spans.iter().enumerate() {
        let (a, b) = (&a[s.a.clone()], &b[s.b.clone()]);
        // of an unchanged stretch, only the lines next to a change
        let first = if at > 0 { AROUND.min(a.len()) } else { 0 };
        let last = if at + 1 < spans.len() { AROUND.min(a.len() - first) } else { 0 };
        for k in 0..a.len().max(b.len()) {
            let (class, l, r) = match (a.get(k), b.get(k), s.kind) {
                (Some(_), _, Kind::Same) if k >= first && k < a.len() - last => {
                    if k == first {
                        h += &format!("<tr class=\"f\"><td colspan=\"2\">{fold} {}{}</td></tr>\n", a.len() - first - last, unit("개"));
                    }
                    continue;
                }
                (Some(x), Some(y), Kind::Same) => ("", html_esc(x), html_esc(y)),
                (Some(x), Some(y), Kind::Changed) => {
                    let (l, r) = word_marks(x, y);
                    (" class=\"c\"", l, r)
                }
                (x, y, _) => (" class=\"c\"", marked("del", x.unwrap_or(&"")), marked("ins", y.unwrap_or(&""))),
            };
            h += &format!("<tr{class}><td>{l}</td><td>{r}</td></tr>\n");
        }
    }
    h + "</table></body></html>\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    // The spans as "=3 -1+2 …" ("!" for Bulk), once they are checked to cover both sides in order and match.
    fn shape(a: &[&str], b: &[&str], max: usize) -> String {
        let (mut i, mut j, mut out) = (0, 0, Vec::new());
        for s in diff_lines(a, b, max) {
            assert_eq!((s.a.start, s.b.start), (i, j), "{a:?} {b:?}");
            assert!(s.kind != Kind::Same || a[s.a.clone()] == b[s.b.clone()], "{a:?} {b:?}");
            (i, j) = (s.a.end, s.b.end);
            out.push(match s.kind {
                Kind::Same => format!("={}", s.a.len()),
                k => format!("{}{}+{}", if k == Kind::Bulk { "!" } else { "-" }, s.a.len(), s.b.len()),
            });
        }
        assert_eq!((i, j), (a.len(), b.len()), "{a:?} {b:?}");
        out.join(" ")
    }

    #[test]
    fn lines_matched() {
        for (a, b, max, want) in [
            ("a b c", "a b c", 9, "=3"),
            ("a c", "a b c", 9, "=1 -0+1 =1"),
            ("a b c", "a c", 9, "=1 -1+0 =1"),
            ("a b c d e f", "a x c d y f", 9, "=1 -1+1 =2 -1+1 =1"),
            ("", "a b", 9, "-0+2"),
            ("", "", 9, ""),
            ("s a b c d e", "s 1 b 2 3 e", 6, "=1 -1+1 =1 -2+2 =1"),
            ("s a b c d e", "s 1 b 2 3 e", 5, "=1 !4+4 =1"), // over the limit: one block
        ] {
            assert_eq!(shape(&a.split_terminator(' ').collect::<Vec<_>>(), &b.split_terminator(' ').collect::<Vec<_>>(), max), want, "{a} / {b}");
        }
        // short texts of two letters, repeats and all: both sides always whole again (shape checks it)
        let bits = |n: usize| (0..6).map(|k| if n >> k & 1 == 1 { "a" } else { "b" }).collect::<Vec<_>>();
        for n in 0..4096 {
            shape(&bits(n % 64), &bits(n / 64)[..n % 7], 12);
        }
        assert_eq!(lines_of("가 \r\n나\t\r\n"), lines_of("가\n나"));
    }

    #[test]
    fn words_marked() {
        assert_eq!(words_of("계약금은 1,000원."), ["계약금은", " ", "1", ",", "000원", "."]);
        let (l, r) = word_marks("계약금은 천만 원으로 한다.", "계약금은 이천만 원으로 한다.");
        assert_eq!((l.as_str(), r.as_str()), ("계약금은 <del>천만</del> 원으로 한다.", "계약금은 <ins>이천만</ins> 원으로 한다."));
    }

    // One cell of a Word table changed: its row is the one line that differs, only that word marked.
    #[test]
    fn table_row_marked() {
        let text = |price: &str| {
            let row = |c: [&str; 3]| format!("<w:tr>{}</w:tr>", c.map(|t| format!("<w:tc><w:p><w:r><w:t>{t}</w:t></w:r></w:p></w:tc>")).concat());
            let x = [row(["품목", "수량", "단가"]), row(["볼펜", "10", price]), row(["공책", "5", "900"])].concat();
            xml_text(&x, &["w:t"], &["w:p"], &[], &[], &[])
        };
        let (old, new) = (text("500"), text("700"));
        let (a, b) = (lines_of(&old), lines_of(&new));
        assert_eq!(shape(&a, &b, LINE_EDITS), "=1 -1+1 =1");
        assert_eq!(word_marks(a[1], b[1]), ("볼펜\t10\t<del>500</del>".into(), "볼펜\t10\t<ins>700</ins>".into()));
    }

    #[test]
    fn page() {
        let doc = |name: &str, x: &str, cut| {
            let same: String = (0..20).map(|k| format!("line{k}\n")).collect();
            Doc { name: name.into(), date: String::new(), text: format!("{same}<script>{x}</script>\n{same}{x}"), cut }
        };
        let html = |cut, ko| {
            let (old, new) = (doc("a<script>.txt", "x", false), doc("b&.txt", "y", cut));
            let (a, b) = (lines_of(&old.text), lines_of(&new.text));
            compare_html(&old, &new, &a, &b, &diff_lines(&a, &b, LINE_EDITS), ko)
        };
        let h = html(false, true);
        assert!(!h.contains("<script") && h.contains("default-src 'none'") && h.contains("a&lt;script&gt;.txt") && h.contains("b&amp;.txt"));
        assert!(h.contains("<td>&lt;script&gt;<del>x</del>&lt;/script&gt;</td><td>&lt;script&gt;<ins>y</ins>&lt;/script&gt;</td>"), "{h}");
        // of 20 same lines, the 3 before the first change are kept; between the two, 3 after and 3 before
        assert!(h.contains("바뀐 곳 2곳") && h.contains("같은 줄 17개") && h.contains("같은 줄 14개") && !h.contains("앞부분만"));
        assert_eq!(["line2<", "line3<", "line16<", "line17<"].map(|l| h.matches(l).count()), [2, 0, 0, 4]);
        let h = html(true, false);
        assert!(h.contains("Places changed: 2<") && h.contains("Unchanged lines: 17<") && h.contains("only the part that was is compared"));
    }

    #[test]
    fn menu_and_notes() {
        let ok = |v: &[&str], no_dirs| compare_ok(&Ok(v.iter().map(|s| s.to_string()).collect()), no_dirs);
        assert!(ok(&["a.hwp", "b.docx"], true) && !ok(&["a.hwp", "b.docx"], false));
        assert!(!ok(&["a.hwp", "b.xlsx"], true) && !ok(&["a.hwp"], true) && !compare_ok(&Err(Pick::Empty), true));
        assert!(SAME.0.contains("body text is the same") && SAME.1.contains("본문 글이 같음"));
        assert!(SAME_PART.0.starts_with("The part that was read") && SAME_PART.1.starts_with("읽은 앞부분은 같음"));
        assert_eq!(menu_glyph(ID_DOCCMP), Some(MI_DIFF));
    }
}
