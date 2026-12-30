//! Receive-path normalization driven by a connection's [`WireMode`].
//!
//! Only cooked sessions need work: a socket shell emits a bare `\n` on output, and a VT
//! emulator leaves the cursor in the same column. The normalizer applies the terminal's
//! `ONLCR` rule, turning a lone LF into CRLF while passing CRLF and lone CR through
//! unchanged. The state is per connection and survives chunk boundaries, so a CR and its
//! LF may arrive in different reads.
//!
//! Every other mode is byte-transparent. Recording stores raw bytes and replays them
//! through the same normalizer, so the cast and the live screen agree.

use crate::WireMode;

/// A streaming byte normalizer for one connection.
#[derive(Clone, Debug)]
pub struct Normalizer {
    mode: WireMode,
    prev_was_cr: bool,
}

impl Normalizer {
    /// Create a normalizer for `mode` with fresh stream state.
    pub fn new(mode: WireMode) -> Self {
        Self {
            mode,
            prev_was_cr: false,
        }
    }

    /// Normalize `input`, appending the result to `out`.
    ///
    /// Callers may pass arbitrary chunk boundaries; the CR state carries over.
    pub fn push(&mut self, input: &[u8], out: &mut Vec<u8>) {
        if self.mode != WireMode::Cooked {
            out.extend_from_slice(input);
            return;
        }

        for &byte in input {
            if byte == b'\n' && !self.prev_was_cr {
                out.extend_from_slice(b"\r\n");
            } else {
                out.push(byte);
            }
            self.prev_was_cr = byte == b'\r';
        }
    }

    /// Forget the previous byte, as at the start of a new stream.
    pub fn reset(&mut self) {
        self.prev_was_cr = false;
    }

    /// The mode this normalizer applies.
    pub fn mode(&self) -> WireMode {
        self.mode
    }
}

#[cfg(test)]
mod tests {
    use super::Normalizer;
    use crate::WireMode;

    fn normalize(mode: WireMode, chunks: &[&[u8]]) -> Vec<u8> {
        let mut normalizer = Normalizer::new(mode);
        let mut out = Vec::new();
        for chunk in chunks {
            normalizer.push(chunk, &mut out);
        }
        out
    }

    #[test]
    fn cooked_turns_a_lone_lf_into_crlf() {
        assert_eq!(normalize(WireMode::Cooked, &[b"hello\n"]), b"hello\r\n");
    }

    #[test]
    fn cooked_leaves_crlf_unchanged() {
        assert_eq!(
            normalize(WireMode::Cooked, &[b"one\r\ntwo\r\n"]),
            b"one\r\ntwo\r\n"
        );
    }

    #[test]
    fn cooked_leaves_a_lone_cr_unchanged() {
        assert_eq!(
            normalize(WireMode::Cooked, &[b"10%\r20%\r100%\n"]),
            b"10%\r20%\r100%\r\n"
        );
    }

    #[test]
    fn cr_and_lf_split_across_chunks_pass_as_crlf() {
        assert_eq!(
            normalize(WireMode::Cooked, &[b"a\r", b"\nb\r", b"\n"]),
            b"a\r\nb\r\n"
        );
    }

    #[test]
    fn a_lone_lf_after_a_previous_cr_is_not_doubled() {
        // The first CR was emitted on its own; the next chunk's LF sees prev_was_cr.
        assert_eq!(normalize(WireMode::Cooked, &[b"\r", b"\n"]), b"\r\n");
        // Two CRs then LF: the second CR is the one preceding the LF.
        assert_eq!(normalize(WireMode::Cooked, &[b"\r\r\n"]), b"\r\r\n");
    }

    #[test]
    fn lf_split_across_chunks_is_normalized_once() {
        assert_eq!(
            normalize(WireMode::Cooked, &[b"line", b"\n", b"next"]),
            b"line\r\nnext"
        );
    }

    #[test]
    fn reset_drops_the_previous_cr_state() {
        let mut normalizer = Normalizer::new(WireMode::Cooked);
        let mut out = Vec::new();
        normalizer.push(b"\r", &mut out);
        normalizer.reset();
        normalizer.push(b"\n", &mut out);
        assert_eq!(out, b"\r\r\n");
    }

    #[test]
    fn transparent_modes_pass_bytes_through_unchanged() {
        for mode in [WireMode::RemotePty, WireMode::Raw, WireMode::Binary] {
            assert_eq!(
                normalize(mode, &[b"a\nb\r\nc\r"]),
                b"a\nb\r\nc\r",
                "{mode:?} must not rewrite bytes"
            );
        }
    }
}
