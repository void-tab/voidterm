use super::command_ids;
use super::*;
use crate::ssh;

use super::menus::core_id;

impl Workspace {
    pub(super) fn new_remote_terminal(
        &mut self,
        host: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Entity<TerminalView>, term::PtyError> {
        let host = self
            .remotes
            .iter()
            .find(|candidate| candidate.alias == host)
            .cloned()
            .unwrap_or_else(|| RemoteHost::new(host));
        let socket = ssh::control_socket(&host.alias);
        let first = !socket.exists();
        // Warm tabs go through one multiplexed agent session per host, which lifts the
        // direct SSH session limit; the first tab still creates the control master and
        // shows any authentication prompt.
        if !first && let Some(agent) = self.agent_for_host(&host, &socket, cx) {
            match TerminalView::prepare_remote_agent(&agent, window, cx) {
                Ok(pane) => {
                    let terminal =
                        cx.new(|cx| TerminalView::new_remote_agent(pane, &host, window, cx));
                    self.ssh_sockets.insert(host.alias.clone(), socket);
                    self.wire_terminal(terminal.clone(), window, cx);
                    return Ok(terminal);
                }
                Err(error) => {
                    tracing::debug!(%error, %host.alias, "ssh: agent pane failed; falling back");
                    self.ssh_agent_unavailable.insert(host.alias.clone());
                    self.ssh_agents.remove(&host.alias);
                }
            }
        }
        let pane =
            TerminalView::prepare_remote(&self.ssh_program, &host, &socket, first, window, cx)?;
        let terminal = cx.new(|cx| TerminalView::new_remote(pane, &host, window, cx));
        self.ssh_sockets.insert(host.alias.clone(), socket);
        self.wire_terminal(terminal.clone(), window, cx);
        Ok(terminal)
    }

    /// The agent connection for `host`, starting it in the background on first use.
    ///
    /// Starting the agent spawns an SSH process, uploads the agent binary when needed,
    /// and waits for its handshake: blocking on that would freeze the window. The
    /// caller falls back to a direct SSH session or reports "not connected" while the
    /// background start is in flight; the next call uses the installed agent.
    pub(super) fn agent_for_host(
        &mut self,
        host: &RemoteHost,
        socket: &Path,
        cx: &mut Context<Self>,
    ) -> Option<Rc<crate::ssh_agent::AgentClient>> {
        if let Some(agent) = self.ssh_agents.get(&host.alias) {
            return Some(Rc::clone(agent));
        }
        // The deployment command assumes an OpenSSH client; a substituted program
        // keeps the direct warm-tab path.
        if !std::path::Path::new(&self.ssh_program)
            .file_name()
            .is_some_and(|name| name == "ssh")
        {
            return None;
        }
        if !socket.exists() || self.ssh_agent_unavailable.contains(&host.alias) {
            return None;
        }
        if !self.ssh_agents_connecting.insert(host.alias.clone()) {
            return None;
        }
        let program = self.ssh_program.clone();
        let alias = host.alias.clone();
        let alias_work = alias.clone();
        let socket = socket.to_path_buf();
        cx.spawn(async move |workspace, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::ssh_agent::start(&program, &alias_work, &socket) })
                .await;
            workspace
                .update(cx, |workspace, cx| {
                    workspace.ssh_agents_connecting.remove(&alias);
                    match result {
                        Ok(agent) => {
                            workspace.ssh_agents.insert(alias.clone(), Rc::new(agent));
                            workspace.sync_file_tree(cx);
                            cx.notify();
                        }
                        Err(error) => {
                            tracing::debug!(
                                %error,
                                %alias,
                                "ssh: remote agent unavailable; using direct SSH"
                            );
                            workspace.ssh_agent_unavailable.insert(alias);
                        }
                    }
                })
                .ok();
        })
        .detach();
        None
    }

    /// Connect an unconnected host from the Remotes dropdown.
    ///
    /// Every connection gets its own terminal-only space under Remotes, named `host: ~` and
    /// then following the remote cwd. The active local space, note or path, is never reused.
    pub(super) fn connect_host(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.remotes.get(index).cloned() else {
            return;
        };
        if let Some(space) = self
            .spaces
            .set
            .read(cx)
            .iter()
            .position(|entry| entry.remote_host() == Some(host.alias.as_str()))
        {
            self.activate(space, window, cx);
            return;
        }

        let space = self.spaces.set.update(cx, |spaces, _| {
            spaces.push(SpaceEntry::remote_path(self.work_dir.clone(), host.alias));
            spaces.len() - 1
        });
        self.activate(space, window, cx);
        self.dismiss_overlays();
        cx.notify();
    }

    /// End every control master this window created.
    ///
    /// `ssh -O exit` is short-lived and must not delay closing the window, so each host
    /// gets a detached thread. The first tab's `ControlPersist` master outlives its shell;
    /// this is what prevents a stale connection after the window is gone.
    pub(super) fn cleanup_ssh_masters(&mut self) {
        self.ssh_agents.clear();
        self.ssh_agent_unavailable.clear();
        let sockets = std::mem::take(&mut self.ssh_sockets);
        let program = self.ssh_program.clone();
        for (alias, socket) in sockets {
            spawn_ssh_exit(program.clone(), alias, socket);
        }
    }

    fn close_ssh_master(&mut self, alias: &str) {
        if let Some(socket) = self.ssh_sockets.remove(alias) {
            spawn_ssh_exit(self.ssh_program.clone(), alias.to_owned(), socket);
        }
    }

    /// Drop a remote space and its sessions. Local spaces are untouched.
    pub(super) fn disconnect_remote(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.space(index, cx) else {
            return;
        };
        let Some(host) = entry.remote_host().map(str::to_owned) else {
            return;
        };
        self.remove_space_at(index, cx);
        self.ssh_agents.remove(&host);
        self.ssh_agent_unavailable.remove(&host);
        self.close_ssh_master(&host);
        self.dismiss_overlays();
        cx.notify();
    }

    /// Open the unconnected-host dropdown at a window position.
    pub(super) fn open_remotes_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.dismiss_overlays();
        // Drop the list just below the header's click point.
        self.overlays.remotes_menu = Some(point(position.x, position.y + px(4.0)));
        cx.notify();
    }

    /// Read the SSH hosts again, so a host added to `~/.ssh/config` shows up without a
    /// restart.
    pub(super) fn reload_remotes(&mut self, cx: &mut Context<Self>) {
        // Tests use the real environment; keep the host list deterministic and offline.
        self.remotes = if cfg!(test) {
            Vec::new()
        } else {
            ssh::load_hosts()
        };
        cx.notify();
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
            "Disconnect",
            core_id(command_ids::core::SPACE_DISCONNECT_REMOTE),
            serde_json::json!({ "index": index }),
            IconName::Unplug,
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

    pub(super) fn host_connected(&self, alias: &str, cx: &App) -> bool {
        self.spaces
            .set
            .read(cx)
            .iter()
            .any(|entry| entry.remote_host() == Some(alias))
    }
}

/// Ask a host's master to exit without blocking the UI thread.
fn spawn_ssh_exit(program: String, alias: String, socket: PathBuf) {
    std::thread::spawn(move || {
        let result = std::process::Command::new(program)
            .arg("-O")
            .arg("exit")
            .arg("-S")
            .arg(&socket)
            .arg(&alias)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if let Err(error) = result {
            tracing::debug!(%error, %alias, "ssh: could not close the control master");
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
