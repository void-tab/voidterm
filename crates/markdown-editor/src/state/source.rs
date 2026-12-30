//! Source capture and document access.

use super::*;

impl BlockEditorState {
    /// Builder: initial Markdown.
    pub fn with_source(mut self, source: &str) -> Self {
        let _ = self.model.set_source(source);
        self.projection.invalidate();
        self
    }

    /// Replace the content. No `Changed` event; clears history.
    pub fn set_source(&mut self, source: &str, cx: &mut Context<Self>) -> Result<(), SharedString> {
        self.fence_edit = None;
        self.fence_drag = None;
        self.image_resize = None;
        self.model.set_source(source)?;
        self.marked = None;
        self.composition_open = false;
        self.pending_paste = None;
        self.projection.invalidate();
        cx.notify();
        Ok(())
    }

    /// The document as canonical Markdown.
    pub fn source(&self) -> String {
        self.model.source()
    }

    /// Shared canonical source, materialized at most once per revision.
    pub fn source_snapshot(&self) -> crate::SourceSnapshot {
        self.model.source_snapshot()
    }

    pub fn capture_caret(&self) -> Result<crate::CapturedRange, crate::CapturedRangeError> {
        self.model.capture_caret()
    }

    pub fn capture_selection(&self) -> Result<crate::CapturedRange, crate::CapturedRangeError> {
        self.model.capture_selection()
    }

    pub fn capture_suffix(
        &self,
        len: usize,
    ) -> Result<crate::CapturedRange, crate::CapturedRangeError> {
        self.model.capture_suffix(len)
    }

    pub fn capture_leaf_range(
        &self,
        range: std::ops::Range<usize>,
    ) -> Result<crate::CapturedRange, crate::CapturedRangeError> {
        self.model.capture_leaf_range(range)
    }

    /// Configure presentation/resource admission without mutating the document.
    pub fn with_image_policy(mut self, policy: crate::ImagePolicy) -> Self {
        self.image_policy = policy;
        self
    }

    pub fn set_image_policy(&mut self, policy: crate::ImagePolicy, cx: &mut Context<Self>) {
        self.image_policy = policy;
        self.projection.invalidate();
        cx.notify();
    }

    pub fn image_policy(&self) -> crate::ImagePolicy {
        self.image_policy
    }

    pub fn caret_prefix_snapshot(&self) -> Option<SharedString> {
        self.model.caret_prefix_snapshot()
    }

    pub fn caret_prefix(&self) -> Option<&str> {
        self.model.caret_prefix()
    }

    pub fn is_capture_current(&self, range: &crate::CapturedRange) -> bool {
        self.model.is_capture_current(range)
    }

    pub fn replace_captured(
        &mut self,
        range: &mut crate::CapturedRange,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), crate::CapturedRangeError> {
        if self.readonly || self.marked.is_some() {
            return Err(crate::CapturedRangeError::Stale);
        }
        self.model.replace_captured(range, text)?;
        self.after_edit(EditOrigin::Api, cx);
        Ok(())
    }

    pub fn select_end(&mut self, cx: &mut Context<Self>) -> Result<(), crate::SelectionError> {
        self.model.select_end()?;
        self.selection_changed(cx);
        Ok(())
    }

    /// Reveal the current caret after viewport/layout changes without moving it.
    pub fn reveal_caret(&mut self, cx: &mut Context<Self>) {
        self.reveal.set(true);
        cx.notify();
    }

    /// The laid-out text bounds of `block` in window coordinates, when the
    /// last frame laid it out. Hosts use it to anchor overlays or tests; a
    /// culled or unknown block returns `None`.
    pub fn block_bounds(&self, block: BlockId) -> Option<Bounds<Pixels>> {
        self.frame.borrow().leaf(block).map(|leaf| leaf.bounds())
    }

    /// Fence host callbacks on external owner changes without reparsing content.
    pub fn invalidate_captures(&mut self) {
        self.model.invalidate_captures();
        self.pending_paste = None;
    }
}
