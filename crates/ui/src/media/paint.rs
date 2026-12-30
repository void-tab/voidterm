//! Painting and layout helpers for the media viewer.

use super::*;

pub(super) fn floating_surface() -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .rounded(px(theme::RADIUS + 2.0))
        .bg(color(theme::surface()))
        .border_1()
        .border_color(color(theme::border()))
        .shadow_md()
        // A press on the overlay is not a press on the media under it.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// A laid-out row of floating controls. The row itself has no surface.
pub(super) fn floating_controls() -> Div {
    div().flex().flex_row().items_center().gap(px(6.0))
}

/// A floating pill for a readout, chip, timeline, or slider cluster.
pub(super) fn floating_pill() -> Div {
    floating_surface()
        .gap(px(6.0))
        .px(px(8.0))
        .py(px(4.0))
        .min_h(px(26.0))
        .flex_shrink_0()
}

/// A floating numeric readout.
pub(super) fn floating_readout(text: impl Into<SharedString>) -> Div {
    floating_pill()
        .justify_center()
        .text_size(px(11.5))
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(color(theme::muted()))
        .child(text.into())
}

/// A floating small label chip.
pub(super) fn floating_chip(text: impl Into<SharedString>) -> Div {
    floating_pill()
        .justify_center()
        .text_size(px(10.5))
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(color(theme::muted()))
        .child(text.into())
}

/// Corner radii for the painted image: a corner is rounded only when the image
/// actually reaches that corner of the viewer, so letterboxed images stay square.
pub(super) fn image_corners(bounds: Bounds<Pixels>, rect: Bounds<Pixels>) -> Corners<Pixels> {
    let radius = px(theme::PANEL_RADIUS);
    let zero = px(0.0);
    let visible = bounds.intersect(&rect);
    if visible.size.width <= px(0.0) || visible.size.height <= px(0.0) {
        return Corners::default();
    }
    let eps = px(0.5);
    let bounds_right = bounds.origin.x + bounds.size.width;
    let bounds_bottom = bounds.origin.y + bounds.size.height;
    let visible_right = visible.origin.x + visible.size.width;
    let visible_bottom = visible.origin.y + visible.size.height;
    let left = (visible.origin.x - bounds.origin.x).abs() <= eps;
    let right = (visible_right - bounds_right).abs() <= eps;
    let top = (visible.origin.y - bounds.origin.y).abs() <= eps;
    let bottom = (visible_bottom - bounds_bottom).abs() <= eps;
    Corners {
        top_left: if left && top { radius } else { zero },
        top_right: if right && top { radius } else { zero },
        bottom_right: if right && bottom { radius } else { zero },
        bottom_left: if left && bottom { radius } else { zero },
    }
}

/// A floating card carrying a status line.
pub(super) fn status_card(
    icon: IconName,
    message: impl Into<SharedString>,
    tint: u32,
) -> AnyElement {
    floating_surface()
        .w_full()
        .max_w(px(560.0))
        .px(px(10.0))
        .py(px(6.0))
        .child(primitives::status_banner(icon, message, tint))
        .into_any_element()
}

/// Stack floating rows along the top centre of the media body.
pub(super) fn floating_top(rows: Vec<AnyElement>) -> AnyElement {
    div()
        .absolute()
        .top(px(42.0))
        .left(px(12.0))
        .right(px(12.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.0))
        .children(rows)
        .into_any_element()
}

/// Stack floating rows along the bottom centre of the media body.
pub(super) fn floating_bottom(rows: Vec<AnyElement>) -> AnyElement {
    div()
        .absolute()
        .bottom(px(12.0))
        .left(px(12.0))
        .right(px(12.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.0))
        .children(rows)
        .into_any_element()
}

// -------------------------------------------------------------------------
// Layout and painting helpers

/// Zoom factor for one scroll event's wheel delta. Positive delta is a wheel-up notch,
/// which zooms in.
pub(super) fn scroll_zoom_factor(delta: f32) -> f32 {
    (1.0 + delta * 0.12).clamp(0.5, 2.0)
}

/// Resolve a zoom request against the image's smallest useful scale: fit for a large
/// image, actual pixels for a small one. Zooming out clamps there, and snaps to the
/// boundary when it lands within [`ZOOM_SNAP_RATIO`] of it.
pub(super) fn resolve_zoom(old_scale: f32, factor: f32, fit_scale: f32) -> ZoomTarget {
    let min_scale = fit_scale.min(1.0);
    let requested = old_scale * factor;
    if requested <= min_scale || (factor < 1.0 && requested <= min_scale * ZOOM_SNAP_RATIO) {
        if fit_scale <= 1.0 {
            ZoomTarget::Fit
        } else {
            ZoomTarget::Actual
        }
    } else {
        ZoomTarget::Scale(requested.clamp(min_scale, MAX_ZOOM))
    }
}

/// Scale at which an image, video, or cropped preview stays entirely inside the viewport.
pub(super) fn contain_scale(viewport: Bounds<Pixels>, natural: (u32, u32)) -> f32 {
    let width = viewport.size.width.as_f32().max(1.0);
    let height = viewport.size.height.as_f32().max(1.0);
    let natural_width = natural.0.max(1) as f32;
    let natural_height = natural.1.max(1) as f32;
    (width / natural_width).min(height / natural_height)
}

pub(super) fn current_scale(
    viewport: Bounds<Pixels>,
    natural: (u32, u32),
    fit: bool,
    zoom: f32,
) -> f32 {
    if fit {
        contain_scale(viewport, natural)
    } else {
        zoom
    }
}

pub(super) fn clamped_pan(
    viewport: Bounds<Pixels>,
    natural: (u32, u32),
    scale: f32,
    pan: Point<Pixels>,
) -> Point<Pixels> {
    let image_w = natural.0 as f32 * scale;
    let image_h = natural.1 as f32 * scale;
    let max_x = ((image_w - viewport.size.width.as_f32()) / 2.0).max(0.0);
    let max_y = ((image_h - viewport.size.height.as_f32()) / 2.0).max(0.0);
    point(
        px(pan.x.as_f32().clamp(-max_x, max_x)),
        px(pan.y.as_f32().clamp(-max_y, max_y)),
    )
}

/// Where the image sits in the viewport for the current zoom and pan.
pub(super) fn image_layout(
    viewport: Bounds<Pixels>,
    natural: (u32, u32),
    fit: bool,
    zoom: f32,
    pan: Point<Pixels>,
) -> Bounds<Pixels> {
    let scale = current_scale(viewport, natural, fit, zoom);
    let pan = clamped_pan(viewport, natural, scale, pan);
    let width = natural.0 as f32 * scale;
    let height = natural.1 as f32 * scale;
    let x = viewport.origin.x + (viewport.size.width - px(width)) / 2.0 + pan.x;
    let y = viewport.origin.y + (viewport.size.height - px(height)) / 2.0 + pan.y;
    Bounds::new(point(x, y), size(px(width), px(height)))
}

pub(super) fn point_in(bounds: Bounds<Pixels>, position: Point<Pixels>) -> bool {
    position.x >= bounds.origin.x
        && position.x <= bounds.origin.x + bounds.size.width
        && position.y >= bounds.origin.y
        && position.y <= bounds.origin.y + bounds.size.height
}

pub(super) fn normalize_point(position: Point<Pixels>, bounds: Bounds<Pixels>) -> (f32, f32) {
    let width = bounds.size.width.as_f32();
    let height = bounds.size.height.as_f32();
    if width <= 0.0 || height <= 0.0 {
        return (0.0, 0.0);
    }
    (
        ((position.x - bounds.origin.x).as_f32() / width).clamp(0.0, 1.0),
        ((position.y - bounds.origin.y).as_f32() / height).clamp(0.0, 1.0),
    )
}

/// Largest device-pixel texture generated for pixelated zoom.
const MAX_PIXELATED_DIM: u32 = 8192;

pub(super) fn bounds_bits(bounds: Bounds<Pixels>) -> [u32; 4] {
    [
        bounds.origin.x.as_f32().to_bits(),
        bounds.origin.y.as_f32().to_bits(),
        bounds.size.width.as_f32().to_bits(),
        bounds.size.height.as_f32().to_bits(),
    ]
}

/// What [`paint_pixelated`] draws and where it reads the pixels from.
pub(super) struct PixelatedPaint<'a> {
    pub(super) cache: &'a PixelatedCache,
    pub(super) bounds: Bounds<Pixels>,
    pub(super) rect: Bounds<Pixels>,
    pub(super) visible: Bounds<Pixels>,
    pub(super) source: &'a Arc<image::RgbaImage>,
    pub(super) pixel_from_source: bool,
    pub(super) revision: u64,
    pub(super) texture: &'a Arc<RenderImage>,
}

/// Paint the visible image rectangle with a nearest-neighbour resample when the image
/// is displayed at or above 100%, so zoomed-in pixels stay crisp instead of being
/// blurred by GPU linear filtering.
pub(super) fn paint_pixelated(window: &mut Window, paint: PixelatedPaint<'_>) -> bool {
    let PixelatedPaint {
        cache,
        bounds,
        rect,
        visible,
        source,
        pixel_from_source,
        revision,
        texture,
    } = paint;
    let texture_size = texture.size(0);
    let (data, data_width, data_height, bgra): (&[u8], u32, u32, bool) = if pixel_from_source {
        (
            source.as_raw(),
            source.width().max(1),
            source.height().max(1),
            false,
        )
    } else {
        let Some(bytes) = texture.as_bytes(0) else {
            return false;
        };
        (
            bytes,
            texture_size.width.0.max(1) as u32,
            texture_size.height.0.max(1) as u32,
            true,
        )
    };
    let scale_bits = window.scale_factor().to_bits();
    let key = PixelatedKey {
        revision,
        data_ptr: data.as_ptr() as usize,
        data_len: data.len(),
        data_width,
        data_height,
        bgra,
        rect: bounds_bits(rect),
        visible: bounds_bits(visible),
        scale_bits,
    };
    let cached = cache
        .borrow()
        .as_ref()
        .and_then(|(cached_key, texture)| (*cached_key == key).then(|| texture.clone()));
    let pixel_texture = cached.or_else(|| {
        let texture = pixelate_visible(
            data,
            data_width,
            data_height,
            bgra,
            rect,
            visible,
            window.scale_factor(),
        )?;
        *cache.borrow_mut() = Some((key, texture.clone()));
        Some(texture)
    });
    let Some(pixel_texture) = pixel_texture else {
        return false;
    };
    match window.paint_image(
        bounds,
        visible,
        image_corners(bounds, rect),
        pixel_texture,
        0,
        false,
    ) {
        Ok(()) => true,
        Err(error) => {
            tracing::debug!(%error, "media: pixelated image paint failed");
            false
        }
    }
}

pub(super) fn pixelate_visible(
    data: &[u8],
    data_width: u32,
    data_height: u32,
    bgra: bool,
    rect: Bounds<Pixels>,
    visible: Bounds<Pixels>,
    scale_factor: f32,
) -> Option<Arc<RenderImage>> {
    let data_width = data_width.max(1) as usize;
    let data_height = data_height.max(1) as usize;
    let row_stride = data_width.checked_mul(4)?;
    if data.len() < row_stride.checked_mul(data_height)? {
        return None;
    }
    let rect_width = rect.size.width.as_f32();
    let rect_height = rect.size.height.as_f32();
    if rect_width <= 0.0 || rect_height <= 0.0 {
        return None;
    }
    let visible_width = visible.size.width.as_f32();
    let visible_height = visible.size.height.as_f32();
    if visible_width <= 0.0 || visible_height <= 0.0 {
        return None;
    }
    let device_scale = scale_factor.max(1.0);
    let mut target_width = (visible_width * device_scale).round().max(1.0) as u32;
    let mut target_height = (visible_height * device_scale).round().max(1.0) as u32;
    let longest = target_width.max(target_height);
    if longest > MAX_PIXELATED_DIM {
        let ratio = MAX_PIXELATED_DIM as f32 / longest as f32;
        target_width = ((target_width as f32 * ratio).round() as u32).max(1);
        target_height = ((target_height as f32 * ratio).round() as u32).max(1);
    }
    let step_x = visible_width / target_width as f32;
    let step_y = visible_height / target_height as f32;
    let mut columns = Vec::with_capacity(target_width as usize);
    for tx in 0..target_width {
        let logical_x = visible.origin.x.as_f32() + (tx as f32 + 0.5) * step_x;
        let u = ((logical_x - rect.origin.x.as_f32()) / rect_width).clamp(0.0, 1.0);
        let sx = ((u * data_width as f32).floor() as i64).clamp(0, data_width as i64 - 1);
        columns.push(sx as usize * 4);
    }
    let mut pixels = vec![0u8; target_width as usize * target_height as usize * 4];
    for ty in 0..target_height {
        let logical_y = visible.origin.y.as_f32() + (ty as f32 + 0.5) * step_y;
        let v = ((logical_y - rect.origin.y.as_f32()) / rect_height).clamp(0.0, 1.0);
        let sy = ((v * data_height as f32).floor() as i64).clamp(0, data_height as i64 - 1);
        let source_row = &data[sy as usize * row_stride..(sy as usize + 1) * row_stride];
        let row_start = ty as usize * target_width as usize * 4;
        let target_row = &mut pixels[row_start..row_start + target_width as usize * 4];
        for (tx, &source_offset) in columns.iter().enumerate() {
            let source_pixel = &source_row[source_offset..source_offset + 4];
            let target_pixel = &mut target_row[tx * 4..tx * 4 + 4];
            if bgra {
                target_pixel.copy_from_slice(source_pixel);
            } else {
                target_pixel[0] = source_pixel[2];
                target_pixel[1] = source_pixel[1];
                target_pixel[2] = source_pixel[0];
                target_pixel[3] = source_pixel[3];
            }
        }
    }
    let image = image::RgbaImage::from_raw(target_width, target_height, pixels)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
}

pub(super) fn paint_rect(window: &mut Window, bounds: Bounds<Pixels>, fill: Hsla) {
    let transparent = Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 0.0,
    };
    window.paint_quad(quad(
        bounds,
        0.0,
        fill,
        px(0.0),
        transparent,
        BorderStyle::default(),
    ));
}

pub(super) fn paint_outline(window: &mut Window, bounds: Bounds<Pixels>, stroke: Hsla) {
    let transparent = Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 0.0,
    };
    window.paint_quad(quad(
        bounds,
        0.0,
        transparent,
        px(1.0),
        stroke,
        BorderStyle::default(),
    ));
}

pub(super) fn paint_crop_overlay(
    window: &mut Window,
    image: Bounds<Pixels>,
    selection: NormalizedRect,
    accent: Hsla,
) {
    let left = image.origin.x.as_f32() + image.size.width.as_f32() * selection.x0;
    let top = image.origin.y.as_f32() + image.size.height.as_f32() * selection.y0;
    let right = image.origin.x.as_f32() + image.size.width.as_f32() * selection.x1;
    let bottom = image.origin.y.as_f32() + image.size.height.as_f32() * selection.y1;
    let image_left = image.origin.x.as_f32();
    let image_top = image.origin.y.as_f32();
    let image_right = image_left + image.size.width.as_f32();
    let image_bottom = image_top + image.size.height.as_f32();
    let scrim = Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 0.55,
    };
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
        Bounds::new(
            point(px(x0), px(y0)),
            size(px((x1 - x0).max(0.0)), px((y1 - y0).max(0.0))),
        )
    };
    paint_rect(
        window,
        rect(image_left, image_top, left, image_bottom),
        scrim,
    );
    paint_rect(
        window,
        rect(right, image_top, image_right, image_bottom),
        scrim,
    );
    paint_rect(window, rect(left, image_top, right, top), scrim);
    paint_rect(window, rect(left, bottom, right, image_bottom), scrim);
    let selected = rect(left, top, right, bottom);
    let transparent = Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 0.0,
    };
    window.paint_quad(quad(
        selected,
        0.0,
        transparent,
        px(2.0),
        accent,
        BorderStyle::default(),
    ));
}

/// What [`paint_timeline`] draws on the track.
pub(super) struct TimelinePaint {
    pub(super) duration: f64,
    pub(super) position: f64,
    pub(super) selection: Option<(f64, f64)>,
    pub(super) accent: Hsla,
    pub(super) track_color: Hsla,
    pub(super) transparent: Hsla,
    pub(super) trim_fill: Hsla,
}

pub(super) fn paint_timeline(window: &mut Window, bounds: Bounds<Pixels>, paint: TimelinePaint) {
    let TimelinePaint {
        duration,
        position,
        selection,
        accent,
        track_color,
        transparent,
        trim_fill,
    } = paint;
    let width = bounds.size.width.as_f32();
    let height = bounds.size.height.as_f32();
    if width <= 1.0 || height <= 1.0 {
        return;
    }
    let left = bounds.origin.x.as_f32();
    let top = bounds.origin.y.as_f32();
    let center_y = top + height / 2.0;
    let track_height = 4.0;
    let track_y = center_y - track_height / 2.0;
    let x_of = |time: f64| -> f32 {
        if duration > 0.0 {
            left + (time / duration).clamp(0.0, 1.0) as f32 * width
        } else {
            left
        }
    };
    let mut rounded = |x: f32, y: f32, w: f32, h: f32, radius: f32, fill: Hsla| {
        if w > 0.0 && h > 0.0 {
            window.paint_quad(quad(
                Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
                px(radius),
                fill,
                px(0.0),
                transparent,
                BorderStyle::default(),
            ));
        }
    };
    let selection = selection.filter(|_| duration > 0.0);
    if let Some((clip_in, clip_out)) = selection {
        let in_x = x_of(clip_in);
        let out_x = x_of(clip_out);
        let trimmed = clip_in > 0.001 || clip_out < duration - 0.001;
        if trimmed {
            let scrim = Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.0,
                a: 0.28,
            };
            if in_x > left {
                rounded(left, top + 3.0, in_x - left, height - 6.0, 3.0, scrim);
            }
            if out_x < left + width {
                rounded(
                    out_x,
                    top + 3.0,
                    left + width - out_x,
                    height - 6.0,
                    3.0,
                    scrim,
                );
            }
        }
        rounded(
            in_x,
            top + 3.0,
            (out_x - in_x).max(0.0),
            height - 6.0,
            3.0,
            trim_fill,
        );
    }
    rounded(
        left,
        track_y,
        width,
        track_height,
        track_height / 2.0,
        track_color,
    );
    if duration > 0.0 {
        let position_x = x_of(position);
        if position_x > left {
            rounded(
                left,
                track_y,
                position_x - left,
                track_height,
                track_height / 2.0,
                accent,
            );
        }
        if let Some((clip_in, clip_out)) = selection {
            let handle_width = 5.0;
            let handle_height = (height - 6.0).min(16.0);
            let grip = Hsla {
                h: 0.0,
                s: 0.0,
                l: 1.0,
                a: 0.65,
            };
            for marker in [clip_in, clip_out] {
                let marker_x = x_of(marker);
                rounded(
                    marker_x - handle_width / 2.0,
                    center_y - handle_height / 2.0,
                    handle_width,
                    handle_height,
                    2.0,
                    accent,
                );
                rounded(
                    marker_x - 0.5,
                    center_y - (handle_height - 6.0) / 2.0,
                    1.0,
                    (handle_height - 6.0).max(2.0),
                    0.5,
                    grip,
                );
            }
        }
        let thumb = 12.0;
        rounded(
            position_x - thumb / 2.0,
            center_y - thumb / 2.0,
            thumb,
            thumb,
            thumb / 2.0,
            accent,
        );
    }
}
