//! Code-block presentation helpers: the plain-surface refinement used while a
//! fence is revealed, and one revealed fence row.

use std::{cell::Cell, rc::Rc};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels, SharedString,
    StyleRefinement, Styled, canvas, div, px, relative,
};

/// The code block's container removed while its source is revealed: no
/// background, border or vertical padding. Horizontal padding stays as the
/// renderer sets it, lining the code up with the fence rows.
pub(super) fn plain_code_refinement() -> StyleRefinement {
    StyleRefinement::default()
        .bg(Hsla::transparent_black())
        .border_0()
        .pt_0()
        .pb_0()
}

/// One line of a revealed code fence: plain document text (no code-block
/// background) in the code block's place, editable in place with its own
/// caret while the fence line has focus.
///
/// The row paints no selection background of its own: a selected code block
/// is one band over the fences and the code between them, painted by the
/// block's container.
#[allow(clippy::too_many_arguments)]
pub(super) fn fence_row(
    text: String,
    caret: Option<usize>,
    first: bool,
    caret_visible: bool,
    mono: SharedString,
    size: Pixels,
    muted: Hsla,
    caret_color: Hsla,
    bounds: Rc<Cell<Bounds<Pixels>>>,
) -> AnyElement {
    let (before, after) = match caret.filter(|at| *at <= text.len() && text.is_char_boundary(*at)) {
        Some(at) => {
            let (before, after) = text.split_at(at);
            (before.to_string(), after.to_string())
        }
        None => (text, String::new()),
    };
    div()
        .relative()
        .w_full()
        .px(px(16.))
        .debug_selector(|| {
            if first {
                "code-fence-open".to_string()
            } else {
                "code-fence-close".to_string()
            }
        })
        .when(first, |this| this.pt(px(10.)))
        .when(!first, |this| this.pb(px(10.)))
        .font_family(mono)
        .text_size(size)
        .line_height(relative(1.6))
        .text_color(muted)
        .flex()
        .items_center()
        .child(before)
        .when_some(caret, |this, _| {
            this.child(
                div()
                    .w(px(1.5))
                    .h(px(18.))
                    .flex_shrink_0()
                    .bg(if caret_visible {
                        caret_color
                    } else {
                        Hsla::transparent_black()
                    }),
            )
        })
        .child(after)
        .child(
            canvas(move |row, _, _| bounds.set(row), |_, _, _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        )
        .into_any_element()
}
