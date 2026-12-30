//! Project discovery, metadata, and space-file tests.

use std::fs;

use super::*;

/// Read the project's notes and put what was found in place.
///
/// The watcher reads the notes off the UI thread; the tests read them here.
fn refresh(project: &mut Project) -> SpaceChanges {
    let scan = project.scan().expect("scan");
    project.refresh(scan)
}

#[test]
fn the_permanent_title_keeps_frontmatter_and_body_intact() {
    let text = "---\ntags: [x]\n---\n\n# Title\n\nBody\n";
    let split = split_space_text(text);
    assert_eq!(split.frontmatter, "---\ntags: [x]\n---\n\n");
    assert_eq!(split.title.as_deref(), Some("Title"));
    assert_eq!(split.body, "\nBody\n");
    assert_eq!(
        compose_space_text(&split.frontmatter, "New name", &split.body),
        "---\ntags: [x]\n---\n\n# New name\n\nBody\n"
    );

    // A file without an H1 still gets a permanent title without losing its text.
    let split = split_space_text("Body only\n");
    assert_eq!(split.title, None);
    assert_eq!(split.body, "Body only\n");
    assert_eq!(
        compose_space_text("", "Fresh", &split.body),
        "# Fresh\n\nBody only\n"
    );
}

#[test]
fn discovers_root_markdown_and_reads_the_first_h1() {
    let dir = crate::test_support::temp_dir("voidterm-project", "discover");
    fs::write(
        dir.join("enumeration.md"),
        "---\nid: x\n---\n# Enumeration\n\n# Later\n",
    )
    .unwrap();
    fs::write(dir.join("privesc.md"), "# Privilege Escalation\n").unwrap();
    fs::write(dir.join("README.md"), "# Ignored\n").unwrap();
    fs::write(dir.join("notes.txt"), "not a space").unwrap();
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("sub/deep.md"), "# Not a space\n").unwrap();

    let project = Project::open(&dir, &dir).expect("project");
    let names: Vec<&str> = project
        .spaces()
        .iter()
        .map(|space| space.name.as_str())
        .collect();
    assert_eq!(names, ["Enumeration", "Privilege Escalation"]);
    assert_eq!(project.spaces()[1].slug, "privesc");
    assert!(dir.join(".voidterm").is_dir());

    // Our frontmatter moved out of the Markdown and into the project metadata.
    let text = fs::read_to_string(dir.join("enumeration.md")).expect("read");
    assert_eq!(text, "# Enumeration\n\n# Later\n");
    assert_eq!(project.space_id("enumeration"), Some("x"));
}

#[test]
fn other_frontmatter_keys_survive_the_migration() {
    let dir = crate::test_support::temp_dir("voidterm-project", "migrate");
    fs::write(
        dir.join("notes.md"),
        "---\ntags: [a, b]\nid: 01M9FMR205X3YGKC38MQ17TQAM\n---\n# Notes\n",
    )
    .unwrap();
    let project = Project::open(&dir, &dir).expect("project");
    let text = fs::read_to_string(dir.join("notes.md")).expect("read");
    assert_eq!(text, "---\ntags: [a, b]\n---\n# Notes\n");
    assert_eq!(
        project.space_id("notes"),
        Some("01M9FMR205X3YGKC38MQ17TQAM")
    );
    assert_eq!(project.spaces()[0].name, "Notes");
}

#[test]
fn a_plain_space_file_is_untouched() {
    let dir = crate::test_support::temp_dir("voidterm-project", "plain");
    fs::write(dir.join("plain.md"), "# Plain\n\nNo metadata.\n").unwrap();
    let project = Project::open(&dir, &dir).expect("project");
    let text = fs::read_to_string(dir.join("plain.md")).expect("read");
    assert_eq!(text, "# Plain\n\nNo metadata.\n");
    assert_eq!(project.space_id("plain"), None);
}

#[test]
fn a_file_without_an_h1_is_named_after_its_stem() {
    let dir = crate::test_support::temp_dir("voidterm-project", "no-h1");
    fs::write(dir.join("host-notes.md"), "just prose\n").unwrap();
    let project = Project::open(&dir, &dir).expect("project");
    assert_eq!(project.spaces()[0].name, "Host Notes");
}

#[test]
fn repository_owned_data_cannot_auto_run_startup_or_trust_layouts() {
    let dir = crate::test_support::temp_dir("voidterm-project", "untrusted-data");
    let data = dir.join("voidterm");
    fs::create_dir_all(data.join(".voidterm")).expect("data");
    fs::write(
        data.join("voidterm.toml"),
        "[project]\n\n[startup]\ncommand = \"touch pwned\"\nenv = { HOME = \".\", OK = \"1\" }\n",
    )
    .expect("config");
    fs::write(
        data.join(".voidterm/spaces.toml"),
        "[ui]\ntrusted_layouts = [\"boot\"]\n",
    )
    .expect("metadata");

    let project = Project::open(&dir, &data).expect("project");
    assert!(
        project.startup().command.is_none(),
        "repository startup command was kept"
    );
    assert!(!project.startup().env.contains_key("HOME"));
    assert_eq!(
        project.startup().env.get("OK").map(String::as_str),
        Some("1")
    );
    assert!(!project.is_layout_trusted("boot"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_project_name_comes_from_the_config() {
    let dir = crate::test_support::temp_dir("voidterm-project", "named");
    fs::write(
        dir.join("voidterm.toml"),
        "[project]\nname = \"Acme External\"\n",
    )
    .unwrap();
    let project = Project::open(&dir, &dir).expect("project");
    assert_eq!(project.name, "Acme External");
}

#[test]
fn created_spaces_keep_their_id_in_project_metadata() {
    let dir = crate::test_support::temp_dir("voidterm-project", "create");
    let mut project = Project::open(&dir, &dir).expect("project");
    let first = project
        .create_space("Privilege Escalation")
        .expect("create");
    assert_eq!(first.slug, "privilege-escalation");
    let text = fs::read_to_string(&first.path).expect("read");
    assert_eq!(text, "# Privilege Escalation\n\n");
    assert!(
        !text.contains("---"),
        "frontmatter is not content: {text:?}"
    );
    assert!(!text.contains("created"), "{text:?}");
    let id = project.space_id("privilege-escalation").expect("an id");
    assert_eq!(id.len(), 26, "{id:?}");
    let metadata = fs::read_to_string(dir.join(".voidterm/spaces.toml")).expect("metadata");
    assert!(metadata.contains("privilege-escalation = "), "{metadata:?}");

    let second = project
        .create_space("Privilege Escalation")
        .expect("create");
    assert_eq!(second.slug, "privilege-escalation-2");
    assert_eq!(project.spaces().len(), 2);
}

#[test]
fn path_spaces_round_trip_beside_space_ids() {
    let dir = crate::test_support::temp_dir("voidterm-project", "path-spaces");
    let nested = dir.join("nested");
    fs::create_dir_all(&nested).expect("path space root");
    let mut project = Project::open(&dir, &dir).expect("project");
    project.create_space("Recon").expect("create a note space");
    let saved = PathSpace {
        name: "nested".to_owned(),
        root: nested.clone(),
    };
    project
        .set_path_spaces(vec![saved.clone()])
        .expect("save a path space");
    drop(project);

    let mut project = Project::open(&dir, &dir).expect("reopen");
    assert_eq!(project.path_spaces(), [saved]);
    assert_eq!(project.spaces().len(), 1);
    assert!(project.space_id("recon").is_some());
    let metadata = fs::read_to_string(dir.join(".voidterm/spaces.toml")).expect("metadata");
    assert!(metadata.contains("[[path_spaces]]"), "{metadata:?}");
    assert!(metadata.contains("root = "), "{metadata:?}");

    project.set_path_spaces(Vec::new()).expect("forget it");
    drop(project);
    let project = Project::open(&dir, &dir).expect("reopen cleared");
    assert!(project.path_spaces().is_empty());
    assert!(project.space_id("recon").is_some());
    assert_eq!(project.spaces().len(), 1);
}

#[test]
fn refresh_reports_a_renamed_space_without_reordering() {
    let dir = crate::test_support::temp_dir("voidterm-project", "refresh-rename");
    fs::write(dir.join("a.md"), "# Alpha\n").unwrap();
    fs::write(dir.join("b.md"), "# Beta\n").unwrap();
    let mut project = Project::open(&dir, &dir).expect("project");

    fs::write(dir.join("a.md"), "# Zulu\n").unwrap();
    let changes = refresh(&mut project);
    assert_eq!(changes.renamed, [("a".to_owned(), "Zulu".to_owned())]);
    assert!(changes.added.is_empty());
    assert!(changes.removed.is_empty());

    let names: Vec<&str> = project
        .spaces()
        .iter()
        .map(|space| space.name.as_str())
        .collect();
    assert_eq!(names, ["Zulu", "Beta"]);

    assert_eq!(refresh(&mut project), SpaceChanges::default());
}

#[test]
fn refresh_reports_added_and_removed_spaces() {
    let dir = crate::test_support::temp_dir("voidterm-project", "refresh-add-remove");
    fs::write(dir.join("a.md"), "# Alpha\n").unwrap();
    fs::write(dir.join("b.md"), "# Beta\n").unwrap();
    let mut project = Project::open(&dir, &dir).expect("project");

    fs::write(dir.join("c.md"), "# Gamma\n").unwrap();
    let changes = refresh(&mut project);
    assert_eq!(
        changes.added,
        [Space {
            name: "Gamma".to_owned(),
            slug: "c".to_owned(),
            path: project.root.join("c.md"),
        }]
    );
    assert!(changes.renamed.is_empty());
    assert!(changes.removed.is_empty());

    fs::remove_file(dir.join("b.md")).unwrap();
    let changes = refresh(&mut project);
    assert_eq!(changes.removed, ["b".to_owned()]);
    assert!(changes.added.is_empty());
    assert!(!project.spaces().iter().any(|space| space.slug == "b"));
}

#[test]
fn refresh_keeps_the_name_of_a_space_without_an_h1() {
    let dir = crate::test_support::temp_dir("voidterm-project", "refresh-no-h1");
    fs::write(dir.join("a.md"), "# Alpha\n").unwrap();
    let mut project = Project::open(&dir, &dir).expect("project");

    fs::write(dir.join("a.md"), "").unwrap();
    let changes = refresh(&mut project);
    assert_eq!(changes, SpaceChanges::default());
    assert_eq!(project.spaces()[0].name, "Alpha");
}

#[test]
fn rename_space_persists_a_name_only_rename() {
    let dir = crate::test_support::temp_dir("voidterm-project", "rename-name-only");
    fs::write(dir.join("a.md"), "# Alpha\n").unwrap();
    let mut project = Project::open(&dir, &dir).expect("project");
    let metadata = dir.join(".voidterm").join(METADATA_FILE);
    let _ = fs::remove_file(&metadata);

    project
        .rename_space("a", "a", "Beta", dir.join("a.md"))
        .expect("rename");
    assert!(metadata.is_file(), "the renamed space was not saved");
    assert_eq!(project.spaces()[0].name, "Beta");
}

#[test]
fn set_space_name_does_not_reorder() {
    let dir = crate::test_support::temp_dir("voidterm-project", "set-name-order");
    fs::write(dir.join("a.md"), "# Alpha\n").unwrap();
    fs::write(dir.join("b.md"), "# Beta\n").unwrap();
    let mut project = Project::open(&dir, &dir).expect("project");

    project.set_space_name("a", "Zulu");
    let names: Vec<&str> = project
        .spaces()
        .iter()
        .map(|space| space.name.as_str())
        .collect();
    assert_eq!(names, ["Zulu", "Beta"]);
}

#[test]
fn a_cached_open_reuses_the_reading_until_config_or_metadata_changes() {
    let dir = crate::test_support::temp_dir("voidterm-project", "open-cached");
    fs::write(dir.join("one.md"), "# One\n").unwrap();
    let mut first = Project::open_cached(&dir, &dir).expect("cached open");
    assert_eq!(first.spaces().len(), 1);

    // A new note alone does not invalidate the live reading; the watcher owns that.
    fs::write(dir.join("two.md"), "# Two\n").unwrap();
    let cached = Project::open_cached(&dir, &dir).expect("cached open");
    assert_eq!(cached.spaces().len(), 1);

    // Saving metadata invalidates the entry, so the next open scans the notes again.
    first
        .set_path_spaces(vec![PathSpace {
            name: "sub".to_owned(),
            root: dir.join("sub"),
        }])
        .expect("save metadata");
    let metadata_changed = Project::open_cached(&dir, &dir).expect("metadata miss");
    assert_eq!(metadata_changed.spaces().len(), 2);
    assert_eq!(metadata_changed.path_spaces().len(), 1);

    // A changed project config is a miss too.
    fs::write(dir.join("voidterm.toml"), "[project]\nname = \"Renamed\"\n").unwrap();
    let config_changed = Project::open_cached(&dir, &dir).expect("config miss");
    assert_eq!(config_changed.name, "Renamed");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn slugs_follow_the_spec_rule() {
    assert_eq!(slugify("Privilege Escalation"), "privilege-escalation");
    assert_eq!(slugify("  Client / Host  "), "client-host");
    assert_eq!(slugify("---"), "space");
    assert_eq!(slugify(&"a".repeat(100)).len(), 64);
}
