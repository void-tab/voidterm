//! `BlockEditor`'s render pass: snapshot the state, lay out the cull units,
//! render each one, then hand the frame to the root element.

use std::{cell::Cell, collections::HashMap, ops::Range, rc::Rc, sync::Arc};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, CursorStyle, Entity, FocusHandle, HighlightStyle, Hsla,
    InteractiveElement, IntoElement, ParentElement, Pixels, Refineable, Rems, RenderOnce, Role,
    SharedString, StatefulInteractiveElement, Style, Styled, TextStyle, Window, canvas, div, px,
};
use gpui_kit::assets::IconName;
use gpui_kit::base::text::editor_host::{BlockNode, CodeBlock, FlowPosition, RenderContext};
use gpui_kit::base::{MarkdownExtensions, StyledExt as _, Theme};
use gpui_kit::component::Icon;

use super::{
    BlockEditor, LIST_CHUNK, LeafBackgrounds, QuickshellResolver, SnippetResolver, block_role,
    code::{fence_row, plain_code_refinement},
    root::EditorRoot,
};
use crate::{
    cull::{CullState, Measured, UnitDesc},
    fence::{FenceBounds, FenceLine},
    id::BlockId,
    kind::BlockKindData,
    projection::Snapshot,
    state::BlockEditorState,
    style::BlockEditorStyle,
};

type FenceLines = (BlockId, (String, Option<usize>), (String, Option<usize>));
type FenceStyle = (Hsla, Hsla, Rems);
type ListItems = HashMap<BlockId, Rc<[BlockId]>>;

impl RenderOnce for BlockEditor {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::global(cx);
        // Links are followed by the editor itself (Cmd/Ctrl-click); the shared
        // renderer must never open a URL on its own.
        let render_cx = RenderContext::from_app(cx).on_link_click(|_, _, _, _| {});
        let render_cx = match (
            self.state.read(cx).image_policy(),
            self.image_source.clone(),
        ) {
            (crate::ImagePolicy::Load, Some(resolve)) => {
                render_cx.with_image_source(move |uri| resolve(uri))
            }
            _ => render_cx,
        };
        let text_style = render_cx.style().clone();
        // A revealed code fence is plain document text (no code-block
        // background) in the code block's place; read its colours and the
        // inter-block gap before the render context is consumed.
        let fence_style: FenceStyle = (
            render_cx.style().muted_foreground(),
            render_cx.style().foreground(),
            render_cx.style().paragraph_gap(),
        );
        // A revealed code block is its source, not a code surface: no
        // background, border or vertical padding, so it reads as lines of
        // text between its fences. It keeps the mono font and syntax colours.
        let plain_code_style = text_style.clone().with_code_block(plain_code_refinement());
        // ANSI snippets paint through the code block's own text run. Reverse
        // video needs concrete colours for the code surface.
        let snippet_colors = (
            render_cx.style().foreground(),
            render_cx.style().code_background(),
        );
        let mut style = self.state.read(cx).style.resolved(&theme.tokens);
        if style.selection_is_default() {
            style = style.with_selection(text_style.selection());
        }
        let caret_was_visible = caret_was_visible(&self.state, &style, cx);
        // The code block that shows its fence: its source is rendered as
        // plain lines, and a whole-block selection is painted by the view.
        let revealed = self.state.read(cx).revealed_code_block(window);
        let inputs = snapshot_state(&self.state, &style, revealed, cx);

        // Match the native root's effective inherited/instance typography
        // before deriving body-relative node metrics and culling geometry.
        let mut typography = window.text_style();
        typography.refine(&self.style.text);
        let body_font_size = typography.font_size.to_pixels(window.rem_size());
        let mut node_cx = render_cx
            .with_markdown_extensions(inputs.extensions.clone())
            .with_body_font_size(body_font_size);
        // A wiki link is an atom in the text flow: the renderer paints it in
        // the colour the leaf's ranges name, over the link styling its
        // projection carries. A find match is a range in the same leaf, and
        // the two share one list per leaf: the renderer keeps the last range
        // for a piece of text, so a link and a match over it cannot both
        // keep their colour.
        for (key, ranges) in inputs.foregrounds.iter() {
            node_cx = node_cx.with_foreground_ranges(*key, ranges.clone());
        }
        let (cull, revision) = {
            let state = self.state.read(cx);
            (state.cull.clone(), state.model.revision())
        };
        // Obsidian Live Preview: the code block holding the caret shows its
        // Markdown fence (and info string) while the caret is inside it. The
        // fence lines are editable; the editor state owns their text/caret.
        let (fence_lines, fence_bounds, fence_caret_visible) = {
            let state = self.state.read(cx);
            // Bounds are repainted below; clear stale ones for the frames
            // where no fence shows.
            state.fence_bounds.clear();
            let lines = revealed.and_then(|block| {
                Some((
                    block,
                    state.fence_display(block, FenceLine::Opening)?,
                    state.fence_display(block, FenceLine::Closing)?,
                ))
            });
            let caret_visible = state.fence_edit().is_some() && state.show_caret(window, cx);
            (lines, state.fence_bounds.clone(), caret_visible)
        };
        let children = {
            let render = EditorRender {
                state: &self.state,
                snapshot: &inputs.snapshot,
                node_cx: &node_cx,
                snippet_source: &self.snippet_source,
                quickshell_source: &self.quickshell_source,
                snippet_colors,
                theme: &theme,
                style: &style,
                fence_lines,
                fence_bounds: &fence_bounds,
                fence_caret_visible,
                plain_code_style: &plain_code_style,
                fence_style,
                body_font_size,
                revealed_callout: inputs.revealed_callout,
            };
            build_children(
                &render,
                &cull,
                revision,
                &inputs.keep,
                inputs.list_items,
                window,
                cx,
            )
        };

        let content_bounds = Rc::new(Cell::new(Bounds::default()));
        build_root(
            self,
            inputs.focus,
            inputs.snapshot,
            inputs.backgrounds,
            style,
            typography,
            caret_was_visible,
            content_bounds,
            children,
            window,
            cx,
        )
    }
}

/// Read the prior frame before request_layout can reset shared text layouts.
/// Manual scrolling must not become a reflow reveal request.
fn caret_was_visible(state: &Entity<BlockEditorState>, style: &BlockEditorStyle, cx: &App) -> bool {
    let state = state.read(cx);
    state
        .scroll_handle
        .as_ref()
        .zip(state.model.caret())
        .is_some_and(|(handle, pos)| {
            state
                .frame
                .borrow()
                .caret_bounds(pos, style.caret_width())
                .is_some_and(|caret| handle.bounds().contains(&caret.center()))
        })
}

/// The state read once per render: selection backgrounds, the projection and
/// the cull inputs that depend on it.
struct SnapshotState {
    focus: FocusHandle,
    snapshot: Rc<Snapshot>,
    backgrounds: LeafBackgrounds,
    /// The ranges to paint over the text, per leaf: the wiki links and the
    /// find matches.
    foregrounds: HashMap<u64, Vec<(Range<usize>, Hsla)>>,
    extensions: Arc<MarkdownExtensions>,
    keep: Vec<BlockId>,
    list_items: Option<ListItems>,
    revealed_callout: Option<BlockId>,
}

fn snapshot_state(
    state: &Entity<BlockEditorState>,
    style: &BlockEditorStyle,
    revealed: Option<BlockId>,
    cx: &mut App,
) -> SnapshotState {
    state.update(cx, |state, _| {
        let snapshot = state.snapshot();
        let mut backgrounds: LeafBackgrounds = HashMap::new();
        for (block, range) in state.selection_ranges() {
            // A selected code block is painted by the view: one band over
            // the fences and the code. The renderer's band would tint the
            // same lines a second time, and the selection colour is
            // translucent.
            if revealed == Some(block) && state.code_block_selected(block) {
                continue;
            }
            // Atoms paint whole (O(1) lookup, not a scan of the leaves).
            let range = match state.model.doc.get(block).map(|e| &e.content) {
                Some(crate::document::BlockContent::Atom(_)) => {
                    0..state.model.doc.leaf_len(block).unwrap_or(range.end)
                }
                _ => range,
            };
            backgrounds
                .entry(block.as_u64())
                .or_default()
                .push((range, style.selection()));
        }
        let revealed_callout = state.model.caret().and_then(|caret| {
            state.model.doc.path(caret.block).into_iter().find(|id| {
                matches!(
                    state.model.doc.kind(*id),
                    Some(BlockKindData::Callout { callout }) if callout.collapsed()
                )
            })
        });
        // The ranges the renderer paints over the text: the wiki links, and
        // the find matches. The current match keeps the text's own colour and
        // the others are dimmer, so the one in hand reads at a glance.
        let mut foregrounds: HashMap<u64, Vec<(Range<usize>, Hsla)>> = HashMap::new();
        for (block, ranges) in snapshot.wiki_links.iter() {
            foregrounds.entry(block.as_u64()).or_default().extend(
                ranges
                    .iter()
                    .map(|range| (range.clone(), style.wiki_link())),
            );
        }
        for (block, ranges) in state.find_ranges() {
            foregrounds
                .entry(block.as_u64())
                .or_default()
                .extend(ranges.into_iter().map(|(range, current)| {
                    (
                        range,
                        if current {
                            style.find_current()
                        } else {
                            style.find_match()
                        },
                    )
                }));
        }
        SnapshotState {
            focus: state.focus_handle.clone(),
            snapshot,
            backgrounds,
            foregrounds,
            extensions: state.model.doc.extensions.clone(),
            keep: state.pinned_blocks(),
            revealed_callout,
            // Only needed to rebuild the cached cull units.
            list_items: (!state.cull.borrow().index.is_current(state.model.revision())).then(
                || {
                    let doc = &state.model.doc;
                    doc.children(doc.root)
                        .iter()
                        .filter(|id| {
                            matches!(doc.kind(**id), Some(BlockKindData::List { .. }))
                                && doc.children(**id).len() > LIST_CHUNK
                        })
                        .map(|id| (*id, Rc::<[BlockId]>::from(doc.children(*id))))
                        .collect::<HashMap<_, _>>()
                },
            ),
        }
    })
}

/// The immutable half of a render, shared by every unit.
struct EditorRender<'a> {
    state: &'a Entity<BlockEditorState>,
    snapshot: &'a Snapshot,
    node_cx: &'a RenderContext,
    snippet_source: &'a Option<SnippetResolver>,
    quickshell_source: &'a Option<QuickshellResolver>,
    snippet_colors: (Hsla, Hsla),
    theme: &'a Theme,
    style: &'a BlockEditorStyle,
    fence_lines: Option<FenceLines>,
    fence_bounds: &'a FenceBounds,
    fence_caret_visible: bool,
    plain_code_style: &'a gpui_kit::base::TextViewStyle,
    fence_style: FenceStyle,
    /// The body text size, which the callout header indents by.
    body_font_size: Pixels,
    /// The collapsed callout the caret is inside: it shows its body while
    /// the caret is in it, so the caret is never somewhere invisible.
    revealed_callout: Option<BlockId>,
}

/// Cull units: each top-level node, except that a long top-level list is split
/// into chunks of `LIST_CHUNK` items, each rendered as a list of its own
/// (continuing the numbering, no gap between chunks). Rebuilt per revision.
fn rebuild_cull_units(
    cull_state: &mut CullState,
    snapshot: &Snapshot,
    list_items: Option<ListItems>,
    revision: u64,
) {
    let Some(list_items) = list_items else {
        return;
    };
    let nodes: Vec<&BlockNode> = snapshot
        .blocks
        .iter()
        .flat_map(|b| b.nodes.iter())
        .collect();
    let mut units = Vec::with_capacity(nodes.len());
    let mut node_ix = 0;
    for (block_ix, block) in snapshot.blocks.iter().enumerate() {
        for (node_in_block, node) in block.nodes.iter().enumerate() {
            let flow = FlowPosition::at(&nodes, node_ix, false);
            let unit = |id, items| UnitDesc {
                id,
                block: block_ix,
                node: node_in_block,
                node_ix,
                items,
                flow,
            };
            match (node, list_items.get(&block.id)) {
                (BlockNode::List { children, .. }, Some(ids)) if ids.len() == children.len() => {
                    for start in (0..ids.len()).step_by(LIST_CHUNK) {
                        let range = start..(start + LIST_CHUNK).min(ids.len());
                        units.push(unit(ids[start], Some((range, ids.clone()))));
                    }
                }
                _ => units.push(unit(block.id, None)),
            }
            node_ix += 1;
        }
    }
    cull_state.index.rebuild(
        revision,
        units.iter().map(|u| {
            let covered: &[BlockId] = match &u.items {
                Some((range, ids)) => &ids[range.clone()],
                None => &[],
            };
            (u.id, covered)
        }),
        &cull_state.heights,
    );
    cull_state.units = units;
    cull_state.node_count = nodes.len();
}

/// Lay out the visible and pinned units, leaving spacers for the rest.
fn build_children(
    r: &EditorRender,
    cull: &Rc<std::cell::RefCell<CullState>>,
    revision: u64,
    keep: &[BlockId],
    list_items: Option<ListItems>,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let mut children: Vec<AnyElement> = Vec::new();
    {
        let mut cull_state = cull.borrow_mut();
        cull_state.measured.clear();
        let window_span = cull_state.visible.map(|(top, bottom)| {
            // Overscan two viewports each way, so a fast scroll stays
            // within laid-out blocks until the next frame catches up.
            let margin = ((bottom - top) * 2.).max(px(600.));
            (top - margin, bottom + margin)
        });
        let cull_state = &mut *cull_state;
        rebuild_cull_units(&mut *cull_state, r.snapshot, list_items, revision);
        let units = &cull_state.units;
        let count = cull_state.node_count;
        let index = &cull_state.index;
        let n = units.len();
        // Units to lay out: the visible range (binary search over the
        // prefix sums) plus pinned units (selection ends, IME).
        let (first, last) = match window_span {
            None => (0, n),
            Some((top, bottom)) => {
                let first = index.find(top.max(px(0.))).min(n);
                (first, (index.find(bottom) + 1).min(n).max(first))
            }
        };
        let mut wanted: Vec<usize> = keep
            .iter()
            .filter_map(|id| index.unit_of.get(id).copied())
            .filter(|ix| *ix < first || *ix >= last)
            .collect();
        wanted.extend(first..last);
        wanted.sort_unstable();
        wanted.dedup();
        let mut cursor = px(0.);
        let mut rendered = 0;
        for unit_ix in wanted {
            let unit = &units[unit_ix];
            let top = index.prefix(unit_ix);
            if top > cursor {
                children.push(div().h(top - cursor).into_any_element());
            }
            cursor = top + index.height(unit_ix);
            rendered += 1;
            let is_last_node = unit.node_ix + 1 == count;
            children.push(render_unit(
                r,
                cull,
                unit_ix,
                unit,
                UnitFlow {
                    is_last_node,
                    flow: unit.flow,
                },
                window,
                cx,
            ));
        }
        let total = index.prefix(n);
        if total > cursor {
            children.push(div().h(total - cursor).into_any_element());
        }
        cull_state.rendered = rendered;
    }
    children
}

/// Where a cull unit sits in its parent's flow.
struct UnitFlow {
    is_last_node: bool,
    flow: FlowPosition,
}

/// One cull unit: a top-level node, or a chunk of a long list. Returns the
/// `Measured` wrapper that reports its laid-out geometry.
fn render_unit(
    r: &EditorRender,
    cull: &Rc<std::cell::RefCell<CullState>>,
    unit_ix: usize,
    unit: &UnitDesc,
    UnitFlow { is_last_node, flow }: UnitFlow,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let node_ix = unit.node_ix;
    let node = &r.snapshot.blocks[unit.block].nodes[unit.node];
    // A top-level code block whose info string names an ANSI snippet is
    // painted from the snippet instead of the syntax highlighter. Other
    // blocks keep the app-wide highlighter.
    let snippet_cx = r.snippet_source.as_ref().and_then(|resolve| {
        let BlockNode::CodeBlock(code) = node else {
            return None;
        };
        let meta = code.meta()?;
        let id = crate::fence_meta::snippet_id(&meta)?;
        resolve(id)?;
        let resolve = Arc::clone(resolve);
        let snippet_colors = r.snippet_colors;
        Some(
            (*r.node_cx)
                .clone()
                .with_code_block_highlighter(snippet_highlighter(resolve, snippet_colors)),
        )
    });
    let node_cx = snippet_cx.as_ref().unwrap_or(r.node_cx);
    // A quickshell block — one whose fence says `qs` — shows the
    // host's shell in the note's place, not the block's text.
    let inline = match (node, r.quickshell_source.as_ref()) {
        (BlockNode::CodeBlock(code), Some(resolve)) => code
            .lang()
            .filter(|lang| lang == crate::language::QUICKSHELL)
            .and_then(|_| resolve(unit.id)),
        _ => None,
    };
    let element = match (&unit.items, node) {
        (
            Some((range, ids)),
            BlockNode::List {
                children: items,
                ordered,
                start,
                ..
            },
        ) => {
            let last_chunk = range.end == ids.len();
            let chunk = BlockNode::List {
                children: items[range.clone()].to_vec(),
                ordered: *ordered,
                start: if *ordered {
                    Some(start.unwrap_or(1) + range.start as u32)
                } else {
                    *start
                },
                span: None,
            };
            let flow = if range.start == 0 {
                flow
            } else {
                flow.first(false)
            };
            chunk.render(
                node_ix,
                // Inner chunks drop the list's bottom gap.
                flow.last(!last_chunk || is_last_node),
                node_cx,
                window,
                cx,
            )
        }
        _ => match inline {
            Some(element) => element,
            // The renderer paints the language in the code block's top-right
            // corner and keeps room above the first line for it, the way
            // Obsidian's live preview does. The block keeps its language, so
            // the renderer paints it and the app-wide highlighter resolves
            // the grammar from it. The wrapper gives the block a box to
            // measure.
            None => match node {
                BlockNode::CodeBlock(_) => div()
                    .debug_selector(|| "code-block".into())
                    .child(node.render(node_ix, flow.last(is_last_node), node_cx, window, cx))
                    .into_any_element(),
                _ => node.render(node_ix, flow.last(is_last_node), node_cx, window, cx),
            },
        },
    };
    let element = match r.snapshot.blocks[unit.block].callout.as_ref() {
        Some(callout) => render_callout(r, callout, element, r.revealed_callout == Some(unit.id)),
        None => element,
    };
    let element = if let Some((block, open, close)) = &r.fence_lines
        && *block == unit.id
        && matches!(node, BlockNode::CodeBlock(_))
    {
        render_fence_block(
            r,
            unit,
            node,
            is_last_node,
            flow,
            node_cx,
            open,
            close,
            window,
            cx,
        )
    } else {
        element
    };
    // Per-block accessibility node around the rendered block.
    let element = match block_role(node) {
        Some((role, level)) => div()
            .id(("block", unit.id.as_u64() as usize))
            .role(role)
            .when_some(level, |this, level| this.aria_level(level))
            .child(element)
            .into_any_element(),
        None => element,
    };
    Measured {
        id: unit.id,
        index: unit_ix,
        state: cull.clone(),
        child: Some(element),
    }
    .into_any_element()
}

/// A callout: the quote it is, with a header row (icon and title) above it
/// and its accent over the quote's own rule. A collapsed callout shows the
/// header alone, unless the caret is inside it.
fn render_callout(
    r: &EditorRender,
    callout: &crate::callout::Callout,
    quote: AnyElement,
    revealed: bool,
) -> AnyElement {
    let accent = r.style.callout_tone(callout.tone());
    let muted = r.style.muted_foreground();
    let indent = r.body_font_size * 0.9;
    let chevron = match (callout.foldable(), callout.collapsed() && !revealed) {
        (true, true) => Some(IconName::ChevronRight),
        (true, false) => Some(IconName::ChevronDown),
        (false, _) => None,
    };
    let header = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .pl(indent)
        .pb(px(2.))
        .text_color(accent)
        .when_some(chevron, |this, chevron| {
            this.child(Icon::new(chevron).size(px(14.)).text_color(muted))
        })
        .child(Icon::new(callout.icon()).size(px(16.)).text_color(accent))
        .child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(callout.title()),
        );
    div()
        .relative()
        .w_full()
        .child(header)
        .when(revealed || !callout.collapsed(), |this| this.child(quote))
        // The quote draws its own rule in the border colour; the callout's
        // accent goes over it.
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .h_full()
                .w(px(2.))
                .bg(accent),
        )
        .into_any_element()
}

/// The highlighter a code block with an ANSI snippet is painted with.
///
/// The block's text is the snippet's text as it was captured, edited: the
/// snippet paints what is still its own, and the text the user added or
/// removed does not break the rest of the block.
fn snippet_highlighter(
    resolve: SnippetResolver,
    colors: (Hsla, Hsla),
) -> impl Fn(&CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> + Send + Sync + 'static {
    move |block| {
        let Some(meta) = block.meta() else {
            return Vec::new();
        };
        let Some(id) = crate::fence_meta::snippet_id(&meta) else {
            return Vec::new();
        };
        let Some(snippet) = resolve(id) else {
            return Vec::new();
        };
        crate::ansi::highlight_runs_aligned(&snippet, &block.code(), colors.0, colors.1)
    }
}

/// A code block whose fence is revealed: its source lines between editable
/// fence rows, without the code surface's container.
#[allow(clippy::too_many_arguments)]
fn render_fence_block(
    r: &EditorRender,
    unit: &UnitDesc,
    node: &BlockNode,
    is_last_node: bool,
    flow: FlowPosition,
    node_cx: &RenderContext,
    open: &(String, Option<usize>),
    close: &(String, Option<usize>),
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let node_ix = unit.node_ix;
    // Render the code as its source lines, without the code surface's
    // container, and without the inter-block gap so the closing fence sits
    // against it; the wrapper owns the gap.
    let inner = match node {
        BlockNode::CodeBlock(code) => {
            // Clear the language so the renderer draws no corner badge (the
            // editable opening fence shows it), and keep the leaf key for
            // selection and caret geometry. Meta stays for ANSI snippets.
            let plain = CodeBlock::from_code(code.code(), None::<SharedString>)
                .with_meta(code.meta())
                .with_leaf_key(unit.id.as_u64());
            let plain_cx = (*node_cx).clone().with_style(r.plain_code_style.clone());
            BlockNode::CodeBlock(plain).render(node_ix, flow.last(true), &plain_cx, window, cx)
        }
        _ => unreachable!("a revealed fence is a code block"),
    };
    let gap = (!is_last_node).then(|| r.fence_style.2.to_pixels(window.rem_size()));
    let typography = &r.theme.tokens.typography;
    let mono = typography.mono.clone();
    let mono_size = typography.mono_md.size;
    // The fence line being edited reads at full text colour.
    let row_color = |caret: Option<usize>| {
        if caret.is_some() {
            r.fence_style.1
        } else {
            r.fence_style.0
        }
    };
    // A whole-block selection covers the fences as well as the code, so
    // deleting or copying the block takes its backticks with it. The band
    // is the block's: one rectangle over the fences and the code between
    // them, not a band per row. Rows of different widths, at different
    // indents, read as a broken selection.
    let selected = r.state.read(cx).code_block_selected(unit.id);
    let selection = r.style.selection();
    let (open_text, open_caret) = open;
    let (close_text, close_caret) = close;
    div()
        .w_full()
        .flex()
        .flex_col()
        .debug_selector(|| "code-fence-block".into())
        .when(selected, |this| this.bg(selection))
        .child(fence_row(
            open_text.clone(),
            *open_caret,
            true,
            r.fence_caret_visible,
            mono.clone(),
            mono_size,
            row_color(*open_caret),
            r.fence_style.1,
            r.fence_bounds.opening.clone(),
        ))
        .child(inner)
        .child(fence_row(
            close_text.clone(),
            *close_caret,
            false,
            r.fence_caret_visible,
            mono,
            mono_size,
            row_color(*close_caret),
            r.fence_style.1,
            r.fence_bounds.closing.clone(),
        ))
        .when_some(gap, |this, gap| this.pb(gap))
        .into_any_element()
}

/// The native input root around the rendered blocks, and the root element
/// that owns the frame, caret and mouse handling.
#[allow(clippy::too_many_arguments)]
fn build_root(
    editor: BlockEditor,
    focus: FocusHandle,
    snapshot: Rc<Snapshot>,
    backgrounds: LeafBackgrounds,
    style: BlockEditorStyle,
    typography: TextStyle,
    caret_was_visible: bool,
    content_bounds: Rc<Cell<Bounds<Pixels>>>,
    children: Vec<AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let measured_content = content_bounds.clone();
    let mut root_style = Style::default();
    root_style.refine(&editor.style);
    let s = &editor.state;
    div()
        .id("block-editor")
        // D8: one multi-line text input over the document; the value is
        // built only while accessibility is active (cached per revision).
        .role(Role::MultilineTextInput)
        .when(window.is_a11y_active() || cfg!(test), |this| {
            this.aria_value(editor.state.read(cx).accessible_value())
        })
        // The editor's keys are the editor's. Its bindings claim the keys a
        // shell needs too (Enter, the arrows, Backspace), and a key that a
        // binding claims never reaches the element's own key handler. So the
        // editor's context is the editor's only while the editor has the
        // keyboard: a quickshell in the note takes the keys, and the note
        // keeps them.
        .key_context(if focus.is_focused(window) {
            editor.state.read(cx).key_context()
        } else {
            "BlockEditorIdle"
        })
        .track_focus(&focus)
        // Typing dismisses an open menu before the keystroke edits the
        // document (the menu never takes focus, so keys otherwise land
        // behind it).
        .on_key_down({
            let state = editor.state.clone();
            move |event, _, cx| {
                let escape = event.keystroke.key == "escape";
                let (menu, fence) = {
                    let state = state.read(cx);
                    (state.context_menu_open(), state.fence_edit().is_some())
                };
                if !menu && !(escape && fence) {
                    return;
                }
                state.update(cx, |state, cx| {
                    if menu {
                        state.close_context_menu(cx);
                    }
                    if escape && fence {
                        state.commit_fence_edit(cx);
                    }
                });
            }
        })
        .cursor(
            if editor.state.read(cx).table_resize.is_some()
                || editor.state.read(cx).pointer_table_resize
            {
                CursorStyle::ResizeLeftRight
            } else if editor.state.read(cx).pointer_resize
                || editor.state.read(cx).image_resize.is_some()
            {
                CursorStyle::ResizeUpLeftDownRight
            } else if editor.state.read(cx).grip_hover {
                CursorStyle::OpenHand
            } else if editor.state.read(cx).pointer_hand {
                CursorStyle::PointingHand
            } else {
                CursorStyle::IBeam
            },
        )
        .w_full()
        .on_action(window.listener_for(s, BlockEditorState::on_backspace))
        .on_action(window.listener_for(s, BlockEditorState::on_delete))
        .on_action(window.listener_for(s, BlockEditorState::on_delete_word_left))
        .on_action(window.listener_for(s, BlockEditorState::on_delete_word_right))
        .on_action(window.listener_for(s, BlockEditorState::on_delete_to_line_start))
        .on_action(window.listener_for(s, BlockEditorState::on_delete_to_line_end))
        .on_action(window.listener_for(s, BlockEditorState::on_move_paragraph_start))
        .on_action(window.listener_for(s, BlockEditorState::on_move_paragraph_end))
        .on_action(window.listener_for(s, BlockEditorState::on_select_paragraph_start))
        .on_action(window.listener_for(s, BlockEditorState::on_select_paragraph_end))
        .on_action(window.listener_for(s, BlockEditorState::on_enter))
        .on_action(window.listener_for(s, BlockEditorState::on_structural_enter))
        .on_action(window.listener_for(s, BlockEditorState::on_soft_break))
        .on_action(window.listener_for(s, BlockEditorState::on_exit_block))
        .on_action(window.listener_for(s, BlockEditorState::on_move_left))
        .on_action(window.listener_for(s, BlockEditorState::on_move_right))
        .on_action(window.listener_for(s, BlockEditorState::on_move_up))
        .on_action(window.listener_for(s, BlockEditorState::on_move_down))
        .on_action(window.listener_for(s, BlockEditorState::on_move_home))
        .on_action(window.listener_for(s, BlockEditorState::on_move_end))
        .on_action(window.listener_for(s, BlockEditorState::on_select_left))
        .on_action(window.listener_for(s, BlockEditorState::on_move_word_left))
        .on_action(window.listener_for(s, BlockEditorState::on_move_word_right))
        .on_action(window.listener_for(s, BlockEditorState::on_select_word_left))
        .on_action(window.listener_for(s, BlockEditorState::on_select_word_right))
        .on_action(window.listener_for(s, BlockEditorState::on_select_right))
        .on_action(window.listener_for(s, BlockEditorState::on_select_up))
        .on_action(window.listener_for(s, BlockEditorState::on_select_down))
        .on_action(window.listener_for(s, BlockEditorState::on_select_home))
        .on_action(window.listener_for(s, BlockEditorState::on_select_end))
        .on_action(window.listener_for(s, BlockEditorState::on_move_doc_start))
        .on_action(window.listener_for(s, BlockEditorState::on_move_doc_end))
        .on_action(window.listener_for(s, BlockEditorState::on_select_doc_start))
        .on_action(window.listener_for(s, BlockEditorState::on_select_doc_end))
        .on_action(window.listener_for(s, BlockEditorState::on_select_all))
        .on_action(window.listener_for(s, BlockEditorState::on_undo))
        .on_action(window.listener_for(s, BlockEditorState::on_redo))
        .on_action(window.listener_for(s, BlockEditorState::on_normal_text))
        .on_action(window.listener_for(s, BlockEditorState::on_table_insert_column_left))
        .on_action(window.listener_for(s, BlockEditorState::on_table_insert_column_right))
        .on_action(window.listener_for(s, BlockEditorState::on_table_insert_row_above))
        .on_action(window.listener_for(s, BlockEditorState::on_table_insert_row_below))
        .on_action(window.listener_for(s, BlockEditorState::on_table_delete_line))
        .on_action(window.listener_for(s, BlockEditorState::on_close_table_menu))
        .on_action(window.listener_for(s, BlockEditorState::on_toggle_bold))
        .on_action(window.listener_for(s, BlockEditorState::on_toggle_toolbar))
        .on_action(window.listener_for(s, BlockEditorState::on_close_context_menu))
        .on_action(window.listener_for(s, BlockEditorState::on_toggle_italic))
        .on_action(window.listener_for(s, BlockEditorState::on_edit_link))
        .on_action(window.listener_for(s, BlockEditorState::on_toggle_code))
        .on_action(window.listener_for(s, BlockEditorState::on_indent))
        .on_action(window.listener_for(s, BlockEditorState::on_outdent))
        .on_action(window.listener_for(s, BlockEditorState::on_copy))
        .on_action(window.listener_for(s, BlockEditorState::on_cut))
        .on_action(window.listener_for(s, BlockEditorState::on_paste))
        .on_action(window.listener_for(s, BlockEditorState::on_native_paste))
        .on_action(window.listener_for(s, BlockEditorState::on_paste_plain))
        .children(crate::table_ui::render_menu(&editor.state, cx))
        .children(crate::context_menu::render_context_menu(&editor.state, cx))
        .child(EditorRoot {
            state: editor.state.clone(),
            quickshell_live: editor.quickshell_live.clone(),
            child: Some(
                div()
                    .w_full()
                    .refine_style(&editor.style)
                    .child(
                        div().relative().w_full().children(children).child(
                            canvas(
                                move |bounds, _, _| measured_content.set(bounds),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                        ),
                    )
                    .into_any_element(),
            ),
            content_bounds,
            padding: root_style.padding,
            typography,
            caret_was_visible,
            backgrounds: Some(backgrounds),
            snapshot,
            style,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ansi::parse_ansi_str;

    fn highlighter(snippet: &str) -> impl Fn(&CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> {
        let snippet = Arc::new(parse_ansi_str(snippet));
        snippet_highlighter(
            Arc::new(move |_| Some(Arc::clone(&snippet))),
            (Hsla::default(), Hsla::default()),
        )
    }

    /// A code block whose fence names a snippet.
    fn block(code: &str) -> CodeBlock {
        CodeBlock::from_code(code, None::<SharedString>).with_meta(Some("id=abc".into()))
    }

    #[test]
    fn an_edited_snippet_block_keeps_the_snippets_colours() {
        let styles = highlighter("\x1b[31mred\x1b[0m")(&block("red!"));
        assert_eq!(styles.len(), 1, "{styles:?}");
        assert_eq!(styles[0].0, 0..4);
        assert!(
            styles[0].1.color.is_some(),
            "the snippet's colour is painted"
        );
    }

    #[test]
    fn a_block_that_is_no_longer_the_snippet_paints_nothing() {
        let styles = highlighter("\x1b[31mred\x1b[0m")(&block("something else"));
        assert!(styles.is_empty(), "{styles:?}");
    }

    #[test]
    fn a_block_without_a_snippet_paints_nothing() {
        let highlighter = highlighter("\x1b[31mred\x1b[0m");
        let no_meta = CodeBlock::from_code("red", None::<SharedString>);
        assert!(highlighter(&no_meta).is_empty());
        // A meta that names no snippet: the host's token, not an id.
        let other_meta =
            CodeBlock::from_code("red", None::<SharedString>).with_meta(Some("out=1".into()));
        assert!(highlighter(&other_meta).is_empty());
    }
}
