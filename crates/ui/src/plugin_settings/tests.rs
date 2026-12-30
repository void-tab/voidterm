//! The approval page's render coverage: the rows, the actions, and the capability review.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AnyWindowHandle, Context, IntoElement, Render, Window, px, size};
use plugin::{Capability, PluginId};

use super::rows::{ApproveAction, ToggleAction};
use super::*;

struct PageView {
    rows: Vec<PluginRow>,
    on_approve: ApproveAction,
    on_toggle: ToggleAction,
}

impl Render for PageView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        plugin_settings_page(
            self.rows.clone(),
            self.on_approve.clone(),
            self.on_toggle.clone(),
        )
    }
}

fn row(id: &str, name: &str, approved: bool, enabled: bool) -> PluginRow {
    PluginRow {
        id: PluginId::new(id).expect("plugin id"),
        name: name.to_owned(),
        version: "1.2.0".to_owned(),
        approved,
        enabled,
        capabilities: vec![Capability::FilesystemRead, Capability::Network],
        granted: if approved {
            vec![Capability::FilesystemRead]
        } else {
            Vec::new()
        },
        tools: vec!["search".to_owned()],
        problem: (!approved).then(|| "Capability grant needs approval.".to_owned()),
        request: Rc::new(RefCell::new(None)),
        review: None,
    }
}

#[test]
fn renders_approved_and_unapproved_rows() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the plugin settings render");
        return;
    }

    let mut cx = crate::test_support::headless_context();

    let on_approve: ApproveAction = Rc::new(|_, _, _| {});
    let on_toggle: ToggleAction = Rc::new(|_, _, _, _| {});
    let rows = vec![
        row("alpha", "Alpha Plugin", true, true),
        row("beta", "Beta Plugin", false, false),
    ];
    let slot: Rc<RefCell<Option<gpui_kit::Entity<PageView>>>> = Rc::new(RefCell::new(None));
    let handle = cx
        .open_window(size(px(900.0), px(700.0)), {
            let slot = slot.clone();
            move |_window, cx| {
                let view = cx.new(|_| PageView {
                    rows: rows.clone(),
                    on_approve: on_approve.clone(),
                    on_toggle: on_toggle.clone(),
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
            .expect("capture the plugin settings");
        image
            .save(format!("{out}/settings-plugins.png"))
            .expect("save plugin settings screenshot");
    }

    cx.update_window(handle, |_, window, _| {
        assert!(
            window.try_find_by_label("Alpha Plugin").is_some(),
            "the approved plugin name must be in the accessibility tree"
        );
        assert!(
            window.try_find_by_label("Beta Plugin").is_some(),
            "the unapproved plugin name must be in the accessibility tree"
        );
        assert!(
            window.try_find_by_label("Disable").is_some(),
            "an approved, enabled plugin shows a disable button"
        );
        assert!(
            window
                .try_find_by_label("Review capability grant")
                .is_some(),
            "an unapproved plugin shows the review action"
        );
        assert!(
            window.try_find_by_label("Approve").is_some(),
            "an unapproved plugin shows the approve action"
        );
    })
    .expect("assertions");
}

#[test]
fn the_review_lists_the_capabilities_the_plugin_declared() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the plugin settings render");
        return;
    }

    let mut cx = crate::test_support::headless_context();

    let handle = cx
        .open_window(size(px(900.0), px(700.0)), move |_window, cx| {
            cx.new(|cx| {
                CapabilityReview::new(
                    cx,
                    PluginId::new("dev.test.review").expect("plugin id"),
                    "Review Plugin".to_owned(),
                    vec![Capability::Network, Capability::Notes],
                    Rc::new(|_granted, _window, _cx| {}),
                    Rc::new(|_window, _cx| {}),
                )
            })
        })
        .expect("window");
    let handle: AnyWindowHandle = handle.into();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render");
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx
            .capture_screenshot(handle)
            .expect("capture the plugin review");
        image
            .save(format!("{out}/plugin-review.png"))
            .expect("save plugin review screenshot");
    }

    // Every declared capability is listed with what it allows, so the user can
    // answer the review.
    cx.update_window(handle, |_, window, _| {
        assert!(
            window
                .try_find_by_label("make outbound network requests")
                .is_some(),
            "the review must say what a declared capability allows"
        );
        assert!(
            window
                .try_find_by_label("write findings and notes into project Markdown")
                .is_some(),
            "the review must list every declared capability"
        );
    })
    .expect("assertions");
}
