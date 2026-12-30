//! The sidebar's Remotes section and its connected remote space rows.

use super::*;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::{AnyElement, App, IntoElement, Window};

use super::menus::{add_overlay_button, group};
use super::spaces::{space_row_shell, with_space_drops};

/// Activate a connected remote space.
pub(crate) type RemoteSpaceSelect = SpaceSelect;
/// Open the unconnected-host dropdown at a window position.
pub(crate) type RemotesMenu = PointAction;

/// The Remotes section and its connected spaces. It reads like Spaces: the header
/// carries the label and a `+`, and the `+` opens the host dropdown as a floating
/// overlay. No host rows are added to the sidebar.
pub(super) fn remote_group(
    on_open: RemotesMenu,
    rows: Vec<AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    group(
        "Remotes",
        Some(add_overlay_button(
            "add-remote",
            "add-remote-button",
            on_open,
            window,
            cx,
        )),
        rows,
    )
}

/// One connected remote space. It looks like a space row: it accepts dragged panes though it
/// cannot be reordered among the local spaces.
pub(super) fn remote_space_row(
    row: SpaceRow,
    state: RowState,
    actions: SpaceActions,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let index = row.index;
    let targeted = state.pane_target == Some(index);
    let SpaceActions {
        on_select,
        on_context,
        on_pane_drop,
        on_tab_drop,
        on_pane_hover,
    } = actions;
    let (item, _) = space_row_shell(
        "remote-space",
        row,
        state,
        None,
        RowActions {
            on_select,
            on_context,
        },
        window,
        cx,
    );
    with_space_drops(
        item,
        index,
        targeted,
        on_pane_drop,
        on_tab_drop,
        on_pane_hover,
    )
    .test_support()
    .into_any_element()
}
