//! A terminal: VT state owned by one thread.

// FFI seam: every `unsafe` block below carries a SAFETY comment.
#![allow(unsafe_code)]

use std::{
    cell::RefCell,
    mem::{MaybeUninit, size_of},
    os::raw::c_void,
    ptr,
    rc::Rc,
};

use vtsys::{
    GhosttyColorRgb, GhosttyColorScheme, GhosttyCursorStyle,
    GhosttyCursorStyle_GHOSTTY_CURSOR_STYLE_BAR as CURSOR_BAR,
    GhosttyCursorStyle_GHOSTTY_CURSOR_STYLE_BLOCK as CURSOR_BLOCK,
    GhosttyCursorStyle_GHOSTTY_CURSOR_STYLE_BLOCK_HOLLOW as CURSOR_BLOCK_HOLLOW,
    GhosttyCursorStyle_GHOSTTY_CURSOR_STYLE_UNDERLINE as CURSOR_UNDERLINE, GhosttyKittyGraphics,
    GhosttyMimeReader, GhosttyPaste, GhosttyPasteSource_GHOSTTY_PASTE_SOURCE_CLIPBOARD,
    GhosttySizeReportSize, GhosttyString, GhosttyTerminal, GhosttyTerminalData,
    GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_COLS as DATA_COLS,
    GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_CURSOR_X as DATA_CURSOR_X,
    GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_CURSOR_Y as DATA_CURSOR_Y,
    GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS as DATA_KITTY_GRAPHICS,
    GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_KITTY_KEYBOARD_FLAGS as DATA_KITTY_KEYBOARD_FLAGS,
    GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_MODE as DATA_MODE,
    GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING as DATA_MOUSE_TRACKING,
    GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_PWD as DATA_PWD,
    GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_SCROLLBAR as DATA_SCROLLBAR,
    GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_TITLE as DATA_TITLE, GhosttyTerminalModeConfig,
    GhosttyTerminalOption, GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_BELL as OPT_BELL,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_CLIPBOARD_READ as OPT_CLIPBOARD_READ,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE as OPT_CLIPBOARD_WRITE,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND as OPT_COLOR_BACKGROUND,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_COLOR_CURSOR as OPT_COLOR_CURSOR,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND as OPT_COLOR_FOREGROUND,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_COLOR_PALETTE as OPT_COLOR_PALETTE,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_COLOR_SCHEME as OPT_COLOR_SCHEME,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_BLINK as OPT_CURSOR_BLINK,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_STYLE as OPT_CURSOR_STYLE,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_DESKTOP_NOTIFICATION as OPT_DESKTOP_NOTIFICATION,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_STORAGE_LIMIT as OPT_KITTY_STORAGE,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_MODE as OPT_MODE,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_PROGRESS_REPORT as OPT_PROGRESS_REPORT,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_PWD_CHANGED as OPT_PWD_CHANGED,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_RESET as OPT_RESET,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES as OPT_SCROLLBACK_BYTES,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES as OPT_SCROLLBACK_LINES,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_SEMANTIC_PROMPT as OPT_SEMANTIC_PROMPT,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_SIZE as OPT_SIZE,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_TERMINFO_NAME as OPT_TERMINFO_NAME,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_TITLE_CHANGED as OPT_TITLE_CHANGED,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_USERDATA as OPT_USERDATA,
    GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_WRITE_PTY as OPT_WRITE_PTY,
    GhosttyTerminalScrollViewport, GhosttyTerminalScrollViewportTag,
    GhosttyTerminalScrollViewportTag_GHOSTTY_TERMINAL_SCROLL_VIEWPORT_BOTTOM as VIEWPORT_BOTTOM,
    GhosttyTerminalScrollViewportTag_GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA as VIEWPORT_DELTA,
    GhosttyTerminalScrollViewportTag_GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA_PROMPT as VIEWPORT_DELTA_PROMPT,
    GhosttyTerminalScrollViewportTag_GHOSTTY_TERMINAL_SCROLL_VIEWPORT_ROW as VIEWPORT_ROW,
    GhosttyTerminalScrollViewportTag_GHOSTTY_TERMINAL_SCROLL_VIEWPORT_TOP as VIEWPORT_TOP,
    GhosttyTerminalScrollViewportValue, GhosttyTerminalScrollbar,
};

use crate::{
    effects::{self, ClipboardContent, ClipboardLocation, ColorScheme, Effect, EffectSink},
    error::{Result, VtError, check},
    formatter::{Format, Formatter},
    graphics::Graphics,
    handle::Owned,
    mode::Mode,
    render::CursorStyle,
    selection::{SelectionPoint, Space},
};

/// Terminfo entry the terminal reports for an XTGETTCAP `TN` query.
const TERMINFO_NAME: &str = "xterm-256color";

/// Kitty graphics storage cap: inline data only, 64 MiB.
pub(crate) const KITTY_STORAGE_BYTES: u64 = 64 * 1024 * 1024;

// The callback types libghostty-vt documents for the effect options registered below.
type WritePtyFn = unsafe extern "C" fn(GhosttyTerminal, *mut c_void, *const u8, usize);
type NotifyFn = unsafe extern "C" fn(GhosttyTerminal, *mut c_void);
type SizeFn =
    unsafe extern "C" fn(GhosttyTerminal, *mut c_void, *mut GhosttySizeReportSize) -> bool;
type ColorSchemeFn =
    unsafe extern "C" fn(GhosttyTerminal, *mut c_void, *mut GhosttyColorScheme) -> bool;
type ClipboardWriteFn =
    unsafe extern "C" fn(GhosttyTerminal, *mut c_void, *const vtsys::GhosttyClipboardWrite);
type ClipboardReadFn =
    unsafe extern "C" fn(GhosttyTerminal, *mut c_void, *const vtsys::GhosttyClipboardRead);
type SemanticPromptFn =
    unsafe extern "C" fn(GhosttyTerminal, *mut c_void, *const vtsys::GhosttyTerminalSemanticPrompt);
type DesktopNotificationFn = unsafe extern "C" fn(
    GhosttyTerminal,
    *mut c_void,
    *const vtsys::GhosttyTerminalDesktopNotification,
);
type ProgressReportFn =
    unsafe extern "C" fn(GhosttyTerminal, *mut c_void, *const vtsys::GhosttyTerminalProgressReport);

/// Terminal geometry: the grid in cells and one cell in pixels.
///
/// Cell pixels are zero until the embedder reports real font metrics through
/// [`Terminal::resize`]; they only matter for size reports and pixel mouse encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    pub cell_width: u32,
    pub cell_height: u32,
}

impl Size {
    #[must_use]
    pub const fn new(cols: u16, rows: u16, cell_width: u32, cell_height: u32) -> Self {
        Self {
            cols,
            rows,
            cell_width,
            cell_height,
        }
    }

    fn validate(&self) -> Result<()> {
        if self.cols == 0 || self.rows == 0 {
            return Err(VtError::InvalidArgument(
                "a terminal needs at least one column and one row",
            ));
        }
        Ok(())
    }
}

/// How to create a [`Terminal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalOptions {
    pub size: Size,
    /// Scrollback history cap in lines (10,000 by default).
    pub scrollback_lines: usize,
    /// Scrollback cap in bytes; `usize::MAX` for no byte cap.
    ///
    /// libghostty-vt's own default is 10,000 *bytes*, which is far too small for a
    /// terminal, so the facade always sets this explicitly.
    pub scrollback_bytes: usize,
    /// What a program's color-scheme query is answered with.
    pub color_scheme: ColorScheme,
}

impl Default for TerminalOptions {
    fn default() -> Self {
        Self {
            size: Size::new(80, 24, 0, 0),
            scrollback_lines: 10_000,
            scrollback_bytes: usize::MAX,
            color_scheme: ColorScheme::Dark,
        }
    }
}

/// How to move the viewport over the scrollback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollViewport {
    /// Oldest scrollback row.
    Top,
    /// The active area.
    Bottom,
    /// Rows to move; negative is up.
    Delta(isize),
    /// Absolute row from the top of the scrollable area.
    Row(usize),
    /// Signed number of prompts to move; needs OSC 133 markers in the scrollback.
    DeltaPrompt(isize),
}

/// Scrollback geometry, for a scrollbar or a "how far back am I" readout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scrollbar {
    /// Total rows, scrollback plus active area.
    pub total: u64,
    /// First visible row.
    pub offset: u64,
    /// Visible rows.
    pub len: u64,
}

/// One terminal: the VT state a program writes into, plus the effects it raises.
///
/// The terminal is `!Send` and `!Sync`: it belongs to the thread that created it,
/// and every call needs `&mut self` or `&self` on that thread. Effects raised during
/// [`write`](Self::write) are queued and drained with [`take_effects`](Self::take_effects).
pub struct Terminal {
    // Declaration order is drop order: the handle is freed before the sink its callbacks
    // point at.
    handle: Owned<GhosttyTerminal>,
    sink: Rc<RefCell<EffectSink>>,
}

impl Terminal {
    /// Create a terminal with the given geometry and scrollback limits.
    pub fn new(options: TerminalOptions) -> Result<Self> {
        options.size.validate()?;
        // The PNG decoder is process-global and must be in place before the
        // first terminal can accept a Kitty graphics payload.
        crate::graphics::init();

        let mut raw: GhosttyTerminal = ptr::null_mut();
        // SAFETY: `raw` is a valid out-pointer for the handle the constructor writes.
        check(unsafe {
            vtsys::ghostty_terminal_new(ptr::null(), &mut raw, options.size.cols, options.size.rows)
        })?;
        // SAFETY: the constructor succeeded, so `raw` is a live terminal nothing else owns.
        let handle = unsafe { Owned::new(raw, vtsys::ghostty_terminal_free) };

        let mut terminal = Self {
            handle,
            sink: Rc::new(RefCell::new(EffectSink::new(
                options.size,
                options.color_scheme,
            ))),
        };
        terminal.register_effects()?;
        terminal.set_scrollback(options.scrollback_lines, options.scrollback_bytes)?;
        terminal.set_value(OPT_KITTY_STORAGE, &KITTY_STORAGE_BYTES)?;
        terminal.set_terminfo_name(TERMINFO_NAME)?;
        // `ghostty_terminal_new` only takes the grid; the cell size comes from
        // a resize. Image sizes depend on it, so apply the geometry now rather
        // than leaving it at zero until the embedder's first layout.
        terminal.resize(options.size)?;
        Ok(terminal)
    }

    /// The raw handle, for calls inside this crate.
    pub(crate) fn raw(&self) -> GhosttyTerminal {
        self.handle.raw()
    }

    /// The active screen's Kitty graphics storage, or `None` when the
    /// protocol is disabled (a zero storage limit).
    ///
    /// The handle holds the terminal mutably: every terminal mutation
    /// invalidates it, so no other terminal call can race one.
    pub fn graphics(&mut self) -> Result<Option<Graphics<'_>>> {
        let raw = self.get::<GhosttyKittyGraphics>(DATA_KITTY_GRAPHICS, ptr::null_mut())?;
        Ok((!raw.is_null()).then(|| Graphics::new(raw)))
    }

    /// The geometry the terminal was created or last resized with.
    pub fn size(&self) -> Size {
        self.sink.borrow().size()
    }

    /// Resize the grid and the cell size in pixels.
    ///
    /// The primary screen reflows when wraparound mode is set; the alternate screen does
    /// not. Resizing ends a synchronized-output hold (mode 2026).
    pub fn resize(&mut self, size: Size) -> Result<()> {
        size.validate()?;
        // SAFETY: the handle is live for the lifetime of `self`.
        check(unsafe {
            vtsys::ghostty_terminal_resize(
                self.handle.raw(),
                size.cols,
                size.rows,
                size.cell_width,
                size.cell_height,
            )
        })?;
        self.sink.borrow_mut().set_size(size);
        Ok(())
    }

    /// Feed bytes from the program into the terminal.
    ///
    /// This never fails: malformed input is dropped by the parser. Sequences may be split
    /// across calls. Effects raised while parsing are queued, not returned.
    pub fn write(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        // SAFETY: the handle is live, and `bytes` is a valid slice for the duration of the
        // call. The library does not retain the pointer.
        unsafe { vtsys::ghostty_terminal_vt_write(self.handle.raw(), bytes.as_ptr(), bytes.len()) };
    }

    /// Reset the terminal to its initial state (RIS).
    pub fn reset(&mut self) {
        // SAFETY: the handle is live for the lifetime of `self`.
        unsafe { vtsys::ghostty_terminal_reset(self.handle.raw()) };
    }

    /// Take the effects raised since the last call, oldest first.
    pub fn take_effects(&mut self) -> Vec<Effect> {
        self.sink.borrow_mut().take()
    }

    /// How many effects were dropped because the queue was full.
    pub fn dropped_effects(&self) -> usize {
        self.sink.borrow().dropped()
    }

    /// Set the default colors programs draw with, before any OSC override.
    ///
    /// Programs may still override the foreground, background, cursor, and palette with
    /// OSC 4/10/11/12; this only sets the theme underneath.
    pub fn set_default_colors(
        &self,
        foreground: crate::render::Rgb,
        background: crate::render::Rgb,
        cursor: Option<crate::render::Rgb>,
    ) -> Result<()> {
        let rgb = |color: crate::render::Rgb| GhosttyColorRgb {
            r: color.r,
            g: color.g,
            b: color.b,
        };
        self.set_value(OPT_COLOR_FOREGROUND, &rgb(foreground))?;
        self.set_value(OPT_COLOR_BACKGROUND, &rgb(background))?;
        match cursor {
            Some(color) => self.set_value(OPT_COLOR_CURSOR, &rgb(color)),
            // NULL restores the library default, which is "no explicit cursor color".
            None => self.set_option(OPT_COLOR_CURSOR, ptr::null()),
        }
    }

    /// Set the 16 ANSI colors beneath any OSC 4 overrides.
    ///
    /// The rest of the 256-color palette (the color cube and grayscale ramp) keeps the
    /// library defaults, so programs using indexed colors above 15 are unaffected.
    pub fn set_default_palette(&self, entries: &[crate::render::Rgb; 16]) -> Result<()> {
        let mut palette = [GhosttyColorRgb { r: 0, g: 0, b: 0 }; 256];
        // SAFETY: `palette` is a writable array of exactly 256 RGB entries, the shape the
        // function writes.
        unsafe { vtsys::ghostty_color_palette_default(palette.as_mut_ptr()) };
        for (slot, color) in palette.iter_mut().zip(entries) {
            *slot = GhosttyColorRgb {
                r: color.r,
                g: color.g,
                b: color.b,
            };
        }
        self.set_value(OPT_COLOR_PALETTE, &palette)
    }

    /// The cursor a program gets when it does not choose one (DECSCUSR overrides it).
    pub fn set_default_cursor(&self, style: CursorStyle, blink: bool) -> Result<()> {
        let raw: GhosttyCursorStyle = match style {
            CursorStyle::Bar => CURSOR_BAR,
            CursorStyle::Block => CURSOR_BLOCK,
            CursorStyle::Underline => CURSOR_UNDERLINE,
            CursorStyle::BlockHollow => CURSOR_BLOCK_HOLLOW,
        };
        self.set_value(OPT_CURSOR_STYLE, &raw)?;
        self.set_value(OPT_CURSOR_BLINK, &blink)
    }

    /// Answer future color-scheme queries with `scheme`.
    pub fn set_color_scheme(&mut self, scheme: ColorScheme) {
        self.sink.borrow_mut().set_color_scheme(scheme);
    }

    /// The window title the program set (OSC 0/2), or `None` when it has not set one.
    ///
    /// The bytes are copied, so the value stays valid after the next write. They are
    /// whatever the program sent, unparsed and not necessarily UTF-8.
    pub fn title(&self) -> Result<Option<Vec<u8>>> {
        self.optional_string(DATA_TITLE)
    }

    /// The working directory the program reported (OSC 7 and friends), or `None`.
    ///
    /// The bytes are copied. The library stores them unparsed, so a `file://` URL stays a
    /// `file://` URL.
    pub fn pwd(&self) -> Result<Option<Vec<u8>>> {
        self.optional_string(DATA_PWD)
    }

    /// Whether `mode` is currently set.
    pub fn mode(&self, mode: Mode) -> Result<bool> {
        Ok(self
            .get::<GhosttyTerminalModeConfig>(
                DATA_MODE,
                GhosttyTerminalModeConfig {
                    mode: mode.as_raw(),
                    value: false,
                },
            )?
            .value)
    }

    /// Set or reset `mode`.
    pub fn set_mode(&mut self, mode: Mode, value: bool) -> Result<()> {
        self.set_value(
            OPT_MODE,
            &GhosttyTerminalModeConfig {
                mode: mode.as_raw(),
                value,
            },
        )
    }

    /// The Kitty keyboard protocol flags the program enabled.
    pub fn kitty_keyboard_flags(&self) -> Result<u8> {
        self.get::<u8>(DATA_KITTY_KEYBOARD_FLAGS, 0)
    }

    /// Whether any mouse tracking mode is active.
    pub fn mouse_tracking(&self) -> Result<bool> {
        self.get::<bool>(DATA_MOUSE_TRACKING, false)
    }

    /// Scrollback geometry.
    pub fn scrollbar(&self) -> Result<Scrollbar> {
        let bar = self.get::<GhosttyTerminalScrollbar>(
            DATA_SCROLLBAR,
            GhosttyTerminalScrollbar {
                total: 0,
                offset: 0,
                len: 0,
            },
        )?;
        Ok(Scrollbar {
            total: bar.total,
            offset: bar.offset,
            len: bar.len,
        })
    }

    /// Columns the terminal currently has, as the library sees them.
    pub fn cols(&self) -> Result<u16> {
        self.get::<u16>(DATA_COLS, 0)
    }

    /// The cursor position in the active area, as a selection point.
    pub fn cursor_point(&self) -> Result<SelectionPoint> {
        Ok(SelectionPoint::new(
            self.get::<u16>(DATA_CURSOR_X, 0)?,
            u32::from(self.get::<u16>(DATA_CURSOR_Y, 0)?),
            Space::Active,
        ))
    }

    /// Move the viewport over the scrollback.
    pub fn scroll_viewport(&mut self, behavior: ScrollViewport) -> Result<()> {
        let mut value = GhosttyTerminalScrollViewportValue { _padding: [0; 2] };
        let tag: GhosttyTerminalScrollViewportTag = match behavior {
            ScrollViewport::Top => VIEWPORT_TOP,
            ScrollViewport::Bottom => VIEWPORT_BOTTOM,
            ScrollViewport::Delta(delta) => {
                // SAFETY: the union is plain data; `delta` is the field for this tag.
                value.delta = delta;
                VIEWPORT_DELTA
            }
            ScrollViewport::Row(row) => {
                // SAFETY: as above; `row` is the field for this tag.
                value.row = row;
                VIEWPORT_ROW
            }
            ScrollViewport::DeltaPrompt(delta) => {
                // SAFETY: as above; `delta_prompt` is the field for this tag.
                value.delta_prompt = delta;
                VIEWPORT_DELTA_PROMPT
            }
        };

        // SAFETY: the handle is live; `tag` and `value` are a matching pair, and the
        // padding is zeroed as the header requires.
        check(unsafe {
            vtsys::ghostty_terminal_scroll_viewport(
                self.handle.raw(),
                GhosttyTerminalScrollViewport { tag, value },
            )
        })
    }

    /// Set both scrollback limits; whichever is reached first prunes history.
    ///
    /// `usize::MAX` means "no limit" for that dimension; zero disables scrollback.
    pub fn set_scrollback(&self, lines: usize, bytes: usize) -> Result<()> {
        self.set_value(OPT_SCROLLBACK_LINES, &lines)?;
        self.set_value(OPT_SCROLLBACK_BYTES, &bytes)
    }

    /// The terminfo name reported for an XTGETTCAP `TN` query; at most 128 bytes.
    pub fn set_terminfo_name(&self, name: &str) -> Result<()> {
        if name.len() > 128 {
            return Err(VtError::InvalidArgument(
                "a terminfo name is at most 128 bytes",
            ));
        }
        self.set_value(OPT_TERMINFO_NAME, &effects::ghostty_string(name))
    }

    /// A formatter over this terminal's screen.
    ///
    /// The formatter borrows the terminal, so nothing can write to the terminal while it
    /// exists.
    pub fn formatter(&self) -> Result<Formatter<'_>> {
        Formatter::new(self)
    }

    /// The active screen — scrollback included — formatted as `format`, in one buffer.
    ///
    /// The viewport position does not matter: the range runs from the oldest history row to
    /// the last written row of the primary screen, or covers the alternate screen while a
    /// program is using it. See the [`formatter`](crate::formatter) module for the rest.
    pub fn format(&self, format: Format) -> Result<Vec<u8>> {
        let mut formatter = self.formatter()?;
        formatter.set_format(format)?;
        formatter.to_bytes()
    }

    /// The bytes for pasting `text` into this terminal.
    ///
    /// Control bytes that could inject commands become spaces, and the text is wrapped in
    /// bracketed-paste markers when the program enabled mode 2004. Without bracketed paste,
    /// newlines become carriage returns and each line is submitted — confirm first:
    /// [`paste::is_safe`](crate::paste::is_safe) reports whether `text` needs that.
    pub fn encode_paste(&self, text: &str) -> Result<Vec<u8>> {
        let bracketed = self.mode(Mode::BRACKETED_PASTE)?;
        let mut out = Vec::new();
        crate::paste::encode(text, bracketed, &mut out)?;
        Ok(out)
    }

    /// Stage clipboard representations so a program's follow-up read can be answered.
    pub fn set_clipboard(&self, contents: &[ClipboardContent]) {
        let userdata = effects::userdata(&self.sink);
        // SAFETY: `userdata` is this terminal's live sink, and the borrow is
        // released before returning to the caller.
        unsafe { effects::sink(userdata) }
            .borrow_mut()
            .set_clipboard(contents);
    }

    /// Paste clipboard contents into the terminal, returning the bytes to write
    /// to the PTY.
    ///
    /// With mode 5522 enabled this emits a Kitty paste event listing every MIME
    /// representation and reads no data; otherwise it encodes the first text
    /// representation with bracketed-paste rules. `Ok(None)` means nothing was
    /// pasted (no representation, or no text for a text paste). `Rejected` means
    /// the text could be unsafe and `allow_unsafe` was false.
    pub fn clipboard_paste(
        &self,
        contents: &[ClipboardContent],
        location: ClipboardLocation,
        allow_unsafe: bool,
    ) -> Result<Option<Vec<u8>>> {
        let userdata = effects::userdata(&self.sink);
        {
            // SAFETY: `userdata` is this terminal's live sink; the borrow is
            // released before the paste call below.
            let cell = unsafe { effects::sink(userdata) };
            cell.borrow_mut().set_clipboard(contents);
        }
        if contents.is_empty() {
            return Ok(None);
        }

        let mimes: Vec<GhosttyString> = contents
            .iter()
            .map(|content| effects::ghostty_string_bytes(&content.mime))
            .collect();
        let source = effects::PasteSource { contents };
        let paste = GhosttyPaste {
            size: size_of::<GhosttyPaste>(),
            location: effects::clipboard_location_raw(location),
            source: GhosttyPasteSource_GHOSTTY_PASTE_SOURCE_CLIPBOARD,
            mimes: mimes.as_ptr(),
            mimes_len: mimes.len(),
            reader: GhosttyMimeReader {
                read: Some(effects::paste_mime_read),
                userdata: ptr::from_ref(&source).cast_mut().cast(),
            },
            allow_unsafe,
        };

        // SAFETY: `userdata` is this terminal's live sink, and the borrow is
        // released before the library call.
        let cell = unsafe { effects::sink(userdata) };
        let previous = cell.borrow_mut().begin_paste_output();
        let mut pasted = false;
        // SAFETY: the terminal handle is live, and `paste` borrows `mimes`,
        // `contents`, and `source` for the duration of this call.
        let code = unsafe { vtsys::ghostty_terminal_paste(self.handle.raw(), &paste, &mut pasted) };
        let output = cell.borrow_mut().end_paste_output(previous);
        check(code)?;
        Ok(pasted.then_some(output))
    }

    fn register_effects(&self) -> Result<()> {
        let userdata = effects::userdata(&self.sink);
        self.set_option(OPT_USERDATA, userdata.cast_const())?;

        // libghostty-vt passes effect callbacks as a function pointer inside a `const void*`.
        // The const below proves each trampoline has the callback type the header documents
        // for its option; the casts then hand them over. Function and data pointers have
        // the same representation on every platform voidterm builds for.
        const _: (
            WritePtyFn,
            NotifyFn,
            NotifyFn,
            NotifyFn,
            NotifyFn,
            SizeFn,
            ColorSchemeFn,
            ClipboardWriteFn,
            ClipboardReadFn,
            SemanticPromptFn,
            DesktopNotificationFn,
            ProgressReportFn,
        ) = (
            effects::write_pty,
            effects::bell,
            effects::title_changed,
            effects::pwd_changed,
            effects::reset,
            effects::size,
            effects::color_scheme,
            effects::clipboard_write,
            effects::clipboard_read,
            effects::semantic_prompt,
            effects::desktop_notification,
            effects::progress_report,
        );

        let callbacks = [
            (OPT_WRITE_PTY, effects::write_pty as *const c_void),
            (OPT_BELL, effects::bell as *const c_void),
            (OPT_TITLE_CHANGED, effects::title_changed as *const c_void),
            (OPT_PWD_CHANGED, effects::pwd_changed as *const c_void),
            (OPT_RESET, effects::reset as *const c_void),
            (OPT_SIZE, effects::size as *const c_void),
            (OPT_COLOR_SCHEME, effects::color_scheme as *const c_void),
            (
                OPT_CLIPBOARD_WRITE,
                effects::clipboard_write as *const c_void,
            ),
            (OPT_CLIPBOARD_READ, effects::clipboard_read as *const c_void),
            (
                OPT_SEMANTIC_PROMPT,
                effects::semantic_prompt as *const c_void,
            ),
            (
                OPT_DESKTOP_NOTIFICATION,
                effects::desktop_notification as *const c_void,
            ),
            (
                OPT_PROGRESS_REPORT,
                effects::progress_report as *const c_void,
            ),
        ];
        for (option, callback) in callbacks {
            self.set_option(option, callback)?;
        }
        Ok(())
    }

    /// Set a value option from a pointer to the value type the option documents.
    fn set_value<T>(&self, option: GhosttyTerminalOption, value: &T) -> Result<()> {
        self.set_option(option, ptr::from_ref(value).cast())
    }

    fn set_option(&self, option: GhosttyTerminalOption, value: *const c_void) -> Result<()> {
        // SAFETY: the handle is live, and callers pass either a pointer to the option's
        // documented value type or a callback pointer for a callback option.
        check(unsafe { vtsys::ghostty_terminal_set(self.handle.raw(), option, value) })
    }

    /// Read a data key into a value of the type the key documents.
    ///
    /// `initial` is the value to start from: some keys need a field pre-set (a mode to
    /// query), and for the rest it is simply overwritten.
    fn get<T>(&self, data: GhosttyTerminalData, initial: T) -> Result<T> {
        let mut out = MaybeUninit::new(initial);
        // SAFETY: the handle is live, `data` names a value of type `T`, and `out` is a
        // valid, writable `T`. On failure the library leaves `out` untouched, so the
        // initialized `initial` is what we return.
        check(unsafe {
            vtsys::ghostty_terminal_get(self.handle.raw(), data, out.as_mut_ptr().cast())
        })?;
        // SAFETY: the call succeeded, so the library wrote a valid `T`.
        Ok(unsafe { out.assume_init() })
    }

    fn optional_string(&self, data: GhosttyTerminalData) -> Result<Option<Vec<u8>>> {
        let empty = GhosttyString {
            ptr: ptr::null(),
            len: 0,
        };
        match self.get::<GhosttyString>(data, empty) {
            // The library reports "not set" as an empty string, which is also what a
            // program sends to clear the value.
            Ok(string) if string.len == 0 => Ok(None),
            Ok(string) => {
                // SAFETY: the library returned a string borrowed from the terminal, valid
                // until the next mutating call; this copies it before returning.
                Ok(Some(unsafe { effects::copy_string(&string) }))
            }
            Err(VtError::NoValue) => Ok(None),
            Err(error) => Err(error),
        }
    }
}
