//! The panes a tab can hold, and the direction pane focus moves in.

use super::*;

/// One pane's content: a terminal, the space's document, a file's editor, or a plugin's
/// view. Any pane can sit in a split, so every tab type can be split and any pane can be
/// dragged back out into a tab.
#[derive(Clone, PartialEq)]
pub(in crate::workspace) enum Pane {
    Terminal(Entity<TerminalView>),
    /// A quickshell: a shell the user runs something in, quickly. It settles
    /// into a code block when it is done.
    Quickshell(Entity<crate::terminal_view::quickshell::Quickshell>),
    Document,
    /// A file open in an editor.
    Code(Entity<crate::code_view::CodeView>),
    /// A Markdown file open in the note editor, with a raw source mode.
    Markdown(Entity<crate::markdown_view::MarkdownView>),
    /// A picture or video open in the media viewer.
    Media(Entity<crate::media::MediaView>),
    Plugin {
        plugin: PluginId,
        pane: String,
        title: SharedString,
        icon: Option<IconName>,
    },
}

/// The direction a pane focus moves in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneDirection {
    Left,
    Right,
    Up,
    Down,
}
