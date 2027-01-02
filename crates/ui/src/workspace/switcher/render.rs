//! The switcher's rows and overlay: project rows with their focus and selection states, the
//! Terminal mode row, the fold toggles for secondary groups, the panel chrome, and the
//! callbacks the panel dispatches to the workspace.

use super::super::spaces::same_path;
use super::super::*;
use super::{
    ProjectContext, ProjectSelect, SwitcherActions, SwitcherProject, SwitcherProps, SwitcherTarget,
};
use crate::primitives;
use crate::sidebar::WindowAction;
use gpui_kit::ElementId;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::svg;

/// A filled folder, painted as an alpha mask in the project's deterministic swatch.
const FOLDER_SOLID: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M2 6a2 2 0 0 1 2-2h4.2a2 2 0 0 1 1.67.9l.81 1.2a2 2 0 0 0 1.69.9H20a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2Z"/></svg>"##;

/// Whether a switcher row is selected and whether it wears the keyboard-focus ring.
#[derive(Clone, Copy)]
struct RowState {
    selected: bool,
    focused: bool,
}

/// The unfold toggle for a secondary project group.
struct GroupToggle {
    id: &'static str,
    label: &'static str,
    count: usize,
    expanded: bool,
    focused: bool,
    on_toggle: WindowAction,
}

/// A solid folder in the project's swatch color.
fn solid_folder(tint: u32) -> AnyElement {
    div()
        .size(px(12.0))
        .flex_shrink_0()
        .child(svg().data(FOLDER_SOLID).size_full().text_color(color(tint)))
        .into_any_element()
}

/// A remote host in the project's swatch color, so remote projects are distinct
/// from local folders at a glance.
fn remote_host(tint: u32) -> AnyElement {
    Icon::new(IconName::Server)
        .size(px(12.0))
        .text_color(color(tint))
        .into_any_element()
}

fn project_row(
    id: SharedString,
    project: &SwitcherProject,
    state: RowState,
    on_select: ProjectSelect,
    on_context: ProjectContext,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let RowState { selected, focused } = state;
    let element_id = ElementId::from(id);
    let selected_t = primitives::prop_progress(&element_id, "selected", selected, window, cx);
    let focus_t = primitives::prop_progress(&element_id, "focused", focused, window, cx);
    let (hover, on_hover) = primitives::hover_progress(&element_id, window, cx);
    let open_path = project.path.clone();
    let menu_path = project.path.clone();
    let emphasis = selected_t.max(focus_t);
    let ink = primitives::mix(color(theme::muted()), color(theme::text()), emphasis);
    let row = div()
        .id(element_id)
        .relative()
        .h(px(theme::ROW_HEIGHT))
        .mx(px(4.0))
        .px(px(14.0))
        .rounded(px(6.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .border_1()
        .border_color(color(theme::accent()).opacity(focus_t))
        .bg(color(theme::surface()).opacity(emphasis.max(hover)))
        .text_size(px(13.5))
        .text_color(ink)
        .cursor_pointer()
        .on_hover(on_hover)
        .child(if project.remote {
            remote_host(project.swatch)
        } else {
            solid_folder(project.swatch)
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_ellipsis()
                .child(SharedString::from(project.name.clone())),
        )
        .on_click(move |event, window, cx| {
            let modifiers = event.modifiers();
            on_select(
                open_path.clone(),
                modifiers.shift,
                modifiers.control || modifiers.platform,
                window,
                cx,
            );
        });
    let row = row.on_mouse_down(MouseButton::Right, move |event, window, cx| {
        cx.stop_propagation();
        on_context(menu_path.clone(), event.position, window, cx);
    });
    row.test_support().into_any_element()
}

fn group_toggle(toggle: GroupToggle, window: &mut Window, cx: &mut App) -> AnyElement {
    let GroupToggle {
        id,
        label,
        count,
        expanded,
        focused,
        on_toggle,
    } = toggle;
    let element_id = ElementId::from(id);
    let focus_t = primitives::prop_progress(&element_id, "focused", focused, window, cx);
    let (hover, on_hover) = primitives::hover_progress(&element_id, window, cx);
    div()
        .id(element_id)
        .relative()
        .h(px(28.0))
        .px(px(12.0))
        .rounded(px(6.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .border_1()
        .border_color(color(theme::accent()).opacity(focus_t))
        .bg(color(theme::surface()).opacity(hover.max(focus_t)))
        .text_size(px(theme::UI_SIZE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(theme::muted()))
        .cursor_pointer()
        .on_hover(on_hover)
        .child(label)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(theme::SMALL_SIZE))
                        .text_color(color(theme::dim()))
                        .child(count.to_string()),
                )
                .child(
                    Icon::new(if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(px(12.0))
                    .text_color(color(theme::dim())),
                ),
        )
        .on_click(move |_, window, cx| on_toggle(window, cx))
        .test_support()
        .into_any_element()
}

fn project_state(props: &SwitcherProps, project: &SwitcherProject) -> RowState {
    let active = props
        .active
        .as_deref()
        .is_some_and(|active| same_path(active, &project.path));
    let selected = props
        .selected
        .iter()
        .any(|path| same_path(path, &project.path));
    RowState {
        selected: active || selected,
        focused: matches!(
            &props.cursor,
            Some(SwitcherTarget::Project(path)) if same_path(path, &project.path)
        ),
    }
}

fn project_rows(
    prefix: &str,
    projects: &[SwitcherProject],
    props: &SwitcherProps,
    actions: &SwitcherActions,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    projects
        .iter()
        .enumerate()
        .map(|(index, project)| {
            project_row(
                SharedString::from(format!("{prefix}-{index}")),
                project,
                project_state(props, project),
                actions.on_select.clone(),
                actions.on_project_menu.clone(),
                window,
                cx,
            )
        })
        .collect()
}

fn switcher_rows(
    props: &SwitcherProps,
    actions: &SwitcherActions,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let mut rows = Vec::new();
    rows.extend(project_rows(
        "switcher-project",
        &props.projects,
        props,
        actions,
        window,
        cx,
    ));
    rows.push(terminal_row(props, &actions.on_terminal, window, cx));
    rows.push(group_toggle(
        GroupToggle {
            id: "switcher-all-toggle",
            label: "All projects",
            count: props.all.len(),
            expanded: props.all_expanded,
            focused: props.cursor == Some(SwitcherTarget::AllToggle),
            on_toggle: actions.on_toggle_all.clone(),
        },
        window,
        cx,
    ));
    if props.all_expanded {
        rows.extend(project_rows(
            "switcher-all-project",
            &props.all,
            props,
            actions,
            window,
            cx,
        ));
    }
    if !props.archived.is_empty() {
        rows.push(group_toggle(
            GroupToggle {
                id: "switcher-archived-toggle",
                label: "Archived",
                count: props.archived.len(),
                expanded: props.archived_expanded,
                focused: props.cursor == Some(SwitcherTarget::ArchivedToggle),
                on_toggle: actions.on_toggle_archived.clone(),
            },
            window,
            cx,
        ));
        if props.archived_expanded {
            rows.extend(project_rows(
                "switcher-archived-project",
                &props.archived,
                props,
                actions,
                window,
                cx,
            ));
        }
    }
    rows
}

fn terminal_row(
    props: &SwitcherProps,
    on_terminal: &WindowAction,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let terminal_id = ElementId::from("switcher-terminal");
    let terminal_selected =
        primitives::prop_progress(&terminal_id, "selected", props.terminal_active, window, cx);
    let (terminal_hover, on_terminal_hover) = primitives::hover_progress(&terminal_id, window, cx);
    let terminal_focused = props.cursor == Some(SwitcherTarget::Terminal);
    let terminal_focus_t =
        primitives::prop_progress(&terminal_id, "focused", terminal_focused, window, cx);
    let terminal_emphasis = terminal_selected.max(terminal_focus_t);
    let terminal_ink = primitives::mix(
        color(theme::muted()),
        color(theme::text()),
        terminal_emphasis,
    );
    let on_terminal = on_terminal.clone();
    div()
        .id(terminal_id)
        .relative()
        .h(px(theme::ROW_HEIGHT))
        .mx(px(4.0))
        .px(px(14.0))
        .rounded(px(6.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .border_1()
        .border_color(color(theme::accent()).opacity(terminal_focus_t))
        .bg(color(theme::surface()).opacity(terminal_emphasis.max(terminal_hover)))
        .text_size(px(13.5))
        .text_color(terminal_ink)
        .cursor_pointer()
        .on_hover(on_terminal_hover)
        .child(
            Icon::new(IconName::SquareTerminal)
                .size(px(12.0))
                .text_color(color(theme::muted())),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_ellipsis()
                .child("Terminal mode"),
        )
        .on_click(move |_, window, cx| on_terminal(window, cx))
        .test_support()
        .into_any_element()
}

pub(in crate::workspace) fn panel(
    props: SwitcherProps,
    progress: f32,
    actions: SwitcherActions,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let rows = switcher_rows(&props, &actions, window, cx);
    let progress = progress.clamp(0.0, 1.0);
    let new_project_id = ElementId::from("switcher-new-project");
    let (new_project_hover, on_new_project_hover) =
        primitives::hover_progress(&new_project_id, window, cx);
    let on_new_project = actions.on_new_project.clone();
    let new_project = div()
        .id(new_project_id)
        .size(px(18.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .bg(color(theme::surface_hover()).opacity(new_project_hover))
        .on_hover(on_new_project_hover)
        .child(
            Icon::new(IconName::Plus)
                .size(px(14.0))
                .text_color(color(theme::muted())),
        )
        .on_click(move |_, window, cx| on_new_project(window, cx))
        .test_support();
    let projects_header = div()
        .h(px(28.0))
        .px(px(12.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .text_size(px(theme::UI_SIZE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(theme::muted()))
        .child("Projects")
        .child(new_project);
    let panel = div()
        .id("switcher-panel")
        .absolute()
        .left(px(-theme::SWITCHER_WIDTH * (1.0 - progress)))
        .top(px(theme::SWITCHER_TOP))
        .bottom(px(theme::SWITCHER_BOTTOM))
        .w(px(theme::SWITCHER_WIDTH))
        .flex()
        .flex_col()
        .rounded_r(px(theme::SWITCHER_RADIUS))
        .bg(color(theme::content()))
        .shadow_md()
        .opacity(progress)
        .overflow_hidden()
        .pt(px(4.0))
        .pb(px(8.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(projects_header);
    panel
        .child(
            div()
                .id("switcher-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(rows),
        )
        .into_any_element()
}

impl Workspace {
    /// The switcher panel, while it is open or still sliding shut.
    pub(in crate::workspace) fn switcher_panel(
        &mut self,
        progress: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.switcher.visible && progress <= 0.0 {
            return None;
        }
        let props = self.switcher_props();
        let workspace = cx.entity();
        let on_terminal: WindowAction = Rc::new(move |window, cx| {
            workspace.update(cx, |workspace, cx| {
                let root = workspace
                    .project
                    .as_ref()
                    .map(|project| project.root.clone())
                    .unwrap_or_else(|| workspace.work_dir.clone());
                workspace.switcher.visible = false;
                workspace.switcher.cursor = None;
                workspace.clear_switcher_selection();
                workspace.open_terminal_mode(&root, window, cx);
                cx.notify();
            });
        });
        let workspace = cx.entity();
        let on_select: ProjectSelect = Rc::new(move |path, shift, toggle, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.switcher_project_clicked(path, shift, toggle, window, cx);
            });
        });
        let workspace = cx.entity();
        let on_project_menu: ProjectContext = Rc::new(move |path, position, _window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open_project_menu(path, position, cx);
            });
        });
        let workspace = cx.entity();
        let on_new_project: WindowAction = Rc::new(move |window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open_new_project_dialog(window, cx);
                cx.notify();
            });
        });
        let workspace = cx.entity();
        let on_toggle_all: WindowAction = Rc::new(move |_window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.switcher.all_expanded = !workspace.switcher.all_expanded;
                cx.notify();
            });
        });
        let workspace = cx.entity();
        let on_toggle_archived: WindowAction = Rc::new(move |_window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.switcher.archived_expanded = !workspace.switcher.archived_expanded;
                cx.notify();
            });
        });
        Some(panel(
            props,
            progress,
            SwitcherActions {
                on_terminal,
                on_select,
                on_project_menu,
                on_new_project,
                on_toggle_all,
                on_toggle_archived,
            },
            window,
            cx,
        ))
    }
}
