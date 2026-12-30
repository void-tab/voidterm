//! Pins the preset list, the config slugs, and the dark/light split.

use super::*;
use crate::theme::settings::ThemeSettings;

#[test]
fn presets_are_distinct_and_round_trip_through_yaml() {
    let slugs: Vec<&str> = ThemePreset::ALL
        .iter()
        .map(|preset| preset.slug())
        .collect();
    assert_eq!(
        slugs,
        [
            "void",
            "light",
            "sepia",
            "nord",
            "dracula",
            "gruvbox",
            "tokyo-night",
            "catppuccin",
            "one-dark",
            "ayu-dark",
            "kanagawa",
            "rose-pine",
            "solarized-dark",
            "material-palenight",
            "night-owl",
            "everforest",
            "monokai",
            "synthwave-84",
            "github-dark",
            "solarized-light",
            "gruvbox-light",
            "one-light",
            "catppuccin-latte",
            "rose-pine-dawn",
            "ayu-mirage",
            "github-light",
        ]
    );
    assert_eq!(
        ThemePreset::ALL.len(),
        ThemePreset::ALL
            .iter()
            .map(|preset| preset.slug())
            .collect::<std::collections::HashSet<_>>()
            .len(),
        "every preset has a unique slug"
    );

    let mut palettes = std::collections::HashSet::new();
    for preset in ThemePreset::ALL {
        // The old single-palette field still reads, landing in the row it belongs to.
        let yaml = format!("preset: {}\n", preset.slug());
        let parsed: ThemeSettings = serde_yaml::from_str(&yaml).expect("theme settings");
        let saved = if preset.is_light() {
            parsed.light
        } else {
            parsed.dark
        };
        assert_eq!(saved, preset);
        assert_eq!(parsed.chrome_opacity, 1.0);
        assert!(!parsed.blur);

        let theme = Theme::preset(preset);
        assert!(
            palettes.insert((theme.app, theme.content)),
            "{} repeats another preset's app/content colors",
            preset.slug()
        );
    }
}

/// The name a preset is written under is the name the config reads.
///
/// `slug` is a hand-written list, so this is what stops it from drifting away from the
/// serde name the config file actually carries.
#[test]
fn the_slug_is_the_name_the_config_reads() {
    for preset in ThemePreset::ALL {
        let written = serde_yaml::to_string(&preset).expect("the preset's name");
        assert_eq!(
            written.trim(),
            preset.slug(),
            "{preset:?} is written under another name"
        );
    }
}

#[test]
fn preset_rows_split_into_dark_and_light() {
    let light: Vec<&str> = ThemePreset::ALL
        .into_iter()
        .filter(|preset| preset.is_light())
        .map(ThemePreset::slug)
        .collect();
    assert_eq!(
        light,
        [
            "light",
            "solarized-light",
            "gruvbox-light",
            "one-light",
            "catppuccin-latte",
            "rose-pine-dawn",
            "ayu-mirage",
            "github-light",
        ]
    );
}
