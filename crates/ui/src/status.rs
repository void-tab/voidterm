//! The outcome of a command that finished while the user was looking elsewhere.

use crate::theme;

/// The unread outcome of a command that finished unfocused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommandStatus {
    Success,
    Failure,
    /// An output rule matched the command even though it exited successfully.
    Alert,
}

impl CommandStatus {
    /// The dot's tint: green for success, red for failure, amber for an alert.
    pub(crate) fn tint(self) -> u32 {
        match self {
            Self::Success => theme::accent(),
            Self::Failure => theme::error(),
            Self::Alert => theme::tone(plugin::view::Tone::Warning),
        }
    }
}
