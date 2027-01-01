use crate::*;
use windows::Win32::UI::Controls::{LVIR_ICON, LVM_GETCOUNTPERPAGE, LVM_GETTOPINDEX, LVM_GETVIEW, LVM_ISGROUPVIEWENABLED, LV_VIEW_DETAILS};

// ---------- Ctrl+;: a letter or two on every file in view, typed to go to it ----------
// Vimium's link hints, Vim's EasyMotion: a file the eye is already on, in any pane, without typing its name. Only on
// lists that tell where their items are (SysListView32); Windows 11's newer one doesn't.

const LABEL_KEYS: &[u8; 26] = b"ASDFGHJKLQWERTYUIOPZXCVBNM"; // the home row first
const LABELS_MAX: usize = 26 * 26;

/// `n` labels (LABELS_MAX at most), the short ones first; none is the start of another, so a label is done once typed.
fn hint_labels(n: usize) -> Vec<String> {
    let n = n.min(LABELS_MAX);
    let key = |k: usize| LABEL_KEYS[k] as char;
    let one = if n <= 26 { n } else { (LABELS_MAX - n) / 25 }; // each letter kept to itself costs 25 labels
    let two = (one..26).flat_map(|a| (0..26).map(move |b| String::from_iter([key(a), key(b)])));
    (0..one).map(|k| key(k).to_string()).chain(two).take(n).collect()
}

#[derive(Debug, PartialEq)]
enum LabelHit {
    Miss, // no label goes on with that letter: nothing changes
    More,
    Item(usize),
}

/// A letter typed (None: Backspace) after `typed`. A label completed empties `typed`: with Shift the next one starts.
fn label_type(labels: &[String], typed: &mut String, key: Option<char>) -> LabelHit {
    let Some(c) = key else {
        typed.pop();
        return LabelHit::More;
    };
    typed.push(c);
    if let Some(k) = labels.iter().position(|l| l == typed) {
        typed.clear();
        return LabelHit::Item(k);
    }
    if labels.iter().any(|l| l.starts_with(typed.as_str())) {
        return LabelHit::More;
    }
    typed.pop();
    LabelHit::Miss
}

/// A label's place, `w` × `h` (no taller than its item): the top left of what shows of `item` in `clip`. None: too
/// little of it shows (a row half under the column titles).
fn label_rect(item: RECT, clip: RECT, w: i32, h: i32) -> Option<RECT> {
    let h = h.min(item.bottom - item.top);
    let (left, top) = (item.left.max(clip.left), item.top.max(clip.top));
    let r = RECT { left, top, right: left + w, bottom: top + h };
    (h > 0 && left < item.right && r.right <= clip.right && r.bottom <= clip.bottom.min(item.bottom)).then_some(r)
}

struct Mark {
    pane: usize,
    list: HWND,
    item: i32,
    name: String, // as it was on opening: another name there now is another file
    at: RECT,     // in main's client area, wide enough for two letters
    icon: Option<RECT>, // in the list, as it was on opening: elsewhere now, the list scrolled (a finger's pan is no click or wheel)
}

struct Labels {
    marks: Vec<Mark>, // one for one with labels
    labels: Vec<String>,
    typed: String,
    ctrl: bool, // the Ctrl that opened them is still down: a quick first letter is no Ctrl+D or Ctrl+X
}

thread_local! {
    static LABELS: RefCell<Option<Labels>> = const { RefCell::new(None) };
    static LABEL_WND: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static LABEL_IME: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) }; // the list whose input method is off
}

pub(crate) fn labels_on() -> bool {
    LABELS.with_borrow(Option::is_some)
}

fn label_note() -> &'static str {
    tr("Type a file's letters to go to it · hold Shift: pick several · Esc: close", "글자를 치면 그 파일로 · Shift 누른 채: 골라 담기 · Esc: 닫기")
}

// The input method off in list `to` while the labels are up (in Korean mode it would take the letters), and back on
// in the one it was off in. Null: only back on.
unsafe fn labels_ime(to: HWND) {
    use windows::Win32::UI::Input::Ime::{ImmAssociateContext, ImmAssociateContextEx, HIMC, IACE_DEFAULT};
    let was = LABEL_IME.replace(to);
    if !was.is_invalid() && IsWindow(Some(was)).as_bool() {
        _ = ImmAssociateContextEx(was, HIMC::default(), IACE_DEFAULT);
    }
    if !to.is_invalid() {
        _ = ImmAssociateContext(to, HIMC::default());
    }
}

// The labels gone, however they go. Cheap when there are none (called on every click).
pub(crate) unsafe fn labels_off() {
    if LABELS.take().is_none() {
        return;
    }
    _ = ShowWindow(LABEL_WND.get(), SW_HIDE);
    labels_ime(HWND::default());
    if app(|a| a.note.take_if(|n| n.0 == label_note()).is_some()) {
        update_status();
    }
}

// The items in view in every visible pane, the active pane's first, then the nearest to its focused one; and whether
// a pane was left out for its newer list. A list not in plain Details has to be asked item by item: over SEND_MAX it
// is left out.
unsafe fn label_marks(main: HWND, active: usize) -> (Vec<Mark>, bool) {
    let (dpi, font) = app(|a| (a.dpi, a.small_font));
    let panes: Vec<HWND> = app(|a| a.panes.iter().take(a.s.panes()).map(|p| p.as_ref().map_or(HWND::default(), |p| p.hwnd)).collect());
    let s = |v: i32| v * dpi / 96;
    let wide = cap_sizes(font, &["WW"])[0];
    let (mut marks, mut newer, mut from) = (Vec::new(), false, POINT::default());
    for (i, &h) in panes.iter().enumerate() {
        if h.is_invalid() || !IsWindowVisible(h).as_bool() || stale(i) {
            continue;
        }
        newer |= dui_list(i);
        let Some(fv) = view_of::<IFolderView2>(i) else { continue };
        let list = view_list(&fv);
        if list.is_invalid() {
            continue;
        }
        let ask = |msg: u32| SendMessageW(list, msg, None, None).0;
        let mut clip = RECT::default();
        _ = GetClientRect(list, &mut clip);
        let header = HWND(ask(LVM_GETHEADER) as _);
        if !header.is_invalid() && IsWindowVisible(header).as_bool() {
            let mut r = RECT::default();
            _ = GetClientRect(header, &mut r);
            clip.top = r.bottom;
        }
        let n = fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0).max(0);
        let grouped = ask(LVM_ISGROUPVIEWENABLED) != 0;
        let items: Vec<i32> = if !grouped && ask(LVM_GETVIEW) as u32 == LV_VIEW_DETAILS {
            let top = ask(LVM_GETTOPINDEX).max(0) as i32;
            (top..n.min(top + ask(LVM_GETCOUNTPERPAGE) as i32 + 1)).collect()
        } else if n as u32 > SEND_MAX {
            continue;
        } else if grouped {
            view_order(&fv, n) // without a collapsed group's
        } else {
            (0..n).collect()
        };
        let mut org = POINT::default();
        _ = ClientToScreen(list, &mut org);
        _ = ScreenToClient(main, &mut org);
        let focus = fv.GetFocusedItem().unwrap_or(-1);
        if i == active {
            from = POINT { x: org.x + clip.left, y: org.y + clip.top };
        }
        for item in items {
            let Some(r) = item_part(list, item as usize, LVIR_SELECTBOUNDS).and_then(|r| label_rect(r, clip, wide.cx + s(6), wide.cy + s(2))) else { continue };
            let Some(name) = name_at(&fv, item as usize) else { continue };
            let at = RECT { left: r.left + org.x, top: r.top + org.y, right: r.right + org.x, bottom: r.bottom + org.y };
            if i == active && item == focus {
                from = POINT { x: at.left, y: at.top };
            }
            marks.push(Mark { pane: i, list, item, name, at, icon: item_part(list, item as usize, LVIR_ICON) });
        }
    }
    let far = |r: &RECT| [r.left - from.x, r.top - from.y].map(|d| i64::from(d).pow(2)).iter().sum::<i64>();
    marks.sort_by_key(|m| (m.pane != active, far(&m.at)));
    marks.truncate(LABELS_MAX);
    (marks, newer)
}

pub(crate) unsafe fn open_labels(active: usize) {
    labels_off();
    let (marks, newer) = label_marks(app(|a| a.main), active);
    if marks.is_empty() {
        let why = if newer {
            tr("Ctrl+;: Windows 11's newer file list can't show letters on files", "Ctrl+;: Windows 11의 새 파일 목록에는 글자표를 띄울 수 없음")
        } else {
            tr("Ctrl+;: no files in view to put letters on (icon views: up to 10,000 items)", "Ctrl+;: 글자표를 붙일 파일이 화면에 없음 (아이콘 보기는 1만 개까지)")
        };
        return warn(why.into());
    }
    let labels = hint_labels(marks.len());
    LABELS.set(Some(Labels { marks, labels, typed: String::new(), ctrl: GetKeyState(VK_CONTROL.0 as i32) < 0 }));
    if !draw_labels() {
        return labels_off();
    }
    labels_ime(GetFocus());
    set_note(label_note().into());
}

// The labels that go on from what is typed, in the theme's text and list colours turned round: seen on any icon.
unsafe fn draw_labels() -> bool {
    let (main, dpi, font) = app(|a| (a.main, a.dpi, a.small_font));
    let shown: Vec<(RECT, String)> = LABELS.with_borrow(|l| {
        let Some(l) = l else { return Vec::new() };
        l.marks.iter().zip(&l.labels).filter(|(_, t)| t.starts_with(&l.typed)).map(|(m, t)| (m.at, t.clone())).collect()
    });
    let texts: Vec<&str> = shown.iter().map(|c| c.1.as_str()).collect();
    let sizes = cap_sizes(font, &texts);
    let caps: Vec<(RECT, &str)> = shown.iter().zip(sizes).map(|((r, t), sz)| (RECT { right: r.left + sz.cx + 6 * dpi / 96, ..*r }, t.as_str())).collect();
    let p = pal();
    paint_caps(main, &LABEL_WND, font, &caps, [p.text, p.card, p.card])
}

// Label k typed: that item alone selected and focused, its pane active. `keep` (Shift): only its own selection flips
// and the labels stay. Nothing when another item is there now, or it is no longer where its label is.
unsafe fn label_pick(k: usize, keep: bool) {
    let Some((pane, list, item, name, icon)) = LABELS.with_borrow(|l| l.as_ref()?.marks.get(k).map(|m| (m.pane, m.list, m.item, m.name.clone(), m.icon))) else { return };
    let fv = view_of::<IFolderView2>(pane)
        .filter(|fv| view_list(fv) == list && name_at(fv, item as usize).as_ref() == Some(&name) && item_part(list, item as usize, LVIR_ICON) == icon);
    let Some((fv, on)) = fv.and_then(|fv| is_selected(&fv, item).map(|on| (fv, on))) else {
        labels_off();
        return warn(tr("The list changed · press Ctrl+; again", "목록이 바뀜 · Ctrl+;를 다시 누르세요").into());
    };
    if !keep {
        labels_off();
    }
    let before = app(|a| a.s.active);
    set_active_keep(pane, true);
    focus_view(pane);
    if fv.SelectItem(item, if keep { ins_flags(on, false).0 } else { move_flags(None) }).is_err() {
        _ = MessageBeep(MB_ICONWARNING);
    }
    if labels_on() {
        labels_ime(GetFocus());
        draw_labels();
    }
    pane_said(before, false);
}

// The key of a key message; one an input method took (VK_PROCESSKEY) by its place.
pub(crate) unsafe fn typed_key(m: &MSG) -> VIRTUAL_KEY {
    match VIRTUAL_KEY(m.wParam.0 as u16) {
        VK_PROCESSKEY => VIRTUAL_KEY(MapVirtualKeyW((m.lParam.0 >> 16) as u32 & 0xFF, MAPVK_VSC_TO_VK) as u16),
        k => k,
    }
}

// pre_translate's look at a key while the labels are up. Letters, Backspace, Esc and Ctrl+; are theirs; Ctrl, Shift
// and Alt and every release go on as ever; any other key closes them and does what it always does. True: swallowed.
pub(crate) unsafe fn labels_input(m: &MSG) -> bool {
    let Some(opening) = LABELS.with_borrow(|l| l.as_ref().map(|l| l.ctrl)) else { return false };
    let vk = typed_key(m);
    match m.message {
        WM_KEYDOWN | WM_SYSKEYDOWN if !matches!(vk, VK_CONTROL | VK_SHIFT | VK_MENU) => {}
        WM_KEYUP | WM_SYSKEYUP if vk == VK_CONTROL => {
            LABELS.with_borrow_mut(|l| l.iter_mut().for_each(|l| l.ctrl = false));
            return false;
        }
        _ => return false,
    }
    if m.hwnd != LABEL_IME.get() {
        if !list_class(m.hwnd) {
            labels_off();
            return false;
        }
        labels_ime(m.hwnd);
    }
    let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
    let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
    let letter = (VK_A.0..=VK_Z.0).contains(&vk.0).then_some(vk.0 as u8 as char);
    let close = (vk == VK_ESCAPE && !ctrl && !alt) || (vk == VK_OEM_1 && ctrl && !shift && !alt);
    let types = (letter.is_some() || vk == VK_BACK) && !alt && (!ctrl || opening);
    if !close && !types {
        labels_off();
        return false;
    }
    if m.lParam.0 & (1 << 30) != 0 {
        return true; // held, it counts once
    }
    // held on after the labels close, it never reaches the list (its type-to-find, or Esc's)
    app(|a| a.held = Some(vk.0));
    if close {
        labels_off();
        return true;
    }
    match LABELS.with_borrow_mut(|l| l.as_mut().map_or(LabelHit::Miss, |l| label_type(&l.labels, &mut l.typed, letter))) {
        LabelHit::Miss => {}
        LabelHit::More => _ = draw_labels(),
        LabelHit::Item(k) => label_pick(k, shift),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    // As many as asked up to 676, no two alike, none the start of another, the short ones first.
    #[test]
    fn labels_never_overlap() {
        for (n, ones) in [(0, 0), (1, 1), (26, 26), (27, 25), (100, 23), (320, 14), (676, 0), (700, 0)] {
            let l = hint_labels(n);
            assert_eq!((l.len(), l.iter().filter(|t| t.len() == 1).count()), (n.min(676), ones), "{n}");
            assert!(l.windows(2).all(|w| w[0].len() <= w[1].len()), "{n}");
            for (i, a) in l.iter().enumerate() {
                assert!((1..=2).contains(&a.len()) && a.bytes().all(|b| b.is_ascii_uppercase()), "{a}");
                assert!(!l.iter().enumerate().any(|(j, b)| i != j && b.starts_with(a.as_str())), "{n}: {a}");
            }
        }
        assert_eq!(hint_labels(3), ["A", "S", "D"]);
    }

    // Done, waiting, ignored, Backspace; once one is done the next starts afresh (Shift keeps the labels up).
    #[test]
    fn labels_typed() {
        let l = hint_labels(27);
        assert_eq!(l[25..], ["MA", "MS"]);
        let mut t = String::new();
        assert_eq!((label_type(&l, &mut t, Some('A')), t.as_str()), (LabelHit::Item(0), ""));
        assert_eq!((label_type(&l, &mut t, Some('M')), t.as_str()), (LabelHit::More, "M"));
        assert_eq!((label_type(&l, &mut t, Some('Z')), t.as_str()), (LabelHit::Miss, "M"));
        assert_eq!((label_type(&l, &mut t, None), t.as_str()), (LabelHit::More, ""));
        assert_eq!((label_type(&l, &mut t, None), t.as_str()), (LabelHit::More, "")); // nothing left to take back
        label_type(&l, &mut t, Some('M'));
        assert_eq!((label_type(&l, &mut t, Some('S')), t.as_str()), (LabelHit::Item(26), ""));
        assert_eq!(label_type(&l, &mut t, Some('S')), LabelHit::Item(1));
        assert_eq!((label_type(&l[..1], &mut t, Some('Q')), t.as_str()), (LabelHit::Miss, ""));
    }

    // A label stays inside its list: none on a row half under the titles or past an edge; on a big icon it moves in.
    #[test]
    fn labels_in_view() {
        let r = |left, top, right, bottom| RECT { left, top, right, bottom };
        let clip = r(0, 24, 300, 200);
        assert_eq!(label_rect(r(4, 24, 150, 45), clip, 24, 18), Some(r(4, 24, 28, 42)));
        assert_eq!(label_rect(r(4, 24, 150, 40), clip, 24, 18), Some(r(4, 24, 28, 40))); // no taller than its row
        assert_eq!(label_rect(r(4, 14, 150, 35), clip, 24, 18), None);
        assert_eq!(label_rect(r(4, 190, 150, 211), clip, 24, 18), None);
        assert_eq!(label_rect(r(4, -40, 100, 80), clip, 24, 18), Some(r(4, 24, 28, 42)));
        assert_eq!(label_rect(r(-50, 24, 90, 45), clip, 24, 18), Some(r(0, 24, 24, 42))); // scrolled sideways
        assert_eq!(label_rect(r(290, 24, 400, 45), clip, 24, 18), None);
        assert_eq!(label_rect(r(-90, 24, -5, 45), clip, 24, 18), None);
    }
}
