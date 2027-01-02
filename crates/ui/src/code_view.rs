//! A file open in a code tab: the editor's engine over a path on disk.
//!
//! The engine is the component layer's own: a rope-backed editor with
//! tree-sitter highlighting, line numbers, folding and undo. The view owns the
//! file: it reads it when it opens, saves it only when the user asks (Ctrl+S or
//! the editor's context menu), and reloads it when the file changed underneath.
//!
//! Nothing here reads or writes the whole file to find out what changed: the
//! file's stamp (its size and the time it was touched) says that, and only a
//! file that moved is read.
//!
//! The disk is never touched on the UI thread: the file is written and read on a
//! background thread, and a write lands in a temporary file that takes the file's
//! place in one step, so a reader never sees half a file.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::future::Either;
use gpui_kit::component::input::{EditorState, InputEvent, Position, Rope};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, BackgroundExecutor, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    SharedString, Subscription, Task, Window,
};

use crate::file_service::{FileService, RemoteSaveError};
use crate::stamp::{Stamp, stamp_of};

gpui_kit::actions!(code_view, [SaveCode]);

/// How much of the file is gathered before it is written.
///
/// The buffer is written in pieces, one per chunk of the buffer: this gathers
/// them into a few writes to the disk.
const WRITE_BUFFER: usize = 64 * 1024;

/// How long the app waits for the file to be written when it quits.
///
/// The app gives its quit handlers a moment to finish; the file gets this much
/// of it. A write that takes longer is reported rather than waited for: the app
/// must close.
const FLUSH_TIMEOUT: Duration = Duration::from_millis(150);

/// The language a file is written in, by its extension.
///
/// The names are the ones the highlighter's registry knows. A file whose
/// extension names no grammar is plain source.
pub(crate) fn language_for(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("sh" | "bash" | "zsh" | "ksh" | "fish") => "bash",
        Some("py" | "py3" | "pyi") => "python",
        Some("rs") => "rust",
        Some("js" | "mjs" | "cjs") => "javascript",
        Some("jsx") => "tsx",
        Some("ts" | "mts" | "cts") => "typescript",
        Some("tsx") => "tsx",
        Some("json" | "jsonc" | "json5") => "json",
        Some("yaml" | "yml") => "yaml",
        Some("toml" | "ini" | "cfg") => "toml",
        Some("html" | "htm" | "xml" | "svg") => "html",
        Some("css" | "scss" | "sass" | "less") => "css",
        Some("c" | "h") => "c",
        Some("cpp" | "cc" | "cxx" | "hpp" | "hh") => "cpp",
        Some("cs") => "csharp",
        Some("go") => "go",
        Some("java") => "java",
        Some("kt" | "kts") => "kotlin",
        Some("php") => "php",
        Some("rb") => "ruby",
        Some("lua") => "lua",
        Some("sql") => "sql",
        Some("swift") => "swift",
        Some("scala") => "scala",
        Some("md" | "markdown") => "markdown",
        Some("diff" | "patch") => "diff",
        Some("mk" | "make") => "make",
        Some("zig") => "zig",
        Some("ex" | "exs") => "elixir",
        Some("svelte") => "svelte",
        Some("proto") => "proto",
        Some("graphql" | "gql") => "graphql",
        _ => "text",
    }
}

/// The hash of a run of bytes, as FNV-1a.
///
/// The hash says whether the file on disk still holds what the editor wrote,
/// for the rare file that changed underneath. It is not a checksum to trust:
/// it tells two versions of a file apart.
pub(crate) fn hash_of(bytes: &[u8]) -> u64 {
    let mut hash = Hash::new();
    hash.write(bytes);
    hash.finish()
}

/// A hash of the bytes that pass through it.
struct Hash {
    /// The hash so far.
    value: u64,
}

impl Hash {
    /// A hash that has seen nothing yet.
    const fn new() -> Self {
        Self {
            value: 0xcbf2_9ce4_8422_2325,
        }
    }

    /// Take in a run of bytes.
    fn write(&mut self, bytes: &[u8]) {
        const PRIME: u64 = 0x0000_0100_0000_01b3;
        for byte in bytes {
            self.value ^= u64::from(*byte);
            self.value = self.value.wrapping_mul(PRIME);
        }
    }

    /// The hash of everything it has seen.
    const fn finish(&self) -> u64 {
        self.value
    }
}

/// A writer that hashes what passes through it.
struct HashingWriter<'a, W> {
    /// Where the bytes go.
    inner: &'a mut W,
    /// The hash of the bytes that went there.
    hash: Hash,
}

impl<W: Write> Write for HashingWriter<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.hash.write(&buf[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Write the rope to the file, and hash what was written.
///
/// The rope is written as it lies: the text is never copied into a string
/// first, so writing a big file costs the write and nothing more.
fn write_rope(path: &Path, rope: &Rope) -> io::Result<u64> {
    let file = std::fs::File::create(path)?;
    let mut writer = HashingWriter {
        // The rope is written in pieces; the buffer gathers them into few writes.
        inner: &mut io::BufWriter::with_capacity(WRITE_BUFFER, file),
        hash: Hash::new(),
    };
    rope.write_to(&mut writer)?;
    writer.inner.flush()?;
    Ok(writer.hash.finish())
}

/// Write the text to the file, in one step.
///
/// The text lands in a temporary file next to the file, which then takes the
/// file's place: a reader sees the old file or the new one, never half of one.
pub(crate) fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    write_through_temporary(path, |temporary| std::fs::write(temporary, text))
}

/// Write bytes to the file, in one step.
///
/// The same temporary-file swap as [`write_atomic`], for binary files such as images.
pub(crate) fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_through_temporary(path, |temporary| std::fs::write(temporary, bytes))
}

/// Write a file on the background thread and wait for the write, but not forever.
///
/// The app goes away when this returns: the file must hold the text before then,
/// or the edit is lost. A write that does not finish in time is reported and the
/// app closes anyway.
pub(crate) async fn write_before_quit(
    executor: &BackgroundExecutor,
    write: impl FnOnce() -> io::Result<()> + Send + 'static,
) -> io::Result<()> {
    let writing = Box::pin(executor.spawn(async move { write() }));
    let deadline = Box::pin(executor.timer(FLUSH_TIMEOUT));
    match futures::future::select(writing, deadline).await {
        Either::Left((result, _)) => result,
        Either::Right(((), _)) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the write did not finish before the app quit",
        )),
    }
}

/// Write the rope to the file, in one step, and hash what was written.
///
/// The rope lands in a temporary file next to the file, which then takes the
/// file's place: a reader sees the old file or the new one, never half of one.
fn write_rope_atomic(path: &Path, rope: &Rope) -> io::Result<u64> {
    write_through_temporary(path, |temporary| write_rope(temporary, rope))
}

/// Write the file through a temporary file that takes its place in one step.
///
/// The temporary file keeps the permissions of the file it replaces: the rename
/// takes the temporary file's permissions with it, so a file the user keeps
/// private must not become readable because the editor wrote it.
fn write_through_temporary<T>(
    path: &Path,
    write: impl FnOnce(&Path) -> io::Result<T>,
) -> io::Result<T> {
    let options = fsutil::AtomicOptions::new().preserve_permissions();
    fsutil::replace_atomic(path, &options, write)
}

/// What the editor and the thread that saves the file share.
///
/// The editor stages the text it holds; an explicit save takes it and writes it
/// on a background thread, so the state is behind a lock.
#[derive(Default)]
struct WriteState {
    /// The buffer's text, waiting to be written.
    pending: Option<Rope>,
    /// How many times the buffer changed: the text's revision.
    edits: u64,
    /// Whether a writer is waiting to write the text.
    writing: bool,
    /// The stamp of the file as it was last read from, or written to, disk.
    stamp: Option<Stamp>,
    /// The hash of the file's text as it was last read from, or written to, disk.
    written: u64,
}

/// The file's writer: the state it shares with the editor.
#[derive(Clone, Default)]
struct Writer {
    /// The state the editor publishes the text to.
    state: Arc<Mutex<WriteState>>,
}

impl Writer {
    /// Stage the text the editor holds for the next explicit save.
    ///
    /// The text is published with a revision: the writer says which revision it
    /// wrote, so the editor knows whether the file holds what it holds.
    fn stage(&self, text: Rope) {
        let mut state = lock(&self.state);
        state.edits += 1;
        state.pending = Some(text);
    }

    /// Forget the text waiting to be saved.
    fn forget(&self) {
        lock(&self.state).pending = None;
    }

    /// How many times the buffer changed.
    fn edits(&self) -> u64 {
        lock(&self.state).edits
    }

    /// Take the staged text for an explicit save, when no save is already running.
    fn start_save(&self, force: bool) -> Option<(u64, Rope, bool)> {
        let mut state = lock(&self.state);
        if state.writing {
            return None;
        }
        let text = state.pending.clone()?;
        state.writing = true;
        Some((state.edits, text, force))
    }

    /// The writer is done. It says whether an edit arrived while it was stopping.
    fn stop(&self) -> bool {
        let mut state = lock(&self.state);
        state.writing = false;
        state.pending.is_some()
    }

    /// The stamp of the file as it was last read from, or written to, disk.
    fn stamp(&self) -> Option<Stamp> {
        lock(&self.state).stamp
    }

    /// Remember what the file holds now.
    fn remember(&self, stamp: Option<Stamp>, written: u64) {
        let mut state = lock(&self.state);
        state.stamp = stamp;
        state.written = written;
    }

    /// Point the writer at the file's new path after a rename or move.
    fn relocate(&self, path: &Path) {
        let mut state = lock(&self.state);
        state.stamp = stamp_of(path);
    }

    /// The file holds the text of this revision: there is nothing left to write.
    ///
    /// Text that arrived while the file was written is not forgotten: it is
    /// written by the next write.
    fn wrote(&self, revision: u64) {
        let mut state = lock(&self.state);
        if state.edits == revision {
            state.pending = None;
        }
    }
}

/// What the writer found on disk.
enum Outcome {
    /// The file was written: it holds the text of this revision now.
    Written(u64),
    /// The file changed underneath: it was not written.
    Changed,
    /// The file could not be written.
    Failed(io::Error),
}

/// Write the text to the file, and say what happened.
///
/// The write is atomic: the text lands in a temporary file that takes the file's
/// place in one step, so a reader never sees half a file.
///
/// A file that changed underneath is not written: the other change is worth more
/// than the keystroke that followed it.
fn write_pending(
    writer: &Writer,
    service: &FileService,
    path: &Path,
    text: &Rope,
    revision: u64,
    force: bool,
) -> Outcome {
    if service.is_remote(path) {
        let mut bytes = Vec::new();
        if let Err(error) = text.write_to(&mut bytes) {
            return Outcome::Failed(error);
        }
        return match service.save_remote(path, &bytes, force) {
            Ok(()) => {
                writer.remember(stamp_of(path), hash_of(&bytes));
                writer.wrote(revision);
                Outcome::Written(revision)
            }
            Err(RemoteSaveError::Conflict) => Outcome::Changed,
            Err(RemoteSaveError::Failed(error)) => Outcome::Failed(io::Error::other(error)),
        };
    }
    if !force && changed_underneath(writer, path) {
        return Outcome::Changed;
    }
    match write_rope_atomic(path, text) {
        Ok(hash) => {
            writer.remember(stamp_of(path), hash);
            writer.wrote(revision);
            Outcome::Written(revision)
        }
        Err(error) => Outcome::Failed(error),
    }
}

/// Whether the file on disk holds something else than what the editor wrote.
///
/// The file's stamp settles it: a file that did not move is the file the editor
/// wrote. A file that moved is read, because a file that was only touched still
/// holds what the editor wrote.
fn changed_underneath(writer: &Writer, path: &Path) -> bool {
    let (stamp, written) = {
        let state = lock(&writer.state);
        (state.stamp, state.written)
    };
    match (stamp, stamp_of(path)) {
        // The file is gone: it is written again, as it was before.
        (_, None) => false,
        // The file did not move: it holds what the editor wrote.
        (Some(stamp), Some(now)) if stamp == now => false,
        // The file moved: it holds something else than what the editor wrote.
        _ => match std::fs::read(path) {
            Ok(text) => hash_of(&text) != written,
            Err(_) => false,
        },
    }
}

/// The file's text and its stamp, if the file moved since it was last written.
///
/// The stamp says whether the file moved: a file that did not move holds what
/// the editor wrote, and is not read again.
fn read_changed(path: &Path, stamp: Stamp) -> Option<(String, Option<Stamp>)> {
    if stamp_of(path).as_ref() == Some(&stamp) {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    Some((text, stamp_of(path)))
}

/// The state, even if the thread that held it panicked.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

/// A file open in a code tab.
pub(crate) struct CodeView {
    /// The editor's engine: the buffer, the caret, the undo history.
    pub(crate) state: Entity<EditorState>,
    /// The file on disk; `None` for a new buffer that has not been saved yet.
    pub(crate) path: Option<PathBuf>,
    /// The directory a Save As prompt starts in.
    save_dir: PathBuf,
    /// The writer: the state it shares with the thread that writes the file.
    writer: Writer,
    /// Whether the buffer holds edits the file on disk does not have.
    dirty: bool,
    /// How many times the file was asked to be read again: a read that lands
    /// after a newer request is dropped.
    reloads: u64,
    /// The task that writes the file after an explicit save.
    write: Option<Task<()>>,
    /// Whether the file sits in a preview tab: the tab's title is italic, and the
    /// next file opened takes this tab's place. A tab the user pinned, or a file
    /// the user changed, is not a preview.
    preview: bool,
    /// What went wrong last, shown in the pane's header.
    pub(crate) error: Option<SharedString>,
    /// The file changed on disk while the buffer held unsaved edits.
    conflict: bool,
    /// Remote file saves, etags and mirrors.
    service: Arc<FileService>,
    /// The subscription that watches the editor for changes.
    _change: Subscription,
}

/// What a code view tells the workspace about the file it holds.
pub(crate) enum CodeViewEvent {
    /// The file changed: its tab is no longer a preview tab.
    Edited,
    /// An untitled buffer was saved: the window asks for a path.
    SaveAsRequested,
    /// The file changed on disk under an edited buffer: the window asks whether saving
    /// should overwrite it.
    SaveConflict,
}

impl EventEmitter<CodeViewEvent> for CodeView {}

impl CodeView {
    /// A view over `path` whose saves go through `service` when it is a remote mirror.
    pub(crate) fn new_with_service(
        path: PathBuf,
        text: String,
        service: Arc<FileService>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let language = language_for(&path);
        let written = hash_of(text.as_bytes());
        let saved = SharedString::new(text);
        let state = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .default_value(saved.clone())
        });
        let change = cx.subscribe(&state, |view, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                view.changed(cx);
            }
        });
        let writer = Writer::default();
        // The file's stamp is what says whether it moved since it was read.
        writer.remember(stamp_of(&path), written);
        let save_dir = path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            state,
            path: Some(path),
            save_dir,
            writer,
            dirty: false,
            reloads: 0,
            write: None,
            preview: true,
            error: None,
            conflict: false,
            service,
            _change: change,
        }
    }

    /// A new buffer with no file yet: Save asks for a path and writes it there.
    pub(crate) fn untitled(save_dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = SharedString::new_static("");
        let state = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("text")
                .default_value(saved.clone())
        });
        let change = cx.subscribe(&state, |view, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                view.changed(cx);
            }
        });
        Self {
            state,
            path: None,
            save_dir,
            writer: Writer::default(),
            dirty: false,
            reloads: 0,
            write: None,
            preview: false,
            error: None,
            conflict: false,
            service: Arc::new(FileService::new()),
            _change: change,
        }
    }

    /// The directory Save As starts in.
    pub(crate) fn save_dir(&self) -> &Path {
        &self.save_dir
    }

    /// Whether the buffer has no file yet.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_untitled(&self) -> bool {
        self.path.is_none()
    }

    /// Put the caret at `line` and `column`, both one-based, and take the keyboard.
    ///
    /// A line past the end lands on the file's last line: the position is where a
    /// command's output pointed, and the file may have moved since.
    pub(crate) fn reveal(
        &mut self,
        line: u32,
        column: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line = line.saturating_sub(1);
        let column = column.unwrap_or(1).saturating_sub(1);
        self.state.update(cx, |state, cx| {
            state.set_cursor_position(Position::new(line, column), window, cx);
        });
    }

    /// The buffer's text, as the editor holds it.
    pub(crate) fn text(&self, cx: &App) -> String {
        self.state.read(cx).text().to_string()
    }

    /// Forget the staged text: another view now owns the file's text.
    ///
    /// Raw mode hands its text to the Markdown view when switching back, so
    /// the old editor must not save the older text later.
    pub(crate) fn discard_pending(&mut self) {
        self.writer.forget();
        self.dirty = false;
    }

    /// Open the editor's own find panel, with the replace row when `replace_mode`.
    ///
    /// The editor's engine owns the matches, the counter and the replace row;
    /// this only opens (or re-activates) the panel on its state.
    pub(crate) fn open_find(&mut self, replace_mode: bool, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.open_search(replace_mode, cx);
        });
    }

    /// The file's name, the tab's title.
    pub(crate) fn name(&self) -> SharedString {
        match &self.path {
            Some(path) => path
                .file_name()
                .map(|name| SharedString::from(name.to_string_lossy().to_string()))
                .unwrap_or_else(|| SharedString::from("Code")),
            None => SharedString::from("Untitled"),
        }
    }

    /// The editor's focus handle: the keyboard follows it.
    pub(crate) fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.state.read(cx).focus_handle(cx).clone()
    }

    /// Whether the file sits in a preview tab.
    pub(crate) fn is_preview(&self) -> bool {
        self.preview
    }

    /// Whether the buffer holds edits the file on disk does not have.
    pub(crate) fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Whether closing this view would lose edits.
    pub(crate) fn needs_discard_confirm(&self) -> bool {
        self.is_dirty()
    }

    /// Follow the file to its new path after a rename or move in the tree.
    pub(crate) fn relocate(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.path.as_ref() == Some(&path) {
            return;
        }
        if let Some(parent) = path.parent() {
            self.save_dir = parent.to_path_buf();
        }
        self.writer.relocate(&path);
        self.path = Some(path);
        self.error = None;
        self.conflict = false;
        cx.notify();
    }

    /// Whether the file on disk moved away from an edited buffer.
    pub(crate) fn has_conflict(&self) -> bool {
        self.conflict
    }

    /// The stamp and hash of the file as this view last read or wrote it.
    pub(crate) fn disk_version(&self) -> (Option<Stamp>, u64) {
        let state = lock(&self.writer.state);
        (state.stamp, state.written)
    }

    /// Notice a disk change underneath an edited buffer, so the tab can wear a warning
    /// mark instead of the change staying invisible until save.
    pub(crate) fn check_disk_conflict(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(path) = self.path.clone() else {
            if self.conflict {
                self.conflict = false;
                cx.notify();
                return true;
            }
            return false;
        };
        if !self.dirty {
            if self.conflict {
                self.conflict = false;
                cx.notify();
                return true;
            }
            return false;
        }
        let conflict = changed_underneath(&self.writer, &path);
        if conflict != self.conflict {
            self.conflict = conflict;
            if conflict {
                self.error = Some(SharedString::from(format!(
                    "{} changed on disk; saving will ask first",
                    self.name()
                )));
            } else {
                self.error = None;
            }
            cx.notify();
            return true;
        }
        false
    }

    /// The file was deleted from disk while open: keep the buffer, say why saving would
    /// create it again, and clear the stamp so an explicit save still works.
    pub(crate) fn note_deleted(&mut self, cx: &mut Context<Self>) {
        if self.path.is_none() {
            return;
        }
        self.error = Some(SharedString::from(format!(
            "{} was deleted from disk",
            self.name()
        )));
        self.writer.remember(None, 0);
        cx.notify();
    }

    /// Keep the file's tab: the next file opened gets a tab of its own.
    pub(crate) fn pin(&mut self, cx: &mut Context<Self>) {
        if !self.preview {
            return;
        }
        self.preview = false;
        cx.notify();
    }

    /// The buffer changed: the file waits for the user to save it.
    fn changed(&mut self, cx: &mut Context<Self>) {
        // A changed file is a file the user is working in: its tab stays, and the
        // strip drops the italic a preview tab wears.
        if self.preview {
            self.preview = false;
            cx.emit(CodeViewEvent::Edited);
        }
        self.dirty = true;
        // Stage the buffer's text for the next explicit save.
        let text = self.state.read(cx).text().clone();
        self.writer.stage(text);
    }

    /// Save the buffer to disk now (Ctrl+S or the editor's context menu).
    ///
    /// The file is written off the UI thread: the window never waits for the
    /// disk. A save already in flight finishes first; another press is ignored
    /// until it lands.
    pub(crate) fn save(&mut self, cx: &mut Context<Self>) {
        if self.conflict {
            self.error = Some(SharedString::from(format!(
                "{} changed on disk; choose Overwrite or Cancel",
                self.name()
            )));
            cx.emit(CodeViewEvent::SaveConflict);
            cx.notify();
            return;
        }
        self.save_with_force(false, cx);
    }

    /// Save the buffer over the version on disk, after the user confirmed overwriting it.
    pub(crate) fn force_save(&mut self, cx: &mut Context<Self>) {
        self.conflict = false;
        self.save_with_force(true, cx);
    }

    fn save_with_force(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            cx.emit(CodeViewEvent::SaveAsRequested);
            return;
        };
        let Some((revision, text, force)) = self.writer.start_save(force) else {
            return;
        };
        self.error = None;
        let writer = self.writer.clone();
        let service = Arc::clone(&self.service);
        self.write = Some(cx.spawn(async move |view, cx| {
            // The file is written off the UI thread: the window never waits
            // for the disk.
            let outcome = cx
                .background_executor()
                .spawn(
                    async move { write_pending(&writer, &service, &path, &text, revision, force) },
                )
                .await;
            view.update(cx, |view, cx| view.wrote(outcome, cx)).ok();
        }));
        cx.notify();
    }

    /// Attach a path to an untitled buffer and write the buffer there.
    ///
    /// The workspace has already checked that the path is free; the write runs
    /// off the UI thread through the same writer a named file uses.
    pub(crate) fn save_as(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.path.is_some() {
            return;
        }
        if let Some(parent) = path.parent() {
            self.save_dir = parent.to_path_buf();
        }
        self.path = Some(path);
        self.error = None;
        self.conflict = false;
        self.preview = false;
        self.dirty = true;
        let text = self.state.read(cx).text().clone();
        self.writer.remember(None, 0);
        self.writer.stage(text);
        self.save(cx);
        cx.notify();
    }

    /// The write is done: the file holds the text, or it does not.
    fn wrote(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        self.writer.stop();
        match outcome {
            Outcome::Written(revision) => {
                self.error = None;
                if revision == self.writer.edits() {
                    // The file holds what the buffer holds: there is nothing left
                    // to write.
                    self.dirty = false;
                }
            }
            Outcome::Changed => {
                self.conflict = true;
                self.error = Some(SharedString::from(format!(
                    "{} changed on disk; choose Overwrite or Cancel",
                    self.name()
                )));
                cx.emit(CodeViewEvent::SaveConflict);
            }
            Outcome::Failed(error) => {
                tracing::error!(%error, path = %self.name(), "code: could not write the file");
                self.error = Some(SharedString::from(format!(
                    "Could not save {}: {error}",
                    self.name()
                )));
            }
        }
        cx.notify();
    }

    /// Reload the file from disk immediately, discarding pending edits.
    pub(crate) fn reload_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        let stamp = stamp_of(&path);
        self.writer.remember(stamp, hash_of(text.as_bytes()));
        self.writer.forget();
        self.dirty = false;
        self.conflict = false;
        self.error = None;
        self.state.update(cx, |state, cx| {
            state.set_value(SharedString::new(text), window, cx)
        });
        cx.notify();
    }

    /// Reload the file when it changed on disk and the buffer still holds what
    /// this view last wrote.
    ///
    /// A buffer with an edit the file does not have keeps its edit: reloading
    /// would throw it away.
    ///
    /// The file is read off the UI thread: a big file must not freeze the window.
    pub(crate) fn reload_if_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        // A buffer with edits the file does not have keeps them, but a change on disk
        // still surfaces as a warning.
        if self.dirty {
            self.check_disk_conflict(cx);
            return;
        }
        if self.conflict {
            self.conflict = false;
            self.error = None;
            cx.notify();
        }
        // The stamp says whether the file moved: a file that did not move holds
        // what this view wrote, and is not read again.
        let Some(stamp) = self.writer.stamp() else {
            return;
        };
        if self.error.is_some() {
            self.error = None;
            cx.notify();
        }
        // The file asked about last is the file that is read: a read that lands
        // after a newer request is dropped.
        self.reloads += 1;
        let request = self.reloads;
        cx.spawn_in(window, async move |view, cx| {
            let read = cx
                .background_executor()
                .spawn(async move { read_changed(&path, stamp) })
                .await;
            cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    if view.reloads != request {
                        return;
                    }
                    let Some((text, stamp)) = read else {
                        return;
                    };
                    view.writer.remember(stamp, hash_of(text.as_bytes()));
                    view.writer.forget();
                    view.dirty = false;
                    view.conflict = false;
                    view.error = None;
                    let unchanged = view.state.read(cx).text().to_string() == text;
                    if !unchanged {
                        view.state.update(cx, |state, cx| {
                            state.set_value(SharedString::new(text), window, cx)
                        });
                    }
                    cx.notify();
                })
                .ok();
            })
            .ok();
        })
        .detach();
    }
}

impl Drop for CodeView {
    /// An explicit save already running finishes after the tab closes.
    fn drop(&mut self) {
        if let Some(write) = self.write.take() {
            write.detach();
        }
    }
}
