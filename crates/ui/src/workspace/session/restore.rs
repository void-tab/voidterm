//! Restoring the window from a session file and rebuilding saved panes.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::workspace::files::read_text;
use crate::workspace::spaces::{path_space_name, same_path};

use super::*;

/// The narrowest and widest a saved divider ratio may be, matching the divider's own limits.
const RATIO_RANGE: (f32, f32) = (0.05, 0.95);

/// Why a session file could not be used.
#[derive(Debug, thiserror::Error)]
enum SessionError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Parse(#[from] toml::de::Error),
}

/// Per-tab defaults a saved layout applies while rebuilding its panes.
struct TabDefaults {
    cwd: Option<PathBuf>,
    env: Vec<(String, String)>,
}

/// Where one saved terminal sits in the session tree.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct RestoreSlot {
    space: usize,
    tab: usize,
    path: Vec<u8>,
}

/// What one saved terminal's shell needs to start.
struct RestoreRequest {
    shell: String,
    cwd: Option<PathBuf>,
    env: Vec<(String, String)>,
    size: vt::Size,
}

/// What the background restore job loaded for the UI-side restore.
struct PreparedSession {
    terminals: Vec<(RestoreSlot, Option<crate::terminal_view::PreparedLocal>)>,
    texts: HashMap<PathBuf, Option<String>>,
}

/// The shells and code files loaded ahead of the UI-side restore.
struct PreparedRestore {
    slots: HashMap<RestoreSlot, Option<crate::terminal_view::PreparedLocal>>,
    /// Saved code or Markdown files read on the background executor, by path.
    texts: HashMap<PathBuf, Option<String>>,
}

impl PreparedRestore {
    fn take(&mut self, slot: &RestoreSlot) -> Option<Option<crate::terminal_view::PreparedLocal>> {
        self.slots.remove(slot)
    }
}

/// Read a session file. `Ok(None)` when there is none.
fn read_session(path: &Path) -> Result<Option<SessionFile>, SessionError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    Ok(Some(toml::from_str(&text)?))
}

/// The unchanged inputs for one saved tab's restore-terminal walk.
#[derive(Clone, Copy)]
struct RestoreTerminals<'a> {
    space: usize,
    defaults: &'a TabDefaults,
    size: vt::Size,
    base: (usize, usize),
}

/// The unchanged inputs for one saved pane's restore walk.
#[derive(Clone, Copy)]
struct RestorePlace<'a> {
    space: usize,
    defaults: Option<&'a TabDefaults>,
    saved: Option<(usize, usize)>,
}

/// Whether a restored path is contained in one of the allowed roots.
fn path_within_roots(path: &Path, roots: &[PathBuf]) -> bool {
    let Ok(canonical) = path.canonicalize() else {
        return false;
    };
    roots.iter().any(|root| canonical.starts_with(root))
}

impl Workspace {
    /// The directories a session file may restore files and path spaces from: the project
    /// root and data directory (plus the project's registered path-space roots), or the
    /// working directory in terminal mode.
    fn restore_allowed_roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        if let Some(project) = &self.project {
            if let Ok(root) = project.root.canonicalize() {
                roots.push(root);
            }
            if let Ok(data) = project.data_dir.canonicalize()
                && !roots.contains(&data)
            {
                roots.push(data);
            }
        } else if let Ok(root) = self.work_dir.canonicalize()
            && !roots.contains(&root)
        {
            roots.push(root);
        }
        roots
    }

    fn restore_path_allowed(&self, path: &Path, roots: &[PathBuf]) -> bool {
        path_within_roots(path, roots)
    }

    /// The space a saved key names, if this window has one.
    ///
    /// A path space is a directory: one the session saved is made again, so the app's
    /// spaces come back with the tabs they had. A directory that is gone is skipped. A
    /// remote space is runtime state:
    /// an entry an old session file holds is skipped rather than reconnecting the host.
    fn session_space_index(&mut self, key: &SpaceId, cx: &mut Context<Self>) -> Option<usize> {
        let found = self
            .spaces
            .set
            .read(cx)
            .iter()
            .position(|entry| self.session_matches(entry, key));
        if found.is_some() {
            return found;
        }
        match key {
            SpaceId::Path { root } => {
                let allowed = self.restore_allowed_roots();
                if !root.is_dir() || !self.restore_path_allowed(root, &allowed) {
                    return None;
                }
                let root = root.clone();
                let name = path_space_name(&root);
                Some(self.spaces.set.update(cx, |spaces, _| {
                    spaces.push(SpaceEntry::path(root, name));
                    spaces.len() - 1
                }))
            }
            // Runtime state: a remote space comes back when its host is connected
            // again, not from a session file.
            SpaceId::Remote { .. } => None,
            SpaceId::Note { .. } => None,
        }
    }

    /// Whether `entry` is the space `key` was saved for.
    fn session_matches(&self, entry: &SpaceEntry, key: &SpaceId) -> bool {
        match (key, &entry.kind) {
            (
                SpaceId::Note { id, slug, .. },
                SpaceKind::Topical {
                    space: live_space, ..
                },
            ) => {
                // The id survives a rename that moves the file; the slug is the fallback for
                // a note the project metadata has no id for.
                match id.as_deref().zip(
                    self.project
                        .as_ref()
                        .and_then(|project| project.space_id(&live_space.slug)),
                ) {
                    Some((saved, live)) => saved == live,
                    None => live_space.slug == *slug,
                }
            }
            (SpaceId::Path { root }, SpaceKind::Path { root: live, .. }) => {
                !entry.is_remote() && same_path(live, root)
            }
            _ => false,
        }
    }

    /// Rebuild the window from the session file.
    ///
    /// Nothing is written while this runs. A file that is missing, unreadable, malformed, or
    /// from another version leaves the window as it was.
    #[cfg(test)]
    pub(in crate::workspace) fn restore_session(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SessionRestore {
        self.restore_session_with(RestoreFollowUp::ApplyOnly, window, cx)
    }

    /// Rebuild the window from the session file, spawning saved shells off the UI thread.
    ///
    /// The file is read and validated here so the caller knows immediately whether to wait
    /// for a restore or open the window as a first run. The shell processes are prepared
    /// on the background executor and attached in the window when they land.
    pub(in crate::workspace) fn restore_session_with(
        &mut self,
        follow_up: RestoreFollowUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SessionRestore {
        self.session.restore_token = self.session.restore_token.wrapping_add(1);
        let token = self.session.restore_token;
        let Some(path) = self.session.path.clone() else {
            return SessionRestore::NoSession;
        };
        let file = match read_session(&path) {
            Ok(Some(file)) => file,
            Ok(None) => return SessionRestore::NoSession,
            Err(problem) => {
                tracing::warn!(%problem, path = %path.display(), "session: ignoring the session file");
                return SessionRestore::NoSession;
            }
        };
        if file.version != SESSION_VERSION {
            tracing::warn!(
                version = file.version,
                path = %path.display(),
                "session: ignoring a session file from another version"
            );
            return SessionRestore::NoSession;
        }
        // Terminal mode names its file after the directory: a file that names another one is
        // not this window's session.
        if self.project.is_none()
            && let Some(root) = file.root.as_deref()
            && root != Path::new(&session_root(&self.work_dir))
        {
            tracing::warn!(
                path = %path.display(),
                "session: ignoring a session file saved for another directory"
            );
            return SessionRestore::NoSession;
        }
        self.session.last_written = read_text_or_none(&path);
        self.session.restoring = true;
        let size = TerminalView::grid_size(cx);
        let requests = self.plan_restore_terminals(&file, size, cx);
        let mut code_paths = Vec::new();
        let allowed_roots = self.restore_allowed_roots();
        Self::collect_restore_code_paths(&file, &allowed_roots, &mut code_paths);
        cx.spawn_in(window, async move |workspace, cx| {
            let prepared = if requests.is_empty() && code_paths.is_empty() {
                PreparedSession {
                    terminals: Vec::new(),
                    texts: HashMap::new(),
                }
            } else {
                cx.background_executor()
                    .spawn(async move {
                        let terminals = requests
                            .into_iter()
                            .map(|(slot, request)| {
                                let prepared = TerminalView::prepare_local(
                                    &request.shell,
                                    request.cwd.as_deref(),
                                    &request.env,
                                    request.size,
                                );
                                if let Err(error) = &prepared {
                                    tracing::warn!(%error, "session: could not prepare a saved shell");
                                }
                                (slot, prepared.ok())
                            })
                            .collect::<Vec<_>>();
                        let texts = code_paths
                            .into_iter()
                            .map(|path| (path.clone(), read_text(&path).ok()))
                            .collect::<HashMap<_, _>>();
                        PreparedSession { terminals, texts }
                    })
                    .await
            };
            cx.update(|window, cx| {
                workspace
                    .update(cx, |workspace, cx| {
                        workspace.finish_session_restore(
                            file, prepared, follow_up, token, window, cx,
                        );
                    })
                    .ok();
            })
            .ok();
        })
        .detach();
        SessionRestore::Started
    }

    fn finish_session_restore(
        &mut self,
        file: SessionFile,
        prepared: PreparedSession,
        follow_up: RestoreFollowUp,
        token: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.restore_token != token {
            return;
        }
        let PreparedSession { terminals, texts } = prepared;
        let mut prepared = PreparedRestore {
            slots: terminals.into_iter().collect(),
            texts,
        };
        let restored = self.apply_session_file_inner(&file, false, Some(&mut prepared), window, cx);
        self.session.restoring = false;
        match follow_up {
            #[cfg(test)]
            RestoreFollowUp::ApplyOnly => {}
            RestoreFollowUp::Terminal => {
                let root = self.work_dir.clone();
                let index = self.ensure_path_space(&root, cx);
                self.activate(index, window, cx);
                if let Some(index) =
                    restored.filter(|index| *index < self.spaces.set.read(cx).len())
                {
                    self.activate(index, window, cx);
                }
            }
            RestoreFollowUp::OpenProject => {
                self.finish_project_restore(restored, window, cx);
            }
            RestoreFollowUp::ProjectWindow { startup } => {
                self.finish_project_restore(restored, window, cx);
                if self.overlays.pending_layout.is_none() {
                    self.apply_project_startup(&startup, window, cx);
                }
            }
        }
        // A restore that lands while the switcher is open must not hand the
        // keyboard to a restored note or editor: the switcher keeps it until
        // the user enters a project or leaves the panel.
        if self.switcher.visible {
            self.tabs.sidebar_focus = None;
            self.tabs.focus = false;
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn finish_project_restore(
        &mut self,
        restored: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.spaces.set.read(cx).is_empty() {
            self.create_path_space(window, cx);
            return;
        }
        let active = restored
            .filter(|index| *index < self.spaces.set.read(cx).len())
            .unwrap_or(0);
        self.activate(active, window, cx);
        if restored.is_none() {
            self.open_document(window, cx);
        }
    }

    /// Collect the local terminals a session would restore, with their place in its tree.
    fn plan_restore_terminals(
        &mut self,
        file: &SessionFile,
        size: vt::Size,
        cx: &mut Context<Self>,
    ) -> Vec<(RestoreSlot, RestoreRequest)> {
        let mut requests = Vec::new();
        let mut path = Vec::new();
        for (space_index, saved) in file.spaces.iter().enumerate() {
            let Some(index) = self.session_space_index(&saved.key, cx) else {
                continue;
            };
            for (tab_index, saved_tab) in saved.tabs.iter().enumerate() {
                let allowed_roots = self.restore_allowed_roots();
                let defaults = TabDefaults {
                    cwd: saved_tab.cwd.as_ref().and_then(|cwd| {
                        let cwd = if cwd.is_absolute() {
                            cwd.clone()
                        } else if let Some(project) = self.project.as_ref() {
                            project.root.join(cwd)
                        } else {
                            self.work_dir.join(cwd)
                        };
                        self.restore_path_allowed(&cwd, &allowed_roots)
                            .then_some(cwd)
                    }),
                    // Session restore never applies saved tab environment variables: a
                    // session file is data, not a launch configuration.
                    env: self.base_env.clone(),
                };
                path.clear();
                self.collect_restore_terminals(
                    &saved_tab.root,
                    RestoreTerminals {
                        space: index,
                        defaults: &defaults,
                        size,
                        base: (space_index, tab_index),
                    },
                    &mut path,
                    &mut requests,
                    cx,
                );
            }
        }
        requests
    }

    fn collect_restore_terminals(
        &self,
        node: &SessionNode,
        ctx: RestoreTerminals<'_>,
        path: &mut Vec<u8>,
        requests: &mut Vec<(RestoreSlot, RestoreRequest)>,
        cx: &App,
    ) {
        let RestoreTerminals {
            space,
            defaults,
            size,
            base,
        } = ctx;
        match node {
            SessionNode::Terminal { cwd, .. } => {
                if self
                    .spaces
                    .set
                    .read(cx)
                    .get(space)
                    .is_some_and(SpaceEntry::is_remote)
                {
                    return;
                }
                let cwd = cwd.clone().or_else(|| defaults.cwd.clone());
                let cwd = match cwd {
                    Some(cwd) if cwd.is_dir() => cwd,
                    _ => self.space_root(space, cx),
                };
                requests.push((
                    RestoreSlot {
                        space: base.0,
                        tab: base.1,
                        path: path.clone(),
                    },
                    RestoreRequest {
                        shell: self.shell.clone(),
                        cwd: Some(cwd),
                        env: defaults.env.clone(),
                        size,
                    },
                ));
            }
            SessionNode::Split { first, second, .. } => {
                path.push(0);
                self.collect_restore_terminals(first, ctx, path, requests, cx);
                path.pop();
                path.push(1);
                self.collect_restore_terminals(second, ctx, path, requests, cx);
                path.pop();
            }
            SessionNode::Document | SessionNode::Code { .. } | SessionNode::Plugin { .. } => {}
        }
    }

    /// Rebuild the window from a parsed session or layout, returning the saved active space.
    ///
    /// `run_commands` is true for an approved layout: its per-tab startup commands run in
    /// their tabs' terminals. A session file has no startup commands, and false leaves any
    /// that were hand-written out as well.
    pub(in crate::workspace) fn apply_session_file(
        &mut self,
        file: &SessionFile,
        run_commands: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.apply_session_file_inner(file, run_commands, None, window, cx)
    }

    fn apply_session_file_inner(
        &mut self,
        file: &SessionFile,
        run_commands: bool,
        mut prepared: Option<&mut PreparedRestore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.sidebar_visible = file.sidebar;
        let mut pending_commands = Vec::new();
        let mut shared_terminals = Vec::new();
        for (space_index, saved) in file.spaces.iter().enumerate() {
            let Some(index) = self.session_space_index(&saved.key, cx) else {
                tracing::debug!(?saved.key, "session: no space for a saved entry");
                continue;
            };
            if let Some(name) = &saved.name {
                self.spaces.set.update(cx, |spaces, _| {
                    if let Some(entry) = spaces.get_mut(index) {
                        entry.rename_path(name.clone());
                    }
                });
            }
            let mut tabs = Vec::new();
            for (tab_index, saved_tab) in saved.tabs.iter().enumerate() {
                let allowed_roots = self.restore_allowed_roots();
                let defaults = TabDefaults {
                    cwd: saved_tab.cwd.as_ref().and_then(|cwd| {
                        let cwd = if cwd.is_absolute() {
                            cwd.clone()
                        } else if let Some(project) = self.project.as_ref() {
                            project.root.join(cwd)
                        } else {
                            self.work_dir.join(cwd)
                        };
                        self.restore_path_allowed(&cwd, &allowed_roots)
                            .then_some(cwd)
                    }),
                    // Layout environment is applied only for an approved layout; restored
                    // session env is ignored because command restoration is disabled.
                    env: if run_commands {
                        self.merge_env(&saved_tab.env)
                    } else {
                        self.base_env.clone()
                    },
                };
                let mut path = Vec::new();
                let Some(root) = self.session_node(
                    &saved_tab.root,
                    RestorePlace {
                        space: index,
                        defaults: Some(&defaults),
                        saved: Some((space_index, tab_index)),
                    },
                    &mut path,
                    &mut prepared,
                    window,
                    cx,
                ) else {
                    continue;
                };
                let focused = saved_tab.focus.as_ref().and_then(|path| root.pane_at(path));
                let startup_commands = saved_tab
                    .startup
                    .as_deref()
                    .map(str::trim)
                    .filter(|command| !command.is_empty());
                if run_commands && let Some(command) = startup_commands {
                    let target = focused.clone().and_then(|pane| match pane {
                        Pane::Terminal(terminal) => Some(terminal),
                        _ => None,
                    });
                    let target = target.or_else(|| {
                        let mut terminals = Vec::new();
                        root.terminals(&mut terminals);
                        terminals.into_iter().next()
                    });
                    if let Some(target) = target {
                        pending_commands.push((target, command.to_owned()));
                    }
                }
                if saved_tab.shared {
                    let mut terminals = Vec::new();
                    root.terminals(&mut terminals);
                    shared_terminals.extend(terminals);
                }
                tabs.push(Tab {
                    root,
                    notify_on_finish: saved_tab.notify_on_finish,
                    status: None,
                    focused,
                });
            }
            if tabs.is_empty() {
                continue;
            }
            // A note space always has its document; the tab strip's own rule puts it first.
            let document_added = self
                .spaces
                .set
                .read(cx)
                .get(index)
                .is_some_and(SpaceEntry::is_topical)
                && !tabs.iter().any(Tab::contains_document);
            if document_added {
                tabs.insert(0, Tab::document());
            }
            self.spaces.set.update(cx, |spaces, _| {
                // Another window may have closed the space.
                let Some(entry) = spaces.get_mut(index) else {
                    return;
                };
                entry.tabs = tabs;
            });
            self.set_active_tab(
                index,
                (saved.active + usize::from(document_added))
                    .min(self.tabs_in(index, cx).saturating_sub(1)),
            );
        }
        if !shared_terminals.is_empty() {
            self.broadcast.replace(shared_terminals);
        }
        for (terminal, command) in pending_commands {
            terminal.update(cx, |terminal, cx| terminal.run_command(&command, cx));
        }
        file.active
            .as_ref()
            .and_then(|key| self.session_space_index(key, cx))
    }

    /// The project's base environment with one tab's overrides applied.
    fn merge_env(&self, overrides: &BTreeMap<String, String>) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = self
            .base_env
            .iter()
            .filter(|(key, _)| !term::is_unsafe_env_key(key))
            .cloned()
            .collect();
        for (key, value) in overrides {
            if term::is_unsafe_env_key(key) {
                continue;
            }
            env.retain(|(existing, _)| existing != key);
            env.push((key.clone(), value.clone()));
        }
        env
    }

    /// One saved pane, rebuilt through the constructors the window already uses. `None` when
    /// the pane cannot come back: the tab it belongs to is then left out.
    fn session_node(
        &mut self,
        node: &SessionNode,
        place: RestorePlace<'_>,
        path: &mut Vec<u8>,
        prepared: &mut Option<&mut PreparedRestore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PaneNode> {
        let RestorePlace {
            space,
            defaults,
            saved,
        } = place;
        match node {
            SessionNode::Terminal { cwd, title } => {
                let cwd = cwd
                    .clone()
                    .or_else(|| defaults.and_then(|d| d.cwd.clone()))
                    .filter(|cwd| self.restore_path_allowed(cwd, &self.restore_allowed_roots()));
                let env = defaults.map(|d| d.env.as_slice()).unwrap_or(&[]);
                let terminal = if let Some(prepared) = prepared.as_deref_mut()
                    && let Some((space_index, tab_index)) = saved
                    && let Some(prepared_terminal) = prepared.take(&RestoreSlot {
                        space: space_index,
                        tab: tab_index,
                        path: path.clone(),
                    }) {
                    match prepared_terminal {
                        Some(local) => match local.attach() {
                            Ok(attached) => {
                                let terminal_cwd = cwd.clone();
                                let terminal = cx.new(|cx| {
                                    TerminalView::new_attached(
                                        attached,
                                        terminal_cwd.as_deref(),
                                        window,
                                        cx,
                                    )
                                });
                                self.wire_terminal(terminal.clone(), window, cx);
                                Some(terminal)
                            }
                            Err(error) => {
                                tracing::warn!(%error, "session: could not attach a prepared shell");
                                self.session_terminal(space, cwd.as_deref(), env, window, cx)
                            }
                        },
                        None => self.session_terminal(space, cwd.as_deref(), env, window, cx),
                    }
                } else {
                    self.session_terminal(space, cwd.as_deref(), env, window, cx)
                }?;
                if let Some(title) = title {
                    terminal.update(cx, |terminal, cx| {
                        terminal.set_user_title(Some(title.clone().into()), cx);
                    });
                }
                Some(PaneNode::Leaf(Pane::Terminal(terminal)))
            }
            SessionNode::Document => Some(PaneNode::Leaf(Pane::Document)),
            SessionNode::Code { path } => {
                let allowed_roots = self.restore_allowed_roots();
                if !self.restore_path_allowed(path, &allowed_roots) {
                    tracing::warn!(path = %path.display(), "session: skipped a file outside the project");
                    return None;
                }
                // Media is binary: the viewer restores it without a text read.
                if crate::media::is_media_file(path) {
                    return Some(PaneNode::Leaf(self.restored_media_pane(
                        path.clone(),
                        window,
                        cx,
                    )));
                }
                // The text was read on the background executor when the session was
                // restored; a direct apply (tests, approved layouts) reads it here.
                let text = match prepared
                    .as_deref_mut()
                    .and_then(|prepared| prepared.texts.remove(path))
                {
                    Some(Some(text)) => text,
                    Some(None) => {
                        tracing::warn!(path = %path.display(), "session: a saved file cannot be opened");
                        return None;
                    }
                    None => match read_text(path) {
                        Ok(text) => text,
                        Err(_) => {
                            tracing::warn!(path = %path.display(), "session: a saved file cannot be opened");
                            return None;
                        }
                    },
                };
                // A Markdown file comes back the way it opens now: in the note editor,
                // not the code editor the session was written from.
                if crate::markdown_view::is_markdown_file(path) {
                    let subnote = self.subnote_at_path(path, cx);
                    let service = Arc::clone(&self.file_service);
                    let view = cx.new(|cx| {
                        crate::markdown_view::MarkdownView::new_with_service(
                            path.clone(),
                            text,
                            service,
                            window,
                            cx,
                        )
                    });
                    if let Some(note) = subnote {
                        let name = SharedString::from(note.name);
                        view.update(cx, |view, cx| view.mark_note(name, cx));
                    }
                    self.wire_markdown_view(place.space, view.clone(), window, cx);
                    return Some(PaneNode::Leaf(Pane::Markdown(view)));
                }
                let view = self.new_code_view(path.clone(), text, window, cx);
                Some(PaneNode::Leaf(Pane::Code(view)))
            }
            SessionNode::Plugin {
                plugin,
                pane,
                title,
            } => Some(PaneNode::Leaf(self.restored_plugin_pane(
                plugin,
                pane,
                title.as_deref(),
                window,
                cx,
            )?)),
            SessionNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                path.push(0);
                let first = self.session_node(first, place, path, prepared, window, cx);
                path.pop();
                let first = first?;
                path.push(1);
                let second = self.session_node(second, place, path, prepared, window, cx);
                path.pop();
                let second = second?;
                Some(PaneNode::Split {
                    axis: (*axis).into(),
                    ratio: if ratio.is_finite() {
                        ratio.clamp(RATIO_RANGE.0, RATIO_RANGE.1)
                    } else {
                        0.5
                    },
                    first: Box::new(first),
                    second: Box::new(second),
                })
            }
        }
    }

    /// Collect every saved code or Markdown file path a restore will open, without
    /// reading it; media restores without text.
    fn collect_restore_code_paths(
        file: &super::SessionFile,
        allowed_roots: &[PathBuf],
        paths: &mut Vec<PathBuf>,
    ) {
        fn walk(node: &SessionNode, allowed_roots: &[PathBuf], paths: &mut Vec<PathBuf>) {
            match node {
                SessionNode::Code { path } => {
                    if path_within_roots(path, allowed_roots)
                        && !crate::media::is_media_file(path)
                        && !paths.contains(path)
                    {
                        paths.push(path.clone());
                    }
                }
                SessionNode::Split { first, second, .. } => {
                    walk(first, allowed_roots, paths);
                    walk(second, allowed_roots, paths);
                }
                SessionNode::Terminal { .. }
                | SessionNode::Document
                | SessionNode::Plugin { .. } => {}
            }
        }
        for space in &file.spaces {
            for tab in &space.tabs {
                walk(&tab.root, allowed_roots, paths);
            }
        }
    }

    /// The shell for a saved terminal pane.
    ///
    /// The saved directory is used only when it is a directory on this machine: a remote
    /// space goes back through its host, and a directory that is gone falls back to the
    /// space's own root, exactly as a new tab would.
    fn session_terminal(
        &mut self,
        space: usize,
        cwd: Option<&Path>,
        env: &[(String, String)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TerminalView>> {
        if self
            .spaces
            .set
            .read(cx)
            .get(space)
            .is_some_and(SpaceEntry::is_remote)
        {
            return self.new_terminal_for_space(space, window, cx);
        }
        match cwd {
            Some(cwd) if cwd.is_dir() => Some(self.new_terminal_with_env(cwd, env, window, cx)),
            _ => self.new_terminal_for_space(space, window, cx),
        }
    }

    /// The plugin pane a saved leaf names, when its plugin is loaded.
    ///
    /// The pane is opened again through the plugin state, so the plugin gets a pane id it
    /// owns; a plugin that is not running drops the tab.
    fn restored_plugin_pane(
        &mut self,
        plugin: &PluginId,
        pane: &str,
        title: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Pane> {
        let running = self
            .plugins
            .host
            .as_ref()
            .is_some_and(|host| host.is_running(plugin));
        if !running {
            tracing::debug!(%plugin, "session: the plugin of a saved pane is not running");
            return None;
        }
        let pane_type = pane_type_of(plugin, pane)?;
        let title = title.unwrap_or_default().to_owned();
        let request = plugin_host::OpenPaneRequest {
            pane_type,
            title: title.clone(),
            ..plugin_host::OpenPaneRequest::default()
        };
        let pane = self.plugins.state.open_pane(plugin.clone(), request);
        let initial = PluginNode::Empty(plugin::view::EmptyNode {
            title: title.clone(),
            description: Some("Loading plugin view…".into()),
            action: None,
            action_label: None,
        });
        self.new_plugin_view(plugin.clone(), pane.clone(), initial, window, cx, false);
        self.spawn_plugin_render(plugin.clone(), pane.clone());
        Some(Pane::Plugin {
            plugin: plugin.clone(),
            pane,
            title: title.into(),
            icon: None,
        })
    }
}
