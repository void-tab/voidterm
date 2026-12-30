//! `voidterm export`: the project's notes as Markdown.
//!
//! The export is ordinary Markdown: every terminal capture becomes a figure
//! with its transcript beside it, and the text stays searchable. The figures
//! are written next to the export, under `export-assets/`.

use std::{
    collections::HashMap,
    fs,
    io::{self, Write as _},
    path::{Component, Path, PathBuf},
    process::ExitCode,
};

use ui::FenceMeta;
use ui::{capture_header, capture_payload};
use vt::capture::replay;
use vt::figure::{FigureStyle, svg};

/// Process exit codes.
const NOT_FOUND: u8 = 3;
const IO: u8 = 5;

/// The longest a name the export builds a path from may be.
///
/// Long enough for any file name a person or a tool writes, short enough that
/// a name cannot be a path in disguise.
const MAX_NAME_LEN: usize = 128;

/// Bounds that keep a tiny attacker-controlled capture or note from exhausting the export.
const MAX_CAPTURE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_CAPTURE_ROWS: u16 = 256;
const MAX_CAPTURE_COLS: u16 = 512;
const MAX_CAPTURE_CELLS: usize = 100_000;
const MAX_FIGURES: usize = 256;

/// Which code blocks get a figure.
#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Figures {
    /// Only terminal captures get a figure.
    Captures,
    /// Every code block gets a figure, the source ones too.
    All,
}

/// The export's format.
#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ReportFormat {
    /// Markdown with figures beside it.
    Md,
}

/// What `voidterm export` writes.
pub struct Args {
    /// The project to export.
    pub project: PathBuf,
    /// Where the Markdown goes; `-` writes to stdout.
    pub out: PathBuf,
    /// Which code blocks get a figure.
    pub figures: Figures,
    /// The cols the export's figures are drawn at.
    pub cols: u16,
}

/// Export the project as Markdown.
pub fn run(args: Args) -> ExitCode {
    let settings = ui::Settings::load();
    let project = if settings.is_project(&args.project) {
        match settings.open_project(&args.project) {
            Ok(project) => project,
            Err(error) => {
                eprintln!("voidterm export: {}: {error}", args.project.display());
                return ExitCode::from(NOT_FOUND);
            }
        }
    } else {
        // The command names one folder explicitly: accept a repository supplied
        // `voidterm/` data folder for this read-only export after verifying it is a real
        // directory with a project config. Project::open still treats nested data as
        // untrusted (no startup command, no inherited layout approvals).
        let data = args.project.join("voidterm");
        let real_dir = fs::symlink_metadata(&data)
            .map(|meta| meta.file_type().is_dir())
            .unwrap_or(false);
        let config = fs::symlink_metadata(data.join("voidterm.toml"))
            .map(|meta| meta.file_type().is_file())
            .unwrap_or(false);
        if !real_dir || !config {
            eprintln!(
                "voidterm export: {} is not a project",
                args.project.display()
            );
            return ExitCode::from(NOT_FOUND);
        }
        match ui::Project::open(&args.project, &data) {
            Ok(project) => project,
            Err(error) => {
                eprintln!("voidterm export: {}: {error}", args.project.display());
                return ExitCode::from(NOT_FOUND);
            }
        }
    };
    let assets = assets_dir(&args.out);
    if let Err(error) = ensure_assets_dir(&assets) {
        eprintln!("voidterm export: {}: {error}", assets.display());
        return ExitCode::from(IO);
    }
    let snippets = project.snippets_dir();
    let mut report = String::new();
    for space in project.spaces() {
        let body = project.read_space(space);
        let exported = match export_markdown(&body, &snippets, &assets, args.figures, args.cols) {
            Ok(exported) => exported,
            Err(error) => {
                eprintln!("voidterm export: {}: {error}", space.path.display());
                return ExitCode::from(IO);
            }
        };
        report.push_str(&format!("## {}\n\n", space.name));
        // The note's own title is the heading the report already carries.
        let title = format!("# {}\n\n", space.name);
        report.push_str(exported.strip_prefix(&title).unwrap_or(&exported));
        report.push('\n');
    }
    match write_out(&args.out, &report) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("voidterm export: {}: {error}", args.out.display());
            ExitCode::from(IO)
        }
    }
}

/// Create the assets directory, or accept an existing real directory. A symlinked
/// `export-assets` would redirect every figure write outside the output directory.
fn ensure_assets_dir(assets: &Path) -> io::Result<()> {
    match fs::symlink_metadata(assets) {
        Ok(meta) if meta.file_type().is_dir() => Ok(()),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "export-assets is not a real directory",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(assets)?;
            let meta = fs::symlink_metadata(assets)?;
            if meta.file_type().is_dir() {
                Ok(())
            } else {
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "export-assets is not a real directory",
                ))
            }
        }
        Err(error) => Err(error),
    }
}

/// Whether `path` is a regular non-symlink file contained in the real directory `root`.
fn regular_file_inside(root: &Path, path: &Path) -> bool {
    let Ok(root_meta) = fs::symlink_metadata(root) else {
        return false;
    };
    if !root_meta.file_type().is_dir() {
        return false;
    }
    let Ok(root_canon) = fs::canonicalize(root) else {
        return false;
    };
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.file_type().is_file() {
        return false;
    }
    let Ok(canon) = fs::canonicalize(path) else {
        return false;
    };
    canon.starts_with(&root_canon)
}

/// Write a figure atomically, replacing any pre-existing symlink rather than following it.
fn write_figure(path: &Path, content: &str) -> io::Result<()> {
    fsutil::write_atomic(path, content.as_bytes(), &fsutil::AtomicOptions::new())
}

/// The directory the report's figures go to.
fn assets_dir(out: &Path) -> PathBuf {
    let dir = if out == Path::new("-") {
        PathBuf::from(".")
    } else {
        out.parent().unwrap_or(Path::new(".")).to_path_buf()
    };
    dir.join("export-assets")
}

/// Write the report where the caller asked for it.
fn write_out(out: &Path, report: &str) -> io::Result<()> {
    if out == Path::new("-") {
        let mut stdout = io::stdout().lock();
        stdout.write_all(report.as_bytes())?;
        stdout.flush()?;
        return Ok(());
    }
    fsutil::write_atomic(out, report.as_bytes(), &fsutil::AtomicOptions::new())
}

/// The Markdown of a note, with its captures turned into figures.
///
/// The note's own Markdown is what the report carries: only the code blocks
/// change, and only where a figure says more than the text does.
fn export_markdown(
    body: &str,
    snippets: &Path,
    assets: &Path,
    figures: Figures,
    cols: u16,
) -> io::Result<String> {
    let mut out = String::new();
    let mut lines = body.lines();
    let mut source_figures = 0usize;
    let mut capture_figures = 0usize;
    let mut capture_cache: HashMap<String, String> = HashMap::new();
    while let Some(line) = lines.next() {
        let Some(delimiter) = fence_delimiter(line) else {
            out.push_str(line);
            out.push('\n');
            continue;
        };
        // The fence's body runs to the closing fence.
        let mut body_lines: Vec<&str> = Vec::new();
        let mut closed = false;
        for next in lines.by_ref() {
            if next.trim_end() == delimiter {
                closed = true;
                break;
            }
            body_lines.push(next);
        }
        if !closed {
            // An unclosed fence is text, not a block.
            out.push_str(line);
            out.push('\n');
            for body_line in &body_lines {
                out.push_str(body_line);
                out.push('\n');
            }
            continue;
        }
        let text = body_lines.join("\n");
        let meta = FenceMeta::parse(&fence_meta(line, &delimiter));
        match meta.id.as_deref() {
            // A block whose capture is gone stays the text it was: an empty
            // figure would hide what the note said.
            Some(id) => {
                if let Some(cached) = capture_cache.get(id) {
                    out.push_str(cached);
                    continue;
                }
                let rendered = match capture_paths(id, snippets, assets) {
                    Some((file, figure))
                        if capture_figures < MAX_FIGURES
                            && regular_file_inside(snippets, &file)
                            && capture_file_size_ok(&file) =>
                    {
                        let rendered = capture_figure(&file, &figure, cols)?;
                        capture_figures += 1;
                        Some(rendered)
                    }
                    _ => None,
                };
                match rendered {
                    Some(rendered) => {
                        capture_cache.insert(id.to_owned(), rendered.clone());
                        out.push_str(&rendered);
                    }
                    None => out.push_str(&plain_block(line, &text, &delimiter)),
                }
            }
            None if figures == Figures::All && source_figures < MAX_FIGURES => {
                source_figures += 1;
                out.push_str(&source_figure(&text, assets, cols, source_figures)?);
            }
            None => out.push_str(&plain_block(line, &text, &delimiter)),
        }
    }
    Ok(out)
}

/// Whether a capture snippet is small enough for the export to read.
fn capture_file_size_ok(path: &Path) -> bool {
    fs::metadata(path)
        .map(|meta| meta.is_file() && meta.len() <= MAX_CAPTURE_BYTES)
        .unwrap_or(false)
}

/// The delimiter of a fence-opening line, when the line opens one.
fn fence_delimiter(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let delimiter: String = trimmed
        .chars()
        .take_while(|c| *c == '`' || *c == '~')
        .collect();
    if delimiter.len() < 3 {
        return None;
    }
    Some(delimiter)
}

/// The meta part of a fence's info string: what follows the language.
///
/// The fence's info string is `<lang> <meta>`, and only the meta part names
/// the snippet a block paints from.
fn fence_meta(line: &str, delimiter: &str) -> String {
    let info = line
        .trim_start()
        .strip_prefix(delimiter)
        .unwrap_or("")
        .trim();
    match info.split_once(char::is_whitespace) {
        Some((_lang, meta)) => meta.trim().to_owned(),
        None => String::new(),
    }
}

/// The figure of a terminal capture, with its transcript beside it.
///
/// The capture to read and the figure to write are already paths: the name
/// they were built from was checked before it became one.
fn capture_figure(file: &Path, figure: &Path, cols: u16) -> io::Result<String> {
    let bytes = fs::read(file).unwrap_or_default();
    let header = capture_header(&bytes);
    let payload = capture_payload(&bytes);
    let (rows, command, exit_code) = match &header {
        Some(header) => (
            header.rows.unwrap_or(24).max(1),
            header.command.clone().unwrap_or_default(),
            header.exit_code,
        ),
        None => (24, String::new(), None),
    };
    let cols = cols.clamp(1, MAX_CAPTURE_COLS);
    let max_rows = (MAX_CAPTURE_CELLS / usize::from(cols)).max(1);
    let rows = usize::from(rows)
        .min(usize::from(MAX_CAPTURE_ROWS))
        .min(max_rows) as u16;
    let replayed = replay(payload, cols, rows)
        .map_err(|error| io::Error::other(format!("{}: {error}", file.display())))?;
    write_figure(figure, &svg(&replayed.grid, &FigureStyle::default()))?;
    let alt = alt_text(&command, exit_code, &replayed.text);
    // The link names the figure by its own file name, so the two cannot
    // drift apart.
    let name = figure.file_name().unwrap_or_default().to_string_lossy();
    Ok(format!(
        "![{}](export-assets/{name})\n\n{}\n",
        escape_markdown_alt(&alt),
        details(&alt, &replayed.text)
    ))
}

/// The paths a capture's figure needs: the capture to read, the figure to
/// write.
///
/// The name came out of a note's Markdown, and a note is data: it may name a
/// capture, but it may not steer the export at a file elsewhere on the disk.
/// Only a plain file name is accepted, so both paths stay inside the
/// directories the export owns. A name that is not safe names no capture at
/// all, and the block stays plain text.
fn capture_paths(id: &str, snippets: &Path, assets: &Path) -> Option<(PathBuf, PathBuf)> {
    if !safe_name(id) {
        return None;
    }
    Some((snippets.join(id), assets.join(format!("{id}.svg"))))
}

/// Whether a name is safe to use as one path component.
///
/// A note may name a capture, but the name it writes is not a path: only a
/// single ordinary component is allowed, so joining it cannot leave the
/// directory the export owns. The rules mirror the ones the network crate
/// keeps for its tool names.
fn safe_name(name: &str) -> bool {
    if name.is_empty()
        || name.len() > MAX_NAME_LEN
        || name.starts_with('.')
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

/// A code block as the note wrote it: the fence, the text, the fence.
///
/// A block that stays text keeps its own words: an empty figure would hide
/// what the note said.
fn plain_block(line: &str, text: &str, delimiter: &str) -> String {
    let mut out = String::new();
    out.push_str(line);
    out.push('\n');
    if !text.is_empty() {
        out.push_str(text);
        out.push('\n');
    }
    out.push_str(delimiter);
    out.push('\n');
    out
}

/// The figure of an ordinary source block.
///
/// The figure is named after a counter, not after anything the note wrote,
/// so the name is a plain file name by construction.
fn source_figure(text: &str, assets: &Path, cols: u16, index: usize) -> io::Result<String> {
    let cols = cols.clamp(1, MAX_CAPTURE_COLS);
    let replayed = replay(text.as_bytes(), cols, 24)
        .map_err(|error| io::Error::other(format!("source block: {error}")))?;
    let name = format!("source-{index}");
    let figure = assets.join(format!("{name}.svg"));
    write_figure(&figure, &svg(&replayed.grid, &FigureStyle::default()))?;
    // The source block's own text is the transcript: it is what the user
    // wrote, and a terminal replay of it would mangle the indentation.
    let alt = format!("source block — {}", lines_of(text));
    Ok(format!(
        "![{alt}](export-assets/{name}.svg)\n\n{}\n",
        details(&alt, text)
    ))
}

/// The alt text of a figure: what the capture was, in one line.
///
/// The words are in the file, so a search for the command finds the figure.
fn alt_text(command: &str, exit_code: Option<i32>, text: &str) -> String {
    let command = command.trim();
    let exit = match exit_code {
        Some(code) => format!(" — exit {code}"),
        None => String::new(),
    };
    if command.is_empty() {
        return format!("terminal capture{exit} — {}", lines_of(text));
    }
    format!("{command}{exit} — {}", lines_of(text))
}

/// How many lines a text holds, counted the way a reader says it.
fn lines_of(text: &str) -> String {
    let lines = text.lines().count();
    if lines == 1 {
        "1 line".to_owned()
    } else {
        format!("{lines} lines")
    }
}

/// Escape text for HTML element content and attributes.
fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Escape a figure's alt text for a Markdown image destination's bracketed label.
fn escape_markdown_alt(text: &str) -> String {
    let escaped = escape_html(text);
    let mut out = String::with_capacity(escaped.len());
    for ch in escaped.chars() {
        match ch {
            '\\' | '[' | ']' => {
                out.push('\\');
                out.push(ch);
            }
            '\n' | '\r' => out.push(' '),
            _ if ch.is_control() => out.push(' '),
            _ => out.push(ch),
        }
    }
    out
}

/// The transcript of a capture, collapsed so it does not drown the report.
///
/// The transcript is HTML-escaped inside a `<pre>` block and the summary is escaped too,
/// so terminal bytes or a capture header cannot inject live Markdown/HTML into the report.
fn details(alt: &str, text: &str) -> String {
    let mut out = String::from("<details>\n<summary>");
    out.push_str(&escape_html(alt));
    out.push_str("</summary>\n\n<pre>");
    out.push_str(&escape_html(text));
    out.push_str("</pre>\n\n</details>");
    out
}
