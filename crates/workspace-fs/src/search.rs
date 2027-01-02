//! Workspace-wide text search: ripgrep when available and an ignore-aware walk otherwise.

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

/// The most results a search returns.
pub const SEARCH_LIMIT: usize = 200;

/// One match in the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub text: String,
}

/// The matches a search found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchOutcome {
    pub hits: Vec<SearchHit>,
    /// The search stopped at its limit; more may exist.
    pub truncated: bool,
}

/// Find `query` under `root`: ripgrep when it is installed, an ignore-aware walk otherwise.
///
/// `limit` caps the matches returned; reaching it marks the outcome truncated.
pub fn search_root(root: &Path, query: &str, limit: usize) -> Result<SearchOutcome, String> {
    search_root_cancellable(root, query, limit, None)
}

/// [`search_root`] with a cancellation flag the caller can raise from another thread.
///
/// Cancellation stops a running ripgrep process (and the fallback walk) between reads and
/// returns an error whose message is `search cancelled`.
pub fn search_root_cancellable(
    root: &Path,
    query: &str,
    limit: usize,
    cancel: Option<&AtomicBool>,
) -> Result<SearchOutcome, String> {
    let limit = limit.max(1);
    let output = Command::new("rg")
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
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    match output {
        Ok(mut child) => {
            let stdout = child.stdout.take();
            let stderr = child.stderr.take();
            let read_stdout = std::thread::spawn(move || {
                let mut bytes = Vec::new();
                if let Some(mut pipe) = stdout {
                    let _ = std::io::Read::read_to_end(&mut pipe, &mut bytes);
                }
                bytes
            });
            let read_stderr = std::thread::spawn(move || {
                let mut bytes = Vec::new();
                if let Some(mut pipe) = stderr {
                    let _ = std::io::Read::read_to_end(&mut pipe, &mut bytes);
                }
                bytes
            });
            let status = loop {
                if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = read_stdout.join();
                    let _ = read_stderr.join();
                    return Err("search cancelled".to_owned());
                }
                match child.try_wait() {
                    Ok(Some(_)) => break child.wait().ok(),
                    Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                    Err(error) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = read_stdout.join();
                        let _ = read_stderr.join();
                        return Err(format!("Search failed: {error}"));
                    }
                }
            };
            let stdout = read_stdout.join().unwrap_or_default();
            let stderr = read_stderr.join().unwrap_or_default();
            let code = status.and_then(|status| status.code());
            if code != Some(0) && code != Some(1) {
                return Err(format!(
                    "Search failed: {}",
                    String::from_utf8_lossy(&stderr).trim()
                ));
            }
            let mut hits = Vec::new();
            for line in String::from_utf8_lossy(&stdout).lines() {
                if hits.len() >= limit {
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
            let truncated = hits.len() >= limit;
            Ok(SearchOutcome { hits, truncated })
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fallback_search_cancellable(root, query, limit, cancel)
        }
        Err(error) => Err(format!("Search failed: {error}")),
    }
}

/// The fallback for machines without ripgrep: walk the tree and match lines plainly.
pub fn fallback_search(root: &Path, query: &str) -> Vec<SearchHit> {
    fallback_search_cancellable(root, query, SEARCH_LIMIT, None)
        .map(|outcome| outcome.hits)
        .unwrap_or_default()
}

/// The fallback walk with a limit and cancellation.
pub fn fallback_search_cancellable(
    root: &Path,
    query: &str,
    limit: usize,
    cancel: Option<&AtomicBool>,
) -> Result<SearchOutcome, String> {
    let limit = limit.max(1);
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
        if hits.len() >= limit {
            break;
        }
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("search cancelled".to_owned());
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
            if hits.len() >= limit {
                break;
            }
        }
    }
    let truncated = hits.len() >= limit;
    Ok(SearchOutcome { hits, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_search_finds_lines_and_skips_ignored_directories() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        std::fs::create_dir_all(root.join("src")).expect("src");
        std::fs::create_dir_all(root.join("target")).expect("target");
        std::fs::write(root.join(".gitignore"), "target/\n").expect("gitignore");
        std::fs::write(root.join("src/lib.rs"), "fn needle() {}\nlet other = 1;\n").expect("lib");
        std::fs::write(root.join("target/out.txt"), "needle in target\n").expect("target file");

        let outcome = search_root(&root, "needle", SEARCH_LIMIT).expect("search");
        assert!(
            outcome
                .hits
                .iter()
                .any(|hit| hit.path == root.join("src/lib.rs") && hit.line == 1),
            "the source match is missing: {:?}",
            outcome.hits,
        );
        assert!(
            !outcome
                .hits
                .iter()
                .any(|hit| hit.path.starts_with(root.join("target"))),
            "the ignored target directory matched: {:?}",
            outcome.hits,
        );

        // The fallback used when ripgrep is absent walks the same ignore-aware tree.
        let fallback = fallback_search(&root, "NEEDLE");
        assert_eq!(fallback.len(), 1);
        assert_eq!(fallback[0].path, root.join("src/lib.rs"));
        assert_eq!(fallback[0].line, 1);
        assert_eq!(fallback[0].column, 4);
    }

    #[test]
    fn a_raised_cancel_flag_stops_the_fallback_walk() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.txt"), "needle\n").expect("file");
        let cancel = AtomicBool::new(true);
        let result = fallback_search_cancellable(dir.path(), "needle", 10, Some(&cancel));
        assert!(result.is_err());
    }
}
