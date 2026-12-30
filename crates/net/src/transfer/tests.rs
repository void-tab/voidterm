use super::base64::{base64_decode, base64_encode};
use super::frame::{hex, marker_lines, shell_quote};
use super::*;
use crossbeam_channel::{Receiver, bounded};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
struct MemoryIo {
    state: Arc<Mutex<MemoryState>>,
}

#[derive(Default)]
struct MemoryState {
    writes: Vec<Vec<u8>>,
    reads: VecDeque<ReadStep>,
    gate: Option<Receiver<()>>,
}

enum ReadStep {
    Data(Vec<u8>),
    Empty,
}

impl MemoryIo {
    fn new() -> Self {
        Self::default()
    }

    fn push(&self, data: impl Into<Vec<u8>>) {
        self.state
            .lock()
            .unwrap()
            .reads
            .push_back(ReadStep::Data(data.into()));
    }

    fn push_empty(&self) {
        self.state.lock().unwrap().reads.push_back(ReadStep::Empty);
    }

    fn set_gate(&self, rx: Receiver<()>) {
        self.state.lock().unwrap().gate = Some(rx);
    }

    fn writes(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap()
            .writes
            .iter()
            .map(|write| String::from_utf8_lossy(write).into_owned())
            .collect()
    }

    fn writes_text(&self) -> String {
        self.writes().join("")
    }

    fn has_write_containing(&self, needle: &str) -> bool {
        self.writes_text().contains(needle)
    }
}

impl TransferIo for MemoryIo {
    fn write(&mut self, bytes: &[u8]) -> Result<(), NetError> {
        self.state.lock().unwrap().writes.push(bytes.to_vec());
        Ok(())
    }

    fn read(&mut self, timeout: Duration) -> Result<Vec<u8>, NetError> {
        let gate = self.state.lock().unwrap().gate.take();
        if let Some(gate) = gate {
            let _ = gate.recv_timeout(timeout);
        }
        let step = self.state.lock().unwrap().reads.pop_front();
        match step {
            Some(ReadStep::Data(data)) => Ok(data),
            Some(ReadStep::Empty) => Ok(Vec::new()),
            None => Err(NetError::Transfer("read timeout".into())),
        }
    }
}

fn config(nonce: &str) -> TransferConfig {
    TransferConfig {
        chunk: 4,
        nonce: nonce.into(),
        verify: true,
        max_bytes: 0,
    }
}

fn frame(nonce: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = format!("prompt$ noise\r\n__VT_BEGIN_{nonce}__\r\n").into_bytes();
    out.extend_from_slice(payload);
    out.extend_from_slice(format!("\r\n__VT_END_{nonce}__\r\n").as_bytes());
    out
}

fn wait_terminal(rx: &Receiver<TransferEvent>, id: TransferId) -> TransferEvent {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let event = rx.recv_timeout(remaining).expect("transfer event");
        match &event {
            TransferEvent::Progress { transfer, .. } if *transfer == id => continue,
            TransferEvent::Completed { transfer, .. } if *transfer == id => return event,
            TransferEvent::Failed { transfer, .. } if *transfer == id => return event,
            _ => continue,
        }
    }
}

fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

#[test]
fn oversized_or_zero_chunk_configuration_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.bin");
    std::fs::write(&source, b"data").unwrap();
    let (tx, _rx) = bounded(4);
    let service = TransferService::new(tx);
    for chunk in [0, MAX_CHUNK + 1, usize::MAX] {
        let mut cfg = config("badchunk");
        cfg.chunk = chunk;
        let error = service
            .upload(&source, "remote.bin", MemoryIo::new(), cfg)
            .expect_err("invalid chunk must be rejected before spawning a worker");
        assert!(
            matches!(error, NetError::Invalid(_)),
            "chunk {chunk} gave {error:?}"
        );
    }
}

#[test]
fn upload_download_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.bin");
    let dest = dir.path().join("dest.bin");
    let data = b"the quick brown fox jumps over the lazy dog";
    std::fs::write(&source, data).unwrap();

    let (tx, rx) = bounded(64);
    let service = TransferService::new(tx);
    let io = MemoryIo::new();
    io.push(frame(
        "up1",
        format!("{}  {}\n", sha256(data), source.display()).as_bytes(),
    ));
    let id = service
        .upload(&source, "remote.bin", io.clone(), config("up1"))
        .unwrap();
    match wait_terminal(&rx, id) {
        TransferEvent::Completed {
            path, sha256: got, ..
        } => {
            assert_eq!(path, source.display().to_string());
            assert_eq!(got, sha256(data));
        }
        other => panic!("expected completion, got {other:?}"),
    }
    assert!(io.has_write_containing("base64 -d"));
    assert!(io.has_write_containing("rm -f"));
    let first_chunk = base64_encode(&data[..4]);
    assert!(io.writes_text().contains(&first_chunk));

    let io = MemoryIo::new();
    io.push(frame("down1", base64_encode(data).as_bytes()));
    let id = service
        .download("remote.bin", &dest, io.clone(), config("down1"))
        .unwrap();
    match wait_terminal(&rx, id) {
        TransferEvent::Completed {
            sha256: got, path, ..
        } => {
            assert_eq!(path, dest.display().to_string());
            assert_eq!(got, sha256(data));
        }
        other => panic!("expected completion, got {other:?}"),
    }
    assert_eq!(std::fs::read(&dest).unwrap(), data.to_vec());
    assert!(io.has_write_containing("base64 -w0"));
    let listed = service.list();
    assert_eq!(listed.len(), 2);
    assert!(
        listed
            .iter()
            .all(|info| info.state == TransferState::Completed)
    );
}

#[test]
fn prompt_noise_crlf_and_echoed_marker_are_discarded() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("out.bin");
    let data = b"payload with \x00 binary bytes";
    let encoded = base64_encode(data);
    let (tx, rx) = bounded(32);
    let service = TransferService::new(tx);
    let io = MemoryIo::new();
    let noisy = format!(
        "MOTD line\r\nuser@host:~$ printf '%s\\n' '__VT_BEGIN_n1__'\r\n\
         MOTD again\r\n__VT_BEGIN_n1__\r\n\
         {}\r\n{}\r\n__VT_END_n1__\r\nxxxxxxxx",
        &encoded[..8],
        &encoded[8..]
    );
    io.push(noisy.into_bytes());
    let id = service
        .download("remote file.bin", &dest, io.clone(), config("n1"))
        .unwrap();
    match wait_terminal(&rx, id) {
        TransferEvent::Completed { sha256: got, .. } => assert_eq!(got, sha256(data)),
        other => panic!("expected completion, got {other:?}"),
    }
    assert_eq!(std::fs::read(&dest).unwrap(), data.to_vec());
    assert!(io.writes_text().contains("'remote file.bin'"));
}

#[test]
fn upload_hash_mismatch_fails_and_keeps_temp() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.bin");
    std::fs::write(&source, b"contents").unwrap();
    let (tx, rx) = bounded(32);
    let service = TransferService::new(tx);
    let io = MemoryIo::new();
    io.push(frame(
        "m1",
        format!("{}  remote\n", "0".repeat(64)).as_bytes(),
    ));
    let id = service
        .upload(&source, "remote.bin", io.clone(), config("m1"))
        .unwrap();
    match wait_terminal(&rx, id) {
        TransferEvent::Failed { error, .. } => {
            assert!(error.contains("hash mismatch"), "{error}");
            assert!(error.contains(".vt_up_m1"), "{error}");
        }
        other => panic!("expected failure, got {other:?}"),
    }
    assert!(!io.has_write_containing("rm -f"));
    assert_eq!(service.list()[0].state, TransferState::Failed);
}

#[test]
fn missing_end_times_out() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("out.bin");
    let (tx, rx) = bounded(32);
    let service = TransferService::new(tx);
    let io = MemoryIo::new();
    io.push(b"__VT_BEGIN_t1__\r\nQUJD\r\n".to_vec());
    io.push_empty();
    let id = service
        .download("remote.bin", &dest, io, config("t1"))
        .unwrap();
    match wait_terminal(&rx, id) {
        TransferEvent::Failed { error, .. } => assert!(error.contains("END"), "{error}"),
        other => panic!("expected failure, got {other:?}"),
    }
    assert!(!dest.exists());
}

#[test]
fn oversized_download_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("out.bin");
    let data = vec![0x41u8; 32];
    let (tx, rx) = bounded(32);
    let service = TransferService::new(tx);
    let io = MemoryIo::new();
    io.push(frame("big", base64_encode(&data).as_bytes()));
    let mut cfg = config("big");
    cfg.max_bytes = 8;
    let id = service.download("remote.bin", &dest, io, cfg).unwrap();
    match wait_terminal(&rx, id) {
        TransferEvent::Failed { error, .. } => assert!(error.contains("limit"), "{error}"),
        other => panic!("expected failure, got {other:?}"),
    }
    assert!(!dest.exists());
}

#[test]
fn oversized_upload_is_rejected_before_starting() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.bin");
    std::fs::write(&source, [0u8; 16]).unwrap();
    let (tx, rx) = bounded(8);
    let service = TransferService::new(tx);
    let mut cfg = config("too-big");
    cfg.max_bytes = 4;
    let error = service
        .upload(&source, "remote.bin", MemoryIo::new(), cfg)
        .unwrap_err();
    assert!(matches!(error, NetError::Transfer(_)));
    assert!(service.list().is_empty());
    drop(rx);
}

#[test]
fn cancel_stops_a_blocked_transfer() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.bin");
    std::fs::write(&source, b"some data to upload").unwrap();
    let (tx, rx) = bounded(32);
    let service = TransferService::new(tx);
    let io = MemoryIo::new();
    let (gate_tx, gate_rx) = bounded(1);
    io.set_gate(gate_rx);
    let id = service
        .upload(&source, "remote.bin", io.clone(), config("c1"))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !io.has_write_containing("base64 -d") {
        assert!(Instant::now() < deadline, "worker never blocked");
        thread::sleep(Duration::from_millis(5));
    }
    service.cancel(id);
    gate_tx.send(()).unwrap();
    match wait_terminal(&rx, id) {
        TransferEvent::Failed { error, .. } => assert_eq!(error, "cancelled"),
        other => panic!("expected failure, got {other:?}"),
    }
    assert_eq!(service.list()[0].state, TransferState::Cancelled);
    assert!(!io.has_write_containing("rm -f"));
}

#[test]
fn base64_round_trips_every_length() {
    for len in 0..64 {
        let data: Vec<u8> = (0..len).map(|value| value as u8).collect();
        let encoded = base64_encode(&data);
        assert_eq!(base64_decode(encoded.as_bytes()).unwrap(), data);
    }
}

#[test]
fn shell_quote_escapes_single_quotes() {
    assert_eq!(shell_quote("a'b"), "'a'\\''b'");
}

#[test]
fn marker_search_is_line_anchored() {
    let buffer = b"x __VT_BEGIN_a__\r\n__VT_BEGIN_a__\r\n__VT_END_a__\r\n";
    let begins = marker_lines(buffer, b"__VT_BEGIN_a__");
    assert_eq!(begins.len(), 1);
    assert_eq!(begins[0].0, 18);
    let ends = marker_lines(buffer, b"__VT_END_a__");
    assert_eq!(ends.len(), 1);
    assert!(buffer[begins[0].1..ends[0].0].is_empty());
}

#[test]
fn markers_split_across_reads_are_framed() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("split.bin");
    let data = b"split marker payload";
    let encoded = base64_encode(data);
    let (tx, rx) = bounded(32);
    let service = TransferService::new(tx);
    let io = MemoryIo::new();
    io.push(b"noise\r\n__VT_BEG".to_vec());
    io.push(b"IN_s1__\r".to_vec());
    io.push(format!("\n{encoded}\r\n__VT_EN").into_bytes());
    io.push(b"D_s1__\r\n".to_vec());
    let id = service
        .download("remote.bin", &dest, io, config("s1"))
        .unwrap();
    match wait_terminal(&rx, id) {
        TransferEvent::Completed { sha256: got, .. } => assert_eq!(got, sha256(data)),
        other => panic!("expected completion, got {other:?}"),
    }
    assert_eq!(std::fs::read(&dest).unwrap(), data.to_vec());
}

#[test]
fn end_marker_without_trailing_newline_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("no-newline.bin");
    let data = b"ABC";
    let (tx, rx) = bounded(32);
    let service = TransferService::new(tx);
    let io = MemoryIo::new();
    io.push(b"__VT_BEGIN_n2__\r\nQUJD\r\n__VT_EN".to_vec());
    io.push(b"D_n2__".to_vec());
    let id = service
        .download("remote.bin", &dest, io, config("n2"))
        .unwrap();
    match wait_terminal(&rx, id) {
        TransferEvent::Completed { sha256: got, .. } => assert_eq!(got, sha256(data)),
        other => panic!("expected completion, got {other:?}"),
    }
    assert_eq!(std::fs::read(&dest).unwrap(), data.to_vec());
}
