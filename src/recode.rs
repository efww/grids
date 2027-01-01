use crate::*;
use std::os::windows::fs::MetadataExt;

// ---------- ⇄ menu: readable UTF-8 copies of text files that come out garbled elsewhere ----------
// Excel reads a CSV without a BOM in the old code page; a Mac, a phone, a TV or a web service reads Notepad's old
// "ANSI" text as UTF-8. Each selected text file is read as the preview reads it, but strictly (one byte that doesn't
// fit and there is no copy), and saved next to it as "Name (UTF-8).csv" with a BOM, which all of them understand.
// Line breaks and content stay, the copy gets the original's date modified; no file is ever replaced or changed.
// Like Notepad++'s and VS Code's save with encoding, EmEditor's batch conversion.

pub(crate) const ID_RECODE: usize = 1196; // ⇄ menu (1195 is ID_ORG_NAME)
pub(crate) const RECODE_MAX: u64 = 32 << 20; // the file, its UTF-16 and its UTF-8 are in memory together
// no html / xml (they name their encoding inside), nor ini, json or source code (a BOM can break them)
const RECODE_EXTS: [&str; 10] = ["txt", "csv", "tsv", "log", "srt", "smi", "ass", "ssa", "vtt", "lrc"];
const BOM: &[u8] = b"\xEF\xBB\xBF";

// a run is under way: the menu entry is grey meanwhile
static RECODING: AtomicBool = AtomicBool::new(false);
// Grids is closing, or Windows asks to restart / sign out: the worker stops before its next file (merge.rs's too).
pub(crate) static RECODE_STOP: AtomicBool = AtomicBool::new(false);

struct RecodingDone;
impl Drop for RecodingDone {
    fn drop(&mut self) {
        RECODING.store(false, Ordering::SeqCst);
    }
}

pub(crate) fn recode_ext(path: &str) -> bool {
    let name = path.rsplit('\\').next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(_, e)| RECODE_EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

#[derive(Debug, PartialEq)]
pub(crate) enum Recoded {
    Made { bytes: Vec<u8>, old: bool }, // the copy's bytes; old: read in the old code page, which is a guess
    Fine,                               // a UTF-8 BOM already, or plain ASCII: reads right everywhere
    Bad,                                // not text, cut off, or bytes that fit no encoding tried
}

// decode_text_cp's order, but nothing is replaced or dropped on the way: this gets saved.
pub(crate) fn recode(b: &[u8], cp: u32) -> Recoded {
    if b.starts_with(BOM) {
        return Recoded::Fine;
    }
    let made = |text: &[u8], old: bool| Recoded::Made { bytes: [BOM, text].concat(), old };
    let be = b.starts_with(&[0xFE, 0xFF]);
    if be || b.starts_with(&[0xFF, 0xFE]) {
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
        return match String::from_utf16(&u) {
            // a NUL: UTF-32, whose BOM starts like UTF-16's, or no text
            Ok(s) if b.len() % 2 == 0 && !s.contains('\0') => made(s.as_bytes(), false),
            _ => Recoded::Bad,
        };
    }
    if b.contains(&0) || !looks_text(b) {
        return Recoded::Bad;
    }
    if b.is_ascii() {
        return Recoded::Fine;
    }
    match std::str::from_utf8(b) {
        Ok(_) => made(b, false),
        Err(e) if e.error_len().is_none() && !b[..e.valid_up_to()].is_ascii() => Recoded::Bad, // UTF-8 cut at the end
        Err(_) if mostly_utf8(b) => Recoded::Bad, // broken UTF-8: 1252 would take nearly any byte and save it garbled
        // undefined single bytes come out as C1 controls or U+F8F0…, even when asked to be strict
        Err(_) => match ansi_strict(b, cp) {
            Some(s) if !s.contains(|c| matches!(c, '\u{80}'..='\u{9F}' | '\u{F8F0}'..='\u{F8FF}')) => made(s.as_bytes(), true),
            _ => Recoded::Bad,
        },
    }
}

// "Members (UTF-8).csv", " (k)" from the second try on
fn recoded_name(file: &str, k: u32) -> String {
    let n = if k >= 2 { format!(" ({k})") } else { String::new() };
    match file.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem} (UTF-8){n}.{ext}"),
        _ => format!("{file} (UTF-8){n}"),
    }
}

#[derive(Debug, Default, PartialEq)]
struct RecodeCount {
    made: usize,
    old: usize,     // of those, read in the old code page
    fine: usize,    // nothing to fix
    online: usize,  // online-only cloud files: never downloaded for this
    big: usize,     // over RECODE_MAX
    bad: usize,     // couldn't be opened, or Recoded::Bad
    unsaved: usize, // the copy couldn't be written (read-only folder, disk full, path too long)
}

// The status line once the run is over; the code page is named because it is a guess.
fn recode_text(ko: bool, c: &RecodeCount, cp: u32) -> String {
    let none_needed = c.fine > 0 && c.online + c.big + c.bad + c.unsaved == 0;
    let mut t = match (ko, c.made) {
        (true, 0) if none_needed => "만들 사본 없음".to_string(),
        (true, 0) => "UTF-8 사본을 만들지 않았습니다".to_string(),
        (true, n) => format!("UTF-8 사본 {n}개를 만들었습니다"),
        (false, 0) if none_needed => "No copies needed".to_string(),
        (false, 0) => "No UTF-8 copies made".to_string(),
        (false, 1) => "Made 1 UTF-8 copy".to_string(),
        (false, n) => format!("Made {n} UTF-8 copies"),
    };
    let mb = RECODE_MAX >> 20;
    let parts = [
        (c.old, format!("read as CP{cp}"), format!("CP{cp}로 읽음")),
        (c.fine, "already fine".into(), "이미 괜찮음".into()),
        (c.online, "online-only, not downloaded".into(), "온라인 전용이라 건너뜀".into()),
        (c.big, format!("over {mb} MB, skipped"), format!("{mb}MB가 넘어 건너뜀")),
        (c.bad, "couldn't be read".into(), "못 읽음".into()),
        (c.unsaved, "couldn't be saved".into(), "저장하지 못함".into()),
    ];
    for (n, en, k) in parts.into_iter().filter(|p| p.0 > 0) {
        t.push_str(&if ko { format!(" · {k} {n}") } else { format!(" · {n} {en}") });
    }
    t
}

pub(crate) unsafe fn recode_menu(menu: HMENU, ok: bool) {
    let flags = if ok && !RECODING.load(Ordering::SeqCst) { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_RECODE, &HSTRING::from(tr2(M_RECODE)));
}

// Live for files only, all in one file system folder, at least one of them of RECODE_EXTS.
pub(crate) fn recode_ok(picked: &std::result::Result<Vec<String>, Pick>, no_dirs: bool, here: &str) -> bool {
    org_ok(picked, no_dirs, here) && picked.as_ref().is_ok_and(|p| p.iter().any(|f| recode_ext(f)))
}

// Picked from the ⇄ menu: the selection it counted, checked again; the copies are made on a worker thread.
pub(crate) unsafe fn recode_pick(src: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let here = app(|a| a.s.paths[src].clone());
    if !recode_ok(&picked, true, &here) || RECODING.swap(true, Ordering::SeqCst) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let done = RecodingDone; // released when the worker ends, or right away if it can't start
    let files: Vec<String> = picked.unwrap_or_default().into_iter().filter(|p| recode_ext(p)).collect();
    RECODE_STOP.store(false, Ordering::Relaxed); // a cancelled restart may have left it up
    let (ko, cp) = (KO.load(Ordering::Relaxed), legacy_cp());
    set_note(tr("Making UTF-8 copies…", "UTF-8 사본 만드는 중…").into());
    let busy = Busy::new();
    let job = std::thread::Builder::new().spawn(move || {
        let (_busy, _done) = (busy, done);
        let c = recode_all(&files, cp);
        save_note(recode_text(ko, &c, cp), c.bad + c.unsaved > 0);
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

// Worker thread: one file after the other; a failure only counts against that file.
fn recode_all(files: &[String], cp: u32) -> RecodeCount {
    let mut c = RecodeCount::default();
    for p in files {
        if RECODE_STOP.load(Ordering::Relaxed) {
            break;
        }
        let file = Path::new(p);
        let (Ok(m), Some(dir), Some(name)) = (std::fs::metadata(file), file.parent(), file.file_name()) else {
            c.bad += 1; // gone since the menu, or its folder was
            continue;
        };
        if held_cloud_only(m.file_attributes()) {
            c.online += 1;
            continue;
        }
        if m.len() > RECODE_MAX {
            c.big += 1;
            continue;
        }
        let (bytes, old) = match std::fs::read(file).map(|b| recode(&b, cp)) {
            Ok(Recoded::Made { bytes, old }) => (bytes, old),
            Ok(Recoded::Fine) => {
                c.fine += 1;
                continue;
            }
            Ok(Recoded::Bad) | Err(_) => {
                c.bad += 1;
                continue;
            }
        };
        let name = name.to_string_lossy();
        let Ok(saved) = save_unique(dir, |k| recoded_name(&name, k), &bytes) else {
            c.unsaved += 1;
            continue;
        };
        if let (Ok(t), Ok(f)) = (m.modified(), std::fs::File::options().write(true).open(dir.join(saved))) {
            _ = f.set_modified(t);
        }
        c.made += 1;
        c.old += old as usize;
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    const CP949: &[u8] = b"\xC7\xD1\xB1\xDB\r\n"; // 한글

    #[test]
    fn recode_encodings() {
        let made = |text: &str, old: bool| Recoded::Made { bytes: format!("\u{FEFF}{text}").into_bytes(), old };
        assert_eq!(recode(CP949, 949), made("한글\r\n", true));
        assert_eq!(recode(b"caf\xE9", 1252), made("café", true));
        assert_eq!(recode("이름,값\n".as_bytes(), 949), made("이름,값\n", false)); // the body byte for byte
        assert_eq!(recode(b"\xFF\xFE\x5C\xD5a\0", 949), made("한a", false));
        assert_eq!(recode(b"\xFE\xFF\xD5\x5C\0a", 949), made("한a", false));
        for fine in ["\u{FEFF}한글".as_bytes(), b"a,b\r\n", b""] {
            assert_eq!(recode(fine, 949), Recoded::Fine, "{fine:?}");
        }
        for bad in [
            &b"\xFF\xFE\x5C\xD5a"[..],       // UTF-16 of an odd length
            b"\xFF\xFE\x3D\xD8a\0",          // half a surrogate pair
            b"\xFF\xFE\0\0a\0\0\0",          // UTF-32
            b"MZ\x90\0\x03",                 // a program
            &"한글".as_bytes()[..5],         // UTF-8 cut inside a character
            b"\xC7\xD1\xB1",                 // half a CP949 character
            b"\xC7\xD1 \xFF",                // no CP949 byte
        ] {
            assert_eq!(recode(bad, 949), Recoded::Bad, "{bad:?}");
        }
        assert_eq!(recode(b"caf\xE9 \x81", 1252), Recoded::Bad); // undefined in 1252: a C1 control
        // UTF-8 with a broken byte, though every byte is defined in 1252; with fewer good characters it is old text
        let broken = |n: usize| ["é".repeat(n).as_bytes(), b"\xE9 "].concat();
        assert_eq!(recode(&broken(9), 1252), Recoded::Bad);
        assert_eq!(recode(&broken(8), 1252), made(&format!("{}é ", "Ã©".repeat(8)), true));
    }

    #[test]
    fn recode_texts_and_names() {
        assert!(recode_ext(r"C:\p\a.CSV") && recode_ext(r"C:\p\film.smi") && !recode_ext(r"C:\p\a.html") && !recode_ext(r"C:\p.txt\a"));
        assert_eq!(recoded_name("a.b.csv", 1), "a.b (UTF-8).csv");
        assert_eq!(recoded_name(".txt", 2), ".txt (UTF-8) (2)");
        let c = RecodeCount { made: 3, old: 2, fine: 1, bad: 1, ..Default::default() };
        assert_eq!(recode_text(true, &c, 949), "UTF-8 사본 3개를 만들었습니다 · CP949로 읽음 2 · 이미 괜찮음 1 · 못 읽음 1");
        assert_eq!(recode_text(false, &c, 949), "Made 3 UTF-8 copies · 2 read as CP949 · 1 already fine · 1 couldn't be read");
        assert_eq!(recode_text(false, &RecodeCount { made: 1, ..Default::default() }, 949), "Made 1 UTF-8 copy");
        let fine = RecodeCount { fine: 2, ..Default::default() };
        assert_eq!((recode_text(true, &fine, 949), recode_text(false, &fine, 949)), ("만들 사본 없음 · 이미 괜찮음 2".into(), "No copies needed · 2 already fine".into()));
        let big = RecodeCount { fine: 1, big: 1, ..Default::default() };
        assert_eq!(recode_text(true, &big, 949), "UTF-8 사본을 만들지 않았습니다 · 이미 괜찮음 1 · 32MB가 넘어 건너뜀 1");
    }

    #[test]
    fn recode_real_files() {
        let d = std::env::temp_dir().join(format!("grids-recode-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (old, bad) = (d.join("old.csv"), d.join("bad.txt"));
        std::fs::write(&old, CP949).unwrap();
        std::fs::write(&bad, b"\0\x01").unwrap();
        let t = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(t).unwrap();
        let files = [&old, &bad].map(|p| p.to_string_lossy().into_owned());
        for name in ["old (UTF-8).csv", "old (UTF-8) (2).csv"] {
            assert_eq!(recode_all(&files, 949), RecodeCount { made: 1, old: 1, bad: 1, ..Default::default() });
            assert_eq!(std::fs::read(d.join(name)).unwrap(), "\u{FEFF}한글\r\n".as_bytes());
            assert_eq!(std::fs::metadata(d.join(name)).unwrap().modified().unwrap(), t);
        }
        assert_eq!(std::fs::read(&old).unwrap(), CP949);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 4); // nothing made of the unreadable one
        _ = std::fs::remove_dir_all(&d);
    }
}
