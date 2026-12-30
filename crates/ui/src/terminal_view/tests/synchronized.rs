//! Synchronized output: an update paints only when it ends, or when its hold expires.

/// The text the pane's frame paints, row by row.
fn painted_text(view: &super::TerminalView) -> String {
    view.surface
        .frame
        .rows
        .iter()
        .map(|row| row.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_synchronized_output_update_paints_only_when_it_ends() {
    let (mut cx, _handle, terminal) = crate::test_support::terminal_pane_window("/bin/sh");

    // Half an update: the begin marker and some cells. The cells go on their own row,
    // and the cursor returns to the prompt's row, because the shell's first prompt
    // starts with a carriage return and would overwrite whatever sits at the cursor.
    terminal.update(&mut cx, |view, _| {
        view.session
            .terminal_mut()
            .write(b"\x1b[?2026h\x1b[6;1HHELD\x1b[1;1H");
    });
    let before = terminal.read_with(&cx, |view, _| painted_text(view));

    terminal.update(&mut cx, |view, cx| view.tick(cx));
    let held = terminal.read_with(&cx, |view, _| painted_text(view));
    assert_eq!(held, before, "the pane painted a half-written update");
    assert!(!held.contains("HELD"));

    // The end marker makes the whole update visible at once.
    terminal.update(&mut cx, |view, cx| {
        view.session.terminal_mut().write(b"\x1b[?2026l");
        view.tick(cx);
    });
    assert!(
        terminal
            .read_with(&cx, |view, _| painted_text(view))
            .contains("HELD"),
        "the completed update never painted"
    );
}

#[test]
fn a_synchronized_output_hold_expires() {
    let (mut cx, _handle, terminal) = crate::test_support::terminal_pane_window("/bin/sh");
    terminal.update(&mut cx, |view, _| {
        view.session
            .terminal_mut()
            .write(b"\x1b[?2026h\x1b[6;1HSTUCK\x1b[1;1H");
        // A program that died between the begin and end markers never ends the hold.
        view.surface.sync_since = Some(std::time::Instant::now() - super::SYNC_HOLD_TIMEOUT);
    });
    terminal.update(&mut cx, |view, cx| view.tick(cx));
    assert!(
        terminal
            .read_with(&cx, |view, _| painted_text(view))
            .contains("STUCK"),
        "an expired hold still froze the pane"
    );
}
