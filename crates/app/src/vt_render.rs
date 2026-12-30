//! `voidterm vt render`: feed a byte stream through the terminal core and print the screen.

use std::{
    fs,
    io::{self, Read as _, Write as _},
    path::PathBuf,
    process::ExitCode,
};

use vt::{Format, Size, Terminal, TerminalOptions, VtError};

/// Process exit codes, plus 1 for a terminal core that refused the request.
const FAILURE: u8 = 1;
const NOT_FOUND: u8 = 3;
const IO: u8 = 5;
const UNSUPPORTED: u8 = 7;

/// What `vt render` prints.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum OutputFormat {
    /// Plain text: one line per row, styles dropped, trailing blanks removed.
    Text,
    /// VT sequences that recreate the screen.
    Vt,
    /// Self-contained HTML.
    Html,
}

impl OutputFormat {
    fn as_vt(self) -> Format {
        match self {
            Self::Text => Format::Plain,
            Self::Vt => Format::Vt,
            Self::Html => Format::Html,
        }
    }
}

pub struct Args {
    /// File of raw terminal bytes; `-` reads standard input.
    pub file: PathBuf,
    pub cols: u16,
    pub rows: u16,
    pub format: OutputFormat,
}

pub fn run(args: Args) -> ExitCode {
    let bytes = match read(&args.file) {
        Ok(bytes) => bytes,
        Err(ReadError::NotFound) => {
            eprintln!("voidterm vt render: {} does not exist", args.file.display());
            return ExitCode::from(NOT_FOUND);
        }
        Err(ReadError::Io(error)) => {
            eprintln!("voidterm vt render: {}: {error}", args.file.display());
            return ExitCode::from(IO);
        }
    };

    let mut terminal = match Terminal::new(TerminalOptions {
        size: Size::new(args.cols, args.rows, 0, 0),
        ..TerminalOptions::default()
    }) {
        Ok(terminal) => terminal,
        Err(error) => return fail(error),
    };

    terminal.write(&bytes);
    let rendered = match terminal.format(args.format.as_vt()) {
        Ok(rendered) => rendered,
        Err(error) => return fail(error),
    };

    let mut stdout = io::stdout().lock();
    if let Err(error) = stdout.write_all(&rendered).and_then(|()| stdout.flush()) {
        eprintln!("voidterm vt render: {error}");
        return ExitCode::from(IO);
    }
    ExitCode::SUCCESS
}

enum ReadError {
    NotFound,
    Io(io::Error),
}

fn read(file: &std::path::Path) -> Result<Vec<u8>, ReadError> {
    if file == std::path::Path::new("-") {
        let mut bytes = Vec::new();
        return io::stdin()
            .lock()
            .read_to_end(&mut bytes)
            .map(|_| bytes)
            .map_err(ReadError::Io);
    }
    match fs::read(file) {
        Ok(bytes) => Ok(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(ReadError::NotFound),
        Err(error) => Err(ReadError::Io(error)),
    }
}

fn fail(error: VtError) -> ExitCode {
    eprintln!("voidterm vt render: {error}");
    match error {
        VtError::Unsupported(_) => ExitCode::from(UNSUPPORTED),
        VtError::Io => ExitCode::from(IO),
        _ => ExitCode::from(FAILURE),
    }
}
