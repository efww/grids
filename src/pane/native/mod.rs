//! Drawn file list for ordinary folders.
//!
//! When `native_list` is on, a plain drive or UNC folder is painted here.
//! Special folders stay on the Explorer list. The UI thread does not read the
//! directory: [`enumerate`] posts snapshots and [`model`] sorts them.

pub(crate) mod clip;
mod drag;
mod drag_scroll;
mod filedrop;
mod counters;
mod delta;
mod keys;
mod select;
#[cfg(test)]
pub(crate) use select::{F_FOCUS, F_OTHERS, F_SELECT, F_VISIBLE};
mod textcache;
pub(crate) mod enumerate;
pub(crate) mod display;
pub(crate) mod icons;
pub(crate) mod thumbs;
pub(crate) mod format;
pub(crate) mod kind;
pub(crate) mod grid;
pub(crate) mod group;
pub(crate) mod layout;
pub(crate) mod model;
mod keep;
mod snap;
mod stars;
mod a11y;
mod ime;
mod open;
mod props;
pub(crate) mod undo;
mod paint;
mod rename_chars;
mod rename_click;
mod route;
pub(crate) mod timing;
mod watch;
mod win;

pub(crate) use counters::{arm as arm_counters, armed, reset as reset_counters, snapshot as counter_snapshot};
pub(crate) use stars::{drawn as stars_drawn, last_full as stars_last};
pub(crate) use filedrop::{channel_drop_at, channel_drop_begin, channel_drop_commit, channel_drop_end, native_drop_row, sync_drop_target, DropAim, DropReport};
pub(crate) use enumerate::mark_ui_thread;
pub(crate) use keep::{reorder as reorder_kept, shift_insert as shift_kept_insert, shift_remove as shift_kept_remove};
pub(crate) use win::{
    begin_rename, begin_rename_named, captures, channel_drag, channel_focus, channel_menu_point, channel_mode, channel_open, channel_point, channel_scroll, channel_uia, channel_up, channel_view, fallback, fallback_count, flush_list, go_back, go_forward, go_parent, list_hwnd, list_proc, mode_pair, note_shell_arrival, on_activate, on_clipboard, on_ext_changed, on_hidden_changed, on_key, open_folder, paint_if_pending, prime_native, rename_capture, rename_hwnd, set_rename_composition, yield_shell,
    arm_reveal, clear_reveal, shell_held,
    accept_saved, apply_folder_view, arm_pane_tab, arm_pane_tab_as, channel_group, channel_state, channel_toggle_group, focused_names, label_at, live_snap, pane_group, reload, remember_live, remember_pane_tab, remember_parked, copy_pane_tab_keep, restore_pane_tab, repaint_marks, restyle_all, row_count, select_parsing_name, select_view_flags, selected_child, selected_count, selected_focus, selected_folder, selected_neighbour, selected_paths, selected_total, name_selected, set_filter, set_pane_group, set_pane_mode, shell_deferred, showing, status_snap, take_pending_top, user_column_width, user_sort, view_touch, wants_native, zone_client, ChannelPick, ChannelScroll, ChannelView, ListedSize, ViewTouch,
};

/// Direct2D and DirectWrite, once, on the UI thread, before the first folder.
pub(crate) fn warm_paint() {
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() }.max(96) as i32;
    paint::warm(dpi);
}
