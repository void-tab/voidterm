//! The palette's sections: the core commands, the extensions, and the context rows.

use super::*;
use crate::shortcuts;

impl Workspace {
    /// The palette's groups: the core commands first, then the extensions'.
    ///
    /// The core categories are drawn in a fixed order. An extension's rows follow
    /// under their own headings, so an extension never mixes into a core group.
    pub(super) fn palette_sections(
        &self,
        terminal: Option<&Entity<TerminalView>>,
        cx: &App,
    ) -> Vec<PaletteSection> {
        let mut core: Vec<PaletteSection> = Vec::new();
        let mut extensions: Vec<PaletteSection> = Vec::new();
        for command in self.core_commands.iter() {
            // A quickshell settles into a note, and a selection is inserted
            // into one: terminal mode has neither, so the commands that need a
            // note are not listed.
            if !self.holds_notes() && NOTE_COMMANDS.contains(&command.id.as_str()) {
                continue;
            }
            let category = command
                .category
                .clone()
                .unwrap_or_else(|| SharedString::from("Commands"));
            push_section(
                &mut core,
                category,
                self.palette_row(command, Registry::Core),
            );
        }
        for command in self.plugins.commands.iter() {
            let category = command
                .category
                .clone()
                .unwrap_or_else(|| SharedString::from(EXTENSION_CATEGORY));
            push_section(
                &mut extensions,
                category,
                self.palette_row(command, Registry::Extension),
            );
        }
        for section in self.palette_context_sections(terminal, cx) {
            push_context_section(&mut core, section);
        }
        core.sort_by_key(|section| core_category_order(&section.heading));
        extensions.sort_by_key(|section| section.heading.to_string());
        core.extend(extensions);
        core
    }

    /// The palette's context rows: files under the focused root, spaces, and the
    /// focused terminal's recent commands.
    pub(super) fn palette_context_sections(
        &self,
        terminal: Option<&Entity<TerminalView>>,
        cx: &App,
    ) -> Vec<PaletteSection> {
        let mut sections = Vec::new();
        // The Files section is here from the start so the palette opens at once; its
        // rows are filled in when the off-thread walk lands.
        sections.push(PaletteSection {
            heading: SharedString::from("Files"),
            rows: Vec::new(),
        });

        let spaces_entity = self.spaces.set.read(cx);
        let mut space_rows = Vec::new();
        for (index, entry) in spaces_entity.iter().enumerate() {
            let name = entry.name().to_owned();
            let (icon, mut keywords) = if entry.is_topical() {
                (
                    IconName::NotebookPen,
                    vec![SharedString::from("note"), SharedString::from("document")],
                )
            } else if entry.is_remote() {
                (IconName::Server, vec![SharedString::from("remote")])
            } else {
                (IconName::Folder, vec![SharedString::from("path")])
            };
            keywords.push(SharedString::from("space"));
            space_rows.push(PaletteRow {
                id: context_id("space", index),
                target: PaletteTarget::ActivateSpace(index),
                title: SharedString::from(name),
                icon: Some(icon),
                hint: None,
                keywords,
            });
        }
        if !space_rows.is_empty() {
            sections.push(PaletteSection {
                heading: SharedString::from("Spaces"),
                rows: space_rows,
            });
        }

        let layouts = self.available_layouts();
        if !layouts.is_empty() {
            let rows = layouts
                .into_iter()
                .enumerate()
                .map(|(index, name)| {
                    let keywords = name
                        .split(['-', '_', '.'])
                        .filter(|part| !part.is_empty())
                        .map(SharedString::from)
                        .collect();
                    PaletteRow {
                        id: context_id("layout", index),
                        target: PaletteTarget::ApplyLayout(name.clone()),
                        title: SharedString::from(name),
                        icon: Some(IconName::Save),
                        hint: None,
                        keywords,
                    }
                })
                .collect();
            sections.push(PaletteSection {
                heading: SharedString::from("Layouts"),
                rows,
            });
        }

        if let Some(terminal) = terminal {
            let mut seen = Vec::new();
            let mut command_rows = Vec::new();
            for block in terminal.read(cx).command_blocks().rev() {
                let command = block.command.trim();
                if command.is_empty() || seen.iter().any(|existing: &String| existing == command) {
                    continue;
                }
                if seen.len() >= PALETTE_RECENT_COMMANDS {
                    break;
                }
                seen.push(command.to_owned());
                let index = command_rows.len();
                let keywords: Vec<SharedString> = command
                    .split_whitespace()
                    .take(12)
                    .map(SharedString::from)
                    .collect();
                command_rows.push(PaletteRow {
                    id: context_id("history", index),
                    target: PaletteTarget::RunCommand(command.to_owned()),
                    title: SharedString::from(truncate_command(command)),
                    icon: Some(IconName::Terminal),
                    hint: Some(SharedString::from(command_hint(block))),
                    keywords,
                });
            }
            if !command_rows.is_empty() {
                sections.push(PaletteSection {
                    heading: SharedString::from("Recent commands"),
                    rows: command_rows,
                });
            }
        }

        sections
    }

    /// The palette's row for a command.
    pub(super) fn palette_row(
        &self,
        command: &crate::commands::Command<Workspace>,
        registry: Registry,
    ) -> PaletteRow {
        PaletteRow {
            id: command.id.clone(),
            target: PaletteTarget::Command {
                id: command.id.clone(),
                args: serde_json::Value::Null,
                registry,
            },
            title: command.title.clone(),
            icon: command.icon,
            hint: shortcuts::for_command(&command.id).map(|keys| shortcuts::label(&keys)),
            keywords: command_keywords(&command.id),
        }
    }
}
