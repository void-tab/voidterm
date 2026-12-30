//! The palette's row builders and query helpers.
//!
//! A row comes from a command, a file under the files root, a space, a layout, or a
//! recent command line. The helpers here build those rows and the terms a query matches.

use super::*;

/// A synthetic palette ID for a context row.
pub(super) fn context_id(kind: &str, index: usize) -> CommandId {
    CommandId::new(format!("core.palette.{kind}:{index}")).expect("synthetic palette id")
}

/// The files under `root`, bounded in depth and count, respecting gitignore.
pub(super) fn palette_files(root: &Path) -> Vec<PathBuf> {
    let mut builder = ignore::WalkBuilder::new(root);
    builder
        .hidden(true)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .require_git(false)
        .parents(true)
        .max_depth(Some(PALETTE_FILE_DEPTH + 1))
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            !matches!(
                name.as_ref(),
                "target" | "node_modules" | "vendor" | "__pycache__"
            )
        });
    let mut files: Vec<PathBuf> = builder
        .build()
        .flatten()
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .map(|entry| entry.into_path())
        .take(PALETTE_FILES)
        .collect();
    files.sort();
    files
}

/// The rows for the files `palette_files` walked under `root`.
pub(super) fn palette_file_rows(root: &Path, files: Vec<PathBuf>) -> Vec<PaletteRow> {
    files
        .into_iter()
        .enumerate()
        .map(|(index, path)| {
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            let keywords = relative
                .split(['/', '\\', '.', '_', '-'])
                .filter(|part| !part.is_empty())
                .map(SharedString::from)
                .collect();
            PaletteRow {
                id: context_id("file", index),
                target: PaletteTarget::OpenFile(path),
                title: SharedString::from(relative),
                icon: Some(IconName::File),
                hint: None,
                keywords,
            }
        })
        .collect()
}

/// What a recent-command row's hint says: how it ran, when the block knows.
pub(super) fn command_hint(block: &crate::terminal_view::CommandBlock) -> String {
    let mut hint = String::from("run");
    if let Some(code) = block.exit_code
        && code != 0
    {
        hint.push_str(&format!(" · exit {code}"));
    }
    if let Some(duration) = block.duration {
        hint.push_str(&format!(" · {:.1}s", duration.as_secs_f32()));
    }
    if block.truncated {
        hint.push_str(" · cut");
    }
    hint
}

/// A command line short enough for a palette row.
pub(super) fn truncate_command(command: &str) -> String {
    const LIMIT: usize = 96;
    if command.chars().count() <= LIMIT {
        return command.to_owned();
    }
    let mut short: String = command.chars().take(LIMIT - 1).collect();
    short.push('…');
    short
}

/// Merge a context section into the command sections, keeping one heading.
pub(super) fn push_context_section(sections: &mut Vec<PaletteSection>, context: PaletteSection) {
    match sections
        .iter_mut()
        .find(|section| section.heading == context.heading)
    {
        Some(section) => section.rows.extend(context.rows),
        None => sections.push(context),
    }
}

/// Add a row to its group, creating the group when it is new.
pub(super) fn push_section(
    sections: &mut Vec<PaletteSection>,
    heading: SharedString,
    row: PaletteRow,
) {
    match sections
        .iter_mut()
        .find(|section| section.heading == heading)
    {
        Some(section) => section.rows.push(row),
        None => sections.push(PaletteSection {
            heading,
            rows: vec![row],
        }),
    }
}

/// Where a core category sits in the palette's order.
pub(super) fn core_category_order(heading: &SharedString) -> (u8, usize) {
    match CORE_CATEGORIES
        .iter()
        .position(|category| *category == heading.as_ref())
    {
        Some(index) => (0, index),
        None => (1, 0),
    }
}

/// The terms a query matches besides a command's title.
///
/// The command's ID carries its taxonomy — `command_ids::core::PANE_SPLIT_RIGHT` is a
/// pane command that splits — so the words of the ID are the aliases the title does
/// not spell out.
pub(super) fn command_keywords(id: &CommandId) -> Vec<SharedString> {
    let mut keywords: Vec<SharedString> = Vec::new();
    for (index, part) in id.as_str().split('.').enumerate() {
        // The `core` namespace says nothing a query would use.
        if index == 0 && part == "core" {
            continue;
        }
        for word in part.split(['-', '_']) {
            if word.is_empty() || keywords.iter().any(|existing| existing.as_ref() == word) {
                continue;
            }
            keywords.push(SharedString::from(word));
        }
    }
    keywords
}
