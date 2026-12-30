//! `BlockEditorState`: the entity around [`BlockEditorModel`] (design §6).

use super::input_rule::RuleKind;
use std::sync::Arc;
use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, KeyBinding, Pixels, Point, SharedString, Subscription, UTF16Selection,
    Window, actions, point, px, size,
};

use super::{
    command::{CommandError, EditorCommand},
    editor::BlockEditorModel,
    fence::FenceLine,
    frame::FrameLayout,
    id::BlockId,
    inline::{ATOM_CHAR, ATOM_LEN, InlineAtom, InlineText},
    kind::BlockKind,
    marks::MarkKind,
    position::BlockPosition,
    projection::{ImagePreview, ProjectionCache, Snapshot},
    selection::BlockSelection,
    style::BlockEditorStyle,
    transaction::EditOrigin,
};
use crate::ansi::AnsiRun;
use crate::support::BlinkCursor;
use gpui_kit::base::text::MarkdownExtensions;

pub(crate) const CONTEXT: &str = "BlockEditor";
/// Side of the whole-table corner handle, in px.
pub(crate) const TABLE_HANDLE_SIZE: f32 = 14.;
/// How far the handle sits up and left of the table frame's corner; the
/// rest overlaps the corner cell's padding, which has no text.
pub(crate) const TABLE_HANDLE_OUTSET: f32 = 8.;

actions!(
    block_editor,
    [
        Backspace,
        Delete,
        Enter,
        StructuralEnter,
        MoveLeft,
        MoveRight,
        MoveUp,
        MoveDown,
        MoveHome,
        MoveEnd,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectHome,
        SelectEnd,
        MoveDocStart,
        MoveDocEnd,
        SelectDocStart,
        SelectDocEnd,
        SelectAll,
        MoveWordLeft,
        MoveWordRight,
        SelectWordLeft,
        SelectWordRight,
        Undo,
        Redo,
        ToggleBold,
        ToggleItalic,
        EditLink,
        SoftBreak,
        ExitBlock,
        ToggleCode,
        NormalText,
        TableInsertColumnLeft,
        TableInsertColumnRight,
        TableInsertRowAbove,
        TableInsertRowBelow,
        TableDeleteLine,
        CloseTableMenu,
        Indent,
        Outdent,
        Copy,
        Cut,
        Paste,
        PastePlain,
        DeleteWordLeft,
        DeleteWordRight,
        DeleteToLineStart,
        DeleteToLineEnd,
        MoveParagraphStart,
        MoveParagraphEnd,
        SelectParagraphStart,
        SelectParagraphEnd,
        ToggleToolbar,
        CloseContextMenu,
    ]
);

/// Clipboard metadata that marks a copy as the editor's own inline Markdown
/// (D17). Paste parses tagged text as inline Markdown; untagged text keeps
/// the conservative import.
pub(crate) const COPY_TAG: &str = "gpui-kit/block-editor/inline-markdown/v1";

/// Clipboard metadata for a copy of several blocks, written as Markdown
/// (headings, lists, quotes, code, tables, tasks and marks). Paste parses it
/// back into blocks.
pub(crate) const BLOCKS_COPY_TAG: &str = "gpui-kit/block-editor/blocks-markdown/v1";

/// Clipboard metadata for a copy of styled text out of an ANSI code block.
///
/// The metadata carries the styles over the clipboard's text, so a paste
/// into another code block keeps the colours.
pub(crate) const ANSI_COPY_TAG: &str = "gpui-kit/block-editor/ansi/v1";

/// Clipboard metadata for a copy that carries a raw ANSI capture.
///
/// The metadata holds the capture's bytes: the terminal output a copy
/// carries, with the colours it was printed in. A paste of it into a code
/// block keeps the styles; a paste outside one becomes a code block that
/// paints from the capture.
pub(crate) const CAPTURE_COPY_TAG: &str = "gpui-kit/block-editor/capture/v1";

/// What the clipboard item says about where it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyKind {
    /// Text from elsewhere: the conservative import.
    External,
    /// The editor's own copy inside one block: inline Markdown (D17).
    Inline,
    /// The editor's own copy of whole or partial blocks: block Markdown.
    Blocks,
    /// The editor's own copy of styled text out of an ANSI code block.
    Ansi,
    /// A copy of terminal output that carries its capture.
    Capture,
}

impl CopyKind {
    fn of(item: &ClipboardItem) -> Self {
        let Some(metadata) = item.metadata() else {
            return Self::External;
        };
        if metadata == COPY_TAG {
            return Self::Inline;
        }
        if metadata == BLOCKS_COPY_TAG {
            return Self::Blocks;
        }
        if metadata.starts_with(ANSI_COPY_TAG) {
            return Self::Ansi;
        }
        if metadata.starts_with(CAPTURE_COPY_TAG) {
            return Self::Capture;
        }
        Self::External
    }

    fn tag(self) -> Option<&'static str> {
        match self {
            Self::External => None,
            Self::Inline => Some(COPY_TAG),
            Self::Blocks => Some(BLOCKS_COPY_TAG),
            // The ANSI copy's metadata carries the styles as well.
            Self::Ansi => Some(ANSI_COPY_TAG),
            // A capture is never the editor's own copy: it comes from a
            // terminal, and it carries its bytes.
            Self::Capture => None,
        }
    }
}

/// Events emitted by [`BlockEditorState`].
#[non_exhaustive]
#[derive(Clone, Debug)]
pub enum BlockEditorEvent {
    /// Once per committed transaction, including undo and redo.
    Changed {
        revision: u64,
        origin: EditOrigin,
    },
    SelectionChanged,
    /// Cmd/Ctrl+K: the host should show its link popover (D14) for the
    /// selection or the link at the caret, then call
    /// [`BlockEditorState::set_link`]. `url` is the current link, if any.
    EditLinkRequested {
        url: Option<SharedString>,
    },
    /// Cmd/Ctrl+click on a link. The editor never opens a browser.
    LinkClicked {
        url: SharedString,
    },
    /// The link under the mouse changed (`None` when it left a link).
    LinkHovered {
        url: Option<SharedString>,
    },
    /// A click on a rendered wiki link (`[[Target#Heading|Alias]]`). The
    /// editor never resolves a target: the host opens or creates the note.
    /// `heading` is `None` when the link names no heading.
    WikiLinkClicked {
        target: SharedString,
        heading: Option<SharedString>,
    },
    Focus,
    Blur,
    /// Enter requested submission; emitted only outside IME composition. The
    /// owner applies completion/picker and domain-send policy, in that order.
    SubmitRequested,
    /// Semantic paste interception, shared by keyboard and native actions.
    /// The owner must resolve this request with `apply_paste`; stale requests
    /// are rejected instead of pasting into a later selection/document.
    PasteRequested {
        request: PasteRequest,
        item: ClipboardItem,
    },
    /// Insert > Image…: the host should pick image file(s), copy them into
    /// the project's `assets/` directory, and call
    /// [`BlockEditorState::insert_image`] for each. The editor itself never
    /// touches the filesystem.
    InsertImageRequested,
    /// The host should run this code block.
    ///
    /// The editor never runs anything: it asks the host, which owns the
    /// terminal, the capture and the snippet file. The host writes the
    /// capture and calls [`BlockEditorState::set_run_output`] to place it
    /// under the command block.
    RunCodeRequested {
        /// The block to run.
        block: BlockId,
        /// The block's code, so the host does not have to read it back.
        code: String,
    },
    /// The host should write an ANSI snippet for a code block.
    ///
    /// The styles of a code block live in the snippet file the block's
    /// fence names, and the host owns those files: the editor asks for the
    /// snippet it wants and never touches the filesystem. The host writes
    /// it, and points the block's fence at it when the block named none.
    SnippetWriteRequested {
        /// The block the snippet belongs to.
        block: BlockId,
        /// The snippet the block names, when it names one.
        id: Option<String>,
        /// The styled bytes: the block's text with the styles it now has.
        ansi: Vec<u8>,
    },
}

/// Which Enter action requests submission. Newline is the document-editor default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SubmitPolicy {
    #[default]
    Newline,
    /// Enter submits; Shift+Enter edits structurally and Ctrl+Enter inserts
    /// a cell soft break. On macOS Cmd+Enter also submits.
    Enter,
    ModifiedEnter,
}

/// Whether paste uses editor defaults or is first offered to the host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClipboardPolicy {
    #[default]
    Editor,
    Host,
}

type InputRuleFilter = Arc<dyn Fn(super::InputRule, &str) -> bool + Send + Sync>;
/// Resolves a selected image atom's URI to the image clipboard item.
pub(crate) type ImageClipboardResolver = Arc<dyn Fn(&str) -> Option<ClipboardItem> + Send + Sync>;

/// An intercepted semantic paste tied to the editor's current document and
/// selection. Resolve once; no synthetic key events or OS clipboard access is
/// needed when delivering an explicit `ClipboardItem`.
#[derive(Clone, Debug)]
pub struct PasteRequest {
    range: super::CapturedRange,
    /// The paste asked for plain text: the owner keeps the text as it is.
    pub plain: bool,
    /// Where the item came from (the editor's own tagged copies, D17).
    copy: CopyKind,
    sequence: u64,
    /// The styles over the copied text, when the copy came out of an ANSI
    /// code block.
    ansi: Option<Vec<AnsiRun>>,
}

/// D22: a press on a top-level block's handle. It becomes a reorder drag
/// once the pointer moves past a small threshold; until then the press is
/// an ordinary click.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BlockDrag {
    pub(crate) block: BlockId,
    pub(crate) start: Point<Pixels>,
    pub(crate) active: bool,
    /// The gap between top-level blocks the block would drop into.
    pub(crate) drop: Option<usize>,
}

/// A table column resize drag: the column's width follows the pointer, and
/// every move inside one undo group is committed when the button is released.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TableResizeTarget {
    /// An internal divider between this column and the next.
    Column(usize),
    /// The table's outer right edge: scales every column together.
    Table,
}

#[derive(Clone, Debug)]
pub(crate) struct TableResize {
    pub(crate) table: BlockId,
    pub(crate) target: TableResizeTarget,
    /// Pointer x where the drag started.
    pub(crate) pointer_x: Pixels,
    /// Every column's displayed width when the drag started, dividers and
    /// slack included. An internal divider moves the dragged column and its
    /// right neighbour while the others stay put; the table edge scales them
    /// all together.
    pub(crate) start_widths: Vec<f32>,
}

/// An image resize drag: the preview width is drawn while the pointer moves
/// and committed as one edit on release.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ImageResize {
    pub(crate) block: BlockId,
    /// Byte offset of the atom in its leaf.
    pub(crate) offset: usize,
    /// Pointer x where the drag started.
    pub(crate) pointer_x: Pixels,
    /// The image's displayed width when the drag started.
    pub(crate) start_width: Pixels,
    /// The width drawn this frame.
    pub(crate) width: Pixels,
    /// The image's explicit height was scaled from this ratio of its width.
    pub(crate) height_ratio: Option<f32>,
}

/// IME composition in progress: the marked byte range in one leaf.
#[derive(Clone, Debug)]
struct Marked {
    block: BlockId,
    range: Range<usize>,
}

pub struct BlockEditorState {
    /// Hidden by [`ToggleToolbar`] / [`Self::set_toolbar_hidden`].
    pub(crate) toolbar_hidden: bool,
    pub(crate) model: BlockEditorModel,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) blink_cursor: Entity<BlinkCursor>,
    pub(crate) style: BlockEditorStyle,
    pub(crate) projection: ProjectionCache,
    /// Last complete frame, written by the element after prepaint.
    pub(crate) frame: Rc<RefCell<FrameLayout>>,
    pub(crate) cull: Rc<RefCell<super::cull::CullState>>,
    /// The accessible value (document text), cached per revision (D8).
    pub(crate) a11y_value: RefCell<Option<(u64, SharedString)>>,
    /// Scroll container to keep the caret in view (see `set_scroll_handle`).
    pub(crate) scroll_handle: Option<gpui::ScrollHandle>,
    /// The caret moved and should be scrolled into view after layout.
    pub(crate) reveal: std::cell::Cell<bool>,
    /// The needle, its matches, and the one that is current.
    pub(crate) find: find::FindState,
    /// The block the current match is in and where it starts, which the view
    /// scrolls to.
    pub(crate) find_scroll: Option<(BlockId, usize)>,
    marked: Option<Marked>,
    /// An IME composition opened an undo group that is not committed yet.
    composition_open: bool,
    /// Remembered x for repeated up/down.
    goal_x: Option<Pixels>,
    pub(crate) dragging: bool,
    /// A press on a block handle, and the drag to reorder it (D22).
    pub(crate) block_drag: Option<BlockDrag>,
    readonly: bool,
    image_policy: super::ImagePolicy,
    submit_policy: SubmitPolicy,
    clipboard_policy: ClipboardPolicy,
    paste_sequence: u64,
    pending_paste: Option<u64>,
    input_rules: Vec<super::input_rule::InputRule>,
    input_rule_filter: Option<InputRuleFilter>,
    hovered_link: Option<SharedString>,
    /// The mouse is over a task checkbox, or a link with Cmd/Ctrl held.
    pub(crate) pointer_hand: bool,
    /// The open table grip menu (D20).
    pub(crate) table_menu: Option<super::table_ui::TableMenu>,
    /// The open right-click menu (`context_menu`), if any.
    pub(crate) context_menu: Option<super::context_menu::ContextMenu>,
    /// The fence line being edited in place, if any (Obsidian's Live Preview).
    pub(crate) fence_edit: Option<super::fence::FenceEdit>,
    /// A press that started on a fence, for click-vs-drag selection.
    pub(crate) fence_drag: Option<super::fence::FenceDrag>,
    /// An image resize handle drag, if any.
    pub(crate) image_resize: Option<ImageResize>,
    /// A table column resize drag, if any.
    pub(crate) table_resize: Option<TableResize>,
    /// Resolves a code block's fence to its ANSI snippet.
    ///
    /// The view paints from the same snippets, but the editor needs them
    /// outside painting: a copy of styled text reads the styles, and a
    /// styled paste merges them into the block's own snippet.
    pub(crate) snippet_source: Option<crate::element::SnippetResolver>,
    /// Resolves an image atom's URI to a clipboard image, when the host can
    /// read it. `None` falls back to copying the atom's Markdown.
    pub(crate) image_clipboard: Option<ImageClipboardResolver>,
    /// Last painted boxes of the revealed fence rows, for clicks.
    pub(crate) fence_bounds: super::fence::FenceBounds,
    /// The table grips the pointer shows (to repaint on change).
    pub(crate) table_hover: Vec<(BlockId, crate::TableLine)>,
    /// The pointer is on a table grip (grab cursor).
    pub(crate) grip_hover: bool,
    /// The pointer is on the selected image's resize handle.
    pub(crate) pointer_resize: bool,
    /// The pointer is on a table column boundary (resize cursor).
    pub(crate) pointer_table_resize: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<BlockEditorEvent> for BlockEditorState {}

impl Focusable for BlockEditorState {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

pub(crate) mod clipboard;
mod code_block;
mod editing;
mod find;
mod images;
mod ime;
mod keymap;
mod links;
mod mouse;
mod navigation;
mod selection;
mod source;

impl BlockEditorState {
    /// Create an editor holding one empty paragraph.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let blink_cursor = cx.new(|_| BlinkCursor::new());
        // Focus and blink wiring as in `InputBaseState::new_in_mode` (§7.1).
        let subscriptions = vec![
            cx.observe(&blink_cursor, |_, _, cx| cx.notify()),
            cx.on_focus(&focus_handle, window, |this, _, cx| {
                this.blink_cursor.update(cx, |b, cx| b.start(cx));
                cx.emit(BlockEditorEvent::Focus);
            }),
            cx.on_blur(&focus_handle, window, |this, _, cx| {
                this.commit_fence_edit(cx);
                this.blink_cursor.update(cx, |b, cx| b.stop(cx));
                this.model.break_coalescing();
                this.end_composition();
                this.context_menu = None;
                this.finish_image_resize(cx);
                this.pointer_resize = false;
                this.finish_table_resize(cx);
                this.pointer_table_resize = false;
                cx.emit(BlockEditorEvent::Blur);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    // Popovers belong to the active window.
                    this.context_menu = None;
                    return;
                }
                if this.focus_handle.is_focused(window) {
                    this.blink_cursor.update(cx, |b, cx| b.start(cx));
                }
            }),
        ];
        let model = BlockEditorModel::from_markdown("", MarkdownExtensions::default())
            .unwrap_or_else(|_| unreachable!("empty source always parses"));
        Self {
            model,
            focus_handle,
            blink_cursor,
            style: BlockEditorStyle::default(),
            projection: ProjectionCache::default(),
            frame: Rc::default(),
            cull: Rc::default(),
            a11y_value: RefCell::default(),
            scroll_handle: Some(gpui::ScrollHandle::new()),
            reveal: Default::default(),
            find: find::FindState::default(),
            find_scroll: None,
            marked: None,
            composition_open: false,
            goal_x: None,
            dragging: false,
            block_drag: None,
            readonly: false,
            toolbar_hidden: false,
            image_policy: super::ImagePolicy::default(),
            submit_policy: SubmitPolicy::default(),
            clipboard_policy: ClipboardPolicy::default(),
            paste_sequence: 0,
            pending_paste: None,
            input_rules: super::input_rule::InputRule::markdown_defaults(),
            input_rule_filter: None,
            hovered_link: None,
            pointer_hand: false,
            table_menu: None,
            context_menu: None,
            fence_edit: None,
            fence_drag: None,
            image_resize: None,
            table_resize: None,
            snippet_source: None,
            image_clipboard: None,
            fence_bounds: super::fence::FenceBounds::default(),
            table_hover: Vec::new(),
            grip_hover: false,
            pointer_resize: false,
            pointer_table_resize: false,
            _subscriptions: subscriptions,
        }
    }

    pub fn with_submit_policy(mut self, policy: SubmitPolicy) -> Self {
        self.submit_policy = policy;
        self
    }

    /// Replace the policy; notify the editor after changing it so the
    /// retained view's policy-scoped key context is refreshed.
    pub fn set_submit_policy(&mut self, policy: SubmitPolicy) {
        self.submit_policy = policy;
    }

    pub(crate) fn key_context(&self) -> &'static str {
        match (
            self.submit_policy == SubmitPolicy::Enter,
            self.table_menu.is_some(),
            self.context_menu.is_some(),
        ) {
            (true, _, true) => "BlockEditor submit=enter context_menu",
            (false, _, true) => "BlockEditor context_menu",
            (true, false, false) => "BlockEditor submit=enter",
            (true, true, false) => "BlockEditor submit=enter table_menu",
            (false, false, false) => CONTEXT,
            (false, true, false) => "BlockEditor table_menu",
        }
    }

    pub fn with_clipboard_policy(mut self, policy: ClipboardPolicy) -> Self {
        self.clipboard_policy = policy;
        self
    }

    pub fn set_clipboard_policy(&mut self, policy: ClipboardPolicy) {
        self.clipboard_policy = policy;
    }

    /// Resolves a code block's fence to the ANSI snippet it paints from.
    ///
    /// The host keeps the snippets, and the view paints from them through
    /// [`BlockEditor::snippet_source`](crate::BlockEditor::snippet_source).
    /// The editor needs them outside painting too: a copy of styled text
    /// reads the styles, and a styled paste merges them into the block's own
    /// snippet.
    pub fn set_snippet_resolver<F>(&mut self, resolver: F)
    where
        F: Fn(&str) -> Option<Arc<crate::ansi::AnsiText>> + Send + Sync + 'static,
    {
        self.snippet_source = Some(Arc::new(resolver));
    }

    /// Resolves a selected image atom's URI to the image clipboard item.
    ///
    /// The editor never touches the filesystem: the host reads the image and
    /// returns a clipboard image, or `None` when the URI is not a local image.
    /// A selected image then copies to the clipboard as image bytes instead of
    /// its Markdown path.
    pub fn set_image_clipboard_resolver<F>(&mut self, resolver: F)
    where
        F: Fn(&str) -> Option<ClipboardItem> + Send + Sync + 'static,
    {
        self.image_clipboard = Some(Arc::new(resolver));
    }

    /// The retained scroll owner; content-sized wrappers share this handle.
    pub fn scroll_handle(&self) -> Option<gpui::ScrollHandle> {
        self.scroll_handle.clone()
    }

    /// Builder: the Markdown input rules to run while typing (D13). The
    /// default is [`InputRule::markdown_defaults`](super::InputRule); pass an
    /// empty list to type Markdown literally.
    pub fn with_input_rules(
        mut self,
        rules: impl IntoIterator<Item = super::input_rule::InputRule>,
    ) -> Self {
        self.input_rules = rules.into_iter().collect();
        self
    }

    /// Pure policy invoked before an enabled input rule rewrites typed content.
    /// Return false when a host workflow (e.g. completion) owns the same sigil.
    /// Receives leaf-native text before the caret, never serialized offsets;
    /// must not perform I/O or re-enter the editor. Defaults to allowing rules.
    pub fn with_input_rule_filter(
        mut self,
        filter: impl Fn(super::InputRule, &str) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.input_rule_filter = Some(Arc::new(filter));
        self
    }

    /// Replace the input rules (see [`Self::with_input_rules`]).
    pub fn set_input_rules(
        &mut self,
        rules: impl IntoIterator<Item = super::input_rule::InputRule>,
    ) {
        self.input_rules = rules.into_iter().collect();
    }

    /// Check or uncheck the task item holding `block` (a list item or its
    /// text leaf); one undo step (D14). The selection is kept.
    pub fn set_task_checked(&mut self, block: BlockId, checked: bool, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        let leaf = if self.model.doc.inline(block).is_some() {
            block
        } else {
            match self.model.doc.children(block).first() {
                Some(child) => *child,
                None => return,
            }
        };
        self.model.break_coalescing();
        self.edit(
            EditOrigin::Command("set_task_checked"),
            |m| m.set_item_checked(leaf, checked).map(|_| ()),
            cx,
        );
        self.model.break_coalescing();
    }

    pub(super) fn rule_on(&self, kind: super::input_rule::RuleKind) -> bool {
        self.input_rules.iter().any(|rule| rule.0 == kind)
            && self.input_rule_filter.as_ref().is_none_or(|filter| {
                filter(
                    super::InputRule(kind),
                    self.model.caret_prefix().unwrap_or_default(),
                )
            })
    }

    pub fn is_composing(&self) -> bool {
        self.marked.is_some()
    }

    /// The headless model (document, selection, history).
    pub fn model(&self) -> &BlockEditorModel {
        &self.model
    }

    /// Document revision; bumped by every committed transaction.
    pub fn revision(&self) -> u64 {
        self.model.revision()
    }

    /// The current selection.
    pub fn selection(&self) -> &BlockSelection {
        self.model.selection()
    }

    /// Kind of the text block holding the caret, if any.
    pub fn block_kind_at_caret(&self) -> Option<BlockKind> {
        self.model.block_kind_at_caret()
    }

    /// Override caret, selection and composition colours (`BlockEditorStyle`).
    pub fn set_editor_style(&mut self, style: BlockEditorStyle, cx: &mut Context<Self>) {
        self.style = style;
        cx.notify();
    }

    /// The editor style overrides in effect.
    pub fn editor_style(&self) -> &BlockEditorStyle {
        &self.style
    }

    /// The scroll container the editor sits in (its `track_scroll` handle).
    /// With one set, the caret is scrolled into view after it moves; blocks
    /// outside the container's visible area are culled either way.
    pub fn set_scroll_handle(&mut self, handle: gpui::ScrollHandle) {
        self.scroll_handle = Some(handle);
    }

    /// Whether edits are blocked (navigation and selection still work).
    pub fn is_readonly(&self) -> bool {
        self.readonly
    }

    /// Block or allow edits.
    pub fn set_readonly(&mut self, readonly: bool, cx: &mut Context<Self>) {
        self.readonly = readonly;
        cx.notify();
    }

    /// Whether the optional toolbar is hidden. Only matters when the host
    /// shows one (`component::BlockEditor::toolbar` or `EditorToolbar`).
    pub fn is_toolbar_hidden(&self) -> bool {
        self.toolbar_hidden
    }

    /// Hide or show the optional toolbar.
    pub fn set_toolbar_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if self.toolbar_hidden != hidden {
            self.toolbar_hidden = hidden;
            cx.notify();
        }
    }

    pub(crate) fn on_toggle_toolbar(
        &mut self,
        _: &ToggleToolbar,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_toolbar_hidden(!self.toolbar_hidden, cx);
    }

    /// Focus the editor.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus_handle, cx);
    }

    /// The document as plain text for assistive technology (D8): leaves in
    /// order, one per line, inline atoms dropped. Built at most once per
    /// revision, and only asked for while accessibility is active.
    pub(crate) fn accessible_value(&self) -> SharedString {
        let revision = self.model.revision();
        if let Some((cached, value)) = &*self.a11y_value.borrow()
            && *cached == revision
        {
            return value.clone();
        }
        let doc = &self.model.doc;
        let value: SharedString = doc
            .leaves()
            .iter()
            .filter_map(|id| doc.leaf_text(*id))
            .map(|text| text.replace(ATOM_CHAR, ""))
            .collect::<Vec<_>>()
            .join("\n")
            .into();
        *self.a11y_value.borrow_mut() = Some((revision, value.clone()));
        value
    }

    pub(crate) fn snapshot(&mut self) -> Rc<Snapshot> {
        self.projection
            .set_placeholders(self.image_policy == super::ImagePolicy::Placeholder);
        let preview = self.image_resize.map(|resize| ImagePreview {
            block: resize.block,
            offset: resize.offset,
            width: resize.width,
            height: resize
                .height_ratio
                .map(|ratio| px(f32::from(resize.width) * ratio)),
        });
        self.projection.snapshot(&self.model.doc, preview)
    }

    /// Blocks that are always laid out: the selection ends, the IME
    /// composition, and their ancestors.
    pub(crate) fn pinned_blocks(&self) -> Vec<BlockId> {
        let doc = &self.model.doc;
        let mut ids = match self.model.selection() {
            BlockSelection::Text { anchor, head } => vec![anchor.block, head.block],
            BlockSelection::Blocks { anchor, head } | BlockSelection::Cells { anchor, head } => {
                vec![*anchor, *head]
            }
        };
        if let Some((block, _)) = self.marked_range() {
            ids.push(block);
        }
        // Every ancestor, so a chunk of a long list holding the caret's item
        // is pinned too.
        ids.into_iter().flat_map(|id| doc.path(id)).collect()
    }

    /// Per-leaf selected byte ranges, for painting.
    pub(crate) fn selection_ranges(&self) -> Vec<(BlockId, Range<usize>)> {
        if let Some(cells) = self.model.selected_cells() {
            return cells
                .into_iter()
                .flatten()
                .map(|c| (c, 0..self.model.doc.leaf_len(c).unwrap_or(0)))
                .collect();
        }
        let Ok(range) = self.model.doc.resolve_selection(self.model.selection()) else {
            return Vec::new();
        };
        if range.is_collapsed() {
            return Vec::new();
        }
        self.model
            .text_ranges(range)
            .into_iter()
            .map(|(id, lo, hi)| (id, lo..hi))
            .collect()
    }

    pub(crate) fn marked_range(&self) -> Option<(BlockId, Range<usize>)> {
        self.marked.as_ref().map(|m| (m.block, m.range.clone()))
    }

    pub(crate) fn show_caret(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle.is_focused(window) && self.blink_cursor.read(cx).visible()
    }

    // ---- internal edit plumbing -------------------------------------------

    pub(crate) fn after_edit(&mut self, origin: EditOrigin, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.reveal.set(true);
        self.pause_blink(cx);
        // An open find keeps its highlights in step with the text it changes.
        self.refresh_find_after_edit();
        cx.emit(BlockEditorEvent::Changed {
            revision: self.model.revision(),
            origin,
        });
        cx.emit(BlockEditorEvent::SelectionChanged);
        cx.notify();
    }

    pub(crate) fn selection_changed(&mut self, cx: &mut Context<Self>) {
        // Any move of the model selection leaves the fence line.
        self.commit_fence_edit(cx);
        self.reveal.set(true);
        self.pause_blink(cx);
        cx.emit(BlockEditorEvent::SelectionChanged);
        cx.notify();
    }

    fn pause_blink(&mut self, cx: &mut Context<Self>) {
        self.blink_cursor.update(cx, |b, cx| b.pause(cx));
    }

    pub(super) fn edit(
        &mut self,
        origin: EditOrigin,
        f: impl FnOnce(&mut BlockEditorModel) -> Result<(), CommandError>,
        cx: &mut Context<Self>,
    ) {
        if self.readonly {
            return;
        }
        self.commit_fence_edit(cx);
        let revision = self.model.revision();
        // Errors (e.g. typing into a code block, Phase 4) leave the document
        // untouched; the spike ignores them.
        let _ = f(&mut self.model);
        if self.model.revision() != revision {
            self.after_edit(origin, cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn end_composition(&mut self) {
        self.marked = None;
        if std::mem::take(&mut self.composition_open) {
            self.model.history.commit_transaction();
        }
    }

    /// Whether an IME undo group is open (tests: it must never leak).
    #[cfg(test)]
    pub(crate) fn composition_open(&self) -> bool {
        self.composition_open
    }
}

pub use code_block::CodeBlockInfo;
pub use find::FindMatch;
pub(crate) use ime::utf16_to_byte;
pub(crate) use keymap::init;
