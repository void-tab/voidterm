//! Plugin approval rows, capability requests, and enablement toggles.

use super::*;

use crate::plugin_settings::{CancelAction, CapabilityRequest, CapabilityReview, GrantAction};
use plugin::{Capability, CapabilityGrant};

impl Workspace {
    pub(super) fn refresh_plugin_rows(&mut self) {
        let Some(host) = self.plugins.host.as_ref() else {
            self.plugins.rows.clear();
            return;
        };
        let mut rows = build_plugin_rows(host);
        // A refresh keeps what the user is doing: the cell that carries the request and
        // the review the user is still answering.
        for row in &mut rows {
            let Some(previous) = self.plugins.rows.iter().find(|old| old.id == row.id) else {
                continue;
            };
            row.request = previous.request.clone();
            row.review = previous.review.clone();
        }
        self.plugins.rows = rows;
    }

    /// Act on the plugin's capability request.
    ///
    /// The page asks for one of two things: the review of the grant, or the approval of
    /// a selection the user made. The page records its request in the plugin's row, and
    /// this reads it.
    pub(in crate::workspace) fn approve_plugin(&mut self, id: PluginId, cx: &mut Context<Self>) {
        let request = self
            .plugins
            .rows
            .iter()
            .find(|row| row.id == id)
            .and_then(|row| {
                let mut request = row.request.borrow_mut();
                request.take()
            });
        match request {
            Some(CapabilityRequest::Approve(granted)) => {
                self.approve_plugin_with_grants(id, granted, cx);
            }
            Some(CapabilityRequest::Review) | None => self.open_capability_review(id, cx),
        }
    }

    /// Approve a plugin with exactly the capabilities the user granted.
    ///
    /// A grant of nothing is not an approval: the plugin stays unapproved, because a
    /// plugin the user trusts for nothing has no business running.
    pub(in crate::workspace) fn approve_plugin_with_grants(
        &mut self,
        id: PluginId,
        granted: Vec<Capability>,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.plugins.host.clone() else {
            return;
        };
        let Some(installed) = host
            .discover()
            .plugins
            .into_iter()
            .find(|plugin| plugin.id == id)
        else {
            self.plugins.notice = Some(SharedString::from(format!("Plugin {id} not found")));
            cx.notify();
            return;
        };
        // A plugin that declares no capabilities is approved with an empty grant: it
        // runs sandboxed, and refusing it for having nothing to grant leaves it
        // permanently unusable. A plugin with capabilities the user all turned off
        // keeps the guard that an approval grants at least one.
        if granted.is_empty() && !installed.manifest.capabilities.requested().is_empty() {
            self.plugins.notice = Some(SharedString::from(format!(
                "{id} was not approved: grant at least one capability"
            )));
            self.close_capability_review(id);
            cx.notify();
            return;
        }
        let grant = CapabilityGrant::new(granted);
        if let Err(error) =
            host.approve_with_grants(&installed, &grant, secs_since_epoch().to_string())
        {
            self.plugins.notice = Some(SharedString::from(format!("{}: {error}", installed.id)));
        } else if let Err(error) = host.start(&installed.id) {
            // Approval enables the plugin, so the host starts it now rather than at the
            // next launch.
            self.plugins.notice = Some(SharedString::from(format!("{}: {error}", installed.id)));
        }
        self.close_capability_review(id);
        self.refresh_plugin_rows();
        cx.notify();
    }

    /// Open the review of a plugin's capability grant.
    ///
    /// The review lists what the plugin declared and lets the user turn capabilities
    /// off; the approval it leads to records exactly what is left switched on.
    fn open_capability_review(&mut self, id: PluginId, cx: &mut Context<Self>) {
        let Some(host) = self.plugins.host.clone() else {
            return;
        };
        let Some(installed) = host
            .discover()
            .plugins
            .into_iter()
            .find(|plugin| plugin.id == id)
        else {
            self.plugins.notice = Some(SharedString::from(format!("Plugin {id} not found")));
            cx.notify();
            return;
        };
        let workspace = cx.entity();
        let on_grant: GrantAction = {
            let workspace = workspace.clone();
            let id = id.clone();
            Rc::new(move |granted, _window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.approve_plugin_with_grants(id.clone(), granted.clone(), cx);
                });
            })
        };
        let on_cancel: CancelAction = {
            let workspace = workspace.clone();
            let id = id.clone();
            Rc::new(move |_window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.close_capability_review(id.clone());
                    cx.notify();
                });
            })
        };
        let review_id = id.clone();
        let review = cx.new(move |cx| {
            CapabilityReview::new(
                cx,
                review_id.clone(),
                installed.manifest.name.clone(),
                installed.manifest.capabilities.requested(),
                on_grant,
                on_cancel,
            )
        });
        if let Some(row) = self.plugins.rows.iter_mut().find(|row| row.id == id) {
            row.review = Some(review);
        }
        cx.notify();
    }

    /// Close the review of a plugin's capability grant.
    fn close_capability_review(&mut self, id: PluginId) {
        if let Some(row) = self.plugins.rows.iter_mut().find(|row| row.id == id) {
            row.review = None;
        }
    }

    /// Enable or disable a plugin, starting or stopping its process to match.
    pub(in crate::workspace) fn toggle_plugin(
        &mut self,
        id: PluginId,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.plugins.host.clone() else {
            return;
        };
        if let Err(error) = host.set_enabled(&id, enabled) {
            self.plugins.notice = Some(SharedString::from(format!("{id}: {error}")));
        } else if enabled {
            let approved = host
                .discover()
                .plugins
                .into_iter()
                .find(|plugin| plugin.id == id)
                .is_some_and(|plugin| plugin.is_approved());
            if approved && let Err(error) = host.start(&id) {
                self.plugins.notice = Some(SharedString::from(format!("{id}: {error}")));
            }
        } else if host.is_running(&id)
            && let Err(error) = host.stop(&id)
        {
            self.plugins.notice = Some(SharedString::from(format!("{id}: {error}")));
        }
        self.refresh_plugin_rows();
        cx.notify();
    }
}

/// The approval rows for every discovered plugin.
pub(in crate::workspace) fn build_plugin_rows(
    host: &plugin_host::Host,
) -> Vec<crate::plugin_settings::PluginRow> {
    host.discover()
        .plugins
        .into_iter()
        .map(|installed| crate::plugin_settings::PluginRow {
            id: installed.id.clone(),
            name: installed.manifest.name.clone(),
            version: installed.manifest.version.clone(),
            approved: installed.is_approved(),
            enabled: installed.state.enabled,
            capabilities: installed.manifest.capabilities.requested(),
            // An approved plugin may use what the user granted, which is not always
            // everything it declared.
            granted: installed.granted_capabilities().requested(),
            tools: installed
                .manifest
                .tools
                .iter()
                .map(|tool| tool.name.clone())
                .collect(),
            problem: None,
            request: Rc::new(RefCell::new(None)),
            review: None,
        })
        .collect()
}

/// Seconds since the Unix epoch, as the approval timestamp.
fn secs_since_epoch() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}
