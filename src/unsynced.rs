use crate::*;
use windows::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, FindNextFileW, WIN32_FIND_DATAW};
use windows::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

// ---------- ⇄ menu: files not uploaded to the cloud yet ----------
// Before turning the PC off: is everything I changed in OneDrive / iCloud / Dropbox up there? Explorer shows a
// state icon per item only, so one "syncing" folder means opening its subfolders one by one. This walks the pane's
// folder and its subfolders by their listings alone (no file is opened or downloaded) and lists what Windows' cloud
// files state doesn't call in sync, the last changed first. Like the sync clients' activity list, git's "not pushed".

pub(crate) const ID_UNSYNCED: usize = 1194; // ⇄ menu (1193 is ID_PAIRS)
pub(crate) const WM_UNSYNCED: u32 = WM_APP + 83; // to main from the worker: wParam = request id; the result stays in UNSYNC
pub(crate) const UNSYNCED_CAP: usize = 200_000; // items looked at, at most
pub(crate) const UNSYNCED_SHOWN: usize = 20; // rows in the list, last changed first

// CF_PLACEHOLDER_STATE (cfapi.h). Plain numbers and GetProcAddress, never the windows crate's functions: those would
// import cldapi.dll, and Grids wouldn't start on a Windows without it.
const PLACEHOLDER: u32 = 0x1;
const IN_SYNC: u32 = 0x8;
const PARTIAL: u32 = 0x10; // a folder whose list isn't on this PC yet
const INVALID: u32 = 0xFFFF_FFFF;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Up {
    Done,
    Changed, // known to the cloud app, this version not up yet
    New,     // the cloud app hasn't taken it in yet
    Unsure,
}

pub(crate) fn up_file(state: u32, attr: u32) -> Up {
    match state {
        INVALID => Up::Unsure,
        s if s & PLACEHOLDER != 0 => if s & IN_SYNC != 0 { Up::Done } else { Up::Changed },
        _ if cloud_only(attr) => Up::Unsure, // online-only yet no placeholder: its state is being hidden from us
        _ => Up::New,
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum UpDir {
    Enter,
    Skip,
    Unlisted, // its list isn't on this PC yet
    Unsure,
}

// Not organize.rs keep_dir: every synced folder is a reparse point too. Skipped: hidden or system ones, links and
// junctions (name surrogates), and folders not listed on this PC yet (walking in would download the list).
pub(crate) fn up_dir(state: u32, attr: u32, tag: u32) -> UpDir {
    if attr & (0x2 | 0x4) != 0 || attr & 0x400 != 0 && tag & 0x2000_0000 != 0 {
        UpDir::Skip
    } else if state == INVALID || state & PLACEHOLDER == 0 && attr & (0x1000 | 0x4_0000 | 0x40_0000) != 0 {
        UpDir::Unsure
    } else if state & PARTIAL != 0 {
        UpDir::Unlisted
    } else {
        UpDir::Enter
    }
}

// Files sync apps leave out on purpose or that are gone in a moment.
pub(crate) fn up_skip(name: &str, attr: u32) -> bool {
    let n = name.to_lowercase();
    attr & 0x6 == 0x6 || n == "desktop.ini" || n.starts_with("~$") || n.ends_with(".tmp")
}

#[derive(Clone, Debug)]
pub(crate) struct Late {
    pub(crate) path: PathBuf,
    pub(crate) size: u64,
    pub(crate) when: u64, // last written, a UTC FILETIME
    pub(crate) new: bool,
}

#[derive(Debug, Default)]
pub(crate) struct UpScan {
    pub(crate) late: Vec<Late>, // last changed first
    pub(crate) files: usize,    // files looked at
    pub(crate) unread: usize,   // folders that couldn't be read
    pub(crate) unsure: usize,   // files whose state isn't known
    pub(crate) partial: bool,   // stopped at the cap
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum UpFail {
    Unsupported, // not a Windows cloud files folder (Google Drive's own drive, an old client)
    Blind,       // this Windows has no such state, or hides it from this thread
}

// The newest request only, as undelete.rs' UndelJob.
struct UnsyncJob {
    id: usize,
    src: usize,
    dir: String,
    got: Option<(usize, std::result::Result<UpScan, UpFail>)>,
}

static UNSYNC: Mutex<UnsyncJob> = Mutex::new(UnsyncJob { id: 0, src: 0, dir: String::new(), got: None });

fn unsync_job() -> std::sync::MutexGuard<'static, UnsyncJob> {
    UNSYNC.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn dir_name(dir: &str) -> &str {
    base_name(dir.trim_end_matches('\\'))
}

pub(crate) fn up_fail_text(f: UpFail, ko: bool) -> &'static str {
    match (f, ko) {
        (UpFail::Unsupported, false) => "This cloud app doesn't tell Windows what has been uploaded",
        (UpFail::Unsupported, true) => "이 클라우드 앱은 업로드 상태를 알려 주지 않음",
        (UpFail::Blind, false) => "Couldn't check what is uploaded: Windows doesn't give the sync state here",
        (UpFail::Blind, true) => "업로드 상태를 확인 못 함: Windows가 동기화 상태를 알려 주지 않음",
    }
}

// What a cloud_walk didn't see: past the cap, folders that couldn't be read.
pub(crate) fn walk_gaps(partial: bool, unread: usize, ko: bool) -> Vec<String> {
    let mut v = Vec::new();
    if partial {
        let cap = group_digits(UNSYNCED_CAP as u64);
        v.push(if ko { format!("앞 {cap}개 항목만 확인") } else { format!("only the first {cap} items checked") });
    }
    match unread {
        0 => {}
        n if ko => v.push(format!("못 읽은 폴더 {n}개")),
        n => v.push(format!("{n} folder{} not read", if n == 1 { "" } else { "s" })),
    }
    v
}

// What wasn't checked, "" when everything was: then, and only then, "all uploaded" may be said.
pub(crate) fn up_gaps(s: &UpScan, ko: bool) -> String {
    let mut v = walk_gaps(s.partial, s.unread, ko);
    match s.unsure {
        0 => {}
        n if ko => v.push(format!("확인 못 한 파일 {n}개")),
        n => v.push(format!("{n} file{} unknown", if n == 1 { "" } else { "s" })),
    }
    v.join(" · ")
}

// Nothing found. The folder by its name, not "this folder": the pane may show another one by now.
pub(crate) fn up_none_text(dir: &str, s: &UpScan, ko: bool) -> String {
    let (name, gaps) = (dir_name(dir), up_gaps(s, ko));
    match (gaps.is_empty(), s.files, ko) {
        (false, _, false) => format!("{name}: none found waiting, but not everything was checked · {gaps}"),
        (false, _, true) => format!("{name}: 안 올라간 파일을 못 찾았지만 다 확인하지는 못함 · {gaps}"),
        (true, 0, false) => format!("{name}: no files on this PC to check"),
        (true, 0, true) => format!("{name}: 이 PC에 확인할 파일이 없음"),
        (true, _, false) => format!("All files in {name} are uploaded to the cloud (by Windows' sync state)"),
        (true, _, true) => format!("{name} 폴더의 파일은 모두 클라우드에 올라가 있음 (Windows 동기화 상태 기준)"),
    }
}

pub(crate) fn up_title(s: &UpScan, ko: bool) -> String {
    let (n, size) = (s.late.len(), human(s.late.iter().map(|l| l.size).sum()));
    let gaps = Some(up_gaps(s, ko)).filter(|g| !g.is_empty()).map_or(String::new(), |g| format!(" · {g}"));
    match (ko, n) {
        (true, _) => format!("아직 안 올라간 파일 {n}개 ({size}){gaps}"),
        (false, 1) => format!("1 file not uploaded yet ({size}){gaps}"),
        (false, _) => format!("{n} files not uploaded yet ({size}){gaps}"),
    }
}

// "sub\report.docx · 2.1 MB · changed": the path below the pane's folder; a '&' stays a letter.
pub(crate) fn up_row(l: &Late, dir: &str, ko: bool) -> String {
    let rel = l.path.strip_prefix(dir).unwrap_or(&l.path).to_string_lossy().replace('/', "\\");
    let kind = match (l.new, ko) {
        (true, false) => "new",
        (true, true) => "새 파일",
        (false, false) => "changed",
        (false, true) => "바뀜",
    };
    format!("{} · {} · {kind}", mid_cut(&rel, 80), human(l.size)).replace('&', "&&")
}

// The pane moved on (or Grids isn't in front) meanwhile: said, not popped up.
pub(crate) fn up_later_text(n: usize, dir: &str, ko: bool) -> String {
    let name = dir_name(dir);
    match (ko, n) {
        (true, _) => format!("{name}에 아직 안 올라간 파일 {n}개 · Ctrl+M, ^ 로 보기"),
        (false, 1) => format!("1 file in {name} isn't uploaded yet · Ctrl+M, ^ shows it"),
        (false, _) => format!("{n} files in {name} aren't uploaded yet · Ctrl+M, ^ lists them"),
    }
}

// The cloud folder `dir` is in, from the toolbar's cloud buttons: no disk access.
pub(crate) unsafe fn cloud_root(dir: &str) -> Option<CloudReg> {
    app(|a| cloud_mark(dir, a.clouds.iter().map(|c| c.reg.path.as_str())).map(|k| a.clouds[k].reg.clone()))
}

pub(crate) unsafe fn unsynced_menu(menu: HMENU, here: &str) {
    let flags = if cloud_root(here).is_some() { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_UNSYNCED, &HSTRING::from(tr2(M_UNSYNCED)));
}

// Picked from the ⇄ menu: the folder the pane shows now, walked on a worker thread.
pub(crate) unsafe fn unsynced_pick(src: usize) {
    let (dir, main) = app(|a| (a.s.paths[src].clone(), a.main.0 as isize));
    let Some(root) = cloud_root(&dir) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let id = {
        let mut j = unsync_job();
        j.id += 1;
        (j.src, j.dir, j.got) = (src, dir.clone(), None);
        j.id
    };
    set_note(tr("Looking for files not uploaded yet…", "아직 안 올라간 파일을 찾는 중…").into());
    // left detached, as undelete_pick's: it only reads
    let job = std::thread::Builder::new().spawn(move || {
        let got = up_scan(&dir, &root.path, UNSYNCED_CAP);
        let mut j = unsync_job();
        if j.id == id {
            j.got = Some((id, got));
            drop(j);
            _ = PostMessageW(Some(HWND(main as _)), WM_UNSYNCED, WPARAM(id), LPARAM(0));
        }
    });
    if job.is_err() {
        _ = MessageBeep(MB_ICONWARNING);
    }
}

pub(crate) type RootInfoFn = unsafe extern "system" fn(PCWSTR, i32, *mut i64, u32, *mut u32) -> HRESULT;
pub(crate) type StateFn = unsafe extern "system" fn(*const WIN32_FIND_DATAW) -> u32;
type ModeFn = unsafe extern "system" fn(i8) -> i8;

// Worker thread only: from here on this thread sees placeholders as they are (PHCM_EXPOSE_PLACEHOLDERS). Without
// that Windows may show them as plain files, and every one would look new; so no such call, no walk.
pub(crate) unsafe fn up_api() -> Option<(RootInfoFn, StateFn)> {
    let mode = GetProcAddress(GetModuleHandleW(w!("ntdll.dll")).ok()?, s!("RtlSetThreadPlaceholderCompatibilityMode"))?;
    if std::mem::transmute::<_, ModeFn>(mode)(2) < 0 {
        return None;
    }
    let cld = LoadLibraryExW(w!("cldapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
    let info = GetProcAddress(cld, s!("CfGetSyncRootInfoByPath"))?;
    let state = GetProcAddress(cld, s!("CfGetPlaceholderStateFromFindData"))?;
    Some((std::mem::transmute::<_, RootInfoFn>(info), std::mem::transmute::<_, StateFn>(state)))
}

// Whether Windows' cloud files know the folder.
pub(crate) unsafe fn synced(info: RootInfoFn, p: &str) -> bool {
    // CF_SYNC_ROOT_INFO_BASIC: one 8-byte file id
    let (p, mut id, mut n) = (HSTRING::from(long_path(p)), 0i64, 0u32);
    info(PCWSTR(p.as_ptr()), 0, &mut id, 8, &mut n).is_ok()
}

unsafe fn up_scan(dir: &str, root: &str, cap: usize) -> std::result::Result<UpScan, UpFail> {
    let (info, state) = up_api().ok_or(UpFail::Blind)?;
    // the cloud folder itself is asked too: a folder just made in it may not answer yet
    if !synced(info, dir) && !synced(info, root) {
        return Err(UpFail::Unsupported);
    }
    Ok(up_walk(dir, cap, state))
}

unsafe fn up_walk(top: &str, cap: usize, state: StateFn) -> UpScan {
    let mut s = UpScan::default();
    let walk = cloud_walk(top, cap, state, |_| true, |dir, files| {
        for f in files.iter().filter(|f| !up_skip(&f.name, f.attr)) {
            s.files += 1;
            match up_file(f.state, f.attr) {
                Up::Done => {}
                Up::Unsure => s.unsure += 1,
                up => s.late.push(Late { path: dir.join(&f.name), size: f.size, when: f.when, new: up == Up::New }),
            }
        }
    });
    (s.unread, s.partial) = (walk.unread, walk.partial);
    s.late.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| a.path.cmp(&b.path)));
    s
}

// A file as its folder's listing has it.
pub(crate) struct Listed {
    pub(crate) name: String,
    pub(crate) attr: u32,
    pub(crate) state: u32,
    pub(crate) size: u64,
    pub(crate) when: u64, // last written, a UTC FILETIME
    pub(crate) made: u64,
    pub(crate) opened: u64, // Windows may not keep this one up to date (freeup.rs opened_kept)
}

pub(crate) fn listed(d: &WIN32_FIND_DATAW, name: String, state: u32) -> Listed {
    let size = (d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64;
    let [when, made, opened] = [d.ftLastWriteTime, d.ftCreationTime, d.ftLastAccessTime].map(ft_u64);
    Listed { name, attr: d.dwFileAttributes, state, size, when, made, opened }
}

#[derive(Debug, Default)]
pub(crate) struct CloudWalk {
    pub(crate) unread: usize,   // folders that couldn't be read
    pub(crate) unlisted: usize, // folders passed over: their list isn't on this PC
    pub(crate) partial: bool,   // stopped at the cap
}

// `top` and its subfolders by their listings alone, by up_dir's rules (also conflicts.rs, recent_changes.rs, long_paths.rs, freeup.rs).
// `each` gets a folder and its files once it is read, also one cut short by the cap or an error. `state` comes from up_api, on
// this thread. `enter` is asked right before a subfolder is read, not when it is found: a no to all ends the walk soon.
pub(crate) unsafe fn cloud_walk(top: &str, cap: usize, state: StateFn, enter: impl Fn(&Path) -> bool, mut each: impl FnMut(&Path, &[Listed])) -> CloudWalk {
    let (mut w, mut seen, mut todo) = (CloudWalk::default(), 0, vec![PathBuf::from(top)]);
    // FindFirstFileW, not read_dir: that one doesn't hand out the reparse tag
    while let Some(dir) = todo.pop().filter(|_| !w.partial) {
        if dir != Path::new(top) && !enter(&dir) {
            continue;
        }
        let mut d = WIN32_FIND_DATAW::default();
        let Ok(find) = FindFirstFileW(&HSTRING::from(long_path(&dir.join("*").to_string_lossy())), &mut d) else {
            w.unread += 1;
            continue;
        };
        let mut files = Vec::new();
        loop {
            let name = String::from_utf16_lossy(d.cFileName.split(|&c| c == 0).next().unwrap_or_default());
            if name != "." && name != ".." {
                if seen == cap {
                    w.partial = true;
                    break;
                }
                seen += 1;
                let (attr, state) = (d.dwFileAttributes, state(&d));
                if attr & 0x10 != 0 {
                    match up_dir(state, attr, d.dwReserved0) {
                        UpDir::Enter => todo.push(dir.join(&name)),
                        UpDir::Unsure => w.unread += 1,
                        UpDir::Unlisted => w.unlisted += 1,
                        UpDir::Skip => {}
                    }
                } else {
                    files.push(listed(&d, name, state));
                }
            }
            if let Err(e) = FindNextFileW(find, &mut d) {
                if e.code() != ERROR_NO_MORE_FILES.to_hresult() {
                    w.unread += 1; // the rest of this folder wasn't seen
                }
                break;
            }
        }
        _ = FindClose(find);
        each(&dir, &files);
    }
    w
}

// WM_UNSYNCED: the walk is done. The list pops up on the same terms as undelete_msg's.
pub(crate) unsafe fn unsynced_msg(id: usize) {
    let (src, dir, got) = {
        let mut j = unsync_job();
        match j.got.take() {
            Some((k, got)) if k == id && j.id == id => (j.src, j.dir.clone(), got),
            _ => return,
        }
    };
    let ko = KO.load(Ordering::Relaxed);
    let scan = match got {
        Ok(s) => s,
        Err(f) => return warn(up_fail_text(f, ko).into()),
    };
    if scan.late.is_empty() {
        let text = up_none_text(&dir, &scan, ko);
        return if up_gaps(&scan, ko).is_empty() { set_note(text) } else { warn(text) };
    }
    let main = app(|a| a.main);
    let pane = app(|a| a.panes[src].as_ref().map(|p| p.hwnd).filter(|_| same_dir(&a.s.paths[src], &dir) && !a.sizing));
    let (enabled, menu, _) = hold_state(main);
    match pane {
        Some(h) if GetForegroundWindow() == main && enabled && !menu => unsynced_list(h, src, &dir, &scan),
        _ => set_note(up_later_text(scan.late.len(), &dir, ko)),
    }
}

// A pick opens that file's folder in the pane with the file selected.
unsafe fn unsynced_list(h: HWND, src: usize, dir: &str, scan: &UpScan) {
    let ko = KO.load(Ordering::Relaxed);
    let name = |l: &Late| l.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let pick = cloud_files_menu(h, src, &up_title(scan, ko), scan.late.iter().map(|l| (name(l), up_row(l, dir, ko))));
    if let Some(l) = pick.and_then(|k| scan.late.get(k)) {
        if let Some(to) = l.path.parent() {
            show_in_pane(src, to.to_string_lossy().into_owned(), Some(name(l)));
        }
    }
}

// The list under the pane's ⇄ button (also conflicts.rs'): per row the file's name, for its icon, and the text; only
// the first UNSYNCED_SHOWN are put up. Returns the row picked.
pub(crate) unsafe fn cloud_files_menu(h: HWND, src: usize, title: &str, rows: impl ExactSizeIterator<Item = (String, String)>) -> Option<usize> {
    let menu = CreatePopupMenu().ok()?;
    let mut icons = MenuIcons::new(app(|a| a.dpi)); // dropped after DestroyMenu
    _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(title));
    _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let n = rows.len();
    for (k, (name, text)) in rows.take(UNSYNCED_SHOWN).enumerate() {
        _ = AppendMenuW(menu, MF_STRING, k + 1, &HSTRING::from(text));
        icons.put(menu, k + 1, type_icon(&name, false)); // by its type: no disk access
    }
    if n > UNSYNCED_SHOWN {
        _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(undel_more(n - UNSYNCED_SHOWN, KO.load(Ordering::Relaxed))));
    }
    let mut at = POINT::default();
    let mut rc = RECT::default();
    match pane_ctl(src, ID_OPEN_IN) {
        Some(b) if GetWindowRect(b, &mut rc).is_ok() && rc.right > rc.left => at = POINT { x: rc.left, y: rc.bottom },
        _ => _ = GetCursorPos(&mut at),
    }
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, at.x, at.y, None, h, None).0 as usize;
    // picked with Enter: its auto-repeats would open a file in the list
    if GetKeyState(VK_RETURN.0 as i32) < 0 {
        app(|a| a.held = Some(VK_RETURN.0));
    }
    _ = DestroyMenu(menu);
    drop(icons);
    pick.checked_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsynced_verdicts() {
        assert_eq!(up_file(PLACEHOLDER | IN_SYNC, 0x420), Up::Done);
        assert_eq!(up_file(PLACEHOLDER | IN_SYNC | PARTIAL, 0x40_0420), Up::Done); // online-only
        assert_eq!(up_file(PLACEHOLDER, 0x420), Up::Changed);
        assert_eq!(up_file(0, 0x20), Up::New);
        assert_eq!(up_file(0, 0x40_0020), Up::Unsure); // online-only with its state hidden: never "new"
        assert_eq!(up_file(INVALID, 0x20), Up::Unsure);

        let cloud = 0x9000_001A; // IO_REPARSE_TAG_CLOUD
        assert_eq!(up_dir(PLACEHOLDER | IN_SYNC, 0x410, cloud), UpDir::Enter); // a synced folder is a reparse point
        assert_eq!(up_dir(PLACEHOLDER, 0x410, cloud), UpDir::Enter);
        assert_eq!(up_dir(0, 0x10, 0), UpDir::Enter); // made just now
        assert_eq!(up_dir(PLACEHOLDER | IN_SYNC | PARTIAL, 0x40_0410, cloud), UpDir::Unlisted);
        assert_eq!(up_dir(0, 0x410, 0xA000_0003), UpDir::Skip); // junction
        assert_eq!(up_dir(0, 0x410, 0xA000_000C), UpDir::Skip); // symbolic link
        assert_eq!((up_dir(0, 0x12, 0), up_dir(0, 0x14, 0)), (UpDir::Skip, UpDir::Skip));
        assert_eq!((up_dir(INVALID, 0x10, 0), up_dir(0, 0x40_0010, 0)), (UpDir::Unsure, UpDir::Unsure));

        for (name, attr) in [("Desktop.ini", 0x20), ("~$report.docx", 0x22), ("a.TMP", 0x20), ("Thumbs.db", 0x26)] {
            assert!(up_skip(name, attr), "{name}");
        }
        assert!(!up_skip("report.docx", 0x20) && !up_skip(".env", 0x22));
    }

    #[test]
    fn unsynced_texts() {
        let dir = r"C:\Users\me\OneDrive\Docs";
        let ok = UpScan { files: 3, ..Default::default() };
        assert_eq!(up_none_text(dir, &ok, true), "Docs 폴더의 파일은 모두 클라우드에 올라가 있음 (Windows 동기화 상태 기준)");
        assert!(up_none_text(dir, &ok, false).starts_with("All files in Docs are uploaded"));
        // "all uploaded" is never said with nothing looked at or anything left unchecked
        let gaps = [
            UpScan::default(),
            UpScan { files: 3, unread: 1, ..Default::default() },
            UpScan { files: 3, unsure: 2, ..Default::default() },
            UpScan { files: 3, partial: true, ..Default::default() },
        ];
        for s in &gaps {
            assert!(!up_none_text(dir, s, false).contains("All files") && !up_none_text(dir, s, true).contains("모두"), "{s:?}");
        }
        assert_eq!(up_gaps(&gaps[1], false), "1 folder not read");
        assert_eq!(up_gaps(&gaps[3], true), "앞 200,000개 항목만 확인");
        let l = Late { path: PathBuf::from(format!(r"{dir}\R&D")), size: 2048, when: 1, new: true };
        assert_eq!(up_row(&l, dir, false).rsplit('\\').next().unwrap(), "R&&D · 2.0 KB · new");
        assert!(up_row(&Late { new: false, ..l.clone() }, dir, true).ends_with("2.0 KB · 바뀜"));
        let s = UpScan { late: vec![l.clone(), l], files: 5, unsure: 2, ..Default::default() };
        assert_eq!(up_title(&s, true), "아직 안 올라간 파일 2개 (4.0 KB) · 확인 못 한 파일 2개");
        assert_eq!(up_title(&s, false), "2 files not uploaded yet (4.0 KB) · 2 files unknown");
    }

    #[repr(C)]
    struct Registration {
        size: u32,
        name: PCWSTR,
        version: PCWSTR,
        root_id: *const u8,
        root_id_len: u32,
        file_id: *const u8,
        file_id_len: u32,
        provider: GUID,
    }
    type RegisterFn = unsafe extern "system" fn(PCWSTR, *const Registration, *const [u32; 6], i32) -> HRESULT;
    type UnregisterFn = unsafe extern "system" fn(PCWSTR) -> HRESULT;
    type ConvertFn = unsafe extern "system" fn(HANDLE, *const u8, u32, i32, *mut i64, *mut u8) -> HRESULT;

    // Unregistered and removed on a panic too.
    struct Root(PathBuf, UnregisterFn);
    impl Drop for Root {
        fn drop(&mut self) {
            unsafe { _ = (self.1)(PCWSTR(HSTRING::from(self.0.join("cloud").as_path()).as_ptr())) };
            _ = std::fs::remove_dir_all(&self.0);
        }
    }

    // A test sync root in the temp folder: a synced file, one changed since, a new one in a subfolder, a junction to
    // a folder with another file. Where this Windows can't register one, the test is skipped, not failed.
    #[test]
    fn unsynced_real_files() {
        use std::os::windows::io::AsRawHandle;
        let base = std::env::temp_dir().join(format!("grids-unsynced-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&base);
        let top = base.join("cloud");
        std::fs::create_dir_all(top.join("sub")).unwrap();
        std::fs::create_dir_all(base.join("other")).unwrap();
        for f in [r"cloud\synced.txt", r"cloud\edited.txt", r"cloud\sub\new.txt", r"other\far.txt"] {
            std::fs::write(base.join(f), b"hello").unwrap();
        }
        unsafe {
            let find = |name: PCSTR| LoadLibraryExW(w!("cldapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok().and_then(|m| GetProcAddress(m, name));
            let (Some(reg), Some(unreg), Some(conv)) = (find(s!("CfRegisterSyncRoot")), find(s!("CfUnregisterSyncRoot")), find(s!("CfConvertToPlaceholder"))) else {
                _ = std::fs::remove_dir_all(&base);
                return println!("skipped: no cldapi.dll");
            };
            let (reg, conv) = (std::mem::transmute::<_, RegisterFn>(reg), std::mem::transmute::<_, ConvertFn>(conv));
            let _root = Root(base.clone(), std::mem::transmute::<_, UnregisterFn>(unreg));
            let r = Registration {
                size: size_of::<Registration>() as u32,
                name: w!("GridsTest"),
                version: w!("1"),
                root_id: std::ptr::null(),
                root_id_len: 0,
                file_id: std::ptr::null(),
                file_id_len: 0,
                provider: GUID::from_u128(0x7B1F0C52_93D4_4E0B_8C55_6A1D2E3F4A5B),
            };
            // CF_SYNC_POLICIES: size, hydration FULL, population ALWAYS_FULL, in-sync by last write, no hard links, default
            let hr = reg(PCWSTR(HSTRING::from(top.as_path()).as_ptr()), &r, &[24, 2, 3, 0x100, 0, 0], 0);
            if hr.is_err() {
                return println!("skipped: CfRegisterSyncRoot {hr:?}");
            }
            for f in ["synced.txt", "edited.txt"] {
                let file = std::fs::OpenOptions::new().read(true).write(true).open(top.join(f)).unwrap();
                let hr = conv(HANDLE(file.as_raw_handle()), b"id".as_ptr(), 2, 1 /* MARK_IN_SYNC */, std::ptr::null_mut(), std::ptr::null_mut());
                if hr.is_err() {
                    return println!("skipped: CfConvertToPlaceholder {hr:?}");
                }
            }
            // appended, not written anew: replacing the file could leave a plain one, not a changed placeholder
            let edited = std::fs::OpenOptions::new().append(true).open(top.join("edited.txt")).and_then(|mut f| std::io::Write::write_all(&mut f, b" again"));
            let link = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(top.join("link")).arg(base.join("other")).output();
            println!("edited {edited:?}, junction {:?}", link.map(|o| o.status));

            let top_s = top.to_string_lossy().into_owned();
            let s = up_scan(&top_s, &top_s, UNSYNCED_CAP).expect("a registered sync root");
            let got = |f: &str| s.late.iter().find(|l| l.path == top.join(f)).map(|l| l.new);
            assert_eq!((s.files, s.unread, s.unsure, s.partial), (3, 0, 0, false), "{s:?}"); // the junction not followed
            assert_eq!((got("synced.txt"), got(r"sub\new.txt")), (None, Some(true)), "{s:?}");
            match got("edited.txt") {
                None => println!("skipped: the change didn't clear the in-sync state here"),
                kind => assert_eq!(kind, Some(false), "{s:?}"),
            }
            assert!(up_scan(&top_s, &top_s, 1).unwrap().partial);
            // freeup.rs takes the uploaded file, never the new one
            let free = free_scan(&top_s, UNSYNCED_CAP, up_api().unwrap().1, Old { before: u64::MAX, opened: false });
            let has = |f: &str| free.plan.iter().any(|p| p.path == top.join(f));
            assert_eq!((has("synced.txt"), has(r"sub\new.txt")), (true, false), "{free:?}");
        }
    }
}
