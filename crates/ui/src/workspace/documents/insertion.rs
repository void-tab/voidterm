//! Selection, capture, and insertion: host-intercepted pastes, picked images, and
//! terminal selections or command output turned into fenced snippet blocks in the note.

use super::*;

impl Workspace {
    /// The folder a document editor belongs to, when its space is still a note in a
    /// project.
    ///
    /// The note's own folder: the images it refers to sit beside it.
    fn document_root(&self, editor: &Entity<BlockEditorState>, cx: &App) -> Option<PathBuf> {
        let index = self.document_index(editor, cx)?;
        self.space(index, cx)?.topical()?;
        self.project
            .as_ref()
            .map(|project| project.data_dir.clone())
    }

    /// A host-intercepted paste. Clipboard images and copied image files are
    /// stored under the project's `assets/` and pasted as Markdown atoms;
    /// terminal output keeps its colours and becomes a code block that
    /// paints from them; everything else goes back to the editor unchanged.
    pub(super) fn paste_into_document(
        &mut self,
        editor: &Entity<BlockEditorState>,
        request: &markdown_editor::PasteRequest,
        item: &gpui_kit::ClipboardItem,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.document_root(editor, cx) else {
            return;
        };
        self.paste_into_root(editor, &root, request, item, cx);
    }

    /// The same host-intercepted paste for a Markdown file, resolving images
    /// against the file's own directory.
    pub(in crate::workspace) fn paste_into_markdown(
        &mut self,
        editor: &Entity<BlockEditorState>,
        root: &Path,
        request: &markdown_editor::PasteRequest,
        item: &gpui_kit::ClipboardItem,
        cx: &mut Context<Self>,
    ) {
        self.paste_into_root(editor, root, request, item, cx);
    }

    fn paste_into_root(
        &mut self,
        editor: &Entity<BlockEditorState>,
        root: &Path,
        request: &markdown_editor::PasteRequest,
        item: &gpui_kit::ClipboardItem,
        cx: &mut Context<Self>,
    ) {
        use gpui_kit::ClipboardEntry;

        let mut images = Vec::new();
        let mut copied_paths = false;
        for entry in &item.entries {
            match entry {
                ClipboardEntry::Image(image) => {
                    if let Some(stored) = crate::images::store_clipboard(root, image) {
                        images.push(stored);
                    }
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    copied_paths = true;
                    for path in &paths.0 {
                        if let Some(stored) = crate::images::import(root, path) {
                            images.push(stored);
                        }
                    }
                }
                ClipboardEntry::String(_) => {}
            }
        }
        let text = if images.is_empty() {
            if copied_paths {
                // Copied files that turned out not to be images contribute
                // nothing; their path strings would otherwise be pasted as
                // text.
                None
            } else {
                // Terminal output copied from a shell keeps its colours: the
                // capture goes to the project's snippets and the note
                // receives a code block that names it.
                self.capture_block(editor, request, item, cx)
                    .or_else(|| item.text())
            }
        } else {
            Some(
                images
                    .iter()
                    .map(|(uri, alt)| format!("![{alt}]({uri})"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        };
        // Resolve after the editor's update (and its event emission) returns;
        // updating the same entity from inside its own event would re-enter.
        let editor = editor.clone();
        let request = request.clone();
        cx.defer(move |cx| {
            editor.update(cx, |editor, cx| {
                editor.apply_paste(&request, text.as_deref(), cx);
            });
        });
        cx.notify();
    }

    /// The note's Markdown for a paste that carries a terminal capture.
    ///
    /// The capture goes to the project's snippets, and the note receives a
    /// code block that names it, so the block paints in colour. `None` when
    /// the paste carries no capture, when it asks for plain text, or when it
    /// lands in a code block: there the editor merges the styles into that
    /// block's own capture.
    fn capture_block(
        &self,
        editor: &Entity<BlockEditorState>,
        request: &markdown_editor::PasteRequest,
        item: &gpui_kit::ClipboardItem,
        cx: &App,
    ) -> Option<String> {
        if request.plain {
            return None;
        }
        let capture = item
            .metadata()
            .and_then(|metadata| markdown_editor::decode_capture(metadata))?;
        if editor.read(cx).code_block_at_caret().is_some() {
            return None;
        }
        let plain = item.text()?;
        let store = self.snippets.as_ref()?;
        let id = match store.create(&capture) {
            Ok(id) => id,
            Err(error) => {
                tracing::error!(%error, "paste: could not write the ANSI snippet");
                return None;
            }
        };
        Some(crate::snippets::fenced_block(&plain, &id))
    }

    /// Insert > Image…: pick image files, copy them into `assets/`, and
    /// insert them at the note's selection.
    pub(super) fn pick_document_images(
        &mut self,
        editor: &Entity<BlockEditorState>,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.document_root(editor, cx) else {
            return;
        };
        self.pick_images(editor, root, cx);
    }

    /// The same image picker for a Markdown file, importing beside the file.
    pub(in crate::workspace) fn pick_markdown_images(
        &mut self,
        editor: &Entity<BlockEditorState>,
        root: PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.pick_images(editor, root, cx);
    }

    fn pick_images(
        &mut self,
        editor: &Entity<BlockEditorState>,
        root: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let response = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(SharedString::from("Insert image")),
        });
        let editor = editor.clone();
        cx.spawn(async move |workspace, cx| {
            let paths = match response.await {
                Ok(Ok(Some(paths))) => paths,
                _ => return,
            };
            workspace
                .update(cx, |workspace, cx| {
                    workspace.insert_picked_images(&editor, &root, &paths, cx);
                })
                .ok();
        })
        .detach();
    }

    fn insert_picked_images(
        &mut self,
        editor: &Entity<BlockEditorState>,
        root: &Path,
        paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) {
        let images: Vec<(String, String)> = paths
            .iter()
            .filter_map(|path| crate::images::import(root, path))
            .collect();
        if images.is_empty() {
            self.overlays.error = Some(SharedString::from("No image file was selected"));
            cx.notify();
            return;
        }
        editor.update(cx, |editor, cx| {
            editor.insert_images(&images, cx);
        });
        cx.notify();
    }

    /// Write a terminal selection into the active space: the ANSI capture
    /// goes to `.voidterm/snippets/<id>` and the note receives a fenced block
    /// with the same plain text and that id.
    pub(in crate::workspace) fn insert_terminal_snippet(
        &mut self,
        snippet: TerminalSnippet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        if !self
            .space(space, cx)
            .is_some_and(|entry| entry.is_topical())
        {
            tracing::debug!("insert: the active space has no note");
            return;
        }
        let Some(store) = self.snippets.clone() else {
            tracing::error!("insert: no project is open");
            return;
        };
        let id = match store.create(&snippet.ansi) {
            Ok(id) => id,
            Err(error) => {
                tracing::error!(%error, "insert: could not write the ANSI snippet");
                return;
            }
        };
        let markdown = crate::snippets::fenced_block(&snippet.plain, &id);
        let Some((editor, _)) = self.ensure_document(space, window, cx) else {
            return;
        };
        let focused = editor.read(cx).focus_handle(cx).is_focused(window);
        if !focused {
            // The note was not showing; open its tab and append, so the
            // insertion is visible and the terminal keeps working beside it.
            self.open_document(window, cx);
        }
        editor.update(cx, |state, cx| {
            if !focused && state.select_end(cx).is_err() {
                return;
            }
            state.paste(gpui_kit::ClipboardItem::new_string(markdown), false, cx);
            state.reveal_caret(cx);
        });
        cx.notify();
    }

    /// Insert a finished command and its output into the active space's note.
    ///
    /// The note gets a fenced shell block painting from a snippet in
    /// `.voidterm/snippets/`, prefixed with the command line as a shell would show it.
    pub(in crate::workspace) fn insert_command_block(
        &mut self,
        block: CommandBlock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if block.command.trim().is_empty() {
            return;
        }
        let prompt = format!("$ {}", block.command);
        let output = block.plain.trim_end_matches(['\r', '\n']);
        let mut plain = if output.trim().is_empty() {
            prompt.clone()
        } else {
            format!("{prompt}\n{output}")
        };
        let mut ansi = prompt.into_bytes();
        ansi.push(b'\n');
        ansi.extend_from_slice(&block.output);
        if block.truncated {
            plain.push_str("\n… output truncated");
            ansi.extend_from_slice(b"\n... output truncated");
        }
        self.insert_terminal_snippet(TerminalSnippet { plain, ansi }, window, cx);
    }

    /// Ctrl+Shift+E: insert the focused terminal's selection into the note, or the
    /// last command and its output when nothing is selected.
    pub(in crate::workspace) fn insert_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = self.focused_terminal(window, cx) else {
            return;
        };
        // The fallback terminal must not make the shortcut act while the
        // note or another pane owns the keyboard.
        if !terminal.read(cx).is_focused(window) {
            return;
        }
        let (snippet, block) = {
            let terminal = terminal.read(cx);
            if terminal.has_selection() {
                (terminal.selection_snippet(), None)
            } else {
                (None, terminal.last_command_block().cloned())
            }
        };
        if let Some(snippet) = snippet {
            self.insert_terminal_snippet(snippet, window, cx);
        } else if let Some(block) = block {
            self.insert_command_block(block, window, cx);
        }
    }
}
