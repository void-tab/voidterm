//! Plugin command dispatch, activation, menus, and context construction.

use super::*;

impl Workspace {
    /// Drain every plugin channel and apply the work to the window.
    pub(in crate::workspace) fn poll_plugins(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let commands: Vec<crate::plugin_ui::UiCommand> = self
            .plugins
            .command_rx
            .as_ref()
            .map(|receiver| receiver.try_iter().collect())
            .unwrap_or_default();
        for command in commands {
            self.handle_plugin_command(command, window, cx);
        }

        let events: Vec<plugin_host::HostEvent> = self
            .plugins
            .events
            .as_ref()
            .map(|receiver| receiver.try_iter().collect())
            .unwrap_or_default();
        for event in events {
            match event {
                plugin_host::HostEvent::Started(_) | plugin_host::HostEvent::Stopped(_) => {
                    self.refresh_plugin_rows();
                }
                plugin_host::HostEvent::Crashed { plugin, reason } => {
                    self.refresh_plugin_rows();
                    self.plugins.notice = Some(SharedString::from(format!("{plugin}: {reason}")));
                }
                other => tracing::debug!(?other, "plugin: host event"),
            }
            cx.notify();
        }

        let results: Vec<PluginAsync> = self.plugins.async_channel.1.try_iter().collect();
        for result in results {
            match result {
                PluginAsync::View { plugin, pane, node } => {
                    // The view validates the tree it is given and draws the error panel
                    // when it is malformed; the pane itself keeps no copy of it.
                    if let Some(view) = self.plugin_view(&plugin, &pane) {
                        view.update(cx, |view, cx| view.set_node(node, window, cx));
                    }
                }
                PluginAsync::Error { pane, message } => {
                    self.plugins.notice = Some(SharedString::from(message));
                    tracing::debug!(pane = %pane, "plugin: view render failed");
                }
            }
            cx.notify();
        }
    }

    pub(in crate::workspace) fn handle_plugin_command(
        &mut self,
        command: crate::plugin_ui::UiCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::plugin_ui::UiCommand;
        if matches!(
            &command,
            UiCommand::TerminalList { .. }
                | UiCommand::TerminalGet { .. }
                | UiCommand::TerminalSnapshot { .. }
                | UiCommand::TerminalWrite { .. }
                | UiCommand::TerminalSendLine { .. }
                | UiCommand::TerminalPaste { .. }
                | UiCommand::TerminalFocus { .. }
                | UiCommand::TerminalSelection { .. }
                | UiCommand::TerminalCopy { .. }
                | UiCommand::SessionCreate { .. }
                | UiCommand::SessionAttach { .. }
                | UiCommand::ClipboardRead { .. }
                | UiCommand::ClipboardWrite { .. }
                | UiCommand::TransferSession { .. }
                | UiCommand::NotesAppend { .. }
                | UiCommand::NotesFinding { .. }
        ) {
            self.handle_plugin_terminal_command(command, window, cx);
            return;
        }
        if matches!(
            &command,
            UiCommand::Confirm { .. } | UiCommand::Prompt { .. }
        ) {
            self.handle_plugin_dialog_command(command, window, cx);
            return;
        }
        match command {
            UiCommand::RegisterContribution {
                plugin,
                contribution,
            } => {
                // A plugin command belongs to the window's command registry, not to the UI
                // store: the store hands it back for the registry to run it.
                let page = match &contribution {
                    plugin::Contribution::SettingsPage(page) => Some(page.clone()),
                    _ => None,
                };
                let registration = self.plugins.state.register(plugin.clone(), contribution);
                if let Some(command) = registration.command {
                    self.register_plugin_command(plugin.clone(), &command, cx);
                }
                if let Some(page) = page {
                    self.install_plugin_settings_page(plugin, page, window, cx);
                }
                cx.notify();
            }
            UiCommand::RemovePlugin { plugin } => {
                let commands: Vec<CommandId> = self
                    .plugins
                    .command_owners
                    .iter()
                    .filter(|(_, owner)| *owner == &plugin)
                    .map(|(command, _)| command.clone())
                    .collect();
                let registry = Rc::make_mut(&mut self.plugins.commands);
                for command in commands {
                    registry.remove(&command);
                    self.plugins.key_chords.remove(&command);
                    self.plugins.command_owners.remove(&command);
                }
                self.refresh_plugin_key_chords();
                let views: Vec<String> = self
                    .content
                    .plugin_view_owners
                    .iter()
                    .filter(|(_, owner)| *owner == &plugin)
                    .map(|(key, _)| key.clone())
                    .collect();
                for key in views {
                    self.content.plugin_views.remove(&key);
                    self.content.plugin_view_owners.remove(&key);
                }
                self.plugins.state.remove_plugin(&plugin);
                self.plugins
                    .settings_views
                    .retain(|(owner, _), _| owner != &plugin);
                cx.notify();
            }
            UiCommand::UpdateSidebarItem { plugin, item } => {
                self.plugins.state.update_sidebar_item(&plugin, item);
                cx.notify();
            }
            UiCommand::VariablesChanged => {
                // A plugin declared a variable or wrote a value: the settings page shows
                // new ones, and the editors of the ones that take text are made.
                self.sync_variable_inputs(window, cx);
                cx.notify();
            }
            UiCommand::OpenPane {
                plugin,
                request,
                reply,
            } => {
                // A singleton pane type is opened once per state: the open pane that
                // carries the same state is reused and focused, so a command that opens it
                // again does not stack a second copy.
                if let Some(existing) = self.plugins.state.singleton_pane(&plugin, &request) {
                    self.focus_plugin_pane(&plugin, &existing, window, cx);
                    let _ = reply.send(Ok(existing));
                    return;
                }
                let pane = self
                    .plugins
                    .state
                    .open_pane(plugin.clone(), request.clone());
                let initial = PluginNode::Empty(plugin::view::EmptyNode {
                    title: request.title.clone(),
                    description: Some("Loading plugin view…".into()),
                    action: None,
                    action_label: None,
                });
                if request.location == plugin_host::SIDEBAR_PANE_LOCATION {
                    self.add_sidebar_pane(plugin.clone(), pane.clone(), initial, window, cx);
                } else {
                    self.add_plugin_tab(
                        PluginTab {
                            plugin: plugin.clone(),
                            pane: pane.clone(),
                            title: request.title.clone().into(),
                            icon: Some(plugin_icon(request.icon.as_deref())),
                            node: initial,
                        },
                        window,
                        cx,
                    );
                }
                self.spawn_plugin_render(plugin, pane.clone());
                let _ = reply.send(Ok(pane));
            }
            UiCommand::ClosePane { plugin, pane } => {
                if self.plugins.state.close_pane(&plugin, &pane).is_some() {
                    let key = format!("{plugin}.{pane}");
                    if self.content.plugin_view_owners.get(&key) == Some(&plugin) {
                        self.content.plugin_views.remove(&key);
                        self.content.plugin_view_owners.remove(&key);
                    }
                }
                self.close_plugin_tab(&plugin, &pane, window, cx);
                cx.notify();
            }
            UiCommand::FocusPane { plugin, pane } => {
                self.focus_plugin_pane(&plugin, &pane, window, cx);
            }
            UiCommand::InvalidatePane { plugin, pane } => {
                self.spawn_plugin_render(plugin, pane);
            }
            UiCommand::Notify {
                plugin,
                notification,
            } => {
                self.plugins.notice = Some(SharedString::from(format!(
                    "{}: {}",
                    plugin, notification.title
                )));
                cx.notify();
            }
            _ => {}
        }
    }

    /// Confirm and prompt dialogs a plugin asked the window to show.
    fn handle_plugin_dialog_command(
        &mut self,
        command: crate::plugin_ui::UiCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::plugin_ui::UiCommand;
        match command {
            UiCommand::Confirm {
                plugin,
                confirm,
                reply,
            } => {
                // The user answers in the window; the plugin waits for the reply.
                self.overlays.plugin_dialog = Some(PluginDialog::Confirm {
                    plugin,
                    title: confirm.title,
                    body: confirm.body,
                    confirm_label: confirm.confirm_label,
                    reply,
                });
                cx.notify();
            }
            UiCommand::Prompt {
                plugin,
                prompt,
                reply,
            } => {
                let fields = prompt
                    .fields
                    .as_object()
                    .map(|fields| fields.keys().cloned().collect::<Vec<String>>())
                    .unwrap_or_default();
                let inputs = fields
                    .into_iter()
                    .map(|name| {
                        let input =
                            cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx));
                        (name, input)
                    })
                    .collect();
                self.overlays.plugin_dialog = Some(PluginDialog::Prompt {
                    plugin,
                    title: prompt.title,
                    fields: inputs,
                    reply,
                });
                cx.notify();
            }
            _ => {}
        }
    }
}

impl Workspace {
    /// The context passed to plugin menu predicates and commands. `terminal` overrides the
    /// active tab's first terminal, for a menu opened on a specific pane.
    pub(in crate::workspace) fn plugin_command_context(
        &self,
        terminal: Option<&Entity<TerminalView>>,
        cx: &App,
    ) -> CommandContext {
        let entry = self.active_space_entry(cx);
        let active = self
            .spaces
            .active
            .map(|space| self.active_tab_of(space, cx));
        let tab = entry.and_then(|entry| entry.tabs.get(active?));
        let tab_title = tab.map(|tab| tab.title(cx).to_string());
        let terminal = terminal
            .cloned()
            .or_else(|| tab.and_then(|tab| tab.terminals().first().cloned()))
            .map(|terminal| {
                let view = terminal.read(cx);
                TerminalContext {
                    id: format!(
                        "{}:{}",
                        active.unwrap_or(0),
                        tab_title.as_deref().unwrap_or_default()
                    ),
                    selection: view.selection_snippet().map(|snippet| snippet.plain),
                }
            });
        CommandContext {
            project: self.project.as_ref().map(|project| project.name.clone()),
            active_space: entry.map(|entry| entry.name().to_owned()),
            active_tab: tab_title,
            terminal,
            menu: None,
            args: serde_json::Value::Null,
        }
    }

    pub(in crate::workspace) fn plugin_menu_context(
        &self,
        target: MenuTarget,
        position: Point<Pixels>,
        cx: &App,
    ) -> CommandContext {
        self.plugin_menu_context_for(target, position, None, cx)
    }

    pub(in crate::workspace) fn plugin_menu_context_for(
        &self,
        target: MenuTarget,
        position: Point<Pixels>,
        terminal: Option<&Entity<TerminalView>>,
        cx: &App,
    ) -> CommandContext {
        let mut context = self.plugin_command_context(terminal, cx);
        context.menu = Some(MenuContext {
            target,
            x: f32::from(position.x),
            y: f32::from(position.y),
        });
        context
    }

    /// Append the plugin contributions for `target` after the core menu items.
    pub(in crate::workspace) fn append_plugin_menu(
        &self,
        target: MenuTarget,
        entries: &mut Vec<MenuEntry>,
        context: &CommandContext,
    ) {
        let mut first = true;
        for (plugin, contribution) in self.plugins.state.menu_items(target, context) {
            entries.push(MenuEntry {
                label: SharedString::from(
                    contribution
                        .label
                        .clone()
                        .unwrap_or_else(|| contribution.command.to_string()),
                ),
                command: contribution.command.clone(),
                args: context.args.clone(),
                icon: plugin_icon(contribution.icon.as_deref()),
                plugin: Some(plugin),
                separator_before: first,
            });
            first = false;
        }
    }

    /// Register one plugin command in the dispatch table, replacing a previous registration
    /// with the same ID so a re-published command keeps its current handler.
    pub(in crate::workspace) fn register_plugin_command(
        &mut self,
        plugin: PluginId,
        command: &plugin::CommandContribution,
        cx: &mut Context<Self>,
    ) {
        if let Some(owner) = self.plugins.command_owners.get(&command.id)
            && owner != &plugin
        {
            tracing::warn!(
                plugin = %plugin,
                owner = %owner,
                command = %command.id,
                "plugin: refused to replace another plugin's command"
            );
            return;
        }
        let handler_plugin = plugin.clone();
        let handler_command = command.id.clone();
        let previous = Rc::make_mut(&mut self.plugins.commands).replace(crate::commands::Command {
            id: command.id.clone(),
            title: command.title.clone().into(),
            category: command.category.clone().map(Into::into),
            icon: Some(plugin_icon(command.icon.as_deref())),
            default_keys: Vec::new(),
            handler: Rc::new(
                move |workspace: &mut Workspace,
                      invocation: crate::commands::CommandInvocation,
                      window: &mut Window,
                      cx: &mut Context<Workspace>| {
                    workspace.invoke_plugin_command(
                        handler_plugin.clone(),
                        handler_command.clone(),
                        invocation.args,
                        window,
                        cx,
                    );
                },
            ),
        });
        if previous.is_some() {
            tracing::debug!(
                plugin = %plugin,
                command = %command.id,
                "plugin: replaced registered command"
            );
        }
        let action = crate::workspace::render::RunPluginCommand {
            plugin: plugin.to_string(),
            command: command.id.to_string(),
        };
        let mut chords = Vec::new();
        for raw in &command.default_keys {
            if let Err(reason) = plugin::contribution::validate_default_key(raw) {
                tracing::warn!(plugin = %plugin, command = %command.id, key = %raw,
                    reason, "plugin: ignored an unsafe default key");
                continue;
            }
            let Some(chord) = crate::shortcuts::normalize_chord(raw) else {
                tracing::warn!(plugin = %plugin, command = %command.id, key = %raw,
                    "plugin: ignored an invalid default key");
                continue;
            };
            if !chord
                .split('-')
                .any(|part| matches!(part, "ctrl" | "alt" | "cmd"))
            {
                tracing::warn!(plugin = %plugin, command = %command.id, key = %chord,
                    "plugin: default key needs Ctrl, Alt, or the platform modifier");
                continue;
            }
            if crate::shortcuts::is_core_chord(&chord) {
                tracing::warn!(plugin = %plugin, command = %command.id, key = %chord,
                    "plugin: default key conflicts with a window shortcut");
                continue;
            }
            bind_plugin_key(cx, &chord, action.clone());
            chords.push(chord);
        }
        self.plugins.key_chords.insert(command.id.clone(), chords);
        self.plugins
            .command_owners
            .insert(command.id.clone(), plugin);
        self.refresh_plugin_key_chords();
    }

    /// Update the terminal's reserved set to the chords plugin commands currently own.
    pub(in crate::workspace) fn refresh_plugin_key_chords(&mut self) {
        crate::shortcuts::set_plugin_chords(
            self.plugins
                .key_chords
                .values()
                .flat_map(|chords| chords.iter().cloned()),
        );
    }

    /// Start the plugins whose activation names one of `activations`.
    ///
    /// A plugin that activates on a command is started the first time that command is
    /// invoked; one that activates on a project starts with it.
    fn start_activated_plugins(
        &mut self,
        matches: impl Fn(&plugin::Activation) -> bool,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.plugins.host.clone() else {
            return;
        };
        let candidates = activating_plugins(&host.discover().plugins, &matches);
        for id in candidates {
            if host.is_running(&id) {
                continue;
            }
            if let Err(error) = host.start(&id) {
                tracing::warn!(plugin = %id, %error, "plugin: could not start");
                if self.plugins.notice.is_none() {
                    self.plugins.notice = Some(SharedString::from(format!("{id}: {error}")));
                }
            }
        }
        cx.notify();
    }

    /// Start the plugins that activate with the project.
    pub(in crate::workspace) fn start_project_plugins(&mut self, cx: &mut Context<Self>) {
        self.start_activated_plugins(
            |activation| matches!(activation, plugin::Activation::ProjectOpen),
            cx,
        );
    }

    /// Start the plugin that activates on `command`, if any.
    fn start_command_plugin(&mut self, command: &CommandId, cx: &mut Context<Self>) {
        let wanted = command.as_str().to_owned();
        self.start_activated_plugins(
            |activation| matches!(activation, plugin::Activation::Command(id) if *id == wanted),
            cx,
        );
    }

    /// Run a plugin command through the registry, falling back to the host for commands that
    /// were contributed before the window could register them.
    pub(in crate::workspace) fn dispatch_plugin_command(
        &mut self,
        plugin: PluginId,
        command: CommandId,
        args: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let invocation = crate::commands::CommandInvocation {
            args: args.clone(),
            context: self.plugin_command_context(None, cx),
        };
        // The handler receives the whole workspace, so the call borrows a clone of the
        // registry instead of the workspace's own. The workspace keeps its copy, so a
        // handler that panics leaves the commands in place. The registry changes on
        // the supervisor channel, never during a dispatch.
        let registry = self.plugins.commands.clone();
        let result = registry.invoke(&command, invocation, self, window, cx);
        match result {
            Ok(()) => {}
            Err(crate::commands::CommandError::NotFound(_)) => {
                // The command may belong to a plugin that activates on it and is not running
                // yet: start it, then let it answer.
                self.start_command_plugin(&command, cx);
                self.invoke_plugin_command(plugin, command, args, window, cx);
            }
            Err(error) => {
                tracing::warn!(
                    plugin = %plugin,
                    command = %command,
                    %error,
                    "plugin: command failed"
                );
            }
        }
    }

    /// Invoke a plugin command off the GPUI thread, so a slow plugin never stalls the window.
    fn invoke_plugin_command(
        &mut self,
        plugin: PluginId,
        command: CommandId,
        args: serde_json::Value,
        window: &mut Window,
        cx: &App,
    ) {
        let Some(jobs) = self.plugins.jobs.as_ref() else {
            return;
        };
        let terminal = self.focused_terminal(window, cx);
        let mut context = self.plugin_command_context(terminal.as_ref(), cx);
        // A terminal selection is terminal content: only a plugin granted terminal.read may
        // receive it in a command context.
        let may_read_terminal = self
            .plugins
            .host
            .as_ref()
            .is_some_and(|host| host.allows(&plugin, plugin::Capability::TerminalRead));
        if !may_read_terminal && let Some(terminal) = context.terminal.as_mut() {
            terminal.selection = None;
        }
        context.args = args.clone();
        let params = match serde_json::to_value(&context) {
            Ok(serde_json::Value::Object(params)) => params,
            Ok(_) => {
                tracing::error!(
                    plugin = %plugin,
                    command = %command,
                    "plugin: the command context is not an object"
                );
                return;
            }
            Err(error) => {
                tracing::error!(plugin = %plugin, command = %command, %error, "plugin: command context");
                return;
            }
        };
        jobs.submit(crate::plugin_jobs::PluginJob::Command {
            plugin,
            command: command.as_str().to_owned(),
            context: serde_json::Value::Object(params),
            args,
        });
    }
}

/// Map a plugin's icon name onto the bundled catalog.
fn plugin_icon(icon: Option<&str>) -> IconName {
    match icon.map(|icon| icon.trim().to_ascii_lowercase()).as_deref() {
        Some("copy") => IconName::Copy,
        Some("paste" | "clipboard-paste") => IconName::ClipboardPaste,
        Some("terminal") => IconName::SquareTerminal,
        Some("folder") => IconName::Folder,
        Some("file") => IconName::File,
        Some("plus" | "new") => IconName::Plus,
        Some("trash" | "delete") => IconName::Trash,
        Some("settings" | "gear") => IconName::Settings,
        Some("star") => IconName::Star,
        Some("search") => IconName::Search,
        Some("info") => IconName::Info,
        _ => IconName::Puzzle,
    }
}

/// The installed plugins whose activation matches.
///
/// A plugin that activates on a command is started the first time that command is invoked;
/// one that activates on a project starts with it.
pub(super) fn activating_plugins(
    plugins: &[plugin::InstalledPlugin],
    matches: impl Fn(&plugin::Activation) -> bool,
) -> Vec<PluginId> {
    plugins
        .iter()
        .filter(|installed| installed.manifest.activation.iter().any(&matches))
        .map(|installed| installed.id.clone())
        .collect()
}

/// Bind one plugin default key in the workspace context, in both spellings a shifted
/// symbol may arrive as.
fn bind_plugin_key(cx: &mut App, chord: &str, action: crate::workspace::render::RunPluginCommand) {
    let Ok(predicate) =
        gpui_kit::KeyBindingContextPredicate::parse(crate::shortcuts::WORKSPACE_CONTEXT)
    else {
        return;
    };
    let predicate = Rc::new(predicate);
    let mut spellings = vec![chord.to_owned()];
    if let Some(spelling) = crate::shortcuts::platform_chord(chord) {
        spellings.push(spelling);
    }
    for spelling in spellings {
        match gpui_kit::KeyBinding::load(
            &spelling,
            Box::new(action.clone()),
            Some(Rc::clone(&predicate)),
            false,
            None,
            cx,
        ) {
            Ok(binding) => cx.bind_keys([binding]),
            Err(error) => tracing::warn!(%error, key = %spelling, "plugin: key not bound"),
        }
    }
}
