//! Command output capture and the command line the shell is typing.

use super::*;

#[test]
fn each_completed_command_reads_its_own_output_range() {
    let mut capture = term::Capture::new();
    capture.push(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    capture.push(b"echo one\r\n\x1b]133;C\x07one\r\n\x1b]133;D;0\x07");
    capture.push(b"\x1b]133;A\x07$ \x1b]133;B\x07");
    capture.push(b"bad\r\n\x1b]133;C\x07err\r\n\x1b]133;D;2\x07");
    // A bare command end is ignored and does not stop the walk.
    capture.push(b"\x1b]133;D;0\x07");

    let mut cursor = 0;
    let mut output_start = None;
    assert_eq!(
        next_command_output(&capture, &mut cursor, &mut output_start).as_deref(),
        Some(&b"one\r\n"[..])
    );
    assert_eq!(
        next_command_output(&capture, &mut cursor, &mut output_start).as_deref(),
        Some(&b"err\r\n"[..])
    );
    assert_eq!(
        next_command_output(&capture, &mut cursor, &mut output_start),
        None
    );
}

#[test]
fn a_long_command_output_is_cut_and_flagged() {
    let short = vec![b'a'; 1024];
    let (kept, truncated) = cap_output(short.clone());
    assert_eq!(kept, short);
    assert!(!truncated);

    let huge = vec![b'a'; super::MAX_COMMAND_BLOCK_BYTES + 100];
    let (kept, truncated) = cap_output(huge);
    assert!(truncated);
    assert!(kept.len() <= super::MAX_COMMAND_BLOCK_BYTES);
    assert!(!kept.is_empty());
}

#[test]
fn the_input_line_starts_after_the_prompt() {
    let mut terminal = vt::Terminal::new(vt::TerminalOptions {
        size: TerminalSize::new(80, 24, 8, 19),
        ..vt::TerminalOptions::default()
    })
    .expect("terminal");
    terminal.write(b"$ \x1b]133;B\x07nmap -sS");
    let anchor = SelectionPoint::new(2, 0, Space::Active);
    assert_eq!(
        super::input_text(&terminal, anchor).as_deref(),
        Some("nmap -sS")
    );
}

#[test]
fn an_input_line_that_has_not_started_has_no_text() {
    let mut terminal = vt::Terminal::new(vt::TerminalOptions {
        size: TerminalSize::new(80, 24, 8, 19),
        ..vt::TerminalOptions::default()
    })
    .expect("terminal");
    terminal.write(b"$ ");
    // At the input start the line is empty, not missing.
    let anchor = SelectionPoint::new(2, 0, Space::Active);
    assert_eq!(super::input_text(&terminal, anchor).as_deref(), Some(""));
    // An anchor ahead of the cursor cannot select a line.
    let ahead = SelectionPoint::new(5, 0, Space::Active);
    assert_eq!(super::input_text(&terminal, ahead), None);
}
