//! Keyboard movement through the switcher's visible rows, the cursor's fallback when the
//! lists change, and acceptance of the highlighted row.

use super::super::spaces::same_path;
use super::super::*;
use super::SwitcherTarget;

impl Workspace {
    /// The rows the arrow keys move through, top to bottom.
    pub(in crate::workspace) fn switcher_targets(&self) -> Vec<SwitcherTarget> {
        let props = self.switcher_props();
        let mut targets: Vec<SwitcherTarget> = props
            .projects
            .iter()
            .map(|project| SwitcherTarget::Project(project.path.clone()))
            .collect();
        targets.push(SwitcherTarget::Terminal);
        targets.push(SwitcherTarget::AllToggle);
        if props.all_expanded {
            targets.extend(
                props
                    .all
                    .iter()
                    .map(|project| SwitcherTarget::Project(project.path.clone())),
            );
        }
        if !props.archived.is_empty() {
            targets.push(SwitcherTarget::ArchivedToggle);
            if props.archived_expanded {
                targets.extend(
                    props
                        .archived
                        .iter()
                        .map(|project| SwitcherTarget::Project(project.path.clone())),
                );
            }
        }
        targets
    }

    /// The project rows the selector can click, top to bottom, across every unfolded group.
    pub(in crate::workspace) fn switcher_visible_projects(&self) -> Vec<PathBuf> {
        self.switcher_targets()
            .into_iter()
            .filter_map(|target| match target {
                SwitcherTarget::Project(path) => Some(path),
                SwitcherTarget::Terminal
                | SwitcherTarget::AllToggle
                | SwitcherTarget::ArchivedToggle => None,
            })
            .collect()
    }

    /// Keep the keyboard cursor on a row that is still drawn after the lists change.
    pub(in crate::workspace) fn ensure_switcher_cursor(&mut self) {
        if !self.switcher.visible {
            return;
        }
        let targets = self.switcher_targets();
        if self
            .switcher
            .cursor
            .as_ref()
            .is_some_and(|cursor| targets.contains(cursor))
        {
            return;
        }
        let fallback = self.switcher_default_target();
        self.switcher.cursor = if targets.contains(&fallback) {
            Some(fallback)
        } else {
            targets.into_iter().next()
        };
    }

    /// Move the switcher's keyboard focus by `delta` through the visible rows.
    ///
    /// Only the highlight moves: opening a project or switching modes starts shells,
    /// restores sessions, and reads files, so crossing several rows must not do that
    /// work for every row passed. Enter commits the highlighted row.
    pub(in crate::workspace) fn move_switcher_cursor(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets = self.switcher_targets();
        if targets.is_empty() {
            return;
        }
        let current = self
            .switcher
            .cursor
            .as_ref()
            .and_then(|cursor| targets.iter().position(|target| target == cursor));
        let next = match (current, delta.signum()) {
            (Some(index), sign) => {
                (index as isize + sign + targets.len() as isize) % targets.len() as isize
            }
            (None, _) if delta < 0 => targets.len() as isize - 1,
            (None, _) => 0,
        };
        let Some(target) = targets.get(next as usize).cloned() else {
            return;
        };
        if self.switcher.visible {
            self.switcher.cursor = Some(target);
            self.tabs.sidebar_focus = None;
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    /// Enter in the switcher: close it on the already-highlighted row, or unfold All projects.
    pub(in crate::workspace) fn enter_switcher_cursor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.switcher.cursor.clone() else {
            return;
        };
        match target {
            SwitcherTarget::Terminal => {
                if self.project.is_some() {
                    let root = self
                        .project
                        .as_ref()
                        .map(|project| project.root.clone())
                        .unwrap_or_else(|| self.work_dir.clone());
                    self.open_terminal_mode(&root, window, cx);
                }
                self.switcher.visible = false;
                self.switcher.cursor = None;
                self.clear_switcher_selection();
                self.tabs.sidebar_focus = None;
                self.focus_active_tab(window, cx);
                cx.notify();
            }
            SwitcherTarget::Project(path) => {
                let already = self
                    .project
                    .as_ref()
                    .is_some_and(|project| same_path(&project.root, &path));
                if !already {
                    self.open_project_path(&path, window, cx);
                }
                self.switcher.visible = false;
                self.switcher.cursor = None;
                self.clear_switcher_selection();
                self.tabs.sidebar_focus = None;
                self.focus_active_tab(window, cx);
                cx.notify();
            }
            SwitcherTarget::AllToggle => {
                self.switcher.all_expanded = !self.switcher.all_expanded;
                cx.notify();
            }
            SwitcherTarget::ArchivedToggle => {
                self.switcher.archived_expanded = !self.switcher.archived_expanded;
                cx.notify();
            }
        }
    }

    /// Left in the switcher: fold an expanded All projects or Archived group.
    pub(in crate::workspace) fn collapse_switcher_cursor(&mut self, cx: &mut Context<Self>) {
        match self.switcher.cursor {
            Some(SwitcherTarget::AllToggle) if self.switcher.all_expanded => {
                self.switcher.all_expanded = false;
                cx.notify();
            }
            Some(SwitcherTarget::ArchivedToggle) if self.switcher.archived_expanded => {
                self.switcher.archived_expanded = false;
                cx.notify();
            }
            _ => {}
        }
    }
}
