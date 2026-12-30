//! The spaces a window shows, and the tabs in them.
//!
//! The set is an entity of its own because it is shared: in terminal mode it belongs to the
//! app, and in project mode every window showing the same project holds the same set. Two
//! windows in one project share the tabs and the terminals in them; the space and tab each
//! window shows are its own.

use std::collections::HashMap;

use gpui_kit::{App, Global};

use super::*;

/// The spaces of a window, and the tabs they hold.
pub(super) struct SpaceSet {
    spaces: Vec<SpaceEntry>,
}

impl SpaceSet {
    pub(super) fn new() -> Self {
        Self { spaces: Vec::new() }
    }

    /// A set holding `spaces`, in the order they are shown.
    pub(super) fn with_spaces(spaces: Vec<SpaceEntry>) -> Self {
        Self { spaces }
    }

    pub(super) fn len(&self) -> usize {
        self.spaces.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.spaces.is_empty()
    }

    /// The space at `index`, when it is still there.
    ///
    /// The set is shared: another window can close a space between the read that
    /// produced the index and the write that uses it, so the space may be gone.
    pub(super) fn get(&self, index: usize) -> Option<&SpaceEntry> {
        self.spaces.get(index)
    }

    /// The space at `index`, when it is still there.
    ///
    /// The set is shared: another window can close a space between the read that
    /// produced the index and the write that uses it, so the space may be gone.
    pub(super) fn get_mut(&mut self, index: usize) -> Option<&mut SpaceEntry> {
        self.spaces.get_mut(index)
    }

    pub(super) fn iter(&self) -> std::slice::Iter<'_, SpaceEntry> {
        self.spaces.iter()
    }

    pub(super) fn iter_mut(&mut self) -> std::slice::IterMut<'_, SpaceEntry> {
        self.spaces.iter_mut()
    }

    /// The spaces, as a mutable slice.
    pub(super) fn as_mut_slice(&mut self) -> &mut [SpaceEntry] {
        &mut self.spaces
    }

    /// Put `entry` at `index`, making room for it.
    pub(super) fn insert(&mut self, index: usize, entry: SpaceEntry) {
        self.spaces.insert(index, entry);
    }

    pub(super) fn push(&mut self, entry: SpaceEntry) {
        self.spaces.push(entry);
    }

    pub(super) fn remove(&mut self, index: usize) -> SpaceEntry {
        self.spaces.remove(index)
    }

    /// The index of the first space `matches` accepts.
    pub(super) fn position(&self, matches: impl FnMut(&SpaceEntry) -> bool) -> Option<usize> {
        self.spaces.iter().position(matches)
    }

    /// The terminals the set holds, by space.
    pub(super) fn terminals(&self) -> Vec<Entity<TerminalView>> {
        self.spaces
            .iter()
            .flat_map(|entry| entry.tabs.iter())
            .flat_map(|tab| tab.terminals())
            .collect()
    }
}

/// The app's terminal-mode spaces.
///
/// Terminal mode has no project to own the spaces, so they belong to the app: every
/// window of the app shows the same ones, with the same terminals in them.
pub(super) struct TerminalSpaces(Entity<SpaceSet>);

impl Global for TerminalSpaces {}

impl TerminalSpaces {
    /// The app's terminal-mode spaces, made when the first window asks for them.
    pub(super) fn get(cx: &mut App) -> Entity<SpaceSet> {
        Self::ensure(cx).0
    }

    /// The app's terminal-mode spaces, when a window has already made them.
    ///
    /// A project window reads them to show the terminal-mode path spaces that sit in
    /// the project's directory without creating the app's set itself: the first
    /// terminal window still owns the terminal session restore.
    pub(super) fn peek(cx: &App) -> Option<Entity<SpaceSet>> {
        cx.try_global::<TerminalSpaces>()
            .map(|spaces| spaces.0.clone())
    }

    /// The app's terminal-mode spaces, and whether this call made them.
    ///
    /// A window the caller opens first restores the session; a window that finds the set
    /// already there finds the tabs it holds.
    pub(super) fn ensure(cx: &mut App) -> (Entity<SpaceSet>, bool) {
        if let Some(spaces) = cx.try_global::<TerminalSpaces>() {
            return (spaces.0.clone(), false);
        }
        let spaces = cx.new(|_| SpaceSet::new());
        cx.set_global(TerminalSpaces(spaces.clone()));
        (spaces, true)
    }
}

/// The sets the windows of one project share, by the project's data directory.
///
/// Two windows showing the same project show the same tabs and the same terminals: a tab
/// added, closed, split or renamed in one window is there in the other. The registry keeps
/// every opened project's set alive until the process exits, so switching projects does not
/// kill the terminals the window left behind; their shells stay live and keep their
/// scrollback and command history.
pub(super) struct ProjectSpaces(HashMap<PathBuf, Entity<SpaceSet>>);

impl Global for ProjectSpaces {}

impl ProjectSpaces {
    /// The shared set for `key`, made from `spaces` when the project is first opened.
    ///
    /// The second value says whether this call made the set: only the first window of a
    /// project restores the project's session, since every later window already shows the
    /// tabs it restored.
    pub(super) fn get(
        key: PathBuf,
        spaces: impl FnOnce() -> Vec<SpaceEntry>,
        cx: &mut App,
    ) -> (Entity<SpaceSet>, bool) {
        if let Some(shared) = cx
            .try_global::<ProjectSpaces>()
            .and_then(|sets| sets.0.get(&key))
            .cloned()
        {
            return (shared, false);
        }
        let shared = cx.new(|_| SpaceSet::with_spaces(spaces()));
        if cx.try_global::<ProjectSpaces>().is_none() {
            cx.set_global(ProjectSpaces(HashMap::new()));
        }
        cx.global_mut::<ProjectSpaces>()
            .0
            .insert(key, shared.clone());
        (shared, true)
    }

    /// Drop a deleted project's live set so reopening it does not resurrect the old
    /// spaces and terminals.
    pub(super) fn forget(key: &Path, cx: &mut App) {
        if cx.try_global::<ProjectSpaces>().is_some() {
            cx.global_mut::<ProjectSpaces>()
                .0
                .retain(|existing, _| !super::spaces::same_path(existing, key));
        }
    }

    /// Every live project's spaces, for control requests and session lookup.
    pub(super) fn all(cx: &App) -> Vec<Entity<SpaceSet>> {
        cx.try_global::<ProjectSpaces>()
            .map(|sets| sets.0.values().cloned().collect())
            .unwrap_or_default()
    }
}
