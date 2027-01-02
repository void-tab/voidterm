//! Opening a project and managing its Markdown space files.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use super::{
    CONFIG_FILE, ConfigFile, DEFAULT_IGNORE, Project, ProjectError, ProjectOrigin, Space,
    SpaceChanges, SpaceReading, SpaceScan, UiState,
    scan::{Watch, scan_notes},
    text::{slugify, title_case},
};

impl Project {
    /// Open the project in `work_dir`, keeping its data in `data_dir`.
    ///
    /// The working directory is the project the user works in; the data folder holds
    /// everything voidterm owns: the notes, the project config and the metadata.
    pub fn open(work_dir: &Path, data_dir: &Path) -> Result<Self, ProjectError> {
        Self::open_with_notes(work_dir, data_dir, None, ProjectOrigin::Local)
    }

    /// Open a remote project over its local mirror root and local-only data directory.
    pub(crate) fn open_remote(
        mirror_root: &Path,
        data_dir: &Path,
        remote: crate::ssh::RemoteId,
        remote_root: String,
    ) -> Result<Self, ProjectError> {
        let origin = ProjectOrigin::Remote {
            remote,
            remote_root,
            mirror_root: mirror_root.to_path_buf(),
        };
        Self::open_with_notes(mirror_root, data_dir, Some(mirror_root), origin)
    }

    fn open_with_notes(
        work_dir: &Path,
        data_dir: &Path,
        notes_root: Option<&Path>,
        origin: ProjectOrigin,
    ) -> Result<Self, ProjectError> {
        let root = work_dir
            .canonicalize()
            .map_err(|error| ProjectError::Io(work_dir.to_path_buf(), error))?;
        if !root.is_dir() {
            return Err(ProjectError::NotADirectory(root));
        }
        if let Ok(meta) = fs::symlink_metadata(data_dir)
            && meta.file_type().is_symlink()
        {
            return Err(ProjectError::Io(
                data_dir.to_path_buf(),
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "project data directory is a symlink",
                ),
            ));
        }
        let data_dir = match data_dir.canonicalize() {
            Ok(path) => path,
            Err(_) => data_dir.to_path_buf(),
        };
        let notes_root = match notes_root {
            Some(path) => path
                .canonicalize()
                .map_err(|error| ProjectError::Io(path.to_path_buf(), error))?,
            None => data_dir.clone(),
        };
        // A data directory nested inside the working tree is repository-controlled: its
        // config, metadata and layout approvals are untrusted project content.
        let data_inside_work = data_dir != root && data_dir.starts_with(&root);

        let config_path = data_dir.join(CONFIG_FILE);
        let config = match fs::read_to_string(&config_path) {
            Ok(text) => {
                toml::from_str::<ConfigFile>(&text).map_err(|source| ProjectError::Config {
                    path: config_path.clone(),
                    source,
                })?
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => ConfigFile::default(),
            Err(error) => return Err(ProjectError::Io(config_path, error)),
        };

        let name = config.project.name.unwrap_or_else(|| {
            root.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "project".to_owned())
        });
        let ignore = config.project.spaces_ignore.unwrap_or_else(|| {
            DEFAULT_IGNORE
                .iter()
                .map(|name| (*name).to_owned())
                .collect()
        });

        // The project's internal directory: it exists before the database does.
        let internal = data_dir.join(".voidterm");
        if !internal.is_dir() {
            fs::create_dir_all(&internal)
                .map_err(|error| ProjectError::Io(internal.clone(), error))?;
        }
        // Keep the snippet directory alongside the database so an author can
        // drop captures in without knowing the layout by heart.
        let snippets = internal.join("snippets");
        if !snippets.is_dir() {
            fs::create_dir_all(&snippets).map_err(|error| ProjectError::Io(snippets, error))?;
        }

        let mut startup = config.startup;
        startup.env.retain(|key, _| !term::is_unsafe_env_key(key));
        if data_inside_work {
            // Never auto-run a command supplied by repository-controlled project data;
            // the user can still open the layout or run commands explicitly.
            startup.command = None;
        }
        if let Some(cwd) = startup.cwd.take() {
            let cwd = crate::settings::expand_tilde(&cwd);
            startup.cwd = Some(if cwd.is_absolute() {
                cwd
            } else {
                root.join(cwd)
            });
        }
        let mut project = Self {
            root,
            data_dir,
            notes_root,
            origin,
            name,
            ignore,
            spaces: Vec::new(),
            subnotes: BTreeMap::new(),
            ids: BTreeMap::new(),
            path_spaces: Vec::new(),
            ui: UiState::default(),
            startup,
            watch: Watch::default(),
        };
        project.rescan()?;
        project.load_metadata()?;
        if data_inside_work {
            // Layout approvals stored beside repository data are repository-controlled too.
            project.ui.trusted_layouts.clear();
        }
        Ok(project)
    }

    /// The subnotes owned by `master_slug`, in name order.
    pub fn subnotes(&self, master_slug: &str) -> &[Space] {
        self.subnotes
            .get(master_slug)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Keep the in-memory name in step with a renamed H1.
    ///
    /// The slot a space sits in never moves: the sidebar's rows are indexed by position.
    pub fn set_space_name(&mut self, slug: &str, name: &str) {
        if let Some(space) = self.spaces.iter_mut().find(|space| space.slug == slug) {
            space.name = name.to_owned();
            // The project changed under a reading in flight: it is dropped when it lands.
            self.watch.invalidate();
        }
    }

    /// Move a space's identity and file to a new slug.
    ///
    /// The caller has already written the Markdown at `path` and removed the old file.
    pub fn rename_space(
        &mut self,
        old_slug: &str,
        new_slug: &str,
        name: &str,
        path: PathBuf,
    ) -> Result<(), ProjectError> {
        let moved = old_slug != new_slug;
        let mut changed = moved;
        if moved && let Some(id) = self.ids.remove(old_slug) {
            self.ids.insert(new_slug.to_owned(), id);
        }
        if let Some(space) = self.spaces.iter_mut().find(|space| space.slug == old_slug) {
            if space.name != name || space.slug != new_slug || space.path != path {
                changed = true;
            }
            space.name = name.to_owned();
            space.slug = new_slug.to_owned();
            space.path = path;
            // The project changed under a reading in flight: it is dropped when it lands.
            self.watch.invalidate();
        }
        if moved {
            let old_dir = self.notes_root.join(old_slug);
            let new_dir = self.notes_root.join(new_slug);
            if old_dir.is_dir() {
                fs::rename(&old_dir, &new_dir)
                    .map_err(|error| ProjectError::Io(old_dir.clone(), error))?;
            }
            if let Some(mut notes) = self.subnotes.remove(old_slug) {
                for note in &mut notes {
                    if let Some(file) = note.path.file_name() {
                        note.path = new_dir.join(file);
                    }
                }
                self.subnotes.insert(new_slug.to_owned(), notes);
            }
        }
        if changed {
            self.save_metadata()?;
        }
        Ok(())
    }

    /// Read the project's notes, on the calling thread.
    ///
    /// The watcher reads the notes off the UI thread, with [`Project::begin_reading`]:
    /// this reads them where the caller stands.
    pub fn scan(&self) -> Result<SpaceScan, ProjectError> {
        scan_notes(&self.notes_root, &self.ignore)
            .map_err(|error| ProjectError::Io(self.notes_root.clone(), error))
    }

    /// Start a reading of the project's notes.
    ///
    /// The number that comes with the reading tells a reading that lands late from the
    /// one the project waits for.
    pub fn begin_reading(&mut self) -> (u64, SpaceReading) {
        let request = self.watch.begin();
        let reading = SpaceReading {
            root: self.notes_root.clone(),
            ignore: self.ignore.clone(),
        };
        (request, reading)
    }

    /// Whether the reading that carries `request` is the one the project waits for.
    pub fn is_current(&self, request: u64) -> bool {
        self.watch.is_current(request)
    }

    /// Put a reading in place: the notes' names, and what changed.
    ///
    /// The reading is put in place on the UI thread: the names it found and the changes
    /// they make are the project's. The reading itself is done off that thread, by
    /// `SpaceReading::read`.
    pub fn refresh(&mut self, scan: SpaceScan) -> SpaceChanges {
        let mut changes = SpaceChanges::default();
        let mut seen: Vec<String> = Vec::new();
        let mut added: Vec<Space> = Vec::new();
        let mut subnotes: BTreeMap<String, Vec<Space>> = BTreeMap::new();
        for note in scan.notes {
            if let Some(parent) = note.parent {
                subnotes.entry(parent).or_default().push(Space {
                    name: note.name.unwrap_or_else(|| title_case(&note.slug)),
                    slug: note.slug,
                    path: note.path,
                });
                continue;
            }
            seen.push(note.slug.clone());
            match self.spaces.iter_mut().find(|space| space.slug == note.slug) {
                Some(space) => {
                    // No H1 at all means a truncated write, never a rename to the file stem.
                    if let Some(name) = note.name
                        && name != space.name
                    {
                        space.name = name.clone();
                        changes.renamed.push((note.slug, name));
                    }
                }
                None => {
                    added.push(Space {
                        name: note.name.unwrap_or_else(|| title_case(&note.slug)),
                        slug: note.slug,
                        path: note.path,
                    });
                }
            }
        }
        // An unreadable note is skipped: a known space keeps its name, a new one is not
        // added.
        for slug in scan.unreadable {
            if self.spaces.iter().any(|space| space.slug == slug) {
                seen.push(slug);
            }
        }

        changes.removed = self
            .spaces
            .iter()
            .filter(|space| !seen.iter().any(|slug| slug == &space.slug))
            .map(|space| space.slug.clone())
            .collect();
        self.spaces
            .retain(|space| seen.iter().any(|slug| slug == &space.slug));
        self.spaces.extend(added.iter().cloned());
        changes.added = added;
        for notes in subnotes.values_mut() {
            notes.sort_by_key(|note| note.name.to_lowercase());
        }
        self.subnotes = subnotes.clone();
        changes.subnotes = subnotes;
        // The project changed under a reading in flight: it is dropped when it lands.
        self.watch.invalidate();
        changes
    }

    /// Re-read the root-level Markdown files.
    pub fn rescan(&mut self) -> Result<(), ProjectError> {
        let scan = self.scan()?;
        let mut spaces = Vec::new();
        let mut subnotes: BTreeMap<String, Vec<Space>> = BTreeMap::new();
        for note in scan.notes {
            let name = note.name.unwrap_or_else(|| title_case(&note.slug));
            if let Some(parent) = note.parent {
                subnotes.entry(parent).or_default().push(Space {
                    name,
                    slug: note.slug,
                    path: note.path,
                });
                continue;
            }
            spaces.push(Space {
                name,
                slug: note.slug,
                path: note.path,
            });
        }

        spaces.sort_by_key(|space| space.name.to_lowercase());
        for notes in subnotes.values_mut() {
            notes.sort_by_key(|note| note.name.to_lowercase());
        }
        self.spaces = spaces;
        self.subnotes = subnotes;
        // The project changed under a reading in flight: it is dropped when it lands.
        self.watch.invalidate();
        Ok(())
    }

    /// The spaces, in sidebar order.
    pub fn spaces(&self) -> &[Space] {
        &self.spaces
    }

    /// The Markdown of one space, as it is on disk.
    ///
    /// Only a regular file contained in the project data directory is read; a symlinked
    /// note or one pointing outside is treated as empty.
    pub fn read_space(&self, space: &Space) -> String {
        let root_ok = fs::symlink_metadata(&self.notes_root)
            .map(|meta| meta.file_type().is_dir())
            .unwrap_or(false);
        let regular = fs::symlink_metadata(&space.path)
            .map(|meta| meta.file_type().is_file())
            .unwrap_or(false);
        if !root_ok || !regular {
            return String::new();
        }
        let (Ok(root), Ok(path)) = (self.notes_root.canonicalize(), space.path.canonicalize())
        else {
            return String::new();
        };
        if !path.starts_with(&root) {
            return String::new();
        }
        fs::read_to_string(path).unwrap_or_default()
    }

    /// Create a space named `name` and return it.
    ///
    /// The file is plain Markdown with the first H1; the ULID goes to the project metadata.
    /// A name whose slug is taken gets `-2`, `-3`, …
    pub fn create_space(&mut self, name: &str) -> Result<Space, ProjectError> {
        let name = name.trim();
        let name = if name.is_empty() { "New space" } else { name };
        let base = slugify(name);
        let mut slug = base.clone();
        let mut attempt = 2;
        while self.spaces.iter().any(|space| space.slug == slug)
            || self.notes_root.join(format!("{slug}.md")).exists()
        {
            slug = format!("{base}-{attempt}");
            attempt += 1;
            if attempt > 99 {
                return Err(ProjectError::NoName(base));
            }
        }

        let path = self.notes_root.join(format!("{slug}.md"));
        let body = format!("# {name}\n\n");
        fs::write(&path, body).map_err(|error| ProjectError::Io(path.clone(), error))?;

        let id = ulid::Ulid::generate().to_string();
        self.ids.insert(slug.clone(), id);
        self.save_metadata()?;

        let space = Space {
            name: name.to_owned(),
            slug,
            path,
        };
        self.spaces.push(space.clone());
        self.spaces.sort_by_key(|space| space.name.to_lowercase());
        // The project changed under a reading in flight: it is dropped when it lands.
        self.watch.invalidate();
        Ok(space)
    }

    /// Create a subnote under the master note `master_slug`.
    ///
    /// The file lives in `<data_dir>/<master_slug>/<slug>.md` so subnotes never
    /// become spaces. A name whose slug is taken gets `-2`, `-3`, …
    pub fn create_subnote(&mut self, master_slug: &str, name: &str) -> Result<Space, ProjectError> {
        let name = name.trim();
        let name = if name.is_empty() { "New note" } else { name };
        let dir = self.notes_root.join(master_slug);
        fs::create_dir_all(&dir).map_err(|error| ProjectError::Io(dir.clone(), error))?;
        let base = slugify(name);
        let mut slug = base.clone();
        let mut attempt = 2;
        loop {
            let taken = self
                .subnotes
                .get(master_slug)
                .is_some_and(|notes| notes.iter().any(|note| note.slug == slug))
                || dir.join(format!("{slug}.md")).exists();
            if !taken {
                break;
            }
            slug = format!("{base}-{attempt}");
            attempt += 1;
            if attempt > 99 {
                return Err(ProjectError::NoName(base));
            }
        }
        let path = dir.join(format!("{slug}.md"));
        let body = format!("# {name}\n\n");
        fs::write(&path, body).map_err(|error| ProjectError::Io(path.clone(), error))?;
        let space = Space {
            name: name.to_owned(),
            slug,
            path,
        };
        let notes = self.subnotes.entry(master_slug.to_owned()).or_default();
        notes.push(space.clone());
        notes.sort_by_key(|note| note.name.to_lowercase());
        self.watch.invalidate();
        Ok(space)
    }

    /// Delete a subnote by moving its Markdown file to `.voidterm/trash/`.
    ///
    /// The file is kept rather than removed: a mis-click must not destroy the
    /// project's notes. The master note and its other subnotes stay.
    pub fn delete_subnote(&mut self, master_slug: &str, slug: &str) -> Result<(), ProjectError> {
        let Some(path) = self
            .subnotes
            .get(master_slug)
            .and_then(|notes| notes.iter().find(|note| note.slug == slug))
            .map(|note| note.path.clone())
        else {
            return Ok(());
        };
        if path.exists() {
            let trash = self.data_dir.join(".voidterm").join("trash");
            fs::create_dir_all(&trash).map_err(|error| ProjectError::Io(trash.clone(), error))?;
            let destination = trash.join(format!("{slug}-{}.md", ulid::Ulid::generate()));
            fs::rename(&path, &destination)
                .map_err(|error| ProjectError::Io(path.clone(), error))?;
        }
        if let Some(notes) = self.subnotes.get_mut(master_slug) {
            notes.retain(|note| note.slug != slug);
            if notes.is_empty() {
                self.subnotes.remove(master_slug);
            }
        }
        // The project changed under a reading in flight: it is dropped when it lands.
        self.watch.invalidate();
        Ok(())
    }

    /// Delete a space by moving its Markdown file to `.voidterm/trash/`, then forget its id.
    ///
    /// The file is kept rather than removed: a mis-click must not destroy the project's
    /// notes. A master's subnote folder moves to the trash with it.
    pub fn delete_space(&mut self, slug: &str) -> Result<(), ProjectError> {
        let Some(space) = self.spaces.iter().find(|space| space.slug == slug).cloned() else {
            return Ok(());
        };
        if space.path.exists() {
            let trash = self.data_dir.join(".voidterm").join("trash");
            fs::create_dir_all(&trash).map_err(|error| ProjectError::Io(trash.clone(), error))?;
            let destination = trash.join(format!("{slug}-{}.md", ulid::Ulid::generate()));
            fs::rename(&space.path, &destination)
                .map_err(|error| ProjectError::Io(space.path.clone(), error))?;
        }
        let notes_dir = self.notes_root.join(slug);
        if notes_dir.is_dir() {
            let trash = self.data_dir.join(".voidterm").join("trash");
            fs::create_dir_all(&trash).map_err(|error| ProjectError::Io(trash.clone(), error))?;
            let destination = trash.join(format!("{slug}-{}.subnotes", ulid::Ulid::generate()));
            fs::rename(&notes_dir, &destination)
                .map_err(|error| ProjectError::Io(notes_dir.clone(), error))?;
        }
        self.subnotes.remove(slug);
        self.spaces.retain(|space| space.slug != slug);
        // The project changed under a reading in flight: it is dropped when it lands.
        self.watch.invalidate();
        if self.ids.remove(slug).is_some() {
            self.save_metadata()?;
        }
        Ok(())
    }
}
