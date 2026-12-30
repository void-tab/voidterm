//! Sidebar callbacks: the space, remote, file-tree, and plugin closures the expanded
//! sidebar and its folded rail dispatch through, each forwarding into a `Workspace` method.

use super::super::*;
use super::{SidebarExtraActions, SidebarSpaceActions};
use crate::sidebar::SpaceSelect;

impl Workspace {
    pub(super) fn sidebar_space_actions(&self, cx: &mut Context<Self>) -> SidebarSpaceActions {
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
        let on_move = Rc::new(
            move |from: usize, to: usize, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| workspace.move_space(from, to, cx));
            },
        );
        let workspace = cx.entity();
        let on_hover = Rc::new(
            move |hover: DragHover, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| workspace.space_drag_hover(hover, cx));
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
        let on_add_hover = Rc::new(move |hovered: bool, _window: &mut Window, cx: &mut App| {
            workspace.update(cx, |workspace, cx| {
                if workspace.overlays.add_hovered != hovered {
                    workspace.overlays.add_hovered = hovered;
                    cx.notify();
                }
            });
        });
        let workspace = cx.entity();
        let on_add_menu_hover =
            Rc::new(move |hovered: bool, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    if workspace.overlays.add_menu_hovered != hovered {
                        workspace.overlays.add_menu_hovered = hovered;
                        cx.notify();
                    }
                });
            });
        let workspace = cx.entity();
        let on_add_menu = Rc::new(move |_window: &mut Window, cx: &mut App| {
            workspace.update(cx, |workspace, cx| {
                // The right click lands on the button, so the menu opens like a hover does.
                workspace.overlays.add_hovered = true;
                cx.notify();
            });
        });
        let workspace = cx.entity();
        let on_project_menu = Rc::new(
            move |position: Point<Pixels>, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| workspace.open_mode_menu(position, cx));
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
        let on_settings = Rc::new(move |window: &mut Window, cx: &mut App| {
            workspace.update(cx, |workspace, cx| workspace.open_settings(window, cx));
        });
        SidebarSpaceActions {
            on_select,
            on_context,
            on_terminal_select,
            on_terminal_context,
            on_move,
            on_hover,
            on_pane_drop,
            on_tab_drop,
            on_pane_hover,
            on_new_space,
            on_add_hover,
            on_add_menu_hover,
            on_add_menu,
            on_project_menu,
            on_settings,
        }
    }

    pub(super) fn sidebar_extra_actions(&self, cx: &mut Context<Self>) -> SidebarExtraActions {
        let workspace = cx.entity();
        let on_remote_space_select: RemoteSpaceSelect = Rc::new(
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
        let on_remotes_menu: RemotesMenu = Rc::new(
            move |position: Point<Pixels>, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_remotes_menu(position, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_files_fold: sidebar::FileTreeFold =
            Rc::new(move |_window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| workspace.toggle_file_tree(cx));
            });
        let workspace = cx.entity();
        let on_files_menu: sidebar::FileTreeMenu = Rc::new(
            move |position: Point<Pixels>, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_tree_menu(position, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_file_menu: sidebar::FileTreeRowMenu = Rc::new(
            move |path: &Path, position: Point<Pixels>, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_tree_row_menu(path, position, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_file_action: sidebar::FileTreeAction = Rc::new(
            move |path: &Path, shift: bool, toggle: bool, window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.tree_row_clicked(path, shift, toggle, window, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_file_drop: sidebar::FileTreeDrop = Rc::new(
            move |target: &Path,
                  paths: &[PathBuf],
                  copy: bool,
                  _window: &mut Window,
                  cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.drop_tree_paths(target, paths, copy, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_file_hover: sidebar::FileTreeHover = Rc::new(
            move |target: Option<&Path>, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.tree_drop_hover(target, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_files_filter: sidebar::FileTreeFilterToggle =
            Rc::new(move |window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.toggle_tree_filter(window, cx);
                });
            });
        let workspace = cx.entity();
        let on_files_filter_close: sidebar::FileTreeFilterClose =
            Rc::new(move |window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.close_tree_filter(window, cx);
                });
            });
        let workspace = cx.entity();
        let on_plugin_command: sidebar::PluginCommand = Rc::new(
            move |plugin: PluginId, command: CommandId, window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.dispatch_plugin_command(
                        plugin,
                        command,
                        serde_json::Value::Null,
                        window,
                        cx,
                    );
                });
            },
        );
        let workspace = cx.entity();
        let on_plugin_pane_close: sidebar::SidebarPaneClose = Rc::new(
            move |plugin: PluginId, pane: String, window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.close_plugin_pane(plugin, pane, window, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_plugin_pane_add: sidebar::SidebarPaneAdd = Rc::new(
            move |plugin: PluginId, command: CommandId, window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.dispatch_plugin_command(
                        plugin,
                        command,
                        serde_json::Value::Null,
                        window,
                        cx,
                    );
                });
            },
        );
        SidebarExtraActions {
            on_remote_space_select,
            on_remote_context,
            on_remotes_menu,
            on_files_fold,
            on_files_menu,
            on_file_menu,
            on_file_action,
            on_file_drop,
            on_file_hover,
            on_files_filter,
            on_files_filter_close,
            on_plugin_command,
            on_plugin_pane_close,
            on_plugin_pane_add,
        }
    }
}
