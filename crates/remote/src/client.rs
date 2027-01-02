//! The local client side of the remote agent: persistent daemon connection over an SSH
//! stdio proxy, PTY channels, chunked filesystem RPCs and automatic reconnect/reattach.

use std::{
    collections::{HashMap, VecDeque},
    io::{Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::Path,
    process::Child,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, Sender, bounded, select, unbounded};
use term::Wake;
use workspace_fs::{SearchHit, SearchOutcome, TreeRow};

use crate::{
    deploy::{self, SshTransport, Transport},
    protocol::{
        self, ATTACH, ATTACHED, AttachEntry, AttachRequest, AttachStatus, Attached, CANCEL,
        CHUNK_SIZE, CLOSE, CLOSED, COPY, DATA, DirListing, ERROR, ErrorCode, ErrorInfo, FS_CHANGED,
        FsChanged, GIT_INFO, GIT_INFO_RESULT, GitInfoRequest, GitInfoResult, Hello, INPUT,
        LIST_DIR, LIST_DIR_RESULT, MKDIR, OK, OPEN, OPENED, OpenRequest, PING, PONG, READ,
        READ_CHUNK, READ_END, REMOVE, RENAME, RESIZE, SEARCH, SEARCH_DONE, SEARCH_RESULT, SHUTDOWN,
        STAT, STAT_RESULT, SearchDone, SearchRequest, Stat, StatRequest, TREE_SCAN,
        TREE_SCAN_RESULT, TreeScanRequest, UNWATCH, WATCH, WRITE_ABORT, WRITE_ACK, WRITE_BEGIN,
        WRITE_CHUNK, WRITE_COMMIT, WRITE_READY, WatchRequest, WriteAck, WriteBeginRequest,
        WriteChunkRequest, WriteCommitRequest, WriteReady, WriteReadyStatus, chunk_checksum,
        decode_data, decode_ok, decode_search_hits, decode_tree_rows, read_frame,
    },
};

/// How long a single request waits for its next reply frame.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long `shutdown` waits for the daemon's acknowledgement.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(500);
/// The outbound frame queue between callers and a connection's writer thread.
const WRITE_QUEUE: usize = 512;
/// How many write chunks may be in flight at once.
const WRITE_WINDOW: usize = 8;
/// Per-response queue depth; a request method drains it concurrently.
const RESPONSE_QUEUE: usize = 8;
/// Reconnect backoff bounds.
const RECONNECT_INITIAL: Duration = Duration::from_millis(100);
const RECONNECT_MAX: Duration = Duration::from_secs(2);

/// One entry in a remote directory listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteDirEntry {
    pub name: String,
    pub is_dir: bool,
}

/// A watch's event stream, keyed by the watch id the client allocated.
pub struct WatchHandle {
    pub watch_id: u32,
    pub events: Receiver<FsChanged>,
}

/// The channels one remote pane plugs into a [`term::StreamSession`].
pub struct AgentChannels {
    pub from_peer: Receiver<Vec<u8>>,
    pub to_peer: Sender<Vec<u8>>,
    pub close: Sender<()>,
    pub resize: Sender<vt::Size>,
    pub wake: Wake,
}

/// A transport factory used to reconnect after the current connection drops.
pub type ReconnectFn = Arc<dyn Fn() -> Result<Transport, String> + Send + Sync>;

/// A cloneable, thread-safe handle for agent RPCs and pane channels.
pub struct AgentRpc {
    shared: Arc<ClientShared>,
}

impl Clone for AgentRpc {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

/// The local end of the persistent remote agent connection for one host.
pub struct AgentClient {
    rpc: Arc<AgentRpc>,
    hello: Hello,
}

impl AgentClient {
    /// Start (or attach to) the remote daemon over `program` (`ssh`) and the host's
    /// control socket, uploading a selected agent binary when needed.
    pub fn start(
        program: &str,
        host: &str,
        socket: &Path,
        extra_args: &[String],
    ) -> Result<Self, String> {
        let target = deploy::probe_target(program, host, socket, extra_args)?;
        let local_exe = std::env::current_exe().map_err(|error| error.to_string())?;
        // A sibling `voidterm-agent` is the same build's small remote binary; prefer it
        // over uploading the whole desktop app when both sit beside each other.
        let deploy_exe = local_exe
            .parent()
            .map(|dir| dir.join("voidterm-agent"))
            .filter(|candidate| candidate.is_file())
            .unwrap_or(local_exe);
        let binary = deploy::select_agent(&target, &deploy_exe)?;
        let transport = Arc::new(SshTransport::new(program, host, socket, extra_args, binary));
        let first = transport.start()?;
        let factory: ReconnectFn = {
            let transport = Arc::clone(&transport);
            Arc::new(move || transport.start())
        };
        Self::from_transport(first, Some(factory))
    }

    /// Connect directly to a daemon Unix socket, with automatic reconnection/reattach
    /// on drops (for tests and local tools).
    pub fn connect_socket(socket: &Path) -> Result<Self, String> {
        let open = {
            let socket = socket.to_path_buf();
            move || connect_socket_transport(&socket)
        };
        let first = open()?;
        let factory: ReconnectFn = Arc::new(open);
        Self::from_transport(first, Some(factory))
    }

    /// Build a client over a freshly opened transport. `restart` supplies new transports
    /// after a connection drop; without it, panes end when the connection drops.
    pub fn from_transport(first: Transport, restart: Option<ReconnectFn>) -> Result<Self, String> {
        let shared = Arc::new(ClientShared::new(restart.is_some()));
        let hello = establish(&shared, first)?;
        if let Some(restart) = restart {
            let (lost_tx, lost_rx) = unbounded::<()>();
            if let Ok(mut slot) = shared.lost_tx.lock() {
                *slot = Some(lost_tx);
            }
            let shared_thread = Arc::clone(&shared);
            thread::Builder::new()
                .name("agent-reconnect".to_owned())
                .spawn(move || reconnect_loop(shared_thread, restart, lost_rx))
                .map_err(|error| error.to_string())?;
        }
        Ok(Self {
            rpc: Arc::new(AgentRpc {
                shared: Arc::clone(&shared),
            }),
            hello,
        })
    }

    /// The daemon's `HELLO` from the first connection.
    pub fn hello(&self) -> &Hello {
        &self.hello
    }

    /// The capability bits the daemon advertised on the first connection.
    pub fn capabilities(&self) -> u64 {
        self.rpc.shared.caps.load(Ordering::Acquire)
    }

    /// A cloneable handle for agent RPCs and pane channels.
    pub fn rpc(&self) -> AgentRpc {
        (*self.rpc).clone()
    }

    /// A weak handle for filesystem write-through sinks.
    pub fn rpc_weak(&self) -> Weak<AgentRpc> {
        Arc::downgrade(&self.rpc)
    }

    /// Open one multiplexed remote PTY and return the channels its session drives.
    pub fn open_pane(&self, size: vt::Size) -> AgentChannels {
        self.rpc.open_pane(size)
    }

    /// Open a remote PTY with an explicit cwd, environment and origin token.
    pub fn open_pane_with(&self, request: OpenRequest) -> AgentChannels {
        self.rpc.open_pane_with(request)
    }

    /// Ask the host's daemon to shut down (clean app quit). Sessions are killed.
    pub fn shutdown(&self) {
        if let Ok(pending) = self.rpc.pending(SHUTDOWN, &[]) {
            let _ = pending.wait(SHUTDOWN_TIMEOUT);
        }
        self.close();
    }

    /// End this process's side of the connection without stopping the daemon; remote
    /// sessions stay for the reconnect grace window.
    pub fn close(&self) {
        self.rpc.shared.close();
    }
}

impl Drop for AgentClient {
    fn drop(&mut self) {
        self.close();
    }
}

/// Connect directly to a daemon socket as a transport.
fn connect_socket_transport(socket: &Path) -> Result<Transport, String> {
    let stream = UnixStream::connect(socket)
        .map_err(|error| format!("could not connect to {}: {error}", socket.display()))?;
    let reader = stream.try_clone().map_err(|error| error.to_string())?;
    let writer = stream.try_clone().map_err(|error| error.to_string())?;
    let shutdown = stream.try_clone().map_err(|error| error.to_string())?;
    Ok(Transport {
        reader: Box::new(reader),
        writer: Box::new(writer),
        child: None,
        shutdown: Some(Box::new(move || {
            let _ = shutdown.shutdown(Shutdown::Both);
        })),
    })
}

/// One outbound item for a connection's writer thread.
enum WriteMsg {
    Frame(Vec<u8>),
}

/// Keeps the SSH child alive with the connection and kills it when the connection ends.
struct ChildGuard {
    child: Mutex<Option<Child>>,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock()
            && let Some(child) = child.as_mut()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

struct Connection {
    out: Sender<WriteMsg>,
    generation: u64,
    _guard: Arc<ChildGuard>,
    shutdown: Option<Box<dyn Fn() + Send + Sync>>,
}

struct PaneTarget {
    sender: Sender<Vec<u8>>,
    wake: Wake,
    stable_id: Option<u64>,
    last_seq: u64,
    size: vt::Size,
    open: OpenRequest,
}

struct ClientShared {
    next_id: AtomicU32,
    next_generation: AtomicU64,
    panes: Mutex<HashMap<u32, PaneTarget>>,
    responses: Mutex<HashMap<u32, Sender<protocol::Frame>>>,
    watches: Mutex<HashMap<u32, Sender<FsChanged>>>,
    connection: Mutex<Option<Connection>>,
    closed: AtomicBool,
    reconnect_enabled: bool,
    caps: AtomicU64,
    lost_tx: Mutex<Option<Sender<()>>>,
}

impl ClientShared {
    fn new(reconnect_enabled: bool) -> Self {
        Self {
            next_id: AtomicU32::new(1),
            next_generation: AtomicU64::new(0),
            panes: Mutex::new(HashMap::new()),
            responses: Mutex::new(HashMap::new()),
            watches: Mutex::new(HashMap::new()),
            connection: Mutex::new(None),
            closed: AtomicBool::new(false),
            reconnect_enabled,
            caps: AtomicU64::new(0),
            lost_tx: Mutex::new(None),
        }
    }

    fn next_id(&self) -> u32 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn send_raw(&self, kind: u8, id: u32, payload: &[u8]) -> Result<(), String> {
        let out = self
            .connection
            .lock()
            .ok()
            .and_then(|connection| connection.as_ref().map(|conn| conn.out.clone()));
        let Some(out) = out else {
            return Err("the agent connection is closed".to_owned());
        };
        out.send(WriteMsg::Frame(protocol::encode(kind, id, payload)))
            .map_err(|_| "the agent connection is closed".to_owned())
    }

    fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Ok(mut responses) = self.responses.lock() {
            responses.clear();
        }
        if let Ok(mut watches) = self.watches.lock() {
            watches.clear();
        }
        let conn = self.connection.lock().ok().and_then(|mut slot| slot.take());
        if let Some(conn) = conn {
            if let Some(shutdown) = conn.shutdown.as_ref() {
                shutdown();
            }
            drop(conn);
        }
        let panes = self
            .panes
            .lock()
            .map(|mut map| map.drain().map(|(_, pane)| pane).collect::<Vec<_>>())
            .unwrap_or_default();
        for pane in panes {
            pane.wake.notify();
        }
    }
}

/// Establish a connection over `transport`, reading and validating its `HELLO`.
fn establish(shared: &Arc<ClientShared>, transport: Transport) -> Result<Hello, String> {
    let Transport {
        reader,
        writer,
        child,
        shutdown,
    } = transport;
    let mut reader = reader;
    let guard = Arc::new(ChildGuard {
        child: Mutex::new(child),
    });
    let hello = deploy::expect_hello(&mut reader)?;
    shared.caps.store(hello.capabilities, Ordering::Release);
    let generation = shared.next_generation.fetch_add(1, Ordering::AcqRel) + 1;
    let (out_tx, out_rx) = bounded::<WriteMsg>(WRITE_QUEUE);
    if let Ok(mut slot) = shared.connection.lock() {
        if let Some(previous) = slot.take()
            && let Some(shutdown) = previous.shutdown.as_ref()
        {
            shutdown();
        }
        *slot = Some(Connection {
            out: out_tx.clone(),
            generation,
            _guard: Arc::clone(&guard),
            shutdown,
        });
    } else {
        return Err("the agent connection state is poisoned".to_owned());
    }
    let writer_shared = Arc::clone(shared);
    thread::Builder::new()
        .name("agent-connection-out".to_owned())
        .spawn(move || writer_thread(writer, out_rx, writer_shared, generation))
        .map_err(|error| error.to_string())?;
    let reader_shared = Arc::clone(shared);
    thread::Builder::new()
        .name("agent-connection-in".to_owned())
        .spawn(move || reader_thread(reader, reader_shared, generation))
        .map_err(|error| error.to_string())?;
    Ok(hello)
}

fn writer_thread(
    mut writer: Box<dyn Write + Send>,
    rx: Receiver<WriteMsg>,
    shared: Arc<ClientShared>,
    generation: u64,
) {
    while let Ok(WriteMsg::Frame(bytes)) = rx.recv() {
        if writer.write_all(&bytes).is_err() {
            break;
        }
    }
    let _ = writer.flush();
    drop(writer);
    connection_lost(&shared, generation);
}

fn reader_thread(mut reader: Box<dyn Read + Send>, shared: Arc<ClientShared>, generation: u64) {
    while let Ok(Some(frame)) = read_frame(&mut reader) {
        dispatch_frame(&shared, frame);
    }
    connection_lost(&shared, generation);
}

fn dispatch_frame(shared: &ClientShared, frame: protocol::Frame) {
    match frame.kind {
        DATA => {
            let Ok((seq, bytes)) = decode_data(&frame.payload) else {
                return;
            };
            let target = shared.panes.lock().ok().and_then(|mut panes| {
                let pane = panes.get_mut(&frame.id)?;
                pane.last_seq = seq + bytes.len() as u64;
                Some((pane.sender.clone(), pane.wake.clone()))
            });
            if let Some((sender, wake)) = target {
                let _ = sender.send(bytes);
                wake.notify();
            }
        }
        CLOSED => {
            let target = shared
                .panes
                .lock()
                .ok()
                .and_then(|mut panes| panes.remove(&frame.id));
            if let Some(target) = target {
                target.wake.notify();
            }
        }
        OPENED => {
            let mut input = protocol::Decoder::new(&frame.payload);
            let Ok(stable_id) = input.u64() else {
                return;
            };
            if let Ok(mut panes) = shared.panes.lock()
                && let Some(pane) = panes.get_mut(&frame.id)
            {
                pane.stable_id = Some(stable_id);
            }
        }
        ATTACHED => {
            let Ok(attached) = Attached::decode(&frame.payload) else {
                return;
            };
            if attached.status == AttachStatus::Unknown {
                let target = shared
                    .panes
                    .lock()
                    .ok()
                    .and_then(|mut panes| panes.remove(&frame.id));
                if let Some(target) = target {
                    target.wake.notify();
                }
            }
        }
        ERROR => {
            let target = shared
                .panes
                .lock()
                .ok()
                .and_then(|panes| panes.contains_key(&frame.id).then_some(()));
            if target.is_some() {
                let target = shared
                    .panes
                    .lock()
                    .ok()
                    .and_then(|mut panes| panes.remove(&frame.id));
                if let Some(target) = target {
                    let message = ErrorInfo::decode(&frame.payload)
                        .map(|error| error.message)
                        .unwrap_or_else(|_| String::from_utf8_lossy(&frame.payload).into_owned());
                    let _ = target.sender.send(message.into_bytes());
                    target.wake.notify();
                }
            } else {
                deliver_response(shared, frame);
            }
        }
        FS_CHANGED => {
            let Ok(changed) = FsChanged::decode(&frame.payload) else {
                return;
            };
            let sender = shared
                .watches
                .lock()
                .ok()
                .and_then(|watches| watches.get(&frame.id).cloned());
            if let Some(sender) = sender {
                let _ = sender.send(changed);
            }
        }
        _ => deliver_response(shared, frame),
    }
}

fn deliver_response(shared: &ClientShared, frame: protocol::Frame) {
    let sender = shared
        .responses
        .lock()
        .ok()
        .and_then(|responses| responses.get(&frame.id).cloned());
    if let Some(sender) = sender {
        let _ = sender.send(frame);
    }
}

/// Handle a dropped connection: fail pending requests, drop watches, and either keep
/// panes for automatic reattach or end them when no reconnect is configured.
fn connection_lost(shared: &Arc<ClientShared>, generation: u64) {
    let removed = {
        let Ok(mut slot) = shared.connection.lock() else {
            return;
        };
        if slot
            .as_ref()
            .is_some_and(|conn| conn.generation == generation)
        {
            slot.take()
        } else {
            None
        }
    };
    let Some(conn) = removed else {
        return;
    };
    if let Some(shutdown) = conn.shutdown.as_ref() {
        shutdown();
    }
    drop(conn);
    if let Ok(mut responses) = shared.responses.lock() {
        responses.clear();
    }
    if let Ok(mut watches) = shared.watches.lock() {
        watches.clear();
    }
    if !shared.reconnect_enabled {
        let panes = shared
            .panes
            .lock()
            .map(|mut map| map.drain().map(|(_, pane)| pane).collect::<Vec<_>>())
            .unwrap_or_default();
        for pane in panes {
            pane.wake.notify();
        }
    }
    if !shared.closed.load(Ordering::Acquire)
        && let Ok(slot) = shared.lost_tx.lock()
        && let Some(sender) = slot.as_ref()
    {
        let _ = sender.send(());
    }
}

fn reconnect_loop(shared: Arc<ClientShared>, restart: ReconnectFn, lost: Receiver<()>) {
    while !shared.closed.load(Ordering::Acquire) {
        match lost.recv_timeout(Duration::from_millis(200)) {
            Ok(()) => {}
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
        if shared.closed.load(Ordering::Acquire) {
            break;
        }
        let mut backoff = RECONNECT_INITIAL;
        loop {
            if shared.closed.load(Ordering::Acquire) {
                return;
            }
            if let Ok(transport) = restart()
                && establish(&shared, transport).is_ok()
            {
                reattach_panes(&shared);
                break;
            }
            let deadline = Instant::now() + backoff;
            while Instant::now() < deadline {
                if shared.closed.load(Ordering::Acquire) {
                    return;
                }
                thread::sleep(Duration::from_millis(20));
            }
            backoff = (backoff * 2).min(RECONNECT_MAX);
        }
    }
}

/// Reattach existing sessions and reopen panes that never received `OPENED`.
fn reattach_panes(shared: &Arc<ClientShared>) {
    let mut attach = Vec::new();
    let mut reopen = Vec::new();
    if let Ok(panes) = shared.panes.lock() {
        for (&id, pane) in panes.iter() {
            if let Some(stable_id) = pane.stable_id {
                attach.push(AttachEntry {
                    local_id: id,
                    stable_id,
                    last_seq: pane.last_seq,
                });
            } else {
                reopen.push((id, pane.open.clone(), pane.size));
            }
        }
    }
    let can_attach = shared.caps.load(Ordering::Acquire) & protocol::caps::ATTACH != 0;
    if can_attach && !attach.is_empty() {
        let request = AttachRequest { sessions: attach };
        let id = shared.next_id();
        if shared.send_raw(ATTACH, id, &request.encode()).is_ok() {
            // Restore each reattached pane's grid size.
            let sizes: Vec<(u32, vt::Size)> = shared
                .panes
                .lock()
                .map(|panes| panes.iter().map(|(&id, pane)| (id, pane.size)).collect())
                .unwrap_or_default();
            for (id, size) in sizes {
                let mut payload = [0u8; 4];
                payload[..2].copy_from_slice(&size.rows.to_be_bytes());
                payload[2..].copy_from_slice(&size.cols.to_be_bytes());
                let _ = shared.send_raw(RESIZE, id, &payload);
            }
        }
    } else if !can_attach {
        let dropped: Vec<PaneTarget> = shared
            .panes
            .lock()
            .map(|mut panes| {
                panes
                    .extract_if(|_, pane| pane.stable_id.is_some())
                    .map(|(_, pane)| pane)
                    .collect()
            })
            .unwrap_or_default();
        for pane in dropped {
            pane.wake.notify();
        }
    }
    for (id, request, _) in reopen {
        let _ = shared.send_raw(OPEN, id, &request.encode());
    }
}

/// A pending response channel that removes itself from the table when dropped.
struct Pending {
    shared: Arc<ClientShared>,
    id: u32,
    rx: Receiver<protocol::Frame>,
}

impl Pending {
    fn wait(&self, timeout: Duration) -> Result<protocol::Frame, ErrorInfo> {
        match self.rx.recv_timeout(timeout) {
            Ok(frame) => frame_or_error(frame),
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => Err(ErrorInfo::new(
                ErrorCode::Io,
                "the remote agent did not answer",
            )),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => Err(ErrorInfo::new(
                ErrorCode::Io,
                "the agent connection is closed",
            )),
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Ok(mut responses) = self.shared.responses.lock() {
            responses.remove(&self.id);
        }
    }
}

fn frame_or_error(frame: protocol::Frame) -> Result<protocol::Frame, ErrorInfo> {
    if frame.kind == ERROR {
        return Err(ErrorInfo::decode(&frame.payload).unwrap_or_else(|_| {
            ErrorInfo::new(
                ErrorCode::Io,
                String::from_utf8_lossy(&frame.payload).into_owned(),
            )
        }));
    }
    Ok(frame)
}

fn connection_error(error: String) -> ErrorInfo {
    ErrorInfo::new(ErrorCode::Io, error)
}

impl AgentRpc {
    fn require_cap(&self, bit: u64, name: &str) -> Result<(), ErrorInfo> {
        if self.shared.caps.load(Ordering::Acquire) & bit == 0 {
            return Err(ErrorInfo::new(
                ErrorCode::Unsupported,
                format!("the remote agent does not support {name}"),
            ));
        }
        Ok(())
    }

    fn pending(&self, kind: u8, payload: &[u8]) -> Result<Pending, ErrorInfo> {
        let id = self.shared.next_id();
        let (tx, rx) = bounded::<protocol::Frame>(RESPONSE_QUEUE);
        if let Ok(mut responses) = self.shared.responses.lock() {
            responses.insert(id, tx);
        } else {
            return Err(connection_error(
                "the response table is poisoned".to_owned(),
            ));
        }
        let pending = Pending {
            shared: Arc::clone(&self.shared),
            id,
            rx,
        };
        self.shared
            .send_raw(kind, id, payload)
            .map_err(connection_error)?;
        Ok(pending)
    }

    /// A simple request expecting one reply frame.
    fn request(&self, kind: u8, payload: &[u8]) -> Result<protocol::Frame, ErrorInfo> {
        let pending = self.pending(kind, payload)?;
        pending.wait(REQUEST_TIMEOUT)
    }

    /// Open one multiplexed remote PTY and return the channels its session drives.
    pub fn open_pane(&self, size: vt::Size) -> AgentChannels {
        self.open_pane_with(OpenRequest {
            rows: size.rows,
            cols: size.cols,
            cwd: String::new(),
            origin_token: String::new(),
            env: Vec::new(),
        })
    }

    /// Open a remote PTY with an explicit cwd, environment and origin token.
    pub fn open_pane_with(&self, request: OpenRequest) -> AgentChannels {
        let id = self.shared.next_id();
        let size = vt::Size::new(request.cols, request.rows, 0, 0);
        let (from_tx, from_peer) = unbounded::<Vec<u8>>();
        let (to_peer, to_rx) = bounded::<Vec<u8>>(256);
        let (close, close_rx) = bounded::<()>(4);
        let (resize, resize_rx) = bounded::<vt::Size>(8);
        let wake = Wake::new();
        let _ = self.require_cap(protocol::caps::PTY, "terminals");
        if let Ok(mut panes) = self.shared.panes.lock() {
            panes.insert(
                id,
                PaneTarget {
                    sender: from_tx,
                    wake: wake.clone(),
                    stable_id: None,
                    last_seq: 0,
                    size,
                    open: request.clone(),
                },
            );
        }
        let _ = self.shared.send_raw(OPEN, id, &request.encode());
        let shared = Arc::clone(&self.shared);
        thread::Builder::new()
            .name(format!("agent-pane-{id}"))
            .spawn(move || {
                let mut close_sent = false;
                loop {
                    select! {
                        recv(to_rx) -> message => match message {
                            Ok(bytes) => {
                                let _ = shared.send_raw(INPUT, id, &bytes);
                            }
                            Err(_) => break,
                        },
                        recv(close_rx) -> _ => {
                            let _ = shared.send_raw(CLOSE, id, &[]);
                            close_sent = true;
                            break;
                        },
                        recv(resize_rx) -> message => {
                            if let Ok(size) = message {
                                if let Ok(mut panes) = shared.panes.lock()
                                    && let Some(pane) = panes.get_mut(&id)
                                {
                                    pane.size = size;
                                }
                                let mut payload = [0u8; 4];
                                payload[..2].copy_from_slice(&size.rows.to_be_bytes());
                                payload[2..].copy_from_slice(&size.cols.to_be_bytes());
                                let _ = shared.send_raw(RESIZE, id, &payload);
                            }
                        },
                    }
                }
                if !close_sent {
                    let _ = shared.send_raw(CLOSE, id, &[]);
                }
                if let Ok(mut panes) = shared.panes.lock()
                    && let Some(pane) = panes.remove(&id)
                {
                    pane.wake.notify();
                }
            })
            .expect("agent pane thread");
        AgentChannels {
            from_peer,
            to_peer,
            close,
            resize,
            wake,
        }
    }

    /// List a remote directory (hidden entries omitted), returning its resolved absolute
    /// path and its entries. Mirrors the older agent API.
    pub fn list_dir(&self, path: &str) -> Result<(String, Vec<RemoteDirEntry>), String> {
        let listing = self
            .list_dir_with_hidden(path, false)
            .map_err(|e| e.to_string())?;
        let entries = listing
            .entries
            .into_iter()
            .map(|entry| RemoteDirEntry {
                name: entry.name,
                is_dir: entry.is_dir,
            })
            .collect();
        Ok((listing.path, entries))
    }

    /// List a remote directory with the hidden-entry choice.
    pub fn list_dir_with_hidden(
        &self,
        path: &str,
        include_hidden: bool,
    ) -> Result<DirListing, ErrorInfo> {
        self.require_cap(protocol::caps::CHUNKED_FS, "remote files")?;
        let mut payload = protocol::Encoder::new();
        payload.str(path);
        payload.bool(include_hidden);
        let frame = self.request(LIST_DIR, &payload.finish())?;
        if frame.kind != LIST_DIR_RESULT {
            return Err(connection_error(
                "bad directory listing from the agent".to_owned(),
            ));
        }
        DirListing::decode(&frame.payload)
            .map_err(|error| connection_error(format!("bad directory listing: {error}")))
    }

    /// Stat a remote path without following a final symlink.
    pub fn stat(&self, path: &str) -> Result<Stat, ErrorInfo> {
        self.stat_with_follow(path, false)
    }

    /// Stat a remote path, optionally following a final symlink.
    pub fn stat_with_follow(&self, path: &str, follow: bool) -> Result<Stat, ErrorInfo> {
        self.require_cap(protocol::caps::CHUNKED_FS, "remote files")?;
        let request = StatRequest {
            path: path.to_owned(),
            follow,
        };
        let frame = self.request(STAT, &request.encode())?;
        if frame.kind != STAT_RESULT {
            return Err(connection_error("bad stat reply from the agent".to_owned()));
        }
        Stat::decode(&frame.payload)
            .map_err(|error| connection_error(format!("bad stat reply: {error}")))
    }

    /// Read a file on the remote host in chunks.
    pub fn read_file(&self, path: &str) -> Result<Vec<u8>, String> {
        self.read_file_info(path)
            .map(|(bytes, _)| bytes)
            .map_err(|e| e.to_string())
    }

    /// Read a file and its etag.
    pub fn read_file_info(&self, path: &str) -> Result<(Vec<u8>, protocol::Etag), ErrorInfo> {
        self.require_cap(protocol::caps::CHUNKED_FS, "remote files")?;
        let mut payload = protocol::Encoder::new();
        payload.str(path);
        let pending = self.pending(READ, &payload.finish())?;
        let mut bytes = Vec::new();
        loop {
            let frame = pending.wait(REQUEST_TIMEOUT)?;
            match frame.kind {
                READ_CHUNK => {
                    let (offset, chunk) = decode_data(&frame.payload)
                        .map_err(|error| connection_error(format!("bad read chunk: {error}")))?;
                    if offset != bytes.len() as u64 {
                        return Err(connection_error(
                            "read chunks arrived out of order".to_owned(),
                        ));
                    }
                    bytes.extend_from_slice(&chunk);
                }
                READ_END => {
                    let mut input = protocol::Decoder::new(&frame.payload);
                    let size = input
                        .u64()
                        .map_err(|error| connection_error(error.to_string()))?;
                    let etag = input
                        .etag()
                        .map_err(|error| connection_error(error.to_string()))?;
                    input
                        .finish()
                        .map_err(|error| connection_error(error.to_string()))?;
                    if size != bytes.len() as u64 {
                        return Err(connection_error(
                            "the read size did not match the chunks received".to_owned(),
                        ));
                    }
                    return Ok((bytes, etag));
                }
                other => {
                    return Err(connection_error(format!(
                        "unexpected reply {other} to a read"
                    )));
                }
            }
        }
    }

    /// Write a file on the remote host atomically (legacy unconditional form).
    pub fn write_file(&self, path: &str, data: &[u8]) -> Result<(), String> {
        self.write_file_conditional(path, data, None, false, true)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Write a file with conditional conflict checks and chunk checksums.
    ///
    /// `base_etag` must match the destination's current etag when the file exists; a
    /// missing base with `create_only` fails if the destination exists.
    pub fn write_file_conditional(
        &self,
        path: &str,
        data: &[u8],
        base_etag: Option<protocol::Etag>,
        create_only: bool,
        preserve_mode: bool,
    ) -> Result<protocol::Etag, ErrorInfo> {
        self.require_cap(protocol::caps::CHUNKED_FS, "remote files")?;
        let op_id = protocol::new_op_id();
        let begin = WriteBeginRequest {
            op_id,
            path: path.to_owned(),
            create_only,
            preserve_mode,
            base_etag,
        };
        let frame = self.request(WRITE_BEGIN, &begin.encode())?;
        if frame.kind != WRITE_READY {
            return Err(connection_error(
                "bad write reply from the agent".to_owned(),
            ));
        }
        let ready = WriteReady::decode(&frame.payload)
            .map_err(|error| connection_error(error.to_string()))?;
        if ready.status == WriteReadyStatus::AlreadyCommitted {
            return ready
                .etag
                .ok_or_else(|| connection_error("the write reply carried no etag".to_owned()));
        }
        let transfer_id = ready.transfer_id;
        let abort = |rpc: &AgentRpc| {
            let mut payload = protocol::Encoder::new();
            payload.u32(transfer_id);
            let id = rpc.shared.next_id();
            let _ = rpc.shared.send_raw(WRITE_ABORT, id, &payload.finish());
        };
        let chunks: Vec<&[u8]> = if data.is_empty() {
            Vec::new()
        } else {
            data.chunks(CHUNK_SIZE).collect()
        };
        let mut in_flight: VecDeque<Pending> = VecDeque::with_capacity(WRITE_WINDOW);
        let mut next_offset = 0u64;
        for chunk in chunks {
            let request = WriteChunkRequest {
                transfer_id,
                offset: next_offset,
                checksum: chunk_checksum(chunk),
                bytes: chunk.to_vec(),
            };
            let pending = match self.pending(WRITE_CHUNK, &request.encode()) {
                Ok(pending) => pending,
                Err(error) => {
                    abort(self);
                    return Err(error);
                }
            };
            in_flight.push_back(pending);
            next_offset += chunk.len() as u64;
            if in_flight.len() >= WRITE_WINDOW
                && let Err(error) = self.wait_ack(in_flight.pop_front().expect("windowed chunk"))
            {
                abort(self);
                return Err(error);
            }
        }
        while let Some(pending) = in_flight.pop_front() {
            if let Err(error) = self.wait_ack(pending) {
                abort(self);
                return Err(error);
            }
        }
        let commit = WriteCommitRequest { op_id, transfer_id };
        let pending = match self.pending(WRITE_COMMIT, &commit.encode()) {
            Ok(pending) => pending,
            Err(error) => {
                abort(self);
                return Err(error);
            }
        };
        let frame = match pending.wait(REQUEST_TIMEOUT) {
            Ok(frame) => frame,
            Err(error) => {
                if error.code != ErrorCode::Conflict && error.code != ErrorCode::Io {
                    abort(self);
                }
                return Err(error);
            }
        };
        if frame.kind != OK {
            return Err(connection_error(format!(
                "unexpected reply {} to a write commit",
                frame.kind
            )));
        }
        decode_ok(&frame.payload)
            .map_err(|error| connection_error(error.to_string()))?
            .ok_or_else(|| connection_error("the write commit returned no etag".to_owned()))
    }

    fn wait_ack(&self, pending: Pending) -> Result<(), ErrorInfo> {
        let frame = pending.wait(REQUEST_TIMEOUT)?;
        match frame.kind {
            WRITE_ACK => {
                WriteAck::decode(&frame.payload)
                    .map_err(|error| connection_error(error.to_string()))?;
                Ok(())
            }
            other => Err(connection_error(format!(
                "unexpected reply {other} to a write chunk"
            ))),
        }
    }

    /// Scan a remote tree with the shared tree semantics.
    pub fn tree_scan(&self, request: TreeScanRequest) -> Result<Vec<TreeRow>, ErrorInfo> {
        self.require_cap(protocol::caps::TREE_SCAN, "remote tree scans")?;
        let frame = self.request(TREE_SCAN, &request.encode())?;
        if frame.kind != TREE_SCAN_RESULT {
            return Err(connection_error(
                "bad tree scan reply from the agent".to_owned(),
            ));
        }
        decode_tree_rows(&frame.payload)
            .map_err(|error| connection_error(format!("bad tree scan reply: {error}")))
    }

    /// Search a remote root, collecting the streamed hits.
    pub fn search(&self, root: &str, query: &str, limit: u32) -> Result<SearchOutcome, ErrorInfo> {
        self.require_cap(protocol::caps::SEARCH, "remote search")?;
        let request = SearchRequest {
            root: root.to_owned(),
            query: query.to_owned(),
            limit,
        };
        let pending = self.pending(SEARCH, &request.encode())?;
        let mut hits: Vec<SearchHit> = Vec::new();
        loop {
            let frame = pending.wait(REQUEST_TIMEOUT)?;
            match frame.kind {
                SEARCH_RESULT => {
                    let batch = decode_search_hits(&frame.payload)
                        .map_err(|error| connection_error(error.to_string()))?;
                    hits.extend(batch);
                }
                SEARCH_DONE => {
                    let done = SearchDone::decode(&frame.payload)
                        .map_err(|error| connection_error(error.to_string()))?;
                    return Ok(SearchOutcome {
                        hits,
                        truncated: done.truncated,
                    });
                }
                other => {
                    return Err(connection_error(format!(
                        "unexpected reply {other} to a search"
                    )));
                }
            }
        }
    }

    /// Cancel an in-flight request id. The daemon replies with a cancelled error or drops
    /// the results.
    pub fn cancel(&self, target_id: u32) {
        let mut payload = protocol::Encoder::new();
        payload.u32(target_id);
        let id = self.shared.next_id();
        let _ = self.shared.send_raw(CANCEL, id, &payload.finish());
    }

    /// The git branch and working-tree changes of a remote root.
    pub fn git_info(&self, root: &str, refresh: bool) -> Result<GitInfoResult, ErrorInfo> {
        self.require_cap(protocol::caps::GIT, "remote git")?;
        let request = GitInfoRequest {
            root: root.to_owned(),
            refresh,
        };
        let frame = self.request(GIT_INFO, &request.encode())?;
        if frame.kind != GIT_INFO_RESULT {
            return Err(connection_error("bad git reply from the agent".to_owned()));
        }
        GitInfoResult::decode(&frame.payload)
            .map_err(|error| connection_error(format!("bad git reply: {error}")))
    }

    /// The git branch of a directory on the remote host.
    pub fn git_branch(&self, path: &str) -> Option<String> {
        self.git_info(path, false).ok()?.branch
    }

    fn mutation_op(
        &self,
        kind: u8,
        op_id: protocol::OpId,
        payload: &[u8],
    ) -> Result<Option<protocol::Etag>, ErrorInfo> {
        self.require_cap(protocol::caps::CHUNKED_FS, "remote files")?;
        let mut full = protocol::Encoder::new();
        full.fixed(op_id);
        full.raw(payload);
        let frame = self.request(kind, &full.finish())?;
        if frame.kind != OK {
            return Err(connection_error(format!(
                "unexpected reply {} to a mutation",
                frame.kind
            )));
        }
        decode_ok(&frame.payload)
            .map_err(|error| connection_error(format!("bad mutation reply: {error}")))
    }

    /// Create a directory; returns its new etag.
    pub fn mkdir(&self, path: &str) -> Result<Option<protocol::Etag>, ErrorInfo> {
        let mut payload = protocol::Encoder::new();
        payload.str(path);
        self.mutation_op(MKDIR, protocol::new_op_id(), &payload.finish())
    }

    /// Rename or move an entry (no overwrite); returns its new etag.
    pub fn rename_path(&self, from: &str, to: &str) -> Result<Option<protocol::Etag>, ErrorInfo> {
        let mut payload = protocol::Encoder::new();
        payload.str(from);
        payload.str(to);
        self.mutation_op(RENAME, protocol::new_op_id(), &payload.finish())
    }

    /// Copy an entry (no overwrite); returns the copy's etag.
    pub fn copy_path(&self, from: &str, to: &str) -> Result<Option<protocol::Etag>, ErrorInfo> {
        let mut payload = protocol::Encoder::new();
        payload.str(from);
        payload.str(to);
        self.mutation_op(COPY, protocol::new_op_id(), &payload.finish())
    }

    /// Remove a file or directory recursively.
    pub fn remove_path(&self, path: &str) -> Result<Option<protocol::Etag>, ErrorInfo> {
        let mut payload = protocol::Encoder::new();
        payload.str(path);
        self.mutation_op(REMOVE, protocol::new_op_id(), &payload.finish())
    }

    /// Create a directory on the remote host.
    pub fn create_dir(&self, path: &str) -> Result<(), String> {
        self.mkdir(path).map(|_| ()).map_err(|e| e.to_string())
    }

    /// Rename or move an entry on the remote host.
    pub fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        self.rename_path(from, to)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Copy an entry on the remote host.
    #[allow(dead_code)]
    pub fn copy(&self, from: &str, to: &str) -> Result<(), String> {
        self.copy_path(from, to)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Remove a file or directory on the remote host.
    pub fn remove(&self, path: &str) -> Result<(), String> {
        self.remove_path(path)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Start watching a remote path; `FS_CHANGED` events arrive on the returned handle.
    pub fn watch(&self, path: &str, recursive: bool) -> Result<WatchHandle, ErrorInfo> {
        self.require_cap(protocol::caps::WATCH, "remote watches")?;
        let watch_id = self.shared.next_id();
        let (events_tx, events) = unbounded::<FsChanged>();
        if let Ok(mut watches) = self.shared.watches.lock() {
            watches.insert(watch_id, events_tx);
        }
        let request = WatchRequest {
            path: path.to_owned(),
            recursive,
        };
        let (ack_tx, ack_rx) = bounded::<protocol::Frame>(RESPONSE_QUEUE);
        if let Ok(mut responses) = self.shared.responses.lock() {
            responses.insert(watch_id, ack_tx);
        }
        let guard = Pending {
            shared: Arc::clone(&self.shared),
            id: watch_id,
            rx: ack_rx,
        };
        if let Err(error) = self
            .shared
            .send_raw(WATCH, watch_id, &request.encode())
            .map_err(|error| {
                if let Ok(mut watches) = self.shared.watches.lock() {
                    watches.remove(&watch_id);
                }
                connection_error(error)
            })
        {
            drop(guard);
            return Err(error);
        }
        match guard.wait(REQUEST_TIMEOUT) {
            Ok(frame) if frame.kind == OK => {
                drop(guard);
                Ok(WatchHandle { watch_id, events })
            }
            Ok(frame) => {
                if let Ok(mut watches) = self.shared.watches.lock() {
                    watches.remove(&watch_id);
                }
                drop(guard);
                Err(connection_error(format!(
                    "unexpected reply {} to a watch",
                    frame.kind
                )))
            }
            Err(error) => {
                if let Ok(mut watches) = self.shared.watches.lock() {
                    watches.remove(&watch_id);
                }
                drop(guard);
                Err(error)
            }
        }
    }

    /// Stop a watch started by [`watch`](Self::watch).
    pub fn unwatch(&self, watch_id: u32) -> Result<(), ErrorInfo> {
        if let Ok(mut watches) = self.shared.watches.lock() {
            watches.remove(&watch_id);
        }
        let mut payload = protocol::Encoder::new();
        payload.u32(watch_id);
        let frame = self.request(UNWATCH, &payload.finish())?;
        if frame.kind != OK {
            return Err(connection_error(
                "bad unwatch reply from the agent".to_owned(),
            ));
        }
        Ok(())
    }

    /// Health check: send `PING` and wait for its `PONG`.
    pub fn ping(&self, token: &[u8]) -> Result<Vec<u8>, ErrorInfo> {
        self.require_cap(protocol::caps::PTY, "health checks")?;
        let frame = self.request(PING, token)?;
        if frame.kind != PONG || frame.payload != token {
            return Err(connection_error("bad PONG from the agent".to_owned()));
        }
        Ok(frame.payload)
    }
}

#[cfg(test)]
pub(crate) fn test_transport(stream: UnixStream) -> Transport {
    let reader = stream.try_clone().expect("client reader clone");
    let writer = stream.try_clone().expect("client writer clone");
    let shutdown = stream.try_clone().expect("client shutdown clone");
    Transport {
        reader: Box::new(reader),
        writer: Box::new(writer),
        child: None,
        shutdown: Some(Box::new(move || {
            let _ = shutdown.shutdown(Shutdown::Both);
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{HELLO, encode_data};
    use std::os::unix::net::UnixStream;
    use std::time::Instant;

    #[test]
    fn a_pending_request_fails_when_the_connection_drops() {
        let (server, client) = UnixStream::pair().expect("socket pair");
        let server_thread = thread::spawn(move || {
            let mut reader = std::io::BufReader::new(server.try_clone().expect("clone"));
            let mut writer = server;
            // Send HELLO then answer nothing and close.
            let hello = Hello {
                major: protocol::PROTOCOL_MAJOR,
                minor: protocol::PROTOCOL_MINOR,
                capabilities: protocol::caps::ALL,
                platform: "test".into(),
                uid: 0,
                pid: 0,
                binary_hash: String::new(),
            };
            protocol::write_frame(&mut writer, HELLO, 0, &hello.encode()).expect("hello");
            let _ = protocol::read_frame(&mut reader);
        });
        let agent = AgentClient::from_transport(test_transport(client), None).expect("client");
        let rpc = agent.rpc();
        let error = rpc
            .ping(b"token")
            .expect_err("the drop must fail the request");
        assert!(
            error.message.contains("closed") || error.message.contains("did not answer"),
            "{error}"
        );
        drop(rpc);
        drop(agent);
        let _ = server_thread.join();
    }

    #[test]
    fn hello_major_mismatch_is_refused() {
        let (server, client) = UnixStream::pair().expect("socket pair");
        let server_thread = thread::spawn(move || {
            let mut writer = server;
            let hello = Hello {
                major: protocol::PROTOCOL_MAJOR + 1,
                minor: 0,
                capabilities: protocol::caps::ALL,
                platform: "test".into(),
                uid: 0,
                pid: 0,
                binary_hash: String::new(),
            };
            let _ = protocol::write_frame(&mut writer, HELLO, 0, &hello.encode());
        });
        let error = AgentClient::from_transport(test_transport(client), None)
            .err()
            .expect("major mismatch must fail");
        assert!(error.contains("protocol major"), "{error}");
        let _ = server_thread.join();
    }

    #[test]
    fn a_missing_capability_refuses_optional_requests() {
        let (server, client) = UnixStream::pair().expect("socket pair");
        let server_thread = thread::spawn(move || {
            let mut writer = server;
            let hello = Hello {
                major: protocol::PROTOCOL_MAJOR,
                minor: protocol::PROTOCOL_MINOR,
                capabilities: protocol::caps::PTY,
                platform: "test".into(),
                uid: 0,
                pid: 0,
                binary_hash: String::new(),
            };
            let _ = protocol::write_frame(&mut writer, HELLO, 0, &hello.encode());
            thread::sleep(Duration::from_millis(200));
        });
        let agent = AgentClient::from_transport(test_transport(client), None).expect("client");
        let rpc = agent.rpc();
        let error = rpc
            .search("/", "x", 10)
            .expect_err("search needs its capability");
        assert!(error.message.contains("does not support"), "{error}");
        let error = rpc
            .git_info("/", false)
            .expect_err("git needs its capability");
        assert!(error.message.contains("does not support"), "{error}");
        drop(rpc);
        drop(agent);
        let _ = server_thread.join();
    }

    #[test]
    fn open_pane_relays_input_and_resize_frames() {
        let (server, client) = UnixStream::pair().expect("socket pair");
        let (frame_tx, frame_rx) = unbounded::<protocol::Frame>();
        let server_thread = thread::spawn(move || {
            let mut reader = std::io::BufReader::new(server.try_clone().expect("clone"));
            let mut writer = server;
            let hello = Hello {
                major: protocol::PROTOCOL_MAJOR,
                minor: protocol::PROTOCOL_MINOR,
                capabilities: protocol::caps::ALL,
                platform: "test".into(),
                uid: 0,
                pid: 0,
                binary_hash: String::new(),
            };
            protocol::write_frame(&mut writer, HELLO, 0, &hello.encode()).expect("hello");
            while let Ok(Some(frame)) = protocol::read_frame(&mut reader) {
                match frame.kind {
                    OPEN => {
                        let _ = frame_tx.send(frame.clone());
                        protocol::write_frame(&mut writer, OPENED, frame.id, &7u64.to_be_bytes())
                            .expect("opened");
                    }
                    _ => {
                        let _ = frame_tx.send(frame);
                    }
                }
            }
        });
        let agent = AgentClient::from_transport(test_transport(client), None).expect("client");
        let channels = agent.open_pane(vt::Size::new(80, 24, 0, 0));
        let opened = frame_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("open frame");
        assert_eq!(opened.kind, OPEN);
        let request = OpenRequest::decode(&opened.payload).expect("open request");
        assert_eq!((request.cols, request.rows), (80, 24));
        channels.to_peer.send(b"ls\r".to_vec()).expect("input");
        let input = frame_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("input frame");
        assert_eq!(input.kind, INPUT);
        assert_eq!(input.id, opened.id);
        assert_eq!(input.payload, b"ls\r");
        channels
            .resize
            .send(vt::Size::new(120, 40, 0, 0))
            .expect("resize");
        let resize = frame_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("resize frame");
        assert_eq!(resize.kind, RESIZE);
        assert_eq!(
            (
                u16::from_be_bytes([resize.payload[0], resize.payload[1]]),
                u16::from_be_bytes([resize.payload[2], resize.payload[3]])
            ),
            (40, 120)
        );
        let _ = channels.close.send(());
        let close = frame_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("close frame");
        assert_eq!(close.kind, CLOSE);
        drop(agent);
        let _ = server_thread.join();
    }

    #[test]
    fn an_autonomous_reconnect_reattaches_panes_and_replays_data() {
        // A fake daemon: accepts a first connection, runs one PTY session, drops the
        // connection, then accepts the reconnected transport and verifies ATTACH.
        let dir = tempfile::tempdir().expect("tempdir");
        let socket_path = dir.path().join("fake.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket_path).expect("bind");
        let listener_thread = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("first connection");
            let hello = Hello {
                major: protocol::PROTOCOL_MAJOR,
                minor: protocol::PROTOCOL_MINOR,
                capabilities: protocol::caps::ALL,
                platform: "test".into(),
                uid: 0,
                pid: 0,
                binary_hash: String::new(),
            };
            let mut writer = stream.try_clone().expect("clone");
            let mut reader = std::io::BufReader::new(stream);
            protocol::write_frame(&mut writer, HELLO, 0, &hello.encode()).expect("hello");
            let open = loop {
                if let Ok(Some(frame)) = protocol::read_frame(&mut reader)
                    && frame.kind == OPEN
                {
                    break frame;
                }
            };
            protocol::write_frame(&mut writer, OPENED, open.id, &42u64.to_be_bytes())
                .expect("opened");
            protocol::write_frame(&mut writer, DATA, open.id, &encode_data(0, b"before"))
                .expect("data");
            // Wait for a PING so the client has processed the data, then drop.
            let ping = loop {
                if let Ok(Some(frame)) = protocol::read_frame(&mut reader)
                    && frame.kind == PING
                {
                    break frame;
                }
            };
            protocol::write_frame(&mut writer, PONG, ping.id, &ping.payload).expect("pong");
            drop(reader);
            drop(writer);
            // Second connection: expect ATTACH with stable 42 and last_seq 6.
            let (stream, _) = listener.accept().expect("second connection");
            let mut writer = stream.try_clone().expect("clone");
            let mut reader = std::io::BufReader::new(stream);
            protocol::write_frame(&mut writer, HELLO, 0, &hello.encode()).expect("hello");
            let attach = loop {
                if let Ok(Some(frame)) = protocol::read_frame(&mut reader)
                    && frame.kind == ATTACH
                {
                    break frame;
                }
            };
            let request = AttachRequest::decode(&attach.payload).expect("attach");
            assert_eq!(request.sessions.len(), 1);
            assert_eq!(request.sessions[0].stable_id, 42);
            assert_eq!(request.sessions[0].last_seq, 6);
            let local_id = request.sessions[0].local_id;
            let attached = Attached {
                stable_id: 42,
                status: AttachStatus::Replayed,
                next_seq: 6,
            };
            protocol::write_frame(&mut writer, ATTACHED, local_id, &attached.encode())
                .expect("attached");
            protocol::write_frame(&mut writer, DATA, local_id, &encode_data(6, b"after"))
                .expect("replay");
            thread::sleep(Duration::from_millis(200));
        });

        let socket = socket_path.clone();
        let open = move || connect_socket_transport(&socket);
        let first = open().expect("first transport");
        let factory: ReconnectFn = Arc::new(open);
        let agent = AgentClient::from_transport(first, Some(factory)).expect("client");
        let channels = agent.open_pane(vt::Size::new(80, 24, 0, 0));
        // Let the server send "before", then provoke the drop with a ping.
        let rpc = agent.rpc();
        assert_eq!(rpc.ping(b"probe").expect("ping"), b"probe");
        let mut received = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            while let Ok(bytes) = channels.from_peer.try_recv() {
                received.extend_from_slice(&bytes);
            }
            if received.windows(5).any(|window| window == b"after") {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            String::from_utf8_lossy(&received),
            "beforeafter",
            "replay after reconnect must continue the output stream"
        );
        drop(channels);
        drop(agent);
        let _ = listener_thread.join();
    }
}
