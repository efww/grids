use crate::*;

// ---------- ⇄ menu: files whose path is too long, here and in subfolders ----------
// Many programs can't open a path past Windows' classic limit, and copying, unpacking or backing it up fails with "file
// name too long" without a word on which files are next. recent_changes.rs' walk (listings only, on a worker thread) by
// the length of the path as the pane has it, the longest first. Like TreeSize's long path search, Path Length Checker.

pub(crate) const ID_LONGPATH: usize = 1206; // ⇄ menu (1205 is ID_MERGE)
pub(crate) const WM_LONGPATH: u32 = WM_APP + 93; // to main from the worker: wParam = request id, lParam = files so far; the result stays in LONG

// In UTF-16 units, without the closing 0.
pub(crate) const PATH_LIMIT: usize = 259; // MAX_PATH - 1
pub(crate) const XLS_LIMIT: usize = 218; // Excel's own, for a workbook with its folder
const DIR_LIMIT: usize = 247; // a folder Windows' classic calls still make; the pane goes no deeper

// One folder's longest.
#[derive(Debug)]
struct LongRow {
    path: PathBuf,
    len: usize,
    limit: usize, // the one it is over
    more: usize,  // others too long in the same folder
}

#[derive(Debug, Default)]
struct LongScan {
    rows: Vec<LongRow>, // longest first, at most UNSYNCED_SHOWN
    files: usize,       // all that are too long
    folders: usize,     // that they are in
    walk: CloudWalk,
}

struct LongJob {
    id: usize,
    src: usize,
    dir: String,
    busy: bool,
    got: Option<LongScan>,
}

// The newest request only, as recent_changes.rs' CHANGED. A stop takes the next id too: the walk under that one ends.
static LONG: Mutex<LongJob> = Mutex::new(LongJob { id: 0, src: 0, dir: String::new(), busy: false, got: None });

fn long_job() -> std::sync::MutexGuard<'static, LongJob> {
    LONG.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn path_len(p: &Path) -> usize {
    p.to_string_lossy().encode_utf16().count()
}

// The limit a file with a path of `len` is over.
fn over_limit(p: &Path, len: usize) -> Option<usize> {
    let xls = || p.extension().is_some_and(|x| ["xls", "xlsx", "xlsm", "xlsb"].iter().any(|e| x.eq_ignore_ascii_case(e)));
    if len > PATH_LIMIT {
        Some(PATH_LIMIT)
    } else {
        (len > XLS_LIMIT && xls()).then_some(XLS_LIMIT)
    }
}

// Where to shorten it: the file's folder and the file; where that folder is too deep for the pane to go to, the deepest
// one above that isn't and the folder in it on the way to the file. Never above `top`, which the pane shows already.
fn long_spot(top: &Path, file: &Path) -> (PathBuf, String) {
    let mut at = file;
    while let Some(up) = at.parent() {
        if up == top || path_len(up) <= DIR_LIMIT {
            return (up.to_path_buf(), at.file_name().unwrap_or_default().to_string_lossy().into_owned());
        }
        at = up;
    }
    (top.to_path_buf(), String::new())
}

fn long_look_text(files: usize, ko: bool) -> String {
    let n = group_digits(files as u64);
    if ko {
        format!("경로가 너무 긴 파일을 찾는 중… {n}개 확인 · Ctrl+M, <로 중지")
    } else {
        format!("Looking for files whose path is too long… {n} checked · Ctrl+M, < stops it")
    }
}

fn long_title(s: &LongScan, dir: &str, ko: bool) -> String {
    let (name, gaps, shown) = (mid_cut(dir_name(dir), 40), clash_gaps(&s.walk, ko), s.rows.len());
    let (n, folders) = (group_digits(s.files as u64), group_digits(s.folders as u64));
    let part = match (s.folders > shown, ko) {
        (false, _) => String::new(),
        (true, true) => format!(" (폴더 {folders}곳 중 가장 긴 {shown}곳)"),
        (true, false) => format!(" (the longest {shown} of {folders} folders)"),
    };
    if ko {
        format!("{name}에서 경로가 너무 긴 파일 {n}개{part}{gaps}")
    } else {
        format!("Path too long in {name}: {n} file{}{part}{gaps}", if s.files == 1 { "" } else { "s" })
    }
}

// "sub\sales.xlsx · 243 characters · over Excel's 218 · 3 more here"; a '&' stays a letter.
fn long_row(r: &LongRow, dir: &str, ko: bool) -> String {
    let rel = r.path.strip_prefix(dir).unwrap_or(&r.path).to_string_lossy().replace('/', "\\");
    let (rel, len, limit) = (mid_cut(&rel, 80), r.len, r.limit);
    let mut s = match (limit == XLS_LIMIT, ko) {
        (true, true) => format!("{rel} · {len}자 · 엑셀 한도 {limit}자 넘음"),
        (true, false) => format!("{rel} · {len} characters · over Excel's {limit}"),
        (false, true) => format!("{rel} · {len}자 · 한도 {limit}자 넘음"),
        (false, false) => format!("{rel} · {len} characters · over {limit}"),
    };
    if r.more > 0 {
        s += &if ko { format!(" · 이 폴더에 외 {}개", r.more) } else { format!(" · {} more here", r.more) };
    }
    s.replace('&', "&&")
}

fn long_none_text(dir: &str, w: &CloudWalk, ko: bool) -> String {
    let (name, gaps) = (dir_name(dir), clash_gaps(w, ko));
    if ko { format!("{name}: 경로가 너무 긴 파일이 없음{gaps}") } else { format!("{name}: no files whose path is too long{gaps}") }
}

// As changed_later_text: the pane moved on meanwhile.
fn long_later_text(dir: &str, files: usize, ko: bool) -> String {
    let (name, n) = (dir_name(dir), group_digits(files as u64));
    if ko { format!("{name}에서 경로가 너무 긴 파일 {n}개를 찾음 · Ctrl+M, <로 보기") } else { format!("Path too long in {name}: {n} found · Ctrl+M, < lists them") }
}

// Once the pane is there. With the file's name: a hidden or very deep one can't be selected.
fn long_tip(r: &LongRow, ko: bool) -> String {
    let (name, len) = (mid_cut(&r.path.file_name().unwrap_or_default().to_string_lossy(), 40), r.len);
    if ko {
        format!("{name} · 경로 {len}자 · 이 항목이나 위쪽 폴더 이름을 줄이면 됩니다 (F2)")
    } else {
        format!("{name} · {len} characters · shorten its name or a folder's above it (F2)")
    }
}

// Live for a folder on a drive or share; while it looks, the same row stops it.
pub(crate) unsafe fn long_menu(menu: HMENU, here: &str) {
    let (flags, label) = match long_job().busy {
        true => (MF_STRING, M_LONGPATH_STOP),
        false if disk_folder(here) => (MF_STRING, M_LONGPATH),
        false => (MF_STRING | MF_GRAYED, M_LONGPATH),
    };
    _ = AppendMenuW(menu, flags, ID_LONGPATH, &HSTRING::from(tr2(label)));
}

// Picked from the ⇄ menu: the folder the pane shows now, walked on a worker thread (or stops the walk going on).
pub(crate) unsafe fn long_pick(src: usize) {
    let (dir, main) = app(|a| (a.s.paths[src].clone(), a.main.0 as isize));
    let id = {
        let mut j = long_job();
        if !j.busy && !disk_folder(&dir) {
            _ = MessageBeep(MB_ICONWARNING);
            return;
        }
        j.id += 1;
        j.busy = !j.busy;
        (j.src, j.dir, j.got) = (src, dir.clone(), None);
        j.busy.then_some(j.id)
    };
    let Some(id) = id else {
        return set_note(tr("Stopped looking for files whose path is too long", "경로가 너무 긴 파일 찾기를 멈춤").into());
    };
    set_note(long_look_text(0, KO.load(Ordering::Relaxed)));
    // left detached, as changed_pick's: it only reads
    let job = std::thread::Builder::new().spawn(move || {
        let post = |files: usize| _ = PostMessageW(Some(HWND(main as _)), WM_LONGPATH, WPARAM(id), LPARAM(files as isize));
        let state = up_api().map_or(no_state as StateFn, |(_, state)| state);
        let mut said = Instant::now();
        let s = long_walk(&dir, UNSYNCED_CAP, state, || long_job().id == id, |files| {
            if said.elapsed() >= Duration::from_secs(1) {
                said = Instant::now();
                post(files);
            }
        });
        let mut j = long_job();
        if j.id == id {
            (j.busy, j.got) = (false, Some(s));
            drop(j);
            post(0);
        }
    });
    if job.is_err() {
        long_job().busy = false;
        _ = MessageBeep(MB_ICONWARNING);
    }
}

// Hidden files and node_modules too: copies and backups fail on them as well. `on` and `seen` as changed_walk's.
unsafe fn long_walk(top: &str, cap: usize, state: StateFn, on: impl Fn() -> bool, mut seen: impl FnMut(usize)) -> LongScan {
    let (mut s, mut looked) = (LongScan::default(), 0);
    let by_len = |a: &LongRow, b: &LongRow| b.len.cmp(&a.len).then_with(|| a.path.cmp(&b.path));
    let walk = cloud_walk(top, cap, state, |_| on(), |dir, list| {
        let long = list.iter().filter_map(|f| {
            let path = dir.join(&f.name);
            let len = path_len(&path);
            Some(LongRow { limit: over_limit(&path, len)?, path, len, more: 0 })
        });
        let mut long: Vec<LongRow> = long.collect();
        long.sort_by(by_len);
        let n = long.len();
        if let Some(first) = long.into_iter().next() {
            s.files += n;
            s.folders += 1;
            s.rows.push(LongRow { more: n - 1, ..first });
            s.rows.sort_by(by_len);
            s.rows.truncate(UNSYNCED_SHOWN);
        }
        looked += list.len();
        seen(looked);
    });
    LongScan { walk, ..s }
}

// WM_LONGPATH: how far the walk is, or its result. The list pops up on the same terms as changed_msg's.
pub(crate) unsafe fn long_msg(id: usize, files: usize) {
    let ko = KO.load(Ordering::Relaxed);
    let (src, dir, busy, got) = {
        let mut j = long_job();
        if j.id != id {
            return;
        }
        (j.src, j.dir.clone(), j.busy, j.got.take())
    };
    let Some(s) = got else {
        if busy {
            set_progress_note(long_look_text(files, ko));
        }
        return;
    };
    if s.rows.is_empty() {
        let text = long_none_text(&dir, &s.walk, ko);
        return if clash_gaps(&s.walk, ko).is_empty() { set_note(text) } else { warn(text) };
    }
    let main = app(|a| a.main);
    let pane = app(|a| a.panes[src].as_ref().map(|p| p.hwnd).filter(|_| same_dir(&a.s.paths[src], &dir) && !a.sizing));
    let (enabled, menu, _) = hold_state(main);
    let Some(h) = pane.filter(|_| GetForegroundWindow() == main && enabled && !menu) else {
        return set_note(long_later_text(&dir, s.files, ko));
    };
    let title = long_title(&s, &dir, ko);
    set_note(title.clone()); // over "Looking for …"
    let name = |r: &LongRow| r.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let pick = cloud_files_menu(h, src, &title.replace('&', "&&"), s.rows.iter().map(|r| (name(r), long_row(r, &dir, ko))));
    if let Some(r) = pick.and_then(|k| s.rows.get(k)) {
        let (to, item) = long_spot(Path::new(&dir), &r.path);
        if show_in_pane(src, to.to_string_lossy().into_owned(), Some(item)) {
            set_note(long_tip(r, ko));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // `dir`\가가….ext, `len` long in all
    fn file_of(dir: &Path, len: usize, ext: &str) -> PathBuf {
        dir.join(format!("{}.{ext}", "가".repeat(len - path_len(dir) - 2 - ext.len())))
    }

    #[test]
    fn long_limits() {
        let over = |len: usize, ext: &str| {
            let p = file_of(Path::new(r"C:\Work"), len, ext);
            assert_eq!(path_len(&p), len); // a Hangul syllable is one
            over_limit(&p, len)
        };
        assert_eq!((over(259, "hwp"), over(260, "hwp")), (None, Some(259)));
        for ext in ["xls", "xlsx", "XLSM", "Xlsb"] {
            assert_eq!((over(218, ext), over(219, ext), over(260, ext)), (None, Some(218), Some(259)), "{ext}");
        }
        assert_eq!((over(219, "csv"), over(219, "xlsx.txt")), (None, None));
        assert_eq!(path_len(Path::new("😀")), 2); // UTF-16 units, as Windows counts
    }

    #[test]
    fn long_spots() {
        let top = Path::new(r"C:\Work");
        // a folder of 247 is still gone to, one of 248 isn't: the folder above with that one selected
        let dir = |len: usize| top.join("a").join("b".repeat(len - 10));
        assert_eq!(path_len(&dir(247)), 247);
        assert_eq!(long_spot(top, &dir(247).join("long name.txt")), (dir(247), "long name.txt".into()));
        assert_eq!(long_spot(top, &dir(248).join("x.txt")), (top.join("a"), "b".repeat(238)));
        assert_eq!(long_spot(top, &dir(248).join("c").join("d").join("x.txt")), (top.join("a"), "b".repeat(238)));
        // a pane already past it stays where it is
        let deep = dir(255);
        assert_eq!(long_spot(&deep, &deep.join("x.txt")), (deep.clone(), "x.txt".into()));
        assert_eq!(long_spot(&deep, &deep.join("sub").join("x.txt")), (deep.clone(), "sub".into()));
    }

    #[test]
    fn long_texts() {
        let dir = r"C:\Work\R&D";
        let r = |len: usize, limit: usize, more: usize| LongRow { path: PathBuf::from(format!(r"{dir}\sub\a&b.xlsx")), len, limit, more };
        assert_eq!(long_row(&r(243, XLS_LIMIT, 0), dir, true), r"sub\a&&b.xlsx · 243자 · 엑셀 한도 218자 넘음");
        assert_eq!(long_row(&r(285, PATH_LIMIT, 3), dir, true), r"sub\a&&b.xlsx · 285자 · 한도 259자 넘음 · 이 폴더에 외 3개");
        assert_eq!(long_row(&r(243, XLS_LIMIT, 2), dir, false), r"sub\a&&b.xlsx · 243 characters · over Excel's 218 · 2 more here");
        assert_eq!(long_row(&r(285, PATH_LIMIT, 0), dir, false), r"sub\a&&b.xlsx · 285 characters · over 259");
        let s = |rows: usize, files: usize, folders: usize, walk: CloudWalk| LongScan { rows: (0..rows).map(|_| r(285, PATH_LIMIT, 0)).collect(), files, folders, walk };
        assert_eq!(long_title(&s(20, 1234, 34, CloudWalk::default()), dir, true), "R&D에서 경로가 너무 긴 파일 1,234개 (폴더 34곳 중 가장 긴 20곳)");
        assert_eq!(long_title(&s(20, 1234, 34, CloudWalk::default()), dir, false), "Path too long in R&D: 1,234 files (the longest 20 of 34 folders)");
        assert_eq!(long_title(&s(1, 1, 1, CloudWalk::default()), dir, false), "Path too long in R&D: 1 file");
        let gaps = || CloudWalk { unread: 1, ..Default::default() };
        assert_eq!(long_title(&s(1, 3, 1, gaps()), dir, true), "R&D에서 경로가 너무 긴 파일 3개 · 못 읽은 폴더 1개");
        assert_eq!(long_none_text(dir, &CloudWalk::default(), true), "R&D: 경로가 너무 긴 파일이 없음");
        assert_eq!(long_none_text(dir, &gaps(), false), "R&D: no files whose path is too long · 1 folder not read");
        assert_eq!(long_tip(&r(243, XLS_LIMIT, 0), true), "a&b.xlsx · 경로 243자 · 이 항목이나 위쪽 폴더 이름을 줄이면 됩니다 (F2)");
        assert!(long_tip(&r(243, XLS_LIMIT, 0), false).starts_with("a&b.xlsx · 243 characters · shorten"));
        // the key they name is the menu item's own
        for ko in [false, true] {
            for text in [long_look_text(12345, ko), long_later_text(dir, 3, ko)] {
                assert!(text.contains("Ctrl+M, <"), "{text}");
            }
            for l in [M_LONGPATH, M_LONGPATH_STOP] {
                assert!((if ko { l.1 } else { l.0 }).contains("(&<)"), "{l:?}");
            }
        }
    }

    #[test]
    fn long_real_files() {
        let top = std::env::temp_dir().join(format!("grids-long-{}", std::process::id()));
        let full = |p: &Path| PathBuf::from(long_path(&p.to_string_lossy()));
        let verbatim = PathBuf::from(format!(r"\\?\{}", top.display())); // removes what is past 260 too
        _ = std::fs::remove_dir_all(&verbatim);
        let books = top.join("node_modules");
        let deep = top.join("가".repeat(70)).join("나".repeat(70));
        let deeper = deep.join("다".repeat(100)); // past 260 itself
        for d in [&books, &deeper] {
            std::fs::create_dir_all(full(d)).unwrap();
        }
        let (longest, second) = (file_of(&deep, 262, "hwp"), file_of(&deep, 260, "txt"));
        let book = file_of(&books, 219, "XLSX");
        let inside = deeper.join("a.txt");
        for f in [&longest, &second, &book, &inside, &file_of(&deep, 259, "txt"), &file_of(&books, 218, "xlsx"), &top.join("short.txt")] {
            std::fs::write(full(f), b"hello").unwrap();
        }
        let mut seen = 0;
        let (s, cut, stopped) = unsafe {
            let at = |cap: usize, on: bool| long_walk(&top.to_string_lossy(), cap, no_state, || on, |_| {});
            (long_walk(&top.to_string_lossy(), UNSYNCED_CAP, no_state, || true, |n| seen = n), at(1, true), at(UNSYNCED_CAP, false))
        };
        _ = std::fs::remove_dir_all(&verbatim);
        let got: Vec<(&Path, usize, usize, usize)> = s.rows.iter().map(|r| (r.path.as_path(), r.len, r.limit, r.more)).collect();
        // one row a folder, the longest first
        assert_eq!(got, [(inside.as_path(), path_len(&inside), 259, 0), (longest.as_path(), 262, 259, 1), (book.as_path(), 219, 218, 0)]);
        assert_eq!((s.files, s.folders, seen), (4, 3, 7));
        assert_eq!((s.walk.unread, s.walk.partial), (0, false), "{:?}", s.walk);
        assert!(cut.walk.partial);
        assert_eq!(stopped.files, 0, "{stopped:?}"); // the top folder only
    }
}
