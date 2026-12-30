//! Find and replace over the focused pane.
//!
//! The note and Markdown editors own their matches (`BlockEditorState::find`),
//! the code editor owns its search panel (`EditorState::open_search`), and the
//! terminal owns libghostty-vt's search. This module owns the bar over a note
//! or Markdown file: the fields, the counter, the buttons and the keys, and it
//! routes the window's find and replace chords to the focused pane.

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Entity, Focusable as _, KeyDownEvent, MouseButton,
    SharedString, Subscription, Window, div, px,
};

use markdown_editor::BlockEditorState;

use crate::{primitives, theme};

use super::{Pane, Workspace};

/// An open find bar over an editor.
pub(super) struct DocumentFind {
    /// The field the needle is typed in.
    input: Entity<InputState>,
    /// The field the replacement is typed in.
    replace_input: Entity<InputState>,
    /// The editor the bar searches.
    editor: Entity<BlockEditorState>,
    /// Whether the replacement row is shown.
    replace_mode: bool,
    _events: Subscription,
    _replace_events: Subscription,
}

impl DocumentFind {
    /// Open the bar over `editor`.
    pub(super) fn open(
        editor: Entity<BlockEditorState>,
        replace_mode: bool,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Self {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::from("Find")));
        let replace_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::from("Replace")));
        let change_editor = editor.clone();
        let events = cx.subscribe_in(
            &input,
            window,
            move |workspace, _, event: &InputEvent, _window, cx| match event {
                InputEvent::Change => workspace.find_needle_changed_for(&change_editor, cx),
                InputEvent::PressEnter { shift, .. } => {
                    workspace.find_step_for(&change_editor, *shift, cx)
                }
                _ => {}
            },
        );
        let replace_editor = editor.clone();
        let replace_events = cx.subscribe_in(
            &replace_input,
            window,
            move |workspace, _, event: &InputEvent, _window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    workspace.replace_current_for(&replace_editor, cx);
                }
            },
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        Self {
            input,
            replace_input,
            editor,
            replace_mode,
            _events: events,
            _replace_events: replace_events,
        }
    }

    /// The field the needle is typed in.
    #[cfg(test)]
    pub(super) fn input(&self) -> &Entity<InputState> {
        &self.input
    }

    /// The field the replacement is typed in.
    #[cfg(test)]
    pub(super) fn replace_input(&self) -> &Entity<InputState> {
        &self.replace_input
    }

    /// Whether the replacement row is showing.
    #[cfg(test)]
    pub(super) fn replace_mode(&self) -> bool {
        self.replace_mode
    }

    /// What the bar says about the matches: `3 of 12`, `No results`, or
    /// nothing at all while the needle is empty.
    pub(super) fn counter(&self, cx: &App) -> SharedString {
        if self.input.read(cx).value().is_empty() {
            return SharedString::default();
        }
        let count = self.editor.read(cx).find_count();
        if count == 0 {
            return SharedString::from("No results");
        }
        let index = self.editor.read(cx).find_index();
        SharedString::from(format!("{} of {}", index + 1, count))
    }
}

/// The pieces the bar draws for one frame.
struct Overlay {
    input: Entity<InputState>,
    replace_input: Entity<InputState>,
    replace_mode: bool,
    counter: SharedString,
    has_matches: bool,
}

/// The find bar, floating over the top-right corner of the editor.
fn overlay(
    data: Overlay,
    editor: Entity<BlockEditorState>,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let input = data.input;
    let replace_input = data.replace_input;
    let replace_mode = data.replace_mode;
    let escape_editor = editor.clone();
    let cycle_editor = editor.clone();
    let toggle_editor = editor.clone();
    let replace_one_editor = editor.clone();
    let replace_all_editor = editor.clone();
    let mut bar = div()
        .id("document-find")
        .test_support()
        .absolute()
        .top(px(8.0))
        .right(px(24.0))
        .w(px(360.0))
        .p_2()
        .flex()
        .flex_col()
        .gap_1()
        .rounded(px(theme::RADIUS))
        .border_1()
        .border_color(theme::color(theme::border()))
        .bg(theme::color(theme::surface()))
        .shadow_md()
        // A press inside the bar is not a press on the note.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(
            cx.listener(move |workspace, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    workspace.close_editor_find(&escape_editor, window, cx);
                    cx.stop_propagation();
                } else if replace_mode
                    && event.keystroke.key == "tab"
                    && !event.keystroke.modifiers.control
                    && !event.keystroke.modifiers.alt
                    && !event.keystroke.modifiers.platform
                {
                    workspace.cycle_find_focus(
                        &cycle_editor,
                        event.keystroke.modifiers.shift,
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }
            }),
        )
        .child(
            div()
                .h(px(30.0))
                .px_2()
                .flex()
                .items_center()
                .gap_1()
                .border_1()
                .border_color(theme::color(theme::border()))
                .rounded(px(theme::RADIUS))
                .child(
                    Input::new(&input)
                        .appearance(false)
                        .bordered(false)
                        .h_full()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(theme::UI_SIZE)),
                )
                .child(
                    primitives::tool_button("document-find-replace-toggle")
                        .icon(IconName::Replace)
                        .compact()
                        .tooltip("Find and replace (Ctrl+H)")
                        .selected(replace_mode)
                        .on_click(cx.listener(move |workspace, _: &ClickEvent, window, cx| {
                            workspace.toggle_find_replace(&toggle_editor, window, cx);
                        })),
                ),
        );
    if replace_mode {
        let has_matches = data.has_matches;
        bar = bar.child(
            div()
                .h(px(30.0))
                .px_2()
                .flex()
                .items_center()
                .gap_1()
                .border_1()
                .border_color(theme::color(theme::border()))
                .rounded(px(theme::RADIUS))
                .child(
                    Input::new(&replace_input)
                        .appearance(false)
                        .bordered(false)
                        .h_full()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(theme::UI_SIZE)),
                )
                .child(
                    primitives::tool_button("document-find-replace-one")
                        .label("Replace")
                        .compact()
                        .disabled(!has_matches)
                        .on_click(cx.listener(move |workspace, _: &ClickEvent, _window, cx| {
                            workspace.replace_current_for(&replace_one_editor, cx);
                        })),
                )
                .child(
                    primitives::tool_button("document-find-replace-all")
                        .label("All")
                        .tooltip("Replace all")
                        .compact()
                        .disabled(!has_matches)
                        .on_click(cx.listener(move |workspace, _: &ClickEvent, _window, cx| {
                            workspace.replace_all_for(&replace_all_editor, cx);
                        })),
                ),
        );
    }
    bar.child(
        div()
            .px_1()
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(theme::SMALL_SIZE))
            .text_color(theme::color(theme::muted()))
            .child(data.counter)
            .child(if replace_mode {
                "Enter next · Shift+Enter previous · Tab field · Esc closes"
            } else {
                "Enter next · Shift+Enter previous · Ctrl+H replace · Esc closes"
            }),
    )
    .into_any_element()
}

impl Workspace {
    /// Find in the focused pane: an editor's text, or the terminal's scrollback.
    pub(super) fn find_in_focused_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A bar holds the keyboard while it is open: the chord closes it.
        if let Some(editor) = self.focused_find_bar_editor(window, cx) {
            self.close_editor_find(&editor, window, cx);
            return;
        }
        match self.focused_pane(window, cx) {
            Some(Pane::Terminal(terminal)) => {
                terminal.update(cx, |terminal, cx| terminal.open_search(window, cx));
            }
            Some(Pane::Document) => {
                self.open_document_find(window, cx);
            }
            Some(Pane::Markdown(view)) => {
                self.find_in_markdown_pane(&view, false, window, cx);
            }
            Some(Pane::Code(view)) => {
                view.update(cx, |view, cx| view.open_find(false, cx));
            }
            _ => {
                // A search panel inside the code editor holds its own focus:
                // re-invoke search on it rather than swallowing the chord.
                let _ = self.refocus_open_code_search(false, cx);
            }
        }
    }

    /// Find and replace in the focused editor.
    pub(super) fn replace_in_focused_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.focused_find_bar_editor(window, cx) {
            self.open_editor_find_for(editor, true, window, cx);
            return;
        }
        match self.focused_pane(window, cx) {
            Some(Pane::Document) => {
                if let Some(editor) = self.active_document_editor(cx) {
                    self.open_editor_find_for(editor, true, window, cx);
                }
            }
            Some(Pane::Markdown(view)) => {
                self.find_in_markdown_pane(&view, true, window, cx);
            }
            Some(Pane::Code(view)) => {
                view.update(cx, |view, cx| view.open_find(true, cx));
            }
            _ => {
                let _ = self.refocus_open_code_search(true, cx);
            }
        }
    }

    /// The editor of the active space's note, when it has one.
    fn active_document_editor(&self, cx: &App) -> Option<Entity<BlockEditorState>> {
        let space = self.spaces.active?;
        self.document(space, cx)
            .map(|document| document.state.clone())
    }

    /// The find bar whose field holds the keyboard, if any.
    fn focused_find_bar_editor(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<Entity<BlockEditorState>> {
        self.documents.find.values().find_map(|bar| {
            let focused = bar.input.read(cx).focus_handle(cx).is_focused(window)
                || bar
                    .replace_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window);
            focused.then(|| bar.editor.clone())
        })
    }

    /// The find bar over the active note's editor, when it is open.
    #[cfg(test)]
    pub(super) fn document_find_is_open(&self, cx: &App) -> bool {
        self.active_document_editor(cx)
            .is_some_and(|editor| self.documents.find.contains_key(&editor.entity_id()))
    }

    /// Open the find bar over the active note.
    pub(super) fn open_document_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_document_editor(cx) {
            self.open_editor_find_for(editor, false, window, cx);
        }
    }

    /// Close the find bar over the active note.
    #[cfg(test)]
    pub(super) fn close_document_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_document_editor(cx) {
            self.close_editor_find(&editor, window, cx);
        }
    }

    /// Open (or re-activate) the find bar over `editor`.
    ///
    /// The find chord toggles a bar that is already open; the replace chord
    /// shows its replacement row and moves the field to it.
    fn open_editor_find_for(
        &mut self,
        editor: Entity<BlockEditorState>,
        replace_mode: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = editor.entity_id();
        if self.documents.find.contains_key(&id) {
            if replace_mode {
                if let Some(bar) = self.documents.find.get_mut(&id) {
                    bar.replace_mode = true;
                    let input = bar.replace_input.clone();
                    input.update(cx, |input, cx| input.focus(window, cx));
                }
                cx.notify();
            } else {
                self.close_editor_find(&editor, window, cx);
            }
            return;
        }
        let bar = DocumentFind::open(editor, replace_mode, window, cx);
        self.documents.find.insert(id, bar);
        cx.notify();
    }

    /// Close the bar over `editor`, clearing its highlights and taking the
    /// keyboard back to the editor.
    pub(super) fn close_editor_find(
        &mut self,
        editor: &Entity<BlockEditorState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = self.documents.find.remove(&editor.entity_id()) else {
            return;
        };
        bar.editor.update(cx, |editor, cx| editor.clear_find(cx));
        let focus = bar.editor.read(cx).focus_handle(cx).clone();
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Find in a Markdown file pane: its rendered editor or its raw source.
    fn find_in_markdown_pane(
        &mut self,
        view: &Entity<crate::markdown_view::MarkdownView>,
        replace_mode: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (raw, editor) = {
            let view = view.read(cx);
            (view.raw_view(), view.state.clone())
        };
        if let Some(raw) = raw {
            raw.update(cx, |view, cx| view.open_find(replace_mode, cx));
        } else {
            self.open_editor_find_for(editor, replace_mode, window, cx);
        }
    }

    /// Re-invoke search on a code editor whose search panel holds focus.
    fn refocus_open_code_search(&mut self, replace_mode: bool, cx: &mut Context<Self>) -> bool {
        let Some(space) = self.spaces.active else {
            return false;
        };
        let index = self.active_tab_of(space, cx);
        let Some(panes) = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.tabs.get(index))
            .map(|tab| tab.panes())
        else {
            return false;
        };
        for pane in panes {
            match pane {
                Pane::Code(view) if view.read(cx).state.read(cx).search_session().open => {
                    view.update(cx, |view, cx| view.open_find(replace_mode, cx));
                    return true;
                }
                Pane::Markdown(view) => {
                    if let Some(raw) = view.read(cx).raw_view()
                        && raw.read(cx).state.read(cx).search_session().open
                    {
                        raw.update(cx, |view, cx| view.open_find(replace_mode, cx));
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// The overlay for `editor`'s find bar, when one is open.
    pub(super) fn find_overlay_for(
        &self,
        editor: &Entity<BlockEditorState>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let bar = self.documents.find.get(&editor.entity_id())?;
        let data = Overlay {
            input: bar.input.clone(),
            replace_input: bar.replace_input.clone(),
            replace_mode: bar.replace_mode,
            counter: bar.counter(cx),
            has_matches: bar.editor.read(cx).find_count() > 0,
        };
        Some(overlay(data, bar.editor.clone(), cx))
    }

    /// The find bar's field changed: search for what it holds.
    pub(super) fn find_needle_changed_for(
        &mut self,
        editor: &Entity<BlockEditorState>,
        cx: &mut Context<Self>,
    ) {
        let Some(input) = self
            .documents
            .find
            .get(&editor.entity_id())
            .map(|bar| bar.input.clone())
        else {
            return;
        };
        let needle = input.read(cx).value().to_string();
        editor.update(cx, |editor, cx| editor.find(&needle, cx));
        cx.notify();
    }

    /// Enter in the find field: move to the next match, or the previous one
    /// with Shift.
    pub(super) fn find_step_for(
        &mut self,
        editor: &Entity<BlockEditorState>,
        previous: bool,
        cx: &mut Context<Self>,
    ) {
        editor.update(cx, |editor, cx| {
            editor.find_step(previous, cx);
        });
        cx.notify();
    }

    /// Replace the current match from the bar's replacement field.
    pub(super) fn replace_current_for(
        &mut self,
        editor: &Entity<BlockEditorState>,
        cx: &mut Context<Self>,
    ) {
        let Some(input) = self
            .documents
            .find
            .get(&editor.entity_id())
            .map(|bar| bar.replace_input.clone())
        else {
            return;
        };
        let replacement = input.read(cx).value().to_string();
        editor.update(cx, |editor, cx| {
            editor.replace_current(&replacement, cx);
        });
        cx.notify();
    }

    /// Replace every match from the bar's replacement field.
    pub(super) fn replace_all_for(
        &mut self,
        editor: &Entity<BlockEditorState>,
        cx: &mut Context<Self>,
    ) -> usize {
        let Some(input) = self
            .documents
            .find
            .get(&editor.entity_id())
            .map(|bar| bar.replace_input.clone())
        else {
            return 0;
        };
        let replacement = input.read(cx).value().to_string();
        let count = editor.update(cx, |editor, cx| editor.replace_all(&replacement, cx));
        cx.notify();
        count
    }

    /// Toggle the replacement row from the bar's button.
    fn toggle_find_replace(
        &mut self,
        editor: &Entity<BlockEditorState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = self.documents.find.get_mut(&editor.entity_id()) else {
            return;
        };
        bar.replace_mode = !bar.replace_mode;
        let input = if bar.replace_mode {
            bar.replace_input.clone()
        } else {
            bar.input.clone()
        };
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// Tab in the replace bar: move between the find and replace fields.
    fn cycle_find_focus(
        &mut self,
        editor: &Entity<BlockEditorState>,
        _backward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = self.documents.find.get(&editor.entity_id()) else {
            return;
        };
        let find = bar.input.read(cx).focus_handle(cx).clone();
        let replace = bar.replace_input.read(cx).focus_handle(cx).clone();
        let target = if find.is_focused(window) {
            replace
        } else {
            find
        };
        window.focus(&target, cx);
    }

    /// The editor the active note's find bar searches, when the bar is open.
    #[cfg(test)]
    fn active_find_editor(&self, cx: &App) -> Option<Entity<BlockEditorState>> {
        if let Some(editor) = self.active_document_editor(cx)
            && self.documents.find.contains_key(&editor.entity_id())
        {
            return Some(editor);
        }
        let space = self.spaces.active?;
        let index = self.active_tab_of(space, cx);
        let panes = self
            .spaces
            .set
            .read(cx)
            .get(space)?
            .tabs
            .get(index)?
            .panes();
        panes.into_iter().find_map(|pane| match pane {
            Pane::Markdown(view) if !view.read(cx).is_raw() => {
                let editor = view.read(cx).state.clone();
                self.documents
                    .find
                    .contains_key(&editor.entity_id())
                    .then_some(editor)
            }
            _ => None,
        })
    }

    /// The find bar's field changed: search for what it holds.
    #[cfg(test)]
    pub(super) fn find_needle_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_find_editor(cx) {
            self.find_needle_changed_for(&editor, cx);
        }
    }
}
