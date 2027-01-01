use crate::*;

// ---------- View > Windows integration > Move Grids to my apps folder ----------
// (macOS apps' "Move to Applications folder?", VS Code's per-user install) Grids keeps its settings beside grids.exe,
// so one run from Downloads loses them when that is tidied. It is copied with them to %LOCALAPPDATA%\Programs\Grids,
// closes, and starts again there as after an update; the new one then takes over the Windows entries that ran the old
// one. Nothing of the old folder is changed or deleted, and nothing there already is written over.

const FROM_VAR: &str = "GRIDS_MOVED_FROM"; // the new exe: the grids.exe it was copied from
const FAIL_VAR: &str = "GRIDS_MOVE_FAILED"; // the old exe again: why the new one could not be started

/// Copied beside the exe as they are, when there. Not grids.starting (the new exe would count a failed start), the
/// crash records or an update's old exes.
const KEEP: [&str; 3] = [INI_BAK, USER_KEYS_FILE, DESK_FILE];

/// The copy is in place and Grids is closing: started once the window is gone (restart_moved).
static GO: OnceLock<(PathBuf, Placed)> = OnceLock::new();
static TOLD: OnceLock<Told> = OnceLock::new();

#[derive(Debug, PartialEq)]
enum Told {
    From(String),   // moved here from this exe
    Failed(String), // still here: the copy didn't start
}

/// Why Grids isn't moved now.
#[derive(Clone, Copy, PartialEq, Debug)]
enum MoveNo {
    Here,
    Busy,
    Left,  // a cut-off copy or rename waits to be finished: both folders would hold its record and do it twice
    Taken, // files there already (another Grids' settings, perhaps)
}

fn move_no(from: &Path, to: &Path, busy: bool) -> Option<MoveNo> {
    if same_dir(&from.to_string_lossy(), &to.to_string_lossy()) {
        return Some(MoveNo::Here);
    }
    // before the records: a batch rename under way has its own there, and it isn't cut off
    if busy {
        return Some(MoveNo::Busy);
    }
    let record = |n: &str| n.ends_with(".txt") && (n.starts_with(JOURNAL_PREFIX) || n.starts_with(COPY_JOURNAL));
    if std::fs::read_dir(from).is_ok_and(|d| until_err(d, &mut false).any(|e| record(&e.file_name().to_string_lossy()))) {
        return Some(MoveNo::Left);
    }
    // a folder that can't be looked into counts as taken
    let free = match std::fs::read_dir(to) {
        Ok(mut d) => d.next().is_none(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    (!free).then_some(MoveNo::Taken)
}

fn move_no_text(why: MoveNo) -> &'static str {
    match why {
        MoveNo::Here => tr("Grids already runs from your apps folder", "이미 내 앱 폴더에서 실행 중"),
        MoveNo::Busy => tr("Not moved: a copy, rename, print or other job is still running, try again once it is done", "옮기지 않음: 복사·이름 바꾸기·인쇄 같은 작업이 진행 중이라 끝난 뒤 다시 하세요"),
        MoveNo::Left => tr(
            "Not moved: a copy or rename cut off earlier is still to be finished, start Grids with its drive connected first",
            "옮기지 않음: 중간에 끊긴 복사·이름 바꾸기가 남아 있음, 그 드라이브를 연결하고 Grids를 다시 켜서 먼저 끝내세요",
        ),
        MoveNo::Taken => tr("Not moved: the Grids folder in your apps folder already has files in it", "옮기지 않음: 내 앱 폴더의 Grids 폴더에 이미 파일이 있음"),
    }
}

/// A file in the folder `from` by its path in `to`; any other file stays as it is.
fn moved_path(file: &str, from: &str, to: &str) -> String {
    match file.get(from.len()..).filter(|rest| rest.starts_with('\\') && same_dir(&file[..from.len()], from)) {
        Some(rest) => format!("{to}{rest}"),
        None => file.to_string(),
    }
}

/// What a move has made so far, to take back if it fails: only these, and folders only while empty.
#[derive(Debug, Default)]
struct Placed {
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}

impl Placed {
    fn undo(&self) {
        for f in &self.files {
            _ = std::fs::remove_file(f);
        }
        for d in self.dirs.iter().rev() {
            _ = std::fs::remove_dir(d);
        }
    }

    fn dir(&mut self, d: &Path) -> std::io::Result<()> {
        match std::fs::create_dir(d) {
            Ok(()) => self.dirs.push(d.to_path_buf()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && d.is_dir() => {}
            Err(e) => return Err(e),
        }
        Ok(())
    }

    /// `to`, about to be written: an error if something is there.
    fn file(&mut self, to: &Path) -> std::io::Result<()> {
        if std::fs::symlink_metadata(to).is_ok() {
            return Err(std::io::ErrorKind::AlreadyExists.into());
        }
        self.files.push(to.to_path_buf());
        Ok(())
    }

    // With its dates and its "from the internet" mark, which is Windows' to judge and not Grids' to take off.
    fn copy(&mut self, from: &Path, to: &Path) -> std::io::Result<()> {
        let named = |e: std::io::Error| std::io::Error::new(e.kind(), format!("{}: {e}", from.display()));
        self.file(to).map_err(named)?;
        std::fs::copy(from, to).map(|_| ()).map_err(named)
    }

    fn tree(&mut self, from: &Path, to: &Path) -> std::io::Result<()> {
        self.dir(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            let at = to.join(e.file_name());
            if e.file_type()?.is_dir() {
                self.tree(&e.path(), &at)?;
            } else {
                self.copy(&e.path(), &at)?;
            }
        }
        Ok(())
    }

    fn all(&mut self, exe: &Path, to: &Path, ini: &str) -> std::io::Result<()> {
        let from = exe.parent().unwrap_or(Path::new(""));
        std::fs::create_dir_all(to.parent().unwrap_or(to))?; // Programs: not there on many PCs, left if this fails
        self.dir(to)?;
        self.copy(exe, &to.join("grids.exe"))?;
        for name in KEEP {
            if from.join(name).try_exists()? {
                self.copy(&from.join(name), &to.join(name))?;
            }
        }
        let (old, new) = (from.join("sessions"), to.join("sessions"));
        if old.try_exists()? {
            self.tree(&old, &new)?;
        }
        // sessions taken off the jump list are noted there by their quoted path
        if from.join(JUMP_REMOVED).try_exists()? {
            let (old, new) = (old.to_string_lossy(), new.to_string_lossy());
            let line = |l: &str| match l.strip_prefix('"').and_then(|p| p.strip_suffix('"')) {
                Some(p) => quote_arg(&moved_path(p, &old, &new)),
                None => l.to_string(),
            };
            let text = std::fs::read_to_string(from.join(JUMP_REMOVED))?;
            self.file(&to.join(JUMP_REMOVED))?;
            std::fs::write(to.join(JUMP_REMOVED), text.lines().map(line).collect::<Vec<_>>().join("\n"))?;
        }
        self.file(&to.join("grids.ini"))?;
        write_ini(&to.join("grids.ini"), ini).map_err(|(_, e)| e)
    }
}

/// `exe` and what Grids keeps beside it in `to`, with `ini` as its grids.ini; or nothing, and why.
fn place(exe: &Path, to: &Path, ini: &str) -> std::io::Result<Placed> {
    let mut made = Placed::default();
    match made.all(exe, to, ini) {
        Ok(()) => Ok(made),
        Err(e) => {
            made.undo();
            Err(e)
        }
    }
}

// View menu click.
pub(crate) unsafe fn move_to_apps(main: HWND) {
    let to = go_path(GoTarget::Known(&FOLDERID_UserProgramFiles)).map(|p| Path::new(&p).join("Grids"));
    let (Some(exe), Some(to)) = (this_exe().map(PathBuf::from), to) else {
        return warn(tr("Not moved: Windows gave no apps folder", "옮기지 않음: Windows에서 내 앱 폴더를 찾지 못함").into());
    };
    let from = exe.parent().unwrap_or(Path::new("")).to_path_buf();
    let refused = || move_no(&from, &to, off_busy() || jobs_running() || updating()).map(|why| warn(move_no_text(why).into())).is_some();
    let ask = tr(
        "Move Grids to your apps folder?\n\nNew place: {to}\n\nGrids restarts there with your settings, favourites, sessions and open folders, and is added to the Start menu. What is on under View > Windows integration goes along.\n\nThe old files are not deleted. Taskbar pins and session shortcuts on the desktop still start the old grids.exe: make them again afterwards. Windows may ask once more before it runs the new file.",
        "Grids를 내 앱 폴더로 옮길까요?\n\n새 위치: {to}\n\n설정·즐겨찾기·세션·열린 폴더 그대로 거기서 다시 켜지고 시작 메뉴에 등록됩니다. 보기 > Windows 연동에서 켜 둔 항목도 따라갑니다.\n\n원래 파일은 지우지 않습니다. 작업 표시줄에 고정한 아이콘과 바탕 화면의 세션 바로 가기는 계속 예전 grids.exe를 켜니 옮긴 뒤 다시 만드세요. 새 파일을 처음 열 때 Windows가 한 번 더 물어볼 수 있습니다.",
    );
    let ask = ask.replace("{to}", &to.to_string_lossy());
    // looked at again after the question: a copy may have started meanwhile
    if refused() || !ask_do(Some(main), "Grids", &ask, tr("Move and restart", "옮기고 다시 시작"), tr("Cancel", "취소"), false, true) || refused() {
        return;
    }
    // the open session's file by its new path, in the new grids.ini only
    let file = app(|a| a.s.file.clone());
    let new = moved_path(&file, &from.join("sessions").to_string_lossy(), &to.join("sessions").to_string_lossy());
    app(|a| a.s.file = new);
    let ini = last_ini();
    app(|a| a.s.file = file);
    match place(&exe, &to, &ini) {
        Ok(made) => {
            _ = GO.set((to.join("grids.exe"), made));
            _ = PostMessageW(Some(main), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        Err(e) => warn(format!("{}: {e}", tr("Grids could not be moved, nothing was changed", "Grids를 옮기지 못함, 바뀐 것 없음"))),
    }
}

/// End of main(), as restart_updated: the window is gone, so the new Grids won't hand its start to this one. If it
/// can't be started (a company policy against programs in the user's folders), the copy goes and this exe starts again.
// shortcut: a new exe that starts but dies before its window, or hands its start to another Grids window and ends, isn't
// noticed: no entries follow and nothing is said, the old exe and its settings are whole. Watch it as restart_updated
// does (WATCH_VAR) if that turns up.
pub(crate) fn restart_moved() {
    let Some((exe, made)) = GO.get() else { return };
    let old = this_exe().unwrap_or_default();
    let Err(e) = command(exe).env(FROM_VAR, &old).spawn() else { return };
    made.undo();
    if command(Path::new(&old)).env(FAIL_VAR, e.to_string()).spawn().is_err() {
        std::env::set_var(FAIL_VAR, e.to_string());
        shell_start(Path::new(&old));
    }
}

fn told(from: Option<String>, failed: Option<String>) -> Option<Told> {
    failed.map(Told::Failed).or(from.filter(|f| !f.is_empty()).map(Told::From))
}

/// First thing in main(), as take_update_env: read and taken out, so programs Grids starts don't get them.
pub(crate) fn take_move_env() {
    let [from, failed] = [FROM_VAR, FAIL_VAR].map(|k| {
        let v = std::env::var(k).ok();
        std::env::remove_var(k);
        v
    });
    if let Some(t) = told(from, failed) {
        _ = TOLD.set(t);
    }
}

/// `left`: the items that could not follow, by name; `start`: why the Start menu one could not.
fn moved_note(left: &[String], start: Option<&str>) -> String {
    let mut s = tr("Grids now runs from your apps folder", "이제 내 앱 폴더에서 실행 중").to_string();
    if left.is_empty() && start.is_none() {
        s += tr(" · the grids.exe in the old folder can be deleted", " · 예전 폴더의 grids.exe는 지워도 됩니다");
    }
    if !left.is_empty() {
        s += tr(" · turn on again under View > Windows integration: ", " · 보기 > Windows 연동에서 다시 켜야 할 항목: ");
        s += &left.join(", ");
    }
    if let Some(why) = start {
        s += " · ";
        s += why;
    }
    s
}

/// Once the window is up after a move: the Windows entries that ran the old exe run this one, and the status line says
/// how it went. Not before: a new exe that never got this far leaves the old entries working.
pub(crate) unsafe fn moved_start() {
    let old = match TOLD.get() {
        None => return,
        Some(Told::Failed(why)) => {
            _ = MessageBeep(MB_ICONWARNING);
            return warn_note(format!("{}: {why}", tr("Not moved: Windows would not start the copy in your apps folder", "옮기지 못함: 내 앱 폴더에 만든 사본을 Windows가 실행하지 못함")), 20);
        }
        Some(Told::From(old)) => old,
    };
    let start = set_startmenu(true).err().map(|why| startmenu_fail_note(why, true, KO.load(Ordering::Relaxed)));
    let left: Vec<usize> = start_follow(old).into_iter().chain(shell_follow(old)).collect();
    let names: Vec<String> = VIEW_WIN.iter().filter(|v| left.contains(&v.0)).map(|v| menu_shown(tr(v.1, v.2))).collect();
    let text = moved_note(&names, start);
    if names.is_empty() && start.is_none() {
        app(|a| a.note = Some((text, Instant::now() + Duration::from_secs(20))));
        update_status();
    } else {
        _ = MessageBeep(MB_ICONWARNING);
        warn_note(text, 20);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(what: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("grids-move-{what}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(r"old\sessions\more")).unwrap();
        d
    }

    #[test]
    fn move_refused() {
        let d = scratch("no");
        let (old, new) = (d.join("old"), d.join(r"Programs\Grids"));
        assert_eq!(move_no(&old, &new, false), None); // not there yet
        assert_eq!(move_no(&old, &new, true), Some(MoveNo::Busy));
        assert_eq!(move_no(&old, Path::new(&old.to_string_lossy().to_uppercase()), true), Some(MoveNo::Here));
        for name in [format!("{JOURNAL_PREFIX}1.txt"), format!("{COPY_JOURNAL}1-0.txt")] {
            std::fs::write(old.join(&name), "x").unwrap();
            assert_eq!(move_no(&old, &new, true), Some(MoveNo::Busy), "{name}"); // its batch still runs
            assert_eq!(move_no(&old, &new, false), Some(MoveNo::Left), "{name}");
            std::fs::remove_file(old.join(&name)).unwrap();
        }
        std::fs::create_dir_all(&new).unwrap();
        assert_eq!(move_no(&old, &new, false), None); // there, but empty
        std::fs::write(new.join("qdir.ini"), "x").unwrap(); // any file: load_ini reads this one too
        assert_eq!(move_no(&old, &new, false), Some(MoveNo::Taken));
        assert_eq!(move_no(&old, &new.join("qdir.ini"), false), Some(MoveNo::Taken)); // a file by that name
        _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_job_counts_until_it_ends() {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        assert!(!jobs_running());
        keep_job(std::thread::spawn(move || _ = wait.recv()));
        assert!(jobs_running());
        drop(go);
        for job in JOBS.take() {
            job.join().unwrap();
        }
        assert!(!jobs_running());
    }

    #[test]
    fn session_file_follows() {
        let (old, new) = (r"C:\Users\Kim\Downloads\sessions", r"C:\Apps\Grids\sessions");
        assert_eq!(moved_path(r"c:\users\kim\downloads\Sessions\작업.grids", old, new), r"C:\Apps\Grids\sessions\작업.grids");
        for p in ["", r"D:\work.grids", r"C:\Users\Kim\Downloads\sessions2\a.grids", r"C:\Users\Kim\Downloads\가나다라마바사.grids"] {
            assert_eq!(moved_path(p, old, new), p);
        }
    }

    #[test]
    fn placed_whole_or_not_at_all() {
        let d = scratch("place");
        let (old, new) = (d.join("old"), d.join(r"Programs\Grids"));
        let exe = old.join("grids (1).exe"); // as a browser names a second download
        let session = old.join(r"sessions\a.grids");
        let put = |name: &str, text: &str| std::fs::write(old.join(name), text).unwrap();
        put("grids (1).exe", "exe");
        put("grids.ini", "old ini");
        put(USER_KEYS_FILE, "keys");
        put(START_MARK, "1");
        put(r"sessions\a.grids", "a");
        put(r"sessions\more\b.grids", "b");
        put(JUMP_REMOVED, &format!("{}\n--folder \"D:\\x\"", quote_arg(&session.to_string_lossy())));
        let read = |p: &str| std::fs::read_to_string(new.join(p)).ok();

        let made = place(&exe, &new, "cols=1\n").unwrap();
        assert_eq!((read("grids.exe").as_deref(), read("grids.ini").as_deref(), read(USER_KEYS_FILE).as_deref()), (Some("exe"), Some("cols=1\n"), Some("keys")));
        assert_eq!((read(r"sessions\a.grids").as_deref(), read(r"sessions\more\b.grids").as_deref()), (Some("a"), Some("b")));
        assert_eq!(read(JUMP_REMOVED), Some(format!("{}\n--folder \"D:\\x\"", quote_arg(&new.join(r"sessions\a.grids").to_string_lossy()))));
        assert_eq!((read(START_MARK), read(INI_BAK)), (None, None));
        // taken back: a file put there since, and its folder, stay
        std::fs::write(new.join("mine.txt"), "mine").unwrap();
        made.undo();
        assert_eq!(std::fs::read_dir(&new).unwrap().count(), 1);
        assert_eq!(read("mine.txt").as_deref(), Some("mine"));
        std::fs::remove_dir_all(&new).unwrap();

        // fails half-way, at a file already there: that one stays, what was made goes, the old folder is whole
        std::fs::create_dir_all(new.join("sessions")).unwrap();
        std::fs::write(new.join(r"sessions\a.grids"), "theirs").unwrap();
        assert!(place(&exe, &new, "cols=1\n").is_err());
        assert_eq!((read("grids.exe"), read("grids.ini"), read(r"sessions\a.grids").as_deref()), (None, None, Some("theirs")));
        assert!(exe.is_file() && session.is_file());
        assert_eq!(std::fs::read_to_string(old.join("grids.ini")).unwrap(), "old ini");
        _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn told_by_the_exe_before() {
        // through a real environment, as the next exe gets it
        let set = [(FROM_VAR, r"C:\내 폴더\grids.exe"), (FAIL_VAR, "access denied")];
        let mut c = command(Path::new(r"C:\Apps\Grids\grids.exe"));
        c.envs(set);
        let got = |k: &str| c.get_envs().find(|e| e.0 == k).and_then(|e| e.1).map(|v| v.to_string_lossy().into_owned());
        assert_eq!(told(got(FROM_VAR), None), Some(Told::From(set[0].1.into())));
        assert_eq!(told(None, got(FAIL_VAR)), Some(Told::Failed("access denied".into())));
        assert_eq!((told(None, None), told(Some(String::new()), None)), (None, None));
    }

    #[test]
    fn note_says_what_is_left() {
        // in either language: another test may have switched it
        let gone = |s: &str| s.contains("can be deleted") || s.contains("지워도 됩니다");
        assert!(gone(&moved_note(&[], None)));
        let s = moved_note(&["A".into(), "B".into()], Some("why"));
        assert!(!gone(&s) && s.contains(": A, B") && s.ends_with(" · why"), "{s}");
    }
}
