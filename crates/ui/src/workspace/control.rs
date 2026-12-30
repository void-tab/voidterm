//! Control requests from the local socket, applied to a window.
//!
//! The socket thread forwards each request to the UI thread; the request waits in the
//! window's inbox until the next render, where it is answered with the window available
//! (notes and focus need one). Every open window registers itself, and the most recent
//! live window answers.

use std::{cell::RefCell, collections::HashSet, sync::mpsc::SyncSender};

use gpui_kit::{App, WeakEntity};

use super::*;
use crate::control::{Request, Response};

/// One request waiting for the window's next render, with the client's reply channel.
pub(super) type PendingControl = (Request, SyncSender<Response>);

thread_local! {
    static WORKSPACES: RefCell<Vec<WeakEntity<Workspace>>> = const { RefCell::new(Vec::new()) };
}

/// Remember a live window so the socket can deliver control requests to it.
pub(super) fn register(workspace: WeakEntity<Workspace>) {
    WORKSPACES.with(|list| {
        let mut list = list.borrow_mut();
        list.retain(|weak| weak.upgrade().is_some());
        list.push(workspace);
    });
}

/// Hand a control request to a window and let it answer on render. A request naming a
/// session goes to a window currently showing that session's tabs, so focus and broadcast
/// act on the right window; everything else goes to the most recent live window.
pub(super) fn dispatch(request: Request, reply: SyncSender<Response>, cx: &mut App) {
    let target = request
        .params
        .get("session")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let workspace = WORKSPACES.with(|list| {
        let mut list = list.borrow_mut();
        list.retain(|weak| weak.upgrade().is_some());
        if let Some(session) = target.as_deref()
            && let Some(found) = list.iter().rev().find(|weak| {
                weak.upgrade().is_some_and(|workspace| {
                    workspace.read_with(cx, |workspace, cx| {
                        workspace
                            .spaces
                            .set
                            .read(cx)
                            .terminals()
                            .iter()
                            .any(|terminal| terminal.read(cx).session_id() == session)
                    })
                })
            })
        {
            return found.upgrade();
        }
        list.last().and_then(WeakEntity::upgrade)
    });
    let Some(workspace) = workspace else {
        let _ = reply.send(Response::err("voidterm has no open window"));
        return;
    };
    workspace.update(cx, |workspace, cx| {
        workspace.control_inbox.push((request, reply));
        cx.notify();
    });
}

impl Workspace {
    /// Answer every control request waiting on the window.
    pub(super) fn poll_control(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.control_inbox.is_empty() {
            return;
        }
        let inbox = std::mem::take(&mut self.control_inbox);
        for (request, reply) in inbox {
            let response = self.handle_control(request, window, cx);
            let _ = reply.send(response);
        }
    }

    /// Run one control request.
    pub(super) fn handle_control(
        &mut self,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Response {
        let params = &request.params;
        match request.method.as_str() {
            "session.list" => Response::ok(self.control_session_list(cx)),
            "session.run" => {
                let Some(command) = params.get("command").and_then(serde_json::Value::as_str)
                else {
                    return Response::err("session.run needs `command`");
                };
                let Some(terminal) = self.control_terminal(params, window, cx) else {
                    return Response::err("no matching terminal session");
                };
                let id = terminal.read(cx).session_id().to_owned();
                terminal.update(cx, |terminal, cx| terminal.run_command(command, cx));
                Response::ok(serde_json::json!({ "session": id }))
            }
            "session.last" => {
                let Some(terminal) = self.control_terminal(params, window, cx) else {
                    return Response::err("no matching terminal session");
                };
                let id = terminal.read(cx).session_id().to_owned();
                let Some(block) = terminal.read(cx).last_command_block().cloned() else {
                    return Response::err(format!("session {id} has no finished command"));
                };
                Response::ok(serde_json::json!({
                    "session": id,
                    "command": block.command,
                    "exit_code": block.exit_code,
                    "plain": block.plain,
                    "ansi": String::from_utf8_lossy(&block.output),
                    "duration_ms": block.duration.map(|duration| duration.as_millis() as u64),
                    "truncated": block.truncated,
                }))
            }
            "session.focus" => {
                let Some(terminal) = self.control_terminal(params, window, cx) else {
                    return Response::err("no matching terminal session");
                };
                let Some((space, tab)) = self.tab_of_terminal(&terminal, cx) else {
                    return Response::err("the session has no tab");
                };
                self.activate(space, window, cx);
                self.set_active_tab(space, tab);
                terminal.read(cx).focus_handle(cx).focus(window, cx);
                cx.notify();
                Response::ok(serde_json::json!({ "session": terminal.read(cx).session_id() }))
            }
            "note.append" => {
                let Some(text) = params.get("text").and_then(serde_json::Value::as_str) else {
                    return Response::err("note.append needs `text`");
                };
                let target = match params.get("space").and_then(serde_json::Value::as_str) {
                    Some(name) => self
                        .spaces
                        .set
                        .read(cx)
                        .iter()
                        .position(|entry| entry.is_topical() && entry.name() == name),
                    None => self.spaces.active.filter(|index| {
                        self.spaces
                            .set
                            .read(cx)
                            .get(*index)
                            .is_some_and(SpaceEntry::is_topical)
                    }),
                };
                let Some(space) = target.or_else(|| {
                    self.spaces
                        .set
                        .read(cx)
                        .iter()
                        .position(SpaceEntry::is_topical)
                }) else {
                    return Response::err("the project has no note space");
                };
                let name = self
                    .spaces
                    .set
                    .read(cx)
                    .get(space)
                    .map(|entry| entry.name().to_owned())
                    .unwrap_or_default();
                let Some((editor, _)) = self.ensure_document(space, window, cx) else {
                    return Response::err("the note could not be opened");
                };
                let body = if text.ends_with('\n') {
                    text.to_owned()
                } else {
                    format!("{text}\n")
                };
                editor.update(cx, |state, cx| {
                    if state.select_end(cx).is_err() {
                        return;
                    }
                    state.paste(gpui_kit::ClipboardItem::new_string(body), false, cx);
                    state.reveal_caret(cx);
                });
                cx.notify();
                Response::ok(serde_json::json!({ "space": name }))
            }
            "broadcast.status" => Response::ok(self.control_broadcast_status(cx)),
            "broadcast.add" => {
                let Some(terminal) = self.control_terminal(params, window, cx) else {
                    return Response::err("no matching terminal session");
                };
                if !self.broadcast.contains(&terminal) {
                    self.broadcast.toggle(terminal);
                }
                self.selection_anchor = None;
                cx.notify();
                Response::ok(self.control_broadcast_status(cx))
            }
            "broadcast.remove" => {
                let Some(terminal) = self.control_terminal(params, window, cx) else {
                    return Response::err("no matching terminal session");
                };
                self.broadcast.remove(&terminal);
                self.selection_anchor = None;
                cx.notify();
                Response::ok(self.control_broadcast_status(cx))
            }
            "broadcast.clear" => {
                self.clear_shared_selection(cx);
                Response::ok(self.control_broadcast_status(cx))
            }
            method => Response::err(format!("unknown control method `{method}`")),
        }
    }

    /// The space sets this window and the app hold: the window's own first, then every
    /// retained project and the terminal-mode set, once each.
    pub(super) fn control_sets(&self, cx: &App) -> Vec<(Entity<SpaceSet>, bool)> {
        let current = self.spaces.set.entity_id();
        let mut seen = HashSet::new();
        let mut sets = Vec::new();
        for set in std::iter::once(self.spaces.set.clone())
            .chain(super::space_set::ProjectSpaces::all(cx))
            .chain(super::space_set::TerminalSpaces::peek(cx))
        {
            let is_current = set.entity_id() == current;
            if seen.insert(set.entity_id()) {
                sets.push((set, is_current));
            }
        }
        sets
    }

    /// The terminal a control request names, or the focused one when it names none.
    fn control_terminal(
        &self,
        params: &serde_json::Value,
        window: &Window,
        cx: &App,
    ) -> Option<Entity<TerminalView>> {
        match params.get("session").and_then(serde_json::Value::as_str) {
            Some(id) => {
                for (set, _) in self.control_sets(cx) {
                    let found = set
                        .read(cx)
                        .terminals()
                        .into_iter()
                        .find(|terminal| terminal.read(cx).session_id() == id);
                    if found.is_some() {
                        return found;
                    }
                }
                None
            }
            None => self.focused_terminal(window, cx),
        }
    }

    fn control_session_list(&self, cx: &App) -> serde_json::Value {
        let active_tab = self
            .spaces
            .active
            .map(|space| self.active_tab_of(space, cx));
        let mut sessions = Vec::new();
        for (set, current) in self.control_sets(cx) {
            let spaces = set.read(cx);
            for (space_index, entry) in spaces.iter().enumerate() {
                for (tab_index, tab) in entry.tabs.iter().enumerate() {
                    for pane in tab.panes() {
                        let Pane::Terminal(terminal) = pane else {
                            continue;
                        };
                        let terminal = terminal.read(cx);
                        sessions.push(serde_json::json!({
                            "session": terminal.session_id(),
                            "title": terminal.tab_title(),
                            "cwd": terminal.cwd(),
                            "space": entry.name(),
                            "tab": tab_index,
                            "active": current
                                && self.spaces.active == Some(space_index)
                                && active_tab == Some(tab_index),
                        }));
                    }
                }
            }
        }
        serde_json::json!({ "sessions": sessions })
    }

    fn control_broadcast_status(&self, cx: &App) -> serde_json::Value {
        let members: Vec<String> = self
            .broadcast
            .targets(None)
            .into_iter()
            .map(|terminal| terminal.read(cx).session_id().to_owned())
            .collect();
        serde_json::json!({
            "sharing": self.broadcast.is_sharing(),
            "members": members,
        })
    }
}
