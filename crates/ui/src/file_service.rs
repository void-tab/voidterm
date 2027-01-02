//! Remote file locations, the injective mirror path scheme, and conditional remote saves.
//!
//! A remote file opened in an editor has a local mirror path: the editor's local buffer
//! and conflict mechanics stay local, while saves go through [`FileService`] to the daemon
//! with the file's base ETag. On success the mirror is replaced atomically and the new ETag
//! recorded; on conflict or a disconnected agent the buffer stays dirty.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use remote::AgentRpc;
use remote::protocol::Etag;

use crate::ssh::RemoteId;

/// The app's remote-cache directory inside `data_dir()`.
const REMOTE_CACHE_DIR: &str = "remote";
/// The app's remote-project data directory inside `data_dir()`.
const REMOTE_PROJECTS_DIR: &str = "remote-projects";

/// FNV-1a over bytes; stable across processes and releases for cache directory names.
fn fnv(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The cache key of one remote's mirror filesystem.
pub(crate) fn mirror_key(remote: &RemoteId) -> String {
    format!("{:016x}", fnv(remote.as_str().as_bytes()))
}

/// The stable key of a remote project: hash of `(remote id, canonical remote root)`.
pub(crate) fn project_key(remote: &RemoteId, canonical_root: &str) -> String {
    let mut bytes = Vec::with_capacity(remote.as_str().len() + canonical_root.len() + 1);
    bytes.extend_from_slice(remote.as_str().as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(canonical_root.as_bytes());
    format!("{:016x}", fnv(&bytes))
}

/// The local-only data directory of a remote project.
pub(crate) fn project_data_dir(remote: &RemoteId, canonical_root: &str) -> PathBuf {
    crate::settings::data_dir()
        .join(REMOTE_PROJECTS_DIR)
        .join(project_key(remote, canonical_root))
}

/// The mirror root of one remote's filesystem.
pub(crate) fn mirror_base(remote: &RemoteId) -> PathBuf {
    crate::settings::data_dir()
        .join(REMOTE_CACHE_DIR)
        .join(mirror_key(remote))
        .join("fs")
}

/// Map a canonical absolute remote path to its local mirror path.
///
/// Every component is percent-encoded so distinct remote paths cannot collide; `.`, `..`,
/// empty interior components, relative paths, NUL and control characters are refused. The
/// result is always confined under [`mirror_base`].
pub(crate) fn mirror_path(remote: &RemoteId, remote_path: &str) -> Result<PathBuf, String> {
    if !remote_path.starts_with('/') {
        return Err(format!("remote path must be absolute: {remote_path:?}"));
    }
    if remote_path.chars().any(|ch| ch == '\0' || ch.is_control()) {
        return Err("remote path contains a control character".to_owned());
    }
    let trimmed = remote_path.trim_end_matches('/');
    let mut path = mirror_base(remote);
    if trimmed.is_empty() {
        return Ok(path);
    }
    for component in trimmed[1..].split('/') {
        if component.is_empty() {
            return Err(format!(
                "remote path has an empty component: {remote_path:?}"
            ));
        }
        if component == "." || component == ".." {
            return Err(format!(
                "remote path contains a traversal component: {remote_path:?}"
            ));
        }
        path.push(encode_component(component));
    }
    if !path.starts_with(mirror_base(remote)) {
        return Err("remote mirror path escaped its root".to_owned());
    }
    Ok(path)
}

/// Map a local mirror path back to its canonical remote path.
pub(crate) fn unmirror_path(remote: &RemoteId, mirror: &Path) -> Result<String, String> {
    let base = mirror_base(remote);
    let relative = mirror
        .strip_prefix(&base)
        .map_err(|_| "mirror path is outside this remote's cache".to_owned())?;
    let mut remote_path = String::new();
    for component in relative.components() {
        let std::path::Component::Normal(part) = component else {
            return Err("mirror path has an invalid component".to_owned());
        };
        let decoded = decode_component(&part.to_string_lossy())?;
        remote_path.push('/');
        remote_path.push_str(&decoded);
    }
    if remote_path.is_empty() {
        Ok("/".to_owned())
    } else {
        Ok(remote_path)
    }
}

fn decode_component(component: &str) -> Result<String, String> {
    let bytes = component.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err("invalid mirror component escape".to_owned());
            }
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3])
                .map_err(|_| "invalid mirror component escape".to_owned())?;
            let value = u8::from_str_radix(hex, 16)
                .map_err(|_| "invalid mirror component escape".to_owned())?;
            decoded.push(value);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).map_err(|_| "mirror component is not UTF-8".to_owned())
}

fn encode_component(component: &str) -> String {
    let mut encoded = String::with_capacity(component.len());
    for byte in component.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Where an open editor buffer lives.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileLocation {
    Local(PathBuf),
    Remote {
        remote: RemoteId,
        remote_path: String,
        mirror: PathBuf,
        base_etag: Option<Etag>,
    },
}

/// Why a remote save did not land.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RemoteSaveError {
    /// The remote file changed since it was opened or last saved.
    Conflict,
    /// The daemon or connection could not complete the save.
    Failed(String),
}

struct RemoteEntry {
    remote: RemoteId,
    remote_path: String,
    base_etag: Mutex<Option<Etag>>,
    create_only: Mutex<bool>,
    rpc: AgentRpc,
}

impl RemoteEntry {
    fn etag(&self) -> Option<Etag> {
        lock(&self.base_etag).to_owned()
    }
}

/// The remote files open through the app's editors, keyed by mirror path.
#[derive(Default)]
pub(crate) struct FileService {
    files: Mutex<HashMap<PathBuf, Arc<RemoteEntry>>>,
}

static SHARED: std::sync::LazyLock<Arc<FileService>> =
    std::sync::LazyLock::new(|| Arc::new(FileService::new()));

/// The app-wide FileService: windows share mirror entries and ETags.
pub(crate) fn shared() -> Arc<FileService> {
    Arc::clone(&SHARED)
}

impl FileService {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Register a remote file's mirror path and the daemon connection that owns it.
    pub(crate) fn register(
        &self,
        mirror: PathBuf,
        remote: RemoteId,
        remote_path: String,
        base_etag: Option<Etag>,
        rpc: AgentRpc,
    ) {
        let create_only = base_etag.is_none();
        let entry = RemoteEntry {
            remote,
            remote_path,
            base_etag: Mutex::new(base_etag),
            create_only: Mutex::new(create_only),
            rpc,
        };
        lock(&self.files).insert(mirror, Arc::new(entry));
    }

    /// Forget an open remote file, after the tab closes or the file is deleted.
    #[cfg(test)]
    pub(crate) fn forget(&self, mirror: &Path) {
        lock(&self.files).remove(mirror);
    }

    /// Forget entries at or below a deleted or renamed path.
    pub(crate) fn forget_prefix(&self, path: &Path) {
        lock(&self.files).retain(|key, _| !key.starts_with(path));
    }

    /// Move an entry when its remote file is renamed or relocated.
    pub(crate) fn relocate(&self, from: &Path, to: &Path, remote_path: &str) {
        let mut files = lock(&self.files);
        if let Some(entry) = files.remove(from) {
            let relocated = Arc::new(RemoteEntry {
                remote: entry.remote.clone(),
                remote_path: remote_path.to_owned(),
                base_etag: Mutex::new(entry.etag()),
                create_only: Mutex::new(false),
                rpc: entry.rpc.clone(),
            });
            files.insert(to.to_path_buf(), relocated);
        }
    }

    /// Relocate every open entry under a renamed directory.
    pub(crate) fn relocate_prefix(
        &self,
        from: &Path,
        to: &Path,
        old_remote_prefix: &str,
        new_remote_prefix: &str,
    ) {
        let mut files = lock(&self.files);
        let moved: Vec<(PathBuf, Arc<RemoteEntry>)> = files
            .iter()
            .filter_map(|(path, entry)| {
                let relative = path.strip_prefix(from).ok()?;
                Some((relative.to_path_buf(), Arc::clone(entry)))
            })
            .collect();
        if moved.is_empty() {
            return;
        }
        files.retain(|path, _| path.strip_prefix(from).is_err());
        for (relative, entry) in moved {
            let remote_path = if entry.remote_path.starts_with(old_remote_prefix) {
                format!(
                    "{new_remote_prefix}{}",
                    &entry.remote_path[old_remote_prefix.len()..]
                )
            } else {
                entry.remote_path.clone()
            };
            files.insert(
                to.join(relative),
                Arc::new(RemoteEntry {
                    remote: entry.remote.clone(),
                    remote_path,
                    base_etag: Mutex::new(entry.etag()),
                    create_only: Mutex::new(false),
                    rpc: entry.rpc.clone(),
                }),
            );
        }
    }

    /// Whether this mirror path belongs to an open remote file.
    pub(crate) fn is_remote(&self, path: &Path) -> bool {
        lock(&self.files).contains_key(path)
    }

    /// The location of a path: remote when registered, otherwise local.
    #[cfg(test)]
    pub(crate) fn location(&self, path: &Path) -> FileLocation {
        if let Some(entry) = lock(&self.files).get(path).cloned() {
            return FileLocation::Remote {
                remote: entry.remote.clone(),
                remote_path: entry.remote_path.clone(),
                mirror: path.to_path_buf(),
                base_etag: entry.etag(),
            };
        }
        FileLocation::Local(path.to_path_buf())
    }

    /// The remote id and remote path for an open mirror, when registered.
    #[cfg(test)]
    pub(crate) fn remote_of(&self, path: &Path) -> Option<(RemoteId, String)> {
        lock(&self.files)
            .get(path)
            .map(|entry| (entry.remote.clone(), entry.remote_path.clone()))
    }

    /// The base ETag currently recorded for an open remote file.
    pub(crate) fn base_etag(&self, path: &Path) -> Option<Option<Etag>> {
        lock(&self.files).get(path).map(|entry| entry.etag())
    }

    /// Record a new remote ETag after a reload or external change.
    pub(crate) fn set_base_etag(&self, path: &Path, etag: Option<Etag>) {
        if let Some(entry) = lock(&self.files).get(path).cloned() {
            *lock(&entry.base_etag) = etag;
        }
    }

    /// Save bytes for a remote mirror path with conditional-write semantics.
    ///
    /// `force` overwrites the current remote version; otherwise the recorded base ETag is
    /// sent and a conflict is returned without touching either copy.
    pub(crate) fn save_remote(
        &self,
        path: &Path,
        bytes: &[u8],
        force: bool,
    ) -> Result<(), RemoteSaveError> {
        let entry = lock(&self.files).get(path).cloned().ok_or_else(|| {
            RemoteSaveError::Failed("the remote file is not registered".to_owned())
        })?;
        let base = if force { None } else { entry.etag() };
        let create_only = !force && *lock(&entry.create_only);
        match entry
            .rpc
            .write_file_conditional(&entry.remote_path, bytes, base, create_only, true)
        {
            Ok(etag) => {
                *lock(&entry.base_etag) = Some(etag);
                *lock(&entry.create_only) = false;
                replace_mirror_file(path, bytes)
                    .map_err(|error| RemoteSaveError::Failed(error.to_string()))?;
                Ok(())
            }
            Err(error) if error.code == remote::protocol::ErrorCode::Conflict => {
                Err(RemoteSaveError::Conflict)
            }
            Err(error) => Err(RemoteSaveError::Failed(error.message)),
        }
    }

    /// Replace a local mirror file after a successful remote fetch.
    pub(crate) fn store_mirror(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        replace_mirror_file(path, bytes)
    }
}

fn replace_mirror_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        let _ = plugin::install::private_dir(parent);
    }
    let options = fsutil::AtomicOptions::new().preserve_permissions();
    fsutil::replace_atomic(path, &options, |temporary| fs::write(temporary, bytes))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use remote::AgentClient;
    use tempfile::TempDir;

    #[test]
    fn mirror_paths_are_injective_and_confined() {
        let dir = TempDir::new().expect("tempdir");
        let _ = dir;
        let id = RemoteId::ssh_config("box");
        let root = mirror_base(&id);
        let path = mirror_path(&id, "/srv/app/hello world.rs").expect("path");
        assert!(path.starts_with(&root));
        assert!(path.to_string_lossy().contains("hello%20world.rs"));
        let encoded = mirror_path(&id, "/srv/app/a%2Fb").expect("encoded");
        assert_ne!(path, encoded);
        let sibling = mirror_path(&id, "/srv/app/hello%20world.rs").expect("encoded");
        assert_ne!(
            path, sibling,
            "percent must be escaped so two paths cannot collide"
        );
        assert_eq!(mirror_path(&id, "/").expect("root"), root);
        assert!(mirror_path(&id, "relative").is_err());
        assert!(mirror_path(&id, "/a/../b").is_err());
        assert!(mirror_path(&id, "/a//b").is_err());
        assert!(mirror_path(&id, "/a/\0/b").is_err());
        assert_eq!(
            unmirror_path(
                &id,
                &mirror_path(&id, "/srv/app/hello world.rs").expect("path")
            )
            .expect("inverse"),
            "/srv/app/hello world.rs"
        );
        assert_eq!(unmirror_path(&id, &root).expect("inverse root"), "/");
        // Projects with distinct roots on the same remote get distinct data keys.
        assert_ne!(project_key(&id, "/a"), project_key(&id, "/b"));
        assert_ne!(project_data_dir(&id, "/a"), project_data_dir(&id, "/b"));
        assert_eq!(
            project_data_dir(&id, "/a"),
            crate::settings::data_dir()
                .join("remote-projects")
                .join(project_key(&id, "/a"))
        );
    }

    #[test]
    fn remote_save_checks_etag_conflicts_and_updates_the_mirror() {
        let dir = TempDir::new().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        let socket = root.join("agent.sock");
        let daemon =
            remote::Daemon::bind(&socket, remote::DaemonConfig::default()).expect("daemon");
        let handle = daemon.handle();
        let thread = std::thread::spawn(move || {
            let _ = daemon.run();
        });
        let agent = AgentClient::connect_socket(&socket).expect("agent");
        let rpc = agent.rpc();
        let remote_id = RemoteId::ssh_config("box");
        let remote_path = root.join("file.txt").to_string_lossy().into_owned();
        rpc.write_file_conditional(&remote_path, b"initial", None, true, false)
            .expect("seed");
        let (_, etag) = rpc.read_file_info(&remote_path).expect("etag");
        let service = FileService::new();
        let mirror = root.join("mirror/file.txt");
        service.register(
            mirror.clone(),
            remote_id.clone(),
            remote_path.clone(),
            Some(etag),
            rpc.clone(),
        );
        service.store_mirror(&mirror, b"initial").expect("mirror");
        assert!(service.is_remote(&mirror));
        assert!(matches!(
            service.location(&mirror),
            FileLocation::Remote { .. }
        ));

        service
            .save_remote(&mirror, b"updated", false)
            .expect("save");
        assert_eq!(fs::read(&mirror).expect("mirror"), b"updated");
        assert_eq!(fs::read(root.join("file.txt")).expect("remote"), b"updated");

        // Another writer moves the remote file; the next conditional save conflicts and
        // leaves both copies untouched.
        rpc.write_file_conditional(&remote_path, b"elsewhere", None, false, false)
            .expect("external write");
        assert_eq!(
            service.save_remote(&mirror, b"mine", false),
            Err(RemoteSaveError::Conflict)
        );
        assert_eq!(fs::read(&mirror).expect("mirror"), b"updated");
        assert_eq!(
            fs::read(root.join("file.txt")).expect("remote"),
            b"elsewhere"
        );

        // Force overwrites the remote version and updates the recorded etag.
        service
            .save_remote(&mirror, b"forced", true)
            .expect("force");
        assert_eq!(fs::read(root.join("file.txt")).expect("remote"), b"forced");
        assert_eq!(fs::read(&mirror).expect("mirror"), b"forced");

        service.forget(&mirror);
        assert!(!service.is_remote(&mirror));
        drop(agent);
        handle.shutdown();
        let _ = thread.join();
    }
}
