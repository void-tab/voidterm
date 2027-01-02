use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use gpui_kit::component::IndexPath;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, Entity, HeadlessAppContext, Keystroke, PlatformInput, SharedString, point, px,
};

use super::tabs::active_after_move;
use super::window::{background_appearance, is_dark_appearance};
use super::*;
use crate::project::{PathSpace, Project};
use crate::status::CommandStatus;
use crate::terminal_view::TerminalEvent;
use crate::test_support::*;
use gpui_kit::Axis;
use gpui_kit::WindowBackgroundAppearance;

mod attention;
mod code;
mod document;
mod events;
mod files;
mod find;
mod layouts;
mod palette;
mod plugins;
mod remotes;
mod remotes_catalog;
mod session;
mod settings;
mod spaces;
mod subnotes;
mod switcher;
mod tabs;
mod terminal;
mod window;

/// The labels the open menu draws.
fn menu_labels(workspace: &Workspace) -> Vec<String> {
    workspace
        .overlays
        .menu
        .as_ref()
        .map(|menu| {
            menu.items
                .iter()
                .map(|item| item.label.to_string())
                .collect::<Vec<String>>()
        })
        .unwrap_or_default()
}

/// The commands the palette lists, by ID.
fn palette_rows(workspace: &Workspace) -> Vec<String> {
    workspace
        .overlays
        .palette
        .as_ref()
        .map(|palette| {
            palette
                .sections
                .iter()
                .flat_map(|section| section.rows.iter())
                .map(|row| row.id.to_string())
                .collect::<Vec<String>>()
        })
        .unwrap_or_default()
}

/// The keystroke Linux sends for a chord it folds: the symbol, with Ctrl.
///
/// The platform reports `Ctrl+Shift+2` as `@` with Ctrl and drops the shift, so the
/// chords the table writes have to be read back out of the platform's spelling.
fn platform_keystroke(symbol: &str) -> Keystroke {
    Keystroke {
        key: symbol.to_owned(),
        key_char: None,
        modifiers: gpui_kit::Modifiers {
            control: true,
            ..gpui_kit::Modifiers::none()
        },
    }
}

/// The window a project opens in, with a file open in a code tab.
fn code_window(
    dir: &Path,
    file: &Path,
) -> (HeadlessAppContext, AnyWindowHandle, Entity<Workspace>) {
    let mut cx = headless_context();
    cx.update(super::bind_keys);
    let (handle, workspace) = project_window(&mut cx, dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.open_code_file(file.to_path_buf(), window, cx);
        });
    })
    .expect("open the file");
    cx.run_until_parked();
    (cx, handle, workspace)
}

/// The text the editor of the active code tab holds.
fn code_editor_text(workspace: &Entity<Workspace>, cx: &HeadlessAppContext) -> String {
    workspace.read_with(cx, |workspace, cx| {
        let entry = workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space");
        let tab = &entry.tabs[workspace.active_tab_of(0, cx)];
        let view = tab.code_view().expect("a code tab");
        view.read(cx).state.read(cx).value().to_string()
    })
}

/// The names the prompt's list holds.
fn prompt_names(workspace: &Workspace) -> Vec<String> {
    workspace
        .overlays
        .file_prompt
        .as_ref()
        .expect("the prompt")
        .entries
        .iter()
        .map(|entry| entry.name.clone())
        .collect()
}

/// Enter a name into the open tree prompt and submit it.
fn submit_tree_name(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    workspace: &Entity<Workspace>,
    name: &str,
) {
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| {
            let prompt = workspace
                .overlays
                .tree_prompt
                .as_ref()
                .expect("the tree prompt");
            let input = prompt.input.clone();
            input.update(cx, |input, cx| input.set_value(name, window, cx));
            workspace.submit_tree_prompt(window, cx);
        });
    })
    .expect("submit the tree name");
    cx.run_until_parked();
}

/// The window a project opens in, with the project already made.
fn session_window(dir: &Path) -> (HeadlessAppContext, AnyWindowHandle, Entity<Workspace>) {
    let mut cx = headless_context();
    let (handle, workspace) = project_window(&mut cx, dir);
    cx.run_until_parked();
    (cx, handle, workspace)
}

/// The session file a project keeps beside its metadata.
fn write_session(dir: &Path, file: &super::session::SessionFile) {
    fs::create_dir_all(dir.join(".voidterm")).expect("metadata dir");
    fs::write(
        dir.join(".voidterm").join("session.toml"),
        toml::to_string(file).expect("session text"),
    )
    .expect("session file");
}

/// A saved session for the `foothold` space: one tab holding a split of a titled shell and
/// a file, with the shell focused.
fn foothold_session(dir: &Path) -> super::session::SessionFile {
    super::session::SessionFile {
        version: super::session::SESSION_VERSION,
        root: Some(dir.to_path_buf()),
        sidebar: true,
        active: Some(super::SpaceId::Note {
            id: None,
            slug: "foothold".into(),
        }),
        spaces: vec![super::session::SessionSpace {
            active: 0,
            key: super::SpaceId::Note {
                id: None,
                slug: "foothold".into(),
            },
            name: None,
            tabs: vec![super::session::SessionTab {
                focus: Some(vec![0]),
                root: super::session::SessionNode::Split {
                    axis: super::session::SessionAxis::Horizontal,
                    ratio: 0.3,
                    first: Box::new(super::session::SessionNode::Terminal {
                        cwd: Some(dir.to_path_buf()),
                        title: Some("logs".into()),
                    }),
                    second: Box::new(super::session::SessionNode::Code {
                        path: dir.join("foothold.md"),
                    }),
                },
                startup: None,
                env: Default::default(),
                cwd: None,
                shared: false,
                notify_on_finish: false,
            }],
        }],
    }
}

/// The text the terminal currently shows.
fn terminal_text(terminal: &Entity<TerminalView>, cx: &HeadlessAppContext) -> String {
    terminal.read_with(cx, |terminal, _| {
        terminal
            .plugin_snapshot(None)
            .map(|snapshot| snapshot.text)
            .unwrap_or_default()
    })
}

/// Wait for `needle` to appear in the terminal's screen; the pane pumps on a timer.
fn wait_for_terminal_text(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    terminal: &Entity<TerminalView>,
    needle: &str,
) {
    for _ in 0..150 {
        render_frames(cx, handle, 1);
        if terminal_text(terminal, cx).contains(needle) {
            return;
        }
    }
    panic!(
        "the terminal never showed {needle:?}:\n{}",
        terminal_text(terminal, cx)
    );
}
