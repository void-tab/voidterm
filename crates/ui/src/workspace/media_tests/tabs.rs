//! Media tabs follow the preview-tab rules, and extensions route to them.

use super::helpers::{PROJECT_FILES, media_tabs, write_png};

#[test]
fn media_files_open_in_preview_tabs_and_keep_a_pinned_tab() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = crate::test_support::temp_project("voidterm-media", "tabs", PROJECT_FILES);
    let first = dir.join("first.png");
    let second = dir.join("second.png");
    let third = dir.join("third.png");
    write_png(&first);
    write_png(&second);
    write_png(&third);

    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(first.clone(), window, cx);
        });
    })
    .expect("open first image");
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 5);
    cx.run_until_parked();
    assert_eq!(
        media_tabs(&workspace, &cx),
        vec![("first.png".to_string(), true)],
        "an image should open in a preview media tab"
    );
    workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space");
        let tab = entry
            .tabs
            .iter()
            .find(|tab| tab.is_media())
            .expect("a media tab");
        assert_eq!(tab.title(cx).as_ref(), "first.png");
    });
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx.capture_screenshot(handle).expect("capture media viewer");
        image
            .save(format!("{out}/media-image.png"))
            .expect("save media screenshot");
    }

    // The second file takes the preview tab's place.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(second.clone(), window, cx);
        });
    })
    .expect("open second image");
    cx.run_until_parked();
    assert_eq!(
        media_tabs(&workspace, &cx),
        vec![("second.png".to_string(), true)],
        "the next image should replace the preview tab"
    );

    // Pin it; the third opens in a tab of its own.
    workspace.update(&mut cx, |workspace, cx| {
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space");
        let view = entry
            .tabs
            .iter()
            .find_map(|tab| tab.media_view())
            .expect("a media view");
        view.update(cx, |view, cx| view.pin(cx));
    });
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(third.clone(), window, cx);
        });
    })
    .expect("open third image");
    cx.run_until_parked();
    let tabs = media_tabs(&workspace, &cx);
    assert_eq!(tabs.len(), 2, "the pinned tab should stay: {tabs:?}");
    assert!(tabs.contains(&("second.png".to_string(), false)));
    assert!(tabs.contains(&("third.png".to_string(), true)));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_video_extension_routes_to_the_media_view() {
    // Routing does not decode the file, so an empty file is enough to prove the
    // tab type; the player reports the decode error itself.
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }
    let dir = crate::test_support::temp_project("voidterm-media", "video", PROJECT_FILES);
    let video = dir.join("clip.mp4");
    std::fs::write(&video, b"not really a video").expect("write placeholder");

    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(video.clone(), window, cx);
        });
    })
    .expect("open video");
    cx.run_until_parked();
    assert_eq!(
        media_tabs(&workspace, &cx),
        vec![("clip.mp4".to_string(), true)],
        "a video should open in a preview media tab"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
