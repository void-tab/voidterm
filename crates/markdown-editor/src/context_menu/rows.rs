//! Menu row specs and the shared renderer used by the context menu and the
//! table grip menu.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Div, Entity, InteractiveElement, IntoElement, MouseButton, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, canvas, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;

use super::{Colors, ContextAction, MenuGeometry, Submenu, submenu_icon};
use crate::{BlockEditorState, TableEdit};

/// What a row does when clicked.
#[derive(Clone, Copy)]
pub(crate) enum RowAction {
    Context(ContextAction),
    Table(TableEdit),
    Submenu(Submenu),
}

/// One row of a menu panel.
pub(crate) struct RowSpec {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) keys: Option<String>,
    /// Reserves the check column and shows the mark (submenu rows); `None`
    /// for root and table rows.
    pub(crate) checked: Option<bool>,
    pub(crate) enabled: bool,
    /// Close the open submenu when the pointer moves onto this row (root
    /// menu entries; submenu panels keep their submenu open).
    pub(crate) clear_submenu: bool,
    /// Disabled reason shown under the label (table menu).
    pub(crate) error: Option<&'static str>,
    pub(crate) icon: Option<IconName>,
    pub(crate) action: RowAction,
    /// Attach the id as a debug selector (context-menu rows; tests assert them).
    pub(crate) debug: bool,
}

impl RowSpec {
    /// A context-menu entry with an icon and a debug selector.
    pub(crate) fn action(
        id: &'static str,
        label: &'static str,
        keys: Option<String>,
        checked: Option<bool>,
        enabled: bool,
        action: ContextAction,
    ) -> Self {
        Self {
            id,
            label,
            keys,
            checked,
            enabled,
            clear_submenu: true,
            error: None,
            icon: Some(action.icon()),
            action: RowAction::Context(action),
            debug: true,
        }
    }

    /// A submenu-panel entry: hovering it keeps the panel open.
    pub(crate) fn panel_action(
        id: &'static str,
        label: &'static str,
        keys: Option<String>,
        checked: Option<bool>,
        enabled: bool,
        action: ContextAction,
    ) -> Self {
        Self {
            clear_submenu: false,
            ..Self::action(id, label, keys, checked, enabled, action)
        }
    }

    /// A row that opens `submenu` on hover.
    pub(crate) fn submenu(id: &'static str, label: &'static str, submenu: Submenu) -> Self {
        Self {
            id,
            label,
            keys: None,
            checked: None,
            enabled: true,
            clear_submenu: false,
            error: None,
            icon: Some(submenu_icon(submenu)),
            action: RowAction::Submenu(submenu),
            debug: true,
        }
    }

    /// A table grip menu entry: compact stacked layout, no icon or selector.
    pub(crate) fn table(
        id: &'static str,
        label: &'static str,
        keys: Option<String>,
        edit: TableEdit,
        enabled: bool,
        error: Option<&'static str>,
    ) -> Self {
        Self {
            id,
            label,
            keys,
            checked: None,
            enabled,
            clear_submenu: false,
            error,
            icon: None,
            action: RowAction::Table(edit),
            debug: false,
        }
    }
}

/// The shared row renderer. Context-menu rows are one-line icon rows; table
/// grip rows are compact two-line rows that show a disabled reason.
pub(crate) fn render_row(
    state: &Entity<BlockEditorState>,
    spec: RowSpec,
    colors: Colors,
) -> Stateful<Div> {
    let RowSpec {
        id,
        label,
        keys,
        checked,
        enabled,
        clear_submenu,
        error,
        icon,
        action,
        debug,
    } = spec;
    let table_layout = matches!(action, RowAction::Table(_));
    let submenu_row = matches!(action, RowAction::Submenu(_));
    let mut row = if table_layout {
        div()
            .id(id)
            .flex()
            .flex_col()
            .px_2()
            .py_1()
            .rounded(px(4.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap_4()
                    .child(div().child(label))
                    .when_some(keys, |this, keys| {
                        this.child(div().text_color(colors.muted).child(keys))
                    }),
            )
    } else {
        div()
            .id(id)
            .when(debug, |this| this.debug_selector(move || id.to_string()))
            .h(px(26.))
            .px(px(8.))
            .flex()
            .gap(px(6.))
            .items_center()
            .rounded(px(4.))
            .text_sm()
            .when_some(checked, |this, checked| {
                this.child(
                    div()
                        .w(px(14.))
                        .flex_shrink_0()
                        .when(checked, |this| this.text_color(colors.accent).child("✓")),
                )
            })
            .when_some(icon, |this, icon| {
                this.child(
                    div()
                        .w(px(14.))
                        .flex_shrink_0()
                        .child(Icon::new(icon).size(px(14.)).text_color(colors.muted)),
                )
            })
            .child(div().flex_1().min_w_0().child(label))
            .when_some(keys, |this, keys| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(colors.muted)
                        .child(keys),
                )
            })
            .when(submenu_row, |this| {
                this.child(div().flex_shrink_0().text_color(colors.muted).child("›"))
            })
    };
    // Moving from a submenu trigger to a plain entry closes the submenu.
    // Disabled rows still clear it, as in Obsidian.
    if clear_submenu {
        let entity = state.clone();
        row = row.on_hover(move |hovered, _, cx| {
            if *hovered {
                entity.update(cx, |state, cx| state.hover_context_submenu(None, cx));
            }
        });
    }
    if !enabled {
        return row
            .text_color(colors.muted)
            .when_some(error, |this, why| this.child(div().text_xs().child(why)));
    }
    match action {
        RowAction::Context(action) => {
            let entity = state.clone();
            row.text_color(colors.fg)
                .hover(move |style| style.bg(colors.hover))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    entity.update(cx, |state, cx| state.context_menu_action(action, cx));
                })
        }
        RowAction::Table(edit) => {
            let entity = state.clone();
            row.text_color(colors.fg)
                .hover(move |style| style.bg(colors.hover))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    entity.update(cx, |state, cx| state.table_menu_action(edit, cx));
                })
        }
        RowAction::Submenu(submenu) => {
            let on_hover = state.clone();
            let on_click = state.clone();
            row.text_color(colors.fg)
                .hover(move |style| style.bg(colors.hover))
                .on_hover(move |hovered, _, cx| {
                    if *hovered {
                        on_hover.update(cx, |state, cx| {
                            state.hover_context_submenu(Some(submenu), cx)
                        });
                    }
                })
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    on_click.update(cx, |state, cx| {
                        state.hover_context_submenu(Some(submenu), cx)
                    });
                })
        }
    }
}

/// A menu section divider.
pub(crate) fn separator(colors: Colors) -> AnyElement {
    div()
        .h(px(1.))
        .my(px(4.))
        .mx(px(6.))
        .bg(colors.border)
        .into_any_element()
}

/// A context-menu row that runs an action.
pub(crate) fn action_row(
    state: &Entity<BlockEditorState>,
    spec: RowSpec,
    colors: Colors,
) -> AnyElement {
    render_row(state, spec, colors).into_any_element()
}

/// A row that opens `submenu`; records its own bounds for panel anchoring.
pub(crate) fn submenu_row(
    state: &Entity<BlockEditorState>,
    id: &'static str,
    label: &'static str,
    submenu: Submenu,
    colors: Colors,
    geometry: &MenuGeometry,
) -> AnyElement {
    let row_bounds = geometry.rows.clone();
    render_row(state, RowSpec::submenu(id, label, submenu), colors)
        .child(
            canvas(
                move |bounds, _, _| {
                    row_bounds.borrow_mut().insert(submenu, bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .into_any_element()
}
