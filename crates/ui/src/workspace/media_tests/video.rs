//! Video playback and trimming.

use gpui_kit::MouseButton;

use super::helpers::{PROJECT_FILES, active_media, wait_until, write_test_video};

#[test]
fn a_video_plays_and_pauses_in_the_viewer() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }
    let dir = crate::test_support::temp_project("voidterm-media", "play", PROJECT_FILES);
    let video = dir.join("sample.mp4");
    if !write_test_video(&video) {
        eprintln!("ffmpeg could not generate the sample; skipping the video test");
        return;
    }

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
    let media = active_media(&workspace, &cx);
    wait_until(&mut cx, handle, "the first video frame", |cx| {
        media.read_with(cx, |view, _| view.test_video_ready())
    });
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx.capture_screenshot(handle).expect("capture video viewer");
        image
            .save(format!("{out}/media-video.png"))
            .expect("save video screenshot");
    }
    assert!(!media.read_with(&cx, |view, _| view.test_video_playing()));
    let has_audio = media
        .read_with(&cx, |view, _| view.test_video_has_audio())
        .unwrap_or(false);

    crate::test_support::type_keys(&mut cx, handle, &["space"]);
    crate::test_support::render_frames(&mut cx, handle, 2);
    assert!(media.read_with(&cx, |view, _| view.test_video_playing()));
    if has_audio {
        assert!(
            media.read_with(&cx, |view, _| view.test_video_audio_active()),
            "a muxed video should start its audio stream"
        );
    }
    wait_until(&mut cx, handle, "playback to advance", |cx| {
        media
            .read_with(cx, |view, _| view.test_video_position())
            .is_some_and(|position| position > 0.05)
    });
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx
            .capture_screenshot(handle)
            .expect("capture playing video");
        image
            .save(format!("{out}/media-video-playing.png"))
            .expect("save playing screenshot");
    }

    crate::test_support::type_keys(&mut cx, handle, &["space"]);
    crate::test_support::render_frames(&mut cx, handle, 2);
    assert!(
        !media.read_with(&cx, |view, _| view.test_video_playing()),
        "Space should pause playback"
    );
    assert!(
        !media.read_with(&cx, |view, _| view.test_video_audio_active()),
        "pausing should stop the audio stream"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_video_clip_is_trimmed_with_handles_and_shortcuts() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }
    let dir = crate::test_support::temp_project("voidterm-media", "trim", PROJECT_FILES);
    let video = dir.join("sample.mp4");
    if !write_test_video(&video) {
        eprintln!("ffmpeg could not generate the sample; skipping the clip test");
        return;
    }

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
    let media = active_media(&workspace, &cx);
    wait_until(&mut cx, handle, "the video timeline", |cx| {
        media.read_with(cx, |view, _| {
            view.test_video_ready() && view.test_timeline_bounds().is_some()
        })
    });
    let bounds = media
        .read_with(&cx, |view, _| view.test_timeline_bounds())
        .expect("timeline bounds");
    let left = bounds.origin.x.as_f32();
    let right = left + bounds.size.width.as_f32();
    let width = bounds.size.width.as_f32();
    let middle_y = bounds.origin.y.as_f32() + bounds.size.height.as_f32() / 2.0;

    // Drag the end handle from the right edge to 75%.
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, right - 1.0, middle_y);
    crate::test_support::mouse_move(
        &mut cx,
        handle,
        left + width * 0.75,
        middle_y,
        Some(MouseButton::Left),
    );
    crate::test_support::mouse_up(&mut cx, handle, left + width * 0.75, middle_y);
    crate::test_support::render_frames(&mut cx, handle, 2);
    wait_until(&mut cx, handle, "the clip end handle to move", |cx| {
        media
            .read_with(cx, |view, _| view.test_video_clip())
            .is_some_and(|(_, end)| (1.35..=1.65).contains(&end))
    });

    // Drag the start handle from the left edge to 25%.
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, left + 1.0, middle_y);
    crate::test_support::mouse_move(
        &mut cx,
        handle,
        left + width * 0.25,
        middle_y,
        Some(MouseButton::Left),
    );
    crate::test_support::mouse_up(&mut cx, handle, left + width * 0.25, middle_y);
    crate::test_support::render_frames(&mut cx, handle, 2);
    wait_until(&mut cx, handle, "the clip start handle to move", |cx| {
        media
            .read_with(cx, |view, _| view.test_video_clip())
            .is_some_and(|(start, _)| (0.35..=0.65).contains(&start))
    });
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx
            .capture_screenshot(handle)
            .expect("capture trimmed video");
        image
            .save(format!("{out}/media-video-trim.png"))
            .expect("save trim screenshot");
    }

    // Seek away from the handles and mark a new clip end with the keyboard.
    let seek_x = left + width * 0.625;
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, seek_x, middle_y);
    crate::test_support::mouse_up(&mut cx, handle, seek_x, middle_y);
    crate::test_support::render_frames(&mut cx, handle, 2);
    wait_until(&mut cx, handle, "the playhead to seek", |cx| {
        media
            .read_with(cx, |view, _| view.test_video_position())
            .is_some_and(|position| (1.1..=1.4).contains(&position))
    });
    crate::test_support::type_keys(&mut cx, handle, &["o"]);
    crate::test_support::render_frames(&mut cx, handle, 2);
    wait_until(&mut cx, handle, "End here to move the clip end", |cx| {
        media
            .read_with(cx, |view, _| view.test_video_clip())
            .is_some_and(|(_, end)| (1.1..=1.4).contains(&end))
    });

    // Play the selected range: it starts at the clip start and stops at its end.
    media.update(&mut cx, |view, cx| view.test_play_clip(cx));
    crate::test_support::render_frames(&mut cx, handle, 2);
    assert!(media.read_with(&cx, |view, _| view.test_video_playing()));
    assert!(
        media
            .read_with(&cx, |view, _| view.test_video_stop_at())
            .flatten()
            .is_some(),
        "clip playback should set an end stop"
    );
    let (start, end) = media
        .read_with(&cx, |view, _| view.test_video_clip())
        .expect("clip");
    assert!(end > start);
    wait_until(&mut cx, handle, "clip playback to stop at its end", |cx| {
        media.read_with(cx, |view, _| {
            !view.test_video_playing()
                && view.test_video_stop_at() == Some(None)
                && view
                    .test_video_position()
                    .is_some_and(|position| (position - end).abs() < 0.15)
        })
    });

    media.update(&mut cx, |view, cx| view.test_reset_clip(cx));
    let (start, end) = media
        .read_with(&cx, |view, _| view.test_video_clip())
        .expect("clip");
    assert!(start.abs() < 0.001);
    assert!(end > 1.8, "reset should restore the full duration: {end}");
    let _ = std::fs::remove_dir_all(&dir);
}
