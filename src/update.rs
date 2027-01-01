use crate::*;
use std::io::Cursor;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows::Win32::System::Threading::{OpenEventW, EVENT_MODIFY_STATE};

// ---------- updates: a blue "Update" button at the right of the toolbar when GitHub has a newer release ----------
// A background thread asks for the latest release 5 s after start and then every 6 hours, and again when Grids
// comes to the front an hour or more after the last look (only while "Check for updates" is on; off = no network at
// all). Failures stay silent and are retried after 5 minutes, then 10, 20 ... up to the 6 hours. Clicking the
// button asks once, then downloads the zip and SHA256SUMS.txt, checks the zip's SHA-256, takes grids.exe out of it,
// swaps it in beside the running exe (which becomes grids.old.exe, removed on the next start) and restarts.
// Anything going wrong changes nothing and offers the release page instead.
// The old process stays up to 30 s after starting the new exe: if that ends with an error before it has run 5 s
// (a function missing on an older Windows, a panic on this PC's grids.ini), grids.old.exe goes back to grids.exe,
// starts again and says so, and that release is not offered again (update_skip=, cleared by turning View > Check
// for updates off and on). Like Android's A/B updates: an update is kept once the new version has started.
//
// Testing: GRIDS_UPDATE_FEED=<url> points the check at another "latest release" JSON (e.g. a local
// `python -m http.server` serving a fake v9.9.9 release); the first check then comes after 3 s instead of 60, and
// plain http to 127.0.0.1 / localhost is allowed. Without it only https to GitHub's release hosts is ever used
// (url_ok): the SHA256SUMS come from the same release, so the transport and the host are what vouch for it.

const FEED: &str = "https://api.github.com/repos/efww/grids/releases/latest";
pub(crate) const WM_UPDATE: u32 = WM_APP + 3210; // wParam: 0 a release was found, 1 the new exe is ready, 2 that failed
pub(crate) const UPDATE_BLUE: u32 = 0x0A6CD6; // white text reads at 5:1 on it, on both themes' toolbars
const EXE_MAX: usize = 64 << 20;
const EXE: &str = "grids.exe";
pub(crate) const NEW_EXE: &str = "grids.new.exe";
// where the replaced exe goes; the next free one when an earlier one is still locked (a quick second update)
pub(crate) const OLD_EXES: [&str; 5] = ["grids.old.exe", "grids.old2.exe", "grids.old3.exe", "grids.old4.exe", "grids.old5.exe"];
const GITHUB_HOSTS: [&str; 3] = ["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UpRelease {
    pub(crate) ver: String, // "0.7.0"
    pub(crate) zip: String, // download URLs
    pub(crate) sums: String,
}

pub(crate) static UPDATES_ON: AtomicBool = AtomicBool::new(true); // the view menu item, for the thread
static FOUND: Mutex<Option<UpRelease>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false); // a download is running
static FAIL: Mutex<Option<UpFail>> = Mutex::new(None);
static WAKE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new()); // turned on: look now
static RESTART: OnceLock<UpRestart> = OnceLock::new(); // set once the new exe is in place: started when Grids exits
static SKIP: Mutex<String> = Mutex::new(String::new()); // s.update_skip, for the thread
static WATCH: Mutex<Option<(String, Instant)>> = Mutex::new(None); // just updated: the old one's event, and this start
pub(crate) static UPDATED: AtomicBool = AtomicBool::new(false); // an update's first start, not said yet (start_tip_tick)
static ROLLED: Mutex<Option<String>> = Mutex::new(None); // started again after this version failed to start
static LAST: Mutex<Option<Instant>> = Mutex::new(None); // when the thread last asked GitHub

const FIRST_S: u64 = 5; // first look after start
const EVERY_S: u64 = 6 * 3600; // then this often
const RETRY_S: u64 = 5 * 60; // after a failed look, doubled each time up to EVERY_S
const STALE_S: u64 = 3600; // coming to the front this long after the last look asks again
const WATCH_VAR: &str = "GRIDS_UPDATE_WATCH"; // the new exe: the event to set once it runs
const ROLLED_VAR: &str = "GRIDS_UPDATE_ROLLED_BACK"; // the old exe started again: the version that didn't start
const WATCH_EVENT: &str = r"Local\Grids-updated-";
const READY_AFTER: Duration = Duration::from_secs(5); // the new exe has started fine once it has run this long
const WATCH_FOR: Duration = Duration::from_secs(30); // the old one waits this long at most

/// What the updater put in place, for the restart and a roll-back.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UpRestart {
    pub(crate) exe: PathBuf,             // grids.exe, the new version now
    pub(crate) old: PathBuf,             // where the running exe went (grids.old.exe, or grids.oldN.exe)
    pub(crate) new_hash: Option<String>, // the new exe's SHA-256, as fetch recorded it
    pub(crate) ver: String,              // the new version
}

/// swap_exe's result: where the running exe went, and the SHA-256 recorded for the exe now in its place.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Swapped {
    pub(crate) old: PathBuf,
    pub(crate) new_hash: Option<String>,
}

/// The old process watching the new one start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum UpWatch {
    Wait,
    Fine,     // it said it runs, or it was closed normally
    Leave,    // nothing to tell: still running, ended from outside, or Windows is signing out
    RollBack, // it ended with an error before it got going
}

/// A roll-back's next step, from the files as they are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum UpBack {
    Go,    // grids.exe is the exe the update put there, or gone: the old one goes back over it / in its place
    Wait,  // grids.exe can't be read yet (the ended process still holds it)
    Never, // grids.exe is another file now, or the old exe isn't the updater's own: nothing is touched
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum UpFail {
    Download,
    Checksum,
    Damaged,
    NoWrite,
    Swap,
    Taken, // grids.new.exe, or every grids.old*.exe name, is someone else's file
}

impl UpFail {
    fn text(self) -> &'static str {
        match self {
            UpFail::Download => tr("the download failed", "내려받기 실패"),
            UpFail::Checksum => tr("the checksum did not match", "체크섬이 맞지 않음"),
            UpFail::Damaged => tr("the package has no usable grids.exe", "패키지에 쓸 수 있는 grids.exe가 없음"),
            UpFail::NoWrite => tr("Grids' folder can't be written to", "Grids 폴더에 쓸 수 없음"),
            UpFail::Taken => tr("Grids' folder has grids.new.exe / grids.old*.exe files that Grids didn't make, delete or move them and try again", "Grids 폴더에 Grids가 만들지 않은 grids.new.exe·grids.old*.exe 파일이 있음, 그 파일을 직접 지우거나 옮긴 뒤 다시 해 보세요"),
            UpFail::Swap => tr("the running grids.exe couldn't be replaced, try again after restarting Grids", "실행 중인 grids.exe를 바꿀 수 없음, Grids를 다시 시작한 뒤 해 보세요"),
        }
    }
}

// ---------- pure parts (tested) ----------

/// "v1.2.3" / "1.2" -> [1, 2, 3] / [1, 2, 0]. Anything else (a pre-release suffix too): None.
pub(crate) fn parse_ver(v: &str) -> Option<[u64; 3]> {
    let parts: Vec<&str> = v.trim().trim_start_matches(['v', 'V']).split('.').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let mut out = [0; 3];
    for (o, p) in out.iter_mut().zip(&parts) {
        *o = p.parse().ok().filter(|_| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))?;
    }
    Some(out)
}

/// Seconds to the next look: the usual 6 hours after an answer, a short retry after `fails` failures in a row.
pub(crate) fn next_look_s(fails: u32) -> u64 {
    match fails {
        0 => EVERY_S,
        n => RETRY_S.saturating_mul(1 << (n - 1).min(16)).min(EVERY_S),
    }
}

/// Coming to the front: look again when the last look is an hour old (none yet: the first one is on its way).
pub(crate) fn look_stale(since_last: Option<Duration>) -> bool {
    since_last.is_some_and(|d| d >= Duration::from_secs(STALE_S))
}

pub(crate) fn newer(tag: &str, cur: &str) -> bool {
    matches!((parse_ver(tag), parse_ver(cur)), (Some(a), Some(b)) if a > b)
}

// Where the value of "key" starts, past the colon.
fn json_at<'a>(json: &'a str, key: &str, from: usize) -> Option<(usize, &'a str)> {
    let k = format!("\"{key}\"");
    let at = from + json.get(from..)?.find(&k)? + k.len();
    let rest = json[at..].trim_start().strip_prefix(':')?.trim_start();
    Some((json.len() - rest.len(), rest))
}

// A string value; JSON escapes that matter in URLs and tags (\/ \" \\) are undone.
fn json_str(rest: &str) -> Option<String> {
    let mut out = String::new();
    let mut it = rest.strip_prefix('"')?.chars();
    loop {
        match it.next()? {
            '"' => return Some(out),
            '\\' => match it.next()? {
                'n' => out.push('\n'),
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
}

/// Every string value of `key`, in order.
pub(crate) fn json_strs(json: &str, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some((at, rest)) = json_at(json, key, from) {
        out.extend(json_str(rest));
        from = at;
    }
    out
}

/// A URL the updater may fetch: https to one of GitHub's release hosts (no port, no user part). With a test feed
/// (`test`) also http(s) to this machine.
pub(crate) fn url_ok(url: &str, test: bool) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
    let https = scheme.eq_ignore_ascii_case("https");
    let local = ["127.0.0.1", "localhost"].contains(&host.split(':').next().unwrap_or(""));
    !host.contains('@') && ((https && GITHUB_HOSTS.contains(&host.as_str())) || (test && local && (https || scheme.eq_ignore_ascii_case("http"))))
}

/// The release in GitHub's latest-release JSON, when it is newer than `cur`, final, and carries both
/// grids-v<ver>-x64.zip and SHA256SUMS.txt (asset names are the last part of their download URLs) at URLs url_ok
/// takes; anything else is no update.
/// `skip`: a version that failed to start on this PC (rolled back); it and anything older is no update ("" or
/// anything not a version: none).
pub(crate) fn pick_release(json: &str, cur: &str, skip: &str, test: bool) -> Option<UpRelease> {
    let flag = |k: &str| json_at(json, k, 0).is_some_and(|(_, r)| r.starts_with("true"));
    if flag("prerelease") || flag("draft") {
        return None;
    }
    let tag = json_strs(json, "tag_name").into_iter().next()?;
    if !newer(&tag, cur) || (parse_ver(skip).is_some() && !newer(&tag, skip)) {
        return None;
    }
    let ver = tag.trim_start_matches(['v', 'V']).to_string();
    let urls = json_strs(json, "browser_download_url");
    let find = |name: &str| urls.iter().find(|u| u.rsplit('/').next().is_some_and(|n| n.eq_ignore_ascii_case(name))).cloned();
    let r = UpRelease { zip: find(&zip_name(&ver))?, sums: find("SHA256SUMS.txt")?, ver };
    (url_ok(&r.zip, test) && url_ok(&r.sums, test)).then_some(r)
}

pub(crate) fn zip_name(ver: &str) -> String {
    format!("grids-v{ver}-x64.zip")
}

/// The SHA-256 (lowercase hex) SHA256SUMS.txt gives for `name` ("<hex>  name", or "<hex> *name" for binary mode).
pub(crate) fn sum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (hash, file) = l.trim().split_once(char::is_whitespace)?;
        let file = file.trim().trim_start_matches('*').trim_start_matches("./");
        let ok = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) && file.eq_ignore_ascii_case(name);
        ok.then(|| hash.to_ascii_lowercase())
    })
}

pub(crate) fn sha256_hex(data: &[u8]) -> Option<String> {
    let mut out = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) }.is_ok().then(|| out.iter().map(|b| format!("{b:02x}")).collect())
}

/// Checks the downloaded zip against SHA256SUMS.txt and takes grids.exe out of it (checked too, when listed).
pub(crate) fn unpack(zip: &[u8], sums: &str, ver: &str) -> std::result::Result<Vec<u8>, UpFail> {
    let want = sum_for(sums, &zip_name(ver)).ok_or(UpFail::Checksum)?;
    if sha256_hex(zip).as_deref() != Some(want.as_str()) {
        return Err(UpFail::Checksum);
    }
    let mut f = Cursor::new(zip);
    let es = zip_entries(&mut f).ok_or(UpFail::Damaged)?;
    let e = zip_find(&es, "grids.exe").ok_or(UpFail::Damaged)?;
    let exe = zip_read(&mut f, e, EXE_MAX).filter(|x| x.len() as u64 == e.size && x.starts_with(b"MZ")).ok_or(UpFail::Damaged)?;
    match sum_for(sums, "grids.exe") {
        Some(w) if sha256_hex(&exe).as_deref() != Some(w.as_str()) => Err(UpFail::Checksum),
        _ => Ok(exe),
    }
}

// The updater's own files are known by a record, not by their names: next to each grids.new.exe / grids.old*.exe it
// writes, a <name>.sha256 with the file's SHA-256. Repair, tidy, fetch and swap only ever move, delete or overwrite a
// file whose SHA-256 matches its record; a stray file that merely has one of these names is left alone, and new files
// are only ever written to free names (never over an existing file).

pub(crate) fn record_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".sha256");
    PathBuf::from(s)
}

// A new file at p, never over an existing one; one this made but couldn't fill goes again.
fn write_new(p: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(p)?;
    let r = std::io::Write::write_all(&mut f, data).and_then(|_| f.sync_all());
    drop(f);
    r.inspect_err(|_| _ = std::fs::remove_file(p))
}

pub(crate) fn record(p: &Path, hash: &str) -> std::io::Result<()> {
    write_new(&record_path(p), hash.as_bytes())
}

/// Exactly what record() writes: 64 lowercase hex digits (a single trailing newline tolerated), nothing else.
pub(crate) fn is_record(b: &[u8]) -> bool {
    let h = b.strip_suffix(b"\n").unwrap_or(b);
    h.len() == 64 && h.iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}

// p's record when the file named like it is one (None: there is none, or it is someone else's file).
fn read_record(p: &Path) -> Option<String> {
    let r = record_path(p);
    // Size first: a big file under this name is someone else's and never gets read whole.
    if !std::fs::metadata(&r).is_ok_and(|m| m.len() <= 65) {
        return None;
    }
    let b = std::fs::read(&r).ok().filter(|b| is_record(b))?;
    String::from_utf8(b).ok().map(|h| h.trim_end().to_string())
}

// Drops p's record, but only a file that is one: anything else with that name is someone else's and stays.
fn forget(p: &Path) {
    if read_record(p).is_some() {
        _ = std::fs::remove_file(record_path(p));
    }
}

// p is the updater's own file: its SHA-256 matches its record.
fn mine(p: &Path) -> bool {
    read_record(p).is_some_and(|r| std::fs::read(p).ok().and_then(|b| sha256_hex(&b)).is_some_and(|h| h == r))
}

/// Frees an updater name for a new file: an own file there goes, with its record (an orphan record too). False when
/// the name stays taken (someone else's file or record, or an own file still locked); someone else's is never touched.
pub(crate) fn clear(p: &Path) -> bool {
    if p.exists() && (!mine(p) || std::fs::remove_file(p).is_err()) {
        return false;
    }
    forget(p);
    !record_path(p).exists()
}

/// grids.new.exe (written and recorded by fetch) takes the running exe's place, which becomes grids.old.exe (or the
/// next free grids.oldN.exe while an earlier one is still locked), recorded first. If the second rename fails the
/// first is undone; on any failure the running exe is back where it was and the new one is gone.
/// A crash or power cut exactly between the two renames leaves grids.old.exe + grids.new.exe (both recorded) and no
/// grids.exe: no rename pair can close that window. The next start of either file puts grids.exe back (repair_exe);
/// until then there is no grids.exe to double-click, only those two.
pub(crate) fn swap_exe(exe: &Path) -> std::io::Result<Swapped> {
    let new = exe.with_file_name(NEW_EXE);
    let new_hash = read_record(&new);
    let drop_new = || _ = clear(&new); // only the one fetch wrote and recorded
    // the first name that is free or holds an own leftover; someone else's grids.oldN.exe is skipped, never deleted
    let Some(old) = OLD_EXES.iter().map(|n| exe.with_file_name(n)).find(|o| clear(o)) else {
        drop_new();
        return Err(std::io::ErrorKind::AlreadyExists.into());
    };
    let Some(hash) = std::fs::read(exe).ok().and_then(|b| sha256_hex(&b)) else {
        drop_new();
        return Err(std::io::ErrorKind::ResourceBusy.into());
    };
    let r = record(&old, &hash).and_then(|_| std::fs::rename(exe, &old)).and_then(|_| {
        std::fs::rename(&new, exe).inspect_err(|_| {
            _ = std::fs::rename(&old, exe);
        })
    });
    match &r {
        Ok(_) => forget(&new), // it is grids.exe now
        Err(_) => {
            forget(&old);
            drop_new();
        }
    }
    r.map(|_| Swapped { old, new_hash })
}

/// The old process, watching the new exe start. `ready`: it set the event (ran READY_AFTER); `exit`: its exit code
/// once ended. Only an error exit before it got going rolls back; 0 is a normal close (the user closed it right
/// away), 1 is how Task Manager or another Grids ending a hung window ends it, and while Windows signs out anything
/// can end oddly. Still running, not ready, after WATCH_FOR: left alone (a hang is not a failed start).
pub(crate) fn watch_verdict(ready: bool, exit: Option<i32>, elapsed: Duration, shutting_down: bool) -> UpWatch {
    match exit {
        _ if ready => UpWatch::Fine,
        Some(0) => UpWatch::Fine,
        Some(1) => UpWatch::Leave,
        Some(_) if shutting_down => UpWatch::Leave,
        Some(_) => UpWatch::RollBack,
        None if elapsed >= WATCH_FOR => UpWatch::Leave,
        None => UpWatch::Wait,
    }
}

/// `exe_hash`: grids.exe's SHA-256 now (None: unreadable); `exe_gone`: there is no grids.exe at all (an antivirus
/// took the new one away): the old one goes straight back, as repair_exe would; `new_hash`: what the update put
/// there; `old_mine`: the old exe still matches its record.
pub(crate) fn back_plan(exe_hash: Option<&str>, exe_gone: bool, new_hash: &str, old_mine: bool) -> UpBack {
    match exe_hash {
        _ if !old_mine => UpBack::Never,
        _ if exe_gone => UpBack::Go,
        None => UpBack::Wait,
        Some(h) if h == new_hash => UpBack::Go,
        Some(_) => UpBack::Never,
    }
}

/// The old exe goes back to grids.exe in one rename over the new one (no moment without a grids.exe), tried `tries`
/// times a quarter second apart while the ended process lets go of it. False: nothing was changed.
pub(crate) fn roll_back(exe: &Path, old: &Path, new_hash: &str, tries: u32) -> bool {
    let own = mine(old);
    for i in 0..tries {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(250));
        }
        let now = std::fs::read(exe);
        let gone = matches!(&now, Err(e) if e.kind() == std::io::ErrorKind::NotFound);
        let now = now.ok().and_then(|b| sha256_hex(&b));
        match back_plan(now.as_deref(), gone, new_hash, own) {
            UpBack::Never => return false,
            UpBack::Wait => {}
            UpBack::Go => {
                if std::fs::rename(old, exe).is_ok() {
                    forget(old);
                    return true;
                }
            }
        }
    }
    false
}

/// An updater-named file found on disk: its SHA-256 (only worked out when there is a record) and the record.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Leftover {
    pub(crate) name: &'static str,
    pub(crate) hash: Option<String>,
    pub(crate) record: Option<String>,
    pub(crate) age: u64, // modified, seconds since 1970
}

impl Leftover {
    fn own(&self) -> bool {
        self.hash.is_some() && self.hash == self.record
    }
}

/// grids.exe is missing: which file goes back in its place. The updater's checked new exe; else, only when this
/// process runs under one of the updater's names (`me`; a renamed copy is None and gets nothing made up), the newest
/// checked old exe, or this running exe itself.
pub(crate) fn repair_pick(found: &[Leftover], me: Option<&str>) -> Option<&'static str> {
    if let Some(f) = found.iter().find(|f| f.name == NEW_EXE && f.own()) {
        return Some(f.name);
    }
    let me = me?;
    let olds = found.iter().filter(|f| f.name != NEW_EXE && (f.own() || f.name.eq_ignore_ascii_case(me)));
    olds.max_by_key(|f| f.age).map(|f| f.name)
}

/// What can go once grids.exe is in place (or this is a renamed copy): the updater's own files, never the running
/// one. While this runs under an updater name with no grids.exe, everything stays (nothing else to start from).
pub(crate) fn tidy_pick(found: &[Leftover], me: Option<&str>, exe_there: bool) -> Vec<&'static str> {
    if me.is_some() && !exe_there {
        return Vec::new();
    }
    found.iter().filter(|f| f.own() && !me.is_some_and(|m| m.eq_ignore_ascii_case(f.name))).map(|f| f.name).collect()
}

fn survey(dir: &Path) -> Vec<Leftover> {
    let one = |name: &'static str| {
        let p = dir.join(name);
        let meta = std::fs::metadata(&p).ok()?;
        let record = std::fs::read_to_string(record_path(&p)).ok().map(|r| r.trim().to_ascii_lowercase());
        let hash = record.as_ref().and_then(|_| std::fs::read(&p).ok()).and_then(|b| sha256_hex(&b));
        let age = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        Some(Leftover { name, hash, record, age })
    };
    OLD_EXES.iter().chain(&[NEW_EXE]).filter_map(|n| one(n)).collect()
}

// This exe's name when it is one of the updater's.
fn my_name(me: &Path) -> Option<&'static str> {
    let n = me.file_name()?.to_str()?;
    OLD_EXES.iter().chain(&[NEW_EXE]).find(|m| m.eq_ignore_ascii_case(n)).copied()
}

/// At every start, whatever this exe (`me`) is called: an update cut off between its two renames left no grids.exe.
/// What was moved into its place, if anything (repair_pick decides).
pub(crate) fn repair_exe(dir: &Path, me: &Path) -> Option<PathBuf> {
    let exe = dir.join(EXE);
    if exe.exists() {
        return None;
    }
    let from = dir.join(repair_pick(&survey(dir), my_name(me))?);
    std::fs::rename(&from, &exe).ok()?;
    forget(&from);
    Some(from)
}

/// The updater's leftovers (tidy_pick decides), and records whose file is gone. True when none is left (one still
/// locked by a process on its way out: try again later).
pub(crate) fn tidy_exes(dir: &Path, me: &Path) -> bool {
    let found = survey(dir);
    // recorded but unreadable: still locked by a process on its way out, can't be checked yet
    let busy = found.iter().any(|f| f.record.is_some() && f.hash.is_none());
    let gone = tidy_pick(&found, my_name(me), dir.join(EXE).exists());
    let left = gone.into_iter().map(|n| dir.join(n)).filter(|p| std::fs::remove_file(p).is_err()).count();
    for n in OLD_EXES.iter().chain(&[NEW_EXE]) {
        let p = dir.join(n);
        if !p.exists() {
            forget(&p);
        }
    }
    left == 0 && !busy
}

// ---------- network (the thread's side) ----------

struct Net(*mut core::ffi::c_void);
impl Drop for Net {
    fn drop(&mut self) {
        unsafe { _ = WinHttpCloseHandle(self.0) };
    }
}
fn net(h: *mut core::ffi::c_void) -> Option<Net> {
    (!h.is_null()).then_some(Net(h))
}

/// GET over WinHTTP (system proxy; redirects followed, never from https down to http): the body of a 200 answer,
/// at most `max` bytes. Always TLS, except plain http to this machine with a test feed.
fn http_get(url: &str, max: usize, receive_s: i32) -> Option<Vec<u8>> {
    let https = url.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"));
    if !https && !url_ok(url, test_feed()) {
        return None;
    }
    unsafe {
        let agent = HSTRING::from(format!("Grids/{}", env!("CARGO_PKG_VERSION")));
        let s = net(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 15_000, receive_s * 1000).ok()?;
        let wide: Vec<u16> = url.encode_utf16().collect();
        let mut uc = URL_COMPONENTS {
            dwStructSize: size_of::<URL_COMPONENTS>() as u32,
            dwHostNameLength: u32::MAX,
            dwUrlPathLength: u32::MAX,
            dwExtraInfoLength: u32::MAX,
            ..Default::default()
        };
        WinHttpCrackUrl(&wide, 0, &mut uc).ok()?;
        let part = |p: PWSTR, n: u32| if p.is_null() || n == 0 { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(p.0, n as usize)) };
        let host = part(uc.lpszHostName, uc.dwHostNameLength);
        let path = part(uc.lpszUrlPath, uc.dwUrlPathLength) + &part(uc.lpszExtraInfo, uc.dwExtraInfoLength);
        let c = net(WinHttpConnect(s.0, &HSTRING::from(host), uc.nPort, 0))?;
        let secure = if https { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let r = net(WinHttpOpenRequest(c.0, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), secure))?;
        let accept: Vec<u16> = "Accept: application/vnd.github+json, */*".encode_utf16().collect();
        _ = WinHttpAddRequestHeaders(r.0, &accept, WINHTTP_ADDREQ_FLAG_ADD);
        WinHttpSendRequest(r.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).ok()?;
        let (mut code, mut len) = (0u32, 4u32);
        let flags = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(r.0, flags, PCWSTR::null(), Some(&mut code as *mut u32 as _), &mut len, std::ptr::null_mut()).ok()?;
        if code != 200 {
            return None;
        }
        let (mut out, mut buf) = (Vec::new(), vec![0u8; 64 << 10]);
        loop {
            let mut n = 0u32;
            WinHttpReadData(r.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n).ok()?;
            if n == 0 {
                return Some(out);
            }
            out.extend_from_slice(&buf[..n as usize]);
            if out.len() > max {
                return None;
            }
        }
    }
}

fn test_feed() -> bool {
    std::env::var_os("GRIDS_UPDATE_FEED").is_some()
}

// Err: GitHub didn't answer (offline, proxy, rate limit ...). Ok(None): it did, nothing newer.
fn check() -> std::result::Result<Option<UpRelease>, ()> {
    let feed = std::env::var("GRIDS_UPDATE_FEED").unwrap_or_else(|_| FEED.into());
    let json = http_get(&feed, 1 << 20, 15).ok_or(())?;
    let skip = SKIP.lock().map(|s| s.clone()).unwrap_or_default();
    Ok(pick_release(&String::from_utf8_lossy(&json), env!("CARGO_PKG_VERSION"), &skip, test_feed()))
}

fn wake() {
    if let Ok(mut w) = WAKE.0.lock() {
        *w = true;
        WAKE.1.notify_one();
    }
}

/// Grids came to the front: a look an hour or more ago is due again.
pub(crate) fn update_nudge() {
    let since = LAST.lock().ok().and_then(|l| l.map(|t| t.elapsed()));
    if UPDATES_ON.load(Ordering::Relaxed) && look_stale(since) {
        wake();
    }
}

fn fetch(r: &UpRelease, exe: &Path) -> std::result::Result<(), UpFail> {
    let zip = http_get(&r.zip, EXE_MAX, 60).ok_or(UpFail::Download)?;
    let sums = http_get(&r.sums, 64 << 10, 15).ok_or(UpFail::Download)?;
    let data = unpack(&zip, &String::from_utf8_lossy(&sums), &r.ver)?;
    put_new(exe, &data)
}

/// grids.new.exe beside exe, holding data, and its record. Only ever over an own leftover: someone else's
/// grids.new.exe (or a file named like its record) is left as it is and the update fails (Taken).
pub(crate) fn put_new(exe: &Path, data: &[u8]) -> std::result::Result<(), UpFail> {
    let new = exe.with_file_name(NEW_EXE);
    let hash = sha256_hex(data).ok_or(UpFail::Damaged)?;
    if !clear(&new) {
        let theirs = (new.exists() && !mine(&new)) || (read_record(&new).is_none() && record_path(&new).exists());
        return Err(if theirs { UpFail::Taken } else { UpFail::NoWrite });
    }
    // the record first: a write cut short then never matches it, so repair won't take a half exe
    record(&new, &hash).map_err(|_| UpFail::NoWrite)?;
    write_new(&new, data).map_err(|_| {
        forget(&new);
        UpFail::NoWrite
    })
}

// ---------- UI side ----------

/// A version's page on GitHub, with what changed in it.
pub(crate) fn release_url(ver: &str) -> String {
    format!("{HOME}/releases/tag/v{ver}")
}

/// The status line's note on an update's first start.
pub(crate) fn updated_text(ver: &str, ko: bool) -> String {
    match ko {
        true => format!("Grids v{ver} 버전으로 업데이트했습니다 · 보기 메뉴(Alt) > 이번 버전에서 달라진 점"),
        false => format!("Updated to Grids v{ver} · View menu (Alt) > What's new in this version"),
    }
}

/// Whether this is an update's first start: watched by the old exe, and not the old one put back (rolled).
fn just_updated(watched: bool, rolled: bool) -> bool {
    watched && !rolled
}

/// At startup: the (hidden) button, and the thread that looks for releases.
pub(crate) unsafe fn start_updates(main: HWND) {
    let b = child(main, w!("BUTTON"), PCWSTR(HSTRING::from(tr("Update", "업데이트")).as_ptr()), BS_OWNERDRAW as u32, WINDOW_EX_STYLE(0), ID_TB_UPDATE, HFONT::default());
    _ = ShowWindow(b, SW_HIDE);
    add_tip(b, "");
    UPDATES_ON.store(app(|a| a.s.updates), Ordering::Relaxed);
    let me = std::env::current_exe().unwrap_or_default();
    let dir = me.parent().map(Path::to_path_buf).unwrap_or_default();
    if let Some(from) = repair_exe(&dir, &me) {
        set_note(format!("{} ({})", tr("grids.exe was missing after an update: put back", "업데이트 뒤 없던 grids.exe를 되살림"), from.display()));
    }
    // started again after an update that didn't start: say so (longer than a plain note), and don't offer it again
    if let Some(v) = ROLLED.lock().ok().and_then(|mut r| r.take()) {
        let cur = env!("CARGO_PKG_VERSION");
        let note = match KO.load(Ordering::Relaxed) {
            true => format!("Grids v{v} 버전이 이 PC에서 켜지자마자 꺼져 이전 v{cur} 버전으로 되돌렸습니다. v{v} 버전은 다시 권하지 않습니다(보기 > 업데이트 확인을 껐다 켜면 다시 권함)"),
            false => format!("Grids v{v} closed right after starting on this PC, so Grids went back to v{cur}. v{v} won't be offered again (turn View > Check for updates off and on to undo)"),
        };
        app(|a| {
            a.s.update_skip = v;
            a.note = Some((note, Instant::now() + Duration::from_secs(30)));
        });
        update_status();
    }
    if let Ok(mut s) = SKIP.lock() {
        *s = app(|a| a.s.update_skip.clone());
    }
    let fast = test_feed();
    let main = main.0 as isize;
    std::thread::spawn(move || {
        // leftovers of the last update are tidied every half second between checks (the old process may still be
        // on its way out), up to 20 s; the first check doesn't wait for that
        let mut tidy = 40;
        let mut next = Instant::now() + Duration::from_secs(if fast { 3 } else { FIRST_S });
        let mut fails = 0u32;
        loop {
            if tidy > 0 {
                tidy = if tidy_exes(&dir, &me) { 0 } else { tidy - 1 };
            }
            let now = Instant::now();
            if now < next {
                let wait = if tidy > 0 { (next - now).min(Duration::from_millis(500)) } else { next - now };
                if let Ok(g) = WAKE.0.lock() {
                    if let Ok((mut g, _)) = WAKE.1.wait_timeout_while(g, wait, |woke| !*woke) {
                        if std::mem::take(&mut *g) {
                            next = Instant::now(); // just turned on: look now
                        }
                    }
                }
                if Instant::now() < next {
                    continue;
                }
            }
            next = Instant::now() + Duration::from_secs(EVERY_S);
            if !UPDATES_ON.load(Ordering::Relaxed) {
                continue;
            }
            if let Ok(mut l) = LAST.lock() {
                *l = Some(Instant::now());
            }
            let got = check();
            fails = if got.is_ok() { 0 } else { fails.saturating_add(1) };
            next = Instant::now() + Duration::from_secs(next_look_s(fails));
            if let Ok(Some(r)) = got {
                *FOUND.lock().unwrap() = Some(r);
                unsafe { _ = PostMessageW(Some(HWND(main as _)), WM_UPDATE, WPARAM(0), LPARAM(0)) };
            }
        }
    });
}

/// For relayout: the button shows while a newer release is known and checking is on.
pub(crate) fn update_shown() -> bool {
    UPDATES_ON.load(Ordering::Relaxed) && FOUND.lock().is_ok_and(|f| f.is_some())
}

pub(crate) unsafe fn update_tip() {
    let ver = FOUND.lock().ok().and_then(|f| f.as_ref().map(|r| r.ver.clone()));
    if let (Some(v), Ok(b)) = (ver, GetDlgItem(Some(app(|a| a.main)), ID_TB_UPDATE)) {
        let tip = match KO.load(Ordering::Relaxed) {
            true => format!("Grids v{v} 업데이트 (지금 v{})", env!("CARGO_PKG_VERSION")),
            false => format!("Update to Grids v{v} (now v{})", env!("CARGO_PKG_VERSION")),
        };
        tip_text(b, &tip, TTM_UPDATETIPTEXTW);
    }
}

/// View menu: checking on / off. On looks right away; off hides the button and stops all network use.
pub(crate) unsafe fn toggle_updates() {
    let on = app(|a| {
        a.s.updates ^= true;
        if a.s.updates {
            a.s.update_skip.clear(); // a release that once failed to start is offered again
        }
        a.s.updates
    });
    UPDATES_ON.store(on, Ordering::Relaxed);
    if on {
        if let Ok(mut s) = SKIP.lock() {
            s.clear();
        }
        wake();
    }
    relayout();
}

pub(crate) unsafe fn draw_update(dc: HDC, rc: RECT, hot: bool, pressed: bool, font: HFONT) {
    let bg = match (pressed, hot) {
        (true, _) => blend(UPDATE_BLUE, 0x000000, 0.2),
        (_, true) => blend(UPDATE_BLUE, 0x000000, 0.1),
        _ => UPDATE_BLUE,
    };
    fill(dc, rc, bg);
    text(dc, rc, tr("Update", "업데이트"), font, 0xFFFFFF, DT_CENTER);
}

// The button: ask once, then download on a worker; WM_UPDATE comes back with the result.
pub(crate) unsafe fn update_click() {
    let Some(r) = FOUND.lock().ok().and_then(|f| f.clone()) else { return };
    if BUSY.load(Ordering::Relaxed) {
        return;
    }
    let main = app(|a| a.main);
    let ko = KO.load(Ordering::Relaxed);
    let title = HSTRING::from(if ko { format!("Grids v{} 업데이트", r.ver) } else { format!("Grids v{} is available", r.ver) });
    let body = HSTRING::from(match ko {
        true => format!("Grids를 재시작해 v{}로 업데이트합니다. 설정, 열린 폴더, 세션은 그대로 유지됩니다. 달라진 점은 업데이트 뒤 보기 메뉴에서 볼 수 있습니다.", r.ver),
        false => format!("Grids will restart to update to v{}. Your settings, open folders and sessions are kept. After the update, see what's new from the View menu.", r.ver),
    });
    if !ask(main, &title, &body, tr("Restart", "재시작"), tr("Later", "나중에")) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return update_failed(UpFail::NoWrite) };
    BUSY.store(true, Ordering::Relaxed);
    set_note(format!("{} v{}…", tr("Downloading Grids", "Grids 내려받는 중"), r.ver));
    let main = main.0 as isize;
    std::thread::spawn(move || {
        let res = fetch(&r, &exe);
        if let Err(f) = res {
            *FAIL.lock().unwrap() = Some(f);
        }
        unsafe { _ = PostMessageW(Some(HWND(main as _)), WM_UPDATE, WPARAM(if res.is_ok() { 1 } else { 2 }), LPARAM(0)) };
    });
}

// ask_do with the big line and the text apart, over a window of Grids, the first button the default.
pub(crate) unsafe fn ask(owner: HWND, title: &HSTRING, body: &HSTRING, yes: &str, no: &str) -> bool {
    ask_do(Some(owner), "Grids", &format!("{title}\n\n{body}"), yes, no, false, true)
}

/// A new version is being downloaded or put in place.
pub(crate) fn updating() -> bool {
    BUSY.load(Ordering::Relaxed)
}

unsafe fn update_failed(f: UpFail) {
    BUSY.store(false, Ordering::Relaxed);
    app(|a| a.note = None);
    let ver = FOUND.lock().ok().and_then(|x| x.as_ref().map(|r| r.ver.clone())).unwrap_or_default();
    let title = HSTRING::from(tr("Grids could not update itself", "Grids를 업데이트하지 못했습니다"));
    let body = HSTRING::from(match KO.load(Ordering::Relaxed) {
        true => format!("{}. 바뀐 것은 없습니다.\n\n릴리스 페이지에서 직접 내려받을 수 있습니다.", f.text()),
        false => format!("Reason: {}. Nothing was changed.\n\nYou can download it yourself from the release page.", f.text()),
    });
    let (open, close) = (tr("Open release page", "릴리스 페이지 열기"), tr("Close", "닫기"));
    if ask(app(|a| a.main), &title, &body, open, close) {
        ShellExecuteW(None, w!("open"), &HSTRING::from(release_url(&ver)), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

/// WM_UPDATE on the main window.
pub(crate) unsafe fn update_msg(main: HWND, what: usize) {
    match what {
        0 => {
            update_tip();
            relayout();
        }
        1 => {
            let Ok(exe) = std::env::current_exe() else { return update_failed(UpFail::NoWrite) };
            let sw = match swap_exe(&exe) {
                Ok(sw) => sw,
                Err(e) => return update_failed(if e.kind() == std::io::ErrorKind::AlreadyExists { UpFail::Taken } else { UpFail::Swap }),
            };
            let ver = FOUND.lock().ok().and_then(|f| f.as_ref().map(|r| r.ver.clone())).unwrap_or_default();
            // closing saves grids.ini and the views as always; the new exe starts once this one is gone
            _ = RESTART.set(UpRestart { exe, old: sw.old, new_hash: sw.new_hash, ver });
            _ = PostMessageW(Some(main), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        _ => update_failed(FAIL.lock().ok().and_then(|f| *f).unwrap_or(UpFail::Download)),
    }
}

/// First thing in main(): the updater's variables are read and taken out of this process' environment, so a
/// terminal or program Grids starts doesn't pass them on to a grids.exe started from there.
pub(crate) fn take_update_env() {
    let take = |k: &str| {
        let v = std::env::var(k).ok();
        if v.is_some() {
            std::env::remove_var(k);
        }
        v
    };
    let watch = take(WATCH_VAR).filter(|n| n.starts_with(WATCH_EVENT));
    let rolled = take(ROLLED_VAR).filter(|v| parse_ver(v).is_some());
    UPDATED.store(just_updated(watch.is_some(), rolled.is_some()), Ordering::Relaxed);
    if let Some(name) = watch {
        if let Ok(mut w) = WATCH.lock() {
            *w = Some((name, Instant::now()));
        }
    }
    if let Some(v) = rolled {
        if let Ok(mut r) = ROLLED.lock() {
            *r = Some(v);
        }
    }
}

/// Every TIMER_STATUS tick (only the message loop gets there): once this start, just updated, has run READY_AFTER
/// (timed, not counted in ticks: they slow down while minimized), the old process is told it went fine.
pub(crate) fn update_ready_tick() {
    let Ok(mut w) = WATCH.lock() else { return };
    if w.as_ref().is_some_and(|(_, at)| at.elapsed() >= READY_AFTER) {
        if let Some((name, _)) = w.take() {
            unsafe {
                if let Ok(e) = OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(name.as_str())) {
                    _ = SetEvent(e);
                    _ = CloseHandle(e);
                }
            }
        }
    }
}

// The exe started as before, by the shell: no arguments, in its own folder; nothing watched.
pub(crate) fn shell_start(exe: &Path) {
    let dir = work_dir(exe).map(|d| HSTRING::from(d.as_os_str())).unwrap_or_default();
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(exe.as_os_str()), PCWSTR::null(), &dir, SW_SHOWNORMAL) };
}

pub(crate) fn command(exe: &Path) -> std::process::Command {
    let mut c = std::process::Command::new(exe);
    if let Some(d) = work_dir(exe) {
        c.current_dir(d);
    }
    c
}

/// End of main(): the window is gone (so the new Grids won't hand its start to this one); start it, no arguments,
/// started in its own folder (the one Grids works in anyway, see work_dir; not whatever folder this one was
/// started in, which may be a drive pulled out since): it opens the last state from grids.ini.
/// Then watch it start for up to WATCH_FOR, COM calls and messages kept moving for copies still running (as
/// CoWaitForMultipleHandles does for them below in main): an error exit before it has run READY_AFTER puts this exe
/// back and starts it again (watch_verdict, roll_back).
pub(crate) fn restart_updated() {
    use std::os::windows::io::AsRawHandle;
    let Some(r) = RESTART.get() else { return };
    let name = format!("{WATCH_EVENT}{}", std::process::id());
    let event = unsafe { CreateEventW(None, true, false, &HSTRING::from(name.as_str())) }.ok();
    let mut cmd = command(&r.exe);
    if event.is_some() {
        cmd.env(WATCH_VAR, &name);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => {
            // not a failed start: the shell's way, unwatched, as before
            if let Some(e) = event {
                unsafe { _ = CloseHandle(e) };
            }
            return shell_start(&r.exe);
        }
    };
    let Some(event) = event else { return };
    let since = Instant::now();
    let verdict = loop {
        // the exit first, the event after it: one set just before the end is then always seen
        let exit = match child.try_wait() {
            Ok(Some(st)) => Some(st.code().unwrap_or(1)),
            Ok(None) => None,
            Err(_) => break UpWatch::Leave,
        };
        let ready = unsafe { WaitForSingleObject(event, 0) } == WAIT_OBJECT_0;
        let shutting = unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) } != 0;
        match watch_verdict(ready, exit, since.elapsed(), shutting) {
            UpWatch::Wait => {
                let left = WATCH_FOR.saturating_sub(since.elapsed()).as_millis().max(1) as u32;
                let hs = [HANDLE(child.as_raw_handle()), event];
                let flags = (COWAIT_DISPATCH_CALLS | COWAIT_DISPATCH_WINDOW_MESSAGES).0 as u32;
                if unsafe { CoWaitForMultipleHandles(flags, left, &hs) }.is_err() && since.elapsed() < WATCH_FOR {
                    std::thread::sleep(Duration::from_millis(50)); // not a time-out: don't spin
                }
            }
            v => break v,
        }
    };
    unsafe { _ = CloseHandle(event) };
    let Some(hash) = r.new_hash.as_deref().filter(|_| verdict == UpWatch::RollBack) else { return };
    if roll_back(&r.exe, &r.old, hash, 20) {
        // started again, told which version didn't start; never watched (no roll-back of a roll-back)
        if command(&r.exe).env(ROLLED_VAR, &r.ver).env_remove(WATCH_VAR).spawn().is_err() {
            std::env::set_var(ROLLED_VAR, &r.ver);
            shell_start(&r.exe);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_versions_and_feed() {
        assert_eq!((parse_ver("v0.6.5"), parse_ver("1.2"), parse_ver("V10.0.1")), (Some([0, 6, 5]), Some([1, 2, 0]), Some([10, 0, 1])));
        for bad in ["", "v1", "1.2.3.4", "1.2.3-beta", "1.x.3", "1..3", "v 1.2"] {
            assert_eq!(parse_ver(bad), None, "{bad}");
        }
        // when to look: 6 h after an answer; after failures 5, 10, 20 min ... never past 6 h; again on coming to
        // the front once the last look is an hour old
        assert_eq!([0, 1, 2, 3, 7, 8, 99].map(next_look_s), [21600, 300, 600, 1200, 19200, 21600, 21600]);
        assert!(!look_stale(None) && !look_stale(Some(Duration::from_secs(3599))) && look_stale(Some(Duration::from_secs(3600))));
        assert!(newer("v0.6.10", "0.6.9") && newer("v0.7.0", "0.6.5") && newer("v1.0", "0.9.9"));
        assert!(!newer("v0.6.5", "0.6.5") && !newer("v0.6.4", "0.6.5") && !newer("v0.7.0-rc1", "0.6.5") && !newer("junk", "0.6.5"));

        // the shape of GitHub's answer, trimmed
        let json = |tag: &str, pre: &str, names: &[&str]| {
            let assets: Vec<String> = names
                .iter()
                .map(|n| format!(r#"{{"name": "{n}", "size": 1, "browser_download_url": "https:\/\/github.com\/efww\/grids\/releases\/download\/{tag}\/{n}"}}"#))
                .collect();
            format!(r#"{{"html_url": "x", "tag_name": "{tag}", "draft": false, "prerelease": {pre}, "assets": [{}]}}"#, assets.join(", "))
        };
        let ok = json("v0.7.0", "false", &["grids-v0.7.0-x64.zip", "SHA256SUMS.txt"]);
        let r = pick_release(&ok, "0.6.5", "", false).unwrap();
        assert_eq!(r.ver, "0.7.0");
        assert_eq!(r.zip, "https://github.com/efww/grids/releases/download/v0.7.0/grids-v0.7.0-x64.zip");
        assert_eq!(r.sums, "https://github.com/efww/grids/releases/download/v0.7.0/SHA256SUMS.txt");
        assert_eq!(pick_release(&ok, "0.7.0", "", false), None); // not newer
        // a version rolled back on this PC (update_skip): it and older are no update, a newer one is; junk skips nothing
        assert_eq!(pick_release(&ok, "0.6.5", "0.7.0", false), None);
        assert_eq!(pick_release(&ok, "0.6.5", "0.7.1", false), None);
        assert!(pick_release(&ok, "0.6.5", "0.6.9", false).is_some());
        assert!(pick_release(&ok, "0.6.5", "junk", false).is_some());
        assert_eq!(pick_release(&json("v0.7.0", "true", &["grids-v0.7.0-x64.zip", "SHA256SUMS.txt"]), "0.6.5", "", false), None);
        assert_eq!(pick_release(&json("v0.7.0", "false", &["grids-v0.7.0-x64.zip"]), "0.6.5", "", false), None); // no sums
        assert_eq!(pick_release(&json("v0.7.0", "false", &["grids-v0.6.9-x64.zip", "SHA256SUMS.txt"]), "0.6.5", "", false), None);
        assert_eq!(pick_release("{\"message\": \"API rate limit exceeded\"}", "0.6.5", "", false), None);
        assert_eq!(json_strs(r#"{"a": "x\"y\\z", "a" : "2"}"#, "a"), ["x\"y\\z", "2"]);
    }

    #[test]
    fn update_checksums() {
        let sums = "95FCE1B33E8E46C8CFBCEE540C42BDCDF671F6F7786B976D5CA39531B0F18B4C  grids-v0.6.5-x64.zip\n\
                    6979935f421be76172b5bc23339c07cc52912c03611c1c4e3dcdc797c57095e1 *grids.exe\n";
        assert_eq!(sum_for(sums, "grids-v0.6.5-x64.zip").as_deref(), Some("95fce1b33e8e46c8cfbcee540c42bdcdf671f6f7786b976d5ca39531b0f18b4c"));
        assert_eq!(sum_for(sums, "GRIDS.EXE").as_deref(), Some("6979935f421be76172b5bc23339c07cc52912c03611c1c4e3dcdc797c57095e1"));
        assert_eq!((sum_for(sums, "grids.ex"), sum_for("abc  grids.exe", "grids.exe")), (None, None));
        assert_eq!(sha256_hex(b"abc").as_deref(), Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));

        // a stored zip with one grids.exe: right sums unpack it, a wrong or missing line changes nothing
        let exe = b"MZ fake exe".to_vec();
        let mut z = Vec::new();
        let crc = 0u32; // zip_read doesn't look at it
        z.extend(0x0403_4b50u32.to_le_bytes());
        z.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend(crc.to_le_bytes());
        z.extend((exe.len() as u32).to_le_bytes());
        z.extend((exe.len() as u32).to_le_bytes());
        z.extend([9, 0, 0, 0]);
        z.extend(b"grids.exe");
        z.extend(&exe);
        let cd = z.len() as u32;
        z.extend(0x0201_4b50u32.to_le_bytes());
        z.extend([20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend(crc.to_le_bytes());
        z.extend((exe.len() as u32).to_le_bytes());
        z.extend((exe.len() as u32).to_le_bytes());
        z.extend([9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]); // name length, then extra, comment, disk, attributes
        z.extend(0u32.to_le_bytes());
        z.extend(b"grids.exe");
        let cd_len = z.len() as u32 - cd;
        z.extend(0x0605_4b50u32.to_le_bytes());
        z.extend([0, 0, 0, 0, 1, 0, 1, 0]);
        z.extend(cd_len.to_le_bytes());
        z.extend(cd.to_le_bytes());
        z.extend([0, 0]);
        let good = format!("{}  {}\n{} *grids.exe\n", sha256_hex(&z).unwrap(), zip_name("9.9.9"), sha256_hex(&exe).unwrap());
        assert_eq!(unpack(&z, &good, "9.9.9"), Ok(exe.clone()));
        assert_eq!(unpack(&z, &good.replace(&sha256_hex(&z).unwrap(), &"0".repeat(64)), "9.9.9"), Err(UpFail::Checksum));
        assert_eq!(unpack(&z, &good.replace(&sha256_hex(&exe).unwrap(), &"1".repeat(64)), "9.9.9"), Err(UpFail::Checksum));
        assert_eq!(unpack(&z, &good, "9.9.8"), Err(UpFail::Checksum)); // no line for that zip
        let junk = b"not a zip".to_vec();
        assert_eq!(unpack(&junk, &format!("{}  {}", sha256_hex(&junk).unwrap(), zip_name("1.0.0")), "1.0.0"), Err(UpFail::Damaged));
        // grids.exe packed with a method it can't unpack (Deflate64): the zip's sum is right, the exe still isn't taken
        let mut d64 = z.clone();
        d64[8] = 9; // local header
        d64[cd as usize + 10] = 9; // central header
        let sums = format!("{}  {}\n{} *grids.exe\n", sha256_hex(&d64).unwrap(), zip_name("9.9.9"), sha256_hex(&exe).unwrap());
        assert_eq!(unpack(&d64, &sums, "9.9.9"), Err(UpFail::Damaged));
    }

    #[test]
    fn update_own_files() {
        // records: only the updater's exact format
        let h = "e6880a7a58d5e73844e31fa8ca45f431ee5f464a649edc6966e19b639095ff30";
        assert!(is_record(h.as_bytes()) && is_record(format!("{h}\n").as_bytes()));
        for bad in [h.to_uppercase(), format!("{h}\r\n"), format!("{h}\n\n"), format!(" {h}"), h[..63].to_string(), format!("{h}0"), "my notes about grids".into(), String::new()] {
            assert!(!is_record(bad.as_bytes()), "{bad:?}");
        }
        let f = |name: &'static str, hash: Option<&str>, record: Option<&str>, age| Leftover { name, hash: hash.map(String::from), record: record.map(String::from), age };
        let (new, old, old2) = (f(NEW_EXE, Some("aa"), Some("aa"), 5), f("grids.old.exe", Some("bb"), Some("bb"), 4), f("grids.old2.exe", Some("cc"), Some("cc"), 9));
        // the checked new exe first, whoever starts
        assert_eq!(repair_pick(&[old.clone(), new.clone()], Some("grids.old.exe")), Some(NEW_EXE));
        assert_eq!(repair_pick(&[old.clone(), new.clone()], None), Some(NEW_EXE));
        // a stray grids.new.exe (no record, or not what was recorded) is never taken (verifier C4)
        let stray = f(NEW_EXE, None, None, 7);
        let cut = f(NEW_EXE, Some("ab"), Some("aa"), 7); // write cut short
        assert_eq!(repair_pick(&[stray.clone()], None), None);
        assert_eq!(repair_pick(&[cut.clone(), old.clone()], None), None);
        // old ones only when running under an updater name: the newest checked one, or the running exe itself
        assert_eq!(repair_pick(&[stray.clone(), old.clone(), old2.clone()], Some("grids.old.exe")), Some("grids.old2.exe"));
        assert_eq!(repair_pick(&[f("grids.old.exe", None, None, 1)], Some("grids.old.exe")), Some("grids.old.exe"));
        assert_eq!(repair_pick(&[f("grids.old.exe", None, None, 1), f("grids.old3.exe", None, None, 9)], Some("grids.old.exe")), Some("grids.old.exe"));
        assert_eq!(repair_pick(&[old.clone()], None), None); // a renamed copy gets no grids.exe made up

        // tidy: own files only, never the running one, nothing while it is the only way back
        let all = [new.clone(), old.clone(), old2.clone(), stray.clone(), f("grids.old4.exe", Some("dd"), Some("ee"), 1)];
        assert_eq!(tidy_pick(&all[1..], None, false), ["grids.old.exe", "grids.old2.exe"]);
        assert_eq!(tidy_pick(&all, None, true), [NEW_EXE, "grids.old.exe", "grids.old2.exe"]);
        assert_eq!(tidy_pick(&all, Some("grids.old.exe"), true), [NEW_EXE, "grids.old2.exe"]);
        assert!(tidy_pick(&all, Some("grids.old.exe"), false).is_empty());
    }

    #[test]
    fn update_swap() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("grids-update-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (exe, me) = (dir.join(EXE), dir.join("grids.exe"));
        let read = |n: &str| std::fs::read_to_string(dir.join(n)).ok();
        let put = |n: &str, t: &str| std::fs::write(dir.join(n), t).unwrap();
        // as fetch leaves it: the exe and its record
        let fetched = |t: &str| {
            put(NEW_EXE, t);
            record(&dir.join(NEW_EXE), &sha256_hex(t.as_bytes()).unwrap()).unwrap();
        };
        put(EXE, "old");
        fetched("new");
        put("grids.old.exe", "older");
        record(&dir.join("grids.old.exe"), &sha256_hex(b"older").unwrap()).unwrap(); // an own leftover: makes way
        swap_exe(&exe).unwrap();
        assert_eq!((read(EXE), read("grids.old.exe"), read(NEW_EXE)), (Some("new".into()), Some("old".into()), None));
        assert_eq!(read("grids.old.exe.sha256"), sha256_hex(b"old"));
        // a second update while the first replaced exe is still locked: the next free name
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join("grids.old.exe")).unwrap();
        fetched("newer");
        swap_exe(&exe).unwrap();
        assert_eq!((read(EXE), read("grids.old2.exe")), (Some("newer".into()), Some("new".into())));
        assert!(!tidy_exes(&dir, &me)); // the locked one waits
        drop(lock);
        put("grids.old5.exe", "someone else's"); // no record: stays
        assert!(tidy_exes(&dir, &me));
        assert_eq!((read("grids.old.exe"), read("grids.old2.exe"), read("grids.old5.exe")), (None, None, Some("someone else's".into())));
        assert!(read("grids.old.exe.sha256").is_none() && read("grids.old2.exe.sha256").is_none());
        // nothing downloaded: the running exe stays where it is
        assert!(swap_exe(&exe).is_err());
        assert_eq!((read(EXE), read("grids.old.exe")), (Some("newer".into()), None));

        // cut off between the two renames: any start puts the recorded new one back
        record(&dir.join("grids.old.exe"), &sha256_hex(b"newer").unwrap()).unwrap();
        std::fs::rename(&exe, dir.join("grids.old.exe")).unwrap();
        fetched("next");
        assert_eq!(repair_exe(&dir, &dir.join("grids.old.exe")), Some(dir.join(NEW_EXE)));
        assert_eq!((read(EXE), read(NEW_EXE), read("grids.old.exe")), (Some("next".into()), None, Some("newer".into())));
        assert_eq!(repair_exe(&dir, &me), None); // grids.exe is there
        // verifier C4: a renamed copy beside a stray grids.new.exe, no grids.exe: nothing moves, nothing goes
        std::fs::remove_file(&exe).unwrap();
        put("mygrids.exe", "mine");
        put(NEW_EXE, "a text file");
        let mine = dir.join("mygrids.exe");
        assert_eq!(repair_exe(&dir, &mine), None);
        tidy_exes(&dir, &mine);
        assert_eq!((read(EXE), read(NEW_EXE)), (None, Some("a text file".into())));
        assert_eq!(read("grids.old.exe"), None); // the recorded old one was the updater's: tidied
        // verifier B-X8: a user's text file named like a record, its exe absent: stays; a real orphan record goes
        put("grids.old.exe.sha256", "my notes about grids");
        put("grids.old2.exe.sha256", &sha256_hex(b"x").unwrap());
        tidy_exes(&dir, &mine);
        assert_eq!((read("grids.old.exe.sha256"), read("grids.old2.exe.sha256")), (Some("my notes about grids".into()), None));
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_leaves_others_files() {
        let dir = std::env::temp_dir().join(format!("grids-update-others-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(EXE);
        let read = |n: &str| std::fs::read_to_string(dir.join(n)).ok();
        let put = |n: &str, t: &str| std::fs::write(dir.join(n), t).unwrap();
        let rec = |n: &str, t: &str| record(&dir.join(n), &sha256_hex(t.as_bytes()).unwrap()).unwrap();
        put(EXE, "old");

        // fetch: someone else's grids.new.exe (no record, or a record that doesn't match it) is not overwritten
        put(NEW_EXE, "theirs");
        assert_eq!(put_new(&exe, b"new"), Err(UpFail::Taken));
        assert_eq!((read(NEW_EXE), read("grids.new.exe.sha256")), (Some("theirs".into()), None));
        rec(NEW_EXE, "something else");
        assert_eq!(put_new(&exe, b"new"), Err(UpFail::Taken));
        assert_eq!((read(NEW_EXE), read("grids.new.exe.sha256")), (Some("theirs".into()), sha256_hex(b"something else")));
        // a user's file named like the record, no exe: stays too
        std::fs::remove_file(dir.join(NEW_EXE)).unwrap();
        put("grids.new.exe.sha256", "my notes");
        assert_eq!(put_new(&exe, b"new"), Err(UpFail::Taken));
        assert_eq!((read(NEW_EXE), read("grids.new.exe.sha256")), (None, Some("my notes".into())));
        // an own leftover (recorded, matching) or an orphan record makes way
        std::fs::remove_file(dir.join("grids.new.exe.sha256")).unwrap();
        put(NEW_EXE, "stale");
        rec(NEW_EXE, "stale");
        assert_eq!(put_new(&exe, b"new"), Ok(()));
        assert_eq!((read(NEW_EXE), read("grids.new.exe.sha256")), (Some("new".into()), sha256_hex(b"new")));

        // swap: someone else's grids.old*.exe (no record, a record that doesn't match, or a user's file named like
        // the record) are skipped, not deleted: the replaced exe takes the next free name
        put("grids.old.exe", "theirs 1");
        put("grids.old2.exe", "theirs 2");
        rec("grids.old2.exe", "not this");
        put("grids.old3.exe.sha256", "my notes");
        swap_exe(&exe).unwrap();
        assert_eq!((read(EXE), read(NEW_EXE), read("grids.old4.exe")), (Some("new".into()), None, Some("old".into())));
        assert_eq!((read("grids.old.exe"), read("grids.old2.exe"), read("grids.old3.exe")), (Some("theirs 1".into()), Some("theirs 2".into()), None));
        assert_eq!((read("grids.old2.exe.sha256"), read("grids.old3.exe.sha256")), (sha256_hex(b"not this"), Some("my notes".into())));
        assert_eq!(read("grids.old4.exe.sha256"), sha256_hex(b"old"));

        // every name taken by someone else: the update fails and only its own download goes
        put("grids.old4.exe", "theirs 4"); // no longer what its record says
        put("grids.old5.exe", "theirs 5");
        put_new(&exe, b"newer").unwrap();
        assert_eq!(swap_exe(&exe).map_err(|e| e.kind()), Err(std::io::ErrorKind::AlreadyExists));
        assert_eq!((read(EXE), read(NEW_EXE), read("grids.new.exe.sha256")), (Some("new".into()), None, None));
        assert_eq!((read("grids.old4.exe"), read("grids.old5.exe")), (Some("theirs 4".into()), Some("theirs 5".into())));
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_roll_back() {
        let s = Duration::from_secs;
        // the old process's verdict: (ready, exit code, waited, Windows signing out)
        for (ready, exit, waited, out, want) in [
            (true, None, 5, false, UpWatch::Fine),                       // it said it runs
            (true, Some(-1073741819), 7, false, UpWatch::Fine),         // ... and crashed only later: not a failed start
            (false, Some(0), 2, false, UpWatch::Fine),                  // closed right away by the user
            (false, Some(101), 1, false, UpWatch::RollBack),            // a panic
            (false, Some(0xC000_0139_u32 as i32), 0, false, UpWatch::RollBack), // a function missing on this Windows
            (false, Some(0xC000_0135_u32 as i32), 0, false, UpWatch::RollBack), // a DLL missing
            (false, Some(0xC000_0005_u32 as i32), 3, false, UpWatch::RollBack), // access violation
            (false, Some(1), 2, false, UpWatch::Leave),                 // Task Manager / another Grids ended it
            (false, Some(101), 2, true, UpWatch::Leave),                // signing out
            (false, None, 29, false, UpWatch::Wait),
            (false, None, 30, false, UpWatch::Leave), // still running, never ready: a hang, not this
        ] {
            assert_eq!(watch_verdict(ready, exit, s(waited), out), want, "{ready} {exit:?} {waited} {out}");
        }
        // the files: (grids.exe's hash now, no grids.exe at all, old exe still the updater's own) -> what to do
        for (now, gone, own, want) in [
            (Some("aa"), false, true, UpBack::Go),
            (None, false, true, UpBack::Wait),
            (None, true, true, UpBack::Go), // taken away (antivirus): the old one goes back at once
            (Some("bb"), false, true, UpBack::Never), // someone put another grids.exe there since
            (Some("aa"), false, false, UpBack::Never),
            (None, false, false, UpBack::Never),
            (None, true, false, UpBack::Never),
        ] {
            assert_eq!(back_plan(now, gone, "aa", own), want, "{now:?} {gone} {own}");
        }

        let dir = std::env::temp_dir().join(format!("grids-rollback-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(EXE);
        let read = |n: &str| std::fs::read_to_string(dir.join(n)).ok();
        let put = |n: &str, t: &str| std::fs::write(dir.join(n), t).unwrap();
        put(EXE, "old");
        put(NEW_EXE, "new");
        record(&dir.join(NEW_EXE), &sha256_hex(b"new").unwrap()).unwrap();
        let sw = swap_exe(&exe).unwrap();
        assert_eq!(sw, Swapped { old: dir.join("grids.old.exe"), new_hash: sha256_hex(b"new") });
        let hash = sw.new_hash.unwrap();
        // grids.exe replaced by something else since: nothing moves
        put(EXE, "theirs");
        assert!(!roll_back(&exe, &sw.old, &hash, 1));
        assert_eq!((read(EXE), read("grids.old.exe")), (Some("theirs".into()), Some("old".into())));
        // the exe the update put there: the old one goes back over it in one rename, its record goes
        put(EXE, "new");
        assert!(roll_back(&exe, &sw.old, &hash, 1));
        assert_eq!((read(EXE), read("grids.old.exe"), read("grids.old.exe.sha256")), (Some("old".into()), None, None));
        // no grids.exe at all (taken away): the old one goes back in its place, without waiting
        std::fs::rename(&exe, &sw.old).unwrap();
        record(&sw.old, &sha256_hex(b"old").unwrap()).unwrap();
        assert!(roll_back(&exe, &sw.old, &hash, 1));
        assert_eq!((read(EXE), read("grids.old.exe"), read("grids.old.exe.sha256")), (Some("old".into()), None, None));
        // the old exe no longer what its record says: never put back
        put("grids.old.exe", "edited");
        record(&dir.join("grids.old.exe"), &sha256_hex(b"old").unwrap()).unwrap();
        put(EXE, "new");
        assert!(!roll_back(&exe, &sw.old, &hash, 1));
        assert_eq!((read(EXE), read("grids.old.exe")), (Some("new".into()), Some("edited".into())));
        _ = std::fs::remove_dir_all(&dir);
    }

    // After an update: the note names the version and the menu item as the menu shows it, on that first start only.
    #[test]
    fn updated_note() {
        let &(_, en, ko) = VIEW_END.iter().find(|v| v.0 == ID_NEWS).unwrap();
        let (en, ko) = (en.replace('&', ""), ko.split("(&").next().unwrap());
        assert_eq!(updated_text("0.7.11", false), format!("Updated to Grids v0.7.11 · View menu (Alt) > {en}"));
        assert_eq!(updated_text("0.7.11", true), format!("Grids v0.7.11 버전으로 업데이트했습니다 · 보기 메뉴(Alt) > {ko}"));
        assert_eq!(release_url("0.7.11"), "https://github.com/efww/grids/releases/tag/v0.7.11");
        assert!(just_updated(true, false));
        assert!(!just_updated(false, false) && !just_updated(false, true) && !just_updated(true, true));
    }

    #[test]
    fn update_urls() {
        for u in [
            "https://github.com/efww/grids/releases/download/v1.0.0/SHA256SUMS.txt",
            "https://objects.githubusercontent.com/x/y",
            "HTTPS://release-assets.githubusercontent.com/z",
        ] {
            assert!(url_ok(u, false) && url_ok(u, true), "{u}");
        }
        for u in [
            "http://github.com/efww/grids/releases/download/v1.0.0/x.zip", // no TLS
            "https://evil.example/grids-v9.9.9-x64.zip",
            "https://github.com.evil.example/x",
            "https://github.com@evil.example/x",
            "https://github.com:8443/x",
            "http://127.0.0.1:8765/good/x.zip", // local only with a test feed
            "ftp://github.com/x",
            "github.com/x",
        ] {
            assert!(!url_ok(u, false), "{u}");
        }
        assert!(url_ok("http://127.0.0.1:8765/good/x.zip", true) && url_ok("http://localhost/x", true));
        assert!(!url_ok("http://example.com/x", true) && !url_ok("http://127.0.0.1@evil.example/x", true));
        // a release whose assets live elsewhere is no update at all
        let rel = |zip: &str, sums: &str| format!(r#"{{"tag_name": "v9.9.9", "prerelease": false, "assets": [{{"browser_download_url": "{zip}/grids-v9.9.9-x64.zip"}}, {{"browser_download_url": "{sums}/SHA256SUMS.txt"}}]}}"#);
        let gh = "https://github.com/efww/grids/releases/download/v9.9.9";
        assert!(pick_release(&rel(gh, gh), "0.6.5", "", false).is_some());
        assert_eq!(pick_release(&rel("http://github.com/efww", gh), "0.6.5", "", false), None);
        assert_eq!(pick_release(&rel(gh, "https://evil.example"), "0.6.5", "", false), None);
        assert_eq!(pick_release(&rel("http://127.0.0.1:8765/good", "http://127.0.0.1:8765/good"), "0.6.5", "", false), None);
        assert!(pick_release(&rel("http://127.0.0.1:8765/good", "http://127.0.0.1:8765/good"), "0.6.5", "", true).is_some());
    }
}
