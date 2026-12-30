//! A file's stamp: its size and the time it was last touched.
//!
//! The stamp says whether a file changed since it was last read or written,
//! without reading the file. A file that did not move holds what was last
//! read from it.

use std::path::Path;
use std::time::SystemTime;

/// A file's stamp.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Stamp {
    /// The file's size in bytes.
    pub len: u64,
    /// When the file was last touched, when the filesystem says.
    pub modified: Option<SystemTime>,
}

/// The stamp of the file at `path`, when it is there.
pub(crate) fn stamp_of(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(Stamp {
        len: metadata.len(),
        modified: metadata.modified().ok(),
    })
}
