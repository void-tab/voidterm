//! The image viewport: fit and actual size, zooming, panning, and clamping.

use super::super::*;

impl MediaView {
    pub(in crate::media) fn image_size(&self) -> Option<(u32, u32)> {
        match &self.content {
            Content::Image(doc) => Some(doc.size()),
            _ => None,
        }
    }

    pub(in crate::media) fn clamp_pan(&mut self) {
        let Some(natural) = self.image_size() else {
            return;
        };
        let Some(viewport) = self.image.viewport.get() else {
            return;
        };
        let scale = current_scale(viewport, natural, self.image.fit, self.image.zoom);
        self.image.pan = clamped_pan(viewport, natural, scale, self.image.pan);
    }

    pub(in crate::media) fn set_fit(&mut self, cx: &mut Context<Self>) {
        self.image.fit = true;
        self.image.pan = point(px(0.0), px(0.0));
        self.image.drag = None;
        cx.notify();
    }

    pub(in crate::media) fn set_actual(&mut self, cx: &mut Context<Self>) {
        self.image.fit = false;
        self.image.zoom = 1.0;
        self.image.pan = point(px(0.0), px(0.0));
        self.image.drag = None;
        self.clamp_pan();
        cx.notify();
    }

    /// Whether zooming out can still make the image smaller. The minimum is the fit
    /// scale for images larger than the pane, and 100% for images smaller than it.
    pub(in crate::media) fn can_zoom_out(&self, natural: (u32, u32)) -> bool {
        let Some(viewport) = self.image.viewport.get() else {
            return !self.image.fit && self.image.zoom > 1.0;
        };
        let min_scale = contain_scale(viewport, natural).min(1.0);
        let scale = current_scale(viewport, natural, self.image.fit, self.image.zoom);
        scale > min_scale * 1.001
    }

    pub(in crate::media) fn zoom_by(
        &mut self,
        factor: f32,
        anchor: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let Some(natural) = self.image_size() else {
            return;
        };
        let Some(viewport) = self.image.viewport.get() else {
            // Without a painted viewport there is no fit scale to anchor against; never
            // shrink past the image's own pixels.
            if factor < 1.0 && (self.image.fit || self.image.zoom <= 1.0) {
                return;
            }
            self.image.fit = false;
            self.image.zoom = (self.image.zoom * factor).clamp(1.0, MAX_ZOOM);
            cx.notify();
            return;
        };
        let old_rect = self.image.image_rect.get().unwrap_or_else(|| {
            image_layout(
                viewport,
                natural,
                self.image.fit,
                self.image.zoom,
                self.image.pan,
            )
        });
        let old_scale = old_rect.size.width.as_f32() / natural.0 as f32;
        if old_scale <= 0.0 {
            return;
        }
        match resolve_zoom(old_scale, factor, contain_scale(viewport, natural)) {
            ZoomTarget::Fit => {
                self.image.fit = true;
                self.image.zoom = 1.0;
                self.image.pan = point(px(0.0), px(0.0));
            }
            ZoomTarget::Actual => {
                self.image.fit = false;
                self.image.zoom = 1.0;
                self.image.pan = point(px(0.0), px(0.0));
            }
            ZoomTarget::Scale(new_scale) => {
                let anchor = anchor.unwrap_or_else(|| {
                    point(
                        viewport.origin.x + viewport.size.width / 2.0,
                        viewport.origin.y + viewport.size.height / 2.0,
                    )
                });
                let image_x = (anchor.x - old_rect.origin.x).as_f32() / old_scale;
                let image_y = (anchor.y - old_rect.origin.y).as_f32() / old_scale;
                let viewport_cx = viewport.origin.x.as_f32() + viewport.size.width.as_f32() / 2.0;
                let viewport_cy = viewport.origin.y.as_f32() + viewport.size.height.as_f32() / 2.0;
                let new_w = natural.0 as f32 * new_scale;
                let new_h = natural.1 as f32 * new_scale;
                let pan_x = anchor.x.as_f32() - image_x * new_scale - (viewport_cx - new_w / 2.0);
                let pan_y = anchor.y.as_f32() - image_y * new_scale - (viewport_cy - new_h / 2.0);
                self.image.fit = false;
                self.image.zoom = new_scale;
                self.image.pan =
                    clamped_pan(viewport, natural, new_scale, point(px(pan_x), px(pan_y)));
            }
        }
        self.clamp_pan();
        cx.notify();
    }

    pub(in crate::media) fn pan_by(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        if self.image.fit || self.image_size().is_none() {
            return;
        }
        self.image.pan = point(self.image.pan.x + px(dx), self.image.pan.y + px(dy));
        self.clamp_pan();
        cx.notify();
    }
}
