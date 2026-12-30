//! Terminal modes.
//!
//! libghostty-vt packs a mode number and an ANSI/DEC-private flag into a `u16` and
//! declares its named modes as C macros, so the names live here.

/// A terminal mode: a 15-bit number plus whether it is an ANSI mode or a DEC private mode.
///
/// The number alone is ambiguous — ANSI mode 4 is insert mode, DEC private mode 4 is slow
/// scroll — which is why the flag is part of the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Mode(u16);

impl Mode {
    /// Pack a mode number (0–32767) with its ANSI flag.
    #[must_use]
    pub const fn new(value: u16, ansi: bool) -> Self {
        Self((value & 0x7FFF) | ((ansi as u16) << 15))
    }

    /// The mode number without the ANSI flag.
    #[must_use]
    pub const fn value(self) -> u16 {
        self.0 & 0x7FFF
    }

    /// `true` for an ANSI mode, `false` for a DEC private mode.
    #[must_use]
    pub const fn is_ansi(self) -> bool {
        self.0 >> 15 != 0
    }

    /// The packed form libghostty-vt expects.
    #[must_use]
    pub const fn as_raw(self) -> u16 {
        self.0
    }

    // ANSI modes.

    /// Keyboard action (disable keyboard).
    pub const DISABLE_KEYBOARD: Self = Self::new(2, true);
    /// Insert mode (IRM).
    pub const INSERT: Self = Self::new(4, true);
    /// Send/receive mode (SRM).
    pub const SEND_RECEIVE_MODE: Self = Self::new(12, true);
    /// Linefeed/new line mode (LNM).
    pub const LINEFEED: Self = Self::new(20, true);

    // DEC private modes.

    /// Cursor keys: application vs normal (DECCKM). Decides what arrow keys encode to.
    pub const CURSOR_KEYS: Self = Self::new(1, false);
    /// 132/80 column mode (DECCOLM).
    pub const COLUMN_132: Self = Self::new(3, false);
    /// Slow scroll (DECSCLM).
    pub const SLOW_SCROLL: Self = Self::new(4, false);
    /// Reverse video (DECSCNM).
    pub const REVERSE_COLORS: Self = Self::new(5, false);
    /// Origin mode (DECOM).
    pub const ORIGIN: Self = Self::new(6, false);
    /// Auto-wrap (DECAWM). The primary screen reflows on resize only while this is set.
    pub const WRAPAROUND: Self = Self::new(7, false);
    /// Auto-repeat keys (DECARM).
    pub const AUTOREPEAT: Self = Self::new(8, false);
    /// X10 mouse reporting.
    pub const MOUSE_EVENT_X10: Self = Self::new(9, false);
    /// Cursor blink (DECBLKM).
    pub const CURSOR_BLINKING: Self = Self::new(12, false);
    /// Cursor visible (DECTCEM).
    pub const CURSOR_VISIBLE: Self = Self::new(25, false);
    /// Allow 132 column mode (DECSET 40).
    pub const ENABLE_MODE_3: Self = Self::new(40, false);
    /// Reverse wrap.
    pub const REVERSE_WRAP: Self = Self::new(45, false);
    /// Alternate screen (legacy).
    pub const ALT_SCREEN_LEGACY: Self = Self::new(47, false);
    /// Application keypad (DECNKM).
    pub const KEYPAD_KEYS: Self = Self::new(66, false);
    /// Backarrow key mode (DECBKM).
    pub const BACKARROW_KEY_MODE: Self = Self::new(67, false);
    /// Left/right margin mode (DECLRMM).
    pub const ENABLE_LEFT_AND_RIGHT_MARGIN: Self = Self::new(69, false);
    /// Normal mouse tracking.
    pub const MOUSE_EVENT_NORMAL: Self = Self::new(1000, false);
    /// Button-event mouse tracking.
    pub const MOUSE_EVENT_BUTTON: Self = Self::new(1002, false);
    /// Any-event mouse tracking.
    pub const MOUSE_EVENT_ANY: Self = Self::new(1003, false);
    /// Focus in/out events.
    pub const FOCUS_EVENT: Self = Self::new(1004, false);
    /// UTF-8 mouse format.
    pub const MOUSE_FORMAT_UTF8: Self = Self::new(1005, false);
    /// SGR mouse format.
    pub const MOUSE_FORMAT_SGR: Self = Self::new(1006, false);
    /// Alternate scroll mode.
    pub const MOUSE_ALTERNATE_SCROLL: Self = Self::new(1007, false);
    /// URxvt mouse format.
    pub const MOUSE_FORMAT_URXVT: Self = Self::new(1015, false);
    /// SGR-Pixels mouse format.
    pub const MOUSE_FORMAT_SGR_PIXELS: Self = Self::new(1016, false);
    /// Ignore keypad with NumLock.
    pub const IGNORE_KEYPAD_WITH_NUMLOCK: Self = Self::new(1035, false);
    /// Alt key sends ESC prefix.
    pub const ALT_ESC_PREFIX: Self = Self::new(1036, false);
    /// Alt sends escape.
    pub const ALT_SENDS_ESCAPE: Self = Self::new(1039, false);
    /// Extended reverse wrap.
    pub const REVERSE_WRAP_EXTENDED: Self = Self::new(1045, false);
    /// Alternate screen.
    pub const ALT_SCREEN: Self = Self::new(1047, false);
    /// Save cursor (DECSC).
    pub const SAVE_CURSOR: Self = Self::new(1048, false);
    /// Alternate screen + save cursor + clear on enter.
    pub const ALT_SCREEN_SAVE_CURSOR_CLEAR_ENTER: Self = Self::new(1049, false);
    /// Bracketed paste.
    pub const BRACKETED_PASTE: Self = Self::new(2004, false);
    /// Synchronized output.
    pub const SYNCHRONIZED_OUTPUT: Self = Self::new(2026, false);
    /// Grapheme cluster mode.
    pub const GRAPHEME_CLUSTER: Self = Self::new(2027, false);
    /// Report color scheme.
    pub const REPORT_COLOR_SCHEME: Self = Self::new(2031, false);
    /// Report terminal visibility.
    pub const REPORT_VISIBILITY: Self = Self::new(2033, false);
    /// In-band size reports.
    pub const IN_BAND_SIZE_REPORTS: Self = Self::new(2048, false);
    /// Kitty clipboard protocol paste events.
    pub const KITTY_PASTE_EVENTS: Self = Self::new(5522, false);
}

#[cfg(test)]
mod tests {
    use super::Mode;

    #[test]
    fn packs_value_and_ansi_flag() {
        assert_eq!(Mode::new(25, false).as_raw(), 25);
        assert_eq!(Mode::new(4, true).as_raw(), 4 | 1 << 15);
        assert_eq!(Mode::CURSOR_VISIBLE.value(), 25);
        assert!(!Mode::CURSOR_VISIBLE.is_ansi());
        assert_eq!(Mode::INSERT.value(), 4);
        assert!(Mode::INSERT.is_ansi());
    }

    #[test]
    fn same_number_different_flag_is_a_different_mode() {
        assert_ne!(Mode::new(4, true), Mode::new(4, false));
    }

    #[test]
    fn value_is_masked_to_15_bits() {
        assert_eq!(Mode::new(u16::MAX, false).value(), 0x7FFF);
    }
}
