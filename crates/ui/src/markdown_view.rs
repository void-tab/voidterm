//! A Markdown file open in a tab: the WYSIWYG editor over a path on disk, with a raw
//! source mode behind the same tab.
//!
//! The editor is the note editor's engine, but the file is not a space: it has no
//! permanent title, no frontmatter of its own, and no project metadata. Every edit is
//! written to the file as canonical Markdown, the way the note writes its space file.
//! Raw mode holds the same text in the code editor, and switching back reparses it, so
//! the two modes never disagree.
//!
//! The file is written off the UI thread, and the write lands in a temporary file that
//! takes the file's place in one step: the window never waits for the disk, and a reader
//! never sees half a file.
//!
//! Every write checks the file's stamp first: an external change on disk stops the
//! auto-write and leaves the edits waiting with a conflict warning, so a change made in
//! another program is never overwritten silently.
//!
//! The last edit is written before the app goes away: the file on disk is the document,
//! and there is no unsaved state to lose.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable as _, ScrollHandle, SharedString,
    Subscription, Task, Window,
};
use markdown_editor::{BlockEditorEvent, BlockEditorState};

use crate::code_view::{CodeView, CodeViewEvent, hash_of, write_atomic, write_before_quit};
use crate::file_service::{FileService, RemoteSaveError};
use crate::stamp::{Stamp, stamp_of};

/// How long the note waits after the last edit before it writes the file.
///
/// The file on disk is the document, so the write cannot wait for the tab to close. A
/// short wait is enough to gather a burst of editing into one write.
const WRITE_DELAY: Duration = Duration::from_millis(250);

/// What a Markdown tab tells the workspace about its file.
pub(crate) enum MarkdownViewEvent {
    /// The file changed: its tab is no longer a preview tab.
    Edited,
    /// The disk state or conflict warning changed.
    DiskState,
    /// A pending write found the file changed on disk and needs the user's choice.
    Conflict,
    /// The raw source editor hit a save conflict that the code-conflict dialog resolves.
    RawConflict(Entity<CodeView>),
}

/// What the writer knows about the file on disk: the stamp and hash of the last
/// content it read or wrote, and whether the disk moved away from it.
struct MarkdownDisk {
    stamp: Option<Stamp>,
    hash: u64,
    conflict: bool,
}

/// What a write attempt found.
enum WriteOutcome {
    /// The text was written and is now the file's content.
    Written,
    /// The file changed on disk; the write was skipped.
    Conflict,
    /// The write failed.
    Failed(std::io::Error),
    /// There was nothing waiting to be written.
    Skipped,
}

impl EventEmitter<MarkdownViewEvent> for MarkdownView {}

/// A Markdown file open in a tab.
pub(crate) struct MarkdownView {
    /// The file on disk.
    pub(crate) path: PathBuf,
    /// Whether this file is a subnote owned by a note space.
    note: bool,
    /// The subnote's name, when it has one; the tab's title.
    title: Option<SharedString>,
    /// The WYSIWYG editor's state.
    pub(crate) state: Entity<BlockEditorState>,
    /// The note page's scroll position.
    pub(crate) scroll: ScrollHandle,
    /// The raw editor, made the first time the tab shows its source.
    raw: Option<Entity<CodeView>>,
    /// Whether the pane shows the raw source instead of the rendered note.
    raw_mode: bool,
    /// Whether the file sits in a preview tab: the tab's title is italic, and the
    /// next file opened takes this tab's place. A tab the user pinned, or a file
    /// the user changed, is not a preview.
    preview: bool,
    /// The file's text, waiting to be written.
    ///
    /// The text is shared with the thread that writes it: a tab that closes with
    /// edits in it still has them written.
    pending: Arc<Mutex<Option<String>>>,
    /// Where the pending text is written: updated when the file is renamed or moved.
    pending_path: Arc<Mutex<PathBuf>>,
    /// The task that writes the file once the editing settles.
    write: Option<Task<()>>,
    /// What the writer knows about the file on disk.
    disk: Arc<Mutex<MarkdownDisk>>,
    /// Remote saves, etags and mirrors.
    service: Arc<FileService>,
    _change: Subscription,
    /// The raw editor's edit subscription, while raw mode is showing.
    _raw_change: Option<Subscription>,
    /// The subscription that writes the file when the app quits.
    _quit: Subscription,
}

impl MarkdownView {
    /// A view over `path` whose saves go through `service` for remote mirrors.
    pub(crate) fn new_with_service(
        path: PathBuf,
        text: String,
        service: Arc<FileService>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let scroll = ScrollHandle::new();
        let editor_scroll = scroll.clone();
        let image_root = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let state = cx.new(|cx| {
            let mut editor = BlockEditorState::new(window, cx).with_source(&text);
            editor.set_scroll_handle(editor_scroll);
            editor.set_image_clipboard_resolver(move |uri| {
                crate::images::clipboard_item(&image_root, uri)
            });
            // Paste first reaches the workspace, which can admit clipboard
            // images and copied files beside the file before the editor parses
            // any Markdown.
            editor.set_clipboard_policy(markdown_editor::ClipboardPolicy::Host);
            editor
        });
        let change = cx.subscribe(&state, |view, state, event: &BlockEditorEvent, cx| {
            if matches!(event, BlockEditorEvent::Changed { .. }) {
                let body = state.read(cx).source();
                view.publish(&body, cx);
                if view.preview {
                    view.preview = false;
                    cx.emit(MarkdownViewEvent::Edited);
                }
            }
        });
        // The last edit is written before the app goes away: an edit made a moment
        // before the user quits is still waiting to be written. A conflict still
        // stops the write: the other program's change is not overwritten on quit.
        let quit = cx.on_app_quit(|view, cx| {
            let pending = view.pending.clone();
            let pending_path = view.pending_path.clone();
            let disk = view.disk.clone();
            let service = Arc::clone(&view.service);
            let executor = cx.background_executor().clone();
            async move {
                let path = lock(&pending_path).clone();
                let target = path.clone();
                let outcome = write_before_quit(&executor, move || {
                    match write_pending(&pending, &pending_path, &disk, &service, false) {
                        WriteOutcome::Failed(error) => Err(error),
                        WriteOutcome::Conflict => {
                            tracing::error!(
                                path = %target.display(),
                                "markdown: not written on quit because the file changed on disk"
                            );
                            Ok(())
                        }
                        _ => Ok(()),
                    }
                })
                .await;
                if let Err(error) = outcome {
                    tracing::error!(
                        %error,
                        path = %path.display(),
                        "markdown: the file was not written before the app quit"
                    );
                }
            }
        });
        let path_for_pending = path.clone();
        let disk = Arc::new(Mutex::new(MarkdownDisk {
            stamp: stamp_of(&path),
            hash: hash_of(text.as_bytes()),
            conflict: false,
        }));
        Self {
            path,
            note: false,
            title: None,
            state,
            scroll,
            raw: None,
            raw_mode: false,
            preview: true,
            pending: Arc::new(Mutex::new(None)),
            pending_path: Arc::new(Mutex::new(path_for_pending)),
            write: None,
            disk,
            service,
            _change: change,
            _raw_change: None,
            _quit: quit,
        }
    }

    /// Mark the view as a subnote owned by a space: the tab wears the note
    /// icon and the stored name.
    pub(crate) fn mark_note(&mut self, name: SharedString, cx: &mut Context<Self>) {
        self.note = true;
        self.title = Some(name);
        self.preview = false;
        cx.notify();
    }

    /// Whether the view is a subnote owned by a note space.
    pub(crate) fn is_note(&self) -> bool {
        self.note
    }

    /// Whether the file sits in a preview tab.
    pub(crate) fn is_preview(&self) -> bool {
        self.preview
    }

    /// Whether the file has text waiting to be written.
    pub(crate) fn is_dirty(&self) -> bool {
        lock(&self.pending).is_some()
    }

    /// Whether the file changed on disk while edits were waiting to be written.
    pub(crate) fn has_conflict(&self) -> bool {
        lock(&self.disk).conflict
    }

    /// The pane header's warning, when the disk moved away from the editor.
    pub(crate) fn error(&self) -> Option<SharedString> {
        if !self.has_conflict() {
            return None;
        }
        if self.is_dirty() {
            Some(SharedString::from(format!(
                "{} changed on disk; edits are waiting",
                self.name()
            )))
        } else {
            Some(SharedString::from(format!(
                "{} changed on disk",
                self.name()
            )))
        }
    }

    /// Follow the file to its new path after a rename or move in the tree.
    pub(crate) fn relocate(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.path == path {
            return;
        }
        self.path = path.clone();
        *lock(&self.pending_path) = path.clone();
        {
            let mut disk = lock(&self.disk);
            if !disk.conflict {
                disk.stamp = stamp_of(&path);
            }
        }
        if let Some(raw) = self.raw.clone() {
            raw.update(cx, |raw, cx| raw.relocate(path, cx));
        }
        cx.notify();
    }

    /// The file was deleted from disk while open: stop a pending write from recreating it.
    pub(crate) fn cancel_pending_on_delete(&mut self, cx: &mut Context<Self>) {
        *lock(&self.pending) = None;
        self.write = None;
        {
            let mut disk = lock(&self.disk);
            disk.conflict = false;
            disk.stamp = None;
        }
        if let Some(raw) = self.raw.clone() {
            raw.update(cx, |raw, cx| raw.note_deleted(cx));
        }
        cx.emit(MarkdownViewEvent::DiskState);
        cx.notify();
    }

    /// Write the pending edits over the version on disk, after the user confirmed.
    pub(crate) fn overwrite_conflict(&mut self, cx: &mut Context<Self>) {
        if self.raw_mode {
            if let Some(raw) = self.raw.clone() {
                raw.update(cx, |raw, cx| raw.force_save(cx));
            }
            *lock(&self.pending) = None;
            lock(&self.disk).conflict = false;
            cx.emit(MarkdownViewEvent::DiskState);
            cx.notify();
            return;
        }
        let pending = self.pending.clone();
        let pending_path = self.pending_path.clone();
        let disk = self.disk.clone();
        let service = Arc::clone(&self.service);
        self.write = Some(cx.spawn(async move |view, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move { write_pending(&pending, &pending_path, &disk, &service, true) })
                .await;
            match outcome {
                WriteOutcome::Written | WriteOutcome::Conflict => {
                    view.update(cx, |_view, cx| {
                        cx.emit(MarkdownViewEvent::DiskState);
                        cx.notify();
                    })
                    .ok();
                }
                WriteOutcome::Failed(error) => {
                    tracing::error!(%error, "markdown: could not write the file");
                }
                WriteOutcome::Skipped => {}
            }
        }));
        cx.notify();
    }

    /// Discard the pending edits and take the version on disk.
    pub(crate) fn reload_conflict(&mut self, cx: &mut Context<Self>) {
        self.write = None;
        *lock(&self.pending) = None;
        let path = self.path.clone();
        if self.raw_mode {
            if let Some(raw) = self.raw.clone() {
                let window = cx.active_window().or_else(|| cx.windows().first().copied());
                if let Some(handle) = window {
                    let _ = handle.update(cx, |_, window, cx| {
                        raw.update(cx, |raw, cx| raw.reload_now(window, cx));
                    });
                }
            }
            {
                let mut disk = lock(&self.disk);
                disk.conflict = false;
                disk.stamp = stamp_of(&path);
                if let Ok(bytes) = std::fs::read(&path) {
                    disk.hash = hash_of(&bytes);
                }
            }
            cx.emit(MarkdownViewEvent::DiskState);
            cx.notify();
            return;
        }
        let current_stamp = stamp_of(&path);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                {
                    let mut disk = lock(&self.disk);
                    disk.stamp = current_stamp;
                    disk.hash = hash_of(text.as_bytes());
                    disk.conflict = false;
                }
                self.state
                    .update(cx, |state, cx| state.set_source(&text, cx))
                    .ok();
                cx.emit(MarkdownViewEvent::DiskState);
                cx.notify();
            }
            Err(_) => {
                lock(&self.disk).conflict = true;
                cx.notify();
            }
        }
    }

    /// Pick up a clean external change, or raise the conflict warning while edits wait.
    ///
    /// Returns whether the view or its warning changed.
    pub(crate) fn sync_from_disk(&mut self, cx: &mut Context<Self>) -> bool {
        // Raw mode edits live in the raw code editor, which tracks the file itself.
        if self.raw_mode {
            return false;
        }
        let path = self.path.clone();
        let pending = lock(&self.pending).is_some();
        let (stamp, hash, conflict) = {
            let disk = lock(&self.disk);
            (disk.stamp, disk.hash, disk.conflict)
        };
        let current_stamp = stamp_of(&path);
        let changed = if stamp == current_stamp {
            false
        } else {
            match std::fs::read(&path) {
                Ok(bytes) => hash_of(&bytes) != hash,
                Err(_) => true,
            }
        };
        if pending {
            if changed && !conflict {
                lock(&self.disk).conflict = true;
                cx.emit(MarkdownViewEvent::DiskState);
                cx.emit(MarkdownViewEvent::Conflict);
                cx.notify();
                return true;
            }
            if !changed && conflict {
                lock(&self.disk).conflict = false;
                cx.emit(MarkdownViewEvent::DiskState);
                cx.notify();
                return true;
            }
            return false;
        }
        if !changed {
            if conflict {
                lock(&self.disk).conflict = false;
                cx.emit(MarkdownViewEvent::DiskState);
                cx.notify();
                return true;
            }
            return false;
        }
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                {
                    let mut disk = lock(&self.disk);
                    disk.stamp = current_stamp;
                    disk.hash = hash_of(text.as_bytes());
                    disk.conflict = false;
                }
                self.state
                    .update(cx, |state, cx| state.set_source(&text, cx))
                    .ok();
            }
            Err(_) => {
                lock(&self.disk).conflict = true;
            }
        }
        cx.emit(MarkdownViewEvent::DiskState);
        cx.notify();
        true
    }

    /// Keep the file's tab: the next file opened gets a tab of its own.
    pub(crate) fn pin(&mut self, cx: &mut Context<Self>) {
        if !self.preview {
            return;
        }
        self.preview = false;
        cx.notify();
    }

    /// The file's name, the tab's title.
    pub(crate) fn name(&self) -> SharedString {
        if let Some(title) = &self.title {
            return title.clone();
        }
        self.path
            .file_name()
            .map(|name| SharedString::from(name.to_string_lossy().to_string()))
            .unwrap_or_else(|| SharedString::from("Markdown"))
    }

    /// Whether the pane shows the raw Markdown source.
    pub(crate) fn is_raw(&self) -> bool {
        self.raw_mode
    }

    /// The raw editor, while it is the mode being shown.
    pub(crate) fn raw_view(&self) -> Option<Entity<CodeView>> {
        self.raw_mode.then(|| self.raw.clone()).flatten()
    }

    /// The directory relative image URIs resolve against.
    pub(crate) fn root(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("."))
    }

    /// The keyboard's owner: whichever mode is showing.
    pub(crate) fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.raw_view() {
            Some(raw) => raw.read(cx).focus_handle(cx),
            None => self.state.read(cx).focus_handle(cx),
        }
    }

    /// Switch between the rendered note and its raw Markdown source.
    ///
    /// The mode being left is written out first, and the mode being entered parses
    /// exactly that text, so neither can lose the other's edits.
    pub(crate) fn toggle_raw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.raw_mode {
            let Some(raw) = self.raw.take() else {
                self.raw_mode = false;
                return;
            };
            let text = raw.read(cx).text(cx);
            let (stamp, hash) = raw.read(cx).disk_version();
            raw.update(cx, |raw, _| raw.discard_pending());
            self._raw_change = None;
            {
                let mut disk = lock(&self.disk);
                disk.stamp = stamp;
                disk.hash = hash;
                disk.conflict = false;
            }
            self.publish(&text, cx);
            self.state
                .update(cx, |state, cx| state.set_source(&text, cx))
                .ok();
            self.raw_mode = false;
            let focus = self.state.read(cx).focus_handle(cx);
            focus.focus(window, cx);
        } else {
            let source = self.state.read(cx).source();
            self.publish(&source, cx);
            let path = self.path.clone();
            let service = Arc::clone(&self.service);
            let raw = cx.new(|cx| CodeView::new_with_service(path, source, service, window, cx));
            let focus = raw.read(cx).focus_handle(cx);
            self._raw_change = Some(cx.subscribe(&raw, |view, raw, event: &CodeViewEvent, cx| {
                match event {
                    CodeViewEvent::Edited => {
                        // Raw-source edits are edits to the same file: autosave them the
                        // way the rendered editor does, so closing the tab cannot lose
                        // them and the tab dot follows the file.
                        let text = raw.read(cx).text(cx);
                        view.publish(&text, cx);
                        view.preview = false;
                        cx.emit(MarkdownViewEvent::Edited);
                    }
                    CodeViewEvent::SaveConflict => {
                        cx.emit(MarkdownViewEvent::RawConflict(raw.clone()));
                    }
                    CodeViewEvent::SaveAsRequested => {}
                }
            }));
            self.raw = Some(raw);
            self.raw_mode = true;
            focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Write the file's text to disk, once the editing settles.
    ///
    /// The write happens on a background thread: the window never waits for the disk.
    /// A file that changed on disk is not overwritten: the edits stay waiting and the
    /// tab wears the conflict warning.
    fn publish(&mut self, text: &str, cx: &mut Context<Self>) {
        let pending = self.pending.clone();
        let pending_path = self.pending_path.clone();
        let disk = self.disk.clone();
        let service = Arc::clone(&self.service);
        *lock(&pending) = Some(text.to_owned());
        // The pending write is replaced: a burst of editing is one write.
        self.write = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(WRITE_DELAY).await;
            let outcome = cx
                .background_executor()
                .spawn(
                    async move { write_pending(&pending, &pending_path, &disk, &service, false) },
                )
                .await;
            match outcome {
                WriteOutcome::Written => {
                    view.update(cx, |_view, cx| {
                        cx.emit(MarkdownViewEvent::DiskState);
                        cx.notify();
                    })
                    .ok();
                }
                WriteOutcome::Conflict => {
                    view.update(cx, |_view, cx| {
                        cx.emit(MarkdownViewEvent::DiskState);
                        cx.emit(MarkdownViewEvent::Conflict);
                        cx.notify();
                    })
                    .ok();
                }
                WriteOutcome::Failed(error) => {
                    tracing::error!(%error, "markdown: could not write the file");
                }
                WriteOutcome::Skipped => {}
            }
        }));
    }
}

/// Write the waiting text if the file still holds what the editor last saw.
fn write_pending(
    pending: &Mutex<Option<String>>,
    pending_path: &Mutex<PathBuf>,
    disk: &Mutex<MarkdownDisk>,
    service: &FileService,
    force: bool,
) -> WriteOutcome {
    let Some(text) = lock(pending).clone() else {
        return WriteOutcome::Skipped;
    };
    let path = lock(pending_path).clone();
    if service.is_remote(&path) {
        return match service.save_remote(&path, text.as_bytes(), force) {
            Ok(()) => {
                let mut disk = lock(disk);
                disk.stamp = stamp_of(&path);
                disk.hash = hash_of(text.as_bytes());
                disk.conflict = false;
                let mut waiting = lock(pending);
                if waiting.as_deref() == Some(text.as_str()) {
                    *waiting = None;
                }
                WriteOutcome::Written
            }
            Err(RemoteSaveError::Conflict) => {
                lock(disk).conflict = true;
                WriteOutcome::Conflict
            }
            Err(RemoteSaveError::Failed(error)) => {
                WriteOutcome::Failed(std::io::Error::other(error))
            }
        };
    }
    let (stamp, hash) = {
        let disk = lock(disk);
        (disk.stamp, disk.hash)
    };
    let current_stamp = stamp_of(&path);
    let current_bytes = if stamp == current_stamp {
        None
    } else {
        Some(std::fs::read(&path))
    };
    let changed = match &current_bytes {
        None => false,
        Some(Ok(bytes)) => hash_of(bytes) != hash,
        Some(Err(_)) => true,
    };
    // The file already holds exactly the text waiting to be written (for example,
    // the raw editor saved it explicitly): adopt it as written instead of raising a
    // conflict that would leave the pending edit stuck forever.
    let already_written = changed
        && match &current_bytes {
            Some(Ok(bytes)) => hash_of(bytes) == hash_of(text.as_bytes()),
            _ => false,
        };
    if changed && !already_written && !force {
        lock(disk).conflict = true;
        return WriteOutcome::Conflict;
    }
    if !already_written && let Err(error) = write_atomic(&path, &text) {
        return WriteOutcome::Failed(error);
    }
    {
        let mut disk = lock(disk);
        disk.stamp = stamp_of(&path);
        disk.hash = hash_of(text.as_bytes());
        disk.conflict = false;
    }
    // The text is on the disk, so it is not waiting any more. Text that
    // arrived while the file was written is still waiting.
    let mut waiting = lock(pending);
    if waiting.as_deref() == Some(text.as_str()) {
        *waiting = None;
    }
    WriteOutcome::Written
}

impl Drop for MarkdownView {
    /// A tab that closes with edits in it writes them: the file on disk is the
    /// document, and there is no unsaved state to lose.
    ///
    /// The write is not cancelled with the tab: it runs on the background thread, and
    /// the file is written a moment after the tab closed.
    fn drop(&mut self) {
        if let Some(write) = self.write.take() {
            write.detach();
        }
    }
}

/// The text waiting to be written, even if the thread that held it panicked.
fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|error| error.into_inner())
}

/// Whether a path names a Markdown file the WYSIWYG editor opens.
pub(crate) fn is_markdown_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("markdown")
        })
}
