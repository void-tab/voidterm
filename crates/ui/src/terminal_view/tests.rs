// No gpui glob here: it would shadow Rust's `#[test]` with GPUI's test macro.
use std::{rc::Rc, time::Duration};

use gpui_kit::point;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, Context, Entity, Focusable, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PlatformInput, Render, SharedString, Size, Window, canvas, div,
    font, px, size,
};

use super::graphics::{ImageCache, ImageFrame, build_images};
use super::metrics::FALLBACK_FAMILY;
use super::paint::{self, paint_frame, scrollbar_thumb};
use super::render::{block_shape, build_frame, cell_under, foreground};
use super::{
    BlockShape, FALLBACK_FONT, Frame, MAX_COMMAND_BLOCK_BYTES, NERD_FAMILY, NERD_FONT,
    NERD_FONT_BOLD, PANE_PADDING, RowCache, SYNC_HOLD_TIMEOUT, TerminalView, background,
    cap_output, input, input_text, links, lock, next_command_output, shell_name, zoom,
};
use vt::{RenderState, Selection, SelectionPoint, Size as TerminalSize, Space};

mod commands;
mod helpers;
mod hyperlinks;
mod images;
mod mouse;
mod panes;
mod rendering;
mod scrolling;
mod search;
mod selection;
mod synchronized;
