//! Base64 for the plugin wire format.
//!
//! Some host methods carry binary payloads as base64 (`process/write`, `terminal/write`).
//! The encoding is standard base64 with padding; the decoder is strict, so a plugin cannot
//! smuggle bytes past a length check with sloppy input.
//!
//! This crate owns the encoding for the workspace: the transfer engine in the `net` crate
//! decodes a payload quad by quad, so it reuses [`decode_quad`] instead of carrying a second
//! decoder.

/// A malformed base64 string.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Base64Error {
    /// The input length is not a multiple of four.
    #[error("base64 length {0} is not a multiple of four")]
    Length(usize),
    /// The input contains a character outside the base64 alphabet.
    #[error("invalid base64 character `{0}`")]
    Character(char),
    /// The padding is misplaced or too long.
    #[error("invalid base64 padding")]
    Padding,
}

/// The base64 alphabet.
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encode bytes as standard base64 with padding.
pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(ALPHABET[(b0 >> 2) as usize] as char);
        out.push(ALPHABET[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Decode standard base64 with padding.
pub fn decode(text: &str) -> Result<Vec<u8>, Base64Error> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err(Base64Error::Length(bytes.len()));
    }
    let (quads, _) = bytes.as_chunks::<4>();
    let mut out = Vec::with_capacity(quads.len() * 3);
    for (index, quad) in quads.iter().enumerate() {
        let (decoded, produced) = decode_quad(quad, index + 1 == quads.len())?;
        out.extend_from_slice(&decoded[..produced]);
    }
    Ok(out)
}

/// Decode one base64 quad into at most three bytes.
///
/// The transfer engine in the `net` crate decodes a payload quad by quad so the decoded bytes
/// never need a second copy of the payload, and `last` marks the final quad because padding
/// is only legal there. The returned count is the number of bytes the quad carries, which is
/// three minus the padding.
pub fn decode_quad(quad: &[u8; 4], last: bool) -> Result<([u8; 3], usize), Base64Error> {
    let mut values = [0u8; 4];
    let mut padding = 0usize;
    for (position, byte) in quad.iter().copied().enumerate() {
        if byte == b'=' {
            if !last || position < 2 {
                return Err(Base64Error::Padding);
            }
            padding += 1;
            values[position] = 0;
        } else {
            if padding > 0 {
                return Err(Base64Error::Padding);
            }
            values[position] = value_of(byte).ok_or(Base64Error::Character(byte as char))?;
        }
    }
    if padding > 2 {
        return Err(Base64Error::Padding);
    }
    let mut out = [0u8; 3];
    out[0] = (values[0] << 2) | (values[1] >> 4);
    out[1] = (values[1] << 4) | (values[2] >> 2);
    out[2] = (values[2] << 6) | values[3];
    Ok((out, 3 - padding))
}

fn value_of(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_bytes() {
        for length in 0..32usize {
            let bytes: Vec<u8> = (0..length).map(|index| index as u8).collect();
            let encoded = encode(&bytes);
            assert_eq!(decode(&encoded).expect("decode"), bytes);
        }
    }

    #[test]
    fn matches_the_known_vectors() {
        assert_eq!(encode(b"f"), "Zg==");
        assert_eq!(encode(b"fo"), "Zm8=");
        assert_eq!(encode(b"foo"), "Zm9v");
        assert_eq!(encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(decode("Zm9vYmFy").expect("decode"), b"foobar");
    }

    #[test]
    fn rejects_malformed_input() {
        assert!(matches!(decode("abc"), Err(Base64Error::Length(3))));
        assert!(matches!(decode("Zm9!"), Err(Base64Error::Character('!'))));
        assert!(matches!(decode("Z==="), Err(Base64Error::Padding)));
        assert!(matches!(decode("=Zm9"), Err(Base64Error::Padding)));
    }
}
