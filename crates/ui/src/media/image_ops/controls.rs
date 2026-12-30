//! The image toolbar, the save/revert actions, and the adjustment and crop rows.

use super::super::*;

impl MediaView {
    pub(in crate::media) fn render_image_main_controls(
        &self,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Content::Image(doc) = &self.content else {
            return div().into_any_element();
        };
        let ready = doc.texture.is_some() && self.busy.is_none() && !doc.saving;
        let natural = doc.size();
        let zoom_label = match self.image.viewport.get() {
            Some(viewport) => format!(
                "{:.0}%",
                current_scale(viewport, natural, self.image.fit, self.image.zoom) * 100.0
            ),
            None => {
                if self.image.fit {
                    "Fit".to_owned()
                } else {
                    format!("{:.0}%", self.image.zoom * 100.0)
                }
            }
        };
        let actual_selected = !self.image.fit && (self.image.zoom - 1.0).abs() < 0.001;
        let can_zoom_out = self.can_zoom_out(natural);
        let mut controls =
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(
                    primitives::tool_button(("media-fit", self.id))
                        .label("Fit")
                        .floating()
                        .selected(self.image.fit)
                        .tooltip("Fit to pane (Ctrl+0)")
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.set_fit(cx))),
                )
                .child(
                    primitives::tool_button(("media-actual", self.id))
                        .label("100%")
                        .floating()
                        .selected(actual_selected)
                        .disabled(!ready)
                        .tooltip("Actual size (Ctrl+1)")
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.set_actual(cx))),
                )
                .child(
                    primitives::tool_button(("media-zoom-out", self.id))
                        .icon(IconName::ZoomOut)
                        .floating()
                        .disabled(!ready || !can_zoom_out)
                        .tooltip("Zoom out (Ctrl+-)")
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| {
                            view.zoom_by(1.0 / ZOOM_STEP, None, cx)
                        })),
                )
                .child(floating_readout(zoom_label).min_w(px(52.0)))
                .child(
                    primitives::tool_button(("media-zoom-in", self.id))
                        .icon(IconName::ZoomIn)
                        .floating()
                        .disabled(!ready)
                        .tooltip("Zoom in (Ctrl+=)")
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| {
                            view.zoom_by(ZOOM_STEP, None, cx)
                        })),
                );
        if doc.is_raster() {
            controls = controls
                .child(
                    primitives::tool_button(("media-rotate-left", self.id))
                        .icon(IconName::RotateCcw)
                        .floating()
                        .tooltip("Rotate left")
                        .disabled(!ready || self.image.crop_mode)
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| {
                            view.apply_edit(ImageEdit::RotateCcw, cx)
                        })),
                )
                .child(
                    primitives::tool_button(("media-rotate-right", self.id))
                        .icon(IconName::RotateCw)
                        .floating()
                        .tooltip("Rotate right")
                        .disabled(!ready || self.image.crop_mode)
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| {
                            view.apply_edit(ImageEdit::RotateCw, cx)
                        })),
                )
                .child(
                    primitives::tool_button(("media-flip-horizontal", self.id))
                        .icon(IconName::FlipHorizontal2)
                        .floating()
                        .tooltip("Flip horizontally")
                        .disabled(!ready || self.image.crop_mode)
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| {
                            view.apply_edit(ImageEdit::FlipHorizontal, cx)
                        })),
                )
                .child(
                    primitives::tool_button(("media-flip-vertical", self.id))
                        .icon(IconName::FlipVertical2)
                        .floating()
                        .tooltip("Flip vertically")
                        .disabled(!ready || self.image.crop_mode)
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| {
                            view.apply_edit(ImageEdit::FlipVertical, cx)
                        })),
                )
                .child(
                    primitives::tool_button(("media-crop", self.id))
                        .icon(IconName::Crop)
                        .label("Crop")
                        .floating()
                        .selected(self.image.crop_mode)
                        .tooltip("Crop the image")
                        .disabled(!ready)
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.toggle_crop(cx))),
                )
                .child(
                    primitives::tool_button(("media-adjust", self.id))
                        .icon(IconName::SlidersHorizontal)
                        .label("Adjust")
                        .floating()
                        .selected(self.image.show_adjust)
                        .tooltip("Brightness, contrast and saturation")
                        .disabled(!ready)
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| {
                            if view.busy.is_some() {
                                return;
                            }
                            view.image.show_adjust = !view.image.show_adjust;
                            cx.notify();
                        })),
                );
        } else {
            let label = match doc.vector_size {
                Some((width, height)) => format!("SVG · {width:.0}×{height:.0} vector"),
                None => "SVG · vector preview".to_owned(),
            };
            controls = controls.child(floating_chip(label));
        }
        controls.into_any_element()
    }

    pub(in crate::media) fn render_image_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let Content::Image(doc) = &self.content else {
            return div().into_any_element();
        };
        let ready = doc.texture.is_some() && self.busy.is_none() && !doc.saving;
        let dirty = doc.is_dirty() && !doc.saving;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .child(
                primitives::tool_button(("media-revert", self.id))
                    .icon(IconName::Undo2)
                    .label("Revert")
                    .floating()
                    .tooltip("Discard edits and reload the file")
                    .disabled(!dirty)
                    .on_click(cx.listener(|view, _: &ClickEvent, window, cx| {
                        view.revert_image(window, cx)
                    })),
            )
            .child(
                primitives::tool_button(("media-save", self.id))
                    .icon(IconName::Save)
                    .label(if doc.saving { "Saving…" } else { "Save" })
                    .primary()
                    .floating()
                    .tooltip("Save the edited image (Ctrl+S)")
                    .disabled(!ready || !dirty || doc.saving)
                    .on_click(
                        cx.listener(|view, _: &ClickEvent, window, cx| view.save_image(window, cx)),
                    ),
            )
            .into_any_element()
    }

    pub(in crate::media) fn render_adjust_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.image.show_adjust {
            return None;
        }
        let Content::Image(doc) = &self.content else {
            return None;
        };
        let enabled = doc.texture.is_some() && self.busy.is_none() && !doc.saving;
        let adjustments = doc.adjustments;
        Some(
            floating_controls()
                .w_full()
                .max_w(px(1040.0))
                .flex_wrap()
                .justify_center()
                .child(floating_pill().child(primitives::slider_field(
                    "Brightness",
                    &self.image.sliders.brightness,
                    format!("{:+.0}", adjustments.brightness),
                    !enabled,
                    140.0,
                )))
                .child(floating_pill().child(primitives::slider_field(
                    "Contrast",
                    &self.image.sliders.contrast,
                    format!("{:+.0}", adjustments.contrast),
                    !enabled,
                    140.0,
                )))
                .child(floating_pill().child(primitives::slider_field(
                    "Saturation",
                    &self.image.sliders.saturation,
                    format!("{:+.0}", adjustments.saturation),
                    !enabled,
                    140.0,
                )))
                .child(
                    primitives::tool_button(("media-adjust-reset", self.id))
                        .icon(IconName::RotateCcw)
                        .label("Reset")
                        .floating()
                        .disabled(!enabled || adjustments.is_identity())
                        .on_click(cx.listener(|view, _: &ClickEvent, window, cx| {
                            view.reset_adjustments(window, cx)
                        })),
                )
                .into_any_element(),
        )
    }

    pub(in crate::media) fn render_crop_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.image.crop_mode {
            return None;
        }
        let Content::Image(doc) = &self.content else {
            return None;
        };
        let enabled = doc.texture.is_some() && self.busy.is_none() && !doc.saving;
        let has_selection = doc.crop.is_some();
        let hint = if has_selection {
            "Drag again to change the crop, then apply."
        } else {
            "Drag over the image to choose the crop area."
        };
        Some(
            floating_controls()
                .w_full()
                .max_w(px(720.0))
                .child(
                    floating_pill()
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.0))
                        .child(
                            div()
                                .size(px(22.0))
                                .rounded(px(6.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .flex_shrink_0()
                                .bg(color(theme::accent()).opacity(0.12))
                                .child(
                                    Icon::new(IconName::Crop)
                                        .size(px(12.0))
                                        .text_color(color(theme::accent())),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(11.5))
                                .text_color(color(theme::muted()))
                                .child(hint),
                        ),
                )
                .child(
                    primitives::tool_button(("media-crop-cancel", self.id))
                        .label("Cancel")
                        .floating()
                        .disabled(!enabled)
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.cancel_crop(cx))),
                )
                .child(
                    primitives::tool_button(("media-crop-apply", self.id))
                        .label("Apply crop")
                        .primary()
                        .floating()
                        .disabled(!enabled || !has_selection)
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.apply_crop(cx))),
                )
                .into_any_element(),
        )
    }
}
