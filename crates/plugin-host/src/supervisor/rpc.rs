//! JSON-RPC framing: host requests, responses, and the reader/worker threads.

use std::{
    io,
    process::ChildStdout,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use crossbeam_channel::{RecvTimeoutError, bounded};

use plugin::protocol::{Id, Message, Notification as RpcNotification, Request, Response, RpcError};

use super::queue::Queue;
use super::{HostInner, Inbound, Pending, READER_DRAIN_TIMEOUT, Running, lock};

impl HostInner {
    /// Send a host → plugin request and wait for the matching response.
    pub(super) fn request_on(
        &self,
        running: &Arc<Running>,
        method: &str,
        params: serde_json::Value,
        timeout: Duration,
    ) -> Result<serde_json::Value, RpcError> {
        let rpc_id = Id::Number(self.next_id.fetch_add(1, Ordering::SeqCst));
        let (sender, receiver) = bounded(1);
        lock(&self.pending).insert(
            rpc_id.clone(),
            Pending {
                plugin: running.id.as_str().to_owned(),
                generation: running.generation,
                sender,
            },
        );

        let request = Request::new(rpc_id.clone(), method).with_params(params);
        let bytes = match plugin::protocol::encode_message(&Message::Request(request)) {
            Ok(bytes) => bytes,
            Err(error) => {
                lock(&self.pending).remove(&rpc_id);
                return Err(RpcError::internal(format!(
                    "could not encode `{method}`: {error}"
                )));
            }
        };
        if running.outbox.try_push(bytes.len(), bytes).is_err() {
            lock(&self.pending).remove(&rpc_id);
            self.kill_unresponsive(running, "plugin is not reading its input");
            return Err(RpcError::internal(format!(
                "plugin `{}` is not reading its input",
                running.id
            )));
        }

        match receiver.recv_timeout(timeout) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => {
                lock(&self.pending).remove(&rpc_id);
                Err(RpcError::timeout(method))
            }
            Err(RecvTimeoutError::Disconnected) => {
                lock(&self.pending).remove(&rpc_id);
                Err(RpcError::internal("plugin connection closed"))
            }
        }
    }

    /// Queue a JSON-RPC notification on the plugin's stdin.
    pub(super) fn notify_running(
        &self,
        running: &Arc<Running>,
        method: &str,
        params: serde_json::Value,
    ) -> io::Result<()> {
        let notification = RpcNotification::new(method).with_params(params);
        let bytes = plugin::protocol::encode_message(&Message::Notification(notification))
            .map_err(|error| io::Error::other(error.to_string()))?;
        match running.outbox.try_push(bytes.len(), bytes) {
            Ok(()) => Ok(()),
            Err(_) => {
                self.kill_unresponsive(running, "plugin is not reading its input");
                Err(io::Error::other("plugin is not reading its input"))
            }
        }
    }

    fn write_response(&self, running: &Arc<Running>, response: Response) {
        let bytes = match plugin::protocol::encode_message(&Message::Response(response)) {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::debug!(
                    plugin = %running.id,
                    %error,
                    "plugin host: could not encode response"
                );
                return;
            }
        };
        if running.outbox.try_push(bytes.len(), bytes).is_err() {
            self.kill_unresponsive(running, "plugin is not reading its input");
        }
    }

    /// Resolve `response` only when it belongs to `running`; a response for another
    /// plugin's pending request is ignored so plugins cannot forge each other's results.
    fn handle_response(&self, running: &Arc<Running>, response: Response) {
        let pending = {
            let mut pending = lock(&self.pending);
            let Some(entry) = pending.get(&response.id) else {
                tracing::debug!(id = ?response.id, "plugin host: response without a pending request");
                return;
            };
            if entry.plugin != running.id.as_str() || entry.generation != running.generation {
                tracing::warn!(
                    plugin = %running.id,
                    id = ?response.id,
                    "plugin host: ignoring response for another plugin instance"
                );
                return;
            }
            pending.remove(&response.id)
        };
        let Some(pending) = pending else {
            return;
        };
        let result = match (response.result, response.error) {
            (_, Some(error)) => Err(error),
            (Some(value), None) => Ok(value),
            (None, None) => Err(RpcError::internal("response carried no result or error")),
        };
        let _ = pending.sender.send(result);
    }

    /// Fail every request that belongs to one plugin instance.
    ///
    /// Requests issued by a newer instance of the same plugin are left alone.
    pub(super) fn fail_pending(&self, plugin: &plugin::PluginId, generation: u64, error: RpcError) {
        let mut pending = lock(&self.pending);
        let ids: Vec<Id> = pending
            .iter()
            .filter(|(_, entry)| entry.plugin == plugin.as_str() && entry.generation == generation)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            if let Some(entry) = pending.remove(&id) {
                let _ = entry.sender.send(Err(error.clone()));
            }
        }
    }
}

pub(super) fn reader_loop(
    inner: Arc<HostInner>,
    running: Arc<Running>,
    stdout: ChildStdout,
    inbound: Arc<Queue<Inbound>>,
) {
    let mut reader = io::BufReader::new(stdout);
    let reason = loop {
        match plugin::protocol::read_message_sized(&mut reader) {
            Ok(Some((Message::Response(response), _))) => inner.handle_response(&running, response),
            Ok(Some((Message::Request(request), size))) => {
                if inbound.try_push(size, Inbound::Request(request)).is_err() {
                    inner.kill_unresponsive(&running, "plugin flooded the host with requests");
                    break "plugin message flood".to_owned();
                }
            }
            Ok(Some((Message::Notification(notification), size))) => {
                if inbound
                    .try_push(size, Inbound::Notification(notification))
                    .is_err()
                {
                    inner.kill_unresponsive(&running, "plugin flooded the host with notifications");
                    break "plugin message flood".to_owned();
                }
            }
            Ok(None) => break "plugin exited".to_owned(),
            Err(error) => break format!("plugin read error: {error}"),
        }
    };
    let (finished, drained) = bounded(1);
    if inbound.try_push(1, Inbound::Finished(finished)).is_ok() {
        let _ = drained.recv_timeout(READER_DRAIN_TIMEOUT);
    }
    inbound.close();
    inner.handle_exit(&running, reason);
}

pub(super) fn worker_loop(
    inner: Arc<HostInner>,
    running: Arc<Running>,
    inbound: Arc<Queue<Inbound>>,
) {
    while let Some(message) = inbound.pop() {
        match message {
            Inbound::Request(request) => {
                if running.dead.load(Ordering::SeqCst) {
                    continue;
                }
                let response = inner.handle_request(&running, request);
                inner.write_response(&running, response);
            }
            Inbound::Notification(notification) => {
                if running.dead.load(Ordering::SeqCst) {
                    continue;
                }
                inner.handle_notification(&running, notification);
            }
            Inbound::Finished(done) => {
                let _ = done.send(());
                break;
            }
        }
    }
}
