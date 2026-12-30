//! The four context submenus and the panel shell that anchors them.

use gpui::{
    AnchoredPositionMode, AnyElement, Entity, InteractiveElement, IntoElement, ParentElement,
    Styled, anchored, canvas, deferred, div, point, px,
};

use super::{Colors, ContextMenu, RowSpec, Submenu, action_row, rows::separator, shortcut};
use crate::{BlockEditorModel, BlockEditorState, BlockKind, MarkKind, MarkState};

/// The model-derived state every submenu panel reads.
pub(crate) struct MenuState {
    pub(crate) readonly: bool,
    pub(crate) in_text: bool,
    pub(crate) in_code: bool,
    pub(crate) in_cell: bool,
    pub(crate) in_quote: bool,
    pub(crate) heading: Option<u8>,
    pub(crate) list_ordered: Option<bool>,
    pub(crate) task_on: bool,
    pub(crate) marks_enabled: bool,
    pub(crate) quote_enabled: bool,
    pub(crate) list_enabled: bool,
    on_marks: Vec<MarkKind>,
}

impl MenuState {
    pub(crate) fn new(s: &BlockEditorState) -> Self {
        let model = s.model();
        let readonly = s.is_readonly();
        let kind = model.block_kind_at_caret();
        let in_text = kind.is_some();
        let in_code = kind == Some(BlockKind::CodeBlock);
        let in_cell = model.current_cell().is_some();
        let in_quote = model.in_blockquote();
        let heading = match kind {
            Some(BlockKind::Heading { level }) => Some(level),
            _ => None,
        };
        let list_ordered = nearest(model, |kind| matches!(kind, BlockKind::List { .. })).and_then(
            |kind| match kind {
                BlockKind::List { ordered } => Some(ordered),
                _ => None,
            },
        );
        let task_on = nearest(model, |kind| {
            matches!(kind, BlockKind::ListItem { checked: Some(_) })
        })
        .is_some();
        let marks_enabled = !readonly && in_text && !in_code;
        let quote_enabled = !readonly && in_text && !in_cell;
        let list_enabled = !readonly && in_text && !in_cell;
        let on_marks = [
            MarkKind::Bold,
            MarkKind::Italic,
            MarkKind::Strikethrough,
            MarkKind::Highlight,
            MarkKind::Code,
            MarkKind::Link,
        ]
        .into_iter()
        .filter(|mark| model.mark_state(*mark) == MarkState::On)
        .collect();
        Self {
            readonly,
            in_text,
            in_code,
            in_cell,
            in_quote,
            heading,
            list_ordered,
            task_on,
            marks_enabled,
            quote_enabled,
            list_enabled,
            on_marks,
        }
    }

    fn mark_on(&self, mark: MarkKind) -> bool {
        self.on_marks.contains(&mark)
    }
}

/// The nearest ancestor-or-self kind matching `pred`.
fn nearest(model: &BlockEditorModel, pred: impl Fn(BlockKind) -> bool) -> Option<BlockKind> {
    let caret = model.caret()?;
    let mut block = model.document().block(caret.block);
    while let Some(current) = block {
        let kind = current.kind();
        if pred(kind) {
            return Some(kind);
        }
        block = current.parent();
    }
    None
}

pub(crate) fn format_panel(
    state: &Entity<BlockEditorState>,
    colors: Colors,
    m: &MenuState,
) -> Vec<AnyElement> {
    let check = |on: bool| Some(on);
    vec![
        action_row(
            state,
            RowSpec::panel_action(
                "cm-fmt-bold",
                "Bold",
                Some(shortcut("B")),
                check(m.mark_on(MarkKind::Bold)),
                m.marks_enabled,
                super::ContextAction::ToggleMark(MarkKind::Bold),
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-fmt-italic",
                "Italic",
                Some(shortcut("I")),
                check(m.mark_on(MarkKind::Italic)),
                m.marks_enabled,
                super::ContextAction::ToggleMark(MarkKind::Italic),
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-fmt-strike",
                "Strikethrough",
                None,
                check(m.mark_on(MarkKind::Strikethrough)),
                m.marks_enabled,
                super::ContextAction::ToggleMark(MarkKind::Strikethrough),
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-fmt-highlight",
                "Highlight",
                None,
                check(m.mark_on(MarkKind::Highlight)),
                m.marks_enabled,
                super::ContextAction::ToggleMark(MarkKind::Highlight),
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-fmt-code",
                "Inline code",
                Some(shortcut("E")),
                check(m.mark_on(MarkKind::Code)),
                m.marks_enabled,
                super::ContextAction::ToggleMark(MarkKind::Code),
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-fmt-link",
                "Link…",
                Some(shortcut("K")),
                check(m.mark_on(MarkKind::Link)),
                m.marks_enabled,
                super::ContextAction::EditLink,
            ),
            colors,
        ),
        separator(colors),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-fmt-code-block",
                "Code block",
                None,
                check(m.in_code),
                !m.readonly && m.in_text,
                super::ContextAction::SetCodeBlock,
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-fmt-quote",
                "Quote",
                None,
                check(m.in_quote),
                m.quote_enabled,
                super::ContextAction::ToggleBlockquote,
            ),
            colors,
        ),
    ]
}

pub(crate) fn paragraph_panel(
    state: &Entity<BlockEditorState>,
    colors: Colors,
    m: &MenuState,
) -> Vec<AnyElement> {
    let check = |on: bool| Some(on);
    let mut items = vec![action_row(
        state,
        RowSpec::panel_action(
            "cm-para-normal",
            "Normal text",
            None,
            check(m.heading.is_none() && m.in_text && !m.in_code),
            !m.readonly && m.in_text && !m.in_cell,
            super::ContextAction::SetKind(BlockKind::Paragraph),
        ),
        colors,
    )];
    for level in 1..=6u8 {
        let id = match level {
            1 => "cm-para-h1",
            2 => "cm-para-h2",
            3 => "cm-para-h3",
            4 => "cm-para-h4",
            5 => "cm-para-h5",
            _ => "cm-para-h6",
        };
        items.push(action_row(
            state,
            RowSpec::panel_action(
                id,
                match level {
                    1 => "Heading 1",
                    2 => "Heading 2",
                    3 => "Heading 3",
                    4 => "Heading 4",
                    5 => "Heading 5",
                    _ => "Heading 6",
                },
                None,
                check(m.heading == Some(level)),
                !m.readonly && m.in_text && !m.in_cell,
                super::ContextAction::SetKind(BlockKind::Heading { level }),
            ),
            colors,
        ));
    }
    items.push(separator(colors));
    items.push(action_row(
        state,
        RowSpec::panel_action(
            "cm-para-bullets",
            "Bulleted list",
            None,
            check(m.list_ordered == Some(false)),
            m.list_enabled,
            super::ContextAction::ToggleList { ordered: false },
        ),
        colors,
    ));
    items.push(action_row(
        state,
        RowSpec::panel_action(
            "cm-para-numbers",
            "Numbered list",
            None,
            check(m.list_ordered == Some(true)),
            m.list_enabled,
            super::ContextAction::ToggleList { ordered: true },
        ),
        colors,
    ));
    items.push(action_row(
        state,
        RowSpec::panel_action(
            "cm-para-task",
            "Task list",
            None,
            check(m.task_on),
            m.list_enabled,
            super::ContextAction::ToggleTask,
        ),
        colors,
    ));
    items.push(action_row(
        state,
        RowSpec::panel_action(
            "cm-para-quote",
            "Quote",
            None,
            check(m.in_quote),
            m.quote_enabled,
            super::ContextAction::ToggleBlockquote,
        ),
        colors,
    ));
    items
}

pub(crate) fn insert_panel(
    state: &Entity<BlockEditorState>,
    colors: Colors,
    m: &MenuState,
) -> Vec<AnyElement> {
    let check = Some(false);
    vec![
        action_row(
            state,
            RowSpec::panel_action(
                "cm-ins-table",
                "Table",
                None,
                check,
                !m.readonly,
                super::ContextAction::InsertTable,
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-ins-code-block",
                "Code block",
                None,
                check,
                !m.readonly,
                super::ContextAction::SetCodeBlock,
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-ins-rule",
                "Horizontal rule",
                None,
                check,
                !m.readonly,
                super::ContextAction::InsertRule,
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-ins-image",
                "Image…",
                None,
                check,
                !m.readonly,
                super::ContextAction::InsertImage,
            ),
            colors,
        ),
        separator(colors),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-ins-bullets",
                "Bulleted list",
                None,
                check,
                m.list_enabled,
                super::ContextAction::ToggleList { ordered: false },
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-ins-numbers",
                "Numbered list",
                None,
                check,
                m.list_enabled,
                super::ContextAction::ToggleList { ordered: true },
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-ins-task",
                "Task list",
                None,
                check,
                m.list_enabled,
                super::ContextAction::ToggleTask,
            ),
            colors,
        ),
    ]
}

pub(crate) fn table_panel(
    state: &Entity<BlockEditorState>,
    colors: Colors,
    m: &MenuState,
) -> Vec<AnyElement> {
    let check = Some(false);
    vec![
        action_row(
            state,
            RowSpec::panel_action(
                "cm-tbl-row-above",
                "Insert row above",
                None,
                check,
                !m.readonly,
                super::ContextAction::Table(crate::TableEdit::AddRowAbove),
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-tbl-row-below",
                "Insert row below",
                None,
                check,
                !m.readonly,
                super::ContextAction::Table(crate::TableEdit::AddRowBelow),
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-tbl-col-left",
                "Insert column left",
                None,
                check,
                !m.readonly,
                super::ContextAction::Table(crate::TableEdit::AddColumnLeft),
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-tbl-col-right",
                "Insert column right",
                None,
                check,
                !m.readonly,
                super::ContextAction::Table(crate::TableEdit::AddColumnRight),
            ),
            colors,
        ),
        separator(colors),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-tbl-row-delete",
                "Delete row",
                None,
                check,
                !m.readonly,
                super::ContextAction::Table(crate::TableEdit::RemoveRow),
            ),
            colors,
        ),
        action_row(
            state,
            RowSpec::panel_action(
                "cm-tbl-col-delete",
                "Delete column",
                None,
                check,
                !m.readonly,
                super::ContextAction::Table(crate::TableEdit::RemoveColumn),
            ),
            colors,
        ),
    ]
}

/// The open submenu as a window-anchored popover beside its trigger row.
pub(crate) fn submenu_element(
    menu: &ContextMenu,
    submenu: Submenu,
    colors: Colors,
    items: Vec<AnyElement>,
) -> AnyElement {
    let anchor = menu
        .geometry
        .rows
        .borrow()
        .get(&submenu)
        .copied()
        .map(|row| point(row.right() + px(2.), row.top()))
        .unwrap_or_else(|| point(menu.at.x + px(240.), menu.at.y));
    let submenu_bounds = menu.geometry.submenu.clone();
    deferred(
        anchored()
            .position(anchor)
            .position_mode(AnchoredPositionMode::Window)
            .snap_to_window_with_margin(px(8.))
            .child(
                div()
                    .id(match submenu {
                        Submenu::Format => "block-editor-context-format",
                        Submenu::Paragraph => "block-editor-context-paragraph",
                        Submenu::Insert => "block-editor-context-insert",
                        Submenu::Table => "block-editor-context-table",
                    })
                    .debug_selector(|| "context-submenu".into())
                    .occlude()
                    .min_w(px(220.))
                    .p_1()
                    .flex()
                    .flex_col()
                    .relative()
                    .bg(colors.bg)
                    .text_color(colors.fg)
                    .border_1()
                    .border_color(colors.border)
                    .rounded(px(6.))
                    .shadow_md()
                    .children(items)
                    .child(
                        canvas(
                            move |bounds, _, _| submenu_bounds.set(bounds),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    ),
            ),
    )
    .with_priority(3)
    .into_any_element()
}
