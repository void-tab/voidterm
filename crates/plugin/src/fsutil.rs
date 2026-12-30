//! Private filesystem helpers: owner-only modes and atomic replacement.
//!
//! Files written through this module are created with mode `0600` and live in directories set to
//! `0700` on Unix. Replacement goes through a uniquely named sibling temporary file so a crash or
//! error never leaves a partially written target or a predictable temporary name.
//!
//! The helpers are re-exported by [`crate::install`], so every crate that writes a private file
//! creates it the same way.

use std::{
    fs::{self, File, OpenOptions},
    io,
    path::Path,
};

/// Set the Unix permissions of `path`.
///
/// The mode is applied after the file or directory exists: a mode given at creation is
/// masked by the process umask, so only the later change guarantees the exact bits. A
/// no-op on other platforms.
#[cfg(unix)]
pub fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// Set the Unix permissions of `path`. A no-op on other platforms.
#[cfg(not(unix))]
pub fn set_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

/// Create `path` and every missing parent, readable by its owner alone.
///
/// The mode is set again after the creation, because a mode given at creation is masked by
/// the process umask.
pub fn private_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    set_mode(path, 0o700)
}

/// Open `path` for appending, creating it readable by its owner alone.
///
/// A file that already exists is tightened to mode `0600`, so a file left behind by an
/// earlier run does not stay readable by anyone else.
pub fn open_append_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    set_mode(path, 0o600)?;
    Ok(file)
}

/// Atomically replace `path` with `bytes`.
///
/// The target's parent is created with mode `0700`; the temporary file is exclusive to this
/// process, created with mode `0600`, flushed to disk, and renamed over the target. On any error
/// the temporary file is removed and the previous target is left untouched.
pub fn write_atomic_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let options = ::fsutil::AtomicOptions::new()
        .private_parent()
        .private_file()
        .sync_all();
    ::fsutil::write_atomic(path, bytes, &options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_temporary_name_is_retried() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("state.toml");
        let (first, _file) = ::fsutil::reserve_temp(&target).expect("reserve");
        // A run that was killed between the reservation and the rename leaves the file
        // behind. The next reservation must pick another name instead of failing.
        let (second, _file) = ::fsutil::reserve_temp(&target).expect("reserve again");
        assert_ne!(first, second);
        assert!(first.exists());
    }

    #[test]
    fn a_write_survives_a_stale_temporary_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("state.toml");
        write_atomic_private(&target, b"first").expect("first write");
        // A leftover temporary file must not stop the next write.
        let stale = dir.path().join(".state.toml.1.0.0.tmp");
        fs::write(&stale, b"leftover").expect("stale file");
        write_atomic_private(&target, b"second").expect("second write");
        assert_eq!(fs::read(&target).expect("read"), b"second");
    }

    #[test]
    fn a_failed_write_leaves_the_previous_content() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("state.toml");
        write_atomic_private(&target, b"first").expect("first write");
        // A directory in place of the target cannot be replaced by the rename.
        let blocked = dir.path().join("blocked");
        fs::create_dir(&blocked).expect("dir");
        assert!(write_atomic_private(&blocked, b"nope").is_err());
        assert_eq!(fs::read(&target).expect("read"), b"first");
    }
}
