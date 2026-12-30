//! The window's colors, type scale, and spacing: presets, config overrides, and the active
//! palette.
//!
//! The active theme lives in a thread-local because every render helper in the chrome reads
//! colors without threading an app context through. GPUI paints a window on one thread, so the
//! value is window-wide in practice. `activate` is called at startup and whenever settings are
//! saved.
//!
//! The module is split by concern: `presets` holds the built-in palettes, `settings` the
//! config file's theme block, `palette` the resolved colors and the runtime copy of them,
//! `syntax` the highlighter theme, and `layout` the chrome's spacing.
//!
//! Only the config block leaves the crate: the crate root re-exports `Settings`, whose public
//! `theme` field carries a `ThemeSettings`, so that one type has to stay reachable from
//! outside. The palettes, the resolved colors, and the spacing are the window's own business.

mod layout;
mod palette;
mod presets;
mod settings;
mod syntax;

// The crate root re-exports `Settings`, whose public `theme` field is a `ThemeSettings`, so
// this is the one item in the module that other crates can name.
pub use settings::ThemeSettings;

pub(crate) use layout::{
    DOC_LINE_HEIGHT, DOC_SIZE, PANEL_MARGIN, PANEL_RADIUS, RADIUS, ROW_HEIGHT, SIDEBAR_RAIL_WIDTH,
    SIDEBAR_WIDTH, SMALL_SIZE, SWITCHER_BOTTOM, SWITCHER_RADIUS, SWITCHER_TOP, SWITCHER_WIDTH,
    TAB_FILLET, TAB_RADIUS, TAB_STRIP_HEIGHT, UI_SIZE,
};
pub(crate) use palette::{
    Theme, accent, activate, ansi_palette, app, blur_enabled, border, busy, chrome, chrome_opacity,
    color, content, dim, doc_border, doc_code_bg, doc_link, doc_muted, doc_table_head, doc_text,
    elevated_tab, error, is_light, logo_tints, muted, on_accent, overlay, surface, surface_hover,
    swatch, terminal_fg, text, tone,
};
pub(crate) use presets::ThemePreset;
pub(crate) use settings::{Appearance, MIN_CHROME_OPACITY};
pub(crate) use syntax::highlight_theme;
