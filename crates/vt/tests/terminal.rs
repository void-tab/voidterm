//! Terminal, formatter, effects, modes, and scrollback behavior against the real library.
//!
//! libghostty-vt is native code, so these tests are skipped under Miri; the pure-Rust unit
//! tests inside the crate are the ones Miri runs.
#![cfg(not(miri))]

use vt::{
    ClipboardContent, ClipboardLocation, ColorScheme, Effect, Extras, Format, Mode, PromptKind,
    ScrollViewport, Size, Terminal, TerminalOptions, VtError,
};

fn terminal(cols: u16, rows: u16) -> Terminal {
    Terminal::new(TerminalOptions {
        size: Size::new(cols, rows, 9, 18),
        ..TerminalOptions::default()
    })
    .expect("terminal")
}

fn plain(terminal: &Terminal) -> String {
    String::from_utf8(terminal.format(Format::Plain).expect("format")).expect("utf-8")
}

#[test]
fn plain_text_drops_styles_and_trailing_blank_lines() {
    let mut t = terminal(80, 24);
    t.write(b"Hello, \x1b[1;32mworld\x1b[0m!\r\n");
    assert_eq!(plain(&t), "Hello, world!");
}

#[test]
fn cursor_addressing_overwrites_what_was_there() {
    let mut t = terminal(80, 24);
    t.write(b"Line 1\r\nLine 2: \x1b[1mBold\x1b[0m\r\nLine 3: placeholder\r\n");
    t.write(b"\x1b[3;1H\x1b[2KLine 3: Overwritten!\r\n");
    t.write(b"\x1b[5;10HPlaced at (5,10)");
    assert_eq!(
        plain(&t),
        "Line 1\nLine 2: Bold\nLine 3: Overwritten!\n\n         Placed at (5,10)"
    );
}

#[test]
fn trailing_spaces_are_trimmed_unless_trim_is_turned_off() {
    let mut t = terminal(80, 24);
    t.write(b"a  \r\nb");
    assert_eq!(plain(&t), "a\nb");

    let mut formatter = t.formatter().expect("formatter");
    formatter.set_trim(false).expect("trim off");
    let untrimmed = String::from_utf8(formatter.to_bytes().expect("format")).expect("utf-8");
    assert_eq!(untrimmed, "a  \nb");
}

#[test]
fn unwrap_joins_rows_that_wrapped() {
    let mut t = terminal(5, 4);
    t.write(b"abcdefgh");
    assert_eq!(plain(&t), "abcde\nfgh");

    let mut formatter = t.formatter().expect("formatter");
    formatter.set_unwrap(true).expect("unwrap");
    let unwrapped = String::from_utf8(formatter.to_bytes().expect("format")).expect("utf-8");
    assert_eq!(unwrapped, "abcdefgh");
}

#[test]
fn a_sequence_may_be_split_across_writes() {
    let mut whole = terminal(80, 24);
    whole.write(b"a\x1b[31mb\x1b[0m\r\n");

    let mut split = terminal(80, 24);
    for byte in b"a\x1b[31mb\x1b[0m\r\n" {
        split.write(std::slice::from_ref(byte));
    }

    assert_eq!(plain(&split), plain(&whole));
}

#[test]
fn the_primary_screen_reflows_on_resize() {
    let mut t = terminal(5, 4);
    t.write(b"abcdefgh");
    assert_eq!(plain(&t), "abcde\nfgh");

    t.resize(Size::new(10, 4, 9, 18)).expect("resize wider");
    assert_eq!(plain(&t), "abcdefgh");

    t.resize(Size::new(3, 4, 9, 18)).expect("resize narrower");
    assert_eq!(plain(&t), "abc\ndef\ngh");
}

#[test]
fn a_terminal_needs_at_least_one_cell() {
    assert!(matches!(
        Terminal::new(TerminalOptions {
            size: Size::new(0, 24, 9, 18),
            ..TerminalOptions::default()
        }),
        Err(VtError::InvalidArgument(_))
    ));

    let mut t = terminal(80, 24);
    assert!(matches!(
        t.resize(Size::new(80, 0, 9, 18)),
        Err(VtError::InvalidArgument(_))
    ));
}

#[test]
fn bell_title_and_pwd_are_queued_and_the_values_are_readable() {
    let mut t = terminal(80, 24);
    t.write(b"\x07\x1b]2;Hi\x07\x1b]7;file://host/tmp\x07");

    assert_eq!(
        t.take_effects(),
        vec![Effect::Bell, Effect::TitleChanged, Effect::PwdChanged]
    );
    assert_eq!(t.title().expect("title"), Some(b"Hi".to_vec()));
    assert_eq!(t.pwd().expect("pwd"), Some(b"file://host/tmp".to_vec()));
}

#[test]
fn a_terminal_without_a_title_reports_none() {
    let t = terminal(80, 24);
    assert_eq!(t.title().expect("title"), None);
    assert_eq!(t.pwd().expect("pwd"), None);
}

#[test]
fn protocol_replies_are_queued_for_the_program() {
    let mut t = terminal(80, 24);
    // DSR cursor position, DECRQM for cursor visibility, XTWINOPS 14 pixel size.
    t.write(b"\x1b[6n\x1b[?25$p\x1b[14t");

    assert_eq!(
        t.take_effects(),
        vec![Effect::WritePty(
            b"\x1b[1;1R\x1b[?25;1$y\x1b[4;432;720t".to_vec()
        )]
    );
}

#[test]
fn the_size_report_follows_the_geometry_from_resize() {
    let mut t = terminal(80, 24);
    t.resize(Size::new(40, 10, 8, 16)).expect("resize");
    t.write(b"\x1b[14t");

    assert_eq!(
        t.take_effects(),
        vec![Effect::WritePty(b"\x1b[4;160;320t".to_vec())]
    );
    assert_eq!(t.size(), Size::new(40, 10, 8, 16));
    assert_eq!(t.cols().expect("cols"), 40);
}

#[test]
fn the_color_scheme_answer_follows_the_embedder() {
    let mut t = terminal(80, 24);
    t.write(b"\x1b[?996n");
    assert_eq!(
        t.take_effects(),
        vec![Effect::WritePty(b"\x1b[?997;1n".to_vec())]
    );

    t.set_color_scheme(ColorScheme::Light);
    t.write(b"\x1b[?996n");
    assert_eq!(
        t.take_effects(),
        vec![Effect::WritePty(b"\x1b[?997;2n".to_vec())]
    );
}

#[test]
fn clipboard_writes_and_reads_are_denied() {
    let mut t = terminal(80, 24);
    t.write(b"\x1b]52;c;SGVsbG8=\x07");
    assert_eq!(
        t.take_effects(),
        vec![Effect::ClipboardWrite {
            location: ClipboardLocation::Standard,
            contents: vec![ClipboardContent {
                mime: b"text/plain".to_vec(),
                data: b"Hello".to_vec(),
            }],
        }]
    );

    // A denied read is answered with an empty OSC 52 response, never with clipboard bytes.
    t.write(b"\x1b]52;c;?\x07");
    assert_eq!(
        t.take_effects(),
        vec![
            Effect::ClipboardRead {
                location: ClipboardLocation::Standard
            },
            Effect::WritePty(b"\x1b]52;c;\x07".to_vec()),
        ]
    );
}

#[test]
fn kitty_clipboard_paste_event_lists_types_and_grants_the_follow_up_read() {
    let mut t = terminal(80, 24);
    t.write(b"\x1b[?5522h");
    assert!(t.mode(Mode::KITTY_PASTE_EVENTS).expect("mode"));

    let contents = vec![
        ClipboardContent {
            mime: b"text/plain".to_vec(),
            data: b"hello".to_vec(),
        },
        ClipboardContent {
            mime: b"image/png".to_vec(),
            data: b"\x89PNG".to_vec(),
        },
    ];
    let event = t
        .clipboard_paste(&contents, ClipboardLocation::Standard, true)
        .expect("paste")
        .expect("a paste event");
    assert!(
        event.starts_with(b"\x1b]5522;type=read:status=OK"),
        "not a Kitty paste event: {event:?}"
    );
    assert_eq!(
        event
            .windows(b";dGV4dC9wbGFpbiBpbWFnZS9wbmcK".len())
            .filter(|window| *window == b";dGV4dC9wbGFpbiBpbWFnZS9wbmcK")
            .count(),
        1,
        "the event did not list both MIME types: {event:?}"
    );
    assert!(
        !event.windows(5).any(|window| window == b"hello"),
        "the paste event leaked clipboard text: {event:?}"
    );
    assert!(
        t.take_effects().is_empty(),
        "the paste event was also queued"
    );

    let prefix = b"type=read:status=OK:pw=";
    let start = event
        .windows(prefix.len())
        .position(|window| window == prefix)
        .map(|index| index + prefix.len())
        .expect("the event carries a password");
    let end = event[start..]
        .windows(2)
        .position(|window| window == b"\x1b\\")
        .map(|index| start + index)
        .expect("the event terminates with ST");
    let password = std::str::from_utf8(&event[start..end]).expect("password is text");

    // The program's follow-up read with the password is granted once and can
    // request the image representation.
    let read =
        format!("\x1b]5522;type=read:pw={password}:name=UGFzdGUgZXZlbnQ=;aW1hZ2UvcG5n\x1b\\");
    t.write(read.as_bytes());
    let effects = t.take_effects();
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::ClipboardRead { .. })),
        "a granted read was denied: {effects:?}"
    );
    let reply = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::WritePty(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
            _ => None,
        })
        .expect("the read produced a reply");
    assert!(reply.contains("status=OK"), "{reply:?}");
    assert!(
        reply.contains("status=DATA")
            && reply.contains("mime=aW1hZ2UvcG5n")
            && reply.contains(";iVBORw=="),
        "the reply did not carry the image: {reply:?}"
    );

    // The event's grant is one-time, so the same password's next read is refused.
    let read_again = format!("\x1b]5522;type=read:pw={password}:name=YXBw;dGV4dC9wbGFpbg==\x1b\\");
    t.write(read_again.as_bytes());
    let effects = t.take_effects();
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::ClipboardRead { .. })),
        "an ungranted read was not reported: {effects:?}"
    );
    let reply = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::WritePty(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
            _ => None,
        })
        .expect("the denied read produced a reply");
    assert!(reply.contains("status=EPERM"), "{reply:?}");
}

#[test]
fn an_ungranted_clipboard_image_read_is_denied() {
    let mut t = terminal(80, 24);
    t.set_clipboard(&[
        ClipboardContent {
            mime: b"text/plain".to_vec(),
            data: b"secret text".to_vec(),
        },
        ClipboardContent {
            mime: b"image/png".to_vec(),
            data: b"SECRET-IMAGE-BYTES".to_vec(),
        },
    ]);
    // Ungranted read requesting image/png (base64 of "image/png").
    t.write(b"\x1b]5522;type=read:id=i1;aW1hZ2UvcG5n\x1b\\");
    let effects = t.take_effects();
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::ClipboardRead { .. })),
        "ungranted image read was not denied: {effects:?}"
    );
    let reply: String = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::WritePty(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
            _ => None,
        })
        .collect();
    assert!(reply.contains("status=EPERM"), "{reply:?}");
    assert!(!reply.contains("status=DATA"), "{reply:?}");
    assert!(!reply.contains("U0VDUkVU"), "image bytes leaked: {reply:?}");
}

#[test]
fn a_text_paste_uses_the_text_representation_and_rejects_unsafe_input() {
    let t = terminal(80, 24);
    let contents = vec![
        ClipboardContent {
            mime: b"text/plain".to_vec(),
            data: b"hello".to_vec(),
        },
        ClipboardContent {
            mime: b"image/png".to_vec(),
            data: b"\x89PNG".to_vec(),
        },
    ];
    assert_eq!(
        t.clipboard_paste(&contents, ClipboardLocation::Standard, true)
            .expect("paste"),
        Some(b"hello".to_vec())
    );

    let image_only = vec![ClipboardContent {
        mime: b"image/png".to_vec(),
        data: b"\x89PNG".to_vec(),
    }];
    assert_eq!(
        t.clipboard_paste(&image_only, ClipboardLocation::Standard, true)
            .expect("paste"),
        None,
        "an image-only clipboard has no text to paste without mode 5522"
    );

    let unsafe_text = vec![ClipboardContent {
        mime: b"text/plain".to_vec(),
        data: b"printf hi\nrm -rf /\n".to_vec(),
    }];
    assert!(matches!(
        t.clipboard_paste(&unsafe_text, ClipboardLocation::Standard, false),
        Err(VtError::Rejected)
    ));
}

#[test]
fn a_finished_command_reports_its_exit_code() {
    let mut t = terminal(80, 24);
    // Prompt, command submitted, its output, then the command end with status 7.
    t.write(b"\x1b]133;A\x07\x1b]133;B\x07\x1b]133;C\x07out\r\n\x1b]133;D;7\x07");
    assert_eq!(
        t.take_effects(),
        vec![
            Effect::PromptBoundary {
                kind: PromptKind::Primary
            },
            Effect::CommandStarted {
                text: String::new()
            },
            Effect::CommandFinished { exit_code: Some(7) },
        ]
    );

    // A shell that omits the exit code still reports the command.
    t.write(b"\x1b]133;A\x07\x1b]133;C\x07out\r\n\x1b]133;D\x07");
    assert_eq!(
        t.take_effects(),
        vec![
            Effect::PromptBoundary {
                kind: PromptKind::Primary
            },
            Effect::CommandStarted {
                text: String::new()
            },
            Effect::CommandFinished { exit_code: None },
        ]
    );
}

#[test]
fn a_command_carries_the_text_the_shell_reported() {
    let mut t = terminal(80, 24);
    // The shell reports the command line with the output-start marker.
    t.write(b"\x1b]133;C;cmdline=echo hi\x07");
    assert_eq!(
        t.take_effects(),
        vec![Effect::CommandStarted {
            text: "echo hi".to_string()
        }]
    );
}

#[test]
fn a_prompt_without_a_command_reports_no_finish() {
    let mut t = terminal(80, 24);
    // fish redraws the prompt with A/B and an empty Enter sends nothing else.
    t.write(b"\x1b]133;A\x07\x1b]133;B\x07\x1b]133;A\x07\x1b]133;B\x07");
    let effects = t.take_effects();
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::CommandFinished { .. })),
        "a prompt is not a command: {effects:?}"
    );

    // A command end left over from a shell that skipped the output start is ignored.
    t.write(b"\x1b]133;D;1\x07");
    assert!(t.take_effects().is_empty());
}

#[test]
fn a_reset_is_reported() {
    let mut t = terminal(80, 24);
    t.write(b"text\x1bc");
    let effects = t.take_effects();
    assert_eq!(effects.last(), Some(&Effect::Reset), "{effects:?}");
    assert_eq!(plain(&t), "");
}

#[test]
fn desktop_notifications_and_progress_reports_are_effects() {
    let mut t = terminal(20, 4);
    t.write(b"\x1b]9;Build finished\x07\x1b]9;4;1;42\x07\x1b]9;4;3\x07");

    let effects = t.take_effects();
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::DesktopNotification { body, .. } if body.contains("Build finished")
        )),
        "{effects:?}"
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Progress {
                state: vt::ProgressState::Set,
                progress: Some(42)
            }
        )),
        "{effects:?}"
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Progress {
                state: vt::ProgressState::Indeterminate,
                ..
            }
        )),
        "{effects:?}"
    );

    t.write(b"\x1b]9;4;0\x07");
    let effects = t.take_effects();
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Progress {
                state: vt::ProgressState::Remove,
                ..
            }
        )),
        "{effects:?}"
    );
}

#[test]
fn a_flood_of_effects_is_bounded_and_counted() {
    let mut t = terminal(80, 24);
    t.write(&vec![0x07; 5000]);
    assert!(t.take_effects().len() <= 4096);
    assert!(t.dropped_effects() > 0);
}

#[test]
fn modes_can_be_read_and_written() {
    let mut t = terminal(80, 24);
    assert!(!t.mode(Mode::BRACKETED_PASTE).expect("mode"));
    assert!(t.mode(Mode::CURSOR_VISIBLE).expect("mode"));

    t.write(b"\x1b[?2004h\x1b[?25l");
    assert!(t.mode(Mode::BRACKETED_PASTE).expect("mode"));
    assert!(!t.mode(Mode::CURSOR_VISIBLE).expect("mode"));

    t.set_mode(Mode::CURSOR_VISIBLE, true).expect("set mode");
    assert!(t.mode(Mode::CURSOR_VISIBLE).expect("mode"));

    assert!(!t.mouse_tracking().expect("mouse"));
    t.write(b"\x1b[?1000h");
    assert!(t.mouse_tracking().expect("mouse"));
    assert_eq!(t.kitty_keyboard_flags().expect("kitty"), 0);
}

#[test]
fn a_mode_the_library_does_not_know_is_invalid() {
    let t = terminal(80, 24);
    assert!(matches!(
        t.mode(Mode::new(9999, false)),
        Err(VtError::InvalidValue)
    ));
}

#[test]
fn scrollback_keeps_history_and_the_viewport_scrolls() {
    let mut t = terminal(80, 5);
    for line in 0..12 {
        t.write(format!("line {line}\r\n").as_bytes());
    }

    let bar = t.scrollbar().expect("scrollbar");
    assert_eq!((bar.total, bar.len), (13, 5));
    assert_eq!(bar.offset, 8);

    t.scroll_viewport(ScrollViewport::Top)
        .expect("scroll to top");
    assert_eq!(t.scrollbar().expect("scrollbar").offset, 0);

    t.scroll_viewport(ScrollViewport::Delta(3))
        .expect("scroll down");
    assert_eq!(t.scrollbar().expect("scrollbar").offset, 3);

    t.scroll_viewport(ScrollViewport::Bottom)
        .expect("scroll to bottom");
    assert_eq!(t.scrollbar().expect("scrollbar").offset, 8);

    // The formatter covers the primary screen, scrollback included, wherever the viewport is.
    assert_eq!(
        plain(&t),
        "line 0\nline 1\nline 2\nline 3\nline 4\nline 5\nline 6\nline 7\nline 8\nline 9\nline 10\nline 11"
    );
}

#[test]
fn rows_are_separated_by_newlines_in_text_and_carriage_returns_in_vt() {
    let mut t = terminal(80, 24);
    t.write(b"one\r\ntwo\r\n");

    assert_eq!(plain(&t), "one\ntwo");
    let vt = String::from_utf8(t.format(Format::Vt).expect("vt")).expect("utf-8");
    assert!(vt.contains("one\r\ntwo"), "{vt:?}");
}

#[test]
fn vt_and_html_output_carry_the_styles_plain_text_drops() {
    let mut t = terminal(80, 24);
    t.write(b"\x1b[31mred\x1b[0m");

    let vt = String::from_utf8(t.format(Format::Vt).expect("vt")).expect("utf-8");
    assert!(vt.contains("red"), "{vt:?}");
    assert!(
        vt.contains("\x1b]4;1;"),
        "the palette is part of VT output: {vt:?}"
    );

    let html = String::from_utf8(t.format(Format::Html).expect("html")).expect("utf-8");
    assert!(html.starts_with("<style>"), "{html:?}");
    assert!(html.contains("red"), "{html:?}");
}

#[test]
fn vt_extras_decide_which_state_is_recreated() {
    let mut t = terminal(80, 24);
    t.write(b"\x1b[31mred\x1b[0m");

    let mut formatter = t.formatter().expect("formatter");
    formatter.set_format(Format::Vt).expect("vt");

    formatter.set_extras(Extras::NONE).expect("extras");
    let bare = String::from_utf8(formatter.to_bytes().expect("format")).expect("utf-8");
    assert!(bare.contains("red"), "{bare:?}");
    assert!(
        !bare.contains("\x1b]4;"),
        "no palette without the extra: {bare:?}"
    );

    formatter.set_extras(Extras::PALETTE).expect("extras");
    let with_palette = String::from_utf8(formatter.to_bytes().expect("format")).expect("utf-8");
    assert!(with_palette.contains("\x1b]4;1;"), "{with_palette:?}");
}
