//! Wiki links: `[[Target]]`, `[[Target|Alias]]`, `[[Target#Heading]]` and
//! `[[Target#Heading|Alias]]`.
//!
//! A wiki link is one inline atom: an object the caret steps over as a unit,
//! whose Markdown is the `[[...]]` source it was read from. The editor never
//! resolves a target — it tells the host which note and heading a click
//! named, and the host opens or creates the note.

use std::ops::Range;

use gpui::SharedString;
use gpui_kit::base::text::MarkdownNode;

use crate::inline::{InlineAtom, InlineText};

/// The name of the custom inline node a rendered wiki link is.
pub(crate) const NODE: &str = "editor-wiki-link";

/// A parsed `[[...]]` link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WikiLink {
    target: SharedString,
    heading: Option<SharedString>,
    alias: Option<SharedString>,
}

impl WikiLink {
    /// The link `source` (with its brackets) writes, if it writes one.
    ///
    /// The target and the heading may be padded with spaces around `#` and
    /// `|`; the alias is everything after the first `|`. A link needs a
    /// target, and neither a heading nor an alias may be empty.
    pub(crate) fn parse(source: &str) -> Option<Self> {
        let inner = source.strip_prefix("[[")?.strip_suffix("]]")?;
        if inner.contains(['[', ']', '\n', '\r']) {
            return None;
        }
        let (head, alias) = match inner.split_once('|') {
            Some((head, alias)) => (head, Some(alias.trim())),
            None => (inner, None),
        };
        let (target, heading) = match head.split_once('#') {
            Some((target, heading)) => (target.trim(), Some(heading.trim())),
            None => (head.trim(), None),
        };
        if target.is_empty()
            || heading.is_some_and(str::is_empty)
            || alias.is_some_and(str::is_empty)
        {
            return None;
        }
        Some(Self {
            target: target.into(),
            heading: heading.filter(|h| !h.is_empty()).map(Into::into),
            alias: alias.filter(|a| !a.is_empty()).map(Into::into),
        })
    }

    /// The link a rendered wiki-link node stands for.
    pub(crate) fn of(node: &MarkdownNode) -> Option<Self> {
        (node.name() == NODE).then(|| Self::parse(node.as_markdown()))?
    }

    /// The note the link points at.
    pub(crate) fn target(&self) -> &str {
        &self.target
    }

    /// The heading inside the target note, when the link names one.
    pub(crate) fn heading(&self) -> Option<&str> {
        self.heading.as_deref()
    }

    /// The text the link shows: the alias, else the target, with the
    /// heading behind it the way Obsidian writes it.
    pub(crate) fn display(&self) -> SharedString {
        match (&self.alias, &self.heading) {
            (Some(alias), _) => alias.clone(),
            (None, Some(heading)) => format!("{} > {heading}", self.target).into(),
            (None, None) => self.target.clone(),
        }
    }

    /// The inline atom `source` renders as.
    pub(crate) fn node(source: &str, link: &Self) -> MarkdownNode {
        MarkdownNode::new(NODE, ())
            .text(link.display())
            .markdown(source.to_string())
            .accessibility_label(link.display())
    }
}

/// Whether `node` is a rendered wiki link.
pub(crate) fn is_wiki_link(node: &MarkdownNode) -> bool {
    node.name() == NODE
}

/// The `[[...]]` spans in `text`, as byte ranges. Brackets that do not
/// close, or that hold nothing a link can name, stay text.
pub(crate) fn spans(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut ix = 0;
    while let Some(found) = text[ix..].find("[[") {
        let start = ix + found;
        let after = start + 2;
        let Some(close) = text[after..].find("]]") else {
            break;
        };
        let end = after + close + 2;
        if WikiLink::parse(&text[start..end]).is_some() {
            out.push(start..end);
            ix = end;
        } else {
            // `[[[a]]` is a link from its second bracket on.
            ix = start + 1;
        }
    }
    out
}

/// Turn every `[[...]]` in an imported inline into a wiki-link atom, in
/// place of the text it was written as. Links inside code spans or inside
/// another link are left as the text they are.
pub(crate) fn atomize(inline: InlineText) -> InlineText {
    if !inline.text().contains("[[") {
        return inline;
    }
    let mut out = InlineText::new();
    for (range, marks, atom) in inline.pieces() {
        if atom.is_some() || marks.code || marks.link.is_some() {
            out.push(inline.slice(range));
            continue;
        }
        let found = spans(&inline.text()[range.clone()]);
        if found.is_empty() {
            out.push(inline.slice(range));
            continue;
        }
        let mut cursor = 0;
        for span in found {
            let source = &inline.text()[range.start + span.start..range.start + span.end];
            let link = WikiLink::parse(source).expect("a span parses as a link");
            out.push(inline.slice(range.start + cursor..range.start + span.start));
            out.push(InlineText::atom(
                InlineAtom::Custom(WikiLink::node(source, &link)),
                marks.clone(),
            ));
            cursor = span.end;
        }
        out.push(inline.slice(range.start + cursor..range.end));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_forms_parse() {
        let link = WikiLink::parse("[[Target]]").unwrap();
        assert_eq!((link.target(), link.heading()), ("Target", None));
        assert_eq!(link.display(), "Target");

        let link = WikiLink::parse("[[Target|Alias]]").unwrap();
        assert_eq!((link.target(), link.heading()), ("Target", None));
        assert_eq!(link.display(), "Alias");

        let link = WikiLink::parse("[[Target#Heading]]").unwrap();
        assert_eq!((link.target(), link.heading()), ("Target", Some("Heading")));
        assert_eq!(link.display(), "Target > Heading");

        let link = WikiLink::parse("[[Target#Heading|Alias]]").unwrap();
        assert_eq!((link.target(), link.heading()), ("Target", Some("Heading")));
        assert_eq!(link.display(), "Alias");
    }

    #[test]
    fn spaces_around_the_separators_do_not_break_a_link() {
        let link = WikiLink::parse("[[ Target  #  Heading  |  Alias ]]").unwrap();
        assert_eq!(link.target(), "Target");
        assert_eq!(link.heading(), Some("Heading"));
        assert_eq!(link.display(), "Alias");
    }

    #[test]
    fn brackets_that_name_nothing_stay_text() {
        for source in [
            "[[]]",
            "[[#Heading]]",
            "[[Target#]]",
            "[[Target|]]",
            "[[a]b]]",
            "[[a\nb]]",
            "[Target]",
            "[[Target]",
            "Target]]",
        ] {
            assert!(WikiLink::parse(source).is_none(), "{source:?}");
        }
    }

    #[test]
    fn spans_find_links_and_skip_unbalanced_brackets() {
        assert_eq!(spans("a [[b]] c"), vec![2..7]);
        assert_eq!(spans("[[a]] and [[b|c]]"), vec![0..5, 10..17]);
        assert!(spans("[[a] [[b").is_empty());
        assert_eq!(spans("[[[a]]"), vec![1..6]);
    }
}
