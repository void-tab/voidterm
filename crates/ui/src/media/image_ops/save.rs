//! Writing the edited image back to disk and updating the document afterwards.

use super::super::*;

impl MediaView {
    pub(in crate::media) fn save_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Content::Image(doc) = &mut self.content else {
            return;
        };
        if doc.saving || !doc.is_dirty() {
            return;
        }
        let Some(format) = doc.format else {
            return;
        };
        let source = doc.source.clone();
        let adjustments = doc.adjustments;
        let stamp = doc.loaded_stamp;
        doc.saving = true;
        self.revision = self.revision.wrapping_add(1);
        let revision = self.revision;
        self.busy = Some(SharedString::from("Saving…"));
        self.error = None;
        self.notice = None;
        let path = self.path.clone();
        let service = Arc::clone(&self.service);
        cx.spawn_in(window, async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    image_doc::save(&service, &path, &source, &adjustments, format, stamp)
                })
                .await;
            cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    if view.revision == revision {
                        view.image_saved(result, window, cx);
                    }
                })
                .ok();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(in crate::media) fn image_saved(
        &mut self,
        result: Result<image::RgbaImage, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = None;
        match result {
            Ok(image) => {
                let name = self.file_name();
                self.error = None;
                self.notice = Some(SharedString::from(format!("Saved {name}")));
                if let Content::Image(doc) = &mut self.content {
                    doc.source = Arc::new(image);
                    doc.adjustments = Adjustments::default();
                    doc.source_dirty = false;
                    doc.saving = false;
                    doc.loaded_stamp = stamp_of(&self.path);
                    doc.preview_base = None;
                    doc.crop = None;
                }
                self.image.crop_mode = false;
                self.image.crop_drag = None;
                self.set_sliders(0.0, window, cx);
                self.rebuild_preview(cx);
            }
            Err(error) => {
                self.error = Some(SharedString::from(error));
                if let Content::Image(doc) = &mut self.content {
                    doc.saving = false;
                }
            }
        }
        cx.notify();
    }
}
