use crate::*;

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

#[derive(Default)]
pub(crate) struct Unpacked {
    names: Vec<String>, // the folders made or copied, in order
    skipped: usize,     // not archives
    empty: usize,       // nothing inside
    failed: usize,      // couldn't be opened
    aborted: bool,      // something skipped or cancelled in the copy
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
    for (k, en, kr) in [
        (c.skipped, "{k} not archives, skipped", "압축 파일이 아닌 {k}개는 건너뜀"),
        (c.empty, "{k} empty", "빈 압축 파일 {k}개"),
        (c.failed, "{k} couldn't be opened", "열 수 없는 압축 파일 {k}개"),
    ] {
        if k > 0 {
            s += " · ";
            s += &if ko { kr } else { en }.replace("{k}", &k.to_string());
        }
    }
    (s, n == 0 || c.failed > 0 || c.empty > 0 || c.aborted)
}

// Alt+F9 in a file list: the pane's whole selection into its own folder.
pub(crate) unsafe fn unpack_key(i: usize) {
    let arr = view_of::<IFolderView2>(i).and_then(|fv| fv.GetSelection(false).ok());
    let count = arr.as_ref().and_then(|a| a.GetCount().ok()).unwrap_or(0);
    let picked = collect_all(count, |k| unsafe { arr.as_ref()?.GetItemAt(k).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok().map(|p| pwstr(p)) });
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
    let turn = queue_key(&archives, &dst, false).map(Turn::take);
    let waits = turn_waits(turn.as_ref());
    let job = std::thread::Builder::new().spawn(move || {
        let _busy = busy;
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        // CopyRun and the turn let go before a failure's message box, as queue_copy's: an unanswered box must not
        // hold up the next copy to this disk or keep sleep off
        let (res, start) = {
            let _run = CopyRun::new();
            let _turn = turn;
            if let Some(t) = &_turn {
                t.wait();
            }
            let start = Instant::now();
            (unpack_work(&archives, &dst, &fallback), start)
        };
        match res {
            Ok(mut c) => {
                c.skipped += skipped;
                let (text, warn) = unpack_text(ko, &c);
                *UNPACK_DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some((text, start.elapsed(), warn));
                _ = PostMessageW(Some(HWND(main as _)), WM_COPY_DONE, WPARAM(0), LPARAM(0));
            }
            Err(e) if e.code() == COPYENGINE_E_USER_CANCELLED || e.code() == ERROR_CANCELLED.to_hresult() => {}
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

// Worker thread: every archive's items queued on one undoable shell copy (FOF_RENAMEONCOLLISION: nothing in `dst`
// is ever replaced or merged), the new folders made first; one left empty (failed, cancelled, a password not
// given) is removed again (remove_dir only takes an empty folder).
unsafe fn unpack_work(archives: &[String], dst: &str, fallback: &str) -> Result<Unpacked> {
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
        let Ok(list) = item.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else {
            c.failed += 1;
            continue;
        };
        let (mut kids, mut tops) = (Vec::new(), Vec::new());
        loop {
            let (mut one, mut n) = ([None], 0u32);
            if list.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            let Some(it) = one[0].take() else { break };
            let name = it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).map(|p| pwstr(p)).unwrap_or_default();
            let folder = real_folder(it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).map_or(0, |f| f.0));
            kids.push(it);
            tops.push((name, folder));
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
    }
    // nothing queued: no copy at all (nothing to undo either); nor after a queueing failure
    let res = res.and_then(|_| if c.names.is_empty() { Ok(()) } else { op.PerformOperations() });
    for d in &made {
        if std::fs::remove_dir(d).is_ok() {
            let wide = HSTRING::from(d.as_str());
            SHChangeNotify(SHCNE_RMDIR, SHCNF_PATHW, Some(wide.as_ptr() as _), None);
            let name = short_name(d);
            c.names.retain(|n| *n != name);
            c.failed += 1;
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
        let c = |names: &[&str], skipped, empty, failed, aborted| Unpacked { names: names.iter().map(|s| s.to_string()).collect(), skipped, empty, failed, aborted };
        assert_eq!(unpack_text(true, &c(&["사진 모음", "문서"], 0, 0, 0, false)), ("압축 파일 2개를 풀었습니다 → 사진 모음, 문서".into(), false));
        assert_eq!(unpack_text(false, &c(&["a"], 2, 0, 0, false)), ("Unpacked 1 archive → a · 2 not archives, skipped".into(), false));
        assert_eq!(unpack_text(false, &c(&["a", "b", "c", "d"], 0, 0, 0, false)).0, "Unpacked 4 archives → a, b, c, …");
        assert_eq!(unpack_text(true, &c(&[], 0, 1, 1, false)), ("압축을 풀지 않았습니다 · 빈 압축 파일 1개 · 열 수 없는 압축 파일 1개".into(), true));
        assert!(unpack_text(false, &c(&["a"], 0, 0, 0, true)).1);
    }
}
