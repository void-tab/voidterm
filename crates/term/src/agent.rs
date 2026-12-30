//! The remote agent: one stdio child of an SSH master that multiplexes remote PTYs.
//!
//! The wire format is a 9-byte header plus a payload: one kind byte, a big-endian `u32`
//! channel id, and a big-endian `u32` payload length. Client-to-agent frames open, resize,
//! write to, and close a channel; agent-to-client frames carry output, a close, or an
//! error.
//!
//! The agent owns no listening socket and no credentials: it is a child of the SSH
//! session, spawned with `ssh -T` over the existing OpenSSH `ControlMaster`. Each channel
//! is a real remote PTY on the host, created with the same shell integration as a local
//! shell.

use std::{
    collections::HashMap,
    io::{self, BufReader, Read, Write},
    path::PathBuf,
    thread,
    time::Duration,
};

use crossbeam_channel::{Receiver, TryRecvError, unbounded};

use crate::{Pty, PtyEvent, marker_gate::MarkerGate};

/// The frame header length: kind, channel id, payload length.
pub const HEADER: usize = 9;
/// Agent greeting on startup.
pub const HELLO: u8 = 0;
/// Client asks the agent to start a PTY channel.
pub const OPEN: u8 = 1;
/// Client writes bytes to a channel.
pub const INPUT: u8 = 2;
/// Client resizes a channel.
pub const RESIZE: u8 = 3;
/// Client closes a channel.
pub const CLOSE: u8 = 4;
/// Agent delivers PTY output.
pub const DATA: u8 = 5;
/// Agent reports the PTY closed.
pub const CLOSED: u8 = 6;
/// Agent reports an error for a channel.
pub const ERROR: u8 = 7;
/// Client lists a remote directory.
pub const FS_LIST: u8 = 8;
/// Agent returns a remote directory listing.
pub const FS_LIST_RESULT: u8 = 9;
/// Client reads a remote file.
pub const FS_READ: u8 = 10;
/// Agent returns remote file bytes.
pub const FS_DATA: u8 = 11;
/// Client writes a remote file.
pub const FS_WRITE: u8 = 12;
/// Agent confirms a remote file write.
pub const FS_OK: u8 = 13;
/// Agent reports a filesystem error for a request.
pub const FS_ERROR: u8 = 14;
/// Client asks for a directory's git branch.
pub const GIT_BRANCH: u8 = 15;
/// Agent returns a directory's git branch.
pub const GIT_BRANCH_RESULT: u8 = 16;
/// Client creates a remote directory.
pub const FS_MKDIR: u8 = 17;
/// Client renames or moves a remote entry.
pub const FS_RENAME: u8 = 18;
/// Client removes a remote entry.
pub const FS_REMOVE: u8 = 19;
/// Client copies a remote entry.
pub const FS_COPY: u8 = 20;

/// One decoded frame.
pub struct Frame {
    pub kind: u8,
    pub id: u32,
    pub payload: Vec<u8>,
}

/// Encode one frame to its wire bytes.
pub fn encode(kind: u8, id: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER + payload.len());
    bytes.push(kind);
    bytes.extend_from_slice(&id.to_be_bytes());
    bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

/// Read one frame; `Ok(None)` on a clean EOF before a header starts.
pub fn read_frame<R: Read>(reader: &mut R) -> io::Result<Option<Frame>> {
    let mut header = [0u8; HEADER];
    match reader.read(&mut header[..1])? {
        0 => return Ok(None),
        _ => reader.read_exact(&mut header[1..])?,
    }
    let kind = header[0];
    let id = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
    let len = u32::from_be_bytes([header[5], header[6], header[7], header[8]]);
    let len = len as usize;
    if len > 64 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "agent frame is too large",
        ));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    Ok(Some(Frame { kind, id, payload }))
}

/// Run the agent on stdin and stdout.
pub fn serve_stdio() -> io::Result<()> {
    let (sender, frames) = unbounded();
    thread::Builder::new()
        .name("voidterm-agent-in".to_owned())
        .spawn(move || {
            let stdin = io::stdin();
            let mut reader = BufReader::new(stdin);
            while let Ok(Some(frame)) = read_frame(&mut reader) {
                if sender.send(frame).is_err() {
                    break;
                }
            }
        })?;
    let stdout = io::stdout();
    serve_loop(frames, stdout.lock())
}

/// Run the agent over any byte reader/writer (tests use a socket pair).
pub fn serve_io<R, W>(reader: R, mut writer: W) -> io::Result<()>
where
    R: Read + Send + 'static,
    W: Write,
{
    let (sender, frames) = unbounded();
    thread::Builder::new()
        .name("voidterm-agent-in".to_owned())
        .spawn(move || {
            let mut reader = BufReader::new(reader);
            while let Ok(Some(frame)) = read_frame(&mut reader) {
                if sender.send(frame).is_err() {
                    break;
                }
            }
        })?;
    serve_loop(frames, &mut writer)
}

struct AgentSession {
    pty: Pty,
    marker_gate: MarkerGate,
    filtered: Vec<u8>,
}

fn write_frame(writer: &mut impl Write, kind: u8, id: u32, payload: &[u8]) -> io::Result<()> {
    writer.write_all(&encode(kind, id, payload))
}

fn serve_loop(frames: Receiver<Frame>, mut writer: impl Write) -> io::Result<()> {
    let mut sessions: HashMap<u32, AgentSession> = HashMap::new();
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_owned());
    write_frame(&mut writer, HELLO, 0, b"voidterm-agent 1")?;
    writer.flush()?;
    loop {
        let mut worked = false;
        loop {
            match frames.try_recv() {
                Ok(frame) => {
                    worked = true;
                    handle_frame(frame, &shell, &mut sessions, &mut writer)?;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    // The SSH channel closed: every remote PTY goes with it.
                    return Ok(());
                }
            }
        }

        let mut closed = Vec::new();
        for (&id, session) in sessions.iter_mut() {
            loop {
                match session.pty.events().try_recv() {
                    Ok(PtyEvent::Data(bytes)) => {
                        worked = true;
                        let shell_foreground = session.pty.shell_in_foreground();
                        if shell_foreground && session.marker_gate.is_idle() {
                            write_frame(&mut writer, DATA, id, &bytes)?;
                        } else {
                            session.filtered.clear();
                            session.marker_gate.filter(
                                &bytes,
                                shell_foreground,
                                &mut session.filtered,
                            );
                            if !session.filtered.is_empty() {
                                write_frame(&mut writer, DATA, id, &session.filtered)?;
                            }
                        }
                    }
                    Ok(PtyEvent::Closed) => {
                        worked = true;
                        write_frame(&mut writer, CLOSED, id, &[])?;
                        closed.push(id);
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        closed.push(id);
                        break;
                    }
                }
            }
        }
        for id in closed {
            if let Some(mut session) = sessions.remove(&id) {
                session.pty.kill();
            }
        }
        if worked {
            writer.flush()?;
        } else {
            thread::sleep(Duration::from_millis(2));
        }
    }
}

fn handle_frame(
    frame: Frame,
    shell: &str,
    sessions: &mut HashMap<u32, AgentSession>,
    writer: &mut impl Write,
) -> io::Result<()> {
    match frame.kind {
        OPEN => {
            if frame.payload.len() < 6 {
                write_frame(writer, ERROR, frame.id, b"bad open frame")?;
                return Ok(());
            }
            let rows = u16::from_be_bytes([frame.payload[0], frame.payload[1]]);
            let cols = u16::from_be_bytes([frame.payload[2], frame.payload[3]]);
            let cwd_len = u16::from_be_bytes([frame.payload[4], frame.payload[5]]) as usize;
            let cwd = if frame.payload.len() >= 6 + cwd_len && cwd_len > 0 {
                let text = String::from_utf8_lossy(&frame.payload[6..6 + cwd_len]);
                let path = PathBuf::from(text.as_ref());
                path.is_dir().then_some(path)
            } else {
                None
            };
            let size = vt::Size::new(cols, rows, 0, 0);
            match Pty::spawn_in(shell, cwd.as_deref(), size) {
                Ok(pty) => {
                    sessions.insert(
                        frame.id,
                        AgentSession {
                            pty,
                            marker_gate: MarkerGate::default(),
                            filtered: Vec::new(),
                        },
                    );
                }
                Err(error) => {
                    write_frame(writer, ERROR, frame.id, error.to_string().as_bytes())?;
                }
            }
        }
        INPUT => {
            if let Some(session) = sessions.get_mut(&frame.id)
                && let Err(error) = session.pty.write(&frame.payload)
            {
                write_frame(writer, ERROR, frame.id, error.to_string().as_bytes())?;
            }
        }
        RESIZE => {
            if frame.payload.len() < 4 {
                return Ok(());
            }
            let rows = u16::from_be_bytes([frame.payload[0], frame.payload[1]]);
            let cols = u16::from_be_bytes([frame.payload[2], frame.payload[3]]);
            if let Some(session) = sessions.get_mut(&frame.id)
                && let Err(error) = session.pty.resize(vt::Size::new(cols, rows, 0, 0))
            {
                write_frame(writer, ERROR, frame.id, error.to_string().as_bytes())?;
            }
        }
        CLOSE => {
            if let Some(mut session) = sessions.remove(&frame.id) {
                session.pty.kill();
            }
            write_frame(writer, CLOSED, frame.id, &[])?;
        }
        FS_LIST => {
            let raw = String::from_utf8_lossy(&frame.payload);
            let path = remote_path(&raw);
            match list_remote(&path) {
                Ok((resolved, entries)) => {
                    let resolved = resolved.to_string_lossy();
                    let mut payload = Vec::new();
                    payload.extend_from_slice(
                        &(resolved.len().min(u16::MAX as usize) as u16).to_be_bytes(),
                    );
                    payload.extend_from_slice(
                        &resolved.as_bytes()[..resolved.len().min(u16::MAX as usize)],
                    );
                    payload.extend_from_slice(&(entries.len() as u32).to_be_bytes());
                    for (is_dir, name) in entries {
                        payload.push(u8::from(is_dir));
                        let name_len = name.len().min(u16::MAX as usize) as u16;
                        payload.extend_from_slice(&name_len.to_be_bytes());
                        payload.extend_from_slice(&name.as_bytes()[..name_len as usize]);
                    }
                    write_frame(writer, FS_LIST_RESULT, frame.id, &payload)?;
                }
                Err(error) => {
                    write_frame(writer, FS_ERROR, frame.id, error.to_string().as_bytes())?;
                }
            }
        }
        FS_READ => {
            let raw = String::from_utf8_lossy(&frame.payload);
            let path = remote_path(&raw);
            match std::fs::read(&path) {
                Ok(bytes) => write_frame(writer, FS_DATA, frame.id, &bytes)?,
                Err(error) => {
                    write_frame(writer, FS_ERROR, frame.id, error.to_string().as_bytes())?;
                }
            }
        }
        FS_WRITE => {
            if frame.payload.len() < 2 {
                write_frame(writer, FS_ERROR, frame.id, b"bad write frame")?;
                return Ok(());
            }
            let path_len = u16::from_be_bytes([frame.payload[0], frame.payload[1]]) as usize;
            if frame.payload.len() < 2 + path_len {
                write_frame(writer, FS_ERROR, frame.id, b"bad write frame")?;
                return Ok(());
            }
            let raw = String::from_utf8_lossy(&frame.payload[2..2 + path_len]).into_owned();
            let data = &frame.payload[2 + path_len..];
            let path = remote_path(&raw);
            match write_remote(&path, data) {
                Ok(()) => write_frame(writer, FS_OK, frame.id, &[])?,
                Err(error) => {
                    write_frame(writer, FS_ERROR, frame.id, error.to_string().as_bytes())?;
                }
            }
        }
        FS_MKDIR => {
            let raw = String::from_utf8_lossy(&frame.payload);
            let path = remote_path(&raw);
            match std::fs::create_dir(&path) {
                Ok(()) => write_frame(writer, FS_OK, frame.id, &[])?,
                Err(error) => {
                    write_frame(writer, FS_ERROR, frame.id, error.to_string().as_bytes())?;
                }
            }
        }
        FS_RENAME | FS_COPY => {
            if frame.payload.len() < 2 {
                write_frame(writer, FS_ERROR, frame.id, b"bad file operation frame")?;
                return Ok(());
            }
            let from_len = u16::from_be_bytes([frame.payload[0], frame.payload[1]]) as usize;
            if frame.payload.len() < 2 + from_len + 2 {
                write_frame(writer, FS_ERROR, frame.id, b"bad file operation frame")?;
                return Ok(());
            }
            let from = String::from_utf8_lossy(&frame.payload[2..2 + from_len]).into_owned();
            let to_len =
                u16::from_be_bytes([frame.payload[2 + from_len], frame.payload[3 + from_len]])
                    as usize;
            if frame.payload.len() < 4 + from_len + to_len {
                write_frame(writer, FS_ERROR, frame.id, b"bad file operation frame")?;
                return Ok(());
            }
            let to = String::from_utf8_lossy(&frame.payload[4 + from_len..4 + from_len + to_len])
                .into_owned();
            let from = remote_path(&from);
            let to = remote_path(&to);
            let result = if from != to && std::fs::symlink_metadata(&to).is_ok() {
                Err(io::Error::new(io::ErrorKind::AlreadyExists, "File exists"))
            } else if frame.kind == FS_RENAME {
                std::fs::rename(&from, &to)
            } else {
                copy_remote(&from, &to)
            };
            match result {
                Ok(()) => write_frame(writer, FS_OK, frame.id, &[])?,
                Err(error) => {
                    write_frame(writer, FS_ERROR, frame.id, error.to_string().as_bytes())?;
                }
            }
        }
        FS_REMOVE => {
            let raw = String::from_utf8_lossy(&frame.payload);
            let path = remote_path(&raw);
            let result = match std::fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.is_dir() => std::fs::remove_dir_all(&path),
                Ok(_) => std::fs::remove_file(&path),
                Err(error) => Err(error),
            };
            match result {
                Ok(()) => write_frame(writer, FS_OK, frame.id, &[])?,
                Err(error) => {
                    write_frame(writer, FS_ERROR, frame.id, error.to_string().as_bytes())?;
                }
            }
        }
        GIT_BRANCH => {
            let raw = String::from_utf8_lossy(&frame.payload);
            let path = remote_path(&raw);
            let branch = std::process::Command::new("git")
                .arg("-C")
                .arg(&path)
                .args(["symbolic-ref", "--short", "HEAD"])
                .output()
                .ok()
                .filter(|output| output.status.success())
                .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
                .or_else(|| {
                    std::process::Command::new("git")
                        .arg("-C")
                        .arg(&path)
                        .args(["rev-parse", "--abbrev-ref", "HEAD"])
                        .output()
                        .ok()
                        .filter(|output| output.status.success())
                        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
                })
                .unwrap_or_default();
            write_frame(writer, GIT_BRANCH_RESULT, frame.id, branch.as_bytes())?;
        }
        _ => {}
    }
    Ok(())
}

fn remote_path(raw: &str) -> PathBuf {
    let raw = raw.trim();
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    if raw.is_empty() || raw == "~" {
        return home().unwrap_or_else(|| PathBuf::from("."));
    }
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = home()
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

fn list_remote(path: &std::path::Path) -> io::Result<(PathBuf, Vec<(bool, String)>)> {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut entries: Vec<(bool, String)> = std::fs::read_dir(&resolved)?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
            Some((is_dir, name))
        })
        .collect();
    entries.sort_by(|(a_dir, a), (b_dir, b)| {
        b_dir
            .cmp(a_dir)
            .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
    });
    Ok((resolved, entries))
}

fn copy_remote(from: &std::path::Path, to: &std::path::Path) -> io::Result<()> {
    let metadata = std::fs::symlink_metadata(from)?;
    if metadata.is_dir() {
        std::fs::create_dir(to)?;
        for entry in std::fs::read_dir(from)?.flatten() {
            copy_remote(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

fn write_remote(path: &std::path::Path, data: &[u8]) -> io::Result<()> {
    let options = fsutil::AtomicOptions::new()
        .create_parents()
        .preserve_permissions();
    fsutil::write_atomic(path, data, &options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_eof_is_clean() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&encode(OPEN, 7, b"abc"));
        bytes.extend_from_slice(&encode(DATA, 9, b""));
        let mut reader = bytes.as_slice();
        let first = read_frame(&mut reader).expect("frame").expect("frame");
        assert_eq!(
            (first.kind, first.id, first.payload.as_slice()),
            (OPEN, 7, &b"abc"[..])
        );
        let second = read_frame(&mut reader).expect("frame").expect("frame");
        assert_eq!((second.kind, second.id, second.payload.len()), (DATA, 9, 0));
        assert!(read_frame(&mut reader).expect("eof").is_none());
    }
}
