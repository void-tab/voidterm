//! Confirming the palette's highlighted row.

use gpui_kit::component::IndexPath;

use super::*;
use crate::commands::CommandInvocation;

impl Workspace {
    /// Run the palette's highlighted row.
    pub(in crate::workspace) fn palette_confirm(
        &mut self,
        index: IndexPath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(palette) = self.overlays.palette.as_ref() else {
            return;
        };
        let Some(row) = palette
            .sections
            .get(index.section)
            .and_then(|section| section.rows.get(index.row))
        else {
            return;
        };
        let row = row.clone();
        let terminal = palette.terminal.clone();
        // The focus goes back before the command runs: a command that moves the focus
        // somewhere else keeps it.
        self.close_palette(window, cx);
        match row.target {
            PaletteTarget::ApplyLayout(name) => {
                self.apply_layout_named(&name, window, cx);
            }
            PaletteTarget::Command { id, args, registry } => {
                self.overlays.menu_terminal = terminal.clone();
                let context = self.plugin_command_context(terminal.as_ref(), cx);
                let invocation = CommandInvocation { args, context };
                let result = match registry {
                    Registry::Core => {
                        // The handler receives the whole workspace, so the call borrows a
                        // clone of the registry instead of the workspace's own. The
                        // workspace keeps its copy, so a handler that panics leaves the
                        // commands in place.
                        let registry = self.core_commands.clone();
                        registry.invoke(&id, invocation, self, window, cx)
                    }
                    Registry::Extension => {
                        let registry = self.plugins.commands.clone();
                        registry.invoke(&id, invocation, self, window, cx)
                    }
                };
                self.overlays.menu_terminal = None;
                if let Err(error) = result {
                    tracing::warn!(%error, "palette command failed");
                }
            }
            PaletteTarget::OpenFile(path) => {
                self.open_code_file(path, window, cx);
            }
            PaletteTarget::ActivateSpace(index) => {
                self.activate(index, window, cx);
            }
            PaletteTarget::RunCommand(command) => {
                let target = terminal
                    .clone()
                    .or_else(|| self.focused_terminal(window, cx));
                if let Some(terminal) = target {
                    terminal.update(cx, |terminal, cx| terminal.run_command(&command, cx));
                }
            }
        }
        cx.notify();
    }
}
