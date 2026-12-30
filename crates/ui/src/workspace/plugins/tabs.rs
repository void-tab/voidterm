//! Plugin tab and pane views: opening, focusing, rendering, and closing them.

use super::services::terminal_by_session;
use super::*;

/// The plugin, pane identity, chrome, and initial node for a new plugin tab.
pub(in crate::workspace) struct PluginTab {
    pub(in crate::workspace) plugin: PluginId,
    pub(in crate::workspace) pane: String,
    pub(in crate::workspace) title: SharedString,
    pub(in crate::workspace) icon: Option<IconName>,
    pub(in crate::workspace) node: PluginNode,
}

impl Workspace {
    /// Open a plugin pane as a tab in the active space, creating a path space when the window
    /// has none yet.
    pub(super) fn add_plugin_tab(
        &mut self,
        tab: PluginTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let PluginTab {
            plugin,
            pane,
            title,
            icon,
            node,
        } = tab;
        if self.spaces.active.is_none() {
            self.create_path_space(window, cx);
        }
        let Some(space) = self.spaces.active else {
            return;
        };
        // The tab the plugin opens beside keeps the pane that held its keyboard.
        self.remember_focused_pane(window, cx);
        let view = self.new_plugin_view(plugin.clone(), pane.clone(), node, window, cx, false);
        let added = self.spaces.set.update(cx, |spaces, _| {
            // Another window may have closed the space.
            let entry = spaces.get_mut(space)?;
            entry.tabs.push(Tab::plugin(plugin, pane, title, icon));
            Some(entry.tabs.len() - 1)
        });
        let Some(added) = added else {
            return;
        };
        self.set_active_tab(space, added);
        // The new pane owns the keyboard, and moving focus in or out of it must repaint the
        // split's focus ring.
        let focus = view.read(cx).focus_handle(cx);
        self.content
            .pane_focus
            .push(cx.on_focus_in(&focus, window, |_, _, cx| cx.notify()));
        self.content
            .pane_focus
            .push(cx.on_focus_out(&focus, window, |_, _, _, cx| cx.notify()));
        focus.focus(window, cx);
        self.overlays.menu = None;
        cx.notify();
    }

    /// Open a plugin pane in the sidebar, below the core sections.
    ///
    /// A sidebar pane has no tab: the sidebar draws the view, so the content panel keeps
    /// the terminals the user works in.
    pub(super) fn add_sidebar_pane(
        &mut self,
        plugin: PluginId,
        pane: String,
        node: PluginNode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_plugin_view(plugin, pane, node, window, cx, true);
        cx.notify();
    }

    /// Focus a plugin pane, wherever it is drawn.
    pub(super) fn focus_plugin_pane(
        &mut self,
        plugin: &PluginId,
        pane: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.plugin_view(plugin, pane) else {
            return;
        };
        let focus = view.read(cx).focus_handle(cx);
        focus.focus(window, cx);
    }

    /// A plugin's view for a pane, wired to the window.
    ///
    /// The view is what the pane draws; the plugin publishes the content into it. A pane
    /// that is restored from a session gets its view the same way a fresh one does. An
    /// embedded view is drawn by the sidebar rather than the content panel.
    pub(in crate::workspace) fn new_plugin_view(
        &mut self,
        plugin: PluginId,
        pane: String,
        node: PluginNode,
        window: &mut Window,
        cx: &mut Context<Self>,
        embedded: bool,
    ) -> Entity<crate::plugin_view::PluginView> {
        let prefix = format!("{plugin}.{pane}");
        let event_workspace = cx.weak_entity();
        let event_plugin = plugin.clone();
        let event_pane = pane.clone();
        // The view draws the terminal while the window paints, so the lookup reads the
        // space set itself: the workspace is the window's root, and it may be the very
        // entity that is drawing the pane this view sits in.
        let spaces = self.spaces.set.clone();
        let view = cx.new(|cx| {
            let view = crate::plugin_view::PluginView::new(
                prefix.clone(),
                node,
                Rc::new(move |event, window, cx| {
                    let _ = event_workspace.update(cx, |workspace, cx| {
                        workspace.plugin_view_event(
                            event_plugin.clone(),
                            event_pane.clone(),
                            event,
                            window,
                            cx,
                        );
                    });
                }),
                // A plugin's view may embed a terminal of the window's: the node names the
                // session, and the window finds the terminal that carries it.
                Some(Rc::new(move |id: &str, cx: &App| -> Option<AnyElement> {
                    terminal_by_session(spaces.read(cx), id, cx)
                        .map(|terminal| terminal.into_any_element())
                })),
                window,
                cx,
            );
            if embedded { view.embedded() } else { view }
        });
        self.content
            .plugin_view_owners
            .insert(prefix.clone(), plugin);
        self.content.plugin_views.insert(prefix, view.clone());
        view
    }

    /// A plugin view event, forwarded to the running plugin.
    fn plugin_view_event(
        &mut self,
        plugin: PluginId,
        pane: String,
        event: ViewEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        let Some(host) = &self.plugins.host else {
            tracing::debug!(plugin = %plugin, pane = %pane, ?event, "plugin pane event without host");
            return;
        };
        if let Err(error) = host.notify(
            &plugin,
            "view/event",
            serde_json::json!({ "pane": pane, "event": event }),
        ) {
            tracing::debug!(plugin = %plugin, pane = %pane, %error, "plugin: view event dropped");
        }
    }
}

impl Workspace {
    /// Materialize a plugin's contributed settings page view, reusing the entity when the
    /// same page is contributed again.
    pub(in crate::workspace) fn install_plugin_settings_page(
        &mut self,
        plugin: PluginId,
        page: plugin::contribution::SettingsPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = (plugin.clone(), page.id.clone());
        if let Some(view) = self.plugins.settings_views.get(&key).cloned() {
            view.update(cx, |view, cx| view.set_node(page.view, window, cx));
            cx.notify();
            return;
        }
        let pane = format!("settings-{}", page.id);
        let view = self.new_plugin_view(plugin.clone(), pane, page.view, window, cx, false);
        self.plugins.settings_views.insert(key, view);
        cx.notify();
    }

    /// Ask the plugin for `pane`'s view on the worker pool.
    pub(in crate::workspace) fn spawn_plugin_render(&self, plugin: PluginId, pane: String) {
        let Some(jobs) = self.plugins.jobs.as_ref() else {
            return;
        };
        jobs.submit(crate::plugin_jobs::PluginJob::Render { plugin, pane });
    }

    /// Close a plugin pane, wherever it is drawn.
    ///
    /// A sidebar pane has no tab to close; the pane and its view are dropped.
    pub(in crate::workspace) fn close_plugin_pane(
        &mut self,
        plugin: PluginId,
        pane: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.plugins.state.close_pane(&plugin, &pane);
        self.content
            .plugin_views
            .remove(&format!("{plugin}.{pane}"));
        self.close_plugin_tab(&plugin, &pane, window, cx);
        cx.notify();
    }

    /// Close the tab when it holds only this plugin pane; a split keeps its disconnected pane.
    pub(super) fn close_plugin_tab(
        &mut self,
        plugin: &PluginId,
        pane: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self
            .spaces
            .set
            .read(cx)
            .iter()
            .enumerate()
            .find_map(|(space, entry)| {
                entry
                    .tabs
                    .iter()
                    .position(|tab| {
                        matches!(
                            &tab.root,
                            PaneNode::Leaf(Pane::Plugin {
                                plugin: owner,
                                pane: id,
                                ..
                            }) if owner == plugin && id == pane
                        )
                    })
                    .map(|tab| (space, tab))
            });
        if let Some((space, tab)) = target {
            if self.spaces.active != Some(space) {
                self.activate(space, window, cx);
            }
            self.close_tab(tab, window, cx);
        }
    }
}

impl Workspace {
    pub(in crate::workspace) fn plugin_view(
        &self,
        plugin: &PluginId,
        pane: &str,
    ) -> Option<Entity<crate::plugin_view::PluginView>> {
        self.content
            .plugin_views
            .get(&format!("{plugin}.{pane}"))
            .cloned()
    }
}
