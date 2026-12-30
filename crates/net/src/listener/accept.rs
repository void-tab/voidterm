use std::io::ErrorKind;

use crossbeam_channel::{Receiver, RecvTimeoutError, TryRecvError, bounded};

use crate::wire::Normalizer;

use super::connection::{reader_loop, writer_loop};
use super::*;

pub(super) fn accept_loop(
    inner: Arc<Inner>,
    listener_id: ListenerId,
    config: ListenerConfig,
    listener: TcpListener,
    stop: Receiver<()>,
) {
    loop {
        match stop.try_recv() {
            Ok(()) | Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {}
        }

        match listener.accept() {
            Ok((stream, peer)) => {
                match start_connection(&inner, listener_id, &config, stream, peer) {
                    Ok(()) => {
                        if config.one_shot {
                            break;
                        }
                    }
                    Err(NetError::Limit) => inner.emit(NetEvent::Error {
                        listener: Some(listener_id),
                        message: format!("connection limit ({}) reached", config.max_connections),
                    }),
                    Err(NetError::Closed) => break,
                    Err(err) => inner.emit(NetEvent::Error {
                        listener: Some(listener_id),
                        message: err.to_string(),
                    }),
                }
            }
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                match stop.recv_timeout(ACCEPT_POLL) {
                    Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {}
                }
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) => {
                inner.emit(NetEvent::Error {
                    listener: Some(listener_id),
                    message: format!("accept error: {err}"),
                });
                break;
            }
        }
    }

    drop(listener);
    inner.mark_listener_stopped(listener_id);
}

fn start_connection(
    inner: &Arc<Inner>,
    listener_id: ListenerId,
    config: &ListenerConfig,
    stream: TcpStream,
    peer: SocketAddr,
) -> Result<(), NetError> {
    stream.set_nodelay(true)?;
    let read_stream = stream.try_clone()?;
    let write_stream = stream.try_clone()?;
    read_stream.set_read_timeout(Some(IO_POLL))?;
    write_stream.set_write_timeout(Some(IO_POLL))?;

    let id = inner.next_connection.fetch_add(1, Ordering::SeqCst);
    let (to_peer_tx, to_peer_rx) = bounded(TO_PEER_CAPACITY);
    let (from_peer_tx, from_peer_rx) = bounded(FROM_PEER_CAPACITY);
    let (close_tx, close_rx) = bounded(1);

    let control = Arc::new(ConnectionControl::new(id, close_tx.clone()));
    let handle = ConnectionHandle {
        id,
        listener: listener_id,
        peer,
        wire: config.wire,
        to_peer: to_peer_tx,
        from_peer: from_peer_rx.clone(),
        close: close_tx,
    };

    inner.register_connection(
        listener_id,
        config.max_connections,
        handle,
        Arc::clone(&control),
        stream,
    )?;

    inner.emit(NetEvent::Accepted {
        listener: listener_id,
        connection: id,
        peer,
        wire: config.wire,
    });

    let writer = {
        let inner = Arc::clone(inner);
        let control = Arc::clone(&control);
        let close_rx = close_rx.clone();
        let idle_timeout = config.idle_timeout;
        thread::Builder::new()
            .name(format!("net-write-{id}"))
            .spawn(move || {
                writer_loop(
                    inner,
                    control,
                    write_stream,
                    to_peer_rx,
                    close_rx,
                    idle_timeout,
                )
            })
    };

    if let Err(err) = writer {
        abort_connection(inner, &control, "could not start the writer thread");
        return Err(NetError::Io(err));
    }

    let normalizer = Normalizer::new(config.wire);
    let reader = {
        let inner = Arc::clone(inner);
        let control = Arc::clone(&control);
        let idle_timeout = config.idle_timeout;
        thread::Builder::new()
            .name(format!("net-read-{id}"))
            .spawn(move || {
                reader_loop(
                    inner,
                    control,
                    read_stream,
                    normalizer,
                    from_peer_tx,
                    close_rx,
                    idle_timeout,
                )
            })
    };

    if let Err(err) = reader {
        abort_connection(inner, &control, "could not start the reader thread");
        return Err(NetError::Io(err));
    }

    Ok(())
}

/// Remove a connection whose threads never started and report it as closed.
fn abort_connection(inner: &Inner, control: &ConnectionControl, reason: &str) {
    control.shutdown.store(true, Ordering::SeqCst);
    let _ = control.close_tx.try_send(());
    if control.closed.swap(true, Ordering::SeqCst) {
        return;
    }
    inner.remove_connection(control.id);
    inner.emit(NetEvent::Closed {
        connection: control.id,
        reason: reason.to_string(),
    });
}
