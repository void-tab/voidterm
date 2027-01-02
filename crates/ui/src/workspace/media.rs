//! Opening media files in tabs.

use super::*;

use crate::media::{MediaView, MediaViewEvent};

impl Workspace {
    /// Open `path` in a media tab in the active space.
    pub(super) fn open_media_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reveal_in_tree(&path, cx);
        let Some(space) = self.spaces.active else {
            return;
        };
        let view = self.new_media_view(path, window, cx);
        let focus = view.read(cx).focus_handle(cx);
        self.show_file_pane(space, Pane::Media(view), focus, window, cx);
    }

    /// A media view wired to the window: focus entering or leaving repaints its split,
    /// and the first edit pins its preview tab.
    pub(super) fn new_media_view(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<MediaView> {
        let service = Arc::clone(&self.file_service);
        let view = cx.new(|cx| MediaView::new_with_service(path, service, window, cx));
        let focus = view.read(cx).focus_handle(cx);
        self.content
            .pane_focus
            .push(cx.on_focus_in(&focus, window, |_, _, cx| cx.notify()));
        self.content
            .pane_focus
            .push(cx.on_focus_out(&focus, window, |_, _, _, cx| cx.notify()));
        let subscription = cx.subscribe(&view, |workspace, _, _: &MediaViewEvent, cx| {
            workspace.code_edited(cx);
        });
        self.content.code_events.push(subscription);
        view
    }

    /// Rebuild a saved media pane for session restore.
    pub(super) fn restored_media_pane(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Pane {
        Pane::Media(self.new_media_view(path, window, cx))
    }
}
