//! ANSI snippets rendered inside a code block.
//!
//! A space can keep the raw, colour-bearing form of a command's output in
//! `.voidterm/snippets/<id>` and the plain text in the Markdown fence:
//!
//! ````md
//! ```sh 01J8Z6Q3M2X4C9V7B1N0R5T8YD
//! ...plain text...
//! ```
//! ````
//!
//! The fence's info string after the language is the snippet id. The editor
//! looks the file up through the host's [`SnippetResolver`] and paints the
//! code block with the snippet's styles.
//!
//! The parser understands SGR (colours and attributes), carriage return,
//! backspace, tabs, and erase-in-line. Full-screen cursor addressing and
//! scroll regions are not interpreted: a capture that relies on them renders
//! as the text it wrote, not as the final screen.
//!
//! The block's text is the snippet's text as it was captured, and the user
//! may edit it. The two are aligned before the block is painted: the text
//! they share keeps the snippet's styles, text the user added takes the
//! style of the place it was added, and text they removed takes none. The
//! plain fallback is the contract; when the block's text is no longer the
//! snippet's, the editor keeps the normal code block.
//!
//! [`SnippetResolver`]: crate::BlockEditor::snippet_source

use std::ops::Range;

use gpui::{
    FontStyle, FontWeight, HighlightStyle, Hsla, StrikethroughStyle, UnderlineStyle, px, rgb,
};

/// One ANSI colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnsiColor {
    /// The terminal's default. The editor inherits the code block's colours.
    #[default]
    Default,
    /// A palette index: 0–15 are the system colours, 16–231 the 6×6×6 cube,
    /// 232–255 the grayscale ramp.
    Indexed(u8),
    /// A direct colour.
    Rgb(u8, u8, u8),
}

/// The attributes in effect for one run of text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnsiStyle {
    pub fg: AnsiColor,
    pub bg: AnsiColor,
    pub bold: bool,
    pub faint: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub inverse: bool,
}

/// A styled run over [`AnsiText::text`], in UTF-8 bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnsiRun {
    pub range: Range<usize>,
    pub style: AnsiStyle,
}

/// Plain text plus the styles a terminal would paint it with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnsiText {
    pub text: String,
    pub runs: Vec<AnsiRun>,
}

#[derive(Clone, Copy)]
struct Cell {
    ch: char,
    style: AnsiStyle,
}

/// Parse a snippet's bytes into plain text and style runs.
pub fn parse_ansi(bytes: &[u8]) -> AnsiText {
    parse_ansi_str(&String::from_utf8_lossy(bytes))
}

/// Parse a snippet's text into plain text and style runs.
pub fn parse_ansi_str(input: &str) -> AnsiText {
    let chars: Vec<char> = input.chars().collect();
    let mut lines: Vec<Vec<Cell>> = Vec::new();
    let mut line: Vec<Cell> = Vec::new();
    let mut col = 0usize;
    let mut style = AnsiStyle::default();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\x1b' {
            i += 1;
            let Some(&kind) = chars.get(i) else { break };
            match kind {
                '[' => {
                    i += 1;
                    let start = i;
                    while i < chars.len() && !('\u{40}'..='\u{7e}').contains(&chars[i]) {
                        i += 1;
                    }
                    let Some(&final_byte) = chars.get(i) else {
                        break;
                    };
                    let params: String = chars[start..i].iter().collect();
                    i += 1;
                    match final_byte {
                        'm' => apply_sgr(&mut style, &params),
                        'K' => erase_line(&mut line, col, &params),
                        'C' => {
                            col = col.saturating_add(parameter(&params, 0, 1));
                        }
                        'D' => {
                            col = col.saturating_sub(parameter(&params, 0, 1));
                        }
                        'G' => {
                            col = parameter(&params, 0, 1).saturating_sub(1);
                        }
                        'J' | 'A' | 'B' | 'E' | 'F' | 'H' | 'f' | 'S' | 'T' | 'd' | 'h' | 'l' => {
                            // Screen and mode operations are not reproduced.
                        }
                        _ => {}
                    }
                }
                ']' | 'P' | '^' | '_' => {
                    // OSC/DCS/PM/APC: skip to BEL or ST.
                    i += 1;
                    while i < chars.len() {
                        match chars[i] {
                            '\x07' => {
                                i += 1;
                                break;
                            }
                            '\x1b' if chars.get(i + 1) == Some(&'\\') => {
                                i += 2;
                                break;
                            }
                            _ => i += 1,
                        }
                    }
                }
                // Charset designators and other two-byte escapes.
                '(' | ')' | '*' | '+' | '-' | '.' | '/' | '#' | '%' => i += 2,
                _ => i += 1,
            }
            continue;
        }

        match ch {
            '\n' => {
                lines.push(std::mem::take(&mut line));
                col = 0;
            }
            '\r' => col = 0,
            '\x08' => col = col.saturating_sub(1),
            '\t' => {
                let next = (col / 8 + 1) * 8;
                while col < next {
                    put(&mut line, col, ' ', style);
                    col += 1;
                }
            }
            ch if (ch as u32) < 0x20 || ch == '\x7f' => {}
            ch => {
                put(&mut line, col, ch, style);
                col += 1;
            }
        }
        i += 1;
    }
    lines.push(line);

    // A trailing newline is a line break in the source, not an empty code
    // line; the Markdown fence does not carry it.
    while lines.last().is_some_and(Vec::is_empty) {
        lines.pop();
    }

    let mut text = String::new();
    let mut runs: Vec<AnsiRun> = Vec::new();
    for (ix, cells) in lines.iter().enumerate() {
        if ix > 0 {
            text.push('\n');
        }
        let end = cells
            .iter()
            .rposition(|cell| cell.ch != ' ' || cell.style != AnsiStyle::default())
            .map_or(0, |last| last + 1);
        for cell in &cells[..end] {
            let start = text.len();
            text.push(cell.ch);
            push_run(&mut runs, start..text.len(), cell.style);
        }
    }
    AnsiText { text, runs }
}

fn put(line: &mut Vec<Cell>, col: usize, ch: char, style: AnsiStyle) {
    if line.len() < col {
        line.resize(
            col,
            Cell {
                ch: ' ',
                style: AnsiStyle::default(),
            },
        );
    }
    let cell = Cell { ch, style };
    if col < line.len() {
        line[col] = cell;
    } else {
        line.push(cell);
    }
}

fn push_run(runs: &mut Vec<AnsiRun>, range: Range<usize>, style: AnsiStyle) {
    if range.is_empty() {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.style == style
        && last.range.end == range.start
    {
        last.range.end = range.end;
        return;
    }
    runs.push(AnsiRun { range, style });
}

fn erase_line(line: &mut Vec<Cell>, col: usize, params: &str) {
    match parameter(params, 0, 0) {
        // Cursor to end.
        0 => line.truncate(col),
        // Start to cursor.
        1 => {
            let end = col.min(line.len());
            for cell in &mut line[..end] {
                *cell = Cell {
                    ch: ' ',
                    style: AnsiStyle::default(),
                };
            }
        }
        // The whole line.
        2 => line.clear(),
        _ => {}
    }
}

fn parameter(params: &str, index: usize, default: usize) -> usize {
    params
        .split(';')
        .nth(index)
        .and_then(|part| part.parse().ok())
        .unwrap_or(default)
}

fn apply_sgr(style: &mut AnsiStyle, params: &str) {
    let mut parts = params
        .split(';')
        .map(|part| part.parse::<u16>().unwrap_or(0));
    while let Some(code) = parts.next() {
        match code {
            0 => *style = AnsiStyle::default(),
            1 => style.bold = true,
            2 => style.faint = true,
            3 => style.italic = true,
            4 => style.underline = true,
            7 => style.inverse = true,
            9 => style.strikethrough = true,
            21 | 22 => {
                style.bold = false;
                style.faint = false;
            }
            23 => style.italic = false,
            24 => style.underline = false,
            27 => style.inverse = false,
            29 => style.strikethrough = false,
            30..=37 => style.fg = AnsiColor::Indexed((code - 30) as u8),
            38 => {
                if let Some(color) = extended_color(&mut parts) {
                    style.fg = color;
                }
            }
            39 => style.fg = AnsiColor::Default,
            40..=47 => style.bg = AnsiColor::Indexed((code - 40) as u8),
            48 => {
                if let Some(color) = extended_color(&mut parts) {
                    style.bg = color;
                }
            }
            49 => style.bg = AnsiColor::Default,
            // Underline colour (58/59) is not part of the code-block style.
            58 => {
                let _ = extended_color(&mut parts);
            }
            59 => {}
            90..=97 => style.fg = AnsiColor::Indexed((code - 90 + 8) as u8),
            100..=107 => style.bg = AnsiColor::Indexed((code - 100 + 8) as u8),
            // Blink, conceal, overline and the rest have no code-block meaning.
            _ => {}
        }
    }
}

fn extended_color(parts: &mut impl Iterator<Item = u16>) -> Option<AnsiColor> {
    match parts.next()? {
        5 => Some(AnsiColor::Indexed(parts.next()?.min(255) as u8)),
        2 => {
            let r = parts.next()?;
            let g = parts.next()?;
            let b = parts.next()?;
            Some(AnsiColor::Rgb(r as u8, g as u8, b as u8))
        }
        _ => None,
    }
}

/// The 16 system colours, close to the xterm/VSCode dark palette.
const SYSTEM: [u32; 16] = [
    0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5, 0x666666,
    0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
];

/// Map the snippet's styles onto the block's text.
///
/// The block's text is the snippet's text as it was captured, edited: the
/// text the two share keeps the snippet's styles, text the user added takes
/// the style of the place it was added, and text they removed takes none.
/// The styles are empty when the block's text is no longer the snippet's
/// text — the plain code block is the fallback.
pub(crate) fn highlight_runs_aligned(
    snippet: &AnsiText,
    code: &str,
    default_fg: Hsla,
    default_bg: Hsla,
) -> Vec<(Range<usize>, HighlightStyle)> {
    aligned_styles(snippet, code)
        .into_iter()
        .map(|(range, style)| (range, highlight_style(style, default_fg, default_bg)))
        .collect()
}

/// The styles of `code` as the snippet paints them.
///
/// The block's text is the snippet's text as it was captured, edited: the
/// text they share keeps the snippet's styles, text the user added takes
/// the style of the place it was added, and text they removed takes none.
/// The styles are empty when the block's text is no longer the snippet's
/// text — the plain code block is the fallback.
pub(crate) fn aligned_styles(snippet: &AnsiText, code: &str) -> Vec<(Range<usize>, AnsiStyle)> {
    if code.is_empty() {
        return Vec::new();
    }
    if snippet.text == code {
        return snippet
            .runs
            .iter()
            .map(|run| (run.range.clone(), run.style))
            .collect();
    }
    let pieces = crate::align::align(&snippet.text, code);
    // The snippet paints the block only while enough of the block is still
    // the snippet's own text. Below that the block is something else, and
    // the plain code block is the fallback.
    let shared: usize = pieces
        .iter()
        .filter_map(|piece| match piece {
            crate::align::Piece::Shared { text, .. } => Some(text.len()),
            crate::align::Piece::Added { .. } => None,
        })
        .sum();
    if shared * 2 < code.len() {
        return Vec::new();
    }
    let mut styles: Vec<(Range<usize>, AnsiStyle)> = Vec::new();
    for piece in pieces {
        match piece {
            crate::align::Piece::Shared { text, source } => {
                for (part, style) in styles_of(snippet, &source) {
                    styles.push((shift(&text, &source, &part), style));
                }
            }
            crate::align::Piece::Added { text, at } => {
                styles.push((text, inherited(snippet, at)));
            }
        }
    }
    merge(styles)
}

/// The runs over `range` of a styled text.
///
/// A range the runs do not cover is unstyled.
pub(crate) fn runs_over(
    styles: &[(Range<usize>, AnsiStyle)],
    range: &Range<usize>,
) -> Vec<AnsiRun> {
    let mut runs = Vec::new();
    for (part, style) in styles {
        let start = part.start.max(range.start);
        let end = part.end.min(range.end);
        if start < end {
            runs.push(AnsiRun {
                range: start..end,
                style: *style,
            });
        }
    }
    runs
}

/// The styled text a block holds after a styled paste.
///
/// The text around the paste keeps the styles it had, and the pasted text
/// takes the styles it was copied with: `runs` are the styles over
/// `pasted`, and `range` is the part of `text` the paste replaces.
pub(crate) fn merge_paste(
    text: &str,
    styles: &[(Range<usize>, AnsiStyle)],
    range: Range<usize>,
    pasted: &str,
    runs: &[AnsiRun],
) -> AnsiText {
    let mut merged = String::with_capacity(text.len() + pasted.len());
    merged.push_str(&text[..range.start]);
    merged.push_str(pasted);
    merged.push_str(&text[range.end..]);

    // The text after the paste moves by the difference in length.
    let shift = pasted.len() as isize - (range.end - range.start) as isize;
    let mut out: Vec<AnsiRun> = Vec::with_capacity(styles.len() + runs.len());
    for (part, style) in styles {
        if part.end <= range.start {
            out.push(AnsiRun {
                range: part.clone(),
                style: *style,
            });
        } else if part.start >= range.end {
            out.push(AnsiRun {
                range: shifted(part.clone(), shift),
                style: *style,
            });
        } else {
            // The run covers the replaced text: what is outside it stays.
            if part.start < range.start {
                out.push(AnsiRun {
                    range: part.start..range.start,
                    style: *style,
                });
            }
            if part.end > range.end {
                out.push(AnsiRun {
                    range: shifted(range.end..part.end, shift),
                    style: *style,
                });
            }
        }
    }
    for run in runs {
        out.push(AnsiRun {
            range: run.range.start + range.start..run.range.end + range.start,
            style: run.style,
        });
    }
    out.sort_by_key(|run| run.range.start);
    let runs = merge(out.into_iter().map(|run| (run.range, run.style)).collect())
        .into_iter()
        .map(|(range, style)| AnsiRun { range, style })
        .collect();
    AnsiText { text: merged, runs }
}

/// Move a range by a length difference.
fn shifted(range: Range<usize>, shift: isize) -> Range<usize> {
    let start = (range.start as isize + shift) as usize;
    let end = (range.end as isize + shift) as usize;
    start..end
}

/// Encode styled text as the ANSI bytes a snippet file holds.
///
/// The bytes parse back to the same text and styles: the encoder writes the
/// SGR sequences the parser reads.
pub fn encode_ansi(ansi: &AnsiText) -> Vec<u8> {
    let mut runs: Vec<&AnsiRun> = ansi.runs.iter().collect();
    runs.sort_by_key(|run| run.range.start);
    let mut out = Vec::with_capacity(ansi.text.len() + 32);
    let mut style = AnsiStyle::default();
    let mut at = 0usize;
    for run in runs {
        let start = run.range.start.clamp(at, ansi.text.len());
        let end = run.range.end.clamp(start, ansi.text.len());
        if start > at {
            out.extend_from_slice(&ansi.text.as_bytes()[at..start]);
        }
        if run.style != style {
            out.extend_from_slice(sgr(run.style).as_bytes());
            style = run.style;
        }
        out.extend_from_slice(&ansi.text.as_bytes()[start..end]);
        at = end;
    }
    if at < ansi.text.len() {
        out.extend_from_slice(&ansi.text.as_bytes()[at..]);
    }
    // The styles end here: what follows the snippet is unstyled.
    out.extend_from_slice(b"\x1b[0m");
    out
}

/// The SGR sequence that sets a style.
///
/// The sequence resets first and then sets what the style holds, so it
/// never depends on what came before it.
fn sgr(style: AnsiStyle) -> String {
    let mut codes: Vec<String> = vec!["0".to_string()];
    if style.bold {
        codes.push("1".to_string());
    }
    if style.faint {
        codes.push("2".to_string());
    }
    if style.italic {
        codes.push("3".to_string());
    }
    if style.underline {
        codes.push("4".to_string());
    }
    if style.inverse {
        codes.push("7".to_string());
    }
    if style.strikethrough {
        codes.push("9".to_string());
    }
    match style.fg {
        AnsiColor::Default => {}
        AnsiColor::Indexed(index) if index < 8 => codes.push((30 + index).to_string()),
        AnsiColor::Indexed(index) if index < 16 => codes.push((90 + index - 8).to_string()),
        AnsiColor::Indexed(index) => codes.push(format!("38;5;{index}")),
        AnsiColor::Rgb(red, green, blue) => codes.push(format!("38;2;{red};{green};{blue}")),
    }
    match style.bg {
        AnsiColor::Default => {}
        AnsiColor::Indexed(index) if index < 8 => codes.push((40 + index).to_string()),
        AnsiColor::Indexed(index) if index < 16 => codes.push((100 + index - 8).to_string()),
        AnsiColor::Indexed(index) => codes.push(format!("48;5;{index}")),
        AnsiColor::Rgb(red, green, blue) => codes.push(format!("48;2;{red};{green};{blue}")),
    }
    format!("\x1b[{}m", codes.join(";"))
}

/// The renderer's style for one ANSI style.
fn highlight_style(style: AnsiStyle, default_fg: Hsla, default_bg: Hsla) -> HighlightStyle {
    let bold = style.bold;
    let fg = fg_color(style, bold);
    let bg = color(style.bg);
    let (color, background) = if style.inverse {
        (bg.or(Some(default_bg)), fg.or(Some(default_fg)))
    } else {
        (fg, bg)
    };
    // A decoration needs a colour of its own: the text's colour, or the
    // code block's when the text inherits its foreground.
    let decoration = color.unwrap_or(default_fg);
    HighlightStyle {
        color,
        background_color: background,
        font_weight: bold.then_some(FontWeight::BOLD),
        font_style: style.italic.then_some(FontStyle::Italic),
        // A decoration with no thickness draws nothing: the terminal's rule
        // is one pixel, and the terminal view draws the same.
        underline: style.underline.then(|| UnderlineStyle {
            thickness: px(1.),
            color: Some(decoration),
            wavy: false,
        }),
        strikethrough: style.strikethrough.then(|| StrikethroughStyle {
            thickness: px(1.),
            color: Some(decoration),
        }),
        fade_out: style.faint.then_some(0.55),
    }
}

/// The snippet's styles over a range of its text.
///
/// The runs are the snippet's own; a range they do not cover is unstyled.
fn styles_of(snippet: &AnsiText, range: &Range<usize>) -> Vec<(Range<usize>, AnsiStyle)> {
    let mut styles = Vec::new();
    let mut at = range.start;
    for run in &snippet.runs {
        if run.range.end <= at {
            continue;
        }
        if run.range.start >= range.end {
            break;
        }
        let start = run.range.start.max(range.start);
        let end = run.range.end.min(range.end);
        if start > at {
            styles.push((at..start, AnsiStyle::default()));
        }
        styles.push((start..end, run.style));
        at = end;
    }
    if at < range.end {
        styles.push((at..range.end, AnsiStyle::default()));
    }
    styles
}

/// Move a range of the source into the text it was shared with.
fn shift(text: &Range<usize>, source: &Range<usize>, part: &Range<usize>) -> Range<usize> {
    let offset = text.start as isize - source.start as isize;
    let start = (part.start as isize + offset) as usize;
    let end = (part.end as isize + offset) as usize;
    start..end
}

/// The style text added at `at` takes: the style of the text before it, so
/// what the user types continues the colour of the line it lands in.
fn inherited(snippet: &AnsiText, at: usize) -> AnsiStyle {
    let pos = at.saturating_sub(1);
    snippet
        .runs
        .iter()
        .find(|run| run.range.contains(&pos))
        .map_or(AnsiStyle::default(), |run| run.style)
}

/// Merge the pieces that share a style.
fn merge(styles: Vec<(Range<usize>, AnsiStyle)>) -> Vec<(Range<usize>, AnsiStyle)> {
    let mut merged: Vec<(Range<usize>, AnsiStyle)> = Vec::with_capacity(styles.len());
    for (range, style) in styles {
        match merged.last_mut() {
            Some((last, last_style)) if *last_style == style && last.end == range.start => {
                last.end = range.end;
            }
            _ => merged.push((range, style)),
        }
    }
    merged
}

fn fg_color(style: AnsiStyle, bold: bool) -> Option<Hsla> {
    match style.fg {
        // SGR bold brightens the eight base colours.
        AnsiColor::Indexed(index) if bold && index < 8 => Some(system(index + 8)),
        color => color_of(color),
    }
}

fn color(color: AnsiColor) -> Option<Hsla> {
    color_of(color)
}

fn color_of(color: AnsiColor) -> Option<Hsla> {
    match color {
        AnsiColor::Default => None,
        AnsiColor::Indexed(index) => Some(indexed(index)),
        AnsiColor::Rgb(r, g, b) => Some(Hsla::from(rgb((u32::from(r) << 16)
            | (u32::from(g) << 8)
            | u32::from(b)))),
    }
}

fn system(index: u8) -> Hsla {
    Hsla::from(rgb(SYSTEM[usize::from(index) % SYSTEM.len()]))
}

fn indexed(index: u8) -> Hsla {
    match index {
        0..=15 => system(index),
        16..=231 => {
            let index = index - 16;
            let steps = [0, 95, 135, 175, 215, 255];
            let r = steps[usize::from(index / 36) % 6];
            let g = steps[usize::from((index / 6) % 6)];
            let b = steps[usize::from(index % 6)];
            Hsla::from(rgb((r << 16) | (g << 8) | b))
        }
        232..=255 => {
            let level = 8 + u32::from(index - 232) * 10;
            Hsla::from(rgb((level << 16) | (level << 8) | level))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_drops_sequences() {
        let ansi = parse_ansi_str("\x1b[31mred\x1b[0m and \x1b[1;32mgreen\x1b[0m");
        assert_eq!(ansi.text, "red and green");
        assert_eq!(ansi.runs.len(), 3);
        assert_eq!(ansi.runs[0].range, 0..3);
        assert_eq!(ansi.runs[0].style.fg, AnsiColor::Indexed(1));
        assert_eq!(ansi.runs[1].range, 3..8);
        assert_eq!(ansi.runs[1].style, AnsiStyle::default());
        assert_eq!(ansi.runs[2].range, 8..13);
        assert!(ansi.runs[2].style.bold);
        assert_eq!(ansi.runs[2].style.fg, AnsiColor::Indexed(2));
    }

    #[test]
    fn runs_join_adjacent_cells_with_the_same_style() {
        let ansi = parse_ansi_str("\x1b[38;5;208mab\x1b[39mcd");
        assert_eq!(ansi.text, "abcd");
        assert_eq!(ansi.runs.len(), 2);
        assert_eq!(ansi.runs[0].range, 0..2);
        assert_eq!(ansi.runs[0].style.fg, AnsiColor::Indexed(208));
        assert_eq!(ansi.runs[1].range, 2..4);
        assert_eq!(ansi.runs[1].style.fg, AnsiColor::Default);
    }

    #[test]
    fn carriage_return_overwrites_the_line() {
        let ansi = parse_ansi_str("10%\r50%\r100%");
        assert_eq!(ansi.text, "100%");
    }

    #[test]
    fn tabs_expand_to_the_next_stop() {
        let ansi = parse_ansi_str("a\tb");
        assert_eq!(ansi.text, "a       b");
    }

    /// The painted ranges and their foregrounds.
    fn painted(runs: &[(Range<usize>, HighlightStyle)]) -> Vec<(Range<usize>, Option<Hsla>)> {
        runs.iter()
            .map(|(range, style)| (range.clone(), style.color))
            .collect()
    }

    #[test]
    fn the_unchanged_text_keeps_the_snippets_colours() {
        let ansi = parse_ansi_str("\x1b[31mred\x1b[0m and \x1b[32mgreen\x1b[0m");
        let runs = highlight_runs_aligned(&ansi, "red and green", Hsla::default(), Hsla::default());
        assert_eq!(
            painted(&runs),
            vec![
                (0..3, Some(system(1))),
                (3..8, None),
                (8..13, Some(system(2))),
            ]
        );
    }

    #[test]
    fn added_text_takes_the_colour_of_the_text_it_follows() {
        let ansi = parse_ansi_str("\x1b[31mred\x1b[0m");
        let runs = highlight_runs_aligned(&ansi, "red!", Hsla::default(), Hsla::default());
        assert_eq!(painted(&runs), vec![(0..4, Some(system(1)))]);
    }

    #[test]
    fn removed_text_leaves_the_rest_painted() {
        let ansi = parse_ansi_str("\x1b[31mred\x1b[0m and \x1b[32mgreen\x1b[0m");
        let runs = highlight_runs_aligned(&ansi, "red green", Hsla::default(), Hsla::default());
        assert_eq!(
            painted(&runs),
            vec![
                (0..3, Some(system(1))),
                (3..4, None),
                (4..9, Some(system(2))),
            ]
        );
    }

    #[test]
    fn edits_in_two_places_keep_both_colours() {
        let ansi = parse_ansi_str("\x1b[31mred\x1b[0m\n\x1b[32mgreen\x1b[0m");
        let runs = highlight_runs_aligned(&ansi, "red!\ngreen", Hsla::default(), Hsla::default());
        assert_eq!(
            painted(&runs),
            vec![
                (0..4, Some(system(1))),
                (4..5, None),
                (5..10, Some(system(2))),
            ]
        );
    }

    #[test]
    fn a_text_that_is_no_longer_the_snippets_paints_nothing() {
        let ansi = parse_ansi_str("\x1b[31mred\x1b[0m");
        let runs = highlight_runs_aligned(
            &ansi,
            "something else entirely",
            Hsla::default(),
            Hsla::default(),
        );
        assert!(runs.is_empty(), "{runs:?}");
    }

    #[test]
    fn the_underline_and_the_strikethrough_have_a_thickness() {
        // A decoration with no thickness draws nothing.
        let ansi = parse_ansi_str("\x1b[4;9munder\x1b[0m");
        let runs = highlight_runs_aligned(&ansi, &ansi.text, Hsla::default(), Hsla::default());
        let underline = runs[0].1.underline.expect("the underline is styled");
        assert_eq!(underline.thickness, px(1.));
        let strikethrough = runs[0]
            .1
            .strikethrough
            .expect("the strikethrough is styled");
        assert_eq!(strikethrough.thickness, px(1.));
    }

    #[test]
    fn the_decoration_takes_the_texts_colour() {
        let ansi = parse_ansi_str("\x1b[31;4mred\x1b[0m");
        let runs = highlight_runs_aligned(&ansi, &ansi.text, Hsla::default(), Hsla::default());
        let underline = runs[0].1.underline.expect("the underline is styled");
        assert_eq!(underline.color, Some(system(1)));
    }

    #[test]
    fn erase_line_clears_from_the_cursor() {
        let ansi = parse_ansi_str("abcdef\r\x1b[Kxy");
        assert_eq!(ansi.text, "xy");
    }

    #[test]
    fn trailing_newline_does_not_add_a_line() {
        assert_eq!(parse_ansi_str("a\nb\n").text, "a\nb");
        assert_eq!(parse_ansi_str("a\n\n").text, "a");
    }

    #[test]
    fn truecolor_and_reverse_video_map_to_styles() {
        let ansi = parse_ansi_str("\x1b[38;2;1;2;3;48;2;4;5;6;7mx");
        let style = ansi.runs[0].style;
        assert_eq!(style.fg, AnsiColor::Rgb(1, 2, 3));
        assert_eq!(style.bg, AnsiColor::Rgb(4, 5, 6));
        assert!(style.inverse);

        let fg = Hsla::from(rgb(0xeeeeee));
        let bg = Hsla::from(rgb(0x171717));
        let mapped = highlight_runs_aligned(&ansi, &ansi.text, fg, bg);
        assert_eq!(
            mapped[0].1.color,
            Some(Hsla::from(rgb(0x040506))),
            "reverse puts the background on the text"
        );
        assert_eq!(
            mapped[0].1.background_color,
            Some(Hsla::from(rgb(0x010203)))
        );
    }

    #[test]
    fn bold_brightens_the_base_palette() {
        let ansi = parse_ansi_str("\x1b[1;31mx");
        let colors = highlight_runs_aligned(&ansi, &ansi.text, Hsla::default(), Hsla::default());
        assert_eq!(colors[0].1.color, Some(system(9)));
    }

    #[test]
    fn palette_cube_and_grayscale() {
        let ansi = parse_ansi_str("\x1b[38;5;196mx");
        let mapped = highlight_runs_aligned(&ansi, &ansi.text, Hsla::default(), Hsla::default());
        assert_eq!(mapped[0].1.color, Some(Hsla::from(rgb(0xff0000))));

        let ansi = parse_ansi_str("\x1b[38;5;244mx");
        let mapped = highlight_runs_aligned(&ansi, &ansi.text, Hsla::default(), Hsla::default());
        assert_eq!(mapped[0].1.color, Some(Hsla::from(rgb(0x808080))));
    }

    #[test]
    fn encoded_bytes_parse_back_to_the_same_text_and_styles() {
        let ansi = parse_ansi_str("\x1b[1;31mred\x1b[0m plain \x1b[38;2;1;2;3mx");
        let bytes = encode_ansi(&ansi);
        let back = parse_ansi(&bytes);
        assert_eq!(back.text, ansi.text);
        assert_eq!(back.runs, ansi.runs);
    }

    #[test]
    fn a_default_style_is_written_as_no_style_at_all() {
        let ansi = AnsiText {
            text: "plain".to_string(),
            runs: Vec::new(),
        };
        assert_eq!(encode_ansi(&ansi), b"plain\x1b[0m".to_vec());
    }

    #[test]
    fn the_runs_of_a_range_keep_their_styles() {
        let ansi = parse_ansi_str("\x1b[31mred\x1b[0m and \x1b[32mgreen\x1b[0m");
        let styles = aligned_styles(&ansi, &ansi.text);
        let runs = runs_over(&styles, &(8..13));
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].range, 8..13);
        assert_eq!(runs[0].style.fg, AnsiColor::Indexed(2));
    }

    /// The styled runs of a text: the runs that carry a style.
    fn styled(runs: &[AnsiRun]) -> Vec<(Range<usize>, AnsiColor)> {
        runs.iter()
            .filter(|run| run.style != AnsiStyle::default())
            .map(|run| (run.range.clone(), run.style.fg))
            .collect()
    }

    #[test]
    fn a_paste_keeps_the_styles_around_it() {
        let ansi = parse_ansi_str("\x1b[31mred\x1b[0m and \x1b[32mgreen\x1b[0m");
        let styles = aligned_styles(&ansi, &ansi.text);
        let pasted = AnsiText {
            text: "BLUE".to_string(),
            runs: vec![AnsiRun {
                range: 0..4,
                style: AnsiStyle {
                    fg: AnsiColor::Indexed(4),
                    ..AnsiStyle::default()
                },
            }],
        };
        let merged = merge_paste(&ansi.text, &styles, 8..8, &pasted.text, &pasted.runs);
        assert_eq!(merged.text, "red and BLUEgreen");
        // The text before the paste keeps its colour, the pasted text takes
        // the colour it was copied with, and the text after it moves.
        assert_eq!(
            styled(&merged.runs),
            vec![
                (0..3, AnsiColor::Indexed(1)),
                (8..12, AnsiColor::Indexed(4)),
                (12..17, AnsiColor::Indexed(2)),
            ]
        );
    }

    #[test]
    fn a_paste_that_replaces_text_takes_its_place() {
        let ansi = parse_ansi_str("\x1b[31mred\x1b[0m and \x1b[32mgreen\x1b[0m");
        let styles = aligned_styles(&ansi, &ansi.text);
        let merged = merge_paste(&ansi.text, &styles, 4..7, "X", &[]);
        assert_eq!(merged.text, "red X green");
        assert_eq!(
            styled(&merged.runs),
            vec![
                (0..3, AnsiColor::Indexed(1)),
                (6..11, AnsiColor::Indexed(2)),
            ]
        );
    }
}
