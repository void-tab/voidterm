//! One app process, many windows.
//!
//! A launch that finds the app already running asks it for another window instead of
//! starting a second copy. Every window then belongs to one process, so the tabs and the
//! live shells are the same ones: two windows in a project (or in terminal mode) share
//! them, and each window keeps the space and tab it is showing.
//!
//! The app owns a per-user Unix socket in the runtime directory. The launch that binds it
//! serves the requests; a launch that cannot bind forwards its own to the server and leaves.
//! A crashed launch leaves the socket file behind, which the next launch removes when
//! nobody answers.

use std::fs;
use std::io::{BufRead, BufReader, Read as _, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::thread;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc::{self, UnboundedReceiver};
use gpui_kit::App;

use crate::control::{self, HELLO, Request, Response};
use crate::settings::Launch;

/// How long a client or a server waits for the other side to speak.
const TIMEOUT: Duration = Duration::from_millis(500);

/// Largest request line the server accepts, so one client cannot grow the socket
/// thread's buffer without limit.
const MAX_REQUEST_BYTES: usize = 1024 * 1024;

/// A message delivered from the socket thread to the app's UI thread.
pub(super) enum InstanceMessage {
    /// Forward a launch as a new window.
    Launch(Launch),
    /// Run a control request on the window and answer the waiting client.
    Rpc {
        request: Request,
        reply: std::sync::mpsc::SyncSender<Response>,
    },
}

/// Ask the running app for a window showing `launch`.
///
/// `false` means no app answered: the caller is the first process and runs the window.
pub(super) fn forward(launch: &Launch) -> bool {
    forward_to(&control::socket_path(), launch)
}

/// Ask the app listening on `path` for a window.
fn forward_to(path: &Path, launch: &Launch) -> bool {
    let Some(mut stream) = connect(path) else {
        return false;
    };
    let Ok(text) = serde_json::to_vec(launch) else {
        return false;
    };
    stream
        .write_all(&text)
        .and_then(|()| stream.write_all(b"\n"))
        .and_then(|()| stream.flush())
        .is_ok()
}

/// Connect to the running app, after checking its greeting.
fn connect(path: &Path) -> Option<UnixStream> {
    let stream = UnixStream::connect(path).ok()?;
    stream.set_read_timeout(Some(TIMEOUT)).ok()?;
    let mut reader = BufReader::new(stream);
    let mut hello = String::new();
    reader.read_line(&mut hello).ok()?;
    if hello.trim_end() != HELLO {
        return None;
    }
    Some(reader.into_inner())
}

/// Claim the socket for this process and listen for launch requests.
///
/// `None` when another process owns it, or when the socket cannot be made: the caller then
/// runs its own window without serving the launches that follow.
pub(super) fn claim() -> Option<UnboundedReceiver<InstanceMessage>> {
    claim_at(&control::socket_path())
}

/// Claim `path` for this process and listen for launch and control requests.
fn claim_at(path: &Path) -> Option<UnboundedReceiver<InstanceMessage>> {
    let listener = match bind(path) {
        Ok(listener) => listener,
        Err(error) => {
            tracing::warn!(%error, path = %path.display(), "instance: could not listen");
            return None;
        }
    };
    let (sender, receiver) = mpsc::unbounded();
    thread::Builder::new()
        .name("voidterm-instance".to_owned())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    continue;
                };
                // One slow or unanswered client must not block launches or other control
                // requests: each connection is served on its own thread.
                let sender = sender.clone();
                let spawned = thread::Builder::new()
                    .name("voidterm-request".to_owned())
                    .spawn(move || {
                        if let Err(error) = handle_connection(stream, &sender) {
                            tracing::debug!(%error, "instance: a request was ignored");
                        }
                    });
                if let Err(error) = spawned {
                    tracing::warn!(%error, "instance: could not serve a connection");
                }
            }
        })
        .ok()?;
    Some(receiver)
}

/// Bind the socket under a private umask so it is never group/other-writable, even
/// briefly between bind and chmod.
fn bind(path: &Path) -> std::io::Result<UnixListener> {
    let previous = rustix::process::umask(rustix::fs::Mode::from_bits_retain(0o077));
    let result = (|| {
        let listener = match UnixListener::bind(path) {
            Ok(listener) => listener,
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                // A live app accepts a connection even before its thread reads the request;
                // one that does not is gone, and its file only stands in the way.
                if UnixStream::connect(path).is_ok() {
                    return Err(error);
                }
                let _ = fs::remove_file(path);
                UnixListener::bind(path)?
            }
            Err(error) => return Err(error),
        };
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        Ok(listener)
    })();
    rustix::process::umask(previous);
    result
}

/// Greet a client, read its request, and either forward a launch or answer control.
fn handle_connection(
    mut stream: UnixStream,
    sender: &mpsc::UnboundedSender<InstanceMessage>,
) -> std::io::Result<()> {
    // Only the same user may drive this app's windows and terminals.
    let same_user = rustix::net::sockopt::socket_peercred(&stream)
        .map(|cred| cred.uid == rustix::process::geteuid())
        .unwrap_or(false);
    if !same_user {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "control socket peer is another user",
        ));
    }
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.write_all(HELLO.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader
        .by_ref()
        .take(MAX_REQUEST_BYTES as u64 + 1)
        .read_line(&mut line)?;
    if line.len() > MAX_REQUEST_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the request is too large",
        ));
    }
    let value: serde_json::Value = serde_json::from_str(&line)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    if value
        .get("method")
        .and_then(serde_json::Value::as_str)
        .is_none()
    {
        let launch: Launch = serde_json::from_value(value)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        sender
            .unbounded_send(InstanceMessage::Launch(launch))
            .map_err(|_| std::io::Error::other("the app is gone"))?;
        return Ok(());
    }
    let request: Request = serde_json::from_value(value)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let (reply, answer) = std::sync::mpsc::sync_channel(1);
    sender
        .unbounded_send(InstanceMessage::Rpc { request, reply })
        .map_err(|_| std::io::Error::other("the app is gone"))?;
    let response = answer
        .recv_timeout(control::CONTROL_TIMEOUT)
        .unwrap_or_else(|_| Response::err("voidterm did not answer the control request"));
    let mut bytes = serde_json::to_vec(&response)?;
    bytes.push(b'\n');
    stream.write_all(&bytes)?;
    stream.flush()?;
    Ok(())
}

/// Serve launches and control requests from the socket thread on the UI thread.
pub(super) fn serve(mut requests: UnboundedReceiver<InstanceMessage>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Some(message) = requests.next().await {
            match message {
                InstanceMessage::Launch(launch) => {
                    cx.update(|cx| {
                        super::open_launch_window(&launch, cx, None);
                    });
                }
                InstanceMessage::Rpc { request, reply } => {
                    cx.update(|cx| {
                        super::control::dispatch(request, reply, cx);
                    });
                }
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn a_launch_forwards_to_the_process_that_claimed_the_socket() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let path = dir.path().join("voidterm.sock");
        let mut requests = claim_at(&path).expect("the first launch listens");
        let launch = Launch::Terminal(PathBuf::from("/tmp/first"));
        assert!(
            forward_to(&path, &launch),
            "the second launch did not forward"
        );
        let received = futures::executor::block_on(requests.next()).expect("a request");
        assert!(matches!(received, InstanceMessage::Launch(received) if received == launch));
        // Nothing listens on a path with no socket.
        assert!(!forward_to(&dir.path().join("missing.sock"), &launch));
    }

    #[test]
    fn a_forwarded_launch_opens_a_window() {
        if gpui_kit::platform::current_headless_renderer()
            .ok()
            .flatten()
            .is_none()
        {
            eprintln!("no headless renderer; skipping");
            return;
        }
        let dir = tempfile::tempdir().expect("a temporary directory");
        let mut cx = crate::test_support::headless_context();
        let (sender, receiver) = mpsc::unbounded();
        cx.update(|cx| serve(receiver, cx));
        // The launch arrives from the listener thread: the parked task must be woken by it.
        cx.run_until_parked();
        let (sent, sent_back) = std::sync::mpsc::channel();
        let path = dir.path().to_path_buf();
        std::thread::spawn(move || {
            sender
                .unbounded_send(InstanceMessage::Launch(Launch::Terminal(path)))
                .expect("a forwarded launch");
            let _ = sent.send(());
        });
        sent_back.recv().expect("the listener thread");
        cx.run_until_parked();
        assert_eq!(
            cx.update(|app| app.windows().len()),
            1,
            "the forwarded launch did not open a window"
        );
    }

    #[test]
    fn a_control_request_round_trips_through_the_listener() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let path = dir.path().join("voidterm.sock");
        let mut requests = claim_at(&path).expect("the listener");
        let client_path = path.clone();
        let client = std::thread::spawn(move || {
            crate::control::call_to(&client_path, "session.list", serde_json::json!({}))
        });
        let message = futures::executor::block_on(requests.next()).expect("a request");
        let InstanceMessage::Rpc { request, reply } = message else {
            panic!("the listener forwarded a launch, not a control request");
        };
        assert_eq!(request.method, "session.list");
        reply
            .send(crate::control::Response::ok(
                serde_json::json!({ "sessions": [] }),
            ))
            .expect("answer");
        let result = client.join().expect("client thread").expect("result");
        assert_eq!(result["sessions"], serde_json::json!([]));
    }

    #[test]
    fn a_socket_left_by_a_crashed_launch_is_claimed_again() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let path = dir.path().join("voidterm.sock");
        // Bind and drop: the file stays, the listener is gone.
        let listener = UnixListener::bind(&path).expect("a stale socket");
        drop(listener);
        let mut requests = claim_at(&path).expect("the stale socket is claimed");
        assert!(forward_to(
            &path,
            &Launch::Project(PathBuf::from("/tmp/project"))
        ));
        assert!(futures::executor::block_on(requests.next()).is_some());
    }
}
