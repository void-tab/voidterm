//! Git working-tree state: branch labels and `git status` parsing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::FileChange;

/// What the git repository containing a root has to say about it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitInfo {
    /// The checked-out branch, when the root is inside a repository.
    pub branch: Option<String>,
    /// Working-tree state by absolute path.
    pub changes: HashMap<PathBuf, FileChange>,
}

/// The checked-out branch of the repository rooted at `root`, when there is one.
///
/// This reads `.git/HEAD`, so it belongs off the UI thread.
pub fn read_branch(root: &Path) -> Option<String> {
    let head = std::fs::read_to_string(root.join(".git/HEAD")).ok()?;
    let head = head.trim();
    let name = head.strip_prefix("ref: refs/heads/").unwrap_or(head);
    (!name.is_empty() && name.len() < 120).then(|| name.to_owned())
}

/// The branch labels of the repositories at `roots`.
///
/// This reads the disk, so it belongs off the UI thread.
pub fn read_branches(roots: &[PathBuf]) -> HashMap<PathBuf, Option<String>> {
    roots
        .iter()
        .map(|root| (root.clone(), read_branch(root)))
        .collect()
}

/// The git working-tree state of every file under `root`, keyed by absolute path.
///
/// The repository that contains `root` is asked once; files outside the repository are
/// simply absent from the map. This runs git, so it belongs off the UI thread.
pub fn read_git_changes(root: &Path) -> HashMap<PathBuf, FileChange> {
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

/// The branch label and working-tree state of the repository containing `root`.
///
/// The caller chooses the root; the repository is found by walking up to `.git`.
pub fn read_git_info(root: &Path) -> GitInfo {
    let branch = repository_root(root).and_then(|repo| read_branch(&repo));
    let changes = read_git_changes(root);
    GitInfo { branch, changes }
}

/// The repository root containing `root`, when there is one.
pub fn repository_root(root: &Path) -> Option<PathBuf> {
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
pub fn parse_status(repo: &Path, bytes: &[u8]) -> HashMap<PathBuf, FileChange> {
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
            changes.entry(old).or_insert(FileChange::Deleted);
        }
    }
    changes
}

/// One porcelain XY pair as the tree's state.
fn change_of(x: u8, y: u8) -> Option<FileChange> {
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
    fn parses_every_status_pair_and_a_rename_source() {
        let status = b" M src/lib.rs\0?? new.txt\0R  src/new.rs\0src/old.rs\0";
        let changes = parse_status(Path::new("/project"), status);
        assert_eq!(
            changes.get(Path::new("/project/src/lib.rs")),
            Some(&FileChange::Modified)
        );
        assert_eq!(
            changes.get(Path::new("/project/new.txt")),
            Some(&FileChange::Untracked)
        );
        assert_eq!(
            changes.get(Path::new("/project/src/new.rs")),
            Some(&FileChange::Renamed)
        );
        assert_eq!(
            changes.get(Path::new("/project/src/old.rs")),
            Some(&FileChange::Deleted)
        );
    }

    #[test]
    fn conflict_and_added_states_are_distinguished() {
        let status = b"DD both.txt\0A  staged.txt\0UU clash.txt\0";
        let changes = parse_status(Path::new("/project"), status);
        assert_eq!(
            changes.get(Path::new("/project/both.txt")),
            Some(&FileChange::Conflict)
        );
        assert_eq!(
            changes.get(Path::new("/project/clash.txt")),
            Some(&FileChange::Conflict)
        );
        assert_eq!(
            changes.get(Path::new("/project/staged.txt")),
            Some(&FileChange::Added)
        );
    }
}
