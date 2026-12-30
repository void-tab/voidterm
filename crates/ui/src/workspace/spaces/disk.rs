//! Off-thread disk reading: the file tree, repository branches, and project notes.

use super::*;

use term::Wake;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use notify::event::{AccessKind, EventKind};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

use super::super::files::resolve_root;
use super::super::git::read_branches;
use super::super::tree::{TreeReading, TreeScan};
use crate::project::ProjectError;

/// The window's filesystem watcher: changes under the project mark the disk dirty so the
/// watcher loop reads again at once instead of waiting for its fallback tick.
///
/// Setting up a recursive watch walks the whole directory tree, so a worker thread owns
/// the `notify` watcher and the UI thread only queues roots and reads the shared flags.
/// The window opens at once even when the tree is huge.
pub(in crate::workspace) struct DiskWatch {
    dirty: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
    /// Signals the window's watcher task when the filesystem changed.
    wake: Wake,
    root: Option<PathBuf>,
    commands: Option<Sender<WatchCommand>>,
}

enum WatchCommand {
    Watch(PathBuf),
    Stop,
}

impl DiskWatch {
    /// Watch `root` and everything under it, off the UI thread.
    pub(in crate::workspace) fn new(root: &Path) -> Self {
        let dirty = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicBool::new(false));
        let wake = Wake::new();
        let (commands, receiver) = mpsc::channel();
        let flag = dirty.clone();
        let live = active.clone();
        let watcher_wake = wake.clone();
        let spawned = std::thread::Builder::new()
            .name("voidterm-watch".to_owned())
            .spawn(move || watch_worker(receiver, flag, live, watcher_wake))
            .is_ok();
        let mut watch = Self {
            dirty,
            active,
            wake,
            root: None,
            commands: spawned.then_some(commands),
        };
        watch.retarget(root);
        watch
    }

    /// Watch a new project root, when the window switches projects.
    pub(in crate::workspace) fn retarget(&mut self, root: &Path) {
        let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
        if self.root.as_ref() == Some(&root) {
            return;
        }
        let command = if watches_root(&root) {
            self.root = Some(root.clone());
            WatchCommand::Watch(root)
        } else {
            // Watching a home directory (or one of its ancestors) recursively walks
            // every file the user owns. Polling handles it instead.
            self.root = None;
            WatchCommand::Stop
        };
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }

    /// The flag watcher callbacks set, shared with the window's polling loop.
    pub(in crate::workspace) fn dirty_flag(&self) -> Arc<AtomicBool> {
        self.dirty.clone()
    }

    /// Whether a recursive watch is installed. Polling runs while it is not.
    pub(in crate::workspace) fn active_flag(&self) -> Arc<AtomicBool> {
        self.active.clone()
    }

    /// The signal the watcher raises when a watched tree changed.
    pub(in crate::workspace) fn wake(&self) -> Wake {
        self.wake.clone()
    }
}

/// Whether a root is small enough in scope to watch recursively.
fn watches_root(root: &Path) -> bool {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return true;
    };
    if !home.is_absolute() {
        return true;
    }
    // `starts_with` is true when `root` is the home directory or one of its ancestors.
    !home.starts_with(root)
}

/// Own the `notify` watcher on a background thread; the latest command wins.
fn watch_worker(
    receiver: Receiver<WatchCommand>,
    dirty: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
    wake: Wake,
) {
    let mut watcher: Option<RecommendedWatcher> = None;
    let mut current: Option<PathBuf> = None;
    while let Ok(first) = receiver.recv() {
        let mut command = first;
        while let Ok(newer) = receiver.try_recv() {
            command = newer;
        }
        match command {
            WatchCommand::Stop => {
                active.store(false, Ordering::Release);
                if let Some(watcher) = watcher.as_mut()
                    && let Some(root) = current.take()
                {
                    let _ = watcher.unwatch(&root);
                }
            }
            WatchCommand::Watch(root) => {
                if current.as_deref() == Some(root.as_path()) {
                    active.store(true, Ordering::Release);
                    continue;
                }
                active.store(false, Ordering::Release);
                if watcher.is_none() {
                    let flag = dirty.clone();
                    let wake = wake.clone();
                    match notify::recommended_watcher(move |event: Result<Event, notify::Error>| {
                        let Ok(event) = event else {
                            return;
                        };
                        if interesting_event(&event) {
                            flag.store(true, Ordering::Release);
                            wake.notify();
                        }
                    }) {
                        Ok(created) => watcher = Some(created),
                        Err(error) => {
                            tracing::debug!(
                                %error,
                                "workspace: the filesystem watcher is unavailable; polling"
                            );
                            current = None;
                            continue;
                        }
                    }
                }
                let watcher = watcher.as_mut().expect("the watcher was created");
                if let Some(old) = current.take() {
                    let _ = watcher.unwatch(&old);
                }
                match watcher.watch(&root, RecursiveMode::Recursive) {
                    Ok(()) => {
                        tracing::debug!(root = %root.display(), "workspace: watching for changes");
                        current = Some(root);
                        active.store(true, Ordering::Release);
                    }
                    Err(error) => tracing::debug!(
                        %error,
                        root = %root.display(),
                        "workspace: the filesystem watcher could not watch this root; polling"
                    ),
                }
            }
        }
    }
}

/// Whether an event is a change worth reading the disk for. Reads and opens are ignored.
fn interesting_event(event: &Event) -> bool {
    match event.kind {
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) | EventKind::Any => true,
        EventKind::Access(AccessKind::Close(_)) => true,
        EventKind::Access(_) | EventKind::Other => false,
    }
}

/// Say so when the watcher tick took long enough to be felt.
fn report_slow_sync(took: Duration) {
    if took > Duration::from_millis(10) {
        tracing::info!(
            took_ms = took.as_secs_f64() * 1000.0,
            "workspace: the watcher tick was slow"
        );
    }
}

/// What the watcher read off the UI thread.
struct Reading {
    /// The directory the tree is over.
    root: PathBuf,
    /// The tree's rows, and what the reader learned about the files' bytes. `None` when
    /// the tree was not read: a folded tree reads nothing.
    tree: Option<TreeScan>,
    /// The branch label of each repository the window shows.
    branches: HashMap<PathBuf, Option<String>>,
    /// The roots the labels are for.
    roots: Vec<PathBuf>,
}

/// Read the tree's directories and the repositories' branches, off the UI thread.
fn read_disk(
    tree: Option<TreeReading>,
    candidate: PathBuf,
    fallback: PathBuf,
    roots: Vec<PathBuf>,
) -> Reading {
    let started = Instant::now();
    // The tree follows the focused space: the disk says whether that directory is
    // still there.
    let root = resolve_root(candidate, fallback);
    let tree = tree.map(|mut tree| {
        let rows = match tree.read(&root) {
            Ok(rows) => rows,
            Err(problem) => {
                tracing::error!(
                    %problem,
                    root = %root.display(),
                    "workspace: the file tree could not be read"
                );
                // The tree is empty, as it was before: the directory is not there to be
                // walked.
                Vec::new()
            }
        };
        TreeScan {
            rows,
            scanner: tree.scanner,
        }
    });
    // A checkout changes `.git/HEAD` without touching a watched file, so the labels are
    // read again on every tick.
    let branches = read_branches(&roots);
    let took = started.elapsed();
    if took > Duration::from_millis(10) {
        tracing::info!(
            took_ms = took.as_secs_f64() * 1000.0,
            "workspace: the watcher read the disk slowly"
        );
    }
    Reading {
        root,
        tree,
        branches,
        roots,
    }
}

impl Workspace {
    /// Follow the project directory: renamed H1s, new files, deleted ones.
    ///
    /// Rows never move: a rename changes a row's name in place, so the sidebar does not jump.
    ///
    /// The tree, the branch labels and the project's notes are read off the UI thread:
    /// they are read on a worker, and only what they found is put in place, here.
    pub(in crate::workspace) fn sync_spaces(&mut self, cx: &mut Context<Self>) {
        // The watcher tick runs on the UI thread, so a slow tick is a stall the user feels.
        let started = Instant::now();
        // The tree and the branch labels are read off the UI thread: a project with
        // thousands of files takes seconds to walk, and the window must not wait for it.
        self.watch_disk(cx);
        // The project's notes are read off the UI thread too: they are files, and the
        // tick must not wait for them either.
        self.watch_notes(cx);
        report_slow_sync(started.elapsed());
    }

    /// Read the project's notes off the UI thread: their names, and what changed.
    ///
    /// The reading lands on the UI thread, where only the names and the changes are put
    /// in place. A reading that lands after a newer one is dropped: the sidebar never
    /// shows an older reading of the notes.
    fn watch_notes(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.project.as_mut() else {
            return;
        };
        // The number the reading carries: a reading that lands late is not the one the
        // project waits for.
        let (request, reading) = project.begin_reading();
        // The directory the notes live in: the error a failed read reports names it.
        let root = project.data_dir.clone();
        cx.spawn(async move |workspace, cx| {
            let scan = cx
                .background_executor()
                .spawn(async move { reading.read() })
                .await;
            workspace
                .update(cx, |workspace, cx| {
                    let Some(project) = workspace.project.as_mut() else {
                        return;
                    };
                    if !project.is_current(request) {
                        return;
                    }
                    let scan = match scan {
                        Ok(scan) => scan,
                        Err(error) => {
                            let problem = ProjectError::Io(root, error);
                            tracing::error!(%problem, "project: could not refresh spaces");
                            return;
                        }
                    };
                    let project_root = project.root.clone();
                    let changes = project.refresh(scan);
                    workspace.apply_changes(changes, project_root, cx);
                })
                .ok();
        })
        .detach();
    }

    /// Put the changes in place: the rows are renamed, added and removed.
    fn apply_changes(
        &mut self,
        changes: SpaceChanges,
        project_root: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let SpaceChanges {
            renamed,
            added,
            removed,
            subnotes,
        } = changes;
        let mut changed = false;

        for (slug, name) in renamed {
            // Every local entry whose note has this slug carries the name.
            self.spaces.set.update(cx, |spaces, _| {
                for space in spaces
                    .iter_mut()
                    .filter_map(|entry| entry.topical_mut())
                    .filter(|space| space.slug == slug)
                {
                    if space.name != name {
                        space.name = name.clone();
                        changed = true;
                    }
                }
            });
        }

        for added_space in added {
            let mut existing = false;
            self.spaces.set.update(cx, |spaces, _| {
                for space in spaces
                    .iter_mut()
                    .filter_map(|entry| entry.topical_mut())
                    .filter(|space| space.slug == added_space.slug)
                {
                    *space = added_space.clone();
                    existing = true;
                }
                if !existing {
                    spaces.push(SpaceEntry::note(added_space, project_root.clone()));
                }
            });
            changed = true;
        }

        for slug in removed {
            let index = self
                .spaces
                .set
                .read(cx)
                .position(|entry| entry.topical().is_some_and(|space| space.slug == slug));
            let Some(index) = index else {
                continue;
            };
            // A space with open terminals keeps its row; only an idle one disappears.
            if !self
                .spaces
                .set
                .read(cx)
                .get(index)
                .is_some_and(|entry| entry.tabs.is_empty())
            {
                continue;
            }
            self.remove_space_at(index, cx);
            changed = true;
        }

        let mut subnotes_changed = false;
        self.spaces.set.update(cx, |spaces, _| {
            for entry in spaces.iter_mut() {
                let Some(master) = entry.topical().map(|space| space.slug.clone()) else {
                    continue;
                };
                let next = subnotes.get(&master).cloned().unwrap_or_default();
                if entry.subnotes != next {
                    entry.subnotes = next;
                    subnotes_changed = true;
                }
            }
        });
        let mut renames: Vec<(Entity<crate::markdown_view::MarkdownView>, String)> = Vec::new();
        for entry in self.spaces.set.read(cx).iter() {
            for note in &entry.subnotes {
                for tab in &entry.tabs {
                    for pane in tab.panes() {
                        if let Pane::Markdown(view) = pane
                            && view.read(cx).is_note()
                            && view.read(cx).path == note.path
                            && view.read(cx).name().as_ref() != note.name.as_str()
                        {
                            renames.push((view, note.name.clone()));
                        }
                    }
                }
            }
        }
        for (view, name) in renames {
            view.update(cx, |view, cx| {
                view.mark_note(SharedString::from(name), cx);
            });
        }
        if subnotes_changed {
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    /// Read the disk off the UI thread: the tree's directories and the branches the pane
    /// headers show.
    ///
    /// The reading lands on the UI thread, where only the state it found is put in
    /// place. A reading that lands after a newer one is dropped: the tree never falls
    /// back to an older listing, and the headers never show an older branch.
    pub(in crate::workspace) fn watch_disk(&mut self, cx: &mut Context<Self>) {
        // The number the reading carries: a reading that lands late is not the one the
        // watcher waits for.
        let (request, tree) = self.content.tree.begin_reading();
        // The directory the tree is over, and the one to use when it is gone.
        let (candidate, fallback) = self.file_roots(cx);
        // The repositories whose branches the window shows.
        let roots = self.branch_roots(cx);
        cx.spawn(async move |workspace, cx| {
            let reading = cx
                .background_executor()
                .spawn(async move { read_disk(tree, candidate, fallback, roots) })
                .await;
            workspace
                .update(cx, |workspace, cx| {
                    if !workspace.content.tree.is_current(request) {
                        return;
                    }
                    workspace.apply_reading(reading, cx);
                })
                .ok();
        })
        .detach();
    }

    /// Put a reading in place: the tree's rows and the branches the headers show.
    fn apply_reading(&mut self, reading: Reading, cx: &mut Context<Self>) {
        // The tree follows the focused space.
        let mut changed = self.content.tree.set_root(reading.root);
        if let Some(tree) = reading.tree {
            changed |= self.content.tree.apply_reading(tree);
        }
        self.sync_code_disk_conflicts(cx);
        // The labels are for the roots the window shows: the ones that are gone go.
        let mut branches = std::mem::take(&mut self.content.branches);
        branches.retain(|root, _| reading.roots.contains(root));
        branches.extend(reading.branches);
        if branches != self.content.branches {
            self.content.branches = branches;
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }
}
