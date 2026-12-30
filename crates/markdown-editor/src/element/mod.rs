//! `BlockEditor` view (design §7).
//!
//! `render` takes the cached projection and renders it with gpui-kit's own
//! `BlockNode` renderer, so the editor looks exactly like `TextView`. The
//! [`EditorRoot`] element installs a frame-local `FrameSink` while its
//! children prepaint: keyed text leaves report their layouts into it and take
//! their selection backgrounds from it (`text::editor_seam`, D3). The root
//! then paints the caret and the composition underline from that geometry.
//! Paint never updates the editor entity.

use std::{collections::HashMap, ops::Range, sync::Arc};

use gpui::{
    AnyElement, Entity, Hsla, ImageSource, IntoElement, Role, SharedUri, StyleRefinement, Styled,
};
use gpui_kit::base::text::editor_host::BlockNode;

use super::state::BlockEditorState;
use crate::id::BlockId;

mod code;
mod paint;
mod render;
mod root;

/// Items per cull unit of a long top-level list.
pub(super) const LIST_CHUNK: usize = 32;

pub(crate) type ImageResolver = Arc<dyn Fn(&SharedUri) -> ImageSource + Send + Sync>;

/// Resolves a code block's info string to its ANSI snippet, if the host keeps
/// one. The editor passes the first word after the language.
pub(crate) type SnippetResolver =
    Arc<dyn Fn(&str) -> Option<Arc<crate::ansi::AnsiText>> + Send + Sync>;

/// Resolves a live code block to the terminal the host draws in its place.
///
/// A fence that says `qs` is a quickshell block: it shows a terminal in the
/// note's place, and the host owns that terminal.
pub(crate) type QuickshellResolver = Arc<dyn Fn(BlockId) -> Option<AnyElement> + Send + Sync>;

/// Tells the editor whether the host draws a quickshell in a block.
///
/// The quickshell is the host's: the editor asks before it opens its own
/// menu over one, so the two menus never open on the same press.
pub(crate) type QuickshellLive = Arc<dyn Fn(BlockId) -> bool + Send + Sync>;

/// Selection backgrounds per leaf, keyed by block id.
pub(super) type LeafBackgrounds = HashMap<u64, Vec<(Range<usize>, Hsla)>>;

/// A block-based WYSIWYG Markdown editor (spike). Hold an
/// `Entity<BlockEditorState>` and pass it here in `render`. Instance styling
/// applies to the native input root; it installs no padding or height defaults.
#[derive(IntoElement)]
pub struct BlockEditor {
    state: Entity<BlockEditorState>,
    style: StyleRefinement,
    pub(crate) image_source: Option<ImageResolver>,
    pub(crate) snippet_source: Option<SnippetResolver>,
    pub(crate) quickshell_source: Option<QuickshellResolver>,
    pub(crate) quickshell_live: Option<QuickshellLive>,
}

impl BlockEditor {
    pub fn new(state: &Entity<BlockEditorState>) -> Self {
        Self {
            state: state.clone(),
            style: StyleRefinement::default(),
            image_source: None,
            snippet_source: None,
            quickshell_source: None,
            quickshell_live: None,
        }
    }

    /// Overrides the source of document images for rendering and measurement.
    /// The resolver may be called repeatedly and must return promptly; the host
    /// owns URI policy and caching. The returned source replaces the original
    /// URL even if loading is pending or fails. [`crate::ImagePolicy::Placeholder`]
    /// bypasses the resolver entirely. Without a resolver, GPUI Kit's built-in
    /// loader is used in `Load` mode.
    pub fn image_source<F>(mut self, resolver: F) -> Self
    where
        F: Fn(&SharedUri) -> ImageSource + Send + Sync + 'static,
    {
        self.image_source = Some(Arc::new(resolver));
        self
    }

    /// Overrides how a code block with an ANSI snippet is painted. The
    /// resolver receives the first word of the fence's info string after the
    /// language (` ```sh <id> `); the block's plain text is painted from the
    /// snippet as long as it is still the snippet's text, so the user may
    /// edit it. The host owns file access and caching; this may be called
    /// every frame.
    pub fn snippet_source<F>(mut self, resolver: F) -> Self
    where
        F: Fn(&str) -> Option<Arc<crate::ansi::AnsiText>> + Send + Sync + 'static,
    {
        self.snippet_source = Some(Arc::new(resolver));
        self
    }

    /// Overrides what a quickshell block shows in the note.
    ///
    /// A fence that says `qs` — ```qs — is a quickshell block: the host draws a
    /// terminal in its place, and the resolver returns that terminal. The
    /// resolver is called every frame the block is painted, so it must return
    /// promptly; the host owns the terminal.
    pub fn quickshell_source<F>(mut self, resolver: F) -> Self
    where
        F: Fn(BlockId) -> Option<AnyElement> + Send + Sync + 'static,
    {
        self.quickshell_source = Some(Arc::new(resolver));
        self
    }

    /// Tells the editor which blocks hold a quickshell.
    ///
    /// The editor asks before it opens its own menu: a quickshell in the note
    /// is the host's, and the host's menu is the one that opens over it. The
    /// resolver is called on a press, so it must return promptly.
    pub fn quickshell_live<F>(mut self, live: F) -> Self
    where
        F: Fn(BlockId) -> bool + Send + Sync + 'static,
    {
        self.quickshell_live = Some(Arc::new(live));
        self
    }
}

// Presentation is applied inside EditorRoot so padding is part of its
// native hitbox and input bounds, not an unfocusable outer wrapper.
impl Styled for BlockEditor {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// The accessible role (and heading level) of a top-level block (Phase 5,
/// per-block accessibility). `None` for blocks that are not exposed on
/// their own (definitions, breaks).
pub(crate) fn block_role(node: &BlockNode) -> Option<(Role, Option<usize>)> {
    Some(match node {
        BlockNode::Paragraph(_) => (Role::Paragraph, None),
        BlockNode::Heading { level, .. } => (Role::Heading, Some(*level as usize)),
        BlockNode::Blockquote { .. } => (Role::Blockquote, None),
        BlockNode::List { .. } => (Role::List, None),
        BlockNode::CodeBlock(_) => (Role::Code, None),
        BlockNode::Table(_) => (Role::Table, None),
        BlockNode::HorizontalRule { .. } => (Role::Splitter, None),
        BlockNode::Custom { .. } => (Role::Group, None),
        BlockNode::ListItem { .. } => (Role::ListItem, None),
        BlockNode::Root { .. }
        | BlockNode::Break { .. }
        | BlockNode::Definition { .. }
        | BlockNode::Unknown => return None,
        _ => return None,
    })
}
