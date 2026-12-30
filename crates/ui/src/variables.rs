//! The project's variables: a typed key-value store the user edits and the plugins read.
//!
//! The values live in `.voidterm/vars.toml`, beside the project's other state. A window
//! without a project keeps them in memory: there is no file to write them to.
//!
//! Every variable has a kind, so the settings page knows what to draw and a plugin that
//! reads one gets the type it declared. A variable may also offer a list of values, and
//! then the user picks one of them instead of typing.
//!
//! Writing is debounced: a burst of edits is one write, not one per keystroke, and the
//! write runs off the window's thread, so that typing never waits for the disk.
//!
//! The module is split by concern: `model` holds one variable, `store` the shared store
//! and its debounced write, and `file` the `vars.toml` format and its atomic write.

mod file;
mod model;
mod store;
#[cfg(test)]
mod tests;

pub use model::Variable;
pub use store::VariableStore;
