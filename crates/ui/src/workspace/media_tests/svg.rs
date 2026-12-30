//! SVG previews render as high-resolution, read-only vectors.

use super::helpers::{PROJECT_FILES, active_media, wait_until, write_svg};

#[test]
fn an_svg_opens_as_a_high_resolution_read_only_preview() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }
    let dir = crate::test_support::temp_project("voidterm-media", "svg", PROJECT_FILES);
    let file = dir.join("badge.svg");
    write_svg(&file);

    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(file.clone(), window, cx);
        });
    })
    .expect("open svg");
    let media = active_media(&workspace, &cx);
    wait_until(&mut cx, handle, "the SVG preview", |cx| {
        media.read_with(cx, |view, _| view.test_image_ready())
    });
    assert_eq!(
        media.read_with(&cx, |view, _| view.test_image_dimensions()),
        Some((2048, 1365))
    );
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx.capture_screenshot(handle).expect("capture svg viewer");
        image
            .save(format!("{out}/media-svg.png"))
            .expect("save svg screenshot");
    }
    crate::test_support::type_keys(&mut cx, handle, &["r"]);
    crate::test_support::render_frames(&mut cx, handle, 3);
    assert_eq!(
        media.read_with(&cx, |view, _| view.test_image_dimensions()),
        Some((2048, 1365)),
        "an SVG is a vector preview and must not be rotated as a raster image"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
