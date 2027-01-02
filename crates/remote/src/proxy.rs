//! The short-lived stdio proxy: attaches the local app's SSH channel to the host's
//! persistent agent daemon, starting the daemon detached when it is missing.

use std::{
    fs::{self, OpenOptions},
    io::{self, Read as _, Write as _},
    net::Shutdown,
    os::unix::{fs::OpenOptionsExt as _, net::UnixStream, process::CommandExt as _},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::paths;

/// How long the proxy waits for a freshly spawned daemon to accept its socket.
const SPAWN_WAIT: Duration = Duration::from_secs(5);
/// How often the proxy retries the socket while the daemon starts.
const SPAWN_POLL: Duration = Duration::from_millis(50);

/// Attach to the daemon at `socket`, starting `daemon_exe agent daemon` when it is not
/// running.
///
/// A socket file that refuses connections is stale and removed before spawning. `HOME`,
/// `XDG_RUNTIME_DIR` and `XDG_STATE_HOME` are inherited from the proxy's environment.
pub fn connect_or_spawn(socket: &Path, daemon_exe: &Path) -> io::Result<UnixStream> {
    if let Ok(stream) = UnixStream::connect(socket) {
        return Ok(stream);
    }
    if let Some(parent) = socket.parent() {
        paths::ensure_private_dir(parent)?;
    }
    // A leftover socket file that refused the connection is stale.
    match fs::remove_file(socket) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    spawn_daemon(socket, daemon_exe)?;
    let deadline = Instant::now() + SPAWN_WAIT;
    loop {
        match UnixStream::connect(socket) {
            Ok(stream) => return Ok(stream),
            Err(error) if Instant::now() >= deadline => {
                return Err(io::Error::new(
                    error.kind(),
                    format!(
                        "the remote agent daemon did not start at {}: {error}",
                        socket.display()
                    ),
                ));
            }
            Err(_) => thread::sleep(SPAWN_POLL),
        }
    }
}

/// Spawn `daemon_exe agent daemon --socket <socket>` detached in its own session with
/// stdin on /dev/null and stdout/stderr appended to the daemon log (mode 0600).
fn spawn_daemon(socket: &Path, daemon_exe: &Path) -> io::Result<()> {
    let log_path = paths::log_path();
    if let Some(parent) = log_path.parent() {
        paths::ensure_private_dir(parent)?;
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true).mode(0o600);
    let log = options.open(&log_path)?;
    paths::tighten_file(&log_path)?;
    let log_err = log.try_clone()?;
    let mut command = Command::new(daemon_exe);
    command
        .arg("agent")
        .arg("daemon")
        .arg("--socket")
        .arg(socket)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));
    detach_session(&mut command);
    let mut child = command.spawn()?;
    // The daemon outlives the proxy; the proxy's parent reaps nothing, and the child is
    // reparented when the proxy exits. Reap immediately only if it already failed.
    if let Ok(Some(status)) = child.try_wait() {
        return Err(io::Error::other(format!(
            "the remote agent daemon exited during startup ({status})"
        )));
    }
    Ok(())
}

/// Put the daemon in its own session so it survives the SSH channel and has no
/// controlling terminal.
#[allow(unsafe_code)] // `pre_exec` runs between fork and exec; `setsid` is async-signal-safe
fn detach_session(command: &mut Command) {
    // SAFETY: `setsid(2)` is async-signal-safe and touches no Rust state; it is the one
    // call allowed between `fork` and `exec`.
    unsafe {
        command.pre_exec(|| {
            rustix::process::setsid()
                .map(|_| ())
                .map_err(io::Error::from)
        });
    }
}

/// Bridge stdin/stdout of this process to the daemon connection until either side ends.
///
/// Local EOF shuts down the write half so the daemon sees the client leave; the daemon
/// closing the connection ends the copy back to stdout.
pub fn bridge(stream: UnixStream) -> io::Result<()> {
    let mut reader = stream.try_clone()?;
    let mut writer = stream;
    let stdin_thread = thread::Builder::new()
        .name("agent-proxy-in".to_owned())
        .spawn(move || {
            let mut stdin = io::stdin().lock();
            let copy = io::copy(&mut stdin, &mut writer);
            let _ = writer.shutdown(Shutdown::Write);
            copy
        })?;
    // Frames are binary and carry no newline: flush every chunk so the local app sees
    // HELLO and replies without waiting for the connection to close.
    let mut stdout = io::stdout().lock();
    let mut buffer = [0u8; 16 * 1024];
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => break,
            Err(error) => return Err(error),
        };
        if let Err(error) = stdout
            .write_all(&buffer[..read])
            .and_then(|()| stdout.flush())
        {
            if error.kind() == io::ErrorKind::BrokenPipe {
                break;
            }
            return Err(error);
        }
    }
    // The daemon closed the channel; the stdin reader ends when the process exits.
    drop(stdin_thread);
    Ok(())
}

/// The CLI entry point for `agent connect`: attach to (or start) the daemon at `socket`
/// and bridge stdio.
pub fn run_connect(socket: Option<std::path::PathBuf>) -> io::Result<()> {
    let socket = socket.unwrap_or_else(paths::socket_path);
    let daemon_exe = std::env::current_exe()?;
    let stream = connect_or_spawn(&socket, &daemon_exe)?;
    bridge(stream)
}
