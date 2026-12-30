//! Menu command invocation, target selection, and invocation argument helpers.

use super::super::*;

impl Workspace {
    /// The index a menu entry's arguments carry, when it has one.
    fn menu_index(invocation: &crate::commands::CommandInvocation) -> Option<usize> {
        Self::menu_arg(invocation, "index")
    }

    /// An integer argument a menu entry carries.
    pub(super) fn menu_arg(
        invocation: &crate::commands::CommandInvocation,
        key: &str,
    ) -> Option<usize> {
        invocation
            .args
            .get(key)
            .and_then(|value| value.as_u64())
            .map(|value| value as usize)
    }

    /// The space a menu entry targets: its index, or the active space.
    pub(super) fn menu_space_index(
        &self,
        invocation: &crate::commands::CommandInvocation,
    ) -> Option<usize> {
        Self::menu_index(invocation).or(self.spaces.active)
    }

    /// The quickshell a command acts on: the one the menu was opened on, or
    /// the active space's own — the palette runs the command without a menu.
    pub(super) fn quickshell_target(
        &self,
        cx: &App,
    ) -> Option<(usize, quickshell::QuickshellTarget, BlockId)> {
        if let Some(target) = self.overlays.menu_quickshell.clone() {
            return Some(target);
        }
        let space = self.spaces.active?;
        let entry = self.space(space, cx)?;
        let editor = self.document(space, cx)?.state.clone();
        // The note's first quickshell that still has a shell of its own.
        let live: std::collections::HashSet<BlockId> =
            entry.quickshells.shells.keys().copied().collect();
        let block = editor
            .read(cx)
            .quickshell_blocks()
            .into_iter()
            .find(|block| live.contains(block))?;
        Some((space, quickshell::QuickshellTarget::Master, block))
    }

    /// The tab a menu entry targets: its index, or the active tab.
    pub(super) fn menu_tab_index(
        &self,
        invocation: &crate::commands::CommandInvocation,
        cx: &App,
    ) -> Option<usize> {
        Self::menu_index(invocation).or_else(|| {
            self.spaces
                .active
                .map(|space| self.active_tab_of(space, cx))
        })
    }

    pub(in crate::workspace) fn run_menu(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self
            .overlays
            .menu
            .as_ref()
            .and_then(|menu| menu.items.get(index))
            .cloned()
        else {
            return;
        };
        self.overlays.menu_terminal = self
            .overlays
            .menu
            .as_ref()
            .and_then(|menu| menu.terminal.clone());
        self.overlays.menu = None;
        match entry.plugin.clone() {
            Some(plugin) => {
                self.dispatch_plugin_command(plugin, entry.command, entry.args, window, cx);
            }
            None => {
                let context = self.plugin_command_context(self.overlays.menu_terminal.as_ref(), cx);
                let invocation = crate::commands::CommandInvocation {
                    args: entry.args,
                    context,
                };
                // The handler receives the whole workspace, so the call borrows a
                // clone of the registry instead of the workspace's own. The
                // workspace keeps its copy, so a handler that panics leaves the
                // commands in place.
                let registry = self.core_commands.clone();
                let result = registry.invoke(&entry.command, invocation, self, window, cx);
                if let Err(error) = result {
                    tracing::warn!(%error, "core command failed");
                }
            }
        }
        self.overlays.menu_terminal = None;
        self.overlays.menu_quickshell = None;
        cx.notify();
    }
}

/// The path argument a file tree command carries.
pub(super) fn tree_arg(path: &Path) -> serde_json::Value {
    serde_json::json!({ "path": path.to_string_lossy() })
}

/// The path a file tree command was given.
pub(super) fn tree_path(invocation: &crate::commands::CommandInvocation) -> Option<PathBuf> {
    invocation
        .args
        .get("path")
        .and_then(serde_json::Value::as_str)
        .map(PathBuf::from)
}

/// The project root a project command was given.
pub(super) fn project_path(invocation: &crate::commands::CommandInvocation) -> Option<PathBuf> {
    tree_path(invocation)
}

/// The project roots a project command was given: a batch selection or one path.
pub(super) fn project_paths(invocation: &crate::commands::CommandInvocation) -> Vec<PathBuf> {
    if let Some(paths) = invocation
        .args
        .get("paths")
        .and_then(serde_json::Value::as_array)
    {
        let paths: Vec<PathBuf> = paths
            .iter()
            .filter_map(serde_json::Value::as_str)
            .map(PathBuf::from)
            .collect();
        if !paths.is_empty() {
            return paths;
        }
    }
    project_path(invocation).into_iter().collect()
}
