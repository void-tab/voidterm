//! Opening a remote project: canonicalise its remote root, sync its notes into the local
//! mirror, and open the project over the mirror with local-only metadata.

use super::spaces::same_path;
use super::*;
use crate::file_service;
use ::remote::{AgentRpc, protocol::ErrorCode};

/// What a synced remote project needs to open.
struct RemoteProjectReady {
    remote_id: RemoteId,
    canonical_root: String,
    name: String,
    mirror_root: PathBuf,
    data_dir: PathBuf,
}

/// Download root Markdown notes and their subnote directories into the mirror and
/// register them with the FileService.
fn sync_remote_project(
    rpc: &AgentRpc,
    service: &crate::file_service::FileService,
    remote_id: &RemoteId,
    remote_root: &str,
) -> Result<RemoteProjectReady, String> {
    let listing = rpc
        .list_dir_with_hidden(remote_root, false)
        .map_err(|error| format!("Could not open {remote_root}: {error}"))?;
    let canonical_root = listing.path;
    if !canonical_root.starts_with('/') {
        return Err(format!("Remote root is not absolute: {canonical_root}"));
    }
    let mirror_root = file_service::mirror_path(remote_id, &canonical_root)?;
    plugin::install::private_dir(&file_service::mirror_base(remote_id))
        .map_err(|error| format!("Could not create the remote mirror: {error}"))?;
    std::fs::create_dir_all(&mirror_root)
        .map_err(|error| format!("Could not create the remote mirror: {error}"))?;
    let data_dir = file_service::project_data_dir(remote_id, &canonical_root);
    plugin::install::private_dir(&data_dir)
        .map_err(|error| format!("Could not create the remote project data folder: {error}"))?;
    crate::settings::init_project(&data_dir)
        .map_err(|error| format!("Could not initialise the remote project: {error}"))?;

    let mut root_markdown = Vec::new();
    for entry in &listing.entries {
        if !entry.is_dir && entry.name.ends_with(".md") {
            root_markdown.push(entry.name.clone());
        }
    }
    let subnote_dirs: Vec<String> = root_markdown
        .iter()
        .filter_map(|name| name.strip_suffix(".md").map(str::to_owned))
        .filter(|slug| {
            listing
                .entries
                .iter()
                .any(|entry| entry.is_dir && entry.name == *slug)
        })
        .collect();

    let fetch = |remote_path: String| -> Result<(), String> {
        let (bytes, etag) = rpc
            .read_file_info(&remote_path)
            .map_err(|error| format!("Could not read {remote_path}: {error}"))?;
        let mirror = file_service::mirror_path(remote_id, &remote_path)?;
        service
            .store_mirror(&mirror, &bytes)
            .map_err(|error| format!("Could not mirror {remote_path}: {error}"))?;
        service.register(
            mirror,
            remote_id.clone(),
            remote_path,
            Some(etag),
            rpc.clone(),
        );
        Ok(())
    };

    for name in &root_markdown {
        fetch(format!("{}/{}", canonical_root.trim_end_matches('/'), name))?;
    }
    for slug in &subnote_dirs {
        let sub_dir = format!("{}/{}", canonical_root.trim_end_matches('/'), slug);
        let Ok(sub_listing) = rpc.list_dir_with_hidden(&sub_dir, false) else {
            continue;
        };
        for entry in sub_listing.entries {
            if !entry.is_dir && entry.name.ends_with(".md") {
                fetch(format!(
                    "{}/{}",
                    sub_listing.path.trim_end_matches('/'),
                    entry.name
                ))?;
            }
        }
    }

    let name = canonical_root
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(&canonical_root)
        .to_owned();
    Ok(RemoteProjectReady {
        remote_id: remote_id.clone(),
        canonical_root,
        name,
        mirror_root,
        data_dir,
    })
}

/// Resolve a remote project path against the host home and create it when missing.
fn ensure_remote_project_root(rpc: &AgentRpc, raw: &str) -> Result<(), String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("Enter a remote folder path".to_owned());
    }
    if !(raw == "~" || raw.starts_with("~/") || raw.starts_with('/')) {
        return Err("Remote folders must be an absolute path or start with ~/".to_owned());
    }
    if raw.split('/').any(|part| part == "." || part == "..") {
        return Err("Remote folder paths cannot contain . or .. components".to_owned());
    }
    let target = if raw == "~" {
        rpc.list_dir("~")
            .map(|(home, _)| home)
            .map_err(|error| format!("Could not resolve ~ on the remote host: {error}"))?
    } else if let Some(rest) = raw.strip_prefix("~/") {
        let home = rpc
            .list_dir("~")
            .map(|(home, _)| home)
            .map_err(|error| format!("Could not resolve ~ on the remote host: {error}"))?;
        format!("{}/{}", home.trim_end_matches('/'), rest)
    } else {
        raw.to_owned()
    };
    match rpc.stat_with_follow(&target, true) {
        Ok(stat) if stat.kind == ::remote::protocol::EntryKind::Dir => return Ok(()),
        Ok(_) => return Err(format!("{target} is not a folder")),
        Err(error) if error.code == ::remote::protocol::ErrorCode::NotFound => {}
        Err(error) => return Err(format!("Could not inspect {target}: {error}")),
    }
    // Check/create each missing component so a missing parent chain is created too.
    let mut prefix = String::new();
    for part in target.split('/').filter(|part| !part.is_empty()) {
        prefix.push('/');
        prefix.push_str(part);
        match rpc.stat_with_follow(&prefix, true) {
            Ok(stat) if stat.kind == ::remote::protocol::EntryKind::Dir => continue,
            Ok(_) => return Err(format!("{prefix} is not a folder")),
            Err(error) if error.code == ::remote::protocol::ErrorCode::NotFound => {
                if let Err(create_error) = rpc.mkdir(&prefix) {
                    let is_dir = rpc
                        .stat_with_follow(&prefix, true)
                        .is_ok_and(|stat| stat.kind == ::remote::protocol::EntryKind::Dir);
                    if !is_dir {
                        return Err(format!("Could not create {prefix}: {create_error}"));
                    }
                }
            }
            Err(error) => return Err(format!("Could not inspect {prefix}: {error}")),
        }
    }
    Ok(())
}

impl Workspace {
    /// The remembered remote project whose mirror lives at `mirror_root`.
    pub(in crate::workspace) fn remote_project_for_root(
        &self,
        mirror_root: &Path,
    ) -> Option<(RemoteId, String)> {
        self.remote_projects_store
            .projects
            .iter()
            .find_map(|record| {
                let id = RemoteId::stored(record.remote_id.clone());
                let mirror = file_service::mirror_path(&id, &record.root).ok()?;
                same_path(&mirror, mirror_root).then(|| (id, record.root.clone()))
            })
    }

    /// The remote project currently open here: its id, canonical remote root and host alias.
    pub(in crate::workspace) fn remote_project_context(
        &self,
    ) -> Option<(RemoteId, String, String)> {
        let project = self.project.as_ref()?;
        let (remote, remote_root, _) = project.remote_origin()?;
        let host = self
            .remote_by_id(remote)
            .map(|entry| entry.alias().to_owned())
            .unwrap_or_else(|| remote.as_str().to_owned());
        Some((remote.clone(), remote_root.to_owned(), host))
    }

    /// The SSH host the active tree belongs to: the remote project when one is open,
    /// otherwise the active ad-hoc remote space's host.
    pub(in crate::workspace) fn active_remote_host(&self, cx: &App) -> Option<String> {
        if let Some((_, _, host)) = self.remote_project_context() {
            return Some(host);
        }
        self.active_space_entry(cx)
            .and_then(SpaceEntry::remote_host)
            .map(str::to_owned)
    }

    /// Open a remote directory as a remote project in this window.
    ///
    /// The control master and agent must be connected; callers that have not connected
    /// yet go through [`begin_auth`](Self::begin_auth) first.
    pub(in crate::workspace) fn open_remote_project(
        &mut self,
        remote_id: &RemoteId,
        remote_root: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_remote_project_with_layout(remote_id, remote_root, None, window, cx);
    }

    /// Open a remote project and apply a named launch layout once it is adopted.
    pub(in crate::workspace) fn open_remote_project_with_layout(
        &mut self,
        remote_id: &RemoteId,
        remote_root: &str,
        layout: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_remote_project_inner(remote_id, remote_root, layout, false, window, cx);
    }

    /// Create a remote project, creating the remote folder when it does not exist yet.
    pub(in crate::workspace) fn create_remote_project(
        &mut self,
        remote_id: &RemoteId,
        remote_root: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_remote_project_inner(remote_id, remote_root, None, true, window, cx);
    }

    pub(in crate::workspace) fn open_remote_project_inner(
        &mut self,
        remote_id: &RemoteId,
        remote_root: &str,
        layout: Option<&str>,
        create_missing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let layout = layout.map(str::to_owned);
        let Some(remote) = self.remote_by_id(remote_id).cloned() else {
            self.overlays.error = Some(SharedString::from(format!("Unknown remote {remote_id}")));
            cx.notify();
            return;
        };
        if create_missing {
            let trimmed = remote_root.trim();
            if trimmed.is_empty()
                || !(trimmed == "~" || trimmed.starts_with("~/") || trimmed.starts_with('/'))
                || trimmed.split('/').any(|part| part == "." || part == "..")
            {
                self.overlays.error = Some(SharedString::from(
                    "Remote project folders must be an absolute path or start with ~/",
                ));
                cx.notify();
                return;
            }
        }
        let socket = crate::ssh::control_socket(&remote.id);
        if self.agent_for_host(&remote, &socket, cx).is_none() && !socket.exists() {
            self.begin_auth(
                &remote,
                AuthIntent::OpenRemoteProject {
                    root: remote_root.to_owned(),
                    create_missing,
                },
                window,
                cx,
            );
            return;
        }
        let service = Arc::clone(&self.file_service);
        let remote_work = remote.clone();
        let remote_root_work = remote_root.to_owned();
        let layout_work = layout.clone();
        cx.spawn_in(window, async move |workspace, cx| {
            let mut rpc = cx
                .update(|_window, cx| {
                    workspace
                        .update(cx, |workspace, cx| {
                            let socket = crate::ssh::control_socket(&remote_work.id);
                            workspace
                                .agent_for_host(&remote_work, &socket, cx)
                                .map(|agent| agent.rpc())
                        })
                        .ok()
                        .flatten()
                })
                .ok()
                .flatten();
            for _ in 0..240 {
                if rpc.is_some() {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                rpc = cx
                    .update(|_window, cx| {
                        workspace
                            .update(cx, |workspace, cx| {
                                let socket = crate::ssh::control_socket(&remote_work.id);
                                workspace
                                    .agent_for_host(&remote_work, &socket, cx)
                                    .map(|agent| agent.rpc())
                            })
                            .ok()
                            .flatten()
                    })
                    .ok()
                    .flatten();
            }
            let Some(rpc) = rpc else {
                cx.update(|_window, cx| {
                    let _ = workspace.update(cx, |workspace, cx| {
                        workspace.overlays.error = Some(SharedString::from(format!(
                            "{} is not connected yet; try again once the SSH connection is ready",
                            remote_work.name
                        )));
                        cx.notify();
                    });
                })
                .ok();
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    if create_missing {
                        ensure_remote_project_root(&rpc, &remote_root_work)?;
                    }
                    sync_remote_project(&rpc, &service, &remote_work.id, &remote_root_work)
                })
                .await;
            cx.update(|window, cx| {
                let _ = workspace.update(cx, |workspace, cx| match result {
                    Ok(ready) => {
                        let store_path = workspace.remote_projects_path.clone();
                        workspace.remote_projects_store.remember(
                            &ready.remote_id,
                            &ready.canonical_root,
                            &ready.name,
                        );
                        if let Err(error) = workspace.remote_projects_store.save_to(&store_path) {
                            tracing::error!(%error, "remotes: could not save remote projects");
                        }
                        workspace.refresh_switcher_projects();
                        match Project::open_remote(
                            &ready.mirror_root,
                            &ready.data_dir,
                            ready.remote_id.clone(),
                            ready.canonical_root.clone(),
                        ) {
                            Ok(project) => {
                                workspace.adopt_project(project, false, window, cx);
                                workspace.start_remote_project_watch(
                                    &ready.remote_id,
                                    &ready.canonical_root,
                                    cx,
                                );
                                workspace.apply_launch_layout(layout_work.as_deref(), window, cx);
                            }
                            Err(error) => {
                                workspace.overlays.error = Some(SharedString::from(format!(
                                    "Could not open remote project {}: {error}",
                                    ready.name
                                )));
                                cx.notify();
                            }
                        }
                    }
                    Err(error) => {
                        workspace.overlays.error = Some(SharedString::from(error));
                        cx.notify();
                    }
                });
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// (Remote id, RPC, FileService) for the open remote project, when it has an agent.
    pub(in crate::workspace) fn remote_project_rpc(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(RemoteId, AgentRpc, Arc<crate::file_service::FileService>)> {
        let (remote_id, _, _) = self.remote_project_context()?;
        let remote = self.remote_by_id(&remote_id).cloned()?;
        let socket = crate::ssh::control_socket(&remote_id);
        let agent = self.agent_for_host(&remote, &socket, cx)?;
        Some((remote_id, agent.rpc(), Arc::clone(&self.file_service)))
    }

    /// A note file was just created in the local mirror: register it and create it on
    /// the remote host, recording the returned ETag.
    pub(in crate::workspace) fn remote_note_created(
        &mut self,
        mirror: &Path,
        cx: &mut Context<Self>,
    ) {
        let Some((remote_id, rpc, service)) = self.remote_project_rpc(cx) else {
            return;
        };
        let Ok(remote_path) = file_service::unmirror_path(&remote_id, mirror) else {
            return;
        };
        service.register(
            mirror.to_path_buf(),
            remote_id,
            remote_path.clone(),
            None,
            rpc.clone(),
        );
        let mirror_read = mirror.to_path_buf();
        let mirror_update = mirror.to_path_buf();
        cx.spawn(async move |workspace, cx| {
            let result: Result<::remote::protocol::Etag, String> = cx
                .background_executor()
                .spawn(async move {
                    let bytes = std::fs::read(&mirror_read).map_err(|error| {
                        format!("Could not read {}: {error}", mirror_read.display())
                    })?;
                    match rpc.write_file_conditional(&remote_path, &bytes, None, true, true) {
                        Ok(etag) => Ok(etag),
                        // A note edit may have created it while this request was in flight.
                        Err(error) if error.code == ErrorCode::AlreadyExists => rpc
                            .read_file_info(&remote_path)
                            .map(|(_, etag)| etag)
                            .map_err(|error| format!("Could not create {remote_path}: {error}")),
                        Err(error) => Err(format!("Could not create {remote_path}: {error}")),
                    }
                })
                .await;
            workspace
                .update(cx, |workspace, cx| match result {
                    Ok(etag) => {
                        service.set_base_etag(&mirror_update, Some(etag));
                        workspace.refresh_active_remote_tree(cx);
                        cx.notify();
                    }
                    Err(error) => {
                        tracing::error!(%error, "note: remote create failed");
                        workspace.overlays.error = Some(SharedString::from(error));
                        cx.notify();
                    }
                })
                .ok();
        })
        .detach();
    }

    /// A note file was renamed or rewritten in the mirror: rename and save it on the
    /// remote host, and move its subnote folder with it.
    pub(in crate::workspace) fn remote_note_renamed(
        &mut self,
        old: &Path,
        new: &Path,
        old_dir: Option<&Path>,
        new_dir: Option<&Path>,
        cx: &mut Context<Self>,
    ) {
        let Some((remote_id, rpc, service)) = self.remote_project_rpc(cx) else {
            return;
        };
        let (Ok(old_remote), Ok(new_remote)) = (
            file_service::unmirror_path(&remote_id, old),
            file_service::unmirror_path(&remote_id, new),
        ) else {
            return;
        };
        let moved_file = old != new;
        if moved_file {
            service.relocate(old, new, &new_remote);
        }
        let folder_move = match (
            old_dir.map(|dir| file_service::unmirror_path(&remote_id, dir)),
            new_dir.map(|dir| file_service::unmirror_path(&remote_id, dir)),
        ) {
            (Some(Ok(old_remote_dir)), Some(Ok(new_remote_dir)))
                if old_dir != new_dir
                    && new_dir.is_some_and(|dir| dir.is_dir())
                    && old_remote_dir != new_remote_dir =>
            {
                if let (Some(old_dir), Some(new_dir)) = (old_dir, new_dir) {
                    service.relocate_prefix(old_dir, new_dir, &old_remote_dir, &new_remote_dir);
                }
                Some((old_remote_dir, new_remote_dir))
            }
            _ => None,
        };
        let base_before = if moved_file {
            None
        } else {
            service.base_etag(new).flatten()
        };
        let mirror_read = new.to_path_buf();
        let mirror_update = new.to_path_buf();
        cx.spawn(async move |workspace, cx| {
            let result: Result<::remote::protocol::Etag, String> = cx
                .background_executor()
                .spawn(async move {
                    let bytes = std::fs::read(&mirror_read).map_err(|error| {
                        format!("Could not read {}: {error}", mirror_read.display())
                    })?;
                    let base = if moved_file {
                        rpc.rename_path(&old_remote, &new_remote)
                            .map_err(|error| format!("Could not rename {old_remote}: {error}"))?
                    } else {
                        base_before
                    };
                    let base = match base {
                        Some(etag) => Some(etag),
                        None => Some(
                            rpc.read_file_info(&new_remote)
                                .map_err(|error| format!("Could not read {new_remote}: {error}"))?
                                .1,
                        ),
                    };
                    let etag = rpc
                        .write_file_conditional(&new_remote, &bytes, base, false, true)
                        .map_err(|error| format!("Could not save {new_remote}: {error}"))?;
                    if let Some((old_remote_dir, new_remote_dir)) = folder_move {
                        rpc.rename_path(&old_remote_dir, &new_remote_dir)
                            .map_err(|error| {
                                format!("Could not rename {old_remote_dir}: {error}")
                            })?;
                    }
                    Ok(etag)
                })
                .await;
            workspace
                .update(cx, |workspace, cx| match result {
                    Ok(etag) => {
                        service.set_base_etag(&mirror_update, Some(etag));
                        workspace.refresh_active_remote_tree(cx);
                        cx.notify();
                    }
                    Err(error) => {
                        tracing::error!(%error, "note: remote rename failed");
                        workspace.overlays.error = Some(SharedString::from(error));
                        cx.notify();
                    }
                })
                .ok();
        })
        .detach();
    }

    /// A note file (and optionally its subnote folder) was deleted locally: remove it
    /// from the remote host and forget its open entries.
    pub(in crate::workspace) fn remote_note_deleted(
        &mut self,
        mirror: &Path,
        folder: Option<&Path>,
        cx: &mut Context<Self>,
    ) {
        let Some((remote_id, rpc, service)) = self.remote_project_rpc(cx) else {
            return;
        };
        let Ok(remote_path) = file_service::unmirror_path(&remote_id, mirror) else {
            return;
        };
        let remote_folder =
            folder.and_then(|dir| file_service::unmirror_path(&remote_id, dir).ok());
        service.forget_prefix(mirror);
        if let Some(folder) = folder {
            service.forget_prefix(folder);
        }
        cx.spawn(async move |workspace, cx| {
            let result: Result<(), String> = cx
                .background_executor()
                .spawn(async move {
                    if let Some(remote_folder) = remote_folder {
                        let _ = rpc.remove_path(&remote_folder);
                    }
                    match rpc.remove_path(&remote_path) {
                        Ok(_) => Ok(()),
                        Err(error) if error.code == ErrorCode::NotFound => Ok(()),
                        Err(error) => Err(format!("Could not remove {remote_path}: {error}")),
                    }
                })
                .await;
            workspace
                .update(cx, |workspace, cx| match result {
                    Ok(()) => {
                        workspace.refresh_active_remote_tree(cx);
                        cx.notify();
                    }
                    Err(error) => {
                        tracing::error!(%error, "note: remote delete failed");
                        workspace.overlays.error = Some(SharedString::from(error));
                        cx.notify();
                    }
                })
                .ok();
        })
        .detach();
    }

    /// Watch the remote project root and refresh the sidebar tree when anything changes.
    fn start_remote_project_watch(
        &mut self,
        remote_id: &RemoteId,
        remote_root: &str,
        cx: &mut Context<Self>,
    ) {
        if self.content.remote.project_watch_root.as_deref() == Some(remote_root) {
            return;
        }
        let Some(remote) = self.remote_by_id(remote_id).cloned() else {
            return;
        };
        let socket = crate::ssh::control_socket(remote_id);
        let Some(agent) = self.agent_for_host(&remote, &socket, cx) else {
            return;
        };
        let rpc = agent.rpc();
        let root_work = remote_root.to_owned();
        self.content.remote.project_watch_root = Some(root_work.clone());
        cx.spawn(async move |workspace, cx| {
            let watch_rpc = rpc.clone();
            let root_request = root_work.clone();
            let Ok(watch) = cx
                .background_executor()
                .spawn(async move { watch_rpc.watch(&root_request, true) })
                .await
            else {
                return;
            };
            let watch_id = watch.watch_id;
            let events = watch.events;
            let rpc_unwatch = rpc.clone();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let (alive, current) = workspace
                    .update(cx, |workspace, _| {
                        (
                            true,
                            workspace.content.remote.project_watch_root.as_deref()
                                == Some(root_work.as_str()),
                        )
                    })
                    .unwrap_or((false, false));
                if !alive || !current {
                    break;
                }
                let mut changed = false;
                while events.try_recv().is_ok() {
                    changed = true;
                }
                if changed {
                    let alive = workspace
                        .update(cx, |workspace, cx| {
                            workspace.refresh_active_remote_tree(cx);
                            cx.notify();
                        })
                        .is_ok();
                    if !alive {
                        break;
                    }
                }
            }
            let _ = cx
                .background_executor()
                .spawn(async move { rpc_unwatch.unwatch(watch_id) })
                .await;
        })
        .detach();
    }
}
