//! The secondary panel beside the sidebar: projects with Terminal mode as the last row.
//!
//! The panel is an attached pill on the window's left edge, painted in the terminal's
//! background color. It sits below the branding header, so the header stays at the window's
//! edge while the sidebar body slides right. Projects stay in one stable order and the open
//! project is highlighted in place; switching among them never shuffles the rows. The
//! Projects list is capped at ten rows including Terminal mode, and the collapsed "All
//! projects" group lists the remaining known projects. Section labels and rows share the
//! sidebar's alignment and sizes.
//!
//! The panel's shared data lives here; project ordering in [`filters`], open/close state in
//! [`lifecycle`], keyboard movement and acceptance in [`keys`], and the row and panel
//! builders in [`render`].

use super::*;
use crate::sidebar::WindowAction;

mod filters;
mod keys;
mod lifecycle;
mod render;

/// One project row in the panel.
pub(super) struct SwitcherProject {
    pub path: PathBuf,
    pub name: String,
    pub swatch: u32,
    /// Whether this project lives on a remote host, drawn with a host icon rather
    /// than a folder.
    pub remote: bool,
}

/// The row the switcher's keyboard focus is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SwitcherTarget {
    Terminal,
    Project(PathBuf),
    AllToggle,
    ArchivedToggle,
}

/// What the panel draws.
pub(super) struct SwitcherProps {
    /// Whether the window is in terminal mode.
    pub terminal_active: bool,
    /// The known/recent projects, in a stable order. The open project stays in its place and
    /// is highlighted; switching between projects does not reorder the rows.
    pub projects: Vec<SwitcherProject>,
    /// The open project, when the window has one.
    pub active: Option<PathBuf>,
    /// Every other known project, shown when the All projects group is unfolded.
    pub all: Vec<SwitcherProject>,
    /// Whether the All projects group is unfolded. Collapsed by default.
    pub all_expanded: bool,
    /// Archived projects, in the same stable order.
    pub archived: Vec<SwitcherProject>,
    /// Whether the Archived group is unfolded. Collapsed by default.
    pub archived_expanded: bool,
    /// The project roots selected for batch actions.
    pub selected: std::collections::HashSet<PathBuf>,
    /// The row that wears the keyboard-focus ring.
    pub cursor: Option<SwitcherTarget>,
}

/// The callbacks the switcher panel rows and chrome dispatch to.
pub(super) struct SwitcherActions {
    pub(super) on_terminal: WindowAction,
    pub(super) on_select: ProjectSelect,
    pub(super) on_project_menu: ProjectContext,
    pub(super) on_new_project: WindowAction,
    pub(super) on_toggle_all: WindowAction,
    pub(super) on_toggle_archived: WindowAction,
}

/// Select or open a project row: the path, whether Shift extends the selection,
/// and whether Ctrl/Cmd toggles the row.
pub(super) type ProjectSelect = Rc<dyn Fn(PathBuf, bool, bool, &mut Window, &mut App)>;

/// Open the context menu for a project row.
pub(super) type ProjectContext = Rc<dyn Fn(PathBuf, Point<Pixels>, &mut Window, &mut App)>;
