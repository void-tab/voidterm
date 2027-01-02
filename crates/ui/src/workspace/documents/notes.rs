//! Note persistence: the shared, off-thread note store that debounces a body and writes
//! it back with its title and frontmatter, plus the inline title validation and commit.

use std::io;
use std::sync::{LazyLock, Mutex, MutexGuard};

use fsutil::{AtomicOptions, write_atomic};
use gpui_kit::BackgroundExecutor;

use super::*;

impl Workspace {
    /// Write the editor's body back, composing it with the permanent title and frontmatter.
    ///
    /// The write waits for the typing to stop and then runs on the window's background
    /// thread, so a keystroke never waits for the disk.
    pub(in crate::workspace) fn save_document(&mut self, index: usize, body: &str, cx: &App) {
        let Some(entry) = self.space(index, cx) else {
            return;
        };
        let Some(frontmatter) = self
            .document(index, cx)
            .map(|document| document.frontmatter.clone())
        else {
            return;
        };
        let Some(space) = entry.topical() else {
            return;
        };
        NOTES.persist(
            entry.id,
            NoteTarget {
                path: space.path.clone(),
                name: space.name.clone(),
                frontmatter,
            },
            body.to_owned(),
        );
    }

    /// Let the notes write themselves off the window's thread.
    ///
    /// The write waits for the typing to stop and then runs on the background executor:
    /// a note that takes a moment to write must not freeze the window. The last edit is
    /// written when the app quits, so nothing the user typed is lost.
    ///
    /// A test reads the file right after the edit, so it keeps writing it as it goes.
    pub(super) fn observe_notes(&mut self, cx: &mut Context<Self>) {
        if cfg!(test) {
            return;
        }
        if !NOTES.attach_executor(cx.background_executor().clone()) {
            return;
        }
        // The last edit is written before the app goes away.
        let quit = cx.on_app_quit(|_workspace, cx| {
            let executor = cx.background_executor().clone();
            async move {
                let _ = executor.spawn(async move { NOTES.flush() }).await;
            }
        });
        quit.detach();
    }

    /// Validate a title change and show or clear the inline error.
    pub(super) fn check_title(&mut self, index: usize, title: &str, cx: &mut Context<Self>) {
        let error = self.title_problem(index, title, cx);
        if let Some(document) = self.document_mut(index, cx) {
            document.title_error = error;
        }
        // The title's reserved height follows its text, so repaint on every change.
        cx.notify();
    }

    /// Why `title` cannot name this space, if it cannot.
    fn title_problem(&self, index: usize, title: &str, cx: &App) -> Option<SharedString> {
        let title = title.trim();
        if title.is_empty() {
            return Some(SharedString::from("A space needs a name"));
        }
        if title.contains(['\n', '\r']) {
            return Some(SharedString::from("A title is one line"));
        }
        if !title.chars().any(char::is_alphanumeric) {
            return Some(SharedString::from("Use at least one letter or number"));
        }
        let entry = self.space(index, cx)?;
        let current_slug = entry.topical()?.slug.clone();
        let slug = slugify(title);
        let project = self.project.as_ref()?;
        // Judge clashes against the project's files, not stale sidebar rows.
        for other in project.spaces() {
            if other.slug == current_slug {
                continue;
            }
            if other.slug == slug || other.name.eq_ignore_ascii_case(title) {
                return Some(SharedString::from(format!("{title} is already a space")));
            }
        }
        if slug != current_slug && project.data_dir.join(format!("{slug}.md")).exists() {
            return Some(SharedString::from(format!("{slug}.md is already a file")));
        }
        None
    }

    /// Whether the inline title still says what the space is named.
    pub(super) fn title_is_committed(&self, index: usize, title: &str, cx: &App) -> bool {
        self.space(index, cx)
            .and_then(|entry| entry.topical())
            .is_some_and(|space| space.name == title.trim())
    }

    /// Enter on an unchanged inline title: open an empty line between the
    /// title and the body, and put the caret there.
    pub(super) fn start_body_line(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(editor) = self
            .document(index, cx)
            .map(|document| document.state.clone())
        else {
            return;
        };
        let Some(window) = cx.active_window() else {
            return;
        };
        let _ = window.update(cx, |_, window, cx| {
            editor.update(cx, |state, cx| {
                state.insert_line_at_start(cx);
                state.focus(window, cx);
            });
        });
        cx.notify();
    }

    /// Commit the inline title: rewrite the H1 and, when the slug changed, rename the file.
    pub(in crate::workspace) fn commit_title(
        &mut self,
        index: usize,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        let title = title.trim();
        if let Some(problem) = self.title_problem(index, title, cx) {
            if let Some(document) = self.document_mut(index, cx) {
                document.title_error = Some(problem);
            }
            cx.notify();
            return;
        }
        // Nothing to rename: don't rewrite the file (and its H1) on a blur
        // or Enter that changed nothing.
        if self.title_is_committed(index, title, cx) {
            if let Some(document) = self.document_mut(index, cx) {
                document.title_error = None;
            }
            return;
        }
        let Some(entry) = self.space(index, cx) else {
            return;
        };
        let Some(old) = entry.topical().cloned() else {
            return;
        };
        let Some((body, frontmatter)) = self.document(index, cx).map(|document| {
            (
                document.state.read(cx).source(),
                document.frontmatter.clone(),
            )
        }) else {
            return;
        };
        let content = compose_space_text(&frontmatter, title, &body);
        let new_slug = slugify(title);
        let Some(root) = self
            .project
            .as_ref()
            .map(|project| project.notes_root().clone())
        else {
            return;
        };
        let new_path = root.join(format!("{new_slug}.md"));

        if new_slug == old.slug {
            if let Err(error) = write_note(&old.path, &content) {
                self.title_write_error(index, error, cx);
                return;
            }
        } else {
            if let Err(error) = write_note(&new_path, &content) {
                self.title_write_error(index, error, cx);
                return;
            }
            if let Err(error) = std::fs::remove_file(&old.path) {
                let _ = std::fs::remove_file(&new_path);
                self.title_write_error(index, error, cx);
                return;
            }
        }
        // The note is written under its new name: the write that was waiting follows it.
        NOTES.committed(entry.id, new_path.clone(), title.to_owned());

        let mut folder_moved = new_slug != old.slug;
        let old_dir = old
            .path
            .parent()
            .map(|parent| parent.join(&old.slug))
            .unwrap_or_default();
        let new_dir = old
            .path
            .parent()
            .map(|parent| parent.join(&new_slug))
            .unwrap_or_default();
        if let Some(project) = self.project.as_mut()
            && let Err(error) = project.rename_space(&old.slug, &new_slug, title, new_path.clone())
        {
            tracing::error!(
                %error,
                "document: could not record the rename of {}",
                old.path.display()
            );
            folder_moved = false;
        }
        self.remote_note_renamed(&old.path, &new_path, Some(&old_dir), Some(&new_dir), cx);
        self.spaces.set.update(cx, |spaces, _| {
            // Another window may have closed the space.
            let Some(entry) = spaces.get_mut(index) else {
                return;
            };
            let Some(space) = entry.topical_mut() else {
                return;
            };
            space.name = title.to_owned();
            space.slug = new_slug.clone();
            space.path = new_path;
            if folder_moved {
                for note in &mut entry.subnotes {
                    if let Some(file) = note.path.file_name() {
                        note.path = new_dir.join(file);
                    }
                }
            }
        });
        if folder_moved {
            self.retarget_open_paths(&old_dir, &new_dir, cx);
        }
        if let Some(document) = self.document_mut(index, cx) {
            document.title_error = None;
        }
        cx.notify();
    }

    fn title_write_error(&mut self, index: usize, error: std::io::Error, cx: &mut Context<Self>) {
        tracing::error!(%error, "document: could not save the title");
        if let Some(document) = self.document_mut(index, cx) {
            document.title_error = Some(SharedString::from(format!(
                "Could not save the title: {error}"
            )));
        }
        cx.notify();
    }

    /// Revert an unfocused title to the space's committed name, and follow external renames.
    pub(in crate::workspace) fn sync_title_input(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = self
            .space(index, cx)
            .and_then(|entry| entry.topical())
            .map(|space| space.name.clone())
        else {
            return;
        };
        let Some(input) = self
            .document(index, cx)
            .map(|document| document.title.clone())
        else {
            return;
        };
        let (focused, current) = {
            let input = input.read(cx);
            (input.focus_handle(cx).is_focused(window), input.value())
        };
        if !focused && current != name.as_str() {
            input.update(cx, |input, cx| {
                input.set_value(SharedString::from(name), window, cx);
            });
            if let Some(document) = self.document_mut(index, cx) {
                document.title_error = None;
            }
        }
    }
}

/// Where a note is written, and what it is called.
#[derive(Clone, Default)]
struct NoteTarget {
    /// The file the note lives in.
    path: PathBuf,
    /// The note's title.
    name: String,
    /// The frontmatter, kept out of the editor and written back verbatim.
    frontmatter: String,
}

/// A note that is waiting to be written.
#[derive(Default)]
struct PendingNote {
    /// Where the note is written, and what it is called.
    target: NoteTarget,
    /// The editor's body, as of the last change.
    body: String,
    /// The file does not have this body yet.
    dirty: bool,
    /// The debounce timer is running for this note.
    scheduled: bool,
}

/// The notes the windows have not written yet.
///
/// The store is shared: two windows on one project edit the same note, and the write
/// runs on the executor the first window hands over.
#[derive(Default)]
struct NoteStore {
    /// The notes waiting to be written, by the id of the space they belong to.
    pending: Mutex<HashMap<u64, PendingNote>>,
    /// The executor the write runs on; `None` until a window hands one over.
    executor: Mutex<Option<BackgroundExecutor>>,
}

/// The notes the windows have not written yet.
static NOTES: LazyLock<NoteStore> = LazyLock::new(NoteStore::default);

impl NoteStore {
    /// The note has changed: write it once the typing stops.
    ///
    /// A window that has no executor writes the note at once: there is no other thread
    /// to write on.
    fn persist(&self, space: u64, target: NoteTarget, body: String) {
        {
            let mut pending = self.lock();
            let note = pending.entry(space).or_default();
            note.target = target;
            note.body = body;
            // The file is in the change's debt until the write lands.
            note.dirty = true;
        }
        match self.executor() {
            Some(executor) => self.schedule(space, executor),
            None => self.write(space),
        }
    }

    /// Let the write run off the window's thread.
    ///
    /// It answers whether the store had no executor yet: the first window to hand one
    /// over is the one that watches for the app quitting.
    fn attach_executor(&self, executor: BackgroundExecutor) -> bool {
        let mut current = self
            .executor
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if current.is_some() {
            return false;
        }
        *current = Some(executor);
        true
    }

    /// The executor the write runs on, when a window handed one over.
    fn executor(&self) -> Option<BackgroundExecutor> {
        self.executor
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Write the note once the typing stops.
    ///
    /// The timer waits for the typing to stop, and the write that follows carries every
    /// change made while it waited: a burst of edits is one write, not one per keystroke.
    fn schedule(&self, space: u64, executor: BackgroundExecutor) {
        {
            let mut pending = self.lock();
            let Some(note) = pending.get_mut(&space) else {
                return;
            };
            if note.scheduled {
                // A write is already waiting: it carries this change too.
                return;
            }
            note.scheduled = true;
        }
        let timer = executor.clone();
        executor
            .spawn(async move {
                timer.timer(NOTE_DEBOUNCE).await;
                NOTES.settled(space);
                NOTES.write(space);
                // A change that came while the note was written is written next.
                if NOTES.dirty(space) {
                    NOTES.schedule(space, timer);
                }
            })
            .detach();
    }

    /// The debounce timer is done: the note may be written.
    fn settled(&self, space: u64) {
        let mut pending = self.lock();
        if let Some(note) = pending.get_mut(&space) {
            note.scheduled = false;
        }
    }

    /// The file does not have the last change yet.
    fn dirty(&self, space: u64) -> bool {
        self.lock().get(&space).is_some_and(|note| note.dirty)
    }

    /// Write the note with the body it holds now.
    fn write(&self, space: u64) {
        let (target, body) = {
            let mut pending = self.lock();
            let Some(note) = pending.get_mut(&space) else {
                return;
            };
            if !note.dirty {
                return;
            }
            // The file is brought up to date with what the editor holds.
            note.dirty = false;
            (note.target.clone(), note.body.clone())
        };
        let text = compose_space_text(&target.frontmatter, &target.name, &body);
        let service = crate::file_service::shared();
        let result = if service.is_remote(&target.path) {
            service
                .save_remote(&target.path, text.as_bytes(), false)
                .map_err(|error| match error {
                    crate::file_service::RemoteSaveError::Conflict => {
                        "the note changed on the remote host".to_owned()
                    }
                    crate::file_service::RemoteSaveError::Failed(error) => error,
                })
                .map_err(std::io::Error::other)
        } else {
            write_note(&target.path, &text)
        };
        if let Err(error) = result {
            tracing::error!(%error, "document: could not save {}", target.path.display());
            // The file still has the old copy: the change is written again.
            let mut pending = self.lock();
            if let Some(note) = pending.get_mut(&space) {
                note.dirty = true;
            }
        }
    }

    /// Write the notes that are waiting, now.
    ///
    /// The window is going away: the last edit has to reach the disk.
    fn flush(&self) {
        let spaces: Vec<u64> = self.lock().keys().copied().collect();
        for space in spaces {
            self.write(space);
        }
    }

    /// The note was written under a new name: the file has it, and the write that was
    /// waiting follows the name.
    fn committed(&self, space: u64, path: PathBuf, name: String) {
        let mut pending = self.lock();
        if let Some(note) = pending.get_mut(&space) {
            note.target.path = path;
            note.target.name = name;
            // The file holds the note now: the body that was waiting is the one the
            // title was committed with.
            note.dirty = false;
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<u64, PendingNote>> {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Write the note to its file, so that a half-written one never replaces the last good copy.
fn write_note(path: &Path, text: &str) -> io::Result<()> {
    if path.parent().is_none() {
        return Err(io::Error::other("the note path has no directory"));
    }
    write_atomic(path, text.as_bytes(), &AtomicOptions::new().sync_all())
}
