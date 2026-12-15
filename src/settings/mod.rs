// Settings window: Win32, no webview. Nav, cards, toggles and the footer are drawn here;
// edits, combos and buttons are real child controls sitting on that paint.

use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;

use super::{app, tr, Lang};

const S_SEARCH: i32 = 1;
const S_CLOSE: i32 = 2;
const S_KEYQ: i32 = 3;
const S_RESET: i32 = 4;
const S_LANG: i32 = 10;
const S_START: i32 = 11;
const S_THEME: i32 = 12;
const S_VIEW: i32 = 14;
const S_DIR: i32 = 15;
const S_DEL: i32 = 16;
const S_NEW: i32 = 17;
const S_DROP: i32 = 18;
const S_SESS: i32 = 20;
const S_ACCENT: i32 = 21;
const S_ADV_OPEN: i32 = 23;
const S_ADV_EX: i32 = 24;
const S_ADV_IM: i32 = 25;
const S_ADV_RESET: i32 = 26;
const S_EV: i32 = 27;
const S_FACE: i32 = 28;
const S_FV_DEF: i32 = 33;
const S_FV_RESET: i32 = 34;
const S_FV_CLEAR: i32 = 35;
pub(crate) const S_CTX_RESET: i32 = 36;
pub(crate) const S_CTX_REFRESH: i32 = 38;
const S_LAYOUT: i32 = 29;
const S_SIDE: i32 = 37;
const S_WM: i32 = 30;
const S_WM_BROWSE: i32 = 31;
const S_UPDATE: i32 = 39;
const S_UNINSTALL: i32 = 41;
/// Favourites page. Adds default places that are not already in the tree.
const S_FAV_RESTORE: i32 = 40;
const S_FAV0: i32 = 20000;
/// Delete buttons are S_FAV0 + i, rename buttons S_REN0 + i. Control ids stay under 0x8000.
const FAV_MAX: i32 = 4096;
const S_REN0: i32 = S_FAV0 + FAV_MAX;
/// One past the highest favourite row whose buttons were created, so loops skip the empty range.
static FAV_MADE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

const TG_SINGLE: u8 = 1;
const TG_DBLUP: u8 = 2;
const TG_BAR: u8 = 3;
const TG_HIDDEN: u8 = 5;
const TG_EXT: u8 = 6;
const TG_TREE: u8 = 7;
const TG_EDGE: u8 = 8;
const TG_CONFIRM: u8 = 9;
const TG_AUTOSAVE: u8 = 11;
const TG_DOT: u8 = 12;
const TG_ONE: u8 = 13;
const TG_EV: u8 = 15;
const TG_DRIVES: u8 = 16;
const TG_SPACE: u8 = 17;
const TG_WHEEL: u8 = 18;
const TG_UPDATE: u8 = 19;
const TG_REMEMBER: u8 = 20;
/// Default folder app. The knob follows HKCU, not a saved preference.
const TG_FOLDER: u8 = 21;
const TG_FSIZE: u8 = 22;
const TG_FSIZE_NET: u8 = 23;
const TG_FAST: u8 = 24;
const TG_DIALOG: u8 = 25;
const TG_PREVIEW: u8 = 26;
const TG_CLIP: u8 = 27;
const TG_SIDE_FAV: u8 = 28;
const TG_SIDE_TREE: u8 = 29;
const TG_CTX_LOG: u8 = 30;
const TG_VTABS: u8 = 31;
const TG_MARKS: u8 = 32;
const TG_ARCHIVES: u8 = 33;
const TG_NATIVE: u8 = 34;

const CB_SETMINVISIBLE: u32 = 0x1701;
const EM_SETCUEBANNER: u32 = 0x1501;

fn sc(dpi: i32, v: i32) -> i32 {
    v * dpi / 96
}

/// Settings search frame, DIP at 96 DPI. The rect runs from `SEARCH_TOP_DIP` to 44.
const SEARCH_TOP_DIP: i32 = 12;
const SEARCH_FRAME_DIP: i32 = 32;
/// Gap between that frame and the borderless edit, and the corner radius.
/// The name prompt uses the token field. The favourites manager search uses the shared field tokens.
pub(crate) const FIELD_INSET_DIP: i32 = 2;
pub(crate) const FIELD_RADIUS_DIP: i32 = 4;

/// Painted height of the settings search frame. `sc(44) - sc(12)`, so it matches `Geo.search` at every DPI.
pub(crate) fn search_frame_h(dpi: i32) -> i32 {
    sc(dpi, SEARCH_TOP_DIP + SEARCH_FRAME_DIP) - sc(dpi, SEARCH_TOP_DIP)
}

/// Space between the favourites page title and the restore button on that same row.
const RESTORE_TITLE_GAP_DIP: i32 = 12;

fn tx(t: crate::Key) -> &'static str {
    tr(t)
}

const CHROME_LIGHT: u32 = 0x0067C0;
const CHROME_DARK: u32 = 0x4CC2FF;
const WHITE: u32 = 0xFFFFFF;

/// Accent used by this window. A chosen colour is used as-is. The old built-in gray
/// selection colour reads as no accent, so that default is Windows blue (#0067c0 / #4cc2ff).
pub(crate) fn chrome_color() -> u32 {
    chrome()
}

fn chrome() -> u32 {
    let (c, dark) = app(|a| (a.s.accent_now(), a.s.dark));
    let plain = if dark { super::DARK.accents[1].1 } else { super::LIGHT.accents[1].1 };
    if c == plain {
        if dark { CHROME_DARK } else { CHROME_LIGHT }
    } else {
        c
    }
}

pub(crate) fn on_chrome(c: u32) -> u32 {
    if c == CHROME_LIGHT {
        WHITE
    } else {
        super::on_color(c)
    }
}

const TITLE: crate::Key = crate::Key::MaguroSettings;
const FOOT: crate::Key = crate::Key::ChangesApplyRightAway;
const CLOSE_L: crate::Key = crate::Key::Close;
const FIND: crate::Key = crate::Key::FindSetting;
const NONE: crate::Key = crate::Key::NoMatches;
/// Content shown when the nav query matches no page. Distinct from `NONE`, which is the nav label and an empty shortcut row.
const NO_RESULTS: crate::Key = crate::Key::NoResults;
pub(crate) const PAGE_N: usize = 10;
/// Right-click menu page. About stays last so earlier page numbers do not move.
pub(crate) const CTX_PAGE: usize = 8;
const PAGES: [crate::Key; PAGE_N] = [
    crate::Key::General,
    crate::Key::Appearance,
    crate::Key::PanesView,
    crate::Key::FileOperations,
    crate::Key::Favourites,
    crate::Key::Shortcuts,
    crate::Key::Sessions,
    crate::Key::Advanced,
    crate::Key::RightClickMenuItems,
    crate::Key::About,
];

const CTX_RESET_L: crate::Key = crate::Key::ResetAllEnabled;
const CTX_REFRESH_L: crate::Key = crate::Key::Refresh;
const CTX_EMPTY: crate::Key = crate::Key::NoThirdPartyMenuItems;
const CTX_CLASSIC: crate::Key = crate::Key::ClassicMenu;
const CTX_WIN11: crate::Key = crate::Key::Windows11Menu;
const CTX_WIN11_EMPTY: crate::Key = crate::Key::CtxWin11Empty;
const CTX_NOTE: crate::Key = crate::Key::TheseItemsAppearInMaguroSRight;
const CTX_WIN11_NOTE: crate::Key = crate::Key::CtxWin11Note;
const CTX_BUILTIN_HEAD: crate::Key = crate::Key::CtxBuiltinHead;
const CTX_MAGURO_HEAD: crate::Key = crate::Key::CtxMaguroHead;
const CTX_OTHER_HEAD: crate::Key = crate::Key::CtxOtherHead;
pub(super) const CTX_KIND_CLASSIC: u8 = 0;
pub(super) const CTX_KIND_PACK: u8 = 1;
pub(super) const CTX_KIND_BUILTIN: u8 = 2;
pub(super) const CTX_KIND_MAGURO: u8 = 3;

#[derive(Clone, Copy, PartialEq)]
enum Ctl {
    Lang,
    Face,
    Start,
    Theme,
    ViewMode,
    StartDir,
    DelMode,
    NewName,
    Drop,
    Layout,
    Accent,
    CopyEng,
    Sess,
    About,
    Adv,
    AdvReset,
    EvStatus,
    EvAct,
    WmStatus,
    WmPath,
    Toggle(u8),
    FolderDefault,
    FolderReset,
    FolderClear,
    SideOrder,
}

#[derive(Clone, Copy)]
struct Spec {
    title: crate::Key,
    desc: crate::Key,
    live: bool,
    ctl: Ctl,
}

const GEN: &[Spec] = &[
    Spec { title: crate::Key::DisplayLanguage, desc: crate::Key::DefaultFollowsWindowsDisplayLanguageKorea, live: true, ctl: Ctl::Lang },
    Spec { title: crate::Key::Font, desc: crate::Key::DefaultFollowsDisplayLanguageChosenFaceA, live: true, ctl: Ctl::Face },
    Spec { title: crate::Key::OnStartup, desc: crate::Key::RestoreEveryOpenTabAndWindowOr, live: true, ctl: Ctl::Start },
    Spec { title: crate::Key::UseAsDefaultFolderApp, desc: crate::Key::WinEAndSpecialFoldersStayWith, live: true, ctl: Ctl::Toggle(TG_FOLDER) },
    Spec { title: crate::Key::DefaultLayout, desc: crate::Key::PanesInNewWindowAndOnFirst, live: true, ctl: Ctl::Layout },
    Spec { title: crate::Key::SingleInstance, desc: crate::Key::SecondLaunchOpensNewWindowInThis, live: true, ctl: Ctl::Toggle(TG_SINGLE) },
    Spec { title: crate::Key::SingleWindowMode, desc: crate::Key::OneWindowAnotherLaunchBringsItForward, live: true, ctl: Ctl::Toggle(TG_ONE) },
    Spec { title: crate::Key::FoldersInOpenAndSaveDialogs, desc: crate::Key::WhileAnotherAppSOpenOrSaveDialogIsInFront, live: true, ctl: Ctl::Toggle(TG_DIALOG) },
    Spec { title: crate::Key::OpenClipboardPath, desc: crate::Key::OpenClipboardPathHint, live: true, ctl: Ctl::Toggle(TG_CLIP) },
    Spec { title: crate::Key::DoubleClickEmptySpaceForParentFolder, desc: crate::Key::InFileListDoubleClickOnEmpty, live: true, ctl: Ctl::Toggle(TG_DBLUP) },
    Spec { title: crate::Key::OpenArchivesAsFolders, desc: crate::Key::OpenArchivesAsFoldersDesc, live: true, ctl: Ctl::Toggle(TG_ARCHIVES) },
    Spec { title: crate::Key::Status, desc: crate::Key::InstalledRunningVersion, live: true, ctl: Ctl::EvStatus },
    Spec { title: crate::Key::UseEverythingForSearch, desc: crate::Key::OnByDefaultSubfolderSearchAsksEverything, live: true, ctl: Ctl::Toggle(TG_EV) },
    Spec { title: crate::Key::GetEverything, desc: crate::Key::StartItWhenItIsInstalledInstall, live: true, ctl: Ctl::EvAct },
    Spec { title: crate::Key::AutoDetect, desc: crate::Key::VendorWinmerge, live: true, ctl: Ctl::WmStatus },
    Spec { title: crate::Key::WinmergePath, desc: crate::Key::EmptyUsesAutoDetectFolderOrWinmergeu, live: true, ctl: Ctl::WmPath },
];

const EV_HEAD: crate::Key = crate::Key::Everything;
const WM_HEAD: crate::Key = crate::Key::VendorWinmerge;
const PREVIEW_HEAD: crate::Key = crate::Key::Preview;
const LOOK: &[Spec] = &[
    Spec { title: crate::Key::Theme, desc: crate::Key::Blank, live: true, ctl: Ctl::Theme },
    Spec { title: crate::Key::AccentColour, desc: crate::Key::LightAndDarkEachKeepTheirOwn, live: true, ctl: Ctl::Accent },
    Spec { title: crate::Key::ShowToolbar, desc: crate::Key::Blank, live: true, ctl: Ctl::Toggle(TG_BAR) },
    Spec { title: crate::Key::ShowDriveButtons, desc: crate::Key::CDEOnTabRowOff, live: true, ctl: Ctl::Toggle(TG_DRIVES) },
    Spec { title: crate::Key::VerticalTabs, desc: crate::Key::VerticalTabsDesc, live: true, ctl: Ctl::Toggle(TG_VTABS) },
];
const VIEW: &[Spec] = &[
    Spec { title: crate::Key::DefaultViewForNewPane, desc: crate::Key::UsedWhenPaneHasNoViewOf, live: true, ctl: Ctl::ViewMode },
    Spec { title: crate::Key::RememberViewPerFolder, desc: crate::Key::SortColumnsViewModeIconSizeAnd, live: true, ctl: Ctl::Toggle(TG_REMEMBER) },
    Spec { title: crate::Key::DefaultViewForEveryFolder, desc: crate::Key::FoldersWithNoSavedViewUseThis, live: true, ctl: Ctl::FolderDefault },
    Spec { title: crate::Key::ResetThisFolderSView, desc: crate::Key::ForgetsActivePaneSFolderItUses, live: true, ctl: Ctl::FolderReset },
    Spec { title: crate::Key::ClearAllRememberedViews, desc: crate::Key::ForgetsEveryFolderDefaultViewStays, live: true, ctl: Ctl::FolderClear },
    Spec { title: crate::Key::StartingFolderForNewPane, desc: crate::Key::UsedWhenNewPaneHasNoFolder, live: true, ctl: Ctl::StartDir },
    Spec { title: crate::Key::ShowHiddenFiles, desc: crate::Key::SameAsCtrlH, live: true, ctl: Ctl::Toggle(TG_HIDDEN) },
    Spec { title: crate::Key::ShowFileExtensions2, desc: crate::Key::ThisIsWindowsOwnSettingSoExplorer, live: true, ctl: Ctl::Toggle(TG_EXT) },
    Spec { title: crate::Key::ShowFolderSizes, desc: crate::Key::StatusBarShowsTotalOfSelectedFolder, live: true, ctl: Ctl::Toggle(TG_FSIZE) },
    Spec { title: crate::Key::ShowImportantMarkStars, desc: crate::Key::ShowImportantMarkStarsDesc, live: true, ctl: Ctl::Toggle(TG_MARKS) },
    Spec { title: crate::Key::FolderSizesForNetworkFolders, desc: crate::Key::UncAndMappedDrivesOffByDefault, live: true, ctl: Ctl::Toggle(TG_FSIZE_NET) },
    Spec { title: crate::Key::ShowLeftPanel, desc: crate::Key::FavouritesAndFolderTreeShareItDrag, live: true, ctl: Ctl::Toggle(TG_TREE) },
    Spec { title: crate::Key::LeftPanelOrder, desc: crate::Key::FavouritesOnTopOrFolderTreeOn, live: true, ctl: Ctl::SideOrder },
    Spec { title: crate::Key::ShowFavouritesPanel, desc: crate::Key::ShowFavouritesPanelDesc, live: true, ctl: Ctl::Toggle(TG_SIDE_FAV) },
    Spec { title: crate::Key::ShowFolderTreePanel, desc: crate::Key::ShowFolderTreePanelDesc, live: true, ctl: Ctl::Toggle(TG_SIDE_TREE) },
    Spec { title: crate::Key::EmphasiseActivePaneBorder, desc: crate::Key::Blank, live: true, ctl: Ctl::Toggle(TG_EDGE) },
    Spec { title: crate::Key::ShowPreviewPane, desc: crate::Key::PreviewPaneDesc, live: true, ctl: Ctl::Toggle(TG_PREVIEW) },
    Spec { title: crate::Key::PreviewWithSpace, desc: crate::Key::SameAsF3InFileListSpace, live: true, ctl: Ctl::Toggle(TG_SPACE) },
    Spec { title: crate::Key::WheelMovesNextPreviousFile, desc: crate::Key::ScrollingPastEndOfContentMovesNext, live: true, ctl: Ctl::Toggle(TG_WHEEL) },
];
const FILE: &[Spec] = &[
    Spec { title: crate::Key::CopyMoveProgress, desc: crate::Key::WindowsProgressWindowRunsOnItsOwn, live: true, ctl: Ctl::CopyEng },
    Spec { title: crate::Key::FastCopyForNetworkFolders, desc: crate::Key::PasteAndDragUseRobocopyWhenANetwork, live: true, ctl: Ctl::Toggle(TG_FAST) },
    Spec { title: crate::Key::ConfirmDelete, desc: crate::Key::DelInPaneShiftDelIsAlways, live: true, ctl: Ctl::Toggle(TG_CONFIRM) },
    Spec { title: crate::Key::DefaultDelete, desc: crate::Key::Blank, live: true, ctl: Ctl::DelMode },
    Spec { title: crate::Key::NewFileName, desc: crate::Key::UsedByCtrlAltNEmptyFollows, live: true, ctl: Ctl::NewName },
    Spec { title: crate::Key::DefaultDragAndDrop, desc: crate::Key::MenuDragInsidePaneStillFollowsExplorer, live: true, ctl: Ctl::Drop },
];
const SESS: &[Spec] = &[
    Spec { title: crate::Key::SessionFolder, desc: crate::Key::AppdataMaguroMaguroSessions, live: true, ctl: Ctl::Sess },
    Spec { title: crate::Key::SaveOnExit, desc: crate::Key::WritesEachTabThatAlreadyHasIts, live: true, ctl: Ctl::Toggle(TG_AUTOSAVE) },
    Spec { title: crate::Key::UnsavedChangesMarkGreenDot, desc: crate::Key::OnSaveButton, live: true, ctl: Ctl::Toggle(TG_DOT) },
];
const ADV: &[Spec] = &[
    Spec { title: crate::Key::CheckForUpdatesOnStartup, desc: crate::Key::AsksGithubForNewerMaguroReleaseAnd, live: true, ctl: Ctl::Toggle(TG_UPDATE) },
    Spec { title: crate::Key::SettingsFile, desc: crate::Key::PortableTxtNextExeKeepsThisFile, live: true, ctl: Ctl::Adv },
    Spec { title: crate::Key::ResetAllSettings, desc: crate::Key::PreferencesReturnTheirDefaultsLayoutFolde, live: true, ctl: Ctl::AdvReset },
    Spec { title: crate::Key::CtxTiming, desc: crate::Key::CtxTimingHint, live: true, ctl: Ctl::Toggle(TG_CTX_LOG) },
    Spec { title: crate::Key::NativeList, desc: crate::Key::NativeListHint, live: true, ctl: Ctl::Toggle(TG_NATIVE) },
];

/// Experimental Maguro-drawn file list. Off until a later phase reads it.
/// The Advanced toggle saves this flag. Turning it on changes nothing yet.
pub(crate) fn native_list() -> bool {
    app(|a| a.s.native_list)
}

const KEY_NOTE: crate::Key = crate::Key::DoubleClickRowOrPressChangeThen;
const RESTORE_FAV: crate::Key = crate::Key::RestoreDefaultFolders;
const SIDE_FAV: crate::Key = crate::Key::FavouritesOnTop;
const SIDE_TREE: crate::Key = crate::Key::FolderTreeOnTop;
const ABOUT: &[Spec] = &[Spec {
    title: crate::Key::Maguro,
    desc: crate::Key::FastMultiPaneFileManagerForWindows,
    live: true,
    ctl: Ctl::About,
}];

fn page_cards(p: usize) -> &'static [Spec] {
    match p {
        0 => GEN,
        1 => LOOK,
        2 => VIEW,
        3 => FILE,
        6 => SESS,
        7 => ADV,
        9 => ABOUT,
        _ => &[],
    }
}

fn has(hay: &str, q: &str) -> bool {
    q.is_empty() || hay.to_lowercase().contains(&q.to_lowercase())
}

fn card_hit(c: &Spec, q: &str) -> bool {
    has(tx(c.title), q)
        || has(tx(c.desc), q)
        || (c.ctl == Ctl::Toggle(TG_FOLDER) && has(tx(crate::Key::TurnOffBeforeUninstall), q))
}

fn key_hit_i(i: usize, q: &str) -> bool {
    let (cat, act, chord) = crate::keys::row(i);
    has(&cat, q) || has(&act, q) || has(&chord, q)
}

fn page_match(q: &str, page: usize) -> bool {
    if q.is_empty() || has(tx(PAGES[page]), q) {
        return true;
    }
    if page_cards(page).iter().any(|c| card_hit(c, q)) {
        return true;
    }
    if page == 9 {
        return has(tx(crate::Key::MitLicense2026Efww), q)
            || has(tx(crate::Key::CheckForUpdates), q)
            || has("Maguro", q)
            || has(env!("CARGO_PKG_VERSION"), q)
            || has("github.com/Samek86/maguro", q)
            || has(tx(crate::Key::MaguroIsForkOfEfwwGridsBy2), q)
            || has(tx(crate::Key::Uninstall), q)
            || has(tx(crate::Key::UninstallMaguro), q);
    }
    if page == 4 {
        let rows = fav_tree_rows();
        return !crate::filter_fav_rows(&rows, q).is_empty() || has(tx(RESTORE_FAV), q);
    }
    if page == 5 {
        return (0..crate::keys::len()).any(|i| key_hit_i(i, q)) || has(tx(KEY_NOTE), q);
    }
    if page == CTX_PAGE {
        return has(tx(CTX_RESET_L), q)
            || has(tx(CTX_REFRESH_L), q)
            || has(tx(CTX_EMPTY), q)
            || has(tx(CTX_CLASSIC), q)
            || has(tx(CTX_WIN11), q)
            || has(tx(CTX_WIN11_EMPTY), q)
            || has(tx(CTX_NOTE), q)
            || has(tx(CTX_WIN11_NOTE), q)
            || has(tx(CTX_BUILTIN_HEAD), q)
            || has(tx(CTX_MAGURO_HEAD), q)
            || has(tx(CTX_OTHER_HEAD), q)
            || crate::shell::ctxmenu::name_hit(q)
            || crate::shell::ctxmenu::builtin_name_hit(q)
            || crate::shell::ctxmenu::maguro_name_hit(q)
            || crate::shell::ctxpack::name_hit(q);
    }
    false
}

/// Empty when the page title already matched, so the whole page stays visible.
fn row_q(q: &str, page: usize) -> &str {
    if q.is_empty() || has(tx(PAGES[page]), q) {
        ""
    } else {
        q
    }
}

/// True when `q` matches no settings page. An empty query matches every page.
fn search_miss(q: &str) -> bool {
    !q.is_empty() && !(0..PAGES.len()).any(|p| page_match(q, p))
}

/// Page to show for a nav-search change.
///
/// `anchor` is the page the user had before this search auto-navigated (a nav click,
/// or the page when the box was last empty). A query that matches nothing restores
/// that page and does not stay on a page a shorter prefix opened. A prefix such as
/// "PageU" matches only Shortcuts, because chord text includes PageUp / PageDown.
/// "Ag" also hits the Maguro sessions path, so it is not a unique Shortcuts prefix.
/// The next letter of a unique prefix must not leave Shortcuts selected.
fn pick_search(anchor: usize, page: usize, q: &str) -> usize {
    if q.is_empty() || page_match(q, page) {
        page
    } else {
        (0..PAGES.len()).find(|&p| page_match(q, p)).unwrap_or(anchor)
    }
}

/// `(anchor, page)` after one search-box change. Clearing the box keeps the page
/// that was showing and makes it the next anchor.
fn commit_search(anchor: usize, page: usize, q: &str) -> (usize, usize) {
    let page = pick_search(anchor, page, q);
    let anchor = if q.is_empty() { page } else { anchor };
    (anchor, page)
}

struct St {
    hwnd: HWND,
    page: usize,
    /// Page to restore when a search matches nothing. Not updated when search auto-switches.
    anchor: usize,
    scroll: i32,
    scroll_max: i32,
    dpi: i32,
    query: String,
    keyq: String,
    hot: Option<usize>,
    /// Pointer in client coordinates. Parent-painted segments, checks, and key buttons read it.
    cursor: Option<(i32, i32)>,
    /// The shared tooltip has a tool for a truncated settings line. Installed is not the same as showing.
    tip_on: bool,
    /// Last parent-painted hit, so a move inside the same control does not repaint.
    hover: i32,
    font: HFONT,
    small: HFONT,
    bold: HFONT,
    title_font: HFONT,
    mono: HFONT,
    icon: HFONT,
    /// Installed families. `None` until this window asks; dropped when the window closes.
    faces: Option<Vec<String>>,
    track: RECT,
    thumb_h: i32,
    drag: Option<i32>,
    /// Tree id of the favourites row being dragged. Indices shift as the node moves.
    fav_drag: Option<Vec<usize>>,
    /// Pointer is in the gap under the favourites list. The root-end line stays up.
    fav_end: bool,
    /// Handler ids expanded on the right-click menu page.
    ctx_open: Vec<String>,
}

impl Default for St {
    fn default() -> Self {
        St {
            hwnd: HWND::default(),
            page: 0,
            anchor: 0,
            scroll: 0,
            scroll_max: 0,
            dpi: 96,
            query: String::new(),
            keyq: String::new(),
            hot: None,
            cursor: None,
            tip_on: false,
            hover: 0,
            font: HFONT::default(),
            small: HFONT::default(),
            bold: HFONT::default(),
            title_font: HFONT::default(),
            mono: HFONT::default(),
            icon: HFONT::default(),
            faces: None,
            track: RECT::default(),
            thumb_h: 0,
            drag: None,
            fav_drag: None,
            fav_end: false,
            ctx_open: Vec::new(),
        }
    }
}

thread_local! {
    static ST: RefCell<St> = RefCell::new(St::default());
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

struct Snap {
    page: usize,
    scroll: i32,
    dpi: i32,
    query: String,
    keyq: String,
    hot: Option<usize>,
    cursor: Option<(i32, i32)>,
    font: HFONT,
    small: HFONT,
    bold: HFONT,
    title_font: HFONT,
    mono: HFONT,
    icon: HFONT,
    ctx_open: Vec<String>,
    fav_end: bool,
}

fn snap() -> Snap {
    ST.with(|s| {
        let st = s.borrow();
        Snap {
            page: st.page,
            scroll: st.scroll,
            dpi: st.dpi,
            query: st.query.clone(),
            keyq: st.keyq.clone(),
            hot: st.hot,
            cursor: st.cursor,
            font: st.font,
            small: st.small,
            bold: st.bold,
            title_font: st.title_font,
            mono: st.mono,
            icon: st.icon,
            ctx_open: st.ctx_open.clone(),
            fav_end: st.fav_end,
        }
    })
}

fn hwnd() -> HWND {
    ST.with(|s| s.borrow().hwnd)
}

struct CardItem {
    spec: Spec,
    rect: RECT,
    ctl: RECT,
    sw: Vec<RECT>,
    adv: [RECT; 4],
}

enum Item {
    Card(CardItem),
    Head(RECT, crate::Key),
    Table(RECT),
    FavHead(RECT),
    FavRow { i: usize, rect: RECT, rename: RECT, btn: RECT },
    Note(RECT, crate::Key),
    /// Registration failed for the clipboard hotkey. The text is read at paint time.
    Alert(RECT),
    /// Classic | Windows 11. One list is visible. The active pill is filled in paint.
    CtxSeg { classic: RECT, win11: RECT },
    CtxBar { reset: RECT, refresh: RECT },
    CtxRow {
        id: String,
        ids: Vec<String>,
        scopes: Vec<u8>,
        rect: RECT,
        mark: RECT,
        chev: RECT,
        name: String,
        detail: String,
        raw: String,
        tick: crate::shell::ctxmenu::Tick,
        chips: Vec<(u8, RECT)>,
        /// Packaged row: one on/off for the CLSID. No chevron, no per-target expand.
        packaged: bool,
        /// 0 classic, 1 packaged, 2 Explorer built-in, 3 Maguro command.
        kind: u8,
    },
    CtxSub { ids: Vec<String>, scopes: Vec<u8>, bit: u8, rect: RECT, mark: RECT, tick: crate::shell::ctxmenu::Tick },
    CtxEmpty(RECT, crate::Key),
    KeyBar { edit: RECT, reset: RECT },
    KeyHead(RECT),
    KeyRow { i: usize, rect: RECT, change: RECT, reset: RECT },
    /// Favourites page. The button is a child control on the page-title row; this is only its slot.
    FavRestore(RECT),
}

struct Geo {
    nav_w: i32,
    nav: [RECT; PAGE_N],
    show: [bool; PAGE_N],
    search: RECT,
    content: RECT,
    title: RECT,
    footer: RECT,
    close: RECT,
    hint: RECT,
    items: Vec<Item>,
    scroll_max: i32,
    track: RECT,
    thumb: RECT,
    has_bar: bool,
}

fn inside(r: RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn right_box(card: RECT, w: i32, h: i32, pad: i32) -> RECT {
    let cy = (card.top + card.bottom) / 2;
    RECT { left: card.right - pad - w, top: cy - h / 2, right: card.right - pad, bottom: cy + h / 2 }
}

fn card_h(spec: &Spec, dpi: i32) -> i32 {
    // 12px vertical padding, 14px label, optional 12px description.
    // The settings-file card adds a line for the live path.
    // About stacks version, description, license, and repo.
    if spec.ctl == Ctl::About {
        sc(dpi, 120)
    } else if spec.ctl == Ctl::WmPath {
        sc(dpi, 120)
    } else if spec.ctl == Ctl::Adv || spec.ctl == Ctl::EvStatus || spec.ctl == Ctl::EvAct || spec.ctl == Ctl::WmStatus {
        sc(dpi, 84)
    } else if spec.ctl == Ctl::Toggle(TG_CLIP) && crate::cliphot::registration_notice().is_some() {
        sc(dpi, 88)
    } else if spec.ctl == Ctl::Toggle(TG_FOLDER) {
        sc(dpi, 88)
    } else if tx(spec.desc).is_empty() {
        sc(dpi, 48)
    } else {
        sc(dpi, 64)
    }
}

fn geo(rc: RECT, sn: &Snap) -> Geo {
    let dpi = sn.dpi.max(96);
    let nav_w = sc(dpi, 220);
    let foot_h = sc(dpi, 56);
    let footer = RECT { left: 0, top: rc.bottom - foot_h, right: rc.right, bottom: rc.bottom };
    let content = RECT { left: nav_w, top: 0, right: rc.right, bottom: footer.top };
    let search = RECT { left: sc(dpi, 8), top: sc(dpi, SEARCH_TOP_DIP), right: nav_w - sc(dpi, 8), bottom: sc(dpi, SEARCH_TOP_DIP + SEARCH_FRAME_DIP) };
    let close = right_box(footer, sc(dpi, 88), sc(dpi, crate::BTN_H_FOOTER), sc(dpi, 16));
    let hint = RECT { left: sc(dpi, 16), top: footer.top, right: close.left - sc(dpi, 8), bottom: footer.bottom };
    let q = sn.query.as_str();
    let mut show = [false; PAGE_N];
    let mut nav = [RECT::default(); PAGE_N];
    let mut y = search.bottom + sc(dpi, 8);
    // Keep every visible nav row (including About) above the footer so the last
    // sidebar item stays hittable when the window is short or DPI is high.
    let n_show = (0..PAGE_N).filter(|&i| page_match(q, i)).count() as i32;
    let avail = (footer.top - y).max(0);
    let row_ideal = sc(dpi, 36);
    let row_min = sc(dpi, 22);
    let row_h = if n_show > 0 {
        (avail / n_show).clamp(row_min, row_ideal)
    } else {
        row_ideal
    };
    for i in 0..PAGE_N {
        show[i] = page_match(q, i);
        if !show[i] {
            continue;
        }
        nav[i] = RECT { left: sc(dpi, 8), top: y, right: nav_w - sc(dpi, 8), bottom: y + row_h };
        y += row_h;
    }
    // No page matches: leave the body empty so paint can show the miss message
    // instead of the retained page (Shortcuts would otherwise lay out an empty table).
    let miss = search_miss(q);
    let mut g = Geo {
        nav_w,
        nav,
        show,
        search,
        content,
        title: RECT::default(),
        footer,
        close,
        hint,
        items: Vec::new(),
        scroll_max: 0,
        track: RECT::default(),
        thumb: RECT::default(),
        has_bar: false,
    };
    if miss {
        return g;
    }
    // Lay out once to learn the height, then again inset for the scrollbar if needed.
    // A scrollbar narrows the shortcut column, and that can wrap another chord line,
    // so the height that is painted (not the wider first pass) decides the scroll range.
    let natural = fill_items(&mut g, sn, false);
    let view_h = (content.bottom - content.top).max(1);
    let mut has_bar = natural > view_h;
    g.items.clear();
    let mut content_h = fill_items(&mut g, sn, has_bar);
    if !has_bar && content_h > view_h {
        has_bar = true;
        g.items.clear();
        content_h = fill_items(&mut g, sn, true);
    }
    g.has_bar = has_bar;
    g.scroll_max = (content_h - view_h).max(0);
    if g.has_bar {
        let track = RECT {
            left: rc.right - sc(dpi, 10),
            top: content.top + sc(dpi, 8),
            right: rc.right - sc(dpi, 4),
            bottom: content.bottom - sc(dpi, 8),
        };
        let span = (track.bottom - track.top).max(1);
        let thumb_h = (span * view_h / content_h.max(view_h)).clamp(sc(dpi, 24), span);
        let travel = (span - thumb_h).max(1);
        let top = track.top + if g.scroll_max == 0 { 0 } else { sn.scroll.clamp(0, g.scroll_max) * travel / g.scroll_max };
        g.thumb = RECT { left: track.left, top, right: track.right, bottom: top + thumb_h };
        g.track = track;
    }
    g
}

fn fill_items(g: &mut Geo, sn: &Snap, bar: bool) -> i32 {
    let dpi = sn.dpi.max(96);
    let pad = sc(dpi, 28);
    let right_pad = if bar { sc(dpi, 18) } else { 0 };
    let left = g.content.left + pad;
    let right = g.content.right - pad - right_pad;
    let start = g.content.top + sc(dpi, 16);
    let mut y = start - sn.scroll;
    g.title = RECT { left, top: y, right, bottom: y + sc(dpi, 32) };
    y += sc(dpi, 32) + sc(dpi, 16);
    let page = sn.page;
    let rq = row_q(&sn.query, page);
    let gap = sc(dpi, 4);
    let mut ev_head = false;
    let mut wm_head = false;
    let mut preview_head = false;
    for spec in page_cards(page) {
        if !rq.is_empty() && !card_hit(spec, rq) {
            continue;
        }
        if is_ev_card(spec) {
            if !ev_head {
                g.items.push(Item::Head(RECT { left, top: y, right, bottom: y + sc(dpi, 28) }, EV_HEAD));
                y += sc(dpi, 28);
                ev_head = true;
            }
        }
        if is_wm_card(spec) {
            if !wm_head {
                g.items.push(Item::Head(RECT { left, top: y, right, bottom: y + sc(dpi, 28) }, WM_HEAD));
                y += sc(dpi, 28);
                wm_head = true;
            }
        }
        if is_preview_card(spec) {
            if !preview_head {
                g.items.push(Item::Head(RECT { left, top: y, right, bottom: y + sc(dpi, 28) }, PREVIEW_HEAD));
                y += sc(dpi, 28);
                preview_head = true;
            }
        }
        let h = card_h(spec, dpi);
        let rect = RECT { left, top: y, right, bottom: y + h };
        g.items.push(Item::Card(card_item(rect, *spec, dpi)));
        y += h + gap;
    }
    if page == 4 {
        y = fav_items(g, sn, left, right, y, rq);
    }
    if page == 5 {
        y = key_items(g, sn, left, right, y, rq);
    }
    if page == CTX_PAGE {
        y = ctx_items(g, sn, left, right, y, rq);
    }
    (y + sn.scroll) - start + sc(dpi, 16)
}

/// ASCII is one cell. Hangul and kana are two, same rule as the target chips.
fn ink_w(label: &str, dpi: i32) -> i32 {
    let mut text_w = 0i32;
    for ch in label.chars() {
        text_w += if ch.is_ascii() { sc(dpi, 7) } else { sc(dpi, 14) };
    }
    text_w
}

fn seg_w(label: &str, dpi: i32) -> i32 {
    ink_w(label, dpi) + sc(dpi, 32)
}

/// Reset sits on `right`. Refresh sits to its left with `gap` between them.
/// A pair wider than the row shrinks and keeps that gap, and neither rect crosses `left`.
fn ctx_bar_rects(left: i32, right: i32, top: i32, bh: i32, gap: i32, reset_w: i32, refresh_w: i32) -> (RECT, RECT) {
    let right = right.max(left);
    let row = right - left;
    let gap = gap.max(0);
    let mut reset_w = reset_w.max(0);
    let mut refresh_w = refresh_w.max(0);
    if gap >= row {
        let edge = RECT { left: right, top, right, bottom: top + bh };
        return (edge, edge);
    }
    let room = row - gap;
    if reset_w + refresh_w > room {
        let sum = (reset_w + refresh_w).max(1);
        if room >= 2 {
            reset_w = (reset_w * room / sum).clamp(1, room - 1);
            refresh_w = room - reset_w;
        } else {
            reset_w = room;
            refresh_w = 0;
        }
    }
    let reset_left = right - reset_w;
    let refresh_right = reset_left - gap;
    (
        RECT { left: reset_left, top, right, bottom: top + bh },
        RECT { left: refresh_right - refresh_w, top, right: refresh_right, bottom: top + bh },
    )
}

fn ctx_head(g: &mut Geo, left: i32, right: i32, y: i32, dpi: i32, key: crate::Key) -> i32 {
    let h = sc(dpi, 28);
    g.items.push(Item::Head(RECT { left, top: y, right, bottom: y + h }, key));
    y + h
}

fn ctx_note(g: &mut Geo, left: i32, right: i32, y: i32, dpi: i32, key: crate::Key) -> i32 {
    let h = sc(dpi, 40);
    g.items.push(Item::Note(RECT { left, top: y, right, bottom: y + h }, key));
    y + h + sc(dpi, 8)
}

fn ctx_simple(g: &mut Geo, left: i32, right: i32, y: i32, dpi: i32, id: &str, name: &str, on: bool, kind: u8) -> i32 {
    let h = sc(dpi, 48);
    let rect = RECT { left, top: y, right, bottom: y + h };
    let tick = sc(dpi, 16);
    let mid = y + h / 2;
    let mark = RECT { left: left + sc(dpi, 14), top: mid - tick / 2, right: left + sc(dpi, 30), bottom: mid + tick / 2 };
    g.items.push(Item::CtxRow {
        id: id.to_string(),
        ids: Vec::new(),
        scopes: Vec::new(),
        rect,
        mark,
        chev: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        name: name.to_string(),
        detail: String::new(),
        raw: String::new(),
        tick: if on { crate::shell::ctxmenu::Tick::On } else { crate::shell::ctxmenu::Tick::Off },
        chips: Vec::new(),
        packaged: true,
        kind,
    });
    y + h + sc(dpi, 6)
}

fn ctx_items(g: &mut Geo, sn: &Snap, left: i32, right: i32, mut y: i32, rq: &str) -> i32 {
    let dpi = sn.dpi.max(96);
    let sh = sc(dpi, 32);
    let gap = sc(dpi, 8);
    let classic = RECT { left, top: y, right: left + seg_w(tx(CTX_CLASSIC), dpi), bottom: y + sh };
    let win11 = RECT { left: classic.right, top: y, right: classic.right + seg_w(tx(CTX_WIN11), dpi), bottom: y + sh };
    g.items.push(Item::CtxSeg { classic, win11 });
    y += sh + gap;
    let (win11_view, pack_on, off, on, seen, quiet, builtin_off, maguro_off) = app(|a| {
        (
            a.s.ctx_win11_view,
            a.s.ctx_packaged_on.clone(),
            a.s.ctx_off.clone(),
            a.s.ctx_on.clone(),
            a.s.ctx_labels.clone(),
            a.s.ctx_quiet.clone(),
            a.s.ctx_builtin_off.clone(),
            a.s.ctx_maguro_off.clone(),
        )
    });
    let rows = if win11_view { Vec::new() } else { crate::shell::ctxmenu::ui_rows(&off, &on, &seen, &quiet, rq) };
    let pack_rows = if win11_view { crate::shell::ctxpack::ui_rows(&pack_on, rq) } else { Vec::new() };
    // Measured in the dialog font on every layout, so a language or DPI change
    // resizes the pair. "Reset to all enabled" is wider than "모두 사용".
    let reset_w = win::ctx_btn_w(sn.font, dpi, tx(CTX_RESET_L));
    let refresh_w = win::ctx_btn_w(sn.font, dpi, tx(CTX_REFRESH_L));
    let bh = sc(dpi, crate::BTN_H_FOOTER);
    let (reset, refresh) = ctx_bar_rects(left, right, y, bh, gap, reset_w, refresh_w);
    g.items.push(Item::CtxBar { reset, refresh });
    y += bh + sc(dpi, 12);
    if win11_view {
        if rq.is_empty() || has(tx(CTX_WIN11_NOTE), rq) {
            y = ctx_note(g, left, right, y, dpi, CTX_WIN11_NOTE);
        }
        if pack_rows.is_empty() {
            g.items.push(Item::CtxEmpty(RECT { left, top: y, right, bottom: y + sc(dpi, 36) }, CTX_WIN11_EMPTY));
            return y + sc(dpi, 44);
        }
        for row in pack_rows {
            let sub = !row.detail.is_empty();
            let h = sc(dpi, if sub { 64 } else { 48 });
            let rect = RECT { left, top: y, right, bottom: y + h };
            let tick_px = sc(dpi, 16);
            let mid = if sub { y + sc(dpi, 8) + sc(dpi, 11) } else { y + h / 2 };
            let mark = RECT { left: left + sc(dpi, 14), top: mid - tick_px / 2, right: left + sc(dpi, 30), bottom: mid + tick_px / 2 };
            let chips = ctx_chips(row.targets, rect, dpi);
            g.items.push(Item::CtxRow {
                id: row.id,
                ids: Vec::new(),
                scopes: Vec::new(),
                rect,
                mark,
                chev: RECT { left: 0, top: 0, right: 0, bottom: 0 },
                name: row.name,
                detail: row.detail,
                raw: String::new(),
                tick: if row.on { crate::shell::ctxmenu::Tick::On } else { crate::shell::ctxmenu::Tick::Off },
                chips,
                packaged: true,
                kind: CTX_KIND_PACK,
            });
            y += h + sc(dpi, 6);
        }
        return y;
    }
    let builtin_q = if rq.is_empty() || has(tx(CTX_BUILTIN_HEAD), rq) || has(tx(CTX_NOTE), rq) { "" } else { rq };
    let builtin_rows = crate::shell::ctxmenu::builtin_ui(&builtin_off, builtin_q);
    if rq.is_empty() || !builtin_rows.is_empty() || has(tx(CTX_BUILTIN_HEAD), rq) || has(tx(CTX_NOTE), rq) {
        y = ctx_head(g, left, right, y, dpi, CTX_BUILTIN_HEAD);
        if rq.is_empty() || has(tx(CTX_NOTE), rq) {
            y = ctx_note(g, left, right, y, dpi, CTX_NOTE);
        }
        for (id, key, on) in builtin_rows {
            y = ctx_simple(g, left, right, y, dpi, id, tx(key), on, CTX_KIND_BUILTIN);
        }
    }
    let maguro_q = if rq.is_empty() || has(tx(CTX_MAGURO_HEAD), rq) { "" } else { rq };
    let maguro_rows = crate::shell::ctxmenu::maguro_ui(&maguro_off, maguro_q);
    if rq.is_empty() || !maguro_rows.is_empty() || has(tx(CTX_MAGURO_HEAD), rq) {
        y = ctx_head(g, left, right, y, dpi, CTX_MAGURO_HEAD);
        for (id, key, on) in maguro_rows {
            y = ctx_simple(g, left, right, y, dpi, id, tx(key), on, CTX_KIND_MAGURO);
        }
    }
    let show_other = rq.is_empty() || !rows.is_empty() || has(tx(CTX_OTHER_HEAD), rq) || has(tx(CTX_EMPTY), rq);
    if show_other {
        y = ctx_head(g, left, right, y, dpi, CTX_OTHER_HEAD);
    }
    if rows.is_empty() {
        if show_other {
            g.items.push(Item::CtxEmpty(RECT { left, top: y, right, bottom: y + sc(dpi, 36) }, CTX_EMPTY));
            return y + sc(dpi, 44);
        }
        return y;
    }
    for row in rows {
        let sub = !row.detail.is_empty() || !row.raw.is_empty();
        let h = sc(dpi, if sub { 64 } else { 48 });
        let rect = RECT { left, top: y, right, bottom: y + h };
        let tick = sc(dpi, 16);
        let mid = if sub { y + sc(dpi, 8) + sc(dpi, 11) } else { y + h / 2 };
        let mark = RECT { left: left + sc(dpi, 14), top: mid - tick / 2, right: left + sc(dpi, 30), bottom: mid + tick / 2 };
        let chev = RECT { left: mark.right + sc(dpi, 2), top: y, right: mark.right + sc(dpi, 26), bottom: y + h };
        let chips = ctx_chips(row.targets, rect, dpi);
        let open = sn.ctx_open.iter().any(|id| id == &row.id);
        g.items.push(Item::CtxRow {
            id: row.id.clone(),
            ids: row.ids.clone(),
            scopes: row.scopes.clone(),
            rect,
            mark,
            chev,
            name: row.name,
            detail: row.detail,
            raw: row.raw,
            tick: row.tick,
            chips,
            packaged: false,
            kind: CTX_KIND_CLASSIC,
        });
        y += h;
        if open {
            for (i, bit) in crate::shell::ctxmenu::target_bits().into_iter().enumerate() {
                if row.targets & bit == 0 {
                    continue;
                }
                let sh = sc(dpi, 36);
                let sub = RECT { left: left + sc(dpi, 36), top: y, right, bottom: y + sh };
                let sbox = RECT {
                    left: sub.left + sc(dpi, 14),
                    top: y + (sh - sc(dpi, 16)) / 2,
                    right: sub.left + sc(dpi, 30),
                    bottom: y + (sh + sc(dpi, 16)) / 2,
                };
                g.items.push(Item::CtxSub {
                    ids: row.ids.clone(),
                    scopes: row.scopes.clone(),
                    bit,
                    rect: sub,
                    mark: sbox,
                    tick: row.subs[i],
                });
                y += sh;
            }
        }
        y += sc(dpi, 6);
    }
    y
}

fn ctx_chips(targets: u8, rect: RECT, dpi: i32) -> Vec<(u8, RECT)> {
    let mut x = rect.right - sc(dpi, 12);
    let mut out = Vec::new();
    for bit in crate::shell::ctxmenu::target_bits().into_iter().rev() {
        if targets & bit == 0 {
            continue;
        }
        let label = crate::shell::ctxmenu::target_label(bit);
        // Hangul and kana are about twice an ASCII cell. A flat 7px count clips "드라이브" to "드라…".
        let mut text_w = 0i32;
        for ch in label.chars() {
            text_w += if ch.is_ascii() { sc(dpi, 7) } else { sc(dpi, 14) };
        }
        let w = sc(dpi, 20) + text_w;
        let chip_h = sc(dpi, 20);
        let row_h = rect.bottom - rect.top;
        let top = if row_h > sc(dpi, 52) { rect.top + sc(dpi, 8) } else { rect.top + (row_h - chip_h) / 2 };
        let r = RECT { left: x - w, top, right: x, bottom: top + chip_h };
        x = r.left - sc(dpi, 6);
        out.push((bit, r));
    }
    out.reverse();
    out
}

fn card_item(rect: RECT, spec: Spec, dpi: i32) -> CardItem {
    let pad = sc(dpi, 16);
    let mut sw = Vec::new();
    let mut adv = [RECT::default(); 4];
    let ctl = match spec.ctl {
        Ctl::Toggle(_) => right_box(rect, sc(dpi, 40), sc(dpi, 20), pad),
        Ctl::EvStatus | Ctl::WmStatus => RECT { left: rect.right - pad, top: rect.top, right: rect.right - pad, bottom: rect.bottom },
        Ctl::EvAct => right_box(rect, sc(dpi, 200), sc(dpi, crate::BTN_H_FOOTER), pad),
        Ctl::WmPath => {
            let bw = sc(dpi, 108);
            let top = rect.top + sc(dpi, 12);
            let btn_h = sc(dpi, crate::BTN_H_FOOTER);
            adv[0] = RECT { left: rect.right - pad - bw, top, right: rect.right - pad, bottom: top + btn_h };
            let eh = sc(dpi, 32);
            RECT { left: rect.left + pad, top: rect.bottom - sc(dpi, 12) - eh, right: rect.right - pad, bottom: rect.bottom - sc(dpi, 12) }
        }
        Ctl::CopyEng => right_box(rect, sc(dpi, 140), sc(dpi, 22), pad),
        Ctl::Lang | Ctl::Face | Ctl::Start | Ctl::Theme | Ctl::ViewMode | Ctl::StartDir | Ctl::DelMode | Ctl::NewName | Ctl::Drop | Ctl::Layout | Ctl::SideOrder => {
            right_box(rect, sc(dpi, 230), sc(dpi, 32), pad)
        }
        Ctl::Sess => right_box(rect, sc(dpi, 108), sc(dpi, crate::BTN_H_FOOTER), pad),
        Ctl::About => {
            let bw = sc(dpi, 240);
            let btn_h = sc(dpi, crate::BTN_H_FOOTER);
            let gap = sc(dpi, 6);
            let total = btn_h * 2 + gap;
            let top = rect.top + ((rect.bottom - rect.top) - total) / 2;
            let right = rect.right - pad;
            let left = right - bw;
            adv[0] = RECT { left, top: top + btn_h + gap, right, bottom: top + total };
            RECT { left, top, right, bottom: top + btn_h }
        }
        Ctl::Accent => {
            let btn = right_box(rect, sc(dpi, 108), sc(dpi, crate::BTN_H_FOOTER), pad);
            let mut x = btn.left - sc(dpi, 10) - sc(dpi, 22);
            for _ in 0..6 {
                sw.push(RECT { left: x, top: (rect.top + rect.bottom) / 2 - sc(dpi, 11), right: x + sc(dpi, 22), bottom: (rect.top + rect.bottom) / 2 + sc(dpi, 11) });
                x -= sc(dpi, 28);
            }
            sw.reverse();
            RECT { left: sw.first().map(|r| r.left).unwrap_or(btn.left), ..btn }
        }
        Ctl::Adv | Ctl::AdvReset | Ctl::FolderDefault | Ctl::FolderReset | Ctl::FolderClear => {
            let (n, bw) = match spec.ctl {
                Ctl::Adv => (3, sc(dpi, 108)),
                Ctl::FolderDefault => (1, sc(dpi, 188)),
                Ctl::FolderReset | Ctl::FolderClear => (1, sc(dpi, 132)),
                _ => (1, sc(dpi, 96)),
            };
            let gap = sc(dpi, 6);
            let total = bw * n + gap * (n - 1);
            let mut x = rect.right - pad - total;
            // The settings-file card is taller so the path can use the full width under the buttons.
            let btn_h = sc(dpi, crate::BTN_H_FOOTER);
            let top = if spec.ctl == Ctl::Adv { rect.top + sc(dpi, 14) } else { (rect.top + rect.bottom) / 2 - btn_h / 2 };
            for i in 0..n as usize {
                adv[i] = RECT { left: x, top, right: x + bw, bottom: top + btn_h };
                x += bw + gap;
            }
            RECT { left: adv[0].left, top: adv[0].top, right: rect.right - pad, bottom: adv[0].bottom }
        }
    };
    // The accent button is the right-hand part of `ctl`; keep that as the button rect via adv[0] unused.
    // Swatches live in `sw`. The button itself is ctl's right sc(108).
    let ctl = if spec.ctl == Ctl::Accent {
        RECT { left: ctl.right - sc(dpi, 108), ..ctl }
    } else {
        ctl
    };
    CardItem { spec, rect, ctl, sw, adv }
}

/// Which face a settings line is drawn with. The hover measure uses the same face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TipFace {
    Body,
    Small,
    Title,
}

/// `paint_label` or `paint_meta`. Colour only; both are one line with an end ellipsis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TipInk {
    Text,
    Sub,
}

/// One single-line settings string that may end in an ellipsis.
#[derive(Clone, Debug)]
struct TipLine {
    rect: RECT,
    text: String,
    face: TipFace,
    ink: TipInk,
    /// Intersect with the content viewport before hit-testing. Nav and the footer are not clipped.
    clip: bool,
}

/// Strings painted on one card. Rects still come from the control kind, not from wrapping.
struct CardText {
    title: String,
    desc: String,
    more: String,
    stack: Vec<String>,
}

struct TipHit<'a> {
    line: &'a TipLine,
    /// Visible part of the line. The bubble anchors here. Truncation uses the full line width.
    anchor: RECT,
}

fn intersect_rect(a: RECT, b: RECT) -> Option<RECT> {
    let r = RECT {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    (r.right > r.left && r.bottom > r.top).then_some(r)
}

/// Full text for a hover tip, or none when `text` is empty or already fits in the box.
/// Wider than the box is the address bar's single-line rule: that is when the end ellipsis is drawn.
fn ellipsis_tip<'a>(text: &'a str, text_px: i32, box_px: i32) -> Option<&'a str> {
    if text.is_empty() || !crate::addr_line_truncated(text_px, box_px) {
        None
    } else {
        Some(text)
    }
}

fn line_tip<'a>(line: &'a TipLine, text_px: i32) -> Option<&'a str> {
    ellipsis_tip(&line.text, text_px, line.rect.right - line.rect.left)
}

fn push_tip(out: &mut Vec<TipLine>, rect: RECT, text: &str, face: TipFace, ink: TipInk, clip: bool) {
    if text.is_empty() || rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    out.push(TipLine { rect, text: text.to_string(), face, ink, clip });
}

/// Title, description, and the extra line on a card. The card rect is already laid out;
/// this only names the boxes `draw_card` paints, so a tip can use the same boxes.
fn card_tip_lines(c: &CardItem, dpi: i32, copy: &CardText) -> Vec<TipLine> {
    let dpi = dpi.max(96);
    let mut out = Vec::new();
    if c.spec.ctl == Ctl::WmPath {
        let title_r = RECT {
            left: c.rect.left + sc(dpi, 16),
            top: c.rect.top + sc(dpi, 12),
            right: c.adv[0].left - sc(dpi, 12),
            bottom: c.adv[0].bottom,
        };
        push_tip(&mut out, title_r, &copy.title, TipFace::Body, TipInk::Text, true);
        let desc_r = RECT {
            left: c.rect.left + sc(dpi, 16),
            top: c.adv[0].bottom + sc(dpi, 2),
            right: c.rect.right - sc(dpi, 16),
            bottom: c.ctl.top - sc(dpi, 4),
        };
        push_tip(&mut out, desc_r, &copy.desc, TipFace::Small, TipInk::Sub, true);
        return out;
    }
    if c.spec.ctl == Ctl::About {
        let text_r = RECT {
            left: c.rect.left + sc(dpi, 16),
            top: c.rect.top + sc(dpi, 12),
            right: c.ctl.left - sc(dpi, 12),
            bottom: c.rect.bottom - sc(dpi, 12),
        };
        let line = sc(dpi, 18);
        let title_line = RECT { bottom: text_r.top + sc(dpi, 20), ..text_r };
        push_tip(&mut out, title_line, &copy.title, TipFace::Body, TipInk::Text, true);
        let mut y = title_line.bottom;
        for s in &copy.stack {
            let r = RECT { top: y, bottom: (y + line).min(text_r.bottom), ..text_r };
            push_tip(&mut out, r, s, TipFace::Small, TipInk::Sub, true);
            y = r.bottom;
        }
        return out;
    }
    let text_r = RECT {
        left: c.rect.left + sc(dpi, 16),
        top: c.rect.top + sc(dpi, 12),
        right: c.ctl.left.min(c.sw.first().map(|s| s.left).unwrap_or(i32::MAX)) - sc(dpi, 12),
        bottom: c.rect.bottom - sc(dpi, 12),
    };
    let title_line = if tx(c.spec.desc).is_empty() {
        text_r
    } else {
        RECT { bottom: text_r.top + sc(dpi, 20), ..text_r }
    };
    let title_ink = if c.spec.live { TipInk::Text } else { TipInk::Sub };
    push_tip(&mut out, title_line, &copy.title, TipFace::Body, title_ink, true);
    if c.spec.ctl == Ctl::EvStatus || c.spec.ctl == Ctl::WmStatus {
        let line = sc(dpi, 18);
        let desc_r = RECT { top: title_line.bottom, bottom: title_line.bottom + line, ..text_r };
        if c.spec.ctl == Ctl::WmStatus {
            push_tip(&mut out, desc_r, &copy.desc, TipFace::Small, TipInk::Text, true);
            let more = RECT { top: desc_r.bottom, bottom: (desc_r.bottom + line).min(text_r.bottom), ..text_r };
            push_tip(&mut out, more, &copy.more, TipFace::Small, TipInk::Sub, true);
        } else {
            push_tip(&mut out, desc_r, &copy.desc, TipFace::Small, TipInk::Text, true);
        }
    } else if c.spec.ctl == Ctl::EvAct {
        let line = sc(dpi, 18);
        let desc_r = RECT { top: title_line.bottom, bottom: (title_line.bottom + line).min(text_r.bottom), ..text_r };
        push_tip(&mut out, desc_r, &copy.desc, TipFace::Small, TipInk::Sub, true);
    } else if c.spec.ctl == Ctl::Adv {
        let line = sc(dpi, 18);
        let desc_r = RECT { top: title_line.bottom, bottom: title_line.bottom + line, ..text_r };
        push_tip(&mut out, desc_r, &copy.desc, TipFace::Small, TipInk::Sub, true);
        let path_r = RECT {
            left: c.rect.left + sc(dpi, 16),
            top: desc_r.bottom,
            right: c.rect.right - sc(dpi, 16),
            bottom: c.rect.bottom - sc(dpi, 6),
        };
        push_tip(&mut out, path_r, &copy.more, TipFace::Small, TipInk::Text, true);
    } else if c.spec.ctl == Ctl::Toggle(TG_CLIP) || c.spec.ctl == Ctl::Toggle(TG_FOLDER) {
        let line = sc(dpi, 16);
        let desc_r = RECT { top: title_line.bottom, bottom: (title_line.bottom + line).min(text_r.bottom), ..text_r };
        push_tip(&mut out, desc_r, &copy.desc, TipFace::Small, TipInk::Sub, true);
        let more = RECT { top: desc_r.bottom, bottom: text_r.bottom, ..text_r };
        push_tip(&mut out, more, &copy.more, TipFace::Small, TipInk::Text, true);
    } else if !tx(c.spec.desc).is_empty() {
        push_tip(&mut out, RECT { top: title_line.bottom, ..text_r }, &copy.desc, TipFace::Small, TipInk::Sub, true);
    }
    out
}

/// Nav labels, the page title, section heads, notes, and every card line.
/// `cards` supplies the strings `draw_card` paints, including live status text.
fn settings_tip_lines(g: &Geo, page: usize, dpi: i32, mut cards: impl FnMut(&CardItem) -> CardText) -> Vec<TipLine> {
    let dpi = dpi.max(96);
    let mut out = Vec::new();
    if !g.show.iter().any(|s| *s) {
        let r = RECT {
            left: sc(dpi, 16),
            top: g.search.bottom + sc(dpi, 12),
            right: g.nav_w - sc(dpi, 8),
            bottom: g.search.bottom + sc(dpi, 40),
        };
        push_tip(&mut out, r, tx(NONE), TipFace::Small, TipInk::Sub, false);
    }
    for i in 0..PAGE_N {
        if !g.show[i] {
            continue;
        }
        let r = g.nav[i];
        push_tip(&mut out, RECT { left: r.left + sc(dpi, 14), ..r }, tx(PAGES[i]), TipFace::Body, TipInk::Text, false);
    }
    push_tip(&mut out, g.hint, tx(FOOT), TipFace::Small, TipInk::Sub, false);
    if page < PAGES.len() {
        push_tip(&mut out, g.title, tx(PAGES[page]), TipFace::Title, TipInk::Text, true);
    }
    for item in &g.items {
        match item {
            Item::Card(c) => out.extend(card_tip_lines(c, dpi, &cards(c))),
            Item::Head(r, key) => push_tip(&mut out, *r, tx(*key), TipFace::Body, TipInk::Text, true),
            Item::Note(r, key) | Item::CtxEmpty(r, key) => push_tip(&mut out, *r, tx(*key), TipFace::Small, TipInk::Sub, true),
            Item::Alert(r) => {
                if let Some(note) = crate::cliphot::registration_notice() {
                    push_tip(&mut out, *r, &note, TipFace::Small, TipInk::Text, true);
                }
            }
            _ => {}
        }
    }
    out
}

/// The top-most line under `(x, y)`. Clipped lines only count inside `content`.
fn tip_hit<'a>(lines: &'a [TipLine], x: i32, y: i32, content: RECT) -> Option<TipHit<'a>> {
    lines.iter().rev().find_map(|line| {
        let anchor = if line.clip { intersect_rect(line.rect, content)? } else { line.rect };
        inside(anchor, x, y).then_some(TipHit { line, anchor })
    })
}

/// Stored favourites tree, depth-first, including children of a collapsed group.
fn fav_tree_rows() -> Vec<crate::FavRow> {
    app(|a| {
        a.s.ensure_fav_tree();
        crate::tree_rows(&a.s.tree)
    })
}

fn fav_node(i: usize) -> Option<crate::FavRow> {
    fav_tree_rows().get(i).cloned()
}

/// Restore button on the title row: right edge, label width, centred on the title.
/// A long label grows until it would cover the page name, then it stops.
fn restore_btn_rect(left: i32, right: i32, title: RECT, page_title: &str, dpi: i32) -> RECT {
    let bh = sc(dpi, crate::BTN_H_FOOTER);
    let gap = sc(dpi, RESTORE_TITLE_GAP_DIP);
    let min_w = sc(dpi, crate::BTN_MIN_W);
    let span = (right - left).max(0);
    let spare = span.saturating_sub(ink_w(page_title, dpi).saturating_add(gap));
    let want = seg_w(tx(RESTORE_FAV), dpi).max(min_w);
    let bw = if spare >= want {
        want
    } else if spare >= min_w {
        spare
    } else {
        min_w.min(span)
    };
    let top = title.top + ((title.bottom - title.top) - bh).max(0) / 2;
    RECT { left: right - bw, top, right, bottom: top + bh }
}

fn fav_items(g: &mut Geo, sn: &Snap, left: i32, right: i32, y: i32, rq: &str) -> i32 {
    let dpi = sn.dpi.max(96);
    let all = fav_tree_rows();
    let rows = crate::filter_fav_rows(&all, rq);
    let show_list = rq.is_empty() || !rows.is_empty();
    let show_restore = rq.is_empty() || has(tx(RESTORE_FAV), rq);
    if !show_list && !show_restore {
        return y;
    }
    if show_restore {
        let rect = restore_btn_rect(left, right, g.title, tx(PAGES[sn.page]), dpi);
        let gap = sc(dpi, RESTORE_TITLE_GAP_DIP);
        g.title.right = (rect.left - gap).max(g.title.left);
        g.items.push(Item::FavRestore(rect));
    }
    if !show_list {
        return y;
    }
    // The page title is the heading. The table's own name/path row stays in the board.
    let mut board = crate::layout_fav_board(&rows, left, right, y, dpi);
    let gap = if board.slots.is_empty() { 0 } else { sc(dpi, crate::FAV_END_GAP_DIP) };
    board.table.bottom = board.table.bottom.saturating_add(gap);
    let tail = board.bottom + gap;
    g.items.push(Item::Table(board.table));
    g.items.push(Item::FavHead(board.head));
    if let Some(rect) = board.empty {
        g.items.push(Item::FavRow { i: usize::MAX, rect, rename: RECT::default(), btn: RECT::default() });
    }
    for slot in board.slots {
        g.items.push(Item::FavRow { i: slot.index, rect: slot.rect, rename: slot.rename, btn: slot.delete });
    }
    tail + sc(dpi, 8)
}

/// Table edges and the bottom of the last real favourites row. The root-end gap starts there.
fn fav_tail(g: &Geo) -> Option<(i32, i32, i32)> {
    let table = g.items.iter().find_map(|it| match it {
        Item::Table(r) => Some(*r),
        _ => None,
    })?;
    let bottom = g.items.iter().filter_map(|it| match it {
        Item::FavRow { i, rect, .. } if *i != usize::MAX => Some(rect.bottom),
        _ => None,
    }).max()?;
    Some((table.left, table.right, bottom))
}

fn key_items(g: &mut Geo, sn: &Snap, left: i32, right: i32, mut y: i32, rq: &str) -> i32 {
    // A nav query that matches no page must not fall through to this empty table.
    // `rq` filters rows, but the bar, header and a blank row were still emitted.
    if search_miss(&sn.query) {
        return y;
    }
    let dpi = sn.dpi.max(96);
    // Both queries apply: a key typed in the page box, and a nav query that did not match the title.
    let rows: Vec<usize> = (0..crate::keys::len()).filter(|&i| {
        (rq.is_empty() || key_hit_i(i, rq)) && (sn.keyq.is_empty() || key_hit_i(i, &sn.keyq))
    }).collect();
    let reset = right_box(RECT { left, top: y, right, bottom: y + sc(dpi, 40) }, sc(dpi, 210), sc(dpi, crate::BTN_H_FOOTER), 0);
    let edit = RECT { left, top: reset.top, right: reset.left - sc(dpi, 8), bottom: reset.bottom };
    g.items.push(Item::KeyBar { edit, reset });
    y += sc(dpi, 48);
    let head_h = sc(dpi, 32);
    let table_top = y;
    let probe = RECT { left, top: 0, right, bottom: 0 };
    let labels: Vec<String> = rows.iter().map(|&i| crate::keys::chord_text(i)).collect();
    let heights = unsafe { win::key_row_heights(&labels, probe, dpi, sn.mono) };
    let body: i32 = heights.iter().sum();
    let table = RECT { left, top: table_top, right, bottom: table_top + head_h + body };
    g.items.push(Item::Table(table));
    g.items.push(Item::KeyHead(RECT { left, top: table_top, right, bottom: table_top + head_h }));
    y = table_top + head_h;
    if rows.is_empty() {
        let h = heights.first().copied().unwrap_or(sc(dpi, 40));
        g.items.push(Item::KeyRow { i: usize::MAX, rect: RECT { left, top: y, right, bottom: y + h }, change: RECT::default(), reset: RECT::default() });
        y += h;
    }
    for (n, i) in rows.into_iter().enumerate() {
        let h = heights.get(n).copied().unwrap_or(sc(dpi, 40));
        let rect = RECT { left, top: y, right, bottom: y + h };
        let (change, reset) = win::key_btn_rects(rect, dpi);
        g.items.push(Item::KeyRow { i, rect, change, reset });
        y += h;
    }
    y += sc(dpi, 8);
    g.items.push(Item::Note(RECT { left, top: y, right, bottom: y + sc(dpi, 40) }, KEY_NOTE));
    y += sc(dpi, 40);
    if crate::cliphot::registration_notice().is_some() {
        g.items.push(Item::Alert(RECT { left, top: y, right, bottom: y + sc(dpi, 36) }));
        y += sc(dpi, 36);
    }
    y
}

fn is_ev_card(spec: &Spec) -> bool {
    matches!(spec.ctl, Ctl::EvStatus | Ctl::EvAct | Ctl::Toggle(TG_EV))
}

fn is_wm_card(spec: &Spec) -> bool {
    matches!(spec.ctl, Ctl::WmStatus | Ctl::WmPath)
}

fn is_preview_card(spec: &Spec) -> bool {
    matches!(spec.ctl, Ctl::Toggle(TG_PREVIEW) | Ctl::Toggle(TG_SPACE) | Ctl::Toggle(TG_WHEEL))
}

fn toggle_on(id: u8) -> bool {
    match id {
        TG_SINGLE => app(|a| a.s.single),
        TG_ONE => app(|a| a.s.one_window),
        TG_DBLUP => app(|a| a.s.dblup),
        TG_ARCHIVES => app(|a| a.s.open_archives),
        TG_HIDDEN => unsafe { super::hidden() },
        TG_BAR => app(|a| a.s.bar),
        TG_DRIVES => app(|a| a.s.drive_buttons),
        TG_VTABS => app(|a| a.s.vertical_tabs),
        TG_EXT => app(|a| a.s.ext),
        TG_TREE => app(|a| a.s.side_shown()),
        TG_SIDE_FAV => app(|a| a.s.show_fav()),
        TG_SIDE_TREE => app(|a| a.s.show_tree()),
        TG_PREVIEW => app(|a| a.s.preview_on),
        TG_EDGE => app(|a| a.s.edge),
        TG_CONFIRM => app(|a| a.s.confirm),
        TG_AUTOSAVE => app(|a| a.s.autosave),
        TG_DOT => app(|a| a.s.dot),
        TG_UPDATE => app(|a| a.s.update_check),
        TG_EV => app(|a| a.s.use_everything),
        TG_SPACE => app(|a| a.s.space_preview),
        TG_WHEEL => app(|a| a.s.peek_wheel_nav),
        TG_REMEMBER => app(|a| a.s.remember_views),
        TG_FSIZE => app(|a| a.s.folder_sizes),
        TG_FSIZE_NET => app(|a| a.s.folder_sizes_network),
        TG_MARKS => app(|a| a.s.show_mark_stars),
        TG_FAST => app(|a| a.s.fast_copy),
        TG_DIALOG => app(|a| a.s.dialog_jump),
        TG_CLIP => app(|a| a.s.clip_hotkey),
        TG_CTX_LOG => app(|a| a.s.ctx_timing),
        TG_NATIVE => native_list(),
        TG_FOLDER => crate::folderapp::shown_on(),
        _ => false,
    }
}

fn ctl_id(c: Ctl) -> Option<i32> {
    Some(match c {
        Ctl::Lang => S_LANG,
        Ctl::Face => S_FACE,
        Ctl::Start => S_START,
        Ctl::Theme => S_THEME,
        Ctl::ViewMode => S_VIEW,
        Ctl::StartDir => S_DIR,
        Ctl::DelMode => S_DEL,
        Ctl::NewName => S_NEW,
        Ctl::Drop => S_DROP,
        Ctl::Layout => S_LAYOUT,
        Ctl::SideOrder => S_SIDE,
        Ctl::Sess => S_SESS,
        Ctl::About => S_UPDATE,
        Ctl::Accent => S_ACCENT,
        _ => return None,
    })
}


pub(crate) mod store;
mod win;
pub(crate) use win::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn ui_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    struct Lang(u8);
    impl Drop for Lang {
        fn drop(&mut self) {
            crate::UI.store(self.0, Ordering::Relaxed);
        }
    }

    fn lang(v: u8) -> Lang {
        let prev = crate::UI.load(Ordering::Relaxed);
        crate::UI.store(v, Ordering::Relaxed);
        Lang(prev)
    }

    #[test]
    fn about_nav_fits_above_footer_when_short() {
        let sn = shot(9, "");
        // Client shorter than 10*36 + search + footer — rows must compress.
        let rc = RECT { left: 0, top: 0, right: 1000, bottom: 420 };
        let g = geo(rc, &sn);
        assert!(g.show[9], "About nav must stay visible");
        assert!(
            g.nav[9].bottom <= g.footer.top,
            "About nav must sit above footer: {:?} vs footer {:?}",
            g.nav[9],
            g.footer
        );
        let cx = (g.nav[9].left + g.nav[9].right) / 2;
        let cy = (g.nav[9].top + g.nav[9].bottom) / 2;
        assert!(inside(g.nav[9], cx, cy));
    }

    #[test]
    fn about_card_has_a_check_button_and_no_link() {
        let _lock = ui_lock();
        let _keep = lang(0);
        assert_eq!(ctl_id(Ctl::About), Some(S_UPDATE));
        let card = RECT { left: 220, top: 40, right: 860, bottom: 160 };
        let item = card_item(card, ABOUT[0], 96);
        assert_eq!(item.ctl.bottom - item.ctl.top, crate::BTN_H_FOOTER);
        assert_eq!(item.ctl.right, card.right - 16);
        assert_eq!(item.adv[0].left, item.ctl.left);
        assert_eq!(item.adv[0].right, item.ctl.right);
        assert!(item.adv[0].top >= item.ctl.bottom);
        assert_eq!(item.adv[0].bottom - item.adv[0].top, crate::BTN_H_FOOTER);
        assert!(page_match("Uninstall", 9));
        assert_eq!(tx(crate::Key::Uninstall), "Uninstall");
        assert!(item.ctl.left > card.left + 16, "{:?}", item.ctl);
        assert!(page_match("check for updates", 9));
        assert!(page_match("check for updates", 7));
        assert_eq!(ABOUT[0].title, crate::Key::Maguro);
        assert_eq!(ABOUT[0].desc, crate::Key::FastMultiPaneFileManagerForWindows);
        let desc = tx(ABOUT[0].desc);
        let low = desc.to_ascii_lowercase();
        assert!(!low.contains("github"), "{desc}");
        assert!(!desc.contains("http"), "{desc}");
        assert!(!low.contains("samek86"), "{desc}");
        assert!(!desc.contains("efww/"), "{desc}");
    }

    fn shot(page: usize, query: &str) -> Snap {
        Snap {
            page,
            scroll: 0,
            dpi: 96,
            query: query.to_string(),
            keyq: String::new(),
            hot: None,
            cursor: None,
            font: HFONT::default(),
            small: HFONT::default(),
            bold: HFONT::default(),
            title_font: HFONT::default(),
            mono: HFONT::default(),
            icon: HFONT::default(),
            ctx_open: Vec::new(),
            fav_end: false,
        }
    }

    fn client() -> RECT {
        RECT { left: 0, top: 0, right: 1000, bottom: 700 }
    }

    #[test]
    fn no_results_copy_follows_the_language() {
        let _lock = ui_lock();
        let _keep = lang(0);
        assert_eq!(tx(NO_RESULTS), "No results");
        crate::UI.store(1, Ordering::Relaxed);
        assert_eq!(tx(NO_RESULTS), "검색 결과 없음");
        crate::UI.store(2, Ordering::Relaxed);
        assert_eq!(tx(NO_RESULTS), "検索結果なし");
    }

    #[test]
    fn typing_agy_does_not_open_shortcuts_or_lay_out_its_table() {
        let _lock = ui_lock();
        let _keep = lang(1);
        // "Ag" matches General first: the clipboard hint says "Maguro".
        // Shortcuts (PageUp / PageDown) and the sessions path also contain "ag".
        // "Agy" matches nothing. Keeping the page a prefix opened is what showed the empty table.
        assert!(page_match("Ag", 0));
        assert!(page_match("Ag", 5));
        assert!(page_match("Ag", 6));
        assert_eq!((0..PAGES.len()).find(|&p| page_match("Ag", p)), Some(0));
        assert!(search_miss("Agy"));
        assert!((0..PAGES.len()).all(|p| !page_match("Agy", p)));

        crate::UI.store(2, Ordering::Relaxed);
        assert_eq!((0..PAGES.len()).find(|&p| page_match("Ag", p)), Some(0));
        assert!(search_miss("Agy"));
        crate::UI.store(1, Ordering::Relaxed);

        let mut anchor = 0usize;
        let mut page = 0usize;
        for q in ["A", "Ag", "Agy"] {
            (anchor, page) = commit_search(anchor, page, q);
        }
        assert_eq!(anchor, 0);
        assert_eq!(page, 0, "Agy must not leave Shortcuts selected");

        let g = geo(client(), &shot(page, "Agy"));
        assert!(g.show.iter().all(|on| !*on), "nav has no items");
        assert!(g.items.is_empty(), "content must not lay out the shortcuts table");
        assert!(!g.has_bar);

        (anchor, page) = commit_search(anchor, page, "");
        assert_eq!((anchor, page), (0, 0));
        let restored = geo(client(), &shot(page, ""));
        assert!(restored.show.iter().all(|on| *on));
        assert!(!restored.items.is_empty(), "clearing the search restores the page");
    }

    #[test]
    fn a_miss_keeps_shortcuts_when_that_was_the_page_but_hides_the_table() {
        let _lock = ui_lock();
        let _keep = lang(0);
        assert_eq!(pick_search(5, 5, "Agy"), 5);
        assert_eq!(commit_search(5, 5, "Agy"), (5, 5));
        assert!(search_miss("Agy"));
        let g = geo(client(), &shot(5, "Agy"));
        assert!(g.items.is_empty());
        assert!(g.show.iter().all(|on| !*on));
        // The page the user picked still wins when the query actually matches it.
        crate::UI.store(1, Ordering::Relaxed);
        // The clipboard hint on General also says 단축키, so that word stays on page 0.
        // PageU is only a shortcut chord, so a search from General opens Shortcuts.
        assert_eq!(pick_search(0, 0, "PageU"), 5);
        assert_eq!(pick_search(2, 5, "단축키"), 5);
        assert!(!search_miss("단축키"));
        assert!(!search_miss(""));
    }

    #[test]
    fn default_folder_app_toggle_is_on_general_in_each_language() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let hit = |g: &Geo| g.items.iter().any(|it| matches!(it, Item::Card(c) if c.spec.ctl == Ctl::Toggle(TG_FOLDER)));
        let (anchor, page) = commit_search(2, 2, "Use as default folder app");
        assert_eq!((anchor, page), (2, 0));
        let g = geo(client(), &shot(page, "Use as default folder app"));
        assert!(g.show[0] && hit(&g));
        assert!(hit(&geo(client(), &shot(0, "Win+E and special folders"))));

        crate::UI.store(1, Ordering::Relaxed);
        let (_, page) = commit_search(0, 0, "기본 폴더 앱으로 사용");
        assert_eq!(page, 0);
        assert!(hit(&geo(client(), &shot(page, "기본 폴더 앱으로 사용"))));
        assert!(hit(&geo(client(), &shot(0, "특수 폴더"))));

        crate::UI.store(2, Ordering::Relaxed);
        let (_, page) = commit_search(0, 0, "既定のフォルダーアプリとして使用");
        assert_eq!(page, 0);
        assert!(hit(&geo(client(), &shot(page, "既定のフォルダーアプリとして使用"))));
        assert!(hit(&geo(client(), &shot(0, "特殊フォルダー"))));
    }

    #[test]
    fn default_folder_app_warns_before_uninstall() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let folder = GEN.iter().find(|c| c.ctl == Ctl::Toggle(TG_FOLDER)).unwrap();
        let plain = GEN.iter().find(|c| c.ctl == Ctl::Toggle(TG_SINGLE)).unwrap();
        assert!(!tx(plain.desc).is_empty());
        assert_eq!(card_h(plain, 96), 64);
        assert!(card_h(folder, 96) > 64, "the uninstall note needs a taller card");
        let laid = geo(client(), &shot(0, ""));
        let h = laid.items.iter().find_map(|it| match it {
            Item::Card(c) if c.spec.ctl == Ctl::Toggle(TG_FOLDER) => Some(c.rect.bottom - c.rect.top),
            _ => None,
        });
        assert_eq!(h, Some(card_h(folder, 96)));
        assert_eq!(
            tx(crate::Key::TurnOffBeforeUninstall),
            "If you want to remove Maguro completely, turn this switch off first, then delete it."
        );
        assert!(card_hit(folder, "remove Maguro completely"));
        let (anchor, page) = commit_search(2, 2, "remove Maguro completely");
        assert_eq!((anchor, page), (2, 0));
        let g = geo(client(), &shot(page, "remove Maguro completely"));
        assert!(g.show[0]);
        assert!(g.items.iter().any(|it| matches!(it, Item::Card(c) if c.spec.ctl == Ctl::Toggle(TG_FOLDER))));

        crate::UI.store(1, Ordering::Relaxed);
        assert_eq!(
            tx(crate::Key::TurnOffBeforeUninstall),
            "Maguro를 완전히 삭제하고 싶을 때는 이 스위치를 끄고 나서 삭제해 주세요."
        );
        assert!(card_hit(folder, "이 스위치를 끄고 나서"));
        let (_, page) = commit_search(2, 2, "이 스위치를 끄고 나서");
        assert_eq!(page, 0);
        assert!(geo(client(), &shot(page, "이 스위치를 끄고 나서"))
            .items
            .iter()
            .any(|it| matches!(it, Item::Card(c) if c.spec.ctl == Ctl::Toggle(TG_FOLDER))));

        crate::UI.store(2, Ordering::Relaxed);
        assert_eq!(
            tx(crate::Key::TurnOffBeforeUninstall),
            "Maguroを完全に削除したいときは、このスイッチをオフにしてから削除してください。"
        );
        assert!(card_hit(folder, "このスイッチをオフにしてから"));
        let (_, page) = commit_search(2, 2, "このスイッチをオフにしてから");
        assert_eq!(page, 0);
        assert!(geo(client(), &shot(page, "このスイッチをオフにしてから"))
            .items
            .iter()
            .any(|it| matches!(it, Item::Card(c) if c.spec.ctl == Ctl::Toggle(TG_FOLDER))));
    }

    #[test]
    fn clipboard_path_toggle_is_on_general_in_each_language() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let hit = |g: &Geo| g.items.iter().any(|it| matches!(it, Item::Card(c) if c.spec.ctl == Ctl::Toggle(TG_CLIP)));
        let (anchor, page) = commit_search(2, 2, "Open clipboard path");
        assert_eq!((anchor, page), (2, 0));
        assert!(hit(&geo(client(), &shot(page, "Open clipboard path"))));
        assert!(hit(&geo(client(), &shot(0, "Alt+Z"))));

        crate::UI.store(1, Ordering::Relaxed);
        let (_, page) = commit_search(0, 0, "클립보드 경로 열기");
        assert_eq!(page, 0);
        assert!(hit(&geo(client(), &shot(page, "클립보드 경로 열기"))));

        crate::UI.store(2, Ordering::Relaxed);
        let (_, page) = commit_search(0, 0, "クリップボードのパスを開く");
        assert_eq!(page, 0);
        assert!(hit(&geo(client(), &shot(page, "クリップボードのパスを開く"))));
    }

    #[test]
    fn folder_view_memory_is_on_the_panes_page_in_each_language() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let hit = |g: &Geo, ctl: Ctl| g.items.iter().any(|it| matches!(it, Item::Card(c) if c.spec.ctl == ctl));
        let (anchor, page) = commit_search(0, 0, "Remember view per folder");
        assert_eq!((anchor, page), (0, 2));
        let g = geo(client(), &shot(page, "Remember view per folder"));
        assert!(hit(&g, Ctl::Toggle(TG_REMEMBER)));
        assert!(hit(&geo(client(), &shot(2, "folder-views.json")), Ctl::Toggle(TG_REMEMBER)));
        assert!(hit(&geo(client(), &shot(2, "Reset this folder")), Ctl::FolderReset));
        assert!(hit(&geo(client(), &shot(2, "Clear all remembered")), Ctl::FolderClear));
        assert!(hit(&geo(client(), &shot(2, "Default view for every folder")), Ctl::FolderDefault));

        crate::UI.store(1, Ordering::Relaxed);
        let (_, page) = commit_search(0, 0, "폴더마다 보기");
        assert_eq!(page, 2);
        assert!(hit(&geo(client(), &shot(page, "폴더마다 보기")), Ctl::Toggle(TG_REMEMBER)));
        assert!(hit(&geo(client(), &shot(2, "이 폴더의 보기")), Ctl::FolderReset));
        assert!(hit(&geo(client(), &shot(2, "기억한 보기를 모두")), Ctl::FolderClear));

        crate::UI.store(2, Ordering::Relaxed);
        let (_, page) = commit_search(0, 0, "フォルダーごとに表示");
        assert_eq!(page, 2);
        assert!(hit(&geo(client(), &shot(page, "フォルダーごとに表示")), Ctl::Toggle(TG_REMEMBER)));
        assert!(hit(&geo(client(), &shot(2, "このフォルダーの表示")), Ctl::FolderReset));
        assert!(hit(&geo(client(), &shot(2, "記憶した表示をすべて")), Ctl::FolderClear));
    }

    #[test]
    fn folder_size_toggles_are_on_the_panes_page_in_each_language() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let hit = |g: &Geo, id: u8| g.items.iter().any(|it| matches!(it, Item::Card(c) if c.spec.ctl == Ctl::Toggle(id)));
        let (anchor, page) = commit_search(0, 0, "Show folder sizes");
        assert_eq!((anchor, page), (0, 2));
        assert!(hit(&geo(client(), &shot(page, "Show folder sizes")), TG_FSIZE));
        assert!(hit(&geo(client(), &shot(2, "Computed in the background")), TG_FSIZE));
        let (_, page) = commit_search(0, 0, "Folder sizes for network");
        assert_eq!(page, 2);
        assert!(hit(&geo(client(), &shot(page, "Folder sizes for network")), TG_FSIZE_NET));

        crate::UI.store(1, Ordering::Relaxed);
        let (_, page) = commit_search(0, 0, "폴더 크기 표시");
        assert_eq!(page, 2);
        assert!(hit(&geo(client(), &shot(page, "폴더 크기 표시")), TG_FSIZE));
        let (_, page) = commit_search(0, 0, "네트워크 폴더 크기");
        assert_eq!(page, 2);
        assert!(hit(&geo(client(), &shot(page, "네트워크 폴더 크기")), TG_FSIZE_NET));

        crate::UI.store(2, Ordering::Relaxed);
        let (_, page) = commit_search(0, 0, "フォルダーのサイズを表示");
        assert_eq!(page, 2);
        assert!(hit(&geo(client(), &shot(page, "フォルダーのサイズを表示")), TG_FSIZE));
        let (_, page) = commit_search(0, 0, "ネットワーク フォルダーのサイズ");
        assert_eq!(page, 2);
        assert!(hit(&geo(client(), &shot(page, "ネットワーク フォルダーのサイズ")), TG_FSIZE_NET));
    }

    #[test]
    fn fast_copy_toggle_is_on_the_file_operations_page_in_each_language() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let hit = |g: &Geo, id: u8| g.items.iter().any(|it| matches!(it, Item::Card(c) if c.spec.ctl == Ctl::Toggle(id)));
        let (anchor, page) = commit_search(0, 0, "Fast copy for network");
        assert_eq!((anchor, page), (0, 3));
        assert!(hit(&geo(client(), &shot(page, "Fast copy for network")), TG_FAST));
        assert!(hit(&geo(client(), &shot(3, "Paste and drag use robocopy")), TG_FAST));

        crate::UI.store(1, Ordering::Relaxed);
        let (_, page) = commit_search(0, 0, "네트워크 폴더 고속");
        assert_eq!(page, 3);
        assert!(hit(&geo(client(), &shot(page, "네트워크 폴더 고속")), TG_FAST));

        crate::UI.store(2, Ordering::Relaxed);
        let (_, page) = commit_search(0, 0, "ネットワーク フォルダーの高速");
        assert_eq!(page, 3);
        assert!(hit(&geo(client(), &shot(page, "ネットワーク フォルダーの高速")), TG_FAST));
    }

    #[test]
    fn wheel_file_step_is_found_from_the_search_box() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let hit = |g: &Geo| g.items.iter().any(|it| matches!(it, Item::Card(c) if c.spec.ctl == Ctl::Toggle(TG_WHEEL)));
        let (anchor, page) = commit_search(0, 0, "Wheel moves to next");
        assert_eq!((anchor, page), (0, 2));
        let g = geo(client(), &shot(page, "Wheel moves to next"));
        assert!(g.show[2] && hit(&g));
        let g = geo(client(), &shot(2, "Scrolling past the end"));
        assert!(hit(&g));

        crate::UI.store(1, Ordering::Relaxed);
        let (_, page) = commit_search(0, 0, "휠로 다음/이전");
        assert_eq!(page, 2);
        assert!(hit(&geo(client(), &shot(page, "휠로 다음/이전"))));
        assert!(hit(&geo(client(), &shot(2, "내용 끝에서 마우스 휠"))));

        crate::UI.store(2, Ordering::Relaxed);
        let (_, page) = commit_search(0, 0, "ホイールで次");
        assert_eq!(page, 2);
        assert!(hit(&geo(client(), &shot(page, "ホイールで次"))));
        assert!(hit(&geo(client(), &shot(2, "内容の端でさらにホイール"))));
    }

    #[test]
    fn clearing_a_real_shortcut_hit_stays_on_that_page() {
        let _lock = ui_lock();
        let _keep = lang(1);
        let (anchor, page) = commit_search(0, 0, "PageU");
        assert_eq!((anchor, page), (0, 5));
        assert_eq!(commit_search(anchor, page, ""), (5, 5));
    }

    #[test]
    fn a_miss_restores_the_page_from_before_search_moved() {
        let _lock = ui_lock();
        let _keep = lang(0);
        // "PageU" hits Shortcuts only. "Ag" also matches this Sessions page via the Maguro path.
        assert!(!page_match("PageU", 6));
        assert!(page_match("PageU", 5));
        let (anchor, page) = commit_search(6, 6, "PageU");
        assert_eq!(anchor, 6);
        assert_ne!(page, 6);
        assert_eq!(commit_search(anchor, page, "PageUx"), (6, 6));
        // Current page is kept when it still matches, even if an earlier page matches too.
        assert!(page_match("a", 3));
        assert_eq!(pick_search(0, 3, "a"), 3);
        let body = geo(client(), &shot(0, "language"));
        assert!(body.show[0]);
        assert!(!body.items.is_empty());
    }

    #[test]
    fn right_click_menu_page_is_found_in_each_language() {
        let _lock = ui_lock();
        let _keep = lang(0);
        assert_eq!(CTX_PAGE, 8);
        assert_eq!(PAGES.len(), PAGE_N);
        assert_eq!(tx(PAGES[CTX_PAGE]), "Right-click menu items");
        assert_eq!(tx(CTX_WIN11_NOTE), "Windows 11 apps start off. Off removes the row, including one Windows already drew. Enabled ones sit with Open. Properties stays last.");
        assert_eq!(tx(CTX_NOTE), "Windows and Maguro commands start on. Turn one off to hide it in Maguro's menu. Explorer is unchanged.");
        assert_eq!(tx(CTX_BUILTIN_HEAD), "Windows commands");
        assert_eq!(tx(CTX_MAGURO_HEAD), "Maguro commands");
        assert!(page_match("Windows commands", CTX_PAGE));
        assert!(page_match("Maguro commands", CTX_PAGE));
        assert_eq!(tx(CTX_RESET_L), "Reset to all enabled");
        assert_eq!(tx(CTX_REFRESH_L), "Refresh");
        assert!(page_match("Refresh", CTX_PAGE));
        assert!(!page_match("Record right-click timing", CTX_PAGE));
        let (anchor, page) = commit_search(0, 0, "Right-click menu");
        assert_eq!((anchor, page), (0, CTX_PAGE));
        let sn = shot(page, "Right-click menu");
        let g = geo(client(), &sn);
        assert!(g.show[CTX_PAGE]);
        assert!(g.items.iter().all(|it| !matches!(it, Item::Card(c) if c.spec.ctl == Ctl::Toggle(TG_CTX_LOG))));
        assert!(matches!(g.items.first(), Some(Item::CtxSeg { .. })));
        let (reset, refresh) = ctx_bar(&g);
        let en_reset = win::ctx_btn_w(sn.font, sn.dpi, tx(CTX_RESET_L));
        let en_refresh = win::ctx_btn_w(sn.font, sn.dpi, tx(CTX_REFRESH_L));
        assert_eq!(reset.right - reset.left, en_reset);
        assert_eq!(refresh.right - refresh.left, en_refresh);
        assert!(en_reset <= 220);
        assert!(en_refresh <= 140);
        assert_eq!(reset.bottom - reset.top, crate::BTN_H_FOOTER);
        assert_eq!(refresh.bottom - refresh.top, crate::BTN_H_FOOTER);
        assert_eq!(refresh.top, reset.top);
        assert_eq!(reset.left - refresh.right, 8);
        assert_eq!(reset.right, g.title.right);
        assert!(refresh.left >= g.content.left);

        crate::UI.store(1, Ordering::Relaxed);
        assert_eq!(tx(PAGES[CTX_PAGE]), "우클릭 메뉴 항목");
        assert_eq!(tx(CTX_WIN11_NOTE), "Windows 11 앱은 꺼진 채로 시작해요. 끄면 그 줄이 빠져요. Windows가 이미 그린 항목도 지워요. 켠 항목은 열기 옆에 나오고, 속성은 맨 마지막이에요.");
        assert_eq!(tx(CTX_NOTE), "Windows 명령과 Maguro 명령은 켜진 채로 시작해요. 끄면 Maguro 메뉴에서만 숨겨요. 탐색기는 바뀌지 않아요.");
        assert_eq!(tx(CTX_BUILTIN_HEAD), "Windows 명령");
        assert_eq!(tx(CTX_MAGURO_HEAD), "Maguro 명령");
        assert!(page_match("Windows 명령", CTX_PAGE));
        assert!(page_match("공유", CTX_PAGE));
        assert_eq!(tx(CTX_RESET_L), "모두 사용");
        assert_eq!(tx(CTX_REFRESH_L), "새로고침");
        assert!(page_match("새로고침", CTX_PAGE));
        assert!(!page_match("우클릭 시간 기록", CTX_PAGE));
        assert_eq!(tx(CTX_EMPTY), "타사 메뉴 항목이 없어요");
        let (_, page) = commit_search(0, 0, "우클릭 메뉴 항목");
        assert_eq!(page, CTX_PAGE);
        let sn = shot(page, "우클릭");
        let g = geo(client(), &sn);
        assert!(g.show[CTX_PAGE]);
        let (reset, refresh) = ctx_bar(&g);
        let ko_reset = win::ctx_btn_w(sn.font, sn.dpi, tx(CTX_RESET_L));
        let ko_refresh = win::ctx_btn_w(sn.font, sn.dpi, tx(CTX_REFRESH_L));
        assert_eq!(reset.right - reset.left, ko_reset);
        assert_eq!(refresh.right - refresh.left, ko_refresh);
        // "Reset to all enabled" is longer than "모두 사용", so the button follows the label.
        assert!(ko_reset < en_reset, "en {en_reset} ko {ko_reset}");
        assert!(ko_reset <= 220);
        assert!(ko_refresh <= 140);

        crate::UI.store(2, Ordering::Relaxed);
        assert_eq!(tx(PAGES[CTX_PAGE]), "右クリックメニュー項目");
        assert_eq!(tx(CTX_WIN11_NOTE), "Windows 11 のアプリはオフから始まります。オフにするとその行が消えます。Windows が既に描いた項目も消します。オンにした項目は「開く」の近くに入り、プロパティは最後のままです。");
        assert_eq!(tx(CTX_RESET_L), "すべて有効に戻す");
        assert_eq!(tx(CTX_NOTE), "Windows と Maguro のコマンドはオンから始まります。オフにすると Maguro のメニューだけから隠れます。エクスプローラーは変わりません。");
        assert_eq!(tx(CTX_BUILTIN_HEAD), "Windows のコマンド");
        assert_eq!(tx(CTX_MAGURO_HEAD), "Maguro のコマンド");
        assert!(!page_match("右クリックの時間を記録", CTX_PAGE));
        let (_, page) = commit_search(0, 0, "右クリックメニュー");
        assert_eq!(page, CTX_PAGE);
        let sn = shot(page, "右クリック");
        let g = geo(client(), &sn);
        assert!(g.show[CTX_PAGE]);
        assert!(matches!(g.items.first(), Some(Item::CtxSeg { .. })));
        let (reset, refresh) = ctx_bar(&g);
        let ja_reset = win::ctx_btn_w(sn.font, sn.dpi, tx(CTX_RESET_L));
        let ja_refresh = win::ctx_btn_w(sn.font, sn.dpi, tx(CTX_REFRESH_L));
        assert_eq!(reset.right - reset.left, ja_reset);
        assert_eq!(refresh.right - refresh.left, ja_refresh);
        assert!(ja_reset <= 220);
        assert!(ja_refresh <= 140);
    }

    fn ctx_bar(g: &Geo) -> (RECT, RECT) {
        g.items.iter().find_map(|it| match it {
            Item::CtxBar { reset, refresh } => Some((*reset, *refresh)),
            _ => None,
        }).expect("ctx bar")
    }

    #[test]
    fn ctx_timing_toggle_is_the_last_advanced_card() {
        let _lock = ui_lock();
        let _keep = lang(0);
        assert!(ADV[0].ctl == Ctl::Toggle(TG_UPDATE));
        assert!(ADV[1].ctl == Ctl::Adv);
        assert!(ADV[2].ctl == Ctl::AdvReset);
        assert_eq!(ADV[3].title, crate::Key::CtxTiming);
        assert_eq!(ADV[3].desc, crate::Key::CtxTimingHint);
        assert!(ADV[3].live);
        assert!(ADV[3].ctl == Ctl::Toggle(TG_CTX_LOG));

        let cards = |g: &Geo| {
            g.items.iter().filter_map(|it| match it {
                Item::Card(c) => Some(c.spec.ctl),
                _ => None,
            }).collect::<Vec<_>>()
        };
        let expect = [Ctl::Toggle(TG_UPDATE), Ctl::Adv, Ctl::AdvReset, Ctl::Toggle(TG_CTX_LOG), Ctl::Toggle(TG_NATIVE)];
        assert!(cards(&geo(client(), &shot(7, ""))) == expect);

        let check = |q: &str| {
            assert!(page_match(q, 7), "{q}");
            assert!(!page_match(q, CTX_PAGE), "{q}");
            assert_eq!(commit_search(0, 0, q), (0, 7), "{q}");
            let shown = cards(&geo(client(), &shot(7, q)));
            assert!(shown.last().copied() == Some(Ctl::Toggle(TG_CTX_LOG)), "{q}");
        };

        assert_eq!(tx(crate::Key::CtxTiming), "Record right-click timing");
        assert_eq!(
            tx(crate::Key::CtxTimingHint),
            "Millisecond log in the Log folder next to the settings file. Files older than 14 days are deleted when Maguro starts."
        );
        check("Record right-click timing");
        check(tx(crate::Key::CtxTimingHint));

        crate::UI.store(1, Ordering::Relaxed);
        assert_eq!(tx(crate::Key::CtxTiming), "우클릭 시간 기록");
        assert_eq!(
            tx(crate::Key::CtxTimingHint),
            "설정 파일 옆의 Log 폴더에 날짜와 함께 밀리초를 씁니다. 14일이 지난 파일은 Maguro가 시작될 때 지웁니다."
        );
        check("우클릭 시간 기록");
        check(tx(crate::Key::CtxTimingHint));

        crate::UI.store(2, Ordering::Relaxed);
        assert_eq!(tx(crate::Key::CtxTiming), "右クリックの時間を記録");
        assert_eq!(
            tx(crate::Key::CtxTimingHint),
            "設定ファイルの隣の Log フォルダへ、日付つきでミリ秒を書きます。14日を過ぎたファイルは起動時に消します。"
        );
        check("右クリックの時間を記録");
        check(tx(crate::Key::CtxTimingHint));
    }

    #[test]
    fn native_list_toggle_is_the_last_advanced_card() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let prev = app(|a| a.s.native_list);
        app(|a| a.s.native_list = false);
        assert!(!native_list());
        app(|a| a.s.native_list = true);
        assert!(native_list());
        app(|a| a.s.native_list = prev);

        assert_eq!(ADV.len(), 5);
        assert_eq!(ADV[4].title, crate::Key::NativeList);
        assert_eq!(ADV[4].desc, crate::Key::NativeListHint);
        assert!(ADV[4].live);
        assert!(ADV[4].ctl == Ctl::Toggle(TG_NATIVE));

        let cards = |g: &Geo| {
            g.items.iter().filter_map(|it| match it {
                Item::Card(c) => Some(c.spec.ctl),
                _ => None,
            }).collect::<Vec<_>>()
        };
        let expect = [Ctl::Toggle(TG_UPDATE), Ctl::Adv, Ctl::AdvReset, Ctl::Toggle(TG_CTX_LOG), Ctl::Toggle(TG_NATIVE)];
        let g = geo(client(), &shot(7, ""));
        assert!(cards(&g) == expect);
        let update = card_of(&g, Ctl::Toggle(TG_UPDATE));
        let ctx = card_of(&g, Ctl::Toggle(TG_CTX_LOG));
        let native = card_of(&g, Ctl::Toggle(TG_NATIVE));
        assert_eq!(native.rect.left, ctx.rect.left);
        assert_eq!(native.rect.right, ctx.rect.right);
        assert_eq!(native.rect.left, update.rect.left);
        assert_eq!(native.ctl.left, ctx.ctl.left);
        assert_eq!(native.ctl.right, update.ctl.right);
        assert_eq!(native.ctl.bottom - native.ctl.top, ctx.ctl.bottom - ctx.ctl.top);
        assert_eq!(native.ctl.right - native.ctl.left, 40);
        assert_eq!(native.rect.bottom - native.rect.top, ctx.rect.bottom - ctx.rect.top);
        assert_eq!(native.rect.top - ctx.rect.bottom, 4);
        let card_cy = (native.rect.top + native.rect.bottom) / 2;
        let knob_cy = (native.ctl.top + native.ctl.bottom) / 2;
        assert_eq!(knob_cy, card_cy);

        let check = |q: &str| {
            assert!(page_match(q, 7), "{q}");
            assert!((0..PAGE_N).filter(|&p| p != 7).all(|p| !page_match(q, p)), "{q}");
            assert_eq!(commit_search(0, 0, q), (0, 7), "{q}");
            let shown = cards(&geo(client(), &shot(7, q)));
            assert!(shown.len() == 1 && shown[0] == Ctl::Toggle(TG_NATIVE), "{q}");
        };

        assert_eq!(tx(crate::Key::NativeList), "New file list (Beta)");
        assert_eq!(
            tx(crate::Key::NativeListHint),
            "A faster file list drawn by Maguro for ordinary folders. Special folders still use the Explorer list."
        );
        check("New file list (Beta)");
        check(tx(crate::Key::NativeListHint));

        crate::UI.store(1, Ordering::Relaxed);
        assert_eq!(tx(crate::Key::NativeList), "새 파일 목록 (베타)");
        assert_eq!(
            tx(crate::Key::NativeListHint),
            "일반 폴더는 Maguro가 직접 그리는 빠른 목록으로 보여요. 특수 폴더는 계속 탐색기 목록을 써요."
        );
        check("새 파일 목록 (베타)");
        check(tx(crate::Key::NativeListHint));

        crate::UI.store(2, Ordering::Relaxed);
        assert_eq!(tx(crate::Key::NativeList), "新しいファイル一覧 (ベータ)");
        assert_eq!(
            tx(crate::Key::NativeListHint),
            "通常のフォルダーは Maguro が描く高速な一覧です。特殊フォルダーは引き続きエクスプローラーの一覧です。"
        );
        check("新しいファイル一覧 (ベータ)");
        check(tx(crate::Key::NativeListHint));
    }

    struct View(bool);
    impl Drop for View {
        fn drop(&mut self) {
            app(|a| a.s.ctx_win11_view = self.0);
            crate::shell::ctxpack::set_test_rows(None);
        }
    }

    fn pin_view(win11: bool) -> View {
        let prev = app(|a| a.s.ctx_win11_view);
        app(|a| a.s.ctx_win11_view = win11);
        View(prev)
    }

    #[test]
    fn ctx_segment_sits_above_refresh_with_an_8_dip_gap() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let _view = pin_view(false);
        assert!(page_match("Classic menu", CTX_PAGE));
        assert!(page_match("Windows 11 menu", CTX_PAGE));
        assert_eq!(tx(CTX_CLASSIC), "Classic menu");
        assert_eq!(tx(CTX_WIN11), "Windows 11 menu");
        let sn = shot(CTX_PAGE, "Right-click menu");
        let g = geo(client(), &sn);
        let (classic, win11) = g.items.iter().find_map(|it| match it {
            Item::CtxSeg { classic, win11 } => Some((*classic, *win11)),
            _ => None,
        }).expect("segment");
        let (reset, refresh) = ctx_bar(&g);
        assert_eq!(classic.top, g.title.bottom + 16);
        assert_eq!(classic.left, g.title.left);
        assert_eq!(classic.bottom - classic.top, 32);
        assert_eq!(win11.bottom - win11.top, 32);
        assert_eq!(classic.top, win11.top);
        assert_eq!(win11.left, classic.right);
        assert_eq!(classic.right - classic.left, 116);
        assert_eq!(win11.right - win11.left, 137);
        assert_eq!(refresh.top - classic.bottom, 8);
        assert_eq!(refresh.top, reset.top);
        let refresh_w = win::ctx_btn_w(sn.font, sn.dpi, tx(CTX_REFRESH_L));
        let reset_w = win::ctx_btn_w(sn.font, sn.dpi, tx(CTX_RESET_L));
        assert_eq!(refresh.right - refresh.left, refresh_w);
        assert_eq!(reset.right - reset.left, reset_w);
        assert!(refresh_w <= 140);
        assert!(reset_w <= 220);
        assert_eq!(reset.left - refresh.right, 8);
        let row_top = g.items.iter().find_map(|it| match it {
            Item::CtxRow { rect, .. } => Some(rect.top),
            _ => None,
        }).expect("first ctx row");
        // Head (28) and the wrapped note (40) plus an 8 DIP gap sit under the bar.
        assert_eq!(row_top, refresh.bottom + 12 + 28 + 40 + 8);
        assert!(g.items.iter().any(|it| matches!(it, Item::Head(_, k) if *k == CTX_BUILTIN_HEAD)));
        assert!(g.items.iter().any(|it| matches!(it, Item::Head(_, k) if *k == CTX_MAGURO_HEAD)));
    }

    struct Face(HFONT);
    impl Drop for Face {
        fn drop(&mut self) {
            if !self.0.0.is_null() && !self.0.is_invalid() {
                unsafe { let _ = DeleteObject(self.0.into()); }
            }
        }
    }

    fn face_at(dpi: i32) -> Face {
        let font = crate::test_body_font(dpi);
        assert!(!font.0.is_null() && !font.is_invalid(), "dpi {dpi}");
        Face(font)
    }

    #[test]
    fn ctx_button_width_tracks_the_label_without_a_window_font() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let en = tx(CTX_RESET_L);
        let refresh = tx(CTX_REFRESH_L);
        // No dialog font: the shared pad and minimum stay, and the text width is the ink estimate.
        assert_eq!(win::ctx_btn_w(HFONT::default(), 96, en), win::ask_btn_w(ink_w(en, 96), 96));
        assert_eq!(win::ctx_btn_w(HFONT::default(), 96, refresh), win::ask_btn_w(ink_w(refresh, 96), 96));
        let en_w = win::ctx_btn_w(HFONT::default(), 96, en);
        crate::UI.store(1, Ordering::Relaxed);
        let ko_w = win::ctx_btn_w(HFONT::default(), 96, tx(CTX_RESET_L));
        // "Reset to all enabled" is longer than "모두 사용".
        assert!(en_w > ko_w, "en {en_w} ko {ko_w}");
        crate::UI.store(2, Ordering::Relaxed);
        assert!(win::ctx_btn_w(HFONT::default(), 96, tx(CTX_RESET_L)) <= 220);
        assert!(win::ctx_btn_w(HFONT::default(), 96, tx(CTX_REFRESH_L)) <= 140);

        crate::UI.store(0, Ordering::Relaxed);
        let mut sn = shot(CTX_PAGE, "Right-click menu");
        sn.dpi = 192;
        let g = geo(RECT { left: 0, top: 0, right: 2400, bottom: 1600 }, &sn);
        let (reset, refresh) = ctx_bar(&g);
        let reset_w = win::ctx_btn_w(sn.font, 192, tx(CTX_RESET_L));
        let refresh_w = win::ctx_btn_w(sn.font, 192, tx(CTX_REFRESH_L));
        assert_eq!(reset.right - reset.left, reset_w);
        assert_eq!(refresh.right - refresh.left, refresh_w);
        assert!(reset_w > en_w);
        assert!(reset_w <= sc(192, 220));
        assert!(refresh_w <= sc(192, 140));
        assert_eq!(reset.left - refresh.right, sc(192, 8));
        assert_eq!(reset.bottom - reset.top, sc(192, crate::BTN_H_FOOTER));
        assert_eq!(reset.right, g.title.right);
        assert!(refresh.left >= g.title.left);
    }

    #[test]
    fn ctx_button_width_uses_the_dialog_font() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let font = face_at(96);
        let label = tx(CTX_RESET_L);
        let px = unsafe { win::label_px(font.0, label) }.expect("measured");
        assert_ne!(px, ink_w(label, 96), "dialog font is measured, not the ink estimate");
        let en = win::ctx_btn_w(font.0, 96, label);
        assert_eq!(en, win::ask_btn_w(px, 96));
        assert_ne!(en, win::ctx_btn_w(HFONT::default(), 96, label));
        assert!(en <= 220);
        let refresh_w = win::ctx_btn_w(font.0, 96, tx(CTX_REFRESH_L));
        assert!(refresh_w <= 140);
        let mut sn = shot(CTX_PAGE, "Right-click menu");
        sn.font = font.0;
        let g = geo(client(), &sn);
        let (reset, refresh) = ctx_bar(&g);
        assert_eq!(reset.right - reset.left, en);
        assert_eq!(refresh.right - refresh.left, refresh_w);
        assert_eq!(reset.left - refresh.right, 8);
        drop(font);

        crate::UI.store(1, Ordering::Relaxed);
        let font = face_at(96);
        let ko = win::ctx_btn_w(font.0, 96, tx(CTX_RESET_L));
        let ko_refresh = win::ctx_btn_w(font.0, 96, tx(CTX_REFRESH_L));
        assert!(ko <= 220);
        assert!(ko_refresh <= 140);
        // Measured "Reset to all enabled" is wider than measured "모두 사용".
        assert!(en > ko, "en {en} ko {ko}");
        let mut sn = shot(CTX_PAGE, "우클릭");
        sn.font = font.0;
        let g = geo(client(), &sn);
        let (reset, _) = ctx_bar(&g);
        assert_eq!(reset.right - reset.left, ko);
        drop(font);

        crate::UI.store(2, Ordering::Relaxed);
        let font = face_at(96);
        assert!(win::ctx_btn_w(font.0, 96, tx(CTX_RESET_L)) <= 220);
        assert!(win::ctx_btn_w(font.0, 96, tx(CTX_REFRESH_L)) <= 140);
        drop(font);

        crate::UI.store(0, Ordering::Relaxed);
        let font96 = face_at(96);
        let font192 = face_at(192);
        let w96 = win::ctx_btn_w(font96.0, 96, tx(CTX_RESET_L));
        let w192 = win::ctx_btn_w(font192.0, 192, tx(CTX_RESET_L));
        assert!(w192 > w96, "96 {w96} 192 {w192}");
        assert!(w192 <= sc(192, 220));
        let mut sn = shot(CTX_PAGE, "Right-click menu");
        sn.dpi = 192;
        sn.font = font192.0;
        let g = geo(RECT { left: 0, top: 0, right: 2400, bottom: 1600 }, &sn);
        let (reset, refresh) = ctx_bar(&g);
        assert_eq!(reset.right - reset.left, w192);
        assert!(win::ctx_btn_w(font192.0, 192, tx(CTX_REFRESH_L)) <= sc(192, 140));
        assert_eq!(refresh.right - refresh.left, win::ctx_btn_w(sn.font, 192, tx(CTX_REFRESH_L)));
        assert_eq!(reset.left - refresh.right, sc(192, 8));
    }

    #[test]
    fn ctx_buttons_shrink_to_keep_the_gap() {
        let (reset, refresh) = ctx_bar_rects(0, 800, 4, 28, 8, 164, 73);
        assert_eq!(reset.right - reset.left, 164);
        assert_eq!(refresh.right - refresh.left, 73);
        assert_eq!(reset.right, 800);
        assert_eq!(reset.left - refresh.right, 8);
        assert_eq!(refresh.top, 4);
        assert_eq!(reset.bottom - reset.top, 28);

        let (reset, refresh) = ctx_bar_rects(10, 110, 0, 28, 8, 220, 140);
        assert_eq!(reset.right, 110);
        assert_eq!(reset.left - refresh.right, 8);
        assert!(refresh.left >= 10);
        assert!(refresh.right <= reset.left);
        assert!(reset.left >= 10);
        assert!(reset.right - reset.left < 220);
        assert!(refresh.right - refresh.left < 140);
        assert_eq!((reset.right - reset.left) + (refresh.right - refresh.left) + 8, 100);

        let (reset, refresh) = ctx_bar_rects(50, 50, 0, 28, 8, 72, 72);
        assert_eq!(reset.left, 50);
        assert_eq!(reset.right, 50);
        assert_eq!(refresh.left, 50);
        assert_eq!(refresh.right, 50);
    }

    #[test]
    fn win11_view_uses_the_empty_state_key() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let _view = pin_view(true);
        crate::shell::ctxpack::set_test_rows(Some(Vec::new()));
        assert_eq!(tx(CTX_WIN11_EMPTY), "No Windows 11 packaged context-menu apps found on this PC.");
        let g = geo(client(), &shot(CTX_PAGE, "Right-click menu"));
        let key = g.items.iter().find_map(|it| match it {
            Item::CtxEmpty(_, k) => Some(*k),
            _ => None,
        }).expect("empty state");
        assert_eq!(key, crate::Key::CtxWin11Empty);
        assert!(matches!(g.items.first(), Some(Item::CtxSeg { .. })));
        assert!(g.items.iter().any(|it| matches!(it, Item::CtxBar { .. })));
    }

    #[test]
    fn drive_chip_fits_the_korean_label() {
        let _lock = ui_lock();
        let _keep = lang(1);
        let bits = crate::shell::ctxmenu::FILE | crate::shell::ctxmenu::FOLDER | crate::shell::ctxmenu::BACKGROUND | crate::shell::ctxmenu::DRIVE;
        let chips = ctx_chips(bits, RECT { left: 0, top: 0, right: 900, bottom: 48 }, 96);
        assert_eq!(chips.len(), 4);
        let (_, r) = chips.iter().find(|(b, _)| *b == crate::shell::ctxmenu::DRIVE).copied().unwrap();
        let w = r.right - r.left;
        assert!(w >= 18 + 13 * 4, "drive chip width {w}");
        assert_eq!(crate::shell::ctxmenu::target_label(crate::shell::ctxmenu::DRIVE), "드라이브");
    }

    #[test]
    fn left_panel_order_sits_under_the_panel_toggle_in_each_language() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let panel = VIEW.iter().position(|c| c.ctl == Ctl::Toggle(TG_TREE)).unwrap();
        let order = VIEW.iter().position(|c| c.ctl == Ctl::SideOrder).unwrap();
        assert_eq!(order, panel + 1);
        let show = &VIEW[panel];
        assert_eq!(show.title, crate::Key::ShowLeftPanel);
        let show_desc = |i: u8| {
            let prev = crate::UI.load(Ordering::Relaxed);
            crate::UI.store(i, Ordering::Relaxed);
            let s = tx(show.desc);
            crate::UI.store(prev, Ordering::Relaxed);
            s
        };
        assert!(!show_desc(0).contains("on top") && !show_desc(0).contains("below"));
        assert!(!show_desc(1).contains("위는 폴더"));
        assert!(!show_desc(2).contains("上はフォルダー"));
        assert_eq!(VIEW[order].title, crate::Key::LeftPanelOrder);
        assert_eq!(SIDE_FAV, crate::Key::FavouritesOnTop);
        assert_eq!(SIDE_TREE, crate::Key::FolderTreeOnTop);
        let order_desc = |i: u8| {
            let prev = crate::UI.load(Ordering::Relaxed);
            crate::UI.store(i, Ordering::Relaxed);
            let s = tx(VIEW[order].desc);
            crate::UI.store(prev, Ordering::Relaxed);
            s
        };
        assert!(order_desc(0).contains("Favourites on top") && order_desc(0).contains("folder tree on top"));
        assert!(order_desc(1).contains("즐겨찾기 위") && order_desc(1).contains("폴더 트리 위"));
        assert!(order_desc(2).contains("お気に入りを上") && order_desc(2).contains("フォルダー ツリーを上"));
        assert_eq!(ctl_id(Ctl::SideOrder), Some(S_SIDE));
        assert!(VIEW[order].live);

        let ctls = |g: &Geo| {
            g.items.iter().filter_map(|it| match it {
                Item::Card(c) => Some(c.spec.ctl),
                _ => None,
            }).collect::<Vec<_>>()
        };
        let ordered = |g: &Geo| {
            let ctls = ctls(g);
            let p = ctls.iter().position(|c| *c == Ctl::Toggle(TG_TREE));
            ctls.iter().position(|c| *c == Ctl::SideOrder) == p.map(|i| i + 1)
        };
        assert!(ordered(&geo(client(), &shot(2, ""))));
        let has = |q: &str| ctls(&geo(client(), &shot(2, q))).contains(&Ctl::SideOrder);
        let (anchor, page) = commit_search(0, 0, "Left panel order");
        assert_eq!((anchor, page), (0, 2));
        assert!(has("Left panel order"));
        assert!(has("Favourites on top"));
        assert!(has("folder tree on top"));
        assert!(ctls(&geo(client(), &shot(2, "Show the left panel"))).contains(&Ctl::Toggle(TG_TREE)));

        crate::UI.store(1, Ordering::Relaxed);
        let (_, page) = commit_search(0, 0, "왼쪽 패널 순서");
        assert_eq!(page, 2);
        assert!(ordered(&geo(client(), &shot(2, ""))));
        assert!(has("왼쪽 패널 순서") && has("즐겨찾기 위") && has("폴더 트리 위"));

        crate::UI.store(2, Ordering::Relaxed);
        let (_, page) = commit_search(0, 0, "左のパネルの順番");
        assert_eq!(page, 2);
        assert!(ordered(&geo(client(), &shot(2, ""))));
        assert!(has("左のパネルの順番") && has("お気に入りを上") && has("フォルダー ツリーを上"));
    }

    fn fav_btn(g: &Geo) -> RECT {
        g.items.iter().find_map(|it| match it {
            Item::FavRestore(r) => Some(*r),
            _ => None,
        }).expect("restore button")
    }

    fn fav_table(g: &Geo) -> RECT {
        g.items.iter().find_map(|it| match it {
            Item::Table(r) => Some(*r),
            _ => None,
        }).expect("favourites table")
    }

    /// The old favourites page stacked a 28 DIP button, a 12 DIP gap, and a 28 DIP
    /// "List" heading under the title. That is 68 DIP at 96 DPI. The table now
    /// starts one 16 DIP gap under the title row, and the button shares that row.
    fn assert_restore_on_title(g: &Geo, dpi: i32) {
        let btn = fav_btn(g);
        let table = fav_table(g);
        assert!(g.items.iter().all(|it| !matches!(it, Item::Head(..))), "no list heading");
        let bh = sc(dpi, crate::BTN_H_FOOTER);
        let gap = sc(dpi, RESTORE_TITLE_GAP_DIP);
        assert_eq!(btn.bottom - btn.top, bh);
        assert_eq!(g.title.bottom - g.title.top, sc(dpi, 32));
        assert_eq!(btn.top, g.title.top + (sc(dpi, 32) - bh) / 2);
        assert!(btn.bottom <= g.title.bottom && btn.top >= g.title.top);
        assert_eq!(btn.right - btn.left, seg_w(tx(RESTORE_FAV), dpi), "button sized to its label");
        assert!(btn.right - btn.left >= sc(dpi, crate::BTN_MIN_W));
        assert_eq!(btn.left - g.title.right, gap, "title and button do not overlap");
        assert!(g.title.right - g.title.left >= ink_w(tx(PAGES[4]), dpi), "title glyphs fit");
        assert_eq!(btn.right, table.right);
        assert_eq!(table.top, g.title.bottom + sc(dpi, 16));
        let rise = sc(dpi, crate::BTN_H_FOOTER) + sc(dpi, 12) + sc(dpi, 28);
        let old_table = g.title.bottom + sc(dpi, 16) + rise;
        assert_eq!(old_table - table.top, rise);
        let head = g.items.iter().find_map(|it| match it {
            Item::FavHead(r) => Some(*r),
            _ => None,
        }).expect("name/path header");
        assert_eq!(head.top, table.top);
        assert_eq!(head.bottom - head.top, sc(dpi, 32));
        let blank = g.items.iter().find_map(|it| match it {
            Item::FavRow { i, rect, .. } if *i == usize::MAX => Some(*rect),
            _ => None,
        }).expect("empty row");
        assert_eq!(blank.top, head.bottom);
        assert_eq!(blank.bottom - blank.top, sc(dpi, 40));
    }

    struct FavHold {
        favs: Vec<String>,
        tree: Vec<crate::FavNode>,
    }

    impl Drop for FavHold {
        fn drop(&mut self) {
            let favs = std::mem::take(&mut self.favs);
            let tree = std::mem::take(&mut self.tree);
            app(|a| {
                a.s.favs = favs;
                a.s.tree = tree;
            });
        }
    }

    fn hold_favs(tree: Vec<crate::FavNode>) -> FavHold {
        app(|a| FavHold {
            favs: std::mem::take(&mut a.s.favs),
            tree: std::mem::replace(&mut a.s.tree, tree),
        })
    }

    #[test]
    fn favourites_page_puts_restore_on_the_title_row() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let tree_hold = hold_favs(Vec::new());
        // ViewList stays: it is the Explorer "List" view, not only the old heading.
        assert!(crate::EXPLORER_VIEWS.iter().any(|&(_, _, k)| k == crate::Key::ViewList));
        assert_eq!(tx(crate::Key::ViewList), "List");
        assert_eq!(tx(RESTORE_FAV), "Restore default folders");
        assert_eq!(seg_w(tx(RESTORE_FAV), 96), 23 * 7 + 32);
        assert_eq!(ink_w(tx(PAGES[4]), 96), 10 * 7);
        assert_eq!(tx(crate::Key::RestoreDefaultsAdded), "{n} added");
        assert_eq!(tx(crate::Key::RestoreDefaultsNone), "Nothing to add");
        assert_eq!(
            (0..PAGES.len()).filter(|&p| page_match("Restore default folders", p)).collect::<Vec<_>>(),
            vec![4]
        );
        assert!(!page_match("List", 4));

        let g = geo(client(), &shot(4, ""));
        assert_restore_on_title(&g, 96);
        assert_eq!(g.title.top, 16);
        assert_eq!(g.title.bottom, 48);
        assert_eq!(fav_btn(&g).top, 18);
        assert_eq!(fav_btn(&g).bottom, 46);
        assert_eq!(fav_table(&g).top, 64);
        let old_top = g.title.bottom + 16 + crate::BTN_H_FOOTER + 12 + 28;
        assert_eq!(old_top, 132);
        assert_eq!(old_top - fav_table(&g).top, 68);

        // The settings window in the layout shot is 986×633 at 96 DPI.
        let shot_rc = RECT { left: 0, top: 0, right: 986, bottom: 633 };
        let wide = geo(shot_rc, &shot(4, ""));
        assert!(!wide.has_bar);
        assert_restore_on_title(&wide, 96);
        let btn = fav_btn(&wide);
        assert_eq!(btn.right, 986 - 28);
        assert_eq!(btn.left, 958 - 193);
        assert_eq!(wide.title.left, 220 + 28);
        assert_eq!(wide.title.right, btn.left - 12);

        let narrow = geo(RECT { left: 0, top: 0, right: 500, bottom: 700 }, &shot(4, ""));
        let small = fav_btn(&narrow);
        assert!(small.right - small.left < seg_w(tx(RESTORE_FAV), 96));
        assert!(small.right - small.left >= crate::BTN_MIN_W);
        assert_eq!(small.left - narrow.title.right, 12);
        assert!(narrow.title.right - narrow.title.left >= ink_w(tx(PAGES[4]), 96));
        assert!(narrow.title.bottom >= small.bottom && small.top >= narrow.title.top);

        let mut hi = shot(4, "");
        hi.dpi = 192;
        let hidpi = geo(RECT { left: 0, top: 0, right: sc(192, 1000), bottom: sc(192, 700) }, &hi);
        assert_restore_on_title(&hidpi, 192);
        assert_eq!(hidpi.title.top, 32);
        assert_eq!(hidpi.title.bottom, 96);
        assert_eq!(fav_btn(&hidpi).top, 36);
        assert_eq!(fav_btn(&hidpi).bottom, 92);
        assert_eq!(fav_table(&hidpi).top, 128);
        let old_hi = hidpi.title.bottom + sc(192, 16 + 28 + 12 + 28);
        assert_eq!(old_hi, 264);
        assert_eq!(old_hi - fav_table(&hidpi).top, sc(192, 68));

        let only = geo(client(), &shot(4, "Restore default folders"));
        assert!(only.show[4]);
        assert!(only.items.iter().any(|it| matches!(it, Item::FavRestore(_))));
        assert!(only.items.iter().all(|it| !matches!(it, Item::Table(_) | Item::Head(..))));
        let only_btn = fav_btn(&only);
        assert!(only_btn.top >= only.title.top && only_btn.bottom <= only.title.bottom);

        crate::UI.store(1, Ordering::Relaxed);
        assert_eq!(tx(RESTORE_FAV), "기본 폴더 다시 만들기");
        assert_eq!(seg_w(tx(RESTORE_FAV), 96), 9 * 14 + 3 * 7 + 32);
        assert_eq!(ink_w(tx(PAGES[4]), 96), 4 * 14);
        assert_eq!(tx(crate::Key::ViewList), "목록");
        assert_eq!(tx(crate::Key::RestoreDefaultsAdded), "{n}개 추가됨");
        assert_eq!(tx(crate::Key::RestoreDefaultsNone), "추가할 항목이 없습니다");
        assert!(page_match("기본 폴더 다시 만들기", 4));
        assert!(!page_match("목록", 4));
        let ko = geo(shot_rc, &shot(4, ""));
        assert_restore_on_title(&ko, 96);
        let ko_btn = fav_btn(&ko);
        assert_eq!(ko_btn.right, 958);
        assert_eq!(ko_btn.left, 958 - 179);
        assert!(ko.title.right <= ko_btn.left - 12);
        assert!(ko.title.right - ko.title.left >= ink_w("즐겨찾기", 96));

        crate::UI.store(2, Ordering::Relaxed);
        assert_eq!(tx(RESTORE_FAV), "既定のフォルダを再作成");
        assert_eq!(seg_w(tx(RESTORE_FAV), 96), 11 * 14 + 32);
        assert_eq!(ink_w(tx(PAGES[4]), 96), 5 * 14);
        assert_eq!(tx(crate::Key::ViewList), "一覧");
        assert_eq!(tx(crate::Key::RestoreDefaultsAdded), "{n}件追加しました");
        assert_eq!(tx(crate::Key::RestoreDefaultsNone), "追加する項目はありません");
        assert!(page_match("既定のフォルダを再作成", 4));
        assert!(!page_match("一覧", 4));
        let ja = geo(shot_rc, &shot(4, ""));
        assert_restore_on_title(&ja, 96);
        let ja_btn = fav_btn(&ja);
        assert_eq!(ja_btn.right, 958);
        assert_eq!(ja_btn.left, 958 - 186);
        assert!(ja.title.right <= ja_btn.left - 12);
        assert!(ja.title.right - ja.title.left >= ink_w("お気に入り", 96));

        crate::UI.store(0, Ordering::Relaxed);
        drop(tree_hold);
        let _rows = hold_favs(vec![crate::FavNode::leaf(r"C:\Work\notes", "notes", true)]);
        let hit = geo(client(), &shot(4, "notes"));
        assert!(hit.show[4]);
        assert!(hit.items.iter().all(|it| !matches!(it, Item::FavRestore(_) | Item::Head(..))));
        let filtered = fav_table(&hit);
        assert_eq!(hit.title.right, filtered.right);
        assert_eq!(filtered.top, hit.title.bottom + 16);
        assert!(hit.items.iter().any(|it| matches!(it, Item::FavRow { i, .. } if *i != usize::MAX)));
        let both = geo(client(), &shot(4, "Favourites"));
        assert!(both.items.iter().any(|it| matches!(it, Item::FavRestore(_))));
        assert_eq!(fav_table(&both).top, both.title.bottom + 16);
        assert!(fav_btn(&both).left > both.title.right);
    }

    fn card_copy(c: &CardItem) -> CardText {
        CardText {
            title: tx(c.spec.title).to_string(),
            desc: tx(c.spec.desc).to_string(),
            more: String::new(),
            stack: Vec::new(),
        }
    }

    fn shot_at(page: usize, dpi: i32) -> Snap {
        let mut sn = shot(page, "");
        sn.dpi = dpi;
        sn
    }

    fn client_at(dpi: i32) -> RECT {
        RECT { left: 0, top: 0, right: sc(dpi, 1000), bottom: sc(dpi, 700) }
    }

    fn card_of(g: &Geo, ctl: Ctl) -> &CardItem {
        g.items.iter().find_map(|it| match it {
            Item::Card(c) if c.spec.ctl == ctl => Some(c),
            _ => None,
        }).expect("card")
    }

    /// Theme is not an input. The box is already in physical pixels, so every DPI uses this rule.
    #[test]
    fn ellipsis_tip_is_the_full_string_only_when_the_line_is_wider_than_the_box() {
        let text = "The default follows the Windows display language (Korean, Japanese, or English); otherwise English. A change applies right away.";
        assert!(text.contains("English"));
        assert_eq!(ellipsis_tip(text, 800, 200), Some(text));
        assert_eq!(ellipsis_tip(text, 200, 200), None);
        assert_eq!(ellipsis_tip(text, 199, 200), None);
        assert_eq!(ellipsis_tip("", 40, 10), None);
        assert_eq!(ellipsis_tip("Font", 32, 32), None);
        assert_eq!(ellipsis_tip("Font", 33, 32), Some("Font"));
        assert_eq!(crate::addr_line_truncated(33, 32), ellipsis_tip("Font", 33, 32).is_some());
        assert!(!crate::addr_line_truncated(32, 32));
    }

    #[test]
    fn card_descriptions_and_labels_tip_only_when_truncated_and_keep_their_box() {
        let _lock = ui_lock();
        let _keep = lang(0);
        for page in [0usize, 1, 2, 3] {
            let g = geo(client(), &shot(page, ""));
            for item in &g.items {
                let Item::Card(c) = item else { continue };
                assert_eq!(c.rect.bottom - c.rect.top, card_h(&c.spec, 96));
                let lines = card_tip_lines(c, 96, &card_copy(c));
                for line in &lines {
                    assert!(line.rect.bottom <= c.rect.bottom, "a tip line stays inside the card");
                    assert!(line.rect.right <= c.rect.right);
                    let box_px = line.rect.right - line.rect.left;
                    assert!(box_px > 0);
                    assert_eq!(line_tip(line, box_px), None, "{}", line.text);
                    assert_eq!(line_tip(line, box_px + 1), Some(line.text.as_str()), "{}", line.text);
                }
                let desc = tx(c.spec.desc);
                if desc.is_empty() {
                    continue;
                }
                let line = lines.iter().find(|l| l.text == desc).expect(desc);
                let content = RECT { left: 0, top: 0, right: 4000, bottom: 4000 };
                let x = (line.rect.left + line.rect.right) / 2;
                let y = (line.rect.top + line.rect.bottom) / 2;
                let hit = tip_hit(&lines, x, y, content).expect(desc);
                assert_eq!(hit.line.text, desc);
                assert_eq!(line_tip(hit.line, 100_000), Some(desc));
                let cx = (c.ctl.left + c.ctl.right) / 2;
                let cy = (c.ctl.top + c.ctl.bottom) / 2;
                assert!(tip_hit(&lines, cx, cy, content).is_none(), "the control is not the description");
                let above = RECT { bottom: line.rect.top, ..content };
                assert!(tip_hit(&lines, x, y, above).is_none(), "a line scrolled out of the viewport has no tip");
            }
        }
        let g = geo(client(), &shot(0, ""));
        assert!(tx(card_of(&g, Ctl::Lang).spec.desc).contains("English"));
        assert!(tx(card_of(&g, Ctl::Face).spec.desc).contains("whole window"));
        assert!(tx(card_of(&g, Ctl::Toggle(TG_ONE)).spec.desc).contains("dragging a"));
    }

    #[test]
    fn korean_pane_and_file_descriptions_use_the_same_truncation_rule() {
        let _lock = ui_lock();
        let _keep = lang(1);
        for page in [2usize, 3] {
            let g = geo(client(), &shot(page, ""));
            let mut saw = false;
            for item in &g.items {
                let Item::Card(c) = item else { continue };
                let desc = tx(c.spec.desc);
                if desc.is_empty() {
                    continue;
                }
                saw = true;
                let lines = card_tip_lines(c, 96, &card_copy(c));
                let line = lines.iter().find(|l| l.text == desc).expect("korean description");
                let box_px = line.rect.right - line.rect.left;
                assert_eq!(c.rect.bottom - c.rect.top, card_h(&c.spec, 96));
                assert_eq!(line_tip(line, box_px), None);
                assert_eq!(line_tip(line, box_px + 1), Some(desc));
            }
            assert!(saw, "page {page} has a description");
        }
    }

    #[test]
    fn description_box_scales_with_dpi_and_the_card_stays_one_line_tall() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let mut widths = Vec::new();
        for dpi in [96, 144, 192] {
            let g = geo(client_at(dpi), &shot_at(0, dpi));
            let c = card_of(&g, Ctl::Lang);
            assert_eq!(c.rect.bottom - c.rect.top, card_h(&c.spec, dpi));
            let line = card_tip_lines(c, dpi, &card_copy(c)).into_iter().find(|l| l.text.contains("English")).expect("language description");
            assert_eq!(line.rect.top, c.rect.top + sc(dpi, 12) + sc(dpi, 20));
            assert_eq!(line.rect.bottom, c.rect.bottom - sc(dpi, 12));
            widths.push(line.rect.right - line.rect.left);
        }
        assert_eq!(widths[1] * 2, widths[0] * 3, "144 DPI is 1.5× the 96 DPI box");
        assert_eq!(widths[2], widths[0] * 2, "192 DPI is 2× the 96 DPI box");
        let text = tx(crate::Key::DefaultFollowsWindowsDisplayLanguageKorea);
        assert_eq!(ellipsis_tip(text, widths[0] + 1, widths[0]), Some(text));
        assert_eq!(ellipsis_tip(text, widths[2], widths[2]), None);
    }

    #[test]
    fn measured_description_overflows_and_a_short_label_does_not() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let desc = tx(crate::Key::DefaultFollowsWindowsDisplayLanguageKorea);
        let label = tx(crate::Key::DisplayLanguage);
        assert!(desc.contains("English"));
        for dpi in [96, 144, 192] {
            let g = geo(client_at(dpi), &shot_at(0, dpi));
            let card = card_of(&g, Ctl::Lang);
            let lines = card_tip_lines(card, dpi, &card_copy(card));
            let desc_line = lines.iter().find(|l| l.text == desc).expect("description");
            let title_line = lines.iter().find(|l| l.text == label).expect("label");
            assert_eq!(card.rect.bottom - card.rect.top, card_h(&card.spec, dpi));
            unsafe {
                let meta = crate::test_meta_font(dpi);
                let body = crate::test_body_font(dpi);
                let dc = GetDC(None);
                let wide = win::text_w(dc, meta, desc);
                let short = win::text_w(dc, body, label);
                if !dc.is_invalid() {
                    let _ = ReleaseDC(None, dc);
                }
                crate::delete_font(meta);
                crate::delete_font(body);
                let box_px = desc_line.rect.right - desc_line.rect.left;
                let title_box = title_line.rect.right - title_line.rect.left;
                assert!(wide > box_px, "dpi {dpi}: description is {wide}px in a {box_px}px box");
                assert_eq!(line_tip(desc_line, wide), Some(desc));
                assert_eq!(line_tip(desc_line, box_px), None);
                assert!(short <= title_box, "dpi {dpi}: label is {short}px in a {title_box}px box");
                assert_eq!(line_tip(title_line, short), None);
                assert_eq!(line_tip(title_line, title_box + 1), Some(label));
            }
        }
    }

    #[test]
    fn nav_label_tips_only_when_it_does_not_fit() {
        let _lock = ui_lock();
        let _keep = lang(0);
        let g = geo(client(), &shot(0, ""));
        let lines = settings_tip_lines(&g, 0, 96, card_copy);
        let general = lines.iter().find(|l| l.text == tx(PAGES[0]) && !l.clip).expect("nav label");
        let box_px = general.rect.right - general.rect.left;
        assert_eq!(line_tip(general, box_px), None);
        assert_eq!(line_tip(general, box_px + 1), Some(tx(PAGES[0])));
        let x = (general.rect.left + general.rect.right) / 2;
        let y = (general.rect.top + general.rect.bottom) / 2;
        let hit = tip_hit(&lines, x, y, g.content).expect("nav");
        assert_eq!(hit.line.text, tx(PAGES[0]));
        assert!(!hit.line.clip);
    }
}
