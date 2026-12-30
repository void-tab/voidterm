//! Request dispatch, capability enforcement, logs, and audit records.

use std::{io::Write as _, sync::Arc};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use plugin::{
    Capability, PluginId,
    protocol::{Request, Response, RpcError, method},
};

use super::services::{self, Family};
use super::ui;
use super::{HostInner, Running, lock};
use crate::AuditRecord;
use crate::now_ms;

impl HostInner {
    pub(super) fn handle_request(
        self: &Arc<Self>,
        running: &Arc<Running>,
        request: Request,
    ) -> Response {
        let id = request.id.clone();
        if !self.is_current(running) {
            return Response::error(id, RpcError::internal("plugin is not running"));
        }
        let method = request.method;
        let params = request.params.unwrap_or(Value::Null);
        let capability = services::capability_for_method(&method);
        // The check consults the granted set, so a plugin that declared a capability the
        // user did not grant is refused here.
        if let Some(capability) = capability
            && !running.capabilities.allows(capability)
        {
            self.record_audit(
                running.id.clone(),
                &method,
                Some(capability),
                "denied",
                None,
            );
            return Response::error(id, RpcError::capability_denied(capability.id()));
        }
        let result = self.dispatch_method(running, &method, params);
        let outcome = if result.is_ok() { "ok" } else { "error" };
        self.record_audit(running.id.clone(), &method, capability, outcome, None);
        match result {
            Ok(value) => Response::ok(id, value),
            Err(error) => Response::error(id, error),
        }
    }

    fn dispatch_method(
        self: &Arc<Self>,
        running: &Arc<Running>,
        method: &str,
        params: Value,
    ) -> Result<Value, RpcError> {
        if let Some((_, family)) = services::service_for(method) {
            let params = json!({ "method": method, "params": params });
            return match family {
                Family::Terminal => self.services.terminal(&running.id, &params),
                Family::SessionCreate => self.services.session_create(&running.id, &params),
                Family::Listener => self.services.listener(&running.id, &params),
                Family::Connection => self.services.connection(&running.id, &params),
                Family::Transfer => self.services.transfer(&running.id, &params),
                Family::Tool => self.services.tool(&running.id, &params),
                Family::Http => self.services.http(&running.id, &params),
                Family::Process => self.services.process(&running.id, &params),
                Family::Notes => self.services.notes(&running.id, &params),
                Family::Clipboard => self.services.clipboard(&running.id, &params),
                Family::Storage => self.services.storage(&running.id, &params),
                Family::Variables => self.services.variables(&running.id, &params),
                Family::Events => ui::events(self, running, &params),
            };
        }

        match method {
            method::HOST_INFO => Ok(self.host_info(running)),
            method::HOST_LOG | method::LOG_EMIT => {
                let log: LogParams = parse_params(params)?;
                self.log_line(running, &log);
                Ok(json!({}))
            }
            _ => ui::dispatch(self, running, method, params),
        }
    }

    fn host_info(&self, running: &Running) -> Value {
        let project = self.config.project.as_ref().map(|root| {
            json!({
                "root": root,
                "name": self
                    .config
                    .project_name
                    .clone()
                    .unwrap_or_else(|| super::project_name(root)),
            })
        });
        json!({
            "hostVersion": self.config.host_version,
            "api": plugin::API_VERSION,
            "project": project,
            "theme": { "dark": true, "name": "Void" },
            "capabilities": &running.capabilities,
        })
    }

    pub(super) fn log_line(&self, running: &Running, log: &LogParams) {
        let level = log.level.as_deref().unwrap_or("info");
        let mut line = format!(
            "[{}] {}",
            escape_log_message(level),
            escape_log_message(&log.message)
        );
        if let Some(fields) = &log.fields {
            line.push(' ');
            line.push_str(&fields.to_string());
        }
        {
            let mut file = lock(&running.log);
            let _ = writeln!(file, "{line}");
            let _ = file.flush();
        }
        let _ = self.config.events.try_send(crate::HostEvent::Log {
            plugin: running.id.clone(),
            line: line.clone(),
        });
        tracing::debug!(plugin = %running.id, level, message = %log.message, "plugin log");
    }

    pub(super) fn record_audit(
        &self,
        plugin: PluginId,
        method: &str,
        capability: Option<Capability>,
        outcome: &str,
        detail: Option<String>,
    ) {
        let record = AuditRecord {
            ts_ms: now_ms(),
            plugin: plugin.to_string(),
            method: method.to_owned(),
            capability: capability.map(|capability| capability.id().to_owned()),
            outcome: outcome.to_owned(),
            detail,
        };
        if let Err(error) = self.audit.record(&record) {
            tracing::error!(%error, "plugin host: audit write failed");
        }
    }
}

/// Escape line breaks so plugin-supplied text cannot forge extra log lines.
fn escape_log_message(message: &str) -> String {
    message.replace('\n', "\\n").replace('\r', "\\r")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PaneParams {
    #[serde(alias = "id")]
    pub(super) pane: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LogParams {
    #[serde(default)]
    level: Option<String>,
    message: String,
    #[serde(default)]
    fields: Option<Value>,
}

pub(super) fn parse_params<T: DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    serde_json::from_value(params).map_err(|error| RpcError::invalid_params(error.to_string()))
}
