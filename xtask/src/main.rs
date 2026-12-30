//! voidterm build tasks.

#[cfg(feature = "bindgen")]
mod bindings;
mod fetch;
mod icons;
mod lock;
mod package;

use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "xtask", about = "voidterm build tasks")]
struct Cli {
    /// Workspace root; defaults to the checkout this xtask was built from.
    #[arg(long, global = true, value_name = "PATH")]
    workspace: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Download, verify, and unpack the pinned libghostty-vt release; fetch Zig when it is missing
    FetchGhostty,
    /// Regenerate crates/vtsys/src/bindings.rs from the pinned headers
    GenBindings,
    /// Package the release binary, desktop entry, and icon as an RPM
    PackageRpm {
        /// Use an already-built voidterm binary instead of building release
        #[arg(long, value_name = "PATH")]
        binary: Option<PathBuf>,
    },
    /// Package the release binary, desktop entry, and icon as a Debian package
    PackageDeb {
        /// Use an already-built voidterm binary instead of building release
        #[arg(long, value_name = "PATH")]
        binary: Option<PathBuf>,
    },
    /// Package the release binary, desktop entry, and icon as an AppImage
    #[command(name = "package-appimage")]
    PackageAppImage {
        /// Use an already-built voidterm binary instead of building release
        #[arg(long, value_name = "PATH")]
        binary: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let workspace = cli.workspace.unwrap_or_else(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("workspace root")
            .to_path_buf()
    });

    match cli.command {
        Command::FetchGhostty => fetch::run(&workspace),
        Command::PackageRpm { binary } => package::run_rpm(&workspace, binary.as_deref()),
        Command::PackageDeb { binary } => package::run_deb(&workspace, binary.as_deref()),
        Command::PackageAppImage { binary } => package::run_appimage(&workspace, binary.as_deref()),
        Command::GenBindings => {
            #[cfg(feature = "bindgen")]
            {
                bindings::run(&workspace)
            }
            #[cfg(not(feature = "bindgen"))]
            {
                anyhow::bail!(
                    "xtask was built without bindgen; run `cargo run -p xtask --features bindgen -- gen-bindings`"
                )
            }
        }
    }
}

/// `$VOIDTERM_CACHE_DIR`, or `<workspace>/.cache`. Shared with `crates/vtsys/build.rs`.
pub fn cache_dir(workspace: &Path) -> PathBuf {
    std::env::var_os("VOIDTERM_CACHE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace.join(".cache"))
}
