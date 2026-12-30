//! The fence meta grammar: `id=` and the legacy bare snippet id.

use super::model;
use crate::FenceMeta;

const SNIPPET: &str = "01J8Z6Q3M2X4C9V7B1N0R5T8YD";

#[test]
fn a_legacy_bare_token_is_the_snippet_id() {
    let meta = FenceMeta::parse(SNIPPET);
    assert_eq!(meta.id.as_deref(), Some(SNIPPET));
    assert!(meta.extra.is_empty());
}

#[test]
fn an_id_key_names_the_snippet() {
    let meta = FenceMeta::parse(&format!("id={SNIPPET}"));
    assert_eq!(meta.id.as_deref(), Some(SNIPPET));
    assert!(meta.extra.is_empty());
}

#[test]
fn an_unknown_key_is_ignored() {
    let meta = FenceMeta::parse("file=src/main.rs");
    assert_eq!(meta.id, None);
    assert_eq!(meta.extra, vec!["file=src/main.rs".to_owned()]);
}

#[test]
fn an_empty_meta_says_nothing() {
    let meta = FenceMeta::parse("");
    assert_eq!(meta.id, None);
    assert!(meta.extra.is_empty());
}

#[test]
fn several_tokens_are_read_together() {
    let meta = FenceMeta::parse(&format!("id={SNIPPET} file=src/main.rs"));
    assert_eq!(meta.id.as_deref(), Some(SNIPPET));
    assert_eq!(meta.extra, vec!["file=src/main.rs".to_owned()]);
}

#[test]
fn only_the_first_bare_token_counts() {
    let meta = FenceMeta::parse(&format!("{SNIPPET} other"));
    assert_eq!(meta.id.as_deref(), Some(SNIPPET));
    assert_eq!(meta.extra, vec!["other".to_owned()]);
}

#[test]
fn an_explicit_id_wins_over_the_legacy_spelling() {
    let meta = FenceMeta::parse(&format!("{SNIPPET} id=OTHER"));
    assert_eq!(meta.id.as_deref(), Some("OTHER"));
}

/// The meta stays one opaque string in the document, so the fence line
/// round-trips whatever the note wrote.
#[test]
fn the_meta_round_trips_verbatim() {
    let source = format!("```sh id={SNIPPET} file=src/main.rs\nfn a\n```");
    assert_eq!(model(&source).source(), source);
}

/// The painter reads the snippet id without building the whole meta; both
/// must name the same snippet.
#[test]
fn the_snippet_id_agrees_with_the_parsed_meta() {
    for meta in [
        SNIPPET.to_string(),
        format!("id={SNIPPET}"),
        format!("id={SNIPPET} file=src/main.rs"),
        "file=src/main.rs".to_string(),
    ] {
        assert_eq!(
            crate::fence_meta::snippet_id(&meta),
            FenceMeta::parse(&meta).id.as_deref(),
            "the two disagree about {meta}"
        );
    }
}
