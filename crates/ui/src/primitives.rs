//! The window's shared visual primitives: bars, cards, buttons, fields, dialogs, and states.
//!
//! Every control reads its ink, surfaces, borders, and radii from the active theme, so the
//! same button looks at home in a toolbar, a stage row, a settings page, or a modal and follows
//! every palette without per-view color choices. Views own layout and behavior; they hand the
//! decoration to these pieces so spacing and emphasis do not drift between panes.
//!
//! The language is quiet and instrument-like: 4 px corners, hairline borders, plain icons,
//! inline status dots, and accent reserved for primary actions, selection, and focus. A
//! toolbar is 38 px tall, a control is 26 px (22 px compact), a form input is 32 px, and a
//! search field is 36 px.

mod controls;
mod fields;
mod layout;
mod motion;
mod overlays;

pub(crate) use controls::*;
pub(crate) use fields::*;
pub(crate) use layout::*;
pub(crate) use motion::*;
pub(crate) use overlays::*;
