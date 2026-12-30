//! The voidterm plugin contract.
//!
//! This crate has no GPUI or terminal dependency. It is shared by the host, the `voidterm` CLI,
//! and plugin SDKs, and owns:
//!
//! - [`manifest`]: `plugin.toml` parsing, validation, entry-point resolution, and the approval
//!   fingerprint.
//! - [`capability`]: the declared grants, capability checks, and filesystem scope expansion.
//! - [`protocol`]: NDJSON JSON-RPC envelopes, handshake types, method names, and framing.
//! - [`view`]: the declarative, host-rendered UI tree and its validation limits.
//! - [`install`]: install/discovery layout, approvals state, atomic copy, and safe removal.
//! - [`storage`]: per-plugin key-value storage with atomic writes and fixed limits.
//! - [`variables`]: the kinds, values, and declarations of the project's variables.
//! - [`base64`]: the base64 encoding used for binary payloads on the wire.
//! - [`hash`]: the hex encoding and digests shared with the rest of the workspace.
//!
//! The host side of the contract lives in the `plugin-host` crate.

#![deny(unsafe_code)]

pub mod base64;
pub mod capability;
pub mod contribution;
mod fsutil;
pub mod hash;
pub mod install;
pub mod manifest;
pub mod protocol;
pub mod storage;
pub mod variables;
pub mod view;

/// Serde predicates shared by the contract types.
pub(crate) mod serde_helpers {
    /// Skip a `bool` field when it is `false`.
    pub(crate) fn is_false(value: &bool) -> bool {
        !*value
    }
}

pub use base64::{Base64Error, decode as decode_base64, encode as encode_base64};
pub use capability::{
    Capabilities, Capability, CapabilityDenied, CapabilityGrant, ScopeContext, ScopeError,
};
pub use contribution::{
    CommandContext, CommandContribution, CommandId, CommandIdError, Contribution,
    ContributionError, MAX_ID_BYTES, MENU_ORDER_MAX, MENU_ORDER_MIN, MenuContext, MenuContribution,
    MenuTarget, PaneType, Predicate, SettingsPage, SidebarAction, SidebarItem, SidebarSection,
    StatusAlign, StatusItem, TerminalContext,
};
pub use install::{
    Discovery, DiscoveryProblem, InstallError, InstalledPlugin, PluginState, PluginStateFile,
};
pub use manifest::{
    Activation, CommandEntry, Compression, Entrypoint, IdError, ManifestError, PluginId,
    PluginManifest, ToolInstall, ToolKind, ToolPlatform, ToolSpec,
};
pub use protocol::{
    Id, InitializeParams, InitializeResult, MAX_LINE_BYTES, Message, Notification,
    PROTOCOL_VERSION, Request, Response, RpcError,
};
pub use storage::{PluginStorage, StorageError};
pub use variables::{
    VariableDeclaration, VariableError, VariableKind, VariableValue, is_valid_name,
};
pub use view::{Node, ViewError, ViewEvent, ViewLimits, validate_view};

/// The host API version. A plugin declares `api = <n>` in its manifest; the host accepts
/// `n <= API_VERSION`.
pub const API_VERSION: u32 = 1;

/// The manifest format version. Bumped only for incompatible changes.
pub const MANIFEST_SCHEMA: u32 = 1;
