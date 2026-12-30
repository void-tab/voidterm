//! Child processes started on a plugin's behalf.
//!
//! A plugin that holds the `process` capability may run local programs. Each child is
//! supervised here: the plugin writes to its stdin through a bounded queue, so a child that
//! stops reading can never block the host, and the plugin may list and kill only the
//! processes it started.
//!
//! Supervision lasts as long as the child: a waiter watches every child and takes its exit
//! status off it, so a process that ends on its own leaves no zombie behind and is never
//! reported as running.
//!
//! The child handle sits behind a lock that every thread touching the process takes. That
//! lock is the ownership rule: the waiter owns the reaping and probes the exit status under
//! the lock, while `kill` takes the same lock to signal the child and to take its status.
//! Neither of them waits on the other.

use std::{
    collections::HashMap,
    io::{ErrorKind, Write as _},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use plugin::{PluginId, RpcError};
use plugin_host::BoundedQueue;
use serde_json::{Value, json};

/// Bytes a plugin may queue towards one child before it counts as unread.
const STDIN_MAX_BYTES: usize = 1024 * 1024;

/// Bytes a plugin may queue towards one child before it counts as unread.
const STDIN_MAX_ITEMS: usize = 64;

/// How long the waiter sleeps between two probes of a child's exit status.
///
/// The probe cannot block: the child handle sits behind a lock that `kill` takes as well.
const EXIT_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// One process started by a plugin.
///
/// The child handle is shared by the threads that touch the process: the waiter reaps the
/// child and `kill` signals it. The lock around the handle is the ownership rule: only the
/// holder of the lock talks to the child, and the waiter never holds it across a blocking
/// call, so `kill` always reaches a live child.
struct PluginProcess {
    plugin: PluginId,
    argv: Vec<String>,
    pid: u32,
    stdin: Arc<BoundedQueue<Vec<u8>>>,
    child: Arc<Mutex<Child>>,
    exited: Arc<AtomicBool>,
}

impl PluginProcess {
    /// Whether the child is gone.
    ///
    /// The exit status is probed, not only read from the flag: a child that ended a moment
    /// ago must not be reported as running. Probing also takes the status off the child, so
    /// a child nobody waited for yet leaves no zombie behind.
    ///
    /// The flag only ever moves from false to true, so a late answer from the waiter can
    /// never undo a newer one.
    fn has_exited(&self) -> bool {
        if self.exited.load(Ordering::SeqCst) {
            return true;
        }
        let exited = child_exited(&self.child);
        if exited {
            self.exited.store(true, Ordering::SeqCst);
        }
        exited
    }
}

/// The processes started by plugins.
#[derive(Default)]
pub(crate) struct PluginProcesses {
    processes: Mutex<HashMap<u64, PluginProcess>>,
    next_id: Mutex<u64>,
}

impl PluginProcesses {
    /// Start a process for a plugin.
    pub(crate) fn spawn(
        &self,
        plugin: &PluginId,
        argv: Vec<String>,
        cwd: Option<String>,
        env: Vec<(String, String)>,
        stdin: Option<Vec<u8>>,
    ) -> Result<Value, RpcError> {
        let (program, args) = argv
            .split_first()
            .ok_or_else(|| RpcError::invalid_params("`argv` must not be empty"))?;
        let mut command = Command::new(program);
        command.args(args);
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        for (key, value) in env {
            command.env(key, value);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let mut child = command
            .spawn()
            .map_err(|error| RpcError::internal(format!("could not start `{program}`: {error}")))?;
        let pid = child.id();
        let child_stdin = child
            .stdin
            .take()
            .ok_or_else(|| RpcError::internal("the child process has no stdin".to_owned()))?;

        let queue = Arc::new(BoundedQueue::<Vec<u8>>::new(
            STDIN_MAX_BYTES,
            STDIN_MAX_ITEMS,
        ));
        let writer_queue = Arc::clone(&queue);
        let child = Arc::new(Mutex::new(child));
        if let Err(error) = thread::Builder::new()
            .name(format!("plugin-process-{pid}"))
            .spawn(move || {
                let mut stdin = child_stdin;
                while let Some(bytes) = writer_queue.pop() {
                    if stdin.write_all(&bytes).is_err() {
                        break;
                    }
                    let _ = stdin.flush();
                }
                // The queue closed: the child sees EOF on stdin.
                drop(stdin);
            })
        {
            // A child nobody watches would outlive the plugin: stop it here.
            queue.close();
            stop_child(&child);
            return Err(RpcError::internal(format!(
                "could not start the writer: {error}"
            )));
        }

        let exited = Arc::new(AtomicBool::new(false));
        let waiter_child = Arc::clone(&child);
        let waiter_exited = Arc::clone(&exited);
        let waiter_queue = Arc::clone(&queue);
        if let Err(error) = thread::Builder::new()
            .name(format!("plugin-process-wait-{pid}"))
            .spawn(move || watch_exit(&waiter_child, &waiter_exited, &waiter_queue))
        {
            // The child would never be reaped: stop it now.
            queue.close();
            stop_child(&child);
            return Err(RpcError::internal(format!(
                "could not start the waiter: {error}"
            )));
        }

        let id = self.next_id();
        let process = PluginProcess {
            plugin: plugin.clone(),
            argv,
            pid,
            stdin: queue,
            child,
            exited,
        };
        {
            let mut processes = self.lock();
            processes.insert(id, process);
        }

        if let Some(bytes) = stdin {
            self.write(plugin, id, &bytes)?;
        }
        Ok(json!({ "id": id, "pid": pid }))
    }

    /// Write bytes to a process's stdin.
    pub(crate) fn write(&self, plugin: &PluginId, id: u64, bytes: &[u8]) -> Result<(), RpcError> {
        let processes = self.lock();
        let process = processes
            .get(&id)
            .ok_or_else(|| RpcError::invalid_params(format!("unknown process `{id}`")))?;
        if &process.plugin != plugin {
            return Err(RpcError::invalid_params(format!(
                "process `{id}` belongs to another plugin"
            )));
        }
        if process.has_exited() {
            return Err(RpcError::invalid_params(format!(
                "process `{id}` has exited"
            )));
        }
        if process.stdin.try_push(bytes.len(), bytes.to_vec()).is_err() {
            return Err(RpcError::internal(format!(
                "process `{id}` is not reading its input"
            )));
        }
        Ok(())
    }

    /// Kill a process and reap it.
    pub(crate) fn kill(&self, plugin: &PluginId, id: u64) -> Result<(), RpcError> {
        let mut processes = self.lock();
        let process = processes
            .get_mut(&id)
            .ok_or_else(|| RpcError::invalid_params(format!("unknown process `{id}`")))?;
        if &process.plugin != plugin {
            return Err(RpcError::invalid_params(format!(
                "process `{id}` belongs to another plugin"
            )));
        }
        process.stdin.close();
        stop_child(&process.child);
        process.exited.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// The processes one plugin started.
    pub(crate) fn list(&self, plugin: &PluginId) -> Vec<Value> {
        let processes = self.lock();
        let mut entries: Vec<(u64, &PluginProcess)> = processes
            .iter()
            .filter(|(_, process)| &process.plugin == plugin)
            .map(|(id, process)| (*id, process))
            .collect();
        entries.sort_by_key(|(_, process)| process.pid);
        entries
            .into_iter()
            .map(|(id, process)| {
                json!({
                    "id": id,
                    "pid": process.pid,
                    "argv": process.argv,
                    "running": !process.has_exited(),
                })
            })
            .collect()
    }

    /// Stop every process a plugin started.
    pub(crate) fn release(&self, plugin: &PluginId) {
        let mut processes = self.lock();
        let ids: Vec<u64> = processes
            .iter()
            .filter(|(_, process)| &process.plugin == plugin)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if let Some(process) = processes.remove(&id) {
                process.stdin.close();
                stop_child(&process.child);
                process.exited.store(true, Ordering::SeqCst);
            }
        }
    }

    fn next_id(&self) -> u64 {
        let mut next = self
            .next_id
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *next += 1;
        *next
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<u64, PluginProcess>> {
        self.processes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Watch a child until it ends, and take its exit status off it.
///
/// The waiter owns the reaping: a child that ends on its own would stay a zombie for as
/// long as the plugin lives. It cannot wait on the child directly, because the child
/// handle sits behind a lock that `kill` takes as well, and holding that lock across the
/// wait would keep `kill` from ever signalling the child. So the waiter probes the exit
/// status under the lock and sleeps between the probes.
fn watch_exit(child: &Mutex<Child>, exited: &AtomicBool, stdin: &BoundedQueue<Vec<u8>>) {
    while !child_exited(child) {
        thread::sleep(EXIT_POLL_INTERVAL);
    }
    exited.store(true, Ordering::SeqCst);
    // The child is gone: nothing will read what the plugin queues, and the writer thread
    // must not wait for input that can never arrive.
    stdin.close();
}

/// Whether the child has ended, taking the lock that guards it.
fn child_exited(child: &Mutex<Child>) -> bool {
    let mut child = lock(child);
    child_ended(&mut child)
}

/// Whether the child has ended, reaping it when it has.
///
/// The status is taken off the child here, so a child that ended on its own leaves no
/// zombie behind. A probe that was interrupted says nothing about the child, so it is
/// tried again.
fn child_ended(child: &mut Child) -> bool {
    match child.try_wait() {
        Ok(Some(_)) => true,
        Ok(None) => false,
        Err(error) if error.kind() == ErrorKind::Interrupted => false,
        // The status cannot be had any more: the child is gone for good.
        Err(_) => true,
    }
}

/// Stop a child and take its status off the table.
///
/// The signal goes out only while the child is still there: once the child is gone its pid
/// may already belong to another process.
fn stop_child(child: &Mutex<Child>) {
    let mut child = lock(child);
    if !child_ended(&mut child) {
        let _ = child.kill();
    }
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::time::Instant;

    fn plugin_id(name: &str) -> PluginId {
        PluginId::new(name).expect("a valid plugin id")
    }

    /// Start a child that ends on its own.
    fn spawn_ending(processes: &PluginProcesses, owner: &PluginId) -> (u64, u32) {
        let argv = vec!["sh".to_owned(), "-c".to_owned(), "exit 0".to_owned()];
        let started = processes.spawn(owner, argv, None, Vec::new(), None);
        let value = started.expect("the child starts");
        let id = value["id"].as_u64().expect("an id");
        let pid = value["pid"].as_u64().expect("a pid") as u32;
        (id, pid)
    }

    /// Wait until the child is reported as gone.
    fn wait_until_gone(processes: &PluginProcesses, owner: &PluginId, id: u64) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            for entry in processes.list(owner) {
                if entry["id"].as_u64() != Some(id) {
                    continue;
                }
                if entry["running"].as_bool() == Some(false) {
                    return;
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("the child was never reported as gone");
    }

    #[test]
    fn a_child_that_ends_on_its_own_is_reported_as_gone() {
        let processes = PluginProcesses::default();
        let owner = plugin_id("ending");
        let (id, _) = spawn_ending(&processes, &owner);
        wait_until_gone(&processes, &owner, id);
        processes.release(&owner);
    }

    #[test]
    fn writing_to_an_ended_process_fails() {
        let processes = PluginProcesses::default();
        let owner = plugin_id("writer");
        let (id, _) = spawn_ending(&processes, &owner);
        wait_until_gone(&processes, &owner, id);
        let written = processes.write(&owner, id, b"hello");
        let error = written.expect_err("the write fails");
        let message = error.message;
        assert!(message.contains("has exited"), "{message}");
        processes.release(&owner);
    }

    #[test]
    fn killing_an_ended_process_returns() {
        let processes = PluginProcesses::default();
        let owner = plugin_id("killer");
        let (id, _) = spawn_ending(&processes, &owner);
        wait_until_gone(&processes, &owner, id);
        processes.kill(&owner, id).expect("the kill returns");
        processes.release(&owner);
    }

    #[test]
    fn a_plugin_cannot_touch_another_plugins_process() {
        let processes = PluginProcesses::default();
        let owner = plugin_id("owner");
        let other = plugin_id("other");
        let argv = vec!["cat".to_owned()];
        let started = processes.spawn(&owner, argv, None, Vec::new(), None);
        let value = started.expect("the child starts");
        let id = value["id"].as_u64().expect("an id");
        let written = processes.write(&other, id, b"hello");
        let error = written.expect_err("the write fails");
        let message = error.message;
        assert!(message.contains("another plugin"), "{message}");
        let killed = processes.kill(&other, id);
        let error = killed.expect_err("the kill fails");
        let message = error.message;
        assert!(message.contains("another plugin"), "{message}");
        assert!(processes.list(&other).is_empty());
        processes.release(&owner);
    }

    /// The child is gone from the process table: it was reaped, not left a zombie.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_child_that_ends_on_its_own_leaves_no_zombie() {
        use std::path::Path;

        let processes = PluginProcesses::default();
        let owner = plugin_id("zombie");
        let (_, pid) = spawn_ending(&processes, &owner);
        let path = format!("/proc/{pid}");
        let deadline = Instant::now() + Duration::from_secs(5);
        while Path::new(&path).exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!Path::new(&path).exists(), "the child was left behind");
        processes.release(&owner);
    }
}
