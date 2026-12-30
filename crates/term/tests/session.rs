//! Integration tests against a real `/bin/sh` on a real PTY: no mocks, no sleeps that
//! decide anything — every wait polls with a deadline.

use std::{
    process::Command,
    thread,
    time::{Duration, Instant},
};

use term::{Capture, LocalSession, PreparedSession};
use vt::{
    Format, Size,
    key::{Key, KeyEvent},
};

const SHELL: &str = "/bin/sh";
const TIMEOUT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(5);

fn enter() -> KeyEvent {
    let mut event = KeyEvent::new().expect("key event");
    event.set_key(Key::ENTER).expect("enter key");
    event
}

fn screen(session: &LocalSession) -> String {
    let bytes = session
        .terminal()
        .format(Format::Plain)
        .expect("format terminal");
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Pump until `done` holds, failing the test after [`TIMEOUT`].
fn pump_until(session: &mut LocalSession, what: &str, mut done: impl FnMut(&LocalSession) -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        session.pump().expect("pump");
        if done(session) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}; screen was:\n{}",
            screen(session)
        );
        thread::sleep(POLL);
    }
}

#[test]
fn a_prepared_session_attaches_and_runs() {
    let size = Size::new(80, 24, 0, 0);
    let prepared = PreparedSession::spawn_in_env(SHELL, None, &[], size, 1_000).expect("spawn");
    let mut session = prepared.attach().expect("attach");
    assert_eq!(session.size(), size);
    session.paste("printf 'pre''pared\\n'").expect("paste text");
    session.key(&enter()).expect("press enter");
    pump_until(&mut session, "prepared on screen", |session| {
        screen(session).contains("prepared")
    });
    session.kill();
}

#[test]
fn types_input_and_reads_output() {
    let size = Size::new(80, 24, 0, 0);
    let mut session = LocalSession::spawn(SHELL, size, 1_000).expect("spawn shell");
    assert_eq!(session.size(), size);

    // The command line on screen contains `hel''lo`, so seeing `hello` proves the shell
    // ran the command rather than merely echoing the typed characters.
    session.paste("printf 'hel''lo\\n'").expect("paste text");
    session.key(&enter()).expect("press enter");

    pump_until(&mut session, "hello on screen", |session| {
        screen(session).contains("hello")
    });
    session.kill();
}

#[test]
fn pty_environment_advertises_voidterm_and_inline_kitty_graphics() {
    let mut command = Command::new("/bin/sh");
    command.args([
        "-c",
        "printf 'TERM=%s\\nPROGRAM=%s\\nMARK=%s\\nIMAGE=%s\\nFILES=%s\\nPLACEHOLDERS=%s\\n' \"$TERM\" \"$TERM_PROGRAM\" \"$VOIDTERM\" \"$PI_FORCE_IMAGE_PROTOCOL\" \"$PI_NO_KITTY_FILES\" \"$PI_KITTY_PLACEHOLDERS\"",
    ]);
    let mut session =
        LocalSession::spawn_command(command, Size::new(120, 24, 0, 0), 100).expect("spawn command");
    pump_until(&mut session, "the environment report", |session| {
        screen(session).contains("FILES=1")
    });
    let report = screen(&session);
    for expected in [
        "TERM=xterm-256color",
        "PROGRAM=voidterm",
        "MARK=1",
        "IMAGE=kitty",
        "FILES=1",
        "PLACEHOLDERS=1",
    ] {
        assert!(report.contains(expected), "missing {expected}: {report}");
    }
    session.kill();
}

#[test]
fn osc_133_markers_without_the_session_nonce_are_not_shell_commands() {
    use std::os::unix::fs::PermissionsExt as _;

    let root = std::env::temp_dir().join(format!("voidterm-marker-gate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("test dir");
    let child = root.join("agent.sh");
    std::fs::write(
        &child,
        "#!/bin/bash\n\
         printf '\\033]133;A\\007\\033]133;B\\007agent-output\\033]133;C\\007\\033]133;D;0\\007'\n\
         sleep 0.2\n",
    )
    .expect("child script");
    std::fs::set_permissions(&child, std::fs::Permissions::from_mode(0o755))
        .expect("child executable");
    let shell = root.join("shell.sh");
    std::fs::write(
        &shell,
        format!(
            "#!/bin/bash\n\
             set -m\n\
             printf '\\033]133;C;cmdline=run-agent;vt=1\\007'\n\
             {}\n\
             printf '\\033]133;D;0;vt=1\\007'\n\
             printf 'done\\n'\n\
             sleep 0.4\n",
            child.display()
        ),
    )
    .expect("shell script");
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755))
        .expect("shell executable");

    let mut session =
        LocalSession::spawn_command(Command::new(&shell), Size::new(80, 24, 0, 0), 1_000)
            .expect("spawn script");
    pump_until(&mut session, "the agent output", |session| {
        screen(session).contains("agent-output")
    });
    pump_until(&mut session, "the script to finish", |session| {
        screen(session).contains("done")
    });
    // Neither the foreground program's markers nor the shell script's static `;vt=1`
    // tags carry this session's nonce, so none of them reach the capture.
    assert!(
        session.capture().markers().is_empty(),
        "forged static-tagged markers leaked into the capture"
    );

    session.kill();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn unsafe_env_overrides_from_a_project_are_dropped() {
    for key in [
        "HOME",
        "ZDOTDIR",
        "BASH_ENV",
        "ENV",
        "PROMPT_COMMAND",
        "PS1",
        "SHELLOPTS",
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "LD_AUDIT",
    ] {
        assert!(term::is_unsafe_env_key(key), "{key} must be filtered");
    }
    assert!(!term::is_unsafe_env_key("START_ENV"));

    let root = std::env::temp_dir().join(format!("voidterm-env-filter-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("test dir");
    let marker = root.join("pwned");
    std::fs::write(
        root.join(".bashrc"),
        format!("touch {}\n", marker.display()),
    )
    .expect("bashrc");

    let mut session = LocalSession::spawn_in_env(
        "/bin/bash",
        Some(&root),
        &[("HOME".to_owned(), ".".to_owned())],
        Size::new(80, 24, 0, 0),
        1_000,
    )
    .expect("spawn bash");
    let deadline = Instant::now() + Duration::from_millis(600);
    while Instant::now() < deadline {
        let _ = session.pump();
        thread::sleep(POLL);
    }
    assert!(
        !marker.exists(),
        "HOME override made the shell execute the repository .bashrc"
    );
    session.kill();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn spawn_command_runs_the_configured_program() {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "printf 'command-spawned\\n'"]);
    let mut session =
        LocalSession::spawn_command(command, Size::new(80, 24, 0, 0), 100).expect("spawn command");

    pump_until(&mut session, "the command's output", |session| {
        screen(session).contains("command-spawned")
    });
    session.kill();
}

#[test]
fn resize_reaches_the_terminal_and_the_shell() {
    let mut session =
        LocalSession::spawn(SHELL, Size::new(80, 24, 0, 0), 1_000).expect("spawn shell");

    let size = Size::new(100, 30, 0, 0);
    session.resize(size).expect("resize");
    assert_eq!(session.terminal().size(), size);
    assert_eq!(session.size(), size);

    // `stty size` asks the kernel, which is the PTY side of the resize.
    session.write_raw(b"stty size\n").expect("write command");
    pump_until(&mut session, "stty size output", |session| {
        screen(session).contains("30 100")
    });
    session.kill();
}

#[test]
fn foreground_name_follows_the_foreground_process() {
    let mut session =
        LocalSession::spawn(SHELL, Size::new(80, 24, 0, 0), 1_000).expect("spawn shell");

    // The shell itself is the foreground group until it starts a job.
    pump_until(&mut session, "the shell's process name", |session| {
        session.foreground_name().is_some()
    });
    let shell_name = session.foreground_name().expect("shell name");

    session.write_raw(b"sleep 1\n").expect("write sleep");
    pump_until(&mut session, "sleep in the foreground group", |session| {
        session.foreground_name().as_deref() == Some("sleep")
    });

    // The shell takes the terminal back when its foreground job exits.
    pump_until(
        &mut session,
        "the shell back in the foreground group",
        |session| session.foreground_name().as_deref() == Some(shell_name.as_str()),
    );
    session.kill();
}

#[test]
fn exit_closes_the_session_and_reports_status() {
    let mut session =
        LocalSession::spawn(SHELL, Size::new(80, 24, 0, 0), 1_000).expect("spawn shell");
    session.write_raw(b"exit 0\n").expect("write exit");

    pump_until(&mut session, "the session to close", |session| {
        session.closed()
    });

    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(status) = session.exit_status() {
            assert!(status.success(), "unexpected exit status {status}");
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the exit status"
        );
        session.pump().expect("pump");
        thread::sleep(POLL);
    }
}

#[test]
fn kill_terminates_a_running_child() {
    let mut session =
        LocalSession::spawn(SHELL, Size::new(80, 24, 0, 0), 1_000).expect("spawn shell");
    session.write_raw(b"sleep 5\n").expect("write sleep");

    // The echo proves the shell consumed the line and `sleep` is running.
    pump_until(&mut session, "the sleep command line", |session| {
        screen(session).contains("sleep 5")
    });

    session.kill();

    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(status) = session.exit_status() {
            assert!(!status.success(), "the shell was not killed: {status}");
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the killed shell"
        );
        thread::sleep(POLL);
    }
}

#[test]
fn drop_is_bounded_while_the_child_floods() {
    let mut session =
        LocalSession::spawn(SHELL, Size::new(80, 24, 0, 0), 1_000).expect("spawn shell");

    // Nothing pumps while `yes` floods, so the bounded channel fills and the reader parks.
    // Dropping must still return promptly: the reader checks the stop flag between blocked
    // sends and poll timeouts instead of blocking forever on a full channel.
    session.write_raw(b"yes\n").expect("write yes");
    thread::sleep(Duration::from_millis(250));

    let started = Instant::now();
    drop(session);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "dropping a flooding session took {:?}",
        started.elapsed()
    );
}

#[test]
fn capture_holds_the_bytes_the_program_produced() {
    let mut session =
        LocalSession::spawn(SHELL, Size::new(80, 24, 0, 0), 1_000).expect("spawn shell");

    let before = session.capture().total();
    // The word only appears in the output, not in the echoed command line.
    session
        .write_raw(b"printf 'captur%s\\n' 'e-me'\n")
        .expect("write command");

    pump_until(&mut session, "the program's output", |session| {
        session
            .capture()
            .bytes()
            .windows(b"capture-me".len())
            .any(|window| window == b"capture-me")
    });
    let capture = session.capture();
    assert!(capture.total() > before);
    assert!(
        capture
            .bytes()
            .windows(b"capture-me".len())
            .any(|window| window == b"capture-me"),
        "the capture does not hold the program's bytes"
    );
    session.kill();
}

#[test]
fn capture_reports_the_command_range_between_osc133_markers() {
    let mut capture = Capture::new();
    capture.push(b"\x1b]133;C\x07hello\x1b]133;D;0\x07");

    let range = capture.last_command().expect("command range");
    let bytes = capture.range(range.start, range.end).expect("range bytes");
    assert_eq!(bytes, b"hello");
    assert_eq!(capture.total(), 23);
}

#[test]
fn capture_finds_a_marker_split_across_two_reads() {
    let mut capture = Capture::new();
    capture.push(b"\x1b]133");
    capture.push(b";C\x07hello\x1b]133;D;0\x07");

    let range = capture.last_command().expect("command range");
    let bytes = capture.range(range.start, range.end).expect("range bytes");
    assert_eq!(bytes, b"hello");
}
