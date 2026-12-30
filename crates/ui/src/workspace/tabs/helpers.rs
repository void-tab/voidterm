//! Small helpers shared by the tab strip's modules.

use super::*;

/// Where the active tab ends up once tab `from` is moved to `to`.
pub(in crate::workspace) fn active_after_move(active: usize, from: usize, to: usize) -> usize {
    if active == from {
        to
    } else if from < active && active <= to {
        active - 1
    } else if to <= active && active < from {
        active + 1
    } else {
        active
    }
}

/// A name unique to the split at `path`, for element ids and hover groups.
pub(in crate::workspace) fn split_key(path: &[usize]) -> SharedString {
    let mut key = String::from("split");
    for index in path {
        key.push('-');
        key.push_str(&index.to_string());
    }
    SharedString::from(key)
}
