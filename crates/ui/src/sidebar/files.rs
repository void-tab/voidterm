//! The sidebar's file tree: its section header, rows, and the props the workspace hands
//! the sidebar for the focused space's directory.

use super::*;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Icon, IconName};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ElementId, Entity, IntoElement, KeyDownEvent, MouseButton, ScrollHandle,
    SharedString, Window, div, px,
};

use crate::theme::{self, color};

use super::menus::group_header;

/// How far one level of the tree sits to the right.
const TREE_INDENT: f32 = 12.0;

/// Where the tree's first level starts, so its names line up with the section's label.
const TREE_BASE_INDENT: f32 = 10.0;

/// A file's working-tree state, as the tree paints it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileChange {
    /// A tracked file with edits.
    Modified,
    /// A newly staged file.
    Added,
    /// A file git has never seen.
    Untracked,
    /// A tracked file removed from the working tree.
    Deleted,
    /// A file moved or renamed.
    Renamed,
    /// A merge conflict.
    Conflict,
}

impl FileChange {
    /// The one-letter mark shown beside the name.
    pub(crate) fn letter(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added | Self::Untracked => "A",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Conflict => "!",
        }
    }

    /// How one state outranks another when a directory rolls its children up.
    pub(crate) fn rank(self) -> u8 {
        match self {
            Self::Conflict => 5,
            Self::Modified => 4,
            Self::Added | Self::Untracked => 3,
            Self::Deleted => 2,
            Self::Renamed => 1,
        }
    }
}

/// The file tree in the sidebar: the directory the focused space points at, and what is open
/// under it.
pub(crate) struct FileTreeProps {
    /// The directory the tree shows, named as the user sees it.
    pub root: String,
    /// The directory's path on disk, for drops onto the section header.
    pub root_path: PathBuf,
    /// The rows, in order.
    ///
    /// The rows are shared: the sidebar draws them on every frame, and the tree
    /// only reads them again when the tree changes.
    pub rows: Rc<Vec<FileTreeRow>>,
    /// Whether the section is folded.
    pub collapsed: bool,
    /// The file open in the active tab, if any.
    pub active: Option<PathBuf>,
    /// The entries cut for a later paste, dimmed until the cut finishes.
    pub cut: Rc<HashSet<PathBuf>>,
    /// The rows selected in the tree.
    pub selected: Rc<HashSet<PathBuf>>,
    /// The row the keyboard cursor sits on.
    pub cursor: Option<PathBuf>,
    /// Whether the tree holds the keyboard.
    pub focused: bool,
    /// Whether the tree is showing ignored files.
    pub show_ignored: bool,
    /// The active filter text, when the filter is open.
    pub filter: String,
    /// The filter input, when the filter bar is showing.
    pub filter_input: Option<Entity<InputState>>,
    /// The directory a dragged tree entry is over.
    pub drop_target: Option<PathBuf>,
    /// The row to scroll into view on this frame.
    pub reveal: Option<PathBuf>,
    /// The sidebar's scroll handle, so a revealed row can be brought into view.
    pub scroll: ScrollHandle,
}

/// One row in the file tree.
#[derive(Clone)]
pub(crate) struct FileTreeRow {
    pub path: PathBuf,
    pub name: String,
    /// How deep the row sits under the root.
    pub depth: usize,
    pub is_dir: bool,
    /// Whether the file holds bytes an editor cannot show.
    pub is_binary: bool,
    /// Whether the directory is open.
    pub expanded: bool,
    /// Whether git ignores the entry.
    pub is_ignored: bool,
    /// The working-tree state git reports, rolled up for directories.
    pub change: Option<FileChange>,
}

/// Fold or unfold the file tree's section.
pub(crate) type FileTreeFold = Rc<dyn Fn(&mut Window, &mut App)>;
/// Open the file tree's section menu.
pub(crate) type FileTreeMenu = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
/// Open the context menu for one row in the tree.
pub(crate) type FileTreeRowMenu = Rc<dyn Fn(&Path, Point<Pixels>, &mut Window, &mut App)>;
/// Click a row; the flags are shift (range) and secondary (toggle selection).
pub(crate) type FileTreeAction = Rc<dyn Fn(&Path, bool, bool, &mut Window, &mut App)>;
/// Drop dragged tree entries on a row or the section header. `copy` is true while the
/// copy modifier is held.
pub(crate) type FileTreeDrop = Rc<dyn Fn(&Path, &[PathBuf], bool, &mut Window, &mut App)>;
/// Report the directory a dragged tree entry hovers, or `None` when it leaves.
pub(crate) type FileTreeHover = Rc<dyn Fn(Option<&Path>, &mut Window, &mut App)>;
/// Open or close the tree's filter bar.
pub(crate) type FileTreeFilterToggle = Rc<dyn Fn(&mut Window, &mut App)>;
/// Close the tree's filter bar and clear its text.
pub(crate) type FileTreeFilterClose = Rc<dyn Fn(&mut Window, &mut App)>;

/// The file tree's section: the header folds and unfolds the tree, the filter bar narrows
/// it, and the rows under it are the directories and files of the focused space's
/// directory.
#[allow(clippy::too_many_arguments)]
pub(super) fn files_group(
    props: FileTreeProps,
    on_fold: FileTreeFold,
    on_menu: FileTreeMenu,
    on_row_menu: FileTreeRowMenu,
    on_action: FileTreeAction,
    on_drop: FileTreeDrop,
    on_hover: FileTreeHover,
    on_filter: FileTreeFilterToggle,
    on_filter_close: FileTreeFilterClose,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let collapsed = props.collapsed;
    let mut rows = Vec::with_capacity(props.rows.len());
    for row in props.rows.iter() {
        rows.push(file_row(
            row,
            &props,
            on_row_menu.clone(),
            on_action.clone(),
            on_drop.clone(),
            on_hover.clone(),
            window,
            cx,
        ));
    }
    let root = props.root;
    let group_root = props.root_path.clone();
    let header_root = props.root_path.clone();
    let header_id = ElementId::from("files-header");
    let (hover, on_hover_header) = crate::primitives::hover_progress(&header_id, window, cx);
    let filter_active = !props.filter.is_empty();
    let header = group_header()
        .id(header_id)
        .cursor_pointer()
        .bg(color(theme::surface()).opacity(hover))
        .on_hover(on_hover_header)
        .on_click(move |_, window, cx| on_fold(window, cx))
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            on_menu(event.position, window, cx);
        })
        .on_drop::<crate::drag::TreeDrag>({
            let on_drop = on_drop.clone();
            move |drag, window, cx| {
                let copy = window.modifiers().control || window.modifiers().platform;
                on_drop(&header_root, &drag.paths, copy, window, cx);
            }
        })
        .child(
            div()
                .flex_shrink_0()
                .pr(px(8.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child("Files")
                .child(
                    Icon::new(if collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    })
                    .size(px(12.0))
                    .text_color(color(theme::dim())),
                ),
        )
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .min_w_0()
                        .text_ellipsis()
                        .text_size(px(theme::SMALL_SIZE))
                        .text_color(color(theme::dim()))
                        .child(root),
                )
                .child(
                    div()
                        .id("files-filter-button")
                        .flex_shrink_0()
                        .size(px(18.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .when(filter_active, |this| {
                            this.bg(color(theme::accent()).opacity(0.2))
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            on_filter(window, cx);
                        })
                        .child(Icon::new(IconName::Search).size(px(12.0)).text_color(color(
                            if filter_active {
                                theme::accent()
                            } else {
                                theme::dim()
                            },
                        ))),
                ),
        );
    let filter_row = props.filter_input.as_ref().map(|input| {
        let input = input.clone();
        let close = on_filter_close.clone();
        div()
            .px_2()
            .pb_1()
            .child(
                div()
                    .h(px(24.0))
                    .px_1()
                    .flex()
                    .items_center()
                    .rounded(px(4.0))
                    .bg(color(theme::surface()))
                    .border_1()
                    .border_color(color(theme::border()))
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            cx.stop_propagation();
                            close(window, cx);
                        }
                    })
                    .child(
                        Input::new(&input)
                            .appearance(false)
                            .bordered(false)
                            .w_full()
                            .h_full()
                            .text_size(px(theme::UI_SIZE)),
                    ),
            )
            .into_any_element()
    });
    div()
        .id("files-section")
        .flex()
        .flex_col()
        .pb_2()
        .on_drop::<crate::drag::TreeDrag>(move |drag, window, cx| {
            let copy = window.modifiers().control || window.modifiers().platform;
            on_drop(&group_root, &drag.paths, copy, window, cx);
        })
        .child(header)
        .children(filter_row)
        .when(!collapsed, |this| this.children(rows))
        .into_any_element()
}

/// One row in the file tree: a chevron for a directory, the kind's icon, and the name.
/// A file that holds bytes an editor cannot show says so, so the user knows before they open it.
#[allow(clippy::too_many_arguments)]
fn file_row(
    row: &FileTreeRow,
    props: &FileTreeProps,
    on_menu: FileTreeRowMenu,
    on_action: FileTreeAction,
    on_drop: FileTreeDrop,
    on_hover: FileTreeHover,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let active = props.active.as_deref() == Some(row.path.as_path());
    let is_cut = props.cut.contains(&row.path);
    let is_selected = props.selected.contains(&row.path);
    let is_cursor = props.cursor.as_deref() == Some(row.path.as_path());
    let is_drop_target = props.drop_target.as_deref() == Some(row.path.as_path());
    let tint = if (is_cursor && props.focused) || active {
        theme::accent()
    } else {
        theme::dim()
    };
    let change_tint = row.change.map(change_color);
    let name_tint = if let Some(tint) = change_tint {
        tint
    } else if active {
        theme::accent()
    } else if is_cut || row.is_ignored {
        theme::dim()
    } else if row.is_binary {
        theme::muted()
    } else {
        theme::text()
    };
    let path = row.path.clone();
    let menu_path = path.clone();
    let click_path = path.clone();
    let drag_paths: Vec<PathBuf> = if is_selected {
        let mut paths: Vec<PathBuf> = props
            .selected
            .iter()
            .filter(|path| path.as_path() != row.path.as_path())
            .cloned()
            .collect();
        paths.push(row.path.clone());
        paths
    } else {
        vec![row.path.clone()]
    };
    // A directory is a chevron and a folder; a file is the icon of its kind.
    let kind: Vec<AnyElement> = if row.is_dir {
        let chevron = if row.expanded {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        vec![
            Icon::new(chevron)
                .size(px(12.0))
                .text_color(color(tint))
                .into_any_element(),
            Icon::new(IconName::Folder)
                .size(px(12.0))
                .text_color(color(tint))
                .into_any_element(),
        ]
    } else {
        vec![
            Icon::new(crate::file_icon::file_icon(&row.path))
                .size(px(12.0))
                .text_color(color(tint))
                .into_any_element(),
        ]
    };
    let id = ElementId::from(SharedString::from(format!("tree-{}", path.display())));
    let selected_t = crate::primitives::prop_progress(&id, "selected", is_selected, window, cx);
    let (hover_t, on_mouse_hover) = crate::primitives::hover_progress(&id, window, cx);
    let cursor_t =
        crate::primitives::prop_progress(&id, "cursor", is_cursor && props.focused, window, cx);
    let reveal = props.reveal.as_deref() == Some(row.path.as_path());
    let anchor = reveal.then(|| gpui_kit::ScrollAnchor::for_handle(props.scroll.clone()));
    let drop_path = path.clone();
    let hover_path = path.clone();
    let hover_enter = on_hover.clone();
    let hover_leave = on_hover.clone();
    let row_el = div()
        .id(id)
        .h(px(TREE_ROW_HEIGHT))
        .pr_2()
        .pl(px(TREE_BASE_INDENT + row.depth as f32 * TREE_INDENT))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(color(theme::accent()).opacity(cursor_t))
        .cursor_pointer()
        .bg(color(theme::surface_hover()).opacity(
            selected_t
                .max(if is_drop_target { 0.6 } else { 0.0 })
                .max(hover_t),
        ))
        .on_hover(on_mouse_hover)
        .on_click(move |event, window, cx| {
            let modifiers = event.modifiers();
            on_action(
                &click_path,
                modifiers.shift,
                modifiers.control || modifiers.platform,
                window,
                cx,
            );
        })
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            on_menu(&menu_path, event.position, window, cx);
        })
        .on_drag(
            crate::drag::TreeDrag { paths: drag_paths },
            move |_, offset, _, cx| {
                cx.new(|_| crate::drag::DragGhost {
                    title: "Move".into(),
                    cursor_offset: offset,
                })
            },
        )
        .on_drop::<crate::drag::TreeDrag>(move |drag, window, cx| {
            let copy = window.modifiers().control || window.modifiers().platform;
            on_drop(&drop_path, &drag.paths, copy, window, cx);
        })
        .on_drag_move::<crate::drag::TreeDrag>(move |event, window, cx| {
            if event.bounds.contains(&event.event.position) {
                hover_enter(Some(&hover_path), window, cx);
            } else {
                hover_leave(None, window, cx);
            }
        })
        .children(kind)
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .id(SharedString::from(format!("tree-name-{}", path.display())))
                        .min_w_0()
                        .text_ellipsis()
                        .text_size(px(theme::UI_SIZE))
                        .text_color(color(name_tint))
                        .when(row.is_ignored && props.show_ignored, |this| {
                            this.opacity(0.55)
                        })
                        .child(row.name.clone())
                        .test_support(),
                )
                .when_some(row.change, |this, change| {
                    this.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(theme::SMALL_SIZE))
                            .text_color(color(change_color(change)))
                            .child(change.letter()),
                    )
                })
                .when(row.is_binary, |this| {
                    this.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(theme::SMALL_SIZE))
                            .text_color(color(theme::dim()))
                            .child("bin"),
                    )
                }),
        );
    let row_el = match anchor {
        Some(anchor) => {
            anchor.scroll_to(window, cx);
            row_el.anchor_scroll(Some(anchor))
        }
        None => row_el.anchor_scroll(None),
    };
    row_el.into_any_element()
}

/// The color a git state paints its name and mark in.
pub(super) fn change_color(change: FileChange) -> u32 {
    match change {
        FileChange::Modified => theme::busy(),
        FileChange::Added | FileChange::Untracked => theme::accent(),
        FileChange::Deleted | FileChange::Conflict => theme::error(),
        FileChange::Renamed => theme::doc_link(),
    }
}
