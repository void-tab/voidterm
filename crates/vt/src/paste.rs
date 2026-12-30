//! Validating and encoding pasted text.
//!
//! Control characters are filtered, bracketed paste wraps the text when the program
//! enabled mode 2004, and text that could inject commands needs a confirmation
//! first — [`is_safe`] is that test.

// FFI seam: every `unsafe` block below carries a SAFETY comment.
#![allow(unsafe_code)]

use std::os::raw::c_char;

use vtsys::GhosttyResult_GHOSTTY_OUT_OF_SPACE;

use crate::error::{Result, check};

/// The most the encoder adds to the text: the bracketed-paste start and end markers.
const FRAMING_BYTES: usize = 12;

/// Whether `text` can be pasted without a confirmation.
///
/// The check is conservative and ignores terminal state: text is unsafe when it contains a
/// newline, a carriage return, or the bracketed-paste terminator, because a program that
/// does not handle bracketed paste would run each line as a command.
#[must_use]
pub fn is_safe(text: &str) -> bool {
    // SAFETY: the pointer and length describe `text`'s bytes, which the library only reads.
    unsafe { vtsys::ghostty_paste_is_safe(text.as_ptr().cast::<c_char>(), text.len()) }
}

/// Append the bytes for pasting `text` to `out`.
///
/// Control bytes that could inject commands become spaces. Newlines become carriage
/// returns, which submit a line in a terminal without bracketed paste — that is why
/// [`is_safe`] gates multi-line text. With `bracketed`, the text is wrapped in
/// `ESC[200~` … `ESC[201~` instead, and newlines stay newlines.
pub fn encode(text: &str, bracketed: bool, out: &mut Vec<u8>) -> Result<()> {
    // The encoder rewrites the data in place, so it gets a copy.
    let mut data = text.as_bytes().to_vec();
    let mut buf = vec![0_u8; data.len() + FRAMING_BYTES];
    let mut written = 0_usize;

    // SAFETY: `data` is a valid writable buffer of `data.len()` bytes and `buf` of
    // `buf.len()`; `written` receives the count or the required size.
    let result = unsafe {
        vtsys::ghostty_paste_encode(
            data.as_mut_ptr().cast::<c_char>(),
            data.len(),
            bracketed,
            buf.as_mut_ptr(),
            buf.len(),
            &mut written,
        )
    };
    if result == GhosttyResult_GHOSTTY_OUT_OF_SPACE {
        // `data` is already sanitized, and re-encoding sanitized data yields the same bytes.
        buf.resize(written, 0);
        // SAFETY: as above, with a buffer of the size the library asked for.
        check(unsafe {
            vtsys::ghostty_paste_encode(
                data.as_mut_ptr().cast::<c_char>(),
                data.len(),
                bracketed,
                buf.as_mut_ptr(),
                buf.len(),
                &mut written,
            )
        })?;
    } else {
        check(result)?;
    }

    out.extend_from_slice(&buf[..written]);
    Ok(())
}
