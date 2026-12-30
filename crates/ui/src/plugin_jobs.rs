//! The worker pool that calls the plugin host off the GPUI thread.
//!
//! Rendering a plugin pane and invoking a plugin command both wait for the plugin to
//! answer. Doing that on the GPUI thread would stall the window, and doing it on a fresh
//! thread per call would let a plugin spawn threads without limit. A small fixed pool does
//! both jobs, and the plugin can never make the window wait on more than the pool's size.

use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

use plugin::PluginId;
use serde_json::{Value, json};

use crate::workspace::PluginAsync;

/// How long a plugin command may take.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);

/// One job for the pool.
pub enum PluginJob {
    /// Ask a plugin for the view of one of its panes.
    Render { plugin: PluginId, pane: String },
    /// Ask a plugin to run one of its commands.
    Command {
        plugin: PluginId,
        command: String,
        /// The command context: the space, the tab, the terminal, and the arguments.
        context: Value,
        /// The arguments the user passed.
        args: Value,
    },
}

/// The pool that runs the jobs.
pub struct PluginJobs {
    sender: mpsc::Sender<PluginJob>,
}

impl PluginJobs {
    /// Start `workers` threads that run the jobs against `host`.
    ///
    /// The results are sent to `results`, which the window drains on the GPUI thread.
    pub(crate) fn start(
        host: Arc<plugin_host::Host>,
        results: mpsc::Sender<PluginAsync>,
        workers: usize,
    ) -> Self {
        let (sender, receiver) = mpsc::channel::<PluginJob>();
        let receiver = Arc::new(Mutex::new(receiver));
        for index in 0..workers.max(1) {
            let receiver = Arc::clone(&receiver);
            let host = Arc::clone(&host);
            let results = results.clone();
            thread::Builder::new()
                .name(format!("plugin-worker-{index}"))
                .spawn(move || {
                    loop {
                        // One worker waits on the shared receiver; the others wait for it.
                        let job = {
                            let receiver = receiver
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            receiver.recv()
                        };
                        match job {
                            Ok(job) => run(&host, &results, job),
                            Err(_) => break,
                        }
                    }
                })
                .expect("spawn a plugin worker");
        }
        Self { sender }
    }

    /// Queue a job. A full queue is not possible: the channel is unbounded, and the pool
    /// keeps the window responsive either way.
    pub fn submit(&self, job: PluginJob) {
        let _ = self.sender.send(job);
    }
}

/// Run one job.
fn run(host: &plugin_host::Host, results: &mpsc::Sender<PluginAsync>, job: PluginJob) {
    match job {
        PluginJob::Render { plugin, pane } => match host.render(&plugin, &pane, json!({})) {
            Ok(node) => {
                let _ = results.send(PluginAsync::View { plugin, pane, node });
            }
            Err(error) => {
                let _ = results.send(PluginAsync::Error {
                    pane,
                    message: error.message,
                });
            }
        },
        PluginJob::Command {
            plugin,
            command,
            context,
            args,
        } => {
            let mut params = match context {
                serde_json::Value::Object(params) => params,
                _ => serde_json::Map::new(),
            };
            params.insert(
                "command".to_owned(),
                serde_json::Value::String(command.clone()),
            );
            params.insert("args".to_owned(), args);
            if let Err(error) = host.request(
                &plugin,
                "command/invoke",
                serde_json::Value::Object(params),
                COMMAND_TIMEOUT,
            ) {
                tracing::debug!(
                    plugin = %plugin,
                    command = %command,
                    message = %error.message,
                    "plugin: command failed"
                );
            }
        }
    }
}
