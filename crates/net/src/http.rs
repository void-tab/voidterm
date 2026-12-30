//! A scoped, read-only HTTP/1.1 file server.
//!
//! The server exposes one configured route below a canonicalized root. It supports `GET` and
//! `HEAD` only, never lists directories, rejects traversal both before and after percent
//! decoding, and refuses symlinks or other paths that resolve outside the root. Optional bearer
//! tokens, a time-to-live, and a download budget scope the exposure.
//!
//! Responses always close the connection. The accept loop is a plain thread with a
//! non-blocking listener and every connection is served on its own thread, so a client that
//! stalls mid-request cannot hold up the others and [`FileServer::stop`] needs no async
//! runtime.

use std::{
    borrow::Borrow,
    fs::File,
    io,
    net::{SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError, bounded};
use tracing::debug;

use crate::NetError;

mod connections;
mod request;

use self::connections::{Admission, ConnectionGuard, Connections};
use self::request::{handle_connection, normalize_route};

const MAX_HEADER_BYTES: usize = 16 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(2);
const STOP_POLL: Duration = Duration::from_millis(10);
/// Connections served at the same time. One thread per connection is cheap, but an
/// unbounded flood would exhaust the process, so clients over the cap are closed.
const MAX_CONNECTIONS: usize = 32;

/// Configuration for one scoped server.
#[derive(Clone, Debug)]
pub struct HttpConfig {
    /// Directory to serve. Canonicalized by [`FileServer::serve`].
    pub root: PathBuf,
    /// Address to bind; port `0` picks an ephemeral port.
    pub bind: SocketAddr,
    /// URL prefix for every request, for example `/dl`.
    pub route: String,
    /// Required bearer token, either in the query string or in `Authorization`.
    pub token: Option<String>,
    /// Stop returning files this long after the server starts.
    pub ttl: Option<Duration>,
    /// Number of `GET` responses allowed before the server answers 410.
    pub max_downloads: Option<usize>,
}

impl HttpConfig {
    pub fn new(root: impl Into<PathBuf>, bind: SocketAddr) -> Self {
        Self {
            root: root.into(),
            bind,
            route: "/".into(),
            token: None,
            ttl: None,
            max_downloads: None,
        }
    }
}

/// A running server. Drop or call `stop` to end its accept loop and close the live
/// connections.
#[derive(Clone, Debug)]
pub struct HttpHandle {
    pub id: u64,
    pub url: String,
    pub token: Option<String>,
    pub stop: Sender<()>,
}

impl HttpHandle {
    pub fn stop(&self) {
        let _ = self.stop.send(());
    }
}

/// Creates scoped HTTP file servers.
pub struct FileServer;

impl FileServer {
    pub fn serve(config: HttpConfig) -> Result<HttpHandle, NetError> {
        let root = config.root.canonicalize()?;
        if !root.is_dir() {
            return Err(NetError::Invalid(format!(
                "{} is not a directory",
                root.display()
            )));
        }
        let root_dir = File::open(&root)?;
        let route = normalize_route(&config.route)?;
        let deadline = config.ttl.map(|ttl| Instant::now() + ttl);
        let listener = TcpListener::bind(config.bind)?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let url = if route == "/" {
            format!("http://{address}/")
        } else {
            format!("http://{address}{route}/")
        };
        let state = Arc::new(ServerState {
            root_dir,
            route,
            token: config.token.clone(),
            deadline,
            max_downloads: config.max_downloads,
            downloads: AtomicUsize::new(0),
            connections: Connections::new(MAX_CONNECTIONS),
        });
        let (stop, stop_rx) = bounded(1);
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let thread_state = Arc::clone(&state);
        thread::Builder::new()
            .name(format!("http-file-{id}"))
            .spawn(move || run(listener, thread_state, stop_rx))
            .map_err(NetError::Io)?;
        Ok(HttpHandle {
            id,
            url,
            token: config.token,
            stop,
        })
    }

    /// Ask a server to stop. Accepts either an owned handle or a reference.
    pub fn stop(handle: impl Borrow<HttpHandle>) {
        handle.borrow().stop();
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct ServerState {
    /// Descriptor of the served root; every request opens through it with `openat2`.
    root_dir: File,
    route: String,
    token: Option<String>,
    deadline: Option<Instant>,
    max_downloads: Option<usize>,
    downloads: AtomicUsize,
    connections: Connections,
}

impl ServerState {
    fn expired(&self) -> bool {
        self.deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
    }

    fn exhausted(&self) -> bool {
        self.max_downloads
            .is_some_and(|max| self.downloads.load(Ordering::SeqCst) >= max)
    }

    fn claim_download(&self) -> bool {
        let Some(max) = self.max_downloads else {
            self.downloads.fetch_add(1, Ordering::SeqCst);
            return true;
        };
        loop {
            let current = self.downloads.load(Ordering::SeqCst);
            if current >= max {
                return false;
            }
            if self
                .downloads
                .compare_exchange(current, current + 1, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                return true;
            }
        }
    }
}

fn run(listener: TcpListener, state: Arc<ServerState>, stop: Receiver<()>) {
    loop {
        match stop.try_recv() {
            Ok(()) | Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {}
        }
        match listener.accept() {
            Ok((stream, _)) => start_connection(stream, &state),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                match stop.recv_timeout(STOP_POLL) {
                    Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {}
                }
            }
            Err(_) => thread::sleep(STOP_POLL),
        }
    }
    state.connections.stop();
}

/// Serve one accepted connection on its own thread.
///
/// The request is read on a dedicated thread so a client that stalls mid-request only ties
/// up its own thread, and the accept loop keeps taking connections meanwhile.
fn start_connection(stream: TcpStream, state: &Arc<ServerState>) {
    let Ok(socket) = stream.try_clone() else {
        return;
    };
    let id = match state.connections.admit(socket) {
        Ok(id) => id,
        Err(Admission::Stopped) => return,
        Err(Admission::Limited) => {
            debug!("closing an HTTP connection over the connection limit");
            return;
        }
    };
    let thread_state = Arc::clone(state);
    let spawned = thread::Builder::new()
        .name(format!("http-conn-{id}"))
        .spawn(move || {
            let _guard = ConnectionGuard {
                connections: &thread_state.connections,
                id,
            };
            handle_connection(stream, &thread_state);
        });
    match spawned {
        Ok(join) => state.connections.attach(id, join),
        Err(err) => {
            state.connections.release(id);
            debug!(?err, "could not start an HTTP connection thread");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpStream,
        path::Path,
        thread,
        time::{Duration, Instant},
    };

    struct Response {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl Response {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        }
    }

    fn server_address(handle: &HttpHandle) -> &str {
        handle
            .url
            .strip_prefix("http://")
            .unwrap()
            .split('/')
            .next()
            .unwrap()
    }

    fn get(handle: &HttpHandle, method: &str, path: &str, bearer: Option<&str>) -> Response {
        let address = server_address(handle);
        let host = address
            .rsplit_once(':')
            .map(|(host, _)| host)
            .unwrap_or(address);
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut request =
            format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
        if let Some(token) = bearer {
            request.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        request.push_str("\r\n");
        stream.write_all(request.as_bytes()).unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        let split = raw
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .unwrap();
        let head = String::from_utf8(raw[..split].to_vec()).unwrap();
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let headers = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
            .collect();
        Response {
            status,
            headers,
            body: raw[split + 4..].to_vec(),
        }
    }

    fn serve(root: &Path, route: &str, token: Option<&str>) -> HttpHandle {
        FileServer::serve(HttpConfig {
            root: root.to_path_buf(),
            bind: "127.0.0.1:0".parse().unwrap(),
            route: route.into(),
            token: token.map(Into::into),
            ttl: None,
            max_downloads: None,
        })
        .unwrap()
    }

    #[test]
    fn serves_a_file_under_the_route() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("hello.txt"), b"hello").unwrap();
        let handle = serve(dir.path(), "/dl", None);
        let response = get(&handle, "GET", "/dl/hello.txt", None);
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"hello".to_vec());
        assert_eq!(response.header("content-length"), Some("5"));
        handle.stop();
    }

    #[test]
    fn token_is_required_and_accepted_from_query_or_bearer() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("hello.txt"), b"hello").unwrap();
        let handle = serve(dir.path(), "/dl", Some("s3cret"));
        assert_eq!(get(&handle, "GET", "/dl/hello.txt", None).status, 403);
        assert_eq!(
            get(&handle, "GET", "/dl/hello.txt?token=wrong", None).status,
            403
        );
        assert_eq!(
            get(&handle, "GET", "/dl/hello.txt?token=s3cret", None).status,
            200
        );
        assert_eq!(
            get(&handle, "GET", "/dl/hello.txt", Some("s3cret")).status,
            200
        );
        handle.stop();
    }

    #[test]
    fn traversal_and_outside_symlinks_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("public");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(dir.path().join("secret.txt"), b"secret").unwrap();
        std::fs::write(root.join("ok.txt"), b"ok").unwrap();
        let handle = serve(&root, "/dl", None);
        assert_eq!(get(&handle, "GET", "/dl/ok.txt", None).status, 200);
        assert_eq!(get(&handle, "GET", "/dl/../secret.txt", None).status, 403);
        assert_eq!(
            get(&handle, "GET", "/dl/%2e%2e/secret.txt", None).status,
            403
        );
        assert_eq!(
            get(&handle, "GET", "/dl/%2E%2E/secret.txt", None).status,
            403
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("secret.txt"), root.join("link.txt"))
                .unwrap();
            assert_eq!(get(&handle, "GET", "/dl/link.txt", None).status, 403);
        }
        assert_eq!(get(&handle, "GET", "/dl/", None).status, 404);
        handle.stop();
    }

    #[test]
    fn ttl_expiry_returns_gone() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("hello.txt"), b"hello").unwrap();
        let handle = FileServer::serve(HttpConfig {
            root: dir.path().to_path_buf(),
            bind: "127.0.0.1:0".parse().unwrap(),
            route: "/dl".into(),
            token: None,
            ttl: Some(Duration::from_millis(500)),
            max_downloads: None,
        })
        .unwrap();
        assert_eq!(get(&handle, "GET", "/dl/hello.txt", None).status, 200);
        thread::sleep(Duration::from_millis(650));
        assert_eq!(get(&handle, "GET", "/dl/hello.txt", None).status, 410);
        handle.stop();
    }

    #[test]
    fn head_has_headers_but_no_body() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("hello.txt"), b"hello").unwrap();
        let handle = serve(dir.path(), "/dl", None);
        let response = get(&handle, "HEAD", "/dl/hello.txt", None);
        assert_eq!(response.status, 200);
        assert!(response.body.is_empty());
        assert_eq!(response.header("content-length"), Some("5"));
        handle.stop();
    }

    #[test]
    fn other_methods_are_not_allowed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("hello.txt"), b"hello").unwrap();
        let handle = serve(dir.path(), "/dl", None);
        let response = get(&handle, "POST", "/dl/hello.txt", None);
        assert_eq!(response.status, 405);
        assert_eq!(response.header("allow"), Some("GET, HEAD"));
        handle.stop();
    }

    #[test]
    fn download_budget_returns_gone() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("hello.txt"), b"hello").unwrap();
        let handle = FileServer::serve(HttpConfig {
            root: dir.path().to_path_buf(),
            bind: "127.0.0.1:0".parse().unwrap(),
            route: "/dl".into(),
            token: None,
            ttl: None,
            max_downloads: Some(1),
        })
        .unwrap();
        assert_eq!(get(&handle, "GET", "/dl/hello.txt", None).status, 200);
        assert_eq!(get(&handle, "GET", "/dl/hello.txt", None).status, 410);
        handle.stop();
    }

    #[test]
    fn unknown_routes_and_missing_files_are_not_found() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("hello.txt"), b"hello").unwrap();
        let handle = serve(dir.path(), "/dl", None);
        assert_eq!(get(&handle, "GET", "/dl/missing.txt", None).status, 404);
        assert_eq!(get(&handle, "GET", "/other/hello.txt", None).status, 404);
        assert_eq!(get(&handle, "GET", "/dlx/hello.txt", None).status, 404);
        handle.stop();
    }

    #[test]
    fn a_stalled_client_does_not_block_other_downloads() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("hello.txt"), b"hello").unwrap();
        let handle = serve(dir.path(), "/dl", None);

        // A client that sends half a request and then goes quiet.
        let mut stalled = TcpStream::connect(server_address(&handle)).unwrap();
        stalled
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stalled
            .write_all(b"GET /dl/hello.txt HTTP/1.1\r\nHost: localhost\r\n")
            .unwrap();
        stalled.flush().unwrap();

        // The next client is served while the stalled one is still waiting.
        let started = Instant::now();
        let response = get(&handle, "GET", "/dl/hello.txt", None);
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"hello".to_vec());
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "a stalled client held up the server for {:?}",
            started.elapsed()
        );

        // Stopping the server closes the stalled connection instead of leaving it waiting.
        handle.stop();
        let started = Instant::now();
        let mut rest = Vec::new();
        stalled
            .read_to_end(&mut rest)
            .expect("the stalled connection must be closed");
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "the stalled connection outlived the server by {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn connections_over_the_cap_are_closed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("hello.txt"), b"hello").unwrap();
        let handle = serve(dir.path(), "/dl", None);

        let mut stalled = Vec::new();
        for _ in 0..MAX_CONNECTIONS {
            let mut stream = TcpStream::connect(server_address(&handle)).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream
                .write_all(b"GET /dl/hello.txt HTTP/1.1\r\nHost: localhost\r\n")
                .unwrap();
            stalled.push(stream);
        }

        // One more connection is over the cap, so it is closed instead of served.
        let mut extra = TcpStream::connect(server_address(&handle)).unwrap();
        extra
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut raw = Vec::new();
        extra.read_to_end(&mut raw).unwrap();
        assert!(raw.is_empty(), "the extra connection must be closed");
        handle.stop();
    }

    #[test]
    fn stop_ends_the_accept_loop() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("hello.txt"), b"hello").unwrap();
        let handle = serve(dir.path(), "/dl", None);
        assert_eq!(get(&handle, "GET", "/dl/hello.txt", None).status, 200);
        FileServer::stop(handle.clone());
        let address = handle.url.strip_prefix("http://").unwrap();
        let address = address.split('/').next().unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while TcpStream::connect(address).is_ok() {
            assert!(Instant::now() < deadline, "server never stopped");
            thread::sleep(Duration::from_millis(10));
        }
    }
}
