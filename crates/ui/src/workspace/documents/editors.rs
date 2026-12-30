//! Document editors: the window's editor per note space, loading it from disk on first
//! use, wiring its change events, and flipping a space between note and terminal.

use super::*;

impl Workspace {
    /// This window's editor for a space, once the note has been opened.
    ///
    /// The editors are the window's own: two windows on one project share the note tab,
    /// and each keeps its own caret, selection and find bar.
    pub(in crate::workspace) fn document(&self, space: usize, cx: &App) -> Option<&Document> {
        let id = self.spaces.set.read(cx).get(space)?.id;
        self.documents.editors.get(&id)
    }

    /// The editor for a space, to change what this window shows.
    pub(in crate::workspace) fn document_mut(
        &mut self,
        space: usize,
        cx: &App,
    ) -> Option<&mut Document> {
        let id = self.spaces.set.read(cx).get(space)?.id;
        self.documents.editors.get_mut(&id)
    }

    /// The document editor for a space, loaded from disk on first use.
    pub(in crate::workspace) fn ensure_document(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Entity<BlockEditorState>, ScrollHandle)> {
        if let Some(document) = self.document(index, cx) {
            return Some((document.state.clone(), document.scroll.clone()));
        }
        // The notes write themselves off the window's thread.
        self.observe_notes(cx);
        // Only a note space has Markdown to edit.
        let id = self.space(index, cx)?.id;
        let space = self.space(index, cx)?.topical()?.clone();
        let text = self
            .project
            .as_ref()
            .map(|project| project.read_space(&space))
            .unwrap_or_default();
        let space_text = split_space_text(&text);
        let title = space_text.title.unwrap_or_else(|| space.name.clone());
        let frontmatter = space_text.frontmatter;
        let body = space_text.body;
        let scroll = ScrollHandle::new();
        let snippets = self.snippets.clone();
        let image_root = self
            .project
            .as_ref()
            .map(|project| project.data_dir.clone())
            .unwrap_or_else(|| self.space_root(index, cx));
        let state = cx.new(|cx| {
            let mut editor = BlockEditorState::new(window, cx).with_source(&body);
            editor.set_scroll_handle(scroll.clone());
            editor.set_image_clipboard_resolver(move |uri| {
                crate::images::clipboard_item(&image_root, uri)
            });
            // Paste first reaches the workspace, which can admit clipboard
            // images and copied files into the project's assets/ before the
            // editor parses any Markdown.
            editor.set_clipboard_policy(markdown_editor::ClipboardPolicy::Host);
            // The editor needs the snippets outside painting too: a copy of
            // styled text reads the styles, and a styled paste merges them
            // into the block's own snippet.
            if let Some(snippets) = snippets.clone() {
                editor.set_snippet_resolver(move |id| snippets.resolve(id));
            }
            editor
        });
        let title_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(SharedString::from(title))
                .submit_on_enter(true)
                .auto_grow(1, 4)
        });
        let change = cx.subscribe_in(
            &state,
            window,
            move |workspace, state, event: &BlockEditorEvent, window, cx| match event {
                BlockEditorEvent::Changed { .. } => {
                    let body = state.read(cx).source();
                    let Some(index) = workspace.document_index(state, cx) else {
                        return;
                    };
                    workspace.save_document(index, &body, cx);
                    // What the document says is live: the workspace keeps a
                    // shell for every quickshell block.
                    workspace.sync_quickshells(index, cx);
                }
                BlockEditorEvent::InsertImageRequested => {
                    workspace.pick_document_images(state, cx);
                }
                BlockEditorEvent::PasteRequested { request, item } => {
                    workspace.paste_into_document(state, request, item, cx);
                }
                BlockEditorEvent::RunCodeRequested { block, .. } => {
                    let Some(index) = workspace.document_index(state, cx) else {
                        return;
                    };
                    workspace.start_quickshell(index, *block, cx);
                }
                BlockEditorEvent::SnippetWriteRequested { block, id, ansi } => {
                    workspace.write_block_snippet(state, *block, id.clone(), ansi.clone(), cx);
                }
                // A wiki link names another note: the window opens it, or writes it.
                BlockEditorEvent::WikiLinkClicked { target, .. } => {
                    if let Some(index) = workspace.document_index(state, cx) {
                        workspace.open_wiki_link_from(index, target, window, cx);
                    }
                }
                // An ordinary link names something outside the window.
                BlockEditorEvent::LinkClicked { url } => {
                    workspace.open_external_link(url);
                }
                _ => {}
            },
        );
        let title_change = cx.subscribe(
            &title_input,
            move |workspace, input, event: &InputEvent, cx| {
                let value = input.read(cx).value().to_string();
                let Some(index) = workspace.title_index(&input, cx) else {
                    return;
                };
                match event {
                    InputEvent::Change => workspace.check_title(index, &value, cx),
                    // Enter on an unchanged title starts the body on a new
                    // line below it, like the heading it stands for.
                    InputEvent::PressEnter {
                        shift: false,
                        secondary: false,
                    } if workspace.title_is_committed(index, &value, cx) => {
                        workspace.start_body_line(index, cx);
                    }
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        workspace.commit_title(index, &value, cx);
                    }
                    _ => {}
                }
            },
        );
        let focus = state.read(cx).focus_handle(cx);
        self.content
            .pane_focus
            .push(cx.on_focus_in(&focus, window, |_, _, cx| cx.notify()));
        self.content
            .pane_focus
            .push(cx.on_focus_out(&focus, window, |_, _, _, cx| cx.notify()));
        self.documents.editors.insert(
            id,
            Document {
                state: state.clone(),
                scroll: scroll.clone(),
                title: title_input,
                frontmatter,
                title_error: None,
                _change: change,
                _title_change: title_change,
            },
        );
        Some((state, scroll))
    }

    /// The row whose body editor is `editor`.
    pub(super) fn document_index(
        &self,
        editor: &Entity<BlockEditorState>,
        cx: &App,
    ) -> Option<usize> {
        let id = self
            .documents
            .editors
            .iter()
            .find(|(_, document)| document.state == *editor)
            .map(|(id, _)| *id)?;
        self.spaces
            .set
            .read(cx)
            .iter()
            .position(|entry| entry.id == id)
    }

    /// The row whose inline title input is `title`.
    fn title_index(&self, title: &Entity<TextareaState>, cx: &App) -> Option<usize> {
        let id = self
            .documents
            .editors
            .iter()
            .find(|(_, document)| document.title == *title)
            .map(|(id, _)| *id)?;
        self.spaces
            .set
            .read(cx)
            .iter()
            .position(|entry| entry.id == id)
    }

    /// Ctrl+Shift+D: flip between the document and the space's terminal.
    pub(in crate::workspace) fn toggle_document(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let Some(entry) = self.space(space, cx) else {
            return;
        };
        let active = self.active_tab_of(space, cx);
        let document_focused = self
            .document(space, cx)
            .is_some_and(|document| document.state.read(cx).focus_handle(cx).is_focused(window));
        let on_document = document_focused || entry.tabs.get(active).is_some_and(Tab::is_document);
        // What the tab holds, read before the window acts on it.
        let mixed = entry
            .tabs
            .get(active)
            .is_some_and(|tab| !tab.terminals().is_empty());
        let terminal = entry.active_terminal(active);
        let terminal_tab = entry.terminal_tab(Some(active));
        if on_document {
            // A mixed tab is already showing a terminal next to the document: focus it in
            // place instead of opening another tab.
            if mixed {
                if let Some(terminal) = terminal {
                    terminal.read(cx).focus_handle(cx).focus(window, cx);
                }
                self.overlays.menu = None;
                cx.notify();
                return;
            }
            match terminal_tab {
                Some(index) => {
                    self.select_tab(index, window, cx);
                }
                None => self.new_tab(window, cx),
            }
        } else {
            self.open_document(window, cx);
        }
    }
}
