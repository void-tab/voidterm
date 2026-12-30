//! Probing a video file and turning the result into viewer content.

use super::super::*;

impl MediaView {
    pub(in crate::media) fn begin_video_probe(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.revision = self.revision.wrapping_add(1);
        let revision = self.revision;
        self.reset_view_state();
        self.content = Content::Loading(SharedString::from("Reading video…"));
        let path = self.path.clone();
        cx.spawn_in(window, async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { video::probe(&path) })
                .await;
            cx.update(|_window, cx| {
                view.update(cx, |view, cx| {
                    if view.revision == revision {
                        view.video_probed(result, cx);
                    }
                })
                .ok();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(in crate::media) fn video_probed(
        &mut self,
        result: Result<VideoMeta, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(meta) => {
                let doc = VideoDoc::new(meta);
                self.content = Content::Video(doc);
                self.request_video_frame(0.0, cx);
            }
            Err(error) => {
                self.content = Content::Failed(SharedString::from(error));
            }
        }
        cx.notify();
    }
}
