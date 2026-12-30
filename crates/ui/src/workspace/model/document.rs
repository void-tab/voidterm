//! The document editor: the space's Markdown note, its title, and the frontmatter kept out of
//! the editor.

use super::*;

/// The document editor: the space's Markdown note, saved as it changes.
pub(in crate::workspace) struct Document {
    pub(in crate::workspace) state: Entity<BlockEditorState>,
    pub(in crate::workspace) scroll: ScrollHandle,
    /// The permanent inline title, edited separately from the body.
    pub(in crate::workspace) title: Entity<TextareaState>,
    /// Frontmatter kept out of the editor and written back verbatim.
    pub(in crate::workspace) frontmatter: String,
    pub(in crate::workspace) title_error: Option<SharedString>,
    pub(in crate::workspace) _change: Subscription,
    pub(in crate::workspace) _title_change: Subscription,
}
