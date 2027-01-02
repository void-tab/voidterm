//! Projects and spaces: a directory, and root-level Markdown files inside it.
//!
//! A space is discovered from the project root, takes its name from the first H1, and uses
//! the slug as its file name.

use std::{collections::BTreeMap, io, path::PathBuf};

use serde::{Deserialize, Serialize};

mod scan;
mod spaces;
mod store;
#[cfg(test)]
mod tests;
mod text;

use scan::Watch;

pub use text::slugify;
pub(crate) use text::{compose_space_text, split_space_text};

/// The default `spaces_ignore`.
const DEFAULT_IGNORE: &[&str] = &["README.md"];
/// Where a space's identity lives: project metadata, never the Markdown.
const METADATA_FILE: &str = "spaces.toml";
/// The project config, in the project's data folder.
const CONFIG_FILE: &str = "voidterm.toml";

/// Why a project could not be opened or changed.
#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("{0}: {1}")]
    Io(PathBuf, #[source] io::Error),
    #[error("{path}: {source}")]
    Config {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("{} is not a directory", .0.display())]
    NotADirectory(PathBuf),
    #[error("{} is not a project", .0.display())]
    NotAProject(PathBuf),
    #[error("no space named {0:?} left to create")]
    NoName(String),
}

/// One documentation category: a Markdown file at the project root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Space {
    /// The first H1, or the title-cased file stem when there is none.
    pub name: String,
    /// The file stem.
    pub slug: String,
    pub path: PathBuf,
}

/// What changed on disk since the last look.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SpaceChanges {
    /// (slug, new name) for a known space whose name on disk now differs.
    pub renamed: Vec<(String, String)>,
    /// Root-level Markdown files that appeared since the last look.
    pub added: Vec<Space>,
    /// Slugs whose file is gone.
    pub removed: Vec<String>,
    /// Every subnote of every master space, keyed by the master's slug.
    pub subnotes: BTreeMap<String, Vec<Space>>,
}

/// One note read off the disk: the file, and the heading in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScannedNote {
    /// The file stem: the note's slug.
    pub slug: String,
    /// The note's file.
    pub path: PathBuf,
    /// The note's first H1, when it has one.
    ///
    /// A note without one keeps the name it had.
    pub name: Option<String>,
    /// The master note that owns this subnote; `None` for a master.
    pub parent: Option<String>,
}

/// What a scan of the project's notes found.
///
/// The scan is the work: the notes are read off the UI thread, and what they say is
/// put in place on the UI thread.
#[derive(Debug, Default)]
pub struct SpaceScan {
    /// The notes that were read.
    pub notes: Vec<ScannedNote>,
    /// The notes that could not be read, by slug.
    ///
    /// A note that cannot be read is not gone: it keeps the name it had.
    pub unreadable: Vec<String>,
}

/// What a reading of the project's notes needs to read them.
#[derive(Clone, Debug)]
pub struct SpaceReading {
    /// The directory the notes live in.
    root: PathBuf,
    /// The file names the project ignores.
    ignore: Vec<String>,
}

/// A terminal-only space rooted at a directory, saved in `.voidterm/spaces.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct PathSpace {
    /// The sidebar name at the time it was saved.
    #[serde(default)]
    pub name: String,
    pub root: PathBuf,
}

/// Project startup profile, from `[startup]` in `voidterm.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct StartupConfig {
    /// The named layout to apply when the project opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
    /// A command run once in the startup terminal tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The working directory of the startup terminal tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// Extra environment variables for the project's terminals.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Whether the restored tabs start in the shared-input selection.
    #[serde(default)]
    pub shared: bool,
}

/// Where a project's working tree lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectOrigin {
    /// A directory on the local machine.
    Local,
    /// A remote directory mirrored into the local cache.
    Remote {
        remote: crate::ssh::RemoteId,
        remote_root: String,
        mirror_root: PathBuf,
    },
}

/// One project: the directory the user works in, and the folder holding voidterm's data.
#[derive(Clone, Debug)]
pub struct Project {
    /// The directory the user works in. That is the project.
    pub root: PathBuf,
    /// Where voidterm keeps the project's data: the config, metadata, and local state.
    ///
    /// The global projects folder by default; `voidterm/` inside the working directory when
    /// the user asks for the data to sit beside the work.
    pub data_dir: PathBuf,
    /// Where the project's Markdown notes live: `data_dir` locally, the mirror root for
    /// a remote project whose notes are working-tree files.
    notes_root: PathBuf,
    /// Whether the working tree is local or a remote mirror.
    pub origin: ProjectOrigin,
    pub name: String,
    ignore: Vec<String>,
    spaces: Vec<Space>,
    /// Subnotes owned by master notes, keyed by the master's slug.
    subnotes: BTreeMap<String, Vec<Space>>,
    /// Space slug → ULID, stored in `.voidterm/spaces.toml`.
    ids: BTreeMap<String, String>,
    /// Terminal-only spaces, in sidebar order, stored beside the ids.
    path_spaces: Vec<PathSpace>,
    /// What the window remembers about this project, stored beside the ids.
    ui: UiState,
    /// The project's startup profile from `voidterm.toml`.
    startup: StartupConfig,
    /// The watcher: the reading of the notes it is waiting for.
    watch: Watch,
}

#[derive(Deserialize, Default)]
struct ConfigFile {
    #[serde(default)]
    project: ProjectSection,
    #[serde(default)]
    startup: StartupConfig,
}

#[derive(Deserialize, Default)]
struct ProjectSection {
    name: Option<String>,
    spaces_ignore: Option<Vec<String>>,
}

/// `.voidterm/spaces.toml`.
#[derive(Deserialize, Serialize, Default)]
struct MetadataFile {
    #[serde(default)]
    spaces: BTreeMap<String, String>,
    /// Omitted while empty, so older metadata files stay as they were.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    path_spaces: Vec<PathSpace>,
    /// The window's state for this project.
    #[serde(default, skip_serializing_if = "UiState::is_empty")]
    ui: UiState,
}

/// What the window remembers about this project, in `.voidterm/spaces.toml`.
///
/// The file tree's fold is the window's own business, not the project's, so it lives in the
/// project's state file rather than in the user's `voidterm.toml`.
#[derive(Deserialize, Serialize, Default, Clone, Debug)]
struct UiState {
    /// Whether the sidebar's file tree is folded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    files_collapsed: Option<bool>,
    /// Whether the sidebar's file tree shows hidden files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    files_show_hidden: Option<bool>,
    /// Whether the sidebar's file tree shows gitignored files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    files_show_ignored: Option<bool>,
    /// The directories the file tree had open, by root.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    files_expanded: BTreeMap<String, Vec<String>>,
    /// Layouts whose startup commands the user has approved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    trusted_layouts: Vec<String>,
}

impl UiState {
    fn is_empty(&self) -> bool {
        self.files_collapsed.is_none()
            && self.files_show_hidden.is_none()
            && self.files_show_ignored.is_none()
            && self.files_expanded.is_empty()
            && self.trusted_layouts.is_empty()
    }
}
