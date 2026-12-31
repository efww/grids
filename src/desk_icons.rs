use crate::*;
use std::collections::HashMap;

// ---------- View > Windows integration: the desktop icons' places, saved and put back ----------
// (DesktopOK's and Fences' icon layouts) Unplugging a monitor or another resolution shuffles the desktop's icons, and
// Windows keeps no layout to go back to. Kept per monitor setup (mon_sig) in a text file next to grids.exe; nothing
// moves by itself. Both commands ask before a layout is lost: the saved one (save) or the one on screen (put back).

pub(crate) const DESK_FILE: &str = "grids-desktop.txt";
/// Monitor setups kept, newest first.
pub(crate) const DESK_SETS: usize = 8;

type At = [i32; 2];
type Icons = Vec<(String, At)>; // parsing name (a path, or ::{…} for the Recycle Bin), place in the desktop's list

/// One monitor setup's icons.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct DeskSet {
    sig: String,
    cell: At, // icon spacing when saved, [0, 0] if unknown: another icon size or scale makes the places approximate
    icons: Icons,
}

// The file: "[monitor setup]", "cell=w,h", then "x,y=name" a line. The place comes first, so a name with '=' or
// brackets reads back whole. A line that makes no sense is skipped; under a broken "[" line all are, rather than
// taken for the setup above.
fn parse_desk(text: &str) -> Vec<DeskSet> {
    let at = |s: &str| -> Option<At> {
        let (x, y) = s.split_once(',')?;
        Some([x.trim().parse().ok()?, y.trim().parse().ok()?])
    };
    let mut out: Vec<DeskSet> = Vec::new();
    let mut inside = false;
    for line in text.trim_start_matches('\u{feff}').lines() {
        if let Some(head) = line.strip_prefix('[') {
            let sig = head.trim_end().strip_suffix(']').filter(|s| !s.is_empty());
            inside = sig.is_some();
            out.extend(sig.map(|s| DeskSet { sig: s.into(), cell: [0, 0], icons: Vec::new() }));
            continue;
        }
        let (Some(set), Some((key, val))) = (out.last_mut().filter(|_| inside), line.split_once('=')) else { continue };
        if key == "cell" {
            set.cell = at(val).unwrap_or_default();
        } else if let (Some(p), false) = (at(key), val.is_empty()) {
            set.icons.push((val.into(), p));
        }
    }
    out
}

fn desk_text(sets: &[DeskSet]) -> String {
    let mut out = String::new();
    for s in sets {
        out += &format!("[{}]\ncell={}\n", s.sig, join(&s.cell));
        for (name, at) in &s.icons {
            out += &format!("{}={name}\n", join(at));
        }
    }
    out
}

/// `new` in front in place of its setup's old one; the oldest past DESK_SETS goes.
fn put_set(sets: &mut Vec<DeskSet>, new: DeskSet) {
    sets.retain(|s| s.sig != new.sig);
    sets.insert(0, new);
    sets.truncate(DESK_SETS);
}

/// What to move: (index in `now`, saved place) of the icons not where they were saved, and how many saved ones are
/// gone. Icons that came since aren't in it.
fn desk_plan(saved: &[(String, At)], now: &[(String, At)]) -> (Vec<(usize, At)>, usize) {
    let mut want: HashMap<&str, At> = saved.iter().map(|(n, p)| (n.as_str(), *p)).collect();
    let mut moves = Vec::new();
    for (i, (name, at)) in now.iter().enumerate() {
        if let Some(p) = want.remove(name.as_str()).filter(|p| p != at) {
            moves.push((i, p));
        }
    }
    (moves, want.len())
}

fn icons_en(n: usize) -> String {
    format!("{n} desktop icon{}", if n == 1 { "" } else { "s" })
}

pub(crate) fn desk_saved_note(ko: bool, n: usize, monitors: usize) -> String {
    match ko {
        true => format!("바탕 화면 아이콘 {n}개의 자리를 저장함 (모니터 {monitors}대)"),
        false => format!("Saved the places of {} ({monitors} monitor{})", icons_en(n), if monitors == 1 { "" } else { "s" }),
    }
}

// `off`: still not on their saved place, read back after the move; `gone`: saved but no longer on the desktop.
fn desk_back_note(ko: bool, moved: usize, off: usize, gone: usize) -> String {
    let mut out = match (ko, moved) {
        (true, 0) => "저장한 자리로 옮긴 아이콘 없음".to_string(),
        (true, n) => format!("바탕 화면 아이콘 {n}개를 저장한 자리로 옮김"),
        (false, 0) => "No icon moved to its saved place".to_string(),
        (false, n) => format!("Moved {} back where saved", icons_en(n)),
    };
    if off > 0 {
        out += &if ko { format!(" · {off}개는 Windows가 다른 자리에 둠") } else { format!(" · Windows put {off} elsewhere") };
    }
    out + &gone_text(ko, gone)
}

fn gone_text(ko: bool, gone: usize) -> String {
    match (ko, gone) {
        (_, 0) => String::new(),
        (true, n) => format!(" · 없어진 항목 {n}개는 건너뜀"),
        (false, n) => format!(" · skipped {n} no longer there"),
    }
}

// `resized`: the icon spacing isn't the saved one.
// shortcut: saved places aren't converted to the new spacing (icons on the right would land off screen), only said here;
// convert per monitor if people keep layouts across scales.
fn desk_ask(ko: bool, n: usize, resized: bool) -> String {
    let mut out = match ko {
        true => format!("바탕 화면 아이콘 {n}개를 저장한 자리로 옮길까요?\n\n지금 자리는 남지 않습니다. 저장한 뒤 새로 생긴 아이콘은 그대로 둡니다."),
        false => format!("Move {} back where saved?\n\nWhere they are now isn't kept. Icons added since the save stay where they are.", icons_en(n)),
    };
    if resized {
        out += match ko {
            true => "\n\n아이콘 크기나 화면 배율이 저장할 때와 달라 자리가 어긋나거나 겹칠 수 있습니다.",
            false => "\n\nThe icon size or display scale isn't what it was when saved, so icons may land a little off or overlap.",
        };
    }
    out
}

fn desk_path() -> PathBuf {
    ini_path().with_file_name(DESK_FILE)
}

// No file yet is no layouts; one that can't be read is an error, so a save never writes over it.
fn load_sets() -> std::io::Result<Vec<DeskSet>> {
    match std::fs::read(desk_path()) {
        Ok(b) => Ok(parse_desk(&String::from_utf8_lossy(&b))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

unsafe fn file_warn(e: std::io::Error) {
    warn(tr("Can't read or write {file} next to grids.exe: {why}", "grids.exe 옆의 {file}를 읽거나 쓸 수 없음: {why}").replace("{file}", DESK_FILE).replace("{why}", &e.to_string()));
}

// The desktop as Explorer shows it now.
struct Desk {
    view: IFolderView2,
    pidls: Vec<*const ITEMIDLIST>, // one for one with icons
    icons: Icons,
    cell: At,
}

impl Drop for Desk {
    fn drop(&mut self) {
        for &p in &self.pidls {
            unsafe { CoTaskMemFree(Some(p as _)) };
        }
    }
}

// Calls into explorer.exe, which pump messages: never inside app().
unsafe fn read_desk() -> Result<Desk> {
    let wins: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
    let mut hwnd = 0;
    let found = wins.FindWindowSW(&VARIANT::from(CSIDL_DESKTOP as i32), &VARIANT::default(), SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
    let sb: IShellBrowser = found.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
    let view: IFolderView2 = sb.QueryActiveShellView()?.cast()?;
    let sf: IShellFolder = view.GetFolder()?;
    let mut cell = POINT::default();
    _ = view.GetSpacing(&mut cell);
    let n = view.ItemCount(SVGIO_ALLVIEW)?;
    let mut d = Desk { view, pidls: Vec::new(), icons: Vec::new(), cell: [cell.x, cell.y] };
    for i in 0..n {
        let Ok(p) = d.view.Item(i) else { continue }; // deleted meanwhile
        let (mut sr, mut name) = (STRRET::default(), PWSTR::null());
        let named = sf.GetDisplayNameOf(p, SHGDN_FORPARSING, &mut sr).is_ok() && StrRetToStrW(&mut sr, Some(p), &mut name).is_ok();
        let name = if named { pwstr(name) } else { String::new() };
        match d.view.GetItemPosition(p) {
            Ok(at) if !name.is_empty() => {
                d.pidls.push(p);
                d.icons.push((name, [at.x, at.y]));
            }
            _ => CoTaskMemFree(Some(p as _)),
        }
    }
    // icons there but none readable: Explorer stopped answering
    if n > 0 && d.icons.is_empty() { Err(E_FAIL.into()) } else { Ok(d) }
}

unsafe fn no_desk() {
    warn(tr("Can't read the desktop: Explorer isn't running or doesn't answer", "바탕 화면을 읽을 수 없음: 탐색기가 꺼져 있거나 응답하지 않음").into());
}

static DESK_BUSY: AtomicBool = AtomicBool::new(false);

// Held through a whole command, its question too: the calls and the box pump messages, so the menu can be picked again.
struct DeskRun;

impl DeskRun {
    fn start() -> Option<DeskRun> {
        (!DESK_BUSY.swap(true, Ordering::Relaxed)).then_some(DeskRun)
    }
}

impl Drop for DeskRun {
    fn drop(&mut self) {
        DESK_BUSY.store(false, Ordering::Relaxed);
    }
}

pub(crate) unsafe fn save_desk_icons(main: HWND) {
    let Some(_run) = DeskRun::start() else { return };
    let (Some(sig), Ok(desk)) = (monitor_sig(), read_desk()) else { return no_desk() };
    if desk.icons.is_empty() {
        return warn(tr("No icons on the desktop to save", "바탕 화면에 저장할 아이콘이 없음").into());
    }
    let mut sets = match load_sets() {
        Ok(s) => s,
        Err(e) => return file_warn(e),
    };
    // picked by mistake with the icons shuffled, this would lose the tidy layout
    let differ = sets.iter().find(|s| s.sig == sig).map_or(0, |s| desk_plan(&s.icons, &desk.icons).0.len());
    if differ > 0 {
        let ask = tr(
            "Save over the places saved for this monitor setup?\n\nIcons not where they were saved: {n}. The saved places are lost. To put shuffled icons back instead, cancel and pick \"{back}\".",
            "이 모니터 구성으로 저장해 둔 자리를 덮어쓸까요?\n\n저장한 자리와 다른 아이콘: {n}개. 저장해 둔 자리는 사라집니다. 뒤섞인 아이콘을 되돌리려면 취소하고 '{back}'를 누르세요.",
        );
        let back = VIEW_WIN.iter().find(|v| v.0 == ID_DESK_BACK).map_or(String::new(), |v| menu_shown(tr(v.1, v.2)));
        let ask = ask.replace("{n}", &differ.to_string()).replace("{back}", &back);
        if !ask_do(Some(main), "Grids", &ask, tr("&Yes, save over", "덮어쓰기(&Y)"), tr2(NO_CANCEL), true, false) {
            return;
        }
    }
    let (n, monitors) = (desk.icons.len(), sig.split(';').count());
    put_set(&mut sets, DeskSet { sig, cell: desk.cell, icons: desk.icons.clone() });
    match write_ini(&desk_path(), &desk_text(&sets)) {
        Ok(()) => set_note(desk_saved_note(KO.load(Ordering::Relaxed), n, monitors)),
        Err((_, e)) => file_warn(e),
    }
}

pub(crate) unsafe fn restore_desk_icons(main: HWND) {
    let Some(_run) = DeskRun::start() else { return };
    let ko = KO.load(Ordering::Relaxed);
    let (Some(sig), Ok(desk)) = (monitor_sig(), read_desk()) else { return no_desk() };
    let sets = match load_sets() {
        Ok(s) => s,
        Err(e) => return file_warn(e),
    };
    let Some(set) = sets.iter().find(|s| s.sig == sig) else {
        return warn(tr("No icon places saved for this monitor setup", "이 모니터 구성에서는 아이콘 자리를 저장한 적이 없음").into());
    };
    let (moves, gone) = desk_plan(&set.icons, &desk.icons);
    if moves.is_empty() {
        return set_note(tr("Desktop icons are already where saved", "바탕 화면 아이콘이 이미 모두 저장한 자리에 있음").to_string() + &gone_text(ko, gone));
    }
    if desk.view.GetCurrentFolderFlags().is_ok_and(|f| f & FWF_AUTOARRANGE.0 as u32 != 0) {
        return warn(tr(
            "Windows arranges the icons itself: right-click the desktop > View, turn off Auto arrange icons",
            "'아이콘 자동 정렬'이 켜져 있어 옮길 수 없음: 바탕 화면 오른쪽 클릭 > 보기에서 끄세요",
        ).into());
    }
    let resized = set.cell != desk.cell && ![set.cell, desk.cell].contains(&[0, 0]);
    if !ask_do(Some(main), "Grids", &desk_ask(ko, moves.len(), resized), tr("&Yes, move", "옮기기(&Y)"), tr2(NO_CANCEL), false, false) {
        return;
    }
    // the desktop and the monitors as they are after the question
    if monitor_sig().as_ref() != Some(&sig) {
        return warn(tr("The monitor setup changed meanwhile: nothing moved", "그사이 모니터 구성이 바뀌어 옮기지 않음").into());
    }
    let Ok(mut desk) = read_desk() else { return no_desk() };
    let (mut left, gone) = desk_plan(&set.icons, &desk.icons);
    let all = left.len();
    // twice at most: a place another icon still held the first time is free the second. Counted from what is read back.
    for _ in 0..2 {
        if left.is_empty() {
            break;
        }
        let pidls: Vec<_> = left.iter().map(|m| desk.pidls[m.0]).collect();
        let to: Vec<_> = left.iter().map(|m| POINT { x: m.1[0], y: m.1[1] }).collect();
        _ = desk.view.SelectAndPositionItems(pidls.len() as u32, pidls.as_ptr(), Some(to.as_ptr()), SVSI_POSITIONITEM.0 as u32);
        desk = match read_desk() {
            Ok(d) => d,
            Err(_) => return no_desk(),
        };
        left = desk_plan(&set.icons, &desk.icons).0;
    }
    let moved = all.saturating_sub(left.len());
    let note = desk_back_note(ko, moved, left.len(), gone);
    if moved == 0 && !left.is_empty() { warn(note) } else { set_note(note) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icons(v: &[(&str, At)]) -> Icons {
        v.iter().map(|(n, p)| (n.to_string(), *p)).collect()
    }

    #[test]
    fn desk_file_round_trip() {
        let odd = icons(&[(r"C:\Users\me\Desktop\a=b [1].txt", [21, 2]), (r"C:\Users\me\Desktop\보고서 = 최종.docx", [-1899, -40]), ("::{645FF040-5081-101B-9F08-00AA002F954E}", [0, 0])]);
        let sets = vec![
            DeskSet { sig: "-1920,0,0,1080;0,0,2560,1440".into(), cell: [75, 100], icons: odd },
            DeskSet { sig: "0,0,2560,1440".into(), cell: [0, 0], icons: vec![] },
        ];
        let text = desk_text(&sets);
        assert_eq!(parse_desk(&text), sets);
        // saved again by Notepad
        assert_eq!(parse_desk(&format!("\u{feff}{}", text.replace('\n', "\r\n"))), sets);
        assert_eq!(parse_desk(""), []);
    }

    #[test]
    fn desk_file_broken_lines() {
        let text = "1,1=before any setup\n[A]\ncell=x\nnonsense\n1=no y\n1,z=bad y\n5,6=\n7,8=kept\n[B\n9,9=under a broken heading\n[]\n9,9=and an empty one\n[C]\n1,2=c\n";
        let set = |sig: &str, v| DeskSet { sig: sig.into(), cell: [0, 0], icons: icons(v) };
        assert_eq!(parse_desk(text), [set("A", &[("kept", [7, 8])]), set("C", &[("c", [1, 2])])]);
    }

    #[test]
    fn desk_sets_kept() {
        let set = |k: usize, x| DeskSet { sig: format!("0,0,{k},9"), cell: [75, 75], icons: icons(&[("a", [x, 0])]) };
        let mut sets = Vec::new();
        for k in 0..DESK_SETS + 1 {
            put_set(&mut sets, set(k, 1));
        }
        // the first one saved fell out, the others are as they were
        assert_eq!(sets, (1..=DESK_SETS).rev().map(|k| set(k, 1)).collect::<Vec<_>>());
        // saved again: replaced and in front, none lost
        put_set(&mut sets, set(1, 2));
        assert_eq!((sets.len(), &sets[0], &sets[1]), (DESK_SETS, &set(1, 2), &set(DESK_SETS, 1)));
        assert_eq!(sets.iter().filter(|s| s.sig == set(1, 0).sig).count(), 1);
    }

    #[test]
    fn desk_plan_moves() {
        let saved = icons(&[("a", [0, 0]), ("b", [0, 100]), ("gone", [0, 200]), ("c", [-75, 0])]);
        // a new icon first: the indexes are those of the desktop now
        let now = icons(&[("new", [0, 0]), ("c", [75, 0]), ("a", [0, 0]), ("b", [300, 100])]);
        assert_eq!(desk_plan(&saved, &now), (vec![(1, [-75, 0]), (3, [0, 100])], 1));
        assert_eq!(desk_plan(&saved, &saved), (vec![], 0));
        assert_eq!(desk_plan(&[], &now), (vec![], 0));
    }

    #[test]
    fn desk_notes() {
        assert_eq!(desk_saved_note(true, 38, 2), "바탕 화면 아이콘 38개의 자리를 저장함 (모니터 2대)");
        assert_eq!(desk_saved_note(false, 1, 1), "Saved the places of 1 desktop icon (1 monitor)");
        assert_eq!(desk_back_note(true, 12, 0, 0), "바탕 화면 아이콘 12개를 저장한 자리로 옮김");
        assert_eq!(desk_back_note(true, 11, 1, 2), "바탕 화면 아이콘 11개를 저장한 자리로 옮김 · 1개는 Windows가 다른 자리에 둠 · 없어진 항목 2개는 건너뜀");
        assert_eq!(desk_back_note(false, 0, 3, 0), "No icon moved to its saved place · Windows put 3 elsewhere");
        assert!(desk_ask(true, 12, false).starts_with("바탕 화면 아이콘 12개를 저장한 자리로 옮길까요?\n\n"));
        assert!(!desk_ask(true, 12, false).contains("배율") && desk_ask(true, 12, true).contains("배율"));
    }
}
