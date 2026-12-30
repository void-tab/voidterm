//! The client side of the SSH remote agent.
//!
//! One agent connection per host is a single `ssh -T` stdio child of the OpenSSH
//! `ControlMaster`; it multiplexes every terminal tab on that host, removing the
//! `MaxSessions` wall. The remote binary is the running `voidterm` executable, uploaded
//! once per host into `~/.cache/voidterm/agents/` under a content hash and executed with
//! `agent --stdio`.

use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use crossbeam_channel::{Receiver, Sender, bounded, select, unbounded};
use term::Wake;
use term::agent::{
    CLOSE, CLOSED, DATA, ERROR, FS_COPY, FS_DATA, FS_ERROR, FS_LIST, FS_LIST_RESULT, FS_MKDIR,
    FS_OK, FS_READ, FS_REMOVE, FS_RENAME, FS_WRITE, Frame, GIT_BRANCH, GIT_BRANCH_RESULT, INPUT,
    OPEN, RESIZE, encode,
};

/// How long the remote shell has to say whether the agent binary is cached.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_millis(900);

/// A multiplexed agent connection to one host.
pub(crate) struct AgentClient {
    rpc: Arc<AgentRpc>,
    child: Option<Child>,
    shutdown: Option<Box<dyn Fn() + Send + Sync>>,
}

/// The channel and wake handle for one remote pane on the agent connection.
struct PaneTarget {
    sender: Sender<Vec<u8>>,
    wake: Wake,
}

/// A cloneable, thread-safe handle for agent RPCs and pane channels.
#[derive(Clone)]
pub(crate) struct AgentRpc {
    next_id: Arc<AtomicU32>,
    panes: Arc<Mutex<HashMap<u32, PaneTarget>>>,
    responses: Arc<Mutex<HashMap<u32, Sender<Frame>>>>,
    out: Sender<Vec<u8>>,
}

/// One entry in a remote directory listing.
pub(crate) struct RemoteDirEntry {
    pub(crate) name: String,
    pub(crate) is_dir: bool,
}

/// The channels one remote pane plugs into a [`term::StreamSession`].
pub(crate) struct AgentChannels {
    pub(crate) from_peer: Receiver<Vec<u8>>,
    pub(crate) to_peer: Sender<Vec<u8>>,
    pub(crate) close: Sender<()>,
    pub(crate) resize: Sender<vt::Size>,
    pub(crate) wake: Wake,
}

/// FNV-1a, a stable content name for the uploaded agent binary.
fn content_hash(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The remote shell command: upload the executable when its content hash is missing,
/// then exec the agent on the same stdin/stdout.
fn remote_agent_command(hash: u64, len: usize) -> String {
    format!(
        "d=\"${{XDG_CACHE_HOME:-$HOME/.cache}}/voidterm/agents\"; \
         f=\"$d/voidterm-agent-{hash:016x}\"; \
         if [ ! -x \"$f\" ]; then mkdir -p \"$d\" || exit 1; echo UPLOAD >&2; \
         head -c {len} > \"$f.tmp\" && chmod +x \"$f.tmp\" && mv \"$f.tmp\" \"$f\" || exit 1; \
         else echo READY >&2; fi; \
         exec \"$f\" agent --stdio"
    )
}

/// Start one stdio agent child over `program` (`ssh`) and the host's control socket.
pub(crate) fn start(program: &str, host: &str, socket: &Path) -> Result<AgentClient, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let bytes = fs::read(&executable).map_err(|error| error.to_string())?;
    let hash = content_hash(&bytes);
    let command = remote_agent_command(hash, bytes.len());
    let mut child = Command::new(program)
        .arg("-T")
        .arg("-S")
        .arg(socket)
        .arg("-o")
        .arg("ControlMaster=no")
        .arg("-o")
        .arg("ServerAliveInterval=15")
        .arg("-o")
        .arg("ServerAliveCountMax=3")
        .arg(host)
        .arg(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "no agent stdin".to_owned())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "no agent stdout".to_owned())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "no agent stderr".to_owned())?;

    // The remote script says READY or UPLOAD on stderr once it has decided.
    let (marker_tx, marker_rx) = mpsc::channel::<Option<String>>();
    thread::Builder::new()
        .name("ssh-agent-stderr".to_owned())
        .spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if matches!(trimmed, "READY" | "UPLOAD") {
                    let _ = marker_tx.send(Some(trimmed.to_owned()));
                } else if !trimmed.is_empty() {
                    tracing::debug!(line = %trimmed, "ssh agent: stderr");
                }
            }
            let _ = marker_tx.send(None);
        })
        .map_err(|error| error.to_string())?;
    let marker = match marker_rx.recv_timeout(HANDSHAKE_TIMEOUT) {
        Ok(Some(marker)) => Some(marker),
        Ok(None) | Err(_) => None,
    };
    let Some(marker) = marker else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("the remote agent did not answer".to_owned());
    };
    if marker == "UPLOAD"
        && let Err(error) = stdin.write_all(&bytes).and_then(|()| stdin.flush())
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("could not upload the agent: {error}"));
    }
    let mut buffered = BufReader::new(stdout);
    match term::agent::read_frame(&mut buffered) {
        Ok(Some(frame)) if frame.kind == term::agent::HELLO => {}
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("the remote agent did not start".to_owned());
        }
    }
    Ok(AgentClient::from_io(buffered, stdin, Some(child), None))
}

impl AgentClient {
    /// Build the reader/writer threads over any pair of byte streams.
    fn from_io<R, W>(
        reader: R,
        mut writer: W,
        child: Option<Child>,
        shutdown: Option<Box<dyn Fn() + Send + Sync>>,
    ) -> Self
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
    {
        let (out, out_rx) = unbounded::<Vec<u8>>();
        let panes: Arc<Mutex<HashMap<u32, PaneTarget>>> = Arc::new(Mutex::new(HashMap::new()));
        let responses: Arc<Mutex<HashMap<u32, Sender<Frame>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        thread::Builder::new()
            .name("ssh-agent-writer".to_owned())
            .spawn(move || {
                while let Ok(bytes) = out_rx.recv() {
                    if writer
                        .write_all(&bytes)
                        .and_then(|()| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .expect("agent writer thread");
        let reader_panes = Arc::clone(&panes);
        let reader_responses = Arc::clone(&responses);
        thread::Builder::new()
            .name("ssh-agent-reader".to_owned())
            .spawn(move || {
                let mut reader = BufReader::new(reader);
                while let Ok(Some(frame)) = term::agent::read_frame(&mut reader) {
                    match frame.kind {
                        DATA => {
                            let target = reader_panes.lock().ok().and_then(|map| {
                                map.get(&frame.id)
                                    .map(|target| (target.sender.clone(), target.wake.clone()))
                            });
                            if let Some((sender, wake)) = target {
                                let _ = sender.send(frame.payload);
                                wake.notify();
                            }
                        }
                        CLOSED => {
                            if let Ok(mut map) = reader_panes.lock()
                                && let Some(target) = map.remove(&frame.id)
                            {
                                target.wake.notify();
                            }
                        }
                        ERROR => {
                            let target = reader_panes
                                .lock()
                                .ok()
                                .and_then(|mut map| map.remove(&frame.id));
                            if let Some(target) = target {
                                let _ = target.sender.send(frame.payload);
                                target.wake.notify();
                            }
                        }
                        FS_LIST_RESULT | FS_DATA | FS_OK | FS_ERROR | GIT_BRANCH_RESULT => {
                            let target = reader_responses
                                .lock()
                                .ok()
                                .and_then(|mut map| map.remove(&frame.id));
                            if let Some(target) = target {
                                let _ = target.send(frame);
                            }
                        }
                        _ => {}
                    }
                }
                if let Ok(mut map) = reader_panes.lock() {
                    for target in map.values() {
                        target.wake.notify();
                    }
                    map.clear();
                }
                if let Ok(mut map) = reader_responses.lock() {
                    map.clear();
                }
            })
            .expect("agent reader thread");
        Self {
            rpc: Arc::new(AgentRpc {
                next_id: Arc::new(AtomicU32::new(1)),
                panes,
                responses,
                out,
            }),
            child,
            shutdown,
        }
    }

    /// Open one multiplexed remote PTY and return the channels its session drives.
    pub(crate) fn open_pane(&self, size: vt::Size) -> AgentChannels {
        self.rpc.open_pane(size)
    }

    /// A cloneable handle for agent filesystem and git RPCs.
    pub(crate) fn rpc(&self) -> AgentRpc {
        (*self.rpc).clone()
    }

    /// A weak handle for filesystem write-through sinks.
    pub(crate) fn rpc_weak(&self) -> Weak<AgentRpc> {
        Arc::downgrade(&self.rpc)
    }
}

impl AgentRpc {
    /// Open one multiplexed remote PTY and return the channels its session drives.
    pub(crate) fn open_pane(&self, size: vt::Size) -> AgentChannels {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (from_tx, from_peer) = unbounded::<Vec<u8>>();
        let (to_peer, to_rx) = bounded::<Vec<u8>>(256);
        let (close, close_rx) = bounded::<()>(4);
        let (resize, resize_rx) = bounded::<vt::Size>(8);
        let wake = Wake::new();
        if let Ok(mut map) = self.panes.lock() {
            map.insert(
                id,
                PaneTarget {
                    sender: from_tx,
                    wake: wake.clone(),
                },
            );
        }
        let out = self.out.clone();
        let panes = Arc::clone(&self.panes);
        thread::Builder::new()
            .name(format!("ssh-agent-pane-{id}"))
            .spawn(move || {
                let mut close_sent = false;
                loop {
                    select! {
                        recv(to_rx) -> message => match message {
                            Ok(bytes) => {
                                let _ = out.send(encode(INPUT, id, &bytes));
                            }
                            Err(_) => break,
                        },
                        recv(close_rx) -> _ => {
                            let _ = out.send(encode(CLOSE, id, &[]));
                            close_sent = true;
                            break;
                        },
                        recv(resize_rx) -> message => {
                            if let Ok(size) = message {
                                let mut payload = [0u8; 4];
                                payload[..2].copy_from_slice(&size.rows.to_be_bytes());
                                payload[2..].copy_from_slice(&size.cols.to_be_bytes());
                                let _ = out.send(encode(RESIZE, id, &payload));
                            }
                        },
                    }
                }
                if !close_sent {
                    let _ = out.send(encode(CLOSE, id, &[]));
                }
                if let Ok(mut map) = panes.lock()
                    && let Some(target) = map.remove(&id)
                {
                    target.wake.notify();
                }
            })
            .expect("agent pane thread");

        let mut open = Vec::with_capacity(6);
        open.extend_from_slice(&size.rows.to_be_bytes());
        open.extend_from_slice(&size.cols.to_be_bytes());
        open.extend_from_slice(&0u16.to_be_bytes());
        let _ = self.out.send(encode(OPEN, id, &open));
        AgentChannels {
            from_peer,
            to_peer,
            close,
            resize,
            wake,
        }
    }

    fn request(&self, kind: u8, payload: &[u8]) -> Result<Frame, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = bounded::<Frame>(1);
        if let Ok(mut map) = self.responses.lock() {
            map.insert(id, sender);
        }
        if self.out.send(encode(kind, id, payload)).is_err() {
            if let Ok(mut map) = self.responses.lock() {
                map.remove(&id);
            }
            return Err("the agent connection is closed".to_owned());
        }
        match receiver.recv_timeout(Duration::from_secs(5)) {
            Ok(frame) if frame.kind == FS_ERROR => {
                Err(String::from_utf8_lossy(&frame.payload).into_owned())
            }
            Ok(frame) => Ok(frame),
            Err(_) => {
                if let Ok(mut map) = self.responses.lock() {
                    map.remove(&id);
                }
                Err("the remote agent did not answer".to_owned())
            }
        }
    }

    /// List a remote directory, returning its resolved absolute path and its entries.
    pub(crate) fn list_dir(&self, path: &str) -> Result<(String, Vec<RemoteDirEntry>), String> {
        let frame = self.request(FS_LIST, path.as_bytes())?;
        if frame.kind != FS_LIST_RESULT || frame.payload.len() < 6 {
            return Err("bad directory listing from the agent".to_owned());
        }
        let path_len = u16::from_be_bytes([frame.payload[0], frame.payload[1]]) as usize;
        if frame.payload.len() < 2 + path_len + 4 {
            return Err("bad directory listing from the agent".to_owned());
        }
        let resolved = String::from_utf8_lossy(&frame.payload[2..2 + path_len]).into_owned();
        let count = u32::from_be_bytes([
            frame.payload[2 + path_len],
            frame.payload[3 + path_len],
            frame.payload[4 + path_len],
            frame.payload[5 + path_len],
        ]) as usize;
        let mut at = 6 + path_len;
        // Every entry record is at least three bytes (flag + name length), so a count
        // that cannot fit in the remaining payload is malformed. Reject before reserving
        // memory, with a fixed upper bound as well.
        const MAX_REMOTE_ENTRIES: usize = 100_000;
        let remaining = frame.payload.len().saturating_sub(at);
        if count > MAX_REMOTE_ENTRIES || count > remaining / 3 {
            return Err("bad directory listing from the agent".to_owned());
        }
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            if at + 3 > frame.payload.len() {
                break;
            }
            let is_dir = frame.payload[at] != 0;
            let name_len =
                u16::from_be_bytes([frame.payload[at + 1], frame.payload[at + 2]]) as usize;
            at += 3;
            if at + name_len > frame.payload.len() {
                break;
            }
            let name = String::from_utf8_lossy(&frame.payload[at..at + name_len]).into_owned();
            at += name_len;
            entries.push(RemoteDirEntry { name, is_dir });
        }
        Ok((resolved, entries))
    }

    /// Read a file on the remote host.
    pub(crate) fn read_file(&self, path: &str) -> Result<Vec<u8>, String> {
        let frame = self.request(FS_READ, path.as_bytes())?;
        if frame.kind != FS_DATA {
            return Err("bad file read from the agent".to_owned());
        }
        Ok(frame.payload)
    }

    /// Write a file on the remote host atomically.
    pub(crate) fn write_file(&self, path: &str, data: &[u8]) -> Result<(), String> {
        let path = path.as_bytes();
        let path_len =
            u16::try_from(path.len()).map_err(|_| "the remote path is too long".to_owned())?;
        let mut payload = Vec::with_capacity(2 + path.len() + data.len());
        payload.extend_from_slice(&path_len.to_be_bytes());
        payload.extend_from_slice(path);
        payload.extend_from_slice(data);
        let frame = self.request(FS_WRITE, &payload)?;
        if frame.kind != FS_OK {
            return Err("bad write reply from the agent".to_owned());
        }
        Ok(())
    }

    /// Create a directory on the remote host.
    pub(crate) fn create_dir(&self, path: &str) -> Result<(), String> {
        let frame = self.request(FS_MKDIR, path.as_bytes())?;
        if frame.kind != FS_OK {
            return Err("bad mkdir reply from the agent".to_owned());
        }
        Ok(())
    }

    /// Rename or move an entry on the remote host.
    pub(crate) fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        let payload = two_paths(from, to)?;
        let frame = self.request(FS_RENAME, &payload)?;
        if frame.kind != FS_OK {
            return Err("bad rename reply from the agent".to_owned());
        }
        Ok(())
    }

    /// Copy an entry on the remote host.
    #[allow(dead_code)]
    pub(crate) fn copy(&self, from: &str, to: &str) -> Result<(), String> {
        let payload = two_paths(from, to)?;
        let frame = self.request(FS_COPY, &payload)?;
        if frame.kind != FS_OK {
            return Err("bad copy reply from the agent".to_owned());
        }
        Ok(())
    }

    /// Remove a file or directory on the remote host.
    pub(crate) fn remove(&self, path: &str) -> Result<(), String> {
        let frame = self.request(FS_REMOVE, path.as_bytes())?;
        if frame.kind != FS_OK {
            return Err("bad remove reply from the agent".to_owned());
        }
        Ok(())
    }

    /// The git branch of a directory on the remote host.
    pub(crate) fn git_branch(&self, path: &str) -> Option<String> {
        let frame = self.request(GIT_BRANCH, path.as_bytes()).ok()?;
        if frame.kind != GIT_BRANCH_RESULT {
            return None;
        }
        let branch = String::from_utf8_lossy(&frame.payload).trim().to_owned();
        (!branch.is_empty()).then_some(branch)
    }
}

/// Encode two length-prefixed paths for a rename or copy request.
fn two_paths(from: &str, to: &str) -> Result<Vec<u8>, String> {
    let from = from.as_bytes();
    let to = to.as_bytes();
    let from_len =
        u16::try_from(from.len()).map_err(|_| "the remote path is too long".to_owned())?;
    let to_len = u16::try_from(to.len()).map_err(|_| "the remote path is too long".to_owned())?;
    let mut payload = Vec::with_capacity(4 + from.len() + to.len());
    payload.extend_from_slice(&from_len.to_be_bytes());
    payload.extend_from_slice(from);
    payload.extend_from_slice(&to_len.to_be_bytes());
    payload.extend_from_slice(to);
    Ok(payload)
}

impl Drop for AgentClient {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.as_ref() {
            shutdown();
        }
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// A client over a local socket pair for tests.
#[cfg(test)]
pub(crate) fn test_client(stream: std::os::unix::net::UnixStream) -> AgentClient {
    let reader = stream.try_clone().expect("client reader clone");
    let shutdown_stream = stream.try_clone().expect("client shutdown clone");
    AgentClient::from_io(
        reader,
        stream,
        None,
        Some(Box::new(move || {
            let _ = shutdown_stream.shutdown(std::net::Shutdown::Both);
        })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    #[test]
    fn the_remote_command_uploads_by_hash_and_execs_the_agent() {
        let hash = content_hash(b"abc");
        let command = remote_agent_command(hash, 42);
        assert!(command.contains(&format!("voidterm-agent-{hash:016x}")));
        assert!(command.contains("head -c 42"));
        assert!(command.contains("echo UPLOAD >&2"));
        assert!(command.contains("exec \"$f\" agent --stdio"));
    }

    #[test]
    fn a_client_multiplexes_a_pty_input_and_resize_over_the_agent() {
        let (server, client) = UnixStream::pair().expect("socket pair");
        let server_reader = server.try_clone().expect("server clone");
        let server_thread = thread::spawn(move || {
            let _ = term::agent::serve_io(server_reader, server);
        });
        let client_reader = client.try_clone().expect("client clone");
        let client_shutdown = client.try_clone().expect("shutdown clone");
        let agent = AgentClient::from_io(
            client_reader,
            client,
            None,
            Some(Box::new(move || {
                let _ = client_shutdown.shutdown(std::net::Shutdown::Both);
            })),
        );
        let channels = agent.open_pane(vt::Size::new(80, 24, 0, 0));
        let mut session = term::StreamSession::new(
            channels.from_peer,
            channels.to_peer,
            channels.close,
            vt::Size::new(80, 24, 0, 0),
            1000,
        )
        .expect("stream session");
        session.forward_resize_to(channels.resize);
        session.write_raw(b"stty size\r").expect("input");
        let mut output = String::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !output.contains("24 80") {
            session.pump().expect("pump");
            output = String::from_utf8_lossy(
                &session
                    .terminal()
                    .format(vt::Format::Plain)
                    .unwrap_or_default(),
            )
            .into_owned();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(output.contains("24 80"), "agent pty output: {output:?}");
        session
            .resize(vt::Size::new(100, 20, 0, 0))
            .expect("resize");
        session.write_raw(b"stty size\r").expect("input");
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !output.contains("20 100") {
            session.pump().expect("pump");
            output = String::from_utf8_lossy(
                &session
                    .terminal()
                    .format(vt::Format::Plain)
                    .unwrap_or_default(),
            )
            .into_owned();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(output.contains("20 100"), "resized output: {output:?}");
        assert!(
            session.capture().total() > 0,
            "the agent stream did not keep raw capture bytes for command blocks and recordings"
        );
        drop(session);
        drop(agent);
        let _ = server_thread.join();
    }

    #[test]
    fn a_malformed_list_result_count_is_rejected_without_allocating() {
        use std::io::Write as _;
        let (server, client) = UnixStream::pair().expect("socket pair");
        let server_thread = thread::spawn(move || {
            let mut reader = std::io::BufReader::new(server.try_clone().expect("clone"));
            let mut writer = server;
            if let Ok(Some(frame)) = term::agent::read_frame(&mut reader) {
                let mut payload = Vec::new();
                payload.extend_from_slice(&0u16.to_be_bytes());
                payload.extend_from_slice(&0xFFFF_FFFFu32.to_be_bytes());
                let response = term::agent::encode(FS_LIST_RESULT, frame.id, &payload);
                let _ = writer.write_all(&response);
                let _ = writer.flush();
            }
        });
        let agent = test_client(client);
        let rpc = agent.rpc();
        let error = match rpc.list_dir("/") {
            Ok(_) => panic!("a bogus count must be rejected before allocation"),
            Err(error) => error,
        };
        assert!(error.contains("bad directory listing"), "{error}");
        drop(rpc);
        drop(agent);
        let _ = server_thread.join();
    }

    #[test]
    fn a_client_lists_reads_and_writes_remote_files_through_the_agent() {
        let (server, client) = UnixStream::pair().expect("socket pair");
        let server_reader = server.try_clone().expect("server clone");
        let server_thread = thread::spawn(move || {
            let _ = term::agent::serve_io(server_reader, server);
        });
        let agent = test_client(client);
        let dir = std::env::temp_dir().join(format!("voidterm-agent-fs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).expect("dir");
        fs::write(dir.join("alpha.txt"), "alpha").expect("file");
        fs::write(dir.join(".hidden"), "hidden").expect("hidden");

        let rpc = agent.rpc();
        let (resolved, entries) = rpc.list_dir(dir.to_string_lossy().as_ref()).expect("list");
        assert_eq!(Path::new(&resolved), dir.as_path());
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["sub", "alpha.txt"]);
        assert!(entries[0].is_dir);
        assert_eq!(
            rpc.read_file(&dir.join("alpha.txt").to_string_lossy())
                .expect("read"),
            b"alpha"
        );
        let target = dir.join("sub/new.txt");
        rpc.write_file(&target.to_string_lossy(), b"new bytes")
            .expect("write");
        assert_eq!(fs::read(&target).expect("written"), b"new bytes");

        // The tree's mutation RPCs: create a folder, create a file, rename it, copy
        // it, and remove both.
        let extra = dir.join("extra");
        rpc.create_dir(&extra.to_string_lossy()).expect("mkdir");
        assert!(extra.is_dir());
        let empty = extra.join("empty.txt");
        rpc.write_file(&empty.to_string_lossy(), b"")
            .expect("create file");
        assert_eq!(fs::read(&empty).expect("empty"), b"");
        let renamed = extra.join("renamed.txt");
        rpc.rename(&empty.to_string_lossy(), &renamed.to_string_lossy())
            .expect("rename");
        assert!(!empty.exists() && renamed.is_file());
        let copied = extra.join("copied.txt");
        rpc.copy(&renamed.to_string_lossy(), &copied.to_string_lossy())
            .expect("copy");
        assert_eq!(fs::read(&copied).expect("copied"), b"");
        // Neither operation overwrites an existing destination.
        assert!(
            rpc.copy(&renamed.to_string_lossy(), &copied.to_string_lossy())
                .is_err(),
            "copy overwrote an existing file"
        );
        assert!(
            rpc.rename(&copied.to_string_lossy(), &renamed.to_string_lossy())
                .is_err(),
            "rename overwrote an existing file"
        );
        rpc.remove(&copied.to_string_lossy()).expect("remove file");
        assert!(!copied.exists());
        rpc.remove(&extra.to_string_lossy()).expect("remove dir");
        assert!(!extra.exists());

        drop(agent);
        let _ = server_thread.join();
        let _ = fs::remove_dir_all(&dir);
    }
}
