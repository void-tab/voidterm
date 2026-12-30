//! The raw bytes a program produced, and the commands inside them.
//!
//! A capture is a byte stream, not a picture of the screen: the bytes a command wrote
//! are kept with absolute offsets, so a later phase can slice out the output of one
//! command and replay it anywhere. The terminal drops the bytes it parses, so this is
//! the only place they survive.
//!
//! The window is bounded, but the offsets stay absolute across the drop, so a caller
//! can still tell that the range it wants has fallen out of the window instead of
//! silently reading a different range.
//!
//! The markers follow the window: a marker names a range of bytes, so it is kept
//! only while the window still holds some of those bytes. A session that runs for
//! days therefore holds the markers of its recent output, not of all of it.
//!
//! Command boundaries come from OSC 133 markers, the sequences a shell integration
//! emits around each command: `A` prompt start, `B` input start, `C` output start,
//! `D` command end. The scanner is separate from the terminal parser and runs over the
//! same bytes, so it sees markers the terminal ignores.

/// Most bytes a capture keeps.
///
/// The window is bounded so a program that prints without end cannot grow the capture
/// without limit. Older bytes are dropped; the offsets stay absolute, so a range that
/// has fallen out is recognised as gone.
pub const MAX_CAPTURE_BYTES: usize = 4 * 1024 * 1024;

/// The bytes of one command, as a range in the program's output stream.
///
/// The range is absolute: `start` and `end` count every byte the program ever
/// produced, not only the bytes still held in the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandRange {
    /// Absolute offset of the command's first output byte.
    pub start: u64,
    /// Absolute offset just past the command's last output byte.
    pub end: u64,
}

/// What an OSC 133 marker says about the command stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerKind {
    /// `A`: the shell started drawing a prompt.
    PromptStart,
    /// `B`: the shell started reading the command line.
    InputStart,
    /// `C`: the command's output starts.
    OutputStart,
    /// `D`: the command finished.
    CommandEnd,
}

/// One OSC 133 marker found in the stream.
#[derive(Clone, Copy, Debug)]
pub struct Marker {
    /// What the marker says.
    pub kind: MarkerKind,
    /// Absolute offset of the marker's first byte (the `ESC`).
    pub start: u64,
    /// Absolute offset just past the marker's last byte.
    pub end: u64,
}

/// The OSC number an OSC 133 marker carries.
const OSC_133: &[u8] = b"133";

/// How much OSC content is kept while a marker is being recognised.
///
/// A marker's own bytes are a handful of them; the parameters that may follow can be
/// long, but they are not needed, so the content is dropped once the kind is known.
const MAX_OSC_CONTENT: usize = 64;

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;

/// What the content of an OSC string says about it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Class {
    /// Not enough content yet to tell.
    #[default]
    Undecided,
    /// The string is not an OSC 133 marker.
    Other,
    /// The string is an OSC 133 marker of this kind.
    Marker(MarkerKind),
}

/// Read the kind out of an OSC string's content.
///
/// The content of a marker is its OSC number, the kind, and any parameters after it;
/// only the first two are needed, so a long parameter list does not matter.
fn classify(content: &[u8]) -> Class {
    let mut rest = skip_blanks(content);
    // The OSC number.
    for expected in OSC_133 {
        match rest.first() {
            None => return Class::Undecided,
            Some(found) if found == expected => rest = &rest[1..],
            Some(_) => return Class::Other,
        }
    }
    rest = skip_blanks(rest);
    // The separator between the number and the kind.
    match rest.first() {
        None => return Class::Undecided,
        Some(b';') => rest = &rest[1..],
        Some(_) => return Class::Other,
    }
    rest = skip_blanks(rest);
    let kind = match rest.first() {
        None => return Class::Undecided,
        Some(b'A') => MarkerKind::PromptStart,
        Some(b'B') => MarkerKind::InputStart,
        Some(b'C') => MarkerKind::OutputStart,
        Some(b'D') => MarkerKind::CommandEnd,
        Some(_) => return Class::Other,
    };
    Class::Marker(kind)
}

/// Skip the spaces and tabs in front of an OSC field.
fn skip_blanks(content: &[u8]) -> &[u8] {
    let start = content
        .iter()
        .position(|byte| !matches!(byte, b' ' | b'\t'))
        .unwrap_or(content.len());
    &content[start..]
}

/// Where the scanner is in the byte stream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ScanState {
    /// Between control sequences.
    #[default]
    Ground,
    /// Saw `ESC`, waiting for the sequence's introducer.
    Escape,
    /// Inside an OSC string, collecting its content.
    Osc,
    /// Inside an OSC string, saw `ESC`: the next byte decides whether the string ends
    /// (ST, `ESC \`) or is aborted by a new escape sequence.
    OscEscape,
}

/// The streaming OSC 133 scanner.
///
/// The scanner keeps its state between reads, so a marker split across two reads is
/// still found: the half-seen marker stays in the scanner until the rest arrives.
#[derive(Debug, Default)]
struct Scan {
    state: ScanState,
    /// Absolute offset of the `ESC` that opened the current escape sequence.
    escape_at: u64,
    /// Absolute offset of the `ESC` that opened the current OSC string.
    osc_at: u64,
    /// Content of the current OSC string, up to [`MAX_OSC_CONTENT`] bytes.
    content: Vec<u8>,
    /// What the content collected so far says about the OSC string.
    class: Class,
}

impl Scan {
    /// Feed one byte, and report a marker when the byte completes one.
    fn feed(&mut self, byte: u8, offset: u64) -> Option<Marker> {
        loop {
            match self.state {
                ScanState::Ground => {
                    if byte == ESC {
                        self.escape_at = offset;
                        self.state = ScanState::Escape;
                    }
                    return None;
                }
                ScanState::Escape => {
                    match byte {
                        b']' => {
                            self.osc_at = self.escape_at;
                            self.content.clear();
                            self.class = Class::Undecided;
                            self.state = ScanState::Osc;
                        }
                        // `ESC ESC` starts over with the second escape.
                        ESC => self.escape_at = offset,
                        _ => self.state = ScanState::Ground,
                    }
                    return None;
                }
                ScanState::Osc => {
                    if byte == BEL {
                        self.state = ScanState::Ground;
                        return self.finish(offset + 1);
                    }
                    if byte == ESC {
                        self.escape_at = offset;
                        self.state = ScanState::OscEscape;
                        return None;
                    }
                    // The content is only kept until the kind is known; the parameters
                    // after it are of no use to the scanner.
                    if self.class == Class::Undecided {
                        if self.content.len() < MAX_OSC_CONTENT {
                            self.content.push(byte);
                            self.class = classify(&self.content);
                        } else {
                            // A marker is a handful of bytes, so a string this long is
                            // not one.
                            self.class = Class::Other;
                        }
                    }
                    return None;
                }
                ScanState::OscEscape => {
                    if byte == b'\\' {
                        // ST: the string ends here.
                        self.state = ScanState::Ground;
                        return self.finish(offset + 1);
                    }
                    // The string was aborted: the `ESC` opened a new escape sequence,
                    // so this byte is its introducer rather than ground text.
                    self.state = ScanState::Escape;
                    self.content.clear();
                    self.class = Class::Undecided;
                    continue;
                }
            }
        }
    }

    /// Turn the finished OSC string into a marker, if it is one.
    fn finish(&self, end: u64) -> Option<Marker> {
        let Class::Marker(kind) = self.class else {
            return None;
        };
        Some(Marker {
            kind,
            start: self.osc_at,
            end,
        })
    }
}

/// A bounded window on the raw bytes a program produced, plus the byte ranges of the
/// commands inside it.
#[derive(Debug, Default)]
pub struct Capture {
    /// Retained bytes, oldest first; the window starts at `start`.
    buf: Vec<u8>,
    /// Index in `buf` of the first retained byte.
    start: usize,
    /// Absolute offset of the first retained byte.
    base: u64,
    /// Absolute offset of the next byte the program will produce.
    total: u64,
    /// Where the output of the command in flight starts.
    pending: Option<u64>,
    /// The command that finished last.
    last_command: Option<CommandRange>,
    /// The OSC 133 markers found so far, in order.
    ///
    /// A marker is kept only while the window still holds some of the bytes it
    /// names: the bytes are dropped as the window slides, and a marker whose bytes
    /// are gone goes with them. A marker that only partly falls out of the window
    /// is kept, because part of it is still readable.
    markers: Vec<Marker>,
    /// Index in `markers` of the first marker that still reaches into the window.
    marker_head: usize,
    scan: Scan,
}

impl Capture {
    /// An empty capture.
    pub fn new() -> Capture {
        Capture::default()
    }

    /// Record program output and scan it for OSC 133 command markers.
    ///
    /// The bytes are the program's own: they are stored as produced, before any
    /// terminal parsing, so a range over them is the program's output and not a
    /// re-render of the screen.
    pub fn push(&mut self, bytes: &[u8]) {
        let first = self.total;
        for (index, &byte) in bytes.iter().enumerate() {
            if let Some(marker) = self.scan.feed(byte, first + index as u64) {
                self.apply(marker);
                self.markers.push(marker);
            }
        }
        self.total += bytes.len() as u64;

        self.buf.extend_from_slice(bytes);
        let live = self.buf.len() - self.start;
        if live > MAX_CAPTURE_BYTES {
            let dropped = live - MAX_CAPTURE_BYTES;
            self.start += dropped;
            self.base += dropped as u64;
            // The markers of the bytes that just fell out go with them.
            self.trim_markers();
        }
        // Compact once the dead prefix reaches half the live bytes, so the buffer
        // stays proportional to what is retained and the copy stays amortized.
        if self.start > 0 && self.start * 2 >= self.buf.len() - self.start {
            self.buf.copy_within(self.start.., 0);
            self.buf.truncate(self.buf.len() - self.start);
            self.start = 0;
        }
    }

    /// The absolute offset of the next byte the program will produce.
    pub fn total(&self) -> u64 {
        self.total
    }

    /// The absolute offset of the first retained byte.
    pub fn base(&self) -> u64 {
        self.base
    }

    /// The retained bytes, oldest first.
    pub fn bytes(&self) -> &[u8] {
        &self.buf[self.start..]
    }

    /// The bytes in the absolute range `start..end`, or `None` when that range has
    /// already fallen out of the window.
    pub fn range(&self, start: u64, end: u64) -> Option<&[u8]> {
        if start > end || start < self.base || end > self.total {
            return None;
        }
        let from = (start - self.base) as usize;
        let to = (end - self.base) as usize;
        Some(&self.buf[self.start + from..self.start + to])
    }

    /// The OSC 133 markers the program emitted, in order.
    ///
    /// A shell that reports its prompts marks every one of them: `A` before
    /// the prompt, `B` after it, `C` where the command's output starts and
    /// `D` where it ends. The prompt is exactly the bytes between `A` and
    /// `B`, so a transcript can keep the whole prompt — however many lines it
    /// takes — without guessing where it ends.
    ///
    /// Only the markers whose bytes are still inside the window are listed: the
    /// window holds at most [`MAX_CAPTURE_BYTES`] bytes, so the markers of a long
    /// session are dropped as the bytes they name fall out of it.
    pub fn markers(&self) -> &[Marker] {
        &self.markers[self.marker_head..]
    }

    /// The byte range of the most recently completed command.
    ///
    /// The range covers the bytes the command produced: it starts where the output
    /// started, just past the `C` marker, and ends where the `D` marker begins. The
    /// markers are the shell's bookkeeping rather than the command's output, so they
    /// stay out of the range and the range holds exactly the output between them.
    pub fn last_command(&self) -> Option<CommandRange> {
        self.last_command
    }

    /// Drop the markers whose bytes have fallen out of the window.
    ///
    /// A marker names a range of bytes, and that range stops being readable once
    /// the window has slid past it, so the marker goes with the bytes it names. A
    /// marker that only partly fell out is kept: the part of it that is still
    /// inside the window can still be read.
    ///
    /// The markers are in order, so the ones to drop are at the front: the first
    /// marker that still reaches into the window ends the run of dropped ones.
    fn trim_markers(&mut self) {
        let base = self.base;
        let mut live = self.marker_head;
        while live < self.markers.len() && self.markers[live].end <= base {
            live += 1;
        }
        if live == self.marker_head {
            return;
        }
        self.marker_head = live;
        // Compact once the dead prefix reaches half the live markers, so the list
        // stays proportional to what is retained and the copy stays amortized.
        let head = self.marker_head;
        if head > 0 && head * 2 >= self.markers.len() - head {
            self.markers.drain(..head);
            self.marker_head = 0;
        }
    }

    /// Fold a marker into the command state.
    fn apply(&mut self, marker: Marker) {
        match marker.kind {
            // A prompt or an input line means the previous command is over; whatever
            // was pending did not run.
            MarkerKind::PromptStart | MarkerKind::InputStart => self.pending = None,
            MarkerKind::OutputStart => self.pending = Some(marker.end),
            MarkerKind::CommandEnd => {
                // A `D` without a `C` means no command ran; there is nothing to close.
                if let Some(start) = self.pending.take() {
                    self.last_command = Some(CommandRange {
                        start,
                        end: marker.start,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARKER_A: &[u8] = b"\x1b]133;A\x07";
    const MARKER_C: &[u8] = b"\x1b]133;C\x07";
    const MARKER_D: &[u8] = b"\x1b]133;D;0\x07";

    #[test]
    fn a_marker_split_across_pushes_is_found() {
        let mut capture = Capture::new();
        capture.push(b"\x1b]133;C\x07hel");
        capture.push(b"lo\x1b]133;D;0\x07");

        let range = capture.last_command().expect("command range");
        assert_eq!(capture.range(range.start, range.end), Some(&b"hello"[..]));
        assert_eq!(capture.total(), 23);
    }

    #[test]
    fn a_marker_split_inside_the_escape_is_found() {
        let mut capture = Capture::new();
        capture.push(b"\x1b]13");
        capture.push(b"3;C\x07hello\x1b]133;D;0\x07");

        let range = capture.last_command().expect("command range");
        assert_eq!(capture.range(range.start, range.end), Some(&b"hello"[..]));
    }

    #[test]
    fn a_marker_split_before_the_terminator_is_found() {
        let mut capture = Capture::new();
        capture.push(b"\x1b]133;C");
        capture.push(b"\x07hello");
        capture.push(b"\x1b]133;D;0");
        capture.push(b"\x07");

        let range = capture.last_command().expect("command range");
        assert_eq!(capture.range(range.start, range.end), Some(&b"hello"[..]));
    }

    #[test]
    fn a_command_end_without_a_command_start_is_ignored() {
        let mut capture = Capture::new();
        capture.push(MARKER_D);
        assert!(capture.last_command().is_none());
    }

    #[test]
    fn a_marker_with_parameters_is_found() {
        let mut capture = Capture::new();
        capture.push(b"\x1b]133;C\x07hello\x1b]133;D;0\x07");

        let range = capture.last_command().expect("command range");
        assert_eq!(capture.range(range.start, range.end), Some(&b"hello"[..]));
    }

    #[test]
    fn a_marker_with_a_long_parameter_list_is_found() {
        let mut capture = Capture::new();
        let mut stream = Vec::new();
        stream.extend_from_slice(b"\x1b]133;C\x07hello\x1b]133;D;");
        // A long parameter list must not push the marker out of recognition.
        stream.extend(std::iter::repeat_n(b'7', 500));
        stream.push(b'\x07');
        capture.push(&stream);

        let range = capture.last_command().expect("command range");
        assert_eq!(capture.range(range.start, range.end), Some(&b"hello"[..]));
    }

    #[test]
    fn a_marker_with_blanks_around_its_fields_is_found() {
        let mut capture = Capture::new();
        capture.push(b"\x1b]133 ; C \x07hello\x1b]133 ; D ; 0 \x07");

        let range = capture.last_command().expect("command range");
        assert_eq!(capture.range(range.start, range.end), Some(&b"hello"[..]));
    }

    #[test]
    fn another_osc_number_is_not_a_marker() {
        let mut capture = Capture::new();
        capture.push(b"\x1b]1330;C\x07hello\x1b]133;D;0\x07");

        assert!(capture.last_command().is_none());
    }

    #[test]
    fn a_prompt_marker_resets_the_pending_command() {
        let mut capture = Capture::new();
        capture.push(MARKER_C);
        capture.push(b"\x1b]133;A\x07");
        capture.push(MARKER_D);

        assert!(capture.last_command().is_none());
    }

    #[test]
    fn the_command_range_covers_the_output_between_the_markers() {
        let mut capture = Capture::new();
        let mut stream = Vec::new();
        stream.extend_from_slice(b"before ");
        stream.extend_from_slice(MARKER_C);
        stream.extend_from_slice(b"hello");
        stream.extend_from_slice(MARKER_D);
        stream.extend_from_slice(b" after");
        capture.push(&stream);

        let range = capture.last_command().expect("command range");
        assert_eq!(range.start, 7 + MARKER_C.len() as u64);
        assert_eq!(range.end, 7 + MARKER_C.len() as u64 + 5);
        assert_eq!(capture.range(range.start, range.end), Some(&b"hello"[..]));
    }

    #[test]
    fn the_window_drops_the_oldest_bytes() {
        let mut capture = Capture::new();
        capture.push(&vec![b'x'; MAX_CAPTURE_BYTES]);
        capture.push(b"y");

        assert_eq!(capture.base(), 1);
        assert_eq!(capture.total(), MAX_CAPTURE_BYTES as u64 + 1);
        assert_eq!(capture.bytes().len(), MAX_CAPTURE_BYTES);
        // The dropped byte is gone, so its range cannot be read.
        assert_eq!(capture.range(0, 1), None);
        assert_eq!(
            capture.range(MAX_CAPTURE_BYTES as u64, MAX_CAPTURE_BYTES as u64 + 1),
            Some(&b"y"[..])
        );
    }

    #[test]
    fn the_range_of_bytes_that_were_never_produced_is_none() {
        let mut capture = Capture::new();
        capture.push(b"abc");
        assert_eq!(capture.range(0, 3), Some(&b"abc"[..]));
        assert_eq!(capture.range(0, 4), None);
        assert_eq!(capture.range(3, 1), None);
    }

    #[test]
    fn a_capture_under_the_cap_keeps_every_marker() {
        let mut capture = Capture::new();
        let mut stream = Vec::new();
        for _ in 0..100 {
            stream.extend_from_slice(MARKER_A);
        }
        capture.push(&stream);

        let markers = capture.markers();
        assert_eq!(markers.len(), 100);
        for (index, marker) in markers.iter().enumerate() {
            assert_eq!(marker.kind, MarkerKind::PromptStart);
            assert_eq!(marker.start, index as u64 * MARKER_A.len() as u64);
        }
    }

    #[test]
    fn the_markers_of_the_dropped_bytes_are_dropped() {
        let mut capture = Capture::new();
        // More output than the window holds, with a marker every few bytes.
        let count = MAX_CAPTURE_BYTES / MARKER_A.len() + 8;
        let mut stream = Vec::with_capacity(count * MARKER_A.len());
        for _ in 0..count {
            stream.extend_from_slice(MARKER_A);
        }
        capture.push(&stream);

        // Only the markers whose bytes are still inside the window are left.
        let markers = capture.markers();
        assert_eq!(markers.len(), MAX_CAPTURE_BYTES / MARKER_A.len());
        for marker in markers {
            assert_eq!(marker.kind, MarkerKind::PromptStart);
            assert!(marker.end > capture.base());
        }
        // The markers are in order.
        for pair in markers.windows(2) {
            assert!(pair[0].start < pair[1].start);
        }
    }

    #[test]
    fn a_marker_whose_bytes_are_gone_is_dropped() {
        let mut capture = Capture::new();
        capture.push(MARKER_A);
        capture.push(&vec![b'x'; MAX_CAPTURE_BYTES]);

        assert_eq!(capture.base(), MARKER_A.len() as u64);
        assert!(capture.markers().is_empty());
    }

    #[test]
    fn a_marker_that_straddles_the_window_start_is_kept() {
        let mut capture = Capture::new();
        capture.push(MARKER_A);
        // The window slides into the middle of the marker.
        capture.push(&vec![b'x'; MAX_CAPTURE_BYTES - 4]);

        assert_eq!(capture.base(), 4);
        let markers = capture.markers();
        assert_eq!(markers.len(), 1);
        assert_eq!(markers[0].kind, MarkerKind::PromptStart);
        assert_eq!(markers[0].start, 0);
        assert_eq!(markers[0].end, MARKER_A.len() as u64);
    }
}
