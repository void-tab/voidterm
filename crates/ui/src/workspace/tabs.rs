//! Workspace tabs: creation and closing, activation and focus, moving between slots and
//! spaces, pane splitting, and drag/drop handling.

use super::*;

mod activation;
mod creation;
mod helpers;
mod moving;
mod splitting;

pub(super) use self::creation::pane_needs_discard;
pub(super) use self::helpers::{active_after_move, split_key};
