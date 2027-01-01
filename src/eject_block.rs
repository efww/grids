use crate::*;
use windows::Win32::System::EventLog::*;

// ---------- which program keeps a drive from being ejected ----------
// Windows refuses an eject with "This device is currently in use" and no name, but writes the programs that stopped it
// to its System log (Kernel-PnP, event 225, one per process). For a while after an eject starts, a worker reads the
// ones logged since, and the status line names them. Like USB Safely Remove, and Finder's "in use by …".
// A refusal Windows logs nothing for (a volume lock, a log that can't be read) says nothing more, as before.

pub(crate) const WM_EJECT_BLOCKED: u32 = WM_APP + 95; // to main from the worker: wParam = the try's number, lParam = Box<Blocked>

static EJECT_TRY: AtomicUsize = AtomicUsize::new(0); // the newest try; an older one's worker ends and its answer is dropped
static MENU_LIVE: AtomicU32 = AtomicU32::new(0); // the letter bit of a try from Grids' own menu, while its worker runs

// One 225 event.
#[derive(Clone, Debug, PartialEq)]
struct Refusal {
    record: u64,
    exe: String, // file name only
    pid: u32,    // 0: not given
}

struct Blocked {
    c: u8,
    by: Vec<Refusal>,
}

// An eject of drive `c` is about to run. `asked`: from outside Grids (notification area, Explorer), where a first try
// refused over Grids' own pane already has its note ("eject again"), so Grids itself is left out, and the second try
// isn't heard of, so it looks for longer.
// shortcut: another device refused in the same seconds is taken for this one, match DeviceInstance (SetupAPI) if it happens.
pub(crate) unsafe fn eject_look(c: u8, asked: bool) {
    let c = c.to_ascii_uppercase();
    if !c.is_ascii_uppercase() || image_drive(c) {
        return;
    }
    let (main, cd) = app(|a| (a.main.0 as usize, a.drives.iter().any(|d| d.0 == c && d.1 == 5))); // DRIVE_CDROM
    let bit = 1u32 << (c - b'A');
    // the menu's own eject asks Grids too while a pane still shows the drive: that try goes on
    if cd || (asked && MENU_LIVE.load(Ordering::SeqCst) == bit) {
        return;
    }
    let id = EJECT_TRY.fetch_add(1, Ordering::SeqCst) + 1;
    MENU_LIVE.store(if asked { 0 } else { bit }, Ordering::SeqCst);
    let since = Instant::now();
    let job = std::thread::Builder::new().spawn(move || {
        watch_log(main, id, c, asked, since);
        if EJECT_TRY.load(Ordering::SeqCst) == id {
            MENU_LIVE.store(0, Ordering::SeqCst);
        }
    });
    if job.is_err() {
        eject_look_off();
    }
}

// The newest try is over: what its worker still finds is dropped.
pub(crate) fn eject_look_off() {
    EJECT_TRY.fetch_add(1, Ordering::SeqCst);
    MENU_LIVE.store(0, Ordering::SeqCst);
}

// Worker thread: looks every half second, then every two (a card reader keeps its letter once ejected), until the letter
// is gone (ejected), the time is up or a newer try starts.
unsafe fn watch_log(main: usize, id: usize, c: u8, asked: bool, since: Instant) {
    let limit = Duration::from_secs(if asked { 60 } else { 30 });
    // from outside, `since` is when main got to the posted message: Windows may have logged the refusal just before
    let early = Duration::from_secs(if asked { 2 } else { 0 });
    let me = std::process::id();
    let (mut told, mut found) = (0u64, false);
    while found || since.elapsed() < limit {
        std::thread::sleep(Duration::from_millis(if found || since.elapsed() < Duration::from_secs(5) { 500 } else { 2000 }));
        if EJECT_TRY.load(Ordering::SeqCst) != id || GetLogicalDrives() >> (c - b'A') & 1 == 0 {
            return;
        }
        let Some(log) = read_log(&refused_since(since.elapsed() + early), 64) else { return };
        let by: Vec<Refusal> = log.iter().filter_map(|x| refusal(x)).filter(|r| r.record > told && !(asked && r.pid == me)).collect();
        // one event per process: after the first, one more round for the rest
        found = !by.is_empty() && !found;
        if found || by.is_empty() {
            continue;
        }
        told = by.iter().map(|r| r.record).max().unwrap_or(told);
        let ptr = Box::into_raw(Box::new(Blocked { c, by: one_each(by) }));
        if PostMessageW(Some(HWND(main as _)), WM_EJECT_BLOCKED, WPARAM(id), LPARAM(ptr as isize)).is_err() {
            drop(Box::from_raw(ptr)); // the window is gone
            return;
        }
    }
}

// XPath for the refusals logged within `ago`.
fn refused_since(ago: Duration) -> String {
    format!("*[System[Provider[@Name='Microsoft-Windows-Kernel-PnP'] and EventID=225 and TimeCreated[timediff(@SystemTime) <= {}]]]", ago.as_millis())
}

// The System log's newest events matching `query`, as XML, `max` at most. None: the log can't be read (no access, service off).
unsafe fn read_log(query: &str, max: usize) -> Option<Vec<String>> {
    let set = Owned::new(EvtQuery(None, w!("System"), &HSTRING::from(query), EvtQueryChannelPath.0 | EvtQueryReverseDirection.0).ok()?);
    let mut out = Vec::new();
    while out.len() < max {
        let (mut ev, mut n) = ([0isize; 1], 0u32);
        if EvtNext(*set, &mut ev, 2000, 0, &mut n).is_err() || n == 0 {
            break; // ERROR_NO_MORE_ITEMS
        }
        let ev = Owned::new(EVT_HANDLE(ev[0]));
        let (mut used, mut props) = (0u32, 0u32);
        _ = EvtRender(None, *ev, EvtRenderEventXml.0, 0, None, &mut used, &mut props); // the size, in bytes
        let mut buf = vec![0u16; used as usize / 2 + 1];
        if EvtRender(None, *ev, EvtRenderEventXml.0, buf.len() as u32 * 2, Some(buf.as_mut_ptr() as _), &mut used, &mut props).is_ok() {
            out.push(String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]));
        }
    }
    Some(out)
}

// The text of <name>…</name> or <Data Name='name'>…</Data>. None: not there, or cut off.
fn field(xml: &str, name: &str) -> Option<String> {
    let at = [format!("<{name}>"), format!("Name='{name}'>"), format!("Name=\"{name}\">")].iter().find_map(|t| Some(xml.find(t)? + t.len()))?;
    let rest = &xml[at..];
    Some(unescape(&rest[..rest.find("</")?]).trim().to_string())
}

// ProcessName is an NT path (\Device\HarddiskVolume3\…\app.exe), or "System".
fn refusal(xml: &str) -> Option<Refusal> {
    let name = field(xml, "ProcessName")?;
    let exe = name.rsplit('\\').next().filter(|e| !e.is_empty())?.to_string();
    let pid = field(xml, "ProcessId").and_then(|p| match p.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => p.parse().ok(),
    });
    Some(Refusal { record: field(xml, "EventRecordID")?.parse().ok()?, exe, pid: pid.unwrap_or(0) })
}

// A browser's many processes are one app.
fn one_each(by: Vec<Refusal>) -> Vec<Refusal> {
    let mut out: Vec<Refusal> = Vec::new();
    for r in by {
        if !out.iter().any(|o| o.exe.eq_ignore_ascii_case(&r.exe)) {
            out.push(r);
        }
    }
    out
}

// WM_EJECT_BLOCKED. No beep: Windows' own message made one.
pub(crate) unsafe fn eject_blocked_msg(id: usize, lp: LPARAM) {
    let b = *Box::from_raw(lp.0 as *mut Blocked);
    if EJECT_TRY.load(Ordering::SeqCst) != id || GetLogicalDrives() >> (b.c - b'A') & 1 == 0 {
        return; // a newer try, or ejected meanwhile
    }
    let by: Vec<(Refusal, String)> = b.by.into_iter().take(3).map(|r| (r.clone(), about(&r))).collect();
    warn_note(blocked_text(KO.load(Ordering::Relaxed), b.c, &by, std::process::id()), 12);
}

// The program's own description ("Notepad"); "" when it can't be read or the number is another program's by now.
unsafe fn about(r: &Refusal) -> String {
    let path = exe_path(r.pid);
    if !base_of(&path).eq_ignore_ascii_case(&r.exe) {
        return String::new();
    }
    let label = tr("Description", "설명");
    version_rows(&path).into_iter().find(|(k, _)| k == label).map(|(_, v)| v).unwrap_or_default()
}

// "Can't eject E: · in use by Notepad (notepad.exe) · …"; `by`: each program with its description.
fn blocked_text(ko: bool, c: u8, by: &[(Refusal, String)], me: u32) -> String {
    let d = format!("{}:", c as char);
    if by.iter().all(|(r, _)| r.pid == me) {
        return if ko { format!("{d} 를 꺼낼 수 없음: Grids가 그 드라이브에서 작업 중 · 끝난 뒤 다시 꺼내세요") } else { format!("Can't eject {d} · Grids is working on that drive · eject again once it is done") };
    }
    let system = |r: &Refusal| r.pid == 4 || r.exe.eq_ignore_ascii_case("System");
    let names: Vec<String> = by
        .iter()
        .map(|(r, about)| match r {
            r if r.pid == me => "Grids".into(),
            r if system(r) => if ko { "Windows 자체(공유 폴더·가상 디스크·백신 등)" } else { "Windows itself (a shared folder, virtual disk, antivirus …)" }.into(),
            r if r.exe.eq_ignore_ascii_case("explorer.exe") => if ko { "탐색기 창" } else { "an Explorer window" }.into(),
            r if about.is_empty() || about.eq_ignore_ascii_case(&r.exe) => r.exe.clone(),
            r => format!("{about} ({})", r.exe),
        })
        .collect();
    let names = names.join(", ");
    let (en, k) = if by.iter().all(|(r, _)| system(r)) {
        ("stop that, then eject again", "그 작업을 끝내고 다시 꺼내세요")
    } else {
        ("close its files there, then eject again", "그 앱에서 파일을 닫고 다시 꺼내세요")
    };
    if ko { format!("{d} 를 꺼낼 수 없음: {names}이(가) 쓰고 있음 · {k}") } else { format!("Can't eject {d} · in use by {names} · {en}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(record: u64, exe: &str, pid: u32) -> Refusal {
        Refusal { record, exe: exe.into(), pid }
    }

    #[test]
    fn refusal_from_xml() {
        let sys = "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='Microsoft-Windows-Kernel-PnP'/><EventID>225</EventID><EventRecordID>9001</EventRecordID><Execution ProcessID='4' ThreadID='8'/></System>";
        let ev = |data: &str| format!("{sys}<EventData>{data}</EventData></Event>");
        let name = r"<Data Name='ProcessName'>\Device\HarddiskVolume3\R&amp;D\Hwp.exe</Data>";
        let pid = "<Data Name='ProcessId'>1234</Data>";
        // either order, either quote, an escaped folder
        assert_eq!(refusal(&ev(&format!("{pid}{name}"))), Some(r(9001, "Hwp.exe", 1234)));
        assert_eq!(refusal(&ev(&format!("{name}{pid}")).replace('\'', "\"")), Some(r(9001, "Hwp.exe", 1234)));
        assert_eq!(refusal(&ev(r"<Data Name='ProcessName'>\Device\X\R&amp;D.exe</Data><Data Name='ProcessId'>0x4d2</Data>")), Some(r(9001, "R&D.exe", 1234)));
        assert_eq!(refusal(&ev("<Data Name='ProcessNameLength'>6</Data><Data Name='ProcessName'>System</Data><Data Name='ProcessId'>4</Data>")), Some(r(9001, "System", 4)));
        // the same as UserData; no number: the name alone
        assert_eq!(refusal(&format!("{sys}<UserData><X><ProcessName>a.exe</ProcessName></X></UserData></Event>")), Some(r(9001, "a.exe", 0)));
        // no name, an empty one, cut short
        assert_eq!(refusal(&ev(pid)), None);
        assert_eq!(refusal(&ev("<Data Name='ProcessName'></Data>")), None);
        assert_eq!(refusal(&ev("<Data Name='ProcessName'/>")), None);
        assert_eq!(refusal(&format!(r"{sys}<EventData><Data Name='ProcessName'>\Device\Hard")), None);
        assert_eq!(refusal(""), None);
    }

    #[test]
    fn blocked_words() {
        assert_eq!(one_each(vec![r(3, "chrome.exe", 7), r(2, "Chrome.exe", 8), r(1, "a.exe", 9)]), [r(3, "chrome.exe", 7), r(1, "a.exe", 9)]);
        let say = |ko, by: &[(Refusal, &str)]| blocked_text(ko, b'E', &by.iter().map(|(r, s)| (r.clone(), s.to_string())).collect::<Vec<_>>(), 99);
        let hwp = (r(1, "Hwp.exe", 7), "한글");
        assert_eq!(say(true, &[hwp.clone()]), "E: 를 꺼낼 수 없음: 한글 (Hwp.exe)이(가) 쓰고 있음 · 그 앱에서 파일을 닫고 다시 꺼내세요");
        assert_eq!(say(false, &[(r(1, "a.exe", 7), ""), (r(2, "explorer.exe", 8), "Windows Explorer")]), "Can't eject E: · in use by a.exe, an Explorer window · close its files there, then eject again");
        assert_eq!(say(true, &[(r(1, "System", 4), "")]), "E: 를 꺼낼 수 없음: Windows 자체(공유 폴더·가상 디스크·백신 등)이(가) 쓰고 있음 · 그 작업을 끝내고 다시 꺼내세요");
        assert_eq!(say(false, &[(r(1, "grids.exe", 99), "Grids")]), "Can't eject E: · Grids is working on that drive · eject again once it is done");
        assert!(say(true, &[(r(1, "grids.exe", 99), "Grids"), hwp]).contains(": Grids, 한글 (Hwp.exe)이(가)"));
    }

    // The real log: the query is one Windows takes, with nothing found too, and its events come out as XML refusal() reads.
    #[test]
    fn reads_system_log() {
        assert!(refused_since(Duration::from_millis(1500)).contains("timediff(@SystemTime) <= 1500]"));
        unsafe {
            assert_eq!(read_log(&refused_since(Duration::ZERO), 64), Some(vec![]));
            let some = read_log("*", 2).expect("System log");
            assert!(!some.is_empty() && some.iter().all(|x| field(x, "EventRecordID").is_some_and(|n| n.parse::<u64>().is_ok())), "{some:?}");
        }
    }
}
