//! Tab strip and sidebar interactions: tab menus and renaming, the plus menu, space
//! reordering, and space selection.

use super::helpers::PROJECT_FILES;
use super::*;

#[test]
fn interactions_work_end_to_end() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir =
        crate::test_support::temp_project("voidterm-interactions", "interactions", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();

    // The note tab's menu matches the terminal tab's; its Rename targets the space's permanent
    // title. Checked first, while the document tab is active, so the later tab coordinates hold.
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Right, 325.0, 17.0);
    crate::test_support::render_frames(&mut cx, handle, 5);
    let menu = workspace
        .read_with(&cx, |workspace, _cx| {
            workspace.overlays.menu.as_ref().map(|menu| {
                (
                    menu.items
                        .iter()
                        .map(|entry| entry.label.clone())
                        .collect::<Vec<_>>(),
                    menu.items[0].command.as_str().to_owned(),
                    menu.items[0].args.clone(),
                )
            })
        })
        .expect("the note tab did not open a menu");
    assert_eq!(
        menu.0,
        vec![
            SharedString::from("Rename"),
            SharedString::from("Split right"),
            SharedString::from("Split down"),
            SharedString::from("New tab"),
            SharedString::from("Open file…"),
            SharedString::from("Close other tabs"),
            SharedString::from("Close tabs to the right"),
        ],
        "the note tab menu offers closing the other tabs, not the permanent document tab"
    );
    assert_eq!(
        menu.1, "core.space.rename",
        "the note tab's Rename does not rename the space"
    );
    assert_eq!(
        menu.2,
        serde_json::json!({ "index": 0 }),
        "the note tab's Rename does not target the space"
    );
    crate::test_support::click(&mut cx, handle, 375.0, 30.0);
    crate::test_support::render_frames(&mut cx, handle, 5);
    let (menu, renaming) = workspace.read_with(&cx, |workspace, _cx| {
        (
            workspace.overlays.menu.is_some(),
            workspace.tabs.renaming.is_some(),
        )
    });
    assert!(!menu, "the menu stayed open after Rename");
    assert!(!renaming, "the note tab started an inline tab rename");

    // The terminal tab is the second one; make it active.
    workspace.update(&mut cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let index = workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .terminal_tab(None)
            .expect("a terminal tab");
        workspace.set_active_tab(space, index);
        cx.notify();
    });
    crate::test_support::render_frames(&mut cx, handle, 20);

    // 1. Right click the terminal tab: the menu offers Rename, and Rename starts an in-place
    // rename.
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Right, 470.0, 17.0);
    crate::test_support::render_frames(&mut cx, handle, 5);
    let labels = workspace.read_with(&cx, |workspace, _cx| {
        workspace.overlays.menu.as_ref().map(|menu| {
            menu.items
                .iter()
                .map(|entry| entry.label.clone())
                .collect::<Vec<_>>()
        })
    });
    assert_eq!(
        labels.as_deref(),
        Some(
            &[
                SharedString::from("Rename"),
                SharedString::from("Split right"),
                SharedString::from("Split down"),
                SharedString::from("New tab"),
                SharedString::from("Open file…"),
                SharedString::from("Notify on command finish"),
                SharedString::from("Close tab"),
                SharedString::from("Close other tabs"),
                SharedString::from("Close tabs to the right"),
            ][..]
        ),
        "the terminal tab menu is not the tab menu"
    );
    crate::test_support::click(&mut cx, handle, 520.0, 30.0);
    crate::test_support::render_frames(&mut cx, handle, 5);
    let renaming = workspace.read_with(&cx, |workspace, _cx| workspace.tabs.renaming.is_some());
    eprintln!("rename started: {renaming}");
    assert!(renaming, "the menu's Rename did not start a rename");
    crate::test_support::render_frames(&mut cx, handle, 10);
    crate::test_support::type_keys(&mut cx, handle, &["x"]);
    crate::test_support::render_frames(&mut cx, handle, 5);
    crate::test_support::type_keys(&mut cx, handle, &["enter"]);
    crate::test_support::render_frames(&mut cx, handle, 5);
    let (title, renaming) = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let active = workspace.active_tab_of(space, cx);
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        (
            entry.tabs[active].title(cx).to_string(),
            workspace.tabs.renaming.is_some(),
        )
    });
    eprintln!("after Enter: title = {title:?}, renaming = {renaming}");
    assert_eq!(title, "x", "Enter did not commit the typed title");
    assert!(!renaming, "the rename editor is still open after Enter");

    // 2. Right click again (the tab is narrower now), Rename, Escape cancels.
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Right, 420.0, 17.0);
    crate::test_support::render_frames(&mut cx, handle, 5);
    crate::test_support::click(&mut cx, handle, 470.0, 30.0);
    crate::test_support::render_frames(&mut cx, handle, 10);
    let renaming = workspace.read_with(&cx, |workspace, _cx| workspace.tabs.renaming.is_some());
    eprintln!("second rename started: {renaming}");
    crate::test_support::type_keys(&mut cx, handle, &["escape"]);
    crate::test_support::render_frames(&mut cx, handle, 5);
    let (title, renaming) = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let active = workspace.active_tab_of(space, cx);
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        (
            entry.tabs[active].title(cx).to_string(),
            workspace.tabs.renaming.is_some(),
        )
    });
    eprintln!("after Escape: title = {title:?}, renaming = {renaming}");
    assert!(!renaming, "Escape did not close the rename editor");
    assert_eq!(title, "x", "Escape changed the title");

    // 4. Drag the terminal tab onto the document tab.
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, 420.0, 17.0);
    crate::test_support::mouse_move(&mut cx, handle, 400.0, 17.0, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, 325.0, 17.0, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, 325.0, 17.0, Some(MouseButton::Left));
    crate::test_support::render_frames(&mut cx, handle, 5);
    let mark = workspace.read_with(&cx, |workspace, _cx| workspace.tabs.drop_mark);
    eprintln!("tab drop mark: {mark:?}");
    assert!(
        matches!(mark, Some(DropMark::Tab(DropSlot { index: 0, .. }))),
        "the pointer over the first tab does not mark a slot there: {mark:?}"
    );
    let image = cx.capture_screenshot(handle).expect("capture");
    let (width, _) = image.dimensions();
    let scale = width as f32 / 1280.0;
    let accent = crate::theme::accent();
    let accent = [(accent >> 16) as u8, (accent >> 8) as u8, accent as u8];
    let line = (232..600).any(|x| {
        (2..33).any(|y| {
            let pixel = image
                .get_pixel((x as f32 * scale) as u32, (y as f32 * scale) as u32)
                .0;
            [pixel[0], pixel[1], pixel[2]] == accent
        })
    });
    assert!(line, "the insertion line is not painted in the tab strip");
    crate::test_support::mouse_up(&mut cx, handle, 325.0, 17.0);
    crate::test_support::render_frames(&mut cx, handle, 10);
    let (order, active) = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let order: Vec<bool> = workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .tabs
            .iter()
            .map(super::Tab::is_document)
            .collect();
        (order, workspace.active_tab_of(space, cx))
    });
    eprintln!("after drag: document flags = {order:?}, active = {active}");
    assert_eq!(
        order,
        [false, true],
        "the dragged tab did not move to the front"
    );
    assert_eq!(active, 0, "the moved tab is not the active one");

    // 5. Split downward and drag the divider up.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.split(Axis::Vertical, window, cx)
        });
    })
    .expect("split");
    crate::test_support::render_frames(&mut cx, handle, 20);
    // 50/50 of a 761 px panel under the 34 px strip: the divider's center is y = 414.5.
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, 600.0, 414.5);
    let dragging = workspace.read_with(&cx, |workspace, _cx| workspace.tabs.split_drag.is_some());
    eprintln!("divider drag started: {dragging}");
    assert!(dragging, "pressing the divider did not start a drag");
    crate::test_support::mouse_move(&mut cx, handle, 600.0, 250.0, Some(MouseButton::Left));
    crate::test_support::mouse_up(&mut cx, handle, 600.0, 250.0);
    crate::test_support::render_frames(&mut cx, handle, 10);
    let (ratio, dragging) = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let active = workspace.active_tab_of(space, cx);
        let ratio = match &workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .tabs[active]
            .root
        {
            PaneNode::Split { ratio, .. } => *ratio,
            _ => panic!("the tab is not a split"),
        };
        (ratio, workspace.tabs.split_drag.is_some())
    });
    eprintln!("after divider drag: ratio = {ratio}, dragging = {dragging}");
    assert!(!dragging, "releasing did not end the drag");
    assert!(
        (ratio - (250.0 - 34.0 - 2.5) / (761.0 - 5.0)).abs() < 0.005,
        "ratio {ratio} does not follow the pointer"
    );

    // The divider itself is painted under the pointer, not merely stored as a ratio. Park
    // the pointer in the top pane first so the line is back to its resting color, and look
    // for it inside the panel only (nothing else in that range paints BORDER across it).
    crate::test_support::mouse_move(&mut cx, handle, 600.0, 100.0, None);
    crate::test_support::render_frames(&mut cx, handle, 5);
    let image = cx.capture_screenshot(handle).expect("capture");
    let (width, _) = image.dimensions();
    let scale = width as f32 / 1280.0;
    let border = crate::theme::border();
    let border = [(border >> 16) as u8, (border >> 8) as u8, border as u8];
    let line = ((34.0 * scale) as u32..(760.0 * scale) as u32)
        .find(|y| {
            let pixel = image.get_pixel((600.0 * scale) as u32, *y).0;
            [pixel[0], pixel[1], pixel[2]] == border
        })
        .expect("the divider line is not painted");
    let line_y = line as f32 / scale;
    eprintln!("divider line at y = {line_y}");
    assert!(
        (line_y - 250.0).abs() <= 1.5,
        "the divider at {line_y} is not under the pointer at 250"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_plus_hover_menu_creates_both_kinds() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir =
        crate::test_support::temp_project("voidterm-interactions", "plus-menu", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 20);

    // Hover the plus at the right of the Spaces header.
    crate::test_support::mouse_move(&mut cx, handle, 211.0, 58.0, None);
    crate::test_support::render_frames(&mut cx, handle, 5);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.add_menu_open()),
        "the plus did not reveal its menu on hover"
    );

    // Move onto the menu itself; the hover container keeps it open.
    crate::test_support::mouse_move(&mut cx, handle, 140.0, 89.0, None);
    crate::test_support::render_frames(&mut cx, handle, 5);
    assert!(
        workspace.read_with(&cx, |workspace, _cx| workspace.add_menu_open()),
        "the menu closed when the pointer moved onto it"
    );

    // The first row is a path space.
    crate::test_support::click(&mut cx, handle, 140.0, 89.0);
    crate::test_support::render_frames(&mut cx, handle, 10);
    let (count, kind) = workspace.read_with(&cx, |workspace, cx| {
        (
            workspace.spaces.set.read(cx).len(),
            workspace
                .spaces
                .set
                .read(cx)
                .iter()
                .last()
                .map(|entry| entry.is_topical()),
        )
    });
    assert_eq!(count, 3, "the plus menu did not create a space");
    assert_eq!(kind, Some(false), "the first row is not a path space");
    assert!(
        !workspace.read_with(&cx, |workspace, _cx| workspace.add_menu_open()),
        "the menu stayed open after creating a space"
    );

    // Leave, hover again, and pick the note row.
    crate::test_support::mouse_move(&mut cx, handle, 600.0, 500.0, None);
    crate::test_support::render_frames(&mut cx, handle, 5);
    crate::test_support::mouse_move(&mut cx, handle, 211.0, 58.0, None);
    crate::test_support::render_frames(&mut cx, handle, 5);
    crate::test_support::mouse_move(&mut cx, handle, 140.0, 118.0, None);
    crate::test_support::render_frames(&mut cx, handle, 5);
    crate::test_support::click(&mut cx, handle, 140.0, 118.0);
    crate::test_support::render_frames(&mut cx, handle, 10);
    let (count, kind) = workspace.read_with(&cx, |workspace, cx| {
        (
            workspace.spaces.set.read(cx).len(),
            workspace
                .spaces
                .set
                .read(cx)
                .iter()
                .last()
                .map(|entry| entry.is_topical()),
        )
    });
    assert_eq!(count, 4, "the plus menu did not create a note space");
    assert_eq!(kind, Some(true), "the second row is not a note space");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dragging_a_space_reorders_it_and_paints_the_insertion_line() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir =
        crate::test_support::temp_project("voidterm-interactions", "space-drag", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 20);

    // Two rows under the header: Enumeration then Foothold.
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, 100.0, 114.0);
    crate::test_support::mouse_move(&mut cx, handle, 100.0, 104.0, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, 100.0, 89.0, Some(MouseButton::Left));
    // The first row spans 66..94: its upper half ends at 80.
    crate::test_support::mouse_move(&mut cx, handle, 100.0, 74.0, Some(MouseButton::Left));
    crate::test_support::render_frames(&mut cx, handle, 5);

    let mark = workspace.read_with(&cx, |workspace, _cx| workspace.tabs.drop_mark);
    eprintln!("space drop mark: {mark:?}");
    assert_eq!(
        mark,
        Some(DropMark::Space(DropSlot {
            index: 0,
            after: false
        })),
        "the upper half of the first row does not mark the slot before it"
    );

    // The line is painted across the row's top edge, clear of the status dot on the right.
    let image = cx.capture_screenshot(handle).expect("capture");
    let (width, _) = image.dimensions();
    let scale = width as f32 / 1280.0;
    let accent = crate::theme::accent();
    let accent = [(accent >> 16) as u8, (accent >> 8) as u8, accent as u8];
    let line = (44..164).any(|y| {
        let pixel = image
            .get_pixel((100.0 * scale) as u32, (y as f32 * scale) as u32)
            .0;
        [pixel[0], pixel[1], pixel[2]] == accent
    });
    assert!(line, "the insertion line is not painted in the sidebar");

    crate::test_support::mouse_up(&mut cx, handle, 100.0, 74.0);
    crate::test_support::render_frames(&mut cx, handle, 10);
    let (names, active, mark) = workspace.read_with(&cx, |workspace, cx| {
        (
            workspace
                .spaces
                .set
                .read(cx)
                .iter()
                .map(|entry| entry.name().to_owned())
                .collect::<Vec<_>>(),
            workspace.spaces.active,
            workspace.tabs.drop_mark,
        )
    });
    eprintln!("after space drop: names = {names:?}, active = {active:?}, mark = {mark:?}");
    assert_eq!(names, ["Foothold", "Enumeration"], "the row did not move");
    assert_eq!(active, Some(1), "the active space did not follow its row");
    assert_eq!(mark, None, "the insertion line outlived the drop");

    // The lower half of a row drops after it, not before.
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Left, 100.0, 89.0);
    crate::test_support::mouse_move(&mut cx, handle, 100.0, 99.0, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, 100.0, 112.0, Some(MouseButton::Left));
    crate::test_support::mouse_move(&mut cx, handle, 100.0, 118.0, Some(MouseButton::Left));
    crate::test_support::render_frames(&mut cx, handle, 5);
    let mark = workspace.read_with(&cx, |workspace, _cx| workspace.tabs.drop_mark);
    eprintln!("lower-half space drop mark: {mark:?}");
    assert_eq!(
        mark,
        Some(DropMark::Space(DropSlot {
            index: 1,
            after: true
        })),
        "the lower half of a row does not mark the slot after it"
    );
    crate::test_support::mouse_up(&mut cx, handle, 100.0, 118.0);
    crate::test_support::render_frames(&mut cx, handle, 10);
    let (names, active) = workspace.read_with(&cx, |workspace, cx| {
        (
            workspace
                .spaces
                .set
                .read(cx)
                .iter()
                .map(|entry| entry.name().to_owned())
                .collect::<Vec<_>>(),
            workspace.spaces.active,
        )
    });
    eprintln!("after lower-half drop: names = {names:?}, active = {active:?}");
    assert_eq!(
        names,
        ["Enumeration", "Foothold"],
        "dropping on the lower half did not insert after the row"
    );
    assert_eq!(active, Some(0), "the active space did not follow its row");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn shift_clicking_spaces_selects_a_range_and_shares_input() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir =
        crate::test_support::temp_project("voidterm-interactions", "space-select", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 20);

    // Give both spaces a terminal tab to share input between.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            for space in 0..2 {
                workspace.activate(space, window, cx);
                workspace.new_tab(window, cx);
            }
        });
    })
    .expect("terminal tabs in both spaces");
    crate::test_support::render_frames(&mut cx, handle, 20);

    // A normal click anchors the first space; Shift-click selects through the second.
    crate::test_support::click(&mut cx, handle, 100.0, 80.0);
    crate::test_support::render_frames(&mut cx, handle, 5);
    crate::test_support::shift_click(&mut cx, handle, 100.0, 112.0);
    crate::test_support::render_frames(&mut cx, handle, 5);

    let (active, selected, sharing, selected_rows) = workspace.read_with(&cx, |workspace, cx| {
        let entries = workspace.spaces.set.read(cx);
        let selected: Vec<bool> = entries
            .iter()
            .map(|entry| {
                entry.tabs.iter().any(|tab| {
                    tab.terminals()
                        .iter()
                        .any(|terminal| workspace.broadcast.contains(terminal))
                })
            })
            .collect();
        let rows: Vec<bool> = workspace
            .space_rows(cx)
            .iter()
            .map(|row| row.selected)
            .collect();
        (
            workspace.spaces.active,
            selected,
            workspace.broadcast.is_sharing(),
            rows,
        )
    });
    assert_eq!(
        selected,
        vec![true, true],
        "Shift-click did not select both spaces' terminals"
    );
    assert!(sharing, "selecting two spaces did not share their input");
    assert_eq!(
        active,
        Some(1),
        "Shift-click did not activate the clicked space"
    );
    assert_eq!(
        selected_rows,
        vec![true, true],
        "the selected spaces are not drawn as selected"
    );

    // A normal space click clears the selection and anchors the clicked space.
    crate::test_support::click(&mut cx, handle, 100.0, 80.0);
    crate::test_support::render_frames(&mut cx, handle, 5);
    let (cleared, active) = workspace.read_with(&cx, |workspace, _cx| {
        (
            workspace.broadcast.len() == 0 && !workspace.broadcast.is_sharing(),
            workspace.spaces.active,
        )
    });
    assert!(cleared, "a normal space click did not clear shared input");
    assert_eq!(active, Some(0), "a normal space click did not activate it");

    let _ = fs::remove_dir_all(&dir);
}

/// Where the `+` button sits in the 1280×800 test window as the tabs change.
fn new_tab_center(workspace: &Entity<Workspace>, cx: &gpui_kit::HeadlessAppContext) -> (f32, f32) {
    let right = workspace.read_with(cx, |workspace, _| {
        workspace.tabs.scroll.bounds().right().as_f32()
    });
    (right + 22.0, 17.0)
}

#[test]
fn the_new_tab_picker_opens_in_place_and_creates_each_kind() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }
    let dir =
        crate::test_support::temp_project("voidterm-interactions", "new-tab-picker", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 20);

    let tabs_before = workspace.read_with(&cx, |workspace, cx| {
        let index = workspace.spaces.active.expect("a space");
        workspace
            .spaces
            .set
            .read(cx)
            .get(index)
            .expect("a space")
            .tabs
            .len()
    });

    // Shift+click reveals the picker without creating a tab.
    let (plus_x, plus_y) = new_tab_center(&workspace, &cx);
    crate::test_support::shift_click(&mut cx, handle, plus_x, plus_y);
    crate::test_support::render_frames(&mut cx, handle, 5);
    assert!(
        workspace.read_with(&cx, |workspace, _| workspace.tabs.new_tab_open),
        "Shift+click did not reveal the picker"
    );
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| {
            let index = workspace.spaces.active.expect("a space");
            workspace
                .spaces
                .set
                .read(cx)
                .get(index)
                .expect("a space")
                .tabs
                .len()
        }),
        tabs_before,
        "Shift+click created a tab"
    );

    // The first icon occupies the `+` position: clicking it makes a terminal tab.
    crate::test_support::click(&mut cx, handle, plus_x, plus_y);
    crate::test_support::render_frames(&mut cx, handle, 10);
    let (open, tabs_after, terminal) = workspace.read_with(&cx, |workspace, cx| {
        let index = workspace.spaces.active.expect("a space");
        let entry = workspace.spaces.set.read(cx).get(index).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(index, cx)];
        (
            workspace.tabs.new_tab_open,
            entry.tabs.len(),
            !tab.terminals().is_empty(),
        )
    });
    assert!(!open, "the picker stayed open after picking term");
    assert_eq!(tabs_after, tabs_before + 1, "term did not create a tab");
    assert!(
        terminal,
        "the tab created at the + position is not a terminal"
    );

    // Right-click opens it again; the note icon sits one slot to the right.
    let (plus_x, plus_y) = new_tab_center(&workspace, &cx);
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Right, plus_x, plus_y);
    crate::test_support::render_frames(&mut cx, handle, 5);
    assert!(
        workspace.read_with(&cx, |workspace, _| workspace.tabs.new_tab_open),
        "right-click did not reveal the picker"
    );
    crate::test_support::click(&mut cx, handle, plus_x + 30.0, plus_y);
    crate::test_support::render_frames(&mut cx, handle, 10);
    let (subnotes, note_title) = workspace.read_with(&cx, |workspace, cx| {
        let index = workspace.spaces.active.expect("a space");
        let entry = workspace.spaces.set.read(cx).get(index).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(index, cx)];
        let title = tab
            .markdown_view()
            .map(|view| (view.read(cx).is_note(), view.read(cx).name().to_string()));
        (entry.subnotes.len(), title)
    });
    assert_eq!(subnotes, 1, "the note picker did not create a subnote");
    assert_eq!(
        note_title,
        Some((true, "New note".to_owned())),
        "the subnote did not open as a note tab"
    );
    assert!(
        dir.join("enumeration/new-note.md").is_file(),
        "the subnote file was not written under the space's folder"
    );

    // Right-click and pick code: an untitled code buffer.
    let (plus_x, plus_y) = new_tab_center(&workspace, &cx);
    crate::test_support::mouse_down(&mut cx, handle, MouseButton::Right, plus_x, plus_y);
    crate::test_support::render_frames(&mut cx, handle, 5);
    crate::test_support::click(&mut cx, handle, plus_x + 60.0, plus_y);
    crate::test_support::render_frames(&mut cx, handle, 10);
    let (open, untitled, title) = workspace.read_with(&cx, |workspace, cx| {
        let index = workspace.spaces.active.expect("a space");
        let entry = workspace.spaces.set.read(cx).get(index).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(index, cx)];
        let view = tab.code_view().expect("a code tab");
        (
            workspace.tabs.new_tab_open,
            view.read(cx).is_untitled(),
            view.read(cx).name().to_string(),
        )
    });
    assert!(!open, "the picker stayed open after picking code");
    assert!(
        untitled,
        "the code picker did not create an untitled buffer"
    );
    assert_eq!(title, "Untitled");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_new_tab_picker_reveals_after_a_hover_dwell() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }
    let dir =
        crate::test_support::temp_project("voidterm-interactions", "new-tab-dwell", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 20);
    crate::test_support::mouse_move(&mut cx, handle, 600.0, 500.0, None);
    crate::test_support::render_frames(&mut cx, handle, 5);

    let (plus_x, plus_y) = new_tab_center(&workspace, &cx);
    // Under the dwell time (400 ms of the 800 ms) the picker stays closed.
    crate::test_support::mouse_move(&mut cx, handle, plus_x, plus_y, None);
    crate::test_support::render_frames(&mut cx, handle, 40);
    assert!(
        !workspace.read_with(&cx, |workspace, _| workspace.tabs.new_tab_open),
        "the picker opened before the dwell elapsed"
    );
    // Leaving cancels the pending reveal.
    crate::test_support::mouse_move(&mut cx, handle, 600.0, 500.0, None);
    crate::test_support::render_frames(&mut cx, handle, 5);
    crate::test_support::mouse_move(&mut cx, handle, plus_x, plus_y, None);
    crate::test_support::render_frames(&mut cx, handle, 45);
    assert!(
        !workspace.read_with(&cx, |workspace, _| workspace.tabs.new_tab_open),
        "the cancelled dwell still revealed the picker"
    );
    // A full dwell reveals it.
    crate::test_support::render_frames(&mut cx, handle, 45);
    assert!(
        workspace.read_with(&cx, |workspace, _| workspace.tabs.new_tab_open),
        "the picker did not reveal after the hover dwell"
    );
    // The pointer can move onto the options without closing it.
    crate::test_support::mouse_move(&mut cx, handle, plus_x + 30.0, plus_y, None);
    crate::test_support::render_frames(&mut cx, handle, 5);
    assert!(
        workspace.read_with(&cx, |workspace, _| workspace.tabs.new_tab_open),
        "moving onto an option closed the picker"
    );
    // Leaving closes it.
    crate::test_support::mouse_move(&mut cx, handle, 600.0, 500.0, None);
    crate::test_support::render_frames(&mut cx, handle, 5);
    assert!(
        !workspace.read_with(&cx, |workspace, _| workspace.tabs.new_tab_open),
        "leaving the slot did not close the picker"
    );
    // A plain click creates a terminal tab and disarms the dwell until leave.
    let (plus_x, plus_y) = new_tab_center(&workspace, &cx);
    crate::test_support::mouse_move(&mut cx, handle, plus_x, plus_y, None);
    crate::test_support::render_frames(&mut cx, handle, 5);
    crate::test_support::click(&mut cx, handle, plus_x, plus_y);
    let (dwell_pending, open_after_click, tabs_after_click) =
        workspace.read_with(&cx, |workspace, cx| {
            let index = workspace.spaces.active.expect("a space");
            let entry = workspace.spaces.set.read(cx).get(index).expect("a space");
            (
                workspace.tabs.new_tab_dwell.is_some(),
                workspace.tabs.new_tab_open,
                entry.tabs.len(),
            )
        });
    assert_eq!(
        tabs_after_click, 3,
        "the plain click did not create a terminal tab"
    );
    assert!(!open_after_click, "the picker opened on a plain + click");
    assert!(
        !dwell_pending,
        "the plain click left the dwell timer running"
    );
    crate::test_support::render_frames(&mut cx, handle, 100);
    assert!(
        !workspace.read_with(&cx, |workspace, _| workspace.tabs.new_tab_open),
        "the picker opened after a plain + click"
    );

    let _ = fs::remove_dir_all(&dir);
}
