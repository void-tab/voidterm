//! Long names stay on their row.

use super::*;

#[test]
fn a_long_name_in_the_tree_stays_on_its_row() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "long-name", PROJECT_FILES);
    let long = "aaa-a-name-too-long-for-the-sidebar.ts";
    fs::write(dir.join(long), "export const a = 1;\n").expect("the file");
    fs::write(dir.join("zzz.ts"), "export const a = 1;\n").expect("the file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, _window, cx| {
        workspace.update(cx, |workspace, cx| workspace.toggle_file_tree(cx));
    })
    .expect("unfold the tree");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    // The name is cut to its row: it is one line, and it ends inside the
    // sidebar, the way VSCode cuts a name that does not fit.
    let name = cx
        .update_window(handle, |_, window, _| {
            window.try_find(SharedString::from(format!(
                "tree-name-{}",
                dir.join(long).display()
            )))
        })
        .expect("window")
        .expect("the tree names the file");
    assert!(
        name.bounds().size.height <= px(crate::sidebar::TREE_ROW_HEIGHT),
        "the name wrapped onto a second line: {:?}",
        name.bounds()
    );
    assert!(
        name.bounds().origin.x + name.bounds().size.width <= px(crate::theme::SIDEBAR_WIDTH),
        "the name spilled out of the sidebar: {:?}",
        name.bounds()
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_long_name_in_the_file_prompt_stays_on_its_row() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "long-prompt", PROJECT_FILES);
    let long =
        "aaa-a-file-name-that-is-by-far-the-longest-name-in-the-prompt-list-of-the-window.ts";
    fs::write(dir.join(long), "export const a = 1;\n").expect("the file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_file_prompt(window, cx));
    })
    .expect("open the prompt");
    cx.run_until_parked();
    render_frames(&mut cx, handle, 5);

    // The name is cut to its row: one line, and inside the prompt's card.
    let name = cx
        .update_window(handle, |_, window, _| {
            window.try_find(SharedString::from(format!(
                "file-name-{}",
                dir.join(long).display()
            )))
        })
        .expect("window")
        .expect("the prompt names the file");
    assert!(
        name.bounds().size.height <= px(crate::workspace::files::ROW_HEIGHT),
        "the name wrapped onto a second line: {:?}",
        name.bounds()
    );
    assert!(
        name.bounds().origin.x + name.bounds().size.width
            <= px(640.0 + crate::workspace::files::PROMPT_WIDTH / 2.0),
        "the name spilled out of the prompt: {:?}",
        name.bounds()
    );

    let _ = fs::remove_dir_all(&dir);
}
