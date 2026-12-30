//! `voidterm vt render` against the real binary.

use std::{
    io::Write as _,
    process::{Command, Stdio},
};

fn render(args: &[&str], input: &[u8]) -> (bool, Vec<u8>, Vec<u8>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_voidterm"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn voidterm");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input)
        .expect("write fixture");
    let output = child.wait_with_output().expect("wait");
    (output.status.success(), output.stdout, output.stderr)
}

#[test]
fn a_fixture_renders_to_the_expected_plain_text() {
    let fixture =
        b"Hello, \x1b[1;32mworld\x1b[0m!\r\n\x1b[2;1Hsecond line\r\n\x1b[3;1Hthird\x1b[1;1H";
    let (ok, stdout, stderr) = render(&["vt", "render", "-", "--cols", "40"], fixture);

    assert!(ok, "{}", String::from_utf8_lossy(&stderr));
    assert_eq!(stdout, b"Hello, world!\nsecond line\nthird");
}

#[test]
fn the_grid_width_decides_where_rows_wrap() {
    let (ok, stdout, _) = render(&["vt", "render", "-", "--cols", "5"], b"abcdefgh");
    assert!(ok);
    assert_eq!(stdout, b"abcde\nfgh");
}

#[test]
fn a_missing_file_exits_not_found() {
    let (ok, _, stderr) = render(&["vt", "render", "/nonexistent/voidterm-fixture.ansi"], b"");
    assert!(!ok);
    assert_eq!(
        String::from_utf8_lossy(&stderr).lines().next(),
        Some("voidterm vt render: /nonexistent/voidterm-fixture.ansi does not exist")
    );
}

#[test]
fn an_empty_grid_is_a_usage_error_from_the_core() {
    let (ok, _, stderr) = render(&["vt", "render", "-", "--cols", "0"], b"text");
    assert!(!ok);
    assert!(
        String::from_utf8_lossy(&stderr).contains("at least one column"),
        "{stderr:?}"
    );
}
