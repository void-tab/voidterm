//! The document tab: the space's permanent title and its Markdown note, edited in place.

use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{Sizable as _, Size};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Entity, FontWeight, IntoElement, MouseButton, MouseDownEvent, Pixels, Point,
    ScrollHandle, SharedString, div, px, rems,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use markdown_editor::{BlockEditor, BlockEditorState, BlockId};

use crate::images;
use crate::snippets::SnippetStore;
use crate::terminal_view::quickshell::Quickshell;
use crate::theme::{self, color};

/// Opens a quickshell's menu at a window point.
///
/// The quickshell in the note is the host's, and so is its menu: the note
/// asks the window to open it, and the window's menu is the one that opens.
pub(crate) type QuickshellMenu = Arc<dyn Fn(BlockId, Point<Pixels>, &mut App) + Send + Sync>;

/// The block editor wired with images, snippets, and live quickshell blocks.
///
/// Shared by the note space's page and a standalone Markdown file's page, so a
/// subnote or an editor Markdown file gets the same voidterm features as the
/// master note.
fn note_block_editor(
    editor: &Entity<BlockEditorState>,
    root: &Path,
    snippets: Option<Arc<SnippetStore>>,
    quickshells: HashMap<BlockId, (Entity<Quickshell>, String)>,
    quickshell_menu: QuickshellMenu,
) -> AnyElement {
    let mut block_editor = BlockEditor::new(editor).min_h_full().image_source({
        let root = root.to_path_buf();
        move |uri| images::resolve(&root, uri)
    });
    if let Some(snippets) = snippets {
        block_editor = block_editor.snippet_source(move |id| snippets.resolve(id));
    }
    // The editor asks before it opens its own menu: a quickshell in the note
    // is the host's, and the host's menu is the one that opens over it.
    let live: HashSet<BlockId> = quickshells.keys().copied().collect();
    block_editor = block_editor.quickshell_live(move |block| live.contains(&block));
    // A quickshell block shows its shell in the note's place, not its text.
    // The frame says what it is: a quickshell, and how to settle it.
    block_editor = block_editor.quickshell_source(move |block: BlockId| {
        quickshells.get(&block).map(|(shell, label)| {
            let menu = quickshell_menu.clone();
            div()
                .id("note-quickshell")
                .w_full()
                .mt(px(6.0))
                .mb(px(6.0))
                .overflow_hidden()
                .rounded(px(theme::RADIUS))
                .border_1()
                .border_color(color(theme::doc_border()))
                .bg(color(theme::app()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(10.0))
                        .py(px(5.0))
                        .border_b_1()
                        .border_color(color(theme::doc_border()))
                        .bg(color(theme::surface()))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(color(theme::accent()))
                                .child("quickshell"),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(color(theme::muted()))
                                .child(label.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(color(theme::doc_muted()))
                                .child("esc to settle"),
                        ),
                )
                .child(shell.clone())
                // A right click on the quickshell is the quickshell's: the
                // note's menu belongs to the text around it.
                .on_mouse_down(
                    MouseButton::Right,
                    move |event: &MouseDownEvent, _window, cx| {
                        cx.stop_propagation();
                        menu(block, event.position, cx);
                    },
                )
                .into_any_element()
        })
    });
    block_editor.into_any_element()
}

/// A page with a standalone Markdown file on it: the note editor without the permanent
/// space title, resolving images beside the file, with the same quickshell support.
pub(crate) struct MarkdownPaneProps<'a> {
    pub(crate) editor: Entity<BlockEditorState>,
    pub(crate) scroller: ScrollHandle,
    pub(crate) root: &'a Path,
    pub(crate) snippets: Option<Arc<SnippetStore>>,
    pub(crate) quickshells: HashMap<BlockId, (Entity<Quickshell>, String)>,
    pub(crate) quickshell_menu: QuickshellMenu,
    pub(crate) error: Option<SharedString>,
    pub(crate) find: Option<AnyElement>,
}

pub(crate) fn markdown_editor_pane(props: MarkdownPaneProps<'_>) -> AnyElement {
    let MarkdownPaneProps {
        editor,
        scroller,
        root,
        snippets,
        quickshells,
        quickshell_menu,
        error,
        find,
    } = props;
    let block_editor = note_block_editor(&editor, root, snippets, quickshells, quickshell_menu);
    div()
        .id("markdown-file-page")
        .size_full()
        .flex()
        .flex_col()
        .rounded(px(theme::PANEL_RADIUS))
        .bg(color(theme::content()))
        .overflow_hidden()
        // The find bar floats over the file's top-right corner.
        .relative()
        .child(
            div()
                .id("markdown-file-scroll")
                .flex_1()
                .w_full()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&scroller)
                .child(
                    div()
                        .w_full()
                        .px(px(16.0))
                        .pt(px(24.0))
                        .pb(px(96.0))
                        .flex()
                        .flex_col()
                        .when_some(error, |this, error| {
                            this.child(
                                div()
                                    .pb(px(8.0))
                                    .text_size(px(11.5))
                                    .text_color(color(theme::error()))
                                    .child(error),
                            )
                        })
                        .child(
                            div()
                                .pt(px(2.0))
                                .text_size(px(theme::DOC_SIZE))
                                .line_height(rems(theme::DOC_LINE_HEIGHT))
                                .text_color(color(theme::doc_text()))
                                .child(block_editor),
                        ),
                ),
        )
        .children(find)
        .into_any_element()
}

/// A page with the note editor on it. The page fills the tab, like a terminal pane does.
/// `root` is the project the note belongs to: relative image URIs such as
/// `assets/screenshot.png` resolve against it.
pub(crate) struct DocumentPaneProps<'a> {
    pub(crate) editor: Entity<BlockEditorState>,
    pub(crate) scroller: ScrollHandle,
    pub(crate) title: Entity<TextareaState>,
    pub(crate) title_error: Option<SharedString>,
    pub(crate) snippets: Option<Arc<SnippetStore>>,
    pub(crate) root: &'a Path,
    pub(crate) quickshells: HashMap<BlockId, (Entity<Quickshell>, String)>,
    pub(crate) quickshell_menu: QuickshellMenu,
    pub(crate) find: Option<AnyElement>,
}

pub(crate) fn document_pane(props: DocumentPaneProps<'_>) -> AnyElement {
    let DocumentPaneProps {
        editor,
        scroller,
        title,
        title_error,
        snippets,
        root,
        quickshells,
        quickshell_menu,
        find,
    } = props;
    let block_editor = note_block_editor(&editor, root, snippets, quickshells, quickshell_menu);
    div()
        .id("document-page")
        .size_full()
        .flex()
        .flex_col()
        .rounded(px(theme::PANEL_RADIUS))
        .bg(color(theme::content()))
        .overflow_hidden()
        // The find bar floats over the note's top-right corner.
        .relative()
        .child(
            div()
                .id("document-scroll")
                .flex_1()
                .w_full()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&scroller)
                .child(
                    div()
                        .w_full()
                        .px(px(16.0))
                        .pt(px(24.0))
                        .pb(px(96.0))
                        .flex()
                        .flex_col()
                        .child(
                            // The inline title is the first H1, pulled out of the body: it is
                            // always present and renaming it renames the space and its file.
                            Textarea::new(&title)
                                .large()
                                .appearance(false)
                                .bordered(false)
                                // A multi-line input insets its text by the size's
                                // horizontal padding; cancel it so the title starts
                                // on the body's left edge.
                                .ml(-Size::Large.input_px())
                                .px(px(0.0))
                                .line_height(px(38.0))
                                .text_size(px(30.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(color(theme::doc_text())),
                        )
                        .when_some(title_error, |this, error| {
                            this.child(
                                div()
                                    .pt(px(2.0))
                                    .text_size(px(11.5))
                                    .text_color(color(theme::error()))
                                    .child(error),
                            )
                        })
                        .child(
                            div()
                                .pt(px(2.0))
                                .text_size(px(theme::DOC_SIZE))
                                .line_height(rems(theme::DOC_LINE_HEIGHT))
                                .text_color(color(theme::doc_text()))
                                .child(block_editor),
                        ),
                ),
        )
        .children(find)
        .into_any_element()
}
