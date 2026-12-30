use std::{
    io::{Read, Write},
    net::TcpStream,
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, bounded};

use super::ListenerService;
use crate::{ListenerConfig, ListenerState, NetEvent};

const WAIT: Duration = Duration::from_secs(3);

fn wait_for(
    events: &Receiver<NetEvent>,
    deadline: Duration,
    mut matches: impl FnMut(&NetEvent) -> bool,
) -> NetEvent {
    let end = Instant::now() + deadline;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "timed out waiting for a net event");
        match events.recv_timeout(left) {
            Ok(event) => {
                if matches(&event) {
                    return event;
                }
            }
            Err(_) => panic!("timed out waiting for a net event"),
        }
    }
}

fn start_on_ephemeral(
    service: &ListenerService,
    events: &Receiver<NetEvent>,
) -> (u64, std::net::SocketAddr) {
    let id = service
        .start(ListenerConfig::new("127.0.0.1:0".parse().unwrap()))
        .unwrap();
    let event = wait_for(
        events,
        WAIT,
        |event| matches!(event, NetEvent::ListenerStarted { id: started, .. } if *started == id),
    );
    match event {
        NetEvent::ListenerStarted { bind, .. } => (id, bind),
        _ => unreachable!(),
    }
}

#[test]
fn accepts_a_connection_and_moves_bytes_both_ways() {
    let (tx, events) = bounded(1024);
    let service = ListenerService::new(tx);
    let (listener, bind) = start_on_ephemeral(&service, &events);

    let mut client = TcpStream::connect(bind).unwrap();
    client.set_read_timeout(Some(WAIT)).unwrap();

    let accepted = wait_for(
        &events,
        WAIT,
        |event| matches!(event, NetEvent::Accepted { listener: id, .. } if *id == listener),
    );
    let connection = match accepted {
        NetEvent::Accepted { connection, .. } => connection,
        _ => unreachable!(),
    };

    let handle = service.connection(connection).expect("connection handle");

    client.write_all(b"hello\n").unwrap();
    client.flush().unwrap();
    let mut inbound = Vec::new();
    while inbound.len() < b"hello\r\n".len() {
        inbound.extend(handle.from_peer.recv_timeout(WAIT).unwrap());
    }
    assert_eq!(inbound, b"hello\r\n");

    handle.to_peer.send(b"pong\n".to_vec()).unwrap();
    let mut outbound = [0u8; 5];
    client.read_exact(&mut outbound).unwrap();
    assert_eq!(&outbound, b"pong\n");

    let listed = service.list();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, listener);
    assert_eq!(listed[0].connections, 1);
    assert_eq!(listed[0].state, ListenerState::Listening);
}

#[test]
fn rejects_connections_past_the_limit() {
    let (tx, events) = bounded(1024);
    let service = ListenerService::new(tx);
    let mut config = ListenerConfig::new("127.0.0.1:0".parse().unwrap());
    config.max_connections = 1;
    let listener = service.start(config).unwrap();
    let bind = match wait_for(
        &events,
        WAIT,
        |event| matches!(event, NetEvent::ListenerStarted { id, .. } if *id == listener),
    ) {
        NetEvent::ListenerStarted { bind, .. } => bind,
        _ => unreachable!(),
    };

    let _first = TcpStream::connect(bind).unwrap();
    wait_for(
        &events,
        WAIT,
        |event| matches!(event, NetEvent::Accepted { listener: id, .. } if *id == listener),
    );

    let mut second = TcpStream::connect(bind).unwrap();
    second.set_read_timeout(Some(WAIT)).unwrap();
    wait_for(
        &events,
        WAIT,
        |event| matches!(event, NetEvent::Error { listener: Some(id), message } if *id == listener && message.contains("limit")),
    );

    let mut byte = [0u8; 1];
    match second.read(&mut byte) {
        Ok(0) => {}
        Ok(read) => panic!("second connection should be closed, read {read} byte(s)"),
        Err(err) => assert!(
            matches!(
                err.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
            ),
            "second connection should be closed, got {err:?}"
        ),
    }
}

#[test]
fn one_shot_listener_stops_after_the_first_connection() {
    let (tx, events) = bounded(1024);
    let service = ListenerService::new(tx);
    let mut config = ListenerConfig::new("127.0.0.1:0".parse().unwrap());
    config.one_shot = true;
    let listener = service.start(config).unwrap();
    let bind = match wait_for(
        &events,
        WAIT,
        |event| matches!(event, NetEvent::ListenerStarted { id, .. } if *id == listener),
    ) {
        NetEvent::ListenerStarted { bind, .. } => bind,
        _ => unreachable!(),
    };

    let _client = TcpStream::connect(bind).unwrap();
    wait_for(
        &events,
        WAIT,
        |event| matches!(event, NetEvent::Accepted { listener: id, .. } if *id == listener),
    );
    wait_for(
        &events,
        WAIT,
        |event| matches!(event, NetEvent::ListenerStopped { id } if *id == listener),
    );

    let listed = service.list();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].state, ListenerState::Stopped);
    assert_eq!(listed[0].connections, 1);
}

#[test]
fn idle_timeout_closes_a_quiet_connection() {
    let (tx, events) = bounded(1024);
    let service = ListenerService::new(tx);
    let mut config = ListenerConfig::new("127.0.0.1:0".parse().unwrap());
    config.idle_timeout = Some(Duration::from_millis(80));
    let listener = service.start(config).unwrap();
    let bind = match wait_for(
        &events,
        WAIT,
        |event| matches!(event, NetEvent::ListenerStarted { id, .. } if *id == listener),
    ) {
        NetEvent::ListenerStarted { bind, .. } => bind,
        _ => unreachable!(),
    };

    let _client = TcpStream::connect(bind).unwrap();
    let accepted = wait_for(
        &events,
        WAIT,
        |event| matches!(event, NetEvent::Accepted { listener: id, .. } if *id == listener),
    );
    let connection = match accepted {
        NetEvent::Accepted { connection, .. } => connection,
        _ => unreachable!(),
    };

    let closed = wait_for(
        &events,
        WAIT,
        |event| matches!(event, NetEvent::Closed { connection: id, .. } if *id == connection),
    );
    match closed {
        NetEvent::Closed { reason, .. } => {
            assert!(reason.contains("idle"), "unexpected close reason: {reason}")
        }
        _ => unreachable!(),
    }
}

#[test]
fn close_reports_the_connection_and_removes_it() {
    let (tx, events) = bounded(1024);
    let service = ListenerService::new(tx);
    let (_listener, bind) = start_on_ephemeral(&service, &events);

    let _client = TcpStream::connect(bind).unwrap();
    let accepted = wait_for(&events, WAIT, |event| {
        matches!(event, NetEvent::Accepted { .. })
    });
    let connection = match accepted {
        NetEvent::Accepted { connection, .. } => connection,
        _ => unreachable!(),
    };

    service.close(connection);
    let closed = wait_for(
        &events,
        WAIT,
        |event| matches!(event, NetEvent::Closed { connection: id, .. } if *id == connection),
    );
    match closed {
        NetEvent::Closed { reason, .. } => assert!(reason.contains("user"), "{reason}"),
        _ => unreachable!(),
    }

    assert!(service.connection(connection).is_none());
    assert_eq!(service.list()[0].connections, 0);
}
