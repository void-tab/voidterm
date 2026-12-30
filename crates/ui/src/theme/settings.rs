//! The theme block of `config.yaml`: which palette the window follows, and the colors that
//! layer on top of it.

use serde::{Deserialize, Serialize};

use super::palette::Theme;
use super::presets::ThemePreset;

/// The lowest chrome opacity the settings slider offers. Below this, text over a busy desktop is
/// unreadable.
pub(crate) const MIN_CHROME_OPACITY: f32 = 0.4;

/// Which saved palette the window follows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Appearance {
    /// Follow the operating system's light or dark preference.
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    /// Every mode, in settings-menu order.
    pub(crate) const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    /// The name shown in the settings menu.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    /// Whether the window is dark under this mode.
    pub(crate) fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

/// A per-role color override from `config.yaml`. Values are `#rrggbb` strings; a malformed value
/// is logged and the preset's color is kept, so one typo does not reset the whole config.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ThemeOverrides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) app: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) surface: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) surface_hover: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) border: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) muted: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) dim: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) accent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) busy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) doc_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) doc_muted: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) doc_link: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) doc_border: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) doc_code_bg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) doc_table_head: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) terminal_fg: Option<String>,
}

impl ThemeOverrides {
    /// No role is overridden.
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// The theme block of `config.yaml`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ThemeSettings {
    /// Which of the two palettes the window follows.
    pub(crate) appearance: Appearance,
    /// The palette used while the window is dark.
    pub(crate) dark: ThemePreset,
    /// The palette used while the window is light.
    pub(crate) light: ThemePreset,
    /// Opacity of the sidebar, tab strip, and the gutters around the content panel.
    pub(crate) chrome_opacity: f32,
    /// Ask the compositor to blur the desktop behind translucent chrome. Wayland only; other
    /// platforms fall back to plain transparency.
    pub(crate) blur: bool,
    #[serde(skip_serializing_if = "ThemeOverrides::is_empty")]
    pub(crate) colors: ThemeOverrides,
}

impl Default for ThemeSettings {
    fn default() -> Self {
        Self {
            appearance: Appearance::System,
            dark: ThemePreset::Void,
            light: ThemePreset::Light,
            chrome_opacity: 1.0,
            blur: false,
            colors: ThemeOverrides::default(),
        }
    }
}

/// The on-disk shape. `preset` is the single-palette field from before split dark/light
/// themes; reading it picks the row it belongs in so an existing config keeps its look.
#[derive(Deserialize)]
#[serde(default)]
struct ThemeSettingsFile {
    preset: Option<ThemePreset>,
    appearance: Appearance,
    dark: ThemePreset,
    light: ThemePreset,
    chrome_opacity: f32,
    blur: bool,
    colors: ThemeOverrides,
}

impl Default for ThemeSettingsFile {
    fn default() -> Self {
        let ThemeSettings {
            appearance,
            dark,
            light,
            chrome_opacity,
            blur,
            colors,
        } = ThemeSettings::default();
        Self {
            preset: None,
            appearance,
            dark,
            light,
            chrome_opacity,
            blur,
            colors,
        }
    }
}

impl<'de> Deserialize<'de> for ThemeSettings {
    fn deserialize<Deserializer>(deserializer: Deserializer) -> Result<Self, Deserializer::Error>
    where
        Deserializer: serde::Deserializer<'de>,
    {
        let file = ThemeSettingsFile::deserialize(deserializer)?;
        let (dark, light) = match file.preset {
            Some(preset) if preset.is_light() => (file.dark, preset),
            Some(preset) => (preset, file.light),
            None => (file.dark, file.light),
        };
        Ok(Self {
            appearance: file.appearance,
            dark,
            light,
            chrome_opacity: file.chrome_opacity,
            blur: file.blur,
            colors: file.colors,
        })
    }
}

impl ThemeSettings {
    /// Whether this block can be omitted from the config file.
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The palette these settings resolve to. `system_dark` is the window's appearance when
    /// [`Appearance::System`] is selected.
    pub(crate) fn resolve(&self, system_dark: bool) -> Theme {
        let preset = if self.appearance.is_dark(system_dark) {
            self.dark
        } else {
            self.light
        };
        let mut theme = Theme::preset(preset);
        theme.apply_overrides(&self.colors);
        theme.chrome_opacity = if self.chrome_opacity.is_finite() {
            self.chrome_opacity.clamp(MIN_CHROME_OPACITY, 1.0)
        } else {
            1.0
        };
        // Blur only has meaning while something is translucent.
        theme.blur = self.blur && theme.chrome_opacity < 1.0;
        theme
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::presets::{LIGHT, NORD, SOLARIZED_LIGHT, VOID};

    #[test]
    fn overrides_layer_on_the_preset_they_name() {
        let mut settings = ThemeSettings {
            appearance: Appearance::Light,
            ..ThemeSettings::default()
        };
        settings.colors.accent = Some("#ff00aa".to_owned());
        let theme = settings.resolve(true);
        assert_eq!(theme.accent, 0xff00aa);
        assert_eq!(theme.app, LIGHT.app);
        assert_eq!(theme.text, LIGHT.text);
    }

    #[test]
    fn a_malformed_override_keeps_the_preset_color() {
        let mut settings = ThemeSettings::default();
        settings.colors.app = Some("not-a-color".to_owned());
        settings.colors.content = Some("#202020".to_owned());
        let theme = settings.resolve(true);
        assert_eq!(theme.app, VOID.app);
        assert_eq!(theme.content, 0x202020);
    }

    #[test]
    fn opacity_is_clamped_and_blur_needs_transparency() {
        let settings = ThemeSettings {
            chrome_opacity: 0.1,
            blur: true,
            ..ThemeSettings::default()
        };
        let theme = settings.resolve(true);
        assert_eq!(theme.chrome_opacity, MIN_CHROME_OPACITY);
        assert!(theme.blur);

        let settings = ThemeSettings {
            chrome_opacity: 1.0,
            blur: true,
            ..ThemeSettings::default()
        };
        assert!(!settings.resolve(true).blur);
    }

    #[test]
    fn system_appearance_follows_the_window() {
        let settings = ThemeSettings {
            appearance: Appearance::System,
            dark: ThemePreset::Nord,
            light: ThemePreset::SolarizedLight,
            ..ThemeSettings::default()
        };
        assert_eq!(settings.resolve(true).app, NORD.app);
        assert_eq!(settings.resolve(false).app, SOLARIZED_LIGHT.app);

        let pinned = ThemeSettings {
            appearance: Appearance::Light,
            ..settings.clone()
        };
        assert_eq!(pinned.resolve(true).app, SOLARIZED_LIGHT.app);
        let pinned = ThemeSettings {
            appearance: Appearance::Dark,
            ..settings
        };
        assert_eq!(pinned.resolve(false).app, NORD.app);
    }

    #[test]
    fn the_saved_theme_block_round_trips() {
        let settings = ThemeSettings {
            appearance: Appearance::Light,
            dark: ThemePreset::Nord,
            light: ThemePreset::SolarizedLight,
            chrome_opacity: 0.8,
            blur: true,
            colors: ThemeOverrides {
                accent: Some("#ff00aa".to_owned()),
                ..ThemeOverrides::default()
            },
        };
        let yaml = serde_yaml::to_string(&settings).expect("serialized theme");
        assert!(!yaml.contains("preset:"), "the legacy field is not written");
        let parsed: ThemeSettings = serde_yaml::from_str(&yaml).expect("parsed theme");
        assert_eq!(parsed, settings);
    }
}
