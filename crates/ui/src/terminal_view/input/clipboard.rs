//! The clipboard: its representations staged for a program's clipboard-protocol read, what
//! a paste writes (text, or the path to a pasted image), and shell-safe path quoting.

use super::super::*;

/// The clipboard's representations, in the order a Kitty paste event lists them:
/// text first, then image bytes, or escaped paths when there is no text or image.
pub(in crate::terminal_view) fn clipboard_contents(cx: &mut App) -> Vec<vt::ClipboardContent> {
    let Some(item) = cx.read_from_clipboard() else {
        return Vec::new();
    };
    let mut text = String::new();
    let mut images = Vec::new();
    let mut paths = Vec::new();
    for entry in &item.entries {
        match entry {
            gpui_kit::ClipboardEntry::String(value) => text.push_str(&value.text),
            gpui_kit::ClipboardEntry::Image(image) => images.push((
                image.format.mime_type().as_bytes().to_vec(),
                image.bytes.to_vec(),
            )),
            gpui_kit::ClipboardEntry::ExternalPaths(value) if !value.0.is_empty() => {
                paths.extend(value.0.iter().map(|path| shell_escaped(path)));
            }
            _ => {}
        }
    }
    let mut contents = Vec::new();
    if !text.is_empty() {
        contents.push(vt::ClipboardContent {
            mime: b"text/plain;charset=utf-8".to_vec(),
            data: text.into_bytes(),
        });
    }
    for (mime, data) in images {
        contents.push(vt::ClipboardContent { mime, data });
    }
    if contents.is_empty() && !paths.is_empty() {
        contents.push(vt::ClipboardContent {
            mime: b"text/plain;charset=utf-8".to_vec(),
            data: paths.join(" ").into_bytes(),
        });
    }
    contents
}
/// What a paste writes: the clipboard's text, or a path to what the clipboard holds when
/// it holds an image or files instead.
///
/// A screenshot on the clipboard has no text to paste. Writing it to a temporary file and
/// pasting the escaped path is what a terminal that supports image paste does; the app
/// reading the paste gets a file it can open.
pub(in crate::terminal_view) fn clipboard_paste_text(cx: &mut App) -> Option<String> {
    let item = cx.read_from_clipboard()?;
    // Text is read before paths: `ClipboardItem::text` concatenates external
    // paths unescaped, and a path with spaces must be quoted for the shell.
    let text: String = item
        .entries
        .iter()
        .filter_map(|entry| match entry {
            gpui_kit::ClipboardEntry::String(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect();
    if !text.is_empty() {
        return Some(text);
    }
    for entry in &item.entries {
        match entry {
            gpui_kit::ClipboardEntry::Image(image) => {
                let path = std::env::temp_dir().join(format!(
                    "voidterm-paste-{}.{}",
                    ulid::Ulid::generate(),
                    image.format.extension()
                ));
                if let Err(error) = std::fs::write(&path, &image.bytes) {
                    tracing::error!(%error, "terminal: could not store the pasted image");
                    return None;
                }
                return Some(shell_escaped(&path));
            }
            gpui_kit::ClipboardEntry::ExternalPaths(paths) if !paths.0.is_empty() => {
                return Some(
                    paths
                        .0
                        .iter()
                        .map(|path| shell_escaped(path))
                        .collect::<Vec<_>>()
                        .join(" "),
                );
            }
            _ => {}
        }
    }
    None
}
/// A path as a shell reads one: bare when it is plain, single-quoted otherwise.
pub(in crate::terminal_view) fn shell_escaped(path: &Path) -> String {
    let text = path.display().to_string();
    if text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c))
    {
        return text;
    }
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Several dropped paths as a shell argument list, each escaped and followed by a space
/// so the user can type the next argument.
pub(in crate::terminal_view) fn escaped_path_list(paths: &[PathBuf]) -> String {
    let mut text = paths
        .iter()
        .map(|path| shell_escaped(path))
        .collect::<Vec<_>>()
        .join(" ");
    if !text.is_empty() {
        text.push(' ');
    }
    text
}

impl TerminalView {
    /// Insert dropped file paths at the prompt, shell-escaped with a trailing space.
    pub(crate) fn paste_paths(&mut self, paths: &[PathBuf], _cx: &mut Context<Self>) {
        let text = escaped_path_list(paths);
        if text.is_empty() {
            return;
        }
        if let Err(error) = self.session.paste(&text) {
            tracing::error!(%error, "terminal: dropped path paste failed");
        }
    }
}
/// The text an OSC 52 write carried, when it carried any: the `text/plain` representation,
/// or the first one that is UTF-8 text.
pub(in crate::terminal_view) fn clipboard_text(
    contents: &[vt::ClipboardContent],
) -> Option<String> {
    let plain = contents
        .iter()
        .find(|content| content.mime == b"text/plain")
        .or_else(|| contents.first())?;
    String::from_utf8(plain.data.clone()).ok()
}

impl TerminalView {
    /// Record the current selection as the X11 primary selection, so middle-click paste
    /// (here or in another application) has it.
    pub(in crate::terminal_view) fn publish_primary_selection(&self, cx: &mut App) {
        let Some(text) = self.surface.selected_text(self.session.terminal()) else {
            return;
        };
        cx.write_to_primary(ClipboardItem::new_string(text));
    }

    /// Paste the X11 primary selection (middle click) into the program.
    ///
    /// Unsafe multi-line primary text still asks before running when bracketed paste is
    /// off, exactly like a clipboard paste; bracketed-paste programs receive it as-is.
    pub(in crate::terminal_view) fn paste_primary(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_primary() else {
            return;
        };
        let text: String = item
            .entries
            .iter()
            .filter_map(|entry| match entry {
                gpui_kit::ClipboardEntry::String(value) => Some(value.text.as_str()),
                _ => None,
            })
            .collect();
        if text.is_empty() {
            return;
        }
        let unsafe_text = !vt::paste::is_safe(&text);
        let bracketed = self
            .session
            .terminal()
            .mode(vt::Mode::BRACKETED_PASTE)
            .unwrap_or(false);
        let contents = vec![vt::ClipboardContent {
            mime: b"text/plain;charset=utf-8".to_vec(),
            data: text.into_bytes(),
        }];
        if unsafe_text && !bracketed {
            cx.emit(TerminalEvent::PasteRequest { contents });
            return;
        }
        self.paste_contents(contents, cx);
    }

    /// Stage the system clipboard's representations on this terminal, so a
    /// program's Kitty clipboard protocol read sees what is on the clipboard.
    pub(in crate::terminal_view) fn stage_clipboard(&self, cx: &mut App) {
        let contents = clipboard_contents(cx);
        self.session.terminal().set_clipboard(&contents);
    }

    /// Paste the clipboard into the child.
    ///
    /// Text is pasted as text. A clipboard that holds only an image — a screenshot
    /// taken straight to the clipboard — is written to a temporary file and its path
    /// is pasted instead, the way Ghostty does, so tools that accept an image path
    /// (Claude Code, Codex) receive the capture.
    pub fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        let contents = clipboard_contents(cx);
        if contents.is_empty() {
            return;
        }
        let unsafe_text = contents
            .iter()
            .find(|content| content.mime.starts_with(b"text/plain"))
            .and_then(|content| std::str::from_utf8(&content.data).ok())
            .filter(|text| !vt::paste::is_safe(text));
        let bracketed = self
            .session
            .terminal()
            .mode(vt::Mode::BRACKETED_PASTE)
            .unwrap_or(false);
        if unsafe_text.is_some() && !bracketed {
            cx.emit(TerminalEvent::PasteRequest { contents });
            return;
        }
        self.paste_contents(contents, cx);
    }

    /// Write the checked clipboard contents to the program.
    pub(crate) fn paste_contents(
        &mut self,
        contents: Vec<vt::ClipboardContent>,
        cx: &mut Context<Self>,
    ) {
        match self.session.paste_clipboard(&contents, true) {
            Ok(true) => {}
            Ok(false) => {
                // Mode 5522 is off and there was no text representation: a
                // clipboard holding only an image or file paths falls back to
                // writing a temporary file and pasting its escaped path.
                if let Some(text) = clipboard_paste_text(cx)
                    && let Err(error) = self.session.paste(&text)
                {
                    tracing::error!(%error, "terminal: paste failed");
                }
            }
            Err(error) => tracing::error!(%error, "terminal: paste failed"),
        }
    }
}
