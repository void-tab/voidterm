//! Formatting terminal state as text, VT sequences, or HTML.
//!
//! A formatter covers the terminal's **active screen** — primary, or alternate while a
//! program is using it — and the primary screen's range includes its scrollback: the oldest
//! history row through the last written row. libghostty-vt has no option that stops at the
//! viewport; narrowing the range takes a selection, which this facade does not wrap yet.

// FFI seam: every `unsafe` block below carries a SAFETY comment.
#![allow(unsafe_code)]

use std::{io::Write, os::raw::c_void, ptr};

use vtsys::{
    GhosttyFormatter, GhosttyFormatterFormat,
    GhosttyFormatterFormat_GHOSTTY_FORMATTER_FORMAT_HTML as FORMAT_HTML,
    GhosttyFormatterFormat_GHOSTTY_FORMATTER_FORMAT_PLAIN as FORMAT_PLAIN,
    GhosttyFormatterFormat_GHOSTTY_FORMATTER_FORMAT_VT as FORMAT_VT, GhosttyFormatterOption,
    GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_EMIT as OPT_EMIT,
    GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_EXTRAS as OPT_EXTRAS,
    GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_SELECTION as OPT_SELECTION,
    GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_TRIM as OPT_TRIM,
    GhosttyFormatterOption_GHOSTTY_FORMATTER_OPT_UNWRAP as OPT_UNWRAP, GhosttyWriter,
};

use crate::{
    error::{Result, check},
    handle::{Owned, guard_ffi},
    selection::{Selection, raw_selection},
    terminal::Terminal,
};

/// What a [`Formatter`] emits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Plain text: one line per row, styles dropped, rows separated by `\n`.
    Plain,
    /// VT sequences that recreate the screen in another terminal, rows separated by `\r\n`.
    Vt,
    /// Self-contained HTML, rows separated by `\n`.
    Html,
}

impl Format {
    fn as_raw(self) -> GhosttyFormatterFormat {
        match self {
            Self::Plain => FORMAT_PLAIN,
            Self::Vt => FORMAT_VT,
            Self::Html => FORMAT_HTML,
        }
    }
}

/// Terminal state added to [`Format::Vt`] output.
///
/// Plain text and HTML ignore extras. A new formatter uses [`Extras::DEFAULT`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extras(u32);

impl Extras {
    pub const NONE: Self = Self(0);
    /// The 256-color palette.
    pub const PALETTE: Self = Self(1 << 0);
    /// Terminal modes.
    pub const MODES: Self = Self(1 << 1);
    /// The scrolling region.
    pub const SCROLLING_REGION: Self = Self(1 << 2);
    /// Tab stops.
    pub const TABSTOPS: Self = Self(1 << 3);
    /// The working directory the program reported.
    pub const PWD: Self = Self(1 << 4);
    /// Keyboard state.
    pub const KEYBOARD: Self = Self(1 << 5);
    /// The cursor.
    pub const CURSOR: Self = Self(1 << 6);
    /// Cell styles.
    pub const STYLE: Self = Self(1 << 7);
    /// Hyperlinks.
    pub const HYPERLINK: Self = Self(1 << 8);
    /// Protected cells.
    pub const PROTECTION: Self = Self(1 << 9);
    /// The Kitty keyboard protocol state.
    pub const KITTY_KEYBOARD: Self = Self(1 << 10);
    /// Character sets.
    pub const CHARSETS: Self = Self(1 << 11);
    /// Every extra this version of the library defines.
    pub const ALL: Self = Self(0xFFF);
    /// What a new formatter uses: palette, style, and hyperlink.
    pub const DEFAULT: Self = Self(Self::PALETTE.0 | Self::STYLE.0 | Self::HYPERLINK.0);

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn as_raw(self) -> u32 {
        self.0
    }
}

/// A formatter over a terminal's active screen.
///
/// A new formatter emits plain text with trailing whitespace trimmed. The formatter borrows
/// the terminal, so the screen cannot change while it exists.
pub struct Formatter<'t> {
    handle: Owned<GhosttyFormatter>,
    terminal: &'t Terminal,
}

impl<'t> Formatter<'t> {
    pub(crate) fn new(terminal: &'t Terminal) -> Result<Self> {
        let mut raw: GhosttyFormatter = ptr::null_mut();
        // SAFETY: `raw` is a valid out-pointer, and the terminal handle is live and outlives
        // the formatter, which borrows it.
        check(unsafe {
            vtsys::ghostty_formatter_terminal_new(ptr::null(), &mut raw, terminal.raw())
        })?;
        // SAFETY: the constructor succeeded, so `raw` is a live formatter nothing else owns.
        Ok(Self {
            handle: unsafe { Owned::new(raw, vtsys::ghostty_formatter_free) },
            terminal,
        })
    }

    /// What to emit. Default: [`Format::Plain`].
    pub fn set_format(&mut self, format: Format) -> Result<()> {
        self.set(OPT_EMIT, &format.as_raw())
    }

    /// Join rows that wrapped because they were too long for the screen. Default: off, so
    /// every screen row is its own output line.
    pub fn set_unwrap(&mut self, unwrap: bool) -> Result<()> {
        self.set(OPT_UNWRAP, &unwrap)
    }

    /// Remove spaces from the end of lines that have other text. Default: on.
    ///
    /// Blank lines at the end of the output are always removed, except in [`Format::Vt`]
    /// with trimming off, which keeps them so the output fills the same rows as the screen.
    pub fn set_trim(&mut self, trim: bool) -> Result<()> {
        self.set(OPT_TRIM, &trim)
    }

    /// Terminal state to add to [`Format::Vt`] output. Default: [`Extras::DEFAULT`].
    pub fn set_extras(&mut self, extras: Extras) -> Result<()> {
        self.set(OPT_EXTRAS, &extras.as_raw())
    }

    /// Format only `selection` instead of the whole screen.
    ///
    /// The formatter keeps its own copy, but that copy dies with the next terminal change,
    /// so set the selection again after anything writes to the terminal.
    pub fn set_selection(&mut self, selection: Selection) -> Result<()> {
        let raw = raw_selection(self.terminal, selection)?;
        // SAFETY: the formatter is live, and `raw` is a complete selection whose references
        // are valid for this call; the formatter copies it.
        check(unsafe {
            vtsys::ghostty_formatter_set(
                self.handle.raw(),
                OPT_SELECTION,
                ptr::from_ref(&raw.0).cast(),
            )
        })
    }

    /// Go back to formatting the whole screen.
    pub fn clear_selection(&mut self) -> Result<()> {
        // SAFETY: the formatter is live; NULL restores the default, which is no selection.
        check(unsafe {
            vtsys::ghostty_formatter_set(self.handle.raw(), OPT_SELECTION, ptr::null())
        })
    }

    /// Stream the formatted output into `out`.
    ///
    /// A write error on `out` fails the whole call: the library stops at the first slice it
    /// could not hand over, and the bytes already written must be discarded.
    pub fn write_to<W: Write>(&self, out: &mut W) -> Result<()> {
        let mut sink = Sink { out };
        let writer = GhosttyWriter {
            write: Some(write_trampoline::<W>),
            userdata: (&mut sink as *mut Sink<'_, W>).cast(),
        };
        // SAFETY: the handle is live, and `writer` and the sink it points at are valid for
        // this synchronous call.
        check(unsafe { vtsys::ghostty_formatter_format(self.handle.raw(), writer) })
    }

    /// The formatted output in one buffer.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.write_to(&mut out)?;
        Ok(out)
    }

    fn set<T>(&mut self, option: GhosttyFormatterOption, value: &T) -> Result<()> {
        // SAFETY: the handle is live, and `value` points to the type `option` documents;
        // the formatter copies it.
        check(unsafe {
            vtsys::ghostty_formatter_set(self.handle.raw(), option, ptr::from_ref(value).cast())
        })
    }
}

struct Sink<'a, W: Write> {
    out: &'a mut W,
}

unsafe extern "C" fn write_trampoline<W: Write>(
    userdata: *mut c_void,
    data: *const u8,
    len: usize,
) -> bool {
    if userdata.is_null() || data.is_null() || len == 0 {
        return true;
    }
    let outcome = guard_ffi("the formatter writer callback", || {
        // SAFETY: `userdata` is the sink `write_to` passed for this synchronous call, and
        // `data` is `len` bytes borrowed for the call.
        let sink = unsafe { &mut *userdata.cast::<Sink<'_, W>>() };
        let bytes = unsafe { std::slice::from_raw_parts(data, len) };
        sink.out.write_all(bytes)
    });
    match outcome {
        Ok(Ok(())) => true,
        Ok(Err(error)) => {
            tracing::debug!(%error, "vt: the formatter writer failed");
            false
        }
        Err(_) => false,
    }
}
