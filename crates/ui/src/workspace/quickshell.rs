//! Quickshells: a shell the user runs something in, quickly.
//!
//! A code block whose fence says `qs` — ```qs — shows a
//! quickshell in its place: a live shell in the note's project path, seeded
//! with the block's text. The user types in it, it grows with the output, and
//! it always settles: leaving it (Escape) or the shell exiting turns the
//! session — the prompt, the commands and their output — into the block's
//! text, and the block becomes ordinary Markdown.

mod host;
mod session;
mod transcript;

#[cfg(test)]
use self::host::expand_variables;
#[cfg(test)]
use self::transcript::transcript;

pub(super) use self::host::{QuickshellTarget, Quickshells, TabQuickshell};

#[cfg(test)]
mod tests {
    use super::{expand_variables, transcript};

    #[test]
    fn a_variable_placeholder_is_filled_from_the_project() {
        let text =
            expand_variables(
                "ssh {{host}} -p {{ port }} --cluster {{cluster}}",
                |name| match name {
                    "host" => Some("host.example.test".to_owned()),
                    "port" => Some("2222".to_owned()),
                    "cluster" => Some("prod".to_owned()),
                    _ => None,
                },
            );
        assert_eq!(text, "ssh host.example.test -p 2222 --cluster prod");
    }

    #[test]
    fn an_unknown_or_empty_placeholder_stays_visible() {
        let text =
            expand_variables(
                "{{known}} {{missing}} {{empty}} {{bad name}}",
                |name| match name {
                    "known" => Some("ok".to_owned()),
                    "empty" => Some(String::new()),
                    "bad name" => Some("nope".to_owned()),
                    _ => None,
                },
            );
        assert_eq!(text, "ok {{missing}} {{empty}} {{bad name}}");
    }

    #[test]
    fn a_value_with_braces_is_not_expanded_again() {
        let text = expand_variables("echo {{first}}", |name| match name {
            "first" => Some("{{second}}".to_owned()),
            "second" => Some("boom".to_owned()),
            _ => None,
        });
        assert_eq!(text, "echo {{second}}");
    }

    #[test]
    fn an_unclosed_placeholder_is_kept_verbatim() {
        let text = expand_variables("echo {{host and more", |_| Some("x".to_owned()));
        assert_eq!(text, "echo {{host and more");
    }

    /// The transcript of a session the prompt was not found in: the block
    /// starts with the first line of the session, and the bytes with it, so
    /// the snippet and the block agree.
    #[test]
    fn a_transcript_starts_with_its_first_line() {
        let session = "\n\n$ ls\na\n\n";
        let (bytes, text) = transcript(session.as_bytes(), &[], Some("nope"), false);
        assert_eq!(text, "$ ls\na");
        assert_eq!(bytes, b"$ ls\na");
    }

    /// The transcript of a shell whose prompt is one line.
    #[test]
    fn the_transcript_is_the_commands_and_their_output() {
        let session = "$ ls\na\nb\n$ whoami\nme\n$ ";
        let (_, text) = transcript(session.as_bytes(), &[], Some("$"), false);
        assert_eq!(text, "$ ls\na\nb\n$ whoami\nme");
    }

    /// The transcript of a shell whose prompt is two lines: the marker, and
    /// the line the shell draws above it.
    #[test]
    fn a_prompt_of_two_lines_leaves_only_its_marker() {
        let session = "\
user@host ~/work
$ ls
a
user@host ~/work
$ whoami
me
user@host ~/work
$ ";
        let (_, text) = transcript(session.as_bytes(), &[], Some("$"), false);
        assert_eq!(text, "$ ls\na\n$ whoami\nme");
    }

    /// The transcript of a shell that redraws its prompt: the capture holds
    /// every prompt twice.
    #[test]
    fn a_redrawn_prompt_is_not_in_the_transcript() {
        let session = "\
user@host ~/work
user@host ~/work
$ ls
a
user@host ~/work
user@host ~/work
$ whoami
me
user@host ~/work
user@host ~/work
$ ";
        let (_, text) = transcript(session.as_bytes(), &[], Some("$"), false);
        assert_eq!(text, "$ ls\na\n$ whoami\nme");
    }

    /// The transcript of a shell whose prompt is a status line and a marker.
    #[test]
    fn a_prompt_of_a_status_line_and_a_marker_keeps_the_marker() {
        let session = "\
voidterm-term/target/debug on  main [$✘!?]
❯ ls
a
voidterm-term/target/debug on  main [$✘!?]
❯ whoami
me
voidterm-term/target/debug on  main [$✘!?]
❯ ";
        let (_, text) = transcript(session.as_bytes(), &[], Some("❯"), false);
        assert_eq!(text, "❯ ls\na\n❯ whoami\nme");
    }

    /// The transcript of a shell that marks its prompts: the whole prompt is
    /// kept — the status line above the marker — and the command, and the
    /// output.
    #[test]
    fn a_marked_prompt_is_kept_whole() {
        // A shell that says where its prompt begins and ends, and where the
        // command's output starts.
        let session = concat!(
            "Welcome to fish\r\n",
            "\x1b]133;A\x1b\\\x1b[J\n",
            "user@host ~/work\n",
            "\x1b[1;32m\u{276f}\x1b[0m ",
            "\x1b]133;B\x07",
            "ls\r\n",
            "\x1b]133;C\x1b\\a\r\n",
            "\x1b]133;D\x1b\\",
        );
        let mut capture = term::Capture::new();
        capture.push(session.as_bytes());
        let markers = capture.markers().to_vec();
        let (_, text) = transcript(session.as_bytes(), &markers, Some("\u{276f}"), false);
        assert_eq!(text, "user@host ~/work\n\u{276f} ls\na");
    }

    /// The transcript of a session that ends with `exit`: the command that
    /// closed the shell, and the prompt it was typed at, are not part of it.
    #[test]
    fn an_exit_command_is_not_in_the_transcript() {
        let session = "\
voidterm-term/target/debug on  main [$!?⇡]
❯ ls
a
voidterm-term/target/debug on  main [$!?⇡]
❯ exit
";
        let (_, text) = transcript(session.as_bytes(), &[], Some("❯"), true);
        assert_eq!(text, "❯ ls\na");
    }

    /// The transcript of a marked session that ends with `exit`: the closing
    /// command and the prompt it was typed at are not part of it.
    #[test]
    fn a_marked_exit_command_is_not_in_the_transcript() {
        let session = concat!(
            "\x1b]133;A\x1b\\",
            "user@host ~/work\n",
            "\x1b[1;32m\u{276f}\x1b[0m ",
            "\x1b]133;B\x07",
            "ls\r\n",
            "\x1b]133;C\x1b\\a\r\n",
            "\x1b]133;D\x1b\\",
            "\x1b]133;A\x1b\\",
            "user@host ~/work\n",
            "\x1b[1;32m\u{276f}\x1b[0m ",
            "\x1b]133;B\x07",
            "exit\r\n",
            "\x1b]133;C\x1b\\",
            "\x1b]133;D\x1b\\",
        );
        let mut capture = term::Capture::new();
        capture.push(session.as_bytes());
        let markers = capture.markers().to_vec();
        let (_, text) = transcript(session.as_bytes(), &markers, Some("\u{276f}"), true);
        assert_eq!(text, "user@host ~/work\n\u{276f} ls\na");
    }

    /// The transcript of a marked session whose shell died before it closed
    /// the last command: the command that closed it is not part of it.
    #[test]
    fn a_marked_exit_without_an_end_marker_is_not_in_the_transcript() {
        let session = concat!(
            "\x1b]133;A\x1b\\",
            "user@host ~/work\n",
            "\x1b[1;32m\u{276f}\x1b[0m ",
            "\x1b]133;B\x07",
            "ls\r\n",
            "\x1b]133;C\x1b\\a\r\n",
            "\x1b]133;D\x1b\\",
            "\x1b]133;A\x1b\\",
            "user@host ~/work\n",
            "\x1b[1;32m\u{276f}\x1b[0m ",
            "\x1b]133;B\x07",
            "exit\r\n",
            "\x1b]133;C\x1b\\",
        );
        let mut capture = term::Capture::new();
        capture.push(session.as_bytes());
        let markers = capture.markers().to_vec();
        let (_, text) = transcript(session.as_bytes(), &markers, Some("\u{276f}"), true);
        assert_eq!(text, "user@host ~/work\n\u{276f} ls\na");
    }

    /// The transcript of a session whose shell closed without a command: the
    /// last command is kept, for the shell did not close on it.
    #[test]
    fn a_session_that_ends_without_an_exit_keeps_its_last_command() {
        let session = "$ ls\na\n$ ";
        let (_, text) = transcript(session.as_bytes(), &[], Some("$"), true);
        assert_eq!(text, "$ ls\na");
    }

    /// The transcript of a session that ends before the shell printed its
    /// next prompt: what follows the last command is its output and the
    /// start of that prompt.
    #[test]
    fn a_session_that_ends_mid_prompt_keeps_the_output() {
        let session = "\
user@host ~/work
$ ls
a
user@host ~/work
";
        let (_, text) = transcript(session.as_bytes(), &[], Some("$"), false);
        assert_eq!(text, "$ ls\na");
    }
}
