//! The adjusted preview base and the brightness, contrast, and saturation sliders.

use super::super::*;

impl MediaView {
    /// Rebuild the downscaled preview base and its adjusted texture from the source.
    pub(in crate::media) fn rebuild_preview(&mut self, cx: &mut Context<Self>) {
        let Content::Image(doc) = &mut self.content else {
            return;
        };
        let source = doc.source.clone();
        let adjustments = doc.adjustments;
        doc.preview_rev = doc.preview_rev.wrapping_add(1);
        let revision = doc.preview_rev;
        doc.preview_base = None;
        cx.spawn(async move |view, cx| {
            let (base, texture) = cx
                .background_executor()
                .spawn(async move {
                    let base = image_doc::preview_base(&source);
                    let adjusted = if adjustments.is_identity() {
                        (*base).clone()
                    } else {
                        image_doc::apply_adjustments(&base, &adjustments)
                    };
                    let texture = image_doc::texture(adjusted);
                    (base, texture)
                })
                .await;
            view.update(cx, |view, cx| {
                let Content::Image(doc) = &mut view.content else {
                    return;
                };
                if doc.preview_rev != revision {
                    return;
                }
                doc.preview_base = Some(base);
                doc.texture = Some(texture);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Recompute only the adjusted texture, keeping the existing preview base.
    pub(in crate::media) fn refresh_adjustments(&mut self, cx: &mut Context<Self>) {
        let Content::Image(doc) = &mut self.content else {
            return;
        };
        let Some(base) = doc.preview_base.clone() else {
            self.rebuild_preview(cx);
            return;
        };
        let adjustments = doc.adjustments;
        doc.preview_rev = doc.preview_rev.wrapping_add(1);
        let revision = doc.preview_rev;
        cx.spawn(async move |view, cx| {
            let texture = cx
                .background_executor()
                .spawn(async move {
                    let adjusted = if adjustments.is_identity() {
                        (*base).clone()
                    } else {
                        image_doc::apply_adjustments(&base, &adjustments)
                    };
                    image_doc::texture(adjusted)
                })
                .await;
            view.update(cx, |view, cx| {
                let Content::Image(doc) = &mut view.content else {
                    return;
                };
                if doc.preview_rev != revision {
                    return;
                }
                doc.texture = Some(texture);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(in crate::media) fn set_adjustment(
        &mut self,
        field: AdjustmentField,
        value: f32,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let Content::Image(doc) = &mut self.content else {
            return;
        };
        if doc.saving || !doc.is_raster() {
            return;
        }
        match field {
            AdjustmentField::Brightness => doc.adjustments.brightness = value,
            AdjustmentField::Contrast => doc.adjustments.contrast = value,
            AdjustmentField::Saturation => doc.adjustments.saturation = value,
        }
        self.error = None;
        self.notice = None;
        self.mark_edited(cx);
        self.refresh_adjustments(cx);
        cx.notify();
    }

    pub(in crate::media) fn set_sliders(
        &self,
        value: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for slider in [
            self.image.sliders.brightness.clone(),
            self.image.sliders.contrast.clone(),
            self.image.sliders.saturation.clone(),
        ] {
            slider.update(cx, |state, cx| state.set_value(value, window, cx));
        }
    }

    pub(in crate::media) fn reset_adjustments(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let Content::Image(doc) = &mut self.content else {
            return;
        };
        if doc.saving || !doc.is_raster() {
            return;
        }
        doc.adjustments = Adjustments::default();
        self.set_sliders(0.0, window, cx);
        self.error = None;
        self.notice = None;
        self.rebuild_preview(cx);
        cx.notify();
    }
}
