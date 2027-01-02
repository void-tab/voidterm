//! The tree's name prompt: naming a new file or folder, renaming an entry, and the card
//! the prompt is drawn in.

use super::*;

use super::helpers::{tree_io_error, validate_tree_name};

/// What the file tree's name prompt is for.
#[derive(Clone)]
pub(in crate::workspace) enum TreePromptKind {
    /// Create a directory in a directory.
    NewFolder { dir: PathBuf },
    /// Rename an entry.
    Rename { path: PathBuf },
    /// Create a file on a remote host.
    RemoteNewFile { host: String, dir: String },
    /// Create a directory on a remote host.
    RemoteNewFolder { host: String, dir: String },
    /// Rename an entry on a remote host.
    RemoteRename { host: String, path: String },
}

impl TreePromptKind {
    fn heading(&self) -> SharedString {
        match self {
            Self::RemoteNewFile { .. } => "New file".into(),
            Self::NewFolder { .. } | Self::RemoteNewFolder { .. } => "New folder".into(),
            Self::Rename { path } => format!("Rename \u{201c}{}\u{201d}", file_name(path)).into(),
            Self::RemoteRename { path, .. } => {
                format!("Rename \u{201c}{}\u{201d}", remote_basename(path)).into()
            }
        }
    }

    fn placeholder(&self) -> &'static str {
        match self {
            Self::RemoteNewFile { .. } => "File name",
            Self::NewFolder { .. } | Self::RemoteNewFolder { .. } => "Folder name",
            Self::Rename { .. } | Self::RemoteRename { .. } => "New name",
        }
    }

    fn action_label(&self) -> &'static str {
        match self {
            Self::NewFolder { .. } | Self::RemoteNewFile { .. } | Self::RemoteNewFolder { .. } => {
                "Create"
            }
            Self::Rename { .. } | Self::RemoteRename { .. } => "Rename",
        }
    }

    fn hint(&self) -> &'static str {
        match self {
            Self::NewFolder { .. } | Self::RemoteNewFile { .. } | Self::RemoteNewFolder { .. } => {
                "Enter creates, Escape closes"
            }
            Self::Rename { .. } | Self::RemoteRename { .. } => "Enter renames, Escape closes",
        }
    }
}

/// The disk or agent work a tree name prompt runs off the UI thread.
enum TreePromptJob {
    LocalNewFolder {
        dir: PathBuf,
        path: PathBuf,
    },
    LocalRename {
        from: PathBuf,
        to: PathBuf,
    },
    RemoteWrite {
        rpc: ::remote::AgentRpc,
        path: String,
    },
    RemoteCreateDir {
        rpc: ::remote::AgentRpc,
        path: String,
    },
    RemoteRename {
        rpc: ::remote::AgentRpc,
        from: String,
        to: String,
        mirror: Option<(PathBuf, PathBuf)>,
    },
}

/// What a finished tree prompt job needs the UI to do.
enum TreePromptOutcome {
    LocalCreated {
        dir: PathBuf,
        path: PathBuf,
    },
    LocalRenamed {
        from: PathBuf,
        to: PathBuf,
    },
    RemoteChanged,
    RemoteRenamed {
        mirror: Option<(PathBuf, PathBuf)>,
        remote_path: String,
    },
}

/// Run a tree prompt's disk or agent work; blocking is fine on the background executor.
fn run_tree_prompt(job: TreePromptJob) -> Result<TreePromptOutcome, String> {
    match job {
        TreePromptJob::LocalNewFolder { dir, path } => {
            fs::create_dir(&path).map_err(|error| tree_io_error("create the folder", &error))?;
            Ok(TreePromptOutcome::LocalCreated { dir, path })
        }
        TreePromptJob::LocalRename { from, to } => {
            if to.symlink_metadata().is_ok() {
                let name = to
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                return Err(format!(
                    "A file or folder named \u{201c}{name}\u{201d} already exists"
                ));
            }
            fs::rename(&from, &to).map_err(|error| tree_io_error("rename it", &error))?;
            Ok(TreePromptOutcome::LocalRenamed { from, to })
        }
        TreePromptJob::RemoteWrite { rpc, path } => {
            rpc.write_file(&path, &[])
                .map_err(|error| format!("Could not create the file: {error}"))?;
            Ok(TreePromptOutcome::RemoteChanged)
        }
        TreePromptJob::RemoteCreateDir { rpc, path } => {
            rpc.create_dir(&path)
                .map_err(|error| tree_io_error_from("create the folder", &error))?;
            Ok(TreePromptOutcome::RemoteChanged)
        }
        TreePromptJob::RemoteRename {
            rpc,
            from,
            to,
            mirror,
        } => {
            rpc.rename(&from, &to)
                .map_err(|error| tree_io_error_from("rename it", &error))?;
            Ok(TreePromptOutcome::RemoteRenamed {
                mirror,
                remote_path: to,
            })
        }
    }
}

/// The name prompt for a new entry or a rename in the file tree.
pub(in crate::workspace) struct TreePrompt {
    pub(in crate::workspace) input: Entity<InputState>,
    pub(in crate::workspace) kind: TreePromptKind,
    pub(in crate::workspace) error: Option<SharedString>,
    /// Whether the entry is being created or renamed on disk right now.
    pub(in crate::workspace) pending: bool,
    _events: Subscription,
}

impl Workspace {
    /// Ask for the name of a new entry, or the new name of an existing one.
    pub(in crate::workspace) fn open_tree_prompt(
        &mut self,
        kind: TreePromptKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_overlays();
        let initial = match &kind {
            TreePromptKind::Rename { path } => file_name(path),
            TreePromptKind::RemoteRename { path, .. } => remote_basename(path).to_owned(),
            _ => String::new(),
        };
        let placeholder = SharedString::from(kind.placeholder());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        if !initial.is_empty() {
            input.update(cx, |input, cx| {
                input.set_value(initial, window, cx);
                input.select_all(window, cx);
            });
        }
        let events = cx.subscribe_in(
            &input,
            window,
            |workspace, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => workspace.submit_tree_prompt(window, cx),
                InputEvent::Change => {
                    if let Some(prompt) = workspace.overlays.tree_prompt.as_mut() {
                        prompt.error = None;
                    }
                    cx.notify();
                }
                _ => {}
            },
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.documents.tree_prompt_request += 1;
        self.overlays.tree_prompt = Some(TreePrompt {
            input,
            kind,
            error: None,
            pending: false,
            _events: events,
        });
        cx.notify();
    }

    /// Enter in the tree's name prompt: create or rename the entry.
    pub(in crate::workspace) fn submit_tree_prompt(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(prompt) = self.overlays.tree_prompt.as_ref() else {
            return;
        };
        if prompt.pending {
            return;
        }
        let kind = prompt.kind.clone();
        let value = prompt.input.read(cx).value().trim().to_owned();
        let name = match validate_tree_name(&value) {
            Ok(name) => name.to_owned(),
            Err(error) => {
                if let Some(prompt) = self.overlays.tree_prompt.as_mut() {
                    prompt.error = Some(SharedString::from(error));
                }
                cx.notify();
                return;
            }
        };
        let job = match self.prepare_tree_prompt(&kind, &name, cx) {
            Ok(Some(job)) => job,
            Ok(None) => {
                self.documents.tree_prompt_request += 1;
                self.overlays.tree_prompt = None;
                self.persist_tree_expanded();
                self.watch_disk(cx);
                cx.notify();
                return;
            }
            Err(error) => {
                if let Some(prompt) = self.overlays.tree_prompt.as_mut() {
                    prompt.error = Some(SharedString::from(error));
                }
                cx.notify();
                return;
            }
        };
        self.documents.tree_prompt_request += 1;
        let request = self.documents.tree_prompt_request;
        if let Some(prompt) = self.overlays.tree_prompt.as_mut() {
            prompt.pending = true;
            prompt.error = None;
        }
        cx.notify();
        cx.spawn(async move |workspace, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { run_tree_prompt(job) })
                .await;
            workspace
                .update(cx, |workspace, cx| {
                    workspace.finish_tree_prompt(request, result, cx);
                })
                .ok();
        })
        .detach();
    }

    /// The background job the tree's name prompt will run, or `None` when the new
    /// name is already the current one.
    fn prepare_tree_prompt(
        &mut self,
        kind: &TreePromptKind,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<Option<TreePromptJob>, String> {
        match kind {
            TreePromptKind::NewFolder { dir } => Ok(Some(TreePromptJob::LocalNewFolder {
                dir: dir.clone(),
                path: dir.join(name),
            })),
            TreePromptKind::Rename { path } => {
                let parent = path.parent().unwrap_or_else(|| Path::new(""));
                let to = parent.join(name);
                if to == *path {
                    return Ok(None);
                }
                Ok(Some(TreePromptJob::LocalRename {
                    from: path.clone(),
                    to,
                }))
            }
            TreePromptKind::RemoteNewFile { host, dir } => {
                let agent = self.remote_agent_for(host, cx).ok_or_else(|| {
                    format!("{host} is not connected yet; retry once it finishes connecting")
                })?;
                Ok(Some(TreePromptJob::RemoteWrite {
                    rpc: agent.rpc(),
                    path: remote_join(dir, name),
                }))
            }
            TreePromptKind::RemoteNewFolder { host, dir } => {
                let agent = self.remote_agent_for(host, cx).ok_or_else(|| {
                    format!("{host} is not connected yet; retry once it finishes connecting")
                })?;
                Ok(Some(TreePromptJob::RemoteCreateDir {
                    rpc: agent.rpc(),
                    path: remote_join(dir, name),
                }))
            }
            TreePromptKind::RemoteRename { host, path } => {
                let parent = remote_parent(path);
                let to = remote_join(&parent, name);
                if to == *path {
                    return Ok(None);
                }
                let agent = self.remote_agent_for(host, cx).ok_or_else(|| {
                    format!("{host} is not connected yet; retry once it finishes connecting")
                })?;
                let mirror = match (
                    self.remote_mirror_path(host, path),
                    self.remote_mirror_path(host, &to),
                ) {
                    (Some(old), Some(new)) => Some((old, new)),
                    _ => None,
                };
                Ok(Some(TreePromptJob::RemoteRename {
                    rpc: agent.rpc(),
                    from: path.clone(),
                    to,
                    mirror,
                }))
            }
        }
    }

    /// Apply the result of the tree prompt's background job.
    fn finish_tree_prompt(
        &mut self,
        request: u64,
        result: Result<TreePromptOutcome, String>,
        cx: &mut Context<Self>,
    ) {
        let current = self.documents.tree_prompt_request == request;
        match result {
            Ok(outcome) => {
                if current {
                    self.overlays.tree_prompt = None;
                }
                match outcome {
                    TreePromptOutcome::LocalCreated { dir, path } => {
                        self.content.tree.expand(&dir);
                        self.content.tree.reveal_path(&path);
                    }
                    TreePromptOutcome::LocalRenamed { from, to } => {
                        // An open editor follows the file to its new name.
                        self.retarget_open_paths(&from, &to, cx);
                        self.content.tree.rename_prefix(&from, &to);
                        if let Some(clipboard) = self.content.tree_clipboard.as_mut() {
                            for clipboard_path in clipboard.paths.iter_mut() {
                                if let Ok(rest) = clipboard_path.strip_prefix(&from) {
                                    let moved = if rest.as_os_str().is_empty() {
                                        to.clone()
                                    } else {
                                        to.join(rest)
                                    };
                                    *clipboard_path = moved;
                                }
                            }
                        }
                        self.content.tree.reveal_path(&to);
                    }
                    TreePromptOutcome::RemoteChanged => {
                        self.refresh_active_remote_tree(cx);
                    }
                    TreePromptOutcome::RemoteRenamed {
                        mirror,
                        remote_path,
                    } => {
                        if let Some((old, new)) = mirror {
                            if let Some(parent) = new.parent() {
                                let _ = fs::create_dir_all(parent);
                            }
                            let _ = fs::rename(&old, &new);
                            self.file_service.relocate(&old, &new, &remote_path);
                            self.retarget_open_paths(&old, &new, cx);
                        }
                        self.refresh_active_remote_tree(cx);
                    }
                }
                self.persist_tree_expanded();
                // The tree is read again: what changed on disk shows now.
                self.watch_disk(cx);
                cx.notify();
            }
            Err(error) => {
                if current && let Some(prompt) = self.overlays.tree_prompt.as_mut() {
                    prompt.pending = false;
                    prompt.error = Some(SharedString::from(error));
                } else {
                    self.overlays.error = Some(SharedString::from(error));
                }
                cx.notify();
            }
        }
    }

    /// The tree's name prompt, drawn over the window.
    pub(in crate::workspace) fn tree_prompt_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let prompt = self.overlays.tree_prompt.as_ref()?;
        let input = prompt.input.clone();
        let error = prompt.error.clone();
        let heading = prompt.kind.heading();
        let action_label = prompt.kind.action_label();
        let hint = prompt.kind.hint();
        let workspace = cx.entity();
        let on_cancel = {
            let workspace = workspace.clone();
            move |_: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.tree_prompt = None;
                    cx.notify();
                });
            }
        };
        let on_backdrop = on_cancel.clone();
        let on_submit = {
            let workspace = workspace.clone();
            move |window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.submit_tree_prompt(window, cx);
                });
            }
        };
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
        let mut card = div()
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
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(color(theme::muted()))
                    .child(heading),
            )
            .child(field)
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(color(theme::dim()))
                    .child(hint),
            );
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
                .child(Button::new("tree-prompt-cancel").label("Cancel").on_click({
                    let workspace = cx.entity();
                    move |_, _, cx| {
                        workspace.update(cx, |workspace, cx| {
                            workspace.overlays.tree_prompt = None;
                            cx.notify();
                        });
                    }
                }))
                .child(
                    Button::new("tree-prompt-submit")
                        .label(action_label)
                        .on_click(move |_, window, cx| on_submit(window, cx)),
                ),
        );
        let card = primitives::enter_rise("tree-prompt-card", card, primitives::ENTER_TRAVEL);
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
        Some(primitives::enter_backdrop("tree-prompt-backdrop", overlay).into_any_element())
    }
}

/// Join a child name onto a remote directory path.
fn remote_join(parent: &str, name: &str) -> String {
    if parent.is_empty() || parent == "~" {
        format!("~/{name}")
    } else if parent == "/" {
        format!("/{name}")
    } else {
        format!("{}/{}", parent.trim_end_matches('/'), name)
    }
}

/// The directory part of a remote path.
fn remote_parent(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some(("", _)) => "/".to_owned(),
        Some((parent, _)) if !parent.is_empty() => parent.to_owned(),
        _ => "~".to_owned(),
    }
}

/// The last component of a remote path.
fn remote_basename(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

/// Turn a remote agent's error text into a prompt message.
fn tree_io_error_from(action: &str, error: &str) -> String {
    if error.to_lowercase().contains("exists") {
        "A file or folder with that name already exists".to_owned()
    } else {
        format!("Could not {action}: {error}")
    }
}
