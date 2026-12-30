//! Finding in the note: the needle, the matches it found, and the walk
//! through them.
//!
//! The search lives in the editor, not in the host: the host owns the bar (the
//! field, the counter, the keys), and the editor owns the matches, because only
//! the editor knows the document's text and where it sits on the page.

use std::ops::Range;

use gpui::Context;
use gpui_kit::base::text::editor_host::TextMark;

use super::BlockEditorState;
use crate::id::BlockId;
use crate::inline::InlineText;
use crate::transaction::EditOrigin;

/// One match of the needle in the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindMatch {
    /// The block the match is in.
    pub block: BlockId,
    /// The match's byte range in that block's text.
    pub range: Range<usize>,
}

/// The needle, the matches it found, and the one that is current.
#[derive(Clone, Debug, Default)]
pub(crate) struct FindState {
    needle: String,
    matches: Vec<FindMatch>,
    current: usize,
}

/// The ranges to paint, grouped by the leaf they are in: each range, and
/// whether it is the current match.
pub(crate) type FindRanges = Vec<(BlockId, Vec<(Range<usize>, bool)>)>;

impl BlockEditorState {
    /// Look for `needle` in the document.
    ///
    /// The matches are in document order; the current one is the first match at
    /// or after the caret, so the search starts where the user is looking.
    /// Returns the number of matches.
    pub fn find(&mut self, needle: &str, cx: &mut Context<Self>) -> usize {
        self.find.needle = needle.to_owned();
        self.find.matches = self.find_matches(needle);
        self.find.current = self.current_match();
        self.reveal_current_match();
        cx.notify();
        self.find.matches.len()
    }

    /// Move to the next match, or to the previous one.
    ///
    /// Returns whether there was a match to move to.
    pub fn find_step(&mut self, previous: bool, cx: &mut Context<Self>) -> bool {
        if self.find.matches.is_empty() {
            return false;
        }
        let len = self.find.matches.len();
        self.find.current = if previous {
            (self.find.current + len - 1) % len
        } else {
            (self.find.current + 1) % len
        };
        self.reveal_current_match();
        cx.notify();
        true
    }

    /// Replace the current match and move to the next one.
    ///
    /// The replacement wears the marks of the text it replaces, and the whole
    /// replace is one undoable transaction. Returns whether anything changed.
    pub fn replace_current(&mut self, replacement: &str, cx: &mut Context<Self>) -> bool {
        if self.readonly || self.find.needle.is_empty() || self.find.matches.is_empty() {
            return false;
        }
        let index = self.find.current.min(self.find.matches.len() - 1);
        let found = self.find.matches[index].clone();
        let marks = self.marks_of(&found);
        let insert = InlineText::plain(replacement, marks);
        let next_offset = found.range.start + insert.len();
        let block = found.block;
        let range = found.range;
        let mut replaced = false;
        self.edit(
            EditOrigin::Command("replace"),
            |model| {
                let changed = model.transact(EditOrigin::Command("replace"), |tx| {
                    tx.replace_text(block, range, insert)?;
                    Ok(None)
                })?;
                replaced = changed;
                Ok(())
            },
            cx,
        );
        if replaced {
            // `after_edit` refreshed the matches for the new text; pick the
            // occurrence after the text just replaced.
            self.find.current = if self.find.matches.is_empty() {
                0
            } else {
                self.match_after(block, next_offset)
            };
            self.reveal_current_match();
            cx.notify();
        }
        replaced
    }

    /// Replace every match as one undoable transaction.
    ///
    /// Returns the number of matches replaced. The matches are replaced from
    /// the end of each block backwards so earlier ranges stay valid.
    pub fn replace_all(&mut self, replacement: &str, cx: &mut Context<Self>) -> usize {
        if self.readonly || self.find.matches.is_empty() {
            return 0;
        }
        let mut matches = self.find.matches.clone();
        matches.sort_by(|a, b| {
            a.block
                .cmp(&b.block)
                .then_with(|| b.range.start.cmp(&a.range.start))
        });
        let count = matches.len();
        let edits: Vec<(BlockId, Range<usize>, InlineText)> = matches
            .iter()
            .map(|found| {
                (
                    found.block,
                    found.range.clone(),
                    InlineText::plain(replacement, self.marks_of(found)),
                )
            })
            .collect();
        let mut replaced = 0;
        self.edit(
            EditOrigin::Command("replace_all"),
            |model| {
                let changed = model.transact(EditOrigin::Command("replace_all"), |tx| {
                    for (block, range, insert) in edits {
                        tx.replace_text(block, range, insert)?;
                    }
                    Ok(None)
                })?;
                if changed {
                    replaced = count;
                }
                Ok(())
            },
            cx,
        );
        if replaced > 0 {
            self.find.current = 0;
            self.reveal_current_match();
            cx.notify();
        }
        replaced
    }

    /// Refresh the highlights after the document changed under an open find.
    pub(super) fn refresh_find_after_edit(&mut self) {
        if self.find.needle.is_empty() {
            return;
        }
        let needle = self.find.needle.clone();
        self.find.matches = self.find_matches(&needle);
        if self.find.current >= self.find.matches.len() {
            self.find.current = self.find.matches.len().saturating_sub(1);
        }
        self.reveal_current_match();
    }

    /// Stop finding: the highlights go and the caret stays where it was.
    pub fn clear_find(&mut self, cx: &mut Context<Self>) {
        self.find = FindState::default();
        cx.notify();
    }

    /// How many matches the needle has.
    pub fn find_count(&self) -> usize {
        self.find.matches.len()
    }

    /// The index of the current match, zero-based.
    pub fn find_index(&self) -> usize {
        self.find.current
    }

    /// The needle the matches were found for.
    pub fn find_needle(&self) -> &str {
        &self.find.needle
    }

    /// The matches to paint, grouped by block: each range, and whether it is
    /// the current match.
    pub(crate) fn find_ranges(&self) -> FindRanges {
        let mut grouped: FindRanges = Vec::new();
        for (index, found) in self.find.matches.iter().enumerate() {
            let current = index == self.find.current;
            match grouped.iter_mut().find(|(block, _)| *block == found.block) {
                Some((_, ranges)) => ranges.push((found.range.clone(), current)),
                None => grouped.push((found.block, vec![(found.range.clone(), current)])),
            }
        }
        grouped
    }

    /// The matches of `needle`, in document order.
    fn find_matches(&self, needle: &str) -> Vec<FindMatch> {
        if needle.is_empty() {
            return Vec::new();
        }
        // Smart case: a needle with a capital in it asks for an exact match.
        let sensitive = needle.chars().any(char::is_uppercase);
        let mut matches = Vec::new();
        for id in self.model.doc.leaves() {
            let Some(inline) = self.model.doc.inline(*id) else {
                continue;
            };
            for range in occurrences(inline.text(), needle, sensitive) {
                matches.push(FindMatch { block: *id, range });
            }
        }
        matches
    }

    /// The marks the matched text wears: the first character's run, which is
    /// what the replacement inherits.
    fn marks_of(&self, found: &FindMatch) -> TextMark {
        self.model
            .doc
            .inline(found.block)
            .and_then(|inline| inline.mark_after(found.range.start))
            .cloned()
            .unwrap_or_default()
    }

    /// The index of the first match after `offset` in `block`, wrapping to the
    /// start when there is none.
    fn match_after(&self, block: BlockId, offset: usize) -> usize {
        self.find
            .matches
            .iter()
            .position(|found| {
                found.block > block || (found.block == block && found.range.start >= offset)
            })
            .unwrap_or(0)
    }

    /// The index of the match the search starts at: the first one at or after
    /// the caret.
    fn current_match(&self) -> usize {
        let Some(caret) = self.model.caret() else {
            return 0;
        };
        self.find
            .matches
            .iter()
            .position(|found| {
                found.block > caret.block
                    || (found.block == caret.block && found.range.start >= caret.offset)
            })
            .unwrap_or(0)
    }

    /// Scroll to the current match: the note shows where the search is.
    fn reveal_current_match(&mut self) {
        self.find_scroll = self
            .find
            .matches
            .get(self.find.current)
            .map(|found| (found.block, found.range.start));
    }
}

/// The places `needle` occurs in `text`, in order.
///
/// The matches do not overlap, and every one of them starts and ends on a
/// character boundary: a needle that would cut a character in half is not a
/// match.
fn occurrences(text: &str, needle: &str, sensitive: bool) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    for (index, _) in text.char_indices() {
        if index < from {
            continue;
        }
        // A window that is not on a character boundary cannot hold the needle.
        let Some(window) = text.get(index..index + needle.len()) else {
            continue;
        };
        let hit = if sensitive {
            window == needle
        } else {
            window.eq_ignore_ascii_case(needle)
        };
        if hit {
            found.push(index..index + needle.len());
            from = index + needle.len();
        }
    }
    found
}
