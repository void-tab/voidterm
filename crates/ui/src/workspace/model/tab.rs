//! A tab: the split tree it shows, the unread status of its last command, and the pane that
//! held the keyboard when it was left.

use super::*;

/// One tab. The tab strip is the window's navigation: whichever tab is active owns the whole
/// content area.
#[derive(Clone)]
pub(in crate::workspace) struct Tab {
    pub(in crate::workspace) root: PaneNode,
    /// Whether commands finishing in this tab while it is unfocused notify the user.
    pub(in crate::workspace) notify_on_finish: bool,
    /// The unread outcome of the last command that finished in this tab unfocused.
    pub(in crate::workspace) status: Option<CommandStatus>,
    /// The pane that held the keyboard when this tab was left. A tab that is shown
    /// again gives the keyboard back where it was.
    pub(in crate::workspace) focused: Option<Pane>,
}

/// A recently closed tab kept alive so it can be reopened with its panes intact.
#[derive(Clone)]
pub(in crate::workspace) struct ClosedTab {
    /// The identity of the space the tab belonged to.
    pub(in crate::workspace) space_id: u64,
    /// The position the tab had in that space's strip.
    pub(in crate::workspace) index: usize,
    /// The tab and its live panes, held alive while closed.
    pub(in crate::workspace) tab: Tab,
}

impl Tab {
    pub(in crate::workspace) fn terminal(terminal: Entity<TerminalView>) -> Self {
        Self {
            root: PaneNode::Leaf(Pane::Terminal(terminal)),
            notify_on_finish: false,
            status: None,
            focused: None,
        }
    }

    pub(in crate::workspace) fn document() -> Self {
        Self {
            root: PaneNode::Leaf(Pane::Document),
            notify_on_finish: false,
            status: None,
            focused: None,
        }
    }

    pub(in crate::workspace) fn plugin(
        plugin: PluginId,
        pane: String,
        title: SharedString,
        icon: Option<IconName>,
    ) -> Self {
        Self {
            root: PaneNode::Leaf(Pane::Plugin {
                plugin,
                pane,
                title,
                icon,
            }),
            notify_on_finish: false,
            status: None,
            focused: None,
        }
    }

    pub(in crate::workspace) fn pane(pane: Pane) -> Self {
        Self {
            root: PaneNode::Leaf(pane),
            notify_on_finish: false,
            status: None,
            focused: None,
        }
    }

    /// The pane that should take the keyboard in this tab: the one that held it when the
    /// tab was left, if it is still here, else the tab's first pane.
    pub(in crate::workspace) fn restore_pane(&self) -> Option<Pane> {
        self.focused
            .as_ref()
            .and_then(|pane| {
                let path = self.root.path_of(pane)?;
                self.root.pane_at(&path)
            })
            .or_else(|| self.root.first_pane())
    }

    /// A tab holding only the document; a mixed tab reads as a terminal tab.
    pub(in crate::workspace) fn is_document(&self) -> bool {
        matches!(&self.root, PaneNode::Leaf(Pane::Document))
    }

    pub(in crate::workspace) fn contains_document(&self) -> bool {
        let mut panes = Vec::new();
        self.root.panes(&mut panes);
        panes.iter().any(|pane| matches!(pane, Pane::Document))
    }

    /// A tab holding only a plugin view; a mixed tab reads as a terminal tab.
    pub(in crate::workspace) fn is_plugin(&self) -> bool {
        matches!(&self.root, PaneNode::Leaf(Pane::Plugin { .. }))
    }

    /// A tab holding only a file's editor; a mixed tab reads as a terminal tab.
    pub(in crate::workspace) fn is_code(&self) -> bool {
        matches!(&self.root, PaneNode::Leaf(Pane::Code(_)))
    }

    /// A tab holding only a Markdown file's editor.
    pub(in crate::workspace) fn is_markdown(&self) -> bool {
        matches!(&self.root, PaneNode::Leaf(Pane::Markdown(_)))
    }

    /// A tab holding only a media viewer.
    pub(in crate::workspace) fn is_media(&self) -> bool {
        matches!(&self.root, PaneNode::Leaf(Pane::Media(_)))
    }

    /// A tab holding an audio file in the media viewer.
    pub(in crate::workspace) fn is_audio(&self, cx: &App) -> bool {
        self.media_view()
            .is_some_and(|view| view.read(cx).is_audio())
    }

    /// Whether an open file in this tab holds unsaved edits.
    pub(in crate::workspace) fn is_modified(&self, cx: &App) -> bool {
        self.panes().into_iter().any(|pane| match pane {
            Pane::Code(view) => view.read(cx).is_dirty(),
            Pane::Markdown(view) => view.read(cx).is_dirty(),
            Pane::Media(view) => view.read(cx).is_dirty(),
            _ => false,
        })
    }

    /// Whether an open file in this tab changed on disk while its buffer was edited.
    pub(in crate::workspace) fn has_conflict(&self, cx: &App) -> bool {
        self.panes().into_iter().any(|pane| match pane {
            Pane::Code(view) => view.read(cx).has_conflict(),
            Pane::Markdown(view) => {
                let view = view.read(cx);
                view.has_conflict()
                    || view
                        .raw_view()
                        .is_some_and(|raw| raw.read(cx).has_conflict())
            }
            _ => false,
        })
    }

    /// Whether the tab holds a preview file the next open replaces.
    pub(in crate::workspace) fn is_preview(&self, cx: &App) -> bool {
        match &self.root {
            PaneNode::Leaf(Pane::Code(view)) => view.read(cx).is_preview(),
            PaneNode::Leaf(Pane::Markdown(view)) => view.read(cx).is_preview(),
            PaneNode::Leaf(Pane::Media(view)) => view.read(cx).is_preview(),
            _ => false,
        }
    }

    /// The file editor this tab holds, when it holds one on its own.
    pub(in crate::workspace) fn code_view(&self) -> Option<Entity<crate::code_view::CodeView>> {
        match &self.root {
            PaneNode::Leaf(Pane::Code(view)) => Some(view.clone()),
            _ => None,
        }
    }

    /// The Markdown file this tab holds, when it holds one on its own.
    pub(in crate::workspace) fn markdown_view(
        &self,
    ) -> Option<Entity<crate::markdown_view::MarkdownView>> {
        match &self.root {
            PaneNode::Leaf(Pane::Markdown(view)) => Some(view.clone()),
            _ => None,
        }
    }

    /// The media file this tab holds, when it holds one on its own.
    pub(in crate::workspace) fn media_view(&self) -> Option<Entity<crate::media::MediaView>> {
        match &self.root {
            PaneNode::Leaf(Pane::Media(view)) => Some(view.clone()),
            _ => None,
        }
    }

    pub(in crate::workspace) fn panes(&self) -> Vec<Pane> {
        let mut out = Vec::new();
        self.root.panes(&mut out);
        out
    }

    pub(in crate::workspace) fn terminals(&self) -> Vec<Entity<TerminalView>> {
        let mut out = Vec::new();
        self.root.terminals(&mut out);
        out
    }

    /// Whether any terminal pane in this tab runs its foreground process with elevated
    /// privileges.
    pub(in crate::workspace) fn elevated(&self, cx: &App) -> bool {
        self.terminals()
            .into_iter()
            .any(|terminal| terminal.read(cx).elevated())
    }

    pub(in crate::workspace) fn title(&self, cx: &App) -> SharedString {
        if let Some(terminal) = self.terminals().first() {
            return SharedString::from(terminal.read(cx).tab_title());
        }
        self.panes()
            .into_iter()
            .find_map(|pane| match pane {
                Pane::Plugin { title, .. } => Some(title),
                Pane::Quickshell(_) => Some(SharedString::from("quickshell")),
                Pane::Code(view) => Some(view.read(cx).name()),
                Pane::Markdown(view) => Some(view.read(cx).name()),
                Pane::Media(view) => Some(view.read(cx).name()),
                Pane::Terminal(_) | Pane::Document => None,
            })
            .unwrap_or_else(|| SharedString::from("Document"))
    }
}
