//! Split-tree rendering: the active tab content, pane tree recursion, dividers, and
//! per-leaf dispatch. The leaf implementations themselves live in `leaves`.

use super::super::tabs::split_key;
use super::*;

impl Workspace {
    /// The active tab's content, filling the window.
    pub(in crate::workspace) fn content(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Decide first: the tab borrow cannot live across the mutating builders below.
        let active = self.active_tab_of(self.spaces.active.unwrap_or(0), cx);
        let show = self
            .active_space_entry(cx)
            .and_then(|entry| entry.tabs.get(active))
            .map(|tab| (tab.root.clone(), tab.root.is_split()));

        match show {
            None => self.empty_state(cx).into_any_element(),
            Some((root, split)) => {
                let Some(space) = self.spaces.active else {
                    return div().into_any_element();
                };
                let tab = self.active_tab_of(space, cx);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(self.render_node(
                        &root,
                        NodePlace {
                            tab,
                            path: &[],
                            in_split: split,
                            edges: Edges::ALL,
                        },
                        window,
                        cx,
                    ))
                    .into_any_element()
            }
        }
    }

    /// The message the workspace shows when something went wrong.
    ///
    /// It sits above the panes, where the window's attention is, and a click takes
    /// it away.
    pub(super) fn error_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // A plugin failure is a workspace error too: crashes, refused commands, and
        // discovery problems arrive as `plugins.notice`, so the banner shows whichever
        // surfaced most recently instead of leaving notices invisible.
        let message = self
            .overlays
            .error
            .clone()
            .or_else(|| self.plugins.notice.clone())?;
        let workspace = cx.entity();
        Some(
            crate::primitives::enter_rise(
                "workspace-error-enter",
                div()
                    .id("workspace-error")
                    .mx(px(theme::PANEL_MARGIN))
                    .mb(px(theme::PANEL_MARGIN))
                    .px_3()
                    .py_2()
                    .rounded(px(theme::RADIUS))
                    .bg(color(theme::surface()))
                    .border_1()
                    .border_color(color(theme::error()))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .child(
                        Icon::new(IconName::CircleAlert)
                            .size(px(13.0))
                            .text_color(color(theme::error())),
                    )
                    .child(
                        div()
                            .min_w(px(0.0))
                            .text_size(px(theme::UI_SIZE))
                            .text_color(color(theme::text()))
                            .child(message),
                    )
                    .on_click(move |_, _, cx| {
                        workspace.update(cx, |workspace, cx| {
                            workspace.overlays.error = None;
                            workspace.plugins.notice = None;
                            cx.notify();
                        });
                    }),
                -crate::primitives::ENTER_TRAVEL,
            )
            .into_any_element(),
        )
    }

    fn render_node(
        &mut self,
        node: &PaneNode,
        place: NodePlace<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let NodePlace {
            tab,
            path,
            in_split,
            edges,
        } = place;
        match node {
            PaneNode::Leaf(pane) => {
                let focused = self
                    .focused_pane(window, cx)
                    .is_some_and(|focused| &focused == pane);
                let selected = matches!(
                    pane,
                    Pane::Terminal(terminal) if self.broadcast.contains(terminal)
                );
                let background = match pane {
                    Pane::Terminal(terminal) => Some(terminal.read(cx).background_color()),
                    _ => None,
                };
                self.render_leaf(
                    pane.clone(),
                    tab,
                    path,
                    LeafFlags {
                        in_split,
                        focused,
                        window_active: window.is_window_active(),
                        selected,
                        edges,
                        background,
                    },
                    window,
                    cx,
                )
            }
            PaneNode::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let mut first_path = path.to_vec();
                first_path.push(0);
                let mut second_path = path.to_vec();
                second_path.push(1);
                // A split cuts its two children off from the sides they no longer reach:
                // only the child still on the window's edge keeps that corner's arc.
                let (first_edges, second_edges) = match axis {
                    Axis::Horizontal => (
                        Edges {
                            east: false,
                            ..edges
                        },
                        Edges {
                            west: false,
                            ..edges
                        },
                    ),
                    Axis::Vertical => (
                        Edges {
                            south: false,
                            ..edges
                        },
                        Edges {
                            north: false,
                            ..edges
                        },
                    ),
                };
                let first = self.render_node(
                    first,
                    NodePlace {
                        tab,
                        path: &first_path,
                        in_split,
                        edges: first_edges,
                    },
                    window,
                    cx,
                );
                let second = self.render_node(
                    second,
                    NodePlace {
                        tab,
                        path: &second_path,
                        in_split,
                        edges: second_edges,
                    },
                    window,
                    cx,
                );
                let (a, b) = (*ratio, 1.0 - *ratio);
                let recorder = self.bounds_recorder(path, cx);
                let divider = self.divider(path, *axis, cx);
                match axis {
                    Axis::Horizontal => div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_row()
                        .child(recorder)
                        .child(
                            div()
                                .flex_grow(a)
                                .flex_basis(px(0.0))
                                .min_w_0()
                                .h_full()
                                .flex()
                                .flex_col()
                                .child(first),
                        )
                        .child(divider)
                        .child(
                            div()
                                .flex_grow(b)
                                .flex_basis(px(0.0))
                                .min_w_0()
                                .h_full()
                                .flex()
                                .flex_col()
                                .child(second),
                        )
                        .into_any_element(),
                    Axis::Vertical => div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .flex_col()
                        .child(recorder)
                        .child(
                            div()
                                .flex_grow(a)
                                .flex_basis(px(0.0))
                                .min_h_0()
                                .w_full()
                                .flex()
                                .flex_col()
                                .child(first),
                        )
                        .child(divider)
                        .child(
                            div()
                                .flex_grow(b)
                                .flex_basis(px(0.0))
                                .min_h_0()
                                .w_full()
                                .flex()
                                .flex_col()
                                .child(second),
                        )
                        .into_any_element(),
                }
            }
        }
    }

    /// A full-size canvas whose prepaint records the split's bounds for the drag handler.
    fn bounds_recorder(&mut self, path: &[usize], cx: &mut Context<Self>) -> AnyElement {
        let workspace = cx.entity();
        let path = path.to_vec();
        canvas(
            move |bounds, _, cx| {
                workspace.update(cx, |workspace, _| {
                    workspace.tabs.split_bounds.insert(path, bounds);
                });
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full()
        .into_any_element()
    }

    /// The seam between two panes: a 5 px hit zone around a hairline that lights up on hover.
    pub(in crate::workspace) fn divider(
        &mut self,
        path: &[usize],
        axis: Axis,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let workspace = cx.entity();
        let drag_path = path.to_vec();
        let dragging = self
            .tabs
            .split_drag
            .as_ref()
            .is_some_and(|drag| drag.path == drag_path);
        let line = color(if dragging {
            theme::muted()
        } else {
            theme::border()
        });
        let key = split_key(path);
        let hit = div()
            .id(key.clone())
            .group(key.clone())
            .relative()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
                // The terminal under the seam must not start a selection.
                cx.stop_propagation();
                workspace.update(cx, |workspace, cx| {
                    workspace.tabs.split_drag = Some(SplitDrag {
                        path: drag_path.clone(),
                        axis,
                    });
                    cx.notify();
                });
            });
        match axis {
            Axis::Horizontal => hit
                .w(px(DIVIDER_SIZE))
                .h_full()
                .cursor_col_resize()
                .child(
                    div()
                        .w(px(1.0))
                        .h_full()
                        .bg(line)
                        .group_hover(key, |style| style.bg(color(theme::muted()))),
                )
                .into_any_element(),
            Axis::Vertical => hit
                .h(px(DIVIDER_SIZE))
                .w_full()
                .cursor_row_resize()
                .child(
                    div()
                        .h(px(1.0))
                        .w_full()
                        .bg(line)
                        .group_hover(key, |style| style.bg(color(theme::muted()))),
                )
                .into_any_element(),
        }
    }

    /// One leaf of the split tree: a terminal grid or the space's document.
    fn render_leaf(
        &mut self,
        pane: Pane,
        tab: usize,
        path: &[usize],
        leaf: LeafFlags,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match pane {
            Pane::Terminal(terminal) => self.pane(terminal, tab, path, leaf, cx),
            Pane::Quickshell(shell) => self.quickshell_leaf(shell, tab, path, leaf, window, cx),
            Pane::Document => self.document_leaf(tab, path, leaf, window, cx),
            Pane::Code(view) => self.code_leaf(view, tab, path, leaf, cx),
            Pane::Markdown(view) => self.markdown_leaf(view, tab, path, leaf, window, cx),
            Pane::Media(view) => self.media_leaf(view, tab, path, leaf, cx),
            Pane::Plugin {
                plugin,
                pane,
                title,
                icon,
            } => self.plugin_leaf(
                PluginLeaf {
                    plugin,
                    pane,
                    title,
                    icon,
                },
                tab,
                path,
                leaf,
                cx,
            ),
        }
    }
}
