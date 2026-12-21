use crate::*;
use std::collections::BTreeMap;
use std::os::windows::fs::MetadataExt;
use windows::Win32::Storage::EnhancedStorage::PKEY_Photo_DateTaken;
use windows::Win32::System::SystemInformation::GetLocalTime;

// ---------- ⇄ menu: the selected files into year / month / day folders, or kind folders ----------
// Photos go by the date they were taken, everything else (and photos without one) by the date modified.
// By kind, the extension picks one of FILE_KINDS' folders (Pictures, Documents …); no date is read.
// One undoable shell move; a name clash gets Windows' own conflict box. Only folders made here are ever
// removed again, and only when empty (remove_dir).

// ⇄ menu commands: ID_ORG + 0 year, + 1 month, + 2 day
pub(crate) const ID_ORG: usize = 1134;
pub(crate) const ORG_LEVELS: usize = 3;
// ⇄ menu command: by kind (1171 is ID_UNDELETE, 1170 a timer)
pub(crate) const ID_ORG_KIND: usize = 1172;
// organize's level for it, after the three date levels
pub(crate) const ORG_KIND: usize = ORG_LEVELS;

pub(crate) fn is_org_pick(p: usize) -> bool {
    (ID_ORG..ID_ORG + ORG_LEVELS).contains(&p) || p == ID_ORG_KIND
}

// The menu number to organize's level: 0 year, 1 month, 2 day, ORG_KIND by kind.
pub(crate) fn org_level(p: usize) -> usize {
    match p {
        ID_ORG_KIND => ORG_KIND,
        p => p - ID_ORG,
    }
}

// a run is under way: another ⇄ click meanwhile only beeps
static ORGANIZING: AtomicBool = AtomicBool::new(false);

struct OrganizingDone;
impl Drop for OrganizingDone {
    fn drop(&mut self) {
        ORGANIZING.store(false, Ordering::SeqCst);
    }
}

// "2026", "2026-11", "2026-11-26"; None for a date that couldn't be read (year 0).
pub(crate) fn bucket_name(d: [u16; 6], level: usize) -> Option<String> {
    let [y, m, day, ..] = d;
    if y == 0 || m == 0 || day == 0 {
        return None;
    }
    Some(match level {
        0 => format!("{y:04}"),
        1 => format!("{y:04}-{m:02}"),
        _ => format!("{y:04}-{m:02}-{day:02}"),
    })
}

// The kind folder a file goes to by its extension, in the UI's language ("Pictures" / "사진"), from
// FILE_KINDS; camera raw files (photo_ext) count as pictures too. None: no listed kind, the file stays.
pub(crate) fn kind_bucket(path: &str, ko: bool) -> Option<String> {
    let kind = &FILE_KINDS[kind_index(path)?];
    Some(if ko { kind.1 } else { kind.0 }.to_string())
}

// The FILE_KINDS entry a file belongs to by its extension (camera raw counts as pictures); also the list's
// name colour (KIND_INK). None: no listed kind.
pub(crate) fn kind_index(path: &str) -> Option<usize> {
    let name = path.rsplit('\\').next().unwrap_or(path);
    let ext = name.rsplit_once('.').map(|(_, e)| e).filter(|e| !e.is_empty())?;
    let listed = |spec: &str| spec.split(';').any(|p| p.strip_prefix("*.").is_some_and(|x| x.eq_ignore_ascii_case(ext)));
    match photo_ext(name) {
        true => Some(0),
        false => FILE_KINDS.iter().position(|k| listed(k.2)),
    }
}

// The same kind folder's name in the other language: a "Pictures" made under the English UI is used by the
// Korean one rather than a second "사진" beside it.
pub(crate) fn kind_other_name(name: &str) -> Option<&'static str> {
    FILE_KINDS.iter().find_map(|k| match name {
        n if n == k.0 => Some(k.1),
        n if n == k.1 => Some(k.0),
        _ => None,
    })
}

// The folder a kind's files go to: its UI-language name, unless only the other language's folder is there
// already. is_dir asks the disk; organize_work calls this once per kind (six at most), not once per file.
pub(crate) fn kind_folder(name: &str, is_dir: impl Fn(&str) -> bool) -> String {
    match kind_other_name(name) {
        Some(other) if !is_dir(name) && is_dir(other) => other.to_string(),
        _ => name.to_string(),
    }
}

// The date taken when there is one, else the date modified.
pub(crate) fn pick_date(taken: Option<[u16; 6]>, modified: [u16; 6]) -> [u16; 6] {
    taken.filter(|t| t[0] != 0).unwrap_or(modified)
}

// Extensions whose date taken is worth asking for (camera JPEG / HEIF / PNG / TIFF and raw files).
pub(crate) fn photo_ext(path: &str) -> bool {
    const EXTS: [&str; 18] = ["jpg", "jpeg", "jpe", "heic", "heif", "png", "tif", "tiff", "webp", "dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf", "srw"];
    let name = path.rsplit('\\').next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(_, e)| EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

// The folder every path sits in (compared without case), None for none or several.
// A drive root comes back as "E:\" — a bare "E:" would fail is_fs, and joined with a name it would mean
// "E:2026", relative to that drive's current folder.
pub(crate) fn common_parent(srcs: &[String]) -> Option<String> {
    let parent = |p: &String| {
        p.trim_end_matches('\\').rsplit_once('\\').map(|(d, _)| match d.len() == 2 && d.ends_with(':') {
            true => format!("{d}\\"),
            false => d.to_string(),
        })
    };
    let first = parent(srcs.first()?)?;
    srcs.iter().all(|s| parent(s).is_some_and(|d| d.trim_end_matches('\\').eq_ignore_ascii_case(first.trim_end_matches('\\')))).then_some(first)
}

// (folder name, its files in the given order), sorted by name; then the files without a date.
pub(crate) fn group_plan(items: &[(String, Option<String>)]) -> (Vec<(String, Vec<String>)>, Vec<String>) {
    let (mut groups, mut undated) = (BTreeMap::<String, Vec<String>>::new(), Vec::new());
    for (path, bucket) in items {
        match bucket {
            Some(b) => groups.entry(b.clone()).or_default().push(path.clone()),
            None => undated.push(path.clone()),
        }
    }
    (groups.into_iter().collect(), undated)
}

// "Move 37 files into 3 folders (2026-09, 2026-10, 2026-11)?", the folder list cut after 4.
// by_kind: the folders are kind folders, and `undated` counts the files of no listed kind.
pub(crate) fn ask_text(ko: bool, files: usize, folders: &[String], undated: usize, by_kind: bool) -> String {
    let mut list = folders.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
    if folders.len() > 4 {
        list.push_str(", …");
    }
    let (n, k) = (folders.len(), files);
    let mut text = match ko {
        true => format!("파일 {k}개를 폴더 {n}개({list})로 옮길까요?"),
        false => {
            let f = if k == 1 { "file" } else { "files" };
            let d = if n == 1 { "folder" } else { "folders" };
            format!("Move {k} {f} into {n} {d} ({list})?")
        }
    };
    if by_kind {
        text.push_str(match ko {
            true => "\n\n확장명으로 종류를 나눕니다.",
            false => "\n\nFiles are sorted by extension.",
        });
        if undated > 0 {
            text.push_str(&match ko {
                true => format!("\n어느 종류에도 들지 않는 파일 {undated}개는 그대로 둡니다."),
                false => format!("\n{undated} file(s) of no listed kind stay where they are."),
            });
        }
        return text;
    }
    text.push_str(match ko {
        true => "\n\n사진은 찍은 날짜, 나머지는 수정한 날짜를 따릅니다.",
        false => "\n\nPhotos go by the date taken, other files by the date modified.",
    });
    if undated > 0 {
        text.push_str(&match ko {
            true => format!("\n날짜를 읽을 수 없는 파일 {undated}개는 그대로 둡니다."),
            false => format!("\n{undated} file(s) without a readable date stay where they are."),
        });
    }
    text
}

// The menu entry is live for a selection of files only (no folders), all in one file system folder.
pub(crate) fn org_ok(picked: &std::result::Result<Vec<String>, Pick>, no_dirs: bool, here: &str) -> bool {
    no_dirs && is_fs(here) && picked.as_ref().ok().and_then(|p| common_parent(p)).is_some_and(|d| is_fs(&d))
}

// "Sort the selected files into date or kind folders ▸ By year (2026) / By month (2026-11) / By day (2026-11-26)
// / By kind (Pictures, Documents, …)"
pub(crate) unsafe fn org_menu(menu: HMENU, ok: bool) {
    let Ok(sub) = CreatePopupMenu() else { return };
    let t = GetLocalTime();
    let today = [t.wYear, t.wMonth, t.wDay, 0, 0, 0];
    let hint = tr("Photos by date taken, other files by date modified", "사진은 찍은 날짜, 나머지는 수정한 날짜 기준");
    _ = AppendMenuW(sub, MF_STRING | MF_GRAYED, 0, &HSTRING::from(hint));
    _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
    // One underlined letter each (Y / M / D) so the keyboard picks them in one press.
    let names = [tr("By &year", "연도별(&Y)"), tr("By &month", "월별(&M)"), tr("By &day", "날짜별(&D)")];
    for (k, name) in names.into_iter().enumerate() {
        let example = bucket_name(today, k).unwrap_or_default();
        _ = AppendMenuW(sub, MF_STRING, ID_ORG + k, &HSTRING::from(format!("{name}  ({example})")));
    }
    // below the date items (and their grey hint), with its own example
    _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
    let kind = tr("By &kind  (Pictures, Documents, …)", "종류별(&K)  (사진, 문서, …)");
    _ = AppendMenuW(sub, MF_STRING, ID_ORG_KIND, &HSTRING::from(kind));
    let busy = ORGANIZING.load(Ordering::SeqCst);
    let flags = if ok && !busy { MF_POPUP } else { MF_POPUP | MF_GRAYED };
    _ = AppendMenuW(menu, flags, sub.0 as usize, &HSTRING::from(tr2(M_ORG)));
}

// Picked from the ⇄ menu: the selection it counted, checked again; the dates are read on a worker thread.
// level: org_level's (0 year, 1 month, 2 day, ORG_KIND by kind).
pub(crate) unsafe fn organize(src: usize, level: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let here = app(|a| a.s.paths[src].clone());
    let parent = picked.as_ref().ok().and_then(|p| common_parent(p)).filter(|d| is_fs(d) && is_fs(&here));
    let (Ok(srcs), Some(parent)) = (picked, parent) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    if ORGANIZING.swap(true, Ordering::SeqCst) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let done = OrganizingDone; // released when the worker ends, or right away if it can't start
    set_note(match level {
        ORG_KIND => tr("Sorting by kind…", "종류 나누는 중…"),
        _ => tr("Reading dates…", "날짜 읽는 중…"),
    }
    .to_string());
    let ko = KO.load(Ordering::Relaxed);
    let busy = Busy::new();
    let job = std::thread::Builder::new().spawn(move || {
        let _busy = busy;
        let _done = done;
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        organize_work(&srcs, &parent, level, ko);
        if com {
            CoUninitialize();
        }
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// Worker thread: dates (or kinds), one question, the folders, then the move.
unsafe fn organize_work(srcs: &[String], parent: &str, level: usize, ko: bool) {
    let by_kind = level == ORG_KIND;
    let warn = |text: String| _ = MessageBoxW(None, &HSTRING::from(text), w!("Grids"), MB_ICONWARNING | MB_SETFOREGROUND);
    let mut items = Vec::with_capacity(srcs.len());
    // kind name → its folder, asked of the disk once per kind (a slow NAS, thousands of files)
    let mut folders = BTreeMap::<String, String>::new();
    for s in srcs {
        let Ok(m) = std::fs::metadata(s) else {
            items.push((s.clone(), None)); // gone or unreadable: left alone
            continue;
        };
        if m.is_dir() {
            _ = MessageBeep(MB_ICONWARNING); // became a folder since the menu: nothing is moved
            return;
        }
        if by_kind {
            // the name only: nothing is read from the file, so online-only cloud files stay online
            let kind = kind_bucket(s, ko).map(|k| {
                folders.entry(k).or_insert_with_key(|k| kind_folder(k, |n| Path::new(parent).join(n).is_dir())).clone()
            });
            items.push((s.clone(), kind));
            continue;
        }
        // online-only cloud files: the date taken would download the whole file
        let taken = (photo_ext(s) && !held_cloud_only(m.file_attributes())).then(|| date_taken(s)).flatten();
        let date = pick_date(taken, local_date(m.last_write_time()));
        items.push((s.clone(), bucket_name(date, level)));
    }
    let (groups, undated) = group_plan(&items);
    if groups.is_empty() {
        warn(match by_kind {
            true => tr(
                "None of the selected files is of a kind to sort (pictures, videos, music, documents, archives, programs).",
                "선택한 파일 가운데 정리할 종류(사진·동영상·음악·문서·압축·프로그램)에 드는 것이 없습니다.",
            ),
            false => tr("None of the selected files has a readable date.", "선택한 파일 가운데 날짜를 읽을 수 있는 것이 없습니다."),
        }
        .to_string());
        return;
    }
    let names: Vec<String> = groups.iter().map(|(n, _)| n.clone()).collect();
    let files: usize = groups.iter().map(|(_, f)| f.len()).sum();
    let ask = HSTRING::from(ask_text(ko, files, &names, undated.len(), by_kind));
    let flags = MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST;
    if MessageBoxW(None, &ask, w!("Grids"), flags) != IDYES {
        return;
    }
    // only the folders that aren't there yet; any failure: nothing is moved, the ones just made go again
    let mut made: Vec<PathBuf> = Vec::new();
    let remove_made = |made: &[PathBuf]| {
        for d in made {
            if std::fs::remove_dir(d).is_ok() {
                let wide = HSTRING::from(d.to_string_lossy().as_ref());
                SHChangeNotify(SHCNE_RMDIR, SHCNF_PATHW, Some(wide.as_ptr() as _), None);
            }
        }
    };
    for name in &names {
        let p = Path::new(parent).join(name);
        if p.is_dir() {
            continue;
        }
        match std::fs::create_dir(&p) {
            Ok(()) => {
                let wide = HSTRING::from(p.to_string_lossy().as_ref());
                SHChangeNotify(SHCNE_MKDIR, SHCNF_PATHW, Some(wide.as_ptr() as _), None);
                made.push(p);
            }
            Err(_) if p.is_dir() => {} // made meanwhile by someone else
            Err(e) => {
                remove_made(&made);
                let what = tr("Couldn't make the folder “{name}” (nothing was moved): ", "‘{name}’ 폴더를 만들지 못했습니다 (아무것도 옮기지 않음): ");
                warn(format!("{}{e}", what.replace("{name}", name)));
                return;
            }
        }
    }
    // the files still there right before the move (one may have gone while the question was up): only
    // these are counted, so a file that vanished meanwhile never shows up as moved
    let present: Vec<Vec<bool>> = groups.iter().map(|(_, fs)| fs.iter().map(|f| std::fs::symlink_metadata(f).is_ok()).collect()).collect();
    let op = move_groups(parent, &groups);
    let mut failed = false;
    if let Err(e) = &op {
        if e.code() != COPYENGINE_E_USER_CANCELLED && e.code() != ERROR_CANCELLED.to_hresult() {
            failed = true;
            warn(format!("{}{}", tr("Moving failed: ", "이동하지 못했습니다: "), e.message()));
        }
    }
    // remove_dir only takes an empty folder: whatever did get moved stays put
    remove_made(&made);
    // what really moved, not what was planned: "Skip" in Windows' conflict box and a cancel in its progress
    // window both leave files in place, and neither can be told apart from the operation's own answer.
    // A drive or share that dropped off mid-move makes every file look gone: when the folder itself can't
    // be read any more nothing is counted and no word is given (the failure box already spoke)
    if std::fs::read_dir(parent).is_err() {
        return;
    }
    let gone_from = |f: &str| matches!(std::fs::symlink_metadata(f), Err(e) if e.kind() == std::io::ErrorKind::NotFound);
    let (mut moved, mut planned, mut into) = (0, 0, 0);
    for ((_, fs), was) in groups.iter().zip(&present) {
        let gone = fs.iter().zip(was).filter(|(f, w)| **w && gone_from(f)).count();
        planned += was.iter().filter(|w| **w).count();
        moved += gone;
        into += usize::from(gone > 0);
    }
    // nothing moved after the failure box: no second word of it in the status bar
    if moved > 0 || !failed {
        save_note(org_done_text(ko, moved, planned, into, by_kind), moved == 0);
    }
}

// The status bar's word once the move is over, from what really moved: "Moved 37 files into 3 date folders",
// "Moved 25 of 37 files into 3 date folders · 12 left where they were", "No files moved".
// folders: the folders that got at least one file.
pub(crate) fn org_done_text(ko: bool, moved: usize, planned: usize, folders: usize, by_kind: bool) -> String {
    if moved == 0 {
        return if ko { "옮긴 파일 없음" } else { "No files moved" }.to_string();
    }
    let left = planned.saturating_sub(moved);
    let n = folders;
    let what = match (ko, by_kind) {
        (true, false) => "날짜별",
        (true, true) => "종류별",
        (false, false) => "date",
        (false, true) => "kind",
    };
    if ko {
        return match left {
            0 => format!("파일 {moved}개를 {what} 폴더 {n}개로 옮김"),
            _ => format!("파일 {planned}개 중 {moved}개를 {what} 폴더 {n}개로 옮김 · {left}개는 제자리에 남음"),
        };
    }
    let d = if n == 1 { "folder" } else { "folders" };
    match left {
        0 => format!("Moved {moved} {} into {n} {what} {d}", if moved == 1 { "file" } else { "files" }),
        1 => format!("Moved {moved} of {planned} files into {n} {what} {d} · 1 left where it was"),
        _ => format!("Moved {moved} of {planned} files into {n} {what} {d} · {left} left where they were"),
    }
}

// ---------- ⇄ menu: empty folders under this one, to the Recycle Bin ----------
// A folder is empty when it holds no file at all (hidden and system files count) and only empty folders.
// Never walked into nor removed: junctions / symbolic links, online-only or offline folders, hidden or system
// folders (.git, $RECYCLE.BIN, AppData …), folders that can't be read, and the pane's own folder.

pub(crate) const ID_EMPTY: usize = 1137;
pub(crate) const EMPTY_CAP: usize = 200_000; // items looked at, at most
const EMPTY_DEPTH: usize = 256; // deeper than this: left alone

// A folder entry's attributes say: leave it alone and count it as content.
// hidden 0x2, system 0x4, reparse point 0x400, offline 0x1000, recall on open 0x4_0000, recall on data access 0x40_0000
pub(crate) fn keep_dir(attr: u32) -> bool {
    attr & (0x2 | 0x4 | 0x400 | 0x1000 | 0x4_0000 | 0x40_0000) != 0
}

#[derive(Debug, Default)]
pub(crate) struct EmptyPlan {
    pub(crate) tops: Vec<(PathBuf, usize)>, // the outermost empty folders, each with how many empty folders it is (itself included)
    pub(crate) partial: bool,               // stopped at the cap: whatever wasn't seen to the end counts as not empty
}

impl EmptyPlan {
    pub(crate) fn total(&self) -> usize {
        self.tops.iter().map(|t| t.1).sum()
    }
}

// The empty folders under `root` (never `root` itself): a\b\c all empty is one entry, a, counted as 3.
pub(crate) fn empty_plan(root: &Path, cap: usize) -> EmptyPlan {
    let (mut seen, mut partial) = (0, false);
    let (_, mut tops) = walk_empty(root, 0, cap, &mut seen, &mut partial);
    tops.sort_by_key(|t| t.0.to_string_lossy().to_lowercase());
    EmptyPlan { tops, partial }
}

// (dir is empty, the empty folders found in it). An empty dir hands back its children; the caller takes dir instead.
fn walk_empty(dir: &Path, depth: usize, cap: usize, seen: &mut usize, partial: &mut bool) -> (bool, Vec<(PathBuf, usize)>) {
    let Ok(list) = std::fs::read_dir(dir) else { return (false, Vec::new()) };
    let (mut empty, mut tops) = (true, Vec::new());
    for e in list {
        *seen += 1;
        if *seen > cap {
            *partial = true;
        }
        if *partial {
            empty = false;
            break;
        }
        // the listing's own attributes: a link is never followed to read them
        let Some(attr) = e.as_ref().ok().and_then(|e| e.metadata().ok()).map(|m| m.file_attributes()) else {
            empty = false;
            continue;
        };
        if attr & 0x10 == 0 || keep_dir(attr) || depth >= EMPTY_DEPTH {
            empty = false;
            continue;
        }
        let path = e.map(|e| e.path()).unwrap_or_default();
        // a .git that lost its hidden bit (unzipped, copied out of WSL): its empty refs folders still hold the repository together
        if path.file_name().is_some_and(|n| n.eq_ignore_ascii_case(".git")) {
            empty = false;
            continue;
        }
        let (sub_empty, sub_tops) = walk_empty(&path, depth + 1, cap, seen, partial);
        if sub_empty && !*partial {
            let n = 1 + sub_tops.iter().map(|t| t.1).sum::<usize>();
            tops.push((path, n));
        } else {
            empty = false;
            tops.extend(sub_tops);
        }
    }
    (empty, tops)
}

// Checked again right before the delete: still a plain folder, and still empty all the way down.
fn still_empty(dir: &Path) -> bool {
    // its own handle: 0x4_0000 is FILE_ATTRIBUTE_EA here, not RECALL_ON_OPEN as in a listing (held_cloud_only)
    let plain = std::fs::symlink_metadata(dir).is_ok_and(|m| m.file_attributes() & 0x10 != 0 && !keep_dir(m.file_attributes() & !0x4_0000));
    let (mut seen, mut partial) = (0, false);
    plain && walk_empty(dir, 0, EMPTY_CAP, &mut seen, &mut partial).0 && !partial
}

// "Send 12 empty folders (counting the empty ones inside them) to the Recycle Bin?" with the first 4 named.
pub(crate) fn empty_ask_text(ko: bool, total: usize, names: &[String], partial: bool) -> String {
    let mut list = names.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > 4 {
        list.push_str(", …");
    }
    let nested = total > names.len();
    let mut text = match (ko, nested) {
        (true, true) => format!("빈 폴더 {total}개(그 안의 빈 폴더 포함)를 휴지통으로 보낼까요?"),
        (true, false) => format!("빈 폴더 {total}개를 휴지통으로 보낼까요?"),
        (false, true) => format!("Send {total} empty folders (counting the empty ones inside them) to the Recycle Bin?"),
        (false, false) if total == 1 => "Send 1 empty folder to the Recycle Bin?".to_string(),
        (false, false) => format!("Send {total} empty folders to the Recycle Bin?"),
    };
    text.push_str(&format!("\n\n{list}\n\n"));
    text.push_str(match ko {
        true => "파일이 하나라도(숨김 파일 포함) 든 폴더와 숨김·시스템 폴더, 링크는 그대로 둡니다.",
        false => "Folders holding any file (hidden ones too), hidden or system folders and links stay.",
    });
    if partial {
        text.push_str(match ko {
            true => "\n항목이 20만 개를 넘어 이 폴더의 일부만 확인했습니다.",
            false => "\nStopped after 200,000 items: only part of this folder was checked.",
        });
    }
    text
}

// "Remove empty folders in this folder…": live for a file system folder while no date sort / removal runs.
pub(crate) unsafe fn empty_menu(menu: HMENU, ok: bool) {
    let flags = if ok && !ORGANIZING.load(Ordering::SeqCst) { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_EMPTY, &HSTRING::from(tr2(M_EMPTY)));
}

// Picked from the ⇄ menu: the folder the pane shows now, looked through on a worker thread.
pub(crate) unsafe fn remove_empty(src: usize) {
    let root = app(|a| a.s.paths[src].clone());
    if !is_fs(&root) || ORGANIZING.swap(true, Ordering::SeqCst) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let done = OrganizingDone; // released when the worker ends, or right away if it can't start
    set_note(tr("Looking for empty folders…", "빈 폴더 찾는 중…").to_string());
    let ko = KO.load(Ordering::Relaxed);
    let busy = Busy::new();
    let job = std::thread::Builder::new().spawn(move || {
        let _busy = busy;
        let _done = done;
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        empty_work(Path::new(&root), ko);
        if com {
            CoUninitialize();
        }
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// Worker thread: the plan, one question (No by default), each folder checked again, then one undoable delete.
unsafe fn empty_work(root: &Path, ko: bool) {
    let note = |text: String| *SAVED.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
    let none = || if ko { "빈 폴더 없음" } else { "No empty folders" }.to_string();
    let plan = empty_plan(root, EMPTY_CAP);
    if plan.tops.is_empty() {
        note(none());
        return;
    }
    let names: Vec<String> = plan.tops.iter().map(|(p, _)| p.strip_prefix(root).unwrap_or(p).to_string_lossy().into_owned()).collect();
    let ask = HSTRING::from(empty_ask_text(ko, plan.total(), &names, plan.partial));
    let flags = MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST;
    if MessageBoxW(None, &ask, w!("Grids"), flags) != IDYES {
        return;
    }
    // anything that turned up meanwhile keeps its folder
    let tops: Vec<(PathBuf, usize)> = plan.tops.into_iter().filter(|(p, _)| still_empty(p)).collect();
    if tops.is_empty() {
        note(none());
        return;
    }
    let op = delete_dirs(&tops);
    let aborted = op.as_ref().map_or(true, |op| op.GetAnyOperationsAborted().map_or(true, |b| b.as_bool()));
    if let Err(e) = &op {
        if e.code() != COPYENGINE_E_USER_CANCELLED && e.code() != ERROR_CANCELLED.to_hresult() {
            let warn = format!("{}{}", tr("Removing failed: ", "지우지 못했습니다: "), e.message());
            _ = MessageBoxW(None, &HSTRING::from(warn), w!("Grids"), MB_ICONWARNING | MB_SETFOREGROUND);
        }
    }
    if aborted {
        return;
    }
    // what is really gone, not what was planned. Worded so it holds on a drive with no Recycle Bin too,
    // where Windows (after its own warning) deletes for good and Ctrl+Z has nothing to bring back.
    let gone: usize = tops.iter().filter(|(p, _)| std::fs::symlink_metadata(p).is_err()).map(|t| t.1).sum();
    note(match (gone, ko) {
        (0, _) => none(),
        (n, true) => format!("빈 폴더 {n}개를 지움 (휴지통으로 갔으면 Ctrl+Z로 되돌리기)"),
        (1, false) => "Removed 1 empty folder (Ctrl+Z brings it back from the Recycle Bin)".to_string(),
        (n, false) => format!("Removed {n} empty folders (Ctrl+Z brings them back from the Recycle Bin)"),
    });
}

// One shell delete for every folder: one progress window, one undo record. A folder the shell can't name
// (too long a path …) is left out, not the whole lot. Windows still warns before anything is deleted for good.
unsafe fn delete_dirs(dirs: &[(PathBuf, usize)]) -> Result<IFileOperation> {
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
    op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOFX_RECYCLEONDELETE | FOFX_ADDUNDORECORD)?;
    let mut any = false;
    for (d, _) in dirs {
        let item: Result<IShellItem> = SHCreateItemFromParsingName(&HSTRING::from(d.as_os_str()), None);
        let Ok(item) = item else { continue };
        any |= op.DeleteItem(&item, None).is_ok();
    }
    if !any {
        return Err(Error::from(E_FAIL));
    }
    op.PerformOperations()?;
    Ok(op)
}

// ---------- ⇄ menu: the selected folders' structure only, no files, made in another folder ----------
// Directory Opus' "Copy folder structure", XYplorer's "Paste Folder Structure": each selected folder by its own
// name in the target, and every folder under it, empty. Walked as remove_empty walks (keep_dir's folders and .git
// are left out and counted), planned to the end before anything is made; a folder already there is used as it is.
// Nothing is copied, so no Ctrl+Z: what is made is empty, and "Remove empty folders" clears it.

pub(crate) const ID_SKEL_TO: usize = 901; // ⇄ menu: + pane index (901–916; 801–816 are ID_UNPACK_TO's)
pub(crate) const ID_SKEL_CHOOSE: usize = 950; // ⇄ menu: "Choose another folder…" of the same submenu
pub(crate) const SKEL_CAP: usize = 20_000; // folders planned, at most

pub(crate) fn is_skel_pick(p: usize) -> bool {
    (ID_SKEL_TO..ID_SKEL_TO + MAXP).contains(&p) || p == ID_SKEL_CHOOSE
}

#[derive(Debug, Default)]
pub(crate) struct SkelPlan {
    pub(crate) dirs: Vec<PathBuf>, // relative to the target, each parent before what is in it
    pub(crate) skipped: usize,     // hidden, system, link, cloud-only folders and .git: left out with all under them
    pub(crate) partial: bool,      // stopped at the cap or EMPTY_DEPTH
}

// The folders to make for `tops` (the selection: files in it are passed over, a ZIP too).
pub(crate) fn tree_plan(tops: &[PathBuf], cap: usize) -> SkelPlan {
    let mut plan = SkelPlan::default();
    for top in tops {
        let Ok(m) = std::fs::symlink_metadata(top) else { continue };
        if m.file_attributes() & 0x10 == 0 {
            continue;
        }
        // its own handle: 0x4_0000 is FILE_ATTRIBUTE_EA here (still_empty); a drive root has no name to give
        let Some(name) = top.file_name().filter(|_| !keep_dir(m.file_attributes() & !0x4_0000)) else {
            plan.skipped += 1;
            continue;
        };
        if plan.dirs.len() >= cap {
            plan.partial = true;
            break;
        }
        plan.dirs.push(PathBuf::from(name));
        walk_tree(top, Path::new(name), 0, cap, &mut plan);
    }
    plan
}

fn walk_tree(dir: &Path, rel: &Path, depth: usize, cap: usize, plan: &mut SkelPlan) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    for e in list.flatten() {
        if plan.partial {
            return;
        }
        // the listing's own attributes: a link is never followed to read them
        let Ok(attr) = e.metadata().map(|m| m.file_attributes()) else { continue };
        if attr & 0x10 == 0 {
            continue;
        }
        let name = e.file_name();
        if keep_dir(attr) || name.eq_ignore_ascii_case(".git") {
            plan.skipped += 1;
            continue;
        }
        if depth >= EMPTY_DEPTH || plan.dirs.len() >= cap {
            plan.partial = true;
            return;
        }
        let sub = rel.join(&name);
        plan.dirs.push(sub.clone());
        walk_tree(&e.path(), &sub, depth + 1, cap, plan);
    }
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct SkelMade {
    pub(crate) made: usize,   // new folders
    pub(crate) there: usize,  // already there: used as they are
    pub(crate) clash: usize,  // a file by that name: that branch left out
    pub(crate) failed: usize, // couldn't be made (access, path length …): that branch left out
}

// Makes `dirs` (tree_plan's, parents first) under `dst`; never a file, never anything removed or replaced.
pub(crate) fn make_tree(dst: &Path, dirs: &[PathBuf]) -> SkelMade {
    let mut out = SkelMade::default();
    let mut cut: Vec<&Path> = Vec::new();
    for rel in dirs {
        if cut.iter().any(|c| rel.starts_with(c)) {
            continue;
        }
        let at = dst.join(rel);
        match std::fs::create_dir(&at) {
            Ok(()) => out.made += 1,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && at.is_dir() => out.there += 1,
            Err(e) => {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    out.clash += 1;
                } else {
                    out.failed += 1;
                }
                cut.push(rel);
            }
        }
    }
    out
}

// The status line's words when it is over: (text, warn).
pub(crate) fn skel_text(ko: bool, to: &str, m: &SkelMade, plan: &SkelPlan) -> (String, bool) {
    let mut s = match (ko, m.made) {
        (true, n) => format!("{to}에 빈 폴더 {n}개를 만듦"),
        (false, 1) => format!("Made 1 empty folder in {to}"),
        (false, n) => format!("Made {n} empty folders in {to}"),
    };
    let parts: [(usize, &str, &str); 4] = [
        (m.there, "{k} already there, left as they were", "이미 있던 {k}개는 그대로"),
        (plan.skipped, "{k} hidden, system or link folders skipped", "숨김·시스템·링크 폴더 {k}개는 건너뜀"),
        (m.clash, "{k} not made: a file has that name", "같은 이름의 파일이 있어 {k}개 못 만듦"),
        (m.failed, "{k} couldn't be made", "{k}개는 만들지 못함"),
    ];
    for (k, en, kr) in parts {
        if k > 0 {
            s += " · ";
            s += &if ko { kr } else { en }.replace("{k}", &k.to_string());
        }
    }
    s += if ko { " · 파일은 복사하지 않음" } else { " · no files copied" };
    if plan.partial {
        s += if ko { " · 폴더가 2만 개를 넘거나 너무 깊어 일부만" } else { " · only part: over 20,000 folders or too deep" };
    }
    if m.made > 0 {
        s += if ko { " · 되돌리기: ⇄ 빈 폴더 지우기" } else { " · to undo: ⇄ Remove empty folders" };
    }
    (s, m.made + m.there == 0 || m.clash > 0 || m.failed > 0 || plan.partial)
}

// The ⇄ menu's entry: live with a folder among the selection, judged from the attributes the view holds (no_dirs),
// so nothing is read from disk while the menu comes up. Rows: the other panes' folders, then any other.
pub(crate) unsafe fn skel_menu(menu: HMENU, src: usize, picked: &std::result::Result<Vec<String>, Pick>, no_dirs: bool, others: &[(usize, HSTRING, String)]) {
    let Ok(sub) = CreatePopupMenu() else { return };
    let ok = picked.is_ok() && !no_dirs && !ORGANIZING.load(Ordering::SeqCst);
    let here = app(|a| a.s.paths[src].clone());
    let keys = picked.as_ref().map(|p| src_keys(p)).unwrap_or_default();
    for (k, label, path) in others {
        let live = ok && is_fs(path) && !same_dir(path, &here) && !into_itself(&keys, path);
        _ = AppendMenuW(sub, if live { MF_STRING } else { MF_STRING | MF_GRAYED }, ID_SKEL_TO + k, label);
    }
    if !others.is_empty() {
        _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
    }
    _ = AppendMenuW(sub, if ok { MF_STRING } else { MF_STRING | MF_GRAYED }, ID_SKEL_CHOOSE, &HSTRING::from(tr2(M_CHOOSE)));
    _ = AppendMenuW(menu, if ok { MF_POPUP } else { MF_POPUP | MF_GRAYED }, sub.0 as usize, &HSTRING::from(tr2(M_SKEL)));
}

// Picked from the ⇄ menu: pane k's folder as the menu showed it, or one chosen now; checked again here, then the
// walk and the making on a worker thread (one at a time with the date sort and remove_empty).
pub(crate) unsafe fn skel_pick(src: usize, p: usize, picked: std::result::Result<Vec<String>, Pick>, others: &[(usize, HSTRING, String)]) {
    let beep = || _ = MessageBeep(MB_ICONWARNING);
    let say = |text: &str| {
        beep();
        set_note(text.to_string());
    };
    let here = app(|a| a.s.paths[src].clone());
    let dst = if p == ID_SKEL_CHOOSE {
        let got = choose_folder(app(|a| a.main), &here, false);
        focus_view(src);
        match got {
            Ok(Some(d)) => d,
            Ok(None) => return, // cancelled
            Err(_) => return beep(),
        }
    } else {
        let k = p - ID_SKEL_TO;
        let now = app(|a| a.s.paths.get(k).cloned().unwrap_or_default());
        if stale(k) || !others.iter().any(|(i, _, shown)| *i == k && *shown == now) {
            return fail(Fail::SendChanged, "");
        }
        now
    };
    let Ok(srcs) = picked else { return beep() };
    // the picker opens at this folder: confirming it at once would only find every folder already there
    if same_dir(&dst, &here) {
        return say(tr("That is the folder they are in: pick another one", "고른 폴더가 있는 바로 그 폴더임: 다른 곳을 고르세요"));
    }
    if !is_fs(&dst) {
        return say(tr("Folder structures are made only in a folder on disk", "폴더 구조는 디스크 폴더에만 만들 수 있음"));
    }
    if into_itself(&src_keys(&srcs), &dst) {
        return say(tr("A folder's structure can't go inside that folder itself", "폴더 구조를 그 폴더 자신의 안에 만들 수는 없음"));
    }
    if ORGANIZING.swap(true, Ordering::SeqCst) {
        return beep();
    }
    let done = OrganizingDone; // released when the worker ends, or right away if it can't start
    set_note(tr("Copying the folder structure…", "폴더 구조 복사 중…").to_string());
    let (ko, to) = (KO.load(Ordering::Relaxed), short_name(&dst));
    let busy = Busy::new();
    let job = std::thread::Builder::new().spawn(move || {
        let (_busy, _done) = (busy, done);
        let tops: Vec<PathBuf> = srcs.iter().map(PathBuf::from).collect();
        let plan = tree_plan(&tops, SKEL_CAP);
        if plan.dirs.is_empty() && plan.skipped == 0 {
            return save_note(if ko { "고른 항목 가운데 폴더가 없음" } else { "None of the selected items is a folder" }.to_string(), true);
        }
        let made = make_tree(Path::new(&dst), &plan.dirs);
        let (text, warn) = skel_text(ko, &to, &made, &plan);
        save_note(text, warn);
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// The photo's date taken (EXIF), as a local date; None when it has none. COM must be on in the calling thread
// (also batch rename's date rule, rename.rs read_taken).
pub(crate) unsafe fn date_taken(path: &str) -> Option<[u16; 6]> {
    date_taken_ft(path).map(local_date).filter(|d| d[0] != 0)
}

// The same date taken as the shell gives it (a UTC FILETIME, the moment Explorer's Date taken shows), before
// any local conversion: what "Set the date modified ▸ Photos: to the date taken" writes (touch.rs).
pub(crate) unsafe fn date_taken_ft(path: &str) -> Option<u64> {
    let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
    let ft = item.GetFileTime(&PKEY_Photo_DateTaken).ok()?;
    let ft = (ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64;
    (ft != 0).then_some(ft)
}

// One shell operation for every file, each into its own date folder: one progress window, one undo record.
// No owner window: the progress and conflict dialogs belong to the worker thread.
// A file gone meanwhile (renamed by a browser or sync, deleted elsewhere) is left out; the rest still move.
unsafe fn move_groups(parent: &str, groups: &[(String, Vec<String>)]) -> Result<IFileOperation> {
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
    op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR | FOFX_ADDUNDORECORD)?;
    let mut any = false;
    for (name, files) in groups {
        let dir = Path::new(parent).join(name);
        let to: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(dir.to_string_lossy().as_ref()), None)?;
        let (items, _) = crate::paste::split_missing(files, |f| SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(f), None))?;
        for item in &items {
            op.MoveItem(item, &to, PCWSTR::null(), None)?;
        }
        any |= !items.is_empty();
    }
    // an empty operation would fail (E_UNEXPECTED); the caller's count then says "No files moved"
    if any {
        op.PerformOperations()?;
    }
    Ok(op)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_folder_names() {
        let d = [2026, 3, 7, 14, 5, 9];
        assert_eq!(bucket_name(d, 0).as_deref(), Some("2026"));
        assert_eq!(bucket_name(d, 1).as_deref(), Some("2026-03"));
        assert_eq!(bucket_name(d, 2).as_deref(), Some("2026-03-07"));
        assert_eq!(bucket_name([2026, 11, 26, 0, 0, 0], 2).as_deref(), Some("2026-11-26"));
        // a time that couldn't be converted: no "0000-00" folder
        assert_eq!(bucket_name([0; 6], 1), None);
        // the date taken first, the date modified when there is none (or it is empty)
        let modified = [2025, 12, 31, 23, 0, 0];
        assert_eq!(pick_date(Some(d), modified), d);
        assert_eq!(pick_date(None, modified), modified);
        assert_eq!(pick_date(Some([0; 6]), modified), modified);
    }

    #[test]
    fn date_folder_plan() {
        let it = |p: &str, b: Option<&str>| (p.to_string(), b.map(str::to_string));
        let items = [it(r"C:\p\c.jpg", Some("2026-11")), it(r"C:\p\a.jpg", Some("2026-09")), it(r"C:\p\x.txt", None), it(r"C:\p\b.jpg", Some("2026-11"))];
        let (groups, undated) = group_plan(&items);
        assert_eq!(groups, [("2026-09".to_string(), vec![r"C:\p\a.jpg".to_string()]), ("2026-11".into(), vec![r"C:\p\c.jpg".into(), r"C:\p\b.jpg".into()])]);
        assert_eq!(undated, [r"C:\p\x.txt"]);
        // only files in one folder
        assert_eq!(common_parent(&[r"C:\p\a.jpg".into(), r"c:\P\b.jpg".into()]).as_deref(), Some(r"C:\p"));
        assert_eq!(common_parent(&[r"C:\p\a.jpg".into(), r"C:\q\b.jpg".into()]), None);
        assert_eq!(common_parent(&[]), None);
        // a USB / SD card root: "E:\" (a file system folder), never the drive-relative "E:"
        assert_eq!(common_parent(&[r"E:\a.jpg".into(), r"e:\b.jpg".into()]).as_deref(), Some(r"E:\"));
        assert!(is_fs(&common_parent(&[r"E:\a.jpg".into()]).unwrap()));
        assert!(photo_ext(r"C:\p\IMG_1.JPG") && photo_ext("x.heic") && photo_ext("raw.CR3") && !photo_ext("a.txt") && !photo_ext(r"C:\a.jpg\noext"));
        assert!(is_shell_pick(ID_ORG) && is_shell_pick(ID_ORG + 2) && !is_org_pick(ID_ORG + 3) && !is_org_pick(ID_EMPTY));
        assert!(is_shell_pick(ID_ORG_KIND) && is_org_pick(ID_ORG_KIND) && !is_org_pick(ID_ORG_KIND + 1) && !is_org_pick(ID_UNDELETE));
        assert_eq!((0..ORG_LEVELS).map(|k| org_level(ID_ORG + k)).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(org_level(ID_ORG_KIND), ORG_KIND);
        // its own number: no timer, no other ⇄ command
        assert!(![TIMER_PANE_FX, TIMER_SHELL, ID_UNDELETE, ID_UNBLOCK, ID_EMPTY, 1138].contains(&ID_ORG_KIND));
        assert!(!is_photo_pick(ID_ORG_KIND) && !is_touch_pick(ID_ORG_KIND));
        assert!(is_shell_pick(ID_EMPTY) && !is_shell_pick(ID_EMPTY + 1));
    }

    #[test]
    fn empty_folder_attributes() {
        assert!(!keep_dir(0x10) && !keep_dir(0x10 | 0x20)); // a plain folder
        assert!(keep_dir(0x10 | 0x400)); // junction / symbolic link: never followed
        assert!(keep_dir(0x10 | 0x2) && keep_dir(0x10 | 0x4) && keep_dir(0x10 | 0x2 | 0x4)); // .git, $RECYCLE.BIN, AppData
        assert!(keep_dir(0x10 | 0x40_0000) && keep_dir(0x10 | 0x4_0000) && keep_dir(0x10 | 0x1000)); // online-only / offline
    }

    #[test]
    fn empty_folder_plan() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL};
        let root = std::env::temp_dir().join(format!("grids-empty-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        let mk = |p: &str| std::fs::create_dir_all(root.join(p)).unwrap();
        let file = |p: &str| std::fs::write(root.join(p), b"x").unwrap();
        mk(r"a\b\c"); // a chain: only a, counted as 3
        mk("d");
        file(r"d\desktop.ini"); // a hidden-style file is content
        mk(r"e\f");
        file(r"e\g.txt"); // e stays, its empty f goes
        mk("h");
        mk(r".git\refs\heads"); // hidden: never walked into nor removed
        unsafe { SetFileAttributesW(&HSTRING::from(root.join(".git").as_os_str()), FILE_ATTRIBUTE_HIDDEN).unwrap() };
        mk(r"w\.git\refs\tags"); // a .git without its hidden bit (unzipped): still left alone, and so is w
        file("x.txt");
        let plan = empty_plan(&root, EMPTY_CAP);
        let tops: Vec<(String, usize)> = plan.tops.iter().map(|(p, n)| (p.strip_prefix(&root).unwrap().to_string_lossy().into_owned(), *n)).collect();
        assert_eq!(tops, [("a".to_string(), 3), (r"e\f".into(), 1), ("h".into(), 1)]);
        assert!(!plan.partial && plan.total() == 5);
        assert!(still_empty(&root.join("a")) && !still_empty(&root.join("e")) && !still_empty(&root.join(".git")));
        // the pane's own folder is never on the list, even when empty
        assert!(empty_plan(&root.join("h"), EMPTY_CAP).tops.is_empty());
        // the cap: a\b\c is 3 items; stopping at 2 leaves the whole chain alone
        let chain = root.join("a");
        assert_eq!(empty_plan(&chain, 1).tops.len(), 0);
        assert!(empty_plan(&chain, 1).partial);
        let two = empty_plan(&chain, 2);
        assert_eq!((two.tops.len(), two.partial), (1, false)); // b (with c), all seen
        let short = empty_plan(&root, 4);
        assert!(short.partial && short.tops.iter().all(|(p, _)| still_empty(p)));
        _ = unsafe { SetFileAttributesW(&HSTRING::from(root.join(".git").as_os_str()), FILE_ATTRIBUTE_NORMAL) };
        _ = std::fs::remove_dir_all(&root);
    }

    // ⇄ "Copy only the selected folders' structure": folders only, parents first, keep_dir's and .git left out and
    // counted, files passed over, a folder already there merged, a file by that name cutting only its branch.
    #[test]
    fn folder_structure_copy() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL};
        let root = std::env::temp_dir().join(format!("grids-skel-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        let mk = |p: &str| std::fs::create_dir_all(root.join(p)).unwrap();
        let file = |p: &str| std::fs::write(root.join(p), b"x").unwrap();
        mk(r"src\2026\01\raw");
        mk(r"src\2026\02");
        file(r"src\2026\01\a.jpg");
        file(r"src\note.txt");
        mk(r"src\hid\inner");
        unsafe { SetFileAttributesW(&HSTRING::from(root.join(r"src\hid").as_os_str()), FILE_ATTRIBUTE_HIDDEN).unwrap() };
        mk(r"src\.git\refs");
        mk(r"dst\src\2026"); // already there: used as it is
        file(r"dst\src\2026\02"); // a file by a folder's name: that branch only is left out
        file("loose.zip");
        let tops = [root.join("src"), root.join("loose.zip")];
        let plan = tree_plan(&tops, SKEL_CAP);
        let rel: Vec<String> = plan.dirs.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let at = |s: &str| rel.iter().position(|r| r == s).unwrap_or_else(|| panic!("{s} not in {rel:?}"));
        assert_eq!(rel.len(), 5, "{rel:?}");
        assert!(at("src") < at(r"src\2026") && at(r"src\2026") < at(r"src\2026\01") && at(r"src\2026\01") < at(r"src\2026\01\raw"));
        assert!(at(r"src\2026") < at(r"src\2026\02"));
        assert_eq!((plan.skipped, plan.partial), (2, false)); // hid and .git
        let made = make_tree(&root.join("dst"), &plan.dirs);
        assert_eq!(made, SkelMade { made: 2, there: 2, clash: 1, failed: 0 });
        assert!(root.join(r"dst\src\2026\01\raw").is_dir() && root.join(r"dst\src\2026\02").is_file());
        assert!(!root.join(r"dst\src\2026\01\a.jpg").exists() && !root.join(r"dst\src\note.txt").exists() && !root.join(r"dst\src\hid").exists());
        assert!(!root.join(r"dst\loose.zip").exists() && !root.join(r"dst\src\.git").exists());
        // again: everything there already, nothing new
        assert_eq!(make_tree(&root.join("dst"), &plan.dirs), SkelMade { made: 0, there: 4, clash: 1, failed: 0 });
        let (text, warn) = skel_text(false, "dst", &made, &plan);
        assert_eq!(text, "Made 2 empty folders in dst · 2 already there, left as they were · 2 hidden, system or link folders skipped · 1 not made: a file has that name · no files copied · to undo: ⇄ Remove empty folders");
        assert!(warn);
        let (ko, _) = skel_text(true, "dst", &SkelMade { made: 3, ..Default::default() }, &SkelPlan::default());
        assert_eq!(ko, "dst에 빈 폴더 3개를 만듦 · 파일은 복사하지 않음 · 되돌리기: ⇄ 빈 폴더 지우기");
        // the cap: only part
        let short = tree_plan(&tops[..1], 3);
        assert_eq!((short.dirs.len(), short.partial), (3, true));
        assert!(skel_text(false, "x", &SkelMade::default(), &short).0.contains("only part"));
        // a folder's structure into itself is refused before anything is walked (skel_pick)
        let keys = src_keys(&[root.join("src").to_string_lossy().into_owned()]);
        assert!(into_itself(&keys, &root.join(r"src\2026").to_string_lossy()) && !into_itself(&keys, &root.join("dst").to_string_lossy()));
        _ = unsafe { SetFileAttributesW(&HSTRING::from(root.join(r"src\hid").as_os_str()), FILE_ATTRIBUTE_NORMAL) };
        _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_folder_question() {
        let f = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let three = f(&[r"사진\2024-03", "old", r"temp\a"]);
        assert!(empty_ask_text(true, 12, &three, false).starts_with("빈 폴더 12개(그 안의 빈 폴더 포함)를 휴지통으로 보낼까요?\n\n사진\\2024-03, old, temp\\a\n"));
        assert!(empty_ask_text(false, 12, &three, false).starts_with("Send 12 empty folders (counting the empty ones inside them) to the Recycle Bin?"));
        assert!(empty_ask_text(false, 1, &f(&["old"]), false).starts_with("Send 1 empty folder to the Recycle Bin?\n\nold\n"));
        assert!(empty_ask_text(false, 3, &three, false).starts_with("Send 3 empty folders to the Recycle Bin?"));
        assert!(empty_ask_text(true, 3, &three, false).starts_with("빈 폴더 3개를 휴지통으로 보낼까요?"));
        let six = f(&["a", "b", "c", "d", "e", "f"]);
        assert!(empty_ask_text(false, 6, &six, false).contains("\n\na, b, c, d, …\n"));
        assert!(empty_ask_text(true, 6, &six, true).ends_with("이 폴더의 일부만 확인했습니다."));
        assert!(empty_ask_text(false, 6, &six, true).contains("only part of this folder"));
        assert!(!empty_ask_text(false, 6, &six, false).contains("200,000"));
    }

    #[test]
    fn date_folder_question() {
        let f = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let three = f(&["2026-09", "2026-10", "2026-11"]);
        assert!(ask_text(false, 37, &three, 0, false).starts_with("Move 37 files into 3 folders (2026-09, 2026-10, 2026-11)?"));
        assert!(ask_text(true, 37, &three, 0, false).starts_with("파일 37개를 폴더 3개(2026-09, 2026-10, 2026-11)로 옮길까요?"));
        assert!(ask_text(false, 1, &f(&["2026"]), 0, false).starts_with("Move 1 file into 1 folder (2026)?"));
        let six = f(&["2026-01", "2026-02", "2026-03", "2026-04", "2026-05", "2026-06"]);
        assert!(ask_text(false, 6, &six, 0, false).starts_with("Move 6 files into 6 folders (2026-01, 2026-02, 2026-03, 2026-04, …)?"));
        assert!(ask_text(true, 6, &six, 2, false).contains("날짜를 읽을 수 없는 파일 2개는 그대로 둡니다."));
        assert!(!ask_text(false, 6, &six, 0, false).contains("readable"));
        // the date wording, whole, as it was before the kind sort came
        let date = "Move 37 files into 3 folders (2026-09, 2026-10, 2026-11)?\n\nPhotos go by the date taken, other files by the date modified.\n2 file(s) without a readable date stay where they are.";
        assert_eq!(ask_text(false, 37, &three, 2, false), date);
        assert_eq!(ask_text(true, 37, &three, 0, false), "파일 37개를 폴더 3개(2026-09, 2026-10, 2026-11)로 옮길까요?\n\n사진은 찍은 날짜, 나머지는 수정한 날짜를 따릅니다.");
        // by kind: no word of dates
        let kinds = f(&["사진", "문서"]);
        let ko = "파일 5개를 폴더 2개(사진, 문서)로 옮길까요?\n\n확장명으로 종류를 나눕니다.\n어느 종류에도 들지 않는 파일 2개는 그대로 둡니다.";
        assert_eq!(ask_text(true, 5, &kinds, 2, true), ko);
        assert_eq!(ask_text(false, 5, &f(&["Documents", "Pictures"]), 0, true), "Move 5 files into 2 folders (Documents, Pictures)?\n\nFiles are sorted by extension.");
        assert!(ask_text(false, 5, &kinds, 1, true).ends_with("\n1 file(s) of no listed kind stay where they are."));
    }

    #[test]
    fn date_folder_done() {
        // all moved: the plural wording exactly as before
        assert_eq!(org_done_text(false, 37, 37, 3, false), "Moved 37 files into 3 date folders");
        assert_eq!(org_done_text(true, 37, 37, 3, false), "파일 37개를 날짜별 폴더 3개로 옮김");
        assert_eq!(org_done_text(false, 5, 5, 2, true), "Moved 5 files into 2 kind folders");
        assert_eq!(org_done_text(true, 5, 5, 2, true), "파일 5개를 종류별 폴더 2개로 옮김");
        // one file, one folder: singular in English
        assert_eq!(org_done_text(false, 1, 1, 1, false), "Moved 1 file into 1 date folder");
        assert_eq!(org_done_text(false, 3, 3, 1, true), "Moved 3 files into 1 kind folder");
        // some skipped in the conflict box (or a cancel halfway)
        assert_eq!(org_done_text(false, 25, 37, 3, false), "Moved 25 of 37 files into 3 date folders · 12 left where they were");
        assert_eq!(org_done_text(true, 25, 37, 3, false), "파일 37개 중 25개를 날짜별 폴더 3개로 옮김 · 12개는 제자리에 남음");
        assert_eq!(org_done_text(false, 1, 2, 1, false), "Moved 1 of 2 files into 1 date folder · 1 left where it was");
        assert_eq!(org_done_text(true, 4, 6, 2, true), "파일 6개 중 4개를 종류별 폴더 2개로 옮김 · 2개는 제자리에 남음");
        // none moved
        assert_eq!(org_done_text(false, 0, 37, 0, false), "No files moved");
        assert_eq!(org_done_text(true, 0, 37, 0, true), "옮긴 파일 없음");
        // the two languages carry the same numbers (moved, planned, folders, left)
        let nums = |s: &str| {
            let mut v: Vec<usize> = s.split(|c: char| !c.is_ascii_digit()).filter_map(|t| t.parse().ok()).collect();
            v.sort_unstable();
            v
        };
        for (m, p, f, k) in [(37, 37, 3, false), (25, 37, 3, false), (1, 2, 1, true), (1, 1, 1, false), (0, 9, 0, true), (6, 40, 2, true)] {
            assert_eq!(nums(&org_done_text(false, m, p, f, k)), nums(&org_done_text(true, m, p, f, k)), "{m} {p} {f}");
        }
    }

    #[test]
    fn kind_folders() {
        let k = |p: &str, ko: bool| kind_bucket(p, ko);
        assert_eq!(k(r"C:\d\IMG.JPG", false).as_deref(), Some("Pictures"));
        assert_eq!(k(r"C:\d\IMG.JPG", true).as_deref(), Some("사진"));
        assert_eq!(k(r"C:\d\raw.CR3", true).as_deref(), Some("사진")); // camera raw: not in FILE_KINDS, still a picture
        assert_eq!(k("clip.MKV", false).as_deref(), Some("Videos"));
        assert_eq!(k("song.flac", true).as_deref(), Some("음악"));
        assert_eq!(k("a.exe.txt", false).as_deref(), Some("Documents"));
        assert_eq!(k("보고서.hwpx", true).as_deref(), Some("문서"));
        assert_eq!(k("src.tar.gz", false).as_deref(), Some("Archives"));
        assert_eq!(k("setup.msi", true).as_deref(), Some("프로그램"));
        assert_eq!(k(r"C:\d.jpg\noext", false), None); // a dot in the folder's name only
        assert_eq!(k("README", false), None);
        assert_eq!(k("trailing.", false), None);
        assert_eq!(k("data.xyz", true), None);
        // the list's name colours go by the same kinds (a ".zip" folder is left out by its attributes, not here)
        let ix: Vec<Option<usize>> = ["A.PNG", "x.NEF", "m.Mp4", "s.mp3", "r.PDF", "a.tar.gz", ".zip", "run.EXE", "noext", "z."].map(kind_index).into();
        assert_eq!(ix, [Some(0), Some(0), Some(1), Some(2), Some(3), Some(4), Some(4), Some(5), None, None]);
        assert!(FILE_KINDS.len() == KIND_INK[0].len() && FILE_KINDS.len() == KIND_INK[1].len());
        // each kind's two names lead to each other
        for (en, ko, _) in FILE_KINDS {
            assert_eq!((kind_other_name(en), kind_other_name(ko)), (Some(ko), Some(en)));
        }
        assert_eq!(kind_other_name("2026-11"), None);
        // kind_folder: the other language's folder only when it alone is there
        let has = |dirs: &'static [&'static str]| move |n: &str| dirs.contains(&n);
        assert_eq!(kind_folder("사진", has(&[])), "사진");
        assert_eq!(kind_folder("사진", has(&["Pictures"])), "Pictures");
        assert_eq!(kind_folder("사진", has(&["사진", "Pictures"])), "사진");
        assert_eq!(kind_folder("Documents", has(&["문서"])), "문서");
        assert_eq!(kind_folder("Documents", has(&["Pictures", "사진"])), "Documents");
        // asked of the disk at most twice per call, whatever the file count
        let asked = std::cell::Cell::new(0);
        _ = kind_folder("음악", |_| {
            asked.set(asked.get() + 1);
            false
        });
        assert_eq!(asked.get(), 2);
        // with group_plan: sorted by folder name, the unlisted ones left where they are
        let paths = [r"C:\p\b.pdf", r"C:\p\a.jpg", r"C:\p\x.xyz", r"C:\p\c.docx", r"C:\p\s.zip"];
        let items: Vec<(String, Option<String>)> = paths.iter().map(|p| (p.to_string(), kind_bucket(p, false))).collect();
        let (groups, rest) = group_plan(&items);
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let want = [("Archives".to_string(), s(&[r"C:\p\s.zip"])), ("Documents".into(), s(&[r"C:\p\b.pdf", r"C:\p\c.docx"])), ("Pictures".into(), s(&[r"C:\p\a.jpg"]))];
        assert_eq!(groups, want);
        assert_eq!(rest, [r"C:\p\x.xyz"]);
    }

    // every chosen file gone while the question was up: no failure, nothing moved, no shell operation run
    #[test]
    fn move_groups_skips_gone_files() {
        let root = std::env::temp_dir().join(format!("grids-organize-test-{}", std::process::id()));
        std::fs::create_dir_all(root.join("2026")).unwrap();
        let files: Vec<String> = ["a.txt", "b.txt"].iter().map(|n| root.join(n).to_string_lossy().into_owned()).collect();
        for f in &files {
            std::fs::write(f, b"x").unwrap();
            std::fs::remove_file(f).unwrap();
        }
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let r = move_groups(&root.to_string_lossy(), &[("2026".to_string(), files)]);
            assert!(r.is_ok(), "{r:?}");
            drop(r);
            if com {
                CoUninitialize();
            }
        }
        assert_eq!(std::fs::read_dir(root.join("2026")).unwrap().count(), 0);
        _ = std::fs::remove_dir_all(&root);
    }
}
