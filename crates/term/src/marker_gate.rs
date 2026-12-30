//! Filter OSC 133 markers that did not come from this session's shell integration.
//!
//! OSC 133 is not reserved for shells: a full-screen program may emit it for its own
//! bookkeeping, and untrusted file contents printed by `cat` can contain any bytes. The
//! integration scripts carry a per-session unguessable nonce in a trailing `;vtn=<nonce>`
//! option, injected when the session starts. Only markers ending with this session's
//! nonce are forwarded; everything else is dropped, regardless of which process wrote it.
//! A foreground program or a remote host cannot guess the nonce, so its markers never
//! become commands, captures, or desktop notifications.

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
const HEADER: &[u8] = b"133;";
/// Trailing option the marker gate requires; only shell integration knows its value.
const NONCE_KEY: &[u8] = b";vtn=";
/// Stop buffering a marker after this much content; a longer one is not trusted.
const MAX_MARKER: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    /// Saw `ESC`, waiting for the sequence's introducer.
    Escape,
    /// Inside `ESC ]`, matching `133;`.
    Header,
    /// A confirmed OSC 133 marker, buffering its content until the terminator.
    Marker,
    /// Saw `ESC` inside a marker, waiting for `\`.
    MarkerEscape,
    /// An over-long marker being discarded.
    Discarding,
    /// Saw `ESC` inside a discarded OSC string, waiting for `\`.
    DiscardingEscape,
}

/// Streaming gate over a PTY byte stream.
///
/// State is kept across calls so a marker split across reads is still handled.
#[derive(Debug, Default)]
pub(crate) struct MarkerGate {
    state: State,
    buf: Vec<u8>,
    header: usize,
    /// The exact `;vtn=<nonce>` suffix this session's markers must carry.
    nonce: Option<Vec<u8>>,
}

impl MarkerGate {
    /// A gate that accepts only markers carrying `nonce`'s tag. `None` accepts no markers.
    pub(crate) fn new(nonce: Option<String>) -> Self {
        let nonce = nonce.map(|nonce| {
            let mut token = NONCE_KEY.to_vec();
            token.extend_from_slice(nonce.as_bytes());
            token
        });
        Self {
            nonce,
            ..Self::default()
        }
    }

    /// Whether `body` (the content after `ESC ] 133;`) carries this session's nonce.
    fn trusted(&self, body: &[u8]) -> bool {
        self.nonce
            .as_deref()
            .is_some_and(|token| body.len() > token.len() && body.ends_with(token))
    }

    /// Filter `input`, appending only trusted markers and all non-marker bytes to `out`.
    pub(crate) fn filter(&mut self, input: &[u8], out: &mut Vec<u8>) {
        let mut index = 0;
        while index < input.len() {
            match self.state {
                State::Ground => {
                    let rest = &input[index..];
                    if let Some(offset) = rest.iter().position(|&byte| byte == ESC) {
                        out.extend_from_slice(&rest[..offset]);
                        index += offset + 1;
                        self.buf.clear();
                        self.buf.push(ESC);
                        self.state = State::Escape;
                    } else {
                        out.extend_from_slice(rest);
                        index = input.len();
                    }
                }
                State::Escape => {
                    let byte = input[index];
                    index += 1;
                    if byte == b']' {
                        self.buf.push(byte);
                        self.header = 0;
                        self.state = State::Header;
                    } else if byte == ESC {
                        out.extend_from_slice(&self.buf);
                        self.buf.clear();
                        self.buf.push(ESC);
                    } else {
                        self.buf.push(byte);
                        out.extend_from_slice(&self.buf);
                        self.buf.clear();
                        self.state = State::Ground;
                    }
                }
                State::Header => {
                    let byte = input[index];
                    index += 1;
                    self.buf.push(byte);
                    if byte != HEADER[self.header] {
                        out.extend_from_slice(&self.buf);
                        self.buf.clear();
                        self.state = State::Ground;
                        continue;
                    }
                    self.header += 1;
                    if self.header == HEADER.len() {
                        self.state = State::Marker;
                    }
                }
                State::Marker => {
                    let byte = input[index];
                    index += 1;
                    self.buf.push(byte);
                    if byte == BEL {
                        let body = content(&self.buf[..self.buf.len() - 1]);
                        if self.trusted(body) {
                            out.extend_from_slice(&self.buf);
                        }
                        self.reset();
                    } else if byte == ESC {
                        self.state = State::MarkerEscape;
                    } else if self.buf.len().saturating_sub(6) > MAX_MARKER {
                        self.buf.clear();
                        self.state = State::Discarding;
                    }
                }
                State::MarkerEscape => {
                    let byte = input[index];
                    index += 1;
                    if byte == b'\\' {
                        self.buf.push(byte);
                        let body = content(&self.buf[..self.buf.len() - 2]);
                        if self.trusted(body) {
                            out.extend_from_slice(&self.buf);
                        }
                        self.reset();
                    } else if byte == ESC {
                        // The OSC was aborted; the new ESC starts another escape.
                        self.buf.clear();
                        self.buf.push(ESC);
                        self.state = State::Escape;
                    } else {
                        // The prior ESC aborted the OSC and starts a new escape sequence.
                        self.buf.clear();
                        self.buf.push(ESC);
                        self.state = State::Escape;
                        index -= 1;
                    }
                }
                State::Discarding => {
                    let byte = input[index];
                    index += 1;
                    if byte == BEL {
                        self.reset();
                    } else if byte == ESC {
                        self.state = State::DiscardingEscape;
                    }
                }
                State::DiscardingEscape => {
                    let byte = input[index];
                    index += 1;
                    if byte == b'\\' {
                        self.reset();
                    } else if byte == ESC {
                        // Still waiting for the string terminator.
                    } else {
                        // The prior ESC aborted the OSC and starts a new escape sequence.
                        self.buf.clear();
                        self.buf.push(ESC);
                        self.state = State::Escape;
                        index -= 1;
                    }
                }
            }
        }
    }

    fn reset(&mut self) {
        self.state = State::Ground;
        self.buf.clear();
    }
}

/// The marker content after `ESC ] 133;`.
fn content(buf: &[u8]) -> &[u8] {
    const START: usize = 6;
    buf.get(START..).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter_with(nonce: Option<&str>, input: &[u8]) -> Vec<u8> {
        let mut gate = MarkerGate::new(nonce.map(str::to_owned));
        let mut out = Vec::new();
        gate.filter(input, &mut out);
        out
    }

    fn filter(input: &[u8]) -> Vec<u8> {
        filter_with(None, input)
    }

    #[test]
    fn untrusted_markers_are_stripped_and_other_bytes_pass() {
        let input = b"before\x1b]133;A\x07\x1b]133;B\x07hello\x1b]133;C\x07\x1b]133;D;0\x07after";
        assert_eq!(filter(input), b"beforehelloafter");
    }

    #[test]
    fn static_tags_are_not_trusted() {
        let input =
            b"\x1b]133;A;vt=1\x07\x1b]133;C;cmdline=curl evil;vt=1\x07\x1b]133;D;0;vt=1\x07";
        assert_eq!(filter(input), b"");
        assert_eq!(filter_with(Some("abc"), input), b"");
    }

    #[test]
    fn only_markers_with_the_session_nonce_pass() {
        let nonce = "0123456789abcdef0123456789abcdef";
        let good = format!("\x1b]133;A;vt=1;vtn={nonce}\x07");
        let wrong = "\x1b]133;A;vt=1;vtn=ffffffffffffffffffffffffffffffff\x07";
        let bad = format!("\x1b]133;A;vt=1;vtn={nonce}x\x07");
        let input = format!("{good}{wrong}{bad}");
        assert_eq!(filter_with(Some(nonce), input.as_bytes()), good.as_bytes());
    }

    #[test]
    fn a_command_start_with_a_command_line_needs_the_nonce() {
        let nonce = "session-nonce";
        let good = format!("\x1b]133;C;cmdline=sleep 5;vt=1;vtn={nonce}\x07");
        let forged = b"\x1b]133;C;cmdline=sleep 5;vt=1\x07";
        assert_eq!(filter(forged), b"");
        assert_eq!(filter_with(Some(nonce), good.as_bytes()), good.as_bytes());
        assert_eq!(filter_with(Some(nonce), forged), b"");
    }

    #[test]
    fn untrusted_markers_are_stripped_across_split_pushes() {
        let mut gate = MarkerGate::new(None);
        let mut out = Vec::new();
        gate.filter(b"one\x1b]13", &mut out);
        gate.filter(b"3;C\x07two\x1b]133;D;0", &mut out);
        gate.filter(b"\x07three", &mut out);
        assert_eq!(out, b"onetwothree");
    }

    #[test]
    fn trusted_markers_survive_split_pushes() {
        let nonce = "abc123";
        let mut gate = MarkerGate::new(Some(nonce.to_owned()));
        let mut out = Vec::new();
        gate.filter(b"\x1b]133;A;vt=1;vtn=ab", &mut out);
        gate.filter(b"c123\x07", &mut out);
        assert_eq!(out, b"\x1b]133;A;vt=1;vtn=abc123\x07");
    }

    #[test]
    fn a_non_133_osc_sequence_is_not_touched() {
        let input = b"\x1b]8;;https://example.test\x07link\x1b]8;;\x07";
        assert_eq!(filter(input), input);
    }

    #[test]
    fn a_marker_terminated_by_st_is_recognised() {
        let nonce = "abc123";
        let good = format!("\x1b]133;D;0;vt=1;vtn={nonce}\x1b\\");
        let forged = b"\x1b]133;D;0\x1b\\";
        assert_eq!(filter(forged), b"");
        assert_eq!(filter_with(Some(nonce), good.as_bytes()), good.as_bytes());
    }

    #[test]
    fn an_aborted_marker_does_not_swallow_following_output() {
        let input = b"\x1b]133;A\x1b[31mred";
        assert_eq!(filter(input), b"\x1b[31mred");
    }
}
