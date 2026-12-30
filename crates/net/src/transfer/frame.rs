use super::*;

pub(super) use plugin::hash::hex;

pub(super) fn read_frame(
    io: &mut impl TransferIo,
    nonce: &str,
    cap: usize,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, Failure> {
    let begin = format!("__VT_BEGIN_{nonce}__");
    let end = format!("__VT_END_{nonce}__");
    let mut buffer = Vec::new();
    // `scanned` is the start of the first line not yet checked. New bytes are searched only
    // once, starting at `old_len`, so a long newline-free payload stays O(n).
    let mut scanned = 0usize;
    let mut pending_begin: Option<(usize, usize)> = None;
    loop {
        check_cancel(cancel)?;
        let chunk = match io.read(READ_TIMEOUT) {
            Ok(chunk) => chunk,
            Err(error) => {
                check_cancel(cancel)?;
                return Err(net_failure(error));
            }
        };
        if chunk.is_empty() {
            check_cancel(cancel)?;
            return Err(Failure::error(
                "transfer timed out waiting for the END marker",
            ));
        }
        let old_len = buffer.len();
        buffer.extend_from_slice(&chunk);
        if buffer.len() > cap {
            return Err(Failure::error(format!(
                "transfer output exceeded the {cap} byte limit"
            )));
        }

        let mut last_end: Option<(usize, usize)> = None;
        let mut begin_at_end: Option<(usize, usize)> = None;
        // Only the newly appended bytes can contain new newlines. A complete line may start
        // in an earlier chunk (`scanned`), but its terminator lies at or after `old_len`.
        let mut search_from = old_len.max(scanned);
        while let Some(offset) = buffer[search_from..].iter().position(|byte| *byte == b'\n') {
            let newline = search_from + offset;
            let content_end = if newline > scanned && buffer[newline - 1] == b'\r' {
                newline - 1
            } else {
                newline
            };
            let line = &buffer[scanned..content_end];
            if line == begin.as_bytes() {
                pending_begin = Some((scanned, newline + 1));
            } else if line == end.as_bytes() {
                last_end = Some((scanned, newline + 1));
                begin_at_end = pending_begin;
            }
            scanned = newline + 1;
            search_from = scanned;
        }
        // The final line may not have its newline yet. Compare only its length against the
        // END marker (constant work) instead of rescanning an arbitrary partial line.
        if scanned < buffer.len() {
            let content_end = if buffer[buffer.len() - 1] == b'\r' {
                buffer.len() - 1
            } else {
                buffer.len()
            };
            if content_end.saturating_sub(scanned) == end.len()
                && &buffer[scanned..content_end] == end.as_bytes()
            {
                last_end = Some((scanned, buffer.len()));
                begin_at_end = pending_begin;
            }
        }

        let Some((end_start, _)) = last_end else {
            continue;
        };
        let Some((_, data_start)) = begin_at_end else {
            return Err(Failure::error("BEGIN marker not found before END marker"));
        };
        return Ok(buffer[data_start..end_start].to_vec());
    }
}
/// Line-anchored marker search.
///
/// Returns `(line_start, after_line)` for every line whose content (without a trailing `\r`) is
/// exactly `marker`. `after_line` is the index of the first byte after the line's newline, or the
/// buffer length when the marker ends the buffer.
#[cfg(test)]
pub(super) fn marker_lines(buffer: &[u8], marker: &[u8]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut line_start = 0usize;
    loop {
        let line_end = buffer[line_start..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|offset| line_start + offset);
        let content_end = match line_end {
            Some(index) => {
                if index > line_start && buffer[index - 1] == b'\r' {
                    index - 1
                } else {
                    index
                }
            }
            None => {
                if buffer.len() > line_start && buffer[buffer.len() - 1] == b'\r' {
                    buffer.len() - 1
                } else {
                    buffer.len()
                }
            }
        };
        if &buffer[line_start..content_end] == marker {
            let after = line_end.map(|index| index + 1).unwrap_or(buffer.len());
            found.push((line_start, after));
        }
        match line_end {
            Some(index) => line_start = index + 1,
            None => break,
        }
        if line_start > buffer.len() {
            break;
        }
    }
    found
}

pub(super) fn parse_sha256(payload: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(payload);
    for token in text.split(|c: char| c.is_ascii_whitespace()) {
        if token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Some(token.to_ascii_lowercase());
        }
    }
    None
}

pub(super) fn shell_quote(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for part in value.split('\'') {
        if quoted.len() > 1 {
            quoted.push_str("'\\''");
        }
        quoted.push_str(part);
    }
    quoted.push('\'');
    quoted
}
