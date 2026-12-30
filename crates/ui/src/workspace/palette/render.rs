//! Drawing the palette and its rows.

use gpui_kit::component::IndexPath;
use gpui_kit::component::command::{Command, CommandGroup, CommandItem};

use super::*;
use crate::primitives;

impl Workspace {
    /// The palette, drawn over the window.
    pub(in crate::workspace) fn palette_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let palette = self.overlays.palette.as_ref()?;
        let state = palette.state.clone();
        let workspace = cx.entity();

        let on_confirm = {
            let workspace = workspace.clone();
            move |index: IndexPath, window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.palette_confirm(index, window, cx);
                });
            }
        };
        let on_cancel = {
            let workspace = workspace.clone();
            move |window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.close_palette(window, cx);
                });
            }
        };
        let on_backdrop = {
            let workspace = workspace.clone();
            move |window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.close_palette(window, cx);
                });
            }
        };

        let mut widget = Command::new(&state)
            .placeholder("Type a command, file, space, or recent command…")
            .on_confirm(on_confirm)
            .on_cancel(on_cancel)
            .max_h(px(PALETTE_MAX_HEIGHT))
            .bordered(false)
            .rounded(px(theme::PANEL_RADIUS))
            .bg(color(theme::surface()))
            .text_color(color(theme::text()))
            .empty(|_, _, _| {
                primitives::empty_state(
                    IconName::SearchX,
                    "No matches",
                    "Try a command name, file, space, or recent command.",
                    theme::muted(),
                )
                .into_any_element()
            })
            .footer(|_, _, _| {
                primitives::footer_bar()
                    .w_full()
                    .justify_center()
                    .gap(px(16.0))
                    .child(primitives::key_hint(&["↑", "↓"], "choose"))
                    .child(primitives::key_hint(&["Enter"], "run"))
                    .child(primitives::key_hint(&["Esc"], "close"))
                    .into_any_element()
            });
        for section in &palette.sections {
            let mut group = CommandGroup::new().label(section.heading.clone());
            for row in &section.rows {
                group = group.item(palette_item(row));
            }
            widget = widget.group(group);
        }

        let surface = div()
            .w(px(PALETTE_WIDTH))
            .max_w(relative(0.94))
            .rounded(px(theme::PANEL_RADIUS))
            .overflow_hidden()
            .border_1()
            .border_color(color(theme::border()))
            .bg(color(theme::surface()))
            .shadow_md()
            // A click inside the palette is not a click on the backdrop.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(widget);

        let overlay = div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(PALETTE_TOP))
            .bg(theme::overlay())
            // Scroll events reach every hitbox under the cursor, not just the topmost
            // one; without this, the wheel over the palette scrolls the terminal
            // behind it.
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                on_backdrop(window, cx);
            })
            .child(surface);
        Some(overlay.into_any_element())
    }
}

/// The widget's item for a row.
///
/// The row draws itself: the widget's own row cannot show the chord, because the
/// widget looks the chord up from a GPUI action and a palette row is a command ID.
fn palette_item(row: &PaletteRow) -> CommandItem {
    let title = row.title.clone();
    let icon = row.icon;
    let hint = row.hint.clone();
    let mut item = CommandItem::new()
        .label(title.clone())
        .keywords(row.keywords.clone());
    if let Some(icon) = icon {
        item = item.icon(icon);
    }
    item.child(move |_window, _cx| palette_row_element(&title, icon, hint.as_ref()))
}

/// One row of the palette: the icon, the title, and the chord that runs it.
fn palette_row_element(
    title: &SharedString,
    icon: Option<IconName>,
    hint: Option<&SharedString>,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .flex_1()
        .min_w(px(0.0))
        .items_center()
        .gap(px(9.0))
        .when_some(icon, |this, icon| {
            this.child(
                Icon::new(icon)
                    .size(px(14.0))
                    .text_color(color(theme::muted())),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_ellipsis()
                .text_size(px(13.0))
                .text_color(color(theme::text()))
                .child(title.clone()),
        )
        .when_some(hint.cloned(), |this, hint| {
            this.child(primitives::kbd(hint))
        })
        .into_any_element()
}
