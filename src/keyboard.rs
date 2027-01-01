use crate::*;

// ---------- keyboard ----------

// Screen readers hear where a pane key went ("Pane 2 of 4 · Downloads"), after the list's own item: only when the
// active pane did change (not on a held key's repeats, nor with no pane that way). The mouse says nothing: it is seen.
// Seen too: the pane reached gets a fading ring (flash_pane), again on each repeat that lands on another pane.
pub(crate) unsafe fn pane_said(before: usize, repeat: bool) {
    let now = app(|a| a.s.active);
    if now != before {
        flash_pane(now);
    }
    if !repeat && now != before {
        say_pane(now);
    }
}

// A tab key on pane i (change: true when it started a browse). Read out only when the tab number or count changed
// (not one tab, the last tab's beep, a failed browse, no such tab, an end): a browse is read when its folder has
// opened (on_nav: the new view takes the focus, which would cut the words off), anything else at once.
pub(crate) unsafe fn tab_said(i: usize, repeat: bool, change: impl FnOnce() -> bool) {
    let state = || {
        app(|a| {
            let n = a.s.tab_list(i).len();
            (a.s.tab[i].min(n - 1), n)
        })
    };
    if repeat {
        change();
        return;
    }
    let before = state();
    app(|a| a.say_nav = Some(i)); // set first: a folder may open inside the browse call itself
    let browsed = change();
    // on_nav has read it out already
    if !app(|a| a.say_nav == Some(i)) {
        return;
    }
    if state() == before || !browsed {
        app(|a| a.say_nav = None);
        if state() != before {
            say_pane(i);
        }
    }
}

pub(crate) unsafe fn key(m: &MSG) -> bool {
    // the preview takes its own keys; pane shortcuts must not act behind it
    if let Some(used) = peek_key(m) {
        return used;
    }
    // the Everything search box takes its list keys; the rest is typing
    if let Some(used) = ev_key(m) {
        return used;
    }
    // Ctrl+P's popup: its list keys, Enter, Esc and Ctrl+P; the rest is typing (no Ctrl+W, Alt+← … behind it)
    if let Some(used) = sw_key(m) {
        return used;
    }
    // Alt+F7's find in files: its list keys, Enter, Esc and Alt+F7; the rest is typing
    if let Some(used) = gr_key(m) {
        return used;
    }
    // Ctrl+Shift+G's subfolders: its list keys, Enter, F5 / F6, Esc and Ctrl+Shift+G; the rest is typing
    if let Some(used) = sf_key(m) {
        return used;
    }
    // folder usage: every key is its own while it has the focus (no Ctrl+W, Alt+← … on the pane behind)
    if let Some(used) = usage_key(m) {
        return used;
    }
    // '/' quick find: ↓/↑, F3, Enter, Esc are its own; the rest is typing (no pane shortcut behind it)
    if let Some(used) = qf_key(m) {
        return used;
    }
    let down =|k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
    let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
    // the pattern box takes Enter / Esc; everything else is typing, so pane shortcuts stay out of it
    if app(|a| a.matcher.as_ref().is_some_and(|x| x.edit == m.hwnd)) {
        match VIRTUAL_KEY(m.wParam.0 as u16) {
            VK_RETURN => {
                app(|x| x.held = Some(VK_RETURN.0));
                run_match(shift);
            }
            VK_ESCAPE => close_match(true),
            _ => return false,
        }
        return true;
    }
    // the shortcut list: Esc (after emptying its find box) and Ctrl+/ close it (focus goes back), Tab / Ctrl+F move
    // between the list and the find box; every other key is theirs (no pane shortcuts behind it)
    let keys = app(|a| a.keys_popup);
    if !keys.0.is_null() && (m.hwnd == keys || IsChild(keys, m.hwnd).as_bool()) {
        return keys_key(m, keys, ctrl, shift, alt);
    }
    // the saved sessions popup: Ctrl+O closes it, every other key is its own (load_key); no Ctrl+W, Ctrl+1,
    // Alt+← ... acting on the panes behind it. Its rename box never gets here (pre_translate takes it first).
    let load = app(|a| a.load);
    if !load.0.is_null() && m.hwnd == load {
        if VIRTUAL_KEY(m.wParam.0 as u16) == VK_O && ctrl && !shift && !alt {
            if m.lParam.0 & (1 << 30) == 0 {
                toggle_load();
            }
            return true;
        }
        return false;
    }
    // the getting started tour: Enter, ←/→, Tab, Esc and Ctrl+/ are its own; other keys stay with its buttons
    if let Some(used) = tour_key(m) {
        return used;
    }
    // Alt+↑/↓ in the favourites list reorders it, not the pane behind (Up / recent folders)
    let fav = app(|a| a.fav_popup);
    if !fav.0.is_null() && m.hwnd == fav && fav_step(VIRTUAL_KEY(m.wParam.0 as u16), ctrl, alt, shift).is_some() {
        return false;
    }
    // a focused top toolbar button: ←/→, Home / End, Enter and Esc (with no Ctrl, Alt or Shift: Alt+← stays Back,
    // Alt+Shift+→ the pane move); other keys go on to the shortcuts below
    if !ctrl && !shift && !alt && is_toolbar_button(m.hwnd) {
        if let Some(used) = toolbar_key(m) {
            return used;
        }
    }
    pane_key(m, ctrl, shift, alt, false)
}

// key()'s pane shortcuts. run: not pressed but picked in the shortcut list (run_key), with that key's Ctrl / Shift /
// Alt: no tip is marked learned, nothing counts as typed, and Explorer's own keys do nothing (false).
unsafe fn pane_key(m: &MSG, ctrl: bool, shift: bool, alt: bool, run: bool) -> bool {
    if let Some(i) = pane_of(m.hwnd) {
        set_active(i);
    }
    let a = app(|a| a.s.active);
    let key_used = |tip: usize| {
        if !run {
            key_used(tip);
        }
    };
    let addr = pane_ctl(a, ID_EDIT) == Some(m.hwnd);
    let filt = pane_ctl(a, ID_FILTER) == Some(m.hwnd);
    // F2, Del, Ctrl+C/V ... are the shell view's accelerators: hand them over.
    let shell = || {
        if run {
            return false; // its accelerators read the real Ctrl / Shift / Alt, which are not down
        }
        let Some(sv) = view_of::<IShellView>(a) else { return false };
        let svh = sv.GetWindow().unwrap_or_default();
        (svh == m.hwnd || IsChild(svh, m.hwnd).as_bool()) && sv.TranslateAccelerator(m) == S_OK
    };
    let list = || view_of::<IShellView>(a).and_then(|v| v.GetWindow().ok()).is_some_and(|v| in_view_list(v, m.hwnd));
    // Explorer's type-to-find takes a space inside a name: a Space soon after typing stays the list's
    // Ctrl+`: the key left of 1 by its place (scan code 0x29, not extended), whatever the layout or an IME calls it
    let vk = match VIRTUAL_KEY(m.wParam.0 as u16) {
        _ if ctrl && !shift && !alt && (m.lParam.0 >> 16) & 0x1FF == 0x29 => VK_OEM_3,
        k => k,
    };
    let repeat = m.lParam.0 & (1 << 30) != 0; // a held key's auto-repeat: still acts, but isn't read out
    let typed_ago = LAST_TYPED.get().map(|t| t.elapsed());
    if !run && key_types(vk, ctrl, alt) && list() {
        LAST_TYPED.set(Some(Instant::now()));
    }
    // a selection still being made in this list (bulk_tick) stops at Esc, which goes no further, held or not (the view
    // would let the selection go), and at Del, which then deletes what is selected so far
    let esc = vk == VK_ESCAPE && !ctrl && !shift && !alt;
    if !run && (esc || vk == VK_DELETE) && list() && bulk_stop(a) && esc {
        app(|x| x.held = Some(VK_ESCAPE.0));
        return true;
    }
    let in_main = || {
        let main = app(|x| x.main);
        m.hwnd == main || IsChild(main, m.hwnd).as_bool()
    };
    // the key is typed into an Edit box (a rename box in the list or the tree, …)
    let in_edit = || {
        let mut c = [0u16; 16];
        let n = GetClassNameW(m.hwnd, &mut c) as usize;
        String::from_utf16_lossy(&c[..n]).eq_ignore_ascii_case("Edit")
    };
    // the name box of an item being renamed in the active pane's list (an Edit inside its shell view)
    let renaming = || {
        in_edit()
            && view_of::<IShellView>(a).and_then(|v| v.GetWindow().ok()).is_some_and(|v| !v.0.is_null() && IsChild(v, m.hwnd).as_bool())
    };
    // the key Windows calls VK_OEM_2 types '/' on this layout (a German one's is '#': typing, as before)
    let slash = vk == VK_OEM_2 && MapVirtualKeyW(VK_OEM_2.0 as u32, MAPVK_VK_TO_CHAR) == '/' as u32;
    let ctx = KeyCtx { addr, filt, tabs: tabs_on(), panes: app(|x| x.s.panes()), typed_ago, slash, list: &list, in_main: &in_main, renaming: &renaming };
    // key_route picks where the key goes; the arms here do it (and say whether it was used)
    let route = key_route(vk, ctrl, shift, alt, &ctx);
    let tc = !run && app(|x| x.s.tc_keys);
    let route = tc_route(route, tc, vk, [ctrl, shift, alt], &list, &|| user_key(vk, ctrl, shift, alt).is_some());
    if !run {
        start_tip_used(route); // a key with a start tip: that tip is not needed any more
    }
    match route {
        KeyRoute::Typing => return !(addr || filt) && shell(),
        KeyRoute::Peek => {
            if !repeat {
                open_peek(a);
                // it opened (a focused item): its habit tip waits for it to close, so the preview doesn't hide it
                app(|x| x.peek_key = (!x.peek.0.is_null()).then_some(if vk == VK_F3 { HABIT_F3 } else { HABIT_SPACE }));
            }
        }
        // held while zoomed, one pane per press: each step lays the whole grid out again
        KeyRoute::CyclePane(d) => {
            if !(repeat && app(|x| x.zoom.is_some())) {
                cycle(d);
                pane_said(a, repeat);
            }
        }
        // the keys that have a mouse tip (mouse_tip) mark it learned
        KeyRoute::NewTab => {
            key_used(TIP_NEW_TAB);
            tab_said(a, repeat, || {
                new_tab(a);
                false
            });
        }
        KeyRoute::CloseTab => {
            key_used(TIP_CLOSE_TAB);
            tab_said(a, repeat, || close_tab(a, app(|x| x.s.tab[a])));
        }
        KeyRoute::ReopenTab => {
            if !repeat {
                reopen_last(a);
            }
        }
        KeyRoute::DupTab => tab_said(a, repeat, || dup_tab(a, app(|x| x.s.tab[a]))),
        KeyRoute::StepTab(d) => tab_said(a, repeat, || step_tab(a, d)),
        KeyRoute::MoveTab(d) => tab_said(a, repeat, || {
            move_cur_tab(a, d);
            false
        }),
        KeyRoute::NthTab(n) => tab_said(a, repeat, || pick_nth_tab(a, n)),
        // held, it moves once (a repeat would move the next tab too)
        KeyRoute::SendTab(j) => {
            if !repeat {
                send_tab(a, app(|x| x.s.tab[a].min(x.s.tab_list(a).len() - 1)), j);
            }
        }
        KeyRoute::Pane(i) => {
            set_active_keep(i, true);
            focus_view(i);
            pane_said(a, repeat);
        }
        // the pane active before this one (tmux's last-pane); again, back here. Held, it goes once (no flicker).
        KeyRoute::LastPane => {
            if !repeat {
                match app(|x| x.prev_active.filter(|&k| k != x.s.active && k < x.s.panes() && x.panes[k].is_some())) {
                    Some(k) => {
                        set_active_keep(k, true);
                        focus_view(k);
                        pane_said(a, false);
                    }
                    None => {
                        warn(no_prev_pane_note(KO.load(Ordering::Relaxed)).into());
                    }
                }
            }
        }
        KeyRoute::MovePane(dx, dy) => {
            if !(repeat && app(|x| x.zoom.is_some())) {
                move_pane(dx, dy);
                pane_said(a, repeat);
            }
        }
        KeyRoute::Swap(dx, dy) => swap_dir(dx, dy),
        // held, one split or close per press: a repeat would fill the grid or close every pane
        KeyRoute::Split(right) => {
            if !repeat {
                split_pane(right);
            }
        }
        KeyRoute::ClosePane => {
            if !repeat {
                close_pane();
            }
        }
        KeyRoute::Nudge(dx, dy) => nudge_split(dx, dy, repeat),
        // held, one step; the Enter still down never reaches the list once Ctrl or Alt is let go (Alt+Enter is
        // Explorer's Properties, Enter opens)
        KeyRoute::Size => {
            if !repeat {
                app(|x| x.held = Some(VK_RETURN.0));
                step_size();
            }
        }
        // the menu opens when the keys are let go: the Enter still down would pick its first row
        KeyRoute::OpenWith => {
            if !repeat {
                app(|x| x.held = Some(VK_RETURN.0));
                OPENWITH_KEY.set(Some(a));
            }
        }
        KeyRoute::Back => {
            key_used(TIP_BACK);
            browse(a, SBSP_NAVIGATEBACK);
        }
        KeyRoute::Forward => {
            key_used(TIP_FWD);
            browse(a, SBSP_NAVIGATEFORWARD);
        }
        KeyRoute::Up => {
            key_used(TIP_UP);
            browse(a, SBSP_PARENT);
        }
        KeyRoute::Sibling(d) => {
            if !repeat {
                sibling_step(a, d);
            }
        }
        KeyRoute::FocusAddr => return focus_ctl(a, ID_EDIT),
        KeyRoute::Everything => {
            key_used(TIP_EV);
            open_ev();
        }
        KeyRoute::FocusFilter => return focus_ctl(a, ID_FILTER),
        KeyRoute::Hidden => toggle_said(ID_HIDDEN, repeat, || toggle_hidden()), // a Windows setting: Explorer too
        KeyRoute::Save => save_current(),
        KeyRoute::Load => {
            if !repeat {
                key_used(TIP_LOAD);
                toggle_load();
            }
        }
        KeyRoute::Switch => {
            if !repeat {
                open_switcher();
            }
        }
        KeyRoute::Grep if !repeat => open_grep(a), // held, it opens once
        KeyRoute::Grep => {}
        KeyRoute::Favs => {
            key_used(TIP_FAVS);
            open_favs();
        }
        // not while the list is open: it would shrink the favourites under the list's highlight
        KeyRoute::FavToggle => {
            if !repeat && app(|x| x.fav_popup.0.is_null()) {
                fav_key(a);
            }
        }
        KeyRoute::Keys => {
            if !repeat {
                toggle_keys();
            }
        }
        KeyRoute::Zoom => {
            key_used(TIP_ZOOM);
            toggle_zoom();
        }
        KeyRoute::Tree => toggle_said(ID_TREE, repeat, || toggle_tree()),
        KeyRoute::Gather => gather_explorer(),
        KeyRoute::Rename => {
            if !repeat {
                open_rename(a);
            }
        }
        KeyRoute::Help if !repeat => open_help(), // held, it opens once
        KeyRoute::Help => {}
        KeyRoute::WhatsThis => {
            if !repeat {
                help_pick_start();
            }
        }
        // held, Ctrl+Shift+Enter runs once: after it the address is this folder again, and a repeat would ask again
        KeyRoute::AddrGo(up) => {
            if !(up && repeat) {
                go_edit(a, up, false, !repeat);
            }
        }
        // Alt+Enter: a folder in a new tab, gone to (a browser's); held, it opens once and the Enter still down
        // doesn't reach the list it lands in (where Alt+Enter is Explorer's Properties)
        KeyRoute::AddrTab => {
            if !repeat {
                app(|x| x.held = Some(VK_RETURN.0));
                go_edit(a, false, true, true);
            }
        }
        // Ctrl+Enter: the typed command on the selected files; held, it runs once, and the Enter still down never
        // reaches the list the focus goes back to (its Ctrl+Enter opens folders as tabs)
        KeyRoute::AddrRunSel => {
            if !repeat {
                app(|x| x.held = Some(VK_RETURN.0));
                go_edit_sel(a);
            }
        }
        // held, it steps through the matches as pressed again
        KeyRoute::AddrComplete(back) => return addr_complete(a, m.hwnd, back),
        KeyRoute::AddrHist(older) => return addr_hist(a, m.hwnd, older),
        KeyRoute::FilterApply => {
            remember_filter(a);
            apply_filter(a);
            focus_view(a);
        }
        // held, it goes once: the ↓ still down never moves on from the item it lands on
        KeyRoute::FilterDown => {
            if !repeat {
                app(|x| x.held = Some(VK_DOWN.0));
                filter_down(a, m.hwnd);
            }
        }
        KeyRoute::FilterHist => filter_hist(m.hwnd),
        // held, it searches once, and the Enter still down never reaches the list (its Shift+Enter is Explorer's
        // "open in a new window"); when no search starts, the focus stays in the filter to fix what is typed
        KeyRoute::FilterSearch => {
            if !repeat {
                app(|x| x.held = Some(VK_RETURN.0));
                if filter_search(a) {
                    focus_view(a);
                }
            }
        }
        // held, it runs once, and the Enter still down never reaches the list (its Ctrl+Enter opens folders as tabs)
        KeyRoute::FilterAll => {
            if !repeat {
                app(|x| x.held = Some(VK_RETURN.0));
                filter_all(a, m.hwnd);
            }
        }
        KeyRoute::AddrCancel => addr_reset(a, m.hwnd),
        KeyRoute::FilterClear => {
            _ = SetWindowTextW(m.hwnd, w!(""));
            apply_filter(a);
            focus_view(a);
        }
        KeyRoute::FocusRing => {
            let th = app(|x| x.tree_hwnd);
            let tv = FindWindowExW(Some(th), None, w!("SysTreeView32"), PCWSTR::null()).ok().filter(|_| !th.0.is_null() && IsWindowVisible(th).as_bool());
            let in_tree = th == m.hwnd || IsChild(th, m.hwnd).as_bool();
            let on_bar = is_toolbar_button(m.hwnd);
            let pos = if addr { 1 } else if filt { 2 } else if in_tree { 3 } else if on_bar { 4 } else { 0 };
            let to = focus_ring(pos, shift, tv.is_some());
            if to != 4 {
                toolbar_ring_off();
            }
            match to {
                1 => _ = focus_ctl(a, ID_EDIT),
                2 => _ = focus_ctl(a, ID_FILTER),
                3 => {
                    flush_tree_sync();
                    _ = SetFocus(tv);
                    reveal_tree_selection();
                }
                4 => focus_toolbar(),
                _ => focus_view(a),
            }
        }
        KeyRoute::KindMenu => kind_menu(a),
        KeyRoute::GoMenu => {
            if !repeat {
                go_menu(a);
            }
        }
        // held, it opens once
        KeyRoute::UpMenu => {
            app(|x| x.held = Some(VK_OEM_5.0));
            up_key(a);
        }
        // Alt+F1: the drives and places menu, opened when F1 is let go (as Ctrl+M's), so F1's repeats can't pick in
        // it and Alt may go up first or after; held, it opens once
        KeyRoute::DriveMenu => {
            if !repeat {
                app(|x| x.held = Some(VK_F1.0));
                PLACE_KEY.set(Some(a));
            }
        }
        KeyRoute::Refresh => {
            resum_sizes();
            if let Some(sv) = view_of::<IShellView>(a) {
                mark_reread(a);
                _ = sv.Refresh();
            }
            spin_refresh(a);
        }
        KeyRoute::NoteLog => {
            if !repeat {
                open_note_log(true);
            }
        }
        // held, it toggles once (a repeat would flicker in and out)
        KeyRoute::FullScreen => {
            if !repeat {
                toggle_said(ID_FULL, false, || toggle_full(app(|x| x.main)));
            }
        }
        KeyRoute::BoxKey => return false,
        // Held, it opens once: the Enter still down doesn't open an item in the list that comes.
        KeyRoute::OpenTabs(go) => {
            let paths = if repeat { Vec::new() } else { tab_targets(a, go) };
            if paths.is_empty() {
                return shell();
            }
            app(|x| x.held = Some(VK_RETURN.0));
            if go {
                tab_said(a, false, || open_in_tabs(a, &paths, true));
            } else {
                open_in_tabs(a, &paths, false);
                set_note(opened_tabs_note(paths.len().min(OPEN_TABS_MAX), KO.load(Ordering::Relaxed)));
            }
        }
        KeyRoute::Mark => mark_and_next(a),
        KeyRoute::NextSel(dir) => step_selected(a, dir),
        // held, it goes on group by group
        KeyRoute::Edge(dir, extend) => step_edge(a, dir, extend),
        KeyRoute::Sort(kind) => {
            if !repeat {
                sort_by(a, kind);
            }
        }
        KeyRoute::CopyPaths => copy_paths(a, repeat),
        // held, it opens once (and the repeats don't reach the view)
        KeyRoute::Edit => {
            if !repeat {
                edit_files(a);
            }
        }
        // held, it asks once
        KeyRoute::TcSend(mv) => {
            if !repeat {
                tc_send(a, mv);
            }
        }
        // Del itself from here on, down to the list getting it when the view doesn't take it: the same bin, questions
        // and Ctrl+Z note. Held, it deletes once.
        KeyRoute::TcDelete => {
            let del = MSG { wParam: WPARAM(VK_DELETE.0 as usize), lParam: LPARAM(0x153_0001), ..*m }; // Del's scan code, pressed once
            if !repeat && !pane_key(&del, false, false, false, false) {
                DispatchMessageW(&del);
            }
        }
        KeyRoute::Usage => {
            if !repeat {
                open_usage(a);
            }
        }
        // the ⇄ menu opens when M is let go, so M's auto-repeats (swallowed while held) can't pick its "&Move" item
        KeyRoute::MoveMenu => {
            if !repeat {
                app(|x| x.held = Some(VK_M.0));
                MENU_KEY.set(Some(a));
            }
        }
        // opened when the keys are let go, so '.' and its repeats never reach the menu and a digit picked there isn't
        // Ctrl+digit; held, it opens once
        KeyRoute::FitMenu => {
            app(|x| x.held = Some(VK_OEM_PERIOD.0));
            FIT_KEY.set(Some(a));
        }
        // held until released, as the key pressed (Num+, Num− or Ctrl+Shift+A's A): one box / inversion per press
        KeyRoute::Match(desel) => {
            app(|x| x.held = Some(vk.0));
            open_match(a, desel);
        }
        // held until released, like Match: once per press, and a Num+ repeat after Alt is let go never opens the
        // pattern box. Used here, so no WM_SYSCHAR beep and no view menu when Alt goes up (menu_key_step).
        KeyRoute::SameExt(desel) => {
            app(|x| x.held = Some(vk.0));
            select_same_ext(a, desel);
        }
        // held like SameExt, so a Num* repeat after Alt is let go never inverts the selection
        KeyRoute::SamePair => {
            app(|x| x.held = Some(vk.0));
            select_pairs(a);
        }
        KeyRoute::Invert => {
            app(|x| x.held = Some(vk.0));
            invert_selection(a);
        }
        // held, it opens once: the '/' still down doesn't type into the box
        KeyRoute::QuickFind => {
            app(|x| x.held = Some(vk.0));
            open_quickfind(a);
        }
        // held, it opens once
        KeyRoute::Hints => {
            app(|x| x.held = Some(vk.0));
            open_labels(a);
        }
        // held, it restores once (a repeat would go straight back)
        KeyRoute::RestoreSel => {
            app(|x| x.held = Some(vk.0));
            restore_selection(a);
        }
        // held, it hides (or shows) the rest once
        KeyRoute::OnlySel => {
            app(|x| x.held = Some(vk.0));
            only_selected(a);
        }
        // held, it asks (or stops) once
        KeyRoute::FastDelete => {
            if !repeat {
                fastdel_key(a);
            }
        }
        // held, it compares once
        KeyRoute::Diff => {
            app(|x| x.held = Some(vk.0));
            diff_key(a);
        }
        // held, it links (or unlinks) once
        KeyRoute::Lock => {
            app(|x| x.held = Some(vk.0));
            lock_key(a);
        }
        // held, it turns on (or off) once
        KeyRoute::Glance => {
            app(|x| x.held = Some(vk.0));
            glance_key(a);
        }
        // held, it steps once (no flicker); the key never reaches the view
        KeyRoute::RenameCycle => {
            if !repeat {
                rename_cycle_key(a, m.hwnd);
            }
        }
        // held, it keeps stepping
        KeyRoute::RenameStep(up) => rename_step_key(a, m.hwnd, up, repeat),
        KeyRoute::Recent => recent_menu(a),
        KeyRoute::NewFolder => {
            if !repeat {
                new_folder(a);
            }
        }
        KeyRoute::NewText => {
            if !repeat {
                new_text_file(a);
            }
        }
        KeyRoute::Group => {
            if !repeat {
                group_key(a);
            }
        }
        KeyRoute::Ungroup => {
            if !repeat {
                ungroup_key(a);
            }
        }
        // held, it copies once
        KeyRoute::Stamp => {
            if !repeat {
                stamp_key(a);
            }
        }
        KeyRoute::Unpack => {
            if !repeat {
                unpack_key(a);
            }
        }
        KeyRoute::Pack => {
            if !repeat {
                pack_key(a);
            }
        }
        KeyRoute::Paste => {
            if !paste_key(repeat, || try_paste(a)) {
                return shell();
            }
        }
        // held, it goes once
        KeyRoute::PasteGo => {
            if !repeat {
                paste_go(a);
            }
        }
        // held, it goes once
        KeyRoute::LinkTarget => {
            if !repeat {
                link_target(a);
            }
        }
        // a key of the user's own (grids-keys.txt): in the list or the tree only, never an Edit box (renaming in
        // the list or the tree …) or another Grids window (the boxes' keys are BoxKey above); held, it goes once.
        // It comes before Ctrl+Shift+1 … 8's view change, Ctrl+Shift+9, Ctrl+J, Ctrl+Shift+G, Ctrl+Shift+K and Ctrl+F8 (user_key_skip lets those be a user's).
        KeyRoute::Shell | KeyRoute::View(_) | KeyRoute::ViewAll | KeyRoute::Arrived | KeyRoute::SubFolder | KeyRoute::Columns | KeyRoute::GroupBy => match (user_key(vk, ctrl, shift, alt).filter(|_| in_main() && !in_edit()), route) {
            // one of Grids' own items runs when the keys are let go: held on, the key would pick in the menu that opens
            (Some(u), _) if !repeat && own_action(&u.what).is_some() => {
                app(|x| x.held = Some(vk.0));
                MENU_KEY.set(None); // Ctrl+M's and Alt+F1's, had their release been missed: `held` is this key's now
                PLACE_KEY.set(None);
                OWN_KEY.set(Some((a, u, list())));
            }
            (Some(u), _) if !repeat => user_run(a, &u, list()),
            (Some(_), _) => {}
            (None, KeyRoute::View(n)) => {
                if !repeat {
                    set_view(a, n);
                }
            }
            // held, it applies (or undoes) once
            (None, KeyRoute::ViewAll) => {
                if !repeat {
                    view_all(a);
                }
            }
            (None, KeyRoute::Arrived) => {
                if !repeat {
                    show_arrived(a);
                    pane_said(a, false);
                }
            }
            // opened when the keys are let go; held, it opens once
            (None, KeyRoute::Columns) => {
                app(|x| x.held = Some(vk.0));
                COLS_KEY.set(Some(a));
            }
            (None, KeyRoute::GroupBy) => {
                app(|x| x.held = Some(vk.0));
                GROUPBY_KEY.set(Some(a));
            }
            // held, it opens once; where a user's own Ctrl+Shift+G doesn't act (the boxes), neither does this one
            (None, KeyRoute::SubFolder) => {
                if !repeat && user_key(vk, ctrl, shift, alt).is_none() {
                    open_subfolder(a);
                }
            }
            (None, _) => {
                // before the view gets it: its question may still be up when the bin changes
                if vk == VK_DELETE && !ctrl && !shift && !alt && !repeat && !run && list() && !in_edit() {
                    del_mark(a);
                }
                return shell();
            }
        },
    }
    true
}

// What a user's own key does in pane i.
pub(crate) unsafe fn user_run(i: usize, u: &UserKey, in_list: bool) {
    match own_action(&u.what).flatten() {
        Some(OwnAct::Menu(_)) if !in_list => return warn(format!("{}: {}", u.cap, tr("⇄ menu items run only from the file list", "파일 목록에서 쓰는 키(⇄ 메뉴)"))),
        // keys false: its ↓ is for a menu that opens, and this one may not
        Some(OwnAct::Menu(c)) => {
            if let Some(h) = app(|a| a.panes[i].as_ref().map(|p| p.hwnd)) {
                open_in_menu(h, i, false, Some(c));
            }
            return;
        }
        Some(OwnAct::View(id)) => {
            _ = PostMessageW(Some(app(|a| a.main)), WM_COMMAND, WPARAM(id), LPARAM(0));
            return;
        }
        None => {}
    }
    match send_action(&u.what) {
        Some((mv, dst)) => send_key(i, &u.cap, dst, mv, in_list),
        None => go_text(i, &u.what, false, &u.cap, false),
    }
}

// ---------- a listed key run without pressing it (Enter on its row in the shortcut list) ----------

// A keycap as the shortcut list writes it ("Ctrl+Shift+PgDn", "Num−", "Ctrl+/") as (vk, ctrl, shift, alt). None: not
// one key ("Ctrl+1 … Ctrl+9", "Ctrl+C/X/V", "Alt+↓ in the filter", "Win+Alt+E").
pub(crate) fn cap_key(cap: &str) -> Option<(VIRTUAL_KEY, bool, bool, bool)> {
    let (mut ctrl, mut shift, mut alt, mut k) = (false, false, false, cap);
    loop {
        if let Some(r) = k.strip_prefix("Ctrl+") {
            (ctrl, k) = (true, r);
        } else if let Some(r) = k.strip_prefix("Shift+") {
            (shift, k) = (true, r);
        } else if let Some(r) = k.strip_prefix("Alt+") {
            (alt, k) = (true, r);
        } else {
            break;
        }
    }
    let f = k.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()).filter(|n| (1..=12).contains(n));
    let vk = match k {
        "Tab" => VK_TAB,
        "Enter" => VK_RETURN,
        "Esc" => VK_ESCAPE,
        "Space" => VK_SPACE,
        "Insert" => VK_INSERT,
        "Del" => VK_DELETE,
        "PgDn" => VK_NEXT,
        "PgUp" => VK_PRIOR,
        "Home" => VK_HOME,
        "End" => VK_END,
        "←" => VK_LEFT,
        "→" => VK_RIGHT,
        "↑" => VK_UP,
        "↓" => VK_DOWN,
        "/" => VK_OEM_2,
        "." => VK_OEM_PERIOD,
        "-" => VK_OEM_MINUS,
        "=" => VK_OEM_PLUS,
        "`" => VK_OEM_3,
        ";" => VK_OEM_1,
        "\\" => VK_OEM_5,
        "Num+" => VK_ADD,
        "Num\u{2212}" => VK_SUBTRACT,
        "Num*" => VK_MULTIPLY,
        "Num/" => VK_DIVIDE,
        _ => match (f, k.as_bytes()) {
            (Some(n), _) => VIRTUAL_KEY(VK_F1.0 + n - 1),
            (_, &[b]) if b.is_ascii_uppercase() || b.is_ascii_digit() => VIRTUAL_KEY(b as u16),
            _ => return None,
        },
    };
    Some((vk, ctrl, shift, alt))
}

// Where a keycap goes from the file list, when that is something Grids does; Ctrl+/, the list's own key, isn't.
pub(crate) fn cap_route(cap: &str, tabs: bool) -> Option<KeyRoute> {
    let (vk, ctrl, shift, alt) = cap_key(cap)?;
    Some(list_route(vk, ctrl, shift, alt, tabs)).filter(|r| !matches!(r, KeyRoute::Shell | KeyRoute::Typing | KeyRoute::BoxKey | KeyRoute::Keys))
}

// key_route with the focus in the file list and 16 panes, where the most keys are Grids' own.
fn list_route(vk: VIRTUAL_KEY, ctrl: bool, shift: bool, alt: bool, tabs: bool) -> KeyRoute {
    let (yes, no) = (|| true, || false);
    key_route(vk, ctrl, shift, alt, &KeyCtx { addr: false, filt: false, tabs, panes: 16, typed_ago: None, slash: true, list: &yes, in_main: &yes, renaming: &no })
}

// The keycap's key as if pressed in the active pane's list (focus_view first), then let go, which is when Ctrl+M's,
// Alt+F1's, Ctrl+\'s … menus open. key_route decides again with what is so now; false: nothing was done (tabs off,
// '/' on another layout, a paste only Explorer takes).
pub(crate) unsafe fn run_key(cap: &str) -> bool {
    let Some((vk, ctrl, shift, alt)) = cap_key(cap) else { return false };
    let (main, a) = app(|a| (a.main, a.s.active));
    // focus_view gives the focus to the view, which hands it to its list; if not yet, the list is looked up
    let list = view_of::<IShellView>(a).and_then(|v| v.GetWindow().ok()).and_then(|v| {
        let f = GetFocus();
        if in_view_list(v, f) {
            return Some(f);
        }
        [w!("DirectUIHWND"), w!("SysListView32")].into_iter().find_map(|c| FindWindowExW(Some(v), None, c, PCWSTR::null()).ok())
    });
    let m = MSG { hwnd: list.unwrap_or(main), message: WM_KEYDOWN, wParam: WPARAM(vk.0 as usize), lParam: LPARAM(1), ..Default::default() };
    let used = pane_key(&m, ctrl, shift, alt, true);
    pre_translate(&MSG { message: WM_KEYUP, ..m }); // clears `held` too
    used
}

// ---------- the user's own shortcuts: grids-keys.txt next to grids.exe, "key = what to do" a line ----------

pub(crate) const USER_KEYS_FILE: &str = "grids-keys.txt";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UserKey {
    pub(crate) vk: u16,
    pub(crate) ctrl: bool,
    pub(crate) shift: bool,
    pub(crate) alt: bool,
    pub(crate) cap: String,  // as the shortcut list writes it: "Ctrl+Shift+F12"
    pub(crate) what: String, // as typed in the address bar: a folder, `..`, a file, a command; or send_action's, own_action's
}

// Why a line of grids-keys.txt is left out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum KeySkip {
    Bad,   // not "key = what", or no such key name
    Plain, // no Ctrl or Alt, and not an F key: typing in the list
    AltGr, // Ctrl+Alt with a letter or digit: a character on many layouts (key_route's Typing)
    Taken, // one of Grids' own keys
    Twice, // the same key on a line above
    Dest,  // "copy > …" / "move > …" to something send_dst_ok turns down
    Item,  // "menu > …" / "view > …" with no such letter or name there
}

// "copy > D:\Backup" / "move > D:\Sorted", the actions only grids-keys.txt has: (move, folder), quotes around the
// folder off. '>' can't be in a Windows file name, so no folder or file line reads as one.
pub(crate) fn send_action(what: &str) -> Option<(bool, &str)> {
    let (verb, dst) = what.split_once('>')?;
    let mv = match verb.trim() {
        v if v.eq_ignore_ascii_case("copy") => false,
        v if v.eq_ignore_ascii_case("move") => true,
        _ => return None,
    };
    let dst = dst.trim();
    Some((mv, dst.strip_prefix('"').and_then(|d| d.strip_suffix('"')).map_or(dst, str::trim)))
}

// One of Grids' own items on a user's key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum OwnAct {
    Menu(char),  // the ⇄ menu's item with that letter
    View(usize), // a View menu item's command
}

// "menu > F" / "view > Dim background panes", only in grids-keys.txt too. None: neither form; Some(None): one of
// them, but no such letter or name.
pub(crate) fn own_action(what: &str) -> Option<Option<OwnAct>> {
    let (verb, item) = what.split_once('>')?;
    let (verb, item) = (verb.trim(), item.trim());
    if verb.eq_ignore_ascii_case("view") {
        return Some(view_item(item).map(OwnAct::View));
    }
    let mut cs = item.chars();
    let letter = cs.next().map(|c| c.to_ascii_uppercase()).filter(|&c| cs.next().is_none() && send_item(c).is_some());
    verb.eq_ignore_ascii_case("menu").then(|| letter.map(OwnAct::Menu))
}

// A folder a key may send to: a whole path (X:\… or \\server\share…) spelled the one plain way. send_check compares
// strings, so "D:\a\..\b", "D:\a/b", "D:\a.\b" or "\\?\D:\a" would slip past it. The disk isn't asked.
fn send_dst_ok(dst: &str) -> bool {
    let rest = match drive_letter(dst) {
        Some((_, r)) => r.strip_prefix('\\'),
        None => dst.strip_prefix(r"\\").filter(|r| r.trim_end_matches('\\').contains('\\')),
    };
    let plain = |s: &str| !s.is_empty() && !s.ends_with(['.', ' ']) && !s.contains(['/', ':', '*', '?', '"', '<', '>', '|']);
    rest.is_some_and(|r| r.is_empty() || r.strip_suffix('\\').unwrap_or(r).split('\\').all(plain))
}

// A key's selection can go to `dst`: as the ⇄ menu's, but not a copy into the folder it already sits in either
// (one key press would leave "- Copy" files there).
pub(crate) fn send_key_ok(srcs: &[String], dst: &str, mv: bool) -> bool {
    send_check(srcs, &src_keys(srcs), dst, mv) == Some(false)
}

// The user's key `key` sends pane i's whole selection to `dst`, or says why not. Only from the file list: in the
// tree the selection isn't what the eye is on.
unsafe fn send_key(i: usize, key: &str, dst: &str, mv: bool, in_list: bool) {
    let why = if !in_list {
        tr("copies / moves only from the file list", "파일 목록에서 쓰는 키(복사·이동)").to_string()
    } else {
        match pane_picked(i) {
            Err(why) => pick_text(&why).to_string(),
            Ok(srcs) => {
                if send_key_ok(&srcs, dst, mv) && send_elsewhere(srcs, dst, mv) {
                    return;
                }
                fail_text(Fail::SendCant, "", KO.load(Ordering::Relaxed))
            }
        }
    };
    warn(format!("{key}: {why}"));
}

// What F5 / F6 ask before sending `srcs` to pane `n` (from 1): how many and where, then the first names and the folder.
pub(crate) fn tc_ask_text(ko: bool, mv: bool, srcs: &[String], n: usize, dst: &str) -> String {
    const SHOWN: usize = 3;
    let c = srcs.len();
    let mut names: Vec<String> = srcs.iter().take(SHOWN).map(|p| mid_cut(&short_name(p), 60)).collect();
    if c > SHOWN {
        names.push(if ko { format!("… 외 {}개", c - SHOWN) } else { format!("… and {} more", c - SHOWN) });
    }
    let head = if ko {
        let to = if matches!(n % 10, 0 | 3 | 6) { "으로" } else { "로" }; // 3, 6 and 10 end in a consonant read out
        format!("{c}개를 패널 {n}{to} {}할까요?", if mv { "이동" } else { "복사" })
    } else {
        format!("{} {c} item{} to pane {n}?", if mv { "Move" } else { "Copy" }, if c == 1 { "" } else { "s" })
    };
    format!("{head}\n\n{}\n\n→ {dst}", names.join("\n"))
}

// F5 / F6 with Total Commander keys on: pane src's whole selection to the other pane's folder (glance_target's pane),
// after a question naming both, as the ⇄ menu sends it; or why not.
unsafe fn tc_send(src: usize, mv: bool) {
    let ko = KO.load(Ordering::Relaxed);
    let key = if mv { "F6" } else { "F5" };
    let (to, main) = app(|a| (glance_target(a.prev_active, src, a.s.panes(), |k| a.panes[k].is_some()), a.main));
    let Some(k) = to else {
        return warn(format!("{key}: {}", tr("no other pane to send to", "보낼 다른 패널이 없음")));
    };
    let n = k + 1;
    let dst = app(|a| a.s.paths[k].clone());
    if !is_fs(&dst) || stale(k) {
        return warn(if ko { format!("{key}: 패널 {n}에 디스크 폴더가 열려 있지 않음") } else { format!("{key}: pane {n} has no folder on a disk open") });
    }
    let srcs = match pane_picked(src) {
        Ok(srcs) => srcs,
        Err(why) => return warn(format!("{key}: {}", pick_text(&why))),
    };
    if !send_key_ok(&srcs, &dst, mv) {
        let why = fail_text(Fail::SendCant, "", ko);
        return warn(if ko { format!("{key} → 패널 {n}: {why}") } else { format!("{key} → pane {n}: {why}") });
    }
    let yes = if mv { tr("&Yes, move", "이동(&Y)") } else { tr("&Yes, copy", "복사(&Y)") };
    let go = ask_do(Some(main), "Grids", &tc_ask_text(ko, mv, &srcs, n, &dst), yes, tr2(NO_CANCEL), false, true);
    // answered with Enter: its auto-repeats would open a file in the list that gets the focus next
    if GetKeyState(VK_RETURN.0 as i32) < 0 {
        app(|a| a.held = Some(VK_RETURN.0));
    }
    focus_view(src);
    if !go {
        return;
    }
    // only to the folder the question showed
    if app(|a| k >= a.s.panes() || a.s.paths[k] != dst) || stale(k) {
        fail(Fail::SendChanged, "");
    } else if !send_elsewhere(srcs, &dst, mv) {
        fail(Fail::SendCant, "");
    }
}

// Ctrl / Shift / Alt (any order and case) + a letter, a digit or F1–F24, as (vk, ctrl, shift, alt).
pub(crate) fn user_key_cap(s: &str) -> Option<(u16, bool, bool, bool)> {
    let parts: Vec<String> = s.split('+').map(|p| p.trim().to_ascii_uppercase()).collect();
    let (key, mods) = parts.split_last()?;
    let (mut ctrl, mut shift, mut alt) = (false, false, false);
    for m in mods {
        match m.as_str() {
            "CTRL" => ctrl = true,
            "SHIFT" => shift = true,
            "ALT" => alt = true,
            _ => return None,
        }
    }
    let vk = match key.as_bytes() {
        [b] if b.is_ascii_alphanumeric() => *b as u16,
        [b'F', n @ ..] => match std::str::from_utf8(n).ok()?.parse::<u16>().ok()? {
            n @ 1..=24 => VK_F1.0 + n - 1,
            _ => return None,
        },
        _ => return None,
    };
    Some((vk, ctrl, shift, alt))
}

// Why a key can't be a user's (None: it can): asked with the context where the most keys are Grids' own (the list,
// tabs on, 16 panes), so Ctrl+5, Alt+3 or Ctrl+E are never taken over in some other one.
pub(crate) fn user_key_skip(vk: u16, ctrl: bool, shift: bool, alt: bool) -> Option<KeySkip> {
    let k = VIRTUAL_KEY(vk);
    if !ctrl && !alt && !(VK_F1.0..=VK_F24.0).contains(&vk) {
        return Some(KeySkip::Plain);
    }
    if ctrl && alt && types_char(k) {
        return Some(KeySkip::AltGr);
    }
    // never key()'s to route: F10 / Shift+F10 (the view menu, the context menu) and Alt+F4 (close)
    if (k == VK_F10 && !ctrl && !alt) || (k == VK_F4 && alt) {
        return Some(KeySkip::Taken);
    }
    // Ctrl+Shift+1 … 9 (View, ViewAll), Ctrl+J, Ctrl+Shift+G, Ctrl+Shift+K and Ctrl+F8 could be a user's before Grids had them: a user's still comes
    // first (key())
    (!matches!(list_route(k, ctrl, shift, alt, true), KeyRoute::Shell | KeyRoute::View(_) | KeyRoute::ViewAll | KeyRoute::Arrived | KeyRoute::SubFolder | KeyRoute::Columns | KeyRoute::GroupBy)).then_some(KeySkip::Taken)
}

// The file's keys, and the lines left out as (line number, the key or line, why). A UTF-8 BOM, blank lines and
// '#' lines are passed over; of a key given twice the first line counts.
pub(crate) fn parse_user_keys(text: &str) -> (Vec<UserKey>, Vec<(usize, String, KeySkip)>) {
    let (mut keys, mut skipped): (Vec<UserKey>, Vec<_>) = (Vec::new(), Vec::new());
    for (n, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (k, what) = line.split_once('=').map_or((line, ""), |(k, w)| (k.trim(), w.trim()));
        let Some((vk, ctrl, shift, alt)) = user_key_cap(k).filter(|_| !what.is_empty()) else {
            skipped.push((n + 1, k.chars().take(30).collect(), KeySkip::Bad));
            continue;
        };
        let name = if (VK_F1.0..=VK_F24.0).contains(&vk) { format!("F{}", vk - VK_F1.0 + 1) } else { (vk as u8 as char).to_string() };
        let cap = [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+")].iter().filter(|m| m.0).map(|m| m.1).collect::<String>() + &name;
        let twice = keys.iter().any(|u| (u.vk, u.ctrl, u.shift, u.alt) == (vk, ctrl, shift, alt));
        let bad_dst = send_action(what).is_some_and(|(_, dst)| !send_dst_ok(dst));
        let bad_item = own_action(what) == Some(None);
        match user_key_skip(vk, ctrl, shift, alt).or(twice.then_some(KeySkip::Twice)).or(bad_dst.then_some(KeySkip::Dest)).or(bad_item.then_some(KeySkip::Item)) {
            Some(why) => skipped.push((n + 1, cap, why)),
            None => keys.push(UserKey { vk, ctrl, shift, alt, cap, what: what.to_string() }),
        }
    }
    (keys, skipped)
}

// The status line once the file is read: how many keys apply, and the first line left out with why.
pub(crate) fn user_keys_note(n: usize, skipped: &[(usize, String, KeySkip)], ko: bool) -> String {
    let mut t = if ko { format!("사용자 단축키 {n}개 적용") } else { format!("{n} user shortcut{} applied", if n == 1 { "" } else { "s" }) };
    if let Some((line, key, why)) = skipped.first() {
        let why = match (why, ko) {
            (KeySkip::Bad, false) => "not a 'key = action' line, skipped",
            (KeySkip::Plain, false) => "needs Ctrl or Alt (or an F key), skipped",
            (KeySkip::AltGr, false) => "Ctrl+Alt with a letter or digit types a character (AltGr), so it can't be used",
            (KeySkip::Taken, false) => "a key Grids already uses, skipped",
            (KeySkip::Twice, false) => "already on a line above, skipped",
            (KeySkip::Dest, false) => "the folder to send to must be a full path such as D:\\Sorted (no / or ..), skipped",
            (KeySkip::Item, false) => "no such letter in the ⇄ menu or name in the View menu, skipped",
            (KeySkip::Bad, true) => "'키 = 할 일' 줄이 아니라 건너뜀",
            (KeySkip::Plain, true) => "Ctrl·Alt가 없고 F 키도 아니라 건너뜀",
            (KeySkip::AltGr, true) => "Ctrl+Alt+글자·숫자는 AltGr 글자 입력이라 쓸 수 없음",
            (KeySkip::Taken, true) => "Grids가 이미 쓰는 키라 건너뜀",
            (KeySkip::Twice, true) => "위 줄에 이미 있는 키라 건너뜀",
            (KeySkip::Dest, true) => "보낼 폴더는 D:\\정리함처럼 전체 경로로(/나 .. 없이) 적어야 해서 건너뜀",
            (KeySkip::Item, true) => "⇄ 메뉴에 없는 글자이거나 보기 메뉴에 없는 이름이라 건너뜀",
        };
        t += &if ko { format!(" · {key}: {why}({line}번째 줄)") } else { format!(" · {key}: {why} (line {line})") };
        if skipped.len() > 1 {
            let m = skipped.len() - 1;
            t += &if ko { format!(" · 그 밖에 {m}줄 건너뜀") } else { format!(" · {m} more line{} skipped", if m == 1 { "" } else { "s" }) };
        }
    }
    t
}

// What a new grids-keys.txt says (made by Ctrl+E in the shortcut list, never over a file that is there).
const USER_KEYS_TEMPLATE: &str = "\u{feff}# Grids: your own shortcuts / 내 단축키\r\n\
# One per line: key = what to do, as you would type it in the address bar (Ctrl+L).\r\n\
# 한 줄에 하나씩: 키 = 할 일. 할 일은 주소창(Ctrl+L)에 치는 그대로 씁니다.\r\n\
#   a folder / 폴더: D:\\Projects   a relative one / 상대 경로: ..\\..\r\n\
#   a file to open / 열 파일: D:\\Notes\\todo.txt   a command run in the pane's folder / 패널 폴더에서 실행할 명령: wt, cmd, code .\r\n\
#   a word without \\ or : goes to the recent or favourite folder with it in its name / \\나 : 없는 낱말은 그 이름이 든 최근·즐겨찾기 폴더로 갑니다\r\n\
# Only in this file: copy > folder, move > folder send the items selected in the file list there (a full path, no menu).\r\n\
# 이 파일에서만 쓰는 형식: copy > 폴더, move > 폴더는 파일 목록에서 고른 항목을 그 폴더로 바로 복사·이동합니다(전체 경로로).\r\n\
# Also only here: menu > letter runs the ⇄ menu's item with that underlined letter, view > name a View menu item by its name there.\r\n\
# 역시 이 파일에서만: menu > 글자는 ⇄ 메뉴에서 밑줄 친 그 글자의 기능을, view > 이름은 보기 메뉴에 보이는 그 이름의 항목을 바로 실행합니다.\r\n\
# Keys: Ctrl / Alt / Shift + a letter, a digit or F1-F24, with Ctrl or Alt (an F key alone too).\r\n\
# 키: Ctrl / Alt / Shift + 글자, 숫자, F1~F24. Ctrl이나 Alt가 있어야 합니다(F 키는 혼자도 됨).\r\n\
# Grids' own keys are skipped and the status line says why; Ctrl+Alt+letter types a character (AltGr), so it can't be used.\r\n\
# Grids가 쓰는 키는 건너뛰고 상태줄이 이유를 알립니다. Ctrl+Alt+글자는 AltGr 글자 입력이라 쓸 수 없습니다.\r\n\
# Careful: a key Explorer's list uses (Ctrl+C, Ctrl+Z, F2 …) does this instead there.\r\n\
# 주의: 탐색기 목록이 쓰는 키(Ctrl+C, Ctrl+Z, F2 …)를 적으면 목록에서 그 대신 이 일을 합니다.\r\n\
# They work in the file list and the folder tree; saved, they apply when you come back to Grids.\r\n\
# 파일 목록과 폴더 트리에서 동작하고, 저장한 뒤 Grids로 돌아오면 바로 적용됩니다.\r\n\
#\r\n\
# Ctrl+Shift+F12 = D:\\Projects\r\n\
# Alt+F12 = wt\r\n\
# Ctrl+F9 = ..\\..\r\n\
# Ctrl+F11 = copy > D:\\Backup\r\n\
# Ctrl+F12 = move > D:\\Sorted\r\n\
# Ctrl+Shift+F9 = menu > F\r\n\
# Alt+F11 = view > Dim background panes\r\n\
# Ctrl+Shift+F11 = view > 촘촘한 간격\r\n";

thread_local! {
    static USER_KEYS: RefCell<Vec<UserKey>> = const { RefCell::new(Vec::new()) };
    // looked at again when Grids comes to the front: only once the file was there at start or opened from the list
    static USER_KEYS_WATCH: Cell<bool> = const { Cell::new(false) };
    static USER_KEYS_AT: Cell<Option<std::time::SystemTime>> = const { Cell::new(None) };
}

pub(crate) fn user_keys_path() -> PathBuf {
    ini_path().with_file_name(USER_KEYS_FILE)
}

// The action of the user's key pressed, if it is one.
pub(crate) fn user_key(vk: VIRTUAL_KEY, ctrl: bool, shift: bool, alt: bool) -> Option<UserKey> {
    USER_KEYS.with_borrow(|v| v.iter().find(|u| (u.vk, u.ctrl, u.shift, u.alt) == (vk.0, ctrl, shift, alt)).cloned())
}

// The user's keys, for the shortcut list.
pub(crate) fn user_keys() -> Vec<UserKey> {
    USER_KEYS.with_borrow(|v| v.clone())
}

// At start (again false: no file, nothing more is ever looked at) and when Grids comes to the front (again true:
// read only if it changed, then the count said). Lines left out are said with a beep either way.
pub(crate) unsafe fn user_keys_load(again: bool) {
    if again && !USER_KEYS_WATCH.get() {
        return;
    }
    let path = user_keys_path();
    let at = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    if (again && at == USER_KEYS_AT.get()) || (!again && at.is_none()) {
        return;
    }
    USER_KEYS_WATCH.set(true);
    USER_KEYS_AT.set(at);
    let text = std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let (keys, skipped) = parse_user_keys(&text);
    let n = keys.len();
    USER_KEYS.set(keys);
    let note = user_keys_note(n, &skipped, KO.load(Ordering::Relaxed));
    if !skipped.is_empty() {
        warn(note);
    } else if again {
        set_note(note);
    }
}

// Ctrl+E in the shortcut list: grids-keys.txt in its editor, made first from USER_KEYS_TEMPLATE when it isn't there.
pub(crate) unsafe fn edit_user_keys() {
    use std::io::Write;
    let path = user_keys_path();
    let made = std::fs::OpenOptions::new().write(true).create_new(true).open(&path);
    match made {
        Ok(mut f) => {
            if let Err(e) = f.write_all(USER_KEYS_TEMPLATE.as_bytes()) {
                return warn(user_keys_cant(&e.to_string()));
            }
            drop(f);
            // a file deleted since it was read: its old keys go with it
            USER_KEYS.set(Vec::new());
            // the bare template is no change to say when Grids comes back
            USER_KEYS_AT.set(std::fs::metadata(&path).and_then(|m| m.modified()).ok());
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        // a read-only folder (Program Files …)
        Err(e) => return warn(user_keys_cant(&e.to_string())),
    }
    USER_KEYS_WATCH.set(true);
    edit_path(path.to_string_lossy().into_owned());
}

fn user_keys_cant(why: &str) -> String {
    if KO.load(Ordering::Relaxed) { format!("grids.exe 폴더에 {USER_KEYS_FILE}를 만들 수 없음: {why}") } else { format!("Can't make {USER_KEYS_FILE} in grids.exe's folder: {why}") }
}

// Where a key goes (Grids' own action, a box's, or the shell view's), as key() then does it. The arms' order is the
// behaviour: Ctrl+Shift+F before Ctrl+F, the filter's Alt+↓ before the list's, F5 before Ctrl+F5 ... (key_routes test).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum KeyRoute {
    Typing,
    Peek,
    CyclePane(i32),
    NewTab,
    CloseTab,
    ReopenTab,
    DupTab,
    StepTab(i32),
    MoveTab(i32),
    NthTab(usize),
    SendTab(usize),
    Pane(usize),
    LastPane,
    MovePane(i32, i32),
    Swap(i32, i32),
    Nudge(i32, i32),
    Size,
    OpenWith,
    Split(bool),
    ClosePane,
    Back,
    Forward,
    Up,
    Sibling(i32),
    FocusAddr,
    Everything,
    FocusFilter,
    Hidden,
    Save,
    Load,
    Switch,
    Grep,
    Favs,
    FavToggle,
    Keys,
    Zoom,
    Tree,
    Gather,
    Rename,
    Help,
    WhatsThis,
    AddrGo(bool),
    AddrTab,
    AddrRunSel,
    AddrComplete(bool),
    AddrHist(bool),
    FilterApply,
    FilterDown,
    FilterHist,
    FilterSearch,
    FilterAll,
    AddrCancel,
    FilterClear,
    FocusRing,
    KindMenu,
    GoMenu,
    UpMenu,
    SubFolder,
    DriveMenu,
    Refresh,
    NoteLog,
    FullScreen,
    BoxKey,
    OpenTabs(bool),
    Mark,
    NextSel(i32),
    Edge(i32, bool),
    Sort(usize),
    View(usize),
    CopyPaths,
    Edit,
    Usage,
    MoveMenu,
    FitMenu,
    Match(bool),
    SameExt(bool),
    SamePair,
    Invert,
    QuickFind,
    Hints,
    RestoreSel,
    OnlySel,
    FastDelete,
    Diff,
    Lock,
    Glance,
    RenameCycle,
    RenameStep(bool),
    Recent,
    NewFolder,
    NewText,
    Group,
    Ungroup,
    Stamp,
    Unpack,
    Pack,
    Paste,
    PasteGo,
    LinkTarget,
    Arrived,
    Columns,
    GroupBy,
    ViewAll,
    TcSend(bool), // tc_route's only, as the next: to the other pane, true: move
    TcDelete,
    Shell,
}

// The start tip (START_TIPS) a route's key is named in, if any: using that key marks the tip as not needed.
pub(crate) fn start_tip_of(r: KeyRoute) -> Option<usize> {
    use KeyRoute::*;
    let key = match r {
        Grep => "Alt+F7",
        QuickFind => "/",
        Switch => "Ctrl+P",
        GoMenu => "Ctrl+G",
        Sibling(_) => "Alt+PgDn",
        PasteGo => "Ctrl+Shift+V",
        Diff => "Shift+F2",
        LastPane => "Ctrl+`",
        ReopenTab => "Ctrl+Shift+T",
        Edit => "Ctrl+E",
        Stamp => "Shift+F5",
        NoteLog => "Ctrl+Shift+I",
        FitMenu => "Ctrl+.",
        _ => return None,
    };
    START_TIPS.iter().position(|t| t.0 == key)
}

// What key_route looks at besides the key: the focus in the address bar / filter, tabs on, the pane count, the last
// typed key's age; and, asked only by the arms that need it, whether the focus is in the file list / the main window /
// a pane's rename box.
pub(crate) struct KeyCtx<'a> {
    pub(crate) addr: bool,
    pub(crate) filt: bool,
    pub(crate) tabs: bool,
    pub(crate) panes: usize,
    pub(crate) typed_ago: Option<Duration>,
    pub(crate) slash: bool, // VK_OEM_2 types '/' on the keyboard layout in use
    pub(crate) list: &'a dyn Fn() -> bool,
    pub(crate) in_main: &'a dyn Fn() -> bool,
    pub(crate) renaming: &'a dyn Fn() -> bool,
}

pub(crate) fn key_route(vk: VIRTUAL_KEY, ctrl: bool, shift: bool, alt: bool, c: &KeyCtx) -> KeyRoute {
    use KeyRoute::*;
    let (addr, filt, tabs, list) = (c.addr, c.filt, c.tabs, c.list);
    let dir = |k: VIRTUAL_KEY| match k {
        VK_LEFT => (-1, 0),
        VK_RIGHT => (1, 0),
        VK_UP => (0, -1),
        _ => (0, 1),
    };
    let step = |k: VIRTUAL_KEY| if k == VK_NEXT { 1 } else { -1 };
    match vk {
        // AltGr comes as Ctrl+Alt: a character (ł, ś, ß, [ ...), never a shortcut. Typing in the boxes, the view's otherwise.
        _ if ctrl && key_types(vk, ctrl, alt) => Typing,
        // Space: preview, as in Finder (F3 too); the preview's own Space closes it
        VK_SPACE if !ctrl && !shift && !alt && list() && space_peeks(c.typed_ago) => Peek,
        VK_TAB if ctrl => CyclePane(if shift { -1 } else { 1 }),
        VK_T if ctrl && !shift && !alt && tabs => NewTab,
        // Ctrl+Shift+T: the tab or pane closed last back (a browser's), with tabs off a pane; held, it reopens one
        VK_T if ctrl && shift && !alt => ReopenTab,
        VK_W if ctrl && !shift && !alt && tabs => CloseTab,
        VK_K if ctrl && !shift && !alt && tabs => DupTab,
        k @ (VK_NEXT | VK_PRIOR) if ctrl && !shift && !alt && tabs => StepTab(step(k)),
        k @ (VK_NEXT | VK_PRIOR) if ctrl && shift && !alt && tabs => MoveTab(step(k)),
        // Alt+1 … Alt+9: the nth tab, 9 the last (as a browser's Ctrl+1 … 9; Ctrl+digits are the panes). Number pad keys stay out.
        k if alt && !ctrl && !shift && tabs && (VK_1.0..=VK_9.0).contains(&k.0) => NthTab((k.0 - VK_1.0 + 1) as usize),
        // Alt+Shift+1 … 9: the current tab to that pane (Ctrl+digits are the panes, Alt+Shift the pane splits); from the boxes too
        k if alt && shift && !ctrl && tabs && (VK_1.0..=VK_9.0).contains(&k.0) && ((k.0 - VK_1.0) as usize) < c.panes => SendTab((k.0 - VK_1.0) as usize),
        k if ctrl && !shift && !alt && (VK_1.0..=VK_9.0).contains(&k.0) && ((k.0 - VK_1.0) as usize) < c.panes => Pane((k.0 - VK_1.0) as usize),
        // Ctrl+`: back to the pane used before (key() reads the key left of 1 as `); from the boxes too
        VK_OEM_3 if ctrl && !shift && !alt => LastPane,
        k @ (VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) if alt && shift && !ctrl => MovePane(dir(k).0, dir(k).1),
        k @ (VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) if alt && shift && ctrl => Swap(dir(k).0, dir(k).1),
        k @ (VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) if alt && ctrl && !shift => Nudge(dir(k).0, dir(k).1),
        VK_LEFT if alt => Back,
        VK_RIGHT if alt => Forward,
        VK_UP if alt => Up,
        // the next / previous folder in the same parent; held, it steps once (not into the boxes' own PgDn)
        k @ (VK_NEXT | VK_PRIOR) if alt && !ctrl && !shift && !(addr || filt) => Sibling(step(k)),
        VK_L if ctrl => FocusAddr,
        VK_D if alt => FocusAddr,
        VK_F4 if !alt => FocusAddr,
        VK_F if ctrl && shift && !alt => Everything,
        VK_F if ctrl => FocusFilter,
        VK_H if ctrl => Hidden,
        VK_S if ctrl => Save,
        // Ctrl+O: the saved sessions, picked from the keys (held, it opens once)
        VK_O if ctrl && !shift && !alt => Load,
        // Ctrl+P: go to an open pane or tab by part of its folder's name, from the boxes too (held, it opens once)
        VK_P if ctrl && !shift && !alt => Switch,
        // Alt+F7: find text in the files of this folder and its subfolders (Total Commander's), from the boxes too
        VK_F7 if alt && !ctrl && !shift => Grep,
        VK_B if ctrl && !shift && !alt => Favs,
        // Ctrl+Shift+B: the active pane's ☆+ from the keys (a browser's "bookmark this page"); held, it toggles once
        VK_B if ctrl && shift && !alt => FavToggle,
        // auto-repeat (bit 30) is swallowed: holding Ctrl+/ toggles once
        VK_OEM_2 if ctrl && !shift && !alt => Keys,
        VK_M if ctrl && shift && !alt => Zoom,
        VK_E if ctrl && shift && !alt => Tree,
        // Ctrl+Shift+Y: two panes navigate together, or stop (Directory Opus' Navigation Lock); from the boxes too
        VK_Y if ctrl && shift && !alt => Lock,
        VK_O if ctrl && shift && !alt => Gather,
        VK_R if ctrl && shift && !alt => Rename,
        // Alt+F1: the top toolbar's drives and places, one letter away (Total Commander's drive list), from anywhere
        VK_F1 if alt && !ctrl && !shift => DriveMenu,
        // Shift+F1: click a place to have it explained (Office's, Windows' "What's this?"); never from a popup of its own
        VK_F1 if shift && !ctrl && !alt && (c.in_main)() => WhatsThis,
        VK_F1 => Help,
        // Alt+Enter: a folder in a new tab, gone to (a browser's address bar), with tabs on (off: as typed)
        VK_RETURN if addr && alt && !ctrl && !shift && tabs => AddrTab,
        // Ctrl+Enter: the typed command run on the files selected in the list (Total Commander's command line)
        VK_RETURN if addr && ctrl && !shift && !alt => AddrRunSel,
        // Ctrl+Shift+Enter: as administrator (Win+R's); any other Enter as typed
        VK_RETURN if addr => AddrGo(ctrl && shift && !alt),
        // Shift+Enter: what is typed, searched by Windows in this folder and its subfolders (Explorer's search box)
        VK_RETURN if filt && shift && !ctrl && !alt => FilterSearch,
        // Ctrl+Enter: what is typed, in every pane's filter (Excel's Ctrl+Enter fills every selected cell)
        VK_RETURN if filt && ctrl && !shift && !alt => FilterAll,
        VK_RETURN if filt => FilterApply,
        VK_ESCAPE if addr => AddrCancel,
        VK_ESCAPE if filt => FilterClear,
        VK_F6 if !ctrl && !alt && (c.in_main)() => FocusRing,
        VK_DOWN if alt && !ctrl && !shift && filt => KindMenu, // a combo box's Alt+↓
        // Ctrl+G: Windows' own folders, from the list, the address bar, the filter or the tree; held, it opens once
        VK_G if ctrl && !shift && !alt => GoMenu,
        // Ctrl+Shift+G: a folder any number of levels down by part of its name, from the same places
        VK_G if ctrl && shift && !alt => SubFolder,
        // Ctrl+\: the folders above, one digit away (Total Commander's Ctrl+\ goes to the root), from the same places
        VK_OEM_5 if ctrl && !shift && !alt => UpMenu,
        // the view leaves F5 to its frame, as Explorer's does: reload the active pane from anywhere in the window
        VK_F5 if !ctrl && !alt && !shift => Refresh,
        // F11: Grids fills its monitor (Explorer's, a browser's), from the list, the boxes, the tree, the toolbar or
        // the window itself; never from a popup or dialog of its own
        VK_F11 if !ctrl && !shift && !alt && (c.in_main)() => FullScreen,
        // Alt+Shift+- / Alt+Shift+=: split the active pane down / right, Ctrl+Shift+W: close it (Windows Terminal's);
        // from the boxes too, tabs on or off (Ctrl+W alone stays the tab's)
        k @ (VK_OEM_MINUS | VK_OEM_PLUS) if alt && shift && !ctrl => Split(k == VK_OEM_PLUS),
        VK_W if ctrl && shift && !alt => ClosePane,
        // Ctrl+Shift+I: the status line's recent notes, from the list, the boxes and a rename box (held, it opens once)
        VK_I if ctrl && shift && !alt => NoteLog,
        // Tab / Shift+Tab in the address bar: fill in the folder or file name being typed, again the next / previous
        // match (cmd.exe's, PowerShell's); the filter's Tab stays its own
        VK_TAB if addr && !ctrl && !alt => AddrComplete(shift),
        // ↑ / ↓ in the address bar: the commands run before (a shell's); addr_hist leaves the keys to an open
        // autocomplete list
        k @ (VK_UP | VK_DOWN) if addr && !ctrl && !shift && !alt => AddrHist(k == VK_UP),
        // ↓ in the filter: to the first item it matches (Everything's, VS Code's find box); ↑: the filters used before
        VK_DOWN if filt && !ctrl && !shift && !alt => FilterDown,
        VK_UP if filt && !ctrl && !shift && !alt => FilterHist,
        _ if addr || filt => BoxKey,
        // Ctrl+Q: quick view, the focused folder shown in another pane (Total Commander's); the list's only. AltGr+Q
        // (Ctrl+Alt) stays a character
        VK_Q if ctrl && !shift && !alt && list() => Glance,
        // Ctrl+Enter: the chosen folders as tabs behind this one, Ctrl+Shift+Enter: the focused folder in a new tab,
        // gone to (a browser's Ctrl+click / Ctrl+Shift+click). Files, no folder or tabs off: the view's own Enter.
        VK_RETURN if ctrl && !alt && tabs && list() => OpenTabs(shift),
        // Ctrl+Alt+Enter: this pane wide, all even, the sizes before (VS Code's Toggle Editor Group Sizes)
        VK_RETURN if ctrl && alt && !shift && list() => Size,
        // Alt+Shift+Enter: which app opens the chosen files (Finder's and Explorer's Open with); plain Enter is the default app
        VK_RETURN if alt && shift && !ctrl && list() => OpenWith,
        // Insert: flip the focused item's selection and step down, as in Total Commander; held, it auto-repeats
        // (Ctrl+Insert / Shift+Insert stay Explorer's copy / paste)
        VK_INSERT if !ctrl && !shift && !alt && list() => Mark,
        // F8 / Shift+F8: the focus on to the next / previous selected item, the selection kept (VS Code's next / previous
        // problem); held, it auto-repeats. Alt+F8 stays the view's.
        VK_F8 if !ctrl && !alt && list() => NextSel(if shift { -1 } else { 1 }),
        // Ctrl+F8: the list under group titles, by type, date … (in the row of the sort keys, Ctrl+F3 / F5 / F6)
        VK_F8 if ctrl && !shift && !alt && list() => GroupBy,
        // Alt+End / Alt+Home: on to where the sorted value changes (the next date, first letter …; Excel's Ctrl+arrows),
        // with Shift the items up to there selected too; held, it auto-repeats
        k @ (VK_HOME | VK_END) if alt && !ctrl && list() => Edge(if k == VK_END { 1 } else { -1 }, shift),
        // sort the list by name / date modified / size; again: the other way round (F4 stays the address bar's)
        k @ (VK_F3 | VK_F5 | VK_F6) if ctrl && !shift && !alt && list() => Sort(match k {
            VK_F3 => 0,
            VK_F5 => 1,
            _ => 2,
        }),
        // Ctrl+Shift+1 … 8: the list as large icons … details … content, Explorer's own numbers (VIEW_KEYS); the number
        // pad stays out
        k if ctrl && shift && !alt && (VK_1.0..=VK_8.0).contains(&k.0) && list() => View((k.0 - VK_1.0) as usize),
        // Ctrl+Shift+9: every other pane's view, columns and sort as this one's; again: back
        VK_9 if ctrl && shift && !alt && list() => ViewAll,
        VK_C if ctrl && shift && !alt && list() => CopyPaths,
        // Ctrl+E: the chosen files in an editor, never run (Total Commander's F4, which is the address bar's here);
        // a pane has no Explorer search box for it to reach. Ctrl+Shift+E stays the tree's (above).
        VK_E if ctrl && !shift && !alt && list() => Edit,
        VK_U if ctrl && shift && !alt && list() => Usage,
        // Ctrl+M: the ⇄ menu, opened when M is let go
        VK_M if ctrl && !shift && !alt && list() => MoveMenu,
        // Ctrl+.: only its items that fit the selection (VS Code's Quick Fix); the boxes keep typing
        VK_OEM_PERIOD if ctrl && !shift && !alt && list() => FitMenu,
        // Alt+Num+ / Alt+Num−: the focused item's extension (or every folder) into / out of the selection, as in Total
        // Commander; only in the list (a box's Alt+Num+ stays its own: hex input). Ctrl+Alt+Num+ is AltGr's, above.
        k @ (VK_ADD | VK_SUBTRACT) if alt && !ctrl && !shift && list() => SameExt(k == VK_SUBTRACT),
        // Alt+Num*: the selected files' pairs (same name, another extension) join the selection
        VK_MULTIPLY if alt && !ctrl && !shift && list() => SamePair,
        // (Ctrl+Num+ stays Explorer's column fit)
        k @ (VK_ADD | VK_SUBTRACT | VK_MULTIPLY) if !ctrl && !alt && list() => match k {
            VK_MULTIPLY => Invert,
            _ => Match(k == VK_SUBTRACT),
        },
        // Num/: the selection lost last in this folder back, as in Total Commander (Ctrl+Num/ stays the view's)
        VK_DIVIDE if !ctrl && !alt && list() => RestoreSel,
        // Ctrl+Shift+X: only the selected items stay in the list; again: all of them (Ctrl+X stays the view's cut)
        VK_X if ctrl && shift && !alt && list() => OnlySel,
        // Ctrl+Shift+Del: the selection deleted for good without Explorer's engine; again: stop (Del and Shift+Del
        // stay the view's)
        VK_DELETE if ctrl && shift && !alt && list() => FastDelete,
        // '/': go to an item by any part of its name, the list as it is (Firefox's and vim's find; no file name has a '/',
        // so Explorer's type-to-find never wanted it)
        VK_OEM_2 if !ctrl && !shift && !alt && c.slash && list() => QuickFind,
        // Ctrl+;: a letter or two on every file in view, in every pane, typed to go to it (Vimium's f, Vim's EasyMotion)
        VK_OEM_1 if ctrl && !shift && !alt && list() => Hints,
        // Shift+F2: select the files that differ from another pane's (Total Commander's Compare Directories); only
        // in the list, so a rename box's Shift+F2 stays its own
        VK_F2 if shift && !ctrl && !alt && list() => Diff,
        // F2 again while renaming in the list: the selection steps name → whole name → extension (Directory Opus,
        // XYplorer); Explorer does nothing with it there
        VK_F2 if !ctrl && !shift && !alt && (c.renaming)() => RenameCycle,
        // Ctrl+↑ / Ctrl+↓ there: the number or date at the caret one up / down (Vim's Ctrl+A / Ctrl+X)
        k @ (VK_UP | VK_DOWN) if ctrl && !shift && !alt && (c.renaming)() => RenameStep(k == VK_UP),
        VK_A if ctrl && shift && !alt && list() => Match(false),
        VK_DOWN if alt && !ctrl && !shift => Recent,
        VK_F3 if !ctrl && !shift && !alt && list() => Peek,
        VK_F7 if !ctrl && !shift && !alt && list() => NewFolder,
        VK_F7 if !ctrl && shift && !alt && list() => NewText,
        VK_F7 if ctrl && !shift && !alt && list() => Group,
        // Ctrl+Shift+F7: Ctrl+F7's way back, the selected folders' contents out here (Directory Opus' Flatten)
        VK_F7 if ctrl && shift && !alt && list() => Ungroup,
        // Shift+F5: dated copies next to the selected items (Total Commander's copy-in-place); plain F5 is Refresh above
        VK_F5 if !ctrl && shift && !alt && list() => Stamp,
        // Alt+F9: the selected archives unpacked into folders named after them (Total Commander's)
        VK_F9 if alt && !ctrl && !shift && list() => Unpack,
        // Alt+F5: the selection into one ZIP here (Total Commander's Pack)
        VK_F5 if alt && !ctrl && !shift && list() => Pack,
        VK_V if ctrl && !shift && !alt && list() => Paste,
        // Ctrl+Shift+V: go to the path on the clipboard, from the list only (an edit box's Ctrl+Shift+V stays a paste)
        VK_V if ctrl && shift && !alt && list() => PasteGo,
        // Ctrl+Shift+J: a shortcut's (or link's) original shown selected in its folder (Explorer's "Open file location"),
        // or a search result in its own folder
        VK_J if ctrl && shift && !alt && list() => LinkTarget,
        // Ctrl+J: to what the last copy or move brought (a browser's downloads)
        VK_J if ctrl && !shift && !alt && list() => Arrived,
        // Ctrl+Shift+K: which columns the list shows; Ctrl+K stays the tab's
        VK_K if ctrl && shift && !alt && list() => Columns,
        _ => Shell,
    }
}

// View > Total Commander keys (`on`; off for a key run from the shortcut list): where a few keys go instead while the
// file list has the focus, never the boxes, the tree or a rename box. Ctrl+R stands in for F5's Refresh unless it is
// the user's `own`. Every other key, and these with other modifiers, stay as key_route sent them.
pub(crate) fn tc_route(route: KeyRoute, on: bool, vk: VIRTUAL_KEY, mods: [bool; 3], list: &dyn Fn() -> bool, own: &dyn Fn() -> bool) -> KeyRoute {
    let [ctrl, shift, alt] = mods;
    if !on || shift || alt || ctrl != (vk == VK_R) {
        return route;
    }
    let to = match vk {
        VK_F4 => KeyRoute::Edit,
        VK_F5 => KeyRoute::TcSend(false),
        VK_F6 => KeyRoute::TcSend(true),
        VK_F8 => KeyRoute::TcDelete,
        VK_TAB => KeyRoute::CyclePane(1),
        VK_R if !own() => KeyRoute::Refresh,
        _ => return route,
    };
    if list() { to } else { route }
}

// A status line that says to check a selection with F8: with the Total Commander keys `on` F8 would delete it, and
// Shift+F8 still steps through it.
pub(crate) fn tc_step(note: String, on: bool) -> String {
    if on { note.replace("F8", "Shift+F8") } else { note }
}

// F6 ring: 0 file list, 1 address bar, 2 filter, 3 folder tree (skipped without one), 4 top toolbar.
pub(crate) fn focus_ring(pos: usize, back: bool, tree: bool) -> usize {
    let ring: &[usize] = if tree { &[0, 1, 2, 3, 4] } else { &[0, 1, 2, 4] };
    let n = ring.len();
    // a place not in the ring (the tree's, with the tree gone) counts as the one before it
    let k = ring.iter().rposition(|&p| p <= pos).unwrap_or(0);
    ring[(k + if back { n - 1 } else { 1 }) % n]
}

// Keys Grids handles itself (Ctrl+Tab, F6, ...) only sync the tree; tree keys (arrows, typing) still navigate.
// A key anywhere else drops a mark left over from a tree click that changed nothing (expanding, re-clicking).
pub(crate) fn tree_input_after(_prev: bool, in_tree: bool, used: bool) -> bool {
    !used && in_tree
}

// A left click in the tree marks the next selection change as the user's; a click anywhere else
// (another pane, ...) clears it, so the tree sync that click triggers doesn't navigate that pane again.
pub(crate) fn tree_input_click(prev: bool, in_tree: bool, left: bool) -> bool {
    if in_tree { prev || left } else { false }
}

// Alt pressed and let go with nothing else in between, or F10, with neither Ctrl, Shift nor Win held (nor Alt,
// for F10): the view menu opens when that key is let go, as a hidden menu bar does in Chrome or Notepad. Any
// other key, down or up, disarms it (Alt+←, Alt+1, Alt+Shift, AltGr's Ctrl ...); so do mouse buttons and the
// wheel (pre_translate) and activation (Alt+Tab, main_proc). `mods`: Ctrl, Shift, Alt, Win as held with this
// key. Gives the key now armed and whether this release opens the menu.
pub(crate) fn menu_key_step(armed: Option<u16>, down: bool, vk: u16, repeat: bool, [ctrl, shift, alt, win]: [bool; 4]) -> (Option<u16>, bool) {
    let menu_key = vk == VK_MENU.0 || vk == VK_F10.0;
    match down {
        true if menu_key && repeat => (armed.filter(|&k| k == vk), false),
        true if menu_key => ((!ctrl && !shift && !win && (vk == VK_MENU.0 || !alt)).then_some(vk), false),
        true => (None, false),
        false => (None, armed == Some(vk)),
    }
}

// ---------- Ctrl held alone: each visible button's shortcut as a keycap ----------
// Office's KeyTips and macOS CheatSheet: the keys of what is on screen, without hunting tooltips or the Ctrl+/ list.

pub(crate) const TIMER_CTRL_HINT: usize = 1116; // on main: Ctrl held long enough, then the shown keycaps' watch
const HINT_WAIT_MS: u32 = 800;
const HINT_WATCH_MS: u32 = 100;

thread_local! {
    // 0 nothing, 1 Ctrl down and waiting (HINT_WAIT_MS), 2 keycaps shown
    pub(crate) static CTRL_HINT: Cell<u8> = const { Cell::new(0) };
    static HINT_AT: Cell<POINT> = const { Cell::new(POINT { x: 0, y: 0 }) }; // the pointer when Ctrl went down
    static HINT_WND: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
}

/// Ctrl pressed with neither Shift, Alt nor Win arms the keycaps (a fresh press starts the wait); its own repeats
/// keep them armed; any other key, down or up, disarms them (AltGr's Alt, Ctrl+C ...), as menu_key_step does.
/// Mouse buttons, the wheel and deactivation disarm them too (pre_translate, main_proc). Gives (armed, start).
pub(crate) fn ctrl_hint_step(armed: bool, down: bool, vk: u16, repeat: bool, [_, shift, alt, win]: [bool; 4]) -> (bool, bool) {
    let ctrl = [VK_CONTROL.0, VK_LCONTROL.0, VK_RCONTROL.0].contains(&vk);
    match down {
        true if ctrl && repeat => (armed, false),
        true if ctrl => (!shift && !alt && !win, !shift && !alt && !win),
        _ => (false, false),
    }
}

/// The key a tooltip names in brackets: the first "( … )" that starts with a key, its keys joined " / ".
/// "View (Alt or F10): …" gives "Alt / F10"; "(filled star: remove)  (Ctrl+Shift+B)" gives "Ctrl+Shift+B".
pub(crate) fn tip_key(tip: &str) -> Option<String> {
    let is_key = |w: &str| {
        ["Ctrl+", "Alt+", "Shift+", "Win+"].iter().any(|m| w.len() > m.len() && w.starts_with(m))
            || w == "Alt"
            || w.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=12).contains(&n))
    };
    tip.split('(').skip(1).find_map(|p| {
        let words: Vec<&str> = p.split(')').next()?.split([' ', ',', ';']).filter(|w| !w.is_empty()).collect();
        words.first().is_some_and(|w| is_key(w)).then(|| words.into_iter().filter(|w| is_key(w)).collect::<Vec<_>>().join(" / "))
    })
}

/// Keycaps laid out: each (control, cap width) centred under its control and kept inside `area`, `h` tall. One that
/// would touch a cap already placed (or a `taken` one) tries one row lower, else it is left out; so is one that
/// doesn't fit in `area`.
pub(crate) fn hint_rects(wants: &[(RECT, i32)], h: i32, gap: i32, area: RECT) -> Vec<Option<RECT>> {
    let mut placed: Vec<RECT> = Vec::new();
    let mut out = Vec::new();
    for &(c, w) in wants {
        let left = ((c.left + c.right - w) / 2).min(area.right - w).max(area.left);
        let at = |row: i32| {
            let top = c.bottom + gap + row * (h + gap);
            RECT { left, top, right: left + w, bottom: top + h }
        };
        let free = |r: &RECT| !placed.iter().any(|p| r.left < p.right + gap && p.left < r.right + gap && r.top < p.bottom + gap && p.top < r.bottom + gap);
        let fits = |r: &RECT| r.right <= area.right && r.top >= area.top && r.bottom <= area.bottom;
        let r = [at(0), at(1)].into_iter().find(|r| fits(r) && free(r));
        placed.extend(r);
        out.push(r);
    }
    out
}

// A colour for the overlay's see-through background that none of the caps' colours is (they are drawn opaque).
pub(crate) fn hint_key_colour(used: &[u32]) -> u32 {
    [0xFF00FF, 0x00FF01, 0x010203].into_iter().find(|k| !used.contains(k)).unwrap_or(0xFF00FF)
}

// Ctrl went down alone in the main window: the wait starts (nothing while switched off in the View menu).
unsafe fn ctrl_hint_arm(main: HWND) {
    ctrl_hint_off();
    if !app(|a| a.s.ctrl_hints) || labels_on() {
        return;
    }
    let mut at = POINT::default();
    _ = GetCursorPos(&mut at);
    HINT_AT.set(at);
    CTRL_HINT.set(1);
    SetTimer(Some(main), TIMER_CTRL_HINT, HINT_WAIT_MS, None);
}

// The keycaps gone, the wait or watch stopped. Cheap when there is nothing (called on every click and key-up).
pub(crate) unsafe fn ctrl_hint_off() {
    if CTRL_HINT.replace(0) == 0 {
        return;
    }
    _ = KillTimer(Some(app(|a| a.main)), TIMER_CTRL_HINT);
    let w = HINT_WND.get();
    if !w.is_invalid() {
        _ = ShowWindow(w, SW_HIDE);
    }
}

// Sticky Keys leaves Ctrl down after a tap: the keycaps would stay up, so they never come.
unsafe fn sticky_keys() -> bool {
    use windows::Win32::UI::Accessibility::{SKF_STICKYKEYSON, STICKYKEYS};
    let mut sk = STICKYKEYS { cbSize: size_of::<STICKYKEYS>() as u32, ..Default::default() };
    SystemParametersInfoW(SPI_GETSTICKYKEYS, sk.cbSize, Some(&mut sk as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() && (sk.dwFlags & SKF_STICKYKEYSON).0 != 0
}

// TIMER_CTRL_HINT: after the wait the keycaps show if Ctrl alone is still down, the pointer stayed put (no Ctrl+drag
// or Ctrl+click on its way), Grids itself is in front (no switcher, Everything, shortcut list, preview) and no menu,
// drag or resize runs; then the same check every HINT_WATCH_MS hides them as soon as one fails, as a Ctrl let go
// inside a menu's loop or in another app never reaches pre_translate.
pub(crate) unsafe fn ctrl_hint_tick(main: HWND) {
    let down = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
    let alone = down(VK_CONTROL) && ![VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN, VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2].into_iter().any(down);
    let (enabled, menu, busy) = hold_state(main);
    let front = GetForegroundWindow() == main && IsWindowVisible(main).as_bool() && !IsIconic(main).as_bool();
    let ok = alone && front && enabled && !menu && !busy && app(|a| a.s.ctrl_hints) && !sticky_keys();
    let mut at = POINT::default();
    _ = GetCursorPos(&mut at);
    let from = HINT_AT.get();
    match CTRL_HINT.get() {
        1 if ok && (at.x - from.x).abs() <= 4 && (at.y - from.y).abs() <= 4 => {
            if show_ctrl_hints(main) {
                CTRL_HINT.set(2);
                SetTimer(Some(main), TIMER_CTRL_HINT, HINT_WATCH_MS, None);
            } else {
                ctrl_hint_off();
            }
        }
        2 if ok => {}
        _ => ctrl_hint_off(),
    }
}

// The keycaps of what shows now, in main's client coordinates: (control, key, from its left edge rather than centred).
unsafe fn hint_targets(main: HWND, dpi: i32) -> Vec<(RECT, String, bool)> {
    let s = |v: i32| v * dpi / 96;
    // a visible control's rectangle in main's client area
    let place = |h: HWND| -> Option<RECT> {
        if h.is_invalid() || !IsWindowVisible(h).as_bool() {
            return None;
        }
        let mut r = RECT::default();
        _ = GetWindowRect(h, &mut r);
        let (mut a, mut b) = (POINT { x: r.left, y: r.top }, POINT { x: r.right, y: r.bottom });
        _ = ScreenToClient(main, &mut a);
        _ = ScreenToClient(main, &mut b);
        (b.x > a.x && b.y > a.y).then_some(RECT { left: a.x, top: a.y, right: b.x, bottom: b.y })
    };
    let mut out = Vec::new();
    // the toolbar, left to right (Save's tooltip is made elsewhere, with the session's name: its key is given here)
    let mut keyed: Vec<(i32, String)> = vec![(ID_TB_SAVE, "Ctrl+S".into())];
    keyed.extend(toolbar_tips().into_iter().filter_map(|(id, _, tip)| Some((id, tip_key(tip)?))));
    let mut bar: Vec<(RECT, String, bool)> = keyed.into_iter().filter_map(|(id, k)| Some((place(GetDlgItem(Some(main), id).ok()?)?, k, false))).collect();
    bar.sort_by_key(|t| t.0.left);
    out.extend(bar);
    // the folder tree, at its top left: the key of its View menu item
    if let (Some(r), Some(k)) = (place(app(|a| a.tree_hwnd)), VIEW_TOP[0].1.split('\t').nth(1)) {
        out.push((RECT { left: r.left + s(4), right: r.left + s(4), top: r.top, bottom: r.top }, k.into(), true));
    }
    // each pane's header, left to right: number (Ctrl+1 … 9), back, forward, up, address, ⇄, filter, ★
    let panes: Vec<HWND> = app(|a| a.panes.iter().take(a.s.panes()).map(|p| p.as_ref().map_or(HWND::default(), |p| p.hwnd)).collect());
    for (i, &h) in panes.iter().enumerate() {
        let Some(pr) = place(h) else { continue };
        let pg = pane_geo_of(h, dpi);
        let at = |r: RECT| RECT { left: r.left + pr.left, top: r.top + pr.top, right: r.right + pr.left, bottom: r.bottom + pr.top };
        let tip = |k: usize| tip_key(tr(PANE_TIPS[k].2 .0, PANE_TIPS[k].2 .1));
        let field = crumb_field(pg.addr, dpi);
        let wants = [
            (pg.num, (i < 9).then(|| format!("Ctrl+{}", i + 1)), false),
            (pg.btn[0], tip(0), false),
            (pg.btn[1], tip(1), false),
            (pg.btn[2], tip(2), false),
            (RECT { right: field.left, ..field }, (pg.addr.right > pg.addr.left).then(|| "Ctrl+L".into()), true),
            (pg.btn[3], tip(3), false),
            (RECT { right: pg.filt.left, ..pg.filt }, tip_key(tr(FILTER_TIP.0, FILTER_TIP.1)).filter(|_| pg.filt.right > pg.filt.left), true),
            (pg.fav, tip(4), false),
        ];
        for (r, k, left) in wants {
            if let Some(k) = k.filter(|_| left || r.right > r.left) {
                out.push((at(r), k, left));
            }
        }
    }
    out
}

// How big each text is in `font`.
pub(crate) unsafe fn cap_sizes(font: HFONT, texts: &[&str]) -> Vec<SIZE> {
    let dc = GetDC(None);
    let old = SelectObject(dc, font.into());
    let size = |t: &&str| {
        let mut sz = SIZE::default();
        _ = GetTextExtentPoint32W(dc, &t.encode_utf16().collect::<Vec<_>>(), &mut sz);
        sz
    };
    let out = texts.iter().map(size).collect();
    SelectObject(dc, old);
    ReleaseDC(None, dc);
    out
}

// Keycaps (Ctrl+;'s letters too) in `colours` (fill, edge, text) on a see-through popup over main's client area that
// takes no clicks and no focus (as the drag guide bars), made once and kept in `slot`. False: nothing to show.
pub(crate) unsafe fn paint_caps(main: HWND, slot: &'static std::thread::LocalKey<Cell<HWND>>, font: HFONT, caps: &[(RECT, &str)], colours: [u32; 3]) -> bool {
    let mut area = RECT::default();
    _ = GetClientRect(main, &mut area);
    if caps.is_empty() || area.right <= 0 || area.bottom <= 0 {
        return false;
    }
    let mut w = slot.get();
    if w.is_invalid() {
        let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let Ok(made) = CreateWindowExW(ex, w!("GridsBar"), w!(""), WS_POPUP, 0, 0, 0, 0, Some(main), None, None, None) else { return false };
        w = made;
        slot.set(made);
    }
    let screen = GetDC(None);
    let dc = CreateCompatibleDC(Some(screen));
    let bmp = CreateCompatibleBitmap(screen, area.right, area.bottom);
    let old = SelectObject(dc, bmp.into());
    let key = hint_key_colour(&colours);
    fill(dc, area, key);
    for &(r, t) in caps {
        fill(dc, r, colours[0]);
        frame(dc, r, 1, colours[1]);
        text(dc, r, t, font, colours[2], DT_CENTER);
    }
    let mut org = POINT::default();
    _ = ClientToScreen(main, &mut org);
    let size = SIZE { cx: area.right, cy: area.bottom };
    let done = UpdateLayeredWindow(w, Some(screen), Some(&org), Some(&size), Some(dc), Some(&POINT::default()), cref(key), None, ULW_COLORKEY).is_ok();
    SelectObject(dc, old);
    _ = DeleteObject(bmp.into());
    _ = DeleteDC(dc);
    ReleaseDC(None, screen);
    if done {
        _ = ShowWindow(w, SW_SHOWNA);
    }
    done
}

// The keycaps of what shows now. False: nothing to show.
unsafe fn show_ctrl_hints(main: HWND) -> bool {
    let (dpi, font) = app(|a| (a.dpi, a.small_font));
    let s = |v: i32| v * dpi / 96;
    let mut area = RECT::default();
    _ = GetClientRect(main, &mut area);
    let (pad, gap, h) = (s(5), s(2), cap_sizes(font, &["Ctrl"])[0].cy + s(4));
    let mut targets = hint_targets(main, dpi);
    // "All shortcuts: Ctrl+/" centred just above the status line, placed first so it always shows
    if let Some(st) = GetDlgItem(Some(main), ID_STATUS).ok().filter(|&h| IsWindowVisible(h).as_bool()) {
        let mut r = RECT::default();
        _ = GetWindowRect(st, &mut r);
        let mut p = POINT { x: r.left, y: r.top };
        _ = ScreenToClient(main, &mut p);
        let y = p.y - h - 2 * gap; // hint_rects puts a cap `gap` under its control
        targets.insert(0, (RECT { left: area.right / 2, right: area.right / 2, top: y, bottom: y }, tr("All shortcuts: Ctrl+/", "모든 단축키: Ctrl+/").into(), false));
    }
    let texts: Vec<&str> = targets.iter().map(|t| t.1.as_str()).collect();
    // a left-aligned cap starts at its control's left edge
    let wants: Vec<(RECT, i32)> = targets
        .iter()
        .zip(cap_sizes(font, &texts))
        .map(|((r, _, left), sz)| {
            let w = sz.cx + 2 * pad;
            (if *left { RECT { right: r.left + w, ..*r } } else { *r }, w)
        })
        .collect();
    let caps: Vec<(RECT, &str)> = hint_rects(&wants, h, gap, area).into_iter().zip(texts).filter_map(|(r, t)| Some((r?, t))).collect();
    let p = pal();
    paint_caps(main, &HINT_WND, font, &caps, [p.pill, p.line, p.text])
}

pub(crate) unsafe fn pre_translate(m: &MSG) -> bool {
    if help_pick_input(m) {
        return true; // Shift+F1's click, Enter or Esc
    }
    if labels_input(m) {
        return true; // a letter of Ctrl+;'s labels
    }
    let in_tree = || app(|a| a.tree_hwnd == m.hwnd || IsChild(a.tree_hwnd, m.hwnd).as_bool());
    // a click, Alt+drag or Alt+wheel: that Alt was not let go alone
    if matches!(
        m.message,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN | WM_NCMBUTTONDOWN | WM_NCXBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL
    ) {
        MENU_ARM.set(None);
        DIFF_KEY.set(None);
        LOCK_KEY.set(None);
        UP_KEY.set(None);
        FIT_KEY.set(None);
        COLS_KEY.set(None);
        GROUPBY_KEY.set(None);
        OPENWITH_KEY.set(None);
        OWN_KEY.set(None);
        ctrl_hint_off(); // Ctrl+click, Ctrl+drag, Ctrl+wheel: no keycaps, and the input goes on as ever
        labels_off(); // nor Ctrl+;'s letters
        kbd_tip_hide(); // nor the tooltip of a toolbar button picked from the keys
    }
    if matches!(
        m.message,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN | WM_NCMBUTTONDOWN | WM_NCXBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_KEYDOWN | WM_SYSKEYDOWN
    ) {
        tab_card_input(); // a tab's hover card goes at any click, wheel or key
    }
    if matches!(m.message, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN) {
        let t = in_tree();
        if app(|a| {
            a.tree_input = tree_input_click(a.tree_input, t, m.message == WM_LBUTTONDOWN);
            a.tree_input
        }) {
            cancel_tree_sync(); // a waiting follow must not undo the pick
        }
        pick_input(m); // nor a waiting "show in pane" the user's click (elsewhere, another file) moved on from
    }
    match m.message {
        WM_MOUSEMOVE => {
            set_hover(if is_icon_button(m.hwnd) { m.hwnd } else { HWND::default() });
            false
        }
        WM_MOUSELEAVE => {
            if app(|a| a.hover == m.hwnd) {
                set_hover(HWND::default());
            }
            false
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            toolbar_ring_off(); // a click on a toolbar button looks as it always has: no keyboard ring
            kids_cancel();
            usage_click_away(m.hwnd);
            if let Some(i) = pane_of(m.hwnd) {
                set_active(i);
            }
            false
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            // hidden in the notification area but still the foreground window (its menu closed with Esc): no shortcuts
            let main = app(|a| a.main);
            if !IsWindowVisible(main).as_bool() && (m.hwnd == main || IsChild(main, m.hwnd).as_bool()) {
                return false;
            }
            // a held Alt+PgDn's repeats leave its folder list coming (a slow share would never get to answer)
            let repeat = m.lParam.0 & (1 << 30) != 0;
            let vk = m.wParam.0 as u16;
            // a fresh key ends a waiting "show in pane" before held_key / key(): the Enter (Ctrl+Shift+V, ...) that
            // sets one is dispatched after this, so it never drops its own
            pick_input(m);
            let held = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
            let mods = [held(VK_CONTROL), held(VK_SHIFT), held(VK_MENU), held(VK_LWIN) || held(VK_RWIN)];
            let in_main = m.hwnd == main || IsChild(main, m.hwnd).as_bool();
            kbd_tip_key(m, VIRTUAL_KEY(vk), mods == [false; 4]);
            // Shift+F2's pane list waits for F2 and Shift to be let go; any other key (or Shift pressed anew) drops it,
            // and so does a fresh F2 without Shift (a missed key-up must not turn a rename into the compare list)
            if !((vk == VK_F2.0 && (repeat || mods[1])) || (vk == VK_SHIFT.0 && repeat)) {
                DIFF_KEY.set(None);
            }
            // Ctrl+Shift+Y's pane list the same way: Y held with Ctrl or Shift, or their repeats, keep it
            if !((vk == VK_Y.0 && (repeat || mods[0] || mods[1])) || ((vk == VK_SHIFT.0 || vk == VK_CONTROL.0) && repeat)) {
                LOCK_KEY.set(None);
            }
            // and Ctrl+\'s menu of the folders above
            if !((vk == VK_OEM_5.0 && (repeat || mods[0])) || (vk == VK_CONTROL.0 && repeat)) {
                UP_KEY.set(None);
            }
            // and Ctrl+.'s menu of what fits the selection
            if !((vk == VK_OEM_PERIOD.0 && (repeat || mods[0])) || (vk == VK_CONTROL.0 && repeat)) {
                FIT_KEY.set(None);
            }
            // and Ctrl+Shift+K's menu of columns
            if !((vk == VK_K.0 && (repeat || mods[0] || mods[1])) || ((vk == VK_SHIFT.0 || vk == VK_CONTROL.0) && repeat)) {
                COLS_KEY.set(None);
            }
            // and Ctrl+F8's menu of groupings
            if !((vk == VK_F8.0 && (repeat || mods[0])) || (vk == VK_CONTROL.0 && repeat)) {
                GROUPBY_KEY.set(None);
            }
            // and Alt+Shift+Enter's menu of apps
            if !((vk == VK_RETURN.0 && (repeat || mods[1] || mods[2])) || ((vk == VK_SHIFT.0 || vk == VK_MENU.0) && repeat)) {
                OPENWITH_KEY.set(None);
            }
            // and a user's key for one of Grids' own items: only its repeats and its Ctrl, Shift or Alt's keep it
            OWN_KEY.set(OWN_KEY.take().filter(|(_, u, _)| own_key_waits(u.vk, vk, repeat)));
            let (armed, _) = menu_key_step(MENU_ARM.get(), true, vk, repeat, mods);
            MENU_ARM.set(armed.filter(|_| in_main));
            // Ctrl alone: the keycaps wait for it to stay held; anything else drops them (the key goes on as ever)
            match ctrl_hint_step(CTRL_HINT.get() != 0, true, vk, repeat, mods) {
                (_, true) if in_main => ctrl_hint_arm(main),
                (true, false) => {}
                _ => ctrl_hint_off(),
            }
            // F10 opens the view menu when let go: never the view's accelerator nor Windows' hidden menu bar
            // (Shift+F10, the context menu, isn't armed and goes on as before)
            if in_main && vk == VK_F10.0 && armed.is_some() {
                return true;
            }
            if !(repeat && app(|a| a.kids.as_ref().is_some_and(|k| k.step != 0))) {
                kids_cancel();
            }
            // swallowed whole: no TranslateMessage, so no WM_CHAR either
            // (typed_key: a label's letter held on comes as VK_PROCESSKEY once the input method is back)
            let (eat, next) = held_key(app(|a| a.held), typed_key(m).0, m.lParam.0 & (1 << 30) != 0);
            app(|a| a.held = next);
            if eat {
                return true;
            }
            // the rename box on a session card: Enter / Esc are its own, the rest is typing (no Ctrl+S, F1 ... behind it)
            if !m.hwnd.0.is_null() && app(|a| a.load_edit) == m.hwnd {
                match VIRTUAL_KEY(m.wParam.0 as u16) {
                    VK_RETURN if m.message == WM_KEYDOWN => {
                        app(|x| x.held = Some(VK_RETURN.0));
                        commit_rename();
                    }
                    VK_ESCAPE => _ = end_rename(),
                    _ => return false,
                }
                return true;
            }
            // the batch rename window: its own keys, then dialog keys (Tab ...); pane shortcuts stay out of it
            if let Some(used) = rename_key(m) {
                return used;
            }
            let tree = m.message == WM_KEYDOWN && in_tree();
            // cleared while key() runs, so the selection sync it triggers isn't taken for user input
            let prev = app(|a| std::mem::take(&mut a.tree_input));
            let used = key(m);
            if app(|a| {
                a.tree_input = tree_input_after(prev, tree, used);
                a.tree_input
            }) {
                cancel_tree_sync(); // an arrow in the tree: its pick, not a waiting follow
            }
            used
        }
        WM_KEYUP | WM_SYSKEYUP => {
            ctrl_hint_off(); // Ctrl let go (or any key): the keycaps go at once
            toggle_held_up(); // a held Ctrl+H / Ctrl+Shift+E: the state it ended on, read once
            let armed = app(|a| a.held) == Some(VK_M.0);
            let f1 = app(|a| a.held) == Some(VK_F1.0);
            app(|a| a.held = a.held.filter(|&k| k != m.wParam.0 as u16));
            // Enter let go on the shortcut list's row it went down on: that row runs
            if VIRTUAL_KEY(m.wParam.0 as u16) == VK_RETURN && keys_enter_up(m) {
                return true;
            }
            // Enter let go on the toolbar button it went down on: that button pressed
            if VIRTUAL_KEY(m.wParam.0 as u16) == VK_RETURN && toolbar_enter_up(m) {
                return true;
            }
            // Ctrl+M let go: the ⇄ menu of the pane it was pressed in, under its ⇄ button as a click opens it
            if VIRTUAL_KEY(m.wParam.0 as u16) == VK_M {
                let pane = MENU_KEY.take().filter(|_| armed);
                if let Some((i, h)) = pane.and_then(|i| app(|a| a.panes.iter().take(a.s.panes()).nth(i)?.as_ref().map(|p| (i, p.hwnd)))) {
                    open_in_menu(h, i, true, None);
                    return true;
                }
            }
            // Alt+F1 let go (Alt still down or not): the drives and places menu under that pane's address bar; a plain
            // F1's release (Help) never held F1
            if VIRTUAL_KEY(m.wParam.0 as u16) == VK_F1 {
                if let Some(i) = PLACE_KEY.take().filter(|&i| f1 && app(|a| i < a.s.panes() && a.panes[i].is_some())) {
                    place_menu(i, None);
                    return true;
                }
            }
            // Shift+F2 with several panes to compare: their list once both F2 and Shift are up, so the pane digit
            // isn't typed as '@'
            let up = VIRTUAL_KEY(m.wParam.0 as u16);
            let down = |k: VIRTUAL_KEY| k != up && GetKeyState(k.0 as i32) < 0;
            if matches!(up, VK_F2 | VK_SHIFT) && !down(VK_F2) && !down(VK_SHIFT) {
                if let Some((i, h)) = DIFF_KEY.take().and_then(|i| app(|a| a.panes.iter().take(a.s.panes()).nth(i)?.as_ref().map(|p| (i, p.hwnd)))) {
                    diff_menu(h, i);
                    return up == VK_F2;
                }
            }
            // Ctrl+Shift+Y with several panes to pick from: their list once Ctrl, Shift and Y are all up, so the pane
            // digit isn't Ctrl+digit (a jump to that pane)
            if matches!(up, VK_Y | VK_CONTROL | VK_SHIFT) && ![VK_Y, VK_CONTROL, VK_SHIFT].into_iter().any(down) {
                if let Some((i, h)) = LOCK_KEY.take().and_then(|i| app(|a| a.panes.iter().take(a.s.panes()).nth(i)?.as_ref().map(|p| (i, p.hwnd)))) {
                    lock_menu(h, i);
                    return up == VK_Y;
                }
            }
            // Ctrl+\: the folders above once Ctrl and \ are both up, so a digit picked there isn't Ctrl+digit
            if matches!(up, VK_OEM_5 | VK_CONTROL) && !down(VK_OEM_5) && !down(VK_CONTROL) {
                if let Some(i) = UP_KEY.take().filter(|&i| app(|a| i < a.s.panes() && a.panes[i].is_some())) {
                    up_menu(i);
                    return up == VK_OEM_5;
                }
            }
            // Ctrl+.: what fits the selection, the same way
            if matches!(up, VK_OEM_PERIOD | VK_CONTROL) && !down(VK_OEM_PERIOD) && !down(VK_CONTROL) {
                if let Some(i) = FIT_KEY.take().filter(|&i| app(|a| i < a.s.panes() && a.panes[i].is_some())) {
                    fit_menu(i);
                    return up == VK_OEM_PERIOD;
                }
            }
            // Ctrl+Shift+K: the columns once Ctrl, Shift and K are all up, so K's repeats don't beep in the menu and a
            // digit picked there isn't Ctrl+digit
            if matches!(up, VK_K | VK_CONTROL | VK_SHIFT) && ![VK_K, VK_CONTROL, VK_SHIFT].into_iter().any(down) {
                if let Some(i) = COLS_KEY.take().filter(|&i| app(|a| i < a.s.panes() && a.panes[i].is_some())) {
                    cols_menu(i);
                    return up == VK_K;
                }
            }
            // Ctrl+F8: the groupings once Ctrl and F8 are both up, for the same reasons
            if matches!(up, VK_F8 | VK_CONTROL) && !down(VK_F8) && !down(VK_CONTROL) {
                if let Some(i) = GROUPBY_KEY.take().filter(|&i| app(|a| i < a.s.panes() && a.panes[i].is_some())) {
                    group_menu(i);
                    return up == VK_F8;
                }
            }
            // Alt+Shift+Enter: the apps once Enter, Alt and Shift are all up, so a digit picked there isn't Alt+digit. An
            // Alt let go on the way is swallowed too: it would start the hidden system menu.
            if let Some(i) = OPENWITH_KEY.get().filter(|_| matches!(up, VK_RETURN | VK_MENU | VK_SHIFT)) {
                if ![VK_RETURN, VK_MENU, VK_SHIFT].into_iter().any(down) {
                    OPENWITH_KEY.set(None);
                    if app(|a| i < a.s.panes() && a.panes[i].is_some()) {
                        open_with_menu(i);
                    }
                    return true;
                }
                if up == VK_MENU {
                    return true;
                }
            }
            // a user's key for one of Grids' own items: once it, Ctrl, Shift and Alt are all up. That release is
            // swallowed whichever it is: an Alt's would start the hidden system menu.
            if let Some((i, u, in_list)) = OWN_KEY.take() {
                if [VIRTUAL_KEY(u.vk), VK_CONTROL, VK_SHIFT, VK_MENU].into_iter().any(down) {
                    OWN_KEY.set(Some((i, u, in_list)));
                } else if app(|a| i < a.s.panes() && a.panes[i].is_some()) {
                    user_run(i, &u, in_list);
                    return true;
                }
            }
            // Ctrl+Alt+arrow: the panes take the moved splitter once the arrow, Ctrl or Alt is let go
            if matches!(VIRTUAL_KEY(m.wParam.0 as u16), VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_CONTROL | VK_MENU) {
                end_nudge();
            }
            // Alt let go alone, or F10: the view menu, and the release swallowed so no hidden system menu starts
            let (armed, open) = menu_key_step(MENU_ARM.get(), false, m.wParam.0 as u16, false, [false; 4]);
            MENU_ARM.set(armed);
            let main = app(|a| a.main);
            if open && (m.hwnd == main || IsChild(main, m.hwnd).as_bool()) {
                labels_off(); // Alt itself leaves Ctrl+;'s letters up
                view_menu_key();
                return true;
            }
            false
        }
        _ => false,
    }
}

// F7 (Total Commander, FAR): the view's own "New folder" from its background menu, so it is named, selected and
// put into rename like Explorer's Ctrl+Shift+N.
pub(crate) unsafe fn new_folder(i: usize) {
    let Some(sv) = view_of::<IShellView>(i) else { return };
    let Ok(cm) = sv.GetItemObject::<IContextMenu>(SVGIO_BACKGROUND) else { return };
    // the view as the menu's site: the shell's "New folder" asks its site to select the new folder and start
    // its rename; without one it only creates the folder
    _ = IUnknown_SetSite(&cm, &sv);
    let Ok(menu) = CreatePopupMenu() else { return };
    if cm.QueryContextMenu(menu, 0, 1, 0x7fff, CMF_NORMAL).is_ok() {
        let ci = CMINVOKECOMMANDINFO {
            cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
            hwnd: sv.GetWindow().unwrap_or_default(),
            lpVerb: s!("NewFolder"),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        if cm.InvokeCommand(&ci).is_err() {
            fail(Fail::NewFolder, "");
        }
    }
    _ = DestroyMenu(menu);
}

thread_local! {
    pub(crate) static LAST_TYPED: Cell<Option<Instant>> = const { Cell::new(None) };
    // the pane Ctrl+M was pressed in: its ⇄ menu opens when M is released
    pub(crate) static MENU_KEY: Cell<Option<usize>> = const { Cell::new(None) };
    // the pane Alt+F1 was pressed in: its drives and places menu opens when F1 is released
    pub(crate) static PLACE_KEY: Cell<Option<usize>> = const { Cell::new(None) };
    // the pane Ctrl+\ was pressed in: its menu of the folders above opens once Ctrl and \ are both up
    pub(crate) static UP_KEY: Cell<Option<usize>> = const { Cell::new(None) };
    // the pane Ctrl+. was pressed in: its menu of what fits the selection opens once Ctrl and . are both up
    pub(crate) static FIT_KEY: Cell<Option<usize>> = const { Cell::new(None) };
    // the pane Ctrl+Shift+K was pressed in: its menu of columns opens once Ctrl, Shift and K are all up
    pub(crate) static COLS_KEY: Cell<Option<usize>> = const { Cell::new(None) };
    // the pane Ctrl+F8 was pressed in: its menu of groupings opens once Ctrl and F8 are both up
    pub(crate) static GROUPBY_KEY: Cell<Option<usize>> = const { Cell::new(None) };
    // the pane Alt+Shift+Enter was pressed in: its menu of apps opens once Enter, Alt and Shift are all up
    pub(crate) static OPENWITH_KEY: Cell<Option<usize>> = const { Cell::new(None) };
    // a user's key for one of Grids' own items (own_action): the pane it was pressed in, the key, whether in the
    // file list; it runs once the key, Ctrl, Shift and Alt are all up
    pub(crate) static OWN_KEY: Cell<Option<(usize, UserKey, bool)>> = const { Cell::new(None) };
    // Alt or F10 pressed alone: the view menu opens when it is let go (menu_key_step)
    pub(crate) static MENU_ARM: Cell<Option<u16>> = const { Cell::new(None) };
}

// A key going down while OWN_KEY waits on `own`: a repeat of it or of Ctrl, Shift or Alt leaves it waiting; any other
// key, and any fresh press (an Alt after Alt+Tab away and back), drops it.
fn own_key_waits(own: u16, vk: u16, repeat: bool) -> bool {
    repeat && [own, VK_CONTROL.0, VK_SHIFT.0, VK_MENU.0].contains(&vk)
}

/// Keys that type into Explorer's find-as-you-type: letters, digits, punctuation, the IME's (Korean) keys.
pub(crate) fn types_char(vk: VIRTUAL_KEY) -> bool {
    matches!(vk.0, 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE5)
}

/// A character typed: a character key with neither Ctrl nor Alt, or with both (AltGr, which Windows reports as Ctrl+Alt).
pub(crate) fn key_types(vk: VIRTUAL_KEY, ctrl: bool, alt: bool) -> bool {
    ctrl == alt && types_char(vk)
}

/// Ctrl+` with no pane to go back to (none used before in this layout, or its cell went).
pub(crate) fn no_prev_pane_note(ko: bool) -> &'static str {
    if ko { "돌아갈 이전 패널이 없음 — 다른 패널로 옮긴 뒤 Ctrl+`로 오갈 수 있음" } else { "No previous pane to go back to — after you move to another pane, Ctrl+` goes back and forth" }
}

/// Space opens the preview unless a name is being typed (a key within the last second).
pub(crate) fn space_peeks(typed_ago: Option<Duration>) -> bool {
    typed_ago.is_none_or(|d| d >= Duration::from_secs(1))
}

/// F2 again in a rename box: the next selection (start, end) in UTF-16 units, as the edit counts them. The name
/// without its extension → the whole name → the extension alone (after the dot) → the name again; any other
/// selection, or just a caret (after typing), starts at the name. `whole`: no extension step (a folder, a dot
/// file, an extension the box doesn't show), so the whole name stays selected.
pub(crate) fn rename_cycle(name: &str, whole: bool, sel: (usize, usize)) -> (usize, usize) {
    let n = name.encode_utf16().count();
    let s = stem_len(name, whole);
    let sel = (sel.0.min(sel.1), sel.0.max(sel.1));
    let (stem, all, ext) = ((0, s), (0, n), (s + 1, n));
    if s + 1 >= n {
        return all; // no extension (or a name ending in a dot): nothing to step through
    }
    match sel {
        x if x == stem => all,
        x if x == all => ext,
        _ => stem,
    }
}

/// Why rename_step leaves the name as it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum StepStop {
    NoNumber,
    Zero, // already 0
    Long, // more than a u64 holds
}

fn month_days(y: i64, m: i64) -> i64 {
    match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

// The date run `k` of the digit `runs` in `u` is part of: its year, month and (if it has one) day, each with its place.
// 2026-12-31, 2026.12.31, 2026_12_31, 20261231, 2026-12, 2026년 12월 31일, 2026년 12월; only real dates, 1900 to 2099.
fn date_parts(u: &[u16], runs: &[(usize, usize)], k: usize) -> Option<Vec<((usize, usize), i64)>> {
    let text = |a: usize, b: usize| String::from_utf16_lossy(&u[a..b]);
    let (a, b) = runs[k];
    let parts = if b - a == 8 {
        vec![(a, a + 4), (a + 4, a + 6), (a + 6, b)]
    } else {
        let i = (k.saturating_sub(2)..=k).rev().find(|&i| runs[i].1 - runs[i].0 == 4)?;
        let after = |j: usize| text(runs[j].1, runs.get(j + 1).map_or(u.len(), |r| r.0));
        let sep = after(i);
        let ko = sep.trim_end() == "년";
        let two = |j: usize| runs.get(j).is_some_and(|r| r.1 - r.0 == 2 || (ko && r.1 - r.0 == 1));
        if !two(i + 1) {
            return None;
        }
        let next = after(i + 1);
        let day = two(i + 2) && if ko { next.trim_end() == "월" && after(i + 2).starts_with('일') } else { next == sep };
        let known = if ko { next.starts_with('월') } else { sep == "-" || (day && [".", "_"].contains(&sep.as_str())) };
        let n = if day { 3 } else { 2 };
        if !known || k >= i + n {
            return None;
        }
        runs[i..i + n].to_vec()
    };
    let parts: Vec<_> = parts.into_iter().map(|r| Some((r, text(r.0, r.1).parse::<i64>().ok()?))).collect::<Option<_>>()?;
    let (y, m) = (parts[0].1, parts[1].1);
    let real = (1900..=2099).contains(&y) && (1..=12).contains(&m) && parts.get(2).is_none_or(|d| (1..=month_days(y, m)).contains(&d.1));
    real.then_some(parts)
}

/// Ctrl+↑ / Ctrl+↓ in a rename box: the number at the selection one `up` or down, as (what to replace, the new text,
/// the new selection), in UTF-16 units as the edit counts them. Which number: the last one in the selection, else the
/// one the caret touches, else the nearest to the left, else the first; never the extension's (`whole` as in
/// rename_cycle). In a date its year, month or day steps and the rest follows. Only the part stepped is selected, so
/// the next press steps the same one.
pub(crate) fn rename_step(name: &str, whole: bool, sel: (usize, usize), up: bool) -> std::result::Result<((usize, usize), String, (usize, usize)), StepStop> {
    let u: Vec<u16> = name.encode_utf16().collect();
    let text = |a: usize, b: usize| String::from_utf16_lossy(&u[a..b]);
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for i in (0..stem_len(name, whole)).filter(|&i| (0x30..=0x39).contains(&u[i])) {
        match runs.last_mut() {
            Some(r) if r.1 == i => r.1 = i + 1,
            _ => runs.push((i, i + 1)),
        }
    }
    if runs.is_empty() {
        return Err(StepStop::NoNumber);
    }
    let (s, e) = (sel.0.min(sel.1), sel.0.max(sel.1));
    let k = runs.iter().rposition(|r| r.0 < e && s < r.1).or_else(|| runs.iter().rposition(|r| r.0 <= s)).unwrap_or(0);
    let (a, b) = runs[k];
    if let Some(mut parts) = date_parts(&u, &runs, k) {
        let digit = e.clamp(a + 1, b) - 1; // the last digit selected, or the one left of the caret
        let f = parts.iter().position(|p| digit < p.0.1).unwrap_or(0);
        let (from, to) = (parts[0].0.0, parts[parts.len() - 1].0.1);
        // always two digits but in "1월 5일", unless written "01월 05일"
        let w = if u[parts[0].0.1] != '년' as u16 || parts[1..].iter().any(|p| u[p.0.0] == '0' as u16) { 2 } else { 1 };
        let by = if up { 1 } else { -1 };
        let mut months = 0;
        match f {
            0 => parts[0].1 += by,
            1 => months = by,
            _ => match parts[2].1 + by {
                0 => (months, parts[2].1) = (-1, 31), // cut to the month's last day below
                d if d > month_days(parts[0].1, parts[1].1) => (months, parts[2].1) = (1, 1),
                d => parts[2].1 = d,
            },
        }
        let t = parts[0].1 * 12 + parts[1].1 - 1 + months;
        (parts[0].1, parts[1].1) = (t / 12, t % 12 + 1);
        let last = month_days(parts[0].1, parts[1].1);
        if let Some(d) = parts.get_mut(2) {
            d.1 = d.1.min(last);
        }
        let (mut out, mut pick, mut done) = (String::new(), (0, 0), from);
        for (j, &(r, n)) in parts.iter().enumerate() {
            out += &text(done, r.0);
            done = r.1;
            let at = from + out.encode_utf16().count();
            let n = format!("{n:0w$}");
            if j == f {
                pick = (at, at + n.len());
            }
            out += &n;
        }
        return Ok(((from, to), out, pick));
    }
    let old = text(a, b);
    let n: u64 = old.parse().map_err(|_| StepStop::Long)?;
    let n = match up {
        // "12월" with no year: January comes next
        _ if b - a <= 2 && (1..=12).contains(&n) && u.get(b) == Some(&('월' as u16)) => (n + if up { 0 } else { 10 }) % 12 + 1,
        true => n.checked_add(1).ok_or(StepStop::Long)?,
        false => n.checked_sub(1).ok_or(StepStop::Zero)?,
    };
    let w = if old.starts_with('0') { b - a } else { 0 };
    let new = format!("{n:0w$}");
    let pick = (a, a + new.len());
    Ok(((a, b), new, pick))
}

// A Korean syllable still being composed in `edit` is finished; true: there was one (the key that asked does only
// that: a selection or text changed under it would put the syllable somewhere else).
pub(crate) unsafe fn ime_finish(edit: HWND) -> bool {
    use windows::Win32::UI::Input::Ime::{ImmGetCompositionStringW, ImmGetContext, ImmNotifyIME, ImmReleaseContext, CPS_COMPLETE, GCS_COMPSTR, NI_COMPOSITIONSTR};
    let imc = ImmGetContext(edit);
    if imc.is_invalid() {
        return false;
    }
    let composing = ImmGetCompositionStringW(imc, GCS_COMPSTR, None, 0) > 0;
    if composing {
        _ = ImmNotifyIME(imc, NI_COMPOSITIONSTR, CPS_COMPLETE, 0);
    }
    _ = ImmReleaseContext(edit, imc);
    composing
}

// Pane i's rename box (`edit`): its text, whether that is a name with no extension to leave out, and its selection.
// The extension counts only when the box shows the focused item's: a file whose editing name is its parsing name (not
// a .lnk, nor with extensions hidden); never a folder's, nor that of an item that can't be read.
// None: a Korean syllable was still being composed; it is finished first, and the key pressed does only that.
unsafe fn rename_box(i: usize, edit: HWND) -> Option<(String, bool, (usize, usize))> {
    if ime_finish(edit) {
        return None;
    }
    let mut buf = vec![0u16; GetWindowTextLengthW(edit).max(0) as usize + 1];
    let got = GetWindowTextW(edit, &mut buf).max(0) as usize;
    let name = String::from_utf16_lossy(&buf[..got.min(buf.len())]);
    let (mut s, mut e) = (0u32, 0u32);
    SendMessageW(edit, EM_GETSEL, Some(WPARAM(&mut s as *mut u32 as usize)), Some(LPARAM(&mut e as *mut u32 as isize)));
    let shows_ext = || -> Option<bool> {
        let fv = view_of::<IFolderView2>(i)?;
        let it = fv.GetItem::<IShellItem>(fv.GetFocusedItem().ok()?).ok()?;
        let attr = it.GetAttributes(SFGAO_FLAGS(SFGAO_FOLDER.0 | SFGAO_STREAM.0)).ok()?.0;
        let editing = pwstr(it.GetDisplayName(SIGDN_PARENTRELATIVEEDITING).ok()?);
        let parsing = pwstr(it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok()?);
        Some(!real_folder(attr) && editing == parsing)
    };
    Some((name, !shows_ext().unwrap_or(false), (s as usize, e as usize)))
}

unsafe fn edit_select(edit: HWND, (a, b): (usize, usize)) {
    SendMessageW(edit, EM_SETSEL, Some(WPARAM(a)), Some(LPARAM(b as isize)));
    SendMessageW(edit, EM_SCROLLCARET, None, None);
}

// F2 in the active pane's rename box (`edit`): its selection steps on (rename_cycle).
unsafe fn rename_cycle_key(i: usize, edit: HWND) {
    if let Some((name, whole, sel)) = rename_box(i, edit) {
        edit_select(edit, rename_cycle(&name, whole, sel));
    }
}

// Ctrl+↑ / Ctrl+↓ there: a number or date in the name one up or down (rename_step), as if typed (Ctrl+Z undoes it);
// the file keeps its name until Enter. Nothing to step: the status line says why (a held key beeps once).
unsafe fn rename_step_key(i: usize, edit: HWND, up: bool, repeat: bool) {
    let Some((name, whole, sel)) = rename_box(i, edit) else { return };
    match rename_step(&name, whole, sel, up) {
        Ok((range, new, pick)) => {
            edit_select(edit, range);
            SendMessageW(edit, windows::Win32::UI::Controls::EM_REPLACESEL, Some(WPARAM(1)), Some(LPARAM(HSTRING::from(new).as_ptr() as isize)));
            edit_select(edit, pick);
        }
        Err(why) => {
            let note = match why {
                StepStop::NoNumber => tr("No number in the name to raise or lower (the extension is left alone)", "이름에 올리거나 내릴 숫자가 없음 (확장명은 그대로 둠)"),
                StepStop::Zero => tr("Already 0 — it can't go lower", "이미 0이라 더 내릴 수 없음"),
                StepStop::Long => tr("The number is too long to raise or lower", "숫자가 너무 길어 올리거나 내릴 수 없음"),
            };
            if repeat {
                warn_note(note.into(), 5);
            } else {
                warn(note.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // grids-keys.txt: what is read, and each line left out with its reason, in the context where most keys are Grids'.
    #[test]
    fn user_keys_file() {
        let lines = [
            "\u{feff}# mine", "", "Ctrl+Shift+F12 = D:\\Projects", " alt + f12=wt ", "Ctrl+0 = ..\\..", "Ctrl+Alt+F9 = code .", "F12 = Docs",
            "Ctrl+F = x", "Ctrl+Alt+P = x", "Shift+A = x", "A = x", "Ctrl+5 = x", "Alt+3 = x", "Ctrl+E = x", "F10 = x", "Shift+F10 = x", "Alt+F4 = x",
            "Alt+F12 = cmd", "nonsense", "Ctrl+F25 = x", "Ctrl+F9 =", "Win+Q = x", "Ctrl+Shift+V = x",
        ];
        let (keys, skipped) = parse_user_keys(&lines.join("\r\n"));
        let got: Vec<(&str, &str)> = keys.iter().map(|u| (u.cap.as_str(), u.what.as_str())).collect();
        assert_eq!(got, [("Ctrl+Shift+F12", "D:\\Projects"), ("Alt+F12", "wt"), ("Ctrl+0", "..\\.."), ("Ctrl+Alt+F9", "code ."), ("F12", "Docs")]);
        assert_eq!((keys[0].vk, keys[0].ctrl, keys[0].shift, keys[0].alt), (VK_F12.0, true, true, false));
        use KeySkip::*;
        let why: Vec<(usize, &str, KeySkip)> = skipped.iter().map(|(n, k, w)| (*n, k.as_str(), *w)).collect();
        assert_eq!(
            why,
            [
                (8, "Ctrl+F", Taken),
                (9, "Ctrl+Alt+P", AltGr),
                (10, "Shift+A", Plain),
                (11, "A", Plain),
                (12, "Ctrl+5", Taken),
                (13, "Alt+3", Taken),
                (14, "Ctrl+E", Taken),
                (15, "F10", Taken),
                (16, "Shift+F10", Taken),
                (17, "Alt+F4", Taken),
                (18, "Alt+F12", Twice),
                (19, "nonsense", Bad),
                (20, "Ctrl+F25", Bad),
                (21, "Ctrl+F9", Bad),
                (22, "Win+Q", Bad),
                (23, "Ctrl+Shift+V", Taken),
            ]
        );
        // the file made for the user reads as nothing at all, its examples included
        assert_eq!(parse_user_keys(USER_KEYS_TEMPLATE), (vec![], vec![]));
        // and each example in it (and in the shortcut list's row) is a key that works
        for ex in [
            "Ctrl+Shift+F12 = D:\\Projects", "Alt+F12 = wt", "Ctrl+F9 = ..\\..", "Ctrl+F11 = copy > D:\\Backup", "Ctrl+F12 = move > D:\\Sorted",
            "Ctrl+Shift+F9 = menu > F", "Alt+F11 = view > Dim background panes", "Ctrl+Shift+F11 = view > 촘촘한 간격",
        ] {
            assert!(USER_KEYS_TEMPLATE.contains(&format!("# {ex}")), "{ex}");
            assert_eq!(parse_user_keys(ex).0.len(), 1, "{ex}");
        }
        assert_eq!(parse_user_keys("").0, vec![]);
        // the view keys, Ctrl+J, Ctrl+Shift+G, Ctrl+Shift+K and Ctrl+F8 stay a user's to take
        let (keys, skipped) = parse_user_keys("Ctrl+Shift+1 = ..\nCtrl+Shift+8 = wt\nCtrl+Shift+9 = cmd\nCtrl+J = wt\nCtrl+Shift+G = wt\nCtrl+Shift+K = wt\nCtrl+F8 = wt");
        assert_eq!((keys.len(), skipped), (7, vec![]));
    }

    // "copy > folder" / "move > folder": what reads as one, which folders are taken, and when the key sends.
    #[test]
    fn user_keys_send() {
        for (what, want) in [
            (r"copy > D:\Backup", Some((false, r"D:\Backup"))),
            (r"MOVE>D:\Sorted", Some((true, r"D:\Sorted"))),
            (r#"Move  >  "D:\My Photos" "#, Some((true, r"D:\My Photos"))),
            (r"copy > \\nas\share", Some((false, r"\\nas\share"))),
            ("copy >", Some((false, ""))),
            ("copy file", None),
            (r"copy file > D:\x", None),
            ("wt", None),
            (r"D:\Projects", None),
        ] {
            assert_eq!(send_action(what), want, "{what}");
        }
        for dst in [r"D:\", r"D:\Sorted", r"D:\Sorted\", r"D:\a.b\정리함", r"\\nas\share", r"\\nas\share\in"] {
            assert_eq!(parse_user_keys(&format!("Ctrl+F12 = move > {dst}")).0.len(), 1, "{dst}");
        }
        for dst in [
            "", "Sorted", r"..\Sorted", "D:", "D:Sorted", r"\Sorted", r"\\nas", r"\\nas\", r"D:\a\..\b", r"D:\a\.", r"D:\a/b", "D:/a", r"D:\a.\b", r"D:\\a",
            r"\\?\D:\a", r"\\.\D:\a", r"> D:\a", "::{645FF040-5081-101B-9F08-00AA002F954E}",
        ] {
            assert_eq!(parse_user_keys(&format!("Ctrl+F12 = move > {dst}")), (vec![], vec![(1, "Ctrl+F12".to_string(), KeySkip::Dest)]), "{dst}");
        }
        let srcs = [r"D:\in\a.jpg".to_string(), r"D:\in\Trip".to_string()];
        for (dst, ok) in [(r"D:\Sorted", true), (r"d:\IN\", false), (r"D:\in\trip", false), (r"D:\in\Trip\sub", false), (r"D:\in\Trip2", true)] {
            for mv in [false, true] {
                assert_eq!(send_key_ok(&srcs, dst, mv), ok, "{dst} {mv}");
            }
        }
    }

    // "menu > letter" / "view > name": what reads as one, what is left out and why.
    #[test]
    fn user_keys_own() {
        use OwnAct::*;
        for (what, want) in [
            ("menu > F", Some(Some(Menu('F')))),
            ("MENU>f", Some(Some(Menu('F')))),
            ("menu > >", Some(Some(Menu('>')))),
            ("menu > 0", Some(Some(Menu('0')))),
            ("view > Dim background panes", Some(Some(View(ID_DIM_IDLE)))),
            ("View > 다른 패널 흐리게", Some(Some(View(ID_DIM_IDLE)))),
            ("view > compact SPACING", Some(Some(View(ID_COMPACT)))),
            ("view > Change layout", Some(Some(View(ID_TB_LAYOUT as usize)))),
            ("view > 레이아웃 바꾸기…", Some(Some(View(ID_TB_LAYOUT as usize)))),
            ("view > show hidden files", Some(Some(View(ID_HIDDEN)))),
            ("menu >", Some(None)),
            ("menu > 1", Some(None)),
            ("menu > FF", Some(None)),
            ("menu > 가", Some(None)),
            ("view >", Some(None)),
            ("view > nothing", Some(None)),
            ("menu", None),
            ("menu file > F", None),
            (r"copy > D:\Backup", None),
            (r"D:\Projects", None),
            ("wt", None),
        ] {
            assert_eq!(own_action(what), want, "{what}");
            assert!(want.is_none() || send_action(what).is_none(), "{what}");
        }
        // signs that mean something on a line of the file: '#' starts a comment only at its head, the first '=' ends the key
        for c in ['#', '=', '/', '?', '`', ',', '.', ';', '\'', '\\'] {
            let (keys, skipped) = parse_user_keys(&format!("Ctrl+F9 = menu > {c}"));
            assert_eq!((keys.len(), skipped), (1, vec![]), "{c}");
            assert_eq!(own_action(&keys[0].what), Some(Some(Menu(c))));
        }
        let bad = parse_user_keys("Ctrl+F9 = menu > 1\nCtrl+F11 = view > x");
        assert_eq!(bad, (vec![], vec![(1, "Ctrl+F9".to_string(), KeySkip::Item), (2, "Ctrl+F11".to_string(), KeySkip::Item)]));
        // every View item answers to its own name, in either language, and to no other's
        for (id, en, ko) in view_items() {
            for name in [en, ko] {
                assert_eq!(view_item(&menu_shown(name)), Some(id), "{name}");
            }
        }
        // while it waits to be let go
        let (f9, alt) = (VK_F9.0, VK_MENU.0);
        assert!(own_key_waits(f9, f9, true) && own_key_waits(f9, alt, true) && own_key_waits(f9, VK_CONTROL.0, true));
        assert!(!own_key_waits(f9, alt, false) && !own_key_waits(f9, f9, false) && !own_key_waits(f9, VK_TAB.0, true));
    }

    #[test]
    fn user_keys_notes() {
        let item = [(2, "Alt+F11".to_string(), KeySkip::Item)];
        assert!(user_keys_note(0, &item, false).contains("Alt+F11: no such letter in the ⇄ menu"));
        assert!(user_keys_note(0, &item, true).contains("Alt+F11: ⇄ 메뉴에 없는 글자"));
        let dest = [(2, "Ctrl+F12".to_string(), KeySkip::Dest)];
        assert!(user_keys_note(0, &dest, false).contains(r"Ctrl+F12: the folder to send to must be a full path such as D:\Sorted"));
        assert!(user_keys_note(0, &dest, true).contains(r"Ctrl+F12: 보낼 폴더는 D:\정리함처럼 전체 경로로"));
        let one = [(3, "Ctrl+F".to_string(), KeySkip::Taken)];
        assert_eq!(user_keys_note(2, &one, true), "사용자 단축키 2개 적용 · Ctrl+F: Grids가 이미 쓰는 키라 건너뜀(3번째 줄)");
        assert_eq!(user_keys_note(1, &one, false), "1 user shortcut applied · Ctrl+F: a key Grids already uses, skipped (line 3)");
        let two = [(3, "Ctrl+F".to_string(), KeySkip::Taken), (5, "A".to_string(), KeySkip::Plain)];
        assert!(user_keys_note(0, &two, false).ends_with("(line 3) · 1 more line skipped"));
        assert!(user_keys_note(0, &two, true).ends_with("(3번째 줄) · 그 밖에 1줄 건너뜀"));
        assert_eq!(user_keys_note(4, &[], true), "사용자 단축키 4개 적용");
    }

    // View > Total Commander keys: off, every key goes where it did; on, just its six do something else, and only in the
    // file list (`list` is false in the boxes, the tree and a rename box).
    #[test]
    fn tc_keys_route() {
        use KeyRoute::*;
        let (yes, no) = (|| true, || false);
        let mut changed = Vec::new();
        for (vk, bits) in (1..=255u16).flat_map(|vk| (0..8).map(move |b| (VIRTUAL_KEY(vk), b))) {
            let mods = [bits & 1 != 0, bits & 2 != 0, bits & 4 != 0];
            let was = list_route(vk, mods[0], mods[1], mods[2], true);
            assert_eq!(tc_route(was, false, vk, mods, &yes, &no), was, "off: {vk:?} {mods:?}");
            assert_eq!(tc_route(was, true, vk, mods, &no, &no), was, "not in the list: {vk:?} {mods:?}");
            let now = tc_route(was, true, vk, mods, &yes, &no);
            if now != was {
                changed.push((vk, mods, now));
            }
        }
        // in the order of their key codes
        let (plain, ctrl) = ([false; 3], [true, false, false]);
        let want = [
            (VK_TAB, plain, CyclePane(1)),
            (VK_R, ctrl, Refresh),
            (VK_F4, plain, Edit),
            (VK_F5, plain, TcSend(false)),
            (VK_F6, plain, TcSend(true)),
            (VK_F8, plain, TcDelete),
        ];
        assert_eq!(changed, want);
        // the user's own Ctrl+R comes first
        assert_eq!(tc_route(Shell, true, VK_R, ctrl, &yes, &yes), Shell);
        // the notes after an automatic selection never name the key that now deletes it
        for ko in [false, true] {
            for note in [photos::same_note(ko, 12, 9, 2048, 2, true), select_pattern::old_versions_note(ko, 7, 3, 2048, true)] {
                assert_eq!(tc_step(note.clone(), false), note);
                let on = tc_step(note, true);
                assert!(on.contains("Shift+F8") && !on.replace("Shift+F8", "").contains("F8"), "{on}");
            }
        }
    }

    #[test]
    fn tc_question() {
        let s = |n: usize| (1..=n).map(|i| format!(r"D:\a\{i}.txt")).collect::<Vec<_>>();
        assert_eq!(tc_ask_text(true, false, &s(3), 2, r"E:\b"), "3개를 패널 2로 복사할까요?\n\n1.txt\n2.txt\n3.txt\n\n→ E:\\b");
        assert_eq!(tc_ask_text(false, true, &s(5), 3, r"E:\b"), "Move 5 items to pane 3?\n\n1.txt\n2.txt\n3.txt\n… and 2 more\n\n→ E:\\b");
        assert!(tc_ask_text(false, false, &s(1), 2, r"E:\b").starts_with("Copy 1 item to pane 2?\n\n1.txt\n\n"));
        let t = tc_ask_text(true, true, &s(5), 10, r"E:\b");
        assert!(t.starts_with("5개를 패널 10으로 이동할까요?\n\n") && t.contains("\n… 외 2개\n"), "{t}");
    }

    // The shortcut list with the user's keys: both languages row for row, the keys and the edit row last in the
    // keyboard section, the mouse section as it was.
    #[test]
    fn user_keys_in_list() {
        let (users, _) = parse_user_keys("Alt+F12 = wt\nCtrl+Shift+F12 = D:\\Projects");
        let (en, ko) = (key_rows(&keys_text(KEYS_EN, &users, false)), key_rows(&keys_text(KEYS_KO, &users, true)));
        let (base_en, base_ko) = (key_rows(KEYS_EN), key_rows(KEYS_KO));
        assert_eq!((en[0].len(), ko[0].len()), (base_en[0].len() + 3, base_ko[0].len() + 3));
        assert_eq!((en[1].len(), ko[1].len()), (base_en[1].len(), base_ko[1].len()));
        let tail: Vec<(&str, &str)> = en[0][base_en[0].len()..].iter().map(|r| (r.keys[0].as_str(), r.group.as_str())).collect();
        assert_eq!(tail, [("Alt+F12", "Your shortcuts"), ("Ctrl+Shift+F12", "Your shortcuts"), ("Ctrl+E", "Your shortcuts")]);
        assert_eq!((ko[0][base_ko[0].len()].desc.as_str(), ko[0].last().unwrap().group.as_str()), ("wt", "내 단축키"));
        // a key that sends the selection reads as what it does, in either language
        let (users, _) = parse_user_keys("Ctrl+F11 = copy > \"D:\\Backup\"\nCtrl+F12 = move > D:\\Sorted");
        let (en, ko) = (key_rows(&keys_text(KEYS_EN, &users, false)), key_rows(&keys_text(KEYS_KO, &users, true)));
        let desc = |rows: &[KeyRow], at: usize| rows[at..at + 2].iter().map(|r| r.desc.clone()).collect::<Vec<_>>();
        assert_eq!(desc(&en[0], base_en[0].len()), ["Copy the selection → D:\\Backup", "Move the selection → D:\\Sorted"]);
        assert_eq!(desc(&ko[0], base_ko[0].len()), ["고른 항목 복사 → D:\\Backup", "고른 항목 이동 → D:\\Sorted"]);
        // one of Grids' own items reads by its name on the menu
        let (users, _) = parse_user_keys("Ctrl+Shift+F9 = menu > f\nAlt+F11 = view > dim background panes");
        let (en, ko) = (key_rows(&keys_text(KEYS_EN, &users, false)), key_rows(&keys_text(KEYS_KO, &users, true)));
        assert_eq!(desc(&en[0], base_en[0].len()), ["⇄ menu: Select duplicate files in this folder (same content)", "View: Dim background panes"]);
        assert_eq!(desc(&ko[0], base_ko[0].len()), ["⇄ 메뉴: 이 폴더의 중복 파일 찾아 선택 (내용 기준)", "보기: 다른 패널 흐리게"]);
        // no file: the edit row alone
        assert_eq!(key_rows(&keys_text(KEYS_EN, &[], false))[0].len(), base_en[0].len() + 1);
    }
}
