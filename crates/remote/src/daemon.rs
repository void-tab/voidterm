//! The persistent per-host agent daemon.
//!
//! One daemon runs per user per host, listening on an owner-only Unix socket named for
//! the protocol major. The local client reaches it through a short-lived SSH stdio
//! proxy. The daemon owns remote PTYs, filesystem operations, watches, search, git state
//! and the PTY output ring buffers; sessions survive a dropped proxy connection for a
//! reconnect grace window so a client can reattach and replay output.
//!
//! The PTY pump runs on its own thread. Filesystem/search/git/tree work runs on a
//! bounded worker pool with a per-connection in-flight limit; nothing blocking runs on
//! the PTY loop.

use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read, Write},
    net::Shutdown,
    os::unix::{
        fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, Sender, TryRecvError, TrySendError, bounded, unbounded};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use sha2::Digest as _;
use term::{Pty, PtyEvent, marker_gate::MarkerGate};
use workspace_fs::{FileChange, TreeScanner};

use crate::{
    paths,
    protocol::{
        self, ATTACH, ATTACHED, AttachEntry, AttachRequest, AttachStatus, Attached, CANCEL,
        CHUNK_SIZE, CLOSE, CLOSED, COPY, DATA, DirEntry, DirListing, ERROR, Encoder, EntryKind,
        ErrorCode, ErrorInfo, FS_CHANGED, FsChanged, GIT_INFO, GIT_INFO_RESULT, GitInfoRequest,
        GitInfoResult, HELLO, Hello, INPUT, LIST_DIR, LIST_DIR_RESULT, MAX_CHUNK_SIZE, MAX_FRAME,
        MKDIR, OK, OPEN, OPENED, OpId, OpPathRequest, OpTwoPathsRequest, OpenRequest, PING, PONG,
        READ, READ_CHUNK, READ_END, REMOVE, RENAME, RESIZE, SEARCH, SEARCH_DONE, SEARCH_RESULT,
        SHUTDOWN, STAT, STAT_RESULT, SearchDone, SearchRequest, Stat, StatRequest, TREE_SCAN,
        TREE_SCAN_RESULT, TreeScanRequest, UNWATCH, WATCH, WRITE_ABORT, WRITE_ACK, WRITE_BEGIN,
        WRITE_CHUNK, WRITE_COMMIT, WRITE_READY, WatchRequest, WriteAck, WriteBeginRequest,
        WriteChunkRequest, WriteCommitRequest, WriteReady, WriteReadyStatus, chunk_checksum,
        decode_ok, encode_data, encode_ok, encode_search_hits, encode_tree_rows, read_frame,
        write_frame,
    },
};

/// Default reconnect grace: a session with no attached client survives this long.
pub const DEFAULT_RECONNECT_GRACE: Duration = Duration::from_secs(120);
/// Default idle exit: a daemon with no clients and no sessions exits after this long.
pub const DEFAULT_IDLE_EXIT: Duration = Duration::from_secs(60);
/// Default worker threads for filesystem/search/git/tree work.
pub const DEFAULT_WORKERS: usize = 6;
/// Default maximum in-flight filesystem requests per connection.
pub const DEFAULT_IN_FLIGHT: usize = 64;
/// Default per-PTY output ring buffer.
pub const DEFAULT_RING_BYTES: usize = 4 * 1024 * 1024;
/// Default watchers per connection.
pub const DEFAULT_WATCH_LIMIT: usize = 16;
/// Default concurrent write transfers per connection.
pub const DEFAULT_TRANSFER_LIMIT: usize = 4;

const OUTBOUND_CAPACITY: usize = 256;
const TASK_QUEUE: usize = 512;
const TRANSFER_QUEUE: usize = 32;
const WATCH_QUEUE: usize = 1024;
const MAX_WATCH_PATHS: usize = 256;
const WATCH_DEBOUNCE: Duration = Duration::from_millis(120);
const WATCH_MAX_DELAY: Duration = Duration::from_millis(500);
const GIT_CACHE_TTL: Duration = Duration::from_millis(2000);
const OP_MEMO_TTL: Duration = Duration::from_secs(600);
const OP_MEMO_LIMIT: usize = 2048;
const PTY_TICK: Duration = Duration::from_millis(2);
const ACCEPT_TICK: Duration = Duration::from_millis(10);
const REPLAY_CHUNK: usize = 64 * 1024;

/// Daemon timing and quota settings. Environment overrides exist for tests.
#[derive(Clone, Debug)]
pub struct DaemonConfig {
    pub reconnect_grace: Duration,
    pub idle_exit: Duration,
    pub workers: usize,
    pub max_in_flight: usize,
    pub ring_bytes: usize,
    pub watch_limit: usize,
    pub transfer_limit: usize,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            reconnect_grace: DEFAULT_RECONNECT_GRACE,
            idle_exit: DEFAULT_IDLE_EXIT,
            workers: DEFAULT_WORKERS,
            max_in_flight: DEFAULT_IN_FLIGHT,
            ring_bytes: DEFAULT_RING_BYTES,
            watch_limit: DEFAULT_WATCH_LIMIT,
            transfer_limit: DEFAULT_TRANSFER_LIMIT,
        }
    }
}

impl DaemonConfig {
    /// Read the daemon's environment overrides (seconds as floats), keeping defaults
    /// for anything unset or unparseable.
    pub fn from_env() -> Self {
        let mut config = Self::default();
        if let Some(seconds) = env_secs("VOIDTERM_REMOTE_RECONNECT_GRACE_SECS") {
            config.reconnect_grace = seconds;
        }
        if let Some(seconds) = env_secs("VOIDTERM_REMOTE_IDLE_EXIT_SECS") {
            config.idle_exit = seconds;
        }
        if let Some(workers) = env_usize("VOIDTERM_REMOTE_WORKERS")
            && workers > 0
        {
            config.workers = workers;
        }
        if let Some(limit) = env_usize("VOIDTERM_REMOTE_MAX_IN_FLIGHT") {
            config.max_in_flight = limit;
        }
        if let Some(limit) = env_usize("VOIDTERM_REMOTE_WATCH_LIMIT") {
            config.watch_limit = limit;
        }
        if let Some(limit) = env_usize("VOIDTERM_REMOTE_TRANSFER_LIMIT") {
            config.transfer_limit = limit;
        }
        config
    }
}

fn env_secs(name: &str) -> Option<Duration> {
    std::env::var(name)
        .ok()
        .and_then(|raw| raw.parse::<f64>().ok())
        .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
        .map(Duration::from_secs_f64)
}

fn env_usize(name: &str) -> Option<usize> {
    std::env::var(name).ok().and_then(|raw| raw.parse().ok())
}

/// The daemon once bound to its socket, with its worker pool and PTY loop running.
pub struct Daemon {
    socket: PathBuf,
    listener: Option<UnixListener>,
    shared: Arc<Shared>,
    tasks: Sender<WorkerTask>,
    workers: Option<WorkerPool>,
    pty_thread: Option<JoinHandle<()>>,
}

/// A handle that asks a running daemon to shut down.
#[derive(Clone)]
pub struct DaemonHandle {
    shared: Arc<Shared>,
}

impl DaemonHandle {
    /// Ask the daemon to stop: sessions are killed, clients closed and the socket
    /// removed.
    pub fn shutdown(&self) {
        self.shared.request_shutdown();
    }

    /// Whether the daemon has been asked to stop.
    pub fn is_stopping(&self) -> bool {
        self.shared.stop.load(Ordering::Acquire)
    }
}

impl Daemon {
    /// Bind the daemon socket and start the PTY loop and worker pool.
    ///
    /// Fails when a live daemon already owns the socket; a stale socket file is removed.
    pub fn bind(socket: &Path, config: DaemonConfig) -> io::Result<Self> {
        if let Some(parent) = socket.parent() {
            paths::ensure_private_dir(parent)?;
        }
        if UnixStream::connect(socket).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("an agent daemon is already running at {}", socket.display()),
            ));
        }
        match fs::remove_file(socket) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let listener = UnixListener::bind(socket)?;
        fs::set_permissions(socket, fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;

        let (pty_tx, pty_rx) = unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        let hello = Hello {
            major: protocol::PROTOCOL_MAJOR,
            minor: protocol::PROTOCOL_MINOR,
            capabilities: protocol::caps::ALL,
            platform: format!("{}/{}", std::env::consts::OS, std::env::consts::ARCH),
            uid: rustix::process::getuid().as_raw(),
            pid: std::process::id(),
            binary_hash: current_binary_hash(),
        };
        let shared = Arc::new(Shared {
            config: config.clone(),
            hello,
            stop,
            conns: Mutex::new(HashMap::new()),
            next_conn: AtomicU64::new(1),
            next_stable: AtomicU64::new(1),
            next_transfer: AtomicU32::new(1),
            pty_tx,
            cancels: Mutex::new(HashMap::new()),
            transfers: Mutex::new(HashMap::new()),
            watches: Mutex::new(HashMap::new()),
            git_cache: Mutex::new(HashMap::new()),
            op_memo: Mutex::new(HashMap::new()),
            mutation_lock: Mutex::new(()),
            commit_lock: Mutex::new(()),
        });

        let workers = WorkerPool::spawn(config.workers);
        let tasks = workers.sender();
        let pty_thread = {
            let shared = Arc::clone(&shared);
            let config = config.clone();
            thread::Builder::new()
                .name("agent-pty".to_owned())
                .spawn(move || pty_loop(shared, config, pty_rx))?
        };

        Ok(Self {
            socket: socket.to_path_buf(),
            listener: Some(listener),
            shared,
            tasks,
            workers: Some(workers),
            pty_thread: Some(pty_thread),
        })
    }

    /// The socket path the daemon is bound to.
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// A handle that can ask this daemon to stop.
    pub fn handle(&self) -> DaemonHandle {
        DaemonHandle {
            shared: Arc::clone(&self.shared),
        }
    }

    /// Accept connections until shutdown or idle exit.
    pub fn run(mut self) -> io::Result<()> {
        let listener = self
            .listener
            .take()
            .ok_or_else(|| io::Error::other("daemon has no listener"))?;
        loop {
            if self.shared.stop.load(Ordering::Acquire) {
                break;
            }
            match listener.accept() {
                Ok((stream, _)) => self.accept(stream),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(ACCEPT_TICK);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => {
                    tracing::warn!(%error, "agent daemon: accept failed");
                    thread::sleep(ACCEPT_TICK);
                }
            }
        }
        drop(listener);
        self.shared.close_all_connections();
        let _ = fs::remove_file(&self.socket);
        if let Some(handle) = self.pty_thread.take() {
            let _ = handle.join();
        }
        // Dropping the pool sends each worker its stop token and joins it.
        self.workers.take();
        Ok(())
    }

    fn accept(&self, stream: UnixStream) {
        let peer_uid = match rustix::net::sockopt::socket_peercred(&stream) {
            Ok(credentials) => credentials.uid,
            Err(error) => {
                tracing::warn!(%error, "agent daemon: could not read peer credentials");
                return;
            }
        };
        if peer_uid != rustix::process::getuid() {
            tracing::warn!(
                uid = peer_uid.as_raw(),
                "agent daemon: rejected a peer with another uid"
            );
            return;
        }
        let _ = stream.set_nonblocking(false);
        let writer_stream = match stream.try_clone() {
            Ok(stream) => stream,
            Err(error) => {
                tracing::debug!(%error, "agent daemon: could not clone connection");
                return;
            }
        };
        let shutdown_stream = match stream.try_clone() {
            Ok(stream) => stream,
            Err(error) => {
                tracing::debug!(%error, "agent daemon: could not clone connection");
                return;
            }
        };
        let conn_id = self.shared.next_conn.fetch_add(1, Ordering::Relaxed);
        let (out_tx, out_rx) = bounded::<Outbound>(OUTBOUND_CAPACITY);
        let conn = ConnHandle {
            id: conn_id,
            out: out_tx,
            stream: Arc::new(shutdown_stream),
            closed: Arc::new(AtomicBool::new(false)),
            resources: Arc::new(ConnResources::default()),
        };
        let writer_handle = thread::Builder::new()
            .name(format!("agent-conn-{conn_id}-out"))
            .spawn(move || writer_loop(writer_stream, out_rx));
        let writer_handle = match writer_handle {
            Ok(handle) => handle,
            Err(error) => {
                tracing::warn!(%error, "agent daemon: could not start writer");
                return;
            }
        };
        if let Ok(mut conns) = self.shared.conns.lock() {
            conns.insert(conn_id, conn.clone());
        }
        let hello = self.shared.hello.clone();
        conn.send_frame(HELLO, 0, hello.encode());
        let shared = Arc::clone(&self.shared);
        let task_tx = self.tasks.clone();
        let reader_conn = conn.clone();
        let _reader_handle = thread::Builder::new()
            .name(format!("agent-conn-{conn_id}-in"))
            .spawn(move || {
                let _writer = writer_handle;
                serve_connection(stream, shared, reader_conn, task_tx);
            });
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if self.listener.is_some() || self.pty_thread.is_some() {
            self.shared.request_shutdown();
            self.shared.close_all_connections();
            if let Some(handle) = self.pty_thread.take() {
                let _ = handle.join();
            }
            self.workers.take();
            let _ = fs::remove_file(&self.socket);
        }
    }
}

/// Run the daemon at `socket` (or the default path), blocking until shut down.
pub fn run_cli(socket: Option<PathBuf>) -> io::Result<()> {
    let socket = socket.unwrap_or_else(paths::socket_path);
    let config = DaemonConfig::from_env();
    let daemon = Daemon::bind(&socket, config)?;
    daemon.run()
}

fn current_binary_hash() -> String {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| {
        let Ok(path) = std::env::current_exe() else {
            return String::new();
        };
        let Ok(bytes) = fs::read(path) else {
            return String::new();
        };
        let digest = sha2::Sha256::digest(&bytes);
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    })
    .clone()
}

/// One message queued to a connection's writer thread.
enum Outbound {
    Frame(protocol::Frame),
    Flush(Sender<()>),
}

#[derive(Default)]
struct ConnResources {
    in_flight: AtomicUsize,
    transfers: AtomicUsize,
    scanner: Mutex<TreeScanner>,
}

impl ConnResources {
    fn try_begin_in_flight(&self, limit: usize) -> bool {
        let mut current = self.in_flight.load(Ordering::Acquire);
        loop {
            if current >= limit {
                return false;
            }
            match self.in_flight.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(seen) => current = seen,
            }
        }
    }

    fn reserve_transfer(&self, limit: usize) -> bool {
        let mut current = self.transfers.load(Ordering::Acquire);
        loop {
            if current >= limit {
                return false;
            }
            match self.transfers.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(seen) => current = seen,
            }
        }
    }

    fn release_transfer(&self) {
        self.transfers.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Clone)]
struct ConnHandle {
    id: u64,
    out: Sender<Outbound>,
    stream: Arc<UnixStream>,
    closed: Arc<AtomicBool>,
    resources: Arc<ConnResources>,
}

impl ConnHandle {
    fn send(&self, frame: protocol::Frame) -> bool {
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        self.out.send(Outbound::Frame(frame)).is_ok()
    }

    /// Send a frame built from `kind`, `id` and `payload`; an oversized payload is
    /// replaced with a structured error so a peer never sees a frame above the cap.
    fn send_frame(&self, kind: u8, id: u32, payload: Vec<u8>) -> bool {
        if payload.len() > MAX_FRAME {
            let error = ErrorInfo::new(
                ErrorCode::Invalid,
                "the response exceeds the frame size limit",
            );
            return self.send(protocol::Frame::new(ERROR, id, error.encode()));
        }
        self.send(protocol::Frame::new(kind, id, payload))
    }

    fn try_send_frame(&self, kind: u8, id: u32, payload: Vec<u8>) -> bool {
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        if payload.len() > MAX_FRAME {
            return false;
        }
        match self
            .out
            .try_send(Outbound::Frame(protocol::Frame::new(kind, id, payload)))
        {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                // A client that cannot keep up loses its connection; the PTY ring
                // buffer lets it reconnect and replay instead of stalling every session.
                self.disconnect();
                false
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }

    fn send_error(&self, id: u32, error: &ErrorInfo) -> bool {
        self.send_frame(ERROR, id, error.encode())
    }

    fn flush(&self, timeout: Duration) {
        let (done_tx, done_rx) = bounded(1);
        if self.out.send(Outbound::Flush(done_tx)).is_ok() {
            let _ = done_rx.recv_timeout(timeout);
        }
    }

    fn disconnect(&self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            let _ = self.stream.shutdown(Shutdown::Both);
        }
    }
}

fn writer_loop(mut stream: UnixStream, out: Receiver<Outbound>) {
    while let Ok(message) = out.recv() {
        match message {
            Outbound::Frame(frame) => {
                if write_frame(&mut stream, frame.kind, frame.id, &frame.payload).is_err() {
                    break;
                }
            }
            Outbound::Flush(done) => {
                let _ = stream.flush();
                let _ = done.send(());
            }
        }
    }
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Both);
}

/// A queued piece of work for the worker pool.
enum WorkerTask {
    Fs(FsTask),
    Watch(WatchTask),
    Stop,
}

struct WatchTask {
    shared: Arc<Shared>,
    conn: ConnHandle,
    id: u32,
    request: WatchRequest,
}

struct FsTask {
    shared: Arc<Shared>,
    conn: ConnHandle,
    cancel: Arc<AtomicBool>,
    id: u32,
    kind: u8,
    payload: Vec<u8>,
    _guard: InFlightGuard,
}

struct InFlightGuard {
    shared: Arc<Shared>,
    conn: ConnHandle,
    key: (u64, u32),
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut cancels) = self.shared.cancels.lock() {
            cancels.remove(&self.key);
        }
        self.conn.resources.in_flight.fetch_sub(1, Ordering::AcqRel);
    }
}

struct WorkerPool {
    sender: Option<Sender<WorkerTask>>,
    handles: Vec<JoinHandle<()>>,
}

impl WorkerPool {
    fn spawn(count: usize) -> Self {
        let (tx, rx) = bounded::<WorkerTask>(TASK_QUEUE);
        let count = count.max(1);
        let mut handles = Vec::with_capacity(count);
        for index in 0..count {
            let rx = rx.clone();
            let handle = thread::Builder::new()
                .name(format!("agent-worker-{index}"))
                .spawn(move || {
                    while let Ok(task) = rx.recv() {
                        match task {
                            WorkerTask::Fs(task) => run_fs_task(task),
                            WorkerTask::Watch(task) => run_watch_task(task),
                            WorkerTask::Stop => break,
                        }
                    }
                })
                .expect("agent worker thread");
            handles.push(handle);
        }
        Self {
            sender: Some(tx),
            handles,
        }
    }

    fn sender(&self) -> Sender<WorkerTask> {
        self.sender.clone().expect("worker pool sender")
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        if let Some(sender) = self.sender.take() {
            for _ in &self.handles {
                let _ = sender.send(WorkerTask::Stop);
            }
        }
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

struct Shared {
    config: DaemonConfig,
    hello: Hello,
    stop: Arc<AtomicBool>,
    conns: Mutex<HashMap<u64, ConnHandle>>,
    next_conn: AtomicU64,
    next_stable: AtomicU64,
    next_transfer: AtomicU32,
    pty_tx: Sender<PtyCommand>,
    cancels: Mutex<HashMap<(u64, u32), Arc<AtomicBool>>>,
    transfers: Mutex<HashMap<u32, TransferEntry>>,
    watches: Mutex<HashMap<(u64, u32), WatchGuard>>,
    git_cache: Mutex<HashMap<PathBuf, CachedGit>>,
    op_memo: Mutex<HashMap<OpId, MemoEntry>>,
    mutation_lock: Mutex<()>,
    commit_lock: Mutex<()>,
}

impl Shared {
    fn request_shutdown(&self) {
        if !self.stop.swap(true, Ordering::AcqRel) {
            let _ = self.pty_tx.send(PtyCommand::Shutdown);
        }
    }

    fn close_all_connections(&self) {
        self.stop.store(true, Ordering::Release);
        if let Ok(cancels) = self.cancels.lock() {
            for flag in cancels.values() {
                flag.store(true, Ordering::Relaxed);
            }
        }
        let conns: Vec<ConnHandle> = match self.conns.lock() {
            Ok(mut map) => map.drain().map(|(_, conn)| conn).collect(),
            Err(_) => Vec::new(),
        };
        for conn in conns {
            conn.disconnect();
        }
        if let Ok(mut transfers) = self.transfers.lock() {
            transfers.clear();
        }
    }

    fn cancel(&self, conn_id: u64, target: u32) {
        let flag = self
            .cancels
            .lock()
            .ok()
            .and_then(|map| map.get(&(conn_id, target)).cloned());
        if let Some(flag) = flag {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

struct MemoEntry {
    at: Instant,
    kind: u8,
    payload: Vec<u8>,
}

#[derive(Clone)]
struct CachedGit {
    at: Instant,
    result: GitInfoResult,
}

struct TransferEntry {
    conn_id: u64,
    tx: Sender<TransferMsg>,
}

enum TransferMsg {
    Chunk {
        reply_id: u32,
        request: WriteChunkRequest,
    },
    Commit {
        reply_id: u32,
        op_id: OpId,
    },
    Abort {
        reply_id: Option<u32>,
    },
}

enum PtyCommand {
    Open {
        conn: ConnHandle,
        local_id: u32,
        request: OpenRequest,
    },
    Attach {
        conn: ConnHandle,
        sessions: Vec<AttachEntry>,
    },
    Input {
        conn_id: u64,
        local_id: u32,
        payload: Vec<u8>,
    },
    Resize {
        conn_id: u64,
        local_id: u32,
        rows: u16,
        cols: u16,
    },
    Close {
        conn_id: u64,
        local_id: u32,
    },
    Disconnect {
        conn_id: u64,
    },
    Shutdown,
}

// ---------------------------------------------------------------------------
// Connection reader
// ---------------------------------------------------------------------------

fn serve_connection(
    reader: UnixStream,
    shared: Arc<Shared>,
    conn: ConnHandle,
    tasks: Sender<WorkerTask>,
) {
    let mut input = BufReader::new(reader);
    loop {
        let frame = match read_frame(&mut input) {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(error) => {
                tracing::debug!(%error, conn = conn.id, "agent daemon: connection read failed");
                break;
            }
        };
        let mut stop = false;
        match frame.kind {
            HELLO => {}
            PING => {
                conn.send_frame(PONG, frame.id, frame.payload);
            }
            SHUTDOWN => {
                conn.send_frame(OK, frame.id, encode_ok(None));
                conn.flush(Duration::from_millis(500));
                shared.request_shutdown();
                stop = true;
            }
            OPEN => match OpenRequest::decode(&frame.payload) {
                Ok(request) => {
                    let _ = shared.pty_tx.send(PtyCommand::Open {
                        conn: conn.clone(),
                        local_id: frame.id,
                        request,
                    });
                }
                Err(error) => {
                    send_bad_request(&conn, frame.id, &error);
                }
            },
            INPUT => {
                let _ = shared.pty_tx.send(PtyCommand::Input {
                    conn_id: conn.id,
                    local_id: frame.id,
                    payload: frame.payload,
                });
            }
            RESIZE => match decode_resize(&frame.payload) {
                Ok((rows, cols)) => {
                    let _ = shared.pty_tx.send(PtyCommand::Resize {
                        conn_id: conn.id,
                        local_id: frame.id,
                        rows,
                        cols,
                    });
                }
                Err(error) => {
                    send_bad_request(&conn, frame.id, &error);
                }
            },
            CLOSE => {
                let _ = shared.pty_tx.send(PtyCommand::Close {
                    conn_id: conn.id,
                    local_id: frame.id,
                });
            }
            ATTACH => match AttachRequest::decode(&frame.payload) {
                Ok(request) => {
                    let _ = shared.pty_tx.send(PtyCommand::Attach {
                        conn: conn.clone(),
                        sessions: request.sessions,
                    });
                }
                Err(error) => {
                    send_bad_request(&conn, frame.id, &error);
                }
            },
            CANCEL => match decode_u32(&frame.payload) {
                Ok(target) => shared.cancel(conn.id, target),
                Err(error) => send_bad_request(&conn, frame.id, &error),
            },
            WATCH => match WatchRequest::decode(&frame.payload) {
                Ok(request) => {
                    let state = shared.watches.lock().ok().map(|watches| {
                        let active = watches.keys().filter(|(cid, _)| *cid == conn.id).count();
                        let duplicate = watches.contains_key(&(conn.id, frame.id));
                        (active, duplicate)
                    });
                    match state {
                        Some((active, _)) if active >= shared.config.watch_limit => {
                            let error = ErrorInfo::new(
                                ErrorCode::Busy,
                                "too many active watches on this connection",
                            );
                            conn.send_error(frame.id, &error);
                        }
                        Some((_, true)) => {
                            let error =
                                ErrorInfo::new(ErrorCode::Invalid, "a watch already uses that id");
                            conn.send_error(frame.id, &error);
                        }
                        Some(_) => {
                            let task = WatchTask {
                                shared: Arc::clone(&shared),
                                conn: conn.clone(),
                                id: frame.id,
                                request,
                            };
                            if tasks.send(WorkerTask::Watch(task)).is_err() {
                                let error =
                                    ErrorInfo::new(ErrorCode::Busy, "the worker queue is closed");
                                conn.send_error(frame.id, &error);
                            }
                        }
                        None => {
                            let error =
                                ErrorInfo::new(ErrorCode::Io, "the watch table is poisoned");
                            conn.send_error(frame.id, &error);
                        }
                    }
                }
                Err(error) => send_bad_request(&conn, frame.id, &error),
            },
            UNWATCH => match decode_u32(&frame.payload) {
                Ok(watch_id) => {
                    let guard = shared
                        .watches
                        .lock()
                        .ok()
                        .and_then(|mut watches| watches.remove(&(conn.id, watch_id)));
                    drop(guard);
                    conn.send_frame(OK, frame.id, encode_ok(None));
                }
                Err(error) => send_bad_request(&conn, frame.id, &error),
            },
            WRITE_CHUNK => match WriteChunkRequest::decode(&frame.payload) {
                Ok(request) => {
                    let tx = shared.transfers.lock().ok().and_then(|map| {
                        map.get(&request.transfer_id)
                            .filter(|entry| entry.conn_id == conn.id)
                            .map(|entry| entry.tx.clone())
                    });
                    match tx {
                        Some(tx) => match tx.try_send(TransferMsg::Chunk {
                            reply_id: frame.id,
                            request,
                        }) {
                            Ok(()) => {}
                            Err(TrySendError::Full(_)) => {
                                let error = ErrorInfo::new(
                                    ErrorCode::Busy,
                                    "too many write chunks in flight",
                                );
                                conn.send_error(frame.id, &error);
                            }
                            Err(TrySendError::Disconnected(_)) => {
                                let error = ErrorInfo::new(ErrorCode::NotFound, "no such transfer");
                                conn.send_error(frame.id, &error);
                            }
                        },
                        None => {
                            let error = ErrorInfo::new(ErrorCode::NotFound, "no such transfer");
                            conn.send_error(frame.id, &error);
                        }
                    }
                }
                Err(error) => send_bad_request(&conn, frame.id, &error),
            },
            WRITE_COMMIT => match WriteCommitRequest::decode(&frame.payload) {
                Ok(request) => {
                    let tx = shared.transfers.lock().ok().and_then(|map| {
                        map.get(&request.transfer_id)
                            .filter(|entry| entry.conn_id == conn.id)
                            .map(|entry| entry.tx.clone())
                    });
                    match tx {
                        Some(tx) => {
                            let _ = tx.send(TransferMsg::Commit {
                                reply_id: frame.id,
                                op_id: request.op_id,
                            });
                        }
                        None => {
                            let error = ErrorInfo::new(ErrorCode::NotFound, "no such transfer");
                            conn.send_error(frame.id, &error);
                        }
                    }
                }
                Err(error) => send_bad_request(&conn, frame.id, &error),
            },
            WRITE_ABORT => match decode_u32(&frame.payload) {
                Ok(transfer_id) => {
                    let tx = shared.transfers.lock().ok().and_then(|map| {
                        map.get(&transfer_id)
                            .filter(|entry| entry.conn_id == conn.id)
                            .map(|entry| entry.tx.clone())
                    });
                    match tx {
                        Some(tx) => {
                            let _ = tx.send(TransferMsg::Abort {
                                reply_id: Some(frame.id),
                            });
                        }
                        None => {
                            conn.send_frame(OK, frame.id, encode_ok(None));
                        }
                    }
                }
                Err(error) => send_bad_request(&conn, frame.id, &error),
            },
            STAT | LIST_DIR | TREE_SCAN | READ | SEARCH | GIT_INFO | WRITE_BEGIN | MKDIR
            | RENAME | COPY | REMOVE => {
                dispatch_fs(&shared, &conn, &tasks, frame);
            }
            _ => {
                let error = ErrorInfo::new(
                    ErrorCode::Unsupported,
                    format!("unknown frame kind {}", frame.kind),
                );
                conn.send_error(frame.id, &error);
            }
        }
        if stop {
            break;
        }
    }

    cleanup_connection(&shared, &conn);
}

fn cleanup_connection(shared: &Arc<Shared>, conn: &ConnHandle) {
    if let Ok(mut conns) = shared.conns.lock() {
        conns.remove(&conn.id);
    }
    if let Ok(mut cancels) = shared.cancels.lock() {
        cancels.retain(|(conn_id, _), flag| {
            if *conn_id == conn.id {
                flag.store(true, Ordering::Relaxed);
                false
            } else {
                true
            }
        });
    }
    if let Ok(mut transfers) = shared.transfers.lock() {
        transfers.retain(|_, entry| entry.conn_id != conn.id);
    }
    let watchers: Vec<WatchGuard> = shared
        .watches
        .lock()
        .map(|mut watches| {
            let keys: Vec<(u64, u32)> = watches
                .keys()
                .filter(|(conn_id, _)| *conn_id == conn.id)
                .copied()
                .collect();
            keys.into_iter()
                .filter_map(|key| watches.remove(&key))
                .collect()
        })
        .unwrap_or_default();
    drop(watchers);
    let _ = shared
        .pty_tx
        .send(PtyCommand::Disconnect { conn_id: conn.id });
    conn.disconnect();
}

fn dispatch_fs(
    shared: &Arc<Shared>,
    conn: &ConnHandle,
    tasks: &Sender<WorkerTask>,
    frame: protocol::Frame,
) {
    if !conn
        .resources
        .try_begin_in_flight(shared.config.max_in_flight)
    {
        let error = ErrorInfo::new(ErrorCode::Busy, "too many requests in flight");
        conn.send_error(frame.id, &error);
        return;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut cancels) = shared.cancels.lock() {
        cancels.insert((conn.id, frame.id), Arc::clone(&cancel));
    }
    let guard = InFlightGuard {
        shared: Arc::clone(shared),
        conn: conn.clone(),
        key: (conn.id, frame.id),
    };
    let task = FsTask {
        shared: Arc::clone(shared),
        conn: conn.clone(),
        cancel,
        id: frame.id,
        kind: frame.kind,
        payload: frame.payload,
        _guard: guard,
    };
    if tasks.send(WorkerTask::Fs(task)).is_err() {
        let error = ErrorInfo::new(ErrorCode::Busy, "the worker queue is closed");
        conn.send_error(frame.id, &error);
    }
}

fn send_bad_request(conn: &ConnHandle, id: u32, error: &impl std::fmt::Display) {
    let error = ErrorInfo::new(ErrorCode::Invalid, format!("bad request: {error}"));
    conn.send_error(id, &error);
}

fn decode_resize(payload: &[u8]) -> Result<(u16, u16), protocol::DecodeError> {
    if payload.len() < 4 {
        return Err(protocol::DecodeError::new("resize frame is too short"));
    }
    Ok((
        u16::from_be_bytes([payload[0], payload[1]]),
        u16::from_be_bytes([payload[2], payload[3]]),
    ))
}

fn decode_u32(payload: &[u8]) -> Result<u32, protocol::DecodeError> {
    let mut input = protocol::Decoder::new(payload);
    let value = input.u32()?;
    input.finish()?;
    Ok(value)
}

fn decode_string(payload: &[u8]) -> Result<String, protocol::DecodeError> {
    let mut input = protocol::Decoder::new(payload);
    let value = input.string()?;
    input.finish()?;
    Ok(value)
}

// ---------------------------------------------------------------------------
// Worker tasks
// ---------------------------------------------------------------------------

fn run_fs_task(task: FsTask) {
    if task.cancel.load(Ordering::Relaxed) {
        let error = ErrorInfo::new(ErrorCode::Cancelled, "search cancelled");
        task.conn.send_error(task.id, &error);
        return;
    }
    match task.kind {
        STAT => {
            let result = (|| {
                let request = StatRequest::decode(&task.payload)
                    .map_err(|error| invalid(error.to_string()))?;
                let path = validate_remote_path(&request.path)?;
                stat_path(&path, request.follow)
            })();
            match result {
                Ok(stat) => task.conn.send_frame(STAT_RESULT, task.id, stat.encode()),
                Err(error) => task.conn.send_error(task.id, &error),
            };
        }
        LIST_DIR => {
            let result = (|| {
                let mut input = protocol::Decoder::new(&task.payload);
                let raw = input.string().map_err(|error| invalid(error.to_string()))?;
                let include_hidden = input.bool().map_err(|error| invalid(error.to_string()))?;
                input.finish().map_err(|error| invalid(error.to_string()))?;
                let path = validate_remote_path(&raw)?;
                list_dir(&path, include_hidden)
            })();
            match result {
                Ok(listing) => task
                    .conn
                    .send_frame(LIST_DIR_RESULT, task.id, listing.encode()),
                Err(error) => task.conn.send_error(task.id, &error),
            };
        }
        TREE_SCAN => {
            let result = (|| {
                let request = TreeScanRequest::decode(&task.payload)
                    .map_err(|error| invalid(error.to_string()))?;
                let root = validate_remote_path(&request.root)?;
                let mut expanded = HashSet::new();
                for raw in &request.expanded {
                    expanded.insert(validate_remote_path(raw)?);
                }
                let mut scanner = task
                    .conn
                    .resources
                    .scanner
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                scanner
                    .scan(
                        &root,
                        &expanded,
                        request.include_hidden,
                        request.include_ignored,
                        &request.filter,
                    )
                    .map_err(|error| io_error(error, "could not read the directory tree"))
            })();
            match result {
                Ok(rows) => {
                    task.conn
                        .send_frame(TREE_SCAN_RESULT, task.id, encode_tree_rows(&rows))
                }
                Err(error) => task.conn.send_error(task.id, &error),
            };
        }
        READ => run_read_task(task),
        SEARCH => run_search_task(task),
        GIT_INFO => run_git_task(task),
        MKDIR | RENAME | COPY | REMOVE => run_mutation_task(task),
        WRITE_BEGIN => run_write_begin_task(task),
        _ => {
            let error = ErrorInfo::new(ErrorCode::Unsupported, "unsupported request");
            task.conn.send_error(task.id, &error);
        }
    }
}

fn invalid(message: impl Into<String>) -> ErrorInfo {
    ErrorInfo::new(ErrorCode::Invalid, message)
}

fn io_error(error: io::Error, what: impl std::fmt::Display) -> ErrorInfo {
    let code = match error.kind() {
        io::ErrorKind::NotFound => ErrorCode::NotFound,
        io::ErrorKind::AlreadyExists => ErrorCode::AlreadyExists,
        io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
        io::ErrorKind::NotADirectory => ErrorCode::NotDirectory,
        io::ErrorKind::IsADirectory => ErrorCode::IsDirectory,
        _ => ErrorCode::Io,
    };
    ErrorInfo::new(code, format!("{what}: {error}"))
}

/// Resolve `~` against the daemon user's home and reject control characters.
fn validate_remote_path(raw: &str) -> Result<PathBuf, ErrorInfo> {
    if raw.len() > 64 * 1024 {
        return Err(invalid("the path is too long"));
    }
    if raw
        .bytes()
        .any(|byte| byte == 0 || byte < 0x20 || byte == 0x7f)
    {
        return Err(invalid("the path contains a control character"));
    }
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    if raw.is_empty() || raw == "~" {
        return Ok(home().unwrap_or_else(|| PathBuf::from(".")));
    }
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = home()
    {
        return Ok(home.join(rest));
    }
    Ok(PathBuf::from(raw))
}

fn remote_cwd(raw: &str) -> Option<PathBuf> {
    let path = validate_remote_path(raw).ok()?;
    path.is_dir().then_some(path)
}

fn nanos(seconds: i64, subsec_nanos: i64) -> u64 {
    if seconds < 0 {
        return 0;
    }
    (seconds as u64)
        .saturating_mul(1_000_000_000)
        .saturating_add(subsec_nanos.max(0) as u64)
}

fn etag_of(meta: &fs::Metadata, kind: EntryKind, symlink_target: Option<&str>) -> protocol::Etag {
    let mut hasher = sha2::Sha256::new();
    hasher.update([kind.as_u8()]);
    hasher.update(meta.dev().to_be_bytes());
    hasher.update(meta.ino().to_be_bytes());
    hasher.update(meta.size().to_be_bytes());
    hasher.update(meta.mtime().to_be_bytes());
    hasher.update(meta.mtime_nsec().to_be_bytes());
    hasher.update(meta.ctime().to_be_bytes());
    hasher.update(meta.ctime_nsec().to_be_bytes());
    if let Some(target) = symlink_target {
        hasher.update(target.as_bytes());
    }
    protocol::Etag(hasher.finalize().into())
}

fn kind_of(meta: &fs::Metadata) -> EntryKind {
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        EntryKind::Symlink
    } else if file_type.is_dir() {
        EntryKind::Dir
    } else if file_type.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    }
}

fn stat_path(path: &Path, follow: bool) -> Result<Stat, ErrorInfo> {
    let link_meta = fs::symlink_metadata(path)
        .map_err(|error| io_error(error, format!("could not stat {}", path.display())))?;
    let is_symlink = link_meta.file_type().is_symlink();
    let meta = if follow && is_symlink {
        fs::metadata(path)
            .map_err(|error| io_error(error, format!("could not stat {}", path.display())))?
    } else {
        link_meta
    };
    let kind = kind_of(&meta);
    let symlink_target = if kind == EntryKind::Symlink {
        fs::read_link(path)
            .ok()
            .map(|target| target.to_string_lossy().into_owned())
    } else {
        None
    };
    let etag = etag_of(&meta, kind, symlink_target.as_deref());
    Ok(Stat {
        kind,
        size: meta.len(),
        mtime_ns: nanos(meta.mtime(), meta.mtime_nsec()),
        ctime_ns: nanos(meta.ctime(), meta.ctime_nsec()),
        inode: meta.ino(),
        etag,
        symlink_target,
    })
}

fn list_dir(path: &Path, include_hidden: bool) -> Result<DirListing, ErrorInfo> {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let entries = workspace_fs::read_directory(&resolved, include_hidden)
        .map_err(|error| io_error(error, format!("could not list {}", resolved.display())))?;
    let entries = entries
        .into_iter()
        .map(|entry| {
            let kind = fs::symlink_metadata(&entry.path)
                .map(|meta| kind_of(&meta))
                .unwrap_or(if entry.is_dir {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                });
            DirEntry {
                name: entry.name,
                kind,
                is_dir: entry.is_dir,
            }
        })
        .collect();
    Ok(DirListing {
        path: resolved.to_string_lossy().into_owned(),
        entries,
    })
}

fn run_read_task(task: FsTask) {
    let result = (|| {
        let raw = decode_string(&task.payload).map_err(|error| invalid(error.to_string()))?;
        let path = validate_remote_path(&raw)?;
        let stat = stat_path(&path, true)?;
        if stat.kind == EntryKind::Dir {
            return Err(ErrorInfo::new(
                ErrorCode::IsDirectory,
                format!("{} is a directory", path.display()),
            ));
        }
        let mut file = File::open(&path)
            .map_err(|error| io_error(error, format!("could not read {}", path.display())))?;
        let mut buffer = vec![0u8; CHUNK_SIZE];
        let mut offset = 0u64;
        loop {
            if task.cancel.load(Ordering::Relaxed) {
                return Err(ErrorInfo::new(ErrorCode::Cancelled, "search cancelled"));
            }
            let read = match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) => {
                    return Err(io_error(
                        error,
                        format!("could not read {}", path.display()),
                    ));
                }
            };
            if !task
                .conn
                .send_frame(READ_CHUNK, task.id, encode_data(offset, &buffer[..read]))
            {
                return Err(ErrorInfo::new(ErrorCode::Io, "the connection is closed"));
            }
            offset += read as u64;
        }
        let mut end = Encoder::new();
        end.u64(offset);
        end.etag(stat.etag);
        task.conn.send_frame(READ_END, task.id, end.finish());
        Ok(())
    })();
    if let Err(error) = result
        && error.code != ErrorCode::Io
    {
        task.conn.send_error(task.id, &error);
    }
}

fn run_search_task(task: FsTask) {
    let result = (|| {
        let request =
            SearchRequest::decode(&task.payload).map_err(|error| invalid(error.to_string()))?;
        let root = validate_remote_path(&request.root)?;
        let limit = if request.limit == 0 {
            workspace_fs::SEARCH_LIMIT
        } else {
            (request.limit as usize).min(10_000)
        };
        let outcome =
            workspace_fs::search_root_cancellable(&root, &request.query, limit, Some(&task.cancel))
                .map_err(|message| {
                    if task.cancel.load(Ordering::Relaxed) || message.contains("cancelled") {
                        ErrorInfo::new(ErrorCode::Cancelled, "search cancelled")
                    } else {
                        ErrorInfo::new(ErrorCode::Io, message)
                    }
                })?;
        for chunk in outcome.hits.chunks(50) {
            if task.cancel.load(Ordering::Relaxed) {
                return Err(ErrorInfo::new(ErrorCode::Cancelled, "search cancelled"));
            }
            if !task
                .conn
                .send_frame(SEARCH_RESULT, task.id, encode_search_hits(chunk))
            {
                return Err(ErrorInfo::new(ErrorCode::Io, "the connection is closed"));
            }
        }
        let done = SearchDone {
            truncated: outcome.truncated,
            hits: outcome.hits.len() as u32,
        };
        task.conn.send_frame(SEARCH_DONE, task.id, done.encode());
        Ok(())
    })();
    if let Err(error) = result
        && error.code != ErrorCode::Io
    {
        task.conn.send_error(task.id, &error);
    }
}

fn run_git_task(task: FsTask) {
    let result = (|| {
        let request =
            GitInfoRequest::decode(&task.payload).map_err(|error| invalid(error.to_string()))?;
        let root = validate_remote_path(&request.root)?;
        let absolute = std::path::absolute(&root).unwrap_or(root);
        let key = workspace_fs::repository_root(&absolute).unwrap_or_else(|| absolute.clone());
        if !request.refresh {
            let cached = task.shared.git_cache.lock().ok().and_then(|map| {
                let cached = map.get(&key)?;
                (cached.at.elapsed() <= GIT_CACHE_TTL).then(|| cached.result.clone())
            });
            if let Some(result) = cached {
                task.conn
                    .send_frame(GIT_INFO_RESULT, task.id, result.encode());
                return Ok(());
            }
        }
        let info = workspace_fs::read_git_info(&absolute);
        let mut changes: Vec<(String, FileChange)> = info
            .changes
            .into_iter()
            .map(|(path, change)| (path.to_string_lossy().into_owned(), change))
            .collect();
        changes.sort_by(|a, b| a.0.cmp(&b.0));
        let result = GitInfoResult {
            branch: info.branch,
            changes,
        };
        if let Ok(mut map) = task.shared.git_cache.lock() {
            map.insert(
                key,
                CachedGit {
                    at: Instant::now(),
                    result: result.clone(),
                },
            );
        }
        task.conn
            .send_frame(GIT_INFO_RESULT, task.id, result.encode());
        Ok(())
    })();
    if let Err(error) = result {
        task.conn.send_error(task.id, &error);
    }
}

fn memo_lookup(shared: &Shared, op_id: &OpId) -> Option<(u8, Vec<u8>)> {
    let mut memo = shared.op_memo.lock().ok()?;
    memo.retain(|_, entry| entry.at.elapsed() <= OP_MEMO_TTL);
    memo.get(op_id)
        .map(|entry| (entry.kind, entry.payload.clone()))
}

fn memo_store(shared: &Shared, op_id: OpId, kind: u8, payload: Vec<u8>) {
    let Ok(mut memo) = shared.op_memo.lock() else {
        return;
    };
    if memo.len() >= OP_MEMO_LIMIT
        && let Some(oldest) = memo
            .iter()
            .min_by_key(|(_, entry)| entry.at)
            .map(|(key, _)| *key)
    {
        memo.remove(&oldest);
    }
    memo.insert(
        op_id,
        MemoEntry {
            at: Instant::now(),
            kind,
            payload,
        },
    );
}

fn run_mutation_task(task: FsTask) {
    let result = (|| {
        let (op_id, outcome) = match task.kind {
            MKDIR => {
                let request = OpPathRequest::decode(&task.payload)
                    .map_err(|error| invalid(error.to_string()))?;
                let outcome = with_mutation(&task.shared, request.op_id, || {
                    let path = validate_remote_path(&request.path)?;
                    fs::create_dir(&path).map_err(|error| {
                        io_error(error, format!("could not create {}", path.display()))
                    })?;
                    let stat = stat_path(&path, false)?;
                    Ok(Some(stat.etag))
                });
                (request.op_id, outcome)
            }
            REMOVE => {
                let request = OpPathRequest::decode(&task.payload)
                    .map_err(|error| invalid(error.to_string()))?;
                let outcome = with_mutation(&task.shared, request.op_id, || {
                    let path = validate_remote_path(&request.path)?;
                    let meta = fs::symlink_metadata(&path).map_err(|error| {
                        io_error(error, format!("could not remove {}", path.display()))
                    })?;
                    if meta.is_dir() {
                        fs::remove_dir_all(&path).map_err(|error| {
                            io_error(error, format!("could not remove {}", path.display()))
                        })?;
                    } else {
                        fs::remove_file(&path).map_err(|error| {
                            io_error(error, format!("could not remove {}", path.display()))
                        })?;
                    }
                    Ok(None)
                });
                (request.op_id, outcome)
            }
            RENAME | COPY => {
                let request = OpTwoPathsRequest::decode(&task.payload)
                    .map_err(|error| invalid(error.to_string()))?;
                let outcome = with_mutation(&task.shared, request.op_id, || {
                    let from = validate_remote_path(&request.from)?;
                    let to = validate_remote_path(&request.to)?;
                    let copied = task.kind == COPY;
                    if from != to && fs::symlink_metadata(&to).is_ok() {
                        return Err(ErrorInfo::new(ErrorCode::AlreadyExists, "File exists"));
                    }
                    if copied {
                        copy_remote(&from, &to).map_err(|error| {
                            io_error(
                                error,
                                format!("could not copy {} to {}", from.display(), to.display()),
                            )
                        })?;
                    } else {
                        fs::rename(&from, &to).map_err(|error| {
                            io_error(
                                error,
                                format!("could not rename {} to {}", from.display(), to.display()),
                            )
                        })?;
                    }
                    let stat = stat_path(&to, false)?;
                    Ok(Some(stat.etag))
                });
                (request.op_id, outcome)
            }
            _ => return Err(invalid("not a mutation")),
        };
        let (kind, payload) = match outcome {
            Ok(etag) => (OK, encode_ok(etag)),
            Err(error) => (ERROR, error.encode()),
        };
        memo_store(&task.shared, op_id, kind, payload.clone());
        task.conn.send_frame(kind, task.id, payload);
        Ok::<(), ErrorInfo>(())
    })();
    if let Err(error) = result {
        task.conn.send_error(task.id, &error);
    }
}

/// Run a mutation under the mutation lock with operation-id deduplication.
fn with_mutation(
    shared: &Shared,
    op_id: OpId,
    run: impl FnOnce() -> Result<Option<protocol::Etag>, ErrorInfo>,
) -> Result<Option<protocol::Etag>, ErrorInfo> {
    let _guard = shared
        .mutation_lock
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if let Some((kind, payload)) = memo_lookup(shared, &op_id) {
        if kind == OK {
            let etag = decode_ok(&payload).map_err(|error| invalid(error.to_string()))?;
            return Ok(etag);
        }
        let error = ErrorInfo::decode(&payload)
            .unwrap_or_else(|_| ErrorInfo::new(ErrorCode::Io, "the operation failed earlier"));
        return Err(error);
    }
    run()
}

fn copy_remote(from: &Path, to: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(from)?;
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        let target = fs::read_link(from)?;
        std::os::unix::fs::symlink(target, to)
    } else if file_type.is_dir() {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_remote(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        let mut source = File::open(from)?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        let mut destination = options.mode(meta.permissions().mode() & 0o7777).open(to)?;
        io::copy(&mut source, &mut destination)?;
        destination.set_permissions(meta.permissions())?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Chunked, conditional writes
// ---------------------------------------------------------------------------

fn run_write_begin_task(task: FsTask) {
    let result = (|| {
        let request =
            WriteBeginRequest::decode(&task.payload).map_err(|error| invalid(error.to_string()))?;
        if let Some((kind, payload)) = memo_lookup(&task.shared, &request.op_id) {
            if kind == OK {
                let etag = decode_ok(&payload).map_err(|error| invalid(error.to_string()))?;
                if let Some(etag) = etag {
                    let ready = WriteReady {
                        status: WriteReadyStatus::AlreadyCommitted,
                        transfer_id: 0,
                        etag: Some(etag),
                    };
                    task.conn.send_frame(WRITE_READY, task.id, ready.encode());
                    return Ok(());
                }
            }
            task.conn.send_frame(kind, task.id, payload);
            return Ok(());
        }
        if !task
            .conn
            .resources
            .reserve_transfer(task.shared.config.transfer_limit)
        {
            let error = ErrorInfo::new(ErrorCode::Busy, "too many active write transfers");
            task.conn.send_error(task.id, &error);
            return Ok(());
        }
        match begin_transfer(&task.shared, &task.conn, request) {
            Ok(transfer_id) => {
                let ready = WriteReady {
                    status: WriteReadyStatus::Ready,
                    transfer_id,
                    etag: None,
                };
                task.conn.send_frame(WRITE_READY, task.id, ready.encode());
            }
            Err(error) => {
                task.conn.resources.release_transfer();
                task.conn.send_error(task.id, &error);
            }
        }
        Ok::<(), ErrorInfo>(())
    })();
    if let Err(error) = result {
        task.conn.send_error(task.id, &error);
    }
}

struct WriteTransferState {
    path: PathBuf,
    temp: PathBuf,
    file: Option<File>,
    received: u64,
    base_etag: Option<protocol::Etag>,
    create_only: bool,
    preserve_mode: bool,
    destination_mode: Option<u32>,
}

fn begin_transfer(
    shared: &Arc<Shared>,
    conn: &ConnHandle,
    request: WriteBeginRequest,
) -> Result<u32, ErrorInfo> {
    let path = validate_remote_path(&request.path)?;
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)
            .map_err(|error| io_error(error, format!("could not create {}", parent.display())))?;
    }
    let destination_mode = check_write_destination(&path, request.base_etag, request.create_only)?;
    let (temp, file) = fsutil::reserve_temp(&path).map_err(|error| {
        io_error(
            error,
            format!("could not create a temporary file for {}", path.display()),
        )
    })?;
    let transfer_id = shared.next_transfer.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = bounded::<TransferMsg>(TRANSFER_QUEUE);
    if let Ok(mut transfers) = shared.transfers.lock() {
        transfers.insert(
            transfer_id,
            TransferEntry {
                conn_id: conn.id,
                tx,
            },
        );
    } else {
        let _ = fs::remove_file(&temp);
        return Err(ErrorInfo::new(
            ErrorCode::Io,
            "the transfer table is poisoned",
        ));
    }
    let state = WriteTransferState {
        path,
        temp,
        file: Some(file),
        received: 0,
        base_etag: request.base_etag,
        create_only: request.create_only,
        preserve_mode: request.preserve_mode,
        destination_mode,
    };
    let shared_thread = Arc::clone(shared);
    let conn_thread = conn.clone();
    let spawn = thread::Builder::new()
        .name(format!("agent-write-{transfer_id}"))
        .spawn(move || {
            transfer_worker(shared_thread, conn_thread, transfer_id, state, rx);
        });
    if let Err(error) = spawn {
        if let Ok(mut transfers) = shared.transfers.lock() {
            transfers.remove(&transfer_id);
        }
        conn.resources.release_transfer();
        return Err(ErrorInfo::new(
            ErrorCode::Io,
            format!("could not start a transfer worker: {error}"),
        ));
    }
    Ok(transfer_id)
}

/// Check the destination against `base_etag`/`create_only`; returns the existing file's
/// permission mode when there is one.
fn check_write_destination(
    path: &Path,
    base_etag: Option<protocol::Etag>,
    create_only: bool,
) -> Result<Option<u32>, ErrorInfo> {
    let existing = match fs::symlink_metadata(path) {
        Ok(meta) => Some(meta),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(io_error(
                error,
                format!("could not inspect {}", path.display()),
            ));
        }
    };
    let Some(meta) = existing else {
        if base_etag.is_some() {
            return Err(ErrorInfo::new(
                ErrorCode::Conflict,
                "the file was removed on the remote host",
            ));
        }
        return Ok(None);
    };
    if meta.is_dir() {
        return Err(ErrorInfo::new(
            ErrorCode::IsDirectory,
            format!("{} is a directory", path.display()),
        ));
    }
    let current = stat_path(path, false)?.etag;
    if create_only {
        return Err(
            ErrorInfo::new(ErrorCode::Conflict, "the file already exists").with_etag(current),
        );
    }
    if let Some(base) = base_etag
        && base != current
    {
        return Err(
            ErrorInfo::new(ErrorCode::Conflict, "the file changed on the remote host")
                .with_etag(current),
        );
    }
    Ok(Some(meta.permissions().mode() & 0o7777))
}

fn transfer_worker(
    shared: Arc<Shared>,
    conn: ConnHandle,
    transfer_id: u32,
    mut state: WriteTransferState,
    rx: Receiver<TransferMsg>,
) {
    let mut committed = false;
    while let Ok(message) = rx.recv() {
        match message {
            TransferMsg::Chunk { reply_id, request } => {
                if let Err(error) = accept_chunk(&mut state, transfer_id, &request) {
                    conn.send_error(reply_id, &error);
                    break;
                }
                let ack = WriteAck {
                    transfer_id,
                    received: state.received,
                };
                conn.send_frame(WRITE_ACK, reply_id, ack.encode());
            }
            TransferMsg::Commit { reply_id, op_id } => {
                let _guard = shared
                    .commit_lock
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                if let Some((kind, payload)) = memo_lookup(&shared, &op_id) {
                    conn.send_frame(kind, reply_id, payload);
                    break;
                }
                match commit_transfer(&state) {
                    Ok(etag) => {
                        committed = true;
                        let payload = encode_ok(Some(etag));
                        memo_store(&shared, op_id, OK, payload.clone());
                        conn.send_frame(OK, reply_id, payload);
                    }
                    Err(error) => {
                        let payload = error.encode();
                        memo_store(&shared, op_id, ERROR, payload.clone());
                        conn.send_frame(ERROR, reply_id, payload);
                    }
                }
                break;
            }
            TransferMsg::Abort { reply_id } => {
                if let Some(id) = reply_id {
                    conn.send_frame(OK, id, encode_ok(None));
                }
                break;
            }
        }
    }
    if !committed {
        state.file.take();
        let _ = fs::remove_file(&state.temp);
    }
    if let Ok(mut transfers) = shared.transfers.lock() {
        transfers.remove(&transfer_id);
    }
    conn.resources.release_transfer();
}

fn accept_chunk(
    state: &mut WriteTransferState,
    transfer_id: u32,
    request: &WriteChunkRequest,
) -> Result<(), ErrorInfo> {
    if request.transfer_id != transfer_id {
        return Err(invalid("write chunk names another transfer"));
    }
    if request.bytes.len() > MAX_CHUNK_SIZE {
        return Err(invalid("write chunk exceeds the chunk size limit"));
    }
    if request.offset != state.received {
        return Err(invalid("write chunk is out of order"));
    }
    if chunk_checksum(&request.bytes) != request.checksum {
        return Err(invalid("write chunk checksum mismatch"));
    }
    let Some(file) = state.file.as_mut() else {
        return Err(ErrorInfo::new(ErrorCode::Io, "the transfer is closed"));
    };
    file.write_all(&request.bytes)
        .map_err(|error| io_error(error, "could not write the remote file"))?;
    state.received += request.bytes.len() as u64;
    Ok(())
}

fn commit_transfer(state: &WriteTransferState) -> Result<protocol::Etag, ErrorInfo> {
    let destination_mode =
        check_write_destination(&state.path, state.base_etag, state.create_only)?;
    if let Some(mut file) = state.file.as_ref().and_then(|file| file.try_clone().ok()) {
        file.flush()
            .map_err(|error| io_error(error, "could not flush the remote file"))?;
    }
    if state.preserve_mode
        && let Some(mode) = destination_mode.or(state.destination_mode)
    {
        fs::set_permissions(&state.temp, fs::Permissions::from_mode(mode))
            .map_err(|error| io_error(error, "could not preserve file permissions"))?;
    }
    fs::rename(&state.temp, &state.path)
        .map_err(|error| io_error(error, "could not replace the remote file"))?;
    let stat = stat_path(&state.path, false)?;
    Ok(stat.etag)
}

// ---------------------------------------------------------------------------
// Watches
// ---------------------------------------------------------------------------

struct WatchGuard {
    stop: Arc<AtomicBool>,
    watcher: Option<RecommendedWatcher>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for WatchGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Drop the watcher first so its callback sender closes and the debounce thread
        // wakes from recv_timeout promptly.
        self.watcher.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Create a watch off the connection's reader thread and store it on the daemon.
fn run_watch_task(task: WatchTask) {
    let WatchTask {
        shared,
        conn,
        id,
        request,
    } = task;
    let guard = match create_watch(conn.clone(), id, request, Arc::clone(&shared)) {
        Ok(guard) => guard,
        Err(error) => {
            conn.send_error(id, &error);
            return;
        }
    };
    let connected = shared
        .conns
        .lock()
        .map(|conns| conns.contains_key(&conn.id))
        .unwrap_or(false);
    if !connected {
        drop(guard);
        return;
    }
    let active = shared
        .watches
        .lock()
        .ok()
        .map(|watches| watches.keys().filter(|(cid, _)| *cid == conn.id).count());
    if active.is_some_and(|active| active >= shared.config.watch_limit) {
        drop(guard);
        let error = ErrorInfo::new(
            ErrorCode::Busy,
            "too many active watches on this connection",
        );
        conn.send_error(id, &error);
        return;
    }
    let inserted = shared
        .watches
        .lock()
        .map(|mut watches| watches.insert((conn.id, id), guard).is_none())
        .unwrap_or(false);
    if inserted {
        conn.send_frame(OK, id, encode_ok(None));
    } else {
        // If the connection disappeared while the watch was being built, drop it now.
        let guard = shared
            .watches
            .lock()
            .ok()
            .and_then(|mut watches| watches.remove(&(conn.id, id)));
        drop(guard);
        let error = ErrorInfo::new(ErrorCode::Io, "could not register the watch");
        conn.send_error(id, &error);
    }
}

fn create_watch(
    conn: ConnHandle,
    watch_id: u32,
    request: WatchRequest,
    shared: Arc<Shared>,
) -> Result<WatchGuard, ErrorInfo> {
    let path = validate_remote_path(&request.path)?;
    let path = fs::canonicalize(&path)
        .map_err(|error| io_error(error, format!("could not watch {}", path.display())))?;
    let (event_tx, event_rx) = bounded::<notify::Result<Event>>(WATCH_QUEUE);
    let overflow = Arc::new(AtomicBool::new(false));
    let overflow_callback = Arc::clone(&overflow);
    let mut watcher = notify::recommended_watcher(move |result| {
        if event_tx.try_send(result).is_err() {
            overflow_callback.store(true, Ordering::Relaxed);
        }
    })
    .map_err(|error| {
        ErrorInfo::new(
            ErrorCode::Io,
            format!("could not watch {}: {error}", path.display()),
        )
    })?;
    watcher
        .watch(
            &path,
            if request.recursive {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            },
        )
        .map_err(|error| {
            ErrorInfo::new(
                ErrorCode::Io,
                format!("could not watch {}: {error}", path.display()),
            )
        })?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);
    let shared_thread = Arc::clone(&shared);
    let thread = thread::Builder::new()
        .name("agent-watch".to_owned())
        .spawn(move || {
            watch_loop(
                conn,
                watch_id,
                event_rx,
                overflow,
                stop_thread,
                shared_thread,
            );
        })
        .map_err(|error| {
            ErrorInfo::new(
                ErrorCode::Io,
                format!("could not start the watch thread: {error}"),
            )
        })?;
    Ok(WatchGuard {
        stop,
        watcher: Some(watcher),
        thread: Some(thread),
    })
}

fn collect_watch_event(
    result: notify::Result<Event>,
    paths: &mut BTreeSet<String>,
    overflow: &mut bool,
) {
    match result {
        Ok(event) => {
            if matches!(event.kind, EventKind::Access(_)) {
                return;
            }
            for path in event.paths {
                if paths.len() >= MAX_WATCH_PATHS {
                    *overflow = true;
                    break;
                }
                paths.insert(path.to_string_lossy().into_owned());
            }
        }
        Err(_) => *overflow = true,
    }
}

fn watch_loop(
    conn: ConnHandle,
    watch_id: u32,
    events: Receiver<notify::Result<Event>>,
    overflow_flag: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    shared: Arc<Shared>,
) {
    while !stop.load(Ordering::Acquire) {
        let first = match events.recv_timeout(WATCH_DEBOUNCE) {
            Ok(event) => event,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        };
        let started = Instant::now();
        let mut paths = BTreeSet::new();
        let mut overflow = overflow_flag.swap(false, Ordering::Relaxed);
        collect_watch_event(first, &mut paths, &mut overflow);
        let mut disconnected = false;
        while started.elapsed() < WATCH_MAX_DELAY {
            if stop.load(Ordering::Acquire) {
                break;
            }
            match events.recv_timeout(WATCH_DEBOUNCE) {
                Ok(event) => {
                    collect_watch_event(event, &mut paths, &mut overflow);
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => break,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if paths.is_empty() && !overflow {
            if disconnected {
                break;
            }
            continue;
        }
        if let Ok(mut cache) = shared.git_cache.lock() {
            cache.clear();
        }
        let changed = FsChanged {
            overflow,
            paths: paths.into_iter().collect(),
        };
        if !conn.send(protocol::Frame::new(FS_CHANGED, watch_id, changed.encode())) {
            break;
        }
        if disconnected {
            break;
        }
    }
}

// ---------------------------------------------------------------------------
// PTY loop
// ---------------------------------------------------------------------------

struct OutputRing {
    data: VecDeque<u8>,
    start_seq: u64,
    total: u64,
    cap: usize,
}

impl OutputRing {
    fn new(cap: usize) -> Self {
        Self {
            data: VecDeque::new(),
            start_seq: 0,
            total: 0,
            cap: cap.max(1),
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        self.data.extend(bytes.iter().copied());
        self.total += bytes.len() as u64;
        if self.data.len() > self.cap {
            let drop = self.data.len() - self.cap;
            self.data.drain(..drop);
            self.start_seq += drop as u64;
        }
    }

    /// Replay from `last_seq`; a gap replays the whole ring instead.
    fn replay(&self, last_seq: u64) -> (AttachStatus, u64, Vec<u8>) {
        let (status, start) = if last_seq < self.start_seq || last_seq > self.total {
            (AttachStatus::Gap, self.start_seq)
        } else {
            (AttachStatus::Replayed, last_seq)
        };
        let offset = (start - self.start_seq) as usize;
        let bytes: Vec<u8> = self.data.iter().skip(offset).copied().collect();
        (status, start, bytes)
    }
}

struct PaneSubscriber {
    conn: ConnHandle,
    local_id: u32,
}

struct PtySession {
    stable_id: u64,
    pty: Option<Pty>,
    marker_gate: MarkerGate,
    filtered: Vec<u8>,
    ring: OutputRing,
    closed: bool,
    subscribers: HashMap<u64, PaneSubscriber>,
    detached_since: Option<Instant>,
}

fn pty_loop(shared: Arc<Shared>, config: DaemonConfig, commands: Receiver<PtyCommand>) {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_owned());
    let mut sessions: HashMap<u64, PtySession> = HashMap::new();
    let mut routes: HashMap<(u64, u32), u64> = HashMap::new();
    let mut idle_since: Option<Instant> = None;

    'outer: loop {
        if shared.stop.load(Ordering::Acquire) {
            break;
        }
        while let Ok(command) = commands.try_recv() {
            match command {
                PtyCommand::Open {
                    conn,
                    local_id,
                    request,
                } => open_session(
                    &shared,
                    &config,
                    &shell,
                    &mut sessions,
                    &mut routes,
                    conn,
                    local_id,
                    request,
                ),
                PtyCommand::Attach {
                    conn,
                    sessions: entries,
                } => {
                    for entry in entries {
                        attach_session(&conn, &mut sessions, &mut routes, entry);
                    }
                }
                PtyCommand::Input {
                    conn_id,
                    local_id,
                    payload,
                } => {
                    let Some(&stable_id) = routes.get(&(conn_id, local_id)) else {
                        if let Some(conn) = shared
                            .conns
                            .lock()
                            .ok()
                            .and_then(|map| map.get(&conn_id).cloned())
                        {
                            let error =
                                ErrorInfo::new(ErrorCode::NotFound, "no such terminal session");
                            conn.send_error(local_id, &error);
                        }
                        continue;
                    };
                    if let Some(session) = sessions.get_mut(&stable_id)
                        && let Some(pty) = session.pty.as_mut()
                        && let Err(error) = pty.write(&payload)
                        && let Some(conn) = shared
                            .conns
                            .lock()
                            .ok()
                            .and_then(|map| map.get(&conn_id).cloned())
                    {
                        let error = ErrorInfo::new(ErrorCode::Io, error.to_string());
                        conn.send_error(local_id, &error);
                    }
                }
                PtyCommand::Resize {
                    conn_id,
                    local_id,
                    rows,
                    cols,
                } => {
                    if let Some(&stable_id) = routes.get(&(conn_id, local_id))
                        && let Some(session) = sessions.get_mut(&stable_id)
                        && let Some(pty) = session.pty.as_mut()
                    {
                        let _ = pty.resize(vt::Size::new(cols, rows, 0, 0));
                    }
                }
                PtyCommand::Close { conn_id, local_id } => {
                    if let Some(stable_id) = routes.remove(&(conn_id, local_id))
                        && let Some(mut session) = sessions.remove(&stable_id)
                    {
                        session.subscribers.remove(&conn_id);
                        if let Some(mut pty) = session.pty.take() {
                            pty.kill();
                        }
                        send_closed(&mut session, &mut routes);
                    }
                    if let Some(conn) = shared
                        .conns
                        .lock()
                        .ok()
                        .and_then(|map| map.get(&conn_id).cloned())
                    {
                        let _ = conn.send_frame(CLOSED, local_id, Vec::new());
                    }
                }
                PtyCommand::Disconnect { conn_id } => {
                    routes.retain(|(id, _), _| *id != conn_id);
                    let now = Instant::now();
                    for session in sessions.values_mut() {
                        session.subscribers.remove(&conn_id);
                        if session.subscribers.is_empty() && session.detached_since.is_none() {
                            session.detached_since = Some(now);
                        }
                    }
                }
                PtyCommand::Shutdown => break 'outer,
            }
        }
        if shared.stop.load(Ordering::Acquire) {
            break;
        }

        // Pump PTY output for every session.
        for session in sessions.values_mut() {
            let Some(pty) = session.pty.as_ref() else {
                continue;
            };
            let events = pty.events();
            let mut filtered = std::mem::take(&mut session.filtered);
            let mut closed = false;
            loop {
                match events.try_recv() {
                    Ok(PtyEvent::Data(bytes)) => {
                        filtered.clear();
                        session.marker_gate.filter(&bytes, &mut filtered);
                        if !filtered.is_empty() {
                            let seq = session.ring.total;
                            session.ring.push(&filtered);
                            broadcast_data(session, &mut routes, seq, &filtered);
                        }
                    }
                    Ok(PtyEvent::Closed) => {
                        closed = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        closed = true;
                        break;
                    }
                }
            }
            session.filtered = filtered;
            if closed {
                session.closed = true;
                if let Some(mut pty) = session.pty.take() {
                    pty.kill();
                }
                send_closed(session, &mut routes);
                if session.subscribers.is_empty() && session.detached_since.is_none() {
                    session.detached_since = Some(Instant::now());
                }
            }
        }

        // Reap sessions that have been detached longer than the grace window.
        let now = Instant::now();
        for session in sessions.values_mut() {
            if session.subscribers.is_empty() {
                session.detached_since.get_or_insert(now);
            } else {
                session.detached_since = None;
            }
        }
        let expired: Vec<u64> = sessions
            .iter()
            .filter(|(_, session)| {
                session.subscribers.is_empty()
                    && session
                        .detached_since
                        .is_some_and(|since| now.duration_since(since) >= config.reconnect_grace)
            })
            .map(|(stable_id, _)| *stable_id)
            .collect();
        for stable_id in expired {
            if let Some(mut session) = sessions.remove(&stable_id)
                && let Some(mut pty) = session.pty.take()
            {
                pty.kill();
            }
            routes.retain(|_, value| *value != stable_id);
        }

        // Idle exit: no clients and no sessions for the idle window.
        let has_clients = shared
            .conns
            .lock()
            .map(|conns| !conns.is_empty())
            .unwrap_or(false);
        if !has_clients && sessions.is_empty() {
            let since = *idle_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= config.idle_exit {
                shared.stop.store(true, Ordering::Release);
                break;
            }
        } else {
            idle_since = None;
        }

        thread::sleep(PTY_TICK);
    }

    for (_, mut session) in sessions.drain() {
        if let Some(mut pty) = session.pty.take() {
            pty.kill();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn open_session(
    shared: &Shared,
    config: &DaemonConfig,
    shell: &str,
    sessions: &mut HashMap<u64, PtySession>,
    routes: &mut HashMap<(u64, u32), u64>,
    conn: ConnHandle,
    local_id: u32,
    request: OpenRequest,
) {
    let cwd = remote_cwd(&request.cwd);
    let size = vt::Size::new(request.cols, request.rows, 0, 0);
    match Pty::spawn_in_with_env(shell, cwd.as_deref(), size, &request.env) {
        Ok(pty) => {
            let stable_id = shared.next_stable.fetch_add(1, Ordering::Relaxed);
            let marker_gate = MarkerGate::new(pty.marker_nonce().map(str::to_owned));
            let mut subscribers = HashMap::new();
            subscribers.insert(
                conn.id,
                PaneSubscriber {
                    conn: conn.clone(),
                    local_id,
                },
            );
            sessions.insert(
                stable_id,
                PtySession {
                    stable_id,
                    pty: Some(pty),
                    marker_gate,
                    filtered: Vec::new(),
                    ring: OutputRing::new(config.ring_bytes),
                    closed: false,
                    subscribers,
                    detached_since: None,
                },
            );
            routes.insert((conn.id, local_id), stable_id);
            conn.send_frame(OPENED, local_id, stable_id.to_be_bytes().to_vec());
        }
        Err(error) => {
            let error = ErrorInfo::new(
                ErrorCode::Io,
                format!("could not start the remote shell: {error}"),
            );
            conn.send_error(local_id, &error);
        }
    }
}

fn attach_session(
    conn: &ConnHandle,
    sessions: &mut HashMap<u64, PtySession>,
    routes: &mut HashMap<(u64, u32), u64>,
    entry: AttachEntry,
) {
    let local_id = entry.local_id;
    let Some(session) = sessions.get_mut(&entry.stable_id) else {
        let attached = Attached {
            stable_id: entry.stable_id,
            status: AttachStatus::Unknown,
            next_seq: 0,
        };
        conn.send_frame(ATTACHED, local_id, attached.encode());
        return;
    };
    if let Some(previous) = session.subscribers.insert(
        conn.id,
        PaneSubscriber {
            conn: conn.clone(),
            local_id,
        },
    ) && previous.local_id != local_id
    {
        routes.remove(&(conn.id, previous.local_id));
    }
    routes.insert((conn.id, local_id), entry.stable_id);
    session.detached_since = None;
    let (status, start, replay) = session.ring.replay(entry.last_seq);
    let attached = Attached {
        stable_id: entry.stable_id,
        status,
        next_seq: session.ring.total,
    };
    conn.send_frame(ATTACHED, local_id, attached.encode());
    let mut offset = 0usize;
    while offset < replay.len() {
        let end = (offset + REPLAY_CHUNK).min(replay.len());
        conn.send_frame(
            DATA,
            local_id,
            encode_data(start + offset as u64, &replay[offset..end]),
        );
        offset = end;
    }
    if session.closed {
        conn.send_frame(CLOSED, local_id, entry.stable_id.to_be_bytes().to_vec());
    }
}

fn broadcast_data(
    session: &mut PtySession,
    routes: &mut HashMap<(u64, u32), u64>,
    seq: u64,
    bytes: &[u8],
) {
    let payload = encode_data(seq, bytes);
    let mut dead = Vec::new();
    for (&conn_id, subscriber) in &session.subscribers {
        if !subscriber
            .conn
            .try_send_frame(DATA, subscriber.local_id, payload.clone())
        {
            dead.push((conn_id, subscriber.local_id));
        }
    }
    for (conn_id, local_id) in dead {
        session.subscribers.remove(&conn_id);
        routes.remove(&(conn_id, local_id));
    }
    if session.subscribers.is_empty() && session.detached_since.is_none() {
        session.detached_since = Some(Instant::now());
    }
}

fn send_closed(session: &mut PtySession, routes: &mut HashMap<(u64, u32), u64>) {
    let payload = session.stable_id.to_be_bytes().to_vec();
    for (&conn_id, subscriber) in &session.subscribers {
        subscriber
            .conn
            .try_send_frame(CLOSED, subscriber.local_id, payload.clone());
        routes.remove(&(conn_id, subscriber.local_id));
    }
    session.subscribers.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_output_ring_replays_from_an_offset_and_marks_a_gap() {
        let mut ring = OutputRing::new(8);
        ring.push(b"abcd");
        let (status, start, bytes) = ring.replay(2);
        assert_eq!(status, AttachStatus::Replayed);
        assert_eq!(start, 2);
        assert_eq!(bytes, b"cd");
        let (status, start, bytes) = ring.replay(4);
        assert_eq!(status, AttachStatus::Replayed);
        assert_eq!(start, 4);
        assert!(bytes.is_empty());
        ring.push(b"efghij");
        // Ring cap is 8; offsets 0..2 were evicted.
        let (status, start, bytes) = ring.replay(1);
        assert_eq!(status, AttachStatus::Gap);
        assert_eq!(start, 2);
        assert_eq!(bytes, b"cdefghij");
        let (status, _, _) = ring.replay(99);
        assert_eq!(status, AttachStatus::Gap);
    }

    #[test]
    fn the_transfer_quota_is_bounded() {
        let resources = ConnResources::default();
        assert!(resources.reserve_transfer(2));
        assert!(resources.reserve_transfer(2));
        assert!(!resources.reserve_transfer(2));
        resources.release_transfer();
        assert!(resources.reserve_transfer(2));
    }

    #[test]
    fn a_write_checksum_mismatch_is_rejected_and_a_matching_chunk_is_accepted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file");
        let (temp, file) = fsutil::reserve_temp(&path).expect("temp");
        let mut state = WriteTransferState {
            path,
            temp,
            file: Some(file),
            received: 0,
            base_etag: None,
            create_only: true,
            preserve_mode: false,
            destination_mode: None,
        };
        let bad = WriteChunkRequest {
            transfer_id: 1,
            offset: 0,
            checksum: [0; 32],
            bytes: b"abc".to_vec(),
        };
        assert!(accept_chunk(&mut state, 1, &bad).is_err());
        let good = WriteChunkRequest {
            transfer_id: 1,
            offset: 0,
            checksum: chunk_checksum(b"abc"),
            bytes: b"abc".to_vec(),
        };
        accept_chunk(&mut state, 1, &good).expect("chunk");
        assert_eq!(state.received, 3);
        let out_of_order = WriteChunkRequest {
            transfer_id: 1,
            offset: 9,
            checksum: chunk_checksum(b"x"),
            bytes: b"x".to_vec(),
        };
        assert!(accept_chunk(&mut state, 1, &out_of_order).is_err());
    }
}
