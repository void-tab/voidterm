//! Working-tree reads shared by the local window and the remote agent daemon.
//!
//! Tree walking, ignore matching, binary probing, workspace search and git status parsing
//! live here so local and remote behaviour cannot drift: the UI runs these on local
//! paths, the daemon runs the same code on the remote host.

mod files;
mod git;
mod media;
mod scan;
mod search;
mod stamp;

pub use files::{FileEntry, is_binary, is_binary_bytes, read_directory};
pub use git::{
    GitInfo, parse_status, read_branch, read_branches, read_git_changes, read_git_info,
    repository_root,
};
pub use media::{MediaKind, is_media_file, media_kind};
pub use scan::{TreeReading, TreeRow, TreeScan, TreeScanner};
pub use search::{
    SEARCH_LIMIT, SearchHit, SearchOutcome, fallback_search, search_root, search_root_cancellable,
};
pub use stamp::{Stamp, stamp_of};

/// A file's working-tree state, as the tree paints it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileChange {
    /// A tracked file with edits.
    Modified,
    /// A newly staged file.
    Added,
    /// A file git has never seen.
    Untracked,
    /// A tracked file removed from the working tree.
    Deleted,
    /// A file moved or renamed.
    Renamed,
    /// A merge conflict.
    Conflict,
}

impl FileChange {
    /// The one-letter mark shown beside the name.
    pub fn letter(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added | Self::Untracked => "A",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Conflict => "!",
        }
    }

    /// How one state outranks another when a directory rolls its children up.
    pub fn rank(self) -> u8 {
        match self {
            Self::Conflict => 5,
            Self::Modified => 4,
            Self::Added | Self::Untracked => 3,
            Self::Deleted => 2,
            Self::Renamed => 1,
        }
    }

    /// The wire code for this state; zero means "no change".
    pub fn code(self) -> u8 {
        match self {
            Self::Modified => 1,
            Self::Added => 2,
            Self::Untracked => 3,
            Self::Deleted => 4,
            Self::Renamed => 5,
            Self::Conflict => 6,
        }
    }

    /// The state for a wire code; unknown codes are no state.
    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::Modified),
            2 => Some(Self::Added),
            3 => Some(Self::Untracked),
            4 => Some(Self::Deleted),
            5 => Some(Self::Renamed),
            6 => Some(Self::Conflict),
            _ => None,
        }
    }
}
