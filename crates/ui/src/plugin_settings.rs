//! The plugin approval and install settings page.
//!
//! The renderer is self-contained: it receives the rows the host already gathered and two
//! callbacks. It never reaches into the supervisor, so the settings window can compose it
//! without a plugin host crossed into this module.
//!
//! The capability review is the one thing the page asks the window to do: the callback it
//! is given names a plugin and nothing else, so the request travels in the plugin's row.
//!
//! The module is split by concern: `rows` holds the row model and the actions the page
//! reports, `page` the page and content shells, `card` one plugin's card and controls,
//! `review` the capability review entity, and `tests` the render coverage.

mod card;
mod page;
mod review;
mod rows;
#[cfg(test)]
mod tests;

pub(crate) use page::plugin_settings_content;
pub use page::plugin_settings_page;
pub use review::{CancelAction, CapabilityReview, GrantAction};
pub use rows::{CapabilityRequest, CapabilityRequestCell, PluginRow};
