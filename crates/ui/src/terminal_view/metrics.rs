use std::path::Path;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;
use vt::{Colors, Rgb, Size as TerminalSize};

use super::Frame;
use super::background;
use super::render::foreground;
use super::zoom;

/// The bundled Nerd Font, registered at startup by [`crate::workspace::run`].
///
/// Programs draw their UI with Nerd Font icon codepoints. A face that does not cover
/// them leaves the glyphs blank, and GPUI's shaper falls back to walking every installed
/// face for a glyph no earlier candidate covers — seconds of frozen frames on a machine
/// with thousands of fonts, once per novel codepoint.
///
/// The font is in the binary, so the grid is the same on every machine, the way Ghostty
/// ships its own. The files are the Nerd Fonts 3.4.0 patches of JetBrains Mono
/// (`NerdFonts-LICENSE` and `JetBrainsMonoNerdFontMono-OFL.txt` beside them). The
/// "Mono" variant is the one without ligatures, which a grid of cells cannot have.
pub(crate) const NERD_FONT: &[u8] =
    include_bytes!("../../assets/fonts/JetBrainsMonoNerdFontMono-Regular.ttf");

/// The bold face of the bundled font, for the cells a program marks bold.
pub(crate) const NERD_FONT_BOLD: &[u8] =
    include_bytes!("../../assets/fonts/JetBrainsMonoNerdFontMono-Bold.ttf");

/// The family the bundled faces register under.
pub(crate) const NERD_FAMILY: &str = "JetBrainsMono Nerd Font Mono";

/// The bundled symbol/script fallback, registered at startup beside the Nerd Font.
///
/// Nerd Fonts patches icons into JetBrains Mono, not every Unicode symbol: arrows
/// like `⇡`, media controls like `⏺`, stars and check marks are missing and would
/// otherwise go to whatever proportional face the system's fallback picks. Adwaita
/// Mono covers those symbols and a broad set of scripts at the same 0.6em advance
/// as JetBrains Mono, so the fallback stays on the terminal's cell grid everywhere.
/// The file is Adwaita Mono 34.1.0 (`AdwaitaMono-LICENSE` beside it).
pub(crate) const FALLBACK_FONT: &[u8] =
    include_bytes!("../../assets/fonts/AdwaitaMono-Regular.ttf");

/// The family the bundled fallback face registers under.
pub(crate) const FALLBACK_FAMILY: &str = "Adwaita Mono";

/// The monospace families a machine may have, most likely first.
///
/// The platform's own face comes last: it is not monospace, but a machine with
/// no monospace font at all is better served by it than by no glyphs.
const SYSTEM_MONO_FAMILIES: &[&str] = &[
    "Noto Sans Mono",
    "Liberation Mono",
    "DejaVu Sans Mono",
    "Ubuntu Mono",
    ".SystemUIFont",
];

/// The process name a terminal is titled after: the executable's file name, so
/// `/usr/bin/zsh` and `zsh` both name the tab `zsh`.
pub(super) fn shell_name(shell: &str) -> String {
    Path::new(shell)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "shell".to_owned())
}

/// The font and a fresh 80×24 terminal's cell geometry for a new pane.
pub(super) fn pane_metrics(cx: &App) -> (Font, Pixels, Size<Pixels>, TerminalSize) {
    let font = terminal_font(cx);
    let font_size = px(zoom::font_size());
    let cell = cell_metrics(&font, font_size, cx);
    let size = TerminalSize::new(
        80,
        24,
        cell.width.as_f32() as u32,
        cell.height.as_f32() as u32,
    );
    (font, font_size, cell, size)
}

/// The terminal's font: the bundled Nerd Font, then the bundled symbol fallback,
/// then the machine's monospace family for scripts neither bundled face carries.
///
/// The fallbacks list keeps common symbols on a bundled, grid-matched face instead
/// of whatever the system's fallback selects; the system monospace face stays last
/// for CJK and other scripts the binary does not ship.
pub(super) fn terminal_font(cx: &App) -> Font {
    let primary = mono_font_family(cx);
    let fallback = system_mono_family(cx);
    let mut fallbacks = Vec::with_capacity(2);
    if primary.as_ref() != FALLBACK_FAMILY {
        fallbacks.push(FALLBACK_FAMILY.to_owned());
    }
    if fallback != primary && fallback.as_ref() != FALLBACK_FAMILY {
        fallbacks.push(fallback.to_string());
    }
    let mut font = font(primary);
    if !fallbacks.is_empty() {
        font.fallbacks = Some(FontFallbacks::from_fonts(fallbacks));
    }
    font
}

/// The monospace family the app draws with: the bundled Nerd Font.
///
/// The font is in the binary, so it resolves on every machine.
pub(crate) fn mono_font_family(cx: &App) -> SharedString {
    let mut candidates = vec![SharedString::from(NERD_FAMILY)];
    candidates.extend(system_mono_candidates(cx));
    probe_family(cx, &candidates)
}

/// The machine's own monospace family, behind the bundled font in the terminal's
/// fallback chain.
fn system_mono_family(cx: &App) -> SharedString {
    probe_family(cx, &system_mono_candidates(cx))
}

/// The monospace families the machine may have, most likely first.
///
/// The theme's family leads, unless it is the bundled font: a fallback to the primary
/// is a fallback to nothing.
fn system_mono_candidates(cx: &App) -> Vec<SharedString> {
    let mut candidates = Vec::new();
    let themed = cx.theme().mono_font_family.clone();
    if themed.as_str() != NERD_FAMILY {
        candidates.push(themed);
    }
    candidates.extend(
        SYSTEM_MONO_FAMILIES
            .iter()
            .map(|family| SharedString::from(*family)),
    );
    candidates
}

/// The first candidate the machine has a face for.
///
/// GPUI does not fall back when a family is missing: layout simply produces no glyphs,
/// so probe the family and keep the one that resolves to itself. A family that resolves
/// to another face is missing, and its text would be drawn in that face instead.
fn probe_family(cx: &App, candidates: &[SharedString]) -> SharedString {
    let system = cx.text_system();
    for candidate in candidates {
        let font_id = system.resolve_font(&font(candidate.clone()));
        let resolved = system
            .get_font_for_id(font_id)
            .map(|resolved| resolved.family);
        if resolved.as_deref() == Some(candidate.as_str()) {
            return candidate.clone();
        }
    }
    candidates
        .last()
        .cloned()
        .unwrap_or_else(|| SharedString::from(".SystemUIFont"))
}

/// Cell metrics from the resolved font.
///
/// The width is the advance of one glyph. The height is the line box: GPUI's
/// ascent-plus-descent measures this family at about 0.73 em, which clips glyphs when used
/// as a terminal row height, so the box is the usual terminal 1.35 em.
pub(super) fn cell_metrics(font: &Font, font_size: Pixels, cx: &App) -> Size<Pixels> {
    let system = cx.text_system();
    let font_id = system.resolve_font(font);
    let width = system
        .advance(font_id, font_size, 'M')
        .map(|size| size.width)
        .unwrap_or(px(8.0));
    let height = px((font_size.as_f32() * 1.35).round());
    Size {
        width: width.max(px(1.0)),
        height: height.max(px(1.0)),
    }
}

pub(super) fn empty_frame(cell: Size<Pixels>, font_size: Pixels) -> Frame {
    Frame {
        cell,
        font_size,
        colors: Colors {
            background: background(),
            foreground: foreground(),
            cursor: None,
            palette: [Rgb::default(); 256],
        },
        background: background(),
        cursor: None,
        scroll: px(0.0),
        first_screen_row: 0,
        rows: Vec::new(),
    }
}
