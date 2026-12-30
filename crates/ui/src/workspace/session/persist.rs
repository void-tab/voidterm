//! Session persistence: where the file lives, debounced saving, and the quit flush.

use std::path::PathBuf;
use std::time::Duration;

use super::*;

/// The session file inside a project's `.voidterm/`.
const SESSION_FILE: &str = "session.toml";

impl Workspace {
    /// Where this window's session lives.
    ///
    /// A project's session sits beside its metadata. Terminal mode has no project to own a
    /// file, so the session goes under the app's data directory, in a file named after the
    /// canonical working directory: two directories never share a session.
    pub(in crate::workspace) fn session_path(&self) -> Option<PathBuf> {
        match &self.project {
            Some(project) => Some(project.data_dir.join(".voidterm").join(SESSION_FILE)),
            None => Some(Self::session_dir().join(format!(
                "{:016x}.toml",
                stable_hash(session_root(&self.work_dir).as_bytes())
            ))),
        }
    }

    /// Where a window without a project keeps its session.
    fn session_dir() -> PathBuf {
        // A test must not read the developer's sessions: a stale one would restore a window
        // shape the test never asked for.
        #[cfg(test)]
        {
            std::env::temp_dir().join(format!("voidterm-test-sessions-{}", std::process::id()))
        }
        #[cfg(not(test))]
        {
            data_dir().join("sessions")
        }
    }

    /// Start watching the window for changes worth saving, and flush on quit.
    pub(in crate::workspace) fn observe_session(&mut self, cx: &mut Context<Self>) {
        let notify = cx.observe_self(|workspace, cx| workspace.session_mark_dirty(cx));
        self.session._notify = Some(notify);
        // A test's window closes when the test ends: writing that window's session would
        // litter the user's data directory with files for directories that no longer exist.
        if cfg!(test) {
            return;
        }
        let quit = cx.on_app_quit(|workspace, cx| {
            workspace.flush_session_now(cx);
            crate::settings::Settings::flush_writes();
            std::future::ready(())
        });
        self.session._quit = Some(quit);
    }

    /// A change the session does not have yet: save it once the window has been quiet for a
    /// moment. Nothing is scheduled while a restore is in flight.
    pub(in crate::workspace) fn session_mark_dirty(&mut self, cx: &mut Context<Self>) {
        // A test opens a window over a temporary directory: writing that window's session
        // would litter the user's data directory with files for directories that no longer
        // exist.
        if cfg!(test) {
            return;
        }
        if self.session.restoring || self.session.path.is_none() {
            return;
        }
        self.session.dirty = true;
        if self.session.scheduled {
            return;
        }
        self.session.scheduled = true;
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(SESSION_DEBOUNCE).await;
            let _ = weak.update(cx, |workspace, cx| workspace.session_settle(cx));
        })
        .detach();
    }

    /// The debounce timer fired: write what changed since the last time.
    fn session_settle(&mut self, cx: &mut Context<Self>) {
        self.session.scheduled = false;
        if self.session.dirty {
            self.session_save(cx);
        }
    }

    /// Write the session now, whatever the timer was going to do.
    pub(in crate::workspace) fn flush_session(&mut self, cx: &mut Context<Self>) {
        self.session.dirty = false;
        self.session_save(cx);
    }

    /// Write the session and wait for it to reach the disk, for the app's quit path.
    pub(in crate::workspace) fn flush_session_now(&mut self, cx: &mut Context<Self>) {
        self.session.dirty = false;
        self.session_save(cx);
        if cx.background_executor().is_test() {
            return;
        }
        let (done, wait) = crossbeam_channel::bounded(1);
        if session_writer().send(SessionWrite::Flush(done)).is_ok()
            && wait.recv_timeout(Duration::from_secs(2)).is_err()
        {
            tracing::warn!("session: the session writer did not finish before quit");
        }
    }

    /// Point this window's session at the project (or terminal-mode directory) it now
    /// shows, and restore the saved shape when `restore` is true.
    ///
    /// A window that owns no session — one a tab was dragged into — leaves it unbound.
    /// Returning to a project whose session is already live passes `restore = false`: the
    /// live tabs and terminals are the history, so the session file must not spawn them
    /// again.
    pub(in crate::workspace) fn bind_session(
        &mut self,
        restore: bool,
        follow_up: RestoreFollowUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SessionRestore {
        let Some(path) = self.session_path() else {
            return SessionRestore::NoSession;
        };
        self.session.path = Some(path.clone());
        self.session.dirty = false;
        self.session.restoring = false;
        // A restore from the previous project is stale as soon as the session is rebound.
        self.session.restore_token = self.session.restore_token.wrapping_add(1);
        self.session.last_written = read_text_or_none(&path);
        let restored = if restore {
            self.restore_session_with(follow_up, window, cx)
        } else {
            SessionRestore::NoSession
        };
        if self.session._notify.is_none() {
            self.observe_session(cx);
        }
        restored
    }

    /// Build the session and write it, unless it is what is already on disk.
    fn session_save(&mut self, cx: &mut Context<Self>) {
        if self.session.restoring {
            return;
        }
        let Some(path) = self.session.path.clone() else {
            return;
        };
        let text = match toml::to_string(&self.session_snapshot(cx)) {
            Ok(text) => text,
            Err(error) => {
                tracing::error!(%error, path = %path.display(), "session: could not serialize");
                return;
            }
        };
        if self.session.last_written.as_deref() == Some(text.as_str()) {
            return;
        }
        // Tests run on one deterministic thread and read the file right after a flush.
        if cx.background_executor().is_test() {
            match write_session(&path, &text) {
                Ok(()) => self.session.last_written = Some(text),
                Err(error) => {
                    tracing::error!(%error, path = %path.display(), "session: could not write the session file");
                }
            }
            return;
        }
        match session_writer().send(SessionWrite::Save {
            path: path.clone(),
            text: text.clone(),
        }) {
            Ok(()) => self.session.last_written = Some(text),
            Err(_) => match write_session(&path, &text) {
                Ok(()) => self.session.last_written = Some(text),
                Err(error) => {
                    tracing::error!(%error, path = %path.display(), "session: could not write the session file");
                }
            },
        }
    }
}
