//! Deterministic store for plugin contributions.
//!
//! Contributions are keyed by `(plugin, kind, id)` so a plugin can replace one of its own
//! items without affecting another plugin. Iteration is stable: plugin id, then contribution
//! kind, then the kind's ordering field (menu group/order, sidebar order, status slot) and
//! finally the id.

use std::{cmp::Ordering, collections::BTreeMap};

use plugin::{
    CommandContribution, Contribution, ContributionError, MenuContribution, MenuTarget, PaneType,
    PluginId, SettingsPage, SidebarItem, SidebarSection, StatusAlign, StatusItem,
};

/// The contribution variants, in stable display/iteration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ContributionKind {
    Command,
    Menu,
    SidebarSection,
    SidebarItem,
    StatusItem,
    PaneType,
    SettingsPage,
}

impl ContributionKind {
    /// The kind of a contribution.
    pub fn of(contribution: &Contribution) -> Self {
        match contribution {
            Contribution::Command(_) => Self::Command,
            Contribution::Menu(_) => Self::Menu,
            Contribution::SidebarSection(_) => Self::SidebarSection,
            Contribution::SidebarItem(_) => Self::SidebarItem,
            Contribution::StatusItem(_) => Self::StatusItem,
            Contribution::PaneType(_) => Self::PaneType,
            Contribution::SettingsPage(_) => Self::SettingsPage,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::Menu => "menu",
            Self::SidebarSection => "sidebar_section",
            Self::SidebarItem => "sidebar_item",
            Self::StatusItem => "status_item",
            Self::PaneType => "pane_type",
            Self::SettingsPage => "settings_page",
        }
    }
}

impl std::fmt::Display for ContributionKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The stable identity of one contribution.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    plugin: PluginId,
    kind: ContributionKind,
    id: String,
}

/// All contributions registered by all plugin processes.
#[derive(Default)]
pub struct ContributionRegistry {
    entries: BTreeMap<Key, Contribution>,
}

impl ContributionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert or replace a contribution after validating it for `plugin`.
    ///
    /// Validation enforces ID rules and the `<plugin-id>.*` command namespace. The previous
    /// value is returned when the same `(plugin, kind, id)` already existed.
    pub fn insert(
        &mut self,
        plugin: &PluginId,
        contribution: Contribution,
    ) -> Result<Option<Contribution>, ContributionError> {
        contribution.validate(plugin)?;
        let kind = ContributionKind::of(&contribution);
        let id = contribution_id(&contribution).to_owned();
        Ok(self.entries.insert(
            Key {
                plugin: plugin.clone(),
                kind,
                id,
            },
            contribution,
        ))
    }

    /// Remove one contribution by identity.
    pub fn remove(
        &mut self,
        plugin: &PluginId,
        kind: ContributionKind,
        id: &str,
    ) -> Option<Contribution> {
        self.entries.remove(&Key {
            plugin: plugin.clone(),
            kind,
            id: id.to_owned(),
        })
    }

    /// Remove every contribution from one plugin. Used on stop and crash.
    pub fn remove_plugin(&mut self, plugin: &PluginId) -> usize {
        let before = self.entries.len();
        self.entries.retain(|key, _| &key.plugin != plugin);
        before - self.entries.len()
    }

    /// Look up one contribution by identity.
    pub fn lookup(
        &self,
        plugin: &PluginId,
        kind: ContributionKind,
        id: &str,
    ) -> Option<&Contribution> {
        self.entries.get(&Key {
            plugin: plugin.clone(),
            kind,
            id: id.to_owned(),
        })
    }

    /// Every contribution, ordered by plugin, kind, and kind-specific order/id.
    pub fn entries(&self) -> Vec<(PluginId, Contribution)> {
        let mut entries: Vec<(PluginId, Contribution)> = self
            .entries
            .iter()
            .map(|(key, contribution)| (key.plugin.clone(), contribution.clone()))
            .collect();
        entries.sort_by(|(plugin_a, contribution_a), (plugin_b, contribution_b)| {
            compare(plugin_a, contribution_a, plugin_b, contribution_b)
        });
        entries
    }

    /// Contributions of one plugin, in stable order.
    pub fn contributions_for(&self, plugin: &PluginId) -> Vec<Contribution> {
        self.entries()
            .into_iter()
            .filter(|(owner, _)| owner == plugin)
            .map(|(_, contribution)| contribution)
            .collect()
    }

    /// Commands from every plugin, ordered by plugin and command id.
    pub fn commands(&self) -> Vec<(PluginId, CommandContribution)> {
        self.entries()
            .into_iter()
            .filter_map(|(plugin, contribution)| match contribution {
                Contribution::Command(command) => Some((plugin, command)),
                _ => None,
            })
            .collect()
    }

    /// Menu contributions for one target, merged by group then order, with stable tie-breaks.
    pub fn menus_for_target(&self, target: MenuTarget) -> Vec<(PluginId, MenuContribution)> {
        let mut menus: Vec<(PluginId, MenuContribution)> = self
            .entries
            .iter()
            .filter_map(|(key, contribution)| match contribution {
                Contribution::Menu(menu) if menu.target == target => {
                    Some((key.plugin.clone(), menu.clone()))
                }
                _ => None,
            })
            .collect();
        menus.sort_by(|(plugin_a, menu_a), (plugin_b, menu_b)| {
            menu_a
                .group
                .cmp(&menu_b.group)
                .then(menu_a.order.cmp(&menu_b.order))
                .then(menu_a.id.cmp(&menu_b.id))
                .then(plugin_a.cmp(plugin_b))
        });
        menus
    }

    /// Sidebar sections merged by order, then id.
    pub fn sidebar_sections(&self) -> Vec<(PluginId, SidebarSection)> {
        let mut sections: Vec<(PluginId, SidebarSection)> = self
            .entries
            .iter()
            .filter_map(|(key, contribution)| match contribution {
                Contribution::SidebarSection(section) => {
                    Some((key.plugin.clone(), section.clone()))
                }
                _ => None,
            })
            .collect();
        sections.sort_by(|(plugin_a, section_a), (plugin_b, section_b)| {
            section_a
                .order
                .cmp(&section_b.order)
                .then(section_a.id.cmp(&section_b.id))
                .then(plugin_a.cmp(plugin_b))
        });
        sections
    }

    /// Sidebar items merged by section then id.
    pub fn sidebar_items(&self) -> Vec<(PluginId, SidebarItem)> {
        let mut items: Vec<(PluginId, SidebarItem)> = self
            .entries
            .iter()
            .filter_map(|(key, contribution)| match contribution {
                Contribution::SidebarItem(item) => Some((key.plugin.clone(), item.clone())),
                _ => None,
            })
            .collect();
        items.sort_by(|(plugin_a, item_a), (plugin_b, item_b)| {
            item_a
                .section
                .cmp(&item_b.section)
                .then(item_a.id.cmp(&item_b.id))
                .then(plugin_a.cmp(plugin_b))
        });
        items
    }

    /// Items inside one section, in stable order.
    pub fn sidebar_items_in(&self, section: &str) -> Vec<(PluginId, SidebarItem)> {
        self.sidebar_items()
            .into_iter()
            .filter(|(_, item)| item.section == section)
            .collect()
    }

    /// Status items merged left-to-right, then id.
    pub fn status_items(&self) -> Vec<(PluginId, StatusItem)> {
        let mut items: Vec<(PluginId, StatusItem)> = self
            .entries
            .iter()
            .filter_map(|(key, contribution)| match contribution {
                Contribution::StatusItem(item) => Some((key.plugin.clone(), item.clone())),
                _ => None,
            })
            .collect();
        items.sort_by(|(plugin_a, item_a), (plugin_b, item_b)| {
            status_rank(item_a.align)
                .cmp(&status_rank(item_b.align))
                .then(item_a.id.cmp(&item_b.id))
                .then(plugin_a.cmp(plugin_b))
        });
        items
    }

    /// Pane types merged by id, then plugin.
    pub fn pane_types(&self) -> Vec<(PluginId, PaneType)> {
        let mut types: Vec<(PluginId, PaneType)> = self
            .entries
            .iter()
            .filter_map(|(key, contribution)| match contribution {
                Contribution::PaneType(pane_type) => Some((key.plugin.clone(), pane_type.clone())),
                _ => None,
            })
            .collect();
        types.sort_by(|(plugin_a, pane_a), (plugin_b, pane_b)| {
            pane_a.id.cmp(&pane_b.id).then(plugin_a.cmp(plugin_b))
        });
        types
    }

    /// Settings pages merged by id, then plugin.
    pub fn settings_pages(&self) -> Vec<(PluginId, SettingsPage)> {
        let mut pages: Vec<(PluginId, SettingsPage)> = self
            .entries
            .iter()
            .filter_map(|(key, contribution)| match contribution {
                Contribution::SettingsPage(page) => Some((key.plugin.clone(), page.clone())),
                _ => None,
            })
            .collect();
        pages.sort_by(|(plugin_a, page_a), (plugin_b, page_b)| {
            page_a.id.cmp(&page_b.id).then(plugin_a.cmp(plugin_b))
        });
        pages
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

fn contribution_id(contribution: &Contribution) -> &str {
    match contribution {
        Contribution::Command(command) => command.id.as_str(),
        Contribution::Menu(menu) => &menu.id,
        Contribution::SidebarSection(section) => &section.id,
        Contribution::SidebarItem(item) => &item.id,
        Contribution::StatusItem(item) => &item.id,
        Contribution::PaneType(pane_type) => &pane_type.id,
        Contribution::SettingsPage(page) => &page.id,
    }
}

fn kind_rank(kind: ContributionKind) -> u8 {
    match kind {
        ContributionKind::Command => 0,
        ContributionKind::Menu => 1,
        ContributionKind::SidebarSection => 2,
        ContributionKind::SidebarItem => 3,
        ContributionKind::StatusItem => 4,
        ContributionKind::PaneType => 5,
        ContributionKind::SettingsPage => 6,
    }
}

fn status_rank(align: StatusAlign) -> u8 {
    match align {
        StatusAlign::Left => 0,
        StatusAlign::Right => 1,
    }
}

fn compare(
    plugin_a: &PluginId,
    contribution_a: &Contribution,
    plugin_b: &PluginId,
    contribution_b: &Contribution,
) -> Ordering {
    plugin_a
        .cmp(plugin_b)
        .then_with(|| {
            kind_rank(ContributionKind::of(contribution_a))
                .cmp(&kind_rank(ContributionKind::of(contribution_b)))
        })
        .then_with(|| compare_same_kind(contribution_a, contribution_b))
}

fn compare_same_kind(a: &Contribution, b: &Contribution) -> Ordering {
    match (a, b) {
        (Contribution::Menu(a), Contribution::Menu(b)) => a
            .group
            .cmp(&b.group)
            .then_with(|| a.order.cmp(&b.order))
            .then_with(|| a.id.cmp(&b.id)),
        (Contribution::SidebarSection(a), Contribution::SidebarSection(b)) => {
            a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id))
        }
        (Contribution::SidebarItem(a), Contribution::SidebarItem(b)) => {
            a.section.cmp(&b.section).then_with(|| a.id.cmp(&b.id))
        }
        (Contribution::StatusItem(a), Contribution::StatusItem(b)) => status_rank(a.align)
            .cmp(&status_rank(b.align))
            .then_with(|| a.id.cmp(&b.id)),
        _ => contribution_id(a).cmp(contribution_id(b)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plugin::{CommandId, ContributionError, Predicate};

    fn plugin(id: &str) -> PluginId {
        PluginId::new(id).expect("plugin id")
    }

    fn command(_plugin_id: &str, id: &str, title: &str) -> Contribution {
        Contribution::Command(CommandContribution {
            id: CommandId::new(id).expect("command id"),
            title: title.to_owned(),
            description: None,
            category: None,
            icon: None,
            default_keys: Vec::new(),
        })
    }

    fn menu(
        plugin_id: &str,
        id: &str,
        target: MenuTarget,
        group: &str,
        order: i32,
    ) -> Contribution {
        Contribution::Menu(MenuContribution {
            id: id.to_owned(),
            target,
            command: CommandId::new(format!("{plugin_id}.run")).expect("command id"),
            label: None,
            icon: None,
            group: group.to_owned(),
            order,
            when: None::<Predicate>,
        })
    }

    fn section(id: &str, order: i32) -> Contribution {
        Contribution::SidebarSection(SidebarSection {
            id: id.to_owned(),
            title: id.to_owned(),
            icon: None,
            order,
            collapsible: false,
        })
    }

    #[test]
    fn replacement_keeps_one_entry() {
        let plugin = plugin("dev.test.one");
        let mut registry = ContributionRegistry::new();
        registry
            .insert(
                &plugin,
                command("dev.test.one", "dev.test.one.run", "First"),
            )
            .expect("insert");
        let replaced = registry
            .insert(
                &plugin,
                command("dev.test.one", "dev.test.one.run", "Second"),
            )
            .expect("replace")
            .expect("previous value");
        assert!(matches!(
            replaced,
            Contribution::Command(CommandContribution { ref title, .. }) if title == "First"
        ));
        assert_eq!(registry.len(), 1);
        let Contribution::Command(command) = registry
            .lookup(&plugin, ContributionKind::Command, "dev.test.one.run")
            .expect("lookup")
        else {
            panic!("command");
        };
        assert_eq!(command.title, "Second");
    }

    #[test]
    fn removal_is_per_plugin() {
        let one = plugin("dev.test.one");
        let two = plugin("dev.test.two");
        let mut registry = ContributionRegistry::new();
        registry
            .insert(&one, command("dev.test.one", "dev.test.one.run", "Run"))
            .expect("insert one");
        registry
            .insert(
                &one,
                menu(
                    "dev.test.one",
                    "dev.test.one.menu",
                    MenuTarget::Global,
                    "plugin",
                    0,
                ),
            )
            .expect("insert menu");
        registry
            .insert(&two, command("dev.test.two", "dev.test.two.run", "Run"))
            .expect("insert two");
        assert_eq!(registry.remove_plugin(&one), 2);
        assert_eq!(registry.len(), 1);
        assert!(
            registry
                .lookup(&one, ContributionKind::Command, "dev.test.one.run")
                .is_none()
        );
        assert!(
            registry
                .lookup(&two, ContributionKind::Command, "dev.test.two.run")
                .is_some()
        );
    }

    #[test]
    fn rejects_commands_outside_the_plugin_namespace() {
        let plugin = plugin("dev.test.one");
        let mut registry = ContributionRegistry::new();
        let error = registry
            .insert(&plugin, command("dev.test.one", "core.close", "Close"))
            .expect_err("namespace");
        assert!(matches!(
            error,
            ContributionError::CommandOutsideNamespace { .. }
        ));
        assert!(registry.is_empty());
    }

    #[test]
    fn iteration_is_deterministic() {
        let one = plugin("dev.test.one");
        let two = plugin("dev.test.two");
        let mut registry = ContributionRegistry::new();
        registry
            .insert(&two, section("section-b", 20))
            .expect("section b");
        registry
            .insert(&one, section("section-z", 10))
            .expect("section z");
        registry
            .insert(&one, section("section-a", 30))
            .expect("section a");
        let ordered: Vec<String> = registry
            .entries()
            .into_iter()
            .map(|(_, contribution)| match contribution {
                Contribution::SidebarSection(section) => section.id,
                _ => panic!("section"),
            })
            .collect();
        assert_eq!(ordered, vec!["section-z", "section-a", "section-b"]);

        registry
            .insert(
                &two,
                menu(
                    "dev.test.two",
                    "dev.test.two.run",
                    MenuTarget::Global,
                    "plugin",
                    5,
                ),
            )
            .expect("menu two");
        registry
            .insert(
                &one,
                menu(
                    "dev.test.one",
                    "dev.test.one.run",
                    MenuTarget::Global,
                    "plugin",
                    1,
                ),
            )
            .expect("menu one");
        registry
            .insert(
                &one,
                menu(
                    "dev.test.one",
                    "dev.test.one.edit",
                    MenuTarget::Global,
                    "edit",
                    0,
                ),
            )
            .expect("menu edit");
        let menus: Vec<String> = registry
            .menus_for_target(MenuTarget::Global)
            .into_iter()
            .map(|(_, menu)| menu.id)
            .collect();
        assert_eq!(
            menus,
            vec!["dev.test.one.edit", "dev.test.one.run", "dev.test.two.run"]
        );

        let sections: Vec<String> = registry
            .sidebar_sections()
            .into_iter()
            .map(|(_, section)| section.id)
            .collect();
        assert_eq!(sections, vec!["section-z", "section-b", "section-a"]);
    }
}
