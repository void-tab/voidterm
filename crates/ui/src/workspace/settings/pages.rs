//! The pages beside Look: Projects (the folder new projects live in and recent projects),
//! Remotes (the SSH hosts and the file they come from), Plugins, and About.

use super::super::*;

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

/// The Remotes page: the SSH hosts this window can open, and the file they come from.
///
/// The hosts live in the system's SSH config, so the page reads them: it names the file,
/// says which host is connected, and reloads the list on demand.
pub(super) fn remotes_page(
    hosts: &[(String, bool)],
    config_path: &str,
    on_reload: WindowCallback,
) -> Div {
    let mut rows = div().flex().flex_col();
    if hosts.is_empty() {
        rows = rows.child(
            div()
                .text_size(px(11.5))
                .text_color(color(theme::dim()))
                .child("No hosts in ~/.ssh/config."),
        );
    } else {
        for (index, (alias, connected)) in hosts.iter().enumerate() {
            rows = rows.child(
                div()
                    .id(("settings-host", index))
                    .h(px(32.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .min_w(px(0.0))
                            .flex_1()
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
                                    .child(alias.clone()),
                            ),
                    )
                    .child(if *connected {
                        primitives::badge(IconName::CircleCheck, "Connected", theme::accent())
                            .into_any_element()
                    } else {
                        primitives::chip("Available").into_any_element()
                    })
                    .test_support(),
            );
        }
    }

    let reload = primitives::tool_button("settings-reload")
        .label("Reload")
        .icon(IconName::RefreshCw)
        .secondary()
        .on_click(move |_, window, cx| on_reload(window, cx));

    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(settings_page_title(
            IconName::Server,
            "Remotes",
            "The SSH hosts this window can open.",
        ))
        .child(settings_group("Hosts", None, rows))
        .child(settings_group(
            "SSH config",
            None,
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(settings_row(
                    "Config file",
                    "The hosts come from this file; edit it to add one.",
                    settings_value(config_path),
                ))
                .child(div().h(px(1.0)).bg(color(theme::border())))
                .child(settings_row(
                    "Reload",
                    "Read the file again, without restarting the window.",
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
