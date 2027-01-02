//! Menu entry helpers: shared sentinels, command ID and category helpers, row rendering, and
//! the floating menu overlay.

use super::super::*;

/// The action id of the host dropdown's "no hosts" row: not a host index, so picking it
/// does nothing.
pub(in crate::workspace) const NO_HOSTS: usize = usize::MAX;
/// The action id of the host dropdown's "Manage remotes…" row, which opens settings.
/// Host rows carry their index into [`Workspace::remotes`], so the sentinel sits above
/// every index.
pub(in crate::workspace) const CONFIGURE: usize = usize::MAX - 1;
/// The action id of the "Show hidden (N)" toggle.
pub(in crate::workspace) const SHOW_HIDDEN: usize = usize::MAX - 2;
/// The action id of the "Add remote…" row.
pub(in crate::workspace) const ADD_REMOTE: usize = usize::MAX - 3;

impl Workspace {
    pub(in crate::workspace) fn menu_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.overlays.menu.as_ref()?;
        let workspace = cx.entity();
        let items: Vec<MenuItem> = menu
            .items
            .iter()
            .enumerate()
            .map(|(index, entry)| entry.menu_item(index))
            .collect();
        let on_pick: PickCallback = Rc::new(move |index, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let open = workspace
                    .overlays
                    .menu
                    .as_ref()
                    .is_some_and(|menu| menu.items.get(index).is_some());
                if open {
                    workspace.run_menu(index, window, cx);
                }
            });
        });
        Some(context_menu::context_menu_with_highlight(
            menu.position,
            items,
            menu.highlight,
            on_pick,
        ))
    }
}

impl MenuEntry {
    /// The row this entry draws at `index` in a floating menu.
    fn menu_item(&self, index: usize) -> MenuItem {
        MenuItem {
            label: self.label.clone(),
            icon: self.icon,
            action: index,
            separator_before: self.separator_before,
            shortcut: self.shortcut(),
        }
    }

    /// The key hint the row shows: the shortcut its command runs, when the window
    /// binds one. A plugin's row has no shortcut of its own.
    fn shortcut(&self) -> Option<SharedString> {
        if self.plugin.is_some() {
            return None;
        }
        crate::shortcuts::for_command(&self.command).map(|keys| crate::shortcuts::label(&keys))
    }
}

/// Draw a floating context menu at `position`. `on_pick` receives the row's action index; the
/// remotes dropdown uses [`NO_HOSTS`] and [`CONFIGURE`] for its two non-host rows.
pub(in crate::workspace) fn floating_menu(
    position: Point<Pixels>,
    items: Vec<MenuItem>,
    on_pick: PickCallback,
) -> AnyElement {
    context_menu::context_menu(position, items, on_pick)
}

/// The command ID for a core command whose ID is a literal.
pub(in crate::workspace) fn core_id(id: &'static str) -> CommandId {
    CommandId::new(id).expect("static command id")
}

/// The palette category a core command is listed under.
///
/// The core IDs are `core.<group>.<name>`, and the group names the category, so the
/// taxonomy lives in one place instead of at every registration.
pub(in crate::workspace) fn core_category(id: &str) -> &'static str {
    match id.split('.').nth(1) {
        Some("pane") => "Pane",
        Some("tab") => "Tab",
        Some("space") => "Space",
        Some("files") => "Files",
        Some("project") => "Project",
        Some("terminal") => "Terminal",
        Some("note") => "Note",
        Some("app") => "App",
        _ => "Commands",
    }
}
