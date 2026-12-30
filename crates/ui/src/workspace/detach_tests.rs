//! A tab dragged out of the window: it opens a window of its own.

use gpui_kit::{AnyWindowHandle, Entity, EntityId, HeadlessAppContext, MouseButton};

use super::Workspace;

/// The files a detach project holds: the note, and the project's metadata.
const PROJECT_FILES: &[(&str, &str)] = &[
    ("voidterm.toml", "[project]\n"),
    ("one.md", "# One\n\nbody\n"),
];

/// The tabs in the active space.
fn tab_count(workspace: &Entity<Workspace>, cx: &HeadlessAppContext) -> usize {
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space")
            .tabs
            .len()
    })
}

/// The workspace a window shows.
fn workspace_in(cx: &HeadlessAppContext, handle: AnyWindowHandle) -> Option<Entity<Workspace>> {
    handle
        .read(cx, |root: Entity<gpui_kit::base::Root>, cx| {
            root.read(cx).view().clone()
        })
        .ok()
        .and_then(|view| view.downcast::<Workspace>().ok())
}

/// The shell the tab at `index` runs.
fn tab_shell(
    workspace: &Entity<Workspace>,
    cx: &HeadlessAppContext,
    index: usize,
) -> Option<EntityId> {
    workspace.read_with(cx, |workspace, cx| {
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space");
        let tab = entry.tabs.get(index)?;
        tab.terminals().first().map(|terminal| terminal.entity_id())
    })
}

/// Where the tab at `index` sits in the strip.
fn tab_position(
    workspace: &Entity<Workspace>,
    cx: &HeadlessAppContext,
    index: usize,
) -> (f32, f32) {
    workspace.read_with(cx, |workspace, _cx| {
        let scroll = &workspace.tabs.scroll;
        let bounds = scroll.bounds_for_item(index).expect("a tab in the strip");
        (
            (bounds.left() + scroll.offset().x).as_f32() + 4.0,
            bounds.center().y.as_f32(),
        )
    })
}

#[test]
fn a_tab_dragged_out_of_the_window_opens_a_window_of_its_own() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_dir("voidterm-detach", "out");
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    let before = tab_count(&workspace, &cx);
    assert_eq!(before, 1, "the space has no tab to drag");
    let shell = tab_shell(&workspace, &cx, 0).expect("the tab runs a shell");

    // Pick the tab up and carry it out of the window.
    let (x, y) = tab_position(&workspace, &cx, 0);
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, x, y);
    crate::test_support::mouse_move(&mut cx, handle, x + 6.0, y, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, -20.0, y, Some(MouseButton::Left));
    crate::test_support::mouse_up(&mut cx, handle, -20.0, y);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 5);

    // A window of its own opened...
    let windows = cx.update(|app| app.windows());
    assert_eq!(windows.len(), 2, "the tab did not open a window of its own");
    let other = windows
        .into_iter()
        .find(|other| other.window_id() != handle.window_id())
        .expect("the new window");
    let detached = workspace_in(&cx, other).expect("the new window's workspace");
    // ...and it holds the tab that was dragged out of the first one: the shell the
    // user was working in is the same shell.
    assert_eq!(
        tab_shell(&detached, &cx, 0),
        Some(shell),
        "the new window does not hold the tab that was dragged out of the first one"
    );
    // The window the tab came from keeps its space, and shows the same shell: in
    // terminal mode the spaces belong to the app, so every window shows the same
    // terminals.
    assert_eq!(tab_count(&workspace, &cx), 1, "the space lost its tab");
    assert_eq!(
        tab_shell(&workspace, &cx, 0),
        Some(shell),
        "the window the tab came from no longer shows the same shell"
    );
}

/// Drag the tab at `index` out of the window.
fn drag_tab_out_at(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    index: usize,
) {
    let (x, y) = tab_position(workspace, cx, index);
    crate::test_support::mouse_down(cx, handle, MouseButton::Left, x, y);
    crate::test_support::mouse_move(cx, handle, x + 6.0, y, Some(MouseButton::Left));
    crate::test_support::mouse_move(cx, handle, -20.0, y, Some(MouseButton::Left));
    crate::test_support::mouse_up(cx, handle, -20.0, y);
    cx.run_until_parked();
    crate::test_support::render_frames(cx, handle, 5);
}

/// Drag the first tab out of the window.
fn drag_tab_out(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    workspace: &Entity<Workspace>,
) {
    drag_tab_out_at(cx, handle, workspace, 0);
}

/// The tab the window shows in its active space.
fn active_tab(workspace: &Entity<Workspace>, cx: &HeadlessAppContext) -> usize {
    workspace.read_with(cx, |workspace, cx| {
        workspace.active_tab_of(workspace.spaces.active.expect("a space"), cx)
    })
}

#[test]
fn a_window_a_tab_was_dragged_into_keeps_the_sidebar_state() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_dir("voidterm-detach", "sidebar-state");
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::terminal_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    // Terminal mode opens with the sidebar folded.
    assert!(
        !workspace.read_with(&cx, |workspace, _cx| workspace.sidebar_visible),
        "the window did not open with the sidebar folded"
    );

    // Unfold the sidebar and drag the tab out of the window.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.sidebar_visible = true;
        cx.notify();
    });
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 5);
    drag_tab_out(&mut cx, handle, &workspace);

    // The window the tab landed in shows the sidebar, as the window it came from did.
    let windows = cx.update(|app| app.windows());
    assert_eq!(windows.len(), 2, "the tab did not open a window of its own");
    let opened = windows
        .into_iter()
        .find(|other| other.window_id() != handle.window_id())
        .expect("the new window");
    let detached = workspace_in(&cx, opened).expect("the new window's workspace");
    assert!(
        detached.read_with(&cx, |workspace, _cx| workspace.sidebar_visible),
        "the new window did not keep the sidebar showing"
    );
    let opened_id = opened.window_id();

    // Fold the sidebar and drag another tab out: the new window is folded too.
    workspace.update(&mut cx, |workspace, cx| {
        workspace.sidebar_visible = false;
        cx.notify();
    });
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 5);
    drag_tab_out(&mut cx, handle, &workspace);

    let windows = cx.update(|app| app.windows());
    assert_eq!(
        windows.len(),
        3,
        "the second tab did not open a window of its own"
    );
    let opened = windows
        .into_iter()
        .find(|other| other.window_id() != handle.window_id() && other.window_id() != opened_id)
        .expect("the second new window");
    let detached = workspace_in(&cx, opened).expect("the new window's workspace");
    assert!(
        !detached.read_with(&cx, |workspace, _cx| workspace.sidebar_visible),
        "the new window did not keep the sidebar folded"
    );
}

#[test]
fn a_project_tab_dragged_out_stays_in_the_window_it_came_from() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project("voidterm-detach", "project", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    // The note's tab and one shell.
    assert_eq!(tab_count(&workspace, &cx), 2);
    let shell = tab_shell(&workspace, &cx, 1).expect("the shell");

    // Drag the shell's tab out of the window.
    drag_tab_out_at(&mut cx, handle, &workspace, 1);

    let windows = cx.update(|app| app.windows());
    assert_eq!(windows.len(), 2, "the tab did not open a window of its own");
    let other = windows
        .into_iter()
        .find(|other| other.window_id() != handle.window_id())
        .expect("the new window");
    let detached = workspace_in(&cx, other).expect("the new window's workspace");

    // Both windows show the same tabs and the same shell: the tab did not move.
    assert_eq!(tab_count(&workspace, &cx), 2, "the tab left its window");
    assert_eq!(tab_count(&detached, &cx), 2);
    assert_eq!(
        tab_shell(&detached, &cx, 1),
        Some(shell),
        "the new window does not show the shell"
    );
    // The new window shows the tab that was let go of; the window it came from is its own.
    assert_eq!(active_tab(&detached, &cx), 1);
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.select_tab(0, window, cx));
    })
    .expect("select the note");
    cx.run_until_parked();
    assert_eq!(active_tab(&workspace, &cx), 0);
    assert_eq!(
        active_tab(&detached, &cx),
        1,
        "the new window followed the old one"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
