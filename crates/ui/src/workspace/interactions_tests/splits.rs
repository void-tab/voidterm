//! Splitting tabs and panes by dragging a tab over a pane, and dragging a pane back into
//! the strip.

use super::helpers::PROJECT_FILES;
use super::*;

#[test]
fn dragging_a_tab_into_a_pane_splits_and_dragging_the_pane_out_unsplits() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project("voidterm-interactions", "tab-pane", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 20);

    // Startup shows the document; the terminal tab sits to its right.
    let (tabs, active) = workspace.read_with(&cx, |workspace, cx| {
        (
            workspace
                .spaces
                .set
                .read(cx)
                .get(0)
                .expect("a space")
                .tabs
                .len(),
            workspace.active_tab_of(0, cx),
        )
    });
    assert_eq!((tabs, active), (2, 0), "unexpected startup tabs");

    // Drag the terminal tab into the right half of the document pane. The drop preview
    // names a horizontal split with the new content on the right.
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, 425.0, 17.0);
    crate::test_support::mouse_move(&mut cx, handle, 425.0, 22.0, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, 700.0, 200.0, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, 900.0, 400.0, Some(MouseButton::Left));
    crate::test_support::render_frames(&mut cx, handle, 5);
    let preview = workspace.read_with(&cx, |workspace, _cx| workspace.tabs.pane_drop.clone());
    let preview = preview.expect("dragging a tab over a pane did not preview a split");
    assert_eq!(preview.tab, 0);
    assert_eq!(preview.path, Vec::<usize>::new());
    assert_eq!(preview.axis, Axis::Horizontal);
    assert!(!preview.before, "the right half should receive the tab");

    // The split outline is actually painted over the half the tab would take.
    let image = cx.capture_screenshot(handle).expect("capture");
    let (width, _) = image.dimensions();
    let scale = width as f32 / 1280.0;
    let accent = crate::theme::accent();
    let accent = [(accent >> 16) as u8, (accent >> 8) as u8, accent as u8];
    let outlined = (300..1200).step_by(2).any(|x| {
        (60..700).step_by(2).any(|y| {
            let pixel = image
                .get_pixel((x as f32 * scale) as u32, (y as f32 * scale) as u32)
                .0;
            [pixel[0], pixel[1], pixel[2]] == accent
        })
    });
    assert!(outlined, "the drop outline is not painted over the content");

    crate::test_support::mouse_up(&mut cx, handle, 900.0, 400.0);
    crate::test_support::render_frames(&mut cx, handle, 10);
    let root = workspace.read_with(&cx, |workspace, cx| {
        workspace.spaces.set.read(cx).get(0).expect("a space").tabs[0]
            .root
            .clone()
    });
    match root {
        PaneNode::Split {
            axis,
            first,
            second,
            ..
        } => {
            assert_eq!(axis, Axis::Horizontal);
            assert!(matches!(first.as_ref(), PaneNode::Leaf(Pane::Document)));
            assert!(matches!(second.as_ref(), PaneNode::Leaf(Pane::Terminal(_))));
        }
        _ => panic!("the dragged tab did not become a split"),
    }
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| {
            workspace
                .spaces
                .set
                .read(cx)
                .get(0)
                .expect("a space")
                .tabs
                .len()
        }),
        1,
        "the dragged tab stayed in the strip"
    );

    // Drag the right pane's header into the tab strip. It leaves the split and becomes a
    // tab of its own.
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, 900.0, 50.0);
    crate::test_support::mouse_move(&mut cx, handle, 900.0, 60.0, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, 600.0, 40.0, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, 400.0, 17.0, Some(MouseButton::Left));
    crate::test_support::render_frames(&mut cx, handle, 5);
    crate::test_support::mouse_up(&mut cx, handle, 400.0, 17.0);
    crate::test_support::render_frames(&mut cx, handle, 10);

    let (count, document_tab, terminal_tab) = workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let tabs = &entry.tabs;
        (
            tabs.len(),
            tabs.iter()
                .any(|tab| matches!(&tab.root, PaneNode::Leaf(Pane::Document))),
            tabs.iter()
                .any(|tab| matches!(&tab.root, PaneNode::Leaf(Pane::Terminal(_)))),
        )
    });
    assert_eq!(count, 2, "the dragged pane did not become a tab");
    assert!(document_tab, "the document pane left its tab");
    assert!(terminal_tab, "the dragged pane is not a terminal tab");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dragging_a_document_tab_into_a_terminal_pane_splits_it() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project(
        "voidterm-interactions",
        "doc-into-terminal",
        PROJECT_FILES,
    );
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 20);

    workspace.update(&mut cx, |workspace, cx| {
        let index = workspace
            .spaces
            .set
            .read(cx)
            .get(0)
            .expect("a space")
            .terminal_tab(None)
            .expect("a terminal tab");
        workspace.set_active_tab(0, index);
        cx.notify();
    });
    crate::test_support::render_frames(&mut cx, handle, 20);
    let active = workspace.read_with(&cx, |workspace, cx| workspace.active_tab_of(0, cx));

    // Drag the document tab into the right half of the terminal pane.
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, 300.0, 17.0);
    crate::test_support::mouse_move(&mut cx, handle, 100.0, 25.0, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, 400.0, 200.0, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, 900.0, 400.0, Some(MouseButton::Left));
    crate::test_support::render_frames(&mut cx, handle, 5);
    let preview = workspace.read_with(&cx, |workspace, _cx| workspace.tabs.pane_drop.clone());
    let preview = preview.expect("no split preview over the terminal pane");
    assert_eq!(preview.tab, active);
    assert_eq!(preview.path, Vec::<usize>::new());
    assert_eq!(preview.axis, Axis::Horizontal);

    let image = cx.capture_screenshot(handle).expect("capture");
    let (width, _) = image.dimensions();
    let scale = width as f32 / 1280.0;
    let accent = crate::theme::accent();
    let accent = [(accent >> 16) as u8, (accent >> 8) as u8, accent as u8];
    let outlined = (300..1200).step_by(2).any(|x| {
        (60..700).step_by(2).any(|y| {
            let pixel = image
                .get_pixel((x as f32 * scale) as u32, (y as f32 * scale) as u32)
                .0;
            [pixel[0], pixel[1], pixel[2]] == accent
        })
    });
    assert!(
        outlined,
        "the drop outline is not painted over a terminal pane"
    );

    crate::test_support::mouse_up(&mut cx, handle, 900.0, 400.0);
    crate::test_support::render_frames(&mut cx, handle, 10);
    let root = workspace.read_with(&cx, |workspace, cx| {
        workspace.spaces.set.read(cx).get(0).expect("a space").tabs[0]
            .root
            .clone()
    });
    match root {
        PaneNode::Split {
            axis,
            first,
            second,
            ..
        } => {
            assert_eq!(axis, Axis::Horizontal);
            assert!(matches!(first.as_ref(), PaneNode::Leaf(Pane::Terminal(_))));
            assert!(matches!(second.as_ref(), PaneNode::Leaf(Pane::Document)));
        }
        _ => panic!("the document tab did not become a split"),
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dragging_one_terminal_tab_into_another_terminal_pane_splits_it() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project(
        "voidterm-interactions",
        "terminal-into-terminal",
        PROJECT_FILES,
    );
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 20);

    // Three tabs: the permanent document, then two terminals, the second active.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.new_tab(window, cx);
        });
    })
    .expect("terminal tabs");
    crate::test_support::render_frames(&mut cx, handle, 20);
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, 425.0, 17.0);
    crate::test_support::mouse_move(&mut cx, handle, 425.0, 25.0, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, 400.0, 200.0, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, 900.0, 400.0, Some(MouseButton::Left));
    crate::test_support::render_frames(&mut cx, handle, 5);
    let preview = workspace.read_with(&cx, |workspace, _cx| workspace.tabs.pane_drop.clone());
    assert!(
        preview.is_some(),
        "dragging a terminal tab over another terminal pane did not preview a split"
    );

    crate::test_support::mouse_up(&mut cx, handle, 900.0, 400.0);
    crate::test_support::render_frames(&mut cx, handle, 10);
    let root = workspace.read_with(&cx, |workspace, cx| {
        workspace.spaces.set.read(cx).get(0).expect("a space").tabs[1]
            .root
            .clone()
    });
    match root {
        PaneNode::Split {
            axis,
            first,
            second,
            ..
        } => {
            assert_eq!(axis, Axis::Horizontal);
            assert!(matches!(first.as_ref(), PaneNode::Leaf(Pane::Terminal(_))));
            assert!(matches!(second.as_ref(), PaneNode::Leaf(Pane::Terminal(_))));
        }
        _ => panic!("the terminal tab did not become a split"),
    }
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| {
            workspace
                .spaces
                .set
                .read(cx)
                .get(0)
                .expect("a space")
                .tabs
                .len()
        }),
        2,
        "the dragged terminal tab stayed in the strip"
    );

    let _ = fs::remove_dir_all(&dir);
}
