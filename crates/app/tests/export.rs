//! `voidterm export` against the real binary.

use std::{fs, path::Path, process::Command};

/// A project with one note and one capture.
///
/// The data sits in `voidterm/` inside the working directory: that is where the project
/// store looks for a project's data when the user keeps it beside the work, and where
/// the project reads its config, its notes and its snippets from. The working
/// directory itself holds nothing of voidterm's.
fn fixture(root: &Path) {
    let data = root.join("voidterm");
    fs::create_dir_all(data.join(".voidterm/snippets")).expect("snippets dir");
    fs::write(data.join("voidterm.toml"), "[project]\n").expect("project metadata");
    fs::write(
        data.join("enumeration.md"),
        "# Enumeration\n\nScope: 10.10.10.0/24\n\n\
         ```sh id=01J8Z6Q3M2X4C9V7B1N0R5T8YD run\nnmap -sC\n```\n\n\
         ```sh id=01J8Z6Q3M2X4C9V7B1N0R5T8YE\necho hello\n```\n",
    )
    .expect("note");
    fs::write(
        data.join(".voidterm/snippets/01J8Z6Q3M2X4C9V7B1N0R5T8YD"),
        "# voidterm-capture mode=screen cols=80 rows=24 cmd=nmap%20-sC exit=0\n\
         \x1b[32m22/tcp open\x1b[0m smtp\n",
    )
    .expect("capture");
}

fn export(root: &Path, out: &Path, extra: &[&str]) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_voidterm"));
    command.args(["export", "--project"]);
    command.arg(root);
    command.args(["--out"]);
    command.arg(out);
    command.args(extra);
    let output = command.output().expect("run voidterm");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// A project whose note names a capture with an id the export must refuse.
///
/// The data sits beside the work, as in [`fixture`].
fn hostile(root: &Path, id: &str) {
    let data = root.join("voidterm");
    fs::create_dir_all(data.join(".voidterm/snippets")).expect("snippets dir");
    fs::write(data.join("voidterm.toml"), "[project]\n").expect("project metadata");
    fs::write(
        data.join("enumeration.md"),
        format!("# Enumeration\n\n```sh id={id}\nnmap -sC\n```\n"),
    )
    .expect("note");
}

/// The names of the figures the export wrote beside the report.
fn figures(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir.join("export-assets"))
        .expect("assets dir")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn hostile_capture_content_and_geometry_stay_escaped_and_bounded() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("project");
    fs::create_dir_all(&root).expect("project");
    let data = root.join("voidterm");
    fs::create_dir_all(data.join(".voidterm/snippets")).expect("snippets");
    fs::write(data.join("voidterm.toml"), "[project]\n").expect("config");
    fs::write(
        data.join("note.md"),
        "# Note\n\n```sh id=cap1\nx\n```\n\n```sh id=cap1\nx\n```\n",
    )
    .expect("note");
    let header = b"# voidterm-capture mode=screen cols=80 rows=65535 cmd=%3Cimg%20src%3Dx%20onerror%3Dalert(1)%3E exit=0\n";
    let mut payload = Vec::new();
    payload.extend_from_slice(b"\x1b[2J\x1b[H```");
    payload.extend_from_slice(b"\x1b[2;1H<img src=x onerror=alert(1)>");
    payload.extend_from_slice(b"\x1b[3;1H# INJECTED-HEADING");
    fs::write(
        data.join(".voidterm/snippets/cap1"),
        [header.as_slice(), payload.as_slice()].concat(),
    )
    .expect("capture");
    let out = dir.path().join("report.md");
    let (ok, stderr) = export(&root, &out, &[]);
    assert!(ok, "{stderr}");
    let report = fs::read_to_string(&out).expect("report");
    assert!(!report.contains("<img"), "raw HTML leaked: {report}");
    assert!(
        !report.contains("\n# INJECTED-HEADING\n"),
        "heading escaped its fence: {report}"
    );
    assert!(report.contains("&lt;img"), "{report}");
    let figure = dir.path().join("export-assets/cap1.svg");
    let size = fs::metadata(&figure).expect("figure").len();
    assert!(
        size < 5 * 1024 * 1024,
        "hostile geometry made a {size}-byte figure"
    );
}

#[test]
fn symlinked_notes_captures_and_figures_cannot_escape_or_overwrite() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("project");
    fs::create_dir_all(&root).expect("project");
    fixture(&root);
    let outside = dir.path().join("outside-secret.txt");
    fs::write(&outside, "OUTSIDE-CANARY\n").expect("outside secret");
    // A symlinked note is not discovered as a note.
    std::os::unix::fs::symlink(&outside, root.join("voidterm/leak.md")).expect("note symlink");
    // A symlinked capture is rejected and stays plain text.
    let snippet = root.join("voidterm/.voidterm/snippets/01J8Z6Q3M2X4C9V7B1N0R5T8YE");
    std::os::unix::fs::symlink(&outside, &snippet).expect("capture symlink");
    // A figure path symlink to a victim file is replaced, never followed.
    let victim = dir.path().join("victim.txt");
    fs::write(&victim, "VICTIM-ORIGINAL").expect("victim");
    let assets = dir.path().join("export-assets");
    fs::create_dir_all(&assets).expect("assets");
    let figure = assets.join("01J8Z6Q3M2X4C9V7B1N0R5T8YD.svg");
    std::os::unix::fs::symlink(&victim, &figure).expect("figure symlink");
    let out = dir.path().join("report.md");

    let (ok, stderr) = export(&root, &out, &[]);
    assert!(ok, "{stderr}");
    let report = fs::read_to_string(&out).expect("report");
    assert!(
        !report.contains("OUTSIDE-CANARY"),
        "outside file content leaked into the report: {report}"
    );
    assert_eq!(
        fs::read_to_string(&victim).expect("victim"),
        "VICTIM-ORIGINAL",
        "the export followed the figure symlink and overwrote the victim"
    );
    let meta = fs::symlink_metadata(&figure).expect("figure");
    assert!(meta.file_type().is_file(), "the figure is still a symlink");
    assert!(
        fs::read_to_string(&figure)
            .expect("figure")
            .starts_with("<svg")
    );
}

#[test]
fn a_capture_becomes_a_figure_with_a_searchable_transcript() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("project");
    fs::create_dir_all(&root).expect("project");
    fixture(&root);
    let out = dir.path().join("report.md");

    let (ok, stderr) = export(&root, &out, &["--format", "md"]);
    assert!(ok, "{stderr}");

    let report = fs::read_to_string(&out).expect("report");
    // The figure is a reference, and the capture's words stay in the file.
    assert!(
        report.contains("export-assets/01J8Z6Q3M2X4C9V7B1N0R5T8YD.svg"),
        "{report}"
    );
    assert!(report.contains("22/tcp open"), "{report}");
    // The alt text names the command and the exit code.
    assert!(report.contains("nmap -sC"), "{report}");
    assert!(report.contains("exit 0"), "{report}");
    // The figure itself is written next to the report.
    assert!(
        dir.path()
            .join("export-assets/01J8Z6Q3M2X4C9V7B1N0R5T8YD.svg")
            .is_file(),
        "the figure is missing"
    );
}

#[test]
fn a_capture_without_a_file_stays_the_text_it_was() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("project");
    fs::create_dir_all(&root).expect("project");
    fixture(&root);
    // The second block names a capture that was never written.
    fs::remove_file(root.join("voidterm/.voidterm/snippets/01J8Z6Q3M2X4C9V7B1N0R5T8YE")).ok();
    let out = dir.path().join("report.md");

    let (ok, stderr) = export(&root, &out, &[]);
    assert!(ok, "{stderr}");

    let report = fs::read_to_string(&out).expect("report");
    assert!(report.contains("echo hello"), "{report}");
    assert!(
        !report.contains("01J8Z6Q3M2X4C9V7B1N0R5T8YE.svg"),
        "a missing capture became an empty figure: {report}"
    );
}

#[test]
fn plain_source_stays_text_unless_every_block_is_asked_for() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("project");
    fs::create_dir_all(&root).expect("project");
    fixture(&root);
    fs::write(
        root.join("voidterm/code.md"),
        "# Code\n\n```rust\nfn main() {}\n```\n",
    )
    .expect("note");
    let out = dir.path().join("report.md");

    let (ok, stderr) = export(&root, &out, &[]);
    assert!(ok, "{stderr}");
    let report = fs::read_to_string(&out).expect("report");
    assert!(report.contains("fn main() {}"), "{report}");
    assert!(
        !report.contains("source-1.svg"),
        "a source block became a figure without being asked: {report}"
    );

    let (ok, stderr) = export(&root, &out, &["--figures", "all"]);
    assert!(ok, "{stderr}");
    let report = fs::read_to_string(&out).expect("report");
    assert!(
        report.contains("export-assets/source-1.svg"),
        "a source block did not become a figure: {report}"
    );
    // The source text survives in the transcript, verbatim.
    assert!(report.contains("fn main() {}"), "{report}");
}

#[test]
fn a_safe_id_still_becomes_a_figure() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("project");
    fs::create_dir_all(&root).expect("project");
    fixture(&root);
    let out = dir.path().join("report.md");

    let (ok, stderr) = export(&root, &out, &[]);
    assert!(ok, "{stderr}");

    assert_eq!(
        figures(dir.path()),
        vec!["01J8Z6Q3M2X4C9V7B1N0R5T8YD.svg".to_owned()],
        "the capture did not become a figure"
    );
    let report = fs::read_to_string(&out).expect("report");
    assert!(
        report.contains("export-assets/01J8Z6Q3M2X4C9V7B1N0R5T8YD.svg"),
        "{report}"
    );
}

#[test]
fn a_traversal_id_reads_no_capture_outside_the_snippets() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("project");
    fs::create_dir_all(&root).expect("project");
    hostile(&root, "../../secret.txt");
    // Two levels up from the snippets directory is the project's data folder.
    fs::write(root.join("voidterm/secret.txt"), "TOP SECRET").expect("secret");
    let out = dir.path().join("report.md");

    let (ok, stderr) = export(&root, &out, &[]);
    assert!(ok, "{stderr}");

    let report = fs::read_to_string(&out).expect("report");
    assert!(!report.contains("TOP SECRET"), "{report}");
    assert!(!report.contains(".svg"), "{report}");
    // The block keeps its own words.
    assert!(report.contains("nmap -sC"), "{report}");
    assert!(figures(dir.path()).is_empty(), "a figure was written");
}

#[test]
fn a_traversal_id_writes_no_figure_outside_the_export_assets() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("project");
    fs::create_dir_all(&root).expect("project");
    hostile(&root, "../escape");
    // The capture the traversal reaches: one level up from the snippets
    // directory.
    fs::write(
        root.join("voidterm/.voidterm/escape"),
        "# voidterm-capture mode=screen cols=80 rows=24 cmd=id exit=0\n22/tcp open\n",
    )
    .expect("capture");
    let out = dir.path().join("report.md");

    let (ok, stderr) = export(&root, &out, &[]);
    assert!(ok, "{stderr}");

    // The figure would have landed beside the report, outside the assets.
    assert!(!dir.path().join("escape.svg").exists(), "a figure escaped");
    assert!(figures(dir.path()).is_empty(), "a figure was written");
    let report = fs::read_to_string(&out).expect("report");
    assert!(!report.contains("22/tcp open"), "{report}");
    assert!(report.contains("nmap -sC"), "{report}");
}

#[test]
fn an_absolute_id_reads_no_capture_outside_the_project() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("project");
    fs::create_dir_all(&root).expect("project");
    let secret = dir.path().join("secret");
    fs::write(&secret, "TOP SECRET").expect("secret");
    hostile(&root, secret.to_str().expect("path"));
    let out = dir.path().join("report.md");

    let (ok, stderr) = export(&root, &out, &[]);
    assert!(ok, "{stderr}");

    let report = fs::read_to_string(&out).expect("report");
    assert!(!report.contains("TOP SECRET"), "{report}");
    assert!(!report.contains(".svg"), "{report}");
    assert!(report.contains("nmap -sC"), "{report}");
    assert!(figures(dir.path()).is_empty(), "a figure was written");
    // The figure would have landed on the absolute path itself.
    assert!(!dir.path().join("secret.svg").exists(), "a figure escaped");
}

#[test]
fn an_id_with_a_slash_names_no_capture() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().join("project");
    fs::create_dir_all(&root).expect("project");
    hostile(&root, "a/b");
    // The capture the slash reaches.
    fs::create_dir_all(root.join("voidterm/.voidterm/snippets/a")).expect("nested dir");
    fs::write(root.join("voidterm/.voidterm/snippets/a/b"), "SIDEWAYS\n").expect("capture");
    let out = dir.path().join("report.md");

    let (ok, stderr) = export(&root, &out, &[]);
    assert!(ok, "{stderr}");

    let report = fs::read_to_string(&out).expect("report");
    assert!(!report.contains("SIDEWAYS"), "{report}");
    assert!(!report.contains(".svg"), "{report}");
    assert!(report.contains("nmap -sC"), "{report}");
    assert!(figures(dir.path()).is_empty(), "a figure was written");
}
