//! The settings state and the actions that drive it: opening the dialog on a section, the
//! draft the pages edit, saving it, restoring the palette on Cancel, taking a save made by
//! another window, and the callbacks the pages and footer share.

use super::super::*;

use super::super::variables::{
    VariableAddAction, VariableKindAction, VariableRemoveAction, VariableSetAction,
};
use super::super::window::is_dark_appearance;

use plugin::variables::VariableKind;

impl Workspace {
    pub(in crate::workspace) fn open_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings_at(SettingsSection::Look, window, cx);
    }

    /// Open the settings dialog on a section. The caller names the page the user asked
    /// for, so the dialog opens where the question is answered.
    pub(in crate::workspace) fn open_settings_at(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_overlays();
        let value = SharedString::from(display_path(&self.settings.projects_dir));
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
        input.update(cx, |input, cx| input.focus(window, cx));
        // The footer only appears while the draft differs from the saved settings, so a typed
        // path has to repaint the dialog.
        let input_change = cx.subscribe(&input, |workspace, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(panel) = workspace.overlays.settings_panel.as_mut() {
                    panel.error = None;
                }
                cx.notify();
            }
        });

        let percent = (self.settings.theme.chrome_opacity * 100.0).round();
        let opacity = cx.new(|_| {
            SliderState::new()
                .min(theme::MIN_CHROME_OPACITY * 100.0)
                .max(100.0)
                .step(5.0)
                .default_value(percent)
        });
        // The terminal's text size is a draft like the theme: the panes take it as it
        // moves, and only a saved dialog keeps it.
        let size = crate::terminal_view::zoom::font_size();
        let font_size = cx.new(|_| {
            SliderState::new()
                .min(crate::terminal_view::zoom::MIN_FONT_SIZE)
                .max(crate::terminal_view::zoom::MAX_FONT_SIZE)
                .step(1.0)
                .default_value(size)
        });
        let workspace = cx.entity();
        let font_size_change = window.subscribe(&font_size, cx, move |_, event, _, cx| {
            let SliderEvent::Change(value) = event else {
                return;
            };
            let size = value.end();
            workspace.update(cx, |workspace, cx| {
                let Some(panel) = workspace.overlays.settings_panel.as_mut() else {
                    return;
                };
                panel.font_size_value = size;
                crate::terminal_view::zoom::set(size);
                cx.notify();
            });
        });
        let workspace = cx.entity();
        let opacity_change = window.subscribe(&opacity, cx, move |_, event, window, cx| {
            let SliderEvent::Change(value) = event else {
                return;
            };
            let percent = value.end();
            workspace.update(cx, |workspace, cx| {
                let Some(panel) = workspace.overlays.settings_panel.as_mut() else {
                    return;
                };
                panel.opacity_percent = percent;
                panel.theme.chrome_opacity =
                    (percent / 100.0).clamp(theme::MIN_CHROME_OPACITY, 1.0);
                workspace.preview_theme(window, cx);
            });
        });
        // The name of a new variable is typed into a field of its own, next to the
        // kind it is given.
        let new_variable_name =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::from("name")));
        let remote_field = |window: &mut Window, cx: &mut Context<Workspace>, placeholder: &str| {
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::from(placeholder)))
        };
        let remote_form = RemoteFormState {
            editing: None,
            name: remote_field(window, cx, "build-box"),
            host: remote_field(window, cx, "build.example.com"),
            user: remote_field(window, cx, "deploy"),
            port: remote_field(window, cx, "2222"),
            identity_file: remote_field(window, cx, "~/.ssh/build"),
            proxy_jump: remote_field(window, cx, "bastion"),
            ssh_args: remote_field(window, cx, ""),
            error: None,
        };
        self.overlays.settings_panel = Some(SettingsPanel {
            section,
            projects_dir: input,
            theme: self.settings.theme.clone(),
            previous_theme: self.settings.theme.clone(),
            system_dark: is_dark_appearance(window.appearance()),
            opacity,
            opacity_percent: percent,
            font_size,
            font_size_value: size,
            previous_font_size: size,
            error: None,
            scroll: ScrollHandle::new(),
            variables: Arc::clone(&self.variables),
            variable_inputs: HashMap::new(),
            variable_inputs_events: Vec::new(),
            new_variable_name: Some(new_variable_name),
            new_variable_kind: VariableKind::String,
            variable_error: None,
            remote_form,
            _opacity_change: opacity_change,
            _font_size_change: font_size_change,
            _input_change: input_change,
        });
        // The editors of the variables that take text are made when the page opens.
        self.sync_variable_inputs(window, cx);
        cx.notify();
    }

    fn save_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.overlays.settings_panel.as_ref() else {
            return;
        };
        let value = panel.projects_dir.read(cx).value().to_string();
        let projects_dir = expand_tilde(Path::new(value.trim()));
        if projects_dir.as_os_str().is_empty() {
            if let Some(panel) = self.overlays.settings_panel.as_mut() {
                panel.error = Some(SharedString::from("Enter a projects folder."));
            }
            cx.notify();
            return;
        }
        let theme = panel.theme.clone();
        let next = Settings {
            projects_dir,
            recent_projects: self.settings.recent_projects.clone(),
            theme,
            terminal_font_size: panel.font_size_value,
            terminal_shell: self.settings.terminal_shell.clone(),
            terminal_scrollback_lines: self.settings.terminal_scrollback_lines,
            terminal_cursor_style: self.settings.terminal_cursor_style,
            terminal_cursor_blink: self.settings.terminal_cursor_blink,
            terminal_copy_on_select: self.settings.terminal_copy_on_select,
            window: self.settings.window,
            keybindings: self.settings.keybindings.clone(),
        };
        match next.save() {
            Ok(()) => {
                let theme = next.theme.resolve(is_dark_appearance(window.appearance()));
                self.settings = next;
                self.overlays.settings_panel = None;
                // The config file is the app's, so the other windows take the copy it now
                // holds: a window left with the old one resolves the old palette when the
                // compositor's appearance changes, which turns the theme back for all of them.
                let settings = self.settings.clone();
                for (_, workspace) in
                    super::super::window::other_window_workspaces(window.window_handle(), cx)
                {
                    workspace.update(cx, |workspace, cx| {
                        workspace.adopt_settings(settings.clone());
                        cx.notify();
                    });
                }
                let palette_name = serde_json::to_value(self.settings.theme.dark)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_else(|| format!("{:?}", self.settings.theme.dark));
                self.apply_palette(theme, window, cx);
                let dark = !theme::is_light();
                self.publish(auto::Event::ThemeChanged {
                    name: palette_name,
                    dark,
                });
                self.publish(auto::Event::SettingsChanged {
                    key: "config".to_owned(),
                });
            }
            Err(error) => {
                tracing::error!(%error, "settings: could not save");
                if let Some(panel) = self.overlays.settings_panel.as_mut() {
                    panel.error = Some(SharedString::from(format!(
                        "Could not save {}: {error}",
                        display_path(&Settings::config_path())
                    )));
                }
            }
        }
        cx.notify();
    }

    /// Apply the dialog's draft theme to the whole window without saving it. Cancel restores
    /// `previous_theme`.
    fn preview_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.overlays.settings_panel.as_mut() else {
            return;
        };
        let theme = panel.theme.resolve(panel.system_dark);
        panel.error = None;
        self.apply_palette(theme, window, cx);
        cx.notify();
    }

    /// Close the settings dialog, restoring the theme and the terminal size it opened with.
    pub(in crate::workspace) fn close_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.overlays.settings_panel.take() else {
            return;
        };
        crate::terminal_view::zoom::set(panel.previous_font_size);
        let theme = panel.previous_theme.resolve(panel.system_dark);
        self.apply_palette(theme, window, cx);
        cx.notify();
    }

    /// Repaint after the compositor's light/dark preference changed.
    pub(in crate::workspace) fn system_appearance_changed(
        &mut self,
        system_dark: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let appearance = if let Some(panel) = self.overlays.settings_panel.as_mut() {
            panel.system_dark = system_dark;
            panel.theme.appearance
        } else {
            self.settings.theme.appearance
        };
        if appearance != Appearance::System {
            cx.notify();
        } else if self.overlays.settings_panel.is_some() {
            self.preview_theme(window, cx);
        } else {
            let theme = self.settings.theme.resolve(system_dark);
            self.apply_palette(theme, window, cx);
            cx.notify();
        }
    }

    /// Take the settings another window just saved.
    pub(in crate::workspace) fn adopt_settings(&mut self, settings: Settings) {
        self.settings = settings;
        // A dialog open here keeps its draft; Cancel now restores the palette the file
        // holds instead of the one before the save.
        if let Some(panel) = self.overlays.settings_panel.as_mut() {
            panel.previous_theme = self.settings.theme.clone();
        }
    }

    /// The callbacks the dialog's pages and footer share.
    pub(super) fn settings_actions(cx: &mut Context<Self>) -> SettingsActions {
        let workspace = cx.entity();
        let close: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| workspace.close_settings(window, cx));
            })
        };
        let save: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| workspace.save_settings(window, cx));
            })
        };
        let select_section: SectionCallback = {
            let workspace = workspace.clone();
            Rc::new(move |section, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    if let Some(panel) = workspace.overlays.settings_panel.as_mut() {
                        panel.section = section;
                        panel.scroll.set_offset(point(px(0.0), px(0.0)));
                    }
                    // A plugin may have declared a variable while another page was open.
                    if section == SettingsSection::Variables {
                        workspace.sync_variable_inputs(window, cx);
                    }
                    cx.notify();
                });
            })
        };
        let set_appearance: AppearanceCallback = {
            let workspace = workspace.clone();
            Rc::new(move |appearance, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    if let Some(panel) = workspace.overlays.settings_panel.as_mut() {
                        panel.theme.appearance = appearance;
                    }
                    workspace.preview_theme(window, cx);
                });
            })
        };
        // Picking a card commits that row: the appearance follows the row the user chose, so
        // the click always shows the palette it names.
        let pick_preset: PresetCallback = {
            let workspace = workspace.clone();
            Rc::new(move |is_dark, preset, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    if let Some(panel) = workspace.overlays.settings_panel.as_mut() {
                        if is_dark {
                            panel.theme.dark = preset;
                            panel.theme.appearance = Appearance::Dark;
                        } else {
                            panel.theme.light = preset;
                            panel.theme.appearance = Appearance::Light;
                        }
                    }
                    workspace.preview_theme(window, cx);
                });
            })
        };
        let toggle_blur: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| {
                    if let Some(panel) = workspace.overlays.settings_panel.as_mut() {
                        panel.theme.blur = !panel.theme.blur;
                    }
                    workspace.preview_theme(window, cx);
                });
            })
        };
        let on_approve: PluginApproveCallback = {
            let workspace = workspace.clone();
            Rc::new(move |plugin, _window, cx| {
                workspace.update(cx, |workspace, cx| workspace.approve_plugin(plugin, cx));
            })
        };
        let on_toggle: PluginToggleCallback = {
            let workspace = workspace.clone();
            Rc::new(move |plugin, enabled, _window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.toggle_plugin(plugin, enabled, cx)
                });
            })
        };
        let on_reload: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |_window, cx| {
                workspace.update(cx, |workspace, cx| workspace.reload_remotes(cx));
            })
        };
        let connect_remote: RemoteCallback = {
            let workspace = workspace.clone();
            Rc::new(move |id, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.close_settings(window, cx);
                    workspace.connect_remote(&id, window, cx);
                });
            })
        };
        let toggle_remote: RemoteCallback = {
            let workspace = workspace.clone();
            Rc::new(move |id, _window, cx| {
                workspace.update(cx, |workspace, cx| workspace.toggle_remote_hidden(&id, cx));
            })
        };
        let edit_remote: RemoteCallback = {
            let workspace = workspace.clone();
            Rc::new(move |id, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.edit_stored_remote(&id, window, cx)
                });
            })
        };
        let delete_remote: RemoteCallback = {
            let workspace = workspace.clone();
            Rc::new(move |id, _window, cx| {
                workspace.update(cx, |workspace, cx| workspace.delete_stored_remote(&id, cx));
            })
        };
        let save_remote_form: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| workspace.submit_remote_form(window, cx));
            })
        };
        let reset_remote_form: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| workspace.reset_remote_form(window, cx));
            })
        };
        let set_variable: VariableSetAction = {
            let workspace = workspace.clone();
            Rc::new(move |name, value, _window, cx| {
                workspace.update(cx, |workspace, _cx| {
                    workspace.set_variable_value(&name, value);
                });
            })
        };
        let remove_variable: VariableRemoveAction = {
            let workspace = workspace.clone();
            Rc::new(move |name, _window, cx| {
                workspace.update(cx, |workspace, _cx| {
                    workspace.remove_variable(&name);
                });
            })
        };
        let add_variable: VariableAddAction = {
            let workspace = workspace.clone();
            Rc::new(move |name, kind, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.add_variable(&name, kind, window, cx);
                });
            })
        };
        let choose_variable_kind: VariableKindAction = {
            let workspace = workspace.clone();
            Rc::new(move |kind, _window, cx| {
                workspace.update(cx, |workspace, _cx| {
                    if let Some(panel) = workspace.overlays.settings_panel.as_mut() {
                        panel.new_variable_kind = kind;
                    }
                });
            })
        };
        SettingsActions {
            close,
            save,
            select_section,
            set_appearance,
            pick_preset,
            toggle_blur,
            on_approve,
            on_toggle,
            on_reload,
            connect_remote,
            toggle_remote,
            edit_remote,
            delete_remote,
            save_remote_form,
            reset_remote_form,
            set_variable,
            remove_variable,
            add_variable,
            choose_variable_kind,
        }
    }
}

/// The callbacks the settings dialog hands to its pages and footer.
pub(super) struct SettingsActions {
    pub(super) close: WindowCallback,
    pub(super) save: WindowCallback,
    pub(super) select_section: SectionCallback,
    pub(super) set_appearance: AppearanceCallback,
    pub(super) pick_preset: PresetCallback,
    pub(super) toggle_blur: WindowCallback,
    pub(super) on_approve: PluginApproveCallback,
    pub(super) on_toggle: PluginToggleCallback,
    /// Read the SSH hosts again, for the Remotes page.
    pub(super) on_reload: WindowCallback,
    pub(super) connect_remote: RemoteCallback,
    pub(super) toggle_remote: RemoteCallback,
    pub(super) edit_remote: RemoteCallback,
    pub(super) delete_remote: RemoteCallback,
    pub(super) save_remote_form: WindowCallback,
    pub(super) reset_remote_form: WindowCallback,
    /// Write a value into one of the project's variables.
    pub(super) set_variable: VariableSetAction,
    /// Remove one of the project's variables.
    pub(super) remove_variable: VariableRemoveAction,
    /// Add a variable to the project.
    pub(super) add_variable: VariableAddAction,
    /// Choose the kind of the variable that is being added.
    pub(super) choose_variable_kind: VariableKindAction,
}
