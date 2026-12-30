//! Base64 for the transfer engine.
//!
//! The encoding itself lives in the `plugin` crate, which owns the workspace's base64 wire
//! format. This module only adapts it to the engine: a failure becomes a transfer error, and
//! a payload is decoded quad by quad so the decoded bytes never need a second copy of it.

use super::Failure;

/// Encode bytes as standard base64 with padding.
pub(super) fn base64_encode(bytes: &[u8]) -> String {
    plugin::base64::encode(bytes)
}

/// Decode one base64 quad into at most three bytes.
pub(super) fn decode_quad(quad: &[u8; 4], last: bool) -> Result<([u8; 3], usize), Failure> {
    plugin::base64::decode_quad(quad, last).map_err(|error| Failure::error(failure_text(&error)))
}

/// Decode a base64 payload, skipping any whitespace.
#[cfg(test)]
pub(super) fn base64_decode(bytes: &[u8]) -> Result<Vec<u8>, Failure> {
    let clean: Vec<u8> = bytes
        .iter()
        .copied()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    let text = String::from_utf8(clean).map_err(|_| Failure::error("invalid base64 character"))?;
    plugin::base64::decode(&text).map_err(|error| Failure::error(failure_text(&error)))
}

/// The transfer engine's wording for a base64 failure.
fn failure_text(error: &plugin::base64::Base64Error) -> &'static str {
    match error {
        plugin::base64::Base64Error::Length(_) => "invalid base64 length",
        plugin::base64::Base64Error::Character(_) => "invalid base64 character",
        plugin::base64::Base64Error::Padding => "invalid base64 padding",
    }
}
