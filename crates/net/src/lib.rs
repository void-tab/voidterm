//! Core network mechanisms shared by the app and plugins.
//!
//! This crate owns the byte path: TCP listeners, wire-mode normalization, the cooked line
//! editor, chunked transfers, the scoped HTTP file server, and manifest-bound tool downloads.
//! It never renders and never touches a terminal handle; the UI feeds normalized bytes into
//! `vt` and consumes the channels in [`ConnectionHandle`].

#![deny(unsafe_code)]

pub mod http;
pub mod line_editor;
pub mod listener;
pub mod tools;
pub mod transfer;
pub mod wire;

use std::{net::SocketAddr, time::Duration};

use crossbeam_channel::{Receiver, Sender};
use serde::{Deserialize, Serialize};

pub type ListenerId = u64;
pub type ConnectionId = u64;

/// How a connection's bytes are interpreted. The policy is the plugin's; the mechanisms are
/// here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireMode {
    /// The payload allocated a PTY on the target: pass bytes through, no local echo.
    RemotePty,
    /// A plain socket shell: normalize LF to CRLF, use the local line editor.
    Cooked,
    /// Byte-transparent.
    Raw,
    /// Inside a transfer; bypass normalization and line editing.
    Binary,
}

/// A listener's policy. The socket is owned by [`listener::ListenerService`].
#[derive(Clone, Debug)]
pub struct ListenerConfig {
    pub bind: SocketAddr,
    pub wire: WireMode,
    pub max_connections: usize,
    pub one_shot: bool,
    pub idle_timeout: Option<Duration>,
}

impl ListenerConfig {
    pub fn new(bind: SocketAddr) -> Self {
        Self {
            bind,
            wire: WireMode::Cooked,
            max_connections: 4,
            one_shot: false,
            idle_timeout: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListenerState {
    Listening,
    Stopped,
}

/// A listener's live summary.
#[derive(Clone, Debug)]
pub struct ListenerInfo {
    pub id: ListenerId,
    pub bind: SocketAddr,
    pub wire: WireMode,
    pub connections: usize,
    pub state: ListenerState,
}

/// One accepted connection's live summary.
#[derive(Clone, Debug)]
pub struct ConnectionInfo {
    pub id: ConnectionId,
    pub listener: ListenerId,
    pub peer: SocketAddr,
    pub wire: WireMode,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

/// The channels a consumer uses to drive one accepted connection.
///
/// The listener normalizes inbound bytes according to `wire` and sends them on `from_peer`.
/// The consumer writes outbound bytes to `to_peer`; the writer thread frames them unchanged.
#[derive(Clone)]
pub struct ConnectionHandle {
    pub id: ConnectionId,
    pub listener: ListenerId,
    pub peer: SocketAddr,
    pub wire: WireMode,
    pub to_peer: Sender<Vec<u8>>,
    pub from_peer: Receiver<Vec<u8>>,
    /// Ask the listener to close this connection.
    pub close: Sender<()>,
}

/// Lifecycle and traffic events. High-volume data stays on the connection channels.
#[derive(Clone, Debug)]
pub enum NetEvent {
    ListenerStarted {
        id: ListenerId,
        bind: SocketAddr,
        wire: WireMode,
    },
    ListenerStopped {
        id: ListenerId,
    },
    Accepted {
        listener: ListenerId,
        connection: ConnectionId,
        peer: SocketAddr,
        wire: WireMode,
    },
    Closed {
        connection: ConnectionId,
        reason: String,
    },
    Error {
        listener: Option<ListenerId>,
        message: String,
    },
}

/// Errors shared by the network services.
#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("not found")]
    NotFound,
    #[error("listener is closed")]
    Closed,
    #[error("connection limit reached")]
    Limit,
    #[error("invalid configuration: {0}")]
    Invalid(String),
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("transfer failed: {0}")]
    Transfer(String),
}
