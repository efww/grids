use crate::*;
use crate::rename_rules::*;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::os::windows::fs::MetadataExt;
use windows::Win32::Storage::EnhancedStorage::{PKEY_Music_Artist, PKEY_Music_TrackNumber, PKEY_Title};
use windows::Win32::Storage::FileSystem::{CreateFileW, DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime, TIME_ZONE_INFORMATION};
use windows::Win32::UI::Controls::{
    LVCOLUMNW, LVCF_TEXT, LVCF_WIDTH, LVIF_TEXT, LVM_INSERTCOLUMNW, LVM_SETITEMCOUNT, LVN_GETDISPINFOW, LVS_EX_DOUBLEBUFFER, LVS_EX_FULLROWSELECT,
    LVS_NOSORTHEADER, LVS_OWNERDATA, LVS_REPORT, LVS_SHOWSELALWAYS, MEASUREITEMSTRUCT, NMLVDISPINFOW, ODS_DISABLED, ODS_FOCUS, ODT_LISTBOX,
    CDRF_NEWFONT, EM_REPLACESEL, EM_SETCUEBANNER, EM_SETLIMITTEXT, LVIR_BOUNDS, LVIR_LABEL, LVM_GETSUBITEMRECT,
};

// ---------- batch rename (Ctrl+Shift+R): rule stack, live preview, two-phase rename, undo, presets ----------
// The names come from rename_rules.rs; this is the window and the file system part.

const ID_RULES: i32 = 3000;
const ID_ADD: i32 = 3001;
const ID_DEL: i32 = 3002;
const ID_RUP: i32 = 3003;
const ID_RDOWN: i32 = 3004;
const ID_ONOFF: i32 = 3005;
const ID_F0: i32 = 3010; // + 0..3: the rule's text fields
const ID_MODE: i32 = 3014;
const ID_FX: i32 = 3015;
const ID_FY: i32 = 3016;
const ID_LIST: i32 = 3020;
const ID_EXTOK: i32 = 3021;
const ID_PNAME: i32 = 3022;
const ID_PSAVE: i32 = 3023;
const ID_PMENU: i32 = 3024;
const ID_UNDO: i32 = 3025;
const ID_GO: i32 = 3026;
const ID_CLOSE: i32 = 3027;
const ID_LIVE: i32 = 3028; // zero size, a polite live region: the counts once typing stops, a batch's start and outcome
// popup menu picks (TrackPopupMenu returns them, nothing is sent)
const MENU_ADD: usize = 1120; // + kind
const MENU_MODE: usize = 1150; // + mode
const _: () = assert!(MENU_ADD + KINDS.len() <= MENU_MODE);
const MENU_LOAD: usize = 3050; // + preset
const MENU_FORGET: usize = 3075; // + preset
const PRESETS_MAX: usize = 25;

struct Rn {
    h: HWND,
    pane: usize,
    rules: Vec<Rule>, // kept after the window closes, for the next batch
    cur: usize,
    ext: bool,
    dirs: Vec<String>,
    items: Vec<(usize, Src)>,       // folder index, file
    existing: Vec<HashSet<String>>, // per folder: lowercased names there now
    rows: Vec<(String, Status)>,    // new name, status, per item
    err: Option<String>,            // regular expression that doesn't compile
    note: String,                   // last result
    undo: Vec<Undone>,              // last batch: folder, old name, new name, created then
    loading: bool,                  // fields being filled from a rule: their EN_CHANGE is not an edit
    focus: HWND,
    running: Option<Run>,           // a batch (or its undo) on the worker thread: the window is locked
    desc: String,                   // the counts line as last given to screen readers (Rename's, the preview's description)
    said: String,                   // the one last read out (or not to be: at opening, after an outcome)
    taken_read: [bool; 3],          // by Want, for this batch: read, or being read (once per batch: start_taken)
    reading: Option<(usize, usize, Want)>, // being read: files done, of, what; Rename and Undo stay off meanwhile
    list_why: Option<String>,       // why a copied list was not put in the "From a list" rule (the hint line says it)
    icons: HashMap<(String, bool), i32>, // (lowercased extension, folder) -> its type's icon, -1 for none; emptied at each opening
}

thread_local! {
    static RN: RefCell<Rn> = RefCell::new(Rn {
        h: HWND::default(), pane: 0, rules: vec![Rule::new(Kind::Replace)], cur: 0, ext: false, dirs: Vec::new(), items: Vec::new(),
        existing: Vec::new(), rows: Vec::new(), err: None, note: String::new(), undo: Vec::new(), loading: false, focus: HWND::default(),
        running: None, desc: String::new(), said: String::new(), taken_read: [false; 3], reading: None, list_why: None, icons: HashMap::new(),
    });
}

// Same rule as app(): no Win32 call that can come back into rn_proc inside.
fn rn<R>(f: impl FnOnce(&mut Rn) -> R) -> R {
    RN.with(|r| f(&mut r.borrow_mut()))
}

// (steps done, of) while a batch runs, for the taskbar button. try_borrow: may be asked from inside rn().
pub(crate) fn rename_progress() -> Option<(u64, u64)> {
    RN.with(|r| {
        let r = r.try_borrow().ok()?;
        let p = &r.running.as_ref()?.prog;
        Some((p.done.load(Ordering::Relaxed) as u64, p.total.load(Ordering::Relaxed) as u64))
    })
}

// Panes moved (a layout change, a swap): the pane the window was opened from, under its new number. Outside app().
pub(crate) fn rename_pane_moved(to: impl Fn(usize) -> usize) {
    rn(|r| r.pane = to(r.pane));
}

// The UI language now; the _in forms take it, so the tests can ask for both.
fn ko_now() -> bool {
    KO.load(Ordering::Relaxed)
}

fn lang(ko: bool, en: &'static str, k: &'static str) -> &'static str {
    if ko { k } else { en }
}

fn kind_name(k: Kind) -> &'static str {
    kind_name_in(k, ko_now())
}

fn kind_name_in(kd: Kind, ko: bool) -> &'static str {
    let tr = |en, k| lang(ko, en, k);
    match kd {
        Kind::Replace => tr("Replace", "바꾸기"),
        Kind::Insert => tr("Insert text", "글자 넣기"),
        Kind::Remove => tr("Remove", "지우기"),
        Kind::Number => tr("Numbering", "번호"),
        Kind::Date => tr("Date", "날짜"),
        Kind::Case => tr("Case", "대소문자"),
        Kind::Trim => tr("Trim spaces", "공백 정리"),
        Kind::List => tr("From a list", "목록에서"),
        Kind::Subs => tr("Match subtitles to videos", "자막을 영상에 맞추기"),
        Kind::Pad => tr("Pad numbers", "번호 자릿수 맞추기"),
        Kind::Unique => tr("Number the clashes", "겹치면 번호 붙이기"),
        Kind::Song => tr("From song info", "곡 정보로"),
        Kind::RealExt => tr("Match the real file type", "실제 형식으로 확장자 맞추기"),
        Kind::Garbled => tr("Repair garbled names", "깨진 이름 되살리기"),
    }
}

// What a rule can do, for the Add menu: a name before and after (the test puts each through the real rules).
fn kind_example_in(kd: Kind, ko: bool) -> (&'static str, &'static str) {
    let ex = |en, k| if ko { k } else { en };
    match kd {
        Kind::Replace => ex(("report_draft", "report_final"), ("보고서_초안", "보고서_최종")),
        Kind::Insert => ex(("memo", "team_memo"), ("메모", "회의_메모")),
        Kind::Remove => ("IMG_0012", "0012"),
        Kind::Number => ex(("photo", "1_photo"), ("사진", "1_사진")),
        Kind::Date => ex(("memo", "20261224_memo"), ("메모", "20261224_메모")),
        Kind::Case => ("PHOTO", "photo"),
        // four spaces: in the menu's font two look like one
        Kind::Trim => ex(("trip    photo", "trip photo"), ("여행    사진", "여행 사진")),
        Kind::List => ex(("1", "Anna Kim"), ("1", "김하나")),
        Kind::Subs => ex(("show ep03.srt", "Show.S01E03.srt"), ("드라마 3화.smi", "Drama.S01E03.smi")),
        Kind::Pad => ex(("ep1", "ep01"), ("1화", "01화")),
        // two files: one name alone never clashes
        Kind::Unique => ex(("photo, photo", "photo, photo (2)"), ("사진, 사진", "사진, 사진 (2)")),
        Kind::Song => ex(("Track01", "01 Artist - Title"), ("Track01", "01 가수 - 제목")),
        Kind::RealExt => ex(("photo.jpg", "photo.webp"), ("사진.jpg", "사진.webp")),
        Kind::Garbled => ex(("My%20photo", "My photo"), ("%EB%B3%B4", "보")),
    }
}

struct Spec {
    fields: [&'static str; 4], // "" = not used
    mode: &'static str,
    modes: Vec<&'static str>,
    flags: [&'static str; 2],
    hint: &'static str,
}

fn spec(k: Kind) -> Spec {
    spec_in(k, ko_now())
}

fn spec_in(k: Kind, ko: bool) -> Spec {
    let tr = |en, k| lang(ko, en, k);
    let place = || vec![tr("Before the name", "이름 앞"), tr("After the name", "이름 뒤"), tr("Instead of the name", "이름 대신")];
    let none = Spec { fields: [""; 4], mode: "", modes: vec![], flags: ["", ""], hint: "" };
    match k {
        Kind::Replace => Spec {
            fields: [tr("Find", "찾을 글자"), tr("Replace with", "바꿀 글자"), "", ""],
            flags: [tr("Match case", "대소문자 구분"), tr("Regular expression", "정규식")],
            hint: tr("Regular expression: $1, $2 … put back groups", "정규식: $1, $2 … 로 묶음을 다시 넣음"),
            ..none
        },
        Kind::Insert => Spec {
            fields: [tr("Text", "글자"), tr("Position", "위치"), "", ""],
            mode: tr("Where", "넣을 곳"),
            modes: vec![tr("At the start", "맨 앞"), tr("At the end", "맨 뒤"), tr("At position", "위치에")],
            hint: tr("Position: characters before it (0 = start)", "위치: 앞에 남길 글자 수 (0 = 맨 앞)"),
            ..none
        },
        Kind::Remove => Spec {
            fields: [tr("Characters", "글자 수"), tr("Position", "위치"), "", ""],
            mode: tr("Counted from", "기준"),
            modes: vec![tr("Start", "앞에서"), tr("End", "뒤에서")],
            hint: tr("Position: characters skipped first", "위치: 먼저 건너뛸 글자 수"),
            ..none
        },
        Kind::Number => Spec {
            fields: [tr("Start", "시작"), tr("Step", "간격"), tr("Digits", "자릿수"), tr("Separator", "구분자")],
            mode: tr("Place", "자리"),
            modes: place(),
            hint: tr("Digits empty: as many as needed (01 … 12)", "자릿수를 비우면 필요한 만큼 (01 … 12)"),
            ..none
        },
        Kind::Date => Spec {
            fields: [tr("Pattern", "형식"), tr("Separator", "구분자"), "", ""],
            mode: tr("Place", "자리"),
            modes: place(),
            flags: [tr("Photos, videos: date taken (else modified)", "사진·동영상은 찍은 날짜 (없으면 수정한 날짜)"), ""],
            hint: tr("Date: yyyy yy MM dd HH mm ss", "날짜: yyyy yy MM dd HH mm ss"),
            ..none
        },
        Kind::Case => Spec { mode: tr("Case", "대소문자"), modes: vec!["lowercase", "UPPERCASE", "Title Case"], ..none },
        Kind::Trim => Spec { hint: tr("Spaces at both ends and doubled spaces", "양 끝 공백과 겹친 공백"), ..none },
        // the hint says how many lines and items (list_hint)
        Kind::List => Spec { fields: [tr("Name list", "이름 목록"), "", "", ""], ..none },
        Kind::Subs => none, // the hint counts what it found (subs_hint)
        Kind::Pad => Spec {
            fields: [tr("Digits", "자릿수"), "", "", ""],
            mode: tr("Numbers", "채울 번호"),
            modes: vec![tr("All numbers", "모든 번호"), tr("First number only", "첫 번째 번호만"), tr("Last number only", "마지막 번호만")],
            hint: tr("Digits empty: as many as the longest number (1 → 01)", "자릿수를 비우면 가장 긴 번호에 맞춤 (1 → 01)"),
            ..none
        },
        Kind::Unique => Spec {
            mode: tr("Style", "모양"),
            modes: vec![tr("name (2)", "이름 (2)"), tr("name_2", "이름_2"), tr("name-2", "이름-2")],
            hint: tr("Only names that clash get a number; the first keeps its name", "겹치는 이름에만 번호를 붙이고 첫 파일은 그대로 둡니다"),
            ..none
        },
        // once the info is read the hint counts the files (song_hint)
        Kind::Song => Spec {
            mode: tr("Format", "형식"),
            modes: vec![tr("number title", "번호 제목"), tr("artist - title", "가수 - 제목"), tr("number artist - title", "번호 가수 - 제목")],
            hint: tr("Music files without the info keep their names", "정보가 없는 음악은 이름을 그대로 둡니다"),
            ..none
        },
        // once the files are read the hint counts them (real_hint)
        Kind::RealExt => Spec { hint: tr("Files that are right, or not surely known, stay as they are", "이미 맞거나 확실하지 않은 파일은 그대로 둡니다"), ..none },
        Kind::Garbled => Spec { hint: tr("Only names that are surely garbled change (%EB%B3%B4 → 보)", "확실히 깨진 이름만 바꿉니다 (%EB%B3%B4 → 보)"), ..none },
    }
}

// A list rule's hint: lines against items, or how to fill it when empty.
fn list_hint(text: &str, items: &[Src], ko: bool) -> String {
    let lines = list_count(text);
    if lines == 0 {
        return lang(ko, "Paste names copied from Excel or Notepad (Ctrl+V), one per line, or current name<Tab>new name", "엑셀·메모장에서 복사한 이름을 붙여넣기 (Ctrl+V): 한 줄에 하나, 또는 지금 이름<Tab>새 이름").into();
    }
    let n = items.len();
    let keep = list_names(text, items).iter().filter(|x| x.is_none()).count();
    let (l, i, k) = (group_digits(lines as u64), group_digits(n as u64), group_digits(keep as u64));
    let (lw, iw) = (if lines == 1 { "line" } else { "lines" }, if n == 1 { "item" } else { "items" });
    match (ko, keep) {
        (true, 0) => format!("목록 {l}줄 · 항목 {i}개"),
        (true, _) => format!("목록 {l}줄 · 항목 {i}개 — {k}개는 그대로"),
        (false, 0) => format!("{l} {lw} · {i} {iw}"),
        (false, 1) => format!("{l} {lw} · {i} {iw} — 1 keeps its name"),
        (false, _) => format!("{l} {lw} · {i} {iw} — {k} keep their names"),
    }
}

// The subtitle rule's hint: what it found, or that the videos are missing.
fn subs_hint(items: &[Src], ko: bool) -> String {
    let [v, s, paired] = sub_counts(items);
    if v == 0 {
        return lang(ko, "Select the videos too, or open this with nothing selected", "영상도 함께 고르거나, 아무것도 고르지 않고 여세요").into();
    }
    let (vw, sw) = (if v == 1 { "video" } else { "videos" }, if s == 1 { "subtitle" } else { "subtitles" });
    let (v, s, paired) = (group_digits(v as u64), group_digits(s as u64), group_digits(paired as u64));
    if ko { format!("영상 {v}개 · 자막 {s}개 · 짝지은 자막 {paired}개") } else { format!("{v} {vw} · {s} {sw} · {paired} matched") }
}

// The song rule's hint once the info is read.
fn song_hint(mode: u8, items: &[Src], ko: bool) -> String {
    let [n, without] = song_counts(mode, items);
    let files = if n == 1 { "music file" } else { "music files" };
    let (n, without) = (group_digits(n as u64), group_digits(without as u64));
    if ko { format!("음악 {n}개 · 정보가 없어 그대로 두는 것 {without}개") } else { format!("{n} {files} · {without} left as is, without the info") }
}

// The real-type rule's hint once the files are read.
fn real_hint(items: &[Src], ko: bool) -> String {
    let [wrong, bare, unknown] = real_counts(items).map(|n| group_digits(n as u64));
    if ko { format!("확장자가 틀린 파일 {wrong}개 · 없는 파일 {bare}개 · 알 수 없는 파일 {unknown}개") } else { format!("Wrong extension: {wrong} · none: {bare} · not recognized: {unknown}") }
}

// One line in the rule list.
fn summary(r: &Rule) -> String {
    summary_in(r, ko_now())
}

fn summary_in(r: &Rule, ko: bool) -> String {
    let sp = spec_in(r.kind, ko);
    let mode = sp.modes.get(r.mode as usize).copied().unwrap_or("");
    let detail = match r.kind {
        Kind::Replace => {
            let mut t = format!("\"{}\" → \"{}\"", r.f[0], r.f[1]);
            if r.x {
                t += " · Aa";
            }
            if r.y {
                t += " · .*";
            }
            t
        }
        Kind::Insert if r.mode == 2 => format!("\"{}\" · {mode} {}", r.f[0], r.f[1].trim()),
        Kind::Insert => format!("\"{}\" · {mode}", r.f[0]),
        Kind::Remove => format!("{} · {mode} {}", r.f[0].trim(), r.f[1].trim()),
        Kind::Number => format!("{}, {} … · {mode}", number_text(r, 0, 2), number_text(r, 1, 2)),
        // words only: this line is what screen readers read for the row (rule_speech)
        Kind::Date if r.x => format!("{} · {mode} · {}", r.f[0], lang(ko, "date taken", "찍은 날짜")),
        Kind::Date => format!("{} · {mode}", r.f[0]),
        Kind::Pad if !r.f[0].trim().is_empty() => format!("{} {} · {mode}", sp.fields[0], r.f[0].trim()),
        Kind::Case | Kind::Pad | Kind::Unique | Kind::Song => mode.to_string(),
        Kind::Trim | Kind::Subs | Kind::RealExt | Kind::Garbled => String::new(),
        Kind::List => {
            let n = list_count(&r.f[0]);
            let first: String = list_lines(&r.f[0]).iter().map(|l| l.trim()).find(|l| !l.is_empty() && !l.starts_with("Name\t") && !l.starts_with("이름\t")).unwrap_or("").replace('\t', " · ").chars().take(30).collect();
            match (ko, n) {
                (_, 0) => lang(ko, "empty", "비어 있음").into(),
                (true, _) => format!("{n}줄 · 첫 줄 \"{first}\""),
                (false, 1) => format!("1 line · first \"{first}\""),
                (false, _) => format!("{n} lines · first \"{first}\""),
            }
        }
    };
    let kind = kind_name_in(r.kind, ko);
    if detail.is_empty() { kind.into() } else { format!("{kind}: {detail}") }
}

fn on_word(on: bool, ko: bool) -> &'static str {
    if on { lang(ko, "on", "켬") } else { lang(ko, "off", "끔") }
}

// A rule row's text, which screen readers read (the row draws the same number and summary, with a check glyph);
// the reader adds where it is in the list ("2 of 3").
fn rule_speech(num: usize, r: &Rule, ko: bool) -> String {
    format!("{num}. {} · {}", summary_in(r, ko), on_word(r.on, ko))
}

// The counts line above the preview; also the description of Rename and the preview, read out once typing stops.
fn sum_text(n: usize, changed: usize, bad: usize, err: Option<&str>, ko: bool) -> String {
    match (err, ko) {
        (Some(e), false) => format!("Bad regular expression: {}", e.lines().last().unwrap_or("")),
        (Some(e), true) => format!("정규식 오류: {}", e.lines().last().unwrap_or("")),
        (None, false) => format!("{n} items · {changed} to rename · {bad} problems"),
        (None, true) => format!("{n}개 · 바꿀 것 {changed} · 문제 {bad}"),
    }
}

// What a drawn button shows, and whether in the icon font.
fn button_label(id: i32, rule: Option<&Rule>, ko: bool) -> (String, bool) {
    let tr = |en, k| lang(ko, en, k);
    match id {
        ID_ADD => (format!("{} ▾", tr("Add", "추가")), false),
        ID_DEL => (tr("Remove", "빼기").into(), false),
        ID_RUP => ("\u{E74A}".into(), true),
        ID_RDOWN => ("\u{E74B}".into(), true),
        ID_ONOFF => (tr("On / off", "켜기/끄기").into(), false),
        ID_MODE => (rule.map(|r| format!("{} ▾", spec_in(r.kind, ko).modes.get(r.mode as usize).copied().unwrap_or(""))).unwrap_or_default(), false),
        ID_PSAVE => (tr("Save", "저장").into(), false),
        ID_PMENU => (format!("{} ▾", tr("Presets", "프리셋")), false),
        ID_UNDO => (tr("Undo", "되돌리기").into(), false),
        ID_GO => (tr("Rename", "이름 바꾸기").into(), false),
        ID_CLOSE => (tr("Close", "닫기").into(), false),
        _ => (String::new(), false),
    }
}

// The same button's name for a screen reader (its window text): words for the arrows, no ▾, and the mode
// button says what it is for ("Where: At the end").
fn button_name(id: i32, rule: Option<&Rule>, ko: bool) -> String {
    match id {
        ID_RUP => lang(ko, "Move rule up", "규칙 위로").into(),
        ID_RDOWN => lang(ko, "Move rule down", "규칙 아래로").into(),
        ID_MODE => match rule.map(|r| (r, spec_in(r.kind, ko))) {
            Some((r, sp)) if !sp.modes.is_empty() => format!("{}: {}", sp.mode, sp.modes.get(r.mode as usize).copied().unwrap_or("")),
            _ => String::new(), // hidden: this rule has no mode
        },
        _ => button_label(id, rule, ko).0.trim_end_matches(" ▾").to_string(),
    }
}

// The drawn check boxes: on or off, and their label. None: not one, or this rule doesn't use it.
fn check_state(id: i32, rule: Option<&Rule>, ext: bool, ko: bool) -> Option<(bool, &'static str)> {
    let (on, label) = match id {
        ID_EXTOK => (ext, lang(ko, "Include extension", "확장자도 바꾸기")),
        ID_FX | ID_FY => rule.map(|r| (if id == ID_FX { r.x } else { r.y }, spec_in(r.kind, ko).flags[(id - ID_FX) as usize]))?,
        _ => return None,
    };
    (!label.is_empty()).then_some((on, label))
}

// Their name for a screen reader, the state in it ("Include extension: off"): a drawn button has no checked state.
fn check_name(id: i32, rule: Option<&Rule>, ext: bool, ko: bool) -> Option<String> {
    check_state(id, rule, ext, ko).map(|(on, label)| format!("{label}: {}", on_word(on, ko)))
}

fn status_text(s: Status) -> &'static str {
    match s {
        Status::Same => tr("unchanged", "그대로"),
        Status::Ok => "",
        Status::Empty => tr("empty name", "빈 이름"),
        Status::BadChar => tr("character not allowed in names", "이름에 쓸 수 없는 글자"),
        Status::Reserved => tr("name reserved by Windows", "Windows 예약 이름"),
        Status::TrailingDot => tr("ends with a space or dot", "공백이나 점으로 끝남"),
        Status::TooLong => tr("name too long", "이름이 너무 김"),
        Status::Duplicate => tr("same name twice", "같은 이름이 둘 이상"),
        Status::Exists => tr("a file with this name exists", "같은 이름의 파일이 있음"),
    }
}

// ---------- layout ----------

struct Geo {
    ctl: Vec<(i32, RECT)>,
    titles: [RECT; 3], // rules, rule editor, preview
    summary: RECT,
    labels: [RECT; 5], // text fields 0..3, mode
    fields: [RECT; 5], // their backgrounds (the mode button fills its own)
    hint: RECT,
    note: RECT,
    pname: RECT,
    lists: [RECT; 2], // frames around the rule list and the preview
    x_row: RECT,      // the first check box of a date rule: the third field row, which that rule leaves empty (place_x)
}

// Left: rule list (takes the height that is left, 70..170 DIP), its buttons, the rule's fields, presets.
// Right: the preview. Bottom: extension option, result line, Undo / Rename / Close.
// A kind has a mode or the two check boxes, never both, so they share a row; the date rule has both, so its
// check box goes to the third field row instead (x_row, place_x).
fn geo(w: i32, h: i32, dpi: i32, fh: i32) -> Geo {
    let s = |v: i32| v * dpi / 96;
    let th = fh + s(4);
    // everything left of the preview but the rule list, for these spacings
    let below = |pad: i32, gap: i32, rh: i32, hint_h: i32, tg: i32| pad + th + s(4) + gap + rh + tg + th + s(4) + 5 * (rh + gap) + hint_h + gap + rh + gap + rh + pad;
    let normal = (s(12), s(6), s(28).max(fh + s(10)), fh * 2 + s(4), s(12), s(70));
    // a short window (a 640 × 480 screen): tighter rows, a one-line hint, a shorter rule list
    let tight = (s(8), s(4), s(22).max(fh + s(6)), fh + s(2), s(6), s(40));
    let (n0, n1, n2, n3, n4, _) = normal;
    let (pad, gap, rh, hint_h, tg, lb_min) = if h >= below(n0, n1, n2, n3, n4) + normal.5 { normal } else { tight };
    let lw = s(340);
    let (x0, x1) = (pad, pad + lw);
    let r = |l: i32, t: i32, rr: i32, b: i32| RECT { left: l, top: t, right: rr, bottom: b };
    let mut ctl = Vec::new();
    let t_rules = r(x0, pad, x1, pad + th);
    let lb_h = (h - below(pad, gap, rh, hint_h, tg)).clamp(lb_min, s(170));
    let lb = r(x0, t_rules.bottom + s(4), x1, t_rules.bottom + s(4) + lb_h);
    ctl.push((ID_RULES, lb));
    let by = lb.bottom + gap;
    let bw = (lw - 4 * gap) / 5;
    for (k, id) in [ID_ADD, ID_DEL, ID_RUP, ID_RDOWN, ID_ONOFF].into_iter().enumerate() {
        let l = x0 + k as i32 * (bw + gap);
        ctl.push((id, r(l, by, if k == 4 { x1 } else { l + bw }, by + rh)));
    }
    let t_edit = r(x0, by + rh + tg, x1, by + rh + tg + th);
    let (mut labels, mut fields) = ([RECT::default(); 5], [RECT::default(); 5]);
    let lx = x0 + s(110);
    for k in 0..5 {
        let y = t_edit.bottom + s(4) + k as i32 * (rh + gap);
        labels[k] = r(x0, y, lx - gap, y + rh);
        fields[k] = r(lx, y, x1, y + rh);
        if k < 4 {
            let top = y + (rh - fh) / 2;
            ctl.push((ID_F0 + k as i32, r(lx + s(8), top, x1 - s(8), top + fh)));
        }
    }
    ctl.push((ID_MODE, fields[4]));
    let half = (lw - gap) / 2;
    let fy = fields[4].top;
    ctl.push((ID_FX, r(x0, fy, x0 + half, fy + rh)));
    ctl.push((ID_FY, r(x0 + half + gap, fy, x1, fy + rh)));
    let hint = r(x0, fields[4].bottom + s(2), x1, fields[4].bottom + s(2) + hint_h);
    // bottom bar, and the preset row above it on the left
    let yb = h - pad - rh;
    let yp = yb - gap - rh;
    let pname = r(x0, yp, x0 + s(160), yp + rh);
    let top = yp + (rh - fh) / 2;
    ctl.push((ID_PNAME, r(pname.left + s(8), top, pname.right - s(8), top + fh)));
    let pm = r(x1 - s(100), yp, x1, yp + rh);
    ctl.push((ID_PMENU, pm));
    ctl.push((ID_PSAVE, r(pname.right + gap, yp, pm.left - gap, yp + rh)));
    ctl.push((ID_EXTOK, r(x0, yb, x0 + s(170), yb + rh)));
    let mut xr = w - pad;
    for (id, bw) in [(ID_CLOSE, s(80)), (ID_GO, s(110)), (ID_UNDO, s(90))] {
        ctl.push((id, r(xr - bw, yb, xr, yb + rh)));
        xr -= bw + gap;
    }
    let note = r(x0 + s(170) + s(12), yb, xr - s(6), yb + rh);
    // preview on the right
    let xp = x1 + s(16);
    let t_prev = r(xp, pad, w - pad, pad + th);
    let lv = r(xp, lb.top, w - pad, yb - gap);
    ctl.push((ID_LIST, lv));
    let summary = RECT { left: xp + s(80), ..t_prev };
    let out = |rc: RECT| r(rc.left - 1, rc.top - 1, rc.right + 1, rc.bottom + 1);
    let x_row = r(x0, labels[2].top, x1, labels[2].bottom);
    Geo { ctl, titles: [t_rules, t_edit, t_prev], summary, labels, fields, hint, note, pname, lists: [out(lb), out(lv)], x_row }
}

// Where the first check box goes: a date rule has a mode (its Place button fills the mode row), so its box takes
// the third field row it leaves empty; every other kind keeps it in the mode row. The tab order follows the place.
unsafe fn place_x(h: HWND, g: &Geo) {
    let date = rn(|r| r.rules.get(r.cur).is_some_and(|x| x.kind == Kind::Date));
    let Some(&(_, row)) = g.ctl.iter().find(|(id, _)| *id == ID_FX) else { return };
    let rc = if date { g.x_row } else { row };
    let after = item(h, if date { ID_F0 + 1 } else { ID_MODE });
    _ = SetWindowPos(item(h, ID_FX), Some(after), rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top, SWP_NOACTIVATE);
}

unsafe fn geo_now(h: HWND) -> Geo {
    let mut rc = RECT::default();
    _ = GetClientRect(h, &mut rc);
    let (dpi, fh) = app(|a| (a.dpi, a.fh));
    geo(rc.right, rc.bottom, dpi, fh)
}

// Smallest window, in DIP: its client (about 584 × 361) still holds every control (rename_layout test).
const MIN_W: i32 = 600;
const MIN_H: i32 = 400;

// Smallest window size in pixels at this DPI, never more than the work area (WM_GETMINMAXINFO, rename_refont).
fn min_size(dpi: i32, work: RECT) -> (i32, i32) {
    ((MIN_W * dpi / 96).min(work.right - work.left).max(1), (MIN_H * dpi / 96).min(work.bottom - work.top).max(1))
}

// One rule row: the text plus its padding (WM_MEASUREITEM, and again after a DPI change).
fn rule_row_h(fh: i32, dpi: i32) -> i32 {
    fh + 10 * dpi / 96
}

// After a DPI change, from apply_font before the old font is deleted: every control takes the new font
// (the list view passes it on to its header), the rule rows their new height, the window its new smallest size.
pub(crate) unsafe fn rename_refont() {
    let h = rn(|r| r.h);
    if h.0.is_null() {
        return;
    }
    let (font, fh, dpi) = app(|a| (a.font, a.fh, a.dpi));
    let mut c = GetWindow(h, GW_CHILD).unwrap_or_default();
    while !c.0.is_null() {
        SendMessageW(c, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        c = GetWindow(c, GW_HWNDNEXT).unwrap_or_default();
    }
    let lb = item(h, ID_RULES);
    SendMessageW(lb, LB_SETITEMHEIGHT, Some(WPARAM(0)), Some(LPARAM(rule_row_h(fh, dpi) as isize)));
    _ = InvalidateRect(Some(lb), None, true); // the parent clips its children: layout() alone leaves the old rows
    if !IsIconic(h).as_bool() && !IsZoomed(h).as_bool() {
        let work = work_area(h);
        let (mw, mh) = min_size(dpi, work);
        let mut rc = RECT::default();
        _ = GetWindowRect(h, &mut rc);
        let (w, ht) = ((rc.right - rc.left).max(mw), (rc.bottom - rc.top).max(mh));
        if (w, ht) != (rc.right - rc.left, rc.bottom - rc.top) {
            let x = rc.left.min(work.right - w).max(work.left);
            let y = rc.top.min(work.bottom - ht).max(work.top);
            _ = SetWindowPos(h, None, x, y, w, ht, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
    layout(h);
}

// Work area of the monitor h is on; the primary one's if that can't be read (never an empty rect).
unsafe fn work_area(h: HWND) -> RECT {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() && mi.rcWork.right > mi.rcWork.left {
        return mi.rcWork;
    }
    let mut r = RECT::default();
    if SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() && r.right > r.left {
        return r;
    }
    RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) }
}

unsafe fn item(h: HWND, id: i32) -> HWND {
    GetDlgItem(Some(h), id).unwrap_or_default()
}

unsafe fn layout(h: HWND) {
    let g = geo_now(h);
    for (id, r) in &g.ctl {
        _ = MoveWindow(item(h, *id), r.left, r.top, r.right - r.left, r.bottom - r.top, false);
    }
    place_x(h, &g);
    _ = InvalidateRect(Some(h), None, false);
}

// ---------- opening: the active pane's selection, or every file in its folder ----------

// A FILETIME (UTC) as local [year, month, day, hour, minute, second]; [0; 6] if it can't be converted.
// The one conversion for every date Grids shows (preview, Everything results, rename, table copy): each date
// gets the daylight-saving rule of its own day, as Explorer's Date modified column does. FileTimeToLocalFileTime
// would apply today's offset to a date in the other season and be an hour off.
pub(crate) fn local_date(ft: u64) -> [u16; 6] {
    local_date_in(ft, None)
}

// The same in a given time zone (None = the system's); the tests pin one with daylight saving.
pub(crate) fn local_date_in(ft: u64, tz: Option<&TIME_ZONE_INFORMATION>) -> [u16; 6] {
    let ft = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let (mut utc, mut st) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc).is_err() || SystemTimeToTzSpecificLocalTime(tz.map(|t| t as *const _), &utc, &mut st).is_err() {
            return [0; 6];
        }
    }
    [st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond]
}

// [2026, 3, 8, 1, 5, ..] -> "2026-03-08 01:05", the way every date in Grids is written.
pub(crate) fn date_min(d: [u16; 6]) -> String {
    format!("{:04}-{:02}-{:02} {:02}:{:02}", d[0], d[1], d[2], d[3], d[4])
}

fn folder_names(dir: &str) -> HashSet<String> {
    std::fs::read_dir(dir).map(|rd| until_err(rd, &mut false).map(|e| e.file_name().to_string_lossy().to_lowercase()).collect()).unwrap_or_default()
}

fn file_date(path: &str) -> [u16; 6] {
    std::fs::metadata(path).map(|m| local_date(m.last_write_time())).unwrap_or([0; 6])
}

// One read of a folder: its names as folder_names gives them, and each name exactly as listed -> last write
// FILETIME. On Windows a DirEntry's metadata comes with the listing, so a NAS folder of 5,000 photos is one
// listing, not 5,000 round trips. Links (0x400) carry their own time there, not the target's: left out.
// shortcut: a hard link renamed under another name can show a stale time here (as Explorer's Date modified
// column does); read each such file with file_date if that ever matters.
fn read_folder(dir: &str) -> (HashSet<String>, HashMap<String, u64>) {
    let (mut names, mut dates) = (HashSet::new(), HashMap::new());
    for e in until_err(std::fs::read_dir(dir).into_iter().flatten(), &mut false) {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(m) = e.metadata().ok().filter(|m| m.file_attributes() & 0x400 == 0) {
            dates.insert(name.clone(), m.last_write_time());
        }
        names.insert(name.to_lowercase());
    }
    (names, dates)
}

// Each item's date from its folder's listing; a name not in it (a link, a file made since, a folder that
// couldn't be listed, a case-sensitive folder's other spelling) is asked for on its own.
fn dates_from_listing(items: &mut [(usize, Src)], listed: &[HashMap<String, u64>], fallback: impl Fn(&str) -> [u16; 6]) {
    for (d, s) in items {
        s.date = match listed[*d].get(&s.name) {
            Some(&ft) => local_date(ft),
            None => fallback(&s.path),
        };
    }
}

// (folders, items, the names in each folder now). Only real files and folders: a virtual item (a phone, a
// ZIP's inside) has no path to rename.
unsafe fn gather(i: usize) -> Option<(Vec<String>, Vec<(usize, Src)>, Vec<HashSet<String>>)> {
    let fv = view_of::<IFolderView2>(i)?;
    let sel = fv.ItemCount(SVGIO_SELECTION).unwrap_or(0) > 0;
    let what = if sel { SVGIO_SELECTION } else { SVGIO_ALLVIEW };
    let arr: IShellItemArray = fv.Items(_SVGIO(what.0 | SVGIO_FLAG_VIEWORDER.0)).or_else(|_| fv.Items(what)).ok()?;
    let n = arr.GetCount().unwrap_or(0);
    if n > SEND_MAX {
        set_note(tr("Too many items to rename (over 10,000)", "항목이 너무 많아 이름을 바꾸지 않음 (1만 개 초과)").into());
        return None;
    }
    let (mut dirs, mut items) = (Vec::<String>::new(), Vec::new());
    for k in 0..n {
        let Ok(it) = arr.GetItemAt(k) else { continue };
        let attr = it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).unwrap_or_default().0;
        let is_dir = real_folder(attr);
        if is_dir && !sel {
            continue; // nothing selected: files only
        }
        let Ok(path) = it.GetDisplayName(SIGDN_FILESYSPATH).map(|p| pwstr(p)) else { continue };
        let p = Path::new(&path);
        let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else { continue }; // a drive root
        let dir = dir.to_string_lossy().into_owned();
        let d = dirs.iter().position(|x| x.eq_ignore_ascii_case(&dir)).unwrap_or_else(|| {
            dirs.push(dir);
            dirs.len() - 1
        });
        items.push((d, Src { name: name.to_string_lossy().into_owned(), is_dir, date: [0; 6], taken: None, song: None, real: None, path }));
    }
    let (existing, listed): (Vec<_>, Vec<_>) = dirs.iter().map(|d| read_folder(d)).unzip();
    dates_from_listing(&mut items, &listed, file_date);
    Some((dirs, items, existing))
}

pub(crate) unsafe fn open_rename(i: usize) {
    // a batch still running: its files stay, the window only comes to the front
    if let Some(h) = rn(|r| r.running.as_ref().map(|_| r.h)) {
        if !h.0.is_null() {
            _ = SetForegroundWindow(h);
        }
        return;
    }
    recover(app(|a| a.main)); // an earlier batch cut off, its drive back since: finished first
    let Some((dirs, items, existing)) = gather(i) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    if items.is_empty() {
        warn(tr("Nothing to rename here", "이름을 바꿀 파일이 없음").into());
        return;
    }
    let title = HSTRING::from(format!("{} - {}", tr("Batch rename", "일괄 이름 바꾸기"), short_name(&dirs[0])));
    let open = rn(|r| {
        (r.pane, r.dirs, r.items, r.existing, r.note) = (i, dirs, items, existing, String::new());
        new_batch(r);
        clear_lists(r);
        r.icons.clear();
        r.h
    });
    if !open.0.is_null() {
        // already open: it takes the new files, rules stay (a list's names don't)
        _ = SetWindowTextW(open, &title);
        refresh_rows();
        load_editor();
        update_preview();
        _ = SetForegroundWindow(open);
        return;
    }
    let (main, dpi) = app(|a| (a.main, a.dpi));
    let work = work_area(main);
    let w = (980 * dpi / 96).min(work.right - work.left);
    let ht = (640 * dpi / 96).min(work.bottom - work.top);
    let mut rc = RECT::default();
    _ = GetWindowRect(main, &mut rc);
    let x = ((rc.left + rc.right - w) / 2).clamp(work.left, work.right - w);
    let y = ((rc.top + rc.bottom - ht) / 2).clamp(work.top, work.bottom - ht);
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MAXIMIZEBOX | WS_CLIPCHILDREN;
    let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("GridsRename"), &title, style, x, y, w, ht, Some(main), None, None, None) else {
        return;
    };
    rn(|r| r.h = h);
    let font = app(|a| a.font);
    let tab = WS_TABSTOP.0;
    // rows with their text too (rule_speech): drawn from RN, read out by screen readers
    let lb = (LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32 | WS_VSCROLL.0 | tab;
    child(h, w!("LISTBOX"), w!(""), lb, WINDOW_EX_STYLE(0), ID_RULES, font);
    let btn = BS_OWNERDRAW as u32 | tab;
    for id in [ID_ADD, ID_DEL, ID_RUP, ID_RDOWN, ID_ONOFF] {
        child(h, w!("BUTTON"), w!(""), btn, WINDOW_EX_STYLE(0), id, font);
    }
    for k in 0..4 {
        child(h, w!("EDIT"), w!(""), ES_AUTOHSCROLL as u32 | tab, WINDOW_EX_STYLE(0), ID_F0 + k, font);
    }
    // the first field takes a list rule's names: thousands of them, past a field's usual 30,000 characters
    let f0 = item(h, ID_F0);
    SendMessageW(f0, EM_SETLIMITTEXT, Some(WPARAM(0)), None);
    _ = SetWindowSubclass(f0, Some(list_paste_proc), 3, 0);
    for id in [ID_MODE, ID_FX, ID_FY] {
        child(h, w!("BUTTON"), w!(""), btn, WINDOW_EX_STYLE(0), id, font);
    }
    let lv_style = LVS_REPORT | LVS_OWNERDATA | LVS_SHOWSELALWAYS | LVS_NOSORTHEADER;
    let lv = child(h, w!("SysListView32"), w!(""), lv_style | tab, WINDOW_EX_STYLE(0), ID_LIST, font);
    let ex = (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize;
    SendMessageW(lv, LVM_SETEXTENDEDLISTVIEWSTYLE, Some(WPARAM(ex as usize)), Some(LPARAM(ex)));
    _ = SetWindowSubclass(lv, Some(dark_list_proc), 2, 0); // dark column header, as in the panes
    for k in 0..3 {
        // with a text from the start: a column inserted without one keeps an empty header
        let mut c = LVCOLUMNW { mask: LVCF_WIDTH | LVCF_TEXT, cx: [230, 230, 170][k] * dpi / 96, pszText: PWSTR(w!(" ").as_ptr() as *mut u16), ..Default::default() };
        SendMessageW(lv, LVM_INSERTCOLUMNW, Some(WPARAM(k)), Some(LPARAM(&mut c as *mut _ as isize)));
    }
    child(h, w!("BUTTON"), w!(""), btn, WINDOW_EX_STYLE(0), ID_EXTOK, font);
    child(h, w!("EDIT"), w!(""), ES_AUTOHSCROLL as u32 | tab, WINDOW_EX_STYLE(0), ID_PNAME, font);
    for id in [ID_PSAVE, ID_PMENU, ID_UNDO, ID_GO, ID_CLOSE] {
        child(h, w!("BUTTON"), w!(""), btn, WINDOW_EX_STYLE(0), id, font);
    }
    // not in layout(): stays 0 × 0, and no tab stop; a file name's & in an outcome is no access key
    const SS_NOPREFIX: u32 = 0x80;
    let live = child(h, w!("STATIC"), w!(""), SS_NOPREFIX, WINDOW_EX_STYLE(0), ID_LIVE, HFONT::default());
    live_region(live, true);
    rename_theme();
    layout(h);
    fill_rules();
    load_editor();
    update_preview();
    let lbh = item(h, ID_RULES);
    // the counts at opening are not read out: the window and the rule list are, just then
    rn(|r| (r.focus, r.said) = (lbh, r.desc.clone()));
    _ = ShowWindow(h, SW_SHOW);
    _ = SetFocus(Some(lbh));
}

// Colours, theme parts and language-dependent texts; also after a theme or language switch (theme_chrome).
pub(crate) unsafe fn rename_theme() {
    let h = rn(|r| r.h);
    if h.0.is_null() {
        return;
    }
    let dark = DARK_ON.load(Ordering::Relaxed);
    let on = BOOL::from(dark);
    _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(20), &on as *const _ as _, 4);
    set_caption(h);
    let lv = item(h, ID_LIST);
    let lb = item(h, ID_RULES);
    let theme = if dark { w!("DarkMode_Explorer") } else { w!("Explorer") };
    _ = SetWindowTheme(lv, theme, PCWSTR::null());
    _ = SetWindowTheme(lb, theme, PCWSTR::null());
    let header = HWND(SendMessageW(lv, LVM_GETHEADER, None, None).0 as _);
    _ = SetWindowTheme(header, if dark { w!("DarkMode_ItemsView") } else { w!("ItemsView") }, PCWSTR::null());
    let (card, text) = (cref(pal().card).0 as isize, cref(pal().text).0 as isize);
    SendMessageW(lv, LVM_SETBKCOLOR, None, Some(LPARAM(card)));
    SendMessageW(lv, LVM_SETTEXTBKCOLOR, None, Some(LPARAM(card)));
    SendMessageW(lv, LVM_SETTEXTCOLOR, None, Some(LPARAM(text)));
    for (k, name) in [tr("Name", "이름"), tr("New name", "새 이름"), tr("Problem", "문제")].into_iter().enumerate() {
        let name = HSTRING::from(name);
        let c = LVCOLUMNW { mask: LVCF_TEXT, pszText: PWSTR(name.as_ptr() as *mut u16), ..Default::default() };
        SendMessageW(lv, LVM_SETCOLUMNW, Some(WPARAM(k)), Some(LPARAM(&c as *const _ as isize)));
    }
    let cue = HSTRING::from(tr("Preset name", "프리셋 이름"));
    SendMessageW(item(h, ID_PNAME), EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(cue.as_ptr() as isize)));
    let title = HSTRING::from(format!("{} - {}", tr("Batch rename", "일괄 이름 바꾸기"), short_name(&rn(|r| r.dirs.first().cloned().unwrap_or_default()))));
    _ = SetWindowTextW(h, &title);
    // what screen readers read, in the new language (not read out now); rows only if their text changed
    refresh_rows();
    refresh_names(h);
    name_summary(h, true);
    _ = RedrawWindow(Some(h), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
}

// The live region's annotation, on when made and off before it goes (as the shortcut list's). Failing only loses the reading.
unsafe fn live_region(h: HWND, on: bool) {
    if h.0.is_null() {
        return;
    }
    let Ok(acc) = CoCreateInstance::<_, IAccPropServices>(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER) else { return };
    let (obj, me) = (OBJID_CLIENT.0 as u32, CHILDID_SELF);
    _ = if on { acc.SetHwndProp(h, obj, me, LiveSetting_Property_GUID, &VARIANT::from(Polite.0)) } else { acc.ClearHwndProps(h, obj, me, &[LiveSetting_Property_GUID]) };
}

// Read out by itself, wherever the keyboard is. Never inside rn(): the reader may call straight back in.
unsafe fn say(h: HWND, t: &str) {
    let live = item(h, ID_LIVE);
    if t.is_empty() || live.0.is_null() {
        return;
    }
    _ = SetWindowTextW(live, &HSTRING::from(t));
    NotifyWinEvent(EVENT_OBJECT_LIVEREGIONCHANGED, live, OBJID_CLIENT.0, CHILDID_SELF as i32);
}

// Names for screen readers, from the rule picked and the language: the buttons' window text (button_name: the
// drawn ones would read as "button" alone), the check boxes with their state, the fields by their labels.
// After a rule, its mode or the language changes. Outside rn().
unsafe fn refresh_names(h: HWND) {
    let ko = ko_now();
    let (rule, ext) = rn(|r| (r.rules.get(r.cur).cloned(), r.ext));
    for id in [ID_ADD, ID_DEL, ID_RUP, ID_RDOWN, ID_ONOFF, ID_MODE, ID_PSAVE, ID_PMENU, ID_UNDO, ID_GO, ID_CLOSE] {
        let b = item(h, id);
        let t = button_name(id, rule.as_ref(), ko);
        if text_of(b) != t {
            _ = SetWindowTextW(b, &HSTRING::from(t)); // only when it changed: it repaints the button
        }
    }
    for id in [ID_FX, ID_FY, ID_EXTOK] {
        a11y_name(item(h, id), check_name(id, rule.as_ref(), ext, ko).as_deref());
    }
    let sp = rule.as_ref().map(|r| spec_in(r.kind, ko));
    for k in 0..4 {
        let label = sp.as_ref().map_or("", |s| s.fields[k]);
        a11y_name(item(h, ID_F0 + k as i32), (!label.is_empty()).then_some(label));
    }
    a11y_name(item(h, ID_PNAME), Some(lang(ko, "Preset name", "프리셋 이름")));
    let lb = item(h, ID_RULES);
    a11y_name(lb, Some(lang(ko, "Rules", "규칙 목록")));
    a11y_desc(lb, Some(lang(ko, "Space on/off · Ins add · Del remove · Alt+↑/↓ move", "Space 켜기/끄기 · Ins 추가 · Del 빼기 · Alt+↑/↓ 순서")));
    a11y_name(item(h, ID_LIST), Some(lang(ko, "Preview", "미리보기")));
}

// The counts line as the description of Rename and of the preview (Rename is off, and skipped by Tab, while
// there are problems or a batch runs; the preview never is). A new one is read out once typing stops
// (TIMER_SAY, restarted by each change); `settle` gives it without reading it out.
unsafe fn name_summary(h: HWND, settle: bool) {
    if h.0.is_null() {
        return;
    }
    let ko = ko_now();
    let (sum, fresh, quiet) = rn(|r| {
        let (n, changed, bad) = counts(r);
        // while the files are read (start_taken), that is why Rename is off: said instead of the counts
        let s = match r.reading {
            Some((done, total, want)) => taken_text(done, total, want, ko),
            None => sum_text(n, changed, bad, r.err.as_deref(), ko),
        };
        let fresh = r.desc != s;
        r.desc = s.clone();
        if settle {
            r.said = s.clone();
        }
        let quiet = r.said == s;
        (s, fresh, quiet)
    });
    if fresh {
        a11y_desc(item(h, ID_GO), Some(&sum));
        a11y_desc(item(h, ID_LIST), Some(&sum));
    }
    if !quiet {
        SetTimer(Some(h), TIMER_SAY, 400, None);
    }
}

// TIMER_SAY: rows typed into get their new text, then the counts, once, if they are still new (never while a
// batch runs: its start and outcome are read).
unsafe fn say_summary(h: HWND) {
    _ = KillTimer(Some(h), TIMER_SAY);
    refresh_rows();
    let t = rn(|r| {
        let new = r.running.is_none() && r.said != r.desc;
        new.then(|| {
            r.said = r.desc.clone();
            r.desc.clone()
        })
    });
    if let Some(t) = t {
        say(h, &t);
    }
}

// ---------- state -> controls ----------

unsafe fn fill_rules() {
    let ko = ko_now();
    let (h, rows, cur) = rn(|r| (r.h, r.rules.iter().enumerate().map(|(k, x)| rule_speech(k + 1, x, ko)).collect::<Vec<_>>(), r.cur));
    let lb = item(h, ID_RULES);
    SendMessageW(lb, LB_RESETCONTENT, None, None);
    for t in rows {
        let t = HSTRING::from(t);
        SendMessageW(lb, LB_ADDSTRING, None, Some(LPARAM(t.as_ptr() as isize)));
    }
    SendMessageW(lb, LB_SETCURSEL, Some(WPARAM(cur)), None);
}

// Row texts after rules changed in place (on/off, a field, a mode, the language): the ones that differ are put
// in again, the picked one still picked, so a reader on the list reads it anew. Same scroll position; none
// touched when nothing differs (a theme-only switch).
unsafe fn refresh_rows() {
    let ko = ko_now();
    let (h, cur, rows) = rn(|r| (r.h, r.cur, r.rules.iter().enumerate().map(|(k, x)| rule_speech(k + 1, x, ko)).collect::<Vec<_>>()));
    let lb = item(h, ID_RULES);
    if SendMessageW(lb, LB_GETCOUNT, None, None).0 != rows.len() as isize {
        fill_rules();
        return;
    }
    let stale: Vec<usize> = (0..rows.len())
        .filter(|&k| {
            let len = SendMessageW(lb, LB_GETTEXTLEN, Some(WPARAM(k)), None).0;
            if len < 0 {
                return true;
            }
            let mut buf = vec![0u16; len as usize + 1];
            let n = SendMessageW(lb, LB_GETTEXT, Some(WPARAM(k)), Some(LPARAM(buf.as_mut_ptr() as isize))).0.max(0) as usize;
            String::from_utf16_lossy(&buf[..n.min(len as usize)]) != rows[k]
        })
        .collect();
    if stale.is_empty() {
        return;
    }
    let top = SendMessageW(lb, LB_GETTOPINDEX, None, None).0.max(0) as usize;
    SendMessageW(lb, WM_SETREDRAW, Some(WPARAM(0)), None);
    for k in stale {
        SendMessageW(lb, LB_DELETESTRING, Some(WPARAM(k)), None);
        let t = HSTRING::from(rows[k].as_str());
        SendMessageW(lb, LB_INSERTSTRING, Some(WPARAM(k)), Some(LPARAM(t.as_ptr() as isize)));
    }
    SendMessageW(lb, LB_SETTOPINDEX, Some(WPARAM(top)), None);
    SendMessageW(lb, LB_SETCURSEL, Some(WPARAM(cur)), None);
    SendMessageW(lb, WM_SETREDRAW, Some(WPARAM(1)), None);
    _ = InvalidateRect(Some(lb), None, false);
}

// The fields of the current rule; the ones its kind doesn't use are hidden.
unsafe fn load_editor() {
    let (h, rule) = rn(|r| {
        r.loading = true;
        r.list_why = None;
        (r.h, r.rules.get(r.cur).cloned())
    });
    let sp = rule.as_ref().map(|r| spec(r.kind));
    for k in 0..4 {
        let e = item(h, ID_F0 + k as i32);
        let used = sp.as_ref().is_some_and(|s| !s.fields[k].is_empty());
        _ = SetWindowTextW(e, &HSTRING::from(rule.as_ref().filter(|_| used).map_or("", |r| r.f[k].as_str())));
        _ = ShowWindow(e, if used { SW_SHOW } else { SW_HIDE });
    }
    let show = |id: i32, on: bool| _ = ShowWindow(item(h, id), if on { SW_SHOW } else { SW_HIDE });
    show(ID_MODE, sp.as_ref().is_some_and(|s| !s.modes.is_empty()));
    show(ID_FX, sp.as_ref().is_some_and(|s| !s.flags[0].is_empty()));
    show(ID_FY, sp.as_ref().is_some_and(|s| !s.flags[1].is_empty()));
    place_x(h, &geo_now(h));
    let any = rule.is_some();
    for id in [ID_DEL, ID_RUP, ID_RDOWN, ID_ONOFF] {
        _ = EnableWindow(item(h, id), any);
    }
    rn(|r| r.loading = false);
    refresh_names(h);
    _ = RedrawWindow(Some(h), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
}

// New names and their checks for every item; the Rename button is only on when all of them are fine.
unsafe fn update_preview() {
    start_taken();
    let (h, n, go, undo) = rn(|r| {
        let srcs: Vec<Src> = r.items.iter().map(|(_, s)| s.clone()).collect();
        let ex = &r.existing;
        match new_names(&r.rules, r.ext, &srcs, &|i, name| ex.get(r.items[i].0).is_some_and(|set| set.contains(name))) {
            Ok(names) => {
                let moves: Vec<Move> = r.items.iter().zip(&names).map(|((d, s), n)| (*d, s.name.clone(), n.clone())).collect();
                let st = check(&moves, &|d, name| ex.get(d).is_some_and(|set| set.contains(name)), false);
                r.rows = names.into_iter().zip(st).collect();
                r.err = None;
            }
            Err(e) => {
                r.rows = r.items.iter().map(|(_, s)| (s.name.clone(), Status::Same)).collect();
                r.err = Some(e);
            }
        }
        let ok = r.err.is_none() && !r.rows.iter().any(|(_, s)| s.blocks()) && r.rows.iter().any(|(_, s)| *s == Status::Ok);
        // both stay off while a batch runs, whoever calls this, and while the files are read (start_taken: the
        // names wait for them; a file renamed meanwhile would lose its own)
        let idle = r.running.is_none() && r.reading.is_none();
        (r.h, r.rows.len(), ok && idle, undo_here(&r.undo, &r.dirs) && idle)
    });
    let lv = item(h, ID_LIST);
    SendMessageW(lv, LVM_SETITEMCOUNT, Some(WPARAM(n)), Some(LPARAM(2))); // LVSICF_NOSCROLL
    _ = InvalidateRect(Some(lv), None, false);
    _ = InvalidateRect(Some(item(h, ID_RULES)), None, false);
    _ = EnableWindow(item(h, ID_GO), go);
    _ = EnableWindow(item(h, ID_UNDO), undo);
    _ = InvalidateRect(Some(h), None, false); // summary line
    name_summary(h, false);
}

// ---------- dates taken, song info, real types: read on a worker thread, once per batch, only when a rule asks for them ----------
// One of them at a time, in Want's order (taken_msg's update_preview starts what is left).
// Not when the window opens: most batches have no use for them, and a NAS full of photos takes a while.
// Only reading, so no Busy: closing Grids doesn't wait for it, and closing the window stops it at the next file.

const WM_TAKEN: u32 = WM_APP + 69; // to the rename window: wParam = gen; lParam = files read so far, or -1 when over
static TAKEN_GEN: AtomicUsize = AtomicUsize::new(0); // up with every new batch (or none): a reading of another stops
static TAKEN: Mutex<Option<(usize, Vec<(usize, Found)>)>> = Mutex::new(None); // gen, (item, what was read of it)

#[derive(Clone, Copy, PartialEq)]
enum Want {
    Taken,
    Song,
    Real,
}

enum Found {
    Taken([u16; 6]),
    Song(Song),
    Real(&'static str),
}

// The window's files were replaced (or let go): what was read for the old ones is dropped, a reading stops.
fn new_batch(r: &mut Rn) {
    TAKEN_GEN.fetch_add(1, Ordering::SeqCst);
    (r.taken_read, r.reading) = ([false; 3], None);
}

// What the rules that are on need read: dates taken (a date rule with "Photos, videos: date taken" ticked), song info,
// real types; by Want.
fn wants_taken(rules: &[Rule]) -> [bool; 3] {
    [Kind::Date, Kind::Song, Kind::RealExt].map(|k| rules.iter().any(|r| r.on && r.kind == k && (k != Kind::Date || r.x)))
}

fn taken_text(done: usize, total: usize, want: Want, ko: bool) -> String {
    let (d, t) = (group_digits(done.min(total) as u64), group_digits(total as u64));
    let what = match want {
        Want::Taken => lang(ko, "Reading dates taken…", "찍은 날짜 읽는 중…"),
        Want::Song => lang(ko, "Reading song info…", "곡 정보 읽는 중…"),
        Want::Real => lang(ko, "Reading file types…", "파일 형식 읽는 중…"),
    };
    format!("{what} {d} / {t}")
}

// The number, artist and title Explorer's columns show (several artists: "A; B"). None: the file can't be asked.
unsafe fn song_info(path: &str) -> Option<Song> {
    let it: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
    let text = |key| it.GetString(key).map(|p| pwstr(p)).unwrap_or_default();
    Some(Song { track: it.GetUInt32(&PKEY_Music_TrackNumber).unwrap_or(0), artist: text(&PKEY_Music_Artist), title: text(&PKEY_Title) })
}

// What the file holds, as an extension: from its first bytes, and a ZIP's list of names. None: not sure, or not readable.
fn real_type(path: &str) -> Option<&'static str> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = Vec::new();
    f.by_ref().take(64).read_to_end(&mut head).ok()?;
    match real_kind(&head)? {
        "zip" => zip_kind(&zip_entries(&mut f)?),
        k => Some(k),
    }
}

// Over (also after a panic): the window always hears it and switches Rename back on.
struct TakenPost(isize, usize);

impl Drop for TakenPost {
    fn drop(&mut self) {
        unsafe {
            _ = PostMessageW(Some(HWND(self.0 as _)), WM_TAKEN, WPARAM(self.1), LPARAM(-1));
        }
    }
}

// The one place that decides (from update_preview, so a tick, a preset, a rule switched on again, a reopened
// window and a new batch all come here): a rule wants something read, and this batch's isn't yet.
// Only the files it is asked of (by extension, not folders); an online-only file is left out, as nothing is downloaded.
unsafe fn start_taken() {
    let job = rn(|r| {
        let wants = wants_taken(&r.rules);
        // unticked (or the rule off or gone) while reading: the reading stops, so Rename isn't held off for a
        // NAS full of photos nobody asks the dates of any more; ticking again reads afresh
        if let Some((_, _, want)) = r.reading.filter(|x| !wants[x.2 as usize]) {
            TAKEN_GEN.fetch_add(1, Ordering::SeqCst);
            (r.taken_read[want as usize], r.reading) = (false, None);
        }
        if r.reading.is_some() || r.running.is_some() || r.h.0.is_null() {
            return None;
        }
        for want in [Want::Taken, Want::Song, Want::Real] {
            if !wants[want as usize] || std::mem::replace(&mut r.taken_read[want as usize], true) {
                continue;
            }
            let dirs = &r.dirs;
            let files: Vec<(usize, String)> = r
                .items
                .iter()
                .enumerate()
                .filter(|(_, (_, s))| match want {
                    Want::Taken => !s.is_dir && shot_ext(&s.name),
                    Want::Song => is_music(s),
                    Want::Real => asks_real(s),
                })
                .filter_map(|(k, (d, s))| Some((k, join_path(dirs.get(*d)?, &s.name))))
                .collect();
            if !files.is_empty() {
                r.reading = Some((0, files.len(), want));
                return Some((r.h.0 as isize, TAKEN_GEN.load(Ordering::SeqCst), files, want));
            }
        }
        None
    });
    let Some((hw, gen, files, want)) = job else { return };
    let spawned = std::thread::Builder::new().spawn(move || {
        let _post = TakenPost(hw, gen);
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let mut got = Vec::new();
        for (n, (k, path)) in files.iter().enumerate() {
            if TAKEN_GEN.load(Ordering::SeqCst) != gen {
                break; // the window closed or took other files
            }
            let here = std::fs::metadata(path).is_ok_and(|m| !m.is_dir() && !held_cloud_only(m.file_attributes()));
            let read = || match want {
                Want::Taken => date_taken(path).map(Found::Taken),
                Want::Song => song_info(path).map(Found::Song),
                Want::Real => real_type(path).map(Found::Real),
            };
            if let Some(x) = here.then(read).flatten() {
                got.push((*k, x));
            }
            if n % 16 == 15 {
                _ = PostMessageW(Some(HWND(hw as _)), WM_TAKEN, WPARAM(gen), LPARAM(n as isize + 1));
            }
        }
        if TAKEN_GEN.load(Ordering::SeqCst) == gen {
            *TAKEN.lock().unwrap_or_else(|e| e.into_inner()) = Some((gen, got));
        }
        if com {
            CoUninitialize();
        }
    });
    if spawned.is_err() {
        rn(|r| r.reading = None); // no thread: the dates modified stand in, the other rules leave the names
    }
}

// WM_TAKEN: progress, or what was read for this batch (by item, which a rename meanwhile can't reorder).
unsafe fn taken_msg(h: HWND, gen: usize, l: isize) {
    if gen != TAKEN_GEN.load(Ordering::SeqCst) {
        return; // another batch's, or the window's before it closed
    }
    if l >= 0 {
        rn(|r| {
            if let Some(p) = r.reading.as_mut() {
                p.0 = l as usize;
            }
        });
        _ = InvalidateRect(Some(h), None, false);
        return;
    }
    let got = match TAKEN.lock().unwrap_or_else(|e| e.into_inner()).take() {
        Some((g, v)) if g == gen => v,
        _ => Vec::new(),
    };
    rn(|r| {
        for (k, x) in got {
            if let Some((_, s)) = r.items.get_mut(k) {
                match x {
                    Found::Taken(d) => s.taken = Some(d),
                    Found::Song(x) => s.song = Some(x),
                    Found::Real(x) => s.real = Some(x),
                }
            }
        }
        r.reading = None;
    });
    update_preview();
}

fn counts(r: &Rn) -> (usize, usize, usize) {
    let changed = r.rows.iter().filter(|(_, s)| *s == Status::Ok).count();
    let bad = r.rows.iter().filter(|(_, s)| s.blocks()).count();
    (r.rows.len(), changed, bad)
}

// ---------- painting ----------

unsafe fn paint(h: HWND) {
    let g = geo_now(h);
    let (font, small) = app(|a| (a.font, a.small_font));
    let (rule, (n, changed, bad), err, note) = rn(|r| (r.rules.get(r.cur).cloned(), counts(r), r.err.clone(), r.note.clone()));
    let run = rn(|r| r.running.as_ref().map(|x| (x.undo, x.prog.done.load(Ordering::Relaxed), x.prog.total.load(Ordering::Relaxed))));
    let reading = rn(|r| r.reading);
    let ko = KO.load(Ordering::Relaxed);
    // a song or real-type rule's counts only once the files are read: before, every file would count as one without
    let taken_read = rn(|r| r.taken_read);
    let read = |want: Want| taken_read[want as usize] && !reading.is_some_and(|x| x.2 == want);
    let live = |k: Kind| matches!(k, Kind::List | Kind::Subs) || (k == Kind::Song && read(Want::Song)) || (k == Kind::RealExt && read(Want::Real));
    let live_hint = rn(|r| r.rules.get(r.cur).filter(|x| live(x.kind)).map(|x| {
        let srcs: Vec<Src> = r.items.iter().map(|(_, s)| s.clone()).collect();
        if x.kind == Kind::Subs {
            return subs_hint(&srcs, ko);
        }
        if x.kind == Kind::Song {
            return song_hint(x.mode, &srcs, ko);
        }
        if x.kind == Kind::RealExt {
            return real_hint(&srcs, ko);
        }
        let hint = list_hint(&x.f[0], &srcs, ko);
        match &r.list_why {
            Some(why) => format!("{why} — {hint}"),
            None => hint,
        }
    }));
    buffered(h, |dc, rc| {
        fill(dc, rc, pal().card);
        let titles = [tr("Rules, applied in order", "규칙 (위에서부터 차례로)"), "", tr("Preview", "미리보기")];
        let edit_title = rule.as_ref().map_or(String::new(), |r| kind_name(r.kind).to_string());
        for (k, t) in titles.iter().enumerate() {
            text(dc, g.titles[k], if k == 1 { edit_title.as_str() } else { *t }, small, pal().sub, DT_LEFT);
        }
        let sum = match (run, reading) {
            (Some((undo, done, total)), _) => progress_text(undo, done, total, ko),
            (None, Some((done, total, want))) => taken_text(done, total, want, ko),
            (None, None) => sum_text(n, changed, bad, err.as_deref(), ko),
        };
        let warn = run.is_none() && reading.is_none() && (err.is_some() || bad > 0);
        text(dc, g.summary, &sum, small, if warn { red() } else { pal().sub }, DT_RIGHT);
        for r in g.lists {
            frame(dc, r, 1, pal().line);
        }
        if let Some(rule) = &rule {
            let sp = spec(rule.kind);
            for k in 0..4 {
                if !sp.fields[k].is_empty() {
                    text(dc, g.labels[k], sp.fields[k], font, pal().sub, DT_LEFT);
                    fill(dc, g.fields[k], pal().pill);
                }
            }
            if !sp.modes.is_empty() {
                text(dc, g.labels[4], sp.mode, font, pal().sub, DT_LEFT);
            }
            wrap_text(dc, g.hint, live_hint.as_deref().unwrap_or(sp.hint), small, pal().sub, false);
        }
        fill(dc, g.pname, pal().pill);
        text(dc, g.note, &note, font, pal().text, DT_LEFT);
    });
}

// Warning ink: the red that reads on the backdrop (also on a black or white contrast theme, where DARK_ON
// stays false); the text colour when neither red reaches 4.5:1.
fn red() -> u32 {
    red_on(&pal())
}

fn red_on(p: &Palette) -> u32 {
    let worst = |c: u32| contrast(c, p.bg).min(contrast(c, p.card));
    let c = if worst(0xC0392B) >= worst(0xF08080) { 0xC0392B } else { 0xF08080 };
    if worst(c) >= 4.5 { c } else { p.text }
}

// A problem row's ink on its own ground: the text colour where the red reads under 4.5:1 (a selected row).
fn problem_ink(p: &Palette, ground: u32) -> u32 {
    let c = red_on(p);
    if contrast(c, ground) >= 4.5 { c } else { p.text }
}

// The selection colour changed by itself (paint_accent): the preview and the rule list show it.
pub(crate) unsafe fn rename_repaint() {
    let h = rn(|r| r.h);
    if !h.0.is_null() {
        _ = RedrawWindow(Some(h), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
    }
}

fn row_ink(st: Option<Status>) -> u32 {
    match st {
        Some(s) if s.blocks() => red(),
        Some(Status::Same) => pal().sub,
        _ => pal().text,
    }
}

// A preview row's ground. The keyboard is mostly in a rule's field, so a selected row is quiet until the list has it.
fn row_ground(accent: u32, p: &Palette, dark: bool, sel: bool, keys: bool, hot: bool) -> u32 {
    match (sel, keys) {
        (true, true) => sel_tint(accent, p.card, p.text, dark),
        (true, false) => sel_tint(quiet_accent(accent, p.card), p.card, p.text, dark),
        _ if hot => hover_tint(accent, p.card, p.text, dark),
        _ => p.card,
    }
}

// The shell's icon for a name's type, asked once per type. By the last dot, as the shell does: ".gitignore" is a type of
// its own there. Outside rn(): the shell may send messages back.
unsafe fn row_icon(name: &str, is_dir: bool) -> i32 {
    let key = (name.rfind('.').filter(|_| !is_dir).map(|k| name[k..].to_lowercase()).unwrap_or_default(), is_dir);
    if let Some(icon) = rn(|r| r.icons.get(&key).copied()) {
        return icon;
    }
    let icon = type_icon(name, is_dir);
    rn(|r| r.icons.insert(key, icon));
    icon
}

// A name cell split: its icon's square (None: the column is too narrow for it) and the name's part (left >= right: no room).
fn name_cells(r: RECT, dpi: i32) -> (Option<RECT>, RECT) {
    let s = |v: i32| v * dpi / 96;
    let side = s(16).min(r.bottom - r.top);
    let top = r.top + (r.bottom - r.top - side) / 2;
    let icon = RECT { left: r.left, top, right: r.left + side, bottom: top + side };
    ((icon.right <= r.right).then_some(icon), RECT { left: icon.right + s(6), ..r })
}

// Does the file become another type? Not for a folder, nor for .JPG -> .jpg.
fn type_changes(old: &str, new: &str, is_dir: bool) -> bool {
    split_ext(old, is_dir).1.to_lowercase() != split_ext(new, is_dir).1.to_lowercase()
}

// The preview's custom draw (not in high contrast): the row's ground, then both names drawn here (the current one after
// its type's icon, the new one after its own where the type changes), the letters that go or come on chips; the Problem
// column by the list, in the row's colours. Returns the CDRF_ answer.
unsafe fn draw_row(cd: &mut NMLVCUSTOMDRAW) -> u32 {
    let stage = cd.nmcd.dwDrawStage.0;
    let cell = stage == CDDS_ITEMPREPAINT.0 | CDDS_SUBITEM.0;
    if !cell && stage != CDDS_ITEMPREPAINT.0 && stage != CDDS_ITEMPOSTPAINT.0 {
        return 0;
    }
    let (lv, k, dc) = (cd.nmcd.hdr.hwndFrom, cd.nmcd.dwItemSpec, cd.nmcd.hdc);
    // copied out first: the list may ask for a row's text (rn() again) while it answers the messages below
    let Some((old, new, st, is_dir, ext)) = rn(|r| r.items.get(k).zip(r.rows.get(k)).map(|((_, s), (n, st))| (s.name.clone(), n.clone(), *st, s.is_dir, r.ext || wants_taken(&r.rules)[Want::Real as usize]))) else {
        return 0;
    };
    let (p, dark) = (pal(), DARK_ON.load(Ordering::Relaxed));
    let accent = cur_accent().unwrap_or(p.accents[0].1);
    let mask = LVIS_SELECTED.0 | LVIS_FOCUSED.0;
    let state = SendMessageW(lv, LVM_GETITEMSTATE, Some(WPARAM(k)), Some(LPARAM(mask as isize))).0 as u32;
    let keys = GetFocus() == lv;
    let ground = row_ground(accent, &p, dark, state & LVIS_SELECTED.0 != 0, keys, list_hot(cd));
    let outline = keys && state & LVIS_FOCUSED.0 != 0;
    let mut row = RECT { left: LVIR_BOUNDS as i32, ..Default::default() };
    SendMessageW(lv, LVM_GETITEMRECT, Some(WPARAM(k)), Some(LPARAM(&mut row as *mut _ as isize)));
    let dpi = GetDpiForWindow(lv) as i32;
    if stage == CDDS_ITEMPOSTPAINT.0 {
        if outline {
            frame(dc, row, (dpi / 96).max(1), accent);
        }
        return 0;
    }
    // the theme would draw its own selection, hover and focus over it
    cd.nmcd.uItemState = NMCUSTOMDRAW_DRAW_STATE_FLAGS(cd.nmcd.uItemState.0 & !(CDIS_SELECTED.0 | CDIS_HOT.0 | CDIS_FOCUS.0));
    let ink = if st.blocks() { problem_ink(&p, ground) } else { row_ink(Some(st)) };
    (cd.clrText, cd.clrTextBk) = (cref(ink), cref(ground));
    if !cell {
        fill(dc, row, ground);
        return CDRF_NOTIFYSUBITEMDRAW | if outline { CDRF_NOTIFYPOSTPAINT } else { 0 };
    }
    let col = cd.iSubItem;
    if col > 1 {
        return CDRF_NEWFONT;
    }
    let mut rc = RECT { left: LVIR_LABEL as i32, top: col, ..Default::default() };
    if SendMessageW(lv, LVM_GETSUBITEMRECT, Some(WPARAM(k)), Some(LPARAM(&mut rc as *mut _ as isize))).0 == 0 {
        return CDRF_NEWFONT;
    }
    if col == 0 {
        rc.left = row.left; // the label starts further in than the column, and than its header's text
    }
    let pad = 7 * dpi / 96; // as draw_header_item
    let r = RECT { left: rc.left + pad, right: rc.right - pad, ..rc };
    // compared and drawn with a Mac's split-up letters joined, as the rules see them: only what reads differently is marked
    let join = |s: String| if st == Status::Ok { composed(&s).unwrap_or(s) } else { s };
    let (old, new) = (join(old), join(new));
    let (gone, come) = if st == Status::Ok { name_diff(&old, &new) } else { Default::default() };
    let with_icon = col == 0 || st == Status::Ok && type_changes(&old, &new, is_dir);
    let (name, spans, hue) = if col == 0 { (old, gone, red()) } else { (new, come, accent) };
    let font = HFONT(SendMessageW(lv, WM_GETFONT, None, None).0 as _);
    // the new names all start at one line: with "Include extension" or a real-type rule on, a row whose type stays keeps the slot empty
    let (slot, r) = if col == 0 || ext { name_cells(r, dpi) } else { (None, r) };
    if let Some(slot) = slot.filter(|_| with_icon) {
        let icon = row_icon(&name, is_dir);
        if icon >= 0 {
            if let Some(l) = small_ilist() {
                shell_icon(dc, &l, icon, slot);
            }
        }
    }
    draw_name(dc, r, &name, font, ink, ground, diff_chip(hue, ground, p.text, dark), &spans, dpi);
    CDRF_SKIPDEFAULT
}

// One name on its row's ground: `spans` of it on chips (fill, outline), then all of it in one go, so no letter moves.
unsafe fn draw_name(dc: HDC, r: RECT, s: &str, font: HFONT, ink: u32, ground: u32, (chip, ring): (u32, Option<u32>), spans: &[Range<usize>], dpi: i32) {
    if r.left >= r.right {
        return;
    }
    if !spans.is_empty() {
        // drawn once to learn where it is cut short, and painted over: a change past that is marked under the dots
        let shown = text_shown(dc, r, s, font, ink, DT_LEFT);
        fill(dc, r, ground);
        let cut = if shown == s { s.len() } else { shown.strip_suffix("...").map_or(0, str::len) };
        let w = |t: &str| if t.is_empty() { 0 } else { text_w(dc, t, font) }; // never an empty text to GDI
        let x = |at: usize, past: &str| r.left + if at <= cut { w(&s[..at]) } else { w(past) };
        let (gap, radius) = ((dpi / 96).max(1), 3 * dpi / 96);
        for sp in spans {
            let c = RECT { left: x(sp.start, &shown[..cut]), top: r.top + gap, right: x(sp.end, &shown).min(r.right), bottom: r.bottom - gap };
            if c.left >= c.right {
                continue;
            }
            round_fill(dc, c, radius, chip, ground);
            if let Some(ring) = ring {
                round_ring(dc, c, gap, radius, ring, ground, chip);
            }
        }
    }
    text(dc, r, s, font, ink, DT_LEFT);
}

unsafe fn draw_item(d: &DRAWITEMSTRUCT) {
    let (dc, rc, id) = (d.hDC, d.rcItem, d.CtlID as i32);
    let (dpi, font, icon_font, hover, accent) = app(|a| (a.dpi, a.font, a.icon_font, a.hover, a.s.accent_now()));
    let s = |v: i32| v * dpi / 96;
    let focus = d.itemState.0 & ODS_FOCUS.0 != 0;
    if d.CtlType == ODT_LISTBOX {
        let Some((r, num)) = rn(|x| x.rules.get(d.itemID as usize).map(|r| (r.clone(), d.itemID as usize + 1))) else {
            return fill(dc, rc, pal().card);
        };
        let sel = d.itemState.0 & ODS_SELECTED.0 != 0;
        let bg = if sel { accent } else { pal().card };
        let ink = if sel { on_color(accent) } else if r.on { pal().text } else { pal().sub };
        fill(dc, rc, bg);
        let check = RECT { left: rc.left + s(6), right: rc.left + s(26), ..rc };
        text(dc, check, if r.on { "\u{E73A}" } else { "\u{E739}" }, icon_font, ink, DT_CENTER);
        text(dc, RECT { left: check.right + s(6), right: rc.right - s(6), ..rc }, &format!("{num}. {}", summary(&r)), font, ink, DT_LEFT);
        if focus && GetFocus() == d.hwndItem {
            frame(dc, rc, s(1).max(1), ink);
        }
        return;
    }
    let off = d.itemState.0 & ODS_DISABLED.0 != 0;
    let pressed = d.itemState.0 & ODS_SELECTED.0 != 0;
    let hot = hover == d.hwndItem && !off;
    let (rule, ext) = rn(|r| (r.rules.get(r.cur).cloned(), r.ext));
    let ko = ko_now();
    // check boxes: glyph + label on the ground
    if let Some((on, label)) = check_state(id, rule.as_ref(), ext, ko) {
        fill(dc, rc, if hot { blend(pal().card, pal().text, 0.06) } else { pal().card });
        let gl = RECT { left: rc.left + s(4), right: rc.left + s(24), ..rc };
        text(dc, gl, if on { "\u{E73A}" } else { "\u{E739}" }, icon_font, if on { pal().text } else { pal().sub }, DT_CENTER);
        text(dc, RECT { left: gl.right + s(6), ..rc }, label, font, pal().text, DT_LEFT);
        if focus {
            frame(dc, rc, 1, pal().sub);
        }
        return;
    }
    let primary = id == ID_GO && !off;
    let base = if primary { accent } else { pal().pill };
    let ink = if off { blend(base, pal().sub, 0.6) } else if primary { on_color(accent) } else { pal().text };
    fill(dc, rc, base);
    if pressed || hot {
        fill(dc, rc, blend(base, ink, press_tint(primary, pressed)));
    }
    frame(dc, rc, 1, if focus { if primary { ink } else { accent } } else { pal().line });
    if focus {
        frame(dc, RECT { left: rc.left + 1, top: rc.top + 1, right: rc.right - 1, bottom: rc.bottom - 1 }, 1, if primary { ink } else { accent });
    }
    let (label, icon) = button_label(id, rule.as_ref(), ko);
    let align = if id == ID_MODE { DT_LEFT } else { DT_CENTER };
    let r = if id == ID_MODE { RECT { left: rc.left + s(8), ..rc } } else { rc };
    text(dc, r, &label, if icon { icon_font } else { font }, ink, align);
}

// ---------- actions ----------

unsafe fn changed(f: impl FnOnce(&mut Rn)) {
    rn(f);
    refresh_rows();
    update_preview();
}

// A field typed in: the row text waits until typing stops (TIMER_SAY, restarted by each key), not per letter.
unsafe fn typed(h: HWND, f: impl FnOnce(&mut Rn)) {
    rn(f);
    update_preview();
    SetTimer(Some(h), TIMER_SAY, 400, None);
}

unsafe fn pick(h: HWND, id: i32, items: &[(usize, String, bool)]) -> usize {
    let Ok(menu) = CreatePopupMenu() else { return 0 };
    for (k, t, on) in items {
        _ = AppendMenuW(menu, if *on { MF_STRING | MF_CHECKED } else { MF_STRING }, *k, &HSTRING::from(t.as_str()));
    }
    let mut rc = RECT::default();
    _ = GetWindowRect(item(h, id), &mut rc);
    let k = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD, rc.left, rc.bottom, None, h, None).0 as usize;
    _ = DestroyMenu(menu);
    k
}

unsafe fn add_rule(h: HWND) {
    // the example after a tab: the menu's right-hand column
    let text = |kd| {
        let (from, to) = kind_example_in(kd, ko_now());
        format!("{}\t{from} → {to}", kind_name(kd))
    };
    let kinds: Vec<(usize, String, bool)> = KINDS.iter().enumerate().map(|(k, &kd)| (MENU_ADD + k, text(kd), false)).collect();
    let k = pick(h, ID_ADD, &kinds);
    if !(MENU_ADD..MENU_ADD + KINDS.len()).contains(&k) {
        return;
    }
    let kind = KINDS[k - MENU_ADD];
    // a list copied just before: in the rule at once (only what reads as names, never an address or a sentence)
    // (no text, or text that isn't a list: the usual hint; files or too long a list: why it was left out)
    let (names, why) = match (kind == Kind::List).then(|| clip_names(h)) {
        Some(Ok(t)) => (looks_like_list(&t).then(|| list_field(&t)), None),
        Some(Err(why)) => (None, why),
        None => (None, None),
    };
    rn(|r| {
        let at = (r.cur + 1).min(r.rules.len());
        let mut rule = Rule::new(kind);
        rule.f[0] = names.unwrap_or_default();
        r.rules.insert(at, rule);
        r.cur = at;
    });
    fill_rules();
    load_editor();
    if let Some(why) = why {
        list_why(h, why);
    }
    update_preview();
    let first = item(h, ID_F0);
    _ = SetFocus(Some(if IsWindowVisible(first).as_bool() { first } else { item(h, ID_RULES) }));
}

// The clipboard's text, up to 10,000 names (a table's header line not counted); else why not, for the hint line
// (None: no text there, or kept out of clipboard monitors by a password manager).
unsafe fn clip_names(h: HWND) -> std::result::Result<String, Option<String>> {
    use crate::paste::ClipList;
    match crate::paste::clip_list(h) {
        Ok(Some(ClipList::Text(t))) if list_count(&t) <= SEND_MAX as usize => Ok(t),
        Ok(Some(ClipList::Text(_))) => Err(Some(tr("The copied list is over 10,000 lines", "복사한 목록이 1만 줄을 넘음").into())),
        Ok(Some(ClipList::Files(_))) => Err(Some(
            tr("Files are copied, not their names: copy the names as text (⇄ Copy the file list as a table)", "복사한 것이 이름 글이 아니라 파일임: 이름을 글로 복사 (⇄ 파일 목록을 표로 복사)").into(),
        )),
        Ok(None) => Err(None),
        Err(_) => Err(Some(tr("The clipboard is in use by another program", "다른 프로그램이 클립보드를 쓰는 중").into())),
    }
}

// Why a list was not put in (shown on the hint line until the field or the rule changes).
unsafe fn list_why(h: HWND, why: String) {
    rn(|r| r.list_why = Some(why));
    _ = InvalidateRect(Some(h), None, false);
}

// A list rule's names were for the files they were matched to: gone when other files come or the batch is done,
// so they never land on the next ones.
fn clear_lists(r: &mut Rn) {
    for x in r.rules.iter_mut().filter(|x| x.kind == Kind::List) {
        x.f[0].clear();
    }
}

// The name list field (subclassed): text pasted there by any means (Ctrl+V, Shift+Insert, the context menu) keeps
// its lines, as " | " between them, where a one-line field would keep only the first. A list replaces the field.
// Other rules' fields paste as usual.
unsafe extern "system" fn list_paste_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    if msg == WM_PASTE && rn(|r| r.rules.get(r.cur).is_some_and(|x| x.kind == Kind::List)) {
        let parent = GetParent(h).unwrap_or_default();
        let t = match clip_names(parent) {
            Ok(t) => t,
            Err(why) => {
                _ = MessageBeep(MB_ICONWARNING);
                list_why(parent, why.unwrap_or_else(|| tr("No text on the clipboard", "클립보드에 글이 없음").into()));
                return LRESULT(0);
            }
        };
        let v = HSTRING::from(list_field(&t));
        if list_lines(&t).len() > 1 {
            _ = SetWindowTextW(h, &v);
            SendMessageW(h, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(0)));
        } else {
            SendMessageW(h, EM_REPLACESEL, Some(WPARAM(1)), Some(LPARAM(v.as_ptr() as isize)));
        }
        return LRESULT(0);
    }
    DefSubclassProc(h, msg, wp, lp)
}

unsafe fn edit_rules(f: impl FnOnce(&mut Rn)) {
    rn(|r| {
        f(r);
        r.cur = r.cur.min(r.rules.len().saturating_sub(1));
    });
    fill_rules();
    load_editor();
    update_preview();
}

unsafe fn move_rule(d: isize) {
    edit_rules(|r| {
        let to = r.cur as isize + d;
        if to >= 0 && (to as usize) < r.rules.len() {
            r.rules.swap(r.cur, to as usize);
            r.cur = to as usize;
        }
    });
}

unsafe fn pick_mode(h: HWND) {
    let Some(rule) = rn(|r| r.rules.get(r.cur).cloned()) else { return };
    let modes: Vec<(usize, String, bool)> = spec(rule.kind).modes.iter().enumerate().map(|(k, m)| (MENU_MODE + k, m.to_string(), k == rule.mode as usize)).collect();
    let k = pick(h, ID_MODE, &modes);
    if (MENU_MODE..MENU_MODE + modes.len()).contains(&k) {
        changed(|r| r.rules[r.cur].mode = (k - MENU_MODE) as u8);
        refresh_names(h); // the mode button's name says the new pick
        _ = InvalidateRect(Some(item(h, ID_MODE)), None, false);
    }
}

// Opening a file for delete access is what a rename needs too: a file another program holds without
// sharing it fails here, before anything has moved.
unsafe fn in_use(path: &str) -> Option<String> {
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    match CreateFileW(&HSTRING::from(path), DELETE.0, share, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None) {
        Ok(f) => {
            _ = CloseHandle(f);
            None
        }
        Err(e) => Some(e.message()),
    }
}

fn join_path(dir: &str, name: &str) -> String {
    Path::new(dir).join(name).to_string_lossy().into_owned()
}

/// join_path for the file system calls themselves: with the \\?\ prefix, so a name Win32 would otherwise trim (a
/// trailing dot or space, made on a share or by WSL) is that file, not the one without the dot.
pub(crate) fn api_path(dir: &str, name: &str) -> String {
    let full = join_path(dir, name);
    if full.starts_with(r"\\?\") || full.starts_with(r"\\.\") {
        full
    } else if let Some(unc) = full.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{unc}")
    } else if full.get(1..3) == Some(r":\") {
        format!(r"\\?\{full}")
    } else {
        full
    }
}

// One rename in a folder, never over another file.
unsafe fn move_in(dir: &str, from: &str, to: &str) -> std::result::Result<(), String> {
    MoveFileExW(&HSTRING::from(api_path(dir, from)), &HSTRING::from(api_path(dir, to)), MOVE_FILE_FLAGS(0)).map_err(|e| e.message())
}

// The steps in order; if one fails, the ones done are moved back (newest first), so a batch is all or nothing.
// A move back that fails is tried once more a moment later (a file held for an instant). With a journal it then
// stops there: Err's count is the steps still done, whose temporary names Grids tidies later (recover).
// Without one the rest are still moved back: Err's count is the files left under their new or temporary name.
unsafe fn run_steps(dirs: &[String], steps: &[Move], journal: bool, done: &AtomicUsize) -> std::result::Result<(), (String, String, usize)> {
    run_steps_with(steps, journal, &mut |(d, from, to), back| {
        if !back {
            done.fetch_add(1, Ordering::Relaxed);
            return move_in(&dirs[*d], from, to);
        }
        move_in(&dirs[*d], to, from).or_else(|_| {
            std::thread::sleep(Duration::from_millis(300));
            move_in(&dirs[*d], to, from)
        })
    })
}

// Items in deeper folders first, the order kept otherwise: a folder picked together with what is in it (search
// results) is renamed after them, so each step's folder is still where `dirs` says.
fn deepest_first(dirs: &[String], moves: &mut [Move]) {
    let depth: Vec<usize> = dirs.iter().map(|d| Path::new(d).components().count()).collect();
    moves.sort_by_key(|m| std::cmp::Reverse(depth[m.0]));
}

// Where the folders in `list` are once `moves` (of a batch in `dirs`) are done: one that was renamed, or is inside
// one that was, takes the new name. All paths are the ones from before the batch, so a swap comes out right too.
fn dirs_after(list: &[String], dirs: &[String], moves: &[Move]) -> Vec<String> {
    let to: HashMap<String, &str> = moves.iter().map(|(d, old, new)| (join_path(&dirs[*d], old).to_lowercase(), new.as_str())).collect();
    let after = |p: &String| {
        let mut cur = p.clone();
        // the folder itself, then the ones around it: `cur` still starts with each one's old path when its turn comes
        for a in Path::new(p).ancestors() {
            let old = a.to_string_lossy();
            if let (Some(new), Some(up)) = (to.get(&old.to_lowercase()), a.parent()) {
                cur = remap_dir(&cur, &old, &join_path(&up.to_string_lossy(), new)).unwrap_or(cur);
            }
        }
        cur
    };
    list.iter().map(after).collect()
}

// The window's items after a batch in `dirs`: each looked up once, by the folder (`was`) and name it had when the
// batch started; then every path is made again, as only the folder around an item may have been renamed (`now`).
fn follow_items(items: &mut [(usize, Src)], was: &[String], now: &[String], dirs: &[String], moves: &[Move]) {
    let to: HashMap<(&str, &str), &str> = moves.iter().map(|(d, from, new)| ((dirs[*d].as_str(), from.as_str()), new.as_str())).collect();
    for (d, s) in items {
        let (Some(was), Some(now)) = (was.get(*d), now.get(*d)) else { continue };
        if let Some(new) = to.get(&(was.as_str(), s.name.as_str())).map(|n| n.to_string()) {
            s.name = new;
        }
        s.path = join_path(now, &s.name);
    }
}

// Lets the panes show the new names now rather than when the folder watcher gets to it.
unsafe fn notify(dirs: &[String], moves: &[Move], items: &[(usize, Src)]) {
    // by path: an undo's folders are numbered apart from the window's
    let folders: HashSet<String> = items.iter().filter(|(_, s)| s.is_dir).map(|(_, s)| s.path.to_lowercase()).collect();
    for (d, old, new) in moves {
        let from = join_path(&dirs[*d], old);
        let dir = folders.contains(&from.to_lowercase());
        let (a, b) = (HSTRING::from(from), HSTRING::from(join_path(&dirs[*d], new)));
        SHChangeNotify(if dir { SHCNE_RENAMEFOLDER } else { SHCNE_RENAMEITEM }, SHCNF_PATHW, Some(a.as_ptr() as _), Some(b.as_ptr() as _));
    }
}

fn nonce() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() % 1_000_000_000).unwrap_or(0)
}

// Up to 20 names, then a count.
fn listing(head: &str, lines: &[String]) -> String {
    let mut t = format!("{head}\n");
    for l in lines.iter().take(20) {
        t += &format!("\n{l}");
    }
    if lines.len() > 20 {
        t += &format!("\n… +{}", lines.len() - 20);
    }
    t
}

// The outcome is read out; the counts that changed with it are not read again after it.
unsafe fn report(h: HWND, note: String, details: Option<String>) {
    rn(|r| r.note = note.clone());
    update_preview();
    rn(|r| r.said = r.desc.clone());
    say(h, &note);
    if let Some(t) = details {
        MessageBoxW(Some(h), &HSTRING::from(t), &HSTRING::from(tr("Batch rename", "일괄 이름 바꾸기")), MB_OK | MB_ICONWARNING);
    }
}

unsafe fn do_rename(h: HWND) {
    update_preview();
    let ready = rn(|r| r.err.is_none() && !r.rows.iter().any(|(_, s)| s.blocks()) && r.reading.is_none());
    let (dirs, mut moves) = rn(|r| {
        let m: Vec<Move> = r.items.iter().zip(&r.rows).filter(|(_, (_, s))| *s == Status::Ok).map(|((d, s), (n, _))| (*d, s.name.clone(), n.clone())).collect();
        (r.dirs.clone(), m)
    });
    if !ready || moves.is_empty() {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let nonce = nonce();
    deepest_first(&dirs, &mut moves);
    let steps = plan(&moves, &tmp_name(nonce));
    let total = moves.len() + steps.len(); // the in-use checks, then the steps
    start(h, Job::Rename { dirs, moves, steps, nonce }, total, Vec::new());
}

// Last batch back to the old names (what is skipped and why: run_job).
unsafe fn do_undo(h: HWND) {
    // not while dates taken or song info are read (a file renamed meanwhile would lose its own), nor from a window opened
    // on other folders (the batch's files aren't the ones shown); the list stays for when it is opened there again
    let undo = rn(|r| if r.reading.is_some() || !undo_here(&r.undo, &r.dirs) { Vec::new() } else { std::mem::take(&mut r.undo) });
    if undo.is_empty() {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    start(h, Job::Undo(undo.clone()), undo.len(), undo);
}

// One undo entry: folder, old name, new name, the file's creation time right after the batch (0: not known).
type Undone = (String, String, String, u64);

// Undo only puts back a batch made in this window's folders.
fn undo_here(undo: &[Undone], dirs: &[String]) -> bool {
    !undo.is_empty() && undo.iter().all(|(d, ..)| dirs.iter().any(|x| same_dir(x, d)))
}

// An item's creation time, None when it isn't there. The batch records it and undo reads it the same way.
fn created(dir: &str, name: &str) -> Option<u64> {
    std::fs::symlink_metadata(api_path(dir, name)).ok().map(|m| m.creation_time())
}

// Still the file the batch renamed: a file deleted and made again under that name since has another creation time.
// A time not known (0) is not held against it.
fn same_file(then: u64, now: u64) -> bool {
    then == 0 || now == 0 || then == now
}

// ---------- a batch runs on a worker thread: thousands of files on a share or a slow USB stick don't freeze Grids ----------
// Like the copies (Busy, keep_job): the status line says files are moving, and closing Grids or a restart waits for
// the batch, so it is never cut off half-way with ~grids-rename-….tmp names left behind.

const WM_RENAMED: u32 = WM_APP + 55; // to the rename window: run wParam is over, its outcome is in DONE
const TIMER_RUN: usize = 1; // the progress line, every 100 ms
const TIMER_SAY: usize = 2; // typed rows refreshed and the counts read out, 400 ms after the last change

#[derive(Default)]
struct Prog {
    done: AtomicUsize,
    total: AtomicUsize, // checks + steps; an undo adds its share once it knows what it can put back
}

struct Run {
    id: usize,
    undo: bool,
    prog: Arc<Prog>,
    back: Vec<Undone>, // an undo's list: r.undo again when nothing was put back
}

enum Job {
    Rename { dirs: Vec<String>, moves: Vec<Move>, steps: Vec<Move>, nonce: u128 },
    Undo(Vec<Undone>),
}

enum Outcome {
    InUse(Vec<String>),            // nothing moved: these can't be renamed now
    // a step failed (name, why): the ones done were put back, but for this many files; true: those are under
    // temporary names a journal tidies later, false: no journal, they stay under their new or temporary name
    Failed(String, String, usize, bool),
    // dirs, moves: the batch's, paths from before it; now: the window's folders from now on, existing: the names in them
    // keep: r.undo from now on (a batch's undo list; after an undo, what it left as maybe another file)
    Done { dirs: Vec<String>, moves: Vec<Move>, skipped: Vec<String>, now: Vec<String>, existing: Vec<HashSet<String>>, keep: Vec<Undone> },
}

// The worker's outcome, tagged with its run.
static DONE: Mutex<Option<(usize, Outcome)>> = Mutex::new(None);

// Only the run the window waits for; an outcome left from another one is dropped, never applied.
fn take_outcome(slot: &mut Option<(usize, Outcome)>, id: usize) -> Option<Outcome> {
    match slot.take() {
        Some((k, o)) if k == id => Some(o),
        _ => None,
    }
}

// A second batch while one runs is refused (and handed back).
fn begin(slot: &mut Option<Run>, run: Run) -> std::result::Result<(), Run> {
    if slot.is_some() {
        return Err(run);
    }
    *slot = Some(run);
    Ok(())
}

fn end(slot: &mut Option<Run>, id: usize) -> Option<Run> {
    if slot.as_ref().is_some_and(|r| r.id == id) { slot.take() } else { None }
}

// While a batch runs: the keys that would close the window, rename, undo, save a preset or edit the rules.
// Tab, the arrows in the preview and Ctrl+/ still work.
fn refused_key(k: VIRTUAL_KEY, ctrl: bool, in_edit: bool, on_rules: bool) -> bool {
    matches!(k, VK_ESCAPE | VK_RETURN) || (k == VK_Z && ctrl && !in_edit) || on_rules
}

fn progress_text(undo: bool, done: usize, total: usize, ko: bool) -> String {
    let (d, t) = (group_digits(done.min(total) as u64), group_digits(total as u64));
    match (undo, ko) {
        (false, false) => format!("Renaming… {d} / {t}"),
        (false, true) => format!("이름 바꾸는 중… {d} / {t}"),
        (true, false) => format!("Putting back… {d} / {t}"),
        (true, true) => format!("되돌리는 중… {d} / {t}"),
    }
}

// Dropped last on the worker, after a panic too: the window always hears the run is over and unlocks.
// A window already gone (Grids closed meanwhile) makes the post fail, which is fine.
struct Post(isize, usize);

impl Drop for Post {
    fn drop(&mut self) {
        unsafe {
            _ = PostMessageW(Some(HWND(self.0 as _)), WM_RENAMED, WPARAM(self.1), LPARAM(0));
        }
    }
}

// Everything that touches the disk, in the old order: every check first, then the steps (all or nothing),
// the shell told, the folders read again. No RN here (the worker's is empty): all of it comes in.
// `items` and `wdirs` are the window's files and folders.
unsafe fn run_job(job: Job, items: &[(usize, Src)], wdirs: &[String], p: &Prog) -> Outcome {
    let tick = || {
        p.done.fetch_add(1, Ordering::Relaxed);
    };
    let busy = |dirs: &[String], (d, o, _): &Move| in_use(&api_path(&dirs[*d], o)).map(|e| format!("{o}: {}", e.trim()));
    let undoing = matches!(job, Job::Undo(_));
    let (dirs, moves, steps, skipped, kept, nonce) = match job {
        Job::Rename { dirs, moves, steps, nonce } => {
            let held: Vec<String> = moves
                .iter()
                .filter_map(|m| {
                    tick();
                    busy(&dirs, m)
                })
                .collect();
            if !held.is_empty() {
                return Outcome::InUse(held);
            }
            (dirs, moves, steps, Vec::new(), Vec::new(), nonce)
        }
        // Items renamed or removed since are skipped and listed, as are old names another file has taken.
        // One made again under the new name since (another creation time) is left alone, and kept in r.undo:
        // a share whose creation times drift can be tried again.
        Job::Undo(undo) => {
            let mut dirs: Vec<String> = Vec::new();
            let mut moves: Vec<Move> = Vec::new();
            let mut skipped: Vec<String> = Vec::new();
            let mut kept: Vec<Undone> = Vec::new();
            for e in &undo {
                let (dir, old, new, born) = e;
                tick();
                let Some(now) = created(dir, new) else {
                    skipped.push(format!("{new}: {}", tr("no longer there", "더 이상 없음")));
                    continue;
                };
                if !same_file(*born, now) {
                    skipped.push(format!("{new}: {}", tr("may be a different file", "다른 파일일 수 있음")));
                    kept.push(e.clone());
                    continue;
                }
                let d = dirs.iter().position(|x| x == dir).unwrap_or_else(|| {
                    dirs.push(dir.clone());
                    dirs.len() - 1
                });
                moves.push((d, new.clone(), old.clone()));
            }
            let existing: Vec<HashSet<String>> = dirs.iter().map(|d| folder_names(d)).collect();
            let st = check(&moves, &|d, n| existing[d].contains(n), true); // back to old names: a share's "a." too
            let mut ok = Vec::new();
            for (m, s) in moves.into_iter().zip(st) {
                if s.blocks() {
                    skipped.push(format!("{}: {}", m.1, status_text(s)));
                } else {
                    ok.push(m);
                }
            }
            let nonce = nonce();
            deepest_first(&dirs, &mut ok);
            let steps = plan(&ok, &tmp_name(nonce));
            p.total.fetch_add(ok.len() + steps.len(), Ordering::Relaxed);
            for m in &ok {
                tick();
                if let Some(b) = busy(&dirs, m) {
                    return Outcome::InUse(vec![b]);
                }
            }
            (dirs, ok, steps, skipped, kept, nonce)
        }
    };
    // only a batch with temporary names (steps beyond one per file) can leave odd names behind
    // names never move in a batch and a tidy-up (recover) at once: a batch started meanwhile waits here
    let moving = MOVES.lock().unwrap_or_else(|e| e.into_inner());
    let journal = if steps.len() > moves.len() { write_journal(nonce, &dirs, &steps) } else { None };
    let ran = run_steps(&dirs, &steps, journal.is_some(), &p.done);
    let journaled = journal.is_some();
    if let Some((f, path)) = journal {
        drop(f);
        if matches!(ran, Err((_, _, left)) if left > 0) {
            PENDING.store(true, Ordering::Relaxed);
        } else {
            _ = std::fs::remove_file(path);
        }
    }
    drop(moving);
    if let Err((name, e, left)) = ran {
        if !journaled {
            return Outcome::Failed(name, e, left, false); // files not put back, nothing to tidy them later
        }
        // files still under a temporary name: moved aside and not yet on
        let pre = format!("~grids-rename-{nonce}-");
        let odd: isize = steps[..left].iter().map(|(_, f, t)| t.starts_with(&pre) as isize - f.starts_with(&pre) as isize).sum();
        return Outcome::Failed(name, e, odd.max(0) as usize, true);
    }
    notify(&dirs, &moves, items);
    // read once every step is over: a swap passes names through temporary ones, and a creation time can move with them
    // (and in the folders as they are named now: one of the batch may hold others of it)
    let keep = if undoing {
        let at: Vec<String> = kept.iter().map(|e| e.0.clone()).collect();
        dirs_after(&at, &dirs, &moves).into_iter().zip(kept).map(|(dir, (_, o, n, born))| (dir, o, n, born)).collect()
    } else {
        let at = dirs_after(&dirs, &dirs, &moves);
        moves.iter().map(|(d, o, n)| (at[*d].clone(), o.clone(), n.clone(), created(&at[*d], n).unwrap_or(0))).collect()
    };
    let now = dirs_after(wdirs, &dirs, &moves);
    Outcome::Done { existing: now.iter().map(|d| folder_names(d)).collect(), now, dirs, moves, skipped, keep }
}

// Everything that would change the batch goes off while it runs; the preview list and Close stay (Close only beeps).
unsafe fn lock(h: HWND, on: bool) {
    if on {
        _ = SetFocus(Some(item(h, ID_LIST))); // a disabled field would leave the keyboard nowhere
    }
    let ids = [ID_RULES, ID_ADD, ID_DEL, ID_RUP, ID_RDOWN, ID_ONOFF, ID_F0, ID_F0 + 1, ID_F0 + 2, ID_F0 + 3, ID_MODE, ID_FX, ID_FY];
    for id in ids.into_iter().chain([ID_EXTOK, ID_PNAME, ID_PSAVE, ID_PMENU, ID_UNDO, ID_GO]) {
        _ = EnableWindow(item(h, id), !on);
    }
    if !on {
        load_editor(); // Delete / Up / Down / On-off by the rules, Rename / Undo by the preview
        update_preview();
    }
    _ = InvalidateRect(Some(h), None, false);
}

// Locks the window and hands the job to a worker thread; with no thread, it runs right here as it always did.
unsafe fn start(h: HWND, job: Job, total: usize, back: Vec<Undone>) {
    static RUNS: AtomicUsize = AtomicUsize::new(0);
    let id = RUNS.fetch_add(1, Ordering::Relaxed) + 1;
    let prog = Arc::new(Prog { done: AtomicUsize::new(0), total: AtomicUsize::new(total) });
    let run = Run { id, undo: matches!(job, Job::Undo(_)), prog: prog.clone(), back };
    if let Err(run) = rn(|r| begin(&mut r.running, run)) {
        if run.undo {
            rn(|r| r.undo = run.back);
        }
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let (items, wdirs) = rn(|r| {
        r.note = String::new();
        (r.items.clone(), r.dirs.clone())
    });
    lock(h, true);
    SetTimer(Some(h), TIMER_RUN, 100, None);
    // read out once at the start (not every 100 ms), the outcome by report
    say(h, &progress_text(matches!(job, Job::Undo(_)), 0, total, ko_now()));
    // the worker takes the job from here; if it never starts, this thread does
    let work = Arc::new(Mutex::new(Some((job, items, wdirs))));
    let (w2, p2, hw, busy) = (work.clone(), prog.clone(), h.0 as isize, Busy::new());
    let spawned = std::thread::Builder::new().spawn(move || {
        let _post = Post(hw, id);
        let _busy = busy;
        let taken = w2.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some((job, items, wdirs)) = taken {
            let out = run_job(job, &items, &wdirs, &p2);
            if !matches!(&out, Outcome::Done { skipped, .. } if skipped.is_empty()) {
                off_drop();
            }
            *DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some((id, out));
        }
    });
    match spawned {
        Ok(j) => keep_job(j),
        Err(_) => {
            let taken = work.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some((job, items, wdirs)) = taken {
                let out = run_job(job, &items, &wdirs, &prog);
                *DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some((id, out));
            }
            finished(h, id);
        }
    }
}

// WM_RENAMED: the window unlocks and shows the outcome the way the batch always did.
unsafe fn finished(h: HWND, id: usize) {
    let Some(run) = rn(|r| end(&mut r.running, id)) else { return };
    _ = KillTimer(Some(h), TIMER_RUN);
    let out = take_outcome(&mut DONE.lock().unwrap_or_else(|e| e.into_inner()), id);
    lock(h, false);
    let ko = KO.load(Ordering::Relaxed);
    let put_back = tr("Nothing put back", "되돌리지 않았음");
    if run.undo && !matches!(out, Some(Outcome::Done { .. })) {
        rn(|r| r.undo = run.back);
    }
    match out {
        // the worker stopped without an outcome (a panic)
        None => report(h, tr("Batch rename stopped unexpectedly: check the files", "일괄 이름 바꾸기가 예기치 않게 멈춤: 파일을 확인하세요").into(), None),
        Some(Outcome::InUse(busy)) if run.undo => {
            let first = busy.first().cloned().unwrap_or_default();
            report(h, format!("{put_back}: {first}"), Some(listing(put_back, &busy)))
        }
        Some(Outcome::InUse(busy)) => {
            let head = if ko { format!("아무것도 바꾸지 않았음: 지금 바꿀 수 없는 파일 {}개", busy.len()) } else { format!("Nothing renamed: can't rename {} of the files now", busy.len()) };
            report(h, head.clone(), Some(listing(&head, &busy)))
        }
        Some(Outcome::Failed(name, e, left, journaled)) => {
            let line = format!("{name}: {}", e.trim());
            let head = match (run.undo, ko, left, journaled) {
                (true, _, 0, _) => put_back.to_string(),
                (false, true, 0, _) => "아무것도 바꾸지 않았음 (모두 원래대로)".to_string(),
                (false, false, 0, _) => "Nothing renamed (all put back)".to_string(),
                (_, true, n, true) => format!("실패: 파일 {n}개가 임시 이름으로 남음 — 드라이브가 다시 연결되면 Grids가 정리합니다"),
                (_, false, n, true) => format!("Failed: {n} files left with temporary names — Grids tidies them once the drive is back"),
                (_, true, n, false) => format!("실패: 파일 {n}개를 원래 이름으로 되돌리지 못함"),
                (_, false, n, false) => format!("Failed: {n} files couldn't be put back to their old names"),
            };
            report(h, format!("{head}: {line}"), Some(listing(&head, &[line])));
            if left > 0 && journaled {
                recover(app(|a| a.main)); // the folder may still be there (a file held a while): tidied now
            }
        }
        Some(Outcome::Done { dirs, moves, skipped, now, existing, keep }) => {
            rn(|r| {
                follow_items(&mut r.items, &r.dirs, &now, &dirs, &moves);
                r.dirs = now;
                r.undo = keep;
                if !run.undo {
                    clear_lists(r); // done with: the files now have those names
                }
                r.existing = existing;
            });
            let n = moves.len();
            if !run.undo {
                refresh_rows();
                load_editor();
                set_note(if ko { format!("{n}개 이름 바꿈") } else { format!("Renamed {n}") });
                return report(h, if ko { format!("{n}개 이름을 바꿨음. 되돌리기로 원래 이름으로.") } else { format!("Renamed {n}. Undo puts the old names back.") }, None);
            }
            let note = match (ko, skipped.len()) {
                (true, 0) => format!("{n}개를 원래 이름으로 되돌림"),
                (false, 0) => format!("Put back {n} names"),
                (true, k) => format!("{n}개를 되돌림, {k}개는 건너뜀"),
                (false, k) => format!("Put back {n} names, skipped {k}"),
            };
            set_note(note.clone());
            let details = (!skipped.is_empty()).then(|| listing(&note, &skipped));
            report(h, note, details);
        }
    }
}

// ---------- a batch cut off half-way (drive pulled, power gone, Grids killed): finished on the next chance ----------
// Like a database journal: a batch with temporary names writes its steps next to grids.ini first
// (grids-rename-journal-<nonce>.txt, rename_rules::journal_text) and removes them once it is over.

// The journals' file names: this, a nonce, ".txt" (README's "Removing Grids" names them).
pub(crate) const JOURNAL_PREFIX: &str = "grids-rename-journal-";

// A journal may be there (left by a batch, or not looked for yet this run): the next recover looks.
static PENDING: AtomicBool = AtomicBool::new(false);
// A tidy-up thread is running: no second one starts meanwhile.
static MENDING: AtomicBool = AtomicBool::new(false);
// Held while names move, by a batch (run_job) or a tidy-up, so the two never move at once. A tidy-up takes it
// only once its folders answered: a batch doesn't wait on a share that went away, only on the moves themselves.
static MOVES: Mutex<()> = Mutex::new(());
// A journal whose folders stay away this long (a drive never back) is dropped, not looked at forever.
pub(crate) const JOURNAL_DAYS: u64 = 30;
// What it did, for the main window: the status line note and the names it had to leave (temporary ← old).
static MENDED: Mutex<Option<(String, Vec<String>)>> = Mutex::new(None);
pub(crate) const WM_MENDED: u32 = WM_APP + 71; // to main: a tidy-up is over, its outcome is in MENDED

// Written whole and flushed before the first step, and held unshared while the batch runs, so a tidy-up here or
// in another Grids can't open it meanwhile. None: the settings folder takes no new file, the batch runs without.
fn write_journal(nonce: u128, dirs: &[String], steps: &[Move]) -> Option<(std::fs::File, PathBuf)> {
    use std::io::Write;
    use std::os::windows::fs::OpenOptionsExt;
    let path = ini_path().with_file_name(format!("{JOURNAL_PREFIX}{nonce}.txt"));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).share_mode(0).open(&path).ok()?;
    if f.write_all(journal_text(nonce, dirs, steps).as_bytes()).and_then(|_| f.sync_all()).is_err() {
        drop(f);
        _ = std::fs::remove_file(&path);
        return None;
    }
    Some((f, path))
}

// Once at start, after the first panes are up.
pub(crate) unsafe fn recover_at_start(main: HWND) {
    PENDING.store(true, Ordering::Relaxed);
    recover(main);
}

// Also when a drive arrives and when the rename window opens: only if a journal may be there and no batch runs.
// Not a JOBS job: closing Grids doesn't wait on a share that went away; a tidy-up cut off is done again next time.
pub(crate) unsafe fn recover(main: HWND) {
    if !PENDING.load(Ordering::Relaxed) || rn(|r| r.running.is_some()) || MENDING.swap(true, Ordering::Relaxed) {
        return;
    }
    PENDING.store(false, Ordering::Relaxed);
    let hw = main.0 as isize;
    let spawned = std::thread::Builder::new().spawn(move || {
        let out = mend_journals();
        MENDING.store(false, Ordering::Relaxed);
        if out.is_some() {
            *MENDED.lock().unwrap_or_else(|e| e.into_inner()) = out;
            _ = PostMessageW(Some(HWND(hw as _)), WM_MENDED, WPARAM(0), LPARAM(0));
        }
    });
    if spawned.is_err() {
        MENDING.store(false, Ordering::Relaxed);
        PENDING.store(true, Ordering::Relaxed);
    }
}

// Every journal next to grids.ini. One whose folders aren't all there (drive still out) stays for the next chance;
// the others are tidied (recover_plan) and removed, also when some names had to stay: those are listed once.
unsafe fn mend_journals() -> Option<(String, Vec<String>)> {
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    let ko = ko_now();
    let (mut notes, mut left) = (Vec::new(), Vec::new());
    for e in until_err(std::fs::read_dir(ini_path().parent()?).ok()?, &mut false) {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with(JOURNAL_PREFIX) || !name.ends_with(".txt") {
            continue;
        }
        // a batch still running (here or in another Grids) holds it: not touched
        let Ok(mut f) = std::fs::OpenOptions::new().read(true).share_mode(0).open(e.path()) else { continue };
        let mut t = String::new();
        let Some((nonce, dirs, steps)) = f.read_to_string(&mut t).ok().and_then(|_| parse_journal(&t)) else { continue };
        let used: HashSet<usize> = steps.iter().map(|s| s.0).collect();
        let all_there = || used.iter().all(|&d| Path::new(&dirs[d]).is_dir());
        if !all_there() {
            let age = f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if age.is_some_and(|a| a > Duration::from_secs(JOURNAL_DAYS * 24 * 3600)) {
                drop(f);
                _ = std::fs::remove_file(e.path());
            } else {
                PENDING.store(true, Ordering::Relaxed);
            }
            continue;
        }
        let moving = MOVES.lock().unwrap_or_else(|e| e.into_inner());
        // only "not found" is absent: any other failure (the drive going mid-look) leaves the journal for later
        let unsure = std::cell::Cell::new(false);
        let there = |d: usize, n: &str| match std::fs::symlink_metadata(api_path(&dirs[d], n)) {
            Ok(_) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => {
                unsure.set(true);
                true
            }
        };
        let Some((mend, moves, mut stuck)) = recover_plan(&steps, nonce, &there) else { continue };
        // a folder gone while looked in also reads as "not found": looked at again next time
        if unsure.get() || !all_there() {
            PENDING.store(true, Ordering::Relaxed);
            continue;
        }
        let busy = Busy::new(); // only while names move: a restart waits for this, not for the look above
        let mut done = Vec::new();
        for m in moves {
            if move_in(&dirs[m.0], &m.1, &m.2).is_ok() {
                done.push(m);
            } else if m.1.starts_with("~grids-rename-") {
                stuck.push(m);
            }
        }
        drop(busy);
        notify(&dirs, &done, &[]);
        drop(f);
        _ = std::fs::remove_file(e.path());
        drop(moving);
        let (n, k) = (done.len(), stuck.len());
        let mut note = match (mend, ko) {
            (None, _) => continue,
            (Some(Mend::Forward), true) => format!("중단됐던 일괄 이름 바꾸기를 마저 끝냄: 파일 {n}개"),
            (Some(Mend::Forward), false) => format!("Finished an interrupted batch rename: {n} files"),
            (Some(Mend::Back), true) => format!("중단됐던 일괄 이름 바꾸기를 되돌림: 파일 {n}개"),
            (Some(Mend::Back), false) => format!("Put back an interrupted batch rename: {n} files"),
        };
        if k > 0 {
            note += &if ko { format!(", {k}개는 이름이 이미 쓰여 남겨 둠") } else { format!(", {k} left: the name is taken") };
        }
        notes.push(note);
        for (d, tmp, _) in stuck {
            let old = steps.iter().find(|s| s.0 == d && s.2 == tmp).map_or("", |s| s.1.as_str());
            left.push(format!("{} ← {old}", join_path(&dirs[d], &tmp)));
        }
    }
    (!notes.is_empty()).then(|| (notes.join(" · "), left))
}

// WM_MENDED on the main window.
pub(crate) unsafe fn mended() {
    let Some((note, left)) = MENDED.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    set_note(note.clone());
    if !left.is_empty() {
        let head = tr("Kept under a temporary name (temporary ← old name):", "임시 이름으로 남겨 둔 파일 (임시 이름 ← 원래 이름):");
        let text = HSTRING::from(listing(&format!("{note}\n\n{head}"), &left));
        MessageBoxW(Some(app(|a| a.main)), &text, &HSTRING::from(tr("Batch rename", "일괄 이름 바꾸기")), MB_OK | MB_ICONWARNING);
    }
}

unsafe fn save_preset(h: HWND) {
    let name = text_of(item(h, ID_PNAME)).trim().to_string();
    if name.is_empty() {
        _ = MessageBeep(MB_ICONWARNING);
        _ = SetFocus(Some(item(h, ID_PNAME)));
        return;
    }
    let line = rn(|r| preset_text(&name, r.ext, &r.rules));
    let full = app(|a| {
        let at = a.s.rn_presets.iter().position(|p| parse_preset(p).is_some_and(|(n, _, _)| n.eq_ignore_ascii_case(&name)));
        match at {
            Some(k) => a.s.rn_presets[k] = line,
            None if a.s.rn_presets.len() < PRESETS_MAX => a.s.rn_presets.push(line),
            None => return true,
        }
        false
    });
    if full {
        _ = MessageBeep(MB_ICONWARNING);
        return report(h, tr("Too many presets: delete one first", "프리셋이 너무 많음: 먼저 하나를 지우세요").into(), None);
    }
    report(h, format!("{} {name}", tr("Preset saved:", "프리셋 저장함:")), None);
}

unsafe fn preset_menu(h: HWND) {
    let list: Vec<(String, bool, Vec<Rule>)> = app(|a| a.s.rn_presets.iter().filter_map(|p| parse_preset(p)).collect());
    let Ok(menu) = CreatePopupMenu() else { return };
    let Ok(forget) = CreatePopupMenu() else { return };
    for (k, (name, _, _)) in list.iter().enumerate().take(PRESETS_MAX) {
        let name = HSTRING::from(preset_label(name));
        _ = AppendMenuW(menu, MF_STRING, MENU_LOAD + k, &name);
        _ = AppendMenuW(forget, MF_STRING, MENU_FORGET + k, &name);
    }
    if list.is_empty() {
        _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(tr("No presets yet: name the rules and Save", "프리셋 없음: 이름을 적고 저장")));
    } else {
        _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        _ = AppendMenuW(menu, MF_POPUP, forget.0 as usize, &HSTRING::from(tr("Delete", "지우기")));
    }
    let mut rc = RECT::default();
    _ = GetWindowRect(item(h, ID_PMENU), &mut rc);
    let k = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD, rc.left, rc.bottom, None, h, None).0 as usize;
    _ = DestroyMenu(menu); // and the submenu with it
    match preset_pick(k, list.len()) {
        Some((false, i)) => {
            let (name, ext, rules) = list[i].clone();
            edit_rules(|r| (r.rules, r.ext, r.cur) = (rules, ext, 0));
            _ = SetWindowTextW(item(h, ID_PNAME), &HSTRING::from(name.as_str()));
            report(h, format!("{} {name}", tr("Preset loaded:", "프리셋 불러옴:")), None);
        }
        Some((true, i)) => {
            let name = list[i].0.clone();
            app(|a| a.s.rn_presets.retain(|p| parse_preset(p).is_none_or(|(n, _, _)| n != name)));
            report(h, format!("{} {name}", tr("Preset deleted:", "프리셋 지움:")), None);
        }
        None => {}
    }
}

const _: () = assert!(MENU_LOAD + PRESETS_MAX <= MENU_FORGET);

// Menu text for a preset name: '&' would become an access key, and a tab would push the rest into the shortcut column.
fn preset_label(name: &str) -> String {
    name.replace('&', "&&").replace('\t', " ")
}

// The menu id picked -> (delete?, preset index). Only the first PRESETS_MAX presets are in the menu.
fn preset_pick(id: usize, total: usize) -> Option<(bool, usize)> {
    let shown = total.min(PRESETS_MAX);
    if (MENU_LOAD..MENU_LOAD + shown).contains(&id) {
        Some((false, id - MENU_LOAD))
    } else if (MENU_FORGET..MENU_FORGET + shown).contains(&id) {
        Some((true, id - MENU_FORGET))
    } else {
        None
    }
}

unsafe fn command(h: HWND, id: i32, code: u32) {
    // a batch running: nothing changes it and the window stays (keys come here too, as Delete does)
    if rn(|r| r.running.is_some()) {
        if code == BN_CLICKED {
            _ = MessageBeep(MB_ICONWARNING);
        }
        return;
    }
    match (id, code) {
        (ID_RULES, LBN_SELCHANGE) => {
            let k = SendMessageW(item(h, ID_RULES), LB_GETCURSEL, None, None).0;
            if k >= 0 {
                rn(|r| r.cur = k as usize);
                load_editor();
            }
        }
        (ID_RULES, 2) => toggle_rule(), // LBN_DBLCLK
        (k, EN_CHANGE) if (ID_F0..ID_F0 + 4).contains(&k) => {
            if rn(|r| r.loading) {
                return;
            }
            let t = text_of(item(h, k));
            typed(h, |r| {
                r.list_why = None;
                if let Some(rule) = r.rules.get_mut(r.cur) {
                    rule.f[(k - ID_F0) as usize] = t;
                }
            });
        }
        (_, c) if c != BN_CLICKED => {}
        (ID_ADD, _) => add_rule(h),
        (ID_DEL, _) => edit_rules(|r| {
            if r.cur < r.rules.len() {
                r.rules.remove(r.cur);
            }
        }),
        (ID_RUP, _) => move_rule(-1),
        (ID_RDOWN, _) => move_rule(1),
        (ID_ONOFF, _) => toggle_rule(),
        (ID_MODE, _) => pick_mode(h),
        (ID_FX | ID_FY, _) => {
            changed(|r| {
                if let Some(rule) = r.rules.get_mut(r.cur) {
                    if id == ID_FX { rule.x ^= true } else { rule.y ^= true }
                }
            });
            _ = InvalidateRect(Some(item(h, id)), None, false);
            say_check(h, id);
        }
        (ID_EXTOK, _) => {
            changed(|r| r.ext ^= true);
            _ = InvalidateRect(Some(item(h, id)), None, false);
            say_check(h, id);
        }
        (ID_PSAVE, _) => save_preset(h),
        (ID_PMENU, _) => preset_menu(h),
        (ID_UNDO, _) => do_undo(h),
        (ID_GO, _) => do_rename(h),
        (ID_CLOSE, _) => _ = DestroyWindow(h),
        _ => {}
    }
}

// A check box just switched: its name with the new state, read out (the focus stays on it).
unsafe fn say_check(h: HWND, id: i32) {
    let (rule, ext) = rn(|r| (r.rules.get(r.cur).cloned(), r.ext));
    if let Some(name) = check_name(id, rule.as_ref(), ext, ko_now()) {
        a11y_say(item(h, id), &name, true);
    }
}

unsafe fn toggle_rule() {
    changed(|r| {
        if let Some(rule) = r.rules.get_mut(r.cur) {
            rule.on ^= true;
        }
    });
    // from the list, its row is read anew (refresh_rows); from the On / off button, read out here
    let (h, t) = rn(|r| (r.h, r.rules.get(r.cur).map(|x| rule_speech(r.cur + 1, x, ko_now()))));
    if let (Some(t), false) = (t, GetFocus() == item(h, ID_RULES)) {
        say(h, &t);
    }
}

/// Keys for the rename window, from pre_translate. None: not this window's. Esc closes, Ctrl+Enter renames,
/// Ctrl+Z undoes (outside a text field); in the rule list Space switches a rule on/off, Del removes it,
/// Ins adds one and Alt+↑/↓ moves it. Tab and the rest go the dialog way. Some(_) always: key() and its pane
/// shortcuts (Ctrl+1…9, Ctrl+Tab, Ctrl+Shift+M, Alt+arrows ...) never see a key meant for this window.
/// While a batch runs, the ones that would close, rename, undo or edit only beep (refused_key).
pub(crate) unsafe fn rename_key(m: &MSG) -> Option<bool> {
    let h = rn(|r| r.h);
    if h.0.is_null() || !(m.hwnd == h || IsChild(h, m.hwnd).as_bool()) {
        return None;
    }
    if m.message == WM_KEYDOWN || m.message == WM_SYSKEYDOWN {
        let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
        let (ctrl, alt) = (down(VK_CONTROL), down(VK_MENU));
        let id = GetDlgCtrlID(m.hwnd);
        let mut class = [0u16; 16];
        let n = GetClassNameW(m.hwnd, &mut class) as usize;
        let class = String::from_utf16_lossy(&class[..n]).to_ascii_lowercase();
        if rn(|r| r.running.is_some()) && refused_key(VIRTUAL_KEY(m.wParam.0 as u16), ctrl, class == "edit", id == ID_RULES) {
            _ = MessageBeep(MB_ICONWARNING);
            return Some(true);
        }
        let handled = match VIRTUAL_KEY(m.wParam.0 as u16) {
            VK_ESCAPE => {
                _ = DestroyWindow(h);
                true
            }
            // the shortcut list works from here too; it gives the keyboard back to this window
            VK_OEM_2 if ctrl && !alt => {
                if m.lParam.0 & (1 << 30) == 0 {
                    toggle_keys();
                }
                true
            }
            VK_RETURN if ctrl => {
                do_rename(h);
                true
            }
            VK_RETURN if class == "button" => {
                SendMessageW(m.hwnd, BM_CLICK, None, None);
                true
            }
            VK_RETURN if id == ID_PNAME => {
                save_preset(h);
                true
            }
            VK_RETURN => true, // no default button: Enter never renames by accident
            VK_Z if ctrl && class != "edit" => {
                do_undo(h);
                true
            }
            VK_SPACE if id == ID_RULES && !alt => {
                toggle_rule();
                true
            }
            VK_DELETE if id == ID_RULES => {
                command(h, ID_DEL, BN_CLICKED);
                true
            }
            VK_INSERT if id == ID_RULES => {
                add_rule(h);
                true
            }
            k @ (VK_UP | VK_DOWN) if id == ID_RULES && alt => {
                move_rule(if k == VK_UP { -1 } else { 1 });
                true
            }
            _ => false,
        };
        if handled {
            return Some(true);
        }
    }
    Some(IsDialogMessageW(h, m).as_bool())
}

pub(crate) extern "system" fn rename_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => paint(h),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => layout(h),
            WM_GETMINMAXINFO => {
                let dpi = app(|a| a.dpi);
                let mm = &mut *(lp.0 as *mut MINMAXINFO);
                // fits a 640 × 480 screen (geo goes tight); never more than the work area it is on
                let (mw, mh) = min_size(dpi, work_area(h));
                mm.ptMinTrackSize = POINT { x: mw, y: mh };
            }
            WM_CTLCOLOREDIT => return edit_colors(wp),
            WM_CTLCOLORLISTBOX => {
                let dc = HDC(wp.0 as _);
                SetDCBrushColor(dc, cref(pal().card));
                return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
            }
            WM_MEASUREITEM => {
                let mi = &mut *(lp.0 as *mut MEASUREITEMSTRUCT);
                let (fh, dpi) = app(|a| (a.fh, a.dpi));
                mi.itemHeight = rule_row_h(fh, dpi) as u32;
                return LRESULT(1);
            }
            WM_DRAWITEM => {
                draw_item(&*(lp.0 as *const DRAWITEMSTRUCT));
                return LRESULT(1);
            }
            WM_COMMAND => command(h, (wp.0 & 0xffff) as i32, (wp.0 >> 16 & 0xffff) as u32),
            WM_NOTIFY => {
                let hdr = &*(lp.0 as *const NMHDR);
                if hdr.idFrom != ID_LIST as usize {
                    return LRESULT(0);
                }
                if hdr.code == LVN_GETDISPINFOW {
                    let di = &mut *(lp.0 as *mut NMLVDISPINFOW);
                    if di.item.mask.0 & LVIF_TEXT.0 != 0 && !di.item.pszText.is_null() && di.item.cchTextMax > 0 {
                        let (k, col) = (di.item.iItem as usize, di.item.iSubItem);
                        let t = rn(|r| match (r.items.get(k), r.rows.get(k)) {
                            (Some((_, s)), Some((n, st))) => match col {
                                0 => s.name.clone(),
                                1 => n.clone(),
                                _ => status_text(*st).to_string(),
                            },
                            _ => String::new(),
                        });
                        let max = di.item.cchTextMax as usize - 1;
                        let w: Vec<u16> = t.encode_utf16().take(max).chain([0]).collect();
                        std::ptr::copy_nonoverlapping(w.as_ptr(), di.item.pszText.0, w.len());
                    }
                } else if hdr.code == NM_CUSTOMDRAW {
                    let cd = &mut *(lp.0 as *mut NMLVCUSTOMDRAW);
                    let stage = cd.nmcd.dwDrawStage.0;
                    if stage == CDDS_PREPAINT.0 {
                        return LRESULT(CDRF_NOTIFYITEMDRAW as isize);
                    }
                    if !HC_ON.load(Ordering::Relaxed) {
                        return LRESULT(draw_row(cd) as isize);
                    }
                    if stage == CDDS_ITEMPREPAINT.0 {
                        let st = rn(|r| r.rows.get(cd.nmcd.dwItemSpec).map(|x| x.1));
                        (cd.clrText, cd.clrTextBk) = (cref(row_ink(st)), cref(pal().card));
                        return LRESULT(CDRF_NEWFONT as isize);
                    }
                }
            }
            WM_ACTIVATE => {
                // the field that had the keyboard gets it back (DefWindowProc would leave it on the window)
                if (wp.0 & 0xffff) as u32 == WA_INACTIVE {
                    let f = GetFocus();
                    if IsChild(h, f).as_bool() {
                        rn(|r| r.focus = f);
                    }
                } else {
                    let (f, running) = rn(|r| (r.focus, r.running.is_some()));
                    if IsWindow(Some(f)).as_bool() && IsWindowVisible(f).as_bool() && IsWindowEnabled(f).as_bool() {
                        _ = SetFocus(Some(f));
                    } else {
                        _ = SetFocus(Some(item(h, if running { ID_LIST } else { ID_RULES })));
                    }
                }
                return LRESULT(0);
            }
            // Esc, Close and Alt+F4 wait for a running batch (closing Grids doesn't: the batch finishes after it)
            WM_CLOSE if rn(|r| r.running.is_some()) => _ = MessageBeep(MB_ICONWARNING),
            WM_CLOSE => _ = DestroyWindow(h),
            WM_TIMER if wp.0 == TIMER_RUN => _ = InvalidateRect(Some(h), None, false),
            WM_TIMER if wp.0 == TIMER_SAY => say_summary(h),
            WM_RENAMED => finished(h, wp.0),
            WM_TAKEN => taken_msg(h, wp.0, lp.0),
            WM_CTLCOLORSTATIC => return edit_colors(wp), // a field switched off while a batch runs
            WM_DESTROY => {
                _ = KillTimer(Some(h), TIMER_RUN);
                _ = KillTimer(Some(h), TIMER_SAY);
                // the names, roles, descriptions and the live region off, so a reused HWND value doesn't inherit them
                live_region(item(h, ID_LIVE), false);
                let mut c = GetWindow(h, GW_CHILD).unwrap_or_default();
                while !c.0.is_null() {
                    a11y_clear(c);
                    c = GetWindow(c, GW_HWNDNEXT).unwrap_or_default();
                }
                let pane = rn(|r| {
                    (r.h, r.focus) = (HWND::default(), HWND::default());
                    r.running = None; // Grids is closing: the outcome has no window left to go to
                    (r.items, r.rows, r.existing) = (Vec::new(), Vec::new(), Vec::new());
                    new_batch(r); // a reading under way stops; the next opening reads again if the rule asks
                    r.pane
                });
                // its pane left the grid (a smaller layout or session): the active one instead
                let (main, pane) = app(|a| (a.main, if pane < a.s.panes() { pane } else { a.s.active }));
                _ = SetForegroundWindow(main);
                focus_view(pane);
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The preview's chips on every ground a row can have: the name reads at 4.5:1 on them, and they stand off the row
    // by their colour or an outline; by colour alone on the plain plate. A problem row reads too, in red on the plate.
    #[test]
    fn diff_chips_read() {
        for (theme, p, dark) in THEMES {
            for (name, accent) in p.accents {
                for (what, sel, keys, hot) in [("plate", false, false, false), ("selected", true, true, false), ("quiet", true, false, false), ("hover", false, false, true)] {
                    let ground = row_ground(accent, p, dark, sel, keys, hot);
                    let ink = problem_ink(p, ground);
                    assert!(contrast(ink, ground) >= 4.5, "{theme} {name} {what} problem: {:.2}", contrast(ink, ground));
                    assert!(what != "plate" || ink != p.text, "{theme}: a problem is not red on the plate");
                    for (side, hue) in [("gone", red_on(p)), ("come", accent)] {
                        let tag = format!("{theme} {name} {what} {side}");
                        let (chip, ring) = diff_chip(hue, ground, p.text, dark);
                        assert!(contrast(p.text, chip) >= 4.5, "{tag}: {:.2}", contrast(p.text, chip));
                        match ring {
                            Some(c) => assert!(what != "plate" && contrast(c, ground) >= 1.5, "{tag}: outline {c:06X} on {ground:06X}"),
                            None => assert_ne!(chip, ground, "{tag}"),
                        }
                    }
                }
            }
        }
    }

    // Draws a name in the ground's own colour, so all that shows is the chips: only under the letters that change, and
    // within the cell; one past the cut of a long name is under its dots.
    #[test]
    fn name_chips_stay_in_place() {
        const GROUND: u32 = 0xFFFFFF;
        unsafe {
            for dpi in [96, 144, 192] {
                let s = |v: i32| v * dpi / 96;
                let (w, h) = (s(400), s(20));
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() },
                    ..Default::default()
                };
                let dc = CreateCompatibleDC(None);
                let mut bits = std::ptr::null_mut();
                let bmp = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).expect("DIB");
                let old = SelectObject(dc, bmp.into());
                let font = CreateFontIndirectW(&logfont("Segoe UI", s(12)));
                // the columns and rows (first, past the last) with anything on them
                let marked = |name: &str, right: i32, spans: &[Range<usize>]| {
                    fill(dc, RECT { left: 0, top: 0, right: w, bottom: h }, GROUND);
                    draw_name(dc, RECT { left: s(7), top: 0, right, bottom: h }, name, font, GROUND, GROUND, (0x40C0E0, None), spans, dpi);
                    _ = GdiFlush();
                    let px = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize);
                    let on: Vec<(i32, i32)> = (0..w * h).filter(|&i| px[i as usize] & 0xFFFFFF != GROUND).map(|i| (i % w, i / w)).collect();
                    let ends = |f: fn(&(i32, i32)) -> i32| on.iter().map(f).min().zip(on.iter().map(f).max().map(|m| m + 1));
                    ends(|p| p.0).zip(ends(|p| p.1))
                };
                let (from, to) = ("IMG_20260412_0031.jpg", "IMG_trip_0031.jpg");
                let (gone, come) = name_diff(from, to);
                for (name, spans) in [(from, &gone), (to, &come)] {
                    assert_eq!(spans.len(), 1, "{name}");
                    let x = |at: usize| s(7) + text_w(dc, &name[..at], font);
                    let want = ((x(spans[0].start), x(spans[0].end)), (s(1), h - s(1)));
                    assert_eq!(marked(name, w - s(7), spans), Some(want), "dpi {dpi}: {name}");
                    assert_eq!(marked(name, w - s(7), &[]), None, "dpi {dpi}: {name}");
                }
                let long = "a name too long for its column_0001";
                let right = s(7) + text_w(dc, long, font) / 2;
                let ((l, r), _) = marked(long, right, &[long.len() - 5..long.len()]).expect("nothing under the dots");
                assert!(l > right / 2 && r <= right, "dpi {dpi}: {l}..{r} in a cell to {right}");
                assert_eq!(marked(long, s(7), &[0..4]), None, "dpi {dpi}: no room");
                SelectObject(dc, old);
                _ = DeleteObject(font.into());
                _ = DeleteObject(bmp.into());
                _ = DeleteDC(dc);
            }
        }
    }

    // The icon and the name never overlap nor leave their cell, down to a column with no room for either.
    #[test]
    fn name_cells_fit() {
        for dpi in [96, 120, 144, 192] {
            let s = |v: i32| v * dpi / 96;
            for h in [s(12), s(16), s(16) + 3, s(24)] {
                for w in -s(14)..s(60) {
                    let r = RECT { left: 7, top: 40, right: 7 + w, bottom: 40 + h };
                    let (icon, name) = name_cells(r, dpi);
                    let (side, tag) = (s(16).min(h), format!("dpi {dpi}: {w} x {h}"));
                    assert_eq!(icon.is_some(), w >= side, "{tag}");
                    if let Some(i) = icon {
                        assert_eq!((i.left, i.right - i.left, i.bottom - i.top), (r.left, side, side), "{tag}");
                        let (above, below) = (i.top - r.top, r.bottom - i.bottom);
                        assert!(above >= 0 && below >= 0 && (above - below).abs() <= 1, "{tag}");
                    }
                    assert_eq!((name.left, name.top, name.right, name.bottom), (r.left + side + s(6), r.top, r.right, r.bottom), "{tag}");
                }
            }
        }
    }

    #[test]
    fn type_changes_by_extension() {
        for (old, new, is_dir, want) in [
            ("a.jpeg", "a.jpg", false, true),
            ("a", "a.txt", false, true),
            ("a.txt", "a", false, true),
            ("a.JPG", "b.jpg", false, false),
            ("a.tar.gz", "a.zip.gz", false, false),
            ("v1.2", "v1.3", true, false),
        ] {
            assert_eq!(type_changes(old, new, is_dir), want, "{old} -> {new}");
        }
    }

    #[test]
    fn preset_menu_text_and_ids() {
        assert_eq!(preset_label("R&D"), "R&&D");
        assert_eq!(preset_label("&&"), "&&&&");
        assert_eq!(preset_label("Photos & Videos"), "Photos && Videos");
        assert_eq!(preset_label("사진 정리"), "사진 정리");
        assert_eq!(preset_label("a\tb"), "a b");
        assert_eq!(preset_pick(3050, 30), Some((false, 0)));
        assert_eq!(preset_pick(3074, 30), Some((false, 24)));
        assert_eq!(preset_pick(3075, 30), Some((true, 0)));
        assert_eq!(preset_pick(3099, 30), Some((true, 24)));
        assert_eq!(preset_pick(3100, 30), None);
        assert_eq!(preset_pick(0, 30), None);
        assert_eq!(preset_pick(3052, 2), None);
        assert_eq!(preset_pick(3076, 2), Some((true, 1)));
    }

    // A UTC wall-clock time as a FILETIME (100 ns since 1601-01-01).
    fn ft_utc(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> u64 {
        let (y2, m2) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
        let era = y2.div_euclid(400);
        let yoe = y2 - era * 400;
        let doy = (153 * m2 + 2) / 5 + d - 1;
        let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468; // since 1970-01-01
        ((days * 86_400 + h * 3600 + mi * 60 + 11_644_473_600) * 10_000_000) as u64
    }

    // US Eastern: UTC-5, daylight UTC-4 from the 2nd Sunday of March 02:00 to the 1st Sunday of November 02:00
    // (2026: Mar 8 07:00Z and Nov 1 06:00Z). A date in the other season must get its own offset, not today's.
    #[test]
    fn local_date_uses_each_dates_own_daylight_rule() {
        let rule = |mo, day| SYSTEMTIME { wMonth: mo, wDayOfWeek: 0, wDay: day, wHour: 2, ..Default::default() };
        let tz = TIME_ZONE_INFORMATION { Bias: 300, StandardDate: rule(11, 1), StandardBias: 0, DaylightDate: rule(3, 2), DaylightBias: -60, ..Default::default() };
        for ((y, mo, d, h, mi), want) in [
            ((2026, 1, 15, 12, 0), [2026, 1, 15, 7, 0, 0]),
            ((2026, 7, 15, 12, 0), [2026, 7, 15, 8, 0, 0]),
            ((2026, 3, 8, 6, 30), [2026, 3, 8, 1, 30, 0]),
            ((2026, 3, 8, 7, 30), [2026, 3, 8, 3, 30, 0]),
            ((2026, 11, 1, 5, 30), [2026, 11, 1, 1, 30, 0]),
            ((2026, 11, 1, 6, 30), [2026, 11, 1, 1, 30, 0]),
            ((2026, 3, 1, 3, 0), [2026, 2, 28, 22, 0, 0]),
        ] {
            assert_eq!(local_date_in(ft_utc(y, mo, d, h, mi), Some(&tz)), want, "{y}-{mo}-{d} {h}:{mi}Z");
        }
        // the two instants the preview and Everything tests use
        assert_eq!(ft_utc(2026, 1, 15, 12, 0), 134_129_520_000_000_000);
        let ft = ft_utc(2026, 7, 15, 12, 0);
        assert_eq!(ft, 134_285_904_000_000_000);
        assert_eq!(local_date_in(ft, None), local_date(ft));
        assert_eq!(local_date(u64::MAX), [0; 6]);
    }

    #[test]
    fn dates_come_from_the_listing_and_fall_back_per_file() {
        let src = |name: &str| Src { name: name.into(), is_dir: false, date: [0; 6], taken: None, song: None, real: None, path: format!("C:\\x\\{name}") };
        let ft = ft_utc(2026, 7, 15, 12, 0);
        let listed = vec![HashMap::from([("A.jpg".to_string(), ft)]), HashMap::new()];
        // listed / other case (a case-sensitive folder's other file) / not listed / a folder that wasn't listed
        let mut items = vec![(0, src("A.jpg")), (0, src("a.jpg")), (0, src("new.jpg")), (1, src("b.jpg"))];
        let asked = std::cell::RefCell::new(Vec::new());
        dates_from_listing(&mut items, &listed, |p| {
            asked.borrow_mut().push(p.to_string());
            [1999, 1, 1, 0, 0, 0]
        });
        assert_eq!(items[0].1.date, local_date(ft));
        assert!(items[1..].iter().all(|(_, s)| s.date == [1999, 1, 1, 0, 0, 0]));
        assert_eq!(*asked.borrow(), ["C:\\x\\a.jpg", "C:\\x\\new.jpg", "C:\\x\\b.jpg"]);
    }

    #[test]
    fn listing_has_the_files_own_time_to_the_second() {
        let dir = std::env::temp_dir().join(format!("grids-rename-list-test-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Photo.JPG");
        let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_784_106_303); // 2026-07-15 09:05:03Z, an odd second
        {
            let f = std::fs::File::create(&file).unwrap();
            f.set_modified(when).unwrap();
        } // closed first: NTFS updates the folder entry's time on close
        let (names, dates) = read_folder(&dir.to_string_lossy());
        let want = std::fs::metadata(&file).unwrap().last_write_time();
        _ = std::fs::remove_dir_all(&dir);
        assert!(names.contains("photo.jpg"));
        assert_eq!(dates.get("Photo.JPG"), Some(&want));
        assert_eq!(want % 20_000_000, 10_000_000, "the odd second is kept");
        assert_eq!(read_folder("C:\\no such folder\\x"), (HashSet::new(), HashMap::new()));
    }

    #[test]
    fn date_min_pads_every_field() {
        assert_eq!(date_min([2026, 3, 8, 1, 5, 9]), "2026-03-08 01:05");
        assert_eq!(date_min([2026, 12, 31, 23, 59, 0]), "2026-12-31 23:59");
    }

    #[test]
    fn rename_api_paths() {
        assert_eq!(api_path(r"C:\Users\me", "foo."), r"\\?\C:\Users\me\foo.");
        assert_eq!(api_path(r"C:\", "a b "), r"\\?\C:\a b ");
        assert_eq!(api_path(r"\\srv\share\d", "x."), r"\\?\UNC\srv\share\d\x.");
        assert_eq!(api_path(r"\\?\C:\d", "x"), r"\\?\C:\d\x");
    }

    // On real files: a swap through temporary names, a share's "keep." and a reserved CON.log renamed and put back
    // by Undo; a clash made after the plan undone whole; a file held open refused before anything moves.
    // One test in order: every batch journals next to the test exe, and an undo makes its own nonce.
    #[test]
    fn batch_renames_and_undoes_real_files() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = format!(r"\\?\{}", std::env::temp_dir().join(format!("grids-rename-run-test-{}", std::process::id())).display());
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut start = ["a.txt", "b.txt", "c.txt", "keep.", "CON.log"].map(String::from).to_vec();
        for n in &start {
            std::fs::write(api_path(&dir, n), n).unwrap(); // \\?\: a plain path would make "keep." "keep"
        }
        start.sort();
        let names = || {
            let mut v: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            v.sort();
            v
        };
        let journals = || std::fs::read_dir(ini_path().parent().unwrap()).map(|rd| rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(JOURNAL_PREFIX)).count()).unwrap_or(0);
        let j0 = journals();
        let dirs = vec![dir.clone()];
        let mv = |o: &str, n: &str| (0, o.to_string(), n.to_string());
        let batch = |moves: Vec<Move>, nonce| {
            let steps = plan(&moves, &tmp_name(nonce));
            unsafe { run_job(Job::Rename { dirs: dirs.clone(), moves, steps, nonce }, &[], &dirs, &Prog::default()) }
        };
        // (a) rename, (b) undo
        let (a_done, undo) = match batch(vec![mv("a.txt", "b.txt"), mv("b.txt", "a.txt"), mv("keep.", "kept.txt"), mv("CON.log", "con-log.txt")], 9_001) {
            Outcome::Done { keep, .. } => (true, keep),
            _ => (false, Vec::new()),
        };
        let (a_names, a_swapped, a_journals) = (names(), std::fs::read_to_string(api_path(&dir, "a.txt")).unwrap_or_default(), journals());
        let b_skipped = match unsafe { run_job(Job::Undo(undo), &[], &dirs, &Prog::default()) } {
            Outcome::Done { skipped, .. } => Some(skipped),
            _ => None,
        };
        let (b_names, b_journals) = (names(), journals());
        // (c) a name taken after the plan: the swap done first is put back
        std::fs::write(api_path(&dir, "d.txt"), "").unwrap();
        let c_failed = matches!(batch(vec![mv("a.txt", "b.txt"), mv("b.txt", "a.txt"), mv("c.txt", "d.txt")], 9_002), Outcome::Failed(_, _, 0, _));
        let (c_names, c_journals) = (names(), journals());
        // (d) a file open without sharing
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(api_path(&dir, "a.txt")).unwrap();
        let d_busy = matches!(batch(vec![mv("a.txt", "z.txt"), mv("c.txt", "y.txt")], 9_003), Outcome::InUse(v) if v.len() == 1 && v[0].starts_with("a.txt:"));
        let d_names = names();
        drop(held);
        _ = std::fs::remove_dir_all(&dir);
        assert!(a_done);
        assert_eq!(a_names, ["a.txt", "b.txt", "c.txt", "con-log.txt", "kept.txt"]);
        assert_eq!(a_swapped, "b.txt");
        assert_eq!(b_skipped, Some(Vec::new()));
        assert_eq!(b_names, start);
        assert!(c_failed);
        let mut with_d = start.clone();
        with_d.push("d.txt".into());
        with_d.sort();
        assert_eq!(c_names, with_d);
        assert!(d_busy);
        assert_eq!(d_names, with_d);
        assert_eq!((a_journals, b_journals, c_journals), (j0, j0, j0));
    }

    #[test]
    fn rename_deepest_first_and_dirs_after() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mv = |d: usize, o: &str, n: &str| (d, o.to_string(), n.to_string());
        // C:\ and C:\a have one '\' each, yet C:\a is deeper; items of one folder (and equally deep ones) keep their order
        let dirs = v(&[r"C:\", r"C:\a", r"C:\a\b", r"C:\x"]);
        let mut m = vec![mv(0, "a", "A1"), mv(1, "z", "1"), mv(3, "q", "2"), mv(1, "b", "3"), mv(2, "f", "4")];
        deepest_first(&dirs, &mut m);
        assert_eq!(m, [mv(2, "f", "4"), mv(1, "z", "1"), mv(3, "q", "2"), mv(1, "b", "3"), mv(0, "a", "A1")]);
        // three levels renamed at once, another case in the list, a folder with a longer name beside
        let moves = [mv(2, "c", "c2"), mv(1, "b", "b2"), mv(0, "a", "a2")];
        let list = v(&[r"C:\", r"C:\a", r"C:\A\B\C\in", r"C:\a\b\c", r"C:\ab\b", r"C:\a\bc"]);
        assert_eq!(dirs_after(&list, &dirs, &moves), v(&[r"C:\", r"C:\a2", r"C:\a2\b2\c2\in", r"C:\a2\b2\c2", r"C:\ab\b", r"C:\a2\bc"]));
        // two folders that swapped names
        assert_eq!(dirs_after(&v(&[r"C:\a", r"C:\x"]), &dirs, &[mv(0, "a", "x"), mv(0, "x", "a")]), v(&[r"C:\x", r"C:\a"]));
        assert_eq!(dirs_after(&dirs, &dirs, &[mv(1, "f.txt", "g.txt")]), dirs);
    }

    // A folder and what is in it, picked together from search results: renamed, put back, renamed again and once more,
    // whichever of them the pane shows first. A batch that can't finish leaves every name as it was.
    #[test]
    fn rename_a_folder_with_its_files() {
        let root = std::env::temp_dir().join(format!("grids-rename-nested-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        let top = root.to_string_lossy().into_owned();
        let sub = join_path(&top, "보고서");
        std::fs::create_dir_all(&sub).unwrap();
        for n in ["보고서 1월.txt", "메모.txt"] {
            std::fs::write(join_path(&sub, n), n).unwrap();
        }
        let names = |dir: &str| {
            let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            v.sort();
            v
        };
        let src = |dir: &str, name: &str, is_dir| Src { name: name.into(), is_dir, date: [0; 6], taken: None, song: None, real: None, path: join_path(dir, name) };
        for folder_first in [true, false] {
            let (mut dirs, mut items) = if folder_first {
                (vec![top.clone(), sub.clone()], vec![(0, src(&top, "보고서", true)), (1, src(&sub, "보고서 1월.txt", false)), (1, src(&sub, "메모.txt", false))])
            } else {
                (vec![sub.clone(), top.clone()], vec![(0, src(&sub, "보고서 1월.txt", false)), (0, src(&sub, "메모.txt", false)), (1, src(&top, "보고서", true))])
            };
            // what do_rename, run_job and finished do
            let run = |job: Job, dirs: &mut Vec<String>, items: &mut Vec<(usize, Src)>| {
                let Outcome::Done { dirs: d, moves, skipped, now, existing, keep } = (unsafe { run_job(job, items, dirs, &Prog::default()) }) else {
                    panic!("not done, folder first: {folder_first}")
                };
                follow_items(items, dirs, &now, &d, &moves);
                *dirs = now;
                assert!(items.iter().all(|(d, s)| Path::new(&s.path).exists() && existing[*d].contains(&s.name.to_lowercase())));
                (skipped.len(), keep)
            };
            let replace = |from: &str, to: &str, dirs: &[String], items: &[(usize, Src)]| {
                let mut moves: Vec<Move> = items.iter().filter(|(_, s)| s.name.contains(from)).map(|(d, s)| (*d, s.name.clone(), s.name.replace(from, to))).collect();
                deepest_first(dirs, &mut moves);
                Job::Rename { dirs: dirs.to_vec(), steps: plan(&moves, &tmp_name(9_101)), moves, nonce: 9_101 }
            };
            let (_, undo) = run(replace("보고서", "Report", &dirs, &items), &mut dirs, &mut items);
            assert_eq!(names(&top), ["Report"]);
            assert_eq!(names(&join_path(&top, "Report")), ["Report 1월.txt", "메모.txt"]);
            assert!(undo.len() == 2 && undo_here(&undo, &dirs));
            let (skipped, left) = run(Job::Undo(undo), &mut dirs, &mut items);
            assert_eq!((skipped, left.len()), (0, 0));
            assert_eq!(names(&top), ["보고서"]);
            assert_eq!(names(&sub), ["메모.txt", "보고서 1월.txt"]);
            // again, then a second batch right after it
            run(replace("보고서", "Report", &dirs, &items), &mut dirs, &mut items);
            let (_, mut undo) = run(replace("Report", "보고서", &dirs, &items), &mut dirs, &mut items);
            assert_eq!(names(&top), ["보고서"]);
            assert_eq!(names(&sub), ["메모.txt", "보고서 1월.txt"]);
            // the file taken for another one stays, and its undo entry follows the folder put back around it
            let file = undo.iter().position(|e| e.2 == "보고서 1월.txt").unwrap();
            let born = std::mem::replace(&mut undo[file].3, 1);
            let (skipped, mut left) = run(Job::Undo(undo), &mut dirs, &mut items);
            assert_eq!((skipped, left.len()), (1, 1));
            assert_eq!(names(&top), ["Report"]);
            assert!(undo_here(&left, &dirs));
            left[0].3 = born;
            run(Job::Undo(left), &mut dirs, &mut items);
            assert_eq!(names(&join_path(&top, "Report")), ["Report 1월.txt", "메모.txt"]);
            run(replace("Report", "보고서", &dirs, &items), &mut dirs, &mut items); // as it was, for the other order
        }
        // can't finish: the folder's new name is taken; its files swap (their last step comes after the folder moved);
        // the folder swaps (it moves aside before its file is renamed). run_steps itself: no journal file is written.
        std::fs::create_dir(join_path(&top, "Taken")).unwrap();
        let before = (names(&top), names(&sub));
        let dirs = [top.clone(), sub.clone()];
        let mv = |d: usize, o: &str, n: &str| (d, o.to_string(), n.to_string());
        for mut moves in [
            vec![mv(0, "보고서", "Taken"), mv(1, "메모.txt", "memo.txt")],
            vec![mv(0, "보고서", "Report"), mv(1, "메모.txt", "보고서 1월.txt"), mv(1, "보고서 1월.txt", "메모.txt")],
            vec![mv(0, "보고서", "Taken"), mv(0, "Taken", "보고서"), mv(1, "메모.txt", "memo.txt")],
        ] {
            deepest_first(&dirs, &mut moves);
            let steps = plan(&moves, &tmp_name(9_102));
            let ran = unsafe { run_steps(&dirs, &steps, steps.len() > moves.len(), &AtomicUsize::new(0)) };
            assert!(matches!(ran, Err((_, _, 0))), "{moves:?}");
            assert_eq!((names(&top), names(&sub)), before, "{moves:?}");
            assert_eq!(std::fs::read_to_string(join_path(&sub, "메모.txt")).unwrap(), "메모.txt");
        }
        _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_run_states() {
        let run = |id| Run { id, undo: false, prog: Arc::new(Prog::default()), back: Vec::new() };
        let mut slot = None;
        assert!(begin(&mut slot, run(1)).is_ok());
        assert_eq!(begin(&mut slot, run(2)).err().map(|r| r.id), Some(2)); // a second batch while one runs: refused
        assert!(end(&mut slot, 2).is_none() && slot.is_some()); // not the run the window waits for
        assert_eq!(end(&mut slot, 1).map(|r| r.id), Some(1));
        assert!(slot.is_none() && end(&mut slot, 1).is_none());
        assert!(begin(&mut slot, run(3)).is_ok());
        // the outcome: only the waited-for run's is applied, a stale one is dropped
        let mut done = Some((2, Outcome::InUse(vec!["a".into()])));
        assert!(take_outcome(&mut done, 3).is_none() && done.is_none());
        let mut done = Some((3, Outcome::Failed("a".into(), "x".into(), 0, false)));
        assert!(matches!(take_outcome(&mut done, 3), Some(Outcome::Failed(..))) && done.is_none());
    }

    #[test]
    fn rename_undo_here_and_same_file() {
        let u = |d: &str| (d.to_string(), "a".to_string(), "b".to_string(), 0u64);
        let dirs = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(undo_here(&[u(r"C:\Photos")], &dirs(&[r"C:\Photos"])));
        assert!(undo_here(&[u(r"c:\photos\")], &dirs(&[r"C:\Photos"]))); // case and a trailing '\'
        assert!(!undo_here(&[u(r"C:\Photos")], &dirs(&[r"C:\Music"]))); // another folder
        assert!(!undo_here(&[u(r"C:\A"), u(r"C:\B")], &dirs(&[r"C:\A"]))); // only some of its folders here
        assert!(undo_here(&[u(r"C:\A"), u(r"C:\B")], &dirs(&[r"C:\B", r"C:\X", r"C:\A"])));
        assert!(!undo_here(&[], &dirs(&[r"C:\A"])));
        assert!(same_file(5, 5) && same_file(0, 5) && same_file(5, 0) && !same_file(5, 6));
        // the skip reason, in both languages
        assert_eq!(lang(false, "may be a different file", "다른 파일일 수 있음"), "may be a different file");
        assert_eq!(lang(true, "may be a different file", "다른 파일일 수 있음"), "다른 파일일 수 있음");
    }

    // Undo leaves alone a file made again under the new name since, and keeps it in the list; the rest goes back.
    #[test]
    fn rename_undo_skips_a_file_made_again() {
        use std::os::windows::fs::FileTimesExt;
        let d = std::env::temp_dir().join(format!("grids-undo-born-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let dir = d.to_string_lossy().into_owned();
        for n in ["a2.txt", "b2.txt"] {
            std::fs::write(d.join(n), "old").unwrap();
        }
        let undo: Vec<Undone> = [("a.txt", "a2.txt"), ("b.txt", "b2.txt")].iter().map(|(o, n)| (dir.clone(), o.to_string(), n.to_string(), created(&dir, n).unwrap())).collect();
        assert!(undo.iter().all(|e| e.3 != 0));
        // b2.txt deleted and made again; its creation time set by hand, as tunnelling would hand the old one on
        std::fs::remove_file(d.join("b2.txt")).unwrap();
        std::fs::write(d.join("b2.txt"), "new").unwrap();
        let f = std::fs::File::options().write(true).open(d.join("b2.txt")).unwrap();
        f.set_times(std::fs::FileTimes::new().set_created(std::time::UNIX_EPOCH + Duration::from_secs(86_400 * 400))).unwrap();
        drop(f);
        let out = unsafe { run_job(Job::Undo(undo.clone()), &[], &[], &Prog::default()) };
        let Outcome::Done { moves, skipped, keep, .. } = out else { panic!("undo didn't finish") };
        assert_eq!((moves.len(), skipped.len()), (1, 1));
        assert_eq!(keep, vec![undo[1].clone()]);
        assert!(d.join("a.txt").exists() && !d.join("a2.txt").exists());
        assert_eq!(std::fs::read_to_string(d.join("b2.txt")).unwrap(), "new");
        assert!(!d.join("b.txt").exists());
        _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rename_run_keys() {
        assert!(refused_key(VK_ESCAPE, false, false, false)); // close
        assert!(refused_key(VK_RETURN, true, false, false)); // Ctrl+Enter
        assert!(refused_key(VK_RETURN, false, false, false)); // a button, Save preset
        assert!(refused_key(VK_Z, true, false, false) && !refused_key(VK_Z, true, true, false));
        assert!(refused_key(VK_SPACE, false, false, true) && refused_key(VK_DELETE, false, false, true));
        assert!(!refused_key(VK_TAB, false, false, false) && !refused_key(VK_DOWN, false, false, false));
        assert!(!refused_key(VK_OEM_2, true, false, false)); // the shortcut list
    }

    #[test]
    fn rename_progress_text() {
        assert_eq!(progress_text(false, 1234, 5000, false), "Renaming… 1,234 / 5,000");
        assert_eq!(progress_text(false, 1234, 5000, true), "이름 바꾸는 중… 1,234 / 5,000");
        assert_eq!(progress_text(true, 0, 12, false), "Putting back… 0 / 12");
        assert_eq!(progress_text(true, 9, 3, true), "되돌리는 중… 3 / 3");
        assert_eq!(taken_text(16, 1200, Want::Taken, false), "Reading dates taken… 16 / 1,200");
        assert_eq!(taken_text(5, 3, Want::Taken, true), "찍은 날짜 읽는 중… 3 / 3");
        assert_eq!(taken_text(16, 1200, Want::Song, false), "Reading song info… 16 / 1,200");
        assert_eq!(taken_text(16, 1200, Want::Song, true), "곡 정보 읽는 중… 16 / 1,200");
        assert_eq!(taken_text(16, 1200, Want::Real, false), "Reading file types… 16 / 1,200");
        assert_eq!(taken_text(16, 1200, Want::Real, true), "파일 형식 읽는 중… 16 / 1,200");
    }

    #[test]
    fn rename_date_taken_option() {
        // only a date rule that is on, with the box ticked, asks for the dates taken
        let date = Rule::new(Kind::Date);
        let ticked = Rule { x: true, ..date.clone() };
        assert_eq!(wants_taken(&[date.clone(), Rule { x: true, ..Rule::new(Kind::Replace) }]), [false; 3]);
        assert_eq!(wants_taken(&[date.clone(), ticked.clone()]), [true, false, false]);
        assert_eq!(wants_taken(&[Rule { on: false, ..ticked.clone() }]), [false; 3]);
        // a song rule that is on asks for the song info, each by itself
        let song = Rule::new(Kind::Song);
        assert_eq!(wants_taken(&[date.clone(), song.clone()]), [false, true, false]);
        assert_eq!(wants_taken(&[song.clone(), ticked.clone()]), [true, true, false]);
        assert_eq!(wants_taken(&[Rule { on: false, ..song }, ticked.clone()]), [true, false, false]);
        // so does a real-type rule; the three are in Want's order
        let real = Rule::new(Kind::RealExt);
        assert_eq!(wants_taken(&[real.clone(), date.clone()]), [false, false, true]);
        assert_eq!(wants_taken(&[Rule { on: false, ..real }]), [false; 3]);
        assert_eq!([Want::Taken, Want::Song, Want::Real].map(|w| w as usize), [0, 1, 2]);
        // its box, the row's words (no picture glyph: screen readers read them) and the hint, in both languages
        for ko in [false, true] {
            assert!(!spec_in(Kind::Date, ko).flags[0].is_empty() && spec_in(Kind::Date, ko).flags[1].is_empty());
            assert!(!spec_in(Kind::Date, ko).hint.contains(lang(ko, "Modified", "수정한")));
            assert_eq!(check_name(ID_FY, Some(&ticked), false, ko), None);
        }
        assert_eq!(check_name(ID_FX, Some(&ticked), false, false).as_deref(), Some("Photos, videos: date taken (else modified): on"));
        assert_eq!(check_name(ID_FX, Some(&date), false, true).as_deref(), Some("사진·동영상은 찍은 날짜 (없으면 수정한 날짜): 끔"));
        assert_eq!(summary_in(&date, false), "Date: yyyyMMdd · Before the name");
        assert_eq!(summary_in(&ticked, false), "Date: yyyyMMdd · Before the name · date taken");
        assert_eq!(summary_in(&ticked, true), "날짜: yyyyMMdd · 이름 앞 · 찍은 날짜");
    }

    #[test]
    fn rename_list_texts() {
        let items: Vec<Src> = ["a.jpg", "b.jpg", "c.jpg"].iter().map(|n| Src { name: n.to_string(), ..Default::default() }).collect();
        assert_eq!(list_hint("x | y", &items, false), "2 lines · 3 items — 1 keeps its name");
        assert_eq!(list_hint("x", &items, false), "1 line · 3 items — 2 keep their names");
        assert_eq!(list_hint("x | y", &items, true), "목록 2줄 · 항목 3개 — 1개는 그대로");
        assert_eq!(list_hint("x | y | z", &items, true), "목록 3줄 · 항목 3개");
        for ko in [false, true] {
            assert!(list_hint("", &items, ko).contains("Ctrl+V"));
            assert!(!spec_in(Kind::List, ko).fields[0].is_empty() && spec_in(Kind::List, ko).modes.is_empty());
        }
        let r = |t: &str| Rule { f: [t.into(), String::new(), String::new(), String::new()], ..Rule::new(Kind::List) };
        assert_eq!(summary_in(&r("first one | b"), false), "From a list: 2 lines · first \"first one\"");
        assert_eq!(summary_in(&r("a\tb"), true), "목록에서: 1줄 · 첫 줄 \"a · b\"");
        assert_eq!(summary_in(&r(""), false), "From a list: empty");
        // the subtitle rule's: counts, or how to bring the videos in
        let media: Vec<Src> = ["A.S01E01.mkv", "A.S01E02.mkv", "가 2화.smi"].iter().map(|n| Src { name: n.to_string(), ..Default::default() }).collect();
        assert_eq!(subs_hint(&media, false), "2 videos · 1 subtitle · 1 matched");
        assert_eq!(subs_hint(&media, true), "영상 2개 · 자막 1개 · 짝지은 자막 1개");
        assert!(subs_hint(&media[2..], false).contains("nothing selected") && subs_hint(&media[2..], true).contains("영상도"));
        assert_eq!(summary_in(&Rule::new(Kind::Subs), true), "자막을 영상에 맞추기");
        // the padding rule's: the digits only when given
        let pad = Rule::new(Kind::Pad);
        assert_eq!(summary_in(&pad, true), "번호 자릿수 맞추기: 모든 번호");
        assert_eq!(summary_in(&Rule { f: ["3".into(), String::new(), String::new(), String::new()], mode: 1, ..pad }, false), "Pad numbers: Digits 3 · First number only");
        assert_eq!(summary_in(&Rule::new(Kind::Unique), true), "겹치면 번호 붙이기: 이름 (2)");
        // the song rule's: its format, and the counts
        assert_eq!(summary_in(&Rule::new(Kind::Song), false), "From song info: number artist - title");
        assert_eq!(summary_in(&Rule::new(Kind::Song), true), "곡 정보로: 번호 가수 - 제목");
        let info = Song { track: 0, artist: "A".into(), title: "T".into() };
        let music = [Src { name: "a.mp3".into(), song: Some(info), ..Default::default() }, Src { name: "b.mp3".into(), ..Default::default() }];
        assert_eq!(song_hint(1, &music, true), "음악 2개 · 정보가 없어 그대로 두는 것 1개");
        assert_eq!(song_hint(2, &music[..1], false), "1 music file · 1 left as is, without the info");
        // the real-type rule's
        assert_eq!(summary_in(&Rule::new(Kind::RealExt), true), "실제 형식으로 확장자 맞추기");
        let files = [("a.jpg", Some("webp")), ("scan", Some("pdf")), ("README", None)].map(|(n, real)| Src { name: n.into(), real, ..Default::default() });
        assert_eq!(real_hint(&files, true), "확장자가 틀린 파일 1개 · 없는 파일 1개 · 알 수 없는 파일 1개");
        assert_eq!(real_hint(&files, false), "Wrong extension: 1 · none: 1 · not recognized: 1");
    }

    #[test]
    fn real_types_of_real_files() {
        let dir = std::env::temp_dir().join(format!("grids-real-type-test-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let docx = crate::tests::zip_bytes(&[(b"[Content_Types].xml", b"x", true, 0x800), (b"word/document.xml", b"x", true, 0x800)]);
        let webp = [&b"RIFF\x10\0\0\0WEBP"[..], &[0; 500]].concat();
        let files: [(&str, &[u8]); 5] = [("a.jpg", &webp), ("doc", &docx), ("cut", &docx[..40]), ("empty", b""), ("two", b"PK")];
        let got = files.map(|(n, data)| {
            std::fs::write(dir.join(n), data).unwrap();
            real_type(&dir.join(n).to_string_lossy())
        });
        let gone = real_type(&dir.join("gone").to_string_lossy());
        _ = std::fs::remove_dir_all(&dir);
        assert_eq!(got, [Some("webp"), Some("docx"), None, None, None]);
        assert_eq!(gone, None);
    }

    #[test]
    fn rename_layout() {
        // at the smallest window size, at 100 / 150 / 200 %: everything inside, nothing on top of anything else
        // client of the smallest window (minus frame and caption), the opening size, and in between
        for (dpi, cw, ch) in [96, 144, 192].into_iter().flat_map(|d| [(d, MIN_W - 16, MIN_H - 39), (d, 720, 470), (d, 964, 601)]) {
            let (w, h, fh) = (cw * dpi / 96, ch * dpi / 96, 16 * dpi / 96);
            let g = geo(w, h, dpi, fh);
            let inside = |r: &RECT| r.left >= 0 && r.top >= 0 && r.right <= w && r.bottom <= h && r.left < r.right && r.top < r.bottom;
            for (id, r) in &g.ctl {
                assert!(inside(r), "{id} at {dpi}");
            }
            assert!(g.note.right - g.note.left > 60 * dpi / 96 && g.hint.bottom <= g.ctl.iter().find(|(id, _)| *id == ID_PNAME).unwrap().1.top);
            for (a, ra) in &g.ctl {
                // the mode button shares its row with the two check boxes (never shown together there: the date
                // rule, which has both, shows its check box in the third field row, checked below)
                for (b, rb) in g.ctl.iter().filter(|(b, _)| b > a && !(*a == ID_MODE && (*b == ID_FX || *b == ID_FY))) {
                    let apart = ra.right <= rb.left || rb.right <= ra.left || ra.bottom <= rb.top || rb.bottom <= ra.top;
                    assert!(apart, "{a} and {b} overlap at {dpi}");
                }
            }
            // a date rule's check box in the third field row: inside, wide enough for its label, on top of nothing but
            // that row's field (a date rule hides it) and its own place in the mode row (place_x moves it from there)
            assert!(inside(&g.x_row) && g.x_row.right - g.x_row.left >= 300 * dpi / 96, "date check box at {dpi}");
            for (b, rb) in g.ctl.iter().filter(|(b, _)| *b != ID_F0 + 2 && *b != ID_FX) {
                let apart = g.x_row.right <= rb.left || rb.right <= g.x_row.left || g.x_row.bottom <= rb.top || rb.bottom <= g.x_row.top;
                assert!(apart, "date check box and {b} overlap at {dpi}");
            }
            assert!(g.x_row.bottom <= g.fields[4].top && g.x_row.top >= g.fields[1].bottom);
            let lb = g.ctl.iter().find(|(id, _)| *id == ID_RULES).unwrap().1;
            assert!(lb.bottom - lb.top >= 40 * dpi / 96);
        }
    }

    #[test]
    fn rename_a11y_names() {
        let digits = |s: &str| s.chars().filter(|c| c.is_ascii_digit()).collect::<String>();
        let buttons = [ID_ADD, ID_DEL, ID_RUP, ID_RDOWN, ID_ONOFF, ID_MODE, ID_PSAVE, ID_PMENU, ID_UNDO, ID_GO, ID_CLOSE];
        for kind in KINDS {
            let mut r = Rule::new(kind);
            r.f = ["ab".into(), "3".into(), "2".into(), "_".into()];
            for ko in [false, true] {
                // every button has a name, with no & (it would turn into an underlined access key) and no drawn-only marks
                for id in buttons.into_iter().filter(|&id| id != ID_MODE || !spec_in(kind, ko).modes.is_empty()) {
                    let name = button_name(id, Some(&r), ko);
                    let (label, _) = button_label(id, Some(&r), ko);
                    assert!(!name.trim().is_empty() && !label.is_empty(), "{id} {kind:?} {ko}");
                    assert!(!name.contains('&') && !label.contains('&') && !name.contains('▾'), "{id} {kind:?} {ko}");
                    assert!(!name.chars().any(|c| ('\u{E000}'..='\u{F8FF}').contains(&c)), "{id}: icon glyph in its name");
                }
                // check boxes: the state is in the name
                for (id, on) in [(ID_FX, true), (ID_FY, false), (ID_EXTOK, true)] {
                    (r.x, r.y) = (on, on);
                    match check_name(id, Some(&r), on, ko) {
                        Some(n) => assert!(n.ends_with(on_word(on, ko)) && n.len() > on_word(on, ko).len() + 2, "{n}"),
                        None => assert!(id != ID_EXTOK && spec_in(kind, ko).flags[(id - ID_FX) as usize].is_empty()),
                    }
                }
            }
            // a rule row reads the same numbers in both languages, and its state
            for on in [true, false] {
                r.on = on;
                let (en, ko) = (rule_speech(2, &r, false), rule_speech(2, &r, true));
                assert_eq!(digits(&en), digits(&ko), "{en} / {ko}");
                assert!(en.starts_with("2. ") && en.ends_with(on_word(on, false)) && ko.ends_with(on_word(on, true)));
            }
        }
        assert_eq!(button_name(ID_RUP, None, true), "규칙 위로");
        assert_eq!(button_name(ID_ADD, None, false), "Add");
        assert_eq!(button_name(ID_MODE, Some(&Rule::new(Kind::Insert)), true), "넣을 곳: 맨 앞");
        assert_eq!(button_name(ID_MODE, Some(&Rule::new(Kind::Replace)), false), "");
        assert_eq!(check_name(ID_EXTOK, None, false, true).as_deref(), Some("확장자도 바꾸기: 끔"));
        assert_eq!(rule_speech(1, &Rule::new(Kind::Trim), false), "1. Trim spaces · on");
        // the drawn labels stay what they were
        assert_eq!(button_label(ID_ADD, None, true).0, "추가 ▾");
        assert_eq!(button_label(ID_RDOWN, None, false), ("\u{E74B}".into(), true));
        let (en, ko) = (sum_text(12, 10, 2, None, false), sum_text(12, 10, 2, None, true));
        assert_eq!((en.as_str(), ko.as_str()), ("12 items · 10 to rename · 2 problems", "12개 · 바꿀 것 10 · 문제 2"));
        assert!(sum_text(1, 0, 0, Some("regex parse error:\n    (\n    ^\nerror: unclosed group"), true).ends_with("unclosed group"));
    }

    // Each example in the Add menu is what the rule really does, given the values it stands for.
    #[test]
    fn rename_kind_examples() {
        for (kind, ko) in KINDS.into_iter().flat_map(|k| [(k, false), (k, true)]) {
            let (from, to) = kind_example_in(kind, ko);
            for s in [from, to] {
                assert!(!s.contains(['\t', '&']) && s.trim() == s && (1..=18).contains(&s.chars().count()), "{kind:?} {ko}: {s:?}");
            }
            let t = |en, k| lang(ko, en, k).to_string();
            let src = |n: &str| Src { name: n.into(), date: [2026, 12, 24, 9, 0, 0], ..Default::default() };
            let names = |rules: &[Rule], items: &[Src]| new_names(rules, false, items, &|_, _| false).unwrap();
            let (mut r, mut items) = (Rule::new(kind), vec![src(from)]);
            match kind {
                Kind::Replace => (r.f[0], r.f[1]) = (t("draft", "초안"), t("final", "최종")),
                Kind::Insert => r.f[0] = t("team_", "회의_"),
                Kind::Remove => r.f[0] = "4".into(),
                Kind::List => r.f[0] = to.into(),
                Kind::Subs => items.push(src(lang(ko, "Show.S01E03.mkv", "Drama.S01E03.mkv"))),
                Kind::Pad => r.f[0] = "2".into(),
                Kind::Song => items[0].song = Some(Song { track: 1, artist: t("Artist", "가수"), title: t("Title", "제목") }),
                Kind::RealExt => items[0].real = Some("webp"),
                Kind::Unique => {
                    // names clash only once a rule before made them the same
                    let cut = Rule { mode: 1, ..Rule::new(Kind::Remove) };
                    let items = [1, 2].map(|n| src(&format!("{}{n}", lang(ko, "photo", "사진"))));
                    assert_eq!(names(&[cut.clone()], &items).join(", "), from);
                    assert_eq!(names(&[cut, r], &items).join(", "), to);
                    continue;
                }
                Kind::Number | Kind::Date | Kind::Case | Kind::Trim | Kind::Garbled => {}
            }
            assert_eq!(names(&[r], &items)[0], to, "{kind:?} {ko}");
        }
    }

    // The batch rename line of README.md / README.ko.md (F1 opens it) names every rule, field, mode, check box,
    // the date letters and the preset / Undo buttons word for word as the window shows them, quoted ("…" in
    // English, '…' in Korean, so a bare "Date" or 저장 elsewhere in the line doesn't count).
    #[test]
    fn readme_names_rename_window() {
        let line = |doc: &'static str, start: &str| -> &'static str { doc.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no {start:?} line")) };
        let docs = [(false, "README.md", line(include_str!("../README.md"), "- **Batch rename"), '"'), (true, "README.ko.md", line(include_str!("../README.ko.md"), "- **일괄 이름 바꾸기"), '\'')];
        let mut missing = Vec::new();
        for (ko, file, doc, q) in docs {
            let mut names: Vec<(String, String)> = Vec::new();
            let mut add = |what: &str, name: &str| {
                if !name.is_empty() {
                    names.push((what.to_string(), name.to_string()));
                }
            };
            for kind in KINDS {
                let sp = spec_in(kind, ko);
                let what = format!("{kind:?}");
                add(&what, kind_name_in(kind, ko));
                add(&format!("{what} mode"), sp.mode);
                for n in sp.fields.iter().chain(&sp.flags).chain(&sp.modes) {
                    add(&what, n);
                }
            }
            let date = spec_in(Kind::Date, ko).hint;
            add("date letters", date.split_once(": ").map_or(date, |d| d.1));
            add("check box", check_state(ID_EXTOK, None, false, ko).map_or("", |c| c.1));
            for id in [ID_PMENU, ID_PSAVE, ID_UNDO] {
                add("button", &button_name(id, None, ko));
            }
            assert!(names.len() > 40, "{file}: {} names", names.len());
            for (what, name) in names {
                if !doc.contains(&format!("{q}{name}{q}")) {
                    missing.push(format!("{file}, {what}: {q}{name}{q}"));
                }
            }
        }
        assert!(missing.is_empty(), "batch rename names the READMEs don't quote as the window shows them:\n{}", missing.join("\n"));
    }

    #[test]
    fn rename_row_and_min_size() {
        // rule rows follow the new text height after a DPI change
        assert_eq!(rule_row_h(16, 96), 26);
        assert_eq!(rule_row_h(24, 144), 39);
        assert_eq!(rule_row_h(32, 192), 52);
        let work = |w, h| RECT { left: 0, top: 0, right: w, bottom: h };
        assert_eq!(min_size(96, work(1920, 1040)), (600, 400));
        assert_eq!(min_size(144, work(1920, 1040)), (900, 600));
        assert_eq!(min_size(192, work(800, 560)), (800, 560)); // never more than the work area
        assert_eq!(min_size(96, work(0, 0)), (1, 1));
    }
}
