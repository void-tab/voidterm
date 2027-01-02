//! SSH remotes: catalog state, connection setup, control masters, and the shared
//! agent connections for the window.

use super::command_ids;
use super::*;
use crate::ssh;

use super::menus::core_id;

/// Process-local remote connections shared by every window on the UI thread.
#[derive(Default)]
struct RemoteRuntime {
    agents: HashMap<RemoteId, Rc<::remote::AgentClient>>,
    sockets: HashMap<RemoteId, ssh::ControlSocket>,
    connecting: HashSet<RemoteId>,
}

thread_local! {
    static RUNTIME: std::cell::RefCell<RemoteRuntime> =
        std::cell::RefCell::new(RemoteRuntime::default());
}

fn with_runtime<T>(f: impl FnOnce(&mut RemoteRuntime) -> T) -> T {
    RUNTIME.with(|runtime| f(&mut runtime.borrow_mut()))
}

impl Workspace {
    pub(super) fn new_remote_terminal(
        &mut self,
        remote: &Remote,
        initial_cwd: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Entity<TerminalView>, String> {
        let socket = ssh::control_socket(&remote.id);
        let first = !socket.exists();
        // Warm tabs go through one multiplexed agent session per remote. The first tab
        // creates the control master and shows any authentication prompt.
        if !first && let Some(agent) = self.agent_for_host(remote, &socket, cx) {
            match TerminalView::prepare_remote_agent_at(agent.as_ref(), initial_cwd, window, cx) {
                Ok(pane) => {
                    let terminal =
                        cx.new(|cx| TerminalView::new_remote_agent(pane, remote, window, cx));
                    self.record_control_socket(remote, socket);
                    self.wire_terminal(terminal.clone(), window, cx);
                    return Ok(terminal);
                }
                Err(error) => {
                    tracing::debug!(%error, %remote.name, "ssh: agent pane failed; falling back");
                    self.ssh_agent_retry_at.insert(
                        remote.id.clone(),
                        std::time::Instant::now() + std::time::Duration::from_secs(10),
                    );
                    self.ssh_agents.remove(&remote.id);
                    with_runtime(|runtime| {
                        runtime.agents.remove(&remote.id);
                    });
                }
            }
        }
        let pane =
            TerminalView::prepare_remote(&self.ssh_program, remote, &socket, first, window, cx)?;
        let terminal = cx.new(|cx| TerminalView::new_remote(pane, remote, window, cx));
        self.record_control_socket(remote, socket);
        self.wire_terminal(terminal.clone(), window, cx);
        Ok(terminal)
    }

    fn record_control_socket(&mut self, remote: &Remote, socket: PathBuf) {
        let control = ssh::ControlSocket {
            target: remote.ssh.host.clone(),
            socket,
        };
        self.ssh_sockets.insert(remote.id.clone(), control.clone());
        with_runtime(|runtime| {
            runtime.sockets.insert(remote.id.clone(), control);
        });
    }

    /// The agent connection for `remote`, starting it in the background on first use.
    ///
    /// Starting the agent spawns an SSH process, uploads the agent binary when needed,
    /// and waits for its handshake: blocking on that would freeze the window. The caller
    /// falls back to a direct SSH session or reports "not connected" while the
    /// background start is in flight; the next call uses the installed agent.
    pub(super) fn agent_for_host(
        &mut self,
        remote: &Remote,
        socket: &Path,
        cx: &mut Context<Self>,
    ) -> Option<Rc<::remote::AgentClient>> {
        if let Some(agent) = self.ssh_agents.get(&remote.id) {
            return Some(Rc::clone(agent));
        }
        if let Some(agent) = with_runtime(|runtime| runtime.agents.get(&remote.id).cloned()) {
            self.ssh_agents.insert(remote.id.clone(), Rc::clone(&agent));
            return Some(agent);
        }
        // The deployment command assumes an OpenSSH client; a substituted program
        // keeps the direct warm-tab path.
        if !std::path::Path::new(&self.ssh_program)
            .file_name()
            .is_some_and(|name| name == "ssh")
        {
            return None;
        }
        if !socket.exists() {
            return None;
        }
        if let Some(retry_at) = self.ssh_agent_retry_at.get(&remote.id) {
            if std::time::Instant::now() < *retry_at {
                return None;
            }
            self.ssh_agent_retry_at.remove(&remote.id);
        }
        if !self.ssh_agents_connecting.insert(remote.id.clone()) {
            return None;
        }
        if !with_runtime(|runtime| runtime.connecting.insert(remote.id.clone())) {
            self.ssh_agents_connecting.remove(&remote.id);
            return None;
        }
        let extra_args = match ssh::ssh_option_args(remote) {
            Ok(args) => args,
            Err(error) => {
                tracing::debug!(%error, %remote.name, "ssh: local remote fields are invalid");
                self.ssh_agents_connecting.remove(&remote.id);
                with_runtime(|runtime| {
                    runtime.connecting.remove(&remote.id);
                });
                return None;
            }
        };
        let program = self.ssh_program.clone();
        let id = remote.id.clone();
        let target = remote.ssh.host.clone();
        let label = remote.name.clone();
        let socket = socket.to_path_buf();
        cx.spawn(async move |workspace, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { ::remote::start(&program, &target, &socket, &extra_args) })
                .await;
            workspace
                .update(cx, |workspace, cx| {
                    workspace.ssh_agents_connecting.remove(&id);
                    with_runtime(|runtime| {
                        runtime.connecting.remove(&id);
                    });
                    match result {
                        Ok(agent) => {
                            let agent = Rc::new(agent);
                            workspace.ssh_agents.insert(id.clone(), Rc::clone(&agent));
                            with_runtime(|runtime| {
                                runtime.agents.insert(id.clone(), agent);
                            });
                            workspace.ssh_agent_retry_at.remove(&id);
                            workspace.sync_file_tree(cx);
                            cx.notify();
                        }
                        Err(error) => {
                            tracing::debug!(
                                %error,
                                %label,
                                "ssh: remote agent unavailable"
                            );
                            workspace.ssh_agent_retry_at.insert(
                                id,
                                std::time::Instant::now() + std::time::Duration::from_secs(4),
                            );
                            workspace.overlays.error = Some(SharedString::from(format!(
                                "Could not start the remote files agent on {label}: {error}"
                            )));
                            workspace.sync_file_tree(cx);
                            cx.notify();
                        }
                    }
                })
                .ok();
        })
        .detach();
        None
    }

    /// Connect an unconnected host from the Remotes dropdown, by catalog index.
    #[cfg(test)]
    pub(super) fn connect_host(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(remote) = self.remotes.get(index).cloned() else {
            return;
        };
        self.connect_remote(&remote.id, window, cx);
    }

    /// Open (or jump to) the terminal-only remote space for one catalog remote.
    ///
    /// Every connection gets its own terminal-only space under Remotes, named `host: ~`
    /// and then following the remote cwd. The active local space, note or path, is never
    /// reused.
    pub(in crate::workspace) fn connect_remote(
        &mut self,
        id: &RemoteId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(remote) = self.remote_by_id(id).cloned() else {
            return;
        };
        // A remote connection should show its files straight away: unfold the sidebar
        // and explorer instead of inheriting terminal mode's folded default.
        self.sidebar_visible = true;
        self.content.tree.collapsed = false;
        if let Some(project) = self.project.as_mut()
            && let Err(problem) = project.set_files_collapsed(false)
        {
            tracing::error!(%problem, "project: could not save the file tree's state");
        }
        if let Some(space) = self
            .spaces
            .set
            .read(cx)
            .iter()
            .position(|entry| entry.remote_id() == Some(&remote.id))
        {
            self.activate(space, window, cx);
            self.dismiss_overlays();
            cx.notify();
            return;
        }

        let space = self.spaces.set.update(cx, |spaces, _| {
            spaces.push(SpaceEntry::remote_path_with_id(
                self.work_dir.clone(),
                remote.id.clone(),
                remote.alias().to_owned(),
                remote.name(),
            ));
            spaces.len() - 1
        });
        self.activate(space, window, cx);
        self.dismiss_overlays();
        cx.notify();
    }

    /// End every control master and daemon connection this app process owns.
    ///
    /// Called only when the app quits or its last window closes. `ssh -O exit` is
    /// short-lived and must not delay closing the window, so each host gets a detached
    /// thread. Daemons receive SHUTDOWN so remote shells do not outlive the app.
    pub(super) fn cleanup_ssh_masters(&mut self) {
        let mut agents: HashMap<RemoteId, Rc<::remote::AgentClient>> =
            std::mem::take(&mut self.ssh_agents);
        let sockets = with_runtime(|runtime| {
            for (id, agent) in runtime.agents.drain() {
                agents.entry(id).or_insert(agent);
            }
            let sockets = std::mem::take(&mut runtime.sockets);
            runtime.connecting.clear();
            sockets
        });
        for agent in agents.values() {
            agent.shutdown();
        }
        self.ssh_agent_retry_at.clear();
        let mut sockets = sockets;
        sockets.extend(std::mem::take(&mut self.ssh_sockets));
        let program = self.ssh_program.clone();
        for (_, control) in sockets {
            spawn_ssh_exit(program.clone(), control.target, control.socket);
        }
    }

    /// Close the shared runtime connection for one remote without shutting down other
    /// windows' sessions.
    fn close_ssh_master(&mut self, id: &RemoteId) {
        let control = self
            .ssh_sockets
            .remove(id)
            .or_else(|| with_runtime(|runtime| runtime.sockets.remove(id)));
        if let Some(control) = control {
            spawn_ssh_exit(self.ssh_program.clone(), control.target, control.socket);
        }
    }

    /// Drop a remote space and its sessions. Local spaces are untouched.
    pub(super) fn disconnect_remote(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.space(index, cx) else {
            return;
        };
        let Some(id) = entry.remote_id().cloned() else {
            return;
        };
        let remaining = self
            .spaces
            .set
            .read(cx)
            .iter()
            .enumerate()
            .filter(|(candidate, entry)| *candidate != index && entry.remote_id() == Some(&id))
            .count();
        let host = entry.remote_host().unwrap_or_default().to_owned();
        self.remove_space_at(index, cx);
        if remaining == 0 {
            self.ssh_agents.remove(&id);
            self.ssh_agent_retry_at.remove(&id);
            with_runtime(|runtime| {
                runtime.agents.remove(&id);
                runtime.sockets.remove(&id);
            });
            self.close_ssh_master(&id);
        }
        let _ = host;
        self.dismiss_overlays();
        cx.notify();
    }

    /// Open the unconnected-host dropdown at a window position.
    pub(super) fn open_remotes_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.dismiss_overlays();
        self.overlays.remotes_show_hidden = false;
        // Drop the list just below the header's click point.
        self.overlays.remotes_menu = Some(point(position.x, position.y + px(4.0)));
        cx.notify();
    }

    /// Read the stored remotes and SSH hosts again.
    pub(super) fn reload_remotes(&mut self, cx: &mut Context<Self>) {
        let catalog = ssh::load_catalog(&self.remotes_store_path, &self.remotes_config_path);
        self.remotes = catalog.remotes;
        self.remotes_store = catalog.store;
        if let Some(error) = catalog.error {
            self.overlays.error = Some(SharedString::from(error));
        }
        match ssh::RemoteProjectsStore::load_from(&self.remote_projects_path) {
            Ok(store) => self.remote_projects_store = store,
            Err(error) => {
                tracing::error!(%error, "remotes: could not load remote projects");
                self.remote_projects_store = ssh::RemoteProjectsStore::default();
            }
        }
        cx.notify();
    }

    /// Reload from explicit sources (tests and callers that switched files).
    #[cfg(test)]
    pub(in crate::workspace) fn load_remotes_from(
        &mut self,
        store_path: PathBuf,
        config_path: PathBuf,
    ) {
        self.remote_projects_path = store_path.with_file_name(ssh::REMOTE_PROJECTS_FILE);
        self.remotes_store_path = store_path;
        self.remotes_config_path = config_path;
    }

    /// Find a catalog remote by id.
    pub(in crate::workspace) fn remote_by_id(&self, id: &RemoteId) -> Option<&Remote> {
        self.remotes.iter().find(|remote| &remote.id == id)
    }

    /// Resolve the catalog remote for a space, synthesizing a discovered host when the
    /// space was created before the catalog knew it (tests).
    pub(in crate::workspace) fn remote_for_space(&self, id: &RemoteId, alias: &str) -> Remote {
        self.remote_by_id(id)
            .cloned()
            .unwrap_or_else(|| Remote::ssh_config(alias))
    }

    /// Right-click on a connected remote space: disconnect it.
    pub(super) fn open_remote_space_menu(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.spaces.borrowed.is_some() {
            self.restore_project_view(cx);
        }
        if !self
            .spaces
            .set
            .read(cx)
            .get(index)
            .is_some_and(SpaceEntry::is_remote)
        {
            return;
        }
        self.dismiss_overlays();
        let mut items = vec![MenuEntry::new(
            "Delete space",
            core_id(command_ids::core::SPACE_DELETE),
            serde_json::json!({ "index": index }),
            IconName::Trash,
        )];
        let context = self.plugin_menu_context(MenuTarget::SidebarSpace, position, cx);
        self.append_plugin_menu(MenuTarget::SidebarSpace, &mut items, &context);
        self.overlays.menu = Some(Menu {
            position,
            items,
            highlight: None,
            terminal: None,
        });
        cx.notify();
    }

    pub(super) fn host_connected(&self, id: &RemoteId, cx: &App) -> bool {
        self.spaces
            .set
            .read(cx)
            .iter()
            .any(|entry| entry.remote_id() == Some(id))
    }
}

impl Workspace {
    fn report_remote_error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        let message = SharedString::from(message.into());
        if let Some(panel) = self.overlays.settings_panel.as_mut() {
            panel.remote_form.error = Some(message);
        } else {
            self.overlays.error = Some(message);
        }
        cx.notify();
    }

    fn refresh_remote_catalog(&mut self, cx: &mut Context<Self>) {
        let catalog = ssh::load_catalog(&self.remotes_store_path, &self.remotes_config_path);
        self.remotes = catalog.remotes;
        self.remotes_store = catalog.store;
        if let Some(error) = catalog.error {
            self.overlays.error = Some(SharedString::from(error));
        }
        cx.notify();
    }

    /// Hide or show a remote from the Remotes settings page or menu metadata.
    pub(super) fn toggle_remote_hidden(&mut self, id: &RemoteId, cx: &mut Context<Self>) {
        let Some(remote) = self.remote_by_id(id).cloned() else {
            return;
        };
        let path = self.remotes_store_path.clone();
        let mut store = self.remotes_store.clone();
        let result = if remote.is_stored() {
            if let Some(stored) = store
                .remotes
                .iter_mut()
                .find(|entry| entry.id == id.as_str())
            {
                stored.hidden = Some(!remote.is_hidden());
            }
            store.save_to(&path)
        } else if let crate::ssh::RemoteSource::SshConfig { alias } = &remote.source {
            store.set_ssh_config_hidden(alias, Some(!remote.is_hidden()), &path)
        } else {
            Ok(())
        };
        match result {
            Ok(()) => {
                self.remotes_store = store;
                self.refresh_remote_catalog(cx);
            }
            Err(error) => self.report_remote_error(error, cx),
        }
    }

    /// Load one stored remote into the settings form.
    pub(super) fn edit_stored_remote(
        &mut self,
        id: &RemoteId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(stored) = self.remotes_store.stored(id).cloned() else {
            return;
        };
        let Some(panel) = self.overlays.settings_panel.as_mut() else {
            return;
        };
        let form = &mut panel.remote_form;
        form.editing = Some(stored.id.clone());
        form.error = None;
        form.name.update(cx, |input, cx| {
            input.set_value(stored.name.clone(), window, cx)
        });
        form.host.update(cx, |input, cx| {
            input.set_value(stored.host.clone(), window, cx)
        });
        form.user.update(cx, |input, cx| {
            input.set_value(stored.user.clone().unwrap_or_default(), window, cx)
        });
        form.port.update(cx, |input, cx| {
            input.set_value(
                stored.port.map(|port| port.to_string()).unwrap_or_default(),
                window,
                cx,
            )
        });
        form.identity_file.update(cx, |input, cx| {
            input.set_value(stored.identity_file.clone().unwrap_or_default(), window, cx)
        });
        form.proxy_jump.update(cx, |input, cx| {
            input.set_value(stored.proxy_jump.clone().unwrap_or_default(), window, cx)
        });
        form.ssh_args.update(cx, |input, cx| {
            input.set_value(stored.ssh_args.join(" "), window, cx)
        });
        if panel.section != SettingsSection::Remotes {
            panel.section = SettingsSection::Remotes;
        }
        cx.notify();
    }

    /// Clear the Remotes settings form.
    pub(super) fn reset_remote_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.overlays.settings_panel.as_mut() else {
            return;
        };
        let form = &mut panel.remote_form;
        form.editing = None;
        form.error = None;
        for input in [
            &form.name,
            &form.host,
            &form.user,
            &form.port,
            &form.identity_file,
            &form.proxy_jump,
            &form.ssh_args,
        ] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        cx.notify();
    }

    /// Validate and save the Remotes settings form.
    pub(super) fn submit_remote_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let values = {
            let Some(panel) = self.overlays.settings_panel.as_ref() else {
                return;
            };
            let form = &panel.remote_form;
            let text = |input: &gpui_kit::Entity<InputState>| input.read(cx).value().to_string();
            (
                form.editing.clone(),
                text(&form.name),
                text(&form.host),
                text(&form.user),
                text(&form.port),
                text(&form.identity_file),
                text(&form.proxy_jump),
                text(&form.ssh_args),
            )
        };
        let (editing, name, host, user, port_text, identity, proxy, args_text) = values;
        let port = match port_text.trim() {
            "" => None,
            value => match value.parse::<u16>() {
                Ok(port) if port > 0 => Some(port),
                _ => {
                    self.report_remote_error("Port must be a number between 1 and 65535.", cx);
                    return;
                }
            },
        };
        let optional = |value: String| {
            let trimmed = value.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        let id = editing
            .clone()
            .unwrap_or_else(|| RemoteId::new_stored().as_str().to_owned());
        let hidden = self
            .remotes_store
            .remotes
            .iter()
            .find(|entry| entry.id == id)
            .and_then(|entry| entry.hidden);
        let stored = ssh::StoredRemote {
            id: id.clone(),
            name: name.trim().to_owned(),
            host: host.trim().to_owned(),
            user: optional(user),
            port,
            identity_file: optional(identity),
            proxy_jump: optional(proxy),
            ssh_args: args_text.split_whitespace().map(str::to_owned).collect(),
            hidden,
        };
        if let Err(error) = stored.validate() {
            self.report_remote_error(error, cx);
            return;
        }
        let mut store = self.remotes_store.clone();
        if let Err(error) = store.upsert(stored, &self.remotes_store_path) {
            self.report_remote_error(error, cx);
            return;
        }
        self.remotes_store = store;
        self.refresh_remote_catalog(cx);
        self.reset_remote_form(window, cx);
    }

    /// Delete a stored remote from `remotes.toml`.
    pub(super) fn delete_stored_remote(&mut self, id: &RemoteId, cx: &mut Context<Self>) {
        let mut store = self.remotes_store.clone();
        let path = self.remotes_store_path.clone();
        match store.remove(id, &path) {
            Ok(()) => {
                self.remotes_store = store;
                let editing_this =
                    self.overlays.settings_panel.as_ref().is_some_and(|panel| {
                        panel.remote_form.editing.as_deref() == Some(id.as_str())
                    });
                if editing_this && let Some(panel) = self.overlays.settings_panel.as_mut() {
                    panel.remote_form.editing = None;
                    panel.remote_form.error = None;
                }
                self.refresh_remote_catalog(cx);
            }
            Err(error) => self.report_remote_error(error, cx),
        }
    }
}

/// Ask a host's master to exit without blocking the UI thread.
fn spawn_ssh_exit(program: String, target: String, socket: PathBuf) {
    std::thread::spawn(move || {
        let result = std::process::Command::new(program)
            .arg("-O")
            .arg("exit")
            .arg("-S")
            .arg(&socket)
            .arg(&target)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if let Err(error) = result {
            tracing::debug!(%error, %target, "ssh: could not close the control master");
        }
    });
}

/// A remote path space's row: `host: dir`, `host: ~` before the shell reports anything.
pub(super) fn remote_path_name(host: &str, cwd: Option<&str>) -> String {
    let label = match cwd.map(str::trim) {
        None | Some("") | Some("~") => "~".to_owned(),
        Some("/") => "/".to_owned(),
        Some(path) => Path::new(path.trim_end_matches('/'))
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| path.to_owned()),
    };
    format!("{host}: {label}")
}
