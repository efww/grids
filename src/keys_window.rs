use crate::*;
use std::cell::{Cell, RefCell};
use windows::Win32::UI::Controls::MEASUREITEMSTRUCT;
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;

// ---------- keyboard shortcuts window (Ctrl+/ or the view menu) ----------

#[derive(Clone)]
pub(crate) struct KeyRow {
    pub(crate) keys: Vec<String>, // keycaps; in the mouse section, one plain name
    pub(crate) desc: String,
    pub(crate) group: String, // the keyboard row's topic ("Tabs"), from the "# " line above it, or SEND_GROUP / VIEW_GROUP; "" on a mouse row
    pub(crate) cmd: usize,    // a View menu setting's command, a ⇄ item's letter (SEND_GROUP); 0 on the others
}

// KEYS_EN / KEYS_KO split into [keyboard, mouse & buttons]. Keys break only at ", " and " / ",
// so "Ctrl+C/X/V" and "Ctrl+/" stay one cap; a mouse line without ": " continues the one above.
// A keyboard line "# Tabs" (no tab) names the group of the rows under it.
pub(crate) fn key_rows(text: &str) -> [Vec<KeyRow>; 2] {
    let (keys, mouse) = text.split_once("\n\n").unwrap_or((text, ""));
    let mut group = "";
    let mut kb = Vec::new();
    for l in keys.lines() {
        if let Some(g) = l.strip_prefix("# ") {
            group = g;
        } else if let Some((k, d)) = l.split_once('\t') {
            kb.push(KeyRow { keys: k.split(", ").flat_map(|p| p.split(" / ")).map(String::from).collect(), desc: d.into(), group: group.into(), cmd: 0 });
        }
    }
    let mut ms: Vec<KeyRow> = Vec::new();
    for l in mouse.lines() {
        match (l.split_once(": "), ms.last_mut()) {
            (Some((k, d)), _) => ms.push(KeyRow { keys: vec![k.into()], desc: d.into(), group: String::new(), cmd: 0 }),
            (None, Some(last)) => {
                last.desc.push('\n');
                last.desc.push_str(l);
            }
            (None, None) => {}
        }
    }
    [kb, ms]
}

// KEYS_EN / KEYS_KO with "Your shortcuts" last in the keyboard section: the keys grids-keys.txt gives, then the
// list's own Ctrl+E that edits it, always there so the file can be found from here. Both languages row for row.
pub(crate) fn keys_text(base: &str, users: &[UserKey], ko: bool) -> String {
    let (keys, mouse) = base.split_once("\n\n").unwrap_or((base, ""));
    let mut t = format!("{keys}\n# {}\n", if ko { USER_KEYS_GROUP.1 } else { USER_KEYS_GROUP.0 });
    let pick = |t: (&'static str, &'static str)| menu_shown(if ko { t.1 } else { t.0 });
    for u in users {
        let own = own_action(&u.what).flatten().and_then(|act| match act {
            OwnAct::Menu(c) => send_item(c).map(|t| format!("{}: {}", pick(SEND_GROUP), pick(t))),
            OwnAct::View(id) => view_items().find(|v| v.0 == id).map(|v| format!("{}: {}", pick(("View", "보기")), pick((v.1, v.2)))),
        });
        if let Some(what) = own {
            t += &format!("{}\t{what}\n", u.cap);
            continue;
        }
        let what = match (send_action(&u.what), ko) {
            (Some((false, dst)), false) => format!("Copy the selection → {dst}"),
            (Some((true, dst)), false) => format!("Move the selection → {dst}"),
            (Some((false, dst)), true) => format!("고른 항목 복사 → {dst}"),
            (Some((true, dst)), true) => format!("고른 항목 이동 → {dst}"),
            (None, _) => u.what.clone(),
        };
        t += &format!("{}\t{what}\n", u.cap);
    }
    t += if ko {
        "Ctrl+E\t이 목록에서: 내 단축키 파일(grids.exe 옆 grids-keys.txt)을 편집기로 열기. 한 줄에 하나씩 'Ctrl+Shift+F12 = D:\\Projects', 'Alt+F12 = wt', 'Ctrl+Shift+F9 = menu > F'(⇄ 메뉴의 F)처럼 적고 저장하면 Grids로 돌아올 때 적용 (파일 목록·폴더 트리에서 동작; 더블클릭이나 Enter도)"
    } else {
        "Ctrl+E\tIn this list: open your own shortcuts (grids-keys.txt next to grids.exe) in an editor. Write one per line, such as 'Ctrl+Shift+F12 = D:\\Projects', 'Alt+F12 = wt' or 'Ctrl+Shift+F9 = menu > F' (F in the ⇄ menu), save, and they apply when you come back to Grids (in the file list and the folder tree; double-click or Enter here too)"
    };
    format!("{t}\n\n{mouse}")
}

pub(crate) const USER_KEYS_GROUP: (&str, &str) = ("Your shortcuts", "내 단축키");

// On top of the list while View > Total Commander keys is on: (keycap, English, Korean). For reading only (row_run):
// the rows below still run as they say, whatever these keys do now.
const TC_GROUP: (&str, &str) = ("Total Commander keys (on)", "Total Commander 키 (켜짐)");
const TC_ROWS: [(&str, &str, &str); 6] = [
    ("F4", "Edit the selected files, as Ctrl+E (the address bar: Ctrl+L)", "선택한 파일 편집, Ctrl+E와 같음 (주소창은 Ctrl+L)"),
    ("F5", "Copy the selected items to the other pane: the one used before, else the next. It asks first; Enter copies", "선택한 항목을 다른 패널(직전에 쓴 패널, 없으면 다음 패널)로 복사. 먼저 물어보고 Enter로 실행"),
    ("F6", "Move them there, the same way (between the list, the boxes and the toolbar: Shift+F6)", "같은 방법으로 이동 (목록·입력 칸·도구줄 사이 이동은 Shift+F6)"),
    ("F8", "Delete to the Recycle Bin, as Del", "휴지통으로 삭제, Del과 같음"),
    ("Tab", "To the next pane, as Ctrl+Tab", "다음 패널로, Ctrl+Tab과 같음"),
    ("Ctrl+R", "Refresh, unless it is one of your own shortcuts. All of these act in the file list only", "새로 고침 (내 단축키에 있으면 그것이 먼저). 이 묶음의 키는 모두 파일 목록에서만 동작"),
];

// KEYS_EN / KEYS_KO with that group first when `on`. Both languages row for row.
pub(crate) fn tc_text(base: &str, on: bool, ko: bool) -> String {
    if !on {
        return base.into();
    }
    let rows: String = TC_ROWS.iter().map(|&(key, en, k)| format!("{key}\t{}\n", if ko { k } else { en })).collect();
    format!("# {}\n{rows}{base}", if ko { TC_GROUP.1 } else { TC_GROUP.0 })
}

// A menu item's name as the menu shows it: no key after a tab or in a "  (Ctrl+…)" tail, no Korean "(&X)"
// wherever it is, no '&' mark ("&&" is a plain '&'); a count {n} reads "N".
pub(crate) fn menu_shown(s: &str) -> String {
    let s = s.split('\t').next().unwrap();
    let (mut out, mut rest) = (String::new(), s.split("  (").next().unwrap());
    while let Some(i) = rest.find("(&") {
        let tail = &rest[i + 2..];
        let mut cs = tail.chars();
        match (cs.next(), cs.next()) {
            (Some(c), Some(')')) if c != '&' => {
                out.push_str(&rest[..i]);
                rest = &tail[c.len_utf8() + 1..];
            }
            _ => {
                out.push_str(&rest[..i + 2]);
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out.replace("&&", "\0").replace('&', "").replace('\0', "&").replace("{n}", "N")
}

// ---------- the ⇄ menu's items as rows, found and run here ----------

const SEND_GROUP: (&str, &str) = ("⇄ menu", "⇄ 메뉴");

// (item, a number open_in_help knows it by, whether that asks for its submenu's heading). Not among them: what has a
// keyboard row of its own, "Again" and WinMerge (SEND_KEYED).
pub(crate) const SEND_ROWS: [((&str, &str), usize, bool); 43] = [
    (M_COPY_ANY, ID_COPY_TO, true),
    (M_MOVE_ANY, ID_MOVE_TO, true),
    (M_INUSE, ID_INUSE, false),
    (M_UNBLOCK, ID_UNBLOCK, false),
    (M_UNPACK, ID_UNPACK_TO, true),
    (M_PACK, ID_PACK_TO, true),
    (M_SKEL, ID_SKEL_TO, true),
    (M_NEWER, ID_NEWER_TO, true),
    (M_FASTCOPY, ID_FASTCOPY_TO, true),
    (M_KEEP, ID_KEEP_TO, true),
    (M_HASH, ID_HASH, false),
    (M_ORG, ID_ORG, true),
    (M_PHOTO, ID_PHOTO, true),
    (M_RECODE, ID_RECODE, false),
    (M_MERGE, ID_MERGE, false),
    (M_TOUCH, ID_TOUCH, true),
    (M_PRINT, ID_PRINT, false),
    (M_SPLIT, ID_SPLIT, true),
    (M_COPIES, ID_COPIES, false),
    (M_REPLACE, ID_REPLACE, false),
    (M_LOGIN, ID_LOGIN, false),
    (M_EMPTY, ID_EMPTY, false),
    (M_JUNK, ID_JUNK, false),
    (M_COMPOSE, ID_COMPOSE, false),
    (M_EXTRA, ID_EXTRA_TO, true),
    (M_MOVED, ID_MOVED_TO, true),
    (M_UNDELETE, ID_UNDELETE, false),
    (M_UNSYNCED, ID_UNSYNCED, false),
    (M_CONFLICTS, ID_CONFLICTS, false),
    (M_FETCH, ID_FETCH, false),
    (M_FREEUP, ID_FREEUP, false),
    (M_CHANGED, ID_CHANGED, false),
    (M_LONGPATH, ID_LONGPATH, false),
    (M_DUPES, ID_DUPES, false),
    (M_OLDVER, ID_OLDVER, false),
    (M_LIST, ID_LIST, false),
    (M_CLIPADD, ID_CLIPADD, false),
    (M_CLIPSEL, ID_CLIPSEL, false),
    (M_MKLIST, ID_MKLIST, false),
    (M_HAVE, ID_HAVE_TO, true),
    (M_EXPLORER, ID_EXPLORER, false),
    (M_WT_TABS, ID_WT_TABS, false),
    (M_DOCCMP, ID_DOCCMP, false),
];

// The ⇄ items SEND_ROWS leaves out; a user's key ("menu > T") can name these too.
pub(crate) const SEND_KEYED: [(&str, &str); 13] =
    [M_AGAIN_ANY, M_SWAP, M_LOCK, M_GROUP, M_UNGROUP, M_STAMP, M_GREP, M_USAGE, M_RESTORE, M_PAIRS, M_DIFF, M_LINK, M_WM_PANE];

// The ⇄ item with that letter (upper case, as mnemonic gives it); a pane's digit is none.
pub(crate) fn send_item(letter: char) -> Option<(&'static str, &'static str)> {
    SEND_ROWS.iter().map(|r| r.0).chain(SEND_KEYED).find(|t| mnemonic(t.0) == Some(letter))
}

// The rows in English and in Korean, one for one: the item's name and its menu help.
pub(crate) fn send_rows() -> [Vec<KeyRow>; 2] {
    let row = |name: &str, id: usize, head: bool, group: &str, ko: bool| KeyRow {
        keys: vec![menu_shown(name)],
        desc: open_in_help(id, head, ko).unwrap_or_default().into(),
        group: group.into(),
        cmd: mnemonic(name).map_or(0, |c| c as usize),
    };
    [
        SEND_ROWS.iter().map(|&(n, id, head)| row(n.0, id, head, SEND_GROUP.0, false)).collect(),
        SEND_ROWS.iter().map(|&(n, id, head)| row(n.1, id, head, SEND_GROUP.1, true)).collect(),
    ]
}

// ---------- the View menu's settings as rows, found and switched here ----------

const VIEW_GROUP: (&str, &str) = ("View menu settings", "보기 메뉴 설정");

// Not among them: what has a keyboard row of its own, and the star (no setting, and one Enter would send it to GitHub).
const VIEW_SKIP: [usize; 12] = [ID_TREE, ID_FULL, ID_HIDDEN, ID_GATHER, ID_COLS, ID_GROUPBY, ID_VIEW_ALL, ID_NOTES, ID_WHATS, ID_KEYS, ID_HELP, ID_STAR];

// As KEY_WORDS, for these rows by command: lower case, only words the item's name and help lack.
const TEXT_WORDS: &str = "글씨 폰트 확대 font zoom";
const VIEW_WORDS: [(usize, &str); 14] = [
    (ID_TEXT, TEXT_WORDS),
    (ID_TEXT + 1, TEXT_WORDS),
    (ID_TEXT + 2, TEXT_WORDS),
    (ID_TEXT + 3, TEXT_WORDS),
    (ID_EXT, "확장자"),
    (ID_CHECKS, "checkbox 체크박스"),
    (ID_BIG, "touch 터치"),
    (ID_FIT_NAME, "width 너비 자동"),
    (ID_TB_THEME as usize, "mode 다크모드"),
    (ID_AUTOSTART, "startup 자동실행"),
    (ID_TRAY, "tray 트레이"),
    (ID_DEFOPEN, "default 기본탐색기"),
    (ID_LANG, "language 언어"),
    (ID_PRACTICE, "튜토리얼 tutorial 따라하기"),
];

// Every plain View menu item, the text sizes and the language one too: (command, English, Korean).
pub(crate) fn view_items() -> impl Iterator<Item = (usize, &'static str, &'static str)> {
    let sizes = TEXT_ITEMS.into_iter().enumerate().map(|(k, (en, ko))| (ID_TEXT + k, en, ko));
    VIEW_BUTTONS.into_iter().chain(VIEW_TOP).chain(VIEW_WIN).chain(sizes).chain([(ID_LANG, VIEW_LANG, VIEW_LANG)]).chain(VIEW_END)
}

// A View item's command by its name on the menu, in either language: any case, with or without its last "…".
pub(crate) fn view_item(name: &str) -> Option<usize> {
    let plain = |s: &str| s.trim_end_matches(['…', '.']).to_lowercase();
    let name = plain(name);
    view_items().find(|v| [v.1, v.2].iter().any(|n| plain(&menu_shown(n)) == name)).map(|v| v.0)
}

// The rows in English and in Korean, one for one: the item's name, and its menu help after what a switch is now
// (state, asked once an item; None: not a switch).
fn view_rows(state: impl Fn(usize) -> Option<bool>) -> [Vec<KeyRow>; 2] {
    let mut out = [Vec::new(), Vec::new()];
    for (id, en, ko) in view_items().filter(|v| !VIEW_SKIP.contains(&v.0)) {
        let on = state(id);
        for (k, name, group, now) in [(0, en, VIEW_GROUP.0, ["Off now · ", "On now · "]), (1, ko, VIEW_GROUP.1, ["지금 끔 · ", "지금 켬 · "])] {
            let desc = format!("{}{}", on.map_or("", |on| now[on as usize]), view_help(id, false, k == 1).unwrap_or_default());
            out[k].push(KeyRow { keys: vec![menu_shown(name)], desc, group: group.into(), cmd: id });
        }
    }
    out
}

// As the menu's ticks: the four that say how they went themselves aren't in toggle_state.
unsafe fn view_state(id: usize) -> Option<bool> {
    match id {
        ID_CTXMENU => Some(ctx_menu_on()),
        ID_DEFOPEN => Some(default_open_on()),
        ID_WINE => Some(wine_on()),
        ID_ASSOC => Some(assoc_on()),
        _ if (ID_TEXT..ID_TEXT + TEXT_SIZES.len()).contains(&id) => Some(app(|a| a.s.text_size) == TEXT_SIZES[id - ID_TEXT]),
        _ => toggle_state(id),
    }
}

// ---------- running a row (VS Code's command palette): Enter or a double-click ----------

// What Enter on a row does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RowRun {
    No,                // Explorer's keys, a range, a box's or the preview's own keys, TC_ROWS, a mouse row
    Edit,              // grids-keys.txt in an editor
    User,              // the user's own key of that cap
    Keys(Vec<String>), // this key; several that do different things: one of them, picked from a menu
    Cmd(usize),        // a View menu setting's command
    Send(char),        // the ⇄ menu's item with that letter
}

// A ⇄ item's row: its cmd is a letter, not a command.
fn is_send(r: &KeyRow) -> bool {
    r.group == SEND_GROUP.0 || r.group == SEND_GROUP.1
}

pub(crate) fn row_run(r: &KeyRow) -> RowRun {
    if is_send(r) {
        return char::from_u32(r.cmd as u32).map_or(RowRun::No, RowRun::Send);
    }
    if r.cmd != 0 {
        return RowRun::Cmd(r.cmd);
    }
    if r.group == TC_GROUP.0 || r.group == TC_GROUP.1 {
        return RowRun::No;
    }
    if r.group == USER_KEYS_GROUP.0 || r.group == USER_KEYS_GROUP.1 {
        return if r.keys == ["Ctrl+E"] { RowRun::Edit } else { RowRun::User };
    }
    let mut caps: Vec<String> = Vec::new();
    for k in &r.keys {
        // "Alt+Shift+← / →": a bare arrow keeps the modifiers before it
        let mods = caps.last().filter(|_| ["←", "→", "↑", "↓"].contains(&k.as_str())).map_or("", |p| &p[..p.rfind('+').map_or(0, |i| i + 1)]);
        let cap = format!("{mods}{k}");
        caps.push(cap);
    }
    let Some(routes) = caps.iter().map(|c| cap_route(c, true)).collect::<Option<Vec<_>>>() else { return RowRun::No };
    if routes.iter().all(|r| *r == routes[0]) {
        caps.truncate(1); // F3, Space (and F6 / Shift+F6: the ring goes forward)
    }
    RowRun::Keys(caps)
}

// The pick menu's lines: each key with its part of the description ("Next / previous pane") when that, its "( … )"
// asides left out, has as many parts as there are keys; else the keys alone.
pub(crate) fn pick_labels(desc: &str, caps: &[String]) -> Vec<String> {
    let mut depth = 0;
    let mut bare = String::new();
    for c in desc.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ if depth == 0 => bare.push(c),
            _ => {}
        }
    }
    let parts: Vec<&str> = bare.split(" / ").map(str::trim).collect();
    let label = |(k, cap): (usize, &String)| if parts.len() == caps.len() { format!("{}\t{cap}", mid_cut(parts[k], 60)).replace('&', "&&") } else { cap.clone() };
    caps.iter().enumerate().map(label).collect()
}

// Why a key picked here did nothing, on the status line (the window has closed).
fn cant_run_note(cap: &str, tabs: bool, ko: bool) -> String {
    match (!tabs && cap_route(cap, false).is_none(), ko) {
        (true, false) => format!("{cap}: tabs are off (turn them on in the View menu)"),
        (true, true) => format!("{cap}: 탭이 꺼져 있음 (보기 메뉴에서 켤 수 있음)"),
        (false, false) => format!("{cap}: can't run from the shortcut list right now; press the keys in the file list"),
        (false, true) => format!("{cap}: 지금은 단축키 목록에서 실행할 수 없음, 파일 목록에서 키를 직접 누르세요"),
    }
}

const TIMER_KEYS_RUN: usize = 1; // on the window: a double-clicked row waits for the button to be let go

unsafe fn keys_cur(h: HWND) -> isize {
    SendMessageW(keys_list(h), LB_GETCURSEL, None, None).0
}

unsafe fn keys_item_rect(h: HWND, at: isize) -> RECT {
    let mut rc = RECT::default();
    SendMessageW(keys_list(h), LB_GETITEMRECT, Some(WPARAM(at as usize)), Some(LPARAM(&mut rc as *mut _ as isize)));
    rc
}

// Enter let go (pre_translate) in the list where it went down: its row runs. Not at the press: the Enter still down
// would pick in the menu that opens, or open a file in the list behind.
pub(crate) unsafe fn keys_enter_up(m: &MSG) -> bool {
    let h = app(|a| a.keys_popup);
    if h.0.is_null() || m.hwnd != keys_list(h) || KEYS_RUN.get().is_none() {
        return false;
    }
    keys_run(h);
    true
}

// A double-click on a row (not on the empty space below the last): it runs once the button is up, else letting go
// would pick what the menu then has under the pointer.
unsafe fn keys_double(h: HWND) {
    let (at, mut p) = (keys_cur(h), POINT::default());
    _ = GetCursorPos(&mut p);
    _ = ScreenToClient(keys_list(h), &mut p);
    let rc = keys_item_rect(h, at);
    if p.y >= rc.top && p.y < rc.bottom {
        KEYS_RUN.set(Some(at));
        SetTimer(Some(h), TIMER_KEYS_RUN, 10, None);
    }
}

// The chosen row, if it still is the one KEYS_RUN remembers: the window closes, the active pane's list takes the
// focus and the key runs there. A row that can't says so and the window stays.
unsafe fn keys_run(h: HWND) {
    let at = keys_cur(h);
    if KEYS_RUN.take() != Some(at) {
        return;
    }
    let row = KEYS_LIST.with_borrow(|kl| kl.as_ref().filter(|kl| kl.none.is_none())?.rows.get(usize::try_from(at).ok()?).cloned());
    let Some(row) = row else { return };
    let to_pane = || {
        let a = app(|a| a.s.active);
        _ = DestroyWindow(h);
        focus_view(a);
        a
    };
    let caps = match row_run(&row) {
        RowRun::Edit => return keys_edit(),
        RowRun::User => {
            if let Some(u) = user_keys().iter().find(|u| u.cap == row.keys[0]) {
                user_run(to_pane(), u, true);
            }
            return;
        }
        // the menu's own way: the status line says what changed, and what asks first still asks
        RowRun::Cmd(id) => {
            to_pane();
            _ = PostMessageW(Some(app(|a| a.main)), WM_COMMAND, WPARAM(id), LPARAM(0));
            return;
        }
        // the active pane's ⇄ menu, straight to the item
        RowRun::Send(letter) => {
            let i = to_pane();
            if let Some(pane) = app(|a| a.panes[i].as_ref().map(|p| p.hwnd)) {
                open_in_menu(pane, i, false, Some(letter));
            }
            return;
        }
        RowRun::No => {
            _ = MessageBeep(MB_ICONWARNING);
            // a mouse row has no group
            let why = if row.group.is_empty() { tr("This row is done with the mouse", "이 줄은 마우스로 하는 동작입니다") } else { tr("Press this row's keys yourself", "이 줄은 키를 직접 눌러야 합니다") };
            return keys_note(h, Some(why));
        }
        RowRun::Keys(caps) => caps,
    };
    let Some(k) = keys_pick(h, at, &row, &caps) else { return };
    to_pane();
    if !run_key(&caps[k]) {
        warn(cant_run_note(&caps[k], tabs_on(), KO.load(Ordering::Relaxed)));
    }
    // picked in the menu with Enter: its auto-repeats would open a file in the list
    if GetKeyState(VK_RETURN.0 as i32) < 0 {
        app(|a| a.held = Some(VK_RETURN.0));
    }
}

// Which of a row's keys: the only one, or the one picked from a menu under the row, its first line lit.
unsafe fn keys_pick(h: HWND, at: isize, row: &KeyRow, caps: &[String]) -> Option<usize> {
    if caps.len() == 1 {
        return Some(0);
    }
    let menu = CreatePopupMenu().ok()?;
    for (k, label) in pick_labels(&row.desc, caps).iter().enumerate() {
        _ = AppendMenuW(menu, MF_STRING, k + 1, &HSTRING::from(label.as_str()));
    }
    let (rc, mut all) = (keys_item_rect(h, at), RECT::default());
    _ = GetClientRect(keys_list(h), &mut all);
    let mut p = POINT { x: rc.left + KEYS_PAD * app(|a| a.dpi) / 96, y: rc.bottom.min(all.bottom) };
    _ = ClientToScreen(keys_list(h), &mut p);
    _ = PostMessageW(Some(h), WM_KEYDOWN, WPARAM(VK_DOWN.0 as usize), LPARAM(0)); // taken by the menu's loop
    let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_LEFTALIGN | TPM_TOPALIGN, p.x, p.y, None, h, None).0 as usize;
    _ = DestroyMenu(menu);
    pick.checked_sub(1).filter(|_| app(|a| a.keys_popup) == h)
}

// Words in the title's place, read out too, until the next key or pick in the list (None: the title again).
unsafe fn keys_note(h: HWND, note: Option<&'static str>) {
    let changed = KEYS_LIST.with_borrow_mut(|kl| kl.as_mut().is_some_and(|kl| std::mem::replace(&mut kl.note, note) != note));
    if changed {
        _ = InvalidateRect(Some(h), None, false);
    }
    if let Some(t) = note {
        keys_say(h, t);
    }
}

// Read out through the live region.
unsafe fn keys_say(h: HWND, t: &str) {
    let live = GetDlgItem(Some(h), ID_KEYS_LIVE).unwrap_or_default();
    if !live.0.is_null() {
        _ = SetWindowTextW(live, &HSTRING::from(t));
        NotifyWinEvent(EVENT_OBJECT_LIVEREGIONCHANGED, live, OBJID_CLIENT.0, CHILDID_SELF as i32);
    }
}

fn keys_title() -> &'static str {
    tr("Shortcuts, menus & settings · Enter runs one", "단축키·메뉴·설정 · Enter로 실행")
}

// The two sections' names, drawn and read out.
fn keys_sections() -> [&'static str; 2] {
    [tr("Keyboard", "키보드"), tr("Mouse, buttons, menus & settings", "마우스·버튼·메뉴·설정")]
}

// Ctrl+E, or Enter / a double-click on its row: the window closes and the file opens.
unsafe fn keys_edit() {
    close_keys();
    edit_user_keys();
}

pub(crate) struct KeyGeoRow {
    pub(crate) sec: usize,
    pub(crate) row: RECT,
    pub(crate) keys: Vec<RECT>, // keycaps, or the text of a mouse-section name
    pub(crate) desc: RECT,      // description text
    pub(crate) group: RECT,     // the group's title above a group's first row; empty on the others
}

pub(crate) struct KeysGeo {
    pub(crate) h: i32,    // content height (below the fixed title bar)
    pub(crate) titles: [RECT; 2],
    pub(crate) rows: Vec<KeyGeoRow>,
}

pub(crate) const KEYS_PAD: i32 = 20;

// Content layout in px. measure(text, max_w, cap): a cap's one-line size, or text wrapped at max_w.
// Painting and the window size both use this, so what was measured is what gets drawn.
// stacked: keys on their own line(s) above a full-width description, for when side by side a row is too tall.
#[cfg(test)]
pub(crate) fn keys_layout(secs: &[Vec<KeyRow>; 2], width: i32, dpi: i32, stacked: bool, measure: &dyn Fn(&str, i32, bool) -> (i32, i32)) -> KeysGeo {
    keys_layout_in(secs, &secs[0], width, dpi, stacked, measure)
}

// The same, with the key column sized from key_src (the whole keyboard section), so a filtered list keeps its
// columns where they were. A section with no rows takes no title and no gap.
#[cfg(test)]
pub(crate) fn keys_layout_in(secs: &[Vec<KeyRow>; 2], key_src: &[KeyRow], width: i32, dpi: i32, stacked: bool, measure: &dyn Fn(&str, i32, bool) -> (i32, i32)) -> KeysGeo {
    keys_layout_at(secs, key_src, width, dpi, stacked, true, measure)
}

// titled false: no section titles (their rects stay empty), for a found row that with its title outgrows an item.
// A keyboard row whose group differs from the row above it (in the rows given, so a filtered list too) gets the
// group's title above it, unless that title is what would push its item past KEYS_ITEM_MAX: then that one row
// goes without it (the read-out item keeps the group's name) and the rest of the list stays as it is.
pub(crate) fn keys_layout_at(secs: &[Vec<KeyRow>; 2], key_src: &[KeyRow], width: i32, dpi: i32, stacked: bool, titled: bool, measure: &dyn Fn(&str, i32, bool) -> (i32, i32)) -> KeysGeo {
    let g = keys_layout_pass(secs, key_src, width, dpi, stacked, titled, &[], measure);
    let over: Vec<usize> = keys_bands(&g, dpi).iter().enumerate().filter(|&(i, &(t, b))| b - t > KEYS_ITEM_MAX && g.rows[i].group.bottom > g.rows[i].group.top).map(|(i, _)| i).collect();
    if over.is_empty() {
        return g;
    }
    keys_layout_pass(secs, key_src, width, dpi, stacked, titled, &over, measure)
}

// keys_layout_at's one pass; bare: the rows (numbered across both sections) laid out without their group title.
#[allow(clippy::too_many_arguments)]
fn keys_layout_pass(secs: &[Vec<KeyRow>; 2], key_src: &[KeyRow], width: i32, dpi: i32, stacked: bool, titled: bool, bare: &[usize], measure: &dyn Fn(&str, i32, bool) -> (i32, i32)) -> KeysGeo {
    let s = |v: i32| v * dpi / 96;
    let (pad, gap, cx, cy, cgap) = (s(KEYS_PAD), s(16), s(7), s(3), s(5));
    let inner = (width - 2 * pad).max(s(80));
    let lh = measure("Ag", inner, true).1;
    let cap_w = |t: &str| measure(t, inner, true).0 + 2 * cx;
    let (mut one, mut group) = (0, 0);
    for r in key_src {
        let caps: Vec<i32> = r.keys.iter().map(|k| cap_w(k)).collect();
        one = one.max(caps.iter().copied().max().unwrap_or(0));
        group = group.max(caps.iter().sum::<i32>() + cgap * (caps.len() as i32 - 1).max(0));
    }
    // widest single cap, or a whole row of caps up to 40%; never over half (a wider cap gets an ellipsis)
    let key_w = if stacked { inner } else { one.max(group.min(inner * 2 / 5)).min(inner / 2) };
    let (dx, dw, ch) = if stacked { (pad, inner, lh + 2 * cy) } else { (pad + key_w + gap, inner - key_w - gap, lh + 2 * cy) };
    let mut y = pad;
    let mut titles = [RECT::default(); 2];
    let mut rows = Vec::new();
    for (sec, list) in secs.iter().enumerate() {
        if list.is_empty() {
            continue;
        }
        if !rows.is_empty() {
            y += s(14);
        }
        if titled {
            titles[sec] = RECT { left: pad, top: y, right: pad + inner, bottom: y + lh };
            y += lh + s(6);
        }
        let mut last: Option<&str> = None;
        for r in list {
            let mut group = RECT::default();
            if !r.group.is_empty() && last != Some(r.group.as_str()) && !bare.contains(&rows.len()) {
                if last.is_some() {
                    y += s(10); // a group after another one: a wider gap above its title
                }
                group = RECT { left: pad, top: y, right: pad + inner, bottom: y + lh };
                y += lh + s(4);
            }
            last = Some(r.group.as_str());
            let mut keys = Vec::new();
            if sec == 0 {
                let (mut x, mut line) = (0, 0);
                for k in &r.keys {
                    let w = cap_w(k).min(key_w);
                    if x > 0 && x + w > key_w {
                        (x, line) = (0, line + 1);
                    }
                    let top = y + line * (ch + cgap);
                    keys.push(RECT { left: pad + x, top, right: pad + x + w, bottom: top + ch });
                    x += w + cgap;
                }
            } else {
                let h = measure(&r.keys[0], key_w, false).1;
                keys.push(RECT { left: pad, top: y + cy, right: pad + key_w, bottom: y + cy + h });
            }
            let dh = measure(&r.desc, dw, false).1;
            let dtop = if stacked { keys.iter().map(|k| k.bottom).max().unwrap_or(y) + cgap } else { y + cy };
            let desc = RECT { left: dx, top: dtop, right: dx + dw, bottom: dtop + dh };
            let bottom = keys.iter().map(|k| k.bottom + if sec == 0 { 0 } else { cy }).chain([desc.bottom + cy]).max().unwrap_or(y);
            rows.push(KeyGeoRow { sec, row: RECT { left: pad, top: y, right: pad + inner, bottom }, keys, desc, group });
            y = bottom + s(6);
        }
    }
    KeysGeo { h: y - s(6) + pad, titles, rows }
}

pub(crate) unsafe fn keys_geo(secs: &[Vec<KeyRow>; 2], key_src: &[KeyRow], width: i32, dpi: i32, stacked: bool) -> KeysGeo {
    keys_geo_at(secs, key_src, width, dpi, stacked, true)
}

pub(crate) unsafe fn keys_geo_at(secs: &[Vec<KeyRow>; 2], key_src: &[KeyRow], width: i32, dpi: i32, stacked: bool, titled: bool) -> KeysGeo {
    let font = app(|a| a.font);
    let dc = GetDC(None);
    let measure = |t: &str, max_w: i32, cap: bool| {
        if !cap {
            return wrap_text(dc, RECT { right: max_w, ..Default::default() }, t, font, 0, true);
        }
        let old = SelectObject(dc, font.into());
        let mut sz = SIZE::default();
        _ = GetTextExtentPoint32W(dc, &t.encode_utf16().collect::<Vec<_>>(), &mut sz);
        SelectObject(dc, old);
        (sz.cx, sz.cy)
    };
    let g = keys_layout_at(secs, key_src, width, dpi, stacked, titled, &measure);
    ReleaseDC(None, dc);
    g
}

pub(crate) fn keys_head(dpi: i32) -> i32 {
    44 * dpi / 96
}

pub(crate) fn keys_close(width: i32, dpi: i32) -> RECT {
    let s = |v: i32| v * dpi / 96;
    RECT { left: width - s(44), top: s(6), right: width - s(12), bottom: s(38) }
}

// The print button, just left of ✕: the shortcuts as a printable page (open_keys_sheet).
pub(crate) fn keys_print(width: i32, dpi: i32) -> RECT {
    let c = keys_close(width, dpi);
    RECT { left: c.left - (c.right - c.left) - 4 * dpi / 96, right: c.left - 4 * dpi / 96, ..c }
}

// The printable shortcut sheet, written over in %TEMP% each time (README's "Removing Grids" names it).
pub(crate) const SHEET_FILE: &str = "grids-shortcuts.html";

pub(crate) fn html_esc(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

// The look of this sheet and of the F1 guide (guide.rs): light, dark and in print.
pub(crate) const PAGE_STYLE: &str = "\
body{font:14px/1.45 'Segoe UI','Malgun Gothic',sans-serif;max-width:60em;margin:2em auto;padding:0 1em;color:#1b1b1b;background:#fff}\n\
table{border-collapse:collapse;width:100%;margin-bottom:1em}th,td{text-align:left;vertical-align:top;padding:.35em .5em;border-bottom:1px solid #ddd}\n\
th{font-weight:600;color:#555}td:first-child{width:30%}kbd{display:inline-block;margin:0 .2em .2em 0;padding:0 .4em;border:1px solid #888;border-radius:4px;font:inherit;white-space:nowrap}\n\
h2{font-size:1.1em;margin:1.4em 0 .3em;break-after:avoid}tr{break-inside:avoid}\n\
@media (prefers-color-scheme:dark){body{color:#e6e6e6;background:#1e1e1e}th{color:#aaa}th,td{border-color:#444}kbd{border-color:#999}}\n\
@media print{body{color:#000;background:#fff;margin:0;max-width:none}th{color:#000}th,td{border-color:#ccc}kbd{border-color:#000}}\n";

// key_rows as one HTML page: a heading and a table per group, keycaps as <kbd>, the mouse & buttons section last.
// One column in print, only a row kept from breaking across pages (some descriptions run to several lines).
pub(crate) fn keys_html(rows: &[Vec<KeyRow>; 2], ko: bool, ver: &str) -> String {
    let (title, key_h, what_h, mouse) = if ko { ("Grids 단축키", "키", "하는 일", "마우스·버튼") } else { ("Grids keyboard shortcuts", "Keys", "What it does", "Mouse & buttons") };
    let mut h = format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\"><title>{title} {ver}</title><style>\n\
{PAGE_STYLE}\
</style></head><body><h1>{title} · {ver}</h1>\n",
        if ko { "ko" } else { "en" }
    );
    let head = format!("<table><tr><th scope=\"col\">{key_h}</th><th scope=\"col\">{what_h}</th></tr>\n");
    let mut last: Option<&str> = None;
    for r in &rows[0] {
        if last != Some(r.group.as_str()) {
            if last.is_some() {
                h += "</table>\n";
            }
            h += &format!("<h2>{}</h2>{head}", html_esc(&r.group));
            last = Some(r.group.as_str());
        }
        let caps: String = r.keys.iter().map(|k| format!("<kbd>{}</kbd>", html_esc(k))).collect();
        h += &format!("<tr><td>{caps}</td><td>{}</td></tr>\n", html_esc(&r.desc));
    }
    if last.is_some() {
        h += "</table>\n";
    }
    if !rows[1].is_empty() {
        h += &format!("<h2>{}</h2>{head}", html_esc(mouse));
        for r in &rows[1] {
            h += &format!("<tr><td>{}</td><td>{}</td></tr>\n", html_esc(&r.keys[0]), html_esc(&r.desc).replace('\n', "<br>"));
        }
        h += "</table>\n";
    }
    h + "</body></html>\n"
}

// Ctrl+P or the print button: the list (in the UI's language, your shortcuts too) as a page in the default
// browser, to print or keep beside. The window stays: it closes by itself once the browser takes the front.
unsafe fn open_keys_sheet() {
    let ko = KO.load(Ordering::Relaxed);
    let base = tc_text(tr(KEYS_EN, KEYS_KO), app(|a| a.s.tc_keys), ko);
    let html = keys_html(&key_rows(&keys_text(&base, &user_keys(), ko)), ko, env!("CARGO_PKG_VERSION"));
    if let Err(why) = open_page(SHEET_FILE, &html, ko) {
        warn(if ko { format!("인쇄용 단축키 표를 열 수 없음: {why}") } else { format!("Can't open the printable shortcut sheet: {why}") });
    }
}

// Writes `file` over in %TEMP% and opens it in the default browser; else why not.
pub(crate) unsafe fn open_page(file: &str, html: &str, ko: bool) -> std::result::Result<(), String> {
    let path = std::env::temp_dir().join(file);
    std::fs::write(&path, html).map_err(|e| e.to_string())?;
    // the path itself, not a file:// address, so a Korean user name stays as it is
    let r = ShellExecuteW(None, w!("open"), &HSTRING::from(path.as_os_str()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL).0 as isize;
    if r > 32 {
        return Ok(());
    }
    // 32 or less covers no associated program, access denied, policy blocks…: say only that it failed, with the code
    Err(if ko { format!("Windows가 열지 못함 (코드 {r})") } else { format!("Windows didn't open it (code {r})") })
}

// One list item per row, as a screen reader reads it: "keys: description". The first item of a section
// starts with the section's name, the first of a group with the group's; a mouse line's continuation joins
// it with a space. Same rows as key_rows.
#[cfg(test)]
pub(crate) fn key_items(text: &str, names: [&str; 2]) -> Vec<String> {
    named_items(key_texts(text), &key_rows(text), names)
}

// key_items before the section names: [keyboard, mouse & buttons], one string per row.
pub(crate) fn key_texts(text: &str) -> [Vec<String>; 2] {
    let (keys, mouse) = text.split_once("\n\n").unwrap_or((text, ""));
    let kb: Vec<String> = keys.lines().filter_map(|l| l.split_once('\t')).map(|(k, d)| format!("{k}: {d}")).collect();
    let mut ms: Vec<String> = Vec::new();
    for l in mouse.lines() {
        match (l.contains(": "), ms.last_mut()) {
            (true, _) => ms.push(l.into()),
            (false, Some(last)) => {
                last.push(' ');
                last.push_str(l);
            }
            (false, None) => {}
        }
    }
    [kb, ms]
}

// The first item of each section that has any rows starts with the section's name; an item whose group (rows: the
// same rows as secs, one for one) differs from the item before it, with the group's, after the section's:
// "Keyboard. Tabs. Ctrl+T / Ctrl+W: …".
pub(crate) fn named_items(secs: [Vec<String>; 2], rows: &[Vec<KeyRow>; 2], names: [&str; 2]) -> Vec<String> {
    let mut out = Vec::new();
    for (sec, (name, list)) in names.iter().zip(secs).enumerate() {
        for (i, t) in list.into_iter().enumerate() {
            let group = rows[sec][i].group.as_str();
            let mut item = if i == 0 { format!("{name}. ") } else { String::new() };
            if !group.is_empty() && (i == 0 || rows[sec][i - 1].group != group) {
                item += group;
                item += ". ";
            }
            item += &t;
            out.push(item);
        }
    }
    out
}

// Ctrl+↓ / Ctrl+↑ in the list: the first row of the next group / of this group, or from its first row, of the one
// before. marks: each shown row's (section, group), so the mouse rows are one group after the last, the ⇄ menu's
// items and the View menu's settings the next two. None: no such row (the list stays where it is).
pub(crate) fn keys_group_step(marks: &[(usize, &str)], cur: usize, down: bool) -> Option<usize> {
    let mut starts = (0..marks.len()).filter(|&i| i == 0 || marks[i] != marks[i - 1]);
    if down {
        starts.find(|&i| i > cur)
    } else {
        starts.take_while(|&i| i < cur).last()
    }
}

// Each row's slice of the content as a list item (top, bottom): from halfway into the gap above it to halfway
// into the gap below. The first item of a section also holds its title, the first of a group the group's; the first
// and last reach the padding.
pub(crate) fn keys_bands(g: &KeysGeo, dpi: i32) -> Vec<(i32, i32)> {
    let half = 3 * dpi / 96;
    let n = g.rows.len();
    (0..n).map(|i| (if i == 0 { 0 } else { g.rows[i - 1].row.bottom + half }, if i + 1 == n { g.h } else { g.rows[i].row.bottom + half })).collect()
}

// An owner-drawn list box keeps an item's height in a byte
pub(crate) const KEYS_ITEM_MAX: i32 = 255;

// The find box: every word typed (any case) is somewhere in the row's keys or description, in English or
// Korean, so "zip" finds the compress row on a Korean screen too, or in its KEY_WORDS / VIEW_WORDS. An empty box keeps every row.
pub(crate) fn keys_match(query: &str, en: &KeyRow, ko: &KeyRow) -> bool {
    let caps = [en, ko].map(|r| r.keys.join(", "));
    let others = KEY_WORDS.iter().filter(|(k, _)| caps.iter().any(|c| c == k)).map(|(_, words)| words.to_string());
    let others = others.chain(VIEW_WORDS.iter().filter(|(id, _)| *id == en.cmd && !is_send(en)).map(|(_, words)| words.to_string()));
    let hay = [en, ko].iter().flat_map(|r| r.keys.iter().chain([&r.desc])).map(|t| t.to_lowercase()).chain(others).collect::<Vec<_>>().join("\n");
    query.split_whitespace().all(|w| name_has(&hay, &w.to_lowercase()))
}

// The rows of each section that match, by number. shown and other are the same rows in the two languages
// (shortcut_rows keeps KEYS_EN and KEYS_KO row for row).
pub(crate) fn keys_filter(query: &str, shown: &[Vec<KeyRow>; 2], other: &[Vec<KeyRow>; 2]) -> [Vec<usize>; 2] {
    let sec = |s: usize| (0..shown[s].len()).filter(|&j| keys_match(query, &shown[s][j], other[s].get(j).unwrap_or(&shown[s][j]))).collect();
    [sec(0), sec(1)]
}

// keys_filter, and when nothing matches, once more with the words the same keys type in the other of Korean and English:
// those words come back too if they found any.
pub(crate) fn keys_search(query: &str, shown: &[Vec<KeyRow>; 2], other: &[Vec<KeyRow>; 2]) -> ([Vec<usize>; 2], Option<String>) {
    let any = |hit: &[Vec<usize>; 2]| hit.iter().any(|s| !s.is_empty());
    let hit = keys_filter(query, shown, other);
    if !any(&hit) {
        if let Some(words) = other_keys(query.trim()) {
            let again = keys_filter(&words, shown, other);
            if any(&again) {
                return (again, Some(words));
            }
        }
    }
    (hit, None)
}

// The row lit first among those found (hit: keys_filter's), by its place in the list: the first one, unless the words
// are all in a ⇄ item's name and no keyboard row starts by saying them (its description up to a ':'). So "중복" lights
// the duplicate finder, not F8 that only mentions it, and "copy" still the first shortcut. No Korean initials here.
pub(crate) fn keys_first(query: &str, hit: &[Vec<usize>; 2], shown: &[Vec<KeyRow>; 2], other: &[Vec<KeyRow>; 2]) -> usize {
    let query = query.to_lowercase();
    let says = |t: &str| {
        let t = t.to_lowercase();
        query.split_whitespace().all(|w| t.contains(w))
    };
    let langs = [shown, other];
    if query.trim().is_empty() || hit[0].iter().any(|&j| langs.iter().any(|l| l[0].get(j).is_some_and(|r| says(r.desc.split(':').next().unwrap())))) {
        return 0;
    }
    let named = |&j: &usize| is_send(&shown[1][j]) && langs.iter().any(|l| l[1].get(j).is_some_and(|r| says(&r.keys[0])));
    hit[1].iter().position(named).map_or(0, |k| hit[0].len() + k)
}

// The find box in the title bar, between the title (title_w wide) and the print button: its pill, and the edit inside it a line (lh) high.
pub(crate) fn keys_find_rects(width: i32, dpi: i32, title_w: i32, lh: i32) -> (RECT, RECT) {
    let s = |v: i32| v * dpi / 96;
    let right = keys_print(width, dpi).left - s(8);
    let left = (right - s(280)).max(s(KEYS_PAD) + title_w + s(16)).min(right);
    let field = RECT { left, top: s(8), right, bottom: s(36) };
    let top = (field.top + field.bottom - lh) / 2;
    let edit = RECT { left: (left + s(10)).min(right), top, right: (right - s(8)).max(left), bottom: top + lh };
    (field, edit)
}

const ID_KEYS_LIST: i32 = 1;
const ID_KEYS_FIND: i32 = 2;
const ID_KEYS_LIVE: i32 = 3;

struct KeysList {
    g: KeysGeo,
    rows: Vec<KeyRow>,
    bands: Vec<(i32, i32)>,
    all: [Vec<KeyRow>; 2],    // the shown language's rows, unfiltered
    other: [Vec<KeyRow>; 2],  // the other language's, row for row, so either one finds
    texts: [Vec<String>; 2],  // each row as a screen reader reads it
    width: i32,               // the list's layout width and arrangement, kept to lay out a filtered list again
    stacked: bool,
    field: RECT,              // the find box's pill in the title bar
    none: Option<(String, i32)>, // nothing matches: the one item's words and height
    found: usize,             // the count last read out
    first: usize,             // the row lit first (keys_first)
    note: Option<&'static str>, // in the title's place: why the chosen row can't run
    swapped: Option<String>,  // there too, when there is no note: the words found instead (other_note)
}

thread_local! {
    // the open window's layout, measured once: its items are measured and drawn from it
    static KEYS_LIST: RefCell<Option<KeysList>> = const { RefCell::new(None) };
    // set while a wheel over the title bar is being handed to the list
    static KEYS_WHEEL: Cell<bool> = const { Cell::new(false) };
    // the row Enter went down on or a double-click chose: runs once let go (keys_run). Another key, the list losing
    // the focus or the window going drops it.
    static KEYS_RUN: Cell<Option<isize>> = const { Cell::new(None) };
}

// The list's width less its scrollbar, so items measure and draw the same with or without one.
unsafe fn keys_list_w(win_w: i32, dpi: i32) -> i32 {
    win_w - 2 - GetSystemMetricsForDpi(SM_CXVSCROLL, dpi as u32)
}

unsafe fn keys_list(h: HWND) -> HWND {
    GetDlgItem(Some(h), ID_KEYS_LIST).unwrap_or_default()
}

pub(crate) unsafe fn open_keys() {
    let (main, dpi, open, font) = app(|a| (a.main, a.dpi, a.keys_popup, a.font));
    if !open.0.is_null() {
        _ = SetFocus(Some(keys_list(open)));
        return;
    }
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    _ = GetMonitorInfoW(MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST), &mut mi);
    let work = mi.rcWork;
    let max_w = (work.right - work.left) * 9 / 10;
    let mut w = (760 * dpi / 96).min(max_w);
    let (users, ko) = (user_keys(), KO.load(Ordering::Relaxed));
    let whole = |base: &str, ko: bool| keys_text(&tc_text(base, app(|a| a.s.tc_keys), ko), &users, ko);
    let (shown, other) = (whole(tr(KEYS_EN, KEYS_KO), ko), whole(tr(KEYS_KO, KEYS_EN), !ko));
    let (mut all, mut other, mut texts) = (key_rows(&shown), key_rows(&other), key_texts(&shown));
    // a row that runs says so after its keys, as the drawn ▶ does
    let runs = tr(" (Enter runs it)", " (Enter로 실행)");
    for (t, _) in texts[0].iter_mut().zip(&all[0]).filter(|(_, r)| row_run(r) != RowRun::No) {
        t.insert_str(t.find(": ").unwrap_or(0), runs);
    }
    // the ⇄ menu's items and the View menu's settings last, not in the keyboard section: their long names would widen
    // its key column
    for [en, kr] in [send_rows(), view_rows(|id| view_state(id))] {
        let (rows, rows_other) = if ko { (kr, en) } else { (en, kr) };
        texts[1].extend(rows.iter().map(|r| format!("{}{runs}: {}", r.keys[0], r.desc)));
        all[1].extend(rows);
        other[1].extend(rows_other);
    }
    let mut g = keys_geo(&all, &all[0], keys_list_w(w, dpi), dpi, false);
    // on a very high DPI the longest rows outgrow a list item: wider, they wrap into fewer lines
    while w < max_w && keys_tallest(&g, dpi) > KEYS_ITEM_MAX {
        w = (w + w / 5).min(max_w);
        g = keys_geo(&all, &all[0], keys_list_w(w, dpi), dpi, false);
    }
    // still too tall at the widest: put the keys above the description so it wraps across the whole width
    let mut stacked = false;
    if keys_tallest(&g, dpi) > KEYS_ITEM_MAX {
        let st = keys_geo(&all, &all[0], keys_list_w(w, dpi), dpi, true);
        if keys_tallest(&st, dpi) < keys_tallest(&g, dpi) {
            (g, stacked) = (st, true);
        }
    }
    let head = keys_head(dpi);
    let h = (head + g.h + 1).min((work.bottom - work.top) * 9 / 10);
    let mut rc = RECT::default();
    _ = GetWindowRect(main, &mut rc);
    let x = ((rc.left + rc.right - w) / 2).clamp(work.left, work.right - w);
    let y = ((rc.top + rc.bottom - h) / 2).clamp(work.top, work.bottom - h);
    let prev = GetFocus();
    app(|a| a.keys_prev = prev);
    let bands = keys_bands(&g, dpi);
    let title = keys_title();
    let (field, edit) = keys_find_rects(w, dpi, ui_text_size(title).cx, ui_text_size("Ag").cy);
    let rows: Vec<KeyRow> = all.iter().flatten().cloned().collect();
    let items = named_items(texts.clone(), &all, keys_sections());
    let found = rows.len();
    let width = keys_list_w(w, dpi);
    KEYS_LIST.set(Some(KeysList { g, rows, bands, all, other, texts, width, stacked, field, none: None, found, first: 0, note: None, swapped: None }));
    let title = HSTRING::from(title);
    let Ok(p) = CreateWindowExW(WS_EX_TOOLWINDOW, w!("GridsKeys"), &title, WS_POPUP | WS_CLIPCHILDREN, x, y, w, h, Some(main), None, None, None) else {
        KEYS_LIST.set(None);
        return;
    };
    popup_chrome(p);
    app(|a| a.keys_popup = p);
    // a real list: ↑/↓, PgUp/PgDn, Home/End and the wheel move through it a row at a time, and screen readers read each row
    let style = (LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT | LBS_NOTIFY) as u32 | WS_VSCROLL.0;
    let lb = child(p, w!("LISTBOX"), w!(""), style, WINDOW_EX_STYLE(0), ID_KEYS_LIST, font);
    _ = MoveWindow(lb, 1, head, w - 2, h - head - 1, false);
    if DARK_ON.load(Ordering::Relaxed) {
        _ = SetWindowTheme(lb, w!("DarkMode_Explorer"), PCWSTR::null()); // dark scrollbar
    }
    a11y_name(lb, Some(tr("Shortcuts, menu items and settings, Enter runs one", "단축키·메뉴·설정 목록, Enter로 실행")));
    for t in items {
        let t = HSTRING::from(t);
        SendMessageW(lb, LB_ADDSTRING, None, Some(LPARAM(t.as_ptr() as isize)));
    }
    SendMessageW(lb, LB_SETCURSEL, Some(WPARAM(0)), None);
    // the find box in the title bar: typing keeps only the rows with every word (keys_refilter on EN_CHANGE)
    let find = child(p, w!("EDIT"), w!(""), ES_AUTOHSCROLL as u32, WINDOW_EX_STYLE(0), ID_KEYS_FIND, font);
    _ = SetWindowSubclass(find, Some(filter_hint_proc), 4, HINT_KEYS);
    _ = MoveWindow(find, edit.left, edit.top, edit.right - edit.left, edit.bottom - edit.top, false);
    a11y_name(find, Some(tr("Find shortcuts, menu items and settings", "단축키·메뉴·설정 찾기")));
    // zero size, a polite live region: how many rows a search left is read out by itself
    let live = child(p, w!("STATIC"), w!(""), 0, WINDOW_EX_STYLE(0), ID_KEYS_LIVE, HFONT::default());
    keys_live(live, true);
    _ = ShowWindow(p, SW_SHOW);
    _ = SetFocus(Some(lb));
}

fn keys_tallest(g: &KeysGeo, dpi: i32) -> i32 {
    keys_bands(g, dpi).iter().map(|(t, b)| b - t).max().unwrap_or(0)
}

unsafe fn ui_text_size(t: &str) -> SIZE {
    let font = app(|a| a.font);
    let dc = GetDC(None);
    let old = SelectObject(dc, font.into());
    let mut sz = SIZE::default();
    _ = GetTextExtentPoint32W(dc, &t.encode_utf16().collect::<Vec<_>>(), &mut sz);
    SelectObject(dc, old);
    ReleaseDC(None, dc);
    sz
}

// The live region's annotation, on when made and off before it goes. Failing only loses the reading.
unsafe fn keys_live(h: HWND, on: bool) {
    if h.0.is_null() {
        return;
    }
    let Ok(acc) = CoCreateInstance::<_, IAccPropServices>(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER) else { return };
    let (obj, me) = (OBJID_CLIENT.0 as u32, CHILDID_SELF);
    _ = if on { acc.SetHwndProp(h, obj, me, LiveSetting_Property_GUID, &VARIANT::from(Polite.0)) } else { acc.ClearHwndProps(h, obj, me, &[LiveSetting_Property_GUID]) };
}

unsafe fn keys_find(h: HWND) -> HWND {
    GetDlgItem(Some(h), ID_KEYS_FIND).unwrap_or_default()
}

// The find box's words changed: lay out only the matching rows (columns as for the whole list, sections with
// none left out) and fill the list with them again. KEYS_LIST changes first and its borrow ends before the list
// is refilled: each LB_ADDSTRING measures its item from it on the spot.
unsafe fn keys_refilter(h: HWND) {
    let find = keys_find(h);
    let mut buf = vec![0u16; GetWindowTextLengthW(find).max(0) as usize + 1];
    let n = GetWindowTextW(find, &mut buf).max(0) as usize;
    let q = String::from_utf16_lossy(&buf[..n]);
    let dpi = app(|a| a.dpi);
    let picked = KEYS_LIST.with_borrow(|kl| {
        let kl = kl.as_ref()?;
        let (hit, words) = keys_search(&q, &kl.all, &kl.other);
        let rows = |s: usize| hit[s].iter().map(|&j| kl.all[s][j].clone()).collect::<Vec<_>>();
        let texts = |s: usize| hit[s].iter().map(|&j| kl.texts[s][j].clone()).collect::<Vec<_>>();
        let first = keys_first(words.as_deref().unwrap_or(&q), &hit, &kl.all, &kl.other);
        let swapped = words.map(|w| other_note(&w, KO.load(Ordering::Relaxed)));
        Some(([rows(0), rows(1)], [texts(0), texts(1)], kl.all[0].clone(), kl.width, kl.stacked, first, swapped))
    });
    let Some((secs, texts, key_src, width, stacked, first, swapped)) = picked else { return };
    let mut g = keys_geo(&secs, &key_src, width, dpi, stacked);
    // a long row first in its section takes the title above it too: if that outgrows an item, stack as when opened
    let mut st_now = stacked;
    if !stacked && keys_tallest(&g, dpi) > KEYS_ITEM_MAX {
        let st = keys_geo(&secs, &key_src, width, dpi, true);
        if keys_tallest(&st, dpi) < keys_tallest(&g, dpi) {
            (g, st_now) = (st, true);
        }
    }
    // still too tall: leave the section titles out while finding (the read-out items keep the section names)
    if keys_tallest(&g, dpi) > KEYS_ITEM_MAX {
        g = keys_geo_at(&secs, &key_src, width, dpi, st_now, false);
    }
    let count = secs[0].len() + secs[1].len();
    let q = q.trim();
    let none = (count == 0).then(|| {
        let t = if KO.load(Ordering::Relaxed) { format!("'{q}'에 맞는 단축키·메뉴·설정이 없습니다") } else { format!("No shortcuts, menu items or settings match '{q}'") };
        (t, ui_text_size("Ag").cy + 2 * (KEYS_PAD * dpi / 96))
    });
    let items = match &none {
        Some((t, _)) => vec![t.clone()],
        None => named_items(texts, &secs, keys_sections()),
    };
    let lb = keys_list(h);
    SendMessageW(lb, WM_SETREDRAW, Some(WPARAM(0)), None);
    let said = KEYS_LIST.with_borrow_mut(|kl| {
        let kl = kl.as_mut()?;
        kl.bands = keys_bands(&g, dpi);
        kl.rows = secs.into_iter().flatten().collect();
        kl.g = g;
        kl.none = none.clone();
        kl.first = first;
        let retitled = kl.swapped != swapped;
        kl.swapped = swapped.clone();
        // read out only when the count or the words found instead change, not at every keystroke (an IME sends one per
        // syllable too)
        let said = ((kl.found != count || retitled) && !q.is_empty()).then_some(count);
        kl.found = count;
        Some((said, retitled))
    });
    let (said, retitled) = said.unwrap_or_default();
    if retitled {
        _ = InvalidateRect(Some(h), None, false); // the title bar
    }
    SendMessageW(lb, LB_RESETCONTENT, None, None);
    for t in items {
        let t = HSTRING::from(t);
        SendMessageW(lb, LB_ADDSTRING, None, Some(LPARAM(t.as_ptr() as isize)));
    }
    SendMessageW(lb, LB_SETCURSEL, Some(WPARAM(if count > 0 { first } else { usize::MAX })), None);
    SendMessageW(lb, WM_SETREDRAW, Some(WPARAM(1)), None);
    // the frame too: a scrollbar that came or went is not left drawn as it was
    _ = RedrawWindow(Some(lb), None, None, RDW_FRAME | RDW_INVALIDATE | RDW_ERASE);
    if let Some(n) = said {
        let t = match &none {
            Some((t, _)) => t.clone(),
            None if KO.load(Ordering::Relaxed) => format!("{n}개 찾음"),
            None => format!("{n} found"),
        };
        let t = match &swapped {
            Some(s) => format!("{s} · {t}"),
            None => t,
        };
        keys_say(h, &t);
    }
}

// From the find box to the list, on the row lit first.
unsafe fn keys_to_list(h: HWND) {
    let lb = keys_list(h);
    if let Some(first) = KEYS_LIST.with_borrow(|kl| kl.as_ref().filter(|kl| !kl.rows.is_empty()).map(|kl| kl.first)) {
        SendMessageW(lb, LB_SETCURSEL, Some(WPARAM(first)), None);
    }
    _ = SetFocus(Some(lb));
}

// Ctrl+↓ / Ctrl+↑ in the list: to the first row of the next / this or the previous group, scrolled to the top so
// the group's title shows above it. Nothing when nothing matched.
unsafe fn keys_group_jump(h: HWND, down: bool) {
    let lb = keys_list(h);
    let cur = SendMessageW(lb, LB_GETCURSEL, None, None).0;
    let to = KEYS_LIST.with_borrow(|kl| {
        let kl = kl.as_ref().filter(|kl| kl.none.is_none())?;
        let marks: Vec<(usize, &str)> = kl.g.rows.iter().zip(&kl.rows).map(|(g, r)| (g.sec, r.group.as_str())).collect();
        match usize::try_from(cur) {
            Ok(cur) => keys_group_step(&marks, cur, down),
            Err(_) => (!marks.is_empty()).then_some(0), // nothing chosen yet: the first row
        }
    });
    if let Some(i) = to {
        SendMessageW(lb, LB_SETCURSEL, Some(WPARAM(i)), None);
        SendMessageW(lb, LB_SETTOPINDEX, Some(WPARAM(i)), None);
    }
}

// To the find box, its words selected so typing replaces them.
unsafe fn keys_to_find(h: HWND) {
    let find = keys_find(h);
    _ = SetFocus(Some(find));
    SendMessageW(find, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
}

// The shortcut window's keys, from key() (keyboard.rs): what isn't taken here is the list's or the find box's
// (typing, IME included), never a pane shortcut behind it. true: taken.
// Ctrl+/ closes from anywhere. Esc first empties the find box, then closes. The box's Enter / ↓ / Tab go to the list's
// row lit first (keys_first); the list's Tab and Ctrl+F (anywhere) go to the box. In the list Ctrl+↓ / Ctrl+↑ go from
// group to group (the box's own Ctrl+arrows stay its).
pub(crate) unsafe fn keys_key(m: &MSG, keys: HWND, ctrl: bool, shift: bool, alt: bool) -> bool {
    let find = keys_find(keys);
    let in_find = !find.0.is_null() && m.hwnd == find;
    let in_list = m.hwnd == keys_list(keys);
    KEYS_RUN.set(None);
    keys_note(keys, None);
    match VIRTUAL_KEY(m.wParam.0 as u16) {
        k @ (VK_DOWN | VK_UP) if in_list && ctrl && !shift && !alt => keys_group_jump(keys, k == VK_DOWN),
        // auto-repeat (bit 30) is swallowed: holding Ctrl+/ toggles once
        VK_OEM_2 if ctrl && !shift && !alt => {
            if m.lParam.0 & (1 << 30) == 0 {
                close_keys();
            }
        }
        VK_ESCAPE if GetWindowTextLengthW(find) > 0 => {
            app(|a| a.held = Some(VK_ESCAPE.0)); // held down, it doesn't go on to close the window
            _ = SetWindowTextW(find, w!("")); // EN_CHANGE: every row again
        }
        VK_ESCAPE => close_keys(),
        VK_RETURN | VK_DOWN if in_find && !ctrl && !shift && !alt => keys_to_list(keys),
        // Ctrl+E anywhere: grids-keys.txt in an editor (held, once)
        VK_E if ctrl && !shift && !alt => {
            if m.lParam.0 & (1 << 30) == 0 {
                keys_edit();
            }
        }
        // Enter: the row runs when it is let go (keys_enter_up). Not a repeat: the find box's Enter, still down, came here
        VK_RETURN if in_list && !ctrl && !shift && !alt => {
            if m.lParam.0 & (1 << 30) == 0 {
                app(|x| x.held = Some(VK_RETURN.0));
                KEYS_RUN.set(Some(keys_cur(keys)));
            }
        }
        VK_TAB if !ctrl && !alt => {
            if in_find {
                keys_to_list(keys)
            } else {
                keys_to_find(keys)
            }
        }
        VK_F if ctrl && !shift && !alt => keys_to_find(keys),
        // Ctrl+P anywhere: the printable sheet. Held, once: repeats would open a tab each before the browser is in front
        VK_P if ctrl && !shift && !alt => {
            if m.lParam.0 & (1 << 30) == 0 {
                open_keys_sheet();
            }
        }
        _ => return false,
    }
    true
}

// Esc, ✕ or Ctrl+/ again: back to where the user was. (Losing activation just closes: focus is already elsewhere.)
pub(crate) unsafe fn close_keys() {
    let (h, prev, active) = app(|a| (a.keys_popup, a.keys_prev, a.s.active));
    _ = DestroyWindow(h);
    if !prev.0.is_null() && IsWindow(Some(prev)).as_bool() {
        _ = SetFocus(Some(prev));
    } else {
        focus_view(active);
    }
}

pub(crate) unsafe fn toggle_keys() {
    if app(|a| a.keys_popup.0.is_null()) {
        open_keys();
    } else {
        close_keys();
    }
}

// The fixed title bar; the list below it draws the rows.
pub(crate) unsafe fn paint_keys(h: HWND) {
    let (dpi, font, icon_font) = app(|a| (a.dpi, a.font, a.icon_font));
    let s = |v: i32| v * dpi / 96;
    let head = keys_head(dpi);
    buffered(h, |dc, rc| {
        fill(dc, rc, pal().card);
        let bar = RECT { bottom: head, ..rc };
        fill(dc, RECT { top: head - 1, ..bar }, pal().line);
        let shown = KEYS_LIST.with_borrow(|kl| kl.as_ref().map(|kl| (kl.field, kl.note.map(String::from).or_else(|| kl.swapped.clone()))));
        let right = shown.as_ref().map_or(bar.right, |(field, _)| field.left - s(8));
        let title = shown.as_ref().and_then(|(_, note)| note.as_deref()).unwrap_or(keys_title());
        text(dc, RECT { left: s(KEYS_PAD), right, ..bar }, title, font, pal().text, DT_LEFT);
        // the find box's field (its borderless edit sits on the same colour)
        if let Some((field, _)) = shown {
            fill(dc, field, pal().pill);
            frame(dc, field, 1, pal().line);
        }
        text(dc, keys_print(rc.right, dpi), "\u{E749}", icon_font, pal().sub, DT_CENTER);
        text(dc, keys_close(rc.right, dpi), "\u{E711}", icon_font, pal().sub, DT_CENTER);
        frame(dc, rc, 1, pal().line);
    });
}

// One row, laid out as before but moved into its item; the chosen row gets a band and a selection-colour edge.
unsafe fn draw_key_item(d: &DRAWITEMSTRUCT) {
    let (dc, rc, i) = (d.hDC, d.rcItem, d.itemID as usize);
    let (dpi, font, small, accent) = app(|a| (a.dpi, a.font, a.small_font, a.s.accent_now()));
    let s = |v: i32| v * dpi / 96;
    fill(dc, rc, pal().card);
    KEYS_LIST.with_borrow(|kl| {
        let Some(kl) = kl else { return };
        // nothing matches: one muted line in place of the rows, never highlighted
        if let (Some((t, _)), 0) = (&kl.none, i) {
            let pad = s(KEYS_PAD);
            text(dc, RECT { left: rc.left + pad, right: rc.right - pad, ..rc }, t, font, pal().sub, DT_LEFT);
            return;
        }
        let (Some(gr), Some(r), Some(&(top, bottom))) = (kl.g.rows.get(i), kl.rows.get(i), kl.bands.get(i)) else { return };
        let dy = rc.top - top;
        let mv = |r: RECT| RECT { top: r.top + dy, bottom: r.bottom + dy, ..r };
        let sel = d.itemState.0 & ODS_SELECTED.0 != 0;
        if sel {
            let hl = RECT { left: rc.left, top: (gr.row.top - s(3)).max(top) + dy, right: rc.right, bottom: (gr.row.bottom + s(3)).min(bottom) + dy };
            fill(dc, hl, pal().pill);
            fill(dc, RECT { right: hl.left + s(2).max(2), ..hl }, accent);
        }
        let title_rc = kl.g.titles[gr.sec]; // empty when laid out without titles
        if (i == 0 || kl.g.rows[i - 1].sec != gr.sec) && title_rc.bottom > title_rc.top {
            // the section's name in the list's own font and colour, over the smaller group titles under it
            text(dc, mv(kl.g.titles[gr.sec]), keys_sections()[gr.sec], font, pal().text, DT_LEFT);
        }
        // a group's title: its name, muted and small, then a hairline across to the edge
        if gr.group.bottom > gr.group.top {
            let g = mv(gr.group);
            text(dc, g, &r.group, small, pal().sub, DT_LEFT);
            let old = SelectObject(dc, small.into());
            let mut sz = SIZE::default();
            _ = GetTextExtentPoint32W(dc, &r.group.encode_utf16().collect::<Vec<_>>(), &mut sz);
            SelectObject(dc, old);
            let (left, mid) = (g.left + sz.cx + s(10), (g.top + g.bottom) / 2);
            if left < g.right {
                fill(dc, RECT { left, top: mid, right: g.right, bottom: mid + 1 }, pal().line);
            }
        }
        // a row Enter runs: ▶ in the margin before its first keycap, or the first line of a setting's name
        if row_run(r) != RowRun::No {
            let cap = mv(gr.keys[0]);
            let bottom = if gr.sec == 0 { cap.bottom } else { cap.top + wrap_text(dc, cap, "Ag", font, 0, true).1 };
            text(dc, RECT { left: rc.left + s(3), right: rc.left + s(KEYS_PAD - 2), top: cap.top, bottom }, "▶", small, if sel { pal().text } else { pal().sub }, DT_CENTER);
        }
        for (k, kr) in r.keys.iter().zip(&gr.keys) {
            let kr = mv(*kr);
            if gr.sec == 0 {
                fill(dc, kr, if sel { pal().card } else { pal().pill }); // caps stay caps on the band
                frame(dc, kr, 1, pal().line);
                text(dc, RECT { left: kr.left + s(4), right: kr.right - s(4), ..kr }, k, font, pal().text, DT_CENTER);
            } else {
                wrap_text(dc, kr, k, font, pal().text, false);
            }
        }
        wrap_text(dc, mv(gr.desc), &r.desc, font, pal().text, false);
    });
}

pub(crate) extern "system" fn keys_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => paint_keys(h),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SETFOCUS => _ = SetFocus(Some(keys_list(h))), // a click on the title bar leaves the keys with the list
            // over the title bar the list scrolls too; what the list passes up itself (Ctrl / Shift + wheel) stops here,
            // including the wheel this forwarded: the list sends that back up within the same call, so it isn't sent again
            WM_MOUSEWHEEL => {
                let (x, y) = xy(lp);
                let mut pt = POINT { x, y };
                _ = ScreenToClient(h, &mut pt);
                if pt.y < keys_head(app(|a| a.dpi)) && !KEYS_WHEEL.replace(true) {
                    SendMessageW(keys_list(h), msg, Some(wp), Some(lp));
                    KEYS_WHEEL.set(false);
                }
            }
            WM_MEASUREITEM => {
                let mi = &mut *(lp.0 as *mut MEASUREITEMSTRUCT);
                let i = mi.itemID as usize;
                let h = KEYS_LIST.with_borrow(|kl| kl.as_ref().and_then(|kl| kl.bands.get(i).map(|(t, b)| b - t).or(kl.none.as_ref().map(|n| n.1))));
                mi.itemHeight = h.map_or(1, |h| h.clamp(1, KEYS_ITEM_MAX)) as u32;
                return LRESULT(1);
            }
            WM_DRAWITEM => {
                draw_key_item(&*(lp.0 as *const DRAWITEMSTRUCT));
                return LRESULT(1);
            }
            WM_CTLCOLORLISTBOX => {
                let dc = HDC(wp.0 as _);
                SetDCBrushColor(dc, cref(pal().card));
                return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
            }
            WM_LBUTTONUP => {
                let (x, y) = xy(lp);
                let mut rc = RECT::default();
                _ = GetClientRect(h, &mut rc);
                let r = keys_close(rc.right, app(|a| a.dpi));
                let field = KEYS_LIST.with_borrow(|kl| kl.as_ref().map(|kl| kl.field)).unwrap_or_default();
                let inside = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
                if inside(r) {
                    close_keys();
                } else if inside(keys_print(rc.right, app(|a| a.dpi))) {
                    open_keys_sheet();
                } else if inside(field) {
                    keys_to_find(h); // the field's edge around the edit
                }
            }
            WM_COMMAND if (wp.0 & 0xffff) as i32 == ID_KEYS_FIND && (wp.0 >> 16) as u32 == EN_CHANGE => keys_refilter(h),
            WM_COMMAND if (wp.0 & 0xffff) as i32 == ID_KEYS_LIST => match (wp.0 >> 16) as u32 {
                LBN_DBLCLK => keys_double(h),
                LBN_SELCHANGE => keys_note(h, None),
                LBN_KILLFOCUS => KEYS_RUN.set(None),
                _ => {}
            },
            WM_TIMER if wp.0 == TIMER_KEYS_RUN => {
                if GetKeyState(VK_LBUTTON.0 as i32) >= 0 {
                    _ = KillTimer(Some(h), TIMER_KEYS_RUN);
                    keys_run(h);
                }
            }
            WM_CTLCOLOREDIT => return edit_colors(wp),
            // Esc, Ctrl+/, Tab, Ctrl+F ... are taken in keys_key (from key() in keyboard.rs)
            WM_ACTIVATE if (wp.0 & 0xffff) as u32 == WA_INACTIVE => _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)),
            WM_DESTROY => {
                a11y_name(keys_list(h), None);
                a11y_name(keys_find(h), None);
                keys_live(GetDlgItem(Some(h), ID_KEYS_LIVE).unwrap_or_default(), false);
                KEYS_LIST.set(None);
                KEYS_RUN.set(None);
                app(|a| a.keys_popup = HWND::default());
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Which rows Enter runs and with which key, both languages alike: a row added or reworded must land on the right side.
    #[test]
    fn rows_that_run() {
        let (en, ko) = (key_rows(KEYS_EN), key_rows(KEYS_KO));
        let runs = |rows: &[KeyRow]| rows.iter().map(row_run).collect::<Vec<_>>();
        assert_eq!(runs(&en[0]), runs(&ko[0]));
        assert!(en[1].iter().chain(&ko[1]).all(|r| row_run(r) == RowRun::No)); // mouse & buttons
        let (mut no, mut many, mut one_of) = (Vec::new(), Vec::new(), Vec::new());
        for r in &en[0] {
            match row_run(r) {
                RowRun::No => no.push(r.keys[0].as_str()),
                RowRun::Keys(caps) => {
                    for c in &caps {
                        assert!(cap_route(c, true).is_some(), "{c}");
                    }
                    assert_eq!(caps[0], r.keys[0]);
                    match (caps.len(), r.keys.len()) {
                        (1, 1) => {}
                        (1, _) => one_of.push(r.keys[0].as_str()),
                        _ => many.push(caps.join(" ")),
                    }
                }
                other => panic!("{:?}: {other:?}", r.keys),
            }
        }
        // Explorer's, ranges, the boxes', the rename box's, the preview's, this window's own, Windows-wide
        let pressed = [
            "Ctrl+1 … Ctrl+9", "Enter", "Ctrl+Backspace", "Alt+1 … Alt+9", "Alt+Shift+1 … Alt+Shift+9", "Ctrl+Shift+1 … Ctrl+Shift+8", "F2", "F2", "Ctrl+↑", "↓",
            "Alt+↓ in the filter", "Ctrl+Enter in the filter", "Shift+Enter in the filter", "Del", "Insert", "Ctrl+wheel", "Tab", "Ctrl+F in the preview", "Ctrl+R", "Ctrl+U", "Ctrl+/", "Alt", "Ctrl", "Win+Alt+E", "Ctrl+Alt+G",
        ];
        assert_eq!(no, pressed);
        // keys that do the same: the first runs
        assert_eq!(one_of, ["F6", "Ctrl+L", "Num+", "F3"]);
        // keys that differ: picked from a menu
        let picked = [
            "Ctrl+Tab Ctrl+Shift+Tab", "Alt+Shift+← Alt+Shift+→ Alt+Shift+↑ Alt+Shift+↓", "Ctrl+Alt+Shift+← Ctrl+Alt+Shift+→ Ctrl+Alt+Shift+↑ Ctrl+Alt+Shift+↓",
            "Ctrl+Alt+← Ctrl+Alt+→ Ctrl+Alt+↑ Ctrl+Alt+↓", "Alt+← Alt+→", "Alt+PgDn Alt+PgUp", "Ctrl+T Ctrl+W", "Ctrl+Enter Ctrl+Shift+Enter", "Ctrl+PgDn Ctrl+PgUp",
            "Ctrl+Shift+PgDn Ctrl+Shift+PgUp", "Alt+Num+ Alt+Num−", "F8 Shift+F8", "Alt+End Alt+Home", "Alt+Shift+End Alt+Shift+Home", "Ctrl+F3 Ctrl+F5 Ctrl+F6",
        ];
        assert_eq!(many, picked);
        // the user's own keys, then the row that edits them
        let (users, _) = parse_user_keys("Alt+F12 = wt");
        for ko in [false, true] {
            let rows = key_rows(&keys_text(if ko { KEYS_KO } else { KEYS_EN }, &users, ko));
            assert_eq!(runs(&rows[0][rows[0].len() - 2..]), [RowRun::User, RowRun::Edit]);
        }
    }

    // View > Total Commander keys: its rows first, none of them run, the rest as it was; off, nothing added.
    #[test]
    fn tc_rows_on_top() {
        assert_eq!(tc_text(KEYS_EN, false, false), KEYS_EN);
        for (base, ko, group) in [(KEYS_EN, false, TC_GROUP.0), (KEYS_KO, true, TC_GROUP.1)] {
            let (was, now) = (key_rows(base), key_rows(&tc_text(base, true, ko)));
            let (top, rest) = now[0].split_at(TC_ROWS.len());
            assert_eq!(top.iter().map(|r| r.keys.join(" ")).collect::<Vec<_>>(), ["F4", "F5", "F6", "F8", "Tab", "Ctrl+R"]);
            assert!(top.iter().all(|r| r.group == group && row_run(r) == RowRun::No));
            let runs = |rows: &[KeyRow]| rows.iter().map(|r| (r.keys.clone(), row_run(r))).collect::<Vec<_>>();
            assert_eq!(runs(rest), runs(&was[0]));
            assert_eq!(now[1].len(), was[1].len());
        }
    }

    // The View menu's settings as rows: every item but the ones left out on purpose, both languages one for one.
    #[test]
    fn view_setting_rows() {
        let [en, ko] = view_rows(|id| match id {
            ID_EXT => Some(true),
            ID_DIM_IDLE => Some(false),
            _ => None,
        });
        let skip = [ID_TREE, ID_FULL, ID_HIDDEN, ID_GATHER, ID_COLS, ID_GROUPBY, ID_VIEW_ALL, ID_NOTES, ID_WHATS, ID_KEYS, ID_HELP, ID_STAR];
        let mut want: Vec<usize> = VIEW_BUTTONS.iter().chain(&VIEW_TOP).chain(&VIEW_WIN).chain(&VIEW_END).map(|v| v.0).filter(|id| !skip.contains(id)).collect();
        want.push(ID_LANG);
        want.extend((0..TEXT_SIZES.len()).map(|k| ID_TEXT + k));
        want.sort();
        let ids = |rows: &[KeyRow]| rows.iter().map(|r| r.cmd).collect::<Vec<_>>();
        let mut got = ids(&en);
        got.sort();
        assert_eq!(got, want);
        assert_eq!(ids(&en), ids(&ko));
        for r in en.iter().chain(&ko) {
            assert_eq!(row_run(r), RowRun::Cmd(r.cmd));
            assert!(!r.keys[0].contains(['&', '\t']) && !r.desc.is_empty(), "{:?}", r.keys);
        }
        let at = |id: usize| en.iter().position(|r| r.cmd == id).unwrap();
        let name = |id: usize| (en[at(id)].keys[0].as_str(), ko[at(id)].keys[0].as_str());
        assert_eq!(name(ID_TB_LAYOUT as usize), ("Change layout…", "레이아웃 바꾸기…"));
        assert_eq!(name(ID_DBLUP), ("Double-click empty space: parent folder", "빈 곳 더블클릭: 위 폴더로"));
        assert_eq!(name(ID_HOTKEY), ("Bring Grids to front from anywhere", "어디서나 Grids 불러오기"));
        // what a switch is now, before its help; nothing on the rest
        assert!(en[at(ID_EXT)].desc.starts_with("On now · Names end") && ko[at(ID_EXT)].desc.starts_with("지금 켬 · "));
        assert!(en[at(ID_DIM_IDLE)].desc.starts_with("Off now · ") && ko[at(ID_DIM_IDLE)].desc.starts_with("지금 끔 · "));
        assert_eq!(Some(en[at(ID_ABOUT)].desc.as_str()), view_help(ID_ABOUT, false, false));
        // found on either language's list, by other names too
        for (id, words) in VIEW_WORDS {
            assert!(ids(&en).contains(&id) && words == words.to_lowercase(), "{words}");
        }
        let (mut all_en, mut all_ko) = (key_rows(KEYS_EN), key_rows(KEYS_KO));
        let first = all_en[1].len();
        assert_eq!(first, all_ko[1].len());
        all_en[1].extend(en.clone());
        all_ko[1].extend(ko.clone());
        let theme = ID_TB_THEME as usize;
        let finds = [
            ("확장자", ID_EXT), ("체크박스", ID_CHECKS), ("체크 박스", ID_CHECKS), ("checkbox", ID_CHECKS), ("확인란", ID_CHECKS),("다크모드", theme), ("다크 모드", theme), ("Dark mode", theme), ("startup", ID_AUTOSTART), ("시작 시 실행", ID_AUTOSTART), ("자동 실행", ID_AUTOSTART),
            ("흐리게", ID_DIM_IDLE), ("dim", ID_DIM_IDLE), ("이름 열", ID_FIT_NAME), ("열 너비", ID_FIT_NAME), ("name column", ID_FIT_NAME), ("column width", ID_FIT_NAME), ("compact", ID_COMPACT), ("촘촘한", ID_COMPACT), ("큰 버튼", ID_BIG), ("터치", ID_BIG), ("touch", ID_BIG), ("bigger", ID_BIG), ("tray", ID_TRAY), ("기본 탐색기", ID_DEFOPEN), ("language", ID_LANG), ("업데이트 확인", ID_UPDATES), ("tutorial", ID_PRACTICE), ("따라 하기", ID_PRACTICE),
            ("글자 크기", ID_TEXT + 2), ("글씨", ID_TEXT + 2), ("폰트", ID_TEXT + 2), ("확대", ID_TEXT + 2), ("text size", ID_TEXT + 2), ("font", ID_TEXT + 2), ("zoom", ID_TEXT + 2),
        ];
        for (q, id) in finds {
            let hit = keys_filter(q, &all_en, &all_ko);
            assert_eq!(hit, keys_filter(q, &all_ko, &all_en));
            assert!(hit[1].contains(&(first + at(id))), "{q:?}");
            // typed, then Enter, Enter: no keyboard row that can't run comes first
            assert!(![theme, ID_EXT, ID_DIM_IDLE, ID_COMPACT].contains(&id) || hit[0].is_empty(), "{q:?}");
        }
        // read out with the group's name, after the section's when they are all that was found
        let items = named_items([vec![], vec!["a".into(), "b".into()]], &[vec![], en[..2].to_vec()], ["K", "M"]);
        assert_eq!(items, ["M. View menu settings. a", "b"]);
    }

    // Typed with the Korean / English key the wrong way round
    #[test]
    fn find_in_other_keyboard_mode() {
        let (mut en, mut ko) = (key_rows(KEYS_EN), key_rows(KEYS_KO));
        let [send_en, send_ko] = send_rows();
        en[1].extend(send_en);
        ko[1].extend(send_ko);
        for (typed, meant) in [("ㅔㅁㄴㅅㄷ", "paste"), (" wndqhr ", "중복"), ("ekscnrzl", "단축키"), ("Qkfms", "빠른")] {
            assert_eq!(keys_filter(typed, &ko, &en).map(|s| s.len()), [0, 0], "{typed}");
            let (hit, words) = keys_search(typed, &ko, &en);
            assert_eq!((words.as_deref(), &hit), (Some(meant), &keys_filter(meant, &ko, &en)), "{typed}");
            assert!(hit.iter().any(|s| !s.is_empty()), "{typed}");
        }
        // the duplicate finder is lit, as for the word itself
        let (hit, words) = keys_search("wndqhr", &ko, &en);
        let at = keys_first(&words.unwrap(), &hit, &ko, &en) - hit[0].len();
        assert_eq!(row_run(&ko[1][hit[1][at]]), RowRun::Send(mnemonic(M_DUPES.0).unwrap()));
        // found as typed, or neither way: as before
        for q in ["", "copy", "복사", "ㅇㄱ ㅇㄹ", "zip", "qqq zzz"] {
            assert_eq!(keys_search(q, &ko, &en), (keys_filter(q, &ko, &en), None), "{q}");
        }
        assert_eq!([true, false].map(|ko| other_note("paste", ko)), ["한/영 바꿔 찾음: paste", "Showing results for 'paste'"]);
    }

    #[test]
    fn row_pick_menu() {
        let labels = |rows: &[Vec<KeyRow>; 2], key: &str| {
            let r = rows[0].iter().find(|r| r.keys[0] == key).unwrap();
            let RowRun::Keys(caps) = row_run(r) else { panic!("{key}") };
            pick_labels(&r.desc, &caps)
        };
        let (en, ko) = (key_rows(KEYS_EN), key_rows(KEYS_KO));
        assert_eq!(labels(&en, "Ctrl+T"), ["New tab\tCtrl+T", "close tab, with tabs on\tCtrl+W"]);
        assert_eq!(labels(&ko, "Ctrl+F3"), ["이름\tCtrl+F3", "수정한 날짜\tCtrl+F5", "크기순 정렬\tCtrl+F6"]);
        // the description doesn't split as the keys do: the keys alone
        assert_eq!(labels(&ko, "Ctrl+Alt+←"), ["Ctrl+Alt+←", "Ctrl+Alt+→", "Ctrl+Alt+↑", "Ctrl+Alt+↓"]);
        // why nothing happened: tabs off only for a key that needs them
        assert!(cant_run_note("Ctrl+T", false, false).contains("tabs are off") && cant_run_note("Ctrl+Enter", false, true).contains("탭이 꺼져"));
        assert!(!cant_run_note("Ctrl+T", true, false).contains("tabs are off") && !cant_run_note("Ctrl+V", false, false).contains("tabs are off"));
    }
}
