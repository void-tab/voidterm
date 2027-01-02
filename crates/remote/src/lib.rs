//! Remote SSH agent: framed protocol v2, persistent daemon, stdio proxy and client.

pub mod client;
pub mod daemon;
pub mod deploy;
pub mod paths;
pub mod protocol;
pub mod proxy;

pub use client::{AgentChannels, AgentClient, AgentRpc, ReconnectFn, RemoteDirEntry, WatchHandle};
pub use daemon::{Daemon, DaemonConfig, DaemonHandle};
pub use deploy::{AgentBinary, LocalPlatform, RemoteTarget, Transport};

/// Start (or attach to) the remote agent daemon over SSH and a host control socket.
///
/// `extra_args` are validated SSH options (user, port, identity, proxy, extra options)
/// inserted before the control-socket argument.
pub fn start(
    program: &str,
    host: &str,
    socket: &std::path::Path,
    extra_args: &[String],
) -> Result<AgentClient, String> {
    AgentClient::start(program, host, socket, extra_args)
}
