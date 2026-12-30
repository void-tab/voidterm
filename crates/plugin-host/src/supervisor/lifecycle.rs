//! Plugin start/stop orchestration, crash handling, and restart backoff.

use std::{
    sync::{Arc, atomic::Ordering},
    thread,
    time::{Duration, Instant},
};

use serde_json::json;

use plugin::{
    PluginId,
    protocol::{RpcError, method},
};

use super::{
    EXIT_GRACE, EXIT_POLL_INTERVAL, HostInner, MAX_RESTART_ATTEMPTS, RESTART_BASE_DELAY, Running,
    SHUTDOWN_REQUEST_TIMEOUT, handshake, lock, spawn,
};
use crate::{HostError, HostEvent};

impl HostInner {
    /// A fresh identity for a plugin process instance.
    pub(super) fn next_generation(&self) -> u64 {
        self.next_generation.fetch_add(1, Ordering::SeqCst)
    }

    /// Kill a plugin that is not reading its input or is flooding the host.
    ///
    /// The reader thread observes EOF and runs the normal crash path: cleanup, audit record,
    /// and the bounded restart schedule.
    pub(super) fn kill_unresponsive(&self, running: &Arc<Running>, reason: &str) {
        tracing::warn!(
            plugin = %running.id,
            reason,
            "plugin host: killing unresponsive plugin"
        );
        *lock(&running.kill_reason) = Some(reason.to_owned());
        running.dead.store(true, Ordering::SeqCst);
        kill_child(running);
    }

    /// Gracefully stop one supervised plugin.
    ///
    /// The plugin keeps its slot in the running map until the teardown is done. A start
    /// issued while the teardown runs must find the plugin still running and refuse with
    /// [`HostError::AlreadyRunning`], instead of spawning a second instance whose state
    /// the teardown would then wipe.
    pub(super) fn stop_plugin(&self, id: &PluginId) -> Result<(), HostError> {
        let running = {
            let map = lock(&self.running);
            map.get(id.as_str()).cloned()
        }
        .ok_or_else(|| HostError::NotRunning(id.clone()))?;
        // Another stop is already tearing this instance down. Running the teardown twice
        // would kill the process again and clean up a second time.
        if running.stopping.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        // The plugin may not act on the host any more: the worker thread drops the
        // messages it has not dispatched yet, so a late request cannot register
        // contributions behind the cleanup below.
        running.dead.store(true, Ordering::SeqCst);

        let _ = self.request_on(
            &running,
            method::HOST_SHUTDOWN,
            json!({}),
            SHUTDOWN_REQUEST_TIMEOUT,
        );
        // Closing the outbox ends the writer thread, which drops the plugin's stdin and
        // closes the pipe.
        running.outbox.close();
        if !wait_for_exit(&running, EXIT_GRACE) {
            kill_and_wait(&running);
        }
        self.fail_pending(id, running.generation, RpcError::internal("plugin stopped"));

        // Only the instance that is being torn down may be cleaned up. A newer instance
        // that has taken the slot in the meantime keeps its contributions, panes, UI and
        // services.
        if self.is_current(&running) {
            self.services.plugin_stopped(id);
            lock(&self.registry).remove_plugin(id);
            self.release_panes(id);
            self.ui.remove_plugin(id);
        }

        // The slot is freed last, so no start can slip in between the cleanup and the
        // removal, and only the instance that was torn down is removed.
        {
            let mut map = lock(&self.running);
            if map
                .get(id.as_str())
                .is_some_and(|entry| Arc::ptr_eq(entry, &running))
            {
                map.remove(id.as_str());
            }
        }

        self.record_audit(id.clone(), "plugin/stop", None, "ok", None);
        let _ = self.config.events.try_send(HostEvent::Stopped(id.clone()));
        Ok(())
    }

    /// Stop every supervised plugin. Idempotent: a repeated call finds nothing running.
    ///
    /// The host stays usable afterwards: a later `start` works again.
    pub(super) fn shutdown_all(&self) -> Result<(), HostError> {
        self.shutting_down.store(true, Ordering::SeqCst);
        let ids: Vec<PluginId> = lock(&self.running)
            .values()
            .map(|running| running.id.clone())
            .collect();
        let mut first_error = None;
        for id in ids {
            self.bump_epoch(&id);
            if let Err(error) = self.stop_plugin(&id)
                && first_error.is_none()
            {
                first_error = Some(error);
            }
        }
        self.shutting_down.store(false, Ordering::SeqCst);
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// Validate start preconditions and complete spawn plus handshake.
    pub(super) fn start_with_attempt(
        self: Arc<Self>,
        id: &PluginId,
        attempt: u32,
    ) -> Result<(), HostError> {
        if self.shutting_down.load(Ordering::SeqCst) || self.dropping.load(Ordering::SeqCst) {
            return Err(HostError::ShuttingDown);
        }
        let plugin = self.find_installed(id)?;
        if !plugin.is_approved() {
            return Err(HostError::NotApproved(id.clone()));
        }
        if !plugin.state.enabled {
            return Err(HostError::Disabled(id.clone()));
        }
        if lock(&self.running).contains_key(id.as_str()) {
            return Err(HostError::AlreadyRunning(id.clone()));
        }
        // Reserve the slot before the spawn, so two starts cannot both pass the check above
        // and leave an orphaned process behind.
        {
            let mut starting = lock(&self.starting);
            if !starting.insert(id.as_str().to_owned()) {
                return Err(HostError::AlreadyRunning(id.clone()));
            }
        }

        let running = match spawn::spawn_plugin(&self, &plugin, attempt) {
            Ok(running) => running,
            Err(error) => {
                lock(&self.starting).remove(id.as_str());
                return Err(error);
            }
        };
        if self.shutting_down.load(Ordering::SeqCst) || self.dropping.load(Ordering::SeqCst) {
            lock(&self.starting).remove(id.as_str());
            self.abort_start(&running);
            return Err(HostError::ShuttingDown);
        }
        if let Err(error) = handshake::initialize(&self, &running) {
            lock(&self.starting).remove(id.as_str());
            self.abort_start(&running);
            return Err(error);
        }
        lock(&self.starting).remove(id.as_str());

        // The plugin is ready: hand its declared tools to the service layer and tell it the
        // plugin exists.
        self.services.plugin_started(id, &plugin.manifest.tools);

        self.record_audit(id.clone(), "plugin/start", None, "ok", None);
        let _ = self.config.events.try_send(HostEvent::Started(id.clone()));
        Ok(())
    }

    /// Tear down a process whose start failed before it became ready.
    pub(super) fn abort_start(&self, running: &Arc<Running>) {
        running.stopping.store(true, Ordering::SeqCst);
        running.dead.store(true, Ordering::SeqCst);
        self.fail_pending(
            &running.id,
            running.generation,
            RpcError::internal("plugin start aborted"),
        );
        kill_and_wait(running);
        // The cleanup runs while this instance still owns the slot, so a newer instance
        // that has taken it keeps its contributions, panes, UI and services.
        if self.is_current(running) {
            self.services.plugin_stopped(&running.id);
            lock(&self.registry).remove_plugin(&running.id);
            self.release_panes(&running.id);
            self.ui.remove_plugin(&running.id);
        }
        // The slot is freed last: until then a start is refused instead of racing a
        // second instance into the slot this teardown is still working on.
        {
            let mut map = lock(&self.running);
            if map
                .get(running.id.as_str())
                .is_some_and(|entry| Arc::ptr_eq(entry, running))
            {
                map.remove(running.id.as_str());
            }
        }
        self.record_audit(
            running.id.clone(),
            "plugin/start",
            None,
            "error",
            Some("start aborted".to_owned()),
        );
    }

    /// Reader-thread exit path: clean up, emit a crash event, and schedule a restart.
    pub(super) fn handle_exit(self: Arc<Self>, running: &Arc<Running>, reason: String) {
        running.dead.store(true, Ordering::SeqCst);
        // A host-side kill explains the exit better than the reader's "plugin exited".
        let reason = lock(&running.kill_reason).take().unwrap_or(reason);
        self.fail_pending(
            &running.id,
            running.generation,
            RpcError::internal("plugin process exited"),
        );
        if running.stopping.load(Ordering::SeqCst) {
            return;
        }
        let current = {
            let mut map = lock(&self.running);
            match map.get(running.id.as_str()) {
                Some(entry) if Arc::ptr_eq(entry, running) => {
                    map.remove(running.id.as_str());
                    true
                }
                _ => false,
            }
        };
        if !current {
            return;
        }
        kill_and_wait(running);
        self.services.plugin_stopped(&running.id);
        lock(&self.registry).remove_plugin(&running.id);
        self.release_panes(&running.id);
        self.ui.remove_plugin(&running.id);
        self.record_audit(
            running.id.clone(),
            "plugin/crash",
            None,
            "error",
            Some(reason.clone()),
        );
        let _ = self.config.events.try_send(HostEvent::Crashed {
            plugin: running.id.clone(),
            reason,
        });

        let attempt = running.attempt;
        if !self.config.auto_restart
            || attempt >= MAX_RESTART_ATTEMPTS
            || self.shutting_down.load(Ordering::SeqCst)
        {
            return;
        }
        let epoch = self.epoch(&running.id);
        let inner = Arc::clone(&self);
        let plugin = running.id.clone();
        let delay = RESTART_BASE_DELAY * (1u32 << attempt);
        let _ = thread::Builder::new()
            .name(format!("plugin-restart-{plugin}"))
            .spawn(move || {
                thread::sleep(delay);
                inner.try_restart(&plugin, epoch, attempt + 1);
            });
    }

    fn try_restart(self: Arc<Self>, id: &PluginId, epoch: u64, attempt: u32) {
        if self.shutting_down.load(Ordering::SeqCst) || !self.config.auto_restart {
            return;
        }
        {
            let mut epochs = lock(&self.restart_epoch);
            let current = epochs.get(id.as_str()).copied().unwrap_or(0);
            if current != epoch {
                return;
            }
            epochs.insert(id.as_str().to_owned(), epoch.saturating_add(1));
        }
        if let Err(error) = Arc::clone(&self).start_with_attempt(id, attempt) {
            tracing::warn!(plugin = %id, %error, "plugin host: restart failed");
            self.record_audit(
                id.clone(),
                "plugin/restart",
                None,
                "error",
                Some(error.to_string()),
            );
        }
    }
}

fn wait_for_exit(running: &Running, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut child = lock(&running.child);
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return true,
            Ok(None) => {}
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(EXIT_POLL_INTERVAL);
    }
}

fn kill_and_wait(running: &Running) {
    running.outbox.close();
    kill_child(running);
}

/// Kill the plugin process, if it is still alive.
///
/// The outbox is closed so the writer thread ends instead of waiting for a message that will
/// never be read.
pub(super) fn kill_child(running: &Running) {
    running.outbox.close();
    let mut child = lock(&running.child);
    match child.try_wait() {
        Ok(Some(_)) => {}
        Ok(None) | Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
