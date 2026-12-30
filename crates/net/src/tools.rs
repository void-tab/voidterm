//! Manifest-bound tool downloads and the verified tool cache.
//!
//! A tool is declared in a plugin manifest with a pinned HTTPS URL, a SHA-256, and a size. This
//! module owns only the mechanism: fetch under the declared cap, verify the download, decompress
//! when the manifest asks for it, and write atomically to `<cache>/<sha256>/<name>`.
//!
//! Verification covers the bytes served by the URL. For a compressed tool the hash still pins the
//! download, and the cache directory keeps that key while `<name>` holds the decompressed file.
//! An existing `<cache>/<sha256>/<name>` therefore *is* the record of a prior successful
//! verification; [`ToolManager::install`] returns it without fetching again. Nothing here
//! executes, updates, or replaces a tool.

use std::{
    fs,
    io::Read as _,
    path::{Component, Path, PathBuf},
};

use plugin::manifest::{self, Compression, MAX_TOOL_BYTES, ToolSpec};

use crate::NetError;

/// A source of remote bytes. Implementations enforce `max_bytes`; [`ToolManager`] checks the
/// result again before trusting it.
pub trait Fetcher: Send + Sync {
    fn fetch(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, NetError>;
}

/// One file found in the verified tool cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolInfo {
    /// Cache key the file was verified under.
    pub sha256: String,
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
}

/// The verified tool cache rooted at a caller-supplied directory.
#[derive(Clone, Debug)]
pub struct ToolManager {
    cache_dir: PathBuf,
}

impl ToolManager {
    pub fn new(cache_dir: PathBuf) -> Self {
        Self { cache_dir }
    }

    /// The cache path for a declared tool: `<cache>/<sha256>/<name>`.
    ///
    /// This only joins paths. Callers handling manifest-controlled data must go through
    /// [`Self::install`] or [`Self::remove`], which reject unsafe names.
    pub fn path(&self, tool: &ToolSpec) -> PathBuf {
        self.cache_dir
            .join(tool.sha256.to_ascii_lowercase())
            .join(&tool.name)
    }

    /// Download, verify, decompress, and atomically install `tool`.
    ///
    /// The URL must be HTTPS, `tool.size` must be within [`MAX_TOOL_BYTES`], the served bytes must
    /// hash to `tool.sha256`, and the name must be a single safe path component. Verification
    /// happens before anything is written, so a mismatch leaves the cache untouched. Installing a
    /// tool whose verified file already exists returns that path without fetching.
    pub fn install(&self, tool: &ToolSpec, fetcher: &dyn Fetcher) -> Result<PathBuf, NetError> {
        validate_url(&tool.url)?;
        validate_sha256(&tool.sha256)?;
        validate_name(&tool.name)?;
        if tool.size == 0 || tool.size > MAX_TOOL_BYTES {
            return Err(NetError::Invalid(format!(
                "tool `{}` size {} is outside 1..={MAX_TOOL_BYTES}",
                tool.id, tool.size
            )));
        }
        let compression = tool.install.as_ref().and_then(|install| install.decompress);
        if !matches!(compression, None | Some(Compression::Gzip)) {
            return Err(unsupported_compression(compression));
        }
        let mode = install_mode(tool)?;

        let target = self.path(tool);
        match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.is_file() => return Ok(target),
            Ok(_) => {
                return Err(NetError::Invalid(format!(
                    "tool cache path `{}` is not a file",
                    target.display()
                )));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }

        let bytes = fetcher.fetch(&tool.url, tool.size)?;
        if bytes.len() as u64 > tool.size {
            return Err(NetError::Invalid(format!(
                "tool `{}` payload is {} bytes, over the declared {}",
                tool.id,
                bytes.len(),
                tool.size
            )));
        }
        let digest = manifest::sha256_of_bytes(&bytes);
        if !digest.eq_ignore_ascii_case(&tool.sha256) {
            return Err(NetError::Invalid(format!(
                "tool `{}` sha256 mismatch: expected {}, got {}",
                tool.id, tool.sha256, digest
            )));
        }
        let contents = decompress(tool, bytes, compression)?;

        write_atomic(&target, &contents, mode).map_err(|error| {
            NetError::Io(std::io::Error::new(
                error.kind(),
                format!("install tool `{}`: {error}", tool.id),
            ))
        })?;
        Ok(target)
    }

    /// Remove an installed tool and its now-empty hash directory.
    ///
    /// A missing file is not an error. Unsafe names and hashes are rejected before touching the
    /// filesystem.
    pub fn remove(&self, tool: &ToolSpec) -> Result<(), NetError> {
        validate_sha256(&tool.sha256)?;
        validate_name(&tool.name)?;
        let target = self.path(tool);
        match fs::remove_file(&target) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        if let Some(hash_dir) = target.parent() {
            let _ = fs::remove_dir(hash_dir); // Empty or absent only; other tools keep it.
        }
        Ok(())
    }

    /// List the verified files in the cache, ordered by hash then name.
    ///
    /// A missing cache directory is an empty cache. Entries that do not follow the layout are
    /// skipped rather than reported.
    pub fn list(&self) -> Vec<ToolInfo> {
        let mut tools = Vec::new();
        let Ok(entries) = fs::read_dir(&self.cache_dir) else {
            return tools;
        };
        for entry in entries.flatten() {
            let sha256 = entry.file_name().to_string_lossy().into_owned();
            if sha256.len() != 64 || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                continue;
            }
            if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                continue;
            }
            let Ok(files) = fs::read_dir(entry.path()) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || name.is_empty() {
                    continue;
                }
                if !file.file_type().map(|kind| kind.is_file()).unwrap_or(false) {
                    continue;
                }
                let Ok(metadata) = file.metadata() else {
                    continue;
                };
                tools.push(ToolInfo {
                    sha256: sha256.to_ascii_lowercase(),
                    name,
                    path: file.path(),
                    size: metadata.len(),
                });
            }
        }
        tools.sort_by(|left, right| {
            left.sha256
                .cmp(&right.sha256)
                .then_with(|| left.name.cmp(&right.name))
        });
        tools
    }
}

fn validate_url(url: &str) -> Result<(), NetError> {
    let Some(rest) = url.strip_prefix("https://") else {
        return Err(NetError::Invalid(format!("tool URL is not HTTPS: {url}")));
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty()
        || url
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(NetError::Invalid(format!("tool URL is malformed: {url}")));
    }
    Ok(())
}

fn validate_sha256(sha256: &str) -> Result<(), NetError> {
    if sha256.len() != 64 || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(NetError::Invalid("tool sha256 is not 64 hex digits".into()));
    }
    Ok(())
}

pub fn validate_name(name: &str) -> Result<(), NetError> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return Err(NetError::Invalid(format!("unsafe tool name `{name}`")));
    }
    let mut components = Path::new(name).components();
    if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some() {
        return Err(NetError::Invalid(format!("unsafe tool name `{name}`")));
    }
    Ok(())
}

fn unsupported_compression(compression: Option<Compression>) -> NetError {
    let name = match compression {
        Some(Compression::Gzip) => "gzip",
        Some(Compression::Zip) => "zip",
        Some(Compression::Xz) => "xz",
        Some(Compression::Zstd) => "zstd",
        None => "none",
    };
    NetError::Unsupported(format!("tool compression `{name}`"))
}

fn decompress(
    tool: &ToolSpec,
    bytes: Vec<u8>,
    compression: Option<Compression>,
) -> Result<Vec<u8>, NetError> {
    match compression {
        None => Ok(bytes),
        Some(Compression::Gzip) => {
            let mut decoder = flate2::read::GzDecoder::new(bytes.as_slice());
            let mut contents = Vec::new();
            decoder
                .by_ref()
                .take(MAX_TOOL_BYTES + 1)
                .read_to_end(&mut contents)
                .map_err(|error| NetError::Transfer(format!("tool `{}` gzip: {error}", tool.id)))?;
            if contents.len() as u64 > MAX_TOOL_BYTES {
                return Err(NetError::Invalid(format!(
                    "tool `{}` decompressed past the {MAX_TOOL_BYTES}-byte cap",
                    tool.id
                )));
            }
            Ok(contents)
        }
        Some(other) => Err(unsupported_compression(Some(other))),
    }
}

/// The manifest's octal mode, defaulting to `0644` when it does not set one.
fn install_mode(tool: &ToolSpec) -> Result<u32, NetError> {
    let Some(chmod) = tool
        .install
        .as_ref()
        .and_then(|install| install.chmod.as_deref())
    else {
        return Ok(0o644);
    };
    let digits = chmod.trim_start_matches("0o");
    match u32::from_str_radix(digits, 8) {
        Ok(mode) if !digits.is_empty() && mode <= 0o7777 => Ok(mode),
        _ => Err(NetError::Invalid(format!(
            "tool `{}` chmod `{chmod}` is not an octal mode",
            tool.id
        ))),
    }
}

fn write_atomic(path: &Path, contents: &[u8], mode: u32) -> std::io::Result<()> {
    let options = ::fsutil::AtomicOptions::new()
        .create_parents()
        .file_mode(mode)
        .sync_all()
        .tolerate_existing_target();
    ::fsutil::write_atomic(path, contents, &options)
}

#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(test)]
pub struct MemoryFetcher {
    bytes: Vec<u8>,
    calls: AtomicU64,
}

#[cfg(test)]
impl MemoryFetcher {
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            bytes: bytes.into(),
            calls: AtomicU64::new(0),
        }
    }

    pub fn calls(&self) -> u64 {
        self.calls.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
impl Fetcher for MemoryFetcher {
    fn fetch(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, NetError> {
        if !url.starts_with("https://") {
            return Err(NetError::Invalid(format!("tool URL is not HTTPS: {url}")));
        }
        if self.bytes.len() as u64 > max_bytes {
            return Err(NetError::Invalid(format!(
                "payload is {} bytes, over the {max_bytes}-byte cap",
                self.bytes.len()
            )));
        }
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(self.bytes.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn spec(name: &str, bytes: &[u8], install: Option<plugin::ToolInstall>) -> ToolSpec {
        ToolSpec {
            id: name.to_owned(),
            name: name.to_owned(),
            version: None,
            platform: plugin::ToolPlatform::Any,
            arch: None,
            kind: plugin::ToolKind::Binary,
            url: "https://example.test/tool".to_owned(),
            sha256: manifest::sha256_of_bytes(bytes),
            size: bytes.len() as u64,
            license: None,
            install,
        }
    }

    fn chmod(mode: &str) -> Option<plugin::ToolInstall> {
        Some(plugin::ToolInstall {
            chmod: Some(mode.to_owned()),
            decompress: None,
        })
    }

    fn gzip(bytes: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(bytes).expect("gzip write");
        encoder.finish().expect("gzip finish")
    }

    #[test]
    fn installs_verified_file() {
        let cache = tempfile::tempdir().expect("tempdir");
        let manager = ToolManager::new(cache.path().to_path_buf());
        let body = b"#!/bin/sh\necho hello\n";
        let tool = spec("hello", body, chmod("0755"));
        let fetcher = MemoryFetcher::new(body.to_vec());

        let path = manager.install(&tool, &fetcher).expect("install");
        assert_eq!(path, cache.path().join(&tool.sha256).join("hello"));
        assert_eq!(fs::read(&path).expect("read"), body);
        assert_eq!(fetcher.calls(), 1);
    }

    #[test]
    fn hash_mismatch_leaves_no_file() {
        let cache = tempfile::tempdir().expect("tempdir");
        let manager = ToolManager::new(cache.path().to_path_buf());
        let mut tool = spec("hello", b"expected", None);
        tool.sha256 = "a".repeat(64);
        let fetcher = MemoryFetcher::new(b"tampered".to_vec());

        let error = manager.install(&tool, &fetcher).expect_err("must reject");
        assert!(error.to_string().contains("sha256 mismatch"), "{error}");
        assert!(!manager.path(&tool).exists());
        let leftovers: Vec<_> = fs::read_dir(cache.path())
            .expect("cache dir")
            .flatten()
            .collect();
        assert!(leftovers.is_empty(), "cache must be untouched");
    }

    #[test]
    fn enforces_declared_size_cap() {
        let cache = tempfile::tempdir().expect("tempdir");
        let manager = ToolManager::new(cache.path().to_path_buf());
        let body = b"sixteen bytes!!!";
        let mut tool = spec("capped", body, None);
        tool.size = body.len() as u64 - 1;
        let fetcher = MemoryFetcher::new(body.to_vec());

        assert!(manager.install(&tool, &fetcher).is_err());
        assert_eq!(fetcher.calls(), 0, "fetch must not exceed the cap");

        tool.size = MAX_TOOL_BYTES + 1;
        assert!(manager.install(&tool, &fetcher).is_err());
        assert_eq!(fetcher.calls(), 0);
    }

    #[test]
    fn decompresses_gzip() {
        let cache = tempfile::tempdir().expect("tempdir");
        let manager = ToolManager::new(cache.path().to_path_buf());
        let body = b"#!/bin/sh\necho gzipped\n";
        let compressed = gzip(body);
        let tool = spec(
            "zipped",
            &compressed,
            Some(plugin::ToolInstall {
                chmod: None,
                decompress: Some(Compression::Gzip),
            }),
        );
        let fetcher = MemoryFetcher::new(compressed.clone());

        let path = manager.install(&tool, &fetcher).expect("install");
        assert_eq!(fs::read(&path).expect("read"), body);
        assert_eq!(
            path.parent()
                .and_then(Path::file_name)
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            tool.sha256
        );
    }

    #[test]
    fn rejects_unsupported_compression() {
        let cache = tempfile::tempdir().expect("tempdir");
        let manager = ToolManager::new(cache.path().to_path_buf());
        let body = b"zip body";
        let tool = spec(
            "zipped",
            body,
            Some(plugin::ToolInstall {
                chmod: None,
                decompress: Some(Compression::Zip),
            }),
        );
        let fetcher = MemoryFetcher::new(body.to_vec());

        let error = manager.install(&tool, &fetcher).expect_err("must reject");
        assert!(matches!(error, NetError::Unsupported(_)), "{error}");
        assert_eq!(fetcher.calls(), 0);
    }

    #[test]
    fn rejects_path_traversal_names() {
        let cache = tempfile::tempdir().expect("tempdir");
        let manager = ToolManager::new(cache.path().to_path_buf());
        let fetcher = MemoryFetcher::new(b"payload".to_vec());

        for name in ["", ".", "..", "../escape", "nested/tool", "nested\\tool"] {
            let tool = spec(name, b"payload", None);
            let error = manager
                .install(&tool, &fetcher)
                .expect_err("must reject name");
            assert!(matches!(error, NetError::Invalid(_)), "{name}: {error}");
        }
        assert_eq!(fetcher.calls(), 0);
        assert!(!cache.path().join("escape").exists());
    }

    #[cfg(unix)]
    #[test]
    fn applies_chmod_mode() {
        use std::os::unix::fs::PermissionsExt as _;

        let cache = tempfile::tempdir().expect("tempdir");
        let manager = ToolManager::new(cache.path().to_path_buf());
        let tool = spec("mode", b"payload", chmod("0751"));
        let fetcher = MemoryFetcher::new(b"payload".to_vec());

        let path = manager.install(&tool, &fetcher).expect("install");
        let mode = fs::metadata(&path).expect("metadata").permissions().mode();
        assert_eq!(mode & 0o7777, 0o751);
    }

    #[test]
    fn second_install_is_idempotent() {
        let cache = tempfile::tempdir().expect("tempdir");
        let manager = ToolManager::new(cache.path().to_path_buf());
        let tool = spec("once", b"payload", None);
        let fetcher = MemoryFetcher::new(b"payload".to_vec());

        let first = manager.install(&tool, &fetcher).expect("first install");
        let second = manager.install(&tool, &fetcher).expect("second install");
        assert_eq!(first, second);
        assert_eq!(fetcher.calls(), 1);
    }

    #[test]
    fn removes_installed_tool() {
        let cache = tempfile::tempdir().expect("tempdir");
        let manager = ToolManager::new(cache.path().to_path_buf());
        let tool = spec("removable", b"payload", None);
        let fetcher = MemoryFetcher::new(b"payload".to_vec());
        let path = manager.install(&tool, &fetcher).expect("install");

        assert_eq!(manager.list().len(), 1);
        manager.remove(&tool).expect("remove");
        assert!(!path.exists());
        assert!(manager.list().is_empty());
        manager.remove(&tool).expect("remove is idempotent");
    }
}
