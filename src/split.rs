use crate::*;
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::os::windows::fs::MetadataExt;
use std::sync::atomic::AtomicU64;

// ---------- ⇄ menu: a file into pieces of a set size (name.001, .002 …), and the pieces joined back ----------
// Like Total Commander's File > Split / Combine and 7-Zip's Split file / Combine files. The pieces are the file's
// bytes in order with nothing added, so 7-Zip or `copy /b a.001 + a.002 a` joins them too, on a PC without Grids.
// Every file made is opened create_new (never over one that is there); a run that fails or is stopped removes only
// what it made itself. The original and the pieces joined are never changed. One run at a time, on a worker.

pub(crate) const ID_SPLIT: usize = 1180; // ⇄ menu: + size index, then ID_JOIN and ID_SPLIT_STOP
pub(crate) const SPLIT_SIZES: [u64; 5] = [FAT32_MAX, 2 << 30, 1 << 30, 100 << 20, 25 << 20];
pub(crate) const ID_JOIN: usize = ID_SPLIT + SPLIT_SIZES.len();
pub(crate) const ID_SPLIT_STOP: usize = ID_JOIN + 1;
// more would need a fourth digit, which 7-Zip and `copy /b` users don't expect: a bigger size is asked for instead
const PARTS_MAX: u64 = 999;
const CHUNK: usize = 1 << 20;
// (menu row, "each …" in the result)
const SIZE_WORDS: [((&str, &str), (&str, &str)); 5] = [
    (("For a FAT32 &USB stick — under 4 GB", "FAT32 USB용 — 4GB 미만(&U)"), ("under 4 GB", "4GB 미만")),
    (("&2 GB", "2GB(&2)"), ("up to 2 GB", "2GB 이하")),
    (("&1 GB", "1GB(&1)"), ("up to 1 GB", "1GB 이하")),
    (("100 &MB", "100MB(&M)"), ("up to 100 MB", "100MB 이하")),
    (("25 MB — for &mail attachments", "25MB — 메일 첨부용(&E)"), ("up to 25 MB", "25MB 이하")),
];

pub(crate) fn is_split_pick(p: usize) -> bool {
    (ID_SPLIT..=ID_SPLIT_STOP).contains(&p)
}

static SPLITTING: AtomicBool = AtomicBool::new(false);
// stops the run: its Stop row, or Grids closing (the window waits for JOBS). Cleared by the next run.
pub(crate) static SPLIT_STOP: AtomicBool = AtomicBool::new(false);
static DONE: AtomicU64 = AtomicU64::new(0);
static TOTAL: AtomicU64 = AtomicU64::new(0);

struct SplittingDone;
impl Drop for SplittingDone {
    fn drop(&mut self) {
        SPLITTING.store(false, Ordering::SeqCst);
    }
}

/// (bytes written, of) while a file is split or joined, for the taskbar button.
pub(crate) fn split_progress() -> Option<(u64, u64)> {
    SPLITTING.load(Ordering::SeqCst).then(|| (DONE.load(Ordering::Relaxed), TOTAL.load(Ordering::Relaxed)))
}

// "movie.mkv.001"
pub(crate) fn part_name(name: &str, k: u64) -> String {
    format!("{name}.{k:03}")
}

// an empty file still makes one (empty) piece, so it joins back
pub(crate) fn part_count(size: u64, piece: u64) -> u64 {
    size.div_ceil(piece.max(1)).max(1)
}

// "movie.mkv.001" → "movie.mkv"; None for anything not a first piece.
pub(crate) fn joined_name(first: &str) -> Option<&str> {
    first.strip_suffix(".001").filter(|s| !s.is_empty() && !s.ends_with(['.', ' ']))
}

// "movie.mkv.010" → 10 for "movie.mkv"; only as part_name writes it (".0002" is no piece).
fn piece_no(stem: &str, name: &str) -> Option<u64> {
    let (s, e) = name.rsplit_once('.')?;
    let k = e.parse().ok().filter(|&k: &u64| k > 0 && format!("{k:03}") == e)?;
    s.eq_ignore_ascii_case(stem).then_some(k)
}

// The numbers of the pieces of `stem` among `names`. From .1000 on only where the three-digit ones run to their end
// (.998: a missing .999 is still a gap): beside "data.001" … "data.005", "data.2024" is a year.
fn piece_nums(stem: &str, names: &[String]) -> BTreeSet<u64> {
    let mut nums: BTreeSet<u64> = names.iter().filter_map(|n| piece_no(stem, n)).collect();
    if nums.range(998..=999).next().is_none() {
        nums.retain(|&k| k <= 999);
    }
    nums
}

// The pieces from .001 on, in order, among the folder's `names`; Err(k): piece k is missing while a later one is there,
// or a browser is still downloading it ("….010.crdownload"; Firefox keeps an empty "….010" beside its "….010.part").
pub(crate) fn combine_set(first: &str, names: &[String]) -> std::result::Result<Vec<String>, u64> {
    const COMING: [&str; 6] = ["crdownload", "part", "partial", "download", "opdownload", "!ut"];
    let Some(stem) = joined_name(first) else { return Ok(Vec::new()) };
    let nums = piece_nums(stem, names);
    let run = (1..).take_while(|k| nums.contains(k)).count() as u64;
    let gap = nums.last().filter(|&&k| k > run).map(|_| run + 1);
    let top = if nums.range(998..).next().is_some() { u64::MAX } else { 999 }; // as in piece_nums
    let coming = names
        .iter()
        .filter_map(|n| n.rsplit_once('.').filter(|(_, x)| COMING.iter().any(|c| x.eq_ignore_ascii_case(c))))
        .filter_map(|(n, _)| piece_no(stem, n).filter(|&k| k <= top));
    match coming.chain(gap).min() {
        Some(k) => Err(k),
        None => Ok((1..=run).map(|k| part_name(stem, k)).collect()),
    }
}

// The first piece whose size doesn't fit a file cut into equal pieces: all as big as the first, the last one no bigger
// and not empty. A piece downloaded only in part shows so.
fn odd_piece(sizes: &[u64]) -> Option<u64> {
    let (&last, front) = sizes.split_last()?;
    let &first = front.first()?; // a single piece: nothing to compare
    let k = front.iter().position(|&s| s != first).or((last > first || last == 0).then_some(front.len()))?;
    Some(k as u64 + 1)
}

#[derive(Debug, PartialEq)]
pub(crate) enum SplitFail {
    Stop,
    Small,          // no bigger than one piece: nothing to split
    Many,           // over PARTS_MAX pieces
    Exists(String), // a piece by that name is there already
    Gap(u64),       // that piece is missing or still downloading
    Cancel,         // a piece of an odd size, and the answer was not to join
    Online,         // online-only cloud file: never downloaded for this
    Space(u64),     // free space short of this
    Fat,            // the joined file would be over 4 GB on a FAT32 drive
    Changed,        // the bytes written don't add up: the file changed while it was read
    Io(String),
}

impl From<std::io::Error> for SplitFail {
    fn from(e: std::io::Error) -> Self {
        SplitFail::Io(e.to_string())
    }
}

// The files this run made, removed unless it ends well (taken out of it then).
struct Mine(Vec<PathBuf>);
impl Drop for Mine {
    fn drop(&mut self) {
        for p in &self.0 {
            _ = std::fs::remove_file(p);
        }
    }
}

fn dir_name(path: &Path) -> std::result::Result<(&Path, String), SplitFail> {
    match (path.parent(), path.file_name()) {
        (Some(d), Some(n)) => Ok((d, n.to_string_lossy().into_owned())),
        _ => Err(SplitFail::Io(path.display().to_string())),
    }
}

// The file at `path` to be read: there, a file, on this PC; its size.
fn local_size(path: &Path) -> std::result::Result<u64, SplitFail> {
    let m = std::fs::metadata(path)?;
    if m.file_attributes() & ONLINE_ONLY != 0 {
        return Err(SplitFail::Online);
    }
    Ok(m.len())
}

// Whole or an error: a piece missed in a listing cut off midway would make a short file.
fn listed(dir: &Path) -> std::io::Result<Vec<String>> {
    std::fs::read_dir(dir)?.map(|e| Ok(e?.file_name().to_string_lossy().into_owned())).collect()
}

fn room(dir: &Path, need: u64) -> std::result::Result<(), SplitFail> {
    let mut free = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(&HSTRING::from(dir.as_os_str()), Some(&mut free), None, None) }.is_ok();
    if ok && free < need { Err(SplitFail::Space(need)) } else { Ok(()) }
}

fn create(mine: &mut Mine, dir: &Path, name: &str) -> std::result::Result<std::fs::File, SplitFail> {
    match std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(name)) {
        Ok(f) => {
            mine.0.push(dir.join(name));
            Ok(f)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(SplitFail::Exists(name.to_string())),
        Err(e) => Err(e.into()),
    }
}

type Each<'a> = &'a mut dyn FnMut(u64, u64);

// Up to `max` bytes from `src` into `out` (fewer at its end). `done` counts every byte, for `each`.
fn pour(src: &mut std::fs::File, out: &mut std::fs::File, max: u64, buf: &mut [u8], done: &mut u64, total: u64, stop: &dyn Fn() -> bool, each: Each) -> std::result::Result<u64, SplitFail> {
    let mut moved = 0;
    while moved < max {
        if stop() {
            return Err(SplitFail::Stop);
        }
        let want = (max - moved).min(buf.len() as u64) as usize;
        let k = match src.read(&mut buf[..want]) {
            Ok(0) => break,
            Ok(k) => k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        out.write_all(&buf[..k])?;
        moved += k as u64;
        *done += k as u64;
        each(*done, total);
    }
    Ok(moved)
}

// Worker: `path` into pieces of `piece` bytes beside it. Returns the pieces' names.
pub(crate) fn split_work(path: &Path, piece: u64, stop: &dyn Fn() -> bool, each: Each) -> std::result::Result<Vec<String>, SplitFail> {
    let (dir, name) = dir_name(path)?;
    let size = local_size(path)?;
    let n = part_count(size, piece);
    if n > PARTS_MAX {
        return Err(SplitFail::Many);
    }
    let names: Vec<String> = (1..=n).map(|k| part_name(&name, k)).collect();
    if let Some(there) = names.iter().find(|p| dir.join(p).exists()) {
        return Err(SplitFail::Exists(there.clone()));
    }
    // an older, finer split's later pieces would be joined onto the end of these
    let all = [listed(dir)?, names.clone()].concat();
    if let Some(&old) = piece_nums(&name, &all).range(n + 1..).next() {
        return Err(SplitFail::Exists(part_name(&name, old)));
    }
    room(dir, size)?;
    let (mut src, mut mine) = (std::fs::File::open(path)?, Mine(Vec::new()));
    let (mut buf, mut done) = (vec![0u8; CHUNK.min(piece.max(1) as usize)], 0u64);
    each(0, size);
    for p in &names {
        let mut out = create(&mut mine, dir, p)?;
        pour(&mut src, &mut out, piece, &mut buf, &mut done, size, stop, each)?;
        // a USB stick's delayed write failing shows here, not after "done"
        out.sync_all()?;
    }
    // shorter or longer than at the start: the pieces wouldn't be the file
    if done != size || src.read(&mut [0u8])? != 0 {
        return Err(SplitFail::Changed);
    }
    mine.0.clear();
    Ok(names)
}

// Worker: the pieces from `first` (….001) on into one file beside them, under a free name. (name, pieces, bytes)
// `sure(k)`: piece k is of an odd size; join all the same?
pub(crate) fn join_work(first: &Path, sure: &dyn Fn(u64) -> bool, stop: &dyn Fn() -> bool, each: Each) -> std::result::Result<(String, usize, u64), SplitFail> {
    let (dir, name) = dir_name(first)?;
    let stem = joined_name(&name).ok_or(SplitFail::Gap(1))?;
    let look = || -> std::result::Result<(Vec<String>, Vec<u64>), SplitFail> {
        let parts = combine_set(&name, &listed(dir)?).map_err(SplitFail::Gap)?;
        let sizes = parts.iter().map(|p| local_size(&dir.join(p))).collect::<std::result::Result<_, _>>()?;
        Ok((parts, sizes))
    };
    let (mut parts, mut sizes) = look()?;
    if let Some(k) = odd_piece(&sizes) {
        if !sure(k) {
            return Err(SplitFail::Cancel);
        }
        if stop() {
            return Err(SplitFail::Stop);
        }
        // the question may have stood a while: a download may have ended meanwhile
        (parts, sizes) = look()?;
    }
    if parts.is_empty() {
        return Err(SplitFail::Gap(1));
    }
    let total: u64 = sizes.iter().sum();
    // on a FAT32 USB stick it would fail only after 4 GB written
    if total > FAT32_MAX && unsafe { fat_volume(&dir.to_string_lossy()) }.is_some() {
        return Err(SplitFail::Fat);
    }
    room(dir, total)?;
    let taken = |n: &str| dir.join(n).exists();
    let fin = fresh_name(stem, taken);
    // not under its own name while half written: a crash leaves an odd name, never a short "movie.mkv"
    let tmp = fresh_name(&format!("{fin}.grids-part"), taken);
    let mut mine = Mine(Vec::new());
    let mut out = create(&mut mine, dir, &tmp)?;
    let (mut buf, mut done) = (vec![0u8; CHUNK], 0u64);
    each(0, total);
    for p in &parts {
        pour(&mut std::fs::File::open(dir.join(p))?, &mut out, u64::MAX, &mut buf, &mut done, total, stop, each)?;
    }
    out.sync_all()?;
    drop(out);
    if done != total || std::fs::metadata(dir.join(&tmp))?.len() != total {
        return Err(SplitFail::Changed);
    }
    // no MOVEFILE_REPLACE_EXISTING: a file given that name meanwhile stays
    unsafe { MoveFileExW(&HSTRING::from(dir.join(&tmp).as_os_str()), &HSTRING::from(dir.join(&fin).as_os_str()), MOVE_FILE_FLAGS(0)) }.map_err(|e| SplitFail::Io(e.message()))?;
    mine.0.clear();
    Ok((fin, parts.len(), total))
}

fn fail_text(ko: bool, f: &SplitFail) -> String {
    match (f, ko) {
        (SplitFail::Stop, false) => "Stopped · the files it was making were removed".into(),
        (SplitFail::Stop, true) => "멈췄습니다 · 만들던 파일은 지웠습니다".into(),
        (SplitFail::Small, false) => "Not split: the file is no bigger than one piece".into(),
        (SplitFail::Small, true) => "나누지 않음: 파일이 조각 하나보다 크지 않음".into(),
        (SplitFail::Many, false) => "Not split: over 999 pieces · pick a bigger piece size".into(),
        (SplitFail::Many, true) => "나누지 않음: 조각이 999개를 넘음 · 더 큰 조각 크기를 고르세요".into(),
        (SplitFail::Exists(n), false) => format!("Not split: {n} is already there"),
        (SplitFail::Exists(n), true) => format!("나누지 않음: {n} 파일이 이미 있음"),
        (SplitFail::Gap(k), false) => format!("Not joined: piece .{k:03} is missing or still downloading"),
        (SplitFail::Gap(k), true) => format!("합치지 않음: 없거나 아직 받는 중인 조각 .{k:03}"),
        (SplitFail::Cancel, false) => "Not joined".into(),
        (SplitFail::Cancel, true) => "합치지 않음".into(),
        (SplitFail::Online, false) => "Skipped: online-only, not downloaded · download it first".into(),
        (SplitFail::Online, true) => "건너뜀: 온라인 전용 파일이라 내려받지 않음 · 먼저 내려받으세요".into(),
        (SplitFail::Space(b), false) => format!("Not enough free space: {} needed", human(*b)),
        (SplitFail::Space(b), true) => format!("여유 공간 부족: {} 필요", human(*b)),
        (SplitFail::Fat, false) => "Not joined: over 4 GB won't fit on this FAT32 drive · move the pieces to another drive and join there".into(),
        (SplitFail::Fat, true) => "합치지 않음: 4GB가 넘어 이 FAT32 드라이브에 둘 수 없음 · 조각을 다른 디스크로 옮겨 합치세요".into(),
        (SplitFail::Changed, false) => "The file changed while it was read · what was made was removed".into(),
        (SplitFail::Changed, true) => "읽는 동안 파일이 바뀌어 만든 파일을 지웠습니다".into(),
        (SplitFail::Io(e), false) => format!("Couldn't finish: {e} · what was made was removed"),
        (SplitFail::Io(e), true) => format!("끝내지 못함: {e} · 만든 파일은 지웠습니다"),
    }
}

// "the one before it", not "the others": where .001 is the short one, .002 is the first to differ
fn odd_text(ko: bool, whole: &str, k: u64) -> String {
    match ko {
        false => format!("Piece .{k:03} isn't the same size as the one before it. Join anyway?\n\n{whole}\nIf a piece was only partly downloaded, the joined file will be broken."),
        true => format!("조각 .{k:03}의 크기가 앞 조각과 다릅니다. 그래도 합칠까요?\n\n{whole}\n덜 받은 조각이 있으면 합친 파일이 깨집니다."),
    }
}

// "Split a file …" ▸ the sizes (a first piece "….001": "Join the pieces → name"); while one runs, its Stop row.
// `one`: the only selected item, not a folder.
pub(crate) unsafe fn split_menu(menu: HMENU, one: Option<&str>) {
    let ko = KO.load(Ordering::Relaxed);
    if SPLITTING.load(Ordering::SeqCst) {
        let (d, t) = (DONE.load(Ordering::Relaxed), TOTAL.load(Ordering::Relaxed));
        let label = tr2(M_SPLIT_STOP).replace("{p}", &(d * 100 / t.max(1)).min(99).to_string());
        _ = AppendMenuW(menu, MF_STRING, ID_SPLIT_STOP, &HSTRING::from(label));
        return;
    }
    let Ok(sub) = CreatePopupMenu() else { return };
    let one = one.filter(|p| is_fs(p));
    match one.map(base_name).and_then(joined_name) {
        Some(whole) => {
            let label = tr("&Join the pieces → {n}", "조각 합치기(&J) → {n}").replace("{n}", &whole.replace('&', "&&"));
            _ = AppendMenuW(sub, MF_STRING, ID_JOIN, &HSTRING::from(label));
        }
        None => {
            let hint = tr("Pieces go next to it as “name.001”, “.002” …; the file stays", "원본 옆에 ‘이름.001’, ‘.002’ … 조각으로 저장, 원본은 그대로");
            _ = AppendMenuW(sub, MF_STRING | MF_GRAYED, 0, &HSTRING::from(hint));
            _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
            for (k, (row, _)) in SIZE_WORDS.iter().enumerate() {
                _ = AppendMenuW(sub, MF_STRING, ID_SPLIT + k, &HSTRING::from(if ko { row.1 } else { row.0 }));
            }
        }
    }
    _ = AppendMenuW(menu, if one.is_some() { MF_POPUP } else { MF_POPUP | MF_GRAYED }, sub.0 as usize, &HSTRING::from(tr2(M_SPLIT)));
}

// Picked from the ⇄ menu: the one file the menu counted, checked again; the work on a worker thread.
pub(crate) unsafe fn split_pick(src: usize, p: usize, picked: std::result::Result<Vec<String>, Pick>) {
    if p == ID_SPLIT_STOP {
        return SPLIT_STOP.store(true, Ordering::Relaxed);
    }
    let path = match picked {
        // a folder was greyed out by the menu; the disk is read on the worker only
        Ok(v) if v.len() == 1 && is_fs(&v[0]) && !stale(src) => v[0].clone(),
        _ => {
            _ = MessageBeep(MB_ICONWARNING);
            return;
        }
    };
    let piece = SPLIT_SIZES.get(p - ID_SPLIT).copied(); // None: join
    if SPLITTING.swap(true, Ordering::SeqCst) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let done = SplittingDone; // released when the worker ends, or right away if it can't start
    SPLIT_STOP.store(false, Ordering::Relaxed);
    DONE.store(0, Ordering::Relaxed);
    TOTAL.store(0, Ordering::Relaxed);
    let (main, ko, name) = (app(|a| a.main.0 as isize), KO.load(Ordering::Relaxed), base_name(&path).to_string());
    let short = mid_cut(&name, 40);
    let doing = move |pct: u64| match (piece.is_some(), ko) {
        (true, false) => format!("Splitting {short} {pct}%…"),
        (true, true) => format!("{short} 나누는 중 {pct}%…"),
        (false, false) => format!("Joining the pieces of {short} {pct}%…"),
        (false, true) => format!("{short} 조각 합치는 중 {pct}%…"),
    };
    set_note(doing(0));
    let busy = Busy::new();
    let job = std::thread::Builder::new().spawn(move || {
        let (_busy, _done) = (busy, done);
        let (start, mut shown) = (Instant::now(), Instant::now());
        // the status line at most once a second: each new note is read out by screen readers
        let mut each = |d: u64, t: u64| {
            DONE.store(d, Ordering::Relaxed);
            TOTAL.store(t, Ordering::Relaxed);
            if shown.elapsed() >= Duration::from_secs(1) {
                shown = Instant::now();
                *SAVED.lock().unwrap_or_else(|e| e.into_inner()) = Some(doing((d * 100 / t.max(1)).min(99)));
            }
        };
        let stop = || SPLIT_STOP.load(Ordering::Relaxed);
        let sure = |k: u64| {
            let ask = odd_text(ko, joined_name(&name).unwrap_or(&name), k);
            unsafe { ask_do(None, "Grids", &ask, tr("&Yes, join anyway", "그래도 합치기(&Y)"), tr2(NO_CANCEL), true, false) }
        };
        let file = Path::new(&path);
        let res = match piece {
            Some(sz) if std::fs::metadata(file).is_ok_and(|m| m.len() <= sz) => Err(SplitFail::Small),
            Some(sz) => split_work(file, sz, &stop, &mut each).map(|names| {
                let (_, words) = SIZE_WORDS[SPLIT_SIZES.iter().position(|&s| s == sz).unwrap_or(0)];
                let each = if ko { words.1 } else { words.0 };
                let (n, last) = (names.len(), names.last().and_then(|l| l.rsplit('.').next()).unwrap_or(""));
                let text = match ko {
                    true => format!("{name} → 조각 {n}개 ({}~{last}, 각 {each})", names[0]),
                    false => format!("{name} → {n} pieces ({}–{last}, each {each})", names[0]),
                };
                (names[0].clone(), text)
            }),
            None => join_work(file, &sure, &stop,&mut each).map(|(fin, n, bytes)| {
                let text = match ko {
                    true => format!("조각 {n}개를 합침: {fin} ({})", human(bytes)),
                    false => format!("Joined {n} pieces: {fin} ({})", human(bytes)),
                };
                (fin, text)
            }),
        };
        // the user's own no, however long the question stood: no "it's over" notification
        let took = if res == Err(SplitFail::Cancel) { Duration::ZERO } else { start.elapsed() };
        let (text, warn) = match res {
            Ok((pick, text)) => {
                let dir = file.parent().map_or(String::new(), |d| d.to_string_lossy().into_owned());
                *PACK_PICK.lock().unwrap_or_else(|e| e.into_inner()) = Some((src, dir, pick));
                (text, false)
            }
            Err(f) => {
                off_drop();
                (fail_text(ko, &f), !matches!(f, SplitFail::Stop | SplitFail::Cancel))
            }
        };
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

    #[test]
    fn names_and_counts() {
        assert_eq!(part_name("movie.mkv", 1), "movie.mkv.001");
        assert_eq!(part_name("a", 999), "a.999");
        assert_eq!((part_count(0, 4), part_count(8, 4), part_count(9, 4), part_count(6 << 30, FAT32_MAX)), (1, 2, 3, 2));
        assert_eq!(joined_name("movie.mkv.001"), Some("movie.mkv"));
        assert_eq!((joined_name("movie.mkv.002"), joined_name(".001"), joined_name("a.0011")), (None, None, None));
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(combine_set("a.bin.001", &v(&["a.bin.002", "A.BIN.001", "a.bin", "b.bin.003", "a.bin.003"])), Ok(v(&["a.bin.001", "a.bin.002", "a.bin.003"])));
        assert_eq!(combine_set("a.bin.001", &v(&["a.bin.001", "a.bin.003"])), Err(2));
        assert_eq!(combine_set("a.bin.001", &v(&["a.bin.001", "a.bin.0002", "a.bin.x02"])), Ok(v(&["a.bin.001"])));
        // .1000 on: pieces after a whole .001–.999, else another file's name
        let run = |n: u64| (1..=n).map(|k| part_name("a", k)).collect::<Vec<_>>();
        assert_eq!(combine_set("a.001", &run(1001)), Ok(run(1001)));
        assert_eq!(combine_set("a.001", &[run(998), v(&["a.1000"])].concat()), Err(999));
        assert_eq!(combine_set("a.001", &[run(5), v(&["a.2024", "a.2025.part"])].concat()), Ok(run(5)));
        // still downloading: after the last one, or beside Firefox's empty placeholder
        assert_eq!(combine_set("a.001", &[run(2), v(&["A.003.crdownload"])].concat()), Err(3));
        assert_eq!(combine_set("a.001", &[run(3), v(&["a.003.part"])].concat()), Err(3));
        assert_eq!(combine_set("a.001", &[run(999), v(&["a.1000.!ut"])].concat()), Err(1000));
        assert_eq!(combine_set("a.001", &[run(2), v(&["a.003.txt", "b.003.part", "a.part"])].concat()), Ok(run(2)));
        for (sizes, odd) in [
            (&[4, 4, 4][..], None),
            (&[4, 4, 1], None),
            (&[4, 2, 4, 1], Some(2)),
            (&[4, 4, 5], Some(3)),
            (&[4, 4, 0], Some(3)),
            (&[2, 4, 4], Some(2)),
            (&[7], None),
            (&[0], None),
            (&[], None),
        ] {
            assert_eq!(odd_piece(sizes), odd, "{sizes:?}");
        }
        assert!(is_split_pick(ID_SPLIT) && is_split_pick(ID_JOIN) && is_split_pick(ID_SPLIT_STOP) && !is_split_pick(ID_SPLIT_STOP + 1));
        assert!(SPLIT_SIZES[0] < 4 << 30 && SIZE_WORDS.len() == SPLIT_SIZES.len());
    }

    // Real files in a temp folder: split then joined gives the same bytes; a missing piece, a piece already there
    // and a stop leave nothing of the run behind. Everything is read before the folder goes, then asserted.
    #[test]
    fn split_and_join_round_trip() {
        let dir = std::env::temp_dir().join(format!("grids-split-test-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let never = || false;
        let no = |_: u64| false;
        let listing = || {
            let mut v: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            v.sort();
            v
        };
        let mut got = Vec::new();
        for (name, len) in [("empty.bin", 0usize), ("even.bin", 8), ("odd.bin", 9)] {
            let data: Vec<u8> = (0..len as u8).collect();
            std::fs::write(dir.join(name), &data).unwrap();
            let names = split_work(&dir.join(name), 4, &never, &mut |_, _| {});
            let sizes: Vec<u64> = names.as_ref().map(|v| v.iter().map(|p| std::fs::metadata(dir.join(p)).unwrap().len()).collect()).unwrap_or_default();
            let joined = join_work(&dir.join(format!("{name}.001")), &no, &never, &mut |_, _| {});
            let back = joined.as_ref().ok().map(|(n, ..)| std::fs::read(dir.join(n)).unwrap());
            got.push((names, sizes, joined, back == Some(data)));
        }
        // a piece missing in the middle: nothing joined
        std::fs::remove_file(dir.join("odd.bin.002")).unwrap();
        let before = listing();
        let gap = join_work(&dir.join("odd.bin.001"), &no, &never, &mut |_, _| {});
        let after_gap = listing();
        // a piece name already there: refused, that file untouched
        std::fs::write(dir.join("x.bin"), [1u8; 9]).unwrap();
        std::fs::write(dir.join("x.bin.002"), b"keep").unwrap();
        let clash = split_work(&dir.join("x.bin"), 4, &never, &mut |_, _| {});
        let kept = std::fs::read(dir.join("x.bin.002")).unwrap();
        std::fs::remove_file(dir.join("x.bin.002")).unwrap();
        // stopped after .001 and .002 are written: no piece left
        let seen = std::cell::Cell::new(0);
        let stopped = split_work(&dir.join("x.bin"), 4, &|| seen.get() > 2, &mut |_, _| seen.set(seen.get() + 1));
        let after_stop = listing();
        // 1,000 pieces of 1 byte: refused before any is made
        std::fs::write(dir.join("k.bin"), [0u8; 1000]).unwrap();
        let many = split_work(&dir.join("k.bin"), 1, &never, &mut |_, _| {});
        let after_many = listing();
        // .002 cut short: asked about; a no makes no file, a yes joins what is there
        for (k, piece) in [&b"abcd"[..], b"ef", b"ijkl", b"m"].iter().enumerate() {
            std::fs::write(dir.join(part_name("cut.bin", k as u64 + 1)), piece).unwrap();
        }
        let asked = std::cell::Cell::new(0);
        let before_cut = listing();
        let ask_no = |k: u64| {
            asked.set(k);
            false
        };
        let refused = join_work(&dir.join("cut.bin.001"), &ask_no, &never, &mut |_, _| {});
        let after_refused = listing();
        let agreed = join_work(&dir.join("cut.bin.001"), &|_| true, &never, &mut |_, _| {});
        let cut = std::fs::read(dir.join("cut.bin")).unwrap_or_default();
        // 1,001 pieces, as 7-Zip makes them
        let long: Vec<u8> = (0..1001u32).map(|k| (k % 251) as u8).collect();
        for (k, b) in long.iter().enumerate() {
            std::fs::write(dir.join(part_name("long.bin", k as u64 + 1)), [*b]).unwrap();
        }
        let long_joined = join_work(&dir.join("long.bin.001"), &no, &never, &mut |_, _| {});
        let long_back = std::fs::read(dir.join("long.bin")).unwrap_or_default();
        // .004 left from an older split into more pieces: refused, that file untouched
        std::fs::write(dir.join("old.bin"), [1u8; 9]).unwrap();
        std::fs::write(dir.join("old.bin.004"), b"keep").unwrap();
        let before_old = listing();
        let old = split_work(&dir.join("old.bin"), 4, &never, &mut |_, _| {});
        let (after_old, old_kept) = (listing(), std::fs::read(dir.join("old.bin.004")).unwrap());
        _ = std::fs::remove_dir_all(&dir);

        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(got[0], (Ok(s(&["empty.bin.001"])), vec![0], Ok(("empty (2).bin".into(), 1, 0)), true));
        assert_eq!(got[1], (Ok(s(&["even.bin.001", "even.bin.002"])), vec![4, 4], Ok(("even (2).bin".into(), 2, 8)), true));
        assert_eq!(got[2], (Ok(s(&["odd.bin.001", "odd.bin.002", "odd.bin.003"])), vec![4, 4, 1], Ok(("odd (2).bin".into(), 3, 9)), true));
        assert_eq!(gap, Err(SplitFail::Gap(2)));
        assert_eq!(after_gap, before);
        assert_eq!(clash, Err(SplitFail::Exists("x.bin.002".into())));
        assert_eq!(kept, b"keep");
        assert_eq!(stopped, Err(SplitFail::Stop));
        assert!(!after_stop.iter().any(|n| n.starts_with("x.bin.")), "{after_stop:?}");
        assert_eq!(many, Err(SplitFail::Many));
        assert!(!after_many.iter().any(|n| n.starts_with("k.bin.")), "{after_many:?}");
        assert_eq!((refused, asked.get()), (Err(SplitFail::Cancel), 2));
        assert_eq!(after_refused, before_cut);
        assert_eq!((agreed, &cut[..]), (Ok(("cut.bin".into(), 4, 11)), &b"abcdefijklm"[..]));
        assert_eq!(long_joined, Ok(("long.bin".into(), 1001, 1001)));
        assert!(long_back == long);
        assert_eq!(old, Err(SplitFail::Exists("old.bin.004".into())));
        assert_eq!((after_old, &old_kept[..]), (before_old, &b"keep"[..]));
    }
}
