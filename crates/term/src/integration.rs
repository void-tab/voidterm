//! Shell integration for local PTYs: OSC 133 semantic prompt markers.
//!
//! A shell that emits OSC 133 makes libghostty's semantic prompt callbacks fire, which
//! gives the island a command's text, its output range, its exit code and the prompt
//! boundaries. The scripts live under the runtime directory and are injected without
//! replacing the user's configuration:
//!
//! - bash: a wrapper `--rcfile` that sources `~/.bashrc` and then the integration;
//!   markers are emitted with `PROMPT_COMMAND` (D and A), `PS1` (B) and a `DEBUG` trap
//!   (C with the command line).
//! - zsh: a wrapper `ZDOTDIR` whose `.zshenv` restores and sources the user's
//!   environment and whose `.zshrc` sources the user's `.zshrc` and then the
//!   integration; markers come from `preexec`/`precmd` hooks and a prompt suffix.
//! - fish: `--init-command` loads the integration after config; `fish_preexec`,
//!   `fish_prompt`, and a wrapped `fish_prompt` function emit the markers.
//!
//! An unknown shell is left alone: the terminal still works, it just has no semantic
//! prompts.

use std::{
    env, fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
};

/// Placeholder replaced with the session's unguessable marker nonce in each script.
const NONCE_PLACEHOLDER: &str = "__VOIDTERM_NONCE__";
/// Environment variable carrying the same nonce so a shell or test can tag its markers.
/// Printed untrusted terminal output cannot expand environment variables.
pub const NONCE_ENV: &str = "VOIDTERM_MARKER_NONCE";

/// The script that defines the bash integration.
const BASH_SCRIPT: &str = r#"# voidterm shell integration for bash (OSC 133 semantic prompts).
__voidterm_osc() {
    printf '\033]133;%s;vt=1;vtn=__VOIDTERM_NONCE__\007' "$1"
}

__voidterm_cwd() {
    local __voidterm_host="${HOSTNAME//[[:cntrl:]]/}"
    local __voidterm_dir="${PWD//[[:cntrl:]]/}"
    printf '\033]7;file://%s%s\a' "$__voidterm_host" "$__voidterm_dir"
}

__voidterm_prompt_command() {
    local __voidterm_status=$?
    __voidterm_osc "D;${__voidterm_status}"
    __voidterm_cwd
    __voidterm_osc A
    __voidterm_at_prompt=1
    return "${__voidterm_status}"
}

__voidterm_debug() {
    local __voidterm_saved=$?
    if [ -n "${__voidterm_at_prompt-}" ]; then
        __voidterm_at_prompt=
        local __voidterm_command="${BASH_COMMAND-}"
        __voidterm_command="${__voidterm_command//$'\a'/}"
        __voidterm_command="${__voidterm_command//$'\e'/}"
        __voidterm_command="${__voidterm_command//$'\n'/ }"
        __voidterm_osc "C;cmdline=${__voidterm_command}"
    fi
    return "${__voidterm_saved}"
}

case "$(declare -p PROMPT_COMMAND 2>/dev/null)" in
    "declare -a"*)
        PROMPT_COMMAND=(__voidterm_prompt_command "${PROMPT_COMMAND[@]}")
        ;;
    *)
        PROMPT_COMMAND="__voidterm_prompt_command${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
        ;;
esac
PS1="${PS1-}\[\e]133;B;vt=1;vtn=__VOIDTERM_NONCE__\a\]"
trap '__voidterm_debug' DEBUG
"#;

/// The script that defines the zsh integration.
const ZSH_SCRIPT: &str = r#"# voidterm shell integration for zsh (OSC 133 semantic prompts).
__voidterm_osc() {
    printf '\033]133;%s;vt=1;vtn=__VOIDTERM_NONCE__\007' "$1"
}

__voidterm_prompt_suffix=$'%{\e]133;B;vt=1;vtn=__VOIDTERM_NONCE__\a%}'

__voidterm_preexec() {
    local __voidterm_command="${1-}"
    __voidterm_command="${__voidterm_command//$'\a'/}"
    __voidterm_command="${__voidterm_command//$'\e'/}"
    __voidterm_command="${__voidterm_command//$'\n'/ }"
    __voidterm_osc "C;cmdline=${__voidterm_command}"
}

__voidterm_cwd() {
    local __voidterm_host="${HOST//[[:cntrl:]]/}"
    local __voidterm_dir="${PWD//[[:cntrl:]]/}"
    printf '\033]7;file://%s%s\a' "$__voidterm_host" "$__voidterm_dir"
}

__voidterm_precmd() {
    local __voidterm_status=$?
    __voidterm_osc "D;${__voidterm_status}"
    __voidterm_cwd
    __voidterm_osc A
    if [[ "${PROMPT-}" != *"${__voidterm_prompt_suffix}" ]]; then
        PROMPT="${PROMPT-}${__voidterm_prompt_suffix}"
    fi
    return "${__voidterm_status}"
}

autoload -Uz add-zsh-hook
add-zsh-hook preexec __voidterm_preexec
add-zsh-hook precmd __voidterm_precmd
PROMPT="${PROMPT-}${__voidterm_prompt_suffix}"
"#;

/// The script that defines the fish integration.
const FISH_SCRIPT: &str = r#"# voidterm shell integration for fish (OSC 133 semantic prompts).
function __voidterm_osc
    printf '\033]133;%s;vt=1;vtn=__VOIDTERM_NONCE__\007' $argv[1]
end

function __voidterm_preexec --on-event fish_preexec
    set -l __voidterm_command (string replace -ra '[\a\e\n]' ' ' -- $argv[1])
    __voidterm_osc "C;cmdline=$__voidterm_command"
end

function __voidterm_cwd
    set -l host (string replace -ra '[[:cntrl:]]' '' -- $hostname)
    set -l dir (string replace -ra '[[:cntrl:]]' '' -- $PWD)
    printf '\033]7;file://%s%s\a' $host $dir
end

function __voidterm_prompt_event --on-event fish_prompt
    __voidterm_osc "D;$status"
    __voidterm_cwd
    __voidterm_osc A
end

if functions -q fish_prompt
    functions -c fish_prompt __voidterm_user_prompt
    function fish_prompt
        __voidterm_user_prompt
        __voidterm_osc B
    end
end
"#;

/// Which shell an executable path names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShellKind {
    Bash,
    Zsh,
    Fish,
}

fn shell_kind(shell: &str) -> Option<ShellKind> {
    match Path::new(shell).file_name()?.to_str()? {
        "bash" => Some(ShellKind::Bash),
        "zsh" => Some(ShellKind::Zsh),
        "fish" => Some(ShellKind::Fish),
        _ => None,
    }
}

/// Add the integration arguments and environment to a local shell spawn.
///
/// Returns the per-session nonce the marker gate must require, or `None` when no
/// randomness is available. The nonce is embedded in the integration scripts and
/// exported as [`NONCE_ENV`] so the shell can tag every marker it emits; a foreground
/// program or printed file cannot guess it.
pub(crate) fn configure(command: &mut Command, shell: &str) -> Option<String> {
    let nonce = session_nonce()?;
    command.env(NONCE_ENV, &nonce);
    if let Some(root) = runtime_root() {
        configure_into_with_nonce(command, shell, &root, &nonce);
    }
    Some(nonce)
}

/// The directory the integration files live in.
///
/// Only the per-user private runtime directory is used. When `XDG_RUNTIME_DIR` is missing
/// or not a private owner-only directory, shell integration is skipped rather than falling
/// back to a predictable `/tmp` path a local attacker could pre-create.
fn runtime_root() -> Option<PathBuf> {
    let base = env::var_os("XDG_RUNTIME_DIR")?;
    let base = PathBuf::from(base);
    if !is_private_owned_dir(&base) {
        return None;
    }
    let dir = base.join("voidterm");
    if !ensure_private_dir(&dir) {
        return None;
    }
    let root = dir.join("shell-integration");
    ensure_private_dir(&root).then_some(root)
}

/// Whether `path` is a real directory owned by this user with no group/other permissions.
fn is_private_owned_dir(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.file_type().is_dir() || meta.uid() != effective_uid() {
        return false;
    }
    meta.permissions().mode() & 0o077 == 0
}

#[allow(unsafe_code)]
fn effective_uid() -> u32 {
    // SAFETY: `geteuid` has no preconditions and fails nowhere.
    unsafe { libc::geteuid() }
}

/// Create `dir` with owner-only permissions, or accept an existing real directory that is
/// owned by this user, tightening it to 0700. Refuses symlinks and other-owner files.
fn ensure_private_dir(dir: &Path) -> bool {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if !meta.file_type().is_dir() || meta.uid() != effective_uid() {
                return false;
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700);
            if let Err(error) = builder.create(dir)
                && error.kind() != io::ErrorKind::AlreadyExists
            {
                return false;
            }
            let Ok(meta) = fs::symlink_metadata(dir) else {
                return false;
            };
            if !meta.file_type().is_dir() || meta.uid() != effective_uid() {
                return false;
            }
        }
        Err(_) => return false,
    }
    if fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).is_err() {
        return false;
    }
    is_private_owned_dir(dir)
}

/// A fresh unguessable nonce for one session, read from the kernel CSPRNG.
fn session_nonce() -> Option<String> {
    use std::io::Read as _;
    let mut bytes = [0u8; 16];
    fs::File::open("/dev/urandom")
        .ok()?
        .read_exact(&mut bytes)
        .ok()?;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut nonce = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        nonce.push(HEX[(byte >> 4) as usize] as char);
        nonce.push(HEX[(byte & 0x0f) as usize] as char);
    }
    Some(nonce)
}

/// Configure `command` using integration files rooted at `root`.
#[cfg(test)]
fn configure_into(command: &mut Command, shell: &str, root: &Path) -> Option<String> {
    let nonce = session_nonce()?;
    configure_into_with_nonce(command, shell, root, &nonce).then_some(nonce)
}

/// Configure `command` with the session's nonce; returns whether the shell is supported
/// and its files are in place.
fn configure_into_with_nonce(command: &mut Command, shell: &str, root: &Path, nonce: &str) -> bool {
    let Some(kind) = shell_kind(shell) else {
        return false;
    };
    if !ensure_private_dir(root) {
        return false;
    }
    let source = match kind {
        ShellKind::Bash => BASH_SCRIPT.replace(NONCE_PLACEHOLDER, nonce),
        ShellKind::Zsh => ZSH_SCRIPT.replace(NONCE_PLACEHOLDER, nonce),
        ShellKind::Fish => FISH_SCRIPT.replace(NONCE_PLACEHOLDER, nonce),
    };
    let script_name = match kind {
        ShellKind::Bash => format!("voidterm-{nonce}.bash"),
        ShellKind::Zsh => format!("voidterm-{nonce}.zsh"),
        ShellKind::Fish => format!("voidterm-{nonce}.fish"),
    };
    let script = root.join(script_name);
    if !write_if_changed(&script, &source) {
        return false;
    }
    match kind {
        ShellKind::Bash => {
            let rc = root.join(format!("bash-{nonce}.rc"));
            let quoted = quote(&script);
            let wrapper = format!(
                "# voidterm shell integration for bash.\n\
                 if [ -f \"$HOME/.bashrc\" ]; then . \"$HOME/.bashrc\"; fi\n\
                 if [ -f {quoted} ]; then . {quoted}; fi\n"
            );
            if !write_if_changed(&rc, &wrapper) {
                return false;
            }
            command.arg("--rcfile").arg(&rc);
        }
        ShellKind::Zsh => {
            let zdotdir = root.join(format!("zdotdir-{nonce}"));
            if !ensure_private_dir(&zdotdir) {
                return false;
            }
            let env_file = zdotdir.join(".zshenv");
            let rc_file = zdotdir.join(".zshrc");
            let quoted_script = quote(&script);
            let quoted_dir = quote(&zdotdir);
            let env_text = format!(
                "# voidterm shell integration for zsh: load the user's environment, then\n\
                 # keep zsh pointed here for the wrapper .zshrc.\n\
                 if [ -n \"${{VOIDTERM_ZDOTDIR+x}}\" ]; then\n\
                     export ZDOTDIR=\"$VOIDTERM_ZDOTDIR\"\n\
                 else\n\
                     unset ZDOTDIR\n\
                 fi\n\
                 if [ -f \"${{ZDOTDIR:-$HOME}}/.zshenv\" ]; then\n\
                     . \"${{ZDOTDIR:-$HOME}}/.zshenv\"\n\
                 fi\n\
                 export VOIDTERM_USER_ZDOTDIR=\"${{ZDOTDIR:-$HOME}}\"\n\
                 unset VOIDTERM_ZDOTDIR\n\
                 export ZDOTDIR={quoted_dir}\n"
            );
            let rc_text = format!(
                "# voidterm shell integration for zsh: restore the user's ZDOTDIR, load the\n\
                 # user's rc, then install the integration.\n\
                 if [ \"${{VOIDTERM_USER_ZDOTDIR:-$HOME}}\" = \"$HOME\" ]; then\n\
                     unset ZDOTDIR\n\
                 else\n\
                     export ZDOTDIR=\"$VOIDTERM_USER_ZDOTDIR\"\n\
                 fi\n\
                 if [ -f \"${{ZDOTDIR:-$HOME}}/.zshrc\" ]; then\n\
                     . \"${{ZDOTDIR:-$HOME}}/.zshrc\"\n\
                 fi\n\
                 unset VOIDTERM_USER_ZDOTDIR\n\
                 if [ -f {quoted_script} ]; then . {quoted_script}; fi\n"
            );
            if !write_if_changed(&env_file, &env_text) || !write_if_changed(&rc_file, &rc_text) {
                return false;
            }
            if let Some(original) = env::var_os("ZDOTDIR") {
                command.env("VOIDTERM_ZDOTDIR", original);
            } else {
                command.env_remove("VOIDTERM_ZDOTDIR");
            }
            command.env("ZDOTDIR", &zdotdir);
        }
        ShellKind::Fish => {
            command
                .arg("--init-command")
                .arg(format!("source {}", fish_quote(&script)));
        }
    }
    true
}

/// Write `text` to `path` when it differs; returns whether the file is in place.
fn write_if_changed(path: &Path, text: &str) -> bool {
    if fs::read_to_string(path).is_ok_and(|current| current == text) {
        return true;
    }
    fsutil::write_atomic(
        path,
        text.as_bytes(),
        &fsutil::AtomicOptions::new().private_file(),
    )
    .is_ok()
}

/// Quote a path for a POSIX shell's single-quoted string.
fn quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

/// Quote a path for fish's single-quoted string.
fn fish_quote(path: &Path) -> String {
    format!(
        "'{}'",
        path.to_string_lossy()
            .replace('\\', "\\\\")
            .replace('\'', "\\'")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn test_root(name: &str) -> PathBuf {
        let root = env::temp_dir().join(format!(
            "voidterm-integration-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn bash_gets_a_wrapper_rcfile_and_keeps_user_config() {
        let root = test_root("bash-config");
        let mut command = Command::new("/bin/bash");
        let nonce = configure_into(&mut command, "/bin/bash", &root).expect("nonce");
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args.first().map(String::as_str), Some("--rcfile"));
        let rc = PathBuf::from(args.get(1).expect("rc path"));
        assert!(rc.starts_with(&root));
        let text = fs::read_to_string(&rc).expect("wrapper rc");
        assert!(
            text.contains(".bashrc"),
            "the wrapper drops the user's rc: {text}"
        );
        assert!(
            text.contains("voidterm"),
            "the wrapper does not load the integration: {text}"
        );
        let script =
            fs::read_to_string(root.join(format!("voidterm-{nonce}.bash"))).expect("script");
        assert!(script.contains("133;B"));
        assert!(script.contains("C;cmdline="));
        assert!(script.contains(&nonce), "script carries the marker nonce");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn zsh_gets_a_wrapper_zdotdir_and_round_trips_an_existing_one() {
        let root = test_root("zsh-config");
        let mut command = Command::new("/bin/zsh");
        let nonce = configure_into(&mut command, "/usr/bin/zsh", &root).expect("nonce");
        let zdotdir = command
            .get_envs()
            .find(|(key, _)| *key == "ZDOTDIR")
            .and_then(|(_, value)| value)
            .map(PathBuf::from)
            .expect("ZDOTDIR");
        assert!(zdotdir.starts_with(&root));
        let env_file = fs::read_to_string(zdotdir.join(".zshenv")).expect(".zshenv");
        let rc_file = fs::read_to_string(zdotdir.join(".zshrc")).expect(".zshrc");
        assert!(env_file.contains("VOIDTERM_ZDOTDIR"), "{env_file}");
        assert!(env_file.contains(".zshenv"), "{env_file}");
        assert!(rc_file.contains(".zshrc"), "{rc_file}");
        assert!(rc_file.contains("voidterm"), "{rc_file}");
        let script =
            fs::read_to_string(root.join(format!("voidterm-{nonce}.zsh"))).expect("script");
        assert!(script.contains("C;cmdline="));
        assert!(script.contains(&nonce), "script carries the marker nonce");
        assert!(script.contains("add-zsh-hook preexec"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn fish_loads_the_integration_after_config() {
        let root = test_root("fish-config");
        let mut command = Command::new("/usr/bin/fish");
        let nonce = configure_into(&mut command, "fish", &root).expect("nonce");
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args.first().map(String::as_str), Some("--init-command"));
        let init = args.get(1).expect("init command");
        assert!(init.starts_with("source '"), "{init}");
        assert!(init.contains("voidterm"), "{init}");
        let script =
            fs::read_to_string(root.join(format!("voidterm-{nonce}.fish"))).expect("script");
        assert!(script.contains("fish_preexec"));
        assert!(script.contains(&nonce), "script carries the marker nonce");
        assert!(script.contains("__voidterm_osc B"));
        let _ = fs::remove_dir_all(&root);
    }

    fn run_shell(name: &str) -> Option<()> {
        let candidates = [
            format!("/bin/{name}"),
            format!("/usr/bin/{name}"),
            format!("/usr/local/bin/{name}"),
        ];
        let program = candidates
            .iter()
            .find(|path| Path::new(path).is_file())?
            .clone();
        let root = test_root(&format!("shell-{name}"));
        let home = root.join("home");
        let _ = fs::create_dir_all(&home);
        // zsh's new-user installer takes over an interactive shell with no .zshrc.
        let _ = fs::write(home.join(".zshrc"), "# voidterm test\n");
        let mut command = Command::new(&program);
        let nonce = configure_into(&mut command, &program, &root).expect("nonce");
        command.env("HOME", &home);
        command.env("XDG_CONFIG_HOME", home.join(".config"));
        command.env("XDG_DATA_HOME", home.join(".local/share"));
        // A shell that inherits a user's ZDOTDIR would source that config in the test.
        if name == "zsh" {
            command.env_remove("VOIDTERM_ZDOTDIR");
        }
        let size = vt::Size::new(80, 24, 0, 0);
        let mut session =
            crate::LocalSession::spawn_command_with_nonce(command, size, 1_000, Some(nonce))
                .ok()?;

        // Wait for the first prompt's input-start marker (OSC 133 B).
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let started = loop {
            let effects = session.pump().ok()?;
            let _ = effects;
            if session
                .capture()
                .markers()
                .iter()
                .any(|marker| marker.kind == crate::MarkerKind::InputStart)
            {
                break true;
            }
            if std::time::Instant::now() >= deadline {
                break false;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        if !started {
            let screen = session
                .terminal()
                .format(vt::Format::Plain)
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .unwrap_or_default();
            panic!("{name}: prompt marker never arrived; screen:\n{screen}");
        }

        // Run a command and collect its semantic-prompt effects.
        session
            .write_raw(b"printf 'VT_MARKER\\n'\r")
            .expect("write command");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut started_text = None;
        let mut exit_code = None;
        while started_text.is_none() || exit_code.is_none() {
            let effects = session.pump().expect("pump");
            for effect in effects {
                match effect {
                    vt::Effect::CommandStarted { text } => {
                        if !text.is_empty() {
                            started_text = Some(text);
                        }
                    }
                    vt::Effect::CommandFinished { exit_code: code } => {
                        exit_code = Some(code);
                    }
                    _ => {}
                }
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let text = started_text.unwrap_or_else(|| panic!("{name}: no command text"));
        assert!(
            text.contains("printf") && text.contains("VT_MARKER"),
            "{name}: command text was {text:?}"
        );
        assert_eq!(exit_code, Some(Some(0)), "{name}: exit code");
        let range = session
            .capture()
            .last_command()
            .unwrap_or_else(|| panic!("{name}: no command range"));
        let output = session
            .capture()
            .range(range.start, range.end)
            .expect("output range");
        assert!(
            String::from_utf8_lossy(output).contains("VT_MARKER"),
            "{name}: output was {:?}",
            String::from_utf8_lossy(output)
        );

        session.kill();
        let _ = fs::remove_dir_all(&root);
        Some(())
    }

    #[test]
    fn bash_emits_semantic_prompt_markers() {
        let _ = run_shell("bash");
    }

    #[test]
    fn zsh_emits_semantic_prompt_markers() {
        let _ = run_shell("zsh");
    }

    #[test]
    fn fish_emits_semantic_prompt_markers() {
        let _ = run_shell("fish");
    }

    #[test]
    fn an_unknown_shell_is_left_alone() {
        let root = test_root("unknown-shell");
        let mut command = Command::new("/bin/sh");
        assert!(configure_into(&mut command, "/bin/sh", &root).is_none());
        assert_eq!(command.get_args().count(), 0);
        assert_eq!(command.get_envs().count(), 0);
    }
}
