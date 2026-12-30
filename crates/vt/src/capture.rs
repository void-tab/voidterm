//! Replaying raw bytes through the terminal core.
//!
//! A capture is what a program would have left on the screen: the cells of the visible
//! grid, the screen as plain text, and the screen as self-contained HTML. The note
//! renderer, the figure renderer and the exporter all need the same three things, so the
//! replay lives here instead of in each of them.
//!
//! The replay is one-shot: the terminal is created, fed, and read, and nothing is kept
//! alive afterwards.

use crate::{
    error::Result,
    formatter::Format,
    render::{Attributes, RenderState, Rgb, Rows},
    terminal::{Size, Terminal, TerminalOptions},
};

/// One cell of a replayed screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    /// The character in the cell. A wide character occupies two cells: the
    /// first carries the character, the second is a spacer holding a space.
    pub ch: char,
    /// The cell's foreground, when it sets one.
    pub fg: Option<Rgb>,
    /// The cell's background, when it sets one.
    pub bg: Option<Rgb>,
    /// The cell's attributes.
    pub attributes: Attributes,
}

impl Default for Cell {
    /// An empty cell: a space with no color of its own.
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: None,
            bg: None,
            attributes: Attributes::default(),
        }
    }
}

/// A replayed screen, cell by cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grid {
    pub cols: u16,
    pub rows: u16,
    /// The cells, row by row: `cells[row * cols as usize + col]`.
    pub cells: Vec<Cell>,
}

/// What a replay of some bytes produced.
#[derive(Clone, Debug)]
pub struct Replay {
    pub cols: u16,
    pub rows: u16,
    /// The final screen, cell by cell.
    pub grid: Grid,
    /// The screen as plain text, one line per row.
    pub text: String,
    /// The screen as self-contained HTML.
    pub html: String,
}

impl Replay {
    /// The plain text of one row, trailing spaces removed.
    pub fn row_text(&self, row: u16) -> &str {
        self.text
            .lines()
            .nth(row as usize)
            .unwrap_or_default()
            .trim_end()
    }
}

/// Replay `bytes` through a fresh terminal of the given size.
///
/// The terminal is thrown away afterwards, so the replay is a snapshot of what the bytes
/// left on the screen, not a terminal one can keep writing to.
pub fn replay(bytes: &[u8], cols: u16, rows: u16) -> Result<Replay> {
    let mut terminal = Terminal::new(TerminalOptions {
        size: Size::new(cols, rows, 0, 0),
        ..TerminalOptions::default()
    })?;
    terminal.write(bytes);

    let text = formatted(&terminal, Format::Plain)?;
    let html = formatted(&terminal, Format::Html)?;
    let grid = capture(&terminal, cols, rows)?;

    Ok(Replay {
        cols,
        rows,
        grid,
        text,
        html,
    })
}

/// The screen of `terminal` in the given format, as text.
fn formatted(terminal: &Terminal, format: Format) -> Result<String> {
    let bytes = terminal.format(format)?;
    // The formatter writes text; invalid bytes would be a library bug, and a lossy copy
    // is better than failing a replay over one stray byte.
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Read the visible screen of `terminal` cell by cell.
fn capture(terminal: &Terminal, cols: u16, rows: u16) -> Result<Grid> {
    let width = cols as usize;
    let height = rows as usize;
    let mut cells = vec![Cell::default(); width * height];

    let mut state = RenderState::new()?;
    state.update(terminal)?;
    state.begin_rows(Rows::All)?;

    let mut text = String::new();
    while let Some(info) = state.next_row()? {
        // The walk also yields the rows of the scrollback above the viewport; only the
        // screen itself belongs in the grid.
        if info.viewport_y < 0 || info.viewport_y >= rows as i32 {
            continue;
        }
        let row = info.viewport_y as usize;

        let mut walker = state.cells()?;
        let mut col = 0;
        while col < width && walker.next()? {
            walker.text(&mut text)?;
            let cell_width = walker.width()?;
            let attributes = walker.attributes()?;
            let fg = walker.foreground()?;
            let bg = walker.background()?;
            cells[row * width + col] = Cell {
                ch: character(&text, cell_width),
                fg,
                bg,
                attributes,
            };
            col += 1;
        }
    }

    Ok(Grid { cols, rows, cells })
}

/// The character a cell shows.
///
/// A wide character owns two cells: the first holds the character, the spacer that
/// follows it has no width of its own and shows a space.
fn character(text: &str, width: u8) -> char {
    match text.chars().next() {
        Some(ch) if width > 0 => ch,
        Some(_) | None => ' ',
    }
}
