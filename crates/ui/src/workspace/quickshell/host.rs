//! Opening and hosting quickshells: the workspace's live shells, their tabs,
//! syncing them to the note's blocks, and seeding their input.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Subscription};
use markdown_editor::BlockId;

use super::super::{Pane, Tab, Workspace};

use crate::terminal_view::quickshell::{Quickshell, QuickshellEvent};

/// Where a quickshell lives: the space's master note, or a Markdown file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum QuickshellTarget {
    Master,
    File(PathBuf),
}

/// A quickshell in a space's note.
pub(in crate::workspace) struct LiveQuickshell {
    /// The quickshell the block shows.
    pub(in crate::workspace) shell: Entity<Quickshell>,
    /// The quickshell has not taken the keyboard yet.
    pub(in crate::workspace) wants_focus: bool,
    /// The quickshell's events, delivered to the workspace.
    pub(in crate::workspace) _events: Subscription,
}

/// The quickshells of a space.
#[derive(Default)]
pub(in crate::workspace) struct Quickshells {
    /// One quickshell per block in the master note.
    pub(in crate::workspace) shells: HashMap<BlockId, LiveQuickshell>,
    /// One quickshell per block in a Markdown file, keyed by the file's path.
    pub(in crate::workspace) files: HashMap<PathBuf, HashMap<BlockId, LiveQuickshell>>,
}

impl Quickshells {
    /// The quickshell in `shell`, with its target and block.
    pub(in crate::workspace) fn find(
        &self,
        shell: &Entity<Quickshell>,
    ) -> Option<(QuickshellTarget, BlockId)> {
        if let Some((block, _)) = self.shells.iter().find(|(_, live)| live.shell == *shell) {
            return Some((QuickshellTarget::Master, *block));
        }
        for (path, map) in &self.files {
            if let Some((block, _)) = map.iter().find(|(_, live)| live.shell == *shell) {
                return Some((QuickshellTarget::File(path.clone()), *block));
            }
        }
        None
    }

    /// Every live quickshell in the space, master note and files alike.
    pub(in crate::workspace) fn live_mut(&mut self) -> impl Iterator<Item = &mut LiveQuickshell> {
        self.shells
            .values_mut()
            .chain(self.files.values_mut().flat_map(HashMap::values_mut))
    }

    /// Remove one quickshell from its target's map.
    pub(in crate::workspace) fn remove(
        &mut self,
        target: &QuickshellTarget,
        block: BlockId,
    ) -> Option<LiveQuickshell> {
        match target {
            QuickshellTarget::Master => self.shells.remove(&block),
            QuickshellTarget::File(path) => {
                let removed = self.files.get_mut(path).and_then(|map| map.remove(&block));
                if self.files.get(path).is_some_and(HashMap::is_empty) {
                    self.files.remove(path);
                }
                removed
            }
        }
    }
}

/// A quickshell that lives in a tab.
pub(in crate::workspace) struct TabQuickshell {
    /// The quickshell the tab shows.
    pub(in crate::workspace) shell: Entity<Quickshell>,
    /// The space whose note the quickshell belongs to.
    pub(in crate::workspace) space: usize,
    /// Whether the block lives in the master note or a Markdown file.
    pub(in crate::workspace) target: QuickshellTarget,
    /// The block the quickshell came from: its transcript settles back into
    /// that block. `None` for a quickshell the user opened in the space's
    /// menu — it stands for no block.
    pub(in crate::workspace) block: Option<BlockId>,
    /// The quickshell's events, delivered to the workspace.
    pub(in crate::workspace) _events: Subscription,
}

/// Expand `{{name}}` placeholders in a quickshell block's seed text.
///
/// A placeholder is replaced only when the project has that variable with a non-empty
/// value; an unknown or empty variable stays verbatim, visible in the shell's input line
/// for the user to fill in before pressing Enter. Values are not rescanned, so a value
/// containing braces cannot expand into another placeholder.
pub(super) fn expand_variables(template: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        let Some(close) = after.find("}}") else {
            out.push_str(&rest[open..]);
            return out;
        };
        let raw = &rest[open..open + 2 + close + 2];
        let name = after[..close].trim();
        let value = if plugin::variables::is_valid_name(name) {
            lookup(name).filter(|value| !value.is_empty())
        } else {
            None
        };
        match value {
            Some(value) => out.push_str(&value),
            None => out.push_str(raw),
        }
        rest = &after[close + 2..];
    }
    out.push_str(rest);
    out
}

impl Workspace {
    /// A new quickshell in the note.
    ///
    /// The block the caret is in becomes a quickshell; if the caret is in a
    /// paragraph, a quickshell opens in its place. Either way the note shows
    /// a shell, and the shell settles into a code block when it is done.
    pub(in crate::workspace) fn new_quickshell(&mut self, cx: &mut Context<Self>) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let Some((editor, scroll, target)) = self.active_note_editor(space, cx) else {
            return;
        };
        editor.update(cx, |editor, cx| {
            if let Some(info) = editor.code_block_at_caret() {
                let _ = editor.set_quickshell(info.block, true, cx);
                return;
            }
            let _ = editor.run(
                markdown_editor::EditorCommand::SetCodeBlock {
                    lang: Some(markdown_editor::QUICKSHELL.into()),
                },
                cx,
            );
        });
        match target {
            QuickshellTarget::Master => self.sync_quickshells(space, cx),
            QuickshellTarget::File(path) => {
                self.sync_markdown_quickshells(space, &path, editor, scroll, cx);
            }
        }
    }

    /// The note editor in the active tab: a Markdown file when one is showing,
    /// otherwise the space's master note.
    fn active_note_editor(
        &self,
        space: usize,
        cx: &App,
    ) -> Option<(
        Entity<markdown_editor::BlockEditorState>,
        gpui_kit::ScrollHandle,
        QuickshellTarget,
    )> {
        let entry = self.space(space, cx)?;
        let tab = entry.tabs.get(self.active_tab_of(space, cx))?;
        if let Some(view) = tab.panes().into_iter().find_map(|pane| match pane {
            Pane::Markdown(view) if view.read(cx).raw_view().is_none() => Some(view),
            _ => None,
        }) {
            let view = view.read(cx);
            return Some((
                view.state.clone(),
                view.scroll.clone(),
                QuickshellTarget::File(view.path.clone()),
            ));
        }
        let document = self.document(space, cx)?;
        Some((
            document.state.clone(),
            document.scroll.clone(),
            QuickshellTarget::Master,
        ))
    }

    /// Start a quickshell for the note's code block: the block becomes one.
    ///
    /// The note then shows a shell in the block's place, seeded with the
    /// block's text, in the note's project path: the user edits the command
    /// there and presses Enter to run it.
    pub(in crate::workspace) fn start_quickshell(
        &mut self,
        space: usize,
        block: BlockId,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self
            .document(space, cx)
            .map(|document| document.state.clone())
        else {
            return;
        };
        editor.update(cx, |editor, cx| {
            if let Err(error) = editor.set_quickshell(block, true, cx) {
                tracing::error!(?error, "quickshell: could not make the block a quickshell");
            }
        });
        cx.notify();
    }

    /// The quickshell of a space's block, when it has one.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::workspace) fn quickshell_of(
        &self,
        space: usize,
        block: BlockId,
        cx: &App,
    ) -> Option<Entity<Quickshell>> {
        self.spaces
            .set
            .read(cx)
            .get(space)?
            .quickshells
            .shells
            .get(&block)
            .map(|live| live.shell.clone())
    }

    /// The quickshells of a space, with the label each one shows.
    pub(in crate::workspace) fn quickshells(
        &self,
        space: usize,
        cx: &App,
    ) -> HashMap<BlockId, (Entity<Quickshell>, String)> {
        self.spaces
            .set
            .read(cx)
            .get(space)
            .map(|entry| {
                entry
                    .quickshells
                    .shells
                    .iter()
                    .map(|(block, live)| {
                        let label = live.shell.read(cx).label();
                        (*block, (live.shell.clone(), label))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The quickshells of a Markdown file, with the label each one shows.
    pub(in crate::workspace) fn markdown_quickshells(
        &self,
        space: usize,
        path: &Path,
        cx: &App,
    ) -> HashMap<BlockId, (Entity<Quickshell>, String)> {
        self.spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.quickshells.files.get(path))
            .map(|shells| {
                shells
                    .iter()
                    .map(|(block, live)| {
                        let label = live.shell.read(cx).label();
                        (*block, (live.shell.clone(), label))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The quickshell of a Markdown file's block, when it has one.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::workspace) fn quickshell_of_markdown(
        &self,
        space: usize,
        path: &Path,
        block: BlockId,
        cx: &App,
    ) -> Option<Entity<Quickshell>> {
        self.spaces
            .set
            .read(cx)
            .get(space)?
            .quickshells
            .files
            .get(path)?
            .get(&block)
            .map(|live| live.shell.clone())
    }

    /// Open a quickshell in its own tab.
    ///
    /// A quickshell is not only for a note: the user can open one beside the
    /// note, run something in it, and it settles into the note when it is done.
    pub(in crate::workspace) fn open_quickshell(&mut self, space: usize, cx: &mut Context<Self>) {
        let cwd = self.space_root(space, cx);
        let shell = self.shell.clone();
        let quickshell = cx.new(|cx| Quickshell::new_in(&shell, &cwd, cx));
        // The shell lives in a tab: it takes the pane and scrolls its history.
        quickshell.update(cx, |shell, cx| shell.set_in_tab(true, cx));
        let events = cx.subscribe(
            &quickshell,
            |workspace, quickshell, event: &QuickshellEvent, cx| {
                workspace.quickshell_event(quickshell, *event, cx);
            },
        );
        self.documents.quickshell_tabs.push(TabQuickshell {
            shell: quickshell.clone(),
            space,
            target: QuickshellTarget::Master,
            block: None,
            _events: events,
        });
        let added = self.spaces.set.update(cx, |spaces, _| {
            // Another window may have closed the space.
            let entry = spaces.get_mut(space)?;
            entry.tabs.push(Tab::pane(Pane::Quickshell(quickshell)));
            Some(entry.tabs.len() - 1)
        });
        let Some(added) = added else {
            return;
        };
        self.set_active_tab(space, added);
        self.overlays.menu = None;
        cx.notify();
    }

    /// Open a note's quickshell in a tab of its own.
    ///
    /// The shell leaves the note for the tab: the block keeps its place in
    /// the note, and the transcript settles back into it when the shell is
    /// done — a quickshell always settles into the block it came from.
    pub(in crate::workspace) fn open_quickshell_in_tab(
        &mut self,
        space: usize,
        target: QuickshellTarget,
        block: BlockId,
        cx: &mut Context<Self>,
    ) {
        let live = self.spaces.set.update(cx, |spaces, _| {
            spaces
                .get_mut(space)
                .and_then(|entry| entry.quickshells.remove(&target, block))
        });
        let Some(live) = live else {
            return;
        };
        let shell = live.shell.clone();
        // The shell leaves the note for the tab: it takes the pane now, and
        // scrolls its history like any other shell. The note does not follow
        // it any more.
        shell.update(cx, |shell, cx| {
            shell.set_note_scroll(None);
            shell.set_in_tab(true, cx);
        });
        self.documents.quickshell_tabs.push(TabQuickshell {
            shell: shell.clone(),
            space,
            target,
            block: Some(block),
            _events: live._events,
        });
        let added = self.spaces.set.update(cx, |spaces, _| {
            // Another window may have closed the space.
            let entry = spaces.get_mut(space)?;
            entry.tabs.push(Tab::pane(Pane::Quickshell(shell)));
            Some(entry.tabs.len() - 1)
        });
        let Some(added) = added else {
            return;
        };
        self.set_active_tab(space, added);
        self.overlays.menu = None;
        cx.notify();
    }

    /// Open a quickshell for every quickshell block that has none, and close
    /// the shells whose block is no longer one.
    ///
    /// The note's quickshells are the document's business: what the document
    /// says is a quickshell, the workspace keeps a shell for it.
    pub(in crate::workspace) fn sync_quickshells(&mut self, space: usize, cx: &mut Context<Self>) {
        let Some((editor, scroll)) = self
            .document(space, cx)
            .map(|document| (document.state.clone(), document.scroll.clone()))
        else {
            return;
        };
        let live = editor.read(cx).quickshell_blocks();
        // A block that is no longer a quickshell loses its shell.
        let stale: Vec<BlockId> = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .map(|entry| {
                entry
                    .quickshells
                    .shells
                    .keys()
                    .filter(|block| !live.contains(block))
                    .copied()
                    .collect()
            })
            .unwrap_or_default();
        if !stale.is_empty() {
            self.spaces.set.update(cx, |spaces, _| {
                // Another window may have closed the space.
                let Some(entry) = spaces.get_mut(space) else {
                    return;
                };
                for block in stale {
                    entry.quickshells.shells.remove(&block);
                }
            });
        }
        // A quickshell block without a shell gets one.
        let cwd = self.space_root(space, cx);
        let shell = self.shell.clone();
        for block in live {
            if self
                .spaces
                .set
                .read(cx)
                .get(space)
                .is_some_and(|entry| entry.quickshells.shells.contains_key(&block))
            {
                continue;
            }
            // A block whose shell is in a tab keeps that shell: the note
            // does not make a second one.
            if self
                .documents
                .quickshell_tabs
                .iter()
                .any(|tab| tab.block == Some(block) && tab.target == QuickshellTarget::Master)
            {
                continue;
            }
            let quickshell = cx.new(|cx| Quickshell::new_in(&shell, &cwd, cx));
            let events = cx.subscribe(
                &quickshell,
                |workspace, quickshell, event: &QuickshellEvent, cx| {
                    workspace.quickshell_event(quickshell, *event, cx);
                },
            );
            // The note follows the shell's growth: the shell knows the note's
            // scroller.
            quickshell.update(cx, |shell, _| shell.set_note_scroll(Some(scroll.clone())));
            // The shell is seeded with the block's text: the user edits the
            // command there before running it. Project variables fill `{{name}}`
            // placeholders; unknown or empty ones stay visible.
            let seed = editor
                .read(cx)
                .code_block_at(block)
                .map(|info| info.text)
                .unwrap_or_default();
            let seed = expand_variables(&seed, |name| {
                self.variables
                    .get(name)
                    .map(|variable| variable.value.to_text())
            });
            quickshell.update(cx, |shell, _| shell.write_input(&seed));
            self.spaces.set.update(cx, |spaces, _| {
                // Another window may have closed the space.
                let Some(entry) = spaces.get_mut(space) else {
                    return;
                };
                entry.quickshells.shells.insert(
                    block,
                    LiveQuickshell {
                        shell: quickshell,
                        wants_focus: true,
                        _events: events,
                    },
                );
            });
        }
    }

    /// Start a quickshell for a code block in a Markdown file.
    pub(in crate::workspace) fn start_markdown_quickshell(
        &mut self,
        space: usize,
        path: &Path,
        editor: Entity<markdown_editor::BlockEditorState>,
        scroll: gpui_kit::ScrollHandle,
        block: BlockId,
        cx: &mut Context<Self>,
    ) {
        editor.update(cx, |editor, cx| {
            if let Err(error) = editor.set_quickshell(block, true, cx) {
                tracing::error!(?error, "quickshell: could not make the block a quickshell");
            }
        });
        self.sync_markdown_quickshells(space, path, editor, scroll, cx);
        cx.notify();
    }

    /// Open a quickshell for every quickshell block in a Markdown file that
    /// has none, and close the shells whose block is no longer one.
    pub(in crate::workspace) fn sync_markdown_quickshells(
        &mut self,
        space: usize,
        path: &Path,
        editor: Entity<markdown_editor::BlockEditorState>,
        scroll: gpui_kit::ScrollHandle,
        cx: &mut Context<Self>,
    ) {
        let live = editor.read(cx).quickshell_blocks();
        let stale: Vec<BlockId> = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.quickshells.files.get(path))
            .map(|shells| {
                shells
                    .keys()
                    .filter(|block| !live.contains(block))
                    .copied()
                    .collect()
            })
            .unwrap_or_default();
        if !stale.is_empty() {
            self.spaces.set.update(cx, |spaces, _| {
                let Some(entry) = spaces.get_mut(space) else {
                    return;
                };
                for block in stale {
                    entry
                        .quickshells
                        .remove(&QuickshellTarget::File(path.to_path_buf()), block);
                }
            });
        }
        let cwd = self.space_root(space, cx);
        let shell = self.shell.clone();
        for block in live {
            if self
                .spaces
                .set
                .read(cx)
                .get(space)
                .and_then(|entry| entry.quickshells.files.get(path))
                .is_some_and(|shells| shells.contains_key(&block))
            {
                continue;
            }
            if self.documents.quickshell_tabs.iter().any(|tab| {
                tab.block == Some(block) && tab.target == QuickshellTarget::File(path.to_path_buf())
            }) {
                continue;
            }
            let quickshell = cx.new(|cx| Quickshell::new_in(&shell, &cwd, cx));
            let events = cx.subscribe(
                &quickshell,
                |workspace, quickshell, event: &QuickshellEvent, cx| {
                    workspace.quickshell_event(quickshell, *event, cx);
                },
            );
            quickshell.update(cx, |shell, _| shell.set_note_scroll(Some(scroll.clone())));
            let seed = editor
                .read(cx)
                .code_block_at(block)
                .map(|info| info.text)
                .unwrap_or_default();
            let seed = expand_variables(&seed, |name| {
                self.variables
                    .get(name)
                    .map(|variable| variable.value.to_text())
            });
            quickshell.update(cx, |shell, _| shell.write_input(&seed));
            self.spaces.set.update(cx, |spaces, _| {
                let Some(entry) = spaces.get_mut(space) else {
                    return;
                };
                entry
                    .quickshells
                    .files
                    .entry(path.to_path_buf())
                    .or_default()
                    .insert(
                        block,
                        LiveQuickshell {
                            shell: quickshell,
                            wants_focus: true,
                            _events: events,
                        },
                    );
            });
        }
    }
}
