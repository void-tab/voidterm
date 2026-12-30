//! Preview tabs: a file opens in a tab the next file replaces, until the tab is
//! kept by a double click or by a change.

use gpui_kit::{
    AnyWindowHandle, Entity, HeadlessAppContext, MouseButton, MouseDownEvent, MouseUpEvent,
    PlatformInput, point, px,
};

use super::Workspace;

/// The files a preview project holds: the space, and the project's metadata.
const PROJECT_FILES: &[(&str, &str)] = &[
    ("enumeration.md", "# Enumeration\n\nScope.\n"),
    ("voidterm.toml", "[project]\n"),
];

/// A double click on the tab under the pointer.
fn double_click(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, x: f32, y: f32) {
    let position = point(px(x), px(y));
    for event in [
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Default::default(),
            click_count: 2,
            first_mouse: false,
        }),
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Default::default(),
            click_count: 2,
        }),
    ] {
        cx.update_window(handle, |_, window, cx| window.dispatch_event(event, cx))
            .expect("double click");
    }
}

/// The file tabs in the active space: each file's name and whether its tab is a
/// preview.
fn file_tabs(workspace: &Entity<Workspace>, cx: &HeadlessAppContext) -> Vec<(String, bool)> {
    workspace.read_with(cx, |workspace, cx| {
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space");
        entry
            .tabs
            .iter()
            .filter_map(|tab| {
                if let Some(view) = tab.code_view() {
                    return Some((view.read(cx).name().to_string(), view.read(cx).is_preview()));
                }
                let view = tab.markdown_view()?;
                Some((view.read(cx).name().to_string(), view.read(cx).is_preview()))
            })
            .collect()
    })
}

#[test]
fn a_file_opens_in_a_preview_tab_the_next_file_replaces() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = crate::test_support::temp_project("voidterm-preview", "replace", PROJECT_FILES);
    let first = dir.join("first.md");
    let second = dir.join("second.md");
    let third = dir.join("third.md");
    std::fs::write(&first, "one\n").expect("the first file");
    std::fs::write(&second, "two\n").expect("the second file");
    std::fs::write(&third, "three\n").expect("the third file");

    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    // The first file opens in a preview tab.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(first.clone(), window, cx);
        });
    })
    .expect("open the first file");
    cx.run_until_parked();
    assert_eq!(
        file_tabs(&workspace, &cx),
        vec![("first.md".to_string(), true)],
        "the file did not open in a preview tab"
    );

    // The next file takes the preview tab's place.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(second.clone(), window, cx);
        });
    })
    .expect("open the second file");
    cx.run_until_parked();
    assert_eq!(
        file_tabs(&workspace, &cx),
        vec![("second.md".to_string(), true)],
        "the second file did not replace the preview tab"
    );

    // A change keeps the tab: the file is one the user is working in.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let space = workspace.spaces.active.expect("a space");
            let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
            let tab = &entry.tabs[workspace.active_tab_of(space, cx)];
            if let Some(view) = tab.code_view() {
                view.update(cx, |view, cx| {
                    view.state.update(cx, |state, cx| {
                        state.insert("edited\n", window, cx);
                    });
                });
            } else {
                let view = tab.markdown_view().expect("a markdown tab");
                view.update(cx, |view, cx| {
                    view.state.update(cx, |state, cx| {
                        assert!(state.insert_line_at_start(cx));
                    });
                });
            }
        });
    })
    .expect("edit the file");
    cx.run_until_parked();
    assert_eq!(
        file_tabs(&workspace, &cx),
        vec![("second.md".to_string(), false)],
        "the changed file is still a preview tab"
    );

    // So the next file gets a tab of its own.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(third.clone(), window, cx);
        });
    })
    .expect("open the third file");
    cx.run_until_parked();
    assert_eq!(
        file_tabs(&workspace, &cx),
        vec![
            ("second.md".to_string(), false),
            ("third.md".to_string(), true),
        ],
        "the third file did not get a tab of its own"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_double_click_keeps_a_preview_tab_open() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = crate::test_support::temp_project("voidterm-preview", "pin", PROJECT_FILES);
    let first = dir.join("first.md");
    let second = dir.join("second.md");
    std::fs::write(&first, "one\n").expect("the first file");
    std::fs::write(&second, "two\n").expect("the second file");

    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(first.clone(), window, cx);
        });
    })
    .expect("open the first file");
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 5);

    // The double click lands on the file's tab in the strip.
    let (index, x) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space");
        let index = entry
            .tabs
            .iter()
            .position(|tab| tab.is_code() || tab.is_markdown())
            .expect("a file tab");
        let bounds = workspace
            .tabs
            .scroll
            .bounds_for_item(index)
            .expect("the tab in the strip");
        let x = (bounds.left() + workspace.tabs.scroll.offset().x).as_f32() + 4.0;
        (index, x)
    });
    double_click(&mut cx, handle, x, 17.0);
    crate::test_support::render_frames(&mut cx, handle, 5);

    assert_eq!(
        file_tabs(&workspace, &cx),
        vec![("first.md".to_string(), false)],
        "the double click did not keep the preview tab"
    );

    // So the next file gets a tab of its own.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(second.clone(), window, cx);
        });
    })
    .expect("open the second file");
    cx.run_until_parked();
    assert_eq!(
        file_tabs(&workspace, &cx),
        vec![
            ("first.md".to_string(), false),
            ("second.md".to_string(), true),
        ],
        "the pinned tab did not keep its place"
    );
    let tabs = workspace.read_with(&cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space")
            .tabs
            .len()
    });
    assert!(index < tabs, "the pinned tab is gone");

    let _ = std::fs::remove_dir_all(&dir);
}
