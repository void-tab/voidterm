//! The thread-safe bridge between plugin host calls and the GPUI thread.
//!
//! The supervisor calls [`plugin_host::HostUi`] from its plugin reader/worker threads, never
//! from the GPUI thread. This module turns every call into a [`UiCommand`] on a bounded
//! channel; the GPUI thread owns the [`Receiver`], applies each command, and replies on the
//! sender carried by request commands.
//!
//! Fire-and-forget commands use [`mpsc::SyncSender::try_send`] and log a warning when the
//! queue is full or closed, so a slow UI can never block a plugin reader thread. Request
//! commands wait with an explicit deadline. This module does not import GPUI and does not
//! drain the receiver; the UI integration does that.
//!
//! `std::sync::mpsc` is used rather than `crossbeam-channel`: `crossbeam-channel` is a
//! dependency of `plugin-host`, not of `ui`, and this crate's manifest must not change.

use std::{
    sync::{Arc, mpsc},
    time::Duration,
};

use net::ConnectionHandle;
use plugin::{Contribution, PluginId, contribution::SidebarItem};
use plugin_host::{Confirm, HostUi, Notification, OpenPaneRequest, Prompt};
use serde_json::Value;
pub use std::sync::mpsc::{Receiver, Sender};
use std::sync::mpsc::{SyncSender, TrySendError};
use tracing::warn;

/// The host pane-open request, re-exported under a bridge-local name.
pub type HostOpenPane = OpenPaneRequest;

/// The host notification, re-exported under a bridge-local name.
pub type HostNotification = Notification;

/// The host confirmation dialog, re-exported under a bridge-local name.
pub type HostConfirm = Confirm;

/// The host prompt, re-exported under a bridge-local name.
pub type HostPrompt = Prompt;

/// The reply a plugin service call gets from the GPUI thread.
pub type ServiceReply = Sender<Result<Value, String>>;

/// The reply a transfer session request gets from the GPUI thread.
pub type TransferReply = Sender<Result<crate::plugin_transfers::TransferSession, String>>;

/// Why a command could not be queued.
///
/// The queue's own error carries the whole command, which is far too large to hand
/// back by value, so the bridge says what happened in two words instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueError {
    /// The queue is full: the command was dropped.
    Full,
    /// The queue is closed: the window is gone.
    Closed,
}

/// How long [`HostUi::open_pane`] waits for the GPUI thread to answer.
pub const OPEN_PANE_TIMEOUT: Duration = Duration::from_secs(2);

/// How long [`HostUi::confirm`] waits for the GPUI thread to answer.
pub const CONFIRM_TIMEOUT: Duration = Duration::from_secs(30);

/// How long [`HostUi::prompt`] waits for the GPUI thread to answer.
pub const PROMPT_TIMEOUT: Duration = Duration::from_secs(60);

/// How long a plugin service call waits for the GPUI thread to answer.
pub const SERVICE_TIMEOUT: Duration = Duration::from_secs(5);

/// One unit of work for the GPUI thread.
///
/// Commands with a `reply` sender must be answered by the drain; dropping the sender
/// disconnects the waiting plugin thread without blocking it.
pub enum UiCommand {
    RegisterContribution {
        plugin: PluginId,
        contribution: Contribution,
    },
    RemovePlugin {
        plugin: PluginId,
    },
    UpdateSidebarItem {
        plugin: PluginId,
        item: SidebarItem,
    },
    OpenPane {
        plugin: PluginId,
        request: HostOpenPane,
        reply: Sender<Result<String, String>>,
    },
    ClosePane {
        plugin: PluginId,
        pane: String,
    },
    FocusPane {
        plugin: PluginId,
        pane: String,
    },
    InvalidatePane {
        plugin: PluginId,
        pane: String,
    },
    Notify {
        plugin: PluginId,
        notification: HostNotification,
    },
    Confirm {
        plugin: PluginId,
        confirm: HostConfirm,
        reply: Sender<bool>,
    },
    Prompt {
        plugin: PluginId,
        prompt: HostPrompt,
        reply: Sender<Option<Value>>,
    },
    /// The project's variables changed: a plugin declared one, or wrote a value.
    VariablesChanged,
    /// The plugin asked for the terminals of this window.
    TerminalList {
        reply: ServiceReply,
    },
    /// The plugin asked about one terminal.
    TerminalGet {
        id: String,
        reply: ServiceReply,
    },
    /// The plugin asked for the visible screen of one terminal.
    TerminalSnapshot {
        id: String,
        rows: Option<u32>,
        reply: ServiceReply,
    },
    /// The plugin wants to write into one terminal.
    TerminalWrite {
        id: String,
        bytes: Vec<u8>,
        reply: ServiceReply,
    },
    /// The plugin wants to run a line in one terminal.
    TerminalSendLine {
        id: String,
        text: String,
        reply: ServiceReply,
    },
    /// The plugin wants to paste into one terminal.
    TerminalPaste {
        id: String,
        text: String,
        reply: ServiceReply,
    },
    /// The plugin wants to focus one terminal.
    TerminalFocus {
        id: String,
        reply: ServiceReply,
    },
    /// The plugin asked for the selection of one terminal.
    TerminalSelection {
        id: String,
        reply: ServiceReply,
    },
    /// The plugin wants to copy the selection of one terminal.
    TerminalCopy {
        id: String,
        reply: ServiceReply,
    },
    /// The plugin asked for a new terminal session.
    SessionCreate {
        kind: String,
        cwd: Option<String>,
        title: Option<String>,
        reply: ServiceReply,
    },
    /// The plugin attached an accepted listener connection as a terminal.
    SessionAttach {
        connection: ConnectionHandle,
        title: Option<String>,
        reply: ServiceReply,
    },
    /// The plugin asked for the clipboard.
    ClipboardRead {
        reply: ServiceReply,
    },
    /// The plugin wants to replace the clipboard.
    ClipboardWrite {
        text: String,
        reply: ServiceReply,
    },
    /// The plugin asked for the session a transfer runs in.
    TransferSession {
        id: String,
        reply: TransferReply,
    },
    /// The plugin wants to append to a project note.
    NotesAppend {
        plugin: PluginId,
        space: String,
        markdown: String,
        reply: ServiceReply,
    },
    /// The plugin wants to record a finding in the project notes.
    NotesFinding {
        plugin: PluginId,
        kind: String,
        title: String,
        detail: String,
        host: Option<String>,
        severity: Option<String>,
        reply: ServiceReply,
    },
}

/// The plugin-facing half of the bridge.
///
/// Create it with [`PluginUiBridge::new`], share the returned [`Arc`] with the supervisor, and
/// drain the returned [`Receiver`] on the GPUI thread.
pub struct PluginUiBridge {
    tx: SyncSender<UiCommand>,
    capacity: usize,
}

impl PluginUiBridge {
    /// Create a bridge whose queue holds at most `capacity` commands.
    ///
    /// Returns the shared bridge and the receiver the GPUI thread drains.
    pub fn new(capacity: usize) -> (Arc<Self>, Receiver<UiCommand>) {
        let (tx, rx) = mpsc::sync_channel(capacity);
        (Arc::new(Self { tx, capacity }), rx)
    }

    /// The maximum number of queued commands.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Queue one command without ever blocking the caller.
    fn enqueue(&self, command: UiCommand) -> Result<(), QueueError> {
        self.tx.try_send(command).map_err(|error| match error {
            TrySendError::Full(_) => QueueError::Full,
            TrySendError::Disconnected(_) => QueueError::Closed,
        })
    }

    /// Queue a fire-and-forget command, logging when it is dropped.
    fn dispatch(&self, method: &'static str, command: UiCommand) {
        match self.enqueue(command) {
            Ok(()) => {}
            Err(QueueError::Full) => {
                warn!(
                    method,
                    capacity = self.capacity,
                    "plugin UI queue is full; dropping command"
                );
            }
            Err(QueueError::Closed) => {
                warn!(method, "plugin UI queue is closed; dropping command");
            }
        }
    }

    /// Tell the window that the project's variables changed.
    ///
    /// The window owns the settings page that shows them, so a plugin that declares a
    /// variable or writes a value has to say so.
    pub fn variables_changed(&self) {
        self.dispatch("vars/changed", UiCommand::VariablesChanged);
    }
}

impl HostUi for PluginUiBridge {
    fn register_contribution(&self, plugin: &PluginId, contribution: Contribution) {
        self.dispatch(
            "ui/registerContribution",
            UiCommand::RegisterContribution {
                plugin: plugin.clone(),
                contribution,
            },
        );
    }

    fn remove_plugin(&self, plugin: &PluginId) {
        self.dispatch(
            "ui/removePlugin",
            UiCommand::RemovePlugin {
                plugin: plugin.clone(),
            },
        );
    }

    fn update_sidebar_item(&self, plugin: &PluginId, item: SidebarItem) {
        self.dispatch(
            "ui/updateSidebarItem",
            UiCommand::UpdateSidebarItem {
                plugin: plugin.clone(),
                item,
            },
        );
    }

    fn open_pane(&self, plugin: &PluginId, request: OpenPaneRequest) -> Result<String, String> {
        let (reply, response) = mpsc::channel();
        let command = UiCommand::OpenPane {
            plugin: plugin.clone(),
            request,
            reply,
        };
        match self.enqueue(command) {
            Ok(()) => {}
            Err(QueueError::Full) => {
                warn!(
                    plugin = %plugin,
                    method = "ui/openPane",
                    capacity = self.capacity,
                    "plugin UI queue is full; pane open was not delivered"
                );
                return Err("ui timeout".to_owned());
            }
            Err(QueueError::Closed) => {
                warn!(
                    plugin = %plugin,
                    method = "ui/openPane",
                    "plugin UI queue is closed; pane open was not delivered"
                );
                return Err("ui closed".to_owned());
            }
        }
        match response.recv_timeout(OPEN_PANE_TIMEOUT) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => Err("ui timeout".to_owned()),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err("ui closed".to_owned()),
        }
    }

    fn close_pane(&self, plugin: &PluginId, pane: &str) {
        self.dispatch(
            "ui/closePane",
            UiCommand::ClosePane {
                plugin: plugin.clone(),
                pane: pane.to_owned(),
            },
        );
    }

    fn focus_pane(&self, plugin: &PluginId, pane: &str) {
        self.dispatch(
            "ui/focusPane",
            UiCommand::FocusPane {
                plugin: plugin.clone(),
                pane: pane.to_owned(),
            },
        );
    }

    fn invalidate_pane(&self, plugin: &PluginId, pane: &str) {
        self.dispatch(
            "ui/invalidatePane",
            UiCommand::InvalidatePane {
                plugin: plugin.clone(),
                pane: pane.to_owned(),
            },
        );
    }

    fn notify(&self, plugin: &PluginId, notification: Notification) {
        self.dispatch(
            "ui/notify",
            UiCommand::Notify {
                plugin: plugin.clone(),
                notification,
            },
        );
    }

    fn confirm(&self, plugin: &PluginId, confirm: Confirm) -> bool {
        let (reply, response) = mpsc::channel();
        let command = UiCommand::Confirm {
            plugin: plugin.clone(),
            confirm,
            reply,
        };
        if let Err(error) = self.enqueue(command) {
            match error {
                QueueError::Full => warn!(
                    plugin = %plugin,
                    method = "ui/confirm",
                    capacity = self.capacity,
                    "plugin UI queue is full; confirmation was not delivered"
                ),
                QueueError::Closed => warn!(
                    plugin = %plugin,
                    method = "ui/confirm",
                    "plugin UI queue is closed; confirmation was not delivered"
                ),
            }
            return false;
        }
        response.recv_timeout(CONFIRM_TIMEOUT).unwrap_or(false)
    }

    fn prompt(&self, plugin: &PluginId, prompt: Prompt) -> Option<Value> {
        let (reply, response) = mpsc::channel();
        let command = UiCommand::Prompt {
            plugin: plugin.clone(),
            prompt,
            reply,
        };
        if let Err(error) = self.enqueue(command) {
            match error {
                QueueError::Full => warn!(
                    plugin = %plugin,
                    method = "ui/prompt",
                    capacity = self.capacity,
                    "plugin UI queue is full; prompt was not delivered"
                ),
                QueueError::Closed => warn!(
                    plugin = %plugin,
                    method = "ui/prompt",
                    "plugin UI queue is closed; prompt was not delivered"
                ),
            }
            return None;
        }
        response.recv_timeout(PROMPT_TIMEOUT).unwrap_or(None)
    }
}

impl PluginUiBridge {
    /// Send one service command to the GPUI thread and wait for its answer.
    fn service(&self, make: impl FnOnce(ServiceReply) -> UiCommand) -> Result<Value, String> {
        let (reply, response) = mpsc::channel();
        let command = make(reply);
        match self.enqueue(command) {
            Ok(()) => {}
            Err(QueueError::Full) => {
                warn!("plugin UI queue is full; the service call was not delivered");
                return Err("the window is busy".to_owned());
            }
            Err(QueueError::Closed) => {
                warn!("plugin UI queue is closed; the service call was not delivered");
                return Err("the window is gone".to_owned());
            }
        }
        match response.recv_timeout(SERVICE_TIMEOUT) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => Err("the window did not answer".to_owned()),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err("the window is gone".to_owned()),
        }
    }

    /// The terminals of this window.
    pub fn terminal_list(&self) -> Result<Value, String> {
        self.service(|reply| UiCommand::TerminalList { reply })
    }

    /// One terminal's summary.
    pub fn terminal_get(&self, id: &str) -> Result<Value, String> {
        self.service(|reply| UiCommand::TerminalGet {
            id: id.to_owned(),
            reply,
        })
    }

    /// One terminal's visible screen.
    pub fn terminal_snapshot(&self, id: &str, rows: Option<u32>) -> Result<Value, String> {
        self.service(|reply| UiCommand::TerminalSnapshot {
            id: id.to_owned(),
            rows,
            reply,
        })
    }

    /// Write bytes into one terminal.
    pub fn terminal_write(&self, id: &str, bytes: Vec<u8>) -> Result<Value, String> {
        self.service(|reply| UiCommand::TerminalWrite {
            id: id.to_owned(),
            bytes,
            reply,
        })
    }

    /// Run a line in one terminal.
    pub fn terminal_send_line(&self, id: &str, text: &str) -> Result<Value, String> {
        self.service(|reply| UiCommand::TerminalSendLine {
            id: id.to_owned(),
            text: text.to_owned(),
            reply,
        })
    }

    /// Paste text into one terminal.
    pub fn terminal_paste(&self, id: &str, text: &str) -> Result<Value, String> {
        self.service(|reply| UiCommand::TerminalPaste {
            id: id.to_owned(),
            text: text.to_owned(),
            reply,
        })
    }

    /// Focus one terminal.
    pub fn terminal_focus(&self, id: &str) -> Result<Value, String> {
        self.service(|reply| UiCommand::TerminalFocus {
            id: id.to_owned(),
            reply,
        })
    }

    /// One terminal's selection.
    pub fn terminal_selection(&self, id: &str) -> Result<Value, String> {
        self.service(|reply| UiCommand::TerminalSelection {
            id: id.to_owned(),
            reply,
        })
    }

    /// Copy one terminal's selection to the clipboard.
    pub fn terminal_copy(&self, id: &str) -> Result<Value, String> {
        self.service(|reply| UiCommand::TerminalCopy {
            id: id.to_owned(),
            reply,
        })
    }

    /// Open a new terminal session.
    pub fn session_create(
        &self,
        kind: &str,
        cwd: Option<String>,
        title: Option<String>,
    ) -> Result<Value, String> {
        self.service(|reply| UiCommand::SessionCreate {
            kind: kind.to_owned(),
            cwd,
            title,
            reply,
        })
    }

    /// Attach an accepted listener connection as a terminal in the active space.
    pub fn session_attach(
        &self,
        connection: ConnectionHandle,
        title: Option<String>,
    ) -> Result<Value, String> {
        self.service(|reply| UiCommand::SessionAttach {
            connection,
            title,
            reply,
        })
    }

    /// The clipboard's text.
    pub fn clipboard_read(&self) -> Result<Value, String> {
        self.service(|reply| UiCommand::ClipboardRead { reply })
    }

    /// Replace the clipboard's text.
    pub fn clipboard_write(&self, text: &str) -> Result<Value, String> {
        self.service(|reply| UiCommand::ClipboardWrite {
            text: text.to_owned(),
            reply,
        })
    }

    /// The session a transfer runs in.
    pub fn transfer_session(
        &self,
        id: &str,
    ) -> Result<crate::plugin_transfers::TransferSession, String> {
        let (reply, response) = mpsc::channel();
        let command = UiCommand::TransferSession {
            id: id.to_owned(),
            reply,
        };
        match self.enqueue(command) {
            Ok(()) => {}
            Err(QueueError::Full) => {
                warn!("plugin UI queue is full; the transfer session was not resolved");
                return Err("the window is busy".to_owned());
            }
            Err(QueueError::Closed) => {
                warn!("plugin UI queue is closed; the transfer session was not resolved");
                return Err("the window is gone".to_owned());
            }
        }
        match response.recv_timeout(SERVICE_TIMEOUT) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => Err("the window did not answer".to_owned()),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err("the window is gone".to_owned()),
        }
    }

    /// Append Markdown to a project note.
    pub fn notes_append(
        &self,
        plugin: &PluginId,
        space: &str,
        markdown: &str,
    ) -> Result<Value, String> {
        self.service(|reply| UiCommand::NotesAppend {
            plugin: plugin.clone(),
            space: space.to_owned(),
            markdown: markdown.to_owned(),
            reply,
        })
    }

    /// Record a finding in the project notes.
    pub fn notes_finding(
        &self,
        plugin: &PluginId,
        kind: &str,
        title: &str,
        detail: &str,
        host: Option<String>,
        severity: Option<String>,
    ) -> Result<Value, String> {
        self.service(|reply| UiCommand::NotesFinding {
            plugin: plugin.clone(),
            kind: kind.to_owned(),
            title: title.to_owned(),
            detail: detail.to_owned(),
            host,
            severity,
            reply,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::Duration;

    use super::*;
    use plugin::SidebarSection;

    fn plugin() -> PluginId {
        PluginId::new("test.plugin").expect("valid plugin id")
    }

    fn section() -> Contribution {
        Contribution::SidebarSection(SidebarSection {
            id: "section".to_owned(),
            title: "Section".to_owned(),
            icon: None,
            order: 0,
            collapsible: false,
        })
    }

    #[test]
    fn new_returns_bridge_and_receiver() {
        let (bridge, receiver) = PluginUiBridge::new(4);
        assert_eq!(bridge.capacity(), 4);
        // No command is pending, so the receiver observes an empty, still-connected queue.
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn register_contribution_from_plugin_thread_reaches_receiver() {
        let (bridge, receiver) = PluginUiBridge::new(4);
        let plugin = plugin();
        let contribution = section();
        let expected = contribution.clone();
        let sender = Arc::clone(&bridge);
        let worker_plugin = plugin.clone();
        let worker = thread::spawn(move || {
            sender.register_contribution(&worker_plugin, contribution);
        });

        let command = receiver
            .recv_timeout(Duration::from_secs(2))
            .expect("command arrives");
        match command {
            UiCommand::RegisterContribution {
                plugin: received_plugin,
                contribution,
            } => {
                assert_eq!(received_plugin, plugin);
                assert_eq!(contribution, expected);
            }
            _ => panic!("expected RegisterContribution"),
        }
        worker.join().expect("plugin thread joins");
    }

    #[test]
    fn open_pane_returns_the_ui_reply() {
        let (bridge, receiver) = PluginUiBridge::new(4);
        let plugin = plugin();
        let worker_plugin = plugin.clone();
        let sender = Arc::clone(&bridge);
        let worker = thread::spawn(move || {
            sender.open_pane(
                &worker_plugin,
                OpenPaneRequest {
                    pane_type: "test.pane".to_owned(),
                    ..OpenPaneRequest::default()
                },
            )
        });

        let command = receiver
            .recv_timeout(Duration::from_secs(2))
            .expect("command arrives");
        match command {
            UiCommand::OpenPane {
                plugin: received_plugin,
                request,
                reply,
            } => {
                assert_eq!(received_plugin, plugin);
                assert_eq!(request.pane_type, "test.pane");
                reply.send(Ok("pane-1".to_owned())).expect("reply sent");
            }
            _ => panic!("expected OpenPane"),
        }
        assert_eq!(
            worker.join().expect("plugin thread joins"),
            Ok("pane-1".to_owned())
        );
    }

    #[test]
    fn open_pane_reports_a_closed_queue() {
        let (bridge, receiver) = PluginUiBridge::new(4);
        drop(receiver);
        assert_eq!(
            bridge.open_pane(&plugin(), OpenPaneRequest::default()),
            Err("ui closed".to_owned())
        );
    }

    #[test]
    fn confirm_and_prompt_report_a_closed_queue() {
        let (bridge, receiver) = PluginUiBridge::new(4);
        drop(receiver);
        assert!(!bridge.confirm(
            &plugin(),
            Confirm {
                title: "Confirm".to_owned(),
                body: "Continue?".to_owned(),
                confirm_label: "Yes".to_owned(),
            },
        ));
        assert_eq!(
            bridge.prompt(
                &plugin(),
                Prompt {
                    title: "Prompt".to_owned(),
                    fields: Value::Null,
                },
            ),
            None
        );
    }
}
