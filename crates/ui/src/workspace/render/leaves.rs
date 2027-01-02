//! Leaf builders: terminals, documents, code/markdown/media panes, plugin and
//! quickshell shells, their headers, focus frames, and split drop targets.

use super::*;

/// Opacity of the focused pane's ring when the window does not have the keyboard.
const INACTIVE_RING_OPACITY: f32 = 0.35;

impl Workspace {
    /// The callback the note uses to open a quickshell's menu.
    ///
    /// The quickshell in the note is the window's, and so is its menu: the
    /// note asks the window to open it.
    fn quickshell_menu(
        &self,
        space: usize,
        cx: &Context<Self>,
    ) -> crate::document_pane::QuickshellMenu {
        self.quickshell_menu_for(space, quickshell::QuickshellTarget::Master, cx)
    }

    /// The callback a Markdown pane uses to open a quickshell's menu.
    fn quickshell_menu_for(
        &self,
        space: usize,
        target: quickshell::QuickshellTarget,
        cx: &Context<Self>,
    ) -> crate::document_pane::QuickshellMenu {
        let workspace = cx.entity();
        Arc::new(move |block, position, cx| {
            let target = target.clone();
            workspace.update(cx, |workspace, cx| {
                workspace.open_quickshell_menu_for(space, target, block, position, cx);
            });
        })
    }

    /// One quickshell pane: the shell, under a header that names it.
    ///
    /// A quickshell in a tab is a shell in a pane: the grid takes the whole
    /// pane and the wheel moves through its history. The header says what the
    /// surface is and how to settle it.
    pub(super) fn quickshell_leaf(
        &mut self,
        shell: Entity<crate::terminal_view::quickshell::Quickshell>,
        tab: usize,
        path: &[usize],
        leaf: LeafFlags,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // A quickshell that just opened in a tab wants the keyboard: the user
        // types the command in it. The switcher keeps the keyboard while it is
        // open, so the shell waits for the next frame after the panel closes.
        if shell.read(cx).wants_focus() && !self.switcher.visible {
            shell.update(cx, |shell, _| shell.take_focus());
            shell.read(cx).focus_handle(cx).focus(window, cx);
        }
        let label = shell.read(cx).label();
        let header = self.pane_header(
            tab,
            path,
            true,
            HeaderDetails {
                icon: ">_".into_any_element(),
                title: SharedString::from("quickshell"),
                meta: SharedString::from(label),
                branch: None,
                hint: Some(SharedString::from("esc to settle")),
                hint_accent: false,
                terminal: None,
            },
            cx,
        );
        let body = div().flex_1().min_h_0().child(shell).into_any_element();
        self.pane_frame(vec![header, body], tab, path, leaf, cx)
    }

    /// One plugin pane: the plugin's view under the same header its siblings wear, so it drags
    /// and drops like any other leaf.
    pub(super) fn plugin_leaf(
        &mut self,
        spec: PluginLeaf,
        tab: usize,
        path: &[usize],
        leaf: LeafFlags,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let PluginLeaf {
            plugin,
            pane,
            title,
            icon,
        } = spec;
        let header = self.pane_header(
            tab,
            path,
            true,
            HeaderDetails {
                icon: Icon::new(icon.unwrap_or(IconName::Puzzle))
                    .size(px(12.0))
                    .text_color(color(theme::dim()))
                    .into_any_element(),
                title,
                meta: SharedString::from(plugin.to_string()),
                branch: None,
                hint: None,
                hint_accent: false,
                terminal: None,
            },
            cx,
        );
        let body = match self.plugin_view(&plugin, &pane) {
            Some(view) => div().flex_1().min_h_0().child(view).into_any_element(),
            None => div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.0))
                .text_color(color(theme::dim()))
                .child(SharedString::from(format!(
                    "Plugin pane {pane} disconnected"
                )))
                .into_any_element(),
        };
        self.pane_frame(vec![header, body], tab, path, leaf, cx)
    }

    /// One terminal pane. A split pane has a header above the grid; a whole-tab
    /// terminal goes without, since the tab strip already names it.
    pub(super) fn pane(
        &mut self,
        terminal: Entity<TerminalView>,
        tab: usize,
        path: &[usize],
        leaf: LeafFlags,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let LeafFlags { in_split, .. } = leaf;
        let workspace = cx.entity();
        // A whole-tab terminal needs no header: the tab strip already names it, and the
        // cwd and branch would only repeat what the prompt shows. A split pane keeps the
        // header so it can be told apart, dragged out, and selected for shared input.
        let header = if in_split {
            let title = terminal.read(cx).tab_title();
            let (meta, branch) = if let Some(host) =
                terminal.read(cx).remote_host().map(str::to_owned)
            {
                let remote_cwd = terminal.read(cx).remote_cwd();
                let branch = self.remote_branch(&host, remote_cwd.as_deref());
                let cwd = remote_cwd
                    .map(|cwd| format!("{host}: {cwd}"))
                    .unwrap_or(host);
                (SharedString::from(cwd), branch)
            } else {
                let cwd_path = terminal
                    .read(cx)
                    .cwd()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        self.spaces
                            .active
                            .map(|index| self.space_root(index, cx))
                            .unwrap_or_else(|| self.work_dir.clone())
                    });
                (
                    SharedString::from(display_path(&cwd_path)),
                    self.git_branch(&cwd_path),
                )
            };
            let selected = self.broadcast.contains(&terminal);
            let hint = if selected {
                Some(SharedString::from(if self.broadcast.is_sharing() {
                    "sharing input"
                } else {
                    "selected"
                }))
            } else {
                None
            };
            Some(self.pane_header(
                tab,
                path,
                true,
                HeaderDetails {
                    icon: ">_".into_any_element(),
                    title: SharedString::from(title),
                    meta,
                    branch,
                    hint,
                    hint_accent: selected,
                    terminal: Some(terminal.clone()),
                },
                cx,
            ))
        } else {
            None
        };
        let menu_terminal = terminal.clone();
        let drop_terminal = terminal.clone();
        let external_terminal = terminal.clone();
        let body = div()
            .flex_1()
            .min_h_0()
            .on_drop::<crate::drag::TreeDrag>(move |drag, _, cx| {
                let paths = drag.paths.clone();
                drop_terminal.update(cx, |terminal, cx| terminal.paste_paths(&paths, cx));
            })
            .on_drop::<gpui_kit::ExternalPaths>(move |paths, _, cx| {
                let paths = paths.paths().to_vec();
                external_terminal.update(cx, |terminal, cx| terminal.paste_paths(&paths, cx));
            })
            .on_mouse_down(
                MouseButton::Right,
                move |event: &gpui_kit::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let position = event.position;
                    let terminal = menu_terminal.clone();
                    workspace.update(cx, |workspace, cx| {
                        workspace.open_menu(position, terminal, cx);
                    });
                },
            )
            .child(terminal)
            .into_any_element();
        let mut children = Vec::new();
        children.extend(header);
        children.push(body);
        self.pane_frame(children, tab, path, leaf, cx)
    }

    /// The document pane. It keeps its bare page when it is the whole tab; inside a split it
    /// gains a header so it can be dragged back out.
    pub(super) fn document_leaf(
        &mut self,
        tab: usize,
        path: &[usize],
        leaf: LeafFlags,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let LeafFlags { in_split, .. } = leaf;
        let Some(space) = self.spaces.active else {
            return div().into_any_element();
        };
        let Some((editor, scroll)) = self.ensure_document(space, window, cx) else {
            return div().into_any_element();
        };
        self.sync_title_input(space, window, cx);
        let Some(document) = self.document(space, cx) else {
            return div().into_any_element();
        };
        let title = document.title.clone();
        let title_error = document.title_error.clone();
        let root = self.space_root(space, cx);
        let (focus, space_name) = {
            let Some(entry) = self.space(space, cx) else {
                return div().into_any_element();
            };
            let focus = entry
                .quickshells
                .shells
                .iter()
                .find(|(_, live)| live.wants_focus)
                .map(|(block, live)| (*block, live.shell.clone()));
            (focus, entry.name().to_owned())
        };
        // A note's file and its assets live in the project's data directory, not in the
        // working directory its terminals start in. Relative image URIs resolve beside
        // the note, where Insert > Image wrote them.
        let note_root = self
            .project
            .as_ref()
            .map(|project| project.data_dir.clone())
            .unwrap_or_else(|| root.clone());
        // A quickshell that just opened wants the keyboard: the user types
        // the command in it. The switcher keeps the keyboard while it is open.
        let find = self.find_overlay_for(&editor, cx);
        if !self.switcher.visible
            && let Some((block, shell)) = focus
        {
            self.spaces.set.update(cx, |spaces, _| {
                // Another window may have closed the space.
                if let Some(live) = spaces
                    .get_mut(space)
                    .and_then(|entry| entry.quickshells.shells.get_mut(&block))
                {
                    live.wants_focus = false;
                }
            });
            shell.read(cx).focus_handle(cx).focus(window, cx);
        }
        let page = document_pane(crate::document_pane::DocumentPaneProps {
            editor,
            scroller: scroll,
            title,
            title_error,
            snippets: self.snippets.clone(),
            root: &note_root,
            quickshells: self.quickshells(space, cx),
            quickshell_menu: self.quickshell_menu(space, cx),
            find,
        });
        let mut children = Vec::new();
        if in_split {
            let name = SharedString::from(space_name);
            let cwd = SharedString::from(display_path(&root));
            let branch = self.git_branch(&root);
            children.push(self.pane_header(
                tab,
                path,
                true,
                HeaderDetails {
                    icon: "TT".into_any_element(),
                    title: name,
                    meta: cwd,
                    branch,
                    hint: None,
                    hint_accent: false,
                    terminal: None,
                },
                cx,
            ));
        }
        children.push(page);
        self.pane_frame(children, tab, path, leaf, cx)
    }

    /// One code pane: the file's editor, under a header that names the file.
    ///
    /// The header is always there: a file's path is what says which file the
    /// editor holds, and the tab only carries its name.
    pub(super) fn code_leaf(
        &mut self,
        view: Entity<crate::code_view::CodeView>,
        tab: usize,
        path: &[usize],
        leaf: LeafFlags,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (name, meta) = {
            let view = view.read(cx);
            let directory = match &view.path {
                Some(path) => path
                    .parent()
                    .map(|parent| SharedString::from(display_path(parent)))
                    .unwrap_or_default(),
                None => SharedString::from(display_path(view.save_dir())),
            };
            // A file that could not be written says so in the header, where the
            // user is looking anyway.
            let meta = match &view.error {
                Some(error) => error.clone(),
                None => directory,
            };
            (view.name(), meta)
        };
        let header = self.pane_header(
            tab,
            path,
            true,
            HeaderDetails {
                icon: Icon::new(gpui_kit::assets::IconName::Code)
                    .size(px(12.0))
                    .text_color(color(theme::dim()))
                    .into_any_element(),
                title: name,
                meta,
                branch: None,
                hint: None,
                hint_accent: false,
                terminal: None,
            },
            cx,
        );
        let body = crate::code_pane::code_pane(&view, cx);
        self.pane_frame(vec![header, body], tab, path, leaf, cx)
    }

    /// One Markdown file pane: the note editor, or the raw source when the tab asks
    /// for it. Like the note space's page, the page fills the tab without a path
    /// header; inside a split it gains a header so it can be dragged back out.
    pub(super) fn markdown_leaf(
        &mut self,
        view: Entity<crate::markdown_view::MarkdownView>,
        tab: usize,
        path: &[usize],
        leaf: LeafFlags,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let LeafFlags { in_split, .. } = leaf;
        let Some(space) = self.spaces.active else {
            return div().into_any_element();
        };
        let (name, error, raw, editor, scroll, root, file_path) = {
            let view = view.read(cx);
            let raw = view.raw_view();
            let error = view
                .error()
                .or_else(|| raw.as_ref().and_then(|raw| raw.read(cx).error.clone()));
            (
                view.name(),
                error,
                raw,
                view.state.clone(),
                view.scroll.clone(),
                view.root().to_path_buf(),
                view.path.clone(),
            )
        };
        let body = match raw {
            Some(raw) => crate::code_pane::code_pane(&raw, cx),
            None => {
                let find = self.find_overlay_for(&editor, cx);
                let target = quickshell::QuickshellTarget::File(file_path.clone());
                let focus = self
                    .spaces
                    .set
                    .read(cx)
                    .get(space)
                    .and_then(|entry| entry.quickshells.files.get(&file_path))
                    .and_then(|shells| {
                        shells
                            .iter()
                            .find(|(_, live)| live.wants_focus)
                            .map(|(block, live)| (*block, live.shell.clone()))
                    });
                if !self.switcher.visible
                    && let Some((block, shell)) = focus
                {
                    self.spaces.set.update(cx, |spaces, _| {
                        if let Some(live) = spaces
                            .get_mut(space)
                            .and_then(|entry| entry.quickshells.files.get_mut(&file_path))
                            .and_then(|shells| shells.get_mut(&block))
                        {
                            live.wants_focus = false;
                        }
                    });
                    shell.read(cx).focus_handle(cx).focus(window, cx);
                }
                crate::document_pane::markdown_editor_pane(
                    crate::document_pane::MarkdownPaneProps {
                        editor,
                        scroller: scroll,
                        root: &root,
                        snippets: self.snippets.clone(),
                        quickshells: self.markdown_quickshells(space, &file_path, cx),
                        quickshell_menu: self.quickshell_menu_for(space, target, cx),
                        error: error.clone(),
                        find,
                    },
                )
            }
        };
        let mut children = Vec::new();
        if in_split {
            children.push(
                self.pane_header(
                    tab,
                    path,
                    true,
                    HeaderDetails {
                        icon: Icon::new(IconName::FileText)
                            .size(px(12.0))
                            .text_color(color(theme::dim()))
                            .into_any_element(),
                        title: name,
                        meta: error.unwrap_or_default(),
                        branch: None,
                        hint: None,
                        hint_accent: false,
                        terminal: None,
                    },
                    cx,
                ),
            );
        }
        children.push(body);
        self.pane_frame(children, tab, path, leaf, cx)
    }

    /// One media pane: the viewer under a header that names the file and its directory.
    pub(super) fn media_leaf(
        &mut self,
        view: Entity<crate::media::MediaView>,
        tab: usize,
        path: &[usize],
        leaf: LeafFlags,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let body = div().flex_1().min_h_0().child(view).into_any_element();
        self.pane_frame(vec![body], tab, path, leaf, cx)
    }

    /// A pane's header: icon, title, cwd, branch. Inside a split it drags the pane out.
    fn pane_header(
        &self,
        tab: usize,
        path: &[usize],
        draggable: bool,
        details: HeaderDetails,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let HeaderDetails {
            icon,
            title,
            meta,
            branch,
            hint,
            hint_accent,
            terminal,
        } = details;
        let mut header = div()
            .id(SharedString::from(format!("pane-header-{tab}-{path:?}")))
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px(px(16.0))
            .h(px(34.0))
            .text_size(px(13.5));
        {
            let workspace = cx.entity();
            let click_terminal = terminal.clone();
            header = header.on_mouse_down(
                MouseButton::Left,
                move |event: &MouseDownEvent, window, cx| {
                    if event.modifiers.shift {
                        if let Some(terminal) = click_terminal.clone() {
                            cx.stop_propagation();
                            let workspace = workspace.clone();
                            workspace.update(cx, |workspace, cx| {
                                workspace.shift_pane_click(&terminal, tab, window, cx);
                            });
                        }
                    } else {
                        let terminal = click_terminal.clone();
                        workspace.update(cx, |workspace, cx| {
                            workspace.normal_pane_click(terminal, window, cx);
                        });
                    }
                },
            );
        }
        if draggable {
            let drag_title = title.clone();
            let drag_path = path.to_vec();
            let space_id = self
                .spaces
                .active
                .and_then(|space| self.spaces.set.read(cx).get(space))
                .map(|entry| entry.id)
                .unwrap_or_default();
            header = header.on_drag(
                PaneDrag {
                    space_id,
                    tab,
                    path: drag_path,
                },
                move |_, offset, _, cx| {
                    cx.new(|_| DragGhost {
                        title: drag_title.clone(),
                        cursor_offset: offset,
                    })
                },
            );
        }
        header
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(color(theme::dim()))
                    .child(icon),
            )
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color(theme::text()))
                    .child(title),
            )
            .child(
                div()
                    .min_w_0()
                    .text_ellipsis()
                    .text_size(px(12.0))
                    .text_color(color(theme::dim()))
                    .child(meta),
            )
            .when_some(branch, |this, branch| {
                this.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(color(theme::dim()))
                        .child(format!("· {branch}")),
                )
            })
            // The hint sits at the far end of the header, away from the name.
            .when_some(hint, |this, hint| {
                this.child(div().flex_1()).child(
                    div()
                        .text_size(px(11.0))
                        .text_color(color(if hint_accent {
                            theme::accent()
                        } else {
                            theme::dim()
                        }))
                        .child(hint),
                )
            })
            .into_any_element()
    }

    /// Stack a pane's children, ring the focused pane inside a split, and make the pane a
    /// split target for dragged tabs.
    fn pane_frame(
        &mut self,
        children: Vec<AnyElement>,
        tab: usize,
        path: &[usize],
        leaf: LeafFlags,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let LeafFlags {
            in_split,
            focused,
            window_active,
            selected,
            edges,
            background,
        } = leaf;
        let radius = px(theme::PANEL_RADIUS);
        let frame = div()
            .relative()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            // A pane that reaches the panel's edge follows the panel's arc there: the ring
            // turns the corner instead of squaring it. At a split the corner stays square,
            // so the divider reads as one straight seam.
            .when(edges.north && edges.west, |this| this.rounded_tl(radius))
            .when(edges.north && edges.east, |this| this.rounded_tr(radius))
            .when(edges.south && edges.west, |this| this.rounded_bl(radius))
            .when(edges.south && edges.east, |this| this.rounded_br(radius))
            .when_some(background, |this, fill| this.bg(fill))
            // Every pane in a split reserves the ring's pixel, so moving focus between panes
            // recolors the border without resizing the grids inside them.
            .when(in_split, |this| {
                let accent = Hsla::from(color(theme::accent()));
                let ring = if focused && !window_active {
                    // The window is not taking keys: keep the focus ring visible, but faint.
                    accent.opacity(INACTIVE_RING_OPACITY)
                } else {
                    accent
                };
                this.border_1().border_color(if selected || focused {
                    ring
                } else {
                    Hsla::transparent_black()
                })
            })
            .children(children);
        let frame = self.pane_drop_target(frame, tab, path, cx);
        frame
            .children(self.pane_preview(tab, path))
            .into_any_element()
    }

    /// Report the drop side under a dragged tab and accept the drop.
    fn pane_drop_target<E: InteractiveElement>(
        &self,
        element: E,
        tab: usize,
        path: &[usize],
        cx: &mut Context<Self>,
    ) -> E {
        let move_workspace = cx.entity();
        let move_path = path.to_vec();
        let drop_workspace = cx.entity();
        let drop_path = path.to_vec();
        element
            .on_drag_move::<TabDrag>(move |event, _, cx| {
                let source = event
                    .dragged_item()
                    .downcast_ref::<TabDrag>()
                    .map(|d| d.index);
                let bounds = event.bounds;
                let position = event.event.position;
                move_workspace.update(cx, |workspace, cx| {
                    workspace.pane_drag_hover(tab, &move_path, bounds, position, source, cx);
                });
            })
            .on_drop::<TabDrag>(move |drag, window, cx| {
                drop_workspace.update(cx, |workspace, cx| {
                    if workspace
                        .tabs
                        .pane_drop
                        .as_ref()
                        .is_some_and(|drop| drop.tab == tab && drop.path == drop_path)
                    {
                        workspace.drop_tab_on_pane(drag.index, window, cx);
                    }
                });
            })
    }

    /// The outline of the half the dragged tab would occupy.
    fn pane_preview(&self, tab: usize, path: &[usize]) -> Option<AnyElement> {
        let drop = self.tabs.pane_drop.as_ref()?;
        if drop.tab != tab || drop.path != path {
            return None;
        }
        let mut fill = color(theme::accent());
        fill.a = 0.1;
        let mut mark = div()
            .absolute()
            .rounded(px(3.0))
            .border_2()
            .border_color(color(theme::accent()))
            .bg(fill);
        match drop.axis {
            Axis::Horizontal => {
                mark = mark.top_0().bottom_0().w(relative(0.5));
                mark = if drop.before {
                    mark.left_0()
                } else {
                    mark.right_0()
                };
            }
            Axis::Vertical => {
                mark = mark.left_0().right_0().h(relative(0.5));
                mark = if drop.before {
                    mark.top_0()
                } else {
                    mark.bottom_0()
                };
            }
        }
        Some(mark.into_any_element())
    }
}
