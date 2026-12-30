//! The tree's state: what directory it is over, what is open under it, what is selected,
//! and the rows the sidebar draws. The watcher that reads the disk only puts a reading in
//! place here.

use super::*;

/// The watcher: the reading it is waiting for.
///
/// The watcher reads the disk off the UI thread. A reading that lands after a newer one
/// is dropped: the tree never falls back to an older listing than the one before it,
/// and the pane headers never show the branch they held before the newer reading.
struct Watch {
    /// The number of the reading in flight.
    request: u64,
}

impl Watch {
    /// The number of the reading that starts now.
    fn begin(&mut self) -> u64 {
        self.request += 1;
        self.request
    }

    /// Whether the reading that carries `request` is the one the watcher waits for.
    fn is_current(&self, request: u64) -> bool {
        self.request == request
    }
}

/// Tree entries the user cut or copied for a later paste.
#[derive(Clone, Debug)]
pub(in crate::workspace) struct TreeClipboard {
    /// The entries on disk.
    pub paths: Vec<PathBuf>,
    /// Whether a paste moves the entries instead of copying them.
    pub cut: bool,
}

/// The tree under the focused space's directory.
pub(in crate::workspace) struct FileTree {
    /// The directory the tree shows.
    pub root: PathBuf,
    /// Whether hidden files are shown.
    pub show_hidden: bool,
    /// Whether gitignored files are shown.
    pub show_ignored: bool,
    /// The directories that are open.
    expanded: HashSet<PathBuf>,
    /// The directories that were open in each root the window showed.
    expanded_roots: HashMap<PathBuf, HashSet<PathBuf>>,
    /// The rows the sidebar draws, in order.
    pub rows: Vec<TreeRow>,
    /// The rows as the sidebar draws them, shared with every frame.
    pub(super) drawn: Rc<Vec<sidebar::FileTreeRow>>,
    /// The reader: it walks the directories and probes the files.
    ///
    /// It travels with the watcher while a reading is in flight.
    scanner: TreeScanner,
    /// The watcher: the reading it is waiting for.
    watch: Watch,
    /// Whether the section is folded.
    pub collapsed: bool,
    /// Whether the tree holds the keyboard.
    pub focused: bool,
    /// The rows selected in the tree.
    pub selected: HashSet<PathBuf>,
    /// The row the keyboard cursor sits on.
    pub cursor: Option<PathBuf>,
    /// The row a range selection started from.
    pub anchor: Option<PathBuf>,
    /// The active filter query.
    pub filter: String,
    /// The row to scroll into view on the next frame.
    pub reveal: Option<PathBuf>,
    /// The directory a dragged tree entry hovers.
    pub drop_target: Option<PathBuf>,
}

impl FileTree {
    /// A folded tree with no directory yet.
    pub(in crate::workspace) fn new(collapsed: bool, show_hidden: bool) -> Self {
        Self {
            root: PathBuf::new(),
            show_hidden,
            show_ignored: false,
            expanded: HashSet::new(),
            expanded_roots: HashMap::new(),
            rows: Vec::new(),
            drawn: Rc::new(Vec::new()),
            scanner: TreeScanner::default(),
            watch: Watch { request: 0 },
            collapsed,
            focused: false,
            selected: HashSet::new(),
            cursor: None,
            anchor: None,
            filter: String::new(),
            reveal: None,
            drop_target: None,
        }
    }

    /// Replace the remembered expanded directories with a project's state.
    pub(in crate::workspace) fn load_expanded_roots(
        &mut self,
        roots: impl IntoIterator<Item = (PathBuf, Vec<PathBuf>)>,
    ) {
        self.expanded_roots.clear();
        for (root, paths) in roots {
            let root = absolute_path(&root);
            self.expanded_roots.insert(
                root,
                paths.into_iter().map(|path| absolute_path(&path)).collect(),
            );
        }
        self.expanded.clear();
        self.root = PathBuf::new();
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.reveal = None;
    }

    /// The expanded directories per root, for persistence.
    pub(in crate::workspace) fn expanded_roots(&self) -> Vec<(PathBuf, Vec<PathBuf>)> {
        let mut roots = self.expanded_roots.clone();
        if !self.root.as_os_str().is_empty() {
            roots.insert(self.root.clone(), self.expanded.clone());
        }
        roots
            .into_iter()
            .map(|(root, paths)| {
                let mut paths: Vec<PathBuf> = paths.into_iter().collect();
                paths.sort();
                (root, paths)
            })
            .collect()
    }

    /// Point the tree at `root` and drop the old tree's rows, without reading the disk.
    ///
    /// The workspace kicks a reading off the UI thread after this; a project switch must
    /// not wait for a directory walk or a binary probe of every file in the root.
    pub(in crate::workspace) fn follow_root(&mut self, root: PathBuf) -> bool {
        if !self.set_root(root) {
            return false;
        }
        // A reading in flight is about the tree as it was.
        self.watch.begin();
        self.set_rows(Vec::new());
        true
    }

    /// Point the tree at `root` and read it on the calling thread.
    ///
    /// The workspace uses [`Self::follow_root`] and the watcher instead; this synchronous
    /// form stays for direct callers that need the rows immediately.
    #[cfg(test)]
    pub(in crate::workspace) fn follow(&mut self, root: PathBuf) {
        if !self.follow_root(root) {
            return;
        }
        // The tree is read here: the user changed the space under it, and the sidebar
        // must show the new directory at once.
        match self.scanner.scan(
            &self.root,
            &self.expanded,
            self.show_hidden,
            self.show_ignored,
            &self.filter,
        ) {
            Ok(rows) => self.set_rows(rows),
            Err(problem) => {
                tracing::error!(
                    %problem,
                    root = %self.root.display(),
                    "workspace: the file tree could not be read"
                );
                self.set_rows(Vec::new());
            }
        }
    }

    /// Point the tree at `root`, and say whether it moved.
    ///
    /// The directories the user had open belong to the tree they opened them in, so
    /// each root keeps its own expanded set for the window's life.
    pub(in crate::workspace) fn set_root(&mut self, root: PathBuf) -> bool {
        let root = absolute_path(&root);
        if self.root == root {
            return false;
        }
        let had_root = !self.root.as_os_str().is_empty();
        if had_root {
            let previous = std::mem::take(&mut self.expanded);
            self.expanded_roots.insert(self.root.clone(), previous);
        }
        self.root = root.clone();
        let restored = self.expanded_roots.remove(&root).unwrap_or_default();
        if had_root {
            self.expanded = restored;
        } else if !restored.is_empty() {
            self.expanded.extend(restored);
        }
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.reveal = None;
        self.drop_target = None;
        true
    }

    /// Open or close a directory.
    ///
    /// The rows are read again by the watcher: the tree follows what the user opened,
    /// a moment later.
    pub(in crate::workspace) fn toggle(&mut self, path: &Path) {
        let path = absolute_path(path);
        if !self.expanded.remove(&path) {
            self.expanded.insert(path);
        }
        // A reading in flight is about the tree as it was.
        self.watch.begin();
    }

    /// Open a directory, so an entry created inside it shows.
    pub(in crate::workspace) fn expand(&mut self, path: &Path) {
        let path = absolute_path(path);
        if self.expanded.insert(path) {
            // A reading in flight is about the tree as it was.
            self.watch.begin();
        }
    }

    /// Keep the open directories open across a rename of an entry above them.
    pub(in crate::workspace) fn rename_prefix(&mut self, from: &Path, to: &Path) {
        let from = absolute_path(from);
        let to = absolute_path(to);
        let mut next = HashSet::with_capacity(self.expanded.len());
        for path in self.expanded.drain() {
            match path.strip_prefix(&from) {
                Ok(rest) if rest.as_os_str().is_empty() => {
                    next.insert(to.clone());
                }
                Ok(rest) => {
                    next.insert(to.join(rest));
                }
                Err(_) => {
                    next.insert(path);
                }
            }
        }
        self.expanded = next;
        for paths in self.expanded_roots.values_mut() {
            let mut next = HashSet::with_capacity(paths.len());
            for path in paths.drain() {
                match path.strip_prefix(&from) {
                    Ok(rest) if rest.as_os_str().is_empty() => {
                        next.insert(to.clone());
                    }
                    Ok(rest) => {
                        next.insert(to.join(rest));
                    }
                    Err(_) => {
                        next.insert(path);
                    }
                }
            }
            *paths = next;
        }
        self.rename_selection(from, to);
        // A reading in flight is about the tree as it was.
        self.watch.begin();
    }

    /// Move the selected and cursor paths across a rename.
    fn rename_selection(&mut self, from: PathBuf, to: PathBuf) {
        let rename = |path: &Path| -> Option<PathBuf> {
            path.strip_prefix(&from).ok().map(|rest| {
                if rest.as_os_str().is_empty() {
                    to.clone()
                } else {
                    to.join(rest)
                }
            })
        };
        if let Some(cursor) = self.cursor.as_deref() {
            self.cursor = rename(cursor).or_else(|| self.cursor.clone());
        }
        if let Some(anchor) = self.anchor.as_deref() {
            self.anchor = rename(anchor).or_else(|| self.anchor.clone());
        }
        if !self.selected.is_empty() {
            let selected = std::mem::take(&mut self.selected);
            for path in selected {
                self.selected.insert(rename(&path).unwrap_or(path));
            }
        }
    }

    /// Forget the open directories under an entry that left the tree.
    pub(in crate::workspace) fn forget(&mut self, path: &Path) {
        let path = absolute_path(path);
        self.expanded.retain(|open| !open.starts_with(&path));
        for paths in self.expanded_roots.values_mut() {
            paths.retain(|open| !open.starts_with(&path));
        }
        self.selected
            .retain(|selected| !selected.starts_with(&path));
        if self
            .cursor
            .as_ref()
            .is_some_and(|cursor| cursor.starts_with(&path))
        {
            self.cursor = None;
        }
        if self
            .anchor
            .as_ref()
            .is_some_and(|anchor| anchor.starts_with(&path))
        {
            self.anchor = None;
        }
        // A reading in flight is about the tree as it was.
        self.watch.begin();
    }

    /// Select one row, and make it the range anchor and cursor.
    pub(in crate::workspace) fn select_only(&mut self, path: &Path) {
        let path = absolute_path(path);
        self.selected.clear();
        self.selected.insert(path.clone());
        self.cursor = Some(path.clone());
        self.anchor = Some(path);
    }

    /// Add or remove one row from the selection.
    pub(in crate::workspace) fn toggle_selected(&mut self, path: &Path) {
        let path = absolute_path(path);
        if !self.selected.remove(&path) {
            self.selected.insert(path.clone());
        }
        self.cursor = Some(path.clone());
        self.anchor = Some(path);
    }

    /// Extend the selection from the anchor to `path`.
    pub(in crate::workspace) fn select_range(&mut self, path: &Path) {
        let path = absolute_path(path);
        let anchor = self.anchor.clone().unwrap_or_else(|| path.clone());
        let Some(from) = self.rows.iter().position(|row| row.path == anchor) else {
            self.select_only(&path);
            return;
        };
        let Some(to) = self.rows.iter().position(|row| row.path == path) else {
            self.select_only(&path);
            return;
        };
        let (start, end) = if from <= to { (from, to) } else { (to, from) };
        self.selected = self.rows[start..=end]
            .iter()
            .map(|row| row.path.clone())
            .collect();
        self.cursor = Some(path);
    }

    /// Select every visible row.
    pub(in crate::workspace) fn select_all(&mut self) {
        self.selected = self.rows.iter().map(|row| row.path.clone()).collect();
        if self.cursor.is_none() {
            self.cursor = self.rows.first().map(|row| row.path.clone());
            self.anchor = self.cursor.clone();
        }
    }

    /// Clear the selection and the range anchor.
    pub(in crate::workspace) fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    /// Close every open directory in the current root.
    pub(in crate::workspace) fn collapse_all(&mut self) {
        self.expanded.clear();
        self.expanded_roots.remove(&self.root);
        self.watch.begin();
    }

    /// The selected rows' paths.
    pub(in crate::workspace) fn selected_paths(&self) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = self.selected.iter().cloned().collect();
        if paths.is_empty()
            && let Some(cursor) = self.cursor.as_ref()
        {
            paths.push(cursor.clone());
        }
        paths
    }

    /// The index of the cursor in the visible rows.
    fn cursor_position(&self) -> Option<usize> {
        let cursor = self.cursor.as_ref()?;
        self.rows.iter().position(|row| &row.path == cursor)
    }

    /// Move the cursor through the visible rows, optionally extending the selection.
    pub(in crate::workspace) fn move_cursor(
        &mut self,
        delta: isize,
        extend: bool,
    ) -> Option<PathBuf> {
        if self.rows.is_empty() {
            return None;
        }
        let count = self.rows.len() as isize;
        let index = match (self.cursor_position(), delta.signum()) {
            (Some(index), _) => (index as isize + delta).clamp(0, count - 1),
            (None, sign) if sign > 0 => 0,
            (None, _) => count - 1,
        } as usize;
        let path = self.rows[index].path.clone();
        if extend {
            if self.anchor.is_none() {
                self.anchor = self.cursor.clone().or_else(|| Some(path.clone()));
            }
            self.select_range(&path);
        } else {
            self.select_only(&path);
        }
        self.reveal = Some(path.clone());
        Some(path)
    }

    /// Move the cursor to the first or last visible row.
    pub(in crate::workspace) fn move_cursor_edge(
        &mut self,
        end: bool,
        extend: bool,
    ) -> Option<PathBuf> {
        if self.rows.is_empty() {
            return None;
        }
        let path = if end {
            self.rows.last().map(|row| row.path.clone())?
        } else {
            self.rows.first().map(|row| row.path.clone())?
        };
        if extend {
            if self.anchor.is_none() {
                self.anchor = self.cursor.clone().or_else(|| Some(path.clone()));
            }
            self.select_range(&path);
        } else {
            self.select_only(&path);
        }
        self.reveal = Some(path.clone());
        Some(path)
    }

    /// The row the cursor holds.
    pub(in crate::workspace) fn cursor_row(&self) -> Option<&TreeRow> {
        let cursor = self.cursor.as_ref()?;
        self.rows.iter().find(|row| &row.path == cursor)
    }

    /// The parent row of the cursor, when it is under the root.
    pub(in crate::workspace) fn cursor_parent(&self) -> Option<PathBuf> {
        let cursor = self.cursor.as_ref()?;
        let parent = cursor.parent()?;
        (parent != self.root && parent.starts_with(&self.root)).then(|| parent.to_path_buf())
    }

    /// Move the selection to a parent row.
    pub(in crate::workspace) fn select_parent(&mut self) -> Option<PathBuf> {
        let parent = self.cursor_parent()?;
        if self.rows.iter().any(|row| row.path == parent) {
            self.select_only(&parent);
            self.reveal = Some(parent.clone());
            return Some(parent);
        }
        None
    }

    /// Expand every ancestor of `path`, select it, and ask the sidebar to scroll to it.
    pub(in crate::workspace) fn reveal_path(&mut self, path: &Path) -> bool {
        let path = absolute_path(path);
        if !path.starts_with(&self.root) || path == self.root {
            return false;
        }
        let mut current = path.parent();
        while let Some(ancestor) = current {
            if ancestor == self.root || !ancestor.starts_with(&self.root) {
                break;
            }
            if self.expanded.insert(ancestor.to_path_buf()) {
                self.watch.begin();
            }
            current = ancestor.parent();
        }
        self.selected.clear();
        self.selected.insert(path.clone());
        self.cursor = Some(path.clone());
        self.anchor = Some(path.clone());
        self.reveal = Some(path);
        true
    }

    /// The index of a row in the drawn rows, for scrolling.
    pub(in crate::workspace) fn row_index(&self, path: &Path) -> Option<usize> {
        self.rows.iter().position(|row| row.path == path)
    }

    /// Start a reading of the tree: what it is over, what is open, and the reader.
    ///
    /// The number that comes with it tells a reading that lands late from the one the
    /// watcher waits for.
    ///
    /// A folded tree reads nothing: its rows are not drawn.
    pub(in crate::workspace) fn begin_reading(&mut self) -> (u64, Option<TreeReading>) {
        let request = self.watch.begin();
        if self.collapsed {
            return (request, None);
        }
        let reading = TreeReading {
            root: self.root.clone(),
            expanded: self.expanded.clone(),
            include_hidden: self.show_hidden,
            include_ignored: self.show_ignored,
            filter: self.filter.clone(),
            scanner: std::mem::take(&mut self.scanner),
        };
        (request, Some(reading))
    }

    /// Whether the reading that carries `request` is the one the watcher waits for.
    pub(in crate::workspace) fn is_current(&self, request: u64) -> bool {
        self.watch.is_current(request)
    }

    /// Put a reading in place, and say whether the tree changed.
    pub(in crate::workspace) fn apply_reading(&mut self, scan: TreeScan) -> bool {
        self.scanner = scan.scanner;
        if self.rows == scan.rows {
            return false;
        }
        self.set_rows(scan.rows);
        true
    }

    /// Put the rows in place, and share them with the frames that follow.
    fn set_rows(&mut self, rows: Vec<TreeRow>) {
        self.rows = rows;
        // A selection that is no longer on screen is dropped.
        self.selected
            .retain(|path| self.rows.iter().any(|row| &row.path == path));
        if let Some(cursor) = self.cursor.as_ref()
            && !self.rows.iter().any(|row| &row.path == cursor)
        {
            self.cursor = None;
        }
        if let Some(anchor) = self.anchor.as_ref()
            && !self.rows.iter().any(|row| &row.path == anchor)
        {
            self.anchor = self.cursor.clone();
        }
        // The sidebar draws these rows on every frame: they are built once, when
        // the tree changes, and shared from then on.
        self.drawn = Rc::new(
            self.rows
                .iter()
                .map(|row| sidebar::FileTreeRow {
                    path: row.path.clone(),
                    name: row.name.clone(),
                    depth: row.depth,
                    is_dir: row.is_dir,
                    is_binary: row.is_binary,
                    expanded: row.expanded,
                    is_ignored: row.is_ignored,
                    change: row.change,
                })
                .collect(),
        );
    }
}

/// An absolute form of a path, so tree paths and disk paths agree.
fn absolute_path(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}
