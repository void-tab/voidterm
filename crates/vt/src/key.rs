//! Encoding key events into the bytes a program expects.
//!
//! Build a [`KeyEvent`] from what the platform reports — the physical key, the modifiers,
//! and the text the layout produced — and a [`KeyEncoder`] turns it into bytes. The encoder
//! is a snapshot: call [`KeyEncoder::set_from_terminal`] before encoding whenever the
//! terminal's modes may have changed.

// FFI seam: every `unsafe` block below carries a SAFETY comment.
#![allow(unsafe_code)]

use std::{
    ops::{BitOr, BitOrAssign},
    ptr,
};

use vtsys::{
    GhosttyKey, GhosttyKeyAction, GhosttyKeyAction_GHOSTTY_KEY_ACTION_PRESS as ACTION_PRESS,
    GhosttyKeyAction_GHOSTTY_KEY_ACTION_RELEASE as ACTION_RELEASE,
    GhosttyKeyAction_GHOSTTY_KEY_ACTION_REPEAT as ACTION_REPEAT, GhosttyKeyEncoder,
    GhosttyKeyEncoderOption,
    GhosttyKeyEncoderOption_GHOSTTY_KEY_ENCODER_OPT_ALT_ESC_PREFIX as OPT_ALT_ESC_PREFIX,
    GhosttyKeyEncoderOption_GHOSTTY_KEY_ENCODER_OPT_BACKARROW_KEY_MODE as OPT_BACKARROW_KEY_MODE,
    GhosttyKeyEncoderOption_GHOSTTY_KEY_ENCODER_OPT_CURSOR_KEY_APPLICATION as OPT_CURSOR_KEY_APPLICATION,
    GhosttyKeyEncoderOption_GHOSTTY_KEY_ENCODER_OPT_IGNORE_KEYPAD_WITH_NUMLOCK as OPT_IGNORE_KEYPAD_WITH_NUMLOCK,
    GhosttyKeyEncoderOption_GHOSTTY_KEY_ENCODER_OPT_KEYPAD_KEY_APPLICATION as OPT_KEYPAD_KEY_APPLICATION,
    GhosttyKeyEncoderOption_GHOSTTY_KEY_ENCODER_OPT_KITTY_FLAGS as OPT_KITTY_FLAGS,
    GhosttyKeyEncoderOption_GHOSTTY_KEY_ENCODER_OPT_MACOS_OPTION_AS_ALT as OPT_MACOS_OPTION_AS_ALT,
    GhosttyKeyEncoderOption_GHOSTTY_KEY_ENCODER_OPT_MODIFY_OTHER_KEYS_STATE_2 as OPT_MODIFY_OTHER_KEYS,
    GhosttyKeyEvent, GhosttyKittyKeyFlags, GhosttyMods, GhosttyOptionAsAlt,
    GhosttyOptionAsAlt_GHOSTTY_OPTION_AS_ALT_FALSE as AS_ALT_FALSE,
    GhosttyOptionAsAlt_GHOSTTY_OPTION_AS_ALT_LEFT as AS_ALT_LEFT,
    GhosttyOptionAsAlt_GHOSTTY_OPTION_AS_ALT_RIGHT as AS_ALT_RIGHT,
    GhosttyOptionAsAlt_GHOSTTY_OPTION_AS_ALT_TRUE as AS_ALT_TRUE, GhosttyResult, GhosttyString,
};

use crate::{
    error::{Result, check},
    handle::Owned,
    terminal::Terminal,
};

/// What happened to a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    Release,
    Press,
    Repeat,
}

impl KeyAction {
    fn as_raw(self) -> GhosttyKeyAction {
        match self {
            Self::Release => ACTION_RELEASE,
            Self::Press => ACTION_PRESS,
            Self::Repeat => ACTION_REPEAT,
        }
    }
}

/// A physical key, independent of the keyboard layout (W3C `code` values).
///
/// The layout-dependent text a key produces travels in [`KeyEvent::set_text`], not here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key(GhosttyKey);

impl Key {
    /// A key by its libghostty-vt number. The encoder rejects numbers it does not know.
    #[must_use]
    pub const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    /// The libghostty-vt number.
    #[must_use]
    pub const fn as_raw(self) -> u32 {
        self.0
    }

    pub const UNIDENTIFIED: Self = Self(0);
    pub const BACKQUOTE: Self = Self(1);
    pub const BACKSLASH: Self = Self(2);
    pub const BRACKET_LEFT: Self = Self(3);
    pub const BRACKET_RIGHT: Self = Self(4);
    pub const COMMA: Self = Self(5);
    pub const DIGIT_0: Self = Self(6);
    pub const DIGIT_1: Self = Self(7);
    pub const DIGIT_2: Self = Self(8);
    pub const DIGIT_3: Self = Self(9);
    pub const DIGIT_4: Self = Self(10);
    pub const DIGIT_5: Self = Self(11);
    pub const DIGIT_6: Self = Self(12);
    pub const DIGIT_7: Self = Self(13);
    pub const DIGIT_8: Self = Self(14);
    pub const DIGIT_9: Self = Self(15);
    pub const EQUAL: Self = Self(16);
    pub const INTL_BACKSLASH: Self = Self(17);
    pub const INTL_RO: Self = Self(18);
    pub const INTL_YEN: Self = Self(19);
    pub const A: Self = Self(20);
    pub const B: Self = Self(21);
    pub const C: Self = Self(22);
    pub const D: Self = Self(23);
    pub const E: Self = Self(24);
    pub const F: Self = Self(25);
    pub const G: Self = Self(26);
    pub const H: Self = Self(27);
    pub const I: Self = Self(28);
    pub const J: Self = Self(29);
    pub const K: Self = Self(30);
    pub const L: Self = Self(31);
    pub const M: Self = Self(32);
    pub const N: Self = Self(33);
    pub const O: Self = Self(34);
    pub const P: Self = Self(35);
    pub const Q: Self = Self(36);
    pub const R: Self = Self(37);
    pub const S: Self = Self(38);
    pub const T: Self = Self(39);
    pub const U: Self = Self(40);
    pub const V: Self = Self(41);
    pub const W: Self = Self(42);
    pub const X: Self = Self(43);
    pub const Y: Self = Self(44);
    pub const Z: Self = Self(45);
    pub const MINUS: Self = Self(46);
    pub const PERIOD: Self = Self(47);
    pub const QUOTE: Self = Self(48);
    pub const SEMICOLON: Self = Self(49);
    pub const SLASH: Self = Self(50);
    pub const ALT_LEFT: Self = Self(51);
    pub const ALT_RIGHT: Self = Self(52);
    pub const BACKSPACE: Self = Self(53);
    pub const CAPS_LOCK: Self = Self(54);
    pub const CONTEXT_MENU: Self = Self(55);
    pub const CONTROL_LEFT: Self = Self(56);
    pub const CONTROL_RIGHT: Self = Self(57);
    pub const ENTER: Self = Self(58);
    pub const META_LEFT: Self = Self(59);
    pub const META_RIGHT: Self = Self(60);
    pub const SHIFT_LEFT: Self = Self(61);
    pub const SHIFT_RIGHT: Self = Self(62);
    pub const SPACE: Self = Self(63);
    pub const TAB: Self = Self(64);
    pub const CONVERT: Self = Self(65);
    pub const KANA_MODE: Self = Self(66);
    pub const NON_CONVERT: Self = Self(67);
    pub const DELETE: Self = Self(68);
    pub const END: Self = Self(69);
    pub const HELP: Self = Self(70);
    pub const HOME: Self = Self(71);
    pub const INSERT: Self = Self(72);
    pub const PAGE_DOWN: Self = Self(73);
    pub const PAGE_UP: Self = Self(74);
    pub const ARROW_DOWN: Self = Self(75);
    pub const ARROW_LEFT: Self = Self(76);
    pub const ARROW_RIGHT: Self = Self(77);
    pub const ARROW_UP: Self = Self(78);
    pub const NUM_LOCK: Self = Self(79);
    pub const NUMPAD_0: Self = Self(80);
    pub const NUMPAD_1: Self = Self(81);
    pub const NUMPAD_2: Self = Self(82);
    pub const NUMPAD_3: Self = Self(83);
    pub const NUMPAD_4: Self = Self(84);
    pub const NUMPAD_5: Self = Self(85);
    pub const NUMPAD_6: Self = Self(86);
    pub const NUMPAD_7: Self = Self(87);
    pub const NUMPAD_8: Self = Self(88);
    pub const NUMPAD_9: Self = Self(89);
    pub const NUMPAD_ADD: Self = Self(90);
    pub const NUMPAD_BACKSPACE: Self = Self(91);
    pub const NUMPAD_CLEAR: Self = Self(92);
    pub const NUMPAD_CLEAR_ENTRY: Self = Self(93);
    pub const NUMPAD_COMMA: Self = Self(94);
    pub const NUMPAD_DECIMAL: Self = Self(95);
    pub const NUMPAD_DIVIDE: Self = Self(96);
    pub const NUMPAD_ENTER: Self = Self(97);
    pub const NUMPAD_EQUAL: Self = Self(98);
    pub const NUMPAD_MEMORY_ADD: Self = Self(99);
    pub const NUMPAD_MEMORY_CLEAR: Self = Self(100);
    pub const NUMPAD_MEMORY_RECALL: Self = Self(101);
    pub const NUMPAD_MEMORY_STORE: Self = Self(102);
    pub const NUMPAD_MEMORY_SUBTRACT: Self = Self(103);
    pub const NUMPAD_MULTIPLY: Self = Self(104);
    pub const NUMPAD_PAREN_LEFT: Self = Self(105);
    pub const NUMPAD_PAREN_RIGHT: Self = Self(106);
    pub const NUMPAD_SUBTRACT: Self = Self(107);
    pub const NUMPAD_SEPARATOR: Self = Self(108);
    pub const NUMPAD_UP: Self = Self(109);
    pub const NUMPAD_DOWN: Self = Self(110);
    pub const NUMPAD_RIGHT: Self = Self(111);
    pub const NUMPAD_LEFT: Self = Self(112);
    pub const NUMPAD_BEGIN: Self = Self(113);
    pub const NUMPAD_HOME: Self = Self(114);
    pub const NUMPAD_END: Self = Self(115);
    pub const NUMPAD_INSERT: Self = Self(116);
    pub const NUMPAD_DELETE: Self = Self(117);
    pub const NUMPAD_PAGE_UP: Self = Self(118);
    pub const NUMPAD_PAGE_DOWN: Self = Self(119);
    pub const ESCAPE: Self = Self(120);
    pub const F1: Self = Self(121);
    pub const F2: Self = Self(122);
    pub const F3: Self = Self(123);
    pub const F4: Self = Self(124);
    pub const F5: Self = Self(125);
    pub const F6: Self = Self(126);
    pub const F7: Self = Self(127);
    pub const F8: Self = Self(128);
    pub const F9: Self = Self(129);
    pub const F10: Self = Self(130);
    pub const F11: Self = Self(131);
    pub const F12: Self = Self(132);
    pub const F13: Self = Self(133);
    pub const F14: Self = Self(134);
    pub const F15: Self = Self(135);
    pub const F16: Self = Self(136);
    pub const F17: Self = Self(137);
    pub const F18: Self = Self(138);
    pub const F19: Self = Self(139);
    pub const F20: Self = Self(140);
    pub const F21: Self = Self(141);
    pub const F22: Self = Self(142);
    pub const F23: Self = Self(143);
    pub const F24: Self = Self(144);
    pub const F25: Self = Self(145);
    pub const FN: Self = Self(146);
    pub const FN_LOCK: Self = Self(147);
    pub const PRINT_SCREEN: Self = Self(148);
    pub const SCROLL_LOCK: Self = Self(149);
    pub const PAUSE: Self = Self(150);
    pub const BROWSER_BACK: Self = Self(151);
    pub const BROWSER_FAVORITES: Self = Self(152);
    pub const BROWSER_FORWARD: Self = Self(153);
    pub const BROWSER_HOME: Self = Self(154);
    pub const BROWSER_REFRESH: Self = Self(155);
    pub const BROWSER_SEARCH: Self = Self(156);
    pub const BROWSER_STOP: Self = Self(157);
    pub const EJECT: Self = Self(158);
    pub const LAUNCH_APP_1: Self = Self(159);
    pub const LAUNCH_APP_2: Self = Self(160);
    pub const LAUNCH_MAIL: Self = Self(161);
    pub const MEDIA_PLAY_PAUSE: Self = Self(162);
    pub const MEDIA_SELECT: Self = Self(163);
    pub const MEDIA_STOP: Self = Self(164);
    pub const MEDIA_TRACK_NEXT: Self = Self(165);
    pub const MEDIA_TRACK_PREVIOUS: Self = Self(166);
    pub const POWER: Self = Self(167);
    pub const SLEEP: Self = Self(168);
    pub const AUDIO_VOLUME_DOWN: Self = Self(169);
    pub const AUDIO_VOLUME_MUTE: Self = Self(170);
    pub const AUDIO_VOLUME_UP: Self = Self(171);
    pub const WAKE_UP: Self = Self(172);
    pub const COPY: Self = Self(173);
    pub const CUT: Self = Self(174);
    pub const PASTE: Self = Self(175);
    pub const MAX_VALUE: Self = Self(2147483647);
}

/// The modifier keys held during an event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods(GhosttyMods);

impl Mods {
    pub const NONE: Self = Self(0);
    pub const SHIFT: Self = Self(1 << 0);
    pub const CTRL: Self = Self(1 << 1);
    pub const ALT: Self = Self(1 << 2);
    pub const SUPER: Self = Self(1 << 3);
    pub const CAPS_LOCK: Self = Self(1 << 4);
    pub const NUM_LOCK: Self = Self(1 << 5);
    /// The right-hand modifier; only meaningful together with its base bit.
    pub const SHIFT_SIDE: Self = Self(1 << 6);
    pub const CTRL_SIDE: Self = Self(1 << 7);
    pub const ALT_SIDE: Self = Self(1 << 8);
    pub const SUPER_SIDE: Self = Self(1 << 9);

    #[must_use]
    pub const fn empty() -> Self {
        Self::NONE
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether every modifier in `other` is held.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn as_raw(self) -> u16 {
        self.0
    }
}

impl BitOr for Mods {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        self.union(rhs)
    }
}

impl BitOrAssign for Mods {
    fn bitor_assign(&mut self, rhs: Self) {
        *self = self.union(rhs);
    }
}

/// The Kitty keyboard protocol features a program enabled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KittyFlags(GhosttyKittyKeyFlags);

impl KittyFlags {
    pub const DISABLED: Self = Self(0);
    pub const DISAMBIGUATE: Self = Self(1 << 0);
    pub const REPORT_EVENTS: Self = Self(1 << 1);
    pub const REPORT_ALTERNATES: Self = Self(1 << 2);
    pub const REPORT_ALL: Self = Self(1 << 3);
    pub const REPORT_ASSOCIATED: Self = Self(1 << 4);
    pub const ALL: Self = Self(0b1_1111);

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn as_raw(self) -> u8 {
        self.0
    }
}

impl BitOr for KittyFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        self.union(rhs)
    }
}

/// What the Option key does on macOS. libghostty-vt cannot read this from a terminal, so
/// [`KeyEncoder::set_from_terminal`] resets it and the embedder sets it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionAsAlt {
    False,
    True,
    Left,
    Right,
}

impl OptionAsAlt {
    fn as_raw(self) -> GhosttyOptionAsAlt {
        match self {
            Self::False => AS_ALT_FALSE,
            Self::True => AS_ALT_TRUE,
            Self::Left => AS_ALT_LEFT,
            Self::Right => AS_ALT_RIGHT,
        }
    }
}

/// One key event, ready to encode.
///
/// The event owns a copy of the text the layout produced: libghostty-vt borrows that text
/// instead of copying it, so the facade keeps it alive for as long as the event holds it.
pub struct KeyEvent {
    handle: Owned<GhosttyKeyEvent>,
    text: Option<Box<[u8]>>,
}

impl KeyEvent {
    /// A press of an unidentified key with no modifiers and no text.
    pub fn new() -> Result<Self> {
        let mut raw: GhosttyKeyEvent = ptr::null_mut();
        // SAFETY: `raw` is a valid out-pointer for the handle the constructor writes.
        check(unsafe { vtsys::ghostty_key_event_new(ptr::null(), &mut raw) })?;
        // SAFETY: the constructor succeeded, so `raw` is a live event nothing else owns.
        Ok(Self {
            handle: unsafe { Owned::new(raw, vtsys::ghostty_key_event_free) },
            text: None,
        })
    }

    pub fn set_action(&mut self, action: KeyAction) -> Result<()> {
        // SAFETY: the handle is live; `action` is one of the library's action values.
        check(unsafe { vtsys::ghostty_key_event_set_action(self.handle.raw(), action.as_raw()) })
    }

    pub fn set_key(&mut self, key: Key) -> Result<()> {
        // SAFETY: the handle is live; the library validates the key number.
        check(unsafe { vtsys::ghostty_key_event_set_key(self.handle.raw(), key.as_raw()) })
    }

    pub fn set_mods(&mut self, mods: Mods) -> Result<()> {
        // SAFETY: the handle is live.
        check(unsafe { vtsys::ghostty_key_event_set_mods(self.handle.raw(), mods.as_raw()) })
    }

    /// The modifiers the platform already consumed while producing the text.
    ///
    /// Meaningless without text, and the encoder ignores it then.
    pub fn set_consumed_mods(&mut self, mods: Mods) -> Result<()> {
        // SAFETY: the handle is live.
        check(unsafe {
            vtsys::ghostty_key_event_set_consumed_mods(self.handle.raw(), mods.as_raw())
        })
    }

    /// Whether an IME or dead-key composition is in progress; the encoder emits nothing for
    /// such an event.
    pub fn set_composing(&mut self, composing: bool) -> Result<()> {
        // SAFETY: the handle is live.
        check(unsafe { vtsys::ghostty_key_event_set_composing(self.handle.raw(), composing) })
    }

    /// The codepoint the key produces without Shift, or 0 when it produces none.
    pub fn set_unshifted_codepoint(&mut self, codepoint: u32) -> Result<()> {
        // SAFETY: the handle is live.
        check(unsafe {
            vtsys::ghostty_key_event_set_unshifted_codepoint(self.handle.raw(), codepoint)
        })
    }

    /// The text the key produces, before any Ctrl or Alt transformation.
    ///
    /// Pass an empty string for keys that produce no text — C0 control characters and
    /// platform function keys — and the encoder falls back to the logical key. The event
    /// copies the text, so `text` does not have to outlive the call.
    pub fn set_text(&mut self, text: &str) -> Result<()> {
        let (string, owned) = if text.is_empty() {
            (
                GhosttyString {
                    ptr: ptr::null(),
                    len: 0,
                },
                None,
            )
        } else {
            let owned: Box<[u8]> = Box::from(text.as_bytes());
            (
                GhosttyString {
                    ptr: owned.as_ptr(),
                    len: owned.len(),
                },
                Some(owned),
            )
        };

        // SAFETY: the handle is live, and `string` points at `owned`, which stays alive in
        // `self.text` for as long as the event refers to it. The library does not copy the
        // text, so the old buffer is only released after the event stopped pointing at it.
        check(unsafe { vtsys::ghostty_key_event_set_utf8(self.handle.raw(), string) })?;
        self.text = owned;
        Ok(())
    }

    pub(crate) fn raw(&self) -> GhosttyKeyEvent {
        self.handle.raw()
    }
}

/// Turns key events into bytes.
///
/// An encoder is a snapshot of the terminal's input state, not a live view: call
/// [`set_from_terminal`](Self::set_from_terminal) after writes that may have changed modes.
pub struct KeyEncoder {
    handle: Owned<GhosttyKeyEncoder>,
}

impl KeyEncoder {
    pub fn new() -> Result<Self> {
        let mut raw: GhosttyKeyEncoder = ptr::null_mut();
        // SAFETY: `raw` is a valid out-pointer for the handle the constructor writes.
        check(unsafe { vtsys::ghostty_key_encoder_new(ptr::null(), &mut raw) })?;
        // SAFETY: the constructor succeeded, so `raw` is a live encoder nothing else owns.
        Ok(Self {
            handle: unsafe { Owned::new(raw, vtsys::ghostty_key_encoder_free) },
        })
    }

    /// Replace every option with what the terminal currently asks for: DECCKM, keypad
    /// application, backarrow mode, NumLock handling, Alt-as-ESC-prefix, modifyOtherKeys,
    /// and the Kitty keyboard flags.
    ///
    /// This also resets the macOS Option-as-Alt option, which no terminal state can supply;
    /// set it again afterwards if the embedder wants it.
    pub fn set_from_terminal(&mut self, terminal: &Terminal) -> Result<()> {
        // SAFETY: both handles are live; the encoder copies what it reads.
        check(unsafe {
            vtsys::ghostty_key_encoder_set_from_terminal(self.handle.raw(), terminal.raw())
        })
    }

    /// Cursor keys send application sequences (DECCKM).
    pub fn set_cursor_key_application(&mut self, on: bool) -> Result<()> {
        self.set(OPT_CURSOR_KEY_APPLICATION, &on)
    }

    /// The keypad sends application sequences.
    pub fn set_keypad_key_application(&mut self, on: bool) -> Result<()> {
        self.set(OPT_KEYPAD_KEY_APPLICATION, &on)
    }

    /// The keypad ignores NumLock.
    pub fn set_ignore_keypad_with_numlock(&mut self, on: bool) -> Result<()> {
        self.set(OPT_IGNORE_KEYPAD_WITH_NUMLOCK, &on)
    }

    /// Alt sends an ESC prefix.
    pub fn set_alt_esc_prefix(&mut self, on: bool) -> Result<()> {
        self.set(OPT_ALT_ESC_PREFIX, &on)
    }

    /// xterm modifyOtherKeys level 2.
    pub fn set_modify_other_keys(&mut self, on: bool) -> Result<()> {
        self.set(OPT_MODIFY_OTHER_KEYS, &on)
    }

    /// Backspace sends `0x08` instead of `0x7f` (DECBKM).
    pub fn set_backarrow_key_mode(&mut self, on: bool) -> Result<()> {
        self.set(OPT_BACKARROW_KEY_MODE, &on)
    }

    /// The Kitty keyboard protocol features to encode for.
    pub fn set_kitty_flags(&mut self, flags: KittyFlags) -> Result<()> {
        self.set(OPT_KITTY_FLAGS, &flags.as_raw())
    }

    /// What the macOS Option key does.
    pub fn set_macos_option_as_alt(&mut self, mode: OptionAsAlt) -> Result<()> {
        self.set(OPT_MACOS_OPTION_AS_ALT, &mode.as_raw())
    }

    /// Append the bytes for `event` to `out`.
    ///
    /// Appends nothing when the encoder produces no output, which is the normal result for
    /// modifier-only keys, key releases in legacy encodings, and IME compositions.
    pub fn encode(&self, event: &KeyEvent, out: &mut Vec<u8>) -> Result<()> {
        let mut buf = [0_u8; 128];
        let (result, written) = self.encode_into(event, &mut buf);
        if result != vtsys::GhosttyResult_GHOSTTY_OUT_OF_SPACE {
            check(result)?;
            out.extend_from_slice(&buf[..written]);
            return Ok(());
        }

        // The buffer was too small and holds a partial sequence: discard it and encode
        // again into a buffer of the size the library asked for.
        let mut larger = vec![0_u8; written];
        let (result, written) = self.encode_into(event, &mut larger);
        check(result)?;
        out.extend_from_slice(&larger[..written]);
        Ok(())
    }

    fn encode_into(&self, event: &KeyEvent, buf: &mut [u8]) -> (GhosttyResult, usize) {
        let mut written = 0_usize;
        // SAFETY: both handles are live, `buf` is a valid writable slice for this call, and
        // `written` receives the byte count or the required size.
        let result = unsafe {
            vtsys::ghostty_key_encoder_encode(
                self.handle.raw(),
                event.raw(),
                buf.as_mut_ptr(),
                buf.len(),
                &mut written,
            )
        };
        (result, written)
    }

    fn set<T>(&mut self, option: GhosttyKeyEncoderOption, value: &T) -> Result<()> {
        // SAFETY: the handle is live, and `value` points at the type `option` documents;
        // the encoder copies it.
        check(unsafe {
            vtsys::ghostty_key_encoder_set(self.handle.raw(), option, ptr::from_ref(value).cast())
        })
    }
}
