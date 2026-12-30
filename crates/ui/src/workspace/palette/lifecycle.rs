//! Opening, filling, and closing the palette.

use super::*;

impl Workspace {
    /// Open the command palette over the window.
    ///
    /// The palette takes the focus; it gives it back when it closes. The terminal it
    /// acts on is the one that had the focus when it opened, because a focused
    /// terminal is no longer the answer while the palette holds the focus.
    pub(in crate::workspace) fn open_palette(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_overlays();
        let terminal = self.focused_terminal(window, cx);
        let restore = terminal
            .as_ref()
            .map(|terminal| terminal.read(cx).focus_handle(cx))
            .or_else(|| self.document_focus_handle(cx))
            .or(Some(self.focus.clone()));
        let root = self.files_root(cx);
        self.documents.palette_request += 1;
        let request = self.documents.palette_request;
        let sections = self.palette_sections(terminal.as_ref(), cx);
        let state = cx.new(|cx| CommandState::new(window, cx));
        self.overlays.palette = Some(Palette {
            state,
            sections,
            terminal,
            restore,
        });
        if let Some(palette) = self.overlays.palette.as_ref() {
            let handle = palette.state.read(cx).focus_handle(cx);
            handle.focus(window, cx);
        }
        // The file walk runs off the window's thread: the palette opens at once on the
        // commands and context rows, and the Files section fills in when the walk lands.
        let scan_root = root.clone();
        cx.spawn_in(window, async move |workspace, cx| {
            let files = cx
                .background_executor()
                .spawn(async move { palette_files(&scan_root) })
                .await;
            cx.update(|_window, cx| {
                workspace
                    .update(cx, |workspace, cx| {
                        workspace.fill_palette_files(request, &root, files, cx);
                    })
                    .ok();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Fill the palette's Files section once the walk of `root` lands.
    fn fill_palette_files(
        &mut self,
        request: u64,
        root: &Path,
        files: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.documents.palette_request != request {
            return;
        }
        let Some(palette) = self.overlays.palette.as_mut() else {
            return;
        };
        let rows = palette_file_rows(root, files);
        if let Some(section) = palette
            .sections
            .iter_mut()
            .find(|section| section.heading.as_ref() == "Files")
        {
            section.rows = rows;
        }
        cx.notify();
    }

    /// Close the command palette and give the focus back.
    pub(in crate::workspace) fn close_palette(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(palette) = self.overlays.palette.take() else {
            return;
        };
        if let Some(handle) = palette.restore {
            handle.focus(window, cx);
        }
        cx.notify();
    }

    /// The document editor's focus handle, when a document is open.
    fn document_focus_handle(&self, cx: &App) -> Option<FocusHandle> {
        let document = self.document(self.spaces.active?, cx)?;
        Some(document.state.read(cx).focus_handle(cx))
    }
}
