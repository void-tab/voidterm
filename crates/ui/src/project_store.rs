//! Where a project's data lives.
//!
//! A project is the directory the user works in — `~/dev/example`, `/tmp/testing`, whatever
//! they are working on. voidterm's own data is not theirs: the notes, the project config and
//! the metadata live in the global projects folder, one folder per project. A user who wants
//! the data beside the work asks for it, and then everything sits in `voidterm/` inside the
//! working directory.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// The folder inside a working directory that holds the project's data.
pub const DATA_FOLDER: &str = "voidterm";
/// The file inside the global projects folder that remembers the projects.
const REGISTRY_FILE: &str = "registry.toml";

/// One project in the global folder: where its data lives, and what it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectEntry {
    /// The folder holding the project's data.
    pub data_dir: PathBuf,
    /// The directory the user works in.
    pub work_dir: PathBuf,
}

/// The global projects folder.
#[derive(Clone, Debug)]
pub struct ProjectStore {
    root: PathBuf,
}

/// The projects in the global folder, and the working directory each one belongs to.
#[derive(Debug, Default, Deserialize, Serialize)]
struct Registry {
    #[serde(default)]
    projects: BTreeMap<String, PathBuf>,
    /// Working directories the user archived: kept registered, hidden from the active
    /// Projects list, and listed under Archived in the workspace switcher.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    archived: Vec<PathBuf>,
    /// Working directories whose owner explicitly opted to keep the project's data in
    /// `<work_dir>/voidterm`. Stored in the user's projects folder, never in the repository,
    /// so a cloned repository cannot make its own `voidterm/` directory trusted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    inside: Vec<PathBuf>,
}

/// Whether `path` is a real directory (not a symlink to one).
fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_dir())
        .unwrap_or(false)
}

/// Whether two paths name the same directory, following symlinks when both exist.
fn same_project(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// `path` made absolute when it exists, so the registry stores one spelling per project.
fn normalize_project(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Move a directory to a new place, falling back to a copy across filesystems.
fn move_dir(from: &Path, to: &Path) -> io::Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    copy_dir(from, to)?;
    fs::remove_dir_all(from)
}

fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&source, &target)?;
        } else {
            fs::copy(&source, &target)?;
        }
    }
    Ok(())
}

impl ProjectStore {
    /// The global projects folder.
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    /// The folder holding the data for `work_dir`.
    ///
    /// The user asked for the data inside the working directory: `voidterm/` there wins.
    /// A working directory inside the global folder keeps its data with it. Every other
    /// working directory gets a folder in the global projects folder, named after it.
    pub fn data_dir(&self, work_dir: &Path) -> PathBuf {
        let registry = self.registry();
        let inside = work_dir.join(DATA_FOLDER);
        if registry
            .inside
            .iter()
            .any(|path| same_project(path, work_dir))
            && is_real_dir(&inside)
        {
            return inside;
        }
        for (key, dir) in &registry.projects {
            if dir == work_dir {
                return self.root.join(key);
            }
        }
        self.root.join(self.free_key(work_dir, &registry))
    }

    /// Whether `work_dir` has a project: data in the global folder, or data the user kept
    /// inside the working directory.
    pub fn has_project(&self, work_dir: &Path) -> bool {
        let registry = self.registry();
        if registry
            .inside
            .iter()
            .any(|path| same_project(path, work_dir))
            && is_real_dir(&work_dir.join(DATA_FOLDER))
        {
            return true;
        }
        registry.projects.values().any(|dir| dir == work_dir)
    }

    /// Remember the project for `work_dir`, and return its data folder.
    ///
    /// The mapping is written the first time the project is opened; an existing one is
    /// left as it is.
    pub fn claim(&self, work_dir: &Path) -> PathBuf {
        let mut registry = self.registry();
        let inside = work_dir.join(DATA_FOLDER);
        if registry
            .inside
            .iter()
            .any(|path| same_project(path, work_dir))
            && is_real_dir(&inside)
        {
            return inside;
        }
        let key = match registry
            .projects
            .iter()
            .find(|(_, dir)| *dir == work_dir)
            .map(|(key, _)| key.clone())
        {
            Some(key) => key,
            None => {
                let key = self.free_key(work_dir, &registry);
                registry
                    .projects
                    .insert(key.clone(), work_dir.to_path_buf());
                if let Err(error) = self.write_registry(&registry) {
                    tracing::error!(%error, "projects: could not write the registry");
                }
                key
            }
        };
        self.root.join(key)
    }

    /// Explicitly opt `work_dir` into keeping its project data in `<work_dir>/voidterm`.
    ///
    /// The opt-in is recorded in the user's projects folder (outside the repository). The
    /// directory must be a real directory, never a symlink.
    pub fn opt_in_inside(&self, work_dir: &Path) -> io::Result<PathBuf> {
        let inside = work_dir.join(DATA_FOLDER);
        match fs::symlink_metadata(&inside) {
            Ok(meta) if meta.file_type().is_dir() => {}
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the project data path is not a real directory",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&inside)?;
            }
            Err(error) => return Err(error),
        }
        let mut registry = self.registry();
        let root = normalize_project(work_dir);
        if !registry.inside.iter().any(|path| same_project(path, &root)) {
            registry.inside.push(root);
            self.write_registry(&registry)?;
        }
        Ok(inside)
    }

    /// The projects in the global folder, with the working directory each one belongs to.
    pub fn projects(&self) -> Vec<ProjectEntry> {
        self.registry()
            .projects
            .iter()
            .map(|(key, work_dir)| ProjectEntry {
                data_dir: self.root.join(key),
                work_dir: work_dir.clone(),
            })
            .collect()
    }

    /// Hide `work_dir` from the switcher's active Projects list, keeping its data and its
    /// place in the registry.
    pub fn archive(&self, work_dir: &Path) -> io::Result<()> {
        let root = normalize_project(work_dir);
        let mut registry = self.registry();
        if registry
            .archived
            .iter()
            .any(|path| same_project(path, &root))
        {
            return Ok(());
        }
        registry.archived.push(root);
        self.write_registry(&registry)
    }

    /// Put an archived project back in the active Projects list.
    pub fn unarchive(&self, work_dir: &Path) -> io::Result<()> {
        let mut registry = self.registry();
        let before = registry.archived.len();
        registry
            .archived
            .retain(|path| !same_project(path, work_dir));
        if registry.archived.len() == before {
            return Ok(());
        }
        self.write_registry(&registry)
    }

    /// Whether `work_dir` is archived.
    pub fn is_archived(&self, work_dir: &Path) -> bool {
        self.registry()
            .archived
            .iter()
            .any(|path| same_project(path, work_dir))
    }

    /// The archived working directories.
    pub fn archived(&self) -> Vec<PathBuf> {
        self.registry().archived
    }

    /// Forget `work_dir` as a project and move its voidterm data folder to `.trash/` in
    /// the projects folder.
    ///
    /// The working directory itself is never touched: a project whose data lives in the
    /// folder itself (a working directory inside the projects folder) is only forgotten.
    pub fn delete(&self, work_dir: &Path) -> io::Result<()> {
        let mut registry = self.registry();
        let mut changed = false;
        let key = registry
            .projects
            .iter()
            .find(|(_, dir)| same_project(dir, work_dir))
            .map(|(key, _)| key.clone());
        let inside = work_dir.join(DATA_FOLDER);
        let opted_inside = registry
            .inside
            .iter()
            .any(|path| same_project(path, work_dir))
            && is_real_dir(&inside);
        let data_dir = if opted_inside {
            Some(inside)
        } else {
            key.as_ref().map(|key| self.root.join(key))
        };
        if let Some(key) = key {
            registry.projects.remove(&key);
            changed = true;
        }
        let archived_before = registry.archived.len();
        registry
            .archived
            .retain(|path| !same_project(path, work_dir));
        if registry.archived.len() != archived_before {
            changed = true;
        }
        let inside_before = registry.inside.len();
        registry.inside.retain(|path| !same_project(path, work_dir));
        if registry.inside.len() != inside_before {
            changed = true;
        }
        if let Some(data_dir) = data_dir {
            let data_key = normalize_project(&data_dir);
            let work_key = normalize_project(work_dir);
            if data_key.is_dir()
                && !same_project(&data_key, &work_key)
                && !work_key.starts_with(&data_key)
            {
                self.move_to_trash(&data_key)?;
            }
        }
        if changed {
            self.write_registry(&registry)?;
        }
        Ok(())
    }

    /// Move a project's data folder under `<projects_dir>/.trash/`, keeping it recoverable.
    fn move_to_trash(&self, data_dir: &Path) -> io::Result<()> {
        let trash = self.root.join(".trash");
        fs::create_dir_all(&trash)?;
        let name = data_dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "project".to_owned());
        let destination = trash.join(format!("{name}-{}", ulid::Ulid::generate()));
        move_dir(data_dir, &destination)
    }

    /// A name for the data folder of `work_dir` that no other project holds.
    ///
    /// The project's own name, unless another project holds it. A folder that is the
    /// working directory itself is free: that project keeps its data where it is.
    fn free_key(&self, work_dir: &Path, registry: &Registry) -> String {
        let name = work_dir
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "project".to_owned());
        if self.key_is_free(&name, work_dir, registry) {
            return name;
        }
        let mut attempt = 2;
        loop {
            let candidate = format!("{name}-{attempt}");
            if self.key_is_free(&candidate, work_dir, registry) {
                return candidate;
            }
            attempt += 1;
        }
    }

    /// Whether the data folder `key` names is free for `work_dir`.
    fn key_is_free(&self, key: &str, work_dir: &Path, registry: &Registry) -> bool {
        if registry.projects.contains_key(key) {
            return false;
        }
        let folder = self.root.join(key);
        !folder.is_dir() || folder == work_dir
    }

    /// The registry, or an empty one when it is missing or unreadable.
    fn registry(&self) -> Registry {
        let path = self.root.join(REGISTRY_FILE);
        fs::read_to_string(&path)
            .ok()
            .and_then(|text| toml::from_str::<Registry>(&text).ok())
            .unwrap_or_default()
    }

    /// Write the registry, so the next run finds the project again.
    fn write_registry(&self, registry: &Registry) -> io::Result<()> {
        let path = self.root.join(REGISTRY_FILE);
        if let Some(parent) = path.parent()
            && !parent.is_dir()
        {
            fs::create_dir_all(parent)?;
        }
        let text = toml::to_string(registry).map_err(io::Error::other)?;
        fs::write(&path, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("voidterm-store-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("projects folder");
        dir
    }

    #[test]
    fn a_project_gets_a_folder_in_the_projects_folder() {
        let root = temp_store("data-dir");
        let store = ProjectStore::new(&root);
        let work = std::env::temp_dir().join("voidterm-store-work-acme");
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(&work).expect("working directory");

        let data_dir = store.data_dir(&work);
        assert_eq!(data_dir, root.join("voidterm-store-work-acme"));
        assert!(!store.has_project(&work));

        // Claiming it remembers the project.
        assert_eq!(store.claim(&work), data_dir);
        assert!(store.has_project(&work));
        assert_eq!(store.data_dir(&work), data_dir);
        let _ = fs::remove_dir_all(&work);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn two_projects_with_one_name_get_two_folders() {
        let root = temp_store("collision");
        let store = ProjectStore::new(&root);
        let first = std::env::temp_dir().join("voidterm-store-collide/main");
        let second = std::env::temp_dir().join("voidterm-store-other/main");
        let _ = fs::remove_dir_all(&first);
        let _ = fs::remove_dir_all(&second);
        fs::create_dir_all(&first).expect("working directory");
        fs::create_dir_all(&second).expect("working directory");

        let first_dir = store.claim(&first);
        let second_dir = store.claim(&second);
        assert_ne!(first_dir, second_dir);
        assert_eq!(first_dir, root.join("main"));
        assert_eq!(second_dir, root.join("main-2"));
        assert_eq!(store.projects().len(), 2);
        let _ = fs::remove_dir_all(&first);
        let _ = fs::remove_dir_all(&second);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn data_inside_the_working_directory_requires_an_external_opt_in() {
        let root = temp_store("inside");
        let store = ProjectStore::new(&root);
        let work = std::env::temp_dir().join("voidterm-store-inside-work");
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(work.join(DATA_FOLDER)).expect("data folder");

        // A repository-supplied voidterm/ directory is not project data on its own.
        assert_ne!(store.data_dir(&work), work.join(DATA_FOLDER));
        assert!(!store.has_project(&work));

        // The user's opt-in lives in the projects folder, outside the repository.
        assert_eq!(
            store.opt_in_inside(&work).expect("opt in"),
            work.join(DATA_FOLDER)
        );
        assert_eq!(store.data_dir(&work), work.join(DATA_FOLDER));
        assert!(store.has_project(&work));
        let _ = fs::remove_dir_all(&work);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_symlinked_data_folder_cannot_be_opted_into() {
        let root = temp_store("inside-symlink");
        let store = ProjectStore::new(&root);
        let work = std::env::temp_dir().join("voidterm-store-inside-link-work");
        let target = std::env::temp_dir().join("voidterm-store-inside-link-target");
        let _ = fs::remove_dir_all(&work);
        let _ = fs::remove_dir_all(&target);
        fs::create_dir_all(&work).expect("working directory");
        fs::create_dir_all(&target).expect("target");
        std::os::unix::fs::symlink(&target, work.join(DATA_FOLDER)).expect("symlink");

        assert!(store.opt_in_inside(&work).is_err());
        assert!(!store.has_project(&work));
        assert_ne!(store.data_dir(&work), work.join(DATA_FOLDER));
        let _ = fs::remove_dir_all(&work);
        let _ = fs::remove_dir_all(&target);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_working_directory_inside_the_projects_folder_keeps_its_data() {
        let root = temp_store("nested");
        let store = ProjectStore::new(&root);
        let work = root.join("engagement");
        fs::create_dir_all(&work).expect("working directory");

        // The data folder is named after the project, so it is the working directory.
        assert_eq!(store.data_dir(&work), root.join("engagement"));
        assert_eq!(store.claim(&work), root.join("engagement"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn archiving_a_project_persists_and_unarchiving_restores_it() {
        let root = temp_store("archive");
        let store = ProjectStore::new(&root);
        let work =
            std::env::temp_dir().join(format!("voidterm-store-archive-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(&work).expect("working directory");
        store.claim(&work);

        store.archive(&work).expect("archive");
        assert!(store.is_archived(&work));
        assert_eq!(
            store.archived(),
            vec![work.canonicalize().expect("canonical")]
        );
        assert_eq!(
            store.projects().len(),
            1,
            "archiving removed the project's data record"
        );
        let reopened = ProjectStore::new(&root);
        assert!(
            reopened.is_archived(&work),
            "the archived flag did not survive a fresh store"
        );

        reopened.unarchive(&work).expect("unarchive");
        assert!(!reopened.is_archived(&work));
        assert!(reopened.archived().is_empty());
        assert!(!ProjectStore::new(&root).is_archived(&work));

        let _ = fs::remove_dir_all(&work);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deleting_a_project_moves_its_data_to_trash_and_keeps_the_working_folder() {
        let root = temp_store("delete");
        let store = ProjectStore::new(&root);
        let work =
            std::env::temp_dir().join(format!("voidterm-store-delete-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(&work).expect("working directory");
        let data_dir = store.claim(&work);
        fs::create_dir_all(&data_dir).expect("data folder");
        fs::write(data_dir.join("note.md"), "# Note\n").expect("note");
        store.archive(&work).expect("archive");

        store.delete(&work).expect("delete");
        assert!(work.is_dir(), "delete removed the working directory");
        assert!(!data_dir.exists(), "the data folder was not moved out");
        assert!(!store.has_project(&work));
        assert!(store.projects().is_empty());
        assert!(!store.is_archived(&work), "delete kept the archived flag");
        let trash = root.join(".trash");
        let trashed: Vec<PathBuf> = fs::read_dir(&trash)
            .expect("trash folder")
            .map(|entry| entry.expect("trash entry").path())
            .collect();
        assert_eq!(trashed.len(), 1, "expected one trashed data folder");
        assert!(
            trashed[0].join("note.md").is_file(),
            "the trashed data folder lost its note"
        );

        let _ = fs::remove_dir_all(&work);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deleting_a_project_never_removes_the_working_folder_itself() {
        let root = temp_store("delete-nested");
        let store = ProjectStore::new(&root);
        let work = root.join("engagement");
        fs::create_dir_all(work.join(".voidterm")).expect("project folder");
        fs::write(work.join("note.md"), "# Note\n").expect("note");
        store.claim(&work);

        store.delete(&work).expect("delete");
        assert!(
            work.is_dir(),
            "delete removed a working folder inside the projects folder"
        );
        assert!(
            work.join("note.md").is_file(),
            "delete removed the user's files"
        );
        assert!(
            store.projects().is_empty(),
            "delete kept the registry entry"
        );
        assert!(!store.is_archived(&work));
        assert!(
            !root.join(".trash").exists(),
            "there was no data folder of its own to trash"
        );

        let _ = fs::remove_dir_all(&root);
    }
}
