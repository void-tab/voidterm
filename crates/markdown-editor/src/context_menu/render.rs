//! The root context menu and its open submenu, as window-anchored popovers.

use gpui::{
    AnchoredPositionMode, AnyElement, App, Entity, InteractiveElement, IntoElement, ParentElement,
    Styled, anchored, canvas, deferred, div, px,
};

use super::rows::separator;
use super::submenus::{
    MenuState, format_panel, insert_panel, paragraph_panel, submenu_element, table_panel,
};
use super::{Colors, ContextAction, RowSpec, Submenu, action_row, shortcut};
use crate::BlockEditorState;

/// The menu root and its open submenu as window-anchored popovers.
pub(crate) fn render_context_menu(state: &Entity<BlockEditorState>, cx: &App) -> Vec<AnyElement> {
    let s = state.read(cx);
    let Some(menu) = s.context_menu.clone() else {
        return Vec::new();
    };
    let colors = Colors::from_theme(cx);
    let model = s.model();
    let readonly = s.is_readonly();
    let collapsed = s.selection().is_collapsed();
    let can_undo = !readonly && model.can_undo();
    let can_redo = !readonly && model.can_redo();
    let m = MenuState::new(s);

    // Root entries: history, clipboard, then the submenu triggers.
    let mut items: Vec<AnyElement> = Vec::with_capacity(20);
    items.push(action_row(
        state,
        RowSpec::action(
            "cm-undo",
            "Undo",
            Some(shortcut("Z")),
            None,
            can_undo,
            ContextAction::Undo,
        ),
        colors,
    ));
    items.push(action_row(
        state,
        RowSpec::action(
            "cm-redo",
            "Redo",
            Some(shortcut("Shift+Z")),
            None,
            can_redo,
            ContextAction::Redo,
        ),
        colors,
    ));
    items.push(separator(colors));
    items.push(action_row(
        state,
        RowSpec::action(
            "cm-cut",
            "Cut",
            Some(shortcut("X")),
            None,
            !readonly && !collapsed,
            ContextAction::Cut,
        ),
        colors,
    ));
    items.push(action_row(
        state,
        RowSpec::action(
            "cm-copy",
            "Copy",
            Some(shortcut("C")),
            None,
            !collapsed,
            ContextAction::Copy,
        ),
        colors,
    ));
    items.push(action_row(
        state,
        RowSpec::action(
            "cm-paste",
            "Paste",
            Some(shortcut("V")),
            None,
            !readonly,
            ContextAction::Paste,
        ),
        colors,
    ));
    items.push(action_row(
        state,
        RowSpec::action(
            "cm-paste-plain",
            "Paste as plain text",
            Some(shortcut("Shift+V")),
            None,
            !readonly,
            ContextAction::PastePlain,
        ),
        colors,
    ));
    items.push(action_row(
        state,
        RowSpec::action(
            "cm-select-all",
            "Select all",
            Some(shortcut("A")),
            None,
            true,
            ContextAction::SelectAll,
        ),
        colors,
    ));
    if m.in_code {
        items.push(separator(colors));
        items.push(action_row(
            state,
            RowSpec::action(
                "cm-copy-code",
                "Copy code",
                None,
                None,
                true,
                ContextAction::CopyCode,
            ),
            colors,
        ));
        items.push(action_row(
            state,
            RowSpec::action(
                "cm-run-code",
                "Run in terminal",
                Some(shortcut("Enter")),
                None,
                !readonly,
                ContextAction::RunCode,
            ),
            colors,
        ));
    }
    items.push(separator(colors));
    items.push(action_row(
        state,
        RowSpec::action(
            "cm-new-quickshell",
            "New quickshell",
            None,
            None,
            !readonly,
            ContextAction::NewQuickshell,
        ),
        colors,
    ));
    items.push(separator(colors));
    items.push(super::rows::submenu_row(
        state,
        "cm-format",
        "Format",
        Submenu::Format,
        colors,
        &menu.geometry,
    ));
    items.push(super::rows::submenu_row(
        state,
        "cm-paragraph",
        "Paragraph",
        Submenu::Paragraph,
        colors,
        &menu.geometry,
    ));
    items.push(super::rows::submenu_row(
        state,
        "cm-insert",
        "Insert",
        Submenu::Insert,
        colors,
        &menu.geometry,
    ));
    if m.in_cell {
        items.push(separator(colors));
        items.push(super::rows::submenu_row(
            state,
            "cm-table",
            "Table",
            Submenu::Table,
            colors,
            &menu.geometry,
        ));
    }

    let root_bounds = menu.geometry.root.clone();
    let root = deferred(
        anchored()
            .position(menu.at)
            .position_mode(AnchoredPositionMode::Window)
            .snap_to_window_with_margin(px(8.))
            .child(
                div()
                    .id("block-editor-context-menu")
                    .debug_selector(|| "context-menu".into())
                    .occlude()
                    .min_w(px(236.))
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
                        canvas(move |bounds, _, _| root_bounds.set(bounds), |_, _, _, _| {})
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                    ),
            ),
    )
    .with_priority(2)
    .into_any_element();

    let mut elements = vec![root];
    if let Some(submenu) = menu.submenu {
        let items = match submenu {
            Submenu::Format => format_panel(state, colors, &m),
            Submenu::Paragraph => paragraph_panel(state, colors, &m),
            Submenu::Insert => insert_panel(state, colors, &m),
            Submenu::Table => table_panel(state, colors, &m),
        };
        elements.push(submenu_element(&menu, submenu, colors, items));
    }
    elements
}
