//! Quickshells: a code block that shows a terminal in the note.

use std::{fs, time::Duration};

use gpui_kit::{Entity, HeadlessAppContext, px, size};

use super::*;

/// The shell the user runs: a fancy one, with a prompt that redraws itself.
const FISH: &str = "/usr/sbin/fish";

/// The files a live project holds: the note with an empty quickshell block, and
/// the project's metadata.
const LIVE_FILES: &[(&str, &str)] = &[
    ("run.md", "# Run\n\n```qs\n\n```\n"),
    ("voidterm.toml", "[project]\n"),
];

/// The files a live project holds when its quickshell block runs a command.
const BUSY_FILES: &[(&str, &str)] = &[
    (
        "run.md",
        "# Run\n\n```qs\nfor i in 1 2 3 4 5; do echo out-$i; done\n```\n",
    ),
    ("voidterm.toml", "[project]\n"),
];

/// The files a plain project holds: a note with no quickshell.
const PLAIN_FILES: &[(&str, &str)] = &[
    ("run.md", "# Notes\n\nA note.\n"),
    ("voidterm.toml", "[project]\n"),
];

/// The note's editor.
fn note_editor(
    workspace: &Entity<Workspace>,
    cx: &mut HeadlessAppContext,
) -> Entity<markdown_editor::BlockEditorState> {
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .document(0, cx)
            .expect("a document editor")
            .state
            .clone()
    })
}

/// A key the user pressed, as the terminal takes it.
fn key_down(name: &str, ch: Option<&str>) -> gpui_kit::KeyDownEvent {
    gpui_kit::KeyDownEvent {
        keystroke: gpui_kit::Keystroke {
            modifiers: gpui_kit::Modifiers::default(),
            key: name.to_owned(),
            key_char: ch.map(str::to_owned),
        },
        is_held: false,
        prefer_character_input: false,
    }
}

#[test]
fn the_note_terminal_shows_what_the_command_printed() {
    // The test runs the shell the user runs: fish redraws its prompt with
    // carriage returns, which is the hard case for the terminal's height.
    if !Path::new(FISH).exists() {
        eprintln!("no fish; skipping the fish terminal test");
        return;
    }
    // The block is empty: the user types the command themselves.
    let dir = crate::test_support::temp_project("voidterm-window", "live-keys", LIVE_FILES);
    let mut cx = crate::test_support::headless_context();
    // The app registers the editor's key bindings at startup: the editor
    // claims Enter, the arrows and Backspace. A test that skips this hides
    // the keys the editor steals from a quickshell.
    cx.update(markdown_editor::init);

    let (handle, workspace) = crate::test_support::project_window_with_shell(&mut cx, &dir, FISH);
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_project(&dir, window, cx));
    })
    .expect("open the project");
    cx.run_until_parked();

    // The note's quickshell block has a terminal, and the window paints it.
    let editor = note_editor(&workspace, &mut cx);
    let block = editor.read_with(&cx, |editor, _| {
        editor.quickshell_blocks().into_iter().next()
    });
    let block = block.expect("the quickshell block");
    let tty = workspace
        .read_with(&cx, |workspace, cx| workspace.quickshell_of(0, block, cx))
        .expect("the quickshell block's terminal");
    crate::test_support::render_frames(&mut cx, handle, 5);

    // The user types a command and presses Enter: the shell runs it. The
    // command's output differs from its text, so the echo cannot pass for it.
    // The keystrokes go through the window, the way the user's do.
    crate::test_support::type_keys(
        &mut cx,
        handle,
        &[
            "e", "x", "p", "r", "space", "6", "space", "+", "space", "3", "6", "enter",
        ],
    );
    for _ in 0..40 {
        tty.update(&mut cx, |tty, cx| tty.pump(cx));
        std::thread::sleep(Duration::from_millis(25));
    }
    crate::test_support::render_frames(&mut cx, handle, 5);

    // The terminal shows what the command printed.
    let painted = tty.read_with(&cx, |tty, _| tty.frame_text());
    assert!(
        painted.contains("42"),
        "the terminal shows no output: {painted:?}"
    );

    // A command that prints more than the terminal is tall shows its *last*
    // line: the terminal follows the session down.
    for name in ["s", "e", "q", " ", "1", " ", "4", "0"] {
        tty.update(&mut cx, |tty, cx| {
            tty.on_key(&key_down(name, Some(name)), cx)
        });
    }
    tty.update(&mut cx, |tty, cx| tty.on_key(&key_down("enter", None), cx));
    for _ in 0..60 {
        tty.update(&mut cx, |tty, cx| tty.pump(cx));
        std::thread::sleep(Duration::from_millis(25));
    }
    crate::test_support::render_frames(&mut cx, handle, 5);
    let painted = tty.read_with(&cx, |tty, _| tty.frame_text());
    // The newest output is visible: the last line the command printed, and
    // the prompt that follows it.
    assert!(
        painted.contains("40"),
        "the terminal does not show the newest output: {painted:?}"
    );
    let last = painted.lines().last().unwrap_or_default().trim().to_owned();
    assert!(
        last.contains("\u{276f}"),
        "the terminal does not end on the prompt: {painted:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_fish_session_settles_without_its_startup_or_an_empty_prompt() {
    if !Path::new(FISH).exists() {
        eprintln!("no fish; skipping the fish session test");
        return;
    }
    let dir = crate::test_support::temp_project("voidterm-window", "fish-session", LIVE_FILES);
    let mut cx = crate::test_support::headless_context();
    // The app registers the editor's key bindings at startup: the editor
    // claims Enter, the arrows and Backspace. A test that skips this hides
    // the keys the editor steals from a quickshell.
    cx.update(markdown_editor::init);

    let (handle, workspace) = crate::test_support::project_window_with_shell(&mut cx, &dir, FISH);
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_project(&dir, window, cx));
    })
    .expect("open the project");
    cx.run_until_parked();

    let editor = note_editor(&workspace, &mut cx);
    let block = editor.read_with(&cx, |editor, _| {
        editor.quickshell_blocks().into_iter().next()
    });
    let block = block.expect("the quickshell block");
    let shell = workspace
        .read_with(&cx, |workspace, cx| workspace.quickshell_of(0, block, cx))
        .expect("the quickshell");

    // The user waits for the shell's prompt, then runs a command.
    let mut ready = false;
    for _ in 0..80 {
        shell.update(&mut cx, |shell, cx| shell.pump(cx));
        std::thread::sleep(Duration::from_millis(25));
        ready = shell.read_with(&cx, |shell, _| {
            let capture = shell.capture();
            String::from_utf8_lossy(capture.range(0, capture.total()).unwrap_or(&[]))
                .contains("fish")
        });
        if ready {
            break;
        }
    }
    assert!(ready, "the shell never printed its banner");
    // The keys go through the window, the way the user's do.
    crate::test_support::type_keys(
        &mut cx,
        handle,
        &[
            "e", "x", "p", "r", "space", "6", "space", "+", "space", "3", "6", "enter",
        ],
    );
    for _ in 0..60 {
        shell.update(&mut cx, |shell, cx| shell.pump(cx));
        std::thread::sleep(Duration::from_millis(25));
    }
    shell.read_with(&cx, |shell, _| {
        let capture = shell.capture();
        let raw =
            String::from_utf8_lossy(capture.range(0, capture.total()).unwrap_or(&[])).to_string();
        fs::write("/tmp/qs-raw.txt", &raw).expect("raw");
    });
    // A second command: the transcript holds both.
    crate::test_support::type_keys(
        &mut cx,
        handle,
        &["e", "c", "h", "o", "space", "t", "w", "o", "enter"],
    );
    for _ in 0..60 {
        shell.update(&mut cx, |shell, cx| shell.pump(cx));
        std::thread::sleep(Duration::from_millis(25));
    }
    shell.update(&mut cx, |shell, cx| shell.settle(cx));
    cx.run_until_parked();

    let body = editor.read_with(&cx, |editor, _| editor.source());
    assert!(body.contains("42"), "the output is missing: {body}");
    assert!(
        body.contains("echo two"),
        "the second command is missing: {body}"
    );
    assert!(body.contains("two"), "the second output is missing: {body}");
    assert!(
        !body.contains("Welcome to fish"),
        "the startup text is in the transcript: {body}"
    );
    // The prompt is part of the transcript: its status line says where the
    // command ran.
    assert!(
        body.contains(dir.to_str().unwrap_or_default()),
        "the shell's prompt is not in the transcript: {body}"
    );
    assert!(
        !body.trim_end().ends_with("\u{276f}"),
        "the transcript ends on an empty prompt: {body}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_quickshell_tab_settles_into_the_note() {
    let dir = crate::test_support::temp_project("voidterm-window", "quickshell-tab", LIVE_FILES);
    let mut cx = crate::test_support::headless_context();
    // The app registers the editor's key bindings at startup: the editor
    // claims Enter, the arrows and Backspace. A test that skips this hides
    // the keys the editor steals from a quickshell.
    cx.update(markdown_editor::init);

    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_project(&dir, window, cx));
    })
    .expect("open the project");
    cx.run_until_parked();

    // The user opens a quickshell in a tab and runs something in it.
    workspace.update(&mut cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        workspace.open_quickshell(space, cx);
    });
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 5);

    let shell = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .flat_map(|entry| entry.tabs.iter())
            .flat_map(|tab| tab.panes())
            .find_map(|pane| match pane {
                super::Pane::Quickshell(shell) => Some(shell),
                _ => None,
            })
    });
    let shell = shell.expect("the quickshell tab");
    shell.update(&mut cx, |shell, _| shell.write_input("echo quickshell-tab"));
    shell.update(&mut cx, |shell, cx| {
        shell.on_key(&key_down("enter", None), cx)
    });
    for _ in 0..60 {
        shell.update(&mut cx, |shell, cx| shell.pump(cx));
        std::thread::sleep(Duration::from_millis(25));
    }

    // It settles: the transcript goes into the note, and the tab closes.
    let before = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(0)
            .expect("a space")
            .tabs
            .len()
    });
    shell.update(&mut cx, |shell, cx| shell.settle(cx));
    cx.run_until_parked();

    let note = fs::read_to_string(dir.join("run.md")).expect("the note");
    assert!(
        note.contains("quickshell-tab"),
        "the transcript did not settle into the note: {note}"
    );
    let tabs = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(0)
            .expect("a space")
            .tabs
            .len()
    });
    assert_eq!(tabs, before - 1, "the quickshell tab stayed open");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_quickshell_opens_in_a_tab_and_settles_back_into_its_block() {
    let dir = crate::test_support::temp_project("voidterm-window", "quickshell-in-tab", LIVE_FILES);
    let mut cx = crate::test_support::headless_context();
    // The app registers the editor's key bindings at startup: the editor
    // claims Enter, the arrows and Backspace. A test that skips this hides
    // the keys the editor steals from a quickshell.
    cx.update(markdown_editor::init);

    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_project(&dir, window, cx));
    })
    .expect("open the project");
    cx.run_until_parked();

    // The note's quickshell block has a shell of its own.
    let editor = note_editor(&workspace, &mut cx);
    let block = editor
        .read_with(&cx, |editor, _| {
            editor.quickshell_blocks().into_iter().next()
        })
        .expect("the quickshell block");
    let shell = workspace
        .read_with(&cx, |workspace, cx| workspace.quickshell_of(0, block, cx))
        .expect("the quickshell block's shell");

    // The user right-clicks the quickshell and picks "Open in tab".
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_quickshell_menu(0, block, gpui_kit::point(px(10.), px(10.)), cx);
            workspace.run_menu(0, window, cx);
        });
    })
    .expect("open the quickshell in a tab");
    cx.run_until_parked();

    // The shell left the note for a tab of its own.
    assert!(
        workspace
            .read_with(&cx, |workspace, cx| workspace.quickshell_of(0, block, cx))
            .is_none(),
        "the note still shows the shell"
    );
    let in_tab = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .flat_map(|entry| entry.tabs.iter())
            .flat_map(|tab| tab.panes())
            .any(|pane| matches!(pane, super::Pane::Quickshell(open) if open == shell))
    });
    assert!(in_tab, "the quickshell did not open in a tab");

    // The user runs something in the tab and leaves the shell.
    shell.update(&mut cx, |shell, _| shell.write_input("echo in-tab"));
    shell.update(&mut cx, |shell, cx| {
        shell.on_key(&key_down("enter", None), cx)
    });
    for _ in 0..60 {
        shell.update(&mut cx, |shell, cx| shell.pump(cx));
        std::thread::sleep(Duration::from_millis(25));
    }
    shell.update(&mut cx, |shell, cx| shell.settle(cx));
    cx.run_until_parked();

    // The transcript settled back into the block the quickshell came from.
    let note = fs::read_to_string(dir.join("run.md")).expect("the note");
    assert!(
        note.contains("in-tab"),
        "the transcript did not settle into the block: {note}"
    );
    let block_text = editor
        .read_with(&cx, |editor, _| editor.code_block_at(block))
        .map(|info| info.text);
    assert!(
        block_text
            .as_ref()
            .is_some_and(|text| text.contains("in-tab")),
        "the transcript did not settle into the block: {block_text:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_quickshell_block_gets_a_terminal_and_commits_its_session() {
    let dir = crate::test_support::temp_project("voidterm-window", "live-block", BUSY_FILES);
    let mut cx = crate::test_support::headless_context();
    // The app registers the editor's key bindings at startup: the editor
    // claims Enter, the arrows and Backspace. A test that skips this hides
    // the keys the editor steals from a quickshell.
    cx.update(markdown_editor::init);

    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();

    // The note belongs to a project: the run writes its capture there.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_project(&dir, window, cx));
    })
    .expect("open the project");
    cx.run_until_parked();

    // The quickshell block has a terminal: the note shows it in the block's place.
    let editor = note_editor(&workspace, &mut cx);
    let block = editor.read_with(&cx, |editor, _| {
        editor.quickshell_blocks().into_iter().next()
    });
    let block = block.expect("the quickshell block");
    let tty = workspace
        .read_with(&cx, |workspace, cx| workspace.quickshell_of(0, block, cx))
        .expect("the quickshell block's terminal");

    // The terminal is seeded with the block's text and runs it.
    tty.update(&mut cx, |tty, cx| tty.run_line(cx));
    // While the block is live the note shows the terminal, not the output:
    // the transcript enters the document when the terminal is left.
    let mut shown = String::new();
    for _ in 0..80 {
        tty.update(&mut cx, |tty, cx| tty.pump(cx));
        std::thread::sleep(Duration::from_millis(50));
        shown = tty.read_with(&cx, |tty, _| {
            let capture = tty.capture();
            String::from_utf8_lossy(capture.range(0, capture.total()).unwrap_or(&[])).into_owned()
        });
        if shown.contains("out-1") {
            break;
        }
    }
    assert!(
        shown.contains("out-1"),
        "the terminal holds no output of the command: {shown}"
    );

    // The terminal grows with its output.
    let mut lines = 0;
    tty.update(&mut cx, |tty, _| lines = tty.session_lines());
    assert!(lines > 1, "the terminal holds {lines} lines");
    // And it follows the session: the newest output is what it shows.
    assert!(
        tty.read_with(&cx, |tty, _| tty.at_bottom()),
        "the terminal does not show the newest output"
    );

    // The user leaves the shell: the session ends, and the terminal commits.
    tty.update(&mut cx, |tty, _| tty.write_input("exit"));
    tty.update(&mut cx, |tty, cx| tty.run_line(cx));
    for _ in 0..80 {
        tty.update(&mut cx, |tty, cx| tty.pump(cx));
        std::thread::sleep(Duration::from_millis(50));
        if tty.read_with(&cx, |tty, _| tty.shell_exited()) {
            break;
        }
    }
    cx.run_until_parked();

    let body = note_editor(&workspace, &mut cx).read_with(&cx, |editor, _| editor.source());
    assert!(
        body.contains("out-1"),
        "the committed block holds no transcript: {body}"
    );
    // The transcript carries the prompt and the command, not just the result.
    assert!(body.contains("for i in 1 2 3 4 5"), "{body}");
    // The shell's exit is not part of the transcript.
    assert!(!body.contains("exit"), "{body}");
    assert!(!body.contains("```>"), "the block is still live: {body}");

    // The capture is on disk, with a header that says how it was made.
    let snippets = dir.join(".voidterm/snippets");
    let files = fs::read_dir(&snippets).expect("the snippets dir");
    let mut headers = Vec::new();
    for file in files {
        let file = file.expect("a snippet");
        let bytes = fs::read(file.path()).expect("read the snippet");
        headers.push(String::from_utf8_lossy(&bytes[..bytes.len().min(120)]).into_owned());
    }
    assert_eq!(headers.len(), 1, "the run wrote {headers:?}");
    assert!(
        headers[0].starts_with("# voidterm-capture "),
        "the capture has no header: {headers:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_shortcut_makes_a_quickshell_in_the_note() {
    let dir = crate::test_support::temp_project("voidterm-window", "qs-shortcut", PLAIN_FILES);
    let mut cx = crate::test_support::headless_context();
    cx.update(markdown_editor::init);
    // The window's own chords: the shortcut is one of them.
    cx.update(super::bind_keys);
    let (handle, workspace) = crate::test_support::project_window_with_shell(&mut cx, &dir, FISH);
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_project(&dir, window, cx));
    })
    .expect("open the project");
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 3);

    // The user presses the shortcut: the note grows a quickshell.
    crate::test_support::type_keys(&mut cx, handle, &["ctrl-shift-n"]);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 3);

    let editor = note_editor(&workspace, &mut cx);
    let blocks = editor.read_with(&cx, |editor, _| editor.quickshell_blocks());
    assert_eq!(blocks.len(), 1, "the shortcut made no quickshell");
    let source = editor.read_with(&cx, |editor, _| editor.source());
    assert!(source.contains("```qs"), "{source}");

    let _ = fs::remove_dir_all(&dir);
}

/// The note follows the shell: the shell grows with its output, and the note
/// scrolls down by what the shell grew, so the newest output stays in view.
#[test]
fn the_note_follows_a_quickshell_as_it_grows() {
    let dir = crate::test_support::temp_project("voidterm-window", "qs-follow", LIVE_FILES);
    let mut cx = crate::test_support::headless_context();
    cx.update(markdown_editor::init);
    // A window shorter than the shell grows: the shell's foot runs past the
    // note's foot.
    let (handle, workspace) = crate::test_support::open_workspace_window(
        &mut cx,
        &dir,
        "/bin/sh",
        crate::test_support::WorkspaceKind::Project,
        size(px(900.0), px(420.0)),
    );
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_project(&dir, window, cx));
    })
    .expect("open the project");
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 5);

    let editor = note_editor(&workspace, &mut cx);
    let block = editor.read_with(&cx, |editor, _| {
        editor.quickshell_blocks().into_iter().next()
    });
    let block = block.expect("the quickshell block");
    let shell = workspace
        .read_with(&cx, |workspace, cx| workspace.quickshell_of(0, block, cx))
        .expect("the quickshell");
    let scroll = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .document(0, cx)
            .expect("a document")
            .scroll
            .clone()
    });

    // The command prints more lines than the note is tall: the shell grows
    // past the note's foot.
    crate::test_support::type_keys(
        &mut cx,
        handle,
        &["s", "e", "q", "space", "1", "space", "4", "0", "enter"],
    );
    for _ in 0..60 {
        shell.update(&mut cx, |shell, cx| shell.pump(cx));
        std::thread::sleep(Duration::from_millis(25));
    }
    crate::test_support::render_frames(&mut cx, handle, 5);

    // The shell grew, and the note followed it down.
    let offset = scroll.offset().y;
    assert!(
        offset < px(0.0),
        "the note did not follow the shell: the offset is {offset:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_user_can_select_text_in_the_quickshell() {
    if !Path::new(FISH).exists() {
        eprintln!("no fish; skipping the quickshell selection test");
        return;
    }
    let dir = crate::test_support::temp_project("voidterm-window", "qs-select", LIVE_FILES);
    let mut cx = crate::test_support::headless_context();
    cx.update(markdown_editor::init);
    let (handle, workspace) = crate::test_support::project_window_with_shell(&mut cx, &dir, FISH);
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_project(&dir, window, cx));
    })
    .expect("open the project");
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 5);

    let editor = note_editor(&workspace, &mut cx);
    let block = editor.read_with(&cx, |editor, _| {
        editor.quickshell_blocks().into_iter().next()
    });
    let block = block.expect("the quickshell block");
    let shell = workspace
        .read_with(&cx, |workspace, cx| workspace.quickshell_of(0, block, cx))
        .expect("the quickshell");
    // The user runs a command, so the shell has text to select.
    crate::test_support::type_keys(
        &mut cx,
        handle,
        &[
            "e", "c", "h", "o", "space", "s", "e", "l", "e", "c", "t", "enter",
        ],
    );
    for _ in 0..40 {
        shell.update(&mut cx, |shell, cx| shell.pump(cx));
        std::thread::sleep(Duration::from_millis(25));
    }
    crate::test_support::render_frames(&mut cx, handle, 5);

    // The user drags across the shell.
    let (origin, cell) = shell.read_with(&cx, |shell, _| shell.surface());
    let start = origin + gpui_kit::point(px(1.0), px(1.0));
    let end = origin + gpui_kit::point(cell.width * 20.0, cell.height * 2.0);
    crate::test_support::mouse_down(
        &mut cx,
        handle,
        gpui_kit::MouseButton::Left,
        start.x.as_f32(),
        start.y.as_f32(),
    );
    crate::test_support::mouse_move(
        &mut cx,
        handle,
        end.x.as_f32(),
        end.y.as_f32(),
        Some(gpui_kit::MouseButton::Left),
    );
    crate::test_support::mouse_up(&mut cx, handle, end.x.as_f32(), end.y.as_f32());

    assert!(
        shell.read_with(&cx, |shell, _| shell.has_selection()),
        "the drag selected nothing"
    );
    let selected = shell.read_with(&cx, |shell, _| shell.selected_text());
    assert!(
        selected.is_some_and(|text| !text.is_empty()),
        "the selection holds no text"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_markdown_file_hosts_and_opens_its_quickshell() {
    let dir = crate::test_support::temp_project(
        "voidterm-window",
        "markdown-qs",
        &[
            ("research.md", "# Research\n\nA note.\n"),
            ("docs/run.md", "# Run\n\n```qs\n\n```\n"),
            ("voidterm.toml", "[project]\n"),
        ],
    );
    let path = dir.join("docs/run.md");
    let mut cx = crate::test_support::headless_context();
    cx.update(markdown_editor::init);
    let (handle, workspace) =
        crate::test_support::project_window_with_shell(&mut cx, &dir, "/bin/sh");
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(path.clone(), window, cx);
        });
    })
    .expect("open the markdown file");
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 5);

    let (space, block) = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(space, cx)];
        let view = tab.markdown_view().expect("the markdown tab");
        let block = view
            .read(cx)
            .state
            .read(cx)
            .quickshell_blocks()
            .into_iter()
            .next()
            .expect("the quickshell block");
        (space, block)
    });
    let shell = workspace
        .read_with(&cx, |workspace, cx| {
            workspace.quickshell_of_markdown(space, &path, block, cx)
        })
        .expect("the markdown file's quickshell shell");
    // The master note's scope is untouched.
    assert!(
        workspace.read_with(&cx, |workspace, cx| workspace
            .quickshells(space, cx)
            .is_empty()),
        "the file's quickshell leaked into the master note"
    );

    // Right-click and Open in tab moves the file's shell into a tab.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_quickshell_menu_for(
                space,
                super::quickshell::QuickshellTarget::File(path.clone()),
                block,
                gpui_kit::point(px(10.), px(10.)),
                cx,
            );
            workspace.run_menu(0, window, cx);
        });
    })
    .expect("open the markdown quickshell in a tab");
    cx.run_until_parked();
    assert!(
        workspace
            .read_with(&cx, |workspace, cx| {
                workspace.quickshell_of_markdown(space, &path, block, cx)
            })
            .is_none(),
        "the file still shows the shell in place"
    );
    let (in_tab, target) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        let in_tab = entry
            .tabs
            .iter()
            .flat_map(|tab| tab.panes())
            .any(|pane| matches!(pane, super::Pane::Quickshell(open) if open == shell));
        let target = workspace
            .documents
            .quickshell_tabs
            .iter()
            .find(|tab| tab.shell == shell)
            .map(|tab| tab.target.clone());
        (in_tab, target)
    });
    assert!(in_tab, "the file's quickshell did not open in a tab");
    assert_eq!(
        target,
        Some(super::quickshell::QuickshellTarget::File(path.clone()))
    );

    // Running the shell and settling puts the transcript back in the file's block.
    shell.update(&mut cx, |shell, _| shell.write_input("echo markdown-qs"));
    shell.update(&mut cx, |shell, cx| {
        shell.on_key(&key_down("enter", None), cx)
    });
    for _ in 0..60 {
        shell.update(&mut cx, |shell, cx| shell.pump(cx));
        std::thread::sleep(Duration::from_millis(25));
    }
    shell.update(&mut cx, |shell, cx| shell.settle(cx));
    cx.run_until_parked();
    let block_text = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        entry
            .tabs
            .iter()
            .filter_map(|tab| tab.markdown_view())
            .map(|view| view.read(cx).state.read(cx).source())
            .next()
    });
    assert!(
        block_text
            .as_deref()
            .is_some_and(|source| source.contains("markdown-qs")),
        "the transcript did not settle into the markdown file: {block_text:?}"
    );
    assert!(
        workspace.read_with(&cx, |workspace, _| workspace
            .documents
            .quickshell_tabs
            .is_empty()),
        "the quickshell tab did not close after settling"
    );

    let _ = fs::remove_dir_all(&dir);
}
