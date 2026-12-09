use crate::*;
use windows::Win32::System::Recovery::{RegisterApplicationRestart, UnregisterApplicationRestart, REGISTER_APPLICATION_RESTART_FLAGS, RESTART_NO_CRASH, RESTART_NO_HANG};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
};

// ---------- View > Start with Windows (minimized) ----------
// HKCU Run value only (no admin rights). The registry is the only record, nothing in grids.ini.

/// The Run value's argument: start minimized and without taking the focus.
pub(crate) const STARTUP_FLAG: &str = "--startup";
pub(crate) const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
// Task Manager's Startup apps on/off switch for the same name
const APPROVED_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
pub(crate) const RUN_NAME: &str = "Grids";
// Windows skips Run commands longer than this
const RUN_MAX: usize = 260;

/// A start from the Run value, minimized: not yet placed, minimized and waiting for the first restore, or done.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Quiet {
    No,
    Placing,
    Waiting,
}

/// Takes a leading STARTUP_FLAG off; true = started by Windows at sign-in.
pub(crate) fn take_startup_flag(args: &mut Vec<String>) -> bool {
    let on = args.first().is_some_and(|a| a.eq_ignore_ascii_case(STARTUP_FLAG));
    if on {
        args.remove(0);
    }
    on
}

pub(crate) fn run_command(exe: &str) -> String {
    format!(r#""{exe}" {STARTUP_FLAG}"#)
}

/// True = the Run value starts this exe (paths compared without case).
pub(crate) fn run_owned(cmd: &str, exe: &str) -> bool {
    cmd.trim().to_lowercase() == run_command(exe).to_lowercase()
}

pub(crate) fn run_fits(cmd: &str) -> bool {
    cmd.encode_utf16().count() <= RUN_MAX
}

/// Task Manager's "Disabled": the first byte of the StartupApproved value is odd (02 on, 03 off).
pub(crate) fn approved_off(data: &[u8]) -> bool {
    data.first().is_some_and(|b| b & 1 == 1)
}

unsafe fn run_value() -> Option<String> {
    let (mut buf, mut n) = ([0u16; 1024], 2048u32);
    RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), &HSTRING::from(RUN_NAME), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut n)).ok().ok()?;
    Some(String::from_utf16_lossy(&buf[..(n as usize / 2).min(1024)]).trim_end_matches('\0').to_string())
}

unsafe fn approved_value() -> Option<Vec<u8>> {
    let (mut buf, mut n) = ([0u8; 64], 64u32);
    RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(APPROVED_KEY), &HSTRING::from(RUN_NAME), RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as _), Some(&mut n)).ok().ok()?;
    Some(buf[..(n as usize).min(64)].to_vec())
}

/// Checked in the View menu only when Windows will really start this exe: moved Grids or switched off in
/// Task Manager shows unchecked, and one click registers it again.
pub(crate) unsafe fn autostart_on() -> bool {
    this_exe().is_some_and(|e| run_value().is_some_and(|c| run_owned(&c, &e))) && !approved_value().is_some_and(|d| approved_off(&d))
}

unsafe fn delete_value(key: &str) -> bool {
    let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(RUN_NAME));
    r.is_ok() || r == ERROR_FILE_NOT_FOUND
}

/// On: the Run value for this exe, and Task Manager's "Disabled" cleared. Off: the Run value removed.
/// True = Windows now does what was asked.
pub(crate) unsafe fn set_autostart(on: bool) -> bool {
    if !on {
        return delete_value(RUN_KEY);
    }
    let Some(cmd) = this_exe().map(|e| run_command(&e)).filter(|c| run_fits(c)) else { return false };
    let data: Vec<u16> = cmd.encode_utf16().chain([0]).collect();
    let set = RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), &HSTRING::from(RUN_NAME), REG_SZ.0, Some(data.as_ptr() as _), (data.len() * 2) as u32);
    set.is_ok() && delete_value(APPROVED_KEY) && autostart_on()
}

// View menu click: flips what is really registered; a failure says so in the status line.
pub(crate) unsafe fn toggle_autostart() {
    let on = !autostart_on();
    if set_autostart(on) {
        return;
    }
    _ = MessageBeep(MB_ICONWARNING);
    let text = if on { tr("Could not add to startup", "시작 프로그램 등록 실패") } else { tr("Could not remove from startup", "시작 프로그램 해제 실패") };
    warn_note(text.into(), 3);
}

// ---------- View > Find Grids from the Start menu and Run box ----------
// What an installer does (and Total Commander's / XYplorer's portable "add to Start menu"): Programs\Grids.lnk for
// Start search, and an App Paths entry so the Run box (Win+R) takes "grids D:\work". For this Windows user only
// (the user's Programs folder and HKCU), no admin rights. The registry and the shortcut are the only record.
// No AppUserModelID on the shortcut (see jumplist.rs): it shares the taskbar's jump list.

const APP_PATHS: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";
const APP_KEY: &str = "grids.exe";
// on Grids' own App Paths key: a grids.exe key without it is another program's and is left alone
const APP_MARK: &str = "GridsAppPath";
// on the same key: Grids made Programs\Grids.lnk itself (a Grids.lnk the user made is never changed or deleted)
const LNK_MARK: &str = "GridsLnk";
const LNK_NAME: &str = "Grids.lnk";

/// What Programs\Grids.lnk needs before Grids is findable there.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum LinkPlan {
    Make,   // none there
    Keep,   // already starts this exe: left as it is (a Shortcut key or Run setting given to it stays)
    Fix,    // Grids' own, for an exe since moved: pointed at this one
    Theirs, // someone else's: not touched
}

/// Why the Start menu / Run box item could not be switched (each says so in its own words).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum StartFail {
    Temp,   // run from inside a ZIP: a path about to vanish
    OldExe, // the updater's renamed old exe (grids.old*.exe)
    Key,    // another program's App Paths\grids.exe
    Link,   // someone else's Grids.lnk in the Start menu
    Os,
}

/// True = a path from the registry or a shortcut names this exe (case, quotes and spaces aside).
pub(crate) fn app_path_owned(val: &str, exe: &str) -> bool {
    let v = val.trim().trim_matches('"');
    !v.is_empty() && v.to_lowercase() == exe.to_lowercase()
}

/// Grids made the shortcut: its key says so (LNK_MARK) and the shortcut still starts the exe the key names.
pub(crate) fn link_ours(mark: bool, target: Option<&str>, recorded: &str) -> bool {
    mark && target.is_some_and(|t| app_path_owned(t, recorded))
}

/// `target`: None = no Grids.lnk, "" = a file that isn't a readable shortcut.
pub(crate) fn link_plan(target: Option<&str>, exe: &str, ours: bool) -> LinkPlan {
    match target {
        None => LinkPlan::Make,
        Some(t) if app_path_owned(t, exe) => LinkPlan::Keep,
        Some(_) if ours => LinkPlan::Fix,
        Some(_) => LinkPlan::Theirs,
    }
}

/// Not the updater's renamed old copy (grids.old.exe, grids.old2.exe …), which goes on the next start.
pub(crate) fn exe_lasting(exe: &str) -> bool {
    let name = exe.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
    !(name.starts_with("grids.old") && name.ends_with(".exe"))
}

unsafe fn reg_get(key: &str, name: Option<&str>) -> Option<String> {
    let (mut buf, mut n) = ([0u16; 1024], 2048u32);
    let name = name.map(HSTRING::from);
    let v = name.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), v, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut n)).ok().ok()?;
    Some(String::from_utf16_lossy(&buf[..(n as usize / 2).min(1024)]).trim_end_matches('\0').to_string())
}

unsafe fn reg_set(key: &str, name: Option<&str>, text: &str) -> bool {
    let data: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let name = name.map(HSTRING::from);
    let v = name.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), v, REG_SZ.0, Some(data.as_ptr() as _), (data.len() * 2) as u32).is_ok()
}

unsafe fn reg_exists(key: &str) -> bool {
    let mut k = HKEY::default();
    let found = RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), None, KEY_READ, &mut k).is_ok();
    if found {
        _ = RegCloseKey(k);
    }
    found
}

fn app_key(base: &str) -> String {
    format!(r"{base}\{APP_KEY}")
}

// absent, or carrying Grids' mark
unsafe fn app_free_at(base: &str) -> bool {
    let k = app_key(base);
    !reg_exists(&k) || reg_get(&k, Some(APP_MARK)).is_some()
}

// Grids' key, naming this exe
unsafe fn app_on_at(base: &str, exe: &str) -> bool {
    let k = app_key(base);
    reg_get(&k, Some(APP_MARK)).is_some() && reg_get(&k, None).is_some_and(|v| app_path_owned(&v, exe))
}

// Grids' key as it is: (the exe it names, Grids made Grids.lnk); None = no key of Grids'
unsafe fn app_record_at(base: &str) -> Option<(String, bool)> {
    let k = app_key(base);
    reg_get(&k, Some(APP_MARK))?;
    Some((reg_get(&k, None).unwrap_or_default(), reg_get(&k, Some(LNK_MARK)).is_some()))
}

// "grids" in the Run box starts `exe` with its folder on the PATH. The mark first, so a half-written key is still
// Grids' to clean up.
unsafe fn app_write_at(base: &str, exe: &str, made_link: bool) -> bool {
    let k = app_key(base);
    let dir = exe.rsplit_once('\\').map_or("", |(d, _)| d);
    let dir = if dir.ends_with(':') { format!(r"{dir}\") } else { dir.to_string() };
    let lnk = || {
        if made_link {
            reg_set(&k, Some(LNK_MARK), "1")
        } else {
            let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(k.as_str()), &HSTRING::from(LNK_MARK));
            r.is_ok() || r == ERROR_FILE_NOT_FOUND
        }
    };
    reg_set(&k, Some(APP_MARK), "1") && reg_set(&k, None, exe) && reg_set(&k, Some("Path"), &dir) && lnk()
}

// deletes Grids' own key (another program's grids.exe stays); true = none of Grids' is left
unsafe fn app_remove_at(base: &str) -> bool {
    let k = app_key(base);
    !reg_exists(&k) || reg_get(&k, Some(APP_MARK)).is_none() || RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(k.as_str())).is_ok()
}

// a failed switch on puts the key back as it was (or removes the one just written)
unsafe fn app_restore_at(base: &str, was: &Option<(String, bool)>) {
    match was {
        Some((exe, made)) => _ = app_write_at(base, exe, *made),
        None => _ = app_remove_at(base),
    }
}

unsafe fn programs_link() -> Option<PathBuf> {
    let p = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None).ok()?;
    let dir = p.to_string();
    CoTaskMemFree(Some(p.0 as _));
    Some(PathBuf::from(dir.ok()?).join(LNK_NAME))
}

// The program a shortcut starts: None = no file there, "" = a file that isn't a readable shortcut.
unsafe fn link_target(file: &Path) -> Option<String> {
    match std::fs::symlink_metadata(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => return Some(String::new()),
        Ok(_) => {}
    }
    let read = || -> Result<String> {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?.Load(&HSTRING::from(file.as_os_str()), STGM_READ)?;
        let mut buf = [0u16; 2048];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0)?;
        Ok(String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]))
    };
    Some(read().unwrap_or_default())
}

// Make: a new shortcut. Fix: Grids' own loaded and only its target, folder and icon changed, so a Shortcut key or
// Run setting given to it stays.
unsafe fn write_link(file: &Path, exe: &str, fix: bool) -> Result<()> {
    let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
    let pf = link.cast::<IPersistFile>()?;
    let at = HSTRING::from(file.as_os_str());
    if fix {
        pf.Load(&at, STGM_READ)?;
    }
    let exe_w = HSTRING::from(exe);
    link.SetPath(&exe_w)?;
    if let Some((dir, _)) = exe.rsplit_once('\\') {
        link.SetWorkingDirectory(&HSTRING::from(if dir.ends_with(':') { format!(r"{dir}\") } else { dir.to_string() }))?;
    }
    link.SetIconLocation(&exe_w, 0)?;
    if !fix {
        _ = link.SetDescription(&HSTRING::from(tr("Grids file manager", "Grids 파일 관리자")));
    }
    pf.Save(&at, true)
}

unsafe fn link_notify(event: SHCNE_ID, file: &Path) {
    let wide = HSTRING::from(file.as_os_str());
    SHChangeNotify(event, SHCNF_PATHW, Some(wide.as_ptr() as _), None);
}

/// Checked in the View menu only when both lead to this exe: after moving Grids it shows unchecked, and one
/// click registers the new path.
pub(crate) unsafe fn startmenu_on() -> bool {
    let Some(exe) = this_exe() else { return false };
    app_on_at(APP_PATHS, &exe) && programs_link().is_some_and(|f| link_target(&f).is_some_and(|t| app_path_owned(&t, &exe)))
}

/// On: the App Paths key and Grids.lnk for this exe, both or neither. Off: Grids' key, and the shortcut only if
/// Grids made it. Someone else's key or shortcut is never written over or deleted.
pub(crate) unsafe fn set_startmenu(on: bool) -> std::result::Result<(), StartFail> {
    let file = programs_link().ok_or(StartFail::Os)?;
    let target = link_target(&file);
    let was = app_record_at(APP_PATHS);
    let ours = was.as_ref().is_some_and(|(exe, mark)| link_ours(*mark, target.as_deref(), exe));
    if !on {
        if ours {
            std::fs::remove_file(&file).map_err(|_| StartFail::Os)?;
            link_notify(SHCNE_DELETE, &file);
        }
        return if app_remove_at(APP_PATHS) { Ok(()) } else { Err(StartFail::Os) };
    }
    let exe = this_exe().ok_or(StartFail::Os)?;
    if exe_in_temp() {
        return Err(StartFail::Temp);
    }
    if !exe_lasting(&exe) {
        return Err(StartFail::OldExe);
    }
    if !app_free_at(APP_PATHS) {
        return Err(StartFail::Key);
    }
    let plan = link_plan(target.as_deref(), &exe, ours);
    if plan == LinkPlan::Theirs {
        return Err(StartFail::Link);
    }
    // a kept shortcut stays Grids' only if it was Grids' before
    if !app_write_at(APP_PATHS, &exe, plan != LinkPlan::Keep || ours) {
        app_restore_at(APP_PATHS, &was);
        return Err(StartFail::Os);
    }
    if plan != LinkPlan::Keep {
        if write_link(&file, &exe, plan == LinkPlan::Fix).is_err() {
            app_restore_at(APP_PATHS, &was);
            return Err(StartFail::Os);
        }
        link_notify(if plan == LinkPlan::Make { SHCNE_CREATE } else { SHCNE_UPDATEITEM }, &file);
    }
    if startmenu_on() {
        return Ok(());
    }
    // written but not reading back as on: undo it all, so no half registration stays and the next click is not
    // taken for someone else's shortcut
    match plan {
        LinkPlan::Make => {
            if std::fs::remove_file(&file).is_ok() {
                link_notify(SHCNE_DELETE, &file);
            }
        }
        LinkPlan::Fix => {
            if let Some((old, _)) = &was {
                if write_link(&file, old, true).is_ok() {
                    link_notify(SHCNE_UPDATEITEM, &file);
                }
            }
        }
        _ => {}
    }
    app_restore_at(APP_PATHS, &was);
    Err(StartFail::Os)
}

pub(crate) fn startmenu_fail_note(why: StartFail, on: bool, ko: bool) -> &'static str {
    let (en, k) = match (why, on) {
        (StartFail::Temp, _) => (
            "Not added to Start: Grids runs from inside a ZIP (a temp folder), unzip it first",
            "시작 메뉴에 넣지 않음: ZIP 안(임시 폴더)에서 실행 중이라 먼저 압축을 풀어야 함",
        ),
        (StartFail::OldExe, _) => ("Not added to Start: this is the old copy the updater left", "시작 메뉴에 넣지 않음: 업데이트가 남긴 예전 exe임"),
        (StartFail::Key, _) => (
            "Not added: another program already answers to grids in the Run box",
            "넣지 않음: 다른 프로그램이 실행 창의 grids 이름을 이미 씀",
        ),
        (StartFail::Link, _) => (
            "Not added: the Start menu has a Grids shortcut to another program, left alone",
            "넣지 않음: 시작 메뉴에 다른 프로그램을 가리키는 Grids 바로 가기가 있어 그대로 둠",
        ),
        (StartFail::Os, true) => ("Could not add Grids to the Start menu and Run box", "시작 메뉴·실행 창에 Grids를 넣지 못함"),
        (StartFail::Os, false) => ("Could not remove Grids from the Start menu and Run box", "시작 메뉴·실행 창에서 Grids를 빼지 못함"),
    };
    if ko { k } else { en }
}

// View menu click: flips what is really registered. A failure comes back (why, switching on) for startmenu_warn
// after the switch's own note: a switch off that got half done (shortcut gone, key left) still ends on the warning.
pub(crate) unsafe fn toggle_startmenu() -> Option<(StartFail, bool)> {
    let on = !startmenu_on();
    set_startmenu(on).err().map(|why| (why, on))
}

pub(crate) unsafe fn startmenu_warn(why: StartFail, on: bool) {
    _ = MessageBeep(MB_ICONWARNING);
    warn_note(startmenu_fail_note(why, on, KO.load(Ordering::Relaxed)).into(), 5);
}

// ---------- Windows' app restart (update reboot, "restartable apps" sign-in option) ----------
// Windows keeps the exe path itself and adds these arguments: the same quiet start as the Run value.

pub(crate) fn restart_args() -> &'static str {
    STARTUP_FLAG
}

/// Only after a reboot or an update: never after a crash or a hang, so no restart loop.
pub(crate) fn restart_flags() -> REGISTER_APPLICATION_RESTART_FLAGS {
    RESTART_NO_CRASH | RESTART_NO_HANG
}

/// The instance that owns the window, once it is up. A failure only means no restart: nothing to say.
pub(crate) unsafe fn register_restart() {
    _ = RegisterApplicationRestart(&HSTRING::from(restart_args()), restart_flags());
}

/// The window is closed: a reboot while copies still finish (or the renamed old exe after an update)
/// must not bring Grids back.
pub(crate) unsafe fn unregister_restart() {
    _ = UnregisterApplicationRestart();
}

/// Placed and laid out: still minimized, wait for the first restore; shown some other way, wake now.
pub(crate) unsafe fn quiet_placed(main: HWND) {
    if IsIconic(main).as_bool() {
        app(|a| a.quiet = Quiet::Waiting);
    } else {
        quiet_wake(main, if IsZoomed(main).as_bool() { SIZE_MAXIMIZED } else { SIZE_RESTORED });
    }
}

/// WM_SIZE: the first time the minimized start is shown, it comes up as saved (maximized too, even where
/// Windows ignored WPF_RESTORETOMAXIMIZED), and panes whose folder was not reachable at sign-in
/// (a network or USB drive not there yet) try it again.
pub(crate) unsafe fn quiet_size(main: HWND, kind: u32) {
    if kind != SIZE_MINIMIZED && app(|a| a.quiet == Quiet::Waiting) {
        quiet_wake(main, kind);
    }
}

unsafe fn quiet_wake(main: HWND, kind: u32) {
    let (max, late) = app(|a| {
        a.quiet = Quiet::No;
        (std::mem::take(&mut a.quiet_max), std::mem::take(&mut a.late))
    });
    if max && kind != SIZE_MAXIMIZED {
        _ = ShowWindow(main, SW_MAXIMIZE);
    }
    for (i, p) in late {
        // only a pane still on This PC (or not there yet): anything opened there since is the user's
        if app(|a| i < a.s.panes() && a.panes[i].is_some() && still_late(&a.s.paths[i])) {
            go_near(i, &p);
        }
    }
}

/// A late pane's path before anything else opened there: This PC, or empty (go_near clears a missing
/// folder, so before This PC has opened, or if it failed, the path is "").
fn still_late(path: &str) -> bool {
    path.is_empty() || path == THIS_PC
}

/// grids.ini keeps the folders of panes still waiting for their retry, not This PC.
pub(crate) fn keep_late(s: &Session, late: &[(usize, String)]) -> Session {
    let mut s = s.clone();
    for (i, p) in late {
        if s.paths.get(*i).is_some_and(|c| still_late(c)) {
            s.paths[*i] = p.clone();
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_value_text() {
        let exe = r"C:\Tools\Grids\grids.exe";
        assert_eq!(run_command(exe), r#""C:\Tools\Grids\grids.exe" --startup"#);
        assert!(run_owned(&run_command(exe), exe));
        assert!(run_owned(r#"  "c:\tools\GRIDS\Grids.EXE" --STARTUP "#, exe)); // case and stray spaces
        assert!(!run_owned(r#""D:\Old\grids.exe" --startup"#, exe)); // moved: another path
        assert!(!run_owned(r"C:\Tools\Grids\grids.exe --startup", exe)); // no quotes
        assert!(!run_owned(r#""C:\Tools\Grids\grids.exe""#, exe)); // no flag
        assert!(run_owned(&run_command(r"C:\사용자\문서\grids.exe"), r"C:\사용자\문서\grids.exe"));
    }

    #[test]
    fn run_length_limit() {
        let ok = format!(r"C:\{}\grids.exe", "a".repeat(260 - 25));
        assert_eq!(run_command(&ok).encode_utf16().count(), 260);
        assert!(run_fits(&run_command(&ok)));
        assert!(!run_fits(&run_command(&format!(r"C:\a{}", &ok[2..]))));
    }

    #[test]
    fn task_manager_switch() {
        assert!(!approved_off(&[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        assert!(approved_off(&[3, 0, 0, 0, 0x10, 0x20, 0, 0, 0, 0, 0, 0]));
        assert!(!approved_off(&[6, 0, 0, 0]));
        assert!(approved_off(&[7]));
        assert!(!approved_off(&[]));
    }

    #[test]
    fn startup_flag_leaves_the_folders_in_order() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut args = v(&["--startup", r"C:\a", r"D:\b", r"E:\c"]);
        assert!(take_startup_flag(&mut args));
        assert_eq!(args, v(&[r"C:\a", r"D:\b", r"E:\c"]));
        let mut s = Session::default();
        apply_args(&mut s, args);
        assert_eq!(&s.paths[..3], &v(&[r"C:\a", r"D:\b", r"E:\c"])[..]);
        let mut only = v(&["--startup"]);
        assert!(take_startup_flag(&mut only) && only.is_empty());
        // not leading: a folder argument, left alone
        let mut later = v(&[r"C:\a", "--startup"]);
        assert!(!take_startup_flag(&mut later));
        assert_eq!(later.len(), 2);
    }

    #[test]
    fn restart_is_the_quiet_start() {
        let mut args = vec![restart_args().to_string()];
        assert!(take_startup_flag(&mut args) && args.is_empty());
        assert!(restart_flags().contains(RESTART_NO_CRASH) && restart_flags().contains(RESTART_NO_HANG));
    }

    #[test]
    fn start_menu_ownership() {
        let exe = r"C:\Tools\Grids\grids.exe";
        assert!(app_path_owned(exe, exe));
        assert!(app_path_owned(r#" "c:\tools\GRIDS\Grids.EXE" "#, exe)); // case, quotes, spaces
        assert!(!app_path_owned(r"D:\Old\grids.exe", exe));
        assert!(!app_path_owned("", exe) && !app_path_owned(r#""""#, exe));
        assert!(app_path_owned(r"C:\사용자\문서\grids.exe", r"C:\사용자\문서\grids.exe"));
        // Grids made the shortcut only when its key says so and the shortcut starts the exe the key names
        let old = r"D:\Old\grids.exe";
        assert!(link_ours(true, Some(old), old));
        assert!(!link_ours(false, Some(old), old)); // the user's own shortcut
        assert!(!link_ours(true, Some(r"E:\Other\app.exe"), old)); // replaced by someone since
        assert!(!link_ours(true, None, old) && !link_ours(true, Some(""), old));
        // (target, ours) → plan
        let rows = [
            (None, false, LinkPlan::Make),
            (None, true, LinkPlan::Make),
            (Some(exe), false, LinkPlan::Keep), // the user's own, already right: left as it is
            (Some(r"c:\tools\grids\GRIDS.exe"), true, LinkPlan::Keep),
            (Some(old), true, LinkPlan::Fix), // Grids' own, exe moved
            (Some(old), false, LinkPlan::Theirs),
            (Some(r"E:\Other\app.exe"), false, LinkPlan::Theirs),
            (Some(""), false, LinkPlan::Theirs), // not a readable shortcut
        ];
        for (target, ours, want) in rows {
            assert_eq!(link_plan(target, exe, ours), want, "{target:?} {ours}");
        }
        assert!(exe_lasting(exe) && exe_lasting(r"D:\x\Grids-portable.exe") && exe_lasting(r"D:\grids.older\grids.exe"));
        assert!(!exe_lasting(r"D:\x\grids.old.exe") && !exe_lasting(r"D:\x\GRIDS.OLD3.EXE"));
        // every failure has its own words, both languages
        let all = [StartFail::Temp, StartFail::OldExe, StartFail::Key, StartFail::Link, StartFail::Os];
        let mut seen = std::collections::BTreeSet::new();
        for why in all {
            for on in [true, false] {
                let (en, ko) = (startmenu_fail_note(why, on, false), startmenu_fail_note(why, on, true));
                assert!(en != ko && ko.chars().any(|c| ('가'..='힣').contains(&c)), "{en}");
                seen.insert(en);
            }
        }
        assert_eq!(seen.len(), all.len() + 1); // Os says on and off apart
    }

    #[test]
    fn app_paths_registry_round_trip() {
        // a scratch branch of HKCU, never the real App Paths
        let (root, base) = (r"Software\GridsTestStart", r"Software\GridsTestStart\App Paths");
        let (exe, moved) = (r"C:\Tools Dir\grids.exe", r"D:\grids.exe");
        let key = app_key(base);
        unsafe {
            let fresh = || _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(root));
            fresh();
            assert!(app_free_at(base) && !app_on_at(base, exe) && app_record_at(base).is_none());
            assert!(app_write_at(base, exe, true));
            assert!(app_on_at(base, exe) && !app_on_at(base, moved));
            assert_eq!(reg_get(&key, None).as_deref(), Some(exe));
            assert_eq!(reg_get(&key, Some("Path")).as_deref(), Some(r"C:\Tools Dir"));
            assert_eq!(app_record_at(base), Some((exe.to_string(), true)));
            // moved exe, a kept shortcut that isn't Grids': rewritten in place, the shortcut mark gone
            assert!(app_write_at(base, moved, false));
            assert!(app_on_at(base, moved) && !app_on_at(base, exe));
            assert_eq!(reg_get(&key, Some("Path")).as_deref(), Some(r"D:\"));
            assert_eq!(app_record_at(base), Some((moved.to_string(), false)));
            // a failed switch on puts the earlier key back, or removes a new one
            app_restore_at(base, &Some((exe.to_string(), true)));
            assert_eq!(app_record_at(base), Some((exe.to_string(), true)));
            app_restore_at(base, &None);
            assert!(!reg_exists(&key));
            assert!(app_write_at(base, exe, false) && app_remove_at(base) && !reg_exists(&key));
            assert!(reg_exists(base)); // only grids.exe goes
            // another program's grids.exe (no mark): neither taken nor deleted
            assert!(reg_set(&key, None, r"E:\Other\grids.exe"));
            assert!(!app_free_at(base) && !app_on_at(base, r"E:\Other\grids.exe") && app_record_at(base).is_none());
            assert!(app_remove_at(base));
            assert_eq!(reg_get(&key, None).as_deref(), Some(r"E:\Other\grids.exe"));
            fresh();
        }
    }

    #[test]
    fn late_panes_keep_their_folder() {
        let mut s = Session::default();
        s.paths[0] = THIS_PC.into();
        s.paths[1] = r"C:\x".into(); // opened by hand since: kept
        s.paths[2] = THIS_PC.into();
        s.paths[3] = String::new(); // cleared by go_near, This PC not open yet: still waiting
        let kept = keep_late(&s, &[(0, r"\\nas\share".into()), (1, r"Z:\old".into()), (3, r"U:\usb".into()), (40, r"Q:\".into())]);
        assert_eq!((kept.paths[0].as_str(), kept.paths[1].as_str(), kept.paths[2].as_str()), (r"\\nas\share", r"C:\x", THIS_PC));
        assert_eq!(kept.paths[3], r"U:\usb");
        assert_eq!(s.paths[0], THIS_PC); // the live session is untouched
    }
}
