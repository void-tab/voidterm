//! The built-in palettes: the presets the settings menu offers, and the colors each one sets.
//!
//! [`palettes`] holds the color table for every preset. The enum here is the identity the
//! settings menu and the config file carry, and it names the palette the resolved theme
//! starts from; the tests keep the two in step.

mod palettes;

use serde::{Deserialize, Serialize};

use super::palette::{Theme, luminance};

// The resolved-palette code names the tables as `presets::VOID`, `presets::LIGHT`, and so on,
// so they stay reachable at this level.
pub(super) use palettes::{
    AYU_DARK, AYU_MIRAGE, CATPPUCCIN, CATPPUCCIN_LATTE, DRACULA, EVERFOREST, GITHUB_DARK,
    GITHUB_LIGHT, GRUVBOX, GRUVBOX_LIGHT, KANAGAWA, LIGHT, MATERIAL_PALENIGHT, MONOKAI, NIGHT_OWL,
    NORD, ONE_DARK, ONE_LIGHT, ROSE_PINE, ROSE_PINE_DAWN, SEPIA, SOLARIZED_DARK, SOLARIZED_LIGHT,
    SYNTHWAVE_84, TOKYO_NIGHT, VOID,
};

/// A built-in palette. Overrides in the config file layer on top of the chosen base.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ThemePreset {
    /// The original near-black chrome with a green accent.
    #[default]
    Void,
    /// Warm off-white paper with a dark-green accent.
    Light,
    /// Dark roasted brown with an amber accent.
    Sepia,
    /// The cool blue-gray Nord palette.
    Nord,
    /// The purple-tinted Dracula palette.
    Dracula,
    /// The warm, low-contrast Gruvbox palette.
    Gruvbox,
    /// The deep blue Tokyo Night palette.
    #[serde(rename = "tokyo-night")]
    TokyoNight,
    /// The soft pastel Catppuccin palette.
    Catppuccin,
    /// The Atom One Dark palette.
    #[serde(rename = "one-dark")]
    OneDark,
    /// The warm Ayu Dark palette.
    #[serde(rename = "ayu-dark")]
    AyuDark,
    /// The muted ink-and-brass Kanagawa palette.
    Kanagawa,
    /// The dusky Rose Pine palette.
    #[serde(rename = "rose-pine")]
    RosePine,
    /// The classic Solarized Dark palette.
    #[serde(rename = "solarized-dark")]
    SolarizedDark,
    /// The classic Solarized Light palette.
    #[serde(rename = "solarized-light")]
    SolarizedLight,
    /// The violet-tinted Material Palenight palette.
    #[serde(rename = "material-palenight")]
    MaterialPalenight,
    /// The deep navy Night Owl palette.
    #[serde(rename = "night-owl")]
    NightOwl,
    /// The soft green Everforest palette.
    Everforest,
    /// The classic Monokai palette.
    Monokai,
    /// The neon Synthwave '84 palette.
    #[serde(rename = "synthwave-84")]
    Synthwave84,
    /// The GitHub dark palette.
    #[serde(rename = "github-dark")]
    GithubDark,
    /// The warm Gruvbox Light palette.
    #[serde(rename = "gruvbox-light")]
    GruvboxLight,
    /// The One Light palette.
    #[serde(rename = "one-light")]
    OneLight,
    /// The Catppuccin Latte palette.
    #[serde(rename = "catppuccin-latte")]
    CatppuccinLatte,
    /// The Rosé Pine Dawn palette.
    #[serde(rename = "rose-pine-dawn")]
    RosePineDawn,
    /// The Ayu Mirage palette.
    #[serde(rename = "ayu-mirage")]
    AyuMirage,
    /// The GitHub light palette.
    #[serde(rename = "github-light")]
    GithubLight,
}

impl ThemePreset {
    /// Every preset, in settings-menu order.
    pub(crate) const ALL: [Self; 26] = [
        Self::Void,
        Self::Light,
        Self::Sepia,
        Self::Nord,
        Self::Dracula,
        Self::Gruvbox,
        Self::TokyoNight,
        Self::Catppuccin,
        Self::OneDark,
        Self::AyuDark,
        Self::Kanagawa,
        Self::RosePine,
        Self::SolarizedDark,
        Self::MaterialPalenight,
        Self::NightOwl,
        Self::Everforest,
        Self::Monokai,
        Self::Synthwave84,
        Self::GithubDark,
        Self::SolarizedLight,
        Self::GruvboxLight,
        Self::OneLight,
        Self::CatppuccinLatte,
        Self::RosePineDawn,
        Self::AyuMirage,
        Self::GithubLight,
    ];

    /// The name shown in the settings menu.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Void => "Void",
            Self::Light => "Light",
            Self::Sepia => "Sepia",
            Self::Nord => "Nord",
            Self::Dracula => "Dracula",
            Self::Gruvbox => "Gruvbox",
            Self::TokyoNight => "Tokyo Night",
            Self::Catppuccin => "Catppuccin",
            Self::OneDark => "One Dark",
            Self::AyuDark => "Ayu Dark",
            Self::Kanagawa => "Kanagawa",
            Self::RosePine => "Rose Pine",
            Self::SolarizedDark => "Solarized Dark",
            Self::SolarizedLight => "Solarized Light",
            Self::MaterialPalenight => "Material Palenight",
            Self::NightOwl => "Night Owl",
            Self::Everforest => "Everforest",
            Self::Monokai => "Monokai",
            Self::Synthwave84 => "Synthwave '84",
            Self::GithubDark => "GitHub Dark",
            Self::GruvboxLight => "Gruvbox Light",
            Self::OneLight => "One Light",
            Self::CatppuccinLatte => "Catppuccin Latte",
            Self::RosePineDawn => "Rosé Pine Dawn",
            Self::AyuMirage => "Ayu Mirage",
            Self::GithubLight => "GitHub Light",
        }
    }

    /// The name a preset is written under in the config file.
    ///
    /// The config reads the name the serde form carries, so this hand-written list is only
    /// ever a mirror of it — `the_slug_is_the_name_the_config_reads` is what keeps the two
    /// from drifting apart. It lives in the test build because nothing in the running app
    /// needs it: the preset is written through its serde form.
    #[cfg(test)]
    pub(crate) fn slug(self) -> &'static str {
        match self {
            Self::Void => "void",
            Self::Light => "light",
            Self::Sepia => "sepia",
            Self::Nord => "nord",
            Self::Dracula => "dracula",
            Self::Gruvbox => "gruvbox",
            Self::TokyoNight => "tokyo-night",
            Self::Catppuccin => "catppuccin",
            Self::OneDark => "one-dark",
            Self::AyuDark => "ayu-dark",
            Self::Kanagawa => "kanagawa",
            Self::RosePine => "rose-pine",
            Self::SolarizedDark => "solarized-dark",
            Self::SolarizedLight => "solarized-light",
            Self::MaterialPalenight => "material-palenight",
            Self::NightOwl => "night-owl",
            Self::Everforest => "everforest",
            Self::Monokai => "monokai",
            Self::Synthwave84 => "synthwave-84",
            Self::GithubDark => "github-dark",
            Self::GruvboxLight => "gruvbox-light",
            Self::OneLight => "one-light",
            Self::CatppuccinLatte => "catppuccin-latte",
            Self::RosePineDawn => "rose-pine-dawn",
            Self::AyuMirage => "ayu-mirage",
            Self::GithubLight => "github-light",
        }
    }

    /// Whether this palette belongs in the settings menu's Light row.
    pub(crate) fn is_light(self) -> bool {
        luminance(Theme::preset(self).content) > 0.5
    }
}

#[cfg(test)]
mod tests;
