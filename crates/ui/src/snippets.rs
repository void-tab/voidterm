//! ANSI snippets live beside the project database:
//!
//! ```text
//! .voidterm/snippets/<id>
//! ```
//!
//! A Markdown fence names one with its info string (` ```sh id=<id> `). The
//! file is raw terminal output; the editor parses it and paints the code
//! block with its colours. The block's plain text is the snippet's text as
//! it was captured: the editor aligns the two, so the block keeps the
//! snippet's colours while the user edits it.
//!
//! A capture file may start with a header line that says how the capture
//! was made (`# voidterm-capture mode=screen cols=80 rows=24 cmd=nmap`).
//! A file without one is a capture from before headers existed: a text
//! stream, rendered the way it always was.
//!
//! The store owns file access and a small mtime cache, so the renderer never
//! touches the filesystem on a frame that has not changed the file.

use std::{
    collections::HashMap,
    fs, io,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::SystemTime,
};

use fsutil::{AtomicOptions, write_atomic};
use markdown_editor::{AnsiText, parse_ansi};
use ulid::Ulid;
use vt::{Extras, Format, Selection};

/// How a capture was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureMode {
    /// The bytes are a text stream; they are read as they were written.
    Stream,
    /// The bytes drove a screen; the final screen is what the capture shows.
    Screen,
}

/// What a capture file records about the capture it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureHeader {
    pub mode: CaptureMode,
    /// The grid the capture was made at, when it is known.
    pub cols: Option<u16>,
    pub rows: Option<u16>,
    /// The command that produced the capture, when it is known.
    pub command: Option<String>,
    /// The exit code the command reported, when it reported one.
    pub exit_code: Option<i32>,
}

/// The first bytes of a capture file that carries a header.
///
/// A file that does not start with this has no header: it is a capture from
/// before headers existed, and it renders the way it always did.
const HEADER_PREFIX: &[u8] = b"# voidterm-capture ";

/// The header of a capture file, when it has one.
///
/// A capture written before headers existed has none: it is stream mode,
/// with no geometry and no command, and renders as it always did.
pub fn capture_header(bytes: &[u8]) -> Option<CaptureHeader> {
    let line = first_line(bytes);
    let fields = line.strip_prefix(HEADER_PREFIX)?;
    let mut header = CaptureHeader {
        mode: CaptureMode::Stream,
        cols: None,
        rows: None,
        command: None,
        exit_code: None,
    };
    for field in fields.split(|byte| *byte == b' ') {
        let Some(at) = field.iter().position(|byte| *byte == b'=') else {
            continue;
        };
        let (key, value) = (&field[..at], &field[at + 1..]);
        match key {
            b"mode" => {
                header.mode = match value {
                    b"screen" => CaptureMode::Screen,
                    _ => CaptureMode::Stream,
                };
            }
            b"cols" => header.cols = parse_number(value),
            b"rows" => header.rows = parse_number(value),
            b"cmd" => header.command = Some(percent_decode(value)),
            b"exit" => header.exit_code = parse_number(value).map(|code| code as i32),
            _ => {}
        }
    }
    Some(header)
}

/// The capture's bytes, without the header.
pub fn capture_payload(bytes: &[u8]) -> &[u8] {
    if !bytes.starts_with(HEADER_PREFIX) {
        return bytes;
    }
    match bytes.iter().position(|byte| *byte == b'\n') {
        Some(at) => &bytes[at + 1..],
        None => &[],
    }
}

/// The mode a payload was captured in.
///
/// A payload that switched to the alternate screen, or addressed the cursor
/// itself, drove a screen; everything else is a text stream.
pub fn detect_mode(payload: &[u8]) -> CaptureMode {
    let switched_screen = payload.windows(8).any(|window| window == b"\x1b[?1049h")
        || payload.windows(6).any(|window| window == b"\x1b[?47h");
    if switched_screen || addresses_the_cursor(payload) {
        CaptureMode::Screen
    } else {
        CaptureMode::Stream
    }
}

/// Whether the payload moved the cursor to a position of its own.
fn addresses_the_cursor(payload: &[u8]) -> bool {
    let mut index = 0;
    while index + 2 < payload.len() {
        if payload[index] != 0x1b || payload[index + 1] != b'[' {
            index += 1;
            continue;
        }
        let mut cursor = index + 2;
        let mut digits = 0;
        while cursor < payload.len() && payload[cursor].is_ascii_digit() {
            cursor += 1;
            digits += 1;
        }
        if cursor < payload.len() && payload[cursor] == b';' {
            cursor += 1;
            while cursor < payload.len() && payload[cursor].is_ascii_digit() {
                cursor += 1;
                digits += 1;
            }
        }
        if digits > 0 && cursor < payload.len() && matches!(payload[cursor], b'H' | b'f') {
            return true;
        }
        index += 1;
    }
    false
}

/// The first line of `bytes`, without its newline.
fn first_line(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|byte| *byte == b'\n') {
        Some(at) => &bytes[..at],
        None => bytes,
    }
}

/// The number a field carries, when it is one.
fn parse_number(value: &[u8]) -> Option<u16> {
    std::str::from_utf8(value).ok()?.parse().ok()
}

/// The header line a capture file starts with.
fn header_line(header: &CaptureHeader) -> String {
    let mut line = String::from("# voidterm-capture");
    line.push_str(match header.mode {
        CaptureMode::Stream => " mode=stream",
        CaptureMode::Screen => " mode=screen",
    });
    if let Some(cols) = header.cols {
        line.push_str(&format!(" cols={cols}"));
    }
    if let Some(rows) = header.rows {
        line.push_str(&format!(" rows={rows}"));
    }
    if let Some(command) = &header.command {
        line.push_str(" cmd=");
        line.push_str(&percent_encode(command));
    }
    if let Some(exit_code) = header.exit_code {
        line.push_str(&format!(" exit={exit_code}"));
    }
    line.push('\n');
    line
}

/// The characters a percent-encoded value keeps as they are.
fn percent_encode(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

/// The value a percent-encoded field carries.
fn percent_decode(value: &[u8]) -> String {
    let mut out: Vec<u8> = Vec::with_capacity(value.len());
    let mut index = 0;
    while index < value.len() {
        let decoded = if value[index] == b'%' {
            match (
                value
                    .get(index + 1)
                    .and_then(|byte| (*byte as char).to_digit(16)),
                value
                    .get(index + 2)
                    .and_then(|byte| (*byte as char).to_digit(16)),
            ) {
                (Some(high), Some(low)) => Some((high * 16 + low) as u8),
                _ => None,
            }
        } else {
            None
        };
        match decoded {
            Some(byte) => {
                out.push(byte);
                index += 3;
            }
            None => {
                out.push(value[index]);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A selected terminal region captured for insertion into a note: the plain
/// text every editor can show, and the same region as VT (ANSI) bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TerminalSnippet {
    pub plain: String,
    pub ansi: Vec<u8>,
}

/// Refuse snippets that are not a single, plain file name. The fence's info
/// string is user input, and it must not escape `snippets/`.
pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id != "."
        && id != ".."
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// A large capture is not a code-block snippet; reading it every frame would
/// be worse than falling back to the plain block.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone)]
struct Cached {
    modified: Option<SystemTime>,
    len: u64,
    snippet: Arc<AnsiText>,
}

/// The project's `.voidterm/snippets/` directory, with a parse cache.
pub(crate) struct SnippetStore {
    dir: PathBuf,
    cache: Mutex<HashMap<String, Cached>>,
}

impl SnippetStore {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Write `ansi` as a new snippet and return its id.
    ///
    /// The bytes are the capture as they are: no header, so this is the
    /// selection path, and the file renders as it always did.
    pub(crate) fn create(&self, ansi: &[u8]) -> io::Result<String> {
        self.write_new(ansi)
    }

    /// Write `payload` as a capture under `header`, and return its id.
    ///
    /// The header is the first line of the file, so a reader can tell how
    /// the capture was made without replaying it.
    pub fn create_capture(&self, payload: &[u8], header: &CaptureHeader) -> io::Result<String> {
        let id = Ulid::generate().to_string();
        self.write_capture(&id, payload, header)?;
        Ok(id)
    }

    /// Write `payload` as a capture under `id`, replacing what is there.
    ///
    /// A run writes its capture under one id while the command runs, so the
    /// note's block keeps painting from the same snippet as the output grows.
    pub fn write_capture(
        &self,
        id: &str,
        payload: &[u8],
        header: &CaptureHeader,
    ) -> io::Result<()> {
        if !valid_id(id) {
            return Err(io::Error::other(format!("{id} is not a snippet id")));
        }
        let mut bytes = Vec::with_capacity(payload.len() + HEADER_PREFIX.len() + 64);
        bytes.extend_from_slice(header_line(header).as_bytes());
        bytes.extend_from_slice(payload);
        self.write_file(id, &bytes)
    }

    /// Write `bytes` under `id`, replacing what is there.
    ///
    /// The capture header the file carried is kept: it says how the capture
    /// was made, and the block still shows the same text.
    pub(crate) fn write(&self, id: &str, bytes: &[u8]) -> io::Result<()> {
        if !valid_id(id) {
            return Err(io::Error::other(format!("{id} is not a snippet id")));
        }
        let path = self.dir.join(id);
        let header = fs::read(&path)
            .ok()
            .and_then(|old| capture_header(&old))
            .map(|header| header_line(&header));
        let mut out = Vec::with_capacity(bytes.len() + 64);
        if let Some(header) = header {
            out.extend_from_slice(header.as_bytes());
        }
        out.extend_from_slice(bytes);
        self.write_file(id, &out)?;
        // The file changed: the cache must not serve the old snippet.
        if let Ok(mut cache) = self.cache.lock() {
            cache.remove(id);
        }
        Ok(())
    }

    /// Write `bytes` under a fresh id and return that id.
    ///
    /// The temporary file is renamed into place, so a concurrent render never
    /// reads a half-written capture.
    fn write_new(&self, bytes: &[u8]) -> io::Result<String> {
        let id = Ulid::generate().to_string();
        self.write_file(&id, bytes)?;
        Ok(id)
    }

    /// Write `bytes` under `id` through a sibling temporary file, so a reader
    /// never sees half a snippet and two writers never share a temporary path.
    fn write_file(&self, id: &str, bytes: &[u8]) -> io::Result<()> {
        let path = self.dir.join(id);
        write_atomic(&path, bytes, &AtomicOptions::new().create_parents())
    }

    /// The parsed snippet for `id`, or `None` when it is absent, unreadable,
    /// too large, or not a valid file name.
    pub(crate) fn resolve(&self, id: &str) -> Option<Arc<AnsiText>> {
        if !valid_id(id) {
            return None;
        }
        let path = self.dir.join(id);
        let metadata = fs::metadata(&path).ok()?;
        if !metadata.is_file() || metadata.len() > MAX_BYTES {
            return None;
        }
        let modified = metadata.modified().ok();
        let len = metadata.len();
        if let Ok(cache) = self.cache.lock()
            && let Some(cached) = cache.get(id)
            && cached.modified == modified
            && cached.len == len
        {
            return Some(cached.snippet.clone());
        }

        let bytes = fs::read(&path).ok()?;
        // The header names the capture; it is never part of the note's text.
        let snippet = Arc::new(parse_ansi(capture_payload(&bytes)));
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(
                id.to_owned(),
                Cached {
                    modified,
                    len,
                    snippet: snippet.clone(),
                },
            );
        }
        Some(snippet)
    }
}

/// Capture `selection` as plain text and style-only VT bytes.
///
/// Both outputs use the same trim and unwrap rules (`selection_text` does),
/// so the ANSI parser sees exactly the text the Markdown block carries.
/// Selections beyond the documentation cap are refused rather than written
/// as a snippet the editor would later ignore.
pub(crate) fn snippet_for_selection(
    terminal: &vt::Terminal,
    selection: Selection,
) -> Option<TerminalSnippet> {
    const MAX_LINES: usize = 512;
    const MAX_PLAIN_BYTES: usize = 64 * 1024;
    const MAX_ANSI_BYTES: usize = 4 * 1024 * 1024;

    let plain = terminal.selection_text(selection).ok()?;
    if plain.trim().is_empty() || plain.lines().count() > MAX_LINES || plain.len() > MAX_PLAIN_BYTES
    {
        return None;
    }
    let mut formatter = terminal.formatter().ok()?;
    formatter.set_format(Format::Vt).ok()?;
    formatter.set_selection(selection).ok()?;
    formatter.set_unwrap(true).ok()?;
    formatter.set_trim(true).ok()?;
    // Colours and attributes only: no palette, modes, cursor or links.
    formatter.set_extras(Extras::STYLE).ok()?;
    let ansi = formatter.to_bytes().ok()?;
    if ansi.len() > MAX_ANSI_BYTES {
        return None;
    }
    Some(TerminalSnippet { plain, ansi })
}

/// A plain-text fenced block that names `id`. The fence is longer than any
/// backtick run in the body, so the capture's own backticks cannot close it.
///
/// The id rides in the fence's info string as `id=<id>`, the form the fence
/// grammar settles on.
pub(crate) fn fenced_block(plain: &str, id: &str) -> String {
    let run = longest_backtick_run(plain);
    let fence = "`".repeat((run + 1).max(3));
    let plain = plain.strip_suffix('\n').unwrap_or(plain);
    format!("{fence}sh id={id}\n{plain}\n{fence}")
}

/// The longest run of backticks in `text`.
fn longest_backtick_run(text: &str) -> usize {
    let mut longest = 0;
    let mut run = 0;
    for ch in text.chars() {
        if ch == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    longest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_a_snippet_and_its_ansi_styles() {
        let dir = crate::test_support::temp_dir("voidterm-snippets", "resolve");
        fs::write(
            dir.join("01J8Z6Q3M2X4C9V7B1N0R5T8YD"),
            "\x1b[31mok\x1b[0m\n",
        )
        .unwrap();
        let store = SnippetStore::new(dir.clone());
        let snippet = store
            .resolve("01J8Z6Q3M2X4C9V7B1N0R5T8YD")
            .expect("snippet");
        assert_eq!(snippet.text, "ok");
        assert_eq!(snippet.runs.len(), 1);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn missing_and_unsafe_ids_are_none() {
        let dir = crate::test_support::temp_dir("voidterm-snippets", "missing");
        let store = SnippetStore::new(dir.clone());
        assert!(store.resolve("absent").is_none());
        assert!(store.resolve("../spaces.toml").is_none());
        assert!(store.resolve("..").is_none());
        assert!(store.resolve("a/b").is_none());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn editing_a_snippet_invalidates_the_cache() {
        let dir = crate::test_support::temp_dir("voidterm-snippets", "cache");
        let path = dir.join("abc");
        fs::write(&path, "one").unwrap();
        let store = SnippetStore::new(dir.clone());
        assert_eq!(store.resolve("abc").unwrap().text, "one");
        fs::write(&path, "two-two").unwrap();
        assert_eq!(store.resolve("abc").unwrap().text, "two-two");
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn created_snippets_resolve_through_the_store() {
        let dir = crate::test_support::temp_dir("voidterm-snippets", "create");
        let store = SnippetStore::new(dir.clone());
        let id = store.create(b"\x1b[31mred\x1b[0m").expect("create");
        assert!(valid_id(&id));
        let snippet = store.resolve(&id).expect("resolve");
        assert_eq!(snippet.text, "red");
        assert!(dir.join(&id).is_file());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn writing_a_snippet_replaces_it_and_keeps_its_header() {
        let dir = crate::test_support::temp_dir("voidterm-snippets", "write");
        let store = SnippetStore::new(dir.clone());
        let id = store.create(b"\x1b[31mred\x1b[0m").expect("create");
        store.write(&id, b"\x1b[32mgreen\x1b[0m").expect("write");
        let snippet = store.resolve(&id).expect("resolve");
        assert_eq!(snippet.text, "green");
        assert_eq!(
            snippet.runs[0].style.fg,
            markdown_editor::AnsiColor::Indexed(2)
        );
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn writing_a_capture_keeps_its_header() {
        let dir = crate::test_support::temp_dir("voidterm-snippets", "write-capture");
        let store = SnippetStore::new(dir.clone());
        let header = CaptureHeader {
            mode: CaptureMode::Screen,
            cols: Some(80),
            rows: Some(24),
            command: None,
            exit_code: None,
        };
        store
            .write_capture("abc", b"\x1b[31mred\x1b[0m", &header)
            .expect("capture");
        store.write("abc", b"\x1b[32mgreen\x1b[0m").expect("write");
        let bytes = fs::read(dir.join("abc")).expect("snippet bytes");
        let read = capture_header(&bytes).expect("the header is kept");
        assert_eq!(read.mode, CaptureMode::Screen);
        assert_eq!(read.cols, Some(80));
        assert_eq!(capture_payload(&bytes), b"\x1b[32mgreen\x1b[0m");
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn writing_under_an_unsafe_id_is_refused() {
        let dir = crate::test_support::temp_dir("voidterm-snippets", "write-unsafe");
        let store = SnippetStore::new(dir.clone());
        assert!(store.write("../spaces.toml", b"x").is_err());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_fenced_block_outgrows_backticks_in_the_capture() {
        let block = fenced_block("echo `date` and ```x```", "01J");
        assert!(block.starts_with("````sh id=01J\n"), "{block}");
        assert!(block.ends_with("\n````"), "{block}");
        assert!(block.contains("echo `date` and ```x```"), "{block}");
    }

    #[test]
    fn a_header_line_parses_to_the_capture_it_describes() {
        let payload = b"\x1b[31mred\x1b[0m\n";
        let mut file = b"# voidterm-capture mode=screen cols=80 rows=24 cmd=nmap%20-sC\n".to_vec();
        file.extend_from_slice(payload);

        let header = capture_header(&file).expect("header");
        assert_eq!(header.mode, CaptureMode::Screen);
        assert_eq!(header.cols, Some(80));
        assert_eq!(header.rows, Some(24));
        assert_eq!(header.command.as_deref(), Some("nmap -sC"));
        assert_eq!(capture_payload(&file), payload);
    }

    #[test]
    fn a_header_leaves_out_what_it_does_not_know() {
        let file = b"# voidterm-capture mode=stream\nplain\n";
        let header = capture_header(file).expect("header");
        assert_eq!(header.mode, CaptureMode::Stream);
        assert_eq!(header.cols, None);
        assert_eq!(header.rows, None);
        assert_eq!(header.command, None);
    }

    #[test]
    fn a_file_without_a_header_is_all_payload() {
        let file = b"\x1b[31mred\x1b[0m\n";
        assert_eq!(capture_header(file), None);
        assert_eq!(capture_payload(file), file);
    }

    #[test]
    fn the_mode_of_a_payload_follows_what_it_did_to_the_screen() {
        assert_eq!(detect_mode(b"plain output\n"), CaptureMode::Stream);
        assert_eq!(
            detect_mode(b"\x1b[?1049h\x1b[2J\x1b[H"),
            CaptureMode::Screen
        );
        assert_eq!(detect_mode(b"\x1b[?47h\x1b[2J"), CaptureMode::Screen);
        assert_eq!(detect_mode(b"text\x1b[5;10Hmore"), CaptureMode::Screen);
        assert_eq!(detect_mode(b"text\x1b[5;10fmore"), CaptureMode::Screen);
    }

    #[test]
    fn a_capture_file_round_trips_through_the_store() {
        let dir = crate::test_support::temp_dir("voidterm-snippets", "capture");
        let store = SnippetStore::new(dir.clone());
        let payload = b"\x1b[31mred\x1b[0m\n";
        let header = CaptureHeader {
            mode: CaptureMode::Screen,
            cols: Some(120),
            rows: Some(40),
            command: Some("nmap -sC".to_owned()),
            exit_code: Some(0),
        };
        let id = store.create_capture(payload, &header).expect("create");

        assert!(valid_id(&id));
        assert!(Ulid::from_string(&id).is_ok(), "{id} is a ULID");
        let file = fs::read(dir.join(&id)).expect("read");
        assert_eq!(capture_header(&file), Some(header));
        assert_eq!(capture_payload(&file), payload);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_header_never_reaches_the_note() {
        let dir = crate::test_support::temp_dir("voidterm-snippets", "header-resolve");
        let store = SnippetStore::new(dir.clone());
        let payload = b"\x1b[31mred\x1b[0m\n";

        let plain = store.create(payload).expect("create");
        let capture = store
            .create_capture(
                payload,
                &CaptureHeader {
                    mode: CaptureMode::Stream,
                    cols: Some(80),
                    rows: Some(24),
                    command: None,
                    exit_code: None,
                },
            )
            .expect("create capture");

        let without = store.resolve(&plain).expect("resolve");
        let with = store.resolve(&capture).expect("resolve");
        assert_eq!(with.text, without.text);
        assert_eq!(with.text, "red");
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_selection_snippet_round_trips_to_the_same_plain_text() {
        let mut terminal = vt::Terminal::new(vt::TerminalOptions {
            size: vt::Size::new(80, 24, 8, 19),
            ..vt::TerminalOptions::default()
        })
        .expect("terminal");
        terminal
            .set_default_colors(vt::Rgb::default(), vt::Rgb::default(), None)
            .expect("colors");
        terminal.write(b"\x1b[1;31mthe red text\x1b[0m\r\nplain tail");

        let selection = terminal.select_all().expect("select").expect("selection");
        let snippet = snippet_for_selection(&terminal, selection).expect("snippet");
        assert_eq!(snippet.plain, "the red text\nplain tail");

        let parsed = parse_ansi(&snippet.ansi);
        assert_eq!(
            parsed.text, snippet.plain,
            "the VT output has the same text"
        );
        assert!(
            parsed
                .runs
                .iter()
                .any(|run| run.style.bold && run.style.fg != markdown_editor::AnsiColor::Default),
            "the capture keeps its colour and weight: {:?}",
            parsed.runs
        );
    }
}
