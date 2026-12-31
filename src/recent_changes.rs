use crate::*;
use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;

// ---------- ⇄ menu: the files changed last, here and in subfolders ----------
// "Which subfolder was yesterday's file in?", "what changed in this team folder today?": without this every
// subfolder has to be opened and sorted by date. unsynced.rs' walk (listings only, no file opened or downloaded) on a
// worker thread, by the date modified. Like Everything's dm:today newest first, an IDE's Recently Changed Files.

pub(crate) const ID_CHANGED: usize = 1201; // ⇄ menu (1200 is ID_TOUCH_DIRS)
pub(crate) const WM_CHANGED: u32 = WM_APP + 86; // to main from the worker: wParam = request id, lParam = files so far; the result stays in CHANGED

const SKIP_DIRS: [&str; 2] = [".git", "node_modules"]; // tools' own files would fill the list
const DAY: u64 = 864_000_000_000; // in FILETIME's 100 ns

#[derive(Debug)]
struct Changed {
    path: PathBuf,
    size: u64,
    when: u64, // last written, a UTC FILETIME
}

#[derive(Debug, Default)]
struct Recent {
    newest: Vec<Changed>, // last changed first, at most UNSYNCED_SHOWN
    files: usize,         // all that were looked at
    walk: CloudWalk,
}

struct ChangedJob {
    id: usize,
    src: usize,
    dir: String,
    busy: bool,
    got: Option<Recent>,
}

// The newest request only, as conflicts.rs' CLASH. A stop takes the next id too: the walk under that one ends.
static CHANGED: Mutex<ChangedJob> = Mutex::new(ChangedJob { id: 0, src: 0, dir: String::new(), busy: false, got: None });

fn changed_job() -> std::sync::MutexGuard<'static, ChangedJob> {
    CHANGED.lock().unwrap_or_else(|e| e.into_inner())
}

// Hidden files too: a pane that doesn't show them couldn't select one. Dates over a day ahead are wrong clocks.
fn changed_ok(f: &Listed, now: u64) -> bool {
    let junk = [".DS_Store", "Thumbs.db"].iter().any(|j| f.name.eq_ignore_ascii_case(j));
    f.attr & 0x2 == 0 && !junk && !up_skip(&f.name, f.attr) && f.when <= now + DAY
}

fn changed_look_text(files: usize, ko: bool) -> String {
    let n = group_digits(files as u64);
    if ko {
        format!("최근에 바뀐 파일을 찾는 중… {n}개 확인 · Ctrl+M, $로 중지")
    } else {
        format!("Looking for recently changed files… {n} checked · Ctrl+M, $ stops it")
    }
}

fn changed_title(r: &Recent, dir: &str, ko: bool) -> String {
    let (name, gaps, shown) = (mid_cut(dir_name(dir), 40), clash_gaps(&r.walk, ko), r.newest.len());
    let all = group_digits(r.files as u64);
    match (r.files > shown, ko) {
        (true, true) => format!("{name}에서 최근에 바뀐 파일 (모두 {all}개 중 최신 {shown}개){gaps}"),
        (true, false) => format!("Recently changed in {name} (newest {shown} of {all} files){gaps}"),
        (false, true) => format!("{name}에서 최근에 바뀐 파일 {shown}개{gaps}"),
        (false, false) => format!("Recently changed in {name}: {shown} file{}{gaps}", if shown == 1 { "" } else { "s" }),
    }
}

// "sub\report.xlsx · 3 min ago · 2.1 MB"; a '&' stays a letter.
fn changed_row(c: &Changed, dir: &str, now: u64, ko: bool) -> String {
    let rel = c.path.strip_prefix(dir).unwrap_or(&c.path).to_string_lossy().replace('/', "\\");
    format!("{} · {} · {}", mid_cut(&rel, 80), ago_text(minutes(now, c.when), ko), human(c.size)).replace('&', "&&")
}

fn changed_none_text(dir: &str, w: &CloudWalk, ko: bool) -> String {
    let (name, gaps) = (dir_name(dir), clash_gaps(w, ko));
    if ko { format!("{name}: 하위 폴더까지 보여 줄 파일이 없음{gaps}") } else { format!("{name}: no files to show, subfolders included{gaps}") }
}

// As up_later_text: the pane moved on meanwhile.
fn changed_later_text(dir: &str, ko: bool) -> String {
    let name = dir_name(dir);
    if ko { format!("{name}에서 최근에 바뀐 파일을 찾음 · Ctrl+M, $로 보기") } else { format!("Found the recently changed files in {name} · Ctrl+M, $ lists them") }
}

// Live for a folder on a drive or share; while it looks, the same row stops it.
pub(crate) unsafe fn changed_menu(menu: HMENU, here: &str) {
    let (flags, label) = match changed_job().busy {
        true => (MF_STRING, M_CHANGED_STOP),
        false if disk_folder(here) => (MF_STRING, M_CHANGED),
        false => (MF_STRING | MF_GRAYED, M_CHANGED),
    };
    _ = AppendMenuW(menu, flags, ID_CHANGED, &HSTRING::from(tr2(label)));
}

// up_api's state where this Windows has none: up_dir still goes by the attributes and the reparse tag.
pub(crate) unsafe extern "system" fn no_state(_: *const WIN32_FIND_DATAW) -> u32 {
    0
}

// Picked from the ⇄ menu: the folder the pane shows now, walked on a worker thread (or stops the walk going on).
pub(crate) unsafe fn changed_pick(src: usize) {
    let (dir, main) = app(|a| (a.s.paths[src].clone(), a.main.0 as isize));
    let id = {
        let mut j = changed_job();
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
        return set_note(tr("Stopped looking for recently changed files", "최근에 바뀐 파일 찾기를 멈춤").into());
    };
    set_note(changed_look_text(0, KO.load(Ordering::Relaxed)));
    // left detached, as unsynced_pick's: it only reads
    let job = std::thread::Builder::new().spawn(move || {
        let post = |files: usize| _ = PostMessageW(Some(HWND(main as _)), WM_CHANGED, WPARAM(id), LPARAM(files as isize));
        let state = up_api().map_or(no_state as StateFn, |(_, state)| state);
        let mut said = Instant::now();
        let r = changed_walk(&dir, now_ft(), UNSYNCED_CAP, state, || changed_job().id == id, |files| {
            if said.elapsed() >= Duration::from_secs(1) {
                said = Instant::now();
                post(files);
            }
        });
        let mut j = changed_job();
        if j.id == id {
            (j.busy, j.got) = (false, Some(r));
            drop(j);
            post(0);
        }
    });
    if job.is_err() {
        changed_job().busy = false;
        _ = MessageBeep(MB_ICONWARNING);
    }
}

// `on`: false once stopped, no folder is entered from then on. `seen` gets the files looked at after each folder.
unsafe fn changed_walk(top: &str, now: u64, cap: usize, state: StateFn, on: impl Fn() -> bool, mut seen: impl FnMut(usize)) -> Recent {
    let (mut newest, mut files) = (Vec::new(), 0);
    let enter = |d: &Path| on() && !d.file_name().is_some_and(|n| SKIP_DIRS.iter().any(|s| n.eq_ignore_ascii_case(s)));
    let walk = cloud_walk(top, cap, state, enter, |dir, list| {
        let had = newest.len();
        newest.extend(list.iter().filter(|f| changed_ok(f, now)).map(|f| Changed { path: dir.join(&f.name), size: f.size, when: f.when }));
        files += newest.len() - had;
        newest.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| a.path.cmp(&b.path)));
        newest.truncate(UNSYNCED_SHOWN);
        seen(files);
    });
    Recent { newest, files, walk }
}

// WM_CHANGED: how far the walk is, or its result. The list pops up on the same terms as conflicts_msg's.
pub(crate) unsafe fn changed_msg(id: usize, files: usize) {
    let ko = KO.load(Ordering::Relaxed);
    let (src, dir, busy, got) = {
        let mut j = changed_job();
        if j.id != id {
            return;
        }
        (j.src, j.dir.clone(), j.busy, j.got.take())
    };
    let Some(r) = got else {
        if busy {
            set_progress_note(changed_look_text(files, ko));
        }
        return;
    };
    if r.newest.is_empty() {
        let text = changed_none_text(&dir, &r.walk, ko);
        return if clash_gaps(&r.walk, ko).is_empty() { set_note(text) } else { warn(text) };
    }
    let main = app(|a| a.main);
    let pane = app(|a| a.panes[src].as_ref().map(|p| p.hwnd).filter(|_| same_dir(&a.s.paths[src], &dir) && !a.sizing));
    let (enabled, menu, _) = hold_state(main);
    let Some(h) = pane.filter(|_| GetForegroundWindow() == main && enabled && !menu) else {
        return set_note(changed_later_text(&dir, ko));
    };
    let title = changed_title(&r, &dir, ko);
    set_note(title.clone()); // over "Looking for …"
    let now = now_ft();
    let name = |c: &Changed| c.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let pick = cloud_files_menu(h, src, &title.replace('&', "&&"), r.newest.iter().map(|c| (name(c), changed_row(c, &dir, now, ko))));
    if let Some(c) = pick.and_then(|k| r.newest.get(k)) {
        if let Some(to) = c.path.parent() {
            show_in_pane(src, to.to_string_lossy().into_owned(), Some(name(c)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = DAY / 1440;

    #[test]
    fn changed_texts() {
        let dir = r"C:\Work\R&D";
        let now = 10 * DAY;
        let c = |when: u64| Changed { path: PathBuf::from(format!(r"{dir}\a&b.xlsx")), size: 2048, when };
        assert_eq!(changed_row(&c(now - 3 * MIN), dir, now, true).rsplit('\\').next().unwrap(), "a&&b.xlsx · 3분 전 · 2.0 KB");
        assert!(changed_row(&c(now - 2 * DAY), dir, now, false).ends_with(" · 2 d ago · 2.0 KB"));
        assert!(changed_row(&c(now + MIN), dir, now, true).contains(" · 방금 · ")); // a clock a little ahead
        let r = |n: usize, files: usize, walk: CloudWalk| Recent { newest: (0..n).map(|_| c(now)).collect(), files, walk };
        assert_eq!(changed_title(&r(20, 3412, CloudWalk::default()), dir, true), "R&D에서 최근에 바뀐 파일 (모두 3,412개 중 최신 20개)");
        assert_eq!(changed_title(&r(20, 3412, CloudWalk::default()), dir, false), "Recently changed in R&D (newest 20 of 3,412 files)");
        assert_eq!(changed_title(&r(1, 1, CloudWalk::default()), dir, false), "Recently changed in R&D: 1 file");
        let gaps = || CloudWalk { unread: 1, unlisted: 2, partial: true };
        assert_eq!(changed_title(&r(2, 2, gaps()), dir, true), "R&D에서 최근에 바뀐 파일 2개 · 앞 200,000개 항목만 확인 · 못 읽은 폴더 1개 · 이 PC에 목록이 없는 폴더 2개는 안 봄");
        assert_eq!(changed_none_text(dir, &CloudWalk::default(), false), "R&D: no files to show, subfolders included");
        assert!(changed_none_text(dir, &gaps(), true).ends_with("안 봄"));
        // the key they name is the menu item's own
        for ko in [false, true] {
            for text in [changed_look_text(12345, ko), changed_later_text(dir, ko)] {
                assert!(text.contains("Ctrl+M, $"), "{text}");
            }
            for l in [M_CHANGED, M_CHANGED_STOP] {
                assert!((if ko { l.1 } else { l.0 }).contains("(&$)"), "{l:?}");
            }
        }
        assert!(changed_look_text(12345, true).contains("12,345개"));
    }

    #[test]
    fn changed_real_files() {
        let base = std::env::temp_dir().join(format!("grids-changed-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&base);
        let top = base.join("top");
        for d in [r"top\sub\deep", r"top\.git", r"top\Node_Modules", "other"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        // `min` minutes old; below 0: ahead of now
        let put = |f: &str, min: i64| {
            let path = base.join(f);
            std::fs::write(&path, b"hello").unwrap();
            let gap = Duration::from_secs(min.unsigned_abs() * 60);
            let t = std::time::SystemTime::now();
            let t = if min < 0 { t + gap } else { t - gap };
            std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(t).unwrap();
        };
        put(r"top\sub\deep\newest.txt", 1);
        put(r"top\soon.txt", -60); // within a day ahead: a clock a little off
        for k in 0..25 {
            put(&format!(r"top\sub\f{k:02}.txt"), 10 + k);
        }
        for f in [r"top\~$a.docx", r"top\a.tmp", r"top\desktop.ini", r"top\.DS_Store", r"top\thumbs.db", r"top\.git\index", r"top\Node_Modules\x.js", r"other\far.txt"] {
            put(f, 0);
        }
        put(r"top\ahead.txt", -3 * 1440);
        let link = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(top.join("link")).arg(base.join("other")).output();
        println!("junction {:?}", link.map(|o| o.status));
        let mut seen = 0;
        let (r, cut, stopped, inside) = unsafe {
            let at = |p: &Path, cap: usize, on: bool| changed_walk(&p.to_string_lossy(), now_ft(), cap, no_state, || on, |_| {});
            let r = changed_walk(&top.to_string_lossy(), now_ft(), UNSYNCED_CAP, no_state, || true, |n| seen = n);
            (r, at(&top, 1, true), at(&top, UNSYNCED_CAP, false), at(&top.join("Node_Modules"), UNSYNCED_CAP, true))
        };
        _ = std::fs::remove_dir_all(&base);
        let got: Vec<String> = r.newest.iter().map(|c| c.path.strip_prefix(&top).unwrap().to_string_lossy().into_owned()).collect();
        let mut want = vec!["soon.txt".to_string(), r"sub\deep\newest.txt".to_string()];
        want.extend((0..18).map(|k| format!(r"sub\f{k:02}.txt")));
        assert_eq!(got, want);
        assert_eq!((r.files, seen), (27, 27)); // counted past the 20 shown
        assert_eq!((r.walk.unread, r.walk.unlisted, r.walk.partial), (0, 0, false), "{:?}", r.walk);
        assert!(cut.walk.partial);
        assert_eq!(stopped.files, 1, "{stopped:?}"); // the top folder only
        assert_eq!(inside.files, 1, "{inside:?}"); // opened by hand, it is looked through
    }
}
