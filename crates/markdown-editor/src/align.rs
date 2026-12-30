//! Align an edited text with the text it was taken from.
//!
//! A code block that names an ANSI snippet holds the snippet's plain text,
//! and the user may edit that text: type a line, fix a word, drop a command.
//! The snippet's colours belong to the text that was captured, so the editor
//! aligns the two before it paints. The text they share keeps its colours,
//! text the user added takes the colour of the place it was added, and text
//! they removed takes none.
//!
//! The alignment is by line: the lines the two texts share keep their place,
//! and a changed region is aligned by character, so a word the user changed
//! does not cost the rest of its line the snippet's colours.

use std::ops::Range;
use std::time::{Duration, Instant};

use similar::utils::TextDiffRemapper;
use similar::{DiffTag, TextDiff};

/// How long the whole alignment may take. A diff that runs out of time
/// approximates: the region it was aligning becomes one changed region, and
/// the text there takes the colour of the place it was added.
const BUDGET: Duration = Duration::from_millis(25);

/// The largest changed region that is aligned by character. A bigger one is
/// a rewrite: the text it holds is new text, and it takes the colour of the
/// place it was added.
const CHARACTER_LIMIT: usize = 4096;

/// A piece of the edited text, and where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Piece {
    /// The text is in both: `text` in the edited text, `source` in the text
    /// it came from. The two hold the same characters.
    Shared {
        text: Range<usize>,
        source: Range<usize>,
    },
    /// The text was added: it sits at `at` in the text it came from.
    Added { text: Range<usize>, at: usize },
}

/// Align `text` with the `source` it was taken from.
///
/// The pieces cover `text` in order, from its first byte to its last.
pub(crate) fn align(source: &str, text: &str) -> Vec<Piece> {
    let started = Instant::now();
    let mut config = TextDiff::configure();
    config.timeout(BUDGET);
    let diff = config.diff_lines(source, text);
    let remapper = TextDiffRemapper::from_text_diff(&diff, source, text);
    pieces(&diff, &remapper, started, 0)
}

/// The pieces of a diff of two texts.
fn pieces(
    diff: &TextDiff<'_, '_, '_, str>,
    remapper: &TextDiffRemapper<'_, str>,
    started: Instant,
    depth: usize,
) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut source_at = 0;
    let mut text_at = 0;
    for op in diff.ops() {
        match op.tag() {
            DiffTag::Equal => {
                let source_len = remapper.slice_old(op.old_range()).map_or(0, str::len);
                let text_len = remapper.slice_new(op.new_range()).map_or(0, str::len);
                pieces.push(Piece::Shared {
                    source: source_at..source_at + source_len,
                    text: text_at..text_at + text_len,
                });
                source_at += source_len;
                text_at += text_len;
            }
            DiffTag::Delete => {
                // The text is gone: it keeps no colour.
                source_at += remapper.slice_old(op.old_range()).map_or(0, str::len);
            }
            DiffTag::Insert => {
                let len = remapper.slice_new(op.new_range()).map_or(0, str::len);
                pieces.push(Piece::Added {
                    text: text_at..text_at + len,
                    at: source_at,
                });
                text_at += len;
            }
            DiffTag::Replace => {
                let source = remapper.slice_old(op.old_range()).unwrap_or_default();
                let text = remapper.slice_new(op.new_range()).unwrap_or_default();
                let (source_start, text_start) = (source_at, text_at);
                source_at += source.len();
                text_at += text.len();
                if depth == 0 {
                    pieces.extend(refine(source, text, source_start, text_start, started));
                } else {
                    pieces.push(Piece::Added {
                        text: text_start..text_start + text.len(),
                        at: source_start,
                    });
                }
            }
        }
    }
    pieces
}

/// The pieces of a changed region, aligned by character.
///
/// The region's pieces are relative to the region; they are moved into place.
fn refine(
    source: &str,
    text: &str,
    source_start: usize,
    text_start: usize,
    started: Instant,
) -> Vec<Piece> {
    // A rewrite of a big region is new text: it takes the colour of the
    // place it was added.
    if source.len() + text.len() > CHARACTER_LIMIT {
        return vec![Piece::Added {
            text: text_start..text_start + text.len(),
            at: source_start,
        }];
    }
    let mut config = TextDiff::configure();
    config.timeout(BUDGET.saturating_sub(started.elapsed()));
    let diff = config.diff_chars(source, text);
    let remapper = TextDiffRemapper::from_text_diff(&diff, source, text);
    let mut pieces = pieces(&diff, &remapper, started, 1);
    for piece in &mut pieces {
        match piece {
            Piece::Shared { text, source } => {
                text.start += text_start;
                text.end += text_start;
                source.start += source_start;
                source.end += source_start;
            }
            Piece::Added { text, at } => {
                text.start += text_start;
                text.end += text_start;
                *at += source_start;
            }
        }
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text the pieces share, in order.
    fn shared(source: &str, text: &str) -> String {
        align(source, text)
            .into_iter()
            .filter_map(|piece| match piece {
                Piece::Shared {
                    text: text_range,
                    source: source_range,
                } => {
                    assert_eq!(
                        text_range.len(),
                        source_range.len(),
                        "shared text is the same length"
                    );
                    assert_eq!(
                        &text[text_range.clone()],
                        &source[source_range.clone()],
                        "shared text is the same text"
                    );
                    Some(text[text_range].to_owned())
                }
                Piece::Added { .. } => None,
            })
            .collect()
    }

    #[test]
    fn the_same_text_is_all_shared() {
        assert_eq!(shared("abc", "abc"), "abc");
    }

    #[test]
    fn text_added_at_the_end_is_shared_before_it() {
        assert_eq!(shared("abc", "abcd"), "abc");
    }

    #[test]
    fn text_removed_from_the_end_leaves_the_rest_shared() {
        assert_eq!(shared("abcd", "abc"), "abc");
    }

    #[test]
    fn a_changed_word_leaves_the_rest_of_the_line_shared() {
        // The word is replaced; the line around it is not.
        let shared = shared("red green", "red blue");
        assert!(shared.starts_with("red "), "{shared:?}");
        assert!(shared.ends_with('e'), "{shared:?}");
    }

    #[test]
    fn edits_far_apart_leave_the_text_between_them_shared() {
        let shared = shared("one\ntwo\nthree", "ONE\ntwo\nTHREE");
        assert!(shared.contains("two"), "{shared:?}");
    }

    #[test]
    fn the_pieces_cover_the_whole_text() {
        for (source, text) in [
            ("a\nb\nc", "a\nB\nc"),
            ("hello world", "hello brave world"),
            ("", "new"),
            ("gone", ""),
            ("gone", "gone\n"),
        ] {
            let mut at = 0;
            for piece in align(source, text) {
                let range = match piece {
                    Piece::Shared { text, .. } | Piece::Added { text, .. } => text,
                };
                assert_eq!(range.start, at, "{source:?} -> {text:?}");
                at = range.end;
            }
            assert_eq!(at, text.len(), "{source:?} -> {text:?}");
        }
    }

    #[test]
    fn the_shared_text_is_part_of_the_source() {
        for (source, text) in [
            ("a\nb\nc", "a\nB\nc"),
            ("hello world", "hello brave world"),
            ("", "new"),
        ] {
            let shared = shared(source, text);
            let mut at = 0;
            for part in shared.split_inclusive('\n') {
                let found = source[at..]
                    .find(part)
                    .expect("the shared text is in the source");
                at += found + part.len();
            }
        }
    }
}
