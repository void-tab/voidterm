//! Path-space naming and path identity helpers.

use super::*;

/// Name every local path space after its directory, dropping a suffix an older
/// naming rule left behind. A name the user gave the space is kept.
pub(in crate::workspace) fn normalize_path_space_names(spaces: &mut [SpaceEntry]) {
    for entry in spaces {
        if entry.is_remote() {
            continue;
        }
        if let SpaceKind::Path { name, root, .. } = &mut entry.kind {
            let base = path_space_name(root);
            if is_legacy_numbered_name(name, &base) {
                *name = base;
            }
        }
    }
}

/// The sidebar name a saved path space comes back with.
pub(super) fn restored_path_space_name(saved: &str, root: &Path) -> String {
    let base = path_space_name(root);
    let trimmed = saved.trim();
    if trimmed.is_empty() || trimmed == base || is_legacy_numbered_name(trimmed, &base) {
        base
    } else {
        trimmed.to_owned()
    }
}

/// Whether `name` is `base` with the ` (N)` suffix the old duplicate naming rule wrote.
fn is_legacy_numbered_name(name: &str, base: &str) -> bool {
    let Some(rest) = name.strip_prefix(base) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix(" (") else {
        return false;
    };
    let Some(number) = rest.strip_suffix(')') else {
        return false;
    };
    !number.is_empty() && number.chars().all(|character| character.is_ascii_digit())
}

/// Whether two paths name the same directory, resolving symlinks when they exist.
///
/// A shell reports its logical `PWD`, so a space that followed it can hold a symlink path
/// while a launch canonicalized the same directory. Comparing the canonical spellings keeps
/// one directory from becoming two path spaces.
pub(in crate::workspace) fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// The sidebar label for a directory: its last component, or the whole path for `/`.
pub(in crate::workspace) fn path_space_name(root: &Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| root.display().to_string())
}
