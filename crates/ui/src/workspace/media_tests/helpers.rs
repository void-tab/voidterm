//! Shared fixtures for the media tests.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use gpui_kit::{
    AnyWindowHandle, Entity, HeadlessAppContext, PlatformInput, ScrollDelta, ScrollEvent, point, px,
};

use crate::media::MediaView;
use crate::workspace::Workspace;

pub(super) const PROJECT_FILES: &[(&str, &str)] =
    &[("note.md", "# Note\n"), ("voidterm.toml", "[project]\n")];

pub(super) fn write_test_video(path: &Path) -> bool {
    Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=15:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-shortest",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-y",
        ])
        .arg(path)
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

pub(super) fn write_test_audio(path: &Path) -> bool {
    Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1.2",
            "-y",
        ])
        .arg(path)
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

pub(super) fn write_svg(path: &Path) {
    std::fs::write(
        path,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80" viewBox="0 0 120 80">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#4f8cff"/>
      <stop offset="1" stop-color="#17b897"/>
    </linearGradient>
  </defs>
  <rect width="120" height="80" rx="12" fill="url(#bg)"/>
  <circle cx="36" cy="40" r="18" fill="#ffffff" fill-opacity="0.9"/>
  <text x="66" y="47" font-family="sans-serif" font-size="18" font-weight="700" fill="#ffffff">SVG</text>
</svg>"##,
    )
    .expect("write test svg");
}

pub(super) fn write_large_png(path: &Path) {
    let image = image::RgbaImage::from_fn(1600, 900, |x, y| {
        if (x / 20 + y / 20) % 2 == 0 {
            image::Rgba([40, 70, 110, 255])
        } else {
            image::Rgba([220, 180, 90, 255])
        }
    });
    image.save(path).expect("write large test image");
}

pub(super) fn write_png(path: &Path) {
    let image = image::RgbaImage::from_fn(320, 180, |x, y| {
        let pixel = match (x < 160, y < 90) {
            (true, true) => image::Rgba([235, 90, 70, 255]),
            (false, true) => image::Rgba([70, 140, 235, 255]),
            (true, false) => image::Rgba([90, 200, 120, 255]),
            (false, false) => image::Rgba([240, 200, 60, 255]),
        };
        if (x / 20 + y / 20) % 2 == 0 {
            image::Rgba([pixel[0] / 2 + 20, pixel[1] / 2 + 20, pixel[2] / 2 + 20, 255])
        } else {
            pixel
        }
    });
    image.save(path).expect("write test image");
}

pub(super) fn media_tabs(
    workspace: &Entity<Workspace>,
    cx: &HeadlessAppContext,
) -> Vec<(String, bool)> {
    workspace.read_with(cx, |workspace, cx| {
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space");
        entry
            .tabs
            .iter()
            .filter_map(|tab| {
                let view = tab.media_view()?;
                Some((view.read(cx).name().to_string(), view.read(cx).is_preview()))
            })
            .collect()
    })
}

pub(super) fn active_media(
    workspace: &Entity<Workspace>,
    cx: &HeadlessAppContext,
) -> Entity<MediaView> {
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space")
            .tabs
            .iter()
            .find_map(|tab| tab.media_view())
            .expect("a media view")
    })
}

pub(super) fn wheel(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    x: f32,
    y: f32,
    lines: f32,
) {
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_event(
            PlatformInput::Scroll(ScrollEvent {
                position: point(px(x), px(y)),
                delta: ScrollDelta::Lines(point(0.0, lines)),
                ..Default::default()
            }),
            cx,
        )
    })
    .expect("wheel");
}

pub(super) fn wait_until(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    what: &str,
    mut ready: impl FnMut(&HeadlessAppContext) -> bool,
) {
    for _ in 0..400 {
        cx.run_until_parked();
        crate::test_support::render_frames(cx, handle, 1);
        if ready(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out waiting for {what}");
}
