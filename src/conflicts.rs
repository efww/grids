use crate::*;
use std::cmp::Ordering as CmpOrdering;
use std::collections::HashMap;

// ---------- ⇄ menu: conflict copies in a cloud folder ----------
// The same file changed on two PCs: OneDrive keeps this PC's version as "report-MY-PC.txt" (the device's name added,
// learn.microsoft.com "Resolve sync issues in OneDrive"), Dropbox as "report (Ann's conflicted copy 2026-12-01).txt".
// In a subfolder nobody sees it and work goes on without the other half. This finds them by name, by unsynced.rs'
// walk (listings only, no file opened or downloaded), next to the original. Like git's list of conflicted files.

pub(crate) const ID_CONFLICTS: usize = 1197; // ⇄ menu (1196 is ID_RECODE)
pub(crate) const WM_CONFLICTS: u32 = WM_APP + 84; // to main from the worker: wParam = request id; the result stays in CLASH

// The original's name in a conflict copy's, and whether the name alone says so ("conflicted copy"); a computer's
// name at the end is only a guess until the original is there too. `pc`: this PC's name.
pub(crate) fn conflict_of(name: &str, pc: &str) -> Option<(String, bool)> {
    let dot = name.rfind('.').filter(|&i| i > 0).unwrap_or(name.len());
    // then the whole name: a dot in it need not start an extension ("notes (J. Doe's conflicted copy …)")
    [dot, name.len()].into_iter().find_map(|at| {
        let (stem, ext) = name.split_at(at);
        let (base, sure) = said_conflicted(stem).map(|b| (b, true)).or_else(|| cut_pc(stem, pc).map(|b| (b, false)))?;
        (!base.is_empty()).then(|| (format!("{base}{ext}"), sure))
    })
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

// "report (Ann (work)'s conflicted copy 2026-12-01)", also with " (1)" after it: "report".
fn said_conflicted(stem: &str) -> Option<&str> {
    let s = stem.strip_suffix(')').and_then(|s| s.rsplit_once(" (")).filter(|(_, n)| all_digits(n)).map_or(stem, |(s, _)| s);
    if !s.ends_with(')') {
        return None;
    }
    let mut depth = 0;
    let (open, _) = s.char_indices().rev().find(|&(_, c)| {
        depth += (c == ')') as i32 - (c == '(') as i32;
        depth == 0
    })?;
    s[open..].to_lowercase().contains("conflicted copy").then(|| s[..open].trim_end())
}

// "report-DESKTOP-AB12CD3", also with "-2" after it: "report". The computer's name first: it has '-' and digits itself.
fn cut_pc<'a>(stem: &'a str, pc: &str) -> Option<&'a str> {
    let cut = |s: &'a str| cut_this_pc(s, pc).or_else(|| cut_default_pc(s));
    cut(stem).or_else(|| cut(stem.rsplit_once('-').filter(|(_, n)| all_digits(n))?.0))
}

fn cut_this_pc<'a>(s: &'a str, pc: &str) -> Option<&'a str> {
    let (at, _) = s.char_indices().rev().nth(pc.chars().count().checked_sub(1)?)?;
    let (base, end) = s.split_at(at);
    base.strip_suffix('-').filter(|_| end.to_lowercase() == pc.to_lowercase())
}

// The name Windows gives a PC at setup.
fn cut_default_pc(s: &str) -> Option<&str> {
    let (rest, code) = s.rsplit_once('-')?;
    let ok = (7..=8).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    rest.strip_suffix("-DESKTOP").or_else(|| rest.strip_suffix("-LAPTOP")).filter(|_| ok)
}

#[derive(Clone, Debug)]
struct Clash {
    path: PathBuf,
    orig: String, // the original's name, in the same folder
    size: u64,
    when: u64,         // last written, a UTC FILETIME
    base: Option<u64>, // the original's; None: it isn't there
}

#[derive(Debug, Default)]
struct Clashes {
    found: Vec<Clash>, // last changed first
    walk: CloudWalk,
}

struct ClashJob {
    id: usize,
    src: usize,
    dir: String,
    got: Option<(usize, Option<Clashes>)>, // None inside: this Windows can't tell which folders are online only
}

// The newest request only, as unsynced.rs' UNSYNC.
static CLASH: Mutex<ClashJob> = Mutex::new(ClashJob { id: 0, src: 0, dir: String::new(), got: None });

fn clash_job() -> std::sync::MutexGuard<'static, ClashJob> {
    CLASH.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn clash_gaps(w: &CloudWalk, ko: bool) -> String {
    let mut v = walk_gaps(w.partial, w.unread, ko);
    match w.unlisted {
        0 => {}
        n if ko => v.push(format!("이 PC에 목록이 없는 폴더 {n}개는 안 봄")),
        n => v.push(format!("{n} online-only folder{} not looked in", if n == 1 { "" } else { "s" })),
    }
    v.iter().map(|g| format!(" · {g}")).collect()
}

// Never "no conflicts": only the names were looked at.
fn clash_none_text(dir: &str, w: &CloudWalk, ko: bool) -> String {
    let (name, gaps) = (dir_name(dir), clash_gaps(w, ko));
    if ko {
        format!("{name}: 충돌 사본으로 보이는 이름을 못 찾음{gaps}")
    } else {
        format!("{name}: found no names that look like conflict copies{gaps}")
    }
}

fn clash_title(c: &Clashes, ko: bool) -> String {
    let gaps = clash_gaps(&c.walk, ko);
    match (ko, c.found.len()) {
        (true, n) => format!("충돌 사본으로 보이는 파일 {n}개{gaps}"),
        (false, 1) => format!("1 file looks like a conflict copy{gaps}"),
        (false, n) => format!("{n} files look like conflict copies{gaps}"),
    }
}

// "sub\report-DESKTOP-AB12CD3.txt · newer than the original · 2.1 MB"; a '&' stays a letter.
fn clash_row(c: &Clash, dir: &str, ko: bool) -> String {
    let rel = c.path.strip_prefix(dir).unwrap_or(&c.path).to_string_lossy().replace('/', "\\");
    let age = match (c.base.map(|b| c.when.cmp(&b)), ko) {
        (None, false) => "no original",
        (None, true) => "원본 없음",
        (Some(CmpOrdering::Greater), false) => "newer than the original",
        (Some(CmpOrdering::Greater), true) => "원본보다 새로움",
        (Some(CmpOrdering::Less), false) => "older than the original",
        (Some(CmpOrdering::Less), true) => "원본보다 오래됨",
        (Some(CmpOrdering::Equal), false) => "same time as the original",
        (Some(CmpOrdering::Equal), true) => "원본과 같은 시각",
    };
    format!("{} · {age} · {}", mid_cut(&rel, 80), human(c.size)).replace('&', "&&")
}

// Once picked: which file it belongs to, which one is the later, and how to compare the two where Grids can.
fn clash_note(c: &Clash, ko: bool) -> String {
    let orig = mid_cut(&c.orig, 40);
    let Some(base) = c.base else {
        return if ko { format!("원본이 이 폴더에 없음: {orig}") } else { format!("The original isn't in this folder: {orig}") };
    };
    let later = match (c.when.cmp(&base), ko) {
        (CmpOrdering::Greater, false) => "this copy is newer",
        (CmpOrdering::Greater, true) => "이 사본이 더 최근",
        (CmpOrdering::Less, false) => "the original is newer",
        (CmpOrdering::Less, true) => "원본이 더 최근",
        (CmpOrdering::Equal, false) => "both changed at the same time",
        (CmpOrdering::Equal, true) => "수정 시각 같음",
    };
    let how = match (has_doc_text(&c.orig), ko) {
        (false, _) => "",
        (true, false) => " · select both, then Ctrl+M, * compares their text",
        (true, true) => " · 둘을 함께 고르고 Ctrl+M, * 를 누르면 글 비교",
    };
    if ko { format!("원본: {orig} · {later}{how}") } else { format!("Original: {orig} · {later}{how}") }
}

// As up_later_text: the pane moved on meanwhile.
fn clash_later_text(n: usize, dir: &str, ko: bool) -> String {
    let name = dir_name(dir);
    match (ko, n) {
        (true, _) => format!("{name}에 충돌 사본으로 보이는 파일 {n}개 · Ctrl+M, ~ 로 보기"),
        (false, 1) => format!("1 file in {name} looks like a conflict copy · Ctrl+M, ~ shows it"),
        (false, _) => format!("{n} files in {name} look like conflict copies · Ctrl+M, ~ lists them"),
    }
}

pub(crate) unsafe fn conflicts_menu(menu: HMENU, here: &str) {
    let flags = if cloud_root(here).is_some() { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_CONFLICTS, &HSTRING::from(tr2(M_CONFLICTS)));
}

// Picked from the ⇄ menu: the folder the pane shows now, walked on a worker thread.
pub(crate) unsafe fn conflicts_pick(src: usize) {
    let (dir, main) = app(|a| (a.s.paths[src].clone(), a.main.0 as isize));
    if cloud_root(&dir).is_none() {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let id = {
        let mut j = clash_job();
        j.id += 1;
        (j.src, j.dir, j.got) = (src, dir.clone(), None);
        j.id
    };
    set_note(tr("Looking for conflict copies…", "충돌 사본을 찾는 중…").into());
    // left detached, as unsynced_pick's: it only reads
    let job = std::thread::Builder::new().spawn(move || {
        let pc = std::env::var("COMPUTERNAME").unwrap_or_default();
        // names only, so no sync root is asked for: old Dropbox clients' plain folders work too
        let got = up_api().map(|(_, state)| clash_walk(&dir, &pc, UNSYNCED_CAP, state));
        let mut j = clash_job();
        if j.id == id {
            j.got = Some((id, got));
            drop(j);
            _ = PostMessageW(Some(HWND(main as _)), WM_CONFLICTS, WPARAM(id), LPARAM(0));
        }
    });
    if job.is_err() {
        _ = MessageBeep(MB_ICONWARNING);
    }
}

unsafe fn clash_walk(top: &str, pc: &str, cap: usize, state: StateFn) -> Clashes {
    let mut found = Vec::new();
    let walk = cloud_walk(top, cap, state, |_| true, |dir, files| {
        let hits: Vec<_> = files.iter().filter(|f| !up_skip(&f.name, f.attr)).filter_map(|f| Some((f, conflict_of(&f.name, pc)?))).collect();
        if hits.is_empty() {
            return;
        }
        let there: HashMap<String, &Listed> = files.iter().map(|f| (f.name.to_lowercase(), f)).collect();
        for (f, (orig, sure)) in hits {
            let base = there.get(&orig.to_lowercase());
            if sure || base.is_some() {
                let orig = base.map_or(orig, |b| b.name.clone());
                found.push(Clash { path: dir.join(&f.name), orig, size: f.size, when: f.when, base: base.map(|b| b.when) });
            }
        }
    });
    found.sort_by(|a, b| b.when.cmp(&a.when).then_with(|| a.path.cmp(&b.path)));
    Clashes { found, walk }
}

// WM_CONFLICTS: the walk is done. The list pops up on the same terms as unsynced_msg's.
pub(crate) unsafe fn conflicts_msg(id: usize) {
    let (src, dir, got) = {
        let mut j = clash_job();
        match j.got.take() {
            Some((k, got)) if k == id && j.id == id => (j.src, j.dir.clone(), got),
            _ => return,
        }
    };
    let ko = KO.load(Ordering::Relaxed);
    let Some(c) = got else {
        return warn(tr("Couldn't look for conflict copies: Windows doesn't tell which folders are online only", "충돌 사본을 찾아보지 못함: 온라인에만 있는 폴더를 Windows가 알려 주지 않음").into());
    };
    if c.found.is_empty() {
        let text = clash_none_text(&dir, &c.walk, ko);
        return if clash_gaps(&c.walk, ko).is_empty() { set_note(text) } else { warn(text) };
    }
    let main = app(|a| a.main);
    let pane = app(|a| a.panes[src].as_ref().map(|p| p.hwnd).filter(|_| same_dir(&a.s.paths[src], &dir) && !a.sizing));
    let (enabled, menu, _) = hold_state(main);
    let Some(h) = pane.filter(|_| GetForegroundWindow() == main && enabled && !menu) else {
        return set_note(clash_later_text(c.found.len(), &dir, ko));
    };
    let name = |c: &Clash| c.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let pick = cloud_files_menu(h, src, &clash_title(&c, ko), c.found.iter().map(|f| (name(f), clash_row(f, &dir, ko))));
    if let Some(f) = pick.and_then(|k| c.found.get(k)) {
        if let Some(to) = f.path.parent() {
            // the note goes first: a folder that won't open puts show_in_pane's "Can't open" over it
            set_note(clash_note(f, ko));
            show_in_pane(src, to.to_string_lossy().into_owned(), Some(name(f)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;

    #[test]
    fn conflict_names() {
        let of = |name: &str| conflict_of(name, "HOME-PC-2");
        for (name, orig, sure) in [
            ("report-DESKTOP-AB12CD3.docx", "report.docx", false),
            ("보고서-LAPTOP-1234ABCD.hwp", "보고서.hwp", false),
            ("report-DESKTOP-1234567.txt", "report.txt", false), // all digits: not a number after the name
            ("report-DESKTOP-AB12CD3-2.txt", "report.txt", false),
            ("a-b-HOME-PC-2.txt", "a-b.txt", false),
            ("a-home-pc-2-3.txt", "a.txt", false),
            ("notes-DESKTOP-AB12CD3", "notes", false),
            ("v1.2-DESKTOP-AB12CD3", "v1.2", false),
            ("report (Ann's conflicted copy 2026-12-01).docx", "report.docx", true),
            ("report (Ann (work)'s Conflicted Copy 2026-12-01) (1).docx", "report.docx", true),
            ("plan (1) (conflicted copy 2026-12-01).txt", "plan (1).txt", true),
            ("notes (J. Doe's conflicted copy 2026-12-01)", "notes", true),
        ] {
            assert_eq!(of(name), Some((orig.to_string(), sure)), "{name}");
        }
        for name in [
            "photo-mini.jpg", "2026-12-01.txt", "report-final-2.docx", "report (1).docx", "conflicted copy.txt", "(conflicted copy 2026-12-01).txt", "x) conflicted copy).txt",
            "report-desktop-ab12cd3.docx", "report-DESKTOP-AB12.docx", "DESKTOP-AB12CD3.txt", "-DESKTOP-AB12CD3.txt", "HOME-PC-2.txt", "HOME-PC-2", "", ".", ")",
        ] {
            assert_eq!(of(name), None, "{name}");
        }
        assert_eq!(conflict_of("a-.txt", ""), None); // no computer name to be had
        assert_eq!(conflict_of("글-홍길동-PC.hwp", "홍길동-PC"), Some(("글.hwp".into(), false)));
    }

    #[test]
    fn conflict_texts() {
        let dir = r"C:\Users\me\OneDrive\Docs";
        let c = Clash { path: PathBuf::from(format!(r"{dir}\R&D-DESKTOP-AB12CD3.docx")), orig: "R&D.docx".into(), size: 2048, when: 5, base: Some(3) };
        assert_eq!(clash_row(&c, dir, true).rsplit('\\').next().unwrap(), "R&&D-DESKTOP-AB12CD3.docx · 원본보다 새로움 · 2.0 KB");
        assert!(clash_row(&Clash { base: Some(9), ..c.clone() }, dir, false).ends_with(" · older than the original · 2.0 KB"));
        assert!(clash_row(&Clash { base: None, ..c.clone() }, dir, true).contains("원본 없음"));
        assert_eq!(clash_note(&c, true), "원본: R&D.docx · 이 사본이 더 최근 · 둘을 함께 고르고 Ctrl+M, * 를 누르면 글 비교");
        assert_eq!(clash_note(&Clash { orig: "a.jpg".into(), ..c.clone() }, false), "Original: a.jpg · this copy is newer"); // no text to compare
        assert!(!clash_note(&Clash { base: None, ..c.clone() }, false).contains("Ctrl+M"));
        let gaps = CloudWalk { unread: 1, unlisted: 2, partial: false };
        assert_eq!(clash_none_text(dir, &gaps, true), "Docs: 충돌 사본으로 보이는 이름을 못 찾음 · 못 읽은 폴더 1개 · 이 PC에 목록이 없는 폴더 2개는 안 봄");
        assert_eq!(clash_none_text(dir, &CloudWalk::default(), false), "Docs: found no names that look like conflict copies");
        assert_eq!(clash_title(&Clashes { found: vec![c], walk: gaps }, false), "1 file looks like a conflict copy · 1 folder not read · 2 online-only folders not looked in");
    }

    // A folder named "online" plays one whose list isn't on this PC (PLACEHOLDER | PARTIAL).
    unsafe extern "system" fn fake_state(d: *const WIN32_FIND_DATAW) -> u32 {
        if (*d).cFileName.starts_with(&"online\0".encode_utf16().collect::<Vec<_>>()) { 0x11 } else { 0 }
    }

    #[test]
    fn conflict_real_files() {
        let base = std::env::temp_dir().join(format!("grids-conflicts-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&base);
        let top = base.join("cloud");
        for d in ["cloud\\sub", "cloud\\online", "other"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        for f in [
            r"cloud\Report.txt",
            r"cloud\report-DESKTOP-AB12CD3.txt",
            r"cloud\alone-DESKTOP-AB12CD3.txt", // no original: a name that only looks like one
            r"cloud\sub\plan (Ann's conflicted copy 2026-12-01).txt",
            r"cloud\online\far (conflicted copy 2026-12-01).txt",
            r"other\far (conflicted copy 2026-12-01).txt",
        ] {
            std::fs::write(base.join(f), b"hello").unwrap();
        }
        let link = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(top.join("link")).arg(base.join("other")).output();
        println!("junction {:?}", link.map(|o| o.status));
        let (c, cut) = unsafe {
            let top = top.to_string_lossy();
            (clash_walk(&top, "", UNSYNCED_CAP, fake_state), clash_walk(&top, "", 1, fake_state))
        };
        _ = std::fs::remove_dir_all(&base);
        let mut got: Vec<_> = c.found.iter().map(|f| (f.path.strip_prefix(&top).unwrap().to_string_lossy().into_owned(), f.orig.as_str(), f.base.is_some())).collect();
        got.sort();
        let want = [("report-DESKTOP-AB12CD3.txt".to_string(), "Report.txt", true), (r"sub\plan (Ann's conflicted copy 2026-12-01).txt".to_string(), "plan.txt", false)];
        assert_eq!(got, want, "{c:?}");
        assert_eq!((c.walk.unread, c.walk.unlisted, c.walk.partial), (0, 1, false), "{c:?}");
        assert!(cut.walk.partial);
    }
}
