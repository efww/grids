use crate::*;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::os::windows::fs::MetadataExt;

// ---------- ⇄ menu: the files in this folder with the same content as another, all but one of each selected ----------
// Directory Opus' Duplicate File Finder, Total Commander's Find duplicate files, dupeGuru: only files of the same
// size are read (first their first 64 KiB, then whole), by one long-lived worker as the checksum's (hashsum.rs).
// Its own job and generation, so the two never stop each other; while one runs the other's item is grey.
// The worker only reads; the pane is looked at again on the main thread when it is done, and only files still
// listed there with the size they were read at are selected. Deleting is left to the user (Del, Ctrl+Z).

pub(crate) const ID_DUPES: usize = 1159; // ⇄ menu (1155–1157 ID_PHOTO, 1158 ID_RESTORE, 1160 a timer; 1138 stays unused)
pub(crate) const WM_DUPES: u32 = WM_APP + 67; // wParam = gen, lParam = 1 finished / 0 progress
pub(crate) const HEAD: u64 = 64 * 1024;

// A file the worker was given, and what it got: (SHA-256, size it had when read, hard link id); None = not read.
type Row = (String, Option<(String, u64, Option<Id>)>);
// A file with hard links: (volume serial number, file index, how many names it has on the volume).
type Id = (u32, u64, u32);

// The hard link id of an open file; None for a file with one name, or a file system without stable indexes.
fn file_id(f: &std::fs::File) -> Option<Id> {
    any_id(f).filter(|i| i.2 > 1)
}

// The same for a file with one name too.
fn any_id(f: &std::fs::File) -> Option<Id> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION};
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(f.as_raw_handle()), &mut i) }.ok()?;
    let index = (i.nFileIndexHigh as u64) << 32 | i.nFileIndexLow as u64;
    (index != 0).then_some((i.dwVolumeSerialNumber, index, i.nNumberOfLinks))
}

// What the job is looking for: the ⇄ menu's "Stop", the notes and the finish go by it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Run {
    #[default]
    Dupes, // files with the same content in this folder
    Have,   // files another pane has too
    Photos, // the same photo in other sizes (photos.rs)
}

#[derive(Default)]
struct DupJob {
    kind: Run,
    gen: usize,
    busy: bool,
    done: u64,
    total: u64,
    name: String, // file being read
    note: String, // last progress note shown, taken down when it ends
    pane: usize,
    dir: String,
    rows: Vec<Row>,
    to: Option<(usize, String)>, // a run of "already in another pane": that pane and its folder
    found: Option<Found>,        // what a run with a thread of its own got, instead of rows
    req: Option<(isize, Vec<String>)>, // duplicates: main window, paths, until a worker takes it
}

static JOB: Mutex<DupJob> = Mutex::new(DupJob { kind: Run::Dupes, gen: 0, busy: false, done: 0, total: 0, name: String::new(), note: String::new(), pane: 0, dir: String::new(), rows: Vec::new(), to: None, found: None, req: None });
static WAKE: Condvar = Condvar::new();
static DUP_GEN: AtomicUsize = AtomicUsize::new(0);

fn job() -> std::sync::MutexGuard<'static, DupJob> {
    JOB.lock().unwrap_or_else(|e| e.into_inner())
}

/// Percent done while duplicates are looked for (the ⇄ menu shows "Stop" instead).
pub(crate) fn dupes_busy() -> Option<u64> {
    let j = job();
    j.busy.then(|| (j.done * 100 / j.total.max(1)).min(99))
}

/// (bytes read, of) while duplicates are looked for, for the taskbar button (of 0: not known yet).
pub(crate) fn dupes_progress() -> Option<(u64, u64)> {
    let j = job();
    j.busy.then_some((j.done, j.total))
}

/// What the run going on (or the last one) looks for: the ⇄ menu's "Stop" names it.
pub(crate) fn dupes_kind() -> Run {
    job().kind
}

/// The folders the run going on reads, the other pane's too (none when idle).
pub(crate) fn dupes_dirs() -> Vec<String> {
    let j = job();
    if !j.busy {
        return Vec::new();
    }
    std::iter::once(&j.dir).chain(j.to.as_ref().map(|t| &t.1)).cloned().collect()
}

// One file of the re-read list: name, SHA-256, size, date modified (None: not read).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DupItem {
    pub(crate) name: String,
    pub(crate) sum: String,
    pub(crate) size: u64,
    pub(crate) time: Option<u64>,
    pub(crate) id: Option<Id>, // hard links of one file share it
}

// (items to select, groups, bytes they take). Per group of the same content and size, one is always left: the
// oldest (a date not read counts as newest), then the shortest name, then the first by name; the rest selected.
// Hard links of one file are one unit: all left with the kept one or all selected, and never a group by themselves.
// A unit frees its size only when every name of the file is in the folder. Empty files are never duplicates.
pub(crate) fn dup_marks(items: &[DupItem]) -> (Vec<usize>, usize, u64) {
    let mut groups: HashMap<(&str, u64), Vec<usize>> = HashMap::new();
    for (k, it) in items.iter().enumerate().filter(|(_, it)| it.size > 0) {
        groups.entry((it.sum.as_str(), it.size)).or_default().push(k);
    }
    // the link count is left out of the key: it may change between two reads of the same file
    let unit = |k: usize| items[k].id.map(|(v, i, _)| (v, i)).ok_or(k);
    let (mut pick, mut n, mut bytes) = (Vec::new(), 0, 0u64);
    for ((_, size), ks) in groups {
        let mut units: HashMap<_, (u64, u32)> = HashMap::new(); // names seen here, names it has
        for &k in &ks {
            let u = units.entry(unit(k)).or_default();
            u.0 += 1;
            u.1 = u.1.max(items[k].id.map_or(1, |x| x.2));
        }
        if units.len() < 2 {
            continue;
        }
        let keep = ks.iter().copied().min_by_key(|&k| (items[k].time.unwrap_or(u64::MAX), items[k].name.chars().count(), items[k].name.to_lowercase())).unwrap_or(ks[0]);
        pick.extend(ks.iter().copied().filter(|&k| unit(k) != unit(keep)));
        n += 1;
        bytes += size * units.iter().filter(|&(u, &(seen, all))| *u != unit(keep) && seen >= all as u64).count() as u64;
    }
    pick.sort_unstable();
    (pick, n, bytes)
}

// The status line once it is done: `copies` selected in `groups`, `unread` files left out.
pub(crate) fn dupes_note(ko: bool, copies: usize, groups: usize, bytes: u64, unread: usize, filtered: bool) -> String {
    let mut s = match (ko, copies) {
        (false, 0) => "No files with the same content in this folder".to_string(),
        (true, 0) => "이 폴더에 내용이 같은 파일이 없습니다".to_string(),
        (false, _) => {
            let (c, g) = (if copies == 1 { "copy" } else { "copies" }, if groups == 1 { "group" } else { "groups" });
            format!("Selected {copies} duplicate {c} in {groups} {g} · {} can be freed (the oldest of each kept)", human(bytes))
        }
        (true, _) => format!("중복 사본 {copies}개 선택 ({groups}묶음) · {} 확보 가능 (묶음마다 가장 오래된 것은 남김)", human(bytes)),
    };
    if unread > 0 {
        s += &if ko { format!(" · {unread}개는 읽지 못해 뺌 (잠김·온라인 전용·도중에 바뀜)") } else { format!(" · {unread} left out, not read (locked, online-only or changed)") };
    }
    if filtered {
        s += if ko { " · 필터 적용 중" } else { " · filter on" };
    }
    s
}

/// The volume of the request no worker has taken yet (relay_tick: a fresh worker past one stuck elsewhere).
pub(crate) fn dupes_waiting() -> Option<Vol> {
    job().req.as_ref().map(|r| sel_vol(&r.1))
}

// As hash_worker (hashsum.rs), with DUPES_RELAY. All the paths are of one folder, so one volume holds for the run.
pub(crate) fn dupes_worker(me: usize) {
    crate::status::low_mem_priority(); // files read once: other apps' cached data stays
    loop {
        let (gen, main, paths) = {
            let mut j = job();
            loop {
                if let Some((main, paths)) = j.req.take_if(|r| !DUPES_RELAY.blocked(&sel_vol(&r.1))) {
                    break (j.gen, main, paths);
                }
                j = WAKE.wait(j).unwrap_or_else(|e| e.into_inner());
            }
        };
        let vol = sel_vol(&paths);
        DUPES_RELAY.busy(me, vol.clone());
        let rows = dupes_run(&DUPES_RELAY, me, main, gen, paths);
        if !DUPES_RELAY.done(me, &vol) {
            wake_owner(&JOB, &WAKE);
            return;
        }
        let Some(rows) = rows else { continue };
        let mut j = job();
        if j.gen == gen {
            j.rows = rows;
            drop(j);
            post(main, gen, 1);
        }
    }
}

fn post(main: isize, gen: usize, fin: isize) {
    unsafe { _ = PostMessageW(Some(HWND(main as _)), WM_DUPES, WPARAM(gen), LPARAM(fin)) };
}

// SHA-256 of the first 64 KiB (online-only files were left out before); None: not read.
fn head_sum(path: &str) -> Option<String> {
    let mut buf = Vec::with_capacity(HEAD as usize);
    std::fs::File::open(path).ok()?.take(HEAD).read_to_end(&mut buf).ok()?;
    sha256_hex(&buf)
}

// Keeps the files that share their key with another; the others' sizes are added to `gone`.
fn shared<K: std::hash::Hash + Eq + Clone>(v: Vec<(String, u64, K)>, gone: &mut u64) -> Vec<(String, u64, K)> {
    let mut n: HashMap<K, usize> = HashMap::new();
    for (.., k) in &v {
        *n.entry(k.clone()).or_default() += 1;
    }
    v.into_iter().filter(|(_, sz, k)| n[k] > 1 || { *gone += sz; false }).collect()
}

// None: stopped, or left behind.
fn dupes_run(relay: &WorkerRelay, me: usize, main: isize, gen: usize, paths: Vec<String>) -> Option<Vec<Row>> {
    let stop = || !relay.alive(me) || DUP_GEN.load(Ordering::Relaxed) != gen;
    // only while this run is still the current one
    let set = |f: &mut dyn FnMut(&mut DupJob)| {
        let mut j = job();
        let mine = j.gen == gen && relay.alive(me);
        if mine {
            f(&mut j);
        }
        mine
    };
    let mut rows: Vec<Row> = Vec::new();
    let mut live = Vec::new();
    for p in paths {
        if stop() {
            return None;
        }
        match std::fs::symlink_metadata(&p) {
            // a link or junction: left as the "original", Del on the real file would lose the content
            Ok(m) if m.file_type().is_symlink() => {}
            Ok(m) if m.is_file() && m.file_attributes() & ONLINE_ONLY == 0 => live.push((p, m.len(), m.len())),
            _ => rows.push((p, None)),
        }
    }
    let live = shared(live, &mut 0); // sizes read again on disk
    if set(&mut |j| j.total = live.iter().map(|x| x.1).sum()) {
        post(main, gen, 0); // shown at once, before anything slow is read
    }
    let mut last = Instant::now();
    let mut gone = 0; // bytes not read whole, counted as done
    // the first 64 KiB first: same-sized videos that differ early are never read whole
    let mut heads = Vec::new();
    for (p, sz, _) in live {
        if stop() {
            return None;
        }
        if sz <= HEAD {
            heads.push((p, sz, (sz, String::new())));
            continue;
        }
        set(&mut |j| j.name = base_name(&p).to_string());
        if last.elapsed() >= Duration::from_millis(200) {
            last = Instant::now();
            if set(&mut |j| j.done = gone) {
                post(main, gen, 0);
            }
        }
        match head_sum(&p) {
            Some(h) => heads.push((p, sz, (sz, h))),
            None => {
                gone += sz;
                rows.push((p, None));
            }
        }
    }
    let todo = shared(heads, &mut gone);
    let mut base = gone;
    let mut read: Vec<(String, String, u64, u64, Option<Id>)> = Vec::new(); // path, sum, size, date modified when read, id
    for (p, sz, _) in todo {
        if stop() {
            return None;
        }
        set(&mut |j| j.name = base_name(&p).to_string());
        let mut each = |b: u64| {
            if last.elapsed() >= Duration::from_millis(200) {
                last = Instant::now();
                if set(&mut |j| j.done = base + b.min(sz)) {
                    post(main, gen, 0);
                }
            }
        };
        let got = hash_file(&p, &stop, &mut each)?;
        base += sz;
        let f = std::fs::File::open(&p);
        match (got, f.as_ref().map(|f| (f.metadata(), file_id(f)))) {
            (Got::Sum(s), Ok((Ok(m), id))) => read.push((p, s, m.len(), m.last_write_time(), id)),
            _ => rows.push((p, None)),
        }
    }
    // looked at once more just before it is handed over: a file changed or gone since it was read is left out
    for (p, s, sz, t, id) in read {
        if stop() {
            return None;
        }
        let same = std::fs::metadata(&p).is_ok_and(|m| m.len() == sz && m.last_write_time() == t);
        rows.push((p, same.then_some((s, sz, id))));
    }
    Some(rows)
}

// Starts a run over `paths` for pane `pane` showing `dir`. false: the worker could not be started.
fn begin(pane: usize, dir: String, paths: Vec<String>) -> bool {
    start(pane, dir, Run::Dupes, None, |main, _| {
        let vol = sel_vol(&paths);
        job().req = Some((main, paths));
        // the job's lock is let go first: a fresh worker's first look is at the job
        DUPES_RELAY.ensure(Some(vol), dupes_worker);
        WAKE.notify_one();
        DUPES_RELAY.started()
    })
}

// Makes a new run the current one and hands (main window, gen) to `go`; idle again when that fails.
fn start(pane: usize, dir: String, kind: Run, to: Option<(usize, String)>, go: impl FnOnce(isize, usize) -> bool) -> bool {
    let gen = {
        let mut j = job();
        *j = DupJob { kind, gen: j.gen + 1, busy: true, pane, dir, to, ..Default::default() };
        DUP_GEN.store(j.gen, Ordering::Relaxed);
        j.gen
    };
    let main = app(|a| a.main);
    if go(main.0 as isize, gen) {
        return true;
    }
    let mut j = job();
    if j.gen == gen {
        (j.busy, j.req) = (false, None);
    }
    false
}

/// The ⇄ menu item: looks for duplicates in pane src's folder, or stops the run going on (of any kind).
pub(crate) unsafe fn dupes_pick(src: usize) {
    if dupes_busy().is_some() {
        let (kind, mine) = {
            let mut j = job();
            j.gen += 1;
            (j.busy, j.req) = (false, None);
            DUP_GEN.store(j.gen, Ordering::Relaxed);
            (j.kind, std::mem::take(&mut j.note))
        };
        drop_note(&mine);
        let text = match kind {
            Run::Dupes => tr("Stopped looking for duplicates", "중복 찾기를 멈췄습니다"),
            Run::Have => tr("Stopped looking for files already in the other pane", "다른 패널에 이미 있는 파일 찾기를 멈췄습니다"),
            Run::Photos => tr("Stopped looking for the same photo", "같은 사진 찾기를 멈췄습니다"),
        };
        set_note(text.into());
        return;
    }
    let here = app(|a| a.s.paths[src].clone());
    let (Some(fv), true, None) = (view_of::<IFolderView2>(src), is_fs(&here), hash_busy()) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
    if n as u32 > SEND_MAX {
        warn(tr("Too many items to look through (over 10,000)", "항목이 너무 많아 찾지 않음 (1만 개 초과)").into());
        return;
    }
    // only sizes shared by 2 or more files can hold a duplicate; empty files are left out
    let (_, items) = diff_items(&fv, n);
    let mut by: HashMap<u64, usize> = HashMap::new();
    for (_, s, _) in &items {
        if let Some(s) = s.filter(|&s| s > 0) {
            *by.entry(s).or_default() += 1;
        }
    }
    let dir = Path::new(&here);
    let paths: Vec<String> = items.iter().filter(|(_, s, _)| s.is_some_and(|s| by.get(&s).is_some_and(|&c| c > 1))).map(|(name, ..)| dir.join(name).to_string_lossy().into_owned()).collect();
    if paths.is_empty() {
        set_note(dupes_note(KO.load(Ordering::Relaxed), 0, 0, 0, 0, narrowed(src)));
        return;
    }
    if !begin(src, here, paths) {
        _ = MessageBeep(MB_ICONWARNING);
    }
}

struct Done {
    pane: usize,
    dir: String,
    rows: Vec<Row>,
    mine: String,
    kind: Run,
    to: Option<usize>, // "already in another pane": that pane
    found: Option<Found>,
}

// The run `gen` is over: no longer busy, its rows taken out. None: a stopped or replaced run.
fn finish(gen: usize) -> Option<Done> {
    let mut j = job();
    if j.gen != gen || !j.busy {
        return None;
    }
    j.busy = false;
    let (to, found) = (j.to.take().map(|t| t.0), j.found.take());
    Some(Done { pane: j.pane, dir: std::mem::take(&mut j.dir), rows: std::mem::take(&mut j.rows), mine: std::mem::take(&mut j.note), kind: j.kind, to, found })
}

/// WM_DUPES on the main window; messages from a stopped or replaced run are dropped.
pub(crate) unsafe fn dupes_msg(gen: usize, fin: bool) {
    if !fin {
        let note = {
            let mut j = job();
            if j.gen != gen || !j.busy {
                return;
            }
            let pct = (j.done * 100 / j.total.max(1)).min(99);
            let what = match (j.kind, &j.to) {
                (Run::Photos, _) => tr("Looking for the same photo", "같은 사진 찾는 중").to_string(),
                (_, Some((k, _))) => tr("Looking for files already in pane {n}", "패널 {n}에 이미 있는 파일 찾는 중").replace("{n}", &(k + 1).to_string()),
                (_, None) => tr("Looking for duplicates", "중복 찾는 중").to_string(),
            };
            j.note = format!("{what} {pct}%");
            if !j.name.is_empty() {
                j.note = format!("{} · {}", j.note, j.name);
            }
            j.note.clone()
        };
        set_progress_note(note);
        return;
    }
    let Some(Done { pane, dir, rows, mine, kind, to, found }) = finish(gen) else { return };
    drop_note(&mine);
    let refused = match &found {
        Some(Found::Overlap) => Some(tr("Both panes show the same folder, or one inside the other · nothing selected", "두 패널이 같은 폴더이거나 한쪽이 다른 쪽 안에 있어 선택하지 않음")),
        Some(Found::Unreachable) => Some(tr("Can't read one of the two folders · nothing selected", "두 폴더 가운데 하나를 읽을 수 없어 선택하지 않음")),
        _ => None,
    };
    if let Some(why) = refused {
        warn(why.into());
        return;
    }
    let now = app(|a| (pane < a.s.panes()).then(|| a.s.paths[pane].clone()));
    let fv = view_of::<IFolderView2>(pane);
    let (Some(fv), true) = (fv, now.as_deref() == Some(dir.as_str())) else {
        let text = match kind {
            Run::Dupes => tr("Duplicates: that pane shows another folder now · nothing selected", "중복 찾기: 그 패널이 다른 폴더로 바뀌어 선택하지 않음"),
            Run::Have => tr("Files already in another pane: this pane shows another folder now · nothing selected", "이미 있는 파일 찾기: 그 패널이 다른 폴더로 바뀌어 선택하지 않음"),
            Run::Photos => tr("Same photo: that pane shows another folder now · nothing selected", "같은 사진 찾기: 그 패널이 다른 폴더로 바뀌어 선택하지 않음"),
        };
        warn(text.into());
        return;
    };
    let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
    if n as u32 > SEND_MAX {
        _ = bulk_select(&fv, |_| false); // touches nothing: only says why
        return;
    }
    // the list as it is now: a file is matched by name and only while it has the size it was read at; one the
    // filter hides now is left alone and not counted as unread (the filter named is the one on now)
    let filtered = narrowed(pane);
    let (idx, items) = diff_items(&fv, n);
    let at_idx = |hits: &[usize]| hits.iter().map(|&k| idx[k]).collect::<Vec<i32>>();
    match (to, found) {
        (Some(k), Some(Found::Rows { rows, partial })) => {
            let (hits, c) = have_hits(&rows, &items);
            // always, even with none: a selection left from before would read as "already there"
            diff_apply(pane, &fv, &at_idx(&hits));
            set_note(have_note(KO.load(Ordering::Relaxed), k, c, partial, filtered));
            return;
        }
        (_, Some(Found::Same { pairs, left })) => {
            let (hits, groups, bytes) = same_hits(&pairs, &items);
            if !hits.is_empty() {
                diff_apply(pane, &fv, &at_idx(&hits));
            }
            let note = same_note(KO.load(Ordering::Relaxed), hits.len(), groups, bytes, left, filtered);
            set_note(tc_step(note, app(|a| a.s.tc_keys)));
            return;
        }
        _ => {}
    }
    let here: HashMap<String, usize> = items.iter().enumerate().map(|(k, (name, ..))| (name.to_lowercase(), k)).collect();
    let (mut list, mut at, mut unread) = (Vec::new(), Vec::new(), 0);
    for (path, got) in &rows {
        let k = here.get(&base_name(path).to_lowercase()).copied();
        match (got, k) {
            (Some((sum, size, id)), Some(k)) if items[k].1 == Some(*size) => {
                list.push(DupItem { name: items[k].0.clone(), sum: sum.clone(), size: *size, time: items[k].2, id: *id });
                at.push(idx[k]);
            }
            (Some(_), None) => {}
            _ => unread += 1,
        }
    }
    let (pick, groups, bytes) = dup_marks(&list);
    let mut hits: Vec<i32> = pick.iter().map(|&k| at[k]).collect();
    hits.sort_unstable();
    if !hits.is_empty() {
        diff_apply(pane, &fv, &hits);
    }
    set_note(dupes_note(KO.load(Ordering::Relaxed), hits.len(), groups, bytes, unread, filtered));
}

// ---------- ⇄ menu: the files here that another pane's folder already holds, whatever they are called there ----------
// Lightroom's "Don't Import Suspected Duplicates", Apple Photos' "Already Imported": which files of a camera card or
// an old USB stick are backed up already, before it is emptied. The duplicate finder's job, generation, progress and
// "Stop", but a thread of its own: a NAS that stopped answering must not hold up the duplicate finder's worker.
// Whatever is in doubt is never selected: a wrong "already there" could cost the only copy.

pub(crate) const ID_HAVE_TO: usize = 721; // ⇄ menu: + pane index (721–736; 701–716 are ID_LOCK_TO's)
pub(crate) const HAVE_CAP: usize = 100_000; // items looked at in the other folder, at most

pub(crate) fn is_have_pick(p: usize) -> bool {
    (ID_HAVE_TO..ID_HAVE_TO + MAXP).contains(&p)
}

// Whether the other folder has a file's content.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Have {
    Yes(u64), // a copy that is surely another file; the size both were read at
    No,
    Unsure, // empty, a link, online-only, locked, changed, or a file there that might be it couldn't be read
}

#[derive(Debug, PartialEq)]
enum Found {
    Rows { rows: Vec<(String, Have)>, partial: bool }, // partial: not all of the other folder was seen
    Overlap,                                           // one folder is the other, or inside it
    Unreachable,
    Same { pairs: Vec<SamePair>, left: usize }, // the same photo in other sizes; `left`: photos not compared
}

// A file of either side that may have its like on the other.
struct Side {
    row: Option<usize>, // its place in `names`; None: a file of the other folder
    path: String,
    size: u64,
    sum: String, // "" at first, then of the first 64 KiB, then of the whole
}

// Keeps the files whose size and sum are on both sides; the others' sizes are added to `done`.
fn on_both(v: Vec<Side>, done: &mut u64) -> Vec<Side> {
    let keys = |here: bool| v.iter().filter(|s| s.row.is_some() == here).map(|s| (s.size, s.sum.clone())).collect::<HashSet<_>>();
    let both: HashSet<_> = keys(true).intersection(&keys(false)).cloned().collect();
    v.into_iter().filter(|s| both.contains(&(s.size, s.sum.clone())) || { *done += s.size; false }).collect()
}

// Size, date modified and id of a file on disk: read before its content, and once more at the end.
fn stamp(path: &str) -> Option<(u64, u64, Option<(u32, u64)>)> {
    let f = std::fs::File::open(path).ok()?;
    let m = f.metadata().ok()?;
    Some((m.len(), m.last_write_time(), any_id(&f).map(|i| (i.0, i.1))))
}

// The disk a drive letter is on: device type and number, the same for all of a disk's partitions. None: not known
// (a volume across several disks, a drive that isn't one).
fn disk_of(letter: char) -> Option<(u32, u32)> {
    use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows::Win32::System::IO::DeviceIoControl;
    const IOCTL_STORAGE_GET_DEVICE_NUMBER: u32 = 0x2D1080;
    let mut n = [0u32; 3]; // STORAGE_DEVICE_NUMBER: DeviceType, DeviceNumber, PartitionNumber
    let (size, mut got) = (size_of_val(&n) as u32, 0);
    unsafe {
        // access 0: enough to ask, and needs no administrator
        let f = CreateFileW(&HSTRING::from(format!(r"\\.\{letter}:")), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?;
        let asked = DeviceIoControl(f, IOCTL_STORAGE_GET_DEVICE_NUMBER, None, 0, Some(n.as_mut_ptr() as _), size, Some(&mut got), None);
        _ = CloseHandle(f);
        asked.ok()?;
    }
    (got == size).then_some((n[0], n[1]))
}

// Whether two canonicalized folders (`\\?\C:\…`, `\\?\UNC\server\share\…`) are on different disks; in doubt they aren't.
// shortcut: this PC's own share, a VHD or a disk mounted in a folder may be taken for another disk than the one it is
// on, which only reads slower; ask for the volume's own disks if that ever matters.
fn apart(a: &str, b: &str, disk: &dyn Fn(char) -> Option<(u32, u32)>) -> bool {
    // Some(None): a network share; None: neither that nor a drive letter
    let place = |p: &str| {
        let p = p.strip_prefix(r"\\?\")?;
        if p.starts_with(r"UNC\") {
            return Some(None);
        }
        let c = p.chars().next().filter(char::is_ascii_alphabetic)?;
        p[1..].starts_with(r":\").then_some(Some(c.to_ascii_uppercase()))
    };
    match (place(a), place(b)) {
        (Some(Some(a)), Some(Some(b))) => a != b && disk(a).zip(disk(b)).is_some_and(|(x, y)| x != y),
        (Some(a), Some(b)) => a.is_some() != b.is_some(),
        _ => false,
    }
}

// Reads one file: its sum and what else is kept of it, Some(None) when it couldn't be read, None when stopped.
// It is given the stop to go by, and says how many of the file's bytes are read so far.
type ReadOne<'a, T> = dyn Fn(&Side, &dyn Fn() -> bool, &mut dyn FnMut(u64)) -> Option<Option<(String, T)>> + Sync + 'a;
// The files read, their `sum` filled in, and (row, size) of those that couldn't be.
type SidesRead<T> = (Vec<(Side, T)>, Vec<(Option<usize>, u64)>);

// One file after another. `note`: the file being read, bytes done. A file that trips the reader couldn't be read.
fn read_run<T>(files: Vec<Side>, one: &ReadOne<T>, stop: &dyn Fn() -> bool, note: &mut dyn FnMut(&str, u64)) -> Option<SidesRead<T>> {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    let (mut read, mut lost, mut done) = (Vec::new(), Vec::new(), 0);
    for mut s in files {
        if stop() {
            return None;
        }
        let name = base_name(&s.path);
        note(name, done);
        let mut at = 0; // of this file: `one` tells its total so far, not what was added
        let mut each = |b| {
            at = b;
            note(name, done + b)
        };
        match catch_unwind(AssertUnwindSafe(|| one(&s, stop, &mut each))).unwrap_or(Some(None))? {
            Some((sum, t)) => {
                done += at;
                s.sum = sum;
                read.push((s, t));
            }
            None => {
                done += s.size;
                lost.push((s.row, s.size));
            }
        }
    }
    Some((read, lost))
}

// Both sides' files, `together`: each side by a thread of its own, still one file after another on each disk (as
// FreeFileSync reads two devices). This thread then only listens for the stop and tells how far the two are.
fn read_sides<T: Send>(files: Vec<Side>, together: bool, one: &ReadOne<T>, stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(&str, u64)) -> Option<SidesRead<T>> {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    if !together {
        return read_run(files, one, stop, tell);
    }
    let (mine, theirs): (Vec<Side>, Vec<Side>) = files.into_iter().partition(|s| s.row.is_some());
    // a side's files wait here until its thread takes them: one that can't start leaves them to this thread
    let sides = [mine, theirs].map(|v| (v.iter().map(|s| (s.row, s.size)).collect::<Vec<_>>(), Mutex::new(v)));
    let halt = AtomicBool::new(false);
    let now = Mutex::new((String::new(), [0u64; 2])); // the file last begun or read on, bytes done of each side
    let read = |side: usize, stop: &dyn Fn() -> bool, then: &mut dyn FnMut()| {
        let (keys, files) = &sides[side];
        let run = || {
            crate::status::low_mem_priority();
            let files = std::mem::take(&mut *files.lock().unwrap_or_else(|e| e.into_inner()));
            read_run(files, one, stop, &mut |name, b| {
                let mut n = now.lock().unwrap_or_else(|e| e.into_inner());
                name.clone_into(&mut n.0);
                n.1[side] = b;
                drop(n);
                then()
            })
        };
        // a panic past the scope would leave the job busy for ever: the whole side couldn't be read then
        catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|_| Some((Vec::new(), keys.clone())))
    };
    let mut show = || {
        let n = now.lock().unwrap_or_else(|e| e.into_inner());
        tell(&n.0, n.1[0] + n.1[1])
    };
    let halted = || {
        if stop() {
            halt.store(true, Ordering::Relaxed);
        }
        halt.load(Ordering::Relaxed)
    };
    std::thread::scope(|sc| {
        let (tx, rx) = std::sync::mpsc::channel();
        let (read, halt) = (&read, &halt);
        let mut left = Vec::new();
        for side in 0..2 {
            let tx = tx.clone();
            let work = move || _ = tx.send(read(side, &|| halt.load(Ordering::Relaxed), &mut || {}));
            if std::thread::Builder::new().name("grids-have-read".into()).spawn_scoped(sc, work).is_err() {
                left.push(side);
            }
        }
        let mut got = Vec::new();
        for side in left {
            got.push(read(side, &halted, &mut show)?);
        }
        while got.len() < 2 {
            if halted() {
                return None;
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(r) => got.push(r?),
                Err(_) => show(),
            }
        }
        let (mut all, mut lost) = (Vec::new(), Vec::new());
        for (r, l) in got {
            all.extend(r);
            lost.extend(l);
        }
        Some((all, lost))
    })
}

// Which of the files `names` in `here` are in `there` or a subfolder of it. None: stopped. `tell`: what is being
// read, bytes done, of (0: still going through the folders).
fn have_there(here: &Path, names: &[String], there: &Path, cap: usize, stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(&str, u64, u64)) -> Option<Found> {
    have_by(here, names, there, cap, &|a, b| apart(&a.to_string_lossy(), &b.to_string_lossy(), &disk_of), stop, tell)
}

// `together`: whether the two real folders are read at the same time.
fn have_by(here: &Path, names: &[String], there: &Path, cap: usize, together: &dyn Fn(&Path, &Path) -> bool, stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(&str, u64, u64)) -> Option<Found> {
    // the real places: through a junction, a subst or a mapped drive two paths can be one folder
    let (Ok(here), Ok(there)) = (here.canonicalize(), there.canonicalize()) else { return Some(Found::Unreachable) };
    let low = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    let (a, b) = (low(&here), low(&there));
    if a.starts_with(&b) || b.starts_with(&a) {
        return Some(Found::Overlap);
    }
    let mut have = vec![Have::Unsure; names.len()];
    let mut all: Vec<Side> = Vec::new();
    for (k, name) in names.iter().enumerate() {
        if stop() {
            return None;
        }
        let path = here.join(name);
        // is_file: not a link
        let plain = |m: &std::fs::Metadata| m.is_file() && m.len() > 0 && m.file_attributes() & ONLINE_ONLY == 0;
        let (Some(m), Some(path)) = (std::fs::symlink_metadata(&path).ok().filter(plain), path.to_str()) else { continue };
        have[k] = Have::No;
        all.push(Side { row: Some(k), path: path.into(), size: m.len(), sum: String::new() });
    }
    let mine: Vec<(usize, u64)> = all.iter().filter_map(|s| Some((s.row?, s.size))).collect();
    let sizes: HashSet<u64> = mine.iter().map(|m| m.1).collect();
    let mut dim: HashSet<u64> = HashSet::new(); // sizes of the files there that couldn't be looked into
    let (mut dirs, mut seen, mut partial) = (if mine.is_empty() { vec![] } else { vec![there.clone()] }, 0, false);
    'walk: while let Some(dir) = dirs.pop() {
        tell(&dir.file_name().unwrap_or_default().to_string_lossy(), 0, 0);
        let list = match std::fs::read_dir(&dir) {
            Ok(l) => l,
            Err(_) if dir == there => return Some(Found::Unreachable),
            Err(_) => {
                partial = true;
                continue;
            }
        };
        for e in list {
            if stop() {
                return None;
            }
            seen += 1;
            if seen > cap {
                partial = true;
                break 'walk;
            }
            let Ok(e) = e else {
                partial = true;
                break; // a drive that dropped off would fail for ever
            };
            // the listing's own attributes: a link is never followed to read them
            let Ok(m) = e.metadata() else {
                partial = true;
                continue;
            };
            let (attr, path) = (m.file_attributes(), e.path());
            if attr & 0x10 != 0 {
                if !keep_dir(attr) {
                    dirs.push(path);
                } else if attr & (0x2 | 0x4) == 0 {
                    partial = true; // a link or cloud-only folder; a hidden or system one ($RECYCLE.BIN) is no backup
                }
            } else if sizes.contains(&m.len()) {
                match path.to_str() {
                    // 0x4_0000: RECALL_ON_OPEN in a listing (see ONLINE_ONLY)
                    Some(p) if m.is_file() && attr & (ONLINE_ONLY | 0x4_0000) == 0 => all.push(Side { row: None, path: p.into(), size: m.len(), sum: String::new() }),
                    _ => _ = dim.insert(m.len()),
                }
            }
        }
    }
    let mut lost = |(row, size): (Option<usize>, u64)| match row {
        Some(k) => have[k] = Have::Unsure,
        None => _ = dim.insert(size),
    };
    let all = on_both(all, &mut 0);
    let together = !all.is_empty() && together(&here, &there);
    let (mut done, total) = (0, all.iter().map(|s| s.size).sum::<u64>());
    let head = |s: &Side, _: &dyn Fn() -> bool, _: &mut dyn FnMut(u64)| {
        let sum = if s.size > HEAD { head_sum(&s.path) } else { Some(String::new()) };
        Some(sum.map(|h| (h, ())))
    };
    let (heads, unread) = read_sides(all, together, &head, stop, &mut |name, b| tell(name, b, total))?;
    for u in unread {
        done += u.1;
        lost(u);
    }
    let heads = on_both(heads.into_iter().map(|h| h.0).collect(), &mut done);
    let whole = |s: &Side, stop: &dyn Fn() -> bool, each: &mut dyn FnMut(u64)| {
        let was = stamp(&s.path).filter(|w| w.0 == s.size);
        let got = hash_file(&s.path, stop, &mut |b| each(b.min(s.size)))?;
        Some(if let (Got::Sum(h), Some(w)) = (got, was) { Some((h, w)) } else { None })
    };
    let (mut read, unread) = read_sides(heads, together, &whole, stop, &mut |name, b| tell(name, done + b, total))?;
    unread.into_iter().for_each(&mut lost);
    // looked at once more just before it is handed over, both sides
    read.retain(|(s, w)| {
        let same = !stop() && stamp(&s.path) == Some(*w);
        if !same {
            lost((s.row, s.size));
        }
        same
    });
    if stop() {
        return None;
    }
    let mut copies: HashMap<(&str, u64), Vec<Option<(u32, u64)>>> = HashMap::new();
    for (s, w) in read.iter().filter(|(s, _)| s.row.is_none()) {
        copies.entry((s.sum.as_str(), s.size)).or_default().push(w.2);
    }
    for (s, w) in &read {
        if let (Some(k), Some(ids)) = (s.row, copies.get(&(s.sum.as_str(), s.size))) {
            // the same id: one file under two names; no id: can't be told apart from that
            let other = w.2.is_some() && ids.iter().any(|i| i.is_some() && *i != w.2);
            have[k] = if other { Have::Yes(s.size) } else { Have::Unsure };
        }
    }
    for (k, size) in mine {
        if have[k] == Have::No && dim.contains(&size) {
            have[k] = Have::Unsure;
        }
    }
    Some(Found::Rows { rows: names.iter().cloned().zip(have).collect(), partial })
}

// The thread of a run of its own (not the duplicate finder's worker): `go` gets have_there's stop and tell.
fn own_worker(main: isize, gen: usize, go: impl FnOnce(&dyn Fn() -> bool, &mut dyn FnMut(&str, u64, u64)) -> Option<Found>) {
    crate::status::low_mem_priority(); // as the duplicate finder's
    let stop = || DUP_GEN.load(Ordering::Relaxed) != gen;
    let post = |fin: usize| unsafe { _ = PostMessageW(Some(HWND(main as _)), WM_DUPES, WPARAM(gen), LPARAM(fin as isize)) };
    post(0); // shown at once, before anything slow is read
    let mut last = Instant::now();
    let mut tell = |name: &str, done: u64, total: u64| {
        if last.elapsed() < Duration::from_millis(200) {
            return;
        }
        last = Instant::now();
        let mut j = job();
        if j.gen == gen {
            (j.name, j.done, j.total) = (name.to_string(), done, total);
            drop(j);
            post(0);
        }
    };
    let Some(found) = go(&stop, &mut tell) else { return };
    let mut j = job();
    if j.gen == gen {
        j.found = Some(found);
        drop(j);
        post(1);
    }
}

/// A pane row of "already in another pane": only the folder the menu showed for that pane, and only while neither
/// a duplicate search nor a checksum runs.
pub(crate) unsafe fn have_pick(src: usize, k: usize, others: &[(usize, HSTRING, String)]) {
    let now = app(|a| (src < a.s.panes() && k < a.s.panes()).then(|| (a.s.paths[src].clone(), a.s.paths[k].clone())));
    let shown = others.iter().find(|(i, ..)| *i == k).map(|o| &o.2);
    let (Some(fv), Some((here, there))) = (view_of::<IFolderView2>(src), now) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    if shown != Some(&there) || !diff_ok(&here, &there) || dupes_busy().is_some() || hash_busy().is_some() {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
    if n as u32 > SEND_MAX {
        warn(tr("Too many items to look through (over 10,000)", "항목이 너무 많아 찾지 않음 (1만 개 초과)").into());
        return;
    }
    let names: Vec<String> = diff_items(&fv, n).1.into_iter().map(|i| i.0).collect();
    let (h, t) = (here.clone(), there.clone());
    let go = |main, gen| {
        let work = move || own_worker(main, gen, |stop, tell| have_there(Path::new(&h), &names, Path::new(&t), HAVE_CAP, stop, tell));
        std::thread::Builder::new().name("grids-have".into()).spawn(work).is_ok()
    };
    if !start(src, here, Run::Have, Some((k, there)), go) {
        _ = MessageBeep(MB_ICONWARNING);
    }
}

/// "Find the same photo in other sizes": the pictures of pane src's folder, whatever is selected; photos.rs compares
/// them. Only while neither a duplicate search nor a checksum runs (the ⇄ menu's duplicates row stops it).
pub(crate) unsafe fn same_pick(src: usize) {
    let here = app(|a| a.s.paths[src].clone());
    let (Some(fv), true, None, None) = (view_of::<IFolderView2>(src), is_fs(&here), dupes_busy(), hash_busy()) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
    if n as u32 > SEND_MAX {
        warn(tr("Too many items to look through (over 10,000)", "항목이 너무 많아 찾지 않음 (1만 개 초과)").into());
        return;
    }
    let dir = Path::new(&here);
    let paths: Vec<String> = diff_items(&fv, n).1.iter().filter(|i| same_ext(&i.0)).map(|i| dir.join(&i.0).to_string_lossy().into_owned()).collect();
    if paths.len() < 2 {
        set_note(same_note(KO.load(Ordering::Relaxed), 0, 0, 0, 0, narrowed(src)));
        return;
    }
    let go = |main, gen| {
        let work = move || own_worker(main, gen, |stop, tell| same_photos(&paths, stop, tell).map(|(pairs, left)| Found::Same { pairs, left }));
        std::thread::Builder::new().name("grids-photos".into()).spawn(work).is_ok()
    };
    if !start(src, here, Run::Photos, None, go) {
        _ = MessageBeep(MB_ICONWARNING);
    }
}

// Files selected and the bytes they take, files not in the other folder, files not known.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct HaveCount {
    pub(crate) yes: usize,
    pub(crate) bytes: u64,
    pub(crate) no: usize,
    pub(crate) unsure: usize,
}

// The items to select (ascending) in the list as it is now: by exact name, and only with the size that was read.
// Files gone from the list since are not counted.
fn have_hits(rows: &[(String, Have)], items: &[DiffItem]) -> (Vec<usize>, HaveCount) {
    let at: HashMap<&str, usize> = items.iter().enumerate().map(|(k, i)| (i.0.as_str(), k)).collect();
    let (mut hits, mut c) = (Vec::new(), HaveCount::default());
    for (name, have) in rows {
        let Some(&k) = at.get(name.as_str()) else { continue };
        match have {
            Have::Yes(size) if items[k].1 == Some(*size) => {
                hits.push(k);
                c.yes += 1;
                c.bytes += size;
            }
            Have::No => c.no += 1,
            _ => c.unsure += 1,
        }
    }
    hits.sort_unstable();
    (hits, c)
}

// The status line once it is done, for pane `pane` (0-based). `partial`: the rest is "not found", never "not there".
pub(crate) fn have_note(ko: bool, pane: usize, c: HaveCount, partial: bool, filtered: bool) -> String {
    let (p, HaveCount { yes, bytes, no, unsure }) = (pane + 1, c);
    let mut s = match (ko, yes) {
        (false, 0) if no + unsure == 0 => "No files to check in this folder".to_string(),
        (true, 0) if no + unsure == 0 => "이 폴더에 확인할 파일이 없습니다".to_string(),
        (false, 0) => format!("No files with the same content found in pane {p}"),
        (true, 0) => format!("패널 {p}에서 내용이 같은 파일을 찾지 못함"),
        (false, _) => format!("Selected {yes} {} already in pane {p} ({})", if yes == 1 { "file" } else { "files" }, human(bytes)),
        (true, _) => format!("패널 {p}에 이미 있는 파일 {yes}개 선택 ({})", human(bytes)),
    };
    if no > 0 {
        s += &match (ko, partial) {
            (false, false) => format!(" · {no} not there"),
            (true, false) => format!(" · 없는 파일 {no}개"),
            (false, true) => format!(" · {no} not found"),
            (true, true) => format!(" · 찾지 못함 {no}개"),
        };
    }
    if unsure > 0 {
        s += &if ko { format!(" · 확인 못 함 {unsure}개") } else { format!(" · {unsure} couldn't be checked") };
    }
    if partial {
        s += if ko { " · 일부만 확인" } else { " · only partly checked" };
    }
    if filtered {
        s += if ko { " · 필터 적용 중" } else { " · filter on" };
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real files: a copy under another name in a subfolder counts, whatever is in doubt never does.
    #[test]
    fn already_in_the_other_folder() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
        let root = std::env::temp_dir().join(format!("grids-have-test-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        let (here, there) = (root.join("card"), root.join("backup"));
        let (deep, bin, sub) = (there.join("2026").join("12"), there.join("bin"), here.join("sub"));
        for d in [&deep, &bin, &sub] {
            std::fs::create_dir_all(d).unwrap();
        }
        let big = vec![7u8; HEAD as usize + 10];
        let mut tail = big.clone();
        *tail.last_mut().unwrap() = 8; // same first 64 KiB, differs at the end
        let files: [(&str, &[u8]); 7] = [("a.jpg", b"copied"), ("b.jpg", b"size-01"), ("big.mp4", &big), ("new.txt", b"only here"), ("empty", b""), ("trash.txt", b"in the bin"), ("link.txt", b"one file, two names")];
        for (n, d) in files {
            std::fs::write(here.join(n), d).unwrap();
        }
        std::fs::write(deep.join("IMG_9.jpg"), b"copied").unwrap();
        std::fs::write(deep.join("b.jpg"), b"size-02").unwrap(); // same name and size, other content
        std::fs::write(there.join("big.mp4"), &tail).unwrap();
        std::fs::write(there.join("empty"), b"").unwrap();
        std::fs::write(bin.join("trash.txt"), b"in the bin").unwrap();
        unsafe { SetFileAttributesW(&HSTRING::from(bin.as_os_str()), FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) }.unwrap();
        // a temp folder that is not NTFS can't hold hard links: that file is a plain "not there" then
        let linked = std::fs::hard_link(here.join("link.txt"), there.join("other name.txt")).is_ok();
        let names: Vec<String> = files.iter().map(|f| f.0.to_string()).collect();
        let run = |there: &Path, cap: usize, stop: bool| have_there(&here, &names, there, cap, &|| stop, &mut |_, _, _| {});
        let full = run(&there, HAVE_CAP, false);
        let stopped = run(&there, HAVE_CAP, true);
        // one side after the other, and both at once (the temp folder is one disk): the same answer
        let ways = [false, true].map(|both| have_by(&here, &names, &there, HAVE_CAP, &|_, _| both, &|| false, &mut |_, _, _| {}));
        let capped = run(&there, 1, false);
        let overlaps = [&here, &sub, &root].map(|d| run(d, HAVE_CAP, false));
        let gone = run(&root.join("none"), HAVE_CAP, false);
        _ = std::fs::remove_dir_all(&root);
        let want = [Have::Yes(6), Have::No, Have::No, Have::No, Have::Unsure, Have::No, if linked { Have::Unsure } else { Have::No }];
        assert_eq!(full, Some(Found::Rows { rows: names.iter().cloned().zip(want).collect(), partial: false }));
        assert!(ways.iter().all(|w| *w == full), "{ways:?}");
        assert_eq!(stopped, None);
        assert!(matches!(capped, Some(Found::Rows { partial: true, .. })), "{capped:?}");
        assert!(overlaps.iter().all(|o| *o == Some(Found::Overlap)), "{overlaps:?}");
        assert_eq!(gone, Some(Found::Unreachable));
    }

    fn side(row: Option<usize>, path: &str) -> Side {
        Side { row, path: path.into(), size: 5, sum: String::new() }
    }

    // Each side's file is read only once the other side's is being read too.
    #[test]
    fn two_disks_are_read_at_once() {
        let ((tx0, rx0), (tx1, rx1)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel());
        let (tx, rx) = ([tx0, tx1].map(Mutex::new), [rx0, rx1].map(Mutex::new));
        let meet = |s: &Side, _: &dyn Fn() -> bool, _: &mut dyn FnMut(u64)| {
            let me = s.row.is_none() as usize;
            tx[me].lock().unwrap().send(()).unwrap();
            Some(rx[1 - me].lock().unwrap().recv_timeout(Duration::from_secs(20)).ok().map(|_| (s.path.clone(), ())))
        };
        let (read, lost) = read_sides(vec![side(Some(0), "here"), side(None, "there")], true, &meet, &|| false, &mut |_, _| {}).unwrap();
        assert_eq!(lost, []);
        let mut got: Vec<_> = read.iter().map(|(s, _)| (s.path.as_str(), s.sum.as_str())).collect();
        got.sort_unstable();
        assert_eq!(got, [("here", "here"), ("there", "there")]);
    }

    // The caller's stop reaches the files being read on both sides.
    #[test]
    fn reading_two_disks_stops_midway() {
        let begun = AtomicUsize::new(0);
        let slow = |_: &Side, stop: &dyn Fn() -> bool, _: &mut dyn FnMut(u64)| {
            begun.fetch_add(1, Ordering::Relaxed);
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(20) {
                if stop() {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            panic!("not stopped");
        };
        let (stop, t) = (|| begun.load(Ordering::Relaxed) == 2, Instant::now());
        assert!(read_sides::<()>(vec![side(Some(0), "a"), side(None, "b")], true, &slow, &stop, &mut |_, _| {}).is_none());
        assert!(t.elapsed() < Duration::from_secs(15));
    }

    // A file that fails or trips the reader is the only one lost, and no byte is counted twice.
    #[test]
    fn one_unread_file_loses_no_other() {
        let one = |s: &Side, _: &dyn Fn() -> bool, each: &mut dyn FnMut(u64)| {
            each(3);
            match s.path.as_str() {
                "bad" => return Some(None),
                "trips" => panic!("on purpose"),
                _ => each(5),
            }
            Some(Some((format!("sum of {}", s.path), ())))
        };
        for together in [false, true] {
            let files = vec![side(Some(0), "a"), side(Some(1), "bad"), side(Some(2), "c"), side(None, "trips"), side(None, "e")];
            let mut told = Vec::new();
            let (read, mut lost) = read_sides(files, together, &one, &|| false, &mut |_, b| told.push(b)).unwrap();
            lost.sort_unstable();
            assert_eq!(lost, [(None, 5), (Some(1), 5)], "{together}");
            let mut got: Vec<_> = read.iter().map(|(s, _)| (s.row, s.sum.as_str())).collect();
            got.sort_unstable();
            assert_eq!(got, [(None, "sum of e"), (Some(0), "sum of a"), (Some(2), "sum of c")], "{together}");
            if !together {
                assert_eq!(told, [0, 3, 5, 5, 8, 10, 13, 15, 15, 18, 20, 23, 25]);
            }
        }
    }

    // As canonicalize gives them: C: and D: are partitions of one disk, E: a card, F: a DVD with the card's number.
    #[test]
    fn which_folders_are_on_different_disks() {
        let disk = |c: char| match c {
            'C' | 'D' => Some((7, 0)),
            'E' => Some((7, 1)),
            'F' => Some((2, 1)),
            _ => None,
        };
        let cases = [
            (r"\\?\C:\Photos", r"\\?\E:\DCIM", true),
            (r"\\?\c:\Photos", r"\\?\e:\", true),
            (r"\\?\E:\", r"\\?\F:\", true),
            (r"\\?\C:\a", r"\\?\C:\b", false),
            (r"\\?\C:\a", r"\\?\D:\b", false),
            (r"\\?\C:\a", r"\\?\X:\b", false), // no number to be had
            (r"\\?\X:\a", r"\\?\Y:\b", false),
            (r"\\?\E:\DCIM", r"\\?\UNC\nas\photos", true),
            (r"\\?\UNC\nas\a", r"\\?\UNC\other\b", false),
            (r"\\?\Volume{0a1b}\a", r"\\?\E:\DCIM", false),
            (r"\\?\Volume{0a1b}\a", r"\\?\UNC\nas\photos", false),
            (r"C:\a", r"\\?\E:\", false),
        ];
        for (a, b, want) in cases {
            assert_eq!((apart(a, b, &disk), apart(b, a, &disk)), (want, want), "{a} {b}");
        }
    }

    #[test]
    fn already_there_selects_only_unchanged_files() {
        let rows = [("b", Have::Yes(5)), ("a", Have::Yes(7)), ("grown", Have::Yes(5)), ("new", Have::No), ("odd", Have::Unsure), ("gone", Have::Yes(9)), ("X", Have::No)].map(|(n, h)| (n.to_string(), h));
        let items = [("a", 7), ("b", 5), ("grown", 6), ("new", 1), ("odd", 2), ("x", 3), ("X", 3)].map(|(n, s)| (n.to_string(), Some(s), None));
        assert_eq!(have_hits(&rows, &items), (vec![0, 1], HaveCount { yes: 2, bytes: 12, no: 2, unsure: 2 }));
    }

    #[test]
    fn already_there_notes_both_languages() {
        let c = |yes, no, unsure| HaveCount { yes, bytes: 2048, no, unsure };
        assert_eq!(have_note(false, 1, c(2, 14, 0), false, false), "Selected 2 files already in pane 2 (2.0 KB) · 14 not there");
        assert_eq!(have_note(true, 1, c(2, 14, 0), false, false), "패널 2에 이미 있는 파일 2개 선택 (2.0 KB) · 없는 파일 14개");
        // not all of it seen: never "not there"
        assert_eq!(have_note(false, 0, c(1, 3, 4), true, true), "Selected 1 file already in pane 1 (2.0 KB) · 3 not found · 4 couldn't be checked · only partly checked · filter on");
        assert_eq!(have_note(true, 0, c(1, 3, 4), true, true), "패널 1에 이미 있는 파일 1개 선택 (2.0 KB) · 찾지 못함 3개 · 확인 못 함 4개 · 일부만 확인 · 필터 적용 중");
        assert_eq!(have_note(false, 1, c(0, 3, 0), false, false), "No files with the same content found in pane 2 · 3 not there");
        assert_eq!(have_note(true, 1, c(0, 0, 0), false, false), "이 폴더에 확인할 파일이 없습니다");
    }

    fn it(name: &str, sum: &str, size: u64, time: Option<u64>) -> DupItem {
        DupItem { name: name.into(), sum: sum.into(), size, time, id: None }
    }

    fn link(name: &str, time: u64, id: Id) -> DupItem {
        DupItem { id: Some(id), ..it(name, "h", 100, Some(time)) }
    }

    // Hard links of one file are one unit: never a group by themselves, all selected or all kept together, and
    // they free space only when every name of the file is in the folder.
    #[test]
    fn hard_links_are_not_copies() {
        let (a, b, out) = ((1, 7, 2), (1, 8, 2), (1, 9, 3)); // `out` has a third name outside the folder
        let cases: [(&[DupItem], &[usize], usize, u64); 5] = [
            (&[link("x", 1, a), link("y", 2, a)], &[], 0, 0),
            // the kept one (oldest) is a real copy: both links selected, and their one file freed
            (&[link("x", 2, a), link("y", 3, a), it("z", "h", 100, Some(1))], &[0, 1], 1, 100),
            // a link is the oldest: its whole unit stays, the copy goes
            (&[link("x", 1, a), link("y", 3, a), it("z", "h", 100, Some(2))], &[2], 1, 100),
            // a unit with a name outside the folder is selected but frees nothing
            (&[it("z", "h", 100, Some(1)), link("x", 2, out), link("y", 3, out)], &[1, 2], 1, 0),
            // two files each with two links: one unit kept, the other freed once
            (&[link("x", 1, a), link("y", 2, a), link("p", 3, b), link("q", 4, b)], &[2, 3], 1, 100),
        ];
        for (k, (items, pick, groups, bytes)) in cases.into_iter().enumerate() {
            assert_eq!(dup_marks(items), (pick.to_vec(), groups, bytes), "case {k}");
        }
        // a link count read differently for one name still makes one unit
        assert_eq!(dup_marks(&[link("x", 1, (1, 7, 2)), link("y", 2, (1, 7, 3))]), (vec![], 0, 0));
    }

    // On a real disk: two hard links of a file get the same id, a copy none (it has one name).
    #[test]
    fn hard_link_ids_on_disk() {
        let dir = std::env::temp_dir().join(format!("grids-dupes-links-{}", std::process::id()));
        _ = std::fs::create_dir_all(&dir);
        let (a, b, c) = (dir.join("a.txt"), dir.join("b.txt"), dir.join("c.txt"));
        std::fs::write(&a, b"abc").unwrap();
        std::fs::copy(&a, &c).unwrap();
        let id = |p: &Path| std::fs::File::open(p).ok().and_then(|f| file_id(&f));
        // a temp folder that is not NTFS can't hold hard links: that part is skipped there
        if std::fs::hard_link(&a, &b).is_ok() {
            let (ia, ib) = (id(&a), id(&b));
            assert!(ia.is_some_and(|x| x.2 == 2), "{ia:?}");
            assert_eq!(ia, ib);
        }
        assert_eq!(id(&c), None);
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicates_keep_one_of_each() {
        let items = [
            it("report (1).pdf", "aa", 100, Some(20)),
            it("report.pdf", "aa", 100, Some(10)), // oldest: kept
            it("report - Copy.pdf", "aa", 100, Some(30)),
            it("other.pdf", "bb", 100, Some(5)), // same size, other content: alone
            it("b.jpg", "cc", 7, Some(9)),
            it("a.jpg", "cc", 7, Some(9)), // same date and length: a.jpg first by name, kept
            it("IMG_1.jpg", "dd", 9, None), // date not read: counts as newest
            it("IMG_1 (2).jpg", "dd", 9, Some(50)),
            it("e1.txt", "e3", 0, Some(1)), // empty files: never
            it("e2.txt", "e3", 0, Some(2)),
            it("x.bin", "ff", 4, Some(1)),
            it("y.bin", "ff", 5, Some(1)), // same sum, other size: not a pair
        ];
        let (pick, groups, bytes) = dup_marks(&items);
        assert_eq!(pick, [0, 2, 4, 6]);
        assert_eq!(groups, 3);
        assert_eq!(bytes, 200 + 7 + 9);
        // per group exactly one left unselected
        for sum in ["aa", "cc", "dd"] {
            let left = items.iter().enumerate().filter(|(k, i)| i.sum == sum && !pick.contains(k)).count();
            assert_eq!(left, 1, "{sum}");
        }
        // a shorter name wins a tie on date
        let (p, ..) = dup_marks(&[it("photo (1).jpg", "s", 3, Some(1)), it("photo.jpg", "s", 3, Some(1))]);
        assert_eq!(p, [0]);
        assert_eq!(dup_marks(&[]), (vec![], 0, 0));
        assert_eq!(dup_marks(&[it("a", "s", 3, None)]), (vec![], 0, 0));
    }

    #[test]
    fn duplicate_notes_both_languages() {
        let en = dupes_note(false, 7, 3, 1288490189, 0, false);
        assert_eq!(en, "Selected 7 duplicate copies in 3 groups · 1.2 GB can be freed (the oldest of each kept)");
        assert_eq!(dupes_note(true, 7, 3, 1288490189, 0, false), "중복 사본 7개 선택 (3묶음) · 1.2 GB 확보 가능 (묶음마다 가장 오래된 것은 남김)");
        assert_eq!(dupes_note(false, 0, 0, 0, 0, true), "No files with the same content in this folder · filter on");
        assert_eq!(dupes_note(true, 0, 0, 0, 0, true), "이 폴더에 내용이 같은 파일이 없습니다 · 필터 적용 중");
        assert!(dupes_note(false, 1, 1, 5, 2, false).contains(" · 2 left out"));
        assert!(dupes_note(false, 1, 1, 5, 0, false).starts_with("Selected 1 duplicate copy in 1 group · "));
        assert!(dupes_note(false, 2, 1, 5, 0, false).starts_with("Selected 2 duplicate copies in 1 group · "));
        assert!(dupes_note(true, 1, 1, 5, 2, false).contains(" · 2개는 읽지 못해"));
    }

    // As the checksum's test: a run already stopped, or left behind on a dead share, ends at the first file's look (a
    // file that isn't there is looked at nowhere else) and gives no rows. A relay of its own.
    #[test]
    fn stopped_or_left_behind_gives_no_rows() {
        static R: WorkerRelay = WorkerRelay::new();
        fn nop(_: usize) {}
        let (nas, c) = (vol_key(r"\\nas\share\a"), vol_key(r"C:\a"));
        let paths = || vec![r"C:\grids-not-there\a".to_string()];
        assert!(R.ensure_at(0, Some(nas.clone()), nop));
        assert_eq!(dupes_run(&R, 1, 0, usize::MAX, paths()), None, "stopped before it began"); // no run has that gen
        assert!(R.busy(1, nas.clone())); // a call on the share hangs
        let later = relay_ms() + STUCK_MS + 1;
        assert!(!R.ensure_at(later, Some(nas.clone()), nop), "the share again: waits");
        assert!(R.ensure_at(later, Some(c), nop), "C: gets worker 2");
        assert_eq!(dupes_run(&R, 1, 0, DUP_GEN.load(Ordering::Relaxed), paths()), None, "left behind: nothing to post");
        assert!(!R.done(1, &nas) && !R.blocked(&nas), "the share is free again");
    }

    // The worker reports to the main window (only main_proc handles WM_DUPES); same content pairs up, a file of
    // the same size but other content gets another sum, and the finish frees the ⇄ menu item.
    #[test]
    fn duplicates_report_to_the_main_window() {
        unsafe {
            let main = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, None, None).unwrap();
            let old = app(|a| std::mem::replace(&mut a.main, main));
            let dir = std::env::temp_dir().join(format!("grids-dupes-test-{}", std::process::id()));
            _ = std::fs::create_dir_all(&dir);
            let big = vec![7u8; HEAD as usize + 10];
            let mut other = big.clone();
            *other.last_mut().unwrap() = 8; // same first 64 KiB, differs at the end
            let files: [(&str, &[u8]); 5] = [("a.txt", b"abc"), ("b.txt", b"abc"), ("c.txt", b"xyz"), ("v1.bin", &big), ("v2.bin", &other)];
            let paths: Vec<String> = files.iter().map(|(n, d)| {
                let p = dir.join(n);
                std::fs::write(&p, d).unwrap();
                p.to_string_lossy().into_owned()
            }).collect();
            assert!(dupes_busy().is_none());
            assert!(begin(0, "x".into(), paths));
            assert!(dupes_busy().is_some());
            let gen = job().gen;
            let (mut to, mut fin, until) = (Vec::new(), false, Instant::now() + Duration::from_secs(5));
            while !fin && Instant::now() < until {
                let mut m = MSG::default();
                if PeekMessageW(&mut m, None, WM_DUPES, WM_DUPES, PM_REMOVE).as_bool() {
                    to.push(m.hwnd);
                    fin = m.wParam.0 == gen && m.lParam.0 == 1;
                } else {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            let done = finish(gen);
            app(|a| a.main = old);
            _ = std::fs::remove_dir_all(&dir);
            _ = DestroyWindow(main);
            assert!(fin, "no finished WM_DUPES within 5 s");
            assert!(to.iter().all(|&h| h == main));
            let rows = done.expect("the run that finished").rows;
            let sum = |n: &str| rows.iter().find(|(p, _)| base_name(p) == n).and_then(|(_, g)| g.as_ref().map(|g| g.0.clone()));
            assert_eq!(sum("a.txt"), sha256_hex(b"abc"));
            assert_eq!(sum("a.txt"), sum("b.txt"));
            assert!(sum("c.txt").is_some() && sum("c.txt") != sum("a.txt"));
            assert!(sum("v1.bin").is_some() && sum("v1.bin") != sum("v2.bin"));
            assert!(dupes_busy().is_none(), "the ⇄ menu is free again");
            assert!(finish(gen).is_none(), "a second finish is ignored");
        }
    }
}
