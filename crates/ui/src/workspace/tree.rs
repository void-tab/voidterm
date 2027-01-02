//! The file tree in the sidebar: the directory the focused space points at, and what is open
//! under it.
//!
//! The tree's state, and the watcher that reads the disk, live in `state`. The reading that
//! walks the directories lives in `scan`. What the user does to the tree lives in `actions`
//! (opening rows, showing or hiding the section, deleting an entry) and `prompt` (naming a
//! new entry or renaming an existing one), with the checks both share in `helpers`.

use super::*;

use std::collections::HashSet;
use std::fs;

use super::files::file_name;
use super::overlays::{Modal, modal};
use crate::primitives;
use crate::settings::display_path;
mod actions;
mod helpers;
mod prompt;
mod state;

pub(in crate::workspace) use self::prompt::{TreePrompt, TreePromptKind};
pub(in crate::workspace) use self::state::{FileTree, TreeClipboard};
pub(in crate::workspace) use workspace_fs::{TreeReading, TreeRow, TreeScan, TreeScanner};
