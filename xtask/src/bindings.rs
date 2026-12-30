//! `cargo xtask gen-bindings`: regenerate `crates/vtsys/src/bindings.rs` from the pinned headers.
//!
//! Development-time only: the generated file is committed, so normal builds need neither
//! bindgen nor libclang. Build xtask with `--features bindgen`.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, ensure};

use crate::lock::Lock;

pub fn run(workspace: &Path) -> Result<()> {
    let lock = Lock::load(workspace)?;
    let cache = crate::cache_dir(workspace);
    let source = env::var_os("GHOSTTY_SOURCE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| lock.source_dir(&cache));
    let include = source.join("include");
    let header = include.join("ghostty/vt.h");
    ensure!(
        header.is_file(),
        "{} not found; run `cargo xtask fetch-ghostty` or set GHOSTTY_SOURCE_DIR",
        header.display()
    );

    let bindings = bindgen::Builder::default()
        .header(header.to_string_lossy())
        .clang_arg(format!("-I{}", include.display()))
        // The headers decorate every symbol as dllimport unless this is defined.
        .clang_arg("-DGHOSTTY_STATIC")
        // Only libghostty-vt's own items: the headers pull in libc headers whose macros
        // would otherwise make the committed file depend on the generating host's glibc.
        .allowlist_function("ghostty_.*")
        .allowlist_type("Ghostty.*")
        .allowlist_var("GHOSTTY_.*")
        .layout_tests(true)
        .generate_comments(false)
        .generate()
        .context("bindgen failed; it needs libclang (install clang or set LIBCLANG_PATH)")?;

    let out = workspace.join("crates/vtsys/src/bindings.rs");
    fs::write(&out, bindings.to_string()).with_context(|| format!("writing {}", out.display()))?;

    let status = Command::new(env!("CARGO"))
        .args(["fmt", "--package", "vtsys"])
        .current_dir(workspace)
        .status()
        .context("running cargo fmt")?;
    ensure!(status.success(), "cargo fmt -p vtsys failed");

    println!("wrote {}", out.display());
    Ok(())
}
