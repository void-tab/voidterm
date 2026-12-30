//! The cooked-mode line discipline.
//!
//! A socket shell has no readline: it neither echoes what the user types nor edits a line.
//! This editor fills that gap locally. Keys move a cursor inside one line buffer; the
//! editor emits terminal bytes to echo and, when the user presses Enter, one payload to
//! send to the peer. It knows nothing about a terminal handle or a socket.
//!
//! Control characters that become part of the line (through quoted insert or paste) are
//! echoed in caret notation, matching what a tty shows. Paste is sanitized before it is
//! inserted so a stray escape sequence cannot move the cursor or change modes, and a
//! pasted newline never submits the line.

/// Number of submitted lines retained for Up/Down recall.
pub const HISTORY_LIMIT: usize = 200;

/// A key press routed to the cooked line editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    Up,
    Down,
    CtrlU,
    CtrlW,
    CtrlK,
    CtrlC,
    CtrlD,
    CtrlZ,
    CtrlV,
    Tab,
    Escape,
}

impl Key {
    /// The byte a quoted insert (Ctrl-V) should place in the line for this key.
    fn quoted_char(self) -> Option<char> {
        Some(match self {
            Key::Char(c) => c,
            Key::Enter => '\r',
            Key::Backspace | Key::Delete => '\u{7f}',
            Key::Tab => '\t',
            Key::Escape => '\u{1b}',
            Key::CtrlU => '\u{15}',
            Key::CtrlW => '\u{17}',
            Key::CtrlK => '\u{0b}',
            Key::CtrlC => '\u{03}',
            Key::CtrlD => '\u{04}',
            Key::CtrlZ => '\u{1a}',
            Key::CtrlV => '\u{16}',
            Key::Left | Key::Right | Key::Home | Key::End | Key::Up | Key::Down => return None,
        })
    }
}

/// Something the UI must do after a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineEditorEvent {
    /// Write these bytes to the terminal (echo or redraw).
    Echo(Vec<u8>),
    /// Write these bytes to the peer (a submitted line or a signal byte).
    Send(Vec<u8>),
    /// Ring the terminal bell.
    Bell,
}

/// A local line buffer with history, fed one key at a time.
#[derive(Clone, Debug)]
pub struct LineEditor {
    line: String,
    /// Byte offset into `line`; always a char boundary.
    cursor: usize,
    history: Vec<String>,
    /// `Some` while recalling remembered input; `None` while editing the draft.
    history_pos: Option<usize>,
    /// The line that was present when recall started.
    draft: String,
    /// Ctrl-V was pressed; the next key is inserted literally.
    literal_next: bool,
}

impl Default for LineEditor {
    fn default() -> Self {
        Self::new()
    }
}

impl LineEditor {
    /// Create an empty editor with no history.
    pub fn new() -> Self {
        Self {
            line: String::new(),
            cursor: 0,
            history: Vec::new(),
            history_pos: None,
            draft: String::new(),
            literal_next: false,
        }
    }

    /// The current line buffer.
    pub fn line(&self) -> &str {
        &self.line
    }

    /// The cursor's byte offset in [`LineEditor::line`].
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Submitted lines, oldest first, capped at [`HISTORY_LIMIT`].
    pub fn history(&self) -> &[String] {
        &self.history
    }

    /// Process one key and return the effects to apply in order.
    pub fn handle_key(&mut self, key: Key) -> Vec<LineEditorEvent> {
        let mut events = Vec::new();

        if self.literal_next {
            self.literal_next = false;
            match key.quoted_char() {
                Some(c) => self.insert_char(c, &mut events),
                None => events.push(LineEditorEvent::Bell),
            }
            return events;
        }

        match key {
            Key::Char(c) => self.insert_char(c, &mut events),
            Key::Enter => self.enter(&mut events),
            Key::Backspace => self.backspace(&mut events),
            Key::Delete => self.delete_at_cursor(&mut events),
            Key::Left => match prev_boundary(&self.line, self.cursor) {
                Some(pos) => {
                    self.cursor = pos;
                    events.push(LineEditorEvent::Echo(self.redraw()));
                }
                None => events.push(LineEditorEvent::Bell),
            },
            Key::Right => match next_boundary(&self.line, self.cursor) {
                Some(pos) => {
                    self.cursor = pos;
                    events.push(LineEditorEvent::Echo(self.redraw()));
                }
                None => events.push(LineEditorEvent::Bell),
            },
            Key::Home => {
                if self.cursor != 0 {
                    self.cursor = 0;
                    events.push(LineEditorEvent::Echo(self.redraw()));
                }
            }
            Key::End => {
                if self.cursor != self.line.len() {
                    self.cursor = self.line.len();
                    events.push(LineEditorEvent::Echo(self.redraw()));
                }
            }
            Key::Up => self.recall_older(&mut events),
            Key::Down => self.recall_newer(&mut events),
            Key::CtrlU => self.kill_to_start(&mut events),
            Key::CtrlW => self.kill_word(&mut events),
            Key::CtrlK => self.kill_to_end(&mut events),
            Key::CtrlC => {
                self.line.clear();
                self.cursor = 0;
                self.history_pos = None;
                self.literal_next = false;
                events.push(LineEditorEvent::Echo(b"^C\r\n".to_vec()));
                events.push(LineEditorEvent::Send(vec![0x03]));
            }
            Key::CtrlD => {
                if self.line.is_empty() {
                    events.push(LineEditorEvent::Send(vec![0x04]));
                } else {
                    self.delete_at_cursor(&mut events);
                }
            }
            Key::CtrlZ => events.push(LineEditorEvent::Send(vec![0x1a])),
            Key::CtrlV => self.literal_next = true,
            Key::Tab => self.insert_char('\t', &mut events),
            Key::Escape => {
                // A lone Escape is consumed by the UI; it never reaches the peer.
                self.literal_next = false;
            }
        }

        events
    }

    /// Insert pasted text, sanitizing it first.
    ///
    /// Escape and all other control characters are stripped except tab and newline. The
    /// text is inserted literally and echoed; it is not submitted, so the user still
    /// presses Enter.
    pub fn paste(&mut self, text: &str) -> Vec<LineEditorEvent> {
        let mut events = Vec::new();
        let mut echo = Vec::new();
        let mut inserted = false;

        for c in text.chars() {
            if !paste_allowed(c) {
                continue;
            }
            self.line.insert(self.cursor, c);
            self.cursor += c.len_utf8();
            echo.extend_from_slice(&echo_char(c));
            inserted = true;
        }

        if inserted {
            self.history_pos = None;
            events.push(LineEditorEvent::Echo(echo));
        }
        events
    }

    fn insert_char(&mut self, c: char, events: &mut Vec<LineEditorEvent>) {
        self.line.insert(self.cursor, c);
        self.cursor += c.len_utf8();
        events.push(LineEditorEvent::Echo(echo_char(c)));
        self.history_pos = None;
    }

    fn enter(&mut self, events: &mut Vec<LineEditorEvent>) {
        if !self.line.is_empty() {
            self.history.push(self.line.clone());
            if self.history.len() > HISTORY_LIMIT {
                self.history.remove(0);
            }
        }

        let mut payload = Vec::with_capacity(self.line.len() + 1);
        payload.extend_from_slice(self.line.as_bytes());
        payload.push(b'\n');

        events.push(LineEditorEvent::Echo(b"\r\n".to_vec()));
        events.push(LineEditorEvent::Send(payload));

        self.line.clear();
        self.cursor = 0;
        self.history_pos = None;
        self.draft.clear();
        self.literal_next = false;
    }

    fn backspace(&mut self, events: &mut Vec<LineEditorEvent>) {
        match prev_boundary(&self.line, self.cursor) {
            Some(start) => {
                self.line.replace_range(start..self.cursor, "");
                self.cursor = start;
                self.history_pos = None;
                events.push(LineEditorEvent::Echo(self.redraw()));
            }
            None => events.push(LineEditorEvent::Bell),
        }
    }

    fn delete_at_cursor(&mut self, events: &mut Vec<LineEditorEvent>) {
        match next_boundary(&self.line, self.cursor) {
            Some(end) => {
                self.line.replace_range(self.cursor..end, "");
                self.history_pos = None;
                events.push(LineEditorEvent::Echo(self.redraw()));
            }
            None => events.push(LineEditorEvent::Bell),
        }
    }

    fn kill_to_start(&mut self, events: &mut Vec<LineEditorEvent>) {
        if self.cursor == 0 {
            events.push(LineEditorEvent::Bell);
            return;
        }
        self.line.replace_range(0..self.cursor, "");
        self.cursor = 0;
        self.history_pos = None;
        events.push(LineEditorEvent::Echo(self.redraw()));
    }

    fn kill_to_end(&mut self, events: &mut Vec<LineEditorEvent>) {
        if self.cursor == self.line.len() {
            events.push(LineEditorEvent::Bell);
            return;
        }
        self.line.truncate(self.cursor);
        self.history_pos = None;
        events.push(LineEditorEvent::Echo(self.redraw()));
    }

    fn kill_word(&mut self, events: &mut Vec<LineEditorEvent>) {
        let start = word_start(&self.line, self.cursor);
        if start == self.cursor {
            events.push(LineEditorEvent::Bell);
            return;
        }
        self.line.replace_range(start..self.cursor, "");
        self.cursor = start;
        self.history_pos = None;
        events.push(LineEditorEvent::Echo(self.redraw()));
    }

    fn recall_older(&mut self, events: &mut Vec<LineEditorEvent>) {
        if self.history.is_empty() {
            events.push(LineEditorEvent::Bell);
            return;
        }

        let next = match self.history_pos {
            None => {
                self.draft = self.line.clone();
                self.history.len() - 1
            }
            Some(0) => {
                events.push(LineEditorEvent::Bell);
                return;
            }
            Some(pos) => pos - 1,
        };

        self.history_pos = Some(next);
        self.line = self.history[next].clone();
        self.cursor = self.line.len();
        events.push(LineEditorEvent::Echo(self.redraw()));
    }

    fn recall_newer(&mut self, events: &mut Vec<LineEditorEvent>) {
        let Some(pos) = self.history_pos else {
            events.push(LineEditorEvent::Bell);
            return;
        };

        if pos + 1 < self.history.len() {
            let next = pos + 1;
            self.history_pos = Some(next);
            self.line = self.history[next].clone();
        } else {
            self.history_pos = None;
            self.line = self.draft.clone();
        }
        self.cursor = self.line.len();
        events.push(LineEditorEvent::Echo(self.redraw()));
    }

    /// The whole line redrawn at column zero, with the cursor returned to its offset.
    fn redraw(&self) -> Vec<u8> {
        let mut out = b"\r\x1b[K".to_vec();
        for c in self.line.chars() {
            out.extend_from_slice(&echo_char(c));
        }

        let tail: usize = self.line[self.cursor..].chars().map(display_width).sum();
        if tail > 0 {
            out.extend_from_slice(format!("\x1b[{tail}D").as_bytes());
        }
        out
    }
}

fn paste_allowed(c: char) -> bool {
    c == '\t' || c == '\n' || !c.is_control()
}

fn echo_char(c: char) -> Vec<u8> {
    if c.is_ascii_control() {
        caret(c as u8)
    } else {
        let mut buf = [0u8; 4];
        c.encode_utf8(&mut buf).as_bytes().to_vec()
    }
}

/// `^X` for C0 controls, `^?` for DEL.
fn caret(byte: u8) -> Vec<u8> {
    match byte {
        0x7f => b"^?".to_vec(),
        0x00..=0x1f => vec![b'^', byte.wrapping_add(0x40)],
        _ => vec![byte],
    }
}

fn display_width(c: char) -> usize {
    if c.is_ascii_control() { 2 } else { 1 }
}

fn prev_boundary(s: &str, mut index: usize) -> Option<usize> {
    if index == 0 {
        return None;
    }
    index -= 1;
    while !s.is_char_boundary(index) {
        index -= 1;
    }
    Some(index)
}

fn next_boundary(s: &str, index: usize) -> Option<usize> {
    if index >= s.len() {
        return None;
    }
    let mut next = index + 1;
    while next < s.len() && !s.is_char_boundary(next) {
        next += 1;
    }
    Some(next)
}

/// Start of the word before `cursor`, skipping trailing whitespace first.
fn word_start(s: &str, cursor: usize) -> usize {
    let mut index = cursor;
    while let Some(prev) = prev_boundary(s, index) {
        let c = s[prev..index].chars().next().unwrap_or(' ');
        if !c.is_whitespace() {
            break;
        }
        index = prev;
    }
    while let Some(prev) = prev_boundary(s, index) {
        let c = s[prev..index].chars().next().unwrap_or(' ');
        if c.is_whitespace() {
            break;
        }
        index = prev;
    }
    index
}

#[cfg(test)]
mod tests {
    use super::{HISTORY_LIMIT, Key, LineEditor, LineEditorEvent};

    fn edit(editor: &mut LineEditor, keys: &[Key]) -> Vec<LineEditorEvent> {
        let mut events = Vec::new();
        for key in keys {
            events.extend(editor.handle_key(*key));
        }
        events
    }

    fn type_str(editor: &mut LineEditor, text: &str) {
        for c in text.chars() {
            editor.handle_key(Key::Char(c));
        }
    }

    fn sends(events: &[LineEditorEvent]) -> Vec<Vec<u8>> {
        events
            .iter()
            .filter_map(|event| match event {
                LineEditorEvent::Send(bytes) => Some(bytes.clone()),
                _ => None,
            })
            .collect()
    }

    fn has_bell(events: &[LineEditorEvent]) -> bool {
        events.contains(&LineEditorEvent::Bell)
    }

    #[test]
    fn prints_and_echoes_characters() {
        let mut editor = LineEditor::new();
        let events = edit(&mut editor, &[Key::Char('l'), Key::Char('s')]);
        assert_eq!(editor.line(), "ls");
        assert_eq!(editor.cursor(), 2);
        assert_eq!(
            events,
            vec![
                LineEditorEvent::Echo(b"l".to_vec()),
                LineEditorEvent::Echo(b"s".to_vec())
            ]
        );
    }

    #[test]
    fn enter_sends_the_line_and_newline_and_clears() {
        let mut editor = LineEditor::new();
        type_str(&mut editor, "whoami");
        let events = editor.handle_key(Key::Enter);

        assert_eq!(sends(&events), vec![b"whoami\n".to_vec()]);
        assert!(events.contains(&LineEditorEvent::Echo(b"\r\n".to_vec())));
        assert_eq!(editor.line(), "");
        assert_eq!(editor.cursor(), 0);
        assert_eq!(editor.history().len(), 1);
        assert_eq!(editor.history()[0].as_str(), "whoami");
    }

    #[test]
    fn empty_enter_still_sends_a_newline_and_keeps_history_clean() {
        let mut editor = LineEditor::new();
        let events = editor.handle_key(Key::Enter);
        assert_eq!(sends(&events), vec![b"\n".to_vec()]);
        assert!(editor.history().is_empty());
    }

    #[test]
    fn cursor_movement_and_insertion() {
        let mut editor = LineEditor::new();
        type_str(&mut editor, "abc");
        edit(&mut editor, &[Key::Left, Key::Left]);
        assert_eq!(editor.cursor(), 1);
        editor.handle_key(Key::Char('X'));
        assert_eq!(editor.line(), "aXbc");
        assert_eq!(editor.cursor(), 2);

        editor.handle_key(Key::Home);
        assert_eq!(editor.cursor(), 0);
        editor.handle_key(Key::End);
        assert_eq!(editor.cursor(), 4);

        let events = edit(
            &mut editor,
            &[Key::Left, Key::Left, Key::Left, Key::Left, Key::Left],
        );
        assert!(has_bell(&events));
        assert_eq!(editor.cursor(), 0);
        let events = editor.handle_key(Key::Right);
        assert!(!has_bell(&events));
        assert_eq!(editor.cursor(), 1);
    }

    #[test]
    fn backspace_and_delete_remove_the_right_character() {
        let mut editor = LineEditor::new();
        type_str(&mut editor, "abc");
        editor.handle_key(Key::Left);
        editor.handle_key(Key::Backspace);
        assert_eq!(editor.line(), "ac");
        assert_eq!(editor.cursor(), 1);

        editor.handle_key(Key::Delete);
        assert_eq!(editor.line(), "a");
        assert_eq!(editor.cursor(), 1);
        assert!(has_bell(&editor.handle_key(Key::Delete)));
        editor.handle_key(Key::Home);
        assert!(has_bell(&editor.handle_key(Key::Backspace)));
    }

    #[test]
    fn ctrl_u_kills_before_the_cursor() {
        let mut editor = LineEditor::new();
        type_str(&mut editor, "hello");
        edit(&mut editor, &[Key::Left, Key::Left]);
        let events = editor.handle_key(Key::CtrlU);
        assert_eq!(editor.line(), "lo");
        assert_eq!(editor.cursor(), 0);
        assert!(!has_bell(&events));
    }

    #[test]
    fn ctrl_w_kills_the_previous_word() {
        let mut editor = LineEditor::new();
        type_str(&mut editor, "foo bar");
        editor.handle_key(Key::CtrlW);
        assert_eq!(editor.line(), "foo ");
        assert_eq!(editor.cursor(), 4);
    }

    #[test]
    fn ctrl_k_kills_to_the_end() {
        let mut editor = LineEditor::new();
        type_str(&mut editor, "hello");
        edit(&mut editor, &[Key::Left, Key::Left]);
        editor.handle_key(Key::CtrlK);
        assert_eq!(editor.line(), "hel");
        assert_eq!(editor.cursor(), 3);
    }

    #[test]
    fn ctrl_c_clears_the_line_and_sends_interrupt() {
        let mut editor = LineEditor::new();
        type_str(&mut editor, "abc");
        let events = editor.handle_key(Key::CtrlC);
        assert_eq!(editor.line(), "");
        assert_eq!(editor.cursor(), 0);
        assert_eq!(sends(&events), vec![vec![0x03]]);
        assert!(events.contains(&LineEditorEvent::Echo(b"^C\r\n".to_vec())));
    }

    #[test]
    fn ctrl_d_is_eof_on_an_empty_line_and_delete_otherwise() {
        let mut editor = LineEditor::new();
        assert_eq!(sends(&editor.handle_key(Key::CtrlD)), vec![vec![0x04]]);

        type_str(&mut editor, "ab");
        editor.handle_key(Key::Home);
        let events = editor.handle_key(Key::CtrlD);
        assert!(sends(&events).is_empty());
        assert_eq!(editor.line(), "b");
    }

    #[test]
    fn ctrl_z_sends_suspend() {
        let mut editor = LineEditor::new();
        assert_eq!(sends(&editor.handle_key(Key::CtrlZ)), vec![vec![0x1a]]);
    }

    #[test]
    fn ctrl_v_inserts_the_next_control_character_literally() {
        let mut editor = LineEditor::new();
        let events = edit(&mut editor, &[Key::CtrlV, Key::CtrlC, Key::CtrlV, Key::Tab]);

        assert_eq!(editor.line(), "\u{03}\t");
        assert!(sends(&events).is_empty());
        assert!(events.contains(&LineEditorEvent::Echo(b"^C".to_vec())));
        assert!(events.contains(&LineEditorEvent::Echo(b"^I".to_vec())));
    }

    #[test]
    fn tab_inserts_a_literal_tab() {
        let mut editor = LineEditor::new();
        let events = editor.handle_key(Key::Tab);
        assert_eq!(editor.line(), "\t");
        assert_eq!(events, vec![LineEditorEvent::Echo(b"^I".to_vec())]);
    }

    #[test]
    fn paste_strips_escapes_and_other_controls_but_keeps_tab_and_newline() {
        let mut editor = LineEditor::new();
        let events = editor.paste("a\u{1b}[31mb\u{07}\t\nc");
        assert_eq!(editor.line(), "a[31mb\t\nc");
        assert!(sends(&events).is_empty());
        assert_eq!(editor.cursor(), editor.line().len());
    }

    #[test]
    fn paste_of_only_stripped_bytes_does_nothing() {
        let mut editor = LineEditor::new();
        assert!(editor.paste("\u{1b}\u{07}\r").is_empty());
        assert_eq!(editor.line(), "");
    }

    #[test]
    fn history_recall_walks_back_and_restores_the_draft() {
        let mut editor = LineEditor::new();
        type_str(&mut editor, "first");
        editor.handle_key(Key::Enter);
        type_str(&mut editor, "second");
        editor.handle_key(Key::Enter);
        type_str(&mut editor, "draft");

        editor.handle_key(Key::Up);
        assert_eq!(editor.line(), "second");
        editor.handle_key(Key::Up);
        assert_eq!(editor.line(), "first");
        assert!(has_bell(&editor.handle_key(Key::Up)));
        assert_eq!(editor.line(), "first");

        editor.handle_key(Key::Down);
        assert_eq!(editor.line(), "second");
        editor.handle_key(Key::Down);
        assert_eq!(editor.line(), "draft");
        assert!(has_bell(&editor.handle_key(Key::Down)));
    }

    #[test]
    fn history_is_capped() {
        let mut editor = LineEditor::new();
        for i in 0..HISTORY_LIMIT + 10 {
            let command = format!("cmd{i}");
            type_str(&mut editor, &command);
            editor.handle_key(Key::Enter);
        }
        assert_eq!(editor.history().len(), HISTORY_LIMIT);
        assert_eq!(editor.history().first().map(String::as_str), Some("cmd10"));
        let newest = format!("cmd{}", HISTORY_LIMIT + 9);
        assert_eq!(
            editor.history().last().map(String::as_str),
            Some(newest.as_str())
        );
    }

    #[test]
    fn editing_a_recalled_line_leaves_history_mode() {
        let mut editor = LineEditor::new();
        type_str(&mut editor, "old");
        editor.handle_key(Key::Enter);
        type_str(&mut editor, "draft");
        editor.handle_key(Key::Up);
        editor.handle_key(Key::Char('!'));
        assert_eq!(editor.line(), "old!");
        assert!(has_bell(&editor.handle_key(Key::Down)));
    }

    #[test]
    fn up_and_down_without_history_bell() {
        let mut editor = LineEditor::new();
        assert!(has_bell(&editor.handle_key(Key::Up)));
        assert!(has_bell(&editor.handle_key(Key::Down)));
    }

    #[test]
    fn escape_is_consumed_without_effects() {
        let mut editor = LineEditor::new();
        assert!(editor.handle_key(Key::Escape).is_empty());
        assert_eq!(editor.line(), "");
    }
}
