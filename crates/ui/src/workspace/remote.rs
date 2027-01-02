//! Remote files and branch metadata for SSH spaces.
//!
//! The sidebar tree for a remote space is read through its host's agent. Files opened from
//! the tree or a Ctrl-clicked path in a remote terminal are mirrored into the app's cache;
//! edits in the code or Markdown editor upload back to the host through the agent's
//! write-through hook. Directory listings also carry the git branch the pane header shows.

use std::{collections::HashSet, fs, path::PathBuf};

use super::tree::TreeRow;
use super::*;
use crate::file_service;
use ::remote::AgentRpc;
use ::remote::protocol::TreeScanRequest;

/// A file or directory that lives on a remote host, keyed by its local mirror path.
#[derive(Clone)]
pub(super) struct RemoteFileRef {
    pub(super) host: String,
    pub(super) path: String,
    pub(super) is_dir: bool,
}

/// The remote file tree currently shown in the sidebar.
pub(super) struct RemoteTree {
    pub(super) host: String,
    /// The directory as the terminal or tree asked for it (`~` or a path).
    pub(super) source_root: String,
    /// The resolved absolute directory on the remote host.
    pub(super) root: String,
    pub(super) expanded: HashSet<String>,
    pub(super) drawn: Rc<Vec<sidebar::FileTreeRow>>,
    /// The remote rows selected in the tree, keyed by their local mirror paths.
    pub(super) selected: HashSet<PathBuf>,
    pub(super) cursor: Option<PathBuf>,
    pub(super) anchor: Option<PathBuf>,
    /// Whether the listing came from a live agent; an empty placeholder polls.
    pub(super) loaded: bool,
    /// Whether a background poll is already retrying this placeholder.
    pub(super) polling: bool,
    /// Whether a tree scan request is already in flight.
    pub(super) requesting: bool,
}

/// One remote entry on the clipboard, described by its remote path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RemoteClipboardEntry {
    pub(super) path: String,
    pub(super) is_dir: bool,
}

/// Remote entries cut or copied for a later paste on one host.
#[derive(Clone, Debug)]
pub(super) struct RemoteClipboard {
    pub(super) host: String,
    pub(super) entries: Vec<RemoteClipboardEntry>,
    pub(super) cut: bool,
}

/// Remote state that belongs to the window, not to a space.
#[derive(Default)]
pub(super) struct RemoteState {
    pub(super) tree: Option<RemoteTree>,
    pub(super) files: HashMap<PathBuf, RemoteFileRef>,
    /// Branches by `(host, directory)`.
    pub(super) branches: HashMap<(String, String), Option<String>>,
    /// The remote tree's cut/copy clipboard.
    pub(super) clipboard: Option<RemoteClipboard>,
    /// The remote project root a recursive watch is active for.
    pub(super) project_watch_root: Option<String>,
}

/// What a remote paste or drop did on the host.
struct RemoteTransferOutcome {
    created: Vec<String>,
    moved: Vec<(String, String)>,
    error: Option<String>,
    all_ok: bool,
}

/// Copy or move remote entries into `dest_dir` on the background executor.
fn transfer_remote_paths(
    rpc: &AgentRpc,
    dest_dir: &str,
    entries: &[RemoteClipboardEntry],
    copy: bool,
) -> RemoteTransferOutcome {
    let (dest, listing) = match rpc.list_dir(dest_dir) {
        Ok(listing) => listing,
        Err(error) => {
            return RemoteTransferOutcome {
                created: Vec::new(),
                moved: Vec::new(),
                error: Some(format!("Could not read {dest_dir}: {error}")),
                all_ok: false,
            };
        }
    };
    let mut existing: HashSet<String> = listing.into_iter().map(|entry| entry.name).collect();
    let mut created = Vec::new();
    let mut moved = Vec::new();
    let mut error = None;
    let mut all_ok = true;
    let verb = if copy { "copy" } else { "move" };
    for entry in entries {
        let source = entry.path.as_str();
        let name = remote_basename(source).to_owned();
        if entry.is_dir
            && (dest == source || dest.starts_with(&format!("{}/", source.trim_end_matches('/'))))
        {
            error = Some(format!(
                "Cannot paste {} inside itself",
                remote_basename(source)
            ));
            all_ok = false;
            continue;
        }
        let target = if copy {
            let new_name = unique_remote_name(&name, entry.is_dir, &existing);
            remote_join(&dest, &new_name)
        } else {
            let target = remote_join(&dest, &name);
            if target == source {
                continue;
            }
            if existing.contains(&name) {
                error = Some(format!(
                    "A file or folder named \u{201c}{name}\u{201d} already exists"
                ));
                all_ok = false;
                continue;
            }
            target
        };
        let result = if copy {
            rpc.copy(source, &target)
        } else {
            rpc.rename(source, &target)
        };
        match result {
            Ok(()) => {
                existing.insert(remote_basename(&target).to_owned());
                if !copy {
                    moved.push((source.to_owned(), target.clone()));
                }
                created.push(target);
            }
            Err(problem) => {
                error = Some(format!("Could not {verb} {name}: {problem}"));
                all_ok = false;
            }
        }
    }
    RemoteTransferOutcome {
        created,
        moved,
        error,
        all_ok,
    }
}

/// Join a child name onto a remote directory path.
pub(in crate::workspace) fn remote_join(parent: &str, name: &str) -> String {
    if parent.is_empty() || parent == "~" {
        format!("~/{name}")
    } else if parent == "/" {
        format!("/{name}")
    } else {
        format!("{}/{}", parent.trim_end_matches('/'), name)
    }
}

/// The directory part of a remote path.
pub(in crate::workspace) fn remote_parent_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some(("", _)) => "/".to_owned(),
        Some((parent, _)) if !parent.is_empty() => parent.to_owned(),
        _ => "~".to_owned(),
    }
}

/// The last component of a remote path.
pub(in crate::workspace) fn remote_basename(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

/// A unique copy name in `dir`, the way a local copy gets "copy" appended.
fn unique_remote_name(name: &str, is_dir: bool, existing: &HashSet<String>) -> String {
    if !existing.contains(name) {
        return name.to_owned();
    }
    let (stem, extension) = if is_dir {
        (name.to_owned(), None)
    } else {
        match name.rsplit_once('.') {
            Some((stem, extension)) if !stem.is_empty() => {
                (stem.to_owned(), Some(extension.to_owned()))
            }
            _ => (name.to_owned(), None),
        }
    };
    for number in 1..10_000_u32 {
        let candidate = match (extension.as_deref(), number) {
            (Some(extension), 1) => format!("{stem} copy.{extension}"),
            (Some(extension), number) => format!("{stem} copy {number}.{extension}"),
            (None, 1) => format!("{stem} copy"),
            (None, number) => format!("{stem} copy {number}"),
        };
        if !existing.contains(&candidate) {
            return candidate;
        }
    }
    format!("{name} copy")
}

impl Workspace {
    fn remote_id_for_host(&self, host: &str) -> RemoteId {
        self.remotes
            .iter()
            .find(|remote| remote.alias() == host)
            .map(|remote| remote.id.clone())
            .unwrap_or_else(|| RemoteId::ssh_config(host))
    }

    /// The local mirror path for a remote path.
    pub(super) fn remote_mirror_path(&self, host: &str, remote: &str) -> Option<PathBuf> {
        let id = self.remote_id_for_host(host);
        file_service::mirror_path(&id, remote).ok()
    }

    /// The agent connection for `host`, starting the agent when needed.
    pub(in crate::workspace) fn remote_agent_for(
        &mut self,
        host: &str,
        cx: &mut Context<Self>,
    ) -> Option<Rc<::remote::AgentClient>> {
        let remote = self
            .remotes
            .iter()
            .find(|candidate| candidate.alias() == host)
            .cloned()
            .unwrap_or_else(|| Remote::ssh_config(host));
        let socket = crate::ssh::control_socket(&remote.id);
        self.agent_for_host(&remote, &socket, cx)
    }

    /// Point the sidebar tree at the active space: remote listing or local tree.
    pub(super) fn sync_file_tree(&mut self, cx: &mut Context<Self>) {
        if let Some((_, remote_root, host)) = self.remote_project_context() {
            let same = self.content.remote.tree.as_ref().is_some_and(|tree| {
                tree.loaded && tree.host == host && tree.source_root == remote_root
            });
            if !same {
                self.refresh_remote_tree(&host, &remote_root, cx);
            }
            return;
        }
        let remote = self.active_space_entry(cx).and_then(|entry| {
            entry.remote_host().map(|host| {
                let cwd = entry
                    .tabs
                    .iter()
                    .flat_map(Tab::terminals)
                    .find_map(|terminal| terminal.read(cx).remote_cwd())
                    .unwrap_or_else(|| "~".to_owned());
                (host.to_owned(), cwd)
            })
        });
        if let Some((host, cwd)) = remote {
            if self
                .content
                .remote
                .tree
                .as_ref()
                .is_some_and(|tree| tree.loaded && tree.host == host && tree.source_root == cwd)
            {
                return;
            }
            self.refresh_remote_tree(&host, &cwd, cx);
            return;
        }
        if self.content.remote.tree.take().is_some() {
            cx.notify();
        }
        let root = self.files_root(cx);
        if self.content.tree.follow_root(root) && !self.content.tree.collapsed {
            // Read the new tree off the UI thread: walking a project and sniffing its
            // files must not hold up the switch.
            self.watch_disk(cx);
        }
    }

    /// Whether `path` is a mirror path for a file on a remote host.
    pub(in crate::workspace) fn path_is_remote(&self, path: &Path) -> bool {
        self.content.remote.files.contains_key(path)
    }

    /// Put remote entries on the remote tree clipboard.
    pub(in crate::workspace) fn set_remote_tree_clipboard(
        &mut self,
        paths: Vec<PathBuf>,
        cut: bool,
        cx: &mut Context<Self>,
    ) {
        let refs: Vec<RemoteFileRef> = paths
            .iter()
            .filter_map(|path| self.content.remote.files.get(path).cloned())
            .collect();
        let Some(first) = refs.first() else {
            return;
        };
        let host = first.host.clone();
        let entries: Vec<RemoteClipboardEntry> = refs
            .into_iter()
            .filter(|remote| remote.host == host)
            .map(|remote| RemoteClipboardEntry {
                path: remote.path,
                is_dir: remote.is_dir,
            })
            .collect();
        if entries.is_empty() {
            return;
        }
        self.content.remote.clipboard = Some(RemoteClipboard { host, entries, cut });
        self.overlays.error = None;
        cx.notify();
    }

    /// Paste the remote clipboard into a directory on its host.
    pub(in crate::workspace) fn paste_remote_tree_clipboard(
        &mut self,
        host: &str,
        dest_dir: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(clipboard) = self.content.remote.clipboard.clone() else {
            return;
        };
        if clipboard.host != host {
            self.overlays.error = Some(SharedString::from(format!(
                "The remote clipboard belongs to {}",
                clipboard.host
            )));
            cx.notify();
            return;
        }
        let copy = !clipboard.cut;
        self.start_remote_transfer(
            host,
            dest_dir,
            clipboard.entries.clone(),
            copy,
            clipboard.cut,
            cx,
        );
    }

    /// Drop dragged rows onto a remote directory row or the remote tree header.
    pub(in crate::workspace) fn drop_remote_tree_paths(
        &mut self,
        target: &Path,
        paths: &[PathBuf],
        copy: bool,
        cx: &mut Context<Self>,
    ) {
        self.content.tree.drop_target = None;
        let (host, dest_dir) = if target.as_os_str().is_empty() {
            let Some(tree) = self.content.remote.tree.as_ref() else {
                return;
            };
            (tree.host.clone(), tree.root.clone())
        } else if let Some(remote) = self.content.remote.files.get(target).cloned() {
            let dest = if remote.is_dir {
                remote.path
            } else {
                remote_parent_path(&remote.path)
            };
            (remote.host, dest)
        } else {
            return;
        };
        let mut entries = Vec::new();
        for path in paths {
            let Some(remote) = self.content.remote.files.get(path) else {
                self.overlays.error = Some(SharedString::from(format!(
                    "Only files on {host} can be dropped here"
                )));
                cx.notify();
                return;
            };
            if remote.host != host {
                self.overlays.error = Some(SharedString::from(format!(
                    "Only files on {host} can be dropped here"
                )));
                cx.notify();
                return;
            }
            entries.push(RemoteClipboardEntry {
                path: remote.path.clone(),
                is_dir: remote.is_dir,
            });
        }
        if entries.is_empty() {
            return;
        }
        self.start_remote_transfer(&host, &dest_dir, entries, copy, false, cx);
    }

    /// Move or copy remote entries into `dest_dir` on the background executor.
    fn start_remote_transfer(
        &mut self,
        host: &str,
        dest_dir: &str,
        entries: Vec<RemoteClipboardEntry>,
        copy: bool,
        clear_cut: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(agent) = self.remote_agent_for(host, cx) else {
            self.overlays.error = Some(SharedString::from(format!(
                "{host} is not connected yet; retry once it finishes connecting"
            )));
            cx.notify();
            return;
        };
        let rpc = agent.rpc();
        let host_work = host.to_owned();
        let dest_work = dest_dir.to_owned();
        let dest_background = dest_work.clone();
        cx.spawn(async move |workspace, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move { transfer_remote_paths(&rpc, &dest_background, &entries, copy) })
                .await;
            workspace
                .update(cx, |workspace, cx| {
                    if clear_cut && outcome.all_ok {
                        workspace.content.remote.clipboard = None;
                    }
                    for (source, target) in &outcome.moved {
                        workspace.relocate_remote_mirror(&host_work, source, target, cx);
                    }
                    workspace.finish_remote_transfer(
                        &host_work,
                        &dest_work,
                        outcome.created,
                        outcome.error,
                        cx,
                    );
                })
                .ok();
        })
        .detach();
    }

    /// Move an open remote file's mirror when its remote path moved.
    fn relocate_remote_mirror(&mut self, host: &str, from: &str, to: &str, cx: &mut Context<Self>) {
        let (Some(old), Some(new)) = (
            self.remote_mirror_path(host, from),
            self.remote_mirror_path(host, to),
        ) else {
            return;
        };
        if let Some(parent) = new.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::rename(&old, &new);
        self.file_service.relocate(&old, &new, to);
        self.retarget_open_paths(&old, &new, cx);
    }

    /// Refresh the tree after a remote transfer and select what it created.
    fn finish_remote_transfer(
        &mut self,
        host: &str,
        dest_dir: &str,
        created: Vec<String>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(error) = error {
            self.overlays.error = Some(SharedString::from(error));
        } else if !created.is_empty() {
            self.overlays.error = None;
        }
        if !created.is_empty() {
            if let Some(tree) = self
                .content
                .remote
                .tree
                .as_mut()
                .filter(|tree| tree.host == host)
            {
                tree.expanded.insert(dest_dir.to_owned());
            }
            let mirrors: Vec<PathBuf> = created
                .iter()
                .filter_map(|path| self.remote_mirror_path(host, path))
                .collect();
            if let Some(tree) = self
                .content
                .remote
                .tree
                .as_mut()
                .filter(|tree| tree.host == host)
            {
                tree.selected = mirrors.iter().cloned().collect();
                tree.cursor = mirrors.last().cloned();
                tree.anchor = tree.cursor.clone();
            }
            self.refresh_active_remote_tree(cx);
        }
        cx.notify();
    }

    /// Read the active remote tree again after an operation changed it.
    pub(in crate::workspace) fn refresh_active_remote_tree(&mut self, cx: &mut Context<Self>) {
        if let Some(tree) = self.content.remote.tree.as_ref() {
            let host = tree.host.clone();
            let root = tree.source_root.clone();
            self.refresh_remote_tree(&host, &root, cx);
        }
    }

    /// Read the remote tree at `source_root` and rebuild its rows.
    pub(super) fn refresh_remote_tree(
        &mut self,
        host: &str,
        source_root: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(agent) = self.remote_agent_for(host, cx) else {
            let existing = self.content.remote.tree.as_ref().is_some_and(|tree| {
                tree.host == host && tree.source_root == source_root && !tree.loaded && tree.polling
            });
            if !existing {
                let expanded = self
                    .content
                    .remote
                    .tree
                    .as_ref()
                    .filter(|tree| tree.host == host && tree.source_root == source_root)
                    .map(|tree| tree.expanded.clone())
                    .unwrap_or_default();
                let drawn = self
                    .content
                    .remote
                    .tree
                    .as_ref()
                    .filter(|tree| tree.host == host && tree.source_root == source_root)
                    .map(|tree| tree.drawn.clone())
                    .unwrap_or_else(|| Rc::new(Vec::new()));
                self.content.remote.tree = Some(RemoteTree {
                    host: host.to_owned(),
                    source_root: source_root.to_owned(),
                    root: source_root.to_owned(),
                    expanded,
                    drawn,
                    selected: HashSet::new(),
                    cursor: None,
                    anchor: None,
                    loaded: false,
                    polling: true,
                    requesting: false,
                });
                // The first tab may be waiting at the SSH authentication prompt for as
                // long as the user needs; keep polling until the daemon is available,
                // the tree loads, or the user leaves this host.
                if std::path::Path::new(&self.ssh_program)
                    .file_name()
                    .is_some_and(|name| name == "ssh")
                {
                    let weak = cx.weak_entity();
                    let host_work = host.to_owned();
                    let source_work = source_root.to_owned();
                    cx.spawn(async move |_, cx| {
                        loop {
                            cx.background_executor()
                                .timer(Duration::from_millis(400))
                                .await;
                            let keep = weak.update(cx, |workspace, cx| {
                                let waiting =
                                    workspace.content.remote.tree.as_ref().is_some_and(|tree| {
                                        tree.host == host_work
                                            && tree.source_root == source_work
                                            && !tree.loaded
                                    });
                                if waiting {
                                    workspace.sync_file_tree(cx);
                                }
                                waiting
                            });
                            if !keep.unwrap_or(false) {
                                break;
                            }
                        }
                    })
                    .detach();
                }
            }
            cx.notify();
            return;
        };
        if let Some(tree) = self.content.remote.tree.as_mut()
            && tree.host == host
            && tree.source_root == source_root
            && tree.requesting
        {
            cx.notify();
            return;
        }
        if let Some(tree) = self.content.remote.tree.as_mut()
            && tree.host == host
            && tree.source_root == source_root
        {
            tree.requesting = true;
            tree.polling = true;
        }
        let rpc = agent.rpc();
        let (expanded, selected, cursor, anchor) = self
            .content
            .remote
            .tree
            .as_ref()
            .filter(|tree| tree.host == host)
            .map(|tree| {
                (
                    tree.expanded.clone(),
                    tree.selected.clone(),
                    tree.cursor.clone(),
                    tree.anchor.clone(),
                )
            })
            .unwrap_or_default();
        let remote_id = self.remote_id_for_host(host);
        self.documents.remote_tree_request += 1;
        let request = self.documents.remote_tree_request;
        let host_work = host.to_owned();
        let source_work = source_root.to_owned();
        let host_update = host_work.clone();
        let source_update = source_work.clone();
        let expanded_work = expanded.clone();
        cx.spawn(async move |workspace, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let (resolved, _) = rpc.list_dir(&source_work)?;
                    let request = TreeScanRequest {
                        root: resolved.clone(),
                        expanded: expanded_work.iter().cloned().collect(),
                        include_hidden: false,
                        include_ignored: false,
                        filter: String::new(),
                    };
                    let scanned = rpc.tree_scan(request).map_err(|error| error.to_string())?;
                    let branch = rpc
                        .git_info(&resolved, false)
                        .ok()
                        .and_then(|info| info.branch);
                    let mut rows = Vec::new();
                    let mut files = HashMap::new();
                    for row in scanned {
                        let remote_path = row.path.to_string_lossy().into_owned();
                        let Ok(mirror) = file_service::mirror_path(&remote_id, &remote_path) else {
                            continue;
                        };
                        let is_dir = row.is_dir;
                        files.insert(
                            mirror.clone(),
                            RemoteFileRef {
                                host: host_work.clone(),
                                path: remote_path,
                                is_dir,
                            },
                        );
                        rows.push(TreeRow {
                            path: mirror,
                            name: row.name,
                            depth: row.depth,
                            is_dir,
                            is_binary: row.is_binary,
                            expanded: row.expanded,
                            is_ignored: row.is_ignored,
                            change: row.change,
                        });
                    }
                    Ok::<_, String>((resolved, branch, rows, files))
                })
                .await;
            workspace
                .update(cx, |workspace, cx| {
                    if workspace.documents.remote_tree_request != request {
                        return;
                    }
                    match result {
                        Ok((resolved, branch, rows, files)) => {
                            if workspace
                                .content
                                .remote
                                .tree
                                .as_ref()
                                .is_some_and(|tree| tree.host != host_update)
                            {
                                return;
                            }
                            workspace.content.remote.branches.insert(
                                (host_update.clone(), source_update.clone()),
                                branch.clone(),
                            );
                            workspace
                                .content
                                .remote
                                .branches
                                .insert((host_update.clone(), resolved.clone()), branch);
                            // The old host's mirror references are replaced by this
                            // reading's, except mirrors for files still open in an
                            // editor whose row is out of view.
                            workspace.content.remote.files.retain(|mirror, entry| {
                                entry.host != host_update || mirror.exists()
                            });
                            for (path, entry) in files {
                                workspace.content.remote.files.insert(path, entry);
                            }
                            let selected: HashSet<PathBuf> = selected
                                .into_iter()
                                .filter(|path| workspace.content.remote.files.contains_key(path))
                                .collect();
                            let cursor = cursor
                                .filter(|path| workspace.content.remote.files.contains_key(path));
                            let anchor = anchor
                                .filter(|path| workspace.content.remote.files.contains_key(path));
                            let drawn = Rc::new(
                                rows.iter()
                                    .map(|row| sidebar::FileTreeRow {
                                        path: row.path.clone(),
                                        name: row.name.clone(),
                                        depth: row.depth,
                                        is_dir: row.is_dir,
                                        is_binary: row.is_binary,
                                        expanded: row.expanded,
                                        is_ignored: row.is_ignored,
                                        change: row.change,
                                    })
                                    .collect(),
                            );
                            workspace.content.remote.tree = Some(RemoteTree {
                                host: host_update,
                                source_root: source_update,
                                root: resolved,
                                expanded,
                                drawn,
                                selected,
                                cursor,
                                anchor,
                                loaded: true,
                                polling: false,
                                requesting: false,
                            });
                            cx.notify();
                        }
                        Err(error) => {
                            tracing::debug!(
                                %error,
                                host = %host_update,
                                source_root = %source_update,
                                "remote: could not list the directory"
                            );
                            workspace.overlays.error = Some(SharedString::from(format!(
                                "Could not read {source_update} on {host_update}: {error}"
                            )));
                            workspace.content.remote.tree = None;
                            cx.notify();
                        }
                    }
                })
                .ok();
        })
        .detach();
    }

    /// Open a remote file in a code or media tab through its local mirror.
    pub(super) fn open_remote_file(
        &mut self,
        host: &str,
        remote_path: &str,
        line: Option<u32>,
        column: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(agent) = self.remote_agent_for(host, cx) else {
            self.overlays.error = Some(SharedString::from(format!(
                "{host}: the remote agent is not connected yet; retry once it finishes connecting"
            )));
            cx.notify();
            return;
        };
        let Some(mirror) = self.remote_mirror_path(host, remote_path) else {
            self.overlays.error = Some(SharedString::from(format!(
                "Could not mirror {remote_path}"
            )));
            cx.notify();
            return;
        };
        let remote_id = self.remote_id_for_host(host);
        let rpc_open = agent.rpc();
        let rpc_save = agent.rpc();
        let service = Arc::clone(&self.file_service);
        let host_ref = host.to_owned();
        let remote_ref = remote_path.to_owned();
        let remote_work = remote_ref.clone();
        let mirror_work = mirror.clone();
        let mirror_ref = mirror.clone();
        cx.spawn_in(window, async move |workspace, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let (bytes, etag) = rpc_open
                        .read_file_info(&remote_work)
                        .map_err(|error| format!("Could not open {remote_work}: {error}"))?;
                    service
                        .store_mirror(&mirror_work, &bytes)
                        .map_err(|error| format!("Could not write the remote mirror: {error}"))?;
                    Ok::<_, String>(etag)
                })
                .await;
            cx.update(|window, cx| {
                workspace
                    .update(cx, |workspace, cx| match result {
                        Ok(etag) => {
                            workspace.file_service.register(
                                mirror_ref.clone(),
                                remote_id.clone(),
                                remote_ref.clone(),
                                Some(etag),
                                rpc_save,
                            );
                            workspace.content.remote.files.insert(
                                mirror_ref.clone(),
                                RemoteFileRef {
                                    host: host_ref,
                                    path: remote_ref,
                                    is_dir: false,
                                },
                            );
                            workspace.open_code_file_at(mirror_ref, line, column, window, cx);
                        }
                        Err(error) => {
                            let message = SharedString::from(error);
                            workspace.overlays.error = Some(message.clone());
                            if let Some(prompt) = workspace.overlays.file_prompt.as_mut() {
                                prompt.error = Some(message);
                            }
                            cx.notify();
                        }
                    })
                    .ok();
            })
            .ok();
        })
        .detach();
    }

    /// The remote branch label for a pane's directory, when known.
    pub(super) fn remote_branch(&self, host: &str, cwd: Option<&str>) -> Option<String> {
        let cwd = cwd.unwrap_or("~");
        self.content
            .remote
            .branches
            .get(&(host.to_owned(), cwd.to_owned()))
            .cloned()
            .flatten()
            .or_else(|| {
                self.content.remote.tree.as_ref().and_then(|tree| {
                    (tree.host == host && (tree.root == cwd || tree.source_root == cwd))
                        .then(|| {
                            self.content
                                .remote
                                .branches
                                .get(&(host.to_owned(), tree.root.clone()))
                                .cloned()
                                .flatten()
                        })
                        .flatten()
                })
            })
    }
}
