//! Obsidian-style callouts: a blockquote whose first line is
//! `> [!type] Optional title`, with the body in the same quote.
//!
//! The marker line is not a document block: it lives in the quote's kind
//! ([`crate::kind::BlockKindData::Callout`]) and is written back exactly as
//! it was read, so an untouched callout round-trips byte for byte. What the
//! marker says — type, title, fold — is derived from that line when it is
//! imported and only feeds the view.

use gpui::SharedString;
use gpui_kit::assets::IconName;

use crate::style::CalloutTone;

/// What the fold marker after `]` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fold {
    /// No marker: the callout is not foldable.
    None,
    /// `> [!type]-`: starts collapsed.
    Collapsed,
    /// `> [!type]+`: starts expanded.
    Expanded,
}

/// A callout's marker line, as written, with what it says.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Callout {
    /// The line as written, without the quote prefix: `[!note]- Title`.
    raw: SharedString,
    /// The type as written, lower-cased: `note`.
    kind: SharedString,
    /// The title as written, empty when the line carries none.
    title: SharedString,
    fold: Fold,
}

impl Callout {
    /// The callout `line` (the first line inside the quote) opens, if it
    /// opens one. The marker must start the line; the rest of the line is
    /// the title, and `-` / `+` right after `]` is the fold marker.
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let rest = line.trim_start().strip_prefix("[!")?;
        let end = rest.find(']')?;
        let kind = &rest[..end];
        if kind.is_empty() || kind.contains(char::is_whitespace) || kind.contains(['[', ']']) {
            return None;
        }
        let after = &rest[end + 1..];
        let (fold, after) = match after.chars().next() {
            Some('-') => (Fold::Collapsed, &after[1..]),
            Some('+') => (Fold::Expanded, &after[1..]),
            _ => (Fold::None, after),
        };
        // The marker ends the type: what follows is the title, and it is separated from
        // the marker by a space. `> [!note]x` is a quote whose text starts with the
        // marker, not a callout.
        if !after.is_empty() && !after.starts_with(char::is_whitespace) {
            return None;
        }
        Some(Self {
            raw: line.into(),
            kind: kind.to_lowercase().into(),
            title: after.trim().into(),
            fold,
        })
    }

    /// The marker line as written, without the quote prefix.
    pub(crate) fn raw(&self) -> &str {
        &self.raw
    }

    /// The header text: the written title, else the type in Title Case.
    pub(crate) fn title(&self) -> SharedString {
        if self.title.is_empty() {
            title_case(&self.kind).into()
        } else {
            self.title.clone()
        }
    }

    /// Whether the marker asks for the body to start hidden.
    pub(crate) fn collapsed(&self) -> bool {
        self.fold == Fold::Collapsed
    }

    /// Whether the callout carries a fold marker at all.
    pub(crate) fn foldable(&self) -> bool {
        self.fold != Fold::None
    }

    /// The colour role this type is drawn with. An unknown type takes the
    /// note role, as Obsidian does.
    pub(crate) fn tone(&self) -> CalloutTone {
        lookup(&self.kind).map_or(CalloutTone::Info, |(tone, _)| tone)
    }

    /// The icon this type is drawn with. An unknown type takes the note
    /// icon.
    pub(crate) fn icon(&self) -> IconName {
        lookup(&self.kind).map_or(IconName::NotebookPen, |(_, icon)| icon)
    }
}

/// The type's tone and icon; `None` for a type Obsidian does not define.
fn lookup(kind: &str) -> Option<(CalloutTone, IconName)> {
    use CalloutTone::{Danger, Info, Neutral, Success, Warning};
    Some(match kind {
        "note" => (Info, IconName::NotebookPen),
        "abstract" | "summary" | "tldr" => (Info, IconName::ClipboardList),
        "info" => (Info, IconName::Info),
        "todo" => (Info, IconName::ListTodo),
        "tip" | "hint" => (Info, IconName::Lightbulb),
        "important" => (Info, IconName::Star),
        "example" => (Info, IconName::FlaskConical),
        "question" | "help" | "faq" => (Warning, IconName::CircleQuestionMark),
        "warning" | "caution" | "attention" => (Warning, IconName::TriangleAlert),
        "failure" | "fail" | "missing" => (Danger, IconName::CircleX),
        "danger" | "error" => (Danger, IconName::OctagonAlert),
        "bug" => (Danger, IconName::Bug),
        "quote" | "cite" => (Neutral, IconName::Quote),
        "success" | "check" | "done" => (Success, IconName::CircleCheck),
        _ => return None,
    })
}

/// The default header of a type with no title: each word capitalised.
fn title_case(kind: &str) -> String {
    let mut out = String::with_capacity(kind.len());
    let mut start_of_word = true;
    for ch in kind.chars() {
        if start_of_word {
            out.extend(ch.to_uppercase());
        } else {
            out.push(ch);
        }
        start_of_word = !ch.is_alphanumeric();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marker_line_parses_into_its_parts() {
        let callout = Callout::parse("[!note]- My title").unwrap();
        assert_eq!(callout.raw(), "[!note]- My title");
        assert_eq!(callout.title(), "My title");
        assert!(callout.collapsed() && callout.foldable());
    }

    #[test]
    fn a_marker_without_a_title_takes_the_type_in_title_case() {
        assert_eq!(Callout::parse("[!warning]").unwrap().title(), "Warning");
        assert_eq!(Callout::parse("[!note]").unwrap().title(), "Note");
        assert!(!Callout::parse("[!note]").unwrap().foldable());
    }

    #[test]
    fn an_unknown_type_keeps_its_text_and_takes_the_note_look() {
        let callout = Callout::parse("[!Whatever] Hi").unwrap();
        assert_eq!(callout.raw(), "[!Whatever] Hi");
        assert_eq!(callout.title(), "Hi");
        assert_eq!(callout.tone(), CalloutTone::Info);
        assert_eq!(callout.icon(), IconName::NotebookPen);
    }

    #[test]
    fn text_that_is_not_a_marker_opens_no_callout() {
        for line in ["", "[!]", "note", "[!no te]", "[!a[b]", "x [!note]"] {
            assert!(Callout::parse(line).is_none(), "{line:?}");
        }
    }

    #[test]
    fn indentation_before_the_marker_is_kept_as_written() {
        let callout = Callout::parse("  [!note] Title").unwrap();
        assert_eq!(callout.raw(), "  [!note] Title");
        assert_eq!(callout.title(), "Title");
    }

    #[test]
    fn the_fold_marker_is_kept_out_of_the_title() {
        assert_eq!(Callout::parse("[!tip]+ Tip").unwrap().title(), "Tip");
        assert!(!Callout::parse("[!tip]+ Tip").unwrap().collapsed());
        assert_eq!(Callout::parse("[!tip]-").unwrap().title(), "Tip");
    }
}
