//! Per-plugin JSON key-value storage.
//!
//! Each plugin owns one `storage.json` file inside its data directory, holding a JSON object of
//! string keys to arbitrary JSON values. The store is bounded so a plugin cannot grow it without
//! limit, and saves are atomic: the previous file is replaced only after a complete new file has
//! been written.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::fsutil;

/// File name inside the plugin data directory.
const STORAGE_FILE: &str = "storage.json";

/// Maximum length of one key in bytes.
pub const MAX_KEY_BYTES: usize = 256;
/// Maximum serialized size of one value in bytes.
pub const MAX_VALUE_BYTES: usize = 64 * 1024;
/// Maximum serialized size of the whole store in bytes.
pub const MAX_TOTAL_BYTES: usize = 4 * 1024 * 1024;
/// Maximum number of keys in one store.
pub const MAX_KEYS: usize = 10_000;

/// Serialized size of an empty JSON object: `{}`.
const EMPTY_OBJECT_BYTES: usize = 2;

/// One stored value and its serialized sizes.
#[derive(Debug)]
struct Entry {
    value: Value,
    encoded_key: usize,
    encoded_value: usize,
}

/// A per-plugin JSON key-value store.
///
/// [`open`](Self::open) reads `<dir>/storage.json`; a missing file starts an empty store. Changes
/// stay in memory until [`save`](Self::save), which writes atomically with restrictive
/// permissions.
#[derive(Debug)]
pub struct PluginStorage {
    dir: PathBuf,
    entries: BTreeMap<String, Entry>,
    /// Exact serialized size of the object, maintained incrementally.
    total_bytes: usize,
}

impl PluginStorage {
    /// Open the store in `dir`, or start empty when `storage.json` does not exist.
    ///
    /// Existing contents are validated against the same limits as [`set`](Self::set); an
    /// unreadable or malformed file is reported as [`StorageError::Corrupt`].
    pub fn open(dir: &Path) -> Result<Self, StorageError> {
        let path = dir.join(STORAGE_FILE);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    dir: dir.to_path_buf(),
                    entries: BTreeMap::new(),
                    total_bytes: EMPTY_OBJECT_BYTES,
                });
            }
            Err(source) => return Err(io_error(&path, source)),
        };
        if bytes.len() > MAX_TOTAL_BYTES {
            return Err(StorageError::TooLarge {
                limit: MAX_TOTAL_BYTES,
            });
        }
        let raw: BTreeMap<String, Value> =
            serde_json::from_slice(&bytes).map_err(|source| StorageError::Corrupt {
                path: path.clone(),
                source,
            })?;
        if raw.len() > MAX_KEYS {
            return Err(StorageError::TooManyKeys { limit: MAX_KEYS });
        }
        let mut entries = BTreeMap::new();
        let mut total_bytes = EMPTY_OBJECT_BYTES;
        for (index, (key, value)) in raw.into_iter().enumerate() {
            validate_key(&key)?;
            let encoded_key = serde_json::to_vec(&key).map_err(StorageError::Encode)?;
            let encoded_value = serde_json::to_vec(&value).map_err(StorageError::Encode)?;
            if encoded_value.len() > MAX_VALUE_BYTES {
                return Err(StorageError::ValueTooLarge {
                    key,
                    limit: MAX_VALUE_BYTES,
                });
            }
            if index > 0 {
                total_bytes = grow(total_bytes, 1)?;
            }
            total_bytes = grow(
                total_bytes,
                entry_cost(encoded_key.len(), encoded_value.len()),
            )?;
            entries.insert(
                key,
                Entry {
                    value,
                    encoded_key: encoded_key.len(),
                    encoded_value: encoded_value.len(),
                },
            );
        }
        Ok(Self {
            dir: dir.to_path_buf(),
            entries,
            total_bytes,
        })
    }

    /// Borrow the value stored under `key`.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries.get(key).map(|entry| &entry.value)
    }

    /// Insert or replace `key`.
    ///
    /// Rejects invalid keys and values that would break the store limits, leaving the store
    /// unchanged.
    pub fn set(&mut self, key: String, value: Value) -> Result<(), StorageError> {
        validate_key(&key)?;
        let encoded = serde_json::to_vec(&value).map_err(StorageError::Encode)?;
        if encoded.len() > MAX_VALUE_BYTES {
            return Err(StorageError::ValueTooLarge {
                key,
                limit: MAX_VALUE_BYTES,
            });
        }
        let encoded_len = encoded.len();

        if let Some(entry) = self.entries.get_mut(&key) {
            if encoded_len > entry.encoded_value {
                self.total_bytes = grow(self.total_bytes, encoded_len - entry.encoded_value)?;
            } else {
                self.total_bytes -= entry.encoded_value - encoded_len;
            }
            entry.value = value;
            entry.encoded_value = encoded_len;
            return Ok(());
        }

        if self.entries.len() >= MAX_KEYS {
            return Err(StorageError::TooManyKeys { limit: MAX_KEYS });
        }
        let encoded_key = serde_json::to_vec(&key).map_err(StorageError::Encode)?;
        let comma = if self.entries.is_empty() { 0 } else { 1 };
        let extra = entry_cost(encoded_key.len(), encoded_len) + comma;
        self.total_bytes = grow(self.total_bytes, extra)?;
        self.entries.insert(
            key,
            Entry {
                value,
                encoded_key: encoded_key.len(),
                encoded_value: encoded_len,
            },
        );
        Ok(())
    }

    /// Remove `key`, returning whether it existed.
    pub fn delete(&mut self, key: &str) -> bool {
        let Some(entry) = self.entries.remove(key) else {
            return false;
        };
        if self.entries.is_empty() {
            self.total_bytes = EMPTY_OBJECT_BYTES;
        } else {
            self.total_bytes -= 1 + entry_cost(entry.encoded_key, entry.encoded_value);
        }
        true
    }

    /// All keys starting with `prefix`, in lexicographic order.
    pub fn list(&self, prefix: &str) -> Vec<&str> {
        self.entries
            .keys()
            .map(String::as_str)
            .filter(|key| key.starts_with(prefix))
            .collect()
    }

    /// Number of stored keys.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the store holds no keys.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Write the store to `storage.json` atomically.
    ///
    /// The file and its directory are created with `0600` and `0700` permissions. On failure the
    /// previous file is left untouched and no temporary file remains.
    pub fn save(&self) -> Result<(), StorageError> {
        let path = self.dir.join(STORAGE_FILE);
        let plain: BTreeMap<&str, &Value> = self
            .entries
            .iter()
            .map(|(key, entry)| (key.as_str(), &entry.value))
            .collect();
        let bytes = serde_json::to_vec(&plain).map_err(StorageError::Encode)?;
        debug_assert_eq!(
            bytes.len(),
            self.total_bytes,
            "storage size accounting drifted"
        );
        if bytes.len() > MAX_TOTAL_BYTES {
            return Err(StorageError::TooLarge {
                limit: MAX_TOTAL_BYTES,
            });
        }
        fsutil::write_atomic_private(&path, &bytes).map_err(|source| io_error(&path, source))
    }
}

/// Errors from [`PluginStorage`].
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    /// A filesystem operation failed.
    #[error("storage io error at `{path}`: {source}")]
    Io { path: PathBuf, source: io::Error },
    /// The key is the empty string.
    #[error("storage key is empty")]
    EmptyKey,
    /// The key exceeds [`MAX_KEY_BYTES`].
    #[error("storage key `{key}` exceeds {limit} bytes")]
    KeyTooLong { key: String, limit: usize },
    /// The key contains a control character.
    #[error("storage key `{0}` contains a control character")]
    KeyControl(String),
    /// One value exceeds [`MAX_VALUE_BYTES`].
    #[error("storage value for key `{key}` exceeds {limit} bytes")]
    ValueTooLarge { key: String, limit: usize },
    /// The store exceeds [`MAX_TOTAL_BYTES`].
    #[error("storage exceeds {limit} bytes in total")]
    TooLarge { limit: usize },
    /// The store exceeds [`MAX_KEYS`].
    #[error("storage has more than {limit} keys")]
    TooManyKeys { limit: usize },
    /// `storage.json` is not a JSON object or is otherwise unreadable as a store.
    #[error("storage file `{path}` is corrupt: {source}")]
    Corrupt {
        path: PathBuf,
        source: serde_json::Error,
    },
    /// A key or value could not be serialized.
    #[error("storage entry could not be encoded: {0}")]
    Encode(serde_json::Error),
}

fn validate_key(key: &str) -> Result<(), StorageError> {
    if key.is_empty() {
        return Err(StorageError::EmptyKey);
    }
    if key.len() > MAX_KEY_BYTES {
        return Err(StorageError::KeyTooLong {
            key: key.to_owned(),
            limit: MAX_KEY_BYTES,
        });
    }
    if key.chars().any(char::is_control) {
        return Err(StorageError::KeyControl(key.to_owned()));
    }
    Ok(())
}

/// Serialized bytes of one `"key":value` member, excluding the separating comma.
fn entry_cost(encoded_key_len: usize, encoded_value_len: usize) -> usize {
    encoded_key_len + 1 + encoded_value_len
}

/// Add `extra` to the tracked size, enforcing [`MAX_TOTAL_BYTES`].
fn grow(total: usize, extra: usize) -> Result<usize, StorageError> {
    let next = total.checked_add(extra).ok_or(StorageError::TooLarge {
        limit: MAX_TOTAL_BYTES,
    })?;
    if next > MAX_TOTAL_BYTES {
        return Err(StorageError::TooLarge {
            limit: MAX_TOTAL_BYTES,
        });
    }
    Ok(next)
}

fn io_error(path: &Path, source: io::Error) -> StorageError {
    StorageError::Io {
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture() -> (tempfile::TempDir, PluginStorage) {
        let dir = tempfile::tempdir().expect("tempdir");
        let storage = PluginStorage::open(dir.path()).expect("open");
        (dir, storage)
    }

    fn temp_files(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .expect("read_dir")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| name.ends_with(".tmp"))
            .collect()
    }

    #[test]
    fn round_trips_and_reloads() {
        let (dir, mut storage) = fixture();
        assert!(storage.is_empty());
        assert_eq!(storage.len(), 0);
        assert!(storage.get("alpha").is_none());

        storage
            .set("alpha".into(), serde_json::json!({ "count": 1 }))
            .expect("set alpha");
        storage
            .set("beta".into(), Value::from("two"))
            .expect("set beta");
        assert_eq!(storage.len(), 2);
        storage.save().expect("save");

        let mut reloaded = PluginStorage::open(dir.path()).expect("reload");
        assert_eq!(
            reloaded.get("alpha"),
            Some(&serde_json::json!({ "count": 1 }))
        );
        assert_eq!(reloaded.get("beta"), Some(&Value::from("two")));
        assert_eq!(reloaded.list(""), vec!["alpha", "beta"]);
        assert!(reloaded.delete("alpha"));
        assert!(!reloaded.delete("alpha"));
        assert_eq!(reloaded.len(), 1);
        reloaded.save().expect("save");

        let reloaded = PluginStorage::open(dir.path()).expect("reload again");
        assert!(reloaded.get("alpha").is_none());
        assert_eq!(reloaded.get("beta"), Some(&Value::from("two")));
    }

    #[test]
    fn accounts_for_escaped_keys() {
        let (dir, mut storage) = fixture();
        for key in ["quote\"key", "back\\slash", "emoji-🔑"] {
            storage.set(key.into(), Value::Null).expect("set");
        }
        storage.save().expect("save");
        let reloaded = PluginStorage::open(dir.path()).expect("reload");
        assert_eq!(
            reloaded.list(""),
            vec!["back\\slash", "emoji-🔑", "quote\"key"]
        );
    }

    #[test]
    fn lists_prefixes_in_order() {
        let (_dir, mut storage) = fixture();
        for key in ["c", "a/x", "b", "a/2", "ab"] {
            storage.set(key.into(), Value::Null).expect("set");
        }
        assert_eq!(storage.list(""), vec!["a/2", "a/x", "ab", "b", "c"]);
        assert_eq!(storage.list("a/"), vec!["a/2", "a/x"]);
        assert_eq!(storage.list("a"), vec!["a/2", "a/x", "ab"]);
        assert!(storage.list("z").is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn save_creates_private_files_atomically() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().expect("tempdir");
        let data = root.path().join("data");
        let mut storage = PluginStorage::open(&data).expect("open");
        storage
            .set("key".into(), Value::from("value"))
            .expect("set");
        storage.save().expect("save");

        let file = data.join(STORAGE_FILE);
        let mode = |path: &Path| fs::metadata(path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode(&data), 0o700);
        assert_eq!(mode(&file), 0o600);
        assert!(temp_files(&data).is_empty());
        let stored: serde_json::Value =
            serde_json::from_slice(&fs::read(&file).expect("read")).expect("json");
        assert_eq!(stored["key"], serde_json::json!("value"));
    }

    #[cfg(unix)]
    #[test]
    fn failed_save_leaves_no_partial_file() {
        let root = tempfile::tempdir().expect("tempdir");
        let data = root.path().join("data");
        let mut storage = PluginStorage::open(&data).expect("open");
        storage.set("key".into(), Value::from(1)).expect("set");
        storage.save().expect("save");

        let target = data.join(STORAGE_FILE);
        fs::remove_file(&target).expect("remove target");
        fs::create_dir(&target).expect("target dir");
        fs::write(target.join("keep"), b"keep").expect("keep");

        let error = storage.save().expect_err("save must fail");
        assert!(matches!(error, StorageError::Io { .. }));
        assert!(target.is_dir());
        assert!(target.join("keep").is_file());
        assert!(temp_files(&data).is_empty());
    }

    #[test]
    fn rejects_invalid_keys() {
        let (_dir, mut storage) = fixture();
        assert!(matches!(
            storage.set(String::new(), Value::Null),
            Err(StorageError::EmptyKey)
        ));
        let long = "k".repeat(MAX_KEY_BYTES + 1);
        assert!(matches!(
            storage.set(long, Value::Null),
            Err(StorageError::KeyTooLong {
                limit: MAX_KEY_BYTES,
                ..
            })
        ));
        assert!(matches!(
            storage.set("a\nb".into(), Value::Null),
            Err(StorageError::KeyControl(_))
        ));
        assert!(storage.is_empty());

        storage
            .set("k".repeat(MAX_KEY_BYTES), Value::Null)
            .expect("maximum key accepted");
        assert_eq!(storage.len(), 1);
    }

    #[test]
    fn rejects_oversized_values() {
        let (_dir, mut storage) = fixture();
        storage.set("keep".into(), Value::from(1)).expect("set");

        let max = Value::String("x".repeat(MAX_VALUE_BYTES - 2));
        assert_eq!(
            serde_json::to_vec(&max).expect("encode").len(),
            MAX_VALUE_BYTES
        );
        storage
            .set("max".into(), max)
            .expect("maximum value accepted");

        let too_big = Value::String("x".repeat(MAX_VALUE_BYTES - 1));
        assert!(matches!(
            storage.set("keep".into(), too_big),
            Err(StorageError::ValueTooLarge {
                limit: MAX_VALUE_BYTES,
                ..
            })
        ));
        assert_eq!(storage.get("keep"), Some(&Value::from(1)));
        assert_eq!(storage.len(), 2);
    }

    #[test]
    fn rejects_too_many_keys() {
        let (_dir, mut storage) = fixture();
        for index in 0..MAX_KEYS {
            storage
                .set(format!("key-{index}"), Value::Null)
                .expect("set");
        }
        assert_eq!(storage.len(), MAX_KEYS);
        storage
            .set("key-0".into(), Value::from("replaced"))
            .expect("replacing an existing key stays within the limit");
        assert!(matches!(
            storage.set("one-too-many".into(), Value::Null),
            Err(StorageError::TooManyKeys { limit: MAX_KEYS })
        ));
        assert_eq!(storage.len(), MAX_KEYS);
    }

    #[test]
    fn rejects_oversized_store() {
        let (_dir, mut storage) = fixture();
        let value = Value::String("x".repeat(MAX_VALUE_BYTES - 2));

        // 63 values of exactly MAX_VALUE_BYTES each, plus key and object overhead, fit under
        // 4 MiB; the 64th crosses the limit.
        let mut accepted = 0;
        let mut error = None;
        for index in 0..=64 {
            match storage.set(format!("key-{index}"), value.clone()) {
                Ok(()) => accepted += 1,
                Err(err) => {
                    error = Some(err);
                    break;
                }
            }
        }
        assert_eq!(accepted, 63);
        assert!(matches!(
            error,
            Some(StorageError::TooLarge {
                limit: MAX_TOTAL_BYTES
            })
        ));
        assert_eq!(storage.len(), 63);
    }

    #[test]
    fn corrupt_file_is_reported() {
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("data");
        fs::create_dir(&data).expect("dir");
        let path = data.join(STORAGE_FILE);

        fs::write(&path, b"{ not json").expect("write");
        match PluginStorage::open(&data) {
            Err(StorageError::Corrupt { path: reported, .. }) => assert_eq!(reported, path),
            other => panic!("expected corrupt error, got {other:?}"),
        }

        fs::write(&path, b"[1, 2]").expect("write");
        assert!(matches!(
            PluginStorage::open(&data),
            Err(StorageError::Corrupt { .. })
        ));
    }

    #[test]
    fn load_rejects_invalid_entries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("data");
        fs::create_dir(&data).expect("dir");
        let path = data.join(STORAGE_FILE);

        fs::write(&path, br#"{"": 1}"#).expect("write");
        assert!(matches!(
            PluginStorage::open(&data),
            Err(StorageError::EmptyKey)
        ));

        fs::write(&path, br#"{"key": "value"}"#).expect("write");
        let storage = PluginStorage::open(&data).expect("valid file");
        assert_eq!(storage.len(), 1);
    }
}
