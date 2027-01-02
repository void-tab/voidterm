//! Restoring a window from its session — the spaces, tabs, and splits it last had — and the
//! teardown it runs when it closes.

use crate::workspace::session::{RestoreFollowUp, SessionRestore};

use super::*;

impl Workspace {
    pub(super) fn restore_space_session(
        &mut self,
        role: &Role,
        startup_config: crate::project::StartupConfig,
        work_dir: PathBuf,
        created: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let detached = !matches!(role, Role::Primary);
        let space = match role {
            Role::Primary => 0,
            Role::Detached { space, .. } => *space,
        };
        if self.project.is_none() {
            // Terminal mode: the spaces belong to the app, so the first window restores
            // the app's session. The session holds the app's spaces; the directory the
            // window was started in becomes a space of its own after it.
            let mut restore = SessionRestore::NoSession;
            if !detached && created {
                self.session.path = self.session_path();
                restore = self.restore_session_with(RestoreFollowUp::Terminal, window, cx);
                self.observe_session(cx);
            }
            crate::workspace::startup::mark("session");
            // The launch directory is a space of the app's: one is made when the app has
            // none for it yet.
            if restore == SessionRestore::NoSession {
                let index = self.ensure_path_space(&work_dir, cx);
                self.activate(index, window, cx);
            }
            crate::workspace::startup::mark("terminal");
        } else {
            let mut restore = SessionRestore::NoSession;
            if !detached && created && startup_config.layout.is_none() {
                self.session.path = self.session_path();
                restore = self.restore_session_with(
                    RestoreFollowUp::ProjectWindow {
                        startup: startup_config.clone(),
                    },
                    window,
                    cx,
                );
            }
            if restore == SessionRestore::NoSession && !self.spaces.set.read(cx).is_empty() {
                self.activate(space, window, cx);
                if !detached {
                    // Start on the document, as the reference does; the terminal sits next to it.
                    self.open_document(window, cx);
                }
            }
            crate::workspace::startup::mark("terminal");
            // The session: the tabs, splits and spaces the window had when it was last
            // closed. A session file that is missing, malformed or from another version
            // leaves the window as it is. Only the first window of a project restores
            // it, and only the window the user opened writes it: a window a tab was
            // dragged into shares the tabs the first one restored.
            if !detached && created {
                self.session.path = self.session_path();
                if let Some(layout) = startup_config.layout.as_deref() {
                    self.apply_layout_named(layout, window, cx);
                }
                self.observe_session(cx);
            }
            crate::workspace::startup::mark("session");
            // A project with no notes still has a terminal: instead of the empty page, the
            // window opens on a path space rooted at the project.
            if restore == SessionRestore::NoSession
                && !detached
                && self.spaces.set.read(cx).is_empty()
            {
                self.create_path_space(window, cx);
            }
            if restore == SessionRestore::NoSession
                && !detached
                && created
                && self.overlays.pending_layout.is_none()
            {
                self.apply_project_startup(&startup_config, window, cx);
            }
        }
    }
}

// Remote connections and daemons are process-owned: a window dropping closes nothing
// another window may still be using. The last window's close and explicit app quit run
// `cleanup_ssh_masters`; an abrupt process death leaves daemons to their idle exit.
