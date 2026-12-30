//! Crop mode: entering it, dragging a selection, and applying or cancelling it.

use super::super::*;

impl MediaView {
    pub(in crate::media) fn toggle_crop(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Content::Image(doc) = &mut self.content else {
            return;
        };
        if doc.saving || doc.texture.is_none() || !doc.is_raster() {
            return;
        }
        self.image.crop_mode = !self.image.crop_mode;
        self.image.crop_drag = None;
        self.image.drag = None;
        if self.image.crop_mode {
            doc.crop = None;
            self.image.fit = true;
            self.image.pan = point(px(0.0), px(0.0));
        }
        cx.notify();
    }

    pub(in crate::media) fn cancel_crop(&mut self, cx: &mut Context<Self>) {
        self.image.crop_mode = false;
        self.image.crop_drag = None;
        if let Content::Image(doc) = &mut self.content {
            doc.crop = None;
        }
        cx.notify();
    }

    pub(in crate::media) fn apply_crop(&mut self, cx: &mut Context<Self>) {
        let Content::Image(doc) = &self.content else {
            return;
        };
        let Some(rect) = doc.crop else {
            return;
        };
        self.apply_edit(ImageEdit::Crop(rect), cx);
    }

    pub(in crate::media) fn on_image_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left {
            return;
        }
        self.focus.focus(window, cx);
        if self.busy.is_some() {
            return;
        }
        if !matches!(&self.content, Content::Image(doc) if doc.texture.is_some()) {
            return;
        }
        let Some(rect) = self.image.image_rect.get() else {
            return;
        };
        if event.click_count >= 2 && !self.image.crop_mode {
            self.set_fit(cx);
            return;
        }
        if self.image.crop_mode {
            if point_in(rect, event.position) {
                let anchor = normalize_point(event.position, rect);
                self.image.crop_drag = Some(CropDrag {
                    anchor,
                    current: anchor,
                });
                self.image.drag = None;
                cx.notify();
            }
        } else {
            self.image.drag = Some(Drag::Pan {
                last: event.position,
            });
        }
    }

    pub(in crate::media) fn on_image_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if self.image.crop_mode {
            let Some(drag) = self.image.crop_drag.as_mut() else {
                return;
            };
            let Some(rect) = self.image.image_rect.get() else {
                return;
            };
            drag.current = normalize_point(event.position, rect);
            cx.notify();
        } else if let Some(Drag::Pan { last }) = self.image.drag.as_mut() {
            let dx = event.position.x - last.x;
            let dy = event.position.y - last.y;
            *last = event.position;
            self.image.pan = point(self.image.pan.x + dx, self.image.pan.y + dy);
            self.clamp_pan();
            cx.notify();
        }
    }

    pub(in crate::media) fn on_image_mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.image.crop_mode {
            self.finish_crop_drag(cx);
        } else {
            self.image.drag = None;
        }
    }

    pub(in crate::media) fn on_image_mouse_up_out(&mut self, cx: &mut Context<Self>) {
        if self.image.crop_mode {
            self.finish_crop_drag(cx);
        } else {
            self.image.drag = None;
        }
    }

    pub(in crate::media) fn finish_crop_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.image.crop_drag.take() else {
            return;
        };
        let rect = NormalizedRect::from_points(drag.anchor, drag.current);
        if let Content::Image(doc) = &mut self.content {
            let (width, height) = doc.source.dimensions();
            if rect.pixel_rect(width, height).is_some()
                && rect.width() > 0.002
                && rect.height() > 0.002
            {
                doc.crop = Some(rect);
            }
        }
        cx.notify();
    }

    pub(in crate::media) fn on_image_scroll(
        &mut self,
        event: &ScrollEvent,
        cx: &mut Context<Self>,
    ) {
        if !matches!(&self.content, Content::Image(doc) if doc.texture.is_some()) {
            return;
        }
        let delta = match event.delta {
            ScrollDelta::Pixels(delta) => delta.y.as_f32() / 40.0,
            ScrollDelta::Lines(delta) => delta.y,
        };
        if delta.abs() < f32::EPSILON {
            return;
        }
        let factor = scroll_zoom_factor(delta);
        self.zoom_by(factor, Some(event.position), cx);
        cx.stop_propagation();
    }
}
