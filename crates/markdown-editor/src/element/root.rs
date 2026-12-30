//! The editor root: one element that owns the native input, the frame layout
//! produced during prepaint, and the paint pass over it.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, App, Bounds, DefiniteLength, Edges, Element, ElementId, Entity, GlobalElementId,
    Hitbox, HitboxBehavior, InspectorElementId, IntoElement, LayoutId, Pixels, TextStyle, Window,
    div,
};
use gpui_kit::base::text::editor_host::collect_leaf_geometry;

use super::{LeafBackgrounds, QuickshellLive, paint};
use crate::{frame, projection::Snapshot, state::BlockEditorState, style::BlockEditorStyle, table};

pub(super) struct EditorRoot {
    pub(super) state: Entity<BlockEditorState>,
    pub(super) child: Option<AnyElement>,
    pub(super) backgrounds: Option<LeafBackgrounds>,
    pub(super) snapshot: Rc<Snapshot>,
    pub(super) style: BlockEditorStyle,
    pub(super) content_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(super) padding: Edges<DefiniteLength>,
    pub(super) typography: TextStyle,
    pub(super) caret_was_visible: bool,
    /// Which blocks hold a quickshell, as the host sees them.
    pub(super) quickshell_live: Option<QuickshellLive>,
}

pub(crate) struct Prepaint {
    pub(super) hitbox: Hitbox,
}

impl EditorRoot {
    /// Scroll the caret into view in the owner's scroll container, once its
    /// block has been laid out (a culled block is pinned, so it is laid out
    /// in the frame after the caret moved there).
    fn reveal_caret(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let state = self.state.read(cx);
        if !state.reveal.get() {
            return;
        }
        let (Some(handle), Some(pos)) = (state.scroll_handle.clone(), state.model.caret()) else {
            state.reveal.set(false);
            return;
        };
        let Some(caret) = state
            .frame
            .borrow()
            .caret_bounds(pos, self.style.caret_width())
        else {
            return;
        };
        state.reveal.set(false);
        // The scroll owner stays at the region edge; text and the revealed
        // caret stay inside the root's presentation inset at either scroll end.
        let padding = self
            .padding
            .to_pixels(bounds.size.map(Into::into), window.rem_size());
        let mut view = handle.bounds();
        view.origin.y += padding.top;
        view.size.height = (view.size.height - padding.top - padding.bottom).max(Pixels::ZERO);
        let mut offset = handle.offset();
        if caret.top() < view.top() {
            offset.y += view.top() - caret.top();
        } else if caret.bottom() > view.bottom() {
            offset.y -= caret.bottom() - view.bottom();
        } else {
            return;
        }
        handle.set_offset(offset);
        window.refresh();
    }

    /// Scroll the current find match into view in the owner's scroll container,
    /// once its block has been laid out.
    fn reveal_match(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let Some((block, offset)) = self.state.update(cx, |state, _| state.find_scroll.take())
        else {
            return;
        };
        let state = self.state.read(cx);
        let Some(handle) = state.scroll_handle.clone() else {
            return;
        };
        // The match sits at a point in its leaf: the leaf's own layout says
        // where its text is on the page.
        let (point, line_height) = {
            let frame = state.frame.borrow();
            let Some(leaf) = frame.leaf(block) else {
                return;
            };
            (leaf.caret_point(offset), leaf.line_height())
        };
        // The scroll owner stays at the region edge; text and the revealed
        // caret stay inside the root's presentation inset at either scroll end.
        let padding = self
            .padding
            .to_pixels(bounds.size.map(Into::into), window.rem_size());
        let mut view = handle.bounds();
        view.origin.y += padding.top;
        view.size.height = (view.size.height - padding.top - padding.bottom).max(Pixels::ZERO);
        let mut offset_y = handle.offset().y;
        if point.y < view.top() {
            offset_y += view.top() - point.y;
        } else if point.y + line_height > view.bottom() {
            offset_y -= point.y + line_height - view.bottom();
        } else {
            return;
        }
        let mut offset = handle.offset();
        offset.y = offset_y;
        handle.set_offset(offset);
        window.refresh();
    }
}

impl Element for EditorRoot {
    type RequestLayoutState = AnyElement;
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, AnyElement) {
        let mut child = self
            .child
            .take()
            .unwrap_or_else(|| div().into_any_element());
        let layout_id = child.request_layout(window, cx);
        (layout_id, child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        if let Some(backgrounds) = self.backgrounds.take() {
            let (_, geometries) = collect_leaf_geometry(backgrounds, || child.prepaint(window, cx));
            let cull = self.state.read(cx).cull.clone();
            // Swap in the complete frame; handlers read it until the next one.
            let mut frame = frame::into_frame(
                geometries,
                self.snapshot.leaves.clone(),
                &self.snapshot.tables,
            );
            frame.content = Some(self.content_bounds.get());
            // The cull measured the top-level blocks it laid out: their window
            // space tops and bottoms are where a press that misses the text
            // lands — on a block the host draws in place of the text.
            frame.blocks = cull
                .borrow()
                .measured
                .iter()
                .map(|(block, _, top, bottom)| (*block, *top, *bottom))
                .collect();
            {
                let state = self.state.read(cx);
                let doc = &state.model.doc;
                let shapes: Vec<frame::TableShape> = self
                    .snapshot
                    .tables
                    .iter()
                    .map(|(table, _)| {
                        let (aligns, widths) = match doc.kind(*table) {
                            Some(crate::kind::BlockKindData::Table { aligns, widths }) => {
                                (aligns.clone(), widths.clone())
                            }
                            _ => (Vec::new(), Vec::new()),
                        };
                        frame::TableShape {
                            table: *table,
                            grid: table::grid(doc, *table),
                            aligns,
                            widths,
                        }
                    })
                    .collect();
                // gpui-kit's cell padding is `px_3`: 0.75rem.
                let pad = window.rem_size() * 0.75;
                let right = frame.content.map(|c| c.right());
                frame.layout_tables(&shapes, pad, right);
            }
            *self.state.read(cx).frame.borrow_mut() = frame;
            let mask = window.content_mask().bounds;
            let content = self.content_bounds.get();
            let geometry_changed = cull.borrow_mut().set_geometry(
                content.size.width,
                window.rem_size(),
                &self.typography,
            );
            // Retain a visible caret or an existing reveal request, but do not
            // interrupt manual scrolling. Wait for fresh spacer positions.
            if geometry_changed {
                if self.caret_was_visible {
                    self.state.read(cx).reveal.set(true);
                }
            } else {
                self.reveal_caret(bounds, window, cx);
                self.reveal_match(bounds, window, cx);
            }
            if geometry_changed || cull.borrow_mut().finish_frame(content, mask) {
                // Geometry changed or scrolling left the laid-out span.
                let state = self.state.clone();
                window.on_next_frame(move |_, cx| state.update(cx, |_, cx| cx.notify()));
            }
        } else {
            child.prepaint(window, cx);
        }
        Prepaint {
            hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal),
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut AnyElement,
        prepaint: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        paint::paint(self, bounds, child, prepaint, window, cx);
    }
}
