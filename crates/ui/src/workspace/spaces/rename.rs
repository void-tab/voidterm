//! Inline tab renaming and the path-space rename prompt.

use super::*;

use super::super::space_set::TerminalSpaces;

impl Workspace {
    /// Right click on a terminal tab: edit its title in place.
    pub(in crate::workspace) fn begin_rename(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let Some(tab) = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.tabs.get(index))
        else {
            return;
        };
        // The document tab is the space's file; it has no title of its own to rename.
        if tab.is_document() {
            return;
        }
        let current = tab.title(cx);
        let input = cx.new(|cx| InputState::new(window, cx).default_value(current));
        input.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        let events = cx.subscribe_in(
            &input,
            window,
            |workspace, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    workspace.commit_rename(window, cx);
                }
            },
        );
        self.tabs.renaming = Some(Rename {
            space,
            tab: index,
            input,
            _events: events,
        });
        cx.notify();
    }

    /// Enter or blur in the inline editor: the trimmed text becomes the tab's title.
    fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Take first: tearing the input down emits a Blur that must not commit a second time.
        let Some(rename) = self.tabs.renaming.take() else {
            return;
        };
        let title = rename.input.read(cx).value().trim().to_owned();
        if !title.is_empty() {
            let terminal = self
                .spaces
                .set
                .read(cx)
                .get(rename.space)
                .and_then(|entry| entry.tabs.get(rename.tab))
                .and_then(|tab| tab.terminals().into_iter().next());
            if let Some(terminal) = terminal {
                terminal.update(cx, |terminal, cx| {
                    terminal.set_user_title(Some(title.into()), cx);
                });
            }
        }
        self.focus_active_tab(window, cx);
        cx.notify();
    }

    /// Escape in the inline editor: the tab keeps the title it had.
    pub(in crate::workspace) fn cancel_rename(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.renaming.take().is_none() {
            return;
        }
        self.focus_active_tab(window, cx);
        cx.notify();
    }

    /// Open the prompt that renames a path space in the window's set or the app's
    /// terminal-mode set.
    pub(super) fn open_path_rename_prompt(
        &mut self,
        target: PathRenameTarget,
        current: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_overlays();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(current));
        let events = cx.subscribe_in(
            &input,
            window,
            |workspace, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => workspace.submit_path_rename(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        input.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        self.overlays.path_rename = Some(PathRenamePrompt {
            target,
            input,
            _events: events,
        });
        self.overlays.menu = None;
        cx.notify();
    }

    /// Enter in the path-space rename prompt: give the space the typed name.
    fn submit_path_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.overlays.path_rename.take() else {
            return;
        };
        let name = prompt.input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.overlays.path_rename = Some(prompt);
            cx.notify();
            return;
        }
        match prompt.target {
            PathRenameTarget::Space(id) => {
                let renamed = self.spaces.set.update(cx, |spaces, _| {
                    spaces
                        .iter_mut()
                        .find(|entry| entry.id == id)
                        .is_some_and(|entry| entry.rename_path(name.clone()))
                });
                if renamed {
                    self.persist_path_spaces(cx);
                    self.shared_spaces_changed(cx);
                }
            }
            PathRenameTarget::Terminal(id) => {
                if let Some(spaces) = TerminalSpaces::peek(cx) {
                    spaces.update(cx, |spaces, _| {
                        if let Some(entry) = spaces.iter_mut().find(|entry| entry.id == id) {
                            entry.rename_path(name);
                        }
                    });
                }
            }
        }
        self.focus_active_tab(window, cx);
        cx.notify();
    }

    /// Close the path-space rename prompt without changing the name.
    fn cancel_path_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.path_rename.take().is_some() {
            self.focus_active_tab(window, cx);
            cx.notify();
        }
    }

    /// The path-space rename prompt.
    pub(in crate::workspace) fn path_rename_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let prompt = self.overlays.path_rename.as_ref()?;
        let input = prompt.input.clone();
        let workspace = cx.entity();
        let on_cancel = {
            let workspace = workspace.clone();
            move |window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.cancel_path_rename(window, cx);
                });
            }
        };
        let on_backdrop = on_cancel.clone();
        let on_save = {
            let workspace = workspace.clone();
            move |window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.submit_path_rename(window, cx);
                });
            }
        };
        let heading = div()
            .text_size(px(12.0))
            .text_color(color(theme::muted()))
            .child("Rename path space");
        let field = div()
            .h(px(38.0))
            .px_3()
            .flex()
            .items_center()
            .border_1()
            .border_color(color(theme::border()))
            .rounded(px(theme::RADIUS))
            .child(
                Input::new(&input)
                    .appearance(false)
                    .bordered(false)
                    .h_full()
                    .w_full()
                    .text_size(px(theme::UI_SIZE)),
            );
        let hint = div()
            .text_size(px(11.0))
            .text_color(color(theme::dim()))
            .child("Enter saves, Escape closes");
        let card = div()
            .w(px(420.0))
            .max_w(relative(0.94))
            .rounded(px(theme::RADIUS))
            .bg(color(theme::surface()))
            .border_1()
            .border_color(color(theme::border()))
            .shadow_md()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    on_cancel(window, cx);
                }
            })
            .child(heading)
            .child(field)
            .child(hint)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap_2()
                    .child(Button::new("path-rename-cancel").label("Cancel").on_click({
                        let workspace = cx.entity();
                        move |_, window, cx| {
                            let workspace = workspace.clone();
                            workspace.update(cx, |workspace, cx| {
                                workspace.cancel_path_rename(window, cx);
                            });
                        }
                    }))
                    .child(
                        Button::new("path-rename-save")
                            .label("Save")
                            .on_click(move |_, window, cx| on_save(window, cx)),
                    ),
            );
        let card = crate::primitives::enter_rise(
            "path-rename-card",
            card,
            crate::primitives::ENTER_TRAVEL,
        );
        let overlay = div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(72.0))
            .bg(theme::overlay())
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                on_backdrop(window, cx);
            })
            .child(card);
        Some(crate::primitives::enter_backdrop("path-rename-backdrop", overlay).into_any_element())
    }
}
