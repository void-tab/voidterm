//! Toggle line comments for the editor's current language.

use std::collections::BTreeSet;
use std::ops::Range;

use gpui::{Context, Window};

use crate::input::cursor::CursorSelection;
use crate::input::{EditorMode, InputBaseState, RopeExt as _, ToggleComment};

/// How a language comments one line of source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CommentStyle {
    /// A prefix at the line's indentation, such as `//` or `#`.
    Line(&'static str),
    /// An opening and closing token around the line's content.
    Block(&'static str, &'static str),
}

impl CommentStyle {
    /// The comment syntax for a language name. Unknown languages use `//`.
    fn for_language(language: &str) -> Self {
        match language.to_ascii_lowercase().as_str() {
            "bash" | "sh" | "zsh" | "fish" | "python" | "py" | "ruby" | "yaml" | "yml" | "toml"
            | "make" | "makefile" | "elixir" | "graphql" | "perl" | "r" | "powershell" => {
                Self::Line("#")
            }
            "sql" | "lua" => Self::Line("--"),
            "css" | "scss" | "sass" | "less" => Self::Block("/*", "*/"),
            "html" | "xml" | "svg" | "markdown" | "md" | "svelte" => Self::Block("<!--", "-->"),
            _ => Self::Line("//"),
        }
    }

    fn is_commented(self, line: &str) -> bool {
        let trimmed = line.trim();
        match self {
            Self::Line(prefix) => trimmed.starts_with(prefix),
            Self::Block(open, close) => {
                trimmed.len() >= open.len() + close.len()
                    && trimmed.starts_with(open)
                    && trimmed.ends_with(close)
            }
        }
    }
}

impl InputBaseState<EditorMode> {
    pub(crate) fn on_action_toggle_comment(
        &mut self,
        _: &ToggleComment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_comment(window, cx);
    }

    /// Comment or uncomment every line touched by the selections.
    fn toggle_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_editable() {
            return;
        }
        let style = CommentStyle::for_language(&self.language_name());

        // Every line touched by a selection, without borrowing `self` across
        // the edit below. A selection that ends at a line's start does not
        // include that line.
        let mut rows = BTreeSet::new();
        for selection in self.selections.iter() {
            let start_row = self.text.offset_to_point(selection.start).row;
            let mut end_row = self.text.offset_to_point(selection.end).row;
            if selection.end > selection.start
                && end_row > start_row
                && self.text.offset_to_point(selection.end).column == 0
            {
                end_row -= 1;
            }
            for row in start_row..=end_row {
                rows.insert(row);
            }
        }

        struct Line {
            start: usize,
            text: String,
        }
        let lines: Vec<Line> = rows
            .into_iter()
            .filter_map(|row| {
                let start = self.text.line_start_offset(row);
                let end = self.text.line_end_offset(row);
                let mut text = self.text.slice(start..end).to_string();
                while text.ends_with('\n') || text.ends_with('\r') {
                    text.pop();
                }
                (!text.trim().is_empty()).then_some(Line { start, text })
            })
            .collect();
        if lines.is_empty() {
            return;
        }

        let uncomment = lines.iter().all(|line| style.is_commented(&line.text));
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        for line in &lines {
            let indent_len = line.text.len() - line.text.trim_start().len();
            let indent = line.start + indent_len;
            let content_end = line.start + line.text.trim_end().len();
            match style {
                CommentStyle::Line(prefix) if uncomment => {
                    let rest = &line.text[indent_len..];
                    if rest.starts_with(prefix) {
                        let mut remove = prefix.len();
                        if rest.as_bytes().get(remove) == Some(&b' ') {
                            remove += 1;
                        }
                        edits.push((indent..indent + remove, String::new()));
                    }
                }
                CommentStyle::Line(prefix) => {
                    edits.push((indent..indent, format!("{prefix} ")));
                }
                CommentStyle::Block(open, close) if uncomment => {
                    let body = line.text.trim();
                    if body.starts_with(open) && body.ends_with(close) {
                        let mut prefix_end = indent + open.len();
                        if line.text.as_bytes().get(prefix_end - line.start) == Some(&b' ') {
                            prefix_end += 1;
                        }
                        let close_start = content_end - close.len();
                        let mut suffix_start = close_start;
                        if close_start > prefix_end
                            && line.text.as_bytes().get(close_start - line.start - 1) == Some(&b' ')
                        {
                            suffix_start = close_start - 1;
                        }
                        if prefix_end <= suffix_start {
                            edits.push((indent..prefix_end, String::new()));
                            edits.push((suffix_start..content_end, String::new()));
                        }
                    }
                }
                CommentStyle::Block(open, close) => {
                    edits.push((indent..indent, format!("{open} ")));
                    edits.push((content_end..content_end, format!(" {close}")));
                }
            }
        }
        if edits.is_empty() {
            return;
        }

        // Edits are produced in ascending line order; map the old selections
        // through them so the caret keeps its logical place.
        edits.sort_by_key(|(range, _)| range.start);
        let map_offset = |offset: usize| -> usize {
            let mut delta: isize = 0;
            for (range, new_text) in &edits {
                let old_len = range.end - range.start;
                let new_len = new_text.len();
                if offset < range.start {
                    break;
                }
                if offset >= range.end {
                    delta += new_len as isize - old_len as isize;
                } else {
                    // Inside a removed or replaced token: keep the caret at the
                    // edit's new beginning.
                    let mapped = range.start as isize + delta;
                    return mapped.max(0) as usize;
                }
            }
            (offset as isize + delta).max(0) as usize
        };
        let before: Vec<CursorSelection> = self.selections.iter().copied().collect();
        let new_selections: Vec<CursorSelection> = self
            .selections
            .iter()
            .map(|selection| {
                let mut selection = *selection;
                selection.start = map_offset(selection.start);
                selection.end = map_offset(selection.end);
                selection.column_anchor = None;
                selection
            })
            .collect();
        let new_len = (self.text.len() as isize
            + edits
                .iter()
                .map(|(range, text)| text.len() as isize - (range.end - range.start) as isize)
                .sum::<isize>())
        .max(0) as usize;
        let new_selections: Vec<CursorSelection> = new_selections
            .into_iter()
            .map(|mut selection| {
                selection.start = selection.start.min(new_len);
                selection.end = selection.end.min(new_len);
                selection
            })
            .collect();

        self.undo_manager.begin_transaction();
        self.replace_text_in_ranges(&edits, window, cx);
        self.selections.replace_all(new_selections);
        let after: Vec<CursorSelection> = self.selections.iter().copied().collect();
        self.undo_manager.record_selections(before, after);
        self.undo_manager.commit_transaction();

        self.scroll_to(self.cursor(), None, cx);
        cx.notify();
    }
}
