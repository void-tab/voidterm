//! The chrome's type scale and spacing.
//!
//! The numbers live here rather than in the palette because they describe the window's
//! shape, not its colors: a palette swap must not move anything.

/// The document's body size and line height; the heading scale is relative to it.
pub(crate) const DOC_SIZE: f32 = 16.0;
/// The document's line height, as a multiple of the body size.
pub(crate) const DOC_LINE_HEIGHT: f32 = 1.65;

/// The sidebar's width when it is open.
pub(crate) const SIDEBAR_WIDTH: f32 = 232.0;
/// The secondary workspace switcher panel's width, when it is open.
pub(crate) const SWITCHER_WIDTH: f32 = 220.0;
/// The attached switcher pill's top inset: the same top edge as the main content panel below
/// the tab strip.
pub(crate) const SWITCHER_TOP: f32 = TAB_STRIP_HEIGHT;
/// The attached switcher pill's bottom inset: the same bottom margin as the main content panel.
pub(crate) const SWITCHER_BOTTOM: f32 = PANEL_MARGIN;
/// The attached switcher pill's rounded end.
pub(crate) const SWITCHER_RADIUS: f32 = 18.0;
/// The folded sidebar's strip: one 28 px icon column with 8 px of padding on each side, so the
/// project mark and the space icons sit level with the tab strip's controls.
pub(crate) const SIDEBAR_RAIL_WIDTH: f32 = 44.0;
/// The tab strip's height.
pub(crate) const TAB_STRIP_HEIGHT: f32 = 34.0;
/// A row in a list, a menu, or the sidebar.
pub(crate) const ROW_HEIGHT: f32 = 28.0;
/// The corner radius of the chrome's small surfaces.
pub(crate) const RADIUS: f32 = 6.0;
/// The content panel's corner radius.
pub(crate) const PANEL_RADIUS: f32 = 10.0;
/// Gap between the panel and the window's right and bottom edges.
pub(crate) const PANEL_MARGIN: f32 = 5.0;
/// The active tab's top corners.
pub(crate) const TAB_RADIUS: f32 = 7.0;
/// Concave fillet where the active tab meets the panel.
pub(crate) const TAB_FILLET: f32 = 5.0;

/// Body text in the chrome.
pub(crate) const UI_SIZE: f32 = 13.0;
/// Status bar and meta text.
pub(crate) const SMALL_SIZE: f32 = 11.0;
