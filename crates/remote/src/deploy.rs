//! Agent deployment: probe the remote target, choose a matching agent binary, upload it
//! by content hash and exec the stdio proxy.
//!
//! Static agent builds compiled into this app (or dropped next to it) serve targets the
//! local executable cannot run on; otherwise the local executable is uploaded only when
//! its OS, architecture and libc family match the remote host.

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

include!(concat!(env!("OUT_DIR"), "/embedded_agents.rs"));

/// How long the remote shell has to say whether the agent binary is cached.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// The target ids a bundled static agent may carry, for build/packaging validation.
pub const SUPPORTED_STATIC_TARGETS: &[&str] = &["linux-x86_64-musl", "linux-aarch64-musl"];

/// The remote host's platform as the target probe reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteTarget {
    /// Lowercase OS name from `uname -s` (`linux`, `darwin`, ...).
    pub os: String,
    /// Normalized machine name (`x86_64`, `aarch64`, or the raw lowercase name).
    pub arch: String,
    /// `musl`, `glibc`, or `unknown`.
    pub libc: String,
}

impl RemoteTarget {
    /// Parse the three lines the probe command prints.
    pub fn parse_probe(output: &str) -> Result<Self, String> {
        let mut lines = output.lines();
        let os = lines.next().unwrap_or("").trim().to_ascii_lowercase();
        let arch = normalize_arch(lines.next().unwrap_or("").trim());
        let libc = normalize_libc(lines.next().unwrap_or("").trim());
        if os.is_empty() || arch.is_empty() {
            return Err("could not read the remote platform".to_owned());
        }
        Ok(Self { os, arch, libc })
    }

    /// The canonical target id.
    pub fn target_id(&self) -> String {
        format!("{}-{}-{}", self.os, self.arch, self.libc)
    }
}

/// The local executable's platform, for the "upload ourselves" fallback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalPlatform {
    pub os: String,
    pub arch: String,
    pub libc: String,
}

impl LocalPlatform {
    pub fn current() -> Self {
        let libc = if cfg!(target_env = "musl") {
            "musl"
        } else if cfg!(target_env = "gnu") {
            "glibc"
        } else {
            "unknown"
        };
        Self {
            os: std::env::consts::OS.to_ascii_lowercase(),
            arch: normalize_arch(std::env::consts::ARCH),
            libc: libc.to_owned(),
        }
    }
}

fn normalize_arch(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "amd64" | "x86_64" => "x86_64".to_owned(),
        "arm64" | "aarch64" => "aarch64".to_owned(),
        other => other.to_owned(),
    }
}

fn normalize_libc(raw: &str) -> String {
    let raw = raw.trim().to_ascii_lowercase();
    if raw.contains("musl") {
        "musl".to_owned()
    } else if raw.contains("gnu") || raw.contains("glibc") {
        "glibc".to_owned()
    } else {
        "unknown".to_owned()
    }
}

/// The shell snippet that prints the remote OS, machine and libc family.
pub const TARGET_PROBE_COMMAND: &str = "printf '%s\\n' \"$(uname -s 2>/dev/null || echo unknown)\" \"$(uname -m 2>/dev/null || echo unknown)\"; \
if [ -e /lib/ld-musl-x86_64.so.1 ] || [ -e /lib/ld-musl-aarch64.so.1 ] || ldd --version 2>&1 | head -n 1 | grep -qi musl; then echo musl; \
elif ldd --version >/dev/null 2>&1; then echo glibc; else echo unknown; fi";

/// The agent binary chosen for a remote target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentBinary {
    /// A static binary bundled at compile time under `agents/<target>/voidterm-agent`.
    Embedded { target: String, bytes: Vec<u8> },
    /// The local executable, uploaded when it can run on the remote host.
    LocalExe { bytes: Vec<u8> },
}

impl AgentBinary {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Embedded { bytes, .. } | Self::LocalExe { bytes } => bytes,
        }
    }
}

/// FNV-1a, the stable content name of an uploaded agent binary.
pub fn content_hash(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The remote shell command: upload the binary when its content hash is missing, then
/// exec the stdio proxy, which attaches to (or starts) the host's persistent daemon.
pub fn agent_upload_command(hash: u64, len: usize) -> String {
    format!(
        "d=\"${{XDG_CACHE_HOME:-$HOME/.cache}}/voidterm/agents\"; \
         f=\"$d/agent-{hash:016x}\"; \
         if [ ! -x \"$f\" ]; then mkdir -p \"$d\" && chmod 700 \"$d\" || exit 1; echo UPLOAD >&2; \
         head -c {len} > \"$f.tmp\" && chmod 700 \"$f.tmp\" && mv \"$f.tmp\" \"$f\" || exit 1; \
         else echo READY >&2; fi; \
         exec \"$f\" agent connect"
    )
}

/// The `ssh` command line arguments for one non-interactive channel through the
/// OpenSSH control master. The remote command is one shell string, as OpenSSH expects.
fn ssh_command(
    program: &str,
    host: &str,
    socket: &Path,
    extra_args: &[String],
    command: &str,
) -> Command {
    let mut process = Command::new(program);
    process.arg("-T").args(extra_args);
    process
        .arg("-S")
        .arg(socket)
        .arg("-o")
        .arg("ControlMaster=no")
        .arg("-o")
        .arg("ServerAliveInterval=15")
        .arg("-o")
        .arg("ServerAliveCountMax=3")
        .arg("-o")
        .arg("ConnectTimeout=10")
        .arg(host)
        .arg(command);
    process
}

/// Ask the remote host for its platform over its control master.
pub fn probe_target(
    program: &str,
    host: &str,
    socket: &Path,
    extra_args: &[String],
) -> Result<RemoteTarget, String> {
    let output = ssh_command(program, host, socket, extra_args, TARGET_PROBE_COMMAND)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("could not run {program}: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        return Err(if stderr.is_empty() {
            "the remote host did not answer the platform probe".to_owned()
        } else {
            format!("the remote host did not answer the platform probe: {stderr}")
        });
    }
    RemoteTarget::parse_probe(&String::from_utf8_lossy(&output.stdout))
}

/// Select a binary for `target`.
///
/// Embedded static builds win; the local executable is the fallback when its platform
/// matches the remote host.
pub fn select_agent(target: &RemoteTarget, local_exe: &Path) -> Result<AgentBinary, String> {
    select_agent_with(
        target,
        local_exe,
        &LocalPlatform::current(),
        EMBEDDED_AGENTS,
    )
}

/// [`select_agent`] with an explicit local platform and bundled table, for tests.
pub fn select_agent_with(
    target: &RemoteTarget,
    local_exe: &Path,
    local: &LocalPlatform,
    embedded: &[(&str, &[u8])],
) -> Result<AgentBinary, String> {
    if target.os == "linux"
        && let Some((id, bytes)) = find_embedded(target, embedded)
    {
        return Ok(AgentBinary::Embedded {
            target: id.to_owned(),
            bytes: bytes.to_vec(),
        });
    }
    let local_matches = target.os == local.os
        && target.arch == local.arch
        && (local.libc == "musl" || target.libc == local.libc);
    if local_matches {
        let bytes = fs::read(local_exe).map_err(|error| {
            format!(
                "could not read the local executable {}: {error}",
                local_exe.display()
            )
        })?;
        return Ok(AgentBinary::LocalExe { bytes });
    }
    Err(format!(
        "remote host does not support the voidterm agent (target {})",
        target.target_id()
    ))
}

/// Look for an exact static build, then a musl static build for the same OS/architecture.
fn find_embedded<'a>(
    target: &RemoteTarget,
    embedded: &'a [(&'a str, &'a [u8])],
) -> Option<(&'a str, &'a [u8])> {
    let exact = target.target_id();
    let mut candidates = vec![exact];
    if target.libc != "musl" {
        candidates.push(format!("linux-{}-musl", target.arch));
    }
    for candidate in candidates {
        if let Some((id, bytes)) = embedded.iter().find(|(id, _)| *id == candidate) {
            return Some((*id, *bytes));
        }
    }
    None
}

/// One live transport to a remote daemon: the proxy's stdio pipes and the `ssh` child.
pub struct Transport {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub child: Option<Child>,
    /// Ends the transport's underlying socket (used for direct Unix socket
    /// connections); SSH transports end by dropping the child instead.
    pub shutdown: Option<Box<dyn Fn() + Send + Sync>>,
}

/// Starts (and restarts) the SSH stdio proxy for one host with a chosen agent binary.
pub struct SshTransport {
    program: String,
    host: String,
    socket: PathBuf,
    extra_args: Vec<String>,
    binary: AgentBinary,
    hash: u64,
}

impl SshTransport {
    pub fn new(
        program: &str,
        host: &str,
        socket: &Path,
        extra_args: &[String],
        binary: AgentBinary,
    ) -> Self {
        let hash = content_hash(binary.bytes());
        Self {
            program: program.to_owned(),
            host: host.to_owned(),
            socket: socket.to_path_buf(),
            extra_args: extra_args.to_vec(),
            binary,
            hash,
        }
    }

    /// The agent binary this transport uploads.
    pub fn binary(&self) -> &AgentBinary {
        &self.binary
    }

    /// Spawn one `ssh -T` proxy child, upload the agent when the host's cache is missing,
    /// and hand back its stdio pipes.
    pub fn start(&self) -> Result<Transport, String> {
        let bytes = self.binary.bytes();
        let command = agent_upload_command(self.hash, bytes.len());
        let mut child = ssh_command(
            &self.program,
            &self.host,
            &self.socket,
            &self.extra_args,
            &command,
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not run {}: {error}", self.program))?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "no agent stdin".to_owned())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "no agent stdout".to_owned())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "no agent stderr".to_owned())?;

        // The remote script says READY or UPLOAD on stderr once it has decided.
        let (marker_tx, marker_rx) = mpsc::channel::<Option<String>>();
        thread::Builder::new()
            .name("remote-agent-stderr".to_owned())
            .spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    let trimmed = line.trim();
                    if matches!(trimmed, "READY" | "UPLOAD") {
                        let _ = marker_tx.send(Some(trimmed.to_owned()));
                    } else if !trimmed.is_empty() {
                        tracing::debug!(line = %trimmed, "remote agent: stderr");
                    }
                }
                let _ = marker_tx.send(None);
            })
            .map_err(|error| error.to_string())?;
        let marker = match marker_rx.recv_timeout(HANDSHAKE_TIMEOUT) {
            Ok(Some(marker)) => marker,
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("the remote agent did not answer".to_owned());
            }
        };
        if marker == "UPLOAD"
            && let Err(error) = stdin.write_all(bytes).and_then(|()| stdin.flush())
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("could not upload the agent: {error}"));
        }
        Ok(Transport {
            reader: Box::new(stdout),
            writer: Box::new(stdin),
            child: Some(child),
            shutdown: None,
        })
    }
}

/// Read the daemon's `HELLO` frame from a freshly opened connection, validating the
/// protocol major.
pub fn expect_hello(reader: &mut impl Read) -> Result<crate::protocol::Hello, String> {
    let frame = crate::protocol::read_frame(reader)
        .map_err(|error| format!("the remote agent did not start: {error}"))?
        .ok_or_else(|| "the remote agent did not start".to_owned())?;
    if frame.kind != crate::protocol::HELLO {
        return Err("the remote agent did not start (no HELLO)".to_owned());
    }
    let hello = crate::protocol::Hello::decode(&frame.payload)
        .map_err(|error| format!("bad HELLO from the remote agent: {error}"))?;
    if hello.major != crate::protocol::PROTOCOL_MAJOR {
        return Err(format!(
            "the remote agent speaks protocol major {}, expected {}",
            hello.major,
            crate::protocol::PROTOCOL_MAJOR
        ));
    }
    Ok(hello)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_command_inserts_validated_args_before_the_control_socket() {
        let command = ssh_command(
            "ssh",
            "build.example.test",
            Path::new("/tmp/control.sock"),
            &[
                "-l".to_owned(),
                "deploy".to_owned(),
                "-p".to_owned(),
                "2222".to_owned(),
            ],
            "echo ready",
        );
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            &args[..7],
            [
                "-T",
                "-l",
                "deploy",
                "-p",
                "2222",
                "-S",
                "/tmp/control.sock"
            ]
        );
        assert_eq!(args.last().map(String::as_str), Some("echo ready"));
        assert_eq!(args[args.len() - 2], "build.example.test");
    }

    #[test]
    fn the_remote_command_uploads_by_hash_and_execs_the_proxy() {
        let hash = content_hash(b"abc");
        let command = agent_upload_command(hash, 42);
        assert!(command.contains(&format!("agent-{hash:016x}")));
        assert!(command.contains("head -c 42"));
        assert!(command.contains("echo UPLOAD >&2"));
        assert!(command.contains("chmod 700"));
        assert!(command.contains("exec \"$f\" agent connect"));
        assert!(command.contains("mkdir -p \"$d\""));
    }

    #[test]
    fn parses_the_probe_and_normalizes_names() {
        let target = RemoteTarget::parse_probe("Linux\narm64\nmusl\n").expect("target");
        assert_eq!(target.os, "linux");
        assert_eq!(target.arch, "aarch64");
        assert_eq!(target.libc, "musl");
        assert_eq!(target.target_id(), "linux-aarch64-musl");
        let target = RemoteTarget::parse_probe("Linux\nx86_64\nglibc\n").expect("target");
        assert_eq!(target.target_id(), "linux-x86_64-glibc");
        assert!(RemoteTarget::parse_probe("").is_err());
    }

    #[test]
    fn embedded_static_agent_wins_for_its_target() {
        let target = RemoteTarget {
            os: "linux".into(),
            arch: "aarch64".into(),
            libc: "glibc".into(),
        };
        let local = LocalPlatform {
            os: "linux".into(),
            arch: "x86_64".into(),
            libc: "glibc".into(),
        };
        let embedded: &[(&str, &[u8])] = &[("linux-aarch64-musl", b"static-agent")];
        let selected = select_agent_with(&target, Path::new("/nonexistent"), &local, embedded)
            .expect("select");
        assert_eq!(
            selected,
            AgentBinary::Embedded {
                target: "linux-aarch64-musl".into(),
                bytes: b"static-agent".to_vec(),
            }
        );
    }

    #[test]
    fn local_executable_is_only_used_when_its_platform_matches() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("voidterm");
        fs::write(&exe, b"local-executable").expect("exe");
        let local = LocalPlatform {
            os: "linux".into(),
            arch: "x86_64".into(),
            libc: "glibc".into(),
        };
        let glibc_target = RemoteTarget {
            os: "linux".into(),
            arch: "x86_64".into(),
            libc: "glibc".into(),
        };
        let selected = select_agent_with(&glibc_target, &exe, &local, &[]).expect("same target");
        assert_eq!(
            selected,
            AgentBinary::LocalExe {
                bytes: b"local-executable".to_vec()
            }
        );
        let musl_target = RemoteTarget {
            os: "linux".into(),
            arch: "x86_64".into(),
            libc: "musl".into(),
        };
        assert!(select_agent_with(&musl_target, &exe, &local, &[]).is_err());
        let arm_target = RemoteTarget {
            os: "linux".into(),
            arch: "aarch64".into(),
            libc: "glibc".into(),
        };
        assert!(select_agent_with(&arm_target, &exe, &local, &[]).is_err());
        let darwin_target = RemoteTarget {
            os: "darwin".into(),
            arch: "x86_64".into(),
            libc: "unknown".into(),
        };
        assert!(select_agent_with(&darwin_target, &exe, &local, &[]).is_err());
    }

    #[test]
    fn a_static_musl_local_build_serves_glibc_and_musl_hosts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("voidterm");
        fs::write(&exe, b"musl-exe").expect("exe");
        let local = LocalPlatform {
            os: "linux".into(),
            arch: "x86_64".into(),
            libc: "musl".into(),
        };
        let target = RemoteTarget {
            os: "linux".into(),
            arch: "x86_64".into(),
            libc: "glibc".into(),
        };
        assert!(matches!(
            select_agent_with(&target, &exe, &local, &[]),
            Ok(AgentBinary::LocalExe { .. })
        ));
    }
}
