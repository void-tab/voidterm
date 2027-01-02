//! Plugin host services: terminal, session, and note operations and their commands.

use super::*;

impl Workspace {
    /// Terminal, session, clipboard, transfer, and note commands from a plugin.
    pub(super) fn handle_plugin_terminal_command(
        &mut self,
        command: crate::plugin_ui::UiCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::plugin_ui::UiCommand;
        match command {
            UiCommand::TerminalList { reply } => {
                let sessions: Vec<serde_json::Value> = self
                    .plugin_terminals(cx)
                    .iter()
                    .map(|(id, terminal)| {
                        let view = terminal.read(cx);
                        serde_json::json!({
                            "id": id,
                            "kind": if view.is_remote() { "remote" } else { "local" },
                            "title": view.tab_title(),
                            "cwd": view.cwd().or_else(|| view.remote_cwd()),
                        })
                    })
                    .collect();
                let _ = reply.send(Ok(serde_json::json!({ "sessions": sessions })));
            }
            UiCommand::TerminalGet { id, reply } => {
                let _ = reply.send(self.plugin_terminal_summary(&id, cx));
            }
            UiCommand::TerminalSnapshot { id, rows, reply } => {
                let _ = reply.send(self.plugin_terminal_snapshot(&id, rows, cx));
            }
            UiCommand::TerminalWrite { id, bytes, reply } => {
                let _ = reply.send(self.plugin_terminal_write(&id, &bytes, cx));
            }
            UiCommand::TerminalSendLine { id, text, reply } => {
                let _ = reply.send(self.plugin_terminal_send_line(&id, &text, cx));
            }
            UiCommand::TerminalPaste { id, text, reply } => {
                let _ = reply.send(self.plugin_terminal_paste(&id, &text, cx));
            }
            UiCommand::TerminalFocus { id, reply } => {
                let _ = reply.send(self.plugin_terminal_focus(&id, window, cx));
            }
            UiCommand::TerminalSelection { id, reply } => {
                let _ = reply.send(self.plugin_terminal_selection(&id, cx));
            }
            UiCommand::TerminalCopy { id, reply } => {
                let _ = reply.send(self.plugin_terminal_copy(&id, cx));
            }
            UiCommand::SessionCreate {
                kind,
                cwd,
                title,
                reply,
            } => {
                let _ = reply.send(self.plugin_session_create(&kind, cwd, title, window, cx));
            }
            UiCommand::SessionAttach {
                connection,
                title,
                reply,
            } => {
                let _ = reply.send(self.plugin_attach_connection(connection, title, window, cx));
            }
            UiCommand::ClipboardRead { reply } => {
                // Some platforms refuse a clipboard read that no gesture asked for; say so
                // instead of handing the plugin an empty string.
                let text = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .ok_or_else(|| "the clipboard is not readable".to_owned());
                let _ = reply.send(text.map(|text| serde_json::json!({ "text": text })));
            }
            UiCommand::ClipboardWrite { text, reply } => {
                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
                let _ = reply.send(Ok(serde_json::json!({})));
            }
            UiCommand::TransferSession { id, reply } => {
                let _ = reply.send(self.plugin_transfer_session(&id, cx));
            }
            UiCommand::NotesAppend {
                plugin,
                space,
                markdown,
                reply,
            } => {
                let _ = reply.send(self.plugin_notes_append(&plugin, &space, &markdown, cx));
            }
            UiCommand::NotesFinding {
                plugin,
                kind,
                title,
                detail,
                host,
                severity,
                reply,
            } => {
                let _ = reply.send(self.plugin_notes_finding(
                    &plugin,
                    Finding {
                        kind,
                        title,
                        detail,
                        host,
                        severity,
                    },
                    cx,
                ));
            }
            _ => {}
        }
    }
}

/// The terminal of `spaces` whose session carries `id`.
///
/// The space set is an entity of its own, so a plugin view that draws a terminal while
/// the window paints can read it without borrowing the window's workspace.
pub(super) fn terminal_by_session(
    spaces: &SpaceSet,
    id: &str,
    cx: &App,
) -> Option<Entity<TerminalView>> {
    spaces
        .terminals()
        .into_iter()
        .find(|terminal| terminal.read(cx).session_id() == id)
}

impl Workspace {
    /// Every terminal of every space, with the id plugins address it by.
    pub(super) fn plugin_terminals(&self, cx: &App) -> Vec<(String, Entity<TerminalView>)> {
        let spaces = self.spaces.set.read(cx);
        let mut terminals = Vec::new();
        for terminal in spaces.terminals() {
            let id = terminal.read(cx).session_id().to_owned();
            terminals.push((id, terminal));
        }
        terminals
    }

    /// The terminal with this id.
    ///
    /// A plugin's view embeds a terminal by naming its session, so the lookup is the way
    /// the window answers that name.
    pub(crate) fn plugin_terminal(&self, id: &str, cx: &App) -> Option<Entity<TerminalView>> {
        terminal_by_session(self.spaces.set.read(cx), id, cx)
    }

    /// One terminal's summary.
    fn plugin_terminal_summary(&self, id: &str, cx: &App) -> Result<serde_json::Value, String> {
        let terminal = self
            .plugin_terminal(id, cx)
            .ok_or_else(|| format!("unknown terminal `{id}`"))?;
        let view = terminal.read(cx);
        Ok(serde_json::json!({
            "id": id,
            "kind": if view.is_remote() { "remote" } else { "local" },
            "title": view.tab_title(),
            "cwd": view.cwd().or_else(|| view.remote_cwd()),
            "wire": if view.is_remote() { "remote" } else { "cooked" },
        }))
    }

    /// One terminal's visible screen.
    fn plugin_terminal_snapshot(
        &self,
        id: &str,
        rows: Option<u32>,
        cx: &App,
    ) -> Result<serde_json::Value, String> {
        let terminal = self
            .plugin_terminal(id, cx)
            .ok_or_else(|| format!("unknown terminal `{id}`"))?;
        let snapshot = terminal.read(cx).plugin_snapshot(rows)?;
        Ok(serde_json::json!({
            "text": snapshot.text,
            "cursor": { "row": snapshot.cursor_row, "col": snapshot.cursor_col },
            "size": { "rows": snapshot.rows, "cols": snapshot.cols },
            "cwd": snapshot.cwd,
            "title": snapshot.title,
            "wire": snapshot.wire,
            "recording": false,
        }))
    }

    /// Write bytes into one terminal.
    fn plugin_terminal_write(
        &self,
        id: &str,
        bytes: &[u8],
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, String> {
        let terminal = self
            .plugin_terminal(id, cx)
            .ok_or_else(|| format!("unknown terminal `{id}`"))?;
        terminal.update(cx, |view, _| view.plugin_write(bytes))?;
        Ok(serde_json::json!({}))
    }

    /// Run a line in one terminal.
    fn plugin_terminal_send_line(
        &self,
        id: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, String> {
        let terminal = self
            .plugin_terminal(id, cx)
            .ok_or_else(|| format!("unknown terminal `{id}`"))?;
        terminal.update(cx, |view, _| view.plugin_send_line(text))?;
        Ok(serde_json::json!({}))
    }

    /// Paste text into one terminal.
    fn plugin_terminal_paste(
        &self,
        id: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, String> {
        let terminal = self
            .plugin_terminal(id, cx)
            .ok_or_else(|| format!("unknown terminal `{id}`"))?;
        terminal.update(cx, |view, _| view.plugin_paste(text))?;
        Ok(serde_json::json!({}))
    }

    /// Focus one terminal.
    fn plugin_terminal_focus(
        &self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, String> {
        let terminal = self
            .plugin_terminal(id, cx)
            .ok_or_else(|| format!("unknown terminal `{id}`"))?;
        let focus = terminal.read(cx).focus_handle(cx);
        focus.focus(window, cx);
        Ok(serde_json::json!({}))
    }

    /// One terminal's selection.
    fn plugin_terminal_selection(&self, id: &str, cx: &App) -> Result<serde_json::Value, String> {
        let terminal = self
            .plugin_terminal(id, cx)
            .ok_or_else(|| format!("unknown terminal `{id}`"))?;
        let text = terminal
            .read(cx)
            .selection_snippet()
            .map(|snippet| snippet.plain)
            .unwrap_or_default();
        Ok(serde_json::json!({ "text": text }))
    }

    /// Copy one terminal's selection to the clipboard.
    fn plugin_terminal_copy(
        &self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, String> {
        let terminal = self
            .plugin_terminal(id, cx)
            .ok_or_else(|| format!("unknown terminal `{id}`"))?;
        terminal.update(cx, |view, cx| view.copy_selection(cx));
        Ok(serde_json::json!({}))
    }

    /// Open a new terminal session in the active space.
    fn plugin_session_create(
        &mut self,
        kind: &str,
        cwd: Option<String>,
        title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, String> {
        if kind != "local" {
            return Err(format!("session kind `{kind}` is not available"));
        }
        let space = self
            .spaces
            .active
            .ok_or_else(|| "no space is open".to_owned())?;
        let root = match cwd {
            Some(cwd) => std::path::PathBuf::from(cwd),
            None => self.space_root(space, cx),
        };
        // The tab the new one opens beside keeps the pane that held its keyboard.
        self.remember_focused_pane(window, cx);
        let terminal = self.new_terminal(&root, window, cx);
        let id = terminal.read(cx).session_id().to_owned();
        if let Some(title) = title {
            terminal.update(cx, |view, cx| {
                view.set_user_title(Some(SharedString::from(title)), cx)
            });
        }
        // `new_terminal` only creates and wires the view; without this the session exists
        // but no tab shows it.
        let added = self.spaces.set.update(cx, |spaces, _| {
            // Another window may have closed the space.
            let entry = spaces.get_mut(space)?;
            entry.tabs.push(Tab::terminal(terminal));
            Some(entry.tabs.len() - 1)
        });
        let Some(added) = added else {
            return Err("no space is open".to_owned());
        };
        self.set_active_tab(space, added);
        self.overlays.menu = None;
        cx.notify();
        Ok(serde_json::json!({ "id": id }))
    }

    /// Attach an accepted listener connection as a terminal tab.
    fn plugin_attach_connection(
        &mut self,
        connection: net::ConnectionHandle,
        title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, String> {
        if self.spaces.active.is_none() {
            self.create_path_space(window, cx);
        }
        let space = self
            .spaces
            .active
            .ok_or_else(|| "no space is open".to_owned())?;
        let label = title.unwrap_or_else(|| connection.peer.to_string());
        // The tab the new one opens beside keeps the pane that held its keyboard.
        self.remember_focused_pane(window, cx);
        let pane = TerminalView::prepare_connection(
            connection.from_peer,
            connection.to_peer,
            connection.close,
            window,
            cx,
        )
        .map_err(|error| error.to_string())?;
        let terminal = cx.new(|cx| TerminalView::new_connection(pane, label, window, cx));
        self.wire_terminal(terminal.clone(), window, cx);
        let id = terminal.read(cx).session_id().to_owned();
        let added = self.spaces.set.update(cx, |spaces, _| {
            // Another window may have closed the space.
            let entry = spaces.get_mut(space)?;
            entry.tabs.push(Tab::terminal(terminal));
            Some(entry.tabs.len() - 1)
        });
        let Some(added) = added else {
            return Err("no space is open".to_owned());
        };
        self.set_active_tab(space, added);
        self.overlays.menu = None;
        cx.notify();
        Ok(serde_json::json!({ "id": id }))
    }

    /// The session a transfer runs in: the terminal's own shell or SSH client.
    fn plugin_transfer_session(
        &self,
        id: &str,
        cx: &App,
    ) -> Result<crate::plugin_transfers::TransferSession, String> {
        let terminal = self
            .plugin_terminal(id, cx)
            .ok_or_else(|| format!("unknown terminal `{id}`"))?;
        let view = terminal.read(cx);
        if let Some(alias) = view.remote_host() {
            let remote = self
                .remotes
                .iter()
                .find(|candidate| candidate.alias() == alias)
                .cloned()
                .unwrap_or_else(|| crate::ssh::Remote::ssh_config(alias));
            let socket = crate::ssh::control_socket(&remote.id);
            let first = !socket.exists();
            let command = crate::ssh::remote_command(&self.ssh_program, &remote, &socket, first)?;
            return Ok(crate::plugin_transfers::TransferSession::remote(command));
        }
        let cwd = view.cwd().map(std::path::PathBuf::from);
        Ok(crate::plugin_transfers::TransferSession::local(
            &self.shell,
            cwd,
        ))
    }

    /// Append Markdown to one of the project's notes.
    ///
    /// The block is attributed to the plugin that wrote it, and the open editor is
    /// refreshed so the note appears right away.
    fn plugin_notes_append(
        &mut self,
        plugin: &PluginId,
        space: &str,
        markdown: &str,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, String> {
        let path = self.note_path_or_create(space)?;
        let block = format!(
            "\n> [!note] plugin · {plugin}\n\n{markdown}\n",
            plugin = plugin.as_str(),
        );
        append_to_note(&path, &block)?;
        self.refresh_document(space, cx);
        Ok(serde_json::json!({ "space": space }))
    }

    /// Record a finding in the project notes.
    fn plugin_notes_finding(
        &mut self,
        plugin: &PluginId,
        finding: Finding,
        cx: &mut Context<Self>,
    ) -> Result<serde_json::Value, String> {
        let Finding {
            kind,
            title,
            detail,
            host,
            severity,
        } = finding;
        let severity = severity.as_deref().unwrap_or("info");
        if !SEVERITIES.contains(&severity) {
            return Err(format!(
                "unknown severity `{severity}`; expected one of {}",
                SEVERITIES.join(", ")
            ));
        }
        let space = self.finding_space()?;
        let path = self.note_path(&space)?;
        let id = ulid::Ulid::generate().to_string();
        let mut markdown = format!(
            "\n> [!note] plugin · {plugin}\n\n## {severity}: {title}\n\n",
            plugin = plugin.as_str(),
        );
        markdown.push_str(&format!("- kind: `{kind}`\n"));
        if let Some(host) = host.as_deref() {
            markdown.push_str(&format!("- host: `{host}`\n"));
        }
        markdown.push_str(&format!("- id: `{id}`\n\n"));
        if !detail.is_empty() {
            markdown.push_str(&detail);
            markdown.push('\n');
        }
        append_to_note(&path, &markdown)?;
        self.refresh_document(&space, cx);
        Ok(serde_json::json!({ "id": id, "space": space }))
    }

    /// Reload the open editor of the note a plugin wrote to.
    fn refresh_document(&mut self, slug: &str, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self
            .spaces
            .set
            .read(cx)
            .iter()
            .filter(|entry| entry.topical().is_some_and(|space| space.slug == slug))
            .map(|entry| entry.id)
            .collect();
        let Some(index) = self.spaces.set.read(cx).iter().position(|entry| {
            ids.contains(&entry.id) && self.documents.editors.contains_key(&entry.id)
        }) else {
            return;
        };
        let Some(state) = self
            .document(index, cx)
            .map(|document| document.state.clone())
        else {
            return;
        };
        let Some(space) = self
            .space(index, cx)
            .and_then(|entry| entry.topical())
            .cloned()
        else {
            return;
        };
        let text = self
            .project
            .as_ref()
            .map(|project| project.read_space(&space))
            .unwrap_or_default();
        let body = split_space_text(&text).body;
        state.update(cx, |state, cx| {
            let _ = state.set_source(&body, cx);
        });
    }

    /// The file backing one of the project's notes, creating the note when it is new.
    fn note_path_or_create(&mut self, space: &str) -> Result<std::path::PathBuf, String> {
        if let Ok(path) = self.note_path(space) {
            return Ok(path);
        }
        let project = self
            .project
            .as_mut()
            .ok_or_else(|| "no project is open".to_owned())?;
        let created = project
            .create_space(space)
            .map_err(|error| error.to_string())?;
        Ok(created.path)
    }

    /// The file backing one of the project's notes.
    fn note_path(&self, space: &str) -> Result<std::path::PathBuf, String> {
        let project = self
            .project
            .as_ref()
            .ok_or_else(|| "no project is open".to_owned())?;
        let wanted = space.trim();
        let found = project
            .spaces()
            .iter()
            .find(|candidate| {
                candidate.slug == wanted || candidate.name.eq_ignore_ascii_case(wanted)
            })
            .ok_or_else(|| format!("unknown note `{wanted}`"))?;
        Ok(found.path.clone())
    }

    /// The note findings are recorded in.
    ///
    /// The `findings` note is used when the project has one; otherwise the first note is.
    /// A project without notes gets a `findings` note of its own.
    fn finding_space(&mut self) -> Result<String, String> {
        let project = self
            .project
            .as_ref()
            .ok_or_else(|| "no project is open".to_owned())?;
        if let Some(space) = project
            .spaces()
            .iter()
            .find(|space| space.slug.eq_ignore_ascii_case("findings"))
            .or_else(|| project.spaces().first())
        {
            return Ok(space.slug.clone());
        }
        let project = self
            .project
            .as_mut()
            .ok_or_else(|| "no project is open".to_owned())?;
        let created = project
            .create_space("Findings")
            .map_err(|error| error.to_string())?;
        Ok(created.slug)
    }
}

/// The severities a finding may carry.
const SEVERITIES: [&str; 5] = ["info", "low", "medium", "high", "critical"];

/// One finding a plugin recorded.
pub(crate) struct Finding {
    pub(crate) kind: String,
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) host: Option<String>,
    pub(crate) severity: Option<String>,
}

/// Append Markdown to a note, creating it when it does not exist.
fn append_to_note(path: &std::path::Path, markdown: &str) -> Result<(), String> {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|error| format!("could not open `{}`: {error}", path.display()))?;
    file.write_all(markdown.as_bytes())
        .map_err(|error| format!("could not write `{}`: {error}", path.display()))?;
    Ok(())
}
