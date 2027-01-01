use crate::*;
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use windows::Win32::Globalization::{NormalizationC, NormalizeString};
use windows::Win32::Storage::EnhancedStorage::PKEY_Photo_DateTaken;
use windows::Win32::Storage::FileSystem::{FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_INFO};
use windows::Win32::System::SystemInformation::GetLocalTime;

// ---------- ⇄ menu: the selected files into year / month / day folders, kind folders, one folder per name, or numbered ones ----------
// Photos and videos go by the date they were taken, and so do the picked files named like one (a raw file's XMP, a
// clip's subtitles: pair_dates); everything else (and photos or videos without one) by the date modified.
// By kind, the extension picks one of FILE_KINDS' folders (Pictures, Documents …); no date is read.
// By name, each file goes to a folder of its own name, the files that belong together to one (name_buckets).
// By an existing folder's name, each file goes to the folder already there that its name names (match_folders).
// By count or size, new numbered folders are filled in name order, each up to one of PARTS' limits (part_buckets).
// One undoable shell move; a name clash gets Windows' own conflict box. Only folders made here are ever
// removed again, and only when empty (remove_dir).

// ⇄ menu commands: ID_ORG + 0 year, + 1 month, + 2 day
pub(crate) const ID_ORG: usize = 1134;
pub(crate) const ORG_LEVELS: usize = 3;
// ⇄ menu command: by kind (1171 is ID_UNDELETE, 1170 a timer)
pub(crate) const ID_ORG_KIND: usize = 1172;
// organize's level for it, after the three date levels
pub(crate) const ORG_KIND: usize = ORG_LEVELS;
// ⇄ menu command: by name (1194 is ID_UNSYNCED), and its level
pub(crate) const ID_ORG_NAME: usize = 1195;
pub(crate) const ORG_NAME: usize = ORG_KIND + 1;
// ⇄ menu command: to the existing folder the file's name names (1231 is ID_TC_KEYS), and its level
pub(crate) const ID_ORG_MATCH: usize = 1232;
pub(crate) const ORG_MATCH: usize = ORG_NAME + 1;
// ⇄ menu commands: ID_ORG_PART + k, PARTS[k] into each folder (1210 is ID_LOGIN), and the first one's level
pub(crate) const ID_ORG_PART: usize = 1211;
pub(crate) const ORG_PART: usize = ORG_MATCH + 1;
// (the most a folder gets, in bytes rather than files, the menu's words)
pub(crate) const PARTS: [(u64, bool, (&str, &str)); 5] = [
    (30, false, ("&30 files each", "30개씩(&3)")),
    (100, false, ("&100 files each", "100개씩(&1)")),
    (500, false, ("&500 files each", "500개씩(&5)")),
    (20_000_000, true, ("&20 MB each", "20MB씩(&2)")),
    (4_000_000_000, true, ("&4 GB each", "4GB씩(&4)")),
];

pub(crate) fn is_org_pick(p: usize) -> bool {
    (ID_ORG..ID_ORG + ORG_LEVELS).contains(&p) || p == ID_ORG_KIND || p == ID_ORG_NAME || p == ID_ORG_MATCH || is_part_pick(p)
}

pub(crate) fn is_part_pick(p: usize) -> bool {
    (ID_ORG_PART..ID_ORG_PART + PARTS.len()).contains(&p)
}

// The menu number to organize's level: 0 year, 1 month, 2 day, ORG_KIND by kind, ORG_NAME by name, ORG_MATCH to existing folders,
// ORG_PART + k by PARTS[k].
pub(crate) fn org_level(p: usize) -> usize {
    match p {
        ID_ORG_KIND => ORG_KIND,
        ID_ORG_NAME => ORG_NAME,
        ID_ORG_MATCH => ORG_MATCH,
        p if is_part_pick(p) => ORG_PART + p - ID_ORG_PART,
        p => p - ID_ORG,
    }
}

// a run is under way: another ⇄ click meanwhile only beeps
static ORGANIZING: AtomicBool = AtomicBool::new(false);
// tidy's: the ⇄ command (ID_EMPTY, ID_JUNK, ID_COMPOSE; ID_EXTRA_TO or ID_MOVED_TO whatever the panes) whose folder is being looked
// through, 0 = none. Its row stops it.
pub(crate) static LOOKING: AtomicUsize = AtomicUsize::new(0);
// Set by that row, and as Grids closes (main.rs): the look ends at its next item, and nothing is asked or changed.
pub(crate) static TIDY_STOP: AtomicBool = AtomicBool::new(false);

struct OrganizingDone;
impl Drop for OrganizingDone {
    fn drop(&mut self) {
        LOOKING.store(0, Ordering::SeqCst);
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

// The folder each file goes to by its name without the extension ("movie.mp4" to "movie"), names differing only in
// case to one, spelled as the first. Two kinds of files go with the picked file they belong to: one named after its
// whole name ("IMG_1.CR3.xmp" with "IMG_1.CR3") and a subtitle one dotted word longer than its video ("movie.ko.srt").
// None, the file stays: no extension, a leading '.', a name Windows takes for no folder, or a path past MAX_PATH there.
pub(crate) fn name_buckets(paths: &[String]) -> Vec<(String, Option<String>)> {
    fn name(path: &str) -> &str {
        path.rsplit('\\').next().unwrap_or(path)
    }
    fn split(path: &str) -> Option<(&str, &str)> {
        name(path).rsplit_once('.').filter(|(stem, ext)| !ext.is_empty() && !stem.is_empty() && !stem.starts_with('.'))
    }
    let own = |path: &str| {
        let dir = split(path)?.0.trim_end_matches([' ', '.']);
        (!dir.is_empty() && !crate::rename_rules::reserved_name(dir)).then(|| dir.to_string())
    };
    let is = |path: &str, exts: &[&str]| split(path).is_some_and(|(_, e)| exts.contains(&e.to_lowercase().as_str()));
    let files: HashMap<String, &String> = paths.iter().map(|p| (name(p).to_lowercase(), p)).collect();
    let videos: HashMap<String, &String> =
        paths.iter().filter(|p| is(p, crate::preview::VIDEOS)).filter_map(|p| Some((split(p)?.0.to_lowercase(), p))).collect();
    let mut spelled = HashMap::<String, String>::new();
    let bucket = |p: &String| {
        let stem = split(p)?.0.to_lowercase();
        let video = || {
            // a video of the subtitle's whole name comes first: "Show.2.srt" is "Show.2.mp4"'s, not "Show.mp4"'s
            let sub = is(p, crate::rename_rules::SUBTITLES) && !videos.contains_key(&stem);
            stem.rsplit_once('.').filter(|_| sub).and_then(|(s, _)| videos.get(s))
        };
        let dir = own(files.get(&stem).or_else(video).copied().unwrap_or(p))?;
        let dir = spelled.entry(dir.to_lowercase()).or_insert(dir).clone();
        // folder\dir\file: the shell would stop halfway at a path this long
        (p.encode_utf16().count() + 1 + dir.encode_utf16().count() < 260).then_some(dir)
    };
    let dirs: Vec<Option<String>> = paths.iter().map(bucket).collect();
    paths.iter().cloned().zip(dirs).collect()
}

// The names of the folders right in `parent`, as they are on the disk: no hidden (0x2) or system (0x4) ones, no links (0x400);
// online-only ones count. A listing cut off midway is an error: a folder not seen could make an unclear file look clear.
fn match_dirs(parent: &Path) -> std::io::Result<Vec<String>> {
    let mut dirs = Vec::new();
    for e in std::fs::read_dir(parent)? {
        let e = e?;
        if e.metadata()?.file_attributes() & (0x10 | 0x2 | 0x4 | 0x400) == 0x10 {
            dirs.extend(e.file_name().into_string());
        }
    }
    Ok(dirs)
}

// The one of `dirs` each file goes to: the folder whose name is in the file's name without the extension (find_key: case
// ignored, a Mac's split-up letters joined). Where the folder's name begins or ends with a Western letter or digit, a word
// has to begin or end there too ("art" isn't in "party", nor "10" in "2010"); Hangul may run on ("한빛상사견적서").
// One-character names never count, nor one found only inside a longer one that fits ("김철" in "김철수").
// Err, the file stays: the number of folders that fit, 2 or more; 0 also for a path past MAX_PATH there.
pub(crate) fn match_folders(paths: &[String], dirs: &[String]) -> Vec<std::result::Result<String, usize>> {
    let western = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() && c < '\u{530}');
    let keys: Vec<(String, &String)> = dirs.iter().map(|d| (find_key(d), d)).filter(|(key, _)| key.chars().nth(1).is_some()).collect();
    let fit = |path: &String| {
        let name = base_name(path);
        let name = find_key(name.rsplit_once('.').map_or(name, |(stem, _)| stem));
        // every place a folder's name is found at: (folder, start, end)
        let mut hits = Vec::new();
        for (k, (key, _)) in keys.iter().enumerate().filter(|(_, (key, _))| name.contains(key.as_str())) {
            for (s, _) in name.char_indices().filter(|&(s, _)| name[s..].starts_with(key.as_str())) {
                let e = s + key.len();
                let mid_word = western(key.chars().next()) && western(name[..s].chars().next_back())
                    || western(key.chars().next_back()) && western(name[e..].chars().next());
                if !mid_word {
                    hits.push((k, s, e));
                }
            }
        }
        let inside_longer = |h: &(usize, usize, usize)| hits.iter().any(|o| o.1 <= h.1 && h.2 <= o.2 && o.2 - o.1 > h.2 - h.1);
        let mut fits: Vec<usize> = hits.iter().filter(|h| !inside_longer(h)).map(|h| h.0).collect();
        fits.dedup();
        match fits[..] {
            [k] => {
                let dir = keys[k].1;
                // as in name_buckets
                (path.encode_utf16().count() + 1 + dir.encode_utf16().count() < 260).then(|| dir.clone()).ok_or(0)
            }
            _ => Err(fits.len()),
        }
    };
    paths.iter().map(fit).collect()
}

// By match_folders no folder is ever made: one gone (or a file by now) since the question was up takes its files out of the move.
fn keep_there(parent: &str, groups: &mut Vec<(String, Vec<String>)>) {
    groups.retain(|(dir, _)| Path::new(parent).join(dir).is_dir());
}

// The number after the highest "Part 03" / "묶음 03" among a folder's items (files too: one would be in the folder's way).
pub(crate) fn next_part(names: impl Iterator<Item = String>) -> usize {
    let number = |n: String| {
        let n = n.to_lowercase();
        ["part ", "묶음 "].iter().find_map(|w| n.strip_prefix(w)?.parse::<u32>().ok())
    };
    names.filter_map(number).max().map_or(1, |n| n as usize + 1)
}

// The numbered folder ("Part 01") each (path, size) goes to, in name order: filled up to `cap` files (or bytes, by_size),
// then the next one. Files that pair (pair_keys) go together, or one by one when all of them are over the cap.
// None, the file stays: over the cap alone, or a path past MAX_PATH there.
pub(crate) fn part_buckets(files: &[(String, u64)], cap: u64, by_size: bool, first: usize, ko: bool) -> Vec<(String, Option<String>)> {
    let word = if ko { "묶음" } else { "Part" };
    let mut files: Vec<(HSTRING, &String, u64)> =
        files.iter().map(|(p, size)| (HSTRING::from(p.rsplit('\\').next().unwrap_or(p)), p, if by_size { *size } else { 1 })).collect();
    files.sort_by(|a, b| unsafe { StrCmpLogicalW(&a.0, &b.0) }.cmp(&0)); // IMG_2 before IMG_10
    let mut width = 2;
    loop {
        let dir = word.encode_utf16().count() + 1 + width;
        let (mut units, mut unit_of) = (Vec::<Vec<usize>>::new(), HashMap::<String, usize>::new());
        for (k, (_, p, w)) in files.iter().enumerate() {
            if *w > cap || p.encode_utf16().count() + 1 + dir >= 260 {
                continue;
            }
            let keys = pair_keys(p);
            let u = keys.iter().find_map(|key| unit_of.get(key).copied()).unwrap_or(units.len());
            if u == units.len() {
                units.push(Vec::new());
            }
            units[u].push(k);
            for key in keys {
                unit_of.entry(key).or_insert(u);
            }
        }
        let weight = |ks: &[usize]| ks.iter().map(|&k| files[k].2).sum::<u64>();
        let (mut number, mut used, mut to) = (first, 0, vec![None; files.len()]);
        for unit in &units {
            for some in unit.chunks(if weight(unit) > cap { 1 } else { unit.len() }) {
                if used + weight(some) > cap {
                    (number, used) = (number + 1, 0);
                }
                used += weight(some);
                some.iter().for_each(|&k| to[k] = Some(number));
            }
        }
        // the last number's digits for all, so the folders sort in order; a longer name may leave more paths too long
        let digits = number.to_string().len();
        if digits <= width {
            return files.iter().zip(to).map(|(f, n)| (f.1.clone(), n.map(|n| format!("{word} {n:0width$}")))).collect();
        }
        width = digits;
    }
}

// Why part_buckets leaves a file where it is.
fn part_left(ko: bool, by_size: bool) -> &'static str {
    match (ko, by_size) {
        (true, true) => "한도보다 크거나 경로가 너무 긴 파일 등",
        (true, false) => "경로가 너무 긴 파일 등",
        (false, true) => "over the limit, too long a path …",
        (false, false) => "too long a path …",
    }
}

// The date taken when there is one, else the date modified.
pub(crate) fn pick_date(taken: Option<[u16; 6]>, modified: [u16; 6]) -> [u16; 6] {
    taken.filter(|t| t[0] != 0).unwrap_or(modified)
}

// The date each (path, date taken, date modified) goes by: its own date taken, else that of the first photo listed
// that it pairs with (pair_keys, as Alt+Num* pairs them), else that of such a video, else its date modified. A video
// asks its photo before itself: a Live Photo's two clocks (local, UTC) could part it at midnight. From the names
// alone, so nothing more is read: an online-only file stays online.
pub(crate) fn pair_dates(files: &[(String, Option<[u16; 6]>, [u16; 6])]) -> Vec<[u16; 6]> {
    let own = |taken: Option<[u16; 6]>| taken.filter(|t| t[0] != 0);
    let video = |path: &str| shot_ext(path) && !photo_ext(path);
    let (mut photos, mut videos) = (HashMap::<String, [u16; 6]>::new(), HashMap::new());
    for (path, taken, _) in files {
        if let Some(t) = own(*taken) {
            let dates = if video(path) { &mut videos } else { &mut photos };
            for key in pair_keys(path) {
                dates.entry(key).or_insert(t);
            }
        }
    }
    let pair = |dates: &HashMap<String, [u16; 6]>, path: &str| pair_keys(path).iter().find_map(|k| dates.get(k).copied());
    let date = |(path, taken, modified): &(String, Option<[u16; 6]>, [u16; 6])| {
        let shot = match video(path) {
            true => pair(&photos, path).or(own(*taken)),
            false => own(*taken).or_else(|| pair(&photos, path)),
        };
        pick_date(shot.or_else(|| pair(&videos, path)), *modified)
    };
    files.iter().map(date).collect()
}

// Extensions whose date taken is worth asking for (camera JPEG / HEIF / PNG / TIFF and raw files).
pub(crate) fn photo_ext(path: &str) -> bool {
    const EXTS: [&str; 18] = ["jpg", "jpeg", "jpe", "heic", "heif", "png", "tif", "tiff", "webp", "dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf", "srw"];
    let name = path.rsplit('\\').next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(_, e)| EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

// What date_taken is asked of: those photos, and the videos that say when they were made (video_made).
pub(crate) fn shot_ext(path: &str) -> bool {
    let name = path.rsplit('\\').next().unwrap_or(path);
    photo_ext(path) || name.rsplit_once('.').is_some_and(|(_, e)| ["mp4", "m4v", "mov", "3gp"].iter().any(|x| x.eq_ignore_ascii_case(e)))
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
// level: org_level's. `undated` counts the files left alone: no readable date, no listed kind, or no folder of their name.
pub(crate) fn ask_text(ko: bool, files: usize, folders: &[String], undated: usize, level: usize) -> String {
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
    if let Some(&(_, by_size, _)) = level.checked_sub(ORG_PART).and_then(|k| PARTS.get(k)) {
        text.push_str(match ko {
            true => "\n\n이름순으로 담고, 짝 파일(영상과 자막, RAW와 JPG 등)은 같은 폴더에 넣습니다.",
            false => "\n\nFilled in name order; files that go together (a video and its subtitles, RAW and JPG) share a folder.",
        });
        if by_size {
            text.push_str(if ko { "\n용량은 파일 크기 합계 기준입니다." } else { "\nThe limit counts the files' own sizes added up." });
        }
        if undated > 0 {
            let why = part_left(ko, by_size);
            text.push_str(&match ko {
                true => format!("\n{why} {undated}개는 그대로 둡니다."),
                false => format!("\n{undated} file(s) stay where they are ({why})."),
            });
        }
        return text;
    }
    if level == ORG_NAME {
        text.push_str(match ko {
            true => "\n\n이름이 같은 파일은 한 폴더에 함께 넣습니다.",
            false => "\n\nFiles with the same name go into one folder together.",
        });
        if undated > 0 {
            text.push_str(&match ko {
                true => format!("\n확장명이 없거나, 같은 이름의 파일이 이미 있거나, 경로가 너무 긴 파일 등 {undated}개는 그대로 둡니다."),
                false => format!("\n{undated} file(s) stay where they are (no extension, a file already has the folder's name, too long a path …)."),
            });
        }
        return text;
    }
    if level == ORG_KIND {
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
        true => "\n\n사진·동영상과 그 짝 파일(이름이 같은 XMP·자막 등)은 찍은 날짜, 나머지는 수정한 날짜를 따릅니다.",
        false => "\n\nPhotos, videos and the files that go with them (same name: XMP, subtitles …) go by the date taken, other files by the date modified.",
    });
    if undated > 0 {
        text.push_str(&match ko {
            true => format!("\n날짜를 읽을 수 없는 파일 {undated}개는 그대로 둡니다."),
            false => format!("\n{undated} file(s) without a readable date stay where they are."),
        });
    }
    text
}

// Why match_folders leaves files where they are, a line each: no folder fits (or the path would be too long), or several do.
fn match_left(ko: bool, none: usize, many: usize) -> String {
    let mut text = String::new();
    if none > 0 {
        text.push_str(&match ko {
            true => format!("\n맞는 폴더가 없거나 경로가 너무 길어지는 파일 {none}개는 그대로 둡니다."),
            false => format!("\n{none} file(s) stay where they are: no folder fits, or the path would get too long."),
        });
    }
    if many > 0 {
        text.push_str(&match ko {
            true => format!("\n폴더 둘 이상에 맞는 파일 {many}개는 그대로 둡니다."),
            false => format!("\n{many} file(s) stay where they are: more than one folder fits."),
        });
    }
    text
}

// ORG_MATCH's question: the folders with how many files each gets (the first 10), then the first 5 files with theirs.
// `many` of the files without a folder fit several.
pub(crate) fn match_ask_text(ko: bool, items: &[(String, Option<String>)], many: usize) -> String {
    let (groups, left) = group_plan(items);
    let (k, n) = (items.len() - left.len(), groups.len());
    let mut text = match ko {
        true => format!("파일 {k}개를 이름에 맞는 기존 폴더 {n}개로 옮길까요?"),
        false => {
            let f = if k == 1 { "file" } else { "files" };
            let d = if n == 1 { "folder" } else { "folders" };
            format!("Move {k} {f} into {n} {d} already here, by name?")
        }
    };
    let mut list: Vec<String> = groups.iter().take(10).map(|(dir, files)| format!("{dir} ({}{})", files.len(), if ko { "개" } else { "" })).collect();
    if n > 10 {
        list.push("…".into());
    }
    text.push_str(&format!("\n\n{}\n", list.join(", ")));
    for (path, dir) in items.iter().filter_map(|(p, d)| Some((p, d.as_ref()?))).take(5) {
        text.push_str(&format!("\n{} → {dir}", base_name(path)));
    }
    if k > 5 {
        text.push_str("\n…");
    }
    if !left.is_empty() {
        text.push('\n');
        text.push_str(&match_left(ko, left.len() - many, many));
    }
    text
}

// Nothing to move by match_folders, and why.
pub(crate) fn match_none_text(ko: bool, none: usize, many: usize) -> String {
    let (head, rule) = match ko {
        true => (
            "선택한 파일 가운데 이름에 맞는 기존 폴더로 옮길 수 있는 것이 없습니다.",
            "이 폴더 바로 아래에 있는 폴더의 이름(두 글자 이상)이 파일 이름에 그대로 들어 있어야 합니다.",
        ),
        false => (
            "None of the selected files can go to an existing folder by name.",
            "The whole name (two characters or more) of a folder right here has to be in the file's name.",
        ),
    };
    format!("{head}\n{}\n\n{rule}", match_left(ko, none, many))
}

// The menu entry is live for a selection of files only (no folders), all in one file system folder.
pub(crate) fn org_ok(picked: &std::result::Result<Vec<String>, Pick>, no_dirs: bool, here: &str) -> bool {
    no_dirs && is_fs(here) && picked.as_ref().ok().and_then(|p| common_parent(p)).is_some_and(|d| is_fs(&d))
}

// "Sort the selected files into date, kind, name, count or size folders ▸ By year (2026) / By month (2026-11)
// / By day (2026-11-26) / By kind (Pictures, Documents, …) / By name (one folder per file name)
// / To an existing folder (whose name is in the file name) / 30 files each / …"
pub(crate) unsafe fn org_menu(menu: HMENU, ok: bool) {
    let Ok(sub) = CreatePopupMenu() else { return };
    let t = GetLocalTime();
    let today = [t.wYear, t.wMonth, t.wDay, 0, 0, 0];
    let hint = tr("Photos, videos and their pairs by date taken, others by date modified", "사진·동영상과 짝 파일은 찍은 날짜, 나머지는 수정한 날짜 기준");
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
    let name = tr("By &name  (one folder per file name)", "이름별(&N)  (파일 이름마다 폴더 하나)");
    _ = AppendMenuW(sub, MF_STRING, ID_ORG_NAME, &HSTRING::from(name));
    let existing = tr("To an existing &folder  (whose name is in the file name)", "이름에 맞는 기존 폴더로(&F)  (파일 이름에 폴더 이름이 든 것)");
    _ = AppendMenuW(sub, MF_STRING, ID_ORG_MATCH, &HSTRING::from(existing));
    _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
    for (k, part) in PARTS.iter().enumerate() {
        _ = AppendMenuW(sub, MF_STRING, ID_ORG_PART + k, &HSTRING::from(tr2(part.2)));
    }
    let busy = ORGANIZING.load(Ordering::SeqCst);
    let flags = if ok && !busy { MF_POPUP } else { MF_POPUP | MF_GRAYED };
    _ = AppendMenuW(menu, flags, sub.0 as usize, &HSTRING::from(tr2(M_ORG)));
}

// Picked from the ⇄ menu: the selection it counted, checked again; the dates are read on a worker thread.
// level: org_level's.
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
        ORG_NAME => tr("Sorting by name…", "이름별로 나누는 중…"),
        ORG_MATCH => tr("Looking for folders that fit…", "이름에 맞는 폴더 찾는 중…"),
        ORG_PART.. => tr("Splitting into folders…", "묶음으로 나누는 중…"),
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

const YES_BIN: (&str, &str) = ("&Yes, send to Recycle Bin", "휴지통으로 보내기(&Y)");
pub(crate) const YES_GONE: (&str, &str) = ("&Yes, delete for good", "영구 삭제(&Y)");

// Worker thread: dates (or kinds, names, sizes), one question, the folders, then the move.
unsafe fn organize_work(srcs: &[String], parent: &str, level: usize, ko: bool) {
    let warn = |text: String| {
        off_drop();
        _ = MessageBoxW(None, &HSTRING::from(text), w!("Grids"), MB_ICONWARNING | MB_SETFOREGROUND);
    };
    let mut items = Vec::with_capacity(srcs.len());
    // kind name → its folder, asked of the disk once per kind (a slow NAS, thousands of files)
    let mut folders = BTreeMap::<String, String>::new();
    // by name: from the names alone, so here too online-only files stay online
    let mut named = if level == ORG_NAME { name_buckets(srcs) } else { Vec::new() };
    // to existing folders: from the names alone too; `many` counts the files several folders fit
    let (mut matched, mut many) = (Vec::new(), 0);
    if level == ORG_MATCH {
        match match_dirs(Path::new(parent)) {
            Ok(dirs) => matched = match_folders(srcs, &dirs),
            Err(e) => return warn(format!("{}{e}", tr("Couldn't read this folder (nothing was moved): ", "이 폴더를 읽지 못했습니다 (아무것도 옮기지 않음): "))),
        }
    }
    // a file of the folder's name is in the way: that folder's files stay, the rest still move
    let mut blocked = HashMap::<String, bool>::new();
    // by count or size: the files that are there, their sizes from the metadata alone (online-only ones stay online)
    let part = level.checked_sub(ORG_PART).map(|k| PARTS[k]);
    let mut sized = Vec::new();
    // by date: the readable files and their places in items, whose folders wait until every date taken is known
    let (mut dated, mut places) = (Vec::new(), Vec::new());
    for (k, s) in srcs.iter().enumerate() {
        let Ok(m) = std::fs::metadata(s) else {
            items.push((s.clone(), None)); // gone or unreadable: left alone
            continue;
        };
        if m.is_dir() {
            _ = MessageBeep(MB_ICONWARNING); // became a folder since the menu: nothing is moved
            return;
        }
        if part.is_some() {
            sized.push((s.clone(), m.len()));
            continue;
        }
        if level == ORG_NAME {
            let dir = named[k].1.take().filter(|n| {
                !*blocked.entry(n.clone()).or_insert_with_key(|n| {
                    let p = Path::new(parent).join(n);
                    std::fs::symlink_metadata(&p).is_ok() && !p.is_dir()
                })
            });
            items.push((s.clone(), dir));
            continue;
        }
        if level == ORG_MATCH {
            many += usize::from(matches!(matched[k], Err(n) if n > 1));
            items.push((s.clone(), matched[k].clone().ok()));
            continue;
        }
        if level == ORG_KIND {
            // the name only: nothing is read from the file, so online-only cloud files stay online
            let kind = kind_bucket(s, ko).map(|k| {
                folders.entry(k).or_insert_with_key(|k| kind_folder(k, |n| Path::new(parent).join(n).is_dir())).clone()
            });
            items.push((s.clone(), kind));
            continue;
        }
        // online-only cloud files: the date taken would download the whole file
        let taken = (shot_ext(s) && !held_cloud_only(m.file_attributes())).then(|| date_taken(s)).flatten();
        dated.push((s.clone(), taken, local_date(m.last_write_time())));
        places.push(k);
        items.push((s.clone(), None));
    }
    for (k, date) in places.into_iter().zip(pair_dates(&dated)) {
        items[k].1 = bucket_name(date, level);
    }
    if let Some((cap, by_size, _)) = part {
        let there = std::fs::read_dir(parent).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned());
        items.extend(part_buckets(&sized, cap, by_size, next_part(there), ko));
    }
    let (mut groups, undated) = group_plan(&items);
    if part.is_some() && groups.len() == 1 && undated.is_empty() {
        save_note(tr("They fit in one folder: no need to split", "이미 한 묶음에 들어감: 나눌 필요 없음").to_string(), true);
        return;
    }
    if groups.is_empty() {
        warn(match level {
            ORG_KIND => tr(
                "None of the selected files is of a kind to sort (pictures, videos, music, documents, archives, programs).",
                "선택한 파일 가운데 정리할 종류(사진·동영상·음악·문서·압축·프로그램)에 드는 것이 없습니다.",
            ),
            ORG_NAME => tr(
                "None of the selected files can go into a folder of its name (no extension, a file already has the folder's name, too long a path …).",
                "선택한 파일 가운데 이름별 폴더로 옮길 수 있는 것이 없습니다 (확장명이 없거나, 같은 이름의 파일이 이미 있거나, 경로가 너무 긴 경우 등).",
            ),
            ORG_MATCH => return warn(match_none_text(ko, undated.len() - many, many)),
            ORG_PART.. => {
                let text = tr("None of the selected files can go into a numbered folder ({why}).", "선택한 파일 가운데 나눠 담을 수 있는 것이 없습니다 ({why}).");
                return warn(text.replace("{why}", part_left(ko, part.is_some_and(|p| p.1))));
            }
            _ => tr("None of the selected files has a readable date.", "선택한 파일 가운데 날짜를 읽을 수 있는 것이 없습니다."),
        }
        .to_string());
        return;
    }
    let names: Vec<String> = groups.iter().map(|(n, _)| n.clone()).collect();
    let files: usize = groups.iter().map(|(_, f)| f.len()).sum();
    let ask = match level {
        ORG_MATCH => match_ask_text(ko, &items, many),
        _ => ask_text(ko, files, &names, undated.len(), level),
    };
    if !ask_do(None, "Grids", &ask, tr("&Yes, move", "옮기기(&Y)"), tr2(NO_CANCEL), false, false) {
        return;
    }
    if level == ORG_MATCH {
        keep_there(parent, &mut groups);
    }
    // only the folders that aren't there yet (ORG_MATCH makes none); any failure: nothing is moved, the ones just made go again.
    // A numbered folder has to be new: one that turned up while the question was up is a failure too
    let mut made: Vec<PathBuf> = Vec::new();
    let remove_made = |made: &[PathBuf]| {
        for d in made {
            if std::fs::remove_dir(d).is_ok() {
                let wide = HSTRING::from(d.to_string_lossy().as_ref());
                SHChangeNotify(SHCNE_RMDIR, SHCNF_PATHW, Some(wide.as_ptr() as _), None);
            }
        }
    };
    for name in names.iter().filter(|_| level != ORG_MATCH) {
        let p = Path::new(parent).join(name);
        if part.is_none() && p.is_dir() {
            continue;
        }
        match std::fs::create_dir(&p) {
            Ok(()) => {
                let wide = HSTRING::from(p.to_string_lossy().as_ref());
                SHChangeNotify(SHCNE_MKDIR, SHCNF_PATHW, Some(wide.as_ptr() as _), None);
                made.push(p);
            }
            Err(_) if part.is_none() && p.is_dir() => {} // made meanwhile by someone else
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
        if !is_cancel(e.code()) {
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
    // what keep_there took out was asked about too: it counts as left
    let (mut moved, mut planned, mut into) = (0, files - groups.iter().map(|(_, f)| f.len()).sum::<usize>(), 0);
    for ((_, fs), was) in groups.iter().zip(&present) {
        let gone = fs.iter().zip(was).filter(|(f, w)| **w && gone_from(f)).count();
        planned += was.iter().filter(|w| **w).count();
        moved += gone;
        into += usize::from(gone > 0);
    }
    if moved < planned {
        off_drop();
    }
    // nothing moved after the failure box: no second word of it in the status bar
    if moved > 0 || !failed {
        save_note(org_done_text(ko, moved, planned, into, level), moved == 0);
    }
}

// The status bar's word once the move is over, from what really moved: "Moved 37 files into 3 date folders",
// "Moved 25 of 37 files into 3 date folders · 12 left where they were", "No files moved".
// folders: the folders that got at least one file.
pub(crate) fn org_done_text(ko: bool, moved: usize, planned: usize, folders: usize, level: usize) -> String {
    if moved == 0 {
        return if ko { "옮긴 파일 없음" } else { "No files moved" }.to_string();
    }
    let left = planned.saturating_sub(moved);
    let n = folders;
    let what = match (ko, level) {
        (true, ORG_KIND) => "종류별",
        (true, ORG_NAME) => "이름별",
        (true, ORG_MATCH) => "이름에 맞는",
        (true, ORG_PART..) => "묶음",
        (true, _) => "날짜별",
        (false, ORG_KIND) => "kind",
        (false, ORG_NAME) => "name",
        (false, ORG_MATCH) => "matching",
        (false, ORG_PART..) => "numbered",
        (false, _) => "date",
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
pub(crate) const EMPTY_DEPTH: usize = 256; // deeper than this: left alone
// both questions' word for a walk stopped at EMPTY_CAP or by a listing cut off midway
const CAP_NOTE: (&str, &str) = ("Over 200,000 items, or the drive dropped off: only part of this folder was checked.", "항목이 20만 개를 넘거나 드라이브 연결이 끊겨 이 폴더의 일부만 확인했습니다.");

// A folder entry's attributes say: leave it alone and count it as content.
// hidden 0x2, system 0x4, reparse point 0x400, offline 0x1000, recall on open 0x4_0000, recall on data access 0x40_0000
pub(crate) fn keep_dir(attr: u32) -> bool {
    attr & (0x2 | 0x4 | 0x400 | 0x1000 | 0x4_0000 | 0x40_0000) != 0
}

#[derive(Debug, Default)]
pub(crate) struct EmptyPlan {
    pub(crate) tops: Vec<(PathBuf, usize)>, // the outermost empty folders, each with how many empty folders it is (itself included)
    pub(crate) partial: bool,               // stopped at the cap, by `stop` or by a listing cut off: whatever wasn't seen to the end counts as not empty
}

impl EmptyPlan {
    pub(crate) fn total(&self) -> usize {
        self.tops.iter().map(|t| t.1).sum()
    }
}

// The empty folders under `root` (never `root` itself): a\b\c all empty is one entry, a, counted as 3.
// `stop` (junk_plan's and loose_names' too) gets the items seen so far, at each one; true ends the walk, and must stay true.
pub(crate) fn empty_plan(root: &Path, cap: usize, stop: &mut dyn FnMut(usize) -> bool) -> EmptyPlan {
    let (mut seen, mut partial) = (0, false);
    let (_, mut tops) = walk_empty(root, 0, cap, &mut seen, &mut partial, stop);
    tops.sort_by_key(|t| t.0.to_string_lossy().to_lowercase());
    EmptyPlan { tops, partial }
}

// (dir is empty, the empty folders found in it). An empty dir hands back its children; the caller takes dir instead.
fn walk_empty(dir: &Path, depth: usize, cap: usize, seen: &mut usize, partial: &mut bool, stop: &mut dyn FnMut(usize) -> bool) -> (bool, Vec<(PathBuf, usize)>) {
    let Ok(list) = std::fs::read_dir(dir) else { return (false, Vec::new()) };
    let (mut empty, mut tops) = (true, Vec::new());
    for e in list {
        *seen += 1;
        if *seen > cap || stop(*seen) {
            *partial = true;
        }
        if *partial {
            empty = false;
            break;
        }
        let Ok(e) = e else {
            (empty, *partial) = (false, true); // as until_err; a folder not seen to its end is never empty
            break;
        };
        // the listing's own attributes: a link is never followed to read them
        let Ok(attr) = e.metadata().map(|m| m.file_attributes()) else {
            empty = false;
            continue;
        };
        if attr & 0x10 == 0 || keep_dir(attr) || depth >= EMPTY_DEPTH {
            empty = false;
            continue;
        }
        let path = e.path();
        // a .git that lost its hidden bit (unzipped, copied out of WSL): its empty refs folders still hold the repository together
        if path.file_name().is_some_and(|n| n.eq_ignore_ascii_case(".git")) {
            empty = false;
            continue;
        }
        let (sub_empty, sub_tops) = walk_empty(&path, depth + 1, cap, seen, partial, stop);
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

// A folder keep_dir would walk into, by its own handle's attributes (symlink_metadata): 0x4_0000 is FILE_ATTRIBUTE_EA
// here, not RECALL_ON_OPEN as in a listing (held_cloud_only).
pub(crate) fn plain_dir(attr: u32) -> bool {
    attr & 0x10 != 0 && !keep_dir(attr & !0x4_0000)
}

// Checked again right before the delete: still a plain folder, and still empty all the way down.
fn still_empty(dir: &Path) -> bool {
    let plain = std::fs::symlink_metadata(dir).is_ok_and(|m| plain_dir(m.file_attributes()));
    let (mut seen, mut partial) = (0, false);
    plain && walk_empty(dir, 0, EMPTY_CAP, &mut seen, &mut partial, &mut |_| false).0 && !partial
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
        text.push('\n');
        text.push_str(if ko { CAP_NOTE.1 } else { CAP_NOTE.0 });
    }
    text
}

// "Remove empty folders in this folder…", "Remove junk files in this folder…" and "Join split-up letters …": live for a
// file system folder while no date sort / removal / joining runs. While one looks through its folder, its row stops it.
pub(crate) unsafe fn empty_menu(menu: HMENU, ok: bool) {
    let flags = if ok && !ORGANIZING.load(Ordering::SeqCst) { MF_STRING } else { MF_STRING | MF_GRAYED };
    for (id, label, stop) in [(ID_EMPTY, M_EMPTY, M_EMPTY_STOP), (ID_JUNK, M_JUNK, M_JUNK_STOP), (ID_COMPOSE, M_COMPOSE, M_COMPOSE_STOP)] {
        let (flags, label) = if LOOKING.load(Ordering::SeqCst) == id { (MF_STRING, stop) } else { (flags, label) };
        _ = AppendMenuW(menu, flags, id, &HSTRING::from(tr2(label)));
    }
}

// The status line while tidy looks: "Looking for empty folders · 12,345 checked · Ctrl+M, E stops it".
fn look_text(ko: bool, id: usize, seen: usize) -> String {
    let (what, key) = match id {
        ID_EMPTY => (("empty folders", "빈 폴더"), 'E'),
        ID_JUNK => (("junk files", "찌꺼기 파일"), '\\'),
        ID_EXTRA_TO => (("what the original no longer has", "원본에 없는 것"), '"'),
        ID_MOVED_TO => (("files moved in the original", "원본에서 옮긴 파일"), ')'),
        _ => (("split-up names", "풀어진 이름"), '0'),
    };
    let n = crate::preview::group_digits(seen as u64);
    match ko {
        true => format!("{} 찾는 중 · {n}개 확인 · Ctrl+M, {key}로 중지", what.1),
        false => format!("Looking for {} · {n} checked · Ctrl+M, {key} stops it", what.0),
    }
}

// The look is over: its row stops nothing from here on. True when it was stopped: what it found is only a part, so the
// caller asks nothing and changes nothing.
pub(crate) fn look_stopped(ko: bool) -> bool {
    LOOKING.store(0, Ordering::SeqCst);
    let stopped = TIDY_STOP.load(Ordering::SeqCst);
    if stopped {
        save_note(if ko { "찾기를 멈춤 · 바꾼 것 없음" } else { "Stopped looking · nothing changed" }.to_string(), false);
    }
    stopped
}

// Picked from the ⇄ menu: the folder the pane shows now, looked through on a worker thread.
pub(crate) unsafe fn remove_empty(src: usize) {
    tidy(src, ID_EMPTY, |r, ko, s| unsafe { empty_work(r, ko, s) });
}

// Runs `work` (the folder, Korean UI, its walk's `stop`) on a worker thread, one at a time with the date sort; picked
// again while it looks, stops it. Looking only reads, so it isn't Busy: `work` is, once the user said yes.
unsafe fn tidy(src: usize, id: usize, work: impl FnOnce(&Path, bool, &mut dyn FnMut(usize) -> bool) + Send + 'static) {
    if LOOKING.load(Ordering::SeqCst) == id {
        return TIDY_STOP.store(true, Ordering::SeqCst);
    }
    let root = app(|a| a.s.paths[src].clone());
    if !is_fs(&root) || ORGANIZING.swap(true, Ordering::SeqCst) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let done = OrganizingDone; // released when the worker ends, or right away if it can't start
    TIDY_STOP.store(false, Ordering::SeqCst);
    LOOKING.store(id, Ordering::SeqCst);
    let ko = KO.load(Ordering::Relaxed);
    set_note(look_text(ko, id, 0));
    let job = std::thread::Builder::new().spawn(move || {
        let _done = done;
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let mut shown = Instant::now();
        work(Path::new(&root), ko, &mut |seen| {
            // the status line at most once a second: each new note is read out by screen readers
            if shown.elapsed() >= Duration::from_secs(1) {
                shown = Instant::now();
                save_note(look_text(ko, id, seen), false);
            }
            TIDY_STOP.load(Ordering::SeqCst)
        });
        if com {
            CoUninitialize();
        }
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// Worker thread: the plan, one question (Cancel by default), each folder checked again, then one undoable delete.
unsafe fn empty_work(root: &Path, ko: bool, stop: &mut dyn FnMut(usize) -> bool) {
    let note = |text: String| *SAVED.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
    let none = || if ko { "빈 폴더 없음" } else { "No empty folders" }.to_string();
    let plan = empty_plan(root, EMPTY_CAP, stop);
    if look_stopped(ko) {
        return;
    }
    if plan.tops.is_empty() {
        note(none());
        return;
    }
    let names: Vec<String> = plan.tops.iter().map(|(p, _)| p.strip_prefix(root).unwrap_or(p).to_string_lossy().into_owned()).collect();
    let ask = empty_ask_text(ko, plan.total(), &names, plan.partial);
    if !ask_do(None, "Grids", &ask, tr2(YES_BIN), tr2(NO_CANCEL), false, false) {
        return;
    }
    let _busy = Busy::new();
    // anything that turned up meanwhile keeps its folder
    let tops: Vec<(PathBuf, usize)> = plan.tops.into_iter().filter(|(p, _)| still_empty(p)).collect();
    if tops.is_empty() {
        note(none());
        return;
    }
    let op = delete_all(tops.iter().map(|(p, _)| p.as_path()));
    let aborted = op.as_ref().map_or(true, |op| op.GetAnyOperationsAborted().map_or(true, |b| b.as_bool()));
    if aborted {
        off_drop(); // before the box below: it may stand unanswered
    }
    if let Err(e) = &op {
        if !is_cancel(e.code()) {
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

// One shell delete for every path: one progress window, one undo record. A path the shell can't name
// (too long a path …) is left out, not the whole lot. Windows still warns before anything is deleted for good.
pub(crate) unsafe fn delete_all<'a>(paths: impl Iterator<Item = &'a Path>) -> Result<IFileOperation> {
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
    op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOFX_RECYCLEONDELETE | FOFX_ADDUNDORECORD)?;
    let mut any = false;
    for p in paths {
        let item: Result<IShellItem> = SHCreateItemFromParsingName(&HSTRING::from(p.as_os_str()), None);
        let Ok(item) = item else { continue };
        any |= op.DeleteItem(&item, None).is_ok();
    }
    if !any {
        return Err(Error::from(E_FAIL));
    }
    op.PerformOperations()?;
    Ok(op)
}

// ---------- ⇄ menu: junk files under this folder, to the Recycle Bin ----------
// What a Mac, Windows and Office leave behind, and nothing else: .DS_Store, AppleDouble ._ files, Thumbs.db and
// Office's ~$ lock files. Never desktop.ini (a folder's icon and name). Walked as remove_empty walks (keep_dir's
// folders and .git are not entered); online-only files are passed over, as looking inside would download them.

pub(crate) const ID_JUNK: usize = 1189; // ⇄ menu (1188 is the view menu's ID_FAV_QUICK)

// The kinds by index (junk_kind), as the question lists them.
const JUNK_KINDS: [(&str, &str); 4] = [
    (".DS_Store (Mac folder view)", ".DS_Store (맥 폴더 보기 설정)"),
    ("._ files (Mac extras)", "._ 파일 (맥이 함께 남긴 정보)"),
    ("Thumbs.db (Windows thumbnails)", "Thumbs.db (윈도 미리 보기 그림)"),
    ("~$ files (Office locks)", "~$ 파일 (오피스 임시 잠금 파일)"),
];

#[derive(Debug, PartialEq)]
pub(crate) struct JunkFile {
    pub(crate) path: PathBuf,
    pub(crate) size: u64,
    pub(crate) kind: usize, // JUNK_KINDS
}

#[derive(Debug, Default)]
pub(crate) struct JunkPlan {
    pub(crate) files: Vec<JunkFile>,
    pub(crate) partial: bool, // stopped at the cap or by `stop`, or a listing was cut off midway
}

// The JUNK_KINDS entry a file is, None for the user's own. `apple`: starts with AppleDouble's mark (asked only for a
// small ._ file). A Mac's plain ._ file is 4096 bytes; a bigger one holds real content (a clipping, an old font).
pub(crate) fn junk_kind(name: &str, size: u64, apple: impl FnOnce() -> bool) -> Option<usize> {
    const OFFICE: [&str; 16] = ["doc", "docx", "docm", "dot", "dotx", "dotm", "xls", "xlsx", "xlsm", "xlsb", "xltx", "ppt", "pptx", "pptm", "ppsx", "rtf"];
    let is = |n: &str| name.eq_ignore_ascii_case(n);
    if name == ".DS_Store" {
        Some(0)
    } else if name.starts_with("._") {
        (size <= 4096 && apple()).then_some(1)
    } else if is("Thumbs.db") || is("ehthumbs.db") || is("ehthumbs_vista.db") {
        Some(2)
    } else {
        let ext = name.strip_prefix("~$").and_then(|n| n.rsplit_once('.'))?.1;
        (size <= 1024 && OFFICE.iter().any(|x| x.eq_ignore_ascii_case(ext))).then_some(3)
    }
}

fn apple_double(f: &mut std::fs::File) -> bool {
    let mut head = [0u8; 4];
    f.read_exact(&mut head).is_ok() && head == [0x00, 0x05, 0x16, 0x07]
}

pub(crate) fn junk_plan(root: &Path, cap: usize, stop: &mut dyn FnMut(usize) -> bool) -> JunkPlan {
    let mut plan = JunkPlan::default();
    let (mut seen, mut cut, mut todo) = (0, false, vec![(root.to_path_buf(), 0)]);
    'walk: while let Some((dir, depth)) = todo.pop() {
        let Ok(list) = std::fs::read_dir(&dir) else { continue };
        for e in until_err(list, &mut cut) {
            seen += 1;
            if seen > cap || stop(seen) {
                plan.partial = true;
                break 'walk;
            }
            // the listing's own attributes: a link is never followed to read them
            let (Ok(m), Ok(kind)) = (e.metadata(), e.file_type()) else { continue };
            let (attr, path, name) = (m.file_attributes(), e.path(), e.file_name());
            if attr & 0x10 != 0 {
                if !keep_dir(attr) && depth < EMPTY_DEPTH && !name.eq_ignore_ascii_case(".git") {
                    todo.push((path, depth + 1));
                }
                continue;
            }
            // is_file: no symbolic link, but a synced cloud file (a reparse point too) counts
            if !kind.is_file() || cloud_only(attr) {
                continue;
            }
            let apple = || std::fs::File::open(&path).is_ok_and(|mut f| apple_double(&mut f));
            if let Some(kind) = junk_kind(&name.to_string_lossy(), m.len(), apple) {
                plan.files.push(JunkFile { path, size: m.len(), kind });
            }
        }
    }
    plan.partial |= cut;
    plan.files.sort_by_key(|f| f.path.to_string_lossy().to_lowercase());
    plan
}

// Checked again right before the delete: the same size and kind, and open nowhere (share_mode 0), so the ~$ file of a
// document being edited and a Thumbs.db Explorer holds stay.
fn still_junk(f: &JunkFile) -> bool {
    // its own handle, so held_cloud_only; asked before the file is opened
    let here = std::fs::symlink_metadata(&f.path).is_ok_and(|m| m.is_file() && !held_cloud_only(m.file_attributes()));
    let open = || std::fs::OpenOptions::new().read(true).share_mode(0).open(&f.path).ok();
    let Some(mut h) = here.then(open).flatten() else { return false };
    let name = f.path.file_name().unwrap_or_default().to_string_lossy();
    h.metadata().is_ok_and(|m| m.len() == f.size) && junk_kind(&name, f.size, || apple_double(&mut h)) == Some(f.kind)
}

// USB sticks, cards and network folders have no Recycle Bin: what is deleted there is gone.
fn no_bin(path: &str) -> bool {
    remote_path(path) || path.get(1..3) == Some(":\\") && unsafe { GetDriveTypeW(&HSTRING::from(&path[..3])) } == 2 // DRIVE_REMOVABLE
}

// The line about it under the question, its line break first.
fn bin_note(ko: bool, no_bin: bool) -> &'static str {
    match (ko, no_bin) {
        (true, true) => "\n이 드라이브에는 휴지통이 없습니다.",
        (false, true) => "\nThis drive has no Recycle Bin.",
        (true, false) => "\n휴지통이 없는 드라이브면 Windows가 영구 삭제하기 전에 경고합니다.",
        (false, false) => "\nOn a drive with no Recycle Bin, Windows warns before deleting for good.",
    }
}

// "Send 37 junk files (1.2 MB) to the Recycle Bin?", how many of each kind, the first 4 by path.
pub(crate) fn junk_ask_text(ko: bool, plan: &JunkPlan, root: &Path, no_bin: bool) -> String {
    let n = plan.files.len();
    let size = human(plan.files.iter().map(|f| f.size).sum());
    let s = if n == 1 { "" } else { "s" };
    let mut text = match (ko, no_bin) {
        (true, true) => format!("찌꺼기 파일 {n}개({size})를 영구 삭제합니다(되돌릴 수 없음). 계속할까요?"),
        (true, false) => format!("찌꺼기 파일 {n}개({size})를 휴지통으로 보낼까요?"),
        (false, true) => format!("Delete {n} junk file{s} ({size}) for good? This can't be undone."),
        (false, false) => format!("Send {n} junk file{s} ({size}) to the Recycle Bin?"),
    };
    text.push('\n');
    let count = |k: usize| plan.files.iter().filter(|f| f.kind == k).count();
    for (k, label) in JUNK_KINDS.iter().enumerate().filter(|(k, _)| count(*k) > 0) {
        text.push_str(&match ko {
            true => format!("\n{}: {}개", label.1, count(k)),
            false => format!("\n{}: {}", label.0, count(k)),
        });
    }
    text.push('\n');
    for f in plan.files.iter().take(4) {
        text.push_str(&format!("\n{}", f.path.strip_prefix(root).unwrap_or(&f.path).display()));
    }
    text.push_str(if n > 4 { "\n…\n" } else { "\n" });
    if count(0) + count(1) > 0 {
        text.push_str(if ko { "\n맥에서 붙인 태그·메모가 사라집니다." } else { "\nTags and comments added on a Mac are lost." });
    }
    text.push_str(bin_note(ko, no_bin));
    if plan.partial {
        text.push('\n');
        text.push_str(if ko { CAP_NOTE.1 } else { CAP_NOTE.0 });
    }
    text
}

// The status bar's word, from what is really gone; left: found but still there (in use, changed, cancelled).
pub(crate) fn junk_done_text(ko: bool, gone: usize, bytes: u64, left: usize) -> String {
    let size = human(bytes);
    let mut text = match (gone, ko) {
        (0, true) => "지운 찌꺼기 파일 없음".to_string(),
        (0, false) => "No junk files removed".to_string(),
        (n, true) => format!("찌꺼기 파일 {n}개({size})를 지움 (휴지통으로 갔으면 Ctrl+Z로 되돌리기)"),
        (1, false) => format!("Removed 1 junk file ({size}) (Ctrl+Z brings it back from the Recycle Bin)"),
        (n, false) => format!("Removed {n} junk files ({size}) (Ctrl+Z brings them back from the Recycle Bin)"),
    };
    if left > 0 {
        text += &if ko { format!(" · {left}개는 남음 (사용 중 등)") } else { format!(" · {left} left (in use, say)") };
    }
    if gone > 0 {
        text += if ko { " · 남은 빈 폴더는 ⇄ 메뉴 E로" } else { " · folders left empty: ⇄ menu, E" };
    }
    text
}

// Picked from the ⇄ menu: the folder the pane shows now, looked through on a worker thread.
pub(crate) unsafe fn remove_junk(src: usize) {
    tidy(src, ID_JUNK, |r, ko, s| unsafe { junk_work(r, ko, s) });
}

// Worker thread: the plan, one question (Cancel by default), each file checked again, then one undoable delete.
unsafe fn junk_work(root: &Path, ko: bool, stop: &mut dyn FnMut(usize) -> bool) {
    let plan = junk_plan(root, EMPTY_CAP, stop);
    if look_stopped(ko) {
        return;
    }
    if plan.files.is_empty() {
        let none = if ko { "찌꺼기 파일 없음" } else { "No junk files" };
        let cap = if ko { CAP_NOTE.1 } else { CAP_NOTE.0 };
        save_note(if plan.partial { format!("{none} · {cap}") } else { none.to_string() }, false);
        return;
    }
    let no_bin = no_bin(&root.to_string_lossy());
    let ask = junk_ask_text(ko, &plan, root, no_bin);
    if !ask_do(None, "Grids", &ask, tr2(if no_bin { YES_GONE } else { YES_BIN }), tr2(NO_CANCEL), no_bin, false) {
        return;
    }
    let _busy = Busy::new();
    let found = plan.files.len();
    let files: Vec<JunkFile> = plan.files.into_iter().filter(still_junk).collect();
    let paths: Vec<&Path> = files.iter().map(|f| f.path.as_path()).collect();
    let Some((gone, failed)) = delete_found(root, &paths, found) else { return };
    let gone: Vec<&JunkFile> = files.iter().zip(gone).filter(|(_, gone)| *gone).map(|(f, _)| f).collect();
    if !gone.is_empty() || !failed {
        save_note(junk_done_text(ko, gone.len(), gone.iter().map(|f| f.size).sum(), found - gone.len()), gone.is_empty());
    }
}

// Nothing by that name; false where it can't be told.
pub(crate) fn not_there(p: &Path) -> bool {
    matches!(std::fs::symlink_metadata(p), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

// Junk files' and extra_work's delete of `paths` under `root`, out of `found` asked about: which are really gone, and
// whether it failed (said in a box of its own). None: `root` can't be read any more, so nothing can be counted.
unsafe fn delete_found(root: &Path, paths: &[&Path], found: usize) -> Option<(Vec<bool>, bool)> {
    let mut failed = false;
    if !paths.is_empty() {
        if let Err(e) = delete_all(paths.iter().copied()) {
            off_drop();
            if !is_cancel(e.code()) {
                failed = true;
                let warn = format!("{}{}", tr("Removing failed: ", "지우지 못했습니다: "), e.message());
                _ = MessageBoxW(None, &HSTRING::from(warn), w!("Grids"), MB_ICONWARNING | MB_SETFOREGROUND);
            }
        }
    }
    // a drive that dropped off makes every file look gone: nothing is counted then
    std::fs::read_dir(root).ok()?;
    // counted whether or not something was skipped or cancelled: the rest is gone all the same
    let gone: Vec<bool> = paths.iter().map(|p| not_there(p)).collect();
    if gone.iter().filter(|g| **g).count() < found {
        off_drop();
    }
    Some((gone, failed))
}

// ---------- ⇄ menu: what this folder (a backup) still has and another pane's (the original) no longer does ----------
// The half of FreeFileSync's mirror and robocopy /PURGE that "Copy only new and changed files" leaves out: nothing is
// copied here, only what was deleted, renamed or moved in the original goes, after one question. In doubt it stays: a
// branch not read to its end on either side, anything hidden, system, a link or online-only, a folder holding such.

pub(crate) const ID_EXTRA_TO: usize = 841; // ⇄ menu: + pane index (841–856; 840 is ID_KEEP_CHOOSE, 901 ID_SKEL_TO)

pub(crate) fn is_extra_pick(p: usize) -> bool {
    (ID_EXTRA_TO..ID_EXTRA_TO + MAXP).contains(&p)
}

// Something only the backup has; a folder is one, with all in it. Alike in every field at two looks: unchanged.
#[derive(Debug, PartialEq, Eq, Hash)]
pub(crate) struct Extra {
    pub(crate) path: PathBuf,
    pub(crate) dir: bool,
    pub(crate) files: usize,
    pub(crate) dirs: usize, // in it
    pub(crate) size: u64,
    pub(crate) stamp: u64, // the files' dates modified, added up
}

#[derive(Debug, Default)]
pub(crate) struct ExtraPlan {
    pub(crate) items: Vec<Extra>,
    pub(crate) both: usize,   // files on both sides
    pub(crate) new: usize,    // in the original only: not backed up yet
    pub(crate) kept: usize,   // left: a link or online-only, or a folder holding such or something hidden
    pub(crate) unread: usize, // folders not read to their end: left with all in them
    pub(crate) apart: bool,   // no name at the top matches: surely the wrong pane. No items then
    pub(crate) cut: bool,     // past the cap or stopped. No items then
}

pub(crate) struct ExtraEntry {
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    pub(crate) dir: bool,
    hidden: bool, // or system
    link: bool,
    pub(crate) stays: bool, // never removed nor entered
    pub(crate) size: u64,
    pub(crate) time: u64,
}

// Also moved.rs' walk.
pub(crate) struct ExtraWalk<'a> {
    pub(crate) cap: usize, // for the backup's items
    pub(crate) stop: &'a mut dyn FnMut(usize) -> bool,
    pub(crate) seen: usize, // on both sides
    pub(crate) held: usize, // in the backup
    pub(crate) cut: bool,
}

impl ExtraWalk<'_> {
    // All a folder holds, from the disk: a pane may filter or hide some. None: not read to its end.
    pub(crate) fn list(&mut self, dir: &Path, backup: bool) -> Option<Vec<ExtraEntry>> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir).ok()? {
            self.seen += 1;
            self.held += usize::from(backup);
            self.cut |= self.held > self.cap || (self.stop)(self.seen);
            if self.cut {
                return None;
            }
            let e = e.ok()?;
            let (m, kind) = (e.metadata().ok()?, e.file_type().ok()?); // the listing's own: no link is followed
            let (attr, name) = (m.file_attributes(), e.file_name().to_string_lossy().into_owned());
            let (dir, hidden) = (attr & 0x10 != 0, attr & (0x2 | 0x4) != 0);
            let held = if dir { keep_dir(attr) || name.eq_ignore_ascii_case(".git") } else { hidden || !kind.is_file() || cloud_only(attr) };
            // the shell takes "a." (made on a NAS) for "a": another file would go
            let stays = held || name.ends_with(['.', ' ']);
            out.push(ExtraEntry { name, path: e.path(), dir, hidden, link: kind.is_symlink(), stays, size: m.len(), time: m.last_write_time() });
        }
        Some(out)
    }

    // All that is in the folder `x`, added to it. Some(false): something there stays, so the folder does; None: not all read.
    fn add_up(&mut self, x: &mut Extra) -> Option<bool> {
        let mut todo = vec![x.path.clone()];
        while let Some(dir) = todo.pop() {
            for e in self.list(&dir, true)? {
                if e.stays {
                    return Some(false);
                }
                if e.dir {
                    x.dirs += 1;
                    todo.push(e.path);
                } else {
                    x.files += 1;
                    x.size += e.size;
                    x.stamp = x.stamp.wrapping_add(e.time);
                }
            }
        }
        Some(true)
    }
}

pub(crate) fn extra_names(v: &[ExtraEntry]) -> Vec<(&str, Option<bool>)> {
    v.iter().map(|e| (e.name.as_str(), Some(e.dir))).collect()
}

// At the top: the backup holds something, and none of its names matches. Hidden ones prove nothing: every drive has a
// System Volume Information.
pub(crate) fn wrong_pane(ours: &[ExtraEntry], theirs: &[ExtraEntry], pairs: &[Option<usize>]) -> bool {
    let alike = ours.iter().zip(pairs).any(|(e, p)| !e.stays && p.is_some_and(|j| theirs[j].dir == e.dir));
    !alike && ours.iter().any(|e| !e.stays)
}

// What is under `root` but not at the same place under `orig`, the names matched by pair_names.
pub(crate) fn extra_plan(root: &Path, orig: &Path, cap: usize, stop: &mut dyn FnMut(usize) -> bool) -> ExtraPlan {
    let mut plan = ExtraPlan::default();
    let mut w = ExtraWalk { cap, stop, seen: 0, held: 0, cut: false };
    let mut todo = vec![(root.to_path_buf(), orig.to_path_buf())];
    while let Some((here, there)) = todo.pop() {
        let ours = w.list(&here, true);
        let theirs = if ours.is_some() { w.list(&there, false) } else { None };
        if w.cut {
            break;
        }
        let (Some(ours), Some(theirs)) = (ours, theirs) else {
            plan.unread += 1;
            continue;
        };
        let pairs = pair_names(&extra_names(&ours), &extra_names(&theirs));
        if here == root && wrong_pane(&ours, &theirs, &pairs) {
            plan.apart = true;
            break;
        }
        // a file and a folder by one name, or two names a Mac only stored apart: no pair, but not missing either
        let known: std::collections::HashSet<String> = theirs.iter().map(|t| find_key(&t.name)).collect();
        let mut paired = vec![false; theirs.len()];
        for (e, pair) in ours.into_iter().zip(pairs) {
            if let Some(j) = pair {
                let t = &theirs[j];
                paired[j] = true;
                match (e.dir, t.dir) {
                    (true, true) if !e.stays && !t.stays => todo.push((e.path, t.path.clone())),
                    (true, true) => plan.kept += usize::from(!e.hidden && !t.hidden),
                    (false, false) => plan.both += 1,
                    _ => {}
                }
            } else if e.stays {
                plan.kept += usize::from(!e.hidden);
            } else if !known.contains(&find_key(&e.name)) {
                let (files, size, stamp) = if e.dir { (0, 0, 0) } else { (1, e.size, e.time) };
                let mut x = Extra { path: e.path, dir: e.dir, files, dirs: 0, size, stamp };
                match if x.dir { w.add_up(&mut x) } else { Some(true) } {
                    Some(true) => plan.items.push(x),
                    Some(false) => plan.kept += 1,
                    None => plan.unread += 1,
                }
            }
        }
        plan.new += theirs.iter().zip(&paired).filter(|(t, paired)| !**paired && !t.hidden && !t.link).count();
    }
    plan.cut = w.cut;
    if plan.cut {
        plan.items.clear();
    }
    plan.items.sort_by_key(|x| x.path.to_string_lossy().to_lowercase());
    plan
}

// Neither folder is the other or inside it, by their real places (through a junction, a subst or a mapped drive two
// paths can be one). False too when a place can't be told.
// shortcut: this PC's own share (\\thispc\x) isn't seen to be its local folder, compare file ids if that ever matters
pub(crate) fn far_apart(a: &Path, b: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).ok().map(|c| PathBuf::from(c.to_string_lossy().to_lowercase()));
    matches!((real(a), real(b)), (Some(a), Some(b)) if !a.starts_with(&b) && !b.starts_with(&a))
}

// What was left and why, a line each.
fn extra_left(ko: bool, plan: &ExtraPlan) -> Vec<String> {
    let lines = [
        (plan.kept, "{n} kept: hidden, link or online-only, or folders holding such", "숨김·링크·온라인 전용이거나 그런 것이 든 {n}개는 그대로 둠"),
        (plan.unread, "{n} kept: folders that couldn't be read to the end", "끝까지 읽지 못한 폴더 {n}개는 그대로 둠"),
    ];
    lines.iter().filter(|l| l.0 > 0).map(|l| if ko { l.2 } else { l.1 }.replace("{n}", &l.0.to_string())).collect()
}

// What the original has and the backup lacks: a file renamed there is here only under its old name.
fn extra_new(ko: bool, plan: &ExtraPlan) -> Option<String> {
    (plan.new > 0).then(|| match ko {
        true => format!("아직 백업 안 된 항목 {}개: 먼저 '새 파일·바뀐 파일만 복사'를 하세요", plan.new),
        false => format!("Not backed up yet: {}. Run \"Copy only new and changed files\" first", plan.new),
    })
}

// The status bar's word when there is nothing to ask about, and whether it warns.
pub(crate) fn extra_none_text(ko: bool, plan: &ExtraPlan) -> (String, bool) {
    if plan.cut || plan.apart {
        let why = match (plan.cut, ko) {
            (true, true) => "이 폴더의 항목이 20만 개를 넘어 아무것도 지우지 않음",
            (true, false) => "Over 200,000 items in this folder: nothing removed",
            (false, true) => "두 폴더가 서로 다른 내용으로 보임: 아무것도 지우지 않음",
            (false, false) => "The two folders look unrelated: nothing removed",
        };
        return (why.to_string(), true);
    }
    let none = if ko { "원본에 없는 항목 없음" } else { "Nothing here that the original lacks" };
    let all: Vec<String> = std::iter::once(none.to_string()).chain(extra_new(ko, plan)).chain(extra_left(ko, plan)).collect();
    (all.join(" · "), plan.unread > 0)
}

// "Send 12 items the original no longer has (340.0 MB) to the Recycle Bin?", both folders, the first 6, what to know.
pub(crate) fn extra_ask_text(ko: bool, plan: &ExtraPlan, root: &Path, orig: &Path, no_bin: bool) -> String {
    let n = plan.items.len();
    let size = human(plan.items.iter().map(|x| x.size).sum());
    let s = if n == 1 { "" } else { "s" };
    let mut text = match (ko, no_bin) {
        (true, true) => format!("원본에 없는 항목 {n}개({size})를 영구 삭제합니다(되돌릴 수 없음). 계속할까요?"),
        (true, false) => format!("원본에 없는 항목 {n}개({size})를 휴지통으로 보낼까요?"),
        (false, true) => format!("Delete {n} item{s} the original no longer has ({size}) for good? This can't be undone."),
        (false, false) => format!("Send {n} item{s} the original no longer has ({size}) to the Recycle Bin?"),
    };
    let both = crate::preview::group_digits(plan.both as u64);
    text += &match ko {
        true => format!("\n\n지울 폴더: {}\n원본 폴더: {}\n양쪽에 다 있는 파일: {both}개\n", root.display(), orig.display()),
        false => format!("\n\nRemove from: {}\nOriginal: {}\nFiles on both sides: {both}\n", root.display(), orig.display()),
    };
    for x in plan.items.iter().take(6) {
        text += &format!("\n{}", x.path.strip_prefix(root).unwrap_or(&x.path).display());
        if x.dir {
            text += &if ko { format!("\\ (파일 {}개)", x.files) } else { format!("\\ (files: {})", x.files) };
        }
    }
    text += if n > 6 { "\n…\n" } else { "\n" };
    for line in extra_new(ko, plan).into_iter().chain(extra_left(ko, plan)) {
        text += &format!("\n{line}");
    }
    text + bin_note(ko, no_bin)
}

// The status bar's word, from what is really gone; left: asked about but still there.
pub(crate) fn extra_done_text(ko: bool, gone: usize, bytes: u64, left: usize, plan: &ExtraPlan) -> String {
    let size = human(bytes);
    let mut text = match (gone, ko) {
        (0, true) => "지운 항목 없음".to_string(),
        (0, false) => "Nothing removed".to_string(),
        (n, true) => format!("원본에 없는 항목 {n}개({size})를 지움"),
        (1, false) => format!("Removed 1 item the original no longer has ({size})"),
        (n, false) => format!("Removed {n} items the original no longer has ({size})"),
    };
    if left > 0 {
        text += &if ko { format!(" · {left}개는 남음") } else { format!(" · {left} left") };
    }
    for line in extra_left(ko, plan) {
        text += &format!(" · {line}");
    }
    text
}

// The ⇄ menu's submenus of this and of moved.rs: this pane is the backup, the one picked the original. While one looks,
// a row that stops it.
pub(crate) unsafe fn extra_menu(menu: HMENU, src: usize, others: &[(usize, HSTRING, String)]) {
    for (base, label, stop) in [(ID_EXTRA_TO, M_EXTRA, M_EXTRA_STOP), (ID_MOVED_TO, M_MOVED, M_MOVED_STOP)] {
        if LOOKING.load(Ordering::SeqCst) == base {
            _ = AppendMenuW(menu, MF_STRING, base + src, &HSTRING::from(tr2(stop)));
        } else {
            diff_submenu(menu, src, base, label, others, !ORGANIZING.load(Ordering::SeqCst));
        }
    }
}

// Picked in one of them: only the folder the menu showed for that pane.
pub(crate) unsafe fn extra_pick(src: usize, p: usize, others: &[(usize, HSTRING, String)]) {
    let base = if is_moved_pick(p) { ID_MOVED_TO } else { ID_EXTRA_TO };
    let k = p - base;
    // first of all: the Stop row has the number of the pane it is picked in, not of an original
    if LOOKING.load(Ordering::SeqCst) == base {
        return TIDY_STOP.store(true, Ordering::SeqCst);
    }
    let now = app(|a| (src < a.s.panes() && k < a.s.panes()).then(|| (a.s.paths[src].clone(), a.s.paths[k].clone())));
    match (now, others.iter().find(|(i, ..)| *i == k)) {
        (Some((here, there)), Some((_, _, shown))) if *shown == there && diff_ok(&here, &there) => {
            let work = if base == ID_MOVED_TO { moved_work } else { extra_work };
            tidy(src, base, move |r, ko, s| unsafe { work(r, Path::new(&there), ko, s) })
        }
        _ => _ = MessageBeep(MB_ICONWARNING),
    }
}

// Worker thread: the plan, one question (Cancel by default), the plan once more, then one undoable delete.
unsafe fn extra_work(root: &Path, orig: &Path, ko: bool, stop: &mut dyn FnMut(usize) -> bool) {
    if !far_apart(root, orig) {
        let why = if ko { "두 폴더가 같거나 한쪽이 다른 쪽 안에 있음(또는 확인할 수 없음): 아무것도 지우지 않음" } else { "One folder is the other or inside it, or it can't be told: nothing removed" };
        return save_note(why.to_string(), true);
    }
    let plan = extra_plan(root, orig, EMPTY_CAP, stop);
    if look_stopped(ko) {
        return;
    }
    if plan.items.is_empty() {
        let (text, warn) = extra_none_text(ko, &plan);
        return save_note(text, warn);
    }
    let no_bin = no_bin(&root.to_string_lossy());
    let most = plan.items.iter().map(|x| x.files).sum::<usize>() > plan.both; // more goes than stays
    let ask = extra_ask_text(ko, &plan, root, orig, no_bin);
    if !ask_do(None, "Grids", &ask, tr2(if no_bin { YES_GONE } else { YES_BIN }), tr2(NO_CANCEL), no_bin || most, false) {
        return;
    }
    let _busy = Busy::new();
    save_note(if ko { "지우기 전에 두 폴더를 다시 확인하는 중" } else { "Checking both folders again before removing" }.to_string(), false);
    // only what both looks found alike: not what is back in the original, was changed here or can't be read any more
    let again = extra_plan(root, orig, EMPTY_CAP, &mut |_| TIDY_STOP.load(Ordering::SeqCst));
    if look_stopped(ko) {
        return; // Grids was closed meanwhile: it doesn't wait for the walk, and nothing is removed
    }
    let found = plan.items.len();
    let same: std::collections::HashSet<&Extra> = again.items.iter().collect();
    let items: Vec<&Extra> = plan.items.iter().filter(|x| same.contains(x)).collect();
    let paths: Vec<&Path> = items.iter().map(|x| x.path.as_path()).collect();
    let Some((gone, failed)) = delete_found(root, &paths, found) else { return };
    let gone: Vec<&Extra> = items.into_iter().zip(gone).filter(|(_, gone)| *gone).map(|(x, _)| x).collect();
    if !gone.is_empty() || !failed {
        save_note(extra_done_text(ko, gone.len(), gone.iter().map(|x| x.size).sum(), found - gone.len(), &plan), gone.is_empty());
    }
}

// ---------- ⇄ menu: names from a Mac whose letters are stored apart (NFD), joined (NFC) ----------
// A Mac's ZIP, USB stick or share brings 한 as ㅎ+ㅏ+ㄴ and é as e+´: Windows takes that for another name than the
// joined one. As the macOS NFD→NFC tools and Linux' convmv --nfc, in the pane's folder and every subfolder. Walked as
// remove_empty walks; hidden or system files and links stay too. Never over another file, and no Ctrl+Z.

pub(crate) const ID_COMPOSE: usize = 1190; // ⇄ menu (1189 is ID_JUNK)

// `s` in Unicode's composed form (NFC); None when Windows can't say.
fn nfc(s: &str) -> Option<String> {
    let src: Vec<u16> = s.encode_utf16().collect();
    let mut buf = vec![0u16; src.len() * 3]; // the most NFC can grow
    let n = unsafe { NormalizeString(NormalizationC, &src, Some(&mut buf)) };
    String::from_utf16(buf.get(..usize::try_from(n).ok().filter(|&n| n > 0)?)?).ok()
}

// The name with its split-up letters joined, None when there is nothing to join. Only combining marks and Hangul jamo
// with the one character before them go through NFC: over the whole name it would swap other characters too (a
// compatibility hanja, the Kelvin sign), so one of those right before the run is left out of it as well.
pub(crate) fn composed(name: &str) -> Option<String> {
    let loose = |c: char| matches!(c, '\u{300}'..='\u{36F}' | '\u{3099}' | '\u{309A}' | '\u{1100}'..='\u{11FF}');
    if !name.contains(loose) {
        return None;
    }
    let (mut out, mut rest) = (String::new(), name);
    while let Some(c) = rest.chars().next() {
        let (head, tail) = rest.split_at(c.len_utf8());
        let run = tail.len() - tail.trim_start_matches(loose).len();
        if run == 0 {
            out.push(c);
        } else if nfc(head)? == head {
            out.push_str(&nfc(&rest[..head.len() + run])?);
        } else {
            out.push(c);
            out.push_str(&nfc(&tail[..run])?);
        }
        rest = &tail[run..];
    }
    (out != name).then_some(out)
}

// loose_names stopped at EMPTY_CAP or EMPTY_DEPTH
const LOOSE_NOTE: (&str, &str) = (
    "Only part of this folder was checked: over 200,000 items, or folders too deep.",
    "항목이 20만 개를 넘거나 폴더가 너무 깊어 이 폴더의 일부만 확인했습니다.",
);

#[derive(Debug)]
pub(crate) struct LooseName {
    pub(crate) path: PathBuf,
    pub(crate) to: String, // the joined name
    pub(crate) dir: bool,
}

// The names to join under `dir` (never its own) into `out`; true when not all was seen (LOOSE_NOTE, or `stop`). What is inside a folder comes
// before the folder, so each path still holds when its turn comes; a folder's own files come together, after its subfolders.
pub(crate) fn loose_names(dir: &Path, depth: usize, cap: usize, seen: &mut usize, out: &mut Vec<LooseName>, stop: &mut dyn FnMut(usize) -> bool) -> bool {
    let Ok(list) = std::fs::read_dir(dir) else { return false };
    let (mut files, mut partial) = (Vec::new(), false);
    for e in until_err(list, &mut false) {
        *seen += 1;
        if *seen > cap || stop(*seen) {
            partial = true;
            break;
        }
        // the listing's own attributes: a link is never followed to read them
        let (Ok(m), Ok(kind)) = (e.metadata(), e.file_type()) else { continue };
        let (attr, path, name) = (m.file_attributes(), e.path(), e.file_name());
        let to = name.to_str().and_then(composed);
        if attr & 0x10 != 0 {
            if keep_dir(attr) || name.eq_ignore_ascii_case(".git") {
                continue;
            }
            // too deep: not entered, but its own name is still joined
            partial |= depth >= EMPTY_DEPTH || loose_names(&path, depth + 1, cap, seen, out, stop);
            out.extend(to.map(|to| LooseName { path, to, dir: true }));
            if *seen > cap {
                break;
            }
        } else if attr & (0x2 | 0x4) == 0 && kind.is_file() {
            // is_file: no symbolic link, but a synced cloud file (a reparse point too) counts
            files.extend(to.map(|to| LooseName { path, to, dir: false }));
        }
    }
    out.append(&mut files);
    partial
}

// Renames them in order: (joined, left because that name is there already, failed).
unsafe fn join_names(names: &[LooseName]) -> (usize, usize, usize) {
    let (mut done, mut there, mut failed, mut files) = (0, 0, 0, false);
    for (k, n) in names.iter().enumerate() {
        let (Some(dir), Some(from)) = (n.path.parent(), n.path.file_name()) else { continue };
        // broken UTF-16 in a folder above: a lossy path could name another folder
        let (Some(d), Some(from)) = (dir.to_str(), from.to_str()) else {
            failed += 1;
            continue;
        };
        // not the shell's rename: it might take the two names for the same one
        match MoveFileExW(&HSTRING::from(api_path(d, from)), &HSTRING::from(api_path(d, &n.to)), MOVE_FILE_FLAGS(0)) {
            Ok(()) => {
                done += 1;
                files |= !n.dir;
                if n.dir {
                    let (a, b) = (HSTRING::from(n.path.as_os_str()), HSTRING::from(dir.join(&n.to).as_os_str()));
                    SHChangeNotify(SHCNE_RENAMEFOLDER, SHCNF_PATHW, Some(a.as_ptr() as _), Some(b.as_ptr() as _));
                }
            }
            Err(e) if [ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS].iter().any(|c| c.to_hresult() == e.code()) => there += 1,
            Err(_) => failed += 1,
        }
        // files are told once per folder, after its last one and before the folder's own rename
        if files && !names.get(k + 1).is_some_and(|m| !m.dir && m.path.parent() == Some(dir)) {
            files = false;
            let wide = HSTRING::from(dir.as_os_str());
            SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_PATHW, Some(wide.as_ptr() as _), None);
        }
    }
    (done, there, failed)
}

// "Join the split-up letters in 42 names?" with the first 4 as they will be (Windows mostly draws both forms alike).
pub(crate) fn compose_ask_text(ko: bool, names: &[LooseName], partial: bool) -> String {
    let n = names.len();
    let mut text = match (ko, n) {
        (true, _) => format!("풀어진 이름 {n}개를 고칠까요?\n\n글자 모양은 그대로이고 저장 방식만 바뀝니다:"),
        (false, 1) => "Join the split-up letters in 1 name?\n\nIt reads the same, only the way it is stored changes:".to_string(),
        (false, _) => format!("Join the split-up letters in {n} names?\n\nThey read the same, only the way they are stored changes:"),
    };
    for l in names.iter().take(4) {
        text.push_str(&format!("\n{}", l.to));
    }
    text.push_str(if n > 4 { "\n…\n\n" } else { "\n\n" });
    text.push_str(match ko {
        true => "이 이름을 적어 둔 문서·프로그램의 링크는 끊길 수 있고, Ctrl+Z로 되돌릴 수 없습니다.",
        false => "Links to these names kept in documents or programs may break, and Ctrl+Z can't undo this.",
    });
    if partial {
        text.push('\n');
        text.push_str(if ko { LOOSE_NOTE.1 } else { LOOSE_NOTE.0 });
    }
    text
}

// The status bar's word, from join_names' counts.
pub(crate) fn compose_done_text(ko: bool, (done, there, failed): (usize, usize, usize)) -> String {
    let mut text = match (done, ko) {
        (0, true) => "고친 이름 없음".to_string(),
        (0, false) => "No names fixed".to_string(),
        (n, true) => format!("이름 {n}개를 고침"),
        (1, false) => "Fixed 1 name".to_string(),
        (n, false) => format!("Fixed {n} names"),
    };
    if there > 0 {
        text += &if ko { format!(" · 같은 이름이 있어 {there}개는 그대로 둠") } else { format!(" · {there} left, that name is already there") };
    }
    if failed > 0 {
        text += &if ko { format!(" · {failed}개는 못 바꿈") } else { format!(" · {failed} couldn't be renamed") };
    }
    text
}

// Picked from the ⇄ menu: the folder the pane shows now, looked through on a worker thread.
pub(crate) unsafe fn compose_names(src: usize) {
    tidy(src, ID_COMPOSE, |r, ko, s| unsafe { compose_work(r, ko, s) });
}

// Worker thread: the plan, one question (Cancel by default), then the renames.
unsafe fn compose_work(root: &Path, ko: bool, stop: &mut dyn FnMut(usize) -> bool) {
    let mut names = Vec::new();
    let partial = loose_names(root, 0, EMPTY_CAP, &mut 0, &mut names, stop);
    if look_stopped(ko) {
        return;
    }
    if names.is_empty() {
        let none = if ko { "풀어진 이름 없음" } else { "No split-up names" };
        let cap = if ko { LOOSE_NOTE.1 } else { LOOSE_NOTE.0 };
        save_note(if partial { format!("{none} · {cap}") } else { none.to_string() }, false);
        return;
    }
    let ask = compose_ask_text(ko, &names, partial);
    if !ask_do(None, "Grids", &ask, tr("&Yes, fix names", "이름 고치기(&Y)"), tr2(NO_CANCEL), false, false) {
        return;
    }
    let _busy = Busy::new();
    let counts = join_names(&names);
    save_note(compose_done_text(ko, counts), counts.2 > 0);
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
    for e in until_err(list, &mut false) {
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
    let ok = picked.is_ok() && !no_dirs && !ORGANIZING.load(Ordering::SeqCst);
    folder_sub(menu, ok, &app(|a| a.s.paths[src].clone()), picked, others, (ID_SKEL_TO, ID_SKEL_CHOOSE), M_SKEL);
}

// A submenu of the other panes' folders (grey: a shell place, `here`, inside a selected folder), then any other.
pub(crate) unsafe fn folder_sub(menu: HMENU, ok: bool, here: &str, picked: &std::result::Result<Vec<String>, Pick>, others: &[(usize, HSTRING, String)], (base, choose): (usize, usize), title: (&'static str, &'static str)) {
    let Ok(sub) = CreatePopupMenu() else { return };
    let keys = picked.as_ref().map(|p| src_keys(p)).unwrap_or_default();
    for (k, label, path) in others {
        let live = ok && is_fs(path) && !same_dir(path, here) && !into_itself(&keys, path);
        _ = AppendMenuW(sub, if live { MF_STRING } else { MF_STRING | MF_GRAYED }, base + k, label);
    }
    if !others.is_empty() {
        _ = AppendMenuW(sub, MF_SEPARATOR, 0, PCWSTR::null());
    }
    _ = AppendMenuW(sub, if ok { MF_STRING } else { MF_STRING | MF_GRAYED }, choose, &HSTRING::from(tr2(M_CHOOSE)));
    _ = AppendMenuW(menu, if ok { MF_POPUP } else { MF_POPUP | MF_GRAYED }, sub.0 as usize, &HSTRING::from(tr2(title)));
}

// folder_sub's pick: pane k's folder as the menu showed it, or one chosen now, checked again; a refusal is said
// (`why`: only a folder on disk, not into itself; `here`: where the items are). None: cancelled or refused.
pub(crate) unsafe fn folder_target(src: usize, here: &str, p: usize, (base, choose): (usize, usize), srcs: &[String], others: &[(usize, HSTRING, String)], why: [&str; 2]) -> Option<String> {
    let say = |text: &str| {
        _ = MessageBeep(MB_ICONWARNING);
        set_note(text.to_string());
    };
    let dst = if p == choose {
        let got = choose_folder(app(|a| a.main), here, false);
        focus_view(src);
        match got {
            Ok(Some(d)) => d,
            Ok(None) => return None, // cancelled
            Err(_) => {
                _ = MessageBeep(MB_ICONWARNING);
                return None;
            }
        }
    } else {
        let k = p - base;
        let now = app(|a| a.s.paths.get(k).cloned().unwrap_or_default());
        if stale(k) || !others.iter().any(|(i, _, shown)| *i == k && *shown == now) {
            fail(Fail::SendChanged, "");
            return None;
        }
        now
    };
    // the picker opens at this folder: confirming it at once would only find everything already there
    if same_dir(&dst, here) {
        say(tr("That is the folder they are in: pick another one", "고른 항목이 있는 바로 그 폴더임: 다른 곳을 고르세요"));
    } else if !is_fs(&dst) {
        say(why[0]);
    } else if into_itself(&src_keys(srcs), &dst) {
        say(why[1]);
    } else {
        return Some(dst);
    }
    None
}

// Picked from the ⇄ menu: checked again (folder_target), then the walk and the making on a worker thread (one at
// a time with the date sort and remove_empty).
pub(crate) unsafe fn skel_pick(src: usize, p: usize, picked: std::result::Result<Vec<String>, Pick>, others: &[(usize, HSTRING, String)]) {
    let beep = || _ = MessageBeep(MB_ICONWARNING);
    let Ok(srcs) = picked else { return beep() };
    let why = [
        tr("Folder structures are made only in a folder on disk", "폴더 구조는 디스크 폴더에만 만들 수 있음"),
        tr("A folder's structure can't go inside that folder itself", "폴더 구조를 그 폴더 자신의 안에 만들 수는 없음"),
    ];
    let Some(dst) = folder_target(src, &app(|a| a.s.paths[src].clone()), p, (ID_SKEL_TO, ID_SKEL_CHOOSE), &srcs, others, why) else { return };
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

// ---------- ⇄ menu: only the new and changed files copied to another folder ----------
// Total Commander's "Overwrite all older", Directory Opus' "Replace if newer", robocopy /XO: the selection is
// compared with the target down through the folders on both sides, planned in full, then one undoable shell copy
// that never asks: only what the target lacks (a folder whole) and files more than 2 seconds newer (DIFF_SLACK, as
// Shift+F2's) are in it. Links are never followed; anything unsure is left alone and counted.

pub(crate) const ID_NEWER_TO: usize = 971; // ⇄ menu: + pane index (971–986; 951–966 are ID_PACK_TO's)
pub(crate) const ID_NEWER_CHOOSE: usize = 990; // ⇄ menu: "Choose another folder…" of the same submenu
pub(crate) const ID_NEWER_STOP: usize = 988; // ⇄ menu: that submenu's first row while a comparison is under way
pub(crate) const NEWER_CAP: usize = 100_000; // items looked at, at most: past it nothing is copied

pub(crate) fn is_newer_pick(p: usize) -> bool {
    (ID_NEWER_TO..ID_NEWER_TO + MAXP).contains(&p) || p == ID_NEWER_CHOOSE || p == ID_NEWER_STOP
}

// One item of a folder's listing; time = date modified (FILETIME). None: not read.
#[derive(Debug, Clone, Default)]
pub(crate) struct UpdItem {
    pub(crate) name: String,
    pub(crate) dir: bool,
    pub(crate) link: bool, // a symbolic link or junction (or a kind not read): never followed
    pub(crate) size: Option<u64>,
    pub(crate) time: Option<u64>,
    pub(crate) made: Option<u64>, // date created: on a copy, when it was copied
}

#[derive(Debug, Default)]
pub(crate) struct UpdPlan {
    pub(crate) copy: Vec<(PathBuf, PathBuf)>, // (source, the target's folder it goes into, already there)
    pub(crate) names: HashMap<PathBuf, String>, // source → the name of the file it replaces, where that is stored another way (pair_names)
    pub(crate) new: usize,       // not in the target
    pub(crate) newer: usize,     // replaces an older file
    pub(crate) same: usize,      // files alike: left
    pub(crate) kept: usize,      // newer in the target: left
    pub(crate) size_only: usize, // the same date, another size: left
    pub(crate) odd: usize,       // links, a file on one side and a folder on the other: left
    pub(crate) unread: usize,    // a folder not listed (that whole branch), a date not read: left
    pub(crate) over: bool, // past the cap: copy is empty
    last: (Option<u64>, Option<(PathBuf, PathBuf)>), // resume: the newest made file met in the target, and its copy if it looks whole
}

pub(crate) type Lister<'a> = &'a (dyn Fn(&Path) -> std::io::Result<Vec<UpdItem>> + Sync);

impl UpdPlan {
    // Another folder's part. Of the newest made files that tie, the first one stays.
    fn add(&mut self, mut p: UpdPlan) {
        self.copy.append(&mut p.copy);
        self.names.extend(p.names);
        self.new += p.new;
        self.newer += p.newer;
        self.same += p.same;
        self.kept += p.kept;
        self.size_only += p.size_only;
        self.odd += p.odd;
        self.unread += p.unread;
        if p.last.0 > self.last.0 {
            self.last = p.last;
        }
    }
}

// `tops` (the selection, by path) against `dst`; `list` reads one folder. `resume`: for a copy cut off, any file whose
// size or date differs goes again, whichever side is newer, and the last one made in the target even if it looks whole.
// The subfolders are shared out to up to `workers` threads, this one among them (as usage_fill's); the plan is the same
// for any number. `stop` is told how many items were looked at: once it is true, nothing is copied. `fat`: hours_off's.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_plan(tops: &[String], dst: &Path, list: Lister, cap: usize, resume: bool, fat: bool, workers: usize, stop: &(dyn Fn(usize) -> bool + Sync)) -> UpdPlan {
    let mut plan = UpdPlan::default();
    let mut by_dir: BTreeMap<PathBuf, std::collections::HashSet<String>> = BTreeMap::new();
    let mut taken = std::collections::HashSet::new();
    for t in tops {
        let p = Path::new(t);
        match (p.parent(), p.file_name()) {
            // picks from several folders (a search's results) all land in dst: a name already taken would replace the first unasked
            (Some(_), Some(n)) if !taken.insert(n.to_string_lossy().to_lowercase()) => plan.odd += 1,
            (Some(d), Some(n)) => _ = by_dir.entry(d.to_path_buf()).or_default().insert(n.to_string_lossy().to_lowercase()),
            _ => plan.odd += 1, // a drive root
        }
    }
    let walk = UpdWalk { list, cap, resume, fat, stop, seen: AtomicUsize::new(0) };
    let mut q = UpdQueue::default();
    for (dir, names) in by_dir {
        if walk.ended() {
            break;
        }
        let Ok(all) = list(&dir) else {
            plan.unread += names.len();
            continue;
        };
        let here = all.iter().filter(|it| names.contains(&it.name.to_lowercase())).count();
        plan.unread += names.len().saturating_sub(here); // gone since they were picked
        let (part, subs) = walk.folder(&dir, all, Some((&names, &mut taken)), dst);
        q.parts.push((dst.to_path_buf(), dir, part));
        q.todo.extend(subs);
    }
    let workers = if q.todo.is_empty() { 1 } else { workers };
    let (q, wake) = (Mutex::new(q), Condvar::new());
    let work = || walk.work(&q, &wake);
    std::thread::scope(|s| {
        for _ in 1..workers {
            // one that can't start leaves its share to the others
            _ = std::thread::Builder::new().name("grids-compare".into()).spawn_scoped(s, work);
        }
        work();
    });
    // by target folder, whoever read it first: the same plan each time, and upd_copy meets each folder once
    let mut parts = q.into_inner().unwrap_or_else(|e| e.into_inner()).parts;
    parts.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    for (_, _, part) in parts {
        plan.add(part);
    }
    if let Some(last) = plan.last.1.take() {
        plan.same -= 1;
        plan.copy.push(last);
    }
    plan.over = walk.seen.load(Ordering::Relaxed) > cap;
    if walk.ended() {
        plan.copy.clear();
    }
    plan
}

// For the selection's own folders: the names picked there, and the target names spoken for by any pick.
type UpdTop<'a> = Option<(&'a std::collections::HashSet<String>, &'a mut std::collections::HashSet<String>)>;

// The folders still to compare (source, target), how many are being read, what each came to (target, source, its part).
#[derive(Default)]
struct UpdQueue {
    todo: Vec<(PathBuf, PathBuf)>,
    busy: usize,
    parts: Vec<(PathBuf, PathBuf, UpdPlan)>,
}

struct UpdWalk<'a> {
    list: Lister<'a>,
    cap: usize,
    resume: bool,
    fat: bool,
    stop: &'a (dyn Fn(usize) -> bool + Sync),
    seen: AtomicUsize,
}

impl UpdWalk<'_> {
    // Past the cap or stopped: nothing more is read.
    fn ended(&self) -> bool {
        let n = self.seen.load(Ordering::Relaxed);
        n > self.cap || (self.stop)(n)
    }

    // One thread's share: folders off the list until none is left and nobody can add one. Read without the lock.
    fn work(&self, q: &Mutex<UpdQueue>, wake: &Condvar) {
        use std::panic::{catch_unwind, AssertUnwindSafe};
        let mut g = q.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let Some((src, dst)) = g.todo.pop() else {
                if g.busy == 0 {
                    return;
                }
                g = wake.wait(g).unwrap_or_else(|e| e.into_inner());
                continue;
            };
            g.busy += 1;
            drop(g);
            // a folder that trips its reader is a branch not read
            let (part, subs) = catch_unwind(AssertUnwindSafe(|| self.branch(&src, &dst))).unwrap_or_else(|_| (UpdPlan { unread: 1, ..Default::default() }, Vec::new()));
            g = q.lock().unwrap_or_else(|e| e.into_inner());
            g.busy -= 1;
            g.parts.push((dst, src, part));
            g.todo.extend(subs);
            wake.notify_all();
        }
    }

    fn branch(&self, src: &Path, dst: &Path) -> (UpdPlan, Vec<(PathBuf, PathBuf)>) {
        if self.ended() {
            return Default::default();
        }
        match (self.list)(src) {
            Ok(items) => self.folder(src, items, None, dst),
            Err(_) => (UpdPlan { unread: 1, ..Default::default() }, Vec::new()),
        }
    }

    // One folder's part and the subfolders to compare next. `items`: all that `src` holds, so that a file not picked
    // (`top`) keeps its own partner in the target.
    fn folder(&self, src: &Path, items: Vec<UpdItem>, mut top: UpdTop, dst: &Path) -> (UpdPlan, Vec<(PathBuf, PathBuf)>) {
        let (mut plan, mut subs) = (UpdPlan::default(), Vec::new());
        // a target folder not read is never taken as empty: a whole-folder copy into it would replace unasked
        let Ok(there) = (self.list)(dst) else {
            plan.unread += 1;
            return (plan, subs);
        };
        // a resumed copy ends as the first would have: by the names as Windows matches them only
        fn kinds(v: &[UpdItem], resume: bool) -> Vec<(&str, Option<bool>)> {
            v.iter().map(|t| (t.name.as_str(), (!t.link && !resume).then_some(t.dir))).collect()
        }
        let pairs = pair_names(&kinds(&items, self.resume), &kinds(&there, self.resume));
        for (it, pair) in items.iter().zip(pairs) {
            let low = it.name.to_lowercase();
            if top.as_ref().is_some_and(|(picked, _)| !picked.contains(&low)) {
                continue;
            }
            let mut pair = pair.map(|j| &there[j]);
            let apart = pair.map(|t| t.name.to_lowercase()).filter(|n| *n != low); // stored another way
            if let (Some(name), Some((_, taken))) = (&apart, &mut top) {
                // another folder's pick goes there: this one lands beside it, as new
                if !taken.insert(name.clone()) {
                    pair = None;
                }
            }
            if self.seen.fetch_add(1, Ordering::Relaxed) >= self.cap {
                break;
            }
            let from = src.join(&it.name);
            let shifted = pair.is_some_and(|t| hours_off(self.fat, (it.size, it.time), (t.size, t.time)));
            match pair {
                _ if it.link => plan.odd += 1,
                None => {
                    plan.new += 1;
                    plan.copy.push((from, dst.to_path_buf()));
                }
                Some(t) if t.link || t.dir != it.dir => plan.odd += 1,
                Some(t) if it.dir => subs.push((from, dst.join(&t.name))),
                Some(t) if self.resume => {
                    let near = shifted || matches!((it.time, t.time), (Some(a), Some(b)) if a.abs_diff(b) <= DIFF_SLACK);
                    let whole = near && it.size.is_some() && it.size == t.size;
                    let go = (from, dst.to_path_buf());
                    if t.made > plan.last.0 {
                        plan.last = (t.made, whole.then(|| go.clone()));
                    }
                    if whole {
                        plan.same += 1;
                    } else {
                        plan.copy.push(go);
                    }
                }
                Some(_) if shifted => plan.same += 1,
                Some(t) => match (it.time, t.time) {
                    (Some(a), Some(b)) if a.saturating_sub(b) > DIFF_SLACK => {
                        plan.newer += 1;
                        if apart.is_some() {
                            plan.names.insert(from.clone(), t.name.clone());
                        }
                        plan.copy.push((from, dst.to_path_buf()));
                    }
                    (Some(a), Some(b)) if b.saturating_sub(a) > DIFF_SLACK => plan.kept += 1,
                    (Some(_), Some(_)) if it.size.is_some() && t.size.is_some() && it.size != t.size => plan.size_only += 1,
                    (Some(_), Some(_)) => plan.same += 1,
                    _ => plan.unread += 1, // a date not read is never newer
                },
            }
        }
        (plan, subs)
    }
}

// Comparisons under way: while there is one, the submenu starts with the row that stops them all.
static COMPARING: AtomicUsize = AtomicUsize::new(0);
// Counted up by that row: a comparison ends once this differs from what it was at its start. (A flag put down again by a
// new one would be missed by another stuck on a share that doesn't answer.) Left alone as Grids closes: a backup under
// way goes on to its end.
static COMPARE_STOP: AtomicUsize = AtomicUsize::new(0);
const COMPARE_SAY: (&str, &str) = ("Comparing with the target", "대상과 비교 중");

struct Comparing;
impl Drop for Comparing {
    fn drop(&mut self) {
        COMPARING.fetch_sub(1, Ordering::SeqCst);
    }
}

fn compare_text(ko: bool, seen: usize) -> String {
    let n = crate::preview::group_digits(seen as u64);
    match ko {
        true => format!("{} · {n}개 확인 · Ctrl+M, /, /로 중지", COMPARE_SAY.1),
        false => format!("{} · {n} checked · Ctrl+M, /, / stops it", COMPARE_SAY.0),
    }
}

// FAT on just one side (hours_off's `fat`): with picks from both kinds of drive (a search's results) it is off.
pub(crate) fn fat_apart(srcs: &[String], dst: &str) -> bool {
    let dirs: std::collections::HashSet<&Path> = srcs.iter().filter_map(|s| Path::new(s).parent()).collect();
    let to_fat = on_fat(dst);
    dirs.iter().all(|d| on_fat(&d.to_string_lossy()) != to_fat)
}

// Worker thread: update_plan on the disk, counted on the status line. None: stopped, nothing may be copied.
fn compare(srcs: &[String], dst: &str, cap: usize, resume: bool) -> Option<UpdPlan> {
    let (ko, at) = (KO.load(Ordering::Relaxed), COMPARE_STOP.load(Ordering::SeqCst));
    COMPARING.fetch_add(1, Ordering::SeqCst);
    let on = Comparing;
    let stopped = || COMPARE_STOP.load(Ordering::SeqCst) != at;
    let (most, shown) = (AtomicUsize::new(0), Mutex::new(Instant::now()));
    let stop = |seen: usize| {
        let seen = most.fetch_max(seen, Ordering::Relaxed).max(seen);
        // at most once a second, as tidy's
        if let Some(mut t) = shown.try_lock().ok().filter(|t| t.elapsed() >= Duration::from_secs(1) && !stopped()) {
            *t = Instant::now();
            save_note(compare_text(ko, seen), false);
        }
        stopped()
    };
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let fat = fat_apart(srcs, dst);
    let plan = update_plan(srcs, Path::new(dst), &|d: &Path| upd_list(d, &|| stop(0)), cap, resume, fat, workers, &stop);
    // a count still waiting for the status line would cover the result
    SAVED.lock().unwrap_or_else(|e| e.into_inner()).take_if(|t| t.starts_with(COMPARE_SAY.0) || t.starts_with(COMPARE_SAY.1));
    drop(on); // before the last look: a stop that still found it counted is seen here
    if stopped() {
        off_drop();
        return None;
    }
    Some(plan)
}

// The real listing: the entries' own data, a link never followed; an entry not read, or `stop`, fails the whole folder.
pub(crate) fn upd_list(dir: &Path, stop: &dyn Fn() -> bool) -> std::io::Result<Vec<UpdItem>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)? {
        if stop() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let e = e?;
        let (link, dir) = e.file_type().map_or((true, false), |t| (t.is_symlink(), t.is_dir()));
        let m = e.metadata().ok();
        out.push(UpdItem { name: e.file_name().to_string_lossy().into_owned(), dir, link, size: m.as_ref().map(|m| m.len()), made: m.as_ref().map(|m| m.creation_time()), time: m.map(|m| m.last_write_time()) });
    }
    Ok(out)
}

// The plan on one undoable shell copy. `ask`: Windows asks before it replaces a file, as in any copy; update_plan's
// never does (it holds only what the target lacks or has older). `names`: UpdPlan's; the others keep their own.
// Ok((aborted, items that couldn't be queued: a long path …, skipped)).
unsafe fn upd_copy(copy: &[(PathBuf, PathBuf)], names: &HashMap<PathBuf, String>, ask: bool) -> Result<(bool, usize)> {
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
    let quiet = if ask { FILEOPERATION_FLAGS(0) } else { FOF_NOCONFIRMATION };
    op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR | FOFX_ADDUNDORECORD | quiet)?;
    let item = |p: &Path| SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(p.as_os_str()), None);
    let mut bad = 0;
    // the plan runs folder by folder: one target item per folder, not per file (each is a round trip on a NAS)
    let mut last: Option<(&Path, IShellItem)> = None;
    for (from, to) in copy {
        if last.as_ref().map_or(true, |(p, _)| *p != to.as_path()) {
            last = item(to).ok().map(|t| (to.as_path(), t));
        }
        let name = names.get(from).map(|n| HSTRING::from(n.as_str()));
        let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
        let queued = match (item(from), &last) {
            (Ok(f), Some((_, t))) => op.CopyItem(&f, t, name, None).is_ok(),
            _ => false,
        };
        bad += usize::from(!queued);
    }
    if bad == copy.len() {
        return Ok((false, bad));
    }
    op.PerformOperations()?;
    Ok((op.GetAnyOperationsAborted().map_or(true, |b| b.as_bool()), bad))
}

// The status line's words when it is over: (text, warn). Counts are the plan's: none claimed after a cancel.
pub(crate) fn newer_text(ko: bool, to: &str, plan: &UpdPlan, aborted: bool, bad: usize) -> (String, bool) {
    let n = plan.copy.len().saturating_sub(bad);
    let mut s = match (ko, plan.over, aborted, n) {
        (true, true, ..) => format!("새 것만 복사 → {to}: 항목이 10만 개를 넘어 아무것도 복사하지 않음"),
        (false, true, ..) => format!("New and changed only → {to}: over 100,000 items, nothing copied"),
        (true, _, true, _) => format!("새 것만 복사 → {to}: 끝 (일부 건너뜀 또는 취소)"),
        (false, _, true, _) => format!("New and changed only → {to}: ended (some skipped or cancelled)"),
        (true, _, _, 0) => format!("새 것만 복사 → {to}: 복사할 것 없음"),
        (false, _, _, 0) => format!("New and changed only → {to}: nothing to copy"),
        (true, ..) => format!("새 것만 복사 → {to}: {n}개 복사"),
        (false, _, _, 1) => format!("New and changed only → {to}: 1 item copied"),
        (false, ..) => format!("New and changed only → {to}: {n} items copied"),
    };
    let parts: [(usize, &str, &str); 6] = [
        (if aborted { 0 } else { plan.newer }, "{k} older files replaced (read-only too)", "더 오래된 {k}개는 덮어씀 (읽기 전용도)"),
        (plan.same, "{k} unchanged skipped", "같은 파일 {k}개 건너뜀"),
        (plan.kept, "{k} newer in the target left as they were", "대상이 더 새로운 {k}개는 그대로"),
        (plan.size_only, "{k} with the same date but another size left", "날짜가 같고 크기만 다른 {k}개는 그대로"),
        (plan.odd, "{k} links or file / folder clashes skipped", "링크·파일/폴더 충돌 {k}개 건너뜀"),
        (plan.unread + bad, "{k} couldn't be read, skipped", "읽지 못한 {k}개 건너뜀"),
    ];
    for (k, en, kr) in parts {
        if k > 0 && !plan.over {
            s += " · ";
            s += &if ko { kr } else { en }.replace("{k}", &k.to_string());
        }
    }
    (s, plan.over || aborted || plan.size_only + plan.odd + plan.unread + bad > 0)
}

// The ⇄ menu's entry: files or folders, to another pane's folder or one chosen. While a comparison is under way (a
// resumed copy's too) its first row stops it, whatever is selected; the others still start one more.
pub(crate) unsafe fn newer_menu(menu: HMENU, src: usize, picked: &std::result::Result<Vec<String>, Pick>, others: &[(usize, HSTRING, String)]) {
    folder_sub(menu, picked.is_ok(), &app(|a| a.s.paths[src].clone()), picked, others, (ID_NEWER_TO, ID_NEWER_CHOOSE), M_NEWER);
    if COMPARING.load(Ordering::SeqCst) > 0 {
        let pos = GetMenuItemCount(Some(menu)) - 1;
        let sub = GetSubMenu(menu, pos);
        _ = InsertMenuW(sub, 0, MF_BYPOSITION | MF_STRING, ID_NEWER_STOP, &HSTRING::from(tr2(M_NEWER_STOP)));
        _ = InsertMenuW(sub, 1, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null());
        _ = EnableMenuItem(menu, pos as u32, MF_BYPOSITION | MF_ENABLED);
    }
}

// folder_target's refusals for a copy.
pub(crate) fn copy_why() -> [&'static str; 2] {
    [tr("Copies go only to a folder on disk", "디스크 폴더에만 복사할 수 있음"), tr("A folder can't be copied into itself", "폴더를 그 폴더 자신의 안에 복사할 수는 없음")]
}

// Picked from the ⇄ menu: checked again (folder_target), then on a worker in its turn for the target's disk (as a
// copy's), planned right before the copy so the target has little time to change in between.
pub(crate) unsafe fn newer_pick(src: usize, p: usize, picked: std::result::Result<Vec<String>, Pick>, others: &[(usize, HSTRING, String)]) {
    if p == ID_NEWER_STOP {
        COMPARE_STOP.fetch_add(1, Ordering::SeqCst); // first: one still counted below sees it before it copies
        if COMPARING.load(Ordering::SeqCst) == 0 {
            _ = MessageBeep(MB_ICONWARNING); // over while the menu was up
        } else {
            set_note(tr("Stopping the comparison…", "비교를 멈추는 중…").to_string());
        }
        return;
    }
    let Ok(srcs) = picked else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let Some(dst) = folder_target(src, &app(|a| a.s.paths[src].clone()), p, (ID_NEWER_TO, ID_NEWER_CHOOSE), &srcs, others, copy_why()) else { return };
    let (ko, to, key) = (KO.load(Ordering::Relaxed), short_name(&dst), queue_key(&srcs, &dst, false));
    let label = turn_label(ko, ("Copy what is new in {n}", "새 것만 복사 {n}"), srcs.len(), &dst);
    copy_job(key, label, &compare_text(ko, 0), move |go| {
        if !go {
            return Err(ERROR_CANCELLED.to_hresult().into());
        }
        let Some(plan) = compare(&srcs, &dst, NEWER_CAP, false) else {
            return Ok((tr("Stopped comparing · nothing copied", "비교를 멈춤 · 복사한 것 없음").to_string(), false));
        };
        let (aborted, bad) = if plan.copy.is_empty() { (false, 0) } else { upd_copy(&plan.copy, &plan.names, false)? };
        Ok(newer_text(ko, &to, &plan, aborted, bad))
    });
}

// `work` (its plan and copy; Ok: the status line's words when it is over, and whether they warn) on a worker, in its
// turn for the target's disk (`key`, queue_key's; `label`, turn_label's). `note` shows at once, unless it waits.
// `work` is told whether to go: false = cancelled while it waited, it must copy nothing.
pub(crate) unsafe fn copy_job(key: Option<String>, label: String, note: &str, work: impl FnOnce(bool) -> Result<(String, bool)> + Send + 'static) {
    let main = app(|a| a.main.0 as isize);
    let busy = Busy::new();
    let turn = key.map(|k| Turn::take(k, label));
    let waits = turn_waits(turn.as_ref());
    // 64 MB of stack, reserved only: movelink's delete calls itself per level, as on fastdel's own worker
    let job = std::thread::Builder::new().stack_size(64 << 20).spawn(move || {
        let _busy = busy;
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        // CopyRun and the turn let go before anything is said, as unpack_start's
        let (res, start) = {
            let _run = CopyRun::new();
            let _turn = turn;
            let go = _turn.as_ref().is_none_or(Turn::wait);
            let start = Instant::now();
            (work(go), start)
        };
        let said = match res {
            Ok(said) => said,
            Err(e) if is_cancel(e.code()) => {
                off_drop();
                (String::new(), false)
            }
            Err(e) => (format!("{}{}", tr("Copying failed: ", "복사하지 못했습니다: "), e.message()), true),
        };
        if !said.0.is_empty() {
            *UNPACK_DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some((said.0, start.elapsed(), said.1));
            _ = PostMessageW(Some(HWND(main as _)), WM_COPY_DONE, WPARAM(0), LPARAM(0));
        }
        if com {
            CoUninitialize();
        }
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => {
            _ = MessageBeep(MB_ICONWARNING);
            return;
        }
    }
    set_note(if waits > 0 { wait_text(waits) } else { note.to_string() });
}

// ---------- a copy cut off half-way (power gone, Grids killed): the rest of it, offered on the next start ----------
// robocopy run again, a browser's interrupted download: queue_copy's worker keeps a record of each plain copy next to
// grids.ini while it waits and runs, held unshared. One that can be opened later is a copy that never ended: once Grids
// is in front it asks, then copies what is missing or not whole (update_plan's `resume`), Windows asking before a replace.

// The records' file names: this, a number, ".txt" (README's "Removing Grids" names them).
pub(crate) const COPY_JOURNAL: &str = "grids-copy-journal-";

// A copy's record, held unshared; removed once let go, however the copy ended. (A plain File leaves it there.)
pub(crate) struct CopyLog(std::fs::File);

impl Drop for CopyLog {
    fn drop(&mut self) {
        // by its handle, before that closes: nobody can open it in between and ask about a copy that ended
        let gone = FILE_DISPOSITION_INFO { DeleteFile: true };
        let h = HANDLE(std::os::windows::io::AsRawHandle::as_raw_handle(&self.0));
        _ = unsafe { SetFileInformationByHandle(h, FileDispositionInfo, &gone as *const _ as _, size_of_val(&gone) as u32) };
    }
}

// A version line, the target, the sources, an end line (a cut-off write has none). No path holds a tab or line break.
pub(crate) fn copy_log_text(srcs: &[String], dst: &str) -> String {
    let list: String = srcs.iter().map(|s| format!("S\t{s}\n")).collect();
    format!("grids-copy 1\nD\t{dst}\n{list}E\n")
}

// (sources, target); None for anything not whole and of this version.
pub(crate) fn parse_copy_log(t: &str) -> Option<(Vec<String>, String)> {
    let mut lines = t.strip_prefix("grids-copy 1\n")?.strip_suffix("\nE\n")?.split('\n');
    let dst = lines.next()?.strip_prefix("D\t")?.to_string();
    let srcs = lines.map(|l| l.strip_prefix("S\t").map(String::from)).collect::<Option<Vec<_>>>()?;
    (!srcs.is_empty() && is_fs(&dst) && srcs.iter().all(|s| is_fs(s))).then_some((srcs, dst))
}

fn hold_log(path: &Path, text: &str) -> Option<CopyLog> {
    use std::io::Write;
    let f = std::fs::OpenOptions::new().write(true).create_new(true).access_mode(GENERIC_WRITE.0 | DELETE.0).share_mode(0).open(path).ok()?;
    let mut log = CopyLog(f);
    log.0.write_all(text.as_bytes()).and_then(|_| log.0.sync_all()).ok()?; // not written whole: removed again
    Some(log)
}

// None while a copy still going holds it, here or in another Grids.
fn open_log(path: &Path) -> Option<std::fs::File> {
    std::fs::OpenOptions::new().read(true).access_mode(GENERIC_READ.0 | DELETE.0).share_mode(0).open(path).ok()
}

// On the copy's worker. None (the settings folder takes no new file, a shell place, a whole drive): it goes without.
pub(crate) fn log_copy(srcs: &[String], dst: &str) -> Option<CopyLog> {
    static NEXT: AtomicU32 = AtomicU32::new(0); // several copies can start at one instant (send_all)
    if !is_fs(dst) || !srcs.iter().all(|s| is_fs(s) && Path::new(s).file_name().is_some()) {
        return None;
    }
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let name = format!("{COPY_JOURNAL}{at}-{}.txt", NEXT.fetch_add(1, Ordering::Relaxed));
    hold_log(&ini_path().with_file_name(name), &copy_log_text(srcs, dst))
}

// Copies cut off, waiting for the question (record, sources, target): each record stays held from the find to the end
// of the copy, so no other Grids and no later look asks about it too.
static CUT: Mutex<Vec<(std::fs::File, Vec<String>, String)>> = Mutex::new(Vec::new());
// A record may be there: not looked for yet this run, or its folders were away.
static CUT_LOOK: AtomicBool = AtomicBool::new(true);

// The target and the folders the sources are in all answer (a source itself may be gone for good).
fn cut_in_reach(srcs: &[String], dst: &str) -> bool {
    let from: std::collections::HashSet<&Path> = srcs.iter().filter_map(|s| Path::new(s).parent()).collect();
    Path::new(dst).is_dir() && from.iter().all(|d| d.is_dir())
}

// At start and when a drive arrives. Not a JOBS job: closing Grids doesn't wait on a share that went away.
pub(crate) fn find_cut_copies() {
    if CUT_LOOK.swap(false, Ordering::Relaxed) && std::thread::Builder::new().spawn(look_cut_copies).is_err() {
        CUT_LOOK.store(true, Ordering::Relaxed);
    }
}

fn look_cut_copies() {
    let Some(list) = ini_path().parent().and_then(|d| std::fs::read_dir(d).ok()) else { return };
    let mut found = Vec::new();
    for e in until_err(list, &mut false) {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with(COPY_JOURNAL) || !name.ends_with(".txt") {
            continue;
        }
        let Some(mut f) = open_log(&e.path()) else {
            CUT_LOOK.store(true, Ordering::Relaxed); // another Grids' copy, or a virus scan just now
            continue;
        };
        let mut t = String::new();
        let cut = f.read_to_string(&mut t).ok().and_then(|_| parse_copy_log(&t)).filter(|(srcs, dst)| cut_in_reach(srcs, dst));
        let age = f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        match cut {
            Some((srcs, dst)) => found.push((f, srcs, dst)),
            None if age.is_some_and(|a| a > Duration::from_secs(JOURNAL_DAYS * 24 * 3600)) => drop(CopyLog(f)),
            None => CUT_LOOK.store(true, Ordering::Relaxed), // the drive or share still out: at the next chance
        }
    }
    CUT.lock().unwrap_or_else(|e| e.into_inner()).append(&mut found);
}

// One cut-off copy in the question: "Trip and 2 more → E:\Backup".
pub(crate) fn cut_line(ko: bool, srcs: &[String], dst: &str) -> String {
    let more = match (ko, srcs.len()) {
        (_, 0 | 1) => String::new(),
        (true, n) => format!(" 등 {n}개"),
        (false, n) => format!(" and {} more", n - 1),
    };
    format!("{}{more} → {}", mid_cut(&srcs.first().map_or(String::new(), |s| short_name(s)), 40), mid_cut(dst, 60))
}

// Every status tick: asks once about all that were found, when the main window is in front with nothing open or held
// (a minimized or tray start: once it is shown). Stop removes the records only; the files stay as they are.
pub(crate) unsafe fn cut_copies_tick(main: HWND) {
    if CUT.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
        || !IsWindowVisible(main).as_bool()
        || IsIconic(main).as_bool()
        || GetActiveWindow() != main
        || !app_in_front()
        || net_held(main)
        || !tour_hwnd().0.is_null()
        || app(|a| !a.load_q.is_empty())
    {
        return;
    }
    const SHOWN: usize = 8;
    let cut = std::mem::take(&mut *CUT.lock().unwrap_or_else(|e| e.into_inner()));
    let ko = KO.load(Ordering::Relaxed);
    let mut lines: Vec<String> = cut.iter().take(SHOWN).map(|(_, srcs, dst)| cut_line(ko, srcs, dst)).collect();
    if cut.len() > SHOWN {
        lines.push(tr("and {n} more", "외 {n}건").replace("{n}", &(cut.len() - SHOWN).to_string()));
    }
    let head = tr("Copying was cut off last time", "지난번 복사가 중간에 끊겼습니다");
    let ask = tr(
        "Copy only what is missing or not whole? Windows asks before a file already there is replaced.",
        "빠졌거나 덜 복사된 것만 이어서 복사할까요? 이미 있는 파일을 바꿀 때는 Windows가 먼저 묻습니다.",
    );
    let stop = tr("Stop leaves the files as they are; Grids won't ask about this again.", "그만두면 파일은 그대로 두고 다시 묻지 않습니다.");
    let text = format!("{head}\n\n{}\n\n{ask}\n{stop}", lines.join("\n"));
    let go = ask_do(Some(main), "Grids", &text, tr("&Yes, resume", "이어서 복사(&Y)"), tr("&No, stop", "그만두기(&N)"), false, true);
    for (f, srcs, dst) in cut {
        if !go {
            drop(CopyLog(f));
            continue;
        }
        let (to, key) = (short_name(&dst), queue_key(&srcs, &dst, false));
        let label = turn_label(ko, ("Resume copying {n}", "이어서 복사 {n}"), srcs.len(), &dst);
        copy_job(key, label, tr("Looking for what is missing…", "빠진 파일을 찾는 중…"), move |go| {
            if !go {
                drop(CopyLog(f)); // the user's own cancel: not asked about again
                return Err(ERROR_CANCELLED.to_hresult().into());
            }
            // no cap: past one, the record would go with nothing copied
            let Some(plan) = compare(&srcs, &dst, usize::MAX, true) else {
                drop(f); // closed, not removed: the next start asks again
                let text = tr("Stopped comparing · nothing copied · Grids asks again on the next start", "비교를 멈춤 · 복사한 것 없음 · 다음에 켤 때 다시 물음");
                return Ok((text.to_string(), false));
            };
            let done = if plan.copy.is_empty() { Ok((false, 0)) } else { upd_copy(&plan.copy, &HashMap::new(), true) };
            // the drive went away before the answer: nothing copied, so the record stays and it is asked again
            // (by reach, not by what wasn't read: a folder denied or a source deleted would be asked about forever)
            if matches!(done, Ok((false, bad)) if bad == plan.copy.len()) && !cut_in_reach(&srcs, &dst) {
                drop(f); // closed, not removed; before CUT_LOOK, so the next look can open it
                CUT_LOOK.store(true, Ordering::Relaxed);
                let why = tr("not connected, nothing copied. Grids asks again once it is back", "연결되어 있지 않아 복사하지 못함. 다시 연결되면 또 묻습니다");
                return Ok((format!("{} → {to}: {why}", tr("Resumed copy", "이어서 복사")), true));
            }
            drop(CopyLog(f)); // over, however it went: removed
            let (aborted, bad) = done?;
            Ok(resume_text(ko, &to, &plan, aborted, bad))
        });
    }
}

// The status line's words when it is over: (text, warn). newer_text's would claim files left that this copies.
pub(crate) fn resume_text(ko: bool, to: &str, plan: &UpdPlan, aborted: bool, bad: usize) -> (String, bool) {
    let n = plan.copy.len().saturating_sub(bad);
    let mut s = match (ko, aborted, n) {
        (true, true, _) => format!("이어서 복사 → {to}: 끝 (일부 건너뜀 또는 취소)"),
        (false, true, _) => format!("Resumed copy → {to}: ended (some skipped or cancelled)"),
        (true, _, 0) => format!("이어서 복사 → {to}: 복사한 것 없음"),
        (false, _, 0) => format!("Resumed copy → {to}: nothing copied"),
        (true, ..) => format!("이어서 복사 → {to}: {n}개 복사"),
        (false, _, 1) => format!("Resumed copy → {to}: 1 item copied"),
        (false, ..) => format!("Resumed copy → {to}: {n} items copied"),
    };
    let parts: [(usize, &str, &str); 3] = [
        (plan.same, "{k} unchanged skipped", "같은 파일 {k}개 건너뜀"),
        (plan.odd, "{k} links or file / folder clashes skipped", "링크·파일/폴더 충돌 {k}개 건너뜀"),
        (plan.unread + bad, "{k} couldn't be read, skipped", "읽지 못한 {k}개 건너뜀"),
    ];
    for (k, en, kr) in parts.into_iter().filter(|p| p.0 > 0) {
        s += " · ";
        s += &if ko { kr } else { en }.replace("{k}", &k.to_string());
    }
    (s, aborted || plan.odd + plan.unread + bad > 0)
}

// ---------- ⇄ menu: the selection copied into the subfolders it sits in ----------
// Total Commander's copy out of a branch view with its paths kept, Directory Opus' from Flat View, xcopy /S: picks
// from several folders (a search's results) go to the same subfolders under the target, made as needed, so files of
// one name don't meet. The row shows only for such a selection.

pub(crate) const ID_KEEP_TO: usize = 818; // ⇄ menu: + pane index (818–833; 801–816 are ID_UNPACK_TO's)
pub(crate) const ID_KEEP_CHOOSE: usize = 840; // ⇄ menu: "Choose another folder…" of the same submenu

pub(crate) fn is_keep_pick(p: usize) -> bool {
    (ID_KEEP_TO..ID_KEEP_TO + MAXP).contains(&p) || p == ID_KEEP_CHOOSE
}

// The selection without repeats and without what a selected folder brings along anyway.
fn keep_tops(srcs: &[String]) -> Vec<&str> {
    let mut all = std::collections::HashSet::new();
    let firsts: Vec<(String, &str)> = srcs.iter().map(|s| (dir_key(s), s.as_str())).filter(|(k, _)| all.insert(k.clone())).collect();
    let inside = |key: &str| key.match_indices('\\').any(|(i, _)| all.contains(&key[..i]));
    firsts.iter().filter(|(k, _)| !inside(k)).map(|(_, s)| *s).collect()
}

// The folder the kept paths start from: the one searched (`here`, a search's address) when everything picked is under
// it, else the deepest folder all the picks' own folders share. None: nothing shared (two drives).
pub(crate) fn keep_base(here: &str, srcs: &[String]) -> Option<String> {
    let tops = keep_tops(srcs);
    let under = |base: &str, p: &str| into_itself(&[dir_key(base)], p);
    if let Some(root) = search_folder(here).filter(|r| tops.iter().all(|t| under(r, t) && !same_dir(r, t))) {
        return Some(root);
    }
    let mut dirs = tops.iter().map(|t| Path::new(t).parent());
    let mut base = dirs.next()??;
    for d in dirs {
        let d = d?.to_string_lossy();
        while !under(&base.to_string_lossy(), &d) {
            base = base.parent()?;
        }
    }
    Some(base.to_string_lossy().into_owned())
}

#[derive(Debug, Default)]
pub(crate) struct KeepPlan {
    pub(crate) copy: Vec<(PathBuf, PathBuf)>, // (source, the target's folder it goes into), by that folder
    pub(crate) dirs: Vec<PathBuf>,            // subfolders to make, relative to the target, each parent first
    pub(crate) left: usize,                   // folders that would land in themselves: left out
}

// `base` is keep_base's: every pick is under it.
pub(crate) fn keep_plan(base: &str, srcs: &[String], dst: &Path) -> KeepPlan {
    let (mut plan, mut dirs) = (KeepPlan::default(), std::collections::BTreeSet::new());
    let depth = Path::new(base).components().count(); // by names, not bytes: the two may differ in case
    for t in keep_tops(srcs) {
        let rel: PathBuf = Path::new(t).parent().map(|d| d.components().skip(depth).collect()).unwrap_or_default();
        let to = if rel.as_os_str().is_empty() { dst.to_path_buf() } else { dst.join(&rel) };
        if into_itself(&[dir_key(t)], &to.to_string_lossy()) {
            plan.left += 1; // C:\p\a\a (from C:\p) sent to C:\p\a
            continue;
        }
        dirs.extend(rel.ancestors().filter(|a| !a.as_os_str().is_empty()).map(Path::to_path_buf));
        plan.copy.push((PathBuf::from(t), to));
    }
    plan.copy.sort_by(|a, b| a.1.cmp(&b.1));
    plan.dirs = dirs.into_iter().collect();
    plan
}

// Makes the subfolders, then the copy: (what make_tree made, aborted, items not copied for want of a folder or a path).
unsafe fn keep_copy(plan: &mut KeepPlan, dst: &Path) -> Result<(SkelMade, bool, usize)> {
    let (made, all) = (make_tree(dst, &plan.dirs), plan.copy.len());
    if made.clash + made.failed > 0 {
        // a file by a folder's name would be taken for the folder to copy into
        let gone: std::collections::HashSet<PathBuf> = plan.dirs.iter().map(|d| dst.join(d)).filter(|d| !d.is_dir()).collect();
        plan.copy.retain(|(_, to)| !gone.contains(to));
    }
    let cut = all - plan.copy.len();
    let (aborted, bad) = match upd_copy(&plan.copy, &HashMap::new(), true) {
        Err(e) if is_cancel(e.code()) => (true, 0), // said all the same: the folders made stay
        done => done?,
    };
    Ok((made, aborted, plan.left + cut + bad))
}

// The status line's words when it is over: (text, warn). `n` items copied: not claimed after a skip or cancel.
pub(crate) fn keep_text(ko: bool, to: &str, base: &str, n: usize, m: &SkelMade, aborted: bool, bad: usize) -> (String, bool) {
    let mut s = match (ko, aborted, n) {
        (true, true, _) => format!("구조째 복사 → {to}: 끝 (일부 건너뜀 또는 취소)"),
        (false, true, _) => format!("With subfolders → {to}: ended (some skipped or cancelled)"),
        (true, ..) => format!("구조째 복사 → {to}: {n}개"),
        (false, _, 1) => format!("With subfolders → {to}: 1 item copied"),
        (false, ..) => format!("With subfolders → {to}: {n} items copied"),
    };
    let dirs = m.made + m.there;
    if !aborted && dirs > 0 {
        s += &match (ko, dirs) {
            (true, _) => format!(" · 하위 폴더 {dirs}개"),
            (false, 1) => " · 1 subfolder".to_string(),
            (false, _) => format!(" · {dirs} subfolders"),
        };
    }
    s += &if ko { format!(" (기준: {base})") } else { format!(" (from: {base})") };
    let unmade = m.clash + m.failed;
    if unmade > 0 {
        s += &if ko { format!(" · 폴더 {unmade}개는 만들지 못함") } else { format!(" · folders that couldn't be made: {unmade}") };
    }
    if bad > 0 {
        s += &if ko { format!(" · {bad}개는 복사하지 못함") } else { format!(" · items that couldn't be copied: {bad}") };
    }
    if aborted && m.made > 0 {
        s += if ko { " · 남은 빈 폴더: ⇄ 빈 폴더 지우기" } else { " · empty folders left: ⇄ Remove empty folders" };
    }
    (s, aborted || unmade + bad > 0)
}

// The ⇄ menu's entry, only for a search's results or picks from two folders or more (grey: they share no folder).
pub(crate) unsafe fn keep_menu(menu: HMENU, src: usize, picked: &std::result::Result<Vec<String>, Pick>, others: &[(usize, HSTRING, String)]) {
    let Ok(srcs) = picked else { return };
    let here = app(|a| a.s.paths[src].clone());
    if search_query(&here).is_none() && srcs.windows(2).all(|w| Path::new(&w[0]).parent() == Path::new(&w[1]).parent()) {
        return;
    }
    let base = keep_base(&here, srcs);
    folder_sub(menu, base.is_some(), base.as_deref().unwrap_or_default(), picked, others, (ID_KEEP_TO, ID_KEEP_CHOOSE), M_KEEP);
}

// Picked from the ⇄ menu: checked again (folder_target, against the folder the paths start from), then on a worker.
pub(crate) unsafe fn keep_pick(src: usize, p: usize, picked: std::result::Result<Vec<String>, Pick>, others: &[(usize, HSTRING, String)]) {
    let here = app(|a| a.s.paths[src].clone());
    let Some((srcs, base)) = picked.ok().and_then(|s| keep_base(&here, &s).map(|b| (s, b))) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let Some(dst) = folder_target(src, &base, p, (ID_KEEP_TO, ID_KEEP_CHOOSE), &srcs, others, copy_why()) else { return };
    let (ko, to, key) = (KO.load(Ordering::Relaxed), short_name(&dst), queue_key(&srcs, &dst, false));
    let label = turn_label(ko, ("Copy {n} with the subfolders", "하위 폴더 구조째 복사 {n}"), srcs.len(), &dst);
    copy_job(key, label, tr("Copying with the subfolders…", "하위 폴더 구조째 복사 중…"), move |go| {
        if !go {
            return Err(ERROR_CANCELLED.to_hresult().into());
        }
        let mut plan = keep_plan(&base, &srcs, Path::new(&dst));
        let all = plan.copy.len() + plan.left;
        let (made, aborted, bad) = keep_copy(&mut plan, Path::new(&dst))?;
        Ok(keep_text(ko, &to, &short_name(&base), all - bad, &made, aborted, bad))
    });
}

// The photo's date taken (EXIF) or the video's (video_made), as a local date; None when it has none. COM must be on in
// the calling thread (also batch rename's date rule, rename.rs read_taken).
pub(crate) unsafe fn date_taken(path: &str) -> Option<[u16; 6]> {
    date_taken_ft(path).map(local_date).filter(|d| d[0] != 0)
}

// The same date taken as a UTC FILETIME, before any local conversion: a photo's as the shell gives it (the moment
// Explorer's Date taken shows), a video's own. What "Photos, videos: to the date taken" writes (touch.rs).
pub(crate) unsafe fn date_taken_ft(path: &str) -> Option<u64> {
    if !photo_ext(path) {
        return video_made(&mut std::fs::File::open(path).ok()?);
    }
    let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
    let ft = item.GetFileTime(&PKEY_Photo_DateTaken).ok()?;
    let ft = (ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64;
    (ft != 0).then_some(ft)
}

// When an MP4 / MOV / 3GP file says it was made (a UTC FILETIME): the time in moov's mvhd box, what Explorer shows as
// Media created. Box headers are read and their contents skipped, so a big video takes a few short reads. None: no
// such file, cut off, or no time a camera would write (0, before 1990, after tomorrow).
// shortcut: a camera that writes its local time there, not UTC, comes out hours off, as it does in Explorer.
pub(crate) fn video_made(f: &mut (impl Read + Seek)) -> Option<u64> {
    // the n bytes at `at` as a big-endian number, never past `end`
    fn be(f: &mut (impl Read + Seek), at: u64, n: usize, end: u64) -> Option<u64> {
        at.checked_add(n as u64).filter(|&e| e <= end)?;
        let mut b = [0; 8];
        f.seek(SeekFrom::Start(at)).ok()?;
        f.read_exact(&mut b[8 - n..]).ok()?;
        Some(u64::from_be_bytes(b))
    }
    let (mut at, mut end) = (0, f.seek(SeekFrom::End(0)).ok()?);
    for _ in 0..1000 {
        // a 32-bit size and the name; size 1: a 64-bit one follows, size 0: up to the end
        let head = be(f, at, 8, end)?;
        let (mut size, mut body) = (head >> 32, at + 8);
        if size == 1 {
            size = be(f, body, 8, end)?;
            body += 8;
        }
        let next = if size == 0 { end } else { at.checked_add(size).filter(|n| (body..=end).contains(n))? };
        match &(head as u32).to_be_bytes() {
            b"moov" => (at, end) = (body, next),
            b"mvhd" => {
                let wide = match be(f, body, 1, next)? {
                    0 => 4,
                    1 => 8,
                    _ => return None,
                };
                // seconds since 1904, FILETIME since 1601
                let ft = be(f, body + 4, wide, next)?.checked_add(9_561_628_800)?.checked_mul(10_000_000)?;
                let (y1990, day) = (122_756_256_000_000_000, 864_000_000_000);
                return (y1990..=time_ft(std::time::SystemTime::now()) + day).contains(&ft).then_some(ft);
            }
            _ => at = next,
        }
    }
    None
}

// One shell operation for every file, each into its own folder: one progress window, one undo record.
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
    fn pairs_go_by_the_photos_date() {
        let (shot, other, copied) = ([2024, 7, 14, 9, 12, 0], [2023, 1, 2, 0, 0, 0], [2026, 12, 31, 10, 0, 0]);
        let dates = |files: &[(&str, Option<[u16; 6]>)]| {
            pair_dates(&files.iter().map(|&(n, taken)| (format!("C:\\Pics\\{n}"), taken, copied)).collect::<Vec<_>>())
        };
        // a Live Photo, raw + XMP in both spellings (the second by its second key), an edited JPG that lost its date
        for (photo, with) in [
            ("IMG_1.HEIC", "IMG_1.MOV"),
            ("IMG_1.CR3", "IMG_1.xmp"),
            ("IMG_1.CR3", "IMG_1.CR3.xmp"),
            ("IMG_1.CR3", "IMG_1.JPG"),
            ("IMG_1.HEIC", "img_1.mov"),
        ] {
            assert_eq!(dates(&[(photo, Some(shot)), (with, None)]), [shot, shot], "{with}");
            assert_eq!(dates(&[(with, None), (photo, Some(shot))]), [shot, shot], "{with} first");
        }
        // an empty date taken is none; an online-only photo (its date not read) goes with the local one of its name
        assert_eq!(dates(&[("a.jpg", Some([0; 6])), ("a.mov", None)]), [copied, copied]);
        assert_eq!(dates(&[("a.jpg", Some([0; 6])), ("a.heic", Some(shot))]), [shot, shot]);
        assert_eq!(dates(&[("a.heic", None), ("a.jpg", Some(shot))]), [shot, shot]);
        // no pair: the date modified, also for photos of one name with no date taken between them
        assert_eq!(dates(&[("IMG_1.HEIC", Some(shot)), ("IMG_10.MOV", None), ("report.docx", None)]), [shot, copied, copied]);
        assert_eq!(dates(&[("a.jpg", None), ("a.cr3", None)]), [copied, copied]);
        // two photos of one name keep their own dates, the rest go with the one listed first
        assert_eq!(dates(&[("a.mov", None), ("a.jpg", Some(other)), ("a.heic", Some(shot))]), [other, other, shot]);
        // a date modified that couldn't be read: the photo's folder all the same
        let unread = [("C:\\a.jpg".to_string(), Some(shot), copied), ("C:\\a.mov".to_string(), None, [0; 6])];
        assert_eq!(pair_dates(&unread), [shot, shot]);
        // a video: its photo's date first (a Live Photo stays together), then its own, then the date modified
        for two in [[("a.heic", Some(shot)), ("a.mov", Some(other))], [("a.mov", Some(other)), ("a.heic", Some(shot))]] {
            assert_eq!(dates(&two), [shot, shot], "{two:?}");
        }
        assert_eq!(dates(&[("a.mp4", Some(shot)), ("b.mp4", None), ("c.mp4", Some([0; 6]))]), [shot, copied, copied]);
        // the files beside a video go with it, unless a photo of the name says otherwise
        assert_eq!(dates(&[("D_1.SRT", None), ("D_1.MP4", Some(shot)), ("D_1.THM", None), ("D_1.ko.srt", None)]), [shot; 4]);
        assert_eq!(dates(&[("a.mp4", Some(other)), ("a.xmp", None), ("a.jpg", Some(shot))]), [shot; 3]);
        assert_eq!(dates(&[("a.mp4", Some(other)), ("a.jpg", None)]), [other, other]);
    }

    #[test]
    fn video_made_times() {
        let boxed = |name: &[u8], body: &[u8]| [&(body.len() as u32 + 8).to_be_bytes()[..], name, body].concat();
        // the same with a 64-bit size, and with size 0 (to the end)
        let boxed64 = |name: &[u8], body: &[u8]| [&[0, 0, 0, 1][..], name, &(body.len() as u64 + 16).to_be_bytes(), body].concat();
        let to_end = |name: &[u8], body: &[u8]| [&[0; 4][..], name, body].concat();
        let v0 = |t: u32| boxed(b"mvhd", &[&[0; 4][..], &t.to_be_bytes(), &[0; 92]].concat());
        let v1 = |t: u64| boxed(b"mvhd", &[&[1, 0, 0, 0][..], &t.to_be_bytes(), &[0; 100]].concat());
        // 2024-07-14 00:12:00 UTC, in seconds since 1904 and as a FILETIME
        let (t, ft) = (3_803_760_720u32, 133_653_895_200_000_000);
        let (ftyp, mdat) = (boxed(b"ftyp", b"isom"), boxed(b"mdat", &[7; 50]));
        let moov = boxed(b"moov", &v0(t));
        let now = (time_ft(std::time::SystemTime::now()) / 10_000_000 - 9_561_628_800) as u32;
        let cases: Vec<(&str, Vec<u8>, Option<u64>)> = vec![
            ("moov first", [&ftyp[..], &moov, &mdat].concat(), Some(ft)),
            ("moov last", [&ftyp[..], &mdat, &moov].concat(), Some(ft)),
            ("version 1", [&ftyp[..], &boxed(b"moov", &v1(t as u64))].concat(), Some(ft)),
            ("64-bit sizes", [&ftyp[..], &boxed64(b"mdat", &[7; 50]), &boxed64(b"moov", &v0(t))].concat(), Some(ft)),
            ("moov to the end", [&ftyp[..], &to_end(b"moov", &v0(t))].concat(), Some(ft)),
            ("another box before mvhd", boxed(b"moov", &[boxed(b"free", b""), v0(t)].concat()), Some(ft)),
            ("video data cut off after moov", [&moov[..], &mdat[..20]].concat(), Some(ft)),
            ("video data to the end", [&ftyp[..], &to_end(b"mdat", &moov)].concat(), None),
            ("cut off in moov", moov[..moov.len() - 1].to_vec(), None),
            ("cut off in a header", [&ftyp[..], &moov[..5]].concat(), None),
            ("mvhd longer than moov", [&boxed(b"moov", &v0(t)[..14])[..], &[0; 99]].concat(), None),
            ("mvhd too short for its time", [&boxed(b"moov", &boxed(b"mvhd", &[0; 6]))[..], &[200; 99]].concat(), None),
            ("a size under the header's", [&[0, 0, 0, 7][..], b"free", &moov].concat(), None),
            ("a 64-bit size under the header's", [&[0, 0, 0, 1][..], b"free", &15u64.to_be_bytes(), &moov].concat(), None),
            ("a 64-bit size that overflows", [&ftyp[..], &[0, 0, 0, 1], b"free", &u64::MAX.to_be_bytes(), &moov].concat(), None),
            ("an unknown version", boxed(b"moov", &boxed(b"mvhd", &[9; 100])), None),
            ("no time", boxed(b"moov", &v0(0)), None),
            ("before 1990", boxed(b"moov", &v0(2_713_996_799)), None),
            ("1990", boxed(b"moov", &v0(2_713_996_800)), Some(122_756_256_000_000_000)),
            ("in two days", boxed(b"moov", &v0(now + 2 * 86_400)), None),
            ("a time that overflows", boxed(b"moov", &v1(u64::MAX)), None),
            ("no moov", [&ftyp[..], &mdat].concat(), None),
            ("too many boxes", [boxed(b"free", b"").repeat(1000), moov.clone()].concat(), None),
            ("text", b"not a video, whatever its name says".to_vec(), None),
            ("empty", Vec::new(), None),
        ];
        for (what, bytes, want) in cases {
            assert_eq!(video_made(&mut std::io::Cursor::new(bytes)), want, "{what}");
        }
        // a real file, by its extension
        let p = std::env::temp_dir().join(format!("grids-test-{}-made.MP4", std::process::id()));
        std::fs::write(&p, [&ftyp[..], &mdat, &moov].concat()).unwrap();
        let got = unsafe { (date_taken_ft(&p.to_string_lossy()), date_taken(&p.to_string_lossy())) };
        _ = std::fs::remove_file(&p);
        assert_eq!(got, (Some(ft), Some(local_date(ft))));
        assert!(["a.mp4", r"C:\v\A.MOV", "a.m4v", "a.3GP", "a.jpg"].iter().all(|f| shot_ext(f)));
        assert!(["a.avi", "a.mkv", "a.txt", "mp4", r"C:\a.mp4\noext"].iter().all(|f| !shot_ext(f)) && !photo_ext("a.mp4"));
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
        assert!(is_shell_pick(ID_ORG_NAME) && is_org_pick(ID_ORG_NAME) && org_level(ID_ORG_NAME) == ORG_NAME);
        assert!(!is_org_pick(ID_ORG_NAME - 1) && !is_org_pick(ID_ORG_NAME + 1) && !is_photo_pick(ID_ORG_NAME) && !is_touch_pick(ID_ORG_NAME));
        assert_eq!((0..PARTS.len()).map(|k| org_level(ID_ORG_PART + k)).collect::<Vec<_>>(), [6, 7, 8, 9, 10]);
        assert!((0..PARTS.len()).all(|k| is_shell_pick(ID_ORG_PART + k)) && !is_org_pick(ID_ORG_PART - 1) && !is_org_pick(ID_ORG_PART + PARTS.len()));
        assert!(is_shell_pick(ID_ORG_MATCH) && is_org_pick(ID_ORG_MATCH) && org_level(ID_ORG_MATCH) == ORG_MATCH && !is_wall_pick(ID_ORG_MATCH));
        assert!(!is_org_pick(ID_ORG_MATCH - 1) && !is_org_pick(ID_ORG_MATCH + 1) && ![ID_FETCH, ID_TC_KEYS].contains(&ID_ORG_MATCH));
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
        let plan = empty_plan(&root, EMPTY_CAP, &mut |_| false);
        let tops: Vec<(String, usize)> = plan.tops.iter().map(|(p, n)| (p.strip_prefix(&root).unwrap().to_string_lossy().into_owned(), *n)).collect();
        assert_eq!(tops, [("a".to_string(), 3), (r"e\f".into(), 1), ("h".into(), 1)]);
        assert!(!plan.partial && plan.total() == 5);
        assert!(still_empty(&root.join("a")) && !still_empty(&root.join("e")) && !still_empty(&root.join(".git")));
        // the pane's own folder is never on the list, even when empty
        assert!(empty_plan(&root.join("h"), EMPTY_CAP, &mut |_| false).tops.is_empty());
        // the cap: a\b\c is 3 items; stopping at 2 leaves the whole chain alone
        let chain = root.join("a");
        assert_eq!(empty_plan(&chain, 1, &mut |_| false).tops.len(), 0);
        assert!(empty_plan(&chain, 1, &mut |_| false).partial);
        let two = empty_plan(&chain, 2, &mut |_| false);
        assert_eq!((two.tops.len(), two.partial), (1, false)); // b (with c), all seen
        let short = empty_plan(&root, 4, &mut |_| false);
        assert!(short.partial && short.tops.iter().all(|(p, _)| still_empty(p)));
        _ = unsafe { SetFileAttributesW(&HSTRING::from(root.join(".git").as_os_str()), FILE_ATTRIBUTE_NORMAL) };
        _ = std::fs::remove_dir_all(&root);
    }

    // The three looks of tidy, stopped at the third item: none goes on through the other folders, and each says it saw only
    // a part. The check right before a delete doesn't listen to the Stop row.
    #[test]
    fn tidy_look_stops() {
        type Stop<'a> = &'a mut dyn FnMut(usize) -> bool;
        let root = std::env::temp_dir().join(format!("grids-tidystop-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        for k in 0..30 {
            std::fs::create_dir_all(root.join(format!(r"d{}\e{k}", k % 5))).unwrap(); // 5 folders, 6 empty ones in each
        }
        let empty = |stop: Stop| empty_plan(&root, EMPTY_CAP, stop).partial;
        let junk = |stop: Stop| junk_plan(&root, EMPTY_CAP, stop).partial;
        let loose = |stop: Stop| loose_names(&root, 0, EMPTY_CAP, &mut 0, &mut Vec::new(), stop);
        for (what, look) in [("empty", &empty as &dyn Fn(Stop) -> bool), ("junk", &junk), ("loose", &loose)] {
            let mut last = 0;
            let partial = look(&mut |n| {
                last = n;
                n >= 3
            });
            // one more at most: the folder above asks again before it leaves
            assert!(partial && (3..=4).contains(&last), "{what}: {partial} {last}");
            let partial = look(&mut |n| {
                last = n;
                false
            });
            assert_eq!((partial, last), (false, 35), "{what}");
        }
        // a folder seen halfway isn't taken for an empty one
        assert!(empty_plan(&root, EMPTY_CAP, &mut |n| n >= 3).tops.iter().all(|(p, _)| p.parent() != Some(root.as_path())));
        TIDY_STOP.store(true, Ordering::SeqCst);
        let still = still_empty(&root.join("d0"));
        TIDY_STOP.store(false, Ordering::SeqCst);
        assert!(still);
        _ = std::fs::remove_dir_all(&root);
    }

    // The progress line names the key its own Stop row has in the ⇄ menu.
    #[test]
    fn tidy_look_words() {
        assert_eq!(look_text(false, ID_EMPTY, 12345), "Looking for empty folders · 12,345 checked · Ctrl+M, E stops it");
        assert_eq!(look_text(true, ID_EMPTY, 12345), "빈 폴더 찾는 중 · 12,345개 확인 · Ctrl+M, E로 중지");
        for (id, stop) in [(ID_EMPTY, M_EMPTY_STOP), (ID_JUNK, M_JUNK_STOP), (ID_COMPOSE, M_COMPOSE_STOP), (ID_EXTRA_TO, M_EXTRA_STOP), (ID_MOVED_TO, M_MOVED_STOP)] {
            for (ko, label) in [(false, stop.0), (true, stop.1)] {
                let key = label.split_once('&').unwrap().1[..1].to_uppercase();
                assert!(look_text(ko, id, 0).contains(&format!("Ctrl+M, {key}")), "{label}");
            }
        }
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
    fn junk_file_kinds() {
        let kind = |name: &str, size: u64, mark: bool| junk_kind(name, size, || mark);
        assert_eq!(kind(".DS_Store", 6148, false), Some(0));
        assert_eq!(kind("._사진.jpg", 4096, true), Some(1));
        assert_eq!(kind("._메모.txt", 120, false), None); // the user's own file by such a name
        assert_eq!(kind("._clipping", 4097, true), None); // a real resource fork
        for n in ["Thumbs.db", "thumbs.db", "ehthumbs.db", "ehthumbs_vista.db"] {
            assert_eq!(kind(n, 90_000, false), Some(2), "{n}");
        }
        assert_eq!(kind("~$보고서.docx", 162, false), Some(3));
        assert_eq!(kind("~$sheet.XLSX", 165, false), Some(3));
        assert_eq!(kind("~$보고서.docx", 1025, false), None); // a real document
        for n in ["~$note.txt", "~$docx", "desktop.ini", "DS_Store", ".DS_Store.txt", "my Thumbs.db", "a.docx", ""] {
            assert_eq!(kind(n, 100, true), None, "{n}");
        }
        assert!(is_shell_pick(ID_JUNK) && is_shell_pick(ID_COMPOSE) && !is_shell_pick(ID_COMPOSE + 1));
    }

    #[test]
    fn junk_file_plan() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL};
        let root = std::env::temp_dir().join(format!("grids-junk-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        for d in [r"a\b", "hid", r"w\.git"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let file = |p: &str, data: &[u8]| std::fs::write(root.join(p), data).unwrap();
        let attr = |p: &str, a| unsafe { SetFileAttributesW(&HSTRING::from(root.join(p).as_os_str()), a).unwrap() };
        file(r"a\.DS_Store", b"x");
        attr(r"a\.DS_Store", FILE_ATTRIBUTE_HIDDEN); // a hidden file is found, a hidden folder not entered
        file(r"a\b\._p.jpg", &[0, 5, 0x16, 7, 0, 2]);
        file(r"a\b\._mine.txt", b"my own words");
        file(r"a\b\~$r.docx", &[0; 162]);
        file("desktop.ini", b"x");
        file("Thumbs.db", b"xx");
        file(r"hid\.DS_Store", b"x");
        attr("hid", FILE_ATTRIBUTE_HIDDEN);
        file(r"w\.git\.DS_Store", b"x");
        let plan = junk_plan(&root, EMPTY_CAP, &mut |_| false);
        let got: Vec<(String, u64, usize)> = plan.files.iter().map(|f| (f.path.strip_prefix(&root).unwrap().to_string_lossy().into_owned(), f.size, f.kind)).collect();
        assert_eq!(got, [(r"a\.DS_Store".to_string(), 1, 0), (r"a\b\._p.jpg".into(), 6, 1), (r"a\b\~$r.docx".into(), 162, 3), ("Thumbs.db".into(), 2, 2)]);
        assert!(!plan.partial && plan.files.iter().all(still_junk));
        assert!(junk_plan(&root, 2, &mut |_| false).partial);
        // open somewhere (a document being edited): stays; changed since: stays
        let held = std::fs::File::open(&plan.files[2].path).unwrap();
        assert!(!still_junk(&plan.files[2]));
        drop(held);
        assert!(still_junk(&plan.files[2]));
        file(r"a\b\._p.jpg", b"mine!!"); // same size, no mark
        file("Thumbs.db", b"xxx");
        assert!(!still_junk(&plan.files[1]) && !still_junk(&plan.files[3]));
        attr("hid", FILE_ATTRIBUTE_NORMAL);
        _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn junk_file_words() {
        let root = Path::new(r"E:\p");
        let f = |name: &str, size, kind| JunkFile { path: root.join(name), size, kind };
        let plan = JunkPlan { files: vec![f(".DS_Store", 1024, 0), f(r"s\._a.jpg", 512, 1), f(r"s\._b.jpg", 512, 1)], partial: false };
        let ko = junk_ask_text(true, &plan, root, false);
        assert!(ko.starts_with("찌꺼기 파일 3개(2.0 KB)를 휴지통으로 보낼까요?\n\n.DS_Store (맥 폴더 보기 설정): 1개\n._ 파일 (맥이 함께 남긴 정보): 2개\n\n.DS_Store\ns\\._a.jpg\ns\\._b.jpg\n\n맥에서 붙인 태그·메모가 사라집니다.\n"), "{ko}");
        assert!(ko.contains("경고합니다") && !ko.contains("Thumbs.db") && !ko.contains("20만"));
        assert!(junk_ask_text(false, &plan, root, false).starts_with("Send 3 junk files (2.0 KB) to the Recycle Bin?\n"));
        // no Recycle Bin there: said first
        assert!(junk_ask_text(true, &plan, root, true).starts_with("찌꺼기 파일 3개(2.0 KB)를 영구 삭제합니다(되돌릴 수 없음)."));
        assert!(junk_ask_text(false, &plan, root, true).starts_with("Delete 3 junk files (2.0 KB) for good? This can't be undone."));
        assert!(no_bin(r"\\nas\share\p"));
        let plan = JunkPlan { files: (0..5).map(|k| f(&format!(r"{k}\Thumbs.db"), 1, 2)).collect(), partial: true };
        let en = junk_ask_text(false, &plan, root, false);
        assert!(en.contains("\n3\\Thumbs.db\n…\n") && !en.contains("4\\Thumbs.db") && !en.contains("Mac") && en.ends_with("only part of this folder was checked."), "{en}");
        assert_eq!(junk_done_text(true, 37, 2048, 0), "찌꺼기 파일 37개(2.0 KB)를 지움 (휴지통으로 갔으면 Ctrl+Z로 되돌리기) · 남은 빈 폴더는 ⇄ 메뉴 E로");
        assert_eq!(junk_done_text(false, 1, 10, 2), "Removed 1 junk file (10 B) (Ctrl+Z brings it back from the Recycle Bin) · 2 left (in use, say) · folders left empty: ⇄ menu, E");
        assert_eq!(junk_done_text(true, 0, 0, 1), "지운 찌꺼기 파일 없음 · 1개는 남음 (사용 중 등)");
    }

    // 한글.txt as a Mac stores it
    const LOOSE: &str = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF}.txt";

    #[test]
    fn extra_in_backup() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_FLAG_BACKUP_SEMANTICS};
        let root = std::env::temp_dir().join(format!("grids-extra-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        let (b, o) = (root.join("backup"), root.join("original"));
        let file = |p: PathBuf, data: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, data).unwrap();
        };
        for p in ["keep.txt", r"sub\k.txt", "한글.txt", "Case.TXT", r"clash\x.txt", "new.txt"] {
            file(o.join(p), "1");
        }
        for p in ["keep.txt", r"sub\k.txt", LOOSE, "case.txt", "clash", r"gone\2.txt", r"gone\in\1.txt", r"hid\y.txt", r"hid\Thumbs.db"] {
            file(b.join(p), "1");
        }
        file(b.join(r"sub\old.txt"), "333");
        unsafe { SetFileAttributesW(&HSTRING::from(b.join(r"hid\Thumbs.db").as_os_str()), FILE_ATTRIBUTE_HIDDEN).unwrap() };
        let look = || extra_plan(&b, &o, EMPTY_CAP, &mut |_| false);
        let rel = |plan: &ExtraPlan| plan.items.iter().map(|x| (x.path.strip_prefix(&b).unwrap().to_string_lossy().into_owned(), x.files, x.dirs, x.size)).collect::<Vec<_>>();
        let (gone, old) = (("gone".to_string(), 2, 1, 2), (r"sub\old.txt".to_string(), 1, 0, 3));
        let plan = look();
        assert_eq!(rel(&plan), [gone.clone(), old.clone()]);
        // keep, k, the split-up name and the other case are pairs; the file named as a folder there is neither
        assert_eq!((plan.both, plan.new, plan.kept, plan.unread, plan.apart, plan.cut), (4, 1, 1, 0, false, false));
        // a folder of the original that can't be read: all of its branch stays
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(o.join("sub")).unwrap();
        let shut = look();
        drop(held);
        assert_eq!((rel(&shut), shut.unread), (vec![gone.clone()], 1));
        // back in the original, or changed in the backup, since the question: not alike at the second look
        file(o.join(r"sub\old.txt"), "333");
        assert_eq!(rel(&look()), [gone]);
        file(b.join(r"gone\3.txt"), "1");
        assert!(!look().items.contains(&plan.items[0]));
        // the wrong pane, one that isn't there, the cap and a stop: nothing to remove
        let wrong = extra_plan(&b.join("gone"), &o, EMPTY_CAP, &mut |_| false);
        assert!(wrong.apart && wrong.items.is_empty());
        let none = extra_plan(&b, &root.join("unplugged"), EMPTY_CAP, &mut |_| false);
        assert!(none.unread == 1 && none.items.is_empty());
        let (cap, stop) = (extra_plan(&b, &o, 9, &mut |_| false), extra_plan(&b, &o, EMPTY_CAP, &mut |n| n >= 20));
        assert!(cap.cut && cap.items.is_empty() && stop.cut && stop.items.is_empty());
        assert!(far_apart(&b, &o) && !far_apart(&b, &b) && !far_apart(&b, &b.join("gone")) && !far_apart(&b.join("sub"), &b) && !far_apart(&b, &root.join("unplugged")));
        _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn extra_words() {
        let (root, orig) = (Path::new(r"E:\b"), Path::new(r"D:\a"));
        let x = |p: &str, dir: bool, files: usize| Extra { path: root.join(p), dir, files, dirs: 0, size: 1024, stamp: 0 };
        let plan = ExtraPlan { items: vec![x("old", true, 31), x(r"s\x.txt", false, 1)], both: 1200, new: 3, kept: 2, ..Default::default() };
        let ko = extra_ask_text(true, &plan, root, orig, false);
        assert!(ko.starts_with("원본에 없는 항목 2개(2.0 KB)를 휴지통으로 보낼까요?\n\n지울 폴더: E:\\b\n원본 폴더: D:\\a\n양쪽에 다 있는 파일: 1,200개\n\nold\\ (파일 31개)\ns\\x.txt\n\n아직 백업 안 된 항목 3개: 먼저"), "{ko}");
        assert!(ko.contains("\n숨김·링크·온라인 전용이거나 그런 것이 든 2개는 그대로 둠\n휴지통이 없는") && !ko.contains('…'), "{ko}");
        assert!(ko.contains(&menu_shown(M_NEWER.1)["선택한 항목의 ".len()..]), "the copy's name as on the menu");
        let en = extra_ask_text(false, &plan, root, orig, true);
        assert!(en.starts_with("Delete 2 items the original no longer has (2.0 KB) for good? This can't be undone.\n\nRemove from: E:\\b\nOriginal: D:\\a\n"), "{en}");
        assert!(en.ends_with("This drive has no Recycle Bin."), "{en}");
        let many = ExtraPlan { items: (0..7).map(|k| x(&format!("f{k}"), false, 1)).collect(), ..Default::default() };
        let en = extra_ask_text(false, &many, root, orig, false);
        assert!(en.contains("\nf5\n…\n") && !en.contains("f6") && !en.contains("backed up") && !en.contains("kept"), "{en}");
        assert_eq!(extra_done_text(true, 12, 340 << 20, 2, &many), "원본에 없는 항목 12개(340.0 MB)를 지움 · 2개는 남음");
        assert_eq!(extra_done_text(false, 1, 10, 0, &plan), "Removed 1 item the original no longer has (10 B) · 2 kept: hidden, link or online-only, or folders holding such");
        assert_eq!(extra_none_text(true, &ExtraPlan::default()), ("원본에 없는 항목 없음".to_string(), false));
        assert!(extra_none_text(false, &ExtraPlan { new: 1, unread: 1, ..Default::default() }).0.starts_with("Nothing here that the original lacks · Not backed up yet: 1."));
        for (plan, word) in [(ExtraPlan { apart: true, ..Default::default() }, "서로 다른"), (ExtraPlan { cut: true, ..Default::default() }, "20만")] {
            let (text, warn) = extra_none_text(true, &plan);
            assert!(warn && text.contains(word), "{text}");
        }
    }

    #[test]
    fn composed_names() {
        for (from, to) in [
            (LOOSE, "한글.txt"),
            ("\u{1100}\u{1161}\u{1102}\u{1161} 1", "가나 1"),
            ("가\u{11A8}", "각"), // the final consonant alone was apart
            ("cafe\u{301}.txt", "caf\u{E9}.txt"),
            ("\u{304B}\u{3099}", "\u{304C}"),
            // only the split-up part changes: a compatibility hanja and the Kelvin sign stay
            ("\u{F914}\u{1112}\u{1161}", "\u{F914}하"),
            ("\u{212A} e\u{301} \u{F914}", "\u{212A} \u{E9} \u{F914}"),
        ] {
            assert_eq!(composed(from).as_deref(), Some(to), "{from:?}");
        }
        for same in ["한글.txt", "report.txt", "ㅋㅋ", "caf\u{E9}", "\u{F914}", "\u{212A}", "\u{1112}", "x\u{301}", ""] {
            assert_eq!(composed(same), None, "{same:?}");
        }
    }

    #[test]
    fn compose_on_disk() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL};
        let root = std::env::temp_dir().join(format!("grids-compose-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        let apart = "\u{1100}\u{1161}"; // 가
        let inner = format!(r"{apart}\{apart}");
        for d in [inner.as_str(), "hid", r"w\.git", "both"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let file = |dir: &str, name: &str, data: &str| std::fs::write(root.join(dir).join(name), data).unwrap();
        file(&inner, LOOSE, "deep");
        file(apart, LOOSE, "mid");
        file("hid", LOOSE, "x");
        file(r"w\.git", LOOSE, "x");
        file("w", LOOSE, "a hidden file");
        file("both", LOOSE, "apart");
        file("both", "한글.txt", "joined");
        let attr = |p: PathBuf, a| unsafe { SetFileAttributesW(&HSTRING::from(p.as_os_str()), a).unwrap() };
        attr(root.join("hid"), FILE_ATTRIBUTE_HIDDEN);
        attr(root.join("w").join(LOOSE), FILE_ATTRIBUTE_HIDDEN);
        let mut names = Vec::new();
        assert!(!loose_names(&root, 0, EMPTY_CAP, &mut 0, &mut names, &mut |_| false));
        assert_eq!(names.len(), 5, "{names:?}");
        assert!(loose_names(&root, 0, 2, &mut 0, &mut Vec::new(), &mut |_| false));
        // at the depth limit: the folder isn't entered, its own name is still listed, and it counts as partly checked
        let mut top = Vec::new();
        assert!(loose_names(&root, EMPTY_DEPTH, EMPTY_CAP, &mut 0, &mut top, &mut |_| false));
        assert!(top.len() == 1 && top[0].path == root.join(apart), "{top:?}");
        // a folder above with broken UTF-16: counted as failed, and the folder its lossy name points at stays as it was
        let bad = root.join(<std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&[0xD800]));
        let lossy = root.join("\u{FFFD}");
        for d in [&bad, &lossy] {
            std::fs::create_dir(d).unwrap();
            std::fs::write(d.join(LOOSE), "x").unwrap();
        }
        let one = LooseName { path: bad.join(LOOSE), to: "한글.txt".into(), dir: false };
        assert_eq!(unsafe { join_names(&[one]) }, (0, 0, 1));
        assert!(bad.join(LOOSE).exists() && lossy.join(LOOSE).exists());
        assert_eq!(unsafe { join_names(&names) }, (4, 1, 0));
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
        assert_eq!((read(r"가\가\한글.txt"), read(r"가\한글.txt")), ("deep".into(), "mid".into()));
        // that name was there already: both files as they were
        assert_eq!((read(r"both\한글.txt"), read(&format!(r"both\{LOOSE}"))), ("joined".into(), "apart".into()));
        for dir in ["hid", r"w\.git", "w"] {
            assert!(root.join(dir).join(LOOSE).exists() && !root.join(dir).join("한글.txt").exists(), "{dir}");
        }
        // the same list again: four are gone from there, the fifth's name is still taken
        assert_eq!(unsafe { join_names(&names) }, (0, 1, 4));
        attr(root.join("hid"), FILE_ATTRIBUTE_NORMAL);
        _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn compose_words() {
        let names = |n: usize| (1..=n).map(|k| LooseName { path: PathBuf::new(), to: format!("한글{k}"), dir: false }).collect::<Vec<_>>();
        let ko = compose_ask_text(true, &names(5), true);
        assert!(ko.starts_with("풀어진 이름 5개를 고칠까요?\n\n글자 모양은 그대로이고 저장 방식만 바뀝니다:\n한글1\n한글2\n한글3\n한글4\n…\n\n"), "{ko}");
        assert!(ko.contains("Ctrl+Z로 되돌릴 수 없습니다.") && ko.ends_with(LOOSE_NOTE.1), "{ko}");
        let en = compose_ask_text(false, &names(1), false);
        assert!(en.starts_with("Join the split-up letters in 1 name?\n\n") && en.contains(":\n한글1\n\nLinks") && en.ends_with("Ctrl+Z can't undo this."), "{en}");
        assert_eq!(compose_done_text(true, (42, 2, 1)), "이름 42개를 고침 · 같은 이름이 있어 2개는 그대로 둠 · 1개는 못 바꿈");
        assert_eq!(compose_done_text(false, (42, 2, 1)), "Fixed 42 names · 2 left, that name is already there · 1 couldn't be renamed");
        assert_eq!(compose_done_text(true, (0, 1, 0)), "고친 이름 없음 · 같은 이름이 있어 1개는 그대로 둠");
        assert_eq!(compose_done_text(false, (1, 0, 0)), "Fixed 1 name");
    }

    #[test]
    fn date_folder_question() {
        let f = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let three = f(&["2026-09", "2026-10", "2026-11"]);
        assert!(ask_text(false, 37, &three, 0, 1).starts_with("Move 37 files into 3 folders (2026-09, 2026-10, 2026-11)?"));
        assert!(ask_text(true, 37, &three, 0, 1).starts_with("파일 37개를 폴더 3개(2026-09, 2026-10, 2026-11)로 옮길까요?"));
        assert!(ask_text(false, 1, &f(&["2026"]), 0, 0).starts_with("Move 1 file into 1 folder (2026)?"));
        let six = f(&["2026-01", "2026-02", "2026-03", "2026-04", "2026-05", "2026-06"]);
        assert!(ask_text(false, 6, &six, 0, 1).starts_with("Move 6 files into 6 folders (2026-01, 2026-02, 2026-03, 2026-04, …)?"));
        assert!(ask_text(true, 6, &six, 2, 1).contains("날짜를 읽을 수 없는 파일 2개는 그대로 둡니다."));
        assert!(!ask_text(false, 6, &six, 0, 1).contains("readable"));
        // the date wording, whole
        let date = "Move 37 files into 3 folders (2026-09, 2026-10, 2026-11)?\n\nPhotos, videos and the files that go with them (same name: XMP, subtitles …) go by the date taken, other files by the date modified.\n2 file(s) without a readable date stay where they are.";
        assert_eq!(ask_text(false, 37, &three, 2, 1), date);
        assert_eq!(ask_text(true, 37, &three, 0, 1), "파일 37개를 폴더 3개(2026-09, 2026-10, 2026-11)로 옮길까요?\n\n사진·동영상과 그 짝 파일(이름이 같은 XMP·자막 등)은 찍은 날짜, 나머지는 수정한 날짜를 따릅니다.");
        // by kind: no word of dates
        let kinds = f(&["사진", "문서"]);
        let ko = "파일 5개를 폴더 2개(사진, 문서)로 옮길까요?\n\n확장명으로 종류를 나눕니다.\n어느 종류에도 들지 않는 파일 2개는 그대로 둡니다.";
        assert_eq!(ask_text(true, 5, &kinds, 2, ORG_KIND), ko);
        assert_eq!(ask_text(false, 5, &f(&["Documents", "Pictures"]), 0, ORG_KIND), "Move 5 files into 2 folders (Documents, Pictures)?\n\nFiles are sorted by extension.");
        assert!(ask_text(false, 5, &kinds, 1, ORG_KIND).ends_with("\n1 file(s) of no listed kind stay where they are."));
        // by name: no word of dates or kinds
        let names = f(&["movie", "talk"]);
        assert_eq!(ask_text(true, 5, &names, 0, ORG_NAME), "파일 5개를 폴더 2개(movie, talk)로 옮길까요?\n\n이름이 같은 파일은 한 폴더에 함께 넣습니다.");
        assert_eq!(ask_text(false, 5, &names, 0, ORG_NAME), "Move 5 files into 2 folders (movie, talk)?\n\nFiles with the same name go into one folder together.");
        assert!(ask_text(true, 5, &names, 3, ORG_NAME).ends_with("경로가 너무 긴 파일 등 3개는 그대로 둡니다."));
        assert!(ask_text(false, 5, &names, 3, ORG_NAME).contains("\n3 file(s) stay where they are (no extension,"));
        // by count or size: what is left behind and why, the size's meaning only by size
        let parts = f(&["묶음 01", "묶음 02", "묶음 03", "묶음 04", "묶음 05"]);
        let ko = "파일 437개를 폴더 5개(묶음 01, 묶음 02, 묶음 03, 묶음 04, …)로 옮길까요?\n\n이름순으로 담고, 짝 파일(영상과 자막, RAW와 JPG 등)은 같은 폴더에 넣습니다.";
        assert_eq!(ask_text(true, 437, &parts, 0, ORG_PART + 1), ko);
        assert_eq!(ask_text(true, 437, &parts, 2, ORG_PART + 3), format!("{ko}\n용량은 파일 크기 합계 기준입니다.\n한도보다 크거나 경로가 너무 긴 파일 등 2개는 그대로 둡니다."));
        let en = ask_text(false, 5, &f(&["Part 01", "Part 02"]), 1, ORG_PART);
        assert!(en.starts_with("Move 5 files into 2 folders (Part 01, Part 02)?\n\nFilled in name order;") && en.ends_with("\n1 file(s) stay where they are (too long a path …)."), "{en}");
    }

    #[test]
    fn date_folder_done() {
        // all moved: the plural wording exactly as before
        assert_eq!(org_done_text(false, 37, 37, 3, 1), "Moved 37 files into 3 date folders");
        assert_eq!(org_done_text(true, 37, 37, 3, 2), "파일 37개를 날짜별 폴더 3개로 옮김");
        assert_eq!(org_done_text(false, 5, 5, 2, ORG_KIND), "Moved 5 files into 2 kind folders");
        assert_eq!(org_done_text(true, 5, 5, 2, ORG_KIND), "파일 5개를 종류별 폴더 2개로 옮김");
        assert_eq!(org_done_text(false, 12, 12, 5, ORG_NAME), "Moved 12 files into 5 name folders");
        assert_eq!(org_done_text(true, 12, 12, 5, ORG_NAME), "파일 12개를 이름별 폴더 5개로 옮김");
        assert_eq!(org_done_text(false, 437, 437, 5, ORG_PART), "Moved 437 files into 5 numbered folders");
        assert_eq!(org_done_text(true, 437, 437, 5, ORG_PART + 4), "파일 437개를 묶음 폴더 5개로 옮김");
        assert_eq!(org_done_text(false, 5, 5, 2, ORG_MATCH), "Moved 5 files into 2 matching folders");
        assert_eq!(org_done_text(true, 5, 8, 2, ORG_MATCH), "파일 8개 중 5개를 이름에 맞는 폴더 2개로 옮김 · 3개는 제자리에 남음");
        // one file, one folder: singular in English
        assert_eq!(org_done_text(false, 1, 1, 1, 0), "Moved 1 file into 1 date folder");
        assert_eq!(org_done_text(false, 3, 3, 1, ORG_KIND), "Moved 3 files into 1 kind folder");
        // some skipped in the conflict box (or a cancel halfway)
        assert_eq!(org_done_text(false, 25, 37, 3, 1), "Moved 25 of 37 files into 3 date folders · 12 left where they were");
        assert_eq!(org_done_text(true, 25, 37, 3, 1), "파일 37개 중 25개를 날짜별 폴더 3개로 옮김 · 12개는 제자리에 남음");
        assert_eq!(org_done_text(false, 1, 2, 1, 1), "Moved 1 of 2 files into 1 date folder · 1 left where it was");
        assert_eq!(org_done_text(true, 4, 6, 2, ORG_KIND), "파일 6개 중 4개를 종류별 폴더 2개로 옮김 · 2개는 제자리에 남음");
        // none moved
        assert_eq!(org_done_text(false, 0, 37, 0, 1), "No files moved");
        assert_eq!(org_done_text(true, 0, 37, 0, ORG_KIND), "옮긴 파일 없음");
        // the two languages carry the same numbers (moved, planned, folders, left)
        let nums = |s: &str| {
            let mut v: Vec<usize> = s.split(|c: char| !c.is_ascii_digit()).filter_map(|t| t.parse().ok()).collect();
            v.sort_unstable();
            v
        };
        for (m, p, f, k) in [(37, 37, 3, 1), (25, 37, 3, 1), (1, 2, 1, ORG_KIND), (1, 1, 1, 0), (0, 9, 0, ORG_KIND), (6, 40, 2, ORG_NAME), (5, 8, 2, ORG_MATCH)] {
            assert_eq!(nums(&org_done_text(false, m, p, f, k)), nums(&org_done_text(true, m, p, f, k)), "{m} {p} {f}");
        }
    }

    #[test]
    fn name_folders() {
        let b = |names: &[&str]| -> Vec<Option<String>> {
            let paths: Vec<String> = names.iter().map(|n| format!(r"C:\d.x\{n}")).collect();
            let got = name_buckets(&paths);
            assert!(got.iter().map(|g| &g.0).eq(&paths));
            got.into_iter().map(|g| g.1).collect()
        };
        let s = |v: &[&str]| v.iter().map(|x| (!x.is_empty()).then(|| x.to_string())).collect::<Vec<_>>();
        // a video and its subtitles, whichever comes first; without the video a dotted word stays in the name
        assert_eq!(b(&["Movie.mkv", "movie.ko.srt", "movie.smi", "movie.xx.ASS"]), s(&["Movie"; 4]));
        assert_eq!(b(&["movie.ko.srt", "Movie.mkv"]), s(&["Movie"; 2]));
        assert_eq!(b(&["movie.ko.srt", "movie.jpg"]), s(&["movie.ko", "movie"]));
        assert_eq!(b(&["Show.mp4", "Show.2.mp4", "Show.2.srt", "Show.2.en.srt"]), s(&["Show", "Show.2", "Show.2", "Show.2"]));
        // RAW + JPG + XMP, the sidecar named either way
        assert_eq!(b(&["IMG_1.CR3", "IMG_1.jpg", "IMG_1.xmp", "img_1.cr3.xmp", "IMG_2.CR3.xmp"]), s(&["IMG_1", "IMG_1", "IMG_1", "IMG_1", "IMG_2.CR3"]));
        // only case apart: one folder, spelled as the first (group_plan goes by the exact text)
        assert_eq!(b(&["Plan.dwg", "PLAN.pdf", "도면.pdf"]), s(&["Plan", "Plan", "도면"]));
        // dots in an ordinary document's name join nothing
        assert_eq!(b(&["보고서.v1.2.pdf", "보고서.v1.pdf", "보고서.pdf"]), s(&["보고서.v1.2", "보고서.v1", "보고서"]));
        // left alone: no extension, a leading dot, reserved names, nothing but blanks, and what follows such a file
        assert_eq!(b(&["README", "readme.txt", ".gitignore", ".a.json", "con.txt", "Con.txt.xmp", " .txt", "end."]), s(&[""; 8]));
        // blanks and dots at the end are cut, as Windows would
        assert_eq!(b(&["memo .txt", "memo...txt", "memo.txt"]), s(&["memo"; 3]));
        // a drive root, and the longest path that still fits: folder\name\name.ext in 259 characters
        assert_eq!(name_buckets(&[r"E:\a.txt".into()])[0].1.as_deref(), Some("a"));
        for (n, fits) in [(123, true), (124, false)] {
            let p = format!(r"C:\dir\{}.txt", "가".repeat(n));
            assert_eq!(name_buckets(&[p])[0].1.is_some(), fits, "{n}");
        }
    }

    #[test]
    fn match_existing_folders() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let m = |file: &str, dirs: &[&str]| match_folders(&[format!(r"C:\d.x\{file}")], &s(dirs)).remove(0);
        let ok = |dir: &str| Ok(dir.to_string());
        // Hangul may run on, case doesn't count, the folder's own spelling comes back; the extension and the path don't count
        assert_eq!(m("한빛상사_견적서.pdf", &["한빛상사", "김철수"]), ok("한빛상사"));
        assert_eq!(m("2026한빛상사견적서.pdf", &["한빛상사"]), ok("한빛상사"));
        assert_eq!(m("ACME invoice.pdf", &["Acme"]), ok("Acme"));
        assert_eq!(m("한빛상사", &["한빛상사"]), ok("한빛상사")); // no extension
        assert_eq!(m("report.pdf", &["pdf", "d.x"]), Err(0));
        // Western letters and digits: whole words only, at both ends
        for (file, dir) in [("party.doc", "art"), ("arts.doc", "art"), ("2010 결산.xls", "10"), ("100.xls", "10"), ("café.txt", "caf"), ("aLG전자.txt", "LG전자")] {
            assert_eq!(m(file, &[dir]), Err(0), "{file} {dir}");
        }
        for (file, dir) in [("my_art-1.doc", "art"), ("10월 결산.xls", "10"), ("party art.doc", "art"), ("11-1-1.txt", "1-1"), ("LG전자서비스.txt", "LG전자")] {
            assert_eq!(m(file, &[dir]), ok(dir), "{file} {dir}");
        }
        // the longer name wins where the shorter is only a part of it; on its own elsewhere it makes the file unclear
        assert_eq!(m("김철수 과제.docx", &["김철", "김철수"]), ok("김철수"));
        assert_eq!(m("김철수, 김철 과제.docx", &["김철", "김철수"]), Err(2));
        // two folders: no guess
        assert_eq!(m("김철수 이영희.docx", &["김철수", "이영희", "박"]), Err(2));
        // letters stored apart, on either side; the same name both ways is two folders
        let apart = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF}"; // 한글
        assert_eq!(m(&format!("{apart} 1.txt"), &["한글"]), ok("한글"));
        assert_eq!(m("한글 1.txt", &[apart]), ok(apart));
        assert_eq!(m("한글 1.txt", &["한글", apart]), Err(2));
        // one character, counted joined
        assert_eq!(m("한 a.txt", &["한", "a", "\u{1112}\u{1161}\u{11AB}"]), Err(0));
        // the longest path that still fits: 259 characters with the folder
        for (n, want) in [(246, ok("한글")), (247, Err(0))] {
            let p = format!(r"C:\{} 한글.txt", "a".repeat(n));
            assert_eq!(match_folders(&[p], &s(&["한글"])), [want], "{n}");
        }
    }

    #[test]
    fn match_folder_words() {
        let it = |p: &str, b: Option<&str>| (format!(r"C:\p\{p}"), b.map(str::to_string));
        let items = [
            it("한빛상사_견적서.pdf", Some("한빛상사")),
            it("x.txt", None),
            it("김철수.docx", Some("김철수")),
            it("한빛상사2.pdf", Some("한빛상사")),
            it("y.txt", None),
            it("z.txt", None),
        ];
        let ko = "파일 3개를 이름에 맞는 기존 폴더 2개로 옮길까요?\n\n김철수 (1개), 한빛상사 (2개)\n\n한빛상사_견적서.pdf → 한빛상사\n김철수.docx → 김철수\n한빛상사2.pdf → 한빛상사\n\n맞는 폴더가 없거나 경로가 너무 길어지는 파일 2개는 그대로 둡니다.\n폴더 둘 이상에 맞는 파일 1개는 그대로 둡니다.";
        assert_eq!(match_ask_text(true, &items, 1), ko);
        let en = match_ask_text(false, &items[..1], 0);
        assert_eq!(en, "Move 1 file into 1 folder already here, by name?\n\n한빛상사 (1)\n\n한빛상사_견적서.pdf → 한빛상사");
        // 5 files and 10 folders are named, then "…"
        let lots: Vec<_> = (10..22).map(|k| it(&format!("f{k}.txt"), Some(&format!("d{k}")))).collect();
        let en = match_ask_text(false, &lots, 0);
        assert!(en.contains("d19 (1), …\n") && !en.contains("d20") && en.ends_with("\nf14.txt → d14\n…"), "{en}");
        let none = match_none_text(false, 2, 1);
        assert!(none.contains("\n2 file(s) stay where they are: no folder fits") && none.contains("\n1 file(s) stay where they are: more than one"), "{none}");
        assert!(!match_none_text(true, 2, 0).contains("둘 이상에 맞는"));
    }

    // The folders on the disk: hidden ones and files aren't candidates, and one gone while the question was up isn't made again.
    #[test]
    fn match_folders_on_disk() {
        use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};
        let root = std::env::temp_dir().join(format!("grids-match-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        for d in ["한빛상사", "김철수", "숨김"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("파일"), b"x").unwrap();
        unsafe { SetFileAttributesW(&HSTRING::from(root.join("숨김").as_os_str()), FILE_ATTRIBUTE_HIDDEN).unwrap() };
        let mut dirs = match_dirs(&root).unwrap();
        dirs.sort();
        assert_eq!(dirs, ["김철수", "한빛상사"]);
        let mut groups: Vec<(String, Vec<String>)> = dirs.into_iter().map(|d| (d, Vec::new())).collect();
        std::fs::remove_dir(root.join("김철수")).unwrap();
        keep_there(&root.to_string_lossy(), &mut groups);
        assert_eq!(groups, [("한빛상사".to_string(), Vec::new())]);
        assert!(!root.join("김철수").exists());
        _ = std::fs::remove_dir_all(&root);
        assert!(match_dirs(&root).is_err());
    }

    #[test]
    fn part_folders() {
        // the folder number of each file, in name order; 0: it stays
        let run = |files: &[(&str, u64)], cap: u64, by_size: bool, first: usize| -> Vec<(String, usize)> {
            let files: Vec<(String, u64)> = files.iter().map(|(n, s)| (format!(r"C:\p\{n}"), *s)).collect();
            let number = |b: Option<String>| b.map_or(0, |b| b.strip_prefix("Part ").unwrap().parse().unwrap());
            part_buckets(&files, cap, by_size, first, false).into_iter().map(|(p, b)| (p[5..].to_string(), number(b))).collect()
        };
        let numbers = |v: Vec<(String, usize)>| v.into_iter().map(|f| f.1).collect::<Vec<_>>();
        // by count: exactly the limit, then one more; the sizes don't matter
        assert_eq!(numbers(run(&[("a", 9), ("b", 9), ("c", 9)], 3, false, 1)), [1, 1, 1]);
        assert_eq!(numbers(run(&[("a", 9), ("b", 9), ("c", 9), ("d", 9)], 3, false, 1)), [1, 1, 1, 2]);
        // by size: exactly the limit, a byte more; over it alone stays and takes no room
        assert_eq!(numbers(run(&[("a", 60), ("b", 40), ("c", 0), ("d", 1)], 100, true, 1)), [1, 1, 1, 2]);
        assert_eq!(numbers(run(&[("a", 60), ("b", 101), ("c", 40), ("d", 100)], 100, true, 1)), [1, 0, 1, 2]);
        assert_eq!(numbers(run(&[("a", 101)], 100, true, 1)), [0]);
        // name order as the list shows it, whatever order they come in
        let shots = run(&[("IMG_10.jpg", 1), ("IMG_2.jpg", 1), ("IMG_1.jpg", 1)], 2, false, 4);
        assert_eq!(shots, [("IMG_1.jpg".to_string(), 4), ("IMG_2.jpg".into(), 4), ("IMG_10.jpg".into(), 5)]);
        // a pair at the edge goes on together, the sidecar named either way
        assert_eq!(numbers(run(&[("a.txt", 1), ("m.ko.srt", 1), ("m.mkv", 1), ("z.txt", 1)], 2, false, 1)), [1, 2, 2, 3]);
        assert_eq!(numbers(run(&[("I.CR3", 1), ("I.CR3.xmp", 1), ("I.JPG", 1), ("J.JPG", 1)], 3, false, 1)), [1, 1, 1, 2]);
        // a pair over the limit together: file by file
        assert_eq!(numbers(run(&[("m.mkv", 80), ("m.srt", 30)], 100, true, 1)), [1, 2]);
        let scans: Vec<String> = (1..=400).map(|k| format!("scan.{k:03}")).collect();
        let scans = numbers(run(&scans.iter().map(|n| (n.as_str(), 1)).collect::<Vec<_>>(), 100, false, 1));
        assert!(scans.iter().enumerate().all(|(k, n)| *n == k / 100 + 1), "{scans:?}");
        // the names: two digits, more for all of them once the last number needs it
        let dirs = |n: usize, first: usize, ko: bool| -> Vec<String> {
            let files: Vec<(String, u64)> = (0..n).map(|k| (format!(r"C:\p\{k}.txt"), 1)).collect();
            part_buckets(&files, 1, false, first, ko).into_iter().map(|f| f.1.unwrap()).collect()
        };
        assert_eq!(dirs(2, 1, true), ["묶음 01", "묶음 02"]);
        assert_eq!(dirs(2, 98, false), ["Part 98", "Part 99"]);
        assert_eq!(dirs(3, 98, false), ["Part 098", "Part 099", "Part 100"]);
        // the path in the new folder: 259 characters go, 260 stay
        let long = |n: usize| (format!(r"C:\{}", "x".repeat(n - 3)), 1);
        let got = part_buckets(&[long(251), long(252)], 30, false, 1, false);
        assert_eq!(got.iter().map(|g| g.1.is_some()).collect::<Vec<_>>(), [true, false]);
        // after the highest number there, in either language, a file's too
        let next = |v: &[&str]| next_part(v.iter().map(|n| n.to_string()));
        assert_eq!(next(&[]), 1);
        assert_eq!(next(&["묶음 03", "묶음 1", "Part.txt", "Part 9.zip", "part x"]), 4);
        assert_eq!(next(&["묶음 03", "PART 12"]), 13);
        // one key each in the submenu, the same in both languages
        assert_eq!(PARTS.map(|p| mnemonic(p.2 .0).unwrap()), ['3', '1', '5', '2', '4']);
        assert_eq!(PARTS.map(|p| mnemonic(p.2 .1).unwrap()), ['3', '1', '5', '2', '4']);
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

    #[test]
    fn copy_journal_round_trip() {
        let srcs = strs(&[r"C:\사진\여행", r"\\nas\share\FILE"]); // the last name's own E isn't the end line
        let t = copy_log_text(&srcs, r"E:\백업");
        assert_eq!(parse_copy_log(&t), Some((srcs, r"E:\백업".to_string())));
        // cut off anywhere: not used
        for (i, _) in t.char_indices() {
            assert_eq!(parse_copy_log(&t[..i]), None, "{i}");
        }
        assert_eq!(parse_copy_log(&t.replace("grids-copy 1", "grids-copy 2")), None);
        assert_eq!(parse_copy_log(&t.replace("S\tC:", "X\tC:")), None);
        assert_eq!(parse_copy_log("grids-copy 1\nD\tE:\\b\nE\n"), None);
        assert_eq!(parse_copy_log("grids-copy 1\nD\t::{x}\nS\tC:\\a\nE\n"), None);
    }

    #[test]
    fn copy_journal_held_then_gone() {
        let path = std::env::temp_dir().join(format!("grids-copy-log-test-{}.txt", std::process::id()));
        _ = std::fs::remove_file(&path);
        let log = hold_log(&path, "x").unwrap();
        assert!(open_log(&path).is_none() && hold_log(&path, "y").is_none()); // a copy still going: left alone
        drop(log);
        assert!(!path.exists());
        // Grids killed: the record stays, also after a look that couldn't use it yet
        std::fs::write(&path, "x").unwrap();
        // a virus scan may have the new file open for a moment
        let wait = || {
            std::thread::sleep(Duration::from_millis(20));
            None
        };
        let open = || (0..100).find_map(|_| open_log(&path).or_else(wait)).unwrap();
        drop(open());
        assert!(path.exists());
        drop(CopyLog(open()));
        assert!(!path.exists());
    }

    // a drive pulled before the answer keeps the record; a source deleted for good doesn't
    #[test]
    fn cut_copy_reach() {
        let dir = std::env::temp_dir();
        let at = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let (here, away) = (dir.to_string_lossy().into_owned(), at("grids-no-such-folder"));
        let gone = [at("grids-no-such-file.txt")];
        assert!(cut_in_reach(&gone, &here));
        assert!(!cut_in_reach(&gone, &away));
        assert!(!cut_in_reach(&[format!(r"{away}\a.txt")], &here));
        assert!(update_plan(&gone, Path::new(&away), &upd_list, usize::MAX, true).copy.is_empty());
    }

    // the plan with 4 threads, never stopped and no FAT drive, and the listing the same way
    fn update_plan(tops: &[String], dst: &Path, list: Lister, cap: usize, resume: bool) -> UpdPlan {
        super::update_plan(tops, dst, list, cap, resume, false, 4, &|_| false)
    }

    // a FAT drive's dates whole hours off (hours_off): the same file, copied neither as newer nor again on a resume
    #[test]
    fn update_plan_hours_off() {
        const T: u64 = 133_000_000_000_000_000;
        const HOUR: u64 = 36_000_000_000;
        let f = |n: &str, size: u64, time: u64, made: u64| UpdItem { name: n.into(), size: Some(size), time: Some(time), made: Some(made), ..Default::default() };
        let fake = |p: &Path| -> std::io::Result<Vec<UpdItem>> {
            Ok(match p.to_str().unwrap() {
                r"C:\s" => vec![f("ahead", 1, T + HOUR, 0), f("behind", 1, T, 0), f("size", 2, T + HOUR, 0), f("edited", 1, T + HOUR + 2 * DIFF_SLACK, 0), f("last", 1, T + HOUR, 0)],
                _ => vec![f("ahead", 1, T, 1), f("behind", 1, T + 9 * HOUR + DIFF_SLACK, 2), f("size", 1, T, 3), f("edited", 1, T, 4), f("last", 1, T, 5)],
            })
        };
        let tops = strs(&[r"C:\s\ahead", r"C:\s\behind", r"C:\s\size", r"C:\s\edited", r"C:\s\last"]);
        let run = |resume: bool, fat: bool| {
            let p = super::update_plan(&tops, Path::new(r"E:\b"), &fake, 100, resume, fat, 1, &|_| false);
            let names = p.copy.iter().map(|(a, _)| a.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
            (names.join(" "), p.newer, p.same, p.kept)
        };
        assert_eq!(run(false, true), ("size edited".to_string(), 2, 3, 0));
        assert_eq!(run(false, false), ("ahead size edited last".to_string(), 4, 0, 1));
        // the last file made in the target goes again on a resume, even if it looks whole
        assert_eq!(run(true, true), ("size edited last".to_string(), 0, 2, 0));
        assert_eq!(run(true, false), ("ahead behind size edited last".to_string(), 0, 0, 0));
    }

    fn upd_list(dir: &Path) -> std::io::Result<Vec<UpdItem>> {
        super::upd_list(dir, &|| false)
    }

    // 2 trees of 40 folders: the same plan for 1 thread and 4, a target folder's copies together, at most 4 folders read
    // at once; stopped or past the cap, nothing to copy; a reader that panics costs its branch only
    #[test]
    fn update_plan_threads() {
        const T: u64 = 133_000_000_000_000_000;
        let (now, most, meet) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicBool::new(false));
        let fake = |p: &Path| -> std::io::Result<Vec<UpdItem>> {
            most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(1));
            let src = p.starts_with(r"C:\s");
            // on a busy PC one thread may read it all before the others start: the first folder waits for a second reader
            let since = Instant::now();
            while meet.load(Ordering::SeqCst) && src && p.components().count() == 4 && most.load(Ordering::SeqCst) < 2 && since.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(Duration::from_millis(1));
            }
            now.fetch_sub(1, Ordering::SeqCst);
            let item = |n: &str, dir: bool, time: u64, made: u64| UpdItem { name: n.into(), dir, size: Some(1), time: Some(time), made: Some(made), ..Default::default() };
            let mut v = vec![item("same", false, T, 7), item("newer", false, if src { T + 2 * DIFF_SLACK } else { T }, 1)];
            if src {
                v.push(item("new", false, T, 0));
            }
            if p.components().count() < 7 {
                v.extend(["a", "b", "c"].map(|n| item(n, true, T, 0)));
            }
            Ok(v)
        };
        let tops = strs(&[r"C:\s\a", r"C:\s\b", r"C:\s\new"]);
        let run = |list: Lister, workers: usize, cap: usize, resume: bool, stop: &(dyn Fn(usize) -> bool + Sync)| super::update_plan(&tops, Path::new(r"E:\b"), list, cap, resume, false, workers, stop);
        for resume in [false, true] {
            let one = run(&fake, 1, usize::MAX, resume, &|_| false);
            assert_eq!(most.swap(0, Ordering::SeqCst), 1);
            meet.store(true, Ordering::SeqCst);
            let four = run(&fake, 4, usize::MAX, resume, &|_| false);
            meet.store(false, Ordering::SeqCst);
            assert!((2..=4).contains(&most.swap(0, Ordering::SeqCst)));
            assert_eq!(format!("{one:?}"), format!("{four:?}"));
            assert_eq!((four.new, four.unread), (1 + 2 * 40, 0)); // each folder of the target lacks one file
            let mut dirs: Vec<&Path> = four.copy.iter().map(|c| c.1.as_path()).collect();
            if resume {
                assert_eq!(dirs.pop(), Some(Path::new(r"E:\b\a"))); // the last one made: of equals, the first folder's
            }
            dirs.dedup();
            assert!(dirs.len() == four.new && dirs.is_sorted());
        }
        for workers in [1, 4] {
            let p = run(&fake, workers, usize::MAX, false, &|n| n >= 50);
            assert!(p.copy.is_empty() && !p.over && (1..60).contains(&p.new));
            let p = run(&fake, workers, 50, false, &|_| false);
            assert!(p.copy.is_empty() && p.over);
        }
        let trips = |p: &Path| if p == Path::new(r"C:\s\a\b") { panic!("on purpose") } else { fake(p) };
        let p = run(&trips, 4, usize::MAX, false, &|_| false);
        assert_eq!((p.unread, p.new), (1, 1 + 2 * 40 - 13));
        assert!(!p.copy.iter().any(|(from, _)| from.starts_with(r"C:\s\a\b")));
    }

    // The progress line names the submenu's key, then its Stop row's.
    #[test]
    fn compare_words() {
        assert_eq!(compare_text(false, 12345), "Comparing with the target · 12,345 checked · Ctrl+M, /, / stops it");
        assert_eq!(compare_text(true, 12345), "대상과 비교 중 · 12,345개 확인 · Ctrl+M, /, /로 중지");
        for l in [M_NEWER.0, M_NEWER.1, M_NEWER_STOP.0, M_NEWER_STOP.1] {
            assert_eq!(mnemonic(l), Some('/'), "{l}");
        }
    }

    #[test]
    fn resume_plan_rules() {
        const T: u64 = 133_000_000_000_000_000;
        let f = |n: &str, size: u64, time: u64, made: u64| UpdItem { name: n.into(), size: Some(size), time: Some(time), made: Some(made), ..Default::default() };
        let d = |n: &str| UpdItem { name: n.into(), dir: true, ..Default::default() };
        let run = |z_made: u64| {
            let fake = |p: &Path| -> std::io::Result<Vec<UpdItem>> {
                Ok(match p.to_str().unwrap() {
                    r"C:\s" => vec![d("trip"), f("none.txt", 1, T, 0)],
                    r"C:\s\trip" => vec![f("a.jpg", 9, T, 0), f("cut.jpg", 9, T, 0), f("half.jpg", 9, T, 0), f("old.jpg", 9, T, 0), f("z.jpg", 9, T, 0), d("deep")],
                    r"E:\b" => vec![d("Trip")],
                    // cut: full size but dated later; half: the same date, short; old: an older one; a and z: whole
                    r"E:\b\Trip" => vec![f("a.jpg", 9, T + DIFF_SLACK, 1), f("cut.jpg", 9, T + 9 * DIFF_SLACK, 5), f("half.jpg", 4, T, 3), f("old.jpg", 9, T - 9 * DIFF_SLACK, 2), f("z.jpg", 9, T, z_made)],
                    _ => return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
                })
            };
            update_plan(&strs(&[r"C:\s\trip", r"C:\s\none.txt"]), Path::new(r"E:\b"), &fake, usize::MAX, true)
        };
        let names = |p: &UpdPlan| p.copy.iter().map(|(a, _)| a.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        // the last file made (cut) goes again anyway: the whole ones stay
        let p = run(4);
        assert_eq!(names(&p), ["none.txt", "cut.jpg", "half.jpg", "old.jpg", "deep"]);
        assert_eq!((p.same, p.new, p.kept, p.size_only, p.unread), (2, 2, 0, 0, 0));
        assert_eq!(p.copy[1].1, Path::new(r"E:\b\Trip"));
        // the last one made looks whole: copied again all the same
        let p = run(6);
        assert_eq!(names(&p), ["none.txt", "cut.jpg", "half.jpg", "old.jpg", "deep", "z.jpg"]);
        assert_eq!(p.same, 1);
        // the words
        assert_eq!(resume_text(true, "백업", &p, false, 0), ("이어서 복사 → 백업: 6개 복사 · 같은 파일 1개 건너뜀".to_string(), false));
        assert_eq!(resume_text(false, "Backup", &p, false, 1), ("Resumed copy → Backup: 5 items copied · 1 unchanged skipped · 1 couldn't be read, skipped".to_string(), true));
        assert_eq!(cut_line(true, &strs(&[r"C:\s\여행사진", r"C:\s\b", r"C:\s\c"]), r"E:\백업"), r"여행사진 등 3개 → E:\백업");
        assert_eq!(cut_line(false, &strs(&[r"C:\s\Trip", r"C:\s\b", r"C:\s\c"]), r"E:\Backup"), r"Trip and 2 more → E:\Backup");
    }

    #[test]
    fn update_plan_rules() {
        const T: u64 = 133_000_000_000_000_000;
        let f = |n: &str, size: u64, time: Option<u64>| UpdItem { name: n.into(), size: Some(size), time, ..Default::default() };
        let d = |n: &str| UpdItem { name: n.into(), dir: true, ..Default::default() };
        let l = |n: &str| UpdItem { name: n.into(), link: true, ..Default::default() };
        let fake = |p: &Path| -> std::io::Result<Vec<UpdItem>> {
            Ok(match p.to_str().unwrap() {
                r"C:\s" => vec![f("new.txt", 1, Some(T)), f("Report.txt", 1, Some(T + DIFF_SLACK + 1)), f("slack.txt", 1, Some(T + DIFF_SLACK)), f("old.txt", 1, Some(T)), f("size.txt", 2, Some(T)), f("kind", 1, Some(T)), l("link"), d("sub"), d("gone"), d("denied"), f("nodate.txt", 1, None), f("unpicked.txt", 1, Some(T + 9 * DIFF_SLACK))],
                // the target: another case, newer, same within 2 s, a file / folder clash, a folder not readable
                r"E:\b" => vec![f("report.TXT", 1, Some(T)), f("slack.txt", 1, Some(T)), f("old.txt", 1, Some(T + DIFF_SLACK + 1)), f("size.txt", 1, Some(T)), d("kind"), d("Sub"), d("denied"), f("nodate.txt", 1, Some(T)), f("unpicked.txt", 1, Some(T))],
                r"C:\s\sub" => vec![f("deep.txt", 1, Some(T + 3 * DIFF_SLACK)), d("more")],
                r"E:\b\Sub" => vec![f("deep.txt", 1, Some(T))],
                r"C:\s\denied" => vec![f("x.txt", 1, Some(T))],
                r"C:\t" => vec![f("NEW.txt", 1, Some(T))],
                _ => return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
            })
        };
        let names = ["new.txt", "Report.txt", "slack.txt", "old.txt", "size.txt", "kind", "link", "sub", "denied", "nodate.txt", "missing.txt"];
        let tops: Vec<String> = names.iter().map(|n| format!(r"C:\s\{n}")).collect();
        let p = update_plan(&tops, Path::new(r"E:\b"), &fake, 100, false);
        let pb = |s: &str| PathBuf::from(s);
        let copy = [(pb(r"C:\s\new.txt"), pb(r"E:\b")), (pb(r"C:\s\Report.txt"), pb(r"E:\b")), (pb(r"C:\s\sub\deep.txt"), pb(r"E:\b\Sub")), (pb(r"C:\s\sub\more"), pb(r"E:\b\Sub"))];
        assert_eq!(p.copy, copy);
        // a target folder not read (denied) is a branch left, never a whole copy into it; a missing pick and a date not read too
        assert_eq!((p.new, p.newer, p.same, p.kept, p.size_only, p.odd, p.unread, p.over), (2, 2, 1, 1, 1, 2, 3, false));
        // past the cap: nothing at all
        let p = update_plan(&tops, Path::new(r"E:\b"), &fake, 3, false);
        assert!(p.over && p.copy.is_empty());
        // the target itself not read: nothing
        let p = update_plan(&tops, Path::new(r"F:\x"), &fake, 100, false);
        assert!(p.copy.is_empty() && p.unread == 2);
        // picks from two folders with one name (a search's results): the first picked only, the other left
        let p = update_plan(&[r"C:\t\NEW.txt".into(), r"C:\s\new.txt".into()], Path::new(r"E:\b"), &fake, 100, false);
        assert_eq!((p.copy, p.new, p.odd), (vec![(pb(r"C:\t\NEW.txt"), pb(r"E:\b"))], 1, 1));
        // the words: the same numbers in both languages
        let p = update_plan(&tops, Path::new(r"E:\b"), &fake, 100, false);
        let digits = |s: &str| s.split(|c: char| !c.is_ascii_digit()).filter(|w| !w.is_empty()).map(String::from).collect::<Vec<_>>();
        for (aborted, bad) in [(false, 0), (false, 1), (true, 0)] {
            let (en, warn) = newer_text(false, "Backup", &p, aborted, bad);
            let (ko, _) = newer_text(true, "Backup", &p, aborted, bad);
            assert_eq!(digits(&en), digits(&ko), "{en} / {ko}");
            assert!(warn);
        }
        assert_eq!(newer_text(false, "Backup", &p, false, 1).0, "New and changed only → Backup: 3 items copied · 2 older files replaced (read-only too) · 1 unchanged skipped · 1 newer in the target left as they were · 1 with the same date but another size left · 2 links or file / folder clashes skipped · 4 couldn't be read, skipped");
        assert_eq!(newer_text(true, "백업", &UpdPlan { same: 5, ..Default::default() }, false, 0), ("새 것만 복사 → 백업: 복사할 것 없음 · 같은 파일 5개 건너뜀".to_string(), false));
    }

    // names a Mac stored apart (LOOSE) against the joined ones
    #[test]
    fn update_plan_loose_names() {
        const T: u64 = 133_000_000_000_000_000;
        const NEW: u64 = T + 9 * DIFF_SLACK;
        const HALF: &str = "한\u{1100}\u{1173}\u{11AF}.txt"; // 한글.txt, only its second letter apart
        const DIR: &str = "\u{1100}\u{1161}"; // 가
        let f = |n: &str, time: u64| UpdItem { name: n.into(), size: Some(1), time: Some(time), ..Default::default() };
        let d = |n: &str| UpdItem { name: n.into(), dir: true, ..Default::default() };
        let plan = |disk: &[(&str, Vec<UpdItem>)], tops: &[&str], resume: bool| {
            let fake = |p: &Path| disk.iter().find(|(d, _)| Path::new(d) == p).map(|(_, v)| v.clone()).ok_or(std::io::ErrorKind::NotFound.into());
            update_plan(&strs(tops), Path::new(r"E:\b"), &fake, 100, resume)
        };
        let pb = |s: &str| PathBuf::from(s);
        let loose = format!(r"C:\s\{LOOSE}");
        let as_there = |from: &str| HashMap::from([(pb(from), "한글.txt".to_string())]);
        // newer: one file replaced, by the name it has there; no newer: the same file
        let p = plan(&[(r"C:\s", vec![f(LOOSE, NEW)]), (r"E:\b", vec![f("한글.txt", T)])], &[&loose], false);
        assert_eq!((p.copy, p.names, p.new, p.newer), (vec![(pb(&loose), pb(r"E:\b"))], as_there(&loose), 0, 1));
        let p = plan(&[(r"C:\s", vec![f(LOOSE, T)]), (r"E:\b", vec![f("한글.txt", T)])], &[&loose], false);
        assert_eq!((p.copy.len(), p.names.len(), p.same), (0, 0, 1));
        // down into the folder stored the other way
        let (top, sub) = (format!(r"C:\s\{DIR}"), format!(r"C:\s\{DIR}\{LOOSE}"));
        let p = plan(&[(r"C:\s", vec![d(DIR)]), (&top, vec![f(LOOSE, NEW), f("x", T)]), (r"E:\b", vec![d("가")]), (r"E:\b\가", vec![f("한글.txt", T)])], &[&top], false);
        assert_eq!(p.copy, [(pb(&sub), pb(r"E:\b\가")), (pb(&format!(r"{top}\x")), pb(r"E:\b\가"))]);
        assert_eq!((p.names, p.new, p.newer), (as_there(&sub), 1, 1));
        // a folder there by a file's name: still new, not a clash
        let p = plan(&[(r"C:\s", vec![f(LOOSE, NEW)]), (r"E:\b", vec![d("한글.txt")])], &[&loose], false);
        assert_eq!((p.new, p.odd, p.names.len()), (1, 0, 0));
        // both ways stored in the source: the same way stored is the partner, picked or not, and the other is new
        let disk = [(r"C:\s", vec![f(LOOSE, NEW), f("한글.txt", NEW)]), (r"E:\b", vec![f("한글.txt", T)])];
        for (tops, newer) in [(vec![loose.as_str(), r"C:\s\한글.txt"], 1), (vec![loose.as_str()], 0)] {
            let p = plan(&disk, &tops, false);
            assert_eq!((p.new, p.newer, p.names.len()), (1, newer, 0));
            assert_eq!(p.copy[0], (pb(&loose), pb(r"E:\b")));
        }
        // picks from two folders never take turns on one file: the one of its name has it, else the first
        for (other, newer) in [("한글.txt", 0), (HALF, 1)] {
            let second = format!(r"C:\t\{other}");
            let disk = [(r"C:\s", vec![f(LOOSE, NEW)]), (r"C:\t", vec![f(other, T)]), (r"E:\b", vec![f("한글.txt", T)])];
            let p = plan(&disk, &[&loose, &second], false);
            assert_eq!((p.new, p.newer, p.same, p.odd, p.names.len()), (1, newer, 1 - newer, 0, newer), "{other}");
        }
        // a resumed copy ends as the first would have: beside it, under its own name
        let p = plan(&[(r"C:\s", vec![f(LOOSE, NEW)]), (r"E:\b", vec![f("한글.txt", T)])], &[&loose], true);
        assert_eq!((p.copy, p.names.len(), p.new), (vec![(pb(&loose), pb(r"E:\b"))], 0, 1));
    }

    // really copied: the target's file has the new text under the name it had, with no second one beside it
    #[test]
    fn update_copy_loose_names() {
        let root = std::env::temp_dir().join(format!("grids-newer-{}", std::process::id()));
        for (from, to) in [(LOOSE, "한글.txt"), ("한글.txt", LOOSE)] {
            _ = std::fs::remove_dir_all(&root);
            let (src, dst) = (root.join("src"), root.join("dst"));
            for (dir, name, data) in [(&src, from, "new"), (&dst, to, "old")] {
                std::fs::create_dir_all(dir).unwrap();
                std::fs::write(dir.join(name), data).unwrap();
            }
            let old = std::time::SystemTime::now() - Duration::from_secs(3600);
            std::fs::File::options().write(true).open(dst.join(to)).unwrap().set_modified(old).unwrap();
            let plan = update_plan(&[src.join(from).to_string_lossy().into_owned()], &dst, &upd_list, 100, false);
            assert_eq!((plan.newer, plan.new), (1, 0), "{to:?}");
            unsafe {
                let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
                assert_eq!(upd_copy(&plan.copy, &plan.names, false).unwrap(), (false, 0));
                if com {
                    CoUninitialize();
                }
            }
            let names: Vec<String> = upd_list(&dst).unwrap().into_iter().map(|t| t.name).collect();
            assert_eq!(names, [to]);
            assert_eq!(std::fs::read_to_string(dst.join(to)).unwrap(), "new", "{to:?}");
            assert!(src.join(from).is_file()); // the original stays
        }
        _ = std::fs::remove_dir_all(&root);
    }

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn keep_base_folder() {
        let base = |here: &str, v: &[&str]| keep_base(here, &strs(v));
        // a search: the folder it looked in, whatever is picked under it (Hangul, & and case too)
        let found = search_ms_url("*.pdf", r"D:\자료 & 문서", true).unwrap();
        assert_eq!(base(&found, &[r"D:\자료 & 문서\2026\01\a.pdf"]).as_deref(), Some(r"D:\자료 & 문서"));
        assert_eq!(base(&search_ms_url("x", r"C:\Work", false).unwrap(), &[r"c:\WORK\a\x", r"C:\work\x"]).as_deref(), Some(r"C:\Work"));
        assert_eq!(base(&search_ms_url("x", r"E:\", false).unwrap(), &[r"E:\a\b\x"]).as_deref(), Some(r"E:\"));
        // something outside it, two places searched, or a place not on disk: the picks' shared folder
        assert_eq!(base(&found, &[r"D:\자료 & 문서2\a\x", r"D:\자료 & 문서2\b\x"]).as_deref(), Some(r"D:\자료 & 문서2"));
        for here in [format!("{found}&crumb=location:C%3A%5Cx"), "search-ms:query=x&crumb=location:%3A%3A%7B0%7D".into(), "search-ms:query=x".into(), String::new()] {
            assert_eq!(base(&here, &[r"D:\자료 & 문서\2026\01\a.pdf"]).as_deref(), Some(r"D:\자료 & 문서\2026\01"), "{here}");
        }
        // the deepest folder shared, by whole names
        assert_eq!(base("", &[r"C:\a\b\1.txt", r"c:\A\bc\2.txt"]).as_deref(), Some(r"C:\a"));
        assert_eq!(base("", &[r"C:\a\b\c\1.txt", r"C:\a\b\2.txt"]).as_deref(), Some(r"C:\a\b"));
        assert_eq!(base("", &[r"E:\x\1.txt", r"E:\y\2.txt"]).as_deref(), Some(r"E:\"));
        assert!(same_dir(&base("", &[r"\\nas\p\x\1.txt", r"\\nas\p\y\2.txt"]).unwrap(), r"\\nas\p"));
        assert_eq!(base("", &[r"\\nas\p\1.txt", r"\\nas\q\2.txt"]), None);
        assert_eq!(base("", &[r"C:\a\1.txt", r"D:\a\2.txt"]), None);
        // a folder and what is in it: the folder's own parent
        assert_eq!(base("", &[r"C:\a\b", r"C:\a\b\c\1.txt"]).as_deref(), Some(r"C:\a"));
        assert_eq!(base("", &[]), None);
    }

    #[test]
    fn keep_plan_rules() {
        let pb = |s: &str| PathBuf::from(s);
        let srcs = strs(&[r"C:\p\2026\02\q.xlsx", r"c:\P\2026\01\q.xlsx", r"C:\p\top.txt", r"C:\p\sub", r"C:\p\SUB\in\deep.txt", r"C:\p\subway\s.txt"]);
        let p = keep_plan(r"C:\p", &srcs, Path::new(r"E:\"));
        let copy = [
            (pb(r"C:\p\top.txt"), pb(r"E:\")),
            (pb(r"C:\p\sub"), pb(r"E:\")), // whole: the file in it isn't copied again
            (pb(r"c:\P\2026\01\q.xlsx"), pb(r"E:\2026\01")),
            (pb(r"C:\p\2026\02\q.xlsx"), pb(r"E:\2026\02")),
            (pb(r"C:\p\subway\s.txt"), pb(r"E:\subway")),
        ];
        assert_eq!((p.copy.as_slice(), p.left), (&copy[..], 0));
        assert_eq!(p.dirs, [pb("2026"), pb(r"2026\01"), pb(r"2026\02"), pb("subway")]);
        // from a drive's or a share's root
        assert_eq!(keep_plan(r"C:\", &strs(&[r"C:\a\x"]), Path::new(r"E:\b")).copy, [(pb(r"C:\a\x"), pb(r"E:\b\a"))]);
        for root in [r"\\nas\p", r"\\nas\p\"] {
            assert_eq!(keep_plan(root, &strs(&[r"\\nas\p\a\x"]), Path::new(r"E:\b")).copy, [(pb(r"\\nas\p\a\x"), pb(r"E:\b\a"))]);
        }
        // a folder whose place under the target is itself
        let p = keep_plan(r"C:\p", &strs(&[r"C:\p\a\a"]), Path::new(r"C:\p\a"));
        assert_eq!((p.copy.len(), p.dirs.len(), p.left), (0, 0, 1));
        // the words
        let m = SkelMade { made: 10, there: 2, ..Default::default() };
        assert_eq!(keep_text(true, "USB", "프로젝트", 37, &m, false, 0), ("구조째 복사 → USB: 37개 · 하위 폴더 12개 (기준: 프로젝트)".to_string(), false));
        assert_eq!(keep_text(false, "USB", "Project", 37, &m, false, 0), ("With subfolders → USB: 37 items copied · 12 subfolders (from: Project)".to_string(), false));
        let (s, warn) = keep_text(true, "USB", "프로젝트", 37, &m, true, 0);
        assert!(warn && !s.contains("37") && s.ends_with("⇄ 빈 폴더 지우기"), "{s}");
        let (s, warn) = keep_text(false, "USB", "Project", 5, &SkelMade { clash: 1, failed: 1, ..Default::default() }, false, 3);
        assert_eq!((s.as_str(), warn), ("With subfolders → USB: 5 items copied (from: Project) · folders that couldn't be made: 2 · items that couldn't be copied: 3", true));
    }

    // two files of one name, really copied: each in its own subfolder; a file by a folder's name leaves out only its branch
    #[test]
    fn keep_copy_same_names() {
        let root = std::env::temp_dir().join(format!("grids-keep-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        for d in ["01", "02", "03"] {
            std::fs::create_dir_all(root.join(format!(r"src\{d}"))).unwrap();
            std::fs::write(root.join(format!(r"src\{d}\q.txt")), d).unwrap();
        }
        std::fs::create_dir_all(root.join("dst")).unwrap();
        std::fs::write(root.join(r"dst\03"), "file").unwrap();
        let at = |p: &str| root.join(p).to_string_lossy().into_owned();
        let srcs = [at(r"src\01\q.txt"), at(r"src\02\q.txt"), at(r"src\03\q.txt")];
        let base = keep_base("", &srcs).unwrap();
        assert!(same_dir(&base, &at("src")));
        let mut plan = keep_plan(&base, &srcs, &root.join("dst"));
        unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            assert_eq!(keep_copy(&mut plan, &root.join("dst")).unwrap(), (SkelMade { made: 2, clash: 1, ..Default::default() }, false, 1));
            if com {
                CoUninitialize();
            }
        }
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
        assert_eq!((read(r"dst\01\q.txt"), read(r"dst\02\q.txt"), read(r"dst\03")), ("01".into(), "02".into(), "file".into()));
        assert!(srcs.iter().all(|s| Path::new(s).is_file())); // the originals stay
        _ = std::fs::remove_dir_all(&root);
    }
}
