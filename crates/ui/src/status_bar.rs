//! The host-rendered status bar for plugin status items.
//!
//! Items are split into left and right slots by [`StatusAlign`]. An empty bar still draws its
//! surface, top border, and row height, so the workspace does not shift when the last plugin
//! item disappears.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::Icon;
use gpui_kit::component::label::Label;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, IntoElement, SharedString, Window, div, px};
use plugin::PluginId;
use plugin::contribution::{CommandId, StatusAlign, StatusItem};

use crate::theme::{self, color};

/// The bar's height, matching the 11 px meta type.
const HEIGHT: f32 = 22.0;
/// Space between the bar's edge and its first and last items.
const PADDING_X: f32 = 10.0;
/// Space between neighboring items in one alignment group.
const GAP: f32 = 8.0;
const ICON_SIZE: f32 = 12.0;
const ITEM_GAP: f32 = 4.0;

/// One plugin status contribution and the plugin that owns it.
#[derive(Clone)]
pub(crate) struct StatusEntry {
    pub plugin: PluginId,
    pub item: StatusItem,
}

/// Invoke a plugin command from a status item.
pub(crate) type StatusCommand = Rc<dyn Fn(PluginId, CommandId, &mut Window, &mut App)>;

/// Map a contribution icon name onto the bundled icon catalog. Unknown names fall back to the
/// plugin puzzle piece so every item keeps its leading mark.
fn icon_for(name: &str) -> IconName {
    match name.trim().to_ascii_lowercase().as_str() {
        "check" | "circle-check" | "success" => IconName::CircleCheck,
        "alert" | "warning" | "triangle-alert" => IconName::TriangleAlert,
        "error" | "x" | "circle-x" => IconName::CircleX,
        "info" => IconName::Info,
        "terminal" => IconName::SquareTerminal,
        "bell" | "notification" => IconName::Bell,
        "star" => IconName::Star,
        "settings" | "gear" => IconName::Settings,
        "search" => IconName::Search,
        "folder" => IconName::Folder,
        "file" => IconName::File,
        _ => IconName::Puzzle,
    }
}

/// One status item. A contribution with a command is clickable and reports through
/// `on_command`; otherwise the row is static text.
fn status_item(entry: StatusEntry, on_command: StatusCommand) -> AnyElement {
    let StatusEntry { plugin, item } = entry;
    let StatusItem {
        id,
        text,
        icon,
        command,
        ..
    } = item;
    // The tooltip is not rendered: this stack's `div()` has no tooltip builder (only buttons and
    // toggles do), and the item's text already serves as the accessible label.
    let element_id = SharedString::from(format!("status-item-{plugin}.{id}"));
    let mut row = div()
        .id(element_id.clone())
        .h_full()
        .px(px(ITEM_GAP))
        .rounded(px(4.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(ITEM_GAP));
    if let Some(icon) = icon {
        row = row.child(
            Icon::new(icon_for(&icon))
                .size(px(ICON_SIZE))
                .text_color(color(theme::muted())),
        );
    }
    row = row.child(
        Label::new(text.clone())
            .id(SharedString::from(format!("{element_id}-label")))
            .text_size(px(theme::SMALL_SIZE))
            .text_color(color(theme::text())),
    );
    if let Some(command) = command {
        let handler = on_command;
        row = row
            .cursor_pointer()
            .hover(|style| style.bg(color(theme::surface_hover())))
            .on_click(move |_, window, cx| {
                handler(plugin.clone(), command.clone(), window, cx);
            });
    }
    row.aria_label(text).test_support().into_any_element()
}

/// The whole status bar. Left items sit at the start, right items at the end, and the bar keeps
/// its height and surface when `entries` is empty.
pub(crate) fn status_bar(entries: Vec<StatusEntry>, on_command: StatusCommand) -> AnyElement {
    let (left, right): (Vec<StatusEntry>, Vec<StatusEntry>) = entries
        .into_iter()
        .partition(|entry| entry.item.align == StatusAlign::Left);
    let left: Vec<AnyElement> = left
        .into_iter()
        .map(|entry| status_item(entry, on_command.clone()))
        .collect();
    let right: Vec<AnyElement> = right
        .into_iter()
        .map(|entry| status_item(entry, on_command.clone()))
        .collect();
    let group = |items: Vec<AnyElement>| {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(GAP))
            .children(items)
    };
    div()
        .id("plugin-status-bar")
        .w_full()
        .h(px(HEIGHT))
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(PADDING_X))
        .bg(color(theme::surface()))
        .border_t_1()
        .border_color(color(theme::border()))
        .text_size(px(theme::SMALL_SIZE))
        .child(group(left))
        .child(group(right))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{AnyWindowHandle, Context, Render, size};

    use super::*;

    struct BarView {
        entries: Vec<StatusEntry>,
        on_command: StatusCommand,
    }

    impl Render for BarView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            status_bar(self.entries.clone(), self.on_command.clone())
        }
    }

    fn entry(plugin: &str, align: StatusAlign, text: &str, icon: &str) -> StatusEntry {
        StatusEntry {
            plugin: PluginId::new(plugin).expect("plugin id"),
            item: StatusItem {
                id: format!("{text}-item"),
                align,
                text: text.to_owned(),
                icon: Some(icon.to_owned()),
                tooltip: None,
                command: None,
            },
        }
    }

    #[test]
    fn renders_left_and_right_items() {
        if gpui_kit::platform::current_headless_renderer()
            .ok()
            .flatten()
            .is_none()
        {
            eprintln!("no headless renderer; skipping the status bar render");
            return;
        }

        let mut cx = crate::test_support::headless_context();

        let entries = vec![
            entry("alpha", StatusAlign::Left, "Ready", "check"),
            entry("beta", StatusAlign::Right, "2 warnings", "triangle-alert"),
        ];
        let on_command: StatusCommand = Rc::new(|_, _, _, _| {});
        let slot: Rc<RefCell<Option<gpui_kit::Entity<BarView>>>> = Rc::new(RefCell::new(None));
        let handle = cx
            .open_window(size(px(600.0), px(400.0)), {
                let slot = slot.clone();
                move |_window, cx| {
                    let view = cx.new(|_| BarView {
                        entries: entries.clone(),
                        on_command,
                    });
                    *slot.borrow_mut() = Some(view.clone());
                    view
                }
            })
            .expect("window");
        let handle: AnyWindowHandle = handle.into();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .expect("render");

        cx.update_window(handle, |_, window, _| {
            assert!(
                window.try_find_by_label("Ready").is_some(),
                "the left item must be in the accessibility tree"
            );
            assert!(
                window.try_find_by_label("2 warnings").is_some(),
                "the right item must be in the accessibility tree"
            );
        })
        .expect("assertions");
    }
}
