//! The folded sidebar's rail: the project mark and one icon per space, with the same
//! activation, menus, and drag targets as the expanded rows.

use super::super::*;
use crate::sidebar::SpaceSelect;

impl Workspace {
    /// The folded sidebar's strip: the project mark and one icon per space. The mark opens the
    /// same mode menu as the expanded header's project button; a space icon activates that space
    /// and right-click opens its menu, as the expanded row does. The connected remote spaces
    /// follow the local ones, below a separator. The unfold button stays in the tab strip.
    pub(in crate::workspace) fn rail(
        &mut self,
        show_logo: bool,
        left_inset: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = self.header_title(cx);
        self.watch_terminal_spaces(cx);
        let rows = self.space_rows(cx);
        let terminal_rows = self.terminal_space_rows(cx);
        let active_terminal = self.borrowed_terminal_index(cx);
        let remote_rows = self.remote_space_rows(cx);
        let active = self.sidebar_active();
        let workspace = cx.entity();
        let on_select = Rc::new(
            move |index: usize, shift: bool, window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    if shift {
                        workspace.shift_space_click(index, window, cx);
                    } else {
                        workspace.select_space(index, window, cx);
                    }
                });
            },
        );
        let workspace = cx.entity();
        let on_context = Rc::new(
            move |index: usize, position: Point<Pixels>, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_space_menu(index, position, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_terminal_select: SpaceSelect = Rc::new(
            move |index: usize, shift: bool, window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    if shift {
                        workspace.shift_terminal_space_click(index, window, cx);
                    } else {
                        workspace.select_terminal_space(index, window, cx);
                    }
                });
            },
        );
        let workspace = cx.entity();
        let on_terminal_context = Rc::new(
            move |index: usize, position: Point<Pixels>, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_terminal_space_menu(index, position, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_remote_select: RemoteSpaceSelect = Rc::new(
            move |index: usize, shift: bool, window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    if shift {
                        workspace.shift_space_click(index, window, cx);
                    } else {
                        workspace.select_space(index, window, cx);
                    }
                });
            },
        );
        let workspace = cx.entity();
        let on_remote_context = Rc::new(
            move |index: usize, position: Point<Pixels>, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_remote_space_menu(index, position, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_pane_drop = Rc::new(
            move |drag: &PaneDrag, index: usize, window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.move_pane_to_space(drag, index, window, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_tab_drop = Rc::new(
            move |drag: &crate::tab_strip::TabDrag,
                  index: usize,
                  window: &mut Window,
                  cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.move_tab_to_space(drag, index, window, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_pane_hover = Rc::new(
            move |index: Option<usize>, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.pane_space_drag_hover(index, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_new_space: NewSpaceAction = Rc::new(
            move |kind: NewSpaceKind, window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| workspace.new_space(kind, window, cx));
            },
        );
        let workspace = cx.entity();
        let on_remotes_menu: RemotesMenu = Rc::new(
            move |position: Point<Pixels>, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_remotes_menu(position, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_project_menu = Rc::new(
            move |position: Point<Pixels>, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| workspace.open_mode_menu(position, cx));
            },
        );
        let workspace = cx.entity();
        let on_settings = Rc::new(move |window: &mut Window, cx: &mut App| {
            workspace.update(cx, |workspace, cx| workspace.open_settings(window, cx));
        });
        sidebar::rail(
            sidebar::RailProps {
                title,
                title_mark: None,
                rows,
                terminal_rows,
                remote_rows,
                active,
                active_terminal,
                focus: self.tabs.sidebar_focus,
                pane_target: self.tabs.pane_space_target,
                show_logo,
                left_inset,
            },
            sidebar::RailActions {
                on_select,
                on_context,
                on_terminal_select,
                on_terminal_context,
                on_remote_select,
                on_remote_context,
                on_pane_drop,
                on_tab_drop,
                on_pane_hover,
                on_new_space,
                on_remotes_menu,
                on_project_menu,
                on_settings,
            },
            window,
            cx,
        )
    }
}
