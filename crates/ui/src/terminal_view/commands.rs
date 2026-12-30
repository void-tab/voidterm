//! The commands a shell runs, as OSC 133 markers delimit them: the blocks the pane
//! keeps in memory and the command line the shell is reading.

use super::*;

/// A command the shell ran to completion, as the terminal captured it.
///
/// The block keeps the command line, the exit code the shell reported, and the exact
/// bytes the command wrote (between OSC 133 `C` and `D`). A block lives in memory only:
/// an unrecorded terminal writes nothing to disk, and the ring is bounded.
#[derive(Clone, Debug)]
pub struct CommandBlock {
    /// The command line the shell ran.
    pub command: String,
    /// The exit status the shell reported, when it reported one.
    pub exit_code: Option<i32>,
    /// The output bytes as the command produced them (ANSI and controls included).
    pub output: Vec<u8>,
    /// The output as plain text.
    pub plain: String,
    /// How long the command ran, when the terminal observed both ends.
    pub duration: Option<Duration>,
    /// The output was longer than the block cap and was cut.
    pub truncated: bool,
}

/// A command that started and has not finished yet.
pub(super) struct PendingCommand {
    pub(super) command: String,
    pub(super) started: Instant,
}

/// Read the next completed command's output range from a capture's markers.
///
/// `cursor` walks the marker list once across calls; `output_start` remembers the last
/// `C` marker until its matching `D` closes it. Returns `None` when no completed command
/// follows the cursor yet.
pub(super) fn next_command_output(
    capture: &term::Capture,
    cursor: &mut u64,
    output_start: &mut Option<u64>,
) -> Option<Vec<u8>> {
    let since = *cursor;
    for marker in capture.markers().iter().filter(|marker| marker.end > since) {
        *cursor = (*cursor).max(marker.end);
        match marker.kind {
            MarkerKind::OutputStart => {
                *output_start = Some(marker.end);
            }
            MarkerKind::PromptStart | MarkerKind::InputStart => {
                *output_start = None;
            }
            MarkerKind::CommandEnd => {
                let Some(start) = output_start.take() else {
                    continue;
                };
                return Some(
                    capture
                        .range(start, marker.start)
                        .map(<[u8]>::to_vec)
                        .unwrap_or_default(),
                );
            }
        }
    }
    None
}

/// Keep at most [`MAX_COMMAND_BLOCK_BYTES`] of a command's output.
///
/// A cut lands on a line boundary when there is one in the second half, so the block
/// stays readable instead of ending in half an escape sequence.
pub(super) fn cap_output(mut bytes: Vec<u8>) -> (Vec<u8>, bool) {
    if bytes.len() <= MAX_COMMAND_BLOCK_BYTES {
        return (bytes, false);
    }
    bytes.truncate(MAX_COMMAND_BLOCK_BYTES);
    if let Some(line) = bytes.iter().rposition(|&byte| byte == b'\n')
        && line > MAX_COMMAND_BLOCK_BYTES / 2
    {
        bytes.truncate(line + 1);
    }
    (bytes, true)
}

/// The longest command line the watcher reports; a paste is not a command to resolve.
const MAX_INPUT_CHARS: usize = 4096;

/// The text from an input anchor to the cursor, when the cursor is still inside that
/// line. Selection text joins soft-wrapped rows and trims each line's tail.
pub(super) fn input_text(terminal: &vt::Terminal, anchor: SelectionPoint) -> Option<String> {
    let cursor = terminal.cursor_point().ok()?;
    if cursor.space != anchor.space
        || cursor.y < anchor.y
        || (cursor.y == anchor.y && cursor.x < anchor.x)
    {
        return None;
    }
    let text = terminal
        .selection_text(Selection::new(anchor, cursor))
        .ok()?;
    let text = text.trim_end();
    Some(if text.chars().count() > MAX_INPUT_CHARS {
        text.chars().take(MAX_INPUT_CHARS).collect()
    } else {
        text.to_owned()
    })
}

/// The shell's command line, while it is reading one.
pub(super) struct CommandInput {
    /// Where the shell began reading the line: the cursor at OSC 133 `B`.
    pub(super) anchor: SelectionPoint,
    /// The text last reported, so an unchanged line emits nothing.
    pub(super) line: String,
}
