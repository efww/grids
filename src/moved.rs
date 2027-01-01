use crate::*;
use std::collections::{BTreeSet, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::MetadataExt;

// ---------- ⇄ menu: files moved or renamed in another pane's folder (the original), moved the same way here (its backup) ----------
// FreeFileSync's detection of moved files, rclone --track-renames: "Copy only new and changed files" goes by place and
// name, so an original that was tidied up is copied all over again. A file only the backup has and one only the
// original has, alike in size, date and samples of what is in them, are one file when neither has another match. It is
// moved or renamed inside the backup; nothing is copied, replaced or deleted, and the original is only read.

pub(crate) const ID_MOVED_TO: usize = 882; // ⇄ menu: + pane index (882–897; 880 is ID_FASTCOPY_CHOOSE, 901 ID_SKEL_TO)
const MOVED_CAP: usize = 2 * EMPTY_CAP; // items looked at on both sides together, at most
const MOVED_MAX: usize = 20_000; // files moved in one go, at most
const MOVED_PART: u64 = 64 << 10; // read at the start, the middle and the end of a file
const YES_MOVED: (&str, &str) = ("&Yes, move them here too", "똑같이 옮기기(&Y)");

pub(crate) fn is_moved_pick(p: usize) -> bool {
    (ID_MOVED_TO..ID_MOVED_TO + MAXP).contains(&p)
}

// A file only one of the two folders has.
#[derive(Debug, Clone)]
struct Lone {
    path: PathBuf,
    to: PathBuf,  // its place in the backup: a new one for the original's file
    name: String, // find_key's
    size: u64,
    time: u64,
}

impl Lone {
    // Still as the walk saw it, and not online-only: reading it downloads nothing.
    fn same_now(&self) -> bool {
        std::fs::symlink_metadata(&self.path).is_ok_and(|m| m.is_file() && !held_cloud_only(m.file_attributes()) && (m.len(), m.last_write_time()) == (self.size, self.time))
    }
}

// Why nothing is moved at all: a file that wasn't seen could be the real match.
#[derive(Debug, PartialEq)]
enum Halt {
    Cut,   // past the cap or stopped
    Apart, // wrong_pane
    Unread(PathBuf),
}

#[derive(Debug, Default)]
struct MovedPlan {
    moves: Vec<(Lone, Lone)>, // (the backup's file, the original's), by the new place
    twins: usize,             // left: several files alike
    differ: usize,            // left: other contents, or couldn't be read
    long: usize,              // left: a path Windows' move can't take
    more: usize,              // past MOVED_MAX: for the next time
    halt: Option<Halt>,       // no moves then
}

impl ExtraWalk<'_> {
    fn list_all(&mut self, dir: &Path) -> std::result::Result<Vec<ExtraEntry>, Halt> {
        let list = self.list(dir, true); // both sides count for the cap
        list.ok_or_else(|| if self.cut { Halt::Cut } else { Halt::Unread(dir.to_path_buf()) })
    }

    // The file `e`, or all those in the folder `e`, added to `out`; `to`: its place in the backup.
    fn lone_in(&mut self, e: ExtraEntry, to: PathBuf, out: &mut Vec<Lone>) -> std::result::Result<(), Halt> {
        let mut todo = vec![(e, to)];
        while let Some((e, to)) = todo.pop() {
            if e.stays {
                continue;
            }
            if e.dir {
                for x in self.list_all(&e.path)? {
                    let at = to.join(x.path.file_name().unwrap_or_default());
                    todo.push((x, at));
                }
            } else {
                out.push(Lone { path: e.path, to, name: find_key(&e.name), size: e.size, time: e.time });
            }
        }
        Ok(())
    }

    // The files only `root` has and those only `orig` has, the folders matched as extra_plan matches them.
    fn lone_files(&mut self, root: &Path, orig: &Path) -> std::result::Result<(Vec<Lone>, Vec<Lone>), Halt> {
        let (mut old, mut new) = (Vec::new(), Vec::new());
        let mut todo = vec![(root.to_path_buf(), orig.to_path_buf())];
        while let Some((here, there)) = todo.pop() {
            let (ours, theirs) = (self.list_all(&here)?, self.list_all(&there)?);
            let pairs = pair_names(&extra_names(&ours), &extra_names(&theirs));
            if here == root && wrong_pane(&ours, &theirs, &pairs) {
                return Err(Halt::Apart);
            }
            // names a Mac only stored apart: no pair, but that place isn't free either
            let keys = |v: &[ExtraEntry]| v.iter().map(|e| find_key(&e.name)).collect::<HashSet<String>>();
            let (our_keys, their_keys) = (keys(&ours), keys(&theirs));
            let mut paired = vec![false; theirs.len()];
            for (e, pair) in ours.into_iter().zip(pairs) {
                if let Some(j) = pair {
                    paired[j] = true;
                    if e.dir && theirs[j].dir && !e.stays && !theirs[j].stays {
                        todo.push((e.path, theirs[j].path.clone()));
                    }
                } else if !their_keys.contains(&find_key(&e.name)) {
                    let to = e.path.clone();
                    self.lone_in(e, to, &mut old)?;
                }
            }
            for (t, paired) in theirs.into_iter().zip(paired) {
                if !paired && !our_keys.contains(&find_key(&t.name)) {
                    // under `here`, as the backup spells it, not under the original's path
                    let to = here.join(t.path.file_name().unwrap_or_default());
                    self.lone_in(t, to, &mut new)?;
                }
            }
        }
        Ok((old, new))
    }
}

// Which of `old` is which of `new` by size (never empty ones) and date, and how many of `old` have matches but no clear
// one. Clear: each is the other's only match, or the only one of its name among them (a folder renamed with files of
// one size in it).
fn moved_pairs(old: &[Lone], new: &[Lone]) -> (Vec<(usize, usize)>, usize) {
    type Key = (u64, u64, usize); // size, date, index
    fn sorted(v: &[Lone]) -> Vec<Key> {
        let mut keys: Vec<Key> = v.iter().enumerate().filter(|(_, x)| x.size > 0).map(|(k, x)| (x.size, x.time, k)).collect();
        keys.sort_unstable();
        keys
    }
    fn near<'a>(x: &Lone, keys: &'a [Key]) -> &'a [Key] {
        let from = keys.partition_point(|k| (k.0, k.1) < (x.size, x.time.saturating_sub(DIFF_SLACK)));
        let to = keys.partition_point(|k| (k.0, k.1) <= (x.size, x.time.saturating_add(DIFF_SLACK)));
        &keys[from..to]
    }
    fn clear(x: &Lone, near: &[Key], all: &[Lone]) -> Option<usize> {
        if let [k] = near {
            return Some(k.2);
        }
        let mut named = near.iter().map(|k| k.2).filter(|&k| all[k].name == x.name);
        named.next().filter(|_| named.next().is_none())
    }
    let (olds, news) = (sorted(old), sorted(new));
    let (mut pairs, mut twins) = (Vec::new(), 0);
    for &(.., i) in &olds {
        let like = near(&old[i], &news);
        match clear(&old[i], like, new).filter(|&j| clear(&new[j], near(&new[j], &olds), old) == Some(i)) {
            Some(j) => pairs.push((i, j)),
            None => twins += usize::from(!like.is_empty()),
        }
    }
    (pairs, twins)
}

// The same bytes at the start, the middle and the end; a small file whole.
// shortcut: a change elsewhere in a file that keeps its size and date (an encrypted container) isn't seen, compare
// whole files if that ever matters
fn same_parts(a: &Lone, b: &Lone) -> bool {
    let (part, starts) = match a.size {
        n if n <= 3 * MOVED_PART => (n, vec![0]),
        n => (MOVED_PART, vec![0, (n - MOVED_PART) / 2, n - MOVED_PART]),
    };
    let open = |x: &Lone| if x.same_now() { std::fs::File::open(&x.path).ok() } else { None };
    let (Some(mut a), Some(mut b)) = (open(a), open(b)) else { return false };
    let read = |f: &mut std::fs::File, at: u64| {
        let mut buf = vec![0u8; part as usize];
        f.seek(SeekFrom::Start(at)).and_then(|_| f.read_exact(&mut buf)).ok().map(|_| buf)
    };
    starts.into_iter().all(|at| read(&mut a, at).is_some_and(|x| read(&mut b, at) == Some(x)))
}

fn moved_plan(root: &Path, orig: &Path, cap: usize, stop: &mut dyn FnMut(usize) -> bool) -> MovedPlan {
    let mut w = ExtraWalk { cap, stop, seen: 0, held: 0, cut: false };
    let (old, new) = match w.lone_files(root, orig) {
        Ok(lone) => lone,
        Err(why) => return MovedPlan { halt: Some(why), ..Default::default() },
    };
    let (pairs, twins) = moved_pairs(&old, &new);
    let mut moves: Vec<(Lone, Lone)> = pairs.into_iter().map(|(i, j)| (old[i].clone(), new[j].clone())).collect();
    let all = moves.len();
    moves.retain(|(a, b)| path_len(&a.path).max(path_len(&b.to)) <= PATH_LIMIT);
    let long = all - moves.len();
    moves.sort_by(|a, b| a.1.to.cmp(&b.1.to)); // folder by folder, for moved_run
    let more = moves.len().saturating_sub(MOVED_MAX);
    moves.truncate(MOVED_MAX);
    let all = moves.len();
    moves.retain(|(a, b)| {
        w.seen += 1;
        w.cut |= (w.stop)(w.seen);
        !w.cut && same_parts(a, b)
    });
    if w.cut {
        return MovedPlan { halt: Some(Halt::Cut), ..Default::default() };
    }
    MovedPlan { differ: all - moves.len(), moves, twins, long, more, halt: None }
}

// What was left and why, a line each.
fn moved_left(ko: bool, plan: &MovedPlan) -> Vec<String> {
    let lines = [
        (plan.twins, "{n} left: several files are alike", "똑같은 파일이 여럿이라 그대로 둠 {n}개"),
        (plan.differ, "{n} left: other contents, or couldn't be read", "내용이 다르거나 읽지 못해 그대로 둠 {n}개"),
        (plan.long, "{n} left: the path is too long", "경로가 너무 길어 그대로 둠 {n}개"),
        (plan.more, "{n} more for the next run: 20,000 at a time", "한 번에 2만 개까지: 다시 실행하면 나머지 {n}개"),
    ];
    lines.iter().filter(|l| l.0 > 0).map(|l| if ko { l.2 } else { l.1 }.replace("{n}", &group_digits(l.0 as u64))).collect()
}

// The status bar's word when there is nothing to ask about, and whether it warns.
fn moved_none_text(ko: bool, plan: &MovedPlan) -> (String, bool) {
    let why = match (&plan.halt, ko) {
        (None, _) => {
            let none = if ko { "원본에서 옮기거나 이름을 바꾼 파일 없음" } else { "No files moved or renamed in the original" };
            let all: Vec<String> = std::iter::once(none.to_string()).chain(moved_left(ko, plan)).collect();
            return (all.join(" · "), false);
        }
        (Some(Halt::Cut), true) => "두 폴더의 항목이 모두 40만 개를 넘어 아무것도 옮기지 않음".to_string(),
        (Some(Halt::Cut), false) => "Over 400,000 items in the two folders: nothing moved".to_string(),
        (Some(Halt::Apart), true) => "두 폴더가 서로 다른 내용으로 보임: 아무것도 옮기지 않음".to_string(),
        (Some(Halt::Apart), false) => "The two folders look unrelated: nothing moved".to_string(),
        (Some(Halt::Unread(p)), true) => format!("끝까지 읽지 못한 폴더가 있어 아무것도 옮기지 않음: {}", p.display()),
        (Some(Halt::Unread(p)), false) => format!("A folder couldn't be read to the end, nothing moved: {}", p.display()),
    };
    (why, true)
}

// "Move 312 files (48.2 GB) here the way the original did?", both folders, the first 6 as "old → new place", what is left.
fn moved_ask_text(ko: bool, plan: &MovedPlan, root: &Path, orig: &Path) -> String {
    let n = plan.moves.len();
    let (count, size) = (group_digits(n as u64), human(plan.moves.iter().map(|m| m.0.size).sum()));
    let s = if n == 1 { "" } else { "s" };
    let mut text = match ko {
        true => format!("원본에서 옮기거나 이름을 바꾼 파일 {count}개({size})를 여기서도 똑같이 옮길까요?\n\n옮길 폴더(백업): {}\n원본 폴더: {}\n", root.display(), orig.display()),
        false => format!("Move {count} file{s} ({size}) here the way the original did?\n\nMove in (the backup): {}\nOriginal: {}\n", root.display(), orig.display()),
    };
    let rel = |p: &Path| mid_cut(&p.strip_prefix(root).unwrap_or(p).to_string_lossy(), 60);
    for (a, b) in plan.moves.iter().take(6) {
        text += &format!("\n{} → {}", rel(&a.path), rel(&b.to));
    }
    text += if n > 6 { "\n…\n" } else { "\n" };
    for line in moved_left(ko, plan) {
        text += &format!("\n{line}");
    }
    text += if ko { "\n복사하거나 지우는 파일은 없고, 원본은 그대로입니다." } else { "\nNo file is copied or deleted, and the original stays as it is." };
    text
}

// The status bar's word, from what is really in its new place; left: asked about but not there. `empty`: folders left empty.
fn moved_done_text(ko: bool, done: usize, bytes: u64, left: usize, empty: bool, plan: &MovedPlan) -> String {
    let (n, size) = (group_digits(done as u64), human(bytes));
    let mut text = match (done, ko) {
        (0, true) => "옮긴 파일 없음".to_string(),
        (0, false) => "No files moved".to_string(),
        (_, true) => format!("{n}개를 원본과 같은 자리로 옮김 (다시 복사 안 함 {size}) · Ctrl+Z로 되돌리기"),
        (1, false) => format!("Moved 1 file to its place in the original ({size} not copied again) · Ctrl+Z undoes it"),
        (_, false) => format!("Moved {n} files to their places in the original ({size} not copied again) · Ctrl+Z undoes it"),
    };
    if left > 0 {
        text += &if ko { format!(" · {left}개는 못 옮김") } else { format!(" · {left} not moved") };
    }
    for line in moved_left(ko, plan) {
        text += &format!(" · {line}");
    }
    if empty {
        text += if ko { " · 비게 된 폴더는 ⇄ 메뉴 E로" } else { " · folders left empty: ⇄ menu, E" };
    }
    text
}

// Makes the folders the new places need; a move whose folder couldn't be made is taken out.
fn moved_dirs(root: &Path, moves: &mut Vec<(Lone, Lone)>) {
    let mut dirs = BTreeSet::new(); // each parent first
    for (_, b) in moves.iter() {
        let rel = b.to.parent().and_then(|d| d.strip_prefix(root).ok()).unwrap_or(Path::new(""));
        dirs.extend(rel.ancestors().filter(|a| !a.as_os_str().is_empty()).map(Path::to_path_buf));
    }
    let made = make_tree(root, &dirs.into_iter().collect::<Vec<_>>());
    if made.clash + made.failed > 0 {
        moves.retain(|(_, b)| b.to.parent().is_some_and(Path::is_dir)); // a file by that name would be taken for the folder
    }
}

// One shell operation, one undo record; a rename where the folder stays. Windows asks should a name turn up meanwhile.
// A path the shell can't name is left out, not the whole lot.
unsafe fn moved_run(moves: &[(Lone, Lone)]) -> Result<()> {
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
    // a saved page's "x_files" folder doesn't come along with x.htm: its files are moves of their own
    op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR | FOF_NO_CONNECTED_ELEMENTS | FOFX_ADDUNDORECORD)?;
    let item = |p: &Path| SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(p.as_os_str()), None);
    let mut any = false;
    let mut last: Option<(&Path, IShellItem)> = None; // one target item per folder, as upd_copy
    for (a, b) in moves {
        let (Ok(file), Some(dir), Some(name)) = (item(&a.path), b.to.parent(), b.to.file_name()) else { continue };
        let name = HSTRING::from(name);
        if a.path.parent() == Some(dir) {
            any |= op.RenameItem(&file, &name, None).is_ok();
            continue;
        }
        if last.as_ref().map_or(true, |(p, _)| *p != dir) {
            last = item(dir).ok().map(|t| (dir, t));
        }
        if let Some((_, to)) = &last {
            any |= op.MoveItem(&file, to, &name, None).is_ok();
        }
    }
    if !any {
        return Err(Error::from(E_FAIL));
    }
    op.PerformOperations()
}

// Worker thread: the plan, one question (Cancel by default), each file and its new place checked again, then the move.
pub(crate) unsafe fn moved_work(root: &Path, orig: &Path, ko: bool, stop: &mut dyn FnMut(usize) -> bool) {
    if !far_apart(root, orig) {
        let why = if ko { "두 폴더가 같거나 한쪽이 다른 쪽 안에 있음(또는 확인할 수 없음): 아무것도 옮기지 않음" } else { "One folder is the other or inside it, or it can't be told: nothing moved" };
        return save_note(why.to_string(), true);
    }
    let mut plan = moved_plan(root, orig, MOVED_CAP, stop);
    if look_stopped(ko) {
        return;
    }
    if plan.moves.is_empty() {
        let (text, warn) = moved_none_text(ko, &plan);
        return save_note(text, warn);
    }
    if !ask_do(None, "Grids", &moved_ask_text(ko, &plan, root, orig), tr2(YES_MOVED), tr2(NO_CANCEL), false, false) {
        return;
    }
    let _busy = Busy::new();
    save_note(if ko { "옮기기 전에 파일을 다시 확인하는 중" } else { "Checking the files again before moving" }.to_string(), false);
    let mut moves = std::mem::take(&mut plan.moves);
    let found = moves.len();
    moves.retain(|(a, b)| !TIDY_STOP.load(Ordering::SeqCst) && a.same_now() && b.same_now() && not_there(&b.to));
    if look_stopped(ko) {
        return; // Grids was closed meanwhile: nothing is moved
    }
    moved_dirs(root, &mut moves);
    let mut failed = false;
    if !moves.is_empty() {
        if let Err(e) = moved_run(&moves) {
            off_drop();
            if !is_cancel(e.code()) {
                failed = true;
                let warn = format!("{}{}", tr("Moving failed: ", "옮기지 못했습니다: "), e.message());
                _ = MessageBoxW(None, &HSTRING::from(warn), w!("Grids"), MB_ICONWARNING | MB_SETFOREGROUND);
            }
        }
    }
    // a drive that dropped off: nothing can be counted
    if std::fs::read_dir(root).is_err() {
        let gone = if ko { "백업 폴더를 더는 읽을 수 없음: 파일을 얼마나 옮겼는지 확인하지 못함" } else { "The backup folder can't be read any more: how many files were moved isn't known" };
        return save_note(gone.to_string(), true);
    }
    let there = |p: &Path, size: u64| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && m.len() == size);
    let done: Vec<u64> = moves.iter().filter(|(a, b)| not_there(&a.path) && there(&b.to, a.size)).map(|(a, _)| a.size).collect();
    if done.len() < found {
        off_drop();
    }
    // old folders the files left, and new ones a cancelled move never filled
    let dirs: HashSet<&Path> = moves.iter().flat_map(|(a, b)| [a.path.parent(), b.to.parent()]).flatten().filter(|d| *d != root).collect();
    let empty = dirs.iter().any(|d| std::fs::read_dir(d).is_ok_and(|mut list| list.next().is_none()));
    if !done.is_empty() || !failed {
        save_note(moved_done_text(ko, done.len(), done.iter().sum(), found - done.len(), empty, &plan), done.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn moved_in_backup() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_FLAG_BACKUP_SEMANTICS};
        let top = std::env::temp_dir().join(format!("grids-moved-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&top);
        let (b, o) = (top.join("backup"), top.join("original"));
        // `day`: the date modified; files of one size and day are candidates for each other
        let file = |p: PathBuf, data: &[u8], day: u64| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, data).unwrap();
            let time = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + day * 86_400);
            std::fs::File::options().write(true).open(p).unwrap().set_modified(time).unwrap();
        };
        let big = |mid: u8| {
            let mut v = vec![7u8; 300_000];
            v[150_000] = mid;
            v
        };
        let (big1, big2, big3) = (big(1), big(2), big(3));
        let cases: [(Option<&str>, Option<&str>, &[u8], u64); 15] = [
            (Some("keep.txt"), Some("keep.txt"), b"keep", 1),
            (Some(r"sub\a.txt"), Some(r"sub\b.txt"), b"renamed", 2),
            (Some(r"trip\1.bmp"), Some(r"2024\trip\1.bmp"), b"one size", 3), // a folder moved: alike but for the name
            (Some(r"trip\in\2.bmp"), Some(r"2024\trip\in\2.bmp"), b"same sz.", 3),
            (Some("big.bin"), Some(r"sub\big2.bin"), &big1, 4),
            (Some(r"twin\x.txt"), Some(r"far\p.txt"), b"twins", 5),
            (Some(r"twin\y.txt"), Some(r"far\q.txt"), b"twins", 5),
            (Some("empty1.txt"), Some("empty2.txt"), b"", 6),
            (Some("hid.txt"), Some("shown.txt"), b"hidden one", 7),
            (Some("date.txt"), None, b"other day", 8),
            (None, Some("date2.txt"), b"other day", 9),
            (Some("diff.bin"), None, &big2, 10),
            (None, Some("diff2.bin"), &big3, 10),
            (Some("clash"), None, b"a file here", 11), // a folder of that name there: that place isn't free
            (None, Some(r"clash\in.txt"), b"a file here", 11),
        ];
        for (old, new, data, day) in cases {
            for p in [old.map(|p| b.join(p)), new.map(|p| o.join(p))].into_iter().flatten() {
                file(p, data, day);
            }
        }
        // a folder (한글) a Mac stored apart in the backup: the file goes into that one, no second folder is made
        let apart = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF}";
        file(b.join(apart).join("m.txt"), b"mac", 12);
        file(o.join(r"한글\n.txt"), b"mac", 12);
        unsafe { SetFileAttributesW(&HSTRING::from(b.join("hid.txt").as_os_str()), FILE_ATTRIBUTE_HIDDEN).unwrap() };
        let look = |cap: usize, stop: &mut dyn FnMut(usize) -> bool| moved_plan(&b, &o, cap, stop);
        let plan = look(MOVED_CAP, &mut |_| false);
        let rel = |p: &Path| p.strip_prefix(&b).unwrap().to_string_lossy().into_owned();
        let mut got: Vec<(String, String)> = plan.moves.iter().map(|(x, y)| (rel(&x.path), rel(&y.to))).collect();
        got.sort();
        let (m, n) = (format!(r"{apart}\m.txt"), format!(r"{apart}\n.txt"));
        let mut want = [(r"sub\a.txt", r"sub\b.txt"), (r"trip\1.bmp", r"2024\trip\1.bmp"), (r"trip\in\2.bmp", r"2024\trip\in\2.bmp"), ("big.bin", r"sub\big2.bin"), (m.as_str(), n.as_str())].map(|(x, y)| (x.to_string(), y.to_string()));
        want.sort();
        assert_eq!(got, want);
        assert_eq!((plan.twins, plan.differ, plan.long, plan.more, &plan.halt), (2, 1, 0, 0, &None));

        // a folder that can't be read on either side, the cap, a stop (while it reads the contents too), the wrong pane: nothing
        for dir in [o.join("far"), b.join("twin")] {
            let held = std::fs::OpenOptions::new().read(true).share_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(&dir).unwrap();
            let shut = look(MOVED_CAP, &mut |_| false);
            drop(held);
            assert!(shut.moves.is_empty() && shut.halt == Some(Halt::Unread(dir)), "{:?}", shut.halt);
        }
        let mut items = 0;
        look(MOVED_CAP, &mut |n| {
            items = n;
            false
        });
        for plan in [look(9, &mut |_| false), look(MOVED_CAP, &mut |n| n >= 5), look(MOVED_CAP, &mut |n| n >= items)] {
            assert!(plan.moves.is_empty() && plan.halt == Some(Halt::Cut));
        }
        assert_eq!(moved_plan(&b.join("trip"), &o, MOVED_CAP, &mut |_| false).halt, Some(Halt::Apart));

        // really moved, but for one changed since: contents and dates as they were, nothing else touched
        let mut moves = plan.moves;
        file(o.join(r"sub\b.txt"), b"changed since", 20);
        moves.retain(|(x, y)| x.same_now() && y.same_now() && not_there(&y.to));
        assert_eq!(moves.len(), 4);
        moved_dirs(&b, &mut moves);
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            moved_run(&moves).unwrap();
            if com {
                CoUninitialize();
            }
        }
        for (x, y) in &moves {
            assert!(not_there(&x.path), "{:?}", x.path);
            assert_eq!(std::fs::read(&y.to).unwrap(), std::fs::read(&y.path).unwrap(), "{:?}", y.to);
            assert_eq!(std::fs::metadata(&y.to).unwrap().last_write_time(), x.time, "{:?}", y.to);
        }
        for left in [r"sub\a.txt", r"twin\x.txt", r"twin\y.txt", "hid.txt", "date.txt", "diff.bin", "clash", "empty1.txt", "keep.txt"] {
            assert!(b.join(left).is_file(), "{left}");
        }
        assert!(!b.join("한글").exists() && b.join(r"trip\in").is_dir());
        assert!(look(MOVED_CAP, &mut |_| false).moves.is_empty());
        _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn moved_words() {
        let (root, orig) = (Path::new(r"E:\b"), Path::new(r"D:\a"));
        let lone = |from: &str, to: &str| Lone { path: PathBuf::from(from), to: root.join(to), name: String::new(), size: 1024, time: 0 };
        let some = |n: usize| (0..n).map(|k| (lone(&format!(r"E:\b\old\{k}.jpg"), ""), lone("", &format!(r"2024\{k}.jpg")))).collect::<Vec<_>>();
        let plan = MovedPlan { moves: some(2), twins: 3, more: 1200, ..Default::default() };
        let ko = moved_ask_text(true, &plan, root, orig);
        assert!(ko.starts_with("원본에서 옮기거나 이름을 바꾼 파일 2개(2.0 KB)를 여기서도 똑같이 옮길까요?\n\n옮길 폴더(백업): E:\\b\n원본 폴더: D:\\a\n\nold\\0.jpg → 2024\\0.jpg\nold\\1.jpg → 2024\\1.jpg\n\n똑같은 파일이 여럿이라 그대로 둠 3개\n한 번에 2만 개까지: 다시 실행하면 나머지 1,200개\n"), "{ko}");
        let en = moved_ask_text(false, &MovedPlan { moves: some(7), ..Default::default() }, root, orig);
        assert!(en.starts_with("Move 7 files (7.0 KB) here the way the original did?\n\nMove in (the backup): E:\\b\nOriginal: D:\\a\n"), "{en}");
        assert!(en.contains("old\\5.jpg → 2024\\5.jpg\n…\n") && !en.contains("6.jpg") && !en.contains("left"), "{en}");
        let none = MovedPlan::default();
        assert_eq!(moved_done_text(true, 312, 2048, 0, true, &none), "312개를 원본과 같은 자리로 옮김 (다시 복사 안 함 2.0 KB) · Ctrl+Z로 되돌리기 · 비게 된 폴더는 ⇄ 메뉴 E로");
        assert_eq!(moved_done_text(false, 1, 10, 2, false, &plan), "Moved 1 file to its place in the original (10 B not copied again) · Ctrl+Z undoes it · 2 not moved · 3 left: several files are alike · 1,200 more for the next run: 20,000 at a time");
        assert_eq!(moved_none_text(true, &none), ("원본에서 옮기거나 이름을 바꾼 파일 없음".to_string(), false));
        for (halt, ko, en) in [(Halt::Cut, "40만", "400,000"), (Halt::Apart, "서로 다른", "unrelated"), (Halt::Unread(root.join("x")), r"E:\b\x", r"E:\b\x")] {
            let plan = MovedPlan { halt: Some(halt), ..Default::default() };
            let (k, e) = (moved_none_text(true, &plan), moved_none_text(false, &plan));
            assert!(k.1 && e.1 && k.0.contains(ko) && e.0.contains(en), "{k:?} {e:?}");
        }
        assert_eq!((MOVED_CAP, MOVED_MAX), (400_000, 20_000)); // as the words say
    }
}
