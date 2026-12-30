//! The typed events that drive automation and plugin subscriptions.
//!
//! Events are derived state, never raw terminal bytes: the UI and session layers publish them,
//! and the bus fans them out to recipe triggers, the control API, and the plugin host.
//! `terminal.output.line` is the only high-volume event and the only one the bus may drop
//! (oldest first) under backpressure.
//!
//! The catalog is [`EventKind`]; the plugin-visible subset is the event kinds a plugin
//! declares in its manifest.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Discriminant of [`Event`], used for filtering and stable wire names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EventKind {
    #[serde(rename = "project.opened")]
    ProjectOpened,
    #[serde(rename = "project.closed")]
    ProjectClosed,
    #[serde(rename = "space.activated")]
    SpaceActivated,
    #[serde(rename = "session.created")]
    SessionCreated,
    #[serde(rename = "session.closed")]
    SessionClosed,
    #[serde(rename = "terminal.title")]
    TerminalTitle,
    #[serde(rename = "terminal.cwd")]
    TerminalCwd,
    #[serde(rename = "terminal.bell")]
    TerminalBell,
    #[serde(rename = "terminal.output.line")]
    TerminalOutputLine,
    #[serde(rename = "terminal.alt_screen")]
    TerminalAltScreen,
    #[serde(rename = "command.submitted")]
    CommandSubmitted,
    #[serde(rename = "command.finished")]
    CommandFinished,
    #[serde(rename = "listener.started")]
    ListenerStarted,
    #[serde(rename = "listener.stopped")]
    ListenerStopped,
    #[serde(rename = "listener.accepted")]
    ListenerAccepted,
    #[serde(rename = "connection.closed")]
    ConnectionClosed,
    #[serde(rename = "transfer.progress")]
    TransferProgress,
    #[serde(rename = "transfer.completed")]
    TransferCompleted,
    #[serde(rename = "transfer.failed")]
    TransferFailed,
    #[serde(rename = "tool.installed")]
    ToolInstalled,
    #[serde(rename = "tool.removed")]
    ToolRemoved,
    #[serde(rename = "theme.changed")]
    ThemeChanged,
    #[serde(rename = "settings.changed")]
    SettingsChanged,
}

impl EventKind {
    /// The dotted event name used by recipes, the control API, and plugin subscriptions.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProjectOpened => "project.opened",
            Self::ProjectClosed => "project.closed",
            Self::SpaceActivated => "space.activated",
            Self::SessionCreated => "session.created",
            Self::SessionClosed => "session.closed",
            Self::TerminalTitle => "terminal.title",
            Self::TerminalCwd => "terminal.cwd",
            Self::TerminalBell => "terminal.bell",
            Self::TerminalOutputLine => "terminal.output.line",
            Self::TerminalAltScreen => "terminal.alt_screen",
            Self::CommandSubmitted => "command.submitted",
            Self::CommandFinished => "command.finished",
            Self::ListenerStarted => "listener.started",
            Self::ListenerStopped => "listener.stopped",
            Self::ListenerAccepted => "listener.accepted",
            Self::ConnectionClosed => "connection.closed",
            Self::TransferProgress => "transfer.progress",
            Self::TransferCompleted => "transfer.completed",
            Self::TransferFailed => "transfer.failed",
            Self::ToolInstalled => "tool.installed",
            Self::ToolRemoved => "tool.removed",
            Self::ThemeChanged => "theme.changed",
            Self::SettingsChanged => "settings.changed",
        }
    }

    /// Whether this event is subject to drop-oldest backpressure.
    pub const fn is_high_volume(self) -> bool {
        matches!(self, Self::TerminalOutputLine)
    }
}

impl fmt::Display for EventKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A typed automation event.
///
/// Every session-scoped event carries a stable session id; the bus never synthesizes ids.
/// `ts_ms` is added by the store when an event is mirrored, not here, so that producers stay
/// deterministic and tests can compare events directly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event")]
pub enum Event {
    #[serde(rename = "project.opened")]
    ProjectOpened { root: String, name: String },
    #[serde(rename = "project.closed")]
    ProjectClosed,
    #[serde(rename = "space.activated")]
    SpaceActivated { space: String, name: String },
    #[serde(rename = "session.created")]
    SessionCreated {
        session: String,
        kind: String,
        cwd: String,
    },
    #[serde(rename = "session.closed")]
    SessionClosed { session: String, reason: String },
    #[serde(rename = "terminal.title")]
    TerminalTitle { session: String, title: String },
    #[serde(rename = "terminal.cwd")]
    TerminalCwd { session: String, cwd: String },
    #[serde(rename = "terminal.bell")]
    TerminalBell { session: String },
    #[serde(rename = "terminal.output.line")]
    TerminalOutputLine {
        session: String,
        line: String,
        seq: u64,
    },
    #[serde(rename = "terminal.alt_screen")]
    TerminalAltScreen { session: String, active: bool },
    #[serde(rename = "command.submitted")]
    CommandSubmitted {
        session: String,
        text: String,
        actor: String,
    },
    #[serde(rename = "command.finished")]
    CommandFinished {
        session: String,
        text: String,
        exit: i32,
        cwd: String,
    },
    #[serde(rename = "listener.started")]
    ListenerStarted {
        listener: String,
        bind: String,
        wire: String,
    },
    #[serde(rename = "listener.stopped")]
    ListenerStopped { listener: String },
    #[serde(rename = "listener.accepted")]
    ListenerAccepted {
        listener: String,
        connection: String,
        peer: String,
        wire: String,
    },
    #[serde(rename = "connection.closed")]
    ConnectionClosed { connection: String, reason: String },
    #[serde(rename = "transfer.progress")]
    TransferProgress {
        transfer: String,
        direction: String,
        bytes: u64,
        total: u64,
    },
    #[serde(rename = "transfer.completed")]
    TransferCompleted {
        transfer: String,
        path: String,
        sha256: String,
    },
    #[serde(rename = "transfer.failed")]
    TransferFailed { transfer: String, error: String },
    #[serde(rename = "tool.installed")]
    ToolInstalled { tool: String, path: String },
    #[serde(rename = "tool.removed")]
    ToolRemoved { tool: String },
    #[serde(rename = "theme.changed")]
    ThemeChanged { name: String, dark: bool },
    #[serde(rename = "settings.changed")]
    SettingsChanged { key: String },
}

impl Event {
    /// The event's discriminant.
    pub fn kind(&self) -> EventKind {
        match self {
            Self::ProjectOpened { .. } => EventKind::ProjectOpened,
            Self::ProjectClosed => EventKind::ProjectClosed,
            Self::SpaceActivated { .. } => EventKind::SpaceActivated,
            Self::SessionCreated { .. } => EventKind::SessionCreated,
            Self::SessionClosed { .. } => EventKind::SessionClosed,
            Self::TerminalTitle { .. } => EventKind::TerminalTitle,
            Self::TerminalCwd { .. } => EventKind::TerminalCwd,
            Self::TerminalBell { .. } => EventKind::TerminalBell,
            Self::TerminalOutputLine { .. } => EventKind::TerminalOutputLine,
            Self::TerminalAltScreen { .. } => EventKind::TerminalAltScreen,
            Self::CommandSubmitted { .. } => EventKind::CommandSubmitted,
            Self::CommandFinished { .. } => EventKind::CommandFinished,
            Self::ListenerStarted { .. } => EventKind::ListenerStarted,
            Self::ListenerStopped { .. } => EventKind::ListenerStopped,
            Self::ListenerAccepted { .. } => EventKind::ListenerAccepted,
            Self::ConnectionClosed { .. } => EventKind::ConnectionClosed,
            Self::TransferProgress { .. } => EventKind::TransferProgress,
            Self::TransferCompleted { .. } => EventKind::TransferCompleted,
            Self::TransferFailed { .. } => EventKind::TransferFailed,
            Self::ToolInstalled { .. } => EventKind::ToolInstalled,
            Self::ToolRemoved { .. } => EventKind::ToolRemoved,
            Self::ThemeChanged { .. } => EventKind::ThemeChanged,
            Self::SettingsChanged { .. } => EventKind::SettingsChanged,
        }
    }

    /// Only terminal output lines may be dropped when a subscriber falls behind.
    pub fn is_high_volume(&self) -> bool {
        self.kind().is_high_volume()
    }

    /// The session this event belongs to, if any.
    pub fn session(&self) -> Option<&str> {
        match self {
            Self::SessionCreated { session, .. }
            | Self::SessionClosed { session, .. }
            | Self::TerminalTitle { session, .. }
            | Self::TerminalCwd { session, .. }
            | Self::TerminalBell { session, .. }
            | Self::TerminalOutputLine { session, .. }
            | Self::TerminalAltScreen { session, .. }
            | Self::CommandSubmitted { session, .. }
            | Self::CommandFinished { session, .. } => Some(session),
            _ => None,
        }
    }

    /// The terminal line carried by [`Event::TerminalOutputLine`].
    pub fn line(&self) -> Option<&str> {
        match self {
            Self::TerminalOutputLine { line, .. } => Some(line),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_map_to_dotted_names() {
        assert_eq!(EventKind::ProjectOpened.as_str(), "project.opened");
        assert_eq!(
            EventKind::TerminalOutputLine.as_str(),
            "terminal.output.line"
        );
        assert_eq!(
            Event::TerminalBell {
                session: "s".into()
            }
            .kind(),
            EventKind::TerminalBell
        );
        assert_eq!(
            Event::TerminalBell {
                session: "s".into()
            }
            .kind()
            .to_string(),
            "terminal.bell"
        );
    }

    #[test]
    fn kinds_round_trip_through_their_dotted_wire_names() {
        let kinds = [
            EventKind::ProjectOpened,
            EventKind::ProjectClosed,
            EventKind::SpaceActivated,
            EventKind::SessionCreated,
            EventKind::SessionClosed,
            EventKind::TerminalTitle,
            EventKind::TerminalCwd,
            EventKind::TerminalBell,
            EventKind::TerminalOutputLine,
            EventKind::TerminalAltScreen,
            EventKind::CommandSubmitted,
            EventKind::CommandFinished,
            EventKind::ListenerStarted,
            EventKind::ListenerStopped,
            EventKind::ListenerAccepted,
            EventKind::ConnectionClosed,
            EventKind::TransferProgress,
            EventKind::TransferCompleted,
            EventKind::TransferFailed,
            EventKind::ToolInstalled,
            EventKind::ToolRemoved,
            EventKind::ThemeChanged,
            EventKind::SettingsChanged,
        ];
        for kind in kinds {
            let encoded = serde_json::to_value(kind).expect("serialize kind");
            assert_eq!(
                encoded,
                serde_json::Value::String(kind.as_str().to_owned()),
                "{kind:?}"
            );
            let decoded: EventKind = serde_json::from_value(encoded).expect("deserialize kind");
            assert_eq!(decoded, kind);
        }
    }

    #[test]
    fn events_use_dotted_wire_names_and_round_trip() {
        let events = [
            Event::ProjectOpened {
                root: "/p".into(),
                name: "p".into(),
            },
            Event::ProjectClosed,
            Event::SpaceActivated {
                space: "s".into(),
                name: "s".into(),
            },
            Event::SessionCreated {
                session: "s".into(),
                kind: "terminal".into(),
                cwd: "/".into(),
            },
            Event::SessionClosed {
                session: "s".into(),
                reason: "exit".into(),
            },
            Event::TerminalTitle {
                session: "s".into(),
                title: "t".into(),
            },
            Event::TerminalCwd {
                session: "s".into(),
                cwd: "/".into(),
            },
            Event::TerminalBell {
                session: "s".into(),
            },
            Event::TerminalOutputLine {
                session: "s".into(),
                line: "x".into(),
                seq: 1,
            },
            Event::TerminalAltScreen {
                session: "s".into(),
                active: true,
            },
            Event::CommandSubmitted {
                session: "s".into(),
                text: "ls".into(),
                actor: "user".into(),
            },
            Event::CommandFinished {
                session: "s".into(),
                text: "ls".into(),
                exit: 0,
                cwd: "/".into(),
            },
            Event::ListenerStarted {
                listener: "1".into(),
                bind: "127.0.0.1:1".into(),
                wire: "cooked".into(),
            },
            Event::ListenerStopped {
                listener: "1".into(),
            },
            Event::ListenerAccepted {
                listener: "1".into(),
                connection: "2".into(),
                peer: "127.0.0.1:3".into(),
                wire: "cooked".into(),
            },
            Event::ConnectionClosed {
                connection: "2".into(),
                reason: "closed".into(),
            },
            Event::TransferProgress {
                transfer: "t".into(),
                direction: "up".into(),
                bytes: 1,
                total: 2,
            },
            Event::TransferCompleted {
                transfer: "t".into(),
                path: "/f".into(),
                sha256: "00".into(),
            },
            Event::TransferFailed {
                transfer: "t".into(),
                error: "e".into(),
            },
            Event::ToolInstalled {
                tool: "t".into(),
                path: "/f".into(),
            },
            Event::ToolRemoved { tool: "t".into() },
            Event::ThemeChanged {
                name: "n".into(),
                dark: true,
            },
            Event::SettingsChanged { key: "k".into() },
        ];
        for event in events {
            let encoded = serde_json::to_value(&event).expect("serialize event");
            assert_eq!(encoded["event"], event.kind().as_str(), "{event:?}");
            let decoded: Event = serde_json::from_value(encoded).expect("deserialize event");
            assert_eq!(decoded, event);
        }
    }

    #[test]
    fn only_output_lines_are_high_volume() {
        assert!(
            Event::TerminalOutputLine {
                session: "s".into(),
                line: "x".into(),
                seq: 1,
            }
            .is_high_volume()
        );
        assert!(
            !Event::SessionClosed {
                session: "s".into(),
                reason: "exit".into(),
            }
            .is_high_volume()
        );
    }

    #[test]
    fn session_and_line_accessors() {
        let line = Event::TerminalOutputLine {
            session: "s1".into(),
            line: "hello".into(),
            seq: 7,
        };
        assert_eq!(line.session(), Some("s1"));
        assert_eq!(line.line(), Some("hello"));
        assert_eq!(Event::ProjectClosed.session(), None);
        assert_eq!(Event::ProjectClosed.line(), None);
    }
}
