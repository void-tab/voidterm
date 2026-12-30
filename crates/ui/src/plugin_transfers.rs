//! File transfers for plugins.
//!
//! A transfer runs in a session of its own: the service opens a dedicated PTY for the
//! session's shell (or its SSH client) and drives the transfer protocol over it, so the
//! user's own terminal is never used as a transport.

use std::{collections::HashMap, io, path::PathBuf, process::Command, sync::Mutex, time::Duration};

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
    /// Transfer id -> owning plugin, so list/cancel and plugin stop are per-plugin.
    owners: Mutex<HashMap<u64, plugin::PluginId>>,
}

impl PluginTransfers {
    /// A transfer service that publishes its progress into `events`.
    pub fn new(events: Sender<net::transfer::TransferEvent>) -> Self {
        Self {
            service: TransferService::new(events),
            owners: Mutex::new(HashMap::new()),
        }
    }

    fn owners(&self) -> std::sync::MutexGuard<'_, HashMap<u64, plugin::PluginId>> {
        self.owners
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Upload a local file into a session.
    pub fn upload(
        &self,
        plugin: &plugin::PluginId,
        session: TransferSession,
        local: PathBuf,
        remote: String,
        verify: bool,
        chunk: Option<usize>,
    ) -> Result<u64, String> {
        let config = config(verify, chunk)?;
        let io = PtyIo::spawn(session)?;
        let id = self
            .service
            .upload(local, &remote, io, config)
            .map_err(|error| error.to_string())?;
        self.owners().insert(id, plugin.clone());
        Ok(id)
    }

    /// Download a file from a session.
    pub fn download(
        &self,
        plugin: &plugin::PluginId,
        session: TransferSession,
        remote: String,
        local: PathBuf,
        verify: bool,
    ) -> Result<u64, String> {
        let config = config(verify, None)?;
        let io = PtyIo::spawn(session)?;
        let id = self
            .service
            .download(&remote, local, io, config)
            .map_err(|error| error.to_string())?;
        self.owners().insert(id, plugin.clone());
        Ok(id)
    }

    /// Cancel one transfer owned by `plugin`.
    pub fn cancel(&self, plugin: &plugin::PluginId, id: u64) -> Result<(), String> {
        let owners = self.owners();
        match owners.get(&id) {
            Some(owner) if owner == plugin => {
                drop(owners);
                self.service.cancel(id);
                Ok(())
            }
            Some(_) => Err("the transfer belongs to another plugin".to_owned()),
            None => Err("unknown transfer".to_owned()),
        }
    }

    /// The transfers owned by `plugin`, active and recent.
    pub fn list(&self, plugin: &plugin::PluginId) -> Vec<TransferInfo> {
        let owners = self.owners();
        self.service
            .list()
            .into_iter()
            .filter(|transfer| owners.get(&transfer.id) == Some(plugin))
            .collect()
    }

    /// Cancel and release every transfer owned by a stopped plugin.
    pub fn plugin_stopped(&self, plugin: &plugin::PluginId) {
        let mut owners = self.owners();
        let ids: Vec<u64> = owners
            .iter()
            .filter(|(_, owner)| *owner == plugin)
            .map(|(id, _)| *id)
            .collect();
        for id in &ids {
            owners.remove(id);
        }
        drop(owners);
        for id in ids {
            self.service.cancel(id);
        }
    }
}

/// The transfer configuration for one transfer.
fn config(verify: bool, chunk: Option<usize>) -> Result<TransferConfig, String> {
    let chunk = match chunk {
        Some(0) => return Err("chunk size must be greater than zero".to_owned()),
        Some(size) if size > net::transfer::MAX_CHUNK => {
            return Err(format!(
                "chunk size must be at most {} bytes",
                net::transfer::MAX_CHUNK
            ));
        }
        Some(size) => size,
        None => net::transfer::DEFAULT_CHUNK,
    };
    Ok(TransferConfig {
        chunk,
        nonce: ulid::Ulid::generate().to_string(),
        verify,
        max_bytes: 0,
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfers_are_scoped_to_their_owning_plugin() {
        let (tx, _rx) = crossbeam_channel::bounded(4);
        let transfers = PluginTransfers::new(tx);
        let alpha = plugin::PluginId::new("dev.test.alpha").expect("plugin id");
        let beta = plugin::PluginId::new("dev.test.beta").expect("plugin id");
        transfers.owners().insert(7, alpha.clone());
        assert!(transfers.list(&beta).is_empty());
        assert!(transfers.cancel(&beta, 7).is_err());
        assert!(transfers.cancel(&alpha, 7).is_ok());

        transfers.owners().insert(8, alpha.clone());
        transfers.plugin_stopped(&beta);
        assert!(transfers.owners().contains_key(&8));
        transfers.plugin_stopped(&alpha);
        assert!(!transfers.owners().contains_key(&8));
    }

    #[test]
    fn chunk_configuration_is_bounded() {
        assert!(config(true, Some(0)).is_err());
        assert!(config(true, Some(net::transfer::MAX_CHUNK + 1)).is_err());
        assert!(config(true, Some(usize::MAX)).is_err());
        assert_eq!(
            config(true, None).expect("default").chunk,
            net::transfer::DEFAULT_CHUNK
        );
        assert_eq!(config(true, Some(4096)).expect("valid").chunk, 4096);
    }
}
