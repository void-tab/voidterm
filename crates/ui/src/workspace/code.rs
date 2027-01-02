//! The code tab: opening a file, and the editor over it.

use super::*;
use crate::file_service;

use super::files::{ReadFailure, file_name, read_text};
use super::spaces::same_path;
use crate::code_view::{CodeView, CodeViewEvent};
use crate::markdown_view::{MarkdownView, MarkdownViewEvent, is_markdown_file};

/// The size past which a file is opened only after the user says so.
///
/// The editor builds the file's buffer and highlights it on the UI thread: a file
/// this big takes the window with it while it loads.
pub(super) const LARGE_FILE_BYTES: u64 = 1_000_000;

/// A file too big to load without the user saying so.
pub(super) struct LargeFile {
    /// The file on disk.
    pub(super) path: PathBuf,
    /// Its size in bytes.
    pub(super) bytes: u64,
    /// The space it opens in.
    pub(super) space: usize,
    /// The line the output named, one-based.
    pub(super) line: Option<u32>,
    /// The column the output named, one-based.
    pub(super) column: Option<u32>,
    /// The dialog's focus: the keys the user presses reach the dialog.
    pub(super) focus: FocusHandle,
}

/// What the read of a file found.
enum FileLoad {
    /// The file's text.
    Text(String),
    /// The file is too big to load without stalling the window.
    TooLarge {
        /// Its size in bytes.
        bytes: u64,
    },
    /// The file could not be read as text.
    Failed(ReadFailure),
}

/// A file to open in a code tab, with the caret position when one is named.
struct CodeTarget {
    space: usize,
    path: PathBuf,
    line: Option<u32>,
    column: Option<u32>,
}

impl CodeTarget {
    fn from_large(large: &LargeFile) -> Self {
        Self {
            space: large.space,
            path: large.path.clone(),
            line: large.line,
            column: large.column,
        }
    }
}

impl Workspace {
    /// Open `path` in a code tab in the active space.
    ///
    /// The file is read off the UI thread: a big file must not freeze the
    /// window while it opens. The tab appears when the text is there.
    ///
    /// A file too big for the window is not read at all: the user is asked first.
    pub(crate) fn open_code_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_code_file_at(path, None, None, window, cx);
    }

    /// Open `path` in a code tab and put the caret at `line` and `column`, when named.
    ///
    /// A path in a command's output carries the place a compiler pointed at: the file
    /// opens with the caret there.
    pub(super) fn open_code_file_at(
        &mut self,
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A mirror path that is not open yet is fetched through the remote project's
        // agent; notes synced at open and tree files are already registered.
        if let Some((remote_id, remote_root, host)) = self.remote_project_context()
            && let Ok(mirror_root) = file_service::mirror_path(&remote_id, &remote_root)
            && path.starts_with(&mirror_root)
            && !self.file_service.is_remote(&path)
            && let Ok(remote_path) = file_service::unmirror_path(&remote_id, &path)
        {
            self.open_remote_file(&host, &remote_path, line, column, window, cx);
            return;
        }
        // A file opened from the terminal, prompt, or a printed path reveals itself in
        // the tree, so its place in the project is one glance away.
        self.reveal_in_tree(&path, cx);
        let Some(space) = self.spaces.active else {
            return;
        };
        // A file already open in this space resolves to its tab instead of opening a
        // second copy of the same file.
        if self.focus_open_file(space, &path, line, column, window, cx) {
            return;
        }
        // Pictures and videos are binary, and opening them as text would only say so.
        if crate::media::is_media_file(&path) {
            self.open_media_file(path, window, cx);
            return;
        }
        self.load_code_file(
            CodeTarget {
                space,
                path,
                line,
                column,
            },
            false,
            window,
            cx,
        );
    }

    /// The tab in `space` already showing `path`, and the pane that shows it.
    fn open_file_pane(&self, space: usize, path: &Path, cx: &App) -> Option<(usize, Pane)> {
        let entry = self.spaces.set.read(cx).get(space)?;
        entry.tabs.iter().enumerate().find_map(|(index, tab)| {
            tab.panes()
                .into_iter()
                .find(|pane| match pane {
                    Pane::Code(view) => view
                        .read(cx)
                        .path
                        .as_deref()
                        .is_some_and(|open| same_path(open, path)),
                    Pane::Markdown(view) => same_path(&view.read(cx).path, path),
                    Pane::Media(view) => same_path(&view.read(cx).path, path),
                    _ => false,
                })
                .map(|pane| (index, pane))
        })
    }

    /// Show the tab already holding `path` in `space`, if there is one.
    fn focus_open_file(
        &mut self,
        space: usize,
        path: &Path,
        line: Option<u32>,
        column: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((index, pane)) = self.open_file_pane(space, path, cx) else {
            return false;
        };
        self.select_tab(index, window, cx);
        self.focus_pane(Some(&pane), window, cx);
        if let Pane::Code(view) = pane
            && let Some(line) = line
        {
            view.update(cx, |view, cx| {
                view.reveal(line, column, window, cx);
            });
        }
        self.overlays.file_prompt = None;
        self.overlays.menu = None;
        self.overlays.error = None;
        cx.notify();
        true
    }

    /// Load the file into a code tab of `space`.
    ///
    /// `confirmed` says the user already agreed to load a file too big for the
    /// window: this time the file is read.
    fn load_code_file(
        &mut self,
        target: CodeTarget,
        confirmed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let CodeTarget {
            space,
            path,
            line,
            column,
        } = target;
        // The file the user asked for last is the file that opens: a read that
        // lands after a newer request is dropped.
        self.documents.code_request += 1;
        let request = self.documents.code_request;
        let reading = path.clone();
        cx.spawn_in(window, async move |workspace, cx| {
            let load = cx
                .background_executor()
                .spawn(async move { load_file(&reading, confirmed) })
                .await;
            cx.update(|window, cx| {
                workspace
                    .update(cx, |workspace, cx| {
                        if workspace.documents.code_request != request {
                            return;
                        }
                        workspace.open_code_text(
                            CodeTarget {
                                space,
                                path,
                                line,
                                column,
                            },
                            load,
                            window,
                            cx,
                        );
                    })
                    .ok();
            })
            .ok();
        })
        .detach();
    }

    /// The file's text is here: the tab opens over it.
    ///
    /// The file opens in a preview tab: the next file opened takes the preview's
    /// place, the way it does in VS Code. A tab the user pinned with a double
    /// click, or a file the user changed, keeps its place.
    ///
    /// A file that cannot be read is not opened: the message says why, and the
    /// window shows it where the user is looking.
    ///
    /// A file too big for the window is not opened either: the user is asked
    /// whether it opens anyway.
    fn open_code_text(
        &mut self,
        target: CodeTarget,
        load: FileLoad,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let CodeTarget {
            space,
            path,
            line,
            column,
        } = target;
        let text = match load {
            FileLoad::Text(text) => text,
            FileLoad::TooLarge { bytes } => {
                self.ask_for_large_file(
                    CodeTarget {
                        space,
                        path,
                        line,
                        column,
                    },
                    bytes,
                    window,
                    cx,
                );
                return;
            }
            FileLoad::Failed(failure) => {
                let message = match failure {
                    ReadFailure::Io(error) => {
                        tracing::error!(%error, path = %path.display(), "code: could not read the file");
                        SharedString::from(format!("Could not open {}: {error}", path.display()))
                    }
                    ReadFailure::Binary => {
                        tracing::error!(path = %path.display(), "code: the file is not text");
                        SharedString::from(format!(
                            "{} is a binary file and cannot be opened as text",
                            file_name(&path)
                        ))
                    }
                };
                self.overlays.error = Some(message.clone());
                // The prompt the file was named in says why, where the user is.
                if let Some(prompt) = self.overlays.file_prompt.as_mut() {
                    prompt.error = Some(message);
                }
                cx.notify();
                return;
            }
        };
        // The file opened: the last message has nothing to say.
        self.overlays.error = None;
        // A Markdown file opens in the note editor: the file is prose, and the raw
        // source is one command away. Any other file opens in the code editor.
        let pane = if is_markdown_file(&path) {
            let subnote = self.subnote_at_path(&path, cx);
            let service = Arc::clone(&self.file_service);
            let view = cx.new(|cx| MarkdownView::new_with_service(path, text, service, window, cx));
            if let Some(note) = subnote {
                let name = SharedString::from(note.name);
                view.update(cx, |view, cx| view.mark_note(name, cx));
            }
            Pane::Markdown(view)
        } else {
            let view = self.new_code_view(path, text, window, cx);
            if let Some(line) = line {
                view.update(cx, |view, cx| view.reveal(line, column, window, cx));
            }
            Pane::Code(view)
        };
        let focus = match &pane {
            Pane::Code(view) => view.read(cx).focus_handle(cx),
            Pane::Markdown(view) => view.read(cx).focus_handle(cx),
            _ => return,
        };
        if let Pane::Markdown(view) = &pane {
            self.wire_markdown_view(space, view.clone(), window, cx);
        }
        self.show_file_pane(space, pane, focus, window, cx);
    }

    /// Wire a Markdown view's events: edits repaint the strip, and wiki links open
    /// notes relative to `space`.
    pub(super) fn wire_markdown_view(
        &mut self,
        space: usize,
        view: Entity<MarkdownView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let subscription = cx.subscribe_in(
            &view,
            window,
            |workspace, view, event: &MarkdownViewEvent, _, cx| match event {
                MarkdownViewEvent::Edited | MarkdownViewEvent::DiskState => {
                    workspace.code_edited(cx);
                }
                MarkdownViewEvent::Conflict => {
                    workspace.overlays.markdown_conflict = Some(view.clone());
                    cx.notify();
                }
                MarkdownViewEvent::RawConflict(raw) => {
                    workspace.overlays.code_conflict = Some(raw.clone());
                    cx.notify();
                }
            },
        );
        self.content.code_events.push(subscription);
        let (state, scroll, path) = {
            let view = view.read(cx);
            (view.state.clone(), view.scroll.clone(), view.path.clone())
        };
        if let Some(snippets) = self.snippets.clone() {
            state.update(cx, |state, _| {
                state.set_snippet_resolver(move |id| snippets.resolve(id));
            });
        }
        let event_view = view.clone();
        let event_scroll = scroll.clone();
        let subscription = cx.subscribe_in(
            &state,
            window,
            move |workspace, state, event: &BlockEditorEvent, window, cx| match event {
                BlockEditorEvent::Changed { .. } => {
                    let path = event_view.read(cx).path.clone();
                    workspace.sync_markdown_quickshells(
                        space,
                        &path,
                        state.clone(),
                        event_scroll.clone(),
                        cx,
                    );
                }
                BlockEditorEvent::InsertImageRequested => {
                    let root = event_view.read(cx).root().to_path_buf();
                    workspace.pick_markdown_images(state, root, cx);
                }
                BlockEditorEvent::PasteRequested { request, item } => {
                    let root = event_view.read(cx).root().to_path_buf();
                    workspace.paste_into_markdown(state, &root, request, item, cx);
                }
                BlockEditorEvent::RunCodeRequested { block, .. } => {
                    let path = event_view.read(cx).path.clone();
                    workspace.start_markdown_quickshell(
                        space,
                        &path,
                        state.clone(),
                        event_scroll.clone(),
                        *block,
                        cx,
                    );
                }
                BlockEditorEvent::SnippetWriteRequested { block, id, ansi } => {
                    workspace.write_block_snippet(state, *block, id.clone(), ansi.clone(), cx);
                }
                BlockEditorEvent::WikiLinkClicked { target, .. } => {
                    workspace.open_wiki_link_from(space, target, window, cx);
                }
                BlockEditorEvent::LinkClicked { url } => workspace.open_external_link(url),
                _ => {}
            },
        );
        self.content.code_events.push(subscription);
        // A file that opens with quickshell blocks gets its shells right away.
        self.sync_markdown_quickshells(space, &path, state, scroll, cx);
    }

    /// The subnote at `path`, when one exists in the window's spaces.
    pub(super) fn subnote_at_path(&self, path: &Path, cx: &App) -> Option<Space> {
        self.spaces
            .set
            .read(cx)
            .iter()
            .find_map(|entry| entry.subnote_at(path).cloned())
    }

    /// Create a new subnote in the note space and open its tab.
    pub(in crate::workspace) fn create_subnote_tab(
        &mut self,
        space: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(master) = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.topical())
            .cloned()
        else {
            return;
        };
        let Some(project) = self.project.as_mut() else {
            return;
        };
        match project.create_subnote(&master.slug, "New note") {
            Ok(note) => {
                let note_path = note.path.clone();
                self.spaces.set.update(cx, |spaces, _| {
                    if let Some(entry) = spaces.get_mut(space) {
                        entry.subnotes.push(note.clone());
                        entry.subnotes.sort_by_key(|note| note.name.to_lowercase());
                    }
                });
                self.remote_note_created(&note_path, cx);
                self.open_subnote(space, &note.slug, window, cx);
            }
            Err(problem) => {
                tracing::error!(%problem, "note: could not create a subnote");
                self.overlays.error = Some(SharedString::from(problem.to_string()));
                cx.notify();
            }
        }
    }

    /// Open the subnote `slug` owned by `space`, focusing its tab when it is
    /// already open and creating a note tab when it is not.
    pub(in crate::workspace) fn open_subnote(
        &mut self,
        space: usize,
        slug: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(note) = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.subnote(slug))
            .cloned()
        else {
            return;
        };
        self.activate(space, window, cx);
        let existing = self.spaces.set.read(cx).get(space).and_then(|entry| {
            entry.tabs.iter().position(|tab| {
                tab.panes().iter().any(
                    |pane| matches!(pane, Pane::Markdown(view) if view.read(cx).path == note.path),
                )
            })
        });
        if let Some(index) = existing {
            self.set_active_tab(space, index);
            let view = self
                .spaces
                .set
                .read(cx)
                .get(space)
                .and_then(|entry| entry.tabs.get(index))
                .and_then(Tab::markdown_view);
            if let Some(view) = view {
                view.update(cx, |view, cx| {
                    if view.is_preview() {
                        view.pin(cx);
                    } else {
                        cx.notify();
                    }
                });
                view.read(cx).focus_handle(cx).focus(window, cx);
            }
            self.overlays.menu = None;
            cx.notify();
            return;
        }
        let text = std::fs::read_to_string(&note.path).unwrap_or_default();
        self.remember_focused_pane(window, cx);
        let service = Arc::clone(&self.file_service);
        let view = cx
            .new(|cx| MarkdownView::new_with_service(note.path.clone(), text, service, window, cx));
        let name = SharedString::from(note.name.clone());
        view.update(cx, |view, cx| view.mark_note(name, cx));
        self.wire_markdown_view(space, view.clone(), window, cx);
        let focus = view.read(cx).focus_handle(cx);
        let shown = self.spaces.set.update(cx, |spaces, _| {
            let entry = spaces.get_mut(space)?;
            entry.tabs.push(Tab::pane(Pane::Markdown(view)));
            Some(entry.tabs.len() - 1)
        });
        let Some(shown) = shown else {
            return;
        };
        self.set_active_tab(space, shown);
        focus.focus(window, cx);
        self.overlays.menu = None;
        cx.notify();
    }

    /// Show a file's pane in `space`: replace the preview tab in place, or append a
    /// pinned tab. Shared by the code, Markdown and media openers.
    pub(super) fn show_file_pane(
        &mut self,
        space: usize,
        pane: Pane,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The tab the file opens beside keeps the pane that held its keyboard.
        self.remember_focused_pane(window, cx);
        self.tabs.selected.clear();
        let Some(entry) = self.space(space, cx) else {
            return;
        };
        // A preview tab is a placeholder for the file being looked at: the next file
        // opened takes its place, the way it does in VS Code.
        let index = self.active_tab_of(space, cx);
        let preview = entry.tabs.get(index).is_some_and(|tab| tab.is_preview(cx));
        if preview {
            // A rename that outlived its tab would write into the file taking its place.
            if self
                .tabs
                .renaming
                .as_ref()
                .is_some_and(|rename| rename.space == space && rename.tab == index)
            {
                self.tabs.renaming = None;
            }
        }
        let shown = self.spaces.set.update(cx, |spaces, _| {
            // The space was there a moment ago: a miss is a bug, not a race.
            let Some(entry) = spaces.get_mut(space) else {
                tracing::warn!("workspace: a file was opened in a space that is gone");
                return None;
            };
            if preview {
                let Some(tab) = entry.tabs.get_mut(index) else {
                    tracing::warn!("workspace: a file was opened in a tab that is gone");
                    return None;
                };
                *tab = Tab::pane(pane);
                Some(index)
            } else {
                entry.tabs.push(Tab::pane(pane));
                Some(entry.tabs.len() - 1)
            }
        });
        let Some(shown) = shown else {
            return;
        };
        self.set_active_tab(space, shown);
        focus.focus(window, cx);
        self.overlays.file_prompt = None;
        cx.notify();
    }

    /// Ask before a file too big for the window takes the window with it.
    ///
    /// The dialog takes the keyboard: the keys the user presses answer the
    /// question, not the prompt the file was named in.
    fn ask_for_large_file(
        &mut self,
        target: CodeTarget,
        bytes: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let CodeTarget {
            space,
            path,
            line,
            column,
        } = target;
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.overlays.large_file = Some(LargeFile {
            path,
            bytes,
            space,
            line,
            column,
            focus,
        });
        cx.notify();
    }

    /// Open the file the user agreed to load, big as it is.
    pub(super) fn open_large_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(large) = self.overlays.large_file.take() else {
            return;
        };
        self.load_code_file(CodeTarget::from_large(&large), true, window, cx);
    }

    /// Leave the file closed: the user would not open it.
    pub(super) fn cancel_large_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.large_file.take().is_none() {
            return;
        }
        // The prompt the file was named in takes the keyboard back.
        if let Some(prompt) = self.overlays.file_prompt.as_ref() {
            let input = prompt.input.clone();
            input.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    /// A view over `path` holding `text`, wired to the window: focus entering or leaving the
    /// pane repaints its split, and an edit repaints the strip.
    pub(super) fn new_code_view(
        &mut self,
        path: PathBuf,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<CodeView> {
        let service = Arc::clone(&self.file_service);
        let view = cx.new(|cx| CodeView::new_with_service(path, text, service, window, cx));
        self.wire_code_view(view.clone(), window, cx);
        view
    }

    /// Wire a file's editor to the window: focus entering or leaving the pane repaints its
    /// split, and an edit repaints the strip.
    ///
    /// An editor that came from another window is wired here as well: the window that
    /// shows it has to hear from it.
    pub(super) fn wire_code_view(
        &mut self,
        view: Entity<CodeView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The focused pane wears the accent border; the workspace paints it, so it
        // must know when focus enters or leaves this pane.
        let focus = view.read(cx).focus_handle(cx);
        self.content
            .pane_focus
            .push(cx.on_focus_in(&focus, window, |_, _, cx| cx.notify()));
        self.content
            .pane_focus
            .push(cx.on_focus_out(&focus, window, |_, _, _, cx| cx.notify()));
        // A file that changes is no longer a preview, and the strip must repaint.
        let subscription = cx.subscribe_in(
            &view,
            window,
            |workspace, view, event: &CodeViewEvent, window, cx| match event {
                CodeViewEvent::Edited => workspace.code_edited(cx),
                CodeViewEvent::SaveAsRequested => {
                    workspace.open_code_save_prompt(view.clone(), window, cx);
                }
                CodeViewEvent::SaveConflict => {
                    workspace.overlays.code_conflict = Some(view.clone());
                    cx.notify();
                }
            },
        );
        self.content.code_events.push(subscription);
    }

    /// Open a new untitled code buffer in the active space.
    ///
    /// `save_dir` is where the Save As prompt starts: the tree directory the
    /// user asked for, or the files root for the new-tab picker.
    pub(super) fn new_untitled_code_tab(
        &mut self,
        save_dir: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let dir = save_dir.unwrap_or_else(|| self.files_root(cx));
        self.remember_focused_pane(window, cx);
        let view = cx.new(|cx| CodeView::untitled(dir, window, cx));
        self.wire_code_view(view.clone(), window, cx);
        let focus = view.read(cx).focus_handle(cx);
        let shown = self.spaces.set.update(cx, |spaces, _| {
            let entry = spaces.get_mut(space)?;
            entry.tabs.push(Tab::pane(Pane::Code(view)));
            Some(entry.tabs.len() - 1)
        });
        let Some(shown) = shown else {
            return;
        };
        self.set_active_tab(space, shown);
        focus.focus(window, cx);
        self.overlays.menu = None;
        cx.notify();
    }

    /// Ask where an untitled code buffer should be saved.
    pub(super) fn open_code_save_prompt(
        &mut self,
        view: Entity<CodeView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.code_save.is_some() {
            return;
        }
        self.dismiss_overlays();
        let root = view.read(cx).save_dir().to_path_buf();
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::from("File name")));
        let events = cx.subscribe_in(
            &input,
            window,
            |workspace, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    workspace.submit_code_save(window, cx);
                }
            },
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.overlays.code_save = Some(CodeSavePrompt {
            view,
            input,
            root,
            error: None,
            _events: events,
        });
        cx.notify();
    }

    /// Enter in the Save As prompt: write the buffer to the named path.
    pub(super) fn submit_code_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.overlays.code_save.as_ref() else {
            return;
        };
        let root = prompt.root.clone();
        let value = prompt.input.read(cx).value().trim().to_owned();
        if value.is_empty() {
            if let Some(prompt) = self.overlays.code_save.as_mut() {
                prompt.error = Some(SharedString::from("A file needs a name"));
            }
            cx.notify();
            return;
        }
        let typed = PathBuf::from(&value);
        let path = if typed.is_absolute() {
            typed
        } else {
            root.join(typed)
        };
        if path.is_dir() {
            if let Some(prompt) = self.overlays.code_save.as_mut() {
                prompt.error = Some(SharedString::from(format!(
                    "{} is a directory",
                    path.display()
                )));
            }
            cx.notify();
            return;
        }
        if path.exists() {
            if let Some(prompt) = self.overlays.code_save.as_mut() {
                prompt.error = Some(SharedString::from(format!(
                    "{} already exists",
                    path.display()
                )));
            }
            cx.notify();
            return;
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(error) = std::fs::create_dir_all(parent)
        {
            if let Some(prompt) = self.overlays.code_save.as_mut() {
                prompt.error = Some(SharedString::from(format!(
                    "Could not create {}: {error}",
                    parent.display()
                )));
            }
            cx.notify();
            return;
        }
        let Some(prompt) = self.overlays.code_save.take() else {
            return;
        };
        prompt
            .view
            .update(cx, |view, cx| view.save_as(path.clone(), cx));
        self.reveal_in_tree(&path, cx);
        self.watch_disk(cx);
        let _ = window;
        cx.notify();
    }

    /// Escape in the Save As prompt: leave the buffer untitled.
    pub(super) fn cancel_code_save(&mut self, cx: &mut Context<Self>) {
        if self.overlays.code_save.take().is_none() {
            return;
        }
        cx.notify();
    }

    /// A file changed: its tab is no longer a preview tab, so the strip repaints.
    pub(super) fn code_edited(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    /// A tab was double clicked: a preview tab stays open, the way a tab the user
    /// has chosen to keep stays.
    pub(super) fn pin_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let Some(tab) = self
            .space(space, cx)
            .and_then(|entry| entry.tabs.get(index))
        else {
            return;
        };
        if let Some(view) = tab.code_view() {
            view.update(cx, |view, cx| view.pin(cx));
        } else if let Some(view) = tab.markdown_view() {
            view.update(cx, |view, cx| view.pin(cx));
        } else if let Some(view) = tab.media_view() {
            view.update(cx, |view, cx| view.pin(cx));
        } else {
            return;
        }
        cx.notify();
    }

    /// Switch a Markdown file tab between the note editor and its raw source.
    pub(super) fn toggle_markdown_raw(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let Some(view) = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.tabs.get(index))
            .and_then(Tab::markdown_view)
        else {
            return;
        };
        view.update(cx, |view, cx| view.toggle_raw(window, cx));
        cx.notify();
    }

    /// Check every open file buffer for an external change.
    ///
    /// A clean buffer reloads from disk; a buffer with pending edits records the
    /// conflict so saving can warn instead of overwriting the other version.
    pub(in crate::workspace) fn sync_code_disk_conflicts(&mut self, cx: &mut Context<Self>) {
        let window = cx.active_window().or_else(|| cx.windows().first().copied());
        let panes: Vec<Pane> = self
            .spaces
            .set
            .read(cx)
            .iter()
            .flat_map(|entry| entry.tabs.iter())
            .flat_map(|tab| tab.panes())
            .collect();
        let mut changed = false;
        for pane in panes {
            match pane {
                Pane::Code(view) => {
                    if let Some(handle) = window {
                        let _ = handle.update(cx, |_, window, cx| {
                            view.update(cx, |view, cx| {
                                view.reload_if_changed(window, cx);
                            });
                        });
                    } else {
                        changed |= view.update(cx, |view, cx| view.check_disk_conflict(cx));
                    }
                }
                Pane::Markdown(view) => {
                    let raw = view.update(cx, |view, cx| {
                        changed |= view.sync_from_disk(cx);
                        view.raw_view()
                    });
                    if let (Some(raw), Some(handle)) = (raw, window) {
                        let _ = handle.update(cx, |_, window, cx| {
                            raw.update(cx, |raw, cx| {
                                raw.reload_if_changed(window, cx);
                            });
                        });
                    }
                }
                _ => {}
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// Reload the files of the active tab when the tab is shown.
    ///
    /// A file that changed on disk is picked up when its tab is shown as well:
    /// the watcher handles changes while the window is open, and showing the tab
    /// catches anything it missed.
    pub(super) fn sync_code_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let active = self.active_tab_of(space, cx);
        let panes: Vec<Pane> = self
            .space(space, cx)
            .and_then(|entry| entry.tabs.get(active))
            .map(|tab| tab.panes())
            .unwrap_or_default();
        for pane in panes {
            match pane {
                Pane::Code(view) => {
                    view.update(cx, |view, cx| view.reload_if_changed(window, cx));
                }
                Pane::Markdown(view) => {
                    let raw = view.update(cx, |view, cx| {
                        view.sync_from_disk(cx);
                        view.raw_view()
                    });
                    if let Some(raw) = raw {
                        raw.update(cx, |raw, cx| raw.reload_if_changed(window, cx));
                    }
                }
                _ => {}
            }
        }
    }
}

/// Read the file's text, unless it is too big to load without stalling the window.
///
/// The size is asked of the file on disk, and the answer decides whether the
/// file is read at all: a file the user did not agree to is not held in
/// memory either.
fn load_file(path: &Path, confirmed: bool) -> FileLoad {
    if !confirmed
        && let Some(bytes) = file_size(path)
        && bytes > LARGE_FILE_BYTES
    {
        return FileLoad::TooLarge { bytes };
    }
    match read_text(path) {
        Ok(text) => FileLoad::Text(text),
        Err(failure) => FileLoad::Failed(failure),
    }
}

/// The file's size in bytes, when the file can be asked.
fn file_size(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().map(|metadata| metadata.len())
}

/// The size of a file, the way a person would say it.
///
/// The units are the decimal ones, so a megabyte is the megabyte the threshold
/// names.
pub(super) fn human_size(bytes: u64) -> String {
    const KB: u64 = 1_000;
    const MB: u64 = 1_000 * KB;
    const GB: u64 = 1_000 * MB;
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} bytes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_said_the_way_a_person_would() {
        assert_eq!(human_size(512), "512 bytes");
        assert_eq!(human_size(2_000), "2.0 KB");
        assert_eq!(human_size(LARGE_FILE_BYTES + 1), "1.0 MB");
        assert_eq!(human_size(2_500_000_000), "2.5 GB");
    }
}
