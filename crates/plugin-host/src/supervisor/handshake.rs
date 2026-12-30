//! `host/initialize` handshake and result validation.

use std::sync::Arc;

use serde_json::json;

use plugin::protocol::{
    InitializeParams, InitializeResult, PROTOCOL_VERSION, ProjectInfo, ThemeInfo, method,
};

use super::{HANDSHAKE_TIMEOUT, HostInner, Running, project_name};
use crate::HostError;

/// Send `host/initialize`, validate the returned protocol and plugin identity, then send
/// `host/initialized`.
pub(super) fn initialize(inner: &HostInner, running: &Arc<Running>) -> Result<(), HostError> {
    let id = &running.id;
    let project_info = inner.config.project.as_ref().map(|root| ProjectInfo {
        root: root.clone(),
        name: inner
            .config
            .project_name
            .clone()
            .unwrap_or_else(|| project_name(root)),
    });
    let initialize = InitializeParams {
        protocol: PROTOCOL_VERSION,
        host_version: inner.config.host_version.clone(),
        plugin_id: id.as_str().to_owned(),
        // The effective grant: what the user approved, not what the plugin declared.
        granted: running.capabilities.clone(),
        project: project_info,
        config: json!({}),
        theme: ThemeInfo {
            dark: true,
            name: "Void".to_owned(),
        },
    };
    let params = serde_json::to_value(&initialize).map_err(|error| HostError::Protocol {
        plugin: id.clone(),
        message: error.to_string(),
    })?;

    let value = inner
        .request_on(running, method::HOST_INITIALIZE, params, HANDSHAKE_TIMEOUT)
        .map_err(|error| HostError::Handshake {
            plugin: id.clone(),
            message: error.message,
        })?;
    let result: InitializeResult =
        serde_json::from_value(value).map_err(|error| HostError::Handshake {
            plugin: id.clone(),
            message: format!("invalid initialize result: {error}"),
        })?;
    if result.protocol != PROTOCOL_VERSION {
        return Err(HostError::Handshake {
            plugin: id.clone(),
            message: format!(
                "protocol {} does not match host protocol {PROTOCOL_VERSION}",
                result.protocol
            ),
        });
    }
    if result.plugin.id != id.as_str() {
        return Err(HostError::Handshake {
            plugin: id.clone(),
            message: format!(
                "plugin identified as `{}` but was started as `{id}`",
                result.plugin.id
            ),
        });
    }
    inner
        .notify_running(running, method::HOST_INITIALIZED, json!({}))
        .map_err(|source| HostError::Protocol {
            plugin: id.clone(),
            message: source.to_string(),
        })
}
