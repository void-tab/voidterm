//! Workspace-wide text search: a prompt over the files root, ripgrep when available and
//! an ignore-aware walk otherwise.

use super::*;

use gpui_kit::component::Icon;
use gpui_kit::component::input::{MoveDown, MoveUp};

use crate::primitives;
use crate::settings::display_path;
use crate::theme::{self, color};

/// The prompt's width.
const SEARCH_WIDTH: f32 = 660.0;
/// How far below the window's top edge the prompt sits.
const SEARCH_TOP: f32 = 96.0;
/// How many results are shown before the list scrolls.
const SEARCH_ROWS: usize = 10;
/// The height of one result row.
const SEARCH_ROW_HEIGHT: f32 = 30.0;
/// The most results a search returns.
const SEARCH_LIMIT: usize = 200;
/// How long the query must rest before spawning a search process, so typing a word
/// starts one search instead of one per keystroke.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(120);

/// One match in the workspace.
#[derive(Clone, Debug)]
pub(super) struct SearchHit {
    pub(super) path: PathBuf,
    pub(super) line: u32,
    pub(super) column: u32,
    pub(super) text: String,
}

/// The workspace search prompt.
pub(super) struct SearchPrompt {
    pub(super) input: Entity<InputState>,
    pub(super) root: PathBuf,
    pub(super) hits: Vec<SearchHit>,
    pub(super) selected: Option<usize>,
    pub(super) error: Option<SharedString>,
    pub(super) searching: bool,
    /// The search stopped at [`SEARCH_LIMIT`] matches; more may exist.
    pub(super) truncated: bool,
    _events: Subscription,
}

impl Workspace {
    /// Open the workspace text search.
    pub(super) fn open_search_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.search_prompt.is_some() {
            return;
        }
        self.dismiss_overlays();
        let root = self.files_root(cx);
        // A search still in flight belongs to the previous opening.
        self.documents.search_request += 1;
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(SharedString::from("Search the workspace"))
        });
        let events = cx.subscribe_in(
            &input,
            window,
            |workspace, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => workspace.refresh_search(cx),
                InputEvent::PressEnter { .. } => workspace.submit_search_prompt(window, cx),
                _ => {}
            },
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.overlays.search_prompt = Some(SearchPrompt {
            input,
            root,
            hits: Vec::new(),
            selected: None,
            error: None,
            searching: false,
            truncated: false,
            _events: events,
        });
        cx.notify();
    }

    /// Ask the workspace for the current query's matches.
    fn refresh_search(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.overlays.search_prompt.as_ref() else {
            return;
        };
        let query = prompt.input.read(cx).value().trim().to_owned();
        let root = prompt.root.clone();
        self.documents.search_request += 1;
        let request = self.documents.search_request;
        if query.is_empty() {
            if let Some(prompt) = self.overlays.search_prompt.as_mut() {
                prompt.hits.clear();
                prompt.selected = None;
                prompt.error = None;
                prompt.searching = false;
                prompt.truncated = false;
            }
            cx.notify();
            return;
        }
        if let Some(prompt) = self.overlays.search_prompt.as_mut() {
            prompt.searching = true;
            prompt.error = None;
            prompt.truncated = false;
        }
        cx.spawn(async move |workspace, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            let stale = workspace
                .update(cx, |workspace, _| {
                    workspace.documents.search_request != request
                        || workspace.overlays.search_prompt.is_none()
                })
                .unwrap_or(true);
            if stale {
                return;
            }
            let outcome = cx
                .background_executor()
                .spawn(async move { search_workspace(&root, &query) })
                .await;
            workspace
                .update(cx, |workspace, cx| {
                    if workspace.documents.search_request != request {
                        return;
                    }
                    let Some(prompt) = workspace.overlays.search_prompt.as_mut() else {
                        return;
                    };
                    prompt.searching = false;
                    match outcome {
                        Ok(hits) => {
                            prompt.truncated = hits.len() >= SEARCH_LIMIT;
                            prompt.selected = (!hits.is_empty()).then_some(0);
                            prompt.hits = hits;
                            prompt.error = None;
                        }
                        Err(error) => {
                            prompt.hits.clear();
                            prompt.selected = None;
                            prompt.truncated = false;
                            prompt.error = Some(SharedString::from(error));
                        }
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
        cx.notify();
    }

    /// Move the highlighted result.
    fn move_search_selection(&mut self, step: isize) {
        let Some(prompt) = self.overlays.search_prompt.as_mut() else {
            return;
        };
        if prompt.hits.is_empty() {
            prompt.selected = None;
            return;
        }
        let count = prompt.hits.len() as isize;
        let next = match prompt.selected {
            Some(selected) => (selected as isize + step).rem_euclid(count),
            None if step > 0 => 0,
            None => count - 1,
        };
        prompt.selected = Some(next as usize);
    }

    /// Open the highlighted match at its line and column.
    fn submit_search_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.overlays.search_prompt.as_ref() else {
            return;
        };
        let hit = prompt
            .selected
            .and_then(|index| prompt.hits.get(index))
            .cloned();
        let Some(hit) = hit else {
            return;
        };
        self.overlays.search_prompt = None;
        self.open_code_file_at(hit.path, Some(hit.line), Some(hit.column), window, cx);
    }

    /// Draw the workspace search prompt.
    pub(super) fn search_prompt_overlay(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let prompt = self.overlays.search_prompt.as_ref()?;
        let input = prompt.input.clone();
        let root = prompt.root.clone();
        let hits = prompt.hits.clone();
        let selected = prompt.selected;
        let error = prompt.error.clone();
        let searching = prompt.searching;
        let truncated = prompt.truncated;
        let query = prompt.input.read(cx).value().trim().to_owned();
        let workspace = cx.entity();

        let on_cancel = {
            let workspace = workspace.clone();
            move |_: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.search_prompt = None;
                    cx.notify();
                });
            }
        };
        let on_backdrop = on_cancel.clone();

        let on_move_down = {
            let workspace = workspace.clone();
            move |_: &MoveDown, _: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.move_search_selection(1);
                    cx.notify();
                    cx.stop_propagation();
                });
            }
        };
        let on_move_up = {
            let workspace = workspace.clone();
            move |_: &MoveUp, _: &mut Window, cx: &mut App| {
                workspace.update(cx, |workspace, cx| {
                    workspace.move_search_selection(-1);
                    cx.notify();
                    cx.stop_propagation();
                });
            }
        };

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

        let mut rows: Vec<AnyElement> = Vec::with_capacity(hits.len());
        for (index, hit) in hits.iter().enumerate() {
            let relative = hit
                .path
                .strip_prefix(&root)
                .unwrap_or(&hit.path)
                .to_string_lossy()
                .into_owned();
            let row_workspace = workspace.clone();
            let path = hit.path.clone();
            let line = hit.line;
            let column = hit.column;
            let is_selected = selected == Some(index);
            rows.push(
                div()
                    .id(SharedString::from(format!("search-hit-{index}")))
                    .h(px(SEARCH_ROW_HEIGHT))
                    .px_2()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .when(is_selected, |this| this.bg(color(theme::surface_hover())))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        row_workspace.update(cx, |workspace, cx| {
                            workspace.overlays.search_prompt = None;
                            workspace.open_code_file_at(
                                path.clone(),
                                Some(line),
                                Some(column),
                                window,
                                cx,
                            );
                        });
                    })
                    .child(
                        Icon::new(IconName::File)
                            .size(px(12.0))
                            .text_color(color(theme::accent())),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(theme::SMALL_SIZE))
                            .text_color(color(theme::muted()))
                            .child(format!("{relative}:{}", hit.line)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_ellipsis()
                            .text_size(px(theme::SMALL_SIZE))
                            .text_color(color(theme::text()))
                            .child(hit.text.trim().to_owned()),
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .h(px(SEARCH_ROW_HEIGHT))
                    .px_2()
                    .flex()
                    .items_center()
                    .text_size(px(11.0))
                    .text_color(color(theme::dim()))
                    .child(if searching {
                        "Searching…"
                    } else if query.is_empty() {
                        "Type to search files"
                    } else {
                        "No matches"
                    })
                    .into_any_element(),
            );
        }
        let list = div()
            .id("search-prompt-list")
            .max_h(px(SEARCH_ROW_HEIGHT * SEARCH_ROWS as f32))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .children(rows);

        let mut card = div()
            .w(px(SEARCH_WIDTH))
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
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    on_cancel(window, cx);
                }
            })
            .capture_action(on_move_down)
            .capture_action(on_move_up)
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(color(theme::muted()))
                    .child(format!("Search in {}", display_path(&root))),
            )
            .child(field)
            .child(list)
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(color(theme::dim()))
                    .child(if truncated {
                        format!(
                            "Showing the first {SEARCH_LIMIT} matches · narrow the search for more"
                        )
                    } else {
                        "Enter opens the match, Escape closes".to_owned()
                    }),
            );
        if let Some(error) = error {
            card = card.child(
                div()
                    .text_size(px(11.0))
                    .text_color(color(theme::error()))
                    .child(error),
            );
        }
        let card = primitives::enter_rise("search-prompt-card", card, primitives::ENTER_TRAVEL);
        let overlay = div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(SEARCH_TOP))
            .bg(theme::overlay())
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                on_backdrop(window, cx);
            })
            .child(card);
        Some(primitives::enter_backdrop("search-prompt-backdrop", overlay).into_any_element())
    }
}

/// Find `query` under `root`: ripgrep when it is installed, an ignore-aware walk otherwise.
fn search_workspace(root: &Path, query: &str) -> Result<Vec<SearchHit>, String> {
    match std::process::Command::new("rg")
        .args([
            "--vimgrep",
            "--no-heading",
            "--color",
            "never",
            "--smart-case",
            "--no-require-git",
            "--max-count",
            "40",
            "--",
            query,
        ])
        .arg(root)
        .output()
    {
        Ok(output) => {
            let code = output.status.code();
            if code != Some(0) && code != Some(1) {
                return Err(format!(
                    "Search failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
            let mut hits = Vec::new();
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                if hits.len() >= SEARCH_LIMIT {
                    break;
                }
                let mut parts = line.splitn(4, ':');
                let Some(path) = parts.next() else { continue };
                let Some(line_number) = parts.next().and_then(|value| value.parse().ok()) else {
                    continue;
                };
                let Some(column) = parts.next().and_then(|value| value.parse().ok()) else {
                    continue;
                };
                let Some(text) = parts.next() else { continue };
                hits.push(SearchHit {
                    path: PathBuf::from(path),
                    line: line_number,
                    column,
                    text: text.to_owned(),
                });
            }
            Ok(hits)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(fallback_search(root, query))
        }
        Err(error) => Err(format!("Search failed: {error}")),
    }
}

/// The fallback for machines without ripgrep: walk the tree and match lines plainly.
fn fallback_search(root: &Path, query: &str) -> Vec<SearchHit> {
    let needle = query.to_lowercase();
    let mut builder = ignore::WalkBuilder::new(root);
    builder
        .hidden(true)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .require_git(false)
        .parents(true)
        .max_depth(Some(12))
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            !matches!(
                name.as_ref(),
                "target" | "node_modules" | "vendor" | "__pycache__"
            )
        });
    let mut hits = Vec::new();
    for entry in builder.build().flatten() {
        if hits.len() >= SEARCH_LIMIT {
            break;
        }
        let Some(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_file() {
            continue;
        }
        let path = entry.path();
        if std::fs::metadata(path).is_ok_and(|meta| meta.len() > 1_000_000) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        for (index, line) in text.lines().enumerate() {
            let lower = line.to_lowercase();
            let Some(column) = lower.find(&needle) else {
                continue;
            };
            hits.push(SearchHit {
                path: path.to_path_buf(),
                line: index as u32 + 1,
                column: column as u32 + 1,
                text: line.to_owned(),
            });
            if hits.len() >= SEARCH_LIMIT {
                break;
            }
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_search_finds_lines_and_skips_ignored_directories() {
        let dir = crate::test_support::temp_dir("voidterm-window", "search");
        std::fs::create_dir_all(dir.join("src")).expect("src");
        std::fs::create_dir_all(dir.join("target")).expect("target");
        std::fs::write(dir.join(".gitignore"), "target/\n").expect("gitignore");
        std::fs::write(dir.join("src/lib.rs"), "fn needle() {}\nlet other = 1;\n").expect("lib");
        std::fs::write(dir.join("target/out.txt"), "needle in target\n").expect("target file");

        let hits = search_workspace(&dir, "needle").expect("search");
        assert!(
            hits.iter()
                .any(|hit| hit.path == dir.join("src/lib.rs") && hit.line == 1),
            "the source match is missing: {hits:?}",
        );
        assert!(
            !hits
                .iter()
                .any(|hit| hit.path.starts_with(dir.join("target"))),
            "the ignored target directory matched: {hits:?}",
        );

        // The fallback used when ripgrep is absent walks the same ignore-aware tree.
        let fallback = fallback_search(&dir, "NEEDLE");
        assert_eq!(fallback.len(), 1);
        assert_eq!(fallback[0].path, dir.join("src/lib.rs"));
        assert_eq!(fallback[0].line, 1);
        assert_eq!(fallback[0].column, 4);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
