//! Named workspace layouts and the project's startup profile.
//!
//! A layout is a session-shaped file in `.voidterm/layouts/<name>.toml`: spaces, tabs,
//! splits, and optional per-tab startup commands, environment and working directory.
//! Applying a layout that runs commands asks once; approval is remembered in the
//! project's metadata. `[startup]` in `voidterm.toml` selects a layout to open with and
//! can run a command in the startup terminal, add environment, or share input across
//! the restored tabs.

use std::{fs, path::PathBuf};

use super::overlays::{Modal, modal};
use super::session::{SESSION_VERSION, SessionFile, write_session};
use super::*;
use crate::primitives;

/// The directory under the project's `.voidterm/` that holds layout files.
const LAYOUTS_DIR: &str = "layouts";

/// The width of the layout prompt's card.
const LAYOUT_MODAL_WIDTH: f32 = 420.0;

/// The name prompt for saving the current workspace as a layout.
pub(super) struct LayoutPrompt {
    pub(super) input: Entity<InputState>,
    pub(super) error: Option<SharedString>,
    _events: Subscription,
}

/// A layout waiting for the user to approve its commands.
pub(super) struct PendingLayout {
    pub(super) name: String,
    pub(super) file: SessionFile,
    pub(super) commands: Vec<String>,
}

/// A layout whose tabs would replace open tabs with unsaved edits.
pub(super) struct PendingLayoutReplace {
    pub(super) file: SessionFile,
    pub(super) run_commands: bool,
}

/// Whether `name` is a plain layout file stem.
fn valid_layout_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Quote one path or word for a POSIX shell.
fn shell_quote(value: &str) -> String {
    let mut out = String::from("'");
    for ch in value.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// The commands a layout would run when applied.
fn layout_commands(file: &SessionFile) -> Vec<String> {
    let mut commands = Vec::new();
    for space in &file.spaces {
        for tab in &space.tabs {
            if let Some(command) = tab.startup.as_deref().map(str::trim)
                && !command.is_empty()
                && !commands.iter().any(|seen| seen == command)
            {
                commands.push(command.to_owned());
            }
        }
    }
    commands
}

impl Workspace {
    /// Where this project's layouts live.
    fn layouts_dir(&self) -> Option<PathBuf> {
        self.project
            .as_ref()
            .map(|project| project.data_dir.join(".voidterm").join(LAYOUTS_DIR))
    }

    /// The layout file for `name`, when it is a valid name in a project.
    fn layout_path(&self, name: &str) -> Option<PathBuf> {
        let name = name.trim();
        if !valid_layout_name(name) {
            return None;
        }
        Some(self.layouts_dir()?.join(format!("{name}.toml")))
    }

    /// The names of the layouts this project has.
    pub(super) fn available_layouts(&self) -> Vec<String> {
        let Some(dir) = self.layouts_dir() else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let path = entry.path();
                let name = path.file_stem()?.to_str()?.to_owned();
                (path.extension().is_some_and(|ext| ext == "toml") && valid_layout_name(&name))
                    .then_some(name)
            })
            .collect();
        names.sort();
        names
    }

    /// Write the current workspace as `.voidterm/layouts/<name>.toml`.
    pub(super) fn save_layout_as(&self, name: &str, cx: &App) -> Result<PathBuf, String> {
        let path = self
            .layout_path(name)
            .ok_or_else(|| "Layout names use letters, digits, '-', '_' or '.'".to_owned())?;
        let Some(dir) = path.parent() else {
            return Err("The layout path has no directory".to_owned());
        };
        fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        let file = self.session_snapshot(cx);
        let text = toml::to_string(&file).map_err(|error| error.to_string())?;
        write_session(&path, &text).map_err(|error| error.to_string())?;
        Ok(path)
    }

    /// Ask for a name and save the current workspace as a layout.
    pub(super) fn open_save_layout_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_none() {
            self.overlays.error = Some(SharedString::from("Layouts need a project"));
            cx.notify();
            return;
        }
        self.dismiss_overlays();
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::from("Layout name")));
        let events = cx.subscribe_in(
            &input,
            window,
            |workspace, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => workspace.submit_layout_prompt(window, cx),
                InputEvent::Change => {
                    if let Some(prompt) = workspace.overlays.layout_prompt.as_mut() {
                        prompt.error = None;
                    }
                    cx.notify();
                }
                _ => {}
            },
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.overlays.layout_prompt = Some(LayoutPrompt {
            input,
            error: None,
            _events: events,
        });
        cx.notify();
    }

    fn submit_layout_prompt(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.overlays.layout_prompt.as_ref() else {
            return;
        };
        let name = prompt.input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            if let Some(prompt) = self.overlays.layout_prompt.as_mut() {
                prompt.error = Some(SharedString::from("Enter a layout name"));
            }
            cx.notify();
            return;
        }
        match self.save_layout_as(&name, cx) {
            Ok(_path) => self.overlays.layout_prompt = None,
            Err(error) => {
                if let Some(prompt) = self.overlays.layout_prompt.as_mut() {
                    prompt.error = Some(SharedString::from(error));
                }
            }
        }
        cx.notify();
    }

    /// The layout name prompt.
    pub(super) fn layout_prompt_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prompt = self.overlays.layout_prompt.as_ref()?;
        let input = prompt.input.clone();
        let error = prompt.error.clone();
        let workspace = cx.entity();
        let on_cancel = {
            let workspace = workspace.clone();
            move |_: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.layout_prompt = None;
                    cx.notify();
                });
            }
        };
        let on_backdrop = on_cancel.clone();
        let on_save = {
            let workspace = workspace.clone();
            move |window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.submit_layout_prompt(window, cx);
                });
            }
        };
        let heading = div()
            .text_size(px(12.0))
            .text_color(color(theme::muted()))
            .child("Save the current workspace as a layout");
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
        let mut card = div()
            .w(px(LAYOUT_MODAL_WIDTH))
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
            .child(hint);
        if let Some(error) = error {
            card = card.child(
                div()
                    .text_size(px(11.0))
                    .text_color(color(theme::error()))
                    .child(error),
            );
        }
        card = card.child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("layout-prompt-cancel")
                        .label("Cancel")
                        .on_click({
                            let workspace = cx.entity();
                            move |_, window, cx| {
                                let workspace = workspace.clone();
                                workspace.update(cx, |workspace, cx| {
                                    let _ = window;
                                    workspace.overlays.layout_prompt = None;
                                    cx.notify();
                                });
                            }
                        }),
                )
                .child(
                    Button::new("layout-prompt-save")
                        .label("Save")
                        .on_click(move |_, window, cx| on_save(window, cx)),
                ),
        );
        let card = primitives::enter_rise("layout-prompt-card", card, primitives::ENTER_TRAVEL);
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
        Some(primitives::enter_backdrop("layout-prompt-backdrop", overlay).into_any_element())
    }

    /// The confirmation for a layout that runs commands.
    pub(super) fn pending_layout_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pending = self.overlays.pending_layout.as_ref()?;
        let name = pending.name.clone();
        let commands = pending.commands.clone();
        let workspace = cx.entity();
        let on_cancel = {
            let workspace = workspace.clone();
            move |_: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.pending_layout = None;
                    cx.notify();
                });
            }
        };
        let on_run = {
            let workspace = workspace.clone();
            move |window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.confirm_pending_layout(window, cx);
                });
            }
        };
        let backdrop: WindowCallback = {
            let on_cancel = on_cancel.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| on_cancel(window, cx))
        };
        let body = div()
            .line_height(px(19.0))
            .text_size(px(12.5))
            .text_color(color(theme::muted()))
            .child(format!(
                "The layout “{name}” runs commands when it is applied. Approve it once to remember this layout."
            ));
        let list = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(10.0))
            .rounded(px(theme::RADIUS))
            .border_1()
            .border_color(color(theme::border()))
            .bg(color(theme::doc_code_bg()))
            .font_family(crate::terminal_view::NERD_FAMILY)
            .children(commands.into_iter().map(|command| {
                div()
                    .text_size(px(11.5))
                    .text_color(color(theme::doc_text()))
                    .child(command)
                    .into_any_element()
            }));
        let cancel = crate::primitives::tool_button("layout-cancel")
            .label("Cancel")
            .secondary()
            .on_click(move |_, window, cx| on_cancel(window, cx));
        let run = crate::primitives::tool_button("layout-run")
            .label("Run commands")
            .primary()
            .on_click(move |_, window, cx| on_run(window, cx));
        Some(modal(Modal {
            icon: IconName::Rocket,
            width: LAYOUT_MODAL_WIDTH,
            title: "Run layout commands?".into(),
            meta: None,
            content: vec![body.into_any_element(), list.into_any_element()],
            actions: vec![cancel.into_any_element(), run.into_any_element()],
            backdrop,
            keys: None,
        }))
    }

    /// The confirmation before a layout replaces tabs with unsaved edits.
    pub(super) fn pending_layout_replace_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.overlays.pending_layout_replace.as_ref()?;
        let workspace = cx.entity();
        let cancel: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.pending_layout_replace = None;
                    cx.notify();
                });
            })
        };
        let cancel_button = cancel.clone();
        let backdrop = cancel;
        let confirm: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.confirm_pending_layout_replace(window, cx);
                });
            })
        };
        let body = div()
            .line_height(px(19.0))
            .text_size(px(12.5))
            .text_color(color(theme::muted()))
            .child("The open tabs have unsaved changes. Applying this layout replaces them and discards those edits.");
        Some(modal(Modal {
            icon: IconName::CircleAlert,
            width: LAYOUT_MODAL_WIDTH,
            title: "Replace tabs with unsaved changes?".into(),
            meta: None,
            content: vec![body.into_any_element()],
            actions: vec![
                primitives::tool_button("layout-replace-cancel")
                    .label("Cancel")
                    .secondary()
                    .on_click(move |_event, window, cx| cancel_button(window, cx))
                    .into_any_element(),
                primitives::tool_button("layout-replace-confirm")
                    .label("Replace")
                    .danger()
                    .on_click(move |_event, window, cx| confirm(window, cx))
                    .into_any_element(),
            ],
            backdrop,
            keys: None,
        }))
    }

    /// User approved replacing dirty tabs with the pending layout.
    pub(super) fn confirm_pending_layout_replace(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.overlays.pending_layout_replace.take() else {
            return;
        };
        self.apply_layout_file_inner(&pending.file, pending.run_commands, true, window, cx);
    }

    /// User approved the pending layout: remember the approval and apply it.
    pub(super) fn confirm_pending_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.overlays.pending_layout.take() else {
            return;
        };
        if let Some(project) = self.project.as_mut()
            && let Err(error) = project.trust_layout(&pending.name)
        {
            tracing::warn!(%error, "layout: could not remember the approval");
        }
        self.apply_layout_file(&pending.file, true, window, cx);
    }

    /// Apply the named layout, asking first when it runs commands and is not approved yet.
    pub(super) fn apply_layout_named(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = name.trim();
        let Some(path) = self.layout_path(name) else {
            self.overlays.error = Some(SharedString::from(format!("Unknown layout “{name}”")));
            cx.notify();
            return;
        };
        let file = match fs::read_to_string(&path) {
            Ok(text) => match toml::from_str::<SessionFile>(&text) {
                Ok(file) => file,
                Err(error) => {
                    self.overlays.error = Some(SharedString::from(format!(
                        "Layout “{name}” is not valid: {error}"
                    )));
                    cx.notify();
                    return;
                }
            },
            Err(error) => {
                self.overlays.error = Some(SharedString::from(format!(
                    "Layout “{name}” could not be read: {error}"
                )));
                cx.notify();
                return;
            }
        };
        if file.version != SESSION_VERSION {
            self.overlays.error = Some(SharedString::from(format!(
                "Layout “{name}” was written by another version"
            )));
            cx.notify();
            return;
        }
        let commands = layout_commands(&file);
        let trusted = self
            .project
            .as_ref()
            .is_some_and(|project| project.is_layout_trusted(name));
        if !commands.is_empty() && !trusted {
            self.dismiss_overlays();
            self.overlays.pending_layout = Some(PendingLayout {
                name: name.to_owned(),
                file,
                commands,
            });
            cx.notify();
            return;
        }
        self.apply_layout_file(&file, true, window, cx);
    }

    /// Apply a launch's `--layout` after the window is built.
    pub(super) fn apply_launch_layout(
        &mut self,
        layout: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(name) = layout {
            self.apply_layout_named(name, window, cx);
        }
    }

    /// Apply a layout file and activate its saved space.
    fn apply_layout_file(
        &mut self,
        file: &SessionFile,
        run_commands: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_layout_file_inner(file, run_commands, false, window, cx);
    }

    fn apply_layout_file_inner(
        &mut self,
        file: &SessionFile,
        run_commands: bool,
        replace_confirmed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !replace_confirmed && self.has_unsaved_tabs(cx) {
            self.overlays.pending_layout_replace = Some(PendingLayoutReplace {
                file: file.clone(),
                run_commands,
            });
            cx.notify();
            return;
        }
        let was_restoring = self.session.restoring;
        self.session.restoring = true;
        let active = self.apply_session_file(file, run_commands, window, cx);
        self.session.restoring = was_restoring;
        if let Some(index) = active
            && index < self.spaces.set.read(cx).len()
        {
            self.activate(index, window, cx);
        }
        if !was_restoring {
            self.session_mark_dirty(cx);
        }
        self.overlays.error = None;
        cx.notify();
    }

    /// Whether any open tab holds an edit that is not on disk.
    fn has_unsaved_tabs(&self, cx: &App) -> bool {
        self.spaces
            .set
            .read(cx)
            .iter()
            .flat_map(|entry| entry.tabs.iter())
            .flat_map(|tab| tab.panes())
            .any(|pane| super::tabs::pane_needs_discard(&pane, cx))
    }

    /// Apply `[startup]` from `voidterm.toml` once the window's session is restored.
    pub(super) fn apply_project_startup(
        &mut self,
        startup: &crate::project::StartupConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_command = startup
            .command
            .as_deref()
            .is_some_and(|command| !command.trim().is_empty());
        let cwd = startup.cwd.as_ref().filter(|cwd| cwd.is_dir()).cloned();
        if startup.shared
            && let Some(space) = self.spaces.active
        {
            let terminals: Vec<Entity<TerminalView>> = self
                .spaces
                .set
                .read(cx)
                .get(space)
                .map(|entry| entry.tabs.iter().flat_map(Tab::terminals).collect())
                .unwrap_or_default();
            if !terminals.is_empty() {
                self.broadcast.replace(terminals);
            }
        }
        if !has_command && cwd.is_none() {
            cx.notify();
            return;
        }
        let Some(space) = self.spaces.active else {
            return;
        };
        let has_terminal = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .is_some_and(|entry| entry.tabs.iter().any(|tab| !tab.terminals().is_empty()));
        let mut created = false;
        if !has_terminal {
            let spawn_cwd = cwd.clone().unwrap_or_else(|| self.space_root(space, cx));
            let terminal = self.new_terminal_with_env(&spawn_cwd, &[], window, cx);
            let added = self.spaces.set.update(cx, |spaces, _| {
                let entry = spaces.get_mut(space)?;
                entry.tabs.push(Tab::terminal(terminal));
                Some(entry.tabs.len() - 1)
            });
            if let Some(index) = added {
                self.set_active_tab(space, index);
                created = true;
            }
        }
        let target = self
            .focused_terminal(window, cx)
            .or_else(|| {
                let active = self.active_tab_of(space, cx);
                self.spaces
                    .set
                    .read(cx)
                    .get(space)
                    .and_then(|entry| entry.active_terminal(active))
            })
            .or_else(|| {
                self.spaces
                    .set
                    .read(cx)
                    .get(space)
                    .and_then(|entry| entry.tabs.iter().flat_map(Tab::terminals).next())
            });
        if let Some(target) = target {
            if let Some(cwd) = cwd
                && !created
                && let Some(cwd) = cwd.to_str()
            {
                target.update(cx, |terminal, cx| {
                    terminal.run_command(&format!("cd -- {}", shell_quote(cwd)), cx);
                });
            }
            if let Some(command) = startup.command.as_deref().map(str::trim)
                && !command.is_empty()
            {
                target.update(cx, |terminal, cx| terminal.run_command(command, cx));
            }
        }
        cx.notify();
    }
}
