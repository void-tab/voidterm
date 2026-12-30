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

/// The checked-out branch of the repository rooted at `root`, when there is one.
///
/// This reads `.git/HEAD`, so it belongs off the UI thread.
fn read_branch(root: &Path) -> Option<String> {
    let head = std::fs::read_to_string(root.join(".git/HEAD")).ok()?;
    let head = head.trim();
    let name = head.strip_prefix("ref: refs/heads/").unwrap_or(head);
    (!name.is_empty() && name.len() < 120).then(|| name.to_owned())
}

/// The branch labels of the repositories at `roots`.
///
/// This reads the disk, so it belongs off the UI thread.
pub(super) fn read_branches(roots: &[PathBuf]) -> HashMap<PathBuf, Option<String>> {
    roots
        .iter()
        .map(|root| (root.clone(), read_branch(root)))
        .collect()
}

/// The git working-tree state of every file under `root`, keyed by absolute path.
///
/// The repository that contains `root` is asked once; files outside the repository are
/// simply absent from the map. This runs git, so it belongs off the UI thread.
pub(super) fn read_git_changes(root: &Path) -> HashMap<PathBuf, sidebar::FileChange> {
    let Some(repo) = repository_root(root) else {
        return HashMap::new();
    };
    let output = std::process::Command::new("git")
        .args([
            "--no-optional-locks",
            "-C",
            &repo.to_string_lossy(),
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
        ])
        .output();
    let Ok(output) = output else {
        return HashMap::new();
    };
    if !output.status.success() {
        return HashMap::new();
    }
    parse_status(&repo, &output.stdout)
}

/// The repository root containing `root`, when there is one.
fn repository_root(root: &Path) -> Option<PathBuf> {
    let start = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    let mut current = start.as_path();
    loop {
        if current.join(".git").exists() {
            return Some(current.to_path_buf());
        }
        current = current.parent()?;
    }
}

/// Read `git status --porcelain=v1 -z` into path → state.
fn parse_status(repo: &Path, bytes: &[u8]) -> HashMap<PathBuf, sidebar::FileChange> {
    let mut changes = HashMap::new();
    let mut parts = bytes.split(|byte| *byte == 0).peekable();
    while let Some(entry) = parts.next() {
        if entry.len() < 4 {
            continue;
        }
        let x = entry[0];
        let y = entry[1];
        let path = PathBuf::from(String::from_utf8_lossy(&entry[3..]).into_owned());
        let absolute = repo.join(&path);
        let state = change_of(x, y);
        if let Some(state) = state {
            changes.insert(absolute, state);
        }
        // A rename or copy carries the original path as the next NUL-separated token.
        if (matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C'))
            && let Some(old) = parts.next()
        {
            let old = PathBuf::from(String::from_utf8_lossy(old).into_owned());
            let old = repo.join(old);
            changes.entry(old).or_insert(sidebar::FileChange::Deleted);
        }
    }
    changes
}

/// One porcelain XY pair as the tree's state.
fn change_of(x: u8, y: u8) -> Option<sidebar::FileChange> {
    use sidebar::FileChange;
    let pair = [x, y];
    if matches!(
        pair,
        [b'D', b'D']
            | [b'A', b'U']
            | [b'U', b'D']
            | [b'U', b'A']
            | [b'D', b'U']
            | [b'A', b'A']
            | [b'U', b'U']
    ) {
        return Some(FileChange::Conflict);
    }
    if x == b'?' && y == b'?' {
        return Some(FileChange::Untracked);
    }
    if x == b'A' || y == b'A' {
        return Some(FileChange::Added);
    }
    if x == b'D' || y == b'D' {
        return Some(FileChange::Deleted);
    }
    if x == b'R' || y == b'R' || x == b'C' || y == b'C' {
        return Some(FileChange::Renamed);
    }
    if x == b'M' || y == b'M' || x == b'T' || y == b'T' {
        return Some(FileChange::Modified);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_status_marks_files_and_renames() {
        let status =
            b" M src/lib.rs\0?? new.txt\0R  moved.rs\0old.rs\0UU conflict.rs\0A  added.rs\0";
        let changes = parse_status(Path::new("/project"), status);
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
