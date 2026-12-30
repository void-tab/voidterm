//! The rows the host gathers for the approval page and the actions the page reports.
//!
//! A row carries everything the page draws for one installed plugin, including the decision
//! the page writes back for the window: the callback the page is given names a plugin and
//! nothing else.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{App, Entity, Window};

use plugin::{Capability, PluginId};

use super::review::CapabilityReview;

/// Review or grant a plugin's capability set.
pub(super) type ApproveAction = Rc<dyn Fn(PluginId, &mut Window, &mut App)>;
/// Enable or disable an approved plugin.
pub(super) type ToggleAction = Rc<dyn Fn(PluginId, bool, &mut Window, &mut App)>;

/// What the user decided about a plugin's capability grant.
///
/// The page writes the decision into the plugin's row and the window reads it when the
/// user acts on the plugin: the callback the page is given names the plugin and nothing
/// else, so the decision travels with the row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CapabilityRequest {
    /// The user asked for the review of the grant before approving it.
    Review,
    /// The user approved exactly these capabilities.
    Approve(Vec<Capability>),
}

/// The cell the page and the window share for one plugin's decision.
pub type CapabilityRequestCell = Rc<RefCell<Option<CapabilityRequest>>>;

/// One installed plugin as the approval page draws it.
#[derive(Clone)]
pub struct PluginRow {
    /// The plugin's stable id.
    pub id: PluginId,
    /// The display name.
    pub name: String,
    /// The installed version.
    pub version: String,
    /// Whether the user approved its capability grant.
    pub approved: bool,
    /// Whether the user enabled it.
    pub enabled: bool,
    /// The capabilities the plugin declared.
    pub capabilities: Vec<Capability>,
    /// The capabilities the user granted, once the plugin is approved.
    ///
    /// A plugin approved with fewer capabilities than it declares may use only these.
    pub granted: Vec<Capability>,
    /// The tool names the plugin declares.
    pub tools: Vec<String>,
    /// Why the plugin could not load or approve, if it could not.
    pub problem: Option<String>,
    /// What the user asked the window to do with this plugin's capabilities.
    pub request: CapabilityRequestCell,
    /// The review of the plugin's grant, while the user answers it.
    pub review: Option<Entity<CapabilityReview>>,
}
