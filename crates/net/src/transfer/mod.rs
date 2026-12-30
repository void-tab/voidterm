//! Chunked file transfers over a shell-like byte stream.
//!
//! The engine is transport agnostic: callers provide a [`TransferIo`] that writes commands to a
//! shell and reads the shell's output. Uploads stream base64 chunks through `printf` into a
//! remote temporary file, decode there, and compare the remote SHA-256 with the local one.
//! Downloads frame `base64` output between nonce-suffixed markers, discard prompt/echo noise
//! before the last BEGIN, and decode incrementally into a local temporary file.
//!
//! Markers are anchored at the start of a line. In `remote_pty` mode the tty echoes the command
//! line, so a marker can appear as part of the echoed command; taking the last BEGIN before END
//! discards that copy.
//!
//! A transfer runs on its own thread. [`TransferService::upload`] and
//! [`TransferService::download`] validate their arguments, open the local side, allocate an ID,
//! and return immediately; progress and completion arrive on the event channel. Cancellation is
//! cooperative: the worker checks the flag between chunks and on every read.

use std::{
    collections::HashMap,
    fs::File,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

use crossbeam_channel::Sender;

use crate::NetError;

mod base64;
mod engine;
mod frame;

#[cfg(test)]
mod tests;

/// Default upload chunk size, in raw bytes.
pub const DEFAULT_CHUNK: usize = 2048;

/// Largest upload chunk a caller may request, in raw bytes.
///
/// The worker allocates one buffer of this size, so an unbounded caller value could abort
/// the process on allocation failure.
pub const MAX_CHUNK: usize = 1024 * 1024;

/// Default cap on the size of a transferred file, in decoded bytes.
///
/// The cap is always on: a transfer a peer can grow without bound ends with the process being
/// killed, so there is deliberately no way to switch it off. Sixty-four megabytes covers the
/// archives and images people actually move through a terminal while keeping the memory a
/// transfer needs bounded. The payload travels base64 encoded, so the bytes on the wire
/// outgrow the file; the engine allows twice the cap for that encoded form.
pub const DEFAULT_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Per-read timeout handed to [`TransferIo::read`].
pub const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// Identifies a transfer for progress, cancellation, and listing.
pub type TransferId = u64;

/// The direction of a transfer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferDirection {
    Upload,
    Download,
}

/// How a transfer came to rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferState {
    Running,
    Completed,
    Failed,
    Cancelled,
}

/// The byte channel used by the transfer engine.
///
/// `write` sends shell commands; `read` returns whatever output is available, waiting at most
/// `timeout`. Implementations should return an error on timeout rather than an empty vector, but
/// an empty vector is also treated as a missing marker and fails the transfer.
pub trait TransferIo: Send {
    fn write(&mut self, bytes: &[u8]) -> Result<(), NetError>;
    fn read(&mut self, timeout: Duration) -> Result<Vec<u8>, NetError>;
}

/// Transfer tuning and framing parameters.
#[derive(Clone, Debug)]
pub struct TransferConfig {
    /// Raw bytes per upload chunk.
    pub chunk: usize,
    /// 128-bit transfer nonce, embedded in the framing markers and the upload temp name.
    pub nonce: String,
    /// Compare the remote SHA-256 with the local digest.
    pub verify: bool,
    /// Maximum size of the transferred file, in decoded bytes.
    ///
    /// `0` selects [`DEFAULT_MAX_BYTES`]. The cap cannot be lifted: an uncapped transfer lets
    /// a peer stream until the process runs out of memory.
    pub max_bytes: u64,
}

impl Default for TransferConfig {
    fn default() -> Self {
        Self {
            chunk: DEFAULT_CHUNK,
            nonce: String::new(),
            verify: true,
            max_bytes: DEFAULT_MAX_BYTES,
        }
    }
}

/// The size cap a transfer runs under.
///
/// `0` means "use the default" rather than "no limit": the engine has no unlimited mode,
/// because a peer that keeps streaming would otherwise grow the buffer until the process is
/// killed.
fn effective_max_bytes(configured: u64) -> u64 {
    if configured == 0 {
        DEFAULT_MAX_BYTES
    } else {
        configured
    }
}

/// Progress and terminal notifications for transfers.
#[derive(Clone, Debug)]
pub enum TransferEvent {
    Progress {
        transfer: TransferId,
        direction: TransferDirection,
        bytes: u64,
        total: u64,
    },
    Completed {
        transfer: TransferId,
        path: String,
        sha256: String,
    },
    Failed {
        transfer: TransferId,
        error: String,
    },
}

/// A snapshot of one transfer, active or recent.
#[derive(Clone, Debug)]
pub struct TransferInfo {
    pub id: TransferId,
    pub direction: TransferDirection,
    pub local: PathBuf,
    pub remote: String,
    pub bytes: u64,
    pub total: u64,
    pub state: TransferState,
    pub sha256: Option<String>,
    pub error: Option<String>,
}

struct Record {
    info: TransferInfo,
    cancel: Arc<AtomicBool>,
}

struct ServiceInner {
    records: Mutex<HashMap<TransferId, Record>>,
    next_id: AtomicU64,
}

impl ServiceInner {
    fn update(&self, id: TransferId, f: impl FnOnce(&mut TransferInfo)) {
        let mut records = self.lock();
        if let Some(record) = records.get_mut(&id) {
            f(&mut record.info);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<TransferId, Record>> {
        self.records.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Allocates transfer IDs and drives transfers on worker threads.
#[derive(Clone)]
pub struct TransferService {
    events: Sender<TransferEvent>,
    inner: Arc<ServiceInner>,
}

impl TransferService {
    pub fn new(events: Sender<TransferEvent>) -> Self {
        Self {
            events,
            inner: Arc::new(ServiceInner {
                records: Mutex::new(HashMap::new()),
                next_id: AtomicU64::new(1),
            }),
        }
    }

    /// Start an upload from `local` to `remote`. Returns as soon as the worker is running.
    pub fn upload(
        &self,
        local: impl AsRef<Path>,
        remote: &str,
        io: impl TransferIo + 'static,
        config: TransferConfig,
    ) -> Result<TransferId, NetError> {
        validate(remote, &config)?;
        let local = local.as_ref().to_path_buf();
        let file = File::open(&local)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(NetError::Invalid(format!(
                "{} is not a regular file",
                local.display()
            )));
        }
        let limit = effective_max_bytes(config.max_bytes);
        if metadata.len() > limit {
            return Err(NetError::Transfer(format!(
                "{} is {} bytes, above the {} byte limit",
                local.display(),
                metadata.len(),
                limit
            )));
        }
        let total = metadata.len();
        let id = self.allocate(TransferInfo {
            id: 0,
            direction: TransferDirection::Upload,
            local: local.clone(),
            remote: remote.to_string(),
            bytes: 0,
            total,
            state: TransferState::Running,
            sha256: None,
            error: None,
        });
        let cancel = self.cancel_flag(id)?;
        let inner = Arc::clone(&self.inner);
        let events = self.events.clone();
        let completed_path = local.display().to_string();
        let remote = remote.to_string();
        let spawn = thread::Builder::new()
            .name(format!("transfer-{id}"))
            .spawn(move || {
                let result =
                    engine::run_upload(id, file, &remote, io, &config, &cancel, &events, &inner);
                finish(id, result, &inner, &events, completed_path);
            });
        if let Err(error) = spawn {
            self.inner.lock().remove(&id);
            return Err(NetError::Io(error));
        }
        Ok(id)
    }

    /// Start a download from `remote` into `local`. Returns as soon as the worker is running.
    ///
    /// Data is written to a sibling temporary file and renamed on success, so a failed transfer
    /// never leaves a partial file at `local`.
    pub fn download(
        &self,
        remote: &str,
        local: impl AsRef<Path>,
        io: impl TransferIo + 'static,
        config: TransferConfig,
    ) -> Result<TransferId, NetError> {
        validate(remote, &config)?;
        let local = local.as_ref().to_path_buf();
        let parent = local.parent().unwrap_or_else(|| Path::new("."));
        let name = local
            .file_name()
            .ok_or_else(|| NetError::Invalid("local path has no file name".into()))?;
        let mut temp_name = std::ffi::OsString::from(".");
        temp_name.push(name);
        temp_name.push(format!(".vt_dl_{}", config.nonce));
        let temp = parent.join(temp_name);
        let cleanup_temp = temp.clone();
        let file = File::create(&temp)?;
        let id = self.allocate(TransferInfo {
            id: 0,
            direction: TransferDirection::Download,
            local: local.clone(),
            remote: remote.to_string(),
            bytes: 0,
            total: 0,
            state: TransferState::Running,
            sha256: None,
            error: None,
        });
        let cancel = self.cancel_flag(id)?;
        let inner = Arc::clone(&self.inner);
        let events = self.events.clone();
        let completed_path = local.display().to_string();
        let remote = remote.to_string();
        let local_for_worker = local.clone();
        let spawn = thread::Builder::new()
            .name(format!("transfer-{id}"))
            .spawn(move || {
                let result =
                    engine::run_download(id, file, &remote, io, &config, &cancel, &events, &inner);
                let result = match result {
                    Ok(sha) => {
                        let renamed = std::fs::rename(&temp, &local_for_worker);
                        match renamed {
                            Ok(()) => Ok(sha),
                            Err(error) => {
                                let _ = std::fs::remove_file(&temp);
                                Err(Failure::Error(format!(
                                    "rename {} to {}: {error}",
                                    temp.display(),
                                    local_for_worker.display()
                                )))
                            }
                        }
                    }
                    Err(failure) => {
                        let _ = std::fs::remove_file(&temp);
                        Err(failure)
                    }
                };
                finish(id, result, &inner, &events, completed_path);
            });
        if let Err(error) = spawn {
            let _ = std::fs::remove_file(&cleanup_temp);
            self.inner.lock().remove(&id);
            return Err(NetError::Io(error));
        }
        Ok(id)
    }

    /// Ask a running transfer to stop. The worker reports `Failed` with `cancelled`.
    pub fn cancel(&self, id: TransferId) {
        let records = self.inner.lock();
        if let Some(record) = records.get(&id) {
            record.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// Snapshot every transfer this service knows about, ordered by ID.
    pub fn list(&self) -> Vec<TransferInfo> {
        let records = self.inner.lock();
        let mut list: Vec<_> = records.values().map(|record| record.info.clone()).collect();
        list.sort_by_key(|info| info.id);
        list
    }

    fn allocate(&self, mut info: TransferInfo) -> TransferId {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        info.id = id;
        let record = Record {
            info,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        self.inner.lock().insert(id, record);
        id
    }

    fn cancel_flag(&self, id: TransferId) -> Result<Arc<AtomicBool>, NetError> {
        self.inner
            .lock()
            .get(&id)
            .map(|record| Arc::clone(&record.cancel))
            .ok_or(NetError::NotFound)
    }
}

fn validate(remote: &str, config: &TransferConfig) -> Result<(), NetError> {
    if remote.is_empty() {
        return Err(NetError::Invalid("empty remote path".into()));
    }
    if config.chunk == 0 {
        return Err(NetError::Invalid(
            "chunk size must be greater than zero".into(),
        ));
    }
    if config.chunk > MAX_CHUNK {
        return Err(NetError::Invalid(format!(
            "chunk size must be at most {MAX_CHUNK} bytes"
        )));
    }
    if config.nonce.is_empty() {
        return Err(NetError::Invalid("transfer nonce is required".into()));
    }
    if !config
        .nonce
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(NetError::Invalid(
            "transfer nonce must be ASCII alphanumeric, '-' or '_'".into(),
        ));
    }
    Ok(())
}

#[derive(Debug)]
enum Failure {
    Cancelled,
    Error(String),
}

impl Failure {
    fn error(error: impl Into<String>) -> Self {
        Self::Error(error.into())
    }
}

fn io_failure(error: std::io::Error) -> Failure {
    Failure::Error(error.to_string())
}

fn net_failure(error: NetError) -> Failure {
    Failure::Error(error.to_string())
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), Failure> {
    if cancel.load(Ordering::SeqCst) {
        Err(Failure::Cancelled)
    } else {
        Ok(())
    }
}

fn emit_progress(
    events: &Sender<TransferEvent>,
    id: TransferId,
    direction: TransferDirection,
    bytes: u64,
    total: u64,
) {
    let _ = events.send(TransferEvent::Progress {
        transfer: id,
        direction,
        bytes,
        total,
    });
}

fn finish(
    id: TransferId,
    result: Result<String, Failure>,
    inner: &ServiceInner,
    events: &Sender<TransferEvent>,
    path: String,
) {
    match result {
        Ok(sha256) => {
            inner.update(id, |info| {
                info.state = TransferState::Completed;
                info.sha256 = Some(sha256.clone());
                info.total = info.bytes;
            });
            let _ = events.send(TransferEvent::Completed {
                transfer: id,
                path,
                sha256,
            });
        }
        Err(Failure::Cancelled) => {
            inner.update(id, |info| {
                info.state = TransferState::Cancelled;
                info.error = Some("cancelled".into());
            });
            let _ = events.send(TransferEvent::Failed {
                transfer: id,
                error: "cancelled".into(),
            });
        }
        Err(Failure::Error(error)) => {
            inner.update(id, |info| {
                info.state = TransferState::Failed;
                info.error = Some(error.clone());
            });
            let _ = events.send(TransferEvent::Failed {
                transfer: id,
                error,
            });
        }
    }
}
