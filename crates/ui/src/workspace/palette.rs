//! The command palette: a search field over the commands the window can run.
//!
//! The palette is a surface over the command registry: it draws the registry's rows and
//! runs them through the registry's own dispatch. A command behaves the same here as it
//! does in a context menu, and a command an extension contributed is no different from a
//! core one.
//!
//! The module holds the palette's model and constants. Opening and closing the palette,
//! building its rows, confirming a row, and drawing it live in the child modules.

mod accept;
mod helpers;
mod lifecycle;
mod render;
mod sections;

#[cfg(test)]
mod tests;

use gpui_kit::component::command::CommandState;

use self::helpers::*;
use super::*;

/// The palette's width.
const PALETTE_WIDTH: f32 = 600.0;
/// The palette's maximum height.
const PALETTE_MAX_HEIGHT: f32 = 360.0;
/// How far below the window's top edge the palette sits.
const PALETTE_TOP: f32 = 72.0;

/// The core categories, in the order the palette draws them.
const CORE_CATEGORIES: &[&str] = &[
    "Pane",
    "Tab",
    "Space",
    "Project",
    "Terminal",
    "Reference",
    "Note",
    "App",
];

/// The category an extension command lands in when it declares none.
const EXTENSION_CATEGORY: &str = "Extensions";

/// How many files the palette reads from the files root.
const PALETTE_FILES: usize = 600;

/// How deep the palette's file walk goes.
const PALETTE_FILE_DEPTH: usize = 6;

/// How many recent commands the palette lists.
const PALETTE_RECENT_COMMANDS: usize = 12;

/// Which registry a row's command lives in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Registry {
    /// The window's own commands.
    Core,
    /// A command an extension contributed.
    Extension,
}

/// What confirming a palette row does.
#[derive(Clone)]
enum PaletteTarget {
    /// Invoke a registered command.
    Command {
        id: CommandId,
        args: serde_json::Value,
        registry: Registry,
    },
    /// Open a file in a code tab.
    OpenFile(PathBuf),
    /// Switch to a space.
    ActivateSpace(usize),
    /// Run a command line in the palette's terminal.
    RunCommand(String),
    /// Apply a named workspace layout.
    ApplyLayout(String),
}

/// One row in the palette.
#[derive(Clone)]
pub(super) struct PaletteRow {
    /// The stable ID the row is known by (commands keep their own; context rows get a synthetic one).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) id: CommandId,
    /// What the row does when confirmed.
    target: PaletteTarget,
    /// The title the row draws.
    pub(super) title: SharedString,
    /// The icon the row draws.
    icon: Option<IconName>,
    /// The chord that runs the command, when the window binds one.
    hint: Option<SharedString>,
    /// The terms a query matches besides the title.
    keywords: Vec<SharedString>,
}

/// One group of rows: a heading and the rows under it.
pub(super) struct PaletteSection {
    /// The heading the group draws.
    pub(super) heading: SharedString,
    /// The rows in the group.
    pub(super) rows: Vec<PaletteRow>,
}

/// The open command palette.
pub(super) struct Palette {
    /// The widget's state: the query, the highlighted row, and the list.
    state: Entity<CommandState>,
    /// The groups, in the order the widget's model lists them.
    pub(super) sections: Vec<PaletteSection>,
    /// The terminal that had focus when the palette opened.
    terminal: Option<Entity<TerminalView>>,
    /// The focus the palette gives back when it closes.
    restore: Option<FocusHandle>,
}
