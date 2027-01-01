use crate::*;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::windows::fs::MetadataExt;

// ---------- status bar ----------

// Bumped by each pane's selection-change notification; part of the status key.
pub(crate) static SEL_REV: [AtomicUsize; MAXP] = [const { AtomicUsize::new(0) }; MAXP];

// The selection's file system paths, for the size worker. No disk is touched here (the UI thread): a big
// selection or a slow share used to freeze the window while each item's size was read.
// partial: something can't be counted (over 10k items, no file system path).
#[derive(Debug, PartialEq)]
pub(crate) struct Sel {
    pub(crate) paths: Vec<String>,
    pub(crate) partial: bool,
}

// n: the selection's count (None = it couldn't be read), path(k): item k's file system path.
pub(crate) fn collect_sel(n: Option<u32>, path: impl Fn(u32) -> Option<String>) -> Sel {
    let Some(n) = n else { return Sel { paths: Vec::new(), partial: true } };
    // ponytail: sums at most 10k selected items; bigger selections are marked partial
    let mut s = Sel { paths: Vec::with_capacity(n.min(10_000) as usize), partial: n > 10_000 };
    for k in 0..n.min(10_000) {
        match path(k) {
            Some(p) => s.paths.push(p),
            None => s.partial = true,
        }
    }
    s
}

// What the gathered paths belong to: (pane, folder, selected count, SEL_REV, focused row).
// The same key = the same selection, so its paths are used again instead of asked from the shell.
pub(crate) type SelKey = (usize, String, i32, usize, i32);

// Above this many selected items, a selection still changing (Shift+PgDn held) is gathered once it rests.
pub(crate) const BIG_SEL: usize = 2000;
pub(crate) const SEL_REST: Duration = Duration::from_millis(250);

#[derive(Debug, PartialEq, Clone, Copy)]
pub(crate) enum SelStep {
    Reuse,   // the stored paths are this selection's
    Collect, // ask the shell now
    Wait,    // a big selection that just changed: look again next tick
}

// cached: the stored paths have this key, sel: the selected count (big = over BIG_SEL items),
// held: how long this key was seen unchanged (None = it wasn't seen on the last look).
pub(crate) fn sel_step(cached: bool, sel: i32, held: Option<Duration>) -> SelStep {
    if cached {
        SelStep::Reuse
    } else if sel as usize <= BIG_SEL || held.is_some_and(|d| d >= SEL_REST) {
        SelStep::Collect
    } else {
        SelStep::Wait
    }
}

// The stored selection paths are dropped (F5, panes moved: SEL_REV went with them).
pub(crate) fn forget_sel(a: &mut App) {
    a.sel_cache = None;
    a.sel_seen = None;
}

pub(crate) unsafe fn selected_size(fv: &IFolderView2) -> Sel {
    let arr = fv.GetSelection(false).ok();
    let n = arr.as_ref().and_then(|a| a.GetCount().ok());
    collect_sel(n, |k| Some(pwstr(arr.as_ref()?.GetItemAt(k).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?)))
}

// The " (…)" after "n selected". job: the worker's (bytes, done, partial, a folder met), None = no path to sum.
// While it runs with nothing summed and no folder met yet (files on a local disk: done in moments) nothing shows,
// so the line doesn't blink "calculating"; a folder or bytes so far show as before.
// last: the size this one folder had when it was last fully counted; while it is counted again that shows, as is.
// cloud: the bytes of it only in the cloud (online-only), told once counted to the end.
pub(crate) fn size_text(ko: bool, job: Option<(u64, bool, bool, bool)>, collect_partial: bool, last: Option<u64>, cloud: u64) -> String {
    let (bytes, done, partial, dirs) = job.unwrap_or((0, true, false, false));
    let partial = partial || collect_partial;
    if !done {
        if let Some(b) = last {
            return if ko { format!(" (지난번 {} · 다시 세는 중…)", human(b)) } else { format!(" (last {} · recounting…)", human(b)) };
        }
        return match bytes {
            0 if !dirs => String::new(),
            0 => (if ko { " (계산 중…)" } else { " (calculating…)" }).into(),
            b => format!(" ({}…)", human(b)),
        };
    }
    // "all" only when every byte was counted: a partial count can't say that
    let online = match cloud {
        0 => String::new(),
        c if c == bytes && !partial => (if ko { " · 모두 온라인 전용" } else { " · all online-only" }).into(),
        c => format!(" · {} {}", human(c), if ko { "온라인 전용" } else { "online-only" }),
    };
    match (bytes, partial) {
        (0, false) if !dirs => String::new(),
        (0, true) if !dirs => (if ko { " (크기 모름)" } else { " (size unknown)" }).into(),
        (b, true) => format!(" ({}{online}, {})", human(b), if ko { "일부만" } else { "partial" }),
        (b, false) => format!(" ({}{online})", human(b)),
    }
}

// ---------- worker relay ----------
// The free space, selection size, '›', network stamp, F3 preview, folder icon, folder usage, checksum and duplicate
// finder workers are one thread each, and a dead share can hang one call for minutes. A worker in one call over STUCK_MS on another drive or share than the request waiting is left behind
// (it ends once that call returns and posts nothing) and a fresh thread takes the requests; at most RELAY_CAP
// are left behind per kind. A request for a volume a left-behind worker hangs on waits for it to come back (a
// fresh thread would only hang there too). A fresh worker's first relay call is blocked() (the lock), so it
// never runs before the relay names it the owner.
pub(crate) const STUCK_MS: u64 = 2000;
pub(crate) const RELAY_CAP: usize = 3;

pub(crate) type Vol = Option<String>; // vol_key of what a worker is on

struct RelayState {
    busy: bool,      // the owner is in a call
    vol: Vol,        // ... for this drive or share
    stuck: Vec<Vol>, // where the left-behind workers hang, one entry each
}

pub(crate) struct WorkerRelay {
    owner: AtomicUsize,                 // the worker taking requests: 1, 2, … (0 = none started)
    beat: std::sync::atomic::AtomicU64, // the owner's last sign of life while busy, ms on relay_ms
    s: Mutex<RelayState>,
}

pub(crate) static DISK_RELAY: WorkerRelay = WorkerRelay::new();
pub(crate) static SIZE_RELAY: WorkerRelay = WorkerRelay::new();
pub(crate) static KIDS_RELAY: WorkerRelay = WorkerRelay::new();
pub(crate) static NET_RELAY: WorkerRelay = WorkerRelay::new();
pub(crate) static PEEK_RELAY: WorkerRelay = WorkerRelay::new();
pub(crate) static ICON_RELAY: WorkerRelay = WorkerRelay::new(); // address bar and tab folder icons (nav.rs icon_worker)
pub(crate) static USAGE_RELAY: WorkerRelay = WorkerRelay::new(); // folder usage, Ctrl+Shift+U (usage.rs usage_worker)
pub(crate) static HASH_RELAY: WorkerRelay = WorkerRelay::new(); // checksums (hashsum.rs hash_worker)
pub(crate) static DUPES_RELAY: WorkerRelay = WorkerRelay::new(); // duplicate files (dupes.rs dupes_worker)

pub(crate) fn relay_ms() -> u64 {
    static CLOCK: OnceLock<Instant> = OnceLock::new();
    CLOCK.get_or_init(Instant::now).elapsed().as_millis() as u64
}

// True = a fresh worker is due: the owner has shown no life for over STUCK_MS in one call (busy_since), on
// another volume than the request waiting, and fewer than `cap` are left behind already.
pub(crate) fn respawn(busy_since: Option<u64>, now: u64, busy_vol: Option<&str>, want_vol: Option<&str>, retired: usize, cap: usize) -> bool {
    busy_since.is_some_and(|t| now.saturating_sub(t) > STUCK_MS) && busy_vol != want_vol && retired < cap
}

impl WorkerRelay {
    pub(crate) const fn new() -> Self {
        WorkerRelay { owner: AtomicUsize::new(0), beat: std::sync::atomic::AtomicU64::new(0), s: Mutex::new(RelayState { busy: false, vol: None, stuck: Vec::new() }) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RelayState> {
        self.s.lock().unwrap_or_else(|e| e.into_inner())
    }

    // want = the waiting request's volume (None = nothing waits). Starts the first worker, or a fresh one in
    // place of an owner stuck elsewhere.
    pub(crate) fn ensure(&self, want: Option<Vol>, work: fn(usize)) {
        self.ensure_at(relay_ms(), want, work);
    }

    pub(crate) fn ensure_at(&self, now: u64, want: Option<Vol>, work: fn(usize)) -> bool {
        let Some(want) = want else { return false };
        let mut s = self.lock();
        let owner = self.owner.load(Ordering::Relaxed);
        if owner != 0 {
            let since = s.busy.then(|| self.beat.load(Ordering::Relaxed));
            if !respawn(since, now, s.vol.as_deref(), want.as_deref(), s.stuck.len(), RELAY_CAP) || s.stuck.contains(&want) {
                return false;
            }
        }
        let me = owner + 1;
        // the owner moves only once the thread is there: a failed spawn keeps the one there was
        if std::thread::Builder::new().spawn(move || work(me)).is_err() {
            return false;
        }
        if owner != 0 {
            let vol = s.vol.take();
            s.stuck.push(vol);
            s.busy = false;
        }
        self.owner.store(me, Ordering::Relaxed);
        true
    }

    // A worker was started at some time (false after ensure: no thread could be made).
    pub(crate) fn started(&self) -> bool {
        self.owner.load(Ordering::Relaxed) != 0
    }

    // The owner starts a call that may hang. false = left behind: not noted, done() still wants the volume before.
    pub(crate) fn busy(&self, me: usize, vol: Vol) -> bool {
        self.busy_at(me, vol, relay_ms())
    }

    fn busy_at(&self, me: usize, vol: Vol, now: u64) -> bool {
        let mut s = self.lock();
        let mine = self.owner.load(Ordering::Relaxed) == me;
        if mine {
            (s.busy, s.vol) = (true, vol);
            self.beat.store(now, Ordering::Relaxed);
        }
        mine
    }

    // A sign of life between calls (no lock: called per entry); false = left behind.
    pub(crate) fn alive(&self, me: usize) -> bool {
        let mine = self.owner.load(Ordering::Relaxed) == me;
        if mine {
            self.beat.store(relay_ms(), Ordering::Relaxed);
        }
        mine
    }

    // The call is back. false = left behind meanwhile: post nothing, wake the owner (blocked() may change)
    // and end.
    pub(crate) fn done(&self, me: usize, vol: &Vol) -> bool {
        let mut s = self.lock();
        if self.owner.load(Ordering::Relaxed) == me {
            s.busy = false;
            return true;
        }
        if let Some(k) = s.stuck.iter().position(|v| v == vol) {
            s.stuck.remove(k);
        }
        false
    }

    // A left-behind worker hangs on this volume: its requests wait.
    pub(crate) fn blocked(&self, vol: &Vol) -> bool {
        self.lock().stuck.contains(vol)
    }

    // How long the owner has shown no life in its call on this volume (None = not in one there).
    pub(crate) fn busy_for(&self, vol: &Vol) -> Option<u64> {
        let s = self.lock();
        (s.busy && s.vol == *vol).then(|| relay_ms().saturating_sub(self.beat.load(Ordering::Relaxed)))
    }
}

// A left-behind worker's goodbye: the job's lock is taken first, so an owner between its blocked() look and
// its wait can't miss the wake.
pub(crate) fn wake_owner<T>(job: &Mutex<T>, wake: &Condvar) {
    drop(job.lock().unwrap_or_else(|e| e.into_inner()));
    wake.notify_one();
}

// Each status tick (300ms): a request waiting behind a worker stuck on a dead share gets a fresh worker, even
// one asked only once (a '›' click) or skipped as already pending.
pub(crate) fn relay_tick() {
    let disk = disk_job().want.as_deref().map(vol_key);
    DISK_RELAY.ensure(disk, disk_worker);
    let size = {
        let j = size_job();
        j.target.first().filter(|_| !j.done || j.quiet).map(|p| vol_key(p))
    };
    SIZE_RELAY.ensure(size, size_worker);
    let kids = {
        let j = kids_job();
        (!j.dir.is_empty() && j.result.is_none()).then(|| vol_key(&j.dir))
    };
    KIDS_RELAY.ensure(kids, kids_worker);
    // the first folder waiting on another share than the one being read: another folder of a hung share would
    // never get a fresh worker past it, and the live shares after it would wait out the hang
    let net = {
        let j = net_job();
        j.want.iter().map(|p| vol_key(p)).find(|v| j.asking.as_ref() != Some(v))
    };
    NET_RELAY.ensure(net, net_worker);
    // folder icons: the same, the first lookup waiting on another volume than the one being looked up
    ICON_RELAY.ensure(icon_waiting(), icon_worker);
    // F3: the item shown is still being made
    let peek = {
        let j = peek_job();
        j.req.as_ref().filter(|_| j.done.is_none()).map(|r| (vol_key(&r.path), r.fetch, r.hwnd))
    };
    PEEK_RELAY.ensure(peek.as_ref().map(|p| p.0.clone()), peek_worker);
    // the popup has no timer while it loads: told here once its item's place stops (or starts again) answering
    static SHOWN_HUNG: AtomicBool = AtomicBool::new(false);
    let hung = peek.as_ref().is_some_and(|(v, fetch, _)| peek_hung(PEEK_RELAY.blocked(v), PEEK_RELAY.busy_for(v), *fetch));
    if SHOWN_HUNG.swap(hung, Ordering::Relaxed) != hung {
        if let Some((_, _, h)) = peek {
            unsafe { _ = InvalidateRect(Some(HWND(h as _)), None, false) };
        }
    }
    // folder usage: the folder still being read or summed; its window has no timer either
    let usage = usage_waiting();
    USAGE_RELAY.ensure(usage.clone(), usage_worker);
    let hung = usage.is_some_and(|v| usage_hung(USAGE_RELAY.blocked(&v), USAGE_RELAY.busy_for(&v)));
    unsafe { usage_hung_tick(hung) };
    // checksum, duplicates: a request no worker has taken yet
    HASH_RELAY.ensure(hash_waiting(), hash_worker);
    DUPES_RELAY.ensure(dupes_waiting(), dupes_worker);
}

// ---------- network folder stamps (nav.rs net_tick) ----------
// A share that sends no change notices: one worker reads each watched folder's last write time, one round trip per
// folder, and posts WM_NET_STAMP with the round's number. One round at a time; a share a left-behind worker hangs
// on is dropped from the round (not asked again while it hangs).
pub(crate) const WM_NET_STAMP: u32 = WM_APP + 75; // a round's stamps wait in NET.got

pub(crate) struct NetJob {
    round: usize,                                      // the round asked last
    want: Vec<String>,                                 // its folders not yet read
    asking: Option<Vol>,                               // the share the owner reads now
    pub(crate) got: Vec<(usize, String, Option<u64>)>, // round, folder, last write time (None: not a readable folder)
    slow: Vec<(Vol, Instant)>, // shares that held a worker over STUCK_MS and gave nothing, and when that ended
}

static NET: Mutex<NetJob> = Mutex::new(NetJob { round: 0, want: Vec::new(), asking: None, got: Vec::new(), slow: Vec::new() });
static NET_WAKE: Condvar = Condvar::new();

pub(crate) fn net_job() -> std::sync::MutexGuard<'static, NetJob> {
    NET.lock().unwrap_or_else(|e| e.into_inner())
}

// A new round of folders, unless the last one still waits to be read. The share being read now is left out (its
// answer is on the way, or it hangs: past STUCK_MS the relay leaves it behind and blocked() drops it after).
// false = nothing asked.
pub(crate) fn ask_net(dirs: Vec<String>) -> bool {
    let first = {
        let mut j = net_job();
        j.want.retain(|p| !NET_RELAY.blocked(&vol_key(p)));
        if !j.want.is_empty() {
            return false;
        }
        let busy = j.asking.clone();
        let free = |v: &Vol| !NET_RELAY.blocked(v) && (busy.is_none() || busy.as_ref() != Some(v));
        let dirs: Vec<String> = dirs.into_iter().filter(|p| free(&vol_key(p))).collect();
        let Some(first) = dirs.first().map(|p| vol_key(p)) else { return false };
        j.round += 1;
        j.want = dirs;
        first
    };
    NET_RELAY.ensure(Some(first), net_worker);
    NET_WAKE.notify_one();
    true
}

// The share `path` is on held a worker for nothing under a minute ago: a pane waiting for a folder there (nav.rs
// net_tick) doesn't ask again yet, so a server that is off doesn't hold up the looks at live shares.
pub(crate) fn net_slow(path: &str) -> bool {
    let vol = vol_key(path);
    net_job().slow.iter().any(|(v, t)| *v == vol && t.elapsed() < Duration::from_secs(60))
}

// A folder's last write time (FILETIME as one number); None when it is no folder (a .zip on the share, a folder in
// one), can't be read, or has none.
fn dir_stamp(path: &str) -> Option<u64> {
    use windows::Win32::Storage::FileSystem::{GetFileAttributesExW, GetFileExInfoStandard, FILE_ATTRIBUTE_DIRECTORY, WIN32_FILE_ATTRIBUTE_DATA};
    let mut d = WIN32_FILE_ATTRIBUTE_DATA::default();
    unsafe { GetFileAttributesExW(&HSTRING::from(path), GetFileExInfoStandard, &mut d as *mut _ as *mut core::ffi::c_void) }.ok()?;
    let t = (d.ftLastWriteTime.dwHighDateTime as u64) << 32 | d.ftLastWriteTime.dwLowDateTime as u64;
    (d.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 && t != 0).then_some(t)
}

// A worker left behind (NET_RELAY) adds nothing to got and posts nothing.
fn net_worker(me: usize) {
    loop {
        let (round, path) = {
            let mut j = net_job();
            loop {
                j.want.retain(|p| !NET_RELAY.blocked(&vol_key(p)));
                if !j.want.is_empty() {
                    let p = j.want.remove(0);
                    j.asking = Some(vol_key(&p));
                    break (j.round, p);
                }
                j = NET_WAKE.wait(j).unwrap_or_else(|e| e.into_inner());
            }
        };
        let vol = vol_key(&path);
        NET_RELAY.busy(me, vol.clone());
        let asked = Instant::now();
        let stamp = dir_stamp(&path);
        {
            let mut j = net_job();
            j.slow.retain(|s| s.0 != vol);
            if stamp.is_none() && asked.elapsed() >= Duration::from_millis(STUCK_MS) {
                j.slow.push((vol.clone(), Instant::now()));
            }
        }
        if !NET_RELAY.done(me, &vol) {
            wake_owner(&NET, &NET_WAKE);
            return;
        }
        {
            let mut j = net_job();
            j.asking = None;
            j.got.push((round, path, stamp));
        }
        tell_main(WM_NET_STAMP);
    }
}

// The selection's size is summed by one worker thread. gen changes on every new target or cancel;
// the worker drops results of an older gen and stops once DIR_GEN moves on. Selected files are looked at again
// every SIZE_AGAIN (again), so a file still being written shows its size as it grows.
#[derive(Default)]
pub(crate) struct SizeJob {
    pub(crate) gen: usize,
    pub(crate) target: Vec<String>,
    pub(crate) bytes: u64,
    pub(crate) done: bool,
    pub(crate) partial: bool,
    pub(crate) dirs: bool, // a folder was met in the target
    pub(crate) cloud: u64, // bytes of it only in the cloud (online-only), known once done
    pub(crate) at: Option<Instant>, // when the last count ended
    pub(crate) quiet: bool, // a finished size is being checked again: it stays shown (done too) meanwhile
}

pub(crate) const SIZE_AGAIN: Duration = Duration::from_secs(2);
pub(crate) const SIZE_AGAIN_MAX: usize = 100; // files; more than this wait for F5, as folders do

impl SizeJob {
    // True = a new sum is due. busy (a copy runs) or no paths cancel; the same target keeps
    // running, or keeps its result.
    pub(crate) fn want(&mut self, paths: &[String], busy: bool) -> bool {
        if busy || paths.is_empty() {
            (self.gen, self.done, self.at, self.quiet) = (self.gen + 1, false, None, false);
            self.target.clear();
            return false;
        }
        if self.target == paths {
            return false;
        }
        *self = SizeJob { gen: self.gen + 1, target: paths.to_vec(), ..Default::default() };
        true
    }

    pub(crate) fn publish(&mut self, gen: usize, bytes: u64, done: bool, partial: bool, cloud: u64) -> bool {
        if self.gen != gen {
            return false;
        }
        if self.quiet {
            if !done {
                return false;
            }
            self.quiet = false;
            if partial && !self.partial {
                self.at = Some(Instant::now());
                return false; // a file being replaced or locked just now: the whole size stays
            }
        }
        (self.bytes, self.done, self.partial, self.cloud) = (bytes, done, partial, cloud);
        self.at = done.then(Instant::now);
        true
    }

    // True = the finished size of a few local files is due to be checked again. Not while a check runs: a new gen
    // would cancel it, and on a slow disk none would ever end.
    pub(crate) fn again(&mut self, now: Instant, local: impl Fn(&str) -> bool) -> bool {
        let rested = self.at.is_some_and(|t| now.saturating_duration_since(t) >= SIZE_AGAIN);
        let few = (1..=SIZE_AGAIN_MAX).contains(&self.target.len());
        if !self.done || self.quiet || self.dirs || !rested || !few || !self.target.iter().all(|p| local(p)) {
            return false;
        }
        (self.gen, self.at, self.quiet) = (self.gen + 1, Some(now), true);
        true
    }
}

// Folder sizes counted to the end (the status line's one selected folder, the usage window's subfolders), so a folder
// picked again shows its last size at once while it is counted again. Only in memory; F5 forgets them. The oldest go
// past SIZE_MEMO_MAX; one noted again moves to the back. Keys: the path in lower case (no trailing backslash on
// either side's paths). The lock is never held across file system calls.
pub(crate) const SIZE_MEMO_MAX: usize = 512;

pub(crate) struct SizeMemo {
    items: Vec<(String, u64, bool)>, // key, bytes, partial; oldest first
}

pub(crate) fn memo_key(path: &str) -> String {
    path.to_lowercase()
}

impl SizeMemo {
    pub(crate) const fn new() -> Self {
        SizeMemo { items: Vec::new() }
    }

    pub(crate) fn get(&self, path: &str) -> Option<(u64, bool)> {
        let k = memo_key(path);
        self.items.iter().find(|(p, ..)| *p == k).map(|&(_, b, q)| (b, q))
    }

    pub(crate) fn put(&mut self, path: &str, bytes: u64, partial: bool) {
        self.forget(path);
        if self.items.len() >= SIZE_MEMO_MAX {
            self.items.drain(..=self.items.len() - SIZE_MEMO_MAX);
        }
        self.items.push((memo_key(path), bytes, partial));
    }

    pub(crate) fn forget(&mut self, path: &str) {
        let k = memo_key(path);
        self.items.retain(|(p, ..)| *p != k);
    }

    pub(crate) fn clear(&mut self) {
        self.items.clear();
    }
}

static SIZE_MEMO: Mutex<SizeMemo> = Mutex::new(SizeMemo::new());

pub(crate) fn size_memo() -> std::sync::MutexGuard<'static, SizeMemo> {
    SIZE_MEMO.lock().unwrap_or_else(|e| e.into_inner())
}

// What the worker learnt about a one-item target counted to the end: a folder's size is noted; anything else
// (gone, a file of that name, a drive root) drops what was noted for that path.
pub(crate) fn memo_result(memo: &mut SizeMemo, target: &[String], bytes: u64, partial: bool, dir: bool) {
    let [p] = target else { return };
    if dir {
        memo.put(p, bytes, partial);
    } else {
        memo.forget(p);
    }
}

pub(crate) static DIR_SIZE: Mutex<SizeJob> = Mutex::new(SizeJob { gen: 0, target: Vec::new(), bytes: 0, done: false, partial: false, dirs: false, cloud: 0, at: None, quiet: false });
pub(crate) static DIR_WAKE: Condvar = Condvar::new();
pub(crate) static DIR_GEN: AtomicUsize = AtomicUsize::new(0); // copy of DIR_SIZE.gen, read without the lock
// The main window, for the workers' "done" messages (0 = not known yet).
pub(crate) static STATUS_MAIN: AtomicUsize = AtomicUsize::new(0);
pub(crate) const WM_SIZE_DONE: u32 = WM_APP + 62; // the selection's size is summed: the status line shows it now
pub(crate) const WM_DISK_DONE: u32 = WM_APP + 63; // a free space answer is in DISK.got

pub(crate) fn size_job() -> std::sync::MutexGuard<'static, SizeJob> {
    DIR_SIZE.lock().unwrap_or_else(|e| e.into_inner())
}

// The selection whose size is still being summed (none when done or idle).
pub(crate) fn size_summing() -> Vec<String> {
    let j = size_job();
    if j.done { Vec::new() } else { j.target.clone() }
}

pub(crate) fn want_size(paths: &[String], busy: bool) {
    let mut j = size_job();
    let fresh = j.want(paths, busy);
    DIR_GEN.store(j.gen, Ordering::Relaxed);
    drop(j);
    if fresh {
        SIZE_RELAY.ensure(Some(sel_vol(paths)), size_worker);
        DIR_WAKE.notify_one();
    }
}

// Each status tick: files that stay selected are checked again while Grids is on screen and no copy runs. Every path
// must be local (search results can mix drives): a dead share is never asked over and over.
unsafe fn size_again(main: HWND) {
    if IsIconic(main).as_bool() || !IsWindowVisible(main).as_bool() || COPYING.load(Ordering::Relaxed) > 0 {
        return;
    }
    let mut j = size_job();
    if j.again(Instant::now(), |p| !remote_path(p)) {
        size_go(j);
    }
}

// Online-only files were downloaded (fetch.rs, on its worker): the selection is counted again, folders too, with the
// finished size staying meanwhile.
pub(crate) fn size_recount() {
    let mut j = size_job();
    if !j.target.is_empty() {
        (j.gen, j.quiet) = (j.gen + 1, j.done);
        size_go(j);
    }
}

fn size_go(j: std::sync::MutexGuard<'static, SizeJob>) {
    DIR_GEN.store(j.gen, Ordering::Relaxed);
    let vol = sel_vol(&j.target);
    drop(j);
    SIZE_RELAY.ensure(Some(vol), size_worker);
    DIR_WAKE.notify_one();
}

// The volume a selection is on (its first path's; a selection comes from one folder).
pub(crate) fn sel_vol(target: &[String]) -> Vol {
    target.first().and_then(|p| vol_key(p))
}

fn tell_main(msg: u32) {
    let main = STATUS_MAIN.load(Ordering::Relaxed);
    if main != 0 {
        _ = unsafe { PostMessageW(Some(HWND(main as _)), msg, WPARAM(0), LPARAM(0)) };
    }
}

// Windows' background processing mode for this thread (as indexers and virus scans use): its disk reads go at very
// low priority and the pages it reads sit low in the memory cache; its CPU priority drops too. Err when the thread
// already is (on) or isn't (off) in it, which callers ignore.
pub(crate) fn bg_mode(on: bool) -> windows::core::Result<()> {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_MODE_BACKGROUND_END};
    unsafe { SetThreadPriority(GetCurrentThread(), if on { THREAD_MODE_BACKGROUND_BEGIN } else { THREAD_MODE_BACKGROUND_END }) }
}

// A folder count that ends within this stays at normal priority (a small folder's size isn't held back on a
// busy disk); a longer one goes into background mode.
pub(crate) const BG_AFTER: Duration = Duration::from_secs(1);

// Background mode once `after` has passed, checked at tick(); back to normal when dropped, always. Locks shared
// with the UI thread are taken outside it, or inside normal() (a low-priority thread holding one on a busy CPU
// would stall the window).
pub(crate) struct BgLater {
    since: Instant,
    after: Duration,
    on: std::cell::Cell<bool>,
}

impl BgLater {
    pub(crate) fn new(after: Duration) -> Self {
        let bg = BgLater { since: Instant::now(), after, on: std::cell::Cell::new(false) };
        bg.tick(); // no wait: background from the start
        bg
    }

    // Called holding no lock the UI thread takes.
    pub(crate) fn tick(&self) {
        if !self.on.get() && self.since.elapsed() >= self.after {
            _ = bg_mode(true);
            self.on.set(true);
        }
    }

    // f at normal priority (a lock the UI thread also takes), then back to background mode if it was in it.
    pub(crate) fn normal<R>(&self, f: impl FnOnce() -> R) -> R {
        if !self.on.get() {
            return f();
        }
        _ = bg_mode(false);
        let r = f();
        _ = bg_mode(true);
        r
    }
}

impl Drop for BgLater {
    fn drop(&mut self) {
        _ = bg_mode(false);
    }
}

// The file pages this thread reads go into the memory cache at low priority, so a long read-once job (checksums,
// duplicates, content search) doesn't push other apps' cached data out. Speed is unchanged; failure is ignored.
pub(crate) fn low_mem_priority() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadInformation, ThreadMemoryPriority, MEMORY_PRIORITY_INFORMATION, MEMORY_PRIORITY_LOW};
    let info = MEMORY_PRIORITY_INFORMATION { MemoryPriority: MEMORY_PRIORITY_LOW };
    _ = unsafe { SetThreadInformation(GetCurrentThread(), ThreadMemoryPriority, &info as *const _ as _, size_of::<MEMORY_PRIORITY_INFORMATION>() as u32) };
}

// Lives until the process ends, or until SIZE_RELAY leaves it behind. The lock is never held across file
// system calls. A walk past BG_AFTER goes on in background mode (BgLater): a count nobody asked for yields the
// disk to the panels' listings; the progress lock is taken at normal priority.
// Stuck = no stop() look (one per path and entry, also while paused) for STUCK_MS, so a big folder still being
// walked or a sum paused by a copy is never taken for stuck.
pub(crate) fn size_worker(me: usize) {
    let mut seen = 0;
    loop {
        let (gen, target) = {
            let mut j = size_job();
            while j.target.is_empty() || j.gen == seen || SIZE_RELAY.blocked(&sel_vol(&j.target)) {
                j = DIR_WAKE.wait(j).unwrap_or_else(|e| e.into_inner());
            }
            (j.gen, j.target.clone())
        };
        seen = gen;
        let vol = sel_vol(&target);
        SIZE_RELAY.busy(me, vol.clone());
        let stop = || !SIZE_RELAY.alive(me) || DIR_GEN.load(Ordering::Relaxed) != gen;
        // a copy only pauses the sum; the status line cancels it when it sees the copy
        let paused = || COPYING.load(Ordering::Relaxed) > 0;
        let tell = |b, done, p, d, c| {
            let mut j = size_job();
            let ok = j.publish(gen, b, done, p, c);
            if ok {
                j.dirs |= d;
            }
            ok
        };
        // only the end is posted; progress waits for the status tick
        // cancelled (None): what was noted stays; a finished count is right even if the selection moved on
        let sum = {
            let bg = BgLater::new(BG_AFTER);
            let mut progress = |b, p, d| {
                bg.normal(|| _ = tell(b, false, p, d, 0));
                bg.tick();
            };
            sel_bytes(&target, &stop, &paused, &mut progress)
        }; // bg dropped: normal priority again before the relay, memo and last tell locks
        if !SIZE_RELAY.done(me, &vol) {
            wake_owner(&DIR_SIZE, &DIR_WAKE);
            return;
        }
        if let Some((b, p, d, c)) = sum {
            memo_result(&mut size_memo(), &target, b, p, d);
            if tell(b, true, p, d, c) {
                tell_main(WM_SIZE_DONE);
            }
        }
    }
}

// What a selected path is, following links as before.
#[derive(Debug, PartialEq)]
pub(crate) enum SelKind {
    File(u64, bool), // its size; only in the cloud (online-only)
    Dir,
    Unknown, // a drive or share root (its size is the free-space part), gone or unreadable
}

// cloud_only as a file's own handle reports its attributes (std::fs::metadata / symlink_metadata): RECALL_ON_OPEN's
// value is FILE_ATTRIBUTE_EA there (WSL permissions, code-integrity caches on .exe), so only OFFLINE and
// RECALL_ON_DATA_ACCESS count. A folder listing (read_dir's DirEntry, FindFirstFile) keeps cloud_only. Where
// std::fs::metadata falls back to FindFirstFile (sharing violation, access denied) the file can't be read anyway,
// so missing a RECALL_ON_OPEN there is harmless. Only attributes: nothing is downloaded.
pub(crate) fn held_cloud_only(attr: u32) -> bool {
    cloud_only(attr & !0x4_0000)
}

pub(crate) fn sel_kind(p: &str) -> SelKind {
    match std::fs::metadata(p) {
        Ok(m) if m.is_dir() && Path::new(p).parent().is_some() => SelKind::Dir,
        Ok(m) if m.is_file() => SelKind::File(m.len(), held_cloud_only(m.file_attributes())),
        _ => SelKind::Unknown,
    }
}

// A selected file's (size, online-only) by its (folder, name), as its folder's listing gives them.
pub(crate) type ListedSizes<'a> = HashMap<(&'a Path, &'a OsStr), (u64, bool)>;

// A listing is given up past this many entries per selected name (a few files of a huge folder).
const LIST_PER_SEL: usize = 500;

// Each folder with more than SIZE_AGAIN_MAX selected names is listed once: std::fs::metadata opens the file, a few
// round trips each on a NAS, while the listing already has every size. Only plain files whose name is exactly as
// listed are in the result, by dir_bytes_cloud's rules; the rest (folders, links, gone, another case, a folder that
// couldn't be listed or was cut off) is left to sel_kind. None = go() turned false; asked before each folder and
// entry. progress() every 2000 entries or 200ms.
// shortcut: a listing can lag behind for a file being written, a hard link changed under another name or an
// online-only file just downloaded (as a selected folder's size does); ask sel_kind for those if that ever matters.
pub(crate) fn listed_sizes<'a>(target: &'a [String], go: &dyn Fn() -> bool, progress: &mut dyn FnMut()) -> Option<ListedSizes<'a>> {
    let mut picked: HashMap<&Path, HashSet<&OsStr>> = HashMap::new();
    for p in target.iter().map(Path::new) {
        if let (Some(dir), Some(name)) = (p.parent(), p.file_name()) {
            picked.entry(dir).or_default().insert(name);
        }
    }
    let (mut sizes, mut n, mut last) = (ListedSizes::new(), 0usize, Instant::now());
    for (dir, names) in picked.into_iter().filter(|(_, names)| names.len() > SIZE_AGAIN_MAX) {
        if !go() {
            return None;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        let mut left = names.len();
        for e in until_err(rd, &mut false).take(names.len() * LIST_PER_SEL) {
            if !go() {
                return None;
            }
            if let Some(&name) = names.get(e.file_name().as_os_str()) {
                if let (true, Ok(m)) = (e.file_type().is_ok_and(|t| t.is_file()), e.metadata()) {
                    sizes.insert((dir, name), (m.len(), cloud_only(m.file_attributes())));
                }
                left -= 1;
                if left == 0 {
                    break;
                }
            }
            n += 1;
            if n % 2000 == 0 || last.elapsed().as_millis() >= 200 {
                progress();
                last = Instant::now();
            }
        }
    }
    Some(sizes)
}

// The selection's (bytes, partial, folder met, online-only bytes): files by their size (listed_sizes, else one by
// one), folders walked (dir_bytes_cloud), anything else partial. None = `stop` turned true; checked before each path, also while `paused`. progress(bytes, partial,
// folder met) every 2000 paths or 200ms, as each folder starts and while it walks.
pub(crate) fn sel_bytes(target: &[String], stop: &dyn Fn() -> bool, paused: &dyn Fn() -> bool, progress: &mut dyn FnMut(u64, bool, bool)) -> Option<(u64, bool, bool, u64)> {
    let go = || {
        while paused() && !stop() {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        !stop()
    };
    let (mut total, mut partial, mut dirs, mut cloud, mut last) = (0, false, false, 0, Instant::now());
    let listed = listed_sizes(target, &go, &mut || progress(total, partial, dirs))?;
    for (k, p) in target.iter().enumerate() {
        if !go() {
            return None;
        }
        let path = Path::new(p);
        let known = path.parent().zip(path.file_name()).and_then(|at| listed.get(&at));
        match known.map_or_else(|| sel_kind(p), |&(n, c)| SelKind::File(n, c)) {
            SelKind::File(n, c) => {
                total += n;
                cloud += if c { n } else { 0 };
            }
            SelKind::Dir => {
                dirs = true;
                progress(total, partial, true);
                let (base, was) = (total, partial);
                let (b, q, c) = dir_bytes_cloud(path, stop, paused, &mut |b, q| progress(base + b, was || q, true))?;
                (total, partial, cloud) = (total + b, partial || q, cloud + c);
            }
            SelKind::Unknown => partial = true,
        }
        if (k + 1) % 2000 == 0 || last.elapsed().as_millis() >= 200 {
            progress(total, partial, dirs);
            last = Instant::now();
        }
    }
    Some((total, partial, dirs, cloud))
}

// Free space is asked by one worker too: a dead share can hang the call (DISK_RELAY then starts a fresh one
// for another drive). Only the newest request waits;
// got is the last answer, (path asked, (free, total) or None = failed).
// asking = the path the worker is on now, at = when `got` came (a path just answered is not asked again).
pub(crate) struct DiskJob {
    pub(crate) want: Option<String>,
    pub(crate) got: Option<(String, Option<(u64, u64)>)>,
    asking: Option<String>,
    at: Option<std::time::Instant>,
}

static DISK: Mutex<DiskJob> = Mutex::new(DiskJob { want: None, got: None, asking: None, at: None });
static DISK_WAKE: Condvar = Condvar::new();

fn disk_job() -> std::sync::MutexGuard<'static, DiskJob> {
    DISK.lock().unwrap_or_else(|e| e.into_inner())
}

// "C:" when `path` starts with a drive letter; a shell path like "::{…}" (This PC) is not a drive.
fn drive(path: &str) -> Option<&str> {
    drive_letter(path).map(|_| &path[..2])
}

// The drive ("c:") or share ("\\server\share") a path is on, lower case; None = neither (no free space shown).
pub(crate) fn vol_key(path: &str) -> Option<String> {
    if let Some(d) = drive(path) {
        return Some(d.to_lowercase());
    }
    let mut it = path.strip_prefix(r"\\")?.split('\\');
    let (server, share) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
    Some(format!(r"\\{server}\{share}").to_lowercase())
}

fn disk_label(path: &str) -> String {
    drive(path).map_or_else(|| tr("Network", "네트워크").to_string(), str::to_string)
}

// The last answer for the drive or share `path` is on, kept while a new one is asked (no blink on the same
// drive); another drive or share starts empty.
fn known_disk(path: &str) -> Option<(String, u64, u64)> {
    let v = vol_key(path)?;
    let j = disk_job();
    let (p, got) = j.got.as_ref()?;
    let (free, total) = got.filter(|_| vol_key(p).as_ref() == Some(&v))?;
    Some((disk_label(path), free, total))
}

// Not asked again while the same path is pending or being asked, or was answered under a second ago: a
// folder whose item count keeps changing would otherwise chain answer -> status_base -> ask on the UI thread.
fn ask_disk(path: &str) {
    {
        let mut j = disk_job();
        let fresh = j.got.as_ref().is_some_and(|(p, _)| p == path) && j.at.is_some_and(|t| t.elapsed().as_millis() < 1000);
        if j.want.as_deref() == Some(path) || j.asking.as_deref() == Some(path) || fresh {
            return;
        }
        j.want = Some(path.to_string());
    }
    DISK_RELAY.ensure(Some(vol_key(path)), disk_worker);
    DISK_WAKE.notify_one();
}

// A worker left behind (DISK_RELAY) touches neither got, asking nor at, and posts no WM_DISK_DONE.
fn disk_worker(me: usize) {
    loop {
        let path = {
            let mut j = disk_job();
            loop {
                if let Some(p) = j.want.take_if(|p| !DISK_RELAY.blocked(&vol_key(p))) {
                    j.asking = Some(p.clone());
                    break p;
                }
                j = DISK_WAKE.wait(j).unwrap_or_else(|e| e.into_inner());
            }
        };
        let vol = vol_key(&path);
        DISK_RELAY.busy(me, vol.clone());
        let (mut free, mut total) = (0, 0);
        let ok = unsafe { GetDiskFreeSpaceExW(&HSTRING::from(path.as_str()), Some(&mut free), Some(&mut total), None) }.is_ok();
        if !DISK_RELAY.done(me, &vol) {
            wake_owner(&DISK, &DISK_WAKE);
            return;
        }
        {
            let mut j = disk_job();
            j.got = Some((path, ok.then_some((free, total))));
            j.asking = None;
            j.at = Some(std::time::Instant::now());
        }
        tell_main(WM_DISK_DONE);
    }
}

// WM_DISK_DONE on the main window: the answer counts while the active pane is on that drive or share and
// no copy runs (the line shows the copy then). The drive zone is set here: status_base only runs on a change.
pub(crate) unsafe fn disk_done() {
    let Some((p, got)) = disk_job().got.clone() else { return };
    // a local drive's button bar takes the answer whatever the status line does with it (set_space skips others),
    // but only a good answer for the drive's root: a folder's answer can fail while the drive is fine (the folder
    // was deleted or locked) or be another volume's (a mounted folder or junction). The space worker covers the rest.
    if let (Some((c, rest)), Some(v)) = (drive_letter(&p), got) {
        if matches!(rest, "" | "\\" | "/") {
            if app(|a| a.locked >> (c - b'A') & 1 != 0) {
                ask_space(false); // unlocked meanwhile: space_msg opens what waited for it
            } else {
                set_space(c, Some(v), false);
            }
        }
    }
    if COPYING.load(Ordering::Relaxed) > 0 {
        return;
    }
    let fresh = app(|a| {
        let cur = &a.s.paths[a.s.active];
        let v = vol_key(cur);
        if v.is_none() || v != vol_key(&p) {
            return false;
        }
        a.status_base.3 = got.map(|(free, total)| (disk_label(cur), free, total));
        true
    });
    if fresh {
        update_status();
    }
}

/// A folder listing's entries up to its first error, `cut` set then: a drive or share that dropped off midway
/// gives the same error for ever, so skipping errors (`flatten`) would never end.
pub(crate) fn until_err<'a, T: 'a>(list: impl Iterator<Item = std::io::Result<T>> + 'a, cut: &'a mut bool) -> impl Iterator<Item = T> + 'a {
    list.map_while(move |e| e.map_err(|_| *cut = true).ok())
}

// Bytes under `root`, not following links or junctions. Unreadable parts set the flag and are skipped.
// None = `stop` turned true. Checked before each directory read and each entry, also while `paused`;
// a single read_dir/metadata call that hangs (a dead share) still has to return first.
// Only the tests ask for it: the usage window has its own walk (usage_walk), held to the same sums.
#[cfg(test)]
pub(crate) fn dir_bytes(root: &Path, stop: &dyn Fn() -> bool, paused: &dyn Fn() -> bool, progress: &mut dyn FnMut(u64, bool)) -> Option<(u64, bool)> {
    dir_bytes_cloud(root, stop, paused, progress).map(|(b, q, _)| (b, q))
}

// dir_bytes, and how many of those bytes are only in the cloud (online-only), from the attributes the folder
// listing already gives: no file is opened, so nothing is downloaded.
pub(crate) fn dir_bytes_cloud(root: &Path, stop: &dyn Fn() -> bool, paused: &dyn Fn() -> bool, progress: &mut dyn FnMut(u64, bool)) -> Option<(u64, bool, u64)> {
    let go = || {
        while paused() && !stop() {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        !stop()
    };
    match std::fs::symlink_metadata(root) {
        Ok(m) if m.is_dir() => {}
        Ok(m) => {
            let b = if m.is_file() { m.len() } else { 0 };
            return Some((b, false, if held_cloud_only(m.file_attributes()) { b } else { 0 }));
        }
        Err(_) => return Some((0, true, 0)),
    }
    let (mut sum, mut partial, mut cloud, mut n, mut last) = (0, false, 0, 0usize, Instant::now());
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if !go() {
            return None;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            partial = true;
            continue;
        };
        for e in rd {
            if !go() {
                return None;
            }
            let Ok(e) = e else {
                partial = true;
                break; // as until_err
            };
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                Ok(t) if t.is_file() => match e.metadata() {
                    Ok(m) => {
                        sum += m.len();
                        cloud += if cloud_only(m.file_attributes()) { m.len() } else { 0 };
                    }
                    Err(_) => partial = true,
                },
                Ok(_) => {} // a link or junction
                Err(_) => partial = true,
            }
            n += 1;
            if n % 2000 == 0 || last.elapsed().as_millis() >= 200 {
                progress(sum, partial);
                last = Instant::now();
            }
        }
    }
    Some((sum, partial, cloud))
}

// F5 in a file list: the shell reloads it, and the selection is summed again (no last sizes meanwhile).
pub(crate) fn resum_sizes() {
    size_memo().clear();
    want_size(&[], true);
    app(|a| {
        a.status_key.clear();
        forget_sel(a);
    });
}

// Polled by a 300ms timer; the expensive parts only run when the active pane's state changed.
// Other ticks only merge the folder size worker's progress into the stored text.
pub(crate) unsafe fn update_status() {
    mark_drive();
    relay_tick();
    taskbar_progress(); // a checksum's or duplicate search's progress comes through here at once
    // the same value as a bar on the line; apart from the words below, so a screen reader isn't told of every step
    let job = jobs_progress(); // outside app(): it takes the jobs' locks
    if app(|a| std::mem::replace(&mut a.status_job, job) != job) {
        status_dirty();
    }
    let (i, path, main) = app(|a| (a.s.active, a.s.paths[a.s.active].clone(), a.main));
    // no list yet (a folder still opening): the counts wait, a new note still shows and is read out
    let mut seen = None; // the list's count and whether the name filter is on, for say_dir_tick
    if let Some(fv) = view_of::<IFolderView2>(i) {
        let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0);
        let sel = fv.ItemCount(SVGIO_SELECTION).unwrap_or(0);
        let spec = filter_of(i);
        let only = hide_of(i).is_some(); // Ctrl+Shift+X
        seen = Some((n, !spec.is_empty() || only));
        // while a background copy runs, the disk is left alone (size and free space come back after)
        let busy = COPYING.load(Ordering::Relaxed) > 0;
        let awake = AWAKE.load(Ordering::Relaxed);
        // a copy joining the line or getting its turn shows at once
        let waiting = if busy { queued() } else { 0 };
        let del = own_jobs(KO.load(Ordering::Relaxed)); // their progress
        let zoom = app(|a| a.zoom);
        let rev = SEL_REV[i].load(Ordering::Relaxed);
        let key = format!("{i}|{path}|{n}|{sel}|{}|{spec}|{only}|{busy}|{del:?}|{awake}|{waiting}|{}|{zoom:?}|{rev}", fv.GetFocusedItem().unwrap_or(-1), off_set());
        // a big selection still changing isn't settled: no key is kept (not the last settled one either:
        // the selection may go back to it), so the next look runs this again
        if app(|a| a.status_key != key) {
            let settled = status_base(i, &path, main, &fv, n, sel, &spec, busy, zoom);
            app(|a| a.status_key = if settled { key } else { String::new() });
        }
        glance_tick(i, &fv); // quick view (Ctrl+Q): the focused folder into the other pane
    }
    // every pane's selected count for the ✓ chip in its address pill (paint.rs crumb_area), read outside app()
    // (a list still opening counts 0); a changed one repaints that pill and renames its address for screen readers
    let hs = app(|a| a.panes.iter().enumerate().filter_map(|(k, p)| p.as_ref().map(|p| (k, p.hwnd))).collect::<Vec<_>>());
    let counts: Vec<(usize, HWND, u32)> = hs
        .into_iter()
        .map(|(k, h)| (k, h, view_of::<IFolderView2>(k).and_then(|fv| fv.ItemCount(SVGIO_SELECTION).ok()).unwrap_or(0).max(0) as u32))
        .collect();
    let dpi = app(|a| a.dpi);
    for (k, h, n) in counts {
        let moved = app(|a| {
            let Some(p) = a.panes[k].as_mut().filter(|p| p.hwnd == h && p.sel != n) else { return false };
            p.sel = n;
            if a.crumb_hot.is_some_and(|(w, _)| w == h) {
                a.crumb_hot = None; // the crumbs may fold anew under it
            }
            true
        });
        if moved {
            _ = InvalidateRect(Some(h), Some(&addr_rect(h, dpi)), false);
            name_fields(h, k);
            // the preview's own count: a deleted pick leaves the list only a moment after the preview moved on
            if let Some(p) = app(|a| (a.peek_pane == k && !a.peek.0.is_null()).then_some(a.peek)) {
                _ = InvalidateRect(Some(p), None, false);
            }
        }
    }
    size_again(main);
    let (job, one, cloud) = {
        let j = size_job();
        let one = match j.target.as_slice() {
            [p] if !j.done => Some(p.clone()),
            _ => None,
        };
        ((!j.target.is_empty()).then_some((j.bytes, j.done, j.partial, j.dirs)), one, j.cloud)
    };
    // one item still being counted: its last full count, looked up after the job's lock is let go
    let last = one.and_then(|p| size_memo().get(&p)).map(|(b, _)| b);
    let ko = KO.load(Ordering::Relaxed);
    let focus = GetFocus();
    let hovered = status_hovered();
    let (changed, fresh, ctl) = app(|a| {
        let (head, size, mid, drive) = &a.status_base;
        let size = size.map(|p| size_text(ko, job, p, last, cloud)).unwrap_or_default();
        // a short confirmation (path copied, missing folder) leads for a few seconds in its own chip
        let saved = {
            let mut s = SAVED.lock().unwrap_or_else(|e| e.into_inner());
            s.take().map(|t| (t, SAVED_WARN.swap(false, Ordering::SeqCst)))
        };
        if let Some((saved, warn)) = saved {
            let until = Instant::now() + Duration::from_secs(5);
            a.note = Some((saved, until));
            a.lost = 0;
            if warn {
                a.note_warn = Some(until); // a worker's failure (save_note): the warning chip, as put_warn
            }
        }
        // its own end time, or longer: Windows' notification time and the mouse resting on the line (note_until).
        // The end time itself stays the note's key (a.said, a.logged, a.note_warn); the longer end is a.note_hold's.
        let now = Instant::now();
        let win = Duration::from_secs(MSG_SECS.load(Ordering::Relaxed) as u64);
        a.note_hold = a.note.as_ref().map(|(_, t)| (*t, note_until(a.note_hold, *t, win, hovered, now)));
        a.note = a.note.take().filter(|_| a.note_hold.is_some_and(|(_, end)| now < end));
        if a.note.is_none() {
            a.note_hold = None;
            a.lost = 0;
            a.note_warn = None;
        }
        // every zone's value (the note, the size progress, raw free/total bytes) takes part in the compare
        // a lit menu item's help (with_menu_help) stands in the note's place while its menu is up; the note itself,
        // and whether it was read out, stay as they are. With neither, the address / filter edit being typed in says
        // what it takes (only while it really has the focus: a hidden pane or another app sends no EN_KILLFOCUS)
        let hint = a.field_help.filter(|&(e, _)| e == focus).map(|(_, id)| field_help_text(id, ko));
        let note = a.menu_help.map(str::to_string).or_else(|| a.note.as_ref().map(|(s, _)| s.clone()));
        let (note, hint) = match note {
            Some(n) => (Some(n), false),
            None => (hint.map(str::to_string), hint.is_some()),
        };
        let warn = a.menu_help.is_none() && note_is_warn(a.note.as_ref(), a.note_warn);
        let line = StatusLine { note, hint, warn, head: format!("{head}{size}"), mid: mid.clone(), drive: drive.clone() };
        // each note set anew (its own end time) is read out once, the same words too; expiry, counts and size don't
        let fresh = a.note.as_ref().filter(|n| a.said != Some(n.1)).map(|(s, t)| (s.clone(), *t));
        if let Some((_, t)) = &fresh {
            a.said = Some(*t);
        }
        // and each goes in the recent notes once, quiet ones (progress) too: its own mark, not a.said. The warning
        // is the note's own (note_is_warn), not the line's, which a lit menu item's help turns off.
        if let Some((text, t)) = a.note.as_ref().filter(|n| a.logged != Some(n.1)).map(|(s, t)| (s.clone(), *t)) {
            let failed = note_is_warn(a.note.as_ref(), a.note_warn);
            log_note(&mut a.note_log, text, std::time::SystemTime::now(), failed);
            a.logged = Some(t);
        }
        let changed = (a.status != line).then(|| {
            let words = status_speech(&line);
            a.status = line;
            words
        });
        (changed, fresh.map(|(s, _)| (s, a.note_hwnd)), a.status_hwnd)
    });
    // outside the borrow: setting the text and the event may call straight back in from a screen reader
    if let Some(words) = changed {
        if !ctl.0.is_null() {
            _ = SetWindowTextW(ctl, &HSTRING::from(words)); // the whole line, read on request
        }
        status_dirty();
    }
    // only the note itself is read out by itself, not the counts and free space around it
    if let Some((note, live)) = fresh.filter(|(_, h)| !h.0.is_null()) {
        _ = SetWindowTextW(live, &HSTRING::from(note));
        NotifyWinEvent(EVENT_OBJECT_LIVEREGIONCHANGED, live, OBJID_CLIENT.0, CHILDID_SELF as i32);
    }
    // after the note: one read out just now (a.said moved) drops the folder's words
    say_dir_tick(i, &path, seen, focus);
    note_tip_tick(hovered);
}

// ---------- the whole note in a bubble when the line cuts it short (as Explorer's and VS Code's cut names) ----------

/// The bubble between two looks (note_tip_step).
#[derive(Default)]
pub(crate) struct NoteTip {
    shown: bool,
    key: Option<Instant>,      // the failure it last showed, by its note's end time
    shut_key: Option<Instant>, // closed by a key or a click: that failure doesn't bring it back,
    shut_hover: bool,          // nor does the mouse until it leaves the line
}

/// What one look finds.
#[derive(Clone, Copy)]
pub(crate) struct NoteLook {
    pub(crate) cut: bool,             // the note isn't all on the line (note_cut)
    pub(crate) hovered: bool,         // the mouse is on the line
    pub(crate) warn: Option<Instant>, // the note is a failure's: its end time
    pub(crate) up: Option<bool>,      // a bubble is up: this one, or another (toolbar button, Shift+F1)
    pub(crate) held: bool,            // a menu, a dialog or a drag, or Grids isn't in front
}

/// Whether the bubble is up after this look: under the mouse, or by itself for a failure. Gone without this having
/// hidden it, it was closed. Told by end time, not words: a note updating in place would come back at every step.
pub(crate) fn note_tip_step(t: &mut NoteTip, now: NoteLook) -> bool {
    if t.shown && now.up != Some(true) {
        (t.shut_key, t.shut_hover) = (t.key, true);
    }
    t.shut_hover &= now.hovered;
    let wanted = (now.hovered && !t.shut_hover) || (now.warn.is_some() && now.warn != t.shut_key);
    t.shown = wanted && now.cut && !now.held && now.up != Some(false);
    if t.shown {
        t.key = now.warn;
    }
    t.shown
}

thread_local! {
    static NOTE_TIP: RefCell<NoteTip> = RefCell::new(NoteTip::default());
    // what the bubble says and where its chip is (screen), so an unchanged one isn't set again every tick
    static NOTE_TIP_SAYS: RefCell<(String, RECT)> = RefCell::new(Default::default());
}

// update_status's last step, outside app(): the bubble comes, follows the note or goes.
unsafe fn note_tip_tick(hovered: bool) {
    let (main, ctl, line, note, warn) = app(|a| {
        let warn = a.note.as_ref().filter(|_| a.status.warn).map(|n| n.1);
        (a.main, a.status_hwnd, status_rect(&geo(a)), a.status.note.clone(), warn)
    });
    if note.is_some() {
        _ = UpdateWindow(if ctl.0.is_null() { main } else { ctl }); // a note changed just now is measured as it is painted
    }
    // other words than the note's: not painted since (the window hidden), so not known to be cut
    let cut = NOTE_CUT.with_borrow(|c| c.clone()).filter(|(t, _)| note.as_ref() == Some(t));
    let (enabled, menu, busy) = hold_state(main);
    let held = defer_args(enabled, menu, busy) || GetForegroundWindow() != main || !tour_hwnd().0.is_null();
    let up = note_tip_up();
    let show = NOTE_TIP.with_borrow_mut(|t| note_tip_step(t, NoteLook { cut: cut.is_some(), hovered, warn, up, held }));
    match cut.filter(|_| show) {
        Some((words, (l, r))) => {
            let mut at = POINT { x: l, y: line.top };
            _ = ClientToScreen(main, &mut at);
            let says = (words, RECT { left: at.x, top: at.y, right: at.x + r - l, bottom: at.y + line.bottom - line.top });
            if up.is_none() || NOTE_TIP_SAYS.with_borrow(|s| *s != says) {
                // a failure's comes by itself: over the line, inside Grids, not on the taskbar or another app
                note_tip_show(&says.0, says.1, warn.is_some());
                NOTE_TIP_SAYS.set(says);
            }
        }
        None if up == Some(true) => kbd_tip_hide(),
        None => {}
    }
}

// How long an item count must stay the same before it is read out, and how long a folder may take before only its
// name is (a slow network share or a huge folder still counting: a short count would mislead). Under the 300ms
// poll, so a count held over two looks counts even when a look runs a few ms early. No items holds longer: a slow
// network folder shows 0 for a while before its first items (and the move's loading mark is already gone by then).
pub(crate) const DIR_STEADY: Duration = Duration::from_millis(250);
pub(crate) const DIR_EMPTY_STEADY: Duration = Duration::from_secs(1);
pub(crate) const DIR_GIVE_UP: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DirSay {
    Wait,
    Count,
    NameOnly,
}

// Whether a folder just moved to is read out now: its count (n, None while there is no list) was the same as the last
// look's (prev) for DIR_STEADY (DIR_EMPTY_STEADY for 0; steady: since prev was first seen) and the move is over;
// past DIR_GIVE_UP without that, the name alone.
pub(crate) fn dir_say_ready(prev: Option<i32>, n: Option<i32>, loading: bool, steady: Duration, elapsed: Duration) -> DirSay {
    let hold = if n == Some(0) { DIR_EMPTY_STEADY } else { DIR_STEADY };
    if n.is_some() && prev == n && !loading && steady >= hold {
        DirSay::Count
    } else if elapsed >= DIR_GIVE_UP {
        DirSay::NameOnly
    } else {
        DirSay::Wait
    }
}

// What a screen reader hears on moving to a folder, as a browser reads a new page's title: "Downloads · 23 items".
// n None: the name alone; no name: the count alone. With the name filter on, the count is of the items shown.
pub(crate) fn dir_speech(ko: bool, name: &str, n: Option<i32>, filtered: bool) -> String {
    let pick = |en: &str, k: &str| if ko { k } else { en }.to_string();
    let count = n.map(|n| {
        let words = match (n, filtered) {
            (0, false) => pick("empty folder", "빈 폴더"),
            (1, false) => pick("1 item", "항목 1개"),
            (_, false) => pick("{n} items", "항목 {n}개"),
            (0, true) => pick("nothing matches the name filter", "이름 필터에 맞는 항목 없음"),
            (1, true) => pick("1 item shown · name filter on", "항목 1개 표시 · 이름 필터 켜짐"),
            (_, true) => pick("{n} items shown · name filter on", "항목 {n}개 표시 · 이름 필터 켜짐"),
        };
        words.replace("{n}", &n.to_string())
    });
    [Some(name.to_string()).filter(|s| !s.is_empty()), count].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// The name filter changed in pane `i` (apply_filter): its new count to read out, in place of the one waiting (`was`).
/// A folder just moved to whose name was not read yet keeps it.
pub(crate) fn say_filtered(was: Option<&SayDir>, i: usize, path: &str, said: Option<Instant>, hold: Duration, now: Instant) -> SayDir {
    let name = was.is_some_and(|d| d.name && d.pane == i && d.path == path && d.said == said);
    SayDir { pane: i, path: path.to_string(), n: None, steady: now, start: now, hold, name, said }
}

/// One look at the list's count `n`: dir_say_ready, its clock starting once `hold` is over.
pub(crate) fn dir_look(d: &mut SayDir, n: Option<i32>, loading: bool, now: Instant) -> DirSay {
    let Some(age) = (now - d.start).checked_sub(d.hold) else { return DirSay::Wait };
    let say = dir_say_ready(d.n, n, loading, now - d.steady, age);
    if d.n != n {
        (d.n, d.steady) = (n, now);
    }
    say
}

// update_status's look at a.say_dir (a folder moved to, on_nav; filtered, apply_filter): read out once, or dropped
// without a word when the pane is no longer the active one or shows another folder, a note was read out since, or (when
// it is time to speak) the keyboard is not in that pane (another app, a dialog, the tree). seen: the active list's
// count and filter, if any.
unsafe fn say_dir_tick(i: usize, path: &str, seen: Option<(i32, bool)>, focus: HWND) {
    let now = Instant::now();
    let Some((say, pane)) = app(|a| {
        let d = a.say_dir.as_mut()?;
        let p = a.panes.get(i).and_then(|p| p.as_ref());
        if d.pane != i || d.path != path || d.said != a.said || p.is_none() {
            a.say_dir = None;
            return None;
        }
        let n = seen.map(|s| s.0);
        let say = dir_look(d, n, p.is_some_and(|p| p.loading.is_some()), now);
        if say == DirSay::Wait {
            return None;
        }
        let d = a.say_dir.take()?;
        let n = (say == DirSay::Count).then_some(d.n).flatten();
        let name = if d.name { place_label(&d.path) } else { String::new() };
        let words = dir_speech(KO.load(Ordering::Relaxed), &name, n, seen.is_some_and(|s| s.1));
        Some((words, p.map(|p| p.hwnd)?))
    }) else {
        return;
    };
    // the list, the address or the filter edit of that pane: anything else would read a folder out of nowhere.
    // No words (a filtered list still counting after DIR_GIVE_UP): no event either
    if !say.is_empty() && !focus.0.is_null() && IsChild(pane, focus).as_bool() {
        say_only(&say);
    }
}

// Words for screen readers only (pane / tab moved by key): the live region's text, nothing drawn. The status line,
// a.note and a.said stay as they are, so a note showing is neither hidden nor read out again. Called outside app():
// the event may call straight back in. No live region (the status line failed): nothing.
pub(crate) unsafe fn say_only(text: &str) {
    let live = app(|a| a.note_hwnd);
    if live.0.is_null() {
        return;
    }
    _ = SetWindowTextW(live, &HSTRING::from(text));
    NotifyWinEvent(EVENT_OBJECT_LIVEREGIONCHANGED, live, OBJID_CLIENT.0, CHILDID_SELF as i32);
}

// Shortcut tips (Key Promoter): the mouse just did something a key also does. Its key shows on the status line for
// 4 seconds, once per run and at most TIP_MAX times in all; never over another note (path copied, missing folder,
// Everything not running) still showing or waiting to show.
pub(crate) unsafe fn mouse_tip(action: usize) {
    if SAVED.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        return;
    }
    let ko = KO.load(Ordering::Relaxed);
    let now = Instant::now();
    let shown = app(|a| {
        // an expired note stays Some until the next update_status: its end time (or a longer hold) decides
        let busy = note_showing(a, now);
        if busy || a.tips_now & (1 << action) != 0 {
            return false;
        }
        let Some(tip) = key_tip(action, a.s.key_tips_seen[action], a.s.key_tips, ko) else { return false };
        a.tips_now |= 1 << action;
        a.s.key_tips_seen[action] += 1;
        a.note = Some((tip, now + Duration::from_secs(4)));
        true
    });
    if shown {
        update_status();
    }
}

// Explorer habit tips (HABIT_TIPS): the key's note the first time, with tips on; inside app(), marks it told.
pub(crate) fn habit_due(a: &mut App, i: usize, ko: bool) -> Option<String> {
    let tip = habit_tip(i, a.s.habit_tips[i], a.s.key_tips, ko)?;
    a.s.habit_tips[i] = 1;
    Some(tip)
}

// A preview F3 / Space opened has closed: its habit tip for 8 seconds, only with Grids in front and no other note
// up (else it waits for the next preview, nothing used up). Outside app(): update_status follows.
pub(crate) unsafe fn habit_after_peek(i: usize) {
    if !app_in_front() || SAVED.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        return;
    }
    let ko = KO.load(Ordering::Relaxed);
    let now = Instant::now();
    let shown = app(|a| {
        if note_showing(a, now) {
            return false;
        }
        let Some(tip) = habit_due(a, i, ko) else { return false };
        a.note = Some((tip, now + Duration::from_secs(8)));
        true
    });
    if shown {
        update_status();
    }
}

// The key itself was used: its tip never shows again.
pub(crate) fn key_used(action: usize) {
    app(|a| a.s.key_tips_seen[action] = TIP_LEARNED);
}

// Start tips (Tip of the Day): every status tick until one went up or there is none for this start. A key with no
// button shows for 8 seconds once Grids is in front (a minimized start: once first shown), every pane is open
// (a pane's own start note, e.g. a gone folder, would cover it; as start_mark_tick), the getting started tour is closed, no "settings won't be kept" warning waits and no other note is up or waiting. Until then nothing
// is used up. Read out like any note, kept in the recent notes. Outside app(): update_status follows.
// The first start of an update says so instead (10 seconds, tips on or off, also when this start has no tip due).
pub(crate) unsafe fn start_tip_tick() {
    if !(app(|a| a.start_tip_due) || UPDATED.load(Ordering::Relaxed)) || !app_in_front() || !tour_hwnd().0.is_null() || SAVED.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
        return;
    }
    let ko = KO.load(Ordering::Relaxed);
    let slash = MapVirtualKeyW(VK_OEM_2.0 as u32, MAPVK_VK_TO_CHAR) == '/' as u32; // quick find's key types '/' (keyboard.rs)
    let tabs = tabs_on();
    let now = Instant::now();
    app(|a| {
        if !a.load_q.is_empty() || !a.ini_nag.idle() || note_showing(a, now) {
            return;
        }
        a.start_tip_due = false;
        if UPDATED.swap(false, Ordering::Relaxed) {
            a.note = Some((updated_text(env!("CARGO_PKG_VERSION"), ko), now + Duration::from_secs(10)));
            a.lost = 0;
            return;
        }
        let here = TipNow { panes: a.s.panes(), tabs, slash };
        if let Some(i) = next_start_tip(&a.s.start_tips, a.s.key_tips, here) {
            a.s.start_tips[i] = START_SHOWN;
            a.note = Some((start_tip_text(i, ko), now + Duration::from_secs(8)));
            a.lost = 0;
        }
    });
}

// A key that has a start tip was used: that tip is never needed.
pub(crate) fn start_tip_used(route: KeyRoute) {
    if let Some(i) = start_tip_of(route) {
        app(|a| a.s.start_tips[i] = START_USED);
    }
}

// ---------- how long a note stays: Windows' notification time and the mouse on the status line ----------
// Settings > Accessibility > Visual effects > "Dismiss notifications after this amount of time" (SPI_GETMESSAGEDURATION,
// seconds: 5 by default, up to 5 min), as Windows' own notifications and Office follow it (WCAG 2.2.1 "Timing
// adjustable"). Read at start and on every WM_SETTINGCHANGE (msg_duration_sync).
pub(crate) static MSG_SECS: AtomicU32 = AtomicU32::new(5);
pub(crate) const MSG_DEFAULT: Duration = Duration::from_secs(5);
// a note the mouse rested on still shows this long after the mouse leaves the status line (WCAG 1.4.13)
pub(crate) const NOTE_LEAVE: Duration = Duration::from_secs(2);
// the most a tooltip's show time takes (TTM_SETDELAYTIME's time is a 16-bit signed number of ms)
pub(crate) const TIP_POP_MAX: u32 = 32767;

// When the note with end time `until` (its key) goes. `hold`: the key and end worked out at the last look.
// Windows at its default (5 s) or less: the note's own time, so nothing changes for most people; longer: at least
// that long from when the note was first seen (a note is seen within a tick of being set). While the mouse rests
// on the status line (hovered) it never goes, and once the mouse leaves it still shows for NOTE_LEAVE. A new note
// (another key) takes nothing from the last one's hold: it replaces it at once, as before.
pub(crate) fn note_until(hold: Option<(Instant, Instant)>, until: Instant, win: Duration, hovered: bool, now: Instant) -> Instant {
    let end = match hold {
        Some((key, end)) if key == until => end,
        _ if win > MSG_DEFAULT => until.max(now + win),
        _ => until,
    };
    if hovered {
        end.max(now + NOTE_LEAVE)
    } else {
        end
    }
}

// Whether the note set is still showing (a tip, a warning or a merged count must not take its place): its own end
// time, or the longer one update_status held it to.
pub(crate) fn note_showing(a: &App, now: Instant) -> bool {
    a.note.as_ref().is_some_and(|(_, t)| now < note_end(*t, a.note_hold))
}

pub(crate) fn note_end(until: Instant, hold: Option<(Instant, Instant)>) -> Instant {
    match hold {
        Some((key, end)) if key == until => end.max(until),
        _ => until,
    }
}

// The mouse is on the status line: inside its rectangle, and the window under it is Grids' main window or one of
// its children (the status line control), not another app's window over Grids or a menu.
unsafe fn status_hovered() -> bool {
    let (main, rc) = app(|a| (a.main, status_rect(&geo(a))));
    let mut pt = POINT::default();
    if main.0.is_null() || GetCursorPos(&mut pt).is_err() {
        return false;
    }
    let hit = WindowFromPoint(pt);
    if hit.0.is_null() || GetAncestor(hit, GA_ROOT) != main {
        return false;
    }
    _ = ScreenToClient(main, &mut pt);
    pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom
}

// The buttons' tooltip show time for Windows' notification time: -1 (the tooltip's own default, ten double-click
// times) at 5 s or less, else that long, cut at TIP_POP_MAX.
pub(crate) fn tip_autopop(secs: u32) -> i32 {
    if secs as u64 <= MSG_DEFAULT.as_secs() {
        -1
    } else {
        secs.saturating_mul(1000).min(TIP_POP_MAX) as i32
    }
}

// Reads Windows' notification time again; the shared tooltip (a.tip) is told at start when it is longer than the
// default, and later whenever its show time changes (back to the default too).
pub(crate) unsafe fn msg_duration_sync(first: bool) {
    let mut secs = 0u32;
    let read = SystemParametersInfoW(SPI_GETMESSAGEDURATION, 0, Some(&mut secs as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    if read.is_err() || secs == 0 {
        secs = MSG_DEFAULT.as_secs() as u32;
    }
    let old = MSG_SECS.swap(secs, Ordering::Relaxed);
    let pop = tip_autopop(secs);
    let send = if first { pop >= 0 } else { tip_autopop(old) != pop };
    let tip = app(|a| a.tip);
    if send && !tip.0.is_null() {
        SendMessageW(tip, TTM_SETDELAYTIME, Some(WPARAM(TTDT_AUTOPOP as usize)), Some(LPARAM((pop & 0xFFFF) as isize)));
    }
}

// ---------- recent notes: a click on the status line, Ctrl+Shift+I or View > Recent notifications… ----------
// A note is gone after 3–8 s (longer with a longer Windows notification time, or the mouse on it: note_until); the last NOTE_LOG_MAX of this run come back in a menu, newest first, with how long
// ago (VS Code's notification centre, a browser's downloads list). Only notes update_status saw are kept (one
// replaced within the same 0.3 s tick never showed) and the finished jobs it only counted (paste.rs copy_done_back),
// menu and edit hints never; nothing is written to disk.
pub(crate) type RecentNotes = std::collections::VecDeque<(String, std::time::SystemTime, bool)>; // words, when, failure
pub(crate) const NOTE_LOG_MAX: usize = 15;
// the log menu's own numbers (TPM_RETURNCMD, 0: closed with nothing picked): the entries newest first, then Clear
pub(crate) const ID_LOG_ITEM: usize = 1;
pub(crate) const ID_LOG_CLEAR: usize = 100;
pub(crate) const ID_LOG_OFF: usize = 101; // the PC off once everything is over (paste.rs off_pick)
// the jobs waiting for their disk (paste.rs waiting_jobs), a line for each to cancel it: + its place; then all of them
pub(crate) const ID_LOG_CANCEL: usize = 200;
pub(crate) const LOG_CANCEL_MAX: usize = 10;
pub(crate) const ID_LOG_CANCEL_ALL: usize = 250;
pub(crate) const NOTE_LOG_EMPTY: (&str, &str) = ("No notifications yet", "아직 알림 없음");
pub(crate) const NOTE_LOG_CLEAR: (&str, &str) = ("&Clear history", "기록 지우기(&C)");
pub(crate) const NOTE_LOG_OFF: (&str, &str) = ("Turn off the &PC when all are done", "모두 끝나면 PC 끄기(&P)");

thread_local! {
    // when the log menu last closed (GetTickCount): the click on the status line that closed it doesn't reopen it
    static LOG_CLOSED: Cell<Option<u32>> = const { Cell::new(None) };
}

// The same words but for the numbers in them ("Resizing photos 3/50" and "… 4/50", "2 missing folders" and "3 …"),
// or the very same words: one note updating in place, or said again, kept as one line.
pub(crate) fn same_but_digits(a: &str, b: &str) -> bool {
    let shape = |s: &str| {
        let mut out = Vec::new();
        for c in s.chars() {
            let d = c.is_ascii_digit();
            if !(d && out.last() == Some(&None)) {
                out.push((!d).then_some(c)); // None: a run of digits
            }
        }
        out
    };
    shape(a) == shape(b)
}

// A note into the log: over the last one when only its numbers differ (with its time and failure mark), else
// after it, the oldest dropped past NOTE_LOG_MAX.
pub(crate) fn log_note(log: &mut RecentNotes, text: String, at: std::time::SystemTime, failed: bool) {
    match log.back_mut() {
        Some(last) if same_but_digits(&last.0, &text) => *last = (text, at, failed),
        _ => {
            log.push_back((text, at, failed));
            while log.len() > NOTE_LOG_MAX {
                log.pop_front();
            }
        }
    }
}

// The menu's lines, newest first: ⚠ for a failure, the words on one line, cut in the middle past 80 characters
// with & doubled (a file name's & shows as itself), then how long ago as the session cards say it.
pub(crate) fn note_log_items(log: &RecentNotes, now: std::time::SystemTime, ko: bool) -> Vec<String> {
    log.iter()
        .rev()
        .map(|(text, at, failed)| {
            let one: String = text.chars().map(|c| if matches!(c, '\t' | '\r' | '\n') { ' ' } else { c }).collect();
            let mins = now.duration_since(*at).map_or(0, |d| d.as_secs() / 60);
            format!("{}{}\t{}", if *failed { "⚠ " } else { "" }, mid_cut(&one, 80).replace('&', "&&"), ago_text(mins, ko))
        })
        .collect()
}

// The menu's (number, line)s for the `waiting` jobs: the first LOG_CANCEL_MAX, and with two or more one for all.
pub(crate) fn cancel_items(ko: bool, waiting: &[(u64, String)]) -> Vec<(usize, String)> {
    let pick = |p: (&'static str, &'static str)| if ko { p.1 } else { p.0 };
    let one = pick(("Cancel waiting: ", "대기 취소: "));
    let mut out = Vec::new();
    for (k, (_, label)) in waiting.iter().take(LOG_CANCEL_MAX).enumerate() {
        out.push((ID_LOG_CANCEL + k, format!("{one}{}", mid_cut(label, 80).replace('&', "&&"))));
    }
    if waiting.len() > 1 {
        let all = pick(("Cancel &all waiting ({n})", "기다리는 작업 모두 취소 ({n}개)(&A)"));
        out.push((ID_LOG_CANCEL_ALL, all.replace("{n}", &waiting.len().to_string())));
    }
    out
}

// The jobs the picked number `k` stands for, of those the menu was made from; none for its other lines.
pub(crate) fn cancel_picked(k: usize, waiting: &[(u64, String)]) -> &[(u64, String)] {
    if k == ID_LOG_CANCEL_ALL {
        return waiting;
    }
    k.checked_sub(ID_LOG_CANCEL).and_then(|n| waiting.get(n..=n)).unwrap_or_default()
}

// Said after it: `n` of the `picked` were still waiting and are cancelled now.
pub(crate) fn cancelled_text(ko: bool, picked: &[(u64, String)], n: usize) -> String {
    match (picked, n, ko) {
        (_, 0, false) => "Already started · cancel it in its progress window".into(),
        (_, 0, true) => "이미 시작했습니다 · 진행 창에서 취소하세요".into(),
        ([(_, label)], _, false) => format!("Cancelled while waiting: {label}"),
        ([(_, label)], _, true) => format!("대기 취소함: {label}"),
        (_, _, false) => format!("Cancelled while waiting: {n} of {} jobs", picked.len()),
        (_, _, true) => format!("대기 취소함: 작업 {}개 중 {n}개", picked.len()),
    }
}

// A left click on the main window outside the splitters: on the status line, the log, unless that very click
// closed it a moment ago (GetMessageTime: the click's time, no later than the menu's closing).
pub(crate) unsafe fn status_click(x: i32, y: i32) {
    let on = app(|a| {
        let rc = status_rect(&geo(a));
        x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom
    });
    let click = GetMessageTime() as u32;
    if on && !LOG_CLOSED.take().is_some_and(|c| c.wrapping_sub(click) as i32 >= 0) {
        open_note_log(false);
    }
}

// The recent notes as a menu rising from the status line's left end. `keys`: opened from the keyboard, its first
// line lit (as Alt's view menu), so arrows go on and a screen reader reads it. A line picked: its full words to
// the clipboard, nothing said on the status line (a failure is); Clear history empties the log. Between them,
// only while jobs wait for their disk: a line for each to cancel it (never first: ↓ Enter stays the newest note).
// Not with_menu_help: its WM_MENUSELECTs would read these numbers as the view menu's (TPM_NONOTIFY sends none).
// Only with the main window shown, not minimized, enabled and in front (as view_menu_key): else the menu would
// rise from a window behind, and a failed TrackPopupMenu leave the posted ↓ to move the list's selection.
pub(crate) unsafe fn open_note_log(keys: bool) {
    let (main, rc, log) = app(|a| (a.main, status_rect(&geo(a)), a.note_log.clone()));
    if main.0.is_null()
        || !IsWindowVisible(main).as_bool()
        || IsIconic(main).as_bool()
        || !IsWindowEnabled(main).as_bool()
        || GetActiveWindow() != main
    {
        return;
    }
    let ko = KO.load(Ordering::Relaxed);
    let pick = |p: (&'static str, &'static str)| if ko { p.1 } else { p.0 };
    let Ok(menu) = CreatePopupMenu() else { return };
    let items = note_log_items(&log, std::time::SystemTime::now(), ko);
    if items.is_empty() {
        _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(pick(NOTE_LOG_EMPTY)));
    } else {
        for (k, label) in items.iter().enumerate() {
            _ = AppendMenuW(menu, MF_STRING, ID_LOG_ITEM + k, &HSTRING::from(label.as_str()));
        }
    }
    let waiting = waiting_jobs();
    if !waiting.is_empty() {
        _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        for (id, label) in cancel_items(ko, &waiting) {
            _ = AppendMenuW(menu, MF_STRING, id, &HSTRING::from(label));
        }
    }
    if !items.is_empty() {
        _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        _ = AppendMenuW(menu, MF_STRING, ID_LOG_CLEAR, &HSTRING::from(pick(NOTE_LOG_CLEAR)));
    }
    let off_was = off_item(menu, pick(NOTE_LOG_OFF));
    let mut at = POINT { x: rc.left, y: rc.top };
    _ = ClientToScreen(main, &mut at);
    if keys {
        _ = PostMessageW(Some(main), WM_KEYDOWN, WPARAM(VK_DOWN.0 as usize), LPARAM(0)); // taken by the menu's loop
    }
    let k = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_LEFTALIGN | TPM_BOTTOMALIGN, at.x, at.y, None, main, None).0 as usize;
    LOG_CLOSED.set(Some(windows::Win32::System::SystemInformation::GetTickCount()));
    _ = DestroyMenu(menu);
    let off = cancel_picked(k, &waiting);
    if !off.is_empty() {
        let ids: Vec<u64> = off.iter().map(|j| j.0).collect();
        set_note(cancelled_text(ko, off, cancel_waiting(&ids)));
    } else if k == ID_LOG_OFF {
        off_pick(off_was);
    } else if k == ID_LOG_CLEAR {
        app(|a| a.note_log.clear());
    } else if let Some((text, ..)) = k.checked_sub(ID_LOG_ITEM).filter(|&n| n < log.len()).map(|n| &log[log.len() - 1 - n]) {
        if let Err(e) = put_clip(text, CLIP_TRIES) {
            clip_failed(e);
        }
    }
}

// The PC-off switch at the menu's end, while something runs or it is set; true = set now, so picking it clears it.
unsafe fn off_item(menu: HMENU, label: &str) -> bool {
    let on = off_set();
    if on || off_busy() {
        _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        _ = AppendMenuW(menu, if on { MF_STRING | MF_CHECKED } else { MF_STRING }, ID_LOG_OFF, &HSTRING::from(label));
    }
    on
}

// ---------- the status line for screen readers ----------
// An owner-drawn static on the status line, like Explorer's and Notepad's status bars: its text is the whole line
// (a screen reader's "read status bar") and its role a status bar. Next to it a zero-size static holds only the
// note and is a polite live region, so a new note is read out by itself without the counts and free space.
// Without SS_NOTIFY both hit-test transparent, so clicks still go to the main window.
// Failing leaves the main window painting the line, as before; a failed annotation only loses the role or the reading.
pub(crate) unsafe fn create_status(main: HWND) {
    const SS_OWNERDRAW: u32 = 0x0D;
    let h = child(main, w!("STATIC"), w!(""), SS_OWNERDRAW, WINDOW_EX_STYLE(0), ID_STATUS, HFONT::default());
    if h.0.is_null() {
        return;
    }
    let live = child(main, w!("STATIC"), w!(""), 0, WINDOW_EX_STYLE(0), ID_STATUS_NOTE, HFONT::default());
    if let Ok(acc) = CoCreateInstance::<_, IAccPropServices>(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER) {
        let (obj, me) = (OBJID_CLIENT.0 as u32, CHILDID_SELF);
        _ = acc.SetHwndProp(h, obj, me, PROPID_ACC_ROLE, &VARIANT::from(ROLE_SYSTEM_STATUSBAR as i32));
        if !live.0.is_null() {
            _ = acc.SetHwndProp(live, obj, me, LiveSetting_Property_GUID, &VARIANT::from(Polite.0));
        }
    }
    app(|a| (a.status_hwnd, a.note_hwnd) = (h, live));
}

// Before the main window goes (its children go after its WM_DESTROY): the annotations come off.
pub(crate) unsafe fn drop_status() {
    let (h, live) = app(|a| (std::mem::take(&mut a.status_hwnd), std::mem::take(&mut a.note_hwnd)));
    if h.0.is_null() && live.0.is_null() {
        return;
    }
    if let Ok(acc) = CoCreateInstance::<_, IAccPropServices>(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER) {
        let (obj, me) = (OBJID_CLIENT.0 as u32, CHILDID_SELF);
        if !h.0.is_null() {
            _ = acc.ClearHwndProps(h, obj, me, &[PROPID_ACC_ROLE]);
        }
        if !live.0.is_null() {
            _ = acc.ClearHwndProps(live, obj, me, &[LiveSetting_Property_GUID]);
        }
    }
}

// Repaint the status line: its control, or that strip of the main window when there is none.
pub(crate) unsafe fn status_dirty() {
    let (main, ctl, rc) = app(|a| (a.main, a.status_hwnd, status_rect(&geo(a))));
    if !ctl.0.is_null() {
        _ = InvalidateRect(Some(ctl), None, false); // draw_status covers all of it
    } else if !main.0.is_null() {
        _ = InvalidateRect(Some(main), Some(&rc), true);
    }
}

// What a screen reader hears for the line: the note first, then items, the middle zone and the drive.
pub(crate) fn status_speech(st: &StatusLine) -> String {
    let mut parts: Vec<String> = st.note.iter().cloned().collect();
    parts.push(st.head.replace(ZONE_DOT, ", "));
    parts.extend(st.mid.iter().cloned());
    if let Some((label, free, total)) = &st.drive {
        parts.push(if KO.load(Ordering::Relaxed) {
            format!("{label} 여유 {} / 전체 {}", human(*free), human(*total))
        } else {
            format!("{label} {} free of {}", human(*free), human(*total))
        });
    }
    parts.retain(|p| !p.trim().is_empty());
    parts.join(", ")
}

// What the status line shows, by zone: [note chip] [items · selected (size)] | [filter · copying · maximized] ... [drive].
#[derive(Clone, Default, PartialEq)]
pub(crate) struct StatusLine {
    pub(crate) note: Option<String>,
    pub(crate) hint: bool, // the note is an edit's hint (field_help_text): it only takes room nothing else needs
    pub(crate) warn: bool, // the note says something failed (note_is_warn): warning chip with ⚠
    pub(crate) head: String,
    pub(crate) mid: Vec<String>,
    pub(crate) drive: Option<(String, u64, u64)>, // label, free and total bytes
}

// The shown note is a failure's (put_warn) only while it is the very note that was marked: same end time. Any
// note set since (another end time), or none, is plain.
pub(crate) fn note_is_warn(note: Option<&(String, Instant)>, warn: Option<Instant>) -> bool {
    matches!((note, warn), (Some((_, t)), Some(w)) if *t == w)
}

// The note chip's fill and its ⚠'s colour. Plain: the selection colour tinted into the frame; a failure: the
// theme's red tinted the same way, the ⚠ in that red, or in the text colour where the red fades into the chip
// (under high contrast the red is the highlight, so the chip may match a plain one and the ⚠ tells them apart).
pub(crate) fn note_chip_colors(p: &Palette, accent: u32, warn: bool) -> (u32, u32) {
    let fill = blend(p.bg, if warn { p.warn } else { accent }, 0.18);
    let icon = if contrast(p.warn, fill) >= 3.0 { p.warn } else { p.text };
    (fill, icon)
}

// Inside a zone items are joined by a dot; zones are split by a thin line.
pub(crate) const ZONE_DOT: &str = "  ·  ";

// The drive bar: (used share, 90% or more used). None = no total to compare with.
pub(crate) fn drive_use(free: u64, total: u64) -> Option<(f64, bool)> {
    (total > 0).then(|| {
        let used = total.saturating_sub(free);
        (used as f64 / total as f64, used as u128 * 10 >= total as u128 * 9)
    })
}

// The bar's fill: red from 90% used, else the selection colour, or the theme's grey (text, if that too
// fades) when the colour fades into the track (Gray or Peach on light, a pale custom colour). The usual fill is
// never the warning colour itself: under high contrast both would be the highlight, so the ground stands in.
pub(crate) fn bar_fill(p: &Palette, accent: u32, warn: bool) -> u32 {
    bar_fill_on(p, p.line, accent, warn)
}

// bar_fill on another track than the theme's line (the active drive button's tinted one).
pub(crate) fn bar_fill_on(p: &Palette, track: u32, accent: u32, warn: bool) -> u32 {
    if warn {
        return p.warn;
    }
    [accent, p.sub, p.text].into_iter().find(|&c| c != p.warn && contrast(c, track) >= 1.5).unwrap_or(p.card)
}

// The filled length of a usage bar `w` px wide: a drive with anything on it shows at least 1 px, as on the
// status line; no width, no fill.
pub(crate) fn bar_len(w: i32, used: f64) -> i32 {
    let w = w.max(0);
    ((w as f64 * used).round() as i32).clamp(i32::from(used > 0.0 && w > 0), w)
}

// A drive button's bar: (track, fill). The usual one is grey on the theme's line, red from 90% used. The
// active pane's drive still reads as underlined: a track tinted with the selection colour under a selection
// colour fill, and drawn thicker, so it also tells under high contrast (the selection colour is the warning one).
// The tint starts from the plate, not the line: lighter than the pastel colours on light, darker than the muted
// ones on dark, so the fill keeps reading on it (from the line, Sky on light would fade into it).
pub(crate) fn drive_bar_colors(p: &Palette, accent: u32, marked: bool, warn: bool) -> (u32, u32) {
    if marked {
        let track = blend(p.card, accent, 0.35);
        (track, bar_fill_on(p, track, accent, warn))
    } else {
        (p.line, bar_fill_on(p, p.line, p.sub, warn))
    }
}

// Where the zones go between left and right: x spans, None = not shown.
#[derive(Debug, PartialEq)]
pub(crate) struct StatusFit {
    pub(crate) note: Option<(i32, i32)>,
    pub(crate) head: (i32, i32),
    pub(crate) mid: Option<(i32, i32)>,
    pub(crate) drive: Option<(i32, i32, usize)>, // span, and which of its forms
}

// Widths in, spans out. The note chip leads and may take whatever the items zone and the full drive zone
// leave over, and at least half the line. The drive zone hugs the right edge and
// steps down its forms (widest first: bar + text, text, drive and free only) only once the items zone would
// get under min_head; when even the last form doesn't fit, it takes at most half of what's left.
// The middle zone gets the rest, so it is cut first.
#[allow(clippy::too_many_arguments)]
pub(crate) fn status_fit(left: i32, right: i32, gap: i32, min_head: i32, note: Option<i32>, head: i32, mid: Option<i32>, drive: &[i32]) -> StatusFit {
    let all = (right - left).max(0);
    let cap = (all / 2).max(all - gap - head - drive.first().map_or(0, |&w| gap + w));
    let note = note.map(|w| (left, left + w.min(cap)));
    let x = note.map_or(left, |(_, r)| r + gap);
    let room = (right - x).max(0);
    let need = head.min(min_head);
    let pick = match drive.iter().position(|&w| need + gap + w <= room) {
        Some(k) => Some((k, drive[k])),
        None => drive.len().checked_sub(1).map(|k| (k, drive[k].min(room / 2 - gap))),
    };
    let drive = pick.filter(|&(_, w)| w > 0).map(|(k, w)| (right - w, right, k));
    let end = drive.map_or(right, |(l, ..)| l - gap);
    let head = (x, x + head.min(end - x).max(0));
    let mx = head.1 + gap;
    let mid = mid.map(|w| (mx, (mx + w).min(end))).filter(|&(l, r)| r - l >= 3 * gap);
    StatusFit { note, head, mid, drive }
}

// The most an edit's hint may take in front: what the items, the middle zone and the full drive zone leave over,
// so typing a filter never cuts the counts or the filter zone (the hint is cut short instead). 0 = no room.
pub(crate) fn hint_room(left: i32, right: i32, gap: i32, head: i32, mid: Option<i32>, drive: Option<i32>) -> i32 {
    let used = head + mid.map_or(0, |w| gap + w) + drive.map_or(0, |w| gap + w);
    (right - left - gap - used).max(0)
}

// The middle zone during a background job; "n waiting" while copies wait their turn for a disk (queue_copies),
// "sleep held off" only while the power request is really set.
pub(crate) fn copy_note(ko: bool, awake: bool, waiting: usize) -> String {
    let mut t = String::from(if ko { "복사·이동 중…" } else { "Copying / moving…" });
    if waiting > 0 {
        t += &if ko { format!(" · 대기 {waiting}개") } else { format!(" · {waiting} waiting") };
    }
    if awake {
        t += if ko { " · 절전 안 함" } else { " · sleep held off" };
    }
    t
}

// The selection's size: Some(partial while collecting) = a size to show. The paths are asked from the shell
// (up to 10k COM calls) only when the selection itself changed, not when the item count, filter or a copy did;
// a big selection that just changed waits for a look where it stayed the same for SEL_REST.
// false = waiting: the counts show now, the size once the selection rests.
unsafe fn selection_size(i: usize, path: &str, fv: &IFolderView2, sel: i32, busy: bool) -> (Option<bool>, bool) {
    if sel <= 0 || busy {
        // a copy only pauses: the stored paths are summed again once it's done
        want_size(&[], busy);
        if sel <= 0 {
            // nothing selected now: the paths go to Num/'s memory (Esc, a click on empty space)
            app(|a| {
                if let Some((k, s)) = a.sel_cache.take() {
                    remember_sel(&mut a.sel_prev, &k.1, s, &[]);
                }
                forget_sel(a);
            });
        }
        return (None, true);
    }
    let key: SelKey = (i, path.to_string(), sel, SEL_REV[i].load(Ordering::Relaxed), fv.GetFocusedItem().unwrap_or(-1));
    let (cache, seen) = app(|a| (a.sel_cache.take(), a.sel_seen.take()));
    // another pane or folder: its paths go (up to 10k strings), to Num/'s memory under the folder they were in
    let (cache, gone) = match cache {
        Some(c) if c.0 .0 == key.0 && c.0 .1 == key.1 => (Some(c), None),
        c => (None, c),
    };
    if let Some((k, s)) = gone {
        app(|a| remember_sel(&mut a.sel_prev, &k.1, s, &[]));
    }
    let since = seen.filter(|(k, _)| *k == key).map(|(_, t)| t);
    match sel_step(cache.as_ref().is_some_and(|(k, _)| *k == key), sel, since.map(|t| t.elapsed())) {
        SelStep::Wait => {
            // only the focus moved: the same items stay selected, the size shown and its sum go on
            // (unless nothing is being summed, e.g. right after a copy: then no "(size unknown)" blink)
            let summing = !size_job().target.is_empty();
            let size = cache.as_ref().filter(|(k, _)| summing && (k.2, k.3) == (key.2, key.3)).map(|(_, s)| s.partial);
            // the first sighting's time is kept, so other calls meanwhile don't push the wait back
            app(|a| (a.sel_cache, a.sel_seen) = (cache, Some((key, since.unwrap_or_else(Instant::now)))));
            (size, false)
        }
        step => {
            let (k, s) = match (step, cache) {
                (SelStep::Reuse, Some(c)) => c,
                (_, old) => {
                    let s = selected_size(fv);
                    // the selection it replaces goes to Num/'s memory, unless the new one holds all its items
                    // (a selection being grown: each step would push the real earlier choice out)
                    if let Some((ok, os)) = old.filter(|(_, os)| !sub_sel(&os.paths, &s.paths)) {
                        app(|a| remember_sel(&mut a.sel_prev, &ok.1, os, &s.paths));
                    }
                    (key, s)
                }
            };
            // reused too: after a copy the target was cleared, so the same paths are summed again
            want_size(&s.paths, false);
            let partial = s.partial;
            app(|a| a.sel_cache = Some((k, s)));
            (Some(partial), true)
        }
    }
}

// The jobs with words of their own instead of "copying": Ctrl+Shift+Del's and the fast copy, each while it runs.
fn own_jobs(ko: bool) -> Vec<String> {
    fastdel_note(ko).into_iter().chain(fastcopy_note(ko)).collect()
}

// The window title for pane i's folder, set only when it changed.
pub(crate) unsafe fn title_now(main: HWND, i: usize) {
    let (disp, hidden) = app(|a| (a.panes[i].as_ref().map(|p| p.disp.clone()).unwrap_or_default(), a.no_capture));
    let title = shown_title(&disp, hidden, KO.load(Ordering::Relaxed));
    if text_of(main) != title {
        _ = SetWindowTextW(main, &HSTRING::from(title));
    }
}

// The status text around the selection size, the window title, and a new folder size job.
// false = not settled (a big selection still changing): it runs again on the next look.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn status_base(i: usize, path: &str, main: HWND, fv: &IFolderView2, n: i32, sel: i32, spec: &str, busy: bool, zoom: Option<usize>) -> bool {
    title_now(main, i);
    let ko = KO.load(Ordering::Relaxed);
    let mut parts = vec![if ko { format!("항목 {n}개") } else { format!("{n} items") }];
    if sel > 0 {
        parts.push(if ko { format!("{sel}개 선택") } else { format!("{sel} selected") });
    }
    STATUS_MAIN.store(main.0 as usize, Ordering::Relaxed);
    let (size, settled) = selection_size(i, path, fv, sel, busy);
    let head = parts.join(ZONE_DOT);
    let mut parts = Vec::new();
    let mut disk = None;
    if !spec.is_empty() {
        parts.push(format!("{} {spec}", tr("Filter", "필터")));
    }
    if hide_of(i).is_some() {
        parts.push(only_sel_text(ko, n));
    }
    if busy {
        // these count in COPYING too: "copying" is said only for the others
        let own = own_jobs(ko);
        if COPYING.load(Ordering::Relaxed) > own.len() {
            parts.push(copy_note(ko, AWAKE.load(Ordering::Relaxed), queued()));
        }
        parts.extend(own);
    } else if vol_key(path).is_some() {
        // asked off the UI thread (a dead share would stall it); the last answer for this drive stays meanwhile
        disk = known_disk(path);
        ask_disk(path);
    }
    if off_set() {
        parts.push(off_note(ko).into());
    }
    if let Some(z) = zoom {
        let z = z + 1;
        parts.push(if ko {
            format!("패널 {z} 크게 보는 중 · Ctrl+Shift+M 또는 머리줄 더블클릭으로 복원 · Ctrl+Tab: 다음 패널")
        } else {
            format!("Pane {z} maximized · Ctrl+Shift+M or double-click its header to restore · Ctrl+Tab: next pane")
        });
    }
    app(|a| a.status_base = (head, size, parts, disk));
    settled
}

// ---------- menu help on the status line ----------

// The lit item of the view menu or the ⇄ menu says what it does in the note's place on the status line, as old
// Explorer, Office and MFC apps did ("Displays items by using large icons") and Directory Opus' command
// descriptions do. Only those two menus: drive and Recycle Bin shell menus, Ctrl+G, recent folders and the
// filter kinds say nothing. No '&' (drawn with DT_NOPREFIX) and no {n}; short enough for the note's chip.

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum HelpMenu {
    View,
    OpenIn(OpenInState),
}

// What greys the ⇄ menu's items, as it stood when the menu opened (open_in_menu): grey_why tells the reason from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct OpenInState {
    pub(crate) picked: std::result::Result<usize, Pick>, // how many are selected
    pub(crate) no_dirs: bool,    // none of them is a folder
    pub(crate) archive: bool,    // one of them is an archive, by name
    pub(crate) on_disk: bool,    // the pane's folder: is_fs
    pub(crate) alone: bool,      // no other pane
    pub(crate) busy: bool,       // a checksum or a search for the same content runs
    pub(crate) no_unblock: bool, // hidden by an administrator's policy
    pub(crate) merge: bool,      // merge_ok: CSV or text files of one type
    pub(crate) docs: bool,       // docpics_ok: a document it can take the pictures out of
    pub(crate) walls: bool,      // wall_photos: a photo that can be the desktop background
    pub(crate) login: NoLogin,   // one that can't be set to open at sign-in
}

thread_local! {
    // the menu whose WM_MENUSELECTs are read: set only while its TrackPopupMenu runs (with_menu_help)
    static HELP_MENU: Cell<Option<HelpMenu>> = const { Cell::new(None) };
}

// The view menu: each item by its command, the Selection colour submenu's heading by its first item (`head`).
pub(crate) fn view_help(id: usize, head: bool, ko: bool) -> Option<&'static str> {
    let (en, k) = match id {
        _ if head && (id == ID_ACCENT_SYS || (ID_ACCENT..ID_ACCENT + LIGHT.accents.len()).contains(&id) || id == ID_ACCENT_PICK) => {
            ("The colour of selected items and the active pane's outline", "선택한 항목과 지금 패널 테두리의 색")
        }
        _ if head && (ID_TONE..ID_TONE + TONE_ITEMS.len()).contains(&id) => {
            ("The colour of the frame, toolbar, pane headers and tree, per theme", "테두리·도구줄·머리줄·트리의 색을 테마마다 고릅니다")
        }
        _ if head && (ID_TEXT..ID_TEXT + TEXT_SIZES.len()).contains(&id) => {
            ("Bigger text in Grids only: its bars, the tree, classic lists in Details view", "Grids만 글자를 키웁니다: 도구줄·탭·폴더 트리와 고전 목록의 자세히 보기")
        }
        _ if head && VIEW_WIN.iter().any(|v| v.0 == id) => (
            "With Windows: calling Grids up, starting, tray icon, Explorer, desktop icons",
            "Windows와 함께 쓰기: 불러오기·시작 시 실행·알림 영역·탐색기·바탕 화면 아이콘",
        ),
        id if id == ID_TB_LAYOUT as usize => ("Pick how many panes there are and how they're laid out", "패널 개수와 배치를 고릅니다"),
        id if id == ID_TB_THEME as usize => ("Switches between light and dark colours", "밝은 색과 어두운 색을 오갑니다"),
        ID_TREE => ("The folder tree on the left; pick again to hide it", "왼쪽 폴더 트리를 켜고 끕니다"),
        ID_TREE_QUICK => ("Explorer's Quick access (pinned folders) at the top of the tree", "트리 맨 위에 탐색기 빠른 액세스(고정 폴더)를 둡니다"),
        ID_TABS => ("A tab strip on each pane, for several folders in one", "패널마다 탭 줄을 달아 폴더 여러 개를 엽니다"),
        ID_COMPACT => ("Thinner gaps between panes and tab strips, so lists show more", "패널 사이 여백과 탭 줄을 줄여 목록을 더 넓게 봅니다"),
        ID_BIG => ("Bigger buttons and wider gaps between panes, easier to tap or click", "버튼과 패널 사이 경계선을 키워 손가락으로도 누르기 쉽습니다"),
        ID_KIND_INK => ("Name colour: type; green date: today; size: orange from 100 MB, pink from 1 GB", "이름 색은 종류, 초록 날짜는 오늘 수정, 크기 주황은 100MB·분홍은 1GB 이상"),
        ID_DIM_IDLE => ("File lists fade in every pane but the active one, so it stands out", "지금 패널만 또렷하게, 나머지 패널의 파일 목록은 옅게 보입니다"),
        ID_FIT_NAME => ("The Name column takes the room the other columns leave as panes resize", "패널 크기가 바뀌면 이름 열이 남는 폭에 맞춰 늘고 줄어듭니다"),
        ID_FULL => ("Grids fills the monitor, no title bar or taskbar; F11 again to go back", "제목 표시줄·작업 표시줄 없이 모니터를 꽉 채웁니다 (F11로 복귀)"),
        ID_HIDDEN => ("Hidden files show; a Windows setting, so Explorer too", "숨김 파일을 보입니다 (Windows 설정이라 탐색기도 같이)"),
        ID_GATHER => ("The folders of open Explorer windows open in panes, from this one on", "열린 탐색기 창의 폴더를 지금 패널부터 차례로 엽니다"),
        ID_COLS => ("Show or hide date created, dimensions, length and other columns", "만든 날짜·사진 크기·재생 시간 같은 열을 켜고 끕니다"),
        ID_GROUPBY => ("Files under titles by type, date, size or name", "파일을 유형·날짜·크기·이름별 제목 아래로 나눠 봅니다"),
        ID_VIEW_ALL => ("Every pane gets this one's view, columns and sort; pick again to undo", "다른 패널의 보기·열·정렬을 이 패널에 맞춥니다 (다시 고르면 복귀)"),
        ID_EXT => ("Names end in .txt, .jpg …; a Windows setting, so Explorer too", "이름 뒤에 .txt·.jpg 같은 확장명을 보입니다 (탐색기도 같이)"),
        ID_CHECKS => ("Tick boxes beside files to pick several; a Windows setting, so Explorer too", "파일 옆 네모를 눌러 여러 개를 고릅니다 (Windows 설정이라 탐색기도 같이)"),
        ID_DBLUP => ("Double-click an empty part of a file list to go up a folder", "파일 목록 빈 곳을 더블클릭하면 위 폴더로 갑니다"),
        ID_SPOT => ("Back in a folder, the item you last had selected there is selected", "다시 들어간 폴더에서 마지막에 골랐던 항목을 골라 둡니다"),
        ID_NET_REFRESH => ("Shares and NAS folders show other PCs' changes on their own", "공유·NAS 폴더에 다른 PC가 바꾼 내용이 저절로 보입니다"),
        ID_QUEUE => ("Copies to the same disk wait their turn instead of slowing each other", "같은 디스크로 가는 복사·이동을 동시에 말고 하나씩 차례로 합니다"),
        ID_HOTKEY => ("Win+Alt+E brings Grids to the front from any app", "다른 앱을 쓰다가도 Win+Alt+E로 Grids를 앞으로 부릅니다"),
        ID_BRING_HERE => ("Called up, Grids comes to the virtual desktop you're on", "불러내면 Grids가 지금 쓰는 가상 데스크톱으로 옵니다"),
        ID_TO_MOUSE => ("Win+Alt+E moves Grids to the monitor the mouse is on", "Win+Alt+E로 부르면 마우스가 있는 모니터로 옮깁니다"),
        ID_AUTOSTART => ("Grids starts minimized when you sign in to Windows", "Windows에 로그인하면 Grids가 최소화된 채 켜집니다"),
        ID_STARTMENU => ("Type grids in Start search or the Run box to open Grids", "시작 메뉴 검색이나 실행 창에 grids를 치면 Grids가 켜집니다"),
        ID_SENDTO => ("Explorer's Send to menu gets Grids: copies to the active pane's folder", "파일 오른쪽 클릭 '보내기'에 Grids를 넣어 지금 패널 폴더로 복사합니다"),
        ID_FAV_QUICK => ("Grids' favourites also show in Explorer and other apps' file dialogs", "Grids 즐겨찾기가 탐색기와 다른 앱의 열기·저장 창에도 나옵니다"),
        ID_TRAY => ("Minimized, Grids goes by the clock instead of the taskbar", "최소화하면 작업 표시줄 대신 시계 옆 아이콘으로 갑니다"),
        ID_ON_TOP => ("Grids stays above other apps you click; rests while maximized or full screen", "다른 앱을 눌러도 Grids가 뒤로 숨지 않습니다 (최대화·전체 화면일 때는 쉼)"),
        ID_NO_CAPTURE => ("Your own captures and remote control miss it too; restarting Grids undoes it", "내 캡처 도구·원격 제어에서도 안 보입니다 (Grids를 다시 켜면 풀림)"),
        ID_DLGJUMP => ("Other apps' file dialogs go to a Grids folder or take its selected file", "다른 앱의 파일 창에서 Grids 폴더로 가거나 선택한 파일을 넣습니다"),
        ID_EXPLORER_GRAB => ("An Explorer window's folder opens in the active pane, and it closes", "탐색기 창의 폴더를 지금 패널에 열고 그 창을 닫습니다"),
        ID_CTXMENU => ("Explorer's right-click menu gets \"Open in Grids\"; pick again to remove", "탐색기 오른쪽 클릭 메뉴에 \"Grids에서 열기\"를 넣습니다 (다시 누르면 뺌)"),
        ID_DEFOPEN => ("Folders opened anywhere in Windows open in Grids; pick again to undo", "Windows 어디서 연 폴더든 Grids로 열립니다 (다시 누르면 원래대로)"),
        ID_WINE => ("Win+E and the taskbar's File Explorer open Grids; pick again to undo", "Win+E와 작업 표시줄의 파일 탐색기가 Grids를 엽니다 (다시 누르면 원래대로)"),
        ID_EXT_TAB => ("A folder opened from another app opens in a new tab, or where it's open", "다른 앱에서 연 폴더를 새 탭으로, 이미 열려 있으면 그 패널로 엽니다"),
        ID_ASSOC => ("Saved sessions get Grids' icon and open in Grids when double-clicked", "저장한 세션 파일에 Grids 아이콘을 달고 더블클릭하면 Grids로 엽니다"),
        ID_DESK_SAVE => ("Keeps where the desktop icons are, for the monitors connected now", "바탕 화면 아이콘 자리를 지금 모니터 구성의 것으로 저장합니다"),
        ID_DESK_BACK => ("Moves the icons back where saved for these monitors; asks first", "이 모니터 구성으로 저장한 자리로 아이콘을 옮깁니다 (먼저 물어봄)"),
        ID_MOVE_APPS => ("Moves Grids out of Downloads or a ZIP, settings too, and into Start", "다운로드 폴더·ZIP에서 켠 Grids를 설정째 옮기고 시작 메뉴에 넣습니다"),
        ID_FOLLOW => ("Light or dark changes along with Windows' setting", "Windows 설정에 맞춰 라이트·다크가 바뀝니다"),
        ID_ACCENT_SYS => ("Selections take Windows' accent colour and follow its changes", "Windows 강조 색을 쓰고, 바뀌면 같이 바뀝니다"),
        ID_ACCENT_PICK => ("Pick any colour for selections", "선택 색을 직접 고릅니다"),
        id if (ID_ACCENT..ID_ACCENT + LIGHT.accents.len()).contains(&id) => ("This colour for selections and the active pane's outline", "선택과 지금 패널 테두리를 이 색으로"),
        id if id == ID_TONE => ("The light theme's frame and toolbar in warm ivory, as at first", "라이트 테마의 테두리·도구줄을 따뜻한 아이보리로 (처음 색)"),
        id if id == ID_TONE + 1 => ("The light theme's frame and toolbar in gray, like Explorer's", "라이트 테마의 테두리·도구줄을 탐색기 같은 회색으로"),
        id if id == ID_TONE + 2 => ("The dark theme's frame, headers and tree in charcoal, as at first", "다크 테마의 테두리·머리줄·트리를 차콜로 (처음 색)"),
        id if id == ID_TONE + 3 => ("The dark theme's frame in black, its headers and tree darker too", "다크 테마의 테두리·도구줄은 검정, 머리줄·트리도 더 어둡게"),
        id if id == ID_TEXT => ("Grids' text size as Windows sets it, as at first", "Grids 글자 크기를 Windows 설정 그대로 둡니다 (처음 크기)"),
        id if id == ID_TEXT + 1 => ("Grids' own text size a little bigger; Windows and other apps stay", "Grids 글자 크기만 조금 키웁니다 (Windows와 다른 앱은 그대로)"),
        id if id == ID_TEXT + 2 => ("Grids' own text size about a third bigger; Windows and other apps stay", "Grids 글자 크기만 3분의 1쯤 키웁니다 (Windows와 다른 앱은 그대로)"),
        id if id == ID_TEXT + 3 => ("Grids' own text size half as big again; Windows and other apps stay", "Grids 글자 크기만 1.5배로 키웁니다 (Windows와 다른 앱은 그대로)"),
        ID_LANG => ("Menus and messages in Korean; pick again for English", "메뉴와 알림을 한국어로 (다시 누르면 영어)"),
        ID_TOUR => ("A short walk through Grids' main parts", "Grids의 주요 부분을 짧게 둘러봅니다"),
        ID_PRACTICE => ("Opens made-up files to try preview, copying, comparing and renaming on", "내 파일 대신 연습용 파일로 미리보기·복사·비교·이름 바꾸기를 해 봅니다"),
        ID_VIEW_RESET => ("Lists the view settings you changed, to put them all back at once", "처음 상태와 달라진 보기 설정을 보여 주고 한 번에 되돌립니다"),
        ID_KEY_TIPS => ("Keys for what the mouse did, and one hidden key at start, show here", "마우스로 한 일의 단축키와 켤 때 숨은 단축키 하나를 여기 알려 줍니다"),
        ID_CTRL_HINTS => ("Holding Ctrl about a second shows each button's shortcut", "Ctrl을 1초쯤 누르고 있으면 버튼마다 단축키를 보입니다"),
        ID_TC_KEYS => ("F4 edit · F5 copy · F6 move · F8 delete · Tab other pane · Ctrl+R refresh", "F4 편집 · F5 복사 · F6 이동 · F8 삭제 · Tab 다른 패널 · Ctrl+R 새로 고침"),
        ID_KEYS => ("Every keyboard shortcut in one window", "모든 단축키를 한 창에 보여 줍니다"),
        ID_NOTES => ("The status line's last notes again, newest first; pick one to copy it", "지나간 상태줄 알림을 최근 순으로 다시 봅니다 (고르면 복사)"),
        ID_HELP => ("Grids' help page in your web browser", "웹 브라우저에서 Grids 도움말을 엽니다"),
        ID_NEWS => ("Opens this version's release page in your web browser", "웹 브라우저에서 이 버전의 릴리스 페이지를 엽니다"),
        ID_WHATS => ("Click any part of Grids to see what it does and its keys", "Grids의 아무 곳이나 누르면 그곳의 기능과 단축키를 알려 줍니다"),
        ID_UPDATES => ("Looks for a newer Grids on GitHub; off, Grids uses no network", "GitHub에서 새 버전을 찾습니다 (끄면 네트워크를 안 씀)"),
        ID_ABOUT => ("Grids' version and license", "Grids 버전과 라이선스"),
        ID_STAR => ("Stars Grids on GitHub, or opens its page to do it", "GitHub에서 Grids에 별을 주거나 그 페이지를 엽니다"),
        _ => return None,
    };
    Some(if ko { k } else { en })
}

// A view menu switch just flipped by hand (menu, Ctrl+H, Ctrl+Shift+E): what it is now and how to put it back, one
// line on the status line (read out like any note). `on`: the state after the flip, read back by toggle_state. A key
// it names is the menu item's own; without one it points at the view menu (Alt), by the item's name where that fits.
// None for the rest of the view menu: not switches, or switches that say how it went themselves (the shell helpers,
// src/shellx.rs); the toggle_notes test keeps that list.
pub(crate) fn toggle_note(id: usize, on: bool, ko: bool) -> Option<&'static str> {
    let (en, k) = match (id, on) {
        (ID_TREE, true) => ("Folder tree shown · Ctrl+Shift+E to hide it again", "폴더 트리 보임 · Ctrl+Shift+E로 다시 숨기기"),
        (ID_TREE, false) => ("Folder tree hidden · Ctrl+Shift+E to show it again", "폴더 트리 숨김 · Ctrl+Shift+E로 다시 보이기"),
        (ID_FULL, true) => ("Full screen · F11 to return", "전체 화면 · F11로 돌아가기"),
        (ID_FULL, false) => ("Full screen off · F11 to fill the screen again", "전체 화면 끔 · F11로 다시 꽉 채우기"),
        (ID_HIDDEN, true) => ("Hidden files shown (Explorer too) · Ctrl+H to hide them again", "숨김 파일 보임 (탐색기에도 적용) · Ctrl+H로 다시 숨기기"),
        (ID_HIDDEN, false) => ("Hidden files no longer shown (Explorer too) · Ctrl+H to show them again", "숨김 파일 안 보임 (탐색기에도 적용) · Ctrl+H로 다시 보이기"),
        (ID_EXT, true) => ("Extensions shown (Explorer too) · View menu (Alt) > Show file name extensions", "확장명 보임 (탐색기에도 적용) · 보기 메뉴(Alt) > 파일 확장명 표시"),
        (ID_EXT, false) => ("Extensions hidden (Explorer too) · View menu (Alt) > Show file name extensions", "확장명 숨김 (탐색기에도 적용) · 보기 메뉴(Alt) > 파일 확장명 표시"),
        (ID_CHECKS, true) => ("Check boxes on (Explorer too) · View menu (Alt) > Item check boxes", "항목 확인란 켬 (탐색기에도 적용) · 보기 메뉴(Alt) > 항목 확인란"),
        (ID_CHECKS, false) => ("Check boxes off (Explorer too) · View menu (Alt) > Item check boxes", "항목 확인란 끔 (탐색기에도 적용) · 보기 메뉴(Alt) > 항목 확인란"),
        (ID_TABS, true) => ("Pane tabs shown · View menu (Alt) > Tabs in panes", "패널 탭 보임 · 보기 메뉴(Alt) > 패널 탭"),
        (ID_TABS, false) => ("Pane tabs hidden (the tabs stay) · View menu (Alt) > Tabs in panes", "패널 탭 숨김 (탭은 그대로 둠) · 보기 메뉴(Alt) > 패널 탭"),
        (ID_COMPACT, true) => ("Compact spacing: on (bigger buttons: off) · View menu (Alt) > Compact spacing", "촘촘한 간격 켬 (큰 버튼은 꺼짐) · 보기 메뉴(Alt) > 촘촘한 간격"),
        (ID_COMPACT, false) => ("Compact spacing: off · View menu (Alt) > Compact spacing", "촘촘한 간격 끔 · 보기 메뉴(Alt) > 촘촘한 간격"),
        (ID_BIG, true) => ("Bigger buttons: on (compact spacing: off) · View menu (Alt) > Bigger buttons", "큰 버튼 켬 (촘촘한 간격은 꺼짐) · 보기 메뉴(Alt) > 큰 버튼"),
        (ID_BIG, false) => ("Bigger buttons: off · View menu (Alt) > Bigger buttons", "큰 버튼 끔 · 보기 메뉴(Alt) > 큰 버튼"),
        (ID_KIND_INK, true) => ("File names coloured by type · View menu (Alt) to undo", "파일 이름 종류별 색 켬 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_KIND_INK, false) => ("File names in one colour again · View menu (Alt) to undo", "파일 이름 종류별 색 끔 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_DIM_IDLE, true) => ("Other panes' file lists dimmed · View menu (Alt) to undo", "다른 패널 흐리게 켬 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_DIM_IDLE, false) => ("Other panes no longer dimmed · View menu (Alt) to undo", "다른 패널 흐리게 끔 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_FIT_NAME, true) => ("The Name column fits the pane width · View menu (Alt) to undo", "이름 열을 패널 폭에 맞춤 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_FIT_NAME, false) => ("The Name column is back to its own width · View menu (Alt) to undo", "이름 열을 원래 폭으로 둠 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_TREE_QUICK, true) => ("Quick access shown in the folder tree · View menu (Alt) to undo", "폴더 트리에 빠른 액세스 보임 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_TREE_QUICK, false) => ("Quick access gone from the folder tree · View menu (Alt) to undo", "폴더 트리에서 빠른 액세스 뺌 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_DBLUP, true) => ("Double-click empty space: parent folder, on · View menu (Alt) to undo", "빈 곳 더블클릭: 위 폴더로, 켬 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_DBLUP, false) => ("Double-click empty space: parent folder, off · View menu (Alt) to undo", "빈 곳 더블클릭: 위 폴더로, 끔 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_SPOT, true) => ("Revisited folders select the last item: on · View menu (Alt) to undo", "돌아온 폴더에서 마지막 항목 고르기 켬 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_SPOT, false) => ("Revisited folders select the last item: off · View menu (Alt) to undo", "돌아온 폴더에서 마지막 항목 고르기 끔 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_NET_REFRESH, true) => ("Auto-refresh network folders: on · View menu (Alt) to undo", "네트워크 폴더 자동 새로 고침 켬 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_NET_REFRESH, false) => ("Auto-refresh network folders: off · View menu (Alt) to undo", "네트워크 폴더 자동 새로 고침 끔 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_QUEUE, true) => ("Copies to one disk go one at a time · View menu (Alt) to undo", "같은 디스크 복사·이동은 차례로 켬 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_QUEUE, false) => ("Copies to one disk all start at once · View menu (Alt) to undo", "같은 디스크 복사·이동도 바로 시작 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_EXT_TAB, true) => ("Folders from other apps open in a new tab · View menu (Alt) to undo", "다른 앱에서 연 폴더는 새 탭으로 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_EXT_TAB, false) => ("Folders from other apps open in the active pane · View menu (Alt) to undo", "다른 앱에서 연 폴더는 지금 패널에 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_HOTKEY, true) => ("Win+Alt+E brings Grids to the front · View menu (Alt) to undo", "Win+Alt+E로 Grids를 불러옴 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_HOTKEY, false) => ("Win+Alt+E no longer calls Grids · View menu (Alt) to undo", "Win+Alt+E로 Grids를 부르지 않음 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_BRING_HERE, true) => ("Called up, Grids comes to your desktop · View menu (Alt) to undo", "불러내면 Grids가 지금 데스크톱으로 옴 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_BRING_HERE, false) => ("Called up, Grids stays on its desktop · View menu (Alt) to undo", "불러내도 Grids가 제 데스크톱에 머묾 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_TO_MOUSE, true) => ("Win+Alt+E brings Grids to the mouse's monitor · View menu (Alt) to undo", "Win+Alt+E로 부르면 마우스 쪽 모니터로 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_TO_MOUSE, false) => ("Win+Alt+E leaves Grids on its monitor · View menu (Alt) to undo", "Win+Alt+E로 불러도 모니터는 그대로 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_AUTOSTART, true) => ("Grids starts with Windows, minimized · View menu (Alt) to undo", "Windows 시작 시 Grids가 최소화로 켜짐 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_AUTOSTART, false) => ("Grids no longer starts with Windows · View menu (Alt) to undo", "Windows 시작 시 Grids를 켜지 않음 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_STARTMENU, true) => ("Type grids in Start or the Run box to open Grids · View menu (Alt) to undo", "시작 메뉴·실행 창에서 grids로 켬 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_STARTMENU, false) => ("Grids' own Start and Run box entries removed · View menu (Alt) to undo", "Grids가 넣은 시작 메뉴·실행 창 등록을 뺌 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_SENDTO, true) => ("Send to > Grids copies to the active pane's folder · View menu (Alt) to undo", "보내기 > Grids로 지금 패널 폴더에 복사 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_SENDTO, false) => ("Grids' own Send to shortcut removed · View menu (Alt) to undo", "Grids가 넣은 보내기 바로 가기를 뺌 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_FAV_QUICK, true) => ("Favourites go to Explorer's Quick access too · View menu (Alt) to undo", "즐겨찾기를 탐색기 빠른 액세스에도 고정 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_FAV_QUICK, false) => ("Only Grids' own Quick access pins come off · View menu (Alt) to undo", "빠른 액세스에서 Grids가 고정한 것만 뺌 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_TRAY, true) => ("Minimized, Grids goes to the notification area · View menu (Alt) to undo", "최소화하면 알림 영역으로 감 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_TRAY, false) => ("Minimized, Grids stays on the taskbar · View menu (Alt) to undo", "최소화하면 작업 표시줄에 남음 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_ON_TOP, true) => ("Always on top · not while maximized or full screen · View menu (Alt) to undo", "Grids를 항상 위에 · 최대화·전체 화면일 때는 쉼 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_ON_TOP, false) => ("Always on top: off · View menu (Alt) to undo", "항상 위에 두기 끔 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_NO_CAPTURE, true) => ("Hidden from sharing, captures, remote control · View menu (Alt) or restart", "공유·내 캡처·원격 제어에서 숨김 · 보기 메뉴(Alt)나 Grids를 다시 켜면 풀림"),
        (ID_NO_CAPTURE, false) => ("Screen sharing and captures show Grids again · View menu (Alt) to undo", "화면 공유·캡처에 Grids가 다시 보임 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_DLGJUMP, true) => ("Ctrl+Alt+G in file dialogs: on · View menu (Alt) to undo", "파일 대화 상자 Ctrl+Alt+G 켬 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_DLGJUMP, false) => ("Ctrl+Alt+G in file dialogs: off · View menu (Alt) to undo", "파일 대화 상자 Ctrl+Alt+G 끔 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_EXPLORER_GRAB, true) => ("Ctrl+Alt+G in Explorer: move to Grids, on · View menu (Alt) to undo", "탐색기 Ctrl+Alt+G로 Grids로 옮기기 켬 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_EXPLORER_GRAB, false) => ("Ctrl+Alt+G in Explorer: move to Grids, off · View menu (Alt) to undo", "탐색기 Ctrl+Alt+G로 Grids로 옮기기 끔 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_FOLLOW, true) => ("Follow Windows light/dark: on · View menu (Alt) to undo", "Windows 라이트·다크 따르기 켬 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_FOLLOW, false) => ("Follow Windows light/dark: off · View menu (Alt) to undo", "Windows 라이트·다크 따르기 끔 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_KEY_TIPS, true) => ("Shortcut tips on the status line: on · View menu (Alt) to undo", "상태줄 단축키 팁 켬 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_KEY_TIPS, false) => ("Shortcut tips on the status line: off · View menu (Alt) to undo", "상태줄 단축키 팁 끔 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_CTRL_HINTS, true) => ("Hold Ctrl to show shortcut hints: on · View menu (Alt) to undo", "Ctrl을 길게 눌러 단축키 보기 켬 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_CTRL_HINTS, false) => ("Hold Ctrl to show shortcut hints: off · View menu (Alt) to undo", "Ctrl을 길게 눌러 단축키 보기 끔 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_TC_KEYS, true) => return view_help(id, false, ko), // the keys it turned on
        (ID_TC_KEYS, false) => ("Total Commander keys: off · View menu (Alt) to undo", "Total Commander 키로 쓰기 끔 · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_UPDATES, true) => ("Update checks on (GitHub) · View menu (Alt) to undo", "업데이트 확인 켬 (GitHub) · 보기 메뉴(Alt)에서 되돌리기"),
        (ID_UPDATES, false) => ("Update checks off: no network use · View menu (Alt) to undo", "업데이트 확인 끔: 네트워크 안 씀 · 보기 메뉴(Alt)에서 되돌리기"),
        _ => return None,
    };
    Some(if ko { k } else { en })
}

// A switch's state where it really lives: the shell's own setting (hidden files, extensions, check boxes), the registry (start
// with Windows), what is really registered or there (Win+Alt+E, the notification area icon), else the setting.
pub(crate) unsafe fn toggle_state(id: usize) -> Option<bool> {
    Some(match id {
        ID_HIDDEN => hidden(),
        ID_EXT => extensions(),
        ID_CHECKS => item_checks(),
        ID_AUTOSTART => autostart_on(),
        ID_STARTMENU => startmenu_on(),
        ID_SENDTO => sendto_on(),
        ID_TABS => TABS_ON.load(Ordering::Relaxed),
        _ => {
            return app(|a| {
                Some(match id {
                    ID_TREE => a.s.tree,
                    ID_FULL => a.full.is_some(),
                    ID_TREE_QUICK => a.s.tree_quick,
                    ID_COMPACT => a.s.compact,
                    ID_BIG => a.s.big_buttons,
                    ID_KIND_INK => a.s.kind_ink,
                    ID_DIM_IDLE => a.s.dim_idle,
                    ID_FIT_NAME => a.s.fit_name,
                    ID_DBLUP => a.s.dblup,
                    ID_SPOT => a.s.spot,
                    ID_NET_REFRESH => a.s.net_refresh,
                    ID_QUEUE => a.s.queue_copies,
                    ID_EXT_TAB => a.s.ext_tab,
                    ID_HOTKEY => a.hot_on,
                    ID_BRING_HERE => a.s.bring_here,
                    ID_TO_MOUSE => a.s.to_mouse,
                    ID_FAV_QUICK => a.s.fav_quick,
                    ID_TRAY => a.tray_on,
                    ID_ON_TOP => a.on_top,
                    ID_NO_CAPTURE => a.no_capture,
                    ID_DLGJUMP => a.s.dlgjump,
                    ID_EXPLORER_GRAB => a.s.explorer_grab,
                    ID_FOLLOW => a.s.follow,
                    ID_KEY_TIPS => a.s.key_tips,
                    ID_CTRL_HINTS => a.s.ctrl_hints,
                    ID_TC_KEYS => a.s.tc_keys,
                    ID_UPDATES => a.s.updates,
                    _ => return None,
                })
            })
        }
    })
}

// Runs a switch's flip, then says on the status line for 4 seconds what it is now and how to undo it (toggle_note),
// only if it really changed: a flip refused (a splitter drag, a failed registration that set its own note, a policy
// holding a Windows setting) says nothing. A held key (repeat) shows each state without reading it out; the key let
// go (toggle_held_up), the state it ended on is read once, so what was heard is what is there.
pub(crate) unsafe fn toggle_said(id: usize, repeat: bool, flip: impl FnOnce()) {
    if !repeat {
        TOGGLE_HELD.set(None);
    }
    let before = toggle_state(id);
    flip();
    let after = toggle_state(id);
    let (Some(on), true) = (after, before.is_some() && before != after) else { return };
    if repeat {
        TOGGLE_HELD.set(Some(id));
    }
    toggle_note_show(id, on, repeat);
}

// A switch's note on the status line for 4 seconds; `quiet`: shown but not read out.
unsafe fn toggle_note_show(id: usize, on: bool, quiet: bool) {
    let Some(text) = toggle_note(id, on, KO.load(Ordering::Relaxed)) else { return };
    app(|a| {
        let until = Instant::now() + Duration::from_secs(4);
        a.note = Some((text.into(), until));
        // a held key's flips stay out of the recent notes too: its first press and, let go, the state it ended
        // on (toggle_held_up) are logged, so the last line there is what is on screen
        if quiet {
            a.said = Some(until);
            a.logged = Some(until);
        }
    });
    update_status(); // outside the borrow: a screen reader may call straight back in
}

// A key let go after a held Ctrl+H / Ctrl+Shift+E flipped its switch on repeats: the state it ended on, read once.
pub(crate) unsafe fn toggle_held_up() {
    if let Some(id) = TOGGLE_HELD.take() {
        if let Some(on) = toggle_state(id) {
            toggle_note_show(id, on, false);
        }
    }
}

thread_local! {
    // the switch a held key's repeats flipped since its first press: read out when a key is let go
    static TOGGLE_HELD: Cell<Option<usize>> = const { Cell::new(None) };
}

// The ⇄ menu: told apart in open_in_pick's order (its pane rows and folder numbers share ranges with the shell
// helpers). `head`: a submenu's heading, by its first item; grey there means it can't open, so it says when it can.
pub(crate) fn open_in_help(id: usize, head: bool, ko: bool) -> Option<&'static str> {
    let send = |mv: bool| match (mv, head) {
        (false, true) => ("Copies the selected items to another pane's folder or a saved one", "선택한 항목을 다른 패널·즐겨찾기·최근 폴더로 복사합니다"),
        (true, true) => ("Moves the selected items to another pane's folder or a saved one", "선택한 항목을 다른 패널·즐겨찾기·최근 폴더로 옮깁니다"),
        (false, false) => ("Copies the selected items into that folder (grey: can't go there)", "선택한 항목을 그 폴더로 복사합니다 (회색: 보낼 수 없는 곳)"),
        (true, false) => ("Moves the selected items into that folder (grey: can't go there)", "선택한 항목을 그 폴더로 옮깁니다 (회색: 보낼 수 없는 곳)"),
    };
    let (en, k) = match open_in_pick(id) {
        _ if id == ID_FIT => ("The few items that suit the selected files, or this folder with none selected", "고른 파일에 쓸 만한 기능만 모아 보여 줍니다 (고른 것이 없으면 이 폴더용)"),
        OpenPick::Open(_) => ("Opens the selected folder, or this one, there; several: one per pane from there", "선택한 폴더(없으면 지금 폴더)를 엽니다. 여러 개면 그 패널부터 하나씩"),
        OpenPick::Swap(_) if head => ("Trades places with another pane (needs 2 or more panes)", "다른 패널과 자리를 맞바꿉니다 (패널이 2개 이상일 때)"),
        OpenPick::Swap(_) => ("This pane and that one trade places in the grid", "이 패널과 고른 패널의 자리를 맞바꿉니다"),
        OpenPick::Diff(_) if head => ("Selects files only on one side or newer there (folders on disk)", "한쪽에만 있거나 더 새 파일을 선택합니다 (디스크의 폴더끼리)"),
        OpenPick::Diff(_) => ("Selects, in both panes, files only on one side or newer there", "두 패널에서 한쪽에만 있거나 더 새 파일을 선택합니다"),
        OpenPick::Lock(_) if head => ("Browse one pane and the other follows the same way (folders on disk)", "한 패널에서 폴더를 옮기면 다른 패널도 똑같이 따라갑니다 (디스크의 폴더)"),
        OpenPick::Lock(_) => ("Links this pane with that one; the checked one again unlinks", "이 패널과 그 패널을 묶습니다 (체크된 패널을 다시 고르면 풀기)"),
        OpenPick::Send { mv, .. } => send(mv),
        OpenPick::SendAll => ("Copies the selection to every other pane's folder at once, one Ctrl+Z each", "선택한 항목을 다른 패널 폴더 모두에 한 번에 복사합니다 (Ctrl+Z는 폴더마다)"),
        OpenPick::MoveLink => ("Programs still open it at the old path; on such a link, brings it back", "옛 경로로도 그대로 열립니다. 이미 옮긴 연결이면 폴더를 제자리로 되돌립니다"),
        OpenPick::Again => ("Sends the selection where the last one went (grey: can't go there)", "선택한 항목을 방금 보낸 폴더로 다시 보냅니다 (회색: 보낼 수 없는 곳)"),
        OpenPick::Elsewhere => match send_pick(id) {
            Some(SendPick::Choose(false)) if !head => ("Copies the selected items to a folder you pick", "선택한 항목을 직접 고른 폴더로 복사합니다"),
            Some(SendPick::Choose(true)) if !head => ("Moves the selected items to a folder you pick", "선택한 항목을 직접 고른 폴더로 옮깁니다"),
            Some(SendPick::Choose(mv) | SendPick::To(mv, _)) => send(mv),
            None => return None,
        },
        OpenPick::Shell => match id {
            _ if LOOKING.load(Ordering::SeqCst) == if is_extra_pick(id) { ID_EXTRA_TO } else if is_moved_pick(id) { ID_MOVED_TO } else { id } => ("Stops looking; nothing has been changed yet", "찾기를 멈춥니다 (아직 바꾼 것은 없음)"),
            ID_INUSE => ("Shows which programs hold the selected files open", "선택한 파일을 열고 있는 프로그램을 보여 줍니다"),
            ID_UNBLOCK => ("Clears the downloaded-from-the-internet mark from the selection; asks first", "선택한 파일·폴더의 '인터넷에서 받음' 표시를 지웁니다 (먼저 물어봄)"),
            ID_WM_PAIR => ("Compares the 2 selected items side by side in WinMerge", "선택한 2개를 WinMerge로 나란히 비교합니다"),
            ID_DOCCMP => ("What changed between two HWP, Word, PowerPoint or text files, in the browser", "한글·워드·파워포인트·텍스트 파일 2개의 바뀐 글을 나란히 봅니다"),
            ID_RECODE => ("UTF-8 copies beside them that Excel and other devices read right; originals stay", "엑셀·다른 기기에서도 글자가 제대로 보이는 사본을 옆에 만듭니다 (원본 그대로)"),
            ID_MERGE => ("In name order into one new file, a CSV's header only once; originals stay", "이름순으로 새 파일 하나에 잇고 CSV 제목 줄은 한 번만 넣습니다 (원본 그대로)"),
            ID_PRINT => ("Up to 200 files to the default printer in list order; asks first, again stops", "200개까지 목록 순서대로 기본 프린터로 보냅니다 (먼저 물어봄, 다시 누르면 중지)"),
            ID_HASH => ("SHA-256 of up to 50 selected files, no folders; again stops it", "파일 50개까지 SHA-256 (폴더 제외, 다시 누르면 중지)"),
            ID_GROUP => ("Puts the selected items in a new folder to name; Ctrl+Z undoes it", "선택한 항목을 새 폴더에 넣고 이름을 정합니다 (Ctrl+Z로 되돌림)"),
            ID_UNGROUP => ("Moves what's inside up into this folder, then removes the empty folder", "폴더 안의 항목을 이 폴더로 꺼내고 빈 폴더를 지웁니다"),
            ID_STAMP => ("Copies with the date and time in the name; Ctrl+Z removes them", "이름에 날짜·시각을 붙인 사본을 만듭니다 (Ctrl+Z로 지움)"),
            ID_COPIES => ("One copy per name copied from Excel or Notepad: Form_Kim.xlsx; asks first", "엑셀·메모장에서 복사한 이름마다 양식_홍길동처럼 사본을 만듭니다 (먼저 물어봄)"),
            ID_REPLACE => ("Copy the new file first; the old content stays beside it as a dated copy", "새 파일을 먼저 복사해 두세요. 옛 내용은 날짜 붙인 사본으로 옆에 남습니다"),
            ID_LOGIN => ("They open by themselves when you sign in (up to 10); ticked: again stops it", "로그인하면 저절로 열리게 합니다 (10개까지, 체크된 것은 다시 누르면 해제)"),
            ID_EMPTY => ("Empty subfolders here go to the Recycle Bin after asking; Ctrl+Z", "하위의 빈 폴더를 물어본 뒤 휴지통으로 보냅니다 (Ctrl+Z로 되돌림)"),
            ID_JUNK => ("Mac, Windows, Office leftovers to the Recycle Bin (or for good); asks first", "맥·Thumbs.db·오피스 ~$ 찌꺼기를 물어본 뒤 휴지통(없으면 영구 삭제)으로"),
            ID_COMPOSE => ("Names whose letters came apart on a Mac, joined in subfolders too; asks first", "맥에서 풀려 온 한글·é 이름을 하위 폴더까지 합칩니다 (먼저 물어봄)"),
            ID_UNDELETE => ("Lists what was deleted from here, newest first, to put back", "여기서 지운 항목을 최근 순으로 보여 주고 휴지통에서 제자리로 되살립니다"),
            ID_UNSYNCED => ("Files here and below not uploaded yet; only inside a cloud button's folder", "하위 폴더까지 안 올라간 파일을 찾습니다 (클라우드 폴더 버튼이 있는 폴더 안)"),
            ID_CONFLICTS => ("Second copies OneDrive or Dropbox kept when two PCs changed one file", "두 PC에서 따로 고쳐 둘로 갈라진 파일을 하위 폴더까지 이름으로 찾습니다"),
            ID_FETCH => ("Online-only files, subfolders too, onto this PC; asks first, again stops", "인터넷 없이 쓰게 하위 폴더까지 받아 둡니다 (먼저 물어봄, 다시 누르면 중지)"),
            ID_FREEUP => ("Uploaded files over 30 days old go online-only to free disk space; asks first", "30일 넘은 파일(업로드 끝난 것만)을 온라인 전용으로 바꿉니다 (먼저 물어봄)"),
            ID_CHANGED => ("The 20 files changed last here and in subfolders, newest first; again stops", "하위 폴더까지 최근에 고친 파일 20개를 최신순으로 봅니다 (다시 누르면 중지)"),
            ID_LONGPATH => ("Paths over 259 characters (Excel: 218), subfolders too; again stops", "경로가 259자(엑셀 218자)를 넘는 파일을 하위 폴더까지 찾습니다 (다시 누르면 중지)"),
            ID_DUPES => ("Selects all but one of each set of same-content files; again stops", "내용이 같은 파일을 하나씩만 남기고 선택합니다 (다시 누르면 중지)"),
            ID_OLDVER => ("Same names but for _v2, final or a copy's date; the newest of each stays", "이름 끝의 _v2·최종·사본 날짜만 다른 파일을 최신만 남기고 선택합니다"),
            ID_GREP => ("Files here and in subfolders with that text inside, with the line", "이 폴더와 하위 폴더에서 그 글자가 든 파일을 맞은 줄과 함께 찾습니다"),
            ID_USAGE => ("What takes up the most space in this folder", "이 폴더에서 무엇이 용량을 많이 차지하는지 봅니다"),
            ID_LIST => ("Names, sizes and dates as a table, to paste into Excel", "이름·크기·날짜를 표로 복사해 엑셀에 붙여 넣게 합니다"),
            ID_CLIPADD => ("Adds the selection to what's already copied, for one paste", "이미 복사한 것에 선택을 더해 한 번에 붙여 넣게 합니다"),
            ID_RESTORE => ("Selects again what was selected in this folder before", "이 폴더에서 전에 고른 항목을 다시 선택합니다"),
            ID_PAIRS => ("Adds files with the same name but another extension: RAW, XMP, subtitles", "이름이 같고 확장명만 다른 RAW·XMP·자막 파일을 선택에 더합니다"),
            ID_CLIPSEL => ("Selects the names or numbers copied from a mail, Excel or another pane", "메일·엑셀·다른 패널에서 복사한 이름·번호대로 선택합니다"),
            ID_MKLIST => ("A folder here for each name copied from Excel or Notepad; asks first", "엑셀·메모장에서 복사한 이름마다 여기에 폴더를 만듭니다 (먼저 물어봄)"),
            ID_EXPLORER => ("This folder in an Explorer window, with the selection if it can", "이 폴더를 탐색기 창으로 엽니다 (되면 선택도 그대로)"),
            ID_WT_TABS => ("Each pane's folder as a tab of one new Windows Terminal window", "패널마다 그 폴더에서 시작하는 탭을 Windows 터미널 새 창에 엽니다"),
            ID_LINK => ("This pane goes to the folder of the shortcut's file, or of a found item", "바로 가기의 원본이나 검색으로 찾은 항목이 있는 폴더로 가서 선택합니다"),
            ID_ORG_KIND => ("Moves the selected files into Pictures, Documents … folders by extension", "선택한 파일을 확장명에 따라 사진·문서 등 종류별 폴더로 옮깁니다"),
            ID_ORG_NAME => ("One folder per file name; subtitles go with their video, RAW with JPG", "파일 이름마다 폴더를 만들어 옮깁니다 (영상과 자막, RAW와 JPG는 함께)"),
            ID_ORG_MATCH => ("To the folder here whose name is in the file's name; unclear ones stay", "파일 이름에 폴더 이름이 들어 있으면 그 폴더로 옮깁니다 (애매하면 그대로)"),
            p if is_part_pick(p) => ("New numbered folders filled in name order up to that; pairs stay together", "이름순으로 그만큼씩 묶음 01, 02 … 새 폴더에 담습니다 (짝 파일은 함께)"),
            p if is_org_pick(p) => ("Moves the selected files (no folders) by date, kind, name, count or size", "선택한 파일을 날짜·종류·이름별로, 또는 개수·용량씩 폴더로 옮깁니다 (파일만)"),
            ID_SAME => ("Selects smaller or converted copies of a photo; the biggest of each stays", "가장 큰 사진만 남기고 작은 사본·형식만 바꾼 사본을 선택합니다"),
            ID_THUMBS => ("Kept in this PC's Windows cache, USB photos too; again stops after this file", "이 PC의 Windows 썸네일 저장소에 둠(USB 사진도), 다시 누르면 지금 파일까지만"),
            ID_THUMBS_NEW => ("For a black or out-of-date thumbnail: asks Windows to make it again", "검게 나오거나 옛 그림이 남은 썸네일을 Windows에 다시 만들게 합니다"),
            ID_PHOTO_CLEAN => ("Same picture minus place, camera and date taken, beside it; originals stay", "찍은 곳·기기·시각 정보만 뺀 사본을 옆에 만듭니다 (화질과 원본은 그대로)"),
            ID_PHOTO_PDF => ("The selected photos in name order as one A4 PDF beside them; originals stay", "고른 사진을 이름순으로 한 쪽씩 담은 A4 PDF를 옆에 만듭니다 (원본 그대로)"),
            ID_DOC_PICS => ("Pictures in Word, PowerPoint, Excel or HWP files, as they are, to a new folder", "워드·파워포인트·엑셀·한글 문서 속 사진을 그대로 새 폴더에 저장합니다"),
            p if is_photo_pick(p) && head => ("Photos: small copies, PDF, background, out of documents, same photo, thumbnails", "사진의 작은 사본·PDF, 배경, 문서 속 사진 꺼내기, 같은 사진 찾기, 썸네일"),
            p if is_photo_pick(p) => ("Smaller copies of the selected photos beside them; originals stay", "선택한 사진의 작은 사본을 옆에 만듭니다 (원본은 그대로)"),
            p if is_wall_pick(p) && head => ("The selected photo as the desktop background, on every monitor or just one", "고른 사진을 바탕 화면 배경으로: 모든 모니터 또는 고른 모니터에만"),
            ID_WALL => ("Every monitor gets the photo (of several, the first by name)", "모든 모니터의 배경을 그 사진으로 바꿉니다 (여러 장이면 이름순 첫 장)"),
            p if p == ID_WALL + 1 => ("In name order, one photo per monitor from the left; monitors left over stay", "이름순으로 왼쪽 모니터부터 한 장씩 넣습니다 (남는 모니터는 그대로)"),
            p if is_wall_pick(p) => ("Only that monitor gets the photo (of several, the first by name)", "그 모니터의 배경만 바꿉니다 (여러 장이면 이름순 첫 장)"),
            ID_SPLIT_STOP => ("Stops it; the pieces or file it was making are removed", "멈추고 만들던 조각·파일은 지웁니다"),
            ID_JOIN if !head => ("Joins .001, .002 … back into one file beside them; pieces stay", "조각 .001, .002 …를 옆에 원래 파일 하나로 합칩니다 (조각은 그대로)"),
            p if is_split_pick(p) => ("One file into .001, .002 … pieces of that size, or a .001 joined back", "파일 하나를 그 크기의 .001, .002 … 조각으로 나누거나 .001을 합칩니다"),
            ID_TOUCH_DIRS if !head => ("Folders and their subfolders get their newest file's date; asks first", "폴더를 하위 폴더까지 안의 최근 파일 날짜로 맞춥니다 (먼저 물어봄)"),
            p if is_touch_pick(p) => ("Files to the date taken or now, folders to their newest file's, or back", "파일은 찍은 날짜·지금, 폴더는 안의 최근 파일 날짜로 바꾸거나 되돌립니다"),
            p if is_unpack_pick(p) && head => ("Each selected ZIP, 7z or RAR into a folder of its name; Ctrl+Z", "고른 ZIP·7z·RAR를 각각 이름이 같은 폴더에 풉니다 (Ctrl+Z로 되돌림)"),
            p if is_unpack_pick(p) => ("Unpacks the selected archives into that folder (grey: can't go there)", "고른 압축 파일을 그 폴더에 풉니다 (회색: 풀 수 없는 곳)"),
            p if is_pack_pick(p) && head => ("One ZIP of the selected files and folders, named after them", "고른 파일·폴더를 그 이름을 딴 ZIP 파일 하나로 묶습니다"),
            p if is_pack_pick(p) => ("Makes the ZIP in that folder (grey: can't make one there)", "그 폴더에 ZIP을 만듭니다 (회색: 만들 수 없는 곳)"),
            p if is_skel_pick(p) && head => ("The selected folders and all their subfolders, empty, without files", "고른 폴더와 그 하위 폴더를 파일 없이 빈 폴더로 만듭니다"),
            ID_SKEL_CHOOSE => ("Makes the folder structure in a folder you pick (no files)", "직접 고른 폴더에 폴더 구조만 만듭니다 (파일 없이)"),
            p if is_skel_pick(p) => ("Makes the folder structure in that folder (grey: can't go there)", "그 폴더에 폴더 구조만 만듭니다 (회색: 만들 수 없는 곳)"),
            p if is_newer_pick(p) && head => ("Only what the target lacks or has older, through subfolders; never asks", "대상에 없거나 더 오래된 것만 하위 폴더까지 복사 (묻지 않음)"),
            ID_NEWER_STOP => ("Stops every comparison under way; nothing is copied", "진행 중인 비교를 모두 멈춥니다 (복사는 하지 않음)"),
            ID_NEWER_CHOOSE => ("Copies the new and changed files to a folder you pick", "직접 고른 폴더에 새 파일·바뀐 파일만 복사합니다"),
            p if is_newer_pick(p) => ("Copies the new and changed files to that folder (grey: can't go there)", "그 폴더에 새 파일·바뀐 파일만 복사합니다 (회색: 갈 수 없는 곳)"),
            p if is_fastcopy_pick(p) && head => ("Up to 8 files at a time for a NAS or SSD; replaces none, no Ctrl+Z", "파일을 최대 8개씩 동시에 복사 (이미 있는 파일은 그대로, Ctrl+Z 안 됨)"),
            ID_FASTCOPY_STOP => ("Stops it, the files it is on too; what was copied stays", "지금 복사 중인 파일까지 멈춥니다 (이미 복사한 파일은 남음)"),
            ID_FASTCOPY_CHOOSE => ("Copies several files at a time to a folder you pick", "직접 고른 폴더에 파일을 여러 개씩 동시에 복사합니다"),
            p if is_fastcopy_pick(p) => ("Copies several files at a time to that folder (grey: can't go there)", "그 폴더에 파일을 여러 개씩 동시에 복사합니다 (회색: 갈 수 없는 곳)"),
            p if is_keep_pick(p) && head => ("Same subfolders made there, each item in its own; asks before replacing", "원래 있던 하위 폴더를 대상에도 만들어 제자리에 복사 (같은 파일은 물어봄)"),
            ID_KEEP_CHOOSE => ("Copies into the same subfolders under a folder you pick", "직접 고른 폴더에 하위 폴더 구조를 살려 복사합니다"),
            p if is_keep_pick(p) => ("Copies into the same subfolders under that folder (grey: can't go there)", "그 폴더에 하위 폴더 구조를 살려 복사합니다 (회색: 갈 수 없는 곳)"),
            p if is_have_pick(p) && head => ("Selects files here whose content another pane has too, subfolders included", "내용이 같은 파일이 다른 패널(하위 폴더까지)에 이미 있으면 선택합니다"),
            p if is_have_pick(p) => ("Selects files here that are in that folder too, under any name", "이름이 달라도 그 폴더에 똑같은 내용으로 있는 파일을 선택합니다"),
            p if is_extra_pick(p) && head => ("This folder is the backup: what the original lost goes, subfolders too; asks", "이 폴더가 백업: 원본에서 지웠거나 이름이 바뀐 것을 하위 폴더까지 정리 (물어봄)"),
            p if is_extra_pick(p) => ("That pane is the original: what only this folder has goes, after asking", "그 패널이 원본: 이 폴더에만 남아 있는 것을 물어본 뒤 지웁니다"),
            p if is_moved_pick(p) && head => ("This folder is the backup: what the original moved or renamed moves too; asks", "이 폴더가 백업: 원본에서 옮기거나 이름 바꾼 파일을 똑같이 옮김 (물어봄)"),
            p if is_moved_pick(p) => ("That pane is the original: what was moved or renamed there moves here too", "그 패널이 원본: 거기서 옮기거나 이름 바꾼 파일을 여기서도 옮깁니다"),
            p if (ID_WM_PANE..ID_WM_PANE + MAXP).contains(&p) => ("Compares this folder with that pane's in WinMerge", "이 폴더와 그 패널 폴더를 WinMerge로 비교합니다"),
            _ => return None,
        },
        OpenPick::Nothing | OpenPick::Unknown => return None,
    };
    Some(if ko { k } else { en })
}

// Why a grey item of the ⇄ menu can't be used now and what to do about it, by the same conditions its menu function
// greys it with (change one, change it here too). None where the state doesn't tell for sure (a job under way, a
// file kind, a pane row that can't be a target): open_in_help's line stays.
pub(crate) fn grey_why(id: usize, head: bool, s: &OpenInState, ko: bool) -> Option<&'static str> {
    let alone = ("Only one pane is open: choose a layout with 2 or more", "패널이 하나뿐임: 레이아웃에서 2개 이상으로 늘리세요");
    let off_disk = ("Not available here: open a folder on a drive", "여기서는 못 씀: 드라이브 안의 폴더를 여세요");
    let busy = ("A checksum or same-content search is running: wait until it ends", "체크섬이나 같은 내용 찾기가 도는 중: 끝나면 쓸 수 있음");
    let one_file = ("Select just one file, not a folder", "폴더가 아닌 파일을 하나만 고르세요");
    let unpicked = s.picked.err().map(|why| match why {
        Pick::Empty => ("Nothing is selected now: select items in the list first", "지금은 고른 항목이 없음: 목록에서 먼저 고르세요"),
        Pick::TooMany => ("More than 10,000 items are selected: select fewer", "고른 항목이 1만 개를 넘음: 줄여서 고르세요"),
        Pick::Unreadable => ("Some selected items aren't on a drive: select only files and folders there", "디스크 파일이 아닌 항목이 섞임: 드라이브의 파일·폴더만 고르세요"),
    });
    let n = s.picked.unwrap_or(0);
    let when = |on: bool, why: (&'static str, &'static str)| on.then_some(why);
    let why = match open_in_pick(id) {
        _ if id == ID_FIT && head => when(!s.on_disk, off_disk).or(unpicked), // not its title inside, which is always grey
        OpenPick::Swap(_) | OpenPick::Lock(_) if head => when(s.alone, alone),
        OpenPick::Diff(_) if head => when(s.alone, alone).or(when(!s.on_disk, off_disk)),
        OpenPick::Shell => match id {
            p if (ID_WM_PANE..ID_WM_PANE + MAXP).contains(&p) && head => when(s.alone, alone),
            p if is_have_pick(p) && head => when(s.alone, alone).or(when(!s.on_disk, off_disk)).or(when(s.busy, busy)),
            p if (is_extra_pick(p) || is_moved_pick(p)) && head => when(s.alone, alone).or(when(!s.on_disk, off_disk)),
            // the folder, whatever is selected
            ID_EMPTY | ID_JUNK | ID_COMPOSE | ID_UNDELETE | ID_CHANGED | ID_LONGPATH | ID_OLDVER | ID_GREP | ID_USAGE | ID_CLIPSEL | ID_MKLIST => when(!s.on_disk, off_disk),
            ID_DUPES | ID_SAME => when(!s.on_disk, off_disk).or(when(s.busy, busy)),
            // grey nowhere else
            ID_THUMBS | ID_THUMBS_NEW => when(!s.on_disk, off_disk).or(Some(("Only in folders on this PC's drives or a USB drive, not on a network", "이 PC나 USB 드라이브의 폴더에서만 쓸 수 있음 (네트워크 폴더는 안 됨)"))),
            // the selection, wherever it is
            ID_INUSE | ID_CLIPADD | ID_PRINT => unpicked,
            ID_LOGIN => unpicked
                .or(when(n > LOGIN_MAX, ("More than 10 items are selected: select up to 10", "고른 항목이 10개를 넘음: 10개까지만 고르세요")))
                .or(match s.login {
                    NoLogin::Fine => None,
                    NoLogin::Startup => Some(("Already in the Startup folder: select the original instead", "이미 시작 프로그램 폴더 안에 있음: 원본을 고르세요")),
                    NoLogin::Grids => Some(("For Grids: View > Windows integration > Start with Windows", "Grids는 보기 > Windows 연동 > Windows 시작 시 실행에서 켜세요")),
                }),
            p if is_pack_pick(p) || is_newer_pick(p) || is_fastcopy_pick(p) => unpicked,
            p if is_unpack_pick(p) => unpicked.or(when(!s.archive, ("No archive is selected: select ZIP, 7z or RAR files", "고른 압축 파일이 없음: ZIP·7z·RAR 파일을 고르세요"))),
            p if is_skel_pick(p) => unpicked.or(when(s.no_dirs, ("Only files are selected: select a folder", "파일만 골랐음: 폴더를 고르세요"))),
            p if is_split_pick(p) => unpicked.or(when(n != 1 || !s.no_dirs, one_file)),
            ID_DOCCMP => unpicked.or(when(n != 2, ("Select exactly 2 documents", "문서를 정확히 2개 고르세요"))),
            ID_HASH => unpicked
                .or(when(!s.no_dirs, ("A folder is selected too: select only files", "폴더가 섞여 있음: 파일만 고르세요")))
                .or(when(n > HASH_MAX, ("More than 50 files are selected: select up to 50", "고른 파일이 50개를 넘음: 50개까지만 고르세요")))
                .or(when(s.busy, busy)),
            // the selection, in a folder on disk
            ID_UNBLOCK if s.no_unblock => None,
            p if p == ID_TOUCH + 2 => None, // undo: needs no selection, only a change to undo
            ID_MERGE => when(!s.on_disk, off_disk)
                .or(unpicked)
                .or(when(!s.no_dirs, ("A folder is selected too: select only files", "폴더가 섞여 있음: 파일만 고르세요")))
                .or(when(n < 2, ("Only one file is selected: select 2 or more", "파일을 하나만 골랐음: 2개 이상 고르세요")))
                .or(when(!s.merge, ("Select up to 1,000 files of one type in one folder: CSV, TSV, TXT or LOG", "한 폴더의 같은 종류 파일만 1,000개까지: CSV·TSV·TXT·LOG 중 하나"))),
            ID_DOC_PICS => when(!s.on_disk, off_disk)
                .or(unpicked)
                .or(when(!s.no_dirs, ("A folder is selected too: select only files", "폴더가 섞여 있음: 파일만 고르세요")))
                .or(when(!s.docs, ("No document is selected: select Word, PowerPoint, Excel, ODF or HWP files", "고른 문서가 없음: 워드·파워포인트·엑셀·ODF·한글 문서를 고르세요"))),
            p if is_wall_pick(p) => when(!s.on_disk, off_disk)
                .or(unpicked)
                .or(when(!s.no_dirs, ("A folder is selected too: select only files", "폴더가 섞여 있음: 파일만 고르세요")))
                .or(when(!s.walls, ("No photo for it is selected: select JPG, PNG, BMP or TIFF files", "배경으로 쓸 사진이 없음: JPG·PNG·BMP·TIFF 파일을 고르세요"))),
            ID_UNBLOCK | ID_RECODE | ID_GROUP | ID_UNGROUP | ID_STAMP => when(!s.on_disk, off_disk).or(unpicked),
            ID_COPIES => when(!s.on_disk, off_disk).or(unpicked).or(when(n != 1, ("Select just one file or folder to copy", "사본을 만들 파일이나 폴더를 하나만 고르세요"))),
            ID_REPLACE => when(!s.on_disk, off_disk).or(unpicked).or(when(n != 1 || !s.no_dirs, one_file)),
            p if is_org_pick(p) || is_photo_pick(p) || p == ID_PHOTO_CLEAN || p == ID_PHOTO_PDF || is_touch_pick(p) => when(!s.on_disk, off_disk).or(unpicked),
            _ => None,
        },
        _ => None,
    };
    why.map(|(en, k)| if ko { k } else { en })
}

// What a pane's address (ID_EDIT) or name filter (ID_FILTER) takes, on the status line while it is typed in
// (Chrome's "Search or type URL", VS Code's quick open): the ways in that the edit itself doesn't show.
pub(crate) fn field_help_text(id: i32, ko: bool) -> &'static str {
    match (id == ID_EDIT, ko) {
        (true, false) => "Enter go  ·  ↑/↓ earlier commands  ·  Tab complete a name  ·  part of a folder name: recent or favourite  ·  cmd, wt, powershell: run here  ·  Ctrl+Enter run on the selected files  ·  Ctrl+Shift+Enter as administrator  ·  Esc cancel",
        (true, true) => "Enter 이동  ·  ↑/↓ 이전 명령  ·  Tab 이름 자동완성  ·  폴더 이름 일부 = 최근·즐겨찾기  ·  cmd·wt·powershell = 이 폴더에서 실행  ·  Ctrl+Enter 고른 파일로 실행  ·  Ctrl+Shift+Enter 관리자  ·  Esc 취소",
        (false, false) => "*.pdf;*.txt or part of a name  ·  !draft leaves out  ·  ↓ first match  ·  ↑ earlier filters  ·  Alt+↓ file types  ·  Enter apply now  ·  Ctrl+Enter in every pane  ·  Shift+Enter Windows Search in subfolders too  ·  Esc clear",
        (false, true) => "*.pdf;*.txt 또는 이름 일부  ·  !초안 = 빼고  ·  ↓ 맞는 첫 항목  ·  ↑ 이전 필터  ·  Alt+↓ 파일 종류  ·  Enter 바로 적용  ·  Ctrl+Enter 모든 패널에  ·  Shift+Enter 하위 폴더까지 Windows 검색  ·  Esc 지우기",
    }
}

// The same for screen readers, read after the edit's name each time it takes the focus, so kept shorter.
pub(crate) fn field_desc(id: i32, ko: bool) -> &'static str {
    match (id == ID_EDIT, ko) {
        (true, false) => "A path, part of a recent or favourite folder's name, or cmd, wt, powershell to run here. ↑/↓ earlier commands, Tab completes a name, Ctrl+Enter runs it on the selected files, Ctrl+Shift+Enter runs as administrator, Esc cancels",
        (true, true) => "경로, 최근·즐겨찾기 폴더 이름 일부, 또는 이 폴더에서 실행할 cmd·wt·powershell. ↑/↓ 이전 명령, Tab 이름 자동완성, Ctrl+Enter 고른 파일로 실행, Ctrl+Shift+Enter 관리자로 실행, Esc 취소",
        (false, false) => "Names like *.pdf;*.txt or part of a name, !draft to leave out. ↓ goes to the first match, ↑ earlier filters, Alt+↓ file types, Enter applies now, Ctrl+Enter applies in every pane, Shift+Enter searches this folder and its subfolders with Windows Search, Esc clears",
        (false, true) => "*.pdf;*.txt 같은 이름이나 이름 일부, !초안은 빼고. ↓ 맞는 첫 항목으로, ↑ 이전 필터, Alt+↓ 파일 종류, Enter 바로 적용, Ctrl+Enter 모든 패널에 적용, Shift+Enter 이 폴더와 하위 폴더를 Windows 검색, Esc 지우기",
    }
}

// EN_SETFOCUS / EN_KILLFOCUS of a pane's address or filter edit (`e`, `id`): its hint comes or goes, at once and
// only when it changes. No pane lookup: EN_KILLFOCUS also comes while a closing pane's window goes.
pub(crate) unsafe fn show_field_help(e: HWND, id: i32, on: bool) {
    let changed = app(|a| {
        // leaving one edit takes off only its own hint
        let want = if on { Some((e, id)) } else { a.field_help.filter(|&(x, _)| x != e) };
        std::mem::replace(&mut a.field_help, want) != want
    });
    if changed {
        update_status();
    }
}

// Runs `track` (the menu's TrackPopupMenu, which returns when the menu closes) with that menu's WM_MENUSELECTs
// read; the help goes as soon as it returns, whatever closed the menu.
pub(crate) unsafe fn with_menu_help<R>(which: HelpMenu, track: impl FnOnce() -> R) -> R {
    let before = HELP_MENU.with(|c| c.replace(Some(which)));
    let r = track();
    HELP_MENU.with(|c| c.set(before));
    show_menu_help(None);
    r
}

unsafe fn show_menu_help(text: Option<&'static str>) {
    if app(|a| std::mem::replace(&mut a.menu_help, text) != text) {
        update_status(); // at once: the 0.3 s timer may wait while the menu loop runs
    }
}

// A submenu's first item with a command says what its heading is: for the status line's help and the ⇄ menu's icons.
pub(crate) unsafe fn first_cmd(sub: HMENU) -> Option<usize> {
    let n = GetMenuItemCount(Some(sub)).max(0);
    (0..n).map(|k| GetMenuItemID(sub, k)).find(|&id| id != 0 && id != u32::MAX).map(|id| id as usize)
}

// WM_MENUSELECT (main_proc's view menu, pane_proc's ⇄ menu): LOWORD(wParam) the item's command, or its place
// when it opens a submenu; HIWORD the flags; lParam the menu. Nothing while no menu of ours is up.
pub(crate) unsafe fn menu_select(wp: WPARAM, lp: LPARAM) {
    let Some(which) = HELP_MENU.with(|c| c.get()) else { return };
    let (item, flags) = ((wp.0 & 0xffff) as u32, ((wp.0 >> 16) & 0xffff) as u32);
    let menu = HMENU(lp.0 as _);
    let help = |id: usize, head: bool| {
        let ko = KO.load(Ordering::Relaxed);
        match which {
            HelpMenu::View => view_help(id, head, ko),
            HelpMenu::OpenIn(s) => {
                let why = if flags & MF_GRAYED.0 != 0 { grey_why(id, head, &s, ko) } else { None };
                why.or_else(|| open_in_help(id, head, ko))
            }
        }
    };
    let text = if menu.is_invalid() || flags == 0xffff || flags & MF_SEPARATOR.0 != 0 {
        None // closing, or a separator
    } else if flags & MF_POPUP.0 != 0 {
        // a submenu's heading (grey ones never open)
        first_cmd(GetSubMenu(menu, item as i32)).and_then(|id| help(id, true))
    } else {
        help(item as usize, false) // a title row (command 0) says nothing
    };
    show_menu_help(text);
}

// ---------- taskbar progress: Grids' own long jobs fill its taskbar button, as Explorer's copies and browser
// downloads do, so the wait can be watched from another app. Copies and moves: the shell's progress window has its own.

/// The button's value (out of 1000) from the jobs running, each (done, of): None, nothing runs; Some(None), only
/// jobs whose total isn't known yet (a busy bar); else the mean of the known jobs' shares (bytes and file counts
/// don't add up, so each job weighs the same).
pub(crate) fn combine(jobs: &[Option<(u64, u64)>]) -> Option<Option<u64>> {
    let running: Vec<(u64, u64)> = jobs.iter().flatten().copied().collect();
    if running.is_empty() {
        return None;
    }
    let shares: Vec<u64> = running.iter().filter(|j| j.1 > 0).map(|&(d, t)| (d.min(t) as u128 * 1000 / t as u128) as u64).collect();
    Some((!shares.is_empty()).then(|| shares.iter().sum::<u64>() / shares.len() as u64))
}

static TASKBAR_BUTTON: AtomicU32 = AtomicU32::new(0); // "TaskbarButtonCreated": Explorer restarted, or the button came back

thread_local! {
    // (the interface, it was tried, the value the button last took); main thread only
    static TASKBAR: RefCell<(Option<ITaskbarList3>, bool, Option<Option<u64>>)> = const { RefCell::new((None, false, None)) };
}

pub(crate) fn taskbar_button_msg() -> u32 {
    TASKBAR_BUTTON.load(Ordering::Relaxed)
}

/// Closing: let the interface go now, not in the thread-local destructor after COM's DLLs may be gone.
pub(crate) fn taskbar_release() {
    TASKBAR.with(|t| *t.borrow_mut() = (None, true, None));
}

/// The button was (re)made with no progress on it: draw it again, and try the interface again if it failed before.
pub(crate) unsafe fn taskbar_button_created() {
    TASKBAR.with(|t| {
        let mut t = t.borrow_mut();
        t.2 = None;
        t.1 = t.0.is_some();
    });
    taskbar_progress();
}

/// All of Grids' long jobs in one value (combine), for the taskbar button and the status line's bar. Outside app().
pub(crate) fn jobs_progress() -> Option<Option<u64>> {
    combine(&[hash_progress(), dupes_progress(), photos_progress(), rename_progress(), split_progress(), fastdel_progress(), fetch_progress(), thumbs_progress(), fastcopy_progress()])
}

/// The status line's updates and every TIMER_STATUS tick (minimized too): the jobs' progress onto the button.
pub(crate) unsafe fn taskbar_progress() {
    let now = jobs_progress();
    let main = app(|a| a.main);
    let (tb, try_it) = TASKBAR.with(|t| {
        let t = t.borrow();
        (t.0.clone(), t.2 != now && t.0.is_none() && !t.1)
    });
    let tb = if try_it {
        let m = RegisterWindowMessageW(w!("TaskbarButtonCreated"));
        TASKBAR_BUTTON.store(m, Ordering::Relaxed);
        if m != 0 {
            _ = ChangeWindowMessageFilterEx(main, m, MSGFLT_ALLOW, None); // also when Grids runs elevated
        }
        // no taskbar (another shell, Server Core): nothing is shown, and it isn't tried again until a button comes
        let made = CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok().filter(|t| t.HrInit().is_ok());
        TASKBAR.with(|t| *t.borrow_mut() = (made.clone(), true, None));
        made
    } else {
        tb
    };
    let Some(tb) = tb else { return };
    if TASKBAR.with(|t| t.borrow().2 == now) {
        return;
    }
    let ok = match now {
        None => tb.SetProgressState(main, TBPF_NOPROGRESS).is_ok(),
        Some(None) => tb.SetProgressState(main, TBPF_INDETERMINATE).is_ok(),
        Some(Some(v)) => tb.SetProgressValue(main, v, 1000).is_ok(), // also takes it off the busy bar
    };
    // failed (hidden to the tray, no button yet): not kept, so the next tick tries again
    if ok {
        TASKBAR.with(|t| t.borrow_mut().2 = now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A drive that dropped off: the listing gives the same error for ever.
    #[test]
    fn a_cut_listing_ends() {
        let gone = [1, 2].into_iter().map(Ok).chain(std::iter::repeat_with(|| Err(std::io::Error::from_raw_os_error(64))));
        let mut cut = false;
        assert_eq!(until_err(gone, &mut cut).collect::<Vec<i32>>(), [1, 2]);
        assert!(cut);
        let mut cut = false;
        assert_eq!(until_err([1, 2, 3].into_iter().map(Ok), &mut cut).collect::<Vec<i32>>(), [1, 2, 3]);
        assert!(!cut);
    }

    #[test]
    fn taskbar_combine() {
        assert_eq!(combine(&[None, None, None, None]), None);
        assert_eq!(combine(&[Some((0, 0)), None]), Some(None)); // sizes still being added up: busy bar
        assert_eq!(combine(&[Some((50, 100)), None]), Some(Some(500)));
        // bytes and photos weigh the same; an unknown job doesn't pull the bar down
        assert_eq!(combine(&[Some((1 << 30, 1 << 32)), Some((3, 4)), Some((0, 0))]), Some(Some(500)));
        assert_eq!(combine(&[Some((7, 5))]), Some(Some(1000)));
    }

    // Windows' notification time at its default (or shorter) leaves every note's own time; longer, it is a floor
    // counted once, from when the note was first seen (at 5 min even the 30 s notes stay longer). The mouse on
    // the status line holds a note past its end, which goes NOTE_LEAVE after the last look the mouse was there.
    // A new note takes nothing from the last one's hold. The tooltips' time: the default up to 5 s, cut at 32767 ms.
    #[test]
    fn note_time_follows_windows_and_the_mouse() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        for own in [3, 4, 8] {
            let until = t0 + s(own);
            assert_eq!(note_until(None, until, MSG_DEFAULT, false, t0), until);
            assert_eq!(note_until(None, until, s(3), false, t0), until);
            assert_eq!(note_until(None, until, s(15), false, t0), t0 + s(15));
            assert_eq!(note_until(None, until, s(300), false, t0), t0 + s(300));
        }
        assert_eq!(note_until(None, t0 + s(30), s(15), false, t0), t0 + s(30));
        assert_eq!(note_until(None, t0 + s(30), s(300), false, t0), t0 + s(300));
        // the floor is set at the first look, not pushed on by later ones
        let until = t0 + s(3);
        let first = note_until(None, until, s(15), false, t0);
        assert_eq!(note_until(Some((until, first)), until, s(15), false, t0 + s(10)), first);
        assert_eq!(note_end(until, Some((until, first))), first);
        // held while the mouse is there, long past its own end; let go NOTE_LEAVE after it leaves
        let mut hold = Some((until, note_until(None, until, MSG_DEFAULT, false, t0)));
        for k in [1, 3, 6, 20] {
            let now = t0 + s(k);
            let end = note_until(hold, until, MSG_DEFAULT, true, now);
            assert!(now < end && note_end(until, Some((until, end))) == end);
            hold = Some((until, end));
        }
        let gone = note_until(hold, until, MSG_DEFAULT, false, t0 + s(21));
        assert_eq!(gone, t0 + s(20) + NOTE_LEAVE);
        assert!(t0 + s(21) < gone && gone < t0 + s(23));
        // a new note (another end time) starts afresh: neither the mouse's hold nor a 5 min floor carries over
        let next = t0 + s(24);
        assert_eq!(note_until(hold, next, MSG_DEFAULT, false, t0 + s(21)), next);
        assert_eq!(note_until(Some((until, t0 + s(300))), next, MSG_DEFAULT, false, t0 + s(21)), next);
        assert_eq!(note_end(next, Some((until, t0 + s(300)))), next);
        // tooltips
        assert_eq!([1, 5, 6, 30, 32, 33, 300].map(tip_autopop), [-1, -1, 6000, 30000, 32000, 32767, 32767]);
    }

    // The status line's folder count walks in background mode once BgLater's wait has passed (here none), its
    // progress lock is taken at normal priority, and the thread is back to normal after. Before the wait is over
    // (here a long one) the walk stays at normal priority. Asking for the mode the thread is already in fails with
    // a code that tells.
    #[test]
    fn size_walk_in_background_mode() {
        use windows::Win32::Foundation::{ERROR_THREAD_MODE_ALREADY_BACKGROUND, ERROR_THREAD_MODE_NOT_BACKGROUND};
        let is = |r: windows::core::Result<()>, e: WIN32_ERROR| r.err().map(|x| x.code()) == Some(e.to_hresult());
        let dir = std::env::temp_dir().join(format!("grids-bgmode-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub").join("a.bin"), [0u8; 10]).unwrap();
        let target = [dir.to_string_lossy().into_owned()];

        let mut told = 0;
        {
            let bg = BgLater::new(Duration::ZERO);
            let stop = || {
                // only a look: already in the mode leaves it as it is
                assert!(is(bg_mode(true), ERROR_THREAD_MODE_ALREADY_BACKGROUND), "walk not in background mode");
                false
            };
            let mut progress = |_, _, _| {
                bg.normal(|| {
                    assert!(is(bg_mode(false), ERROR_THREAD_MODE_NOT_BACKGROUND), "progress not at normal priority");
                    told += 1;
                });
                bg.tick();
            };
            let sum = sel_bytes(&target, &stop, &|| false, &mut progress);
            assert_eq!(sum.map(|(b, ..)| b), Some(10));
        }
        assert!(told > 0);
        assert!(is(bg_mode(false), ERROR_THREAD_MODE_NOT_BACKGROUND), "still in background mode after");

        {
            let bg = BgLater::new(Duration::from_secs(3600));
            let stop = || {
                assert!(is(bg_mode(false), ERROR_THREAD_MODE_NOT_BACKGROUND), "background mode before the wait is over");
                false
            };
            let mut progress = |_, _, _| bg.tick();
            assert_eq!(sel_bytes(&target, &stop, &|| false, &mut progress).map(|(b, ..)| b), Some(10));
        }
        assert!(is(bg_mode(false), ERROR_THREAD_MODE_NOT_BACKGROUND), "background mode after a short count");
        _ = std::fs::remove_dir_all(&dir);
    }

    // Read-once jobs put their pages low in the memory cache.
    #[test]
    fn read_once_low_memory_priority() {
        use windows::Win32::System::Threading::{GetCurrentThread, GetThreadInformation, ThreadMemoryPriority, MEMORY_PRIORITY_INFORMATION, MEMORY_PRIORITY_LOW};
        std::thread::spawn(|| {
            low_mem_priority();
            let mut info = MEMORY_PRIORITY_INFORMATION::default();
            unsafe { GetThreadInformation(GetCurrentThread(), ThreadMemoryPriority, &mut info as *mut _ as _, size_of::<MEMORY_PRIORITY_INFORMATION>() as u32) }.unwrap();
            assert_eq!(info.MemoryPriority, MEMORY_PRIORITY_LOW);
        })
        .join()
        .unwrap();
    }

    // Auto-refresh goes by a folder's own time only: a file (a .zip on the share), a folder inside one, or a path
    // that isn't there gives nothing.
    #[test]
    fn dir_stamp_folders_only() {
        let dir = std::env::temp_dir().join(format!("grids-stamp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip = dir.join("a.zip");
        std::fs::write(&zip, b"PK").unwrap();
        let s = |p: &std::path::Path| p.to_string_lossy().into_owned();
        assert!(dir_stamp(&s(&dir)).is_some());
        assert_eq!(dir_stamp(&s(&zip)), None);
        assert_eq!(dir_stamp(&s(&zip.join("in"))), None);
        assert_eq!(dir_stamp(&s(&dir.join("gone"))), None);
        _ = std::fs::remove_dir_all(&dir);
    }

    // The status bar names the drive as the path writes it ("c:", not "C:"); vol_key lower-cases it only to compare.
    #[test]
    fn drive_keeps_its_case() {
        assert_eq!([drive(r"c:\x"), drive(r"D:\"), drive("e:"), drive("C:x")], [Some("c:"), Some("D:"), Some("e:"), Some("C:")]);
        for p in [r"\\srv\share", r"\\?\C:\x", THIS_PC, r"1:\", r"가:\", "", "C"] {
            assert_eq!(drive(p), None, "{p}");
        }
    }

    // What a screen reader hears on moving to a folder (on_nav → say_dir_tick)
    #[test]
    fn dir_speech_words() {
        let rows: [(bool, &str, Option<i32>, bool, &str); 16] = [
            (false, "Downloads", Some(23), false, "Downloads · 23 items"),
            (true, "다운로드", Some(23), false, "다운로드 · 항목 23개"),
            (false, "Downloads", Some(1), false, "Downloads · 1 item"),
            (true, "다운로드", Some(1), false, "다운로드 · 항목 1개"),
            (false, "New folder", Some(0), false, "New folder · empty folder"),
            (true, "새 폴더", Some(0), false, "새 폴더 · 빈 폴더"),
            (false, "Docs", Some(12), true, "Docs · 12 items shown · name filter on"),
            (true, "문서", Some(12), true, "문서 · 항목 12개 표시 · 이름 필터 켜짐"),
            (false, "Docs", Some(1), true, "Docs · 1 item shown · name filter on"),
            (true, "문서", Some(1), true, "문서 · 항목 1개 표시 · 이름 필터 켜짐"),
            (false, "Docs", Some(0), true, "Docs · nothing matches the name filter"),
            (true, "문서", Some(0), true, "문서 · 이름 필터에 맞는 항목 없음"),
            // still counting after DIR_GIVE_UP: the name alone
            (false, "Share", None, true, "Share"),
            (true, "공유", None, false, "공유"),
            // no name: the count alone
            (false, "", Some(5), false, "5 items"),
            (true, "", Some(0), false, "빈 폴더"),
        ];
        for (ko, name, n, filtered, want) in rows {
            assert_eq!(dir_speech(ko, name, n, filtered), want);
        }
        assert_eq!(dir_speech(false, "", None, false), "");
        // shell places by their names, not "::{GUID}"
        let bin = "::{645FF040-5081-101B-9F08-00AA002F954E}";
        assert_eq!(dir_speech(true, &shell_place(bin, true).unwrap(), Some(3), false), "휴지통 · 항목 3개");
        assert_eq!(dir_speech(false, &short_name("C:\\"), Some(7), false), "C: · 7 items");
    }

    #[test]
    fn dir_say_when_the_count_holds() {
        let ms = Duration::from_millis;
        let (now, late) = (ms(400), ms(3000));
        // the same count for DIR_STEADY, the move over: read out with it
        assert_eq!(dir_say_ready(Some(23), Some(23), false, ms(250), now), DirSay::Count);
        // a look a few ms short of the 300ms poll still counts
        assert_eq!(dir_say_ready(Some(23), Some(23), false, ms(296), now), DirSay::Count);
        // no items holds DIR_EMPTY_STEADY (a slow share shows 0 before its first items)
        assert_eq!(dir_say_ready(Some(0), Some(0), false, ms(1000), ms(1100)), DirSay::Count);
        assert_eq!(dir_say_ready(Some(0), Some(0), false, ms(999), ms(1100)), DirSay::Wait);
        assert_eq!(dir_say_ready(Some(0), Some(0), false, ms(300), now), DirSay::Wait);
        // held too briefly, still changing, no list yet, or still loading: wait
        assert_eq!(dir_say_ready(Some(23), Some(23), false, ms(249), now), DirSay::Wait);
        assert_eq!(dir_say_ready(Some(10), Some(23), false, ms(900), now), DirSay::Wait);
        assert_eq!(dir_say_ready(None, Some(23), false, ms(900), now), DirSay::Wait);
        assert_eq!(dir_say_ready(None, None, false, ms(900), now), DirSay::Wait);
        assert_eq!(dir_say_ready(Some(23), Some(23), true, ms(900), now), DirSay::Wait);
        // past DIR_GIVE_UP without a steady count: the name alone; a steady one still counts
        assert_eq!(dir_say_ready(Some(10), Some(23), false, ms(0), late), DirSay::NameOnly);
        assert_eq!(dir_say_ready(Some(23), Some(23), true, ms(2000), late), DirSay::NameOnly);
        assert_eq!(dir_say_ready(None, None, false, late, late), DirSay::NameOnly);
        assert_eq!(dir_say_ready(Some(23), Some(23), false, ms(2000), late), DirSay::Count);
    }

    // The name filter typed in (apply_filter → say_dir_tick)
    #[test]
    fn filter_count_read_out() {
        let ms = Duration::from_millis;
        let t = Instant::now();
        // a folder that took 4 s to open: the old list's count isn't taken while the re-read may run, and the
        // give-up clock starts only after it
        let mut d = say_filtered(None, 1, r"C:\A", None, reread_time(Some(4000)), t);
        assert!(!d.name);
        assert_eq!(dir_look(&mut d, Some(230), false, t + ms(3900)), DirSay::Wait);
        assert_eq!(d.n, None);
        assert_eq!(dir_look(&mut d, Some(12), false, t + ms(4100)), DirSay::Wait);
        assert_eq!(dir_look(&mut d, Some(12), false, t + ms(4400)), DirSay::Count);
        // no match holds a second; never still: no words
        let mut d = say_filtered(None, 1, r"C:\A", None, reread_time(None), t);
        assert_eq!(dir_look(&mut d, Some(0), false, t + ms(299)), DirSay::Wait);
        assert_eq!(dir_look(&mut d, Some(0), false, t + ms(300)), DirSay::Wait);
        assert_eq!(dir_look(&mut d, Some(0), false, t + ms(1200)), DirSay::Wait);
        assert_eq!(dir_look(&mut d, Some(0), false, t + ms(1300)), DirSay::Count);
        assert_eq!(dir_look(&mut d, Some(7), false, t + ms(3300)), DirSay::NameOnly);
        assert_eq!(dir_speech(true, "", None, true), "");
        // the count alone
        assert_eq!(dir_speech(true, "", Some(12), true), "항목 12개 표시 · 이름 필터 켜짐");
        assert_eq!(dir_speech(false, "", Some(0), true), "nothing matches the name filter");
        // a move's name not read yet stays; not another pane's or folder's, nor one a note was read out over
        let moved = SayDir { name: true, ..d };
        let keeps = |i, path, said| say_filtered(Some(&moved), i, path, said, ms(300), t).name;
        assert!(keeps(1, r"C:\A", None));
        assert!(!keeps(2, r"C:\A", None) && !keeps(1, r"C:\B", None) && !keeps(1, r"C:\A", Some(t)));
    }

    fn nop(_: usize) {}

    #[test]
    fn respawn_only_when_stuck_elsewhere() {
        let (z, c) = (Some(r"\\nas\share"), Some("c:"));
        assert!(!respawn(None, 9000, z, c, 0, 3)); // idle
        assert!(!respawn(Some(1000), 2500, z, c, 0, 3)); // under 2s
        assert!(!respawn(Some(1000), 3000, z, c, 0, 3)); // just 2s
        assert!(!respawn(Some(1000), 9000, z, z, 0, 3)); // same share: a fresh one would hang there too
        assert!(!respawn(Some(1000), 9000, z, c, 3, 3)); // cap reached
        assert!(respawn(Some(1000), 3001, z, c, 0, 3));
        assert!(respawn(Some(1000), 9000, None, c, 2, 3));
    }

    #[test]
    fn relay_hands_over_and_drops_the_late_worker() {
        let r = WorkerRelay::new();
        let (z, c) = (Some("z:".to_string()), Some("c:".to_string()));
        assert!(!r.ensure_at(0, None, nop)); // nothing asked: no thread
        assert!(r.ensure_at(0, Some(z.clone()), nop)); // the first worker (1)
        assert!(!r.ensure_at(0, Some(c.clone()), nop)); // idle: it takes the request itself
        r.busy_at(1, z.clone(), 1000);
        assert!(!r.ensure_at(2500, Some(c.clone()), nop)); // not stuck long enough
        assert!(!r.ensure_at(9000, Some(z.clone()), nop)); // same drive: waits
        assert!(r.ensure_at(3500, Some(c.clone()), nop)); // worker 2 takes over
        assert!(r.blocked(&z) && !r.blocked(&c));
        assert!(!r.ensure_at(9000, Some(z.clone()), nop)); // z: waits for the one hanging there
        r.busy_at(2, c.clone(), 3600);
        assert!(!r.alive(1) && r.alive(2));
        // worker 1 comes back: it posts nothing, z: is free again; worker 2's answer counts
        assert!(!r.done(1, &z));
        assert!(!r.blocked(&z));
        assert!(r.done(2, &c));
        assert!(!r.ensure_at(99_000, Some(z), nop)); // idle owner: no fresh thread
    }

    #[test]
    fn relay_leaves_at_most_cap_behind() {
        let r = WorkerRelay::new();
        let c =|| Some(Some("c:".to_string()));
        let share = |k: usize| Some(format!(r"\\s{k}\x"));
        assert!(r.ensure_at(0, c(), nop));
        for k in 1..=RELAY_CAP {
            r.busy_at(k, share(k), 0);
            assert!(r.ensure_at(5000, c(), nop), "{k}");
        }
        r.busy_at(RELAY_CAP + 1, Some("d:".into()), 0);
        assert!(!r.ensure_at(5000, c(), nop)); // the owner just waits now
        assert!(!r.done(1, &share(1)));
        assert!(r.ensure_at(5000, c(), nop)); // room again
    }
}
