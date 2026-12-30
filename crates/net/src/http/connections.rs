//! Live HTTP connection registry: admission cap, stop interrupt, and thread joins.

use std::collections::BTreeMap;
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread::JoinHandle;

/// The live connection sockets and the threads serving them.
///
/// The registry keeps a clone of every live socket so a stop can interrupt the threads
/// blocked on a read, and it caps how many connections are served at once.
pub(super) struct Connections {
    slots: Mutex<ConnectionSlots>,
    capacity: usize,
    next_id: AtomicU64,
}

struct ConnectionSlots {
    stopped: bool,
    live: BTreeMap<u64, LiveConnection>,
}

/// One live connection: the socket a stop interrupts and the thread serving it.
struct LiveConnection {
    socket: TcpStream,
    join: Option<JoinHandle<()>>,
}

impl Connections {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            slots: Mutex::new(ConnectionSlots {
                stopped: false,
                live: BTreeMap::new(),
            }),
            capacity,
            next_id: AtomicU64::new(1),
        }
    }

    fn lock(&self) -> MutexGuard<'_, ConnectionSlots> {
        self.slots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Reserve a slot for `socket` and return the connection id.
    ///
    /// Fails when the server is stopping or the connection cap is reached.
    pub(super) fn admit(&self, socket: TcpStream) -> Result<u64, Admission> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let mut slots = self.lock();
        if slots.stopped {
            return Err(Admission::Stopped);
        }
        if slots.live.len() >= self.capacity {
            return Err(Admission::Limited);
        }
        slots.live.insert(id, LiveConnection { socket, join: None });
        Ok(id)
    }

    /// Attach the thread serving a connection.
    ///
    /// The thread can finish before this runs, in which case its slot is already gone and
    /// the handle is dropped.
    pub(super) fn attach(&self, id: u64, join: JoinHandle<()>) {
        let mut slots = self.lock();
        match slots.live.get_mut(&id) {
            Some(connection) => connection.join = Some(join),
            None => drop(join),
        }
    }

    /// Forget a finished connection.
    pub(super) fn release(&self, id: u64) {
        let mut slots = self.lock();
        slots.live.remove(&id);
    }

    /// Stop the server, interrupt the live connections, and wait for their threads.
    pub(super) fn stop(&self) {
        let live: Vec<LiveConnection> = {
            let mut slots = self.lock();
            slots.stopped = true;
            std::mem::take(&mut slots.live).into_values().collect()
        };
        for connection in live {
            let _ = connection.socket.shutdown(Shutdown::Both);
            if let Some(join) = connection.join {
                let _ = join.join();
            }
        }
    }
}

/// Why a connection was refused a slot.
#[derive(Clone, Copy)]
pub(super) enum Admission {
    /// The server is stopping.
    Stopped,
    /// The connection cap is reached.
    Limited,
}

/// Frees a connection slot when the handler returns, including on a panic.
pub(super) struct ConnectionGuard<'a> {
    pub(super) connections: &'a Connections,
    pub(super) id: u64,
}

impl Drop for ConnectionGuard<'_> {
    fn drop(&mut self) {
        self.connections.release(self.id);
    }
}
