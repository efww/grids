use crate::*;
use std::os::windows::fs::MetadataExt;

// ---------- ⇄ menu, Photos: the selected photo as the desktop background, on every monitor or just one ----------
// Explorer's "Set as desktop background" puts the photo on every monitor; one per monitor takes Settings and a file
// dialog each. Here the monitors are rows, numbered from the left, and several photos go one to each. The photos are
// only read. Like macOS' wallpaper per display, DisplayFusion, IrfanView.

pub(crate) const ID_WALL: usize = 1220; // ⇄ menu: + 0 every monitor, + 1 one photo on each, + 2 … one monitor (1218 is ID_GROUPBY)
pub(crate) const WALL_ROWS: usize = 10; // so up to 8 monitors have a row
const EXTS: [&str; 7] = ["jpg", "jpeg", "jpe", "png", "bmp", "tif", "tiff"];

// The monitors as the menu numbered them, for the pick.
static SHOWN: Mutex<Vec<[i32; 4]>> = Mutex::new(Vec::new());

pub(crate) fn is_wall_pick(p: usize) -> bool {
    (ID_WALL..ID_WALL + WALL_ROWS).contains(&p)
}

fn wall_ext(path: &str) -> bool {
    base_name(path).rsplit_once('.').is_some_and(|(_, e)| EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

// The selected files this can use; none when a folder is among them or they aren't in one folder on disk.
pub(crate) fn wall_photos<'a>(picked: &'a std::result::Result<Vec<String>, Pick>, no_dirs: bool, here: &str) -> Vec<&'a String> {
    match picked {
        Ok(p) if org_ok(picked, no_dirs, here) => p.iter().filter(|f| wall_ext(f)).collect(),
        _ => Vec::new(),
    }
}

// Monitor places (l, t, r, b) as the menu numbers them: from the left, then the top. Mirrored ones share a place.
fn in_order(mut places: Vec<[i32; 4]>) -> Vec<[i32; 4]> {
    places.sort();
    places.dedup();
    places
}

// Where each of the menu's monitors is in `now` (both in_order): the same place, or with as many monitors as before
// the one of that number (the two lists may measure a scaled monitor differently). None: the setup changed.
fn pair_up(menu: &[[i32; 4]], now: &[[i32; 4]]) -> Option<Vec<[i32; 4]>> {
    if menu.iter().all(|m| now.contains(m)) {
        return Some(menu.to_vec());
    }
    (menu.len() == now.len()).then(|| now.to_vec())
}

// Which photo goes where for menu row `row`: the monitor's index, None for all of them. Monitors left over stay as
// they are, photos left over aren't used.
fn wall_plan(row: usize, photos: Vec<String>, monitors: usize) -> Vec<(String, Option<usize>)> {
    match row {
        0 => photos.into_iter().take(1).map(|p| (p, None)).collect(),
        1 => photos.into_iter().take(monitors).enumerate().map(|(k, p)| (p, Some(k))).collect(),
        _ => photos.into_iter().take(1).map(|p| (p, Some(row - 2))).collect(),
    }
}

// "&2  1920×1080", the primary one marked: its corner is always 0, 0.
fn monitor_label(ko: bool, k: usize, m: &[i32; 4]) -> String {
    let main = match (m[0] == 0 && m[1] == 0, ko) {
        (false, _) => "",
        (true, true) => " · 주 모니터",
        (true, false) => " · main monitor",
    };
    format!("&{}  {}×{}{main}", k + 1, m[2] - m[0], m[3] - m[1])
}

// "Set as desktop background ▸ All monitors / 1  2560×1440 · main monitor / 2  1920×1080 / One photo on each monitor".
// With one monitor only the first row; the last one with two photos or more. No COM here: it could hold the menu up.
pub(crate) unsafe fn wall_menu(menu: HMENU, photos: usize, idle: bool) {
    let Ok(sub) = CreatePopupMenu() else { return };
    let monitors = in_order(monitor_rects());
    let ko = KO.load(Ordering::Relaxed);
    let add = |row: usize, text: &str| _ = AppendMenuW(sub, MF_STRING, ID_WALL + row, &HSTRING::from(text));
    add(0, tr("&All monitors", "모든 모니터(&A)"));
    if monitors.len() > 1 {
        for (k, m) in monitors.iter().enumerate().take(WALL_ROWS - 2) {
            add(2 + k, &monitor_label(ko, k, m));
        }
        if photos > 1 {
            add(1, tr("One photo on &each monitor — by name, from the left", "모니터마다 한 장씩 — 이름순, 왼쪽부터(&E)"));
        }
    }
    *SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = monitors;
    let flags = if photos > 0 && idle { MF_POPUP } else { MF_POPUP | MF_GRAYED };
    _ = AppendMenuW(menu, flags, sub.0 as usize, &HSTRING::from(tr2(M_WALL)));
}

#[derive(Default)]
struct WallDone {
    set: Vec<(String, Option<usize>)>, // the photo's path, the monitor's index (None: all)
    failed: Vec<String>,
    online: usize, // online-only cloud files passed over: never downloaded for this
    filled: bool,  // the fit was Span, one picture across all monitors, and is Fill now
}

// The status line once it is over, and whether it is a warning. None: the monitor setup changed.
fn wall_text(ko: bool, done: &Option<WallDone>) -> (String, bool) {
    let pick = |en: &'static str, k: &'static str| if ko { k } else { en };
    let Some(d) = done else {
        return (pick("The monitor setup changed: pick again", "모니터 구성이 바뀜 — 다시 고르세요").into(), true);
    };
    if d.set.is_empty() {
        let why = match d.failed.is_empty() && d.online > 0 {
            true => pick("Background not changed · online-only photos are skipped, not downloaded", "배경을 바꾸지 않음 · 온라인 전용 사진은 내려받지 않고 건너뜀"),
            false => pick("Couldn't change the background (blocked by your organization, or an unreadable photo)", "배경을 바꿀 수 없음 (회사 정책으로 막혀 있거나 못 읽는 사진)"),
        };
        return (why.into(), true);
    }
    let name = |p: &str| mid_cut(base_name(p), 30);
    let set = d.set.iter().map(|(p, k)| match k {
        None => format!("{} → {}", name(p), pick("all monitors", "모든 모니터")),
        Some(k) => format!("{} → {} {}", name(p), pick("monitor", "모니터"), k + 1),
    });
    let mut t = format!("{}: {}", pick("Desktop background", "바탕 화면 배경으로 지정"), set.collect::<Vec<_>>().join(", "));
    if d.filled {
        t += pick(" · fit changed from Span to Fill", " · 맞춤 방식을 걸치기에서 채우기로 바꿈");
    }
    if d.online > 0 {
        t += &if ko { format!(" · 온라인 전용이라 건너뜀 {}", d.online) } else { format!(" · {} online-only, skipped", d.online) };
    }
    if !d.failed.is_empty() {
        let names: Vec<String> = d.failed.iter().map(|p| name(p)).collect();
        t += &format!(" · {}: {}", pick("couldn't be set", "지정하지 못함"), names.join(", "));
    }
    (t, !d.failed.is_empty())
}

// Picked from the ⇄ menu: the selection it counted, checked again; done on a worker thread.
pub(crate) unsafe fn wall_pick(src: usize, p: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let here = app(|a| a.s.paths[src].clone());
    let photos: Vec<String> = wall_photos(&picked, true, &here).into_iter().cloned().collect();
    if photos.is_empty() {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let monitors = SHOWN.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let ko = KO.load(Ordering::Relaxed);
    photo_job(1, tr("Changing the desktop background…", "바탕 화면 배경 바꾸는 중…").into(), move || {
        let (text, warn) = wall_text(ko, &set_wall(p - ID_WALL, photos, &monitors));
        save_note(text, warn);
    });
}

// Worker thread, COM up. None: the monitors aren't the menu's any more, nothing changed.
unsafe fn set_wall(row: usize, photos: Vec<String>, monitors: &[[i32; 4]]) -> Option<WallDone> {
    let mut d = WallDone::default();
    let want = if row == 1 { monitors.len() } else { 1 };
    // by name, only as many looked at as needed
    let files = by_name(photos).into_iter().filter(|p| match std::fs::metadata(p) {
        Ok(m) if held_cloud_only(m.file_attributes()) => {
            d.online += 1;
            false
        }
        m => m.is_ok_and(|m| m.is_file()), // gone since the menu
    });
    let files: Vec<String> = files.take(want).collect();
    let plan = wall_plan(row, files, monitors.len());
    if plan.is_empty() {
        return Some(d);
    }
    let Ok(desk) = CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL) else {
        d.failed = plan.into_iter().map(|p| p.0).collect();
        return Some(d);
    };
    let (mut ids, mut at) = (Vec::new(), Vec::new());
    if row > 0 {
        ids = monitor_ids(&desk);
        at = pair_up(monitors, &in_order(ids.iter().map(|m| m.1).collect()))?;
        // spanned, one picture covers all monitors: a photo on one of them wouldn't show as asked
        d.filled = desk.GetPosition().is_ok_and(|p| p == DWPOS_SPAN) && desk.SetPosition(DWPOS_FILL).is_ok();
    }
    for (file, k) in plan {
        let path = HSTRING::from(file.as_str());
        let ok = match k {
            None => desk.SetWallpaper(PCWSTR::null(), &path).is_ok(),
            Some(k) => {
                let place = *at.get(k)?;
                // mirrored monitors: every one at that place
                ids.iter().filter(|m| m.1 == place).all(|m| desk.SetWallpaper(&m.0, &path).is_ok())
            }
        };
        if ok { d.set.push((file, k)) } else { d.failed.push(file) }
    }
    if d.filled && d.set.is_empty() {
        d.filled = desk.SetPosition(DWPOS_SPAN).is_err(); // nothing was set: the fit back as it was
    }
    Some(d)
}

// The connected monitors: the ID SetWallpaper takes, and the place. Windows also lists ones unplugged since: those have
// no rectangle (an error, or an empty one).
unsafe fn monitor_ids(desk: &IDesktopWallpaper) -> Vec<(HSTRING, [i32; 4])> {
    let one = |k: u32| {
        let id = HSTRING::from(pwstr(desk.GetMonitorDevicePathAt(k).ok()?));
        let r = desk.GetMonitorRECT(&id).ok()?;
        (r.right > r.left).then_some((id, [r.left, r.top, r.right, r.bottom]))
    };
    (0..desk.GetMonitorDevicePathCount().unwrap_or(0)).filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: [i32; 4] = [-1920, 0, 0, 1080];
    const MAIN: [i32; 4] = [0, 0, 2560, 1440];
    const ABOVE: [i32; 4] = [0, -1080, 1920, 0];

    #[test]
    fn monitors_in_order() {
        // from the left, then the top; a mirrored one once
        assert_eq!(in_order(vec![MAIN, ABOVE, LEFT, MAIN]), [LEFT, ABOVE, MAIN]);
        assert_eq!(monitor_label(true, 0, &MAIN), "&1  2560×1440 · 주 모니터");
        assert_eq!(monitor_label(false, 0, &MAIN), "&1  2560×1440 · main monitor");
        assert_eq!(monitor_label(true, 1, &LEFT), "&2  1920×1080");
    }

    #[test]
    fn monitors_paired() {
        assert_eq!(pair_up(&[LEFT, MAIN], &[LEFT, MAIN]), Some(vec![LEFT, MAIN]));
        // one more plugged in: the menu's are still where they were
        assert_eq!(pair_up(&[LEFT, MAIN], &[LEFT, ABOVE, MAIN]), Some(vec![LEFT, MAIN]));
        // measured differently, as many: by number
        let scaled = [-1280, 0, 0, 720];
        assert_eq!(pair_up(&[LEFT, MAIN], &[scaled, MAIN]), Some(vec![scaled, MAIN]));
        // another count, or none listed: refused
        assert_eq!(pair_up(&[LEFT, MAIN], &[MAIN]), None);
        assert_eq!(pair_up(&[LEFT, MAIN], &[]), None);
    }

    #[test]
    fn photos_shared_out() {
        let v = |names: &[&str]| names.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let plan = |row, names: &[&str], n| wall_plan(row, v(names), n);
        assert_eq!(plan(0, &["a", "b"], 2), [("a".to_string(), None)]);
        assert_eq!(plan(3, &["a", "b"], 2), [("a".to_string(), Some(1))]);
        // fewer photos than monitors: the third stays; more: only the first ones
        assert_eq!(plan(1, &["a", "b"], 3), [("a".to_string(), Some(0)), ("b".to_string(), Some(1))]);
        assert_eq!(plan(1, &["a", "b", "c"], 2), [("a".to_string(), Some(0)), ("b".to_string(), Some(1))]);
        assert!(plan(0, &[], 2).is_empty());
    }

    #[test]
    fn wall_files_and_picks() {
        for ok in [r"C:\p\A.JPG", r"C:\p\a.jpeg", r"C:\p\a.jpe", r"C:\p\a.png", r"C:\p\a.bmp", r"C:\p\a.tif", r"C:\p\a.TIFF"] {
            assert!(wall_ext(ok) && shrink_ext(ok), "{ok}");
        }
        for no in [r"C:\p\a.heic", r"C:\p\a.webp", r"C:\p\a.dng", r"C:\p\a.gif", r"C:\p.jpg\notes", r"C:\p\jpg"] {
            assert!(!wall_ext(no), "{no}");
        }
        let picked = Ok(vec![r"C:\p\a.jpg".to_string(), r"C:\p\b.heic".to_string()]);
        assert_eq!(wall_photos(&picked, true, r"C:\p"), [r"C:\p\a.jpg"]);
        assert!(wall_photos(&picked, false, r"C:\p").is_empty() && wall_photos(&Err(Pick::Empty), true, r"C:\p").is_empty());
        assert!(is_wall_pick(ID_WALL) && is_wall_pick(ID_WALL + 9) && !is_wall_pick(ID_WALL + 10) && !is_wall_pick(ID_WALL - 1));
        // its letter among the rows beside it (S, M, L are the sizes')
        let letters = [M_PHOTO_PDF, M_WALL, M_DOC_PICS, M_SAME, M_THUMBS].map(|m| (mnemonic(m.0), mnemonic(m.1)));
        assert_eq!(letters, ['P', 'B', 'D', 'F', 'T'].map(|c| (Some(c), Some(c))));
    }

    #[test]
    fn wall_texts() {
        let one = |k| Some(WallDone { set: vec![(r"C:\p\산.jpg".into(), k)], ..Default::default() });
        assert_eq!(wall_text(true, &one(Some(1))), ("바탕 화면 배경으로 지정: 산.jpg → 모니터 2".into(), false));
        assert_eq!(wall_text(false, &one(None)), ("Desktop background: 산.jpg → all monitors".into(), false));
        let mut d = one(Some(0)).unwrap();
        (d.filled, d.online) = (true, 1);
        d.failed.push(r"C:\p\b.png".into());
        let d = Some(d);
        assert_eq!(wall_text(true, &d), ("바탕 화면 배경으로 지정: 산.jpg → 모니터 1 · 맞춤 방식을 걸치기에서 채우기로 바꿈 · 온라인 전용이라 건너뜀 1 · 지정하지 못함: b.png".into(), true));
        assert_eq!(wall_text(false, &d), ("Desktop background: 산.jpg → monitor 1 · fit changed from Span to Fill · 1 online-only, skipped · couldn't be set: b.png".into(), true));
        // nothing set: online-only isn't blamed on a policy
        let online = Some(WallDone { online: 2, ..Default::default() });
        assert!(wall_text(true, &online).0.contains("온라인 전용") && wall_text(false, &online).0.contains("online-only"));
        let failed = Some(WallDone { failed: vec!["a".into()], online: 1, ..Default::default() });
        // as the READMEs quote them
        let (md, md_ko) = (include_str!("../README.md"), include_str!("../README.ko.md"));
        for d in [&None, &failed] {
            let (en, ko) = (wall_text(false, d), wall_text(true, d));
            assert!(en.1 && ko.1 && md.contains(&en.0) && md_ko.contains(&ko.0), "{en:?} {ko:?}");
        }
    }
}
