//! The window's palette: activating a theme, mirroring it into the component layer, and
//! restyling every window and terminal that follows it.

use gpui_kit::AnyWindowHandle;

use super::*;

impl Workspace {
    /// Activate `theme` for the app and restyle every window with it.
    ///
    /// The palette is app-wide, but the terminals keep their colors in their sessions and the
    /// compositor's appearance is chosen per window. A window showing another project holds
    /// the other terminals, so only broadcasting reaches them: without it the chrome repaints
    /// in the new theme while that window's grid keeps the previous one.
    pub(in crate::workspace) fn apply_palette(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_palette(theme, window, cx);
        for (handle, workspace) in other_window_workspaces(window.window_handle(), cx) {
            let _ = handle.update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| workspace.restyle(window, cx));
            });
        }
    }

    /// Activate `theme`, mirror it into the component layer, restyle this window's terminals,
    /// and tell the compositor how to compose the window.
    ///
    /// This is the part a window does to itself: a window opening activates the palette its
    /// settings resolved without restyling the windows that already follow it.
    pub(in crate::workspace) fn activate_palette(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        theme::activate(theme);
        apply_component_theme(cx);
        self.restyle(window, cx);
    }

    /// Paint the active palette into this window: its terminals, and the compositor's
    /// background.
    fn restyle(&mut self, window: &mut Window, cx: &mut App) {
        window.set_background_appearance(window_background_appearance());
        let terminals: Vec<Entity<TerminalView>> = self.spaces.set.read(cx).terminals();
        for terminal in terminals {
            terminal.update(cx, |terminal, cx| {
                terminal.apply_theme(cx);
                cx.notify();
            });
        }
    }
}

/// The workspaces of every window but `current`'s.
///
/// The palette lives app-wide, so a change has to be taken to the windows that did not make
/// it. Windows that hold something other than a workspace (a menu, a context menu) have
/// nothing to restyle and are left out.
pub(in crate::workspace) fn other_window_workspaces(
    current: AnyWindowHandle,
    cx: &App,
) -> Vec<(AnyWindowHandle, Entity<Workspace>)> {
    cx.windows()
        .into_iter()
        .filter(|handle| handle.window_id() != current.window_id())
        .filter_map(|handle| {
            let view = handle
                .read(cx, |root: Entity<gpui_kit::base::Root>, cx| {
                    root.read(cx).view().clone()
                })
                .ok()?;
            let workspace = view.downcast::<Workspace>().ok()?;
            Some((handle, workspace))
        })
        .collect()
}

/// Mirror the active palette into the component layer used by inputs, buttons, and the
/// Markdown editor.
pub(in crate::workspace) fn apply_component_theme(cx: &mut App) {
    let mode = if theme::is_light() {
        gpui_kit::component::ThemeMode::Light
    } else {
        gpui_kit::component::ThemeMode::Dark
    };
    gpui_kit::component::Theme::change(mode, None, cx);
    gpui_kit::component::Theme::update(cx, |theme| {
        theme.font_size = px(14.0);
        theme.radius = px(theme::RADIUS);
        theme.radius_lg = px(theme::PANEL_RADIUS);
        // The document renderer reads its colors from the component theme. Match the window's
        // palette: muted body text, a lavender link, and a quiet code surface.
        let accent = Hsla::from(color(theme::accent()));
        let on_accent = Hsla::from(color(theme::on_accent()));
        let error = Hsla::from(color(theme::error()));
        let warning = Hsla::from(color(theme::busy()));
        let text = Hsla::from(color(theme::text()));
        let selection_bg = Hsla::from(color(theme::surface_hover()));
        let mut selection = accent;
        selection.a = 0.22;
        theme.colors.background = Hsla::from(color(theme::content()));
        theme.colors.foreground = Hsla::from(color(theme::doc_text()));
        theme.colors.muted = Hsla::from(color(theme::doc_code_bg()));
        theme.colors.muted_foreground = Hsla::from(color(theme::doc_muted()));
        theme.colors.link = Hsla::from(color(theme::doc_link()));
        theme.colors.link_hover = Hsla::from(color(theme::doc_link()));
        theme.colors.border = Hsla::from(color(theme::doc_border()));
        theme.colors.caret = accent;
        theme.colors.selection = selection;
        // Component rows, inputs, sliders, and checkboxes read the same accent roles as
        // the window's crafted controls: a raised surface for selected rows, solid accent
        // for primary fills and focus rings.
        theme.colors.accent = selection_bg;
        theme.colors.accent_foreground = text;
        theme.colors.primary = accent;
        theme.colors.primary_foreground = on_accent;
        theme.colors.primary_hover = accent;
        theme.colors.primary_active = accent;
        theme.colors.ring = accent;
        theme.colors.input = Hsla::from(color(theme::border()));
        theme.colors.list = Hsla::from(color(theme::surface()));
        theme.colors.list_even = Hsla::from(color(theme::surface()));
        theme.colors.list_hover = Hsla::from(color(theme::surface_hover()));
        theme.colors.list_active = selection_bg;
        theme.colors.list_active_border = accent;
        theme.colors.secondary = Hsla::from(color(theme::surface()));
        theme.colors.secondary_foreground = Hsla::from(color(theme::text()));
        theme.colors.secondary_hover = Hsla::from(color(theme::surface_hover()));
        theme.colors.secondary_active = Hsla::from(color(theme::surface_hover()));
        theme.colors.button = Hsla::from(color(theme::surface()));
        theme.colors.button_foreground = Hsla::from(color(theme::text()));
        theme.colors.button_hover = Hsla::from(color(theme::surface_hover()));
        theme.colors.button_active = Hsla::from(color(theme::surface_hover()));
        theme.colors.group_box = Hsla::from(color(theme::surface()));
        theme.colors.group_box_foreground = Hsla::from(color(theme::text()));
        theme.colors.danger = error;
        theme.colors.danger_hover = error;
        theme.colors.danger_active = error;
        theme.colors.danger_foreground = Hsla::from(color(0xffffff));
        theme.colors.success = accent;
        theme.colors.success_foreground = on_accent;
        theme.colors.warning = warning;
        theme.colors.warning_foreground = Hsla::from(color(0x111111));
        theme.colors.slider_bar = Hsla::from(color(theme::border()));
        theme.colors.slider_thumb = accent;
        theme.colors.switch = accent;
        theme.colors.switch_thumb = on_accent;
        theme.colors.progress_bar = Hsla::from(color(theme::border()));
        theme.colors.tab = Hsla::from(color(theme::surface()));
        theme.colors.tab_active = selection_bg;
        theme.colors.tab_active_foreground = accent;
        theme.colors.tab_foreground = Hsla::from(color(theme::muted()));
        theme.colors.tab_bar = Hsla::from(color(theme::content()));
        theme.colors.tab_bar_segmented = Hsla::from(color(theme::surface()));
        // The Base layer paints table bodies with the popover surface.
        theme.colors.popover = Hsla::from(color(theme::doc_code_bg()));
        theme.colors.popover_foreground = Hsla::from(color(theme::doc_text()));
        theme.colors.table = Hsla::from(color(theme::doc_code_bg()));
        theme.colors.table_head = Hsla::from(color(theme::doc_table_head()));
        theme.colors.table_head_foreground = Hsla::from(color(theme::doc_text()));
        theme.colors.table_hover = Hsla::from(color(theme::surface()));
        theme.colors.table_row_border = Hsla::from(color(theme::doc_border()));
        // Fenced snippets highlight with the window's palette instead of the component
        // layer's One Dark/One Light colors.
        theme.highlight_theme = theme::highlight_theme();
    });
}
