//! Opening a binary file and the message the window shows.

use super::*;

#[test]
fn a_binary_file_is_not_opened_and_the_window_says_why() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the window render");
        return;
    }

    let dir = temp_project("voidterm-window", "binary", PROJECT_FILES);
    let file = dir.join("library.rlib");
    fs::write(&file, [0x7f, 0x45, 0x4c, 0x46, 0x00, 0x02]).expect("the binary file");

    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, &dir);
    cx.run_until_parked();

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(file.clone(), window, cx);
        });
    })
    .expect("open the file");
    cx.run_until_parked();

    workspace.read_with(&cx, |workspace, cx| {
        let entry = workspace.spaces.set.read(cx).get(0).expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        assert!(!tab.is_code(), "the binary file opened in a code tab");
        let message = workspace
            .overlays
            .error
            .clone()
            .expect("the window says nothing about the file");
        assert!(
            message.contains("library.rlib") && message.contains("binary"),
            "the message does not name the file as binary: {message:?}"
        );
    });

    let _ = fs::remove_dir_all(&dir);
}
