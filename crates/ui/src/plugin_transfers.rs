//! File transfers for plugins.
//!
//! A transfer runs in a session of its own: the service opens a dedicated PTY for the
//! session's shell (or its SSH client) and drives the transfer protocol over it, so the
//! user's own terminal is never used as a transport.

use std::{io, path::PathBuf, process::Command, time::Duration};

use crossbeam_channel::{Receiver, Sender};
use net::{
    NetError,
    transfer::{TransferConfig, TransferInfo, TransferService},
};
use term::pty::{Pty, PtyEvent};
use vt::Size;

/// The grid a transfer session pretends to have.
const SESSION_SIZE: Size = Size::new(80, 24, 8, 16);

/// The session a transfer runs in.
pub struct TransferSession {
    /// The command that opens the session.
    command: Command,
    /// The directory the command runs in, for a local session.
    cwd: Option<PathBuf>,
}

impl TransferSession {
    /// A local shell in `cwd`.
    pub fn local(shell: &str, cwd: Option<PathBuf>) -> Self {
        let mut command = Command::new(shell);
        if let Some(cwd) = cwd.as_ref() {
            command.current_dir(cwd);
        }
        Self { command, cwd }
    }

    /// An SSH client for a host.
    pub fn remote(command: Command) -> Self {
        Self { command, cwd: None }
    }

    /// The directory the session runs in.
    pub fn cwd(&self) -> Option<&PathBuf> {
        self.cwd.as_ref()
    }
}

/// The transfers plugins started.
pub struct PluginTransfers {
    service: TransferService,
}

impl PluginTransfers {
    /// A transfer service that publishes its progress into `events`.
    pub fn new(events: Sender<net::transfer::TransferEvent>) -> Self {
        Self {
            service: TransferService::new(events),
        }
    }

    /// Upload a local file into a session.
    pub fn upload(
        &self,
        session: TransferSession,
        local: PathBuf,
        remote: String,
        verify: bool,
        chunk: Option<usize>,
    ) -> Result<u64, String> {
        let io = PtyIo::spawn(session)?;
        let config = config(verify, chunk);
        self.service
            .upload(local, &remote, io, config)
            .map_err(|error| error.to_string())
    }

    /// Download a file from a session.
    pub fn download(
        &self,
        session: TransferSession,
        remote: String,
        local: PathBuf,
        verify: bool,
    ) -> Result<u64, String> {
        let io = PtyIo::spawn(session)?;
        let config = config(verify, None);
        self.service
            .download(&remote, local, io, config)
            .map_err(|error| error.to_string())
    }

    /// Cancel a transfer.
    pub fn cancel(&self, id: u64) -> bool {
        self.service.cancel(id);
        true
    }

    /// The transfers, active and recent.
    pub fn list(&self) -> Vec<TransferInfo> {
        self.service.list()
    }
}

/// The transfer configuration for one transfer.
fn config(verify: bool, chunk: Option<usize>) -> TransferConfig {
    TransferConfig {
        chunk: chunk.filter(|size| *size > 0).unwrap_or_default(),
        nonce: ulid::Ulid::generate().to_string(),
        verify,
        max_bytes: 0,
    }
}

/// The transport the transfer protocol runs over: a dedicated PTY.
struct PtyIo {
    pty: Pty,
    events: Receiver<PtyEvent>,
}

impl PtyIo {
    /// Open the session's PTY.
    fn spawn(session: TransferSession) -> Result<Self, String> {
        let mut command = session.command;
        if let Some(cwd) = session.cwd {
            command.current_dir(cwd);
        }
        let pty = Pty::spawn_command(command, SESSION_SIZE)
            .map_err(|error| format!("could not open the transfer session: {error}"))?;
        let events = pty.events();
        Ok(Self { pty, events })
    }
}

impl net::transfer::TransferIo for PtyIo {
    fn write(&mut self, bytes: &[u8]) -> Result<(), NetError> {
        self.pty
            .write(bytes)
            .map_err(|error| NetError::Io(io::Error::other(error.to_string())))
    }

    fn read(&mut self, timeout: Duration) -> Result<Vec<u8>, NetError> {
        match self.events.recv_timeout(timeout) {
            Ok(PtyEvent::Data(bytes)) => Ok(bytes),
            Ok(PtyEvent::Closed) => Ok(Vec::new()),
            Err(_) => Err(NetError::Io(io::Error::new(
                io::ErrorKind::TimedOut,
                "the transfer session did not answer",
            ))),
        }
    }
}
