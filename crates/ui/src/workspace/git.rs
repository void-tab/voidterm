use super::*;

use std::collections::HashSet;

impl Workspace {
    /// The branch label for the repository at `root`, when the watcher found one.
    ///
    /// The label was read off the UI thread: paint reads what the watcher found, so the
    /// window never stops to read `.git/HEAD` while it draws.
    pub(super) fn git_branch(&self, root: &Path) -> Option<String> {
        self.content.branches.get(root).cloned().flatten()
    }

    /// The roots whose branch labels the window's pane headers show.
    ///
    /// A checkout changes `.git/HEAD` without touching a watched file, so the labels are
    /// read again on every tick. The roots are the ones the window shows: the
    /// directories the spaces point at, and the directories the terminals run in.
    pub(super) fn branch_roots(&self, cx: &App) -> Vec<PathBuf> {
        let mut roots: Vec<PathBuf> = Vec::new();
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let terminals: Vec<Entity<TerminalView>> = self.spaces.set.read(cx).terminals();
        for entry in self.spaces.set.read(cx).iter() {
            roots.push(entry.root().to_path_buf());
        }
        for terminal in terminals {
            if let Some(cwd) = terminal.read(cx).cwd() {
                roots.push(PathBuf::from(cwd));
            }
        }
        roots.push(self.work_dir.clone());
        // A repository that is watched twice is read once.
        roots.retain(|root| seen.insert(root.clone()));
        roots
    }
}

pub(super) use workspace_fs::read_branches;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_status_marks_files_and_renames() {
        let status =
            b" M src/lib.rs\0?? new.txt\0R  moved.rs\0old.rs\0UU conflict.rs\0A  added.rs\0";
        let changes = workspace_fs::parse_status(Path::new("/project"), status);
        assert_eq!(
            changes.get(&PathBuf::from("/project/src/lib.rs")),
            Some(&sidebar::FileChange::Modified)
        );
        assert_eq!(
            changes.get(&PathBuf::from("/project/new.txt")),
            Some(&sidebar::FileChange::Untracked)
        );
        assert_eq!(
            changes.get(&PathBuf::from("/project/moved.rs")),
            Some(&sidebar::FileChange::Renamed)
        );
        assert_eq!(
            changes.get(&PathBuf::from("/project/old.rs")),
            Some(&sidebar::FileChange::Deleted)
        );
        assert_eq!(
            changes.get(&PathBuf::from("/project/conflict.rs")),
            Some(&sidebar::FileChange::Conflict)
        );
        assert_eq!(
            changes.get(&PathBuf::from("/project/added.rs")),
            Some(&sidebar::FileChange::Added)
        );
    }
}
