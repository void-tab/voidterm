//! Shared fixtures for UI tests: scratch directories, headless windows, and input dispatch.
//!
//! Compiled only under `cfg(test)`. Workspace tests and other UI test modules open windows the
//! same way so a test never depends on the developer's config or on another test's directory.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::AppContext as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, Entity, HeadlessAppContext, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Size, point, px, size,
};

use crate::workspace::{Workspace, workspace_root};

/// The files a project holds: the spaces, the note that is not a space, and the
/// project's metadata.
pub(crate) const PROJECT_FILES: &[(&str, &str)] = &[
    (
        "enumeration.md",
        "---\nid: 01J8Z6Q3M2X4C9V7B1N0R5T8YD\n---\n# Enumeration\n\nScope: 10.10.10.0/24\n\n## Hosts\n\n- web-01\n",
    ),
    ("foothold.md", "# Foothold\n\nNo shells yet.\n"),
    ("README.md", "# Not a space\n"),
    ("voidterm.toml", "[project]\n"),
];

/// A temporary directory for a test.
///
/// `tag` keeps the tests apart: they run at the same time, and two of them
/// must not share a directory.
pub(crate) fn temp_dir(tag: &str, name: &str) -> PathBuf {
    let dir =
        crate::settings::test_projects_dir().join(format!("{tag}-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

/// A temporary project directory: the files it holds, and the metadata
/// directory the host writes into.
///
/// The tests differ in what a project holds, so the caller says what the
/// files are; a plain directory is a [`temp_dir`].
pub(crate) fn temp_project(tag: &str, name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = temp_dir(tag, name);
    for (path, contents) in files {
        let path = dir.join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("temp dir");
        }
        fs::write(path, contents).expect("a test file");
    }
    // The host keeps the project's metadata beside its notes: the snippets, the
    // session, and the spaces it remembers.
    fs::create_dir_all(dir.join(".voidterm")).expect("project metadata");
    dir
}

/// The size of the window the tests drive.
///
/// The tests click at positions in the window, so its size is part of the
/// contract they were written against.
pub(crate) const TEST_WINDOW_SIZE: Size<Pixels> = size(px(1280.0), px(800.0));

/// How the workspace under test opens.
#[derive(Clone, Copy)]
pub(crate) enum WorkspaceKind {
    /// A project over the directory: its notes are the workspace's spaces.
    Project,
    /// Terminal mode: the space is a path space, and its tab is a shell.
    Terminal,
}

/// A headless context for a test.
///
/// The caller sets the context up before it opens a window: the editor claims
/// the keys it handles at startup, and a test that skips that hides the keys
/// the editor steals.
pub(crate) fn headless_context() -> HeadlessAppContext {
    let platform = gpui_kit::platform::current_platform(true).text_system();
    let assets = Arc::new(gpui_kit::assets::AllAssets);
    let mut cx = HeadlessAppContext::with_platform(
        platform,
        assets,
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(gpui_kit::init);
    cx
}

/// A window showing a workspace over `dir`.
///
/// `kind` says whether the workspace opens the directory as a project or in
/// terminal mode, `shell` is the shell its tab runs, and `size` is the
/// window's size.
pub(crate) fn open_workspace_window(
    cx: &mut HeadlessAppContext,
    dir: &Path,
    shell: &str,
    kind: WorkspaceKind,
    size: Size<Pixels>,
) -> (AnyWindowHandle, Entity<Workspace>) {
    open_workspace_window_set_up(cx, dir, shell, kind, size, |_| {})
}

/// A window showing a workspace over `dir`, set up as the window opens it.
///
/// `set_up` runs on the workspace while it opens: a test that needs a host or
/// a program of its own sets it there.
pub(crate) fn open_workspace_window_set_up(
    cx: &mut HeadlessAppContext,
    dir: &Path,
    shell: &str,
    kind: WorkspaceKind,
    size: Size<Pixels>,
    set_up: impl FnOnce(&mut Workspace) + 'static,
) -> (AnyWindowHandle, Entity<Workspace>) {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let handle = cx
        .open_window(size, {
            let dir = dir.to_path_buf();
            let shell = shell.to_owned();
            let slot = slot.clone();
            move |window, cx| {
                let workspace = cx.new(|cx| match kind {
                    WorkspaceKind::Project => Workspace::with_shell(&shell, &dir, window, cx),
                    WorkspaceKind::Terminal => {
                        Workspace::with_shell_in(&shell, None, &dir, window, cx)
                    }
                });
                workspace.update(cx, |workspace, _cx| set_up(workspace));
                *slot.borrow_mut() = Some(workspace.clone());
                workspace
            }
        })
        .expect("window");
    let handle: AnyWindowHandle = handle.into();
    let workspace: Entity<Workspace> = slot.borrow().clone().expect("workspace");
    (handle, workspace)
}

/// A window showing a project over `dir`.
pub(crate) fn project_window(
    cx: &mut HeadlessAppContext,
    dir: &Path,
) -> (AnyWindowHandle, Entity<Workspace>) {
    project_window_with_shell(cx, dir, "/bin/sh")
}

/// A window showing a project over `dir`, with `shell` as the shell its tab runs.
pub(crate) fn project_window_with_shell(
    cx: &mut HeadlessAppContext,
    dir: &Path,
    shell: &str,
) -> (AnyWindowHandle, Entity<Workspace>) {
    open_workspace_window(cx, dir, shell, WorkspaceKind::Project, TEST_WINDOW_SIZE)
}

/// A window over `dir`, rooted the way the app roots one: the workspace inside the
/// component layer's root.
///
/// The other helpers return the workspace itself as the window's root, which is all a
/// test that holds the entity needs. A test of what one window does to another has to
/// find the workspace from the window, as the app does.
pub(crate) fn rooted_project_window(
    cx: &mut HeadlessAppContext,
    dir: &Path,
) -> (AnyWindowHandle, Entity<Workspace>) {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let handle = cx
        .open_window(TEST_WINDOW_SIZE, {
            let dir = dir.to_path_buf();
            let slot = slot.clone();
            move |window, cx| {
                let workspace = cx.new(|cx| Workspace::with_shell("/bin/sh", &dir, window, cx));
                *slot.borrow_mut() = Some(workspace.clone());
                workspace_root(workspace, window, cx)
            }
        })
        .expect("window");
    let handle: AnyWindowHandle = handle.into();
    let workspace = slot.borrow().clone().expect("workspace");
    (handle, workspace)
}

/// A window showing terminal mode over `dir`.
pub(crate) fn terminal_window(
    cx: &mut HeadlessAppContext,
    dir: &Path,
) -> (AnyWindowHandle, Entity<Workspace>) {
    open_workspace_window(
        cx,
        dir,
        "/bin/sh",
        WorkspaceKind::Terminal,
        TEST_WINDOW_SIZE,
    )
}

/// A window with one terminal pane running `shell`, for terminal-view tests.
pub(crate) fn terminal_pane_window(
    shell: &str,
) -> (
    HeadlessAppContext,
    AnyWindowHandle,
    Entity<crate::terminal_view::TerminalView>,
) {
    let mut cx = headless_context();
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let handle = cx
        .open_window(size(px(800.0), px(600.0)), {
            let slot = slot.clone();
            let shell = shell.to_owned();
            move |window, cx| {
                let view = cx
                    .new(|cx| crate::terminal_view::TerminalView::new_in(&shell, None, window, cx));
                *slot.borrow_mut() = Some(view.clone());
                view
            }
        })
        .expect("window");
    let handle: AnyWindowHandle = handle.into();
    let view: Entity<crate::terminal_view::TerminalView> = slot.borrow().clone().expect("the pane");
    cx.run_until_parked();
    (cx, handle, view)
}

/// The pointer the user pressed.
pub(crate) fn mouse_down(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    button: MouseButton,
    x: f32,
    y: f32,
) {
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button,
                position: point(px(x), px(y)),
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
    })
    .expect("mouse down");
}

/// The pointer the user moved.
pub(crate) fn mouse_move(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    x: f32,
    y: f32,
    pressed: Option<MouseButton>,
) {
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(x), px(y)),
                pressed_button: pressed,
                modifiers: Modifiers::default(),
            }),
            cx,
        );
    })
    .expect("mouse move");
}

/// The pointer the user released.
pub(crate) fn mouse_up(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, x: f32, y: f32) {
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: point(px(x), px(y)),
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
            cx,
        );
    })
    .expect("mouse up");
}

/// The pointer the user clicked with.
pub(crate) fn click(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, x: f32, y: f32) {
    mouse_down(cx, handle, MouseButton::Left, x, y);
    mouse_up(cx, handle, x, y);
}

/// The pointer the user clicked with while holding Shift.
pub(crate) fn shift_click(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, x: f32, y: f32) {
    cx.update_window(handle, |_, window, cx| {
        let modifiers = Modifiers {
            shift: true,
            ..Default::default()
        };
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(x), px(y)),
                modifiers,
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: point(px(x), px(y)),
                modifiers,
                click_count: 1,
            }),
            cx,
        );
    })
    .expect("shift click");
}

/// The keys the user pressed, the way they press them: through the window.
pub(crate) fn type_keys(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, keys: &[&str]) {
    let os = gpui_kit::OperatingSystem::Linux;
    cx.update_window(handle, |_, window, cx| {
        for source in keys {
            let keystroke = gpui_kit::Keystroke::parse_with_os(source, os).expect("a keystroke");
            window.dispatch_keystroke(keystroke, cx);
        }
    })
    .expect("dispatch the keys");
}

/// Give the window the keyboard, as the compositor does when the user switches to it.
pub(crate) fn activate_window(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
    cx.update_window(handle, |_, window, _| window.activate_window())
        .expect("activate the window");
    cx.run_until_parked();
}

/// Advance frames so timers (the terminal tick) run and paint a settled window.
pub(crate) fn render_frames(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, count: usize) {
    for _ in 0..count {
        cx.advance_clock(std::time::Duration::from_millis(10));
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .expect("render");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
