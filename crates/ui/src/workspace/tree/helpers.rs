//! The small checks the tree's prompts and file operations rely on: the name an entry
//! may take, how a failed file operation is said in the prompt, and copying or moving
//! an entry on disk.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The name typed for a tree entry must be one path component.
pub(super) fn validate_tree_name(name: &str) -> Result<&str, String> {
    if name.is_empty() {
        return Err("Enter a name".to_owned());
    }
    if name == "." || name == ".." || name.contains('/') || name.contains('\0') {
        return Err("A name cannot be '.' or '..' or contain '/'".to_owned());
    }
    Ok(name)
}

/// A failure creating, renaming or deleting a tree entry, as the prompt says it.
pub(super) fn tree_io_error(action: &str, error: &std::io::Error) -> String {
    if error.kind() == std::io::ErrorKind::AlreadyExists {
        "A file or folder with that name already exists".to_owned()
    } else {
        format!("Could not {action}: {error}")
    }
}

/// Copy a file or directory tree to a destination that must not exist yet.
pub(super) fn copy_tree_path(from: &Path, to: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(from)?;
    if metadata.file_type().is_symlink() {
        return copy_symlink(from, to);
    }
    if metadata.is_dir() {
        fs::create_dir(to)?;
        let copied = (|| -> io::Result<()> {
            for entry in fs::read_dir(from)? {
                let entry = entry?;
                copy_tree_path(&entry.path(), &to.join(entry.file_name()))?;
            }
            Ok(())
        })();
        if copied.is_err() {
            let _ = fs::remove_dir_all(to);
        }
        copied
    } else {
        fs::copy(from, to).map(|_| ())
    }
}

#[cfg(unix)]
fn copy_symlink(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(from)?, to)
}

#[cfg(not(unix))]
fn copy_symlink(from: &Path, _to: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("cannot copy the symbolic link {}", from.display()),
    ))
}

/// Move a file or directory tree, falling back to a copy and delete across filesystems.
pub(super) fn move_tree_path(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {
            copy_tree_path(from, to)?;
            let metadata = fs::symlink_metadata(from)?;
            if metadata.is_dir() {
                fs::remove_dir_all(from)
            } else {
                fs::remove_file(from)
            }
        }
        Err(error) => Err(error),
    }
}

/// The directory a dropped entry lands in: a directory itself, or a file's parent.
pub(super) fn tree_drop_destination(target: &Path) -> Option<PathBuf> {
    if target.as_os_str().is_empty() {
        return None;
    }
    if target.is_dir() {
        return Some(target.to_path_buf());
    }
    target.parent().map(Path::to_path_buf)
}

/// A destination name for a copy in `dir`, adding "copy" when the original name is taken.
pub(super) fn unique_copy_destination(dir: &Path, source: &Path, is_dir: bool) -> PathBuf {
    let name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "copy".to_owned());
    let direct = dir.join(&name);
    if fs::symlink_metadata(&direct).is_err() {
        return direct;
    }
    let (stem, extension) = if is_dir {
        (name.clone(), None)
    } else {
        (
            source
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| name.clone()),
            source
                .extension()
                .map(|extension| extension.to_string_lossy().into_owned()),
        )
    };
    for number in 1..10_000_u32 {
        let suffix = match (extension.as_deref(), number) {
            (Some(extension), 1) => format!("{stem} copy.{extension}"),
            (Some(extension), number) => format!("{stem} copy {number}.{extension}"),
            (None, 1) => format!("{stem} copy"),
            (None, number) => format!("{stem} copy {number}"),
        };
        let candidate = dir.join(suffix);
        if fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
    dir.join(format!("{stem} copy {name}"))
}
