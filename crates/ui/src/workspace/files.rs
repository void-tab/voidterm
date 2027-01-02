//! The file prompt: the directory it starts in, the files it lists, and the match that
//! narrows the list as the user types. It also holds what a file on disk holds: text an
//! editor can show, or bytes it cannot.

use super::remote::remote_join;
use super::*;
use crate::file_service;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{MoveDown, MoveUp};

use crate::primitives;
use crate::settings::display_path;

/// The prompt's width.
pub(super) const PROMPT_WIDTH: f32 = 520.0;
/// How far below the window's top edge the prompt sits.
const PROMPT_TOP: f32 = 120.0;
/// How many rows the list shows before it scrolls.
const MAX_ROWS: usize = 8;
/// The height of one row in the list.
pub(super) const ROW_HEIGHT: f32 = 26.0;

pub(super) use workspace_fs::{FileEntry, read_directory};

/// The prompt that asks for the path of the file to open in a code tab.
pub(super) struct FilePrompt {
    /// The field the path is typed in.
    pub(super) input: Entity<InputState>,
    /// The directory the prompt starts in: the project root, or the focused path space's.
    pub(super) root: PathBuf,
    /// The directory the list reads: the root, or the one the field names.
    pub(super) dir: PathBuf,
    /// The entries the list shows.
    pub(super) entries: Vec<FileEntry>,
    /// The row the list has highlighted.
    pub(super) selected: Option<usize>,
    /// What went wrong last, shown under the list.
    pub(super) error: Option<SharedString>,
    _events: Subscription,
}

impl Workspace {
    /// The directory the window's files live in.
    ///
    /// A path space is a directory, so the files under it are the ones the user means. A
    /// note space belongs to the project, so the project is the directory. A window with no
    /// project falls back to the directory its shells start in. The prompt and the tree both
    /// start here.
    pub(super) fn files_root(&self, cx: &App) -> PathBuf {
        let (candidate, fallback) = self.file_roots(cx);
        if candidate.is_dir() {
            candidate
        } else {
            fallback
        }
    }

    /// The directory the window's files live in, and the one to use when it is gone.
    ///
    /// The first is the focused space's directory, the second the project's. Which one
    /// the tree is over is decided off the UI thread: the disk decides whether the first
    /// is still a directory.
    pub(super) fn file_roots(&self, cx: &App) -> (PathBuf, PathBuf) {
        let candidate = self
            .active_space_entry(cx)
            .filter(|entry| !entry.is_topical() && !entry.is_remote())
            .map(|entry| entry.root().to_path_buf());
        let fallback = self
            .project
            .as_ref()
            .map(|project| project.root.clone())
            .unwrap_or_else(|| self.work_dir.clone());
        (candidate.unwrap_or_else(|| fallback.clone()), fallback)
    }

    /// Ask for the path of the file to open.
    pub(super) fn open_file_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.file_prompt.is_some() {
            return;
        }
        self.dismiss_overlays();
        let root = self.files_root(cx);
        let input = cx
            .new(|cx| InputState::new(window, cx).placeholder(SharedString::from("File to open")));
        let events = cx.subscribe_in(
            &input,
            window,
            |workspace, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => workspace.refresh_file_prompt(cx),
                InputEvent::PressEnter { .. } => workspace.submit_file_prompt(window, cx),
                _ => {}
            },
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.overlays.file_prompt = Some(FilePrompt {
            input,
            dir: root.clone(),
            root,
            entries: Vec::new(),
            selected: None,
            error: None,
            _events: events,
        });
        self.refresh_file_prompt(cx);
        cx.notify();
    }

    /// Narrow the list to what the field holds.
    ///
    /// The directory is read on the background executor: a huge directory would
    /// otherwise stall typing on every keystroke. A reading that lands after a newer
    /// query is dropped.
    fn refresh_file_prompt(&mut self, cx: &mut Context<Self>) {
        let Some((root, query)) = self.overlays.file_prompt.as_ref().map(|prompt| {
            (
                prompt.root.clone(),
                prompt.input.read(cx).value().to_string(),
            )
        }) else {
            return;
        };
        let remote_project =
            self.remote_project_context()
                .and_then(|(remote_id, remote_root, host)| {
                    let (_, rpc, _) = self.remote_project_rpc(cx)?;
                    Some((remote_id, remote_root, host, rpc))
                });
        let remote_directory = if let Some((_, remote_root, _, _)) = &remote_project {
            match remote_query_dir(remote_root, split_query(&query).0) {
                Some(directory) => Some(directory),
                None => {
                    if let Some(prompt) = self.overlays.file_prompt.as_mut() {
                        prompt.entries.clear();
                        prompt.selected = None;
                        prompt.error = Some(SharedString::from(
                            "Path is outside the remote project root",
                        ));
                        cx.notify();
                    }
                    return;
                }
            }
        } else {
            None
        };
        self.documents.file_prompt_request += 1;
        let request = self.documents.file_prompt_request;
        let initial_dir = match (&remote_project, &remote_directory) {
            (Some((remote_id, _, _, _)), Some(remote_directory)) => {
                file_service::mirror_path(remote_id, remote_directory)
                    .unwrap_or_else(|_| root.clone())
            }
            _ => root.join(split_query(&query).0),
        };
        if let Some(prompt) = self.overlays.file_prompt.as_mut() {
            prompt.dir = initial_dir;
            prompt.selected = None;
            prompt.error = None;
        }
        cx.spawn(async move |workspace, cx| {
            let (entries, dir, error) = cx
                .background_executor()
                .spawn(async move {
                    if let (Some((remote_id, _, _, rpc)), Some(remote_directory)) =
                        (remote_project, remote_directory)
                    {
                        match rpc.list_dir_with_hidden(&remote_directory, false) {
                            Ok(listing) => {
                                let (_, filter) = split_query(&query);
                                let mut entries: Vec<(u8, FileEntry)> = listing
                                    .entries
                                    .into_iter()
                                    .filter_map(|entry| {
                                        let rank = rank(&entry.name, filter)?;
                                        let remote_path = remote_join(&listing.path, &entry.name);
                                        let path =
                                            file_service::mirror_path(&remote_id, &remote_path)
                                                .ok()?;
                                        Some((
                                            rank,
                                            FileEntry {
                                                path,
                                                name: entry.name,
                                                is_dir: entry.is_dir,
                                            },
                                        ))
                                    })
                                    .collect();
                                entries.sort_by_key(|(rank, entry)| (*rank, !entry.is_dir));
                                let dir = file_service::mirror_path(&remote_id, &listing.path)
                                    .unwrap_or_default();
                                (
                                    entries.into_iter().map(|(_, entry)| entry).collect(),
                                    dir,
                                    None,
                                )
                            }
                            Err(error) => (
                                Vec::new(),
                                file_service::mirror_path(&remote_id, &remote_directory)
                                    .unwrap_or_default(),
                                Some(format!("Could not read {remote_directory}: {error}")),
                            ),
                        }
                    } else {
                        let entries = matching_entries(&root, &query);
                        let dir = root.join(split_query(&query).0);
                        (entries, dir, None)
                    }
                })
                .await;
            workspace
                .update(cx, |workspace, cx| {
                    if workspace.documents.file_prompt_request != request {
                        return;
                    }
                    let Some(prompt) = workspace.overlays.file_prompt.as_mut() else {
                        return;
                    };
                    prompt.entries = entries;
                    prompt.dir = dir;
                    prompt.selected = None;
                    prompt.error = error.map(SharedString::from);
                    cx.notify();
                })
                .ok();
        })
        .detach();
        cx.notify();
    }

    /// Move the list's highlight.
    fn move_file_prompt_selection(&mut self, step: isize) {
        let Some(prompt) = self.overlays.file_prompt.as_mut() else {
            return;
        };
        if prompt.entries.is_empty() {
            return;
        }
        let count = prompt.entries.len() as isize;
        let next = match prompt.selected {
            Some(selected) => (selected as isize + step).rem_euclid(count),
            None if step > 0 => 0,
            None => count - 1,
        };
        prompt.selected = Some(next as usize);
    }

    /// Step into `path`: the field names the directory and the list shows what is inside it.
    fn open_file_prompt_directory(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(prompt) = self.overlays.file_prompt.as_ref() else {
            return;
        };
        let text = if let Some((remote_id, remote_root, _)) = self.remote_project_context() {
            file_service::unmirror_path(&remote_id, path)
                .map(|remote| {
                    let root = remote_root.trim_end_matches('/');
                    let relative = if remote == remote_root {
                        ""
                    } else {
                        remote
                            .strip_prefix(root)
                            .unwrap_or(&remote)
                            .trim_start_matches('/')
                    };
                    if relative.is_empty() {
                        "./".to_owned()
                    } else {
                        format!("{relative}/")
                    }
                })
                .unwrap_or_else(|_| descend_text(&prompt.root, path))
        } else {
            descend_text(&prompt.root, path)
        };
        let input = prompt.input.clone();
        input.update(cx, |input, cx| input.set_value(text, window, cx));
        self.refresh_file_prompt(cx);
    }

    /// Enter in the prompt: open the file the list has highlighted.
    fn submit_file_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.overlays.file_prompt.as_ref() else {
            return;
        };
        let entry = prompt
            .selected
            .and_then(|index| prompt.entries.get(index))
            .cloned();
        let root = prompt.root.clone();
        let value = prompt.input.read(cx).value().to_string();

        // A directory is a step deeper: the list shows what is inside it.
        if let Some(entry) = entry.as_ref().filter(|entry| entry.is_dir) {
            let path = entry.path.clone();
            self.open_file_prompt_directory(&path, window, cx);
            return;
        }
        // A file opens in a code tab of its own.
        if let Some(entry) = entry {
            self.open_file_prompt_entry(entry.path, entry.is_dir, window, cx);
            return;
        }
        // Nothing is highlighted: the field names the path itself.
        let value = value.trim();
        if value.is_empty() {
            return;
        }
        if let Some((remote_id, remote_root, _)) = self.remote_project_context() {
            let Some(remote_path) = remote_value_path(&remote_root, value) else {
                if let Some(prompt) = self.overlays.file_prompt.as_mut() {
                    prompt.error = Some(SharedString::from(
                        "Path is outside the remote project root",
                    ));
                    cx.notify();
                }
                return;
            };
            if let Ok(mirror) = file_service::mirror_path(&remote_id, &remote_path) {
                self.open_file_prompt_entry(mirror, value.ends_with('/'), window, cx);
                return;
            }
        }
        let path = resolve(&root, value);
        // A directory is a step deeper, unless the list already shows what is inside it.
        if path.is_dir() && path != root.join(split_query(value).0) {
            self.open_file_prompt_directory(&path, window, cx);
            return;
        }
        if path.is_file() {
            self.open_file_prompt_entry(path, false, window, cx);
            return;
        }
        // The list's first row is the file the field means: `pay` for `payload.sh`.
        let first = self
            .overlays
            .file_prompt
            .as_ref()
            .and_then(|prompt| prompt.entries.first().cloned());
        if let Some(entry) = first {
            self.open_file_prompt_entry(entry.path, entry.is_dir, window, cx);
            return;
        }
        // Nothing matched: the field names a file that is not there.
        if let Some(prompt) = self.overlays.file_prompt.as_mut() {
            prompt.error = Some(SharedString::from(format!(
                "{} is not a file",
                path.display()
            )));
        }
        cx.notify();
    }

    /// Open the entry the list holds: a file opens, a directory is stepped into.
    fn open_file_prompt_entry(
        &mut self,
        path: PathBuf,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_dir {
            self.open_file_prompt_directory(&path, window, cx);
            return;
        }
        // The file is read off the UI thread: the prompt says why when it turns
        // out the file cannot be opened.
        self.open_code_file(path, window, cx);
    }

    /// The prompt, drawn over the window.
    pub(super) fn file_prompt_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let prompt = self.overlays.file_prompt.as_ref()?;
        let input = prompt.input.clone();
        let error = prompt.error.clone();
        let dir = prompt.dir.clone();
        let entries = prompt.entries.clone();
        let selected = prompt.selected;
        let workspace = cx.entity();

        let on_cancel = {
            let workspace = workspace.clone();
            move |_: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.file_prompt = None;
                    cx.notify();
                });
            }
        };
        let on_backdrop = on_cancel.clone();

        let heading = div()
            .text_size(px(12.0))
            .text_color(color(theme::muted()))
            .child("Open a file in a code tab");
        let field = div()
            .h(px(38.0))
            .px_3()
            .flex()
            .items_center()
            .border_1()
            .border_color(color(theme::border()))
            .rounded(px(theme::RADIUS))
            .child(
                Input::new(&input)
                    .appearance(false)
                    .bordered(false)
                    .h_full()
                    .w_full()
                    .text_size(px(theme::UI_SIZE)),
            );

        // The list: the directory the prompt reads, and the files in it.
        let mut rows: Vec<AnyElement> = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            rows.push(file_row(
                entry,
                selected == Some(index),
                &workspace,
                window,
                cx,
            ));
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .h(px(ROW_HEIGHT))
                    .px_2()
                    .flex()
                    .items_center()
                    .text_size(px(11.0))
                    .text_color(color(theme::dim()))
                    .child("Nothing here")
                    .into_any_element(),
            );
        }
        let list = div()
            .id("file-prompt-list")
            .max_h(px(ROW_HEIGHT * MAX_ROWS as f32))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .children(rows);

        let hint = div()
            .text_size(px(11.0))
            .text_color(color(theme::dim()))
            .child("Enter opens the file, Escape closes");

        let on_move_down = {
            let workspace = workspace.clone();
            move |_: &MoveDown, _: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.move_file_prompt_selection(1);
                    cx.notify();
                    cx.stop_propagation();
                });
            }
        };
        let on_move_up = {
            let workspace = workspace.clone();
            move |_: &MoveUp, _: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.move_file_prompt_selection(-1);
                    cx.notify();
                    cx.stop_propagation();
                });
            }
        };

        let mut card = div()
            .w(px(PROMPT_WIDTH))
            .max_w(relative(0.94))
            .rounded(px(theme::RADIUS))
            .bg(color(theme::surface()))
            .border_1()
            .border_color(color(theme::border()))
            .shadow_md()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            // A click inside the prompt is not a click on the backdrop.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    on_cancel(window, cx);
                }
            })
            // The list owns the arrow keys: the field is a filter, not a cursor.
            .capture_action(on_move_down)
            .capture_action(on_move_up)
            .child(heading)
            .child(field)
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(color(theme::dim()))
                    .child(display_path(&dir)),
            )
            .child(list)
            .child(hint);
        if let Some(error) = error {
            card = card.child(
                div()
                    .text_size(px(11.0))
                    .text_color(color(theme::error()))
                    .child(error),
            );
        }

        let card = primitives::enter_rise("file-prompt-card", card, primitives::ENTER_TRAVEL);
        let overlay = div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(PROMPT_TOP))
            .bg(theme::overlay())
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                on_backdrop(window, cx);
            })
            .child(card);
        Some(primitives::enter_backdrop("file-prompt-backdrop", overlay).into_any_element())
    }
}

/// One row in the list: the entry's icon and its name.
fn file_row(
    entry: &FileEntry,
    selected: bool,
    workspace: &Entity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let icon = if entry.is_dir {
        IconName::Folder
    } else {
        crate::file_icon::file_icon(&entry.path)
    };
    let tint = if selected {
        theme::accent()
    } else {
        theme::dim()
    };
    let path = entry.path.clone();
    let is_dir = entry.is_dir;
    let workspace = workspace.clone();
    let id = gpui_kit::ElementId::from(SharedString::from(format!("file-{}", path.display())));
    let selected_t = crate::primitives::prop_progress(&id, "selected", selected, window, cx);
    let (hover_t, on_hover) = crate::primitives::hover_progress(&id, window, cx);
    div()
        .id(id)
        .h(px(ROW_HEIGHT))
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(theme::RADIUS))
        .cursor_pointer()
        .bg(color(theme::surface_hover()).opacity(selected_t.max(hover_t)))
        .on_hover(on_hover)
        .child(Icon::new(icon).size(px(13.0)).text_color(color(tint)))
        .child(
            div()
                .id(SharedString::from(format!("file-name-{}", path.display())))
                .min_w_0()
                .text_ellipsis()
                .text_size(px(theme::UI_SIZE))
                .text_color(color(theme::text()))
                .child(entry.name.clone())
                .test_support(),
        )
        .on_click(move |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open_file_prompt_entry(path.clone(), is_dir, window, cx);
            });
        })
        .into_any_element()
}

/// The file's name, the way a message about the file names it.
pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// What went wrong when a file was read as text.
pub(super) enum ReadFailure {
    /// The file could not be read.
    Io(std::io::Error),
    /// The file holds bytes that are not text.
    Binary,
}

/// Read the file's text.
///
/// A file that holds bytes an editor cannot show is not read: it is binary, and the
/// caller says so instead of opening an editor over bytes it cannot show.
pub(super) fn read_text(path: &Path) -> Result<String, ReadFailure> {
    let bytes = std::fs::read(path).map_err(ReadFailure::Io)?;
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => Ok(text),
        _ => Err(ReadFailure::Binary),
    }
}

/// The directory the tree is over: the focused space's, or the project's when the first
/// is gone.
///
/// This asks the disk, so it belongs off the UI thread.
pub(super) fn resolve_root(candidate: PathBuf, fallback: PathBuf) -> PathBuf {
    if candidate.is_dir() {
        candidate
    } else {
        fallback
    }
}

/// The entries the list shows for `query`, read from the directory it names.
///
/// The query's last segment filters the directory's entries; the rest of it names the
/// directory to read. An empty query lists the directory whole.
fn matching_entries(root: &Path, query: &str) -> Vec<FileEntry> {
    let (directory, filter) = split_query(query);
    let mut entries: Vec<(u8, FileEntry)> = read_directory(&root.join(directory), false)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|entry| Some((rank(&entry.name, filter)?, entry)))
        .collect();
    // The best match first; the directories stay ahead of the files within a rank.
    entries.sort_by_key(|(rank, _)| *rank);
    entries.into_iter().map(|(_, entry)| entry).collect()
}

/// The remote directory a prompt query names, relative to the project root.
fn remote_query_dir(remote_root: &str, directory: &str) -> Option<String> {
    let root = remote_root.trim_end_matches('/');
    if directory.is_empty() {
        return Some(remote_root.to_owned());
    }
    if directory == "/" {
        return Some(remote_root.to_owned());
    }
    if directory.starts_with('/') {
        let trimmed = directory.trim_end_matches('/');
        if trimmed == root || trimmed.starts_with(&format!("{root}/")) {
            Some(trimmed.to_owned())
        } else {
            None
        }
    } else {
        Some(remote_join(remote_root, directory.trim_end_matches('/')))
    }
}

/// The remote path a value typed in the prompt names, restricted to the project root.
fn remote_value_path(remote_root: &str, value: &str) -> Option<String> {
    let root = remote_root.trim_end_matches('/');
    let value = value.trim_start_matches("./");
    if value.starts_with('/') {
        let trimmed = value.trim_end_matches('/');
        (trimmed == root || trimmed.starts_with(&format!("{root}/"))).then(|| trimmed.to_owned())
    } else if value.is_empty() {
        Some(remote_root.to_owned())
    } else {
        Some(remote_join(remote_root, value.trim_end_matches('/')))
    }
}

/// The directory a query names and the name it looks for inside it.
///
/// A query that starts at the root names its own directory: `/etc` looks for `etc` in `/`.
fn split_query(query: &str) -> (&str, &str) {
    let query = query.trim();
    match query.rfind('/') {
        Some(0) => ("/", &query[1..]),
        Some(index) => (&query[..index], &query[index + 1..]),
        None => ("", query),
    }
}

/// The path a name in the field means: absolute as written, or under the prompt's directory.
fn resolve(root: &Path, value: &str) -> PathBuf {
    let path = expand_tilde(Path::new(value));
    if path.is_absolute() {
        path
    } else {
        root.join(path)
    }
}

/// How well an entry's name matches what the user typed. Lower is better.
fn rank(name: &str, query: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let name = name.to_lowercase();
    let query = query.to_lowercase();
    if name == query {
        return Some(0);
    }
    if name.starts_with(&query) {
        return Some(1);
    }
    // A subsequence: `msr` finds `main.rs`.
    let mut chars = name.chars();
    if query.chars().all(|needle| chars.any(|hay| hay == needle)) {
        return Some(2);
    }
    None
}

/// The path a directory is written into the field as: relative to the prompt's root when
/// it is under it, absolute when it is not.
fn descend_text(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let mut text = relative.to_string_lossy().into_owned();
    if !text.ends_with('/') {
        text.push('/');
    }
    text
}
