//! The sidebar: project header, Spaces, Remotes.
//!
//! The expanded sidebar and folded rail are assembled in `render` and `rail`; `chrome`
//! draws the brand mark, header, and settings footer, `spaces` and `remotes` draw the
//! space rows, `files` the file tree, `plugins` the plugin sections and panes, and
//! `menus` the shared section shells and add controls. This root holds the sidebar's
//! data model, callbacks, and action structs and reexports its crate-visible API.

mod chrome;
mod files;
mod menus;
mod plugins;
mod rail;
mod remotes;
mod render;
mod spaces;

use std::rc::Rc;

use gpui_kit::{AnyElement, App, Pixels, Point, ScrollHandle, Window};

use crate::drag::{DragHoverAction, DropSlot};
use crate::theme;

pub(crate) use chrome::{PROJECT_FONT, PROJECT_FONT_SEMIBOLD, logo_size_for_inset, moving_header};
#[cfg(test)]
pub(crate) use files::FileChange;
pub(crate) use files::{
    FileTreeAction, FileTreeDrop, FileTreeFilterClose, FileTreeFilterToggle, FileTreeFold,
    FileTreeHover, FileTreeMenu, FileTreeProps, FileTreeRow, FileTreeRowMenu,
};
pub(crate) use plugins::{
    PluginCommand, PluginSection, SidebarPane, SidebarPaneAdd, SidebarPaneClose,
};
pub(crate) use rail::rail;
pub(crate) use remotes::{RemoteSpaceSelect, RemotesMenu};
pub(crate) use render::sidebar;
pub(crate) use spaces::{
    NewSpaceAction, NewSpaceKind, PaneSpaceDrop, PaneSpaceHover, SpaceContext, SpaceFocus,
    SpaceMark, SpaceMove, SpaceRow, SpaceSelect, TabSpaceDrop,
};

/// The mark's box, in logical pixels.
pub(crate) const LOGO_SIZE: f32 = 24.0;

/// The expanded header's horizontal inset.
const HEADER_INSET_X: f32 = 12.0;
/// The expanded header's top inset: the branding sits slightly high in the tab-strip band,
/// still at or above the folded rail's mark so opening the sidebar always glides upward.
const HEADER_INSET_TOP: f32 = 6.0;
/// The expanded header's bottom inset: together with the top inset and row height this keeps
/// the branding row clear of the switcher pill, which starts at the tab strip's bottom edge,
/// and leaves a visible gap between them.
const HEADER_INSET_BOTTOM: f32 = 4.0;
/// The expanded header's project button height.
const HEADER_ROW_HEIGHT: f32 = 24.0;
/// The folded rail's horizontal inset.
const RAIL_INSET_X: f32 = 8.0;

/// The mark's top-left corner in the folded rail, in the sidebar's coordinates.
pub(crate) const LOGO_RAIL_ORIGIN: (f32, f32) = (
    RAIL_INSET_X + (theme::ROW_HEIGHT - LOGO_SIZE) / 2.0,
    (theme::TAB_STRIP_HEIGHT - theme::ROW_HEIGHT) / 2.0 + (theme::ROW_HEIGHT - LOGO_SIZE) / 2.0,
);
/// The mark's top-left corner in the expanded header, in the sidebar's coordinates.
pub(crate) const LOGO_HEADER_ORIGIN: (f32, f32) = (
    HEADER_INSET_X,
    HEADER_INSET_TOP + (HEADER_ROW_HEIGHT - LOGO_SIZE) / 2.0,
);

/// The family the bundled brand faces register under.
pub(crate) const PROJECT_FAMILY: &str = "Plus Jakarta Sans";

/// The height of one row in the file tree. The tree is denser than the space rows: a
/// directory holds many names.
pub(crate) const TREE_ROW_HEIGHT: f32 = 22.0;

/// The payload a space row carries while it is dragged to a new position.
pub(crate) struct SpaceDrag {
    pub index: usize,
}

/// Open a menu at a window position.
pub(crate) type PointAction = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
/// A plain window action with no payload.
pub(crate) type WindowAction = Rc<dyn Fn(&mut Window, &mut App)>;
/// Report a hover change on the `+` control.
pub(crate) type AddHover = Rc<dyn Fn(bool, &mut Window, &mut App)>;

pub(crate) struct SidebarProps {
    pub title: String,
    /// A muted mark drawn after the title.
    pub title_mark: Option<&'static str>,
    /// The working folder relative to home, shown after the title while the switcher pill is
    /// open and the sidebar is expanded.
    pub header_path: Option<String>,
    pub rows: Vec<SpaceRow>,
    /// Terminal-mode path spaces in the open project's directory, drawn after the rows.
    pub terminal_rows: Vec<SpaceRow>,
    pub active: Option<usize>,
    /// The terminal-mode path space currently being viewed inside the project.
    pub active_terminal: Option<usize>,
    /// The space row wearing the keyboard-focus ring, when the sidebar has the keyboard.
    pub focus: Option<SpaceFocus>,
    /// Width reserved at the left for the attached switcher pill; the branding header stays
    /// at the window's edge while the sidebar body is pushed right by this much.
    pub left_inset: f32,
    /// Connected remote spaces, rendered under Remotes.
    pub remote_spaces: Vec<SpaceRow>,
    /// The `+` kind menu is showing, from hover or a right click.
    pub add_menu_open: bool,
    /// Note spaces require project mode.
    pub can_note: bool,
    /// The file tree, drawn under Remotes.
    pub files: FileTreeProps,
    /// Plugin sections, drawn after Spaces and Remotes.
    pub plugin_sections: Vec<PluginSection>,
    /// Plugin panes, drawn after the plugin sections.
    pub plugin_panes: Vec<SidebarPane>,
    /// The sidebar scroll area's handle, shared with the file tree for reveal.
    pub scroll: ScrollHandle,
}

/// The callbacks the expanded sidebar dispatches to.
pub(crate) struct SidebarActions {
    pub(crate) on_select: SpaceSelect,
    pub(crate) on_context: SpaceContext,
    pub(crate) on_terminal_select: SpaceSelect,
    pub(crate) on_terminal_context: SpaceContext,
    pub(crate) on_move: SpaceMove,
    pub(crate) on_hover: DragHoverAction,
    pub(crate) on_pane_drop: PaneSpaceDrop,
    pub(crate) on_tab_drop: TabSpaceDrop,
    pub(crate) on_pane_hover: PaneSpaceHover,
    pub(crate) on_new_space: NewSpaceAction,
    pub(crate) on_add_hover: AddHover,
    pub(crate) on_add_menu_hover: AddHover,
    pub(crate) on_add_menu: WindowAction,
    pub(crate) on_project_menu: PointAction,
    pub(crate) on_settings: WindowAction,
    pub(crate) on_remote_space_select: RemoteSpaceSelect,
    pub(crate) on_remote_context: SpaceContext,
    pub(crate) on_remotes_menu: RemotesMenu,
    pub(crate) on_files_fold: FileTreeFold,
    pub(crate) on_files_menu: FileTreeMenu,
    pub(crate) on_file_menu: FileTreeRowMenu,
    pub(crate) on_file_action: FileTreeAction,
    pub(crate) on_file_drop: FileTreeDrop,
    pub(crate) on_file_hover: FileTreeHover,
    pub(crate) on_files_filter: FileTreeFilterToggle,
    pub(crate) on_files_filter_close: FileTreeFilterClose,
    pub(crate) on_plugin_command: PluginCommand,
    pub(crate) on_plugin_pane_close: SidebarPaneClose,
    pub(crate) on_plugin_pane_add: SidebarPaneAdd,
}

/// What the folded rail draws.
pub(crate) struct RailProps {
    pub(crate) title: String,
    pub(crate) title_mark: Option<&'static str>,
    pub(crate) rows: Vec<SpaceRow>,
    pub(crate) terminal_rows: Vec<SpaceRow>,
    pub(crate) remote_rows: Vec<SpaceRow>,
    pub(crate) active: Option<usize>,
    pub(crate) active_terminal: Option<usize>,
    pub(crate) focus: Option<SpaceFocus>,
    pub(crate) pane_target: Option<usize>,
    pub(crate) show_logo: bool,
    pub(crate) left_inset: f32,
}

/// The callbacks the folded rail dispatches to.
pub(crate) struct RailActions {
    pub(crate) on_select: SpaceSelect,
    pub(crate) on_context: SpaceContext,
    pub(crate) on_terminal_select: SpaceSelect,
    pub(crate) on_terminal_context: SpaceContext,
    pub(crate) on_remote_select: RemoteSpaceSelect,
    pub(crate) on_remote_context: SpaceContext,
    pub(crate) on_pane_drop: PaneSpaceDrop,
    pub(crate) on_tab_drop: TabSpaceDrop,
    pub(crate) on_pane_hover: PaneSpaceHover,
    pub(crate) on_new_space: NewSpaceAction,
    pub(crate) on_remotes_menu: RemotesMenu,
    pub(crate) on_project_menu: PointAction,
    pub(crate) on_settings: WindowAction,
}

/// Where a space-like row sits in its list.
#[derive(Clone, Copy)]
struct RowState {
    focused: bool,
    active: Option<usize>,
    pane_target: Option<usize>,
}

/// A space row's select and context-menu callbacks.
#[derive(Clone)]
struct RowActions {
    on_select: SpaceSelect,
    on_context: SpaceContext,
}

/// A space row's select, context, and drag-and-drop callbacks.
#[derive(Clone)]
struct SpaceActions {
    on_select: SpaceSelect,
    on_context: SpaceContext,
    on_pane_drop: PaneSpaceDrop,
    on_tab_drop: TabSpaceDrop,
    on_pane_hover: PaneSpaceHover,
}

/// The local space row's drag-reorder callbacks plus the shared space actions.
#[derive(Clone)]
struct LocalSpaceActions {
    select: SpaceActions,
    on_move: SpaceMove,
    on_hover: DragHoverAction,
}

impl SpaceActions {
    fn from_sidebar(actions: &SidebarActions, remote: bool) -> Self {
        if remote {
            Self {
                on_select: actions.on_remote_space_select.clone(),
                on_context: actions.on_remote_context.clone(),
                on_pane_drop: actions.on_pane_drop.clone(),
                on_tab_drop: actions.on_tab_drop.clone(),
                on_pane_hover: actions.on_pane_hover.clone(),
            }
        } else {
            Self {
                on_select: actions.on_select.clone(),
                on_context: actions.on_context.clone(),
                on_pane_drop: actions.on_pane_drop.clone(),
                on_tab_drop: actions.on_tab_drop.clone(),
                on_pane_hover: actions.on_pane_hover.clone(),
            }
        }
    }

    fn from_rail(actions: &RailActions, remote: bool) -> Self {
        if remote {
            Self {
                on_select: actions.on_remote_select.clone(),
                on_context: actions.on_remote_context.clone(),
                on_pane_drop: actions.on_pane_drop.clone(),
                on_tab_drop: actions.on_tab_drop.clone(),
                on_pane_hover: actions.on_pane_hover.clone(),
            }
        } else {
            Self {
                on_select: actions.on_select.clone(),
                on_context: actions.on_context.clone(),
                on_pane_drop: actions.on_pane_drop.clone(),
                on_tab_drop: actions.on_tab_drop.clone(),
                on_pane_hover: actions.on_pane_hover.clone(),
            }
        }
    }

    fn row(&self) -> RowActions {
        RowActions {
            on_select: self.on_select.clone(),
            on_context: self.on_context.clone(),
        }
    }
}

impl RowActions {
    fn from_terminal(actions: &SidebarActions) -> Self {
        Self {
            on_select: actions.on_terminal_select.clone(),
            on_context: actions.on_terminal_context.clone(),
        }
    }

    fn from_rail_terminal(actions: &RailActions) -> Self {
        Self {
            on_select: actions.on_terminal_select.clone(),
            on_context: actions.on_terminal_context.clone(),
        }
    }
}

/// The owned inputs for building the sidebar's sections.
struct SidebarGroupInputs {
    rows: Vec<SpaceRow>,
    terminal_rows: Vec<SpaceRow>,
    remote_spaces: Vec<SpaceRow>,
    focus: Option<SpaceFocus>,
    active: Option<usize>,
    active_terminal: Option<usize>,
    marker: Option<DropSlot>,
    pane_target: Option<usize>,
    files: FileTreeProps,
    plugin_sections: Vec<PluginSection>,
    plugin_panes: Vec<SidebarPane>,
}

/// The rendered sidebar sections.
struct SidebarGroups {
    rows: Vec<AnyElement>,
    remote_rows: Vec<AnyElement>,
    files: AnyElement,
    plugin_groups: Vec<AnyElement>,
    plugin_panes: Vec<AnyElement>,
}

/// The header's display data and project-menu action.
struct HeaderProps {
    title: String,
    title_mark: Option<&'static str>,
    header_path: Option<String>,
    on_project_menu: PointAction,
    show_logo: bool,
    left_inset: f32,
}
