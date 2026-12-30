//! TCP listeners and the threads that move bytes for each accepted connection.
//!
//! [`ListenerService`] owns any number of listening sockets. Each listener has one accept
//! thread; each accepted connection gets a reader and a writer thread. Inbound bytes are
//! normalized for the listener's [`WireMode`](crate::WireMode) and handed to the consumer
//! on [`ConnectionHandle::from_peer`]; outbound bytes arrive on
//! [`ConnectionHandle::to_peer`] and are written to the socket unchanged.
//!
//! Threads never panic on a dead peer: disconnect, reset, timeout, a full channel, and a
//! closed receiver all end the connection cleanly with a [`NetEvent::Closed`] or an error
//! event. Blocking reads and writes use short timeouts so a close request is observed
//! promptly without an async runtime.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use crossbeam_channel::{Sender, TrySendError, bounded};
use tracing::debug;

use crate::{
    ConnectionHandle, ConnectionId, ListenerConfig, ListenerId, ListenerInfo, ListenerState,
    NetError, NetEvent, WireMode,
};

mod accept;
mod connection;

#[cfg(test)]
mod tests;

use self::{accept::accept_loop, connection::ConnectionControl};

/// Bytes buffered between the reader thread and the consumer.
const FROM_PEER_CAPACITY: usize = 256;
/// Messages buffered between the consumer and the writer thread.
const TO_PEER_CAPACITY: usize = 256;
/// Size of one socket read.
const READ_BUFFER: usize = 16 * 1024;
/// How often a blocking accept is reconsidered in the absence of a request.
const ACCEPT_POLL: Duration = Duration::from_millis(10);
/// Read/write/select timeout, bounding how long a thread takes to notice a close.
const IO_POLL: Duration = Duration::from_millis(50);

/// Start, stop, and inspect TCP listeners.
pub struct ListenerService {
    inner: Arc<Inner>,
}

struct Inner {
    events: Sender<NetEvent>,
    state: Mutex<ServiceState>,
    next_listener: AtomicU64,
    next_connection: AtomicU64,
}

struct ServiceState {
    listeners: BTreeMap<ListenerId, ListenerEntry>,
    connections: BTreeMap<ConnectionId, ConnectionEntry>,
}

struct ListenerEntry {
    bind: SocketAddr,
    wire: WireMode,
    state: ListenerState,
    stop: Sender<()>,
    join: Option<JoinHandle<()>>,
    connections: BTreeSet<ConnectionId>,
}

struct ConnectionEntry {
    handle: ConnectionHandle,
    control: Arc<ConnectionControl>,
    socket: TcpStream,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, ServiceState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn emit(&self, event: NetEvent) {
        match self.events.try_send(event) {
            Ok(()) => {}
            Err(TrySendError::Full(event)) => {
                debug!(?event, "dropping net event: the consumer is not keeping up");
            }
            Err(TrySendError::Disconnected(event)) => {
                debug!(?event, "dropping net event: the receiver is gone");
            }
        }
    }

    fn mark_listener_stopped(&self, id: ListenerId) {
        {
            let mut state = self.lock();
            if let Some(entry) = state.listeners.get_mut(&id) {
                entry.state = ListenerState::Stopped;
            }
        }
        self.emit(NetEvent::ListenerStopped { id });
    }

    fn register_connection(
        &self,
        listener: ListenerId,
        max_connections: usize,
        handle: ConnectionHandle,
        control: Arc<ConnectionControl>,
        socket: TcpStream,
    ) -> Result<(), NetError> {
        let mut state = self.lock();
        let entry = state
            .listeners
            .get_mut(&listener)
            .ok_or(NetError::NotFound)?;
        if entry.state != ListenerState::Listening {
            return Err(NetError::Closed);
        }
        if entry.connections.len() >= max_connections {
            return Err(NetError::Limit);
        }

        entry.connections.insert(handle.id);
        state.connections.insert(
            handle.id,
            ConnectionEntry {
                handle,
                control,
                socket,
            },
        );
        Ok(())
    }

    fn remove_connection(&self, id: ConnectionId) {
        let mut state = self.lock();
        if let Some(entry) = state.connections.remove(&id)
            && let Some(listener) = state.listeners.get_mut(&entry.handle.listener)
        {
            let _ = listener.connections.remove(&id);
        }
    }
}

impl ListenerService {
    /// Create a service that reports lifecycle and errors on `events`.
    pub fn new(events: Sender<NetEvent>) -> Self {
        Self {
            inner: Arc::new(Inner {
                events,
                state: Mutex::new(ServiceState {
                    listeners: BTreeMap::new(),
                    connections: BTreeMap::new(),
                }),
                next_listener: AtomicU64::new(1),
                next_connection: AtomicU64::new(1),
            }),
        }
    }

    /// Bind and accept for `config`.
    ///
    /// The returned id is usable with [`stop`](Self::stop) and appears in
    /// [`list`](Self::list). The bind address in [`NetEvent::ListenerStarted`] is the
    /// actual local address, so port `0` reports the assigned port.
    pub fn start(&self, config: ListenerConfig) -> Result<ListenerId, NetError> {
        if config.max_connections == 0 {
            return Err(NetError::Invalid(
                "max_connections must be at least 1".to_string(),
            ));
        }
        if config.idle_timeout.is_some_and(|timeout| timeout.is_zero()) {
            return Err(NetError::Invalid(
                "idle_timeout must be non-zero or omitted".to_string(),
            ));
        }

        let listener = TcpListener::bind(config.bind)?;
        listener.set_nonblocking(true)?;
        let bind = listener.local_addr()?;
        let id = self.inner.next_listener.fetch_add(1, Ordering::SeqCst);

        let (stop_tx, stop_rx) = bounded(1);
        {
            let mut state = self.inner.lock();
            state.listeners.insert(
                id,
                ListenerEntry {
                    bind,
                    wire: config.wire,
                    state: ListenerState::Listening,
                    stop: stop_tx,
                    join: None,
                    connections: BTreeSet::new(),
                },
            );
        }

        let inner = Arc::clone(&self.inner);
        let accept_config = config.clone();
        let spawned = thread::Builder::new()
            .name(format!("net-accept-{id}"))
            .spawn(move || accept_loop(inner, id, accept_config, listener, stop_rx));

        let join = match spawned {
            Ok(join) => join,
            Err(err) => {
                let _ = self.inner.lock().listeners.remove(&id);
                return Err(NetError::Io(err));
            }
        };

        if let Some(entry) = self.inner.lock().listeners.get_mut(&id) {
            entry.join = Some(join);
        }

        self.inner.emit(NetEvent::ListenerStarted {
            id,
            bind,
            wire: config.wire,
        });
        Ok(id)
    }

    /// Stop accepting new connections for a listener.
    ///
    /// Accepted connections stay open; close them with [`close`](Self::close). Stopping
    /// an already stopped listener is harmless.
    pub fn stop(&self, id: ListenerId) {
        let join = {
            let mut state = self.inner.lock();
            match state.listeners.get_mut(&id) {
                Some(entry) => {
                    if entry.state == ListenerState::Listening {
                        let _ = entry.stop.try_send(());
                    }
                    entry.join.take()
                }
                None => None,
            }
        };

        if let Some(join) = join {
            let _ = join.join();
        }
    }

    /// Stop a listener and close every connection it accepted.
    ///
    /// Use this when the owner of the listener goes away: [`stop`](Self::stop) leaves accepted
    /// connections open.
    pub fn stop_and_close(&self, id: ListenerId) {
        let connections: Vec<ConnectionId> = {
            let state = self.inner.lock();
            state
                .listeners
                .get(&id)
                .map(|entry| entry.connections.iter().copied().collect())
                .unwrap_or_default()
        };
        for connection in connections {
            self.close(connection);
        }
        self.stop(id);
    }

    /// Snapshot every listener and its live connection count.
    pub fn list(&self) -> Vec<ListenerInfo> {
        self.inner
            .lock()
            .listeners
            .iter()
            .map(|(id, entry)| ListenerInfo {
                id: *id,
                bind: entry.bind,
                wire: entry.wire,
                connections: entry.connections.len(),
                state: entry.state,
            })
            .collect()
    }

    /// The consumer side of one accepted connection.
    pub fn connection(&self, id: ConnectionId) -> Option<ConnectionHandle> {
        self.inner
            .lock()
            .connections
            .get(&id)
            .map(|entry| entry.handle.clone())
    }

    /// Close one connection and let its threads report [`NetEvent::Closed`].
    pub fn close(&self, id: ConnectionId) {
        let target = {
            let state = self.inner.lock();
            state
                .connections
                .get(&id)
                .map(|entry| (entry.control.clone(), entry.socket.try_clone().ok()))
        };

        if let Some((control, socket)) = target {
            control.request_close("closed by user");
            if let Some(socket) = socket {
                let _ = socket.shutdown(Shutdown::Both);
            }
        }
    }
}

impl Drop for ListenerService {
    fn drop(&mut self) {
        let (stops, joins, connections) = {
            let mut state = self.inner.lock();
            let stops: Vec<Sender<()>> = state
                .listeners
                .values()
                .map(|entry| entry.stop.clone())
                .collect();
            let joins: Vec<JoinHandle<()>> = state
                .listeners
                .values_mut()
                .filter_map(|entry| entry.join.take())
                .collect();
            let connections: Vec<(Arc<ConnectionControl>, Option<TcpStream>)> = state
                .connections
                .values()
                .map(|entry| (entry.control.clone(), entry.socket.try_clone().ok()))
                .collect();
            (stops, joins, connections)
        };

        for stop in stops {
            let _ = stop.try_send(());
        }
        for (control, socket) in connections {
            control.request_close("service stopped");
            if let Some(socket) = socket {
                let _ = socket.shutdown(Shutdown::Both);
            }
        }
        for join in joins {
            let _ = join.join();
        }
    }
}
