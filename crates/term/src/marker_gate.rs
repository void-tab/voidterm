//! Filter OSC 133 markers that cannot have come from the shell integration.
//!
//! OSC 133 is not reserved for shells: a full-screen program may emit it for its own
//! bookkeeping (omp marks transcript zones with `133;A`/`B`/`C`/`D`). When another
//! program is in the foreground, the terminal's shell is not the one talking, so those
//! markers must not become commands, captures, or desktop notifications.
//!
//! Shell integration markers emitted by this crate carry the `;vt=1` option, and a
//! command-start marker with `cmdline=` is kept even when a short command has already
//! taken the foreground group. Everything else is only trusted while the shell owns the
//! foreground group.

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
const HEADER: &[u8] = b"133;";
const COMMAND_PREFIX: &[u8] = b"C;cmdline=";
const MARKER_TAG: &[u8] = b";vt=1";
/// Stop buffering an unrecognised marker after this much content; our tagged markers
/// carry the tag in their first bytes, so a longer unmarked marker cannot be ours.
const MAX_UNMARKED: usize = 4096;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    /// Saw `ESC`, waiting for the sequence's introducer.
    Escape,
    /// Inside `ESC ]`, matching `133;`.
    Header,
    /// A confirmed OSC 133 marker, buffering its content.
    Marker,
    /// A confirmed marker that is being passed through as it arrives.
    Streaming,
    /// A confirmed marker that is being discarded as it arrives.
    Discarding,
    /// Saw `ESC` inside an OSC string, waiting for `\`.
    ///
    /// `streamed` is true when the marker bytes before the ESC already went to the
    /// output; false when they are still buffered or being discarded.
    OscEscape { streamed: bool },
}

/// Streaming gate over a PTY byte stream.
///
/// State is kept across calls so a marker split across reads is still handled. The gate
/// is idle when it has forwarded everything and is not inside a control sequence; the
/// caller may then bypass it while the shell is foreground.
#[derive(Debug, Default)]
pub(crate) struct MarkerGate {
    state: State,
    buf: Vec<u8>,
    header: usize,
    /// Whether the shell owned the foreground group when this sequence began.
    foreground: bool,
}

impl MarkerGate {
    pub(crate) fn is_idle(&self) -> bool {
        self.state == State::Ground && self.buf.is_empty()
    }

    /// Filter `input`, appending the trusted bytes to `out`.
    ///
    /// `shell_foreground` is whether the shell owns the terminal's foreground process
    /// group when the bytes arrived. Untagged markers are kept only while it is true.
    pub(crate) fn filter(&mut self, input: &[u8], shell_foreground: bool, out: &mut Vec<u8>) {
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
                        self.foreground = shell_foreground;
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
                    if shell_foreground {
                        self.foreground = true;
                    }
                    if byte != HEADER[self.header] {
                        out.extend_from_slice(&self.buf);
                        self.buf.clear();
                        self.state = State::Ground;
                        continue;
                    }
                    self.header += 1;
                    if self.header == HEADER.len() {
                        if self.foreground {
                            out.extend_from_slice(&self.buf);
                            self.buf.clear();
                            self.state = State::Streaming;
                        } else {
                            self.state = State::Marker;
                        }
                    }
                }
                State::Marker => {
                    let byte = input[index];
                    index += 1;
                    self.buf.push(byte);

                    if byte == BEL {
                        let body = content(&self.buf[..self.buf.len() - 1]);
                        if body.ends_with(MARKER_TAG) {
                            out.extend_from_slice(&self.buf);
                        }
                        self.reset();
                    } else if byte == ESC {
                        self.state = State::OscEscape { streamed: false };
                    } else if content(&self.buf).starts_with(COMMAND_PREFIX) {
                        // The shell writes the command-start marker before the child
                        // takes the foreground group; keep it even if it arrives late.
                        out.extend_from_slice(&self.buf);
                        self.buf.clear();
                        self.state = State::Streaming;
                    } else if self.buf.len() > MAX_UNMARKED {
                        self.buf.clear();
                        self.state = State::Discarding;
                    }
                }
                State::Streaming => {
                    let byte = input[index];
                    index += 1;
                    if byte == BEL {
                        out.push(byte);
                        self.reset();
                    } else if byte == ESC {
                        out.push(byte);
                        self.state = State::OscEscape { streamed: true };
                    } else {
                        out.push(byte);
                    }
                }
                State::Discarding => {
                    let byte = input[index];
                    index += 1;
                    if byte == BEL {
                        self.reset();
                    } else if byte == ESC {
                        self.state = State::OscEscape { streamed: false };
                    }
                }
                State::OscEscape { streamed } => {
                    let byte = input[index];
                    index += 1;
                    if byte == b'\\' {
                        if streamed {
                            out.push(byte);
                        } else if !self.buf.is_empty() {
                            self.buf.push(byte);
                            let body = content(&self.buf[..self.buf.len() - 2]);
                            if body.ends_with(MARKER_TAG) {
                                out.extend_from_slice(&self.buf);
                            }
                            self.buf.clear();
                        }
                        self.reset();
                    } else {
                        // The OSC string was aborted by another escape sequence. Keep
                        // the bytes we would have kept, then restart at ground with the
                        // current byte (malformed strings are rare and not markers).
                        if streamed {
                            out.push(byte);
                        } else if !self.buf.is_empty() {
                            let body = content(&self.buf[..self.buf.len()]);
                            if body.ends_with(MARKER_TAG) {
                                out.extend_from_slice(&self.buf);
                            }
                        }
                        self.reset();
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

    fn filter(input: &[u8], shell_foreground: bool) -> Vec<u8> {
        let mut gate = MarkerGate::default();
        let mut out = Vec::new();
        gate.filter(input, shell_foreground, &mut out);
        out
    }

    #[test]
    fn untrusted_markers_are_stripped_and_other_bytes_pass() {
        let input = b"before\x1b]133;A\x07\x1b]133;B\x07hello\x1b]133;C\x07\x1b]133;D;0\x07after";
        let out = filter(input, false);
        assert_eq!(out, b"beforehelloafter");
    }

    #[test]
    fn tagged_markers_are_kept_even_when_the_shell_is_not_foreground() {
        let input = b"\x1b]133;A;vt=1\x07\x1b]133;B;vt=1\x07";
        assert_eq!(filter(input, false), input);
    }

    #[test]
    fn shell_foreground_keeps_unmarked_markers() {
        let input = b"\x1b]133;A\x07prompt\x1b]133;B\x07";
        assert_eq!(filter(input, true), input);
    }

    #[test]
    fn a_command_start_with_a_command_line_survives_a_foreground_job() {
        let input = b"\x1b]133;C;cmdline=sleep 5;vt=1\x07";
        assert_eq!(filter(input, false), input);
    }

    #[test]
    fn untrusted_markers_are_stripped_across_split_pushes() {
        let mut gate = MarkerGate::default();
        let mut out = Vec::new();
        gate.filter(b"one\x1b]13", false, &mut out);
        gate.filter(b"3;C\x07two\x1b]133;D;0", false, &mut out);
        gate.filter(b"\x07three", false, &mut out);
        assert_eq!(out, b"onetwothree");
    }

    #[test]
    fn tagged_markers_survive_split_pushes() {
        let mut gate = MarkerGate::default();
        let mut out = Vec::new();
        gate.filter(b"\x1b]133;A;vt", false, &mut out);
        gate.filter(b"=1\x07", false, &mut out);
        assert_eq!(out, b"\x1b]133;A;vt=1\x07");
    }

    #[test]
    fn a_non_133_osc_sequence_is_not_touched() {
        let input = b"\x1b]8;;https://example.test\x07link\x1b]8;;\x07";
        assert_eq!(filter(input, false), input);
    }

    #[test]
    fn a_marker_terminated_by_st_is_recognised() {
        let input = b"\x1b]133;D;0\x1b\\";
        assert_eq!(filter(input, false), b"");
        assert_eq!(filter(input, true), input);
    }
}
