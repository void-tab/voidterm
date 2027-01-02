//! The tab strip: the tabs of the active space, their drag/drop and rename state, and the
//! page background a terminal-only tab reports.

use super::super::*;

/// The background an active tab's page paints, when every pane in it is a terminal
/// sharing that background. A tab with any other pane keeps the theme's content color.
fn tab_background(tab: &Tab, cx: &App) -> Option<Hsla> {
    let panes = tab.panes();
    let mut background = None;
    for pane in panes {
        let Pane::Terminal(terminal) = pane else {
            return None;
        };
        let fill = terminal.read(cx).background_color();
        match background {
            Some(existing) if existing != fill => return None,
            _ => background = Some(fill),
        }
    }
    background
}

impl Workspace {
    pub(in crate::workspace) fn tab_strip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // A tab that changes is a tab the strip must show: the strip scrolls, so
        // the active tab is brought into view.
        let active = self
            .spaces
            .active
            .map(|space| (space, self.active_tab_of(space, cx)));
        if active != self.tabs.revealed {
            self.tabs.revealed = active;
            self.tabs.reveal = active;
        }
        self.reveal_active_tab();
        let shown = self
            .spaces
            .active
            .map(|space| self.active_tab_of(space, cx));
        let broadcast = self.broadcast.clone();
        let tabs: Vec<TabItem> = self
            .active_space_entry(cx)
            .map(|entry| {
                let document_title = SharedString::from(entry.name().to_owned());
                entry
                    .tabs
                    .iter()
                    .enumerate()
                    .map(|(index, tab)| {
                        let background = tab_background(tab, cx);
                        TabItem {
                            index,
                            title: if tab.is_document() {
                                document_title.clone()
                            } else {
                                tab.title(cx)
                            },
                            active: Some(index) == shown,
                            focused: self.tabs.focus && Some(index) == shown,
                            strip_focused: self.tabs.focus,
                            preview: tab.is_preview(cx),
                            modified: tab.is_modified(cx),
                            conflict: tab.has_conflict(cx),
                            kind: if tab.is_document()
                                || tab
                                    .markdown_view()
                                    .is_some_and(|view| view.read(cx).is_note())
                            {
                                TabKind::Document
                            } else if tab.is_plugin() {
                                TabKind::Plugin
                            } else if tab.is_audio(cx) {
                                TabKind::Audio
                            } else if tab.is_media() {
                                TabKind::Media
                            } else if tab.is_code() || tab.is_markdown() {
                                TabKind::Code
                            } else {
                                TabKind::Terminal
                            },
                            swatch: entry.swatch(),
                            closable: !tab.contains_document(),
                            status: tab.status,
                            selected: self.tabs.selected.contains(&index)
                                || tab
                                    .terminals()
                                    .iter()
                                    .any(|terminal| broadcast.contains(terminal)),
                            background,
                            elevated: tab.elevated(cx),
                            rename: self
                                .tabs
                                .renaming
                                .as_ref()
                                .filter(|rename| {
                                    Some(rename.space) == self.spaces.active && rename.tab == index
                                })
                                .map(|rename| rename.input.clone()),
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        let workspace = cx.entity();
        let on_select = Rc::new(
            move |index: usize, shift: bool, window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    if shift {
                        workspace.shift_tab_click(index, window, cx);
                        return;
                    }
                    let Some(space) = workspace.spaces.active else {
                        return;
                    };
                    let keep_tabs = workspace.tabs.focus;
                    workspace.spaces.set.update(cx, |spaces, _| {
                        if let Some(tab) = spaces
                            .get_mut(space)
                            .and_then(|entry| entry.tabs.get_mut(index))
                        {
                            tab.status = None;
                        }
                    });
                    workspace.select_tab(index, window, cx);
                    if keep_tabs {
                        workspace.tabs.focus = true;
                        workspace.focus.focus(window, cx);
                        cx.notify();
                    }
                });
            },
        );
        let workspace = cx.entity();
        let on_close = Rc::new(move |index: usize, window: &mut Window, cx: &mut App| {
            workspace.update(cx, |workspace, cx| {
                workspace.close_tab(index, window, cx);
            });
        });
        let workspace = cx.entity();
        let on_pin = Rc::new(move |index: usize, _window: &mut Window, cx: &mut App| {
            workspace.update(cx, |workspace, cx| {
                workspace.pin_tab(index, cx);
            });
        });
        let workspace = cx.entity();
        let on_new = Rc::new(move |window: &mut Window, cx: &mut App| {
            workspace.update(cx, |workspace, cx| workspace.new_tab_click(window, cx));
        });
        let workspace = cx.entity();
        let on_new_menu = Rc::new(move |_window: &mut Window, cx: &mut App| {
            workspace.update(cx, |workspace, cx| workspace.open_new_tab_menu(cx));
        });
        let workspace = cx.entity();
        let on_new_kind = Rc::new(move |kind: NewTabKind, window: &mut Window, cx: &mut App| {
            workspace.update(cx, |workspace, cx| workspace.pick_new_tab(kind, window, cx));
        });
        let workspace = cx.entity();
        let on_new_hover = Rc::new(move |hovered: bool, _window: &mut Window, cx: &mut App| {
            workspace.update(cx, |workspace, cx| workspace.new_tab_hover(hovered, cx));
        });
        let workspace = cx.entity();
        let on_toggle_sidebar = Rc::new(move |_: &mut Window, cx: &mut App| {
            workspace.update(cx, |workspace, cx| {
                workspace.sidebar_visible = !workspace.sidebar_visible;
                cx.notify();
            });
        });
        let workspace = cx.entity();
        let on_move = Rc::new(
            move |from: usize, to: usize, window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| workspace.move_tab(from, to, window, cx));
            },
        );
        let workspace = cx.entity();
        let on_hover = Rc::new(
            move |hover: DragHover, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| workspace.tab_drag_hover(hover, cx));
            },
        );
        let workspace = cx.entity();
        let on_pane_drop = Rc::new(
            move |drag: &PaneDrag, slot: Option<DropSlot>, window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.unsplit_pane(drag, slot, window, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_context = Rc::new(
            move |index: usize, position: Point<Pixels>, _window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_tab_menu(index, position, cx);
                });
            },
        );
        let workspace = cx.entity();
        let on_rename_cancel = Rc::new(move |window: &mut Window, cx: &mut App| {
            workspace.update(cx, |workspace, cx| workspace.cancel_rename(window, cx));
        });
        let workspace = cx.entity();
        let on_drag_start = Rc::new(move |index: usize, _window: &mut Window, cx: &mut App| {
            workspace.update(cx, |workspace, cx| {
                workspace.tab_drag_started(index, cx);
            });
        });
        let marker = match self.tabs.drop_mark {
            Some(DropMark::Tab(slot)) => Some(slot),
            _ => None,
        };
        tab_strip::tab_strip(
            tabs,
            marker,
            &self.tabs.scroll,
            tab_strip::TabStripActions {
                on_select,
                on_close,
                on_pin,
                new_tab: tab_strip::NewTabSlot {
                    open: self.tabs.new_tab_open,
                    can_note: self.project.is_some(),
                    on_new,
                    on_menu: on_new_menu,
                    on_kind: on_new_kind,
                    on_hover: on_new_hover,
                },
                on_toggle_sidebar,
                on_move,
                on_hover,
                on_pane_drop,
                on_context,
                on_rename_cancel,
                on_drag_start,
            },
            window,
            cx,
        )
    }
}
