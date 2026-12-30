//! Opening the window and switching between the document and terminal tabs.

use super::*;
#[test]
fn the_window_opens_on_the_document_and_switches_to_the_terminal_tab() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "tabs", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    render_frames(&mut cx, handle, 30);

    // A note space keeps its document tab; closing it is refused.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.close_tab(0, window, cx));
    })
    .expect("try to close the document tab");
    workspace.update(&mut cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        assert!(entry.tabs[0].is_document());
        assert_eq!(entry.tabs.len(), 2);
    });

    // The first H1 is the permanent inline title; the editor holds the body below it.
    let (title, body) = workspace.read_with(&cx, |workspace, cx| {
        let document = workspace.document(0, cx).expect("a document editor");
        (
            document.title.read(cx).value().to_string(),
            document.state.read(cx).source(),
        )
    });
    assert_eq!(title, "Enumeration");
    assert!(!body.contains("# Enumeration"), "{body:?}");
    assert!(body.contains("web-01"), "{body:?}");

    // An edit in the note emits a change, and the workspace writes the canonical Markdown.
    workspace.update(&mut cx, |workspace, cx| {
        let state = workspace
            .document(0, cx)
            .expect("a document editor")
            .state
            .clone();
        state.update(cx, |editor, cx| {
            editor.select_end(cx).expect("select the end");
            editor.paste(
                gpui_kit::ClipboardItem::new_string("typed in the note".to_owned()),
                true,
                cx,
            );
        });
    });
    cx.run_until_parked();
    let saved = fs::read_to_string(dir.join("enumeration.md")).expect("the edited document");
    assert!(saved.contains("typed in the note"), "{saved:?}");

    let texts = cx
        .update_window(handle, |_, window, _| {
            gpui_kit::base::test_support::texts(window)
        })
        .expect("window");
    for text in &texts {
        eprintln!("TEXT {:?} {:?}", text.text(), text.bounds());
    }

    let image = cx.capture_screenshot(handle).expect("capture");
    let (width, height) = image.dimensions();
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        image
            .save(format!("{out}/workspace.png"))
            .expect("save the window frame");
    }
    assert!(width >= 1200 && height >= 700, "{width}x{height}");

    // The document page is the content area, inset by the margin.
    let content = crate::theme::content();
    let page = image.get_pixel(width / 2, height / 2).0;
    assert_eq!(
        [page[0], page[1], page[2]],
        [(content >> 16) as u8, (content >> 8) as u8, content as u8],
        "the document page did not fill the content area"
    );

    // The page's own paint squares the panel's corners; the masks cut them back to the arc.
    let scale = width as f32 / 1280.0;
    let left = crate::theme::SIDEBAR_WIDTH * scale;
    let right = (1280.0 - crate::theme::PANEL_MARGIN) * scale;
    let bottom = (800.0 - crate::theme::PANEL_MARGIN) * scale;
    let app = crate::theme::app();
    let app_rgb = [(app >> 16) as u8, (app >> 8) as u8, app as u8];
    // The masks only exist while the chrome is opaque: over translucent chrome an opaque
    // mask would hide the desktop. At lower opacity the page's own square corner stands.
    if crate::theme::chrome_opacity() >= 1.0 {
        for (x, y) in [(left + 1.0, bottom - 1.0), (right - 1.0, bottom - 1.0)] {
            let pixel = image.get_pixel(x as u32, y as u32).0;
            assert_eq!(
                [pixel[0], pixel[1], pixel[2]],
                app_rgb,
                "the panel corner at ({x}, {y}) is not cut back to the arc"
            );
        }
    }
    let inside = image
        .get_pixel(
            (right - 2.0) as u32,
            (bottom - (crate::theme::PANEL_RADIUS + 2.0) * scale) as u32,
        )
        .0;
    assert_eq!(
        [inside[0], inside[1], inside[2]],
        [(content >> 16) as u8, (content >> 8) as u8, content as u8],
        "the page does not reach the panel's rounded right edge"
    );

    // The editor shows text.
    let bright = (0..height)
        .step_by(3)
        .flat_map(|y| (0..width).step_by(3).map(move |x| (x, y)))
        .any(|(x, y)| {
            let pixel = image.get_pixel(x, y).0;
            pixel[0] > 150 && pixel[1] > 150 && pixel[2] > 150
        });
    assert!(bright, "no text pixels; the window is blank");

    // A title commit rewrites the H1 and renames the file; a clash is rejected.
    workspace.update(&mut cx, |workspace, cx| {
        let state = workspace
            .document(0, cx)
            .expect("a document editor")
            .state
            .clone();
        state.update(cx, |editor, cx| {
            editor.set_source("edited", cx).expect("replace the body");
        });
        workspace.save_document(0, "edited", cx);
        workspace.commit_title(0, "Recon", cx);
        assert_eq!(
            workspace
                .spaces
                .set
                .read(cx)
                .get(0)
                .expect("a space")
                .topical()
                .expect("a note space")
                .name,
            "Recon"
        );
        assert!(
            workspace
                .project
                .as_ref()
                .expect("a project")
                .spaces()
                .iter()
                .any(|space| space.name == "Recon")
        );
        let project = workspace.project.as_ref().expect("a project");
        assert!(project.space_id("recon").is_some());
        assert!(project.space_id("enumeration").is_none());

        workspace.commit_title(0, "Foothold", cx);
        assert_eq!(
            workspace
                .spaces
                .set
                .read(cx)
                .get(0)
                .expect("a space")
                .topical()
                .expect("a note space")
                .name,
            "Recon"
        );
        assert!(workspace.document(0, cx).unwrap().title_error.is_some());
        cx.notify();
    });

    // The inline title commits on Enter through the input's own event, rejecting a clash.
    let commit_title = |value: &str, cx: &mut HeadlessAppContext| {
        let value = value.to_owned();
        let workspace = workspace.clone();
        cx.update_window(handle, move |_, window, cx| {
            let title = workspace
                .read(cx)
                .documents
                .editors
                .values()
                .next()
                .map(|document| document.title.clone())
                .expect("a document editor");
            title.update(cx, |input, cx| {
                input.set_value(value.clone(), window, cx);
                input.focus_handle(cx).focus(window, cx);
            });
            window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx);
        })
        .expect("type the title");
        cx.run_until_parked();
    };
    commit_title("Foothold", &mut cx);
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| {
            workspace
                .spaces
                .set
                .read(cx)
                .get(0)
                .expect("a space")
                .topical()
                .expect("a note space")
                .name
                .clone()
        }),
        "Recon",
        "a clashing title does not rename the space"
    );
    commit_title("Recon 2", &mut cx);
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| {
            workspace
                .spaces
                .set
                .read(cx)
                .get(0)
                .expect("a space")
                .topical()
                .expect("a note space")
                .name
                .clone()
        }),
        "Recon 2"
    );
    assert!(!dir.join("enumeration.md").exists());
    assert!(!dir.join("recon.md").exists());
    let saved = fs::read_to_string(dir.join("recon-2.md")).expect("saved document");
    assert_eq!(saved, "# Recon 2\n\nedited\n");

    // The project watcher must not turn a rename into a duplicate row.
    workspace.update(&mut cx, |workspace, cx| workspace.sync_spaces(cx));
    assert_eq!(
        workspace.read_with(&cx, |workspace, cx| workspace.spaces.set.read(cx).len()),
        2,
        "a rename leaves two spaces, not a duplicate and an orphan"
    );

    // A row inserted before the document shifts its index; title events must still find it.
    workspace.update(&mut cx, |workspace, cx| {
        let project = workspace.project.as_mut().expect("a project");
        let root = project.root.clone();
        let space = project.create_space("Aaa").expect("another space");
        workspace.spaces.set.update(cx, |spaces, _| {
            spaces.insert(0, SpaceEntry::note(space, root));
        });
        if let Some(active) = workspace.spaces.active.as_mut() {
            *active += 1;
        }
        cx.notify();
    });

    // Renaming back to the original name must work.
    commit_title("Enumeration", &mut cx);
    let (name, error) = workspace.read_with(&cx, |workspace, cx| {
        let id = *workspace
            .documents
            .editors
            .keys()
            .next()
            .expect("the document");
        let index = workspace
            .spaces
            .set
            .read(cx)
            .iter()
            .position(|entry| entry.id == id)
            .expect("the document's space");
        (
            workspace
                .spaces
                .set
                .read(cx)
                .get(index)
                .expect("a space")
                .topical()
                .expect("a note space")
                .name
                .clone(),
            workspace
                .document(index, cx)
                .expect("a document")
                .title_error
                .clone(),
        )
    });
    assert_eq!(name, "Enumeration");
    assert!(error.is_none(), "{error:?}");
    assert!(!dir.join("recon-2.md").exists());
    let saved = fs::read_to_string(dir.join("enumeration.md")).expect("renamed back");
    assert_eq!(saved, "# Enumeration\n\nedited\n");

    // The terminal tab owns the same area and carries the terminal's own background.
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
    render_frames(&mut cx, handle, 40);

    let texts = cx
        .update_window(handle, |_, window, _| {
            gpui_kit::base::test_support::texts(window)
        })
        .expect("window");
    for text in &texts {
        eprintln!("TEXT {:?} {:?}", text.text(), text.bounds());
    }

    let image = cx.capture_screenshot(handle).expect("capture");
    let (width, height) = image.dimensions();
    if let Ok(out) = std::env::var("UI_FRAME_DIR") {
        image
            .save(format!("{out}/terminal-tab.png"))
            .expect("save the terminal tab");
    }
    let background = crate::theme::content();
    let background = [
        (background >> 16) as u8,
        (background >> 8) as u8,
        background as u8,
    ];
    let terminal = image.get_pixel(width / 2, height - 120).0;
    assert_eq!(
        [terminal[0], terminal[1], terminal[2]],
        background,
        "the terminal tab did not paint the grid"
    );

    // The pane's own background squares the panel's bottom corners unless it is rounded to
    // the panel radius: GPUI clips children to a plain rect. The corner must match the chrome
    // outside the panel, whatever the chrome's opacity composites to.
    for (corner, outside) in [(right - 1.0, right + 2.0), (left + 1.0, left - 2.0)] {
        let pixel = image.get_pixel(corner as u32, (bottom - 1.0) as u32).0;
        let chrome = image.get_pixel(outside as u32, (bottom - 1.0) as u32).0;
        assert_eq!(
            [pixel[0], pixel[1], pixel[2]],
            [chrome[0], chrome[1], chrome[2]],
            "the terminal squares the panel corner at ({corner}, {})",
            bottom - 1.0
        );
    }

    let mut colors = HashSet::new();
    for y in (0..height).step_by(11) {
        for x in (0..width).step_by(11) {
            colors.insert(image.get_pixel(x, y).0);
        }
    }
    assert!(colors.len() > 12, "only {} colors", colors.len());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_closed_terminal_tab_reopens_with_the_same_live_terminal() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "reopen-tab", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    let (space, terminal, before) = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("an active space");
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        let terminal = entry.terminal_tab(None).expect("a terminal tab");
        let pane = entry.tabs[terminal].terminals()[0].clone();
        (space, (terminal, pane), entry.tabs.len())
    });
    let (terminal_index, pane) = terminal;
    let entity = pane.entity_id();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.close_tab(terminal_index, window, cx);
        });
    })
    .expect("close tab");
    workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        assert_eq!(entry.tabs.len(), before - 1);
        assert_eq!(workspace.closed_tabs.len(), 1);
    });

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.reopen_closed_tab(window, cx));
    })
    .expect("reopen tab");
    workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(space).expect("a space");
        assert_eq!(entry.tabs.len(), before);
        let reopened = entry.terminal_tab(None).expect("a terminal tab");
        assert_eq!(
            entry.tabs[reopened].terminals()[0].entity_id(),
            entity,
            "the reopened tab did not keep the same terminal"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}
