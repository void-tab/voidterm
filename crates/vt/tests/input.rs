//! Key, mouse, focus, and paste encoding against the real library.
//!
//! libghostty-vt is native code, so these tests are skipped under Miri.
#![cfg(not(miri))]

use vt::key::{Key, KeyAction, KeyEncoder, KeyEvent, KittyFlags, Mods};
use vt::mouse::{
    MouseAction, MouseButton, MouseEncoder, MouseEvent, MouseFormat, MouseGeometry, MouseTracking,
};
use vt::{Mode, Size, Terminal, TerminalOptions, VtError, focus, paste};

fn terminal() -> Terminal {
    Terminal::new(TerminalOptions {
        size: Size::new(80, 24, 10, 20),
        ..TerminalOptions::default()
    })
    .expect("terminal")
}

fn press(key: Key, mods: Mods, text: &str, unshifted: u32) -> KeyEvent {
    let mut event = KeyEvent::new().expect("event");
    event.set_action(KeyAction::Press).expect("action");
    event.set_key(key).expect("key");
    event.set_mods(mods).expect("mods");
    event.set_text(text).expect("text");
    event.set_unshifted_codepoint(unshifted).expect("codepoint");
    event
}

fn key_bytes(encoder: &KeyEncoder, event: &KeyEvent) -> Vec<u8> {
    let mut out = Vec::new();
    encoder.encode(event, &mut out).expect("encode");
    out
}

fn mouse_event(action: MouseAction, button: Option<MouseButton>, x: f32, y: f32) -> MouseEvent {
    let mut event = MouseEvent::new().expect("event");
    event.set_action(action).expect("action");
    match button {
        Some(button) => event.set_button(button).expect("button"),
        None => event.clear_button().expect("clear button"),
    }
    event.set_position(x, y).expect("position");
    event
}

fn mouse_bytes(encoder: &MouseEncoder, event: &MouseEvent) -> Vec<u8> {
    let mut out = Vec::new();
    encoder.encode(event, &mut out).expect("encode");
    out
}

#[test]
fn legacy_key_encoding() {
    let encoder = KeyEncoder::new().expect("encoder");

    assert_eq!(
        key_bytes(&encoder, &press(Key::A, Mods::NONE, "a", 'a' as u32)),
        b"a"
    );
    assert_eq!(
        key_bytes(&encoder, &press(Key::A, Mods::SHIFT, "A", 'a' as u32)),
        b"A"
    );
    assert_eq!(
        key_bytes(&encoder, &press(Key::C, Mods::CTRL, "", 'c' as u32)),
        b"\x03"
    );
    assert_eq!(
        key_bytes(&encoder, &press(Key::ENTER, Mods::NONE, "", 0)),
        b"\r"
    );
    assert_eq!(
        key_bytes(&encoder, &press(Key::BACKSPACE, Mods::NONE, "", 0)),
        b"\x7f"
    );
    assert_eq!(
        key_bytes(&encoder, &press(Key::ARROW_UP, Mods::NONE, "", 0)),
        b"\x1b[A"
    );
    assert_eq!(
        key_bytes(&encoder, &press(Key::F1, Mods::NONE, "", 0)),
        b"\x1bOP"
    );
}

#[test]
fn keys_that_produce_no_bytes_encode_to_nothing() {
    let encoder = KeyEncoder::new().expect("encoder");
    assert!(key_bytes(&encoder, &press(Key::SHIFT_LEFT, Mods::SHIFT, "", 0)).is_empty());

    let mut release = press(Key::A, Mods::NONE, "a", 'a' as u32);
    release.set_action(KeyAction::Release).expect("action");
    assert!(key_bytes(&encoder, &release).is_empty());

    let mut composing = press(Key::A, Mods::NONE, "a", 'a' as u32);
    composing.set_composing(true).expect("composing");
    assert!(key_bytes(&encoder, &composing).is_empty());
}

#[test]
fn kitty_keyboard_protocol_encoding() {
    let mut encoder = KeyEncoder::new().expect("encoder");
    encoder
        .set_kitty_flags(KittyFlags::ALL)
        .expect("kitty flags");

    assert_eq!(
        key_bytes(&encoder, &press(Key::C, Mods::CTRL, "", 'c' as u32)),
        b"\x1b[99;5u"
    );
    assert_eq!(
        key_bytes(&encoder, &press(Key::A, Mods::NONE, "a", 'a' as u32)),
        b"\x1b[97;;97u"
    );

    let mut release = press(Key::A, Mods::NONE, "a", 'a' as u32);
    release.set_action(KeyAction::Release).expect("action");
    assert_eq!(key_bytes(&encoder, &release), b"\x1b[97;1:3u");
}

#[test]
fn cursor_keys_follow_decckm() {
    let mut encoder = KeyEncoder::new().expect("encoder");
    let up = press(Key::ARROW_UP, Mods::NONE, "", 0);
    assert_eq!(key_bytes(&encoder, &up), b"\x1b[A");

    encoder.set_cursor_key_application(true).expect("decckm");
    assert_eq!(key_bytes(&encoder, &up), b"\x1bOA");
}

#[test]
fn an_encoder_synced_from_a_terminal_follows_its_modes() {
    let mut t = terminal();
    let mut encoder = KeyEncoder::new().expect("encoder");
    let up = press(Key::ARROW_UP, Mods::NONE, "", 0);

    encoder.set_from_terminal(&t).expect("sync");
    assert_eq!(key_bytes(&encoder, &up), b"\x1b[A");

    t.write(b"\x1b[?1h");
    encoder.set_from_terminal(&t).expect("sync");
    assert_eq!(key_bytes(&encoder, &up), b"\x1bOA");
}

#[test]
fn alt_sends_an_escape_prefix_only_when_the_terminal_asks_for_it() {
    let mut t = terminal();
    let mut encoder = KeyEncoder::new().expect("encoder");
    let alt_a = press(Key::A, Mods::ALT, "a", 'a' as u32);

    // A terminal has mode 1036 set by default; a fresh encoder does not, which is why an
    // encoder has to be synced from the terminal before it encodes anything.
    assert!(t.mode(Mode::ALT_ESC_PREFIX).expect("mode"));
    assert_eq!(key_bytes(&encoder, &alt_a), b"a");
    encoder.set_from_terminal(&t).expect("sync");
    assert_eq!(key_bytes(&encoder, &alt_a), b"\x1ba");

    t.write(b"\x1b[?1036l");
    encoder.set_from_terminal(&t).expect("sync");
    assert_eq!(key_bytes(&encoder, &alt_a), b"a");
}

#[test]
fn a_key_the_library_does_not_know_is_rejected() {
    let mut event = KeyEvent::new().expect("event");
    assert!(matches!(
        event.set_key(Key::from_raw(9999)),
        Err(VtError::InvalidValue)
    ));
}

#[test]
fn the_event_owns_its_text() {
    let encoder = KeyEncoder::new().expect("encoder");
    let mut event = KeyEvent::new().expect("event");
    event.set_action(KeyAction::Press).expect("action");
    event.set_key(Key::A).expect("key");
    event.set_text(&String::from("a")).expect("text");
    assert_eq!(key_bytes(&encoder, &event), b"a");

    // Replacing the text releases the old buffer only after the event stopped pointing at it.
    event.set_text("").expect("clear text");
    assert!(key_bytes(&encoder, &event).is_empty());
}

#[test]
fn sgr_mouse_reports_carry_one_based_cells() {
    let mut encoder = MouseEncoder::new().expect("encoder");
    encoder
        .set_tracking(MouseTracking::Normal)
        .expect("tracking");
    encoder.set_format(MouseFormat::Sgr).expect("format");
    encoder
        .set_geometry(MouseGeometry::from_size(Size::new(80, 30, 10, 20)))
        .expect("geometry");

    // Pixel (50, 40) is column 5, row 2 zero-based.
    assert_eq!(
        mouse_bytes(
            &encoder,
            &mouse_event(MouseAction::Press, Some(MouseButton::Left), 50.0, 40.0)
        ),
        b"\x1b[<0;6;3M"
    );
    assert_eq!(
        mouse_bytes(
            &encoder,
            &mouse_event(MouseAction::Release, Some(MouseButton::Left), 50.0, 40.0)
        ),
        b"\x1b[<0;6;3m"
    );
    assert_eq!(
        mouse_bytes(
            &encoder,
            &mouse_event(MouseAction::Press, Some(MouseButton::Four), 50.0, 40.0)
        ),
        b"\x1b[<64;6;3M"
    );
    // Normal tracking does not report motion.
    assert!(
        mouse_bytes(
            &encoder,
            &mouse_event(MouseAction::Motion, None, 50.0, 40.0)
        )
        .is_empty()
    );
}

#[test]
fn a_mouse_encoder_without_tracking_reports_nothing() {
    let mut encoder = MouseEncoder::new().expect("encoder");
    encoder
        .set_geometry(MouseGeometry::from_size(Size::new(80, 30, 10, 20)))
        .expect("geometry");
    assert!(
        mouse_bytes(
            &encoder,
            &mouse_event(MouseAction::Press, Some(MouseButton::Left), 50.0, 40.0)
        )
        .is_empty()
    );
}

#[test]
fn a_mouse_encoder_synced_from_a_terminal_follows_its_modes() {
    let mut t = terminal();
    t.write(b"\x1b[?1000h\x1b[?1006h");

    let mut encoder = MouseEncoder::new().expect("encoder");
    encoder.set_from_terminal(&t).expect("sync");
    encoder
        .set_geometry(MouseGeometry::from_size(t.size()))
        .expect("geometry");

    assert_eq!(
        mouse_bytes(
            &encoder,
            &mouse_event(MouseAction::Press, Some(MouseButton::Left), 50.0, 40.0)
        ),
        b"\x1b[<0;6;3M"
    );
}

#[test]
fn focus_reports_are_csi_i_and_csi_o() {
    let mut out = Vec::new();
    focus::encode(focus::Focus::Gained, &mut out).expect("gained");
    focus::encode(focus::Focus::Lost, &mut out).expect("lost");
    assert_eq!(out, b"\x1b[I\x1b[O");
}

#[test]
fn paste_safety_is_conservative() {
    assert!(paste::is_safe("ls -la"));
    assert!(paste::is_safe(""));
    assert!(!paste::is_safe("a\nb"));
    assert!(!paste::is_safe("a\r\nb"));
    assert!(!paste::is_safe("\x1b[201~"));
}

#[test]
fn paste_encoding_neutralizes_control_bytes_and_wraps_when_asked() {
    let mut out = Vec::new();
    paste::encode("ls -la", false, &mut out).expect("encode");
    assert_eq!(out, b"ls -la");

    // An escape sequence in pasted text would otherwise run as a command.
    let mut out = Vec::new();
    paste::encode("a\x1b[31mb", false, &mut out).expect("encode");
    assert_eq!(out, b"a [31mb");

    let mut out = Vec::new();
    paste::encode("a\nb", false, &mut out).expect("encode");
    assert_eq!(out, b"a\rb");

    let mut out = Vec::new();
    paste::encode("a\nb", true, &mut out).expect("encode");
    assert_eq!(out, b"\x1b[200~a\nb\x1b[201~");
}

#[test]
fn terminal_paste_follows_bracketed_paste_mode() {
    let mut t = terminal();
    assert_eq!(t.encode_paste("a\nb").expect("paste"), b"a\rb");

    t.write(b"\x1b[?2004h");
    assert_eq!(
        t.encode_paste("a\nb").expect("paste"),
        b"\x1b[200~a\nb\x1b[201~"
    );
}
