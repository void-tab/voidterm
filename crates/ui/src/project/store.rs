//! Project metadata persistence and cached project openings.

use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, MutexGuard},
};

use super::{
    METADATA_FILE, MetadataFile, PathSpace, Project, ProjectError, ProjectOrigin, StartupConfig,
    UiState,
    scan::Watch,
    text::{has_legacy_frontmatter, migrate_frontmatter},
};

/// How many live projects keep their last reading for switch-backs.
const PROJECT_CACHE_LIMIT: usize = 32;

/// A project reading and the config/metadata bytes it was made from.
#[derive(Clone)]
struct CachedProject {
    root: PathBuf,
    config: Option<Vec<u8>>,
    metadata: Option<Vec<u8>>,
    project: Project,
}

/// The last reading of the projects opened in this process, by data directory.
static PROJECT_CACHE: LazyLock<Mutex<HashMap<PathBuf, CachedProject>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn project_cache() -> MutexGuard<'static, HashMap<PathBuf, CachedProject>> {
    PROJECT_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Project {
    /// Open a project, reusing the last reading while its config and metadata are unchanged.
    ///
    /// A project that is live in this process keeps its spaces; switching back to it must
    /// not read every note's heading again just to find names its watcher already keeps
    /// current. A changed `voidterm.toml` or `spaces.toml` (another window, the settings
    /// dialog, a hand edit) invalidates the entry and reads the project anew.
    pub fn open_cached(work_dir: &Path, data_dir: &Path) -> Result<Self, ProjectError> {
        let root = work_dir
            .canonicalize()
            .map_err(|error| ProjectError::Io(work_dir.to_path_buf(), error))?;
        if !root.is_dir() {
            return Err(ProjectError::NotADirectory(root));
        }
        let data_dir = match data_dir.canonicalize() {
            Ok(path) => path,
            Err(_) => data_dir.to_path_buf(),
        };
        let config_path = data_dir.join(super::CONFIG_FILE);
        let metadata_path = data_dir.join(".voidterm").join(METADATA_FILE);
        let config = fs::read(&config_path).ok();
        let metadata = fs::read(&metadata_path).ok();
        {
            let cache = project_cache();
            if let Some(entry) = cache.get(&data_dir)
                && entry.root == root
                && entry.config == config
                && entry.metadata == metadata
            {
                let mut project = entry.project.clone();
                project.watch = Watch::default();
                return Ok(project);
            }
        }
        let project = Self::open(work_dir, &data_dir)?;
        let config = fs::read(&config_path).ok();
        let metadata = fs::read(&metadata_path).ok();
        let entry = CachedProject {
            root: project.root.clone(),
            config,
            metadata,
            project: project.clone(),
        };
        let mut cache = project_cache();
        // The cache is for switch-backs, not a second store: keep it bounded.
        if !cache.contains_key(&data_dir) && cache.len() >= PROJECT_CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(data_dir, entry);
        Ok(project)
    }

    /// Load `.voidterm/spaces.toml` and move any identity out of the Markdown files.
    ///
    /// Older spaces carry `id`/`created` in YAML frontmatter. The id moves into the project
    /// metadata, `created` is dropped, and other frontmatter keys (an Obsidian vault's tags,
    /// say) are left untouched.
    pub(super) fn load_metadata(&mut self) -> Result<(), ProjectError> {
        let meta_path = self.data_dir.join(".voidterm").join(METADATA_FILE);
        let metadata = fs::read_to_string(&meta_path)
            .ok()
            .and_then(|text| toml::from_str::<MetadataFile>(&text).ok())
            .unwrap_or_default();
        let mut ids = metadata.spaces;
        let path_spaces = metadata.path_spaces;
        let ui = metadata.ui;
        let mut dirty = !meta_path.exists() && !ids.is_empty();

        for space in &self.spaces {
            // Only a note that still carries the old frontmatter fields is read whole:
            // every other note has been migrated already or never had them.
            if !has_legacy_frontmatter(&space.path).unwrap_or(false) {
                continue;
            }
            let Ok(text) = fs::read_to_string(&space.path) else {
                continue;
            };
            let (id, migrated) = migrate_frontmatter(&text);
            if let Some(id) = id
                && ids.insert(space.slug.clone(), id).is_none()
            {
                dirty = true;
            }
            if migrated != text {
                fs::write(&space.path, migrated)
                    .map_err(|error| ProjectError::Io(space.path.clone(), error))?;
                dirty = true;
            }
        }

        self.ids = ids;
        self.path_spaces = path_spaces;
        self.ui = ui;
        if dirty {
            self.save_metadata()?;
        }
        Ok(())
    }

    /// The project's origin: local or a remote mirror.
    pub fn origin(&self) -> &ProjectOrigin {
        &self.origin
    }

    /// The remote identity, remote root and mirror root when this is a remote project.
    pub fn remote_origin(&self) -> Option<(&crate::ssh::RemoteId, &str, &PathBuf)> {
        match &self.origin {
            ProjectOrigin::Remote {
                remote,
                remote_root,
                mirror_root,
            } => Some((remote, remote_root, mirror_root)),
            ProjectOrigin::Local => None,
        }
    }

    /// The root-level notes directory.
    pub(crate) fn notes_root(&self) -> &PathBuf {
        &self.notes_root
    }

    /// The identity baked into a space's metadata, when it has one.
    pub fn space_id(&self, slug: &str) -> Option<&str> {
        self.ids.get(slug).map(String::as_str)
    }

    /// Terminal-only spaces saved for this project, in sidebar order.
    pub fn path_spaces(&self) -> &[PathSpace] {
        &self.path_spaces
    }

    /// Replace the saved path spaces. Path spaces are window state, not files, so every
    /// change in the window is mirrored here.
    pub fn set_path_spaces(&mut self, path_spaces: Vec<PathSpace>) -> Result<(), ProjectError> {
        self.path_spaces = path_spaces;
        self.save_metadata()
    }

    pub(super) fn save_metadata(&self) -> Result<(), ProjectError> {
        write_metadata(&self.data_dir, &self.ids, &self.path_spaces, &self.ui)
    }

    /// The project's startup profile from `voidterm.toml`.
    pub fn startup(&self) -> &StartupConfig {
        &self.startup
    }

    /// Whether the layout `name` may run its startup commands without asking again.
    pub fn is_layout_trusted(&self, name: &str) -> bool {
        self.ui
            .trusted_layouts
            .iter()
            .any(|trusted| trusted == name)
    }

    /// Remember that the user approved `name`'s commands.
    pub fn trust_layout(&mut self, name: &str) -> Result<(), ProjectError> {
        if !self.is_layout_trusted(name) {
            self.ui.trusted_layouts.push(name.to_owned());
            self.save_metadata()?;
        }
        Ok(())
    }

    /// Whether the sidebar's file tree is folded for this project.
    pub fn files_collapsed(&self) -> bool {
        self.ui.files_collapsed.unwrap_or(true)
    }

    /// Remember whether the sidebar's file tree is folded.
    pub fn set_files_collapsed(&mut self, collapsed: bool) -> Result<(), ProjectError> {
        if self.ui.files_collapsed == Some(collapsed) {
            return Ok(());
        }
        self.ui.files_collapsed = Some(collapsed);
        self.save_metadata()
    }

    /// Whether the sidebar's file tree shows hidden files for this project.
    pub fn files_show_hidden(&self) -> bool {
        self.ui.files_show_hidden.unwrap_or(false)
    }

    /// Remember whether the sidebar's file tree shows hidden files.
    pub fn set_files_show_hidden(&mut self, show: bool) -> Result<(), ProjectError> {
        if self.ui.files_show_hidden == Some(show) {
            return Ok(());
        }
        self.ui.files_show_hidden = Some(show);
        self.save_metadata()
    }

    /// Whether the sidebar's file tree shows gitignored files for this project.
    pub fn files_show_ignored(&self) -> bool {
        self.ui.files_show_ignored.unwrap_or(false)
    }

    /// Remember whether the sidebar's file tree shows gitignored files.
    pub fn set_files_show_ignored(&mut self, show: bool) -> Result<(), ProjectError> {
        if self.ui.files_show_ignored == Some(show) {
            return Ok(());
        }
        self.ui.files_show_ignored = Some(show);
        self.save_metadata()
    }

    /// The directories the file tree had open, by root.
    pub fn files_expanded_roots(&self) -> Vec<(PathBuf, Vec<PathBuf>)> {
        self.ui
            .files_expanded
            .iter()
            .map(|(root, paths)| {
                (
                    PathBuf::from(root),
                    paths.iter().map(PathBuf::from).collect(),
                )
            })
            .collect()
    }

    /// Remember the directories the file tree has open.
    pub fn set_files_expanded_roots(
        &mut self,
        roots: Vec<(PathBuf, Vec<PathBuf>)>,
    ) -> Result<(), ProjectError> {
        let next: BTreeMap<String, Vec<String>> = roots
            .into_iter()
            .filter(|(_, paths)| !paths.is_empty())
            .map(|(root, paths)| {
                (
                    root.to_string_lossy().into_owned(),
                    paths
                        .into_iter()
                        .map(|path| path.to_string_lossy().into_owned())
                        .collect(),
                )
            })
            .collect();
        if self.ui.files_expanded == next {
            return Ok(());
        }
        self.ui.files_expanded = next;
        self.save_metadata()
    }

    /// Where ANSI snippets referenced by code fences live.
    pub fn snippets_dir(&self) -> PathBuf {
        self.data_dir.join(".voidterm").join("snippets")
    }
}

/// Write `.voidterm/spaces.toml`.
fn write_metadata(
    root: &Path,
    ids: &BTreeMap<String, String>,
    path_spaces: &[PathSpace],
    ui: &UiState,
) -> Result<(), ProjectError> {
    let path = root.join(".voidterm").join(METADATA_FILE);
    let metadata = MetadataFile {
        spaces: ids.clone(),
        path_spaces: path_spaces.to_vec(),
        ui: ui.clone(),
    };
    let text = toml::to_string(&metadata)
        .map_err(|error| ProjectError::Io(path.clone(), io::Error::other(error)))?;
    fs::write(&path, text).map_err(|error| ProjectError::Io(path, error))
}
