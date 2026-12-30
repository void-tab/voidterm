//! Applying destructive raster edits (rotate, flip, crop) to the working source.

use super::super::*;

impl MediaView {
    pub(in crate::media) fn apply_edit(&mut self, edit: ImageEdit, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Content::Image(doc) = &mut self.content else {
            return;
        };
        if doc.saving || doc.texture.is_none() || !doc.is_raster() {
            return;
        }
        let source = doc.source.clone();
        self.revision = self.revision.wrapping_add(1);
        let revision = self.revision;
        self.busy = Some(SharedString::from(edit.label()));
        self.error = None;
        self.notice = None;
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { edit.apply(&source) })
                .await;
            view.update(cx, |view, cx| {
                if view.revision != revision {
                    return;
                }
                view.busy = None;
                let Some(source) = result else {
                    view.error = Some(SharedString::from("The crop selected no pixels"));
                    cx.notify();
                    return;
                };
                if let Content::Image(doc) = &mut view.content {
                    doc.source = Arc::new(source);
                    doc.source_dirty = true;
                    doc.crop = None;
                    view.image.crop_mode = false;
                    view.image.crop_drag = None;
                    view.mark_edited(cx);
                    view.rebuild_preview(cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}
