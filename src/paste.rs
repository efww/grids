use crate::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::NetworkManagement::WNet::WNetGetConnectionW;
use windows::Win32::System::DataExchange::{GetOpenClipboardWindow, IsClipboardFormatAvailable};
use windows::Win32::System::Memory::GlobalSize;
use windows::Win32::System::Power::{PowerClearRequest, PowerCreateRequest, PowerRequestSystemRequired, PowerSetRequest};
use windows::Win32::Security::{AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY};
use windows::Win32::System::Shutdown::{
    ExitWindowsEx, ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy, EWX_HYBRID_SHUTDOWN, EWX_POWEROFF, EWX_SHUTDOWN, SHTDN_REASON_FLAG_PLANNED, SHTDN_REASON_MAJOR_OTHER,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::SystemServices::SFGAO_CANCOPY;
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, OpenProcessToken, POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};
use windows::Win32::UI::Controls::{
    TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TASKDIALOG_NOTIFICATIONS, TDE_MAIN_INSTRUCTION, TDF_ALLOW_DIALOG_CANCELLATION, TDF_CALLBACK_TIMER, TDF_SIZE_TO_CONTENT,
    TDM_CLICK_BUTTON, TDM_UPDATE_ELEMENT_TEXT, TDN_CREATED, TDN_TIMER, TD_WARNING_ICON,
};
use std::sync::atomic::{AtomicI32, AtomicIsize, AtomicU8};
use std::time::SystemTime;

// ---------- background paste ----------

// Copies running on worker threads; the status line says so and skips its disk calls meanwhile.
pub(crate) static COPYING: AtomicUsize = AtomicUsize::new(0);

pub(crate) struct Busy;

impl Busy {
    pub(crate) fn new() -> Busy {
        COPYING.fetch_add(1, Ordering::Relaxed);
        Busy
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        if std::thread::panicking() {
            off_drop(); // it broke off half-way
        }
        COPYING.fetch_sub(1, Ordering::Relaxed);
    }
}

// ---------- Windows' own file operations outlive the window ----------

// Cut + paste, drags between panes and big deletes run on the shell's threads in this process, not on JOBS.
// Each holds a reference on this count while it runs (SHSetInstanceExplorer, as Explorer does), and closing
// Grids waits for it. A static, so a thread still running after the 30 s give-up never writes into a dead stack.
pub(crate) static SHELL_REFS: AtomicI32 = AtomicI32::new(0);
// A shutdown block reason is up on the main window (WM_QUERYENDSESSION said no).
pub(crate) static BLOCKING: AtomicBool = AtomicBool::new(false);
const GIVE_UP: Duration = Duration::from_secs(30);

// Called once at start; the object is kept until wait_shell_ops.
pub(crate) unsafe fn hold_shell_refs() -> Option<IUnknown> {
    let mut unk = None;
    SHCreateThreadRef(SHELL_REFS.as_ptr(), &mut unk).ok()?;
    let unk = unk?;
    SHSetInstanceExplorer(&unk);
    SHELL_BASE.store(SHELL_REFS.load(Ordering::Acquire), Ordering::Relaxed);
    Some(unk)
}

// After the message loop: our two references go, then whatever the shell still holds is waited out.
// No window of this process seen for 30 s (not even a progress window) = a reference nobody gives back.
pub(crate) fn keep_waiting(refs: i32, unseen: Duration) -> bool {
    refs > 0 && unseen < GIVE_UP
}

pub(crate) unsafe fn wait_shell_ops(held: Option<IUnknown>) {
    let Some(held) = held else { return };
    SHSetInstanceExplorer(None::<&IUnknown>);
    drop(held);
    // a handle that never fires: CoWaitForMultipleHandles fails at once with none, and 200 ms is the poll
    let Ok(ev) = CreateEventW(None, true, false, None) else { return };
    let mut seen = Instant::now();
    loop {
        if own_windows().0 {
            seen = Instant::now();
        }
        if !keep_waiting(SHELL_REFS.load(Ordering::Acquire), seen.elapsed()) {
            break;
        }
        // RPC_S_CALLPENDING (the time-out) is the normal way out; COM calls and messages keep moving meanwhile
        _ = CoWaitForMultipleHandles((COWAIT_DISPATCH_CALLS | COWAIT_DISPATCH_WINDOW_MESSAGES).0 as u32, 200, &[ev]);
    }
    _ = CloseHandle(ev);
}

// The shell's copy / move / delete progress window.
pub(crate) unsafe fn is_progress_window(h: HWND) -> bool {
    let mut cls = [0u16; 32];
    let n = GetClassNameW(h, &mut cls) as usize;
    String::from_utf16_lossy(&cls[..n]) == "OperationStatusWindow"
}

// (a visible top-level window of this process, a progress window of this process). Explorer's own copies
// are not ours: they must not hold up a restart.
pub(crate) unsafe fn own_windows() -> (bool, bool) {
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let found = &mut *(lp.0 as *mut (bool, bool));
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == GetCurrentProcessId() && IsWindowVisible(h).as_bool() {
            found.0 = true;
            found.1 |= is_progress_window(h);
        }
        TRUE
    }
    let mut found = (false, false);
    _ = EnumWindows(Some(each), LPARAM(&mut found as *mut (bool, bool) as isize));
    found
}

// Restart / sign-out: say no while a copy of ours runs. Only then, so an open Properties window doesn't block it.
pub(crate) fn block_shutdown(copying: usize, progress_window: bool) -> bool {
    copying > 0 || progress_window
}

// WM_QUERYENDSESSION on the main window (the reason can only be set from the thread that made it).
// A critical end (ENDSESSION_CRITICAL) can't be refused, so it isn't. Returns the answer: TRUE = go ahead.
pub(crate) unsafe fn query_end_session(h: HWND, lp: LPARAM) -> LRESULT {
    let critical = lp.0 as u32 & ENDSESSION_CRITICAL != 0;
    let (jobs, window) = (COPYING.load(Ordering::Relaxed), own_windows().1);
    if !critical && block_shutdown(jobs, window) {
        let why = if fastdel_on() && jobs <= 1 && !window {
            tr("Deleting files — wait for it to finish", "파일 삭제 중 — 끝날 때까지 기다려 주세요")
        } else {
            tr("Copying or moving files — wait for it to finish", "파일 복사·이동 중 — 끝날 때까지 기다려 주세요")
        };
        if ShutdownBlockReasonCreate(h, &HSTRING::from(why)).is_ok() {
            BLOCKING.store(true, Ordering::Relaxed);
        }
        return LRESULT(0);
    }
    release_shutdown(h);
    LRESULT(1)
}

// The restart was cancelled, or the copy is over (TIMER_STATUS): an old reason must not block the next restart.
pub(crate) unsafe fn release_shutdown(h: HWND) {
    if BLOCKING.swap(false, Ordering::Relaxed) {
        _ = ShutdownBlockReasonDestroy(h);
    }
}

pub(crate) unsafe fn shutdown_tick(h: HWND) {
    if BLOCKING.load(Ordering::Relaxed) && !block_shutdown(COPYING.load(Ordering::Relaxed), own_windows().1) {
        release_shutdown(h);
    }
}

// ---------- no idle sleep while files move (TeraCopy's "Prevent sleep mode", FreeFileSync) ----------

// A start_copy's run_copy going on a worker thread. Counted apart from Busy: renames, date sorting and the
// like are short or sit waiting on a question, and the failure message box comes after this is let go.
pub(crate) static COPY_RUNS: AtomicUsize = AtomicUsize::new(0);
// SHELL_REFS just after hold_shell_refs: only above it can a shell copy (drag, cut + paste) be running.
// MAX = never held, so the shell's progress window isn't looked for.
static SHELL_BASE: AtomicI32 = AtomicI32::new(i32::MAX);
// The power request, made on first use and kept until the process ends (0 = not yet, -1 = could not be made).
// A HANDLE isn't Sync: kept as its value.
static POWER_REQ: AtomicIsize = AtomicIsize::new(0);
// The request is set now. PowerSetRequest counts, so Set and Clear go strictly in pairs, from the UI thread only.
pub(crate) static AWAKE: AtomicBool = AtomicBool::new(false);

pub(crate) struct CopyRun;

impl CopyRun {
    pub(crate) fn new() -> CopyRun {
        COPY_RUNS.fetch_add(1, Ordering::Relaxed);
        CopyRun
    }
}

impl Drop for CopyRun {
    fn drop(&mut self) {
        COPY_RUNS.fetch_sub(1, Ordering::Relaxed);
    }
}

// The shell may be copying for us (a reference above the one we hold): only then is EnumWindows worth a tick.
pub(crate) fn shell_op_maybe(refs: i32, base: i32) -> bool {
    refs > base
}

unsafe fn power_request() -> Option<HANDLE> {
    let mut h = POWER_REQ.load(Ordering::Relaxed);
    if h == 0 {
        // shown to an administrator by powercfg /requests; the string is copied, so it need only last the call
        let why = HSTRING::from(tr("Grids: copying, moving or deleting files", "Grids: 파일 복사·이동·삭제 중"));
        let ctx = REASON_CONTEXT {
            Version: 0, // POWER_REQUEST_CONTEXT_VERSION
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 { SimpleReasonString: PWSTR(why.as_ptr() as *mut u16) },
        };
        h = PowerCreateRequest(&ctx).map_or(-1, |r| r.0 as isize);
        POWER_REQ.store(h, Ordering::Relaxed);
    }
    (h != -1).then_some(HANDLE(h as *mut _))
}

// Keeps the system out of idle sleep (the screen may still turn off). Only calls Windows when the state changes;
// a failed Set leaves AWAKE off (the status line then doesn't claim it), a failed Clear is tried again next tick.
pub(crate) unsafe fn stay_awake(on: bool) {
    if on == AWAKE.load(Ordering::Relaxed) {
        return;
    }
    let Some(req) = power_request() else { return };
    if on {
        if PowerSetRequest(req, PowerRequestSystemRequired).is_ok() {
            AWAKE.store(true, Ordering::Relaxed);
        }
    } else if PowerClearRequest(req, PowerRequestSystemRequired).is_ok() {
        AWAKE.store(false, Ordering::Relaxed);
    }
}

// TIMER_STATUS (also the slow tick while minimized): a copy of ours, the shell's progress window, or the PC to be
// turned off afterwards holds sleep off. After WM_DESTROY the timer is gone and the last state stays until the process ends, which drops it.
pub(crate) unsafe fn awake_tick() {
    let runs = COPY_RUNS.load(Ordering::Relaxed);
    let shell = runs == 0
        && shell_op_maybe(SHELL_REFS.load(Ordering::Acquire), SHELL_BASE.load(Ordering::Relaxed))
        && own_windows().1;
    stay_awake(block_shutdown(runs, shell) || off_set());
}

// ---------- turn the PC off once everything is over (TeraCopy, FastCopy, FreeFileSync) ----------
// Asked for in the recent notes menu while something runs, for that once: never kept in grids.ini.

const OFF_NO: u8 = 0;
const OFF_ARMED: u8 = 1; // the countdown comes once nothing has run for OFF_QUIET
const OFF_COUNTING: u8 = 2; // the countdown is up, on a thread of its own
static POWER_OFF: AtomicU8 = AtomicU8::new(OFF_NO);
// Why the PC stays on after all, said by the next off_tick (set by any thread).
static OFF_WHY: Mutex<Option<String>> = Mutex::new(None);
const OFF_QUIET: Duration = Duration::from_secs(5);
const OFF_COUNT: Duration = Duration::from_secs(60);
// The countdown looks about every 0.2 s: a gap this long means the PC slept meanwhile.
const OFF_GAP: Duration = Duration::from_secs(5);
// The same between two off_ticks, which come only every TICK_SLOW while minimized.
const OFF_TICK_GAP: Duration = Duration::from_millis(3 * TICK_SLOW as u64);

thread_local! {
    // since when nothing has run, and the last look (off_tick)
    static OFF_SINCE: Cell<Option<Instant>> = const { Cell::new(None) };
    static OFF_LAST: Cell<Option<Instant>> = const { Cell::new(None) };
}

// Asked for, or counting down.
pub(crate) fn off_set() -> bool {
    POWER_OFF.load(Ordering::SeqCst) != OFF_NO
}

// The status line's part while it is set.
pub(crate) fn off_note(ko: bool) -> &'static str {
    if ko { "끝나면 PC 끄기" } else { "PC turns off when done" }
}

fn off_say(text: String) {
    *OFF_WHY.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
}

// Some work of Grids' was skipped, failed or was cancelled: the PC stays on (a countdown closes itself).
pub(crate) fn off_drop() {
    if POWER_OFF.swap(OFF_NO, Ordering::SeqCst) != OFF_NO {
        off_say(tr("Not everything was finished · the PC stays on", "일부가 끝나지 않아 PC를 끄지 않음").into());
    }
}

// Grids closes: nothing would watch the work any more.
pub(crate) fn off_end() {
    POWER_OFF.store(OFF_NO, Ordering::SeqCst);
}

// A job of ours (a cloud download isn't in COPYING), or the shell's progress window.
pub(crate) unsafe fn off_busy() -> bool {
    fetch_progress().is_some() || block_shutdown(COPYING.load(Ordering::Relaxed), own_windows().1)
}

// Its line picked in the recent notes menu; `was`: set when the menu opened, so the line then meant clearing it.
pub(crate) unsafe fn off_pick(was: bool) {
    if was {
        off_end();
        set_note(tr("The PC won't be turned off", "PC 끄기 예약을 해제함").into());
    } else if off_busy() {
        POWER_OFF.store(OFF_ARMED, Ordering::SeqCst);
        set_note(tr("The PC turns off once everything is done · undo: Ctrl+Shift+I", "모두 끝나면 PC를 끕니다 · 해제: Ctrl+Shift+I").into());
    } else {
        // over while the menu was up: how it ended was never watched
        warn(tr("Everything is already done · the PC stays on", "이미 모두 끝나 PC 끄기를 예약하지 않음").into());
    }
}

// Armed and nothing has run for long enough: time to count down.
fn off_due(armed: bool, busy: bool, quiet: Duration) -> bool {
    armed && !busy && quiet >= OFF_QUIET
}

// Since when nothing has run, looked at now: time asleep doesn't count, the wait starts over on waking.
fn off_since(calm: bool, since: Option<Instant>, last: Option<Instant>, now: Instant) -> Option<Instant> {
    let slept = last.is_some_and(|t| now - t >= OFF_TICK_GAP);
    calm.then(|| since.filter(|_| !slept).unwrap_or(now))
}

// TIMER_STATUS, minimized too. The countdown goes on its own thread: a menu or question left open here would
// otherwise hold its answer back and turn the PC off much later.
pub(crate) unsafe fn off_tick(main: HWND) {
    let why = OFF_WHY.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(text) = why {
        // as a finished job's (copy_done_msg): kept until the main window is seen
        keep_later(&mut COPY_LATER.lock().unwrap_or_else(|e| e.into_inner()), text, SystemTime::now(), true);
        if app_in_front() && !IsIconic(main).as_bool() && IsWindowVisible(main).as_bool() {
            copy_done_back();
            update_status();
        }
    }
    let armed = POWER_OFF.load(Ordering::SeqCst) == OFF_ARMED;
    let busy = armed && off_busy();
    let now = Instant::now();
    let since = off_since(armed && !busy, OFF_SINCE.get(), OFF_LAST.replace(Some(now)), now);
    OFF_SINCE.set(since);
    if off_due(armed, busy, since.map_or(Duration::ZERO, |t| now - t))
        && POWER_OFF.compare_exchange(OFF_ARMED, OFF_COUNTING, Ordering::SeqCst, Ordering::SeqCst).is_ok()
        // not in JOBS: closing Grids doesn't wait for it
        && std::thread::Builder::new().spawn(|| unsafe { off_count() }).is_err()
    {
        off_end();
        off_say(off_unasked().into());
    }
}

fn off_unasked() -> &'static str {
    tr("Couldn't show the countdown · the PC stays on", "카운트다운 창을 띄우지 못해 PC를 끄지 않음")
}

#[derive(Debug, PartialEq)]
enum OffStep {
    Left(u64), // seconds
    Over,
    Slept,
}

// `total`: since the countdown began, `gap`: since the last look. Slept comes first: opening the lid the next
// morning must not turn the PC off at once.
fn off_step(total: Duration, gap: Duration) -> OffStep {
    match OFF_COUNT.saturating_sub(total) {
        _ if gap >= OFF_GAP => OffStep::Slept,
        Duration::ZERO => OffStep::Over,
        left => OffStep::Left(left.as_millis().div_ceil(1000) as u64),
    }
}

fn off_head(ko: bool, secs: u64) -> String {
    match (ko, secs) {
        (true, _) => format!("모두 끝났습니다. {secs}초 뒤 PC를 끕니다"),
        (false, 1) => "Everything is done. The PC turns off in 1 second".into(),
        (false, _) => format!("Everything is done. The PC turns off in {secs} seconds"),
    }
}

struct OffCount {
    start: Instant,
    last: Cell<Instant>,
    shown: Cell<u64>,
    slept: Cell<bool>,
}

unsafe extern "system" fn off_count_proc(h: HWND, msg: TASKDIALOG_NOTIFICATIONS, _: WPARAM, _: LPARAM, data: isize) -> HRESULT {
    let c = &*(data as *const OffCount);
    if msg == TDN_CREATED {
        _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        _ = SetForegroundWindow(h);
    } else if msg == TDN_TIMER {
        let click = |id: MESSAGEBOX_RESULT| _ = SendMessageW(h, TDM_CLICK_BUTTON.0 as u32, Some(WPARAM(id.0 as usize)), None);
        let gap = c.last.replace(Instant::now()).elapsed();
        match off_step(c.start.elapsed(), gap) {
            // called off meanwhile: a failure, the menu, Grids closed
            _ if POWER_OFF.load(Ordering::SeqCst) != OFF_COUNTING => click(IDCANCEL),
            OffStep::Slept => {
                c.slept.set(true);
                click(IDCANCEL);
            }
            OffStep::Over => click(IDOK),
            OffStep::Left(s) if c.shown.replace(s) != s => {
                let head = HSTRING::from(off_head(KO.load(Ordering::Relaxed), s));
                SendMessageW(h, TDM_UPDATE_ELEMENT_TEXT.0 as u32, Some(WPARAM(TDE_MAIN_INSTRUCTION.0 as usize)), Some(LPARAM(head.as_ptr() as isize)));
            }
            OffStep::Left(_) => {}
        }
    }
    S_OK
}

// Its own thread: the countdown, then off. No owner window, on top: seen with Grids minimized or in the notification area.
unsafe fn off_count() {
    let secs = OFF_COUNT.as_secs();
    let now = Instant::now();
    let c = OffCount { start: now, last: Cell::new(now), shown: Cell::new(secs), slept: Cell::new(false) };
    let [title, head, body, yes, no] = [
        "Grids",
        &off_head(KO.load(Ordering::Relaxed), secs),
        tr("If another app has unsaved work, Windows asks about it before turning off.", "다른 앱에 저장하지 않은 작업이 있으면 끄기 전에 Windows가 묻습니다."),
        tr("Turn off now", "지금 끄기"), // no letter: the box comes up while someone may be typing
        tr("&Cancel", "취소(&C)"),
    ]
    .map(HSTRING::from);
    let buttons = [
        TASKDIALOG_BUTTON { nButtonID: IDOK.0, pszButtonText: PCWSTR(yes.as_ptr()) },
        TASKDIALOG_BUTTON { nButtonID: IDCANCEL.0, pszButtonText: PCWSTR(no.as_ptr()) },
    ];
    let mut cfg = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT | TDF_CALLBACK_TIMER,
        pszWindowTitle: PCWSTR(title.as_ptr()),
        pszMainInstruction: PCWSTR(head.as_ptr()),
        pszContent: PCWSTR(body.as_ptr()),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        nDefaultButton: IDCANCEL.0,
        pfCallback: Some(off_count_proc),
        lpCallbackData: &c as *const OffCount as isize,
        ..Default::default()
    };
    cfg.Anonymous1.pszMainIcon = TD_WARNING_ICON;
    let got = task_dialog(&cfg).map(|r| r.0);
    let go = got == Some(IDOK.0);
    // new work since: back to waiting for its end
    let again = go && off_busy();
    if POWER_OFF.compare_exchange(OFF_COUNTING, if again { OFF_ARMED } else { OFF_NO }, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return; // called off meanwhile, and said by whoever did
    }
    if got.is_none() {
        off_say(off_unasked().into());
    } else if c.slept.get() {
        off_say(tr("The PC slept during the countdown · it stays on", "카운트다운 중 PC가 잠들어 PC 끄기를 취소함").into());
    } else if go && !again {
        if let Err(e) = turn_off() {
            off_say(format!("{}{}", tr("Couldn't turn the PC off: ", "PC를 끄지 못함: "), e.message()));
        }
    }
}

// Windows' ordinary shutdown, nothing forced: an app with unsaved work holds it up and asks.
unsafe fn turn_off() -> Result<()> {
    let mut token = HANDLE::default();
    OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token)?;
    let mut tp = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
    tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    let on = LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut tp.Privileges[0].Luid).and_then(|_| AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None));
    _ = CloseHandle(token);
    on?; // Ok even when the right wasn't given: then ExitWindowsEx fails and says why
    ExitWindowsEx(EWX_SHUTDOWN | EWX_POWEROFF | EWX_HYBRID_SHUTDOWN, SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_FLAG_PLANNED)
}

thread_local! {
    // joined after the message loop so closing Grids doesn't cut a copy short
    pub(crate) static JOBS: RefCell<Vec<std::thread::JoinHandle<()>>> = const { RefCell::new(Vec::new()) };
}

// Ctrl+V in a file list: a held key's repeats are swallowed; the first press starts a copy, or goes
// to the shell when `start` can't take it. True = handled, don't pass it on.
pub(crate) fn paste_key(repeat: bool, start: impl FnOnce() -> bool) -> bool {
    repeat || start()
}

// Some(true): every source sits in `dst` (copy with "- Copy" names), Some(false): none does,
// None: empty, not a file system path or mixed (left to the shell).
pub(crate) fn paste_mode(srcs: &[String], dst: &str) -> Option<bool> {
    let dst = dst.trim_end_matches('\\').to_lowercase();
    let parent = |p: &String| Some(p.trim_end_matches('\\').rsplit_once('\\')?.0.trim_end_matches('\\').to_lowercase());
    let same: Vec<bool> = srcs.iter().map(|p| if is_fs(p) { parent(p).map(|d| d == dst) } else { None }).collect::<Option<_>>()?;
    match (same.iter().all(|&s| s), same.iter().any(|&s| s)) {
        _ if same.is_empty() => None,
        (true, _) => Some(true),
        (false, false) => Some(false),
        _ => None,
    }
}

// The ⇄ menu's copy / move: like a paste, but a move into the folder the files already sit in is refused.
pub(crate) fn send_mode(srcs: &[String], dst: &str, mv: bool) -> Option<bool> {
    paste_mode(srcs, dst).filter(|&same| !(mv && same))
}

// The ⇄ menu sends a whole selection or nothing: never a partial list from a capped or unreadable read.
pub(crate) const SEND_MAX: u32 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Pick {
    Empty,
    TooMany,
    Unreadable,
}

// Why a selection can't be copied or moved: the ⇄ menu's grey row, a user's key's note.
pub(crate) fn pick_text(why: &Pick) -> &'static str {
    match why {
        Pick::TooMany => tr("Copy / move: more than 10,000 selected items — use Ctrl+C / Ctrl+V", "복사·이동: 선택이 10,000개를 넘습니다 — Ctrl+C / Ctrl+V를 쓰세요"),
        Pick::Unreadable => tr("Copy / move: some selected items aren't regular files", "복사·이동: 일반 파일이 아닌 항목이 섞여 있습니다"),
        Pick::Empty => tr("Copy / move: select files first", "복사·이동: 먼저 파일을 고르세요"),
    }
}

pub(crate) fn collect_all(n: u32, mut get: impl FnMut(u32) -> Option<String>) -> std::result::Result<Vec<String>, Pick> {
    match n {
        0 => Err(Pick::Empty),
        n if n > SEND_MAX => Err(Pick::TooMany),
        n => (0..n).map(|k| get(k).ok_or(Pick::Unreadable)).collect(),
    }
}

// A selection read as file paths, whole or not at all; no array (no view, failed read) counts as empty.
pub(crate) fn sel_paths(arr: Option<&IShellItemArray>) -> std::result::Result<Vec<String>, Pick> {
    let count = arr.and_then(|a| unsafe { a.GetCount() }.ok()).unwrap_or(0);
    collect_all(count, |k| unsafe { arr?.GetItemAt(k).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok().map(|p| pwstr(p)) })
}

// Pane i's whole selection, the one way every selection command (⇄ menu, Alt+F5/F9, Ctrl(+Shift)+F7, Shift+F5) reads it.
pub(crate) unsafe fn pane_picked(i: usize) -> std::result::Result<Vec<String>, Pick> {
    sel_paths(view_of::<IFolderView2>(i).and_then(|fv| fv.GetSelection(false).ok()).as_ref())
}

// ---------- the clipboard, opened with a few short retries ----------

// Clipboard history (Win+V), clipboard managers, rdpclip, Office and password managers open the clipboard for a
// moment after every change; a press at that moment would fail. So: up to 10 tries 25 ms apart (≤ ~225 ms, only
// while it is held), as .NET's Clipboard and Chromium's ScopedClipboard retry.
pub(crate) const CLIP_TRIES: u32 = 10;
const CLIP_WAIT: Duration = Duration::from_millis(25);

/// The clipboard is open while this lives; dropping it closes it, on every return path.
pub(crate) struct ClipGuard(());

impl Drop for ClipGuard {
    fn drop(&mut self) {
        unsafe { _ = CloseClipboard() };
    }
}

/// The clipboard stayed held by another program: its exe name, "" when that can't be told.
#[derive(Debug, PartialEq)]
pub(crate) struct ClipBusy(pub(crate) String);

/// Calls `open` up to `tries` times with `sleep` between tries, never after the last. True: one succeeded.
pub(crate) fn retry_open(mut open: impl FnMut() -> bool, mut sleep: impl FnMut(), tries: u32) -> bool {
    for k in 0..tries {
        if open() {
            return true;
        }
        if k + 1 < tries {
            sleep();
        }
    }
    false
}

pub(crate) unsafe fn clip_open(owner: HWND) -> std::result::Result<ClipGuard, ClipBusy> {
    clip_open_with(owner, CLIP_TRIES, || std::thread::sleep(CLIP_WAIT))
}

unsafe fn clip_open_with(owner: HWND, tries: u32, sleep: impl FnMut()) -> std::result::Result<ClipGuard, ClipBusy> {
    if retry_open(|| OpenClipboard(Some(owner)).is_ok(), sleep, tries) {
        return Ok(ClipGuard(()));
    }
    // asked right after the last try; no window (opened without one, or let go since) or Grids itself: no name
    let mut pid = 0;
    if let Some(h) = GetOpenClipboardWindow().ok().filter(|h| !h.0.is_null()) {
        GetWindowThreadProcessId(h, Some(&mut pid));
    }
    Err(ClipBusy(if pid == 0 || pid == GetCurrentProcessId() { String::new() } else { exe_name(pid) }))
}

/// As Grids ends: files copied or cut in a pane (Ctrl+C, Ctrl+X) are on the clipboard only as the shell's promise
/// to hand them over, kept by this process; this puts the data itself there, so they can still be pasted. Another
/// program's clipboard is left alone (OLE does nothing then). Without real paths (a phone, a ZIP's inside) nothing
/// is done: reading the device could hold up the exit, and the update's restart after it.
pub(crate) unsafe fn clip_hand_over() {
    if IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_err() {
        return;
    }
    let done = || !OleFlushClipboard().is_err_and(|e| e.code() == CLIPBRD_E_CANT_OPEN); // any other error: given up
    let wait = || {
        std::thread::sleep(CLIP_WAIT);
        // the holder may be waiting for this very data: its request is answered in here
        _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE);
    };
    retry_open(done, wait, CLIP_TRIES);
}

/// The status line's note when the clipboard stayed held (a program run as administrator gives no name).
pub(crate) fn clip_busy_note(ko: bool, holder: &str) -> String {
    match (ko, holder) {
        (false, "") => "Another program is using the clipboard — try again".into(),
        (true, "") => "다른 프로그램이 클립보드를 쓰고 있음 — 다시 해 보세요".into(),
        (false, h) => format!("The clipboard is in use by {h} — try again"),
        (true, h) => format!("클립보드를 {h}에서 쓰고 있음 — 다시 해 보세요"),
    }
}

/// Text put on the clipboard (`tries` opens at most). Busy: held by another program; Failed: anything else.
pub(crate) enum ClipFail {
    Busy(String),
    Failed,
}

pub(crate) unsafe fn put_clip(text: &str, tries: u32) -> std::result::Result<(), ClipFail> {
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2) else { return Err(ClipFail::Failed) };
    let mut r = Err(ClipFail::Failed);
    let p = GlobalLock(h) as *mut u16;
    if !p.is_null() {
        std::ptr::copy_nonoverlapping(text.as_ptr(), p, text.len());
        _ = GlobalUnlock(h);
        r = match clip_open_with(app(|x| x.main), tries, || std::thread::sleep(CLIP_WAIT)) {
            Ok(_open) if EmptyClipboard().is_ok() && SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(h.0))).is_ok() => Ok(()),
            Ok(_) => Err(ClipFail::Failed),
            Err(ClipBusy(who)) => Err(ClipFail::Busy(who)),
        };
    }
    if r.is_err() {
        _ = GlobalFree(Some(h)); // after a successful SetClipboardData the system owns it
    }
    r
}

/// put_clip's failure told: who holds the clipboard in the status line, else a beep.
pub(crate) unsafe fn clip_failed(e: ClipFail) {
    match e {
        ClipFail::Busy(who) => warn(clip_busy_note(KO.load(Ordering::Relaxed), &who)),
        ClipFail::Failed => _ = MessageBeep(MB_ICONWARNING),
    }
}

// How long Ctrl+Shift+C's note shows, and so how long pressing it again switches the format.
const COPY_AGAIN: Duration = Duration::from_secs(3);

thread_local! {
    // the last Ctrl+Shift+C: pane, paths, format (0 quoted path, 1 name, 2 path without quotes, 3 network or web address), when
    static LAST_COPY: RefCell<Option<(usize, Vec<String>, u8, Instant)>> = const { RefCell::new(None) };
}

// A path's last part ("C:\a\b.txt" → "b.txt"); a drive root stays whole ("C:\").
pub(crate) fn name_of(p: &str) -> &str {
    match p.trim_end_matches('\\').rsplit_once('\\') {
        Some((_, n)) if !n.is_empty() => n,
        _ => p,
    }
}

/// Ctrl+Shift+C's clipboard text in format `fmt`, one line per path.
pub(crate) fn copy_text(fmt: u8, paths: &[String]) -> String {
    let line = |p: &String| match fmt {
        1 => name_of(p).to_string(),
        2 => p.clone(),
        _ => format!("\"{p}\""),
    };
    paths.iter().map(line).collect::<Vec<_>>().join("\r\n")
}

// Whether every drive letter in `paths` is a network drive's (and there is one): Ctrl+Shift+C then has a fourth format.
fn net_drives(paths: &[String], remote: impl FnMut(u8) -> bool) -> bool {
    let mut letters: Vec<u8> = paths.iter().filter_map(|p| drive_letter(p)).map(|(c, _)| c).collect();
    letters.sort_unstable();
    letters.dedup();
    !letters.is_empty() && letters.into_iter().all(remote)
}

// `paths` as addresses other PCs can open: Z:\a → \\nas\team\a, Z:\ → \\nas\team, a \\server path as it is.
// `share_of` is asked once per letter. None when a path has no such address, or none needed one.
fn net_paths(paths: &[String], mut share_of: impl FnMut(u8) -> Option<String>) -> Option<Vec<String>> {
    let mut shares: Vec<(u8, String)> = Vec::new();
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        if p.starts_with(r"\\") {
            out.push(p.clone());
            continue;
        }
        let (c, rest) = drive_letter(p)?;
        let k = match shares.iter().position(|s| s.0 == c) {
            Some(k) => k,
            None => {
                shares.push((c, share_of(c)?));
                shares.len() - 1
            }
        };
        out.push(format!("{}{}", shares[k].1.trim_end_matches('\\'), rest.trim_end_matches('\\')));
    }
    (!shares.is_empty()).then_some(out)
}

// The share a network drive's letter stands for, from Windows' own table of connections (also one not kept for the
// next sign-in, which HKCU\Network doesn't list). None for a drive without a \\server name, and for WSL's: this PC only.
unsafe fn drive_share(c: u8) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let r = WNetGetConnectionW(&HSTRING::from(format!("{}:", c as char)), Some(PWSTR(buf.as_mut_ptr())), &mut len);
    if r != NO_ERROR {
        return None;
    }
    let share = String::from_utf16_lossy(buf.split(|&u| u == 0).next()?);
    (share.starts_with(r"\\") && !wsl_share(&share)).then_some(share)
}

// `paths` as web addresses (cloud_url), only when every one has one. `synced` (cloud_roots, cloud_scoped) reads the
// registry: called only when all are on drive letters.
fn web_paths(paths: &[String], synced: impl FnOnce() -> (Vec<(String, String)>, Vec<String>)) -> Option<Vec<String>> {
    if !paths.iter().all(|p| drive_letter(p).is_some()) {
        return None;
    }
    let (roots, scoped) = synced();
    paths.iter().map(|p| cloud_url(p, &roots, &scoped)).collect()
}

// What Ctrl+Shift+C gives after the three formats every path has.
#[derive(Clone, Copy, PartialEq)]
enum Fourth {
    Nothing,
    Net, // a network drive's \\server\share address
    Web, // a synced SharePoint / work OneDrive folder's https:// address
}

// The status note: what was copied and what pressing again gives.
fn copy_note(ko: bool, fmt: u8, n: usize, fourth: Fourth) -> String {
    let more = fourth != Fourth::Nothing;
    let addr = match (fourth == Fourth::Web, ko) {
        (true, false) => "web address",
        (true, true) => "웹 주소",
        (false, false) => "network address",
        (false, true) => "네트워크 주소",
    };
    let (en, kr) = match (fmt, n == 1) {
        (1, true) => ("Copied name · again: path without quotes", "이름 복사함 · 다시 누르면 따옴표 없는 경로"),
        (1, false) => ("Copied {n} names · again: paths without quotes", "이름 {n}개 복사함 · 다시 누르면 따옴표 없는 경로"),
        (2, true) if more => ("Copied path without quotes · again: {addr}", "따옴표 없는 경로 복사함 · 다시 누르면 {addr}"),
        (2, false) if more => ("Copied {n} paths without quotes · again: {addr}es", "따옴표 없는 경로 {n}개 복사함 · 다시 누르면 {addr}"),
        (2, true) => ("Copied path without quotes · again: quoted path", "따옴표 없는 경로 복사함 · 다시 누르면 따옴표 붙은 경로"),
        (2, false) => ("Copied {n} paths without quotes · again: quoted paths", "따옴표 없는 경로 {n}개 복사함 · 다시 누르면 따옴표 붙은 경로"),
        (3, true) => ("Copied {addr} · again: quoted path", "{addr} 복사함 · 다시 누르면 따옴표 붙은 경로"),
        (3, false) => ("Copied {n} {addr}es · again: quoted paths", "{addr} {n}개 복사함 · 다시 누르면 따옴표 붙은 경로"),
        (_, true) if more => ("Copied path · again: name only · 4th: {addr}", "경로 복사함 · 다시 누르면 이름만 · 네 번째는 {addr}"),
        (_, false) if more => ("Copied {n} paths · again: names only · 4th: {addr}es", "경로 {n}개 복사함 · 다시 누르면 이름만 · 네 번째는 {addr}"),
        (_, true) => ("Copied path · again: name only", "경로 복사함 · 다시 누르면 이름만"),
        (_, false) => ("Copied {n} paths · again: names only", "경로 {n}개 복사함 · 다시 누르면 이름만"),
    };
    (if ko { kr } else { en }).replace("{n}", &n.to_string()).replace("{addr}", addr)
}

// Ctrl+Shift+C in a file list: the selected items' paths (or the folder's), quoted, one per line.
// Pressed again while its note shows, on the same pane and items: names only, then paths without quotes,
// then, on a network drive, the \\server\share addresses, or in a synced SharePoint / work OneDrive folder the web ones.
// Virtual items without a file path are skipped. The clipboard is only touched once the text is ready.
// A held key's repeats try the clipboard once: no wait at every repeat while another program holds it.
pub(crate) unsafe fn copy_paths(a: usize, repeat: bool) {
    let Some(fv) = view_of::<IFolderView2>(a) else { return };
    let path = |it: IShellItem| it.GetDisplayName(SIGDN_FILESYSPATH).ok().map(|p| pwstr(p));
    let mut paths: Vec<String> = Vec::new();
    if let Ok(arr) = fv.GetSelection(false) {
        paths = (0..arr.GetCount().unwrap_or(0)).filter_map(|k| path(arr.GetItemAt(k).ok()?)).collect();
    }
    if fv.ItemCount(SVGIO_SELECTION).unwrap_or(0) == 0 {
        paths = fv.GetFolder::<IShellItem>().ok().and_then(path).into_iter().collect();
    }
    if paths.is_empty() {
        _ = MessageBeep(MB_ICONWARNING);
        return;
    }
    // a held key's repeats keep the format; a new press on the same items while the note shows moves on
    let mut fmt = LAST_COPY.with_borrow(|l| match l {
        Some((p, ps, f, t)) if *p == a && *ps == paths && t.elapsed() < COPY_AGAIN => if repeat { *f } else { f + 1 },
        _ => 0,
    });
    let net = net_drives(&paths, |c| remote_path(&format!("{}:\\", c as char)));
    let web = if net { None } else { web_paths(&paths, || (cloud_roots(), cloud_scoped())) };
    let mut fourth = if net { Fourth::Net } else if web.is_some() { Fourth::Web } else { Fourth::Nothing };
    if fmt > if fourth == Fourth::Nothing { 2 } else { 3 } {
        fmt = 0; // past the last format, or the drive was disconnected (the folder's sync stopped) meanwhile
    }
    // the share is asked only for the format that needs it; a drive without one goes on to the quoted path
    let shared = match fmt {
        3 if net => net_paths(&paths, |c| drive_share(c)),
        3 => web,
        _ => None,
    };
    if fmt == 3 && shared.is_none() {
        (fmt, fourth) = (0, Fourth::Nothing);
    }
    let text = shared.map_or_else(|| copy_text(fmt, &paths), |ps| copy_text(2, &ps));
    if let Err(e) = put_clip(&text, if repeat { 1 } else { CLIP_TRIES }) {
        return clip_failed(e);
    }
    let note = copy_note(KO.load(Ordering::Relaxed), fmt, paths.len(), fourth);
    // every copy restarts the window, repeats too, so it stays in step with the note's deadline
    LAST_COPY.set(Some((a, paths, fmt, Instant::now())));
    app(|x| {
        x.note = Some((note, Instant::now() + COPY_AGAIN));
        x.lost = 0;
    });
    update_status();
}

// The copied files' full paths; none for anything else (an attachment copied right out of Outlook). Clipboard open.
unsafe fn drop_paths() -> Vec<String> {
    let mut srcs = Vec::new();
    if let Ok(h) = GetClipboardData(CF_HDROP.0 as u32) {
        let drop = HDROP(h.0);
        for k in 0..DragQueryFileW(drop, u32::MAX, None) {
            let mut buf = vec![0u16; DragQueryFileW(drop, k, None) as usize + 1];
            let n = DragQueryFileW(drop, k, Some(&mut buf)) as usize;
            srcs.push(String::from_utf16_lossy(&buf[..n]));
        }
    }
    srcs
}

// Copy, cut or link, as the copying program marked its files. Clipboard open.
unsafe fn drop_effect() -> Option<u32> {
    let h = HGLOBAL(GetClipboardData(RegisterClipboardFormatW(w!("Preferred DropEffect"))).ok()?.0);
    let p = GlobalLock(h) as *const u32;
    if p.is_null() {
        return None;
    }
    let effect = *p;
    _ = GlobalUnlock(h);
    Some(effect)
}

pub(crate) unsafe fn clip_files(owner: HWND) -> std::result::Result<Vec<String>, ClipBusy> {
    let _open = clip_open(owner)?;
    Ok(drop_paths())
}

// Plain file copies (Ctrl+C, then Ctrl+V into a folder) run on their own thread, so Grids stays usable.
// Cut, links, virtual items and anything else stay with the shell.
pub(crate) unsafe fn try_paste(a: usize) -> bool {
    let (dst, main) = app(|x| (x.s.paths[a].clone(), x.main));
    // a pane still on the last session's folder: the shell pastes into the folder it shows, not the new one
    if !is_fs(&dst) || stale(a) {
        return false;
    }
    // still held after the retries: the shell gets the paste, as before
    let Ok(open) = clip_open(main) else { return false };
    let srcs = drop_paths();
    let effect = drop_effect();
    let has = |f: PCWSTR| IsClipboardFormatAvailable(RegisterClipboardFormatW(f)).is_ok();
    let (idlist, fgd) = (has(w!("Shell IDList Array")), has(w!("FileGroupDescriptorW")) || has(w!("FileGroupDescriptor")));
    let has_text = IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_ok();
    let text = text_only(!srcs.is_empty(), idlist, fgd, has_text, clip_private()).then(|| clip_text()).flatten();
    let pic = (text.is_none() && picture_only(!srcs.is_empty(), idlist, fgd, has_text)).then(|| clip_picture()).flatten();
    drop(open); // closed before saving or copying starts: other programs aren't kept off it meanwhile
    match text {
        Some(Ok(t)) if !t.trim().is_empty() => {
            save_text(a, &dst, &t);
            return true;
        }
        Some(Err(e)) => {
            text_failed(&e);
            return true;
        }
        _ => {}
    }
    if let Some(pic) = pic {
        return start_picture(pic, dst);
    }
    let copy = effect.is_none_or(|e| e & DROPEFFECT_MOVE.0 == 0 && e & DROPEFFECT_COPY.0 != 0);
    let Some(rename) = paste_mode(&srcs, &dst).filter(|_| copy) else { return false };
    start_copy(srcs, dst, rename, false)
}

// ---------- Ctrl+Shift+V: go to the path on the clipboard ----------

// Only the start of the text is read: the path is its first line.
const CLIP_PATH_MAX: usize = 8192;

// The clipboard text's first non-blank line, unwrapped from "…", '…' or <…>.
pub(crate) fn clip_line(text: &str) -> &str {
    let mut s = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    for (open, close) in [('"', '"'), ('\'', '\''), ('<', '>')] {
        if s.len() >= 2 && s.starts_with(open) && s.ends_with(close) {
            s = s[1..s.len() - 1].trim();
        }
    }
    s
}

// The clipboard's path candidates, best first: its first non-blank line, unwrapped from "…", '…' or <…>, a file://
// URL turned into its path, %NAME% expanded by `var`, / made \, a bare "C:" made "C:\". The second, if any, also
// drops a trailing ":line" / ":line:col" (a compiler's or a log's) and a closing . , ; : tried only when the first
// isn't there. Empty: not a path (another URL scheme, a sentence with a ':' or with characters no path holds).
// Relative ones stay relative: the caller puts them under the pane's folder and takes them only when there.
pub(crate) fn clip_paths(text: &str, var: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let s = clip_line(text);
    let s = match s.get(..5) {
        Some(p) if p.eq_ignore_ascii_case("file:") => match file_url(&s[5..]) {
            Some(p) => p,
            None => return Vec::new(),
        },
        _ if url_scheme(s) => return Vec::new(),
        _ => s.to_string(),
    };
    let mut s = expand_vars(&s, var).replace('/', "\\");
    let bare = drive_letter(&s).is_some_and(|(_, rest)| rest.is_empty());
    if bare {
        s.push('\\');
    }
    let cut = cut_line_end(&s).to_string();
    let mut out = Vec::new();
    for c in [s, cut] {
        if path_shaped(&c) && !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

// "name:" before anything but a digit ("https:", "mailto:", "Note: …"); a drive letter is one character and
// "main.rs:120" a file with its line.
fn url_scheme(s: &str) -> bool {
    let Some((head, rest)) = s.split_once(':') else { return false };
    head.len() >= 2
        && head.starts_with(|c: char| c.is_ascii_alphabetic())
        && head.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
        && !rest.starts_with(|c: char| c.is_ascii_digit())
}

// What follows "file:": ///C:/a%20b → C:/a b, //server/share → //server/share, //localhost/C:/x → C:/x.
fn file_url(rest: &str) -> Option<String> {
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let path = match rest.strip_prefix("//") {
        Some(r) => match r.split_once('/').unwrap_or((r, "")) {
            (host, p) if host.is_empty() || host.eq_ignore_ascii_case("localhost") => p.to_string(),
            (host, p) => format!("//{host}/{p}"),
        },
        None => rest.trim_start_matches('/').to_string(),
    };
    String::from_utf8(unpercent(path.as_bytes())).ok().filter(|p| !p.is_empty())
}

// Less a trailing ":line" / ":line:col" (and gcc's last ':'), never the drive's colon, then a closing . , ;
fn cut_line_end(s: &str) -> &str {
    let mut t = s.strip_suffix(':').unwrap_or(s);
    for _ in 0..2 {
        match t.rsplit_once(':') {
            Some((head, n)) if head.len() > 1 && !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) => t = head,
            _ => break,
        }
    }
    t.trim_end_matches(['.', ',', ';']).trim_end()
}

// A drive path (C:\…), a share (\\server\…) or a relative one; no ':' past the drive, nothing Windows refuses.
fn path_shaped(p: &str) -> bool {
    let drive = drive_letter(p).is_some_and(|(_, rest)| rest.starts_with('\\'));
    let unc = p.len() > 2 && p.starts_with(r"\\");
    !p.is_empty()
        && p.len() < 32_000
        && (drive || unc || !p.starts_with('\\'))
        && !p.chars().enumerate().any(|(k, c)| c < ' ' || "<>\"|?*".contains(c) || (c == ':' && !(drive && k == 1)))
}

// The clipboard's first copied file (Ctrl+C in a pane or in Explorer), else the start of its text; never text a
// password manager marked to be kept out of clipboard monitors. The clipboard is open only while they are read.
// Ok: a copied file's real path, to be taken as it is; Err: text, still to be read as a path.
// Busy: held by another program past the retries (the guard closes it here, before paste_go probes the disk).
unsafe fn clip_first() -> std::result::Result<Option<std::result::Result<String, String>>, ClipBusy> {
    let _open = clip_open(app(|x| x.main))?;
    let mut got = None;
    if let Ok(h) = GetClipboardData(CF_HDROP.0 as u32) {
        let drop = HDROP(h.0);
        if DragQueryFileW(drop, u32::MAX, None) > 0 {
            let mut buf = vec![0u16; DragQueryFileW(drop, 0, None) as usize + 1];
            let n = DragQueryFileW(drop, 0, Some(&mut buf)) as usize;
            got = Some(Ok(String::from_utf16_lossy(&buf[..n])));
        }
    }
    if got.is_none() && !clip_private() {
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT.0 as u32) {
            let h = HGLOBAL(h.0);
            let p = GlobalLock(h) as *const u16;
            if !p.is_null() {
                let all = std::slice::from_raw_parts(p, (GlobalSize(h) / 2).min(CLIP_PATH_MAX));
                let n = all.iter().position(|&c| c == 0).unwrap_or(all.len());
                got = Some(Err(String::from_utf16_lossy(&all[..n])));
                _ = GlobalUnlock(h);
            }
        }
    }
    Ok(got)
}

// clip_paths' candidates as full paths, a relative one under `cur` (the pane's folder; None: a shell place, left
// out). No disk access: std::path::absolute is GetFullPathNameW, which folds `..`, `.` and doubled \ so the path
// matches the pane's own.
pub(crate) fn full_paths(cands: &[String], cur: Option<&str>) -> Vec<String> {
    let full = |c: &String| {
        let p = if is_rel(c) { Path::new(cur?).join(c) } else { c.into() };
        std::path::absolute(p).ok().map(|p| p.to_string_lossy().into_owned())
    };
    cands.iter().filter_map(full).collect()
}

// Ctrl+Shift+V in a file list: the pane goes to the clipboard's path, a file shown selected in its folder and never
// opened (a browser's "Paste and go", Explorer's "Open file location"). A path that isn't there on a local drive
// opens its nearest folder that is; on a share, "can't open". A share is looked at first (looked), so the window
// doesn't wait for a NAS that is off. A SharePoint / OneDrive link goes to its synced file (cloud_link_local).
pub(crate) unsafe fn paste_go(a: usize) {
    // a copied file's path is real already: no %NAME%, quotes or ":line" to undo in it
    let cands = match clip_first() {
        Ok(Some(Ok(file))) => vec![file],
        Ok(Some(Err(text))) => match clip_paths(&text, |v| std::env::var(v).ok()) {
            none if none.is_empty() => match cloud_link_local(clip_line(&text), || cloud_roots()) {
                Ok(found) => found,
                Err(why) => return fail(why, ""),
            },
            paths => paths,
        },
        Ok(None) => Vec::new(),
        Err(ClipBusy(who)) => return warn(clip_busy_note(KO.load(Ordering::Relaxed), &who)),
    };
    let cur = Some(app(|x| x.s.paths[a].clone())).filter(|c| is_fs(c));
    let paths = full_paths(&cands, cur.as_deref());
    // one look does, both are on the same server; at the last, whose cleaned-up end it won't answer with an odd error
    let Some(last) = paths.last().cloned() else { return fail(Fail::ClipNoPath, "") };
    let miss = cands.last().filter(|c| !is_rel(c)).cloned();
    let go = move || paste_go_now(a, paths, miss);
    if looked(a, &last, Fail::FolderCantOpen, &last, go.clone()) {
        go();
    }
}

// paste_go once the server has answered: pane `a` goes to the first of `paths` that is there. `miss`: the path named
// when none is (None: a relative one, so the text was no path).
unsafe fn paste_go_now(a: usize, paths: Vec<String>, miss: Option<String>) {
    let found = paths.into_iter().find_map(|p| std::fs::metadata(&p).ok().map(|m| (p, m.is_dir())));
    let went = |name: &str| set_note(format!("{}: {name}", tr("Went to the clipboard's path", "클립보드 경로로 이동")));
    match found {
        // the note goes first: a folder that won't open puts show_in_pane's "Can't open" over it
        Some((p, true)) => {
            went(Path::new(&p).file_name().map_or(p.clone(), |n| n.to_string_lossy().into_owned()).as_str());
            show_in_pane(a, p, None);
        }
        Some((p, false)) => {
            let path = Path::new(&p);
            let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else { return fail(Fail::ClipNoPath, "") };
            let name = name.to_string_lossy().into_owned();
            went(&name);
            show_in_pane(a, dir.display().to_string(), Some(name));
        }
        None => {
            let Some(miss) = miss else { return fail(Fail::ClipNoPath, "") };
            // local drives only, so the parent probe never blocks (as go_near)
            let local = miss.get(1..3) == Some(":\\") && matches!(GetDriveTypeW(&HSTRING::from(&miss[..3])), 2 | 3); // DRIVE_REMOVABLE, DRIVE_FIXED
            match local.then(|| near_dir(&miss, |p| std::fs::metadata(p).map(|m| m.is_dir()))).flatten() {
                Some(up) => {
                    warn(match KO.load(Ordering::Relaxed) {
                        true => format!("없는 경로: {miss} · {up} 엶"),
                        false => format!("Not found: {miss} · opened {up}"),
                    });
                    show_in_pane(a, up, None);
                }
                None => fail(Fail::FolderCantOpen, &miss),
            }
        }
    }
}

// ---------- a copied picture pasted as a PNG file ----------

// Only a bare picture: files, virtual files (Outlook attachments) and text (Office copies) stay with the shell.
pub(crate) fn picture_only(has_hdrop_items: bool, has_idlist: bool, has_fgd: bool, has_text: bool) -> bool {
    !(has_hdrop_items || has_idlist || has_fgd || has_text)
}

// ---------- copied text pasted as a .txt file ----------

// Text alone (a picture beside it, as Office copies carry, doesn't count): files and virtual files stay with
// the shell, and so does text a password manager marked to be kept out of clipboard monitors and history.
pub(crate) fn text_only(has_hdrop_items: bool, has_idlist: bool, has_fgd: bool, has_text: bool, private: bool) -> bool {
    has_text && !(has_hdrop_items || has_idlist || has_fgd || private)
}

// ---------- the clipboard read as a list of names (the ⇄ menu's "Select items given in a copied list") ----------

pub(crate) const LIST_TEXT_MAX: usize = 1 << 20; // UTF-16 units of copied text read (2 MB); a list of 10,000 names fits

/// What the clipboard holds to select by: copied files' names (Ctrl+C in a pane or in Explorer), or text.
pub(crate) enum ClipList {
    Files(Vec<String>),
    Text(String),
}

// Every copied file's name (up to LIST_MAX), else the text; never text a password manager marked to be kept out of
// clipboard monitors. None: nothing of the sort. The clipboard is open only while they are read.
pub(crate) unsafe fn clip_list(owner: HWND) -> std::result::Result<Option<ClipList>, ClipBusy> {
    let _open = clip_open(owner)?;
    if let Ok(h) = GetClipboardData(CF_HDROP.0 as u32) {
        let drop = HDROP(h.0);
        let mut names = Vec::new();
        for k in 0..DragQueryFileW(drop, u32::MAX, None).min(LIST_MAX as u32) {
            let mut buf = vec![0u16; DragQueryFileW(drop, k, None) as usize + 1];
            let n = DragQueryFileW(drop, k, Some(&mut buf)) as usize;
            let path = String::from_utf16_lossy(&buf[..n]);
            if let Some(name) = Path::new(&path).file_name() {
                names.push(name.to_string_lossy().into_owned());
            }
        }
        if !names.is_empty() {
            return Ok(Some(ClipList::Files(names)));
        }
    }
    if clip_private() {
        return Ok(None);
    }
    let Ok(h) = GetClipboardData(CF_UNICODETEXT.0 as u32) else { return Ok(None) };
    let h = HGLOBAL(h.0);
    let p = GlobalLock(h) as *const u16;
    if p.is_null() {
        return Ok(None);
    }
    let all = std::slice::from_raw_parts(p, (GlobalSize(h) / 2).min(LIST_TEXT_MAX));
    let n = all.iter().position(|&c| c == 0).unwrap_or(all.len());
    let text = String::from_utf16_lossy(&all[..n]);
    _ = GlobalUnlock(h);
    Ok(Some(ClipList::Text(text)))
}

// "ExcludeClipboardContentFromMonitorProcessing" present, or "CanIncludeInClipboardHistory" set to 0. Clipboard open.
unsafe fn clip_private() -> bool {
    if IsClipboardFormatAvailable(RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"))).is_ok() {
        return true;
    }
    let Ok(h) = GetClipboardData(RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"))) else { return false };
    let h = HGLOBAL(h.0);
    let p = GlobalLock(h) as *const u32;
    if p.is_null() {
        return false;
    }
    let no = GlobalSize(h) >= 4 && p.read_unaligned() == 0;
    _ = GlobalUnlock(h);
    no
}

pub(crate) const TEXT_MAX: usize = 64 << 20;

// CF_UNICODETEXT up to its first NUL (GlobalSize rounds up, so what follows it is padding). Clipboard open.
// None = unreadable; Err = too big to save.
unsafe fn clip_text() -> Option<std::result::Result<String, String>> {
    let h = HGLOBAL(GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?.0);
    let size = GlobalSize(h);
    if size > TEXT_MAX {
        return Some(Err(format!("{} MB > {} MB", size >> 20, TEXT_MAX >> 20)));
    }
    let p = GlobalLock(h) as *const u16;
    if p.is_null() {
        return None;
    }
    let all = std::slice::from_raw_parts(p, size / 2);
    let n = all.iter().position(|&c| c == 0).unwrap_or(all.len());
    let text = String::from_utf16_lossy(&all[..n]);
    _ = GlobalUnlock(h);
    Some(Ok(text))
}

// Characters Windows refuses in a file name.
pub(crate) const NOT_IN_NAMES: &str = "\\/:*?\"<>|";

// The file's name: the first non-blank line, characters Windows refuses turned to spaces, runs of spaces made
// one, cut to 40 characters, no '.' or ' ' at the end. Blank or a reserved device name (rename_rules::reserved_name:
// CON, COM1, COM¹, CONIN$, … also before a '.') gives "Clipboard text 2026-11-26 153012". Then " (k)" from the second try on, and ".txt".
pub(crate) fn text_name(ko: bool, text: &str, t: &SYSTEMTIME, k: u32) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let mut stem = String::new();
    let mut len = 0;
    for c in line.chars() {
        if len == 40 {
            break;
        }
        let space = c.is_whitespace() || c.is_control() || NOT_IN_NAMES.contains(c);
        if space && (stem.is_empty() || stem.ends_with(' ')) {
            continue;
        }
        stem.push(if space { ' ' } else { c });
        len += 1;
    }
    let stem = stem.trim_end_matches(['.', ' ']);
    let stem = if stem.is_empty() || crate::rename_rules::reserved_name(stem) {
        let head = if ko { "클립보드 텍스트" } else { "Clipboard text" };
        format!("{head} {:04}-{:02}-{:02} {:02}{:02}{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
    } else {
        stem.to_string()
    };
    let n = if k >= 2 { format!(" ({k})") } else { String::new() };
    format!("{stem}{n}.txt")
}

// As Shift+F7: a new file (UTF-8, line breaks as copied, never over an existing one), listed, selected and in rename.
unsafe fn save_text(a: usize, dst: &str, text: &str) {
    let (ko, now) = (KO.load(Ordering::Relaxed), GetLocalTime());
    match save_unique(Path::new(dst), |k| text_name(ko, text, &now, k), text.as_bytes()) {
        Ok(name) => {
            let full = Path::new(dst).join(name).to_string_lossy().into_owned();
            let wide = HSTRING::from(full.as_str());
            SHChangeNotify(SHCNE_CREATE, SHCNF_PATHW, Some(wide.as_ptr() as _), None);
            rename_soon((a, full, 40, None));
        }
        Err(e) => text_failed(&e.to_string()),
    }
}

unsafe fn text_failed(why: &str) {
    _ = MessageBeep(MB_ICONWARNING);
    let what = tr("Couldn't save the clipboard text: ", "클립보드 글을 저장하지 못했습니다: ");
    MessageBoxW(Some(app(|x| x.main)), &HSTRING::from(format!("{what}{why}")), w!("Grids"), MB_ICONWARNING);
}

pub(crate) enum Pic {
    Png(Vec<u8>),
    Dib(Vec<u8>),
}

// The clipboard's "PNG" bytes (Snipping Tool, browsers: keeps transparency), else its CF_DIB. Clipboard open.
unsafe fn clip_picture() -> Option<Pic> {
    let bytes = |fmt: u32| {
        let h = HGLOBAL(GetClipboardData(fmt).ok()?.0);
        let p = GlobalLock(h) as *const u8;
        if p.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(p, GlobalSize(h)).to_vec();
        _ = GlobalUnlock(h);
        Some(v)
    };
    if let Some(mut png) = bytes(RegisterClipboardFormatW(w!("PNG"))).filter(|b| b.starts_with(b"\x89PNG\r\n\x1a\n")) {
        // GlobalSize rounds up: drop the padding after the IEND chunk
        if let Some(i) = png.windows(4).rposition(|w| w == b"IEND").filter(|i| i + 8 <= png.len()) {
            png.truncate(i + 8);
        }
        return Some(Pic::Png(png));
    }
    bytes(CF_DIB.0 as u32).map(Pic::Dib)
}

// A CF_DIB as a .bmp file: BITMAPFILEHEADER + the DIB. None when the header or palette is cut short.
pub(crate) fn dib_to_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    let u32_at = |i: usize| Some(u32::from_le_bytes(dib.get(i..i + 4)?.try_into().ok()?));
    let size = u32_at(0)? as usize;
    let bits = u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?);
    let (compression, used) = (u32_at(16)?, u32_at(32)? as usize);
    if size < 40 {
        return None;
    }
    let colors = if used > 0 { used } else if bits <= 8 { 1 << bits } else { 0 };
    let masks = if size == 40 && compression == 3 { 12 } else { 0 }; // BI_BITFIELDS after a plain BITMAPINFOHEADER
    let off = colors.checked_mul(4)?.checked_add(size + masks)?;
    if off >= dib.len() {
        return None;
    }
    let mut bmp = Vec::with_capacity(14 + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&u32::try_from(14 + dib.len()).ok()?.to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&(14 + off as u32).to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

// "Clipboard image 2026-10-21 153012.png", " (k)" from the second try on.
pub(crate) fn image_name(ko: bool, t: &SYSTEMTIME, k: u32) -> String {
    let head = if ko { "클립보드 이미지" } else { "Clipboard image" };
    let n = if k >= 2 { format!(" ({k})") } else { String::new() };
    format!("{head} {:04}-{:02}-{:02} {:02}{:02}{:02}{n}.png", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

// Writes `bytes` under the first free name_of(1..=999); never replaces a file. Returns the name used.
pub(crate) fn save_unique(dir: &Path, name_of: impl Fn(u32) -> String, bytes: &[u8]) -> std::io::Result<String> {
    use std::io::{ErrorKind, Write};
    for k in 1..=999 {
        let name = name_of(k);
        let path = dir.join(&name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                if let Err(e) = f.write_all(bytes) {
                    drop(f);
                    _ = std::fs::remove_file(&path); // only the file just created
                    return Err(e);
                }
                return Ok(name);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

// The status line shows this on its next tick (set by the worker, taken by update_status).
pub(crate) static SAVED: Mutex<Option<String>> = Mutex::new(None);
// The SAVED note now waiting says something failed: the status line shows it in the warning chip (put_warn).
pub(crate) static SAVED_WARN: AtomicBool = AtomicBool::new(false);

// A worker's note for the status line, in the warning chip when `warn`; set under SAVED's lock so the two go together.
pub(crate) fn save_note(text: String, warn: bool) {
    if warn {
        off_drop();
    }
    let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
    SAVED_WARN.store(warn, Ordering::SeqCst);
    *saved = Some(text);
}

// Encodes and saves on a worker thread; the panes, views, focus and selection are left alone
// (the view lists the new file itself). False = the thread didn't start.
pub(crate) unsafe fn start_picture(pic: Pic, dst: String) -> bool {
    let ko = KO.load(Ordering::Relaxed);
    let job = std::thread::Builder::new().spawn(move || {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let png = match pic {
            Pic::Png(b) => Ok(b),
            Pic::Dib(d) => dib_to_bmp(&d).ok_or_else(|| tr("unreadable picture", "읽을 수 없는 그림").to_string()).and_then(|b| to_png(&b).map_err(|e| e.message())),
        };
        let now = GetLocalTime();
        match png.and_then(|b| save_unique(Path::new(&dst), |k| image_name(ko, &now, k), &b).map_err(|e| e.to_string())) {
            Ok(name) => *SAVED.lock().unwrap_or_else(|e| e.into_inner()) = Some(if ko { format!("{name} 저장함") } else { format!("Saved {name}") }),
            Err(e) => {
                let what = tr("Couldn't save the clipboard picture: ", "클립보드 그림을 저장하지 못했습니다: ");
                MessageBoxW(None, &HSTRING::from(format!("{what}{e}")), w!("Grids"), MB_ICONWARNING);
            }
        }
        if com {
            CoUninitialize();
        }
    });
    let Ok(job) = job else { return false };
    keep_job(job);
    true
}

// A .bmp file's bytes re-encoded as PNG with WIC, all in memory.
unsafe fn to_png(bmp: &[u8]) -> Result<Vec<u8>> {
    let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
    let input = SHCreateMemStream(Some(bmp)).ok_or_else(|| Error::from(E_OUTOFMEMORY))?;
    let src = wic.CreateDecoderFromStream(&input, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
    let out = SHCreateMemStream(None).ok_or_else(|| Error::from(E_OUTOFMEMORY))?;
    let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
    enc.Initialize(&out, WICBitmapEncoderNoCache)?;
    let (mut frame, mut props) = (None, None);
    enc.CreateNewFrame(&mut frame, &mut props)?;
    let frame = frame.ok_or_else(|| Error::from(E_FAIL))?;
    frame.Initialize(props.as_ref())?;
    frame.WriteSource(&src, std::ptr::null())?;
    frame.Commit()?;
    enc.Commit()?;
    let mut len = 0u64;
    out.Seek(0, STREAM_SEEK_END, Some(&mut len))?;
    out.Seek(0, STREAM_SEEK_SET, None)?;
    let mut png = vec![0u8; len as usize];
    let mut read = 0u32;
    out.Read(png.as_mut_ptr().cast(), len as u32, Some(&mut read)).ok()?;
    png.truncate(read as usize);
    Ok(png)
}

pub(crate) fn keep_job(job: std::thread::JoinHandle<()>) {
    JOBS.with_borrow_mut(|j| {
        j.retain(|j| !j.is_finished());
        j.push(job);
    });
}

// One of them still runs. Wider than COPYING: printing, or a look through a folder, isn't Busy but ends when Grids closes.
pub(crate) fn jobs_running() -> bool {
    JOBS.with_borrow(|j| j.iter().any(|j| !j.is_finished()))
}

// ---------- copies to one disk go one at a time (TeraCopy, Total Commander's F2 queue, FreeFileSync) ----------

// View menu switch (grids.ini queue_copies=), read by the workers: they can't use app().
pub(crate) static QUEUE_ON: AtomicBool = AtomicBool::new(true);
// start_copy's jobs in the order they were asked for.
static QUEUE: Mutex<Vec<Queued>> = Mutex::new(Vec::new());
static QUEUE_TURN: Condvar = Condvar::new();
static QUEUE_NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) struct Queued {
    pub(crate) id: u64,
    pub(crate) key: String,   // the drive or share it writes to
    pub(crate) started: bool, // one let through with the switch off still runs when it comes back on: not waiting
    pub(crate) label: String, // turn_label's, for the recent notes menu
}

fn queue() -> std::sync::MutexGuard<'static, Vec<Queued>> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

// What a copy waits on: the drive or share it writes to (vol_key, no disk call: a dead share can't stall the UI).
// None = never waits, nor holds others up: not a drive or share, or a move within one volume (a rename, done at once).
pub(crate) fn queue_key(srcs: &[String], dst: &str, mv: bool) -> Option<String> {
    let key = vol_key(dst)?;
    (!(mv && srcs.iter().all(|s| vol_key(s).as_deref() == Some(key.as_str())))).then_some(key)
}

// A job waits while one asked for before it writes to the same drive or share.
pub(crate) fn must_wait(ahead: &[Queued], key: &str) -> bool {
    ahead.iter().any(|j| j.key == key)
}

// The jobs in the line waiting their turn (with the switch off none waits; one already started isn't).
fn waiting_in(line: &[Queued], on: bool) -> impl Iterator<Item = &Queued> {
    line.iter().enumerate().filter(move |(k, j)| on && !j.started && must_wait(&line[..*k], &j.key)).map(|(_, j)| j)
}

pub(crate) fn queued_in(line: &[Queued], on: bool) -> usize {
    waiting_in(line, on).count()
}

// Takes those of `ids` still waiting out of the line: how many. One started or gone meanwhile is left alone.
pub(crate) fn cancel_in(line: &mut Vec<Queued>, on: bool, ids: &[u64]) -> usize {
    let off: Vec<u64> = waiting_in(line, on).map(|j| j.id).filter(|id| ids.contains(id)).collect();
    line.retain(|j| !off.contains(&j.id));
    off.len()
}

// The waiting jobs' numbers and labels, in their order, for the recent notes menu.
pub(crate) fn waiting_jobs() -> Vec<(u64, String)> {
    waiting_in(&queue(), QUEUE_ON.load(Ordering::Relaxed)).map(|j| (j.id, j.label.clone())).collect()
}

// Cancelled under the lock Turn::wait marks a start under: a job either starts or is cancelled, never both.
pub(crate) fn cancel_waiting(ids: &[u64]) -> usize {
    let n = cancel_in(&mut queue(), QUEUE_ON.load(Ordering::Relaxed), ids);
    QUEUE_TURN.notify_all();
    n
}

// A job in the recent notes menu, "Copy 12 items → Backup": `what` in English and Korean, {n} the items.
pub(crate) fn turn_label(ko: bool, what: (&str, &str), n: usize, dst: &str) -> String {
    let (what, n) = if ko { (what.1, format!("{n}개")) } else { (what.0, items_en(n)) };
    format!("{} → {}", what.replace("{n}", &n), short_name(dst))
}

// For the status line: jobs waiting now.
pub(crate) fn queued() -> usize {
    queued_in(&queue(), QUEUE_ON.load(Ordering::Relaxed))
}

// A job's place in the line, taken on the UI thread (so the order is the order asked). Let go however the job ends
// (done, failed, cancelled, a panic, the thread not starting), so the next one on that disk starts.
pub(crate) struct Turn(u64);

impl Turn {
    pub(crate) fn take(key: String, label: String) -> Turn {
        let id = QUEUE_NEXT.fetch_add(1, Ordering::Relaxed);
        queue().push(Queued { id, key, started: false, label });
        Turn(id)
    }

    // Blocks the worker until nothing before it writes to its disk, or the switch is turned off. Then marked
    // started, so the switch turned back on doesn't count it as waiting. False: cancelled meanwhile, not to be run.
    #[must_use]
    pub(crate) fn wait(&self) -> bool {
        let mut line = queue();
        while QUEUE_ON.load(Ordering::Relaxed) && self.blocked(&line) {
            line = QUEUE_TURN.wait(line).unwrap_or_else(|e| e.into_inner());
        }
        line.iter_mut().find(|j| j.id == self.0).map(|j| j.started = true).is_some()
    }

    // One asked for before it writes to the same disk (switch aside).
    fn blocked(&self, line: &[Queued]) -> bool {
        line.iter().position(|j| j.id == self.0).is_some_and(|me| must_wait(&line[..me], &line[me].key))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        queue().retain(|j| j.id != self.0);
        QUEUE_TURN.notify_all();
    }
}

// Jobs waiting now, this one too, when it has to wait for its turn; 0 = it starts now.
pub(crate) fn turn_waits(turn: Option<&Turn>) -> usize {
    turn.map_or(0, |t| {
        let line = queue();
        let on = QUEUE_ON.load(Ordering::Relaxed);
        if on && t.blocked(&line) { queued_in(&line, on) } else { 0 }
    })
}

// The switch flipped (View menu): turned off, every waiting job starts now.
pub(crate) fn set_queue(on: bool) {
    QUEUE_ON.store(on, Ordering::Relaxed);
    let _line = queue(); // a worker between its look and its wait still hears this
    QUEUE_TURN.notify_all();
}

// Said (and read out) when a job has to wait: `n` jobs waiting, this one too, and where to cancel it.
pub(crate) fn wait_text(n: usize) -> String {
    tr("Starts when the copy before it ends · {n} waiting · cancel: Ctrl+Shift+I", "앞의 복사가 끝나면 시작합니다 · 대기 {n}개 · 취소: Ctrl+Shift+I").replace("{n}", &n.to_string())
}

// What a copy starts from: file paths, or items with no file path (on a phone or camera, inside a ZIP), each as its
// whole PIDL's bytes. The latter are only ever copied.
pub(crate) enum Srcs {
    Paths(Vec<String>),
    Items(Vec<Vec<u8>>),
}

// Copies (or, with `mv`, moves) `srcs` into `dst` on a worker thread. False = the thread didn't start.
// Once it ends, cancelled in the progress window too (not after an error or a "No" before it starts), the main
// window hears of it: WM_COPY_DONE. Sources gone
// since they were picked (a clipboard list from earlier) are skipped and named there, not a failure of the rest.
// One waiting behind another copy to the same disk says so on the status line.
pub(crate) unsafe fn start_copy(srcs: Vec<String>, dst: String, rename: bool, mv: bool) -> bool {
    match queue_copy(Srcs::Paths(srcs), dst, rename, mv, None) {
        None => false,
        Some(0) => true,
        Some(n) => {
            app(|a| a.note = Some((wait_text(n), Instant::now() + Duration::from_secs(3))));
            update_status();
            true
        }
    }
}

// start_copy without a word: Some(jobs waiting, this one too; 0 = it starts now), None = the thread didn't start.
// `batch`: one of send_all's copies and its place there; how it ended goes only to the batch, which says it for all.
pub(crate) unsafe fn queue_copy(srcs: Srcs, dst: String, rename: bool, mv: bool, batch: Option<(Arc<Batch>, usize)>) -> Option<usize> {
    let busy = Busy::new();
    // the worker can't use app(): the main window is taken here, on the UI thread
    let main = app(|x| x.main.0 as isize);
    // in line now, on the UI thread: the order asked is the order run
    let (paths, n) = match &srcs {
        Srcs::Paths(p) => (&p[..], p.len()),
        Srcs::Items(v) => (&[][..], v.len()),
    };
    let what = if mv { ("Move {n}", "이동 {n}") } else { ("Copy {n}", "복사 {n}") };
    let turn = queue_key(paths, &dst, mv).map(|k| Turn::take(k, turn_label(KO.load(Ordering::Relaxed), what, n, &dst)));
    let waits = turn_waits(turn.as_ref());
    let job = std::thread::Builder::new().spawn(move || {
        let _busy = busy;
        // before CopyRun and the wait: an unanswered question holds no sleep off; Cancel or nothing left lets the
        // turn go at once (dropped with the closure)
        let mut fewer = false; // picked files too big for the drive left out there
        let srcs = match srcs {
            Srcs::Paths(p) => {
                let n = p.len();
                match (fat_check(p, &dst, mv), &batch) {
                    (Ok(p), _) => {
                        fewer = p.len() < n;
                        Srcs::Paths(p)
                    }
                    (Err(why), Some((b, k))) => return b.tell(*k, why.map_or(Landed::Cancelled, |_| Landed::Not(too_big(b.ko)))),
                    (Err(None), None) => return off_drop(),
                    (Err(Some(text)), None) => {
                        _ = MessageBeep(MB_ICONWARNING);
                        return save_note(text, true);
                    }
                }
            }
            // shortcut: no FAT32 size check without paths (Windows' own error box comes instead), read the items' sizes if it matters
            items => items,
        };
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let (res, start) = {
            let _run = CopyRun::new(); // no idle sleep meanwhile (waiting too); let go before a failure waits on its message box
            // let go here too: a failure's unanswered message box must not hold up the next copy to this disk
            let _turn = turn;
            // cut off from here on, waiting too (power gone, Grids killed): the next start asks to copy the rest
            let _log = match &srcs {
                Srcs::Paths(p) if !mv && !rename => log_copy(p, &dst),
                _ => None,
            };
            let go = _turn.as_ref().is_none_or(Turn::wait);
            // the time taken counts from the real start, not from the wait before it
            let start = Instant::now();
            (if go { run_copy(&srcs, &dst, rename, mv) } else { Err(ERROR_CANCELLED.to_hresult().into()) }, start)
        };
        match res {
            Ok((aborted, n, missing, seen)) => {
                let first_missing = missing.first().map_or(String::new(), |m| mid_cut(&short_name(m), 40));
                // only when the engine says something didn't go: its per-item codes differ by Windows version
                let left = if aborted { seen.left() } else { Vec::new() };
                // a skip before a cancel stays a skip: only a cancel code in the source it stopped in is the cancel's own
                let fail = seen.fail.clone().filter(|_| !left.is_empty()).map(|(p, hr)| {
                    let skip = is_cancel(hr) && seen.top(&p) != seen.cur;
                    (p, if skip { COPYENGINE_S_USER_IGNORED } else { hr })
                });
                let first_left = fail.as_ref().map(|f| &f.0).or(left.first()).map_or(String::new(), |p| mid_cut(&short_name(p), 40));
                let picked = if left.is_empty() { Vec::new() } else { seen.tops.into_iter().flatten().collect() };
                let (why, cancelled) = (fail.map(|f| f.1), seen.cancelled);
                let (to, dir, arrived) = (short_name(&dst), seen.dst, seen.arrived.into_iter().collect());
                let done = CopyDone { mv, n, to, aborted, missing: missing.len(), first_missing, took: start.elapsed(), left, first_left, why, cancelled, picked, marked: false, dir, arrived };
                if let Some((b, k)) = &batch {
                    b.tell(*k, done.landed(b.ko, fewer));
                } else {
                    COPY_DONE.lock().unwrap_or_else(|e| e.into_inner()).push(done);
                    // Grids already closing: the post just fails (JOBS are joined after the message loop)
                    _ = PostMessageW(Some(HWND(main as _)), WM_COPY_DONE, WPARAM(0), LPARAM(0));
                }
            }
            Err(e) => {
                off_drop(); // before the box below: it may stand unanswered
                if let Some((b, k)) = &batch {
                    // no box: it would hold the batch's one notice up, once per folder
                    b.tell(*k, if is_cancel(e.code()) { Landed::Cancelled } else { Landed::Not(why_text(b.ko, e.code(), false)) });
                } else if !is_cancel(e.code()) {
                    let what = if mv { tr("Moving failed: ", "이동하지 못했습니다: ") } else { tr("Copying failed: ", "복사하지 못했습니다: ") };
                    let text = HSTRING::from(format!("{what}{}", e.message()));
                    MessageBoxW(None, &text, w!("Grids"), MB_ICONWARNING);
                }
            }
        }
        if com {
            CoUninitialize();
        }
    });
    let Ok(job) = job else { return None };
    keep_job(job);
    Some(waits)
}

// No owner window: the progress and conflict dialogs belong to the worker thread.
// Ok((aborted, handed over, not found, what the engine said of each)): aborted = done, but something was skipped
// or cancelled on the way (a cancel in the progress window too); the count is of the sources the copy engine got,
// the paths of the ones no longer found apart.
pub(crate) unsafe fn run_copy(srcs: &Srcs, dst: &str, rename: bool, mv: bool) -> Result<(bool, usize, Vec<String>, Seen)> {
    let (op, n, missing, seen) = run_op_skip(srcs, dst, rename, mv)?;
    let aborted = seen.cancelled || op.is_some_and(|op| op.GetAnyOperationsAborted().map_or(true, |b| b.as_bool()));
    Ok((aborted, n, missing, seen))
}

// ---------- what a copy left behind (TeraCopy's failed list, FreeFileSync's error list) ----------

// What the copy engine said, folded as it goes (not every file kept: a folder can hold 100,000): per picked source,
// by its file system path (None = it has none, never judged), whether it arrived and whether it or anything inside
// it failed or was skipped; the first such path and its code; the source being worked on when a cancel came.
#[derive(Default)]
pub(crate) struct Seen {
    pub(crate) tops: Vec<Option<String>>,
    done: Vec<bool>,
    bad: Vec<bool>,
    pub(crate) fail: Option<(String, HRESULT)>,
    cur: Option<usize>,
    pub(crate) cancelled: bool,
    pub(crate) dst: String, // the target folder's path as the shell spells it; "" = it has none
    pub(crate) arrived: std::collections::HashSet<String>, // the new items right in it, whole paths in lower case (Ctrl+J)
}

impl Seen {
    pub(crate) fn new(tops: Vec<Option<String>>) -> Seen {
        let n = tops.len();
        Seen { tops, done: vec![false; n], bad: vec![false; n], ..Default::default() }
    }
    // The picked source `path` is or is inside: from the one being worked on onward (the engine goes in order), so
    // thousands of picked files aren't each looked through from the start.
    fn top(&self, path: &str) -> Option<usize> {
        let has = |k: usize| self.tops[k].as_deref().is_some_and(|t| crate::nav::under(path, t).is_some());
        let (n, from) = (self.tops.len(), self.cur.unwrap_or(0));
        (0..n).map(|i| (from + i) % n).find(|&k| has(k))
    }
    // Pre…Item: `path` is being worked on.
    pub(crate) fn pre(&mut self, path: &str) {
        if let Some(k) = self.top(path) {
            self.cur = Some(k);
        }
    }
    // Post…Item: how `path` went.
    pub(crate) fn post(&mut self, path: &str, hr: HRESULT) {
        let Some(k) = self.top(path) else { return };
        if hr.is_err() || hr == COPYENGINE_S_USER_IGNORED {
            self.bad[k] = true;
            self.fail.get_or_insert_with(|| (path.to_string(), hr));
        } else if self.tops[k].as_deref().and_then(|t| crate::nav::under(path, t)).is_some_and(|rest| rest.trim_matches('\\').is_empty()) {
            self.done[k] = true;
        }
    }
    // Post…Item: `made`, the new item as the engine named it ("a (2).txt"), when it went. Only what is right in the
    // target counts, not the files inside a copied folder; past LIST_MAX no list could select them anyway.
    pub(crate) fn arrive(&mut self, made: &str, hr: HRESULT) {
        let here = made.rsplit_once('\\').is_some_and(|(dir, name)| !name.is_empty() && same_dir(dir, &self.dst));
        if here && hr.is_ok() && hr != COPYENGINE_S_USER_IGNORED && self.arrived.len() < LIST_MAX {
            self.arrived.insert(made.to_lowercase());
        }
    }
    // The picked sources that didn't arrive whole: never reached, failed or skipped (themselves or inside them),
    // and after a cancel the one it stopped in.
    pub(crate) fn left(&self) -> Vec<String> {
        let out = |k: usize| !self.done[k] || self.bad[k] || (self.cancelled && self.cur == Some(k));
        (0..self.tops.len()).filter(|&k| out(k)).filter_map(|k| self.tops[k].clone()).collect()
    }
}

// Hears the copy engine on the worker's thread: notes into the Mutex only (no app()), and always says Ok (an Err
// would stop the copy).
#[implement(IFileOperationProgressSink)]
struct CopySink(Arc<Mutex<Seen>>);

impl CopySink {
    fn path(item: Ref<IShellItem>) -> Option<String> {
        item.ok().ok().and_then(|it| unsafe { it.GetDisplayName(SIGDN_FILESYSPATH) }.ok()).map(|p| unsafe { pwstr(p) })
    }
    // The new item, apart from note: a phone's or a ZIP's source has no path, what it became has. None given: not guessed.
    fn made(&self, item: Ref<IShellItem>, hr: HRESULT) {
        if let Some(path) = Self::path(item) {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).arrive(&path, hr);
        }
    }
    fn note(&self, item: Ref<IShellItem>, hr: Option<HRESULT>) {
        let Some(path) = Self::path(item) else { return };
        let mut seen = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match hr {
            Some(hr) => seen.post(&path, hr),
            None => seen.pre(&path),
        }
    }
}

impl IFileOperationProgressSink_Impl for CopySink_Impl {
    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, item: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        self.note(item, None);
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, item: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.note(item, Some(hr));
        self.made(new, hr);
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, item: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        self.note(item, None);
        Ok(())
    }
    fn PostCopyItem(&self, _: u32, item: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        self.note(item, Some(hr));
        self.made(new, hr);
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PostDeleteItem(&self, _: u32, _: Ref<IShellItem>, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> Result<()> {
        Ok(())
    }
}

// A cancel, in the progress window or a conflict dialog.
pub(crate) fn is_cancel(hr: HRESULT) -> bool {
    hr == COPYENGINE_E_USER_CANCELLED || hr == ERROR_CANCELLED.to_hresult()
}

// Why an item didn't go: a skip or cancel said so, anything else in Windows' own words (as the failure box).
// S_USER_IGNORED is always a skip; a cancel code is the cancel only when the copy was cancelled.
pub(crate) fn why_text(ko: bool, hr: HRESULT, cancelled: bool) -> String {
    if hr == COPYENGINE_S_USER_IGNORED || is_cancel(hr) {
        return match (ko, cancelled && hr != COPYENGINE_S_USER_IGNORED) {
            (true, true) => "취소됨",
            (true, false) => "건너뜀",
            (false, true) => "cancelled",
            (false, false) => "skipped",
        }
        .into();
    }
    hr.message().trim().trim_end_matches('.').to_string()
}

// ---------- files a FAT32 drive can't hold, caught before the copy (TeraCopy, Total Commander) ----------

// The biggest file FAT32 holds: its size field is 32 bits, so 4 GiB − 1 bytes.
pub(crate) const FAT32_MAX: u64 = (1 << 32) - 1;
// The look through the folders stops after this many items or this long: then only partly checked.
pub(crate) const FAT_SCAN_MAX: usize = 50_000;
pub(crate) const FAT_SCAN_SECS: u64 = 3;

// The biggest file a volume with this file system takes, when Grids checks it: FAT32 only, by its whole name
// (exFAT, NTFS, ReFS hold far bigger files).
pub(crate) fn fs_file_cap(fs: &str) -> Option<u64> {
    fs.trim().eq_ignore_ascii_case("FAT32").then_some(FAT32_MAX)
}

// A file of `size` bytes doesn't fit under `cap`.
pub(crate) fn over_cap(size: u64, cap: u64) -> bool {
    size > cap
}

// A file over the cap: `top` = picked itself (can be left out), else inside a picked folder.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TooBig {
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) top: bool,
}

#[derive(Debug, PartialEq)]
pub(crate) enum FatPlan {
    Go,                       // nothing over the cap found: as before
    Ask(String, Vec<String>), // the question, and the sources left once the picked files over the cap are out
    NoneLeft(String),         // every item picked is such a file: nothing starts, the status line says why
}

// What to do with `srcs` going to `drive` (file system `fs`) when `big` were found over the cap; `partial` =
// the look was cut short. Pure: the texts for both languages are built here.
pub(crate) fn fat_plan(ko: bool, mv: bool, srcs: &[String], big: &[TooBig], partial: bool, drive: &str, fs: &str) -> FatPlan {
    let Some(first) = big.first() else { return FatPlan::Go };
    let gb = (FAT32_MAX + 1) >> 30;
    let name = format!("{} ({})", mid_cut(&short_name(&first.path), 40), human(first.size));
    let more = big.len() - 1;
    let rest: Vec<String> = srcs.iter().filter(|s| !big.iter().any(|b| b.top && b.path == **s)).cloned().collect();
    if rest.is_empty() {
        let tail = match (ko, more) {
            (true, 0) => String::new(),
            (true, _) => format!(" 외 {more}개"),
            (false, 0) => String::new(),
            (false, _) => format!(", and {more} more"),
        };
        return FatPlan::NoneLeft(match (ko, mv) {
            (true, false) => format!("복사하지 않음: {drive} ({fs})에는 {gb}GB 이상 파일을 넣을 수 없습니다 ({name}{tail}) · exFAT나 NTFS로 포맷하면 넣을 수 있습니다"),
            (true, true) => format!("이동하지 않음: {drive} ({fs})에는 {gb}GB 이상 파일을 넣을 수 없습니다 ({name}{tail}) · exFAT나 NTFS로 포맷하면 넣을 수 있습니다"),
            (false, false) => format!("Nothing copied: {drive} ({fs}) can't hold files of {gb} GB or more ({name}{tail}) · formatting it as exFAT or NTFS lets them fit"),
            (false, true) => format!("Nothing moved: {drive} ({fs}) can't hold files of {gb} GB or more ({name}{tail}) · formatting it as exFAT or NTFS lets them fit"),
        });
    }
    let tops = big.iter().filter(|b| b.top).count();
    let inner = big.len() - tops;
    let mut s = if ko {
        let tail = if more > 0 { format!(" 외 {more}개") } else { String::new() };
        format!("{drive} ({fs})에는 {gb}GB 이상 파일을 넣을 수 없습니다: {name}{tail}.\n\n")
    } else {
        let tail = if more > 0 { format!(" and {more} more") } else { String::new() };
        format!("{drive} ({fs}) can't hold files of {gb} GB or more: {name}{tail}.\n\n")
    };
    let these = match (ko, tops) {
        (true, 1) => "이 파일을".to_string(),
        (true, _) => format!("이 파일 {tops}개를"),
        (false, 1) => "this file".to_string(),
        (false, _) => format!("these {tops} files"),
    };
    s += &match (ko, mv, tops > 0) {
        (true, false, true) => format!("{these} 빼고 나머지를 복사할까요?"),
        (true, true, true) => format!("{these} 빼고 나머지를 이동할까요?"),
        (true, false, false) => "그래도 복사할까요?".to_string(),
        (true, true, false) => "그래도 이동할까요?".to_string(),
        (false, false, true) => format!("Copy the rest without {these}?"),
        (false, true, true) => format!("Move the rest without {these}?"),
        (false, false, false) => "Copy anyway?".to_string(),
        (false, true, false) => "Move anyway?".to_string(),
    };
    if inner > 0 {
        s += &if ko {
            format!("\n폴더 안 파일 {inner}개는 뺄 수 없으니 복사 중 Windows가 물으면 '건너뛰기'를 누르세요.")
        } else {
            format!("\nFiles inside folders ({inner}) can't be left out: choose Skip when Windows asks about them.")
        };
    }
    if partial {
        s += if ko { "\n(폴더가 커서 일부만 확인했습니다.)" } else { "\n(The folders are big: only part of them was checked.)" };
    }
    s += if ko {
        "\n\n드라이브를 exFAT나 NTFS로 포맷하면 넣을 수 있습니다(포맷하면 드라이브 안의 내용은 지워집니다)."
    } else {
        "\n\nFormatting the drive as exFAT or NTFS lets them fit (formatting erases what is on it)."
    };
    FatPlan::Ask(s, rest)
}

// The sources worth looking through for a copy to `dst` on the volume `root`: drives and shares only (not shell
// places), and not what is on that same drive-letter volume already (under the cap there; a move is a rename).
pub(crate) fn fat_look<'a>(srcs: &'a [String], dst: &str, root: &str) -> Vec<&'a String> {
    let here = (root.trim_end_matches('\\').len() == 2).then(|| vol_key(dst)).flatten();
    srcs.iter().filter(|s| is_fs(s) && (here.is_none() || vol_key(s) != here)).collect()
}

// The volume `path` is on: (its root, its file system name). None: a share or mapped network drive (never asked, it
// could hang), a shell place, or Windows couldn't say.
unsafe fn volume_fs(path: &str) -> Option<(String, String)> {
    use windows::Win32::Storage::FileSystem::{GetVolumeInformationW, GetVolumePathNameW};
    if path.get(1..3) != Some(":\\") || GetDriveTypeW(&HSTRING::from(&path[..3])) == 4 {
        return None; // DRIVE_REMOTE
    }
    let mut root = [0u16; 512];
    GetVolumePathNameW(&HSTRING::from(path), &mut root).ok()?;
    let root = String::from_utf16_lossy(&root[..root.iter().position(|&c| c == 0)?]);
    let mut fs = [0u16; 64];
    GetVolumeInformationW(&HSTRING::from(root.as_str()), None, None, None, None, Some(&mut fs)).ok()?;
    let fs = String::from_utf16_lossy(&fs[..fs.iter().position(|&c| c == 0)?]);
    Some((root, fs))
}

// The volume `dst` is on, when Grids checks it: (its root, its file system name, the cap). None = not checked:
// volume_fs' None, or a file system with no cap here.
pub(crate) unsafe fn fat_volume(dst: &str) -> Option<(String, String, u64)> {
    let (root, fs) = volume_fs(dst)?;
    let cap = fs_file_cap(&fs)?;
    Some((root, fs, cap))
}

// A file system that keeps dates in local time (hours_off): FAT12/16 ("FAT") and FAT32; exFAT notes the time zone too.
pub(crate) fn local_times(fs: &str) -> bool {
    ["FAT", "FAT32"].iter().any(|f| fs.trim().eq_ignore_ascii_case(f))
}

pub(crate) fn on_fat(path: &str) -> bool {
    unsafe { volume_fs(path) }.is_some_and(|(_, fs)| local_times(&fs))
}

// Files over `cap` under `srcs`: links and junctions not followed, online-only files not downloaded (the size
// comes from the folder listing). A source or folder that can't be read is passed over (the copy says so itself).
// Cut short (true) after FAT_SCAN_MAX items or FAT_SCAN_SECS, each item checked.
fn fat_scan(srcs: &[&String], cap: u64) -> (Vec<TooBig>, bool) {
    let deadline = Instant::now() + Duration::from_secs(FAT_SCAN_SECS);
    let (mut big, mut dirs, mut seen) = (Vec::new(), Vec::new(), 0usize);
    let over = |seen: usize| seen > FAT_SCAN_MAX || Instant::now() > deadline;
    for s in srcs {
        seen += 1;
        if over(seen) {
            return (big, true);
        }
        let Ok(m) = std::fs::symlink_metadata(s.as_str()) else { continue };
        if m.file_type().is_symlink() {
            continue;
        }
        if m.is_dir() {
            dirs.push(PathBuf::from(s.as_str()));
        } else if over_cap(m.len(), cap) {
            big.push(TooBig { path: s.to_string(), size: m.len(), top: true });
        }
    }
    while let Some(d) = dirs.pop() {
        let Ok(list) = std::fs::read_dir(&d) else { continue };
        for e in until_err(list, &mut false) {
            seen += 1;
            if over(seen) {
                return (big, true);
            }
            let Ok(t) = e.file_type() else { continue };
            if t.is_symlink() {
                continue;
            }
            if t.is_dir() {
                dirs.push(e.path());
            } else if let Ok(m) = e.metadata() {
                if over_cap(m.len(), cap) {
                    big.push(TooBig { path: e.path().to_string_lossy().into_owned(), size: m.len(), top: false });
                }
            }
        }
    }
    (big, false)
}

// On the copy's worker, before it waits its turn: to a FAT32 drive, files it can't hold are named first.
// Ok(sources to copy): as given, or without the picked files over the cap; Err = nothing to do: None = cancelled,
// Some(why) = every item picked is such a file. Anything unsure goes as before.
unsafe fn fat_check(srcs: Vec<String>, dst: &str, mv: bool) -> std::result::Result<Vec<String>, Option<String>> {
    let Some((root, fs, cap)) = fat_volume(dst) else { return Ok(srcs) };
    let look = fat_look(&srcs, dst, &root);
    if look.is_empty() {
        return Ok(srcs);
    }
    let (big, partial) = fat_scan(&look, cap);
    let drive = root.trim_end_matches('\\');
    match fat_plan(KO.load(Ordering::Relaxed), mv, &srcs, &big, partial, drive, &fs) {
        FatPlan::Go => Ok(srcs),
        FatPlan::NoneLeft(text) => Err(Some(text)),
        FatPlan::Ask(text, rest) => {
            // "copy" alone would read as all of them when some are left out
            let yes = match (rest.len() < srcs.len(), mv) {
                (true, false) => tr("&Yes, copy the rest", "나머지만 복사(&Y)"),
                (true, true) => tr("&Yes, move the rest", "나머지만 이동(&Y)"),
                (false, false) => tr("&Yes, copy anyway", "그래도 복사(&Y)"),
                (false, true) => tr("&Yes, move anyway", "그래도 이동(&Y)"),
            };
            ask_do(None, "Grids", &text, yes, tr2(NO_CANCEL), true, false).then_some(rest).ok_or(None)
        }
    }
}

// ---------- a finished copy / move says so (TeraCopy, a browser's "download complete") ----------

pub(crate) const WM_COPY_DONE: u32 = WM_APP + 56; // a start_copy is over; the details stay in COPY_DONE

#[derive(Default)]
pub(crate) struct CopyDone {
    pub(crate) mv: bool,
    pub(crate) n: usize,     // items handed to the copy (not the files inside folders, nor the ones not found)
    pub(crate) to: String,   // the folder's short name
    pub(crate) aborted: bool, // some skipped, or the rest cancelled: no count is claimed then (unless `left` says)
    pub(crate) missing: usize, // picked, but no longer found when the copy started: skipped
    pub(crate) first_missing: String, // the first of those by its (cut) name
    pub(crate) took: Duration,
    pub(crate) left: Vec<String>,  // of the items handed over, the ones that didn't arrive whole (only when aborted)
    pub(crate) first_left: String, // the first failed or skipped path by its (cut) name, else the first of `left`
    pub(crate) why: Option<HRESULT>, // that failure's code
    pub(crate) cancelled: bool,    // cancelled in the progress window
    pub(crate) picked: Vec<String>, // all the items handed over, when some are `left` (the source pane's check)
    pub(crate) marked: bool,       // `left` is selected in the source pane now
    pub(crate) dir: String,        // the target folder's whole path (Seen::dst)
    pub(crate) arrived: Vec<String>, // what is new right in it (Seen::arrived)
}

// The last copy or move something arrived from, for Ctrl+J (this run only).
pub(crate) struct Arrived {
    pub(crate) mv: bool,
    pub(crate) dir: String,
    pub(crate) items: Vec<String>, // whole paths in lower case, never empty
}

impl CopyDone {
    // nothing arrived, as done_text says it: the user's own act, no warning colour and no flash
    fn plain_cancel(&self) -> bool {
        self.cancelled && self.missing == 0 && self.left.len() == self.n
    }

    // sources not found were skipped, or some were left behind
    fn warn(&self) -> bool {
        self.missing > 0 || (!self.left.is_empty() && !self.plain_cancel())
    }

    // As one of a batch's copies. `fewer`: files too big for the drive were left out before it started.
    fn landed(&self, ko: bool, fewer: bool) -> Landed {
        if self.plain_cancel() {
            Landed::Cancelled
        } else if self.aborted {
            Landed::Not(left_why(ko, self).unwrap_or_else(|| if ko { "일부 건너뜀 또는 취소" } else { "some skipped or cancelled" }.into()))
        } else if self.missing > 0 {
            Landed::Not(if ko { "찾을 수 없는 항목 있음" } else { "some items not found" }.into())
        } else if fewer {
            Landed::Not(too_big(ko))
        } else {
            Landed::All
        }
    }
}

// ---------- one selection to several folders at once: one notice for all of them ----------

// How one of the copies ended.
#[derive(Clone, Debug, PartialEq)]
enum Landed {
    All,
    Cancelled,   // before anything arrived
    Not(String), // not everything arrived: why
}

// Shared by the copies send_all starts. A copy lets go of it however it ends (done, failed, cancelled, a panic, the
// thread not starting), so the last one's Drop says it once for all. Dropped on any thread: no app() there.
pub(crate) struct Batch {
    main: isize,
    ko: bool,
    n: usize, // items sent to each folder
    start: Instant,
    got: Mutex<Vec<(String, Landed)>>, // each folder's name; "not copied" until its copy says otherwise
}

impl Batch {
    fn new(main: isize, ko: bool, n: usize, dsts: &[String]) -> Batch {
        let names: Vec<String> = dsts.iter().map(|d| short_name(d)).collect();
        // two folders of one name on different drives: by their whole paths
        let twin = |k: usize| names.iter().filter(|o| same_dir(o, &names[k])).count() > 1;
        let not = if ko { "복사 안 됨" } else { "not copied" };
        let got = (0..dsts.len()).map(|k| (mid_cut(if twin(k) { &dsts[k] } else { &names[k] }, 40), Landed::Not(not.into()))).collect();
        Batch { main, ko, n, start: Instant::now(), got: Mutex::new(got) }
    }

    fn tell(&self, k: usize, how: Landed) {
        self.got.lock().unwrap_or_else(|e| e.into_inner())[k].1 = how;
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        let got = self.got.get_mut().unwrap_or_else(|e| e.into_inner());
        if got.iter().any(|g| g.1 != Landed::All) {
            off_drop();
        }
        let (text, warn) = batch_text(self.ko, self.n, got);
        // said as an unpack's is (copy_done_msg)
        *UNPACK_DONE.lock().unwrap_or_else(|e| e.into_inner()) = Some((text, self.start.elapsed(), warn));
        _ = unsafe { PostMessageW(Some(HWND(self.main as _)), WM_COPY_DONE, WPARAM(0), LPARAM(0)) };
    }
}

fn too_big(ko: bool) -> String {
    if ko { "FAT32에 너무 큰 파일 빠짐" } else { "files too big for FAT32 left out" }.into()
}

fn items_en(n: usize) -> String {
    if n == 1 { "1 item".into() } else { format!("{n} items") }
}

// (the notice, whether it is a warning): the folders that didn't get everything by name, the first with why.
fn batch_text(ko: bool, n: usize, got: &[(String, Landed)]) -> (String, bool) {
    let k = got.len();
    if got.iter().all(|g| g.1 == Landed::Cancelled) {
        return (if ko { format!("복사 취소됨 → {k}곳 모두") } else { format!("Copy to all {k} folders cancelled") }, false);
    }
    let mut short: Vec<String> = Vec::new();
    for (name, how) in got {
        let why = match how {
            Landed::All => continue,
            Landed::Cancelled if ko => "취소됨",
            Landed::Cancelled => "cancelled",
            Landed::Not(why) => why,
        };
        short.push(if short.is_empty() { format!("{name} ({why})") } else { name.clone() });
    }
    let (ok, names) = (k - short.len(), short.join(", "));
    let text = match (ko, short.is_empty()) {
        (true, true) => format!("복사 끝: {n}개 → {k}곳 모두"),
        (false, true) => format!("Copied {} to all {k} folders", items_en(n)),
        (true, false) => format!("복사 끝: {n}개 → {k}곳 중 {ok}곳 · 다 못 받은 곳: {names}"),
        (false, false) => format!("Copied {} to {ok} of {k} folders · incomplete: {names}", items_en(n)),
    };
    (text, !short.is_empty())
}

// Said when they are on their way: `late` of the `k` folders wait behind another copy to their disk.
fn batch_start_text(ko: bool, n: usize, k: usize, late: usize) -> String {
    match (ko, late) {
        (true, 0) => format!("{n}개를 {k}곳에 복사 시작"),
        (true, _) => format!("{n}개를 {k}곳에 복사 시작 · {late}곳은 앞 복사 뒤에 시작"),
        (false, 0) => format!("Copying {} to {k} folders", items_en(n)),
        (false, _) => format!("Copying {} to {k} folders · {late} start after the copy before", items_en(n)),
    }
}

// a list, so two copies ending together both arrive
static COPY_DONE: Mutex<Vec<CopyDone>> = Mutex::new(Vec::new());
// ended while another app was in front, or the main window minimized / hidden: said on the status line once
// Grids is back (WM_ACTIVATEAPP) or the main window is shown again (WM_SIZE); in the order they ended, with that
// time; true = in the warning chip
static COPY_LATER: Mutex<RecentNotes> = Mutex::new(RecentNotes::new());

// Past NOTE_LOG_MAX the oldest that is no warning goes; a warning only when all are.
fn keep_later(list: &mut RecentNotes, text: String, at: SystemTime, warn: bool) {
    list.push_back((text, at, warn));
    if list.len() > NOTE_LOG_MAX {
        let k = list.iter().position(|n| !n.2).unwrap_or(0);
        list.remove(k);
    }
}

// Which of several finished jobs is shown, by whether each is a warning: the last warning, else the last.
fn later_pick(mut warns: impl DoubleEndedIterator<Item = bool> + ExactSizeIterator) -> Option<usize> {
    let last = warns.len().checked_sub(1);
    warns.rposition(|w| w).or(last)
}

// The note to show (later_pick) with how many others there are, whether it is a warning, and those others for the
// recent notes: merged as log_note does, so the number is that of the lines found there.
fn later_split(ko: bool, mut list: RecentNotes) -> Option<(String, bool, RecentNotes)> {
    let k = later_pick(list.iter().map(|n| n.2))?;
    let (mut text, _, warn) = list.remove(k)?;
    let mut rest = RecentNotes::new();
    for (t, at, w) in list {
        log_note(&mut rest, t, at, w);
    }
    match (rest.len(), ko) {
        (0, _) => {}
        (n, true) => text += &format!(" · 그 밖의 알림 {n}개 (Ctrl+Shift+I)"),
        (1, false) => text += " · 1 other notification (Ctrl+Shift+I)",
        (n, false) => text += &format!(" · {n} other notifications (Ctrl+Shift+I)"),
    }
    Some((text, warn, rest))
}

// Short jobs end before anyone looks away: only these get the taskbar / Windows notification.
pub(crate) const NOTICE_AFTER: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq)]
pub(crate) struct Notice {
    pub(crate) now: bool,     // status line chip now (else kept until Grids is back in front)
    pub(crate) flash: bool,   // taskbar button flashes until Grids is in front
    pub(crate) balloon: bool, // a Windows notification from the notification area icon
}

// `hidden`: the window is off the taskbar (minimized to the notification area). The flash stays even with the
// icon there, so a blocked notification (Focus, Do not disturb) still leaves something; never neither.
pub(crate) fn done_notice(took: Duration, in_front: bool, hidden: bool, tray_on: bool) -> Notice {
    let loud = !in_front && took > NOTICE_AFTER;
    Notice { now: in_front, flash: loud && (!hidden || !tray_on), balloon: loud && tray_on }
}

pub(crate) fn done_text(ko: bool, d: &CopyDone) -> String {
    let m = d.missing;
    // the name last: a Windows notification cuts the end off (utf16_cut), the count stays
    let name = if m > 1 { format!("{}, …", d.first_missing) } else { d.first_missing.clone() };
    if m > 0 && d.n == 0 && !d.aborted {
        return match (ko, d.mv, m) {
            (true, false, 1) => format!("복사하지 않음: 항목을 찾을 수 없음 ({name})"),
            (true, true, 1) => format!("이동하지 않음: 항목을 찾을 수 없음 ({name})"),
            (true, false, _) => format!("복사하지 않음: {m}개 모두 찾을 수 없음 ({name})"),
            (true, true, _) => format!("이동하지 않음: {m}개 모두 찾을 수 없음 ({name})"),
            (false, false, 1) => format!("Nothing copied: the item was not found ({name})"),
            (false, true, 1) => format!("Nothing moved: the item was not found ({name})"),
            (false, false, _) => format!("Nothing copied: none of the {m} items were found ({name})"),
            (false, true, _) => format!("Nothing moved: none of the {m} items were found ({name})"),
        };
    }
    let k = d.left.len();
    let to = &d.to;
    if k > 0 && k == d.n && d.cancelled && m == 0 {
        // nothing arrived: a plain cancel, said short
        return match (ko, d.mv) {
            (true, false) => format!("복사 취소됨 → {to}"),
            (true, true) => format!("이동 취소됨 → {to}"),
            (false, false) => format!("Copy to {to} cancelled"),
            (false, true) => format!("Move to {to} cancelled"),
        };
    }
    let done = if k == 0 { done_head(ko, d) } else { left_head(ko, d) };
    match (m, ko) {
        (0, _) => done,
        (_, true) => format!("{done} · {m}개는 찾을 수 없어 건너뜀 ({name})"),
        (_, false) => format!("{done} · {m} not found, skipped ({name})"),
    }
}

// The finished copy / move alone, before any "not found" part.
fn done_head(ko: bool, d: &CopyDone) -> String {
    let (n, to) = (d.n, &d.to);
    match (ko, d.mv, d.aborted) {
        (true, false, false) => format!("복사 끝: {n}개 → {to}"),
        (true, true, false) => format!("이동 끝: {n}개 → {to}"),
        (true, false, true) => format!("복사 끝 → {to} (일부 건너뜀 또는 취소)"),
        (true, true, true) => format!("이동 끝 → {to} (일부 건너뜀 또는 취소)"),
        (false, false, false) if n == 1 => format!("Copied 1 item to {to}"),
        (false, true, false) if n == 1 => format!("Moved 1 item to {to}"),
        (false, false, false) => format!("Copied {n} items to {to}"),
        (false, true, false) => format!("Moved {n} items to {to}"),
        (false, false, true) => format!("Copy to {to} ended (some skipped or cancelled)"),
        (false, true, true) => format!("Move to {to} ended (some skipped or cancelled)"),
    }
}

// Why the first one left behind was, when that is known.
fn left_why(ko: bool, d: &CopyDone) -> Option<String> {
    d.why.or(d.cancelled.then_some(ERROR_CANCELLED.to_hresult())).map(|hr| why_text(ko, hr, d.cancelled))
}

// Some handed over didn't arrive whole: how many did, how many not, whether they are selected in the source pane,
// and the first by name with why (the name last, as done_text).
fn left_head(ko: bool, d: &CopyDone) -> String {
    let (n, k, to) = (d.n, d.left.len(), &d.to);
    let got = n - k;
    let why = left_why(ko, d).map_or(String::new(), |w| format!(" ({w})"));
    let name = if d.first_left.is_empty() { String::new() } else { format!(": {}{why}", d.first_left) };
    let marked = match (ko, d.marked) {
        (_, false) => "",
        (true, true) => ", 원본에 선택해 둠",
        (false, true) => ", selected in the source",
    };
    match (ko, d.mv) {
        (true, false) => format!("복사 끝: {n}개 중 {got}개 → {to} · {k}개는 복사 안 됨{marked}{name}"),
        (true, true) => format!("이동 끝: {n}개 중 {got}개 → {to} · {k}개는 이동 안 됨{marked}{name}"),
        (false, false) => format!("Copied {got} of {n} to {to} · {k} not copied{marked}{name}"),
        (false, true) => format!("Moved {got} of {n} to {to} · {k} not moved{marked}{name}"),
    }
}

// At most `cap` - 1 UTF-16 units (room for the terminating 0), never half a surrogate pair.
pub(crate) fn utf16_cut(s: &str, cap: usize) -> Vec<u16> {
    let mut w: Vec<u16> = s.encode_utf16().take(cap.saturating_sub(1)).collect();
    if w.last().is_some_and(|c| (0xD800..0xDC00).contains(c)) {
        w.pop();
    }
    w
}

// WM_COPY_DONE on the main window.
pub(crate) unsafe fn copy_done_msg(main: HWND) {
    let mut done: Vec<CopyDone> = std::mem::take(&mut *COPY_DONE.lock().unwrap_or_else(|e| e.into_inner()));
    let unpacked = UNPACK_DONE.lock().unwrap_or_else(|e| e.into_inner()).take(); // its own words (unpack.rs, pack.rs)
    if done.iter().any(|d| d.aborted || d.cancelled || d.missing > 0) || unpacked.as_ref().is_some_and(|u| u.2) {
        off_drop();
    }
    if let Some((i, dir, name)) = PACK_PICK.lock().unwrap_or_else(|e| e.into_inner()).take() {
        pick_later(main, i, dir, name, Duration::from_secs(5)); // the new ZIP selected once the list has it
    }
    // what Ctrl+Shift+Del couldn't delete, or didn't get to, stays selected
    if let Some((picked, left)) = FASTDEL_LEFT.lock().unwrap_or_else(|e| e.into_inner()).take() {
        reselect_left(&picked, &left);
    }
    // Ctrl+J's: a job nothing arrived from (all cancelled or skipped) leaves the one before it
    let last = done.iter().rposition(|d| !d.arrived.is_empty());
    if let Some(d) = last.map(|k| &mut done[k]) {
        let job = Arrived { mv: d.mv, dir: std::mem::take(&mut d.dir), items: std::mem::take(&mut d.arrived) };
        app(|a| a.arrived = Some(Arc::new(job)));
    }
    if !done.is_empty() || unpacked.is_some() {
        ask_space(false); // the drive buttons' bars: the target filled up, a move freed its source
    }
    // for one copy only: a second would undo the first's selection
    if let Some(d) = later_pick(done.iter().map(|d| d.warn())).map(|i| &mut done[i]) {
        // selected first, so the words say so only when it was done; all left (nothing arrived): nothing to pick out
        if !d.left.is_empty() && d.left.len() < d.n {
            d.marked = reselect_left(&d.picked, &d.left);
        }
    }
    let (ko, now) = (KO.load(Ordering::Relaxed), SystemTime::now());
    // the longest of them: a short copy's warning picked over a long unpack still gets the notification
    let mut took = done.iter().filter(|d| !d.plain_cancel()).map(|d| d.took).max().unwrap_or_default();
    let mut all: Vec<(String, bool)> = done.iter().map(|d| (done_text(ko, d), d.warn())).collect();
    if let Some((text, t, warn)) = unpacked {
        took = took.max(t);
        all.push((text, warn));
    }
    let Some(i) = later_pick(all.iter().map(|n| n.1)) else { return };
    let text = all[i].0.clone();
    let beep = done.get(i).map_or(all[i].1, |d| d.missing > 0); // past the copies: the unpack's
    if beep {
        // the status chip goes in 5 s and a short copy has no notification: the beep says to look (not for a skip
        // or cancel the user chose)
        _ = MessageBeep(MB_ICONWARNING);
    }
    let how = done_notice(took, app_in_front(), !IsWindowVisible(main).as_bool(), app(|a| a.tray_on));
    // Grids in front, but by another of its windows (a progress window, the preview) while the main one is
    // minimized or hidden: its status line is not seen, so they stay kept for when it is shown again (WM_SIZE)
    let seen = how.now && !IsIconic(main).as_bool() && IsWindowVisible(main).as_bool();
    // only when said at once: by the time a kept one is, Ctrl+J may go to a later job
    if let Some(k) = last.filter(|_| seen && user_key(VK_J, true, false, false).is_none()) {
        all[k].0 += tr(" · Ctrl+J to show", " · Ctrl+J로 보기");
    }
    {
        let mut later = COPY_LATER.lock().unwrap_or_else(|e| e.into_inner());
        for (t, w) in all {
            keep_later(&mut later, t, now, w);
        }
    }
    if how.now {
        if seen {
            copy_done_back();
            update_status();
        }
        return;
    }
    if how.balloon {
        // the notification is Windows' own window, so still shared: no names in it
        let hidden = app(|a| a.no_capture);
        tray_balloon(main, if hidden { tr("The job has finished", "작업이 끝났습니다") } else { &text });
    }
    if how.flash {
        let f = FLASHWINFO { cbSize: size_of::<FLASHWINFO>() as u32, hwnd: main, dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG, uCount: 0, dwTimeout: 0 };
        _ = FlashWindowEx(&f);
    }
}

// Grids is in front again (WM_ACTIVATEAPP): of the jobs that ended meanwhile one is said on the status line, the
// others go in the recent notes. The list is taken whole, so a second call (WM_SIZE) says nothing again.
pub(crate) unsafe fn copy_done_back() {
    let later = std::mem::take(&mut *COPY_LATER.lock().unwrap_or_else(|e| e.into_inner()));
    let Some((text, warn, rest)) = later_split(KO.load(Ordering::Relaxed), later) else { return };
    if !rest.is_empty() {
        app(|a| {
            for (t, at, w) in rest {
                log_note(&mut a.note_log, t, at, w);
            }
        });
    }
    // the same way as a saved picture: the next status tick shows it
    save_note(text, warn);
}

// Another finished job the main window may not show now (Grids behind, minimized or hidden): said the same way,
// once Grids is back in front.
pub(crate) fn say_when_back(text: String) {
    keep_later(&mut COPY_LATER.lock().unwrap_or_else(|e| e.into_inner()), text, SystemTime::now(), false);
}

// Splits `srcs` into what `probe` made of each and the paths it found gone (file / path not found); any
// other failure (denied, a share not ready) stops there. Each source is looked at once.
pub(crate) fn split_missing<T>(srcs: &[String], mut probe: impl FnMut(&str) -> Result<T>) -> Result<(Vec<T>, Vec<String>)> {
    let (mut found, mut missing) = (Vec::new(), Vec::new());
    for s in srcs {
        match probe(s) {
            Ok(t) => found.push(t),
            Err(e) if crate::nav::gone(e.code()) => missing.push(s.clone()),
            Err(e) => return Err(e),
        }
    }
    Ok((found, missing))
}

// run_op, but a source no longer there is skipped (Explorer's "Skip" for an item it can't find) and handed back
// by path with the count of the rest; none left: no operation at all (nothing to undo either). What the engine said
// of each item comes back too; a cancel while it ran is not an error then, but marked in it. PIDLs aren't looked up
// for missing ones: one that no longer opens (the phone unplugged) fails the whole copy before it starts.
pub(crate) unsafe fn run_op_skip(srcs: &Srcs, dst: &str, rename: bool, mv: bool) -> Result<(Option<IFileOperation>, usize, Vec<String>, Seen)> {
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
    let flags = FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR | FOFX_ADDUNDORECORD;
    op.SetOperationFlags(if rename { flags | FOF_RENAMEONCOLLISION } else { flags })?;
    let to: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(dst), None)?;
    let (items, missing) = match srcs {
        Srcs::Paths(p) => split_missing(p, |s| SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(s), None))?,
        Srcs::Items(ids) => (ids.iter().map(|id| SHCreateItemFromIDList::<IShellItem>(id.as_ptr() as *const ITEMIDLIST)).collect::<Result<Vec<_>>>()?, Vec::new()),
    };
    if items.is_empty() {
        return Ok((None, 0, missing, Seen::default()));
    }
    for item in &items {
        if mv {
            op.MoveItem(item, &to, PCWSTR::null(), None)?;
        } else {
            op.CopyItem(item, &to, PCWSTR::null(), None)?;
        }
    }
    // keyed the way the engine names items back, not as `srcs` is spelled (short names, case, a trailing \)
    let tops = match srcs {
        Srcs::Paths(_) => items.iter().map(|it| it.GetDisplayName(SIGDN_FILESYSPATH).ok().map(|p| pwstr(p))).collect(),
        // none judged, not even those among them with a path: "6 of 9 copied" would count the rest as arrived. So the
        // words stop at "some skipped or cancelled", after a cancel of everything too
        Srcs::Items(_) => vec![None; items.len()],
    };
    let dst = to.GetDisplayName(SIGDN_FILESYSPATH).map(|p| pwstr(p)).unwrap_or_default();
    let seen = Arc::new(Mutex::new(Seen { dst, ..Seen::new(tops) }));
    let sink: IFileOperationProgressSink = CopySink(seen.clone()).into();
    let cookie = op.Advise(&sink).ok(); // not heard: judged as before, by GetAnyOperationsAborted alone
    let res = op.PerformOperations();
    if let Some(c) = cookie {
        _ = op.Unadvise(c);
    }
    let mut seen = std::mem::take(&mut *seen.lock().unwrap_or_else(|e| e.into_inner()));
    if cookie.is_none() {
        seen = Seen::default();
    }
    match res {
        Err(e) if is_cancel(e.code()) => seen.cancelled = true,
        r => r?,
    }
    Ok((Some(op), items.len(), missing, seen))
}

// run_copy, handing back the operation so the caller can ask whether anything was skipped or cancelled.
pub(crate) unsafe fn run_op(srcs: &[String], dst: &str, rename: bool, mv: bool) -> Result<IFileOperation> {
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
    let flags = FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR | FOFX_ADDUNDORECORD;
    op.SetOperationFlags(if rename { flags | FOF_RENAMEONCOLLISION } else { flags })?;
    let to: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(dst), None)?;
    for s in srcs {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(s), None)?;
        if mv {
            op.MoveItem(&item, &to, PCWSTR::null(), None)?;
        } else {
            op.CopyItem(&item, &to, PCWSTR::null(), None)?;
        }
    }
    op.PerformOperations()?;
    Ok(op)
}

// ---------- ⇄ menu: copy / move to a folder no pane shows ----------

// Menu numbers under "Copy / Move N selected items to": 401… / 501… the favourite and recent folders listed
// (an index into send_targets), 450 / 550 "Choose another folder…". Clear of 1–100, 101–116, 201–216, 301–316,
// 1130+ and 3100+.
pub(crate) const ID_SEND_COPY: usize = 401;
pub(crate) const ID_SEND_MOVE: usize = 501;
pub(crate) const ID_CHOOSE_COPY: usize = 450;
pub(crate) const ID_CHOOSE_MOVE: usize = 550;
pub(crate) const SEND_SLOTS: usize = 40;
// Favourites have no cap of their own; the rest are a "Choose another folder…" away.
pub(crate) const SEND_FAVS: usize = 12;
pub(crate) const SEND_RECENT: usize = 8;

#[derive(Debug, PartialEq)]
pub(crate) enum SendPick {
    To(bool, usize), // (move, index into send_targets)
    Choose(bool),    // move
}

pub(crate) fn send_pick(p: usize) -> Option<SendPick> {
    match p {
        ID_CHOOSE_COPY => Some(SendPick::Choose(false)),
        ID_CHOOSE_MOVE => Some(SendPick::Choose(true)),
        p if (ID_SEND_COPY..ID_SEND_COPY + SEND_SLOTS).contains(&p) => Some(SendPick::To(false, p - ID_SEND_COPY)),
        p if (ID_SEND_MOVE..ID_SEND_MOVE + SEND_SLOTS).contains(&p) => Some(SendPick::To(true, p - ID_SEND_MOVE)),
        _ => None,
    }
}

// same_dir's rule as a key. Letter by letter: str::to_lowercase makes a word's last Σ a ς, so ΟΔΟΣ wouldn't match οδοσ.
pub(crate) fn dir_key(p: &str) -> String {
    p.trim_end_matches('\\').chars().flat_map(char::to_lowercase).collect()
}

// (favourite, folder): favourites then recent folders, file system paths only, none a pane shows now
// (`shown`, the source pane's folder among them) and none twice. Strings only: no disk call, so an
// unreachable share can't stall the menu.
pub(crate) fn send_targets(shown: &[String], favs: &[String], recent: &[String]) -> Vec<(bool, String)> {
    let mut seen: Vec<String> = shown.iter().map(|p| dir_key(p)).collect();
    let mut out = Vec::new();
    for (fav, list, cap) in [(true, favs, SEND_FAVS), (false, recent, SEND_RECENT)] {
        let mut n = 0;
        for p in list.iter().map(|p| p.trim()).filter(|p| is_fs(p)) {
            if n == cap {
                break;
            }
            let key = dir_key(p);
            if !seen.contains(&key) {
                seen.push(key);
                out.push((fav, p.to_string()));
                n += 1;
            }
        }
    }
    out
}

// The selection's paths as into_itself compares them: worked out once per menu, not once per target row.
pub(crate) fn src_keys(srcs: &[String]) -> Vec<String> {
    srcs.iter().map(|s| dir_key(s)).collect()
}

// A selected folder (`keys`, from src_keys) sent into itself or below it: Windows would only say it can't.
pub(crate) fn into_itself(keys: &[String], dst: &str) -> bool {
    let dst = dir_key(dst);
    keys.iter().any(|s| dst.strip_prefix(s.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('\\')))
}

// Some(rename) when the selection can go to `dst`: a file system folder, not into itself, not a move into
// the folder it already sits in. `keys` = src_keys(srcs).
pub(crate) fn send_check(srcs: &[String], keys: &[String], dst: &str, mv: bool) -> Option<bool> {
    if !is_fs(dst) || into_itself(keys, dst) {
        return None;
    }
    send_mode(srcs, dst, mv)
}

// "name<tab>parent", as the recent folders menu shows them; drive and share roots whole. '&' stays a letter.
pub(crate) fn folder_label(p: &str) -> String {
    let path = std::path::Path::new(p);
    let (leaf, parent) = match (path.file_name(), path.parent()) {
        (Some(n), Some(d)) => (n.to_string_lossy().into_owned(), d.display().to_string()),
        _ => (p.to_string(), String::new()),
    };
    format!("{leaf}\t{parent}").replace('&', "&&")
}

// The copy submenu's row under the panes: the selection to every other pane's folder at once (as Excel's Ctrl+Enter
// fills every selected cell). Up only with two or more to go to; not under Move: the originals go to one place.
pub(crate) const ID_COPY_ALL: usize = 561;
pub(crate) const M_COPY_ALL: (&str, &str) = ("&All other panes — {n} folders", "다른 패널 모두 — {n}곳(&A)");

// The (pane, folder) of `panes` that row sends to: on disk, not `here`, not into a selected folder, nothing of the
// selection there already, a folder two panes show only once. `keys` = src_keys(srcs). Strings only, as send_targets.
pub(crate) fn all_targets<'a>(srcs: &[String], keys: &[String], here: &str, panes: impl Iterator<Item = (usize, &'a str)>) -> Vec<(usize, String)> {
    let mut seen = vec![dir_key(here)];
    let mut out = Vec::new();
    for (k, p) in panes {
        let key = dir_key(p);
        if !seen.contains(&key) && send_check(srcs, keys, p, false) == Some(false) {
            seen.push(key);
            out.push((k, p.to_string()));
        }
    }
    out
}

// Copies `srcs` to each of `dsts` (all_targets'), every one a copy of its own: its place in its disk's line, its
// conflict window, its Ctrl+Z step. "Again" stays with the last single folder.
pub(crate) unsafe fn send_all(srcs: Vec<String>, dsts: Vec<String>) {
    let (ko, n) = (KO.load(Ordering::Relaxed), srcs.len());
    let batch = Arc::new(Batch::new(app(|a| a.main.0 as isize), ko, n, &dsts));
    let start = |(k, dst)| queue_copy(Srcs::Paths(srcs.clone()), dst, false, false, Some((batch.clone(), k)));
    let waits: Vec<usize> = dsts.into_iter().enumerate().filter_map(start).collect();
    if waits.is_empty() {
        return; // no thread started: the batch says so as it goes
    }
    let text = batch_start_text(ko, n, waits.len(), waits.iter().filter(|&&w| w > 0).count());
    app(|a| a.note = Some((text, Instant::now() + Duration::from_secs(3))));
    update_status();
}

// ⇄ menu's top row "Again: Copy / Move N selected items → folder" (Office's F4, vim's '.'): the selection to the
// folder the menu last sent one to, this run only. Clear of 401–440, 450, 501–540, 550 and 601–616.
pub(crate) const ID_AGAIN: usize = 560;
pub(crate) const M_AGAIN_COPY: (&str, &str) = ("Again: Copy {n} selected items  (&.)\t→ {to}", "다시: 선택한 {n}개 복사(&.)\t→ {to}");
pub(crate) const M_AGAIN_MOVE: (&str, &str) = ("Again: Move {n} selected items  (&.)\t→ {to}", "다시: 선택한 {n}개 이동(&.)\t→ {to}");
// its name where neither the count nor the folder is known (a user's key in the shortcut list)
pub(crate) const M_AGAIN_ANY: (&str, &str) = ("Again: copy or move to the last folder sent to  (&.)", "다시: 방금 보낸 폴더로 복사·이동(&.)");

// The "Again" row for `last` (move, folder) with the selection `srcs` (`keys` = src_keys) in folder `here`:
// None = not shown (nothing sent yet, a shell place, or the folder this pane shows); Some(false) = grey (a move
// where the items already sit, a folder into itself). Strings only: an unreachable share can't stall the menu.
pub(crate) fn again_row(last: Option<&(bool, String)>, here: &str, srcs: &[String], keys: &[String]) -> Option<bool> {
    let (mv, dst) = last?;
    if srcs.is_empty() || !is_fs(dst) || same_dir(dst, here) {
        return None;
    }
    Some(send_check(srcs, keys, dst, *mv).is_some())
}

// Starts the copy / move and says where in the status line. False = not sent (the caller beeps).
pub(crate) unsafe fn send_elsewhere(srcs: Vec<String>, dst: &str, mv: bool) -> bool {
    let Some(rename) = send_check(&srcs, &src_keys(&srcs), dst, mv) else { return false };
    let n = srcs.len();
    send_now(Srcs::Paths(srcs), n, dst, rename, mv)
}

// An unreadable selection in folder `here` can still be copied: not the Recycle Bin's, and `copyable` (asked only
// then: a phone may be slow to say). Empty or over SEND_MAX never.
pub(crate) fn items_ok(why: &Pick, here: &str, copyable: impl FnOnce() -> bool) -> bool {
    *why == Pick::Unreadable && !here.eq_ignore_ascii_case(RECYCLE_BIN) && copyable()
}

// Where such items can go from `here`: a folder on disk, not `here` nor inside it (a ZIP's own folders read as paths).
pub(crate) fn items_to(here: &str, dst: &str) -> bool {
    is_fs(dst) && !into_itself(&[dir_key(here)], dst)
}

// `dst` holds `here` but is no folder on disk: the ZIP `here` is inside, or a folder of that ZIP. The disk is asked
// only when `dst` is above `here`.
pub(crate) fn up_in_zip(here: &str, dst: &str, is_dir: impl FnOnce() -> bool) -> bool {
    into_itself(&[dir_key(dst)], here) && !is_dir()
}

// Every item of the array can be copied. The answer is in the flags: a partial match is S_FALSE, no error.
// ALLITEMS: without it Windows looks at the first 16 only.
pub(crate) unsafe fn all_copyable(arr: &IShellItemArray) -> bool {
    arr.GetAttributes(SIATTRIBFLAGS_AND | SIATTRIBFLAGS_ALLITEMS, SFGAO_CANCOPY).is_ok_and(|f| f.0 & SFGAO_CANCOPY.0 != 0)
}

// Every item of the array as its whole PIDL, or None: never a partial list.
pub(crate) unsafe fn item_ids(arr: &IShellItemArray) -> Option<Vec<Vec<u8>>> {
    (0..arr.GetCount().ok()?).map(|k| pidl_bytes(&arr.GetItemAt(k).ok()?)).collect()
}

// send_elsewhere for a selection with no file paths, copied only. False = nothing sent.
pub(crate) unsafe fn send_items(arr: Option<&IShellItemArray>, here: &str, dst: &str) -> bool {
    if !items_to(here, dst) || up_in_zip(here, dst, || std::path::Path::new(dst).is_dir()) {
        return false;
    }
    let Some(ids) = arr.and_then(|a| item_ids(a)) else { return false };
    let n = ids.len();
    send_now(Srcs::Items(ids), n, dst, false, false)
}

// The checked `srcs` (`n` of them) on their way, said in the status line.
unsafe fn send_now(srcs: Srcs, n: usize, dst: &str, rename: bool, mv: bool) -> bool {
    let Some(waits) = queue_copy(srcs, dst.to_string(), rename, mv, None) else { return false };
    app(|a| a.last_send = Some((mv, dst.to_string()))); // the ⇄ menu's "Again" row
    let text = if mv { tr("Moving {n} items to {to}", "{n}개 이동 시작 → {to}") } else { tr("Copying {n} items to {to}", "{n}개 복사 시작 → {to}") };
    // not "started" while it waits behind another copy to that disk
    let text = if waits > 0 { wait_text(waits) } else { text.replace("{n}", &n.to_string()).replace("{to}", &short_name(dst)) };
    app(|a| a.note = Some((text, Instant::now() + Duration::from_secs(3))));
    update_status();
    true
}

// "Choose another folder…": Windows' folder picker over the main window, opening at `start`.
// Ok(None) = cancelled.
pub(crate) unsafe fn choose_folder(owner: HWND, start: &str, mv: bool) -> Result<Option<String>> {
    let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
    // NOCHANGEDIR: picking a USB folder must not make it Grids' working folder (that drive could not be ejected)
    dlg.SetOptions(dlg.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR)?;
    let title = if mv { tr("Choose the folder to move to", "이동할 폴더 고르기") } else { tr("Choose the folder to copy to", "복사할 폴더 고르기") };
    _ = dlg.SetTitle(&HSTRING::from(title));
    if is_fs(start) {
        if let Ok(at) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(start), None) {
            _ = dlg.SetFolder(&at);
        }
    }
    match dlg.Show(Some(owner)) {
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
        r => r?,
    }
    Ok(Some(pwstr(dlg.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_retry_bounds() {
        // never opens: every try made, a wait between each and none after the last (9 × 25 ms at most)
        let (mut opens, mut sleeps) = (0, 0);
        assert!(!retry_open(|| { opens += 1; false }, || sleeps += 1, CLIP_TRIES));
        assert_eq!((opens, sleeps), (10, 9));
        assert!(CLIP_WAIT * sleeps <= Duration::from_millis(250));
        // opens on the third: stops there
        let (mut opens, mut sleeps) = (0, 0);
        assert!(retry_open(|| { opens += 1; opens == 3 }, || sleeps += 1, CLIP_TRIES));
        assert_eq!((opens, sleeps), (3, 2));
        // a held key's repeat: one try, no wait
        let (mut opens, mut sleeps) = (0, 0);
        assert!(!retry_open(|| { opens += 1; false }, || sleeps += 1, 1));
        assert_eq!((opens, sleeps), (1, 0));
    }

    // Items with no file path: when the ⇄ menu offers their copy, and where to.
    #[test]
    fn items_without_paths() {
        let phone = r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#vid_04e8\SID-{10001}\DCIM";
        for (why, here, can, want) in [
            (Pick::Unreadable, phone, true, true),
            (Pick::Unreadable, r"C:\x\a.zip", true, true),
            (Pick::Unreadable, phone, false, false), // Control Panel and the like
            (Pick::Unreadable, RECYCLE_BIN, true, false),
            (Pick::Empty, phone, true, false),
            (Pick::TooMany, phone, true, false),
        ] {
            assert_eq!(items_ok(&why, here, || can), want, "{why:?} {here} {can}");
        }
        // nothing is asked of the device unless the answer matters
        assert!(!items_ok(&Pick::Empty, phone, || panic!()));
        for (here, dst, want) in [
            (phone, r"D:\Photos", true),
            (phone, r"\\nas\share", true),
            (phone, phone, false),
            (phone, THIS_PC, false),
            (r"C:\x\a.zip", r"C:\x", true),
            (r"C:\x\a.zip", r"C:\x\a.zip2", true),
            (r"C:\x\a.zip", r"c:\X\A.zip\", false),
            (r"C:\x\a.zip", r"C:\x\a.zip\sub", false),
        ] {
            assert_eq!(items_to(here, dst), want, "{here} -> {dst}");
        }
        // up from inside a ZIP: a real folder is fine, the ZIP itself (a file) isn't
        for (here, dst, dir, want) in [
            (r"C:\x\a.zip\sub", r"c:\X\a.zip", false, true),
            (r"C:\x\a.zip\sub\deep", r"C:\x\a.zip\sub", false, true),
            (r"C:\x\a.zip\sub", r"C:\x", true, false),
            (r"C:\x\a.zip\sub", r"C:\", true, false),
        ] {
            assert_eq!(up_in_zip(here, dst, || dir), want, "{here} -> {dst}");
        }
        assert!(!up_in_zip(phone, r"D:\Photos", || panic!())); // not above: the disk isn't asked
    }

    #[test]
    fn copy_path_formats() {
        let v = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let ps = v(&[r"C:\My Files\a b.txt", r"C:\", r"D:\x\folder\", r"\\srv\share"]);
        for (fmt, want) in [
            (0, "\"C:\\My Files\\a b.txt\"\r\n\"C:\\\"\r\n\"D:\\x\\folder\\\"\r\n\"\\\\srv\\share\""),
            (1, "a b.txt\r\nC:\\\r\nfolder\r\nshare"),
            (2, "C:\\My Files\\a b.txt\r\nC:\\\r\nD:\\x\\folder\\\r\n\\\\srv\\share"),
        ] {
            assert_eq!(copy_text(fmt, &ps), want, "format {fmt}");
        }
        assert_eq!(name_of("D:"), "D:");
        assert_eq!(copy_text(1, &v(&[r"C:\a.txt"])), "a.txt");
    }

    #[test]
    fn copy_path_network_address() {
        let v = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let share = |c: u8| match c {
            b'Z' => Some(r"\\nas\team".to_string()),
            b'Y' => Some(r"\\nas\pub\".to_string()),
            _ => None,
        };
        let cases: [(&[&str], Option<&[&str]>); 8] = [
            (&[r"Z:\"], Some(&[r"\\nas\team"])),
            (&[r"Z:\a\b c.txt"], Some(&[r"\\nas\team\a\b c.txt"])),
            (&[r"z:\a"], Some(&[r"\\nas\team\a"])),
            (&[r"Y:\", r"Y:\a"], Some(&[r"\\nas\pub", r"\\nas\pub\a"])),
            (&[r"\\srv\x\a", r"Z:\a"], Some(&[r"\\srv\x\a", r"\\nas\team\a"])),
            (&[r"\\srv\x\a"], None), // nothing to change
            (&[r"Z:\a", r"C:\a"], None),
            (&[r"X:\a"], None),
        ];
        for (from, want) in cases {
            assert_eq!(net_paths(&v(from), share), want.map(v), "{from:?}");
        }
        let mut asked = Vec::new();
        let got = net_paths(&v(&[r"Z:\a", r"z:\b", r"Y:\c", r"Z:\d"]), |c| {
            asked.push(c);
            share(c)
        });
        assert_eq!((got.map(|g| g.len()), asked), (Some(4), b"ZY".to_vec()));

        let remote = |c: u8| c >= b'X';
        assert!(net_drives(&v(&[r"Z:\a", r"y:\b", r"\\srv\x"]), remote));
        assert!(!net_drives(&v(&[r"Z:\a", r"C:\b"]), remote));
        assert!(!net_drives(&v(&[r"\\srv\x"]), remote));
    }

    // Web addresses only when every path has one; a \\server path never has the registry read.
    #[test]
    fn copy_path_web_address() {
        let v = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let synced = || (vec![("https://co.sharepoint.com/sites/T/Docs/".to_string(), r"C:\Co\T".to_string())], v(&[r"C:\Co\T\Part"]));
        let both = v(&["https://co.sharepoint.com/sites/T/Docs/a%20b.txt", "https://co.sharepoint.com/sites/T/Docs"]);
        assert_eq!(web_paths(&v(&[r"C:\Co\T\a b.txt", r"c:\co\t"]), synced), Some(both));
        assert_eq!(web_paths(&v(&[r"C:\Co\T\a.txt", r"C:\Other\b.txt"]), synced), None);
        assert_eq!(web_paths(&v(&[r"C:\Co\T\a.txt", r"C:\Co\T\Part\b.txt"]), synced), None);
        assert_eq!(web_paths(&v(&[r"C:\Co\T\a.txt", r"\\srv\x"]), || panic!("registry read")), None);
    }

    // A cancelled job's wait ends with false and the one behind it still gets its turn. Keys of its own: the line
    // is shared with the other tests.
    #[test]
    fn cancel_waiting_job() {
        let take = |key: &str| Turn::take(key.into(), String::new());
        let (a, other) = (take("cancel-test"), take("cancel-test-other"));
        assert!(a.wait());
        let (b, c) = (take("cancel-test"), take("cancel-test"));
        assert_eq!(cancel_waiting(&[a.0, other.0, u64::MAX]), 0); // running, alone on its disk, no such job
        let id = b.0;
        let worker = std::thread::spawn(move || b.wait());
        assert_eq!(cancel_waiting(&[id]), 1);
        assert!(!worker.join().unwrap());
        assert_eq!(cancel_waiting(&[id]), 0);
        assert!(c.blocked(&queue())); // still behind `a`
        drop(a);
        assert_eq!(cancel_waiting(&[c.0]), 0); // its turn has come
        assert!(c.wait() && other.wait());
    }

    #[test]
    fn copy_path_notes() {
        use Fourth::*;
        for (fmt, n, fourth, en, ko) in [
            (0, 1, Nothing, "Copied path · again: name only", "경로 복사함 · 다시 누르면 이름만"),
            (0, 1, Net, "Copied path · again: name only · 4th: network address", "경로 복사함 · 다시 누르면 이름만 · 네 번째는 네트워크 주소"),
            (0, 2, Net, "Copied 2 paths · again: names only · 4th: network addresses", "경로 2개 복사함 · 다시 누르면 이름만 · 네 번째는 네트워크 주소"),
            (1, 1, Net, "Copied name · again: path without quotes", "이름 복사함 · 다시 누르면 따옴표 없는 경로"),
            (2, 1, Nothing, "Copied path without quotes · again: quoted path", "따옴표 없는 경로 복사함 · 다시 누르면 따옴표 붙은 경로"),
            (2, 1, Net, "Copied path without quotes · again: network address", "따옴표 없는 경로 복사함 · 다시 누르면 네트워크 주소"),
            (2, 2, Net, "Copied 2 paths without quotes · again: network addresses", "따옴표 없는 경로 2개 복사함 · 다시 누르면 네트워크 주소"),
            (3, 1, Net, "Copied network address · again: quoted path", "네트워크 주소 복사함 · 다시 누르면 따옴표 붙은 경로"),
            (3, 2, Net, "Copied 2 network addresses · again: quoted paths", "네트워크 주소 2개 복사함 · 다시 누르면 따옴표 붙은 경로"),
            (0, 1, Web, "Copied path · again: name only · 4th: web address", "경로 복사함 · 다시 누르면 이름만 · 네 번째는 웹 주소"),
            (2, 2, Web, "Copied 2 paths without quotes · again: web addresses", "따옴표 없는 경로 2개 복사함 · 다시 누르면 웹 주소"),
            (3, 1, Web, "Copied web address · again: quoted path", "웹 주소 복사함 · 다시 누르면 따옴표 붙은 경로"),
            (3, 2, Web, "Copied 2 web addresses · again: quoted paths", "웹 주소 2개 복사함 · 다시 누르면 따옴표 붙은 경로"),
        ] {
            assert_eq!(copy_note(false, fmt, n, fourth), en);
            assert_eq!(copy_note(true, fmt, n, fourth), ko);
        }
    }

    #[test]
    fn clipboard_busy_notes() {
        assert_eq!(clip_busy_note(false, "Ditto.exe"), "The clipboard is in use by Ditto.exe — try again");
        assert_eq!(clip_busy_note(true, "Ditto.exe"), "클립보드를 Ditto.exe에서 쓰고 있음 — 다시 해 보세요");
        assert_eq!(clip_busy_note(false, ""), "Another program is using the clipboard — try again");
        assert_eq!(clip_busy_note(true, ""), "다른 프로그램이 클립보드를 쓰고 있음 — 다시 해 보세요");
    }

    static CLIP_TEST: Mutex<()> = Mutex::new(()); // the tests on the real clipboard, one at a time
    const COPIED: i32 = 77; // copy_and_exit's exit code: the file was on the clipboard

    // Files copied or cut in a pane outlive Grids. The test exe runs itself: the child copies from a real Explorer
    // view, closes it as a pane is closed and exits; what is left is read here. The first case shows the hand-over is
    // needed: if it fails with the file still there, Windows hands over by itself and clip_hand_over can go.
    #[test]
    fn copied_files_outlive_grids() {
        const JOB: &str = "GRIDS_CLIP_TEST"; // the child's: key, 1 = hands over, folder
        if let Ok(job) = std::env::var(JOB) {
            unsafe { copy_and_exit(job.as_bytes()[0], &job[1..2] == "1", &job[2..]) };
        }
        let _one = CLIP_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("grids-clip-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("복사 a.txt");
        std::fs::write(&file, "a").unwrap();
        let real = |p: &Path| std::fs::canonicalize(p).unwrap(); // TEMP may be a short (8.3) path
        for (key, over) in [('C', false), ('C', true), ('X', true)] {
            unsafe {
                let _open = clip_open(HWND::default()).unwrap();
                EmptyClipboard().unwrap();
            }
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "paste::tests::copied_files_outlive_grids", "--nocapture"])
                .env(JOB, format!("{key}{}{}", over as u8, dir.display()))
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(COPIED), "Ctrl+{key} in the child: {}", String::from_utf8_lossy(&out.stderr));
            let (got, effect) = unsafe {
                let _open = clip_open(HWND::default()).unwrap();
                (drop_paths(), drop_effect())
            };
            let got: Vec<_> = got.iter().map(|p| real(Path::new(p))).collect();
            assert_eq!(got, if over { vec![real(&file)] } else { vec![] }, "Ctrl+{key}, handed over: {over}");
            if over {
                assert_eq!(effect.map(|e| e & DROPEFFECT_MOVE.0 != 0), Some(key == 'X'), "Ctrl+{key}: cut or copied");
            }
        }
        _ = std::fs::remove_dir_all(&dir);
    }

    // Ends as Grids does: no OleUninitialize, the process just exits. The clipboard is only asked whether it has files:
    // reading them would make the shell put the data there.
    unsafe fn copy_and_exit(key: u8, over: bool, dir: &str) -> ! {
        let pump = || {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        };
        let copied = || IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok();
        OleInitialize(None).unwrap();
        let rc = RECT { left: 0, top: 0, right: 400, bottom: 300 };
        let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_POPUP | WS_VISIBLE, 0, 0, rc.right, rc.bottom, None, None, None, None).unwrap();
        let eb: IExplorerBrowser = CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER).unwrap();
        let fs = FOLDERSETTINGS { ViewMode: FVM_DETAILS.0 as u32, fFlags: FWF_NOWEBVIEW.0 as u32 };
        eb.Initialize(h, &rc, Some(&fs)).unwrap();
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(dir), None).unwrap();
        eb.BrowseToObject(&item, SBSP_ABSOLUTE).unwrap();
        // the folder is listed in its own time: the key is pressed again until the file is on the clipboard
        let start = Instant::now();
        while !copied() {
            assert!(start.elapsed() < Duration::from_secs(20), "the view never copied its file");
            std::thread::sleep(Duration::from_millis(50));
            pump();
            let Ok(fv) = eb.GetCurrentView::<IFolderView2>() else { continue };
            if fv.ItemCount(SVGIO_ALLVIEW).unwrap_or(0) != 1 {
                continue;
            }
            let sv: IShellView = fv.cast().unwrap();
            _ = sv.UIActivate(SVUIA_ACTIVATE_FOCUS.0 as u32);
            _ = fv.SelectItem(0, (SVSI_SELECT.0 | SVSI_FOCUSED.0) as u32);
            let mut keys = [0u8; 256];
            keys[VK_CONTROL.0 as usize] = 0x80;
            _ = SetKeyboardState(&keys);
            _ = sv.TranslateAccelerator(&MSG { hwnd: GetFocus(), message: WM_KEYDOWN, wParam: WPARAM(key as usize), lParam: LPARAM(1), ..Default::default() });
            _ = SetKeyboardState(&[0; 256]);
            pump();
        }
        eb.Destroy().unwrap();
        drop(eb);
        _ = DestroyWindow(h);
        pump();
        if over {
            clip_hand_over();
        }
        std::process::exit(COPIED);
    }

    // The real clipboard: held by another thread, clip_open gives up with no name (opened without a window, and in
    // this process); let go while it waits, it opens. Steps by channel, not by timing. Skipped where the clipboard
    // can't be opened at all, or where another thread's hold doesn't keep this one out.
    #[test]
    fn clipboard_open_waits_for_holder() {
        use std::sync::mpsc::channel;
        let _one = CLIP_TEST.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            if OpenClipboard(None).is_err() {
                return;
            }
            _ = CloseClipboard();
        }
        let (held_tx, held_rx) = channel::<bool>();
        let (go_tx, go_rx) = channel::<()>();
        let (gone_tx, gone_rx) = channel::<()>();
        let holder = std::thread::spawn(move || unsafe {
            let ok = OpenClipboard(None).is_ok();
            _ = held_tx.send(ok);
            if ok {
                _ = go_rx.recv();
                _ = CloseClipboard();
            }
            _ = gone_tx.send(());
        });
        if !held_rx.recv().unwrap_or(false) {
            _ = holder.join();
            return;
        }
        unsafe {
            match clip_open_with(HWND::default(), 3, || {}) {
                Ok(open) => {
                    drop(open);
                    _ = go_tx.send(());
                    _ = holder.join();
                    return;
                }
                Err(busy) => assert_eq!(busy, ClipBusy(String::new())),
            }
            let mut first = true;
            let got = clip_open_with(HWND::default(), CLIP_TRIES, || {
                if std::mem::take(&mut first) {
                    _ = go_tx.send(());
                    _ = gone_rx.recv();
                } else {
                    // a real wait between later tries: another test or process opening it for a moment doesn't fail this
                    std::thread::sleep(CLIP_WAIT);
                }
            });
            assert!(got.is_ok(), "the clipboard, let go, should open on the next try");
        }
        _ = holder.join();
    }

    #[test]
    fn done_notice_never_silent_in_back() {
        let long = NOTICE_AFTER + Duration::from_secs(1);
        for took in [Duration::from_secs(1), NOTICE_AFTER, long] {
            for hidden in [false, true] {
                for tray in [false, true] {
                    // in front: the status line now, nothing else
                    let n = done_notice(took, true, hidden, tray);
                    assert_eq!(n, Notice { now: true, flash: false, balloon: false });
                    let n = done_notice(took, false, hidden, tray);
                    assert!(!n.now);
                    if took > NOTICE_AFTER {
                        // something always shows: the flash unless only the icon is left, the notification with an icon
                        assert!(n.flash || n.balloon, "{hidden} {tray}");
                        assert_eq!(n.balloon, tray);
                        assert_eq!(n.flash, !hidden || !tray);
                    } else {
                        assert!(!n.flash && !n.balloon); // short: only said once Grids is back
                    }
                }
            }
        }
        // on the taskbar with an icon too: both, so a blocked notification still leaves the flash
        assert_eq!(done_notice(long, false, false, true), Notice { now: false, flash: true, balloon: true });
    }

    // Jobs ended while away: a warning is shown over the "done"s after it, the others are kept for the recent notes.
    #[test]
    fn later_notes_keep_warnings() {
        let at = |s| SystemTime::UNIX_EPOCH + Duration::from_secs(s);
        let split = |ko, notes: &[(&str, bool)]| {
            let mut l = RecentNotes::new();
            for (k, (t, w)) in notes.iter().enumerate() {
                keep_later(&mut l, t.to_string(), at(k as u64), *w);
            }
            let (text, warn, rest) = later_split(ko, l).unwrap();
            (text, warn, Vec::from(rest))
        };
        assert!(later_split(false, RecentNotes::new()).is_none());
        // one alone: its own words, nothing added
        for ko in [false, true] {
            assert_eq!(split(ko, &[("A", false)]), ("A".to_string(), false, vec![]));
            assert_eq!(split(ko, &[("A", true)]), ("A".to_string(), true, vec![]));
        }
        // a warning, then a success; the other keeps the time it ended
        let (text, warn, rest) = split(false, &[("bad", true), ("ok", false)]);
        assert_eq!((text.as_str(), warn), ("bad · 1 other notification (Ctrl+Shift+I)", true));
        assert_eq!(rest, vec![("ok".to_string(), at(1), false)]);
        // two warnings: the last one, the first still among the others, in the order they ended
        let (text, warn, rest) = split(true, &[("bad", true), ("worse", true), ("ok", false)]);
        assert_eq!((text.as_str(), warn), ("worse · 그 밖의 알림 2개 (Ctrl+Shift+I)", true));
        assert_eq!(rest, vec![("bad".to_string(), at(0), true), ("ok".to_string(), at(2), false)]);
        // successes only: the last
        assert_eq!(split(false, &[("a", false), ("b", false)]).0, "b · 1 other notification (Ctrl+Shift+I)");
        assert_eq!(split(false, &[("a", false), ("b", false), ("c", false)]).0, "c · 2 other notifications (Ctrl+Shift+I)");
        // the number is of lines in the recent notes, where ones differing only in their numbers are one
        let (text, _, rest) = split(false, &[("Copied 3", false), ("Copied 5", false), ("bad", true)]);
        assert_eq!((text.as_str(), rest.len()), ("bad · 1 other notification (Ctrl+Shift+I)", 1));
        // past the cap the successes go, oldest first; a warning only when all are
        let mut l = RecentNotes::new();
        keep_later(&mut l, "bad".into(), at(0), true);
        for k in 0..40 {
            keep_later(&mut l, format!("ok {k}"), at(k), false);
        }
        assert_eq!((l.len(), l[0].0.as_str(), l[1].0.as_str()), (NOTE_LOG_MAX, "bad", "ok 26"));
        for k in 0..NOTE_LOG_MAX {
            keep_later(&mut l, format!("bad {k}"), at(k as u64), true);
        }
        assert!(l.len() == NOTE_LOG_MAX && l.iter().all(|n| n.2) && l[0].0 == "bad 0");
    }

    // POWER_OFF is one for all tests: held by the two that set it or call it off.
    static OFF_TEST: Mutex<()> = Mutex::new(());

    // When the countdown comes, what it does at each look, and what calls it off. Never turn_off itself.
    #[test]
    fn power_off_when_done() {
        let _one = OFF_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let ms = Duration::from_millis;
        for (armed, busy, quiet, due) in [
            (false, false, 60_000, false), // not asked for
            (true, true, 60_000, false),
            (true, false, 0, false), // new work in between starts the wait over
            (true, false, 4_999, false),
            (true, false, 5_000, true),
        ] {
            assert_eq!(off_due(armed, busy, ms(quiet)), due, "{armed} {busy} {quiet}");
        }
        let t = Instant::now();
        let at = |n| t + ms(n);
        assert_eq!(off_since(true, None, None, t), Some(t));
        assert_eq!(off_since(false, Some(t), Some(t), at(300)), None);
        assert_eq!(off_since(true, Some(t), Some(at(300)), at(600)), Some(t));
        assert_eq!(off_since(true, Some(t), Some(t), at(5_100)), Some(t)); // minimized: a late slow tick isn't sleep
        assert_eq!(off_since(true, Some(t), Some(at(300)), at(40_000_000)), Some(at(40_000_000))); // the lid opened
        for (total, gap, step) in [
            (0, 0, OffStep::Left(60)),
            (200, 200, OffStep::Left(60)),
            (1_000, 200, OffStep::Left(59)),
            (59_999, 200, OffStep::Left(1)),
            (60_000, 200, OffStep::Over),
            (30_000, 5_000, OffStep::Slept),
            (40_000_000, 39_990_000, OffStep::Slept), // the lid opened the next day: not Over
        ] {
            assert_eq!(off_step(ms(total), ms(gap)), step, "{total} {gap}");
        }
        assert_eq!(off_head(true, 60), "모두 끝났습니다. 60초 뒤 PC를 끕니다");
        assert_eq!(off_head(false, 60), "Everything is done. The PC turns off in 60 seconds");
        assert!(off_head(false, 1).ends_with("in 1 second"));
        // a warning calls it off, waiting or counting down, and it is said why
        for state in [OFF_ARMED, OFF_COUNTING] {
            POWER_OFF.store(state, Ordering::SeqCst);
            assert!(off_set());
            save_note("failed".into(), true);
            assert!(!off_set() && OFF_WHY.lock().unwrap().take().is_some());
        }
        off_drop(); // not asked for: nothing said
        assert!(!off_set() && OFF_WHY.lock().unwrap().is_none());
    }

    // What counts as a warning: sources not found or left behind, not a plain cancel nor a clean end.
    #[test]
    fn copy_warnings() {
        let d = |missing, left: usize, cancelled| CopyDone { n: 3, missing, left: vec![String::new(); left], cancelled, ..Default::default() };
        assert!(!d(0, 0, false).warn() && !d(0, 3, true).warn());
        assert!(d(1, 0, false).warn() && d(0, 1, false).warn() && d(0, 1, true).warn() && d(0, 3, false).warn() && d(1, 3, true).warn());
    }

    #[test]
    fn done_texts() {
        let d = |mv, n, aborted| CopyDone { mv, n, to: "Backup".into(), aborted, missing: 0, first_missing: String::new(), took: Duration::ZERO, ..Default::default() };
        assert_eq!(done_text(false, &d(false, 12, false)), "Copied 12 items to Backup");
        assert_eq!(done_text(false, &d(false, 1, false)), "Copied 1 item to Backup");
        assert_eq!(done_text(false, &d(true, 3, false)), "Moved 3 items to Backup");
        assert_eq!(done_text(true, &d(false, 12, false)), "복사 끝: 12개 → Backup");
        assert_eq!(done_text(true, &d(true, 12, false)), "이동 끝: 12개 → Backup");
        // skipped or cancelled: no count is claimed
        for ko in [false, true] {
            for mv in [false, true] {
                let t = done_text(ko, &d(mv, 12, true));
                assert!(!t.contains("12") && t.contains("Backup"), "{t}");
            }
        }
    }

    // Sources gone since they were picked: the rest are counted, the gone ones named last; none left says so.
    #[test]
    fn done_texts_not_found() {
        let d = |mv, n, aborted, missing| CopyDone { mv, n, to: "Docs".into(), aborted, missing, first_missing: "report.docx".into(), took: Duration::ZERO, ..Default::default() };
        assert_eq!(done_text(false, &d(false, 3, false, 1)), "Copied 3 items to Docs · 1 not found, skipped (report.docx)");
        assert_eq!(done_text(true, &d(false, 3, false, 1)), "복사 끝: 3개 → Docs · 1개는 찾을 수 없어 건너뜀 (report.docx)");
        assert_eq!(done_text(false, &d(true, 1, false, 2)), "Moved 1 item to Docs · 2 not found, skipped (report.docx, …)");
        assert_eq!(done_text(true, &d(true, 1, false, 2)), "이동 끝: 1개 → Docs · 2개는 찾을 수 없어 건너뜀 (report.docx, …)");
        assert_eq!(done_text(false, &d(false, 0, false, 1)), "Nothing copied: the item was not found (report.docx)");
        assert_eq!(done_text(true, &d(false, 0, false, 1)), "복사하지 않음: 항목을 찾을 수 없음 (report.docx)");
        assert_eq!(done_text(false, &d(true, 0, false, 4)), "Nothing moved: none of the 4 items were found (report.docx, …)");
        assert_eq!(done_text(true, &d(true, 0, false, 4)), "이동하지 않음: 4개 모두 찾을 수 없음 (report.docx, …)");
        for ko in [false, true] {
            for mv in [false, true] {
                // skipped or cancelled as well: still no count claimed, but the not found part stays
                let t = done_text(ko, &d(mv, 12, true, 1));
                assert!(!t.contains("12") && t.contains("Docs") && t.ends_with("(report.docx)"), "{t}");
                // the same count in both languages, the name last
                let (en, ko_t) = (done_text(false, &d(mv, 5, false, 3)), done_text(true, &d(mv, 5, false, 3)));
                assert!(en.contains('5') && ko_t.contains('5') && en.contains('3') && ko_t.contains('3'), "{en} / {ko_t}");
                assert!(en.ends_with("(report.docx, …)") && ko_t.ends_with("(report.docx, …)"));
            }
        }
    }

    // Ctrl+J's items: right in the target only, by the name they got there, once each; not skipped or failed ones.
    #[test]
    fn seen_arrived() {
        let mut s = Seen { dst: r"D:\Backup".into(), ..Default::default() };
        s.arrive(r"D:\Backup\Report (2).docx", S_OK);
        s.arrive(r"d:\backup\REPORT (2).docx", S_OK); // the same one again
        s.arrive(r"D:\Backup\Trip", S_OK);
        s.arrive(r"D:\Backup\Trip\a.jpg", S_OK);
        s.arrive(r"D:\Backup2\x.txt", S_OK);
        s.arrive(r"D:\Backup\skipped.txt", COPYENGINE_S_USER_IGNORED);
        s.arrive(r"D:\Backup\used.txt", ERROR_SHARING_VIOLATION.to_hresult());
        let mut got: Vec<_> = s.arrived.iter().map(String::as_str).collect();
        got.sort();
        assert_eq!(got, [r"d:\backup\report (2).docx", r"d:\backup\trip"]);
        // a drive's root; a target with no path of its own takes nothing
        let mut s = Seen { dst: r"E:\".into(), ..Default::default() };
        s.arrive(r"E:\a.txt", S_OK);
        assert!(s.arrived.contains(r"e:\a.txt"));
        let mut s = Seen::default();
        s.arrive(r"E:\a.txt", S_OK);
        assert!(s.arrived.is_empty());
    }

    // What the copy engine said folds into the picked sources that didn't arrive whole.
    #[test]
    fn seen_left() {
        let tops = || Seen::new(vec![Some(r"C:\a\x.txt".into()), Some(r"C:\a\Dir".into()), Some(r"C:\a\y.txt".into()), None]);
        // all arrived (a folder's own files too): nothing left
        let mut s = tops();
        s.post(r"C:\a\x.txt", S_OK);
        s.post(r"C:\a\dir", S_OK); // the engine's case, not the one picked
        s.post(r"C:\a\Dir\in.txt", S_OK);
        s.post(r"C:\a\y.txt", S_OK);
        assert!(s.left().is_empty() && s.fail.is_none());
        // skipped itself, a file inside a folder failed: both named, the first failure kept
        let used = ERROR_SHARING_VIOLATION.to_hresult();
        let mut s = tops();
        s.post(r"C:\a\x.txt", COPYENGINE_S_USER_IGNORED);
        s.post(r"C:\a\Dir", S_OK);
        s.post(r"C:\a\Dir\in.txt", used);
        s.post(r"C:\a\y.txt", S_OK);
        assert_eq!(s.left(), [r"C:\a\x.txt", r"C:\a\Dir"]);
        assert_eq!(s.fail, Some((r"C:\a\x.txt".to_string(), COPYENGINE_S_USER_IGNORED)));
        // C:\a\Dir2 is not inside C:\a\Dir; nor is another folder's file anything picked
        let mut s = tops();
        s.post(r"C:\a\Dir2", used);
        s.post(r"C:\b\x.txt", used);
        assert!(s.fail.is_none());
        // cancelled inside the folder: it and the one never reached are left, the path-less one never judged
        let mut s = tops();
        s.post(r"C:\a\x.txt", S_OK);
        s.pre(r"C:\a\Dir");
        s.post(r"C:\a\Dir", S_OK);
        s.pre(r"C:\a\Dir\in.txt");
        s.cancelled = true;
        assert_eq!(s.left(), [r"C:\a\Dir", r"C:\a\y.txt"]);
        assert!(Seen::default().left().is_empty());
    }

    // Some left behind: how many arrived, how many not, the first by name with why last; both languages alike.
    #[test]
    fn done_texts_left() {
        let d = |mv, cancelled: bool, marked, left: &[&str]| CopyDone {
            mv,
            n: 9,
            to: "Backup".into(),
            aborted: true,
            left: left.iter().map(|s| s.to_string()).collect(),
            first_left: "report.xlsx".into(),
            why: (!cancelled).then_some(COPYENGINE_S_USER_IGNORED),
            cancelled,
            marked,
            ..Default::default()
        };
        let three = [r"C:\a\1", r"C:\a\2", r"C:\a\3"];
        assert_eq!(done_text(true, &d(false, false, true, &three)), "복사 끝: 9개 중 6개 → Backup · 3개는 복사 안 됨, 원본에 선택해 둠: report.xlsx (건너뜀)");
        assert_eq!(done_text(false, &d(false, false, true, &three)), "Copied 6 of 9 to Backup · 3 not copied, selected in the source: report.xlsx (skipped)");
        assert_eq!(done_text(true, &d(true, true, false, &three)), "이동 끝: 9개 중 6개 → Backup · 3개는 이동 안 됨: report.xlsx (취소됨)");
        assert_eq!(done_text(false, &d(true, true, false, &three)), "Moved 6 of 9 to Backup · 3 not moved: report.xlsx (cancelled)");
        // nothing arrived after a cancel: said short
        let all = [r"C:\a\1"; 9];
        assert_eq!(done_text(true, &d(false, true, false, &all)), "복사 취소됨 → Backup");
        assert_eq!(done_text(false, &d(true, true, false, &all)), "Move to Backup cancelled");
        // the engine said aborted but nothing was found left: as before, no count
        let t = done_text(false, &d(false, false, false, &[]));
        assert_eq!(t, "Copy to Backup ended (some skipped or cancelled)");
        assert_eq!(why_text(true, COPYENGINE_E_USER_CANCELLED, false), "건너뜀");
        assert_eq!(why_text(false, ERROR_CANCELLED.to_hresult(), true), "cancelled");
    }

    // The ⇄ menu's "All other panes" row: which panes' folders it sends to.
    #[test]
    fn all_targets_table() {
        let pick = |sel: &[&str], here: &str, panes: &[&str]| -> Vec<usize> {
            let sel: Vec<String> = sel.iter().map(|s| s.to_string()).collect();
            all_targets(&sel, &src_keys(&sel), here, panes.iter().copied().enumerate()).into_iter().map(|t| t.0).collect()
        };
        let sel = [r"C:\x\Docs", r"C:\x\a.txt"];
        let cases: [(&[&str], &[usize]); 6] = [
            (&[r"E:\", r"F:\Backup", r"\\nas\share"], &[0, 1, 2]),
            (&["::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", r"E:\"], &[1]), // This PC
            (&[r"E:\Backup", r"e:\backup\", r"E:\Backup2"], &[0, 2]),      // one folder in two panes
            (&[r"c:\X\", r"E:\"], &[1]),                                   // the folder they are in
            (&[r"C:\x\docs", r"C:\x\Docs\sub", r"C:\x\Docs2"], &[2]),      // into itself
            (&[], &[]),
        ];
        for (panes, want) in cases {
            assert_eq!(pick(&sel, r"C:\x", panes), want, "{panes:?}");
        }
        // search results: a folder that holds some or all of them already is left out
        assert_eq!(pick(&[r"C:\x\a.txt", r"D:\y\b.txt"], "search-ms:q", &[r"C:\x", r"D:\Y\", r"E:\"]), [2]);
        assert_eq!(pick(&[r"C:\x\a.txt"], "search-ms:q", &[r"C:\x", r"E:\"]), [1]);
    }

    #[test]
    fn batch_texts() {
        let (all, off) = (Landed::All, Landed::Cancelled);
        let not = |why: &str| Landed::Not(why.into());
        let t = |ko, n, got: &[&Landed]| batch_text(ko, n, &["E:", "USB2", "NAS", "Docs"].iter().zip(got).map(|(s, g)| (s.to_string(), (*g).clone())).collect::<Vec<_>>());
        assert_eq!(t(true, 12, &[&all; 4]), ("복사 끝: 12개 → 4곳 모두".into(), false));
        assert_eq!(t(false, 12, &[&all; 4]), ("Copied 12 items to all 4 folders".into(), false));
        assert_eq!(t(false, 1, &[&all; 2]).0, "Copied 1 item to all 2 folders");
        assert_eq!(t(true, 12, &[&all, &not("공간 부족"), &all, &all]), ("복사 끝: 12개 → 4곳 중 3곳 · 다 못 받은 곳: USB2 (공간 부족)".into(), true));
        assert_eq!(t(false, 12, &[&all, &off, &not("no space"), &all]), ("Copied 12 items to 2 of 4 folders · incomplete: USB2 (cancelled), NAS".into(), true));
        // all of them cancelled: the user's own act, no warning
        assert_eq!(t(true, 12, &[&off; 4]), ("복사 취소됨 → 4곳 모두".into(), false));
        assert_eq!(t(false, 12, &[&off; 4]), ("Copy to all 4 folders cancelled".into(), false));
        assert_eq!(batch_start_text(true, 12, 4, 0), "12개를 4곳에 복사 시작");
        assert_eq!(batch_start_text(true, 12, 4, 1), "12개를 4곳에 복사 시작 · 1곳은 앞 복사 뒤에 시작");
        assert_eq!(batch_start_text(false, 1, 4, 0), "Copying 1 item to 4 folders");
        assert_eq!(batch_start_text(false, 12, 4, 2), "Copying 12 items to 4 folders · 2 start after the copy before");
        // what one copy tells the batch
        let d = |missing, left: usize, cancelled, aborted| CopyDone { n: 3, missing, left: vec![String::new(); left], cancelled, aborted, ..Default::default() };
        assert_eq!(d(0, 0, false, false).landed(true, false), all);
        assert_eq!(d(0, 0, false, false).landed(true, true), not("FAT32에 너무 큰 파일 빠짐"));
        assert_eq!(d(0, 3, true, true).landed(true, false), off);
        assert_eq!(d(0, 1, true, true).landed(true, false), not("취소됨"));
        assert_eq!(d(0, 0, false, true).landed(false, false), not("some skipped or cancelled"));
        assert_eq!(d(1, 0, false, false).landed(false, false), not("some items not found"));
        assert_eq!(CopyDone { why: Some(COPYENGINE_S_USER_IGNORED), ..d(0, 1, false, true) }.landed(true, false), not("건너뜀"));
    }

    // However the copies end, the batch says it once, when the last one lets go; one that told nothing (a panic, a
    // thread that didn't start) counts as not copied. With no window the post goes to this thread's own queue.
    #[test]
    fn batch_said_once() {
        let _one = OFF_TEST.lock().unwrap_or_else(|e| e.into_inner()); // dropping the batch runs off_drop
        let said = || unsafe {
            let (mut m, mut n) = (MSG::default(), 0);
            while PeekMessageW(&mut m, None, WM_COPY_DONE, WM_COPY_DONE, PM_REMOVE).as_bool() {
                n += 1;
            }
            n
        };
        assert_eq!(said(), 0); // makes the queue too
        let dsts = [r"E:\Backup", r"F:\backup", r"G:\Docs"].map(String::from);
        let batch = Arc::new(Batch::new(0, true, 12, &dsts));
        for k in [0, 1] {
            let b = batch.clone();
            _ = std::thread::spawn(move || if k == 0 { b.tell(k, Landed::All) }).join(); // the other tells nothing
        }
        batch.tell(2, Landed::All);
        assert_eq!(said(), 0);
        // two folders of one name go by their whole paths
        assert_eq!(batch_text(true, 12, &batch.got.lock().unwrap()), (r"복사 끝: 12개 → 3곳 중 2곳 · 다 못 받은 곳: F:\backup (복사 안 됨)".into(), true));
        drop(batch);
        assert_eq!(said(), 1);
        assert_eq!(said(), 0);
    }

    #[test]
    fn is_cancel_codes() {
        for hr in [COPYENGINE_E_USER_CANCELLED, ERROR_CANCELLED.to_hresult()] {
            assert!(is_cancel(hr), "{hr:?}");
        }
        for hr in [COPYENGINE_S_USER_IGNORED, E_FAIL, ERROR_ACCESS_DENIED.to_hresult(), S_OK] {
            assert!(!is_cancel(hr), "{hr:?}");
        }
    }

    #[test]
    fn split_missing_skips_only_gone() {
        let srcs: Vec<String> = ["a", "gone-file", "b", "gone-dir"].iter().map(|s| s.to_string()).collect();
        let probe = |s: &str| match s {
            "gone-file" => Err(Error::from(HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0))),
            "gone-dir" => Err(Error::from(HRESULT::from_win32(ERROR_PATH_NOT_FOUND.0))),
            "denied" => Err(Error::from(E_ACCESSDENIED)),
            s => Ok(s.to_uppercase()),
        };
        let (found, missing) = split_missing(&srcs, probe).unwrap();
        assert_eq!(found, ["A", "B"]);
        assert_eq!(missing, ["gone-file", "gone-dir"]);
        // all gone: nothing found, no failure
        let (found, missing) = split_missing(&srcs[1..2], probe).unwrap();
        assert!(found.is_empty() && missing == ["gone-file"]);
        // any other failure stops the whole copy as before
        let bad: Vec<String> = ["a", "gone-file", "denied", "b"].iter().map(|s| s.to_string()).collect();
        let mut seen = Vec::new();
        let r = split_missing(&bad, |s| {
            seen.push(s.to_string());
            probe(s)
        });
        assert_eq!(r.err().map(|e| e.code()), Some(E_ACCESSDENIED));
        assert_eq!(seen, ["a", "gone-file", "denied"]); // each looked at once, none after the failure
    }

    #[test]
    fn utf16_cut_keeps_pairs() {
        assert_eq!(utf16_cut("Grids", 64), "Grids".encode_utf16().collect::<Vec<_>>());
        assert_eq!(utf16_cut("abcdef", 4), "abc".encode_utf16().collect::<Vec<_>>());
        // "a😀": a, high, low; room for 2 units would end on the high half: dropped
        assert_eq!(utf16_cut("a😀", 3), vec!['a' as u16]);
        assert_eq!(utf16_cut("a😀", 4).len(), 3);
        assert!(utf16_cut("x", 0).is_empty());
    }
}
