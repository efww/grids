// HWP/HWPX pages for the preview, drawn by rhwp (MIT, github.com/edwardkim/rhwp). The document is laid out
// once per worker visit; each page is written as its own small PDF under %TEMP%\grids-hwp when the preview
// asks for it, and the PDF preview shows it like any other. One page at a time keeps the single preview worker
// free: moving to another file waits for at most one page, never for the whole document.
// SVG pictures go the same way, as one page (svg_pdf).
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use crate::preview::PDF_MAX;

pub(crate) fn is_hwp(path: &str) -> bool {
    matches!(crate::preview::ext_of(path).as_str(), "hwp" | "hwpx" | "hwpt")
}

thread_local! {
    // the last laid-out document, so the whole-document PDF right after the first page skips a second layout
    static LAST: RefCell<Option<(u64, rhwp::DocumentCore)>> = const { RefCell::new(None) };
}

// The same file unchanged gives the same name; an edited one a new name.
fn key(path: &str) -> Option<u64> {
    let m = std::fs::metadata(path).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (path, m.len(), m.modified().ok()).hash(&mut h);
    Some(h.finish())
}

// The folder under %TEMP% (README's "Removing Grids" names it).
pub(crate) const HWP_TEMP_DIR: &str = "grids-hwp";

fn dir() -> PathBuf {
    std::env::temp_dir().join(HWP_TEMP_DIR)
}

// Laid out documents are cheap to remake: anything older than a day goes when a new one is written.
fn sweep(d: &Path) {
    let old = std::time::Duration::from_secs(24 * 3600);
    for e in crate::status::until_err(std::fs::read_dir(d).into_iter().flatten(), &mut false) {
        if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > old) {
            _ = std::fs::remove_file(e.path());
        }
    }
}

// How long each step took, in %TEMP%\grids-hwp\log.txt.
pub(crate) fn log(line: String) {
    use std::io::Write;
    let d = dir();
    _ = std::fs::create_dir_all(&d);
    let file = d.join("log.txt");
    if std::fs::metadata(&file).is_ok_and(|m| m.len() > 256 * 1024) {
        _ = std::fs::remove_file(&file); // a few days of timings is plenty
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
        _ = writeln!(f, "{line}");
    }
}

fn has_font(file: &str) -> bool {
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let user = std::env::var("LOCALAPPDATA").map(|l| Path::new(&l).join(r"Microsoft\Windows\Fonts").join(file));
    Path::new(&sys).join("Fonts").join(file).exists() || user.is_ok_and(|p| p.exists())
}

// When none of a run's fonts is installed rhwp falls back to these, and a fallback that is missing too leaves
// the text blank. Batang is not on every Windows; Malgun Gothic is.
fn options() -> rhwp::renderer::pdf::PdfExportOptions {
    let mut o = rhwp::renderer::pdf::PdfExportOptions::default();
    let sans = "맑은 고딕".to_string();
    if !has_font("batang.ttc") {
        o.fallback_serif = sans.clone();
    }
    o.fallback_mono = sans;
    o.embed_text = false; // outlines only: a third of the memory, and nobody selects text in a preview
    o
}

// Some installed fonts (Hancom's 휴먼명조 among them) answer to their name but give no glyph outlines: rhwp
// picks them first, the text comes out blank, and the page is slow. Such a family is taken out of the page's
// font lists, so the next name in the list (Batang, Malgun Gothic, ...) draws the text instead.
struct Sink;
impl ttf_parser::OutlineBuilder for Sink {
    fn move_to(&mut self, _: f32, _: f32) {}
    fn line_to(&mut self, _: f32, _: f32) {}
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
    fn close(&mut self) {}
}

// A face is usable when it parses and the sample characters it maps have outlines.
fn usable(db: &fontdb::Database, id: fontdb::ID) -> bool {
    db.with_face_data(id, |data, i| {
        let Ok(f) = ttf_parser::Face::parse(data, i) else { return false };
        let mapped: Vec<_> = ['가', 'A', '1'].iter().filter_map(|&c| f.glyph_index(c)).collect();
        mapped.is_empty() || mapped.iter().any(|&g| f.outline_glyph(g, &mut Sink).is_some())
    })
    .unwrap_or(false)
}

// Installed under this name, but some face of it cannot be drawn.
fn broken_family(db: &fontdb::Database, name: &str) -> bool {
    db.faces()
        .filter(|f| f.families.iter().any(|(n, _)| n == name || n.eq_ignore_ascii_case(name)))
        .any(|f| !usable(db, f.id))
}

fn system_fonts() -> &'static fontdb::Database {
    static DB: std::sync::OnceLock<fontdb::Database> = std::sync::OnceLock::new();
    DB.get_or_init(|| {
        let t = std::time::Instant::now();
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        log(format!("fonts {} faces {}ms", db.len(), t.elapsed().as_millis()));
        db
    })
}

// Every font-family="a,b,c" of the page with the broken names left out; the names dropped, for the log.
fn drop_broken_fonts(svg: &str, broken: &mut impl FnMut(&str) -> bool) -> (String, Vec<String>) {
    const ATTR: &str = "font-family=\"";
    let (mut out, mut rest, mut dropped) = (String::with_capacity(svg.len()), svg, Vec::new());
    let mut seen = std::collections::HashMap::<String, String>::new();
    while let Some(i) = rest.find(ATTR) {
        out.push_str(&rest[..i + ATTR.len()]);
        rest = &rest[i + ATTR.len()..];
        let Some(end) = rest.find('"') else { break };
        let list = &rest[..end];
        let kept = seen.entry(list.to_string()).or_insert_with(|| {
            let kept: Vec<&str> = list
                .split(',')
                .filter(|item| {
                    let name = item.trim().trim_matches(|c| c == '\'' || c == '"');
                    let name = name.trim_start_matches("&apos;").trim_end_matches("&apos;");
                    let name = name.trim_start_matches("&quot;").trim_end_matches("&quot;");
                    let bad = !name.is_empty() && broken(name);
                    if bad && !dropped.iter().any(|d| d == name) {
                        dropped.push(name.to_string());
                    }
                    !bad
                })
                .collect();
            if kept.is_empty() { "serif".to_string() } else { kept.join(",") }
        });
        out.push_str(kept);
        rest = &rest[end..];
    }
    out.push_str(rest);
    (out, dropped)
}

fn page_pdf_bytes(c: &rhwp::DocumentCore, i: u32) -> Option<Vec<u8>> {
    let svg = c.render_page_svg_layer_with_profile_native(i, rhwp::paint::RenderProfile::Print).ok()?;
    let db = system_fonts();
    static VERDICT: std::sync::Mutex<Option<std::collections::HashMap<String, bool>>> = std::sync::Mutex::new(None);
    let (svg, dropped) = drop_broken_fonts(&svg, &mut |name| {
        let mut v = VERDICT.lock().unwrap_or_else(|e| e.into_inner());
        *v.get_or_insert_with(Default::default).entry(name.to_string()).or_insert_with(|| broken_family(db, name))
    });
    if !dropped.is_empty() {
        log(format!("page {} fonts skipped (no outlines): {}", i + 1, dropped.join(", ")));
    }
    rhwp::renderer::pdf::svgs_to_pdf_with_options(&[svg], &options()).ok()
}

fn layout(path: &str) -> Option<rhwp::DocumentCore> {
    let bytes = std::fs::read(path).ok()?;
    let opened = rhwp::service::DocumentService::new()
        .with_title_scan(false)
        .open_bytes(&bytes, &rhwp::service::OpenOptions::new())
        .ok()?;
    Some(opened.into_core())
}

fn write(file: &Path, pdf: &[u8]) -> Option<()> {
    let d = file.parent()?;
    std::fs::create_dir_all(d).ok()?;
    sweep(d);
    // whole or not at all: another worker may open the same name at any moment
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, pdf).ok()?;
    std::fs::rename(&tmp, file).ok().or_else(|| {
        _ = std::fs::remove_file(&tmp);
        file.exists().then_some(())
    })
}

// A broken or unusual document must not take the window down with it: rhwp runs behind catch_unwind.
fn guarded<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    catch_unwind(AssertUnwindSafe(f)).ok().flatten()
}

// The laid-out document, from the worker's last visit when it is the same file unchanged.
fn with_core<T>(path: &str, k: u64, f: impl FnOnce(&rhwp::DocumentCore) -> Option<T>) -> Option<T> {
    LAST.with(|l| {
        let mut l = l.borrow_mut();
        if l.as_ref().is_none_or(|(lk, _)| *lk != k) {
            *l = None; // let the old one go before laying out the next
            let t = std::time::Instant::now();
            let core = layout(path);
            log(format!("layout {}ms ok={} {path}", t.elapsed().as_millis(), core.is_some()));
            *l = Some((k, core?));
        }
        f(&l.as_ref()?.1)
    })
}

/// (pages the preview offers, at most PDF_MAX; pages in the document); None when rhwp cannot read the file.
pub(crate) fn page_count(path: &str) -> Option<(u32, u32)> {
    let k = key(path)?;
    guarded(|| with_core(path, k, |c| Some(c.page_count())).map(|n| (n.min(PDF_MAX), n)).filter(|&(n, _)| n > 0))
}

/// Page i (0-based) as a one-page PDF, made once per version of the file.
pub(crate) fn page_pdf(path: &str, i: u32) -> Option<PathBuf> {
    let k = key(path)?;
    let file = dir().join(format!("{k:016x}-{}.pdf", i + 1));
    if file.exists() {
        return Some(file);
    }
    guarded(|| {
        let t = std::time::Instant::now();
        let pdf = with_core(path, k, |c| page_pdf_bytes(c, i))?;
        let r = t.elapsed().as_millis();
        write(&file, &pdf)?;
        log(format!("page {} render {r}ms write {}ms {}KB", i + 1, t.elapsed().as_millis() - r, pdf.len() / 1024));
        Some(file)
    })
}

// ---------- SVG pictures: checked, then drawn the same way ----------

const SVG_MAX: usize = 2 << 20; // a longer file is shown as its code
const SVG_DEEP: usize = 200; // elements inside one another, references followed
const SVG_GROWN: u64 = 16 << 20; // bytes once every reference stands for a copy of what it names
const SVG_STEPS: usize = 4 << 20; // references looked up, those that lead nowhere too
const SVG_PIXELS: f64 = (128 << 20) as f64; // 4 bytes each: all the bitmaps its filters are drawn in

/// An element of the file. size, deepest, count: with everything inside it.
struct SvgEl {
    level: usize,
    size: u64,
    deepest: usize,
    count: u64,
    refs: std::ops::Range<usize>, // its own and those inside it
}

/// What an element points at: an id by a property ("href", "fill", ...), or with None whatever its class does.
struct SvgRef<'a> {
    to: &'a str,
    by: Option<&'a str>,
    el: usize,
}

struct SvgMap<'a> {
    els: Vec<SvgEl>,
    refs: Vec<SvgRef<'a>>,
    ids: HashMap<&'a str, Vec<usize>>,
    css: HashMap<&'a str, Vec<(&'a str, &'a str)>>,
}

impl SvgMap<'_> {
    /// An element's size and depth with a copy of what it names in place of each reference. None: over the limits,
    /// or the references go round in a circle. `steps`: how many more may be looked up.
    fn grown(&self, i: usize, hops: usize, done: &mut [Option<(u64, usize)>], steps: &mut usize) -> Option<(u64, usize)> {
        if done[i].is_some() {
            return done[i];
        }
        let e = &self.els[i];
        let (mut size, mut depth) = (e.size, e.deepest - e.level);
        for r in &self.refs[e.refs.clone()] {
            let own = r.by.map(|by| [(r.to, by)]);
            let links = own.as_ref().map_or_else(|| self.css.get(r.to).map_or(&[][..], |v| &v[..]), |o| &o[..]);
            *steps = steps.checked_sub(1 + links.len())?;
            let from = &self.els[r.el];
            for (to, by) in links {
                let times = match *by {
                    "href" | "clip-path" | "mask" | "filter" => 1,
                    by if by.starts_with("marker") => from.size / 2, // one at each point of a path
                    _ => from.count,                                 // everything inside takes it over
                };
                for &k in self.ids.get(to).into_iter().flatten() {
                    if hops == SVG_DEEP {
                        return None;
                    }
                    let (s, d) = self.grown(k, hops + 1, done, steps)?;
                    size = size.saturating_add(s.saturating_mul(times));
                    depth = depth.max(from.level - e.level + 2 + d);
                    if size > SVG_GROWN || depth > SVG_DEEP {
                        return None;
                    }
                }
            }
        }
        done[i] = Some((size, depth));
        done[i]
    }
}

/// Every url(#id) in an attribute's value or a style, with the property it is for (`attr` when it names none).
fn url_refs<'a>(s: &'a str, attr: &'a str) -> Vec<(&'a str, &'a str)> {
    let one = |(i, _): (usize, &str)| {
        let rest = s[i + 4..].trim_start();
        let quote = ["\"", "'", "&quot;", "&apos;"].into_iter().find(|q| rest.starts_with(q)).unwrap_or("");
        let id = rest[quote.len()..].trim_start().strip_prefix('#')?;
        let id = id.split(if quote.is_empty() { ")" } else { quote }).next()?.trim_end();
        let by = s[..i].rsplit([';', '{']).next()?.split_once(':').map_or(attr, |(p, _)| p.trim());
        Some((id, by))
    };
    s.match_indices("url(").filter_map(one).collect()
}

/// Only the five references that can't spell a letter or a '#': any other could hide a name from the checks.
fn plain_refs(s: &str) -> bool {
    s.split('&').skip(1).all(|t| ["amp;", "lt;", "gt;", "quot;", "apos;"].iter().any(|e| t.starts_with(e)))
}

/// The url(#id)s a style sheet gives each class. None: some hang on anything but plain classes, or too many.
fn css_refs(css: &str) -> Option<HashMap<&str, Vec<(&str, &str)>>> {
    let (mut out, mut steps) = (HashMap::<&str, Vec<(&str, &str)>>::new(), SVG_STEPS);
    if url_refs(css, "").is_empty() {
        return Some(out);
    }
    // a brace in a quoted text would cut the rules in the wrong place
    if css.split(['"', '\'']).skip(1).step_by(2).any(|q| q.contains(['{', '}'])) {
        return None;
    }
    for rule in css.split('}') {
        let (names, body) = rule.split_once('{').unwrap_or(("", rule));
        let refs = url_refs(body, "");
        if refs.is_empty() {
            continue;
        }
        for name in names.rsplit(';').next()?.split(',') {
            let class = name.trim().strip_prefix('.').filter(|c| c.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_'))?;
            steps = steps.checked_sub(refs.len())?;
            out.entry(class).or_default().extend(&refs);
        }
    }
    Some(out)
}

/// Whether the converter may see this href. It opens any other value, http too, as a file's path (a link's never).
fn href_ok(tag: &str, v: &str) -> bool {
    if let Some(id) = v.strip_prefix('#') {
        return !id.contains(['/', '\\', ':', '&']) && !id.contains(char::is_whitespace);
    }
    if tag == "a" {
        return v.starts_with("http://") || v.starts_with("https://");
    }
    let head = v.split_once(',').and_then(|(h, _)| h.strip_prefix("data:image/")).unwrap_or("");
    !head.contains(['&', '#']) && ["png", "jpeg", "jpg", "gif", "webp"].contains(&head.split(';').next().unwrap_or(""))
}

struct SvgTag<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, &'a str)>, // names without their prefix
    empty: bool,                    // closed at once
    len: usize,
}

/// The start tag at the front of `s`.
fn svg_tag(s: &str) -> Option<SvgTag<'_>> {
    let word = |t: &str| t.find(|c: char| c.is_ascii_whitespace() || "/>=<\"'".contains(c)).unwrap_or(t.len());
    let (name, mut t) = s[1..].split_at(word(&s[1..]));
    let name = name.rsplit(':').next().filter(|n| !n.is_empty())?;
    let mut attrs = Vec::new();
    loop {
        t = t.trim_ascii_start();
        let empty = t.starts_with("/>");
        if empty || t.starts_with('>') {
            return Some(SvgTag { name, attrs, empty, len: s.len() - t.len() + 1 + empty as usize });
        }
        let (key, rest) = t.split_at(word(t));
        let rest = rest.trim_ascii_start().strip_prefix('=')?.trim_ascii_start();
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, rest) = rest[1..].split_once(quote)?;
        if key.is_empty() || value.contains('<') {
            return None;
        }
        attrs.push((key.rsplit(':').next()?, value));
        t = rest;
    }
}

/// The length of the <!DOCTYPE at the front of `s`. None when an entity holds tags or more entities.
fn svg_doctype(s: &str) -> Option<usize> {
    let (mut quote, mut inside) = (None, false);
    for (i, c) in s.char_indices().skip(2) {
        match (quote, c) {
            (_, '&' | '%') | (Some(_), '<') => return None,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '<') if !s[i..].starts_with("<!") || s[i..].starts_with("<!--") => return None,
            (None, '[') => inside = true,
            (None, ']') => inside = false,
            (None, '>') if !inside => return Some(i + 1),
            _ => {}
        }
    }
    None
}

/// Whether the converter may have this text: it would read linked files, and a small text can be written to grow
/// without end or to nest until the stack is gone, which no catch_unwind stops. What isn't understood is refused.
/// What its filters take is measured later (filter_pixels).
/// shortcut: memory an embedded picture takes once decoded isn't counted; count it if a file is found that runs out
pub(crate) fn svg_safe(text: &str) -> bool {
    text.len() <= SVG_MAX && svg_scan(text).is_some()
}

fn svg_scan(text: &str) -> Option<()> {
    let (mut els, mut refs, mut open) = (Vec::<SvgEl>::new(), Vec::new(), Vec::<(usize, bool)>::new());
    let (mut ids, mut css) = (HashMap::<&str, Vec<usize>>::new(), String::new());
    let (mut rest, mut weight, mut entities) = (text, 0u64, 0u64);
    while let Some(lt) = rest.find('<') {
        let s = &rest[lt..];
        let style = open.last().is_some_and(|o| o.1);
        if style {
            css += &rest[..lt];
        }
        let end = s.starts_with("</");
        let mut tag = None;
        let len = if s.starts_with("<!--") {
            s[4..].find("-->")? + 7
        } else if s.starts_with("<![CDATA[") {
            let n = s.find("]]>")?;
            if style {
                css += &s[9..n];
            }
            n + 3
        } else if s.starts_with("<?") {
            s.find("?>")? + 2
        } else if s.starts_with("<!") {
            let n = svg_doctype(s)?;
            entities = if s[..n].contains("<!ENTITY") { n as u64 } else { 0 };
            n
        } else if end {
            s.find('>')? + 1
        } else {
            tag.insert(svg_tag(s)?).len
        };
        let (piece, after) = rest.split_at(lt + len);
        rest = after;
        let before = weight;
        // each '&' may bring a whole entity
        weight += piece.len() as u64 + entities * piece.matches('&').count() as u64;
        let closed = end || tag.as_ref().is_some_and(|t| t.empty);
        if let Some(SvgTag { name, attrs, .. }) = tag {
            let (el, level) = (els.len(), open.len() + 1);
            if level > SVG_DEEP {
                return None;
            }
            els.push(SvgEl { level, size: before, deepest: level, count: 0, refs: refs.len()..0 }); // the rest once closed
            open.push((el, name == "style"));
            for (key, v) in attrs {
                let names = matches!(key, "class" | "style" | "id" | "clip-path" | "mask" | "filter" | "fill" | "stroke") || key.starts_with("marker");
                if (names && !plain_refs(v)) || (key == "href" && !href_ok(name, v)) {
                    return None;
                }
                match key {
                    "id" => ids.entry(v).or_default().push(el),
                    "class" => refs.extend(v.split_ascii_whitespace().map(|to| SvgRef { to, by: None, el })),
                    "href" if name != "a" => refs.extend(v.strip_prefix('#').map(|to| SvgRef { to, by: Some(key), el })),
                    _ if names => refs.extend(url_refs(v, key).into_iter().map(|(to, by)| SvgRef { to, by: Some(by), el })),
                    _ => {}
                }
            }
        }
        if closed {
            let (el, _) = open.pop()?;
            let count = (els.len() - el) as u64;
            let e = &mut els[el];
            (e.size, e.count, e.refs.end) = (weight - e.size, count, refs.len());
            let deepest = e.deepest;
            if let Some(&(up, _)) = open.last() {
                els[up].deepest = els[up].deepest.max(deepest);
            }
        }
    }
    if els.is_empty() || !open.is_empty() || !plain_refs(&css) {
        return None;
    }
    while let Some(i) = css.find("/*") {
        let end = css[i + 2..].find("*/").map_or(css.len(), |n| i + n + 4);
        css.replace_range(i..end, " ");
    }
    let mut done = vec![None; els.len()];
    let map = SvgMap { css: css_refs(&css)?, els, refs, ids };
    map.grown(0, 0, &mut done, &mut { SVG_STEPS }).filter(|g| g.0 <= SVG_GROWN).map(|_| ())
}

/// The pixels of every bitmap the converter would make for a group: one for what a filter is on, at 1.5 times its
/// size, one more for each step of the filter, and the same for each layer inside (`inside`: how it is placed there).
/// Memory that can't be had ends the whole program, which no catch_unwind stops.
/// shortcut: the copies clips and masks inside a filter take aren't counted; count them if a file is found that runs out
fn filter_pixels(g: &usvg::Group, inside: Option<usvg::Transform>) -> f64 {
    let ts = inside.map_or(g.transform(), |t| t.pre_concat(g.transform()));
    let inside = (inside.is_some() || !g.filters().is_empty()).then_some(ts);
    let mut sum = 0.0;
    if inside.is_some() && g.should_isolate() {
        let steps: usize = g.filters().iter().map(|f| f.primitives().len()).sum();
        let area = g.layer_bounding_box().transform(ts).map_or(f64::INFINITY, |r| r.width() as f64 * r.height() as f64);
        sum = area * 1.5 * 1.5 * (1 + steps) as f64;
    }
    for node in g.children() {
        let mut add = |g: &usvg::Group| sum += filter_pixels(g, inside);
        if let usvg::Node::Group(g) = node {
            add(g);
            // subroots stops at a mask's own mask
            let mut mask = g.mask().and_then(|m| m.mask()?.mask());
            while let Some(m) = mask {
                add(m.root());
                mask = m.mask();
            }
        }
        node.subroots(add);
    }
    sum
}

/// An SVG picture as a one-page PDF, made once per version of the file. None: not one the converter may have, or
/// it can't draw it. Nothing else hands an SVG file to the converter.
pub(crate) fn svg_pdf(path: &str) -> Option<PathBuf> {
    use std::io::Read;
    let file = dir().join(format!("{:016x}-svg.pdf", key(path)?));
    if file.exists() {
        return Some(file);
    }
    guarded(|| {
        let t = std::time::Instant::now();
        let mut b = Vec::new();
        std::fs::File::open(path).ok()?.take(SVG_MAX as u64 + 1).read_to_end(&mut b).ok()?;
        let svg = [crate::decode_text(&b)];
        if b.len() > SVG_MAX || !svg_safe(&svg[0]) {
            log(format!("svg shown as code {path}"));
            return None;
        }
        // a thread of its own for the stack: the converter goes several calls deep for every level
        let pdf = std::thread::scope(|s| {
            use rhwp::renderer::pdf::{svg2pdf_invalid_image_error, svg2pdf_to_chunk, svgs_to_pdf_with_to_chunk};
            let draw = |tree: &usvg::Tree, text: bool| {
                if filter_pixels(tree.root(), None) > SVG_PIXELS {
                    return Err(svg2pdf_invalid_image_error());
                }
                svg2pdf_to_chunk(tree, text)
            };
            let make = move || svgs_to_pdf_with_to_chunk(&svg, &options(), draw).ok();
            std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, make).ok()?.join().ok()?
        });
        log(format!("svg {}ms ok={} {path}", t.elapsed().as_millis(), pdf.is_some()));
        write(&file, &pdf?)?;
        Some(file)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::{pdf_open, pdf_page};

    // straight to stdout: the harness only captures print!/println!, and CI runs the tests without --nocapture
    macro_rules! say {
        ($($a:tt)*) => {{ use std::io::Write; _ = writeln!(std::io::stdout(), $($a)*); }};
    }

    // rhwp's own sample documents (with Hancom's PDFs of them in the same folder), fetched at test time
    const SAMPLES: &str = "https://raw.githubusercontent.com/edwardkim/rhwp/v0.9.1/samples/";

    fn fetch(name: &str, to: &Path) -> bool {
        let url = format!("{SAMPLES}{}", name.replace(' ', "%20"));
        std::process::Command::new("curl.exe").args(["-sfL", "-o"]).arg(to).arg(url).status().is_ok_and(|s| s.success())
    }

    // The page as coarse text art in the log: enough to see text lines, tables and blanks.
    fn art(p: &crate::peek::Pix) -> (f64, String) {
        let (cols, rows) = (60, 40);
        let (mut out, mut dark_all) = (String::new(), 0usize);
        for r in 0..rows {
            for c in 0..cols {
                let (x0, x1) = (c * p.w as usize / cols, (c + 1) * p.w as usize / cols);
                let (y0, y1) = (r * p.h as usize / rows, (r + 1) * p.h as usize / rows);
                let mut dark = 0;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let i = (y * p.w as usize + x) * 4;
                        let lum = (p.bgra[i] as u32 + p.bgra[i + 1] as u32 + p.bgra[i + 2] as u32) / 3;
                        dark += (lum < 160) as usize;
                    }
                }
                dark_all += dark;
                let f = dark as f64 / ((x1 - x0) * (y1 - y0)).max(1) as f64;
                out.push(if f > 0.25 { '#' } else if f > 0.08 { '+' } else if f > 0.01 { '.' } else { ' ' });
            }
            out.push('\n');
        }
        (dark_all as f64 * 100.0 / (p.w * p.h) as f64, out)
    }

    #[test]
    fn svg_checked_before_drawing() {
        let svg = |body: &str| format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9">{body}</svg>"##);
        let dtd = |inside: &str, body: &str| format!("<?xml version=\"1.0\"?>\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"svg11.dtd\" [{inside}]>{}", svg(body));
        let deep = |n: usize| svg(&("<g>".repeat(n) + &"</g>".repeat(n)));
        // each step names the one before it ten times
        let step = |i: usize| format!(r##"<g id="s{i}">{}</g>"##, format!(r##"<use href="#s{}"/>"##, i - 1).repeat(10));
        let steps: String = (1..8).map(step).collect();
        let css = |rule: &str| svg(&format!(r##"<style>{rule}</style><mask id="m"><g class="k"/></mask><g class="k"/>"##));
        let round = r##"<mask id="a"><g mask="url(#b)"/></mask><mask id="b"><g style="mask:url(#c)"/></mask><mask id="c"><g mask="url(#a)"/></mask>"##;
        for (text, ok) in [
            (svg(r##"<defs><path id="p" d="M0 0h9"/></defs><use xlink:href="#p"/><!-- <image href="x.png"/> --><text a='>'>&lt;&#8211;</text>"##), true),
            (svg(r##"<a href="https://example.com/?a=1&amp;b=2"><rect/></a><image href="data:image/png;base64,iVBO&#10;Rw0K"/>"##), true),
            (dtd("<!ENTITY ns \"http://www.w3.org/2000/svg\">", r##"<g a="&ns;"/>"##), true),
            (css(".j, .k { fill: url(#none); } /* } */ .k{clip-path:none}"), true),
            (svg(&format!(r##"<path id="p" d="M0 0"/>{}"##, r##"<use href="#p"/>"##.repeat(5000))), true),
            (deep(150), true),
            // files and addresses the converter would open
            (svg(r##"<image href="\\server\share\a.png"/>"##), false),
            (svg(r##"<image xlink:href = 'C:/a.png'/>"##), false),
            (svg("<image href\n=\n\"http://x/../COM1\"/>"), false),
            (svg(r##"<image href="&#67;:/a.png"/>"##), false),
            (svg(r##"<image href="#/../a.png"/>"##), false),
            (svg(r##"<image href="data:image/svg+xml;base64,PHN2Zz4="/>"##), false),
            (svg(r##"<image href="data:image/png/../a.png"/>"##), false),
            // what grows or goes round
            (deep(300), false),
            (svg(&format!(r##"<path id="s0"/>{steps}<use href="#s7"/>"##)), false),
            (svg(round), false),
            (css(".k{mask:url('#m')}"), false),
            (css("g{mask:url(#m)}"), false),
            (css("@media print{.k{mask:url(#m)}}"), false),
            (svg(r##"<mask id="m"><g mask="&#117;rl(#m)"/></mask>"##), false),
            (dtd("<!ENTITY a \"<g/>\">", "&a;"), false),
            (dtd("<!ENTITY a \"1\"><!ENTITY b \"&a;&a;\">", "&b;"), false),
            (dtd(&format!("<!ENTITY a \"{}\">", "1".repeat(9000)), &"&a;".repeat(9000)), false),
            (svg(&" ".repeat(SVG_MAX)), false),
            // looked up again and again, though nothing is there
            (svg(&format!(r##"<style>.k{{{}}}</style><g class="{}"/>"##, "fill:url(#x);".repeat(9000), "k ".repeat(9000))), false),
            (svg(&format!("<style>{}.k{{{}}}</style>", ".k,".repeat(9000), "fill:url(#x);".repeat(9000))), false),
            // not understood
            ("<svg><g></svg>".into(), false),
            ("<svg a=b/>".into(), false),
            ("no tags".into(), false),
        ] {
            assert_eq!(svg_safe(&text), ok, "{}", text.chars().take(300).collect::<String>());
        }
    }

    #[test]
    fn filters_measured_before_drawing() {
        let filter = |at: &str| format!(r##"<filter id="f" {at}><feGaussianBlur stdDeviation="1"/></filter>"##);
        let huge = filter(r##"filterUnits="userSpaceOnUse" x="0" y="0" width="60000" height="60000""##);
        let rect = |at: &str| format!(r##"<rect width="9" height="9" {at}/>"##);
        let on = r##"filter="url(#f)""##;
        let scaled = rect(&format!(r##"{on} transform="scale(9000)""##));
        let masked = rect(&format!(r##"fill="#fff" {on}"##));
        let mask = |id: &str, by: &str, body: &str| format!(r##"<mask id="{id}" {by}>{body}</mask>"##);
        let chain = mask("c", "", &masked) + &mask("b", r##"mask="url(#c)""##, &rect("")) + &mask("a", r##"mask="url(#b)""##, &rect(""));
        let layers = r##"<g opacity=".5">"##.repeat(150) + &rect(r##"transform="scale(90)""##) + &"</g>".repeat(150);
        for (body, ok) in [
            (filter("") + &rect(on), true),
            (format!("{huge}{}", rect("")), true),        // nothing uses it
            (rect(r##"transform="scale(9000)""##), true), // no filter, no bitmap
            (format!("{huge}{}", rect(on)), false),
            (filter("") + &scaled, false),
            (filter("") + &format!(r##"<path d="M0 0h60000v60000z" {on}/>"##), false),
            (r##"<path d="M0 0h60000v60000z" filter="blur(1)"/>"##.into(), false),
            (format!("{huge}{}{}", mask("m", "", &masked), rect(r##"mask="url(#m)""##)), false),
            (format!("{huge}{chain}{}", rect(r##"mask="url(#a)""##)), false),
            (format!(r##"<filter id="f" width="200" height="200">{}</filter>{}"##, "<feFlood/>".repeat(100), rect(on)), false),
            (filter("") + &format!("<g {on}>{layers}</g>"), false),
        ] {
            let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9">{body}</svg>"##);
            assert!(svg_safe(&svg), "{body}");
            let n = filter_pixels(usvg::Tree::from_str(&svg, &usvg::Options::default()).unwrap().root(), None);
            assert_eq!(n <= SVG_PIXELS, ok, "{n} {}", body.chars().take(300).collect::<String>());
        }
    }

    #[test]
    fn broken_font_names_leave_the_lists() {
        let svg = r#"<text font-family="&apos;휴먼명조&apos;,&apos;Batang&apos;,serif">가</text><text font-family="'휴먼명조'">나</text>"#;
        let (out, dropped) = drop_broken_fonts(svg, &mut |n| n == "휴먼명조");
        assert_eq!(out, r#"<text font-family="&apos;Batang&apos;,serif">가</text><text font-family="serif">나</text>"#);
        assert_eq!(dropped, ["휴먼명조"]);
        assert_eq!(drop_broken_fonts(svg, &mut |_| false).0, svg);
    }

    #[test]
    fn font_without_outlines_is_broken() {
        let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let Ok(good) = std::fs::read(Path::new(&sys).join(r"Fonts\malgun.ttf")) else { return };
        // the same font with its glyph outlines wiped
        let mut bad = good.clone();
        let glyf = ttf_parser::RawFace::parse(&good, 0).unwrap().table(ttf_parser::Tag::from_bytes(b"glyf")).unwrap();
        let at = glyf.as_ptr() as usize - good.as_ptr() as usize;
        bad[at..at + glyf.len()].fill(0);
        for (data, want) in [(good, true), (bad, false)] {
            let mut db = fontdb::Database::new();
            db.load_font_data(data);
            let f = db.faces().next().unwrap();
            let name = f.families[0].0.clone();
            assert_eq!(usable(&db, f.id), want);
            assert_eq!(broken_family(&db, &name), !want);
        }
        say!("HWPTEST broken font check ok");
    }

    #[test]
    fn hwp_pages_on_windows() {
        unsafe { _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        say!("HWPTEST fonts: batang={} malgun={}", has_font("batang.ttc"), has_font("malgun.ttf"));
        let d = std::env::temp_dir().join("grids-hwp-test");
        _ = std::fs::create_dir_all(&d);
        let docs = ["21868765_별표2_보건소_분장사무.hwp", "21_언어_기출_편집가능본.hwp", "2025년 기부·답례품 실적 지자체 보고서_양식.hwpx"];
        let mut drawn = 0;
        for (i, name) in docs.iter().enumerate() {
            let ext = name.rsplit('.').next().unwrap();
            let f = d.join(format!("s{i}.{ext}"));
            if !fetch(name, &f) {
                say!("HWPTEST {name}: download failed");
                continue;
            }
            let f = f.to_string_lossy().into_owned();
            let t = std::time::Instant::now();
            let n = page_count(&f).map(|(n, _)| n);
            let pages = pdf_open(&f).ok().and_then(|doc| unsafe { pdf_page(&doc, 0, 600, 850) });
            let t1 = t.elapsed().as_millis();
            let last = n.and_then(|n| page_pdf(&f, n - 1)).is_some();
            say!("HWPTEST {name}: pages={n:?} first_ms={t1} last_page={last} total_ms={}", t.elapsed().as_millis());
            if let Some(p) = pages {
                let (pct, a) = art(&p);
                say!("HWPTEST page 1 {}x{} dark={pct:.2}%\n{a}", p.w, p.h);
                drawn += (pct > 0.5) as usize;
            }
        }
        // a broken file and a cut-off real one: no page, and no panic out of rhwp
        let junk = d.join("junk.hwp");
        std::fs::write(&junk, (0..70000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect::<Vec<_>>()).unwrap();
        say!("HWPTEST junk: {:?}", page_count(&junk.to_string_lossy()));
        let src = d.join("s0.hwp");
        if let Ok(b) = std::fs::read(&src) {
            let cut = d.join("cut.hwp");
            std::fs::write(&cut, &b[..b.len() / 2]).unwrap();
            say!("HWPTEST cut: {:?}", page_count(&cut.to_string_lossy()));
        }
        assert_eq!(drawn, docs.len(), "every sample's first page has ink");
    }
}
