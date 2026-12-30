//! Tests for the palette's file walk and recent-command rows.

use super::*;

#[test]
fn files_skip_hidden_and_build_directories() {
    let root = std::env::temp_dir().join(format!("voidterm-palette-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).expect("src");
    std::fs::create_dir_all(root.join(".git")).expect(".git");
    std::fs::create_dir_all(root.join("target")).expect("target");
    std::fs::write(root.join("src/main.rs"), "fn main() {}").expect("main");
    std::fs::write(root.join("README.md"), "# readme").expect("readme");
    std::fs::write(root.join(".env"), "SECRET=1").expect(".env");
    std::fs::write(root.join(".git/HEAD"), "ref").expect("HEAD");
    std::fs::write(root.join("target/out"), "bin").expect("out");

    let files = palette_files(&root);
    let relative: Vec<String> = files
        .iter()
        .map(|path| {
            path.strip_prefix(&root)
                .expect("under root")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(relative, vec!["README.md", "src/main.rs"]);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_long_recent_command_is_truncated_for_the_row() {
    let command = "echo ".to_owned() + &"x".repeat(200);
    let short = truncate_command(&command);
    assert!(short.chars().count() <= 96);
    assert!(short.ends_with('…'));
    assert_eq!(truncate_command("ls -la"), "ls -la");
}
