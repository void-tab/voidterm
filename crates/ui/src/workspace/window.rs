//! The window: how a workspace becomes a window, the palette it paints with, and how the
//! compositor is asked to compose it.
//!
//! [`launch`] builds a window in the mode it was opened in; [`lifecycle`] brings back the
//! spaces, tabs, and splits its session recorded and tears the window down when it closes;
//! [`palette`] applies the app-wide palette to every window that follows it; and [`appearance`]
//! decides the platform window's background and darkness. The root holds what a window is made
//! of — its [`Role`], its [`WindowSetup`], and the [`PreparedWindow`] they produce.

use super::*;

mod appearance;
mod launch;
mod lifecycle;
mod palette;

#[cfg(test)]
pub(super) use self::appearance::background_appearance;
pub(super) use self::appearance::is_dark_appearance;
pub(super) use self::appearance::window_background_appearance;
pub(crate) use self::appearance::workspace_root;
pub(super) use self::palette::apply_component_theme;
pub(super) use self::palette::other_window_workspaces;

/// The startup state computed before the initial [`Workspace`] is assembled.
struct PreparedWindow {
    shell: String,
    project: Option<Project>,
    error: Option<SharedString>,
    palette: Theme,
    settings: Settings,
    project_root: Option<PathBuf>,
    work_dir: PathBuf,
    sidebar_visible: bool,
    snippets: Option<Arc<SnippetStore>>,
    startup_config: crate::project::StartupConfig,
    base_env: Vec<(String, String)>,
    variables: Arc<crate::variables::VariableStore>,
    window_activation: Subscription,
    appearance_change: Subscription,
    remotes: Vec<Remote>,
    remotes_store: crate::ssh::RemotesStore,
    remotes_store_path: PathBuf,
    remotes_config_path: PathBuf,
    remote_projects_store: crate::ssh::RemoteProjectsStore,
    remote_projects_path: PathBuf,
    files_collapsed: bool,
    files_show_hidden: bool,
}

/// What a window is for.
enum Role {
    /// The window the user opened: it owns the session and the plugins.
    Primary,
    /// A window a tab was dragged into: it shows the space the tab came from, and the tab
    /// it was let go of. It owns neither the session nor the plugins.
    Detached {
        /// The space the tab came from.
        space: usize,
        /// The tab that was let go of: the one this window shows.
        tab: usize,
        /// Whether the sidebar was showing in the window the tab came from.
        sidebar: bool,
    },
}

/// What a window is made of.
struct WindowSetup {
    /// The shell new terminals start.
    shell: String,
    /// The project the window shows, when it has one.
    project: Option<Project>,
    /// The problem that kept the window from opening its project.
    error: Option<SharedString>,
    /// The palette the window paints with.
    palette: Theme,
    /// The settings the window applies.
    settings: Settings,
    /// The project's root, when the window has a project.
    project_root: Option<PathBuf>,
    /// Where terminals start.
    work_dir: PathBuf,
}
