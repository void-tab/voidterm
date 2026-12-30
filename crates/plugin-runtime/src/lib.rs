//! Non-UI runtime services for the plugin host.
//!
//! This crate composes the mechanisms in [`net`] behind [`plugin_host::HostServices`] and
//! bridges network lifecycle events into [`auto::EventBus`]. It deliberately has no GPUI,
//! terminal, or UI dependency: the application owns rendering and injects this adapter.
//!
//! This adapter covers listeners, connections, HTTP serving, manifest-bound tools, per-plugin
//! key-value storage, and the child processes plugins start. Families that need the window
//! (terminals, sessions, clipboard, notes, transfers) are provided by the application, which
//! composes this adapter with its own implementation of [`plugin_host::HostServices`].

#![deny(unsafe_code)]

mod events;
mod fetch;
mod processes;
mod services;
mod storage;

pub use events::{BusEvents, spawn_transfer_bridge};
pub use fetch::CurlFetcher;
pub use services::{RuntimeServices, spawn_event_bridge};
