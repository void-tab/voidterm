//! The code pane: the editor over the file, filling the pane.

use gpui_kit::component::input::{Editor, default_context_menu};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Entity, div};

use crate::code_view::{CodeView, SaveCode};

/// The editor over the file. It fills the pane, and scrolls with it.
pub(crate) fn code_pane(view: &Entity<CodeView>, cx: &App) -> AnyElement {
    let state = view.read(cx).state.clone();
    let save_view = view.clone();
    let menu_view = view.clone();
    div()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .on_action(move |_: &SaveCode, _window, cx| {
            save_view.update(cx, |view, cx| view.save(cx));
        })
        .child(
            Editor::new(&state)
                .h_full()
                .context_menu(move |menu, _window, cx| {
                    let state = menu_view.read(cx).state.clone();
                    let capabilities = state.read(cx).context_menu_capabilities();
                    let menu = menu.menu("Save", Box::new(SaveCode)).menu(
                        "Toggle Comment",
                        Box::new(gpui_kit::base::input::ToggleComment),
                    );
                    default_context_menu(menu, capabilities)
                }),
        )
        .into_any_element()
}
