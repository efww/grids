use crate::*;
use std::collections::HashMap;
use std::io::Read;
use std::os::windows::fs::MetadataExt;

// ---------- ⇄ menu: unblock files downloaded from the internet ----------
// A file from a browser, a mail or a chat app (and anything taken out of such a ZIP) carries a hidden
// "<file>:Zone.Identifier" stream: Office opens it in Protected View, a .chm shows blank pages, PowerShell won't run
// the script, the preview pane won't show it. Explorer clears it one file at a time (Properties, Unblock; the box
// isn't there with several files selected). This clears it for the selected files and everything in the selected
// folders, after one question (Cancel by default), leaving the date modified and the read-only flag as they were.
// Like PowerShell's Unblock-File, NirSoft's AlternateStreamView, Directory Opus' Zone.Identifier removal.

// ⇄ menu command (1164–1166 are ID_TOUCH's, 1167 / 1168 the view menu's, 1170 a timer)
pub(crate) const ID_UNBLOCK: usize = 1169;
const ZONE: &str = ":Zone.Identifier";
const UNBLOCK_MAX: usize = SEND_MAX as usize; // files and folders looked at, at most
const ZONE_READ_MAX: u64 = 4096; // a stream is a few lines; more than this isn't read
const HOSTS_SHOWN: usize = 3;

// a run is under way: a second press only beeps
static UNBLOCKING: AtomicBool = AtomicBool::new(false);

struct UnblockingDone;
impl Drop for UnblockingDone {
    fn drop(&mut self) {
        UNBLOCKING.store(false, Ordering::SeqCst);
    }
}

// What a Zone.Identifier stream says: its zone (0 this PC, 1 intranet, 2 trusted, 3 internet, 4 restricted) and
// the web site it came from, the host name alone (a URL's path or query may hold a sign-in token).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct ZoneInfo {
    pub(crate) zone: Option<u32>,
    pub(crate) host: Option<String>,
}

// The host of an http(s) URL, lower case, only letters, digits and . - _ [ ] : (no control or direction marks), at
// most 64 characters. about:internet, file paths (a ZIP the file came out of) and the like: None.
pub(crate) fn web_host(url: &str) -> Option<String> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    let rest = ["https://", "http://"].iter().find(|p| lower.starts_with(*p)).map(|p| &url[p.len()..])?;
    let auth = rest.split(['/', '?', '#', '\\']).next()?;
    let auth = auth.rsplit('@').next()?; // user:password@ goes
    let host = match auth.strip_prefix('[') {
        Some(v6) => format!("[{}]", v6.split(']').next()?),
        None => auth.split(':').next()?.to_string(),
    };
    let host: String = host.chars().filter(|c| c.is_alphanumeric() || ".-_[]:".contains(*c)).take(64).collect::<String>().to_lowercase();
    (!host.is_empty() && host != "[]").then_some(host)
}

// Reads a stream's text: UTF-8 with or without a BOM, UTF-16 with one, CRLF or LF, damaged bytes replaced.
pub(crate) fn zone_info(b: &[u8]) -> ZoneInfo {
    let text = match b.strip_prefix(&[0xFF, 0xFE]) {
        Some(w) => String::from_utf16_lossy(&w.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        None => String::from_utf8_lossy(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b)).into_owned(),
    };
    let (mut z, mut host, mut referrer) = (ZoneInfo::default(), None, None);
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        if k.eq_ignore_ascii_case("ZoneId") {
            z.zone = v.parse().ok();
        } else if k.eq_ignore_ascii_case("HostUrl") {
            host = web_host(v);
        } else if k.eq_ignore_ascii_case("ReferrerUrl") {
            referrer = web_host(v);
        }
    }
    z.host = host.or(referrer);
    z
}

// The stream's path, made in this one place: never a path without the ":Zone.Identifier" tail, which DeleteFileW
// would take as the file itself. None for an empty path, a drive or a name that already holds a ':' (a stream).
pub(crate) fn zone_stream(path: &str) -> Option<String> {
    let p = path.trim_end_matches('\\');
    let name = p.rsplit('\\').next().unwrap_or(p);
    if p.is_empty() || name.is_empty() || name.contains(':') || !p.contains('\\') {
        return None;
    }
    let s = long_path(&format!("{p}{ZONE}"));
    (s.ends_with(ZONE) && s.len() > ZONE.len() + 2).then_some(s)
}

// Programs, scripts, shortcuts, disk images and macro documents: the ones the warning matters most for.
pub(crate) fn risky(path: &str) -> bool {
    const EXT: [&str; 36] = [
        "exe", "msi", "msix", "msixbundle", "appx", "appxbundle", "msp", "bat", "cmd", "com", "scr", "pif", "cpl", "ps1", "psm1", "vbs", "vbe", "js",
        "jse", "wsf", "wsh", "hta", "lnk", "url", "reg", "jar", "chm", "iso", "img", "vhd", "vhdx", "docm", "xlsm", "pptm", "dotm", "xlam",
    ];
    let name = path.rsplit('\\').next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(_, x)| EXT.iter().any(|e| e.eq_ignore_ascii_case(x)))
}

// "No such stream" and "no streams here at all": a FAT32 / exFAT USB stick or a share says invalid name (123),
// not supported (50), invalid parameter (87) or invalid function (1). None of these is a failure.
fn no_stream(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::NotFound || matches!(e.raw_os_error(), Some(1 | 2 | 3 | 50 | 87 | 123))
}

// The stream's first bytes; Ok(None): the file has none.
pub(crate) fn read_zone(path: &str) -> std::io::Result<Option<Vec<u8>>> {
    let Some(s) = zone_stream(path) else { return Ok(None) };
    let mut b = Vec::new();
    match std::fs::File::open(&s).and_then(|f| f.take(ZONE_READ_MAX).read_to_end(&mut b)) {
        Ok(_) => Ok(Some(b)),
        Err(e) if no_stream(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

// The stream deleted, only it; Ok(false): it wasn't there (any more).
unsafe fn delete_zone(path: &str) -> std::io::Result<bool> {
    let Some(s) = zone_stream(path) else { return Ok(false) };
    if !s.ends_with(ZONE) {
        return Ok(false); // never the file itself
    }
    match windows::Win32::Storage::FileSystem::DeleteFileW(&HSTRING::from(s)) {
        Ok(()) => Ok(true),
        Err(e) => {
            let e = std::io::Error::from_raw_os_error((e.code().0 as u32 & 0xFFFF) as i32);
            if no_stream(&e) { Ok(false) } else { Err(e) }
        }
    }
}

// One file unblocked: the read-only flag lifted for the delete and put back whatever happened, the date modified put
// back if deleting the stream moved it. Ok(false): no mark (any more).
pub(crate) unsafe fn unblock_file(path: &str) -> std::io::Result<bool> {
    let m = std::fs::metadata(path)?;
    if m.is_dir() {
        return Ok(false);
    }
    let was = m.last_write_time();
    let mut perm = m.permissions();
    let ro = perm.readonly();
    if ro {
        perm.set_readonly(false);
        std::fs::set_permissions(path, perm.clone())?;
    }
    let gone = delete_zone(path);
    let date = match gone {
        Ok(true) if read_date(path).ok() != Some(was) => write_date(path, was).map(|_| ()),
        _ => Ok(()),
    };
    // always, even when the delete or the date failed
    perm.set_readonly(ro);
    let back = if ro { std::fs::set_permissions(path, perm) } else { Ok(()) };
    let had = gone?;
    date?;
    back?;
    Ok(had)
}

// An item to look at: a folder is gone into unless it is a link (junction, symbolic link: followed nowhere).
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) path: String,
    pub(crate) attr: u32,
    pub(crate) link: bool,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct UnblockCount {
    pub(crate) files: Vec<String>, // files to look at for the stream
    pub(crate) done: usize,
    pub(crate) clean: usize,   // no mark: left as they were
    pub(crate) online: usize,  // online-only cloud files: never opened
    pub(crate) links: usize,   // junctions and symbolic links: not followed
    pub(crate) unread: usize,  // folders that couldn't be read
    pub(crate) partial: bool,  // stopped at UNBLOCK_MAX items
    pub(crate) failed: usize,
    pub(crate) first_failed: String,
    pub(crate) why: String, // the first failure's reason
}

impl UnblockCount {
    fn fail(&mut self, path: &str, e: &std::io::Error, ko: bool) {
        if self.failed == 0 {
            self.first_failed = mid_cut(path.trim_end_matches('\\').rsplit('\\').next().unwrap_or(path), 40);
            let known = match e.raw_os_error() {
                Some(5) => Some(("access denied", "권한 없음")),
                Some(32 | 33) => Some(("in use", "다른 프로그램이 쓰는 중")),
                Some(19) => Some(("write-protected drive", "쓰기 금지 드라이브")),
                _ => None,
            };
            self.why = match (known, e.raw_os_error()) {
                (Some((en, kr)), _) => if ko { kr } else { en }.to_string(),
                (None, Some(n)) => if ko { format!("오류 {n}") } else { format!("error {n}") },
                (None, None) => e.kind().to_string(),
            };
        }
        self.failed += 1;
    }
}

// The selected items and everything in the selected folders, depth first, up to `cap` items looked at; `list` reads a
// folder (None: couldn't). Links aren't gone into, online-only files are left out.
pub(crate) fn walk(tops: Vec<Entry>, cap: usize, mut list: impl FnMut(&str) -> Option<Vec<Entry>>, c: &mut UnblockCount) {
    let mut stack: Vec<Entry> = tops.into_iter().rev().collect();
    let mut seen = 0;
    while let Some(e) = stack.pop() {
        if seen >= cap {
            c.partial = true;
            break;
        }
        seen += 1;
        if e.link {
            c.links += 1;
        } else if e.attr & 0x10 != 0 {
            match list(&e.path) {
                Some(kids) => stack.extend(kids.into_iter().rev()),
                None => c.unread += 1,
            }
        } else if cloud_only(e.attr) {
            c.online += 1;
        } else {
            c.files.push(e.path);
        }
    }
}

// A folder's items as its listing has them (the files aren't opened: an online-only one stays online).
// None: it can't be read, or not to its end.
fn list_dir(dir: &str) -> Option<Vec<Entry>> {
    let rd = std::fs::read_dir(dir).ok()?;
    let base = dir.trim_end_matches('\\');
    let mut cut = false;
    let kids = until_err(rd, &mut cut)
        .take(UNBLOCK_MAX + 1)
        .filter_map(|d| {
            let m = d.metadata().ok()?;
            Some(Entry { path: format!("{base}\\{}", d.file_name().to_string_lossy()), attr: m.file_attributes(), link: d.file_type().ok()?.is_symlink() })
        })
        .collect();
    (!cut).then_some(kids)
}

// Where the files came from: up to three web sites by how many files each, "and N more", then the unknown ones.
pub(crate) fn from_text(ko: bool, hosts: &[(String, usize)], unknown: usize) -> String {
    let names: Vec<&str> = hosts.iter().take(HOSTS_SHOWN).map(|h| h.0.as_str()).collect();
    let more = hosts.len().saturating_sub(HOSTS_SHOWN);
    let mut t = match (names.is_empty(), ko) {
        (true, true) => "받은 곳: 알 수 없음".to_string(),
        (true, false) => "From: unknown".to_string(),
        (false, true) => format!("받은 곳: {}", names.join(", ")),
        (false, false) => format!("From: {}", names.join(", ")),
    };
    if more > 0 {
        t.push_str(&if ko { format!(" 외 {more}곳") } else { format!(" and {more} more") });
    }
    if unknown > 0 && !names.is_empty() {
        t.push_str(&if ko { format!(" · 출처 모름 {unknown}개") } else { format!(" · {unknown} from an unknown source") });
    }
    t
}

// The one question. `risky`: programs, scripts and the like; `restricted`: from the Restricted sites zone.
pub(crate) fn unblock_ask_text(ko: bool, n: usize, from: &str, risky: usize, restricted: usize, c: &UnblockCount) -> String {
    let mut t = match ko {
        true => format!("인터넷에서 받은 파일 {n}개의 차단을 풀까요?\n{from}"),
        false => format!("Unblock {n} {} downloaded from the internet?\n{from}", if n == 1 { "file" } else { "files" }),
    };
    let lines = [
        (risky, "{n} of them are programs, scripts or macro documents (.exe, .ps1, .docm …): unblock only what you trust.", "이 가운데 {n}개는 프로그램·스크립트·매크로 문서(.exe, .ps1, .docm …)입니다. 믿을 수 있는 곳에서 받은 것만 푸세요."),
        (restricted, "{n} came from the Restricted sites zone.", "제한된 사이트 영역에서 받은 파일이 {n}개 있습니다."),
        (c.online, "{n} online-only cloud file(s) aren't downloaded for this and stay.", "클라우드 온라인 전용 파일 {n}개는 내려받지 않고 그대로 둡니다."),
        (c.links, "{n} junction(s) or symbolic link(s) aren't followed.", "정션·심볼릭 링크 {n}개는 따라가지 않습니다."),
        (usize::from(c.partial), "Only the first 10,000 items were looked at.", "항목이 많아 처음 10,000개까지만 살폈습니다."),
    ];
    for (i, (k, en, kr)) in lines.into_iter().filter(|l| l.0 > 0).enumerate() {
        t.push_str(if i == 0 { "\n\n" } else { "\n" });
        t.push_str(&if ko { kr } else { en }.replace("{n}", &k.to_string()));
    }
    t.push_str(match ko {
        true => "\n\n그 뒤로는 Office 제한된 보기나 열기 경고 없이 열립니다. 수정한 날짜는 그대로이고, Ctrl+Z로 되돌릴 수 없습니다.",
        false => "\n\nThey then open without Office's Protected View or the open file warning. The date modified stays; Ctrl+Z can't undo this.",
    });
    t
}

// The status line once it is over.
pub(crate) fn unblock_done_text(ko: bool, c: &UnblockCount) -> String {
    let mut t = match (ko, c.done, c.failed) {
        (true, 0, 0) => format!("인터넷에서 받은 표시가 있는 파일이 없습니다 (살핀 파일 {}개)", c.clean),
        (false, 0, 0) => format!("No file carries the downloaded-from-the-internet mark ({} looked at)", c.clean),
        (true, 0, _) => "차단을 푼 파일 없음".to_string(),
        (false, 0, _) => "No file unblocked".to_string(),
        (true, n, _) => format!("파일 {n}개의 차단을 풀었습니다"),
        (false, n, _) => format!("Unblocked {n} {}", if n == 1 { "file" } else { "files" }),
    };
    if c.done > 0 && c.clean > 0 {
        let k = c.clean;
        t.push_str(&if ko { format!(" (표시 없던 {k}개는 그대로)") } else { format!(" ({k} without the mark left as they were)") });
    }
    let parts = [
        (c.online, "{n} online-only, skipped", "온라인 전용 {n}개 건너뜀"),
        (c.links, "{n} links not followed", "링크 {n}개 따라가지 않음"),
        (c.unread, "{n} folder(s) unreadable", "읽지 못한 폴더 {n}개"),
        (usize::from(c.partial), "only the first 10,000 items looked at", "처음 10,000개까지만 살핌"),
    ];
    for (n, en, k) in parts.into_iter().filter(|p| p.0 > 0) {
        t.push_str(" · ");
        t.push_str(&if ko { k } else { en }.replace("{n}", &n.to_string()));
    }
    if c.failed > 0 {
        let (f, why) = (&c.first_failed, &c.why);
        t.push_str(&if ko { format!(" · 실패 {}개: {why} ({f})", c.failed) } else { format!(" · {} failed: {why} ({f})", c.failed) });
    }
    t
}

// An administrator hid the Unblock box of the Properties window (Attachment Manager policy
// HideZoneInfoOnProperties = 1): the menu item stays grey, so Grids is no way around it.
pub(crate) unsafe fn zone_policy_hidden() -> bool {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Policies\\Attachments");
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER].into_iter().any(|root| {
        let (mut v, mut n) = (0u32, 4u32);
        RegGetValueW(root, key, w!("HideZoneInfoOnProperties"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as _), Some(&mut n)).is_ok() && v == 1
    })
}

// The menu entry: live for files or folders all in one file system folder (org_ok with folders allowed).
pub(crate) unsafe fn unblock_menu(menu: HMENU, picked: &std::result::Result<Vec<String>, Pick>, here: &str) {
    let ok = org_ok(picked, true, here) && !zone_policy_hidden();
    let flags = if ok { MF_STRING } else { MF_STRING | MF_GRAYED };
    _ = AppendMenuW(menu, flags, ID_UNBLOCK, &HSTRING::from(tr2(M_UNBLOCK)));
}

// Picked from the ⇄ menu: the selection it counted, checked again; the files are looked at on a worker thread.
pub(crate) unsafe fn unblock_pick(src: usize, picked: std::result::Result<Vec<String>, Pick>) {
    let here = app(|a| a.s.paths[src].clone());
    if !org_ok(&picked, true, &here) || zone_policy_hidden() || UNBLOCKING.swap(true, Ordering::SeqCst) {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    let done = UnblockingDone; // released when the worker ends, or right away if it can't start
    set_note(tr("Looking for files downloaded from the internet…", "인터넷에서 받은 파일 찾는 중…").to_string());
    let ko = KO.load(Ordering::Relaxed);
    let busy = Busy::new();
    let items = picked.unwrap_or_default();
    let dir = common_parent(&items).unwrap_or(here);
    let job = std::thread::Builder::new().spawn(move || {
        let _busy = busy;
        let _done = done;
        if let Some(c) = unblock_work(&items, ko) {
            let bad = c.failed > 0 || c.unread > 0;
            if bad {
                _ = MessageBeep(MB_ICONWARNING);
            }
            save_note(unblock_done_text(ko, &c), bad);
            if c.done > 0 {
                let wide = HSTRING::from(dir.as_str());
                SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_PATHW, Some(wide.as_ptr() as _), None);
            }
        }
    });
    match job {
        Ok(job) => keep_job(job),
        Err(_) => _ = MessageBeep(MB_ICONWARNING),
    }
}

fn progress(looking: bool, k: usize, n: usize, shown: &mut Instant) {
    // the status line at most once a second: each new note is read out by screen readers
    if k > 0 && shown.elapsed() >= Duration::from_secs(1) {
        let what = if looking { tr("Looking for files downloaded from the internet…", "인터넷에서 받은 파일 찾는 중…") } else { tr("Unblocking…", "차단 푸는 중…") };
        save_note(format!("{what} {k}/{n}"), false);
        *shown = Instant::now();
    }
}

// Worker thread: the files with a mark, one question, then the marks. None: cancelled.
unsafe fn unblock_work(items: &[String], ko: bool) -> Option<UnblockCount> {
    let mut c = UnblockCount::default();
    let mut tops = Vec::new();
    for p in items {
        match std::fs::symlink_metadata(p) {
            // its own handle: 0x4_0000 is FILE_ATTRIBUTE_EA here, not RECALL_ON_OPEN as in a listing (held_cloud_only)
            Ok(m) => tops.push(Entry { path: p.clone(), attr: m.file_attributes() & !0x4_0000, link: m.file_type().is_symlink() }),
            Err(e) => c.fail(p, &e, ko), // gone since the menu
        }
    }
    walk(tops, UNBLOCK_MAX, list_dir, &mut c);
    let files = std::mem::take(&mut c.files);
    let mut plan: Vec<&String> = Vec::new();
    let (mut hosts, mut unknown, mut risky_n, mut restricted) = (HashMap::<String, usize>::new(), 0, 0, 0);
    let mut shown = Instant::now();
    for (k, f) in files.iter().enumerate() {
        progress(true, k, files.len(), &mut shown);
        match read_zone(f) {
            Ok(None) => c.clean += 1,
            Ok(Some(b)) => {
                let z = zone_info(&b);
                match z.host {
                    Some(h) => *hosts.entry(h).or_default() += 1,
                    None => unknown += 1,
                }
                risky_n += usize::from(risky(f));
                restricted += usize::from(z.zone == Some(4));
                plan.push(f);
            }
            Err(e) => c.fail(f, &e, ko),
        }
    }
    if plan.is_empty() {
        return Some(c);
    }
    let mut hosts: Vec<(String, usize)> = hosts.into_iter().collect();
    hosts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let ask = unblock_ask_text(ko, plan.len(), &from_text(ko, &hosts, unknown), risky_n, restricted, &c);
    if !ask_do(None, "Grids", &ask, tr("&Yes, unblock", "차단 풀기(&Y)"), tr2(NO_CANCEL), true, false) {
        return None;
    }
    let mut shown = Instant::now();
    for (k, f) in plan.iter().enumerate() {
        progress(false, k, plan.len(), &mut shown);
        // the question may have stood a while: still a file on this PC
        match std::fs::metadata(f) {
            Ok(m) if held_cloud_only(m.file_attributes()) => c.online += 1,
            Ok(_) => match unblock_file(f) {
                Ok(true) => c.done += 1,
                Ok(false) => c.clean += 1,
                Err(e) => c.fail(f, &e, ko),
            },
            Err(e) => c.fail(f, &e, ko),
        }
    }
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unblock_ids() {
        assert!(is_shell_pick(ID_UNBLOCK) && open_in_pick(ID_UNBLOCK) == OpenPick::Shell);
        // nothing else of the ⇄ menu on this number, below the main timers'
        assert!(!is_org_pick(ID_UNBLOCK) && !is_photo_pick(ID_UNBLOCK) && !is_touch_pick(ID_UNBLOCK));
        assert!(ID_UNBLOCK >= ID_TOUCH + TOUCH_ITEMS && ID_UNBLOCK < 1170);
    }

    #[test]
    fn unblock_zone_info() {
        for z in 0..=4u32 {
            let s = format!("[ZoneTransfer]\r\nZoneId={z}\r\nHostUrl=https://dl.example.com/a.zip\r\n");
            assert_eq!(zone_info(s.as_bytes()), ZoneInfo { zone: Some(z), host: Some("dl.example.com".into()) });
        }
        // LF only, no HostUrl, a ZIP taken apart: the referrer is a local path
        assert_eq!(zone_info(b"[ZoneTransfer]\nZoneId=3\nReferrerUrl=C:\\Users\\a\\Downloads\\x.zip\n"), ZoneInfo { zone: Some(3), host: None });
        // a BOM, a referrer page, a token in the query, a user name and a port
        let s = "\u{FEFF}[ZoneTransfer]\nZoneId=3\nReferrerUrl=https://www.example.org/page\nHostUrl=HTTPS://user:pw@CDN.Example.com:8443/f?token=secret\n";
        assert_eq!(zone_info(s.as_bytes()), ZoneInfo { zone: Some(3), host: Some("cdn.example.com".into()) });
        // about:internet: the referrer's web site if any, else unknown
        assert_eq!(zone_info(b"ZoneId=3\nHostUrl=about:internet\nReferrerUrl=http://mail.example.net/inbox?id=7\n").host.as_deref(), Some("mail.example.net"));
        assert_eq!(zone_info(b"ZoneId=3\nHostUrl=about:internet\n").host, None);
        // UTF-16 with a BOM
        let w: Vec<u8> = [0xFFu8, 0xFE].into_iter().chain("ZoneId=4\r\nHostUrl=http://a.test/\r\n".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
        assert_eq!(zone_info(&w), ZoneInfo { zone: Some(4), host: Some("a.test".into()) });
        // damaged text: no panic, nothing made up
        assert_eq!(zone_info(&[0xC3, 0x28, b'Z', b'=', 0xFF, b'\n']), ZoneInfo::default());
        assert_eq!(zone_info(b"ZoneId=three\nHostUrl=https://\n"), ZoneInfo::default());
        // control and direction marks never reach the question
        assert_eq!(web_host("https://ev\u{202E}il\u{7}.com/x").as_deref(), Some("evil.com"));
        assert_eq!(web_host(&format!("https://{}/", "a".repeat(300))).map(|h| h.len()), Some(64));
    }

    #[test]
    fn unblock_question() {
        let hosts: Vec<(String, usize)> = ["example.com", "b.test", "c.test", "d.test", "e.test"].iter().map(|h| (h.to_string(), 1)).collect();
        assert_eq!(from_text(true, &hosts, 2), "받은 곳: example.com, b.test, c.test 외 2곳 · 출처 모름 2개");
        assert_eq!(from_text(false, &hosts, 0), "From: example.com, b.test, c.test and 2 more");
        assert_eq!(from_text(false, &hosts[..3], 0), "From: example.com, b.test, c.test");
        assert_eq!(from_text(true, &[], 4), "받은 곳: 알 수 없음");
        let c = UnblockCount { online: 2, partial: true, ..Default::default() };
        let ko = unblock_ask_text(true, 12, &from_text(true, &hosts[..1], 0), 3, 0, &c);
        assert!(ko.starts_with("인터넷에서 받은 파일 12개의 차단을 풀까요?\n받은 곳: example.com\n\n이 가운데 3개는 프로그램"), "{ko}");
        assert!(ko.contains("\n클라우드 온라인 전용 파일 2개는") && ko.contains("처음 10,000개까지만") && ko.ends_with("Ctrl+Z로 되돌릴 수 없습니다."));
        let en = unblock_ask_text(false, 1, "From: unknown", 0, 1, &UnblockCount::default());
        assert!(en.starts_with("Unblock 1 file downloaded from the internet?\nFrom: unknown\n\n1 came from the Restricted sites zone.\n\n"), "{en}");
        assert!(en.ends_with("Ctrl+Z can't undo this.") && !en.contains("programs"));
        assert!(risky(r"C:\d\Setup.EXE") && risky(r"C:\d\a.b.ps1") && risky(r"C:\d\m.docm") && !risky(r"C:\d\report.pdf") && !risky(r"C:\exe\noext"));
    }

    #[test]
    fn unblock_done_texts() {
        let c = UnblockCount { done: 12, clean: 30, failed: 1, first_failed: "a.docx".into(), why: "다른 프로그램이 쓰는 중".into(), ..Default::default() };
        assert_eq!(unblock_done_text(true, &c), "파일 12개의 차단을 풀었습니다 (표시 없던 30개는 그대로) · 실패 1개: 다른 프로그램이 쓰는 중 (a.docx)");
        let c = UnblockCount { done: 1, links: 2, ..Default::default() };
        assert_eq!(unblock_done_text(false, &c), "Unblocked 1 file · 2 links not followed");
        assert_eq!(unblock_done_text(true, &UnblockCount { clean: 7, ..Default::default() }), "인터넷에서 받은 표시가 있는 파일이 없습니다 (살핀 파일 7개)");
    }

    #[test]
    fn unblock_walk_cap_and_links() {
        let e = |p: &str, attr: u32, link: bool| Entry { path: p.into(), attr, link };
        // C:\d holds a.txt, a junction, an online-only file and sub\b.txt; C:\bad can't be read
        let list = |d: &str| match d {
            r"C:\d" => Some(vec![e(r"C:\d\a.txt", 0x20, false), e(r"C:\d\j", 0x10 | 0x400, true), e(r"C:\d\cloud.docx", 0x40_0000, false), e(r"C:\d\sub", 0x10, false)]),
            r"C:\d\sub" => Some(vec![e(r"C:\d\sub\b.txt", 0x20, false)]),
            r"C:\d\j" => panic!("a junction was gone into"),
            _ => None,
        };
        let mut c = UnblockCount::default();
        walk(vec![e(r"C:\d", 0x10, false), e(r"C:\top.exe", 0x21, false), e(r"C:\bad", 0x10, false), e(r"C:\link", 0x400, true)], 100, list, &mut c);
        assert_eq!(c.files, [r"C:\d\a.txt", r"C:\d\sub\b.txt", r"C:\top.exe"]);
        assert_eq!((c.links, c.online, c.unread, c.partial), (2, 1, 1, false));
        // the cap: items looked at, folders included; more left over says so
        let many = |_: &str| Some((0..50).map(|k| e(&format!(r"C:\m\{k}.txt"), 0x20, false)).collect());
        let mut c = UnblockCount::default();
        walk(vec![e(r"C:\m", 0x10, false)], 10, many, &mut c);
        assert_eq!((c.files.len(), c.partial), (9, true));
        let mut c = UnblockCount::default();
        walk(vec![e(r"C:\m", 0x10, false)], 51, many, &mut c);
        assert_eq!((c.files.len(), c.partial), (50, false));
    }

    #[test]
    fn unblock_stream_path() {
        assert_eq!(zone_stream(r"C:\d\a.txt").as_deref(), Some(r"C:\d\a.txt:Zone.Identifier"));
        assert_eq!(zone_stream(r"\\nas\share\a.txt").as_deref(), Some(r"\\nas\share\a.txt:Zone.Identifier"));
        let long = format!(r"C:\{}\a.txt", "x".repeat(250));
        assert_eq!(zone_stream(&long), Some(format!(r"\\?\{long}:Zone.Identifier")));
        for bad in ["", r"C:\", "C:", r"C:\d\a.txt:other", "a.txt"] {
            assert_eq!(zone_stream(bad), None, "{bad}");
        }
    }

    // A real file on the test machine's NTFS temp folder: only the stream goes; the content, the date modified and
    // the read-only flag stay.
    #[test]
    fn unblock_a_real_file() {
        let d = std::env::temp_dir().join(format!("grids-unblock-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("report.docx");
        std::fs::write(&f, b"body").unwrap();
        let p = f.to_string_lossy().into_owned();
        std::fs::write(format!("{p}{ZONE}"), b"[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.com/report.docx\r\n").unwrap();
        let want = 133_000_000_000_000_000; // 2022-06
        write_date(&p, want).unwrap();
        let mut perm = std::fs::metadata(&f).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&f, perm.clone()).unwrap();
        assert_eq!(read_zone(&p).unwrap().map(|b| zone_info(&b).host), Some(Some("example.com".into())));
        assert!(unsafe { unblock_file(&p) }.unwrap());
        assert_eq!(read_zone(&p).unwrap(), None);
        assert_eq!(std::fs::read(&f).unwrap(), b"body");
        assert_eq!(read_date(&p).unwrap(), want);
        assert!(std::fs::metadata(&f).unwrap().permissions().readonly());
        // again: nothing to do, nothing changed
        assert!(!unsafe { unblock_file(&p) }.unwrap());
        assert_eq!(std::fs::read(&f).unwrap(), b"body");
        perm.set_readonly(false);
        std::fs::set_permissions(&f, perm).unwrap();
        _ = std::fs::remove_dir_all(&d);
    }
}
