use crate::*;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use windows::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, GetVolumeInformationW, GetVolumePathNameW, WIN32_FIND_DATAW};
use windows::Win32::System::IO::DeviceIoControl;

// ---------- ⇄ menu, Move: a big folder to another drive, a link (junction) left where it was, and back again ----------
// FreeMove, SymMover, Steam's library folders. Nothing is deleted until the copy, held against the original under a
// name no program knows, came out the same and has taken its place; any step that fails puts the original's name back.

pub(crate) const ID_MOVE_LINK: usize = 562; // ⇄ menu, next to ID_COPY_ALL
pub(crate) const M_MOVE_LINK: (&str, &str) = ("Move and &leave a link here…", "원래 자리에 연결을 남기고 옮기기…(&L)");
pub(crate) const M_LINK_BACK: (&str, &str) = ("Bring the &linked folder back here…", "연결한 폴더를 제자리로 되돌리기…(&L)");

const HOLD: &str = " (~grids)"; // after the name of the folder set aside
const JUNCTION: u32 = 0xA000_0003; // IO_REPARSE_TAG_MOUNT_POINT
const FSCTL_SET_REPARSE_POINT: u32 = 0x9_00A4;

type Said<T> = std::result::Result<T, String>; // Err: why, in the UI language

// What the junction at `p` points to (link_plain: None for a volume with no letter). None: no junction there.
fn junction(p: &str) -> Option<Option<String>> {
    let mut d = WIN32_FIND_DATAW::default();
    _ = unsafe { FindClose(FindFirstFileW(&HSTRING::from(api_path("", p)), &mut d).ok()?) };
    (d.dwFileAttributes & 0x400 != 0 && d.dwReserved0 == JUNCTION).then(|| std::fs::read_link(p).ok().and_then(|t| link_plain(&t.to_string_lossy(), "")))
}

// REPARSE_DATA_BUFFER of a junction to `target` (a plain path); None: too long for one (16 KB).
fn junction_data(target: &str) -> Option<Vec<u8>> {
    let (sub, print): (Vec<u16>, Vec<u16>) = (format!(r"\??\{target}").encode_utf16().collect(), target.encode_utf16().collect());
    let (s, p) = (sub.len() * 2, print.len() * 2);
    let len = 8 + s + 2 + p + 2;
    if len + 8 > 16 * 1024 {
        return None;
    }
    let mut out = JUNCTION.to_le_bytes().to_vec();
    // data length, reserved, then where each name starts and its length
    out.extend([len, 0, 0, s, s + 2, p].iter().flat_map(|&n| (n as u16).to_le_bytes()));
    out.extend(sub.iter().chain(&[0]).chain(&print).chain(&[0]).flat_map(|c| c.to_le_bytes()));
    Some(out)
}

// A junction made at `at` (nothing there yet) and looked through once; what was made goes again if that fails.
fn link_to(at: &str, target: &str) -> Result<()> {
    let data = junction_data(target).ok_or_else(|| Error::from(ERROR_FILENAME_EXCED_RANGE.to_hresult()))?;
    let dir = api_path("", at);
    std::fs::create_dir(&dir)?;
    let made = (|| {
        // FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT
        let f = std::fs::OpenOptions::new().write(true).custom_flags(0x0220_0000).open(&dir)?;
        let mut got = 0;
        unsafe { DeviceIoControl(HANDLE(f.as_raw_handle()), FSCTL_SET_REPARSE_POINT, Some(data.as_ptr() as _), data.len() as u32, None, 0, Some(&mut got), None)? };
        drop(f);
        if !junction(at).flatten().is_some_and(|t| same_dir(&t, target)) {
            return Err(E_FAIL.into());
        }
        std::fs::read_dir(at)?;
        Ok(())
    })();
    if made.is_err() {
        _ = std::fs::remove_dir(&dir); // the link alone, never what it points to
    }
    made
}

// A rename in place, never over anything. A virus scanner may hold a file for a moment: tried `tries` times more.
fn rename_to(from: &str, to: &str, mut tries: u32) -> Result<()> {
    let (a, b) = (HSTRING::from(api_path("", from)), HSTRING::from(api_path("", to)));
    loop {
        match unsafe { MoveFileExW(&a, &b, MOVE_FILE_FLAGS(0)) } {
            Err(e) if tries > 0 && [ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION].iter().any(|c| c.to_hresult() == e.code()) => {
                tries -= 1;
                std::thread::sleep(Duration::from_millis(200));
            }
            r => return r,
        }
    }
}

fn there(p: &str) -> bool {
    std::fs::symlink_metadata(api_path("", p)).is_ok()
}

fn at_path(text: &str, p: &str) -> String {
    text.replace("{path}", p)
}

// The bytes in `root`'s files, or what in it can't go this way: a link, an online-only file, a folder not read.
fn measure(root: &str) -> Said<u64> {
    let unread = |p: &Path| at_path(tr("couldn't read {path}", "읽지 못함: {path}"), &p.to_string_lossy());
    let link = |p: &Path| at_path(tr("there is a link in it: {path}", "안에 연결(링크)이 있음: {path}"), &p.to_string_lossy());
    let top = Path::new(root);
    if std::fs::symlink_metadata(top).map_err(|_| unread(top))?.file_attributes() & 0x400 != 0 {
        return Err(link(top));
    }
    let (mut sum, mut todo) = (0, vec![top.to_path_buf()]);
    while let Some(dir) = todo.pop() {
        for e in std::fs::read_dir(&dir).map_err(|_| unread(&dir))? {
            let (p, m) = e.and_then(|e| Ok((e.path(), e.metadata()?))).map_err(|_| unread(&dir))?;
            let attr = m.file_attributes();
            if attr & (0x1000 | 0x4_0000 | 0x40_0000) != 0 {
                return Err(at_path(tr("there is an online-only file in it: {path}", "안에 온라인 전용 파일이 있음: {path}"), &p.to_string_lossy()));
            } else if attr & 0x400 != 0 {
                return Err(link(&p));
            } else if attr & 0x10 != 0 {
                todo.push(p);
            } else {
                sum += m.len();
            }
        }
    }
    Ok(sum)
}

// All in `a` is in `b` too, each file of the same size and date. Names, sizes and dates only: not the contents.
fn same_tree(a: &str, b: &str) -> bool {
    let kids = std::fs::read_dir(a).and_then(|l| l.map(|e| Ok(e?.path().to_string_lossy().into_owned())).collect::<std::io::Result<Vec<_>>>());
    let Ok(kids) = kids else { return false };
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let p = update_plan(&kids, Path::new(b), &|d: &Path| upd_list(d, &|| false), usize::MAX, false, false, workers, &|_| false);
    Path::new(b).is_dir() && !p.over && p.new + p.newer + p.kept + p.size_only + p.odd + p.unread == 0
}

// Copies the folder (from, into, as).
type Copier<'a> = &'a dyn Fn(&str, &str, &str) -> Result<()>;

// The shell's copy. Left out of Ctrl+Z: undoing it later would delete the only copy there is.
unsafe fn shell_copy(from: &str, dir: &str, name: &str, flags: FILEOPERATION_FLAGS) -> Result<()> {
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
    op.SetOperationFlags(FOF_NOCONFIRMMKDIR | flags)?;
    let item = |p: &str| SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(p), None);
    op.CopyItem(&item(from)?, &item(dir)?, &HSTRING::from(name), None)?;
    op.PerformOperations()?;
    match op.GetAnyOperationsAborted()?.as_bool() {
        true => Err(ERROR_CANCELLED.to_hresult().into()),
        false => Ok(()),
    }
}

// Both ways: `from` copied to `dir`\`name`, set aside, compared; `swap` (told where the copy is) puts the link or the
// folder in its place; only then is the original deleted. Ok: its bytes, and where a part not deleted is.
fn carry(from: &str, dir: &str, name: &str, copy: Copier, swap: &dyn Fn(&str) -> Result<()>) -> Said<(u64, Option<String>)> {
    let (hold, at) = (format!("{from}{HOLD}"), Path::new(dir).join(name).to_string_lossy().into_owned());
    if let Some(p) = [&hold, &at].into_iter().find(|p| there(p)) {
        return Err(at_path(tr("already there: {path}", "이미 있음: {path}"), p));
    }
    let bytes = measure(from)?;
    if let Some(free) = free_on(Path::new(dir)).filter(|&f| f < bytes) {
        return Err(tr("not enough space: {need} needed, {free} free", "공간 부족: {need} 필요, {free} 남음").replace("{need}", &human(bytes)).replace("{free}", &human(free)));
    }
    let why = |e: Error| why_text(KO.load(Ordering::Relaxed), e.code(), true);
    let in_use = |e: Error| format!("{} ({})", tr("a file in it is open or can't be changed: close the programs using it", "안의 파일이 열려 있거나 바꿀 권한이 없음: 쓰는 프로그램을 닫으세요"), why(e));
    let put_back = || rename_to(&hold, from, 50).map_err(|_| at_path(tr("the original is now {path}", "원본은 지금 {path}"), &hold));
    // what a copy that won't be used left behind is never deleted here
    let but = |why: String| match there(&at) {
        true => format!("{why} · {}", at_path(tr("copy left at {path}", "남은 사본: {path}"), &at)),
        false => why,
    };
    // tried first: an open file shows before the long copy, not after it
    rename_to(from, &hold, 5).map_err(in_use)?;
    put_back()?;
    copy(from, dir, name).map_err(|e| but(why(e)))?;
    rename_to(from, &hold, 5).map_err(|e| but(in_use(e)))?;
    let done = match same_tree(&hold, &at) {
        true => swap(&at).map_err(why),
        false => Err(tr("the copy isn't the same as the original", "사본이 원본과 다름").to_string()),
    };
    if let Err(why) = done {
        return Err(but(match put_back() {
            Ok(()) => why,
            Err(lost) => format!("{why} · {lost}"),
        }));
    }
    let (left, _) = delete_items(&[hold], &|| false, &mut |_, _| {});
    Ok((bytes, left.into_iter().next()))
}

fn move_out(src: &str, dir: &str, copy: Copier) -> Said<(u64, Option<String>)> {
    carry(src, dir, &short_name(src), copy, &|at| link_to(src, at))
}

// The folder `target` the junction `link` points to, back in the junction's place.
fn bring_back(link: &str, target: &str, copy: Copier) -> Said<(u64, Option<String>)> {
    let home = Path::new(link).parent().map_or(String::new(), |p| p.to_string_lossy().into_owned());
    let done = carry(target, &home, &format!("{}{HOLD}", short_name(link)), copy, &|at| {
        if !junction(link).flatten().is_some_and(|t| same_dir(&t, target)) {
            return Err(ERROR_FILE_INVALID.to_hresult().into()); // changed meanwhile
        }
        std::fs::remove_dir(api_path("", link))?; // the link alone
        rename_to(at, link, 5)
    });
    // the link gone but the folder not in its place: linked again, the target has its name back by now
    match done {
        Err(why) if !there(link) && link_to(link, target).is_err() => Err(format!("{why} · {}", at_path(tr("the link is gone, the folder is {path}", "연결이 없어짐, 폴더는 {path}"), target))),
        done => done,
    }
}

// ---------- what may go where ----------

#[derive(Clone, Debug)]
struct Vol {
    root: String,
    kind: u32, // GetDriveTypeW: 2 removable, 3 fixed
    ntfs: bool,
    links: bool, // FILE_SUPPORTS_REPARSE_POINTS
}

// The volume `p` (a real path) is on.
unsafe fn vol(p: &str) -> Option<Vol> {
    let text = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]);
    let (mut root, mut fs, mut flags) = ([0u16; 512], [0u16; 64], 0);
    GetVolumePathNameW(&HSTRING::from(p), &mut root).ok()?;
    let root = text(&root);
    GetVolumeInformationW(&HSTRING::from(root.as_str()), None, None, None, Some(&mut flags), Some(&mut fs)).ok()?;
    Some(Vol { kind: GetDriveTypeW(&HSTRING::from(root.as_str())), ntfs: text(&fs) == "NTFS", links: flags & 0x80 != 0, root })
}

// Without the junctions, subst drives and short names on the way.
fn real(p: &str) -> Option<String> {
    link_plain(&std::fs::canonicalize(p).ok()?.to_string_lossy(), "")
}

const NO_CLOUD: (&str, &str) = ("Cloud folders (OneDrive …) can't be moved or linked this way", "클라우드 폴더(OneDrive 등)는 이렇게 옮기거나 연결할 수 없음");

// Why the folder (`names`: every path it goes by) can't go anywhere: said before a place is asked for. `known`: folders
// Windows keeps track of, true = nothing inside them goes either; `clouds`: the cloud apps' folders. `back`: to its link.
fn refuse_from(names: &[&str], vol: &Vol, back: bool, known: &[(String, bool)], clouds: &[String]) -> Option<(&'static str, &'static str)> {
    let under = |top: &str, p: &str| into_itself(&[dir_key(top)], p);
    if names.iter().any(|n| Path::new(n).parent().is_none()) {
        Some(("A whole drive can't be moved this way", "드라이브 전체는 이렇게 옮길 수 없음"))
    } else if names.iter().any(|n| known.iter().any(|(k, inside)| under(n, k) || (*inside && under(k, n)))) {
        Some(("Windows needs this folder where it is", "Windows가 쓰는 폴더이거나 그런 폴더가 들어 있어 옮길 수 없음"))
    } else if clouds.iter().any(|c| names.iter().any(|n| under(c, n) || under(n, c))) {
        Some(NO_CLOUD)
    } else if !matches!(vol.kind, 2 | 3) {
        Some(("This folder isn't on a drive of this PC (a network drive …): it can't be moved this way", "이 폴더는 이 PC의 드라이브에 있지 않아(네트워크 드라이브 등) 이렇게 옮길 수 없음"))
    } else if !back && !vol.links {
        Some(("No link can be left on the drive this folder is on: it isn't NTFS", "이 폴더가 있는 드라이브에는 연결을 남길 수 없음 (NTFS가 아님)"))
    } else {
        None
    }
}

// Why it can't go to `to`, the folder itself being fine.
fn refuse_to(to: &str, from_vol: &Vol, to_vol: &Vol, back: bool, clouds: &[String]) -> Option<(&'static str, &'static str)> {
    if clouds.iter().any(|c| into_itself(&[dir_key(c)], to)) {
        Some(NO_CLOUD)
    } else if same_dir(&from_vol.root, &to_vol.root) {
        Some(("It is on that drive already: pick a folder on another drive", "이미 그 드라이브에 있음: 다른 드라이브의 폴더를 고르세요"))
    } else if !(to_vol.kind == 3 || (back && to_vol.kind == 2)) {
        Some(("Only to a fixed drive of this PC, not a USB stick or a network drive", "이 PC의 고정 드라이브로만 옮길 수 있음 (USB 메모리·네트워크 제외)"))
    } else if !(if back { to_vol.links } else { to_vol.ntfs }) {
        Some(("Both drives must be NTFS", "두 드라이브 모두 NTFS여야 함"))
    } else {
        None
    }
}

// Windows' own folders: (path as registered or as it really is, nothing inside goes either).
unsafe fn known_dirs() -> Vec<(String, bool)> {
    let ids: [&'static GUID; 19] = [
        &FOLDERID_Windows, &FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86, &FOLDERID_ProgramData, &FOLDERID_UserProfiles, &FOLDERID_Profile, &FOLDERID_Public,
        &FOLDERID_Desktop, &FOLDERID_Documents, &FOLDERID_Downloads, &FOLDERID_Pictures, &FOLDERID_Music, &FOLDERID_Videos, &FOLDERID_LocalAppData,
        &FOLDERID_LocalAppDataLow, &FOLDERID_RoamingAppData, &FOLDERID_Startup, &FOLDERID_CommonStartup, &FOLDERID_Fonts,
    ];
    let mut out = Vec::new();
    for (k, id) in ids.into_iter().enumerate() {
        let Some(p) = go_path(GoTarget::Known(id)) else { continue };
        // one moved to a share isn't asked: no wait
        out.extend(nav::on_local_drive(&p).then(|| real(&p)).flatten().map(|r| (r, k == 0)));
        out.push((p, k == 0));
    }
    out
}

// The Move submenu's row for the selection: a folder goes out, a junction's folder comes back. None: no row.
pub(crate) unsafe fn link_row(picked: &[String], all_dirs: bool) -> Option<(&'static str, &'static str)> {
    let [p] = picked else { return None };
    if !all_dirs || Path::new(p).parent().is_none() {
        return None;
    }
    if !nav::on_local_drive(p) {
        return Some(M_MOVE_LINK); // a share isn't asked while the menu comes up; the pick says why not
    }
    match junction(p) {
        Some(to) => to.filter(|t| nav::on_local_drive(t)).map(|_| M_LINK_BACK),
        None => std::fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_symlink()).then_some(M_MOVE_LINK),
    }
}

fn ask_words(back: bool, from: &str, to: &str) -> String {
    let t = if back {
        tr(
            "Bring this folder back in place of its link?\n\n{from}  →  {to}\n\nClose the programs using it first. The folder there is deleted, without the Recycle Bin, once the copy here is checked (names, sizes, dates). Ctrl+Z can't undo this.",
            "이 폴더를 연결이 있는 제자리로 되돌릴까요?\n\n{from}  →  {to}\n\n이 폴더를 쓰는 프로그램을 먼저 닫으세요. 사본을 확인(이름·크기·날짜)한 뒤 그쪽 폴더는 휴지통 없이 지웁니다. Ctrl+Z로 되돌릴 수 없습니다.",
        )
    } else {
        tr(
            "Move this folder and leave a link in its place?\n\n{from}  →  {to}\n\nPrograms and shortcuts keep opening it at the old path, but not while drive {drive} is missing. Close the programs using it first.\n\nThe original is deleted, without the Recycle Bin, once the copy is checked (names, sizes, dates). Ctrl+Z can't undo this; the same menu item on the link brings the folder back.",
            "이 폴더를 옮기고 원래 자리에 연결을 남길까요?\n\n{from}  →  {to}\n\n프로그램과 바로 가기는 옛 경로로 그대로 열립니다. 단, {drive} 드라이브가 없으면 열리지 않습니다. 이 폴더를 쓰는 프로그램을 먼저 닫으세요.\n\n원본은 사본을 확인(이름·크기·날짜)한 뒤 휴지통 없이 지웁니다. Ctrl+Z로 되돌릴 수 없고, 연결을 골라 같은 메뉴를 누르면 제자리로 돌아옵니다.",
        )
    };
    t.replace("{drive}", to.get(..2).unwrap_or_default()).replace("{from}", from).replace("{to}", to)
}

// The status line's words when it is over, and whether they warn.
fn link_done(back: bool, name: &str, from: &str, to: &str, got: Said<(u64, Option<String>)>) -> (String, bool) {
    match got {
        Err(why) => (if back { tr("Not brought back: {name} · {why}", "되돌리지 못함: {name} · {why}") } else { tr("Not moved: {name} · {why}", "옮기지 못함: {name} · {why}") }.replace("{name}", name).replace("{why}", &why), true),
        Ok((bytes, left)) => {
            let t = if back { tr("Back in place: {name} → {to} · link removed", "되돌림: {name} → {to} · 연결은 지움") } else { tr("Moved: {name} → {to} · link left in its place", "옮김: {name} → {to} · 원래 자리에 연결을 남김") };
            let rest = match &left {
                Some(p) => at_path(tr("part of the original couldn't be deleted: {path}", "원본 일부를 지우지 못함: {path}"), p),
                None => tr("{size} freed on {drive}", "{drive} {size} 비움").replace("{size}", &human(bytes)).replace("{drive}", from.get(..2).unwrap_or_default()),
            };
            (format!("{} · {rest}", t.replace("{name}", name).replace("{to}", to)), left.is_some())
        }
    }
}

// Picked from the ⇄ menu: looked at again, asked once, then on a worker in its turn for the disk it writes to.
pub(crate) unsafe fn move_link_pick(src: usize, picked: Vec<String>) {
    let (Some(row), Some(p)) = (link_row(&picked, true), picked.first().cloned()) else { return fail(Fail::SendCant, "") };
    let (back, main, name) = (row == M_LINK_BACK, app(|a| a.main), short_name(&p));
    let home = Path::new(&p).parent().map_or(String::new(), |d| d.to_string_lossy().into_owned());
    let from = if back { junction(&p).flatten().unwrap_or_default() } else { p.clone() };
    let Some(real_from) = real(&from) else { return fail(Fail::SendCant, "") };
    let Some(a) = vol(&real_from) else { return fail(Fail::SendCant, "") };
    let clouds: Vec<String> = app(|a| a.clouds.iter().map(|c| c.reg.path.clone()).collect());
    let mut known = known_dirs();
    known.push((format!("{}$Recycle.Bin", a.root), true));
    if let Some(why) = refuse_from(&[&p, &from, &real_from], &a, back, &known, &clouds) {
        return warn(tr2(why).into());
    }
    let dir = if back {
        home.clone()
    } else {
        let got = choose_folder(main, &home, true);
        focus_view(src);
        match got {
            Ok(Some(d)) => d,
            Ok(None) => return, // cancelled
            Err(_) => return fail(Fail::SendCant, ""),
        }
    };
    let Some(dir) = real(&dir) else { return fail(Fail::SendCant, "") };
    let Some(b) = vol(&dir) else { return fail(Fail::SendCant, "") };
    if let Some(why) = refuse_to(&dir, &a, &b, back, &clouds) {
        return warn(tr2(why).into());
    }
    let to = if back { p.clone() } else { Path::new(&dir).join(&name).to_string_lossy().into_owned() };
    if !back && there(&to) {
        return warn(at_path(tr("Not moved: {path} is already there", "옮기지 않음: {path}이(가) 이미 있음"), &to));
    }
    if !ask_do(Some(main), "Grids", &ask_words(back, &from, &to), if back { tr("&Yes, bring it back", "되돌리기(&Y)") } else { tr("&Yes, move it", "옮기기(&Y)") }, tr2(NO_CANCEL), true, false) {
        return;
    }
    let label = turn_label(KO.load(Ordering::Relaxed), ("Move {n} with a link", "연결로 {n} 이동"), 1, &dir);
    let key = queue_key(std::slice::from_ref(&from), &dir, false);
    copy_job(key, label, tr("Moving the folder…", "폴더 옮기는 중…"), move |go| {
        if !go {
            return Err(ERROR_CANCELLED.to_hresult().into());
        }
        let copy = |f: &str, d: &str, n: &str| {
            shell_copy(f, d, n, FILEOPERATION_FLAGS(0))?;
            save_note(tr("Checking the copy, then deleting the original…", "사본을 확인하고 원본을 지우는 중…").into(), false);
            Ok(())
        };
        let got = if back { bring_back(&p, &from, &copy) } else { move_out(&from, &dir, &copy) };
        for d in [&home, &dir] {
            SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_PATHW, Some(HSTRING::from(d.as_str()).as_ptr() as _), None);
        }
        Ok(link_done(back, &name, &from, &to, got))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junction_bytes() {
        let d = junction_data(r"D:\게임").unwrap();
        // tag; 40 bytes of data, reserved; the name at 0 for 18, the shown one at 20 for 10
        assert_eq!(d[..16], [3, 0, 0, 0xA0, 40, 0, 0, 0, 0, 0, 18, 0, 20, 0, 10, 0]);
        let names: Vec<u16> = d[16..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(String::from_utf16(&names).unwrap(), "\\??\\D:\\게임\0D:\\게임\0");
        assert_eq!(junction_data(&format!(r"D:\{}", "x".repeat(5000))), None);
    }

    #[test]
    fn what_may_go_where() {
        let v = |root: &str, kind, ntfs, links| Vol { root: root.into(), kind, ntfs, links };
        let (c, d, refs) = (v(r"C:\", 3, true, true), v(r"D:\", 3, true, true), v(r"R:\", 3, false, true));
        let known = [(r"C:\Windows".to_string(), true), (r"C:\Program Files".to_string(), false), (r"C:\Users\me\Documents".to_string(), false)];
        let clouds = [r"C:\Users\me\OneDrive".to_string(), r"D:\Box".to_string()];
        let no = |name: &str, to: &str, a: &Vol, b: &Vol, back| {
            refuse_from(&[name], a, back, &known, &clouds).or_else(|| refuse_to(to, a, b, back, &clouds)).map(|w| w.0.split(' ').next().unwrap())
        };
        for (name, to, a, b, back, want) in [
            (r"C:\Games", r"D:\", &c, &d, false, None),
            (r"C:\Program Files\Game", r"D:\x", &c, &d, false, None), // inside is fine, itself not
            (r"C:\program files", r"D:\x", &c, &d, false, Some("Windows")),
            (r"C:\Users", r"D:\x", &c, &d, false, Some("Windows")), // Documents is in it
            (r"C:\Windows\Fonts2", r"D:\x", &c, &d, false, Some("Windows")),
            (r"C:\", r"D:\x", &c, &d, false, Some("A")),
            (r"C:\Users\me\OneDrive\a", r"D:\x", &c, &d, false, Some("Cloud")),
            (r"C:\Games", r"D:\Box\x", &c, &d, false, Some("Cloud")),
            (r"D:\Games", r"D:\x", &d, &v(r"d:\", 3, true, true), false, Some("It")),
            (r"C:\Games", r"E:\", &c, &v(r"E:\", 2, true, true), false, Some("Only")),
            (r"C:\Games", r"N:\", &c, &v(r"N:\", 4, true, true), false, Some("Only")),
            (r"N:\Games", r"D:\", &v(r"N:\", 4, true, true), &d, false, Some("This")), // the folder's fault, not the place's
            (r"X:\Games", r"D:\", &v(r"X:\", 3, false, false), &d, false, Some("No")),
            (r"C:\Games", r"X:\", &c, &v(r"X:\", 3, false, false), false, Some("Both")), // exFAT
            (r"R:\Games", r"D:\", &refs, &d, false, None),
            (r"C:\Games", r"R:\", &c, &refs, false, Some("Both")),
            (r"D:\Games", r"R:\", &d, &refs, true, None), // back to a ReFS drive it came from
        ] {
            assert_eq!(no(name, to, a, b, back), want, "{name} → {to}");
        }
    }

    // Real folders on one drive (the drives are checked before these functions), the shell's own copy.
    #[test]
    fn moves_and_brings_back() {
        let root = std::env::temp_dir().join(format!("grids-movelink-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        let s = |n: &str| root.join(n).to_string_lossy().into_owned();
        let read = |n: &str| std::fs::read_to_string(root.join(n)).unwrap_or_default();
        std::fs::create_dir_all(root.join(r"c\게임\sub\empty")).unwrap();
        std::fs::create_dir_all(root.join("d")).unwrap();
        std::fs::write(root.join(r"c\게임\a.txt"), "one").unwrap();
        std::fs::write(root.join(r"c\게임\sub\b.txt"), "two").unwrap();
        let (src, far, dir) = (s(r"c\게임"), s(r"d\게임"), s("d"));
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
        let copy = |f: &str, d: &str, n: &str| unsafe { shell_copy(f, d, n, FOF_NO_UI) };
        let never = |_: &str, _: &str, _: &str| -> Result<()> { panic!("copied") };
        let whole = |p: &str| junction(&s(p)).is_none() && !there(&format!("{}{HOLD}", s(p))) && read(&format!(r"{p}\a.txt")) == "one" && read(&format!(r"{p}\sub\b.txt")) == "two";

        // a file open: seen before anything is copied; opened during the copy: the original keeps its name
        let held = std::fs::File::open(root.join(r"c\게임\sub\b.txt")).unwrap();
        assert!(move_out(&src, &dir, &never).is_err() && whole(r"c\게임"));
        drop(held);
        let held = RefCell::new(None);
        let late = |f: &str, d: &str, n: &str| {
            *held.borrow_mut() = std::fs::File::open(Path::new(f).join(r"sub\b.txt")).ok();
            copy(f, d, n)
        };
        let got = move_out(&src, &dir, &late);
        assert!(got.as_ref().is_err_and(|e| e.ends_with(&far)) && whole(r"c\게임"), "{got:?}"); // and says where the copy is
        drop(held);
        std::fs::remove_dir_all(&far).unwrap();

        // a copy that isn't the same, either way
        let bad = |f: &str, d: &str, n: &str| {
            copy(f, d, n)?;
            Ok(std::fs::remove_file(Path::new(d).join(n).join(r"sub\b.txt"))?)
        };
        assert!(move_out(&src, &dir, &bad).is_err() && whole(r"c\게임"));
        assert!(move_out(&src, &dir, &never).is_err()); // that copy is in the way
        std::fs::remove_dir_all(&far).unwrap();

        // there: the same files by the old path, through a junction
        assert_eq!(move_out(&src, &dir, &copy), Ok((6, None)));
        assert!(whole(r"d\게임") && !there(&format!("{src}{HOLD}")));
        assert!(junction(&src).flatten().is_some_and(|t| same_dir(&t, &far)) && read(r"c\게임\sub\b.txt") == "two");
        assert!(root.join(r"c\게임\sub\empty").is_dir());
        // a folder with a link in it stays
        assert!(move_out(&s("c"), &dir, &never).is_err() && junction(&src).is_some());

        // and back; after a bad copy the link still works
        assert!(bring_back(&src, &far, &bad).is_err() && whole(r"d\게임") && junction(&src).is_some() && read(r"c\게임\a.txt") == "one");
        std::fs::remove_dir_all(format!("{src}{HOLD}")).unwrap();
        assert_eq!(bring_back(&src, &far, &copy), Ok((6, None)));
        assert!(whole(r"c\게임") && !there(&far) && !there(&format!("{far}{HOLD}")) && root.join(r"c\게임\sub\empty").is_dir());
        if com {
            unsafe { CoUninitialize() };
        }
        _ = std::fs::remove_dir_all(&root);
    }
}
