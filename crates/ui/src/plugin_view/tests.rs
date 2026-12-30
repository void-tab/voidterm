use super::*;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, size};
use plugin::view::{
    ButtonNode, ButtonVariant, Container, ListItem, ListView, MarkShape, RowAction, RowMark, Tone,
};
use std::cell::RefCell;

fn sample() -> Node {
    Node::Column(Container {
        gap: Some(10.0),
        align: None,
        justify: None,
        scroll: false,
        children: vec![
            Node::Heading {
                text: "Listeners".to_owned(),
                level: 2,
            },
            Node::List(ListView {
                id: "listeners".to_owned(),
                items: vec![ListItem {
                    id: "l1".to_owned(),
                    title: "0.0.0.0:4444".to_owned(),
                    subtitle: Some("2 connections · cooked".to_owned()),
                    icon: Some("radio".to_owned()),
                    badge: Some("listening".to_owned()),
                    status: Some(Tone::Success),
                    mark: None,
                    actions: vec![
                        RowAction {
                            id: "stop".to_owned(),
                            label: "Stop".to_owned(),
                            icon: Some("square".to_owned()),
                            variant: Some(ButtonVariant::Danger),
                        },
                        RowAction {
                            id: "focus".to_owned(),
                            label: "Focus".to_owned(),
                            icon: None,
                            variant: None,
                        },
                    ],
                }],
                selected: Some("l1".to_owned()),
            }),
            Node::Button(ButtonNode {
                id: "new".to_owned(),
                label: "New listener".to_owned(),
                variant: Some(ButtonVariant::Primary),
                icon: None,
                disabled: false,
            }),
        ],
    })
}

#[test]
fn renders_the_spec_sample() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the plugin view render");
        return;
    }

    let mut cx = crate::test_support::headless_context();

    let on_event: super::EventHandler = Rc::new(|_, _, _| {});
    let slot: Rc<RefCell<Option<Entity<PluginView>>>> = Rc::new(RefCell::new(None));
    let node = sample();
    let handle = cx
        .open_window(size(px(900.0), px(700.0)), {
            let slot = slot.clone();
            move |window, cx| {
                let view = cx.new(|cx| {
                    PluginView::new(
                        "test-pane".to_owned(),
                        node.clone(),
                        on_event,
                        None,
                        window,
                        cx,
                    )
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
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx
            .capture_screenshot(handle)
            .expect("capture the plugin view");
        image
            .save(format!("{out}/plugin-view.png"))
            .expect("save plugin view screenshot");
    }

    cx.update_window(handle, |_, window, _| {
        assert!(
            window.try_find_by_label("Listeners").is_some(),
            "the heading must be in the accessibility tree"
        );
        assert!(
            window.try_find_by_label("New listener").is_some(),
            "the button label must be in the accessibility tree"
        );
    })
    .expect("assertions");
}

/// A row with a mark: the host draws the shape, the way a space row wears one.
fn marked() -> Node {
    Node::Column(Container {
        gap: Some(10.0),
        align: None,
        justify: None,
        scroll: false,
        children: vec![Node::List(ListView {
            id: "revshells".to_owned(),
            items: vec![ListItem {
                id: "listener-1".to_owned(),
                title: "0.0.0.0:4444".to_owned(),
                subtitle: Some("waiting".to_owned()),
                icon: None,
                badge: None,
                status: Some(Tone::Success),
                mark: Some(RowMark {
                    shape: MarkShape::Triangle,
                    swatch: Some("listener".to_owned()),
                }),
                actions: Vec::new(),
            }],
            selected: None,
        })],
    })
}

#[test]
fn a_marked_row_draws_its_mark() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the plugin view render");
        return;
    }

    let mut cx = crate::test_support::headless_context();

    let on_event: super::EventHandler = Rc::new(|_, _, _| {});
    let node = marked();
    let handle = cx
        .open_window(size(px(320.0), px(400.0)), move |window, cx| {
            cx.new(|cx| {
                PluginView::new(
                    "marked".to_owned(),
                    node.clone(),
                    on_event,
                    None,
                    window,
                    cx,
                )
            })
        })
        .expect("window");
    let handle: AnyWindowHandle = handle.into();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render");

    cx.update_window(handle, |_, window, _| {
        assert!(
            window
                .try_find("plugin-view/marked/root.0.0/mark/listener-1")
                .is_some(),
            "the row must carry its mark"
        );
    })
    .expect("assertions");
}
