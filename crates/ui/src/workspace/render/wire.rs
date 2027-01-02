//! Window wiring: keyboard handling, pointer dismissal, and the action, pointer,
//! wheel, and key handlers attached to the workspace root.

use super::*;

impl Workspace {
    /// Keys owned by a modal dialog: Escape cancels and Enter confirms, and a dialog with
    /// no text field keeps every other key from reaching the terminal behind it.
    fn handle_modal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.to_ascii_lowercase();
        let plain = {
            let modifiers = &event.keystroke.modifiers;
            !modifiers.control && !modifiers.shift && !modifiers.alt && !modifiers.platform
        };
        // A plugin's question sits on top of everything else.
        if let Some(dialog) = self.overlays.plugin_dialog.as_ref() {
            match dialog {
                PluginDialog::Confirm { .. } => {
                    cx.stop_propagation();
                    if !plain {
                        return;
                    }
                    match key.as_str() {
                        "escape" => {
                            self.overlays.plugin_dialog = None;
                            cx.notify();
                        }
                        "enter" => {
                            if let Some(PluginDialog::Confirm { reply, .. }) =
                                self.overlays.plugin_dialog.take()
                            {
                                let _ = reply.send(true);
                            }
                            cx.notify();
                        }
                        _ => {}
                    }
                }
                PluginDialog::Prompt { .. } => {
                    if plain && key == "escape" {
                        cx.stop_propagation();
                        self.overlays.plugin_dialog = None;
                        cx.notify();
                    }
                }
            }
            return;
        }
        if self.overlays.confirm_quit {
            cx.stop_propagation();
            match (plain, key.as_str()) {
                (true, "escape") => {
                    self.overlays.confirm_quit = false;
                    cx.notify();
                }
                (true, "enter") => self.finish_quit(cx),
                _ => {}
            }
            return;
        }
        if self.overlays.confirm_paste.is_some() {
            cx.stop_propagation();
            match (plain, key.as_str()) {
                (true, "escape") => {
                    self.overlays.confirm_paste = None;
                    cx.notify();
                }
                (true, "enter") => {
                    if let Some(pending) = self.overlays.confirm_paste.take() {
                        pending.terminal.update(cx, |terminal, cx| {
                            terminal.paste_contents(pending.contents, cx);
                        });
                    }
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        if self.overlays.confirm_discard.is_some() {
            cx.stop_propagation();
            match (plain, key.as_str()) {
                (true, "escape") => {
                    self.overlays.confirm_discard = None;
                    cx.notify();
                }
                (true, "enter") => self.confirm_discard_close(window, cx),
                _ => {}
            }
            return;
        }
        if self.overlays.confirm_tree_delete.is_some() {
            cx.stop_propagation();
            match (plain, key.as_str()) {
                (true, "escape") => {
                    self.overlays.confirm_tree_delete = None;
                    cx.notify();
                }
                (true, "enter") => self.confirm_tree_deletion(cx),
                _ => {}
            }
            return;
        }
        if let Some(index) = self.overlays.confirm_delete {
            cx.stop_propagation();
            match (plain, key.as_str()) {
                (true, "escape") => {
                    self.overlays.confirm_delete = None;
                    cx.notify();
                }
                (true, "enter") => self.delete_space(index, window, cx),
                _ => {}
            }
            return;
        }
        if let Some((space, slug)) = self
            .overlays
            .confirm_subnote_delete
            .as_ref()
            .map(|pending| (pending.space, pending.slug.clone()))
        {
            cx.stop_propagation();
            match (plain, key.as_str()) {
                (true, "escape") => {
                    self.overlays.confirm_subnote_delete = None;
                    cx.notify();
                }
                (true, "enter") => self.delete_subnote(space, &slug, window, cx),
                _ => {}
            }
            return;
        }
        if let Some(roots) = self.overlays.confirm_project_delete.clone() {
            cx.stop_propagation();
            match (plain, key.as_str()) {
                (true, "escape") => {
                    self.overlays.confirm_project_delete = None;
                    cx.notify();
                }
                (true, "enter") => self.delete_projects(&roots, window, cx),
                _ => {}
            }
            return;
        }
        if self.overlays.pending_layout_replace.is_some() {
            cx.stop_propagation();
            match (plain, key.as_str()) {
                (true, "escape") => {
                    self.overlays.pending_layout_replace = None;
                    cx.notify();
                }
                (true, "enter") => self.confirm_pending_layout_replace(window, cx),
                _ => {}
            }
            return;
        }
        if self.overlays.pending_layout.is_some() {
            cx.stop_propagation();
            match (plain, key.as_str()) {
                (true, "escape") => {
                    self.overlays.pending_layout = None;
                    cx.notify();
                }
                (true, "enter") => self.confirm_pending_layout(window, cx),
                _ => {}
            }
            return;
        }
        // The settings dialog is a modal even though its controls hold their own focus:
        // Escape closes it and restores the preview from wherever the keyboard is.
        if plain && key == "escape" && self.overlays.settings_panel.is_some() {
            cx.stop_propagation();
            self.close_settings(window, cx);
            return;
        }
        if let Some(view) = self.overlays.markdown_conflict.clone() {
            cx.stop_propagation();
            match (plain, key.as_str()) {
                (true, "escape") => {
                    self.overlays.markdown_conflict = None;
                    cx.notify();
                }
                (true, "enter") => {
                    self.overlays.markdown_conflict = None;
                    view.update(cx, |view, cx| view.overwrite_conflict(cx));
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        if let Some(view) = self.overlays.code_conflict.clone() {
            cx.stop_propagation();
            match (plain, key.as_str()) {
                (true, "escape") => {
                    self.overlays.code_conflict = None;
                    cx.notify();
                }
                (true, "enter") => {
                    self.overlays.code_conflict = None;
                    view.update(cx, |view, cx| view.force_save(cx));
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        // Prompts with a focused text field keep their typing; Escape still closes them
        // when the field does not handle it first.
        if plain && key == "escape" && self.overlays.code_save.is_some() {
            cx.stop_propagation();
            self.cancel_code_save(cx);
        }
    }

    fn handle_window_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::shortcuts::is_chord(&event.keystroke, crate::shortcuts::FOCUS_TABS) {
            // The keymap's FocusTabStrip action moves focus.
            return;
        }
        let modifiers = &event.keystroke.modifiers;
        let plain = !modifiers.control && !modifiers.shift && !modifiers.alt && !modifiers.platform;
        if self.overlays.menu.is_some() {
            if !plain {
                return;
            }
            let key = event.keystroke.key.to_ascii_lowercase();
            match key.as_str() {
                "escape" => {
                    self.overlays.menu = None;
                    cx.notify();
                }
                "down" | "up" => {
                    if let Some(menu) = self.overlays.menu.as_mut()
                        && !menu.items.is_empty()
                    {
                        let count = menu.items.len();
                        menu.highlight = Some(match (menu.highlight, key.as_str()) {
                            (None, "down") => 0,
                            (None, _) => count - 1,
                            (Some(index), "down") => (index + 1) % count,
                            (Some(index), _) => (index + count - 1) % count,
                        });
                        cx.notify();
                    }
                }
                "enter" => {
                    if let Some(index) = self.overlays.menu.as_ref().and_then(|menu| menu.highlight)
                    {
                        self.run_menu(index, window, cx);
                    }
                }
                _ => {
                    self.overlays.menu = None;
                    cx.notify();
                }
            }
            cx.stop_propagation();
            return;
        }
        if self.switcher.visible {
            let key = event.keystroke.key.to_ascii_lowercase();
            if !plain {
                self.close_switcher(window, cx);
                cx.stop_propagation();
                return;
            }
            match key.as_str() {
                "down" => self.move_switcher_cursor(1, window, cx),
                "up" => self.move_switcher_cursor(-1, window, cx),
                "right" => self.leave_switcher_to_spaces(window, cx),
                "enter" => self.enter_switcher_cursor(window, cx),
                "left" => self.collapse_switcher_cursor(cx),
                "escape" => self.close_switcher(window, cx),
                _ => self.close_switcher(window, cx),
            }
            cx.stop_propagation();
            return;
        }
        if plain && event.keystroke.key.eq_ignore_ascii_case("escape") && self.tabs.new_tab_open {
            self.close_new_tab_menu(cx);
            cx.stop_propagation();
            return;
        }
        if self.content.tree.focused {
            if self.tree_handle_key(event, window, cx) {
                cx.stop_propagation();
                return;
            }
            if !plain {
                // Window chords such as Ctrl+Shift+P still reach their actions.
                return;
            }
            if self.content.tree_filter.is_none() {
                // A plain key the tree did not claim never falls through to the terminal.
                return;
            }
        }
        if !plain {
            return;
        }
        if self.tabs.sidebar_focus.is_some() {
            let key = event.keystroke.key.to_ascii_lowercase();
            match key.as_str() {
                "down" => self.move_sidebar_focus(1, window, cx),
                "up" => self.move_sidebar_focus(-1, window, cx),
                "left" => self.open_switcher_from_sidebar(window, cx),
                "right" | "enter" | "escape" => self.focus_content_from_sidebar(window, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        if !self.tabs.focus {
            return;
        }
        let key = event.keystroke.key.to_ascii_lowercase();
        match key.as_str() {
            "left" => self.cycle_tab_focus(-1, window, cx),
            "right" => self.cycle_tab_focus(1, window, cx),
            "down" | "enter" | "escape" => self.focus_content_from_tabs(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn dismiss_pointer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let had_menu = self.overlays.menu.take().is_some();
        let had_remotes = self.overlays.remotes_menu.take().is_some();
        let had_spaces = self.tabs.sidebar_focus.take().is_some();
        let had_tabs = std::mem::take(&mut self.tabs.focus);
        let had_tree = std::mem::take(&mut self.content.tree.focused);
        let had_picker = self.tabs.new_tab_open;
        self.close_new_tab_menu(cx);
        if self.switcher.visible {
            self.close_switcher(window, cx);
        } else if had_menu || had_remotes || had_spaces || had_tabs || had_tree || had_picker {
            cx.notify();
        }
    }

    pub(super) fn wire_window_events<E: InteractiveElement>(
        &self,
        root: E,
        cx: &mut Context<Self>,
    ) -> E {
        let root = self.wire_actions(root, cx);
        self.wire_pointer_events(root, cx)
    }

    /// Attach the window's action handlers to `root`.
    fn wire_actions<E: InteractiveElement>(&self, root: E, cx: &mut Context<Self>) -> E {
        root.on_action(cx.listener(|workspace, _: &NewTab, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.new_tab(window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &NewQuickshell, _, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.new_quickshell(cx);
        }))
        .on_action(cx.listener(|workspace, _: &ReopenTab, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.reopen_closed_tab(window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &CloseTab, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            if let Some(space) = workspace.spaces.active {
                let index = workspace.active_tab_of(space, cx);
                workspace.close_tab(index, window, cx);
            }
        }))
        .on_action(cx.listener(|workspace, _: &RenameTab, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            let Some(space) = workspace.spaces.active else {
                return;
            };
            let Some(entry) = workspace.space(space, cx) else {
                return;
            };
            let index = workspace.active_tab_of(space, cx);
            // The note tab names the space itself: renaming it edits the note's
            // permanent title, the way its context menu does.
            if entry.tabs.get(index).is_some_and(Tab::is_document) {
                workspace.rename_space(space, window, cx);
            } else {
                workspace.begin_rename(index, window, cx);
            }
        }))
        .on_action(cx.listener(|workspace, _: &RenameSpace, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            let Some(space) = workspace.spaces.active else {
                return;
            };
            workspace.rename_space(space, window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &ToggleDocument, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.toggle_document(window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &OpenFile, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.open_file_prompt(window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &FocusFileTree, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.focus_file_tree(window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &SearchWorkspace, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.open_search_prompt(window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &SplitRight, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.split(Axis::Horizontal, window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &SplitDown, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.split(Axis::Vertical, window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &ClosePane, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.close_pane(window, cx);
        }))
        .on_action(cx.listener(|workspace, action: &FocusPane, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.focus_pane_in(action.direction, window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &FocusTabStrip, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.focus_tab_strip(window, cx);
        }))
        .on_action(cx.listener(|workspace, action: &SelectTab, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.select_tab(action.index, window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &NextTab, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.cycle_tab(1, window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &PreviousTab, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.cycle_tab(-1, window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &ToggleSidebar, _, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.sidebar_visible = !workspace.sidebar_visible;
            cx.notify();
        }))
        .on_action(cx.listener(|workspace, _: &OpenProject, window, cx| {
            // The switcher's own chord toggles it closed, even though the switcher is a
            // blocking overlay for every other command.
            if workspace.shortcuts_blocked() && !workspace.switcher.visible {
                return;
            }
            workspace.toggle_switcher(window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &InsertSelection, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.insert_selection(window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &FindInNote, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.find_in_focused_pane(window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &ReplaceInNote, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.replace_in_focused_pane(window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &OpenPalette, window, cx| {
            // The chord toggles: pressed again while the palette is open, it closes.
            if workspace.overlays.palette.is_some() {
                workspace.close_palette(window, cx);
            } else if !workspace.shortcuts_blocked() {
                workspace.open_palette(window, cx);
            }
        }))
        .on_action(cx.listener(|workspace, _: &NextAttention, window, cx| {
            if workspace.shortcuts_blocked() {
                return;
            }
            workspace.next_attention(window, cx);
        }))
        .on_action(cx.listener(|workspace, _: &Quit, window, cx| {
            workspace.request_quit(window, cx);
        }))
        .on_action(
            cx.listener(|workspace, action: &RunPluginCommand, window, cx| {
                if workspace.shortcuts_blocked() {
                    return;
                }
                let (Ok(plugin), Ok(command)) = (
                    PluginId::new(&action.plugin),
                    CommandId::new(&action.command),
                ) else {
                    return;
                };
                workspace.dispatch_plugin_command(
                    plugin,
                    command,
                    serde_json::json!({}),
                    window,
                    cx,
                );
            }),
        )
        .on_action(cx.listener(|_, _: &ToggleFrameTimes, _window, _| {
            // GPUI draws its own frame times over the window: the layout, the
            // prepaint and the paint of every frame, with the slow ones named.
            #[cfg(feature = "profiling")]
            _window.cycle_debug_frame_overlay_mode();
        }))
    }

    /// Attach pointer, wheel, and key handlers to `root`.
    fn wire_pointer_events<E: InteractiveElement>(&self, root: E, cx: &mut Context<Self>) -> E {
        root.on_mouse_down(MouseButton::Left, {
            let dismiss = cx.entity();
            move |_, window, cx| {
                let workspace = dismiss.clone();
                workspace.update(cx, |workspace, cx| workspace.dismiss_pointer(window, cx));
            }
        })
        .on_mouse_down(MouseButton::Right, {
            let dismiss = cx.entity();
            move |_, window, cx| {
                let workspace = dismiss.clone();
                workspace.update(cx, |workspace, cx| workspace.dismiss_pointer(window, cx));
            }
        })
        .capture_key_down(cx.listener(|workspace, event: &KeyDownEvent, window, cx| {
            workspace.handle_modal_key(event, window, cx);
        }))
        .on_key_down(cx.listener(|workspace, event: &KeyDownEvent, window, cx| {
            workspace.handle_window_key(event, window, cx);
        }))
        .on_scroll(
            cx.listener(|workspace, _: &gpui_kit::ScrollEvent, window, cx| {
                if workspace.switcher.visible {
                    workspace.close_switcher(window, cx);
                }
            }),
        )
        .on_mouse_move(cx.listener(|workspace, event: &MouseMoveEvent, _, cx| {
            workspace.drag_split(event.position, cx);
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|workspace, _: &MouseUpEvent, _, cx| {
                workspace.end_drag(cx);
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|workspace, event: &MouseUpEvent, window, cx| {
                workspace.tab_drag_ended_outside(event.position, window, cx);
            }),
        )
        .on_mouse_exit(
            cx.listener(|workspace, event: &MouseExitEvent, window, cx| {
                workspace.pointer_left_the_window(event.position, window, cx);
            }),
        )
    }
}
