use crate::*;

// ---------- app state ----------
// Single UI thread. Rule: never call into Win32/COM that can re-enter our window procs while inside app().

pub(crate) struct Pane {
    pub(crate) hwnd: HWND,
    pub(crate) eb: IExplorerBrowser,
    pub(crate) cookie: u32,
    pub(crate) disp: String,
    pub(crate) pending: Option<String>, // columns to put on when the next folder shows (session restore, open in)
    pub(crate) settle: Option<(String, u8)>, // columns just put on, and passes left to hold narrow widths (TIMER_SETTLE)
    pub(crate) recover: Option<(String, String)>, // missing folder, parent being opened instead (go_near)
    pub(crate) follow: Option<(String, String)>,  // folder renamed elsewhere, its new name being opened (shell_tick)
    pub(crate) unplugged: Option<(String, bool)>, // folder on a drive that went, This PC opened instead (reached?)
    pub(crate) icon: i32,   // current folder's icon in the system image list, -1 = none (yet)
    pub(crate) ticket: u32, // its lookup (WM_PANE_ICON); 0 = none asked
    pub(crate) slot: Arc<AtomicUsize>, // where it is now (swap_panes moves it); its Explorer callbacks read it
    pub(crate) spin: Option<(Instant, Instant)>, // F5: its up arrow spins as ↻ from .0, stopping on a whole turn at .1
    pub(crate) loading: Option<Instant>, // a move under way since then: its bar flows above the list (load_bar)
    pub(crate) load_framed: bool, // its TIMER_LOAD already ticks frames (set on the first shown tick, not re-armed after)
    // ← / → / ↑ drawn faint with nowhere to go (nav_dim): steps back and forward Grids counts itself, None before the
    // first folder; whether it shows the desktop; browse()'s kind while it runs, then the pending move's kind
    pub(crate) hist: Option<(u32, u32)>,
    pub(crate) root: bool,
    pub(crate) going: Option<Go>,
    pub(crate) moving: Option<Go>,
    pub(crate) wait_first: bool, // made with others at once: its first folder opens in turn (App::load_q)
    pub(crate) pace: FilterPace, // how long the name filter waits after typing (nav.rs filter_wait)
    // a move navigating together must not pass on (its own follow, a tab change, open in from its partner): (unused,
    // the folder being opened). on_nav takes the pair's folders as their new starting point once it opens; another
    // move drops it (rec_step)
    pub(crate) lock_hold: Option<(String, String)>,
    // kept from the last session (sessions_ui.rs load_session_file): it still shows that session's folder while
    // a.s.paths holds the new one, until on_nav (or a failed open, WM_PANE_REDO). `reopen`: sync_panes opens it next.
    pub(crate) stale: bool,
    pub(crate) reopen: bool,
    // back in a folder seen before: the item last selected there, to select again once the list has it (TIMER_SPOT)
    pub(crate) spot: Option<SpotWait>,
    // its list's selected count at the last status tick (update_status): the ✓ chip in its address pill (sel_chip)
    pub(crate) sel: u32,
    // a move under way let go of the names Ctrl+Shift+X hides: failed, the old list is read again (OnNavigationFailed)
    pub(crate) unhid: bool,
}

// A pane's wait to select, in a folder it came back to, the item last selected there (nav.rs spot_tick). Runtime only.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpotWait {
    pub(crate) name: String, // the item's parsing name in that folder
    pub(crate) gen: usize,   // pane_gen when armed: any later move of the pane ends the wait
    pub(crate) until: Instant,
}

// ↓ in a pane's name filter: the wait to select the first item it matches (nav.rs first_tick). Runtime only.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FirstWait {
    pub(crate) h: HWND,                    // the pane's window
    pub(crate) dir: String,                // its folder: another one shown ends the wait
    pub(crate) until: Instant,
    pub(crate) key: Option<(i32, bool)>,   // at the last look through the names: the item count, the re-read taken as over
    pub(crate) hit: Option<(i32, String)>, // what that look found: its index and own name
}

// A pane's watch on a network folder that may send no change notices (nav.rs net_stamped). Runtime only.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct NetWatch {
    pub(crate) path: String,              // the folder the stamps below are of; another one starts over
    pub(crate) round: usize,              // the stamp round last taken: an older round's answer is dropped
    pub(crate) base: Option<NetSample>,   // the last sample taken
    pub(crate) seen: Option<NetSample>,   // a change seen with the list not following yet: checked at the next sample
    pub(crate) refreshed: Option<Instant>, // the last refresh it made (NET_GAP)
}

// One look at a network folder: its last write time, and how many items its list had then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NetSample {
    pub(crate) stamp: u64,
    pub(crate) items: i32,
}

// A folder moved to in the active pane, or its name filter changed there (nav.rs apply_filter): read out (dir_speech)
// once its item count holds still (status.rs say_dir_tick). Runtime only.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SayDir {
    pub(crate) pane: usize,
    pub(crate) path: String,
    pub(crate) n: Option<i32>,        // the count last seen (None: no list yet)
    pub(crate) steady: Instant,       // when that count was first seen
    pub(crate) start: Instant,        // the move's end (on_nav) or the filter's re-read: past DIR_GIVE_UP, the name alone
    pub(crate) hold: Duration,        // from start, how long the old list may still be up: not counted till then
    pub(crate) name: bool,            // the folder's name too; false (only the filter changed): the count alone
    pub(crate) said: Option<Instant>, // a.said then: a note read out since (missing folder, drive gone …) says enough
}

// Two panes navigating together (Ctrl+Shift+Y, nav.rs lock_follow): their slots, and the folders each showed when they
// were last in step. A move in one opens, in the other, its own starting folder moved the same way. Runtime only.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Lock {
    pub(crate) panes: [usize; 2],
    pub(crate) at: [String; 2],
}

// Quick view (Ctrl+Q, nav.rs glance_tick): the folder focused in panes[0] shows in panes[1] without going in, as Total
// Commander's quick view panel. `back`: what panes[1] showed before, put back when it is turned off; `seen`: the folder
// focused at the last look (opened once it stays for two looks); `tried`: the last one opened. Runtime only.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Glance {
    pub(crate) panes: [usize; 2],
    pub(crate) back: String,
    pub(crate) seen: String,
    pub(crate) tried: String,
}

// What sets the name filter's wait in a slow folder (a network share, tens of thousands of items), where every
// apply re-reads the whole folder: like Directory Opus / XYplorer on a network folder, filter once typing pauses.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FilterPace {
    pub(crate) list_ms: Option<u32>, // how long the folder took to open (Pending to Complete); None = not known
    pub(crate) items: Option<u32>,   // items it showed with no filter on; None = not counted yet
    pub(crate) at: Option<Instant>,  // its last filter re-read began then
    pub(crate) slow: bool,           // the wait now armed is the longer one
    pub(crate) deferred: bool,       // that wait was already put off once for a re-read still going
}

// A cloud folder as Explorer's navigation pane registers it (window_ui.rs cloud_regs): name, pinned there, folder
// path (%variables% expanded), DefaultIcon. Only the registration: the folder itself is never looked at.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CloudReg {
    pub(crate) name: String,
    pub(crate) pinned: bool,
    pub(crate) path: String,
    pub(crate) icon: String,
}

// A cloud folder button on the top toolbar: what it was made for, its icon (system image list, -1 = none), the button.
pub(crate) struct Cloud {
    pub(crate) reg: CloudReg,
    pub(crate) ix: i32,
    pub(crate) h: HWND,
}

// A phone or camera under This PC (window_ui.rs device_scan): its parsing path, its name ("" = none given), its
// icon (system image list, -1 = none). Found by a worker; the button only shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DeviceReg {
    pub(crate) parse: String,
    pub(crate) name: String,
    pub(crate) ix: i32,
}

// A device button on the top toolbar: what it was made for, the button.
pub(crate) struct Device {
    pub(crate) reg: DeviceReg,
    pub(crate) h: HWND,
}

// A WSL Linux distribution as its registration under HKCU\…\Lxss gives it (window_ui.rs wsl_regs): its name,
// installed (State 1, or none given), the default one. Only the registry: the distribution is never woken for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct WslReg {
    pub(crate) name: String,
    pub(crate) ready: bool,
    pub(crate) default: bool,
}

// A WSL distribution button on the top toolbar: what it was made for, its icon (system image list, -1 = none), the button.
pub(crate) struct Wsl {
    pub(crate) reg: WslReg,
    pub(crate) ix: i32,
    pub(crate) h: HWND,
}

// A network location Explorer's "Add a network location" left under NetHood (window_ui.rs net_regs): its name, the
// share path its shortcut saves. Only the shortcut is read: the share itself is never looked at for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct NetReg {
    pub(crate) name: String,
    pub(crate) path: String,
}

// A network location button on the top toolbar: what it was made for, the button.
pub(crate) struct Net {
    pub(crate) reg: NetReg,
    pub(crate) h: HWND,
}

// F11's full screen: the window as it was before (window_ui.rs toggle_full), put back on the way out and saved
// meanwhile in its place (ini_now), so grids.ini never holds the full screen rect.
#[derive(Clone, Copy)]
pub(crate) struct FullSaved {
    pub(crate) wp: WINDOWPLACEMENT, // its placement; showCmd says maximized
    pub(crate) style: i32,          // GWL_STYLE before the caption and frame came off
    pub(crate) was_max: bool,
    pub(crate) arranged: Option<RECT>, // snapped to a half or quarter: that rect (workspace coordinates)
}

// Tab in an address bar (`edit`): the text it put there and every fill it found (the box's text, the name filled
// in), `n` the one shown. A Tab while the box still holds `text` steps to the next fill; anything typed meanwhile
// makes the next Tab a fresh completion.
pub(crate) struct TabFill {
    pub(crate) edit: HWND,
    pub(crate) text: String,
    pub(crate) fills: Vec<(String, String)>,
    pub(crate) n: usize,
}

// ↑ / ↓ in an address bar, ↑ in a name filter (`edit`): the commands (filters) it steps through, newest first, `n` the one shown, and the text
// that was there before. Anything typed meanwhile makes the next ↑ start afresh, as with TabFill.
pub(crate) struct CmdRecall {
    pub(crate) edit: HWND,
    pub(crate) typed: String,
    pub(crate) list: Vec<String>,
    pub(crate) n: usize,
}

// The drive menu's Eject picked while panes showed that drive: run with the same menu and id (TIMER_EJECT) once
// the panes moved off have reached This PC.
pub(crate) struct EjectWait {
    pub(crate) c: u8,
    pub(crate) cm: IContextMenu,
    pub(crate) menu: HMENU, // the shell's menu, destroyed after the command runs (or is dropped)
    pub(crate) id: usize,
    pub(crate) panes: Vec<usize>,
    pub(crate) since: Instant,
}

pub(crate) struct App {
    pub(crate) s: Session,
    pub(crate) main: HWND,
    pub(crate) tree: Option<INameSpaceTreeControl>,
    pub(crate) tree_hwnd: HWND,
    pub(crate) tree_input: bool, // a click/key reached the tree since its last selection change
    pub(crate) tree_want: bool, // the tree is to follow the active pane's folder when TIMER_TREE_SYNC fires
    pub(crate) quick_root: Option<IShellItem>, // Explorer's Quick access as the tree's first root, while shown
    pub(crate) font: HFONT,
    pub(crate) icon_font: HFONT,
    pub(crate) fh: i32, // UI font line height in px
    pub(crate) dpi: i32,
    pub(crate) panes: Vec<Option<Pane>>,
    pub(crate) drag: Option<Hit>,
    pub(crate) nudge: Option<Hit>, // Ctrl+Alt+arrow moved this splitter: its guide bar shows, the panes follow on key release
    pub(crate) step_memo: Option<StepMemo>, // Ctrl+Alt+Enter's last step and the sizes to go back to (runtime only)
    pub(crate) gap_hot: Option<Hit>, // splitter under the mouse, marked in the accent colour
    pub(crate) sizing: bool, // inside the window's own move/size loop
    pub(crate) was_max: bool, // maximized when last not minimized (saved as such while minimized)
    pub(crate) arranged: Option<RECT>, // snapped to a half or quarter when last shown: that rect (workspace coordinates)
    pub(crate) full: Option<FullSaved>, // F11's full screen is on: the window from before it
    pub(crate) full_busy: bool,         // toggle_full / full_fit moving the window: its WM_MOVEs don't fit it again
    pub(crate) on_top: bool, // View > Keep Grids on top of other windows (apply_top); not saved, as full screen
    pub(crate) no_capture: bool, // View > Hide Grids from screen sharing (set_capture_hidden); not saved: a restart always shows Grids to remote control again
    pub(crate) place_sig: String, // monitor setup (mon_sig) at the last save; set at start to the one Grids opened on
    pub(crate) place_hold: Option<[i32; 5]>, // where Windows left the window when that setup appeared (remember_place)
    pub(crate) place_settle: Option<Instant>, // until then the hold follows the window: Windows may move it in steps
    pub(crate) saved_ini: String, // grids.ini text last written
    pub(crate) queued_ini: String, // grids.ini text last handed to the writer (cleared when a write fails)
    pub(crate) ini_seq: u64, // its number: only that write's result counts
    pub(crate) save_after: Option<Instant>, // a failed write: autosave waits until then
    pub(crate) status: StatusLine,
    pub(crate) status_job: Option<Option<u64>>, // the long jobs' bar on the status line (jobs_progress); not in StatusLine: it has no words
    pub(crate) status_key: String,
    // the selection paths last gathered and whose they are (status::selection_size), and a big selection's
    // key first seen changed with when (it's gathered once it stays for SEL_REST)
    pub(crate) sel_cache: Option<(SelKey, Sel)>,
    pub(crate) sel_seen: Option<(SelKey, Instant)>,
    // selections the status line let go of, (pane folder, paths), newest first: Num/ brings one back. Memory only.
    pub(crate) sel_prev: Vec<(String, Vec<String>)>,
    // items text before the selection size, Some(partial while collecting) = a selection to size (the worker sums it),
    // middle zone, drive (label, free, total)
    #[allow(clippy::type_complexity)]
    pub(crate) status_base: (String, Option<bool>, Vec<String>, Option<(String, u64, u64)>),
    pub(crate) view_menu: HMENU,
    pub(crate) accent_chips: Option<MenuSwatches>, // the view menu's selection colour chips, replaced as it opens
    pub(crate) base: Option<Session>, // last loaded/saved (or startup) state; differs -> green dot
    pub(crate) dirty: bool,
    pub(crate) tick_no: u32, // TIMER_STATUS ticks so far (tick_plan: every 7th one behind another app)
    pub(crate) tick_ms: u32, // TIMER_STATUS interval now: TICK_FAST, or TICK_SLOW while minimized
    pub(crate) small_font: HFONT,
    pub(crate) load: HWND, // load popup while open
    pub(crate) load_closed: Option<Instant>,
    pub(crate) load_hot: Option<usize>, // card index, or LOAD_SAVE_AS / LOAD_FOLDER / LOAD_DEL + card
    pub(crate) load_edit: HWND,              // rename box on a card (made on first use, hidden when done)
    pub(crate) load_editing: Option<usize>, // card being renamed
    pub(crate) load_keys: bool,             // the keyboard is choosing (Ctrl+O, or a key in it): pick kept, cards numbered
    pub(crate) load_cursor: (i32, i32),     // pointer (screen) when last seen: a WM_MOUSEMOVE that didn't move keeps the pick
    pub(crate) fav_popup: HWND,
    pub(crate) fav_closed: Option<Instant>,
    pub(crate) fav_hot: Option<(usize, bool)>, // (row, on its ✕)
    pub(crate) fav_prev: HWND,                 // focus before the popup opened; Esc goes back there
    pub(crate) fav_press: Option<FavPress>,    // mouse press / drag in the list
    pub(crate) fav_top: usize,                 // first favourite shown when the list is taller than the screen
    pub(crate) fav_max_h: i32,                 // the popup's height limit (room on screen)
    pub(crate) fav_above: Option<i32>,         // opened above ★: its bottom edge stays here (screen y)
    pub(crate) fav_wheel: i32,                 // wheel delta short of a notch
    pub(crate) keys_popup: HWND, // keyboard shortcuts window while open
    pub(crate) keys_prev: HWND,  // focus before it opened; Esc / ✕ / Ctrl+/ go back there
    pub(crate) cards: Vec<(PathBuf, Session, String)>,
    pub(crate) hover: HWND, // owner-drawn button under the mouse
    pub(crate) tip: HWND,
    pub(crate) kbd_tip: HWND, // the tooltip of the toolbar button picked from the keys, under it (kbd_tip_show)
    pub(crate) bars: [HWND; 2], // splitter guide bars (vertical, horizontal)
    pub(crate) flash: HWND,     // the ring round a pane just picked from the keyboard (flash_pane)
    pub(crate) fx: [HWND; 2],   // the rings gliding from a pane's old cell to its new one (pane_fx_start)
    pub(crate) grid: HWND,      // layout picker popup while open
    pub(crate) reveal_tries: u8, // sidebar reveal passes left
    pub(crate) grid_preview: Vec<usize>,       // layout shown in the picker
    pub(crate) grid_drag: Option<Vec<usize>>, // press-and-drag in progress
    pub(crate) grid_preset: Option<usize>,    // preset tile under the mouse
    pub(crate) grid_closed: Option<Instant>,
    pub(crate) zoom: Option<usize>, // pane maximized over the grid (runtime only, never saved)
    pub(crate) home: Homes,         // cell each off-screen slot's pane last had, for when it comes back (runtime only)
    pub(crate) focus_req: HWND,     // pane to focus once its folder shows (set_layout gave it the active pane's place)
    pub(crate) note: Option<(String, Instant)>, // status line confirmation and when it goes (runtime only)
    pub(crate) note_warn: Option<Instant>,      // end time of the last failure note (put_warn): that note shows as a warning
    pub(crate) note_hold: Option<(Instant, Instant)>, // the shown note's end time (its key) and the later end it's held to (note_until)
    pub(crate) open_queue: Vec<(Vec<String>, bool)>, // second-instance arguments not opened yet, one entry per hand-over (open_queued); true: Grids' own (handed_by_grids)
    pub(crate) open_front: bool,                // held back under a dialog: bring it forward once more at the next tick
    pub(crate) lost: usize,                     // missing folders the shown note counts (gone_note)
    pub(crate) tips_now: u16,                   // shortcut tips (bit = TIP_* action) already shown since Grids started (runtime only)
    pub(crate) start_tip_due: bool,             // this start may still show a start tip (start_tip_tick; runtime only)
    pub(crate) said: Option<Instant>,           // the note (by its end time) last handed to screen readers
    pub(crate) note_log: RecentNotes,           // notes shown this run, oldest first (log_note; runtime only, never saved)
    pub(crate) logged: Option<Instant>,         // the note (by its end time) last put in note_log
    pub(crate) menu_help: Option<&'static str>, // the lit view / ⇄ menu item's help, in the note's place while it's up
    pub(crate) field_help: Option<(HWND, i32)>, // the address / filter edit (and its ID) being typed in: its hint after the note
    pub(crate) tab_fill: Option<TabFill>,        // the address bar's last Tab completion: Tab again on its text steps on
    pub(crate) recall: Option<CmdRecall>,       // the command (or filter) ↑ brought back to its box: the arrows on it step on
    pub(crate) make_ask: Option<(MakeAsk, Instant)>, // the folder Enter in an address bar offered to make, and until when Enter again makes it (runtime only)
    pub(crate) first: Option<FirstWait>,        // ↓ in a filter: its first match not settled yet (runtime only)
    pub(crate) ini_nag: IniNag,                 // "settings won't be kept" warnings waiting / shown (runtime only)
    pub(crate) status_hwnd: HWND,               // the status line control (screen readers); null = the main window paints it
    pub(crate) note_hwnd: HWND,                 // the note's live region (zero size, nothing drawn); null = no announcements
    pub(crate) say_nav: Option<usize>,          // pane read out once its folder opens (a tab key that browses; runtime only)
    pub(crate) say_dir: Option<SayDir>,         // folder name and count to read out once the count settles (runtime only)
    pub(crate) spots: Vec<(String, String)>,    // per folder (lower case), the item last selected there; newest first (runtime only)
    pub(crate) net: Vec<NetWatch>,              // per pane slot, its network folder's last stamps (nav.rs net_stamped; runtime only)
    pub(crate) net_at: Option<Instant>,         // when network folders were last asked for their stamps (net_tick)
    pub(crate) saver: Option<bool>,             // Windows energy saver as net_tick last read it; None = not read yet
    pub(crate) prev_active: Option<usize>,      // the pane active before this one, for Ctrl+` (runtime only)
    pub(crate) lock: Option<Lock>,              // two panes navigating together (Ctrl+Shift+Y; runtime only)
    pub(crate) glance: Option<Glance>,          // quick view: a pane shows the folder focused in another (Ctrl+Q; runtime only)
    pub(crate) view_all: Option<ViewAll>,       // what Ctrl+Shift+9 changed, for the same key to undo (runtime only)
    pub(crate) drop_hover: HWND,                         // pane whose top bar something openable is being dragged over
    pub(crate) app_away: bool,                           // another app has the keyboard (WM_ACTIVATEAPP; runtime only)
    pub(crate) help_pick: bool,                          // Shift+F1: the next click is explained, not done (window_ui.rs help_pick_start)
    pub(crate) drop_open: Option<(HWND, usize, IShellItem)>, // folder dropped on a top bar, opened by WM_DROP_OPEN
    pub(crate) crumb_hot: Option<(HWND, usize)>,             // address bar crumb under the mouse (pane, crumb_layout index)
    pub(crate) head_hot: Option<(HWND, HeadHot)>,            // tab, its ×, '+' or the filter icon under the mouse (runtime only)
    pub(crate) kids: Option<KidsAsk>,                        // '›' clicked, its subfolder list not back yet
    pub(crate) held: Option<u16>,        // key whose auto-repeats are swallowed until it is released (runtime only)
    pub(crate) last_send: Option<(bool, String)>, // (move, folder) the ⇄ menu last sent a selection to (runtime only)
    pub(crate) arrived: Option<Arc<Arrived>>, // what the last copy or move brought, for Ctrl+J (runtime only)
    pub(crate) tb_kbd: bool,            // the top toolbar reached from the keys (F6): its focused button shows a ring
    pub(crate) tb_last: i32,             // the toolbar button last picked from the keys, where F6 comes back to
    pub(crate) matcher: Option<Matcher>, // select-by-pattern box while open
    pub(crate) match_last: String,       // last pattern used (runtime only, never saved)
    pub(crate) peek: HWND,               // F3 quick preview while open
    pub(crate) peek_pane: usize,         // pane whose focused item it shows
    pub(crate) peek_key: Option<usize>,  // the open preview came from F3 / Space: its habit tip (HABIT_*) when it closes
    pub(crate) peek_name: String,        // that item's display name
    pub(crate) ilist: Option<IImageList>, // system small icons, for the address bar (shared, never freed)
    pub(crate) tab_icons: IconMemo,       // folder icons looked up this run, for the tabs (runtime only)
    pub(crate) closed: Vec<Closed>,       // tabs and panes closed this run, newest last, for Ctrl+Shift+T (runtime only)
    pub(crate) drives: Vec<(u8, u32, HWND)>, // top toolbar drive buttons, A→Z: letter, drive type, button
    pub(crate) drive_mask: u32,              // GetLogicalDrives() they were made for
    pub(crate) drive_mark: Option<u8>,       // the active pane's drive (underlined)
    pub(crate) drive_space: [Option<(u64, u64)>; 26], // A→Z: a local drive's (free, total) for its button bar (set_space)
    pub(crate) locked: u32,                  // local drives BitLocker has locked, a drive_bit each (set_space)
    pub(crate) eject_wait: Option<EjectWait>, // a drive menu's Eject held while the panes on that drive move off (runtime only)
    // removable drives a pane shows, watched for a removal query: letter, the root's handle (closed at the query),
    // its registration (null: the root couldn't be opened, not tried again until the panes leave), over (refused or
    // removed: dropped by eject_watch_sync)
    pub(crate) eject_watch: Vec<(u8, Option<HANDLE>, HDEVNOTIFY, bool)>,
    pub(crate) clouds: Vec<Cloud>,           // cloud folder buttons after the drives, by name (refresh_clouds)
    pub(crate) cloud_mark: HWND,             // the cloud (or device) button of the active pane's folder (underlined, not its drive)
    pub(crate) devices: Vec<Device>,         // phone / camera buttons between the drives and the clouds, by name (devices_found)
    pub(crate) wsls: Vec<Wsl>,               // WSL distribution buttons between the devices and the clouds, default first (refresh_wsl)
    pub(crate) nets: Vec<Net>,               // network location buttons between the WSL ones and the clouds, by name (refresh_net)
    pub(crate) hot_on: bool,                 // Win+Alt+E actually registered (s.hotkey is only the wish)
    pub(crate) tray_on: bool,                // the notification area icon is really there (s.tray is only the wish)
    pub(crate) focus_keep: HWND,             // focus when Grids last went to the back; coming back puts it there again
    pub(crate) click_nc: bool,               // the click that is bringing Grids back is outside the client area (title bar)
    pub(crate) focus_wait: bool,             // TIMER_FOCUS running
    pub(crate) shell_q: Vec<Change>,         // folder renames / removals from the shell, waiting for TIMER_SHELL
    pub(crate) quiet: Quiet,                 // started minimized at sign-in, not yet shown (runtime only)
    pub(crate) quiet_max: bool,              // that start was saved maximized: shown maximized
    pub(crate) late: Vec<(usize, String)>,   // panes whose folder could not open at that start, retried when shown
    pub(crate) menu_burst: Option<Burst>,    // folders from one multi-folder "Open in Grids", one start each (runtime only)
    pub(crate) load_q: Vec<HWND>,            // new panes still to open their first folder, in turn (TIMER_PANE_LOAD)
    pub(crate) fill_now: bool,               // new panes all open their folders at once (theme switch: no turns)
}

// The Num+ / Num− box: popup, its edit, the pane it acts on, that pane's folder when it opened, deselect mode.
pub(crate) struct Matcher {
    pub(crate) h: HWND,
    pub(crate) edit: HWND,
    pub(crate) pane: usize,
    pub(crate) path: String,
    pub(crate) desel: bool,
}

thread_local! {
    pub(crate) static APP: RefCell<App> = RefCell::new(App {
        s: Session::default(),
        main: HWND::default(),
        tree: None,
        tree_hwnd: HWND::default(),
        tree_input: false,
        tree_want: false,
        quick_root: None,
        font: HFONT::default(),
        icon_font: HFONT::default(),
        fh: 16,
        dpi: 96,
        panes: (0..MAXP).map(|_| None).collect(),
        drag: None,
        nudge: None,
        step_memo: None,
        gap_hot: None,
        sizing: false,
        was_max: false,
        arranged: None,
        full: None,
        full_busy: false,
        on_top: false,
        no_capture: false,
        place_sig: String::new(),
        place_hold: None,
        place_settle: None,
        saved_ini: String::new(),
        queued_ini: String::new(),
        ini_seq: 0,
        save_after: None,
        status: StatusLine::default(),
        status_job: None,
        status_key: String::new(),
        sel_cache: None,
        sel_seen: None,
        sel_prev: Vec::new(),
        status_base: Default::default(),
        view_menu: HMENU::default(),
        accent_chips: None,
        base: None,
        dirty: false,
        tick_no: 0,
        tick_ms: TICK_FAST,
        small_font: HFONT::default(),
        load: HWND::default(),
        load_closed: None,
        load_hot: None,
        load_edit: HWND::default(),
        load_editing: None,
        load_keys: false,
        load_cursor: (0, 0),
        fav_popup: HWND::default(),
        fav_closed: None,
        fav_hot: None,
        fav_prev: HWND::default(),
        fav_press: None,
        fav_top: 0,
        fav_max_h: i32::MAX,
        fav_above: None,
        fav_wheel: 0,
        keys_popup: HWND::default(),
        keys_prev: HWND::default(),
        cards: Vec::new(),
        hover: HWND::default(),
        tip: HWND::default(),
        kbd_tip: HWND::default(),
        bars: [HWND::default(); 2],
        flash: HWND::default(),
        fx: [HWND::default(); 2],
        grid: HWND::default(),
        reveal_tries: 0,
        grid_preview: Vec::new(),
        grid_drag: None,
        grid_preset: None,
        grid_closed: None,
        zoom: None,
        home: [None; MAXP],
        focus_req: HWND::default(),
        note: None,
        note_warn: None,
        note_hold: None,
        open_queue: Vec::new(),
        open_front: false,
        tips_now: 0,
        start_tip_due: false,
        lost: 0,
        said: None,
        note_log: RecentNotes::new(),
        logged: None,
        menu_help: None,
        field_help: None,
        tab_fill: None,
        recall: None,
        make_ask: None,
        first: None,
        ini_nag: IniNag::default(),
        status_hwnd: HWND::default(),
        note_hwnd: HWND::default(),
        say_nav: None,
        say_dir: None,
        spots: Vec::new(),
        net: Vec::new(),
        net_at: None,
        saver: None,
        prev_active: None,
        lock: None,
        glance: None,
        view_all: None,
        drop_hover: HWND::default(),
        app_away: false,
        help_pick: false,
        drop_open: None,
        crumb_hot: None,
        head_hot: None,
        kids: None,
        held: None,
        last_send: None,
        arrived: None,
        tb_kbd: false,
        tb_last: 0,
        matcher: None,
        match_last: String::new(),
        peek: HWND::default(),
        peek_pane: 0,
        peek_key: None,
        peek_name: String::new(),
        ilist: None,
        tab_icons: IconMemo::default(),
        closed: Vec::new(),
        drives: Vec::new(),
        drive_mask: 0,
        drive_mark: None,
        drive_space: [None; 26],
        locked: 0,
        eject_wait: None,
        eject_watch: Vec::new(),
        clouds: Vec::new(),
        cloud_mark: HWND::default(),
        devices: Vec::new(),
        wsls: Vec::new(),
        nets: Vec::new(),
        hot_on: false,
        tray_on: false,
        focus_keep: HWND::default(),
        click_nc: false,
        focus_wait: false,
        shell_q: Vec::new(),
        quiet: Quiet::No,
        quiet_max: false,
        late: Vec::new(),
        menu_burst: None,
        load_q: Vec::new(),
        fill_now: false,
    });
}

// Per-pane filter spec. Not in APP: the shell view may call IncludeObject from its own thread.
pub(crate) static FILTERS: Mutex<[String; MAXP]> = Mutex::new([const { String::new() }; MAXP]);

pub(crate) fn filter_of(i: usize) -> String {
    FILTERS.lock().map(|f| f[i].clone()).unwrap_or_default()
}

// What Ctrl+Shift+X hides in a pane: the names not selected when it was pressed. A name not here (new since) shows.
#[derive(Clone)]
pub(crate) struct Hide {
    pub(crate) names: Arc<std::collections::HashSet<String>>, // copied per item asked about: the Arc only
    pub(crate) sieved: bool, // read with a name filter on: what that kept out isn't in `names`
}

// Per pane, moved and cleared along with FILTERS and out of APP for the same reason. Both locks: FILTERS first.
pub(crate) static HIDE: Mutex<[Option<Hide>; MAXP]> = Mutex::new([const { None }; MAXP]);

pub(crate) fn hide_of(i: usize) -> Option<Hide> {
    HIDE.lock().ok().and_then(|h| h[i].clone())
}

pub(crate) fn set_hide(i: usize, to: Option<Hide>) {
    if let Ok(mut h) = HIDE.lock() {
        h[i] = to;
    }
}

// Pane i's list leaves items out: the name filter or Ctrl+Shift+X.
pub(crate) fn narrowed(i: usize) -> bool {
    !filter_of(i).is_empty() || hide_of(i).is_some()
}

// track_caller + panicking out here (not in the closure): a re-entered borrow's crash record names the caller, not this line
#[track_caller]
pub(crate) fn app<R>(f: impl FnOnce(&mut App) -> R) -> R {
    let Some(r) = APP.with(|a| a.try_borrow_mut().ok().map(|mut b| f(&mut b))) else {
        panic!("already borrowed: app() re-entered");
    };
    r
}

pub(crate) fn eb_of(i: usize) -> Option<IExplorerBrowser> {
    app(|a| a.panes.get(i)?.as_ref().map(|p| p.eb.clone()))
}

pub(crate) unsafe fn view_of<T: Interface>(i: usize) -> Option<T> {
    eb_of(i)?.GetCurrentView::<T>().ok()
}

pub(crate) fn pane_of(h: HWND) -> Option<usize> {
    app(|a| {
        a.panes.iter().position(|p| p.as_ref().is_some_and(|p| p.hwnd == h || unsafe { IsChild(p.hwnd, h).as_bool() }))
    })
}

// Pane i still shows the last session's folder (Pane::stale): a.s.paths[i] is not what it shows yet.
pub(crate) fn stale(i: usize) -> bool {
    app(|a| a.panes.get(i).and_then(Option::as_ref).is_some_and(|p| p.stale))
}

pub(crate) fn pane_ctl(i: usize, id: i32) -> Option<HWND> {
    let h = app(|a| a.panes.get(i)?.as_ref().map(|p| p.hwnd))?;
    unsafe { GetDlgItem(Some(h), id).ok() }
}

pub(crate) unsafe fn text_of(h: HWND) -> String {
    let mut buf = vec![0u16; GetWindowTextLengthW(h) as usize + 1];
    let n = GetWindowTextW(h, &mut buf) as usize;
    String::from_utf16_lossy(&buf[..n])
}

// scroll an unfocused, untouched address bar to its end, so a cut-off path shows the current folder
pub(crate) unsafe fn show_path_end(e: HWND, disp: &str) {
    let (mut s, mut en) = (0u32, 0u32);
    SendMessageW(e, EM_GETSEL, Some(WPARAM(&mut s as *mut u32 as usize)), Some(LPARAM(&mut en as *mut u32 as isize)));
    if GetFocus() == e || s != en || text_of(e) != disp {
        return;
    }
    let len = GetWindowTextLengthW(e) as usize;
    // back to the start first: drops any scroll left from when the box was 0 px wide
    for at in [0, len] {
        SendMessageW(e, EM_SETSEL, Some(WPARAM(at)), Some(LPARAM(at as isize)));
        SendMessageW(e, EM_SCROLLCARET, None, None);
    }
}
