//! The window: a quiet sidebar, a tab strip whose tabs are the content, a document you can
//! actually edit, and a status bar.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::button::Button;
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Axis, Bounds, Context, Div, Entity, FocusHandle, Focusable as _, FontWeight,
    Hsla, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, ScrollHandle, SharedString, Subscription, Window,
    WindowAppearance, WindowBackgroundAppearance, WindowBounds, WindowOptions, canvas, div, point,
    px, relative, size,
};
use markdown_editor::{BlockEditorEvent, BlockEditorState, BlockId};
use plugin::contribution::{CommandContext, CommandId, MenuContext, MenuTarget, TerminalContext};
use plugin::view::{Node as PluginNode, ViewEvent};
use plugin::{Activation, PluginId};
use serde::{Deserialize, Serialize};

use crate::broadcast::BroadcastHandle;
use crate::context_menu::{self, MenuItem};
use crate::document_pane::document_pane;
use crate::drag::{DragGhost, DragHover, DropSlot, PaneDrag};
use crate::project::{
    PathSpace, Project, Space, SpaceChanges, compose_space_text, slugify, split_space_text,
};
use crate::settings::{Launch, Settings, data_dir, display_path, expand_tilde, init_project};
use crate::sidebar::{
    self, NewSpaceAction, NewSpaceKind, RemoteSpaceSelect, RemotesMenu, SidebarProps, SpaceMark,
    SpaceRow,
};
use crate::snippets::{SnippetStore, TerminalSnippet};
use crate::ssh::{Remote, RemoteId};
use crate::status::CommandStatus;
use crate::tab_strip::{self, NewTabKind, TabDrag, TabItem, TabKind};
use crate::terminal_view::{CommandBlock, TerminalEvent, TerminalView};
use crate::theme::{self, Appearance, Theme, ThemePreset, ThemeSettings, color};

/// The thinnest a pane may get along a split's axis while its divider is dragged.
const MIN_PANE: f32 = 48.0;

/// The divider hit zone's thickness along the split's axis.
const DIVIDER_SIZE: f32 = 5.0;

/// The chord that shows GPUI's frame times over the window.
#[cfg(feature = "profiling")]
const TOGGLE_FRAME_TIMES: &str = "ctrl-shift-alt-f";

/// The commands that need a note to act on.
///
/// A quickshell always settles into a note, and a selection is inserted into
/// one: only a project holds notes, so terminal mode has none of these to run.
const NOTE_COMMANDS: &[&str] = &[
    command_ids::core::PANE_NEW_QUICKSHELL,
    command_ids::core::NOTE_NEW_QUICKSHELL,
    command_ids::core::QUICKSHELL_OPEN_IN_TAB,
    command_ids::core::PANE_INSERT_SELECTION,
    command_ids::core::PANE_INSERT_LAST_COMMAND,
    command_ids::core::SPACE_ADD_DOCUMENT,
    command_ids::core::SPACE_NEW_NOTE,
    command_ids::core::SPACE_NOTES,
];

mod attention;
mod chrome;
mod code;
pub(crate) mod command_ids;
mod control;
mod detach;
mod documents;
mod files;
mod find;
mod git;
mod instance;
mod launch;
mod layouts;
mod links;
mod media;
mod menus;
mod model;
mod overlays;
mod palette;
mod plugins;
mod projects;
mod quickshell;
mod remote;
mod remote_project;
mod remote_ui;
mod render;
mod rules;
mod search;
mod selection;
mod session;
mod settings;
mod space_set;
mod spaces;
mod ssh;
mod startup;
mod state;
mod switcher;
mod tabs;
mod tree;
mod variables;
mod window;

#[cfg(test)]
mod detach_tests;
#[cfg(test)]
mod document_tests;
#[cfg(test)]
mod find_tests;

#[cfg(test)]
mod quickshell_tests;

#[cfg(test)]
mod space_set_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod interactions_tests;

#[cfg(test)]
mod media_tests;

#[cfg(test)]
mod preview_tests;

#[cfg(test)]
mod tab_strip_tests;

use self::attention::CommandAttention;
use self::files::FilePrompt;
#[cfg(test)]
pub(super) use self::launch::bind_keys;
pub use self::launch::run;
pub(crate) use self::launch::sync_component_theme;
use self::launch::*;
use self::layouts::{LayoutPrompt, PendingLayout, PendingLayoutReplace};
pub use self::model::PaneDirection;
pub(crate) use self::model::PluginAsync;
pub(super) use self::model::PluginDialog;
use self::model::*;
use self::palette::Palette;
use self::remote::RemoteState;
#[cfg(feature = "profiling")]
use self::render::ToggleFrameTimes;
use self::render::{
    ClosePane, CloseTab, FindInNote, FocusFileTree, FocusPane, FocusTabStrip, InsertSelection,
    NewQuickshell, NewTab, NextAttention, NextTab, OpenFile, OpenPalette, OpenProject, PreviousTab,
    Quit, RenameSpace, RenameTab, ReopenTab, ReplaceInNote, SearchWorkspace, SelectTab, SplitDown,
    SplitRight, ToggleDocument, ToggleSidebar,
};
use self::session::SessionState;
use self::space_set::SpaceSet;
use self::ssh::remote_path_name;
pub(crate) use self::state::Workspace;
use self::state::*;
use self::tree::FileTree;
use self::window::window_background_appearance;
pub(crate) use self::window::workspace_root;

/// The process-wide event bus every window's plugin host subscribes to. A shared bus means
/// a plugin running in one window sees workspace events published by another.
pub(in crate::workspace) fn automation_bus() -> auto::EventBus {
    #[cfg(test)]
    {
        auto::EventBus::new()
    }
    #[cfg(not(test))]
    {
        static BUS: std::sync::LazyLock<auto::EventBus> =
            std::sync::LazyLock::new(auto::EventBus::new);
        BUS.clone()
    }
}

impl Workspace {
    /// Whether any open tab in any window's space set has unsaved edits.
    fn has_unsaved_edits(&self, cx: &App) -> bool {
        self.control_sets(cx).into_iter().any(|(set, _)| {
            set.read(cx).iter().any(|entry| {
                entry
                    .tabs
                    .iter()
                    .flat_map(Tab::panes)
                    .any(|pane| self::tabs::pane_needs_discard(&pane, cx))
            })
        })
    }

    /// Quit the app, asking first when unsaved edits would be discarded.
    pub(in crate::workspace) fn request_quit(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_unsaved_edits(cx) {
            self.overlays.confirm_quit = true;
            cx.notify();
            return;
        }
        self.finish_quit(cx);
    }

    /// Quit without further questions, cleaning up the SSH control sockets first.
    pub(super) fn finish_quit(&mut self, cx: &mut Context<Self>) {
        self.overlays.confirm_quit = false;
        self.cleanup_ssh_masters();
        cx.quit();
    }

    fn new_terminal(
        &mut self,
        cwd: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalView> {
        self.new_terminal_with_env(cwd, &[], window, cx)
    }

    /// Start a local terminal in `cwd` with the window's environment plus `extra_env`.
    fn new_terminal_with_env(
        &mut self,
        cwd: &Path,
        extra_env: &[(String, String)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalView> {
        let shell = self.shell.clone();
        let mut env = self.base_env.clone();
        for (key, value) in extra_env {
            if term::is_unsafe_env_key(key) {
                continue;
            }
            env.retain(|(existing, _)| existing != key);
            env.push((key.clone(), value.clone()));
        }
        let terminal = if env.is_empty() {
            cx.new(|cx| TerminalView::new_in(&shell, Some(cwd), window, cx))
        } else {
            cx.new(|cx| TerminalView::new_in_with_env(&shell, Some(cwd), &env, window, cx))
        };
        self.wire_terminal(terminal.clone(), window, cx);
        terminal
    }

    /// Focus a new terminal and route its events to this workspace.
    fn wire_terminal(
        &mut self,
        terminal: Entity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.wire_terminal_events(&terminal, window, cx);
        let focus = terminal.read(cx).focus_handle(cx);
        focus.focus(window, cx);
    }

    /// Publish one automation event on this window's bus.
    pub(super) fn publish(&self, event: auto::Event) {
        let report = self.events.publish(event);
        tracing::trace!(?report, "workspace: published an automation event");
    }

    /// The stable automation id for a terminal entity.
    pub(super) fn session_id(terminal: &Entity<TerminalView>) -> String {
        format!("term-{}", terminal.entity_id())
    }

    /// Route a terminal's events and focus changes to this workspace, once.
    fn wire_terminal_events(
        &mut self,
        terminal: &Entity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.content.wired_terminals.insert(terminal.entity_id()) {
            return;
        }
        terminal.update(cx, |terminal, _| {
            terminal.set_broadcast(self.broadcast.clone());
        });
        let focus = terminal.read(cx).focus_handle(cx);
        // The focused pane wears the accent border; the workspace paints it, so it must know
        // when focus enters or leaves any pane.
        self.content
            .pane_focus
            .push(cx.on_focus_in(&focus, window, |_, _, cx| cx.notify()));
        self.content
            .pane_focus
            .push(cx.on_focus_out(&focus, window, |_, _, _, cx| cx.notify()));
        let subscription = cx.subscribe_in(
            terminal,
            window,
            |workspace, terminal, event: &TerminalEvent, window, cx| {
                workspace.terminal_event(terminal, event.clone(), window, cx);
            },
        );
        self.content.terminal_events.push(subscription);
        let (kind, cwd) = {
            let view = terminal.read(cx);
            let kind = if view.is_reverse() {
                "stream".to_owned()
            } else if view.is_remote() {
                "ssh".to_owned()
            } else {
                "local".to_owned()
            };
            let cwd = view
                .remote_cwd()
                .or_else(|| view.cwd())
                .unwrap_or_else(|| self.work_dir.to_string_lossy().into_owned());
            (kind, cwd)
        };
        self.publish(auto::Event::SessionCreated {
            session: Self::session_id(terminal),
            kind,
            cwd,
        });
    }

    /// Attach this window to the terminals already living in the set it shows.
    ///
    /// A retained project's terminals were created before this window showed them, and a
    /// second window of a live project finds the first window's terminals: both still need
    /// this window's event routing.
    pub(super) fn wire_space_terminals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let terminals = self.spaces.set.read(cx).terminals();
        for terminal in terminals {
            self.wire_terminal_events(&terminal, window, cx);
        }
    }

    /// A new terminal for `space`: remote when the space has a host, local otherwise.
    fn new_terminal_for_space(
        &mut self,
        space: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TerminalView>> {
        let remote_link = self.spaces.set.read(cx).get(space).and_then(|entry| {
            entry
                .remote_id()
                .zip(entry.remote_host())
                .map(|(id, host)| {
                    (
                        id.clone(),
                        host.to_owned(),
                        entry.remote_cwd().map(str::to_owned),
                    )
                })
        });
        match remote_link {
            Some((id, host, cwd)) => {
                let remote = self.remote_for_space(&id, &host);
                match self.new_remote_terminal(&remote, cwd.as_deref(), window, cx) {
                    Ok(terminal) => Some(terminal),
                    Err(error) => {
                        tracing::error!(%error, %host, "terminal: could not start the remote session");
                        self.overlays.error = Some(SharedString::from(format!(
                            "Could not open {host}: {error}"
                        )));
                        cx.notify();
                        None
                    }
                }
            }
            None => {
                if let Some((remote_id, remote_root, host)) = self.remote_project_context() {
                    let remote = self.remote_by_id(&remote_id).cloned();
                    if let Some(remote) = remote {
                        let cwd = self
                            .spaces
                            .set
                            .read(cx)
                            .get(space)
                            .and_then(|entry| {
                                crate::file_service::unmirror_path(&remote_id, entry.root()).ok()
                            })
                            .filter(|remote_path| {
                                let root = remote_root.trim_end_matches('/');
                                remote_path == &remote_root
                                    || remote_path.starts_with(&format!("{root}/"))
                            })
                            .unwrap_or(remote_root);
                        match self.new_remote_terminal(&remote, Some(&cwd), window, cx) {
                            Ok(terminal) => return Some(terminal),
                            Err(error) => {
                                tracing::error!(
                                    %error,
                                    %host,
                                    "terminal: could not start the remote project shell"
                                );
                                self.overlays.error = Some(SharedString::from(format!(
                                    "Could not open {host}: {error}"
                                )));
                                cx.notify();
                                return None;
                            }
                        }
                    }
                    return None;
                }
                let cwd = self.new_terminal_cwd(space, window, cx);
                Some(self.new_terminal(&cwd, window, cx))
            }
        }
    }

    /// The directory a new local terminal in `space` starts in: the focused shell's
    /// reported cwd when it has one that still exists, otherwise the space root.
    fn new_terminal_cwd(&self, space: usize, window: &Window, cx: &App) -> PathBuf {
        if let Some(Pane::Terminal(terminal)) = self.focused_pane(window, cx) {
            let terminal = terminal.read(cx);
            if !terminal.is_remote()
                && let Some(cwd) = terminal.cwd()
            {
                let path = PathBuf::from(cwd);
                if path.is_dir() {
                    return path;
                }
            }
        }
        self.space_root(space, cx)
    }

    fn terminal_event(
        &mut self,
        terminal: &Entity<TerminalView>,
        event: TerminalEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((space, tab)) = self.tab_of_terminal(terminal, cx) else {
            return;
        };
        match event {
            TerminalEvent::CommandStarted { text } => {
                self.publish(auto::Event::CommandSubmitted {
                    session: Self::session_id(terminal),
                    text,
                    actor: "terminal".to_owned(),
                });
            }
            TerminalEvent::CommandCompleted { exit_code } => {
                let (text, cwd) = {
                    let view = terminal.read(cx);
                    (
                        view.last_command_text()
                            .map(str::to_owned)
                            .unwrap_or_default(),
                        view.remote_cwd().or_else(|| view.cwd()).unwrap_or_default(),
                    )
                };
                self.publish(auto::Event::CommandFinished {
                    session: Self::session_id(terminal),
                    text,
                    exit: exit_code.unwrap_or(-1),
                    cwd,
                });
                // Every completed command is offered to the project's output rules.
                self.apply_rules(terminal, space, tab, window, cx);
            }
            TerminalEvent::CommandFinished { exit_code } => {
                self.announce_command(space, tab, terminal, exit_code, window, cx);
            }
            TerminalEvent::Bell => {
                self.publish(auto::Event::TerminalBell {
                    session: Self::session_id(terminal),
                });
                self.announce_bell(space, tab, terminal, window, cx);
            }
            TerminalEvent::Notification { title, body } => {
                self.announce_notification(space, terminal, &title, &body, cx);
            }
            TerminalEvent::Focused => {
                let cleared = self.spaces.set.update(cx, |spaces, _| {
                    // The tab was in the set a moment ago: a miss is a bug, not a race.
                    let Some(entry) = spaces.get_mut(space) else {
                        tracing::warn!(
                            "workspace: a terminal took the focus in a space that is gone"
                        );
                        return false;
                    };
                    let Some(tab_entry) = entry.tabs.get_mut(tab) else {
                        tracing::warn!(
                            "workspace: a terminal took the focus in a tab that is gone"
                        );
                        return false;
                    };
                    tab_entry.status.take().is_some()
                });
                if cleared {
                    cx.notify();
                }
                self.clear_space_status(space, cx);
                self.dismiss_attention(terminal);
            }
            // The strip and the pane header read the title when they render.
            TerminalEvent::TitleChanged => {
                self.publish(auto::Event::TerminalTitle {
                    session: Self::session_id(terminal),
                    title: terminal.read(cx).tab_title(),
                });
                cx.notify();
            }
            // The tab tint follows the foreground process's privilege state.
            TerminalEvent::PrivilegeChanged => cx.notify(),
            // A program set or reset its background: the pane, header and tab follow it.
            TerminalEvent::BackgroundChanged => cx.notify(),
            TerminalEvent::CwdChanged => {
                let reported = {
                    let view = terminal.read(cx);
                    view.remote_cwd().or_else(|| view.cwd())
                };
                if let Some(cwd) = reported.clone() {
                    self.publish(auto::Event::TerminalCwd {
                        session: Self::session_id(terminal),
                        cwd,
                    });
                }
                if let Some(cwd) = terminal.read(cx).cwd() {
                    self.content.branches.remove(Path::new(&cwd));
                }
                self.follow_terminal_cwd(space, terminal, cx);
            }
            // A path in a command's output: the window opens the file it names.
            TerminalEvent::OpenPath {
                path,
                line,
                column,
                remote,
            } => {
                if let Some(host) = remote {
                    self.open_remote_file(&host, &path.to_string_lossy(), line, column, window, cx);
                } else {
                    self.open_code_file_at(path, line, column, window, cx);
                }
            }
            TerminalEvent::SessionClosed { exit_code, signal } => {
                let reason = match (exit_code, signal) {
                    (Some(code), _) => format!("exited {code}"),
                    (_, Some(signal)) => format!("signal {signal}"),
                    _ => "closed".to_owned(),
                };
                self.publish(auto::Event::SessionClosed {
                    session: Self::session_id(terminal),
                    reason,
                });
                self.announce_session_closed(space, tab, terminal, (exit_code, signal), window, cx);
                cx.notify();
            }
            TerminalEvent::PasteRequest { contents } => {
                let lines = contents
                    .iter()
                    .find(|content| content.mime.starts_with(b"text/plain"))
                    .and_then(|content| std::str::from_utf8(&content.data).ok())
                    .map(|text| text.matches('\n').count() + 1)
                    .unwrap_or(1);
                self.overlays.confirm_paste = Some(PendingPaste {
                    terminal: terminal.clone(),
                    contents,
                    lines,
                });
                cx.notify();
            }
        }
    }

    /// Whether the window can hold a note.
    ///
    /// Only a project holds notes: terminal mode has path spaces, and the
    /// commands that need a note — a quickshell to settle, a selection to
    /// insert — have nothing to act on there.
    fn holds_notes(&self) -> bool {
        self.project.is_some()
    }

    /// Show the active space's document, creating its tab if this is the first time. Path
    /// spaces have no document, so this does nothing for them.
    fn open_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(space) = self.spaces.active else {
            return;
        };
        if !self
            .spaces
            .set
            .read(cx)
            .get(space)
            .is_some_and(SpaceEntry::is_topical)
        {
            return;
        }
        let Some((editor, _)) = self.ensure_document(space, window, cx) else {
            return;
        };
        // The tab the note opens beside keeps the pane that held its keyboard.
        self.remember_focused_pane(window, cx);
        let document_tab = self.spaces.set.update(cx, |spaces, _| {
            // Another window may have closed the space.
            let entry = spaces.get_mut(space)?;
            match entry.tabs.iter().position(Tab::contains_document) {
                Some(index) => Some(index),
                None => {
                    entry.tabs.insert(0, Tab::document());
                    Some(0)
                }
            }
        });
        let Some(document_tab) = document_tab else {
            return;
        };
        self.set_active_tab(space, document_tab);
        // What the document says is live: the workspace keeps a terminal for
        // every quickshell block.
        self.sync_quickshells(space, cx);
        let handle = editor.read(cx).focus_handle(cx);
        handle.focus(window, cx);
        self.overlays.menu = None;
        cx.notify();
    }

    /// The tab the window shows in `space`.
    ///
    /// The tabs of a space are shared: another window can close one, so the index this
    /// window stored is clamped to the tabs that are still there.
    fn active_tab_of(&self, space: usize, cx: &App) -> usize {
        let tab = self.spaces.active_tabs.get(&space).copied().unwrap_or(0);
        tab.min(self.tabs_in(space, cx).saturating_sub(1))
    }

    /// Show `tab` in `space`.
    fn set_active_tab(&mut self, space: usize, tab: usize) {
        self.spaces.active_tabs.insert(space, tab);
    }

    /// The terminal with keyboard focus, falling back to the tab's first one.
    fn focused_terminal(&self, window: &Window, cx: &App) -> Option<Entity<TerminalView>> {
        let tab = self.active_tab(cx)?;
        let terminals = tab.terminals();
        terminals
            .iter()
            .find(|terminal| terminal.read(cx).is_focused(window))
            .cloned()
            .or_else(|| terminals.first().cloned())
    }

    fn empty_state(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = cx.entity();
        let project = self.project.is_some();
        // The message the workspace shows when something went wrong sits above the
        // panes, so the empty state only has to say what an empty workspace is.
        let message: SharedString = SharedString::from(if project {
            "No spaces yet. A note space is one Markdown file at the project root.".to_owned()
        } else {
            "No spaces. A path space is a terminal rooted at a directory.".to_owned()
        });
        let label = if project {
            "New note space"
        } else {
            "New path space"
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .max_w(px(420.0))
                    .text_size(px(13.0))
                    .text_color(color(theme::muted()))
                    .text_center()
                    .child(message),
            )
            .child(Button::new("new-space").primary().label(label).on_click(
                move |_, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        if workspace.project.is_some() {
                            workspace.create_space(window, cx);
                        } else {
                            workspace.create_path_space(window, cx);
                        }
                    });
                },
            ))
    }

    /// The `+` kind menu shows while the pointer rests on the button or on the menu itself.
    pub(super) fn add_menu_open(&self) -> bool {
        self.overlays.add_hovered || self.overlays.add_menu_hovered
    }

    /// Whether a dialog, prompt, or modal is in front and window shortcuts must not act
    /// behind it. The palette is included; its own toggle handles closing it.
    pub(in crate::workspace) fn shortcuts_blocked(&self) -> bool {
        self.switcher.visible
            || self.overlays.palette.is_some()
            || self.overlays.settings_panel.is_some()
            || self.overlays.new_project.is_some()
            || self.overlays.confirm_delete.is_some()
            || self.overlays.confirm_subnote_delete.is_some()
            || self.overlays.confirm_tree_delete.is_some()
            || self.overlays.confirm_project_delete.is_some()
            || self.overlays.large_file.is_some()
            || self.overlays.code_save.is_some()
            || self.overlays.code_conflict.is_some()
            || self.overlays.markdown_conflict.is_some()
            || self.overlays.confirm_discard.is_some()
            || self.overlays.confirm_paste.is_some()
            || self.overlays.confirm_quit
            || self.overlays.file_prompt.is_some()
            || self.overlays.search_prompt.is_some()
            || self.overlays.layout_prompt.is_some()
            || self.overlays.tree_prompt.is_some()
            || self.overlays.pending_layout.is_some()
            || self.overlays.pending_layout_replace.is_some()
            || self.overlays.path_rename.is_some()
            || self.overlays.plugin_dialog.is_some()
    }

    /// Close every transient overlay before a menu or dialog opens.
    pub(super) fn dismiss_overlays(&mut self) {
        if let Some(panel) = self.overlays.settings_panel.take() {
            crate::terminal_view::zoom::set(panel.previous_font_size);
            self.overlays.pending_settings_restore =
                Some((panel.previous_theme, panel.system_dark));
        }
        self.overlays.new_project = None;
        self.overlays.confirm_delete = None;
        self.overlays.confirm_subnote_delete = None;
        self.overlays.confirm_tree_delete = None;
        self.overlays.confirm_project_delete = None;
        self.overlays.large_file = None;
        self.overlays.code_save = None;
        self.overlays.code_conflict = None;
        self.overlays.markdown_conflict = None;
        self.overlays.confirm_discard = None;
        self.overlays.confirm_paste = None;
        self.overlays.confirm_quit = false;
        self.overlays.remotes_menu = None;
        self.overlays.add_hovered = false;
        self.overlays.add_menu_hovered = false;
        self.overlays.menu = None;
        self.overlays.palette = None;
        self.overlays.file_prompt = None;
        self.overlays.tree_prompt = None;
        self.overlays.search_prompt = None;
        self.overlays.layout_prompt = None;
        self.overlays.pending_layout = None;
        self.overlays.pending_layout_replace = None;
        self.overlays.path_rename = None;
        self.overlays.plugin_dialog = None;
    }
}
