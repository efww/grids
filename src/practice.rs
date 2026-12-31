use crate::*;
use std::io::Write;
use std::time::SystemTime;

// ---------- View > Practice folder: small files to try things on instead of one's own ----------
// Two folders under %TEMP%, side by side in two panes: the first one's files are the tasks in order, each named after
// what to do and holding its steps, so Space reads one and ↓ goes to the next. Like Vim's vimtutor and JetBrains'
// IDE Features Trainer. Always a new folder: an earlier one, with what the user did in it, is never touched.

type Pair = (&'static str, &'static str); // English, Korean

// Under %TEMP% (README's "Removing Grids" names it); " (2)" from the second on.
pub(crate) const PRACTICE_DIR: Pair = ("Grids practice", "Grids 연습");
const TASKS: Pair = ("Practice", "연습");
const TARGET: Pair = ("Receiving folder", "받는 폴더");

const TRIP: Pair = ("Saturday: train at 9, lunch by the lake, home by 8.", "토요일: 9시 기차, 호숫가에서 점심, 8시까지 집으로.");
const SHOPPING: Pair = ("Milk, eggs, apples, bread", "우유, 달걀, 사과, 빵");
const MINUTES: Pair = ("Date, who was there, what was decided", "날짜, 참석한 사람, 정한 일");

// Every file: its path in the practice folder and its text, the six tasks first. The word task 4 looks for is in one
// file only; the task itself has it with a space inside.
pub(crate) const FILES: [(Pair, Pair); 17] = [
    (
        ("Practice\\1 Press Space to preview this file.txt", "연습\\1 Space를 눌러 이 파일 미리보기.txt"),
        (
            "You are reading this file without opening a program: this is the quick preview.\n1) Press ↓ for the next task and ↑ to come back. Esc closes the preview.\n2) Read a task here, close the preview, then do it in the file list.\nIt worked if the next task shows here.\nThese files were made for practice: change, move or delete any of them.",
            "프로그램을 열지 않고 이 파일을 읽고 있습니다. 이것이 빠른 미리보기입니다.\n1) ↓를 누르면 다음 과제, ↑를 누르면 이전 과제가 나옵니다. Esc는 미리보기를 닫습니다.\n2) 여기서 과제를 읽고, 미리보기를 닫은 뒤 파일 목록에서 따라 합니다.\n이렇게 되면 성공: 다음 과제가 여기에 나옵니다.\n모두 연습용 파일이니 마음껏 바꾸고 옮기고 지워도 됩니다.",
        ),
    ),
    (
        ("Practice\\2 Copy this file to the other pane.txt", "연습\\2 이 파일을 옆 패널로 복사하기.txt"),
        (
            "1) Close the preview with Esc and leave this file selected.\n2) Press Ctrl+M, then C, then the number of the pane showing 'Receiving folder'.\nIt worked if this file is in 'Receiving folder' too.\nOnly one pane? First press Alt+Shift+= to split it, press Alt+↑ in the new pane, open 'Receiving folder' there and come back to this file.",
            "1) Esc로 미리보기를 닫고 이 파일을 선택한 채로 둡니다.\n2) Ctrl+M, 이어서 C, 이어서 '받는 폴더'가 열린 패널의 번호를 누릅니다.\n이렇게 되면 성공: '받는 폴더'에도 이 파일이 생깁니다.\n패널이 하나뿐이면 먼저 Alt+Shift+=로 나누고, 새 패널에서 Alt+↑를 눌러 '받는 폴더'를 연 뒤 이 파일로 돌아옵니다.",
        ),
    ),
    (
        ("Practice\\3 Compare the two folders.txt", "연습\\3 두 폴더 비교하기.txt"),
        (
            "1) With 'Receiving folder' open in another pane, close the preview and press Shift+F2.\n2) With more than two panes, pick the one showing 'Receiving folder' by its number.\nIt worked if the files that 'Receiving folder' lacks are selected here, and the ones missing here are selected there.\n'Shopping' and 'Trip plan' are the same on both sides, so they are not selected.",
            "1) 다른 패널에 '받는 폴더'를 열어 둔 채, 미리보기를 닫고 Shift+F2를 누릅니다.\n2) 패널이 셋 이상이면 '받는 폴더'가 열린 패널을 번호로 고릅니다.\n이렇게 되면 성공: 여기서는 '받는 폴더'에 없는 파일이, 거기서는 여기에 없는 파일이 선택됩니다.\n'장보기'와 '여행 계획'은 양쪽이 똑같아서 선택되지 않습니다.",
        ),
    ),
    (
        ("Practice\\4 Find a word inside files.txt", "연습\\4 파일 속 낱말 찾기.txt"),
        (
            "1) Close the preview and press Alt+F7.\n2) Type trea sure as one word, without the space (it is split here so that this file isn't found).\nIt worked if one file in the subfolder 'Notes' shows, with the line the word is in.\n3) Press Enter to see that file selected in the pane. Alt+← comes back here.",
            "1) 미리보기를 닫고 Alt+F7을 누릅니다.\n2) 보 물을 빈칸 없이 붙여서 칩니다(이 파일이 찾아지지 않게 여기서는 띄어 적었습니다).\n이렇게 되면 성공: 하위 폴더 '메모'의 파일 하나가 그 낱말이 든 줄과 함께 나옵니다.\n3) Enter를 누르면 패널에서 그 파일이 선택됩니다. Alt+←를 누르면 여기로 돌아옵니다.",
        ),
    ),
    (
        ("Practice\\5 Rename files all at once.txt", "연습\\5 이름 한꺼번에 바꾸기.txt"),
        (
            "1) Close the preview, open the subfolder 'Minutes' and press Ctrl+Shift+R with nothing selected: every file in it is taken.\n2) Type Minutes under 'Find' and Weekly meeting under 'Replace with'. The new names show right away.\n3) Click 'Rename'.\nIt worked if all three names changed. 'Undo' in the same window puts the old names back.\nAlt+← comes back here.",
            "1) 미리보기를 닫고 하위 폴더 '회의록'을 연 뒤, 아무것도 선택하지 않고 Ctrl+Shift+R을 누릅니다. 폴더의 모든 파일이 대상이 됩니다.\n2) '찾을 글자'에 회의록, '바꿀 글자'에 주간 회의를 적습니다. 바뀔 이름이 바로 보입니다.\n3) '이름 바꾸기'를 누릅니다.\n이렇게 되면 성공: 세 파일의 이름이 모두 바뀝니다. 같은 창의 '되돌리기'를 누르면 원래 이름으로 돌아갑니다.\nAlt+←를 누르면 여기로 돌아옵니다.",
        ),
    ),
    (
        ("Practice\\6 Delete this file with Del, then press Ctrl+Z to bring it back.txt", "연습\\6 이 파일을 Del로 지우고 Ctrl+Z로 되살리기.txt"),
        (
            "1) Close the preview and press Del: this file goes to the Recycle Bin.\n2) Press Ctrl+Z in the file list.\nIt worked if this file is back.\nThat was the last task. With tabs on, Ctrl+W closes this tab and shows the folder you had; with tabs off, Alt+← goes back to it.",
            "1) 미리보기를 닫고 Del을 누르면 이 파일이 휴지통으로 갑니다.\n2) 파일 목록에서 Ctrl+Z를 누릅니다.\n이렇게 되면 성공: 이 파일이 다시 나타납니다.\n마지막 과제입니다. 탭이 켜져 있으면 Ctrl+W로 이 탭을 닫아 보던 폴더로, 꺼져 있으면 Alt+←로 돌아갑니다.",
        ),
    ),
    (("Practice\\Trip plan.txt", "연습\\여행 계획.txt"), TRIP),
    (("Practice\\Shopping.txt", "연습\\장보기.txt"), SHOPPING),
    (("Practice\\Books to read.txt", "연습\\읽을 책.txt"), ("Three novels and a cookbook", "소설 세 권과 요리책 한 권")),
    (("Practice\\Notes\\Monday.txt", "연습\\메모\\월요일.txt"), ("Water the plants.", "화분에 물 주기.")),
    (("Practice\\Notes\\Tuesday.txt", "연습\\메모\\화요일.txt"), ("Cleaned the attic.\nThe treasure is in the blue box.", "다락방을 치움.\n보물은 파란 상자 안에 있음.")),
    (("Practice\\Minutes\\Minutes 1.txt", "연습\\회의록\\회의록 1.txt"), MINUTES),
    (("Practice\\Minutes\\Minutes 2.txt", "연습\\회의록\\회의록 2.txt"), MINUTES),
    (("Practice\\Minutes\\Minutes 10.txt", "연습\\회의록\\회의록 10.txt"), MINUTES),
    (("Receiving folder\\Trip plan.txt", "받는 폴더\\여행 계획.txt"), TRIP),
    (("Receiving folder\\Shopping.txt", "받는 폴더\\장보기.txt"), SHOPPING),
    (("Receiving folder\\Only in this folder.txt", "받는 폴더\\여기에만 있는 파일.txt"), ("The compare task selects this file.", "비교 과제에서 이 파일이 선택됩니다.")),
];

fn pick(p: Pair, ko: bool) -> &'static str {
    if ko { p.1 } else { p.0 }
}

// A new practice folder in `parent`, with its files.
fn make(parent: &Path, ko: bool) -> std::io::Result<PathBuf> {
    let dir = new_dir(parent, pick(PRACTICE_DIR, ko))?;
    let now = SystemTime::now();
    for (rel, text) in FILES {
        let p = dir.join(pick(rel, ko));
        std::fs::create_dir_all(p.parent().unwrap_or(&dir))?;
        let mut f = std::fs::File::create(&p)?;
        f.write_all("\u{feff}".as_bytes())?;
        f.write_all(pick(text, ko).replace('\n', "\r\n").as_bytes())?;
        f.set_modified(now)?; // one date for all: the compare task's twins must not differ
    }
    Ok(dir)
}

// The path as the shell gives it back: %TEMP% can be a short one (LONGNA~1), which same_dir takes for another folder.
fn shell_path(dir: &Path) -> String {
    let full = std::fs::canonicalize(dir).ok().and_then(|c| c.to_str()?.strip_prefix(r"\\?\").map(String::from));
    full.filter(|p| p.get(1..3) == Some(":\\")).unwrap_or_else(|| dir.display().to_string())
}

// The tasks open in the active pane and the receiving folder in the next one by number (none: the layout stays), as new
// tabs when tabs are on, else in place; the first task is selected.
pub(crate) unsafe fn open_practice() {
    let ko = KO.load(Ordering::Relaxed);
    let dir = match make(&std::env::temp_dir(), ko) {
        Ok(d) => shell_path(&d),
        Err(e) => return warn(format!("{}: {e}", tr("Couldn't make the practice folder", "연습 폴더를 만들지 못했습니다"))),
    };
    let (main, src, other) = app(|a| {
        let (src, n) = (a.s.active, a.s.panes());
        (a.main, src, (1..n).map(|d| (src + d) % n).find(|&k| a.panes[k].is_some()))
    });
    if other.is_some() && app(|a| a.zoom.take()).is_some() {
        relayout();
        redraw_all();
    }
    // held: a pane navigating together with either one doesn't follow (a new tab holds it itself)
    let open = |k: usize, path: &str| {
        (tabs_on() && open_folder_now(k, path, Open::Front, false)) || {
            app(|a| hold_lock(a, k, path));
            let went = open_folder_now(k, path, Open::Here, false);
            if !went {
                app(|a| a.panes[k].as_mut().map(|p| p.lock_hold = None)); // as in tab_go
            }
            went
        }
    };
    let target_ok = other.is_none_or(|k| open(k, &format!("{dir}\\{}", pick(TARGET, ko))));
    let tasks = format!("{dir}\\{}", pick(TASKS, ko));
    if !open(src, &tasks) {
        return; // the status line has the reason
    }
    set_active(src);
    focus_view(src);
    let first = pick(FILES[0].0, ko).rsplit('\\').next().unwrap_or_default();
    pick_later(main, src, tasks, first.to_string(), Duration::from_secs(5));
    // last: opening a tab has words of its own. Not over the reason the receiving folder didn't open
    if target_ok {
        set_note(tr("Practice folder opened · press Space on the first file", "연습 폴더를 열었습니다 · 첫 파일에서 Space를 누르세요").into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Both languages' folders on disk: names Windows takes, six tasks, the word to find in one file, the compare
    // task's twins alike, and a second folder that leaves the first as the user left it.
    #[test]
    fn practice_folders() {
        for (ko, word) in [(false, "treasure"), (true, "보물")] {
            let root = std::env::temp_dir().join(format!("grids-practice-{ko}-{}", std::process::id()));
            _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            for part in FILES.iter().flat_map(|(rel, _)| pick(*rel, ko).split('\\')) {
                assert!(!part.contains(['/', ':', '*', '?', '"', '<', '>', '|']) && !part.ends_with(['.', ' ']), "{part}");
            }
            for n in 1..=6 {
                assert!(pick(FILES[n - 1].0, ko).starts_with(&format!("{}\\{n} ", pick(TASKS, ko))), "{n}");
            }
            let one = make(&root, ko).unwrap();
            let file = |dir: &Path, k: usize| dir.join(pick(FILES[k].0, ko));
            let read = |dir: &Path, k: usize| std::fs::read_to_string(file(dir, k)).unwrap();
            assert!((0..FILES.len()).all(|k| read(&one, k).starts_with('\u{feff}')));
            assert_eq!((0..FILES.len()).filter(|&k| read(&one, k).to_lowercase().contains(word)).count(), 1);
            let seen = |dir: Pair, name: Pair| {
                let m = std::fs::metadata(one.join(pick(dir, ko)).join(pick(name, ko))).unwrap();
                (m.len(), m.modified().unwrap())
            };
            for twin in [("Trip plan.txt", "여행 계획.txt"), ("Shopping.txt", "장보기.txt")] {
                assert_eq!(seen(TASKS, twin), seen(TARGET, twin));
            }
            // changed and deleted by the user
            std::fs::write(file(&one, 0), "mine").unwrap();
            std::fs::remove_file(file(&one, 1)).unwrap();
            let two = make(&root, ko).unwrap();
            assert_eq!(two, root.join(group_name(pick(PRACTICE_DIR, ko), 2)));
            assert!(read(&one, 0) == "mine" && !file(&one, 1).exists() && read(&two, 0) != "mine" && file(&two, 1).exists());
            let path = shell_path(&two);
            assert!(!path.starts_with(r"\\?\") && Path::new(&path).is_dir(), "{path}");
            // a parent that isn't there: the reason, not a folder
            assert!(make(&root.join("gone"), ko).is_err());
            std::fs::remove_dir_all(&root).unwrap();
        }
    }
}
