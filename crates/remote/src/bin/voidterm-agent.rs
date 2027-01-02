//! `voidterm-agent`: the small, statically-buildable remote agent binary.
//!
//! The same daemon/proxy code runs inside the desktop app (`voidterm agent ...`); this
//! binary exists so static Linux builds for remote targets do not need the GUI stack.

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0usize;
    if args.get(index).map(String::as_str) == Some("agent") {
        index += 1;
    }
    let Some(command) = args.get(index).map(String::as_str) else {
        eprintln!("usage: voidterm-agent agent <connect|daemon> [--socket PATH]");
        return ExitCode::FAILURE;
    };
    index += 1;
    let mut socket: Option<PathBuf> = None;
    while let Some(arg) = args.get(index) {
        match arg.as_str() {
            "--socket" => {
                index += 1;
                let Some(path) = args.get(index) else {
                    eprintln!("voidterm-agent: --socket needs a path");
                    return ExitCode::FAILURE;
                };
                socket = Some(PathBuf::from(path));
            }
            other => {
                eprintln!("voidterm-agent: unknown argument {other}");
                return ExitCode::FAILURE;
            }
        }
        index += 1;
    }
    let result = match command {
        "connect" => remote::proxy::run_connect(socket),
        "daemon" => remote::daemon::run_cli(socket),
        other => {
            eprintln!("voidterm-agent: unknown command {other}");
            return ExitCode::FAILURE;
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("voidterm-agent {command}: {error}");
            ExitCode::FAILURE
        }
    }
}
