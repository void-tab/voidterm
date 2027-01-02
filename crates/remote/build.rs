//! Embeds optional static agent builds so a local app can deploy an agent to a remote
//! target it cannot run its own executable on.
//!
//! Drop prebuilt static binaries at `agents/<target-id>/voidterm-agent` (for example
//! `agents/linux-x86_64-musl/voidterm-agent`, built with `cargo build -p remote --bin
//! voidterm-agent --target x86_64-unknown-linux-musl --release`) and they are compiled
//! into the app; without them the client still uploads its own executable when the
//! remote target matches.

use std::{fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=agents");
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let agents = manifest.join("agents");
    let mut entries = Vec::new();
    if let Ok(read) = fs::read_dir(&agents) {
        let mut dirs: Vec<PathBuf> = read
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        dirs.sort();
        for dir in dirs {
            let binary = dir.join("voidterm-agent");
            if !binary.is_file() {
                continue;
            }
            let Some(id) = dir.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            validate_target_id(id);
            entries.push((id.to_owned(), binary));
        }
    }
    let mut generated = String::from(
        "/// Static agent binaries compiled into this build, keyed by remote target id.\n\
         pub const EMBEDDED_AGENTS: &[(&str, &[u8])] = &[\n",
    );
    for (id, path) in &entries {
        generated.push_str(&format!(
            "    ({id:?}, include_bytes!({:?})),\n",
            path.to_string_lossy()
        ));
    }
    generated.push_str("];\n");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("out dir"));
    fs::write(out.join("embedded_agents.rs"), generated).expect("write embedded agents table");
}

fn validate_target_id(id: &str) {
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        panic!("agent target directory name {id:?} must be ASCII letters, digits, '-' or '_'");
    }
}
