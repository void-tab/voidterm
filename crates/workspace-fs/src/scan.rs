//! Reading the tree: walking the directories the user opened, applying gitignore rules,
//! probing files for bytes an editor cannot show, and annotating git working-tree state.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::{
    FileChange,
    files::{FileEntry, is_binary, read_directory},
    git::read_git_changes,
    media::is_media_file,
    stamp::{Stamp, stamp_of},
};

/// How deep the tree goes. A tree deeper than this is a directory nobody is browsing.
const MAX_DEPTH: usize = 12;

/// How many entries a filter walk visits before it stops looking.
const FILTER_VISITED_LIMIT: usize = 20_000;

/// How many rows a filtered tree shows.
const FILTER_ROW_LIMIT: usize = 2_000;

/// One row in the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeRow {
    /// The entry on disk.
    pub path: PathBuf,
    /// The entry's name.
    pub name: String,
    /// How deep the row sits under the root.
    pub depth: usize,
    /// Whether the row is a directory.
    pub is_dir: bool,
    /// Whether the row holds bytes an editor cannot show.
    pub is_binary: bool,
    /// Whether the directory is open.
    pub expanded: bool,
    /// Whether git ignores the entry.
    pub is_ignored: bool,
    /// The working-tree state git reports, rolled up for directories.
    pub change: Option<FileChange>,
}

/// What is known about a file's bytes, and the file's stamp when it was read.
struct BinaryMark {
    /// The file's stamp when it was read: the size and the time it was touched.
    stamp: Stamp,
    /// Whether the file holds bytes that are not text.
    binary: bool,
}

/// One entry found while walking for a filter.
struct RawRow {
    path: PathBuf,
    name: String,
    depth: usize,
    is_dir: bool,
    is_ignored: bool,
}

/// The tree's reader: it walks the directories, probes the files, and reads git state.
///
/// The walk is the heaviest reading a window does, so it happens off the UI thread.
/// What it learns stays with it between walks: a file that did not change is not read
/// again.
#[derive(Default)]
pub struct TreeScanner {
    /// What is known about the tree's files: the bytes they hold.
    binary: HashMap<PathBuf, BinaryMark>,
}

impl TreeScanner {
    /// Read the tree's directories, and what the files hold.
    ///
    /// The rows come back in the order the sidebar draws them. The tree's own
    /// directory is what the tree is made of: when it cannot be read, the caller says
    /// so. A directory deeper in the tree that cannot be read is left out: the rest of
    /// the tree is still worth showing.
    pub fn scan(
        &mut self,
        root: &Path,
        expanded: &HashSet<PathBuf>,
        include_hidden: bool,
        include_ignored: bool,
        filter: &str,
    ) -> std::io::Result<Vec<TreeRow>> {
        let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
        let filter = filter.trim();
        let layers = root_ignore_layers(&root);
        let mut rows = if filter.is_empty() {
            let mut rows = Vec::new();
            let entries = read_directory(&root, include_hidden)?;
            self.rows_of(
                &root,
                entries,
                0,
                expanded,
                include_hidden,
                include_ignored,
                &layers,
                &mut rows,
            );
            rows
        } else {
            self.filtered_rows(&root, filter, include_hidden, include_ignored, &layers)
        };
        self.annotate_git(&root, &mut rows);
        // A file that left the tree is not remembered.
        let files: HashSet<PathBuf> = rows
            .iter()
            .filter(|row| !row.is_dir)
            .map(|row| row.path.clone())
            .collect();
        self.binary.retain(|path, _| files.contains(path));
        Ok(rows)
    }

    /// The rows of a directory's entries, and of the directories that are open under it.
    #[allow(clippy::too_many_arguments)]
    fn rows_of(
        &mut self,
        _dir: &Path,
        entries: Vec<FileEntry>,
        depth: usize,
        expanded: &HashSet<PathBuf>,
        include_hidden: bool,
        include_ignored: bool,
        layers: &[Gitignore],
        rows: &mut Vec<TreeRow>,
    ) {
        if depth > MAX_DEPTH {
            return;
        }
        for entry in entries {
            let is_ignored = is_ignored(&entry.path, entry.is_dir, layers);
            if is_ignored && !include_ignored {
                continue;
            }
            let is_expanded = entry.is_dir && expanded.contains(&entry.path);
            // Media files hold binary data the viewer opens; the tree does not mark
            // them as text-editor binary files.
            let is_binary =
                !entry.is_dir && !is_media_file(&entry.path) && self.binary_mark(&entry.path);
            rows.push(TreeRow {
                path: entry.path.clone(),
                name: entry.name,
                depth,
                is_dir: entry.is_dir,
                is_binary,
                expanded: is_expanded,
                is_ignored,
                change: None,
            });
            if is_expanded {
                let Ok(entries) = read_directory(&entry.path, include_hidden) else {
                    continue;
                };
                let child_layers = push_ignore(layers, &entry.path);
                self.rows_of(
                    &entry.path,
                    entries,
                    depth + 1,
                    expanded,
                    include_hidden,
                    include_ignored,
                    &child_layers,
                    rows,
                );
            }
        }
    }

    /// Walk the tree for a filter query: matching files and directories, with the
    /// directories holding them opened so the paths stay readable.
    fn filtered_rows(
        &mut self,
        root: &Path,
        filter: &str,
        include_hidden: bool,
        include_ignored: bool,
        layers: &[Gitignore],
    ) -> Vec<TreeRow> {
        let mut raw = Vec::new();
        let mut visited = 0usize;
        self.collect_filtered(
            root,
            0,
            include_hidden,
            include_ignored,
            layers,
            &mut raw,
            &mut visited,
        );
        let mut keep: HashSet<PathBuf> = HashSet::new();
        for row in &raw {
            let Ok(relative) = row.path.strip_prefix(root) else {
                continue;
            };
            if !fuzzy_match(&relative.to_string_lossy(), filter) {
                continue;
            }
            keep.insert(row.path.clone());
            let mut parent = row.path.parent();
            while let Some(ancestor) = parent {
                if !ancestor.starts_with(root) || ancestor == root {
                    break;
                }
                keep.insert(ancestor.to_path_buf());
                parent = ancestor.parent();
            }
        }
        let mut rows = Vec::new();
        for row in raw {
            if !keep.contains(&row.path) {
                continue;
            }
            let expanded = row.is_dir
                && keep
                    .iter()
                    .any(|path| path != &row.path && path.starts_with(&row.path));
            let is_binary = !row.is_dir && !is_media_file(&row.path) && self.binary_mark(&row.path);
            rows.push(TreeRow {
                path: row.path,
                name: row.name,
                depth: row.depth,
                is_dir: row.is_dir,
                is_binary,
                expanded,
                is_ignored: row.is_ignored,
                change: None,
            });
            if rows.len() >= FILTER_ROW_LIMIT {
                break;
            }
        }
        rows
    }

    /// Collect every visible entry under `dir` for a filter walk.
    #[allow(clippy::too_many_arguments)]
    fn collect_filtered(
        &mut self,
        dir: &Path,
        depth: usize,
        include_hidden: bool,
        include_ignored: bool,
        layers: &[Gitignore],
        raw: &mut Vec<RawRow>,
        visited: &mut usize,
    ) {
        if depth > MAX_DEPTH || *visited >= FILTER_VISITED_LIMIT {
            return;
        }
        let Ok(entries) = read_directory(dir, include_hidden) else {
            return;
        };
        for entry in entries {
            if *visited >= FILTER_VISITED_LIMIT {
                return;
            }
            *visited += 1;
            let is_ignored = is_ignored(&entry.path, entry.is_dir, layers);
            if is_ignored && !include_ignored {
                continue;
            }
            raw.push(RawRow {
                path: entry.path.clone(),
                name: entry.name,
                depth,
                is_dir: entry.is_dir,
                is_ignored,
            });
            if entry.is_dir {
                let child_layers = push_ignore(layers, &entry.path);
                self.collect_filtered(
                    &entry.path,
                    depth + 1,
                    include_hidden,
                    include_ignored,
                    &child_layers,
                    raw,
                    visited,
                );
            }
        }
    }

    /// Paint the git working-tree state onto the rows, rolling file states up to the
    /// directories that hold them.
    fn annotate_git(&self, root: &Path, rows: &mut [TreeRow]) {
        let changes = read_git_changes(root);
        if changes.is_empty() {
            return;
        }
        let mut dir_changes: HashMap<PathBuf, FileChange> = HashMap::new();
        for row in rows.iter_mut() {
            let key = std::path::absolute(&row.path).unwrap_or_else(|_| row.path.clone());
            if let Some(change) = changes.get(&key).copied()
                && !row.is_dir
            {
                row.change = Some(change);
            }
        }
        // Roll every changed file up through its parents, including folders that are
        // collapsed and whose children were not read.
        for (file, change) in &changes {
            if !file.starts_with(root) || file.is_dir() {
                continue;
            }
            let mut parent = file.parent();
            while let Some(ancestor) = parent {
                if ancestor == root || !ancestor.starts_with(root) {
                    break;
                }
                let entry = dir_changes.entry(ancestor.to_path_buf()).or_insert(*change);
                if change.rank() > entry.rank() {
                    *entry = *change;
                }
                parent = ancestor.parent();
            }
        }
        for row in rows.iter_mut() {
            if row.is_dir {
                row.change = dir_changes.get(&row.path).copied();
            }
        }
    }

    /// Whether the file holds bytes an editor cannot show.
    ///
    /// The answer is kept with the file's stamp: the tree is read again whenever
    /// something changes on disk, and a file that did not change does not have to
    /// be read again.
    fn binary_mark(&mut self, path: &Path) -> bool {
        let stamp = stamp_of(path);
        if let Some(stamp) = stamp
            && let Some(mark) = self.binary.get(path)
            && mark.stamp == stamp
        {
            return mark.binary;
        }
        let binary = is_binary(path);
        if let Some(stamp) = stamp {
            self.binary
                .insert(path.to_path_buf(), BinaryMark { stamp, binary });
        }
        binary
    }
}

/// The ignore matchers applying at `root`: the global excludes, the repository's
/// `.git/info/exclude`, and `.gitignore` files from the repository root down to `root`.
fn root_ignore_layers(root: &Path) -> Vec<Gitignore> {
    let mut layers = Vec::new();
    let (global, _) = Gitignore::global();
    if !global.is_empty() {
        layers.push(global);
    }
    let mut start = root.to_path_buf();
    // A tree root inside a repository inherits the repository's excludes and every
    // `.gitignore` between the repository root and the tree root.
    let mut current = Some(root);
    while let Some(dir) = current {
        if dir.join(".git").exists() {
            start = dir.to_path_buf();
            break;
        }
        current = dir.parent();
    }
    let exclude = start.join(".git/info/exclude");
    if let Some(ignore) = load_ignore_file(&start, &exclude) {
        layers.push(ignore);
    }
    let mut chain = Vec::new();
    let mut current = Some(root);
    while let Some(dir) = current {
        chain.push(dir.to_path_buf());
        if dir == start {
            break;
        }
        current = dir.parent();
    }
    chain.reverse();
    for dir in chain {
        if let Some(ignore) = load_ignore_file(&dir, &dir.join(".gitignore")) {
            layers.push(ignore);
        }
    }
    layers
}

/// Add a directory's `.gitignore` to the layers passed down to its children.
fn push_ignore(layers: &[Gitignore], dir: &Path) -> Vec<Gitignore> {
    let path = dir.join(".gitignore");
    if path.is_file()
        && let Some(ignore) = load_ignore_file(dir, &path)
    {
        let mut next = layers.to_vec();
        next.push(ignore);
        return next;
    }
    layers.to_vec()
}

/// Build a matcher for one ignore file rooted at `dir`.
fn load_ignore_file(dir: &Path, path: &Path) -> Option<Gitignore> {
    if !path.is_file() {
        return None;
    }
    let mut builder = GitignoreBuilder::new(dir);
    builder.add(path);
    let ignore = builder.build().ok()?;
    (!ignore.is_empty()).then_some(ignore)
}

/// Whether any ignore layer excludes `path`. The deepest layer that names the path wins.
fn is_ignored(path: &Path, is_dir: bool, layers: &[Gitignore]) -> bool {
    for ignore in layers.iter().rev() {
        match ignore.matched(path, is_dir) {
            Match::Ignore(_) => return true,
            Match::Whitelist(_) => return false,
            Match::None => {}
        }
    }
    false
}

/// Whether `text` contains the characters of `query` in order, ignoring case.
fn fuzzy_match(text: &str, query: &str) -> bool {
    let text = text.to_lowercase();
    let lowered = query.to_lowercase();
    let mut query = lowered.chars().peekable();
    for ch in text.chars() {
        if query.peek() == Some(&ch) {
            query.next();
            if query.peek().is_none() {
                return true;
            }
        }
    }
    query.peek().is_none()
}

/// What a reading of the tree starts from: the directories it is over, and the reader
/// that knows what the files hold.
pub struct TreeReading {
    /// The directory the tree is over.
    pub root: PathBuf,
    /// The directories that are open.
    pub expanded: HashSet<PathBuf>,
    /// Whether hidden files are shown.
    pub include_hidden: bool,
    /// Whether ignored files are shown.
    pub include_ignored: bool,
    /// The filter query, when one is active.
    pub filter: String,
    /// The reader, with what it knows about the files' bytes.
    pub scanner: TreeScanner,
}

/// What a reading of the tree found: its rows, and the reader with what it learned.
pub struct TreeScan {
    /// The tree's rows, in the order the sidebar draws them.
    pub rows: Vec<TreeRow>,
    /// The reader, with what it learned about the files' bytes.
    pub scanner: TreeScanner,
}

impl TreeReading {
    /// Read the tree at `root`, and what the files hold.
    ///
    /// The directories the user had open belong to the tree they opened them in: a tree
    /// over another directory starts with nothing open.
    pub fn read(&mut self, root: &Path) -> std::io::Result<Vec<TreeRow>> {
        if root != self.root.as_path() {
            self.expanded.clear();
        }
        self.scanner.scan(
            root,
            &self.expanded,
            self.include_hidden,
            self.include_ignored,
            &self.filter,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_expanded_dirs_with_binary_marks_and_ignored_entries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        std::fs::create_dir_all(root.join("src")).expect("src");
        std::fs::write(root.join(".gitignore"), "target/\n").expect("gitignore");
        std::fs::write(root.join("src/lib.rs"), "fn main() {}\n").expect("lib");
        std::fs::write(root.join("src/blob.bin"), b"a\0b").expect("blob");
        std::fs::create_dir_all(root.join("target")).expect("target");
        std::fs::write(root.join("target/out.txt"), "ignored\n").expect("ignored");
        let mut expanded = HashSet::new();
        expanded.insert(root.join("src"));
        let rows = TreeScanner::default()
            .scan(&root, &expanded, false, false, "")
            .expect("scan");
        let names: Vec<(&str, bool)> = rows
            .iter()
            .map(|row| (row.name.as_str(), row.is_binary))
            .collect();
        assert_eq!(
            names,
            vec![("src", false), ("blob.bin", true), ("lib.rs", false),]
        );
        let filtered = TreeScanner::default()
            .scan(&root, &HashSet::new(), false, false, "lib")
            .expect("filtered");
        assert!(filtered.iter().any(|row| row.name == "lib.rs"));
        assert!(filtered.iter().any(|row| row.name == "src" && row.expanded));
    }
}
