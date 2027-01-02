//! The pages beside Look: Projects (the folder new projects live in and recent projects),
//! Remotes (the SSH hosts and the file they come from), Plugins, and About.

use super::super::*;

use super::actions::SettingsActions;
use super::rows::{
    settings_group, settings_note, settings_page_title, settings_row, settings_value,
};

use crate::primitives;

use gpui_kit::base::TestSupportExt as _;

/// The Projects page: the folder new projects live in, and recent projects.
pub(super) fn projects_page(
    input: &Entity<InputState>,
    config_path: SharedString,
    recent: &[PathBuf],
) -> Div {
    let field = primitives::input_frame().w_full().child(
        div().flex_1().min_w_0().h_full().child(
            Input::new(input)
                .appearance(false)
                .bordered(false)
                .h_full()
                .text_size(px(theme::UI_SIZE)),
        ),
    );

    let mut recents = div().flex().flex_col().gap(px(2.0));
    if recent.is_empty() {
        recents = recents.child(
            div()
                .text_size(px(11.5))
                .text_color(color(theme::dim()))
                .child("No projects opened yet."),
        );
    } else {
        for (index, path) in recent.iter().take(6).enumerate() {
            recents = recents.child(
                div()
                    .id(("settings-recent", index))
                    .h(px(28.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        Icon::new(IconName::Folder)
                            .size(px(13.0))
                            .text_color(color(theme::muted())),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_ellipsis()
                            .text_size(px(11.5))
                            .text_color(color(theme::muted()))
                            .child(display_path(path)),
                    ),
            );
        }
    }

    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(settings_page_title(
            IconName::Folder,
            "Projects",
            "Where the projects' data lives and where the config is written.",
        ))
        .child(settings_group(
            "Projects folder",
            None,
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(color(theme::muted()))
                        .child(
                            "A project's data lives here, one folder per working directory: the notes, the project config and the metadata. Point it at an Obsidian vault folder to keep notes there.",
                        ),
                )
                .child(field),
        ))
        .child(settings_group("Recent projects", None, recents))
        .child(settings_note(format!("Saved to {config_path}")))
}

/// The Remotes page: discovered hosts, stored remotes, visibility controls, and the
/// add/edit form.
pub(super) fn remotes_page(workspace: &Workspace, actions: &SettingsActions, cx: &App) -> Div {
    let mut rows = div().flex().flex_col();
    if workspace.remotes.is_empty() {
        rows = rows.child(
            div()
                .text_size(px(11.5))
                .text_color(color(theme::dim()))
                .child("No remotes configured yet."),
        );
    }
    for (index, remote) in workspace.remotes.iter().enumerate() {
        let connected = workspace.host_connected(&remote.id, cx);
        let stored = remote.is_stored();
        let hidden = remote.is_hidden();
        let mut badges = div().flex().flex_row().items_center().gap(px(6.0));
        badges = badges.child(if stored {
            primitives::badge(IconName::HardDrive, "Stored", theme::muted())
        } else {
            primitives::badge(IconName::Server, "SSH config", theme::muted())
        });
        if let Some(reason) = remote.hidden_reason.filter(|_| hidden) {
            badges = badges.child(primitives::badge(
                IconName::EyeOff,
                reason.label(),
                theme::muted(),
            ));
        }
        if connected {
            badges = badges.child(primitives::badge(
                IconName::CircleCheck,
                "Connected",
                theme::accent(),
            ));
        } else if hidden {
            badges = badges.child(primitives::chip("Hidden"));
        } else {
            badges = badges.child(primitives::chip("Available"));
        }

        let id = remote.id.clone();
        let toggle = Rc::clone(&actions.toggle_remote);
        let toggle_label = if hidden { "Show" } else { "Hide" };
        let connect_id = remote.id.clone();
        let connect = Rc::clone(&actions.connect_remote);
        let mut controls = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                primitives::tool_button(("settings-remote-connect", index))
                    .label(if connected { "Connected" } else { "Connect" })
                    .primary()
                    .compact()
                    .disabled(connected)
                    .on_click(move |_, window, cx| connect(connect_id.clone(), window, cx)),
            )
            .child(
                primitives::tool_button(("settings-remote-toggle", index))
                    .label(toggle_label)
                    .compact()
                    .on_click(move |_, window, cx| toggle(id.clone(), window, cx)),
            );
        if stored {
            let id = remote.id.clone();
            let edit = Rc::clone(&actions.edit_remote);
            controls = controls.child(
                primitives::tool_button(("settings-remote-edit", index))
                    .label("Edit")
                    .compact()
                    .on_click(move |_, window, cx| edit(id.clone(), window, cx)),
            );
            let id = remote.id.clone();
            let delete = Rc::clone(&actions.delete_remote);
            controls = controls.child(
                primitives::tool_button(("settings-remote-delete", index))
                    .label("Delete")
                    .compact()
                    .on_click(move |_, window, cx| delete(id.clone(), window, cx)),
            );
        }

        let meta = if remote.alias() != remote.name() {
            format!(
                "{} · {}",
                remote.alias(),
                remote.ssh.user.as_deref().unwrap_or("")
            )
            .trim_end_matches(" · ")
            .to_owned()
        } else if let Some(user) = &remote.ssh.user {
            format!("{}@{}", user, remote.alias())
        } else {
            remote.alias().to_owned()
        };
        rows = rows.child(
            div()
                .id(("settings-host", index))
                .min_h(px(40.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .py(px(4.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .min_w(px(0.0))
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    Icon::new(IconName::Server)
                                        .size(px(13.0))
                                        .text_color(color(theme::muted())),
                                )
                                .child(
                                    div()
                                        .min_w(px(0.0))
                                        .text_ellipsis()
                                        .text_size(px(12.5))
                                        .text_color(color(theme::text()))
                                        .child(remote.name().to_owned()),
                                )
                                .child(badges),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(color(theme::muted()))
                                .child(meta),
                        ),
                )
                .child(controls)
                .test_support(),
        );
    }

    let form = workspace
        .overlays
        .settings_panel
        .as_ref()
        .map(|panel| &panel.remote_form);
    let mut form_box = div().flex().flex_col().gap(px(10.0));
    if let Some(form) = form {
        if let Some(error) = form.error.clone() {
            form_box = form_box.child(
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
        let fields = [
            ("Name", &form.name),
            ("Host", &form.host),
            ("User", &form.user),
            ("Port", &form.port),
            ("Identity file", &form.identity_file),
            ("ProxyJump", &form.proxy_jump),
            ("Extra SSH arguments", &form.ssh_args),
        ];
        let mut grid = div().flex().flex_col().gap(px(8.0));
        for (index, (label, input)) in fields.into_iter().enumerate() {
            grid = grid.child(
                div()
                    .id(("settings-remote-field", index))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(primitives::eyebrow(label.to_uppercase()))
                    .child(
                        primitives::input_frame().w_full().child(
                            div().flex_1().min_w_0().h_full().child(
                                Input::new(input)
                                    .appearance(false)
                                    .bordered(false)
                                    .h_full()
                                    .text_size(px(theme::UI_SIZE)),
                            ),
                        ),
                    )
                    .test_support(),
            );
        }
        form_box = form_box.child(grid);
        let editing = form.editing.is_some();
        let save = Rc::clone(&actions.save_remote_form);
        let reset = Rc::clone(&actions.reset_remote_form);
        form_box = form_box.child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(6.0))
                .child(
                    primitives::tool_button("settings-remote-reset")
                        .label(if editing { "Cancel" } else { "Clear" })
                        .secondary()
                        .compact()
                        .on_click(move |_, window, cx| reset(window, cx)),
                )
                .child(
                    primitives::tool_button("settings-remote-save")
                        .label(if editing {
                            "Save changes"
                        } else {
                            "Add remote"
                        })
                        .primary()
                        .compact()
                        .on_click(move |_, window, cx| save(window, cx)),
                ),
        );
    }

    let reload = primitives::tool_button("settings-reload")
        .label("Reload")
        .icon(IconName::RefreshCw)
        .secondary()
        .on_click({
            let on_reload = actions.on_reload.clone();
            move |_, window, cx| on_reload(window, cx)
        });

    let store_value = display_path(&workspace.remotes_store_path);
    let config_value = display_path(&workspace.remotes_config_path);
    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(settings_page_title(
            IconName::Server,
            "Remotes",
            "Connect to an SSH host to open a remote window; choose a folder from its explorer or command palette.",
        ))
        .child(settings_group("Remotes", None, rows))
        .child(settings_group(
            if form.is_some_and(|form| form.editing.is_some()) {
                "Edit remote"
            } else {
                "Add remote"
            },
            None,
            form_box,
        ))
        .child(settings_group(
            "Remote files",
            None,
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(settings_row(
                    "Stored remotes",
                    "App-owned remotes and visibility overrides.",
                    settings_value(store_value),
                ))
                .child(div().h(px(1.0)).bg(color(theme::border())))
                .child(settings_row(
                    "SSH config",
                    "Discovered hosts stay owned by OpenSSH.",
                    settings_value(config_value),
                ))
                .child(div().h(px(1.0)).bg(color(theme::border())))
                .child(settings_row(
                    "Reload",
                    "Read both sources again, without restarting the window.",
                    reload,
                )),
        ))
}

/// The Plugins page: one row per installed plugin.
pub(super) fn plugins_page(
    rows: Vec<crate::plugin_settings::PluginRow>,
    on_approve: PluginApproveCallback,
    on_toggle: PluginToggleCallback,
    pages: Vec<(SharedString, AnyElement)>,
) -> Div {
    let mut page = div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(settings_page_title(
            IconName::Puzzle,
            "Plugins",
            "Installed plugins and the capabilities they may use.",
        ))
        .child(crate::plugin_settings::plugin_settings_content(
            rows, on_approve, on_toggle,
        ));
    for (title, view) in pages {
        page = page.child(settings_group(title, None, view));
    }
    page
}

/// The About page: build and state locations.
pub(super) fn about_page(
    version: &'static str,
    project_mode: bool,
    config_path: &str,
    data_path: &str,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(settings_page_title(
            IconName::Info,
            "About",
            "The running build and where it keeps its state.",
        ))
        .child(settings_group(
            crate::brand::wordmark("voidterm", None, theme::text(), theme::muted()),
            None,
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(settings_row(
                    "Version",
                    "The build this window runs.",
                    settings_value(version),
                ))
                .child(settings_row(
                    "Mode",
                    "How this session was opened.",
                    settings_value(if project_mode { "Project" } else { "Terminal" }),
                ))
                .child(settings_row(
                    "Settings file",
                    "Written when Save succeeds.",
                    settings_value(config_path),
                ))
                .child(settings_row(
                    "Data folder",
                    "Projects, snippets, and trash.",
                    settings_value(data_path),
                )),
        ))
}
