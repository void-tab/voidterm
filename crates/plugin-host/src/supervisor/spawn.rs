//! Child command construction, logging, pipes, and supervisor threads.

use std::{
    io::Write as _,
    process::{Command, Stdio},
    sync::{Arc, Mutex, atomic::AtomicBool},
    thread,
};

use plugin::{
    Capabilities, PluginId,
    install::{self, InstalledPlugin},
};

use super::queue::Queue;
use super::rpc::{reader_loop, worker_loop};
use super::{HostInner, OUTBOX_MAX_BYTES, OUTBOX_MAX_ITEMS, Running};
use crate::{HostError, open_append_private, private_dir};

/// Build and spawn the plugin process, register it as running, and start its reader and
/// worker threads.
pub(super) fn spawn_plugin(
    inner: &Arc<HostInner>,
    plugin: &InstalledPlugin,
    attempt: u32,
) -> Result<Arc<Running>, HostError> {
    let id = &plugin.id;
    // The plugin may only use what the user granted, which is a subset of what it declared.
    let capabilities: Capabilities = plugin.granted_capabilities();
    let parts = plugin.manifest.command(&plugin.dir);
    let Some(program) = parts.first().cloned() else {
        return Err(HostError::Spawn {
            plugin: id.clone(),
            message: "manifest command is empty".to_owned(),
        });
    };

    let log_file = open_log(inner, id)?;
    let stderr = log_file.try_clone().map_err(|source| HostError::Io {
        path: log_path(inner, id),
        source,
    })?;

    let mut command = Command::new(&program);
    command.args(&parts[1..]).current_dir(&plugin.dir);
    for (key, value) in &plugin.manifest.env {
        command.env(key.as_str(), value.as_str());
    }
    let project = inner
        .config
        .project
        .as_ref()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    command
        .env("VOIDTERM_PLUGIN_ID", id.as_str())
        .env("VOIDTERM_PLUGIN_DIR", &plugin.dir)
        .env("VOIDTERM_PLUGIN_DATA", install::plugin_data_dir(id))
        .env("VOIDTERM_PROJECT", project.as_str())
        .env("VOIDTERM_API", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(stderr));
    let mut child = command.spawn().map_err(|source| HostError::Spawn {
        plugin: id.clone(),
        message: source.to_string(),
    })?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let (Some(stdin), Some(stdout)) = (stdin, stdout) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(HostError::Spawn {
            plugin: id.clone(),
            message: "plugin pipes were not created".to_owned(),
        });
    };

    let running = Arc::new(Running {
        id: id.clone(),
        attempt,
        generation: inner.next_generation(),
        capabilities,
        outbox: Arc::new(Queue::new(OUTBOX_MAX_BYTES, OUTBOX_MAX_ITEMS)),
        kill_reason: Mutex::new(None),
        child: Mutex::new(child),
        log: Mutex::new(log_file),
        stopping: AtomicBool::new(false),
        dead: AtomicBool::new(false),
    });
    crate::lock(&inner.running).insert(id.as_str().to_owned(), Arc::clone(&running));

    // The writer thread owns the plugin's stdin. Host threads only queue bytes, so a plugin
    // that stops reading its input can never block them.
    let writer_running = Arc::clone(&running);
    let writer_outbox = Arc::clone(&running.outbox);
    let writer = thread::Builder::new()
        .name(format!("plugin-writer-{id}"))
        .spawn(move || writer_loop(writer_running, writer_outbox, stdin));
    if let Err(source) = writer {
        inner.abort_start(&running);
        return Err(HostError::Spawn {
            plugin: id.clone(),
            message: format!("could not start writer thread: {source}"),
        });
    }

    let inbound = Arc::new(Queue::new(
        super::INBOUND_MAX_BYTES,
        super::INBOUND_MAX_ITEMS,
    ));
    let worker_inner = Arc::clone(inner);
    let worker_running = Arc::clone(&running);
    let worker_inbound = Arc::clone(&inbound);
    let worker = thread::Builder::new()
        .name(format!("plugin-worker-{id}"))
        .spawn(move || worker_loop(worker_inner, worker_running, worker_inbound));
    if let Err(source) = worker {
        inner.abort_start(&running);
        return Err(HostError::Spawn {
            plugin: id.clone(),
            message: format!("could not start worker thread: {source}"),
        });
    }

    let reader_inner = Arc::clone(inner);
    let reader_running = Arc::clone(&running);
    let reader_inbound = Arc::clone(&inbound);
    let reader = thread::Builder::new()
        .name(format!("plugin-reader-{id}"))
        .spawn(move || reader_loop(reader_inner, reader_running, stdout, reader_inbound));
    if let Err(source) = reader {
        inner.abort_start(&running);
        return Err(HostError::Spawn {
            plugin: id.clone(),
            message: format!("could not start reader thread: {source}"),
        });
    }

    Ok(running)
}

/// Write queued messages to the plugin's stdin.
///
/// The thread exits when the outbox is closed. A failed write means the plugin is gone or is
/// not reading; the child is killed so the reader thread observes EOF and the normal crash
/// path runs.
fn writer_loop(
    running: Arc<Running>,
    outbox: Arc<Queue<Vec<u8>>>,
    mut stdin: std::process::ChildStdin,
) {
    while let Some(line) = outbox.pop() {
        if let Err(error) = stdin.write_all(&line).and_then(|()| stdin.flush()) {
            tracing::debug!(
                plugin = %running.id,
                %error,
                "plugin host: write to plugin failed"
            );
            super::lifecycle::kill_child(&running);
            break;
        }
    }
}

fn log_path(inner: &HostInner, id: &PluginId) -> std::path::PathBuf {
    inner.config.log_dir.join(format!("{}.log", id.as_str()))
}

fn open_log(inner: &HostInner, id: &PluginId) -> Result<std::fs::File, HostError> {
    private_dir(&inner.config.log_dir).map_err(|source| HostError::Io {
        path: inner.config.log_dir.clone(),
        source,
    })?;
    private_dir(&install::plugin_data_dir(id)).map_err(|source| HostError::Io {
        path: install::plugin_data_dir(id),
        source,
    })?;
    let path = log_path(inner, id);
    open_append_private(&path).map_err(|source| HostError::Io { path, source })
}
