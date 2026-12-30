//! The session file format: its version, types, and atomic writes.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::*;

/// The session format this build writes and reads. A file with another version is ignored.
pub(in crate::workspace) const SESSION_VERSION: u32 = 1;

/// What the window remembered about itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(in crate::workspace) struct SessionFile {
    /// [`SESSION_VERSION`] when this file was written.
    pub(in crate::workspace) version: u32,
    /// The project root, or the working directory in terminal mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::workspace) root: Option<PathBuf>,
    /// Whether the sidebar was showing.
    #[serde(default)]
    pub(in crate::workspace) sidebar: bool,
    /// The space that was active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::workspace) active: Option<SpaceId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(in crate::workspace) spaces: Vec<SessionSpace>,
}

/// One space and its tabs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(in crate::workspace) struct SessionSpace {
    /// The index of the space's active tab.
    #[serde(default)]
    pub(in crate::workspace) active: usize,
    /// The space's identity: the key the session file names it by.
    pub(in crate::workspace) key: SpaceId,
    /// A path space's chosen sidebar name, when it differs from its directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::workspace) name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(in crate::workspace) tabs: Vec<SessionTab>,
}

/// One tab: its split tree, and the pane that held the keyboard when the tab was left.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(in crate::workspace) struct SessionTab {
    /// Child indices (0 = first, 1 = second) from the tab's root to the focused leaf.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::workspace) focus: Option<Vec<usize>>,
    pub(in crate::workspace) root: SessionNode,
    /// A command run in this tab's terminal after a layout is applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::workspace) startup: Option<String>,
    /// Extra environment variables for this tab's terminals.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(in crate::workspace) env: BTreeMap<String, String>,
    /// The working directory for this tab's terminals without their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::workspace) cwd: Option<PathBuf>,
    /// Whether this tab's terminal panes start in the shared-input selection.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(in crate::workspace) shared: bool,
    /// Whether commands finishing in this tab notify the user.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(in crate::workspace) notify_on_finish: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// One pane, or a split of two.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub(in crate::workspace) enum SessionNode {
    /// A shell: where it started, and the title the user gave it.
    Terminal {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// The space's Markdown note.
    Document,
    /// A file open in the editor.
    Code { path: PathBuf },
    /// A plugin's view.
    Plugin {
        plugin: PluginId,
        pane: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    Split {
        axis: SessionAxis,
        /// Share of the first child, 0.0–1.0.
        ratio: f32,
        first: Box<SessionNode>,
        second: Box<SessionNode>,
    },
}

/// Write `text` to `path` through a temporary file, so a crash leaves either the old session
/// or the new one and never half of either.
pub(in crate::workspace) fn write_session(path: &Path, text: &str) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("the session path has no directory"))?;
    fs::create_dir_all(dir)?;
    let options = fsutil::AtomicOptions::new().sync_all();
    fsutil::write_atomic(path, text.as_bytes(), &options)
}
