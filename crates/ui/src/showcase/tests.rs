//! The showcase render test: it lays out the sheet and opens the sample dialog.

use gpui_kit::AnyWindowHandle;
use gpui_kit::test::TestWindowExt as _;

use super::*;

#[test]
fn renders_the_showcase_and_opens_its_dialog() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the showcase render");
        return;
    }

    let mut cx = crate::test_support::headless_context();
    cx.update(|cx| {
        crate::theme::activate(Theme::preset(ThemePreset::Void));
        crate::workspace::sync_component_theme(cx);
    });

    let handle = cx
        .open_window(size(px(1200.0), px(1400.0)), |window, cx| {
            cx.new(|cx| Showcase::new(window, cx))
        })
        .expect("window");
    let handle: AnyWindowHandle = handle.into();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render");

    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx.capture_screenshot(handle).expect("capture the showcase");
        image
            .save(format!("{out}/showcase.png"))
            .expect("save showcase screenshot");
    }
    cx.update_window(handle, |_, window, _| {
        assert!(
            window.try_find("showcase-open-dialog").is_some(),
            "the showcase renders its dialog action"
        );
    })
    .expect("assertions");

    cx.update_window(handle, |_, window, cx| {
        window.click("showcase-open-dialog", cx);
    })
    .expect("click");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render");
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx
            .capture_screenshot(handle)
            .expect("capture the showcase dialog");
        image
            .save(format!("{out}/showcase-dialog.png"))
            .expect("save showcase dialog screenshot");
    }
    cx.update_window(handle, |_, window, _| {
        assert!(
            window.try_find("showcase-dialog-cancel").is_some(),
            "the sample dialog opens"
        );
    })
    .expect("assertions");
}
