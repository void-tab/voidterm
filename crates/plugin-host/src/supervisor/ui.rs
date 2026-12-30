//! UI method dispatch, contribution registration, and plugin notifications.

use std::sync::Arc;

use serde_json::{Value, json};

use plugin::{
    Contribution, PluginId,
    contribution::SidebarItem,
    protocol::{Notification as RpcNotification, RpcError, method},
};

use super::dispatch::{LogParams, PaneParams, parse_params};
use super::{HostInner, Running, VIEW_INVALIDATE, lock};
use crate::{Confirm, HostEvent, Notification, OpenPaneRequest, Prompt};

impl HostInner {
    pub(super) fn register(
        &self,
        running: &Arc<Running>,
        contribution: Contribution,
    ) -> Result<Value, RpcError> {
        if !self.is_current(running) {
            return Err(RpcError::internal("plugin is not running"));
        }
        {
            let mut registry = lock(&self.registry);
            registry
                .insert(&running.id, contribution.clone())
                .map_err(|error| RpcError::invalid_params(error.to_string()))?;
        }
        self.ui
            .register_contribution(&running.id, contribution.clone());
        let _ = self.config.events.try_send(HostEvent::Contribution {
            plugin: running.id.clone(),
            contribution,
        });
        Ok(json!({}))
    }

    fn update_sidebar_item(
        &self,
        running: &Arc<Running>,
        params: Value,
    ) -> Result<Value, RpcError> {
        let item: SidebarItem = match params {
            Value::Object(mut object) => match object.remove("item") {
                Some(item) => parse_params(item)?,
                None => parse_params(Value::Object(object))?,
            },
            other => parse_params(other)?,
        };
        if !self.is_current(running) {
            return Err(RpcError::internal("plugin is not running"));
        }
        {
            let mut registry = lock(&self.registry);
            registry
                .insert(&running.id, Contribution::SidebarItem(item.clone()))
                .map_err(|error| RpcError::invalid_params(error.to_string()))?;
        }
        self.ui.update_sidebar_item(&running.id, item.clone());
        let _ = self.config.events.try_send(HostEvent::Contribution {
            plugin: running.id.clone(),
            contribution: Contribution::SidebarItem(item),
        });
        Ok(json!({}))
    }

    pub(super) fn handle_notification(
        &self,
        running: &Arc<Running>,
        notification: RpcNotification,
    ) {
        match notification.method.as_str() {
            VIEW_INVALIDATE | method::UI_INVALIDATE_PANE => {
                let Some(params) = notification.params else {
                    tracing::warn!(plugin = %running.id, "plugin host: invalidate without params");
                    return;
                };
                match serde_json::from_value::<PaneParams>(params) {
                    Ok(pane) => {
                        self.ui.invalidate_pane(&running.id, &pane.pane);
                        self.emit_pane_invalidated(&running.id, pane.pane);
                    }
                    Err(error) => {
                        tracing::warn!(plugin = %running.id, %error, "plugin host: invalid invalidate");
                    }
                }
            }
            method::LOG_EMIT | method::HOST_LOG => {
                let Some(params) = notification.params else {
                    return;
                };
                match serde_json::from_value::<LogParams>(params) {
                    Ok(log) => self.log_line(running, &log),
                    Err(error) => {
                        tracing::warn!(plugin = %running.id, %error, "plugin host: invalid log");
                    }
                }
            }
            other => {
                tracing::debug!(plugin = %running.id, method = other, "plugin host: unknown notification");
                let _ = self.config.events.try_send(HostEvent::Log {
                    plugin: running.id.clone(),
                    line: format!("unknown notification: {other}"),
                });
            }
        }
    }

    fn emit_pane_invalidated(&self, plugin: &PluginId, pane: String) {
        let _ = self.config.events.try_send(HostEvent::PaneInvalidated {
            plugin: plugin.clone(),
            pane,
        });
    }
}

/// Subscribe a plugin to host events.
///
/// The plugin may only subscribe to the event kinds its manifest declared, and the host
/// forwards every matching event as an `event/<kind>` notification.
pub(super) fn subscribe_events(
    inner: &Arc<HostInner>,
    running: &Arc<Running>,
    params: Value,
) -> Result<Value, RpcError> {
    let source = inner
        .config
        .event_source
        .clone()
        .ok_or_else(|| RpcError::internal("this host has no event source"))?;
    let params = parse_params::<EventParams>(params)?;
    if params.events.is_empty() {
        return Err(RpcError::invalid_params(
            "a subscription needs at least one event kind",
        ));
    }
    // The capability set holds what the plugin was GRANTED, not what it declared: a
    // grant can only narrow a declaration, so this refuses an event the plugin lost.
    let granted = &running.capabilities.events;
    for kind in &params.events {
        if !granted.iter().any(|allowed| allowed == kind) {
            return Err(RpcError::invalid_params(format!(
                "plugin `{}` was not granted the `{kind}` event",
                running.id
            )));
        }
    }
    let notifier = Arc::clone(running);
    let inner = Arc::clone(inner);
    let notify = move |plugin: &PluginId, method: &str, payload: Value| {
        if &notifier.id != plugin {
            return;
        }
        if let Err(error) = inner.notify_running(&notifier, method, payload) {
            tracing::debug!(plugin = %plugin, %error, "plugin host: event notification dropped");
        }
    };
    let id = source
        .subscribe(
            &running.id,
            &params.events,
            params.filter.as_deref(),
            Box::new(notify),
        )
        .map_err(RpcError::invalid_params)?;
    Ok(json!({ "id": id }))
}

/// Cancel one event subscription.
pub(super) fn unsubscribe_events(
    inner: &Arc<HostInner>,
    running: &Arc<Running>,
    params: Value,
) -> Result<Value, RpcError> {
    let source = inner
        .config
        .event_source
        .clone()
        .ok_or_else(|| RpcError::internal("this host has no event source"))?;
    let params = parse_params::<EventParams>(params)?;
    let id = params
        .id
        .ok_or_else(|| RpcError::invalid_params("`id` must be the subscription to cancel"))?;
    source
        .unsubscribe(&running.id, id)
        .map_err(RpcError::invalid_params)?;
    Ok(json!({}))
}

/// The parameters of `events/subscribe` and `events/unsubscribe`.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EventParams {
    /// The event kinds to subscribe to.
    #[serde(default)]
    pub(super) events: Vec<String>,
    /// An optional regular expression matched against the event's line.
    #[serde(default)]
    pub(super) filter: Option<String>,
    /// The subscription to cancel.
    #[serde(default)]
    pub(super) id: Option<u64>,
}

/// Reject an action on a pane the plugin does not own.
///
/// The pane id is plugin-supplied text, so without this check one plugin could close or
/// repaint another plugin's pane.
fn check_pane_owner(inner: &HostInner, plugin: &PluginId, pane: &str) -> Result<(), RpcError> {
    if inner.owns_pane(plugin, pane) {
        return Ok(());
    }
    Err(RpcError::invalid_params(format!(
        "pane `{pane}` does not belong to plugin `{plugin}`"
    )))
}

/// Dispatch the event methods.
///
/// The host owns subscriptions: it checks the plugin's declared events and forwards every
/// match as an `event/<kind>` notification.
pub(super) fn events(
    inner: &Arc<HostInner>,
    running: &Arc<Running>,
    params: &Value,
) -> Result<Value, RpcError> {
    let method = params
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let inner_params = params.get("params").cloned().unwrap_or(Value::Null);
    match method {
        method::EVENTS_SUBSCRIBE => subscribe_events(inner, running, inner_params),
        method::EVENTS_UNSUBSCRIBE => unsubscribe_events(inner, running, inner_params),
        _ => Err(RpcError::method_not_found(method)),
    }
}

/// Dispatch a UI or registration method.
pub(super) fn dispatch(
    inner: &HostInner,
    running: &Arc<Running>,
    method: &str,
    params: Value,
) -> Result<Value, RpcError> {
    match method {
        method::UI_REGISTER_COMMAND => {
            inner.register(running, Contribution::Command(parse_params(params)?))
        }
        method::UI_REGISTER_MENU => {
            inner.register(running, Contribution::Menu(parse_params(params)?))
        }
        method::UI_REGISTER_SIDEBAR_SECTION => {
            inner.register(running, Contribution::SidebarSection(parse_params(params)?))
        }
        method::UI_REGISTER_SIDEBAR_ITEM => {
            inner.register(running, Contribution::SidebarItem(parse_params(params)?))
        }
        method::UI_REGISTER_STATUS_ITEM => {
            inner.register(running, Contribution::StatusItem(parse_params(params)?))
        }
        method::UI_REGISTER_PANE_TYPE => {
            inner.register(running, Contribution::PaneType(parse_params(params)?))
        }
        method::UI_REGISTER_SETTINGS_PAGE => {
            inner.register(running, Contribution::SettingsPage(parse_params(params)?))
        }
        method::UI_OPEN_PANE => {
            let request: OpenPaneRequest = parse_params(params)?;
            let pane = inner
                .ui
                .open_pane(&running.id, request)
                .map_err(RpcError::internal)?;
            inner.claim_pane(&pane, &running.id);
            Ok(Value::String(pane))
        }
        method::UI_CLOSE_PANE => {
            let pane: PaneParams = parse_params(params)?;
            check_pane_owner(inner, &running.id, &pane.pane)?;
            inner.ui.close_pane(&running.id, &pane.pane);
            Ok(json!({}))
        }
        method::UI_FOCUS_PANE => {
            let pane: PaneParams = parse_params(params)?;
            check_pane_owner(inner, &running.id, &pane.pane)?;
            inner.ui.focus_pane(&running.id, &pane.pane);
            Ok(json!({}))
        }
        method::UI_INVALIDATE_PANE => {
            let pane: PaneParams = parse_params(params)?;
            check_pane_owner(inner, &running.id, &pane.pane)?;
            inner.ui.invalidate_pane(&running.id, &pane.pane);
            inner.emit_pane_invalidated(&running.id, pane.pane);
            Ok(json!({}))
        }
        method::UI_UPDATE_SIDEBAR_ITEM => inner.update_sidebar_item(running, params),
        method::UI_SET_STATUS_ITEM => {
            inner.register(running, Contribution::StatusItem(parse_params(params)?))
        }
        method::UI_NOTIFY => {
            let notification: Notification = parse_params(params)?;
            let _ = inner.config.events.try_send(HostEvent::Notification {
                plugin: running.id.clone(),
                notification: notification.clone(),
            });
            inner.ui.notify(&running.id, notification);
            Ok(json!({}))
        }
        method::UI_CONFIRM => {
            let confirm: Confirm = parse_params(params)?;
            Ok(Value::Bool(inner.ui.confirm(&running.id, confirm)))
        }
        method::UI_PROMPT => {
            let prompt: Prompt = parse_params(params)?;
            let value = inner.ui.prompt(&running.id, prompt);
            serde_json::to_value(value).map_err(|error| RpcError::internal(error.to_string()))
        }
        _ => Err(RpcError::method_not_found(method)),
    }
}
