//! Workspace rendering, split into cohesive submodules: the pane tree and leaf dispatch,
//! leaf/header/frame builders, sidebar and status bar, window wiring and actions, and the
//! `Render` implementation that composes them.

use super::*;

mod actions;
mod leaves;
mod sidebar;
mod tree;
mod wire;

pub use actions::*;

/// Where a leaf sits: inside a split, whether it holds focus, and which of its sides lie on
/// the content panel's outer edge.
struct LeafFlags {
    in_split: bool,
    focused: bool,
    /// Whether the pane's window is active, so its focus ring can fade when it is not.
    window_active: bool,
    /// The terminal pane is part of the shared-input selection.
    selected: bool,
    edges: Edges,
    /// The pane background, when the pane is a terminal that changed its background.
    background: Option<Hsla>,
}

/// The sides of a pane that lie on the content panel's outer edge.
///
/// A pane at the edge of the window takes the panel's corner arc there; a pane met by a
/// split keeps its corner square, so the divider reads as one straight seam.
#[derive(Clone, Copy)]
struct Edges {
    north: bool,
    south: bool,
    west: bool,
    east: bool,
}

impl Edges {
    /// Every side: the pane fills the whole tab.
    const ALL: Self = Self {
        north: true,
        south: true,
        west: true,
        east: true,
    };
}

/// The header's leading icon and text, grouped to keep the builder signature small.
struct HeaderDetails {
    icon: AnyElement,
    title: SharedString,
    meta: SharedString,
    branch: Option<String>,
    /// A hint at the far end of the header: how to leave the pane, say.
    hint: Option<SharedString>,
    /// Draw the hint in the accent color (shared-input selection).
    hint_accent: bool,
    /// The terminal this header belongs to, when it can join shared input.
    terminal: Option<Entity<TerminalView>>,
}

/// Where a pane node sits in the split tree and which window edges it reaches.
#[derive(Clone, Copy)]
struct NodePlace<'a> {
    tab: usize,
    path: &'a [usize],
    in_split: bool,
    edges: Edges,
}

/// The plugin identity and chrome for one plugin pane.
struct PluginLeaf {
    plugin: PluginId,
    pane: String,
    title: SharedString,
    icon: Option<IconName>,
}

impl Workspace {
    /// The window's title: the active tab and space, or the space alone when the
    /// document tab is showing.
    fn window_title(&self, cx: &App) -> String {
        let Some(space) = self.spaces.active else {
            return "voidterm".to_owned();
        };
        let Some(entry) = self.spaces.set.read(cx).get(space) else {
            return "voidterm".to_owned();
        };
        let space_name = entry.name();
        let tab_title = self
            .active_tab(cx)
            .filter(|tab| !tab.contains_document())
            .map(|tab| tab.title(cx).to_string());
        let title = match tab_title {
            Some(tab) if tab != space_name => format!("{tab} — {space_name} — voidterm"),
            Some(tab) => format!("{tab} — voidterm"),
            None => format!("{space_name} — voidterm"),
        };
        let remote = self
            .remote_project_context()
            .map(|(_, _, host)| host)
            .or_else(|| {
                self.active_space_entry(cx)
                    .and_then(SpaceEntry::remote_host)
                    .map(str::to_owned)
            });
        if let Some(name) = remote {
            return format!("[SSH: {name}] {title}");
        }
        title
    }
}

impl Workspace {
    fn observe_window_geometry(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.saves_window_geometry {
            return;
        }
        let bounds = window.bounds();
        let geometry = crate::settings::WindowGeometry {
            x: bounds.origin.x.as_f32(),
            y: bounds.origin.y.as_f32(),
            width: bounds.size.width.as_f32(),
            height: bounds.size.height.as_f32(),
        };
        if !geometry.is_valid() || self.last_window_geometry == Some(geometry) {
            return;
        }
        self.last_window_geometry = Some(geometry);
        if cfg!(test) {
            return;
        }
        self.window_geometry_generation = self.window_geometry_generation.wrapping_add(1);
        let generation = self.window_geometry_generation;
        cx.spawn(async move |workspace, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(500))
                .await;
            workspace
                .update(cx, |workspace, _| {
                    if workspace.window_geometry_generation == generation {
                        crate::settings::record_window_geometry(geometry);
                    }
                })
                .ok();
        })
        .detach();
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.poll_control(window, cx);
        self.poll_plugins(window, cx);
        if let Some((theme, system_dark)) = self.overlays.pending_settings_restore.take() {
            self.apply_palette(theme.resolve(system_dark), window, cx);
        }
        let title = self.window_title(cx);
        if self.window_title != title {
            window.set_window_title(&title);
            self.window_title = title;
        }
        self.observe_window_geometry(window, cx);
        let motion = self.layout_motion(window, cx);
        let has_space = self.spaces.active.is_some();
        let switcher_inset = theme::SWITCHER_WIDTH * motion.switcher_progress;
        let switcher_progress = motion.switcher_progress;
        let sidebar = self.render_sidebar(&motion, switcher_inset, window, cx);

        let content = self.content(window, cx);
        let banner = self.error_banner(cx);
        let menu = self.menu_overlay(cx);
        let remotes = self.remotes_overlay(cx);
        let folder = self.remote_folder_overlay(window, cx);
        let auth = self.auth_overlay(cx);
        let settings = self.settings_overlay(window, cx);
        let confirm_delete = self.delete_overlay(cx);
        let confirm_subnote_delete = self.delete_subnote_overlay(cx);
        let project_delete = self.delete_project_overlay(cx);
        let tree_delete = self.tree_delete_overlay(cx);
        let palette = self.palette_overlay(cx);
        let file_prompt = self.file_prompt_overlay(window, cx);
        let code_save = self.code_save_overlay(window, cx);
        let code_conflict = self.code_conflict_overlay(cx);
        let markdown_conflict = self.markdown_conflict_overlay(cx);
        let discard = self.discard_overlay(cx);
        let confirm_paste = self.confirm_paste_overlay(cx);
        let confirm_quit = self.confirm_quit_overlay(cx);
        let search_prompt = self.search_prompt_overlay(window, cx);
        // The warning about a file too big for the window sits over the prompt
        // the file was named in.
        let large_file = self.large_file_overlay(cx);
        let tree_prompt = self.tree_prompt_overlay(cx);
        let layout_prompt = self.layout_prompt_overlay(cx);
        let path_rename = self.path_rename_overlay(cx);
        let pending_layout = self.pending_layout_overlay(cx);
        let pending_layout_replace = self.pending_layout_replace_overlay(cx);
        let new_project = self.new_project_overlay(cx);
        let switcher = self.switcher_panel(switcher_progress, window, cx);
        // A plugin's question sits on top of everything else.
        let plugin_dialog = self.plugin_dialog_overlay(window, cx);
        let strip = has_space.then(|| self.tab_strip(window, cx));
        let status = self.render_status_bar(cx);

        let root = div()
            .id("workspace")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::chrome())
            .text_color(color(theme::text()))
            .key_context(crate::shortcuts::WORKSPACE_CONTEXT)
            .track_focus(&self.focus);
        let root = self.wire_window_events(root, cx);
        root.child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                .child(sidebar)
                .children(switcher)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .children(strip)
                        .children(banner)
                        .child(
                            div()
                                .id("panel")
                                .relative()
                                .flex_1()
                                .min_h_0()
                                .mr(px(theme::PANEL_MARGIN))
                                .mb(px(theme::PANEL_MARGIN))
                                .rounded(px(theme::PANEL_RADIUS))
                                .bg(color(theme::content()))
                                .overflow_hidden()
                                .child(content),
                        )
                        .children(status),
                ),
        )
        .children(menu)
        .children(remotes)
        .children(folder)
        .children(auth)
        .children(settings)
        .children(confirm_delete)
        .children(confirm_subnote_delete)
        .children(project_delete)
        .children(tree_delete)
        .children(palette)
        .children(file_prompt)
        .children(code_save)
        .children(code_conflict)
        .children(markdown_conflict)
        .children(discard)
        .children(confirm_paste)
        .children(confirm_quit)
        .children(search_prompt)
        .children(large_file)
        .children(tree_prompt)
        .children(layout_prompt)
        .children(path_rename)
        .children(pending_layout)
        .children(pending_layout_replace)
        .children(new_project)
        .children(plugin_dialog)
    }
}
