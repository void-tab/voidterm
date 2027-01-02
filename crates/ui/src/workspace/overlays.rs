use super::*;

use super::code::human_size;
use super::files::file_name;
use super::menus::{ADD_REMOTE, CONFIGURE, NO_HOSTS, SHOW_HIDDEN, floating_menu};
use super::spaces::same_path;
use crate::primitives;

/// The width of a modal card.
const MODAL_WIDTH: f32 = 420.0;

/// The delete card is narrower than the other cards: it holds one short question, and the
/// wider card would only leave a band of empty surface around it.
const DELETE_MODAL_WIDTH: f32 = 400.0;

/// A modal's key handler: what a key press inside the card does.
pub(super) type KeyCallback = Rc<dyn Fn(&KeyDownEvent, &mut Window, &mut App)>;

/// The keyboard a modal answers, when it answers one at all.
pub(super) struct ModalKeys {
    /// The focus the card holds while the modal is up.
    pub(super) focus: FocusHandle,
    /// What a key press does.
    pub(super) on_key: KeyCallback,
}

/// The parts of a modal dialog.
pub(super) struct Modal {
    pub(super) icon: IconName,
    pub(super) width: f32,
    pub(super) title: SharedString,
    pub(super) meta: Option<SharedString>,
    pub(super) content: Vec<AnyElement>,
    pub(super) actions: Vec<AnyElement>,
    pub(super) backdrop: WindowCallback,
    pub(super) keys: Option<ModalKeys>,
}

/// A modal: the dimmed backdrop, the centred card, and the title and content inside it.
///
/// The card swallows the clicks that land on it, so the backdrop's action is the only way
/// a mouse press dismisses the dialog.
pub(super) fn modal(modal: Modal) -> AnyElement {
    let Modal {
        icon,
        width,
        title,
        meta,
        content,
        actions,
        backdrop,
        keys,
    } = modal;
    let card_id = format!("modal-card-{title}");
    let backdrop_id = format!("modal-backdrop-{title}");
    let mut card = primitives::dialog_card(width)
        .child(primitives::dialog_header(icon, title, meta))
        .children(content)
        .child(primitives::dialog_actions().children(actions));
    if let Some(ModalKeys { focus, on_key }) = keys {
        // The dialog holds the keyboard: the keys answer the question.
        card = card
            .track_focus(&focus)
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                on_key(event, window, cx);
            });
    }
    let card = primitives::enter_rise(card_id, card, primitives::ENTER_TRAVEL);
    let dialog = primitives::dialog_backdrop()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            backdrop(window, cx);
        })
        .child(card);
    primitives::enter_backdrop(backdrop_id, dialog).into_any_element()
}

impl Workspace {
    /// The unconnected-host dropdown. It floats over the window and never appends rows to
    /// the sidebar; connected remote spaces are the only Remotes rows. Its last row opens
    /// the settings page where the hosts live.
    pub(super) fn remotes_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let position = self.overlays.remotes_menu?;
        let show_hidden = self.overlays.remotes_show_hidden;
        let available: Vec<usize> = self
            .remotes
            .iter()
            .enumerate()
            .filter(|(_, remote)| !self.host_connected(&remote.id, cx))
            .filter(|(_, remote)| show_hidden || !remote.is_hidden())
            .map(|(index, _)| index)
            .collect();
        let hidden_count = self
            .remotes
            .iter()
            .filter(|remote| !self.host_connected(&remote.id, cx) && remote.is_hidden())
            .count();
        let mut items: Vec<MenuItem> = if available.is_empty() {
            let label = if self.remotes.is_empty() {
                "No remotes configured"
            } else if hidden_count > 0 && !show_hidden {
                "No visible unconnected remotes"
            } else {
                "No unconnected remotes"
            };
            vec![MenuItem {
                label: SharedString::from(label),
                icon: IconName::Info,
                action: NO_HOSTS,
                separator_before: false,
                shortcut: None,
            }]
        } else {
            available
                .into_iter()
                .map(|index| {
                    let remote = &self.remotes[index];
                    let label = if remote.name() == remote.alias() {
                        remote.name().to_owned()
                    } else {
                        format!("{} ({})", remote.name(), remote.alias())
                    };
                    MenuItem {
                        label: SharedString::from(label),
                        icon: if remote.is_hidden() {
                            IconName::EyeOff
                        } else {
                            IconName::SquareTerminal
                        },
                        action: index,
                        separator_before: false,
                        shortcut: None,
                    }
                })
                .collect()
        };
        if hidden_count > 0 || show_hidden {
            items.push(MenuItem {
                label: SharedString::from(if show_hidden {
                    "Hide hidden remotes".to_owned()
                } else {
                    format!("Show hidden ({hidden_count})")
                }),
                icon: if show_hidden {
                    IconName::EyeOff
                } else {
                    IconName::Eye
                },
                action: SHOW_HIDDEN,
                separator_before: true,
                shortcut: None,
            });
        }
        items.push(MenuItem {
            label: SharedString::from("Add remote…"),
            icon: IconName::Plus,
            action: ADD_REMOTE,
            separator_before: true,
            shortcut: None,
        });
        items.push(MenuItem {
            label: SharedString::from("Manage remotes…"),
            icon: IconName::Settings,
            action: CONFIGURE,
            separator_before: false,
            shortcut: None,
        });
        let workspace = cx.entity();
        let on_pick: PickCallback = Rc::new(move |index, window, cx| {
            if index == SHOW_HIDDEN {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.remotes_show_hidden =
                        !workspace.overlays.remotes_show_hidden;
                    cx.notify();
                });
                return;
            }
            if index != CONFIGURE && index != ADD_REMOTE && index != NO_HOSTS {
                let remote = workspace.read_with(cx, |workspace, _| {
                    workspace.remotes.get(index).map(|remote| remote.id.clone())
                });
                if let Some(remote) = remote {
                    workspace.update(cx, |workspace, cx| {
                        workspace.overlays.remotes_menu = None;
                        workspace.connect_remote(&remote, window, cx);
                    });
                }
                return;
            }
            workspace.update(cx, |workspace, cx| {
                workspace.overlays.remotes_menu = None;
                match index {
                    CONFIGURE => workspace.open_settings_at(SettingsSection::Remotes, window, cx),
                    ADD_REMOTE => workspace.open_add_remote_settings(window, cx),
                    _ => {}
                }
                cx.notify();
            });
        });
        Some(floating_menu(position, items, on_pick))
    }

    /// The dialog a plugin asked the user to answer.
    pub(super) fn plugin_dialog_overlay(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.overlays.plugin_dialog.take()?;
        match dialog {
            PluginDialog::Confirm {
                plugin,
                title,
                body,
                confirm_label,
                reply,
            } => {
                let cancel: WindowCallback = {
                    let workspace = cx.entity();
                    Rc::new(move |_, cx| {
                        workspace.update(cx, |workspace, cx| {
                            workspace.overlays.plugin_dialog = None;
                            cx.notify();
                        });
                    })
                };
                let confirm: WindowCallback = {
                    let workspace = cx.entity();
                    Rc::new(move |_window, cx| {
                        workspace.update(cx, |workspace, cx| {
                            workspace.overlays.plugin_dialog = None;
                            let _ = reply.send(true);
                            cx.notify();
                        });
                    })
                };
                let cancel_button = cancel.clone();
                let backdrop = cancel;
                let label = if confirm_label.is_empty() {
                    "OK".to_owned()
                } else {
                    confirm_label
                };
                let plugin_name = plugin.to_string();
                let text = div()
                    .line_height(px(19.0))
                    .text_size(px(12.5))
                    .text_color(color(theme::muted()))
                    .child(body);
                Some(modal(Modal {
                    icon: IconName::Puzzle,
                    width: MODAL_WIDTH,
                    title: title.into(),
                    meta: Some(SharedString::from(format!("asked by {plugin_name}"))),
                    content: vec![text.into_any_element()],
                    actions: vec![
                        primitives::tool_button("plugin-confirm-cancel")
                            .label("Cancel")
                            .secondary()
                            .on_click(move |_event, window, cx| cancel_button(window, cx))
                            .into_any_element(),
                        primitives::tool_button("plugin-confirm-ok")
                            .label(label)
                            .primary()
                            .on_click(move |_event, window, cx| confirm(window, cx))
                            .into_any_element(),
                    ],
                    backdrop,
                    keys: None,
                }))
            }
            PluginDialog::Prompt {
                plugin,
                title,
                fields,
                reply,
            } => {
                let cancel: WindowCallback = {
                    let workspace = cx.entity();
                    Rc::new(move |_, cx| {
                        workspace.update(cx, |workspace, cx| {
                            workspace.overlays.plugin_dialog = None;
                            cx.notify();
                        });
                    })
                };
                let submit: WindowCallback = {
                    let workspace = cx.entity();
                    let fields = fields.clone();
                    Rc::new(move |_window, cx| {
                        workspace.update(cx, |workspace, cx| {
                            let mut values = serde_json::Map::new();
                            for (name, input) in &fields {
                                values.insert(
                                    name.clone(),
                                    serde_json::Value::String(input.read(cx).value().to_string()),
                                );
                            }
                            workspace.overlays.plugin_dialog = None;
                            let _ = reply.send(Some(serde_json::Value::Object(values)));
                            cx.notify();
                        });
                    })
                };
                let cancel_button = cancel.clone();
                let backdrop = cancel;
                let plugin_name = plugin.to_string();
                let rows: Vec<AnyElement> = fields
                    .iter()
                    .map(|(name, input)| {
                        let input = input.clone();
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .child(primitives::eyebrow(name.to_uppercase()))
                            .child(
                                primitives::input_frame().w_full().child(
                                    div().flex_1().min_w_0().h_full().child(
                                        gpui_kit::component::input::Input::new(&input)
                                            .appearance(false)
                                            .bordered(false)
                                            .h_full()
                                            .text_size(px(theme::UI_SIZE)),
                                    ),
                                ),
                            )
                            .into_any_element()
                    })
                    .collect();
                Some(modal(Modal {
                    icon: IconName::Puzzle,
                    width: MODAL_WIDTH,
                    title: title.into(),
                    meta: Some(SharedString::from(format!("asked by {plugin_name}"))),
                    content: rows,
                    actions: vec![
                        primitives::tool_button("plugin-prompt-cancel")
                            .label("Cancel")
                            .secondary()
                            .on_click(move |_event, window, cx| cancel_button(window, cx))
                            .into_any_element(),
                        primitives::tool_button("plugin-prompt-submit")
                            .label("Submit")
                            .primary()
                            .on_click(move |_event, window, cx| submit(window, cx))
                            .into_any_element(),
                    ],
                    backdrop,
                    keys: None,
                }))
            }
        }
    }

    /// The warning, before a file too big for the window takes the window with it.
    pub(super) fn large_file_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let large = self.overlays.large_file.as_ref()?;
        let name = file_name(&large.path);
        let size = human_size(large.bytes);
        let focus = large.focus.clone();

        let cancel: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.cancel_large_file(window, cx);
                });
            })
        };
        let confirm: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_large_file(window, cx);
                });
            })
        };
        let cancel_button = cancel.clone();
        let backdrop = cancel.clone();
        let on_cancel = cancel.clone();
        let on_confirm = confirm.clone();

        let on_key: KeyCallback =
            Rc::new(
                move |event: &KeyDownEvent, window, cx| match event.keystroke.key.as_str() {
                    "escape" => on_cancel(window, cx),
                    "enter" => on_confirm(window, cx),
                    _ => {}
                },
            );
        let text = div()
            .line_height(px(19.0))
            .text_size(px(12.5))
            .text_color(color(theme::muted()))
            .child(format!(
                "It is {size}. The editor builds the file on the window's thread, so the window may freeze while it opens."
            ));

        Some(modal(Modal {
            icon: IconName::CircleAlert,
            width: MODAL_WIDTH,
            title: format!("Open \u{201c}{name}\u{201d}?").into(),
            meta: None,
            content: vec![text.into_any_element()],
            actions: vec![
                primitives::tool_button("large-file-cancel")
                    .label("Cancel")
                    .secondary()
                    .on_click(move |_event, window, cx| cancel_button(window, cx))
                    .into_any_element(),
                primitives::tool_button("large-file-open")
                    .warning()
                    .label("Open anyway")
                    .on_click(move |_event, window, cx| confirm(window, cx))
                    .into_any_element(),
            ],
            backdrop,
            keys: Some(ModalKeys { focus, on_key }),
        }))
    }

    /// The prompt that asks where an untitled code buffer is saved.
    pub(super) fn code_save_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let prompt = self.overlays.code_save.as_ref()?;
        let input = prompt.input.clone();
        let root = prompt.root.clone();
        let error = prompt.error.clone();
        let cancel: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| workspace.cancel_code_save(cx));
            })
        };
        let cancel_button = cancel.clone();
        let backdrop = cancel.clone();
        let submit: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.submit_code_save(window, cx);
                });
            })
        };
        let submit_button = submit.clone();
        let on_key: KeyCallback = Rc::new(move |event, window, cx| {
            if event.keystroke.key == "escape" {
                cancel(window, cx);
            }
        });
        let field = div()
            .h(px(38.0))
            .px_3()
            .flex()
            .items_center()
            .border_1()
            .border_color(color(theme::border()))
            .rounded(px(theme::RADIUS))
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                on_key(event, window, cx);
            })
            .child(
                gpui_kit::component::input::Input::new(&input)
                    .appearance(false)
                    .bordered(false)
                    .h_full()
                    .w_full()
                    .text_size(px(theme::UI_SIZE)),
            );
        let mut content = vec![
            field.into_any_element(),
            div()
                .text_size(px(11.0))
                .text_color(color(theme::dim()))
                .child(SharedString::from(format!(
                    "Saved in {}. Enter saves, Escape leaves it untitled.",
                    display_path(&root)
                )))
                .into_any_element(),
        ];
        if let Some(error) = error {
            content.push(
                div()
                    .text_size(px(11.0))
                    .text_color(color(theme::error()))
                    .child(error)
                    .into_any_element(),
            );
        }
        let _ = window;
        Some(modal(Modal {
            icon: IconName::FilePlus,
            width: MODAL_WIDTH,
            title: "Save as".into(),
            meta: None,
            content,
            actions: vec![
                primitives::tool_button("code-save-cancel")
                    .label("Cancel")
                    .secondary()
                    .on_click(move |_event, window, cx| cancel_button(window, cx))
                    .into_any_element(),
                primitives::tool_button("code-save-submit")
                    .label("Save")
                    .primary()
                    .on_click(move |_event, window, cx| submit_button(window, cx))
                    .into_any_element(),
            ],
            backdrop,
            keys: None,
        }))
    }

    /// The confirmation before a multi-line paste reaches a program without bracketed
    /// paste: each line would be submitted as a command.
    pub(super) fn confirm_paste_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let lines = self.overlays.confirm_paste.as_ref()?.lines;
        let cancel: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.confirm_paste = None;
                    cx.notify();
                });
            })
        };
        let cancel_button = cancel.clone();
        let backdrop = cancel;
        let confirm: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    if let Some(pending) = workspace.overlays.confirm_paste.take() {
                        pending.terminal.update(cx, |terminal, cx| {
                            terminal.paste_contents(pending.contents, cx);
                        });
                    }
                    cx.notify();
                });
            })
        };
        let body = format!(
            "The clipboard holds {lines} lines. The program has not enabled bracketed paste, so pasted newlines would run as commands."
        );
        let text = div()
            .line_height(px(19.0))
            .text_size(px(12.5))
            .text_color(color(theme::muted()))
            .child(body);
        Some(modal(Modal {
            icon: IconName::CircleAlert,
            width: MODAL_WIDTH,
            title: "Paste multiple lines?".into(),
            meta: None,
            content: vec![text.into_any_element()],
            actions: vec![
                primitives::tool_button("paste-cancel")
                    .label("Cancel")
                    .secondary()
                    .on_click(move |_event, window, cx| cancel_button(window, cx))
                    .into_any_element(),
                primitives::tool_button("paste-confirm")
                    .label("Paste")
                    .danger()
                    .on_click(move |_event, window, cx| confirm(window, cx))
                    .into_any_element(),
            ],
            backdrop,
            keys: None,
        }))
    }

    /// The confirmation before overwriting a file that changed on disk under edits.
    pub(super) fn code_conflict_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = self.overlays.code_conflict.clone()?;
        let name = view.read(cx).name();
        let workspace = cx.entity();
        let cancel: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.code_conflict = None;
                    cx.notify();
                });
            })
        };
        let cancel_button = cancel.clone();
        let backdrop = cancel;
        let confirm: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.code_conflict = None;
                    view.update(cx, |view, cx| view.force_save(cx));
                    cx.notify();
                });
            })
        };
        let body = format!(
            "\u{201c}{name}\u{201d} changed on disk since it was opened. Saving will replace the version on disk with this buffer."
        );
        let text = div()
            .line_height(px(19.0))
            .text_size(px(12.5))
            .text_color(color(theme::muted()))
            .child(body);
        Some(modal(Modal {
            icon: IconName::CircleAlert,
            width: MODAL_WIDTH,
            title: "Overwrite the changed file?".into(),
            meta: None,
            content: vec![text.into_any_element()],
            actions: vec![
                primitives::tool_button("code-conflict-cancel")
                    .label("Cancel")
                    .secondary()
                    .on_click(move |_event, window, cx| cancel_button(window, cx))
                    .into_any_element(),
                primitives::tool_button("code-conflict-overwrite")
                    .label("Overwrite")
                    .danger()
                    .on_click(move |_event, window, cx| confirm(window, cx))
                    .into_any_element(),
            ],
            backdrop,
            keys: None,
        }))
    }

    /// The warning before overwriting a Markdown file that changed on disk while edits were
    /// pending, with the choice to reload the disk version instead.
    pub(super) fn markdown_conflict_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = self.overlays.markdown_conflict.clone()?;
        let name = view.read(cx).name();
        let workspace = cx.entity();
        let cancel: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.markdown_conflict = None;
                    cx.notify();
                });
            })
        };
        let cancel_button = cancel.clone();
        let backdrop = cancel;
        let reload_view = view.clone();
        let reload: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.markdown_conflict = None;
                    reload_view.update(cx, |view, cx| view.reload_conflict(cx));
                    cx.notify();
                });
            })
        };
        let reload_button = reload;
        let confirm: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.markdown_conflict = None;
                    view.update(cx, |view, cx| view.overwrite_conflict(cx));
                    cx.notify();
                });
            })
        };
        let body = format!(
            "\u{201c}{name}\u{201d} changed on disk while this buffer had edits waiting to be saved. Saving will replace the version on disk; reloading discards these edits."
        );
        let text = div()
            .line_height(px(19.0))
            .text_size(px(12.5))
            .text_color(color(theme::muted()))
            .child(body);
        Some(modal(Modal {
            icon: IconName::CircleAlert,
            width: MODAL_WIDTH,
            title: "Overwrite the changed file?".into(),
            meta: None,
            content: vec![text.into_any_element()],
            actions: vec![
                primitives::tool_button("markdown-conflict-cancel")
                    .label("Cancel")
                    .secondary()
                    .on_click(move |_event, window, cx| cancel_button(window, cx))
                    .into_any_element(),
                primitives::tool_button("markdown-conflict-reload")
                    .label("Reload from disk")
                    .secondary()
                    .on_click(move |_event, window, cx| reload_button(window, cx))
                    .into_any_element(),
                primitives::tool_button("markdown-conflict-overwrite")
                    .label("Overwrite")
                    .danger()
                    .on_click(move |_event, window, cx| confirm(window, cx))
                    .into_any_element(),
            ],
            backdrop,
            keys: None,
        }))
    }

    /// The confirmation before quitting with unsaved edits open.
    pub(super) fn confirm_quit_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.overlays.confirm_quit {
            return None;
        }
        let cancel: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.confirm_quit = false;
                    cx.notify();
                });
            })
        };
        let cancel_button = cancel.clone();
        let backdrop = cancel.clone();
        let confirm: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| workspace.finish_quit(cx));
            })
        };
        let text = div()
            .line_height(px(19.0))
            .text_size(px(12.5))
            .text_color(color(theme::muted()))
            .child("Open tabs have edits that were never saved. Quitting discards them.");
        Some(modal(Modal {
            icon: IconName::FileText,
            width: DELETE_MODAL_WIDTH,
            title: "Quit with unsaved changes?".into(),
            meta: None,
            content: vec![text.into_any_element()],
            actions: vec![
                primitives::tool_button("quit-cancel")
                    .label("Cancel")
                    .secondary()
                    .on_click(move |_event, window, cx| cancel_button(window, cx))
                    .into_any_element(),
                primitives::tool_button("quit-confirm")
                    .danger()
                    .label("Quit anyway")
                    .on_click(move |_event, window, cx| confirm(window, cx))
                    .into_any_element(),
            ],
            backdrop,
            keys: None,
        }))
    }

    /// The confirmation before closing an untitled buffer with unsaved edits.
    pub(super) fn discard_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pending = self.overlays.confirm_discard.as_ref()?;
        let (dirty, running_job) = (pending.dirty, pending.running_job);
        let cancel: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.confirm_discard = None;
                    cx.notify();
                });
            })
        };
        let cancel_button = cancel.clone();
        let backdrop = cancel.clone();
        let confirm: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.confirm_discard_close(window, cx);
                });
            })
        };
        let (title, body, confirm_label, icon) = match (dirty, running_job) {
            (true, true) => (
                "Close with unsaved changes and a running job?",
                "Unsaved edits will be discarded and the running program will be stopped.",
                "Close anyway",
                IconName::FileText,
            ),
            (true, false) => (
                "Discard unsaved file?",
                "Untitled has edits that were never saved. Closing it discards them.",
                "Discard",
                IconName::FileText,
            ),
            (false, true) => (
                "Close running terminal?",
                "A program is still running in this terminal. Closing it stops that program.",
                "Close anyway",
                IconName::Terminal,
            ),
            (false, false) => return None,
        };
        let text = div()
            .line_height(px(19.0))
            .text_size(px(12.5))
            .text_color(color(theme::muted()))
            .child(body);
        Some(modal(Modal {
            icon,
            width: DELETE_MODAL_WIDTH,
            title: title.into(),
            meta: None,
            content: vec![text.into_any_element()],
            actions: vec![
                primitives::tool_button("discard-cancel")
                    .label("Cancel")
                    .secondary()
                    .on_click(move |_event, window, cx| cancel_button(window, cx))
                    .into_any_element(),
                primitives::tool_button("discard-confirm")
                    .danger()
                    .label(confirm_label)
                    .on_click(move |_event, window, cx| confirm(window, cx))
                    .into_any_element(),
            ],
            backdrop,
            keys: None,
        }))
    }

    /// The delete confirmation, before a subnote's Markdown moves to the trash.
    pub(super) fn delete_subnote_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (space, slug) = {
            let pending = self.overlays.confirm_subnote_delete.as_ref()?;
            (pending.space, pending.slug.clone())
        };
        let name = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.subnote(&slug))
            .map(|note| note.name.clone())?;
        let cancel: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.confirm_subnote_delete = None;
                    cx.notify();
                });
            })
        };
        let cancel_button = cancel.clone();
        let backdrop = cancel.clone();
        let confirm_slug = slug.clone();
        let confirm: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.delete_subnote(space, &confirm_slug, window, cx);
                });
            })
        };
        let body =
            "Its Markdown file moves to .voidterm/trash in the project folder, and its tabs close.";
        let text = div()
            .line_height(px(19.0))
            .text_size(px(12.5))
            .text_color(color(theme::muted()))
            .child(body);
        Some(modal(Modal {
            icon: IconName::Trash,
            width: DELETE_MODAL_WIDTH,
            title: format!("Delete \u{201c}{name}\u{201d}?").into(),
            meta: None,
            content: vec![text.into_any_element()],
            actions: vec![
                primitives::tool_button("delete-subnote-cancel")
                    .label("Cancel")
                    .secondary()
                    .on_click(move |_event, window, cx| cancel_button(window, cx))
                    .into_any_element(),
                primitives::tool_button("delete-subnote-confirm")
                    .danger()
                    .label("Delete")
                    .on_click(move |_event, window, cx| confirm(window, cx))
                    .into_any_element(),
            ],
            backdrop,
            keys: None,
        }))
    }

    /// The delete confirmation, before projects leave the switcher and their data moves
    /// to the projects folder's trash.
    pub(super) fn delete_project_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let roots = self.overlays.confirm_project_delete.clone()?;
        if roots.is_empty() {
            return None;
        }
        let single = roots.len() == 1;
        let remote_name = single.then(|| roots.first()).flatten().and_then(|root| {
            let (remote_id, remote_root) = self.remote_project_for_root(root)?;
            self.remote_projects_store
                .projects
                .iter()
                .find(|project| {
                    project.remote_id == remote_id.as_str() && project.root == remote_root
                })
                .map(|project| project.name.clone())
                .or(Some(remote_root))
        });
        let name = remote_name.clone().unwrap_or_else(|| {
            roots
                .first()
                .and_then(|root| root.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| {
                    roots
                        .first()
                        .map(|root| root.display().to_string())
                        .unwrap_or_default()
                })
        });
        let owns_data: Vec<bool> = roots
            .iter()
            .map(|root| {
                let data_dir = self.settings.store().data_dir(root);
                let root_key = root.canonicalize().unwrap_or_else(|_| root.clone());
                let data_key = data_dir.canonicalize().unwrap_or(data_dir);
                data_key.is_dir()
                    && !same_path(&data_key, &root_key)
                    && !root_key.starts_with(&data_key)
            })
            .collect();
        let title = if remote_name.is_some() {
            format!("Delete remote project \u{201c}{name}\u{201d}?")
        } else if single {
            format!("Delete \u{201c}{name}\u{201d}?")
        } else {
            format!("Delete {} projects?", roots.len())
        };
        let body = if remote_name.is_some() {
            "It leaves the projects list here and its local mirror and notes data are removed. Nothing on the remote host is deleted."
        } else if single && owns_data[0] {
            "Its notes and settings move to the projects folder's trash. The working folder stays where it is."
        } else if single {
            "It leaves the project list. The working folder and its files stay where they are."
        } else if owns_data.iter().any(|owns| *owns) {
            "Project data in the projects folder moves to its trash. The working folders and their files stay where they are."
        } else {
            "They leave the project list. The working folders and their files stay where they are."
        };

        let cancel: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.confirm_project_delete = None;
                    cx.notify();
                });
            })
        };
        let cancel_button = cancel.clone();
        let backdrop = cancel.clone();
        let confirm: WindowCallback = {
            let workspace = cx.entity();
            let roots = roots.clone();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.delete_projects(&roots, window, cx);
                });
            })
        };

        let text = div()
            .line_height(px(19.0))
            .text_size(px(12.5))
            .text_color(color(theme::muted()))
            .child(body);

        Some(modal(Modal {
            icon: IconName::Trash,
            width: DELETE_MODAL_WIDTH,
            title: title.into(),
            meta: None,
            content: vec![text.into_any_element()],
            actions: vec![
                primitives::tool_button("delete-project-cancel")
                    .label("Cancel")
                    .secondary()
                    .on_click(move |_event, window, cx| cancel_button(window, cx))
                    .into_any_element(),
                primitives::tool_button("delete-project-confirm")
                    .danger()
                    .label("Delete")
                    .on_click(move |_event, window, cx| confirm(window, cx))
                    .into_any_element(),
            ],
            backdrop,
            keys: None,
        }))
    }

    /// The delete confirmation, before a space's Markdown leaves the sidebar.
    pub(super) fn delete_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let index = self.overlays.confirm_delete?;
        let entry = self.space(index, cx)?;
        let topical = entry.is_topical();
        let remote = entry.is_remote();
        let name = entry.name().to_owned();
        let (heading, body, confirm_label) = if topical {
            (
                format!("Delete \u{201c}{name}\u{201d}?"),
                "Its Markdown file moves to .voidterm/trash in the project folder, and its terminal tabs close.",
                "Delete",
            )
        } else if remote {
            (
                format!("Delete \u{201c}{name}\u{201d}?"),
                "Its terminal tabs close and the host connection is released. Nothing on the remote host is deleted.",
                "Delete",
            )
        } else {
            (
                format!("Close \u{201c}{name}\u{201d}?"),
                "Its terminal tabs close. Nothing on disk is deleted.",
                "Close",
            )
        };

        let cancel: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.confirm_delete = None;
                    cx.notify();
                });
            })
        };
        let cancel_button = cancel.clone();
        let backdrop = cancel.clone();
        let confirm: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.delete_space(index, window, cx);
                });
            })
        };

        let text = div()
            .line_height(px(19.0))
            .text_size(px(12.5))
            .text_color(color(theme::muted()))
            .child(body);

        Some(modal(Modal {
            icon: IconName::Trash,
            width: DELETE_MODAL_WIDTH,
            title: heading.into(),
            meta: None,
            content: vec![text.into_any_element()],
            actions: vec![
                primitives::tool_button("delete-cancel")
                    .label("Cancel")
                    .secondary()
                    .on_click(move |_event, window, cx| cancel_button(window, cx))
                    .into_any_element(),
                primitives::tool_button("delete-confirm")
                    .danger()
                    .label(confirm_label)
                    .on_click(move |_event, window, cx| confirm(window, cx))
                    .into_any_element(),
            ],
            backdrop,
            keys: None,
        }))
    }
}
