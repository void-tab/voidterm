//! The UI-side plugin contribution and pane store.
//!
//! The supervisor validates contributions before they reach the UI, but the UI still owns the
//! ordering, replacement, and lifetime rules: a repeat `(plugin, id)` replaces the earlier
//! contribution, removing a plugin drops everything it registered, and panes keep their state
//! until they are closed. The renderer never mutates this store concurrently; it lives on the
//! GPUI thread beside the window.

use std::collections::{BTreeMap, HashMap};

use plugin::PluginId;
use plugin::contribution::{
    CommandContext, CommandContribution, CommandId, Contribution, MenuContribution, MenuTarget,
    PaneType, SettingsPage, SidebarItem, SidebarSection, StatusItem,
};
use plugin_host::OpenPaneRequest;

/// An open plugin pane.
#[derive(Clone, Debug)]
pub struct PluginPane {
    /// The stable host-side pane id, `<plugin>.<pane_type>.<n>`.
    pub id: String,
    /// The plugin that opened the pane.
    pub plugin: PluginId,
    /// The contributed pane type.
    pub pane_type: String,
    /// The title shown on the tab or pane header.
    pub title: String,
    /// Where the pane is drawn: the content panel, or the sidebar.
    pub location: String,
    /// The opaque state the plugin passed with `ui/openPane`.
    ///
    /// The plugin owns the state: the host keeps it with the pane and keys the pane by it,
    /// so a singleton pane type opens one pane per state.
    pub state: serde_json::Value,
}

/// Every contribution a plugin has registered with the UI, plus its open panes.
#[derive(Default)]
pub struct PluginUiState {
    menus: BTreeMap<(PluginId, String), MenuContribution>,
    sections: BTreeMap<(PluginId, String), SidebarSection>,
    items: BTreeMap<(PluginId, String), SidebarItem>,
    status: BTreeMap<(PluginId, String), StatusItem>,
    pane_types: BTreeMap<(PluginId, String), PaneType>,
    settings: BTreeMap<(PluginId, String), SettingsPage>,
    panes: BTreeMap<String, PluginPane>,
    pane_counters: HashMap<(PluginId, String), u64>,
}

/// What the UI store took from one contribution.
///
/// A plugin command is not a UI contribution: the window's command registry owns plugin
/// commands, so the store hands the command back for the caller to register there instead of
/// keeping a second copy of it.
pub struct Registration {
    /// The plugin command the caller must add to the command registry.
    pub command: Option<CommandContribution>,
}

impl PluginUiState {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds or replaces one contribution.
    ///
    /// Contributions are keyed by `(plugin, id)`, so a plugin republishing an ID updates the
    /// entry rather than growing the store. A command contribution is handed back instead of
    /// being kept: the window's command registry is the one that runs it.
    pub fn register(&mut self, plugin: PluginId, contribution: Contribution) -> Registration {
        let command = match contribution {
            Contribution::Command(command) => Some(command),
            Contribution::Menu(menu) => {
                self.menus.insert((plugin, menu.id.clone()), menu);
                None
            }
            Contribution::SidebarSection(section) => {
                self.sections.insert((plugin, section.id.clone()), section);
                None
            }
            Contribution::SidebarItem(item) => {
                self.items.insert((plugin, item.id.clone()), item);
                None
            }
            Contribution::StatusItem(item) => {
                self.status.insert((plugin, item.id.clone()), item);
                None
            }
            Contribution::PaneType(pane_type) => {
                self.pane_types
                    .insert((plugin, pane_type.id.clone()), pane_type);
                None
            }
            Contribution::SettingsPage(page) => {
                self.settings.insert((plugin, page.id.clone()), page);
                None
            }
        };
        Registration { command }
    }

    /// Drops every contribution and pane owned by `plugin`.
    pub fn remove_plugin(&mut self, plugin: &PluginId) {
        self.menus.retain(|(owner, _), _| owner != plugin);
        self.sections.retain(|(owner, _), _| owner != plugin);
        self.items.retain(|(owner, _), _| owner != plugin);
        self.status.retain(|(owner, _), _| owner != plugin);
        self.pane_types.retain(|(owner, _), _| owner != plugin);
        self.settings.retain(|(owner, _), _| owner != plugin);
        self.panes.retain(|_, pane| &pane.plugin != plugin);
        self.pane_counters.retain(|(owner, _), _| owner != plugin);
    }

    /// Adds or replaces one plugin's sidebar item, keeping its section.
    pub fn update_sidebar_item(&mut self, plugin: &PluginId, item: SidebarItem) {
        self.items.insert((plugin.clone(), item.id.clone()), item);
    }

    /// Opens a pane and returns its stable id.
    ///
    /// The id is `<plugin>.<pane_type>.<n>`, with a per-plugin, per-type counter. The pane
    /// starts without a view; the plugin publishes one with `ui/setView`.
    pub fn open_pane(&mut self, plugin: PluginId, request: OpenPaneRequest) -> String {
        let counter = self
            .pane_counters
            .entry((plugin.clone(), request.pane_type.clone()))
            .or_insert(0);
        let id = loop {
            *counter += 1;
            let candidate = format!("{plugin}.{}.{}", request.pane_type, counter);
            if !self.panes.contains_key(&candidate) {
                break candidate;
            }
        };
        self.panes.insert(
            id.clone(),
            PluginPane {
                id: id.clone(),
                plugin,
                pane_type: request.pane_type,
                title: request.title,
                location: request.location,
                state: request.state,
            },
        );
        id
    }

    /// The open pane a singleton pane type already has for `request`.
    ///
    /// A pane type registered as a singleton is opened once per state: the host reuses the
    /// pane that carries the same state instead of stacking a second copy of the same view.
    pub fn singleton_pane(&self, plugin: &PluginId, request: &OpenPaneRequest) -> Option<String> {
        let registered = self
            .pane_types
            .get(&(plugin.clone(), request.pane_type.clone()))?;
        if !registered.singleton {
            return None;
        }
        self.panes
            .iter()
            .find(|(_, pane)| {
                pane.plugin == *plugin
                    && pane.pane_type == request.pane_type
                    && pane.state == request.state
            })
            .map(|(id, _)| id.clone())
    }

    /// The panes the sidebar draws, in open order.
    pub fn sidebar_panes(&self) -> Vec<(PluginId, &PluginPane)> {
        self.panes
            .values()
            .filter(|pane| pane.location == plugin_host::SIDEBAR_PANE_LOCATION)
            .map(|pane| (pane.plugin.clone(), pane))
            .collect()
    }

    /// The command a pane's `+` runs, when the pane's type declares one.
    pub fn pane_add_command(&self, plugin: &PluginId, pane_type: &str) -> Option<CommandId> {
        self.pane_types
            .get(&(plugin.clone(), pane_type.to_owned()))
            .and_then(|pane_type| pane_type.add_command.clone())
    }

    /// Closes a pane and returns it.
    ///
    /// A pane is only closed for the plugin that owns it.
    pub fn close_pane(&mut self, plugin: &PluginId, pane: &str) -> Option<PluginPane> {
        let owned = self
            .panes
            .get(pane)
            .is_some_and(|entry| &entry.plugin == plugin);
        if !owned {
            return None;
        }
        self.panes.remove(pane)
    }

    /// Every menu contribution for `target` whose predicate matches `context`.
    ///
    /// Sorted by group, then order, then id, with the plugin id as the final tiebreak.
    pub fn menu_items(
        &self,
        target: MenuTarget,
        context: &CommandContext,
    ) -> Vec<(PluginId, MenuContribution)> {
        let mut items: Vec<_> = self
            .menus
            .iter()
            .filter(|(_, menu)| menu.target == target)
            .filter(|(_, menu)| match &menu.when {
                Some(predicate) => predicate.matches(context),
                None => true,
            })
            .map(|((plugin, _), menu)| (plugin.clone(), menu.clone()))
            .collect();
        items.sort_by(|(left_plugin, left), (right_plugin, right)| {
            left.group
                .cmp(&right.group)
                .then_with(|| left.order.cmp(&right.order))
                .then_with(|| left.id.cmp(&right.id))
                .then_with(|| left_plugin.as_str().cmp(right_plugin.as_str()))
        });
        items
    }

    /// Every sidebar section, ordered by order then id, with plugin id as the tiebreak.
    pub fn sections(&self) -> Vec<(PluginId, SidebarSection)> {
        let mut sections: Vec<_> = self
            .sections
            .iter()
            .map(|((plugin, _), section)| (plugin.clone(), section.clone()))
            .collect();
        sections.sort_by(|(left_plugin, left), (right_plugin, right)| {
            left.order
                .cmp(&right.order)
                .then_with(|| left.id.cmp(&right.id))
                .then_with(|| left_plugin.as_str().cmp(right_plugin.as_str()))
        });
        sections
    }

    /// The items `plugin` contributed to `section`, ordered by id with plugin id as the
    /// tiebreak. Items are scoped to the plugin that owns the section, so one plugin cannot
    /// inject rows into another plugin's sidebar section.
    pub fn items_for(&self, plugin: &PluginId, section: &str) -> Vec<(PluginId, SidebarItem)> {
        let mut items: Vec<_> = self
            .items
            .iter()
            .filter(|((owner, _), item)| owner == plugin && item.section == section)
            .map(|((plugin, _), item)| (plugin.clone(), item.clone()))
            .collect();
        items.sort_by(|(left_plugin, left), (right_plugin, right)| {
            left.id
                .cmp(&right.id)
                .then_with(|| left_plugin.as_str().cmp(right_plugin.as_str()))
        });
        items
    }

    /// Every status item, ordered by id with plugin id as the tiebreak.
    pub fn status_items(&self) -> Vec<(PluginId, StatusItem)> {
        let mut items: Vec<_> = self
            .status
            .iter()
            .map(|((plugin, _), item)| (plugin.clone(), item.clone()))
            .collect();
        items.sort_by(|(left_plugin, left), (right_plugin, right)| {
            left.id
                .cmp(&right.id)
                .then_with(|| left_plugin.as_str().cmp(right_plugin.as_str()))
        });
        items
    }

    /// Every settings page, ordered by id with plugin id as the tiebreak.
    pub fn settings_pages(&self) -> Vec<(PluginId, SettingsPage)> {
        let mut pages: Vec<_> = self
            .settings
            .iter()
            .map(|((plugin, _), page)| (plugin.clone(), page.clone()))
            .collect();
        pages.sort_by(|(left_plugin, left), (right_plugin, right)| {
            left.id
                .cmp(&right.id)
                .then_with(|| left_plugin.as_str().cmp(right_plugin.as_str()))
        });
        pages
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plugin::contribution::{SidebarSection, TerminalContext};
    use serde_json::json;

    fn plugin(name: &str) -> PluginId {
        PluginId::new(name).expect("valid plugin id")
    }

    fn section(id: &str, order: i32, title: &str) -> SidebarSection {
        SidebarSection {
            id: id.to_owned(),
            title: title.to_owned(),
            icon: None,
            order,
            collapsible: false,
        }
    }

    fn item(section: &str, id: &str, title: &str) -> SidebarItem {
        SidebarItem {
            id: id.to_owned(),
            section: section.to_owned(),
            title: title.to_owned(),
            subtitle: None,
            icon: None,
            badge: None,
            status: None,
            command: None,
            actions: Vec::new(),
        }
    }

    fn menu(id: &str, target: MenuTarget, when: Option<serde_json::Value>) -> MenuContribution {
        MenuContribution {
            id: id.to_owned(),
            target,
            command: plugin::contribution::CommandId::new("demo.run").expect("command id"),
            label: Some(id.to_owned()),
            icon: None,
            group: "demo".to_owned(),
            order: 0,
            when: when.map(plugin::contribution::Predicate),
        }
    }

    fn command(id: &str) -> plugin::contribution::CommandContribution {
        plugin::contribution::CommandContribution {
            id: plugin::contribution::CommandId::new(id).expect("command id"),
            title: id.to_owned(),
            description: None,
            category: None,
            icon: None,
            default_keys: Vec::new(),
        }
    }

    #[test]
    fn registration_replaces_repeated_ids_and_removal_drops_everything() {
        let demo = plugin("demo");
        let other = plugin("other");
        let mut state = PluginUiState::new();

        state.register(
            demo.clone(),
            Contribution::SidebarSection(section("main", 0, "Demo")),
        );
        state.register(
            demo.clone(),
            Contribution::SidebarSection(section("main", 0, "Demo updated")),
        );
        state.register(
            demo.clone(),
            Contribution::SidebarItem(item("main", "entry", "Entry")),
        );
        state.register(
            other.clone(),
            Contribution::SidebarSection(section("other", 0, "Other")),
        );

        assert_eq!(state.sections().len(), 2);
        assert_eq!(state.sections()[0].1.title, "Demo updated");

        let pane = state.open_pane(
            demo.clone(),
            OpenPaneRequest {
                pane_type: "log".to_owned(),
                title: "Log".to_owned(),
                location: plugin_host::SIDEBAR_PANE_LOCATION.to_owned(),
                ..OpenPaneRequest::default()
            },
        );
        assert_eq!(state.sidebar_panes().len(), 1);

        state.remove_plugin(&demo);

        assert!(state.sections().iter().all(|(owner, _)| owner == &other));
        assert!(state.items_for(&demo, "main").is_empty());
        // The pane the plugin opened goes with it.
        assert!(state.sidebar_panes().is_empty());
        assert!(state.close_pane(&demo, &pane).is_none());
    }

    #[test]
    fn a_command_contribution_is_handed_back_for_the_command_registry() {
        let demo = plugin("demo");
        let mut state = PluginUiState::new();

        let registration = state.register(demo.clone(), Contribution::Command(command("demo.run")));

        let contribution = registration.command.expect("the command is handed back");
        assert_eq!(contribution.id.as_str(), "demo.run");
    }

    #[test]
    fn sections_and_items_use_deterministic_order() {
        let alpha = plugin("alpha");
        let beta = plugin("beta");
        let mut state = PluginUiState::new();

        state.register(
            beta.clone(),
            Contribution::SidebarSection(section("b", 5, "Beta section")),
        );
        state.register(
            alpha.clone(),
            Contribution::SidebarSection(section("z", 1, "Alpha z")),
        );
        state.register(
            alpha.clone(),
            Contribution::SidebarSection(section("a", 1, "Alpha a")),
        );
        state.register(
            beta.clone(),
            Contribution::SidebarSection(section("c", 0, "Beta first")),
        );

        let sections = state.sections();
        let ids: Vec<_> = sections
            .iter()
            .map(|(_, section)| section.id.as_str())
            .collect();
        assert_eq!(ids, ["c", "a", "z", "b"]);

        state.register(
            alpha.clone(),
            Contribution::SidebarItem(item("main", "same", "Alpha item")),
        );
        state.register(
            beta.clone(),
            Contribution::SidebarItem(item("main", "same", "Beta item")),
        );
        state.register(
            beta.clone(),
            Contribution::SidebarItem(item("main", "aaa", "Beta first item")),
        );

        let alpha_items = state.items_for(&alpha, "main");
        assert_eq!(alpha_items.len(), 1);
        assert_eq!(alpha_items[0].1.id, "same");
        assert_eq!(alpha_items[0].0, alpha);
        let beta_items = state.items_for(&beta, "main");
        let beta_ids: Vec<_> = beta_items
            .iter()
            .map(|(_, item)| item.id.as_str())
            .collect();
        assert_eq!(beta_ids, ["aaa", "same"]);
        assert_eq!(beta_items[0].0, beta);

        let mut status = StatusItem {
            id: "b".to_owned(),
            align: plugin::contribution::StatusAlign::Left,
            text: "b".to_owned(),
            icon: None,
            tooltip: None,
            command: None,
        };
        state.register(alpha.clone(), Contribution::StatusItem(status.clone()));
        status.id = "a".to_owned();
        state.register(beta.clone(), Contribution::StatusItem(status));
        let items = state.status_items();
        let status_ids: Vec<_> = items.iter().map(|(_, item)| item.id.as_str()).collect();
        assert_eq!(status_ids, ["a", "b"]);
    }

    #[test]
    fn menu_items_filter_by_target_and_predicate() {
        let demo = plugin("demo");
        let mut state = PluginUiState::new();

        state.register(
            demo.clone(),
            Contribution::Menu(menu("always", MenuTarget::Global, None)),
        );
        state.register(
            demo.clone(),
            Contribution::Menu(menu(
                "selected",
                MenuTarget::Global,
                Some(json!({ "selection": true })),
            )),
        );
        state.register(
            demo.clone(),
            Contribution::Menu(menu("tab", MenuTarget::Tab, None)),
        );

        let selected = CommandContext {
            terminal: Some(TerminalContext {
                id: "t1".to_owned(),
                selection: Some("picked".to_owned()),
            }),
            ..CommandContext::default()
        };
        let ids: Vec<_> = state
            .menu_items(MenuTarget::Global, &selected)
            .into_iter()
            .map(|(_, menu)| menu.id)
            .collect();
        assert_eq!(ids, ["always", "selected"]);

        let without_selection = CommandContext::default();
        let ids: Vec<_> = state
            .menu_items(MenuTarget::Global, &without_selection)
            .into_iter()
            .map(|(_, menu)| menu.id)
            .collect();
        assert_eq!(ids, ["always"]);

        assert_eq!(
            state.menu_items(MenuTarget::Tab, &without_selection).len(),
            1
        );
    }

    #[test]
    fn panes_open_close_and_keep_the_state_the_plugin_gave() {
        let demo = plugin("demo");
        let mut state = PluginUiState::new();
        let request = OpenPaneRequest {
            pane_type: "log".to_owned(),
            title: "Build log".to_owned(),
            state: json!({ "follow": true }),
            ..OpenPaneRequest::default()
        };

        let first = state.open_pane(demo.clone(), request.clone());
        let second = state.open_pane(demo.clone(), request.clone());
        assert_eq!(first, "demo.log.1");
        assert_eq!(second, "demo.log.2");

        // The state the plugin sent is the pane's: it is what the pane is keyed by.
        state.register(
            demo.clone(),
            Contribution::PaneType(plugin::contribution::PaneType {
                id: "log".to_owned(),
                title: "Build log".to_owned(),
                icon: None,
                singleton: true,
                add_command: None,
            }),
        );
        assert_eq!(state.singleton_pane(&demo, &request), Some(first.clone()));
        // Another state is another pane.
        let other = OpenPaneRequest {
            state: json!({ "follow": false }),
            ..request.clone()
        };
        assert_eq!(state.singleton_pane(&demo, &other), None);

        let closed = state.close_pane(&demo, &first).expect("closed pane");
        assert_eq!(closed.id, first);
        assert_eq!(closed.title, "Build log");
        assert_eq!(closed.state, json!({ "follow": true }));
        // The closed pane is gone.
        assert!(state.close_pane(&demo, &first).is_none());

        // Another plugin cannot close a pane it does not own.
        let intruder = plugin("intruder");
        assert!(state.close_pane(&intruder, &second).is_none());
        assert!(state.close_pane(&demo, &second).is_some());
    }

    #[test]
    fn sidebar_panes_are_the_panes_the_sidebar_draws() {
        let demo = plugin("demo");
        let mut state = PluginUiState::new();
        let sidebar = OpenPaneRequest {
            pane_type: "listeners".to_owned(),
            title: "Listeners".to_owned(),
            location: plugin_host::SIDEBAR_PANE_LOCATION.to_owned(),
            ..OpenPaneRequest::default()
        };
        let content = OpenPaneRequest {
            pane_type: "payloads".to_owned(),
            title: "Payloads".to_owned(),
            ..OpenPaneRequest::default()
        };

        state.open_pane(demo.clone(), sidebar);
        state.open_pane(demo.clone(), content);

        let panes = state.sidebar_panes();
        assert_eq!(panes.len(), 1);
        assert_eq!(panes[0].0, demo);
        assert_eq!(panes[0].1.title, "Listeners");
    }

    #[test]
    fn a_singleton_pane_type_reuses_its_open_pane() {
        let demo = plugin("demo");
        let mut state = PluginUiState::new();
        state.register(
            demo.clone(),
            Contribution::PaneType(plugin::contribution::PaneType {
                id: "listeners".to_owned(),
                title: "Listeners".to_owned(),
                icon: None,
                singleton: true,
                add_command: None,
            }),
        );
        let request = OpenPaneRequest {
            pane_type: "listeners".to_owned(),
            title: "Listeners".to_owned(),
            ..OpenPaneRequest::default()
        };
        let open = state.open_pane(demo.clone(), request.clone());

        assert_eq!(state.singleton_pane(&demo, &request), Some(open));
        // A pane type that is not a singleton opens again.
        let other = OpenPaneRequest {
            pane_type: "payloads".to_owned(),
            ..request.clone()
        };
        assert_eq!(state.singleton_pane(&demo, &other), None);
    }
}
