//! What a pane answers about itself: its identity, title, working directory, and the
//! snapshot and writes the plugin API uses.

use super::*;

impl TerminalView {
    /// The identity plugins address this terminal by.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// A snapshot of the visible screen, as the plugin API returns it.
    ///
    /// `rows` limits the text to the last rows of the screen.
    pub fn plugin_snapshot(&self, rows: Option<u32>) -> Result<TerminalSnapshot, String> {
        let terminal = self.session.terminal();
        let size = terminal.size();
        let selection = vt::Selection::new(
            vt::SelectionPoint::new(0, 0, vt::Space::Viewport),
            vt::SelectionPoint::new(
                size.cols.saturating_sub(1),
                u32::from(size.rows.saturating_sub(1)),
                vt::Space::Viewport,
            ),
        );
        let mut text = terminal
            .selection_text(selection)
            .map_err(|error| error.to_string())?;
        if let Some(rows) = rows {
            let lines: Vec<&str> = text.lines().collect();
            let keep = lines.len().saturating_sub(rows as usize);
            text = lines[keep..].join("\n");
        }
        let cursor = terminal.cursor_point().map_err(|error| error.to_string())?;
        Ok(TerminalSnapshot {
            text,
            cursor_row: cursor.y,
            cursor_col: cursor.x,
            rows: size.rows,
            cols: size.cols,
            cwd: self.cwd().or_else(|| self.remote_cwd()),
            title: self.tab_title(),
            wire: if self.is_remote() {
                "remote".to_owned()
            } else {
                "cooked".to_owned()
            },
        })
    }

    /// Whether a foreground job other than the shell is running in this terminal.
    pub(crate) fn has_running_job(&self) -> bool {
        !self.session.closed() && self.session.has_running_job()
    }

    /// Tell a program that enabled focus reporting (mode 1004) that this pane gained or
    /// lost the keyboard. Programs that did not enable the mode get nothing.
    pub(in crate::terminal_view) fn report_focus(
        &mut self,
        focus: vt::focus::Focus,
        cx: &mut Context<Self>,
    ) {
        let enabled = self
            .session
            .terminal()
            .mode(vt::Mode::FOCUS_EVENT)
            .unwrap_or(false);
        if !enabled {
            return;
        }
        let mut bytes = Vec::new();
        if let Err(error) = vt::focus::encode(focus, &mut bytes) {
            tracing::debug!(%error, "terminal: focus report encode failed");
            return;
        }
        if bytes.is_empty() {
            return;
        }
        if let Err(error) = self.session.write_raw(&bytes) {
            tracing::debug!(%error, "terminal: focus report failed");
        }
        self.tick(cx);
    }

    /// Write bytes into the terminal.
    pub fn plugin_write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.session
            .write_raw(bytes)
            .map_err(|error| error.to_string())
    }

    /// Paste text into the terminal, bracketed the way a paste is.
    pub fn plugin_paste(&mut self, text: &str) -> Result<(), String> {
        self.session.paste(text).map_err(|error| error.to_string())
    }

    /// Write a line into the terminal and press enter.
    pub fn plugin_send_line(&mut self, text: &str) -> Result<(), String> {
        self.session
            .write_raw(text.as_bytes())
            .map_err(|error| error.to_string())?;
        self.session
            .write_raw(b"\r")
            .map_err(|error| error.to_string())
    }

    /// The working directory the shell reported (OSC 7), as a path when it is one.
    pub fn cwd(&self) -> Option<String> {
        // OSC 7 from a remote shell names a path on the remote host; it must never become
        // a local path-space root. See [`Self::remote_cwd`] for the remote side.
        if self.is_remote() {
            return None;
        }
        self.reported_cwd()
    }

    /// The cwd a remote shell reported, as a path on the remote host.
    pub fn remote_cwd(&self) -> Option<String> {
        if self.reverse {
            return None;
        }
        self.reported_cwd()
    }

    fn reported_cwd(&self) -> Option<String> {
        let raw = self.session.terminal().pwd().ok().flatten()?;
        let text = String::from_utf8_lossy(&raw).into_owned();
        Some(match text.strip_prefix("file://") {
            Some(rest) => rest
                .split_once('/')
                .map_or_else(|| rest.to_owned(), |(_, path)| format!("/{path}")),
            None => text,
        })
    }

    /// The pane's title, for the tab and the pane header.
    ///
    /// A title the user typed wins. A remote tab is named after its host; a local tab is
    /// named after the process currently in the foreground, as VS Code does by default,
    /// so it follows `bash` → `zsh` → `vim` and back.
    pub fn tab_title(&self) -> String {
        if let Some(title) = self.user_title.as_deref() {
            return title.to_owned();
        }
        if let Some(remote) = &self.remote {
            if let Ok(Some(raw)) = self.session.terminal().title() {
                let title = String::from_utf8_lossy(&raw).trim().to_owned();
                if !title.is_empty() {
                    return title;
                }
            }
            return remote.name.clone();
        }
        self.process_name.as_ref().to_owned()
    }

    /// The command line of the most recent finished command block, when one was recorded.
    pub(crate) fn last_command_text(&self) -> Option<&str> {
        self.command_blocks
            .back()
            .map(|block| block.command.as_str())
    }

    /// Whether this pane is a reverse stream connection rather than an SSH client.
    pub(crate) fn is_reverse(&self) -> bool {
        self.reverse
    }

    /// Whether this pane runs an SSH client rather than a local shell.
    pub fn is_remote(&self) -> bool {
        self.remote.is_some() || self.reverse
    }

    /// Whether the foreground process in this pane runs with elevated privileges.
    pub(crate) fn elevated(&self) -> bool {
        self.elevated
    }

    /// Set the foreground privilege state for a workspace test that checks the tab tint.
    ///
    /// The next poll is pushed out and any in-flight reading invalidated, so the
    /// following frames keep the state the test asked for.
    #[cfg(test)]
    pub(crate) fn set_elevated_for_test(&mut self, elevated: bool, cx: &mut Context<Self>) {
        self.elevated = elevated;
        self.process_requests += 1;
        self.next_process_check = Instant::now() + Duration::from_secs(60);
        cx.emit(TerminalEvent::PrivilegeChanged);
    }

    /// The `~/.ssh/config` alias this pane runs on.
    pub fn remote_host(&self) -> Option<&str> {
        self.remote.as_ref().map(Remote::alias)
    }

    /// Whether the session has closed, for overlays waiting on one connection.
    pub(crate) fn is_closed(&self) -> bool {
        self.session.closed()
    }

    /// Name this terminal, or pass `None` to fall back to the process name.
    pub fn set_user_title(&mut self, title: Option<SharedString>, cx: &mut Context<Self>) {
        self.user_title = title;
        cx.notify();
    }

    /// The title the user typed, when the pane has one.
    pub fn user_title(&self) -> Option<&str> {
        self.user_title.as_deref()
    }

    /// Attach this pane to its window's broadcast group.
    pub(crate) fn set_broadcast(&mut self, broadcast: crate::broadcast::BroadcastHandle) {
        self.broadcast = broadcast;
    }
}
