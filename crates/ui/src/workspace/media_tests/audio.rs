//! Audio playback and volume keys.

use super::helpers::{PROJECT_FILES, active_media, media_tabs, wait_until, write_test_audio};

#[test]
fn an_audio_file_plays_pauses_and_takes_volume_keys() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }
    let dir = crate::test_support::temp_project("voidterm-media", "audio", PROJECT_FILES);
    let file = dir.join("tone.wav");
    if !write_test_audio(&file) {
        eprintln!("ffmpeg could not generate the audio sample; skipping the audio test");
        return;
    }

    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(file.clone(), window, cx);
        });
    })
    .expect("open audio");
    let media = active_media(&workspace, &cx);
    wait_until(&mut cx, handle, "the audio file to load", |cx| {
        media.read_with(cx, |view, _| view.test_audio_ready())
    });
    assert_eq!(
        media_tabs(&workspace, &cx),
        vec![("tone.wav".to_string(), true)]
    );
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx.capture_screenshot(handle).expect("capture audio viewer");
        image
            .save(format!("{out}/media-audio.png"))
            .expect("save audio screenshot");
    }
    assert!(!media.read_with(&cx, |view, _| view.test_audio_playing()));

    crate::test_support::type_keys(&mut cx, handle, &["space"]);
    crate::test_support::render_frames(&mut cx, handle, 2);
    assert!(media.read_with(&cx, |view, _| view.test_audio_playing()));
    wait_until(&mut cx, handle, "audio playback to advance", |cx| {
        media
            .read_with(cx, |view, _| view.test_audio_position())
            .is_some_and(|position| position > 0.05)
    });
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        let image = cx
            .capture_screenshot(handle)
            .expect("capture playing audio");
        image
            .save(format!("{out}/media-audio-playing.png"))
            .expect("save playing audio screenshot");
    }

    let before = media.read_with(&cx, |view, _| view.test_volume());
    crate::test_support::type_keys(&mut cx, handle, &["up"]);
    crate::test_support::render_frames(&mut cx, handle, 2);
    assert!(
        media.read_with(&cx, |view, _| view.test_volume()) > before,
        "Up should raise the volume"
    );

    crate::test_support::type_keys(&mut cx, handle, &["space"]);
    crate::test_support::render_frames(&mut cx, handle, 2);
    assert!(
        !media.read_with(&cx, |view, _| view.test_audio_playing()),
        "Space should pause audio playback"
    );
    crate::test_support::type_keys(&mut cx, handle, &["home"]);
    crate::test_support::render_frames(&mut cx, handle, 2);
    assert!(
        media
            .read_with(&cx, |view, _| view.test_audio_position())
            .is_some_and(|position| position < 0.05),
        "Home should seek to the start"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
