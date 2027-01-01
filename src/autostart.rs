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

pub(crate) unsafe fn approved_value(key: &str, name: &str) -> Option<Vec<u8>> {
    let (mut buf, mut n) = ([0u8; 64], 64u32);
    RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as _), Some(&mut n)).ok().ok()?;
    Some(buf[..(n as usize).min(64)].to_vec())
}

/// Checked in the View menu only when Windows will really start this exe: moved Grids or switched off in
/// Task Manager shows unchecked, and one click registers it again.
pub(crate) unsafe fn autostart_on() -> bool {
    this_exe().is_some_and(|e| autostart_for(&e))
}

unsafe fn autostart_for(exe: &str) -> bool {
    run_value().is_some_and(|c| run_owned(&c, exe)) && !approved_value(APPROVED_KEY, RUN_NAME).is_some_and(|d| approved_off(&d))
}

/// Grids moved here from `old` (relocate.rs): starting with Windows and Send to, where on for that exe, run this one.
/// The items that could not.
pub(crate) unsafe fn start_follow(old: &str) -> Vec<usize> {
    let mut left = Vec::new();
    if autostart_for(old) && !set_autostart(true) {
        left.push(ID_AUTOSTART);
    }
    if sendto_for(old) && set_sendto(true).is_err() {
        left.push(ID_SENDTO);
    }
    left
}

/// True = no such value is left.
pub(crate) unsafe fn delete_value(key: &str, name: &str) -> bool {
    let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name));
    r.is_ok() || r == ERROR_FILE_NOT_FOUND
}

/// On: the Run value for this exe, and Task Manager's "Disabled" cleared. Off: the Run value removed.
/// True = Windows now does what was asked.
pub(crate) unsafe fn set_autostart(on: bool) -> bool {
    if !on {
        return delete_value(RUN_KEY, RUN_NAME);
    }
    let Some(cmd) = this_exe().map(|e| run_command(&e)).filter(|c| run_fits(c)) else { return false };
    let data: Vec<u16> = cmd.encode_utf16().chain([0]).collect();
    let set = RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), &HSTRING::from(RUN_NAME), REG_SZ.0, Some(data.as_ptr() as _), (data.len() * 2) as u32);
    set.is_ok() && delete_value(APPROVED_KEY, RUN_NAME) && autostart_on()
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

pub(crate) const APP_PATHS: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";
pub(crate) const APP_KEY: &str = "grids.exe";
// on Grids' own App Paths key: a grids.exe key without it is another program's and is left alone
pub(crate) const APP_MARK: &str = "GridsAppPath";
// on the same key: Grids made Programs\Grids.lnk itself (a Grids.lnk the user made is never changed or deleted)
pub(crate) const LNK_MARK: &str = "GridsLnk";
pub(crate) const LNK_NAME: &str = "Grids.lnk";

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
    link_read(file).map(|(t, _)| t)
}

// A shortcut's (program, arguments): None = no file there, ("", "") = a file that isn't a readable shortcut.
pub(crate) unsafe fn link_read(file: &Path) -> Option<(String, String)> {
    match std::fs::symlink_metadata(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => return Some(Default::default()),
        Ok(_) => {}
    }
    let text = |buf: &[u16]| String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]);
    let read = || -> Result<(String, String)> {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?.Load(&HSTRING::from(file.as_os_str()), STGM_READ)?;
        let (mut path, mut args) = ([0u16; 2048], [0u16; 2048]);
        link.GetPath(&mut path, std::ptr::null_mut(), 0)?;
        _ = link.GetArguments(&mut args);
        Ok((text(&path), text(&args)))
    };
    Some(read().unwrap_or_default())
}

// Make: a new shortcut. Fix: Grids' own loaded and only its target, folder and icon changed, so a Shortcut key or
// Run setting given to it stays. `args` empty: the shortcut's arguments are left as they are.
pub(crate) unsafe fn write_link(file: &Path, exe: &str, fix: bool, args: &str) -> Result<()> {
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
    if !args.is_empty() {
        link.SetArguments(&HSTRING::from(args))?;
    }
    if !fix {
        _ = link.SetDescription(&HSTRING::from(tr("Grids file manager", "Grids 파일 관리자")));
    }
    pf.Save(&at, true)
}

pub(crate) unsafe fn link_notify(event: SHCNE_ID, file: &Path) {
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
        if write_link(&file, &exe, plan == LinkPlan::Fix, "").is_err() {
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
                if write_link(&file, old, true, "").is_ok() {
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

// ---------- View > Add Grids to Explorer's 'Send to' menu ----------
// Directory Opus' and XYplorer's Send to item: SendTo\Grids (current folder).lnk starts this exe with SEND_FLAG and
// the picked items, which the running Grids copies into its active pane's folder (sessions_ui.rs send_here).
// The shortcut is the only record. Its name follows the UI language, so both names are looked at.

pub(crate) const SENDTO_NAMES: [&str; 2] = ["Grids (current folder).lnk", "Grids (지금 패널 폴더).lnk"];

unsafe fn sendto_dir() -> Option<PathBuf> {
    let p = SHGetKnownFolderPath(&FOLDERID_SendTo, KF_FLAG_DEFAULT, None).ok()?;
    let dir = p.to_string();
    CoTaskMemFree(Some(p.0 as _));
    Some(PathBuf::from(dir.ok()?))
}

/// A Send to shortcut (program, arguments) is Grids' when it passes SEND_FLAG, whichever exe it starts: one left by
/// a Grids since moved is still fixed or removed. Another program's of the same name is never changed or deleted.
pub(crate) fn sendto_ours(link: Option<&(String, String)>) -> bool {
    link.is_some_and(|(_, args)| args.trim() == SEND_FLAG)
}

/// Checked in the View menu only when one of Grids' Send to shortcuts starts this exe (not a setting).
pub(crate) unsafe fn sendto_on() -> bool {
    this_exe().is_some_and(|e| sendto_for(&e))
}

unsafe fn sendto_for(exe: &str) -> bool {
    let Some(dir) = sendto_dir() else { return false };
    SENDTO_NAMES.iter().any(|n| link_read(&dir.join(n)).is_some_and(|l| sendto_ours(Some(&l)) && app_path_owned(&l.0, exe)))
}

/// On: the shortcut under the UI language's name, for this exe; Grids' one under the other name goes. Off: Grids' go.
pub(crate) unsafe fn set_sendto(on: bool) -> std::result::Result<(), StartFail> {
    let dir = sendto_dir().ok_or(StartFail::Os)?;
    let want = SENDTO_NAMES[KO.load(Ordering::Relaxed) as usize];
    if on {
        let exe = this_exe().ok_or(StartFail::Os)?;
        if exe_in_temp() {
            return Err(StartFail::Temp);
        }
        if !exe_lasting(&exe) {
            return Err(StartFail::OldExe);
        }
        let file = dir.join(want);
        let fix = match link_read(&file) {
            None => false,
            Some(l) if sendto_ours(Some(&l)) => true,
            Some(_) => return Err(StartFail::Link),
        };
        write_link(&file, &exe, fix, SEND_FLAG).map_err(|_| StartFail::Os)?;
        link_notify(if fix { SHCNE_UPDATEITEM } else { SHCNE_CREATE }, &file);
    }
    for name in SENDTO_NAMES.into_iter().filter(|&n| !on || n != want) {
        let file = dir.join(name);
        if sendto_ours(link_read(&file).as_ref()) {
            match std::fs::remove_file(&file) {
                Ok(()) => link_notify(SHCNE_DELETE, &file),
                // switching on, the new shortcut is in: an old other-language one left over is no failure
                Err(_) if on => {}
                Err(_) => return Err(StartFail::Os),
            }
        }
    }
    Ok(())
}

// View menu click: flips what is really there; a failure comes back (why, switching on) for sendto_warn.
pub(crate) unsafe fn toggle_sendto() -> Option<(StartFail, bool)> {
    let on = !sendto_on();
    set_sendto(on).err().map(|why| (why, on))
}

pub(crate) unsafe fn sendto_warn(why: StartFail, on: bool) {
    let (en, ko) = match (why, on) {
        (StartFail::Temp, _) => ("Not added to Send to: Grids runs from inside a ZIP (a temp folder), unzip it first", "보내기에 넣지 않음: ZIP 안(임시 폴더)에서 실행 중이라 먼저 압축을 풀어야 함"),
        (StartFail::OldExe, _) => ("Not added to Send to: this is the old copy the updater left", "보내기에 넣지 않음: 업데이트가 남긴 예전 exe임"),
        (StartFail::Link, _) => ("Not added: Send to has another program's shortcut of that name, left alone", "넣지 않음: 보내기에 같은 이름의 다른 프로그램 바로 가기가 있어 그대로 둠"),
        (_, true) => ("Could not add Grids to Explorer's Send to menu", "탐색기 보내기 메뉴에 Grids를 넣지 못함"),
        (_, false) => ("Could not remove Grids from Explorer's Send to menu", "탐색기 보내기 메뉴에서 Grids를 빼지 못함"),
    };
    _ = MessageBeep(MB_ICONWARNING);
    warn_note(tr(en, ko).into(), 5);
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
        if app(|a| i < a.s.panes() && a.panes[i].is_some() && still_late(&a.s.paths[i])) && !(first_can_open(&p) && go_again(i, &p)) && out_of_reach(&p) {
            // still not connected: waited for on This PC, as after any other start (first_nav)
            app(|a| {
                a.net_at = None; // net_tick asks about it at its next turn
                let reached = a.s.paths[i] == THIS_PC;
                a.panes[i].as_mut().map(|q| q.unplugged = Some((p.clone(), reached)))
            });
            say_waiting(&p);
        }
    }
    let pending = SAFE_NOTE.lock().map_or(None, |mut n| n.take());
    if let Some((safe, first)) = pending {
        start_note(false, safe, first);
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

// ---------- safe start: Grids closing again and again as it starts ----------
// The panes' Explorer views run inside Grids, so a shell extension (thumbnails, properties, previews) that dies
// reading one folder takes Grids with it, and every start opened that folder again. (Firefox's safe mode after
// crashes at start, Chrome / Edge keeping the tabs of a session that didn't close properly without opening them.)

/// Next to grids.ini while a start is under way: how many starts in a row have not got all the way. It goes once
/// the panes have opened and SAFE_SETTLE has gone by, and when Grids closes normally (WM_DESTROY, WM_ENDSESSION).
pub(crate) const START_MARK: &str = "grids.starting";
/// Starts in a row that ended before getting all the way, from which the next one is a safe start.
pub(crate) const SAFE_AFTER: u8 = 2;
/// How long after the last pane began opening its first folder a start counts as having got all the way.
const SAFE_SETTLE: Duration = Duration::from_secs(30);

/// This start's mark and since when no pane has been waiting to open its first folder; None once it is gone.
static MARK: Mutex<Option<(PathBuf, Option<Instant>)>> = Mutex::new(None);
/// A sign-in start (minimized) with a start note: it waits for the window to be shown (quiet_wake). Whether it is a
/// safe start, and the note the safe start's goes after (a crash last time, a session file given that didn't open).
static SAFE_NOTE: Mutex<Option<(bool, Option<String>)>> = Mutex::new(None);

/// The mark's text: the starts in a row that didn't get all the way. Anything but a number is 0; a huge one, the most.
pub(crate) fn start_mark_count(text: &str) -> u8 {
    text.trim().parse::<u64>().map_or(0, |n| n.min(u8::MAX as u64) as u8)
}

pub(crate) fn safe_start_due(count: u8) -> bool {
    count >= SAFE_AFTER
}

/// A pane's tabs for a safe start: its folder kept as a tab (the current tab's stale entry made `path` first,
/// as tab_list does), and This PC as the current tab, a This PC tab already there taken rather than another
/// added. A pane on This PC or nothing stays as it is.
pub(crate) fn safe_tabs(path: &str, tabs: &[String], tab: usize) -> (Vec<String>, usize) {
    if path.is_empty() || path == THIS_PC {
        return (tabs.to_vec(), tab);
    }
    let mut t = tabs.to_vec();
    match tab {
        k if t.len() > 1 && k < t.len() => t[k] = path.to_string(),
        _ => t = vec![path.to_string()],
    }
    match t.iter().position(|p| p == THIS_PC) {
        Some(k) => (t, k),
        None => {
            t.push(THIS_PC.to_string());
            let k = t.len() - 1;
            (t, k)
        }
    }
}

/// Every pane on show opens This PC instead of its saved folder, which stays as a tab (autosave keeps it too);
/// a folder a tab can't hold (tab_path_ok) goes to the front of the recent folders instead. Hidden slots are
/// left alone. The panes changed.
pub(crate) fn safe_start(s: &mut Session) -> usize {
    safe_start_where(s, |_| true)
}

/// safe_start for the panes whose folder `keep` picks (a restart after a hang: the network ones); the rest stay.
pub(crate) fn safe_start_where(s: &mut Session, keep: impl Fn(&str) -> bool) -> usize {
    let mut n = 0;
    for i in 0..s.panes().min(MAXP) {
        let path = s.paths[i].clone();
        if path.is_empty() || path == THIS_PC || !keep(&path) {
            continue;
        }
        if tab_path_ok(&path) {
            (s.tabs[i], s.tab[i]) = safe_tabs(&path, &s.tabs[i], s.tab[i]);
        } else {
            s.recent.retain(|r| *r != path);
            s.recent.insert(0, path);
            s.recent.truncate(RECENT);
        }
        s.paths[i] = THIS_PC.to_string();
        n += 1;
    }
    n
}

/// The safe start's note after another start note (a session file given that didn't open), so neither hides the other.
pub(crate) fn safe_note_after(first: Option<&str>, note: String) -> String {
    match first {
        Some(f) if !f.is_empty() => format!("{f}. {note}"),
        _ => note,
    }
}

/// Why the saved folders didn't open, and where they are.
pub(crate) fn safe_note(ko: bool, tabs_on: bool) -> String {
    let (en, kr) = (
        "Grids closed while starting the last two times, so this time it didn't open your saved folders — open them again one at a time from each pane's tabs",
        "Grids가 지난 두 번 시작하다 꺼져, 이번에는 저장한 폴더를 열지 않았습니다 — 각 패널의 탭에서 하나씩 다시 여세요",
    );
    let (en_off, kr_off) = (" (turn on View > Tabs in panes to see them)", " (탭이 안 보이면 보기 > 패널 탭을 켜세요)");
    let mut t = if ko { kr } else { en }.to_string();
    if !tabs_on {
        t += if ko { kr_off } else { en_off };
    }
    t
}

/// Grids ended after it stopped responding (likely a share that didn't answer): its `n` network folders wait as tabs.
pub(crate) fn hang_note(ko: bool, n: usize, tabs_on: bool) -> String {
    let mut t = match ko {
        true => format!("Grids가 응답하지 않아 다시 열었습니다 — 네트워크 폴더 {n}개는 바로 열지 않고 각 패널 탭에 남겼습니다. 공유가 응답하면 탭에서 여세요"),
        false => format!("Grids was restarted after it stopped responding — {n} network folder(s) were not opened again and wait in their panes' tabs; open them once the share answers"),
    };
    if !tabs_on {
        t += if ko { " (탭이 안 보이면 보기 > 패널 탭을 켜세요)" } else { " (turn on View > Tabs in panes to see them)" };
    }
    t
}

/// main, once grids.ini is read and no other Grids took the arguments: this start is counted in the mark.
/// The starts before it that didn't get all the way; None when the mark can't be written (settings that can't
/// be kept there): then nothing is tracked and no start is a safe one.
pub(crate) fn start_mark_take(dir: &Path) -> Option<u8> {
    let path = dir.join(START_MARK);
    let n = std::fs::read_to_string(&path).map(|t| start_mark_count(&t)).unwrap_or(0);
    std::fs::write(&path, n.saturating_add(1).to_string()).ok()?;
    *MARK.lock().ok()? = Some((path, None));
    Some(n)
}

/// Every TIMER_STATUS tick: once no pane has waited to open its first folder for SAFE_SETTLE (timed, as ticks
/// slow down while minimized), this start got all the way and its mark goes.
pub(crate) fn start_mark_tick(waiting: bool) {
    let Ok(mut m) = MARK.lock() else { return };
    let Some((_, since)) = m.as_mut() else { return };
    if waiting {
        *since = None;
    } else if since.get_or_insert_with(Instant::now).elapsed() >= SAFE_SETTLE {
        if let Some((p, _)) = m.take() {
            _ = std::fs::remove_file(p);
        }
    }
}

/// Grids closing normally (or Windows ending the session): not a start that went wrong.
pub(crate) fn start_mark_clear() {
    if let Some((p, _)) = MARK.lock().ok().and_then(|mut m| m.take()) {
        _ = std::fs::remove_file(p);
    }
}

/// The safe start's note (`safe`) or another start note alone (a crash last time): now, or (a minimized sign-in
/// start, whose note would be gone before anyone saw it) once the window is first shown. `first`: another start
/// note the safe start's would overwrite (a crash last time, a session file given that didn't open), shown ahead
/// of it in the same note.
pub(crate) unsafe fn start_note(later: bool, safe: bool, first: Option<String>) {
    if later {
        if let Ok(mut n) = SAFE_NOTE.lock() {
            *n = Some((safe, first));
        }
        return;
    }
    let text = match safe {
        true => app(|a| safe_note_after(first.as_deref(), safe_note(a.s.ko, a.s.tabs_on))),
        false => match first {
            Some(t) => t,
            None => return,
        },
    };
    _ = MessageBeep(MB_ICONWARNING);
    warn_note(text, 30);
}

// ---------- a crash last time ----------
// The window procedures are extern "system": a Rust panic in one can't unwind out of it and ends Grids at once,
// with no box and nothing left behind. (Firefox / Chrome / VS Code telling of the last crash, Directory Opus's crash log.)

/// Next to grids.ini: what went wrong and where, written as the main thread panics.
pub(crate) const CRASH_LOG: &str = "grids-crash.txt";
/// The record once the next start has told of it (renamed, so it is told once and stays for a bug report).
pub(crate) const CRASH_LAST: &str = "grids-crash-last.txt";
const CRASH_MAX: usize = 4096;
const CRASH_AT: &str = "at: ";

/// The record's text, cut to CRASH_MAX bytes (the place comes before the message, so a long message can't cut it).
pub(crate) fn crash_text(version: &str, when: &str, at: &str, msg: &str) -> String {
    let mut t = format!("Grids {version} closed after an error\ntime: {when}\n{CRASH_AT}{at}\nmessage: {msg}\n");
    if t.len() > CRASH_MAX {
        let mut n = CRASH_MAX;
        while !t.is_char_boundary(n) {
            n -= 1;
        }
        t.truncate(n);
    }
    t
}

/// Where it went wrong, from a record: its first "at: " line without the column (src/nav.rs:1234:5 → src/nav.rs:1234).
/// None for an empty or broken record.
pub(crate) fn crash_where(text: &str) -> Option<String> {
    let at = text.lines().find_map(|l| l.strip_prefix(CRASH_AT))?.trim();
    let at = match at.rsplit_once(':') {
        Some((head, col)) if !col.is_empty() && col.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => at,
    };
    // only the path's last two parts: a dependency's long path would push the details hint off the status bar
    let at = &at[at.rmatch_indices(['/', '\\']).nth(1).map_or(0, |(i, _)| i + 1)..];
    (!at.is_empty()).then(|| at.to_string())
}

/// The note at the next start; `kept`: the record is there as CRASH_LAST to look at.
pub(crate) fn crash_note(ko: bool, at: &str, kept: bool) -> String {
    match (ko, kept) {
        (false, true) => format!("Grids closed after an error last time (at {at}) · details in {CRASH_LAST}"),
        (true, true) => format!("지난번 Grids가 오류로 꺼졌습니다 (위치 {at}) · 자세한 내용: {CRASH_LAST}"),
        (false, false) => format!("Grids closed after an error last time (at {at})"),
        (true, false) => format!("지난번 Grids가 오류로 꺼졌습니다 (위치 {at})"),
    }
}

/// main, before any window: a main-thread panic leaves its record in `dir` (grids.ini's folder). Only the first one
/// of a run: a panic that can't unwind out of an extern "system" procedure is followed by std's own "panic in a
/// function that cannot unwind" (in core), which would hide the real place. Worker threads' panics are caught
/// where they run (hwpdoc, peek, grep) and close nothing.
/// shortcut: a panic in a COM callback the shell's views make on their own threads (state.rs, nav.rs #[implement])
/// still ends Grids unrecorded, as does a native crash (a shell extension); record those too if one turns up.
pub(crate) fn crash_hook(dir: PathBuf) {
    static WROTE: AtomicBool = AtomicBool::new(false);
    let main = std::thread::current().id();
    let prev = std::panic::take_hook();
    // no app(), lock or window call in here: a panic inside a RefCell borrow re-entering it would hang, not end
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().id() == main && !WROTE.swap(true, Ordering::Relaxed) {
            let p = info.payload();
            let msg = p.downcast_ref::<&str>().copied().or_else(|| p.downcast_ref::<String>().map(String::as_str)).unwrap_or("");
            let at = info.location().map_or(String::new(), |l| format!("{}:{}:{}", l.file(), l.line(), l.column()));
            let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
            let when = format!("{}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
            _ = std::fs::write(dir.join(CRASH_LOG), crash_text(env!("CARGO_PKG_VERSION"), &when, &at, msg));
        }
        prev(info);
    }));
}

/// main, once grids.ini is read: a record left last time is renamed to CRASH_LAST (or, failing that, deleted, so
/// it isn't told at every start) and its note made. None: no record, a broken one, or one that can't be moved.
pub(crate) fn crash_take(dir: &Path, ko: bool) -> Option<String> {
    let path = dir.join(CRASH_LOG);
    let text = std::fs::read(&path).ok()?;
    let kept = std::fs::rename(&path, dir.join(CRASH_LAST)).is_ok();
    if !kept {
        std::fs::remove_file(&path).ok()?;
    }
    crash_where(&String::from_utf8_lossy(&text)).map(|at| crash_note(ko, &at, kept))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(p: &[&str]) -> Vec<String> {
        p.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn crash_record() {
        let t = crash_text("1.2.3", "2026-12-21 10:22:33", r"src\nav.rs:1234:5", "already borrowed");
        assert_eq!(t, "Grids 1.2.3 closed after an error\ntime: 2026-12-21 10:22:33\nat: src\\nav.rs:1234:5\nmessage: already borrowed\n");
        assert_eq!(crash_where(&t).as_deref(), Some(r"src\nav.rs:1234"));
        assert_eq!(crash_where(&t.replace("\n", "\r\n")).as_deref(), Some(r"src\nav.rs:1234"));
        // the first place is the one told (a record that went on with std's "cannot unwind" panic)
        assert_eq!(crash_where(&format!("{t}at: library/core/src/panicking.rs:221:5\n")).as_deref(), Some(r"src\nav.rs:1234"));
        assert_eq!(crash_where("at: src/a.rs\n").as_deref(), Some("src/a.rs")); // no column: line kept as is
        // a long path keeps its last two parts
        let dep = "at: C:\\Users\\u\\.cargo\\registry\\src\\index.crates.io-6f17d22bba15001f\\windows-0.58.0\\src\\core.rs:12:3\n";
        assert_eq!(crash_where(dep).as_deref(), Some("src\\core.rs:12"));
        assert_eq!(crash_where("at: /rustc/abc/library/core/src/panicking.rs:221:5\n").as_deref(), Some("src/panicking.rs:221"));
        // empty or broken: no note
        for bad in ["", "\0\0\0", "garbage\n", "at: \n", "at: :5\n"] {
            assert_eq!(crash_where(bad), None, "{bad:?}");
        }
        // a long message is cut to 4 KB on a character boundary, the place still there
        let long = crash_text("1.2.3", "now", "src/a.rs:1:1", &"가".repeat(3000));
        assert!(long.len() <= CRASH_MAX && long.len() > CRASH_MAX - 3 && long.ends_with('가'));
        assert_eq!(crash_where(&long).as_deref(), Some("src/a.rs:1"));
        // both languages, with and without the kept record
        assert_eq!(crash_note(false, "src/a.rs:1", true), "Grids closed after an error last time (at src/a.rs:1) · details in grids-crash-last.txt");
        assert_eq!(crash_note(true, "src/a.rs:1", true), "지난번 Grids가 오류로 꺼졌습니다 (위치 src/a.rs:1) · 자세한 내용: grids-crash-last.txt");
        assert!(!crash_note(false, "x", false).contains(CRASH_LAST) && !crash_note(true, "x", false).contains(CRASH_LAST));
    }

    #[test]
    fn crash_take_once() {
        let dir = std::env::temp_dir().join(format!("grids-crash-test-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(crash_take(&dir, false), None); // nothing left
        let t = crash_text("1.2.3", "now", "src/nav.rs:9:2", "boom");
        std::fs::write(dir.join(CRASH_LOG), &t).unwrap();
        assert_eq!(crash_take(&dir, false), Some(crash_note(false, "src/nav.rs:9", true)));
        assert!(!dir.join(CRASH_LOG).exists());
        assert_eq!(std::fs::read_to_string(dir.join(CRASH_LAST)).unwrap(), t);
        assert_eq!(crash_take(&dir, false), None); // told once
        std::fs::write(dir.join(CRASH_LOG), "").unwrap(); // empty: moved away, no note
        assert_eq!(crash_take(&dir, true), None);
        assert!(!dir.join(CRASH_LOG).exists());
        _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_mark_text() {
        for (t, n) in [("", 0), ("\n", 0), ("abc", 0), ("-1", 0), ("1.5", 0), ("\u{feff}2", 0), ("0", 0), ("1", 1), (" 2\r\n", 2), ("255", 255), ("999", 255), ("18446744073709551615", 255), ("99999999999999999999999", 0)] {
            assert_eq!(start_mark_count(t), n, "{t:?}");
        }
        // two starts in a row that didn't get all the way: the next is a safe start
        assert!(!safe_start_due(0) && !safe_start_due(1));
        assert!(safe_start_due(2) && safe_start_due(3) && safe_start_due(u8::MAX));
    }

    #[test]
    fn safe_start_tabs() {
        let pc = THIS_PC;
        // no tabs: the folder and This PC, This PC current
        assert_eq!(safe_tabs(r"D:\bad", &[], 0), (v(&[r"D:\bad", pc]), 1));
        // three tabs, the middle one current: its stale entry is the folder on display, This PC added last
        let t = v(&[r"C:\a", r"C:\stale", r"C:\c"]);
        assert_eq!(safe_tabs(r"D:\bad", &t, 1), (v(&[r"C:\a", r"D:\bad", r"C:\c", pc]), 3));
        // a current tab past the end (a broken b line) counts as no tabs, as tab_list
        assert_eq!(safe_tabs(r"D:\bad", &t, 7), (v(&[r"D:\bad", pc]), 1));
        // a This PC tab already there becomes current, none added
        let t = v(&[pc, r"C:\x"]);
        assert_eq!(safe_tabs(r"D:\bad", &t, 1), (v(&[pc, r"D:\bad"]), 0));
        // a pane on This PC or nothing stays as it was
        assert_eq!(safe_tabs(pc, &v(&[r"C:\a", pc]), 1), (v(&[r"C:\a", pc]), 1));
        assert_eq!(safe_tabs("", &[], 0), (vec![], 0));
    }

    #[test]
    fn safe_start_session() {
        let mut s = Session::default(); // 2 × 2: panes 0..4 on show
        s.paths[0] = r"D:\bad".into();
        s.paths[1] = THIS_PC.into();
        s.paths[2] = r"E:\a|b".into(); // a tab can't hold it: kept in the recent folders
        s.paths[5] = r"F:\hidden".into(); // a hidden slot: left alone
        s.recent = v(&[r"C:\r", r"E:\a|b"]);
        s.tabs[3] = v(&[r"C:\t0", r"C:\t1"]);
        s.tab[3] = 0;
        s.paths[3] = r"C:\now".into();
        assert_eq!(safe_start(&mut s), 3);
        assert_eq!(s.paths[..4], v(&[THIS_PC, THIS_PC, THIS_PC, THIS_PC])[..]);
        assert_eq!(s.paths[5], r"F:\hidden");
        assert!(s.tabs[5].is_empty());
        assert_eq!((s.tabs[0].clone(), s.tab[0]), (v(&[r"D:\bad", THIS_PC]), 1));
        assert!(s.tabs[1].is_empty() && s.tabs[2].is_empty());
        assert_eq!(s.recent, v(&[r"E:\a|b", r"C:\r"]));
        assert_eq!((s.tabs[3].clone(), s.tab[3]), (v(&[r"C:\now", r"C:\t1", THIS_PC]), 2));
        // saved and read back (grids.ini, autosave): the folders are still there as tabs, This PC current
        let back = Session::parse(&s.to_ini());
        assert_eq!(back.paths[..4], s.paths[..4]);
        assert_eq!(back.tab_list(0), v(&[r"D:\bad", THIS_PC]));
        assert_eq!(back.tab_list(3), v(&[r"C:\now", r"C:\t1", THIS_PC]));
        assert_eq!((back.tab[0], back.tab[3]), (1, 2));
        // a second safe start in a row adds no more This PC tabs
        let mut again = back.clone();
        assert_eq!(safe_start(&mut again), 0);
        assert_eq!(again, back);
    }

    #[test]
    fn safe_start_some() {
        let net = |p: &str| p.starts_with(r"\\");
        let mut s = Session::default(); // 2 × 2: panes 0..4 on show
        s.paths[0] = r"\\nas\a".into();
        s.paths[1] = r"C:\local".into();
        s.paths[2] = r"\\nas\a|b".into(); // a tab can't hold it: kept in the recent folders
        s.paths[3] = r"\\nas\now".into();
        s.tabs[3] = v(&[r"C:\t0", r"C:\t1"]);
        s.tab[3] = 1;
        s.paths[5] = r"\\nas\hidden".into(); // a hidden slot: left alone
        s.recent = v(&[r"C:\r"]);
        assert_eq!(safe_start_where(&mut s, net), 3);
        assert_eq!(s.paths[..4], v(&[THIS_PC, r"C:\local", THIS_PC, THIS_PC])[..]);
        assert_eq!((s.tabs[0].clone(), s.tab[0]), (v(&[r"\\nas\a", THIS_PC]), 1));
        assert!(s.tabs[1].is_empty() && s.tabs[2].is_empty());
        assert_eq!(s.recent, v(&[r"\\nas\a|b", r"C:\r"]));
        assert_eq!((s.tabs[3].clone(), s.tab[3]), (v(&[r"C:\t0", r"\\nas\now", THIS_PC]), 2));
        assert_eq!(s.paths[5], r"\\nas\hidden");
        // all local: nothing changes
        let mut l = Session::default();
        l.paths[0] = r"C:\a".into();
        let before = l.clone();
        assert_eq!(safe_start_where(&mut l, net), 0);
        assert_eq!(l, before);
    }

    #[test]
    fn hang_note_text() {
        for n in [1, 3, 12] {
            let (en, ko) = (hang_note(false, n, true), hang_note(true, n, true));
            assert!(en.contains(&format!(" {n} network folder")) && ko.contains(&format!("네트워크 폴더 {n}개")));
            assert!(hang_note(false, n, false).starts_with(&en) && hang_note(false, n, false).ends_with("(turn on View > Tabs in panes to see them)"));
            assert!(hang_note(true, n, false).starts_with(&ko) && hang_note(true, n, false).contains("보기 > 패널 탭"));
        }
    }

    #[test]
    fn safe_note_text() {
        for ko in [false, true] {
            let on = safe_note(ko, true);
            let off = safe_note(ko, false);
            assert!(off.starts_with(&on) && off.len() > on.len());
            assert!(off.contains(if ko { "보기 > 패널 탭" } else { "View > Tabs in panes" }));
            // a session file given that didn't open: its note leads the same note
            assert_eq!(safe_note_after(None, on.clone()), on);
            assert_eq!(safe_note_after(Some(""), on.clone()), on);
            let both = safe_note_after(Some("Couldn't open session file: a.grids"), on.clone());
            assert!(both.starts_with("Couldn't open session file: a.grids. ") && both.ends_with(&on));
        }
    }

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

    // Send to: Grids' shortcut is the one passing SEND_FLAG (whichever exe), and its arguments survive a write and read
    #[test]
    fn sendto_ownership() {
        let (exe, old) = (r"C:\Tools\grids.exe", r"D:\Old\grids.exe");
        let l = |t: &str, a: &str| (t.to_string(), a.to_string());
        assert!(sendto_ours(Some(&l(exe, SEND_FLAG))) && sendto_ours(Some(&l(old, &format!(" {SEND_FLAG} ")))));
        assert!(!sendto_ours(Some(&l(exe, ""))) && !sendto_ours(Some(&l(r"E:\app.exe", "--other"))));
        assert!(!sendto_ours(Some(&l("", ""))) && !sendto_ours(None)); // unreadable, or none there
        let file = std::env::temp_dir().join(format!("grids-sendto-test-{}.lnk", std::process::id()));
        // programs that are there, so the shell resolves nothing differently
        let (old, me) = (r"C:\Windows\notepad.exe", std::env::current_exe().unwrap());
        let exe = me.to_str().unwrap();
        unsafe {
            _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            assert_eq!(link_read(&file), None);
            write_link(&file, old, false, SEND_FLAG).unwrap();
            write_link(&file, exe, true, SEND_FLAG).unwrap(); // a moved Grids fixes its own
            let got = link_read(&file).unwrap();
            assert!(sendto_ours(Some(&got)) && app_path_owned(&got.0, exe), "{got:?}");
            write_link(&file, old, true, "").unwrap(); // the Start menu's way: arguments left as they were
            assert_eq!(link_read(&file).map(|(_, a)| a).as_deref(), Some(SEND_FLAG));
        }
        _ = std::fs::remove_file(&file);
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
        // written and read again, the folder waited for is the pane's and its current tab's (grids.ini and Ctrl+S)
        (s.tabs[0], s.tab[0]) = (v(&[r"C:\a", THIS_PC, r"D:\b"]), 1);
        let kept = keep_late(&s, &[(0, r"\\nas\photos".into()), (2, r"Z:\사진".into())]);
        for text in [kept.to_ini(), kept.snapshot()] {
            let back = Session::parse(&text);
            assert_eq!((back.paths[0].as_str(), back.paths[2].as_str()), (r"\\nas\photos", r"Z:\사진"));
            assert_eq!((back.tab_list(0), back.tab[0]), (v(&[r"C:\a", r"\\nas\photos", r"D:\b"]), 1));
        }
    }
}
