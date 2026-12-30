//! The find bar over a note: the command that opens it, the matches it finds,
//! and the counter it shows.

use std::fs;

use gpui_kit::Keystroke;
use gpui_kit::test::TestWindowExt as _;

use super::*;

/// The files a find project holds: the note with the word twice, and the
/// project's metadata.
const PROJECT_FILES: &[(&str, &str)] = &[
    (
        "notes.md",
        "# Notes\n\nA needle in the haystack, and another needle after it.\n",
    ),
    ("voidterm.toml", "[project]\n"),
];

/// Run one of the core commands by its id.
fn run_command(
    workspace: &mut Workspace,
    id: &'static str,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let id = super::menus::core_id(id);
    let invocation = crate::commands::CommandInvocation {
        args: serde_json::Value::Null,
        context: plugin::contribution::CommandContext::default(),
    };
    // The handler takes the whole workspace, so the call borrows a clone of
    // the registry rather than the workspace's own.
    let registry = workspace.core_commands.clone();
    let result = registry.invoke(&id, invocation, workspace, window, cx);
    result.expect("the command runs");
}

/// The command that finds in the focused pane.
fn find_command(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    run_command(workspace, "core.pane.find", window, cx);
}

#[test]
fn the_find_command_opens_the_bar_over_the_note() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project("voidterm-find", "command", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    cx.update(markdown_editor::init);
    cx.update(super::bind_keys);
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_project(&dir, window, cx));
    })
    .expect("open the project");
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| find_command(workspace, window, cx));
    })
    .expect("run the command");
    cx.run_until_parked();

    let open = workspace.read_with(&cx, |workspace, cx| workspace.document_find_is_open(cx));
    assert!(open, "the command did not open the find bar over the note");

    // The bar is drawn over the note.
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render");
    let drawn = cx
        .update_window(handle, |_, window, _| {
            window
                .try_find(SharedString::from("document-find"))
                .is_some()
        })
        .expect("window");
    assert!(drawn, "the find bar is not on the page");

    // The needle finds the word in the note.
    let editor = workspace.read_with(&cx, |workspace, cx| {
        workspace.document(0, cx).expect("a document").state.clone()
    });
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.find_needle_changed(cx);
        });
    })
    .expect("search");
    cx.run_until_parked();

    // The bar's field holds the needle the test typed.
    let input = workspace.read_with(&cx, |workspace, _cx| {
        workspace
            .documents
            .find
            .get(&editor.entity_id())
            .map(|bar| bar.input().clone())
            .expect("the bar's field")
    });
    cx.update_window(handle, |_, window, cx| {
        input.update(cx, |input, cx| input.set_value("needle", window, cx));
    })
    .expect("type the needle");
    cx.run_until_parked();
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.find_needle_changed(cx));
    })
    .expect("search");
    cx.run_until_parked();

    let count = editor.read_with(&cx, |editor, _| editor.find_count());
    assert_eq!(count, 2, "the note holds the word twice");

    // The counter says where the walk is.
    let counter = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .documents
            .find
            .get(&editor.entity_id())
            .map(|bar| bar.counter(cx).to_string())
            .expect("the bar")
    });
    assert_eq!(counter, "1 of 2");

    // Closing the bar takes the matches with it.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.close_document_find(window, cx)
        });
    })
    .expect("close the bar");
    cx.run_until_parked();
    let count = editor.read_with(&cx, |editor, _| editor.find_count());
    assert_eq!(count, 0, "the bar took the matches with it");
}

#[test]
fn the_replace_command_finds_and_replaces_in_the_note() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project("voidterm-find", "replace", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    cx.update(markdown_editor::init);
    cx.update(super::bind_keys);
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_project(&dir, window, cx));
    })
    .expect("open the project");
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| find_command(workspace, window, cx));
    })
    .expect("open find");
    cx.run_until_parked();

    let editor = workspace.read_with(&cx, |workspace, cx| {
        workspace.document(0, cx).expect("a document").state.clone()
    });
    let (find_input, replace_input) = workspace.read_with(&cx, |workspace, _| {
        let bar = workspace
            .documents
            .find
            .get(&editor.entity_id())
            .expect("the bar");
        (bar.input().clone(), bar.replace_input().clone())
    });
    cx.update_window(handle, |_, window, cx| {
        find_input.update(cx, |input, cx| input.set_value("needle", window, cx));
        replace_input.update(cx, |input, cx| input.set_value("pin", window, cx));
    })
    .expect("type the fields");
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.find_needle_changed(cx));
    })
    .expect("search");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render the bar");

    // Ctrl+H opens the replacement row (the chord reaches the window after the
    // find field passes it on).
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-h").expect("chord"), cx);
    })
    .expect("open replace");
    cx.run_until_parked();
    assert!(
        workspace.read_with(&cx, |workspace, _| {
            workspace
                .documents
                .find
                .get(&editor.entity_id())
                .is_some_and(|bar| bar.replace_mode())
        }),
        "the replace command did not show the replace row"
    );
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render");
    let replace_field = cx
        .update_window(handle, |_, window, _| {
            window
                .try_find(SharedString::from("document-find-replace-one"))
                .is_some()
        })
        .expect("window");
    assert!(replace_field, "the replace row is not on the page");

    let replaced = cx
        .update_window(handle, |_, _window, cx| {
            workspace.update(cx, |workspace, cx| workspace.replace_all_for(&editor, cx))
        })
        .expect("replace all");
    cx.run_until_parked();
    assert_eq!(replaced, 2, "both matches were replaced");
    let text = editor.read_with(&cx, |editor, _| editor.source());
    assert!(
        text.contains("A pin in the haystack, and another pin after it."),
        "the note did not hold the replaced text: {text:?}"
    );
    assert!(!text.contains("needle"), "a match stayed behind: {text:?}");
    assert_eq!(
        editor.read_with(&cx, |editor, _| editor.find_count()),
        0,
        "the stale matches stayed highlighted"
    );

    let _ = fs::remove_dir_all(&dir);
}
