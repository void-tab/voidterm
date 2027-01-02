//! Unit tests for media kind detection, zoom and pan geometry, and pixel resampling.

use super::*;
use std::path::Path;

fn viewport() -> Bounds<Pixels> {
    Bounds::new(point(px(0.0), px(0.0)), size(px(800.0), px(600.0)))
}

#[test]
fn media_extensions_are_case_insensitive_and_video_is_not_an_image() {
    assert_eq!(
        media_kind(Path::new("a/b/photo.JPG")),
        Some(MediaKind::Image)
    );
    assert_eq!(media_kind(Path::new("icon.svg")), Some(MediaKind::Svg));
    assert_eq!(media_kind(Path::new("clip.MP4")), Some(MediaKind::Video));
    assert_eq!(media_kind(Path::new("song.MP3")), Some(MediaKind::Audio));
    assert_eq!(media_kind(Path::new("voice.ogg")), Some(MediaKind::Audio));
    assert_eq!(media_kind(Path::new("notes.md")), None);
    assert!(is_media_file(Path::new("frame.webp")));
}

#[test]
fn a_wheel_up_scroll_zooms_in_and_wheel_down_zooms_out() {
    assert!(scroll_zoom_factor(1.0) > 1.0);
    assert!(scroll_zoom_factor(-1.0) < 1.0);
    assert_eq!(scroll_zoom_factor(0.0), 1.0);
    assert_eq!(scroll_zoom_factor(100.0), 2.0);
    assert_eq!(scroll_zoom_factor(-100.0), 0.5);
}

#[test]
fn zoom_stops_at_fit_for_large_images_and_snaps_to_it() {
    // Fit is 50%: zooming out from fit cannot shrink the image further.
    assert_eq!(resolve_zoom(0.5, 0.8, 0.5), ZoomTarget::Fit);
    // Zooming in leaves fit normally.
    assert_eq!(resolve_zoom(0.5, 1.25, 0.5), ZoomTarget::Scale(0.625));
    // Zooming out below fit snaps back to fit.
    assert_eq!(resolve_zoom(0.68, 0.8, 0.5), ZoomTarget::Fit);
    // A little above fit but outside the snap band keeps the new scale.
    match resolve_zoom(0.8, 0.8, 0.5) {
        ZoomTarget::Scale(scale) => assert!((scale - 0.64).abs() < 0.0001, "{scale}"),
        other => panic!("expected a scale, got {other:?}"),
    }
    // A request below fit clamps to fit even from a tiny scale.
    assert_eq!(resolve_zoom(0.2, 0.5, 0.5), ZoomTarget::Fit);
}

#[test]
fn zoom_stops_at_actual_pixels_for_small_images() {
    // Fit is 300%: the minimum is 100%, not 300%.
    match resolve_zoom(3.0, 0.8, 3.0) {
        ZoomTarget::Scale(scale) => assert!((scale - 2.4).abs() < 0.0001, "{scale}"),
        other => panic!("expected a scale, got {other:?}"),
    }
    assert_eq!(resolve_zoom(1.25, 0.8, 3.0), ZoomTarget::Actual);
    assert_eq!(resolve_zoom(1.0, 0.8, 3.0), ZoomTarget::Actual);
    match resolve_zoom(1.0, 1.25, 3.0) {
        ZoomTarget::Scale(scale) => assert!((scale - 1.25).abs() < 0.0001, "{scale}"),
        other => panic!("expected a scale, got {other:?}"),
    }
}

#[test]
fn fit_keeps_the_aspect_and_centres_a_small_image() {
    let rect = image_layout(viewport(), (1600, 1000), true, 1.0, point(px(0.0), px(0.0)));
    assert!((rect.size.width.as_f32() - 800.0).abs() < 0.01);
    assert!((rect.size.height.as_f32() - 500.0).abs() < 0.01);
    assert!((rect.origin.y.as_f32() - 50.0).abs() < 0.01);

    let small = image_layout(viewport(), (100, 100), false, 1.0, point(px(0.0), px(0.0)));
    assert_eq!(small.size.width.as_f32(), 100.0);
    assert!((small.origin.x.as_f32() - 350.0).abs() < 0.01);
}

#[test]
fn pixelated_resampling_keeps_hard_pixel_edges() {
    // One row, two pixels: red then blue, resampled to a 20×10 logical rect.
    let source = [255u8, 0, 0, 255, 0, 0, 255, 255];
    let rect = Bounds::new(point(px(0.0), px(0.0)), size(px(20.0), px(10.0)));
    let image = pixelate_visible(&source, 2, 1, false, rect, rect, 1.0).expect("resample");
    assert_eq!(image.size(0).width.0, 20);
    assert_eq!(image.size(0).height.0, 10);
    let bytes = image.as_bytes(0).expect("bgra bytes");
    let pixel = |x: usize| &bytes[x * 4..x * 4 + 4];
    assert_eq!(pixel(0), [0, 0, 255, 255]);
    assert_eq!(pixel(9), [0, 0, 255, 255]);
    assert_eq!(pixel(10), [255, 0, 0, 255]);
    assert_eq!(pixel(19), [255, 0, 0, 255]);

    let hi = pixelate_visible(&source, 2, 1, false, rect, rect, 2.0).expect("hidpi");
    assert_eq!(hi.size(0).width.0, 40);
    let bytes = hi.as_bytes(0).expect("bgra bytes");
    let pixel = |x: usize| &bytes[x * 4..x * 4 + 4];
    assert_eq!(pixel(19), [0, 0, 255, 255]);
    assert_eq!(pixel(20), [255, 0, 0, 255]);
}

#[test]
fn pan_is_clamped_to_the_scaled_image() {
    let pan = clamped_pan(
        viewport(),
        (1600, 1000),
        1.0,
        point(px(5000.0), px(-5000.0)),
    );
    assert_eq!(pan.x.as_f32(), 400.0);
    assert_eq!(pan.y.as_f32(), -200.0);
    let fitted = clamped_pan(viewport(), (1600, 1000), 0.5, point(px(100.0), px(100.0)));
    assert_eq!(fitted.x.as_f32(), 0.0);
    assert_eq!(fitted.y.as_f32(), 0.0);
}

#[test]
fn pointer_mapping_stays_inside_the_image() {
    let rect = Bounds::new(point(px(100.0), px(50.0)), size(px(200.0), px(100.0)));
    assert_eq!(
        normalize_point(point(px(200.0), px(100.0)), rect),
        (0.5, 0.5)
    );
    assert_eq!(
        normalize_point(point(px(-20.0), px(500.0)), rect),
        (0.0, 1.0)
    );
    assert!(point_in(rect, point(px(100.0), px(50.0))));
    assert!(!point_in(rect, point(px(99.0), px(50.0))));
}
