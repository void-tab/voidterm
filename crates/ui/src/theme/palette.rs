//! The resolved palette: the colors a window paints with, and the copy of them that the
//! render helpers read.

use std::cell::RefCell;

use gpui_kit::Rgba;
use plugin::view::Tone;

use super::presets::{self, ThemePreset};
use super::settings::ThemeOverrides;

/// A resolved palette plus the two chrome-compositing knobs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Theme {
    /// Window and chrome background.
    pub(crate) app: u32,
    /// The content panel: document page and terminal grid share it.
    pub(crate) content: u32,
    /// Active rows, menus, and other raised surfaces.
    pub(crate) surface: u32,
    /// Hover on a raised surface.
    pub(crate) surface_hover: u32,
    pub(crate) border: u32,
    pub(crate) text: u32,
    pub(crate) muted: u32,
    pub(crate) dim: u32,
    pub(crate) accent: u32,
    /// Busy spinner on a tab.
    pub(crate) busy: u32,
    pub(crate) error: u32,

    /// The document's reading typography: softer than the chrome, as in Obsidian.
    pub(crate) doc_text: u32,
    pub(crate) doc_muted: u32,
    pub(crate) doc_link: u32,
    pub(crate) doc_border: u32,
    pub(crate) doc_code_bg: u32,
    pub(crate) doc_table_head: u32,

    /// Terminal default foreground; the background is [`Theme::content`].
    pub(crate) terminal_fg: u32,

    /// The space swatch palette.
    pub(crate) swatches: [u32; 6],

    /// Alpha applied to [`Theme::app`] where it is the window background.
    pub(crate) chrome_opacity: f32,
    pub(crate) blur: bool,
}

impl Theme {
    /// The built-in palette, before overrides and chrome settings.
    pub(crate) fn preset(preset: ThemePreset) -> Self {
        match preset {
            ThemePreset::Void => presets::VOID,
            ThemePreset::Light => presets::LIGHT,
            ThemePreset::Sepia => presets::SEPIA,
            ThemePreset::Nord => presets::NORD,
            ThemePreset::Dracula => presets::DRACULA,
            ThemePreset::Gruvbox => presets::GRUVBOX,
            ThemePreset::TokyoNight => presets::TOKYO_NIGHT,
            ThemePreset::Catppuccin => presets::CATPPUCCIN,
            ThemePreset::OneDark => presets::ONE_DARK,
            ThemePreset::AyuDark => presets::AYU_DARK,
            ThemePreset::Kanagawa => presets::KANAGAWA,
            ThemePreset::RosePine => presets::ROSE_PINE,
            ThemePreset::SolarizedDark => presets::SOLARIZED_DARK,
            ThemePreset::SolarizedLight => presets::SOLARIZED_LIGHT,
            ThemePreset::MaterialPalenight => presets::MATERIAL_PALENIGHT,
            ThemePreset::NightOwl => presets::NIGHT_OWL,
            ThemePreset::Everforest => presets::EVERFOREST,
            ThemePreset::Monokai => presets::MONOKAI,
            ThemePreset::Synthwave84 => presets::SYNTHWAVE_84,
            ThemePreset::GithubDark => presets::GITHUB_DARK,
            ThemePreset::GruvboxLight => presets::GRUVBOX_LIGHT,
            ThemePreset::OneLight => presets::ONE_LIGHT,
            ThemePreset::CatppuccinLatte => presets::CATPPUCCIN_LATTE,
            ThemePreset::RosePineDawn => presets::ROSE_PINE_DAWN,
            ThemePreset::AyuMirage => presets::AYU_MIRAGE,
            ThemePreset::GithubLight => presets::GITHUB_LIGHT,
        }
    }

    /// Layer the config file's color overrides on top of the palette.
    pub(super) fn apply_overrides(&mut self, overrides: &ThemeOverrides) {
        self.app = override_color(&overrides.app, self.app);
        self.content = override_color(&overrides.content, self.content);
        self.surface = override_color(&overrides.surface, self.surface);
        self.surface_hover = override_color(&overrides.surface_hover, self.surface_hover);
        self.border = override_color(&overrides.border, self.border);
        self.text = override_color(&overrides.text, self.text);
        self.muted = override_color(&overrides.muted, self.muted);
        self.dim = override_color(&overrides.dim, self.dim);
        self.accent = override_color(&overrides.accent, self.accent);
        self.busy = override_color(&overrides.busy, self.busy);
        self.error = override_color(&overrides.error, self.error);
        self.doc_text = override_color(&overrides.doc_text, self.doc_text);
        self.doc_muted = override_color(&overrides.doc_muted, self.doc_muted);
        self.doc_link = override_color(&overrides.doc_link, self.doc_link);
        self.doc_border = override_color(&overrides.doc_border, self.doc_border);
        self.doc_code_bg = override_color(&overrides.doc_code_bg, self.doc_code_bg);
        self.doc_table_head = override_color(&overrides.doc_table_head, self.doc_table_head);
        self.terminal_fg = override_color(&overrides.terminal_fg, self.terminal_fg);
    }
}

fn override_color(value: &Option<String>, current: u32) -> u32 {
    let Some(text) = value else {
        return current;
    };
    match parse_hex(text) {
        Ok(color) => color,
        Err(error) => {
            tracing::warn!(
                "theme: ignoring invalid color {text:?} ({error}); keeping #{current:06x}"
            );
            current
        }
    }
}

/// Parse a `#rrggbb` or `rrggbb` config color.
fn parse_hex(text: &str) -> Result<u32, String> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("expected #rrggbb, got {text:?}"));
    }
    u32::from_str_radix(digits, 16)
        .map_err(|error| format!("expected #rrggbb, got {text:?}: {error}"))
}

thread_local! {
    static ACTIVE: RefCell<Theme> = const { RefCell::new(presets::VOID) };
}

fn with_active<R>(read: impl FnOnce(&Theme) -> R) -> R {
    ACTIVE.with(|slot| read(&slot.borrow()))
}

/// Make `theme` the palette for subsequent frames on this thread.
pub(crate) fn activate(theme: Theme) {
    ACTIVE.with(|slot| *slot.borrow_mut() = theme);
}

/// The palette active on this thread.
pub(super) fn active() -> Theme {
    with_active(|theme| *theme)
}

macro_rules! color_getter {
    ($($name:ident => $field:ident),* $(,)?) => {
        $(
            /// The active theme's color for this role.
            pub(crate) fn $name() -> u32 {
                with_active(|theme| theme.$field)
            }
        )*
    };
}

color_getter!(
    app => app,
    content => content,
    surface => surface,
    surface_hover => surface_hover,
    border => border,
    text => text,
    muted => muted,
    dim => dim,
    accent => accent,
    busy => busy,
    error => error,
    doc_text => doc_text,
    doc_muted => doc_muted,
    doc_link => doc_link,
    doc_border => doc_border,
    doc_code_bg => doc_code_bg,
    doc_table_head => doc_table_head,
    terminal_fg => terminal_fg,
);

/// The status-dot and badge tint for a plugin view's tone.
pub(crate) fn tone(tone: Tone) -> u32 {
    match tone {
        Tone::Neutral => muted(),
        Tone::Info => doc_link(),
        Tone::Success => accent(),
        Tone::Warning => busy(),
        Tone::Error => error(),
    }
}

/// The 16 ANSI colors, derived from the active palette: the semantic hues, black and
/// white from the foreground/background pair, and brighter variants for the high-intensity
/// range (darkened instead on light palettes so they keep contrast against the page).
pub(crate) fn ansi_palette() -> [u32; 16] {
    let theme = active();
    let light = luminance(theme.content) > 0.5;
    let [blue, cyan, green, yellow, pink, purple] = theme.swatches;
    let black = if light {
        theme.terminal_fg
    } else {
        mix(theme.content, theme.terminal_fg, 0.10)
    };
    let white = if light {
        theme.muted
    } else {
        theme.terminal_fg
    };
    let magenta = if pink != theme.error && pink != yellow {
        pink
    } else {
        purple
    };
    let bright_black = if light { theme.dim } else { theme.muted };
    let bright = |color: u32| {
        if light {
            mix(color, theme.terminal_fg, 0.16)
        } else {
            mix(color, 0xffffff, 0.22)
        }
    };
    let bright_white = if light {
        mix(theme.muted, theme.content, 0.45)
    } else {
        mix(theme.terminal_fg, 0xffffff, 0.45)
    };
    let base = [
        black,
        theme.error,
        green,
        yellow,
        blue,
        magenta,
        cyan,
        white,
    ];
    let mut used = Vec::with_capacity(16);
    let mut out = [0u32; 16];
    for (slot, color) in out.iter_mut().zip(base.into_iter().chain([
        bright_black,
        bright(theme.error),
        bright(green),
        bright(yellow),
        bright(blue),
        bright(magenta),
        bright(cyan),
        bright_white,
    ])) {
        // The theme's six swatches and semantic colors occasionally collide (a preset
        // may reuse one hue for two roles). Keep ANSI slots distinguishable by nudging
        // a duplicate toward the palette's contrast pole.
        let pole = if light { 0x000000 } else { 0xffffff };
        let mut amount = 0.12;
        let mut distinct = color;
        while used.contains(&distinct) && amount < 1.0 {
            distinct = mix(color, pole, amount);
            amount += 0.12;
        }
        used.push(distinct);
        *slot = distinct;
    }
    out
}

#[cfg(test)]
mod ansi_tests {
    use super::*;
    use crate::theme::{ThemePreset, settings::ThemeSettings};

    #[test]
    fn every_preset_gets_sixteen_distinct_ansi_colors() {
        for preset in ThemePreset::ALL {
            let mut theme = Theme::preset(preset);
            theme.apply_overrides(&ThemeSettings::default().colors);
            activate(theme);
            let colors = ansi_palette();
            let unique: std::collections::HashSet<u32> = colors.into_iter().collect();
            assert_eq!(
                unique.len(),
                16,
                "{preset:?} produced duplicate ANSI colors: {colors:?}"
            );
        }
        activate(Theme::preset(ThemePreset::Void));
    }
}

/// The muted red a tab wears while its foreground process runs with elevated privileges.
///
/// Derived from the palette's error red and grounded in the app chrome, so it reads as a
/// warning in every preset without shouting over the terminal content.
pub(crate) fn elevated_tab() -> u32 {
    mix(error(), app(), 0.5)
}

/// Ink drawn over an accent fill: near-black on a light accent, white on a dark one.
pub(crate) fn on_accent() -> u32 {
    if luminance(accent()) > 0.55 {
        0x111111
    } else {
        0xffffff
    }
}

/// The brand mark's base tone on light palettes: the website's light-mode accent blue.
///
/// The desktop Light preset's accent is green, but the site draws the mark blue on its light
/// palette, so the mark keeps that brand blue on light chrome while the rest of the chrome
/// still follows the active theme's accent.
const LOGO_LIGHT_BASE: u32 = 0x385fa8;

/// The two tones of the mark: its base tone and that tone washed toward the foreground.
///
/// The mark is two overlapping faces, so the pair has to read as two tones in every palette.
/// Dark palettes take the base from the active accent so the mark follows the window's colors;
/// light palettes take the website's light brand blue. The second face leans on the foreground,
/// which contrasts with the chrome by definition.
pub(crate) fn logo_tints() -> (u32, u32) {
    let base = if is_light() {
        LOGO_LIGHT_BASE
    } else {
        accent()
    };
    let washed = mix(base, text(), 0.45);
    if washed != base {
        return (base, washed);
    }
    // An accent that matches the foreground would collapse the mark to one tone; mix toward
    // the opposite pole instead.
    let pole = if luminance(base) > 0.5 {
        0x000000
    } else {
        0xffffff
    };
    (base, mix(base, pole, 0.45))
}

/// Blend `from` toward `to` by `amount`, in sRGB.
fn mix(from: u32, to: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let a = (from >> shift) & 0xff;
        let b = (to >> shift) & 0xff;
        let value = a as f32 + (b as f32 - a as f32) * amount;
        (value.round().clamp(0.0, 255.0) as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// The chrome background with the configured opacity baked into its alpha. Use this instead of
/// [`app`] for root, sidebar, and tab-strip backgrounds; keep opaque surfaces opaque.
pub(crate) fn chrome() -> Rgba {
    color(app()).opacity(chrome_opacity())
}

/// The dimming layer behind dialogs, independent of chrome opacity.
pub(crate) fn overlay() -> Rgba {
    color(app()).opacity(0.72)
}

/// The configured chrome opacity, 0.4–1.0.
pub(crate) fn chrome_opacity() -> f32 {
    with_active(|theme| theme.chrome_opacity)
}

/// Whether the compositor should blur behind the translucent chrome.
pub(crate) fn blur_enabled() -> bool {
    with_active(|theme| theme.blur)
}

/// Whether the content page is light, for the component layer's theme mode.
pub(crate) fn is_light() -> bool {
    luminance(content()) > 0.5
}

/// The perceived brightness of a color, on the scale the light/dark split uses.
pub(super) fn luminance(hex: u32) -> f32 {
    let r = ((hex >> 16) & 0xff) as f32 / 255.0;
    let g = ((hex >> 8) & 0xff) as f32 / 255.0;
    let b = (hex & 0xff) as f32 / 255.0;
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// A color from the palette's `rrggbb` hex, opaque.
pub(crate) fn color(hex: u32) -> Rgba {
    Rgba {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

/// A stable per-space color: the same slug always lands on the same swatch.
pub(crate) fn swatch(slug: &str) -> u32 {
    // FNV-1a, 64-bit.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in slug.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let swatches = with_active(|theme| theme.swatches);
    swatches[(hash % swatches.len() as u64) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::presets::ThemePreset;

    #[test]
    fn a_hex_color_accepts_an_optional_hash() {
        assert_eq!(parse_hex("#101114"), Ok(0x101114));
        assert_eq!(parse_hex("7EE787"), Ok(0x7ee787));
        assert!(parse_hex("#12345").is_err());
        assert!(parse_hex("#zzzzzz").is_err());
    }

    #[test]
    fn the_mark_is_two_tones_that_follow_the_theme() {
        for preset in ThemePreset::ALL {
            activate(Theme::preset(preset));
            let (base, washed) = logo_tints();
            assert_ne!(base, washed, "{} draws the mark in one tone", preset.slug());
            let expected = if preset.is_light() {
                // The website's light-mode accent: the mark stays blue on light chrome.
                0x385fa8
            } else {
                Theme::preset(preset).accent
            };
            assert_eq!(
                base,
                expected,
                "{} draws the mark in the expected base tone",
                preset.slug()
            );
        }
    }

    #[test]
    fn the_elevated_tab_tint_is_muted_red() {
        for preset in ThemePreset::ALL {
            activate(Theme::preset(preset));
            let tint = elevated_tab();
            assert_ne!(
                tint,
                error(),
                "{} uses the unmuted error red",
                preset.slug()
            );
            assert_ne!(tint, app(), "{} has no elevated tint", preset.slug());
        }
    }

    #[test]
    fn the_light_mark_is_the_websites_blue_not_the_green_accent() {
        activate(Theme::preset(ThemePreset::Light));
        let (base, washed) = logo_tints();
        assert_eq!(base, 0x385fa8);
        assert_ne!(
            base,
            accent(),
            "the light mark fell back to the green accent"
        );
        assert_eq!(washed, mix(0x385fa8, text(), 0.45));
    }

    #[test]
    fn the_mark_stays_two_tone_when_the_accent_matches_the_text() {
        let mut theme = Theme::preset(ThemePreset::Void);
        theme.accent = theme.text;
        activate(theme);
        let (base, washed) = logo_tints();
        assert_ne!(base, washed, "the mark collapses to one tone");
    }
}
