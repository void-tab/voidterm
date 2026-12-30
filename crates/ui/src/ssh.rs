//! SSH remotes, phase A: hosts from `~/.ssh/config` and the commands that open them.
//!
//! Authentication, known hosts, `ProxyJump`, and every other SSH behaviour stay in the
//! system `ssh` client. A remote tab is a local [`Pty`](term::Pty) running `ssh -tt`: the
//! first tab for a host creates an OpenSSH `ControlMaster`, and later tabs reuse it with
//! `-S`, so the password/2FA prompt happens once.
//!
//! Phase B (a multiplexing remote agent) will replace the warm-tab command, not this host
//! discovery or the control socket lifecycle.

use std::{
    collections::{HashSet, hash_map::DefaultHasher},
    env, fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
};

/// A host we can open a terminal on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteHost {
    /// The `Host` alias passed to `ssh`; it may name a `~/.ssh/config` entry or a literal
    /// host, but phase A only lists config aliases.
    pub(crate) alias: String,
}

impl RemoteHost {
    pub(crate) fn new(alias: impl Into<String>) -> Self {
        Self {
            alias: alias.into(),
        }
    }
}

/// The SSH config file the hosts come from.
pub(crate) fn config_path() -> PathBuf {
    let mut path = home_dir();
    path.push(".ssh");
    path.push("config");
    path
}

/// The user's home directory, or an empty path when the environment does not name one.
fn home_dir() -> PathBuf {
    env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// Read the top-level `Host` aliases from `~/.ssh/config`.
///
/// Wildcard patterns, negations, `Match` blocks, and `Include`d files are left to OpenSSH;
/// a host from an included file is still reachable by opening it directly once the UI can
/// accept a typed alias. A missing or unreadable config is an empty list, not an error.
pub(crate) fn load_hosts() -> Vec<RemoteHost> {
    let path = config_path();
    match fs::read_to_string(&path) {
        Ok(text) => parse_hosts(&text)
            .into_iter()
            .map(RemoteHost::new)
            .collect(),
        Err(error) => {
            tracing::debug!(%error, path = %path.display(), "ssh: no readable config");
            Vec::new()
        }
    }
}

/// The concrete `Host` aliases in an OpenSSH config.
///
/// A `Host` line may name several aliases. Patterns (`*`, `?`, leading `!`) are skipped:
/// they are not hosts to list. Aliases keep the file's order and duplicates are dropped.
pub(crate) fn parse_hosts(text: &str) -> Vec<String> {
    let mut hosts = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |alias: &str| {
        if alias.is_empty()
            || alias.starts_with('!')
            || alias.starts_with('-')
            || alias.contains('*')
            || alias.contains('?')
        {
            return;
        }
        if seen.insert(alias.to_owned()) {
            hosts.push(alias.to_owned());
        }
    };

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let tokens: Vec<&str> = line
            .split_whitespace()
            .take_while(|token| !token.starts_with('#'))
            .collect();
        let Some(first) = tokens.first().copied() else {
            continue;
        };
        let (keyword, inline) = match first.split_once('=') {
            Some((keyword, value)) => (keyword, Some(value)),
            None => (first, None),
        };
        if !keyword.eq_ignore_ascii_case("host") {
            continue;
        }
        if let Some(alias) = inline {
            add(alias);
        }
        for alias in tokens.into_iter().skip(1) {
            add(alias);
        }
    }
    hosts
}

/// The control socket a host's master uses for this app process.
///
/// The path is per process: two `voidterm` windows never share a master, and an old crashed
/// process's socket cannot be mistaken for a live one. The directory is owner-only; a
/// failure to create it is logged and left for `ssh` to report.
pub(crate) fn control_socket(alias: &str) -> PathBuf {
    let base = runtime_dir();
    if let Err(error) = plugin::install::private_dir(&base) {
        tracing::warn!(%error, path = %base.display(), "ssh: could not create control directory");
    }
    control_socket_in(&base, alias, std::process::id())
}

/// The command for one remote tab.
///
/// `first` creates the `ControlMaster`; after that the socket exists and later tabs only
/// open a muxed channel. `-tt` forces a remote PTY even though the local child's stdio is
/// already a PTY. Keepalive options make a dead connection visible instead of hanging.
pub(crate) fn remote_command(
    program: &str,
    host: &RemoteHost,
    socket: &Path,
    first: bool,
) -> Command {
    let mut command = Command::new(program);
    command.arg("-tt").arg("-S").arg(socket);
    if first {
        command
            .arg("-o")
            .arg("ControlMaster=auto")
            .arg("-o")
            .arg("ControlPersist=600");
    } else {
        command.arg("-o").arg("ControlMaster=no");
    }
    command
        .arg("-o")
        .arg("ServerAliveInterval=15")
        .arg("-o")
        .arg("ServerAliveCountMax=3")
        .arg(&host.alias);
    command
}

/// A private fallback directory with an unpredictable suffix, created once per process so
/// every tab for a host shares the same control master socket.
static FALLBACK_RUNTIME: LazyLock<PathBuf> = LazyLock::new(|| {
    env::temp_dir()
        .join(format!(
            "voidterm-{}-{}",
            std::process::id(),
            ulid::Ulid::generate()
        ))
        .join("ssh")
});

fn runtime_dir() -> PathBuf {
    match env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir).join("voidterm").join("ssh"),
        _ => FALLBACK_RUNTIME.clone(),
    }
}

fn control_socket_in(base: &Path, alias: &str, pid: u32) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    alias.hash(&mut hasher);
    base.join(format!("ssh-{pid}-{:016x}.sock", hasher.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_alias_on_a_host_line() {
        let config = "\
Host web-01 web-01.internal
    HostName $$IP_9V0D4N2Q8X5K$$
    User kali
Host db
    Port 2222
";
        assert_eq!(parse_hosts(config), ["web-01", "web-01.internal", "db"]);
    }

    #[test]
    fn skips_patterns_comments_and_duplicates() {
        let config = "\
# Host ignored
Host *
Host db? web-01
Host !blocked web-01 -oProxyCommand=bad
Host=equal
Host web-01
";
        assert_eq!(parse_hosts(config), ["web-01", "equal"]);
    }

    #[test]
    fn ignores_host_names_in_non_host_lines() {
        let config = "\
HostName example.test
Host web-01 # trailing note
    User name
";
        assert_eq!(parse_hosts(config), ["web-01"]);
    }

    #[test]
    fn first_tab_is_the_control_master_and_later_tabs_are_clients() {
        let host = RemoteHost::new("web-01");
        let socket = Path::new("/run/user/1000/voidterm/ssh/ssh-42-0123456789abcdef.sock");
        let first = remote_command("ssh", &host, socket, true);
        let warm = remote_command("ssh", &host, socket, false);
        let first_args: Vec<String> = first
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let warm_args: Vec<String> = warm
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let socket_arg = socket.to_string_lossy().into_owned();

        assert_eq!(first.get_program().to_str(), Some("ssh"));
        assert_eq!(first_args.last().map(String::as_str), Some("web-01"));
        assert!(
            first_args
                .windows(2)
                .any(|pair| pair == ["-o", "ControlMaster=auto"])
        );
        assert!(
            first_args
                .windows(2)
                .any(|pair| pair == ["-o", "ControlPersist=600"])
        );
        assert!(
            warm_args
                .windows(2)
                .any(|pair| pair == ["-o", "ControlMaster=no"])
        );
        assert!(!warm_args.iter().any(|arg| arg == "ControlPersist=600"));
        assert!(
            first_args
                .windows(2)
                .any(|pair| pair[0] == "-S" && pair[1] == socket_arg)
        );
        assert!(first_args.iter().any(|arg| arg == "-tt"));
    }

    #[test]
    fn socket_names_are_short_stable_and_per_process() {
        let base = Path::new("/run/user/1000/voidterm/ssh");
        let socket = control_socket_in(base, "web-01", 42);
        assert_eq!(socket, control_socket_in(base, "web-01", 42));
        assert_ne!(socket, control_socket_in(base, "web-01", 43));
        assert!(socket.starts_with(base));
        assert!(socket.to_string_lossy().ends_with(".sock"));
        assert!(socket.to_string_lossy().len() < 104);
    }
}
