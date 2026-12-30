//! The right-click menu: a small floating list of actions.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::{Positioner, TestSupportExt as _};
use gpui_kit::component::Icon;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, IntoElement, MouseButton, Pixels, Point, SharedString, Window,
    deferred, div, px,
};

use crate::theme::{self, color};

pub(crate) struct MenuItem {
    pub label: SharedString,
    pub icon: IconName,
    /// The action id handed back to the caller.
    pub action: usize,
    /// Draw a divider above this row, on top of the label heuristic.
    pub separator_before: bool,
    /// The key hint the row shows on the right, when the command has one.
    pub shortcut: Option<SharedString>,
}

/// The height of a context menu row.
const ROW_HEIGHT: f32 = 30.0;
/// The narrowest a menu gets, and the widest.
const MIN_WIDTH: f32 = 200.0;
const MAX_WIDTH: f32 = 340.0;
/// The width of one character of the row's label and of its shortcut hint, at the
/// sizes they are drawn. An estimate is enough for a menu: the panel hugs its
/// longest row instead of being wider than it.
const LABEL_CHAR: f32 = 7.0;
const SHORTCUT_CHAR: f32 = 5.9;
/// The row's chrome: the padding on both sides, the icon, and the gaps around it.
const ROW_CHROME: f32 = 58.0;

/// The width of the menu: its widest row, label and shortcut side by side.
fn menu_width(items: &[MenuItem]) -> f32 {
    items
        .iter()
        .map(|item| {
            let label = item.label.chars().count() as f32 * LABEL_CHAR;
            let shortcut = item
                .shortcut
                .as_ref()
                .map(|shortcut| shortcut.chars().count() as f32 * SHORTCUT_CHAR)
                .unwrap_or(0.0);
            label + shortcut + ROW_CHROME
        })
        .fold(MIN_WIDTH, f32::max)
        .min(MAX_WIDTH)
}

/// Draw the menu at a window position. The caller keeps the id → action mapping.
#[allow(clippy::type_complexity)]
pub(crate) fn context_menu(
    position: Point<Pixels>,
    items: Vec<MenuItem>,
    on_pick: Rc<dyn Fn(usize, &mut Window, &mut App)>,
) -> AnyElement {
    context_menu_with_highlight(position, items, None, on_pick)
}

/// Draw the menu with one row highlighted by keyboard navigation.
#[allow(clippy::type_complexity)]
pub(crate) fn context_menu_with_highlight(
    position: Point<Pixels>,
    items: Vec<MenuItem>,
    highlight: Option<usize>,
    on_pick: Rc<dyn Fn(usize, &mut Window, &mut App)>,
) -> AnyElement {
    let width = menu_width(&items);
    let mut rows: Vec<AnyElement> = Vec::with_capacity(items.len() * 2);
    let mut previous: Option<SharedString> = None;
    for item in items {
        let divider = previous.is_some()
            && (item.separator_before
                || previous
                    .as_deref()
                    .is_some_and(|previous| starts_group(previous, &item.label)));
        if divider {
            rows.push(
                div()
                    .w_full()
                    .h(px(1.0))
                    .flex_shrink_0()
                    .bg(color(theme::border()))
                    .into_any_element(),
            );
        }
        let on_pick = on_pick.clone();
        let action = item.action;
        let active = highlight == Some(action);
        let mut cells: Vec<AnyElement> = Vec::with_capacity(3);
        cells.push(
            Icon::new(item.icon)
                .size(px(14.0))
                .text_color(color(theme::muted()))
                .into_any_element(),
        );
        cells.push(
            div()
                .flex_1()
                .min_w_0()
                .text_ellipsis()
                .child(item.label.clone())
                .into_any_element(),
        );
        if let Some(shortcut) = item.shortcut.clone() {
            cells.push(
                div()
                    .flex_shrink_0()
                    .text_size(px(theme::SMALL_SIZE))
                    .text_color(color(theme::muted()))
                    .child(shortcut)
                    .into_any_element(),
            );
        }
        rows.push(
            div()
                .id(item.label.clone())
                .h(px(ROW_HEIGHT))
                .px(px(12.0))
                .gap(px(10.0))
                .flex()
                .items_center()
                .text_size(px(theme::UI_SIZE))
                .text_color(color(theme::text()))
                .cursor_pointer()
                .when(active, |style| style.bg(color(theme::border())))
                .hover(|style| style.bg(color(theme::border())))
                .children(cells)
                .on_click(move |_, window, cx| on_pick(action, window, cx))
                .test_support()
                .into_any_element(),
        );
        previous = Some(item.label);
    }

    // The menu is a deferred, window-anchored layer: it paints after the panels and the
    // chrome it covers, so no ancestor can clip it, and the positioner keeps it inside the
    // window's content area when the click lands near an edge.
    deferred(
        Positioner::corner(Anchor::TopLeft, position)
            .margin(px(8.0))
            // While the menu is open the elements it covers must not light up as if the
            // pointer were still on them, so the layer takes the mouse from everything
            // behind it.
            .occlude()
            .child(crate::primitives::enter_rise(
                "context-menu-enter",
                div()
                    .id("context-menu")
                    .debug_selector(|| "context-menu".into())
                    .w(px(width))
                    .py_2()
                    .rounded(px(theme::RADIUS))
                    .bg(color(theme::surface()))
                    .border_1()
                    .border_color(color(theme::border()))
                    .shadow_md()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(rows)
                    .test_support(),
                4.0,
            )),
    )
    .with_priority(4)
    .into_any_element()
}

/// A divider opens a new group: splits, then tabs.
fn starts_group(previous: &str, label: &str) -> bool {
    if label.starts_with("Split") {
        !previous.starts_with("Split")
    } else if label.starts_with("New") {
        !previous.starts_with("New")
    } else if label.starts_with("Close") {
        !previous.starts_with("New") && !previous.starts_with("Close")
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str, shortcut: Option<&str>) -> MenuItem {
        MenuItem {
            label: label.into(),
            icon: IconName::Plus,
            action: 0,
            separator_before: false,
            shortcut: shortcut.map(Into::into),
        }
    }

    #[test]
    fn a_menu_is_as_wide_as_its_widest_row() {
        let narrow = menu_width(&[item("Rename", None)]);
        let wide = menu_width(&[item("Insert selection into note", Some("Ctrl+Shift+E"))]);
        assert!(narrow >= MIN_WIDTH, "a menu keeps a floor width");
        assert!(wide > narrow, "the shortcut column widens the menu");
        assert!(wide <= MAX_WIDTH, "a menu keeps a ceiling width");
    }

    /// A view with the menu open at a window position, and nothing else.
    struct MenuProbe {
        position: Point<Pixels>,
    }

    impl Render for MenuProbe {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().relative().child(context_menu(
                self.position,
                vec![item("Pick", None)],
                Rc::new(|_, _, _| {}),
            ))
        }
    }

    /// The menu opens where the click landed, but a click near the window's edge must not
    /// leave the menu hanging off it: the layer is positioned inside the content area.
    #[test]
    fn a_menu_near_the_window_edge_stays_inside_it() {
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AnyWindowHandle, point, size};

        if gpui_kit::platform::current_headless_renderer()
            .ok()
            .flatten()
            .is_none()
        {
            eprintln!("no headless renderer; skipping");
            return;
        }

        let mut cx = crate::test_support::headless_context();
        let handle = cx
            .open_window(size(px(400.0), px(300.0)), |_window, cx| {
                cx.new(|_| MenuProbe {
                    position: point(px(390.0), px(290.0)),
                })
            })
            .expect("window");
        let handle: AnyWindowHandle = handle.into();
        cx.run_until_parked();
        // Let the enter animation settle before measuring the settled position.
        for _ in 0..20 {
            cx.advance_clock(std::time::Duration::from_millis(10));
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .expect("render");
        }

        let menu = cx
            .update_window(handle, |_, window, _| window.try_find("context-menu"))
            .expect("window")
            .expect("the menu was not laid out");
        let bounds = menu.bounds();
        assert!(
            bounds.left() >= px(8.0),
            "the menu hangs off the left: {bounds:?}"
        );
        assert!(
            bounds.top() >= px(8.0),
            "the menu hangs off the top: {bounds:?}"
        );
        assert!(
            bounds.right() <= px(392.0),
            "the menu hangs off the right: {bounds:?}"
        );
        assert!(
            bounds.bottom() <= px(292.0),
            "the menu hangs off the bottom: {bounds:?}"
        );
    }
}
