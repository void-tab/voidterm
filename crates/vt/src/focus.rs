//! Focus reporting (mode 1004).
//!
//! Only send these to a program that turned [`Mode::FOCUS_EVENT`](crate::Mode::FOCUS_EVENT)
//! on; the bytes mean nothing to a program that did not ask for them.

// FFI seam: every `unsafe` block below carries a SAFETY comment.
#![allow(unsafe_code)]

use vtsys::{
    GhosttyFocusEvent, GhosttyFocusEvent_GHOSTTY_FOCUS_GAINED as FOCUS_GAINED,
    GhosttyFocusEvent_GHOSTTY_FOCUS_LOST as FOCUS_LOST,
};

use crate::error::{Result, check};

/// Which way the terminal's focus changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Gained,
    Lost,
}

/// Append the focus report for `focus` to `out`: `CSI I` or `CSI O`.
pub fn encode(focus: Focus, out: &mut Vec<u8>) -> Result<()> {
    let event: GhosttyFocusEvent = match focus {
        Focus::Gained => FOCUS_GAINED,
        Focus::Lost => FOCUS_LOST,
    };
    // A report is at most three bytes; the larger buffer only guards against a future format.
    let mut buf = [0_u8; 16];
    let mut written = 0_usize;
    // SAFETY: `buf` is a valid writable slice for this call and `written` receives the
    // count.
    check(unsafe {
        vtsys::ghostty_focus_encode(event, buf.as_mut_ptr(), buf.len(), &mut written)
    })?;
    out.extend_from_slice(&buf[..written]);
    Ok(())
}
