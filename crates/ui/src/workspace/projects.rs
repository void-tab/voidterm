//! Project lifecycle: switching projects, opening a project, and making a new one.
//!
//! Switching among known projects belongs to the workspace switcher panel; **Open project…**
//! reveals that panel instead of a full-window picker. Creating a project is a small modal
//! over the window: it names a folder (or a new name under the projects folder), writes the
//! project's data, and opens it.

use std::{fs, path::PathBuf};

use super::command_ids;
use super::menus::core_id;
use super::overlays::{Modal, ModalKeys, modal};
use super::session::{RestoreFollowUp, SessionRestore};
use super::space_set::{ProjectSpaces, TerminalSpaces};
use super::spaces::same_path;
use super::*;
use crate::file_service;
use crate::primitives;

impl Workspace {
    /// The folder the new-project modal names.
    fn new_project_path(&self, cx: &App) -> Option<(PathBuf, bool)> {
        let dialog = self.overlays.new_project.as_ref()?;
        let raw = dialog.input.read(cx).value().trim().to_owned();
        Some(if raw.is_empty() {
            (self.work_dir.clone(), false)
        } else {
            let path = expand_tilde(Path::new(&raw));
            if path.is_absolute() {
                (path, false)
            } else {
                (self.settings.projects_dir.join(path), true)
            }
        })
    }

    /// Say why the new-project modal did nothing.
    fn new_project_error(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(dialog) = self.overlays.new_project.as_mut() {
            dialog.error = Some(SharedString::from(message));
        }
        cx.notify();
    }

    /// Show the small modal that creates a new project.
    pub(super) fn open_new_project_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.new_project.is_some() {
            return;
        }
        let projects_dir = display_path(&self.settings.projects_dir);
        let default_remote = self
            .remote_project_context()
            .map(|(id, _, _)| id)
            .or_else(|| {
                self.active_space_entry(cx)
                    .and_then(|entry| entry.remote_id().cloned())
            });
        let placeholder = if default_remote.is_some() {
            "Remote folder: /srv/app or ~/app".to_owned()
        } else {
            format!("Project folder, or a name under {projects_dir}")
        };
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::from(placeholder)));
        let events = cx.subscribe_in(
            &input,
            window,
            |workspace, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => workspace.submit_new_project(window, cx),
                InputEvent::Change => {
                    if let Some(dialog) = workspace.overlays.new_project.as_mut() {
                        dialog.error = None;
                    }
                    cx.notify();
                }
                _ => {}
            },
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.switcher.visible = false;
        self.switcher.cursor = None;
        self.tabs.sidebar_focus = None;
        self.tabs.focus = false;
        self.dismiss_overlays();
        self.overlays.new_project = Some(NewProjectDialog {
            input,
            error: None,
            remote: default_remote,
            _events: events,
        });
        cx.notify();
    }

    /// Enter in the new-project modal: create the project's data and open it.
    pub(super) fn submit_new_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.overlays.new_project.as_ref() else {
            return;
        };
        if let Some(remote_id) = dialog.remote.clone() {
            let raw = dialog.input.read(cx).value().trim().to_owned();
            let valid = !raw.is_empty()
                && (raw == "~" || raw.starts_with("~/") || raw.starts_with('/'))
                && !raw.split('/').any(|part| part == "." || part == "..");
            if !valid {
                self.new_project_error(
                    "Enter a remote folder path: an absolute path or ~/folder".to_owned(),
                    cx,
                );
                return;
            }
            if self.remote_by_id(&remote_id).is_none() {
                self.new_project_error("That remote is no longer configured".to_owned(), cx);
                return;
            }
            self.overlays.new_project = None;
            self.create_remote_project(&remote_id, &raw, window, cx);
            cx.notify();
            return;
        }
        let Some((path, relative_name)) = self.new_project_path(cx) else {
            return;
        };
        if relative_name
            && !path.exists()
            && let Err(error) = fs::create_dir_all(&path)
        {
            self.new_project_error(format!("Could not create {}: {error}", path.display()), cx);
            return;
        }
        if !path.is_dir() {
            self.new_project_error(format!("{} is not a folder", path.display()), cx);
            return;
        }
        // The project's data goes to the projects folder; the folder the user works
        // in keeps no marker.
        let data_dir = self.settings.claim_project_data_dir(&path);
        if let Err(error) = init_project(&data_dir) {
            self.new_project_error(
                format!("Could not create {}: {error}", data_dir.display()),
                cx,
            );
            return;
        }
        self.overlays.new_project = None;
        self.open_project(&path, window, cx);
    }

    /// The new-project modal, drawn over the window.
    pub(super) fn new_project_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.overlays.new_project.as_ref()?;
        let input = dialog.input.clone();
        let error = dialog.error.clone();
        let projects_dir = display_path(&self.settings.projects_dir);
        let default_project = display_path(&self.work_dir);
        let focus = input.focus_handle(cx).clone();
        let workspace = cx.entity();
        let connected_remote = self
            .project
            .as_ref()
            .and_then(|project| project.remote_origin().map(|(id, _, _)| id.clone()));
        let remotes: Vec<(RemoteId, String, bool)> = self
            .remotes
            .iter()
            .filter(|remote| !remote.is_hidden())
            .map(|remote| {
                (
                    remote.id.clone(),
                    remote.name.clone(),
                    connected_remote.as_ref() == Some(&remote.id),
                )
            })
            .collect();
        let selected_remote = dialog.remote.clone();
        let remote_mode = selected_remote.is_some();
        let meta = match selected_remote
            .as_ref()
            .and_then(|id| self.remote_by_id(id))
        {
            Some(remote) => format!("Remote project on {}", remote.name),
            None => format!("Project data lives in {projects_dir}"),
        };
        let cancel: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.new_project = None;
                    workspace.focus_active_tab(window, cx);
                    cx.notify();
                });
            })
        };
        let cancel_button = cancel.clone();
        let backdrop = cancel.clone();
        let on_cancel = cancel;
        let submit: WindowCallback = {
            let workspace = workspace.clone();
            Rc::new(move |window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.submit_new_project(window, cx);
                });
            })
        };
        let on_submit = submit.clone();
        let on_key: overlays::KeyCallback =
            Rc::new(
                move |event: &KeyDownEvent, window, cx| match event.keystroke.key.as_str() {
                    "escape" => on_cancel(window, cx),
                    "enter" => on_submit(window, cx),
                    _ => {}
                },
            );
        let field = primitives::input_frame()
            .w_full()
            .h(px(38.0))
            .child(
                div().flex_1().min_w_0().h_full().child(
                    Input::new(&input)
                        .appearance(false)
                        .bordered(false)
                        .h_full()
                        .text_size(px(theme::UI_SIZE)),
                ),
            )
            .into_any_element();
        let hint = div()
            .line_height(px(17.0))
            .text_size(px(theme::SMALL_SIZE))
            .text_color(color(theme::dim()))
            .child(if remote_mode {
                "Creates a remote project on the selected host; missing folders are created in place. Enter a path starting with / or ~/."
                    .to_owned()
            } else {
                format!(
                    "Enter creates the project. A relative name makes a folder under {projects_dir}; an empty field uses {default_project}."
                )
            })
            .into_any_element();
        let local_pill = {
            let workspace = workspace.clone();
            let selected = selected_remote.is_none();
            let local_placeholder = format!("Project folder, or a name under {projects_dir}");
            primitives::tool_button("new-project-local")
                .label("Local")
                .compact()
                .selected(selected)
                .on_click(move |_, window, cx| {
                    let local_placeholder = local_placeholder.clone();
                    workspace.update(cx, |workspace, cx| {
                        if let Some(dialog) = workspace.overlays.new_project.as_mut() {
                            dialog.remote = None;
                            dialog.error = None;
                            dialog.input.update(cx, |input, cx| {
                                input.set_placeholder(local_placeholder.clone(), window, cx);
                            });
                        }
                        cx.notify();
                    });
                })
        };
        let mut location_row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(local_pill);
        for (index, (id, name, connected)) in remotes.into_iter().enumerate() {
            let workspace = workspace.clone();
            let selected = selected_remote.as_ref() == Some(&id);
            let label = if connected {
                format!("{name} (connected)")
            } else {
                name
            };
            location_row = location_row.child(
                primitives::tool_button(("new-project-remote", index))
                    .label(label)
                    .compact()
                    .selected(selected)
                    .on_click(move |_, window, cx| {
                        let id = id.clone();
                        workspace.update(cx, |workspace, cx| {
                            if let Some(dialog) = workspace.overlays.new_project.as_mut() {
                                dialog.remote = Some(id);
                                dialog.error = None;
                                dialog.input.update(cx, |input, cx| {
                                    input.set_placeholder(
                                        "Remote folder: /srv/app or ~/app",
                                        window,
                                        cx,
                                    );
                                });
                            }
                            cx.notify();
                        });
                    }),
            );
        }
        let location = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(theme::SMALL_SIZE))
                    .text_color(color(theme::dim()))
                    .child("Location"),
            )
            .child(location_row)
            .child(
                div()
                    .text_size(px(theme::SMALL_SIZE))
                    .text_color(color(theme::dim()))
                    .child(if selected_remote.is_some() {
                        "Remote host selected"
                    } else {
                        "Local project"
                    }),
            )
            .into_any_element();
        let mut content = vec![location, field, hint];
        if let Some(error) = error {
            content.push(
                div()
                    .line_height(px(17.0))
                    .text_size(px(theme::SMALL_SIZE))
                    .text_color(color(theme::error()))
                    .child(error)
                    .into_any_element(),
            );
        }
        Some(modal(Modal {
            icon: IconName::FolderPlus,
            width: 460.0,
            title: SharedString::from("New project"),
            meta: Some(SharedString::from(meta)),
            content,
            actions: vec![
                primitives::tool_button("new-project-cancel")
                    .label("Cancel")
                    .secondary()
                    .on_click(move |_event, window, cx| cancel_button(window, cx))
                    .into_any_element(),
                primitives::tool_button("new-project-submit")
                    .primary()
                    .label("Create project")
                    .on_click(move |_event, window, cx| submit(window, cx))
                    .into_any_element(),
            ],
            backdrop,
            keys: Some(ModalKeys {
                focus,
                on_key: on_key as _,
            }),
        }))
    }

    /// The folder the terminal-mode menu acts on: the active space's root, which follows a
    /// single shell's cwd, or the window's working directory when no space is active.
    pub(super) fn terminal_folder(&self, cx: &App) -> PathBuf {
        self.spaces
            .active
            .map(|index| self.space_root(index, cx))
            .unwrap_or_else(|| self.work_dir.clone())
    }

    /// The header chevron: create a project, switch projects, enter or exit the current one.
    pub(super) fn open_mode_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.dismiss_overlays();
        let open_item = MenuEntry::new(
            "Open project…",
            core_id(command_ids::core::PROJECT_OPEN_PICKER),
            serde_json::Value::Null,
            IconName::FolderOpen,
        );
        let new_item = MenuEntry::new(
            "New project…",
            core_id(command_ids::core::PROJECT_NEW),
            serde_json::Value::Null,
            IconName::FolderPlus,
        );
        let mut items = if self.project.is_some() {
            vec![
                open_item,
                new_item,
                MenuEntry::new(
                    "Exit project",
                    core_id(command_ids::core::PROJECT_TERMINAL_HERE),
                    serde_json::Value::Null,
                    IconName::SquareTerminal,
                ),
            ]
        } else if self.settings.is_project(&self.terminal_folder(cx)) {
            vec![
                open_item,
                new_item,
                MenuEntry::new(
                    "Enter project",
                    core_id(command_ids::core::PROJECT_ENTER),
                    serde_json::Value::Null,
                    IconName::LogIn,
                ),
            ]
        } else {
            vec![
                open_item,
                new_item,
                MenuEntry::new(
                    "Make this folder a project",
                    core_id(command_ids::core::PROJECT_PROJECT_HERE),
                    serde_json::Value::Null,
                    IconName::FolderPlus,
                ),
            ]
        };
        items.push(MenuEntry::new(
            "Toggle workspace switcher",
            core_id(command_ids::core::APP_TOGGLE_SWITCHER),
            serde_json::Value::Null,
            IconName::PanelLeft,
        ));
        let context = self.plugin_menu_context(MenuTarget::Global, position, cx);
        self.append_plugin_menu(MenuTarget::Global, &mut items, &context);
        self.overlays.menu = Some(Menu {
            position,
            items,
            highlight: None,
            terminal: None,
        });
        cx.notify();
    }

    /// A plain project click opens it; Shift-click extends, and Ctrl/Cmd-click toggles a row
    /// in the batch selection without closing the switcher.
    pub(in crate::workspace) fn switcher_project_clicked(
        &mut self,
        path: PathBuf,
        shift: bool,
        toggle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !shift && !toggle {
            self.switcher.visible = false;
            self.switcher.cursor = None;
            self.clear_switcher_selection();
            self.open_project_path(&path, window, cx);
            cx.notify();
            return;
        }
        self.tabs.sidebar_focus = None;
        self.tabs.focus = false;
        self.focus.focus(window, cx);
        self.switcher.cursor = Some(super::switcher::SwitcherTarget::Project(path.clone()));
        if shift {
            self.select_switcher_project_range(&path);
        } else {
            self.toggle_switcher_project(&path);
        }
        cx.notify();
    }

    /// Extend the switcher's project selection from its anchor to `path`.
    fn select_switcher_project_range(&mut self, path: &Path) {
        let rows = self.switcher_visible_projects();
        let anchor = self
            .switcher
            .selection_anchor
            .clone()
            .unwrap_or_else(|| path.to_path_buf());
        let from = rows.iter().position(|row| same_path(row, &anchor));
        let to = rows.iter().position(|row| same_path(row, path));
        if let (Some(from), Some(to)) = (from, to) {
            let (start, end) = if from <= to { (from, to) } else { (to, from) };
            self.switcher.selected = rows[start..=end].iter().cloned().collect();
        } else {
            self.switcher.selected.clear();
            self.switcher.selected.insert(path.to_path_buf());
            self.switcher.selection_anchor = Some(path.to_path_buf());
        }
        if self.switcher.selection_anchor.is_none() {
            self.switcher.selection_anchor = Some(path.to_path_buf());
        }
    }

    /// Add or remove one project row from the switcher's batch selection.
    fn toggle_switcher_project(&mut self, path: &Path) {
        if let Some(existing) = self
            .switcher
            .selected
            .iter()
            .find(|selected| same_path(selected, path))
            .cloned()
        {
            self.switcher.selected.remove(&existing);
        } else {
            self.switcher.selected.insert(path.to_path_buf());
        }
        self.switcher.selection_anchor = Some(path.to_path_buf());
    }

    /// Make the right-clicked project the menu target, keeping an existing multi-selection.
    fn switcher_menu_targets(&mut self, root: &Path) -> Vec<PathBuf> {
        if !self
            .switcher
            .selected
            .iter()
            .any(|selected| same_path(selected, root))
        {
            self.switcher.selected.clear();
            self.switcher.selected.insert(root.to_path_buf());
            self.switcher.selection_anchor = Some(root.to_path_buf());
        }
        self.switcher.cursor = Some(super::switcher::SwitcherTarget::Project(root.to_path_buf()));
        let mut targets: Vec<PathBuf> = self.switcher.selected.iter().cloned().collect();
        if targets.is_empty() {
            targets.push(root.to_path_buf());
        }
        targets.sort();
        targets
    }

    /// Right-click on a project row in the workspace switcher: Archive/Unarchive and Delete.
    pub(super) fn open_project_menu(
        &mut self,
        root: PathBuf,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_overlays();
        if self.remote_project_for_root(&root).is_some() {
            // Remote projects live in the remote-project store, not the local project
            // registry, and their remote working folders are never touched.
            let path = root.to_string_lossy().into_owned();
            let args = serde_json::json!({ "path": path.as_str(), "paths": [path] });
            self.overlays.menu = Some(Menu {
                position,
                items: vec![MenuEntry::new(
                    "Delete",
                    core_id(command_ids::core::PROJECT_DELETE),
                    args,
                    IconName::Trash,
                )],
                highlight: None,
                terminal: None,
            });
            cx.notify();
            return;
        }
        let paths = self.switcher_menu_targets(&root);
        let all_archived = paths
            .iter()
            .all(|path| self.settings.store().is_archived(path));
        let path_args: Vec<String> = paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        let args = serde_json::json!({
            "path": root.to_string_lossy(),
            "paths": path_args,
        });
        let archive_item = if all_archived {
            MenuEntry::new(
                "Unarchive",
                core_id(command_ids::core::PROJECT_UNARCHIVE),
                args.clone(),
                IconName::ArchiveRestore,
            )
        } else {
            MenuEntry::new(
                "Archive",
                core_id(command_ids::core::PROJECT_ARCHIVE),
                args.clone(),
                IconName::Archive,
            )
        };
        let items = vec![
            archive_item,
            MenuEntry::new(
                "Delete",
                core_id(command_ids::core::PROJECT_DELETE),
                args,
                IconName::Trash,
            ),
        ];
        self.overlays.menu = Some(Menu {
            position,
            items,
            highlight: None,
            terminal: None,
        });
        cx.notify();
    }

    /// Hide the projects from the active Projects list, keeping their data and Archived
    /// rows that can unarchive or delete them.
    pub(in crate::workspace) fn archive_projects(
        &mut self,
        roots: &[PathBuf],
        cx: &mut Context<Self>,
    ) {
        let mut any_archived = false;
        for root in roots {
            if let Err(error) = self.settings.store().archive(root) {
                tracing::error!(%error, path = %root.display(), "projects: could not archive");
                self.overlays.error = Some(SharedString::from(format!(
                    "Could not archive {}: {error}",
                    display_path(root)
                )));
            } else {
                any_archived = true;
            }
        }
        if any_archived {
            // Show the archived rows right away, so the action has visible feedback and
            // the projects can be brought back from the same panel.
            self.switcher.archived_expanded = true;
        }
        self.refresh_switcher_projects();
        self.ensure_switcher_cursor();
        cx.notify();
    }

    /// Put archived projects back in the active Projects list.
    pub(in crate::workspace) fn unarchive_projects(
        &mut self,
        roots: &[PathBuf],
        cx: &mut Context<Self>,
    ) {
        let mut remembered = false;
        for root in roots {
            if let Err(error) = self.settings.store().unarchive(root) {
                tracing::error!(%error, path = %root.display(), "projects: could not unarchive");
                self.overlays.error = Some(SharedString::from(format!(
                    "Could not unarchive {}: {error}",
                    display_path(root)
                )));
            } else {
                // A project whose data lives beside its working directory has no registry
                // entry to bring it back: keep it in the recent list so unarchiving never
                // drops it from both lists.
                remembered |= self.settings.remember_project(root);
            }
        }
        if remembered && !cfg!(test) {
            self.settings
                .write_recent_projects(cx.background_executor().is_test());
        }
        self.refresh_switcher_projects();
        if self.switcher.archived.is_empty() {
            self.switcher.archived_expanded = false;
        }
        self.ensure_switcher_cursor();
        cx.notify();
    }

    /// Forget one project and move its voidterm data folder to the projects folder's trash.
    #[cfg(test)]
    pub(super) fn delete_project(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.delete_projects(&[root.to_path_buf()], window, cx);
    }

    /// Forget projects and move their voidterm data folders to the projects folder's trash.
    ///
    /// The working directories themselves are never removed. Deleting the open project
    /// returns the window to terminal mode in the folder it was working in.
    pub(in crate::workspace) fn delete_projects(
        &mut self,
        roots: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.confirm_project_delete = None;
        let deleting_open = self
            .project
            .as_ref()
            .is_some_and(|project| roots.iter().any(|root| same_path(&project.root, root)));
        if deleting_open {
            let fallback = self.work_dir.clone();
            self.open_terminal_mode(&fallback, window, cx);
        }
        let mut forgot = false;
        let mut remote_forgot = false;
        for root in roots {
            if let Some((remote_id, remote_root)) = self.remote_project_for_root(root) {
                let data_dir = file_service::project_data_dir(&remote_id, &remote_root);
                let cache_key = data_dir.canonicalize().unwrap_or_else(|_| data_dir.clone());
                ProjectSpaces::forget(&cache_key, cx);
                let mirror = file_service::mirror_path(&remote_id, &remote_root).ok();
                if self
                    .remote_projects_store
                    .remove(remote_id.as_str(), &remote_root)
                {
                    remote_forgot = true;
                }
                if let Some(mirror) = mirror
                    && let Err(error) = fs::remove_dir_all(&mirror)
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::error!(%error, path = %mirror.display(), "remote project: could not remove mirror");
                }
                if let Err(error) = fs::remove_dir_all(&data_dir)
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::error!(%error, path = %data_dir.display(), "remote project: could not remove local data");
                }
                continue;
            }
            let data_dir = self.settings.project_data_dir(root);
            let cache_key = data_dir.canonicalize().unwrap_or(data_dir);
            match self.settings.store().delete(root) {
                Ok(()) => {
                    ProjectSpaces::forget(&cache_key, cx);
                    forgot |= self.settings.forget_project(root);
                }
                Err(error) => {
                    tracing::error!(%error, path = %root.display(), "projects: could not delete");
                    self.overlays.error = Some(SharedString::from(format!(
                        "Could not delete {}: {error}",
                        display_path(root)
                    )));
                }
            }
        }
        if remote_forgot {
            if let Err(error) = self
                .remote_projects_store
                .save_to(&self.remote_projects_path)
            {
                tracing::error!(%error, "remotes: could not save remote projects");
                self.overlays.error = Some(SharedString::from(error));
            }
        }
        if forgot && !cfg!(test) {
            self.settings
                .write_recent_projects(cx.background_executor().is_test());
        }
        self.switcher
            .selected
            .retain(|selected| !roots.iter().any(|root| same_path(selected, root)));
        if self
            .switcher
            .selection_anchor
            .as_ref()
            .is_some_and(|anchor| roots.iter().any(|root| same_path(anchor, root)))
        {
            self.switcher.selection_anchor = None;
        }
        self.refresh_switcher_projects();
        if self.switcher.archived.is_empty() {
            self.switcher.archived_expanded = false;
        }
        self.ensure_switcher_cursor();
        cx.notify();
    }

    /// Open `root` as the window's project.
    ///
    /// The project is the directory the user works in; its data lives in the projects
    /// folder, and the folder gets one the first time it is opened.
    pub(super) fn open_project(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.settings.open_project_cached(root) {
            Ok(project) => self.adopt_project(project, true, window, cx),
            Err(problem) => {
                tracing::error!(%problem, "project: could not open {}", root.display());
                if let Some(dialog) = self.overlays.new_project.as_mut() {
                    dialog.error = Some(SharedString::from(problem.to_string()));
                } else {
                    self.overlays.error = Some(SharedString::from(problem.to_string()));
                }
                cx.notify();
            }
        }
    }

    /// Open a project row: a remembered remote project reconnects and opens remotely,
    /// otherwise the path is a local project directory.
    pub(in crate::workspace) fn open_project_path(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((remote_id, remote_root)) = self.remote_project_for_root(path) {
            if self
                .project
                .as_ref()
                .is_some_and(|project| same_path(&project.root, path))
            {
                return;
            }
            self.open_remote_project(&remote_id, &remote_root, window, cx);
        } else {
            self.open_project(path, window, cx);
        }
    }

    /// Make an already opened project the window's project.
    pub(in crate::workspace) fn adopt_project(
        &mut self,
        project: Project,
        record_recent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project_is_remote = project.remote_origin().is_some();
        {
            // The session the window is leaving belongs to the project (or terminal
            // mode) it was showing: write it before rebinding to the next one.
            let owns_session = self.session.path.is_some();
            if owns_session {
                self.flush_session(cx);
            }
            let root = project.root.clone();
            let files_collapsed = if project_is_remote {
                false
            } else {
                project.files_collapsed()
            };
            let files_show_hidden = project.files_show_hidden();
            let files_show_ignored = project.files_show_ignored();
            let files_expanded_roots = project.files_expanded_roots();
            let project_name = project.name.clone();
            let data_dir = project.data_dir.clone();
            let seed_spaces = Self::spaces_from_project(&project);
            self.work_dir = root.clone();
            self.snippets = Some(Arc::new(SnippetStore::new(project.snippets_dir())));
            self.base_env = project
                .startup()
                .env
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            if record_recent && !cfg!(test) {
                self.settings
                    .record_project_async(&root, cx.background_executor().is_test());
            }
            // The project must already be bound before spaces and terminals are adopted:
            // a new remote project's first terminal has to open on the remote host, not
            // as a local shell rooted at the mirror path.
            self.project = Some(project);
            if project_is_remote
                && let Some(project) = self.project.as_mut()
                && let Err(problem) = project.set_files_collapsed(false)
            {
                tracing::error!(%problem, "project: could not save the file tree's state");
            }
            // Every window of the project shares its tabs and terminals. The set stays
            // alive for the process, so returning to a project keeps its live shells.
            let (spaces, created) = ProjectSpaces::get(data_dir, move || seed_spaces, cx);
            self.adopt_spaces(spaces, window, cx);
            // The tree's fold and its hidden-file setting belong to the project: they
            // come back the way this project left them.
            self.content.tree.collapsed = files_collapsed;
            self.content.tree.show_hidden = files_show_hidden;
            self.content.tree.show_ignored = files_show_ignored;
            self.content.tree.load_expanded_roots(files_expanded_roots);
            self.content.tree.focused = false;
            self.content.tree.drop_target = None;
            self.content.tree_filter = None;
            self.content.tree_filter_events = None;
            self.publish(auto::Event::ProjectOpened {
                root: root.to_string_lossy().into_owned(),
                name: project_name,
            });
            if project_is_remote {
                self.content.disk_watch = None;
            } else {
                self.ensure_disk_watch(&root);
            }
            self.dismiss_overlays();
            self.overlays.error = None;
            let restore = if owns_session {
                // A newly made set restores the project's saved shape; a set already
                // live from an earlier visit keeps the tabs and terminals it has.
                self.bind_session(created, RestoreFollowUp::OpenProject, window, cx)
            } else {
                SessionRestore::NoSession
            };
            if restore == SessionRestore::NoSession {
                if self.spaces.set.read(cx).is_empty() {
                    // A project with no notes still gets a terminal: a path space rooted at
                    // the project, instead of the empty page.
                    self.create_path_space(window, cx);
                } else {
                    self.activate(0, window, cx);
                    // A live or fresh set opens on the note; a restoring session shows
                    // its own tabs when they land.
                    self.open_document(window, cx);
                }
            }
            self.sync_file_tree(cx);
            self.start_project_plugins(cx);
            if self.switcher.visible {
                // The open project is already in the switcher's list: opening it
                // changes no known project, so no registry read or directory stats.
                self.remember_switcher_project(&root);
                self.switcher.cursor = Some(self.switcher_default_target());
            }
            cx.notify();
        }
    }

    /// Leave project mode: the window shows the app's terminal-mode spaces, with one for
    /// `root`.
    pub(super) fn open_terminal_mode(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owns_session = self.session.path.is_some();
        if owns_session {
            self.flush_session(cx);
        }
        self.work_dir = root.to_path_buf();
        if self.project.take().is_some() {
            self.publish(auto::Event::ProjectClosed);
        }
        self.ensure_disk_watch(root);
        self.snippets = None;
        self.base_env.clear();
        // The spaces belong to the app now: every window of the app shows them, and the
        // directory the window was pointed at is a space of its own.
        let (spaces, created) = TerminalSpaces::ensure(cx);
        self.adopt_spaces(spaces, window, cx);
        self.dismiss_overlays();
        self.overlays.error = None;
        let restore = if owns_session {
            self.bind_session(created, RestoreFollowUp::Terminal, window, cx)
        } else {
            SessionRestore::NoSession
        };
        if restore == SessionRestore::NoSession {
            let index = self.ensure_path_space(root, cx);
            self.activate(index, window, cx);
        }
        self.sync_file_tree(cx);
        if self.switcher.visible {
            self.switcher.cursor = Some(super::switcher::SwitcherTarget::Terminal);
        }
    }
}
