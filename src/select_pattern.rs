use crate::*;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::UI::Controls::EM_SETCUEBANNER;

// ---------- select by pattern (Num+ / Num− / Num*, like Total Commander's Select group) ----------

// borderless edits sit on the field colour
pub(crate) unsafe fn edit_colors(wp: WPARAM) -> LRESULT {
    let dc = HDC(wp.0 as _);
    SetBkColor(dc, cref(pal().pill));
    SetTextColor(dc, cref(pal().text));
    SetDCBrushColor(dc, cref(pal().pill));
    LRESULT(GetStockObject(DC_BRUSH).0 as isize)
}

// A key that opened a popup or ran something swallows its own auto-repeats until released, so holding it
// neither types into the popup nor reaches the shell. A fresh press of it clears the hold (keyup missed,
// e.g. after Alt+Tab) and goes through. (swallow, next hold)
pub(crate) fn held_key(held: Option<u16>, vk: u16, repeat: bool) -> (bool, Option<u16>) {
    match held {
        Some(k) if k == vk => (repeat, held.filter(|_| repeat)),
        _ => (false, held),
    }
}

pub(crate) struct MatchGeo {
    pub(crate) w: i32,
    pub(crate) h: i32,
    pub(crate) label: RECT,
    pub(crate) field: RECT,
    pub(crate) edit: RECT,
}

// 320 DIP by default, wider when the label needs it: the field always keeps at least 120 DIP.
pub(crate) fn match_geo(label_w: i32, fh: i32, dpi: i32) -> MatchGeo {
    let s = |v: i32| v * dpi / 96;
    let h = s(32).max(fh + s(14));
    let label = RECT { left: s(12), top: 0, right: s(12) + label_w, bottom: h };
    let w = s(320).max(label.right + s(10) + s(120) + s(6));
    let field = RECT { left: label.right + s(10), top: s(5), right: w - s(6), bottom: h - s(5) };
    let top = (h - fh) / 2;
    let edit = RECT { left: field.left + s(8), top, right: field.right - s(8), bottom: top + fh };
    MatchGeo { w, h, label, field, edit }
}

pub(crate) fn match_label(desel: bool) -> &'static str {
    if desel {
        tr("Deselect", "선택 해제")
    } else {
        tr("Select", "선택")
    }
}

pub(crate) unsafe fn match_geo_now(desel: bool) -> MatchGeo {
    let (font, fh, dpi) = app(|a| (a.font, a.fh, a.dpi));
    let dc = GetDC(None);
    let old = SelectObject(dc, font.into());
    let mut sz = SIZE::default();
    _ = GetTextExtentPoint32W(dc, &match_label(desel).encode_utf16().collect::<Vec<_>>(), &mut sz);
    SelectObject(dc, old);
    ReleaseDC(None, dc);
    match_geo(sz.cx, fh, dpi)
}

// Opens over the top-left of pane i's file list, kept inside the monitor's work area.
pub(crate) unsafe fn open_match(i: usize, desel: bool) {
    let (main, font, open, last, path) = app(|a| (a.main, a.font, a.matcher.is_some(), a.match_last.clone(), a.s.paths[i].clone()));
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    if open {
        return;
    }
    let g = match_geo_now(desel);
    let mut rc = RECT::default();
    _ = GetWindowRect(view_list(&fv), &mut rc);
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    _ = GetMonitorInfoW(MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST), &mut mi);
    let work = mi.rcWork;
    let x = rc.left.min(work.right - g.w).max(work.left);
    let y = rc.top.min(work.bottom - g.h).max(work.top);
    let style = WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN;
    let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, w!("GridsMatch"), w!(""), style, x, y, g.w, g.h, Some(main), None, None, None) else {
        return;
    };
    popup_chrome(h);
    let edit = child(h, w!("EDIT"), PCWSTR(HSTRING::from(last).as_ptr()),ES_AUTOHSCROLL as u32, WINDOW_EX_STYLE(0), 1, font);
    let e = g.edit;
    _ = MoveWindow(edit, e.left, e.top, e.right - e.left, e.bottom - e.top, false);
    // Num+ and Num− sound different to a screen reader (taken off in WM_DESTROY, however the popup goes)
    a11y_name(edit, Some(if desel { tr("Deselect by pattern", "패턴으로 선택 해제") } else { tr("Select by pattern", "패턴으로 선택") }));
    a11y_desc(edit, Some(tr("*.jpg;*.png, part of a name, !draft to leave out, >10MB or <7d · Enter apply · Shift+Enter the other way · Esc close", "*.jpg;*.png, 이름 일부, !초안 = 빼고, >10MB 또는 <7d · Enter 적용 · Shift+Enter 반대로 · Esc 닫기")));
    let cue = HSTRING::from(tr("e.g. *.jpg; >5MB; <7d", "예: *.jpg; >5MB; <7d"));
    SendMessageW(edit, EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(cue.as_ptr() as isize)));
    app(|a| a.matcher = Some(Matcher { h, edit, pane: i, path, desel }));
    _ = SetFocus(Some(edit));
    SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
}

pub(crate) unsafe fn close_match(back: bool) {
    let Some((h, i)) = app(|a| a.matcher.as_ref().map(|m| (m.h, m.pane))) else { return };
    _ = DestroyWindow(h);
    if back {
        focus_view(i);
    }
}

pub(crate) unsafe fn set_note(note: String) {
    // the status line keeps a note until this time; a past time would drop it on the next redraw
    app(|x| x.note = Some((note, Instant::now() + Duration::from_secs(5))));
    update_status();
}

// A note that keeps updating in place (checksum progress): shown like set_note, but not read out at every step.
pub(crate) unsafe fn set_progress_note(note: String) {
    app(|x| {
        let until = Instant::now() + Duration::from_secs(5);
        x.note = Some((note, until));
        x.said = Some(until);
    });
    update_status();
}

// Why something the user just tried didn't work, said in the status line (warn) next to the beep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Fail {
    AddrNotFound,
    AddrMake,
    AddrQuotes,
    AddrCantOpen,
    AddrElevateCancelled,
    FolderCantOpen,
    LastTab,
    DriveCantOpen,
    DriveLocked,
    SortHere,
    ViewHere,
    ColsHere,
    ColsDetails,
    ColsBusy,
    GroupByHere,
    PaneMin,
    NoBorder,
    GroupEmpty,
    GroupTooMany,
    GroupCant,
    GroupBusy,
    UngroupEmpty,
    UngroupCant,
    UngroupBusy,
    NewFileHere,
    NewFolder,
    SendChanged,
    SendCant,
    PatternEmpty,
    PatternCond,
    StampEmpty,
    StampTooMany,
    StampCant,
    StampBusy,
    EditNone,
    EditOnline,
    OpenWithNone,
    OpenWithTooMany,
    OpenWithNoApp,
    DragCant,
    ClipNoPath,
    CloudNotSynced,
    CloudNoPlace,
    NoClosedTab,
    NoClosedPane,
    DlgBusy,
    ExplorerCant,
    SessionCantSave,
    SessionKept,
    NotLink,
    LinkNoPath,
    TabNoMatch,
    TabSlow,
    TabEmpty,
    RunSelNone,
    RunSelNoPath,
    RunSelTooMany,
    RunSelTooLong,
    RunSelPercent,
    RunSelNotProg,
    SameExtNone,
    WtMissing,
    TabSamePane,
}

#[cfg(test)] // every kind, for the fail_texts test
pub(crate) const FAILS: [Fail; 63] = {
    use Fail::*;
    [
        AddrNotFound, AddrMake, AddrQuotes, AddrCantOpen, FolderCantOpen, LastTab, DriveCantOpen, DriveLocked, SortHere, ViewHere, PaneMin, NoBorder, GroupEmpty, GroupTooMany,
        GroupCant, GroupBusy, UngroupEmpty, UngroupCant, UngroupBusy, NewFileHere, NewFolder, SendChanged, SendCant, PatternEmpty, StampEmpty, StampTooMany, StampCant, StampBusy,
        EditNone, EditOnline, DragCant, ClipNoPath, NoClosedTab, NoClosedPane, DlgBusy, ExplorerCant, PatternCond, SessionCantSave,
        SessionKept, AddrElevateCancelled, NotLink, LinkNoPath, TabNoMatch, TabSlow, TabEmpty, RunSelNone, RunSelNoPath,
        RunSelTooMany, RunSelTooLong, RunSelPercent, RunSelNotProg, SameExtNone, WtMissing, TabSamePane, CloudNotSynced, CloudNoPlace,
        ColsHere, ColsDetails, ColsBusy, GroupByHere, OpenWithNone, OpenWithTooMany, OpenWithNoApp,
    ]
};

// (English, Korean), one line each; {name} is the path, name or drive the text is about.
pub(crate) fn fail_pair(kind: Fail) -> (&'static str, &'static str) {
    match kind {
        Fail::AddrNotFound => ("No folder, file or command named '{name}' · check the spelling", "'{name}' 폴더·파일·명령을 찾을 수 없음 · 철자를 확인하세요"),
        Fail::AddrMake => ("No folder '{name}' yet · press Enter again to make it and go there", "'{name}' 폴더 없음 · Enter를 한 번 더 누르면 만들고 엶"),
        Fail::AddrQuotes => ("The quotes in the address don't pair up", "주소의 따옴표 짝이 맞지 않음"),
        Fail::AddrCantOpen => ("Can't open '{name}'", "'{name}'을(를) 열 수 없음"),
        Fail::AddrElevateCancelled => ("Not run: administrator permission was declined", "실행 안 함: 관리자 권한 요청을 거절함"),
        Fail::FolderCantOpen => ("Can't open {name} · it may be gone or not connected", "{name}을(를) 열 수 없음 · 없어졌거나 연결되지 않았을 수 있음"),
        Fail::LastTab => ("The last tab can't be closed", "마지막 탭은 닫을 수 없음"),
        Fail::NoClosedTab => ("No closed tab or pane to reopen", "닫은 탭이나 패널이 없음"),
        Fail::NoClosedPane => ("No closed pane to reopen", "닫은 패널이 없음"),
        Fail::DriveCantOpen => ("Drive {name} has no disc or can't be opened", "{name} 드라이브에 디스크가 없거나 열 수 없음"),
        Fail::DriveLocked => ("Drive {name} is locked by BitLocker · unlock it in File Explorer first", "{name} 드라이브가 BitLocker로 잠겨 있음 · 파일 탐색기에서 먼저 잠금을 푸세요"),
        Fail::SortHere => ("This sort isn't available here", "여기서는 이 정렬을 쓸 수 없음"),
        Fail::ViewHere => ("This view isn't available here", "여기서는 이 보기를 쓸 수 없음"),
        Fail::ColsHere => ("This column can't be changed here", "여기서는 이 열을 바꿀 수 없음"),
        Fail::ColsDetails => ("Columns show only in Details view · Ctrl+Shift+6 switches to it", "열은 자세히 보기에서만 보임 · Ctrl+Shift+6으로 바꾸기"),
        Fail::ColsBusy => ("The columns are still settling · try again in a moment", "열이 아직 자리 잡는 중 · 잠시 뒤 다시 해 보세요"),
        Fail::GroupByHere => ("This list can't be grouped here", "여기서는 묶어 볼 수 없음"),
        Fail::PaneMin => ("The pane on that side is already at its smallest", "그쪽 패널이 이미 최소 크기임"),
        Fail::NoBorder => ("No pane border to move that way", "그 방향으로는 옮길 패널 경계가 없음"),
        Fail::GroupEmpty => ("Select the items to group first", "묶을 항목을 먼저 고르세요"),
        Fail::GroupTooMany => ("Too many items to group (over 10,000)", "묶을 항목이 너무 많음 (1만 개 초과)"),
        Fail::GroupCant => ("These items can't be grouped into a folder here", "이 항목들은 여기서 폴더로 묶을 수 없음"),
        Fail::GroupBusy => ("Already grouping · wait until it's done", "이미 묶는 중 · 끝날 때까지 기다리세요"),
        Fail::UngroupEmpty => ("Select the folders to take apart first", "풀 폴더를 먼저 고르세요"),
        Fail::UngroupCant => ("Only folders right in this folder can be taken apart · no files, links or junctions", "이 폴더 바로 아래의 폴더만 풀 수 있음 · 파일·링크·정션 제외"),
        Fail::UngroupBusy => ("Already taking folders apart · wait until it's done", "이미 폴더를 푸는 중 · 끝날 때까지 기다리세요"),
        Fail::NewFileHere => ("Can't make a file in this place", "이 위치에는 파일을 만들 수 없음"),
        Fail::NewFolder => ("Couldn't make a new folder", "새 폴더를 만들지 못함"),
        Fail::SendChanged => ("Not sent · that pane now shows another folder", "보내지 않음 · 그 패널이 다른 폴더로 바뀌었음"),
        Fail::SendCant => ("Can't send there", "그곳으로는 보낼 수 없음"),
        Fail::PatternEmpty => ("Type a pattern first, e.g. *.jpg", "패턴을 먼저 입력하세요 (예: *.jpg)"),
        Fail::PatternCond => ("Can't read '{name}' · use >10MB, <500KB, <7d, >2w", "'{name}'을(를) 읽을 수 없음 · >10MB, <500KB, <7d, >2w 처럼"),
        Fail::StampEmpty => ("Select the items to make dated copies of first", "날짜 붙인 사본을 만들 항목을 먼저 고르세요"),
        Fail::StampTooMany => ("Too many items to copy (over 10,000)", "사본을 만들 항목이 너무 많음 (1만 개 초과)"),
        Fail::StampCant => ("Dated copies can't be made of these items here", "이 항목들은 여기서 날짜 붙인 사본을 만들 수 없음"),
        Fail::StampBusy => ("Already making copies · wait until it's done", "이미 사본을 만드는 중 · 끝날 때까지 기다리세요"),
        Fail::EditNone => ("No text file to edit · folders and binary files (programs, archives …) aren't opened", "편집할 글자 파일이 없음 · 폴더와 이진 파일(프로그램·압축 파일 등)은 열지 않음"),
        Fail::EditOnline => ("Online-only files are skipped · keep them on this device first", "온라인 전용 파일은 건너뜀 · 먼저 이 장치에 내려받으세요"),
        Fail::OpenWithNone => ("No file to open with an app · pick a file first (not a folder)", "앱으로 열 파일이 없음 · 폴더가 아닌 파일을 먼저 고르세요"),
        Fail::OpenWithTooMany => ("Not opened: too many files for one app (over 15)", "열지 않음: 한 앱으로 열기엔 파일이 너무 많음 (15개 초과)"),
        Fail::OpenWithNoApp => ("Windows suggests no app for this file type · pick just one file to choose any app", "이 형식에 추천되는 앱이 없음 · 파일을 하나만 고르면 다른 앱을 고를 수 있음"),
        Fail::DragCant => ("This place can't be dragged out · drag a folder from the file list instead", "이 위치는 끌어 낼 수 없음 · 파일 목록에서 폴더를 끌어 보세요"),
        Fail::ClipNoPath => ("No folder or file path on the clipboard · copy a path, then Ctrl+Shift+V", "클립보드에 폴더·파일 경로가 없음 · 경로를 복사한 뒤 Ctrl+Shift+V"),
        Fail::CloudNotSynced => ("This link's folder isn't in a folder OneDrive syncs to this PC · works only for a library synced whole", "이 링크의 폴더를 이 PC의 OneDrive 동기화 폴더에서 찾지 못함 · 라이브러리 전체를 동기화한 경우만 됨"),
        Fail::CloudNoPlace => ("This sharing link doesn't say where the file is · open its folder in the browser and copy that address", "이 공유 링크에는 파일 위치가 없음 · 브라우저에서 연 폴더의 주소를 복사해 보세요"),
        Fail::DlgBusy => ("The dialog isn't responding · try again in a moment", "대화 상자가 응답하지 않음 · 잠시 뒤 다시 해 보세요"),
        Fail::ExplorerCant => ("Couldn't open {name} in Explorer · it may be gone or not connected", "{name}을(를) 탐색기에서 열지 못함 · 없어졌거나 연결되지 않았을 수 있음"),
        Fail::SessionCantSave => ("Couldn't save the session '{name}'", "세션 '{name}'을(를) 저장하지 못함"),
        Fail::NotLink => ("Not a shortcut or link · pick a .lnk file, a symbolic link or a junction", "바로 가기·링크가 아님 · .lnk 파일·심볼릭 링크·정션을 고르세요"),
        Fail::LinkNoPath => ("'{name}' is a shortcut with no file location (Control Panel, an app …)", "'{name}'은(는) 파일 위치가 없는 바로 가기 (제어판·앱 등)"),
        Fail::TabNoMatch => ("No folder or file here starts with '{name}'", "여기에 '{name}'(으)로 시작하는 폴더·파일이 없음"),
        Fail::TabSlow => ("The folder isn't responding · couldn't complete the name", "폴더가 응답하지 않아 자동완성하지 못함"),
        Fail::TabEmpty => ("No folder or file here to fill in", "여기에 채울 폴더·파일이 없음"),
        Fail::RunSelNone => ("Not run: select the files to hand to '{name}' first", "실행 안 함: '{name}'에 넘길 파일을 먼저 고르세요"),
        Fail::RunSelNoPath => ("Not run: none of the selected items has a file path (inside a ZIP, This PC …)", "실행 안 함: 고른 항목에 파일 경로가 없음 (압축 파일 안·내 PC 등)"),
        Fail::RunSelTooMany => ("Not run: too many files for one command (over 500)", "실행 안 함: 한 명령에 넘기기엔 파일이 너무 많음 (500개 초과)"),
        Fail::RunSelTooLong => ("Not run: the selected paths are too long for one command line", "실행 안 함: 고른 경로가 한 명령줄에 넣기엔 너무 김"),
        Fail::RunSelPercent => ("Not run: a selected path has % in it, which the batch file '{name}' would misread", "실행 안 함: 고른 경로에 %가 있어 배치 파일 '{name}'이(가) 잘못 읽을 수 있음"),
        Fail::RunSelNotProg => ("Not run: '{name}' is not a program · Ctrl+Enter hands the files to a program or script", "실행 안 함: '{name}'은(는) 프로그램이 아님 · Ctrl+Enter는 고른 파일을 프로그램·스크립트에 넘김"),
        Fail::SameExtNone => ("No focused item to match · move to a file in the list first", "기준이 될 포커스 항목이 없음 · 먼저 목록에서 파일로 옮기세요"),
        Fail::WtMissing => ("Windows Terminal isn't installed · get it from the Microsoft Store", "Windows 터미널이 설치돼 있지 않습니다 · Microsoft Store에서 받으세요"),
        Fail::TabSamePane => ("This tab is in this pane already · pick another pane", "이미 이 패널의 탭임 · 다른 패널을 고르세요"),
        Fail::SessionKept => ("Couldn't save the session '{name}' · the saved file is unchanged", "세션 '{name}'을(를) 저장하지 못함 · 저장돼 있던 파일은 그대로입니다"),
    }
}

// The text for `kind` with `arg` (cut to 80 characters, by char: never inside a Korean letter) in place of {name}.
pub(crate) fn fail_text(kind: Fail, arg: &str, ko: bool) -> String {
    let (en, k) = fail_pair(kind);
    let arg: String = arg.split(['\r', '\n']).next().unwrap_or_default().trim().to_string();
    let arg = if arg.chars().count() > 80 { arg.chars().take(79).chain(['…']).collect() } else { arg };
    if ko { k } else { en }.replace("{name}", &arg)
}

// A beep with its reason in the status line (read out like any note). Not from inside app(): warn_note borrows it.
pub(crate) unsafe fn warn(text: String) {
    _ = MessageBeep(MB_ICONWARNING);
    warn_note(text, 5);
}

// A failure's reason for `secs` seconds in the status line's warning chip (note_is_warn); the caller beeps.
pub(crate) unsafe fn warn_note(text: String, secs: u64) {
    app(|a| put_warn(a, text, secs));
    update_status();
}

// The same inside an app() borrow: the note and its warning mark share one end time, so any later note
// (another end time) shows plain again.
pub(crate) fn put_warn(a: &mut App, text: String, secs: u64) {
    let until = Instant::now() + Duration::from_secs(secs);
    a.note = Some((text, until));
    a.note_warn = Some(until);
    a.lost = 0; // a "Not found" note right after starts its own count
}

pub(crate) unsafe fn fail(kind: Fail, arg: &str) {
    warn(fail_text(kind, arg, KO.load(Ordering::Relaxed)));
}

// Calls `each` for every item in the view with redraw off; true = that item changed. None: over SEND_MAX,
// nothing touched (and the status line says so).
pub(crate) unsafe fn bulk_select(fv: &IFolderView2, mut each: impl FnMut(i32) -> bool) -> Option<usize> {
    let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
    if n as u32 > SEND_MAX {
        set_note(tr("Too many items to match (over 10,000)", "항목이 너무 많아 선택하지 않음 (1만 개 초과)").into());
        return None;
    }
    _ = fv.SetRedraw(false);
    let done = (0..n).filter(|&k| each(k)).count();
    _ = fv.SetRedraw(true);
    Some(done)
}

// ---------- the same over SEND_MAX items: a part at a time, the window never held up (Num+ / Num−, Alt+Num+ / Alt+Num−) ----------

const BULK_MS: u64 = 12; // looked at per tick
const BULK_NOTE: Duration = Duration::from_millis(250); // between two updates of the progress line
const BULK_AGAIN: u8 = 3; // passes started over because the list changed

/// The list between two parts: how many items, how many selected, the focused one (-1: none).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct BulkSeen {
    items: i32,
    sel: i32,
    focus: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum BulkNext {
    Go,
    Again, // from the first item: what was looked at isn't where it was
    End,
    Quiet, // the pane or its folder is gone
    User,  // the selection was changed by hand
    Busy,  // the list changed once too often
}

/// What the next part does. was: the list as the last part left it; there: the last item looked at is still at `at` - 1.
/// Selected items that went with items gone from the list are the list's change; any other change of the selection is
/// the user's. Items that only joined after `at` are simply reached later.
fn bulk_next(gone: bool, was: BulkSeen, now: BulkSeen, at: i32, there: bool, again: u8) -> BulkNext {
    let (lost, off) = (was.items - now.items, was.sel - now.sel);
    let picked = off != 0 && !(0 < off && off <= lost);
    let moved = now.focus != was.focus && lost == 0 && there;
    if gone || now.items <= 0 {
        BulkNext::Quiet
    } else if picked || moved {
        BulkNext::User
    } else if !there {
        if again < BULK_AGAIN { BulkNext::Again } else { BulkNext::Busy }
    } else if at >= now.items {
        BulkNext::End
    } else {
        BulkNext::Go
    }
}

/// How far it is. real: `n` counts only items that changed, so a new pass adds to it; else it counts every match anew.
#[derive(Default)]
struct BulkWalk {
    at: i32,
    n: usize,
    again: u8,
    real: bool,
    was: BulkSeen,
    last: Option<String>, // the parsing name of the item before `at`
}

impl BulkWalk {
    fn next(&mut self, gone: bool, now: BulkSeen, there: bool) -> BulkNext {
        let next = bulk_next(gone, self.was, now, self.at, there, self.again);
        if next == BulkNext::Again {
            (self.at, self.last, self.again) = (0, None, self.again + 1);
            if !self.real {
                self.n = 0;
            }
        }
        next
    }

    fn part(&mut self, items: i32, mut each: impl FnMut(i32) -> bool, more: impl Fn() -> bool) {
        while self.at < items {
            self.n += usize::from(each(self.at));
            self.at += 1;
            if !more() {
                break;
            }
        }
    }
}

type BulkEach = Box<dyn FnMut(&IFolderView2, i32) -> bool>;

struct Bulk {
    pane: HWND, // its number changes when panes swap
    path: String,
    what: String,
    desel: bool,
    walk: BulkWalk,
    note: String,
    noted: Instant,
    each: BulkEach,
    said: Box<dyn FnOnce(usize)>, // told at the end, with how many
}

thread_local! {
    static BULK: RefCell<Option<Bulk>> = const { RefCell::new(None) };
}

pub(crate) fn bulk_note(ko: bool, what: &str, desel: bool, pct: i64) -> String {
    match (ko, desel) {
        (true, false) => format!("{what} 고르는 중 {pct}% · Esc로 멈춤"),
        (true, true) => format!("{what} 선택 해제 중 {pct}% · Esc로 멈춤"),
        (false, false) => format!("Selecting {what} · {pct}% · Esc stops"),
        (false, true) => format!("Deselecting {what} · {pct}% · Esc stops"),
    }
}

fn bulk_stop_note(ko: bool, n: usize, desel: bool) -> String {
    let n = group_digits(n as u64);
    match (ko, desel) {
        (true, false) => format!("멈춤: 지금까지 {n}개 선택"),
        (true, true) => format!("멈춤: 지금까지 {n}개 선택 해제"),
        (false, false) => format!("Stopped: {n} selected so far"),
        (false, true) => format!("Stopped: {n} deselected so far"),
    }
}

unsafe fn bulk_seen(fv: &IFolderView2) -> BulkSeen {
    let n = |what| fv.ItemCount(what).unwrap_or(0).max(0);
    BulkSeen { items: n(SVGIO_ALLVIEW), sel: n(SVGIO_SELECTION), focus: fv.GetFocusedItem().unwrap_or(-1) }
}

unsafe fn bulk_many(fv: &IFolderView2) -> bool {
    fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0) as u32 > SEND_MAX
}

// Starts it on pane i's view, in place of one still running; TIMER_BULK does the rest.
unsafe fn bulk_start(i: usize, fv: &IFolderView2, what: String, desel: bool, real: bool, each: BulkEach, said: Box<dyn FnOnce(usize)>) {
    let Some((main, pane, path)) = app(|a| Some((a.main, a.panes.get(i)?.as_ref()?.hwnd, a.s.paths[i].clone()))) else { return };
    let note = bulk_note(KO.load(Ordering::Relaxed), &what, desel, 0);
    let walk = BulkWalk { real, was: bulk_seen(fv), ..Default::default() };
    BULK.set(Some(Bulk { pane, path, what, desel, walk, note: note.clone(), noted: Instant::now(), each, said }));
    set_progress_note(note);
    SetTimer(Some(main), TIMER_BULK, USER_TIMER_MINIMUM, None);
}

// TIMER_BULK: the next part, or the end.
pub(crate) unsafe fn bulk_tick(main: HWND) {
    if !IsWindowEnabled(main).as_bool() {
        return bulk_halt(main); // a dialog is up (Delete's question): nothing more is picked behind it
    }
    // taken out meanwhile: the shell may call back in
    let Some(mut j) = BULK.take() else {
        _ = KillTimer(Some(main), TIMER_BULK);
        return;
    };
    let i = app(|a| {
        let here = |k: usize| a.panes[k].as_ref().is_some_and(|p| p.hwnd == j.pane && !p.stale && p.loading.is_none());
        (0..a.s.panes()).find(|&k| here(k) && a.s.paths[k] == j.path)
    });
    let fv = i.and_then(|i| view_of::<IFolderView2>(i));
    let now = fv.as_ref().map(|fv| bulk_seen(fv)).unwrap_or_default();
    let there = j.walk.last.is_none() || fv.as_ref().and_then(|fv| name_at(fv, j.walk.at as usize - 1)) == j.walk.last;
    let next = j.walk.next(fv.is_none(), now, there);
    let ko = KO.load(Ordering::Relaxed);
    if let (BulkNext::Go | BulkNext::Again, Some(fv)) = (next, fv) {
        let since = Instant::now();
        _ = fv.SetRedraw(false);
        j.walk.part(now.items, |k| (j.each)(&fv, k), || since.elapsed() < Duration::from_millis(BULK_MS));
        _ = fv.SetRedraw(true);
        j.walk.last = name_at(&fv, j.walk.at as usize - 1);
        j.walk.was = bulk_seen(&fv);
        let due = j.noted.elapsed() >= BULK_NOTE;
        if due {
            let pct = (j.walk.at as i64 * 100 / now.items as i64).min(99);
            (j.note, j.noted) = (bulk_note(ko, &j.what, j.desel, pct), Instant::now());
        }
        let note = j.note.clone();
        BULK.set(Some(j));
        SetTimer(Some(main), TIMER_BULK, USER_TIMER_MINIMUM, None);
        if due {
            set_progress_note(note);
        }
        return;
    }
    _ = KillTimer(Some(main), TIMER_BULK);
    match next {
        BulkNext::End => (j.said)(j.walk.n),
        BulkNext::User => set_note(tr("Stopped: the selection was changed", "멈춤: 선택이 바뀜").into()),
        BulkNext::Busy => warn(format!("{} · {}", bulk_stop_note(ko, j.walk.n, j.desel), tr("the list keeps changing", "목록이 계속 바뀜"))),
        _ => drop_note(&j.note),
    }
}

// Stops it where it is and says how far it got.
unsafe fn bulk_halt(main: HWND) {
    _ = KillTimer(Some(main), TIMER_BULK);
    if let Some(j) = BULK.take() {
        set_note(bulk_stop_note(KO.load(Ordering::Relaxed), j.walk.n, j.desel));
    }
}

/// Esc or Del in pane i's list: one running there stops. False: none is.
pub(crate) unsafe fn bulk_stop(i: usize) -> bool {
    let Some(h) = BULK.with_borrow(|j| j.as_ref().map(|j| j.pane)) else { return false };
    let (main, here) = app(|a| (a.main, a.panes.get(i).and_then(Option::as_ref).is_some_and(|p| p.hwnd == h)));
    if here {
        bulk_halt(main);
    }
    here
}

// A size or age piece of the select box (XYplorer's size:/age: selection filter, Directory Opus' advanced select).
// Sizes in bytes; ages in FILETIME's 100 ns steps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Cond {
    Bigger(u64),
    Smaller(u64),
    Older(u64),  // modified longer ago than this
    Newer(u64),  // modified within this
}

const HOUR: u64 = 3600 * 10_000_000;

// `t` starts with '<' or '>'. ">10MB", "<1.5gb", "<7d", "> 2 w": a number (digits and one '.') and a unit, B/KB/MB/GB/TB (1024 steps, as the
// status line) or h/d/w. No unit, a bare "m" (minutes? months? MB?), signs, "1e3", "inf": None, nothing guessed.
fn parse_cond(t: &str) -> Option<Cond> {
    let (op, rest) = t.split_at(1);
    let rest = rest.trim_start();
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
    let (num, unit) = rest.split_at(end);
    if !num.contains(|c: char| c.is_ascii_digit()) || num.matches('.').count() > 1 {
        return None;
    }
    let num: f64 = num.parse().ok()?;
    let k = 1024u64;
    let (mult, age) = match unit.trim().to_ascii_lowercase().as_str() {
        "b" => (1, false),
        "kb" => (k, false),
        "mb" => (k * k, false),
        "gb" => (k * k * k, false),
        "tb" => (k * k * k * k, false),
        "h" => (HOUR, true),
        "d" => (24 * HOUR, true),
        "w" => (7 * 24 * HOUR, true),
        _ => return None,
    };
    let v = (num * mult as f64).min(u64::MAX as f64) as u64; // `as` keeps it in u64 (and rounds down)
    Some(match (op == ">", age) {
        (true, false) => Cond::Bigger(v),
        (false, false) => Cond::Smaller(v),
        (true, true) => Cond::Older(v),
        (false, true) => Cond::Newer(v),
    })
}

// The select box's text: the name pattern (filter_spec of the pieces that aren't conditions) and the conditions,
// pieces starting with '<' or '>' (neither can be in a Windows file name, so no pattern reads differently).
// Err: the first condition that can't be read, or has a '!' before it (that leaves out names only).
pub(crate) fn parse_match(text: &str) -> std::result::Result<(String, Vec<Cond>), String> {
    let (mut names, mut conds) = (Vec::new(), Vec::new());
    for part in text.split(';').map(str::trim) {
        if part.starts_with(['<', '>']) {
            conds.push(parse_cond(part).ok_or_else(|| part.to_string())?);
        } else if part.trim_start_matches(['!', ' ']).starts_with(['<', '>']) {
            return Err(part.to_string());
        } else {
            names.push(part);
        }
    }
    Ok((filter_spec(&names.join(";")), conds))
}

// One condition against a file's size and date modified (FILETIME, UTC like `now`); a value not read (or a zero
// date) never matches. A date after `now` counts as just modified: never "older than".
pub(crate) fn cond_ok(c: Cond, size: Option<u64>, time: Option<u64>, now: u64) -> bool {
    let age = time.filter(|&t| t != 0).map(|t| now.saturating_sub(t));
    match c {
        Cond::Bigger(b) => size.is_some_and(|s| s > b),
        Cond::Smaller(b) => size.is_some_and(|s| s < b),
        Cond::Older(d) => age.is_some_and(|a| a > d),
        Cond::Newer(d) => age.is_some_and(|a| a < d),
    }
}

// Enter in the box (Shift+Enter: the other mode). Files and ZIPs whose name matches (and every condition);
// folders are left alone.
pub(crate) unsafe fn run_match(flip: bool) {
    let Some((h, edit, i, path, desel)) = app(|a| a.matcher.as_ref().map(|m| (m.h, m.edit, m.pane, m.path.clone(), m.desel))) else { return };
    let desel = desel != flip;
    let fv = view_of::<IFolderView2>(i).filter(|_| app(|a| i < a.s.panes() && a.s.paths[i] == path));
    let Some(fv) = fv else {
        _ = MessageBeep(MB_ICONWARNING); // pane gone or moved on since the box opened
        _ = DestroyWindow(h);
        focus_view(app(|a| a.s.active));
        return;
    };
    let text = text_of(edit).trim().to_string();
    let (spec, conds) = match parse_match(&text) {
        Ok(v) => v,
        Err(bad) => return fail(Fail::PatternCond, &bad),
    };
    if spec.is_empty() && conds.is_empty() {
        fail(Fail::PatternEmpty, "");
        return;
    }
    app(|a| a.match_last = text.clone());
    let need_size = conds.iter().any(|c| matches!(c, Cond::Bigger(_) | Cond::Smaller(_)));
    let need_time = conds.iter().any(|c| matches!(c, Cond::Older(_) | Cond::Newer(_)));
    let ft = GetSystemTimeAsFileTime();
    let now = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    let mut first = !desel;
    let mut each = move |fv: &IFolderView2, k: i32| {
        let Ok(it) = fv.GetItem::<IShellItem>(k) else { return false };
        let attr = it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).unwrap_or_default().0;
        if real_folder(attr) {
            return false;
        }
        // conditions only: every file; an empty spec would match nothing
        if !spec.is_empty() {
            let Ok(name) = it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).map(|p| pwstr(p)) else { return false };
            if !spec_takes(&spec, &name, false) {
                return false;
            }
        }
        // the properties the view already holds, read only when a condition asks (and the name matched)
        if !conds.is_empty() {
            use windows::Win32::Storage::EnhancedStorage::{PKEY_DateModified, PKEY_Size};
            let Ok(it2) = it.cast::<IShellItem2>() else { return false };
            let size = if need_size { it2.GetUInt64(&PKEY_Size).ok() } else { None };
            let time = if need_time { it2.GetFileTime(&PKEY_DateModified).ok().map(|t| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64) } else { None };
            if !conds.iter().all(|&c| cond_ok(c, size, time, now)) {
                return false;
            }
        }
        let flags = match (desel, first) {
            (true, _) => SVSI_DESELECT.0,
            (false, true) => SVSI_SELECT.0 | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0,
            (false, false) => SVSI_SELECT.0,
        };
        let ok = fv.SelectItem(k, flags as u32).is_ok();
        first &= !ok;
        ok
    };
    let what = text.clone();
    let said = move |n: usize| {
        let ko = KO.load(Ordering::Relaxed);
        if n == 0 {
            return warn(if ko { format!("맞는 파일 없음: {text}") } else { format!("No match: {text}") });
        }
        let n = group_digits(n as u64);
        set_note(match (ko, desel) {
            (true, false) => format!("{text} {n}개 선택"),
            (true, true) => format!("{text} {n}개 선택 해제"),
            (false, false) => format!("Selected {n} · {text}"),
            (false, true) => format!("Deselected {n} · {text}"),
        });
    };
    if bulk_many(&fv) {
        _ = DestroyWindow(h);
        focus_view(i);
        return bulk_start(i, &fv, what, desel, false, Box::new(each), Box::new(said));
    }
    let Some(n) = bulk_select(&fv, |k| each(&fv, k)) else { return };
    if n > 0 {
        _ = DestroyWindow(h);
        focus_view(i);
    }
    said(n);
}

// Num*: every visible item, folders too, flips its selection.
pub(crate) unsafe fn invert_selection(i: usize) {
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    let n = bulk_select(&fv, |k| {
        let Ok(pidl) = fv.Item(k) else { return false };
        let state = fv.GetSelectionState(pidl);
        CoTaskMemFree(Some(pidl as _));
        let Ok(state) = state else { return false };
        let flag = if state & SVSI_SELECT.0 as u32 != 0 { SVSI_DESELECT } else { SVSI_SELECT };
        fv.SelectItem(k, flag.0 as u32).is_ok()
    });
    if let Some(n) = n {
        set_note(if KO.load(Ordering::Relaxed) { format!("선택 반전 ({n}개)") } else { format!("Selection inverted ({n})") });
    }
}

// ---------- Alt+Num+ / Alt+Num−: the focused item's extension (Total Commander's Select / Unselect Current Extension) ----------

/// What Alt+Num+ / Alt+Num− group by: a real folder None (every folder goes together), else the extension in lower
/// case, "" for none. A name whose only '.' leads it (".gitignore") has none; "a.tar.gz" is "gz".
pub(crate) fn ext_key(name: &str, folder: bool) -> Option<String> {
    if folder {
        return None;
    }
    Some(match name.rfind('.') {
        Some(d) if d > 0 => name[d + 1..].to_lowercase(),
        _ => String::new(),
    })
}

// What the status line calls the group: "*.jpg", files with no extension, folders.
fn ext_what(key: Option<&str>, ko: bool) -> String {
    match (key, ko) {
        (None, false) => "folders".into(),
        (None, true) => "폴더".into(),
        (Some(""), false) => "files with no extension".into(),
        (Some(""), true) => "확장명 없는 파일".into(),
        (Some(e), _) => format!("*.{e}"),
    }
}

/// The status line after Alt+Num+ / Alt+Num−: `n` items of the group selected / deselected.
pub(crate) fn same_ext_note(ko: bool, key: Option<&str>, n: usize, desel: bool) -> String {
    let (what, n) = (ext_what(key, ko), group_digits(n as u64));
    match (ko, desel) {
        (true, false) => format!("{what} {n}개 선택"),
        (true, true) => format!("{what} {n}개 선택 해제"),
        (false, false) => format!("Selected {n} · {what}"),
        (false, true) => format!("Deselected {n} · {what}"),
    }
}

/// Alt+Num− with none of the group selected: nothing changed.
pub(crate) fn same_ext_none_note(ko: bool, key: Option<&str>) -> String {
    let what = ext_what(key, ko);
    if ko { format!("선택 해제할 항목 없음 · {what}") } else { format!("Nothing to deselect · {what}") }
}

// Alt+Num+ (desel: Alt+Num−) in pane i: every item with the focused one's extension (real folders: every folder) is
// added to the selection (taken out of it); the rest of the selection and the focus stay as they are. The parsing
// name is read, so hidden extensions don't matter; a ZIP counts as a file.
pub(crate) unsafe fn select_same_ext(i: usize, desel: bool) {
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    let key_of = |fv: &IFolderView2, k: i32| -> Option<Option<String>> {
        let it = fv.GetItem::<IShellItem>(k).ok()?;
        let folder = real_folder(it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).unwrap_or_default().0);
        let name = if folder { String::new() } else { pwstr(it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok()?) };
        Some(ext_key(&name, folder))
    };
    let Some(want) = fv.GetFocusedItem().ok().filter(|&k| k >= 0).and_then(|k| key_of(&fv, k)) else { return fail(Fail::SameExtNone, "") };
    // the keys compared as they are (no PathMatchSpec): an extension with '[' or ';' in it matches only itself.
    // Alt+Num− counts only what it takes out; no SVSI_FOCUSED / SVSI_ENSUREVISIBLE, so the list doesn't jump.
    let flag = if desel { SVSI_DESELECT } else { SVSI_SELECT };
    let key = want.clone();
    let each = move |fv: &IFolderView2, k: i32| key_of(fv, k).is_some_and(|x| x == want) && (!desel || is_selected(fv, k) == Some(true)) && fv.SelectItem(k, flag.0 as u32).is_ok();
    let what = ext_what(key.as_deref(), KO.load(Ordering::Relaxed));
    let said = move |n: usize| {
        let ko = KO.load(Ordering::Relaxed);
        if n == 0 && desel {
            return warn(same_ext_none_note(ko, key.as_deref()));
        }
        if n == 0 {
            _ = MessageBeep(MB_ICONWARNING); // the view took none of them (the focused one matches itself)
            return;
        }
        set_note(same_ext_note(ko, key.as_deref(), n, desel));
    };
    if bulk_many(&fv) {
        return bulk_start(i, &fv, what, desel, desel, Box::new(each), Box::new(said));
    }
    if let Some(n) = bulk_select(&fv, |k| each(&fv, k)) {
        said(n);
    }
}

// ---------- Alt+Num*: files named like the selected ones but for the extension (RAW + JPG + XMP, a video and its
// subtitles; Total Commander's "Select all with same name") ----------

pub(crate) const ID_PAIRS: usize = 1193; // ⇄ menu (1192 is ID_DOCCMP)

/// What Alt+Num* pairs files by: the whole path in lower case without its extension (ext_key's rule: a leading '.'
/// is none), so files of different folders never pair. A photo sidecar's or a subtitle's inner extension or
/// language ("IMG_1.CR3.xmp", "movie.ko.srt") adds the key without that too; two files pair when any key is shared.
pub(crate) fn pair_keys(path: &str) -> Vec<String> {
    let p = path.to_lowercase();
    let name = p.rfind(['\\', '/']).map_or(0, |d| d + 1);
    let dot = |end: usize| p[name..end].rfind('.').filter(|&d| d > 0).map(|d| name + d);
    let Some(outer) = dot(p.len()) else { return vec![p] };
    let mut keys = vec![p[..outer].to_string()];
    if let Some(inner) = dot(outer) {
        let mid = &p[inner + 1..outer];
        let two = match &p[outer + 1..] {
            "xmp" | "pp3" | "dop" => mid.contains(char::is_alphabetic), // not "v1.2.xmp"
            "srt" | "smi" | "ass" | "vtt" => matches!(mid, "ko" | "kor" | "en" | "eng" | "ja" | "jpn" | "zh" | "chi"),
            _ => false,
        };
        if two {
            keys.push(p[..inner].to_string());
        }
    }
    keys
}

/// The status line after Alt+Num*: `n` files added, `all` items selected now.
pub(crate) fn pairs_note(ko: bool, n: usize, all: usize, filtered: bool) -> String {
    let filter = clipsel_filter(ko, filtered);
    match (ko, n) {
        (true, _) => format!("짝 파일 {n}개 더 선택 · 모두 {all}개{filter}"),
        (false, 1) => format!("Added 1 matching file · {all} selected{filter}"),
        (false, _) => format!("Added {n} matching files · {all} selected{filter}"),
    }
}

/// Alt+Num* with nothing to add; the filter may be what hides it.
pub(crate) fn pairs_none_note(ko: bool, filtered: bool) -> String {
    let none = if ko { "더할 짝 파일 없음 (이름이 같고 확장명만 다른 파일)" } else { "No matching files to add (same name, another extension)" };
    none.to_string() + clipsel_filter(ko, filtered)
}

// Alt+Num* (or the ⇄ menu's #) in pane i: every file that pairs with a selected one (none selected: with the focused
// one, selected too when it has a pair) is added to the selection. The rest of it, the focus and the scroll stay.
pub(crate) unsafe fn select_pairs(i: usize) {
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    if fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0) as u32 > SEND_MAX {
        _ = bulk_select(&fv, |_| false); // touches nothing: only says why
        return;
    }
    let file_keys = |it: IShellItem| -> Option<Vec<String>> {
        if real_folder(it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).unwrap_or_default().0) {
            return None;
        }
        let path = it.GetDisplayName(SIGDN_FILESYSPATH).or_else(|_| it.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)).ok()?;
        Some(pair_keys(&pwstr(path)))
    };
    let ko = KO.load(Ordering::Relaxed);
    let none = || warn(pairs_none_note(ko, narrowed(i)));
    let picked = fv.ItemCount(SVGIO_SELECTION).unwrap_or(0) > 0;
    let focus = if picked { None } else { fv.GetFocusedItem().ok().filter(|&k| k >= 0) };
    let keys: std::collections::HashSet<String> = if picked {
        let Ok(arr) = fv.GetSelection(false) else { return none() };
        (0..arr.GetCount().unwrap_or(0)).filter_map(|k| file_keys(arr.GetItemAt(k).ok()?)).flatten().collect()
    } else {
        // a folder in focus, or nothing: no file to go by
        let Some(own) = focus.and_then(|k| file_keys(fv.GetItem(k).ok()?)) else { return fail(Fail::SameExtNone, "") };
        own.into_iter().collect()
    };
    if keys.is_empty() {
        return none(); // only folders selected
    }
    let pairs = |k: i32| fv.GetItem(k).ok().and_then(file_keys).is_some_and(|own| own.iter().any(|x| keys.contains(x)));
    let add = |k: i32| fv.SelectItem(k, SVSI_SELECT.0 as u32).is_ok();
    let Some(n) = bulk_select(&fv, |k| Some(k) != focus && is_selected(&fv, k) == Some(false) && pairs(k) && add(k)) else { return };
    if n == 0 {
        return none();
    }
    if let Some(k) = focus {
        add(k);
    }
    let all = fv.ItemCount(SVGIO_SELECTION).unwrap_or(0).max(0) as usize;
    set_note(pairs_note(ko, n, all, narrowed(i)));
}

// ---------- Num/: the earlier selection back (Total Commander's / Directory Opus's "Restore selection") ----------

pub(crate) const ID_RESTORE: usize = 1158; // ⇄ menu (1155–1157 are ID_PHOTO's)
pub(crate) const PREV_PER_DIR: usize = 2; // two per folder: the one just lost and the one before, so Num/ goes back and forth
pub(crate) const PREV_DIRS: usize = 16;
const PREV_PATHS: usize = 20_000; // in all folders; the oldest selections go first

// The same items, in any order and case (the view hands them back in its own order).
pub(crate) fn same_sel(a: &[String], b: &[String]) -> bool {
    if a == b {
        return true;
    }
    if a.len() != b.len() {
        return false;
    }
    let set: std::collections::HashSet<String> = a.iter().map(|p| p.to_lowercase()).collect();
    b.iter().all(|p| set.contains(&p.to_lowercase()))
}

// Every item of `a` is also in `b` (any order and case): a selection being grown by Ctrl+click or Shift+arrow.
pub(crate) fn sub_sel(a: &[String], b: &[String]) -> bool {
    if a.len() > b.len() {
        return false;
    }
    let set: std::collections::HashSet<String> = b.iter().map(|p| p.to_lowercase()).collect();
    a.iter().all(|p| set.contains(&p.to_lowercase()))
}

// A selection the status line lets go of (deselected, replaced, its pane or folder left) is kept, newest first:
// not one item (the click that entered a folder must not push out a real choice), not a partial one (over 10k items,
// items with no path), not the same items as `now` (the selection taking its place), each only once per folder.
// Two per folder, 16 folders, 20k paths in all.
pub(crate) fn remember_sel(mem: &mut Vec<(String, Vec<String>)>, dir: &str, s: Sel, now: &[String]) {
    if s.paths.len() < 2 || s.partial || same_sel(&s.paths, now) {
        return;
    }
    mem.retain(|(d, p)| !(same_dir(d, dir) && same_sel(p, &s.paths)));
    mem.insert(0, (dir.to_string(), s.paths));
    let mut dirs: Vec<String> = Vec::new();
    let mut per = Vec::new(); // how many of each kept folder's
    mem.retain(|(d, _)| match dirs.iter().position(|x| same_dir(x, d)) {
        Some(k) => {
            per[k] += 1;
            per[k] <= PREV_PER_DIR
        }
        None if dirs.len() < PREV_DIRS => {
            dirs.push(d.clone());
            per.push(1);
            true
        }
        None => false,
    });
    let mut total: usize = mem.iter().map(|(_, p)| p.len()).sum();
    while total > PREV_PATHS && mem.len() > 1 {
        total -= mem.pop().map_or(0, |(_, p)| p.len());
    }
}

// The selection Num/ brings back in `dir`: the newest kept there that isn't what is selected now.
pub(crate) fn prev_sel<'a>(mem: &'a [(String, Vec<String>)], dir: &str, now: &[String]) -> Option<&'a Vec<String>> {
    mem.iter().find(|(d, p)| same_dir(d, dir) && !same_sel(p, now)).map(|(_, p)| p)
}

// The status line after Num/: `got` of the `want` kept items were found in the folder.
pub(crate) fn restore_note(ko: bool, got: usize, want: usize) -> String {
    match (ko, got == want) {
        (false, true) => format!("Restored the earlier selection ({got})"),
        (true, true) => format!("이전 선택 {got}개 되살림"),
        (false, false) => format!("Restored {got} of {want} ({} not here)", want - got),
        (true, false) => format!("이전 선택 {want}개 중 {got}개 되살림 ({}개 없음)", want - got),
    }
}

// The ⇄ menu's item, only while this folder keeps a selection other than the one now (`picked`).
// Not when the selection now can't be read whole (over 10k items, items with no path): it might be the kept one.
pub(crate) fn restore_menu(menu: HMENU, src: usize, picked: &std::result::Result<Vec<String>, Pick>) {
    let Ok(now) = picked else { return };
    let n = app(|a| prev_sel(&a.sel_prev, &a.s.paths[src], now).map(|p| p.len()));
    if let Some(n) = n {
        let label = tr2(M_RESTORE).replace("{n}", &n.to_string());
        _ = unsafe { AppendMenuW(menu, MF_STRING, ID_RESTORE, &HSTRING::from(label)) };
    }
}

// Num/ (or the ⇄ menu's T) in pane i: the kept selection's items still in the view are selected, the rest not,
// the first one focused and shown. What was selected before (2 or more) is kept in turn, so Num/ again goes back.
// Nothing kept or none of it here: a beep, and the selection stays as it is.
pub(crate) unsafe fn restore_selection(i: usize) {
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    let dir = app(|a| a.s.paths[i].clone());
    let now = selected_size(&fv);
    let none = || warn(tr("No earlier selection in this folder", "이 폴더에 되살릴 이전 선택 없음").into());
    let Some(want) = app(|a| prev_sel(&a.sel_prev, &dir, &now.paths).cloned()) else { return none() };
    match select_these(i, &fv, now, &want) {
        None => {}
        Some(0) => none(),
        Some(got) => set_note(restore_note(KO.load(Ordering::Relaxed), got, want.len())),
    }
}

// The items of pane i's view whose paths are in `want` selected, the rest not, the first one focused and shown; `now`,
// what was selected, is kept for Num/. How many; 0: none of them here, the selection stays. None: over SEND_MAX, said.
unsafe fn select_these(i: usize, fv: &IFolderView2, now: Sel, want: &[String]) -> Option<usize> {
    let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
    if n as u32 > SEND_MAX {
        return bulk_select(fv, |_| false); // touches nothing: only says why
    }
    let keys: std::collections::HashSet<String> = want.iter().map(|p| p.to_lowercase()).collect();
    let path = |k: i32| Some(pwstr(fv.GetItem::<IShellItem>(k).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?).to_lowercase());
    // first which items are here, so a folder where none is left keeps its selection
    let hits: Vec<i32> = (0..n).filter(|&k| path(k).is_some_and(|p| keys.contains(&p))).collect();
    let Some(&first) = hits.first() else { return Some(0) };
    let dir = app(|a| a.s.paths[i].clone());
    app(|a| remember_sel(&mut a.sel_prev, &dir, now, want));
    // the first one clears the rest (SVSI_DESELECTOTHERS), so nothing is deselected one by one
    _ = bulk_select(fv, |k| {
        let flags = if k == first {
            SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0 | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0
        } else if hits.binary_search(&k).is_ok() {
            SVSI_SELECT.0
        } else {
            return false;
        };
        fv.SelectItem(k, flags as u32).is_ok()
    });
    Some(hits.len())
}

// ---------- Ctrl+J: what the last copy or move brought, selected in its folder (a browser's Ctrl+J, its downloads'
// "Show in folder") ----------

// The status line after it: `got` of the `want` items that arrived are in the list. `filtered`: it may hide the rest.
pub(crate) fn arrived_note(ko: bool, mv: bool, got: usize, want: usize, to: &str, filtered: bool) -> String {
    let filter = if got == want { "" } else { clipsel_filter(ko, filtered) };
    let how = match (ko, mv) {
        (true, false) => "복사한",
        (true, true) => "이동한",
        (false, false) => "copied",
        (false, true) => "moved",
    };
    match (ko, got) {
        (true, 0) => format!("방금 {how} {want}개가 이 목록에 없음 · {to}{filter}"),
        (true, _) if got == want => format!("방금 {how} {want}개 선택 · {to}"),
        (true, _) => format!("방금 {how} {want}개 중 {got}개 선택 · {to}{filter}"),
        (false, 0) if want == 1 => format!("The item just {how} isn't in this list · {to}{filter}"),
        (false, 0) => format!("None of the {want} just {how} are in this list · {to}{filter}"),
        (false, 1) if want == 1 => format!("Selected the item just {how} · {to}"),
        (false, _) if got == want => format!("Selected the {want} just {how} · {to}"),
        (false, _) => format!("Selected {got} of the {want} just {how} · {to}{filter}"),
    }
}

// That, said for pane i: a warning when none is there.
pub(crate) unsafe fn arrived_said(i: usize, job: &Arrived, got: usize) {
    let text = arrived_note(KO.load(Ordering::Relaxed), job.mv, got, job.items.len(), &short_name(&job.dir), narrowed(i));
    if got == 0 { warn(text) } else { set_note(text) }
}

// The job's items in pane i's list, selected. keep: the selection before it goes to Num/ (not Grids' own part of
// them, while the list fills). As select_these.
pub(crate) unsafe fn select_arrived(i: usize, job: &Arrived, keep: bool) -> Option<usize> {
    let fv = view_of::<IFolderView2>(i)?;
    let now = if keep { selected_size(&fv) } else { Sel { paths: Vec::new(), partial: false } };
    select_these(i, &fv, now, &job.items)
}

// Ctrl+J in pane a: to a pane showing the folder the last copy or move went to (this one first), else there in this
// one (Alt+← comes back), with what arrived selected.
pub(crate) unsafe fn show_arrived(a: usize) {
    let Some(job) = app(|x| x.arrived.clone()) else {
        return warn(tr("Nothing copied or moved yet this time", "이번에 복사·이동한 항목이 없음").into());
    };
    // a pane not on its folder yet (a session just loaded) doesn't show it
    let shown = app(|x| {
        let live = |k: usize| x.panes[k].as_ref().is_some_and(|p| !p.stale && !p.wait_first);
        let panes: Vec<_> = (0..x.s.panes()).map(|k| live(k).then(|| (vec![x.s.paths[k].clone()], 0))).collect();
        crate::session::open_at(&job.dir, &panes, a).map(|(i, _)| i)
    });
    let (main, i, dir) = (app(|x| x.main), shown.unwrap_or(a), job.dir.clone());
    let later = job.clone();
    let go = move || {
        if show_in_pane(i, later.dir.clone(), None) {
            pick_many(main, i, later, None);
        }
    };
    if shown.is_none() {
        if looked(a, &dir, Fail::FolderCantOpen, &dir, go.clone()) {
            go();
        }
        return;
    }
    wake_drop(); // the latest pick: an earlier folder's late answer won't take the pane away
    set_active_keep(i, true);
    // counted before the look, so what is listed during it is looked at again
    let count = view_of::<IFolderView2>(i).and_then(|fv| fv.ItemCount(SVGIO_ALLVIEW).ok()).unwrap_or(0);
    // nothing listed: the folder may still be opening (Ctrl+J pressed again)
    if count <= 0 {
        return go();
    }
    focus_view(i);
    if let Some(got) = select_arrived(i, &job, true) {
        arrived_said(i, &job, got);
        // the list may not have caught up with the copy yet (thousands of files, a slow NAS): the rest as they show up
        if got < job.items.len() {
            pick_many(main, i, job, Some((count, got)));
        }
    }
}

// ---------- ⇄ menu V: the items a copied list names (Total Commander's "Load selection from clipboard",
// XYplorer's Select Items): a client's photo numbers from a mail, a column of names from Excel, files Ctrl+C'd elsewhere ----------

pub(crate) const ID_CLIPSEL: usize = 1162; // ⇄ menu (1161 is ID_GREP)
pub(crate) const LIST_MAX: usize = 10_000; // names taken from one list

// The last run of digits, leading zeros off ("0" for all zeros): IMG_01234 → "1234". None: no digit.
fn last_digits(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    let end = b.iter().rposition(u8::is_ascii_digit)? + 1;
    let start = b[..end].iter().rposition(|c| !c.is_ascii_digit()).map_or(0, |k| k + 1);
    let d = s[start..end].trim_start_matches('0');
    Some(if d.is_empty() { "0" } else { d })
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}

/// A view's items looked up by name, built once (no list × folder loop): name (find_key), name without its
/// extension (files only) and that name's last number, each to the items it stands for.
pub(crate) struct ListIndex {
    exact: std::collections::HashMap<String, Vec<usize>>,
    stem: std::collections::HashMap<String, Vec<usize>>,
    num: std::collections::HashMap<String, Vec<usize>>,
}

impl ListIndex {
    // items: (parsing name, is a folder), in view order
    pub(crate) fn new<'a>(items: impl IntoIterator<Item = (&'a str, bool)>) -> Self {
        let mut x = ListIndex { exact: Default::default(), stem: Default::default(), num: Default::default() };
        for (k, (name, folder)) in items.into_iter().enumerate() {
            let low = find_key(name);
            // a folder's dot isn't an extension: "2026.backup" keeps its whole name
            let stem = match low.rfind('.') {
                Some(d) if d > 0 && !folder => low[..d].to_string(),
                _ => low.clone(),
            };
            if let Some(n) = last_digits(&stem) {
                x.num.entry(n.to_string()).or_default().push(k);
            }
            if stem != low {
                x.stem.entry(stem).or_default().push(k);
            }
            x.exact.entry(low).or_default().push(k);
        }
        x
    }

    // The first way that finds anything, and no further: the whole name, then without its extension (IMG_1234 →
    // .JPG and .CR3), then a bare number against each name's last number (1234 → DSC01234.jpg). A word cut out of a
    // sentence (`word`) is only taken without its extension when it has a digit: "Report" in a mail picks no file.
    pub(crate) fn find(&self, t: &str, word: bool) -> Option<&[usize]> {
        let k = find_key(t);
        if k.is_empty() {
            return None;
        }
        if let Some(v) = self.exact.get(&k) {
            return Some(v);
        }
        if !word || k.bytes().any(|c| c.is_ascii_digit()) {
            if let Some(v) = self.stem.get(&k) {
                return Some(v);
            }
        }
        // compared as text, leading zeros off: a 30-digit number never overflows
        if all_digits(&k) {
            return last_digits(&k).and_then(|d| self.num.get(d)).map(|v| &v[..]);
        }
        None
    }
}

// A name as listed: blanks and quotes off; a path gives its last part (only with a '\' or a file name after the '/':
// "12/15" in a mail stays a date).
fn list_name(t: &str) -> &str {
    let t = t.trim().trim_matches(['"', '\'', '“', '”', '‘', '’']).trim();
    let last = t.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(t);
    if t.contains('\\') || (t.contains('/') && last.contains('.')) {
        last.trim()
    } else {
        t
    }
}

// Where a path starts: "X:\", "X:/" or a share's "\\".
fn path_starts(t: &str) -> usize {
    let drives = t.as_bytes().windows(3).filter(|w| w[0].is_ascii_alphabetic() && w[1] == b':' && matches!(w[2], b'\\' | b'/')).count();
    drives + t.matches(r"\\").count()
}

// A line of several paths ("C:\x\a.jpg; C:\x\b.jpg", "\"C:\x\a.jpg\" \"C:\x\b.jpg\""): taken whole, only its last
// name would be kept and the others lost, so it goes piece by piece.
fn many_paths(line: &str) -> bool {
    let t = line.trim().trim_matches(['"', '\'', '“', '”', '‘', '’']).trim();
    if list_name(line) == t {
        return false; // no folders cut off
    }
    let cut = t.trim_end_matches(['\\', '/']).rfind(['\\', '/']).unwrap_or(0);
    t[..cut].contains([',', ';', '\t']) || path_starts(t) >= 2
}

// One word on its own line: "Alpha", "1234" (not "Summer party", nor "a, b")
fn one_word(line: &str) -> bool {
    let t = list_name(line);
    !t.is_empty() && !t.contains(char::is_whitespace) && !t.contains([',', ';'])
}

// Punctuation around a word in a sentence: "(1234)", "#1250,", "1302."
fn bare(t: &str) -> &str {
    t.trim_start_matches(['(', '[', '{', '<', '#']).trim_end_matches(['.', ',', ':', ';', ')', ']', '}', '>', '!', '?'])
}

// Ends in an extension: "IMG_1.jpg", "notes.txt" (not "e.g." once its last '.' is off, nor "v1.0 final").
fn has_ext(t: &str) -> bool {
    t.rfind('.').is_some_and(|d| d > 0 && (2..=11).contains(&(t.len() - d)) && t[d + 1..].chars().all(char::is_alphanumeric))
}

// Looks like a listed name rather than a word around the list: a digit, or an extension.
fn name_like(t: &str) -> bool {
    t.bytes().any(|c| c.is_ascii_digit()) || has_ext(t)
}

/// What a list picked in a view: item indexes (ascending), the names in the list (each once, any case) and those
/// of them not found, in list order.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct ListPick {
    pub(crate) hits: Vec<usize>,
    pub(crate) want: usize,
    pub(crate) missing: Vec<String>,
}

struct Tally<'a> {
    idx: &'a ListIndex,
    hits: Vec<usize>,
    found: std::collections::HashSet<String>,
    missing: Vec<String>,
    lost: std::collections::HashSet<String>,
}

impl Tally<'_> {
    fn full(&self) -> bool {
        self.found.len() + self.missing.len() >= LIST_MAX
    }

    // true: `t` found something (as it is, else without the punctuation around it)
    fn take(&mut self, t: &str, word: bool) -> bool {
        let t = list_name(t);
        let b = bare(t);
        let got = self.idx.find(t, word).or_else(|| if b != t { self.idx.find(b, word) } else { None });
        let Some(v) = got else { return false };
        self.hits.extend_from_slice(v);
        // counted as miss() would name it, so "1302." and "1302" are one name
        self.found.insert(find_key(if b.is_empty() { t } else { b }));
        true
    }

    fn miss(&mut self, t: &str, any: bool) {
        let t = bare(list_name(t)).trim();
        if !t.is_empty() && (any || name_like(t)) && self.lost.insert(find_key(t)) {
            self.missing.push(t.to_string());
        }
    }

    fn done(mut self) -> ListPick {
        self.hits.sort_unstable();
        self.hits.dedup();
        let found = &self.found;
        self.missing.retain(|m| !found.contains(&find_key(m)));
        ListPick { want: found.len() + self.missing.len(), hits: self.hits, missing: self.missing }
    }
}

fn tally(idx: &ListIndex) -> Tally<'_> {
    Tally { idx, hits: Vec::new(), found: Default::default(), missing: Vec::new(), lost: Default::default() }
}

// Copied files: each name as it is, every one counted.
pub(crate) fn files_pick(names: &[String], idx: &ListIndex) -> ListPick {
    let mut t = tally(idx);
    for n in names.iter().take(LIST_MAX) {
        let k = find_key(n);
        match idx.exact.get(&k) {
            Some(v) => {
                t.hits.extend_from_slice(v);
                t.found.insert(k);
            }
            None => t.miss(n, true),
        }
    }
    t.done()
}

// Copied text, line by line: the whole line first (a name with commas or spaces in it; not a line of several
// paths), else its pieces between ',' ';' and tabs, else a piece's words. A word left over is counted missing only
// when it looks like a name (a digit or an extension), so the words of a mail around the list don't; a piece where
// no word was found and that ends in a file name counts once, as a whole. A line where nothing was found counts
// once, whole, when the list matched a plain name (no digit, no extension: "Alpha") as a whole line, or, when
// nothing at all was found, when it is one word: a list of folder names is still a list.
pub(crate) fn list_pick(text: &str, idx: &ListIndex) -> ListPick {
    let mut t = tally(idx);
    let mut plain = false; // a whole line found that doesn't look like a name
    let mut hit = false;
    // lines in list order: (the line if nothing in it was found, the words of it left over)
    let mut left_over: Vec<(Option<&str>, Vec<&str>)> = Vec::new();
    for line in text.lines() {
        if t.found.len() + left_over.len() >= LIST_MAX {
            break;
        }
        if list_name(line).is_empty() {
            continue;
        }
        if !many_paths(line) && t.take(line, false) {
            hit = true;
            plain |= !name_like(bare(list_name(line)));
            continue;
        }
        let before = t.hits.len();
        let mut left = Vec::new();
        let pieces: Vec<&str> = line.split([',', ';', '\t']).filter(|p| !list_name(p).is_empty()).collect();
        for piece in &pieces {
            if pieces.len() > 1 && t.take(piece, false) {
                continue;
            }
            let words: Vec<&str> = piece.split_whitespace().collect();
            if words.len() <= 1 {
                left.push(*piece);
                continue;
            }
            let rest: Vec<&str> = words.iter().copied().filter(|w| !t.take(w, true)).collect();
            // nothing found and it ends in a file name: one name with spaces in it ("Summer party 2024.jpg")
            if rest.len() == words.len() && words.last().is_some_and(|w| has_ext(bare(w))) {
                left.push(*piece);
            } else {
                left.extend(rest);
            }
        }
        let none = t.hits.len() == before;
        hit |= !none;
        left_over.push((none.then_some(line), left));
    }
    for (line, left) in left_over {
        if t.full() {
            break;
        }
        match line {
            Some(l) if plain || (!hit && one_word(l)) => t.miss(l, true),
            _ => left.iter().for_each(|w| t.miss(w, false)),
        }
    }
    t.done()
}

// The status line after a list was selected: `got` items for the `want` names, `missing` of them not here. The
// filter mark comes before the names, and the names (up to 3, each cut short) only as many as keep the note within
// a chip's 80 characters, so nothing that matters is cut off at its end.
pub(crate) fn clipsel_note(ko: bool, got: usize, want: usize, missing: &[String], filtered: bool) -> String {
    const NOTE_MAX: usize = 80;
    let m = missing.len();
    let filter = clipsel_filter(ko, filtered);
    let mut note = match (ko, m) {
        (false, 0) if want == 1 => return format!("Selected {got} from the copied list (1 name){filter}"),
        (false, 0) => return format!("Selected {got} from the copied list ({want} names){filter}"),
        (true, 0) => return format!("복사한 목록에서 {got}개 선택 (이름 {want}개){filter}"),
        (false, _) => format!("Selected {got}{filter} · {m} of {want} names not here: "),
        (true, _) => format!("{got}개 선택{filter} · 목록 {want}개 중 {m}개 없음: "),
    };
    let short = |s: &str, n: usize| if s.chars().count() > n { s.chars().take(n - 1).chain(['…']).collect() } else { s.to_string() };
    for (k, s) in missing.iter().take(3).enumerate() {
        let sep = if k == 0 { "" } else { ", " };
        // room kept for the " …" after it when more follow
        let more = if k + 1 < m { 2 } else { 0 };
        let room = NOTE_MAX.saturating_sub(note.chars().count() + sep.len() + more);
        // the first name always shows, cut to what's left (8 at least)
        let s = short(s, if k == 0 { room.clamp(8, 20) } else { 20 });
        if k > 0 && s.chars().count() > room {
            break;
        }
        note.push_str(sep);
        note.push_str(&s);
        if k + 1 == m {
            return note;
        }
    }
    note + " …"
}

// A filter hides files from the view: a name it hides is counted "not here"
fn clipsel_filter(ko: bool, filtered: bool) -> &'static str {
    match (filtered, ko) {
        (false, _) => "",
        (true, false) => " · filter on",
        (true, true) => " · 필터 적용 중",
    }
}

// The ⇄ menu's item: grey where the pane doesn't show a folder on disk.
pub(crate) unsafe fn clipsel_menu(menu: HMENU, on_disk: bool) {
    let flags = if on_disk { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_CLIPSEL, &HSTRING::from(tr2(M_CLIPSEL)));
    _ = AppendMenuW(menu, flags, ID_MKLIST, &HSTRING::from(tr2(M_MKLIST)));
}

// Ctrl+M, V in pane i: the items the clipboard's list names are selected, the rest not, the first one focused and
// shown; what was selected before (2 or more) is kept for Num/. Nothing found, no list, over 10,000 items in the
// view or the clipboard held: the selection stays as it is, and the status line says why.
pub(crate) unsafe fn select_from_clip(i: usize) {
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    let (dir, main) = app(|a| (a.s.paths[i].clone(), a.main));
    let ko = KO.load(Ordering::Relaxed);
    let list = match clip_list(main) {
        Ok(list) => list,
        Err(ClipBusy(who)) => return warn(clip_busy_note(ko, &who)),
    };
    let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
    if n as u32 > SEND_MAX {
        _ = bulk_select(&fv, |_| false); // touches nothing: only says why
        return;
    }
    // parsing names: with extensions hidden, IMG_1.jpg and IMG_1.cr3 are both "IMG_1" on display
    let items: Vec<(i32, String, bool)> = (0..n)
        .filter_map(|k| {
            let it = fv.GetItem::<IShellItem>(k).ok()?;
            let name = pwstr(it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok()?);
            let attr = it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).unwrap_or_default().0;
            Some((k, name, real_folder(attr)))
        })
        .collect();
    let idx = ListIndex::new(items.iter().map(|(_, name, folder)| (name.as_str(), *folder)));
    let pick = match &list {
        Some(ClipList::Files(names)) => files_pick(names, &idx),
        Some(ClipList::Text(text)) => list_pick(text, &idx),
        None => ListPick::default(),
    };
    if pick.want == 0 {
        return warn(tr("No list of names on the clipboard · copy file names or numbers first", "클립보드에 이름 목록 없음 · 파일 이름이나 번호를 먼저 복사하세요").into());
    }
    let filtered = narrowed(i);
    // items is in view order, so these stay ascending
    let hits: Vec<i32> = pick.hits.iter().map(|&j| items[j].0).collect();
    let Some(&first) = hits.first() else {
        // the names not found aren't shown: the text may not be a list of files at all
        let none = tr("No names from the copied list are in this folder", "클립보드 목록의 이름이 이 폴더에 없음");
        return warn(none.to_string() + clipsel_filter(ko, filtered));
    };
    let now = selected_size(&fv);
    let paths: Vec<String> = hits.iter().filter_map(|&k| Some(pwstr(fv.GetItem::<IShellItem>(k).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?))).collect();
    app(|a| remember_sel(&mut a.sel_prev, &dir, now, &paths));
    // the first one clears the rest (SVSI_DESELECTOTHERS), so nothing is deselected one by one
    _ = bulk_select(&fv, |k| {
        let flags = if k == first {
            SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0 | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0
        } else if hits.binary_search(&k).is_ok() {
            SVSI_SELECT.0
        } else {
            return false;
        };
        fv.SelectItem(k, flags as u32).is_ok()
    });
    set_note(clipsel_note(ko, hits.len(), pick.want, &pick.missing, filtered));
}

// A copy / move left `left` behind of the items it was handed (`picked`): in a pane showing their folder whose
// selection is still among `picked` (nothing else picked since), those alone are selected, ready to go again; what
// was selected before (2 or more) is kept for Num/. Focus and the active pane stay. Over 10,000 items in the view,
// hidden by the filter, or no such pane: nothing touched, nothing said. True = selected there.
pub(crate) unsafe fn reselect_left(picked: &[String], left: &[String]) -> bool {
    let Some(dir) = left.first().and_then(|p| Path::new(p).parent()).map(|d| d.to_string_lossy().into_owned()) else { return false };
    let panes: Vec<usize> = app(|a| (0..a.s.panes()).filter(|&i| crate::session::same_dir(&a.s.paths[i], &dir)).collect());
    // sets, as same_sel: thousands left out of thousands picked, looked up per item on the UI thread
    let set = |list: &[String]| list.iter().map(|p| p.to_lowercase()).collect::<std::collections::HashSet<String>>();
    let (picked, left) = (set(picked), set(left));
    let has = |set: &std::collections::HashSet<String>, p: &str| set.contains(&p.to_lowercase());
    for i in panes {
        let Some(fv) = view_of::<IFolderView2>(i) else { continue };
        let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
        let now = selected_size(&fv);
        if n as u32 > SEND_MAX || now.partial || !now.paths.iter().all(|p| has(&picked, p)) {
            continue;
        }
        let hits: Vec<(i32, String)> = (0..n)
            .filter_map(|k| Some((k, pwstr(fv.GetItem::<IShellItem>(k).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?))))
            .filter(|(_, p)| has(&left, p))
            .collect();
        let Some(&(first, _)) = hits.first() else { continue };
        let paths: Vec<String> = hits.iter().map(|(_, p)| p.clone()).collect();
        let pane_dir = app(|a| a.s.paths[i].clone());
        app(|a| remember_sel(&mut a.sel_prev, &pane_dir, now, &paths));
        // the first one clears the rest (SVSI_DESELECTOTHERS); no SVSI_FOCUSED: the focused item stays
        let marked = bulk_select(&fv, |k| {
            let flags = if k == first {
                SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0
            } else if hits.binary_search_by_key(&k, |h| h.0).is_ok() {
                SVSI_SELECT.0
            } else {
                return false;
            };
            fv.SelectItem(k, flags as u32).is_ok()
        });
        return marked.is_some_and(|c| c > 0);
    }
    false
}

// ---------- Ctrl+Shift+X: only the selected items stay in the list, the rest hidden for now (Total Commander's
// "Only selected files", Directory Opus' "Hide unselected"); again, or another folder: all of them ----------

// The names to hide: every item's but the selected ones'. By name, so where two items share one (search results
// from several folders) and either is selected, both stay.
pub(crate) fn unpicked(items: Vec<(String, bool)>) -> std::collections::HashSet<String> {
    let (keep, rest): (Vec<_>, Vec<_>) = items.into_iter().partition(|(_, picked)| *picked);
    let mut names: std::collections::HashSet<String> = rest.into_iter().map(|(name, _)| name).collect();
    for (name, _) in &keep {
        names.remove(name);
    }
    names
}

// The status line's filter zone while on, `n` items showing.
pub(crate) fn only_sel_text(ko: bool, n: i32) -> String {
    if ko { format!("선택한 {n}개만 보는 중 · Ctrl+Shift+X로 모두 보기") } else { format!("Showing only the {n} selected · Ctrl+Shift+X shows all") }
}

// Ctrl+Shift+X in pane i: on with something selected, else only why not; off again. The list is read again either
// way, which may drop the selection, so it is kept for Num/.
pub(crate) unsafe fn only_selected(i: usize) {
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    let on = hide_of(i).is_none();
    let picked = fv.ItemCount(SVGIO_SELECTION).unwrap_or(0).max(0);
    if on {
        if picked == 0 {
            return warn(tr("Nothing selected · select some items first", "고른 항목이 없습니다 · 먼저 항목을 선택하세요").into());
        }
        let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
        if n as u32 > SEND_MAX {
            return warn(tr("Too many items to hide the rest (over 10,000)", "항목이 너무 많아 나머지를 숨기지 않음 (1만 개 초과)").into());
        }
        let Ok(sf) = fv.GetFolder::<IShellFolder>() else {
            return warn(tr("Can't hide the rest here", "여기서는 나머지를 숨길 수 없습니다").into());
        };
        // an item whose name or state can't be read is never hidden
        let items = (0..n)
            .filter_map(|k| {
                let pidl = fv.Item(k).ok()?;
                let (name, state) = (child_name(&sf, pidl), fv.GetSelectionState(pidl));
                CoTaskMemFree(Some(pidl as _));
                Some((name.ok()?, state.map_or(true, |s| s & SVSI_SELECT.0 as u32 != 0)))
            })
            .collect();
        set_hide(i, Some(Hide { names: Arc::new(unpicked(items)), sieved: !filter_of(i).is_empty() }));
    } else {
        set_hide(i, None);
    }
    let (dir, sel) = (app(|a| a.s.paths[i].clone()), selected_size(&fv));
    app(|a| remember_sel(&mut a.sel_prev, &dir, sel, &[]));
    sieve_again(i);
    set_note(if on { only_sel_text(KO.load(Ordering::Relaxed), picked) } else { tr("Showing all items again", "모든 항목을 다시 봅니다").into() });
}

// Insert, as in Total Commander: (the focused item's flags, the next item's). The focused item flips and keeps
// the focus (so the last item stays focused); the next one takes the focus without losing its own selection,
// since SelectItem without SVSI_SELECT deselects (SVSI_DESELECT is 0).
pub(crate) fn ins_flags(cur_sel: bool, next_sel: bool) -> (u32, u32) {
    let flip = if cur_sel { SVSI_DESELECT.0 } else { SVSI_SELECT.0 };
    let keep = if next_sel { SVSI_SELECT.0 } else { SVSI_DESELECT.0 };
    ((flip | SVSI_FOCUSED.0) as u32, (keep | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0) as u32)
}

pub(crate) unsafe fn is_selected(fv: &IFolderView2, k: i32) -> Option<bool> {
    let pidl = fv.Item(k).ok()?;
    let state = fv.GetSelectionState(pidl);
    CoTaskMemFree(Some(pidl as _));
    state.ok().map(|s| s & SVSI_SELECT.0 as u32 != 0)
}

// Insert: the focused item's selection flips and the focus moves down to the next visible item (in view order).
// No focused item yet: the first one takes the focus, nothing is selected.
pub(crate) unsafe fn mark_and_next(i: usize) {
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0);
    let visible_after = |k: i32| {
        let mut next = -1;
        let hr = (Interface::vtable(&fv).GetVisibleItem)(Interface::as_raw(&fv), k, false.into(), &mut next);
        (hr == S_OK && (0..n).contains(&next)).then_some(next)
    };
    let cur = fv.GetFocusedItem().unwrap_or(-1);
    if !(0..n).contains(&cur) {
        let Some(first) = visible_after(-1).or((n > 0).then_some(0)) else { return };
        let Some(sel) = is_selected(&fv, first) else { return };
        _ = fv.SelectItem(first, ins_flags(false, sel).1);
        return;
    }
    let Some(cur_sel) = is_selected(&fv, cur) else { return };
    let next = visible_after(cur).and_then(|k| is_selected(&fv, k).map(|s| (k, s)));
    let (cur_flags, next_flags) = ins_flags(cur_sel, next.is_some_and(|(_, s)| s));
    if fv.SelectItem(cur, cur_flags).is_err() {
        return;
    }
    if let Some((k, _)) = next {
        _ = fv.SelectItem(k, next_flags);
    }
}

// ---------- F8 / Shift+F8: the focus on to the next / previous selected item (VS Code's next problem, a browser
// find's next match), the selection left as it is ----------

// Which of the selected items F8 (dir 1) / Shift+F8 (-1) goes to, and whether it went round the end. `sel_pos`: their
// places in the list's order, ascending; `cur`: the focused item's place there (None: no focus, or not in that order).
// Places, not item indexes: a grouped view shows its items in another order than their indexes.
pub(crate) fn selected_step(sel_pos: &[usize], cur: Option<usize>, dir: i32) -> Option<(usize, bool)> {
    let last = sel_pos.len().checked_sub(1)?;
    let Some(cur) = cur else { return Some((if dir < 0 { last } else { 0 }, false)) };
    let (j, wrapped) = if dir < 0 {
        sel_pos.iter().rposition(|&p| p < cur).map_or((last, true), |j| (j, false))
    } else {
        sel_pos.iter().position(|&p| p > cur).map_or((0, true), |j| (j, false))
    };
    // the only selected item, focused already: it stays there, nothing went round
    Some((j, wrapped && sel_pos[j] != cur))
}

// The status line after F8 / Shift+F8: the `k`th (from 1) of `n` selected items, `name`; `wrapped`: round the end
// to the first (F8) or the last (Shift+F8).
pub(crate) fn sel_step_note(ko: bool, k: usize, n: usize, name: &str, wrapped: bool, back: bool) -> String {
    let tail = match (wrapped, back, ko) {
        (false, ..) => "",
        (true, false, false) => " · back to the first",
        (true, false, true) => " · 처음으로",
        (true, true, false) => " · round to the last",
        (true, true, true) => " · 마지막으로",
    };
    if ko { format!("선택 {k}/{n} · {name}{tail}") } else { format!("Selected {k}/{n} · {name}{tail}") }
}

// The view's `n` items in the list's own order (groups, sort); each item once at most, never more than n steps. A
// collapsed group's items are not in it.
pub(crate) unsafe fn view_order(fv: &IFolderView2, n: i32) -> Vec<i32> {
    let visible_after = |k: i32| {
        let mut next = -1;
        let hr = (Interface::vtable(fv).GetVisibleItem)(Interface::as_raw(fv), k, false.into(), &mut next);
        (hr == S_OK && (0..n).contains(&next)).then_some(next)
    };
    let mut seen = vec![false; n as usize];
    let mut order = Vec::with_capacity(n as usize);
    let mut at = -1;
    while let Some(k) = visible_after(at).filter(|&k| !seen[k as usize]) {
        seen[k as usize] = true;
        order.push(k);
        at = k;
    }
    order
}

// F8 / Shift+F8 in pane i: the focus goes to the next / previous selected item in the order the list shows them,
// round the end to the other one, and it is scrolled into view; no item's selection changes.
pub(crate) unsafe fn step_selected(i: usize, dir: i32) {
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    let none = || warn(tr("No item selected · select some first (Num+, Shift+F2, Insert …)", "선택한 항목 없음 · 먼저 골라 두세요 (Num+, Shift+F2, Insert …)").into());
    let want = fv.ItemCount(SVGIO_SELECTION).unwrap_or(0).max(0) as usize;
    if want == 0 {
        return none();
    }
    let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
    if n as u32 > SEND_MAX {
        return warn(tr("Too many items to step through the selection (over 10,000)", "항목이 너무 많아 선택 항목 사이를 건너갈 수 없음 (1만 개 초과)").into());
    }
    let mut order = view_order(&fv, n);
    let pick = |order: &[i32]| -> Vec<usize> { order.iter().enumerate().filter(|&(_, &k)| is_selected(&fv, k) == Some(true)).map(|(p, _)| p).collect() };
    let mut sel_pos = pick(&order);
    // a collapsed group or a walk cut short: the index order, so the count agrees with the status line's
    if sel_pos.len() != want {
        order = (0..n).collect();
        sel_pos = pick(&order);
    }
    let cur = fv.GetFocusedItem().ok().and_then(|c| order.iter().position(|&k| k == c));
    let Some((j, wrapped)) = selected_step(&sel_pos, cur, dir) else { return none() };
    let k = order[sel_pos[j]];
    // SVSI_SELECT kept: SelectItem without it deselects (SVSI_DESELECT is 0); no DESELECTOTHERS, so the rest stay
    if fv.SelectItem(k, (SVSI_SELECT.0 | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0) as u32).is_err() {
        return;
    }
    let name = fv.GetItem::<IShellItem>(k).and_then(|it| it.GetDisplayName(SIGDN_NORMALDISPLAY)).map(|p| pwstr(p)).unwrap_or_default();
    set_note(sel_step_note(KO.load(Ordering::Relaxed), j + 1, sel_pos.len(), &name, wrapped, dir < 0));
}

// ---------- Alt+End / Alt+Home: on to where the sorted value changes (Excel's Ctrl+arrows), Shift: selecting up to there ----------

// What the list's sort column says of a file.
pub(crate) enum EdgeVal {
    Name(String),          // as shown
    Day(Option<[u16; 6]>), // local_date's
    Size(Option<u64>),
    Kind(Option<String>), // the Type column's text
    Other,                // no sort column, or one of another kind: files are one group
}

// The group an item is in: neighbours with the same one are passed over together.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum EdgeKey {
    Folder,
    File,
    Letter(char),
    Digit,
    Sign,
    Day(u16, u16, u16),
    Size(usize), // into EDGE_SIZES
    Kind(String),
    Unknown, // not read
}

// Size ranges: below this many bytes, English, Korean.
const EDGE_SIZES: [(u64, &str, &str); 4] = [
    (1 << 20, "under 1 MB", "1MB 미만"),
    (100 << 20, "1–100 MB", "1–100MB"),
    (1 << 30, "100 MB–1 GB", "100MB–1GB"),
    (u64::MAX, "1 GB or more", "1GB 이상"),
];

pub(crate) fn edge_key(folder: bool, val: EdgeVal) -> EdgeKey {
    if folder {
        return EdgeKey::Folder;
    }
    match val {
        EdgeVal::Name(n) => match n.chars().next() {
            None => EdgeKey::Unknown,
            Some(c) if c.is_ascii_digit() => EdgeKey::Digit,
            Some(c) if c.is_ascii_alphabetic() => EdgeKey::Letter(c.to_ascii_uppercase()),
            Some(c @ 'ㄱ'..='ㅎ') => EdgeKey::Letter(c),
            Some(c) => crate::quickfind::initial_of(c).map_or(EdgeKey::Sign, EdgeKey::Letter),
        },
        // no date there (a photo without one), or not a date column at all
        EdgeVal::Day(None | Some([0, ..])) | EdgeVal::Other => EdgeKey::File,
        EdgeVal::Day(Some([y, m, d, ..])) => EdgeKey::Day(y, m, d),
        EdgeVal::Size(s) => s.map_or(EdgeKey::Unknown, |s| EdgeKey::Size(EDGE_SIZES.iter().position(|e| s < e.0).unwrap_or(EDGE_SIZES.len() - 1))),
        EdgeVal::Kind(t) => t.filter(|t| !t.is_empty()).map_or(EdgeKey::Unknown, EdgeKey::Kind),
    }
}

// Where the key goes among `n` items from place `cur` (None: from the first), `key` giving a place's group. End
// (dir 1): the next group's first item, in the last group its last. Home (-1): this group's first item, from there
// the group before's. `extend` (Shift): End to this group's last item, from there the next group's.
pub(crate) fn edge_step(n: usize, cur: Option<usize>, dir: i32, extend: bool, key: impl Fn(usize) -> EdgeKey) -> Option<usize> {
    let last = n.checked_sub(1)?;
    let cur = cur.unwrap_or(0).min(last);
    let next = |p: usize| p.checked_add_signed(dir as isize).filter(|&q| q <= last);
    let run_end = |from: usize| {
        let (k, mut p) = (key(from), from);
        while let Some(q) = next(p).filter(|&q| key(q) == k) {
            p = q;
        }
        p
    };
    let end = run_end(cur);
    if dir > 0 && !extend {
        return Some((end + 1).min(last));
    }
    Some(if end == cur { next(cur).map_or(cur, run_end) } else { end })
}

fn edge_what(key: &EdgeKey, ko: bool) -> String {
    let t = |en: &str, kr: &str| if ko { kr } else { en }.to_string();
    match key {
        EdgeKey::Folder => t("folders", "폴더"),
        EdgeKey::File => t("files", "파일"),
        EdgeKey::Letter(c) => c.to_string(),
        EdgeKey::Digit => "0–9".into(),
        EdgeKey::Sign => t("other characters", "기타 문자"),
        EdgeKey::Day(y, m, d) => format!("{y:04}-{m:02}-{d:02}"),
        EdgeKey::Size(b) => t(EDGE_SIZES[*b].1, EDGE_SIZES[*b].2),
        EdgeKey::Kind(k) => k.clone(),
        EdgeKey::Unknown => t("unknown", "알 수 없음"),
    }
}

/// The status line after Alt+End / Alt+Home: the group reached and the place, the `k`th (from 1) of `n`;
/// `first_file`: the first file after the folders.
pub(crate) fn edge_note(ko: bool, key: &EdgeKey, first_file: bool, k: usize, n: usize) -> String {
    let start = if ko { "파일 시작" } else { "Files start" };
    let what = match (first_file, key) {
        (false, _) => edge_what(key, ko),
        (true, EdgeKey::File) => start.to_string(),
        (true, _) => format!("{start} · {}", edge_what(key, ko)),
    };
    format!("{what} · {k}/{n}")
}

/// The status line after Alt+Shift+End / Alt+Shift+Home: `n` items more selected.
pub(crate) fn edge_sel_note(ko: bool, key: &EdgeKey, n: usize) -> String {
    let what = edge_what(key, ko);
    if ko { format!("{what} {n}개 선택에 더함") } else { format!("Added {n} to the selection · {what}") }
}

// The column holds dates (modified, created, taken, a photo folder's "Date"), by the property system's own schema: no file is opened.
unsafe fn date_column(c: &PROPERTYKEY) -> bool {
    use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyDescription, PSGetPropertyDescription};
    let mut p = std::ptr::null_mut();
    if PSGetPropertyDescription(c, &IPropertyDescription::IID, &mut p).is_err() || p.is_null() {
        return false;
    }
    IPropertyDescription::from_raw(p).GetPropertyType().is_ok_and(|t| t == windows::Win32::System::Variant::VT_FILETIME.0)
}

// Item k's group in a list sorted by `sort`; `dated`: that is a date column.
unsafe fn edge_key_at(fv: &IFolderView2, k: i32, sort: Option<PROPERTYKEY>, dated: bool) -> EdgeKey {
    use windows::Win32::Storage::EnhancedStorage::{PKEY_ItemNameDisplay, PKEY_ItemTypeText, PKEY_Size};
    let Ok(it) = fv.GetItem::<IShellItem2>(k) else { return EdgeKey::Unknown };
    if real_folder(it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).unwrap_or_default().0) {
        return EdgeKey::Folder;
    }
    let val = match sort {
        None => EdgeVal::Other,
        Some(c) if c == PKEY_ItemNameDisplay => EdgeVal::Name(it.GetDisplayName(SIGDN_NORMALDISPLAY).map(|p| pwstr(p)).unwrap_or_default()),
        Some(c) if c == PKEY_Size => EdgeVal::Size(it.GetUInt64(&c).ok()),
        Some(c) if c == PKEY_ItemTypeText => EdgeVal::Kind(it.GetString(&c).ok().map(|p| pwstr(p))),
        // title, artist, dimensions …: not read, that would open every file left in the list
        Some(_) if !dated => EdgeVal::Other,
        Some(c) => EdgeVal::Day(it.GetFileTime(&c).ok().map(crate::listing::filetime_u64).filter(|&t| t != 0).map(local_date)),
    };
    edge_key(false, val)
}

// The column whose groups Alt+End goes by: the sort's, but the type in a list grouped by type (sorted by name there,
// it would stop at each first letter). The other groupings spread the folders over their groups: the sort's stays.
pub(crate) fn edge_col(group: Option<PROPERTYKEY>, sort: Option<PROPERTYKEY>) -> Option<PROPERTYKEY> {
    group.filter(|g| *g == windows::Win32::Storage::EnhancedStorage::PKEY_ItemTypeText).or(sort)
}

// Alt+End (dir 1) / Alt+Home (-1) in pane i: the item there alone selected, focused and scrolled into view. `extend`
// (Shift): the items from the focus to there added to the selection.
pub(crate) unsafe fn step_edge(i: usize, dir: i32, extend: bool) {
    let Some(fv) = view_of::<IFolderView2>(i) else { return };
    let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
    if n as u32 > SEND_MAX {
        return warn(tr("Too many items to jump between groups (over 10,000)", "항목이 너무 많아 묶음 사이를 건너뛸 수 없음 (1만 개 초과)").into());
    }
    let Ok(sort) = crate::nav::top_sort(&fv) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let order = view_order(&fv, n);
    let sort = edge_col(crate::nav::top_group(&fv).ok().flatten().map(|g| g.0), sort.map(|s| s.0));
    let dated = sort.is_some_and(|c| date_column(&c));
    let key = |p: usize| edge_key_at(&fv, order[p], sort, dated);
    let cur = fv.GetFocusedItem().ok().and_then(|c| order.iter().position(|&k| k == c));
    let Some(to) = edge_step(order.len(), cur, dir, extend, key) else { return };
    let (at, ko) = (key(to), KO.load(Ordering::Relaxed));
    if !extend {
        if fv.SelectItem(order[to], (SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0 | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0) as u32).is_ok() {
            let first_file = to > 0 && at != EdgeKey::Folder && key(to - 1) == EdgeKey::Folder;
            set_note(edge_note(ko, &at, first_file, to + 1, order.len()));
        }
        return;
    }
    let from = cur.unwrap_or(0);
    let add = |k: i32| is_selected(&fv, k) == Some(false) && fv.SelectItem(k, SVSI_SELECT.0 as u32).is_ok();
    _ = fv.SetRedraw(false);
    let added = order[from.min(to)..=from.max(to)].iter().filter(|&&k| add(k)).count();
    _ = fv.SetRedraw(true);
    // no DESELECTOTHERS: the rest of the selection stays
    if fv.SelectItem(order[to], (SVSI_SELECT.0 | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0) as u32).is_ok() {
        set_note(edge_sel_note(ko, &at, added));
    }
}

// ---------- Shift+F2: the files that differ from another pane's, selected on both sides ----------
// Total Commander's Mark > Compare Directories (Shift+F2), Directory Opus' and FreeCommander's Compare: files only
// on one side, or newer there, are selected in both panes, so Ctrl+M, C copies them over next.

pub(crate) const ID_DIFF_TO: usize = 601; // ⇄ menu: + pane index (601–616)
pub(crate) const DIFF_SLACK: u64 = 20_000_000; // 2 seconds in FILETIME's 100 ns steps: FAT keeps times to 2 seconds

// One file, its date only moved by whole hours (robocopy /DST): FAT keeps local time, so daylight saving or another time
// zone shifts every date on it against NTFS. `fat`: just one side is on FAT; a and b: (size, date modified).
// shortcut: a file really edited a whole number of hours later with its size unchanged passes as the same; only
// comparing contents could tell.
pub(crate) fn hours_off(fat: bool, a: (Option<u64>, Option<u64>), b: (Option<u64>, Option<u64>)) -> bool {
    const HOUR: u64 = 36_000_000_000;
    let ((Some(asize), Some(atime)), (Some(bsize), Some(btime))) = (a, b) else { return false };
    let off = atime.abs_diff(btime);
    let hours = (off + HOUR / 2) / HOUR;
    fat && asize == bsize && (1..=14).contains(&hours) && off.abs_diff(hours * HOUR) <= DIFF_SLACK
}

// One file of a pane: its name on disk (extension and all), size and date modified (FILETIME); None: not read.
pub(crate) type DiffItem = (String, Option<u64>, Option<u64>);

#[derive(Debug, PartialEq)]
pub(crate) struct DiffMarks {
    pub(crate) a: Vec<bool>, // a's files to select
    pub(crate) b: Vec<bool>,
    pub(crate) same: usize, // files on both sides left alone
}

// The partner in `b` of each of `a`: (name, Some(a folder)), or None for one to match by its name alone (a link). The
// same name in any case first, as Windows matches them; then, of what is left on both sides, names alike once the
// letters a Mac stored apart are joined (find_key), if just one of that kind is left on each side.
pub(crate) fn pair_names(a: &[(&str, Option<bool>)], b: &[(&str, Option<bool>)]) -> Vec<Option<usize>> {
    use std::collections::{HashMap, HashSet};
    let low = |v: &[(&str, Option<bool>)]| v.iter().map(|(n, _)| n.to_lowercase()).collect::<Vec<_>>();
    let (la, lb) = (low(a), low(b));
    let index: HashMap<&String, usize> = lb.iter().enumerate().map(|(j, n)| (n, j)).collect();
    let mut out: Vec<Option<usize>> = la.iter().map(|n| index.get(n).copied()).collect();
    let mut left: HashMap<(String, bool), (Vec<usize>, Vec<usize>)> = HashMap::new();
    for (i, (name, dir)) in a.iter().enumerate() {
        if let (None, Some(dir)) = (out[i], dir) {
            left.entry((find_key(name), *dir)).or_default().0.push(i);
        }
    }
    if left.is_empty() {
        return out;
    }
    let matched: HashSet<&String> = la.iter().collect();
    for (j, (name, dir)) in b.iter().enumerate().filter(|(j, _)| !matched.contains(&lb[*j])) {
        if let Some(both) = dir.and_then(|dir| left.get_mut(&(find_key(name), dir))) {
            both.1.push(j);
        }
    }
    for (x, y) in left.into_values() {
        if let ([i], [j]) = (x.as_slice(), y.as_slice()) {
            out[*i] = Some(*j);
        }
    }
    out
}

// Names match as pair_names has it. Only on one side: marked there. On both: the one more than 2 seconds newer is marked;
// times alike (or one not read) but sizes known and different: both. A date not read never counts as newer.
// `fat`: hours_off's.
pub(crate) fn diff_marks(a: &[DiffItem], b: &[DiffItem], fat: bool) -> DiffMarks {
    fn files(v: &[DiffItem]) -> Vec<(&str, Option<bool>)> {
        v.iter().map(|(n, ..)| (n.as_str(), Some(false))).collect()
    }
    let pairs = pair_names(&files(a), &files(b));
    let mut m = DiffMarks { a: vec![false; a.len()], b: vec![true; b.len()], same: 0 };
    for (i, (_, size, time)) in a.iter().enumerate() {
        let Some(j) = pairs[i] else {
            m.a[i] = true;
            continue;
        };
        m.b[j] = false;
        let (_, bsize, btime) = &b[j];
        match (time, btime) {
            (Some(x), Some(y)) if x.abs_diff(*y) > DIFF_SLACK && !hours_off(fat, (*size, *time), (*bsize, *btime)) => {
                if x > y {
                    m.a[i] = true;
                } else {
                    m.b[j] = true;
                }
            }
            _ if size.is_some() && bsize.is_some() && size != bsize => {
                m.a[i] = true;
                m.b[j] = true;
            }
            _ => m.same += 1,
        }
    }
    m
}

// The status line after a compare with pane `pane` (0-based): how many were selected on each side.
pub(crate) fn diff_note(ko: bool, here: usize, there: usize, pane: usize, same: usize, filtered: bool) -> String {
    let p = pane + 1;
    let note = match (ko, here + there == 0, same == 0) {
        (false, false, _) => format!("Selected the different files: {here} here · {there} in pane {p} ({same} the same)"),
        (true, false, _) => format!("다른 파일 선택: 여기 {here}개 · 패널 {p}에 {there}개 (같은 파일 {same}개)"),
        // only folders (or nothing) on both sides
        (false, true, true) => "No files to compare in either folder".to_string(),
        (true, true, true) => "두 폴더 모두 비교할 파일이 없습니다".to_string(),
        (false, true, false) => format!("The files in both folders are the same (by name, size and date modified, {same})"),
        (true, true, false) => format!("두 폴더의 파일이 같습니다 (이름·크기·수정한 날짜 기준, {same}개)"),
    };
    // a filter hides files from the compare: one hidden on one side shows up as "only on the other"
    match (filtered, ko) {
        (false, _) => note,
        (true, false) => note + " · filter on",
        (true, true) => note + " · 필터 적용 중",
    }
}

// Something to compare: both folders on disk, and not the same one.
pub(crate) fn diff_ok(here: &str, there: &str) -> bool {
    is_fs(here) && is_fs(there) && !crate::session::same_dir(here, there)
}

// The pane rows (pane, menu label, folder it showed) under `base` (ID_DIFF_TO, ID_HAVE_TO), grey where there is
// nothing to compare, and all of them when not `live`.
unsafe fn diff_rows(menu: HMENU, base: usize, here: &str, others: &[(usize, HSTRING, String)], live: bool) {
    for (k, label, path) in others {
        let flags = if live && diff_ok(here, path) { MF_STRING } else { MF_STRING | MF_GRAYED };
        _ = AppendMenuW(menu, flags, base + k, label);
    }
}

// The ⇄ menu's submenus of them (letters I and `), before the WinMerge lookup so they are there without WinMerge too.
pub(crate) unsafe fn diff_submenu(menu: HMENU, src: usize, base: usize, title: (&'static str, &'static str), others: &[(usize, HSTRING, String)], live: bool) {
    let here = app(|a| a.s.paths[src].clone());
    let Ok(sub) = CreatePopupMenu() else { return };
    diff_rows(sub, base, &here, others, live);
    if others.is_empty() {
        // a grey filler row (the heading is grey, so it never shows) lets the status line tell what this is
        _ = AppendMenuW(sub, MF_STRING | MF_GRAYED, base + src, &HSTRING::from(tr2(title)));
    }
    let flags = if live && others.iter().any(|(_, _, p)| diff_ok(&here, p)) { MF_POPUP } else { MF_POPUP | MF_GRAYED };
    _ = AppendMenuW(menu, flags, sub.0 as usize, &HSTRING::from(tr2(title)));
}

// The other live panes: (pane, shown name, folder, colour label), and this pane's folder.
unsafe fn diff_panes(src: usize) -> (String, Vec<(usize, String, String, u8)>) {
    app(|a| {
        let live = a.panes.iter().enumerate().take(a.s.panes()).filter(|(k, _)| *k != src);
        let rows = live.filter_map(|(k, p)| Some((k, p.as_ref()?.disp.clone(), a.s.paths[k].clone(), a.s.tints[k]))).collect();
        (a.s.paths[src].clone(), rows)
    })
}

// The view's files by index (folders and items with no name left out), from the properties it already holds.
pub(crate) unsafe fn diff_items(fv: &IFolderView2, n: i32) -> (Vec<i32>, Vec<DiffItem>) {
    use windows::Win32::Storage::EnhancedStorage::{PKEY_DateModified, PKEY_Size};
    let one = |k: i32| -> Option<DiffItem> {
        let it = fv.GetItem::<IShellItem>(k).ok()?;
        let attr = it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).unwrap_or_default().0;
        if real_folder(attr) {
            return None;
        }
        // the parsing name: with extensions hidden, a.txt and a.doc are both "a" on display
        let name = pwstr(it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok()?);
        let it2 = it.cast::<IShellItem2>().ok();
        let size = it2.as_ref().and_then(|i| i.GetUInt64(&PKEY_Size).ok());
        let time = it2.as_ref().and_then(|i| i.GetFileTime(&PKEY_DateModified).ok()).map(|t| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64);
        Some((name, size, time.filter(|&t| t != 0)))
    };
    (0..n).filter_map(|k| one(k).map(|d| (k, d))).unzip()
}

// `hits` (ascending) selected in pane i's view and nothing else; the first one focused and shown in that view
// (the keyboard stays where it is). No hits: its selection cleared.
pub(crate) unsafe fn diff_apply(i: usize, fv: &IFolderView2, hits: &[i32]) {
    let Some(&first) = hits.first() else {
        if let Some(sv) = view_of::<IShellView>(i) {
            _ = sv.SelectItem(std::ptr::null(), SVSI_DESELECTOTHERS.0 as u32);
        }
        return;
    };
    _ = bulk_select(fv, |k| {
        let flags = if k == first {
            SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0 | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0
        } else if hits.binary_search(&k).is_ok() {
            SVSI_SELECT.0
        } else {
            return false;
        };
        fv.SelectItem(k, flags as u32).is_ok()
    });
}

// Compares pane src (showing `here` when asked) with pane k (showing `there`): a beep if either moved on since.
// Over 10,000 items on either side: nothing touched on both. Otherwise both selections are replaced.
pub(crate) unsafe fn diff_select(src: usize, k: usize, here: &str, there: &str) {
    let now = app(|a| (src < a.s.panes() && k < a.s.panes()).then(|| (a.s.paths[src].clone(), a.s.paths[k].clone())));
    let views = (view_of::<IFolderView2>(src), view_of::<IFolderView2>(k));
    let (Some((h, t)), (Some(fa), Some(fb))) = (now, views) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    if h != here || t != there || !diff_ok(&h, &t) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let count = |fv: &IFolderView2| fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
    let (na, nb) = (count(&fa), count(&fb));
    if na as u32 > SEND_MAX || nb as u32 > SEND_MAX {
        warn(tr("Too many items to compare (over 10,000)", "항목이 너무 많아 비교하지 않음 (1만 개 초과)").into());
        return;
    }
    let ((ia, a), (ib, b)) = (diff_items(&fa, na), diff_items(&fb, nb));
    let m = diff_marks(&a, &b, on_fat(&h) != on_fat(&t));
    let hits = |idx: &[i32], marks: &[bool]| idx.iter().zip(marks).filter(|(_, &on)| on).map(|(&k, _)| k).collect::<Vec<i32>>();
    let (ha, hb) = (hits(&ia, &m.a), hits(&ib, &m.b));
    diff_apply(src, &fa, &ha);
    diff_apply(k, &fb, &hb);
    let filtered = narrowed(src) || narrowed(k);
    set_note(diff_note(KO.load(Ordering::Relaxed), ha.len(), hb.len(), k, m.same, filtered));
}

// A diff row picked (⇄ menu or Shift+F2's list): only the folder the menu showed for that pane.
pub(crate) unsafe fn diff_pick(src: usize, k: usize, here: &str, others: &[(usize, HSTRING, String)]) {
    match others.iter().find(|(i, ..)| *i == k) {
        Some((_, _, there)) => diff_select(src, k, here, there),
        None => _ = MessageBeep(MB_ICONWARNING),
    }
}

thread_local! {
    // Shift+F2 with several panes to compare: the pane it was pressed in; its list opens once F2 and Shift are up
    pub(crate) static DIFF_KEY: Cell<Option<usize>> = const { Cell::new(None) };
}

// Shift+F2 in pane src's list: with one other pane to compare, at once; with more, their list when the keys are
// let go (a Shift still held would type the pane digit as '!', '@' …); with none, why not.
pub(crate) unsafe fn diff_key(src: usize) {
    let (here, rows) = diff_panes(src);
    let ok: Vec<&(usize, String, String, u8)> = rows.iter().filter(|(_, _, p, _)| diff_ok(&here, p)).collect();
    match ok.as_slice() {
        [] if !is_fs(&here) => warn(tr("Compare: this pane doesn't show a folder on disk", "비교: 이 패널은 디스크의 폴더가 아님").into()),
        [] => warn(tr("Compare: no other pane shows another folder on disk", "비교: 다른 폴더를 보여 주는 패널이 없음").into()),
        [(k, _, there, _)] => diff_select(src, *k, &here, there),
        _ => DIFF_KEY.set(Some(src)),
    }
}

// Shift+F2's pane list, under the pane's ⇄ button as Ctrl+M's menu opens.
pub(crate) unsafe fn diff_menu(h: HWND, src: usize) {
    let (here, rows) = diff_panes(src);
    let label = |k: usize, t: u8, disp: &str| HSTRING::from(pane_label(tr("Pane", "패널"), k, if t == 0 { "" } else { tint_name(t) }, disp));
    let others: Vec<(usize, HSTRING, String)> = rows.iter().map(|(k, disp, path, t)| (*k, label(*k, *t, disp), path.clone())).collect();
    let Ok(menu) = CreatePopupMenu() else { return };
    _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(tr("Compare with (select the files only there or newer):", "비교할 패널 (한쪽에만 있거나 더 새 파일 선택):")));
    _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    diff_rows(menu, ID_DIFF_TO, &here, &others, true);
    let mut chips = MenuSwatches::new(app(|a| a.dpi)); // dropped after DestroyMenu
    for (k, _, _, t) in &rows {
        if let Some(c) = tint_color(*t) {
            chips.put(menu, ID_DIFF_TO + k, Some(c));
        }
    }
    let mut rc = RECT::default();
    if let Some(b) = pane_ctl(src, ID_OPEN_IN) {
        _ = GetWindowRect(b, &mut rc);
    }
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, rc.left, rc.bottom, None, h, None).0 as usize;
    // picked with Enter: its auto-repeats would open a file in the list
    if GetKeyState(VK_RETURN.0 as i32) < 0 {
        app(|a| a.held = Some(VK_RETURN.0));
    }
    _ = DestroyMenu(menu);
    match open_in_pick(pick) {
        OpenPick::Nothing => {}
        OpenPick::Diff(k) => diff_pick(src, k, &here, &others),
        _ => _ = MessageBeep(MB_ICONWARNING),
    }
}

pub(crate) unsafe fn paint_match(h: HWND) {
    let desel = app(|a| a.matcher.as_ref().is_some_and(|m| m.desel));
    let g = match_geo_now(desel);
    let font = app(|a| a.font);
    buffered(h, |dc, rc| {
        fill(dc, rc, pal().card);
        frame(dc, rc, 1, pal().line);
        text(dc, g.label, match_label(desel), font, pal().sub, DT_LEFT);
        fill(dc, g.field, pal().pill);
    });
}

pub(crate) extern "system" fn match_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => paint_match(h),
            WM_ERASEBKGND => return LRESULT(1),
            WM_CTLCOLOREDIT => return edit_colors(wp),
            WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)),
            // the hold stays: a held Enter must not open files once the list has focus again
            WM_DESTROY => {
                // the box's name comes off out of app() (the reader may call back in), so a reused HWND value
                // doesn't inherit it
                if let Some(edit) = app(|a| a.matcher.as_ref().map(|m| m.edit)) {
                    a11y_clear(edit);
                }
                app(|a| a.matcher = None);
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

// ---------- the ⇄ menu's ?: older versions of a file (report_v1, _v2, _final, Shift+F5's dated copies) ----------
// The "keep the last N" rule of backup programs and dupeGuru's grouping by file name, for versions named by hand.

pub(crate) const ID_OLDVER: usize = 1202; // ⇄ menu (1201 is ID_CHANGED)
const VER_SEP: [char; 4] = [' ', '_', '-', '.'];

// The kinds of version words; numbers are compared only within one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum VerKind {
    Number,
    Final,
    Edit,
}

// What version_key reads in a file name.
#[derive(Debug, PartialEq)]
pub(crate) struct Version {
    pub(crate) key: (String, String), // the name without its version marks, and ".ext": lower case, letters joined
    pub(crate) mark: Option<(VerKind, Vec<u64>)>, // the last mark: v1.3 is [1, 3], a word with no number [1]
    pub(crate) stamped: bool, // a dated copy (Shift+F5)
}

// "report (2026-11-27 14.30)", also with " (2)" after it: "report".
fn cut_stamp(s: &str) -> Option<&str> {
    fn paren(s: &str) -> Option<(&str, &str)> {
        s.strip_suffix(')')?.rsplit_once(" (")
    }
    let dated = |t: &str| t.len() == 16 && t.bytes().zip(*b"0000-00-00 00.00").all(|(c, p)| if p == b'0' { c.is_ascii_digit() } else { c == p });
    let (mut base, mut t) = paren(s)?;
    if !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit()) {
        (base, t) = paren(base)?;
    }
    dated(t).then_some(base)
}

// "report_v2", "report (final)": what is before the mark, and the mark. A word needs a separator or its own ( ).
fn cut_mark(s: &str) -> Option<(&str, (VerKind, Vec<u64>))> {
    use VerKind::*;
    const WORDS: [(&str, VerKind); 8] = [("ver", Number), ("rev", Number), ("v", Number), ("최종본", Final), ("최종", Final), ("final", Final), ("수정본", Edit), ("수정", Edit)];
    let inner = s.strip_suffix(')').and_then(|x| x.rsplit_once('('));
    let tok = inner.map_or(s, |(_, t)| t);
    let head = tok.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    let num = &tok[head.len()..];
    WORDS.iter().find_map(|&(word, kind)| {
        let before = head.strip_suffix(word)?;
        let n: Vec<u64> = match kind {
            Number => num.split('.').map(|d| d.parse().ok()).collect::<Option<_>>()?,
            _ if num.is_empty() => vec![1],
            _ => vec![num.parse().ok()?],
        };
        match inner {
            Some((base, _)) => before.is_empty().then_some((base, (kind, n))),
            None => before.ends_with(VER_SEP).then_some((before, (kind, n))),
        }
    })
}

/// A file name taken apart: its version marks peeled off the end one by one. Not a mark: "(1)" or a date alone
/// (often another document), and one with nothing left before it ("(v2).docx", "_final.docx").
pub(crate) fn version_key(name: &str) -> Version {
    let name = composed(name).unwrap_or_else(|| name.to_string()).to_lowercase();
    let (mut stem, ext) = stamp_ext(&name);
    let (mut mark, mut stamped) = (None, false);
    loop {
        let (base, m) = match (cut_stamp(stem), cut_mark(stem)) {
            (Some(base), _) => (base, None),
            (None, Some((base, m))) => (base.trim_end_matches(VER_SEP), Some(m)),
            (None, None) => break,
        };
        if base.trim_matches(VER_SEP).is_empty() {
            break;
        }
        stamped |= m.is_none();
        mark = mark.or(m);
        stem = base;
    }
    Version { key: (stem.to_string(), ext.to_string()), mark, stamped }
}

/// The older versions among a folder's files: (their places, ascending; groups; bytes). Files alike but for the marks,
/// one marked at least, are a group. The one modified last stays; of the same time (a copy has its original's) the
/// name with no mark, then the highest number, then not a dated copy. A higher number of the same kind saved earlier
/// stays too, and so does another kind of mark of the same time; a group with a date not read is left alone.
pub(crate) fn old_versions(items: &[DiffItem]) -> (Vec<usize>, usize, u64) {
    let mut by_name: std::collections::HashMap<(String, String), Vec<(usize, Version)>> = Default::default();
    for (k, item) in items.iter().enumerate() {
        let mut v = version_key(&item.0);
        by_name.entry(std::mem::take(&mut v.key)).or_default().push((k, v));
    }
    let marked = |v: &Version| v.mark.is_some() || v.stamped;
    let (mut hits, mut groups) = (Vec::new(), 0);
    for g in by_name.values() {
        if !g.iter().any(|(_, v)| marked(v)) || g.iter().any(|(k, _)| items[*k].2.is_none()) {
            continue;
        }
        let rank = |(k, v): &(usize, Version)| (items[*k].2, !marked(v), v.mark.as_ref().map(|m| m.1.clone()), !v.stamped, std::cmp::Reverse(*k));
        let Some((newest, top)) = g.iter().max_by_key(|x| rank(x)) else { continue };
        let stays = |k: usize, v: &Version| match (&v.mark, &top.mark) {
            (Some(a), Some(b)) if a.0 == b.0 => a.1 > b.1,
            (Some(_), Some(_)) => items[k].2 == items[*newest].2,
            _ => false,
        };
        let before = hits.len();
        hits.extend(g.iter().filter(|(k, v)| k != newest && !stays(*k, v)).map(|(k, _)| *k));
        groups += usize::from(hits.len() > before);
    }
    hits.sort_unstable();
    let bytes = hits.iter().map(|&k| items[k].1.unwrap_or(0)).sum();
    (hits, groups, bytes)
}

/// The status line after it: `n` files selected in `groups` groups.
pub(crate) fn old_versions_note(ko: bool, n: usize, groups: usize, bytes: u64, filtered: bool) -> String {
    let s = match (ko, n) {
        (false, 0) => "No older versions to select in this folder".to_string(),
        (true, 0) => "이 폴더에 선택할 옛 버전 파일이 없습니다".to_string(),
        (false, _) => {
            let (v, g) = (if n == 1 { "version" } else { "versions" }, if groups == 1 { "group" } else { "groups" });
            format!("Selected {n} older {v} in {groups} {g} · {} · the newest of each kept · F8 steps through", human(bytes))
        }
        (true, _) => format!("옛 버전 {n}개 선택 ({groups}묶음) · {} · 묶음마다 최신은 남김 · F8로 하나씩 확인", human(bytes)),
    };
    s + clipsel_filter(ko, filtered)
}

/// The ⇄ menu's ?: old_versions of pane src's folder selected, whatever was; with none, the selection stays.
pub(crate) unsafe fn select_old_versions(src: usize) {
    let here = app(|a| a.s.paths[src].clone());
    let (Some(fv), true) = (view_of::<IFolderView2>(src), is_fs(&here)) else {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    };
    let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
    if n as u32 > SEND_MAX {
        warn(tr("Too many items to look through (over 10,000)", "항목이 너무 많아 찾지 않음 (1만 개 초과)").into());
        return;
    }
    let (idx, items) = diff_items(&fv, n);
    let (hits, groups, bytes) = old_versions(&items);
    if !hits.is_empty() {
        diff_apply(src, &fv, &hits.iter().map(|&k| idx[k]).collect::<Vec<i32>>());
    }
    let note = old_versions_note(KO.load(Ordering::Relaxed), hits.len(), groups, bytes, narrowed(src));
    set_note(tc_step(note, app(|a| a.s.tc_keys)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel(names: &[&str]) -> Sel {
        Sel { paths: names.iter().map(|n| format!(r"C:\a\{n}")).collect(), partial: false }
    }

    fn paths(names: &[&str]) -> Vec<String> {
        sel(names).paths
    }

    #[test]
    fn match_conditions() {
        use Cond::*;
        const DAY: u64 = 24 * HOUR;
        // 1024 steps, any case, a fraction, spaces around the number
        assert_eq!(parse_match(">1KB"), Ok((String::new(), vec![Bigger(1024)])));
        assert_eq!(parse_match("<1.5gb"), Ok((String::new(), vec![Smaller(1024 * 1024 * 1024 * 3 / 2)])));
        assert_eq!(parse_match("> 10 Mb ; <2B; >1tb"), Ok((String::new(), vec![Bigger(10 << 20), Smaller(2), Bigger(1 << 40)])));
        assert_eq!(parse_match("<7d;>2W;>12h;<.5d"), Ok((String::new(), vec![Newer(7 * DAY), Older(14 * DAY), Older(12 * HOUR), Newer(DAY / 2)])));
        // names and conditions mixed: the names make the same spec as before
        assert_eq!(parse_match("*.mp4; >500MB; holiday"), Ok(("*.mp4;*holiday*".to_string(), vec![Bigger(500 << 20)])));
        // what can't be read is said back as typed (no guessing what a bare m or no unit means)
        for bad in [">abc", "<5XB", "<5m", ">10", ">", "<-5MB", ">1e3KB", ">infKB", ">1.2.3MB", "<7 days", ">=5MB", "!>10MB", "! <7d", "!!>10MB"] {
            assert_eq!(parse_match(&format!("*.jpg; {bad}")), Err(bad.to_string()), "{bad}");
        }
        assert_eq!(parse_match("*.mp4;!샘플;>500MB;!"), Ok(("*.mp4;!*샘플*".to_string(), vec![Bigger(500 << 20)])));
        // no '<' or '>': exactly the spec it was before
        for t in ["*.jpg;*.png", "pdf; *.txt", "a b", "", " ; ", "x?.doc", "!*.tmp"] {
            assert_eq!(parse_match(t), Ok((filter_spec(t), vec![])), "{t}");
        }
        // far too big: kept in u64
        assert_eq!(parse_match(">99999999999999999999TB"), Ok((String::new(), vec![Bigger(u64::MAX)])));
    }

    #[test]
    fn condition_checks() {
        use Cond::*;
        const NOW: u64 = 133_000_000_000_000_000;
        const DAY: u64 = 24 * HOUR;
        assert!(cond_ok(Bigger(10), Some(11), None, NOW) && !cond_ok(Bigger(10), Some(10), None, NOW));
        assert!(cond_ok(Smaller(10), Some(9), None, NOW) && !cond_ok(Smaller(10), Some(10), None, NOW));
        assert!(cond_ok(Newer(7 * DAY), None, Some(NOW - 6 * DAY), NOW) && !cond_ok(Newer(7 * DAY), None, Some(NOW - 8 * DAY), NOW));
        assert!(cond_ok(Older(30 * DAY), None, Some(NOW - 31 * DAY), NOW) && !cond_ok(Older(30 * DAY), None, Some(NOW - DAY), NOW));
        // a date in the future is just modified, never "older"
        assert!(!cond_ok(Older(30 * DAY), None, Some(NOW + DAY), NOW) && cond_ok(Newer(DAY), None, Some(NOW + DAY), NOW));
        // not read, or a zero date: no match either way
        for c in [Bigger(0), Smaller(u64::MAX), Older(0), Newer(u64::MAX)] {
            assert!(!cond_ok(c, None, None, NOW) && !cond_ok(c, None, Some(0), NOW), "{c:?}");
        }
    }

    #[test]
    fn bulk_steps() {
        use BulkNext::*;
        let was = BulkSeen { items: 20_000, sel: 50, focus: 7 };
        let seen = |items, sel, focus| BulkSeen { items, sel, focus };
        for (gone, now, at, there, again, want) in [
            (false, was, 900, true, 0, Go),
            (false, was, 20_000, true, 0, End),
            (true, was, 900, true, 0, Quiet), // another folder, or the pane closed
            (false, seen(0, 0, -1), 900, false, 0, Quiet),
            (false, seen(20_000, 1, 7), 900, true, 0, User), // a click
            (false, seen(20_000, 51, 7), 900, true, 0, User),
            (false, seen(20_000, 50, 8), 900, true, 0, User), // Ctrl+↓
            (false, seen(20_001, 1, 7), 900, true, 0, User), // a click as a file came
            (false, seen(20_003, 50, 7), 900, true, 0, Go), // files came after it
            (false, seen(20_003, 50, 7), 20_000, true, 0, Go), // and there are more to look at now
            (false, seen(20_001, 50, 8), 900, false, 0, Again), // one came before it
            (false, seen(19_998, 48, 5), 900, false, 0, Again), // two selected ones were deleted elsewhere
            (false, seen(19_998, 47, 5), 900, false, 0, User),
            (false, seen(20_000, 50, 300), 900, false, 2, Again), // sorted another way
            (false, seen(20_001, 50, 8), 900, false, BULK_AGAIN, Busy),
            (false, seen(20_001, 50, 7), 900, true, BULK_AGAIN, Go),
        ] {
            assert_eq!(bulk_next(gone, was, now, at, there, again), want, "{now:?} at {at}, there {there}, again {again}");
        }
    }

    #[test]
    fn bulk_notes() {
        assert_eq!(bulk_note(true, "*.tmp", false, 40), "*.tmp 고르는 중 40% · Esc로 멈춤");
        assert_eq!(bulk_note(true, "*.tmp", true, 40), "*.tmp 선택 해제 중 40% · Esc로 멈춤");
        assert_eq!(bulk_note(false, "*.tmp", false, 40), "Selecting *.tmp · 40% · Esc stops");
        assert_eq!(bulk_note(false, "*.tmp", true, 40), "Deselecting *.tmp · 40% · Esc stops");
        assert_eq!(bulk_stop_note(true, 1234, false), "멈춤: 지금까지 1,234개 선택");
        assert_eq!(bulk_stop_note(true, 1234, true), "멈춤: 지금까지 1,234개 선택 해제");
        assert_eq!(bulk_stop_note(false, 1234, false), "Stopped: 1,234 selected so far");
        assert_eq!(bulk_stop_note(false, 1234, true), "Stopped: 1,234 deselected so far");
    }

    // A made-up list of 25,000 walked in parts of 700 picks what one go picks, and counts the same, with `change` made
    // to it after part 10. on: all selected at first, and *.tmp taken out (Alt+Num−, which counts only what it takes out).
    #[test]
    fn bulk_in_parts() {
        type List = Vec<(String, bool)>;
        let hit = |name: &str| name.ends_with(".tmp");
        let run = |on: bool, change: &dyn Fn(&mut List)| -> (usize, usize, u8) {
            let mut list: List = (0..25_000).map(|k| (format!("{k:05}.{}", if k % 7 == 0 { "tmp" } else { "log" }), on)).collect();
            let seen = |l: &List| BulkSeen { items: l.len() as i32, sel: l.iter().filter(|x| x.1).count() as i32, focus: -1 };
            let mut w = BulkWalk { real: on, was: seen(&list), ..Default::default() };
            for part in 0.. {
                if part == 10 {
                    change(&mut list);
                }
                let there = w.last.is_none() || list.get(w.at as usize - 1).map(|x| &x.0) == w.last.as_ref();
                let now = seen(&list);
                match w.next(false, now, there) {
                    BulkNext::Go | BulkNext::Again => {}
                    end => {
                        assert_eq!(end, BulkNext::End);
                        break;
                    }
                }
                let left = Cell::new(700);
                let each = |k: i32| {
                    let x = &mut list[k as usize];
                    let take = hit(&x.0) && (!on || x.1);
                    if take {
                        x.1 = !on;
                    }
                    take
                };
                w.part(now.items, each, || {
                    left.set(left.get() - 1);
                    left.get() > 0
                });
                w.last = list.get(w.at as usize - 1).map(|x| x.0.clone());
                w.was = seen(&list);
            }
            assert!(list.iter().all(|x| !hit(&x.0) || x.1 != on), "one left out");
            (w.n, list.iter().filter(|x| hit(&x.0)).count(), w.again)
        };
        let whole = (0..25_000).filter(|k| k % 7 == 0).count();
        for on in [false, true] {
            assert_eq!(run(on, &|_| {}), (whole, whole, 0));
            // files that come (not selected) after it are reached without starting over; one before it starts it over, and
            // nothing is counted twice
            let more = |n: usize| if on { whole } else { whole + n };
            assert_eq!(run(on, &|l| l.extend((0..900).map(|k| (format!("new{k}.tmp"), false)))), (more(900), whole + 900, 0));
            assert_eq!(run(on, &|l| l.insert(3, ("new.tmp".into(), false))), (more(1), whole + 1, 1));
        }
        // selected files deleted elsewhere: still all of the rest
        assert_eq!(run(false, &|l| drop(l.drain(..70))), (whole - 10, whole - 10, 1));
    }

    // Ctrl+Shift+X: the unselected names go; a name a selected item shares (search results) stays.
    #[test]
    fn unpicked_names() {
        let hide = |items: &[(&str, bool)]| {
            let mut v: Vec<String> = unpicked(items.iter().map(|(n, p)| (n.to_string(), *p)).collect()).into_iter().collect();
            v.sort();
            v
        };
        assert_eq!(hide(&[("a.txt", false), ("b.txt", true), ("Sub", false)]), ["Sub", "a.txt"]);
        assert!(hide(&[("a.txt", true), ("a.txt", false)]).is_empty());
        assert!(hide(&[("a.txt", false), ("a.txt", true)]).is_empty());
    }

    // F8 / Shift+F8: the next / previous selected place from the focus's, round the ends.
    #[test]
    fn selection_steps() {
        let sel_step = selected_step;
        let sel = [2, 5, 9];
        assert_eq!(sel_step(&[], Some(3), 1), None);
        // no focus (or not in the walked order): F8 the first, Shift+F8 the last
        assert_eq!((sel_step(&sel, None, 1), sel_step(&sel, None, -1)), (Some((0, false)), Some((2, false))));
        // the focus outside the selection: the nearest one that way
        assert_eq!((sel_step(&sel, Some(3), 1), sel_step(&sel, Some(3), -1)), (Some((1, false)), Some((0, false))));
        assert_eq!((sel_step(&sel, Some(0), 1), sel_step(&sel, Some(12), -1)), (Some((0, false)), Some((2, false))));
        // on a selected one: the next / previous
        assert_eq!((sel_step(&sel, Some(5), 1), sel_step(&sel, Some(5), -1)), (Some((2, false)), Some((0, false))));
        // past the ends: round to the other end
        assert_eq!((sel_step(&sel, Some(9), 1), sel_step(&sel, Some(2), -1)), (Some((0, true)), Some((2, true))));
        assert_eq!((sel_step(&sel, Some(10), 1), sel_step(&sel, Some(1), -1)), (Some((0, true)), Some((2, true))));
        // one selected item: there from anywhere; already on it, it stays and nothing went round
        assert_eq!((sel_step(&[4], Some(4), 1), sel_step(&[4], Some(4), -1)), (Some((0, false)), Some((0, false))));
        assert_eq!((sel_step(&[4], Some(7), 1), sel_step(&[4], Some(1), 1)), (Some((0, true)), Some((0, false))));
        assert_eq!(sel_step_note(false, 3, 12, "a.txt", false, false), "Selected 3/12 · a.txt");
        assert_eq!(sel_step_note(true, 1, 12, "a.txt", true, false), "선택 1/12 · a.txt · 처음으로");
        assert_eq!(sel_step_note(false, 12, 12, "a.txt", true, true), "Selected 12/12 · a.txt · round to the last");
    }

    // Alt+End / Alt+Home: which group an item is in, by the sort column.
    #[test]
    fn edge_groups() {
        use EdgeKey::*;
        let name = |n: &str| edge_key(false, EdgeVal::Name(n.into()));
        assert_eq!([name("보고서.hwp"), name("비용"), name("ㅂ"), name("까치")], [Letter('ㅂ'), Letter('ㅂ'), Letter('ㅂ'), Letter('ㄲ')]);
        assert_eq!([name("apple"), name("Axe"), name("1.txt"), name("99")], [Letter('A'), Letter('A'), Digit, Digit]);
        assert_eq!([name("_x"), name("(1)"), name("漢字"), name("")], [Sign, Sign, Sign, Unknown]);
        let size = |s: u64| edge_key(false, EdgeVal::Size(Some(s)));
        assert_eq!([size(0), size((1 << 20) - 1), size(1 << 20), size((100 << 20) - 1)], [Size(0), Size(0), Size(1), Size(1)]);
        assert_eq!([size(100 << 20), size((1 << 30) - 1), size(1 << 30), size(u64::MAX)], [Size(2), Size(2), Size(3), Size(3)]);
        assert_eq!(edge_key(false, EdgeVal::Size(None)), Unknown);
        // the day turns at local midnight: 15:00 UTC in a zone 9 hours ahead
        const MIDNIGHT: u64 = (155_000 * 24 + 15) * HOUR;
        let zone = windows::Win32::System::Time::TIME_ZONE_INFORMATION { Bias: -540, ..Default::default() };
        let day = |t: u64| edge_key(false, EdgeVal::Day(Some(crate::rename::local_date_in(t, Some(&zone)))));
        assert!(matches!(day(MIDNIGHT), Day(..)) && day(MIDNIGHT) == day(MIDNIGHT + 24 * HOUR - 1));
        assert!(day(MIDNIGHT) != day(MIDNIGHT - 1) && day(MIDNIGHT) != day(MIDNIGHT + 24 * HOUR));
        assert_eq!([edge_key(false, EdgeVal::Day(None)), edge_key(false, EdgeVal::Day(Some([0; 6]))), edge_key(false, EdgeVal::Other)], [File, File, File]);
        assert_eq!([edge_key(false, EdgeVal::Kind(Some("PDF".into()))), edge_key(false, EdgeVal::Kind(Some(String::new())))], [Kind("PDF".into()), Unknown]);
        // a folder is a folder whatever the column
        assert_eq!([edge_key(true, EdgeVal::Name("a".into())), edge_key(true, EdgeVal::Size(None))], [Folder, Folder]);
    }

    #[test]
    fn edge_columns() {
        use windows::Win32::Storage::EnhancedStorage::{PKEY_DateModified, PKEY_ItemNameDisplay, PKEY_ItemTypeText};
        let (kind, name, date) = (Some(PKEY_ItemTypeText), Some(PKEY_ItemNameDisplay), Some(PKEY_DateModified));
        assert_eq!([edge_col(kind, name), edge_col(kind, None), edge_col(kind, kind)], [kind; 3]);
        assert_eq!([edge_col(date, name), edge_col(date, date), edge_col(None, name), edge_col(date, None)], [name, date, name, None]);
    }

    #[test]
    fn edge_steps() {
        let step = |s: &str, cur: Option<usize>, dir: i32, extend: bool| {
            let v: Vec<char> = s.chars().collect();
            edge_step(v.len(), cur, dir, extend, |p| EdgeKey::Letter(v[p]))
        };
        let s = "AABBBC";
        // End: the next group's first, in the last group its last
        assert_eq!([step(s, Some(0), 1, false), step(s, Some(3), 1, false), step(s, Some(5), 1, false)], [Some(2), Some(5), Some(5)]);
        // Home: this group's first, from there the one before's
        assert_eq!([step(s, Some(4), -1, false), step(s, Some(2), -1, false), step(s, Some(0), -1, false)], [Some(2), Some(0), Some(0)]);
        // Shift+End: this group's last, from there the next one's; Shift+Home as Home
        assert_eq!([step(s, Some(2), 1, true), step(s, Some(4), 1, true), step(s, Some(1), 1, true), step(s, Some(5), 1, true)], [Some(4), Some(5), Some(4), Some(5)]);
        assert_eq!([step(s, Some(4), -1, true), step(s, Some(2), -1, true)], [Some(2), Some(0)]);
        // the other way round (Z→A), one group, no focus, an empty list
        assert_eq!([step("CBBA", Some(0), 1, false), step("CBBA", Some(3), -1, false)], [Some(1), Some(1)]);
        assert_eq!([step("AAA", Some(1), 1, false), step("AAA", Some(1), -1, false)], [Some(2), Some(0)]);
        assert_eq!([step(s, None, 1, false), step(s, None, -1, false), step(s, None, 1, true)], [Some(2), Some(0), Some(1)]);
        assert_eq!([step("", None, 1, false), step("", Some(3), -1, true)], [None, None]);
    }

    #[test]
    fn edge_notes() {
        assert_eq!(edge_note(true, &EdgeKey::Day(2026, 12, 9), false, 38, 412), "2026-12-09 · 38/412");
        assert_eq!(edge_note(true, &EdgeKey::Letter('ㅂ'), true, 120, 412), "파일 시작 · ㅂ · 120/412");
        assert_eq!(edge_note(false, &EdgeKey::File, true, 7, 90), "Files start · 7/90");
        assert_eq!(edge_note(false, &EdgeKey::Size(1), false, 7, 90), "1–100 MB · 7/90");
        assert_eq!(edge_sel_note(true, &EdgeKey::Letter('ㅂ'), 23), "ㅂ 23개 선택에 더함");
        assert_eq!(edge_sel_note(false, &EdgeKey::Folder, 3), "Added 3 to the selection · folders");
    }

    #[test]
    fn remember_keeps_real_choices() {
        let mut m = Vec::new();
        // one item (the click into a folder), a partial selection, the same items as now: not kept
        remember_sel(&mut m, r"C:\a", sel(&["x"]), &[]);
        remember_sel(&mut m, r"C:\a", Sel { partial: true, ..sel(&["x", "y"]) }, &[]);
        remember_sel(&mut m, r"C:\a", sel(&["x", "y"]), &paths(&["Y", "x"]).iter().map(|p| p.to_uppercase()).collect::<Vec<_>>());
        assert!(m.is_empty());
        remember_sel(&mut m, r"C:\a", sel(&["x", "y"]), &paths(&["x"]));
        remember_sel(&mut m, r"C:\a", sel(&["p", "q", "r"]), &[]);
        // the same items again move to the front instead of taking a second place
        remember_sel(&mut m, r"c:\A", sel(&["y", "x"]), &[]);
        assert_eq!(m.iter().map(|(_, p)| p.len()).collect::<Vec<_>>(), [2, 3]);
        // a third in that folder pushes out its oldest
        remember_sel(&mut m, r"C:\a", sel(&["s", "t"]), &[]);
        assert_eq!(m, [(r"C:\a".to_string(), paths(&["s", "t"])), (r"c:\A".to_string(), paths(&["y", "x"]))]);
    }

    #[test]
    fn remember_bounds() {
        let mut m = Vec::new();
        for k in 0..20 {
            remember_sel(&mut m, &format!(r"C:\d{k}"), sel(&["x", "y"]), &[]);
        }
        // 16 folders, the ones used longest ago gone
        assert_eq!(m.len(), 16);
        assert_eq!((m[0].0.as_str(), m[15].0.as_str()), (r"C:\d19", r"C:\d4"));
        // 20k paths in all: the oldest selections go, the newest always stays
        let big = |n: usize| Sel { paths: (0..n).map(|k| format!(r"C:\b\{k}")).collect(), partial: false };
        remember_sel(&mut m, r"C:\b", big(10_000), &[]);
        remember_sel(&mut m, r"C:\c", big(9_990), &[]);
        assert!(m.iter().map(|(_, p)| p.len()).sum::<usize>() <= 20_000);
        assert_eq!((m[0].0.as_str(), m[1].0.as_str(), m.len()), (r"C:\c", r"C:\b", 7));
    }

    #[test]
    fn growing_is_a_subset() {
        // Ctrl+click / Shift+arrow adding items: the step before is not kept
        assert!(sub_sel(&paths(&["x", "y"]), &paths(&["Y", "z", "x"]).iter().map(|p| p.to_uppercase()).collect::<Vec<_>>()));
        assert!(sub_sel(&paths(&["x", "y"]), &paths(&["y", "x"])));
        // one taken away, or another choice: kept
        assert!(!sub_sel(&paths(&["x", "y", "z"]), &paths(&["x", "y"])));
        assert!(!sub_sel(&paths(&["x", "y"]), &paths(&["x", "z", "w"])));
    }

    #[test]
    fn restore_picks_another() {
        let mut m = Vec::new();
        remember_sel(&mut m, r"C:\a", sel(&["x", "y"]), &[]);
        remember_sel(&mut m, r"C:\a", sel(&["p", "q", "r"]), &[]);
        remember_sel(&mut m, r"C:\b", sel(&["z", "w"]), &[]);
        assert_eq!(prev_sel(&m, r"C:\a", &[]), Some(&paths(&["p", "q", "r"])));
        // what is selected now is skipped: Num/ again goes back and forth
        assert_eq!(prev_sel(&m, r"c:\a", &paths(&["r", "q", "p"])), Some(&paths(&["x", "y"])));
        assert_eq!(prev_sel(&m, r"C:\c", &[]), None);
        assert_eq!(prev_sel(&m, r"C:\b", &paths(&["w", "z"])), None);
    }

    #[test]
    fn arrived_notes() {
        assert_eq!(arrived_note(true, false, 12, 12, "Backup", true), "방금 복사한 12개 선택 · Backup");
        assert_eq!(arrived_note(false, true, 12, 12, "Backup", false), "Selected the 12 just moved · Backup");
        assert_eq!(arrived_note(true, true, 10, 12, "Backup", false), "방금 이동한 12개 중 10개 선택 · Backup");
        assert_eq!(arrived_note(false, false, 10, 12, "Backup", true), "Selected 10 of the 12 just copied · Backup · filter on");
        assert_eq!(arrived_note(true, false, 0, 12, "Backup", true), "방금 복사한 12개가 이 목록에 없음 · Backup · 필터 적용 중");
        assert_eq!(arrived_note(false, false, 0, 12, "Backup", false), "None of the 12 just copied are in this list · Backup");
        assert_eq!(arrived_note(false, false, 1, 1, "Backup", false), "Selected the item just copied · Backup");
        assert_eq!(arrived_note(false, true, 0, 1, "Backup", false), "The item just moved isn't in this list · Backup");
    }

    #[test]
    fn restore_notes() {
        assert_eq!(restore_note(false, 30, 30), "Restored the earlier selection (30)");
        assert_eq!(restore_note(false, 28, 30), "Restored 28 of 30 (2 not here)");
        assert_eq!(restore_note(true, 30, 30), "이전 선택 30개 되살림");
        assert_eq!(restore_note(true, 28, 30), "이전 선택 30개 중 28개 되살림 (2개 없음)");
    }

    // (names of the items picked, names in the list, those not found) against a folder of `names` (a trailing '\' a folder)
    fn listed(text: &str, names: &[&str]) -> (Vec<String>, usize, Vec<String>) {
        let items: Vec<(&str, bool)> = names.iter().map(|n| (n.trim_end_matches('\\'), n.ends_with('\\'))).collect();
        let p = list_pick(text, &ListIndex::new(items.iter().copied()));
        (p.hits.iter().map(|&k| items[k].0.to_string()).collect(), p.want, p.missing)
    }

    #[test]
    fn list_names_and_numbers() {
        let dir = ["IMG_1234.JPG", "IMG_1234.CR3", "DSC01250.jpg", "IMG_0123.jpg", "a, b.txt", "Report 2026.docx", "2026.pdf", "Report.pdf", "2026.backup\\"];
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // whole name, any case; without the extension both files; a bare number against the last number, zeros off
        assert_eq!(listed("img_1234.jpg", &dir), (s(&["IMG_1234.JPG"]), 1, s(&[])));
        assert_eq!(listed("IMG_1234", &dir), (s(&["IMG_1234.JPG", "IMG_1234.CR3"]), 1, s(&[])));
        assert_eq!(listed("1250\r\n0123", &dir), (s(&["DSC01250.jpg", "IMG_0123.jpg"]), 2, s(&[])));
        // '12' is not 0123's number; a long number never overflows
        assert_eq!(listed("12, 99999999999999999999999", &dir), (s(&[]), 2, s(&["12", "99999999999999999999999"])));
        // a name with a comma is taken whole before the line is split
        assert_eq!(listed("\"a, b.txt\"", &dir), (s(&["a, b.txt"]), 1, s(&[])));
        // commas, semicolons, tabs and spaces; quotes and a path's folders off; each name once
        assert_eq!(listed("1234;\t1250, '0123'\nC:\\x\\IMG_1234.CR3\n1250", &dir).1, 4);
        assert_eq!(listed("D:/shoot/DSC01250.jpg", &dir).0, s(&["DSC01250.jpg"]));
        // the first way that finds something: 2026 is 2026.pdf, not every name ending in 2026; a folder keeps its dot
        assert_eq!(listed("2026", &dir).0, s(&["2026.pdf"]));
        assert_eq!(listed("2026.backup", &dir).0, s(&["2026.backup"]));
        // a mail: numbers with punctuation are found; its other words neither pick nor count ("Report" picks no file)
        let mail = "Hi, please pick these for Report:\n#1234 (1250), 1299 and 1301.\nThanks";
        assert_eq!(listed(mail, &dir), (s(&["IMG_1234.JPG", "IMG_1234.CR3", "DSC01250.jpg"]), 4, s(&["1299", "1301"])));
        // only numbers on a line, none here: each counts
        assert_eq!(listed("1299 1301", &dir), (s(&[]), 2, s(&["1299", "1301"])));
        // a name with spaces not here counts once, whole
        assert_eq!(listed("1234\nSummer party 2024.jpg", &dir).2, s(&["Summer party 2024.jpg"]));
        // nothing that looks like a list
        assert_eq!(listed("hello there\n\n  \n", &dir), (s(&[]), 0, s(&[])));
        assert_eq!(listed("", &dir), (s(&[]), 0, s(&[])));
        // several paths on a line: every one of them, not just the last
        let both = s(&["DSC01250.jpg", "IMG_0123.jpg"]);
        assert_eq!(listed("C:\\x\\IMG_0123.jpg; C:\\x\\DSC01250.jpg", &dir), (both.clone(), 2, s(&[])));
        assert_eq!(listed("\"C:\\x\\IMG_0123.jpg\" \"C:\\x\\DSC01250.jpg\"", &dir), (both.clone(), 2, s(&[])));
        assert_eq!(listed("\\\\nas\\x\\IMG_0123.jpg, \\\\nas\\x\\gone.jpg", &dir), (s(&["IMG_0123.jpg"]), 2, s(&["gone.jpg"])));
        // one path whose folder has a comma, and one with a comma in its name
        assert_eq!(listed("C:\\Clients, 2026\\IMG_0123.jpg", &dir).0, s(&["IMG_0123.jpg"]));
        assert_eq!(listed("C:\\x\\a, b.txt", &dir).0, s(&["a, b.txt"]));
        // names without digits or extensions (folders): those not here count, whole
        let plain = ["Alpha\\", "Beta\\", "Gamma\\"];
        assert_eq!(listed("Alpha\nBeta\nDelta\nOld projects", &plain), (s(&["Alpha", "Beta"]), 4, s(&["Delta", "Old projects"])));
        // none of them here: still a list (not "no list on the clipboard")
        assert_eq!(listed("Delta\nEpsilon", &plain), (s(&[]), 2, s(&["Delta", "Epsilon"])));
        // a mail's lines around numbers on their own lines don't count
        assert_eq!(listed("Hi\nplease pick\n1234\n1299\nThanks", &dir).1, 2);
    }

    #[test]
    fn list_copied_files() {
        let names = ["x.txt".to_string(), "Y.TXT".to_string(), "gone, 2.txt".to_string()];
        let p = files_pick(&names, &ListIndex::new([("y.txt", false), ("x.txt", false), ("x", true)]));
        // copied files go by their whole name only: x.txt isn't the folder x
        assert_eq!(p, ListPick { hits: vec![0, 1], want: 3, missing: vec!["gone, 2.txt".to_string()] });
    }

    // names a Mac stored apart, in the folder or in the list
    #[test]
    fn list_mac_names() {
        let bogo = "\u{1107}\u{1169}\u{1100}\u{1169}\u{1109}\u{1165}"; // 보고서
        let (hwp, pdf) = (format!("{bogo}.hwp"), format!("{bogo}.pdf"));
        let dir = [hwp.as_str(), "cafe\u{301}.txt", "보고서.pdf"];
        let hits = |text: &str| listed(text, &dir).0;
        assert_eq!(hits("보고서.hwp\ncaf\u{E9}.TXT"), [dir[0], dir[1]]);
        assert_eq!(hits("보고서"), [dir[0], dir[2]]);
        assert_eq!(hits(&pdf), [dir[2]]);
        assert_eq!(hits(&hwp), [dir[0]]);
        // the same name both ways in the list is one name, found or not
        assert_eq!(listed(&format!("{hwp}\n보고서.hwp"), &dir).1, 1);
        assert_eq!(listed(&format!("보고서.hwp\n{bogo}.doc\n보고서.doc"), &dir).1, 2);
        let items = ListIndex::new(dir.iter().map(|&n| (n, false)));
        let p = files_pick(&["보고서.hwp".to_string(), hwp.clone(), pdf, "보고.hwp".to_string()], &items);
        assert_eq!(p, ListPick { hits: vec![0, 2], want: 3, missing: vec!["보고.hwp".to_string()] });
    }

    #[test]
    fn list_limits() {
        let text: String = (0..LIST_MAX + 50).map(|k| format!("{k}\n")).collect();
        assert_eq!(list_pick(&text, &ListIndex::new([("7.jpg", false)])).want, LIST_MAX);
        assert_eq!(last_digits("IMG_0000.jpg"), Some("0"));
        assert_eq!(last_digits("v2 final"), Some("2"));
        assert_eq!(last_digits("한글"), None);
        assert_eq!(list_name("12/15"), "12/15");
    }

    #[test]
    fn list_notes() {
        let m = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(clipsel_note(false, 48, 50, &m(&["1299", "1301"]), false), "Selected 48 · 2 of 50 names not here: 1299, 1301");
        assert_eq!(clipsel_note(true, 48, 50, &m(&["1299", "1301"]), false), "48개 선택 · 목록 50개 중 2개 없음: 1299, 1301");
        assert_eq!(clipsel_note(false, 52, 50, &[], true), "Selected 52 from the copied list (50 names) · filter on");
        assert_eq!(clipsel_note(true, 2, 1, &[], true), "복사한 목록에서 2개 선택 (이름 1개) · 필터 적용 중");
        assert_eq!(clipsel_note(false, 1, 1, &[], false), "Selected 1 from the copied list (1 name)");
        // a few names, each cut short: one chip
        let long = m(&["a", "b", "c", "d", "0123456789012345678901234567"]);
        assert_eq!(clipsel_note(false, 1, 6, &long, false), "Selected 1 · 5 of 6 names not here: a, b, c …");
        assert_eq!(clipsel_note(true, 1, 2, &long[4..], false), "1개 선택 · 목록 2개 중 1개 없음: 0123456789012345678…");
        // the filter mark before the names; long names only as many as fit in 80 characters
        assert_eq!(clipsel_note(true, 48, 50, &m(&["1299"]), true), "48개 선택 · 필터 적용 중 · 목록 50개 중 1개 없음: 1299");
        let wide = m(&["abcdefghijklmnopqrstuvwxyz"; 3]);
        for ko in [false, true] {
            let n = clipsel_note(ko, 10000, 10000, &wide, true);
            assert!(n.chars().count() <= 80, "{n}");
            assert!(n.contains(clipsel_filter(ko, true)) && n.ends_with(" …"), "{n}");
        }
    }

    fn item(name: &str, size: Option<u64>, time: Option<u64>) -> DiffItem {
        (name.to_string(), size, time)
    }

    #[test]
    fn version_keys() {
        use VerKind::*;
        let is = |name: &str, base: &str, ext: &str, mark: Option<(VerKind, &[u64])>, stamped: bool| {
            let want = Version { key: (base.into(), ext.into()), mark: mark.map(|(k, n)| (k, n.to_vec())), stamped };
            assert_eq!(version_key(name), want, "{name}");
        };
        is("보고서_v2.HWP", "보고서", ".hwp", Some((Number, &[2])), false);
        is("보고서 (v1.10).hwp", "보고서", ".hwp", Some((Number, &[1, 10])), false);
        is("Plan-Rev3.docx", "plan", ".docx", Some((Number, &[3])), false);
        is("보고서_최종.hwp", "보고서", ".hwp", Some((Final, &[1])), false);
        is("보고서_최종2.hwp", "보고서", ".hwp", Some((Final, &[2])), false);
        is("보고서(수정본).hwp", "보고서", ".hwp", Some((Edit, &[1])), false);
        is("thesis_final_v3.docx", "thesis", ".docx", Some((Number, &[3])), false); // the last mark's number
        is("Report (2026-11-27 14.30) (2).docx", "report", ".docx", None, true);
        is("Report_v2 (2026-11-27 14.30).docx", "report", ".docx", Some((Number, &[2])), true);
        // no extension: Shift+F5's own rule, so the '.' in the time is none
        is("README (2026-11-27 14.30)", "readme", "", None, true);
        is(".gitignore (2026-11-27 14.30)", ".gitignore", "", None, true);
        // split-up letters from a Mac: 보고서_최종 in jamo
        let jamo = "\u{1107}\u{1169}\u{1100}\u{1169}\u{1109}\u{1165}_\u{110E}\u{116C}\u{110C}\u{1169}\u{11BC}.hwp";
        is(jamo, "보고서", ".hwp", Some((Final, &[1])), false);
        // no mark: "(1)" or a date alone, no separator, no number after v, nothing left before it
        for name in ["명세서 (1)", "회의록_20261201", "회의록 (2026-12-01)", "보고서최종", "dev2", "plan_v", "plan_v2.", "보고서_v2 (1)", "(v2)", "_final", "-최종", "v2", "final"] {
            is(&format!("{name}.docx"), name, ".docx", None, false);
        }
    }

    #[test]
    fn old_version_rules() {
        // (name, date modified; 0: not read), 10 bytes each
        let old = |files: &[(&str, u64)]| {
            let items: Vec<DiffItem> = files.iter().map(|&(n, t)| item(n, Some(10), (t > 0).then_some(t))).collect();
            let (hits, groups, bytes) = old_versions(&items);
            assert_eq!(bytes, 10 * hits.len() as u64);
            (hits, groups)
        };
        // the newest stays, whatever its mark; names and extensions in any case; two groups
        assert_eq!(old(&[("보고서_v1.hwp", 1), ("보고서_최종.HWP", 3), ("보고서_v2.hwp", 2), ("a.txt", 1), ("A_v2.txt", 2)]), (vec![0, 2, 3], 2));
        assert_eq!(old(&[("a_v1.txt", 1), ("a_v2.txt", 2), ("a.txt", 3)]), (vec![0, 1], 1));
        // not versions of each other
        assert_eq!(old(&[("명세서.pdf", 1), ("명세서 (1).pdf", 2), ("회의록_20261201.hwp", 1), ("회의록_20261208.hwp", 2)]), (vec![], 0));
        assert_eq!(old(&[("a_v1.hwp", 1), ("a_v2.pdf", 2), ("(v2).docx", 1), ("_final.docx", 2), ("-최종.docx", 3)]), (vec![], 0));
        // a higher number saved earlier stays too, but not across kinds
        assert_eq!(old(&[("a_v1.txt", 1), ("a_v3.txt", 2), ("a_v2.txt", 3)]), (vec![0], 1));
        assert_eq!(old(&[("보고서_최종.hwp", 2), ("보고서_최종2.hwp", 1)]), (vec![], 0));
        assert_eq!(old(&[("a_v3.txt", 1), ("a_final.txt", 2)]), (vec![0], 1));
        // the same time, as Shift+F5's copy has: the original stays, then the highest number, then not the copy
        assert_eq!(old(&[("a (2026-11-27 14.30).txt", 5), ("a.txt", 5)]), (vec![0], 1));
        assert_eq!(old(&[("README", 5), ("README (2026-11-27 14.30)", 5), ("README (2026-11-27 14.30) (2)", 5)]), (vec![1, 2], 1));
        assert_eq!(old(&[("a_v2.txt", 5), ("a_v10.txt", 5), ("a_v10 (2026-11-27 14.30).txt", 5)]), (vec![0, 2], 1));
        assert_eq!(old(&[("a_v3.txt", 5), ("a_final.txt", 5)]), (vec![], 0)); // v3 or final: can't tell
        // a date not read: the whole group is left alone; a size not read counts as 0
        assert_eq!(old(&[("a_v1.txt", 1), ("a_v2.txt", 0), ("a_v3.txt", 3)]), (vec![], 0));
        assert_eq!(old_versions(&[item("a_v1", None, Some(1)), item("a_v2", Some(3), Some(2))]), (vec![0], 1, 0));
    }

    #[test]
    fn old_version_notes() {
        const MB48: u64 = 48 << 20;
        assert_eq!(old_versions_note(false, 7, 3, MB48, false), "Selected 7 older versions in 3 groups · 48.0 MB · the newest of each kept · F8 steps through");
        assert_eq!(old_versions_note(false, 1, 1, 0, true), "Selected 1 older version in 1 group · 0 B · the newest of each kept · F8 steps through · filter on");
        assert_eq!(old_versions_note(true, 7, 3, MB48, true), "옛 버전 7개 선택 (3묶음) · 48.0 MB · 묶음마다 최신은 남김 · F8로 하나씩 확인 · 필터 적용 중");
        assert_eq!(old_versions_note(false, 0, 0, 0, false), "No older versions to select in this folder");
        assert_eq!(old_versions_note(true, 0, 0, 0, true), "이 폴더에 선택할 옛 버전 파일이 없습니다 · 필터 적용 중");
    }

    // the plain compare: no FAT drive on just one side
    fn diff_marks(a: &[DiffItem], b: &[DiffItem]) -> DiffMarks {
        super::diff_marks(a, b, false)
    }

    // whole hours apart against a FAT drive: the same file, whichever side is later; anything else as before
    #[test]
    fn diff_marks_hours_off() {
        const T: u64 = 133_000_000_000_000_000;
        const SEC: u64 = 10_000_000;
        const HOUR: u64 = 3600 * SEC;
        let rows = [
            // (fat, sizes, apart, the same)
            (true, (Some(5), Some(5)), HOUR, true),
            (true, (Some(5), Some(5)), HOUR - DIFF_SLACK, true),
            (true, (Some(5), Some(5)), HOUR + DIFF_SLACK, true),
            (true, (Some(5), Some(5)), 9 * HOUR - DIFF_SLACK, true),
            (true, (Some(5), Some(5)), 9 * HOUR + DIFF_SLACK, true),
            (true, (Some(5), Some(5)), 14 * HOUR, true),
            (true, (Some(5), Some(5)), 15 * HOUR, false),
            (true, (Some(5), Some(5)), 59 * 60 * SEC, false),
            (true, (Some(5), Some(5)), HOUR + 3 * SEC, false),
            (true, (Some(5), Some(5)), HOUR / 2, false),
            (true, (Some(5), Some(5)), 3 * SEC, false),
            (true, (Some(5), Some(6)), HOUR, false),
            (true, (None, Some(5)), HOUR, false),
            (true, (None, None), HOUR, false),
            (false, (Some(5), Some(5)), HOUR, false),
        ];
        for (fat, (sa, sb), apart, same) in rows {
            let (late, early) = ([item("x", sa, Some(T + apart))], [item("x", sb, Some(T))]);
            let n = usize::from(same);
            assert_eq!(super::diff_marks(&late, &early, fat), DiffMarks { a: vec![!same], b: vec![false], same: n }, "{fat} {sa:?} {sb:?} {apart}");
            assert_eq!(super::diff_marks(&early, &late, fat), DiffMarks { a: vec![false], b: vec![!same], same: n }, "{fat} {sa:?} {sb:?} {apart}");
        }
        // the same date, another size: still both
        assert_eq!(super::diff_marks(&[item("x", Some(5), Some(T))], &[item("x", Some(6), Some(T))], true), DiffMarks { a: vec![true], b: vec![true], same: 0 });
        for (fs, want) in [("FAT", true), ("FAT32", true), ("fat32", true), ("exFAT", false), ("NTFS", false), ("ReFS", false), ("", false)] {
            assert_eq!(local_times(fs), want, "{fs}");
        }
    }

    #[test]
    fn diff_marks_rules() {
        const T: u64 = 133_000_000_000_000_000;
        // names in any case; a file only on one side is marked there
        let a = [item("Report.DOCX", Some(10), Some(T)), item("only-a.txt", Some(1), Some(T))];
        let b = [item("report.docx", Some(10), Some(T)), item("only-b.txt", Some(1), Some(T))];
        assert_eq!(diff_marks(&a, &b), DiffMarks { a: vec![false, true], b: vec![false, true], same: 1 });
        // 2 seconds apart (FAT): the same; a step more: the newer side only
        let a = [item("x", Some(5), Some(T + DIFF_SLACK)), item("y", Some(5), Some(T)), item("z", Some(5), Some(T + DIFF_SLACK + 1))];
        let b = [item("x", Some(5), Some(T)), item("y", Some(5), Some(T + DIFF_SLACK + 1)), item("z", Some(5), Some(T))];
        assert_eq!(diff_marks(&a, &b), DiffMarks { a: vec![false, false, true], b: vec![false, true, false], same: 1 });
        // same time, another size: both; a date not read is never newer (sizes alike: the same; size not read: the same)
        let a = [item("s", Some(5), Some(T)), item("d", Some(5), None), item("e", Some(5), None), item("n", None, Some(T))];
        let b = [item("s", Some(6), Some(T)), item("d", Some(5), Some(T + 9 * DIFF_SLACK)), item("e", Some(7), Some(T)), item("n", Some(8), Some(T))];
        assert_eq!(diff_marks(&a, &b), DiffMarks { a: vec![true, false, true, false], b: vec![true, false, true, false], same: 2 });
        // extensions keep files apart (parsing names, not display names)
        let a = [item("a.txt", Some(1), Some(T))];
        let b = [item("a.doc", Some(1), Some(T))];
        assert_eq!(diff_marks(&a, &b), DiffMarks { a: vec![true], b: vec![true], same: 0 });
        // empty folders
        assert_eq!(diff_marks(&[], &[]), DiffMarks { a: vec![], b: vec![], same: 0 });
        assert_eq!(diff_marks(&a, &[]), DiffMarks { a: vec![true], b: vec![], same: 0 });
        assert_eq!(diff_marks(&[], &b), DiffMarks { a: vec![], b: vec![true], same: 0 });
    }

    #[test]
    fn diff_marks_loose_names() {
        const T: u64 = 133_000_000_000_000_000;
        // 한글.txt as a Mac stores it
        const LOOSE: &str = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF}.txt";
        let file = |n: &str| item(n, Some(1), Some(T));
        let (mac, pc) = ([file(LOOSE)], [file("한글.TXT")]);
        assert_eq!(diff_marks(&mac, &pc), DiffMarks { a: vec![false], b: vec![false], same: 1 });
        assert_eq!(diff_marks(&pc, &mac), DiffMarks { a: vec![false], b: vec![false], same: 1 });
        // both ways stored on one side: the same way stored goes first, the other is a file of its own
        let both = [file(LOOSE), file("한글.txt")];
        assert_eq!(diff_marks(&both, &pc), DiffMarks { a: vec![true, false], b: vec![false], same: 1 });
        assert_eq!(diff_marks(&mac, &both), DiffMarks { a: vec![false], b: vec![false, true], same: 1 });
        // two left for one: can't tell, so all differ
        let half = [file(LOOSE), file("한\u{1100}\u{1173}\u{11AF}.txt")];
        assert_eq!(diff_marks(&half, &pc), DiffMarks { a: vec![true, true], b: vec![true], same: 0 });
        // a file and a folder, or a link, are never paired that way
        for (a, b, want) in [(Some(false), Some(false), Some(0)), (Some(true), Some(true), Some(0)), (Some(false), Some(true), None), (Some(false), None, None), (None, None, None)] {
            assert_eq!(pair_names(&[(LOOSE, a)], &[("한글.txt", b)]), [want], "{a:?} {b:?}");
        }
    }

    #[test]
    fn diff_notes() {
        assert_eq!(diff_note(false, 5, 3, 1, 120, false), "Selected the different files: 5 here · 3 in pane 2 (120 the same)");
        assert_eq!(diff_note(true, 5, 3, 1, 120, true), "다른 파일 선택: 여기 5개 · 패널 2에 3개 (같은 파일 120개) · 필터 적용 중");
        assert_eq!(diff_note(false, 0, 0, 3, 120, true), "The files in both folders are the same (by name, size and date modified, 120) · filter on");
        assert_eq!(diff_note(true, 0, 0, 3, 120, false), "두 폴더의 파일이 같습니다 (이름·크기·수정한 날짜 기준, 120개)");
        assert_eq!(diff_note(false, 0, 0, 1, 0, false), "No files to compare in either folder");
        assert_eq!(diff_note(true, 0, 0, 1, 0, true), "두 폴더 모두 비교할 파일이 없습니다 · 필터 적용 중");
        // only on disk folders, not the same one
        assert!(diff_ok(r"C:\a", r"D:\a") && diff_ok(r"C:\a", r"\\nas\share\a"));
        assert!(!diff_ok(r"C:\a", r"c:\A\") && !diff_ok("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", r"C:\a"));
    }
}
