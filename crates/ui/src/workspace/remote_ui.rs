//! Remote connection authentication and the remote folder browser.

use super::overlays::{Modal, modal};
use super::remote::{remote_join, remote_parent_path};
use super::*;

use crate::primitives;

impl Workspace {
    /// Open settings straight on the add-remote form.
    pub(in crate::workspace) fn open_add_remote_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings_at(SettingsSection::Remotes, window, cx);
        if let Some(name) = self
            .overlays
            .settings_panel
            .as_ref()
            .map(|panel| panel.remote_form.name.clone())
        {
            name.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    /// Open the folder picker for the active remote space or project.
    pub(in crate::workspace) fn open_remote_folder_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self
            .remote_project_context()
            .map(|(id, _, _)| id)
            .or_else(|| {
                self.active_space_entry(cx)
                    .and_then(|entry| entry.remote_id().cloned())
            });
        if let Some(id) = id {
            self.begin_remote_folder(&id, window, cx);
        }
    }

    /// Open the remote folder browser, first authenticating through the temporary terminal
    /// overlay when the control master is missing.
    pub(in crate::workspace) fn begin_remote_folder(
        &mut self,
        id: &RemoteId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(remote) = self.remote_by_id(id).cloned() else {
            return;
        };
        let socket = crate::ssh::control_socket(&remote.id);
        // A remote space already has a terminal bringing up the control master; the
        // browser retries until its agent is ready instead of opening another SSH
        // authentication terminal on top of the live space.
        let active_remote_space = self
            .active_space_entry(cx)
            .is_some_and(|entry| entry.remote_id() == Some(&remote.id));
        if socket.exists() || active_remote_space {
            self.begin_remote_folder_browser(&remote.id, cx);
            return;
        }
        self.begin_auth(&remote, AuthIntent::OpenRemoteFolder, window, cx);
    }

    /// Start the temporary SSH terminal that creates the remote's control master, then
    /// run `pending` once the socket exists.
    pub(in crate::workspace) fn begin_auth(
        &mut self,
        remote: &Remote,
        pending: AuthIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let socket = crate::ssh::control_socket(&remote.id);
        let pane = match TerminalView::prepare_remote(
            &self.ssh_program,
            remote,
            &socket,
            true,
            window,
            cx,
        ) {
            Ok(pane) => pane,
            Err(error) => {
                self.overlays.error = Some(SharedString::from(format!(
                    "Could not start SSH for {}: {error}",
                    remote.name
                )));
                cx.notify();
                return;
            }
        };
        let terminal = cx.new(|cx| TerminalView::new_remote(pane, remote, window, cx));
        terminal.read(cx).focus_handle(cx).focus(window, cx);
        let expected_id = remote.id.clone();
        self.overlays.auth = Some(AuthOverlay {
            remote_id: remote.id.clone(),
            name: remote.name.clone(),
            target: remote.ssh.host.clone(),
            socket: socket.clone(),
            terminal,
            pending,
            error: None,
        });
        cx.spawn_in(window, async move |workspace, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let keep_polling = cx
                    .update(|window, cx| {
                        workspace.update(cx, |workspace, cx| {
                            let Some(auth) = workspace.overlays.auth.as_ref() else {
                                return false;
                            };
                            if auth.remote_id != expected_id || auth.socket != socket {
                                return false;
                            }
                            if auth.socket.exists() {
                                let pending = auth.pending.clone();
                                let id = auth.remote_id.clone();
                                workspace.overlays.auth = None;
                                match pending {
                                    AuthIntent::OpenRemoteFolder => {
                                        workspace.begin_remote_folder_browser(&id, cx);
                                    }
                                    AuthIntent::OpenRemoteProject {
                                        root,
                                        create_missing,
                                    } => {
                                        workspace.open_remote_project_inner(
                                            &id,
                                            &root,
                                            None,
                                            create_missing,
                                            window,
                                            cx,
                                        );
                                    }
                                }
                                cx.notify();
                                return false;
                            }
                            if auth.terminal.read(cx).is_closed() {
                                if let Some(auth) = workspace.overlays.auth.as_mut()
                                    && auth.error.is_none()
                                {
                                    auth.error = Some(SharedString::from(
                                        "Connection failed. Check the terminal output and retry.",
                                    ));
                                }
                                cx.notify();
                                return false;
                            }
                            true
                        })
                        .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if !keep_polling {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Put the auth overlay's connection error on screen when its SSH command exits without
    /// creating the control socket.
    fn note_auth_exit(&mut self, cx: &mut Context<Self>) {
        let Some(auth) = self.overlays.auth.as_mut() else {
            return;
        };
        if auth.error.is_some() || auth.socket.exists() {
            return;
        }
        if auth.terminal.read(cx).is_closed() {
            auth.error = Some(SharedString::from(
                "Connection failed. Check the terminal output and retry.",
            ));
            cx.notify();
        }
    }

    fn retry_auth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(auth) = self.overlays.auth.take() else {
            return;
        };
        match auth.pending {
            AuthIntent::OpenRemoteFolder => {
                self.begin_remote_folder(&auth.remote_id, window, cx);
            }
            AuthIntent::OpenRemoteProject {
                root,
                create_missing,
            } => {
                self.open_remote_project_inner(
                    &auth.remote_id,
                    &root,
                    None,
                    create_missing,
                    window,
                    cx,
                );
            }
        }
    }

    fn cancel_auth(&mut self, cx: &mut Context<Self>) {
        self.overlays.auth = None;
        cx.notify();
    }

    pub(in crate::workspace) fn auth_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.note_auth_exit(cx);
        let auth = self.overlays.auth.as_ref()?;
        let title = SharedString::from(format!("Connect to {}", auth.name));
        let meta = Some(SharedString::from(auth.target.clone()));
        let error = auth.error.clone();
        let terminal = auth.terminal.clone();
        let workspace = cx.entity();
        let cancel = {
            let workspace = workspace.clone();
            Rc::new(move |_window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| workspace.cancel_auth(cx));
            }) as WindowCallback
        };
        let retry = {
            let workspace = workspace.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| workspace.retry_auth(window, cx));
            }) as WindowCallback
        };
        let cancel_button = cancel.clone();
        let mut content = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .line_height(px(18.0))
                    .text_size(px(11.5))
                    .text_color(color(theme::muted()))
                    .child(
                        "Answer the SSH prompt below. This overlay closes when the control master is ready.",
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(320.0))
                    .rounded(px(theme::RADIUS))
                    .border_1()
                    .border_color(color(theme::border()))
                    .overflow_hidden()
                    .child(terminal),
            );
        if let Some(error) = error {
            content = content.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(11.5))
                    .text_color(color(theme::error()))
                    .child(
                        Icon::new(IconName::CircleAlert)
                            .size(px(13.0))
                            .text_color(color(theme::error())),
                    )
                    .child(error),
            );
        }
        let actions = vec![
            primitives::tool_button("auth-cancel")
                .label("Cancel")
                .secondary()
                .on_click(move |_, window, cx| cancel_button(window, cx))
                .into_any_element(),
            primitives::tool_button("auth-retry")
                .label("Retry")
                .primary()
                .on_click(move |_, window, cx| retry(window, cx))
                .into_any_element(),
        ];
        Some(modal(Modal {
            icon: IconName::Server,
            width: 760.0,
            title,
            meta,
            content: vec![content.into_any_element()],
            actions,
            backdrop: cancel,
            keys: None,
        }))
    }

    fn begin_remote_folder_browser(&mut self, id: &RemoteId, cx: &mut Context<Self>) {
        let Some(remote) = self.remote_by_id(id).cloned() else {
            return;
        };
        let socket = crate::ssh::control_socket(&remote.id);
        if !socket.exists() {
            self.overlays.error = Some(SharedString::from(format!(
                "{} is not connected yet.",
                remote.name
            )));
            cx.notify();
            return;
        }
        self.overlays.remote_folder = Some(RemoteFolderBrowser {
            remote_id: remote.id.clone(),
            name: remote.name.clone(),
            path: "~".to_owned(),
            entries: Vec::new(),
            recent: self
                .remote_projects_store
                .recent_for(&remote.id, 6)
                .into_iter()
                .map(|project| (project.name, project.root))
                .collect(),
            loading: true,
            error: None,
            retries: 0,
        });
        self.load_remote_folder(&remote.id, "~", cx);
    }

    /// Load one directory into the remote folder browser.
    fn load_remote_folder(&mut self, id: &RemoteId, path: &str, cx: &mut Context<Self>) {
        let Some(remote) = self.remote_by_id(id).cloned() else {
            return;
        };
        let socket = crate::ssh::control_socket(&remote.id);
        if let Some(agent) = self.agent_for_host(&remote, &socket, cx) {
            let rpc = agent.rpc();
            self.documents.remote_folder_request += 1;
            let request = self.documents.remote_folder_request;
            let id_work = remote.id.clone();
            let path_work = path.to_owned();
            cx.spawn(async move |workspace, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        rpc.list_dir_with_hidden(&path_work, false)
                            .map_err(|error| error.to_string())
                    })
                    .await;
                workspace
                    .update(cx, |workspace, cx| {
                        if workspace.documents.remote_folder_request != request {
                            return;
                        }
                        let Some(browser) = workspace
                            .overlays
                            .remote_folder
                            .as_mut()
                            .filter(|browser| browser.remote_id == id_work)
                        else {
                            return;
                        };
                        match result {
                            Ok(listing) => {
                                browser.path = listing.path.clone();
                                browser.entries = listing
                                    .entries
                                    .into_iter()
                                    .filter(|entry| entry.is_dir)
                                    .map(|entry| {
                                        let path = remote_join(&listing.path, &entry.name);
                                        (entry.name, path)
                                    })
                                    .collect();
                                browser.loading = false;
                                browser.error = None;
                                browser.retries = 0;
                            }
                            Err(error) => {
                                browser.loading = false;
                                browser.error = Some(SharedString::from(error));
                            }
                        }
                        cx.notify();
                    })
                    .ok();
            })
            .detach();
            return;
        }
        let Some(browser) = self.overlays.remote_folder.as_mut() else {
            return;
        };
        browser.loading = true;
        browser.retries = browser.retries.saturating_add(1);
        if browser.retries > 40 {
            browser.loading = false;
            browser.error = Some(SharedString::from("The remote agent is not connected yet."));
            cx.notify();
            return;
        }
        let weak = cx.weak_entity();
        let id = remote.id.clone();
        let path = path.to_owned();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = weak.update(cx, |workspace, _cx| {
                if workspace
                    .overlays
                    .remote_folder
                    .as_ref()
                    .is_some_and(|browser| browser.remote_id == id && browser.loading)
                {
                    workspace.load_remote_folder(&id, &path, _cx);
                }
            });
        })
        .detach();
    }

    fn navigate_remote_folder(&mut self, id: RemoteId, path: String, cx: &mut Context<Self>) {
        if let Some(browser) = self.overlays.remote_folder.as_mut() {
            if browser.remote_id != id {
                return;
            }
            browser.loading = true;
            browser.error = None;
        }
        self.load_remote_folder(&id, &path, cx);
        cx.notify();
    }

    fn close_remote_folder(&mut self, cx: &mut Context<Self>) {
        self.overlays.remote_folder = None;
        cx.notify();
    }

    pub(in crate::workspace) fn remote_folder_overlay(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let browser = self.overlays.remote_folder.clone()?;
        let workspace = cx.entity();
        let close = {
            let workspace = workspace.clone();
            Rc::new(move |_window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| workspace.close_remote_folder(cx));
            }) as WindowCallback
        };
        let open_this = {
            let workspace = workspace.clone();
            let id = browser.remote_id.clone();
            let path = browser.path.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_remote_project(&id, &path, window, cx);
                });
            }) as WindowCallback
        };
        let close_button = close.clone();
        let mut content = div().flex().flex_col().gap(px(8.0));
        if !browser.recent.is_empty() {
            let mut recent = div().flex().flex_col().gap(px(2.0));
            recent = recent.child(
                div()
                    .text_size(px(10.5))
                    .text_color(color(theme::dim()))
                    .child("Recent folders"),
            );
            for (index, (name, root)) in browser.recent.iter().enumerate() {
                let workspace = workspace.clone();
                let id = browser.remote_id.clone();
                let target = root.clone();
                recent = recent.child(
                    div()
                        .id(("remote-folder-recent", index))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(theme::RADIUS))
                        .cursor_pointer()
                        .hover(|style| style.bg(color(theme::surface_hover())))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            workspace.update(cx, |workspace, cx| {
                                workspace.overlays.remote_folder = None;
                                workspace.open_remote_project(&id, &target, window, cx);
                            });
                        })
                        .child(
                            Icon::new(IconName::Folder)
                                .size(px(13.0))
                                .text_color(color(theme::muted())),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .min_w(px(0.0))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(color(theme::text()))
                                        .child(name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(color(theme::muted()))
                                        .child(root.clone()),
                                ),
                        ),
                );
            }
            content = content.child(recent);
        }
        content = content.child(
            div()
                .text_size(px(11.5))
                .text_color(color(theme::muted()))
                .child(browser.path.clone()),
        );
        if let Some(error) = browser.error.clone() {
            content = content.child(
                div()
                    .text_size(px(11.5))
                    .text_color(color(theme::error()))
                    .child(error),
            );
        }
        if browser.loading {
            content = content.child(
                div()
                    .text_size(px(11.5))
                    .text_color(color(theme::dim()))
                    .child("Reading remote folders…"),
            );
        } else {
            let mut list = div()
                .id("remote-folder-list")
                .flex()
                .flex_col()
                .gap(px(2.0))
                .max_h(px(260.0))
                .overflow_y_scroll();
            if browser.path != "/" {
                let parent = remote_parent_path(&browser.path);
                let id = browser.remote_id.clone();
                let target = parent.clone();
                let navigate = {
                    let workspace = workspace.clone();
                    Rc::new(move |_window: &mut Window, cx: &mut App| {
                        workspace.update(cx, |workspace, cx| {
                            workspace.navigate_remote_folder(id.clone(), target.clone(), cx);
                        });
                    }) as WindowCallback
                };
                list = list.child(
                    div()
                        .id("remote-folder-parent")
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(theme::RADIUS))
                        .cursor_pointer()
                        .hover(|style| style.bg(color(theme::surface_hover())))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            navigate(window, cx);
                        })
                        .child("..")
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(color(theme::muted()))
                                .child(parent),
                        ),
                );
            }
            for (index, (name, path)) in browser.entries.iter().enumerate() {
                let id = browser.remote_id.clone();
                let target = path.clone();
                let navigate = {
                    let workspace = workspace.clone();
                    Rc::new(move |_window: &mut Window, cx: &mut App| {
                        workspace.update(cx, |workspace, cx| {
                            workspace.navigate_remote_folder(id.clone(), target.clone(), cx);
                        });
                    }) as WindowCallback
                };
                list = list.child(
                    div()
                        .id(("remote-folder-row", index))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(theme::RADIUS))
                        .cursor_pointer()
                        .hover(|style| style.bg(color(theme::surface_hover())))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            navigate(window, cx);
                        })
                        .child(
                            Icon::new(IconName::Folder)
                                .size(px(13.0))
                                .text_color(color(theme::muted())),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(color(theme::text()))
                                .child(name.clone()),
                        ),
                );
            }
            if browser.entries.is_empty() && browser.error.is_none() {
                list = list.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(color(theme::dim()))
                        .child("No folders here."),
                );
            }
            content = content.child(list);
        }
        let actions = vec![
            primitives::tool_button("remote-folder-cancel")
                .label("Cancel")
                .secondary()
                .on_click(move |_, window, cx| close_button(window, cx))
                .into_any_element(),
            primitives::tool_button("remote-folder-open")
                .label("Open this folder")
                .primary()
                .disabled(browser.loading)
                .on_click(move |_, window, cx| open_this(window, cx))
                .into_any_element(),
        ];
        Some(modal(Modal {
            icon: IconName::Folder,
            width: 520.0,
            title: SharedString::from("Open Folder"),
            meta: Some(SharedString::from(format!(
                "{} · {}",
                browser.name, browser.path
            ))),
            content: vec![content.into_any_element()],
            actions,
            backdrop: close,
            keys: None,
        }))
    }
}
