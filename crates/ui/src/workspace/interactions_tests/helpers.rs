//! Shared fixtures for the interaction tests.

use super::*;

/// The files an interactions project holds: the two spaces the window shows.
pub(super) const PROJECT_FILES: &[(&str, &str)] = &[
    ("enumeration.md", "# Enumeration\n\nScope.\n"),
    ("foothold.md", "# Foothold\n\nNo shells yet.\n"),
];

/// The screen position of an element's center, found by its element id.
pub(super) fn element_center(
    cx: &mut gpui_kit::HeadlessAppContext,
    handle: gpui_kit::AnyWindowHandle,
    kind: &'static str,
    index: usize,
) -> (f32, f32) {
    use gpui_kit::test::TestWindowExt as _;

    let bounds = cx
        .update_window(handle, |_, window, _| {
            window.try_find((kind, index)).map(|row| row.bounds())
        })
        .expect("window")
        .unwrap_or_else(|| panic!("no {kind} row at {index}"));
    (
        bounds.origin.x.as_f32() + bounds.size.width.as_f32() / 2.0,
        bounds.origin.y.as_f32() + bounds.size.height.as_f32() / 2.0,
    )
}

/// The split root bounds and the screen position of the right pane's header.
pub(super) fn right_pane_header(
    cx: &mut gpui_kit::HeadlessAppContext,
    workspace: &Entity<super::Workspace>,
) -> (f32, f32) {
    let bounds = workspace
        .read_with(cx, |workspace, _| {
            workspace.tabs.split_bounds.get(&Vec::new()).copied()
        })
        .expect("the split's bounds");
    (bounds.right().as_f32() - 40.0, bounds.top().as_f32() + 17.0)
}
