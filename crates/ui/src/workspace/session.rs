//! The session: what the window looked like when it was last closed.
//!
//! A session is written beside the project (`.voidterm/session.toml`) or, in terminal mode,
//! under the app's data directory in a file named after the working directory. It records
//! the active space, every space's tabs and each tab's split tree, and which pane held the
//! keyboard. Terminals come back as fresh shells in the directory they were in, carrying the
//! title the user gave them; nothing about a running process survives a restart.
//!
//! Saving is debounced: every change marks the session dirty and one timer writes it at most
//! [`SESSION_DEBOUNCE`] later. A file that is absent, unreadable, malformed, or written by a
//! newer version is ignored with a warning; the window opens as it would on a first run.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use crossbeam_channel::Sender;
use serde::{Deserialize, Serialize};

use super::*;

mod format;
mod persist;
mod restore;
mod snapshot;

pub(super) use self::format::{
    SESSION_VERSION, SessionFile, SessionNode, SessionSpace, SessionTab, write_session,
};

/// How long a change waits before the session is written.
const SESSION_DEBOUNCE: Duration = Duration::from_millis(500);

/// The direction a split divides along.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum SessionAxis {
    Horizontal,
    Vertical,
}

impl From<Axis> for SessionAxis {
    fn from(axis: Axis) -> Self {
        match axis {
            Axis::Horizontal => Self::Horizontal,
            Axis::Vertical => Self::Vertical,
        }
    }
}

impl From<SessionAxis> for Axis {
    fn from(axis: SessionAxis) -> Self {
        match axis {
            SessionAxis::Horizontal => Self::Horizontal,
            SessionAxis::Vertical => Self::Vertical,
        }
    }
}

/// What the window keeps about its session between changes.
#[derive(Default)]
pub(super) struct SessionState {
    /// Where the session is written; `None` while a project is being opened.
    pub(super) path: Option<PathBuf>,
    /// A change happened that the file does not have yet.
    dirty: bool,
    /// The debounce timer is running.
    scheduled: bool,
    /// A restore is in flight: nothing is written until it is over.
    pub(super) restoring: bool,
    /// The text last written or read, so an unchanged session is not rewritten.
    last_written: Option<String>,
    /// Which restore is current: a restore that lands after another bind is dropped.
    restore_token: u64,
    _notify: Option<Subscription>,
    _quit: Option<Subscription>,
}

/// What the caller wants done once an asynchronous restore has put the tabs in place.
#[derive(Clone, Debug)]
pub(super) enum RestoreFollowUp {
    /// Only apply the tabs; the caller handles activation.
    #[cfg(test)]
    ApplyOnly,
    /// A project switch: activate the saved space, or open the note when none was active.
    OpenProject,
    /// The window is opening a project: activate the saved space, or open the note,
    /// then apply the project's startup profile.
    ProjectWindow {
        startup: crate::project::StartupConfig,
    },
    /// Terminal mode: keep the launch directory's space and show the saved active one.
    Terminal,
}

/// Whether a session restore was found and scheduled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SessionRestore {
    /// No usable session file; the caller opens the window as a first run.
    NoSession,
    /// The saved shape is being rebuilt off the UI thread; completion activates it.
    Started,
}

/// One write for the background session writer.
enum SessionWrite {
    Save { path: PathBuf, text: String },
    Flush(Sender<()>),
}

/// The writer thread: session files are written and synced in the order they were asked
/// for, so the UI thread never waits on the filesystem.
static SESSION_WRITER: LazyLock<Sender<SessionWrite>> = LazyLock::new(|| {
    let (sender, receiver) = crossbeam_channel::unbounded::<SessionWrite>();
    if let Err(error) = std::thread::Builder::new()
        .name("session-writer".into())
        .spawn(move || {
            for write in receiver {
                match write {
                    SessionWrite::Save { path, text } => {
                        if let Err(error) = write_session(&path, &text) {
                            tracing::error!(%error, path = %path.display(), "session: could not write the session file");
                        }
                    }
                    SessionWrite::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        })
    {
        tracing::error!(%error, "session: could not start the session writer");
    }
    sender
});

fn session_writer() -> &'static Sender<SessionWrite> {
    &SESSION_WRITER
}

/// FNV-1a over `bytes`: the same input names the same file on every run and every platform.
fn stable_hash(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The pane type a host-side pane id names: `<plugin>.<pane_type>.<n>`.
fn pane_type_of(plugin: &PluginId, pane: &str) -> Option<String> {
    let rest = pane.strip_prefix(&format!("{plugin}."))?;
    let (pane_type, _) = rest.rsplit_once('.')?;
    (!pane_type.is_empty()).then(|| pane_type.to_owned())
}

/// The directory a session is keyed by: the canonical path, or the path as given.
fn session_root(work_dir: &Path) -> String {
    work_dir
        .canonicalize()
        .unwrap_or_else(|_| work_dir.to_path_buf())
        .display()
        .to_string()
}

/// The file's text, for the "already written" comparison; `None` when it cannot be read.
fn read_text_or_none(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_id_names_its_plugin_and_type() {
        let plugin = PluginId::new("clock").expect("plugin id");
        assert_eq!(
            pane_type_of(&plugin, "clock.timeline.3").as_deref(),
            Some("timeline")
        );
        // A plugin id may hold dots: the prefix is the whole id, the type is what is left.
        let dotted = PluginId::new("my.plugin").expect("plugin id");
        assert_eq!(
            pane_type_of(&dotted, "my.plugin.timeline.1").as_deref(),
            Some("timeline")
        );
        assert_eq!(pane_type_of(&plugin, "other.timeline.1"), None);
        assert_eq!(pane_type_of(&plugin, "clock.timeline"), None);
    }

    #[test]
    fn the_hash_is_stable_and_differs_per_directory() {
        assert_eq!(stable_hash(b"/tmp/one"), stable_hash(b"/tmp/one"));
        assert_ne!(stable_hash(b"/tmp/one"), stable_hash(b"/tmp/two"));
    }

    #[test]
    fn queued_session_writes_reach_the_disk_in_order() {
        let path = std::env::temp_dir().join(format!(
            "voidterm-session-writer-{}.toml",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        session_writer()
            .send(SessionWrite::Save {
                path: path.clone(),
                text: "first".to_owned(),
            })
            .expect("queue first");
        session_writer()
            .send(SessionWrite::Save {
                path: path.clone(),
                text: "second".to_owned(),
            })
            .expect("queue second");
        let (done, wait) = crossbeam_channel::bounded(1);
        session_writer()
            .send(SessionWrite::Flush(done))
            .expect("flush");
        wait.recv_timeout(Duration::from_secs(2)).expect("write");
        assert_eq!(fs::read_to_string(&path).expect("session file"), "second");
        let _ = fs::remove_file(&path);
    }
}
