use crate::*;
use windows::Win32::UI::Controls::EM_SETCUEBANNER;

// ---------- / quick find: the cursor goes to an item by any part of its name, the list stays as it is ----------
// Directory Opus' find-as-you-type, Firefox's '/', vim's and less' '/' with n / N, VS Code's file tree find. Explorer's
// own type-to-find only matches a name's start, within a second of the last key; the Ctrl+F filter hides the rest and
// Num+ selects every match. This box only moves the focus: ↓ / F3 the next match, ↑ / Shift+F3 the one before (both
// wrap), Enter stays there, Esc goes back to the focus and selection it had. Names are read from
// the first on, a part at a time (Everything, VS Code): typing goes first, and a match is shown once it is sure.
// Insert / Ctrl+Space (Total Commander's Insert, fzf's Tab) picks the item found: from then on moving keeps the picks.
// Shift+Enter (Explorer's Shift+click, vim's v + /) selects from the item focused on opening, or the last one picked, to
// the item found.

const TIMER_READ: usize = 1; // on the box: the next part of the names
const FIRST_MS: u64 = 30; // read before the box shows: most folders whole
const PART_MS: u64 = 12; // read per tick
const WATCH_MS: u32 = 500; // "No match" shown: whether the list has filled up more meanwhile

/// A name as it is compared, never as it is kept: letters a Mac stored apart joined, then lower case. Both sides go
/// through this one order: lower-casing can itself make a combining mark (İ).
pub(crate) fn find_key(name: &str) -> String {
    composed(name).as_deref().unwrap_or(name).to_lowercase()
}

/// What the find box looks in (find_key): the name as shown, and the parsing name too when it says more (an extension
/// hidden by Windows' setting). A virtual item's parsing name (a GUID) never takes part.
pub(crate) fn qf_hay(disp: &str, parse: &str) -> String {
    let extra = !parse.is_empty() && !parse.starts_with("::") && !parse.starts_with('{') && parse != disp;
    if extra { find_key(&format!("{disp}\n{parse}")) } else { find_key(disp) }
}

const INITIALS: &str = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ"; // a syllable's first consonant, in Unicode's syllable order
// The input method joins two consonants typed in a row into one of these.
const JOINED: [(char, &str); 11] = [
    ('ㄳ', "ㄱㅅ"),
    ('ㄵ', "ㄴㅈ"),
    ('ㄶ', "ㄴㅎ"),
    ('ㄺ', "ㄹㄱ"),
    ('ㄻ', "ㄹㅁ"),
    ('ㄼ', "ㄹㅂ"),
    ('ㄽ', "ㄹㅅ"),
    ('ㄾ', "ㄹㅌ"),
    ('ㄿ', "ㄹㅍ"),
    ('ㅀ', "ㄹㅎ"),
    ('ㅄ', "ㅂㅅ"),
];

/// A Korean syllable's first consonant: 보 → ㅂ.
pub(crate) fn initial_of(c: char) -> Option<char> {
    if !('가'..='힣').contains(&c) {
        return None;
    }
    INITIALS.chars().nth((c as usize - 0xAC00) / 588)
}

pub(crate) fn has_initial(s: &str) -> bool {
    s.contains(|c| ('ㄱ'..='ㅎ').contains(&c))
}

// The standard Korean keyboard (2-set) on QWERTY: the keys of INITIALS, and of the vowels ㅏ … ㅣ in Unicode's order.
const INITIAL_KEYS: &str = "rRseEfaqQtTdwWczxvg";
const VOWEL_KEYS: [&str; 21] = ["k", "o", "i", "O", "j", "p", "u", "P", "h", "hk", "ho", "hl", "y", "n", "nj", "np", "nl", "b", "m", "ml", "l"];
const FINALS: &str = "ㄱㄲㄳㄴㄵㄶㄷㄹㄺㄻㄼㄽㄾㄿㅀㅁㅂㅄㅅㅆㅇㅈㅊㅋㅌㅍㅎ"; // a syllable's last consonant, in Unicode's order

fn place_in(list: &str, c: char) -> Option<usize> {
    list.chars().position(|x| x == c)
}

/// The keys a Korean letter or syllable is typed with: 단 → eks. Anything else is itself.
fn korean_keys(c: char) -> String {
    if let Some(first) = initial_of(c) {
        let k = c as usize - 0xAC00;
        let last = (k % 28).checked_sub(1).and_then(|n| FINALS.chars().nth(n));
        return korean_keys(first) + VOWEL_KEYS[k / 28 % 21] + &last.map(korean_keys).unwrap_or_default();
    }
    if let Some(j) = JOINED.iter().find(|j| j.0 == c) {
        return j.1.chars().map(korean_keys).collect();
    }
    match place_in(INITIALS, c) {
        Some(n) => INITIAL_KEYS[n..=n].into(),
        None if ('ㅏ'..='ㅣ').contains(&c) => VOWEL_KEYS[c as usize - 'ㅏ' as usize].into(),
        None => c.into(),
    }
}

/// What the keys of `q` type in Korean mode: ekscnrzl → 단축키. A capital counts as Shift only where Shift types
/// another letter (R → ㄲ).
fn korean_typed(q: &str) -> String {
    let letter = |c: char| {
        let c = if "QWERTOP".contains(c) { c } else { c.to_ascii_lowercase() };
        let vowel = || VOWEL_KEYS.iter().position(|k| k.chars().eq([c])).and_then(|n| char::from_u32('ㅏ' as u32 + n as u32));
        place_in(INITIAL_KEYS, c).and_then(|n| INITIALS.chars().nth(n)).or_else(vowel).unwrap_or(c)
    };
    let t: Vec<char> = q.chars().map(letter).collect();
    let vowel = |i: usize| t.get(i).filter(|c| ('ㅏ'..='ㅣ').contains(*c)).map(|&c| c as usize - 'ㅏ' as usize);
    // the letter there, unless a vowel follows: then it starts the next syllable
    let closing = |i: usize| t.get(i).copied().filter(|_| vowel(i + 1).is_none());
    let (mut out, mut i) = (String::new(), 0);
    while i < t.len() {
        let (Some(first), Some(mut mid)) = (place_in(INITIALS, t[i]), vowel(i + 1)) else {
            out.push(t[i]);
            i += 1;
            continue;
        };
        i += 2;
        if let Some(both) = vowel(i).and_then(|v| VOWEL_KEYS.iter().position(|k| *k == [VOWEL_KEYS[mid], VOWEL_KEYS[v]].concat())) {
            mid = both;
            i += 1;
        }
        let mut last = closing(i).and_then(|c| place_in(FINALS, c)).map_or(0, |n| n + 1);
        if last > 0 {
            i += 1;
            if let Some(j) = closing(i).and_then(|c| JOINED.iter().find(|j| j.1.chars().eq([t[i - 1], c]))) {
                last = place_in(FINALS, j.0).map_or(last, |n| n + 1);
                i += 1;
            }
        }
        out.extend(char::from_u32((0xAC00 + (first * 21 + mid) * 28 + last) as u32));
    }
    out
}

/// What was meant when the Korean / English key was the wrong way round (`q` as typed, case kept): ㅔㅁㄴㅅㄷ → paste,
/// wndqhr → 중복. None: fewer than two letter keys were pressed.
pub(crate) fn other_keys(q: &str) -> Option<String> {
    let korean = q.contains(|c| ('가'..='힣').contains(&c) || ('ㄱ'..='ㅣ').contains(&c));
    let out = if korean { q.chars().map(korean_keys).collect::<String>().to_lowercase() } else { korean_typed(q) };
    let keys = if korean { out.as_str() } else { q };
    (keys.chars().filter(char::is_ascii_alphabetic).count() >= 2).then_some(out)
}

/// Says that other_keys' `words` were looked for instead.
pub(crate) fn other_note(words: &str, ko: bool) -> String {
    if ko { format!("한/영 바꿔 찾음: {words}") } else { format!("Showing results for '{words}'") }
}

/// `word` is in `hay` (both lower case) as typed, or with its lone Korean consonants standing for syllables that
/// start with them: ㅂㄱㅅ finds 보고서.
pub(crate) fn name_has(hay: &str, word: &str) -> bool {
    if hay.contains(word) {
        return true;
    }
    has_initial(word) && initial_spans(hay, word).next().is_some()
}

/// Every place `word` (lower case, with lone Korean consonants) is in `name` (any case) by name_has's second rule, as
/// byte ranges; they may overlap.
fn initial_spans<'a>(name: &'a str, word: &str) -> impl Iterator<Item = (usize, usize)> + 'a {
    let mut want = String::new();
    for c in word.chars() {
        match JOINED.iter().find(|j| j.0 == c) {
            Some(j) => want.push_str(j.1),
            None => want.push(c),
        }
    }
    let fits = |c: char, w: char| c == w || initial_of(c) == Some(w) || c.to_lowercase().eq([w]);
    name.char_indices().filter_map(move |(at, _)| {
        let mut rest = name[at..].chars();
        want.chars().all(|w| rest.next().is_some_and(|c| fits(c, w))).then(|| (at, name.len() - rest.as_str().len()))
    })
}

/// The plain words of a filter's spec (filter_spec's "*word*"); a pattern with other wildcards is none, nor is a word
/// left out ("!*word*").
fn spec_words(spec: &str) -> impl Iterator<Item = &str> {
    spec.split(';').filter_map(|t| t.strip_prefix('*')?.strip_suffix('*')).filter(|w| !w.is_empty() && !w.contains(['*', '?']))
}

/// The words of a filter's spec that the file list marks in its names, as filter_spans takes them.
pub(crate) fn filter_words(spec: &str) -> Vec<String> {
    spec_words(&find_key(spec)).map(String::from).collect()
}

/// Where filter_words' `words` are in `name`, as byte ranges in order: each as typed, else by its Korean initials.
pub(crate) fn filter_spans(name: &str, words: &[String]) -> Vec<(usize, usize)> {
    let mut all = hit_spans(name, words);
    for w in words.iter().filter(|w| has_initial(w) && gr_find(name, w).is_none()) {
        all.extend(initial_spans(name, w));
    }
    join_spans(all)
}

/// The name filter's second look, for a name PathMatchSpec turned down: a plain word of `spec` (filter_spec's
/// "*word*") with Korean initials in it matches as name_has; other patterns stay PathMatchSpec's alone.
pub(crate) fn spec_initials(spec: &str, name: &str) -> bool {
    if !has_initial(spec) {
        return false; // most filters: nothing more is done per file
    }
    let name = find_key(name);
    spec_words(&find_key(spec)).any(|w| name_has(&name, w))
}

/// (item, which match counting from 1, how many match)
type Found = Option<(usize, usize, usize)>;

/// A list's names, read a part at a time in passes from the first item to the last, and the typed words' matches in them.
#[derive(Default)]
struct Names {
    count: usize,       // the view's ItemCount
    at: usize,          // this pass has read up to here; names kept past it are the last pass's
    again: bool,        // the list changed during this pass: another follows it
    hay: Vec<String>,   // qf_hay of each item
    disp: Vec<String>,  // its name as shown
    parse: Vec<String>, // its parsing name: the same item after the view changed
    words: Vec<String>, // find_key of each word typed
    hits: Vec<usize>,   // the items with every word, among the first `seen`
    seen: usize,
}

impl Names {
    fn done(&self) -> bool {
        self.at >= self.count && !self.again
    }

    /// The names may be others now: all are read again. A pass under way ends first, or a list that keeps growing would
    /// never be read past its start. True: none was under way.
    fn stale(&mut self) -> bool {
        let idle = self.done();
        self.again |= !idle && self.at > 0;
        if idle {
            self.at = 0;
        }
        idle
    }

    /// The view holds `n` items now.
    fn resize(&mut self, n: usize) {
        if n != self.count {
            self.stale();
            self.count = n;
        }
    }

    /// The next items' (name as shown, parsing name). From the first that isn't the one kept there, those kept go.
    fn put(&mut self, got: Vec<(String, String)>) {
        for (d, p) in got {
            if self.parse.get(self.at) != Some(&p) || self.disp.get(self.at) != Some(&d) {
                self.cut(self.at);
                self.hay.push(qf_hay(&d, &p));
                self.disp.push(d);
                self.parse.push(p);
            }
            self.at += 1;
        }
        if self.at >= self.count {
            self.cut(self.count);
            if std::mem::take(&mut self.again) {
                self.at = 0;
            }
        }
        self.look();
    }

    fn cut(&mut self, n: usize) {
        self.hay.truncate(n);
        self.disp.truncate(n);
        self.parse.truncate(n);
        self.hits.truncate(self.hits.partition_point(|&k| k < n));
        self.seen = self.seen.min(n);
    }

    fn look(&mut self) {
        let Names { hay, words, hits, seen, .. } = self;
        if !words.is_empty() {
            hits.extend((*seen..hay.len()).filter(|&k| words.iter().all(|w| name_has(&hay[k], w))));
        }
        *seen = hay.len();
    }

    /// What is typed: every word, any case, anywhere in the name.
    fn search(&mut self, query: &str) {
        let words: Vec<String> = query.split_whitespace().map(find_key).collect();
        if words != self.words {
            self.words = words;
            self.hits.clear();
            self.seen = 0;
            self.look();
        }
    }

    /// The match from item `from`: dir 0 at `from` or after, 1 after it, -1 before it; past an end it wraps. The outer
    /// None: not known before more is read, so what it does say is what the whole list gives, only "how many" grows.
    fn find(&self, from: usize, dir: i32) -> Option<Found> {
        let (hits, done) = (&self.hits, self.done() || self.words.is_empty());
        let p = if dir < 0 {
            hits.partition_point(|&k| k < from).checked_sub(1).filter(|_| done || self.hay.len() >= from)
        } else {
            Some(hits.partition_point(|&k| k < from + dir as usize)).filter(|&p| p < hits.len())
        };
        let p = match p {
            Some(p) => p,
            None if !done => return None,
            None if hits.is_empty() => return Some(None),
            None if dir < 0 => hits.len() - 1,
            None => 0,
        };
        Some(Some((hits[p], p + 1, hits.len())))
    }
}

/// The count at the box's right: "3/12" ("3/12+" while names are still read), "No match", nothing before a word is typed.
fn qf_count(found: Found, typed: bool, more: bool, ko: bool) -> String {
    match found {
        Some((_, k, n)) => format!("{k}/{n}{}", if more { "+" } else { "" }),
        None if typed => if ko { "없음" } else { "No match" }.into(),
        None => String::new(),
    }
}

/// In that count's place while it isn't known yet; short while picking, to fit after "✓ 3 · " in a narrow box.
fn qf_waiting(at: usize, count: usize, picking: bool, ko: bool) -> String {
    let pct = at.min(count) * 100 / count.max(1);
    format!("{}… {pct}%", if picking { "" } else if ko { "찾는 중" } else { "Searching" })
}

/// Before that count while picking: how many are selected in the pane, "✓ 3 · 2/5".
pub(crate) fn qf_picked(picks: Option<u32>, count: String) -> String {
    match picks {
        Some(n) if count.is_empty() => format!("✓ {}", sel_count(n)),
        Some(n) => format!("✓ {} · {count}", sel_count(n)),
        None => count,
    }
}

/// Whether the first pick brings back what was selected on opening: not the focused item alone, which got selected by
/// moving to it, not by hand.
pub(crate) fn keep_sel(sel: &[(usize, String)], focus: Option<&(usize, String)>) -> bool {
    match sel {
        [] => false,
        [one] => focus != Some(one),
        _ => true,
    }
}

/// Where item `k` of the names read before, called `name`, is in the names read now: still in its place, that one, not
/// another of the same name (search results); else by its name.
pub(crate) fn still_at(parse: &[String], k: usize, name: &str) -> Option<usize> {
    if parse.get(k).is_some_and(|p| p == name) { Some(k) } else { parse.iter().position(|p| p == name) }
}

/// The items Shift+Enter selects, as the list shows them (`order`: view_order's): `from` (None: the first item) to `to`,
/// either way round. None: one of the two isn't shown (in a collapsed group).
pub(crate) fn qf_span(order: &[i32], from: Option<usize>, to: usize) -> Option<&[i32]> {
    let at = |k: usize| order.iter().position(|&x| x as usize == k);
    let (a, b) = (from.map_or(Some(0), at)?, at(to)?);
    Some(&order[a.min(b)..=a.max(b)])
}

/// The status line after Shift+Enter: the span's ends as the list shows them, and how many are selected in it.
pub(crate) fn qf_span_note(ko: bool, first: &str, last: &str, n: usize) -> String {
    let what = if n == 1 { first.to_string() } else { format!("{first} ~ {last}") };
    if ko { format!("{what} · {n}개 선택") } else { format!("{what} · {n} selected") }
}

pub(crate) struct QfGeo {
    pub(crate) h: i32,
    pub(crate) label: RECT,
    pub(crate) field: RECT,
    pub(crate) edit: RECT,
    pub(crate) info: RECT,
}

// `w` wide: the label, a field of 180 DIP at most (90 at least), then the count and the name found. Picking: a narrow
// box's field gives way, so the name still fits after the longer count.
pub(crate) fn qf_geo(label_w: i32, fh: i32, dpi: i32, w: i32, picking: bool) -> QfGeo {
    let s = |v: i32| v * dpi / 96;
    let h = s(32).max(fh + s(14));
    let label = RECT { left: s(12), top: 0, right: s(12) + label_w, bottom: h };
    let fl = label.right + s(10);
    let fw = s(180).min(w - fl - s(if picking { 150 } else { 90 })).max(s(90));
    let field = RECT { left: fl, top: s(5), right: fl + fw, bottom: h - s(5) };
    let top = (h - fh) / 2;
    let edit = RECT { left: field.left + s(8), top, right: field.right - s(8), bottom: top + fh };
    let info = RECT { left: field.right + s(10), top: 0, right: w - s(10), bottom: h };
    QfGeo { h, label, field, edit, info }
}

#[derive(Default)]
struct Qf {
    h: HWND,
    edit: HWND,
    w: i32,
    label_w: i32,
    pane: usize,
    path: String,
    names: Names,
    start: usize,                 // the item focused on opening: the first search starts there
    cur: Option<(usize, String)>, // the item found now, and its parsing name
    want: Option<i32>,            // the search (its dir) whose match isn't known yet: more names are being read
    found: Found,
    name: String,            // the name shown of the item found
    moved: bool,             // the focus / selection was changed: Esc puts it back
    sel: Vec<(usize, String)>, // the items selected on opening, and their parsing names
    focus: Option<(usize, String)>, // and the one focused
    said: String,            // the last result read out
    picking: bool,           // Insert / Ctrl+Space was used: moving on keeps the pane's selection, which is the picks
    picks: u32,              // while picking: how many are selected
    on: bool,                // ... and whether the item found is one of them
    anchor: Option<(usize, String)>, // Shift+Enter selects from here: the item focused on opening, then the last one picked
}

impl Qf {
    // The match from the item found last (where it is now), else from the one focused on opening. None: not known yet.
    fn look(&mut self, dir: i32) -> Option<Found> {
        if self.names.words.is_empty() {
            return Some(None);
        }
        if let Some((k, name)) = &mut self.cur {
            match still_at(&self.names.parse, *k, name) {
                Some(now) => *k = now,
                None if self.names.done() => self.cur = None,
                None => return None,
            }
        }
        let from = self.cur.as_ref().map_or(self.start.min(self.names.count.saturating_sub(1)), |c| c.0);
        self.names.find(from, dir)
    }

    fn set_found(&mut self, found: Found) {
        self.name = found.and_then(|f| self.names.disp.get(f.0).cloned()).unwrap_or_default();
        self.found = found;
    }

    // "No match" is what the box says.
    fn none(&self) -> bool {
        self.found.is_none() && self.want.is_none() && !self.names.words.is_empty()
    }

    // The view holds `n` items now. Names read again may have a match where there was none: it is waited for.
    fn resize(&mut self, n: usize) {
        self.names.resize(n);
        if self.none() && !self.names.done() {
            self.want = Some(0);
        }
    }

    fn shown(&self) -> Option<usize> {
        self.found.map(|f| f.0).filter(|&k| self.cur.as_ref().is_some_and(|c| c.0 == k))
    }

    // More names were read: the item found stays found, with its place and count as they are now.
    fn settle(&mut self) {
        if let (true, Some(found), true) = (self.shown().is_some(), self.look(0), self.cur.is_some()) {
            self.set_found(found);
        }
    }
}

thread_local! {
    static QF: RefCell<Qf> = RefCell::new(Qf::default());
}

fn qf<R>(f: impl FnOnce(&mut Qf) -> R) -> R {
    QF.with(|s| f(&mut s.borrow_mut()))
}

pub(crate) fn quickfind_hwnd() -> HWND {
    qf(|s| s.h)
}

fn label() -> &'static str {
    tr("Find", "찾기")
}

unsafe fn count_of(fv: &IFolderView2) -> usize {
    fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0) as usize
}

// (as shown, parsing name) of the view's items from `k` to `n`, for `time` at most, one at least. No borrow of QF is
// held here: the shell may call back in.
unsafe fn read_from(fv: &IFolderView2, k: usize, n: usize, time: Duration) -> Vec<(String, String)> {
    let since = Instant::now();
    let mut got = Vec::new();
    for k in k..n {
        let it = fv.GetItem::<IShellItem>(k as i32).ok();
        let name = |kind| it.as_ref().and_then(|it| it.GetDisplayName(kind).ok()).map(|p| pwstr(p)).unwrap_or_default();
        got.push((name(SIGDN_NORMALDISPLAY), name(SIGDN_PARENTRELATIVEPARSING)));
        if since.elapsed() >= time {
            break;
        }
    }
    got
}

// Reads on for `ms` if there is more to read or the view holds another number of items; the timer does the rest.
unsafe fn qf_read(fv: &IFolderView2, ms: u64) {
    let n = count_of(fv);
    let (h, at, done) = qf(|s| {
        s.resize(n);
        (s.h, s.names.at, s.names.done())
    });
    if !done {
        let got = read_from(fv, at, n, Duration::from_millis(ms));
        qf(|s| {
            // not when the box went, or another read came in between
            if s.h == h && s.names.at == at && s.names.count == n {
                s.names.put(got);
            }
        });
    }
    qf_timer();
}

// On a key: names that may be others now (`stale`, or another number of items) are read again, a small folder whole.
unsafe fn qf_renew(fv: &IFolderView2, stale: bool) {
    let idle = qf(|s| if stale { s.names.stale() } else { s.names.done() });
    qf_read(fv, if idle { FIRST_MS } else { 0 });
}

unsafe fn qf_timer() {
    let (h, done, none) = qf(|s| (s.h, s.names.done(), s.none()));
    if h.0.is_null() {
        return;
    }
    if done && !none {
        _ = KillTimer(Some(h), TIMER_READ);
    } else {
        SetTimer(Some(h), TIMER_READ, if done { WATCH_MS } else { USER_TIMER_MINIMUM }, None);
    }
}

// Every name read again at once.
unsafe fn read_all(fv: &IFolderView2) {
    let n = count_of(fv);
    let got = read_from(fv, 0, n, Duration::MAX);
    qf(|s| {
        (s.names.count, s.names.at, s.names.again) = (n, 0, false);
        s.names.put(got);
    });
}

// The item found, while the list's focus is on it.
fn qf_shown() -> Option<usize> {
    qf(|s| s.shown())
}

pub(crate) unsafe fn name_at(fv: &IFolderView2, k: usize) -> Option<String> {
    let it = fv.GetItem::<IShellItem>(k as i32).ok()?;
    it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok().map(|p| pwstr(p))
}

// Item k is still the one read there.
unsafe fn fresh(fv: &IFolderView2, k: usize) -> bool {
    let now = name_at(fv, k).unwrap_or_default();
    qf(|s| s.names.parse.get(k) == Some(&now))
}

/// An item selected on opening, known by its name alone: the focused one if it has that name, else its number stays
/// unknown (no item is at usize::MAX, so sel_now looks the names up).
fn sel_named(name: String, focus: Option<&(usize, String)>) -> (usize, String) {
    (focus.filter(|f| f.1 == name).map_or(usize::MAX, |f| f.0), name)
}

// The selected items (the first 10,000) and their parsing names.
unsafe fn selected(fv: &IFolderView2, focus: Option<&(usize, String)>) -> Vec<(usize, String)> {
    let max = (fv.ItemCount(SVGIO_SELECTION).unwrap_or(0).max(0) as usize).min(SEND_MAX as usize);
    // the raw call: past the last one it answers S_FALSE, which the wrapper takes for success
    let next = |from: i32| {
        let mut k = -1;
        let hr = (Interface::vtable(fv).GetSelectedItem)(Interface::as_raw(fv), from, &mut k);
        (hr == S_OK && k >= from.max(0)).then_some(k)
    };
    let (mut ks, mut at) = (Vec::new(), -1);
    while ks.len() < max {
        // documented as "at or after": when it answers the same item again, the one after it is asked for
        let Some(k) = next(at).and_then(|k| if k == at { next(at + 1) } else { Some(k) }) else { break };
        ks.push(k as usize);
        at = k;
    }
    if ks.len() == max {
        return ks.into_iter().filter_map(|k| Some((k, name_at(fv, k)?))).collect();
    }
    // not all told: by name alone
    let Ok(arr) = fv.Items::<IShellItemArray>(SVGIO_SELECTION) else { return Vec::new() };
    let name = |k| arr.GetItemAt(k).ok()?.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok().map(|p| pwstr(p));
    (0..max as u32).filter_map(|k| Some(sel_named(name(k)?, focus))).collect()
}

// The pane's view while it still shows the folder the box opened on.
unsafe fn qf_view() -> Option<IFolderView2> {
    let (i, path) = qf(|s| (s.pane, s.path.clone()));
    view_of::<IFolderView2>(i).filter(|_| app(|a| i < a.s.panes() && a.s.paths[i] == path))
}

// '/' in pane i's file list: the box opens over the bottom-left of the list, kept inside the work area.
pub(crate) unsafe fn open_quickfind(i: usize) {
    let open = qf(|s| s.edit);
    if !open.0.is_null() {
        _ = SetFocus(Some(open));
        return;
    }
    let (main, font, fh, dpi, path) = app(|a| (a.main, a.font, a.fh, a.dpi, a.s.paths[i].clone()));
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    let mut names = Names::default();
    names.resize(count_of(&fv));
    names.put(read_from(&fv, 0, names.count, Duration::from_millis(FIRST_MS)));
    let start = fv.GetFocusedItem().ok().filter(|&k| k >= 0).map(|k| k as usize);
    let focus = start.and_then(|k| Some((k, name_at(&fv, k)?)));
    let sel = selected(&fv, focus.as_ref());
    let s = |v: i32| v * dpi / 96;
    let mut rc = RECT::default();
    // a DirectUIHWND list: view_list finds nothing, so the shell view's window, in the same place
    let list = view_list(&fv);
    let list = if list.0.is_null() { fv.cast::<IShellView>().and_then(|v| v.GetWindow()).unwrap_or_default() } else { list };
    _ = GetWindowRect(list, &mut rc);
    let w = s(460).min(rc.right - rc.left).max(s(300));
    let dc = GetDC(None);
    let old = SelectObject(dc, font.into());
    let mut sz = SIZE::default();
    _ = GetTextExtentPoint32W(dc, &label().encode_utf16().collect::<Vec<_>>(), &mut sz);
    SelectObject(dc, old);
    ReleaseDC(None, dc);
    let g = qf_geo(sz.cx, fh, dpi, w, false);
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    _ = GetMonitorInfoW(MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST), &mut mi);
    let at = fit(RECT { left: rc.left, top: rc.bottom - g.h, right: rc.left + w, bottom: rc.bottom }, mi.rcWork);
    let style = WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN;
    let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, w!("GridsFind"), w!(""), style, at.left, at.top, w, g.h, Some(main), None, None, None) else {
        return;
    };
    popup_chrome(h);
    let (start, anchor) = (start.unwrap_or(0), focus.clone());
    qf(|x| *x = Qf { h, w, label_w: sz.cx, pane: i, path, names, start, sel, focus, anchor, ..Qf::default() });
    let edit = child(h, w!("EDIT"), w!(""), ES_AUTOHSCROLL as u32, WINDOW_EX_STYLE(0), 1, font);
    _ = MoveWindow(edit, g.edit.left, g.edit.top, g.edit.right - g.edit.left, g.edit.bottom - g.edit.top, false);
    let cue = HSTRING::from(tr("Part of a name", "이름 일부"));
    SendMessageW(edit, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(cue.as_ptr() as isize)));
    // taken off in WM_DESTROY, however the box goes
    a11y_name(edit, Some(&if KO.load(Ordering::Relaxed) { format!("패널 {} 빠른 찾기", i + 1) } else { format!("Pane {} quick find", i + 1) }));
    let keys = tr(
        "↓ or F3 next match · ↑ or Shift+F3 previous · Insert or Ctrl+Space pick it, then type the next name · Shift+Enter select everything from the starting item (or the last one picked) to it · Enter stay there, picks kept · Esc go back, picks undone",
        "↓ 또는 F3 다음 일치 · ↑ 또는 Shift+F3 이전 · Insert 또는 Ctrl+Space 골라 담고 다음 이름 치기 · Shift+Enter 시작 항목(또는 마지막으로 담은 항목)부터 여기까지 모두 선택 · Enter 그 자리에, 고른 것 유지 · Esc 되돌리기, 고른 것 취소",
    );
    a11y_desc(edit, Some(keys));
    qf(|x| x.edit = edit);
    _ = SetFocus(Some(edit));
    qf_timer();
}

// Typing (dir 0, from the item found, else the one focused on opening), ↓ / F3 (1), ↑ / Shift+F3 (-1): the match is
// focused and selected alone (while picking: only focused, every item's selection as it was), shown, and read out.
// Names gone stale are read again first; the folder left: it closes. A match not known yet is waited for (qf_tick).
unsafe fn qf_run(dir: i32) {
    let (h, edit) = qf(|s| (s.h, s.edit));
    if h.0.is_null() {
        return;
    }
    let Some(fv) = qf_view() else { return qf_close(false) };
    let q = text_of(edit);
    qf(|s| s.names.search(&q));
    qf(|s| s.want = Some(dir));
    qf_renew(&fv, false);
    qf_look(&fv, h);
}

// The next part of the names is read: then the match waited for, or the count of the one shown.
unsafe fn qf_tick(h: HWND) {
    let Some(fv) = qf_view() else { return qf_close(false) };
    qf_read(&fv, PART_MS);
    // asked again: the shell calls may have let the box close (then it has no pane) or the folder change
    let Some(fv) = qf_view() else { return qf_close(false) };
    if qf(|s| s.want.is_some()) {
        return qf_look(&fv, h);
    }
    qf(|s| s.settle());
    if qf(|s| s.found.is_some()) {
        // a match already read out isn't read again for its final count
        let line = qf_line(true);
        qf(|s| s.said = line);
    }
    _ = InvalidateRect(Some(h), None, false);
}

// The search wanted (Qf::want) is made, if the names read so far tell its match.
unsafe fn qf_look(fv: &IFolderView2, h: HWND) {
    let Some(dir) = qf(|s| s.want) else { return }; // the box closed meanwhile
    let mut hit = qf(|s| s.look(dir));
    if hit.flatten().is_some_and(|f| !fresh(fv, f.0)) {
        // another item is there now: known at once in a small folder, else once the names are read again up to it
        qf_renew(fv, true);
        hit = qf(|s| if s.names.done() { s.look(dir) } else { None });
    }
    let Some(found) = hit else {
        qf(|s| s.set_found(None));
        _ = InvalidateRect(Some(h), None, false);
        return;
    };
    let typed = qf(|s| {
        s.want = None;
        s.set_found(found);
        !s.names.words.is_empty()
    });
    qf_timer(); // "No match" is watched
    if let Some((k, _, _)) = found {
        let (picking, name) = qf(|s| (s.picking, s.names.parse.get(k).cloned().unwrap_or_default()));
        let on = if picking { is_selected(fv, k as i32) } else { None };
        // picking and its state can't be read: not moved to, that could undo a pick
        if on.is_some() == picking && fv.SelectItem(k as i32, move_flags(on)).is_ok() {
            qf(|s| (s.cur, s.moved) = (Some((k, name)), true));
        }
        let picks = fv.ItemCount(SVGIO_SELECTION).unwrap_or(0).max(0) as u32;
        qf(|s| (s.on, s.picks) = (on == Some(true), picks));
    } else if dir != 0 && typed {
        _ = MessageBeep(MB_ICONWARNING);
    }
    _ = InvalidateRect(Some(h), None, false);
    let line = qf_line(typed);
    // each new result once (a step to the only match again is read again: dir != 0)
    if !line.is_empty() && (dir != 0 || qf(|s| s.said != line)) {
        qf(|s| s.said = line.clone());
        say_only(&line);
    }
}

// The result as read out: the count (once it is final), the name found, and "Selected" when that one is picked.
fn qf_line(typed: bool) -> String {
    let ko = KO.load(Ordering::Relaxed);
    qf(|s| {
        let on = if !(s.picking && s.on) { "" } else if ko { ", 선택됨" } else { ", Selected" };
        match s.found {
            Some(_) if !s.names.done() => format!("{}{on}", s.name),
            Some(_) => format!("{} · {}{on}", qf_count(s.found, typed, false, ko), s.name),
            None if s.want.is_some() => String::new(),
            None => qf_count(None, typed, false, ko),
        }
    })
}

// Insert / Ctrl+Space: the item found in or out of the pane's selection, and what is typed selected so the next name
// replaces it. The first one brings back what was selected on opening (keep_sel).
unsafe fn qf_pick() {
    let (h, edit) = qf(|s| (s.h, s.edit));
    // A Korean syllable still being composed is finished first. The pick goes on all the same: it takes the item
    // already found, not the text, and the text's selection is posted, so it comes after the syllable.
    ime_finish(edit);
    let Some(fv) = qf_view() else { return qf_close(false) };
    if qf_shown().is_none() {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let (picking, back) = qf(|s| (s.picking, !s.picking && keep_sel(&s.sel, s.focus.as_ref())));
    let sel = if back { sel_now(&fv).0 } else { Vec::new() };
    let shown = |stale| {
        qf_renew(&fv, stale);
        qf(|s| s.settle());
        qf_shown().filter(|&k| fresh(&fv, k))
    };
    let Some(k) = shown(false).or_else(|| shown(true)) else {
        // the item is gone: on to another match, for the next press to pick
        _ = MessageBeep(MB_ICONWARNING);
        return qf_run(0);
    };
    let count = || fv.ItemCount(SVGIO_SELECTION).unwrap_or(0).max(0);
    let to = is_selected(&fv, k as i32).map(|sel| pick_to(picking, sel, count()));
    let Some(on) = to.filter(|&on| fv.SelectItem(k as i32, ins_flags(!on, false).0).is_ok()) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    if back {
        _ = fv.SetRedraw(false);
        for k in sel {
            _ = fv.SelectItem(k as i32, SVSI_SELECT.0 as u32);
        }
        _ = fv.SetRedraw(true);
    }
    let picks = count() as u32;
    let (w, label_w) = qf(|s| {
        (s.picking, s.on, s.picks) = (true, on, picks);
        // not one just taken out: Shift+Enter would select it again
        if on {
            s.anchor = s.cur.clone();
        }
        (s.w, s.label_w)
    });
    if !picking {
        let (fh, dpi) = app(|a| (a.fh, a.dpi));
        let r = qf_geo(label_w, fh, dpi, w, true).edit;
        _ = MoveWindow(edit, r.left, r.top, r.right - r.left, r.bottom - r.top, true);
    }
    _ = PostMessageW(Some(edit), EM_SETSEL, WPARAM(0), LPARAM(-1));
    _ = InvalidateRect(Some(h), None, false);
    // kept in step, or the syllable's late EN_CHANGE would read the item again
    let line = qf_line(true);
    qf(|s| s.said = line);
    say_only(&pick_speech(on, picks, KO.load(Ordering::Relaxed)));
}

// Shift+Enter: the items from the anchor to the item found, as the list shows them, added to the selection; then the box
// closes as with Enter. When that can't be, the box stays and nothing is selected.
unsafe fn qf_range() {
    let (h, edit) = qf(|s| (s.h, s.edit));
    ime_finish(edit); // as in qf_pick
    let Some(fv) = qf_view() else { return qf_close(false) };
    if qf_shown().is_none() {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    if count_of(&fv) > SEND_MAX as usize {
        return warn(tr("Too many items to select up to here (over 10,000)", "항목이 너무 많아 여기까지 선택할 수 없음 (1만 개 초과)").into());
    }
    // always read again: the same count can hide items renamed or reordered
    read_all(&fv);
    qf(|s| s.settle());
    _ = InvalidateRect(Some(h), None, false);
    let Some(to) = qf_shown() else {
        _ = MessageBeep(MB_ICONWARNING);
        return qf_run(0);
    };
    let n = qf(|s| s.names.count);
    let from = qf(|s| s.anchor.as_ref().map(|(k, p)| still_at(&s.names.parse, *k, p)));
    if from == Some(None) {
        return warn(tr("The starting item is gone, nothing selected · pick another with Insert", "시작 항목이 사라져 선택하지 않음 · Insert로 다른 시작 항목을 고르세요").into());
    }
    let order = view_order(&fv, n as i32);
    let Some(span) = qf_span(&order, from.flatten(), to) else {
        return warn(tr("The start or the end is in a collapsed group, nothing selected", "시작이나 끝 항목이 접힌 묶음 안에 있어 선택하지 않음").into());
    };
    // nothing picked yet: moving to the item found dropped what was selected on opening
    let back = if qf(|s| !s.picking && keep_sel(&s.sel, s.focus.as_ref())) { sel_now(&fv).0 } else { Vec::new() };
    let add = |k: i32| match is_selected(&fv, k) {
        Some(false) => fv.SelectItem(k, SVSI_SELECT.0 as u32).is_ok(),
        on => on == Some(true),
    };
    _ = fv.SetRedraw(false);
    for k in back {
        add(k as i32);
    }
    let picked = span.iter().filter(|&&k| add(k)).count();
    _ = fv.SetRedraw(true);
    _ = fv.SelectItem(to as i32, (SVSI_SELECT.0 | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0) as u32);
    let name = |k: i32| qf(|s| s.names.disp.get(k as usize).cloned()).unwrap_or_default();
    let note = qf_span_note(KO.load(Ordering::Relaxed), &name(span[0]), &name(span[span.len() - 1]), picked);
    qf_close(false);
    set_note(note);
}

// Where the items selected on opening are now, in ascending order, and the one focused. Each still in its place: only
// those are looked at; else every name is read again.
unsafe fn sel_now(fv: &IFolderView2) -> (Vec<usize>, Option<usize>) {
    let (sel, focus) = qf(|s| (s.sel.clone(), s.focus.clone()));
    if sel.iter().chain(&focus).all(|(k, name)| name_at(fv, *k).as_ref() == Some(name)) {
        return (sel.into_iter().map(|x| x.0).collect(), focus.map(|f| f.0));
    }
    read_all(fv);
    qf(|s| {
        let at: std::collections::HashMap<&str, usize> = s.names.parse.iter().enumerate().map(|(k, p)| (p.as_str(), k)).collect();
        let place = |x: &(usize, String)| at.get(x.1.as_str()).copied();
        let mut ks: Vec<usize> = sel.iter().filter_map(place).collect();
        ks.sort_unstable();
        (ks, focus.as_ref().and_then(place))
    })
}

// The focus and selection the list had on opening, by name (the items may have moved meanwhile).
unsafe fn qf_restore() {
    if !qf(|s| s.moved) {
        return;
    }
    let Some(fv) = qf_view() else { return };
    let (ks, focus) = sel_now(&fv);
    let cur = || qf(|s| s.cur.as_ref().and_then(|(k, p)| still_at(&s.names.parse, *k, p)));
    let Some(first) = focus.or(ks.first().copied()).or_else(cur) else { return };
    let mine = if ks.binary_search(&first).is_ok() { SVSI_SELECT.0 } else { 0 };
    _ = fv.SetRedraw(false);
    _ = fv.SelectItem(first as i32, (mine | SVSI_DESELECTOTHERS.0 | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0) as u32);
    for &k in ks.iter().filter(|&&k| k != first) {
        _ = fv.SelectItem(k as i32, SVSI_SELECT.0 as u32);
    }
    _ = fv.SetRedraw(true);
}

// Enter (back: false) and Esc (back: true, the old focus and selection put back) go to the list; the box taken away
// by anything else (a click elsewhere, the folder left) closes quietly with no focus change.
pub(crate) unsafe fn qf_close(back: bool) {
    let (h, i, picking) = qf(|s| (s.h, s.pane, s.picking));
    if h.0.is_null() {
        return;
    }
    if back {
        qf_restore();
    }
    _ = DestroyWindow(h);
    if app(|a| i < a.s.panes()) {
        focus_view(i);
        // said, since the preview's Esc keeps its picks
        if back && picking {
            say_only(tr("Picks undone", "고른 것 취소함"));
        }
    }
}

// Pane i went to another folder, or panes changed places: the names read are another folder's. Posted: may be
// called from inside app().
pub(crate) unsafe fn qf_gone(i: Option<usize>) {
    let (h, pane) = qf(|s| (s.h, s.pane));
    if !h.0.is_null() && i.map_or(true, |i| i == pane) {
        _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// Keys in the box: ↓ / F3, ↑ / Shift+F3, Insert / Ctrl+Space, (Shift+)Enter, Esc (Tab does nothing); the rest is typing
/// (Shift+Insert and Ctrl+Insert too), no pane shortcut acts behind it. None: not the box's key, key() goes on.
pub(crate) unsafe fn qf_key(m: &MSG) -> Option<bool> {
    let (h, edit) = qf(|s| (s.h, s.edit));
    if h.0.is_null() || !(m.hwnd == edit || m.hwnd == h) {
        return None;
    }
    let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
    let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
    let vk = VIRTUAL_KEY(m.wParam.0 as u16);
    match vk {
        VK_ESCAPE => qf_close(true),
        // its repeats must not open the item found (or all that Shift+Enter selected)
        VK_RETURN if !alt => {
            app(|a| a.held = Some(VK_RETURN.0));
            if shift && !ctrl {
                qf_range();
            } else {
                qf_close(false);
            }
        }
        VK_DOWN if !ctrl && !alt => qf_run(1),
        VK_UP if !ctrl && !alt => qf_run(-1),
        VK_F3 if !ctrl && !alt => qf_run(if shift { -1 } else { 1 }),
        VK_INSERT | VK_SPACE if !shift && !alt && ctrl == (vk == VK_SPACE) => {
            // held down it acts once: a repeat would undo the pick
            if m.lParam.0 & (1 << 30) == 0 {
                qf_pick();
            }
        }
        VK_TAB => {}
        _ => return Some(false),
    }
    Some(true)
}

unsafe fn qf_paint(h: HWND) {
    let (font, fh, dpi) = app(|a| (a.font, a.fh, a.dpi));
    let typed = !text_of(qf(|s| s.edit)).trim().is_empty();
    let (w, found, name, waits) = qf(|s| (s.w, s.found, s.name.clone(), s.want.is_some()));
    let (at, all, more) = qf(|s| (s.names.at, s.names.count, !s.names.done()));
    let (picks, on) = qf(|s| (s.picking.then_some(s.picks), s.picking && s.on));
    let ko = KO.load(Ordering::Relaxed);
    let count = if waits { qf_waiting(at, all, picks.is_some(), ko) } else { qf_count(found, typed, more, ko) };
    let count = qf_picked(picks, count);
    buffered(h, |dc, rc| {
        let mut sz = SIZE::default();
        let old = SelectObject(dc, font.into());
        _ = GetTextExtentPoint32W(dc, &label().encode_utf16().collect::<Vec<_>>(), &mut sz);
        let g = qf_geo(sz.cx, fh, dpi, w, picks.is_some());
        _ = GetTextExtentPoint32W(dc, &count.encode_utf16().collect::<Vec<_>>(), &mut sz);
        SelectObject(dc, old);
        fill(dc, rc, pal().card);
        frame(dc, rc, 1, pal().line);
        text(dc, g.label, label(), font, pal().sub, DT_LEFT);
        fill(dc, g.field, pal().pill);
        let ink = if found.is_none() && typed && !waits { pal().warn } else { pal().text };
        text(dc, g.info, &count, font, ink, DT_LEFT);
        // the name found beside its count: the list's selection is drawn faint while the box has the focus; ✓: picked
        let s = |v: i32| v * dpi / 96;
        let rest = RECT { left: g.info.left + sz.cx + s(8), ..g.info };
        if !name.is_empty() && rest.left + s(24) < rest.right {
            let (name, ink) = if on { (format!("✓ {name}"), pal().text) } else { (name, pal().sub) };
            text(dc, rest, &name, font, ink, DT_LEFT);
        }
    });
}

pub(crate) extern "system" fn qf_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => qf_paint(h),
            WM_ERASEBKGND => return LRESULT(1),
            WM_CTLCOLOREDIT => return edit_colors(wp),
            WM_COMMAND if (wp.0 >> 16 & 0xffff) as u32 == EN_CHANGE => qf_run(0),
            WM_TIMER if wp.0 == TIMER_READ => qf_tick(h),
            WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)),
            WM_DESTROY => {
                // the box's name comes off out of the state borrow (the reader may call back in)
                let edit = qf(|s| s.edit);
                if !edit.0.is_null() {
                    a11y_clear(edit);
                }
                qf(|s| *s = Qf::default());
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hay(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| qf_hay(n, n)).collect()
    }

    fn pairs(names: &[String]) -> Vec<(String, String)> {
        names.iter().map(|n| (n.clone(), n.clone())).collect()
    }

    // The search over names all read
    fn quick_find(hay: &[String], query: &str, from: usize, dir: i32) -> Found {
        let mut n = Names { count: hay.len(), at: hay.len(), hay: hay.to_vec(), ..Names::default() };
        n.search(query);
        n.find(from, dir).unwrap()
    }

    // Names put in by parts of any size: what is told early is what the whole list gives.
    #[test]
    fn quick_find_by_parts() {
        let all: Vec<String> = (0..40).map(|k| if [3, 4, 17, 30].contains(&k) { format!("여권 {k}.jpg") } else { format!("{k}.txt") }).collect();
        for (part, query) in [1, 7, 16, 40].into_iter().flat_map(|p| [(p, "여권"), (p, "ㅇㄱ"), (p, "17"), (p, "없는"), (p, "")]) {
            for (from, dir) in (0..40).flat_map(|f| [(f, 0), (f, 1), (f, -1)]) {
                let whole = quick_find(&all, query, from, dir);
                let mut n = Names::default();
                n.resize(all.len());
                n.search(query);
                for got in all.chunks(part) {
                    n.put(pairs(got));
                    if let Some(f) = n.find(from, dir) {
                        assert_eq!(f.map(|f| (f.0, f.1)), whole.map(|f| (f.0, f.1)), "{query} {from} {dir} by {part}");
                    }
                }
                assert_eq!((n.done(), n.find(from, dir)), (true, Some(whole)));
            }
        }
        // told as soon as it is sure: forwards at the first match, backwards once all before the start is read
        let mut n = Names { count: 40, words: vec!["여권".into()], ..Names::default() };
        n.put(pairs(&all[..10]));
        assert_eq!((n.find(0, 0), n.find(4, 1), n.find(20, 0)), (Some(Some((3, 1, 2))), None, None));
        assert_eq!((n.find(10, -1), n.find(11, -1), n.find(3, -1)), (Some(Some((4, 2, 2))), None, None));
        // past the 10,000th
        let many: Vec<String> = (0..25_000).map(|k| format!("scan_{k:05}.pdf")).collect();
        let mut n = Names { count: many.len(), words: vec!["24999".into()], ..Names::default() };
        many.chunks(700).for_each(|got| n.put(pairs(got)));
        assert_eq!(n.find(0, 0), Some(Some((24_999, 1, 1))));
    }

    // Items made or deleted while the names are read: another pass, and the names end up those of the list.
    #[test]
    fn quick_find_list_changes() {
        let list = |r: std::ops::Range<i32>| r.map(|k| format!("a{k}")).collect::<Vec<_>>();
        let part = |n: &mut Names, now: &[String]| {
            n.resize(now.len());
            n.put(now.iter().skip(n.at).take(10).map(|s| (s.clone(), s.clone())).collect());
        };
        let renamed = [list(0..30), list(70..90)].concat();
        for now in [list(-1..50), list(5..50), list(0..12), list(0..90), renamed, Vec::new()] {
            for before in [2, 5] {
                let mut n = Names::default();
                n.search("a");
                (0..before).for_each(|_| part(&mut n, &list(0..50)));
                assert_eq!(n.stale(), before == 5);
                (0..20).for_each(|_| part(&mut n, &now));
                assert!(n.done() && n.parse == now && n.disp == now && n.hay == now && n.hits.iter().copied().eq(0..now.len()));
            }
        }
        // one more item at every part: still read on to its end, the matches read so far kept
        let mut n = Names::default();
        n.search("a30");
        (0..8).for_each(|k| part(&mut n, &list(0..50 + k)));
        assert_eq!((n.done(), n.find(0, 0)), (false, Some(Some((30, 1, 1)))));
    }

    // The item found while names are read again: by its name, where it is now
    #[test]
    fn quick_find_keeps_the_item() {
        let mut s = Qf { start: 45, ..Qf::default() };
        let mut now: Vec<String> = (0..50).map(|k| format!("a{k}")).collect();
        s.names.resize(50);
        s.names.search("a4");
        s.names.put(pairs(&now[..20]));
        assert_eq!(s.look(0), None); // the start isn't read yet
        s.names.put(pairs(&now[20..]));
        assert_eq!(s.look(0), Some(Some((45, 7, 11))));
        s.cur = Some((45, "a45".into()));
        s.set_found(Some((45, 7, 11)));
        now.insert(0, "a".into());
        s.names.resize(51);
        s.names.put(pairs(&now[..20]));
        s.settle();
        assert_eq!((s.look(1), s.found, s.name.as_str()), (None, Some((45, 7, 11)), "a45"));
        s.names.put(pairs(&now[20..]));
        s.settle();
        assert_eq!((s.found, s.shown(), s.name.as_str()), (Some((46, 7, 11)), Some(46), "a45"));
    }

    // "No match", then the shell fills the list up more: looked for again, not left at that
    #[test]
    fn quick_find_none_then_more() {
        let mut s = Qf::default();
        s.resize(1);
        s.names.search("b");
        s.names.put(pairs(&["a".into()]));
        assert_eq!(s.look(0), Some(None));
        s.resize(1); // nothing new
        assert_eq!((s.none(), s.want), (true, None));
        s.resize(2);
        assert_eq!((s.none(), s.want, s.look(0)), (false, Some(0), None));
        s.names.put(pairs(&["a".into(), "b".into()]));
        assert_eq!(s.look(0), Some(Some((1, 1, 1))));
    }

    #[test]
    fn quick_find_matches() {
        let h = hay(&["IMG_2024_0815_여권.jpg", "2023_결산_최종.xlsx", "Notes.txt", "여권 사본.pdf", "Report FINAL.docx"]);
        // part of a name, anywhere in it; any case; Korean as typed
        assert_eq!(quick_find(&h, "여권", 0, 0), Some((0, 1, 2)));
        assert_eq!(quick_find(&h, "최종", 0, 0), Some((1, 1, 1)));
        assert_eq!(quick_find(&h, "final", 0, 0), Some((4, 1, 1)));
        assert_eq!(quick_find(&h, "NOTES", 0, 0), Some((2, 1, 1)));
        // every word typed, in any order
        assert_eq!(quick_find(&h, "사본 여권", 0, 0), Some((3, 1, 1)));
        assert_eq!(quick_find(&h, "여권 xlsx", 0, 0), None);
        // from the focused item on (itself included), wrapping past the end
        assert_eq!(quick_find(&h, "여권", 3, 0), Some((3, 2, 2)));
        assert_eq!(quick_find(&h, "여권", 4, 0), Some((0, 1, 2)));
        // next / previous, wrapping both ways; one match steps to itself
        assert_eq!(quick_find(&h, "여권", 0, 1), Some((3, 2, 2)));
        assert_eq!(quick_find(&h, "여권", 3, 1), Some((0, 1, 2)));
        assert_eq!(quick_find(&h, "여권", 3, -1), Some((0, 1, 2)));
        assert_eq!(quick_find(&h, "여권", 0, -1), Some((3, 2, 2)));
        assert_eq!(quick_find(&h, "최종", 1, 1), Some((1, 1, 1)));
        // nothing typed or only blanks: no search; no match: None
        assert_eq!(quick_find(&h, "", 0, 0), None);
        assert_eq!(quick_find(&h, "   ", 0, 1), None);
        assert_eq!(quick_find(&h, "zzz", 0, 0), None);
        assert_eq!(quick_find(&[], "a", 0, 0), None);
    }

    #[test]
    fn korean_initials() {
        for (name, word) in [
            ("분기보고서.hwp", "ㅂㄱㅅ"),
            ("분기보고서.hwp", "ㅂㄱㅂㄱㅅ"),
            ("보고서", "보ㄱㅅ"), // mixed, as pasted
            ("보고서", "ㅂㄱ서"),
            ("감사.txt", "ㄳ"), // the input method joined ㄱ, ㅅ
            ("검색", "ㄳ"),
            ("img_2024_여권.jpg", "ㅇㄱ"),
            ("img_2024_여권.jpg", "4_ㅇㄱ.jpg"),
            ("ㅋㅋ.txt", "ㅋㅋ"), // the letters themselves
            ("ㄳ.txt", "ㄳ"),
            ("힣", "ㅎ"),
            ("꿈", "ㄲ"),
        ] {
            assert!(name_has(name, word), "{word} in {name}");
        }
        for (name, word) in [
            ("보고서", "ㅂㅅ"), // in a row only
            ("보고", "ㅂㄱㅅ"),
            ("보 고서", "ㅂㄱ"),
            ("꿈", "ㄱ"), // a double consonant is its own
            ("감", "ㄲ"),
            ("아이", "ㅏ"), // vowels and Latin letters: as typed only
            ("보고서", "bgs"),
            ("보고서", "보가"),
        ] {
            assert!(!name_has(name, word), "{word} in {name}");
        }
        for (joined, two) in JOINED {
            assert!(two.chars().count() == 2 && two.chars().all(|c| INITIALS.contains(c)) && !INITIALS.contains(joined));
        }
        let h = hay(&["여권 사본.pdf", "보고서 최종.hwp", "보고서.hwp"]);
        assert_eq!(quick_find(&h, "ㅂㄱㅅ", 0, 0), Some((1, 1, 2)));
        assert_eq!(quick_find(&h, "ㅊㅈ ㅂㄱㅅ", 0, 0), Some((1, 1, 1)));
        assert_eq!(quick_find(&h, "ㅎㅎ", 0, 0), None);
    }

    #[test]
    fn other_keyboard_mode() {
        for (typed, meant) in [
            ("ㅔㅁㄴㅅㄷ", "paste"),
            ("채ㅔㅛ", "copy"),
            ("ㅔㅁㄴㅅㄷ 2", "paste 2"),
            ("ㄳ", "rt"), // joined by the input method
            ("ㅘㅢ", "hkml"),
            ("닭", "ekfr"),
            ("꺠ㅆ", "rot"), // Shift or not, lower case
            ("나", "sk"),    // two keys
            ("ekscnrzl", "단축키"),
            ("wndqhr", "중복"),
            ("qhrhtj", "보고서"), // ㄱ goes on to the next syllable
            ("ekfr", "닭"),
            ("ekfrdl", "닭이"),
            ("ekfrl", "달기"), // of two, only the second goes on
            ("dhkseho", "완돼"),
            ("dmltk", "의사"),
            ("Rhc", "꽃"),
            ("dOQk", "얘빠"),
            ("dlTek", "있다"),
            ("DKSSUD", "안녕"), // a capital is Shift only where that types another letter
            ("2024 rufrhk.hwp", "2024 결과.ㅗ제"),
            ("rt", "ㄱㅅ"),
        ] {
            assert_eq!(other_keys(typed).as_deref(), Some(meant), "{typed}");
        }
        for typed in ["", "  ", "ㅁ", "a", "a 1", "2024", "-_."] {
            assert_eq!(other_keys(typed), None, "{typed}");
        }
        // every syllable there and back
        for c in '가'..='힣' {
            assert_eq!(korean_typed(&korean_keys(c)), c.to_string());
        }
    }

    #[test]
    fn filter_initials() {
        for (typed, name, want) in [
            ("ㅂㄱㅅ", "분기보고서.HWP", true),
            ("*.pdf; ㅂㄱㅅ", "보고서.hwp", true),
            ("IMGㅇㄱ", "img여권.jpg", true),
            ("ㅂㄱㅅ", "사진.jpg", false),
            ("ㅂㄱㅅ*", "보고서.hwp", false), // a pattern typed as one
            ("ㅂ?ㅅ", "보고서.hwp", false),
            ("보고", "보고서.hwp", false), // no initials: PathMatchSpec alone decides
            ("*.pdf", "a.pdf", false),
        ] {
            assert_eq!(spec_initials(&filter_spec(typed), name), want, "{typed} / {name}");
        }
    }

    // The letters the file list marks for a filter as typed
    #[test]
    fn filter_marks() {
        for (typed, words) in [
            ("견적", &["견적"][..]),
            ("IMG; 여권 ;*.pdf", &["img", "여권"]),
            ("*견적*", &["견적"]),
            ("*.pdf", &[]),
            ("견?적", &[]),
            ("견*적", &[]),
            ("*;**;***", &[]),
            ("", &[]),
            ("견적;!초안", &["견적"]), // a word left out marks nothing
            ("!초안", &[]),
        ] {
            assert_eq!(filter_words(&filter_spec(typed)), words, "{typed}");
        }
        for (typed, name, hits) in [
            ("img", "IMG_1_img.jpg", &["IMG", "img"][..]),
            ("견적", "2024 견적서.xlsx", &["견적"]),
            ("견적;적서", "견적서", &["견적서"]), // overlapping: one chip
            ("ㄱㅈ", "2024 견적서 가짜 공지", &["견적", "공지"]),
            ("ㄳ", "감사.txt", &["감사"]),
            ("IMGㅇㄱ", "a IMG여권.jpg", &["IMG여권"]),
            ("ㅋㅋ", "ㅋㅋ 크크", &["ㅋㅋ"]), // as typed comes first
            ("ㅋㅋ", "크크크", &["크크크"]),
            ("견적", "사진", &[]),
            ("*.jpg", "a.jpg", &[]),
        ] {
            let spans = filter_spans(name, &filter_words(&filter_spec(typed)));
            assert_eq!(spans.into_iter().map(|(a, b)| &name[a..b]).collect::<Vec<_>>(), hits, "{typed} / {name}");
        }
    }

    #[test]
    fn address_jump_initials() {
        let v = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (recent, favs) = (v(&[r"D:\보고서", r"D:\내 ㅂㄱㅅ"]), v(&[r"D:\ㅂㄱㅅ"]));
        // the name as typed comes before its initials, however recent
        assert_eq!(jump_pick("ㅂㄱㅅ", &recent, &favs, ""), Some(r"D:\ㅂㄱㅅ"));
        assert_eq!(jump_pick("ㅂㄱㅅ", &recent, &[], ""), Some(r"D:\내 ㅂㄱㅅ"));
        assert_eq!(jump_pick("ㅂㄱㅅ", &recent[..1], &[], ""), Some(r"D:\보고서"));
        assert_eq!(jump_pick("ㅅㅈ", &recent, &favs, ""), None);
    }

    #[test]
    fn quick_find_hidden_extensions() {
        // extensions hidden: the parsing name still finds "pdf"; a GUID parsing name never matches
        let h = [qf_hay("Contract", "Contract.pdf"), qf_hay("This PC", "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), qf_hay("Recycle", "{645FF040}")];
        assert_eq!(quick_find(&h, "pdf", 0, 0), Some((0, 1, 1)));
        assert_eq!(quick_find(&h, "contract", 0, 0), Some((0, 1, 1)));
        assert_eq!(quick_find(&h, "20d0", 0, 0), None);
        assert_eq!(quick_find(&h, "645", 0, 0), None);
        assert_eq!(qf_hay("a.txt", "a.txt"), "a.txt");
    }

    // 보고서 and café as a Mac stores them, against the same typed on a keyboard, and the other way round
    #[test]
    fn mac_names() {
        let (bogo, cafe) = ("\u{1107}\u{1169}\u{1100}\u{1169}\u{1109}\u{1165}", "cafe\u{301}");
        let (bogo_f, cafe_f) = (format!("{bogo}.hwp"), format!("{cafe}.TXT"));
        let h = hay(&["a.txt", &bogo_f, &cafe_f, "보고서.pdf", "CAF\u{C9}.md"]);
        assert_eq!(quick_find(&h, "보고서", 0, 0), Some((1, 1, 2)));
        assert_eq!(quick_find(&h, "ㅂㄱㅅ hwp", 0, 0), Some((1, 1, 1)));
        assert_eq!(quick_find(&h, "caf\u{E9}", 0, 0), Some((2, 1, 2)));
        assert_eq!(quick_find(&h, bogo, 0, 0), Some((1, 1, 2)));
        assert_eq!(quick_find(&h, cafe, 0, 0), Some((2, 1, 2)));
        assert_eq!(quick_find(&h, "보고사", 0, 0), None);
        // extensions hidden: the parsing name is joined too
        assert_eq!(qf_hay(bogo, &bogo_f), "보고서\n보고서.hwp");
        assert!(spec_initials(&filter_spec("ㅂㄱㅅ"), &bogo_f) && !spec_initials(&filter_spec("ㅅㅈ"), &bogo_f));
        // lower-casing İ makes a combining mark: both sides still come out the same
        assert_eq!(quick_find(&hay(&["\u{130}stanbul.txt"]), "\u{130}stan", 0, 0), Some((0, 1, 1)));
    }

    #[test]
    fn quick_find_count() {
        assert_eq!(qf_count(Some((7, 3, 12)), true, false, false), "3/12");
        assert_eq!(qf_count(None, true, false, false), "No match");
        assert_eq!(qf_count(None, true, false, true), "없음");
        assert_eq!(qf_count(None, false, false, true), "");
        assert_eq!(qf_count(Some((7, 3, 12)), true, true, true), "3/12+"); // names still being read
        assert_eq!([false, true].map(|ko| qf_waiting(4_000, 10_000, false, ko)), ["Searching… 40%", "찾는 중… 40%"]);
        assert_eq!(qf_picked(Some(12), qf_waiting(9, 10, true, true)), "✓ 12 · … 90%");
        // the field keeps 90 DIP and the count room in a narrow pane; never wider than the box
        for picking in [false, true] {
            let g = qf_geo(40, 16, 96, 300, picking);
            assert!(g.field.right - g.field.left >= 90 && g.info.right <= 300 && g.info.left > g.field.right);
        }
        // picking: more room for the name in a narrow box, a wide one stays as it was
        let info = |w, picking| qf_geo(40, 16, 96, w, picking).info.left;
        assert!(info(300, true) < info(300, false) && info(460, true) == info(460, false));
    }

    #[test]
    fn quick_find_picks() {
        let count = |picks, found, typed, ko| qf_picked(picks, qf_count(found, typed, false, ko));
        for ko in [false, true] {
            assert_eq!(count(None, Some((7, 2, 5)), true, ko), "2/5"); // before the first pick
            assert_eq!(count(Some(3), Some((7, 2, 5)), true, ko), "✓ 3 · 2/5");
            assert_eq!(count(Some(3), None, false, ko), "✓ 3");
            assert_eq!(count(None, None, false, ko), "");
        }
        assert_eq!(count(Some(0), None, true, false), "✓ 0 · No match");
        assert_eq!(count(Some(2), None, true, true), "✓ 2 · 없음");
        // what was selected on opening comes back with the first pick, unless it was only the focused item
        let (a, b) = ((0, "a".to_string()), (1, "b".to_string()));
        assert!(!keep_sel(&[], Some(&a)) && !keep_sel(&[], None));
        assert!(!keep_sel(&[a.clone()], Some(&a)));
        assert!(keep_sel(&[b.clone()], Some(&a)) && keep_sel(&[b.clone()], None));
        assert!(keep_sel(&[a.clone(), b], Some(&a)));
        // selected items known by name alone: the focused one is still told apart
        assert!(!keep_sel(&[sel_named("a".into(), Some(&a))], Some(&a)));
        assert!(keep_sel(&[sel_named("b".into(), Some(&a))], Some(&a)) && keep_sel(&[sel_named("a".into(), None)], None));
    }

    #[test]
    fn quick_find_range() {
        let list: Vec<i32> = (0..6).collect();
        assert_eq!(qf_span(&list, Some(1), 4), Some(&[1, 2, 3, 4][..]));
        assert_eq!(qf_span(&list, Some(4), 1), Some(&[1, 2, 3, 4][..])); // upwards
        assert_eq!(qf_span(&list, Some(2), 2), Some(&[2][..]));
        assert_eq!(qf_span(&list, None, 2), Some(&[0, 1, 2][..])); // no focus on opening: from the first item
        // grouped: the places shown, not the numbers between; 1 and 3 are in a collapsed group
        let grouped = [5, 0, 4, 2];
        assert_eq!(qf_span(&grouped, Some(0), 2), Some(&[0, 4, 2][..]));
        assert_eq!(qf_span(&grouped, Some(2), 5), Some(&grouped[..]));
        assert_eq!(qf_span(&grouped, None, 4), Some(&[5, 0, 4][..]));
        assert_eq!((qf_span(&grouped, Some(1), 2), qf_span(&grouped, Some(0), 3), qf_span(&[], None, 0)), (None, None, None));
        // the start after the names are read again: in its place (of two alike, that one), moved, gone
        let now = ["a", "b", "a", "c"].map(String::from);
        assert_eq!((still_at(&now, 2, "a"), still_at(&now, 1, "c"), still_at(&now, 9, "b"), still_at(&now, 1, "x")), (Some(2), Some(3), Some(1), None));
        let note = |ko, n| qf_span_note(ko, "IMG_0412.jpg", "IMG_0587.jpg", n);
        assert_eq!(note(true, 176), "IMG_0412.jpg ~ IMG_0587.jpg · 176개 선택");
        assert_eq!(note(false, 176), "IMG_0412.jpg ~ IMG_0587.jpg · 176 selected");
        assert_eq!((note(true, 1), note(false, 1)), ("IMG_0412.jpg · 1개 선택".into(), "IMG_0412.jpg · 1 selected".into()));
    }
}
