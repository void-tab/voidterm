//! End-to-end tests through a real daemon, client and (where possible) the agent binary.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use remote::{
    AgentClient, Daemon, DaemonConfig, DaemonHandle,
    protocol::{
        self, CHUNK_SIZE, ErrorCode, FsChanged, OpenRequest, SHUTDOWN, TreeScanRequest, decode_ok,
        read_frame,
    },
};

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    socket: PathBuf,
    agent: AgentClient,
    handle: DaemonHandle,
    thread: Option<thread::JoinHandle<()>>,
}

impl Fixture {
    fn start(config: DaemonConfig) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("work");
        std::fs::create_dir_all(&root).expect("project root");
        let socket = dir.path().join("agent.sock");
        let daemon = Daemon::bind(&socket, config).expect("bind daemon");
        let handle = daemon.handle();
        let thread = thread::spawn(move || {
            let _ = daemon.run();
        });
        let agent = AgentClient::connect_socket(&socket).expect("connect client");
        Self {
            _dir: dir,
            root,
            socket,
            agent,
            handle,
            thread: Some(thread),
        }
    }

    fn root(&self) -> &Path {
        &self.root
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.agent.close();
        self.handle.shutdown();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn chunked_writes_reads_conflicts_and_no_overwrite_mutations() {
    let fixture = Fixture::start(DaemonConfig::default());
    let rpc = fixture.agent.rpc();
    let root = fixture.root();
    let big_path = path_text(&root.join("big.bin"));
    let big: Vec<u8> = (0..(CHUNK_SIZE * 2 + 137))
        .map(|index| (index % 251) as u8)
        .collect();

    // A large write crosses several chunks; the read returns the exact bytes.
    let etag = rpc
        .write_file_conditional(&big_path, &big, None, true, false)
        .expect("create write");
    let (read, read_etag) = rpc.read_file_info(&big_path).expect("read back");
    assert_eq!(read, big);
    assert_eq!(read_etag, etag);

    // create_only refuses an existing destination and carries its etag.
    let exists = rpc
        .write_file_conditional(&big_path, b"x", None, true, false)
        .expect_err("existing destination must conflict");
    assert_eq!(exists.code, ErrorCode::Conflict);
    assert_eq!(exists.etag, Some(etag));

    // A stale base etag conflicts; the current base writes and advances the etag.
    let stale = remote::protocol::Etag([0x11; 32]);
    let conflict = rpc
        .write_file_conditional(&big_path, b"stale", Some(stale), false, false)
        .expect_err("stale base must conflict");
    assert_eq!(conflict.code, ErrorCode::Conflict);
    assert_eq!(conflict.etag, Some(etag));
    let updated = rpc
        .write_file_conditional(&big_path, b"updated", Some(etag), false, true)
        .expect("conditional update");
    assert_ne!(updated, etag);
    let (read, current) = rpc.read_file_info(&big_path).expect("read updated");
    assert_eq!(read, b"updated");
    assert_eq!(current, updated);

    // Mutations: mkdir, copy/rename without overwrite, and recursive copy/remove.
    let folder = root.join("folder");
    let folder_text = path_text(&folder);
    rpc.mkdir(&folder_text).expect("mkdir");
    let nested = path_text(&root.join("folder/nested.txt"));
    rpc.write_file_conditional(&nested, b"nested", None, true, false)
        .expect("write nested");
    let copy = path_text(&root.join("folder-copy"));
    rpc.copy_path(&folder_text, &copy).expect("copy directory");
    assert_eq!(
        std::fs::read_to_string(root.join("folder-copy/nested.txt")).expect("copied file"),
        "nested"
    );
    let copy_again = rpc
        .copy_path(&folder_text, &copy)
        .expect_err("copy must not overwrite");
    assert_eq!(copy_again.code, ErrorCode::AlreadyExists);
    let renamed = path_text(&root.join("folder-renamed"));
    rpc.rename_path(&copy, &renamed).expect("rename directory");
    assert!(root.join("folder-renamed/nested.txt").exists());
    let rename_again = rpc
        .rename_path(&folder_text, &renamed)
        .expect_err("rename must not overwrite");
    assert_eq!(rename_again.code, ErrorCode::AlreadyExists);
    rpc.remove_path(&renamed).expect("remove recursively");
    assert!(!root.join("folder-renamed").exists());
    rpc.remove_path(&folder_text).expect("remove original");
    assert!(!folder.exists());
    rpc.remove_path(&big_path).expect("remove file");
    assert!(!root.join("big.bin").exists());
}

#[test]
fn tree_scan_search_watch_and_git_state_run_on_the_daemon() {
    let fixture = Fixture::start(DaemonConfig::default());
    let rpc = fixture.agent.rpc();
    let root = fixture.root();
    let root_text = path_text(root);
    std::fs::create_dir_all(root.join("src")).expect("src");
    std::fs::create_dir_all(root.join("ignored")).expect("ignored");
    std::fs::write(root.join(".gitignore"), "ignored/\n").expect("gitignore");
    std::fs::write(root.join("src/main.rs"), "fn needle() {}\n").expect("source");
    std::fs::write(root.join("src/data.bin"), b"a\0b").expect("binary");
    std::fs::write(root.join("ignored/secret.txt"), "needle\n").expect("ignored file");

    let rows = rpc
        .tree_scan(TreeScanRequest {
            root: root_text.clone(),
            expanded: vec![path_text(&root.join("src"))],
            include_hidden: false,
            include_ignored: false,
            filter: String::new(),
        })
        .expect("tree scan");
    let names: Vec<(&str, bool)> = rows
        .iter()
        .map(|row| (row.name.as_str(), row.is_binary))
        .collect();
    assert_eq!(
        names,
        vec![("src", false), ("data.bin", true), ("main.rs", false),]
    );

    let outcome = rpc.search(&root_text, "needle", 50).expect("remote search");
    assert_eq!(outcome.hits.len(), 1);
    assert_eq!(outcome.hits[0].path, root.join("src/main.rs"));
    assert_eq!(outcome.hits[0].line, 1);

    // Watch the root and see a filesystem event for a newly created file.
    let watch = rpc.watch(&root_text, true).expect("watch");
    std::fs::write(root.join("watched.txt"), "changed\n").expect("watch target");
    let changed: FsChanged = watch
        .events
        .recv_timeout(Duration::from_secs(3))
        .expect("fs change event");
    assert!(
        changed
            .paths
            .iter()
            .any(|path| path.ends_with("watched.txt")),
        "the event did not mention the new file: {changed:?}"
    );
    rpc.unwatch(watch.watch_id).expect("unwatch");

    // Git state comes from the daemon's working tree, not the client's.
    let status = Command::new("git")
        .args(["-C", &root_text, "init", "-q"])
        .status()
        .expect("run git init");
    assert!(status.success(), "git init failed");
    let info = rpc.git_info(&root_text, true).expect("git info");
    assert!(
        info.branch.is_some(),
        "a fresh repository has a branch: {info:?}"
    );
    assert!(
        info.changes
            .iter()
            .any(|(path, change)| path.ends_with("src/main.rs")
                && *change == workspace_fs::FileChange::Untracked),
        "the untracked source file is missing from {info:?}"
    );
    let stat = rpc.git_info(&root_text, false).expect("cached git info");
    assert_eq!(stat.changes.len(), info.changes.len());
}

#[test]
fn multiple_clients_route_requests_and_ptys_independently() {
    let fixture = Fixture::start(DaemonConfig::default());
    let second = AgentClient::connect_socket(&fixture.socket).expect("second client");
    let first_rpc = fixture.agent.rpc();
    let second_rpc = second.rpc();
    let root = fixture.root();
    let file = path_text(&root.join("shared.txt"));
    first_rpc
        .write_file_conditional(&file, b"hello", None, true, false)
        .expect("first write");
    assert_eq!(second_rpc.read_file(&file).expect("second read"), b"hello");
    assert_eq!(first_rpc.ping(b"one").expect("first ping"), b"one".to_vec());
    assert_eq!(
        second_rpc.ping(b"two").expect("second ping"),
        b"two".to_vec()
    );

    let request = |cols: u16| OpenRequest {
        rows: 24,
        cols,
        cwd: path_text(root),
        origin_token: String::new(),
        env: Vec::new(),
    };
    let first_pane = fixture.agent.rpc().open_pane_with(request(80));
    let second_pane = second.rpc().open_pane_with(request(90));
    first_pane
        .to_peer
        .send(b"echo FIRST_PANE_MARKER_7\r".to_vec())
        .expect("first input");
    second_pane
        .to_peer
        .send(b"echo SECOND_PANE_MARKER_9\r".to_vec())
        .expect("second input");
    let first_output = collect_until(&first_pane.from_peer, b"FIRST_PANE_MARKER_7");
    let second_output = collect_until(&second_pane.from_peer, b"SECOND_PANE_MARKER_9");
    assert!(
        !first_output
            .windows(19)
            .any(|window| window == b"SECOND_PANE_MARKER_9"),
        "the first pane saw the second pane's output"
    );
    assert!(
        !second_output
            .windows(18)
            .any(|window| window == b"FIRST_PANE_MARKER_7"),
        "the second pane saw the first pane's output"
    );
    let _ = first_pane.to_peer.send(b"exit\r".to_vec());
    let _ = second_pane.to_peer.send(b"exit\r".to_vec());
    drop(first_pane);
    drop(second_pane);
    drop(first_rpc);
    drop(second_rpc);
    drop(second);
}

fn collect_until(from_peer: &crossbeam_channel::Receiver<Vec<u8>>, needle: &[u8]) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut output = Vec::new();
    while Instant::now() < deadline {
        match from_peer.recv_timeout(Duration::from_millis(50)) {
            Ok(bytes) => {
                output.extend_from_slice(&bytes);
                if output.windows(needle.len()).any(|window| window == needle) {
                    return output;
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
    }
    panic!(
        "did not receive {:?}; got {:?}",
        String::from_utf8_lossy(needle),
        String::from_utf8_lossy(&output)
    );
}

#[test]
fn a_daemon_with_no_clients_or_sessions_exits_after_the_idle_window() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("idle.sock");
    let daemon = Daemon::bind(
        &socket,
        DaemonConfig {
            idle_exit: Duration::from_millis(120),
            ..DaemonConfig::default()
        },
    )
    .expect("bind");
    let (done_tx, done_rx) = mpsc::channel();
    let thread = thread::spawn(move || {
        let _ = done_tx.send(daemon.run());
    });
    let result = done_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("the daemon did not exit after its idle window");
    assert!(result.is_ok(), "the idle daemon failed: {result:?}");
    let _ = thread.join();
    assert!(!socket.exists(), "the daemon left its socket behind");
}

#[test]
fn the_proxy_spawns_a_daemon_over_stdio_and_shutdown_cleans_up() {
    let dir = tempfile::tempdir().expect("tempdir");
    let runtime = dir.path().join("run");
    let state = dir.path().join("state");
    let mut child = Command::new(env!("CARGO_BIN_EXE_voidterm-agent"))
        .args(["agent", "connect"])
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("XDG_STATE_HOME", &state)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn agent connect");
    let mut stdin = child.stdin.take().expect("child stdin");
    let mut stdout = std::io::BufReader::new(child.stdout.take().expect("child stdout"));
    let hello = read_frame(&mut stdout)
        .expect("read hello")
        .expect("hello frame");
    assert_eq!(hello.kind, protocol::HELLO);
    let hello = protocol::Hello::decode(&hello.payload).expect("decode hello");
    assert_eq!(hello.major, protocol::PROTOCOL_MAJOR);
    protocol::write_frame(&mut stdin, SHUTDOWN, 1, &[]).expect("send shutdown");
    stdin.flush().expect("flush shutdown");
    let reply = read_frame(&mut stdout)
        .expect("read shutdown reply")
        .expect("shutdown reply");
    assert_eq!(reply.kind, protocol::OK);
    assert_eq!(decode_ok(&reply.payload).expect("ok payload"), None);
    drop(stdin);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.try_wait().expect("try wait") {
            assert!(status.success(), "agent connect exited with {status}");
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("agent connect did not exit after daemon shutdown");
        }
        thread::sleep(Duration::from_millis(20));
    }
    let socket = runtime
        .join("voidterm")
        .join(remote::paths::socket_file_name());
    let deadline = Instant::now() + Duration::from_secs(2);
    while socket.exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(!socket.exists(), "the daemon socket was not removed");
}
