//! The workspace's runtime state and its overlay, menu, and dialog structs.

use super::*;

/// A callback that runs against the window and the app.
pub(super) type WindowCallback = Rc<dyn Fn(&mut Window, &mut App)>;
/// A floating menu's pick callback, carrying the chosen row's action index.
pub(super) type PickCallback = Rc<dyn Fn(usize, &mut Window, &mut App)>;
/// A settings section selection callback.
pub(super) type SectionCallback = Rc<dyn Fn(SettingsSection, &mut Window, &mut App)>;
/// A settings callback targeting one remote.
pub(super) type RemoteCallback = Rc<dyn Fn(RemoteId, &mut Window, &mut App)>;
/// A settings appearance selection callback.
pub(super) type AppearanceCallback = Rc<dyn Fn(Appearance, &mut Window, &mut App)>;
/// A theme card pick callback.
pub(super) type PresetCallback = Rc<dyn Fn(bool, ThemePreset, &mut Window, &mut App)>;
/// A plugin approval callback.
pub(super) type PluginApproveCallback = Rc<dyn Fn(PluginId, &mut Window, &mut App)>;
/// A plugin enable/disable callback.
pub(super) type PluginToggleCallback = Rc<dyn Fn(PluginId, bool, &mut Window, &mut App)>;

/// One row in the workspace menu.
#[derive(Clone)]
pub(super) struct MenuEntry {
    pub(super) label: SharedString,
    pub(super) command: CommandId,
    pub(super) args: serde_json::Value,
    pub(super) icon: IconName,
    /// The plugin that contributed this row, when it is not a core command.
    pub(super) plugin: Option<PluginId>,
    pub(super) separator_before: bool,
}

impl MenuEntry {
    pub(super) fn new(
        label: impl Into<SharedString>,
        command: CommandId,
        args: serde_json::Value,
        icon: IconName,
    ) -> Self {
        Self {
            label: label.into(),
            command,
            args,
            icon,
            plugin: None,
            separator_before: false,
        }
    }
}

/// The context menu, drawn by the workspace.
pub(super) struct Menu {
    pub(super) position: Point<Pixels>,
    pub(super) items: Vec<MenuEntry>,
    /// The row keyboard navigation is on, when one is highlighted.
    pub(super) highlight: Option<usize>,
    /// The terminal the menu was opened on, when it was a terminal pane.
    pub(super) terminal: Option<Entity<TerminalView>>,
}

/// The global settings dialog, open over the window until saved or cancelled.
/// The add/edit form on the Remotes settings page.
pub(super) struct RemoteFormState {
    /// The stored remote being edited, if any.
    pub(super) editing: Option<String>,
    pub(super) name: Entity<InputState>,
    pub(super) host: Entity<InputState>,
    pub(super) user: Entity<InputState>,
    pub(super) port: Entity<InputState>,
    pub(super) identity_file: Entity<InputState>,
    pub(super) proxy_jump: Entity<InputState>,
    pub(super) ssh_args: Entity<InputState>,
    pub(super) error: Option<SharedString>,
}

/// Why the authentication overlay was opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AuthIntent {
    OpenRemoteFolder,
    OpenRemoteProject { root: String, create_missing: bool },
}

/// The temporary terminal overlay that authenticates one remote's control master.
pub(super) struct AuthOverlay {
    pub(super) remote_id: RemoteId,
    pub(super) name: String,
    pub(super) target: String,
    pub(super) socket: PathBuf,
    pub(super) terminal: Entity<TerminalView>,
    pub(super) pending: AuthIntent,
    pub(super) error: Option<SharedString>,
}

/// The remote folder browser opened from the remote picker.
#[derive(Clone)]
pub(super) struct RemoteFolderBrowser {
    pub(super) remote_id: RemoteId,
    pub(super) name: String,
    pub(super) path: String,
    pub(super) entries: Vec<(String, String)>,
    /// Recent projects on this host: display name and remote root.
    pub(super) recent: Vec<(String, String)>,
    pub(super) loading: bool,
    pub(super) error: Option<SharedString>,
    pub(super) retries: u8,
}

pub(super) struct SettingsPanel {
    pub(super) section: SettingsSection,
    pub(super) projects_dir: Entity<InputState>,
    /// The draft theme. Every change is applied live; Cancel restores `previous_theme`.
    pub(super) theme: ThemeSettings,
    pub(super) previous_theme: ThemeSettings,
    /// The platform appearance captured when the dialog opened, for [`Appearance::System`].
    pub(super) system_dark: bool,
    pub(super) opacity: Entity<SliderState>,
    /// The slider's value in percent, mirrored here so the label repaints while dragging.
    pub(super) opacity_percent: f32,
    /// The terminal's text size, as a draft: the panes take it as it moves.
    pub(super) font_size: Entity<SliderState>,
    /// The draft size in pixels, mirrored here so the label repaints while dragging.
    pub(super) font_size_value: f32,
    /// The size the dialog opened with, restored when the user cancels.
    pub(super) previous_font_size: f32,
    pub(super) error: Option<SharedString>,
    pub(super) scroll: ScrollHandle,
    /// The project's variables: the values the user edits and the plugins read.
    pub(super) variables: Arc<crate::variables::VariableStore>,
    /// The editors of the variables that take text, by name.
    pub(super) variable_inputs: HashMap<String, Entity<InputState>>,
    /// The subscriptions that write the variables back as the user types.
    pub(super) variable_inputs_events: Vec<Subscription>,
    /// The name of the variable that is being added.
    pub(super) new_variable_name: Option<Entity<InputState>>,
    /// The kind of the variable that is being added.
    pub(super) new_variable_kind: plugin::variables::VariableKind,
    /// Why the last variable could not be added.
    pub(super) variable_error: Option<SharedString>,
    /// The Remotes page's add/edit form.
    pub(super) remote_form: RemoteFormState,
    pub(super) _opacity_change: Subscription,
    pub(super) _font_size_change: Subscription,
    pub(super) _input_change: Subscription,
}

/// One page in the settings sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsSection {
    Look,
    Projects,
    Remotes,
    Variables,
    Plugins,
    About,
}

impl SettingsSection {
    /// The sections with a sidebar entry, in display order. `Variables` is intentionally
    /// absent: its page is still in progress and is not exposed in settings yet.
    pub(super) const ALL: [Self; 5] = [
        Self::Look,
        Self::Projects,
        Self::Remotes,
        Self::Plugins,
        Self::About,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Look => "Look",
            Self::Projects => "Projects",
            Self::Remotes => "Remotes",
            Self::Variables => "Variables",
            Self::Plugins => "Plugins",
            Self::About => "About",
        }
    }

    pub(super) fn icon(self) -> IconName {
        match self {
            Self::Look => IconName::Palette,
            Self::Projects => IconName::Folder,
            Self::Remotes => IconName::Server,
            Self::Variables => IconName::Variable,
            Self::Plugins => IconName::Puzzle,
            Self::About => IconName::Info,
        }
    }
}

/// The modal that creates a project from a folder or a name under the projects folder.
pub(super) struct NewProjectDialog {
    pub(super) input: Entity<InputState>,
    pub(super) error: Option<SharedString>,
    /// The remote host to create the project on; `None` is a local folder.
    pub(super) remote: Option<RemoteId>,
    pub(super) _events: Subscription,
}

/// A tab whose title is being edited in place.
pub(super) struct Rename {
    pub(super) space: usize,
    pub(super) tab: usize,
    pub(super) input: Entity<InputState>,
    pub(super) _events: Subscription,
}

/// What a path-space rename prompt edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PathRenameTarget {
    /// A path space in the window's current set, named by its stable id.
    Space(u64),
    /// A path space in the app's terminal-mode set, named by its stable id.
    Terminal(u64),
}

/// The prompt that renames a path space.
pub(super) struct PathRenamePrompt {
    pub(super) target: PathRenameTarget,
    pub(super) input: Entity<InputState>,
    pub(super) _events: Subscription,
}

/// A terminal-mode path space being viewed inside a project window.
///
/// The window keeps the project's mode and sidebar, while its content and tab strip use the
/// app's terminal-mode spaces for the borrowed space. The project's set, selection, and tab
/// positions are saved here until a project space or another mode is chosen.
pub(super) struct BorrowedSpace {
    pub(super) project_spaces: Entity<SpaceSet>,
    pub(super) project_active: Option<usize>,
    pub(super) project_active_tabs: HashMap<usize, usize>,
    pub(super) project_revealed_tab: Option<(usize, usize)>,
    pub(super) project_tab_reveal: Option<(usize, usize)>,
    /// The borrowed terminal space's stable id, so the view follows it if the list changes.
    pub(super) id: u64,
}

/// The divider being dragged, and the split it belongs to.
pub(super) struct SplitDrag {
    pub(super) path: Vec<usize>,
    pub(super) axis: Axis,
}

/// Where a tab being dragged would split the active tab's tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PaneDrop {
    pub(super) tab: usize,
    pub(super) path: Vec<usize>,
    pub(super) axis: Axis,
    /// The dragged tab goes on the leading side (left or top).
    pub(super) before: bool,
}

/// The insertion line painted while a tab or a space is dragged over its list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DropMark {
    Tab(DropSlot),
    Space(DropSlot),
}

/// The tab being dragged, and the space it belongs to.
pub(super) struct DraggedTab {
    /// The space the tab was picked up in.
    pub(super) space: usize,
    /// The tab under the pointer.
    pub(super) tab: usize,
}

/// The window's content.
/// Runtime content owned by the window: remote state, file tree, branch labels,
/// and subscriptions.
pub(super) struct ContentState {
    /// Remote file tree, mirrored remote files, and branch labels.
    pub(super) remote: RemoteState,
    /// The file tree in the sidebar: the directory the focused space points at, and what is
    /// open under it.
    pub(super) tree: FileTree,
    /// The tree entry cut or copied for a later paste.
    pub(super) tree_clipboard: Option<super::tree::TreeClipboard>,
    /// The sidebar's scroll handle, so a revealed tree row can be brought into view.
    pub(super) tree_scroll: ScrollHandle,
    /// The tree's filter field, while its bar is open.
    pub(super) tree_filter: Option<Entity<InputState>>,
    /// The subscription that updates the tree as the filter is typed.
    pub(super) tree_filter_events: Option<Subscription>,
    /// The filesystem watcher feeding the tree and branch labels.
    pub(super) disk_watch: Option<super::spaces::DiskWatch>,
    /// Pane-header branch labels per terminal root, refreshed by the project watcher and on
    /// cwd changes so paint never reads `.git/HEAD`.
    pub(super) branches: HashMap<PathBuf, Option<String>>,
    /// Plugin views by pane prefix (`plugin.pane`).
    pub(super) plugin_views: HashMap<String, Entity<crate::plugin_view::PluginView>>,
    /// Owning plugin of each plugin view, so teardown cannot remove another plugin's view.
    pub(super) plugin_view_owners: HashMap<String, PluginId>,
    /// Terminal event subscriptions, kept alive for the life of the window.
    pub(super) terminal_events: Vec<Subscription>,
    /// The terminals this window has already subscribed to. Switching projects or
    /// sharing a live set with another window must not subscribe a terminal twice.
    pub(super) wired_terminals: HashSet<gpui_kit::EntityId>,
    /// Pane focus subscriptions: a split must repaint when focus moves between its panes.
    pub(super) pane_focus: Vec<Subscription>,
    /// Code view subscriptions: a file that changed is no longer a preview, so the
    /// strip must repaint.
    pub(super) code_events: Vec<Subscription>,
}

/// The spaces and per-window tab selection.
pub(super) struct SpaceState {
    /// The spaces the window shows, and the tabs in them.
    ///
    /// In terminal mode the set belongs to the app: every window shows the same spaces
    /// and the same terminals. A project owns its spaces, so a window in project mode
    /// holds a set of its own.
    pub(super) set: Entity<SpaceSet>,
    pub(super) active: Option<usize>,
    /// The tab each space shows in this window, by space.
    ///
    /// The tabs of a space are shared: in terminal mode, and in every window of one
    /// project, two windows show the same terminals. The tab a window shows in a space is
    /// the window's own, so two windows can look at different tabs of the same space.
    pub(super) active_tabs: HashMap<usize, usize>,
    /// What each shared space was the last time this window looked.
    ///
    /// A space another window adds, removes or moves does not drag the space and tab this
    /// window shows along with it: the window's selection follows its space by identity.
    pub(super) ids: Vec<SpaceId>,
    /// The shared set this window shows, watched for the changes the other windows make.
    pub(super) change: Option<Subscription>,
    /// The app's terminal-mode spaces, watched while a project window shows their rows.
    pub(super) terminal: Option<(Entity<SpaceSet>, Subscription)>,
    /// A terminal-mode path space currently shown inside this project window.
    pub(super) borrowed: Option<BorrowedSpace>,
}

/// The prompt that asks where an untitled code buffer is saved.
pub(super) struct CodeSavePrompt {
    pub(super) view: Entity<crate::code_view::CodeView>,
    pub(super) input: Entity<InputState>,
    pub(super) root: PathBuf,
    pub(super) error: Option<SharedString>,
    pub(super) _events: Subscription,
}

/// A subnote waiting on its delete confirmation.
pub(super) struct PendingSubnoteDelete {
    pub(super) space: usize,
    pub(super) slug: String,
}

/// A clipboard paste that could run commands, waiting for the user to confirm it.
pub(super) struct PendingPaste {
    pub(super) terminal: Entity<TerminalView>,
    pub(super) contents: Vec<vt::ClipboardContent>,
    pub(super) lines: usize,
}

/// A close waiting on the discard confirmation: one or more tabs, or one pane in one tab.
pub(super) struct PendingDiscard {
    pub(super) space: usize,
    /// The tabs to close. One tab except when a multi-tab selection was closed together.
    pub(super) tabs: Vec<usize>,
    /// The pane's path in the tab's split tree; `None` closes the whole tab(s).
    pub(super) pane: Option<Vec<usize>>,
    /// Closing would discard unsaved edits.
    pub(super) dirty: bool,
    /// Closing would stop a running foreground job.
    pub(super) running_job: bool,
}

/// Menus, prompts, dialogs, and transient errors layered over the content.
pub(super) struct OverlayState {
    pub(super) menu: Option<Menu>,
    /// The terminal the open menu acts on, set while its command runs.
    pub(super) menu_terminal: Option<Entity<TerminalView>>,
    /// The quickshell the open menu acts on: the space it lives in, the note
    /// it belongs to, and the block it stands in for.
    pub(super) menu_quickshell: Option<(usize, quickshell::QuickshellTarget, BlockId)>,
    /// The open command palette, over the window.
    pub(super) palette: Option<Palette>,
    pub(super) settings_panel: Option<SettingsPanel>,
    /// The space index awaiting delete confirmation.
    pub(super) confirm_delete: Option<usize>,
    /// The subnote awaiting delete confirmation.
    pub(super) confirm_subnote_delete: Option<PendingSubnoteDelete>,
    /// The file tree entries awaiting delete confirmation.
    pub(super) confirm_tree_delete: Option<Vec<PathBuf>>,
    /// The projects whose delete confirmation is open.
    pub(super) confirm_project_delete: Option<Vec<PathBuf>>,
    /// The sidebar `+` button is under the pointer.
    pub(super) add_hovered: bool,
    /// The sidebar `+` kind menu is under the pointer.
    pub(super) add_menu_hovered: bool,
    /// The new-project modal, when it is open.
    pub(super) new_project: Option<NewProjectDialog>,
    /// The prompt that asks where an untitled code buffer is saved.
    pub(super) code_save: Option<CodeSavePrompt>,
    /// The code buffer whose save hit a file that changed on disk, awaiting the user's
    /// choice to overwrite or cancel.
    pub(super) code_conflict: Option<Entity<crate::code_view::CodeView>>,
    /// The Markdown file whose write hit a file that changed on disk while edits were
    /// pending, awaiting the user's choice to overwrite, reload, or cancel.
    pub(super) markdown_conflict: Option<Entity<crate::markdown_view::MarkdownView>>,
    /// A close of an untitled buffer with edits, awaiting confirmation.
    pub(super) confirm_discard: Option<PendingDiscard>,
    /// Multi-line paste into a program without bracketed paste.
    pub(super) confirm_paste: Option<PendingPaste>,
    /// Quit was requested while unsaved edits are open.
    pub(super) confirm_quit: bool,
    /// The prompt that asks for the path of the file to open.
    pub(super) file_prompt: Option<FilePrompt>,
    /// The workspace-wide text search prompt.
    pub(super) search_prompt: Option<super::search::SearchPrompt>,
    /// The file too big to load without the user saying so.
    pub(super) large_file: Option<code::LargeFile>,
    /// The prompt for the name of a layout to save.
    pub(super) layout_prompt: Option<LayoutPrompt>,
    /// The prompt for a new file tree entry or a rename in the tree.
    pub(super) tree_prompt: Option<super::tree::TreePrompt>,
    /// A layout waiting for the user to approve the commands it runs.
    pub(super) pending_layout: Option<PendingLayout>,
    /// A layout waiting for the user to confirm replacing tabs with unsaved edits.
    pub(super) pending_layout_replace: Option<PendingLayoutReplace>,
    /// A path-space rename prompt, open over the window.
    pub(super) path_rename: Option<PathRenamePrompt>,
    /// The dialog a plugin asked the user to answer.
    pub(super) plugin_dialog: Option<PluginDialog>,
    /// The settings preview a dismissed dialog left live: the previous theme and its
    /// appearance snapshot, applied on the next frame so it needs no window here.
    pub(super) pending_settings_restore: Option<(ThemeSettings, bool)>,
    /// The unconnected-host dropdown's anchor, when open. It floats over the window; no
    /// host rows are appended to the sidebar.
    pub(super) remotes_menu: Option<Point<Pixels>>,
    /// Whether the remotes menu lists heuristic-hidden hosts.
    pub(super) remotes_show_hidden: bool,
    /// The temporary SSH terminal establishing a missing control master.
    pub(super) auth: Option<AuthOverlay>,
    /// The remote directory browser opened from the remote picker.
    pub(super) remote_folder: Option<RemoteFolderBrowser>,
    pub(super) error: Option<SharedString>,
}

/// Note and code editors, find bars, request generations, and tab quickshells.
pub(super) struct DocumentState {
    /// The note editors this window shows, by the id of the space they belong to.
    ///
    /// The tabs are shared; an editor is not. Two windows on one project share the note
    /// tab, and each edits the same file with its own caret, selection and find bar. The
    /// editor follows its space when another window adds, moves or renames a row.
    pub(super) editors: HashMap<u64, Document>,
    /// The open find bars, by the editor they search.
    ///
    /// A bar is the window's, while the editor may be shared with another
    /// window; the key is the editor's entity id so each window keeps its own
    /// bar over the same note or file.
    pub(super) find: HashMap<gpui_kit::EntityId, find::DocumentFind>,
    /// Which file was asked for last: a read that lands after a newer request is
    /// dropped, so the file the user chose last is the file that opens.
    pub(super) code_request: u64,
    /// Which palette file scan is current: a walk that lands after the palette
    /// reopened is dropped, so it never fills the new palette's file section.
    pub(super) palette_request: u64,
    /// Which workspace search is current: a result that lands after a newer query
    /// is dropped.
    pub(super) search_request: u64,
    /// Which file-prompt directory read is current: a listing that lands after a
    /// newer keystroke is dropped.
    pub(super) file_prompt_request: u64,
    /// Which remote tree read is current: a listing that lands after a newer read
    /// is dropped.
    pub(super) remote_tree_request: u64,
    /// Which remote folder listing is current.
    pub(super) remote_folder_request: u64,
    /// Which tree name prompt is current: a result that lands after another prompt
    /// opened is dropped from the prompt.
    pub(super) tree_prompt_request: u64,
    /// The quickshells that live in a tab, with the block they came from and
    /// their subscriptions.
    pub(super) quickshell_tabs: Vec<quickshell::TabQuickshell>,
}

/// The workspace switcher panel.
pub(super) struct SwitcherState {
    /// Whether the secondary workspace switcher panel is open beside the sidebar.
    pub(super) visible: bool,
    /// Whether the switcher's All projects list is unfolded. Collapsed by default.
    pub(super) all_expanded: bool,
    /// Whether the switcher's Archived list is unfolded. Collapsed by default.
    pub(super) archived_expanded: bool,
    /// The known project roots, refreshed when the switcher opens.
    pub(super) projects: Vec<PathBuf>,
    /// The archived project roots, refreshed with the active list.
    pub(super) archived: Vec<PathBuf>,
    /// The project roots selected for batch actions in the switcher.
    pub(super) selected: HashSet<PathBuf>,
    /// The project row a range selection started from.
    pub(super) selection_anchor: Option<PathBuf>,
    /// The row the switcher's keyboard focus is on.
    pub(super) cursor: Option<switcher::SwitcherTarget>,
}

/// Tab strip interaction state: focus, rename, drag, and scroll.
pub(super) struct TabState {
    /// The tab strip's scroll position, so a strip with more tabs than fit scrolls
    /// sideways.
    pub(super) scroll: ScrollHandle,
    /// The new-tab type picker is revealed in place of the `+` button.
    pub(super) new_tab_open: bool,
    /// The pointer rests on the `+` slot or on the revealed picker.
    pub(super) new_tab_hovered: bool,
    /// Hover may open the picker: cleared by a click until the pointer leaves.
    pub(super) new_tab_armed: bool,
    /// The pending hover-dwell timer that reveals the picker.
    pub(super) new_tab_dwell: Option<gpui_kit::Task<()>>,
    /// Guards a stale dwell wakeup from opening the picker.
    pub(super) new_tab_generation: u64,
    /// The tab the strip last brought into view, as `(space, tab)`.
    pub(super) revealed: Option<(usize, usize)>,
    /// The tab the strip is bringing into view, while it settles.
    pub(super) reveal: Option<(usize, usize)>,
    /// Whether the tab strip holds the keyboard.
    pub(super) focus: bool,
    /// The sidebar space row holding the keyboard, when focus is in the space list.
    pub(super) sidebar_focus: Option<crate::sidebar::SpaceFocus>,
    pub(super) renaming: Option<Rename>,
    pub(super) split_drag: Option<SplitDrag>,
    pub(super) drop_mark: Option<DropMark>,
    /// The space row a dragged pane is over, when it would move there.
    pub(super) pane_space_target: Option<usize>,
    /// The tabs selected together in the active space's strip, for bulk actions such as
    /// closing several tabs at once.
    pub(super) selected: HashSet<usize>,
    /// The tab being dragged: a tab let go of outside the window opens a window of its
    /// own.
    pub(super) dragging: Option<DraggedTab>,
    /// The split a dragged tab would create under the pointer.
    pub(super) pane_drop: Option<PaneDrop>,
    /// Each split container's bounds, as of the last prepaint.
    pub(super) split_bounds: HashMap<Vec<usize>, Bounds<Pixels>>,
}

/// Plugin supervisor connections and UI state.
pub(super) struct PluginState {
    /// Contributions and open panes owned by the UI.
    pub(super) state: crate::plugin_state::PluginUiState,
    /// The supervisor, when plugins could be loaded at all.
    pub(super) host: Option<Arc<plugin_host::Host>>,
    /// Fire-and-forget UI calls from the supervisor's threads.
    pub(super) command_rx: Option<mpsc::Receiver<crate::plugin_ui::UiCommand>>,
    /// Plugin commands, keyed by their `<plugin>.<command>` IDs.
    ///
    /// A plugin contributes a command while the window runs, so this registry
    /// changes after the window is built. It is shared for the same reason the
    /// core registry is: a command runs against the whole workspace, and the
    /// call borrows a clone rather than the workspace's own registry.
    pub(super) commands: Rc<crate::commands::CommandRegistry<Workspace>>,
    /// Supervisor lifecycle events.
    pub(super) events: Option<crossbeam_channel::Receiver<plugin_host::HostEvent>>,
    /// Results from threads that call the host.
    pub(super) async_channel: (mpsc::Sender<PluginAsync>, mpsc::Receiver<PluginAsync>),
    /// The pool that calls the host off the GPUI thread.
    pub(super) jobs: Option<crate::plugin_jobs::PluginJobs>,
    /// The rows the Plugins settings page draws.
    pub(super) rows: Vec<crate::plugin_settings::PluginRow>,
    /// The last plugin problem worth surfacing.
    pub(super) notice: Option<SharedString>,
    /// The normalized default-key chords each plugin command registered, keyed by
    /// command ID so removing the plugin can unreserve them.
    pub(super) key_chords: HashMap<CommandId, Vec<String>>,
    /// Owning plugin of each plugin command, so one plugin cannot replace or remove
    /// another plugin's command by sharing its id or dotted prefix.
    pub(super) command_owners: HashMap<CommandId, PluginId>,
    /// Settings page views published by contributions, keyed by `(plugin, page id)`.
    pub(super) settings_views:
        std::collections::BTreeMap<(PluginId, String), Entity<crate::plugin_view::PluginView>>,
}

pub(crate) struct Workspace {
    /// `None` until the picker opens a folder.
    pub(super) project: Option<Project>,
    /// The active project's ANSI snippet cache, shared by every space.
    pub(super) snippets: Option<Arc<SnippetStore>>,
    /// The project's variables: the values the user edits and the plugins read.
    pub(super) variables: Arc<crate::variables::VariableStore>,
    /// Environment variables every local terminal in this window receives.
    pub(super) base_env: Vec<(String, String)>,
    /// Runtime content, file tree, and subscriptions.
    pub(super) content: ContentState,
    /// Where terminals start. Separate from the project root when notes live outside the
    /// working directory.
    pub(super) work_dir: PathBuf,
    pub(super) settings: Settings,
    /// The spaces and per-window tab selection.
    pub(super) spaces: SpaceState,
    /// The effective remote catalog.
    pub(super) remotes: Vec<Remote>,
    /// The stored remotes and SSH-config overrides read from `remotes.toml`.
    pub(super) remotes_store: crate::ssh::RemotesStore,
    /// The `remotes.toml` path this window reads and writes.
    pub(super) remotes_store_path: PathBuf,
    /// The SSH config path this window reads.
    pub(super) remotes_config_path: PathBuf,
    /// Remote file mirrors, etags and conditional saves.
    pub(super) file_service: Arc<crate::file_service::FileService>,
    /// Remembered remote projects for the picker and recent lists.
    pub(super) remote_projects_store: crate::ssh::RemoteProjectsStore,
    /// The `remote-projects.toml` path.
    pub(super) remote_projects_path: PathBuf,
    /// Multiplexing agent connections per catalog remote.
    pub(super) ssh_agents: HashMap<RemoteId, Rc<::remote::AgentClient>>,
    /// Remotes whose agent is starting on the background executor.
    pub(super) ssh_agents_connecting: HashSet<RemoteId>,
    /// Remotes whose agent failed to start, and when to try again.
    pub(super) ssh_agent_retry_at: HashMap<RemoteId, std::time::Instant>,
    /// Menus, prompts, dialogs, and transient errors.
    pub(super) overlays: OverlayState,
    /// Control sockets this window created, keyed by remote id, for `ssh -O exit` on quit.
    pub(super) ssh_sockets: HashMap<RemoteId, crate::ssh::ControlSocket>,
    /// The SSH client to run. Tests substitute a script here; production uses `ssh`.
    pub(super) ssh_program: String,
    /// The title last written to the OS window, so unchanged frames do not reset it.
    pub(super) window_title: String,
    /// The last window geometry queued for saving, and the debounce generation.
    pub(super) last_window_geometry: Option<crate::settings::WindowGeometry>,
    pub(super) window_geometry_generation: u64,
    /// Detached tab windows share geometry in memory only and do not overwrite the saved
    /// primary window bounds.
    pub(super) saves_window_geometry: bool,
    /// Editors, find bars, request generations, and tab quickshells.
    pub(super) documents: DocumentState,
    pub(super) focus: FocusHandle,
    /// The core commands the menus dispatch.
    ///
    /// The registry is shared so a command can run against the whole workspace
    /// without the workspace borrowing its own registry: the call borrows a
    /// clone, and the workspace keeps its own, so a handler that panics leaves
    /// the commands in place.
    pub(super) core_commands: Rc<crate::commands::CommandRegistry<Workspace>>,
    /// The panes selected for shared input.
    pub(super) broadcast: BroadcastHandle,
    /// Unread finished commands the attention chord jumps between.
    pub(super) attention: VecDeque<CommandAttention>,
    /// The program that shows desktop toasts; empty in tests unless one sets it.
    pub(super) notify_program: String,
    /// The tab or pane the current selection range is anchored at.
    pub(super) selection_anchor: Option<selection::SelectionAnchor>,
    /// Control requests waiting for the window's next render.
    pub(super) control_inbox: Vec<control::PendingControl>,
    pub(super) shell: String,
    pub(super) sidebar_visible: bool,
    /// The workspace switcher panel.
    pub(super) switcher: SwitcherState,
    /// Tab strip interaction state.
    pub(super) tabs: TabState,
    /// Plugin supervisor connections and UI state.
    pub(super) plugins: PluginState,
    /// The automation bus every window publishes workspace and session events into.
    pub(super) events: auto::EventBus,
    /// Recently closed clean tabs that can be reopened, most recent last.
    pub(super) closed_tabs: Vec<ClosedTab>,
    /// What the window looked like when it was last closed.
    pub(super) session: SessionState,
    pub(super) _window_activation: Subscription,
    pub(super) _appearance_change: Subscription,
}
