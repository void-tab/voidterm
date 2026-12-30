//! Atomic file replacement and temporary-name reservation.
//!
//! Writers that replace a file atomically put the new bytes in a sibling temporary file and
//! rename it over the target, so a crash or error leaves either the old file or the new one,
//! never a partial file. This crate owns the shared naming and replacement rules:
//!
//! - Temporary names carry the process id and a global counter, and the file is created with
//!   `create_new`, so two writers never share a name and a predictable path cannot redirect the
//!   write to an existing file or symlink. A taken name is retried with another suffix.
//! - [`AtomicOptions`] selects the caller's invariants: creating missing parent directories,
//!   exact Unix modes for the file and its parent directory (including owner-only private
//!   mode), syncing before the rename, preserving an existing target's permissions, and
//!   tolerating a rename that loses a race to a concurrent writer.
//! - Every failure removes the temporary file and leaves the target untouched.
//!
//! [`write_atomic`] writes a byte slice; [`replace_atomic`] takes a closure that receives the
//! reserved temporary path and returns an arbitrary value, for writers that need their own
//! streaming, hashing, or permission logic. [`reserve_temp`] exposes the exclusive reservation
//! itself for callers that manage the temporary file directly.
//!
//! The helpers are Unix-aware: on other platforms the mode options are no-ops.

#![deny(unsafe_code)]

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// How many temporary names a reservation tries before giving up.
const TEMP_ATTEMPTS: u32 = 8;

/// Counts temporary files, so two reservations in one process never share a name.
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Options for [`write_atomic`] and [`replace_atomic`].
///
/// The default performs a plain unsynced replacement and does not create missing parents or
/// change permissions.
#[derive(Clone, Debug, Default)]
pub struct AtomicOptions {
    create_parent: bool,
    parent_mode: Option<u32>,
    file_mode: Option<u32>,
    sync: bool,
    preserve_permissions: bool,
    tolerate_existing_target: bool,
}

impl AtomicOptions {
    /// Options with every optional behavior off.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create missing parent directories before reserving the temporary file.
    #[must_use]
    pub fn create_parents(mut self) -> Self {
        self.create_parent = true;
        self
    }

    /// Create missing parents, then set the target's parent directory to `mode` exactly.
    ///
    /// The mode is applied after creation because the process umask masks a mode given at
    /// creation. This also tightens an existing parent.
    #[must_use]
    pub fn parent_mode(mut self, mode: u32) -> Self {
        self.create_parent = true;
        self.parent_mode = Some(mode);
        self
    }

    /// Create the target's parent directory and make it owner-only (`0o700` on Unix).
    #[must_use]
    pub fn private_parent(self) -> Self {
        self.parent_mode(0o700)
    }

    /// Give the temporary, and thus the replacement, file `mode` exactly on Unix.
    ///
    /// The mode is applied again after the write, so the process umask cannot narrow it and a
    /// read-only final mode stays writable while the temporary file is being filled. An explicit
    /// file mode takes precedence over [`Self::preserve_permissions`].
    #[must_use]
    pub fn file_mode(mut self, mode: u32) -> Self {
        self.file_mode = Some(mode);
        self
    }

    /// Give the replacement file owner-only permissions (`0o600` on Unix).
    #[must_use]
    pub fn private_file(self) -> Self {
        self.file_mode(0o600)
    }

    /// Flush the temporary file to disk before renaming it over the target.
    #[must_use]
    pub fn sync_all(mut self) -> Self {
        self.sync = true;
        self
    }

    /// Give the replacement file the permissions of the target it replaces, when it exists.
    ///
    /// Ignored when [`Self::file_mode`] is set. A missing target leaves the temporary file's
    /// default permissions in place.
    #[must_use]
    pub fn preserve_permissions(mut self) -> Self {
        self.preserve_permissions = true;
        self
    }

    /// Treat a rename that fails while the target now exists as success.
    ///
    /// Some platforms refuse to rename over an existing file; when a concurrent writer has
    /// already installed the target as a regular file, the temporary file is removed and the
    /// operation reports success with the closure's value. Other rename failures stay errors.
    #[must_use]
    pub fn tolerate_existing_target(mut self) -> Self {
        self.tolerate_existing_target = true;
        self
    }

    fn prepare_parent(&self, target: &Path) -> io::Result<()> {
        if !self.create_parent && self.parent_mode.is_none() {
            return Ok(());
        }
        let parent = target
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "atomic replacement target has no parent directory",
                )
            })?;
        fs::create_dir_all(parent)?;
        if let Some(mode) = self.parent_mode {
            set_mode(parent, mode)?;
        }
        Ok(())
    }
}

/// Reserve a uniquely named sibling temporary file for `target`.
///
/// The file is created with `create_new`, so an existing file or symlink at the chosen name
/// cannot be opened or overwritten. Names include the process id and a global counter; a name
/// left behind by a killed run is retried with another suffix. The returned file is open with
/// write access at position zero. The caller owns the temporary file after this returns: rename
/// it over `target` or remove it.
pub fn reserve_temp(target: &Path) -> io::Result<(PathBuf, File)> {
    reserve_temp_with_mode(target, None)
}

/// [`reserve_temp`] with an exact Unix mode applied to the reserved file.
///
/// See [`AtomicOptions::file_mode`] for how the mode is applied.
pub fn reserve_temp_with_mode(target: &Path, mode: Option<u32>) -> io::Result<(PathBuf, File)> {
    if target.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "temporary-file target has no file name",
        ));
    }
    reserve_with(target, mode, |attempt| {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        temp_path(target, sequence, attempt)
    })
}

/// Atomically replace `target` with the result of `write`, through a sibling temporary file.
///
/// `write` receives the reserved temporary path, can fill it however it needs, and returns an
/// arbitrary value; that value is returned once the temporary file has replaced `target`. The
/// temporary file is removed if `write`, permission setup, syncing, or the rename fails, and
/// the previous target is left untouched. The options in `options` control directory creation,
/// modes, syncing, permission preservation, and concurrent-winner tolerance.
pub fn replace_atomic<T>(
    target: &Path,
    options: &AtomicOptions,
    write: impl FnOnce(&Path) -> io::Result<T>,
) -> io::Result<T> {
    options.prepare_parent(target)?;
    // The temporary file is writable by its owner while the replacement is written; the
    // requested mode is applied once the write succeeds.
    let (temporary, file) = reserve_temp_with_mode(target, options.file_mode.map(working_mode))?;
    drop(file);
    let written = write(&temporary);
    finish(target, &temporary, options, written)
}

/// Atomically replace `target` with `bytes`.
///
/// This is [`replace_atomic`] for callers that already hold the complete contents in memory.
pub fn write_atomic(target: &Path, bytes: &[u8], options: &AtomicOptions) -> io::Result<()> {
    replace_atomic(target, options, |temporary| fs::write(temporary, bytes))
}

/// The temporary file's mode while the replacement is being written.
///
/// Only the owner's read/write bits and, when the final mode has it, the owner's execute bit
/// are set. Group and other bits wait for the final mode after the write, so a private file is
/// never exposed while it is being written and a read-only final mode remains writable while it
/// is being filled.
fn working_mode(final_mode: u32) -> u32 {
    0o600 | (final_mode & 0o100)
}

/// Reserve a temporary file next to `target`, retrying taken names.
fn reserve_with(
    target: &Path,
    mode: Option<u32>,
    mut candidate: impl FnMut(u32) -> PathBuf,
) -> io::Result<(PathBuf, File)> {
    for attempt in 0..TEMP_ATTEMPTS {
        let path = candidate(attempt);
        match create_temp(&path, mode) {
            Ok(file) => return Ok((path, file)),
            Err(error)
                if error.kind() == io::ErrorKind::AlreadyExists && attempt + 1 < TEMP_ATTEMPTS => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other(format!(
        "could not reserve a temporary file for `{}`",
        target.display()
    )))
}

/// Create `path` exclusively, optionally adopting `mode` exactly.
fn create_temp(path: &Path, mode: Option<u32>) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        if let Some(mode) = mode {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(mode);
        }
    }
    let file = options.open(path)?;
    if let Some(mode) = mode
        && let Err(error) = set_mode(path, mode)
    {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(file)
}

/// A sibling temporary path unique to this process and write.
fn temp_path(target: &Path, sequence: u64, attempt: u32) -> PathBuf {
    let name = target
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    target.with_file_name(format!(
        ".{name}.{}.{sequence}.{attempt}.tmp",
        std::process::id()
    ))
}

/// Apply the requested mode, sync, and rename, cleaning up on any failure.
fn finish<T>(
    target: &Path,
    temporary: &Path,
    options: &AtomicOptions,
    written: io::Result<T>,
) -> io::Result<T> {
    let value = match written {
        Ok(value) => value,
        Err(error) => {
            let _ = fs::remove_file(temporary);
            return Err(error);
        }
    };
    let result = (|| -> io::Result<()> {
        if options.sync {
            OpenOptions::new().write(true).open(temporary)?.sync_all()?;
        }
        if let Some(mode) = options.file_mode {
            set_mode(temporary, mode)?;
        } else if options.preserve_permissions
            && let Ok(metadata) = fs::metadata(target)
        {
            fs::set_permissions(temporary, metadata.permissions())?;
        }
        match fs::rename(temporary, target) {
            Ok(()) => Ok(()),
            Err(_) if options.tolerate_existing_target && target.is_file() => {
                let _ = fs::remove_file(temporary);
                Ok(())
            }
            Err(error) => Err(error),
        }
    })();
    match result {
        Ok(()) => Ok(value),
        Err(error) => {
            let _ = fs::remove_file(temporary);
            Err(error)
        }
    }
}

/// Set the Unix permissions of `path`.
///
/// The mode is applied after the file or directory exists: a mode given at creation is
/// masked by the process umask, so only the later change guarantees the exact bits. A no-op on
/// other platforms.
#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// Set the Unix permissions of `path`. A no-op on other platforms.
#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt as _;

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("read_dir")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    #[cfg(unix)]
    fn mode_of(path: &Path) -> u32 {
        fs::metadata(path).expect("metadata").permissions().mode() & 0o7777
    }

    #[test]
    fn reservations_use_unique_sibling_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("state.toml");
        let (first, first_file) = reserve_temp(&target).expect("first reservation");
        let (second, second_file) = reserve_temp(&target).expect("second reservation");
        assert_ne!(first, second);
        assert_eq!(first.parent(), Some(dir.path()));
        assert_eq!(second.parent(), Some(dir.path()));
        assert!(first.exists());
        assert!(second.exists());
        let name = first
            .file_name()
            .expect("file name")
            .to_string_lossy()
            .into_owned();
        assert!(name.starts_with(".state.toml."));
        assert!(name.ends_with(".tmp"));
        assert!(name.contains(&std::process::id().to_string()));
        assert_eq!(names_in(dir.path()).len(), 2);
        drop((first_file, second_file));
    }

    #[test]
    fn a_taken_temporary_name_is_retried() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("state.toml");
        let taken = dir.path().join("taken.tmp");
        fs::write(&taken, b"stale").expect("stale temp");
        let mut attempts = 0;
        let (reserved, _file) = reserve_with(&target, None, |attempt| {
            attempts += 1;
            if attempt == 0 {
                taken.clone()
            } else {
                dir.path().join(format!("fresh-{attempt}.tmp"))
            }
        })
        .expect("reservation after retry");
        assert_eq!(attempts, 2);
        assert_ne!(reserved, taken);
        assert!(reserved.exists());
    }

    #[test]
    fn exhausted_temporary_names_report_already_exists() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("state.toml");
        let taken = dir.path().join("taken.tmp");
        fs::write(&taken, b"stale").expect("stale temp");
        let error =
            reserve_with(&target, None, |_| taken.clone()).expect_err("every candidate is taken");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn write_atomic_replaces_the_target_and_leaves_only_the_target() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("state.toml");
        fs::write(&target, b"old").expect("old target");
        write_atomic(&target, b"new", &AtomicOptions::new().sync_all()).expect("write");
        assert_eq!(fs::read(&target).expect("read"), b"new");
        assert_eq!(names_in(dir.path()), vec!["state.toml".to_owned()]);
    }

    #[test]
    fn closure_replacement_returns_the_writer_value() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("note.txt");
        fs::write(&target, b"old").expect("old target");
        let written = replace_atomic(&target, &AtomicOptions::new(), |temporary| {
            assert_eq!(temporary.parent(), Some(dir.path()));
            fs::write(temporary, b"new rope")?;
            Ok(b"new rope".len())
        })
        .expect("replace");
        assert_eq!(written, b"new rope".len());
        assert_eq!(fs::read(&target).expect("read"), b"new rope");
        assert_eq!(names_in(dir.path()), vec!["note.txt".to_owned()]);
    }

    #[test]
    fn a_failed_closure_removes_the_temporary_file_and_keeps_the_target() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("state.toml");
        fs::write(&target, b"old").expect("old target");
        let error = replace_atomic(&target, &AtomicOptions::new(), |temporary| {
            fs::write(temporary, b"partial")?;
            Err::<(), _>(io::Error::other("write failed"))
        })
        .expect_err("closure error");
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert_eq!(fs::read(&target).expect("read"), b"old");
        assert_eq!(names_in(dir.path()), vec!["state.toml".to_owned()]);
    }

    #[test]
    fn a_failed_rename_removes_the_temporary_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("blocked");
        fs::create_dir(&target).expect("blocked directory");
        let _error = write_atomic(&target, b"nope", &AtomicOptions::new())
            .expect_err("rename onto a directory fails");
        assert!(target.is_dir());
        assert_eq!(names_in(dir.path()), vec!["blocked".to_owned()]);
    }

    #[test]
    fn parent_directories_are_created_only_when_requested() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("nested").join("state.toml");
        let error = write_atomic(&target, b"value", &AtomicOptions::new())
            .expect_err("missing parent directory");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(!target.exists());
        write_atomic(&target, b"value", &AtomicOptions::new().create_parents()).expect("write");
        assert_eq!(fs::read(&target).expect("read"), b"value");
    }

    #[test]
    fn tolerating_an_existing_target_still_succeeds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("state.toml");
        fs::write(&target, b"winner").expect("winner");
        write_atomic(
            &target,
            b"replacement",
            &AtomicOptions::new().tolerate_existing_target(),
        )
        .expect("replace");
        assert!(target.is_file());
        if cfg!(unix) {
            assert_eq!(fs::read(&target).expect("read"), b"replacement");
        }
        assert_eq!(names_in(dir.path()), vec!["state.toml".to_owned()]);
    }

    #[test]
    fn tolerating_an_existing_target_does_not_mask_a_real_failure() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("blocked");
        fs::create_dir(&target).expect("blocked directory");
        let _error = write_atomic(
            &target,
            b"nope",
            &AtomicOptions::new().tolerate_existing_target(),
        )
        .expect_err("rename onto a directory fails");
        assert!(target.is_dir());
        assert_eq!(names_in(dir.path()), vec!["blocked".to_owned()]);
    }

    #[cfg(unix)]
    #[test]
    fn exact_file_modes_are_applied() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("tool");
        write_atomic(&target, b"tool", &AtomicOptions::new().file_mode(0o750)).expect("write");
        assert_eq!(mode_of(&target), 0o750);

        // A mode without an owner write bit must stay writable while the temporary file is
        // being filled and be exact once it is renamed into place.
        let read_only = dir.path().join("read-only");
        write_atomic(
            &read_only,
            b"content",
            &AtomicOptions::new().file_mode(0o444),
        )
        .expect("write read-only");
        assert_eq!(mode_of(&read_only), 0o444);
        assert_eq!(fs::read(&read_only).expect("read"), b"content");
    }

    #[cfg(unix)]
    #[test]
    fn private_parent_and_file_modes_are_applied() {
        let dir = tempfile::tempdir().expect("tempdir");
        let parent = dir.path().join("private");
        let target = parent.join("state.toml");
        write_atomic(
            &target,
            b"secret",
            &AtomicOptions::new().private_parent().private_file(),
        )
        .expect("write");
        assert_eq!(mode_of(&parent), 0o700);
        assert_eq!(mode_of(&target), 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn existing_target_permissions_are_preserved() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("script.sh");
        fs::write(&target, b"old").expect("old target");
        fs::set_permissions(&target, fs::Permissions::from_mode(0o750)).expect("mode");
        write_atomic(
            &target,
            b"new",
            &AtomicOptions::new().preserve_permissions(),
        )
        .expect("write");
        assert_eq!(mode_of(&target), 0o750);

        let fresh = dir.path().join("fresh");
        write_atomic(&fresh, b"new", &AtomicOptions::new().preserve_permissions())
            .expect("write fresh");
        assert_eq!(fs::read(&fresh).expect("read"), b"new");
    }

    #[cfg(unix)]
    #[test]
    fn an_explicit_file_mode_overrides_preserved_permissions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("config");
        fs::write(&target, b"old").expect("old target");
        fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).expect("mode");
        write_atomic(
            &target,
            b"new",
            &AtomicOptions::new().preserve_permissions().file_mode(0o600),
        )
        .expect("write");
        assert_eq!(mode_of(&target), 0o600);
    }
}
