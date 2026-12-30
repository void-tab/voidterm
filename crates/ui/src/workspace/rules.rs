//! Output rules: patterns over a completed command's output.
//!
//! Rules live in the project's `.voidterm/rules.toml`, beside its variables:
//!
//! ```toml
//! [[rules]]
//! name = "errors"
//! pattern = "(?i)\\berror\\b|failed"
//! alert = true          # mark the tab and space with the warning dot
//! note = "Findings"     # append matching lines to this note space
//! ```
//!
//! A rule runs when a command finishes and its output block is available. Rules are
//! lossless: they only read the block, and write to a note only when the rule names one.

use std::path::{Path, PathBuf};

use regex::Regex;
use serde::Deserialize;

use super::*;
use crate::terminal_view::CommandBlock;

/// The most matching lines one rule copies into a note per command.
const MAX_MATCHING_LINES: usize = 100;

/// The rule file as written on disk.
#[derive(Clone, Debug, Default, Deserialize)]
struct RuleFile {
    #[serde(default, alias = "rule")]
    rules: Vec<Rule>,
}

/// One rule in the file.
#[derive(Clone, Debug, Deserialize)]
struct Rule {
    /// The name that labels a hit.
    name: String,
    /// The regular expression matched against each output line.
    pattern: String,
    /// Mark the space and tab with the warning dot when a line matches.
    #[serde(default)]
    alert: bool,
    /// Append the matching lines to this note space; `*` means the active note.
    #[serde(default)]
    note: Option<String>,
}

/// A rule whose pattern compiled.
#[derive(Clone, Debug)]
pub(super) struct CompiledRule {
    pub(super) name: String,
    regex: Regex,
    pub(super) alert: bool,
    pub(super) note: Option<String>,
}

/// Where a project's rules live, beside its variables.
pub(super) fn rules_path(variable_file: Option<&Path>) -> Option<PathBuf> {
    variable_file
        .and_then(Path::parent)
        .map(|dir| dir.join("rules.toml"))
}

/// Read and compile the rules in `path`; a missing or malformed file has no rules.
pub(super) fn load_rules(path: &Path) -> Vec<CompiledRule> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let file: RuleFile = match toml::from_str(&text) {
        Ok(file) => file,
        Err(error) => {
            tracing::warn!(%error, path = %path.display(), "rules: could not parse");
            return Vec::new();
        }
    };
    let mut rules = Vec::new();
    for rule in file.rules {
        if rule.name.trim().is_empty() || rule.pattern.is_empty() {
            continue;
        }
        match Regex::new(&rule.pattern) {
            Ok(regex) => rules.push(CompiledRule {
                name: rule.name,
                regex,
                alert: rule.alert,
                note: rule.note.filter(|note| !note.trim().is_empty()),
            }),
            Err(error) => {
                tracing::warn!(%error, rule = %rule.name, "rules: invalid pattern");
            }
        }
    }
    rules
}

/// The output lines of `block` that `rule` matches, bounded.
pub(super) fn matching_lines(rule: &CompiledRule, block: &CommandBlock) -> Vec<String> {
    block
        .plain
        .lines()
        .map(|line| line.trim_end())
        .filter(|line| !line.is_empty() && rule.regex.is_match(line))
        .take(MAX_MATCHING_LINES)
        .map(str::to_owned)
        .collect()
}

/// The Markdown a rule appends to a note for one command.
pub(super) fn rule_note(rule: &CompiledRule, command: &str, lines: &[String]) -> String {
    let command = command.lines().next().unwrap_or_default().trim();
    let mut out = format!("> [!warning] rule: {} · `{command}`", rule.name);
    for line in lines {
        out.push_str("\n> ");
        out.push_str(line);
    }
    out
}

impl Workspace {
    /// Apply the project's output rules to a terminal's latest finished command.
    pub(super) fn apply_rules(
        &mut self,
        terminal: &Entity<TerminalView>,
        space: usize,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = rules_path(self.variables.path()) else {
            return;
        };
        if !path.is_file() {
            return;
        }
        let Some(block) = terminal.read(cx).last_command_block().cloned() else {
            return;
        };
        self.apply_rules_to_block(space, tab, &block, window, cx);
    }

    /// Apply the rules in the project's rules file to `block`.
    pub(super) fn apply_rules_to_block(
        &mut self,
        space: usize,
        tab: usize,
        block: &CommandBlock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = rules_path(self.variables.path()) else {
            return;
        };
        let rules = load_rules(&path);
        if rules.is_empty() {
            return;
        }
        let mut alert = false;
        for rule in rules {
            let lines = matching_lines(&rule, block);
            if lines.is_empty() {
                continue;
            }
            if rule.alert {
                alert = true;
            }
            if let Some(note) = rule.note.clone()
                && let Some(target) = self.rule_note_space(&note, cx)
            {
                let markdown = rule_note(&rule, &block.command, &lines);
                self.append_note_markdown(target, &markdown, window, cx);
            }
        }
        if alert {
            let changed = self.spaces.set.update(cx, |spaces, _| {
                let Some(entry) = spaces.get_mut(space) else {
                    return false;
                };
                let Some(tab_entry) = entry.tabs.get_mut(tab) else {
                    return false;
                };
                if entry.status == Some(CommandStatus::Failure)
                    || tab_entry.status == Some(CommandStatus::Failure)
                {
                    return false;
                }
                if entry.status == Some(CommandStatus::Alert)
                    && tab_entry.status == Some(CommandStatus::Alert)
                {
                    return false;
                }
                entry.status = Some(CommandStatus::Alert);
                tab_entry.status = Some(CommandStatus::Alert);
                true
            });
            if changed {
                cx.notify();
            }
        }
    }

    /// The note space a rule's `note` names; `*` is the active note, or the first one.
    fn rule_note_space(&self, note: &str, cx: &App) -> Option<usize> {
        let spaces = self.spaces.set.read(cx);
        if note == "*" {
            if let Some(active) = self.spaces.active
                && spaces.get(active).is_some_and(SpaceEntry::is_topical)
            {
                return Some(active);
            }
            return spaces.iter().position(SpaceEntry::is_topical);
        }
        spaces
            .iter()
            .position(|entry| entry.is_topical() && entry.name() == note)
    }

    /// Append Markdown to a note space's document at its end.
    fn append_note_markdown(
        &mut self,
        space: usize,
        markdown: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((editor, _)) = self.ensure_document(space, window, cx) else {
            return;
        };
        let text = format!("\n\n{markdown}\n");
        editor.update(cx, |state, cx| {
            if state.select_end(cx).is_ok() {
                state.paste(gpui_kit::ClipboardItem::new_string(text), false, cx);
                state.reveal_caret(cx);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(plain: &str) -> CommandBlock {
        CommandBlock {
            command: "scan".to_owned(),
            exit_code: Some(0),
            output: Vec::new(),
            plain: plain.to_owned(),
            duration: None,
            truncated: false,
        }
    }

    #[test]
    fn a_rule_matches_its_lines_and_builds_a_note_callout() {
        let file = tempfile::tempdir().expect("temp dir");
        let path = file.path().join("rules.toml");
        std::fs::write(
            &path,
            "[[rules]]\nname = \"errors\"\npattern = \"(?i)error|failed\"\nalert = true\nnote = \"Findings\"\n",
        )
        .expect("rules file");
        let rules = load_rules(&path);
        assert_eq!(rules.len(), 1);
        let lines = matching_lines(
            &rules[0],
            &block("ok\nError: bad\nstill fine\nfailed hard\n"),
        );
        assert_eq!(lines, vec!["Error: bad", "failed hard"]);
        assert!(rules[0].alert);
        assert_eq!(rules[0].note.as_deref(), Some("Findings"));
        let note = rule_note(&rules[0], "scan", &lines);
        assert!(note.starts_with("> [!warning] rule: errors · `scan`"));
        assert!(note.contains("> Error: bad"));
    }

    #[test]
    fn an_invalid_pattern_is_skipped_without_losing_the_other_rules() {
        let file = tempfile::tempdir().expect("temp dir");
        let path = file.path().join("rules.toml");
        std::fs::write(
            &path,
            "[[rules]]\nname = \"broken\"\npattern = \"(\"\n\n[[rules]]\nname = \"ok\"\npattern = \"ok\"\n",
        )
        .expect("rules file");
        let rules = load_rules(&path);
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].name, "ok");
    }

    #[test]
    fn rules_live_beside_the_variables_file() {
        let path = rules_path(Some(Path::new("/project/.voidterm/vars.toml")));
        assert_eq!(path, Some(PathBuf::from("/project/.voidterm/rules.toml")));
        assert_eq!(rules_path(None), None);
    }
}
