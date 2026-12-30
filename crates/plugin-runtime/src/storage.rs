//! Per-plugin key-value storage.
//!
//! Each plugin owns one `storage.json` inside its data directory. The store is bounded by
//! the `plugin` crate's limits and every change is written atomically, so a plugin that is
//! killed mid-write never leaves a half-written store behind.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};

use plugin::{PluginId, RpcError, storage::PluginStorage};
use serde_json::Value;

/// The stores of every plugin that has used storage.
pub(crate) struct PluginStores {
    /// The directory the plugin data lives in.
    root: PathBuf,
    stores: Mutex<HashMap<PluginId, PluginStorage>>,
}

impl Default for PluginStores {
    fn default() -> Self {
        Self::new(plugin::install::data_dir())
    }
}

impl PluginStores {
    /// The stores under `root`.
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            root,
            stores: Mutex::new(HashMap::new()),
        }
    }

    /// Read one key from a plugin's store.
    pub(crate) fn get(&self, plugin: &PluginId, key: &str) -> Result<Option<Value>, RpcError> {
        let mut stores = self.lock();
        let store = self.entry(&mut stores, plugin)?;
        Ok(store.get(key).cloned())
    }

    /// Write one key and persist the store.
    pub(crate) fn set(&self, plugin: &PluginId, key: String, value: Value) -> Result<(), RpcError> {
        let mut stores = self.lock();
        let store = self.entry(&mut stores, plugin)?;
        store.set(key, value).map_err(storage_error)?;
        store.save().map_err(storage_error)
    }

    /// Remove one key and persist the store.
    pub(crate) fn delete(&self, plugin: &PluginId, key: &str) -> Result<bool, RpcError> {
        let mut stores = self.lock();
        let store = self.entry(&mut stores, plugin)?;
        let removed = store.delete(key);
        store.save().map_err(storage_error)?;
        Ok(removed)
    }

    /// The keys of a plugin's store, optionally filtered by a prefix.
    pub(crate) fn list(&self, plugin: &PluginId, prefix: &str) -> Result<Vec<String>, RpcError> {
        let mut stores = self.lock();
        let store = self.entry(&mut stores, plugin)?;
        Ok(store.list(prefix).into_iter().map(str::to_owned).collect())
    }

    /// The store of one plugin, opened on first use.
    fn entry<'a>(
        &self,
        stores: &'a mut HashMap<PluginId, PluginStorage>,
        plugin: &PluginId,
    ) -> Result<&'a mut PluginStorage, RpcError> {
        if !stores.contains_key(plugin) {
            let store = PluginStorage::open(&self.data_dir(plugin)).map_err(storage_error)?;
            stores.insert(plugin.clone(), store);
        }
        Ok(stores.get_mut(plugin).expect("store was just inserted"))
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<PluginId, PluginStorage>> {
        self.stores
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl PluginStores {
    /// The directory holding one plugin's data.
    fn data_dir(&self, plugin: &PluginId) -> PathBuf {
        self.root.join("plugins").join(plugin.as_str())
    }
}

fn storage_error(error: plugin::storage::StorageError) -> RpcError {
    RpcError::internal(error.to_string())
}
