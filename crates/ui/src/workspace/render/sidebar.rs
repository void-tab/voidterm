//! Sidebar motion, the sidebar/switcher transition frame, and the status bar strip.

use super::*;

/// How long the sidebar takes to fold into its rail or open again.
const SIDEBAR_MOTION: std::time::Duration = std::time::Duration::from_millis(130);
/// How long the workspace switcher pill takes to expand or collapse.
const SWITCHER_MOTION: std::time::Duration = std::time::Duration::from_millis(120);

/// The sidebar/switcher animation state computed once per frame.
pub(super) struct LayoutMotion {
    pub(super) sidebar_progress: f32,
    pub(super) sidebar_eased: f32,
    pub(super) sidebar_settled: bool,
    pub(super) switcher_progress: f32,
}

impl Workspace {
    pub(super) fn layout_motion(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LayoutMotion {
        let sidebar_motion = gpui_kit::base::transition_with_status(
            "sidebar-layout",
            if self.sidebar_visible { 1.0 } else { 0.0 },
            gpui_kit::base::Transition::new(SIDEBAR_MOTION)
                .ease(crate::primitives::panel_overshoot),
            window,
            cx,
        );
        let sidebar_eased = sidebar_motion.value;
        let sidebar_progress = sidebar_eased.clamp(0.0, 1.0);
        let sidebar_settled = !matches!(
            sidebar_motion.status,
            gpui_kit::base::MotionStatus::Delayed | gpui_kit::base::MotionStatus::Running
        );
        let switcher_motion = gpui_kit::base::transition_with_status(
            "switcher-layout",
            if self.switcher.visible { 1.0 } else { 0.0 },
            gpui_kit::base::Transition::new(SWITCHER_MOTION).ease(crate::primitives::snap_easing),
            window,
            cx,
        );
        let switcher_progress = switcher_motion.value.clamp(0.0, 1.0);
        crate::layout_motion::set(
            window,
            matches!(
                sidebar_motion.status,
                gpui_kit::base::MotionStatus::Delayed | gpui_kit::base::MotionStatus::Running
            ) || matches!(
                switcher_motion.status,
                gpui_kit::base::MotionStatus::Delayed | gpui_kit::base::MotionStatus::Running
            ),
        );
        LayoutMotion {
            sidebar_progress,
            sidebar_eased,
            sidebar_settled,
            switcher_progress,
        }
    }

    pub(super) fn render_sidebar(
        &mut self,
        motion: &LayoutMotion,
        switcher_inset: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sidebar_progress = motion.sidebar_progress;
        let sidebar_eased = motion.sidebar_eased;
        let sidebar_settled = motion.sidebar_settled;
        let workspace = cx.entity();
        if sidebar_progress >= 1.0 && sidebar_settled {
            self.sidebar(true, switcher_inset, window, cx)
        } else if sidebar_progress <= 0.0 && sidebar_settled {
            self.rail(true, switcher_inset, window, cx)
        } else {
            let title = self.header_title(cx);
            let moving_path = (self.switcher.visible && switcher_inset > 0.0)
                .then(|| display_path(&self.terminal_folder(cx)));
            let full = self.sidebar(false, switcher_inset, window, cx);
            let rail = self.rail(false, switcher_inset, window, cx);
            let on_project_menu: crate::sidebar::PointAction = {
                let workspace = workspace.clone();
                Rc::new(move |position, _window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.open_mode_menu(position, cx);
                    });
                })
            };
            let width = theme::SIDEBAR_RAIL_WIDTH
                + (theme::SIDEBAR_WIDTH - theme::SIDEBAR_RAIL_WIDTH) * sidebar_eased
                + switcher_inset;
            let moving_logo = crate::sidebar::moving_header(
                sidebar_progress,
                title,
                None,
                moving_path,
                width,
                crate::sidebar::logo_size_for_inset(switcher_inset),
                on_project_menu,
            );
            div()
                .id("sidebar-motion")
                .relative()
                .w(px(width))
                .h_full()
                .flex_shrink_0()
                .overflow_hidden()
                .child(
                    div()
                        .id("sidebar-motion-full")
                        .absolute()
                        .left(px(0.0))
                        .top(px(0.0))
                        .w(px(theme::SIDEBAR_WIDTH + switcher_inset))
                        .h_full()
                        .opacity(sidebar_progress)
                        .child(full),
                )
                .child(
                    div()
                        .id("sidebar-motion-rail")
                        .absolute()
                        .left(px(0.0))
                        .top(px(0.0))
                        .w(px(theme::SIDEBAR_RAIL_WIDTH + switcher_inset))
                        .h_full()
                        .opacity(1.0 - sidebar_progress)
                        .child(rail),
                )
                .child(moving_logo)
                .into_any_element()
        }
    }

    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let status_entries: Vec<crate::status_bar::StatusEntry> = self
            .plugins
            .state
            .status_items()
            .into_iter()
            .map(|(plugin, item)| crate::status_bar::StatusEntry { plugin, item })
            .collect();
        if status_entries.is_empty() {
            None
        } else {
            let workspace = cx.entity();
            let on_status: crate::status_bar::StatusCommand =
                Rc::new(move |plugin, command, window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        workspace.dispatch_plugin_command(
                            plugin,
                            command,
                            serde_json::json!({}),
                            window,
                            cx,
                        );
                    });
                });
            Some(crate::status_bar::status_bar(status_entries, on_status))
        }
    }
}
