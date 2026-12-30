//! Encoding mouse events into the bytes a program expects.
//!
//! Positions are surface pixels, not cells: the encoder maps them to cells with the
//! geometry the embedder sets.

// FFI seam: every `unsafe` block below carries a SAFETY comment.
#![allow(unsafe_code)]

use std::{mem::size_of, ptr};

use vtsys::{
    GhosttyMouseAction, GhosttyMouseAction_GHOSTTY_MOUSE_ACTION_MOTION as ACTION_MOTION,
    GhosttyMouseAction_GHOSTTY_MOUSE_ACTION_PRESS as ACTION_PRESS,
    GhosttyMouseAction_GHOSTTY_MOUSE_ACTION_RELEASE as ACTION_RELEASE, GhosttyMouseButton,
    GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_EIGHT as BUTTON_EIGHT,
    GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_ELEVEN as BUTTON_ELEVEN,
    GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_FIVE as BUTTON_FIVE,
    GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_FOUR as BUTTON_FOUR,
    GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_LEFT as BUTTON_LEFT,
    GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_MIDDLE as BUTTON_MIDDLE,
    GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_NINE as BUTTON_NINE,
    GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_RIGHT as BUTTON_RIGHT,
    GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_SEVEN as BUTTON_SEVEN,
    GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_SIX as BUTTON_SIX,
    GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_TEN as BUTTON_TEN,
    GhosttyMouseButton_GHOSTTY_MOUSE_BUTTON_UNKNOWN as BUTTON_UNKNOWN, GhosttyMouseEncoder,
    GhosttyMouseEncoderOption,
    GhosttyMouseEncoderOption_GHOSTTY_MOUSE_ENCODER_OPT_ANY_BUTTON_PRESSED as OPT_ANY_BUTTON_PRESSED,
    GhosttyMouseEncoderOption_GHOSTTY_MOUSE_ENCODER_OPT_EVENT as OPT_EVENT,
    GhosttyMouseEncoderOption_GHOSTTY_MOUSE_ENCODER_OPT_FORMAT as OPT_FORMAT,
    GhosttyMouseEncoderOption_GHOSTTY_MOUSE_ENCODER_OPT_SIZE as OPT_SIZE,
    GhosttyMouseEncoderOption_GHOSTTY_MOUSE_ENCODER_OPT_TRACK_LAST_CELL as OPT_TRACK_LAST_CELL,
    GhosttyMouseEncoderSize, GhosttyMouseEvent, GhosttyMouseFormat,
    GhosttyMouseFormat_GHOSTTY_MOUSE_FORMAT_SGR as FORMAT_SGR,
    GhosttyMouseFormat_GHOSTTY_MOUSE_FORMAT_SGR_PIXELS as FORMAT_SGR_PIXELS,
    GhosttyMouseFormat_GHOSTTY_MOUSE_FORMAT_URXVT as FORMAT_URXVT,
    GhosttyMouseFormat_GHOSTTY_MOUSE_FORMAT_UTF8 as FORMAT_UTF8,
    GhosttyMouseFormat_GHOSTTY_MOUSE_FORMAT_X10 as FORMAT_X10, GhosttyMousePosition,
    GhosttyMouseTrackingMode, GhosttyMouseTrackingMode_GHOSTTY_MOUSE_TRACKING_ANY as TRACKING_ANY,
    GhosttyMouseTrackingMode_GHOSTTY_MOUSE_TRACKING_BUTTON as TRACKING_BUTTON,
    GhosttyMouseTrackingMode_GHOSTTY_MOUSE_TRACKING_NONE as TRACKING_NONE,
    GhosttyMouseTrackingMode_GHOSTTY_MOUSE_TRACKING_NORMAL as TRACKING_NORMAL,
    GhosttyMouseTrackingMode_GHOSTTY_MOUSE_TRACKING_X10 as TRACKING_X10,
};

use crate::{
    error::{Result, check},
    handle::Owned,
    key::Mods,
    terminal::{Size, Terminal},
};

/// What happened to a mouse button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Motion,
}

impl MouseAction {
    fn as_raw(self) -> GhosttyMouseAction {
        match self {
            Self::Press => ACTION_PRESS,
            Self::Release => ACTION_RELEASE,
            Self::Motion => ACTION_MOTION,
        }
    }
}

/// A mouse button. Buttons four and up carry the wheel and the extra buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Unknown,
    Left,
    Right,
    Middle,
    Four,
    Five,
    Six,
    Seven,
    Eight,
    Nine,
    Ten,
    Eleven,
}

impl MouseButton {
    fn as_raw(self) -> GhosttyMouseButton {
        match self {
            Self::Unknown => BUTTON_UNKNOWN,
            Self::Left => BUTTON_LEFT,
            Self::Right => BUTTON_RIGHT,
            Self::Middle => BUTTON_MIDDLE,
            Self::Four => BUTTON_FOUR,
            Self::Five => BUTTON_FIVE,
            Self::Six => BUTTON_SIX,
            Self::Seven => BUTTON_SEVEN,
            Self::Eight => BUTTON_EIGHT,
            Self::Nine => BUTTON_NINE,
            Self::Ten => BUTTON_TEN,
            Self::Eleven => BUTTON_ELEVEN,
        }
    }
}

/// Which mouse events a program asked to receive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseTracking {
    /// Nothing; the encoder emits nothing.
    None,
    /// Presses of the left, middle, and right buttons.
    X10,
    /// Presses and releases.
    Normal,
    /// Presses, releases, and motion while a button is held.
    Button,
    /// Everything, including motion with no button held.
    Any,
}

impl MouseTracking {
    fn as_raw(self) -> GhosttyMouseTrackingMode {
        match self {
            Self::None => TRACKING_NONE,
            Self::X10 => TRACKING_X10,
            Self::Normal => TRACKING_NORMAL,
            Self::Button => TRACKING_BUTTON,
            Self::Any => TRACKING_ANY,
        }
    }
}

/// How a mouse report is encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseFormat {
    X10,
    Utf8,
    Sgr,
    Urxvt,
    /// SGR with terminal-space pixels instead of cells.
    SgrPixels,
}

impl MouseFormat {
    fn as_raw(self) -> GhosttyMouseFormat {
        match self {
            Self::X10 => FORMAT_X10,
            Self::Utf8 => FORMAT_UTF8,
            Self::Sgr => FORMAT_SGR,
            Self::Urxvt => FORMAT_URXVT,
            Self::SgrPixels => FORMAT_SGR_PIXELS,
        }
    }
}

/// The surface geometry the encoder maps pixels to cells with, in pixels.
///
/// Cell sizes must be non-zero. Padding is the surface around the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseGeometry {
    pub screen_width: u32,
    pub screen_height: u32,
    pub cell_width: u32,
    pub cell_height: u32,
    pub padding_top: u32,
    pub padding_bottom: u32,
    pub padding_right: u32,
    pub padding_left: u32,
}

impl MouseGeometry {
    /// Geometry for a terminal with no padding: the screen is the grid times the cell size.
    #[must_use]
    pub fn from_size(size: Size) -> Self {
        Self {
            screen_width: u32::from(size.cols) * size.cell_width,
            screen_height: u32::from(size.rows) * size.cell_height,
            cell_width: size.cell_width,
            cell_height: size.cell_height,
            padding_top: 0,
            padding_bottom: 0,
            padding_right: 0,
            padding_left: 0,
        }
    }
}

/// One mouse event, ready to encode.
pub struct MouseEvent {
    handle: Owned<GhosttyMouseEvent>,
}

impl MouseEvent {
    /// A press of an unknown button at the origin.
    pub fn new() -> Result<Self> {
        let mut raw: GhosttyMouseEvent = ptr::null_mut();
        // SAFETY: `raw` is a valid out-pointer for the handle the constructor writes.
        check(unsafe { vtsys::ghostty_mouse_event_new(ptr::null(), &mut raw) })?;
        // SAFETY: the constructor succeeded, so `raw` is a live event nothing else owns.
        Ok(Self {
            handle: unsafe { Owned::new(raw, vtsys::ghostty_mouse_event_free) },
        })
    }

    pub fn set_action(&mut self, action: MouseAction) -> Result<()> {
        // SAFETY: the handle is live; `action` is one of the library's action values.
        check(unsafe { vtsys::ghostty_mouse_event_set_action(self.handle.raw(), action.as_raw()) })
    }

    pub fn set_button(&mut self, button: MouseButton) -> Result<()> {
        // SAFETY: the handle is live; `button` is one of the library's button values.
        check(unsafe { vtsys::ghostty_mouse_event_set_button(self.handle.raw(), button.as_raw()) })
    }

    /// Report motion with no button held.
    pub fn clear_button(&mut self) -> Result<()> {
        // SAFETY: the handle is live.
        check(unsafe { vtsys::ghostty_mouse_event_clear_button(self.handle.raw()) })
    }

    pub fn set_mods(&mut self, mods: Mods) -> Result<()> {
        // SAFETY: the handle is live.
        check(unsafe { vtsys::ghostty_mouse_event_set_mods(self.handle.raw(), mods.as_raw()) })
    }

    /// Where the pointer is, in surface pixels from the top-left corner.
    ///
    /// Coordinates may fall outside the screen; whether the encoder reports them depends on
    /// the tracking mode and on [`MouseEncoder::set_any_button_pressed`].
    pub fn set_position(&mut self, x: f32, y: f32) -> Result<()> {
        // SAFETY: the handle is live; the position is plain data the event copies.
        check(unsafe {
            vtsys::ghostty_mouse_event_set_position(
                self.handle.raw(),
                GhosttyMousePosition { x, y },
            )
        })
    }

    pub(crate) fn raw(&self) -> GhosttyMouseEvent {
        self.handle.raw()
    }
}

/// Turns mouse events into bytes.
///
/// An encoder is a snapshot: sync it with the terminal before encoding, and set the
/// geometry yourself, which no terminal state supplies.
pub struct MouseEncoder {
    handle: Owned<GhosttyMouseEncoder>,
}

impl MouseEncoder {
    pub fn new() -> Result<Self> {
        let mut raw: GhosttyMouseEncoder = ptr::null_mut();
        // SAFETY: `raw` is a valid out-pointer for the handle the constructor writes.
        check(unsafe { vtsys::ghostty_mouse_encoder_new(ptr::null(), &mut raw) })?;
        // SAFETY: the constructor succeeded, so `raw` is a live encoder nothing else owns.
        Ok(Self {
            handle: unsafe { Owned::new(raw, vtsys::ghostty_mouse_encoder_free) },
        })
    }

    /// Take the tracking mode and format from the terminal's modes.
    ///
    /// Geometry and the any-button state are left alone: the embedder owns them.
    pub fn set_from_terminal(&mut self, terminal: &Terminal) -> Result<()> {
        // SAFETY: both handles are live; the encoder copies what it reads.
        check(unsafe {
            vtsys::ghostty_mouse_encoder_set_from_terminal(self.handle.raw(), terminal.raw())
        })
    }

    pub fn set_tracking(&mut self, tracking: MouseTracking) -> Result<()> {
        self.set(OPT_EVENT, &tracking.as_raw())
    }

    pub fn set_format(&mut self, format: MouseFormat) -> Result<()> {
        self.set(OPT_FORMAT, &format.as_raw())
    }

    /// Set the surface geometry. Changing it forgets the encoder's last reported cell.
    pub fn set_geometry(&mut self, geometry: MouseGeometry) -> Result<()> {
        let size = GhosttyMouseEncoderSize {
            size: size_of::<GhosttyMouseEncoderSize>(),
            screen_width: geometry.screen_width,
            screen_height: geometry.screen_height,
            cell_width: geometry.cell_width,
            cell_height: geometry.cell_height,
            padding_top: geometry.padding_top,
            padding_bottom: geometry.padding_bottom,
            padding_right: geometry.padding_right,
            padding_left: geometry.padding_left,
        };
        self.set(OPT_SIZE, &size)
    }

    /// Whether a button is held right now. Motion outside the viewport is only reported
    /// while this is set and the tracking mode sends motion.
    pub fn set_any_button_pressed(&mut self, pressed: bool) -> Result<()> {
        self.set(OPT_ANY_BUTTON_PRESSED, &pressed)
    }

    /// Skip motion reports that land on the cell the encoder reported last.
    pub fn set_track_last_cell(&mut self, track: bool) -> Result<()> {
        self.set(OPT_TRACK_LAST_CELL, &track)
    }

    /// Forget the last reported cell.
    pub fn reset(&mut self) {
        // SAFETY: the handle is live.
        unsafe { vtsys::ghostty_mouse_encoder_reset(self.handle.raw()) };
    }

    /// Append the bytes for `event` to `out`.
    ///
    /// Appends nothing when the tracking mode does not report this event.
    pub fn encode(&self, event: &MouseEvent, out: &mut Vec<u8>) -> Result<()> {
        let mut buf = [0_u8; 128];
        let mut written = 0_usize;
        // SAFETY: both handles are live, `buf` is a valid writable slice for this call, and
        // `written` receives the byte count or the required size.
        let result = unsafe {
            vtsys::ghostty_mouse_encoder_encode(
                self.handle.raw(),
                event.raw(),
                buf.as_mut_ptr(),
                buf.len(),
                &mut written,
            )
        };
        check(result)?;
        out.extend_from_slice(&buf[..written]);
        Ok(())
    }

    fn set<T>(&mut self, option: GhosttyMouseEncoderOption, value: &T) -> Result<()> {
        // SAFETY: the handle is live, and `value` points at the type `option` documents;
        // the encoder copies it.
        check(unsafe {
            vtsys::ghostty_mouse_encoder_set(self.handle.raw(), option, ptr::from_ref(value).cast())
        })
    }
}
