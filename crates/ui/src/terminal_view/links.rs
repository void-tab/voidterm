//! Links in the grid: the OSC 8 hyperlinks a program writes, and the URLs it prints as
//! plain text.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use vt::{SelectionPoint, Terminal};

/// A URL in ordinary output. The scheme list is the one a link that opens outside the
/// terminal is expected to carry; anything else is text, never something to launch.
static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:https?|file|ssh|ftp)://[^\s<>"'`\x00-\x1f]+"#).expect("a literal pattern")
});

/// A path in ordinary output, with the line and column a compiler prints after it.
///
/// The path needs a separator or an extension: a bare word in prose is not a link. The
/// prefixes a shell understands (`~`, `./`, `../`) count as a separator, so `~/notes.md`
/// and `./Makefile` are links too.
static PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:",
        r"(?:~|\.{1,2})/?(?:[A-Za-z0-9_.-]+/)*[A-Za-z0-9_.-]+",
        r"|/(?:[A-Za-z0-9_.-]+/)*[A-Za-z0-9_.-]+",
        r"|(?:[A-Za-z0-9_.-]+/)+[A-Za-z0-9_.-]+",
        r"|[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_]+)+",
        r")(?::\d+(?::\d+)?)?",
    ))
    .expect("a literal pattern")
});

/// A file a path in the grid names, and where in it the output pointed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PathTarget {
    /// The file on disk.
    pub(super) path: PathBuf,
    /// The line the output named, one-based.
    pub(super) line: Option<u32>,
    /// The column the output named, one-based.
    pub(super) column: Option<u32>,
}

/// A link under a cell: what it names, and the columns it wears, `end` exclusive.
pub(super) struct Hit<T> {
    /// What the link opens.
    pub(super) target: T,
    /// Its first column.
    pub(super) start: u16,
    /// One past its last column.
    pub(super) end: u16,
}

/// The columns a link is underlined across, in screen space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span {
    /// The screen row the link is on.
    pub(super) screen_row: u32,
    /// Its first column.
    pub(super) start: u16,
    /// One past its last column.
    pub(super) end: u16,
}

/// The URL the cell at `point` carries, when it carries one.
pub(super) fn link_hit_at(terminal: &Terminal, point: SelectionPoint) -> Option<Hit<String>> {
    match terminal.hyperlink_at(point) {
        Ok(Some(uri)) => {
            let (start, end) = hyperlink_span(terminal, point, &uri);
            return Some(Hit {
                target: uri,
                start,
                end,
            });
        }
        Ok(None) => {}
        Err(error) => tracing::debug!(%error, "terminal: hyperlink lookup"),
    }
    let row = terminal.select_line(point).ok().flatten()?;
    let text = terminal.selection_text(row).ok()?;
    let (url, start, end) = url_hit_at(&text, usize::from(point.x))?;
    Some(Hit {
        target: url,
        start: u16::try_from(start).ok()?,
        end: u16::try_from(end).ok()?,
    })
}

/// The columns the OSC 8 hyperlink `uri` covers on the cell's row.
fn hyperlink_span(terminal: &Terminal, point: SelectionPoint, uri: &str) -> (u16, u16) {
    let columns = terminal.size().cols;
    let same = |x: u16| {
        terminal
            .hyperlink_at(SelectionPoint::new(x, point.y, point.space))
            .ok()
            .flatten()
            .is_some_and(|neighbour| neighbour == uri)
    };
    let mut start = point.x;
    while start > 0 && same(start - 1) {
        start -= 1;
    }
    let mut end = point.x.saturating_add(1).min(columns);
    while end < columns && same(end) {
        end += 1;
    }
    (start, end)
}

/// The file the cell at `point` names, when it names one that exists.
///
/// A relative path is resolved against `cwd`, the directory the command that printed it
/// ran in.
pub(super) fn path_hit_at(
    terminal: &Terminal,
    point: SelectionPoint,
    cwd: Option<&Path>,
) -> Option<Hit<PathTarget>> {
    let row = terminal.select_line(point).ok().flatten()?;
    let text = terminal.selection_text(row).ok()?;
    let (target, start, end) = path_hit_at_text(&text, usize::from(point.x), cwd)?;
    Some(Hit {
        target,
        start: u16::try_from(start).ok()?,
        end: u16::try_from(end).ok()?,
    })
}

/// The remote path the cell at `point` names, with no local existence check.
pub(super) fn remote_path_hit_at(
    terminal: &Terminal,
    point: SelectionPoint,
    cwd: Option<&str>,
) -> Option<Hit<PathTarget>> {
    let row = terminal.select_line(point).ok().flatten()?;
    let text = terminal.selection_text(row).ok()?;
    let (target, start, end) = remote_path_hit_at_text(&text, usize::from(point.x), cwd)?;
    Some(Hit {
        target,
        start: u16::try_from(start).ok()?,
        end: u16::try_from(end).ok()?,
    })
}

/// The path in `text` covering `column`, counting one character as one cell.
fn path_hit_at_text(
    text: &str,
    column: usize,
    cwd: Option<&Path>,
) -> Option<(PathTarget, usize, usize)> {
    find_path_at(text, column, |token| resolve(token, cwd))
}

/// The remote path in `text` covering `column`.
fn remote_path_hit_at_text(
    text: &str,
    column: usize,
    cwd: Option<&str>,
) -> Option<(PathTarget, usize, usize)> {
    find_path_at(text, column, |token| resolve_remote(token, cwd))
}

/// Scan one row for a path token at `column`, using `resolve` to turn it into a path.
fn find_path_at(
    text: &str,
    column: usize,
    resolve: impl Fn(&str) -> Option<PathBuf>,
) -> Option<(PathTarget, usize, usize)> {
    // A URL is the desktop's to open: the path it contains is not a file on this
    // machine, and the terminal's URL link wins at the same cell.
    let urls: Vec<(usize, usize)> = URL
        .find_iter(text)
        .map(|hit| (hit.start(), hit.end()))
        .collect();
    for hit in PATH.find_iter(text) {
        if urls
            .iter()
            .any(|&(start, end)| hit.start() < end && start < hit.end())
        {
            continue;
        }
        let raw = trim(hit.as_str());
        if raw.is_empty() || raw.contains("://") {
            continue;
        }
        let (token, line, line_column) = split_location(raw);
        let token = trim(token);
        if token.is_empty() {
            continue;
        }
        let start = text[..hit.start()].chars().count();
        let end = start + raw.chars().count();
        if column < start || column >= end {
            continue;
        }
        let Some(path) = resolve(token) else {
            continue;
        };
        return Some((
            PathTarget {
                path,
                line,
                column: line_column,
            },
            start,
            end,
        ));
    }
    None
}

/// Split a compiler's `path:line:column` into the path and the place it named.
///
/// A tail that is not a number is part of the path.
fn split_location(raw: &str) -> (&str, Option<u32>, Option<u32>) {
    fn number(text: &str) -> Option<u32> {
        (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse().ok())
            .flatten()
    }
    let Some((path, tail)) = raw.rsplit_once(':') else {
        return (raw, None, None);
    };
    let Some(last) = number(tail) else {
        return (raw, None, None);
    };
    match path.rsplit_once(':') {
        Some((path, line)) => match number(line) {
            Some(line) => (path, Some(line), Some(last)),
            None => (path, Some(last), None),
        },
        None => (path, Some(last), None),
    }
}

/// The remote path `token` names: absolute or `~` as written, relative under the remote cwd.
fn resolve_remote(token: &str, cwd: Option<&str>) -> Option<PathBuf> {
    if token == "~" || token.starts_with("~/") || token.starts_with('/') {
        return Some(PathBuf::from(token));
    }
    Some(Path::new(cwd?).join(token))
}

/// The file `token` names, when it is one on disk: absolute as written, `~` at home,
/// and anything else under `cwd`.
fn resolve(token: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let path = if token == "~" {
        home()?
    } else if let Some(rest) = token.strip_prefix("~/") {
        home()?.join(rest)
    } else {
        Path::new(token).to_path_buf()
    };
    let path = if path.is_absolute() {
        path
    } else {
        cwd?.join(path)
    };
    path.is_file().then_some(path)
}

/// The URL in `text` covering `column`, counting one character as one cell, with its
/// columns.
///
/// A row with a wide character before the URL puts the URL a cell off; the URL is still
/// found, only the cell that opens it may be its neighbour.
fn url_hit_at(text: &str, column: usize) -> Option<(String, usize, usize)> {
    URL.find_iter(text)
        .map(|hit| {
            let start = text[..hit.start()].chars().count();
            (start, hit.as_str())
        })
        .find(|(start, url)| {
            let end = start + url.chars().count();
            column >= *start && column < end
        })
        .map(|(start, url)| {
            let url = trim(url);
            (url.to_owned(), start, start + url.chars().count())
        })
}

/// The URL in `text` covering `column`, for the link's tests.
#[cfg(test)]
fn url_at(text: &str, column: usize) -> Option<String> {
    url_hit_at(text, column).map(|(url, _, _)| url)
}

/// The path in `text` covering `column`, for the link's tests.
#[cfg(test)]
fn path_at_text(text: &str, column: usize, cwd: Option<&Path>) -> Option<PathTarget> {
    path_hit_at_text(text, column, cwd).map(|(target, _, _)| target)
}

/// The remote path in `text` covering `column`, for the link's tests.
#[cfg(test)]
fn remote_path_at_text(text: &str, column: usize, cwd: Option<&str>) -> Option<PathTarget> {
    remote_path_hit_at_text(text, column, cwd).map(|(target, _, _)| target)
}

/// Drop the punctuation that ends a sentence rather than a URL.
///
/// A closing bracket goes only when it has no opener inside the URL, so a Wikipedia link
/// keeps its parentheses.
fn trim(url: &str) -> &str {
    let mut end = url.len();
    while let Some(character) = url[..end].chars().next_back() {
        let drop = match character {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' => true,
            ')' | ']' | '}' => {
                let (open, close) = match character {
                    ')' => ('(', ')'),
                    ']' => ('[', ']'),
                    _ => ('{', '}'),
                };
                url[..end].matches(open).count() < url[..end].matches(close).count()
            }
            _ => false,
        };
        if !drop {
            break;
        }
        end -= character.len_utf8();
    }
    &url[..end]
}

/// Hand `uri` to the desktop.
pub(super) fn open(uri: &str) {
    crate::open::open_uri(uri);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_url_under_the_pointer_is_found() {
        let text = "see https://example.com/a/b?c=d for more";
        let start = text.find("https").expect("the url");
        assert_eq!(
            url_at(text, start + 3).as_deref(),
            Some("https://example.com/a/b?c=d")
        );
        assert_eq!(
            url_at(text, start - 1),
            None,
            "the word before it is not a link"
        );
        assert_eq!(
            url_at(text, start + 30),
            None,
            "the text after it is not a link"
        );
    }

    #[test]
    fn sentence_punctuation_is_not_part_of_the_url() {
        assert_eq!(
            url_at("go to https://example.com/x.", 8).as_deref(),
            Some("https://example.com/x")
        );
        assert_eq!(
            url_at("(https://example.com/x)", 2).as_deref(),
            Some("https://example.com/x")
        );
    }

    #[test]
    fn a_closing_bracket_that_belongs_to_the_url_stays() {
        let text = "https://en.wikipedia.org/wiki/Foo_(bar)";
        assert_eq!(url_at(text, 0).as_deref(), Some(text));
    }

    #[test]
    fn only_the_schemes_that_open_something_are_links() {
        assert_eq!(url_at("javascript:alert(1)", 3), None);
        assert_eq!(url_at("not a url", 2), None);
        assert_eq!(
            url_at("ssh://host/tmp", 5).as_deref(),
            Some("ssh://host/tmp")
        );
    }

    #[test]
    fn a_relative_path_resolves_from_the_working_directory() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        std::fs::create_dir_all(dir.path().join("src")).expect("src");
        let file = dir.path().join("src/main.rs");
        std::fs::write(&file, "fn main() {}").expect("the file");
        let text = "error[E0425]: src/main.rs:12:5: cannot find value";
        let start = text.find("src").expect("the path");
        let target = path_at_text(text, start + 4, Some(dir.path())).expect("a path");
        assert_eq!(target.path, file);
        assert_eq!((target.line, target.column), (Some(12), Some(5)));
    }

    #[test]
    fn a_path_without_a_column_carries_its_line() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let file = dir.path().join("notes.md");
        std::fs::write(&file, "# notes").expect("the file");
        let text = "see notes.md:7 for the outline";
        let start = text.find("notes").expect("the path");
        let target = path_at_text(text, start, Some(dir.path())).expect("a path");
        assert_eq!(target.path, file);
        assert_eq!((target.line, target.column), (Some(7), None));
    }

    #[test]
    fn sentence_punctuation_is_not_part_of_the_path() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let file = dir.path().join("main.rs");
        std::fs::write(&file, "fn main() {}").expect("the file");
        let text = "Open main.rs.";
        let target = path_at_text(text, 6, Some(dir.path())).expect("a path");
        assert_eq!(target.path, file);
        assert_eq!(target.line, None);
    }

    #[test]
    fn an_absolute_path_resolves_as_written() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let file = dir.path().join("main.rs");
        std::fs::write(&file, "fn main() {}").expect("the file");
        let text = format!("wrote {}", file.display());
        let start = text.find('/').expect("the path");
        let target = path_at_text(&text, start, None).expect("a path");
        assert_eq!(target.path, file);
    }

    #[test]
    fn a_path_that_is_not_on_disk_is_not_a_link() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let text = "src/missing.rs and missing.rs";
        for start in [0, text.find(" and").expect("the second path") + 5] {
            assert_eq!(
                path_at_text(text, start, Some(dir.path())),
                None,
                "a path that does not exist is text"
            );
        }
    }

    #[test]
    fn a_bare_word_or_a_url_is_not_a_path() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let text = "the main module; https://example.com/a/b.rs";
        assert_eq!(path_at_text(text, 4, Some(dir.path())), None);
        let start = text.find("example").expect("the url");
        assert_eq!(path_at_text(text, start, Some(dir.path())), None);
    }

    #[test]
    fn a_path_hit_wears_the_columns_it_covers() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        std::fs::create_dir_all(dir.path().join("src")).expect("src");
        let file = dir.path().join("src/main.rs");
        std::fs::write(&file, "fn main() {}").expect("the file");
        let text = "error: src/main.rs:12:5: expected";
        let token = text.find("src").expect("the path");
        let (target, start, end) =
            path_hit_at_text(text, token + 4, Some(dir.path())).expect("a path");
        assert_eq!(target.path, file);
        assert_eq!(start, token);
        assert_eq!(end, token + "src/main.rs:12:5".len());
    }

    #[test]
    fn a_url_hit_wears_the_columns_it_covers() {
        let text = "see https://example.com/x. now";
        let token = text.find("https").expect("the url");
        let (url, start, end) = url_hit_at(text, token + 2).expect("a url");
        assert_eq!(url, "https://example.com/x");
        assert_eq!((start, end), (token, token + url.len()));
    }

    #[test]
    fn remote_paths_resolve_without_a_local_file_and_keep_the_line() {
        let text = "error in src/main.rs:12:5";
        let column = text.find("src").expect("the path");
        let target =
            remote_path_at_text(text, column, Some("/home/alice/app")).expect("a remote path");
        assert_eq!(target.path, PathBuf::from("/home/alice/app/src/main.rs"));
        assert_eq!(target.line, Some(12));
        assert_eq!(target.column, Some(5));
        let absolute = "see /etc/passwd";
        let column = absolute.find('/').expect("the path");
        let target = remote_path_at_text(absolute, column, None).expect("an absolute remote path");
        assert_eq!(target.path, PathBuf::from("/etc/passwd"));
    }

    #[test]
    fn the_pointer_must_be_on_the_path() {
        let dir = tempfile::tempdir().expect("a temporary directory");
        let file = dir.path().join("main.rs");
        std::fs::write(&file, "fn main() {}").expect("the file");
        let text = "Build main.rs now";
        assert_eq!(path_at_text(text, 0, Some(dir.path())), None);
        assert_eq!(path_at_text(text, text.len() - 1, Some(dir.path())), None);
    }
}
