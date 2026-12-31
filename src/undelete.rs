use crate::*;

// ---------- ⇄ menu: put back what was deleted from this folder ----------
// Getting a file deleted by mistake back means opening the whole Recycle Bin and reading its Original Location
// column across every drive and date; Ctrl+Z only undoes the last delete made in Explorer. This lists only the
// items deleted from the pane's folder, newest first, and puts the one picked (or all of them) back where it was,
// by the bin's own "Restore" (Windows shows its name clash and progress windows). Like Finder's "Put Back",
// Directory Opus' / XYplorer's original location in the bin, a browser's "Recently closed tabs".

pub(crate) const ID_UNDELETE: usize = 1171; // ⇄ menu (1170 is TIMER_PANE_FX, 1169 ID_UNBLOCK)
pub(crate) const WM_UNDELETE: u32 = WM_APP + 78; // to main from the worker: wParam = request id; the list stays in UNDEL
pub(crate) const UNDELETE_SCAN: usize = 5000; // Recycle Bin items looked at, at most
pub(crate) const UNDELETE_SHOWN: usize = 20; // rows in the list, newest first
const ID_UNDEL_ALL: usize = 1000; // the list's own numbers (TPM_RETURNCMD): rows 1..=UNDELETE_SHOWN, then this
const CMIC_MASK_NOASYNC: u32 = 0x100; // shobjidl.h: InvokeCommand returns once the command is done

// System.Recycle.DeletedFrom (the folder it was in) and System.Recycle.DateDeleted
const PKEY_DELETED_FROM: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9B174B33_40FF_11D2_A27E_00C04FC30871), pid: 2 };
const PKEY_DATE_DELETED: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9B174B33_40FF_11D2_A27E_00C04FC30871), pid: 3 };

// One Recycle Bin item deleted from the folder asked about.
#[derive(Clone, Debug, Default)]
pub(crate) struct Gone {
    pub(crate) name: String,  // as the bin shows it (no extension when Windows hides them)
    pub(crate) when: u64,     // deleted at, a UTC FILETIME; 0 unknown
    pub(crate) path: String,  // its $R… file in the bin; "" when it has none
    pub(crate) folder: bool,  // a folder (not a ZIP)
    pub(crate) pidl: Vec<u8>, // its absolute ID list: only bytes cross threads, never a COM object
}

#[derive(Debug, Default)]
pub(crate) struct BinScan {
    pub(crate) items: Vec<Gone>, // all those from the folder, newest first
    pub(crate) seen: usize,      // bin items looked at
    pub(crate) placed: usize,    // of those, with an original location read
    pub(crate) partial: bool,    // stopped at UNDELETE_SCAN
}

// The newest request only: id moves on every ask; a scan is kept only for the current id.
struct UndelJob {
    id: usize,
    src: usize,
    dir: String,
    got: Option<(usize, Option<BinScan>)>, // None inside: the bin couldn't be read
}

static UNDEL: Mutex<UndelJob> = Mutex::new(UndelJob { id: 0, src: 0, dir: String::new(), got: None });

fn undel_job() -> std::sync::MutexGuard<'static, UndelJob> {
    UNDEL.lock().unwrap_or_else(|e| e.into_inner())
}

// Deleted from `dir`: case and a trailing '\' aside (a drive's root is "C:\" both ways). No location: never.
pub(crate) fn deleted_here(from: &str, dir: &str) -> bool {
    !from.is_empty() && same_dir(from, dir)
}

// Newest first; unknown dates last, then by name.
pub(crate) fn undel_sort(v: &mut [Gone]) {
    v.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
}

// Why nothing is listed. Closed: the bin itself couldn't be opened or listed; Unreadable: items there but no
// original location read from any (another Windows' keys); Partial: stopped at the cap with none from here among
// those seen.
#[derive(Debug, PartialEq)]
pub(crate) enum Nothing {
    Closed,
    Unreadable,
    Partial,
    None,
}

pub(crate) fn undel_nothing(seen: usize, placed: usize, partial: bool) -> Nothing {
    if seen > 0 && placed == 0 {
        Nothing::Unreadable
    } else if partial {
        Nothing::Partial
    } else {
        Nothing::None
    }
}

pub(crate) fn undel_nothing_text(k: Nothing, ko: bool) -> String {
    let cap = group_digits(UNDELETE_SCAN as u64);
    match (k, ko) {
        (Nothing::None, false) => "Nothing deleted from this folder is in the Recycle Bin".into(),
        (Nothing::None, true) => "이 폴더에서 지운 항목이 휴지통에 없음".into(),
        (Nothing::Partial, false) => format!("None from this folder in the Recycle Bin's first {cap} items (only part looked at)"),
        (Nothing::Partial, true) => format!("휴지통 앞 {cap}개 중에는 이 폴더에서 지운 항목이 없음 (일부만 살핌)"),
        (Nothing::Unreadable, false) => "Can't read the Recycle Bin: its items' original locations are unknown".into(),
        (Nothing::Unreadable, true) => "휴지통을 읽을 수 없음: 항목의 원래 위치를 알 수 없음".into(),
        (Nothing::Closed, false) => "Can't open the Recycle Bin to look through it".into(),
        (Nothing::Closed, true) => "휴지통을 열어 살필 수 없음".into(),
    }
}

// minutes between two FILETIMEs (a later `when` than `now`, a clock moved back: just now)
pub(crate) fn minutes(now: u64, when: u64) -> u64 {
    now.saturating_sub(when) / 600_000_000
}

// "report.docx · 5 min ago": one row of the list; a '&' in the name stays a letter.
pub(crate) fn undel_row(name: &str, when: u64, now: u64, ko: bool) -> String {
    let name = name.replace('&', "&&");
    if when == 0 || now == 0 {
        return name;
    }
    format!("{name} · {}", ago_text(minutes(now, when), ko))
}

pub(crate) fn undel_title(partial: bool, ko: bool) -> String {
    let mut t = tr_ko(ko, "Deleted from this folder, newest first:", "이 폴더에서 지운 항목 (최근 순):").to_string();
    if partial {
        t.push_str(tr_ko(ko, "  (only part of the Recycle Bin looked at)", "  (휴지통 일부만 살핌)"));
    }
    t
}

pub(crate) fn undel_more(n: usize, ko: bool) -> String {
    if ko { format!("… 외 {n}개") } else { format!("… and {n} more") }
}

// Last, under a line: Ctrl+M, -, Enter never puts everything back at once.
pub(crate) fn undel_all_label(n: usize, ko: bool) -> String {
    if ko { format!("모두 되살리기(&A) ({n}개)") } else { format!("Restore &all ({n})") }
}

// Asked first when "all" means more than the rows shown.
pub(crate) fn undel_ask_text(n: usize, ko: bool) -> String {
    if ko {
        format!("이 폴더에서 지운 항목 {n}개를 모두 휴지통에서 원래 자리로 되살릴까요?")
    } else {
        format!("Put all {n} items deleted from this folder back from the Recycle Bin?")
    }
}

// What really came back (its bin file gone), not what was asked for.
pub(crate) fn undel_done_text(n: usize, first: &str, ko: bool) -> String {
    let more = if n > 1 { "…" } else { "" };
    match (ko, n) {
        (true, _) => format!("{n}개 되살림 · {first}{more}"),
        (false, 1) => format!("Restored 1 item · {first}"),
        (false, _) => format!("Restored {n} items · {first}{more}"),
    }
}

// The pane moved on (or Grids isn't in front) while the bin was read: said, not popped up.
pub(crate) fn undel_later_text(n: usize, dir: &str, ko: bool) -> String {
    let name = base_name(dir.trim_end_matches('\\'));
    match (ko, n) {
        (true, _) => format!("{name}에서 지운 항목 {n}개가 휴지통에 있음 · Ctrl+M, - 로 되살리기"),
        (false, 1) => format!("1 item deleted from {name} is in the Recycle Bin · Ctrl+M, - restores"),
        (false, _) => format!("{n} items deleted from {name} are in the Recycle Bin · Ctrl+M, - restores"),
    }
}

fn tr_ko(ko: bool, en: &'static str, k: &'static str) -> &'static str {
    if ko { k } else { en }
}

// The name to select once it is back: with file extensions hidden the bin shows "report" for report.docx, and
// the view would never find that name. The $R file in the bin keeps the extension; added when the name lacks it.
pub(crate) fn pick_name(shown: &str, bin_path: &str, folder: bool) -> String {
    let ext = Path::new(bin_path).extension().map(|x| x.to_string_lossy().into_owned()).filter(|x| !x.is_empty());
    match ext {
        Some(x) if !folder && !shown.to_lowercase().ends_with(&format!(".{}", x.to_lowercase())) => format!("{shown}.{x}"),
        _ => shown.to_string(),
    }
}

pub(crate) fn now_ft() -> u64 {
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    unix.map_or(0, |d| (d.as_nanos() / 100) as u64 + 116_444_736_000_000_000)
}

// "Restore items deleted from here…": live for a folder on disk (or a share) only.
pub(crate) unsafe fn undelete_menu(menu: HMENU, here: &str) {
    let flags = if is_fs(here) { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_UNDELETE, &HSTRING::from(tr2(M_UNDELETE)));
}

// Picked from the ⇄ menu: the folder the pane shows now; the bin is read on a worker thread.
pub(crate) unsafe fn undelete_pick(src: usize) {
    let (dir, main) = app(|a| (a.s.paths[src].clone(), a.main.0 as isize));
    if !is_fs(&dir) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let id = {
        let mut j = undel_job();
        j.id += 1;
        (j.src, j.dir, j.got) = (src, dir.clone(), None);
        j.id
    };
    set_note(tr("Looking through the Recycle Bin…", "휴지통 살피는 중…").into());
    // left detached (not keep_job): it only reads, so closing Grids needn't wait for a big bin to be looked through
    let job = std::thread::Builder::new().spawn(move || {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let got = bin_scan(&dir, UNDELETE_SCAN);
        if com {
            CoUninitialize();
        }
        let mut j = undel_job();
        if j.id == id {
            j.got = Some((id, got));
            drop(j);
            _ = PostMessageW(Some(HWND(main as _)), WM_UNDELETE, WPARAM(id), LPARAM(0));
        }
    });
    if job.is_err() {
        _ = MessageBeep(MB_ICONWARNING);
    }
}

// Worker thread: the bin's items, up to `cap`, those deleted from `dir` kept. None: the bin can't be read.
unsafe fn bin_scan(dir: &str, cap: usize) -> Option<BinScan> {
    let bin: IShellItem = SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None).ok()?;
    let all: IEnumShellItems = bin.BindToHandler(None, &BHID_EnumItems).ok()?;
    let mut s = BinScan::default();
    loop {
        let (mut one, mut n) = ([None], 0u32);
        if all.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
            break;
        }
        let Some(it) = one[0].take() else { break };
        if s.seen == cap {
            s.partial = true;
            break;
        }
        s.seen += 1;
        let Ok(it2) = it.cast::<IShellItem2>() else { continue };
        let from = it2.GetString(&PKEY_DELETED_FROM).map(|p| pwstr(p)).unwrap_or_default();
        if from.is_empty() {
            continue;
        }
        s.placed += 1;
        if !deleted_here(&from, dir) {
            continue;
        }
        let Some(pidl) = pidl_bytes(&it) else { continue };
        let ft = it2.GetFileTime(&PKEY_DATE_DELETED).ok();
        let attr = it.GetAttributes(SFGAO_FOLDER | SFGAO_STREAM).map_or(0, |a| a.0);
        s.items.push(Gone {
            name: it.GetDisplayName(SIGDN_NORMALDISPLAY).map(|p| pwstr(p)).unwrap_or_default(),
            when: ft.map_or(0, |t| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64),
            path: it.GetDisplayName(SIGDN_FILESYSPATH).map(|p| pwstr(p)).unwrap_or_default(),
            folder: attr & SFGAO_FOLDER.0 != 0 && attr & SFGAO_STREAM.0 == 0,
            pidl,
        });
    }
    undel_sort(&mut s.items);
    Some(s)
}

pub(crate) unsafe fn pidl_bytes(it: &IShellItem) -> Option<Vec<u8>> {
    let p = SHGetIDListFromObject(it).ok()?;
    let n = ILGetSize(Some(p)) as usize;
    let v = (n >= 2).then(|| std::slice::from_raw_parts(p as *const u8, n).to_vec());
    CoTaskMemFree(Some(p as _));
    v
}

// WM_UNDELETE: the scan is in. The list pops up only if it answers the latest request, the pane still shows that
// folder, nothing is being resized and Grids is in front with no dialog or other menu up (inside another menu's
// loop TrackPopupMenu returns 0 at once and the list would be lost); otherwise the status line says so.
pub(crate) unsafe fn undelete_msg(id: usize) {
    let (src, dir, got) = {
        let mut j = undel_job();
        match j.got.take() {
            Some((k, got)) if k == id && j.id == id => (j.src, j.dir.clone(), got),
            _ => return,
        }
    };
    let ko = KO.load(Ordering::Relaxed);
    let Some(scan) = got else { return warn(undel_nothing_text(Nothing::Closed, ko)) };
    if scan.items.is_empty() {
        return warn(undel_nothing_text(undel_nothing(scan.seen, scan.placed, scan.partial), ko));
    }
    let main = app(|a| a.main);
    let pane = app(|a| a.panes[src].as_ref().map(|p| p.hwnd).filter(|_| same_dir(&a.s.paths[src], &dir) && !a.sizing));
    let (enabled, menu, _) = hold_state(main);
    match pane {
        Some(h) if GetForegroundWindow() == main && enabled && !menu => undelete_list(h, src, &dir, scan),
        _ => set_note(undel_later_text(scan.items.len(), &dir, ko)),
    }
}

// The list under the pane's ⇄ button: the newest UNDELETE_SHOWN, then "Restore all (N)" under a line.
unsafe fn undelete_list(h: HWND, src: usize, dir: &str, scan: BinScan) {
    let (ko, now) = (KO.load(Ordering::Relaxed), now_ft());
    let (total, shown) = (scan.items.len(), scan.items.len().min(UNDELETE_SHOWN));
    let Ok(menu) = CreatePopupMenu() else { return };
    let mut icons = MenuIcons::new(app(|a| a.dpi)); // dropped after DestroyMenu
    _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(undel_title(scan.partial, ko)));
    _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    for (k, g) in scan.items[..shown].iter().enumerate() {
        _ = AppendMenuW(menu, MF_STRING, k + 1, &HSTRING::from(undel_row(&g.name, g.when, now, ko)));
        icons.put(menu, k + 1, type_icon(&pick_name(&g.name, &g.path, g.folder), g.folder)); // by its type: no disk access
    }
    if total > shown {
        _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(undel_more(total - shown, ko)));
    }
    _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    _ = AppendMenuW(menu, MF_STRING, ID_UNDEL_ALL, &HSTRING::from(undel_all_label(total, ko)));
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
    let items = match pick {
        ID_UNDEL_ALL => {
            let yes = tr("&Yes, restore all", "모두 되살리기(&Y)");
            if total > shown && !ask_do(Some(app(|a| a.main)), "Grids", &undel_ask_text(total, ko), yes, tr2(NO_CANCEL), false, false) {
                return;
            }
            scan.items
        }
        k if (1..=shown).contains(&k) => scan.items.into_iter().skip(k - 1).take(1).collect(),
        _ => return,
    };
    undelete_run(src, dir, items);
}

// A restore still under way on a shell thread, or waiting in Windows' name clash window: looked at on TIMER_UNDEL.
// One at a time, a later restore replaces it.
struct UndelWait {
    src: usize,
    dir: String,
    items: Vec<Gone>,
    start: Instant,
    first: Option<Instant>, // when something was first seen back
    at: usize,              // where in items the next tick looks from
}

thread_local! {
    static UNDEL_WAIT: RefCell<Option<UndelWait>> = const { RefCell::new(None) };
}

const UNDEL_TICK_MS: u32 = 150;
const UNDEL_LOOK: usize = 64; // items looked at in one tick, on the UI thread
const UNDEL_SETTLE: Duration = Duration::from_millis(200); // from the first one back to the count
const UNDEL_GIVE_UP: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq)]
enum UndelStep {
    Wait,
    Done, // count and tell
    Quit, // nothing came back (skipped, cancelled): nothing said
}

fn undel_step(any_gone: bool, since_start: Duration, since_first_gone: Option<Duration>) -> UndelStep {
    match since_first_gone {
        Some(d) if d >= UNDEL_SETTLE => UndelStep::Done,
        None if !any_gone && since_start >= UNDEL_GIVE_UP => UndelStep::Quit,
        _ => UndelStep::Wait,
    }
}

// The items one tick looks at: UNDEL_LOOK from `at` on, round the end (the first ones may be the skipped ones).
fn undel_look(at: usize, n: usize) -> impl Iterator<Item = usize> {
    (0..n.min(UNDEL_LOOK)).map(move |k| (at + k) % n)
}

// Its $R file gone from the bin: back (a clash skipped or the window cancelled leaves it there).
fn is_back(g: &Gone) -> bool {
    !g.path.is_empty() && std::fs::symlink_metadata(&g.path).is_err()
}

// The bin's own Restore on these items; then what really came back is told, and a lone item is selected. The bin
// may restore on a shell thread even when asked not to (CMIC_MASK_NOASYNC): with none back yet, TIMER_UNDEL looks.
unsafe fn undelete_run(src: usize, dir: &str, items: Vec<Gone>) {
    let main = app(|a| a.main);
    if !invoke_undelete(main, &items) {
        return warn(tr("Can't restore: no longer in the Recycle Bin, or not yours to restore", "되살리지 못함: 휴지통에서 이미 없어졌거나 되살릴 수 없는 항목").into());
    }
    drop(UNDEL_WAIT.take());
    _ = KillTimer(Some(main), TIMER_UNDEL);
    if items.iter().any(is_back) {
        let name = undel_tell(&items);
        if name.is_some() && app(|a| same_dir(&a.s.paths[src], dir)) {
            show_in_pane(src, dir.to_string(), name);
        }
    } else if items.iter().any(|g| !g.path.is_empty()) {
        UNDEL_WAIT.set(Some(UndelWait { src, dir: dir.to_string(), items, start: Instant::now(), first: None, at: 0 }));
        SetTimer(Some(main), TIMER_UNDEL, UNDEL_TICK_MS, None);
    }
}

// Says how many are back; the name to select when only one was asked for.
unsafe fn undel_tell(items: &[Gone]) -> Option<String> {
    let back: Vec<&Gone> = items.iter().filter(|g| is_back(g)).collect();
    let first = back.first()?;
    set_note(undel_done_text(back.len(), &first.name, KO.load(Ordering::Relaxed)));
    (items.len() == 1).then(|| pick_name(&first.name, &first.path, first.folder))
}

// TIMER_UNDEL. It also comes inside menu, drag and message box loops, and seconds after the pick: the item is
// selected only with Grids in front, none of those up and nothing being typed (rename_ok); else it is only told.
pub(crate) unsafe fn undel_tick(main: HWND) {
    // taken out: nothing below runs with it borrowed
    let Some(mut w) = UNDEL_WAIT.take() else {
        _ = KillTimer(Some(main), TIMER_UNDEL);
        return;
    };
    let any = w.first.is_some() || undel_look(w.at, w.items.len()).any(|k| is_back(&w.items[k]));
    let step = undel_step(any, w.start.elapsed(), w.first.map(|t| t.elapsed()));
    if step == UndelStep::Wait {
        if any {
            w.first.get_or_insert_with(Instant::now);
        }
        w.at = (w.at + UNDEL_LOOK) % w.items.len();
        UNDEL_WAIT.set(Some(w));
        return;
    }
    _ = KillTimer(Some(main), TIMER_UNDEL);
    if step == UndelStep::Quit {
        return;
    }
    let Some(name) = undel_tell(&w.items) else { return };
    let (enabled, menu, busy) = hold_state(main);
    // by now the bin may have been emptied instead: its $R file gone, but nothing back in the folder
    let there = std::fs::symlink_metadata(Path::new(&w.dir).join(&name)).is_ok();
    if there && GetForegroundWindow() == main && !defer_args(enabled, menu, busy) && rename_ok(w.src, &w.dir) {
        show_in_pane(w.src, w.dir, Some(name));
    }
}

// "undelete" by name, or failing that the menu item whose verb it is; run to the end before returning
// (CMIC_MASK_NOASYNC), so what is back can be counted. False: the bin has no Restore for them.
unsafe fn invoke_undelete(owner: HWND, items: &[Gone]) -> bool {
    let ids: Vec<*const ITEMIDLIST> = items.iter().map(|g| g.pidl.as_ptr() as *const ITEMIDLIST).collect();
    if ids.is_empty() {
        return false;
    }
    let Ok(arr) = SHCreateShellItemArrayFromIDLists(&ids) else { return false };
    let Ok(cm) = arr.BindToHandler::<_, IContextMenu>(None, &BHID_SFUIObject) else { return false };
    run_verb(&cm, owner, "undelete", CMIC_MASK_NOASYNC)
}

/// Runs a shell menu's command by its verb, or failing that the menu item whose verb it is. False: neither ran.
pub(crate) unsafe fn run_verb(cm: &IContextMenu, owner: HWND, verb: &str, mask: u32) -> bool {
    let Ok(menu) = CreatePopupMenu() else { return false };
    let name = format!("{verb}\0");
    let run = |verb: PCSTR| {
        let ci = CMINVOKECOMMANDINFO {
            cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
            fMask: mask,
            hwnd: owner,
            lpVerb: verb,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        cm.InvokeCommand(&ci).is_ok()
    };
    let ok = cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL).is_ok()
        && (run(PCSTR(name.as_ptr())) || {
            let n = GetMenuItemCount(Some(menu)).max(0);
            let id = (0..n).map(|pos| GetMenuItemID(menu, pos)).find(|&id| id >= 1 && id != u32::MAX && cm_verb(cm, id as usize - 1).is_some_and(|v| v.eq_ignore_ascii_case(verb)));
            id.is_some_and(|id| run(PCSTR((id as usize - 1) as *const u8)))
        });
    _ = DestroyMenu(menu);
    ok
}

// ---------- Del in the list: what went to the Recycle Bin, and that Ctrl+Z undoes it ----------
// Windows sends files to the bin without a word. The key stays the view's; this only remembers the folder, how many
// items were selected and when, and once the bin changes looks there for what really arrived (Gmail's "moved to
// Trash · Undo"). None found (cancelled, a USB stick or share without a bin): nothing said, Ctrl+Z not promised.

pub(crate) const WM_DEL_SEEN: u32 = WM_APP + 92; // to main from the worker: its scan is in DEL_JOB
const DEL_SLACK: u64 = 2 * 10_000_000; // the bin's time may be a little before the key's (FILETIME units)
const DEL_QUIET: Duration = Duration::from_secs(3); // fewer than were selected: told once no more come for this long
const DEL_KEEP: Duration = Duration::from_secs(120); // then forgotten: a later delete may be another program's

struct DelWait {
    id: usize, // DEL_JOB has its folder
    want: usize, // selected when Del was pressed
    at: u64,     // pressed at, a UTC FILETIME
    start: Instant,
    seen: usize,   // in the bin at the last look
    grew: Instant, // when that last went up
}

thread_local! {
    static DEL_WAIT: RefCell<Option<DelWait>> = const { RefCell::new(None) };
}

// One worker at a time; asked while it reads, it reads once more, for the newest Del.
struct DelJob {
    id: usize,
    dir: String,
    busy: bool,
    again: bool,
    got: Option<(usize, Vec<Gone>)>,
}

static DEL_JOB: Mutex<DelJob> = Mutex::new(DelJob { id: 0, dir: String::new(), busy: false, again: false, got: None });

fn del_job() -> std::sync::MutexGuard<'static, DelJob> {
    DEL_JOB.lock().unwrap_or_else(|e| e.into_inner())
}

// How many were deleted since `at`, and how many with DEL_SLACK before it too; an unknown time never counts.
fn del_count(items: &[Gone], at: u64) -> (usize, usize) {
    let since = |t: u64| items.iter().filter(|g| g.when != 0 && g.when >= t).count();
    (since(at), since(at.saturating_sub(DEL_SLACK)))
}

// How many to tell of now; None: wait. Those only within the slack may be the previous Del's: they don't end the
// wait at once.
fn del_step((sure, near): (usize, usize), want: usize, quiet: Duration) -> Option<usize> {
    if sure >= want {
        Some(want)
    } else {
        (near > 0 && quiet >= DEL_QUIET).then_some(near.min(want))
    }
}

fn del_text(name: &str, n: usize, ko: bool) -> String {
    let name = mid_cut(name, 40);
    match (ko, n) {
        (true, 0 | 1) => format!("휴지통으로 보냄: {name} · Ctrl+Z로 되돌리기"),
        (true, _) => format!("휴지통으로 보냄: {name} 외 {}개 · Ctrl+Z로 되돌리기", n - 1),
        (false, 0 | 1) => format!("Moved to the Recycle Bin: {name} · Ctrl+Z undoes"),
        (false, _) => format!("Moved to the Recycle Bin: {name} and {} more · Ctrl+Z undoes", n - 1),
    }
}

// Del is about to go to pane i's view. Only the count is asked for, so a huge selection costs nothing.
pub(crate) unsafe fn del_mark(i: usize) {
    del_forget(); // the note is for the newest Del only
    let dir = app(|a| a.s.paths[i].clone());
    let want = view_of::<IFolderView2>(i).map_or(0, |fv| fv.ItemCount(SVGIO_SELECTION).unwrap_or(0)).max(0) as usize;
    if want == 0 || !is_fs(&dir) {
        return;
    }
    let id = {
        let mut j = del_job();
        j.id += 1;
        j.dir = dir;
        j.id
    };
    let now = Instant::now();
    DEL_WAIT.set(Some(DelWait { id, want, at: now_ft(), start: now, seen: 0, grew: now }));
}

unsafe fn del_forget() {
    _ = KillTimer(Some(app(|a| a.main)), TIMER_DEL);
    DEL_WAIT.set(None);
}

// The bin changed (TIMER_BIN), or part of what was selected is in it (TIMER_DEL): read on the worker thread.
pub(crate) unsafe fn del_look() {
    let Some(age) = DEL_WAIT.with_borrow(|w| w.as_ref().map(|w| w.start.elapsed())) else { return };
    if age > DEL_KEEP {
        return del_forget();
    }
    {
        let mut j = del_job();
        if j.busy {
            j.again = true;
            return;
        }
        j.busy = true;
    }
    let main = app(|a| a.main).0 as usize;
    if std::thread::Builder::new().spawn(move || del_worker(main)).is_err() {
        del_job().busy = false;
    }
}

fn del_worker(main: usize) {
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        loop {
            let (id, dir) = {
                let j = del_job();
                (j.id, j.dir.clone())
            };
            let items = bin_scan(&dir, UNDELETE_SCAN).map(|s| s.items).unwrap_or_default();
            del_job().got = Some((id, items));
            _ = PostMessageW(Some(HWND(main as _)), WM_DEL_SEEN, WPARAM(0), LPARAM(0));
            let mut j = del_job();
            if !std::mem::take(&mut j.again) {
                j.busy = false;
                break;
            }
        }
        if com {
            CoUninitialize();
        }
    }
}

// WM_DEL_SEEN: told once, when all that was selected is in the bin or no more has come for DEL_QUIET.
pub(crate) unsafe fn del_seen() {
    let Some((id, items)) = del_job().got.take() else { return };
    // taken out: nothing below runs with it borrowed
    let Some(mut w) = DEL_WAIT.take() else { return };
    if w.id != id {
        DEL_WAIT.set(Some(w)); // an older Del's scan
        return;
    }
    let main = app(|a| a.main);
    let n = del_count(&items, w.at);
    if n.1 > w.seen {
        w.grew = Instant::now();
        SetTimer(Some(main), TIMER_DEL, DEL_QUIET.as_millis() as u32, None);
    } else if n.1 == 0 {
        _ = KillTimer(Some(main), TIMER_DEL); // already taken back out (Ctrl+Z)
    }
    w.seen = n.1;
    match (del_step(n, w.want, w.grew.elapsed()), items.first()) {
        (Some(n), Some(g)) => {
            _ = KillTimer(Some(main), TIMER_DEL);
            set_note(del_text(&pick_name(&g.name, &g.path, g.folder), n, KO.load(Ordering::Relaxed)));
        }
        _ => DEL_WAIT.set(Some(w)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn del_counts_only_what_went_since_the_key() {
        let at = 1_000 * 10_000_000;
        // newest first; the third a little before the key, then an earlier delete and an unknown time
        let v = [gone("c", at + 9), gone("b", at), gone("a", at - DEL_SLACK), gone("old", at - DEL_SLACK - 1), gone("?", 0)];
        assert_eq!(del_count(&v, at), (2, 3));
        assert_eq!(del_count(&v[3..], at), (0, 0));
        assert_eq!(del_count(&v[4..], 0), (0, 0));
    }

    #[test]
    fn del_tells_once_all_are_in_or_no_more_come() {
        let ms = Duration::from_millis;
        assert_eq!(del_step((3, 3), 3, ms(0)), Some(3)); // all in
        assert_eq!(del_step((2, 2), 3, ms(2_999)), None); // more may come
        assert_eq!(del_step((2, 2), 3, ms(3_000)), Some(2)); // some were skipped
        assert_eq!(del_step((0, 1), 1, ms(0)), None); // maybe the previous Del's
        assert_eq!(del_step((0, 1), 1, ms(3_000)), Some(1));
        assert_eq!(del_step((4, 5), 3, ms(0)), Some(3)); // never more than were selected
        assert_eq!(del_step((0, 0), 3, ms(60_000)), None); // cancelled, or no bin there: nothing said
    }

    #[test]
    fn del_says_what_went_and_the_way_back() {
        assert_eq!(del_text("보고서.docx", 1, true), "휴지통으로 보냄: 보고서.docx · Ctrl+Z로 되돌리기");
        assert_eq!(del_text("보고서.docx", 3, true), "휴지통으로 보냄: 보고서.docx 외 2개 · Ctrl+Z로 되돌리기");
        assert_eq!(del_text("Report.docx", 1, false), "Moved to the Recycle Bin: Report.docx · Ctrl+Z undoes");
        assert_eq!(del_text("Report.docx", 3, false), "Moved to the Recycle Bin: Report.docx and 2 more · Ctrl+Z undoes");
        assert!(del_text(&"a".repeat(200), 1, false).contains('…'));
    }

    fn gone(name: &str, when: u64) -> Gone {
        Gone { name: name.into(), when, ..Default::default() }
    }

    #[test]
    fn undelete_from_this_folder_only() {
        assert!(deleted_here(r"C:\Users\me\Docs", r"c:\users\me\docs\"));
        assert!(deleted_here(r"C:\", r"C:\"));
        assert!(deleted_here(r"\\nas\share\Work", r"\\NAS\share\work"));
        assert!(!deleted_here(r"C:\Users\me\Docs\Old", r"C:\Users\me\Docs"));
        assert!(!deleted_here(r"C:\Users\me\Docs", r"C:\Users\me\Doc"));
        assert!(!deleted_here(r"D:\Docs", r"C:\Docs"));
        assert!(!deleted_here("", r"C:\"));
    }

    #[test]
    fn undelete_undel_sort_and_cut() {
        let mut v = vec![gone("b.txt", 5), gone("old", 0), gone("C.txt", 9), gone("a.txt", 5)];
        undel_sort(&mut v);
        let names: Vec<&str> = v.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["C.txt", "a.txt", "b.txt", "old"]);
        // the list shows the newest UNDELETE_SHOWN, "Restore all" counts every one
        let many: Vec<Gone> = (0..30).map(|k| gone(&format!("f{k}"), k)).collect();
        let shown = many.len().min(UNDELETE_SHOWN);
        assert_eq!((shown, many.len() - shown), (20, 10));
        assert_eq!(undel_more(10, false), "… and 10 more");
        assert_eq!(undel_more(10, true), "… 외 10개");
        assert_eq!(undel_all_label(30, false), "Restore &all (30)");
        assert_eq!(undel_all_label(30, true), "모두 되살리기(&A) (30개)");
    }

    #[test]
    fn undelete_rows_say_when() {
        let now = 200 * 600_000_000;
        assert_eq!(undel_row("R&D.txt", now - 5 * 600_000_000, now, false), "R&&D.txt · 5 min ago");
        assert_eq!(undel_row("보고서", now - 5 * 600_000_000, now, true), "보고서 · 5분 전");
        assert_eq!(undel_row("a.txt", now - 120 * 600_000_000, now, true), "a.txt · 2시간 전");
        assert_eq!(undel_row("a.txt", now + 600_000_000, now, false), "a.txt · just now"); // the clock moved back
        assert_eq!(undel_row("a.txt", 0, now, false), "a.txt");
    }

    #[test]
    fn undelete_pick_name_gets_the_extension_back() {
        let bin = r"C:\$Recycle.Bin\S-1-5-21-1\$RAB12CD.docx";
        assert_eq!(pick_name("report", bin, false), "report.docx");
        assert_eq!(pick_name("report.DOCX", bin, false), "report.DOCX");
        assert_eq!(pick_name("archive.tar", r"C:\$Recycle.Bin\S-1\$R1.gz", false), "archive.tar.gz");
        assert_eq!(pick_name("my.stuff", r"C:\$Recycle.Bin\S-1\$R2.stuff", true), "my.stuff");
        assert_eq!(pick_name("Makefile", r"C:\$Recycle.Bin\S-1\$R3", false), "Makefile");
        assert_eq!(pick_name("notes", "", false), "notes");
    }

    #[test]
    fn undelete_says_why_nothing() {
        assert_eq!(undel_nothing(0, 0, false), Nothing::None); // an empty bin
        assert_eq!(undel_nothing(12, 12, false), Nothing::None);
        assert_eq!(undel_nothing(12, 0, false), Nothing::Unreadable); // items, but no location read from any
        assert_eq!(undel_nothing(UNDELETE_SCAN, 40, true), Nothing::Partial);
        assert_eq!(undel_nothing_text(Nothing::None, true), "이 폴더에서 지운 항목이 휴지통에 없음");
        assert!(undel_nothing_text(Nothing::Partial, false).contains("first 5,000 items"));
        assert!(undel_nothing_text(Nothing::Partial, true).contains("앞 5,000개"));
        assert!(undel_nothing_text(Nothing::Unreadable, true).starts_with("휴지통을 읽을 수 없음"));
        assert!(!undel_nothing_text(Nothing::Closed, true).contains("원래 위치")); // the bin itself, not its items
        assert!(!undel_nothing_text(Nothing::Closed, false).contains("original location"));
    }

    #[test]
    fn undelete_waits_then_tells_or_gives_up() {
        let ms = Duration::from_millis;
        assert_eq!(undel_step(false, ms(0), None), UndelStep::Wait);
        assert_eq!(undel_step(false, ms(29_999), None), UndelStep::Wait);
        assert_eq!(undel_step(false, ms(30_000), None), UndelStep::Quit);
        assert_eq!(undel_step(true, ms(30_000), None), UndelStep::Wait); // first seen on the last tick: still told
        assert_eq!(undel_step(true, ms(30_100), Some(ms(199))), UndelStep::Wait);
        assert_eq!(undel_step(true, ms(300), Some(ms(200))), UndelStep::Done);
        // a few: all of them each tick; many: every one within the wait, even at the scan's cap
        assert_eq!(undel_look(0, 3).collect::<Vec<_>>(), [0, 1, 2]);
        let n = UNDELETE_SCAN;
        let ticks = (UNDEL_GIVE_UP.as_millis() / UNDEL_TICK_MS as u128) as usize;
        let mut seen = vec![false; n];
        (0..ticks).for_each(|t| undel_look(t * UNDEL_LOOK % n, n).for_each(|k| seen[k] = true));
        assert!(seen.iter().all(|&s| s));
    }

    #[test]
    fn undelete_done_counts_what_came_back() {
        assert_eq!(undel_done_text(3, "a.txt", true), "3개 되살림 · a.txt…");
        assert_eq!(undel_done_text(1, "a.txt", true), "1개 되살림 · a.txt");
        assert_eq!(undel_done_text(1, "a.txt", false), "Restored 1 item · a.txt");
        assert_eq!(undel_done_text(2, "a.txt", false), "Restored 2 items · a.txt…");
        assert_eq!(undel_later_text(3, r"C:\Work\Docs\", false), "3 items deleted from Docs are in the Recycle Bin · Ctrl+M, - restores");
        assert!(undel_ask_text(25, true).contains("25개"));
        assert!(undel_title(true, false).ends_with("(only part of the Recycle Bin looked at)"));
    }
}
