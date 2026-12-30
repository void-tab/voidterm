//! What a plugin's threads deliver back to the UI thread: a dialog the user answers, and the
//! outcome of work its threads did.

use super::*;

/// Work done on a plugin's threads and delivered back to the GPUI thread.
/// A dialog a plugin asked the user to answer.
pub(crate) enum PluginDialog {
    /// A yes-or-no question.
    Confirm {
        plugin: PluginId,
        title: String,
        body: String,
        confirm_label: String,
        reply: mpsc::Sender<bool>,
    },
    /// A form with one text field per name.
    Prompt {
        plugin: PluginId,
        title: String,
        fields: Vec<(String, Entity<gpui_kit::component::input::InputState>)>,
        reply: mpsc::Sender<Option<serde_json::Value>>,
    },
}

pub(crate) enum PluginAsync {
    View {
        plugin: PluginId,
        pane: String,
        node: PluginNode,
    },
    Error {
        pane: String,
        message: String,
    },
}
