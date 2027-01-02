//! What a space is, the tabs it holds, and the identity a window and the session file use to
//! name it.

use super::*;

/// What a space is.
#[derive(Clone)]
pub(in crate::workspace) enum SpaceKind {
    /// A Markdown note in the project. `root` is where its terminals start, so a path space
    /// upgraded with a document keeps its directory.
    Topical { space: Space, root: PathBuf },
    /// A terminal workspace rooted at a directory. Never has a document.
    Path {
        name: String,
        root: PathBuf,
        /// The swatch is seeded from the root; a path space that follows its shell's
        /// cwd follows the directory's color too.
        swatch: u32,
    },
}

/// The SSH connection a space is open on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::workspace) struct RemoteLink {
    /// The remote's stable catalog identity.
    pub(in crate::workspace) id: RemoteId,
    /// The SSH destination / display alias.
    pub(in crate::workspace) host: String,
    /// The last remote working directory reported by OSC 7, untrusted display text.
    pub(in crate::workspace) cwd: Option<String>,
}

/// One space and its tabs, created when the space is first opened.
pub(in crate::workspace) struct SpaceEntry {
    /// The space's identity for the life of the app: an editor follows its note through
    /// renames, moves and the spaces other windows add.
    pub(in crate::workspace) id: u64,
    pub(in crate::workspace) kind: SpaceKind,
    /// Set when this space's terminals run on an SSH host. The row lives under Remotes.
    pub(in crate::workspace) remote: Option<RemoteLink>,
    pub(in crate::workspace) tabs: Vec<Tab>,
    /// The subnotes a master note space owns; never sidebar rows of their own.
    pub(in crate::workspace) subnotes: Vec<Space>,
    /// The quickshells of the space: a shell per block that asks for one.
    pub(in crate::workspace) quickshells: quickshell::Quickshells,
    /// The outcome of the last command that finished while the user was elsewhere.
    pub(in crate::workspace) status: Option<CommandStatus>,
    /// The sidebar detail beside the dot: exit code and duration.
    pub(in crate::workspace) status_detail: Option<SharedString>,
}

impl SpaceEntry {
    pub(in crate::workspace) fn note(space: Space, root: PathBuf) -> Self {
        Self {
            id: next_space_id(),
            kind: SpaceKind::Topical { space, root },
            remote: None,
            tabs: Vec::new(),
            subnotes: Vec::new(),
            quickshells: quickshell::Quickshells::default(),
            status: None,
            status_detail: None,
        }
    }

    pub(in crate::workspace) fn path(root: PathBuf, name: String) -> Self {
        let swatch = theme::swatch(&root.display().to_string());
        Self {
            id: next_space_id(),
            kind: SpaceKind::Path { name, root, swatch },
            remote: None,
            tabs: Vec::new(),
            subnotes: Vec::new(),
            quickshells: quickshell::Quickshells::default(),
            status: None,
            status_detail: None,
        }
    }

    /// A terminal-only space whose tabs run on `host`.
    ///
    /// The local root is inert: it keeps the document/asset code total, but a remote path
    /// space never opens a local terminal or persists a local path.
    #[cfg(test)]
    pub(in crate::workspace) fn remote_path(root: PathBuf, host: String) -> Self {
        let id = RemoteId::ssh_config(&host);
        let label = host.clone();
        Self::remote_path_with_id(root, id, host, &label)
    }

    /// A terminal-only space on a catalog remote, keyed by its stable id.
    pub(in crate::workspace) fn remote_path_with_id(
        root: PathBuf,
        id: RemoteId,
        host: String,
        label: &str,
    ) -> Self {
        let name = remote_path_name(label, None);
        let swatch = theme::swatch(label);
        Self {
            id: next_space_id(),
            kind: SpaceKind::Path { name, root, swatch },
            remote: Some(RemoteLink {
                id,
                host,
                cwd: None,
            }),
            tabs: Vec::new(),
            subnotes: Vec::new(),
            quickshells: quickshell::Quickshells::default(),
            status: None,
            status_detail: None,
        }
    }

    pub(in crate::workspace) fn remote_id(&self) -> Option<&RemoteId> {
        self.remote.as_ref().map(|remote| &remote.id)
    }

    pub(in crate::workspace) fn remote_host(&self) -> Option<&str> {
        self.remote.as_ref().map(|remote| remote.host.as_str())
    }

    pub(in crate::workspace) fn remote_cwd(&self) -> Option<&str> {
        self.remote.as_ref()?.cwd.as_deref()
    }

    pub(in crate::workspace) fn is_remote(&self) -> bool {
        self.remote.is_some()
    }

    pub(in crate::workspace) fn is_topical(&self) -> bool {
        matches!(self.kind, SpaceKind::Topical { .. })
    }

    /// A local path space: rooted at a directory and not a note or a remote.
    pub(in crate::workspace) fn is_local_path(&self) -> bool {
        matches!(self.kind, SpaceKind::Path { .. }) && !self.is_remote()
    }

    /// Give a path space a new sidebar name. Notes and remotes keep their own names.
    pub(in crate::workspace) fn rename_path(&mut self, name: String) -> bool {
        if self.is_remote() {
            return false;
        }
        match &mut self.kind {
            SpaceKind::Path { name: current, .. } => {
                *current = name;
                true
            }
            SpaceKind::Topical { .. } => false,
        }
    }

    pub(in crate::workspace) fn topical(&self) -> Option<&Space> {
        match &self.kind {
            SpaceKind::Topical { space, .. } => Some(space),
            SpaceKind::Path { .. } => None,
        }
    }

    pub(in crate::workspace) fn topical_mut(&mut self) -> Option<&mut Space> {
        match &mut self.kind {
            SpaceKind::Topical { space, .. } => Some(space),
            SpaceKind::Path { .. } => None,
        }
    }

    /// The subnote with `slug`, when this space owns one.
    pub(in crate::workspace) fn subnote(&self, slug: &str) -> Option<&Space> {
        self.subnotes.iter().find(|note| note.slug == slug)
    }

    /// The subnote at `path`, when this space owns one.
    pub(in crate::workspace) fn subnote_at(&self, path: &Path) -> Option<&Space> {
        self.subnotes.iter().find(|note| note.path == path)
    }

    /// Attach a note to this space, keeping its terminal root and tabs.
    pub(in crate::workspace) fn set_note(&mut self, space: Space) {
        self.kind = SpaceKind::Topical {
            space,
            root: self.root().to_path_buf(),
        };
    }

    /// Record the remote cwd and, for a path space, rename the row `host: dir`.
    pub(in crate::workspace) fn set_remote_cwd(&mut self, cwd: &str) -> bool {
        let Some(remote) = self.remote.as_mut() else {
            return false;
        };
        if remote.cwd.as_deref() == Some(cwd) {
            return false;
        }
        remote.cwd = Some(cwd.to_owned());
        let name = remote_path_name(&remote.host, Some(cwd));
        if let SpaceKind::Path { name: current, .. } = &mut self.kind
            && *current != name
        {
            *current = name;
        }
        true
    }

    pub(in crate::workspace) fn root(&self) -> &Path {
        match &self.kind {
            SpaceKind::Topical { root, .. } | SpaceKind::Path { root, .. } => root,
        }
    }

    pub(in crate::workspace) fn name(&self) -> &str {
        match &self.kind {
            SpaceKind::Topical { space, .. } => &space.name,
            SpaceKind::Path { name, .. } => name,
        }
    }

    pub(in crate::workspace) fn swatch(&self) -> u32 {
        match &self.kind {
            SpaceKind::Topical { space, .. } => theme::swatch(&space.slug),
            // A local path space's color is a pure function of its current
            // root: recoloring when the shell moves needs no stored update.
            SpaceKind::Path { root, .. } if !self.is_remote() => {
                theme::swatch(&root.display().to_string())
            }
            SpaceKind::Path { swatch, .. } => *swatch,
        }
    }

    pub(in crate::workspace) fn active_terminal(
        &self,
        active: usize,
    ) -> Option<Entity<TerminalView>> {
        self.tabs.get(active)?.terminals().into_iter().next()
    }

    pub(in crate::workspace) fn terminal_tab(&self, skip: Option<usize>) -> Option<usize> {
        self.tabs
            .iter()
            .enumerate()
            .find(|(index, tab)| !tab.is_document() && !tab.is_plugin() && Some(*index) != skip)
            .map(|(index, _)| index)
    }
}

/// The next space's id. Ids are process-wide, so the shared list never reuses one.
pub(in crate::workspace) fn next_space_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// What a space is, apart from where it sits in the shared list.
///
/// A window keeps the space it shows by this key, so a window's selection survives the
/// spaces another window inserts, removes or moves. The session file names a space by
/// this key as well, so a space survives a restart: one identity names a space
/// everywhere.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub(in crate::workspace) enum SpaceId {
    /// A note in the project.
    Note {
        /// The ULID the project metadata gives the note, when it is known: it names the
        /// note across a rename that moves the file. Only the session file needs it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// The note's slug: the stem of its file.
        slug: String,
    },
    /// A terminal workspace rooted at a directory.
    Path {
        /// The space's root directory.
        root: PathBuf,
    },
    /// A space whose terminals run on an SSH host.
    Remote {
        /// The `~/.ssh/config` alias of the host the space runs on.
        host: String,
    },
}

impl SpaceId {
    /// The identity of a space, as the window's own list of spaces sees it.
    ///
    /// The ULID of a note is left out: only the project metadata carries it, and only
    /// the session file must name a note by it.
    pub(in crate::workspace) fn of(entry: &SpaceEntry) -> Self {
        if let Some(host) = entry.remote_host() {
            return Self::Remote {
                host: host.to_owned(),
            };
        }
        match &entry.kind {
            SpaceKind::Topical { space, .. } => Self::Note {
                id: None,
                slug: space.slug.clone(),
            },
            SpaceKind::Path { root, .. } => Self::Path { root: root.clone() },
        }
    }

    /// Whether two ids name the same sort of space: a note that was renamed in place is
    /// still the note the window was showing.
    pub(in crate::workspace) fn same_kind(&self, other: &Self) -> bool {
        matches!(
            (self, other),
            (Self::Note { .. }, Self::Note { .. })
                | (Self::Path { .. }, Self::Path { .. })
                | (Self::Remote { .. }, Self::Remote { .. })
        )
    }
}
