use crate::*;
use std::io::{Read, Seek, SeekFrom, Write};

// ---------- Alt+F9 / ⇄ menu: unpack the selected archives into a folder named after each ----------
// Explorer's "Extract All…" asks for a path, takes one archive at a time and opens a window after. This is 7-Zip's
// 'Extract to "name\"', Total Commander's Alt+F9, Bandizip's "Extract here (smart)": one key, each archive into a
// folder of its own name beside it (or in another pane's folder), an archive holding one folder only as that folder
// (never "a\a\"). The shell opens the archive (ZIP and CAB; 7z, RAR and tar on Windows 11 23H2 and later) and copies
// out of it with the same progress window, disk queue, Ctrl+Z and finished notice as a copy.

pub(crate) const ID_UNPACK_TO: usize = 801; // ⇄ menu: + pane index (801–816); the menu's own pane is "Here"
pub(crate) const UNPACK_MAX: usize = 100; // archives at once
const UNPACK_EXT: [&str; 13] = ["zip", "cab", "7z", "rar", "tar", "gz", "tgz", "bz2", "tbz2", "xz", "txz", "zst", "tzst"];

// a finished unpack for copy_done_msg: (text, time taken, said as a warning)
pub(crate) static UNPACK_DONE: Mutex<Option<(String, Duration, bool)>> = Mutex::new(None);

// Copies of ZIPs whose UTF-8 names are not marked so, each in a folder of its own under %TEMP% (README's "Removing
// Grids" names it): the shell may read such names in the old code page. Up to 1 GB each, 2 GB in one go.
pub(crate) const UNZIP_DIR: &str = "grids-unzip";
const FIX_ONE: u64 = 1 << 30;
const FIX_ALL: u64 = 2 << 30;

pub(crate) fn is_unpack_pick(p: usize) -> bool {
    (ID_UNPACK_TO..ID_UNPACK_TO + MAXP).contains(&p)
}

// By name: an archive kind the shell may open (never a saved search or a library, which open as folders too).
pub(crate) fn archive_name(path: &str) -> bool {
    let name = path.rsplit('\\').next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && UNPACK_EXT.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

// And by what the shell says: a file it browses into (FOLDER|STREAM), so it can copy out of it.
pub(crate) fn is_archive(path: &str, attr: u32) -> bool {
    archive_name(path) && attr & SFGAO_FOLDER.0 != 0 && attr & SFGAO_STREAM.0 != 0
}

// Where archive `archive` (its file name) goes, given its top items (name, real folder) and the names `taken` in the
// target: Some((true, name)) = its one folder copied in whole as `name`; Some((false, name)) = everything into a new
// folder `name`, the archive's name without its extension (x.tar.gz → x). Never an existing name (merging would mix
// in what is there): " (2)" … as Ctrl+F7's. None = nothing inside, or 999 names taken.
pub(crate) fn unpack_target(archive: &str, tops: &[(String, bool)], fallback: &str, taken: impl Fn(&str) -> bool) -> Option<(bool, String)> {
    let (whole, base) = match tops {
        [] => return None,
        [(name, true)] if !name.trim().is_empty() && !crate::rename_rules::reserved_name(name) => (true, name.clone()),
        _ => {
            let b = group_base(&[archive], fallback);
            let tar = b.len() > 4 && b.get(b.len() - 4..).is_some_and(|t| t.eq_ignore_ascii_case(".tar"));
            (false, if tar { group_base(&[b.as_str()], fallback) } else { b })
        }
    };
    (1..=999).map(|k| group_name(&base, k)).find(|n| !taken(n)).map(|n| (whole, n))
}

// The __MACOSX folder a Mac puts on top beside the real items (resource forks, tags); not when it is all there is.
fn mac_extra(tops: &[(String, bool)]) -> Option<usize> {
    tops.iter().position(|t| t.0 == "__MACOSX" && t.1).filter(|_| tops.len() > 1)
}

#[derive(Default)]
pub(crate) struct Unpacked {
    names: Vec<String>, // the folders made or copied, in order
    skipped: usize,     // not archives
    empty: usize,       // nothing inside
    failed: usize,      // couldn't be opened
    cut: usize,         // the list of what is inside broke off: left alone
    aborted: bool,      // something skipped or cancelled in the copy
    // of each in `names`, its ZIP: unpacked from a copy with the names marked UTF-8; needed one and couldn't have it;
    // its __MACOSX folder left out; names inside whose letters are stored apart
    notes: Vec<[bool; 4]>,
}

impl Unpacked {
    // The new folder `name` stayed empty: not unpacked, and nothing more to say of its ZIP.
    fn take_back(&mut self, name: &str) {
        self.failed += 1;
        if let Some(k) = self.names.iter().position(|n| n == name) {
            self.names.remove(k);
            self.notes.remove(k);
        }
    }
}

// The status line's words when it is over; (text, warn).
pub(crate) fn unpack_text(ko: bool, c: &Unpacked) -> (String, bool) {
    let n = c.names.len();
    let shown = c.names.iter().take(3).map(|s| mid_cut(s, 40)).collect::<Vec<_>>().join(", ") + if n > 3 { ", …" } else { "" };
    let mut s = match (ko, n, c.aborted) {
        (true, 0, _) => "압축을 풀지 않았습니다".to_string(),
        (false, 0, _) => "Nothing unpacked".to_string(),
        (true, _, false) => format!("압축 파일 {n}개를 풀었습니다 → {shown}"),
        (false, 1, false) => format!("Unpacked 1 archive → {shown}"),
        (false, _, false) => format!("Unpacked {n} archives → {shown}"),
        (true, _, true) => format!("압축 풀기 끝 → {shown} (일부 건너뜀 또는 취소)"),
        (false, _, true) => format!("Unpacking ended → {shown} (some skipped or cancelled)"),
    };
    let [fixed, garbled, mac, loose] = [0, 1, 2, 3].map(|k| c.notes.iter().filter(|z| z[k]).count());
    for (k, en, kr) in [
        (c.skipped, "{k} not archives, skipped", "압축 파일이 아닌 {k}개는 건너뜀"),
        (c.empty, "{k} empty", "빈 압축 파일 {k}개"),
        (c.failed, "{k} couldn't be opened", "열 수 없는 압축 파일 {k}개"),
        (c.cut, "{k} couldn't be read to the end, not unpacked", "끝까지 읽지 못해 풀지 않은 압축 파일 {k}개"),
        (fixed, "ZIPs with names fixed: {k}", "이름을 바로잡은 ZIP {k}개"),
        (garbled, "ZIPs whose names may be garbled: {k}", "이름이 깨졌을 수 있는 ZIP {k}개"),
        (mac, "Mac-only __MACOSX folder left out", "맥 전용 __MACOSX 폴더는 뺌"),
        (loose, "split-up names: Ctrl+M, 0 in the unpacked folder", "풀어진 이름은 푼 폴더에서 Ctrl+M, 0으로 고치기"),
    ] {
        if k > 0 {
            s += " · ";
            s += &if ko { kr } else { en }.replace("{k}", &k.to_string());
        }
    }
    (s, n == 0 || c.failed > 0 || c.cut > 0 || c.empty > 0 || garbled > 0 || c.aborted)
}

// Alt+F9 in a file list: the pane's whole selection into its own folder.
pub(crate) unsafe fn unpack_key(i: usize) {
    let picked = pane_picked(i);
    let dir = app(|a| a.s.paths[i].clone());
    unpack_start(i, dir, picked);
}

// The ⇄ menu's entry: live with an archive among the selected items (by name; the worker asks the shell).
pub(crate) unsafe fn unpack_menu(menu: HMENU, src: usize, picked: &std::result::Result<Vec<String>, Pick>, others: &[(usize, HSTRING, String)]) {
    let Ok(sub) = CreatePopupMenu() else { return };
    let ok = picked.as_ref().is_ok_and(|p| p.iter().any(|f| archive_name(f)));
    let here = app(|a| a.s.paths[src].clone());
    let flags = |dst: &str| if ok && is_fs(dst) { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(sub, flags(&here), ID_UNPACK_TO + src, &HSTRING::from(tr2(M_UNPACK_HERE)));
    if !others.is_empty() {
        _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
    }
    for (k, label, path) in others {
        _ = AppendMenuW(sub, flags(path), ID_UNPACK_TO + k, label);
    }
    _ = AppendMenuW(menu, if ok { MF_POPUP } else { MF_POPUP | MF_GRAYED }, sub.0 as usize, &HSTRING::from(tr2(M_UNPACK)));
}

// Picked from the ⇄ menu: pane `k`'s folder as the menu showed it (the menu's own pane: here).
pub(crate) unsafe fn unpack_pick(src: usize, k: usize, picked: std::result::Result<Vec<String>, Pick>, others: &[(usize, HSTRING, String)]) {
    let now = app(|a| a.s.paths.get(k).cloned().unwrap_or_default());
    if k != src && !others.iter().any(|(i, _, shown)| *i == k && *shown == now) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    unpack_start(src, now, picked);
}

unsafe fn say(text: &str) {
    _ = MessageBeep(MB_ICONWARNING);
    set_note(text.to_string());
}

// Checks on the UI thread, then the work on a worker in its turn for `dst`'s disk (as a copy's).
unsafe fn unpack_start(i: usize, dst: String, picked: std::result::Result<Vec<String>, Pick>) {
    let all = match picked {
        _ if stale(i) => return say(tr("Can't unpack here yet · the folder is still opening", "아직 압축을 풀 수 없음 · 폴더를 여는 중")),
        Ok(p) => p,
        Err(Pick::Empty) => return say(tr("Select the archives to unpack first (ZIP, 7z, RAR …)", "풀 압축 파일을 먼저 고르세요 (ZIP·7z·RAR …)")),
        Err(Pick::TooMany) => return say(tr("Too many items selected to unpack (over 10,000)", "압축을 풀 항목이 너무 많음 (1만 개 초과)")),
        Err(Pick::Unreadable) => return say(tr("Only archives in a folder on disk can be unpacked", "디스크 폴더에 있는 압축 파일만 풀 수 있음")),
    };
    let archives: Vec<String> = all.iter().filter(|p| archive_name(p)).cloned().collect();
    if archives.is_empty() {
        return say(tr("None of the selected items is an archive (ZIP, 7z, RAR …)", "고른 항목 가운데 압축 파일(ZIP·7z·RAR …)이 없음"));
    }
    if archives.len() > UNPACK_MAX {
        return say(tr("At most 100 archives at a time", "압축 파일은 한 번에 100개까지 풀 수 있음"));
    }
    if !is_fs(&dst) {
        return say(tr("Archives unpack only into a folder on disk", "압축은 디스크 폴더에만 풀 수 있음"));
    }
    let skipped = all.len() - archives.len();
    let (main, ko) = (app(|a| a.main.0 as isize), KO.load(Ordering::Relaxed));
    let fallback = tr("Unpacked", "압축 푼 파일").to_string();
    let busy = Busy::new();
    let turn = queue_key(&archives, &dst, false).map(|k| Turn::take(k, turn_label(ko, ("Unpack {n}", "압축 풀기 {n}"), archives.len(), &dst)));
    let waits = turn_waits(turn.as_ref());
    let job = std::thread::Builder::new().spawn(move || {
        let _busy = busy;
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        // CopyRun and the turn let go before a failure's message box, as queue_copy's: an unanswered box must not
        // hold up the next copy to this disk or keep sleep off
        let (res, start) = {
            let _run = CopyRun::new();
            let _turn = turn;
            let go = _turn.as_ref().is_none_or(Turn::wait);
            let start = Instant::now();
            (if go { unpack_work(&archives, &dst, &fallback) } else { Err(ERROR_CANCELLED.to_hresult().into()) }, start)
        };
        if res.is_err() {
            off_drop();
        }
        match res {
            Ok(mut c) => {
                c.skipped += skipped;
                let (text, warn) = unpack_text(ko, &c);
                *UNPACK_DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some((text, start.elapsed(), warn));
                _ = PostMessageW(Some(HWND(main as _)), WM_COPY_DONE, WPARAM(0), LPARAM(0));
            }
            Err(e) if is_cancel(e.code()) => {}
            Err(e) => {
                let text = HSTRING::from(format!("{}{}", tr("Unpacking failed: ", "압축을 풀지 못했습니다: "), e.message()));
                MessageBoxW(None, &text, w!("Grids"), MB_ICONWARNING);
            }
        }
        if com {
            CoUninitialize();
        }
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => return say(tr("Couldn't start unpacking", "압축 풀기를 시작하지 못함")),
    }
    if waits > 0 {
        set_note(wait_text(waits));
    }
}

// Everything `next` gives until its end (None, or a "no more" error); any other error means the list broke off.
fn read_all<T>(mut next: impl FnMut() -> Result<Option<T>>) -> Result<Vec<T>> {
    let mut all = Vec::new();
    loop {
        match next() {
            Ok(Some(one)) => all.push(one),
            Ok(None) => return Ok(all),
            Err(e) if [ERROR_NO_MORE_FILES.to_hresult(), ERROR_NO_MORE_ITEMS.to_hresult()].contains(&e.code()) => return Ok(all),
            Err(e) => return Err(e),
        }
    }
}

// What the shell lists in a folder or archive: the items, and each one's (name, real folder). None: it can't be opened;
// Some(Err): the list broke off, so what came before is not the whole.
#[allow(clippy::type_complexity)]
unsafe fn listed(item: &IShellItem) -> Option<Result<(Vec<IShellItem>, Vec<(String, bool)>)>> {
    let list: IEnumShellItems = item.BindToHandler(None, &BHID_EnumItems).ok()?;
    let all = read_all(|| {
        let (mut one, mut n) = ([None], 0u32);
        list.Next(&mut one, Some(&mut n))?;
        if n == 0 {
            return Ok(None);
        }
        let it: IShellItem = one[0].take().ok_or_else(|| Error::from(E_FAIL))?; // counted but not there: broken off too
        let name = it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).map(|p| pwstr(p)).unwrap_or_default();
        let folder = real_folder(it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).map_or(0, |f| f.0));
        Ok(Some((it, (name, folder))))
    });
    Some(all.map(|v| v.into_iter().unzip()))
}

// Whether the shell itself lists `path` (a/b.txt) in the archive under that very name: then nothing needs fixing.
unsafe fn shell_lists(archive: &IShellItem, path: &str) -> bool {
    let mut at = archive.clone();
    path.trim_end_matches('/').split('/').all(|part| {
        let Some(Ok((mut kids, names))) = listed(&at) else { return false };
        names.iter().position(|n| n.0 == part).map(|k| at = kids.swap_remove(k)).is_some()
    })
}

// A ZIP's copy under %TEMP%, named as the ZIP (the progress and password windows show it); gone when dropped.
struct Marked {
    zip: PathBuf,
    dir: PathBuf,
}

impl Drop for Marked {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.dir); // still held by the shell: sweep_unzip, once a day old
    }
}

// `zip` copied and the flags at `at` (unmarked_utf8) marked "UTF-8 name"; the ZIP itself is only read.
fn marked_copy(zip: &str, at: &[u64]) -> std::io::Result<Marked> {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(UNZIP_DIR).join(format!("{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    _ = std::fs::remove_dir_all(&dir); // left by an earlier process of the same number
    std::fs::create_dir_all(&dir)?;
    let m = Marked { zip: dir.join(short_name(zip)), dir };
    std::fs::copy(zip, &m.zip)?;
    // "From the internet" must reach the unpacked files: a %TEMP% on FAT or a RAM disk drops the mark
    if !matches!(read_zone(zip), Ok(None)) && !matches!(read_zone(&m.zip.to_string_lossy()), Ok(Some(_))) {
        return Err(std::io::ErrorKind::Unsupported.into());
    }
    let mut perm = std::fs::metadata(&m.zip)?.permissions();
    if perm.readonly() {
        perm.set_readonly(false);
        std::fs::set_permissions(&m.zip, perm)?;
    }
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(&m.zip)?;
    for &p in at {
        let mut b = [0u8];
        f.seek(SeekFrom::Start(p + 1))?; // bit 11: bit 3 of the second byte
        f.read_exact(&mut b)?;
        f.seek(SeekFrom::Start(p + 1))?;
        f.write_all(&[b[0] | 8])?;
    }
    Ok(m)
}

// At start and before each unpack: copies left behind (Grids killed, or the shell still held one), once a day old:
// another Grids may be using a newer one. By the folder's creation, as a copied file keeps the original's date modified.
pub(crate) fn sweep_unzip() {
    let old = Duration::from_secs(24 * 3600);
    for e in until_err(std::fs::read_dir(std::env::temp_dir().join(UNZIP_DIR)).into_iter().flatten(), &mut false) {
        if e.metadata().and_then(|m| m.created()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > old) {
            _ = std::fs::remove_dir_all(e.path());
        }
    }
}

// Worker thread: every archive's items queued on one undoable shell copy (FOF_RENAMEONCOLLISION: nothing in `dst`
// is ever replaced or merged), the new folders made first; one left empty (failed, cancelled, a password not
// given) is removed again (remove_dir only takes an empty folder).
pub(crate) unsafe fn unpack_work(archives: &[String], dst: &str, fallback: &str) -> Result<Unpacked> {
    sweep_unzip();
    let mut copies: Vec<Marked> = Vec::new(); // before `op`: deleted once it has let go of them, however this ends
    let mut room = FIX_ALL;
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
    op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR | FOFX_ADDUNDORECORD | FOF_RENAMEONCOLLISION)?;
    let to: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(dst), None)?;
    let mut c = Unpacked::default();
    let mut made: Vec<String> = Vec::new();
    // a queueing failure stops the loop but still goes through the cleanup below (no empty folder left behind)
    let mut res = Ok(());
    for a in archives {
        let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(a.as_str()), None) else {
            c.failed += 1;
            continue;
        };
        let attr = item.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).map_or(0, |f| f.0);
        if !is_archive(a, attr) {
            c.skipped += 1; // a kind this Windows doesn't open (7z / RAR before Windows 11 23H2)
            continue;
        }
        let Some(list) = listed(&item) else {
            c.failed += 1;
            continue;
        };
        let Ok((mut kids, mut tops)) = list else {
            c.cut += 1; // before anything is made or queued: a part must not pass for the whole
            continue;
        };
        let (mut fixed, mut garbled, mut mac, mut es) = (false, false, false, Vec::new());
        if a.rsplit_once('.').is_some_and(|(_, x)| x.eq_ignore_ascii_case("zip")) {
            let mut unmarked = None;
            if let Ok(mut f) = std::fs::File::open(a) {
                es = zip_entries(&mut f).unwrap_or_default();
                unmarked = unmarked_utf8(&mut f, &es);
            }
            if let Some((_, at)) = unmarked.filter(|(name, _)| !shell_lists(&item, name)) {
                let size = std::fs::metadata(a).map_or(u64::MAX, |m| m.len());
                let copy = (size <= FIX_ONE.min(room)).then(|| marked_copy(a, &at).ok()).flatten();
                let open = |m: &Marked| listed(&SHCreateItemFromParsingName(&HSTRING::from(m.zip.as_os_str()), None).ok()?)?.ok();
                match copy.and_then(|m| Some((open(&m).filter(|l| !l.0.is_empty())?, m))) {
                    Some((list, m)) => {
                        (kids, tops) = list;
                        copies.push(m);
                        room -= size;
                        fixed = true;
                    }
                    None => garbled = true,
                }
            }
            if let Some(k) = mac_extra(&tops) {
                kids.remove(k);
                tops.remove(k);
                mac = true;
            }
            // a folder copied in whole gets its name joined (한 stored as ㅎ+ㅏ+ㄴ); names further in stay as stored
            for t in &mut tops {
                if let Some(joined) = composed(&t.0) {
                    t.0 = joined;
                }
            }
        }
        // names made or planned in this run count as taken: two archives never share a folder
        let taken = |n: &str| c.names.iter().any(|m| m.eq_ignore_ascii_case(n)) || std::fs::symlink_metadata(Path::new(dst).join(n)).is_ok();
        let Some((whole, name)) = unpack_target(&short_name(a), &tops, fallback, taken) else {
            if tops.is_empty() { c.empty += 1 } else { c.failed += 1 }
            continue;
        };
        if whole {
            if let Err(e) = op.CopyItem(&kids[0], &to, &HSTRING::from(name.as_str()), None) {
                res = Err(e);
                break;
            }
        } else {
            let new = Path::new(dst).join(&name).to_string_lossy().into_owned();
            if std::fs::create_dir(&new).is_err() {
                c.failed += 1;
                continue;
            }
            let wide = HSTRING::from(new.as_str());
            SHChangeNotify(SHCNE_MKDIR, SHCNF_PATHW, Some(wide.as_ptr() as _), None);
            made.push(new.clone());
            let queued = SHCreateItemFromParsingName::<_, _, IShellItem>(&wide, None)
                .and_then(|into| kids.iter().try_for_each(|k| op.CopyItem(k, &into, PCWSTR::null(), None)));
            if let Err(e) = queued {
                res = Err(e);
                break;
            }
        }
        c.names.push(name);
        let inner = es.iter().filter(|e| !mac || !e.name.starts_with("__MACOSX/"));
        let mut inner = inner.map(|e| if whole { e.name.split_once('/').map_or("", |p| p.1) } else { e.name.as_str() });
        c.notes.push([fixed, garbled, mac, inner.any(|n| composed(n).is_some())]);
    }
    // nothing queued: no copy at all (nothing to undo either); nor after a queueing failure
    let res = res.and_then(|_| if c.names.is_empty() { Ok(()) } else { op.PerformOperations() });
    for d in &made {
        if std::fs::remove_dir(d).is_ok() {
            let wide = HSTRING::from(d.as_str());
            SHChangeNotify(SHCNE_RMDIR, SHCNF_PATHW, Some(wide.as_ptr() as _), None);
            c.take_back(&short_name(d));
        }
    }
    res?;
    c.aborted = !c.names.is_empty() && op.GetAnyOperationsAborted().map_or(true, |b| b.as_bool());
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpack_target_table() {
        let none = |_: &str| false;
        let f = |n: &str, d: bool| (n.to_string(), d);
        // one folder on top: that folder whole, so never a\a\
        assert_eq!(unpack_target("a.zip", &[f("a", true)], "X", none), Some((true, "a".into())));
        assert_eq!(unpack_target("photos.zip", &[f("2024 trip", true)], "X", none), Some((true, "2024 trip".into())));
        // one file, or several items: a new folder after the archive
        assert_eq!(unpack_target("Report.zip", &[f("Report.docx", false)], "X", none), Some((false, "Report".into())));
        assert_eq!(unpack_target("set.7z", &[f("a", true), f("b.txt", false)], "X", none), Some((false, "set".into())));
        // a nested archive on top is a file, not a folder
        assert_eq!(unpack_target("outer.zip", &[f("inner.zip", false)], "X", none), Some((false, "outer".into())));
        // taken names (files too, either case) get " (2)" …, the folder-whole case as well: never merged
        let taken = |n: &str| ["report", "Report (2)", "a"].iter().any(|t| t.eq_ignore_ascii_case(n));
        assert_eq!(unpack_target("Report.zip", &[f("x", false), f("y", false)], "X", taken), Some((false, "Report (3)".into())));
        assert_eq!(unpack_target("a.zip", &[f("a", true)], "X", taken), Some((true, "a (2)".into())));
        assert_eq!(unpack_target("b.zip", &[f("b", false)], "X", |_| true), None);
        // .tar.gz and friends lose both extensions; a plain .gz one
        assert_eq!(unpack_target("src.tar.gz", &[f("x", false), f("y", false)], "X", none), Some((false, "src".into())));
        assert_eq!(unpack_target("SRC.TAR.XZ", &[f("x", false), f("y", false)], "X", none), Some((false, "SRC".into())));
        assert_eq!(unpack_target("log.gz", &[f("log", false)], "X", none), Some((false, "log".into())));
        assert_eq!(unpack_target("v1.2.zip", &[f("x", false), f("y", false)], "X", none), Some((false, "v1.2".into())));
        // names Windows reserves: the fallback, or the new-folder way for a top folder so named
        assert_eq!(unpack_target("con.zip", &[f("x", false), f("y", false)], "Unpacked", none), Some((false, "Unpacked".into())));
        assert_eq!(unpack_target("nul.tar.gz", &[f("x", false), f("y", false)], "Unpacked", none), Some((false, "Unpacked".into())));
        assert_eq!(unpack_target("box.zip", &[f("aux", true)], "X", none), Some((false, "box".into())));
        // nothing inside
        assert_eq!(unpack_target("empty.zip", &[], "X", none), None);
    }

    #[test]
    fn archive_kinds() {
        let (fz, stream) = (SFGAO_FOLDER.0 | SFGAO_STREAM.0, SFGAO_STREAM.0);
        for p in [r"C:\a\b.zip", r"C:\a\B.ZIP", r"C:\a\c.7z", r"C:\a\d.rar", r"C:\a\e.tar.gz", r"C:\a\f.cab", r"C:\a\g.tgz", r"C:\a\h.zst"] {
            assert!(archive_name(p) && is_archive(p, fz), "{p}");
            assert!(!is_archive(p, stream) && !is_archive(p, SFGAO_FOLDER.0), "{p}: a plain file or folder by that name");
        }
        // saved searches and libraries open as folders too, never unpacked; nor a name that is only ".zip"
        for p in [r"C:\a\x.search-ms", r"C:\a\y.library-ms", r"C:\a\.zip", r"C:\a.zip\notes.txt", r"C:\a\zip", r"C:\a\b.docx"] {
            assert!(!is_archive(p, fz), "{p}");
        }
        assert!(is_unpack_pick(ID_UNPACK_TO) && is_unpack_pick(ID_UNPACK_TO + MAXP - 1) && !is_unpack_pick(ID_UNPACK_TO + MAXP) && !is_unpack_pick(ID_UNPACK_TO - 1));
    }

    #[test]
    fn unpack_texts() {
        let c = |names: &[&str], skipped, empty, failed, aborted| Unpacked { names: names.iter().map(|s| s.to_string()).collect(), skipped, empty, failed, aborted, ..Default::default() };
        assert_eq!(unpack_text(true, &c(&["사진 모음", "문서"], 0, 0, 0, false)), ("압축 파일 2개를 풀었습니다 → 사진 모음, 문서".into(), false));
        assert_eq!(unpack_text(false, &c(&["a"], 2, 0, 0, false)), ("Unpacked 1 archive → a · 2 not archives, skipped".into(), false));
        assert_eq!(unpack_text(false, &c(&["a", "b", "c", "d"], 0, 0, 0, false)).0, "Unpacked 4 archives → a, b, c, …");
        assert_eq!(unpack_text(true, &c(&[], 0, 1, 1, false)), ("압축을 풀지 않았습니다 · 빈 압축 파일 1개 · 열 수 없는 압축 파일 1개".into(), true));
        assert!(unpack_text(false, &c(&["a"], 0, 0, 0, true)).1);
        let mut mac = Unpacked { names: vec!["자료".into()], notes: vec![[true, false, true, true]], ..Default::default() };
        let said = "압축 파일 1개를 풀었습니다 → 자료 · 이름을 바로잡은 ZIP 1개 · 맥 전용 __MACOSX 폴더는 뺌 · 풀어진 이름은 푼 폴더에서 Ctrl+M, 0으로 고치기";
        assert_eq!(unpack_text(true, &mac), (said.into(), false));
        // a ZIP whose folder stayed empty (its password not given) takes its own notes along, no other's
        mac.names.insert(0, "b".into());
        mac.notes.insert(0, [true, true, false, false]);
        mac.take_back("b");
        assert_eq!(unpack_text(true, &mac), (said.replace(" · 이름을", " · 열 수 없는 압축 파일 1개 · 이름을"), true));
        mac.take_back("자료");
        assert_eq!(unpack_text(true, &mac), ("압축을 풀지 않았습니다 · 열 수 없는 압축 파일 2개".into(), true));
        let bad = Unpacked { names: vec!["a".into()], notes: vec![[false, true, false, false]], ..Default::default() };
        assert_eq!(unpack_text(false, &bad), ("Unpacked 1 archive → a · ZIPs whose names may be garbled: 1".into(), true));
        // one whose list broke off: a warning, alone or beside one that went well
        let cut = |names: &[&str], cut| Unpacked { cut, ..c(names, 0, 0, 0, false) };
        assert_eq!(unpack_text(true, &cut(&["a"], 1)), ("압축 파일 1개를 풀었습니다 → a · 끝까지 읽지 못해 풀지 않은 압축 파일 1개".into(), true));
        assert_eq!(unpack_text(false, &cut(&["a"], 1)), ("Unpacked 1 archive → a · 1 couldn't be read to the end, not unpacked".into(), true));
        assert_eq!(unpack_text(true, &cut(&[], 2)), ("압축을 풀지 않았습니다 · 끝까지 읽지 못해 풀지 않은 압축 파일 2개".into(), true));
        assert_eq!(unpack_text(false, &cut(&[], 2)), ("Nothing unpacked · 2 couldn't be read to the end, not unpacked".into(), true));
    }

    #[test]
    fn list_broken_off() {
        // items 1..=good, then `end`; never asked again after it
        let go = |good: i32, end: Result<Option<i32>>| {
            let (mut k, mut end) = (0, Some(end));
            read_all(|| {
                k += 1;
                if k <= good { Ok(Some(k)) } else { end.take().unwrap() }
            })
            .map_err(|e| e.code())
        };
        assert_eq!(go(2, Ok(None)), Ok(vec![1, 2]));
        assert_eq!(go(0, Ok(None)), Ok(vec![]));
        for end in [ERROR_NO_MORE_FILES, ERROR_NO_MORE_ITEMS] {
            assert_eq!(go(2, Err(end.to_hresult().into())), Ok(vec![1, 2]));
        }
        let gone = ERROR_NETNAME_DELETED.to_hresult();
        assert_eq!(go(0, Err(gone.into())), Err(gone));
        assert_eq!(go(2, Err(gone.into())), Err(gone));
    }

    #[test]
    fn mac_folder_left_out() {
        let f = |n: &str, d: bool| (n.to_string(), d);
        let go = |mut tops: Vec<(String, bool)>| {
            if let Some(k) = mac_extra(&tops) {
                tops.remove(k);
            }
            unpack_target("x.zip", &tops, "X", |_| false).unwrap()
        };
        assert_eq!(go(vec![f("자료", true), f("__MACOSX", true)]), (true, "자료".into()));
        assert_eq!(go(vec![f("__MACOSX", true), f("a.txt", false)]), (false, "x".into()));
        // all there is, a file of that name, another case: kept
        assert_eq!(go(vec![f("__MACOSX", true)]), (true, "__MACOSX".into()));
        assert_eq!(go(vec![f("a", true), f("__MACOSX", false)]), (false, "x".into()));
        assert_eq!(go(vec![f("a", true), f("__macosx", true)]), (false, "x".into()));
    }

    // Which ZIPs get their names marked, and that only the flags change, in the copy alone.
    #[test]
    fn unmarked_names() {
        let (ko, cp949, two) = ("보고서.txt".as_bytes(), &[0xC7, 0xD1, b'.', b't'][..], "café.txt".as_bytes());
        let zip = |names: &[(&[u8], u16)]| crate::tests::zip_bytes(&names.iter().map(|&(n, flags)| (n, &b"hello"[..], false, flags)).collect::<Vec<_>>());
        let find = |z: &[u8]| {
            let mut c = std::io::Cursor::new(z);
            let es = zip_entries(&mut c).unwrap();
            unmarked_utf8(&mut c, &es)
        };
        let cases: [(&str, &[(&[u8], u16)], Option<usize>); 8] = [
            ("UTF-8, not marked", &[(ko, 0)], Some(1)),
            ("with a 2-byte one and ASCII", &[(b"a.txt", 0), (two, 0), (ko, 0)], Some(2)),
            ("one of two marked", &[(ko, 0x800), (ko, 0)], Some(1)),
            ("CP949", &[(cp949, 0)], None),
            ("CP949 and UTF-8", &[(ko, 0), (cp949, 0)], None),
            ("marked", &[(ko, 0x800)], None),
            ("ASCII", &[(b"a.txt", 0)], None),
            ("2-byte characters only", &[(two, 0)], None),
        ];
        for (what, names, want) in cases {
            assert_eq!(find(&zip(names)).map(|f| f.1.len()), want.map(|n| n * 2), "{what}");
        }
        let z = zip(&[(b"a.txt", 0), (ko, 0)]);
        let (name, at) = find(&z).unwrap();
        assert_eq!(name, "보고서.txt");
        // a local header that isn't one, or holds another name or length
        let local = at[1] as usize - 6;
        for p in [local, local + 30, local + 26] {
            let mut bad = z.clone();
            bad[p] ^= 1;
            assert_eq!(find(&bad), None, "byte {p}");
        }

        let root = std::env::temp_dir().join(format!("grids_unmarked_{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("맥.zip");
        std::fs::write(&path, &z).unwrap();
        let read_only = |on: bool| {
            let mut p = std::fs::metadata(&path).unwrap().permissions();
            p.set_readonly(on);
            std::fs::set_permissions(&path, p).unwrap();
        };
        read_only(true);
        let m = marked_copy(&path.to_string_lossy(), &at).unwrap();
        let (dir, named, got) = (m.dir.clone(), m.zip.ends_with("맥.zip"), std::fs::read(&m.zip).unwrap());
        drop(m);
        let (gone, kept) = (!dir.exists(), std::fs::read(&path).unwrap());
        read_only(false);
        _ = std::fs::remove_dir_all(&root);
        assert!(named && gone && kept == z);
        let mut want = z.clone();
        at.iter().for_each(|&p| want[p as usize + 1] |= 8);
        assert_eq!(got, want);
        let mut c = std::io::Cursor::new(&got);
        let es = zip_entries(&mut c).unwrap();
        assert_eq!(es.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["a.txt", "보고서.txt"]);
        assert!(es.iter().all(|e| zip_read(&mut c, e, 100).as_deref() == Some(&b"hello"[..])));
        assert_eq!(find(&got), None);
    }
}
