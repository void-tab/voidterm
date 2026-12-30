//! The voidterm window: GPUI Kit chrome and the terminal pane.

mod brand;
mod broadcast;
mod code_pane;
mod code_view;
pub mod commands;
mod control;
pub use control::call as control_call;
mod context_menu;
mod document_pane;
mod drag;
mod file_icon;
mod images;
mod layout_motion;
mod markdown_view;
mod marks;
mod media;
mod notify;
mod open;
pub mod plugin_jobs;
pub mod plugin_services;
pub mod plugin_settings;
pub mod plugin_state;
pub mod plugin_transfers;
pub mod plugin_ui;
pub mod plugin_view;
mod primitives;
mod project;
mod project_store;
mod remote_fs;
mod settings;
mod shortcuts;
mod showcase;
mod sidebar;
mod snippets;
mod ssh;
mod ssh_agent;
mod stamp;
mod status;
mod status_bar;
mod tab_strip;
mod terminal_view;
#[cfg(test)]
mod test_support;
pub mod theme;
pub mod variables;
mod workspace;

pub use markdown_editor::FenceMeta;
pub use project::{PathSpace, Project};
pub use settings::{Launch, Settings, launch, launch_with};
pub use showcase::run_primitives_showcase;
/// The capture file format: a header line plus the bytes a program produced.
pub use snippets::{CaptureHeader, CaptureMode, capture_header, capture_payload};
pub use workspace::run;
