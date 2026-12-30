//! Image cropping and zoom behaviour.

use gpui_kit::MouseButton;

use super::helpers::{PROJECT_FILES, active_media, wait_until, wheel, write_large_png, write_png};

#[test]
fn an_image_is_cropped_and_saved_from_the_viewer() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }
    let dir = crate::test_support::temp_project("voidterm-media", "crop", PROJECT_FILES);
    let file = dir.join("photo.png");
    write_png(&file);

    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(file.clone(), window, cx);
        });
    })
    .expect("open image");
    let media = active_media(&workspace, &cx);
    wait_until(&mut cx, handle, "the image to load", |cx| {
        media.read_with(cx, |view, _| view.test_image_ready())
    });

    crate::test_support::type_keys(&mut cx, handle, &["c"]);
    crate::test_support::render_frames(&mut cx, handle, 2);
    let rect = media
        .read_with(&cx, |view, _| view.test_image_rect())
        .expect("the painted image rectangle");
    let left = rect.origin.x.as_f32();
    let top = rect.origin.y.as_f32();
    let width = rect.size.width.as_f32();
    let height = rect.size.height.as_f32();
    let (x0, y0) = (left + width * 0.25, top + height * 0.25);
    let (x1, y1) = (left + width * 0.75, top + height * 0.75);
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, x0, y0);
    crate::test_support::mouse_move(&mut cx, handle, x1, y1, Some(MouseButton::Left));
    crate::test_support::mouse_up(&mut cx, handle, x1, y1);
    crate::test_support::render_frames(&mut cx, handle, 3);
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx.capture_screenshot(handle).expect("capture crop mode");
        image
            .save(format!("{out}/media-crop.png"))
            .expect("save crop screenshot");
    }
    crate::test_support::type_keys(&mut cx, handle, &["enter"]);
    crate::test_support::render_frames(&mut cx, handle, 2);

    wait_until(&mut cx, handle, "the crop to finish", |cx| {
        media.read_with(cx, |view, _| {
            !view.test_busy() && view.test_image_dimensions() == Some((160, 90))
        })
    });
    assert!(
        !media.read_with(&cx, |view, _| view.is_preview()),
        "editing should pin the media tab"
    );

    crate::test_support::type_keys(&mut cx, handle, &["ctrl-s"]);
    wait_until(&mut cx, handle, "the cropped image to save", |cx| {
        let saved = image::image_dimensions(&file).ok();
        saved == Some((160, 90)) && !media.read_with(cx, |view, _| view.test_busy())
    });
    assert_eq!(
        image::image_dimensions(&file).expect("the saved image"),
        (160, 90)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn image_zoom_stops_at_fit_snaps_and_pixelates_when_zoomed_in() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }
    let dir = crate::test_support::temp_project("voidterm-media", "zoom", PROJECT_FILES);
    let file = dir.join("large.png");
    write_large_png(&file);

    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(file.clone(), window, cx);
        });
    })
    .expect("open image");
    let media = active_media(&workspace, &cx);
    wait_until(&mut cx, handle, "the image and its paint rect", |cx| {
        media.read_with(cx, |view, _| {
            view.test_image_ready() && view.test_image_rect().is_some()
        })
    });
    let rect = media
        .read_with(&cx, |view, _| view.test_image_rect())
        .expect("image rect");
    let fit_scale = rect.size.width.as_f32() / 1600.0;
    let center_x = rect.origin.x.as_f32() + rect.size.width.as_f32() / 2.0;
    let center_y = rect.origin.y.as_f32() + rect.size.height.as_f32() / 2.0;
    assert!(
        fit_scale < 1.0,
        "test image should fit below 100%: {fit_scale}"
    );
    assert!(media.read_with(&cx, |view, _| view.test_image_fit()));

    // Zooming out from fit cannot make the image smaller.
    wheel(&mut cx, handle, center_x, center_y, -1.0);
    crate::test_support::render_frames(&mut cx, handle, 2);
    assert!(media.read_with(&cx, |view, _| view.test_image_fit()));
    let scaled_rect = media
        .read_with(&cx, |view, _| view.test_image_rect())
        .expect("image rect");
    assert!(
        (scaled_rect.size.width.as_f32() / 1600.0 - fit_scale).abs() < 0.002,
        "wheel down at fit should keep the fit scale"
    );

    // Zooming in enough to pass 100% switches to nearest-neighbour pixels.
    for _ in 0..8 {
        wheel(&mut cx, handle, center_x, center_y, 1.0);
        crate::test_support::render_frames(&mut cx, handle, 1);
    }
    let zoomed_rect = media
        .read_with(&cx, |view, _| view.test_image_rect())
        .expect("image rect");
    let zoomed_scale = zoomed_rect.size.width.as_f32() / 1600.0;
    assert!(zoomed_scale >= 1.0, "zoomed scale {zoomed_scale}");
    assert!(!media.read_with(&cx, |view, _| view.test_image_fit()));
    assert!(
        media.read_with(&cx, |view, _| view.test_image_pixelated()),
        "a raster image at or above 100% should use a nearest-neighbour texture"
    );
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx
            .capture_screenshot(handle)
            .expect("capture pixelated zoom");
        image
            .save(format!("{out}/media-zoom-pixelated.png"))
            .expect("save pixelated screenshot");
    }

    // Zooming back out eventually snaps exactly to Fit, with no pan left over.
    for _ in 0..24 {
        wheel(&mut cx, handle, center_x, center_y, -1.0);
        crate::test_support::render_frames(&mut cx, handle, 1);
        if media.read_with(&cx, |view, _| view.test_image_fit()) {
            break;
        }
    }
    assert!(
        media.read_with(&cx, |view, _| view.test_image_fit()),
        "zooming out should snap to Fit"
    );
    let snapped = media
        .read_with(&cx, |view, _| view.test_image_rect())
        .expect("image rect");
    assert!(
        (snapped.size.width.as_f32() / 1600.0 - fit_scale).abs() < 0.002,
        "snapped scale should equal fit"
    );
    let pan = media.read_with(&cx, |view, _| view.test_image_pan());
    assert_eq!(pan.x.as_f32(), 0.0);
    assert_eq!(pan.y.as_f32(), 0.0);
    assert!(
        !media.read_with(&cx, |view, _| view.test_image_pixelated()),
        "the pixelated cache should be released when back below 100%"
    );

    // One more wheel-down at Fit changes nothing.
    wheel(&mut cx, handle, center_x, center_y, -1.0);
    crate::test_support::render_frames(&mut cx, handle, 2);
    let after = media
        .read_with(&cx, |view, _| view.test_image_rect())
        .expect("image rect");
    assert_eq!(after, snapped);
    let _ = std::fs::remove_dir_all(&dir);
}
