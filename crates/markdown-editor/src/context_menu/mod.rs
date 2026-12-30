//! The editor's right-click context menu, in Obsidian's shape: history and
//! clipboard first, then Format / Paragraph / Insert / Table submenus.
//!
//! The editor keeps focus while the menu is open (menus never take the caret
//! or the selection away); a right click outside the current selection moves
//! the caret to the pointer first, as Obsidian does.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{Bounds, ClipboardItem, Context, Hsla, Pixels, Point, px};
use gpui_kit::assets::IconName;

use crate::{BlockEditorState, BlockKind, BlockSelection, EditorCommand, MarkKind, TableEdit};

mod render;
mod rows;
mod submenus;

pub(crate) use render::render_context_menu;
pub(crate) use rows::{RowSpec, action_row, render_row};

/// The submenus the root menu can open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Submenu {
    Format,
    Paragraph,
    Insert,
    Table,
}

/// One runnable menu entry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ContextAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    PastePlain,
    SelectAll,
    CopyCode,
    RunCode,
    NewQuickshell,
    ToggleMark(MarkKind),
    EditLink,
    SetKind(BlockKind),
    ToggleList { ordered: bool },
    ToggleTask,
    ToggleBlockquote,
    SetCodeBlock,
    InsertTable,
    InsertRule,
    InsertImage,
    Table(TableEdit),
}

fn heading_icon(level: u8) -> IconName {
    match level {
        1 => IconName::Heading1,
        2 => IconName::Heading2,
        3 => IconName::Heading3,
        4 => IconName::Heading4,
        5 => IconName::Heading5,
        6 => IconName::Heading6,
        _ => IconName::Heading,
    }
}

impl ContextAction {
    /// The icon drawn beside the entry.
    pub(crate) fn icon(self) -> IconName {
        match self {
            Self::Undo => IconName::Undo2,
            Self::Redo => IconName::Redo2,
            Self::Cut => IconName::Scissors,
            Self::Copy => IconName::Copy,
            Self::Paste => IconName::ClipboardPaste,
            Self::PastePlain => IconName::ClipboardType,
            Self::SelectAll => IconName::TextCursorInput,
            Self::CopyCode => IconName::Code,
            Self::RunCode => IconName::Terminal,
            Self::NewQuickshell => IconName::Terminal,
            Self::ToggleMark(MarkKind::Bold) => IconName::Bold,
            Self::ToggleMark(MarkKind::Italic) => IconName::Italic,
            Self::ToggleMark(MarkKind::Strikethrough) => IconName::Strikethrough,
            Self::ToggleMark(MarkKind::Underline) => IconName::Underline,
            Self::ToggleMark(MarkKind::Highlight) => IconName::Highlighter,
            Self::ToggleMark(MarkKind::Code) => IconName::Code,
            Self::ToggleMark(MarkKind::Link) | Self::EditLink => IconName::Link,
            Self::SetKind(BlockKind::Paragraph) => IconName::Pilcrow,
            Self::SetKind(BlockKind::Heading { level }) => heading_icon(level),
            Self::SetKind(_) => IconName::Type,
            Self::ToggleList { ordered: true } => IconName::ListOrdered,
            Self::ToggleList { ordered: false } => IconName::List,
            Self::ToggleTask => IconName::ListChecks,
            Self::ToggleBlockquote => IconName::TextQuote,
            Self::SetCodeBlock => IconName::SquareCode,
            Self::InsertTable => IconName::Table,
            Self::InsertRule => IconName::Minus,
            Self::InsertImage => IconName::Image,
            Self::Table(TableEdit::AddRowAbove) => IconName::BetweenHorizontalStart,
            Self::Table(TableEdit::AddRowBelow) => IconName::BetweenHorizontalEnd,
            Self::Table(TableEdit::AddColumnLeft) => IconName::BetweenVerticalStart,
            Self::Table(TableEdit::AddColumnRight) => IconName::BetweenVerticalEnd,
            Self::Table(TableEdit::RemoveRow) => IconName::TableRowsSplit,
            Self::Table(TableEdit::RemoveColumn) => IconName::TableColumnsSplit,
            Self::Table(TableEdit::SetColumnAlign(_)) => IconName::TextAlignStart,
        }
    }
}

pub(crate) fn submenu_icon(submenu: Submenu) -> IconName {
    match submenu {
        Submenu::Format => IconName::Type,
        Submenu::Paragraph => IconName::Pilcrow,
        Submenu::Insert => IconName::Plus,
        Submenu::Table => IconName::Table,
    }
}

/// Window-space boxes of the open menu, captured while it is painted. The
/// mouse handlers read them to tell a click on the menu from one outside it.
#[derive(Clone, Default)]
pub(crate) struct MenuGeometry {
    pub(crate) root: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) submenu: Rc<Cell<Bounds<Pixels>>>,
    /// Each submenu trigger row's box, for anchoring its panel.
    pub(crate) rows: Rc<RefCell<HashMap<Submenu, Bounds<Pixels>>>>,
}

/// The open right-click menu.
#[derive(Clone)]
pub(crate) struct ContextMenu {
    /// Window point the menu hangs from (the right click).
    pub(crate) at: Point<Pixels>,
    /// The submenu shown beside the root menu, if any.
    pub(crate) submenu: Option<Submenu>,
    pub(crate) geometry: MenuGeometry,
}

impl ContextMenu {
    pub(crate) fn new(at: Point<Pixels>) -> Self {
        Self {
            at,
            submenu: None,
            geometry: MenuGeometry::default(),
        }
    }

    /// Whether `at` lands on the root panel or the open submenu, so a press
    /// there belongs to the menu rather than dismissing it.
    pub(crate) fn contains(&self, at: Point<Pixels>) -> bool {
        let root = self.geometry.root.get();
        let submenu = self.geometry.submenu.get();
        (root.size.width > px(0.) && root.contains(&at))
            || (self.submenu.is_some() && submenu.size.width > px(0.) && submenu.contains(&at))
    }
}

impl BlockEditorState {
    /// Whether the right-click menu is open.
    pub fn context_menu_open(&self) -> bool {
        self.context_menu.is_some()
    }

    /// Open the menu at a window point. A right click outside the current
    /// selection moves the caret there first; inside it, the selection stays
    /// so Copy/Cut/Format act on what the user right-clicked.
    pub fn open_context_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.commit_fence_edit(cx);
        self.end_composition();
        self.close_table_menu(cx);
        if !self.point_in_selection(at) {
            let frame = self.frame.clone();
            if let Some(pos) = frame.borrow().hit_test(at) {
                let pos = self.model.doc.clamp(pos);
                let _ = self.model.set_selection(BlockSelection::caret(pos));
                self.selection_changed(cx);
            }
        }
        self.context_menu = Some(ContextMenu::new(at));
        cx.notify();
    }

    pub(crate) fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn set_context_submenu(&mut self, submenu: Option<Submenu>, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.context_menu else {
            return;
        };
        if menu.submenu != submenu {
            menu.submenu = submenu;
            cx.notify();
        }
    }

    /// Whether a press belongs to the open menu (so it must not dismiss it).
    pub(crate) fn context_menu_contains(&self, at: Point<Pixels>) -> bool {
        self.context_menu
            .as_ref()
            .is_some_and(|menu| menu.contains(at))
    }

    /// Whether the pointer is inside the current selection, so a right click
    /// keeps it instead of moving the caret.
    fn point_in_selection(&self, at: Point<Pixels>) -> bool {
        let frame = self.frame.borrow();
        let Some(hit) = frame.hit_test(at) else {
            return false;
        };
        let selection = self.model.selection();
        if selection.is_collapsed() {
            return false;
        }
        match selection {
            BlockSelection::Text { .. } => {
                let Ok(range) = self.model.doc.resolve_selection(selection) else {
                    return false;
                };
                let after_start = self
                    .model
                    .doc
                    .cmp_positions(range.start, hit)
                    .is_ok_and(|order| order != Ordering::Greater);
                let before_end = self
                    .model
                    .doc
                    .cmp_positions(hit, range.end)
                    .is_ok_and(|order| order != Ordering::Greater);
                after_start && before_end
            }
            // Whole-block and cell selections have no caret position to
            // compare; keep them when the right click falls anywhere in the
            // selected blocks' laid-out area.
            BlockSelection::Blocks { .. } => {
                self.model.selected_blocks().is_some_and(|(parent, range)| {
                    let doc = &self.model.doc;
                    let ids = doc.children(parent).get(range).unwrap_or_default();
                    frame.leaves.iter().any(|leaf| {
                        let path = doc.path(leaf.info.block);
                        (ids.contains(&leaf.info.block) || path.iter().any(|id| ids.contains(id)))
                            && leaf.bounds().contains(&at)
                    })
                })
            }
            BlockSelection::Cells { .. } => {
                frame.cell_boxes.values().any(|bounds| bounds.contains(&at))
            }
        }
    }

    /// Copy the code block holding the caret, without its fences. Returns
    /// whether there was one.
    ///
    /// A block painted from an ANSI snippet carries its styles with its
    /// code, so a paste into another code block keeps them.
    pub fn copy_code_block(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(caret) = self.model.caret() else {
            return false;
        };
        let Some(code) = self.model.doc.plain(caret.block) else {
            return false;
        };
        let item = match self.ansi_runs(caret.block, 0..code.len()) {
            Some(runs) => ClipboardItem::new_string_with_metadata(
                code.to_string(),
                crate::state::clipboard::encode_ansi_runs(&runs),
            ),
            None => ClipboardItem::new_string(code.to_string()),
        };
        cx.write_to_clipboard(item);
        true
    }

    /// Run a menu entry and close the menu. Commands keep their own guards
    /// (read-only, caret not editable); a failing entry changes nothing.
    pub(crate) fn context_menu_action(&mut self, action: ContextAction, cx: &mut Context<Self>) {
        self.context_menu = None;
        match action {
            ContextAction::Undo => self.undo(cx),
            ContextAction::Redo => self.redo(cx),
            ContextAction::Cut => self.cut_selection(cx),
            ContextAction::Copy => {
                self.copy_selection(cx);
            }
            ContextAction::Paste => self.paste_clipboard(false, cx),
            ContextAction::PastePlain => self.paste_clipboard(true, cx),
            ContextAction::SelectAll => {
                self.select_all(cx);
            }
            ContextAction::CopyCode => {
                self.copy_code_block(cx);
            }
            ContextAction::RunCode => self.request_run_code(cx),
            ContextAction::ToggleMark(mark) => {
                let _ = self.run(EditorCommand::ToggleMark(mark), cx);
            }
            ContextAction::EditLink => self.request_link_edit(cx),
            ContextAction::SetKind(kind) => {
                let _ = self.run(EditorCommand::SetBlockKind(kind), cx);
            }
            ContextAction::ToggleList { ordered } => {
                let _ = self.run(EditorCommand::ToggleList { ordered }, cx);
            }
            ContextAction::ToggleTask => {
                let _ = self.run(EditorCommand::ToggleTask, cx);
            }
            ContextAction::ToggleBlockquote => {
                let _ = self.run(EditorCommand::ToggleBlockquote, cx);
            }
            ContextAction::SetCodeBlock => {
                let _ = self.run(EditorCommand::SetCodeBlock { lang: None }, cx);
            }
            ContextAction::NewQuickshell => {
                // A quickshell is a code block whose fence says `qs`: the note
                // shows a shell in the block's place.
                let _ = self.run(
                    EditorCommand::SetCodeBlock {
                        lang: Some(crate::language::QUICKSHELL.into()),
                    },
                    cx,
                );
            }
            ContextAction::InsertTable => {
                let _ = self.run(EditorCommand::InsertTable { rows: 3, cols: 3 }, cx);
            }
            ContextAction::InsertRule => {
                let _ = self.run(EditorCommand::InsertBlock(BlockKind::HorizontalRule), cx);
            }
            ContextAction::InsertImage => self.request_insert_image(cx),
            ContextAction::Table(edit) => {
                let _ = self.run(EditorCommand::EditTable(edit), cx);
            }
        }
        cx.notify();
    }

    /// The submenu to open for the pointer at `at`; called by row hover.
    pub(crate) fn hover_context_submenu(
        &mut self,
        submenu: Option<Submenu>,
        cx: &mut Context<Self>,
    ) {
        if self.context_menu.is_some() {
            self.set_context_submenu(submenu, cx);
        }
    }
}

/// Shortcut hint (Cmd on macOS, Ctrl elsewhere).
pub(crate) fn shortcut(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Colors {
    pub(crate) fg: Hsla,
    pub(crate) muted: Hsla,
    pub(crate) hover: Hsla,
    pub(crate) border: Hsla,
    pub(crate) bg: Hsla,
    pub(crate) accent: Hsla,
}

impl Colors {
    pub(crate) fn from_theme(cx: &gpui::App) -> Self {
        use gpui_kit::component::ActiveTheme as _;
        let theme = cx.theme();
        Self {
            fg: theme.popover_foreground,
            muted: theme.muted_foreground,
            hover: theme.list_hover,
            border: theme.border,
            bg: theme.popover,
            accent: theme.primary,
        }
    }
}
