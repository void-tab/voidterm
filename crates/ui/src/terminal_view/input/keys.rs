//! Key events: the GPUI keystroke encoded for the program, and the pane's own chords
//! (keyboard selection, copy and paste, search, zoom, quit).

use super::super::*;
use gpui_kit::Keystroke;
use vt::SelectionAdjust;
use vt::key::{Key, KeyAction, KeyEvent, Mods};

/// The selection adjustment a Shift+arrow key asks for.
pub(in crate::terminal_view) fn selection_adjustment(key: &str) -> Option<SelectionAdjust> {
    Some(match key {
        "left" => SelectionAdjust::Left,
        "right" => SelectionAdjust::Right,
        "up" => SelectionAdjust::Up,
        "down" => SelectionAdjust::Down,
        _ => return None,
    })
}

/// Map a GPUI keystroke to the event libghostty-vt encodes.
pub(in crate::terminal_view) fn key_event(
    keystroke: &Keystroke,
    action: KeyAction,
) -> Result<KeyEvent, vt::VtError> {
    let mut event = KeyEvent::new()?;
    event.set_action(action)?;
    event.set_key(key_for(&keystroke.key).unwrap_or(Key::UNIDENTIFIED))?;

    let mut mods = Mods::NONE;
    if keystroke.modifiers.shift {
        mods |= Mods::SHIFT;
    }
    if keystroke.modifiers.control {
        mods |= Mods::CTRL;
    }
    if keystroke.modifiers.alt {
        mods |= Mods::ALT;
    }
    if keystroke.modifiers.platform {
        mods |= Mods::SUPER;
    }
    event.set_mods(mods)?;

    // Only printable text is passed through: the encoder treats the text as the character
    // before any Ctrl/Alt transformation, and control characters must stay empty. A
    // release carries no text: the program already received it with the press.
    let key_char = keystroke
        .key_char
        .as_deref()
        .filter(|text| !text.is_empty() && !text.chars().any(char::is_control));
    let text = if matches!(action, KeyAction::Release) {
        ""
    } else {
        key_char.unwrap_or_default()
    };
    event.set_text(text)?;

    // A layout produced text that differs from the physical key: the modifier that did
    // the work (Shift for capitals/symbols, Ctrl+Alt for an AltGr level) is already part
    // of the character and must not be reported to the program a second time. GPUI
    // exposes no separate consumed set, so derive it from the difference.
    let layout_consumed = key_char.is_some_and(|text| text != keystroke.key.as_str());
    let mut consumed = Mods::NONE;
    if layout_consumed {
        if keystroke.modifiers.shift {
            consumed |= Mods::SHIFT;
        }
        if keystroke.modifiers.control && keystroke.modifiers.alt {
            consumed |= Mods::CTRL | Mods::ALT;
        }
    }
    event.set_consumed_mods(consumed)?;
    if let Some(codepoint) = single_char(&keystroke.key) {
        event.set_unshifted_codepoint(codepoint as u32)?;
    }
    Ok(event)
}

fn single_char(key: &str) -> Option<char> {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

/// The physical key for a GPUI key name; names come from the platform keymap.
fn key_for(key: &str) -> Option<Key> {
    Some(match key {
        "a" => Key::A,
        "b" => Key::B,
        "c" => Key::C,
        "d" => Key::D,
        "e" => Key::E,
        "f" => Key::F,
        "g" => Key::G,
        "h" => Key::H,
        "i" => Key::I,
        "j" => Key::J,
        "k" => Key::K,
        "l" => Key::L,
        "m" => Key::M,
        "n" => Key::N,
        "o" => Key::O,
        "p" => Key::P,
        "q" => Key::Q,
        "r" => Key::R,
        "s" => Key::S,
        "t" => Key::T,
        "u" => Key::U,
        "v" => Key::V,
        "w" => Key::W,
        "x" => Key::X,
        "y" => Key::Y,
        "z" => Key::Z,
        "0" => Key::DIGIT_0,
        "1" => Key::DIGIT_1,
        "2" => Key::DIGIT_2,
        "3" => Key::DIGIT_3,
        "4" => Key::DIGIT_4,
        "5" => Key::DIGIT_5,
        "6" => Key::DIGIT_6,
        "7" => Key::DIGIT_7,
        "8" => Key::DIGIT_8,
        "9" => Key::DIGIT_9,
        "-" => Key::MINUS,
        "=" => Key::EQUAL,
        "[" => Key::BRACKET_LEFT,
        "]" => Key::BRACKET_RIGHT,
        "\\" => Key::BACKSLASH,
        ";" => Key::SEMICOLON,
        "'" => Key::QUOTE,
        "," => Key::COMMA,
        "." => Key::PERIOD,
        "/" => Key::SLASH,
        "`" => Key::BACKQUOTE,
        // Shifted US-layout symbols name the physical key they sit on.
        "!" => Key::DIGIT_1,
        "@" => Key::DIGIT_2,
        "#" => Key::DIGIT_3,
        "$" => Key::DIGIT_4,
        "%" => Key::DIGIT_5,
        "^" => Key::DIGIT_6,
        "&" => Key::DIGIT_7,
        "*" => Key::DIGIT_8,
        "(" => Key::DIGIT_9,
        ")" => Key::DIGIT_0,
        "_" => Key::MINUS,
        "+" => Key::EQUAL,
        "{" => Key::BRACKET_LEFT,
        "}" => Key::BRACKET_RIGHT,
        "|" => Key::BACKSLASH,
        ":" => Key::SEMICOLON,
        "\"" => Key::QUOTE,
        "<" => Key::COMMA,
        ">" => Key::PERIOD,
        "?" => Key::SLASH,
        "~" => Key::BACKQUOTE,
        "enter" => Key::ENTER,
        "tab" => Key::TAB,
        "space" => Key::SPACE,
        "backspace" => Key::BACKSPACE,
        "delete" => Key::DELETE,
        "escape" => Key::ESCAPE,
        "up" => Key::ARROW_UP,
        "down" => Key::ARROW_DOWN,
        "left" => Key::ARROW_LEFT,
        "right" => Key::ARROW_RIGHT,
        "home" => Key::HOME,
        "end" => Key::END,
        "pageup" => Key::PAGE_UP,
        "pagedown" => Key::PAGE_DOWN,
        "insert" => Key::INSERT,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        "f13" => Key::F13,
        "f14" => Key::F14,
        "f15" => Key::F15,
        "f16" => Key::F16,
        "f17" => Key::F17,
        "f18" => Key::F18,
        "f19" => Key::F19,
        "f20" => Key::F20,
        "f21" => Key::F21,
        "f22" => Key::F22,
        "f23" => Key::F23,
        "f24" => Key::F24,
        // GPUI strips the `kp_` prefix from XKB keypad keysyms, leaving operators under
        // their own names. Keypad digits collide with the digit row and stay unidentified
        // here; the text and codepoint still reach the encoder.
        "add" => Key::NUMPAD_ADD,
        "subtract" => Key::NUMPAD_SUBTRACT,
        "multiply" => Key::NUMPAD_MULTIPLY,
        "divide" => Key::NUMPAD_DIVIDE,
        "decimal" => Key::NUMPAD_DECIMAL,
        "separator" => Key::NUMPAD_SEPARATOR,
        "help" => Key::HELP,
        "print" | "printscreen" => Key::PRINT_SCREEN,
        "scroll_lock" | "scrolllock" => Key::SCROLL_LOCK,
        "pause" => Key::PAUSE,
        "menu" | "context_menu" | "contextmenu" => Key::CONTEXT_MENU,
        "intl_backslash" => Key::INTL_BACKSLASH,
        "intl_ro" => Key::INTL_RO,
        "intl_yen" => Key::INTL_YEN,
        _ => return None,
    })
}

impl TerminalView {
    pub(in crate::terminal_view) fn write_key(&mut self, event: &KeyEvent, cx: &mut Context<Self>) {
        self.write_session_key(event, cx);
        // A pane in a shared selection fans the key out to every other selected pane.
        if !self.broadcast.is_sharing() {
            return;
        }
        let me = cx.entity();
        if !self.broadcast.contains(&me) {
            return;
        }
        for target in self.broadcast.targets(Some(&me)) {
            target.update(cx, |target, cx| target.write_session_key(event, cx));
        }
    }

    /// Write one encoded key event to this pane's session and catch up.
    pub(in crate::terminal_view) fn write_session_key(
        &mut self,
        event: &KeyEvent,
        cx: &mut Context<Self>,
    ) {
        // Typing while scrolled back snaps to the live screen, like every terminal.
        self.surface.scroll.snap_to_bottom();
        self.refresh(cx);
        self.surface.blink_on = true;
        self.surface.next_blink = Instant::now() + BLINK;
        if let Err(error) = self.session.key(event) {
            tracing::error!(%error, "terminal: key write failed");
        }
        self.tick(cx);
    }

    pub(in crate::terminal_view) fn on_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // An open find bar holds the keyboard: its field has the focus, and a key that
        // reaches the grid around it must not be typed into the program.
        if self.search.is_some() {
            return;
        }
        let keystroke = &event.keystroke;
        // Keys that belong to an active composition go to the input method, not the shell.
        if self.ime_marked.is_some() && keystroke.is_ime_in_progress() {
            cx.stop_propagation();
            return;
        }
        let modifiers = keystroke.modifiers;

        // Shift+PageUp/PageDown/Home/End walk the scrollback without involving the program,
        // even one that owns the mouse or the alternate screen.
        if modifiers.shift && !modifiers.control && !modifiers.alt && !modifiers.platform {
            let scrolled = match keystroke.key.as_str() {
                "pageup" => {
                    let rows = f32::from(self.session.size().rows);
                    self.surface.scroll.wheel(rows, true);
                    true
                }
                "pagedown" => {
                    let rows = f32::from(self.session.size().rows);
                    self.surface.scroll.wheel(-rows, true);
                    true
                }
                "home" => {
                    self.surface.scroll.position = 0.0;
                    self.surface.scroll.target = 0.0;
                    true
                }
                "end" => {
                    let max = self.surface.scroll.max;
                    self.surface.scroll.position = max;
                    self.surface.scroll.target = max;
                    true
                }
                _ => false,
            };
            if scrolled {
                self.surface.wake_tick();
                self.refresh(cx);
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }

        // Shift+arrow extends a keyboard selection instead of reaching the child.
        if modifiers.shift
            && !modifiers.control
            && !modifiers.alt
            && !modifiers.platform
            && let Some(adjustment) = selection_adjustment(&keystroke.key)
        {
            self.select_by_keyboard(adjustment, cx);
            cx.stop_propagation();
            return;
        }

        // App shortcuts take precedence over the program.
        // The window's chords are listed in one table: a chord the window owns is never
        // typed into the child, and the event bubbles to the workspace handler.
        match crate::shortcuts::reserved_chord(keystroke) {
            Some(crate::shortcuts::Chord::Terminal(crate::shortcuts::TerminalChord::SmartCopy)) => {
                if self.has_selection() {
                    self.copy_selection(cx);
                    cx.stop_propagation();
                    return;
                }
                // Nothing is selected: Ctrl+C reaches the program as an interrupt.
            }
            Some(crate::shortcuts::Chord::Terminal(crate::shortcuts::TerminalChord::Copy)) => {
                self.copy_selection(cx);
                cx.stop_propagation();
                return;
            }
            Some(crate::shortcuts::Chord::Terminal(crate::shortcuts::TerminalChord::Paste))
            | Some(crate::shortcuts::Chord::Terminal(
                crate::shortcuts::TerminalChord::SmartPaste,
            )) => {
                self.paste(window, cx);
                cx.stop_propagation();
                return;
            }
            Some(crate::shortcuts::Chord::Terminal(crate::shortcuts::TerminalChord::Quit)) => {
                cx.quit();
                return;
            }
            Some(crate::shortcuts::Chord::Terminal(crate::shortcuts::TerminalChord::Search)) => {
                self.open_search(window, cx);
                cx.stop_propagation();
                return;
            }
            Some(crate::shortcuts::Chord::Terminal(
                crate::shortcuts::TerminalChord::PreviousPrompt,
            )) => {
                self.jump_prompt(-1, cx);
                cx.stop_propagation();
                return;
            }
            Some(crate::shortcuts::Chord::Terminal(
                crate::shortcuts::TerminalChord::NextPrompt,
            )) => {
                self.jump_prompt(1, cx);
                cx.stop_propagation();
                return;
            }
            Some(crate::shortcuts::Chord::Terminal(crate::shortcuts::TerminalChord::ZoomIn)) => {
                zoom::step(1.0, cx);
                cx.stop_propagation();
                return;
            }
            Some(crate::shortcuts::Chord::Terminal(crate::shortcuts::TerminalChord::ZoomOut)) => {
                zoom::step(-1.0, cx);
                cx.stop_propagation();
                return;
            }
            Some(crate::shortcuts::Chord::Terminal(crate::shortcuts::TerminalChord::ZoomReset)) => {
                zoom::reset(cx);
                cx.stop_propagation();
                return;
            }
            Some(crate::shortcuts::Chord::Window) => return,
            None => {}
        }

        // A program using the Kitty clipboard protocol reads the clipboard
        // after a forwarding paste chord (Cmd+V or Ctrl+Alt+V) reaches it;
        // stage the latest representations before forwarding the key, so its
        // follow-up OSC 5522 read is answered.
        if (modifiers.control || modifiers.platform) && keystroke.key.eq_ignore_ascii_case("v") {
            self.stage_clipboard(cx);
        }

        let action = if event.is_held {
            KeyAction::Repeat
        } else {
            KeyAction::Press
        };
        match key_event(keystroke, action) {
            Ok(event) => self.write_key(&event, cx),
            Err(error) => tracing::debug!(%error, "terminal: key not encoded"),
        }
        // The key is the terminal's: it must not also fall through to the platform text
        // input handler (which would commit the character a second time).
        cx.stop_propagation();
    }

    /// Jump the viewport to a previous (`-1`) or next (`1`) OSC 133 prompt mark.
    fn jump_prompt(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Err(error) = self.session.scroll(vt::ScrollViewport::DeltaPrompt(delta)) {
            tracing::debug!(%error, "terminal: prompt jump");
            return;
        }
        self.surface.wake_tick();
        self.refresh(cx);
        cx.notify();
    }

    /// Forward a key release when the program asked for key events (Kitty keyboard
    /// protocol `REPORT_EVENTS`). Legacy encodings never receive releases, so the
    /// common case costs nothing beyond checking the terminal's flags.
    pub(in crate::terminal_view) fn on_key_up(
        &mut self,
        event: &KeyUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search.is_some()
            || (self.ime_marked.is_some() && event.keystroke.is_ime_in_progress())
        {
            return;
        }
        let reports = self
            .session
            .terminal()
            .kitty_keyboard_flags()
            .is_ok_and(|flags| flags & vt::key::KittyFlags::REPORT_EVENTS.as_raw() != 0);
        if !reports {
            return;
        }
        match key_event(&event.keystroke, KeyAction::Release) {
            Ok(event) => self.write_key(&event, cx),
            Err(error) => tracing::debug!(%error, "terminal: key release not encoded"),
        }
        cx.stop_propagation();
    }
}
