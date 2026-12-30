//! The settings dialog: a section sidebar, the page that answers the question the user opened
//! it for, and the draft the footer saves. State and actions live in [`actions`], the dialog
//! shell in [`dialog`], the pages in [`look`] and [`pages`], and the rows they share in
//! [`rows`].

use super::*;

mod actions;
mod dialog;
mod look;
mod pages;
mod rows;

use self::dialog::{settings_dialog, settings_footer, settings_nav};
use self::look::{TerminalSize, look_page};
use self::pages::{about_page, plugins_page, projects_page, remotes_page};
use super::variables::VariableActions;

pub(super) use self::rows::{settings_group, settings_note, settings_page_title};

impl Workspace {
    /// The global settings dialog: a section sidebar and one scrolling page.
    pub(super) fn settings_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let panel = self.overlays.settings_panel.as_ref()?;
        let section = panel.section;
        let theme = panel.theme.clone();
        let dark_mode = theme.appearance.is_dark(panel.system_dark);
        let input = panel.projects_dir.clone();
        let error = panel.error.clone();
        let opacity = panel.opacity.clone();
        let opacity_percent = panel.opacity_percent;
        let font_size = panel.font_size.clone();
        let font_size_value = panel.font_size_value;
        let scroll = panel.scroll.clone();
        let config_path = display_path(&Settings::config_path());
        let data_path = display_path(&data_dir());
        let custom_colors = !theme.colors.is_empty();
        let version = env!("CARGO_PKG_VERSION");
        let project_mode = self.project.is_some();
        let recent_projects = self.settings.recent_projects.clone();
        let hosts: Vec<(String, bool)> = self
            .remotes
            .iter()
            .map(|host| (host.alias.clone(), self.host_connected(&host.alias, cx)))
            .collect();
        let ssh_config_path = display_path(&crate::ssh::config_path());
        let actions = Self::settings_actions(cx);
        let capability_review = if section == SettingsSection::Plugins {
            self.plugins
                .rows
                .iter()
                .find_map(|row| row.review.clone())
                .map(IntoElement::into_any_element)
        } else {
            None
        };

        let nav = settings_nav(section, &actions.select_section, window, cx);
        let page = match section {
            SettingsSection::Look => look_page(
                &theme,
                dark_mode,
                custom_colors,
                &opacity,
                opacity_percent,
                &TerminalSize {
                    slider: font_size,
                    value: font_size_value,
                },
                &actions,
            ),
            SettingsSection::Projects => {
                projects_page(&input, config_path.clone().into(), &recent_projects)
            }
            SettingsSection::Remotes => {
                remotes_page(&hosts, &ssh_config_path, actions.on_reload.clone())
            }
            SettingsSection::Variables => {
                let variables = self.variables.list();
                super::variables::variables_page(
                    &variables,
                    &panel.variable_inputs,
                    panel.new_variable_name.clone(),
                    panel.new_variable_kind,
                    panel.variable_error.clone(),
                    &VariableActions {
                        set: actions.set_variable.clone(),
                        remove: actions.remove_variable.clone(),
                        add: actions.add_variable.clone(),
                        kind: actions.choose_variable_kind.clone(),
                    },
                )
            }
            SettingsSection::Plugins => {
                let pages = self
                    .plugins
                    .state
                    .settings_pages()
                    .into_iter()
                    .filter_map(|(plugin, page)| {
                        self.plugins
                            .settings_views
                            .get(&(plugin, page.id))
                            .map(|view| {
                                (
                                    SharedString::from(page.title),
                                    view.clone().into_any_element(),
                                )
                            })
                    })
                    .collect();
                plugins_page(
                    self.plugins.rows.clone(),
                    actions.on_approve.clone(),
                    actions.on_toggle.clone(),
                    pages,
                )
            }
            SettingsSection::About => about_page(version, project_mode, &config_path, &data_path),
        };

        let dirty = theme != self.settings.theme
            || font_size_value != self.settings.terminal_font_size
            || expand_tilde(Path::new(input.read(cx).value().trim())) != self.settings.projects_dir;
        let body = div()
            .id("settings-page")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scrollbar_width(px(8.0))
            .track_scroll(&scroll)
            .p(px(24.0))
            .child(page);
        let footer = settings_footer(&error, dirty, actions.close.clone(), actions.save.clone());
        let dialog = settings_dialog(nav, body, Some(footer), &actions.close, version);
        if let Some(review) = capability_review {
            Some(
                div()
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .size_full()
                    .child(dialog)
                    .child(review)
                    .into_any_element(),
            )
        } else {
            Some(dialog)
        }
    }
}
