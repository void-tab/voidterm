//! Write-through hooks for remote files mirrored into the local cache.
//!
//! A remote file opened in the code or Markdown editor is a local mirror path; after the
//! editor writes the mirror atomically, the registered sink pushes the bytes back to the
//! remote host through its SSH agent.

use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};

type Sink = Arc<dyn Fn(&[u8]) -> Result<(), String> + Send + Sync>;

static SINKS: LazyLock<Mutex<HashMap<PathBuf, Sink>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Register the remote writer for a mirrored path.
pub(crate) fn register(path: PathBuf, sink: Sink) {
    if let Ok(mut map) = SINKS.lock() {
        map.insert(path, sink);
    }
}

/// Move a path's remote writer to its new mirror path after a remote rename.
pub(crate) fn rekey(from: &Path, to: &Path) {
    if let Ok(mut map) = SINKS.lock()
        && let Some(sink) = map.remove(from)
    {
        map.insert(to.to_path_buf(), sink);
    }
}

/// Called after a local write succeeded: upload the bytes when this path is remote.
pub(crate) fn written(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let sink = SINKS.lock().ok().and_then(|map| map.get(path).cloned());
    if let Some(sink) = sink {
        sink(bytes).map_err(io::Error::other)?;
    }
    Ok(())
}
