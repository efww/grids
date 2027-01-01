use crate::{ansi, ansi_strict, utf16};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use windows::Win32::Security::Cryptography::{
    BCryptDecrypt, BCryptDestroyKey, BCryptEncrypt, BCryptGenerateSymmetricKey, BCryptHash, BCRYPT_AES_CBC_ALG_HANDLE, BCRYPT_ALG_HANDLE, BCRYPT_FLAGS,
    BCRYPT_KEY_HANDLE, BCRYPT_MD5_ALG_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCRYPT_SHA384_ALG_HANDLE, BCRYPT_SHA512_ALG_HANDLE,
};

// ---------- the words of a PDF, for find in files (grep.rs): read only, no Windows UI here ----------
// Objects are found by going through the file, not by its cross-reference table: a slightly damaged one reads too. Only
// what holds text is unpacked: object streams, pages, their forms, the fonts' ToUnicode maps. A code that neither a map
// nor a standard encoding's name explains is left out, never guessed. A stack overflow or running out of memory would
// close the window (catch_unwind stops neither), so depth, counts and sizes all have a limit.

const STREAM_MAX: usize = 32 << 20; // one stream, or one page's together, unpacked; the words of one file
const PACKS_MAX: usize = 128 << 20; // the object streams together, unpacked
const WORK_MAX: usize = 1 << 30; // bytes gone through in all: ends a file that points at the same things over and over
const COUNT_MAX: usize = 1 << 20; // objects; values in one object, or before one operator
const DEEP: usize = 32; // values in values, page folders in page folders

/// The words of the PDF `b`, a line for each page, so a line's number is the page's. "" or blank lines: nothing in it can
/// be read as text (a scan, a password, no PDF at all). `lost` is set when not all of it was read: a limit, or `live`
/// said to stop.
pub(crate) fn pdf_words(b: &[u8], lost: &mut bool, live: &dyn Fn() -> bool) -> String {
    let mut pdf = Pdf { file: b, packs: Vec::new(), objs: BTreeMap::new(), root: None, lock: None, id: Vec::new(), key: None, left: Cell::new(WORK_MAX), lost: Cell::new(false), live, fonts: RefCell::default() };
    let mut out = String::new();
    pdf.scan();
    let open = pdf.lock.is_none() || pdf.unlock();
    // no trailer: the file was cut off, or its trailer is damaged
    let root = pdf.root.or_else(|| pdf.objs.keys().copied().find(|&n| pdf.at(&pdf.get(n), "Type").is("Catalog"))).filter(|_| open);
    if let Some(V::Ref(n)) = root.and_then(|n| pdf.get(n).key("Pages").cloned()) { pdf.pages(n, &V::Null, 0, &mut BTreeSet::new(), &mut out); }
    *lost |= pdf.lost.get();
    out
}

#[derive(Clone)]
enum V<'a> { Null, Num(f64), Name(&'a [u8]), Str(Vec<u8>), Arr(Vec<V<'a>>), Dict(Vec<(&'a [u8], V<'a>)>), Ref(u32), Op(&'a [u8]) }

impl<'a> V<'a> {
    fn key(&self, k: &str) -> Option<&V<'a>> { if let V::Dict(d) = self { d.iter().find(|(n, _)| *n == k.as_bytes()).map(|(_, v)| v) } else { None } }
    fn num(&self) -> usize { if let V::Num(n) = self { *n as usize } else { 0 } }
    fn is(&self, name: &str) -> bool { matches!(self, V::Name(n) if *n == name.as_bytes()) }
    fn or(self, other: &V<'a>) -> V<'a> { if let V::Null = self { other.clone() } else { self } }
}

fn blank(c: &u8) -> bool { matches!(c, 0 | 9 | 10 | 12 | 13 | 32) }

struct Lex<'a> { b: &'a [u8], i: usize, n: usize }

impl<'a> Lex<'a> {
    fn new(b: &'a [u8], i: usize) -> Lex<'a> { Lex { b, i: i.min(b.len()), n: 0 } }

    // The next value, or operator, which takes the values before it. None: the end, or nothing that can be read on from.
    fn next(&mut self) -> Option<V<'a>> { self.value(0).inspect(|v| if let V::Op(_) = v { self.n = 0; }) }

    // What is left once blanks and comments are passed over.
    fn rest(&mut self) -> &'a [u8] {
        let mut note = false;
        while let Some(c) = self.b.get(self.i).filter(|c| note || blank(c) || **c == b'%') {
            note = (note || *c == b'%') && !matches!(c, b'\r' | b'\n');
            self.i += 1;
        }
        &self.b[self.i..]
    }

    fn word(&mut self) -> &'a [u8] {
        let rest = &self.b[self.i..];
        let n = rest.iter().position(|c| blank(c) || b"()<>[]{}/%".contains(c)).unwrap_or(rest.len());
        self.i += n;
        &rest[..n]
    }

    fn value(&mut self, depth: usize) -> Option<V<'a>> {
        let rest = self.rest();
        self.n += 1;
        if self.n > COUNT_MAX || depth > DEEP { return None; }
        let c = *rest.first()?;
        let mark = &rest[..if rest.starts_with(b"<<") || rest.starts_with(b">>") { 2 } else { 1 }];
        if b"()<>[]{}/".contains(&c) { self.i += mark.len(); }
        Some(match c {
            b'/' => V::Name(self.word()),
            b'(' => V::Str(self.string()),
            b'[' => V::Arr(self.items(depth, b"]")?),
            b'<' if mark.len() == 2 => {
                let (mut kv, mut d) = (self.items(depth, b">>")?.into_iter(), Vec::new());
                while let (Some(V::Name(k)), Some(v)) = (kv.next(), kv.next()) { d.push((k, v)); }
                V::Dict(d)
            }
            b'<' => {
                let n = rest.iter().position(|&c| c == b'>').unwrap_or(rest.len());
                self.i = (self.i + n).min(self.b.len());
                let digits: Vec<u32> = rest[1..n].iter().filter_map(|&c| (c as char).to_digit(16)).collect();
                V::Str(digits.chunks(2).map(|d| (d[0] << 4 | d.get(1).unwrap_or(&0)) as u8).collect())
            }
            b'>' | b']' | b'{' | b'}' | b')' => V::Op(mark),
            b'+' | b'-' | b'.' | b'0'..=b'9' => V::Num(std::str::from_utf8(self.word()).ok().and_then(|w| w.parse().ok()).unwrap_or(0.0)),
            _ => match self.word() { b"null" => V::Null, w => V::Op(w) },
        })
    }

    // What an array or a dictionary holds, up to its end; "12 0 R" becomes one value.
    fn items(&mut self, depth: usize, end: &[u8]) -> Option<Vec<V<'a>>> {
        let mut out = Vec::new();
        loop { match self.value(depth + 1)? {
            V::Op(o) if o == end => return Some(out),
            V::Op(b"endobj") => return None, // never closed
            V::Op(b"R") => if let (Some(_), Some(V::Num(n))) = (out.pop(), out.pop()) { out.push(V::Ref(n as u32)); },
            v => out.push(v),
        } }
    }

    fn string(&mut self) -> Vec<u8> {
        let (mut out, mut open) = (Vec::new(), 1);
        while let Some(&c) = self.b.get(self.i) {
            self.i += 1;
            if c == b'\\' {
                let rest = &self.b[self.i..];
                let octal = rest.iter().take(3).take_while(|c| matches!(c, b'0'..=b'7')).count();
                self.i += if rest.starts_with(b"\r\n") { 2 } else { octal.max(1) };
                match rest.first() {
                    None | Some(b'\r' | b'\n') => {} // the line goes on in the next one
                    _ if octal > 0 => out.push(rest[..octal].iter().fold(0, |n, c| n * 8 + (c - b'0') as u32) as u8),
                    Some(e) => out.push(match e { b'n' => b'\n', b'r' => b'\r', b't' => b'\t', b'b' => 8, b'f' => 12, e => *e }),
                }
                continue;
            }
            open += (c == b'(') as i32 - (c == b')') as i32;
            if open == 0 { break; }
            out.push(c);
        }
        self.i = self.i.min(self.b.len());
        out
    }
}

// objs: where each object's value starts, in the file (0) or an unpacked object stream (its number in `packs` + 1), and
// its generation. lock, id: /Encrypt and the first /ID of the trailers; key: what opens the streams once `unlock` found it.
// left: how much more may be gone through (WORK_MAX).
struct Pdf<'f> { file: &'f [u8], packs: Vec<Vec<u8>>, objs: BTreeMap<u32, (usize, usize, u32)>, root: Option<u32>, lock: Option<V<'f>>, id: Vec<u8>, key: Option<(Cipher, Vec<u8>)>, left: Cell<usize>, lost: Cell<bool>, live: &'f dyn Fn() -> bool, fonts: RefCell<BTreeMap<u32, Rc<Font>>> }

// What a PDF's streams are encrypted with. Aes128 and Rc4 take a key made for each object, Aes256 the file's own.
#[derive(Clone, Copy, PartialEq)]
enum Cipher { Identity, Rc4, Aes128, Aes256 }

// The number and the generation of the object whose "obj" comes right after `b`: "12 0 ".
fn obj_no(b: &[u8]) -> Option<(u32, u32)> {
    let cut = |b: &[u8], of: fn(&u8) -> bool| b.iter().rposition(|c| !of(c)).map_or(0, |k| k + 1);
    let b = &b[..cut(b, blank)];
    let gen = cut(b, u8::is_ascii_digit);
    let end = cut(&b[..gen], blank);
    if gen == b.len() || end == gen { return None; }
    let num = |b: &[u8]| std::str::from_utf8(b).ok()?.parse().ok();
    Some((num(&b[cut(&b[..end], u8::is_ascii_digit)..end])?, num(&b[gen..]).unwrap_or(0)))
}

// Where the stream whose dictionary `d` ends at `at` is; None: it has none. /Length counts only where the stream does end.
fn body(b: &[u8], at: usize, d: &V) -> Option<(usize, usize)> {
    let rest = Lex::new(b, at).rest().strip_prefix(b"stream")?;
    let rest = rest.strip_prefix(b"\r").unwrap_or(rest);
    let from = b.len() - rest.strip_prefix(b"\n").unwrap_or(rest).len();
    let said = from.saturating_add(d.key("Length").map_or(0, V::num));
    // looked for just there: a long run of blanks isn't gone through for every stream
    if said <= b.len() && Lex::new(&b[..b.len().min(said + 16)], said).rest().starts_with(b"endstream") { return Some((from, said)); }
    Some((from, b[from..].windows(9).position(|w| w == b"endstream").map_or(b.len(), |k| from + k)))
}

impl<'f> Pdf<'f> {
    // Whether to go on: `n` more bytes of work, and nobody said stop.
    fn work(&self, n: usize) -> bool {
        self.left.set(self.left.get().saturating_sub(n));
        let go = self.left.get() > 0 && (self.live)();
        self.lost.set(self.lost.get() || !go);
        go
    }

    // Finds the objects, those in object streams too, in the file's order: a later one of the same number wins.
    fn scan(&mut self) {
        let (b, mut i) = (self.file, 0);
        while let Some(k) = b[i..].iter().position(|c| matches!(c, b'o' | b't')) {
            i += k + 1;
            if b[i - 1..].starts_with(b"trailer") {
                let mut l = Lex::new(b, i + 6);
                if let Some(d) = l.next() { self.tail(&d); }
                if !self.work(l.i - i) { return; }
            }
            let Some((n, gen)) = b[i - 1..].starts_with(b"obj").then(|| obj_no(&b[..i - 1])).flatten() else { continue };
            let mut l = Lex::new(b, i + 2);
            let v = l.next();
            if !self.work(l.i - i) { return; }
            self.add(n, (0, i + 2, gen));
            let Some(v) = v else { continue };
            i = l.i;
            let Some((from, end)) = body(b, i, &v) else { continue };
            i = end; // a stream may hold anything, "1 0 obj" too
            let is = |t: &str| v.key("Type").is_some_and(|k| k.is(t));
            if is("XRef") { self.tail(&v); }
            if is("ObjStm") { self.pack(&v, n, gen, &b[from..end]); }
        }
    }

    fn add(&mut self, n: u32, at: (usize, usize, u32)) {
        if self.objs.len() < COUNT_MAX { self.objs.insert(n, at); } else { self.lost.set(true); }
    }

    fn tail(&mut self, d: &V<'f>) {
        if let Some(v) = d.key("Encrypt").filter(|v| !matches!(v, V::Null)) { self.lock = Some(v.clone()); }
        if let Some(V::Arr(a)) = d.key("ID") { if let Some(V::Str(s)) = a.first() { self.id = s.clone(); } }
        if let Some(V::Ref(n)) = d.key("Root") { self.root = Some(*n); }
    }

    // Whether the PDF opens without a password: then everything is found anew, its object streams can be read now.
    fn unlock(&mut self) -> bool {
        self.key = self.lock.clone().and_then(|d| self.blank_key(&self.res(d)));
        if self.key.is_none() { return false; }
        (self.objs, self.packs, self.root) = Default::default();
        self.fonts.take();
        self.scan();
        true
    }

    // The key an empty password gives, checked against /U; no other one is ever tried. None: it needs a password or a
    // certificate, or is encrypted in a way not known here.
    fn blank_key<'a>(&'a self, d: &V<'a>) -> Option<(Cipher, Vec<u8>)> {
        let num = |k: &str| if let V::Num(n) = self.at(d, k) { n as i64 } else { 0 }; // /P is below zero
        let text = |k: &str| if let V::Str(s) = self.at(d, k) { s } else { Vec::new() };
        if !self.at(d, "Filter").is("Standard") { return None; }
        let (v, r, u) = (num("V"), num("R"), text("U"));
        let cipher = if v < 4 { Cipher::Rc4 } else {
            let name = self.at(d, "StmF");
            let how = match name { V::Name(n) if n != b"Identity" => self.at(&self.at(&self.at(d, "CF"), std::str::from_utf8(n).ok()?), "CFM"), _ => V::Name(b"None") };
            match how { V::Name(b"None") => Cipher::Identity, V::Name(b"V2") if v == 4 => Cipher::Rc4, V::Name(b"AESV2") if v == 4 => Cipher::Aes128, V::Name(b"AESV3") if v == 5 => Cipher::Aes256, _ => return None }
        };
        // the key's length; with V 4 always 16: its /Length is often left out or wrong
        let len = match (v, r) { (1, 2 | 3) | (2, 2) => 5, (2, 3) => (num("Length") / 8).clamp(5, 16) as usize, (4, 4) => 16, (5, 5 | 6) => 32, _ => return None };
        if v == 5 {
            let hash = |salt: &[u8]| if r == 5 { hash(BCRYPT_SHA256_ALG_HANDLE, 32, salt) } else { hash_r6(salt) };
            if hash(u.get(32..40)?)? != u[..32] { return None; }
            return Some((cipher, aes(&hash(u.get(40..48)?)?, &[0; 16], text("UE").get(..32)?, false)?));
        }
        let md5 = |b: &[u8]| hash(BCRYPT_MD5_ALG_HANDLE, 16, b);
        let open = matches!(self.at(d, "EncryptMetadata"), V::Op(b"false")) && r == 4;
        let mut key = md5(&[&PAD[..], text("O").get(..32)?, &(num("P") as u32).to_le_bytes(), &self.id, if open { &[0xFF; 4] } else { &[] }].concat())?;
        if r > 2 { for _ in 0..50 { key = md5(&key[..len])?; } }
        key.truncate(len);
        let (mut want, mut n) = (PAD.to_vec(), 32);
        if r > 2 { (want, n) = (md5(&[&PAD[..], &self.id].concat())?, 16); }
        for x in 0..if r > 2 { 20 } else { 1 } { want = rc4(&key.iter().map(|k| k ^ x).collect::<Vec<_>>(), &want); }
        (u.get(..n)? == want).then_some((cipher, key))
    }

    // A stream of object `n` as it was before the file was encrypted.
    fn decrypt(&self, raw: &[u8], n: u32, gen: u32) -> Option<Vec<u8>> {
        let (cipher, key) = self.key.as_ref()?;
        if *cipher == Cipher::Identity { return Some(raw.to_vec()); }
        if !self.work(raw.len()) { return None; }
        let own = if *cipher == Cipher::Aes256 { key.clone() } else {
            let salt: &[u8] = if *cipher == Cipher::Aes128 { b"sAlT" } else { b"" };
            let mut own = hash(BCRYPT_MD5_ALG_HANDLE, 16, &[key, &n.to_le_bytes()[..3], &gen.to_le_bytes()[..2], salt].concat())?;
            own.truncate(key.len() + 5);
            own
        };
        if *cipher == Cipher::Rc4 { return Some(rc4(&own, raw)); }
        // the line break before "endstream", taken along where /Length is an object of its own (body)
        let (raw, over) = raw.split_at(raw.len() / 16 * 16);
        if over.iter().any(|c| !matches!(c, b'\r' | b'\n')) { return None; }
        let Some((iv, b)) = raw.split_first_chunk::<16>().filter(|(_, b)| !b.is_empty()) else { return Some(Vec::new()) };
        let mut out = aes(&own, iv, b, false)?;
        // its padding; a wrong one doesn't cost the stream
        if let Some(&pad @ 1..=16) = out.last() { out.truncate(out.len() - pad as usize); }
        Some(out)
    }

    // An object stream: the numbers and places of its objects, then the objects.
    fn pack(&mut self, d: &V, n: u32, gen: u32, raw: &[u8]) {
        let Some(b) = self.unpack(d, n, gen, raw) else { return };
        if self.packs.iter().map(Vec::len).sum::<usize>() + b.len() > PACKS_MAX { return self.lost.set(true); }
        let (mut l, first) = (Lex::new(&b, 0), d.key("First").map_or(0, V::num));
        for _ in 0..d.key("N").map_or(0, V::num) {
            let (Some(V::Num(n)), Some(at)) = (l.next(), l.next()) else { break };
            self.add(n as u32, (self.packs.len() + 1, first.saturating_add(at.num()), 0));
        }
        self.packs.push(b);
    }

    // shortcut: only FlateDecode without a predictor, ASCII85 and LZW if old Ghostscript or reportlab files turn out common
    fn unpack(&self, d: &V, n: u32, gen: u32, raw: &[u8]) -> Option<Vec<u8>> {
        let plain;
        let raw = if self.key.is_some() { plain = self.decrypt(raw, n, gen)?; &plain } else { raw };
        let one = |k: &str| match self.at(d, k) { V::Arr(a) if a.len() < 2 => a.into_iter().next().map_or(V::Null, |v| self.res(v)), v => v };
        let filter = one("Filter");
        if self.at(&one("DecodeParms"), "Predictor").num() > 1 { return None; }
        let out = match filter {
            V::Null if raw.len() <= STREAM_MAX => raw.to_vec(),
            _ if filter.is("FlateDecode") => miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(raw, STREAM_MAX).map_err(|e| self.work(e.output.len())).ok()?,
            _ => return None,
        };
        self.work(out.len().max(1024)).then_some(out)
    }

    fn get(&self, n: u32) -> V<'_> {
        let Some(&(k, at, _)) = self.objs.get(&n) else { return V::Null };
        let mut l = Lex::new(if k == 0 { self.file } else { &self.packs[k - 1] }, at);
        let v = l.next();
        v.filter(|_| self.work(l.i.saturating_sub(at).max(64))).unwrap_or(V::Null)
    }

    fn res<'a>(&'a self, mut v: V<'a>) -> V<'a> {
        for _ in 0..8 { if let V::Ref(n) = v { v = self.get(n); } }
        if let V::Ref(_) = v { V::Null } else { v }
    }

    fn at<'a>(&'a self, d: &V<'a>, k: &str) -> V<'a> { d.key(k).map_or(V::Null, |v| self.res(v.clone())) }

    fn stream(&self, n: u32) -> Option<Vec<u8>> {
        let &(0, at, gen) = self.objs.get(&n)? else { return None };
        let mut l = Lex::new(self.file, at);
        let d = l.next()?;
        let (from, end) = body(self.file, l.i, &d)?;
        self.work(end - from).then(|| self.unpack(&d, n, gen, &self.file[from..end]))?
    }

    // Page `n`, or the pages of the folder `n`; `res`: the resources of the folders over it.
    fn pages<'a>(&'a self, n: u32, res: &V<'a>, depth: usize, seen: &mut BTreeSet<u32>, out: &mut String) {
        if depth > DEEP || !seen.insert(n) || !self.work(0) { return; }
        let d = self.get(n);
        let res = self.at(&d, "Resources").or(res);
        if let V::Arr(kids) = self.at(&d, "Kids") {
            return kids.into_iter().for_each(|k| if let V::Ref(k) = k { self.pages(k, &res, depth + 1, seen, out) });
        }
        let parts = match self.at(&d, "Contents") { V::Arr(a) => a, _ => d.key("Contents").cloned().into_iter().collect() };
        let mut code = Vec::new();
        for s in parts.iter().filter_map(|p| if let V::Ref(p) = p { self.stream(*p) } else { None }) {
            if code.len() + s.len() > STREAM_MAX { self.lost.set(true); break; }
            code.extend([s, vec![b'\n']].concat());
        }
        self.run(&code, &res, &mut Vec::new(), out);
        out.push('\n');
    }

    // The text a page's or a form's operators show; `forms`: the forms this one is in, itself last.
    fn run<'a>(&'a self, code: &[u8], res: &V<'a>, forms: &mut Vec<u32>, out: &mut String) {
        let (fonts, xobjs) = (self.at(res, "Font"), self.at(res, "XObject"));
        let of = |d: &V<'a>, v: Option<&V>| if let Some(V::Name(n)) = v { d.key(std::str::from_utf8(n).ok()?).cloned() } else { None };
        let (mut font, mut saved, mut args, mut l) = (None, Vec::new(), Vec::new(), Lex::new(code, 0));
        while let Some(v) = l.next() {
            let V::Op(op) = v else { args.push(v); continue };
            if !self.work(16) { return; }
            // moved: another line, column or word; which one isn't known without the letters' widths
            if matches!(op, b"BT" | b"Td" | b"TD" | b"T*" | b"Tm" | b"'" | b"\"" | b"Do") { gap(out); }
            match (op, args.last()) {
                (b"Tj" | b"'" | b"\"", Some(V::Str(s))) => self.show(&font, s, out),
                (b"TJ", Some(V::Arr(a))) => for v in a { match v {
                    V::Str(s) => self.show(&font, s, out),
                    V::Num(n) if *n < -180.0 => gap(out), // thousandths of the font's size: a space is 220 or more
                    _ => {}
                } },
                (b"Tf", _) => font = of(&fonts, args.first()).map(|f| self.font(f)),
                (b"q", _) if saved.len() < 256 => saved.push(font.clone()),
                (b"Q", _) => font = saved.pop().unwrap_or(font),
                (b"Do", v) => if let Some(V::Ref(n)) = of(&xobjs, v).filter(|_| forms.len() < 8) {
                    let d = self.get(n);
                    let form = !forms.contains(&n) && self.at(&d, "Subtype").is("Form"); // a picture is never unpacked
                    forms.push(n);
                    if let Some(code) = form.then(|| self.stream(n)).flatten() { self.run(&code, &self.at(&d, "Resources").or(res), forms, out); }
                    forms.pop();
                },
                // a small picture's bytes, in the page itself
                (b"ID", _) => l.i = code[l.i..].windows(4).position(|w| blank(&w[0]) && w[1..3] == *b"EI" && blank(&w[3])).map_or(code.len(), |k| l.i + k + 3),
                _ => {}
            }
            args.clear();
        }
        gap(out);
    }

    // No line break may get into `out` from a page itself: a line is a page.
    fn show(&self, font: &Option<Rc<Font>>, s: &[u8], out: &mut String) {
        let Some(font) = font else { return };
        // a font has a map or a code page, never both; a code page's letters may take one byte or two, so all of `s` at once
        let mapped = s.chunks(if font.wide { 2 } else { 1 }).filter_map(|c| font.map.get(&c.iter().fold(0, |n, &b| n << 8 | b as u16)));
        let whole = match font.cp { 0 => String::new(), UTF16_BE => utf16(s, true), cp => ansi_strict(s, cp).unwrap_or_default() };
        for ch in mapped.flat_map(|t| t.chars()).chain(whole.chars()) { match ch {
            _ if out.len() > STREAM_MAX => return self.lost.set(true),
            '\u{FB00}'..='\u{FB04}' => out.push_str(LIGATURES[ch as usize - 0xFB00]),
            _ if ch.is_whitespace() => gap(out),
            _ if ch.is_control() || ch == '\u{FFFD}' => {}
            _ => out.push(ch),
        } }
    }

    fn font(&self, v: V) -> Rc<Font> {
        let V::Ref(n) = v else { return Rc::new(self.load_font(&v)) };
        self.fonts.borrow_mut().entry(n).or_insert_with(|| Rc::new(self.load_font(&self.get(n)))).clone()
    }

    fn load_font(&self, d: &V) -> Font {
        let kind = |k: &str| d.key("Subtype").is_some_and(|t| t.is(k));
        let wide = kind("Type0");
        let mut map = if let Some(V::Ref(n)) = d.key("ToUnicode") { self.stream(*n).map(|b| self.to_unicode(&b)).unwrap_or_default() } else { BTreeMap::new() };
        let face = if let V::Name(n) = self.at(d, "BaseFont") { String::from_utf8_lossy(n).into_owned() } else { String::new() };
        let enc = self.at(d, "Encoding");
        let none = matches!(enc, V::Null);
        // signs under letters' codes, or codes numbered as the letters came
        let odd = ["Symbol", "Dingbats", "Wingdings"].iter().any(|s| face.contains(s)) || none && kind("TrueType") && face.contains('+');
        let cp = match enc { V::Name(n) if wide && map.is_empty() => code_page(n), _ => 0 };
        if !map.is_empty() || wide || odd { return Font { wide, map, cp }; }
        let cp = if enc.is("MacRomanEncoding") || self.at(&enc, "BaseEncoding").is("MacRomanEncoding") { 10000 } else { 1252 };
        map.extend((32..=255u8).map(|c| (c as u16, ansi(&[c], cp))));
        if none { map.extend((11..).zip(LIGATURES.map(String::from))); } // TeX's own fonts
        let mut code = 0u16;
        for v in if let V::Arr(names) = self.at(&enc, "Differences") { names } else { Vec::new() } {
            let V::Name(n) = v else { code = v.num() as u16; continue };
            match glyph(n) { Some(t) => map.insert(code, t), None => map.remove(&code) };
            code = code.wrapping_add(1);
        }
        Font { wide, map, cp: 0 }
    }

    // A ToUnicode map: <code> <text> (bfchar), <first> <last> <text> or <first> <last> [<text> …] (bfrange).
    fn to_unicode(&self, b: &[u8]) -> BTreeMap<u16, String> {
        let code = |v: &V| if let V::Str(s) = v { s.iter().try_fold(0u16, |n, &c| n.checked_mul(256)?.checked_add(c as u16)) } else { None };
        let (mut map, mut args, mut l) = (BTreeMap::new(), Vec::new(), Lex::new(b, 0));
        while let Some(v) = l.next() {
            let V::Op(op) = v else { args.push(v); continue };
            let size = match op { b"endbfchar" => 2, b"endbfrange" => 3, _ => usize::MAX };
            for p in args.chunks_exact(size) {
                let (Some(a), Some(z)) = (code(&p[0]), code(&p[size - 2])) else { continue };
                for (k, c) in (a..=z).enumerate() {
                    let (t, up) = match &p[size - 1] { V::Arr(all) => (all.get(k), 0), t => (Some(t), k as u16) };
                    let Some(V::Str(t)) = t else { break };
                    if !self.work(256 + 8 * t.len()) { return map; } // counts for its memory
                    let mut t = t.clone();
                    if let Some(last) = t.last_chunk_mut::<2>() { *last = u16::from_be_bytes(*last).wrapping_add(up).to_be_bytes(); }
                    map.insert(c, utf16(&t, true));
                }
            }
            args.clear();
        }
        map
    }
}

// What an empty password is filled up with (PDF's standard security handler).
const PAD: [u8; 32] = *b"\x28\xBF\x4E\x5E\x4E\x75\x8A\x41\x64\x00\x4E\x56\xFF\xFA\x01\x08\x2E\x2E\x00\xB6\xD0\x68\x3E\x80\x2F\x0C\xA9\xFE\x64\x53\x69\x7A";

fn hash(alg: BCRYPT_ALG_HANDLE, len: usize, b: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0; len];
    unsafe { BCryptHash(alg, None, b, &mut out) }.is_ok().then_some(out)
}

// Revision 6's hash of an empty password and `salt` (ISO 32000-2, algorithm 2.B), 32 bytes. Ends: a byte is 255 at most.
fn hash_r6(salt: &[u8]) -> Option<Vec<u8>> {
    let mut k = hash(BCRYPT_SHA256_ALG_HANDLE, 32, salt)?;
    for round in 1.. {
        let e = aes(&k[..16], &k[16..32], &k.repeat(64), true)?;
        // the first 16 bytes as one number, modulo 3: 256 leaves 1, so their sum does
        k = match e[..16].iter().map(|&c| c as u32).sum::<u32>() % 3 { 0 => hash(BCRYPT_SHA256_ALG_HANDLE, 32, &e), 1 => hash(BCRYPT_SHA384_ALG_HANDLE, 48, &e), _ => hash(BCRYPT_SHA512_ALG_HANDLE, 64, &e) }?;
        if round >= 64 && *e.last()? as i32 <= round - 32 { break; }
    }
    k.truncate(32);
    Some(k)
}

// AES-CBC of whole blocks, no padding added or taken away.
pub(crate) fn aes(key: &[u8], iv: &[u8], b: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    let (mut k, mut iv, mut out, mut n) = (BCRYPT_KEY_HANDLE::default(), iv.to_vec(), vec![0; b.len()], 0); // BCrypt writes to the iv
    unsafe {
        if !BCryptGenerateSymmetricKey(BCRYPT_AES_CBC_ALG_HANDLE, &mut k, None, key, 0).is_ok() { return None; }
        let run = if encrypt { BCryptEncrypt } else { BCryptDecrypt };
        let done = run(k, Some(b), None, Some(&mut iv), Some(&mut out), &mut n, BCRYPT_FLAGS(0));
        _ = BCryptDestroyKey(k);
        done.is_ok().then_some(out)
    }
}

fn rc4(key: &[u8], b: &[u8]) -> Vec<u8> {
    let (mut s, mut i, mut j): ([u8; 256], u8, u8) = (std::array::from_fn(|k| k as u8), 0, 0);
    for k in 0..256 {
        j = j.wrapping_add(s[k]).wrapping_add(key[k % key.len()]);
        s.swap(k, j as usize);
    }
    j = 0;
    b.iter().map(|c| {
        i = i.wrapping_add(1);
        j = j.wrapping_add(s[i as usize]);
        s.swap(i as usize, j as usize);
        c ^ s[s[i as usize].wrapping_add(s[j as usize]) as usize]
    }).collect()
}

// One space between words, none at a page's start.
fn gap(out: &mut String) {
    if !out.is_empty() && !out.ends_with([' ', '\n']) { out.push(' '); }
}

// What each code of a font reads as; one that isn't in it is left out. wide: codes of two bytes. cp: the code page its
// text is in instead, 0 for none.
struct Font { wide: bool, map: BTreeMap<u16, String>, cp: u32 }
const UTF16_BE: u32 = 1201; // Windows' number for it, though MultiByteToWideChar doesn't take it
const LIGATURES: [&str; 5] = ["ff", "fi", "fl", "ffi", "ffl"]; // U+FB00 on, and 11 on in TeX's fonts
// the names of ' ' to '@'
const GLYPHS: &str = "space exclam quotedbl numbersign dollar percent ampersand quotesingle parenleft parenright asterisk plus comma hyphen period slash zero one two three four five six seven eight nine colon semicolon less equal greater question at";

// The code page of one of PDF's standard encodings for Korean, Japanese and Chinese, 0 for any other. Whole names only:
// KSC-H or GB-H (7-bit codes) would read as wrong letters, and the Mac ones (KSCpc-EUC, 90pv-RKSJ, B5pc) differ in places.
fn code_page(name: &[u8]) -> u32 {
    let name = std::str::from_utf8(name).unwrap_or("");
    let Some(name) = name.strip_suffix("-H").or(name.strip_suffix("-V")) else { return 0 }; // across or down
    match name.strip_suffix("-HW").unwrap_or(name) { // half-width Latin letters
        "KSCms-UHC" | "KSC-EUC" => 949,
        "90ms-RKSJ" | "90msp-RKSJ" => 932,
        "GBK-EUC" | "GBKp-EUC" | "GB-EUC" => 936,
        "ETen-B5" | "ETenms-B5" => 950,
        "UniKS-UCS2" | "UniKS-UTF16" | "UniJIS-UCS2" | "UniJIS-UTF16" | "UniJIS2004-UTF16" | "UniGB-UCS2" | "UniGB-UTF16"
            | "UniCNS-UCS2" | "UniCNS-UTF16" => UTF16_BE,
        _ => 0,
    }
}

// shortcut: the names of accented letters aren't known, add them if old Western PDFs without a ToUnicode map matter
fn glyph(name: &[u8]) -> Option<String> {
    let name = std::str::from_utf8(name).ok()?;
    if name.len() == 1 || LIGATURES.contains(&name) { return Some(name.into()); }
    if let Some(k) = GLYPHS.split(' ').position(|g| g == name) { return Some(((32 + k as u8) as char).into()); }
    char::from_u32(u32::from_str_radix(name.strip_prefix("uni").filter(|h| h.len() == 4)?, 16).ok()?).map(String::from)
}

/// A PDF of these objects, numbered from 1 (the catalog first).
#[cfg(test)]
pub(crate) fn pdf_bytes(objs: &[&[u8]]) -> Vec<u8> {
    let all: Vec<u8> = objs.iter().enumerate().flat_map(|(k, o)| [format!("{} 0 obj\n", k + 1).as_bytes(), o, b"\nendobj\n"].concat()).collect();
    [b"%PDF-1.7\n", &all[..], b"trailer\n<</Root 1 0 R>>\n%%EOF"].concat()
}

/// A stream object, packed or not; `dict`: more for its dictionary.
#[cfg(test)]
pub(crate) fn pdf_stream(dict: &str, data: &[u8], flate: bool) -> Vec<u8> {
    let (data, filter) = if flate { (miniz_oxide::deflate::compress_to_vec_zlib(data, 6), "/Filter /FlateDecode") } else { (data.to_vec(), "") };
    [format!("<<{dict} {filter} /Length {}>>\nstream\r\n", data.len()).as_bytes(), &data, b"\nendstream"].concat()
}

/// Encryption dictionaries an empty password opens, with a page's code and an object stream (its font) encrypted for them, in
/// hex: RC4 twice, AES-128, AES-256. /O, /U, /UE and /ID are sample values after pdf.js' crypto tests. A second implementation,
/// not built on this code, found that they fit (/U, and /Perms for AES-256) and encrypted the streams.
#[cfg(test)]
pub(crate) const LOCKED: [(&str, &str, &str); 4] = [
    ("/V 2 /R 3 /Length 128 /O <734614762E793527DB970A3522B3E1D4ADBD9B3CB4A5897515B259F168D9E9F4> /U <930489A9BF8A45A688A2DBC2A0A8676E00000000000000000000000000000000> /P -1084",
        "42271614F1FC78346B0873EA533FACCEBD0D35EF212BAE652CFB", "D3FA2C95A811252D1B90BB7A61015F46B716426631EA"),
    ("/V 4 /R 4 /StmF /S /CF <</S <</CFM /V2>>>> /O <734614762E793527DB970A3522B3E1D4ADBD9B3CB4A5897515B259F168D9E9F4> /U <930489A9BF8A45A688A2DBC2A0A8676E00000000000000000000000000000000> /P 4294966212",
        "42271614F1FC78346B0873EA533FACCEBD0D35EF212BAE652CFB", "D3FA2C95A811252D1B90BB7A61015F46B716426631EA"),
    ("/V 4 /R 4 /Length 40 /StmF /S /CF <</S <</CFM /AESV2 /Length 16>>>> /O <734614762E793527DB970A3522B3E1D4ADBD9B3CB4A5897515B259F168D9E9F4> /U <930489A9BF8A45A688A2DBC2A0A8676E00000000000000000000000000000000> /P -1084",
        "000102030405060708090A0B0C0D0E0F7BA95D7395DDA46E57963D6AB817593A6882B149B61535337C2934E721F592FD",
        "000102030405060708090A0B0C0D0E0F4223895074A937EF080EDDE92DF46B50D131E776C8E16D2DFA321734BB087398"),
    ("/V 5 /R 6 /Length 256 /StmF /S /CF <</S <</CFM /AESV3>>>> /U <1AA9DC913883936B295B1137B136DBE88EFE28E589D40EAD123B7D4E5F3666657A8B471805594F687D5A48A35A87172A> /UE <A00A5A55271D272C0BFE0EA24CF9625EA1B9D6763762B236A94E99F1A4446571>",
        "000102030405060708090A0B0C0D0E0FCC13AFBD01E3E7552D6F7DFD1A18414CB9CA844151BAAD27EEEC25ED06727803",
        "000102030405060708090A0B0C0D0E0F33F64FEACA87920710F39EC97210C5425D163ED0FC996D5733C85A8C79C0F820"),
];

/// One page, "the needle here", with the encryption dictionary and the streams of a row of LOCKED.
#[cfg(test)]
pub(crate) fn pdf_locked((dict, page, pack): (&str, &str, &str)) -> Vec<u8> {
    let raw = |hex: &str| -> Vec<u8> { hex.as_bytes().chunks(2).map(|d| u8::from_str_radix(std::str::from_utf8(d).unwrap(), 16).unwrap()).collect() };
    let (page, pack) = (pdf_stream("", &raw(page), false), pdf_stream("/Type /ObjStm /N 1 /First 4", &raw(pack), false));
    [b"%PDF-1.7\n1 0 obj <</Type /Catalog /Pages 2 0 R>> endobj\n2 0 obj <</Kids [3 0 R]>> endobj\n3 0 obj <</Contents 5 1 R /Resources <</Font <</F 4 0 R>>>>>> endobj\n5 1 obj ",
        &page[..], b" endobj\n6 0 obj ", &pack, format!(" endobj\n7 0 obj <</Filter /Standard {dict}>> endobj\n").as_bytes(),
        b"trailer <</Root 1 0 R /Encrypt 7 0 R /ID [<3C4C5F3A4496AF409A9DB33C781C76AC> <00>]>>\n"].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &[u8] = b"<</Type /Catalog /Pages 2 0 R>>";
    const LATIN: &[u8] = b"<</Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>";

    fn text(b: &[u8]) -> String { pdf_words(b, &mut false, &|| true) }

    // One page in the font `font` (object 4), showing `code`; `more`: object 6.
    fn page(font: &[u8], code: &[u8], more: &[u8]) -> String {
        text(&pdf_bytes(&[HEAD, b"<</Kids [3 0 R] /Resources <</Font <</F 4 0 R>> /XObject <</X 6 0 R>>>>>>", b"<</Contents 5 0 R>>", font, &pdf_stream("", code, true), more]))
    }

    #[test]
    fn pdf_pages_and_words() {
        // three pages, in the order of Kids, a folder among them, the middle one empty; streams packed and not
        for (a, b) in [(true, true), (false, false), (true, false)] {
            let mut pdf = pdf_bytes(&[HEAD, b"<</Kids [7 0 R 8 0 R]>>", b"<</Font <</F 4 0 R>>>>", LATIN, &pdf_stream("", b"BT /F 12 Tf 72 700 Td (Third) Tj ET", a),
                &pdf_stream("", b"BT /F 12 Tf (1 0 obj \\(on\\145\\)) Tj 0 -14 Td (next) Tj ET", b), b"<</Kids [9 0 R 10 0 R] /Resources 3 0 R>>", b"<</Contents [5 0 R] /Resources 3 0 R>>", b"<</Contents 6 0 R>>", b"<<>>"]);
            assert_eq!(text(&pdf), "1 0 obj (one) next \n\nThird \n");
            // the later object of a number is the one that counts
            pdf.extend(b"\n5 0 obj <</Length 0>> stream\n/F 1 Tf (New) Tj\nendstream endobj");
            assert_eq!(text(&pdf), "1 0 obj (one) next \n\nNew \n");
        }
        // moves and wide gaps part words, kerning doesn't; a small picture's bytes are passed over
        assert_eq!(page(LATIN, b"/F 9 Tf [(W) 80 (or) -20 (d) -333 (two)] TJ T* (three) Tj (four) ' 1 2 (five) \" BI /W 1 ID (x) Tj\xFF\n EI (!) Tj", b""), "Word two three four five! \n");
    }

    #[test]
    fn pdf_fonts() {
        // Hangul by codes of two bytes: one by one, in a range, a range with a list; a code that isn't there is left out
        let map = b"1 begincodespacerange <0000> <FFFF> endcodespacerange 2 beginbfchar <0001> <ACC4> <0002> <C57D0020> endbfchar 2 beginbfrange <0010> <0012> <AC00> <0020> <0021> [<BC14> <B298>] endbfrange";
        assert_eq!(page(b"<</Subtype /Type0 /ToUnicode 6 0 R>>", b"/F 9 Tf <00010002> Tj <001000110012> Tj <0077> Tj [<0020> <0021>] TJ", &pdf_stream("", map, true)), "계약 가각갂바늘 \n");
        // ligatures, and line breaks in a map, don't cut words or pages
        assert_eq!(page(b"<</Subtype /TrueType /ToUnicode 6 0 R>>", b"/F 9 Tf (AndBC) Tj", &pdf_stream("", b"3 beginbfchar <41> <FB01> <42> <000A> <43> <0078> endbfchar 1 beginbfrange <64> <6E> <0064> endbfrange", false)), "find x \n");
        // no map: nothing made up; by the names of its letters, one nobody knows left out; TeX's own fi
        for (font, code, want) in [(&b"<</Subtype /Type0 /Encoding /Identity-H>>"[..], &b"/F 9 Tf (abcd) Tj"[..], "\n"), (b"<</Subtype /TrueType /BaseFont /ABCDEF+Arial>>", b"/F 9 Tf (abcd) Tj", "\n"),
            (b"<</Subtype /Type1 /Encoding <</Differences [1 /H /i /exclam /fi /g77 65 /uniAC00]>>>>", b"/F 9 Tf (\\001\\002\\003 \\004\\005nd A) Tj", "Hi! find 가 \n"), (b"<</Subtype /Type1 /BaseFont /ABCDEF+CMR10>>", b"/F 9 Tf (\\014nd) Tj", "find \n")] {
            assert_eq!(page(font, code, b""), want);
        }
    }

    #[test]
    fn pdf_standard_encodings() {
        let show = |enc: &str, code: &str, more: &[u8]| page(format!("<</Subtype /Type0 {enc}>>").as_bytes(), format!("/F 9 Tf {code}").as_bytes(), more);
        // UTF-16, across and down; the name in an object of its own; half a letter at the end is left out
        for (enc, more) in [("/Encoding /UniKS-UCS2-H", ""), ("/Encoding /UniKS-UTF16-V", ""), ("/Encoding /UniJIS-UCS2-HW-H", ""), ("/Encoding 6 0 R", "/UniKS-UCS2-H")] {
            assert_eq!(show(enc, "<D55CAE0000200041> Tj [<ACC4> <C57DD5>] TJ", more.as_bytes()), "한글 A계약 \n", "{enc}");
        }
        // a ToUnicode map counts first, an empty one doesn't; an encoding written out in the file isn't read
        let map = |m: &str| show("/Encoding /UniKS-UCS2-H /ToUnicode 6 0 R", "<D55C> Tj", &pdf_stream("", m.as_bytes(), true));
        assert_eq!((map("1 beginbfchar <D55C> <0041> endbfchar"), map("")), ("A \n".into(), "한 \n".into()));
        assert_eq!(show("/Encoding 6 0 R", "<D55C> Tj", &pdf_stream("/Type /CMap /CMapName /UniKS-UCS2-H", b"", true)), "\n");
        // names much like those, for other codes
        for name in ["Identity-H", "Identity-V", "KSC-H", "KSC-Johab-H", "KSCpc-EUC-H", "GB-H", "GBK2K-H", "HKscs-B5-H", "B5pc-H", "90pv-RKSJ-H", "UniKS-UTF8-H", "UniJIS-UTF32-H", "KSCms-UHC", "H"] {
            assert_eq!(code_page(name.as_bytes()), 0, "{name}");
        }
    }

    #[cfg(windows)] // needs Windows' code pages
    #[test]
    fn pdf_standard_code_pages() {
        for (names, code, want) in [
            // letters of one byte and of two; a string with half a letter is left out whole
            (&["KSCms-UHC-H", "KSCms-UHC-V", "KSCms-UHC-HW-H", "KSC-EUC-H"][..], "<C7D1B1DB2041424320B0E8BEE0> Tj", "한글 ABC 계약 \n"),
            (&["KSCms-UHC-H"], "<C7D1B1> Tj <B0E8> Tj", "계 \n"),
            // a second byte that is a backslash, escaped
            (&["90ms-RKSJ-H", "90msp-RKSJ-V"], "<93FA967B> Tj (\\225\\\\) Tj", "日本表 \n"),
            (&["GBK-EUC-H", "GBKp-EUC-H", "GB-EUC-V"], "<D6D0CEC4> Tj", "中文 \n"),
            (&["ETen-B5-H", "ETenms-B5-V"], "<A4A4A4E5> Tj", "中文 \n"),
        ] {
            for name in names {
                assert_eq!(page(format!("<</Subtype /Type0 /Encoding /{name}>>").as_bytes(), format!("/F 9 Tf {code}").as_bytes(), b""), want, "{name}");
            }
        }
    }

    #[test]
    fn pdf_object_streams_and_passwords() {
        let objs = ["<</Type /Catalog /Pages 12 0 R>> ", "<</Kids [13 0 R]>> ", "<</Contents 2 0 R /Resources <</Font <</F 14 0 R>>>>>> ", std::str::from_utf8(LATIN).unwrap()];
        let head: String = (0..4).map(|k| format!("{} {} ", k + 11, objs[..k].concat().len())).collect();
        let pack = pdf_stream(&format!("/Type /ObjStm /N 4 /First {}", head.len()), (head + &objs.concat()).as_bytes(), true);
        let with = |xref: &str, trailer: &str| {
            let b = pdf_bytes(&[&pack, &pdf_stream("", b"/F 9 Tf (packed) Tj", true), &pdf_stream(xref, b"", false)]);
            text(&[b.strip_suffix(b"trailer\n<</Root 1 0 R>>\n%%EOF").unwrap(), trailer.as_bytes()].concat())
        };
        // no trailer: the catalog is named by the cross-reference stream, or found by its type
        assert_eq!([with("/Type /XRef /Root 11 0 R", ""), with("", ""), with("", "trailer <</Root 11 0 R /Encrypt null>>")], ["packed \n"; 3]);
        assert_eq!([with("", "trailer <</Root 11 0 R /Encrypt 9 0 R>>"), with("/Type /XRef /Root 11 0 R /Encrypt 9 0 R", "")], [""; 2]);
    }

    #[cfg(windows)] // needs Windows' cryptography
    #[test]
    fn pdf_that_only_restricts_copying() {
        let want = "the needle here \n";
        for (dict, page, pack) in LOCKED {
            let mut whole = pdf_locked((dict, page, pack));
            assert_eq!(text(&whole), want, "{dict}");
            // a later trailer without /Encrypt changes nothing
            assert_eq!(text(&[&whole[..], b"trailer <</Root 1 0 R>>"].concat()), want, "{dict}");
            // another password's /U, one cut short, a version not known: nothing is read
            for (from, to) in [("/U <", "/U <0"), ("/U <", "/U <41> /X <"), ("/V ", "/V 9 /X "), ("/R ", "/R 9 /X ")] {
                assert_eq!(text(&pdf_locked((&dict.replacen(from, to, 1), page, pack))), "", "{dict} {to}");
            }
            // cut off or damaged anywhere: no panic
            for n in 0..whole.len() { text(&whole[..n]); text(&[&whole[..n], b"9", &whole[n + 1..]].concat()); }
            // another security handler (a certificate)
            let at = whole.windows(9).position(|w| w == b"/Standard").unwrap();
            whole[at + 8] = b'X';
            assert_eq!(text(&whole), "", "{dict}");
        }
        let (dict, page, pack) = LOCKED[2];
        for (from, to) in [("/O <", "/O <41> /X <"), ("/P ", "/P 7 /X "), ("/AESV2", "/AESV9")] { assert_eq!(text(&pdf_locked((&dict.replace(from, to), page, pack))), "", "{to}"); }
        // AES that isn't whole blocks is left out; a line break after it, where /Length isn't there to tell, is none of it
        assert_eq!(text(&pdf_locked((dict, &page[..94], pack))), "\n");
        let long = pdf_locked((dict, page, pack));
        let at = long.windows(10).position(|w| w == b"/Length 48").unwrap();
        assert_eq!(text(&[&long[..at], b"/Length 8 0 R", &long[at + 10..]].concat()), want);
        // streams said not to be encrypted
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02X}")).collect::<String>();
        assert_eq!(text(&pdf_locked((&dict.replace("/StmF /S", "/StmF /Identity"), &hex(b"/F 9 Tf(the needle here)Tj"), &hex(b"4 0 <</Subtype/Type1>>")))), want);
    }

    #[test]
    fn pdf_that_never_ends_or_is_no_pdf() {
        // a form that shows itself; a picture is left alone
        let form = |d: &str| page(LATIN, b"/F 9 Tf (a) Tj /X Do (b) Tj", &pdf_stream(d, b"/F 9 Tf (in) Tj /X Do", true));
        assert_eq!((form("/Subtype /Form"), form("/Subtype /Image")), ("a in b \n".into(), "a b \n".into()));
        // folders of pages in themselves; values very deep in each other; a page without text (a scan); no PDF at all
        assert_eq!(text(&pdf_bytes(&[HEAD, b"<</Kids [2 0 R 3 0 R 3 0 R 4 0 R]>>", b"<</Kids [2 0 R 3 0 R]>>", b"<</Contents 5 0 R>>", b"5 0 R"])), "\n");
        for deep in ["[", "<<", "("] { assert_eq!(page(LATIN, format!("/F 9 Tf (a) Tj {}", deep.repeat(100_000)).as_bytes(), b""), "a \n"); }
        assert_eq!([text(b""), text(b"needle"), text(b"%PDF-1.4\n1 0 obj <<")], [""; 3]);
        // cut off or damaged anywhere: no panic, no endless loop
        let whole = pdf_bytes(&[HEAD, b"<</Kids [3 0 R]>>", b"<</Contents 5 0 R /Resources <</Font <</F 4 0 R>>>>>>", LATIN, &pdf_stream("", b"/F 9 Tf (whole \\101) Tj <41> Tj", true)]);
        for n in 0..whole.len() { for c in [b'(', b'<', b'9', 0] { text(&[&whole[..n], &[c], &whole[n + 1..]].concat()); text(&whole[..n]); } }
        // stopped by a newer search: told, so half a file isn't kept as the whole
        for (live, want) in [(true, "whole AA \n"), (false, "")] {
            let mut lost = false;
            assert_eq!((pdf_words(&whole, &mut lost, &|| live), lost), (want.into(), !live));
        }
    }
}
