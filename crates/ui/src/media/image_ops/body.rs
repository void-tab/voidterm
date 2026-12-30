//! The image canvas: painting the texture, pixelated preview, outline, and crop overlay.

use super::super::*;

impl MediaView {
    pub(in crate::media) fn render_image_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Content::Image(doc) = &self.content else {
            return div().into_any_element();
        };
        let Some(texture) = doc.texture.clone() else {
            return primitives::empty_state(
                IconName::LoaderCircle,
                "Loading image",
                "Decoding the picture\u{2026}",
                theme::muted(),
            )
            .into_any_element();
        };
        let natural = doc.size();
        let fit = self.image.fit;
        let zoom = self.image.zoom;
        let pan = self.image.pan;
        let crop_mode = self.image.crop_mode;
        let selection = doc.crop.or_else(|| {
            self.image
                .crop_drag
                .map(|drag| NormalizedRect::from_points(drag.anchor, drag.current))
        });
        let viewport = self.image.viewport.clone();
        let image_rect = self.image.image_rect.clone();
        let pixelated = self.image.pixelated.clone();
        let source = doc.source.clone();
        let allow_pixelated = doc.is_raster();
        let pixel_from_source = allow_pixelated && doc.adjustments.is_identity();
        let pixel_revision = doc.preview_rev;
        let border = Hsla::from(color(theme::border()));
        let accent = Hsla::from(color(theme::accent()));
        let canvas_element = canvas(
            move |bounds, _, _| {
                viewport.set(Some(bounds));
            },
            move |bounds, _, window, _| {
                let rect = image_layout(bounds, natural, fit, zoom, pan);
                image_rect.set(Some(rect));
                let scale = rect.size.width.as_f32() / natural.0.max(1) as f32;
                let visible = rect.intersect(&bounds);
                let mut painted = false;
                if allow_pixelated
                    && scale >= 1.0
                    && visible.size.width > px(0.0)
                    && visible.size.height > px(0.0)
                {
                    painted = paint_pixelated(
                        window,
                        PixelatedPaint {
                            cache: &pixelated,
                            bounds,
                            rect,
                            visible,
                            source: &source,
                            pixel_from_source,
                            revision: pixel_revision,
                            texture: &texture,
                        },
                    );
                } else {
                    let mut cache = pixelated.borrow_mut();
                    if cache.is_some() {
                        *cache = None;
                    }
                }
                if !painted
                    && let Err(error) = window.paint_image(
                        bounds,
                        rect,
                        image_corners(bounds, rect),
                        texture,
                        0,
                        false,
                    )
                {
                    tracing::debug!(%error, "media: image paint failed");
                }
                paint_outline(window, rect, border);
                if crop_mode && let Some(selection) = selection {
                    paint_crop_overlay(window, rect, selection, accent);
                }
            },
        )
        .size_full();
        div()
            .id(("media-image-body", self.id))
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, window, cx| {
                    view.on_image_mouse_down(event, window, cx)
                }),
            )
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                view.on_image_mouse_move(event, cx)
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _: &MouseUpEvent, _, cx| view.on_image_mouse_up(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _: &MouseUpEvent, _, cx| view.on_image_mouse_up_out(cx)),
            )
            .on_scroll(
                cx.listener(|view, event: &ScrollEvent, _, cx| view.on_image_scroll(event, cx)),
            )
            .child(canvas_element)
            .into_any_element()
    }
}
