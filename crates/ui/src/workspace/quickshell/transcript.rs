//! Session transcripts: turning a quickshell's capture into the commands and
//! their output, from the shell's markers or from its text.

/// A line of the session: where it starts, where it ends, what it shows.
struct Line {
    /// Where the line starts in the capture.
    start: usize,
    /// Where the line ends in the capture.
    end: usize,
    /// What the line shows, without the escape codes.
    text: String,
}

/// One command of a marked session: where it is in the capture.
struct Marked {
    /// Where the prompt the command was typed at begins.
    prompt_start: u64,
    /// Where the prompt ends and the shell starts echoing the command.
    prompt_end: u64,
    /// Where the echo ends and the command's output begins.
    echo_end: u64,
    /// Where the command's output ends.
    end: u64,
}

/// Whether the command is the shell's exit: the command that closes it.
///
/// The command that ends the shell is not part of the transcript: neither the
/// prompt it was typed at nor the command itself. The shell is gone; what it
/// was asked to do — leave — is not something the note keeps.
fn closes_the_shell(command: &str) -> bool {
    command.split_whitespace().next() == Some("exit")
}

/// The prompt without the empty line that starts it.
///
/// A shell draws its prompt on a fresh line: the empty line before it
/// belongs to the line that came before, not to the prompt. The prompt itself
/// is kept whole — the status line above the marker says where the command
/// ran.
fn without_the_empty_first_line(region: &[u8]) -> &[u8] {
    let Some(at) = region.iter().position(|byte| *byte == b'\n') else {
        return region;
    };
    // The line before the prompt is empty when the shell only cleared it.
    if !markdown_editor::parse_ansi(&region[..at])
        .text
        .trim()
        .is_empty()
    {
        return region;
    }
    &region[at + 1..]
}

/// The transcript of a session whose shell reports its prompts.
///
/// A shell that marks its prompts with OSC 133 says exactly where each prompt
/// begins and ends, so the transcript can keep the **whole** prompt — the
/// status line above the marker, however many lines it takes — and the
/// command, and the command's output. Nothing is guessed: the prompt is the
/// bytes between the `A` and the `B`, the command is what the shell echoed
/// after it, and the output is what came between the `C` and the `D`.
///
/// Returns `None` when the shell does not mark its prompts: then the caller
/// falls back to reading the text.
fn transcript_from_markers(
    bytes: &[u8],
    markers: &[term::Marker],
    exited: bool,
) -> Option<(Vec<u8>, String)> {
    use term::MarkerKind;
    // The prompt pairs: an `A` and the `B` that closes it.
    let mut prompts: Vec<(u64, u64)> = Vec::new();
    let mut open: Option<u64> = None;
    // The commands: a `C` and the `D` that closes it.
    let mut commands: Vec<(u64, u64)> = Vec::new();
    let mut running: Option<u64> = None;
    for marker in markers {
        match marker.kind {
            MarkerKind::PromptStart => open = Some(marker.end),
            MarkerKind::InputStart => {
                if let Some(start) = open.take() {
                    prompts.push((start, marker.start));
                }
            }
            MarkerKind::OutputStart => running = Some(marker.end),
            MarkerKind::CommandEnd => {
                if let Some(start) = running.take() {
                    commands.push((start, marker.start));
                }
            }
        }
    }
    if commands.is_empty() {
        return None;
    }
    // Every command with the prompt it was typed at.
    let mut entries: Vec<Marked> = Vec::new();
    for (start, end) in commands {
        // The prompt the command was typed at: the last prompt before it.
        let Some((prompt_start, prompt_end)) =
            prompts.iter().rev().find(|(_, to)| *to <= start).copied()
        else {
            continue;
        };
        entries.push(Marked {
            prompt_start,
            prompt_end,
            echo_end: start,
            end,
        });
    }
    if entries.is_empty() {
        return None;
    }
    // The command that closed the shell is not part of the transcript: the
    // prompt it was typed at, and the command itself.
    if exited
        && let Some(last) = entries.last()
        && let Some(echo) = bytes.get(last.prompt_end as usize..last.echo_end as usize)
        && closes_the_shell(&markdown_editor::parse_ansi(echo).text)
    {
        entries.pop();
    }
    if entries.is_empty() {
        return None;
    }
    let mut kept: Vec<u8> = Vec::new();
    for entry in &entries {
        // The prompt, whole; the empty line that starts it is not part of it.
        if let Some(region) = bytes.get(entry.prompt_start as usize..entry.prompt_end as usize) {
            kept.extend_from_slice(without_the_empty_first_line(region));
        }
        for (from, to) in [
            (entry.prompt_end, entry.echo_end),
            (entry.echo_end, entry.end),
        ] {
            if from >= to {
                continue;
            }
            let Some(chunk) = bytes.get(from as usize..to as usize) else {
                continue;
            };
            kept.extend_from_slice(chunk);
        }
    }
    if kept.is_empty() {
        return None;
    }
    let text = markdown_editor::parse_ansi(&kept).text;
    Some((kept, text))
}

/// The session's transcript: the commands and their output.
///
/// The shell's startup text is not part of the transcript, and neither is the
/// shell's own decoration: fish prints a status line above its marker and
/// redraws it, so every prompt is in the capture twice. What the note keeps
/// is what the user ran — the command, and what it said.
///
/// The bytes and the text come from the same lines, so the snippet and the
/// block agree and the block paints in colour.
pub(super) fn transcript(
    bytes: &[u8],
    markers: &[term::Marker],
    prompt: Option<&str>,
    exited: bool,
) -> (Vec<u8>, String) {
    // A shell that marks its prompts says where the prompt ends: the whole
    // prompt is kept, however many lines it takes.
    let (bytes, text) = if let Some(marked) = transcript_from_markers(bytes, markers, exited) {
        marked
    } else {
        transcript_from_text(bytes, prompt, exited)
    };
    trimmed(bytes, text)
}

/// The transcript, trimmed at both ends.
///
/// The note's block starts with the first line of the session and ends with
/// the last: the blank lines around it are the shell's, not the transcript's.
/// The bytes lose the same lines, so the snippet and the block agree and the
/// block paints in colour.
fn trimmed(bytes: Vec<u8>, text: String) -> (Vec<u8>, String) {
    // The blank lines the text starts with: the shell drew them before the
    // first command.
    let blanks = text
        .lines()
        .take_while(|line| line.trim().is_empty())
        .count();
    let mut start = 0;
    for _ in 0..blanks {
        let Some(at) = bytes[start..].iter().position(|byte| *byte == b'\n') else {
            break;
        };
        start += at + 1;
    }
    // The break the shell wrote after the last command.
    let mut end = bytes.len();
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let bytes = bytes[start..end].to_vec();
    let text = markdown_editor::parse_ansi(&bytes).text;
    (bytes, text)
}

/// The transcript of a session whose shell does not mark its prompts.
///
/// The prompt is what tells a command line from output: the shell's own
/// lines — its startup text, the decoration above the prompt — are not part
/// of the transcript, and neither is the command that closed the shell.
fn transcript_from_text(bytes: &[u8], prompt: Option<&str>, exited: bool) -> (Vec<u8>, String) {
    let prompt = prompt.map(str::trim).filter(|prompt| !prompt.is_empty());
    let Some(prompt) = prompt else {
        let text = markdown_editor::parse_ansi(bytes).text;
        return (bytes.to_vec(), text);
    };
    // The lines of the session.
    let mut lines: Vec<Line> = Vec::new();
    let mut start = 0;
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        lines.push(Line {
            start,
            end: start + line.len(),
            text: markdown_editor::parse_ansi(line).text,
        });
        start += line.len();
    }
    // The lines the shell marked with its prompt: the commands the user ran.
    let anchors: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.text.trim_start().starts_with(prompt))
        .map(|(ix, _)| ix)
        .collect();
    if anchors.is_empty() {
        let text = markdown_editor::parse_ansi(bytes).text;
        return (bytes.to_vec(), text);
    }
    // The command the shell shows after its prompt.
    let command = |ix: usize| -> &str {
        let text = lines[ix].text.trim_start();
        text[prompt.len()..].trim()
    };
    // The command that closed the shell is not part of the transcript: the
    // prompt it was typed at, and the command itself.
    let closing = exited
        && anchors
            .last()
            .is_some_and(|ix| closes_the_shell(command(*ix)));
    // The prompt is more than its marker: the shell may print a status line
    // above it, and redraw the lot. The decoration of a prompt is what the
    // previous prompt had too — the same status line, the same blank — and
    // the shell prints it again for every prompt.
    let decoration = |at: usize, previous: usize| -> usize {
        let reference = &lines[..previous];
        let mut start = at;
        while start > previous + 1
            && reference
                .iter()
                .any(|line| line.text.trim() == lines[start - 1].text.trim())
        {
            start -= 1;
        }
        start
    };
    // Where each command's output ends: at the next prompt's decoration.
    let mut ends: Vec<usize> = anchors
        .iter()
        .enumerate()
        .map(|(index, anchor)| match anchors.get(index + 1) {
            Some(next) => decoration(*next, *anchor),
            None => lines.len(),
        })
        .collect();
    // The session may end before the shell printed its next prompt. What
    // follows the last command is then its output and the start of that
    // prompt: the prompt's decoration is what the prompt before it had too.
    let last = anchors.len() - 1;
    {
        let previous = anchors[last.saturating_sub(1)];
        let reference = &lines[..previous];
        let mut start = lines.len();
        while start > anchors[last] + 1
            && reference
                .iter()
                .any(|line| line.text.trim() == lines[start - 1].text.trim())
        {
            start -= 1;
        }
        ends[last] = start;
    }
    // What the note keeps: every command, and what it said.
    let mut kept: Vec<&Line> = Vec::new();
    for (index, anchor) in anchors.iter().copied().enumerate() {
        // The command that closed the session is not part of the transcript.
        if closing && index + 1 == anchors.len() {
            continue;
        }
        // The command, unless it is the shell's empty prompt.
        if !command(anchor).is_empty() {
            kept.push(&lines[anchor]);
        }
        kept.extend(lines[anchor + 1..ends[index]].iter());
    }
    let mut kept_bytes = Vec::new();
    for line in kept {
        kept_bytes.extend_from_slice(&bytes[line.start..line.end]);
    }
    let text = markdown_editor::parse_ansi(&kept_bytes).text;
    (kept_bytes, text)
}
