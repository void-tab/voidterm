//! Attention routing: unread command outcomes, desktop toasts, and the next-command jump.
//!
//! A command that finishes while its pane is not the focused pane of the active window
//! leaves an outcome on its space and tab, with the exit code and duration in the sidebar.
//! The same outcome is queued for the next-command chord; focusing the pane consumes it.
//! Only a tab the user opted in from its context menu notifies on command finish.
//! A bell in an unfocused pane takes the same route. Nothing notifies for a focused pane.

use super::*;

/// One unread command outcome the next-command chord can jump to.
#[derive(Clone)]
pub(super) struct CommandAttention {
    pub(super) space: usize,
    pub(super) tab: usize,
    pub(super) terminal: Entity<TerminalView>,
}

impl Workspace {
    /// Record a command that finished while the user was elsewhere: dot, sidebar detail,
    /// desktop toast, and the jump queue. Tabs only notify after the user opts in.
    pub(super) fn announce_command(
        &mut self,
        space: usize,
        tab: usize,
        terminal: &Entity<TerminalView>,
        exit_code: Option<i32>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // The pane's own tick filters by the cached focus state; check the live window
        // too, so a command finishing in the focused pane of the active window never
        // leaves a dot or sends a desktop toast.
        let focused = window.is_window_active()
            && self.spaces.active == Some(space)
            && self.active_tab_of(space, cx) == tab
            && terminal.read(cx).is_focused(window);
        if focused {
            return;
        }
        let status = match exit_code {
            Some(0) | None => CommandStatus::Success,
            Some(_) => CommandStatus::Failure,
        };
        let block = terminal.read(cx).last_command_block().cloned();
        let detail = outcome_detail(exit_code, block.as_ref());
        let changed = self.spaces.set.update(cx, |spaces, _| {
            let Some(entry) = spaces.get_mut(space) else {
                return false;
            };
            let Some(tab_entry) = entry.tabs.get_mut(tab) else {
                return false;
            };
            let changed = entry.status != Some(status)
                || tab_entry.status != Some(status)
                || entry.status_detail.as_ref() != Some(&detail);
            entry.status = Some(status);
            entry.status_detail = Some(detail.clone());
            tab_entry.status = Some(status);
            changed
        });
        self.remember_attention(space, tab, terminal);
        let command = block
            .as_ref()
            .map(|block| block.command.trim().to_owned())
            .filter(|command| !command.is_empty())
            .unwrap_or_else(|| terminal.read(cx).tab_title());
        let space_name = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .map(|entry| entry.name().to_owned())
            .unwrap_or_default();
        let summary = match status {
            CommandStatus::Failure => "Command failed",
            CommandStatus::Success => "Command finished",
            CommandStatus::Alert => "Command needs attention",
        };
        let body = format!("{command}\n{detail} · {space_name}");
        if self.tab_notifies_on_finish(space, tab, cx) {
            crate::notify::desktop_notification(&self.notify_program, summary, &body);
        }
        if changed {
            cx.notify();
        }
    }

    /// Whether the tab opted in to command-finish notifications from its context menu.
    fn tab_notifies_on_finish(&self, space: usize, tab: usize, cx: &App) -> bool {
        self.spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.tabs.get(tab))
            .is_some_and(|tab| tab.notify_on_finish)
    }

    /// Toggle whether commands finishing in the tab the caller names notify the user.
    pub(in crate::workspace) fn toggle_tab_notify(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let changed = self.spaces.set.update(cx, |spaces, _| {
            let Some(tab) = spaces
                .get_mut(space)
                .and_then(|entry| entry.tabs.get_mut(index))
            else {
                return false;
            };
            tab.notify_on_finish = !tab.notify_on_finish;
            true
        });
        if changed {
            cx.notify();
        }
    }

    /// Mark an unfocused pane whose shell or connection closed.
    pub(super) fn announce_session_closed(
        &mut self,
        space: usize,
        tab: usize,
        terminal: &Entity<TerminalView>,
        (exit_code, signal): (Option<i32>, Option<i32>),
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let focused = window.is_window_active()
            && self.spaces.active == Some(space)
            && self.active_tab_of(space, cx) == tab
            && terminal.read(cx).is_focused(window);
        if focused {
            return;
        }
        let (status, detail) = match (exit_code, signal) {
            (Some(0), _) => (CommandStatus::Success, "process exited"),
            (Some(_), _) => (CommandStatus::Failure, "process exited with an error"),
            (None, Some(_)) => (CommandStatus::Failure, "process terminated by a signal"),
            (None, None) => (CommandStatus::Alert, "connection closed"),
        };
        let detail = SharedString::from(detail);
        let changed = self.spaces.set.update(cx, |spaces, _| {
            let Some(entry) = spaces.get_mut(space) else {
                return false;
            };
            let Some(tab_entry) = entry.tabs.get_mut(tab) else {
                return false;
            };
            let changed = entry.status != Some(status)
                || tab_entry.status != Some(status)
                || entry.status_detail.as_ref() != Some(&detail);
            entry.status = Some(status);
            entry.status_detail = Some(detail.clone());
            tab_entry.status = Some(status);
            changed
        });
        self.remember_attention(space, tab, terminal);
        if changed {
            cx.notify();
        }
    }

    /// Route a bell from an unfocused pane to its space and tab.
    pub(super) fn announce_bell(
        &mut self,
        space: usize,
        tab: usize,
        terminal: &Entity<TerminalView>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let focused = self.spaces.active == Some(space)
            && terminal.read(cx).is_focused(window)
            && window.is_window_active();
        if focused {
            return;
        }
        let detail = SharedString::from("bell");
        let changed = self.spaces.set.update(cx, |spaces, _| {
            let Some(entry) = spaces.get_mut(space) else {
                return false;
            };
            let Some(tab_entry) = entry.tabs.get_mut(tab) else {
                return false;
            };
            let changed = entry.status != Some(CommandStatus::Alert)
                || tab_entry.status != Some(CommandStatus::Alert)
                || entry.status_detail.as_ref() != Some(&detail);
            entry.status = Some(CommandStatus::Alert);
            entry.status_detail = Some(detail.clone());
            tab_entry.status = Some(CommandStatus::Alert);
            changed
        });
        self.remember_attention(space, tab, terminal);
        if !window.is_window_active() || self.spaces.active != Some(space) {
            let space_name = self
                .spaces
                .set
                .read(cx)
                .get(space)
                .map(|entry| entry.name().to_owned())
                .unwrap_or_default();
            let title = terminal.read(cx).tab_title();
            crate::notify::desktop_notification(
                &self.notify_program,
                "Bell",
                &format!("{title} · {space_name}"),
            );
        }
        if changed {
            cx.notify();
        }
    }

    /// Route a desktop-notification sequence (OSC 9 / OSC 777) through the configured
    /// notifier, naming the pane so a notification from a background tab makes sense.
    pub(super) fn announce_notification(
        &mut self,
        space: usize,
        terminal: &Entity<TerminalView>,
        title: &str,
        body: &str,
        cx: &mut Context<Self>,
    ) {
        let space_name = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .map(|entry| entry.name().to_owned())
            .unwrap_or_default();
        let tab_title = terminal.read(cx).tab_title();
        let summary = if title.trim().is_empty() {
            format!("{tab_title} · {space_name}")
        } else {
            title.to_owned()
        };
        let detail = if body.trim().is_empty() {
            format!("{tab_title} · {space_name}")
        } else {
            body.to_owned()
        };
        crate::notify::desktop_notification(&self.notify_program, &summary, &detail);
    }

    /// Add an outcome to the jump queue, keeping one entry per terminal.
    fn remember_attention(&mut self, space: usize, tab: usize, terminal: &Entity<TerminalView>) {
        self.attention.retain(|entry| entry.terminal != *terminal);
        self.attention.push_back(CommandAttention {
            space,
            tab,
            terminal: terminal.clone(),
        });
        while self.attention.len() > 64 {
            self.attention.pop_front();
        }
    }

    /// Forget queued outcomes for a terminal the user has focused.
    pub(super) fn dismiss_attention(&mut self, terminal: &Entity<TerminalView>) {
        self.attention.retain(|entry| entry.terminal != *terminal);
    }

    /// Jump to the next unfinished outcome across spaces.
    pub(super) fn next_attention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // First use the queue in completion order.
        while let Some(entry) = self.attention.pop_front() {
            let Some((space, tab)) = self.tab_of_terminal(&entry.terminal, cx) else {
                continue;
            };
            if space != entry.space || tab != entry.tab {
                continue;
            }
            self.focus_attention(space, tab, &entry.terminal, window, cx);
            return;
        }
        // A bell or rule may have left a dot without a queued entry: scan spaces after the
        // active one, wrapping around, and take the first tab with an outcome.
        let count = self.spaces.set.read(cx).len();
        if count == 0 {
            return;
        }
        let start = self.spaces.active.map_or(0, |active| (active + 1) % count);
        for offset in 0..count {
            let space = (start + offset) % count;
            let found = self.spaces.set.read(cx).get(space).and_then(|entry| {
                entry
                    .tabs
                    .iter()
                    .enumerate()
                    .find(|(_, tab)| tab.status.is_some())
                    .map(|(tab, _)| tab)
            });
            let Some(tab) = found else {
                continue;
            };
            let terminal = self
                .spaces
                .set
                .read(cx)
                .get(space)
                .and_then(|entry| entry.tabs.get(tab))
                .and_then(|tab| tab.terminals().into_iter().next());
            if let Some(terminal) = terminal {
                self.focus_attention(space, tab, &terminal, window, cx);
                return;
            }
        }
    }

    fn focus_attention(
        &mut self,
        space: usize,
        tab: usize,
        terminal: &Entity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate(space, window, cx);
        self.select_tab(tab, window, cx);
        terminal.read(cx).focus_handle(cx).focus(window, cx);
        self.clear_space_status(space, cx);
        self.clear_active_tab_status(space, cx);
        self.dismiss_attention(terminal);
        cx.notify();
    }
}

/// The sidebar dot's label: exit code and duration of the last finished command.
fn outcome_detail(exit_code: Option<i32>, block: Option<&CommandBlock>) -> SharedString {
    let mut parts = Vec::new();
    if let Some(code) = exit_code {
        parts.push(format!("exit {code}"));
    }
    if let Some(duration) = block.and_then(|block| block.duration) {
        parts.push(format_duration(duration));
    }
    SharedString::from(parts.join(" · "))
}

fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs_f64();
    if seconds >= 60.0 {
        format!("{}m {:.0}s", duration.as_secs() / 60, seconds % 60.0)
    } else if seconds >= 1.0 {
        format!("{seconds:.1}s")
    } else {
        format!("{}ms", duration.as_millis())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcome_detail_names_exit_code_and_duration() {
        let block = CommandBlock {
            command: "run".to_owned(),
            exit_code: Some(1),
            output: Vec::new(),
            plain: String::new(),
            duration: Some(Duration::from_millis(1250)),
            truncated: false,
        };
        assert_eq!(outcome_detail(Some(1), Some(&block)), "exit 1 · 1.2s");
        assert_eq!(
            outcome_detail(
                None,
                Some(&CommandBlock {
                    duration: Some(Duration::from_millis(42)),
                    ..block.clone()
                })
            ),
            "42ms"
        );
    }
}
