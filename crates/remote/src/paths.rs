//! Per-user runtime, state and socket paths, with owner-only permissions.

use std::{
    ffi::OsStr,
    fs, io,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
};

use crate::protocol::PROTOCOL_MAJOR;

/// Create `dir` if needed and tighten it to mode 0700.
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

/// Tighten an existing file to mode 0600.
pub fn tighten_file(path: &Path) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

/// The daemon socket name: `agent-v<major>.sock`, so protocol majors run side by side.
pub fn socket_file_name() -> String {
    format!("agent-v{PROTOCOL_MAJOR}.sock")
}

/// The daemon socket path for an explicit `XDG_RUNTIME_DIR` and `HOME`.
pub fn socket_path_for(runtime_dir: Option<&OsStr>, home: Option<&OsStr>) -> PathBuf {
    if let Some(runtime) = runtime_dir.filter(|dir| !dir.is_empty()) {
        return PathBuf::from(runtime)
            .join("voidterm")
            .join(socket_file_name());
    }
    if let Some(home) = home.filter(|dir| !dir.is_empty()) {
        return PathBuf::from(home)
            .join(".cache/voidterm/run")
            .join(socket_file_name());
    }
    std::env::temp_dir()
        .join(format!("voidterm-{}", std::process::id()))
        .join(socket_file_name())
}

/// The default daemon socket path: `$XDG_RUNTIME_DIR/voidterm/agent-v<major>.sock`,
/// falling back to `$HOME/.cache/voidterm/run/`.
pub fn socket_path() -> PathBuf {
    socket_path_for(
        std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// The daemon log path for an explicit `XDG_STATE_HOME` and `HOME`.
pub fn log_path_for(state_home: Option<&OsStr>, home: Option<&OsStr>) -> PathBuf {
    if let Some(state) = state_home.filter(|dir| !dir.is_empty()) {
        return PathBuf::from(state).join("voidterm/agent.log");
    }
    if let Some(home) = home.filter(|dir| !dir.is_empty()) {
        return PathBuf::from(home).join(".local/state/voidterm/agent.log");
    }
    std::env::temp_dir()
        .join(format!("voidterm-{}", std::process::id()))
        .join("agent.log")
}

/// The default daemon log path: `$XDG_STATE_HOME/voidterm/agent.log`.
pub fn log_path() -> PathBuf {
    log_path_for(
        std::env::var_os("XDG_STATE_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_names_carry_the_protocol_major() {
        let path = socket_path_for(Some(OsStr::new("/run/user/1000")), None);
        assert_eq!(
            path,
            PathBuf::from(format!(
                "/run/user/1000/voidterm/agent-v{PROTOCOL_MAJOR}.sock"
            ))
        );
        let fallback = socket_path_for(None, Some(OsStr::new("/home/me")));
        assert_eq!(
            fallback,
            PathBuf::from(format!(
                "/home/me/.cache/voidterm/run/agent-v{PROTOCOL_MAJOR}.sock"
            ))
        );
    }

    #[test]
    fn log_path_prefers_the_xdg_state_home() {
        assert_eq!(
            log_path_for(Some(OsStr::new("/state")), Some(OsStr::new("/home/me"))),
            PathBuf::from("/state/voidterm/agent.log")
        );
        assert_eq!(
            log_path_for(None, Some(OsStr::new("/home/me"))),
            PathBuf::from("/home/me/.local/state/voidterm/agent.log")
        );
    }

    #[test]
    fn a_private_dir_is_owner_only() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("nested/run");
        ensure_private_dir(&target).expect("dir");
        let mode = fs::metadata(&target).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
}
