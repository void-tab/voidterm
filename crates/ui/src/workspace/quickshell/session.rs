//! Running and settling quickshell sessions: the shell's events, the captured
//! transcript, and committing it back into the note's block or tab.

use gpui_kit::{Context, Entity};

use super::super::{Pane, Workspace};
use super::transcript::transcript;

use crate::snippets::{CaptureHeader, detect_mode};
use crate::terminal_view::quickshell::{Quickshell, QuickshellEvent};

/// What became of a tab's quickshell when its session ended.
enum TabSettle {
    /// The quickshell is not one of a tab's: the caller settles it as a note
    /// shell.
    NotTab,
    /// The transcript could not be stored: the tab and its entry stay.
    Kept,
    /// The transcript is in the note and the tab closed.
    Settled,
}

impl Workspace {
    /// The quickshell reported something about the session it runs.
    pub(super) fn quickshell_event(
        &mut self,
        quickshell: Entity<Quickshell>,
        event: QuickshellEvent,
        cx: &mut Context<Self>,
    ) {
        let QuickshellEvent::Settle = event else {
            return;
        };
        self.settle_quickshell(quickshell, cx);
    }

    /// The session is over: its transcript becomes the block's text.
    pub(in crate::workspace) fn settle_quickshell(
        &mut self,
        quickshell: Entity<Quickshell>,
        cx: &mut Context<Self>,
    ) {
        // A quickshell in a tab settles into the block it came from, or into
        // the space's note when it stands for no block.
        if !matches!(
            self.settle_quickshell_tab(quickshell.clone(), cx),
            TabSettle::NotTab
        ) {
            return;
        }
        let Some((space, target, block)) =
            self.spaces
                .set
                .read(cx)
                .iter()
                .enumerate()
                .find_map(|(space, entry)| {
                    entry
                        .quickshells
                        .find(&quickshell)
                        .map(|(target, block)| (space, target, block))
                })
        else {
            return;
        };
        let Some(store) = self.snippets.clone() else {
            tracing::error!("quickshell: no project is open");
            return;
        };
        let Some(editor) = self.quickshell_editor(space, &target, cx) else {
            return;
        };
        let capture = quickshell.read(cx).capture();
        let bytes = capture
            .range(0, capture.total())
            .map(<[u8]>::to_vec)
            .unwrap_or_default();
        if bytes.is_empty() {
            return;
        }
        // The transcript is what the session showed: the commands and their
        // output. The shell's startup text is not part of it, and neither is
        // the prompt the session ends on.
        let prompt = quickshell.read(cx).prompt().map(str::to_owned);
        let exited = quickshell.read(cx).shell_exited();
        let (bytes, plain) = transcript(&bytes, capture.markers(), prompt.as_deref(), exited);
        let size = quickshell.read(cx).size();
        let header = CaptureHeader {
            mode: detect_mode(&bytes),
            cols: Some(size.cols),
            rows: Some(size.rows),
            command: None,
            exit_code: None,
        };
        let id = match store.create_capture(&bytes, &header) {
            Ok(id) => id,
            Err(error) => {
                tracing::error!(%error, "quickshell: could not write the capture");
                return;
            }
        };
        editor.update(cx, |editor, cx| {
            if let Err(error) = editor.commit_terminal(block, Some(&id), &plain, cx) {
                tracing::error!(?error, "quickshell: could not commit the session");
            }
        });
        cx.notify();
    }

    /// Settle a quickshell that lives in a tab: its transcript goes into the
    /// block it came from — or into the space's note, when it stands for no
    /// block — and the tab closes.
    ///
    /// Returns what became of it; a failure keeps the tab and its entry so the
    /// transcript is not lost and the settle can be retried.
    fn settle_quickshell_tab(
        &mut self,
        quickshell: Entity<Quickshell>,
        cx: &mut Context<Self>,
    ) -> TabSettle {
        // The quickshell's tab: the space it belongs to, the note it came
        // from, and the block when it came from one.
        let Some((space, target, block)) = self
            .documents
            .quickshell_tabs
            .iter()
            .find(|entry| entry.shell == quickshell)
            .map(|entry| (entry.space, entry.target.clone(), entry.block))
        else {
            return TabSettle::NotTab;
        };
        let capture = quickshell.read(cx).capture();
        let bytes = capture
            .range(0, capture.total())
            .map(<[u8]>::to_vec)
            .unwrap_or_default();
        if bytes.is_empty() {
            return TabSettle::Kept;
        }
        let prompt = quickshell.read(cx).prompt().map(str::to_owned);
        let exited = quickshell.read(cx).shell_exited();
        let (bytes, plain) = transcript(&bytes, capture.markers(), prompt.as_deref(), exited);
        let size = quickshell.read(cx).size();
        let header = CaptureHeader {
            mode: detect_mode(&bytes),
            cols: Some(size.cols),
            rows: Some(size.rows),
            command: None,
            exit_code: None,
        };
        let Some(store) = self.snippets.clone() else {
            tracing::error!("quickshell: no project is open");
            return TabSettle::Kept;
        };
        let id = match store.create_capture(&bytes, &header) {
            Ok(id) => id,
            Err(error) => {
                tracing::error!(%error, "quickshell: could not write the capture");
                return TabSettle::Kept;
            }
        };
        let Some(editor) = self.quickshell_editor(space, &target, cx) else {
            tracing::error!("quickshell: the note is not open");
            return TabSettle::Kept;
        };
        match block {
            // The transcript goes back into the block the quickshell came
            // from: the quickshell settles where it was opened.
            Some(block) => {
                let committed = editor.update(cx, |editor, cx| {
                    match editor.commit_terminal(block, Some(&id), &plain, cx) {
                        Ok(()) => true,
                        Err(error) => {
                            tracing::error!(?error, "quickshell: could not commit the session");
                            false
                        }
                    }
                });
                if !committed {
                    return TabSettle::Kept;
                }
            }
            // The transcript goes into the note, at its end.
            None => {
                let markdown = crate::snippets::fenced_block(&plain, &id);
                let pasted = editor.update(cx, |editor, cx| {
                    if let Err(error) = editor.select_end(cx) {
                        tracing::error!(?error, "quickshell: could not reach the end of the note");
                        return false;
                    }
                    if let Err(error) = editor.paste_markdown(&markdown, cx) {
                        tracing::error!(
                            ?error,
                            "quickshell: could not paste the session into the note"
                        );
                        return false;
                    }
                    editor.reveal_caret(cx);
                    true
                });
                if !pasted {
                    return TabSettle::Kept;
                }
            }
        }
        self.documents
            .quickshell_tabs
            .retain(|entry| entry.shell != quickshell);
        // The tab goes; the transcript stays in the note.
        let tab = self.spaces.set.read(cx).get(space).and_then(|entry| {
            entry.tabs.iter().position(|tab| {
                tab.panes()
                    .into_iter()
                    .any(|pane| matches!(pane, Pane::Quickshell(shell) if shell == quickshell))
            })
        });
        if let Some(tab) = tab {
            let shown = self.active_tab_of(space, cx);
            self.spaces.set.update(cx, |spaces, _| {
                // Another window may have closed the space or the tab.
                let Some(entry) = spaces.get_mut(space) else {
                    return;
                };
                if tab < entry.tabs.len() {
                    entry.tabs.remove(tab);
                }
            });
            // The tab the window showed follows the tabs that shift.
            self.set_active_tab(
                space,
                match shown {
                    shown if tab < shown => shown - 1,
                    shown => shown.min(self.tabs_in(space, cx).saturating_sub(1)),
                },
            );
        }
        cx.notify();
        TabSettle::Settled
    }

    /// The block editor a quickshell's transcript settles into.
    fn quickshell_editor(
        &self,
        space: usize,
        target: &super::host::QuickshellTarget,
        cx: &gpui_kit::App,
    ) -> Option<Entity<markdown_editor::BlockEditorState>> {
        match target {
            super::host::QuickshellTarget::Master => self
                .document(space, cx)
                .map(|document| document.state.clone()),
            super::host::QuickshellTarget::File(path) => self
                .spaces
                .set
                .read(cx)
                .get(space)?
                .tabs
                .iter()
                .flat_map(|tab| tab.panes())
                .find_map(|pane| match pane {
                    Pane::Markdown(view) if view.read(cx).path == *path => {
                        Some(view.read(cx).state.clone())
                    }
                    _ => None,
                }),
        }
    }
}
