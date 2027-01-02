//! `voidterm`: terminal emulator with Markdown notes, captures, automation, and plugins.

mod control;
mod export;
mod plugin;
mod vt_render;

use std::{path::PathBuf, process::ExitCode, time::Instant};

use clap::{Parser, Subcommand};

use crate::export::{Figures, ReportFormat};
use crate::vt_render::OutputFormat;

#[derive(Parser)]
#[command(
    name = "voidterm",
    version,
    about = "Terminal emulator with Markdown notes, captures, automation, and plugins"
)]
struct Cli {
    /// Project folder to open; omit it to start on the project picker
    #[arg(value_name = "PATH")]
    path: Option<PathBuf>,
    /// Open the project with a named layout from `.voidterm/layouts/`
    #[arg(long, value_name = "NAME")]
    layout: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Headless terminal-emulation tools
    Vt {
        #[command(subcommand)]
        command: VtCommand,
    },
    /// Plugin package management
    Plugin {
        #[command(subcommand)]
        command: PluginCommand,
    },
    /// List the running app's terminal sessions
    Sessions {
        /// Print the result as JSON
        #[arg(long)]
        json: bool,
    },
    /// Run a command line in a terminal session
    Run {
        /// Session id from `voidterm sessions`; defaults to the focused terminal
        #[arg(long)]
        session: Option<String>,
        /// The command line to run
        #[arg(
            value_name = "COMMAND",
            required = true,
            trailing_var_arg = true,
            allow_hyphen_values = true
        )]
        command: Vec<String>,
    },
    /// Print the last finished command of a terminal session
    Last {
        /// Session id from `voidterm sessions`; defaults to the focused terminal
        #[arg(long)]
        session: Option<String>,
        /// Print the whole result as JSON
        #[arg(long)]
        json: bool,
    },
    /// Remote terminal agent daemon and stdio proxy (used by SSH sessions)
    #[command(hide = true)]
    Agent {
        #[command(subcommand)]
        command: AgentCommand,
    },
    /// Append text to a note in the running app
    Note {
        /// Note space name; defaults to the active note
        #[arg(long)]
        space: Option<String>,
        /// Print the result as JSON
        #[arg(long)]
        json: bool,
        /// The Markdown text to append
        #[arg(
            value_name = "TEXT",
            required = true,
            trailing_var_arg = true,
            allow_hyphen_values = true
        )]
        text: Vec<String>,
    },
    /// Export the project's notes as Markdown
    Export {
        /// Project directory to export
        #[arg(long, value_name = "DIR")]
        project: PathBuf,
        /// The export format; Markdown is the only one
        #[arg(long, value_enum, default_value_t = ReportFormat::Md)]
        format: ReportFormat,
        /// Where the Markdown goes; `-` writes to stdout
        #[arg(long, value_name = "FILE", default_value = "voidterm-export.md")]
        out: PathBuf,
        /// Which code blocks get a figure
        #[arg(long, value_enum, default_value_t = Figures::Captures)]
        figures: Figures,
        /// The cols the figures are drawn at
        #[arg(long, default_value_t = 80)]
        cols: u16,
    },
}

#[derive(Subcommand)]
enum AgentCommand {
    /// Attach stdio to the host's agent daemon, starting it when missing
    Connect {
        /// Daemon socket path; defaults to the per-user runtime path
        #[arg(long, value_name = "PATH")]
        socket: Option<PathBuf>,
    },
    /// Run the persistent agent daemon
    Daemon {
        /// Daemon socket path; defaults to the per-user runtime path
        #[arg(long, value_name = "PATH")]
        socket: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum PluginCommand {
    /// List discovered global and project plugins
    List,
    /// Validate a plugin directory without installing it
    Validate {
        /// Plugin directory containing plugin.toml
        dir: PathBuf,
    },
    /// Copy a validated package into the global plugin directory
    Install {
        /// Plugin directory containing plugin.toml
        dir: PathBuf,
    },
    /// Remove an installed global plugin
    Remove {
        /// Plugin id from plugin.toml
        id: String,
        /// Also delete the plugin's data directory
        #[arg(long)]
        purge_data: bool,
    },
}

#[derive(Subcommand)]
enum VtCommand {
    /// Feed raw terminal bytes through the terminal core and print the resulting screen
    Render {
        /// File of raw terminal bytes, for example an ANSI capture; `-` reads standard input
        file: PathBuf,
        /// Grid width in cells
        #[arg(long, default_value_t = 80)]
        cols: u16,
        /// Grid height in cells
        #[arg(long, default_value_t = 24)]
        rows: u16,
        /// What to print
        #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },
}

fn main() -> ExitCode {
    // The clock the window's startup is measured against.
    let started = Instant::now();
    let cli = Cli::parse();
    match cli.command {
        // Bare `voidterm` opens the current directory in terminal mode.
        None => {
            let launch = match ui::launch(cli.path.as_deref()) {
                Ok(launch) => launch.with_layout(cli.layout.clone()),
                Err(error) => {
                    eprintln!("voidterm: {error}");
                    return ExitCode::FAILURE;
                }
            };
            ui::run(launch, started);
            ExitCode::SUCCESS
        }
        Some(Command::Agent { command }) => {
            let result = match command {
                AgentCommand::Connect { socket } => ::remote::proxy::run_connect(socket),
                AgentCommand::Daemon { socket } => ::remote::daemon::run_cli(socket),
            };
            match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("voidterm agent: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some(Command::Sessions { json }) => control::sessions(json),
        Some(Command::Run { session, command }) => control::run(session.as_deref(), &command),
        Some(Command::Last { session, json }) => control::last(session.as_deref(), json),
        Some(Command::Note { space, json, text }) => control::note(space.as_deref(), &text, json),
        Some(Command::Plugin { command }) => plugin::run(command),
        Some(Command::Export {
            project,
            format,
            out,
            figures,
            cols,
        }) => {
            // Markdown is the only format there is; the flag says so out loud.
            let _ = format;
            export::run(export::Args {
                project,
                out,
                figures,
                cols,
            })
        }
        Some(Command::Vt { command }) => match command {
            VtCommand::Render {
                file,
                cols,
                rows,
                format,
            } => vt_render::run(vt_render::Args {
                file,
                cols,
                rows,
                format,
            }),
        },
    }
}
