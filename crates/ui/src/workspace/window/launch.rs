//! Opening a window: the primary window the user opens, and the one a tab was dragged into.
//!
//! A window is built from its `WindowSetup` — shell, project, palette, settings — in the
//! `Role` it was opened in. The primary window owns the app's session and plugins; a window
//! a tab was dragged into shares the spaces and the plugin host of the window it came from.

use crate::ssh;

use super::super::plugins::build_plugin_rows;
use super::super::space_set::{ProjectSpaces, TerminalSpaces};
use super::super::tree::FileTree;
use super::*;

impl Workspace {
    pub(in crate::workspace) fn new(
        project_root: Option<&Path>,
        work_dir: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_owned());
        Self::with_shell_in(&shell, project_root, work_dir, window, cx)
    }

    #[cfg(test)]
    pub(crate) fn with_shell(
        shell: &str,
        project_root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_shell_in(shell, Some(project_root), project_root, window, cx)
    }

    pub(crate) fn with_shell_in(
        shell: &str,
        project_root: Option<&Path>,
        work_dir: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::workspace::startup::mark("window");
        let settings = Settings::load();
        crate::workspace::startup::mark("settings");
        let shell = settings
            .terminal_shell
            .clone()
            .filter(|shell| !shell.trim().is_empty())
            .unwrap_or_else(|| shell.to_owned());
        let shell = shell.as_str();
        let palette = settings
            .theme
            .resolve(is_dark_appearance(window.appearance()));
        crate::workspace::startup::mark("appearance");

        let mut error = Settings::take_config_error().map(|problem| {
            SharedString::from(format!(
                "config.yaml could not be parsed ({problem}); using defaults"
            ))
        });
        let project = project_root.and_then(|root| match settings.open_project_cached(root) {
            Ok(project) => Some(project),
            Err(problem) => {
                tracing::error!(%problem, "project: could not open {}", root.display());
                error = Some(SharedString::from(problem.to_string()));
                None
            }
        });
        crate::workspace::startup::mark("project");
        Self::build(
            WindowSetup {
                shell: shell.to_owned(),
                project,
                error,
                palette,
                settings,
                project_root: project_root.map(Path::to_path_buf),
                work_dir: work_dir.to_path_buf(),
            },
            Role::Primary,
            window,
            cx,
        )
    }

    /// A window a tab was dragged into: the same spaces, and the tab it was let go of.
    ///
    /// The window owns neither the session nor the plugins: the window the user opened
    /// keeps both. The spaces are shared with the window the tab came from, so the tab is
    /// not moved: both windows show it, and each shows the tab it was left on.
    pub(in crate::workspace) fn detached(
        state: crate::workspace::detach::DetachedState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let crate::workspace::detach::DetachedState {
            project,
            settings,
            shell,
            work_dir,
            space,
            tab,
            sidebar,
        } = state;
        let palette = settings
            .theme
            .resolve(is_dark_appearance(window.appearance()));
        let project_root = project.as_ref().map(|project| project.root.clone());
        Self::build(
            WindowSetup {
                shell,
                project,
                error: None,
                palette,
                settings,
                project_root,
                work_dir,
            },
            Role::Detached {
                space,
                tab,
                sidebar,
            },
            window,
            cx,
        )
    }

    /// The window's content, in the mode it was opened in.
    fn build(setup: WindowSetup, role: Role, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let PreparedWindow {
            shell,
            project,
            error,
            palette,
            settings,
            project_root,
            work_dir,
            sidebar_visible,
            snippets,
            startup_config,
            base_env,
            variables,
            window_activation,
            appearance_change,
            remotes,
            remotes_store,
            remotes_store_path,
            remotes_config_path,
            remote_projects_store,
            remote_projects_path,
            files_collapsed,
            files_show_hidden,
        } = Self::prepare_window(setup, &role, window, cx);
        let mut workspace = Self {
            project,
            snippets,
            variables,
            base_env,
            content: ContentState {
                remote: RemoteState::default(),
                tree: FileTree::new(files_collapsed, files_show_hidden),
                tree_clipboard: None,
                tree_scroll: ScrollHandle::new(),
                tree_filter: None,
                tree_filter_events: None,
                disk_watch: None,
                branches: HashMap::new(),
                plugin_views: HashMap::new(),
                plugin_view_owners: HashMap::new(),
                terminal_events: Vec::new(),
                wired_terminals: HashSet::new(),
                pane_focus: Vec::new(),
                code_events: Vec::new(),
            },
            work_dir: work_dir.clone(),
            settings,
            spaces: SpaceState {
                set: cx.new(|_| SpaceSet::new()),
                active: None,
                active_tabs: HashMap::new(),
                ids: Vec::new(),
                change: None,
                terminal: None,
                borrowed: None,
            },
            remotes,
            remotes_store,
            remotes_store_path,
            remotes_config_path,
            file_service: crate::file_service::shared(),
            remote_projects_store,
            remote_projects_path,
            ssh_agents: HashMap::new(),
            ssh_agents_connecting: HashSet::new(),
            ssh_agent_retry_at: HashMap::new(),
            overlays: OverlayState {
                menu: None,
                menu_terminal: None,
                menu_quickshell: None,
                palette: None,
                settings_panel: None,
                confirm_delete: None,
                confirm_subnote_delete: None,
                confirm_tree_delete: None,
                confirm_project_delete: None,
                add_hovered: false,
                add_menu_hovered: false,
                confirm_discard: None,
                confirm_paste: None,
                confirm_quit: false,
                code_save: None,
                code_conflict: None,
                markdown_conflict: None,
                new_project: None,
                file_prompt: None,
                search_prompt: None,
                large_file: None,
                layout_prompt: None,
                tree_prompt: None,
                pending_layout: None,
                pending_layout_replace: None,
                path_rename: None,
                plugin_dialog: None,
                pending_settings_restore: None,
                remotes_menu: None,
                remotes_show_hidden: false,
                auth: None,
                remote_folder: None,
                error,
            },
            ssh_sockets: HashMap::new(),
            ssh_program: "ssh".to_owned(),
            window_title: String::new(),
            last_window_geometry: None,
            window_geometry_generation: 0,
            saves_window_geometry: matches!(role, Role::Primary),
            documents: DocumentState {
                editors: HashMap::new(),
                find: HashMap::new(),
                code_request: 0,
                palette_request: 0,
                search_request: 0,
                file_prompt_request: 0,
                remote_tree_request: 0,
                remote_folder_request: 0,
                tree_prompt_request: 0,
                quickshell_tabs: Vec::new(),
            },
            focus: cx.focus_handle(),
            core_commands: Rc::new(crate::commands::CommandRegistry::new()),
            broadcast: crate::broadcast::BroadcastHandle::new(),
            attention: VecDeque::new(),
            notify_program: if cfg!(test) {
                String::new()
            } else {
                "notify-send".to_owned()
            },
            selection_anchor: None,
            control_inbox: Vec::new(),
            shell: shell.to_owned(),
            sidebar_visible,
            switcher: SwitcherState {
                visible: false,
                all_expanded: false,
                archived_expanded: false,
                projects: Vec::new(),
                archived: Vec::new(),
                selected: HashSet::new(),
                selection_anchor: None,
                cursor: None,
            },
            tabs: TabState {
                scroll: ScrollHandle::new(),
                new_tab_open: false,
                new_tab_hovered: false,
                new_tab_armed: true,
                new_tab_dwell: None,
                new_tab_generation: 0,
                revealed: None,
                reveal: None,
                focus: false,
                sidebar_focus: None,
                renaming: None,
                split_drag: None,
                drop_mark: None,
                pane_space_target: None,
                selected: HashSet::new(),
                dragging: None,
                pane_drop: None,
                split_bounds: HashMap::new(),
            },
            events: crate::workspace::automation_bus(),
            closed_tabs: Vec::new(),
            plugins: PluginState {
                state: crate::plugin_state::PluginUiState::new(),
                host: None,
                command_rx: None,
                commands: Rc::new(crate::commands::CommandRegistry::new()),
                events: None,
                async_channel: mpsc::channel(),
                jobs: None,
                rows: Vec::new(),
                notice: None,
                key_chords: HashMap::new(),
                command_owners: HashMap::new(),
                settings_views: Default::default(),
            },
            session: SessionState::default(),
            _window_activation: window_activation,
            _appearance_change: appearance_change,
        };
        // `WindowOptions` chooses the appearance before this view exists. Activating the
        // resolved palette here reasserts it on the UI thread, so a saved opacity below 100%
        // always reaches the compositor instead of depending on startup ordering. The other
        // windows already follow this palette: a new window adopts it, it does not change it.
        workspace.activate_palette(palette, window, cx);
        // A window a tab was dragged into shows the space the tab came from, and the tab
        // it was let go of; the window the user opened shows the project's own spaces.
        let (detached, space, tab) = match &role {
            Role::Primary => (false, 0, None),
            Role::Detached { space, tab, .. } => (true, *space, Some(*tab)),
        };
        // The spaces the window shows. Terminal mode's belong to the app, and a
        // project's belong to the project: every window showing one shares its tabs
        // and terminals.
        let (spaces, created) = match &role {
            Role::Primary => match workspace.project.as_ref() {
                Some(project) => ProjectSpaces::get(
                    project.data_dir.clone(),
                    || Self::spaces_from_project(project),
                    cx,
                ),
                None => TerminalSpaces::ensure(cx),
            },
            Role::Detached { .. } => match workspace.project.as_ref() {
                Some(project) => (
                    ProjectSpaces::get(
                        project.data_dir.clone(),
                        || Self::spaces_from_project(project),
                        cx,
                    )
                    .0,
                    false,
                ),
                None => (TerminalSpaces::get(cx), false),
            },
        };
        workspace.spaces.set = spaces;
        // Another window's tab, split, rename or close reaches this window through the
        // shared set; the selection this window shows is remapped, not shared.
        workspace.watch_spaces(cx);
        workspace.wire_space_terminals(window, cx);
        // A window a tab was dragged into shows the tab it was let go of. The tab stays in
        // the shared set, so the window it came from keeps showing the tab it had.
        if detached && let Some(tab) = tab {
            workspace.set_active_tab(space, tab);
        }
        crate::workspace::startup::mark("spaces");
        workspace.start_plugin_host(project_root, detached, window, cx);
        workspace.watch_project(cx);
        workspace.restore_space_session(&role, startup_config, work_dir, created, window, cx);
        workspace.sync_space_ids(cx);
        // The tree starts over the directory the window's files live in, even when
        // the project has no space to focus yet.
        workspace.sync_file_tree(cx);
        crate::workspace::startup::mark("tree");
        // The watcher reads the disk off the UI thread: the branch labels the pane
        // headers show are ready a moment after the window opens, not at the first
        // paint.
        workspace.watch_disk(cx);
        workspace.register_core_commands();
        crate::workspace::startup::mark("commands");
        crate::workspace::control::register(cx.weak_entity());
        Self::guard_window_close(window, cx);
        workspace
    }

    /// Intercept closing the last window when unsaved edits are open, showing the quit
    /// confirmation instead of letting the window manager end the process.
    fn guard_window_close(window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_window, cx| {
            let Some(workspace) = weak.upgrade() else {
                return true;
            };
            if cx.windows().len() > 1 {
                return true;
            }
            workspace.update(cx, |workspace, cx| {
                if workspace.has_unsaved_edits(cx) {
                    workspace.overlays.confirm_quit = true;
                    cx.notify();
                    false
                } else {
                    if cx.windows().len() == 1 {
                        workspace.cleanup_ssh_masters();
                    }
                    true
                }
            })
        });
    }

    /// Keep the window's cached space-id order in step with the shared set.
    fn sync_space_ids(&mut self, cx: &mut Context<Self>) {
        self.spaces.ids = self.spaces.set.read(cx).iter().map(SpaceId::of).collect();
    }

    fn prepare_window(
        setup: WindowSetup,
        role: &Role,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PreparedWindow {
        let WindowSetup {
            shell,
            project,
            error,
            palette,
            settings,
            project_root,
            work_dir,
        } = setup;
        // The sidebar's shape. A window a tab was dragged into keeps the shape of the
        // window it came from. A window opened in project mode starts with the sidebar
        // open; one opened in terminal mode starts folded, where the strip holds the
        // path spaces and there is no project tree to show. A session file restores the
        // shape the window was last left at.
        let sidebar_visible = match &role {
            Role::Primary => project.is_some(),
            Role::Detached { sidebar, .. } => *sidebar,
        };
        let snippets = project
            .as_ref()
            .map(|project| Arc::new(SnippetStore::new(project.snippets_dir())));
        let startup_config = project
            .as_ref()
            .map(|project| project.startup().clone())
            .unwrap_or_default();
        let base_env: Vec<(String, String)> = startup_config
            .env
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        // The project's variables live beside its other state; a window without a project
        // keeps them in memory.
        let variables = Arc::new(crate::variables::VariableStore::open(
            project_root.as_deref(),
        ));
        let window_activation = cx.observe_window_activation(window, |workspace, window, cx| {
            if window.is_window_active()
                && let Some(active) = workspace.spaces.active
            {
                workspace.clear_space_status(active, cx);
                workspace.clear_active_tab_status(active, cx);
            }
            // The focused pane's ring fades while the window is inactive.
            cx.notify();
        });
        // `Appearance::System` follows the compositor while the window is open, not only at
        // startup.
        let appearance_change = {
            let workspace = cx.weak_entity();
            window.observe_window_appearance(move |window, cx| {
                let system_dark = is_dark_appearance(window.appearance());
                if let Some(workspace) = workspace.upgrade() {
                    workspace.update(cx, |workspace, cx| {
                        workspace.system_appearance_changed(system_dark, window, cx);
                    });
                }
            })
        };
        // Tests use the real environment; keep the host list deterministic and offline.
        let remotes_store_path = ssh::store_path();
        let remotes_config_path = ssh::config_path();
        let remote_projects_path = ssh::remote_projects_path();
        let (remotes, remotes_store) = if cfg!(test) {
            (Vec::new(), ssh::RemotesStore::default())
        } else {
            let catalog = ssh::load_catalog(&remotes_store_path, &remotes_config_path);
            if let Some(error) = catalog.error {
                tracing::error!(%error, "remotes: could not load the remote catalog");
            }
            (catalog.remotes, catalog.store)
        };
        let remote_projects_store = if cfg!(test) {
            ssh::RemoteProjectsStore::default()
        } else {
            ssh::RemoteProjectsStore::load_from(&remote_projects_path).unwrap_or_else(|error| {
                tracing::error!(%error, "remotes: could not load remote projects");
                ssh::RemoteProjectsStore::default()
            })
        };
        // The tree starts folded, unless this project remembers it open.
        let files_collapsed = project
            .as_ref()
            .map(|project| project.files_collapsed())
            .unwrap_or(true);
        // Hidden files stay out, unless this project remembers them shown.
        let files_show_hidden = project
            .as_ref()
            .map(|project| project.files_show_hidden())
            .unwrap_or(false);
        PreparedWindow {
            shell,
            project,
            error,
            palette,
            settings,
            project_root,
            work_dir,
            sidebar_visible,
            snippets,
            startup_config,
            base_env,
            variables,
            window_activation,
            appearance_change,
            remotes,
            remotes_store,
            remotes_store_path,
            remotes_config_path,
            remote_projects_store,
            remote_projects_path,
            files_collapsed,
            files_show_hidden,
        }
    }

    fn start_plugin_host(
        &mut self,
        project_root: Option<PathBuf>,
        detached: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The plugin host is best-effort: a failure leaves the window usable without plugins.
        // The tests do not run plugins: a machine with plugins installed would otherwise
        // start them, and their panes and commands would change what the window draws.
        // A window a tab was dragged into shares the host of the window it came from.
        if !cfg!(test) && !detached {
            let (bridge, commands) = crate::plugin_ui::PluginUiBridge::new(256);
            let (event_tx, event_rx) = crossbeam_channel::bounded(256);
            let mut config = plugin_host::HostConfig::new(
                project_root.clone(),
                self.project.as_ref().map(|entry| entry.name.clone()),
                env!("CARGO_PKG_VERSION"),
            );
            config.events = event_tx;
            // One bus carries the host's events: workspace events, network lifecycle events,
            // and transfers all go through the workspace's bus, which plugins subscribe to.
            let bus = self.events.clone();
            config.event_source = Some(Arc::new(plugin_runtime::BusEvents::new(bus.clone())));
            let (net_tx, net_rx) = crossbeam_channel::bounded(256);
            plugin_runtime::spawn_event_bridge(net_rx, bus.clone());
            let (transfer_tx, transfer_rx) = crossbeam_channel::bounded(256);
            plugin_runtime::spawn_transfer_bridge(transfer_rx, bus);
            let runtime = Arc::new(plugin_runtime::RuntimeServices::new(
                project_root.clone(),
                net_tx,
                plugin::install::tool_cache_dir(),
                Arc::new(plugin_runtime::CurlFetcher),
            ));
            let services = Arc::new(crate::plugin_services::AppServices::new(
                runtime,
                Arc::clone(&bridge),
                transfer_tx,
                Arc::clone(&self.variables),
            ));
            let ui: Arc<dyn plugin_host::HostUi> = bridge.clone();
            match plugin_host::Host::new(config, ui, services) {
                Ok(host) => {
                    let host = Arc::new(host);
                    for (plugin, contribution) in host.contributions() {
                        if let plugin::Contribution::Command(command) = &contribution {
                            self.register_plugin_command(plugin.clone(), command, cx);
                        }
                        let page = match &contribution {
                            plugin::Contribution::SettingsPage(page) => Some(page.clone()),
                            _ => None,
                        };
                        self.plugins.state.register(plugin.clone(), contribution);
                        if let Some(page) = page {
                            self.install_plugin_settings_page(plugin, page, window, cx);
                        }
                    }
                    self.plugins.rows = build_plugin_rows(&host);
                    self.plugins.command_rx = Some(commands);
                    self.plugins.events = Some(event_rx);
                    for installed in host.discover().plugins {
                        let startup = installed.manifest.activation.is_empty()
                            || installed.manifest.activation.contains(&Activation::Startup)
                            || installed
                                .manifest
                                .activation
                                .contains(&Activation::ProjectOpen);
                        if !(startup && installed.state.enabled && installed.is_approved()) {
                            continue;
                        }
                        if let Err(error) = host.start(&installed.id) {
                            tracing::error!(plugin = %installed.id, %error, "plugin: could not start");
                            if self.plugins.notice.is_none() {
                                self.plugins.notice =
                                    Some(SharedString::from(format!("{}: {error}", installed.id)));
                            }
                        }
                    }
                    // The pool runs the plugin calls that would otherwise block the
                    // window: pane renders and command invocations.
                    self.plugins.jobs = Some(crate::plugin_jobs::PluginJobs::start(
                        Arc::clone(&host),
                        self.plugins.async_channel.0.clone(),
                        4,
                    ));
                    self.plugins.host = Some(host);
                }
                Err(error) => {
                    tracing::error!(%error, "plugin: host unavailable");
                    self.plugins.notice =
                        Some(SharedString::from(format!("Plugins unavailable: {error}")));
                }
            }
        }
        crate::workspace::startup::mark("plugins");
    }

    fn watch_project(&mut self, cx: &mut Context<Self>) {
        // Follow the project directory: a renamed H1 or a new file reaches the sidebar.
        // An inotify-backed watcher wakes the loop on changes; a slow fallback tick
        // still reads the disk in case the platform watcher misses one.
        let root = self
            .project
            .as_ref()
            .map(|project| project.root.clone())
            .unwrap_or_else(|| self.work_dir.clone());
        self.ensure_disk_watch(&root);
        let dirty = self
            .content
            .disk_watch
            .as_ref()
            .map(super::super::spaces::DiskWatch::dirty_flag);
        let active = self
            .content
            .disk_watch
            .as_ref()
            .map(super::super::spaces::DiskWatch::active_flag);
        let wake = self
            .content
            .disk_watch
            .as_ref()
            .map(super::super::spaces::DiskWatch::wake);
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            use std::sync::atomic::Ordering;
            let mut last_poll = Instant::now();
            loop {
                let watching = active
                    .as_ref()
                    .is_some_and(|active| active.load(Ordering::Acquire));
                match (&wake, watching) {
                    // The watcher signals every change; the timer only re-reads as a
                    // fallback for a missed platform event.
                    (Some(wake), true) => {
                        let woken = Box::pin(wake.wait());
                        let timer =
                            Box::pin(cx.background_executor().timer(Duration::from_secs(30)));
                        let _ = futures::future::select(woken, timer).await;
                    }
                    // No inotify watch (a home directory, or the watcher failed to
                    // start): poll at the old interval.
                    _ => {
                        cx.background_executor()
                            .timer(Duration::from_millis(750))
                            .await;
                    }
                }
                let watching = active
                    .as_ref()
                    .is_some_and(|active| active.load(Ordering::Acquire));
                let notified = watching
                    && dirty
                        .as_ref()
                        .is_some_and(|dirty| dirty.swap(false, Ordering::AcqRel));
                if notified {
                    // Coalesce a burst of writes before reading the disk. Events that
                    // arrive during the wait stay marked for the next pass.
                    cx.background_executor()
                        .timer(Duration::from_millis(60))
                        .await;
                }
                let fallback = if watching {
                    Duration::from_secs(30)
                } else {
                    Duration::from_millis(750)
                };
                let poll = !watching || last_poll.elapsed() >= fallback;
                if !notified && !poll {
                    continue;
                }
                last_poll = Instant::now();
                if weak
                    .update(cx, |workspace, cx| workspace.sync_spaces(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        if !cfg!(test)
            && let Some(root) = self.project.as_ref().map(|project| project.root.clone())
        {
            self.settings
                .record_project_async(&root, cx.background_executor().is_test());
        }
    }

    /// Watch `root` for changes, replacing the watcher when the project switches.
    pub(in crate::workspace) fn ensure_disk_watch(&mut self, root: &Path) {
        if let Some(watch) = self.content.disk_watch.as_mut() {
            watch.retarget(root);
            return;
        }
        self.content.disk_watch = Some(super::super::spaces::DiskWatch::new(root));
    }
}
