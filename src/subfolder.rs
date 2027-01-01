use crate::*;
use std::collections::VecDeque;
use std::os::windows::fs::MetadataExt;
use std::sync::atomic::AtomicU64;
use windows::Win32::UI::Controls::{EM_SETCUEBANNER, MEASUREITEMSTRUCT};

// ---------- Ctrl+Shift+G: go to a folder any number of levels below this one by part of its name ----------
// Total Commander's and Far's Alt+F10 (find a folder in the tree), fzf's Alt+C. One worker walks the pane's folder,
// nearest levels first, from the folder listings alone (no file opened) and only gathers paths; typing filters what
// it has, so no key reads the disk. The list is kept in memory as the popup closes: opened again in the same folder it
// is there at once, and the worker looks again behind it (Everything, VS Code's quick open). The popup, its worker's generations and its lock are Alt+F7's (grep.rs).
// F5 / F6 (Total Commander's copy / move) send the pane's selection to the folder picked; the pane stays where it is.

const SF_EDIT: i32 = 1;
const SF_LIST: i32 = 2;
const TIMER_START: usize = 1; // on the popup: a wait for a stuck worker
const TIMER_POLL: usize = 2; // on the popup: the folders found since the last look
const SF_DIRS_MAX: usize = 50_000;
const SF_SHOWN: usize = 200;
const SF_SEEN_MAX: usize = 4; // folders whose list is kept, SF_DIRS_MAX found in all
const SF_STUCK_MAX: usize = 2; // workers left hanging on a dead share before a new one waits for them

/// A folder found: its path under the pane's folder, and that path as it is compared (find_key).
struct SfDir { rel: String, key: String }

/// Again: as Run, over the list kept from last time. Capped: stopped at SF_DIRS_MAX. Wait: earlier workers still hang,
/// this one starts once one lets go.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum SfState { #[default] Run, Again, Done, Capped, Wait }

/// What the worker leaves for the popup: `new` is taken at each look; `n` counts every folder, `unread` the ones not
/// read (to their end), `top` that the pane's folder itself is one of them.
#[derive(Default)]
struct Job { gen: u64, new: Vec<SfDir>, n: usize, unread: usize, top: bool, end: Option<SfState> }

static SF_JOB: Mutex<Job> = Mutex::new(Job { gen: 0, new: Vec::new(), n: 0, unread: 0, top: false, end: None });
static SF_GEN: AtomicU64 = AtomicU64::new(0);
static SF_LIVE: AtomicUsize = AtomicUsize::new(0);

fn job<R>(f: impl FnOnce(&mut Job) -> R) -> R { f(&mut SF_JOB.lock().unwrap_or_else(|e| e.into_inner())) }

/// (parent, own name) of a path under the pane's folder; the parent is "" right in it.
fn sf_split(rel: &str) -> (&str, &str) { rel.rsplit_once('\\').unwrap_or(("", rel)) }

/// The words typed; `clients\invoice` is two, as no name has a '\'.
fn sf_words(q: &str) -> Vec<String> {
    q.split(|c: char| c.is_whitespace() || c == '\\' || c == '/').filter(|w| !w.is_empty()).map(find_key).collect()
}

/// The folders typing keeps, and how many match in all: every word is in the path, and one at least in the folder's
/// own name (or everything under a match would follow it). Names starting with a word first, then as found: nearest first.
fn sf_filter(dirs: &[SfDir], words: &[String]) -> (Vec<usize>, usize) {
    let own = |k: usize| sf_split(&dirs[k].key).1;
    let hit = |&k: &usize| words.iter().all(|w| name_has(&dirs[k].key, w)) && words.iter().any(|w| name_has(own(k), w));
    let starts = |&k: &usize| filter_spans(own(k), words).first().is_some_and(|s| s.0 == 0);
    let (mut shown, rest): (Vec<usize>, Vec<usize>) = (0..dirs.len()).filter(hit).partition(starts);
    shown.extend(rest);
    let found = shown.len();
    shown.truncate(SF_SHOWN);
    (shown, found)
}

/// The row to pick: the folder ↑/↓ went to, wherever folders found since have put it (past the last row shown: in its
/// place), else the first.
fn sf_row(shown: &mut [usize], picked: Option<usize>) -> Option<usize> {
    let Some(p) = picked else { return (!shown.is_empty()).then_some(0) };
    shown.iter().position(|&k| k == p).or_else(|| {
        *shown.last_mut()? = p;
        Some(shown.len() - 1)
    })
}

/// A list kept from an earlier popup; `unread`: the folders its last look to the end couldn't read (MAX: none yet).
struct Seen { root: String, hidden: bool, dirs: Vec<SfDir>, unread: usize }

/// The list kept for this folder, taken out: there is one popup, and it puts the list back as it closes (seen_put).
fn seen_take(mem: &mut Vec<Seen>, root: &str, hidden: bool) -> Option<Seen> {
    let k = mem.iter().position(|m| m.hidden == hidden && same_dir(&m.root, root))?;
    Some(mem.remove(k))
}

/// Keeps a list, the newest first; the oldest go past SF_SEEN_MAX lists or `max` folders in all.
fn seen_put(mem: &mut Vec<Seen>, s: Seen, max: usize) {
    if s.dirs.is_empty() { return; }
    mem.insert(0, s);
    mem.truncate(SF_SEEN_MAX);
    let mut n = 0;
    mem.retain(|m| {
        n += m.dirs.len();
        n <= max
    });
}

/// The places in `dirs` in the order of their paths, for sf_join to look one up.
fn sf_index(dirs: &[SfDir]) -> Vec<usize> {
    let mut v: Vec<usize> = (0..dirs.len()).collect();
    v.sort_unstable_by(|&a, &b| dirs[a].rel.cmp(&dirs[b].rel));
    v
}

/// Folders the worker found join the list: one of last time's (`old`, their sf_index) keeps its place, the others go
/// behind. `fresh`: the places of all this look found, in its order.
fn sf_join(dirs: &mut Vec<SfDir>, old: &[usize], fresh: &mut Vec<usize>, new: Vec<SfDir>) {
    for d in new {
        let at = old.binary_search_by(|&k| dirs[k].rel.cmp(&d.rel));
        fresh.push(match at {
            Ok(p) => old[p],
            Err(_) => {
                dirs.push(d);
                dirs.len() - 1
            }
        });
    }
}

/// Whether a look that ended can replace last time's list. Not one cut short: at the limit, the pane's folder itself
/// unread, or more folders unread than last time (a share that went away meanwhile).
fn sf_whole(end: SfState, top: bool, unread: usize, last: usize) -> bool { end == SfState::Done && !top && unread <= last }

/// The list becomes what this look found, in its order; `keep`: then the others too, `max` in all. Returns the picked
/// folder's new place, None: gone.
fn sf_settle(dirs: &mut Vec<SfDir>, fresh: &[usize], keep: bool, picked: Option<usize>, max: usize) -> Option<usize> {
    let mut met = vec![false; dirs.len()];
    let rest = 0..if keep { dirs.len() } else { 0 };
    let order: Vec<usize> = fresh.iter().copied().chain(rest).filter(|&k| !std::mem::replace(&mut met[k], true)).take(max).collect();
    let mut all: Vec<Option<SfDir>> = std::mem::take(dirs).into_iter().map(Some).collect();
    *dirs = order.iter().filter_map(|&k| all[k].take()).collect();
    order.iter().position(|&k| Some(k) == picked)
}

// Every folder under `root`, a level at a time. is_dir is false for junctions and links: never followed (a loop, or
// another drive's tree). Hidden ones as the panes show them, hidden+system ($RECYCLE.BIN …) never, as in Explorer.
fn sf_walk(root: PathBuf, hidden: bool, gen: u64, max: usize) {
    let mut queue = VecDeque::from([String::new()]);
    while let Some(at) = queue.pop_front() {
        if SF_GEN.load(Ordering::Relaxed) != gen { return; }
        let mut cut = false;
        match std::fs::read_dir(root.join(&at)) {
            Err(_) => cut = true,
            Ok(rd) => for e in until_err(rd, &mut cut) {
                if SF_GEN.load(Ordering::Relaxed) != gen { return; } // the popup closed
                let (Ok(t), Ok(m)) = (e.file_type(), e.metadata()) else { continue };
                let (name, attr) = (e.file_name().to_string_lossy().into_owned(), m.file_attributes());
                if !t.is_dir() || name == ".git" || attr & 0x6 == 0x6 || (attr & 0x2 != 0 && !hidden) { continue; }
                let rel = if at.is_empty() { name } else { format!("{at}\\{name}") };
                let dir = SfDir { key: find_key(&rel), rel: rel.clone() };
                let go = job(|j| {
                    if j.gen != gen { return false; }
                    if j.n >= max {
                        j.end = Some(SfState::Capped);
                        return false;
                    }
                    j.new.push(dir);
                    j.n += 1;
                    true
                });
                if !go { return; }
                queue.push_back(rel);
            },
        }
        if cut {
            job(|j| if j.gen == gen {
                j.unread += 1;
                j.top |= at.is_empty();
            });
        }
    }
    job(|j| if j.gen == gen { j.end = Some(SfState::Done) });
}

/// The line under the rows. `n`: the folders so far (Again: last time's). `found`: how many match what is typed (None: nothing typed).
fn sf_status(st: SfState, n: usize, unread: usize, found: Option<usize>, ko: bool) -> String {
    let d = |v: usize| group_digits(v as u64);
    let mut v = vec![match (st, ko) {
        (SfState::Run, false) => format!("Looking… {} folders so far", d(n)),
        (SfState::Run, true) => format!("찾는 중… 지금까지 폴더 {}개", d(n)),
        (SfState::Again, false) => format!("{} folder{} from last time · checking again…", d(n), if n == 1 { "" } else { "s" }),
        (SfState::Again, true) => format!("지난번 목록 {}개 · 새로 확인하는 중…", d(n)),
        (SfState::Done, false) => format!("{} folder{} below this one", d(n), if n == 1 { "" } else { "s" }),
        (SfState::Done, true) => format!("하위 폴더 {}개", d(n)),
        (SfState::Capped, false) => format!("Stopped at the limit ({} folders)", d(n)),
        (SfState::Capped, true) => format!("상한에서 멈춤 (폴더 {}개)", d(n)),
        (SfState::Wait, false) => return "An earlier look isn't responding yet (a slow share?) — waiting".into(),
        (SfState::Wait, true) => return "이전 찾기가 아직 응답 없음 (느린 공유 폴더?) — 기다리는 중".into(),
    }];
    v.extend(found.map(|f| if ko { format!("{}개 찾음", d(f)) } else { format!("{} found", d(f)) }));
    v.extend(found.filter(|&f| f > SF_SHOWN).map(|_| if ko { format!("{SF_SHOWN}개만 표시") } else { format!("first {SF_SHOWN} shown") }));
    v.extend((unread > 0).then(|| if ko { format!("못 읽은 폴더 {}개", d(unread)) } else { format!("{} unreadable", d(unread)) }));
    v.join(" · ")
}

/// What F5 / F6 would send, at the right of that line; nothing selected: nothing.
fn sf_hint(sel: usize, ko: bool) -> String {
    let n = group_digits(sel as u64);
    match (sel, ko) {
        (0, _) => String::new(),
        (_, false) => format!("{n} selected: F5 copy · F6 move"),
        (_, true) => format!("선택 {n}개: F5 복사 · F6 이동"),
    }
}

/// F5 copies (false), F6 moves (true), without Ctrl, Shift or Alt; None: another key.
fn sf_sends(k: VIRTUAL_KEY, mods: bool) -> Option<bool> {
    (!mods && (k == VK_F5 || k == VK_F6)).then_some(k == VK_F6)
}

/// A row as one line, for screen readers: "Invoices · Clients\2025".
fn sf_line(rel: &str) -> String {
    match sf_split(rel) {
        ("", name) => name.into(),
        (parent, name) => format!("{name} · {parent}"),
    }
}

// the popup; `dirs` only grows until the look ends (sf_settle), so a place in it names a folder: `shown` the rows,
// `picked` where ↑/↓ went, `old` (sf_index) last time's while they are checked, `fresh` those this look found;
// `last` the folders the last look to the end couldn't read (MAX: none got there yet, so the first that does counts);
// `sel` how many items the pane had selected at the start, `why` F5 / F6 sent nothing (until the next input)
#[derive(Default)]
struct Sf { h: HWND, edit: HWND, list: HWND, prev: HWND, pane: usize, root: String, w: i32, gen: u64, hidden: bool, dirs: Vec<SfDir>, old: Vec<usize>, fresh: Vec<usize>, last: usize, words: Vec<String>, shown: Vec<usize>, found: usize, picked: Option<usize>, st: SfState, unread: usize, sel: usize, why: String }

impl Sf {
    fn status(&self, ko: bool) -> String {
        let n = if self.st == SfState::Again { self.old.len() } else { self.dirs.len() };
        sf_status(self.st, n, self.unread, (!self.words.is_empty()).then_some(self.found), ko)
    }
    fn running(&self) -> SfState { if self.old.is_empty() { SfState::Run } else { SfState::Again } }
    fn line(&self, row: usize) -> Option<String> { self.shown.get(row).map(|&k| sf_line(&self.dirs[k].rel)) }
}

thread_local! {
    static SF: RefCell<Sf> = RefCell::new(Sf::default());
    static SF_SEEN: RefCell<Vec<Seen>> = const { RefCell::new(Vec::new()) };
}
fn sf<R>(f: impl FnOnce(&mut Sf) -> R) -> R { SF.with(|s| f(&mut s.borrow_mut())) }
pub(crate) fn subfolder_hwnd() -> HWND { sf(|s| s.h) }

/// Ctrl+Shift+G: the popup over pane i, for the folders under its folder. Only a folder on a disk or a share, as Alt+F7.
pub(crate) unsafe fn open_subfolder(i: usize) {
    let open = sf(|s| s.edit);
    if !open.0.is_null() {
        _ = SetFocus(Some(open));
        return;
    }
    let (main, font, fh, dpi, root, pane) = app(|a| (a.main, a.font, a.fh, a.dpi, a.s.paths[i].clone(), a.panes[i].as_ref().map(|p| p.hwnd)));
    if !disk_folder(&root) {
        return warn(tr("Go to a subfolder: only in a folder on a disk or a network share", "하위 폴더 바로 가기: 디스크나 네트워크 공유의 폴더에서만 됩니다").into());
    }
    let s = |v: i32| v * dpi / 96;
    let (mut cr, mut pr) = (RECT::default(), RECT::default());
    _ = GetClientRect(main, &mut cr);
    _ = GetWindowRect(pane.unwrap_or(main), &mut pr);
    let (g, _) = gr_geo(fh, dpi, s(680).min(cr.right - s(32)).max(s(320)));
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    _ = GetMonitorInfoW(MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST), &mut mi);
    let (x, y) = ((pr.left + pr.right - g.w) / 2, pr.top + s(36)); // over the pane it looks in
    let at = fit(RECT { left: x, top: y, right: x + g.w, bottom: y + g.h }, mi.rcWork);
    let sel = if stale(i) { 0 } else { view_of::<IFolderView2>(i).and_then(|fv| fv.ItemCount(SVGIO_SELECTION).ok()).unwrap_or(0).max(0) as usize };
    let prev = GetFocus();
    let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, w!("GridsSubfolder"), w!(""), WS_POPUP | WS_CLIPCHILDREN, at.left, at.top, at.right - at.left, at.bottom - at.top, Some(main), None, None, None) else { return };
    popup_chrome(h);
    let cue = HSTRING::from(format!("{}  ({})", tr("Part of a subfolder's name, any level down", "하위 폴더 이름 일부 (몇 단계 아래든)"), short_name(&root)));
    let hidden = hidden();
    let (dirs, last) = SF_SEEN.with(|m| seen_take(&mut m.borrow_mut(), &root, hidden)).map_or((Vec::new(), usize::MAX), |s| (s.dirs, s.unread));
    sf(|x| *x = Sf { h, prev, pane: i, root, w: g.w, sel, hidden, old: sf_index(&dirs), dirs, last, ..Sf::default() });
    let edit = child(h, w!("EDIT"), w!(""), ES_AUTOHSCROLL as u32, WINDOW_EX_STYLE(0), SF_EDIT, font);
    _ = MoveWindow(edit, g.edit.left, g.edit.top, g.edit.right - g.edit.left, g.edit.bottom - g.edit.top, false);
    SendMessageW(edit, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(cue.as_ptr() as isize)));
    // the hint in its name too, drawn or not: F6 elsewhere in Grids moves the focus, here it moves files
    let name = tr("Go to a subfolder (Ctrl+Shift+G)", "하위 폴더 바로 가기 (Ctrl+Shift+G)");
    let hint = sf_hint(sel, KO.load(Ordering::Relaxed));
    a11y_name(edit, Some(&if hint.is_empty() { name.to_string() } else { format!("{name} · {hint}") }));
    let lb = (LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32 | WS_VSCROLL.0;
    let list = child(h, w!("LISTBOX"), w!(""), lb, WINDOW_EX_STYLE(0), SF_LIST, font);
    _ = SetWindowSubclass(list, Some(sw_list_proc), 1, 0); // a click on a row: WM_SW_PICK, beside them: WM_SW_REFOCUS
    _ = MoveWindow(list, g.list.left, g.list.top, g.list.right - g.list.left, g.list.bottom - g.list.top, false);
    if DARK_ON.load(Ordering::Relaxed) { _ = SetWindowTheme(list, w!("DarkMode_Explorer"), PCWSTR::null()); }
    a11y_name(list, Some(tr("Subfolders with that name", "그 이름의 하위 폴더")));
    _ = ShowWindow(list, SW_HIDE);
    sf(|x| (x.edit, x.list) = (edit, list));
    _ = ShowWindow(h, SW_SHOW);
    _ = SetFocus(Some(edit));
    sf_start();
}

// The worker, once per popup; while too many earlier ones hang, tried again until one lets go.
unsafe fn sf_start() {
    let (h, root, hidden) = sf(|s| (s.h, s.root.clone(), s.hidden));
    if h.0.is_null() { return; }
    _ = KillTimer(Some(h), TIMER_START);
    let wait = SF_LIVE.load(Ordering::Relaxed) > SF_STUCK_MAX;
    sf(|s| s.st = if wait { SfState::Wait } else { s.running() });
    _ = InvalidateRect(Some(h), None, false);
    if wait {
        SetTimer(Some(h), TIMER_START, 500, None);
        return;
    }
    let gen = SF_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    job(|j| *j = Job { gen, ..Job::default() });
    sf(|s| s.gen = gen);
    SF_LIVE.fetch_add(1, Ordering::Relaxed);
    let spawned = std::thread::Builder::new().name("grids-subfolder".into()).spawn(move || {
        sf_walk(PathBuf::from(root), hidden, gen, SF_DIRS_MAX);
        SF_LIVE.fetch_sub(1, Ordering::Relaxed);
    });
    if spawned.is_err() {
        SF_LIVE.fetch_sub(1, Ordering::Relaxed);
        job(|j| (j.unread, j.top, j.end) = (1, true, Some(SfState::Done))); // nothing was read
    }
    SetTimer(Some(h), TIMER_POLL, 150, None);
}

// TIMER_POLL: the folders found since the last look join the list; at the end last time's folders that are gone leave
// it, and the count is read out (with the row now picked, if the one picked is gone).
unsafe fn sf_poll() {
    let (h, gen) = sf(|s| (s.h, s.gen));
    let Some((new, unread, top, end)) = job(|j| (j.gen == gen).then(|| (std::mem::take(&mut j.new), j.unread, j.top, j.end))) else { return };
    let (swapped, gone) = sf(|s| {
        sf_join(&mut s.dirs, &s.old, &mut s.fresh, new);
        (s.unread, s.st) = (unread, end.unwrap_or(s.running()));
        let Some(end) = end else { return (false, false) };
        let (had, keep) = (s.picked.is_some(), !sf_whole(end, top, unread, s.last));
        if end == SfState::Done && !top { s.last = unread; }
        if s.old.is_empty() { return (false, false); }
        s.picked = sf_settle(&mut s.dirs, &s.fresh, keep, s.picked, SF_DIRS_MAX);
        (s.old, s.fresh, s.shown) = Default::default();
        (true, had && s.picked.is_none())
    });
    sf_fill(false, swapped);
    if end.is_some() {
        _ = KillTimer(Some(h), TIMER_POLL);
        let ko = KO.load(Ordering::Relaxed);
        let say = |s: &Sf| s.line(0).filter(|_| gone).into_iter().chain([s.status(ko)]).collect::<Vec<_>>().join(" · ");
        if let Some(t) = sf(|s| (!s.words.is_empty()).then(|| say(s))) { say_only(&t); }
    }
}

// The rows for what is typed. typed: the text changed, so the first row is picked and read out; else only more folders
// came in, and the picked row and the scrolling stay where they are. swapped: the places in `dirs` are new ones, so
// the rows are filled again even if they look the same.
unsafe fn sf_fill(typed: bool, swapped: bool) {
    let (h, edit, list) = sf(|s| (s.h, s.edit, s.list));
    if list.0.is_null() { return; }
    let words = sf_words(&text_of(edit));
    let ko = KO.load(Ordering::Relaxed);
    let (row, lines, say) = sf(|s| {
        if typed {
            s.picked = None;
            s.why.clear();
        }
        let (mut shown, found) = sf_filter(&s.dirs, &words);
        let row = sf_row(&mut shown, s.picked);
        let same = !typed && !swapped && shown == s.shown;
        (s.words, s.shown, s.found) = (words, shown, found);
        let lines = (!same).then(|| (0..s.shown.len()).filter_map(|k| s.line(k)).collect::<Vec<_>>());
        let say = (typed && !s.words.is_empty()).then(|| s.line(0).into_iter().chain([s.status(ko)]).collect::<Vec<_>>().join(" · "));
        (row, lines, say)
    });
    if let Some(lines) = lines {
        let at = |m: u32| SendMessageW(list, m, None, None).0.max(0);
        let (top, old) = (at(LB_GETTOPINDEX), at(LB_GETCURSEL));
        SendMessageW(list, WM_SETREDRAW, Some(WPARAM(0)), None);
        SendMessageW(list, LB_RESETCONTENT, None, None);
        for t in &lines {
            let t = HSTRING::from(t.as_str());
            SendMessageW(list, LB_ADDSTRING, None, Some(LPARAM(t.as_ptr() as isize)));
        }
        if let Some(k) = row {
            SendMessageW(list, LB_SETCURSEL, Some(WPARAM(k)), None);
            if !typed { SendMessageW(list, LB_SETTOPINDEX, Some(WPARAM((top + k as isize - old).max(0) as usize)), None); }
        }
        SendMessageW(list, WM_SETREDRAW, Some(WPARAM(1)), None);
        _ = ShowWindow(list, if lines.is_empty() { SW_HIDE } else { SW_SHOWNA });
        _ = InvalidateRect(Some(list), None, true);
    }
    _ = InvalidateRect(Some(h), None, false);
    if let Some(t) = say { say_only(&t); }
}

unsafe fn sf_move(d: i32) {
    let (h, list) = sf(|s| (s.h, s.list));
    let cur = SendMessageW(list, LB_GETCURSEL, None, None).0;
    let Some(k) = ev_step(usize::try_from(cur).ok(), sf(|s| s.shown.len()), d) else { return };
    SendMessageW(list, LB_SETCURSEL, Some(WPARAM(k)), None);
    let line = sf(|s| {
        s.picked = s.shown.get(k).copied();
        s.why.clear();
        s.line(k)
    });
    _ = InvalidateRect(Some(h), None, false);
    if let Some(t) = line { say_only(&t); }
}

/// Keys in the popup: the list keys, Enter, F5 / F6, Esc and Ctrl+Shift+G (closes); the rest is typing, no pane
/// shortcut acts behind it. None: not the popup's key.
pub(crate) unsafe fn sf_key(m: &MSG) -> Option<bool> {
    let (h, edit, list) = sf(|s| (s.h, s.edit, s.list));
    if h.0.is_null() || !(m.hwnd == edit || m.hwnd == list || m.hwnd == h) { return None; }
    let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
    let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
    let rows = GR_ROWS as i32;
    let key = VIRTUAL_KEY(m.wParam.0 as u16);
    if let Some(mv) = sf_sends(key, ctrl || shift || alt) {
        app(|a| a.held = Some(key.0)); // its repeats must not refresh the list it goes to, nor move the focus on
        match usize::try_from(SendMessageW(list, LB_GETCURSEL, None, None).0) {
            Ok(k) => sf_send(k, mv),
            Err(_) => _ = MessageBeep(MB_ICONWARNING),
        }
        return Some(true);
    }
    match key {
        VK_ESCAPE => sf_close(true),
        VK_G if ctrl && shift && !alt => if m.lParam.0 & (1 << 30) == 0 { sf_close(true) }, // still held from opening it: nothing
        VK_RETURN if !alt => {
            app(|a| a.held = Some(VK_RETURN.0)); // its repeats must not open an item in the list it goes to
            match usize::try_from(SendMessageW(list, LB_GETCURSEL, None, None).0) {
                Ok(k) => sf_go(k, ctrl),
                Err(_) => _ = MessageBeep(MB_ICONWARNING),
            }
        }
        k @ (VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT) if !alt => sf_move(match k { VK_UP => -1, VK_DOWN => 1, VK_PRIOR => -rows, _ => rows }),
        VK_TAB => {}
        _ if m.hwnd != edit && !alt => _ = SetFocus(Some(edit)),
        _ => return Some(false),
    }
    Some(true)
}

// Esc, Ctrl+Shift+G: back where the user was (back: true). The worker stops with the window (WM_DESTROY).
unsafe fn sf_close(back: bool) {
    let (h, prev) = sf(|s| (s.h, s.prev));
    if h.0.is_null() { return; }
    _ = DestroyWindow(h);
    if back && !prev.0.is_null() && IsWindow(Some(prev)).as_bool() && IsWindowVisible(prev).as_bool() {
        _ = SetFocus(Some(prev));
    } else if back {
        focus_view(app(|a| a.s.active));
    }
}

// Enter / a click on row k: the folder opens in the pane it was looked for in, as one picked from the recent folders
// (gone since: its nearest parent, or why not on the status line). tab: in a new tab behind this one.
unsafe fn sf_go(k: usize, tab: bool) {
    let (to, i) = sf(|s| (s.shown.get(k).map(|&d| Path::new(&s.root).join(&s.dirs[d].rel).to_string_lossy().into_owned()), s.pane));
    sf_close(false);
    let Some(to) = to.filter(|_| i < app(|a| a.s.panes()) && app(|a| a.panes[i].is_some())) else {
        _ = MessageBeep(MB_ICONWARNING);
        return focus_view(app(|a| a.s.active));
    };
    set_active(i);
    let (how, off) = pick_intent(tab, false, false);
    open_folder_as(i, &to, how, off);
    focus_view(i);
}

// F5 / F6 on row k: the pane's whole selection goes to that folder as from the ⇄ menu (its queue, conflict window,
// Ctrl+Z, "Again" row) and the popup closes. Nothing sent: it stays open for another folder, with why at its bottom.
unsafe fn sf_send(k: usize, mv: bool) {
    let Some((to, i, root)) = sf(|s| s.shown.get(k).map(|&d| (Path::new(&s.root).join(&s.dirs[d].rel).to_string_lossy().into_owned(), s.pane, s.root.clone()))) else { return };
    let ko = KO.load(Ordering::Relaxed);
    // the pane may show another folder by now: its selection isn't the one meant
    let here = !stale(i) && app(|a| i < a.s.panes() && a.panes[i].is_some() && same_dir(&a.s.paths[i], &root));
    let why = if !here {
        fail_text(Fail::SendChanged, "", ko)
    } else {
        match pane_picked(i) {
            Err(why) => pick_text(&why).to_string(),
            Ok(srcs) => {
                if send_key_ok(&srcs, &to, mv) && send_elsewhere(srcs, &to, mv) { return sf_close(true); }
                fail_text(Fail::SendCant, "", ko)
            }
        }
    };
    _ = MessageBeep(MB_ICONWARNING);
    let h = sf(|s| {
        s.why = why.clone();
        s.h
    });
    _ = InvalidateRect(Some(h), None, false);
    say_only(&why);
}

unsafe fn sf_draw(d: &DRAWITEMSTRUCT) {
    let (dc, rc) = (d.hDC, d.rcItem);
    let Some((rel, words)) = sf(|s| s.shown.get(d.itemID as usize).map(|&k| (s.dirs[k].rel.clone(), s.words.clone()))) else { return fill(dc, rc, pal().card) };
    let (dpi, font, small, accent) = app(|a| (a.dpi, a.font, a.small_font, a.s.accent_now()));
    let s = |v: i32| v * dpi / 96;
    let sel = d.itemState.0 & ODS_SELECTED.0 != 0;
    let (bg, ink, sub) = match sel {
        true => (accent, on_color(accent), picked_sub(accent)),
        false => (pal().card, pal().text, pal().sub),
    };
    fill(dc, rc, bg);
    let it = (rc.top + rc.bottom - s(16)) / 2;
    let icon = RECT { left: rc.left + s(10), top: it, right: rc.left + s(26), bottom: it + s(16) };
    if let Some(l) = small_ilist().filter(|_| folder_icon() >= 0) { shell_icon(dc, &l, folder_icon(), icon); }
    let (parent, name) = sf_split(&rel);
    let (left, right) = (icon.right + s(6), rc.right - s(10));
    let name_r = RECT { left, right: (left + text_w(dc, name, font)).min(if parent.is_empty() { right } else { left + (right - left) * 3 / 5 }), ..rc };
    // what the words matched, letter for letter (ㅅㅈ: 송장), as text_hits marks only words as typed
    let marks = |t: &str| filter_spans(t, &words).into_iter().map(|(a, b)| t[a..b].to_string()).collect::<Vec<_>>();
    text_hits(dc, name_r, name, font, ink, DT_LEFT, &Hits { words: &marks(name), accent, sel, pad: s(4) });
    if !parent.is_empty() {
        let dir_r = RECT { left: (right - text_w(dc, parent, small)).max(name_r.right + s(12)), right, ..rc };
        text_hits(dc, dir_r, parent, small, sub, DT_LEFT | DT_PATH_ELLIPSIS, &Hits { words: &marks(parent), accent, sel, pad: s(4) });
    }
}

unsafe fn sf_paint(h: HWND) {
    let (dpi, fh, font, small, icon_font, accent) = app(|a| (a.dpi, a.fh, a.font, a.small_font, a.icon_font, a.s.accent_now()));
    let ko = KO.load(Ordering::Relaxed);
    let (w, st, typed, none) = sf(|s| (s.w, s.st, !s.words.is_empty(), s.shown.is_empty()));
    let (failed, line, hint) = sf(|s| (!s.why.is_empty(), if s.why.is_empty() { s.status(ko) } else { s.why.clone() }, sf_hint(s.sel, ko)));
    let (g, status) = gr_geo(fh, dpi, w);
    buffered(h, |dc, rc| {
        fill(dc, rc, pal().card);
        frame(dc, rc, 1, pal().line);
        fill(dc, g.field, pal().pill);
        frame(dc, g.field, 1, accent);
        text(dc, g.glass, ICON_SEARCH, icon_font, pal().sub, DT_CENTER);
        let empty = match st {
            _ if !typed => tr("Type part of a folder's name", "폴더 이름 일부를 입력하세요"),
            SfState::Run | SfState::Again => tr("Looking…", "찾는 중…"),
            SfState::Wait => "",
            _ => tr("No folder below this one has that name", "그런 이름의 하위 폴더가 없음"),
        };
        if none { text(dc, g.list, empty, font, pal().sub, DT_CENTER); }
        fill(dc, RECT { bottom: status.top + 1, ..status }, pal().line);
        let ink = if failed || matches!(st, SfState::Capped | SfState::Wait) { accent_ink(accent, pal().card, pal().text) } else { pal().sub };
        text(dc, status, &line, small, ink, DT_LEFT);
        // no room for both: the hint is the one left out
        if !hint.is_empty() && text_w(dc, &line, small) + 16 * dpi / 96 + text_w(dc, &hint, small) <= status.right - status.left {
            text(dc, status, &hint, small, pal().sub, DT_RIGHT);
        }
    });
}

pub(crate) extern "system" fn sf_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => sf_paint(h),
            WM_ERASEBKGND => return LRESULT(1),
            WM_CTLCOLOREDIT => return edit_colors(wp),
            WM_CTLCOLORLISTBOX => {
                SetDCBrushColor(HDC(wp.0 as _), cref(pal().card));
                return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
            }
            WM_MEASUREITEM => {
                (*(lp.0 as *mut MEASUREITEMSTRUCT)).itemHeight = app(|a| sw_row_h(a.fh, a.dpi)) as u32;
                return LRESULT(1);
            }
            WM_DRAWITEM => {
                sf_draw(&*(lp.0 as *const DRAWITEMSTRUCT));
                return LRESULT(1);
            }
            WM_COMMAND if (wp.0 & 0xffff) as i32 == SF_EDIT && (wp.0 >> 16 & 0xffff) as u32 == EN_CHANGE => sf_fill(true, false),
            WM_TIMER if wp.0 == TIMER_START => sf_start(),
            WM_TIMER if wp.0 == TIMER_POLL => sf_poll(),
            WM_SW_PICK => sf_go(wp.0, false),
            WM_SW_REFOCUS => _ = SetFocus(Some(sf(|s| s.edit))),
            WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)),
            WM_DESTROY => {
                SF_GEN.fetch_add(1, Ordering::Relaxed); // the worker stops at its next entry; what it found so far is kept
                let left = job(std::mem::take);
                for c in sf(|s| [s.edit, s.list]) { a11y_name(c, None); }
                let mut s = sf(std::mem::take);
                if left.gen == s.gen { sf_join(&mut s.dirs, &s.old, &mut s.fresh, left.new); }
                sf_settle(&mut s.dirs, &s.fresh, true, None, SF_DIRS_MAX);
                let seen = Seen { root: s.root, hidden: s.hidden, dirs: s.dirs, unread: s.last };
                SF_SEEN.with(|m| seen_put(&mut m.borrow_mut(), seen, SF_DIRS_MAX));
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(rels: &[&str]) -> Vec<SfDir> {
        rels.iter().map(|r| SfDir { rel: r.to_string(), key: find_key(r) }).collect()
    }

    #[test]
    fn subfolder_filter_and_order() {
        let all = dirs(&["Old invoices", "거래처", "Invoices", r"거래처\2025", r"Invoices\2024", r"거래처\2025\송장", r"거래처\2025\송장\스캔"]);
        let find = |q: &str| sf_filter(&all, &sf_words(q)).0.into_iter().map(|k| all[k].rel.as_str()).collect::<Vec<_>>();
        // names starting with it first, then nearest first; a match's own subfolders don't follow it
        assert_eq!(find("INVOICE"), ["Invoices", "Old invoices"]);
        assert_eq!(find("송장"), [r"거래처\2025\송장"]);
        assert_eq!((find("ㅅㅈ"), find("ㅅㅋ")), (vec![r"거래처\2025\송장"], vec![r"거래처\2025\송장\스캔"]));
        // every word somewhere in the path, one in the name; '\' parts words
        assert_eq!((find("거래처 송장"), find(r"거래처\송")), (vec![r"거래처\2025\송장"], vec![r"거래처\2025\송장"]));
        assert_eq!((find("202"), find("송장 2024")), (vec![r"거래처\2025", r"Invoices\2024"], vec![]));
        assert_eq!((find(""), find(r" \ "), find("nowhere")), (vec![], vec![], vec![]));
        // more than fit: the first ones, all of them counted
        let many: Vec<SfDir> = (0..=SF_SHOWN).map(|k| SfDir { rel: format!("d{k}"), key: format!("d{k}") }).collect();
        let (shown, found) = sf_filter(&many, &sf_words("d"));
        assert_eq!((shown.len(), found), (SF_SHOWN, SF_SHOWN + 1));
    }

    #[test]
    fn subfolder_pick_stays() {
        // nothing picked by hand: always the first row, whatever comes in
        assert_eq!((sf_row(&mut [], None), sf_row(&mut [4, 1], None)), (None, Some(0)));
        // picked: its new place once a better match came in before it; pushed past the last row, it keeps that one
        assert_eq!((sf_row(&mut [1, 3], Some(3)), sf_row(&mut [7, 1, 3], Some(3))), (Some(1), Some(2)));
        let mut full = [7, 8, 1];
        assert_eq!((sf_row(&mut full, Some(3)), full), (Some(2), [7, 8, 3]));
        assert_eq!((sf_line(r"거래처\2025\송장"), sf_line("Invoices")), (r"송장 · 거래처\2025".to_string(), "Invoices".to_string()));
    }

    #[test]
    fn subfolder_status() {
        use SfState::*;
        assert_eq!((sf_status(Run, 1234, 0, Some(3), false), sf_status(Run, 1234, 0, Some(3), true)), ("Looking… 1,234 folders so far · 3 found".into(), "찾는 중… 지금까지 폴더 1,234개 · 3개 찾음".into()));
        assert_eq!((sf_status(Done, 1, 0, None, false), sf_status(Done, 9, 2, Some(0), true)), ("1 folder below this one".into(), "하위 폴더 9개 · 0개 찾음 · 못 읽은 폴더 2개".into()));
        // cut short never reads as finished
        assert_eq!(sf_status(Capped, 50_000, 0, Some(1500), false), "Stopped at the limit (50,000 folders) · 1,500 found · first 200 shown");
        assert!(sf_status(Capped, 50_000, 0, None, true).starts_with("상한에서 멈춤"));
        // last time's list: said to be that until it is checked
        assert_eq!((sf_status(Again, 1234, 0, None, false), sf_status(Again, 1234, 0, Some(3), true)), ("1,234 folders from last time · checking again…".into(), "지난번 목록 1,234개 · 새로 확인하는 중… · 3개 찾음".into()));
    }

    fn rels(d: &[SfDir]) -> Vec<&str> { d.iter().map(|d| d.rel.as_str()).collect() }

    #[test]
    fn subfolder_checks_last_list() {
        // while it is checked: last time's keep their places, each once, new ones behind
        let again = |new: &[&str]| {
            let mut all = dirs(&["b", "a", r"b\old", r"a\x"]);
            let (old, mut fresh) = (sf_index(&all), Vec::new());
            for part in new.chunks(2) { sf_join(&mut all, &old, &mut fresh, dirs(part)); }
            (all, fresh)
        };
        let (mut all, fresh) = again(&["a", "b", "c", r"a\x"]);
        assert_eq!((rels(&all), &fresh[..]), (vec!["b", "a", r"b\old", r"a\x", "c"], &[1, 0, 4, 3][..]));
        // looked through to the end: the gone one leaves, the picked folder is found at its new place
        assert_eq!(sf_settle(&mut all, &fresh, false, Some(4), 9), Some(2));
        assert_eq!(rels(&all), ["a", "b", "c", r"a\x"]);
        // the picked one is gone: none, so the first row
        let (mut all, fresh) = again(&["a", "b"]);
        assert_eq!((sf_settle(&mut all, &fresh, false, Some(2), 9), rels(&all)), (None, vec!["a", "b"]));
        // cut short: nothing leaves, the picked one neither; past the limit the unchecked ones go first
        let (mut all, fresh) = again(&["a", "c"]);
        assert_eq!((sf_settle(&mut all, &fresh, true, Some(2), 9), rels(&all)), (Some(3), vec!["a", "c", "b", r"b\old", r"a\x"]));
        let (mut all, fresh) = again(&["a", "c"]);
        assert_eq!((sf_settle(&mut all, &fresh, true, Some(2), 3), rels(&all)), (None, vec!["a", "c", "b"]));
        // nothing read at all (no worker): as it was; a folder listed twice is there once, the picked place still right
        let (mut all, fresh) = again(&[]);
        assert_eq!((sf_settle(&mut all, &fresh, true, Some(1), 9), rels(&all)), (Some(1), vec!["b", "a", r"b\old", r"a\x"]));
        let (mut all, fresh) = again(&["a", "a", "b"]);
        assert_eq!((sf_settle(&mut all, &fresh, false, Some(0), 9), rels(&all)), (Some(1), vec!["a", "b"]));
        // what counts as looked through: not the limit, the top folder unread, or more unread than last time
        use SfState::*;
        assert!(sf_whole(Done, false, 2, 2) && sf_whole(Done, false, 0, 2));
        // never looked through before (closed halfway): the first look to the end counts, whatever it couldn't read
        assert!(sf_whole(Done, false, 3, usize::MAX) && !sf_whole(Done, true, 1, usize::MAX));
        assert!(!sf_whole(Capped, false, 0, 0) && !sf_whole(Done, true, 1, 1) && !sf_whole(Done, false, 3, 2));
    }

    #[test]
    fn subfolder_keeps_lists() {
        let seen = |root: &str, hidden: bool, d: &[&str]| Seen { root: root.into(), hidden, dirs: dirs(d), unread: 1 };
        let roots = |m: &[Seen]| m.iter().map(|s| s.root.clone()).collect::<Vec<_>>();
        let mut mem = Vec::new();
        // closed halfway, opened again: what was found is there, once; the same folder however it is written
        seen_put(&mut mem, seen(r"C:\Work", false, &["a", "b"]), 9);
        assert!(seen_take(&mut mem, r"C:\Work", true).is_none() && seen_take(&mut mem, r"C:\Work2", false).is_none());
        let s = seen_take(&mut mem, r"c:\work\", false).unwrap();
        assert_eq!((rels(&s.dirs), s.unread, mem.len()), (vec!["a", "b"], 1, 0));
        let (old, mut all, mut fresh) = (sf_index(&s.dirs), s.dirs, Vec::new());
        sf_join(&mut all, &old, &mut fresh, dirs(&["a", "c"]));
        sf_settle(&mut all, &fresh, true, None, 9);
        seen_put(&mut mem, Seen { root: s.root, hidden: false, dirs: all, unread: s.unread }, 9);
        assert_eq!(rels(&mem[0].dirs), ["a", "c", "b"]);
        // four lists, the oldest goes; an empty one isn't kept
        for r in ["1", "2", "3", "4"] { seen_put(&mut mem, seen(r, false, &["a"]), 9); }
        seen_put(&mut mem, seen("5", false, &[]), 9);
        assert_eq!(roots(&mem), ["4", "3", "2", "1"]);
        // and so many folders in all
        seen_put(&mut mem, seen("6", false, &["a", "b", "c"]), 5);
        assert_eq!(roots(&mem), ["6", "4", "3"]);
    }

    #[test]
    fn subfolder_sends() {
        // F5 copies, F6 moves; with Ctrl, Shift or Alt they aren't the popup's, and no other key sends
        assert_eq!((sf_sends(VK_F5, false), sf_sends(VK_F6, false)), (Some(false), Some(true)));
        assert_eq!((sf_sends(VK_F5, true), sf_sends(VK_F6, true), sf_sends(VK_RETURN, false)), (None, None, None));
        assert_eq!((sf_hint(3, false), sf_hint(1234, true)), ("3 selected: F5 copy · F6 move".to_string(), "선택 1,234개: F5 복사 · F6 이동".to_string()));
        assert!(sf_hint(0, false).is_empty() && sf_hint(0, true).is_empty());
        // a selected folder never into itself or below it; one whose name only starts the same is another folder
        let picked = [r"C:\일\거래처".to_string(), r"C:\일\a.txt".to_string()];
        for mv in [false, true] {
            assert!(!send_key_ok(&picked, r"C:\일\거래처", mv) && !send_key_ok(&picked, r"C:\일\거래처\2025\송장", mv));
            assert!(send_key_ok(&picked, r"C:\일\거래처2\송장", mv) && send_key_ok(&picked[1..], r"C:\일\거래처\2025\송장", mv));
        }
    }

    // One test, in order: SF_GEN and SF_JOB are the process's own (as grep_walks_a_real_folder).
    #[test]
    fn subfolder_walks_a_real_folder() {
        let run = |root: &Path, hidden: bool, max: usize| {
            let g = SF_GEN.fetch_add(1, Ordering::Relaxed) + 1;
            job(|j| *j = Job { gen: g, ..Job::default() });
            sf_walk(root.to_path_buf(), hidden, g, max);
            job(|j| (j.new.iter().map(|d| d.rel.clone()).collect::<Vec<_>>(), j.unread, j.end))
        };
        let root = std::env::temp_dir().join(format!("grids-test-{}-subfolder", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        for d in [r"a\deep\er", "b", r".git\objects", r"hid\in", "sys"] { std::fs::create_dir_all(root.join(d)).unwrap(); }
        std::fs::write(root.join("file.txt"), b"x").unwrap();
        for (flags, d) in [(&["+h"][..], "hid"), (&["+h", "+s"][..], "sys")] {
            let o = std::process::Command::new("cmd").args(["/c", "attrib"]).args(flags).arg(root.join(d)).output();
            assert!(o.is_ok_and(|o| o.status.success()) && std::fs::metadata(root.join(d)).unwrap().file_attributes() & 0x2 != 0);
        }
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(root.join(r"b\loop")).arg(&root).output();
        assert!(made.is_ok_and(|o| o.status.success()) && root.join(r"b\loop\a").exists());
        // the near levels first; no file, no .git, no junction, nothing hidden
        let (mut got, unread, end) = run(&root, false, 100);
        assert_eq!(got[2..], [r"a\deep", r"a\deep\er"]);
        got[..2].sort();
        assert_eq!((&got[..2], unread, end), (&["a".to_string(), "b".into()][..], 0, Some(SfState::Done)));
        // hidden items shown: hid joins in, hidden+system never
        let (got, ..) = run(&root, true, 100);
        assert!(got.len() == 6 && got.contains(&r"hid\in".to_string()) && !got.contains(&"sys".to_string()), "{got:?}");
        // the limit: said only when there is more
        let (got, _, end) = run(&root, false, 3);
        assert_eq!((got.len(), end), (3, Some(SfState::Capped)));
        assert_eq!(run(&root, false, 4).2, Some(SfState::Done));
        // a folder that isn't there is counted, and the walk still ends
        assert_eq!(run(&root.join("gone"), false, 100), (vec![], 1, Some(SfState::Done)));
        assert!(job(|j| j.top));
        // closed: an old walk stops and leaves nothing
        let g = SF_GEN.fetch_add(1, Ordering::Relaxed) + 1;
        job(|j| *j = Job { gen: g, ..Job::default() });
        SF_GEN.fetch_add(1, Ordering::Relaxed);
        sf_walk(root.clone(), false, g, 100);
        assert_eq!(job(|j| (j.n, j.end)), (0, None));
        job(|j| *j = Job::default());
        _ = std::fs::remove_dir(root.join(r"b\loop"));
        _ = std::fs::remove_dir_all(&root);
    }
}
