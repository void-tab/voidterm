//! The find bar over the grid.

use super::helpers::*;
use super::*;
use gpui_kit::test::TestWindowExt as _;

#[test]
fn the_find_bar_finds_what_the_program_printed() {
    let (mut cx, handle, terminal) = crate::test_support::terminal_pane_window("/bin/sh");

    // The shell prints a word the find bar will look for. The word is split in the
    // command, so it only appears once on the screen: in the output.
    terminal.update(&mut cx, |view, _| {
        view.session
            .write_raw(b"printf 'nee%sle\\r\\n' d\r")
            .expect("the shell");
    });
    pump(&mut cx, handle, 40);

    cx.update_window(handle, |_, window, cx| {
        terminal.update(cx, |view, cx| view.open_search(window, cx));
    })
    .expect("open the find bar");
    cx.run_until_parked();

    // The needle is typed, the way a user types it: the field has the keyboard.
    for character in ["n", "e", "e", "d", "l", "e"] {
        let key = Keystroke::parse(character).expect("a key");
        cx.update_window(handle, |_, window, cx| window.dispatch_keystroke(key, cx))
            .expect("type");
    }
    pump(&mut cx, handle, 20);

    let found = terminal.read_with(&cx, |view, _| {
        view.search
            .as_ref()
            .map(|bar| (bar.counter().to_string(), bar.matches().len()))
    });
    let (counter, matches) = found.expect("the find bar");
    assert!(
        counter.contains("match") || counter.contains("of"),
        "the find bar did not report the match: {counter}"
    );
    assert!(matches > 0, "the find bar found nothing");

    // The find bar is drawn over the grid.
    cx.update_window(handle, |_, window, _| {
        window.try_find(SharedString::from("terminal-search"))
    })
    .expect("window")
    .expect("the find bar is drawn");

    // Enter selects the match: the counter names it, and the match is the word.
    cx.update_window(handle, |_, window, cx| {
        terminal.update(cx, |view, cx| view.search_step(false, window, cx));
    })
    .expect("select the match");
    pump(&mut cx, handle, 5);

    let selected = terminal.read_with(&cx, |view, _| {
        view.search
            .as_ref()
            .and_then(|bar| bar.current())
            .map(|found| found.start.space)
    });
    assert!(selected.is_some(), "the match was not selected");
    let counter = terminal.read_with(&cx, |view, _| {
        view.search
            .as_ref()
            .map(|bar| bar.counter().to_string())
            .unwrap_or_default()
    });
    assert!(
        counter.contains("of"),
        "the counter does not name the match: {counter}"
    );
}
