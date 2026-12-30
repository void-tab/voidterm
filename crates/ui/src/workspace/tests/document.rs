//! Note document tabs, wiki links, and code blocks.

use super::*;

#[test]
fn a_clipboard_image_is_stored_under_assets_and_linked_from_the_note() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    const PNG: [u8; 70] = [
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64,
        0x60, 0xf8, 0x5f, 0x0f, 0x00, 0x02, 0x87, 0x01, 0x80, 0xeb, 0x47, 0xba, 0x92, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];

    let dir = temp_project("voidterm-window", "clipboard-image", PROJECT_FILES);
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    workspace.update(&mut cx, |workspace, cx| {
        let editor = workspace
            .document(0, cx)
            .expect("a document editor")
            .state
            .clone();
        editor.update(cx, |editor, cx| {
            editor.select_end(cx).expect("select the end");
            editor.paste(
                gpui_kit::ClipboardItem::new_image(&gpui_kit::Image::from_bytes(
                    gpui_kit::ImageFormat::Png,
                    PNG.to_vec(),
                )),
                false,
                cx,
            );
        });
    });
    cx.run_until_parked();

    let assets: Vec<_> = fs::read_dir(dir.join("assets"))
        .expect("assets directory")
        .map(|entry| entry.expect("entry").path())
        .collect();
    assert_eq!(assets.len(), 1, "one pasted image: {assets:?}");
    assert_eq!(
        assets[0].extension().and_then(|ext| ext.to_str()),
        Some("png")
    );
    assert_eq!(fs::read(&assets[0]).expect("stored image"), PNG);

    let saved = fs::read_to_string(dir.join("enumeration.md")).expect("the saved note");
    let name = assets[0]
        .file_name()
        .and_then(|name| name.to_str())
        .expect("file name");
    assert!(
        saved.contains(&format!("](assets/{name})")),
        "the note links the stored image: {saved:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_revealed_code_block_draws_no_code_surface() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "plain-code", PROJECT_FILES);
    // A whitespace-only code line: its center has no glyph, so the pixel
    // there is the block's background (the code surface before this
    // change).
    fs::write(
        dir.join("enumeration.md"),
        "# Enumeration\n\n```bash\n            \n```\n",
    )
    .expect("space");
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    render_frames(&mut cx, handle, 20);

    // The caret at the end is inside the code block, which reveals its
    // source lines.
    workspace.update(&mut cx, |workspace, cx| {
        let editor = workspace
            .document(0, cx)
            .expect("a document editor")
            .state
            .clone();
        editor.update(cx, |editor, cx| {
            editor.select_end(cx).expect("select the end");
        });
    });
    render_frames(&mut cx, handle, 20);

    let bounds = workspace.read_with(&cx, |workspace, cx| {
        let editor = workspace
            .document(0, cx)
            .expect("a document editor")
            .state
            .clone();
        let state = editor.read(cx);
        let id = state.model().document().leaves().last().unwrap().id();
        state.block_bounds(id).expect("revealed code layout")
    });
    let texts = cx
        .update_window(handle, |_, window, _| {
            gpui_kit::base::test_support::texts(window)
        })
        .expect("window");
    for text in &texts {
        eprintln!("TEXT {:?} {:?}", text.text(), text.bounds());
    }

    let image = cx.capture_screenshot(handle).expect("capture");
    let scale = image.width() as f32 / 1280.0;
    let center = bounds.center();
    let pixel = image
        .get_pixel(
            (f32::from(center.x) * scale) as u32,
            (f32::from(center.y) * scale) as u32,
        )
        .0;
    let page = crate::theme::content();
    assert_eq!(
        [pixel[0], pixel[1], pixel[2]],
        [(page >> 16) as u8, (page >> 8) as u8, page as u8],
        "the revealed code block paints the page, not a code surface"
    );

    // Selecting the block as a node must not wrap it in the selection
    // outline (nor the translucent node fill) either.
    workspace.update(&mut cx, |workspace, cx| {
        let editor = workspace
            .document(0, cx)
            .expect("a document editor")
            .state
            .clone();
        editor.update(cx, |editor, cx| editor.select_all(cx));
    });
    render_frames(&mut cx, handle, 20);
    let bounds = workspace.read_with(&cx, |workspace, cx| {
        let editor = workspace
            .document(0, cx)
            .expect("a document editor")
            .state
            .clone();
        let state = editor.read(cx);
        let id = state.model().document().leaves().last().unwrap().id();
        state.block_bounds(id).expect("selected code layout")
    });
    let texts = cx
        .update_window(handle, |_, window, _| {
            gpui_kit::base::test_support::texts(window)
        })
        .expect("window");
    for text in &texts {
        eprintln!("TEXT {:?} {:?}", text.text(), text.bounds());
    }

    let image = cx.capture_screenshot(handle).expect("capture");
    let scale = image.width() as f32 / 1280.0;
    let left_edge = (f32::from(bounds.left()) - 2.0) * scale;
    let middle = f32::from(bounds.center().y) * scale;
    let pixel = image.get_pixel(left_edge as u32, middle as u32).0;
    assert_eq!(
        [pixel[0], pixel[1], pixel[2]],
        [(page >> 16) as u8, (page >> 8) as u8, page as u8],
        "a selected code block is not wrapped in a selection outline"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_wiki_link_opens_the_note_it_names_and_writes_the_one_that_is_missing() {
    let dir = temp_project("voidterm-window", "wiki-link", PROJECT_FILES);
    let (mut cx, handle, workspace) = session_window(&dir);

    // The note that exists opens.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_wiki_link("Foothold", window, cx);
        });
    })
    .expect("open the note");
    cx.run_until_parked();

    let (active, tabs) = workspace.read_with(&cx, |workspace, cx| {
        let active = workspace.spaces.active.expect("an active space");
        let entry = workspace.spaces.set.read(cx).get(active).expect("a space");
        (entry.name().to_owned(), entry.tabs.len())
    });
    assert_eq!(active, "Foothold", "the link opened another note");
    assert!(tabs > 0, "the note did not open");

    // A note that does not exist yet becomes a subnote of the note's space.
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_wiki_link("Lateral Movement", window, cx);
        });
    })
    .expect("open the missing note");
    cx.run_until_parked();

    let written =
        fs::read_to_string(dir.join("foothold/lateral-movement.md")).expect("the new subnote");
    assert!(written.contains("# Lateral Movement"), "{written:?}");
    let (active, subnote, open_title) = workspace.read_with(&cx, |workspace, cx| {
        let index = workspace.spaces.active.expect("an active space");
        let entry = workspace.spaces.set.read(cx).get(index).expect("a space");
        let subnote = entry
            .subnotes
            .iter()
            .any(|note| note.slug == "lateral-movement");
        let tab = &entry.tabs[workspace.active_tab_of(index, cx)];
        let open_title = tab
            .markdown_view()
            .map(|view| view.read(cx).name().to_string());
        (entry.name().to_owned(), subnote, open_title)
    });
    assert_eq!(active, "Foothold", "the space changed");
    assert!(subnote, "the subnote was not listed under the note space");
    assert_eq!(open_title.as_deref(), Some("Lateral Movement"));

    let _ = handle;
    let _ = fs::remove_dir_all(&dir);
}
