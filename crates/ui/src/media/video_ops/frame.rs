//! Video frame extraction for display, plus saving the current frame to disk.

use super::super::*;

impl MediaView {
    pub(in crate::media) fn request_video_frame(&mut self, time: f64, cx: &mut Context<Self>) {
        let Content::Video(doc) = &mut self.content else {
            return;
        };
        doc.frame_request = doc.frame_request.wrapping_add(1);
        let request = doc.frame_request;
        let meta = doc.meta.clone();
        let path = self.path.clone();
        let time = if meta.duration > 0.0 {
            time.clamp(0.0, meta.duration)
        } else {
            time.max(0.0)
        };
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { video::extract_frame(&path, time, &meta) })
                .await;
            view.update(cx, |view, cx| {
                let Content::Video(doc) = &mut view.content else {
                    return;
                };
                if doc.frame_request != request {
                    return;
                }
                match result {
                    Ok(texture) => {
                        doc.frame = Some(texture);
                        doc.position = time;
                        view.error = None;
                    }
                    Err(error) => {
                        view.error = Some(SharedString::from(error));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(in crate::media) fn save_video_frame(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let position = match &self.content {
            Content::Video(doc) => doc.position,
            _ => return,
        };
        self.busy = Some(SharedString::from("Saving frame…"));
        self.error = None;
        self.notice = None;
        let path = self.path.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { video::export_frame(&path, position) })
                .await;
            view.update(cx, |view, cx| {
                view.busy = None;
                match result {
                    Ok(path) => {
                        let name = path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string());
                        view.notice = Some(SharedString::from(format!("Saved frame to {name}")));
                        view.error = None;
                    }
                    Err(error) => {
                        view.error = Some(SharedString::from(error));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}
